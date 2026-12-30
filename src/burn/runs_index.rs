// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! The run index (#149): one compact file under the cig home, updated as
//! runs start, finish, are pruned, forgotten or unburned, so `cig runs` at
//! ten thousand runs no longer walks every run folder. The index is an
//! append-only log of lines: `{"op":"set", ...run record}` for a run
//! added or updated, `{"op":"rm","id":"..."}` for one gone. Readers
//! replay the file front to back; the last line wins per id, and a
//! removed id drops out. A missing file, or a torn or unparseable line,
//! is a cache miss: the index is rebuilt from the run folders (and said
//! so once), then the fresh view is written back.
//!
//! A start reads none of that (#252, #299). What a start asks of the index
//! is which runs may hold box layers ([`boxed_runs`], every start) and a
//! script's last good run ([`last_good_candidates`], `cig run`). Both are
//! answered beside the index (`runs_good`): one small file a script, found
//! by the script's hash, and one mark that says how much of the index
//! those files account for. Every append moves the mark, so a start reads
//! the mark, the one file, and nothing of the index but its length: it
//! costs the same at ten runs as at ten thousand, and at one script as at
//! ten thousand.
//!
//! No appending run rewrites the index. The rewrite that drops superseded
//! lines happens where nobody waits for a script: a full `cig runs`
//! listing and the lowering's child when the file has grown past twice
//! its fresh size, `cig tin gc`, and the end of every batch of removals.
//! Without any of them the index holds two lines a run kept.
//!
//! Every write takes an exclusive advisory lock on `runs-index.lock`, so
//! two concurrent runs never interleave. Reads are lockless: an append
//! under the lock is either fully there or not at all, and the tail line
//! of a crashed writer is thrown out on read.

use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use super::runs::{home_dir, runs_dir, RunRecord};
use super::runs_good::{self, file_id, text_field, Best, Mark, Said};

/// The index file: one JSONL line per edit.
pub fn path() -> PathBuf {
    home_dir().join("runs-index.jsonl")
}

/// The advisory lock that serialises writers.
fn lock_path() -> PathBuf {
    home_dir().join("runs-index.lock")
}

/// What one line of the index carries. The `Set` variant boxes the full
/// `RunRecord` so the enum stays small (clippy's `large_enum_variant`).
///
/// The `mtime_ns` and `size` fields are of the `run.json` file at the
/// time the line was written: a `list()` stats each run's `run.json` and
/// re-reads it from disk only when one of them does not match, so a
/// hand-edited record (the `a_damaged_or_renamed_run_record_still_lists`
/// and `interrupted_run_is_recognised_counted_from_the_journal` tests)
/// is caught without reading every record every time.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Line {
    /// A run was added or updated.
    Set {
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        pinned: bool,
        /// The modified time of `run.json` when this line was written,
        /// as a Unix epoch in nanoseconds (serde_json does not carry
        /// `u128` in its self-describing form, and `u64` is good for
        /// over five hundred years past the epoch). 0 for a line from
        /// a filesystem that could not report one.
        #[serde(default)]
        mtime_ns: u64,
        /// The size of `run.json` when this line was written, in bytes.
        #[serde(default)]
        size: u64,
        /// The run may have box layers under it (`overlay::prepare` wrote
        /// the flag before it made them): the sweep visits flagged runs
        /// only. Read from the folder when the index is rewritten from a
        /// scan of the folders; a compaction carries it over as it stands.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        boxed: bool,
        /// The runs folder's own `(mtime_ns, nlink)` when this line was
        /// written, under the index lock. The last one says whether the
        /// index still names every record in the folder: a record an older
        /// cig added without the index changes the folder's mtime.
        #[serde(default)]
        dir_mtime_ns: u64,
        #[serde(default)]
        dir_nlink: u64,
        #[serde(flatten)]
        rec: Box<RunRecord>,
    },
    /// The run's folder was removed (prune, forget, budget).
    Rm {
        id: String,
        #[serde(default)]
        dir_mtime_ns: u64,
        #[serde(default)]
        dir_nlink: u64,
    },
    /// The run may (`on`) or may not have box layers under it. Written
    /// before the layers are made.
    Box { id: String, on: bool },
}

impl Line {
    /// What the line says of what a start asks, as
    /// [`runs_good::said`] reads it from the line's text.
    fn said(&self) -> Said<'_> {
        match self {
            Line::Set { rec, boxed, .. } => Said::Set {
                id: &rec.id,
                script: &rec.script_sha256,
                started: &rec.started,
                good: rec.status == "ok" && rec.mode == "run",
                running: rec.status == "running",
                boxed: *boxed,
            },
            Line::Rm { id, .. } => Said::Rm { id },
            Line::Box { id, on } => Said::Box { id, on: *on },
        }
    }
}

/// What tells a reader the index still names everything in the runs
/// folder: a pair whose second value changes when a child is added or
/// removed outside the index. On Unix that is `nlink` (the kernel
/// updates it as subdirectories come and go); on Windows a directory's
/// `LastWriteTime` is not updated reliably when a child is added or
/// removed (the `windows-11-arm` runner leaves it unchanged), so the
/// entry count stands in. Both signals are cheap: on Unix one `stat`;
/// on Windows one directory list, which the index saves many of later
/// by avoiding the folder scan.
fn dir_stamp() -> (u64, u64) {
    dir_look().0
}

/// The runs folder's stamp ([`dir_stamp`]), and which folder it is
/// ([`file_id`]): a copy of the home has another. One `stat` for both.
fn dir_look() -> ((u64, u64), u64) {
    let runs = runs_dir();
    let Ok(meta) = fs::metadata(&runs) else {
        return ((0, 0), 0);
    };
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX))
        .unwrap_or(0);
    #[cfg(unix)]
    let second = {
        use std::os::unix::fs::MetadataExt;
        meta.nlink()
    };
    #[cfg(not(unix))]
    let second = match fs::read_dir(&runs) {
        Ok(it) => it.filter_map(Result::ok).count() as u64,
        Err(_) => 0,
    };
    ((mtime_ns, second), file_id(&meta))
}

/// `list()` said the index was missing or torn and rebuilt it. Said once
/// per process on stderr.
static REBUILT_NOTE: OnceLock<()> = OnceLock::new();

/// Read the index and return the runs it names, newest first.
///
/// The read is fast at ten thousand runs (#149): one JSONL file is
/// parsed to get the record of every known run; the runs directory is
/// then listed (one syscall) and each run's `run.json` is stat'ed (one
/// syscall) to catch hand-edits and hand-deletes. A record is re-read
/// from disk only when the index's (mtime, size) do not match it. A
/// still-running record's journal is opened only to update the burn
/// count when its process has died; the FIFO test, and `cig run`'s
/// start, open no journal of any other run.
///
/// A torn index (an append crashed mid-write), an unparseable line, or
/// a missing file is a cache miss: the view is built from a folder
/// scan (`RunRecord::load` on each) and the fresh index is written
/// back. Said so once per process.
pub fn list() -> io::Result<Vec<RunRecord>> {
    // Which index this view is read from: the rewrite below replaces that
    // one and no other.
    let seen = index_seen();
    let indexed = match read_index_as_map() {
        Ok(m) => Some(m),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        // A torn or unparseable index is a cache miss, not a hard
        // error: fall through to a full folder scan.
        Err(e) => {
            REBUILT_NOTE.get_or_init(|| {
                eprintln!(
                    "note: the runs index was torn or unparseable ({e}); rebuilding from the run folders"
                );
            });
            None
        }
    };
    // The folder scan: one `read_dir`, then one `stat` per entry. A
    // run id that appears here but not in the index is a hand-write
    // or a run from an older cig; a run id in the index but not here
    // was hand-deleted.
    let runs = runs_dir();
    let dir_entries = match fs::read_dir(&runs) {
        Ok(it) => it,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut out: Vec<RunRecord> = Vec::new();
    let mut reloaded = false;
    let mut flipped = false;
    for entry in dir_entries {
        let Ok(entry) = entry else { continue };
        let id = entry.file_name().to_string_lossy().to_string();
        if id.starts_with('.') {
            continue;
        }
        let dir = entry.path();
        let rj = dir.join("run.json");
        let meta = match fs::metadata(&rj) {
            Ok(m) => m,
            // A folder without a `run.json` is nothing of ours (stray
            // scratch, half-made by a crash before the first save).
            Err(_) => continue,
        };
        let mtime_ns = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX))
            .unwrap_or(0);
        let size = meta.len();
        let cached = indexed.as_ref().and_then(|m| m.get(&id));
        let in_sync = cached.is_some_and(|c| c.mtime_ns == mtime_ns && c.size == size);
        let mut rec = if in_sync {
            let mut rec = *cached.unwrap().rec.clone();
            rec.loaded_from = Some(dir.clone());
            rec
        } else {
            reloaded = true;
            match RunRecord::load(&dir) {
                Ok(rec) => rec,
                Err(e) if e.kind() == io::ErrorKind::Unsupported => {
                    // A record from a newer cig: show it as such, keep
                    // its id and version so `cig runs` names them.
                    let mut rec = RunRecord::damaged(&id, &e);
                    rec.status = "newer".to_string();
                    if let Ok(text) = fs::read_to_string(&rj) {
                        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                            rec.version = v["version"].as_str().unwrap_or("").to_string();
                            rec.format = v["format"].as_u64().unwrap_or(0) as u32;
                            rec.script = v["script"].as_str().unwrap_or("").to_string();
                        }
                    }
                    rec.loaded_from = Some(dir.clone());
                    rec
                }
                Err(e) => RunRecord::unreadable(&id, &dir, &e),
            }
        };
        // A still-running record whose process has died flips to
        // `interrupted` and reads its journal for the real burn count.
        // We do this only here, for the small handful of such records,
        // not on every indexed entry.
        let was_running = rec.status == "running";
        let may_be_interrupted = matches!(rec.status.as_str(), "running" | "damaged");
        // Asked only of a record that could be interrupted: a process
        // lookup for each of ten thousand finished runs was most of the
        // listing time.
        let dead = may_be_interrupted
            && !rec
                .pid
                .map(|pid| super::runs::pid_alive(pid, rec.pid_started.as_deref()))
                .unwrap_or(false);
        if dead {
            rec.refresh_from_journal_known_dead();
            // A process that died stays dead: the verdict goes into the
            // index, so the next listing reads it and does not ask the
            // system again. Asked for every dead record on every listing,
            // it was a process start each on Windows and macOS (cigo#119).
            if was_running && rec.status == "interrupted" {
                flipped = true;
            }
        }
        out.push(rec);
    }
    // Newest first; `started` carries milliseconds, ids only seconds.
    out.sort_by(|a, b| b.started.cmp(&a.started).then_with(|| b.id.cmp(&a.id)));
    // If we reloaded any record, or found folders not in the index,
    // rewrite the index so the next list is faster. Best effort; a
    // failure means a longer file next time, not a wrong view.
    if reloaded || flipped || indexed.as_ref().is_none_or(|m| m.len() != out.len()) {
        let _ = write_fresh_over(&out, Some(seen));
    } else if grown() {
        // Nobody waits for a script here: the superseded lines go (#299).
        let _ = compact();
    }
    Ok(out)
}

/// The parsed index as a map from id to its entry. `NotFound` means no
/// file; `InvalidData` means a torn or unparseable file.
#[derive(Debug)]
struct CachedEntry {
    rec: Box<RunRecord>,
    pinned: bool,
    mtime_ns: u64,
    size: u64,
    boxed: bool,
}

fn read_index_as_map() -> io::Result<std::collections::HashMap<String, CachedEntry>> {
    read_index_noting(None)
}

/// [`read_index_as_map`]; `removed` gets the script of every run an `rm`
/// line drops: a script whose newest good run may be gone.
fn read_index_noting(
    mut removed: Option<&mut std::collections::BTreeSet<String>>,
) -> io::Result<std::collections::HashMap<String, CachedEntry>> {
    let text = fs::read_to_string(path())?;
    if text.is_empty() {
        return Ok(std::collections::HashMap::new());
    }
    if !text.ends_with('\n') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the runs index ends mid-line (a crashed append)",
        ));
    }
    let mut map: std::collections::HashMap<String, CachedEntry> =
        std::collections::HashMap::with_capacity(1024);
    for raw in text.lines() {
        if raw.trim().is_empty() {
            continue;
        }
        let line: Line =
            serde_json::from_str(raw).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        match line {
            Line::Set {
                rec,
                pinned,
                mtime_ns,
                size,
                boxed,
                ..
            } => {
                let boxed = boxed || map.get(&rec.id).is_some_and(|c| c.boxed);
                map.insert(
                    rec.id.clone(),
                    CachedEntry {
                        rec,
                        pinned,
                        mtime_ns,
                        size,
                        boxed,
                    },
                );
            }
            Line::Rm { id, .. } => {
                if let (Some(gone), Some(scripts)) = (map.remove(&id), removed.as_mut()) {
                    scripts.insert(gone.rec.script_sha256.clone());
                }
            }
            Line::Box { id, on } => {
                if let Some(c) = map.get_mut(&id) {
                    c.boxed = on;
                }
            }
        }
    }
    Ok(map)
}

/// Add or update a run in the index. Best effort: a failure here is
/// logged but never fails the save of `run.json` itself (the folder is
/// the source of truth; the index is a cache). The append costs the same
/// whatever the index holds: the appending run never rewrites it (#299).
pub fn upsert(rec: &RunRecord) {
    upsert_with(rec, true);
}

/// `upsert` without the flush, as a run saves its record at its start and
/// at its end. The line is written under the lock as every line is; it
/// reaches the disk when the system writes it back. A power cut before then
/// can lose it, or leave the file ending mid-line. Both are found again:
///
/// - the line of a run the index does not name at all: its folder is there,
///   and the runs folder's stamp is not the index's last ([`Held::names`]);
/// - a run's last line, where its first is there: the first look after the
///   boot reads the record of each run that the index's last lines still
///   call running ([`Held::ended`]);
/// - a line that was cut: the next writer cuts the index back to its last
///   whole line and does the same ([`Held::repair`]).
pub fn upsert_unsynced(rec: &RunRecord) {
    upsert_with(rec, false);
}

/// The `set` line of a record, with what its folder holds now. A folder that
/// was made for this line (`new`) holds the record and nothing else: nobody
/// has pinned the run yet, and it has no box.
fn set_line(rec: &RunRecord, new: bool) -> Line {
    let dir = rec
        .loaded_from
        .clone()
        .unwrap_or_else(|| runs_dir().join(&rec.id));
    let holds = |name: &str| !new && dir.join(name).exists();
    let (mtime_ns, size) = stat_run_json(&dir).unwrap_or((0, 0));
    Line::Set {
        pinned: holds(crate::burn::runs::PIN_FILE),
        mtime_ns,
        size,
        boxed: holds("box"),
        dir_mtime_ns: 0,
        dir_nlink: 0,
        rec: Box::new(rec.clone()),
    }
}

fn upsert_with(rec: &RunRecord, sync: bool) {
    if let Err(e) = append_with(&set_line(rec, false), sync) {
        eprintln!("note: could not update the runs index: {e}");
    }
}

/// The first save of a run: `write` makes the run's folder and its record,
/// and the run's line follows, all under the index lock. The folder is
/// made under the lock so that the runs folder's stamp can be held
/// against the index before it changes: a start that finds a folder the
/// index does not name takes the lock once, and by then the line is there
/// (#299). An index that cannot be locked or written is noted and does
/// not fail the save; `write`'s own error does.
pub(crate) fn upsert_new(
    rec: &RunRecord,
    sync: bool,
    write: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    let held = hold();
    let mut mark = held.as_ref().ok().and_then(Held::level);
    write()?;
    let done = match &held {
        Ok(held) => held.append(&mut mark, &set_line(rec, true), sync),
        Err(e) => Err(io::Error::new(e.kind(), e.to_string())),
    };
    if let Err(e) = done {
        eprintln!("note: could not update the runs index: {e}");
    }
    Ok(())
}

/// `(mtime_ns, size)` of the run's `run.json`, to be stored in the index
/// and checked on the next read. Returns None if the file cannot be
/// stat'ed (the caller treats that as "unknown, re-read next time").
fn stat_run_json(run_dir: &Path) -> Option<(u64, u64)> {
    #[cfg(test)]
    FOLDER_LOOKS.with(|c| c.set(c.get() + 1));
    let meta = fs::metadata(run_dir.join("run.json")).ok()?;
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX))
        .unwrap_or(0);
    Some((mtime_ns, meta.len()))
}

/// Remove a run (prune, budget): `remove` takes the run's folder away and
/// the run's `rm` line follows, under one hold of the index lock, as a
/// new run's folder is made under it (`upsert_new`). A start beside a
/// prune therefore never finds the runs folder changed and the index not
/// yet saying so (#299). `remove`'s own error is returned and nothing is
/// appended; an index that cannot be locked or written is noted and does
/// not fail the removal. Every caller removes a batch and ends it with
/// one `compact()` (#178), which also gives a script whose newest good
/// run went its next one. The line is not flushed: where a power cut takes
/// it, or keeps it and brings the folder back, the runs folder's stamp is
/// not the index's last, and the next look holds one against the other.
pub fn remove_with(id: &str, remove: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    let held = hold();
    let mut mark = held.as_ref().ok().and_then(Held::level);
    remove()?;
    let line = Line::Rm {
        id: id.to_string(),
        dir_mtime_ns: 0,
        dir_nlink: 0,
    };
    let done = match &held {
        Ok(held) => held.append(&mut mark, &line, false),
        Err(e) => Err(io::Error::new(e.kind(), e.to_string())),
    };
    if let Err(e) = done {
        eprintln!("note: could not update the runs index: {e}");
    }
    Ok(())
}

/// The `rm` line alone, for a run whose folder is gone already. Best
/// effort.
pub fn remove(id: &str) {
    if let Err(e) = append(&Line::Rm {
        id: id.to_string(),
        dir_mtime_ns: 0,
        dir_nlink: 0,
    }) {
        eprintln!("note: could not update the runs index: {e}");
    }
}

/// How many `set` entries are live after replaying the index (last-wins
/// per id; an `rm` drops the id). `None` means the index is missing,
/// torn or unparseable — the caller should list folders instead. Cheap:
/// one read, one parse, no stat.
pub fn live_count() -> Option<usize> {
    read_index_as_map().ok().map(|m| m.len())
}

/// The number of lines in the index on disk: `set` and `rm` lines
/// alike. Cheap: one read, newline count. `None` means the file is
/// missing. A running sum, not a live-run count: `live_count()` returns
/// that, and the ratio of the two tells `cig doctor` when to suggest
/// `cig runs --reindex` (#178).
pub fn line_count() -> Option<usize> {
    let text = fs::read_to_string(path()).ok()?;
    Some(text.lines().filter(|l| !l.trim().is_empty()).count())
}

/// Rebuild the index from the run folders and write it fresh. The
/// manual path behind `cig runs --reindex` (#178).
pub fn rebuild_from_folders() -> io::Result<usize> {
    // Asked for by hand: a store that was given up on is tried again.
    runs_good::allow();
    hold()?.rebuild_from_folders(Damaged::LookedInto)
}

/// What `cig doctor` says of a `runs-good` that could not be written:
/// the line and its remedy. `None` when there is nothing to say.
pub fn store_trouble() -> Option<(String, String)> {
    let aside = runs_good::aside_path();
    let store = runs_good::dir();
    if runs_good::refused() {
        return Some((
            format!(
                "{} cannot be written or replaced, so every start reads the run index for its script's last good run",
                crate::crash::tilde(&store)
            ),
            format!(
                "remove {} and {} (as the user that owns them), then: cig runs --reindex",
                store.display(),
                aside.display()
            ),
        ));
    }
    aside.exists().then(|| {
        (
            format!(
                "{} could not be written (another user's run made a file in it), so it was set aside and made again",
                crate::crash::tilde(&aside)
            ),
            format!("remove {} (as the user that owns it)", aside.display()),
        )
    })
}

/// Compact the index in place: read the current (parseable) map and
/// write a one-set-per-live-id file. Used after a prune batch, by `cig
/// tin gc`, and where the file has grown past the compaction heuristic
/// and nobody waits for a script ([`compact_if_grown`]). Best effort: a
/// failure here is noted, not fatal (the folder is the source of truth).
///
/// No run folder is looked at (#299). Each run's line is written with
/// the pin, the time and size of `run.json` and the box flag its lines
/// had, so the rewrite costs the same whatever the folders hold, and a
/// record that changed behind the index still differs from its line: the
/// next `list()` reads it. Bringing the index level with the folders is
/// the work of the rewrites that start from them (`list()` on a miss,
/// `rebuild_from_folders`).
///
/// The index is read under the lock it is written under, so a line
/// another run appends meanwhile is never dropped. A script whose newest
/// good run was removed since the last rewrite gets its next one here.
pub fn compact() -> io::Result<()> {
    // No index, nothing to compact, and nothing is made.
    if !path().exists() {
        return Ok(());
    }
    let held = hold()?;
    let level = held.level().is_some();
    let mut removed = std::collections::BTreeSet::new();
    let map = match read_index_noting(Some(&mut removed)) {
        Ok(m) => m,
        // A torn or missing file is nothing to compact; `list()` will
        // rebuild it on its next call.
        Err(_) => return Ok(()),
    };
    held.write_lines(
        &mut map.values().map(|c| {
            (
                &*c.rec,
                Facts {
                    pinned: c.pinned,
                    mtime_ns: c.mtime_ns,
                    size: c.size,
                    boxed: c.boxed,
                },
            )
        }),
        if level {
            Fix::Scripts(removed)
        } else {
            Fix::Whole
        },
    )
}

/// Where the index's size at its last fresh write is kept, so a writer
/// can tell the index has grown without reading it. Cigs up to 1.25.0
/// read it after each of their own appends.
fn fresh_size_path() -> PathBuf {
    path().with_extension("fresh")
}

/// Under this, the index is left alone whatever its shape: a rewrite is
/// not worth it.
const COMPACT_SLACK: u64 = 64 * 1024;

/// The index has grown past twice its size at the last fresh write, plus
/// 64 KiB. One `stat` and one tiny read.
fn grown() -> bool {
    let size = match fs::metadata(path()) {
        Ok(m) => m.len(),
        Err(_) => return false,
    };
    if size <= COMPACT_SLACK {
        return false;
    }
    let fresh = fs::read_to_string(fresh_size_path())
        .ok()
        .and_then(|t| t.trim().parse::<u64>().ok())
        .unwrap_or(0);
    size > fresh.saturating_mul(2).saturating_add(COMPACT_SLACK)
}

/// Compact when the index has grown ([`grown`]). For a process nobody
/// waits on: the lowering's child calls it, and a full listing does the
/// same. An appending run does not (#299): with nothing removed the
/// index grows two lines a run and nothing reads it whole at a start, so
/// its size is disk and not time.
pub fn compact_if_grown() -> io::Result<()> {
    if grown() {
        compact()?;
    }
    Ok(())
}

/// What one line caches of its run's folder, as a writer of the whole
/// index gets it: whether the pin file is there, the time and size of
/// `run.json`, and whether there is a `box` folder.
#[derive(Clone, Copy)]
struct Facts {
    pinned: bool,
    mtime_ns: u64,
    size: u64,
    boxed: bool,
}

impl Facts {
    /// The facts as the run's folder has them now: three lookups.
    fn of_folder(dir: &Path) -> Facts {
        let pinned = dir.join(crate::burn::runs::PIN_FILE).exists();
        let (mtime_ns, size) = stat_run_json(dir).unwrap_or((0, 0));
        let boxed = dir.join("box").exists();
        #[cfg(test)]
        FOLDER_LOOKS.with(|c| c.set(c.get() + 2));
        Facts {
            pinned,
            mtime_ns,
            size,
            boxed,
        }
    }
}

/// What a rewrite of the whole index does to the script files.
enum Fix {
    /// The view is the truth (a scan of the folders, or an index whose
    /// files were not level): every script's file is made to say it.
    Whole,
    /// The files were level with the lines the view was read from: only
    /// the scripts of runs removed since the last rewrite are looked at.
    Scripts(std::collections::BTreeSet<String>),
}

/// Write the full view (from a folder scan), replacing whatever was
/// there. Each run's facts are read from its folder, under the index lock.
pub fn write_fresh(view: &[RunRecord]) -> io::Result<()> {
    write_fresh_over(view, None)
}

/// Which file the index is now and how long: what a view read without the
/// lock is of.
fn index_seen() -> Option<(u64, u64)> {
    fs::metadata(path()).ok().map(|m| (file_id(&m), m.len()))
}

/// `write_fresh`, and with `over`, only when the index is still the one
/// the view was read from: a line another run appended since would be
/// lost with the file it is in. The rewrite is then left for the next
/// listing.
fn write_fresh_over(view: &[RunRecord], over: Option<Option<(u64, u64)>>) -> io::Result<()> {
    let held = hold()?;
    if over.is_some_and(|seen| seen != index_seen()) {
        return Ok(());
    }
    held.write_fresh(view, &std::collections::BTreeSet::new())
}

/// How much of a rewritten index is gathered before it is handed to the
/// system: a whole index is written in pieces of this size, not in two
/// writes a line.
const REWRITE_BUFFER: usize = 64 * 1024;

/// What a rebuild from the folders does with a record that does not read.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Damaged {
    /// The rest of its folder says what the run was (its journal is
    /// opened): a rebuild asked for by hand.
    LookedInto,
    /// Its line says that it is damaged and that its `run.json` is not
    /// known, so the next listing reads it and says the rest. At a start,
    /// which opens no other run's journal (1.13.2).
    LeftForTheListing,
}

impl Held {
    /// [`rebuild_from_folders`], with the lock held from before the
    /// folders are read: nothing a run saves meanwhile is missed.
    fn rebuild_from_folders(&self, damaged: Damaged) -> io::Result<usize> {
        // Read the folders once; `RunRecord::load` is used as `list()`
        // does.
        let runs = runs_dir();
        let dir_entries = match fs::read_dir(&runs) {
            Ok(it) => it,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
            Err(e) => return Err(e),
        };
        let mut out: Vec<RunRecord> = Vec::new();
        let mut unread = std::collections::BTreeSet::new();
        for entry in dir_entries.flatten() {
            let id = entry.file_name().to_string_lossy().to_string();
            if id.starts_with('.') {
                continue;
            }
            let dir = entry.path();
            if !dir.join("run.json").exists() {
                continue;
            }
            match RunRecord::load(&dir) {
                Ok(mut rec) => {
                    rec.loaded_from = Some(dir.clone());
                    out.push(rec);
                }
                Err(e) if e.kind() == io::ErrorKind::Unsupported => {
                    let mut rec = RunRecord::damaged(&id, &io::Error::other("run.json"));
                    rec.loaded_from = Some(dir.clone());
                    out.push(rec);
                }
                Err(e) if damaged == Damaged::LeftForTheListing => {
                    let mut rec = RunRecord::damaged(&id, &e);
                    rec.loaded_from = Some(dir.clone());
                    out.push(rec);
                    unread.insert(id);
                }
                Err(e) => out.push(RunRecord::unreadable(&id, &dir, &e)),
            }
        }
        out.sort_by(|a, b| b.started.cmp(&a.started).then_with(|| b.id.cmp(&a.id)));
        let n = out.len();
        self.write_fresh(&out, &unread)?;
        Ok(n)
    }

    /// Every record of `view`, each with what its folder holds now. The
    /// time and size of an `unread` one are written as not known: no
    /// `run.json` agrees with that, so the next listing reads it.
    fn write_fresh(
        &self,
        view: &[RunRecord],
        unread: &std::collections::BTreeSet<String>,
    ) -> io::Result<()> {
        self.write_lines(
            &mut view.iter().map(|rec| {
                let dir = rec
                    .loaded_from
                    .clone()
                    .unwrap_or_else(|| runs_dir().join(&rec.id));
                let mut facts = Facts::of_folder(&dir);
                if unread.contains(&rec.id) {
                    (facts.mtime_ns, facts.size) = (0, 0);
                }
                (rec, facts)
            }),
            Fix::Whole,
        )
    }

    /// Write a whole index, replacing whatever was there: one `set` line a
    /// record, oldest first, each with the facts it is handed. The one
    /// writer of a whole index, fed from the folders or from the lines.
    /// `view` is read under the index lock, after the runs folder's stamp
    /// is taken.
    ///
    /// The lines go to a temporary file through a buffer, and the file
    /// takes the index's place only once every byte has been written and
    /// flushed: a write that fails, the buffer's last one included,
    /// returns its error and leaves the index as it was.
    ///
    /// The script files and the mark follow the new file (`fix`). Where
    /// they cannot be written the mark is left as it was, of the file
    /// replaced, and whoever reads next makes them from the index.
    fn write_lines(
        &self,
        view: &mut dyn Iterator<Item = (&RunRecord, Facts)>,
        fix: Fix,
    ) -> io::Result<()> {
        let p = path();
        let home = home_dir();
        let tmp = p.with_extension("jsonl.tmp");
        let f = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&tmp)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
        }
        let mut out = io::BufWriter::with_capacity(REWRITE_BUFFER, f);
        let ((dir_mtime_ns, dir_nlink), home_id) = dir_look();
        // Oldest first, so the end of the file is the newest run, as it is
        // when lines are appended as runs finish.
        let mut ordered: Vec<(&RunRecord, Facts)> = view.collect();
        ordered.sort_by(|a, b| {
            a.0.started
                .cmp(&b.0.started)
                .then_with(|| a.0.id.cmp(&b.0.id))
        });
        let mut mark = Mark::empty();
        let mut good = std::collections::BTreeMap::new();
        let mut len: u64 = 0;
        let mut last = String::new();
        for (rec, facts) in ordered {
            let line = Line::Set {
                pinned: facts.pinned,
                mtime_ns: facts.mtime_ns,
                size: facts.size,
                boxed: facts.boxed,
                dir_mtime_ns,
                dir_nlink,
                rec: Box::new(rec.clone()),
            };
            let mut text = serde_json::to_string(&line)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            text.push('\n');
            out.write_all(text.as_bytes())?;
            len += text.len() as u64;
            if facts.boxed {
                mark.boxed.insert(rec.id.clone());
            }
            let wanted = match &fix {
                Fix::Whole => true,
                Fix::Scripts(of) => of.contains(&rec.script_sha256),
            };
            if wanted && rec.status == "ok" && rec.mode == "run" {
                runs_good::note_good(&mut good, &rec.script_sha256, &rec.started, &rec.id);
            }
            last = text;
        }
        // The buffer's last bytes. They are written like any others: where
        // that fails the error is returned here, before the flush to the disk
        // and before the rename.
        let f = out.into_inner().map_err(io::IntoInnerError::into_error)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, &p)?;
        // The marks cig 1.26.0 keeps, of the file replaced here: this cig
        // reads neither, and a 1.26.0 in the same home makes them again.
        let _ = fs::remove_file(path().with_extension("boxed"));
        let _ = fs::remove_file(path().with_extension("good"));
        super::journal::sync_dir_pub(&home)?;
        // The size this write left, for `grown` and for the older cigs
        // that compact on their own appends. Best effort: a missing or
        // stale number only makes the next compaction early.
        let _ = fs::write(fresh_size_path(), format!("{len}\n"));
        // The script files, then the mark of the new file.
        let fixed = match &fix {
            Fix::Whole => runs_good::rebuild(&good),
            Fix::Scripts(of) => of
                .iter()
                .try_for_each(|script| runs_good::set_entry(script, good.get(script))),
        };
        let stored = fixed.and_then(|()| {
            mark.set_at(len, last.as_bytes());
            mark.set_index(&fs::metadata(&p)?);
            mark.dir = (dir_mtime_ns, dir_nlink);
            mark.home = home_id;
            runs_good::write_mark(&mark)
        });
        if stored.is_err_and(|e| runs_good::mends(&e)) {
            let _ = self.remake();
        }
        Ok(())
    }
}

/// Say, before its layers are made, that a run may have box layers (`on`),
/// or that it has none. Best effort, like every index write. A flag that
/// could not be written is not made up for: the mark stays level without
/// it, so layers such a run leaves when it dies in its hop stay until the
/// run is unburned or pruned, or `cig runs --reindex` reads the folders.
pub fn mark_boxed(id: &str, on: bool) {
    let _ = append(&Line::Box {
        id: id.to_string(),
        on,
    });
}

/// The index's text, when it can stand in for a look at the runs folder:
/// it exists, no append was cut short, and its last stamp is the runs
/// folder's stamp now (nothing was added or removed outside the index).
/// `None` sends the caller to the folder scan, which is always right.
fn trusted_text() -> Option<String> {
    let text = fs::read_to_string(path()).ok()?;
    if text.is_empty() || !text.ends_with('\n') {
        return None;
    }
    // The last line that carries a stamp: `box` lines do not.
    let last = text
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty() && !l.starts_with("{\"op\":\"box\""))?;
    let stamp = match serde_json::from_str::<Line>(last).ok()? {
        Line::Set {
            dir_mtime_ns,
            dir_nlink,
            ..
        }
        | Line::Rm {
            dir_mtime_ns,
            dir_nlink,
            ..
        } => (dir_mtime_ns, dir_nlink),
        Line::Box { .. } => return None,
    };
    (stamp.0 != 0 && stamp == dir_stamp()).then_some(text)
}

/// A script's last good run: the newest, by start time, of its runs
/// whose latest line says it went through, as `confirm` finds it in the
/// run's own `run.json` (the folder is the truth). `cig run` asks at
/// every start, so the answer is one small file found by the script's
/// hash (#299): the same read at one run and at ten thousand, at one
/// script and at ten thousand. Where the run the file names is no longer
/// the one (`confirm` says no), the index is read whole for the next, and
/// the file is set right so that the next start does not.
///
/// The outer `None` means the index cannot stand in for the run folders
/// and could not be brought level with them (a home that cannot be
/// written): the caller reads the folders.
pub fn last_good_candidates<T>(
    script_sha256: &str,
    confirm: impl FnMut(&str) -> Option<T>,
) -> Option<Option<T>> {
    start().last_good(script_sha256, confirm)
}

impl Start {
    /// [`last_good_candidates`], from this look.
    pub(crate) fn last_good<T>(
        &self,
        script_sha256: &str,
        mut confirm: impl FnMut(&str) -> Option<T>,
    ) -> Option<Option<T>> {
        if !self.by_text {
            let entry = runs_good::read_entry(script_sha256);
            if let runs_good::Answer::Is(best) =
                runs_good::answer(script_sha256, &entry, &self.pending)
            {
                let Some(best) = best else {
                    // No run of this script ever went through.
                    return Some(None);
                };
                if let Some(hit) = Some(&best.id)
                    .filter(|id| runs_good::plain_name(id))
                    .and_then(|id| confirm(id))
                {
                    return Some(Some(hit));
                }
            }
        }
        // The whole index's candidates, newest first: for a script whose
        // file names a run that is good no longer (until the compaction
        // that gives it its next one; a start writes no script file), and
        // for a home whose files cannot be used. No index names none.
        let text = if self.by_text {
            trusted_text()?
        } else {
            match fs::read_to_string(path()) {
                Ok(text) => text,
                Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
                Err(_) => return None,
            }
        };
        #[cfg(test)]
        INDEX_BYTES_READ.with(|c| c.set(c.get() + text.len() as u64));
        Some(
            runs_good::candidates(script_sha256, &text)
                .iter()
                .filter(|best| runs_good::plain_name(&best.id))
                .find_map(|best| confirm(&best.id)),
        )
    }

    /// The runs flagged as possibly holding box layers.
    pub(crate) fn boxed(&self) -> Option<Vec<String>> {
        if self.by_text {
            let text = trusted_text()?;
            let mut flagged = std::collections::BTreeSet::new();
            for raw in text.lines() {
                // Only a line that can change a flag is read.
                if raw.starts_with("{\"op\":\"box\"")
                    || raw.starts_with("{\"op\":\"rm\"")
                    || raw.contains("\"boxed\":true")
                {
                    runs_good::fold_boxed(&mut flagged, &runs_good::said(raw)?);
                }
            }
            return Some(flagged.into_iter().collect());
        }
        let mut flagged = self.mark.boxed.clone();
        for raw in self.pending.lines() {
            runs_good::fold_boxed(&mut flagged, &runs_good::said(raw)?);
        }
        Some(flagged.into_iter().collect())
    }
}

/// The newest `n` runs straight off the end of the index (#149): the lines
/// are read backward, the first line met for an id is its latest, a later
/// `rm` hides the id, and only the lines kept are parsed. One `stat` of
/// each shown run's `run.json`, to hold the row to its record, and no copy
/// of a record that is not shown. `None` when the index cannot stand
/// in for the folder (see `trusted_text`): the caller lists the folder,
/// which also brings the index level.
pub fn list_recent(n: usize) -> Option<Vec<RunRecord>> {
    let text = trusted_text()?;
    let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
    let mut kept: Vec<&str> = Vec::new();
    // A little more than `n`: an old run rewritten late (an unburn) sits
    // near the end of the file without being among the newest by start.
    let want = n + n / 2 + 8;
    for raw in text.lines().rev() {
        let set = raw.starts_with("{\"op\":\"set\"");
        if !set && !raw.starts_with("{\"op\":\"rm\"") {
            continue;
        }
        let Some(id) = text_field(raw, "id") else {
            continue;
        };
        if !seen.insert(id) || !set {
            continue;
        }
        kept.push(raw);
        if kept.len() >= want {
            break;
        }
    }
    let mut out: Vec<(RunRecord, u64, u64)> = Vec::with_capacity(kept.len());
    for raw in kept {
        let Ok(Line::Set {
            rec,
            mtime_ns,
            size,
            ..
        }) = serde_json::from_str::<Line>(raw)
        else {
            return None;
        };
        let mut rec = *rec;
        rec.loaded_from = Some(runs_dir().join(&rec.id));
        out.push((rec, mtime_ns, size));
    }
    out.sort_by(|a, b| {
        b.0.started
            .cmp(&a.0.started)
            .then_with(|| b.0.id.cmp(&a.0.id))
    });
    out.truncate(n);
    // A row is shown only as its record on the disk still is: the line
    // was written with the record's (mtime, size), and a run's index line
    // can reach the disk with another run's flush while its record does
    // not (a run that burns nothing flushes neither). One `stat` per row
    // shown; any difference, or a record that cannot be stat'ed, sends the
    // caller to the full listing, which reads the record.
    for (rec, mtime_ns, size) in &out {
        let dir = rec.loaded_from.as_deref()?;
        if *mtime_ns == 0 || stat_run_json(dir) != Some((*mtime_ns, *size)) {
            return None;
        }
    }
    Some(out.into_iter().map(|(rec, _, _)| rec).collect())
}

#[cfg(test)]
thread_local! {
    /// How many bytes of the index this thread has read for a start.
    static INDEX_BYTES_READ: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// How many times this thread has looked into a run's folder for what
    /// a line caches of it: the pin file, `run.json`'s time and size, the
    /// `box` folder, as a writer of the whole index reads them.
    static FOLDER_LOOKS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// How many times this thread has listed the runs folder's names to
    /// hold them against the index.
    static NAME_LISTS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The index's bytes `from..to`.
fn read_range(f: &mut fs::File, from: u64, to: u64) -> Option<Vec<u8>> {
    let n = usize::try_from(to.checked_sub(from)?).ok()?;
    let mut buf = vec![0u8; n];
    f.seek(SeekFrom::Start(from)).ok()?;
    f.read_exact(&mut buf).ok()?;
    #[cfg(test)]
    INDEX_BYTES_READ.with(|c| c.set(c.get() + n as u64));
    Some(buf)
}

/// What a start has to go on: the mark, and the lines of the index the
/// script files may not account for. One look serves both things a start
/// asks ([`Start::last_good`], [`Start::boxed`]).
pub(crate) struct Start {
    mark: Mark,
    /// Whole lines of the index, in its order: the lines past the mark
    /// (none, but for a line another run or an older cig has just added),
    /// and before them, behind a mark from before this boot, the index's
    /// last 64 KiB, read again.
    pending: String,
    /// Where in `pending` the lines past the mark begin. More than 0 only
    /// behind a mark from before this boot.
    past: usize,
    /// Which file the index is, and when it was last written.
    index: (u64, u64),
    /// The runs folder's stamp now, and which folder it is.
    now: (u64, u64),
    home: u64,
    /// The script files cannot be used (they could not be brought level,
    /// or were given up on): the index's own text answers.
    by_text: bool,
}

impl Start {
    /// A home that has run nothing.
    fn empty() -> Start {
        Start {
            mark: Mark::empty(),
            pending: String::new(),
            past: 0,
            index: (0, 0),
            now: (0, 0),
            home: 0,
            by_text: false,
        }
    }

    /// A home whose script files cannot be used.
    fn by_text() -> Start {
        Start {
            by_text: true,
            ..Start::empty()
        }
    }

    /// Behind a mark from before this boot: the runs whose last line there
    /// calls them running. No run lived through the boot, so each of them
    /// was cut short, or its last line never reached the disk.
    fn were_running(&self) -> Vec<String> {
        if self.past == 0 {
            return Vec::new();
        }
        let mut last = std::collections::BTreeMap::new();
        for line in self.pending[..self.past]
            .lines()
            .filter_map(runs_good::said)
        {
            match line {
                Said::Set { id, running, .. } => last.insert(id, running),
                Said::Rm { id } => last.insert(id, false),
                Said::Box { .. } | Said::Blank => None,
            };
        }
        last.into_iter()
            .filter(|(_, running)| *running)
            .map(|(id, _)| id.to_string())
            .collect()
    }
}

/// What a look at the mark, the index and the runs folder finds, with no
/// lock taken and nothing written.
enum Seen {
    /// The script files account for the index up to the mark, the lines
    /// past it are whole, and the runs folder is as the last of them (or
    /// the mark) left it.
    Level(Start),
    /// As `Level`, but for the runs folder, which is not as the index's
    /// last line left it: a folder came or went with no line.
    Stamp(Start),
    /// No index and no run folder.
    Empty,
    /// Anything else. It is brought level under the lock ([`Held::level`]).
    Off,
}

/// Does a link count count? A filesystem that keeps none gives every
/// directory 1.
fn counts(n: u64) -> bool {
    cfg!(not(unix)) || n >= 2
}

/// Is the runs folder (`now`) as the index's last line, or the mark, left
/// it (`was`)? A stamp of 0 is no stamp (a line from cig 1.20.0, or no
/// runs folder at all). A mark that was copied with its home (`same_home`
/// false) is not held to the folder's time, which a copy changes, but to
/// its count of run folders, which a copy keeps.
fn agree(same_home: bool, was: (u64, u64), now: (u64, u64)) -> bool {
    if same_home || was.0 == 0 || now.0 == 0 {
        return was == now;
    }
    !(counts(was.1) && counts(now.1)) || was.1 == now.1
}

/// The runs folder holds nothing.
fn no_run_folder() -> bool {
    fs::read_dir(runs_dir()).map_or(true, |mut it| it.next().is_none())
}

fn look() -> Seen {
    let mark = runs_good::read_mark();
    let (now, home) = dir_look();
    let meta = match fs::metadata(path()) {
        Ok(m) => Some(m),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(_) => return Seen::Off,
    };
    let Some(meta) = meta.filter(|m| m.len() > 0) else {
        // No index, or an empty one: a home that has run nothing, or one
        // whose index is gone and has to be made from its folders.
        return if no_run_folder() {
            Seen::Empty
        } else {
            Seen::Off
        };
    };
    let len = meta.len();
    let index = (file_id(&meta), runs_good::mtime_ns(&meta));
    let Some((mark, before_boot)) = mark else {
        return Seen::Off;
    };
    let same_home = mark.home == home;
    let seen = |mark: Mark, pending: String, past: usize, stamp: (u64, u64)| {
        let level = agree(same_home, stamp, now);
        let start = Start {
            mark,
            pending,
            past,
            index,
            now,
            home,
            by_text: false,
        };
        if level {
            Seen::Level(start)
        } else {
            Seen::Stamp(start)
        }
    };
    // The index is the file the mark was written for, as long as it was
    // and not written since, and the mark is of this boot: none of the
    // index is read.
    if !before_boot
        && same_home
        && mark.len == len
        && (mark.index, mark.index_mtime) == index
        && index.1 != 0
    {
        let stamp = mark.dir;
        return seen(mark, String::new(), 0, stamp);
    }
    let Ok(tail) = hex::decode(&mark.tail) else {
        return Seen::Off;
    };
    let n = tail.len() as u64;
    if (same_home && mark.index != index.0)
        || mark.len == 0
        || mark.len > len
        || n != mark.len.min(runs_good::MARK_TAIL as u64)
    {
        return Seen::Off;
    }
    // One read: the mark's bytes and whatever was appended past them, and
    // behind a mark from before this boot the 64 KiB before it as well.
    // The system may have kept that mark and lost a script file written
    // just before it; the lines say what the files should.
    let back = if before_boot {
        runs_good::UNSETTLED.max(n)
    } else {
        n
    };
    let from = mark.len.saturating_sub(back);
    let Some(bytes) = fs::File::open(path())
        .ok()
        .and_then(|mut f| read_range(&mut f, from, len))
    else {
        return Seen::Off;
    };
    let at_mark = (mark.len - from) as usize;
    if bytes[at_mark - tail.len()..at_mark] != tail[..] {
        return Seen::Off;
    }
    // The lines read again begin where a line begins: after the first
    // newline of what was read, or at the index's own start.
    let again = if !before_boot {
        at_mark
    } else if from == 0 {
        0
    } else {
        bytes[..at_mark]
            .iter()
            .position(|b| *b == b'\n')
            .map_or(at_mark, |at| at + 1)
    };
    let Ok(pending) = String::from_utf8(bytes[again..].to_vec()) else {
        return Seen::Off;
    };
    let past = at_mark - again;
    // An append that is not whole: in flight, or cut short.
    if !pending.is_empty() && !pending.ends_with('\n') {
        return Seen::Off;
    }
    if pending.lines().any(|raw| runs_good::said(raw).is_none()) {
        return Seen::Off;
    }
    let stamp = pending[past..]
        .lines()
        .rev()
        .find_map(runs_good::stamp_of)
        .unwrap_or(mark.dir);
    seen(mark, pending, past, stamp)
}

/// What a start goes on, brought level first where it is not. Where that
/// cannot be done (the home cannot be written, or its script files were
/// given up on), the index's text answers and no repair is tried.
pub(crate) fn start() -> Start {
    match look() {
        // Lines the files do not account for, and files that were given
        // up on: the mark will not move over those lines, so they are
        // not folded here start after start.
        Seen::Level(level) if !level.pending.is_empty() && runs_good::refused() => {
            return Start::by_text();
        }
        // The first look after a boot, with a run in the index's last lines
        // that never ended there: its record is asked, under the lock.
        Seen::Level(level) if !level.were_running().is_empty() => {}
        Seen::Level(level) => return level,
        Seen::Empty => return Start::empty(),
        Seen::Stamp(_) | Seen::Off => {}
    }
    // Under the lock: whoever was in the middle of an append, or of making
    // or removing a run's folder, has finished by the time the lock is had,
    // and `level` looks again first.
    if !runs_good::refused() && hold().ok().and_then(|held| held.level()).is_some() {
        match look() {
            Seen::Level(level) => return level,
            Seen::Empty => return Start::empty(),
            Seen::Stamp(_) | Seen::Off => {}
        }
    }
    Start::by_text()
}

/// The runs flagged as possibly holding box layers, or `None` when the
/// folder scan must stand in. Every start asks (`sweep_dead_layers`): the
/// answer is in the mark (#299).
pub fn boxed_runs() -> Option<Vec<String>> {
    start().boxed()
}

/// The index lock, held. Every write of the index, the script files and
/// the mark is made by its holder.
struct Held {
    _lock: fs::File,
}

/// Take the index lock, making the home when it is not there. A home that
/// is there is left as it is: what its permissions have to be is
/// `ensure_private`'s to say, once a run and by the `tin_perms` setting.
fn hold() -> io::Result<Held> {
    let lock = match exclusive_lock(&lock_path()) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let home = home_dir();
            fs::create_dir_all(&home)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&home, fs::Permissions::from_mode(0o700));
            }
            exclusive_lock(&lock_path())?
        }
        taken => taken?,
    };
    Ok(Held { _lock: lock })
}

/// The script's good runs as the whole index on the disk names them.
fn candidates_on_disk(script: &str) -> Option<Vec<Best>> {
    let text = fs::read_to_string(path()).ok()?;
    Some(runs_good::candidates(script, &text))
}

impl Held {
    /// Bring the script files and the mark level with the index, and the
    /// index with the runs folder, and return the mark: it stands at the
    /// index's end. `None` when that could not be done; the mark is then
    /// left where it was, so nothing claims more than the files hold.
    fn level(&self) -> Option<Mark> {
        match look() {
            Seen::Empty => Some(Mark::empty()),
            Seen::Level(level) if level.pending.is_empty() => Self::fold(level).ok(),
            // There is something to write, and the script files were
            // given up on: they are not tried again here.
            _ if runs_good::refused() => None,
            Seen::Level(level) => {
                let ended = Self::ended(&level.were_running());
                match Self::fold(level) {
                    Ok(mark) if ended.is_empty() => self.written(mark),
                    Ok(mark) => self.append_all(mark, &ended),
                    Err(e) => self.mend(&e),
                }
            }
            Seen::Stamp(level) => self.names(level),
            Seen::Off => self.repair(),
        }
    }

    /// The mark of a look moved over its lines, with the lines folded
    /// into the script files: an older cig's lines, a writer's that
    /// stopped between its line and its mark, and behind a mark from
    /// before this boot the lines read again. A run is folded by its last
    /// line there, so a line that was true once and is not any more (a
    /// run's start, a run since unburned) is never written. The mark is
    /// returned, not yet written.
    fn fold(level: Start) -> io::Result<Mark> {
        // The mark as this home has it now: one that came with a copy of
        // the home is of this index and this folder from here on.
        let mut mark = level.mark;
        (mark.index, mark.index_mtime) = level.index;
        mark.dir = level.now;
        mark.home = level.home;
        let lines: Vec<Said<'_>> = level
            .pending
            .lines()
            .map(|raw| runs_good::said(raw).ok_or(io::ErrorKind::InvalidData))
            .collect::<Result<_, _>>()?;
        let mut last = std::collections::HashMap::new();
        for (at, line) in lines.iter().enumerate() {
            if let Said::Set { id, .. } | Said::Rm { id } = line {
                last.insert(*id, at);
            }
        }
        for (at, line) in lines.iter().enumerate() {
            runs_good::fold_boxed(&mut mark.boxed, line);
            if let Said::Set { id, .. } = line {
                if last.get(id) == Some(&at) {
                    runs_good::fold_entry(line, &mut candidates_on_disk)?;
                }
            }
        }
        mark.advance(&level.pending.as_bytes()[level.past..]);
        Ok(mark)
    }

    /// Write the mark; where it cannot be written, mend the store.
    fn written(&self, mark: Mark) -> Option<Mark> {
        match runs_good::write_mark(&mark) {
            Ok(()) => Some(mark),
            Err(e) => self.mend(&e),
        }
    }

    /// A script file or the mark could not be written. Where making the
    /// store again can mend that, it is made again.
    fn mend(&self, e: &io::Error) -> Option<Mark> {
        if runs_good::mends(e) {
            self.remake()
        } else {
            None
        }
    }

    /// The script files cannot be written (a file or a folder in
    /// `runs-good` is another user's, or is no file). One such file must
    /// not hold the mark back for every script, so the folder is moved
    /// aside whole and made again from the index's text: once. Where a
    /// folder moved aside earlier is still there, or the new one cannot
    /// be made either, that is written down beside the home's index
    /// (`runs-good.refused`): from then on a start answers from the
    /// index's text and tries no repair, and `cig doctor` says so.
    fn remake(&self) -> Option<Mark> {
        if runs_good::refused() {
            return None;
        }
        let bytes = fs::read(path()).ok()?;
        let replayed = runs_good::replay(std::str::from_utf8(&bytes).ok()?)?;
        let made = runs_good::set_aside()
            .and_then(|()| runs_good::rebuild(&replayed.good))
            .and_then(|()| {
                let mark = Self::mark_of(&replayed, &bytes)?;
                runs_good::write_mark(&mark).map(|()| mark)
            });
        if made.is_err() {
            runs_good::refuse();
        }
        made.ok()
    }

    /// The mark of an index whose text is `bytes`, replayed: at its end,
    /// with the runs folder's stamp as the index's last line has it (the
    /// folder itself is held against that by the next look).
    fn mark_of(replayed: &runs_good::Replayed<'_>, bytes: &[u8]) -> io::Result<Mark> {
        let mut mark = Mark::empty();
        mark.boxed = replayed.boxed.clone();
        mark.set_at(bytes.len() as u64, bytes);
        mark.set_index(&fs::metadata(path())?);
        mark.dir = replayed.stamp.unwrap_or((0, 0));
        mark.home = dir_look().1;
        Ok(mark)
    }

    /// The mark fits the index and only the runs folder moved: a folder
    /// came or went with no line (a run by cig 1.19 or older, a folder
    /// removed by hand, an older cig's run or prune in flight, a touch).
    /// The folder's names are listed once and held against the index's;
    /// no script file is read for it.
    fn names(&self, level: Start) -> Option<Mark> {
        let after_boot = level.past > 0;
        let mark = match Self::fold(level) {
            Ok(mark) => mark,
            Err(e) => return self.mend(&e),
        };
        let text = fs::read_to_string(path()).ok()?;
        match runs_good::replay(&text) {
            Some(replayed) => self.reconcile(mark, &replayed, after_boot),
            None => self.repair(),
        }
    }

    /// The lines of those of these runs whose own records say that they
    /// ended: the index lost the line that said so.
    fn ended<S: AsRef<str>>(running: &[S]) -> Vec<Line> {
        running
            .iter()
            .filter_map(|id| RunRecord::load(&runs_dir().join(id.as_ref())).ok())
            .filter(|rec| rec.status != "running")
            .map(|rec| set_line(&rec, false))
            .collect()
    }

    /// Append these lines, each of which moves the mark with it; where one
    /// cannot be written the mark stays where it was, and the next look
    /// repairs again.
    fn append_all(&self, mark: Mark, lines: &[Line]) -> Option<Mark> {
        let mut mark = Some(mark);
        for line in lines {
            self.append(&mut mark, line, false).ok()?;
        }
        mark
    }

    /// The mark does not fit the index. The script files are made again
    /// from the index's text, and the runs folder is held against the
    /// index as in [`Held::names`]. No run folder the index names is
    /// opened (#299).
    ///
    /// An index that is missing, or holds a line that is none of its own,
    /// cannot say what the folders hold: it is written again from them.
    fn repair(&self) -> Option<Mark> {
        let p = path();
        let mut bytes = match fs::read(&p) {
            Ok(b) => b,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(_) => return None,
        };
        // An append the system never finished (a power cut on a line that
        // was not flushed): the index is cut back to its last whole line.
        let torn = bytes.last().is_some_and(|b| *b != b'\n');
        if torn {
            let keep = bytes
                .iter()
                .rposition(|b| *b == b'\n')
                .map_or(0, |at| at + 1);
            let f = fs::OpenOptions::new().write(true).open(&p).ok()?;
            f.set_len(keep as u64).ok()?;
            bytes.truncate(keep);
        }
        // Whole lines may be gone from its end as well: where one was cut,
        // where the mark accounts for more than there is, and where the
        // mark is from before this boot.
        let lost = torn
            || runs_good::read_mark()
                .is_none_or(|(mark, before_boot)| before_boot || mark.len > bytes.len() as u64);
        let replayed = match std::str::from_utf8(&bytes) {
            Ok(text) if !text.is_empty() => runs_good::replay(text),
            _ => None,
        };
        let Some(replayed) = replayed else {
            return self.mark_from_folders();
        };
        if let Err(e) = runs_good::rebuild(&replayed.good) {
            return self.mend(&e);
        }
        let mark = Self::mark_of(&replayed, &bytes).ok()?;
        self.reconcile(mark, &replayed, lost)
    }

    /// Hold the runs folder against the index (`replayed`) where its
    /// stamp is not the index's last: list the folder's names once, give
    /// a folder the index does not name its line (its record is the one
    /// run folder opened), and a run the index names whose folder is gone
    /// its `rm` line. Where the index may have lost its last lines (`lost`:
    /// one was cut short, or the mark is from before this boot), a run it
    /// still calls running is read from its record too. Then the mark is
    /// written, with the folder's stamp as it is now.
    fn reconcile(
        &self,
        mut mark: Mark,
        replayed: &runs_good::Replayed<'_>,
        lost: bool,
    ) -> Option<Mark> {
        let (now, home) = dir_look();
        let mut lines: Vec<Line> = if lost {
            Self::ended(&replayed.running)
        } else {
            Vec::new()
        };
        if replayed.stamp != Some(now) || now.0 == 0 {
            #[cfg(test)]
            NAME_LISTS.with(|c| c.set(c.get() + 1));
            if let Ok(entries) = fs::read_dir(runs_dir()) {
                let mut there = std::collections::HashSet::new();
                let mut whole = true;
                for entry in entries {
                    let Ok(entry) = entry else {
                        whole = false;
                        continue;
                    };
                    let Ok(id) = entry.file_name().into_string() else {
                        continue;
                    };
                    if !id.starts_with('.') && !replayed.ids.contains(id.as_str()) {
                        if let Ok(rec) = RunRecord::load(&entry.path()) {
                            lines.push(set_line(&rec, false));
                        }
                    }
                    there.insert(id);
                }
                // Only a listing that was read to its end says a folder
                // is gone.
                if whole {
                    let mut gone: Vec<&str> = replayed
                        .ids
                        .iter()
                        .filter(|id| !there.contains(**id))
                        .copied()
                        .collect();
                    gone.sort_unstable();
                    lines.extend(gone.into_iter().map(|id| Line::Rm {
                        id: id.to_string(),
                        dir_mtime_ns: 0,
                        dir_nlink: 0,
                    }));
                }
            }
        }
        mark.dir = now;
        mark.home = home;
        if lines.is_empty() {
            return self.written(mark);
        }
        self.append_all(mark, &lines)
    }

    /// The index written again from the run folders, with the script
    /// files and the mark.
    fn mark_from_folders(&self) -> Option<Mark> {
        self.rebuild_from_folders(Damaged::LeftForTheListing).ok()?;
        match look() {
            Seen::Level(level) => Some(level.mark),
            Seen::Empty => Some(Mark::empty()),
            Seen::Stamp(_) | Seen::Off => None,
        }
    }

    /// Append one line: the script's file first (when the line makes a
    /// newer good run, or takes the newest away), then the line in one
    /// write, then the mark over it. `mark` is the mark at the index's end
    /// ([`Held::level`]), or `None` when the files are not level: the line
    /// is then appended and the mark left where it was, and whoever reads
    /// next folds the line in.
    ///
    /// A process that stops after the script's file and before the line
    /// leaves a file that names a run whose own record says it went
    /// through. One that stops after the line and before the mark leaves
    /// a line past the mark, which is folded again; folding is the same
    /// done twice. Nothing here is flushed but the line, when `sync` says:
    /// what a power cut does to the file and the mark is the boot rule's
    /// (`runs_good`).
    fn append(&self, mark: &mut Option<Mark>, line: &Line, sync: bool) -> io::Result<()> {
        let mut line = line.clone();
        let mut opts = fs::OpenOptions::new();
        opts.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(path())?;
        // The runs folder's stamp, read under the lock so the stamps in the
        // file only ever move forward.
        let (stamp, home) = dir_look();
        match &mut line {
            Line::Set {
                dir_mtime_ns,
                dir_nlink,
                ..
            }
            | Line::Rm {
                dir_mtime_ns,
                dir_nlink,
                ..
            } => {
                *dir_mtime_ns = stamp.0;
                *dir_nlink = stamp.1;
            }
            Line::Box { .. } => {}
        }
        let mut text = serde_json::to_string(&line)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        text.push('\n');
        let mut failed = None;
        if let Some(m) = mark.as_mut() {
            let said = line.said();
            runs_good::fold_boxed(&mut m.boxed, &said);
            failed = runs_good::fold_entry(&said, &mut candidates_on_disk).err();
        }
        // The line and its newline in one write: a reader never finds an
        // index that ends mid-line while a writer is alive.
        f.write_all(text.as_bytes())?;
        if sync {
            f.sync_all()?;
        }
        if let (Some(m), None) = (mark.as_mut(), &failed) {
            m.advance(text.as_bytes());
            m.dir = stamp;
            m.home = home;
            failed = f
                .metadata()
                .and_then(|meta| {
                    m.set_index(&meta);
                    runs_good::write_mark(m)
                })
                .err();
        }
        if let Some(e) = failed {
            // The files are not level with the line. They are made again
            // where that mends it; else the mark stays where it was.
            *mark = self.mend(&e);
        }
        Ok(())
    }
}

/// Append one line under the exclusive index lock, fsync, release.
fn append(line: &Line) -> io::Result<()> {
    append_with(line, true)
}

/// `append`, with the fsync only when `sync` says.
fn append_with(line: &Line, sync: bool) -> io::Result<()> {
    let held = hold()?;
    let mut mark = held.level();
    held.append(&mut mark, line, sync)
}

/// A blocking exclusive advisory lock on `lock_path`. The file is created
/// if it does not exist.
pub(crate) fn exclusive_lock(path: &Path) -> io::Result<fs::File> {
    #[cfg(unix)]
    {
        use std::os::unix::io::AsRawFd;
        let f = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path)?;
        // SAFETY: flock on a descriptor this handle owns.
        let rc = unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX) };
        if rc == 0 {
            Ok(f)
        } else {
            Err(io::Error::last_os_error())
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Spin on a sharing violation: Windows has no blocking flock
        // equivalent and we are serialising index writers, not waiting
        // on a human.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            match fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .share_mode(0)
                .open(path)
            {
                Ok(f) => return Ok(f),
                Err(e) if e.raw_os_error() == Some(32) => {
                    if std::time::Instant::now() >= deadline {
                        return Err(e);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(e) => return Err(e),
            }
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Scripts, by the hash their records carry: 64 hex digits each. `ZZZ`
    /// is a script that never ran.
    const AAA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const BBB: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    const CCC: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
    const DDD: &str = "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";
    const ZZZ: &str = "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff";

    /// The index lock makes the home it needs, private from the start, and
    /// leaves one that is there as its owner has it: `tin_perms = off`
    /// says so of every run, and this is taken twice in each.
    #[cfg(unix)]
    #[test]
    fn the_lock_makes_a_home_that_is_missing_and_touches_none_that_is_there() {
        use std::os::unix::fs::PermissionsExt;
        let _home = Home::new();
        let home = home_dir();
        let mode = || fs::metadata(&home).unwrap().permissions().mode() & 0o777;
        assert!(!home.exists());
        drop(hold().unwrap());
        assert_eq!(mode(), 0o700);
        fs::set_permissions(&home, fs::Permissions::from_mode(0o750)).unwrap();
        drop(hold().unwrap());
        assert_eq!(mode(), 0o750);
    }

    /// A torn index file (no trailing newline: a crashed append) is a
    /// cache miss — `read_index_as_map` returns `InvalidData` — not a
    /// silent accept of the lines before the tear. The full folder
    /// scan the `list()` caller falls through to is covered by the CLI
    /// test `runs_index_survives_a_crash`.
    #[test]
    fn a_torn_tail_line_reads_as_invalid_data() {
        let tmp = tempfile::tempdir().unwrap();
        let _g = crate::burn::test_env_lock();
        let old = std::env::var_os("CIGSCRIPT_HOME");
        std::env::set_var("CIGSCRIPT_HOME", tmp.path().join("home"));
        let home = tmp.path().join("home");
        fs::create_dir_all(&home).unwrap();
        let p = path();
        fs::write(&p, "{\"op\":\"set\",\"id\":\"half").unwrap();
        let e = read_index_as_map().expect_err("torn index is a cache miss");
        assert_eq!(e.kind(), io::ErrorKind::InvalidData);
        match old {
            Some(v) => std::env::set_var("CIGSCRIPT_HOME", v),
            None => std::env::remove_var("CIGSCRIPT_HOME"),
        }
    }

    /// A run left "running" by a process that died is told to be
    /// interrupted once: the verdict is kept in the index, and the next
    /// listing does not ask the system about that pid again (cigo#119: on
    /// Windows each ask was a PowerShell start, per dead record, per listing).
    /// A scratch home for the length of a test, and the old one back
    /// after it.
    struct Home {
        _tmp: tempfile::TempDir,
        _guard: std::sync::MutexGuard<'static, ()>,
        old: Option<std::ffi::OsString>,
    }

    impl Home {
        fn new() -> Home {
            let tmp = tempfile::tempdir().unwrap();
            let guard = crate::burn::test_env_lock();
            let old = std::env::var_os("CIGSCRIPT_HOME");
            std::env::set_var("CIGSCRIPT_HOME", tmp.path().join("home"));
            Home {
                _tmp: tmp,
                _guard: guard,
                old,
            }
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            match self.old.take() {
                Some(v) => std::env::set_var("CIGSCRIPT_HOME", v),
                None => std::env::remove_var("CIGSCRIPT_HOME"),
            }
        }
    }

    /// A finished run, saved: its folder, its record and its index line.
    fn saved(n: u32) -> RunRecord {
        let mut rec = RunRecord::damaged(
            &format!("20260101T{:06}-{:06x}", n, n),
            &io::Error::other("stub"),
        );
        rec.format = crate::burn::runs::RECORD_FORMAT;
        rec.status = "ok".to_string();
        rec.started = format!("2026-01-01T00:{:02}:{:02}.000Z", n / 60 % 60, n % 60);
        rec.error = None;
        rec.save().unwrap();
        rec
    }

    /// How many bytes of the index a start reads for `boxed_runs`, and
    /// what it says.
    fn asked() -> (u64, Option<Vec<String>>) {
        let before = INDEX_BYTES_READ.with(std::cell::Cell::get);
        let flagged = boxed_runs();
        (
            INDEX_BYTES_READ.with(std::cell::Cell::get) - before,
            flagged,
        )
    }

    /// The mark as it is on the disk: its first line.
    fn mark_json() -> serde_json::Value {
        let text = fs::read_to_string(runs_good::mark_path()).unwrap();
        serde_json::from_str(text.lines().next().unwrap()).unwrap()
    }

    /// The mark stands at the index's end.
    fn assert_mark_at_the_end() {
        let len = fs::metadata(path()).unwrap().len();
        assert_eq!(mark_json()["len"].as_u64(), Some(len), "the mark's length");
    }

    /// A record saved as a cig up to 1.25.0 saves it: the folder, the
    /// record, then one line appended with the runs folder's stamp, and
    /// nothing beside the index.
    fn saved_by_an_older_cig(rec: &RunRecord) {
        let dir = runs_dir().join(&rec.id);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("run.json"),
            serde_json::to_string_pretty(rec).unwrap(),
        )
        .unwrap();
        let mut line = set_line(rec, false);
        let stamp = dir_stamp();
        if let Line::Set {
            dir_mtime_ns,
            dir_nlink,
            ..
        } = &mut line
        {
            *dir_mtime_ns = stamp.0;
            *dir_nlink = stamp.1;
        }
        let mut f = fs::OpenOptions::new().append(true).open(path()).unwrap();
        f.write_all(serde_json::to_string(&line).unwrap().as_bytes())
            .unwrap();
        f.write_all(b"\n").unwrap();
    }

    /// A run of `script`, not saved.
    fn record_of(n: u32, script: &str, status: &str) -> RunRecord {
        let mut rec = RunRecord::damaged(
            &format!("20260101T{:06}-{:06x}", n, n),
            &io::Error::other("stub"),
        );
        rec.format = crate::burn::runs::RECORD_FORMAT;
        rec.version = "1.25.0".to_string();
        rec.script_sha256 = script.to_string();
        rec.status = status.to_string();
        rec.mode = "run".to_string();
        rec.started = format!("2026-01-01T00:{:02}:{:02}.000Z", n / 60 % 60, n % 60);
        rec.error = None;
        rec
    }

    #[test]
    fn a_start_reads_the_same_bytes_whatever_the_index_holds() {
        let _home = Home::new();
        let scripts = [AAA, BBB, CCC];
        let mut reads = Vec::new();
        let mut n: u32 = 0;
        for size in [3u32, 60, 600] {
            while n < size {
                run_of(n, scripts[n as usize % 3], "ok");
                n += 1;
            }
            let (for_the_sweep, flagged) = asked();
            assert_eq!(flagged, Some(vec![]));
            let files = runs_good::ENTRY_READS.with(std::cell::Cell::get);
            let (for_the_script, hit) = last_good_of(BBB);
            let newest = (0..size).rev().find(|m| m % 3 == 1).unwrap();
            assert_eq!(hit, Some(format!("20260101T{newest:06}-{newest:06x}")));
            let (for_no_script, none) = last_good_of(ZZZ);
            assert_eq!(none, None);
            reads.push((
                for_the_sweep,
                for_the_script,
                for_no_script,
                runs_good::ENTRY_READS.with(std::cell::Cell::get) - files,
            ));
        }
        let len = fs::metadata(path()).unwrap().len();
        assert!(len > 150 * 1024, "an index of {len} bytes");
        // Nothing of the index each time, and one script file a script
        // asked about.
        assert_eq!(reads, vec![(0, 0, 0, 2); 3]);
        assert_mark_at_the_end();
        // A run's folder is made under the lock with its line: no save
        // left the runs folder ahead of the index.
        assert_eq!(name_lists(), 0);
    }

    #[test]
    fn an_appending_run_never_rewrites_the_index() {
        let _home = Home::new();
        let mut lines = 0;
        for n in 0..400 {
            // A start line and an end line a run, as `cig run` writes them.
            let mut rec = record_of(n, AAA, "running");
            rec.save_unsynced().unwrap();
            rec.status = "ok".to_string();
            rec.save_unsynced().unwrap();
            lines += 2;
        }
        let len = fs::metadata(path()).unwrap().len();
        assert!(len > 4 * COMPACT_SLACK, "an index of {len} bytes");
        assert_eq!(line_count(), Some(lines), "no append compacted");
        assert!(!fresh_size_path().exists());
        // Where nobody waits for a script, it is compacted: once.
        assert!(grown());
        compact_if_grown().unwrap();
        assert_eq!(line_count(), Some(400));
        assert!(!grown());
        assert_mark_at_the_end();
        assert_eq!(
            last_good_of(AAA),
            (0, Some("20260101T000399-00018f".to_string()))
        );
        // And a full listing does the same when the index has grown again.
        for n in 400..900 {
            let mut rec = record_of(n, AAA, "running");
            rec.save_unsynced().unwrap();
            rec.status = "ok".to_string();
            rec.save_unsynced().unwrap();
        }
        assert!(grown());
        assert_eq!(list().unwrap().len(), 900);
        assert_eq!(line_count(), Some(900));
    }

    /// The mark's file, made older than this boot.
    #[cfg(target_os = "linux")]
    fn the_mark_is_from_before_this_boot() {
        let long_ago = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        fs::File::options()
            .write(true)
            .open(runs_good::mark_path())
            .unwrap()
            .set_modified(long_ago)
            .unwrap();
    }

    /// The review's finding 1. What a power cut can leave of a run that
    /// burned nothing: the index with the run's line (another run's flush
    /// carried it), the mark over that line, and the script's file as it
    /// was before the run. A cut is followed by a boot, so the mark is
    /// older than the boot.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_mark_from_before_this_boot_does_not_cover_the_indexs_last_lines() {
        let _home = Home::new();
        // More index than the 64 KiB such a mark does not cover.
        for n in 0..300 {
            run_of(n, BBB, "ok");
        }
        let len = fs::metadata(path()).unwrap().len();
        assert!(len > runs_good::UNSETTLED + 32 * 1024, "{len}");
        let older = run_of(300, AAA, "ok").id;
        let file = runs_good::dir().join("aa").join(AAA);
        let earlier = fs::read(&file).unwrap();
        let newest = run_of(301, AAA, "ok").id;
        // A run that was unburned after it went through, in those lines:
        // its good line is there, and is not its last.
        let unburned = run_of(302, CCC, "ok").id;
        run_of(302, CCC, "unburned");
        fs::write(&file, &earlier).unwrap();
        let mark = fs::read(runs_good::mark_path()).unwrap();
        // In the boot the mark was written in, it is believed: this is
        // the state nothing can tell from a right one.
        assert_eq!(last_good_of(AAA), (0, Some(older)));
        the_mark_is_from_before_this_boot();
        // The start reads the index's last 64 KiB (no more), finds the
        // run there, and writes nothing.
        let (read, hit) = last_good_of(AAA);
        assert_eq!(hit, Some(newest.clone()));
        assert!(
            (runs_good::UNSETTLED - 1024..=runs_good::UNSETTLED).contains(&read),
            "read {read} of {len}"
        );
        assert_eq!(last_good_of(CCC).1, None, "not {unburned}");
        assert_eq!(fs::read(runs_good::mark_path()).unwrap(), mark);
        assert_eq!(fs::read(&file).unwrap(), earlier);
        // The next writer folds those lines into the files and writes the
        // mark anew: a start reads nothing of the index again.
        run_of(303, DDD, "ok");
        assert_eq!(last_good_of(AAA), (0, Some(newest)));
        assert_eq!(last_good_of(CCC), (0, None));
        assert_mark_at_the_end();
    }

    /// What a power cut takes from the index's end: a run's line that says
    /// how it ended. The run's record is on the disk, its first line in the
    /// index too, and the mark is of either time.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_last_line_that_a_power_cut_took_is_found_by_the_first_look_after_the_boot() {
        for the_mark_was_lost_too in [false, true] {
            let _home = Home::new();
            let earlier = run_of(0, AAA, "ok").id;
            let mut rec = record_of(1, AAA, "running");
            rec.save_unsynced().unwrap();
            let index = fs::read(path()).unwrap();
            let mark = fs::read(runs_good::mark_path()).unwrap();
            let file = runs_good::dir().join("aa").join(AAA);
            let good = fs::read(&file).unwrap();
            rec.status = "ok".to_string();
            rec.save().unwrap();
            assert_eq!(last_good_of(AAA).1, Some(rec.id.clone()));
            // The cut, and the boot behind it.
            fs::write(path(), &index).unwrap();
            fs::write(&file, &good).unwrap();
            if the_mark_was_lost_too {
                fs::write(runs_good::mark_path(), &mark).unwrap();
            }
            the_mark_is_from_before_this_boot();
            assert_eq!(last_good_of(AAA).1, Some(rec.id.clone()), "not {earlier}");
            let lines = index.iter().filter(|b| **b == b'\n').count();
            assert_eq!(line_count(), Some(lines + 1), "the line is written anew");
            assert_mark_at_the_end();
            // The next start is an ordinary one.
            assert_eq!(last_good_of(AAA), (0, Some(rec.id.clone())));
            // A run that the cut ended itself is asked for once, and no more.
            record_of(2, AAA, "running").save_unsynced().unwrap();
            the_mark_is_from_before_this_boot();
            let lines = line_count();
            assert_eq!(last_good_of(AAA).1, Some(rec.id.clone()));
            assert_eq!(line_count(), lines);
            assert_eq!(last_good_of(AAA), (0, Some(rec.id.clone())));
        }
    }

    /// The review's finding 3: a run's folder goes and its `rm` line is
    /// written under one hold of the lock, so a start beside a prune
    /// waits for the line and finds nothing to repair. And where a folder
    /// did go with no line, its names are listed and no script file is
    /// read for it.
    #[test]
    fn a_start_beside_a_removal_waits_for_its_line_and_repairs_nothing() {
        let _home = Home::new();
        let ids: Vec<String> = (0..20)
            .map(|n| run_of(n, [AAA, BBB][n as usize % 2], "ok").id)
            .collect();
        let dir = runs_dir().join(&ids[3]);
        let (said, heard) = std::sync::mpsc::channel();
        let mut beside = None;
        remove_with(&ids[3], || {
            fs::remove_dir_all(&dir)?;
            // A start now: the folder is gone and its line is not written.
            beside = Some(std::thread::spawn(move || {
                let flagged = boxed_runs();
                let _ = said.send(());
                (
                    flagged,
                    NAME_LISTS.with(std::cell::Cell::get),
                    runs_good::ENTRY_READS.with(std::cell::Cell::get),
                )
            }));
            std::thread::sleep(std::time::Duration::from_millis(400));
            assert!(heard.try_recv().is_err(), "the start did not wait");
            Ok(())
        })
        .unwrap();
        // It went on when the line was there, listed no name and read no
        // script file.
        assert_eq!(beside.unwrap().join().unwrap(), (Some(vec![]), 0, 0));
        assert!(fs::read_to_string(path())
            .unwrap()
            .contains(&format!("{{\"op\":\"rm\",\"id\":\"{}\"", ids[3])));
        assert_mark_at_the_end();
        // A folder that goes with no line (removed by hand): the names
        // are listed, the run gets its `rm` line, and no script file is
        // read, however many scripts the home has.
        fs::remove_dir_all(runs_dir().join(&ids[5])).unwrap();
        let (names, files) = (
            name_lists(),
            runs_good::ENTRY_READS.with(std::cell::Cell::get),
        );
        assert_eq!(asked().1, Some(vec![]));
        assert_eq!(name_lists(), names + 1);
        assert_eq!(runs_good::ENTRY_READS.with(std::cell::Cell::get), files);
        assert!(fs::read_to_string(path())
            .unwrap()
            .contains(&format!("{{\"op\":\"rm\",\"id\":\"{}\"", ids[5])));
        assert_eq!(live_count(), Some(18));
        assert_eq!(asked(), (0, Some(vec![])));
        assert_eq!(name_lists(), names + 1);
    }

    /// Gives a folder and a file their modes back when the test ends, so
    /// its scratch folder can be removed.
    #[cfg(unix)]
    struct Modes(Vec<(PathBuf, u32)>);

    #[cfg(unix)]
    impl Drop for Modes {
        fn drop(&mut self) {
            use std::os::unix::fs::PermissionsExt;
            for (p, mode) in &self.0 {
                let _ = fs::set_permissions(p, fs::Permissions::from_mode(*mode));
            }
        }
    }

    /// The review's finding 4: a start whose script's file names a run
    /// that does not confirm writes nothing.
    #[test]
    fn a_start_never_writes_a_scripts_file() {
        let _home = Home::new();
        let ids: Vec<String> = (0..3).map(|n| run_of(n, AAA, "ok").id).collect();
        let file = runs_good::dir().join("aa").join(AAA);
        let before = fs::read(&file).unwrap();
        let hit = last_good_candidates(AAA, |id| (id != ids[2]).then(|| id.to_string()));
        assert_eq!(hit, Some(Some(ids[1].clone())));
        assert_eq!(fs::read(&file).unwrap(), before);
    }

    #[test]
    fn an_append_waits_for_the_index_lock() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let _home = Home::new();
        let id = saved(0).id;
        let lines = line_count().unwrap();
        // Another writer holds the lock: the append does not happen.
        let held = hold().unwrap();
        let done = std::sync::Arc::new(AtomicBool::new(false));
        let said = done.clone();
        let writer = std::thread::spawn(move || {
            mark_boxed(&id, true);
            said.store(true, Ordering::SeqCst);
        });
        std::thread::sleep(std::time::Duration::from_millis(400));
        assert!(
            !done.load(Ordering::SeqCst),
            "a line was appended while another writer held the lock"
        );
        assert_eq!(line_count(), Some(lines));
        // Let go, and it does.
        drop(held);
        writer.join().unwrap();
        assert_eq!(line_count(), Some(lines + 1));
        assert_mark_at_the_end();
    }

    #[test]
    fn a_flag_is_found_in_the_mark_and_in_a_line_past_it() {
        let _home = Home::new();
        let ids: Vec<String> = (0..6).map(|n| saved(n).id).collect();
        // Flagged by this cig: the mark holds it.
        mark_boxed(&ids[1], true);
        assert_eq!(boxed_runs(), Some(vec![ids[1].clone()]));
        assert!(mark_json()["boxed"].to_string().contains(&ids[1]));
        // Flagged by a line past the mark (an older cig's): folded in by
        // the start that reads it, which writes nothing.
        let before = fs::read(runs_good::mark_path()).unwrap();
        let mut f = fs::OpenOptions::new().append(true).open(path()).unwrap();
        f.write_all(format!("{{\"op\":\"box\",\"id\":\"{}\",\"on\":true}}\n", ids[4]).as_bytes())
            .unwrap();
        drop(f);
        assert_eq!(boxed_runs(), Some(vec![ids[1].clone(), ids[4].clone()]));
        assert_eq!(fs::read(runs_good::mark_path()).unwrap(), before);
        // A flag the mark holds comes off by a line after it,
        mark_boxed(&ids[1], false);
        assert_eq!(boxed_runs(), Some(vec![ids[4].clone()]));
        assert_mark_at_the_end();
        // and a run that is removed is flagged no longer.
        fs::remove_dir_all(runs_dir().join(&ids[4])).unwrap();
        remove(&ids[4]);
        assert_eq!(boxed_runs(), Some(vec![]));
        // A record that says so itself (the index written afresh from
        // the folders carries the flag in the run's own line).
        fs::create_dir_all(runs_dir().join(&ids[2]).join("box")).unwrap();
        rebuild_from_folders().unwrap();
        assert_eq!(boxed_runs(), Some(vec![ids[2].clone()]));
        assert_mark_at_the_end();
        // A compaction carries it.
        compact().unwrap();
        assert_eq!(boxed_runs(), Some(vec![ids[2].clone()]));
    }

    #[test]
    fn a_mark_that_is_not_of_this_index_is_not_believed() {
        let _home = Home::new();
        let ids: Vec<String> = (0..5).map(|n| run_of(n, AAA, "ok").id).collect();
        mark_boxed(&ids[0], true);
        assert_eq!(boxed_runs(), Some(vec![ids[0].clone()]));
        let good = fs::read_to_string(runs_good::mark_path()).unwrap();
        let len = fs::metadata(path()).unwrap().len();
        // Each of these says another run is flagged: cut short, not a
        // mark, with a checksum that is not its line's; and, whole, of
        // another file, of another time, past the index's end, with other
        // bytes where it ends, mid-line, of another format.
        let other = |change: &dyn Fn(&mut serde_json::Value)| {
            let mut mark = mark_json();
            mark["boxed"] = serde_json::json!(["20990101T000000-ffffff"]);
            change(&mut mark);
            runs_good::mark_text(&mark.to_string())
        };
        let touched = |m: &mut serde_json::Value| {
            m["index_mtime"] = serde_json::json!(m["index_mtime"].as_u64().unwrap() + 1);
        };
        let bad = [
            good[..good.len() / 2].to_string(),
            "not a mark".to_string(),
            // Whole and of this index, but for the checksum, which is the
            // one of the mark as it was: only the checksum tells.
            format!(
                "{}\n{}\n",
                {
                    let mut mark = mark_json();
                    mark["boxed"] = serde_json::json!(["20990101T000000-ffffff"]);
                    mark
                },
                good.lines().nth(1).unwrap()
            ),
            other(&|m| m["index"] = serde_json::json!(m["index"].as_u64().unwrap() + 1)),
            other(&|m| {
                touched(m);
                m["len"] = serde_json::json!(len + 1);
            }),
            other(&|m| {
                touched(m);
                m["tail"] = serde_json::json!("00".repeat(runs_good::MARK_TAIL));
            }),
            other(&|m| {
                touched(m);
                m["len"] = serde_json::json!(len - 1);
            }),
            other(&|m| m["v"] = serde_json::json!(2)),
        ];
        for text in bad {
            fs::write(runs_good::mark_path(), &text).unwrap();
            // A script's file that is wrong, as files beside a mark that
            // is not of this index may be.
            runs_good::set_entry(
                AAA,
                Some(&Best {
                    started: "2026-01-01T00:00:01.000Z".to_string(),
                    id: ids[1].clone(),
                }),
            )
            .unwrap();
            assert_eq!(boxed_runs(), Some(vec![ids[0].clone()]), "{text}");
            assert_eq!(last_good_of(AAA).1, Some(ids[4].clone()), "{text}");
            assert_mark_at_the_end();
        }
    }

    /// How many times this thread has listed the runs folder's names.
    fn name_lists() -> u64 {
        NAME_LISTS.with(std::cell::Cell::get)
    }

    #[test]
    fn a_folder_the_index_does_not_name_is_found_by_name_and_no_other_is_opened() {
        use std::sync::atomic::Ordering;
        let _home = Home::new();
        let ids: Vec<String> = (0..40).map(|n| run_of(n, AAA, "ok").id).collect();
        assert_eq!(boxed_runs(), Some(vec![]));
        assert_eq!(name_lists(), 0);
        // A folder made behind the index, with nothing in it: the names
        // are listed once, and the next start is an ordinary one.
        fs::create_dir_all(runs_dir().join("20270101T000000-abcdef")).unwrap();
        let loads = crate::burn::runs::LOADS.load(Ordering::Relaxed);
        assert_eq!(boxed_runs(), Some(vec![]));
        assert_eq!(name_lists(), 1);
        assert_eq!(asked(), (0, Some(vec![])));
        assert_eq!(name_lists(), 1);
        // A run a cig from before the index left: its folder and record,
        // and no line. It is the script's newest good run, and it holds
        // layers. Only its record is read.
        let later = record_of(999, AAA, "ok");
        let dir = runs_dir().join(&later.id);
        fs::create_dir_all(dir.join("box")).unwrap();
        fs::write(dir.join("run.json"), serde_json::to_string(&later).unwrap()).unwrap();
        assert_eq!(last_good_of(AAA).1, Some(later.id.clone()));
        assert_eq!(name_lists(), 2);
        assert_eq!(
            crate::burn::runs::LOADS.load(Ordering::Relaxed) - loads,
            1,
            "run.json files read"
        );
        assert_eq!(boxed_runs(), Some(vec![later.id.clone()]));
        assert!(line_of(&later.id).contains("\"boxed\":true"));
        assert_eq!(name_lists(), 2);
        // A folder removed by hand: the names are listed, there is nothing
        // to add, and the script whose newest good run it was gets its next
        // from the index when the run's own record says it is gone.
        fs::remove_dir_all(&dir).unwrap();
        let confirm = |id: &str| {
            runs_dir()
                .join(id)
                .join("run.json")
                .exists()
                .then(|| id.to_string())
        };
        assert_eq!(
            last_good_candidates(AAA, confirm),
            Some(Some(ids[39].clone()))
        );
        assert_eq!(name_lists(), 3);
        // The run got its `rm` line there. A start writes no script file:
        // the script's still names the run that is gone, and the index
        // is read for the next until a compaction sets the file right.
        assert_eq!(live_count(), Some(40));
        let before = INDEX_BYTES_READ.with(std::cell::Cell::get);
        assert_eq!(
            last_good_candidates(AAA, confirm),
            Some(Some(ids[39].clone()))
        );
        assert!(INDEX_BYTES_READ.with(std::cell::Cell::get) > before);
        assert_eq!(name_lists(), 3);
        compact().unwrap();
        let before = INDEX_BYTES_READ.with(std::cell::Cell::get);
        assert_eq!(
            last_good_candidates(AAA, confirm),
            Some(Some(ids[39].clone()))
        );
        assert_eq!(INDEX_BYTES_READ.with(std::cell::Cell::get), before);
    }

    #[test]
    fn a_line_cut_short_is_cut_away_and_the_run_it_ended_is_read_from_its_record() {
        use std::sync::atomic::Ordering;
        let _home = Home::new();
        let ids: Vec<String> = (0..30).map(|n| run_of(n, AAA, "ok").id).collect();
        // A run whose start line is whole and whose end line the system
        // never finished writing: its record says it went through.
        let mut last = record_of(30, AAA, "running");
        last.save_unsynced().unwrap();
        last.status = "ok".to_string();
        let dir = runs_dir().join(&last.id);
        fs::write(
            dir.join("run.json"),
            serde_json::to_string_pretty(&last).unwrap(),
        )
        .unwrap();
        let whole = fs::read(path()).unwrap();
        let mut f = fs::OpenOptions::new().append(true).open(path()).unwrap();
        f.write_all(b"{\"op\":\"set\",\"mtime_ns\":1,\"size\":2,\"dir_mtime_ns\":3,\"dir_nli")
            .unwrap();
        drop(f);
        let loads = crate::burn::runs::LOADS.load(Ordering::Relaxed);
        let names = name_lists();
        assert_eq!(last_good_of(AAA).1, Some(last.id.clone()));
        // Only the run the index called running had its record read, and
        // no name was listed: the folder is as the last whole line left it.
        assert_eq!(crate::burn::runs::LOADS.load(Ordering::Relaxed) - loads, 1);
        assert_eq!(name_lists(), names);
        let text = fs::read(path()).unwrap();
        assert!(text.starts_with(&whole) && text.ends_with(b"\n"));
        assert!(read_index_as_map().is_ok(), "every line reads");
        assert_mark_at_the_end();
        assert_eq!(last_good_of(AAA), (0, Some(last.id)));
        let _ = ids;
    }

    #[test]
    fn a_script_file_or_an_index_line_that_does_not_read_is_never_believed() {
        let _home = Home::new();
        let ids: Vec<String> = (0..12)
            .map(|n| run_of(n, [AAA, BBB][n as usize % 2], "ok").id)
            .collect();
        let file = runs_good::dir().join("aa").join(AAA);
        assert!(file.exists());
        // The script's file: empty, cut short, not ours, naming a path.
        for bytes in [
            &b""[..],
            b"{\"started\":\"2026",
            b"\0\0\0\0",
            b"{\"started\":\"2026-01-01T00:00:00.000Z\",\"id\":\"../../x\"}",
        ] {
            fs::write(&file, bytes).unwrap();
            let (read, hit) = last_good_of(AAA);
            assert_eq!(hit, Some(ids[10].clone()), "{bytes:?}");
            assert!(read > 0, "the index was asked");
            // A start writes no script file: the index is asked again,
            // until a writer has the script's file to write.
            let (again, hit) = last_good_of(AAA);
            assert_eq!(hit, Some(ids[10].clone()), "{bytes:?}");
            assert!(again > 0);
            assert_eq!(fs::read(&file).unwrap(), bytes);
        }
        // A line that is none of the index's, past the mark: the index
        // cannot say what the folders hold, and is written again from them.
        let mut f = fs::OpenOptions::new().append(true).open(path()).unwrap();
        f.write_all(b"what is this\n").unwrap();
        drop(f);
        assert_eq!(last_good_of(BBB).1, Some(ids[11].clone()));
        assert_eq!(line_count(), Some(12));
        assert!(read_index_as_map().is_ok());
        assert_mark_at_the_end();
        // That made every script's file again, the one that did not read
        // among them.
        assert_eq!(last_good_of(AAA), (0, Some(ids[10].clone())));
        // And one that has a line's shape and is of no kind the index has.
        let mut f = fs::OpenOptions::new().append(true).open(path()).unwrap();
        f.write_all(b"{\"op\":\"what\",\"id\":\"x\"}\n").unwrap();
        drop(f);
        assert_eq!(last_good_of(AAA).1, Some(ids[10].clone()));
        assert_eq!(line_count(), Some(12));
        assert_mark_at_the_end();
    }

    /// A copy of `from` at `to`, as `cp -r` makes one: new files and new
    /// folders, with the time of the copy on each.
    fn copy_tree(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap().flatten() {
            let target = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_tree(&entry.path(), &target);
            } else {
                fs::copy(entry.path(), &target).unwrap();
            }
        }
    }

    #[test]
    fn a_copied_home_is_level_as_it_stands() {
        let home = Home::new();
        let ids: Vec<String> = (0..40)
            .map(|n| run_of(n, [AAA, BBB][n as usize % 2], "ok").id)
            .collect();
        mark_boxed(&ids[7], true);
        let copy = home._tmp.path().join("copy");
        copy_tree(&home_dir(), &copy);
        std::env::set_var("CIGSCRIPT_HOME", &copy);
        assert_ne!(
            fs::metadata(runs_dir()).map(|m| file_id(&m)).ok(),
            mark_json()["home"].as_u64(),
            "the copy's runs folder is another folder"
        );
        // The first looks in the copy: the mark's 64 bytes of the index
        // are read, the names are not listed, and nothing is written.
        let mark = fs::read(runs_good::mark_path()).unwrap();
        let (names, writes) = (
            name_lists(),
            runs_good::ENTRY_WRITES.with(std::cell::Cell::get),
        );
        let tail = runs_good::MARK_TAIL as u64;
        assert_eq!(last_good_of(AAA), (tail, Some(ids[38].clone())));
        assert_eq!(last_good_of(ZZZ), (tail, None));
        assert_eq!(asked(), (tail, Some(vec![ids[7].clone()])));
        assert_eq!(name_lists(), names);
        assert_eq!(runs_good::ENTRY_WRITES.with(std::cell::Cell::get), writes);
        assert_eq!(fs::read(runs_good::mark_path()).unwrap(), mark);
        // The first append stamps the mark for this home, and a start
        // reads nothing of the index again.
        let next = run_of(40, AAA, "ok").id;
        assert_eq!(name_lists(), names);
        assert_eq!(
            fs::metadata(runs_dir()).map(|m| file_id(&m)).ok(),
            mark_json()["home"].as_u64()
        );
        assert_eq!(last_good_of(AAA), (0, Some(next)));
        assert_eq!(last_good_of(BBB), (0, Some(ids[39].clone())));
        // A copy that came with a run folder the index does not name (one
        // more than the mark counted) has its names listed, and the run is
        // found.
        let again = home._tmp.path().join("again");
        copy_tree(&copy, &again);
        std::env::set_var("CIGSCRIPT_HOME", &again);
        let later = record_of(999, BBB, "ok");
        let dir = runs_dir().join(&later.id);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("run.json"), serde_json::to_string(&later).unwrap()).unwrap();
        assert_eq!(last_good_of(BBB).1, Some(later.id));
        assert_eq!(name_lists(), names + 1);
    }

    #[test]
    fn a_script_whose_newest_good_run_was_pruned_gets_its_next_at_the_compaction() {
        let _home = Home::new();
        let a: Vec<String> = (0..3).map(|n| run_of(n, AAA, "ok").id).collect();
        let b = run_of(3, BBB, "ok").id;
        // Pruned, as `cig runs --prune` does it: the folder, the `rm`
        // line, then one compaction for the batch.
        for id in [&a[2], &b] {
            fs::remove_dir_all(runs_dir().join(id)).unwrap();
            remove(id);
        }
        let writes = runs_good::ENTRY_WRITES.with(std::cell::Cell::get);
        compact().unwrap();
        assert_eq!(
            runs_good::ENTRY_WRITES.with(std::cell::Cell::get) - writes,
            2,
            "the two scripts a run of which went, and no other"
        );
        assert_eq!(last_good_of(AAA), (0, Some(a[1].clone())));
        assert_eq!(last_good_of(BBB), (0, None));
        assert!(!runs_good::dir().join("bb").join(BBB).exists());
        // A run saved again with another status (an unburn): the writer
        // gives the script its next good run with the line.
        run_of(1, AAA, "unburned");
        assert_eq!(last_good_of(AAA), (0, Some(a[0].clone())));
        run_of(0, AAA, "unburned");
        assert_eq!(last_good_of(AAA), (0, None));
    }

    #[test]
    fn the_run_that_started_later_is_the_newest_whichever_ended_last() {
        let _home = Home::new();
        // Two runs of one script at once: the second to start ends first.
        let mut first = record_of(1, AAA, "running");
        let mut second = record_of(2, AAA, "running");
        first.save_unsynced().unwrap();
        second.save_unsynced().unwrap();
        second.status = "ok".to_string();
        second.save_unsynced().unwrap();
        assert_eq!(last_good_of(AAA).1, Some(second.id.clone()));
        first.status = "ok".to_string();
        first.save_unsynced().unwrap();
        assert_eq!(last_good_of(AAA), (0, Some(second.id.clone())));
        // Sixteen runs ending from eight threads: every line is whole, the
        // mark is at the end, and the newest by start is the one named.
        let threads: Vec<_> = (0..8u32)
            .map(|t| {
                std::thread::spawn(move || {
                    for k in 0..2u32 {
                        let mut rec = record_of(100 + t * 2 + k, AAA, "running");
                        rec.save_unsynced().unwrap();
                        rec.status = "ok".to_string();
                        rec.save_unsynced().unwrap();
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        assert_eq!(live_count(), Some(18));
        assert_eq!(line_count(), Some(36));
        assert_mark_at_the_end();
        assert_eq!(
            last_good_of(AAA),
            (0, Some("20260101T000115-000073".to_string()))
        );
    }

    /// The review's finding 2: one file under `runs-good` that this user
    /// cannot write (another user's run made it) must not cost the home
    /// anything after the first time. The folder is moved aside whole and
    /// made again, once; where that cannot be done either, starts answer
    /// from the index's text and try no repair, and `cig doctor` has a
    /// line for it.
    #[cfg(unix)]
    #[test]
    fn a_store_that_cannot_be_written_costs_the_home_nothing_after_the_first_time() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let home = Home::new();
        // Not as root, who writes a read-only file all the same.
        if fs::metadata(home._tmp.path()).unwrap().uid() == 0 {
            return;
        }
        let lock = |fan: &Path, file: &Path| {
            fs::set_permissions(file, fs::Permissions::from_mode(0o400)).unwrap();
            fs::set_permissions(fan, fs::Permissions::from_mode(0o500)).unwrap();
        };
        run_of(0, AAA, "ok");
        run_of(1, BBB, "ok");
        let fan = runs_good::dir().join("aa");
        let aside = runs_good::aside_path();
        let _modes = Modes(vec![
            (fan.clone(), 0o700),
            (fan.join(AAA), 0o600),
            (aside.join("aa"), 0o700),
            (aside.join("aa").join(AAA), 0o600),
        ]);
        lock(&fan, &fan.join(AAA));
        assert_eq!(store_trouble(), None);
        // The first run that cannot write its script's file: the folder
        // is set aside whole and made again from the index's text, with
        // the mark at the index's end.
        let mut newest = String::new();
        for n in 2..5 {
            newest = run_of(n, AAA, "ok").id;
        }
        assert!(aside.join("aa").join(AAA).exists(), "set aside whole");
        assert_mark_at_the_end();
        assert_eq!(last_good_of(AAA), (0, Some(newest.clone())));
        assert_eq!(last_good_of(BBB).0, 0, "the other script lost nothing");
        let (said, fix) = store_trouble().expect("a line for the doctor");
        assert!(
            said.contains("set aside") && fix.contains("runs-good.aside"),
            "{said} / {fix}"
        );
        // Nothing of it costs anything again: a compaction and two
        // sweeps add no line, and a start reads nothing of the index.
        compact().unwrap();
        assert_eq!(line_count(), Some(5));
        crate::burn::runs::history().sweep_dead_layers();
        crate::burn::runs::history().sweep_dead_layers();
        assert_eq!(line_count(), Some(5), "a sweep appended lines");
        assert_eq!(last_good_of(AAA), (0, Some(newest.clone())));
        // It happens again while the folder set aside is still there:
        // there is nowhere to move this one. That is written down, the
        // index's text answers from then on, and no repair is tried.
        lock(&fan, &fan.join(AAA));
        let _again = Modes(vec![(fan.clone(), 0o700), (fan.join(AAA), 0o600)]);
        let last = run_of(5, AAA, "ok").id;
        assert!(runs_good::refused());
        // A run flagged from here on is still found for the sweep, from
        // the index's text.
        mark_boxed(&last, true);
        assert_eq!(boxed_runs(), Some(vec![last.clone()]));
        mark_boxed(&last, false);
        assert_eq!(boxed_runs(), Some(vec![]));
        let mark = fs::read(runs_good::mark_path()).unwrap();
        let names = name_lists();
        let files = runs_good::ENTRY_READS.with(std::cell::Cell::get);
        let (read, hit) = last_good_of(AAA);
        assert_eq!(hit, Some(last.clone()));
        assert!(
            read >= fs::metadata(path()).unwrap().len(),
            "the index's text was read: {read}"
        );
        run_of(6, BBB, "ok");
        assert_eq!(last_good_of(AAA).1, Some(last.clone()));
        assert_eq!(fs::read(runs_good::mark_path()).unwrap(), mark, "no repair");
        assert_eq!(name_lists(), names);
        assert_eq!(runs_good::ENTRY_READS.with(std::cell::Cell::get), files);
        assert_eq!(line_count(), Some(9), "a line a run, and no other");
        crate::burn::runs::history().sweep_dead_layers();
        assert_eq!(line_count(), Some(9), "a sweep appended lines");
        // Even where the index cannot stand in for the folders (a folder
        // with no line), so that the sweep walks every run folder: it takes
        // no flag off for a run it only walked past.
        let stray = runs_dir().join("20990101T000000-eeeeee");
        fs::create_dir_all(&stray).unwrap();
        crate::burn::runs::history().sweep_dead_layers();
        assert_eq!(line_count(), Some(9), "the walk appended lines");
        fs::remove_dir_all(&stray).unwrap();
        let (said, fix) = store_trouble().expect("a line for the doctor");
        assert!(
            said.contains("cannot be written or replaced") && fix.contains("cig runs --reindex"),
            "{said} / {fix}"
        );
        // The remedy the doctor names: the two folders removed, and the
        // index made again by hand.
        drop(_again);
        drop(_modes);
        fs::remove_dir_all(&aside).unwrap();
        fs::remove_dir_all(runs_good::dir()).unwrap();
        rebuild_from_folders().unwrap();
        assert_eq!(store_trouble(), None);
        assert_eq!(last_good_of(AAA), (0, Some(last)));
    }

    /// Something that is no file where a file of `runs-good` belongs: a
    /// pipe is not waited on, and a link is not read or written through.
    #[cfg(unix)]
    #[test]
    fn a_pipe_or_a_link_in_a_files_place_is_not_opened() {
        use std::os::unix::ffi::OsStrExt;
        let home = Home::new();
        let first = run_of(0, AAA, "ok").id;
        // A pipe where the mark is. A plain open would wait for a writer
        // that never comes.
        let mark = runs_good::mark_path();
        fs::remove_file(&mark).unwrap();
        let c = std::ffi::CString::new(mark.as_os_str().as_bytes()).unwrap();
        // SAFETY: a path of this test's own scratch folder.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        assert_eq!(last_good_of(AAA).1, Some(first.clone()));
        // The folder that held it was set aside and made again.
        assert!(runs_good::aside_path().join("mark").exists());
        assert!(fs::metadata(&mark).unwrap().is_file());
        fs::remove_dir_all(runs_good::aside_path()).unwrap();
        // A link where the script's file is: what it points at is
        // neither read as the script's file nor written.
        let elsewhere = home._tmp.path().join("elsewhere");
        let other = serde_json::to_string(&Best {
            started: "2099-01-01T00:00:00.000Z".to_string(),
            id: "20990101T000000-ffffff".to_string(),
        })
        .unwrap();
        fs::write(&elsewhere, &other).unwrap();
        let file = runs_good::dir().join("aa").join(AAA);
        fs::remove_file(&file).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &file).unwrap();
        assert_eq!(last_good_of(AAA).1, Some(first));
        let second = run_of(1, AAA, "ok").id;
        assert_eq!(fs::read_to_string(&elsewhere).unwrap(), other);
        assert_eq!(last_good_of(AAA), (0, Some(second)));
        assert!(fs::symlink_metadata(&file).unwrap().is_file());
    }

    /// How many times this thread has looked into a run's folder for a
    /// line's facts.
    fn folder_looks() -> u64 {
        FOLDER_LOOKS.with(std::cell::Cell::get)
    }

    /// The one `set` line the index has for the run `id`, as text.
    fn line_of(id: &str) -> String {
        let text = fs::read_to_string(path()).unwrap();
        let needle = format!("\"id\":\"{id}\"");
        let found: Vec<&str> = text
            .lines()
            .filter(|l| l.starts_with("{\"op\":\"set\"") && l.contains(&needle))
            .collect();
        assert_eq!(found.len(), 1, "the lines for {id}: {found:?}");
        found[0].to_string()
    }

    #[test]
    fn a_compaction_keeps_each_lines_own_stat_of_its_record() {
        let _home = Home::new();
        let first = saved(0);
        let second = saved(1);
        // The first run's record changes behind the index: another status
        // and another length, and no line says so.
        let rj = runs_dir().join(&first.id).join("run.json");
        let before = fs::read_to_string(&rj).unwrap();
        let mut record: serde_json::Value = serde_json::from_str(&before).unwrap();
        record["status"] = serde_json::Value::from("failed");
        let after = serde_json::to_string_pretty(&record).unwrap();
        assert_ne!(after.len(), before.len());
        fs::write(&rj, &after).unwrap();
        compact().unwrap();
        // The first run's line still carries the time and size of the
        // record it was written with, so the listing reads the record.
        let listed = list().unwrap();
        let status = |id: &str| listed.iter().find(|r| r.id == id).map(|r| r.status.clone());
        assert_eq!(
            status(&first.id).as_deref(),
            Some("failed"),
            "the status in the run's folder"
        );
        assert_eq!(status(&second.id).as_deref(), Some("ok"));
    }

    #[test]
    fn a_compaction_looks_at_no_run_folder() {
        let _home = Home::new();
        for n in 0..50 {
            saved(n);
        }
        // One run saved again, so the rewrite has a line to drop.
        saved(7);
        assert_eq!(line_count(), Some(51));
        let before = folder_looks();
        compact().unwrap();
        assert_eq!(
            folder_looks() - before,
            0,
            "a compaction's looks into the run folders"
        );
        assert_eq!(line_count(), Some(50));
        assert_eq!(live_count(), Some(50));
        // A rewrite that starts from the folders reads each run's three
        // facts there.
        let before = folder_looks();
        assert_eq!(rebuild_from_folders().unwrap(), 50);
        assert_eq!(folder_looks() - before, 150);
    }

    #[test]
    fn a_compaction_keeps_pins_and_box_flags_as_the_lines_have_them() {
        let _home = Home::new();
        let pinned = saved(0);
        fs::write(
            runs_dir()
                .join(&pinned.id)
                .join(crate::burn::runs::PIN_FILE),
            b"",
        )
        .unwrap();
        upsert(&pinned);
        // Flagged before its layers are made, as `overlay::prepare` does:
        // the run's folder has no `box` yet.
        let flagged = saved(1);
        mark_boxed(&flagged.id, true);
        let cleared = saved(2);
        mark_boxed(&cleared.id, true);
        mark_boxed(&cleared.id, false);
        let plain = saved(3);
        compact().unwrap();
        assert_eq!(line_count(), Some(4));
        assert!(
            line_of(&pinned.id).contains("\"pinned\":true"),
            "{}",
            line_of(&pinned.id)
        );
        for other in [&flagged, &cleared, &plain] {
            assert!(!line_of(&other.id).contains("\"pinned\""));
        }
        assert_eq!(boxed_runs(), Some(vec![flagged.id.clone()]));
        assert!(line_of(&flagged.id).contains("\"boxed\":true"));
    }

    #[test]
    fn a_rewrite_from_the_folders_still_reads_the_folders() {
        let _home = Home::new();
        let ids: Vec<String> = (0..3).map(|n| saved(n).id).collect();
        assert_eq!(boxed_runs(), Some(vec![]));
        // A `box` folder and a pin that no line names: only the folders
        // know of them.
        fs::create_dir_all(runs_dir().join(&ids[1]).join("box")).unwrap();
        fs::write(
            runs_dir().join(&ids[2]).join(crate::burn::runs::PIN_FILE),
            b"",
        )
        .unwrap();
        assert_eq!(rebuild_from_folders().unwrap(), 3);
        assert_eq!(boxed_runs(), Some(vec![ids[1].clone()]));
        assert!(line_of(&ids[2]).contains("\"pinned\":true"));
        // And each line has the time and size of its record as it is now.
        for id in &ids {
            let (mtime_ns, size) = stat_run_json(&runs_dir().join(id)).unwrap();
            let line = line_of(id);
            assert!(
                line.contains(&format!("\"mtime_ns\":{mtime_ns},\"size\":{size},")),
                "{line}"
            );
        }
    }

    /// A finished run saved without a flush: quick, for a home of hundreds.
    fn saved_unsynced(n: u32) -> RunRecord {
        let mut rec = RunRecord::damaged(
            &format!("20260101T{:06}-{:06x}", n, n),
            &io::Error::other("stub"),
        );
        rec.format = crate::burn::runs::RECORD_FORMAT;
        rec.status = "ok".to_string();
        rec.started = format!("2026-01-01T00:{:02}:{:02}.000Z", n / 60 % 60, n % 60);
        rec.error = None;
        rec.save_unsynced().unwrap();
        rec
    }

    /// What the index says of every run: its id, its line's facts and its
    /// record, in id order.
    fn view() -> Vec<(String, bool, u64, u64, bool, String)> {
        let mut all: Vec<_> = read_index_as_map()
            .unwrap()
            .into_iter()
            .map(|(id, c)| {
                let rec = serde_json::to_string(&c.rec).unwrap();
                (id, c.pinned, c.mtime_ns, c.size, c.boxed, rec)
            })
            .collect();
        all.sort();
        all
    }

    #[test]
    fn a_rewritten_index_is_whole_below_the_buffer_and_across_it() {
        let _home = Home::new();
        let buffer = REWRITE_BUFFER as u64;
        let tmp = path().with_extension("jsonl.tmp");
        let mut runs: u32 = 0;
        // First an index that fits the buffer with room to spare, so its
        // only write is the buffer's last; then one that fills the buffer
        // more than twice over and still ends with a part of one.
        for across in [false, true] {
            while runs < 3 || (across && fs::metadata(path()).unwrap().len() <= 3 * buffer) {
                saved_unsynced(runs);
                runs += 1;
            }
            // Lines a rewrite folds into one: a run saved again, a flag.
            let again = saved_unsynced(1);
            mark_boxed(&again.id, true);
            let before = view();
            assert_eq!(before.len(), runs as usize);
            compact().unwrap();
            let text = fs::read_to_string(path()).unwrap();
            let len = text.len() as u64;
            if across {
                assert!(len > 2 * buffer, "an index of {len} bytes");
                assert_ne!(len % buffer, 0);
            } else {
                assert!(len < buffer, "an index of {len} bytes");
            }
            assert!(text.ends_with('\n'));
            assert_eq!(text.lines().count(), runs as usize);
            assert_eq!(view(), before, "the view a compaction leaves");
            assert!(!tmp.exists());
            let fresh = fs::read_to_string(fresh_size_path()).unwrap();
            assert_eq!(fresh.trim().parse::<u64>().ok(), Some(len));
            // The other rewrite, from the folders, through the same writer.
            assert_eq!(rebuild_from_folders().unwrap(), runs as usize);
            let text = fs::read_to_string(path()).unwrap();
            assert!(text.ends_with('\n'));
            assert_eq!(text.lines().count(), runs as usize);
            let ids = |v: Vec<(String, bool, u64, u64, bool, String)>| {
                v.into_iter().map(|r| (r.0, r.5)).collect::<Vec<_>>()
            };
            assert_eq!(ids(view()), ids(before), "the runs a rebuild leaves");
        }
    }

    /// The temporary file is made a link to `/dev/full`, where every write
    /// fails for want of room. The index here is smaller than the buffer,
    /// so the one write is the buffer's last.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_rewrite_whose_last_bytes_cannot_be_written_replaces_nothing() {
        use std::os::unix::fs::MetadataExt;
        let home = Home::new();
        // Not as root, who could change the device's mode through the link.
        if fs::metadata(home._tmp.path()).unwrap().uid() == 0 {
            return;
        }
        for n in 0..3 {
            saved(n);
        }
        saved(1);
        let before = fs::read(path()).unwrap();
        assert!((before.len()) < REWRITE_BUFFER);
        let tmp = path().with_extension("jsonl.tmp");
        std::os::unix::fs::symlink("/dev/full", &tmp).unwrap();
        let e = compact().expect_err("a rewrite that could not be written");
        assert_eq!(e.kind(), io::ErrorKind::StorageFull, "{e}");
        assert_eq!(fs::read(path()).unwrap(), before, "the index as it was");
        assert!(fs::symlink_metadata(&tmp).unwrap().is_symlink());
        assert_eq!(live_count(), Some(3));
        // With the way clear again the same rewrite goes through.
        fs::remove_file(&tmp).unwrap();
        compact().unwrap();
        assert_eq!(line_count(), Some(3));
    }

    /// A run of the script `script` that ended `status`, saved.
    fn run_of(n: u32, script: &str, status: &str) -> RunRecord {
        let mut rec = RunRecord::damaged(
            &format!("20260101T{:06}-{:06x}", n, n),
            &io::Error::other("stub"),
        );
        rec.format = crate::burn::runs::RECORD_FORMAT;
        rec.script_sha256 = script.to_string();
        rec.status = status.to_string();
        rec.mode = "run".to_string();
        rec.started = format!("2026-01-01T00:{:02}:{:02}.000Z", n / 60 % 60, n % 60);
        rec.error = None;
        rec.save().unwrap();
        rec
    }

    /// A script's last good run by the mark, and how many bytes of the
    /// index that read; every run the index names is taken at its word.
    fn last_good_of(script: &str) -> (u64, Option<String>) {
        let before = INDEX_BYTES_READ.with(std::cell::Cell::get);
        let hit = last_good_candidates(script, |id| Some(id.to_string()))
            .expect("the index stands in for the folder");
        (INDEX_BYTES_READ.with(std::cell::Cell::get) - before, hit)
    }

    #[test]
    fn a_run_the_folder_no_longer_confirms_sends_the_search_to_the_next() {
        let _home = Home::new();
        let ids: Vec<String> = (0..6).map(|n| run_of(n, AAA, "ok").id).collect();
        assert_eq!(last_good_of(AAA).1.as_deref(), Some(ids[5].as_str()));
        // `confirm` is the folder's word: it turns down the two newest.
        let asked = std::cell::RefCell::new(Vec::new());
        let hit = last_good_candidates(AAA, |id| {
            asked.borrow_mut().push(id.to_string());
            (id != ids[5] && id != ids[4]).then(|| id.to_string())
        })
        .unwrap();
        assert_eq!(hit.as_deref(), Some(ids[3].as_str()));
        // The newest by the mark, then the whole index's, newest first.
        assert_eq!(
            *asked.borrow(),
            vec![
                ids[5].clone(),
                ids[5].clone(),
                ids[4].clone(),
                ids[3].clone()
            ]
        );
    }

    /// What the run folders say of `script`: its newest record that went
    /// through, found by reading every record in the runs folder, and how
    /// many records that read. The long way, and the truth.
    fn by_the_folders(script: &str) -> (Option<String>, u64) {
        let mut best: Option<(String, String)> = None;
        let mut read = 0;
        for entry in fs::read_dir(runs_dir()).unwrap().flatten() {
            let Ok(text) = fs::read_to_string(entry.path().join("run.json")) else {
                continue;
            };
            read += 1;
            let v: serde_json::Value = serde_json::from_str(&text).unwrap();
            if v["script_sha256"] == script && v["status"] == "ok" && v["mode"] == "run" {
                let key = (
                    v["started"].as_str().unwrap().to_string(),
                    v["id"].as_str().unwrap().to_string(),
                );
                if best.as_ref().is_none_or(|b| key > *b) {
                    best = Some(key);
                }
            }
        }
        (best.map(|b| b.1), read)
    }

    /// The lookup's way, with the run's own record for `confirm` as
    /// `runs::last_good` has it: what it names, how many bytes of the
    /// index it read, and how many records.
    fn by_the_file(script: &str) -> (Option<String>, u64, u64) {
        let before = INDEX_BYTES_READ.with(std::cell::Cell::get);
        let mut records = 0;
        let hit = last_good_candidates(script, |id| {
            records += 1;
            let rec = RunRecord::load(&runs_dir().join(id)).ok()?;
            (rec.script_sha256 == script && rec.status == "ok" && rec.mode == "run")
                .then_some(rec.id)
        })
        .expect("the index stands in for the folders");
        (
            hit,
            INDEX_BYTES_READ.with(std::cell::Cell::get) - before,
            records,
        )
    }

    #[test]
    fn the_lookup_names_the_run_a_read_of_every_folder_names_over_random_histories() {
        // Four scripts and a few hundred steps in an order made by a
        // fixed rule from each seed: runs that go through and runs that
        // do not, by this cig and by an older one, a run saved again with
        // another status, runs pruned (with and without the compaction
        // that ends a batch), a folder removed by hand, a folder left by
        // a cig from before the index, a compaction. After most steps
        // every script is asked both ways.
        for seed in [
            0x9e37_79b9_7f4a_7c15u64,
            0x2545_f491_4f6c_dd1d,
            0x0123_4567_89ab_cdef,
        ] {
            let _home = Home::new();
            let scripts = [AAA, BBB, CCC, DDD];
            let mut state: u64 = seed;
            let mut next = |n: u64| {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                (state >> 33) % n
            };
            let id_of = |m: u32| format!("20260101T{:06}-{:06x}", m, m);
            let mut live: Vec<(u32, &str)> = Vec::new();
            let (mut asked, mut short) = (0u64, 0u64);
            let (mut the_long_way, mut the_short_way) = (0u64, 0u64);
            for n in 0..200u32 {
                let script = scripts[next(4) as usize];
                let pick = next(live.len().max(1) as u64) as usize;
                let mut by_hand = false;
                match next(16) {
                    // Saved again by this cig with a status that is not
                    // good (an unburn).
                    0 | 1 if !live.is_empty() => {
                        let (m, s) = live[pick];
                        run_of(m, s, "unburned");
                    }
                    // Pruned: the folder, then the `rm` line; one time in
                    // two the batch's compaction follows at once.
                    2 | 3 if !live.is_empty() => {
                        let (m, _) = live.remove(pick);
                        fs::remove_dir_all(runs_dir().join(id_of(m))).unwrap();
                        remove(&id_of(m));
                        if next(2) == 0 {
                            compact().unwrap();
                        }
                    }
                    // Removed by hand: no line says so.
                    4 if !live.is_empty() => {
                        let (m, _) = live.remove(pick);
                        fs::remove_dir_all(runs_dir().join(id_of(m))).unwrap();
                        by_hand = true;
                    }
                    5 => {
                        run_of(n, script, "failed");
                        live.push((n, script));
                    }
                    // An older cig's good run: its folder, its record and
                    // its line, and nothing beside the index.
                    6 | 7 if !live.is_empty() => {
                        saved_by_an_older_cig(&record_of(n, script, "ok"));
                        live.push((n, script));
                    }
                    // An older cig saves a run again, not good.
                    8 if !live.is_empty() => {
                        let (m, s) = live[pick];
                        saved_by_an_older_cig(&record_of(m, s, "unburned"));
                    }
                    // A cig from before the index: a folder and a record.
                    9 if !live.is_empty() => {
                        let rec = record_of(n, script, "ok");
                        let dir = runs_dir().join(&rec.id);
                        fs::create_dir_all(&dir).unwrap();
                        fs::write(dir.join("run.json"), serde_json::to_string(&rec).unwrap())
                            .unwrap();
                        live.push((n, script));
                        by_hand = true;
                    }
                    10 if !live.is_empty() => compact().unwrap(),
                    _ => {
                        run_of(n, script, "ok");
                        live.push((n, script));
                    }
                }
                // Not after every step: lines past the mark are the usual
                // case. Always after a change no line tells of, so that
                // two of them never fall between two looks.
                if !by_hand && next(3) == 0 {
                    continue;
                }
                for script in scripts {
                    let (truth, read) = by_the_folders(script);
                    assert_eq!(read, live.len() as u64, "every record was read");
                    let (hit, bytes, records) = by_the_file(script);
                    assert_eq!(hit, truth, "{script} after step {n} of seed {seed:#x}");
                    asked += 1;
                    the_long_way += read;
                    the_short_way += records;
                    if bytes == 0 && records <= 1 {
                        short += 1;
                    }
                }
            }
            // They were two ways. One read every record in the home each
            // time; the other read nothing of the index and at most one
            // record, but where a line was past the mark or a run had
            // gone without one.
            assert!(asked > 400, "{asked} asked");
            assert!(
                the_long_way > 20 * the_short_way,
                "records read: {the_long_way} by the folders, {the_short_way} by the lookup"
            );
            assert!(short * 2 > asked, "{short} of {asked} by the file alone");
        }
    }

    #[test]
    fn a_dead_runs_verdict_is_asked_once_and_kept() {
        use std::sync::atomic::Ordering;
        let tmp = tempfile::tempdir().unwrap();
        let _g = crate::burn::test_env_lock();
        let old = std::env::var_os("CIGSCRIPT_HOME");
        std::env::set_var("CIGSCRIPT_HOME", tmp.path().join("home"));
        // A pid that is gone: a child that has exited and been waited for.
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--list")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let dead = child.id();
        child.wait().unwrap();
        for n in 0..3 {
            let mut rec = RunRecord::damaged(
                &format!("20260101T00000{n}-00000{n}"),
                &io::Error::other("stub"),
            );
            rec.format = crate::burn::runs::RECORD_FORMAT;
            rec.status = "running".to_string();
            rec.started = format!("2026-01-01T00:00:0{n}.000Z");
            rec.error = None;
            rec.pid = Some(dead);
            rec.pid_started = None;
            rec.save().unwrap();
        }
        let before = crate::burn::runs::PID_CHECKS.load(Ordering::Relaxed);
        let first = list().unwrap();
        let asked = crate::burn::runs::PID_CHECKS.load(Ordering::Relaxed) - before;
        assert_eq!(asked, 3, "the first listing asks once per dead record");
        assert!(first.iter().all(|r| r.status == "interrupted"));
        let before = crate::burn::runs::PID_CHECKS.load(Ordering::Relaxed);
        let second = list().unwrap();
        let again = crate::burn::runs::PID_CHECKS.load(Ordering::Relaxed) - before;
        assert_eq!(
            again, 0,
            "the second listing asks nothing: the verdict is in the index"
        );
        assert!(second.iter().all(|r| r.status == "interrupted"));
        match old {
            Some(v) => std::env::set_var("CIGSCRIPT_HOME", v),
            None => std::env::remove_var("CIGSCRIPT_HOME"),
        }
    }

    /// A `set` line followed by an `rm` of the same id leaves the
    /// cache without that id. Replay semantics.
    #[test]
    fn set_then_rm_drops_a_run_from_the_cache() {
        let tmp = tempfile::tempdir().unwrap();
        let _g = crate::burn::test_env_lock();
        let old = std::env::var_os("CIGSCRIPT_HOME");
        std::env::set_var("CIGSCRIPT_HOME", tmp.path().join("home"));
        let home = tmp.path().join("home");
        fs::create_dir_all(&home).unwrap();
        let p = path();
        let mut rec = RunRecord::damaged("20260101T000000-aaaaaa", &io::Error::other("stub"));
        rec.status = "ok".to_string();
        rec.started = "2026-01-01T00:00:00.000Z".to_string();
        let a = serde_json::to_string(&Line::Set {
            pinned: false,
            mtime_ns: 0,
            size: 0,
            boxed: false,
            dir_mtime_ns: 0,
            dir_nlink: 0,
            rec: Box::new(rec),
        })
        .unwrap();
        let rm = serde_json::to_string(&Line::Rm {
            id: "20260101T000000-aaaaaa".to_string(),
            dir_mtime_ns: 0,
            dir_nlink: 0,
        })
        .unwrap();
        fs::write(&p, format!("{a}\n{rm}\n")).unwrap();
        let map = read_index_as_map().unwrap();
        assert!(map.is_empty(), "rm after set should drop the id");
        match old {
            Some(v) => std::env::set_var("CIGSCRIPT_HOME", v),
            None => std::env::remove_var("CIGSCRIPT_HOME"),
        }
    }
}
