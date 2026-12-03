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
//! A start reads none of that (#252). What a start asks of the index is
//! which runs may hold box layers ([`boxed_runs`], every start) and a
//! script's last good run ([`last_good_candidates`], `cig run`). Each is
//! answered from a mark (`runs-index.boxed`, `runs-index.good`: how far
//! a scan of the index had read, and what it had gathered by then) and
//! the lines appended since. So a start costs the same at ten runs as at
//! ten thousand.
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
    let runs = runs_dir();
    let Ok(meta) = fs::metadata(&runs) else {
        return (0, 0);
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
    (mtime_ns, second)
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
        let _ = write_fresh(&out);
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
                map.remove(&id);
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
/// the source of truth; the index is a cache). After the write the file
/// is compacted in place when it has grown past a cheap size heuristic
/// (#178): `lines > 2 × live + 256`.
pub fn upsert(rec: &RunRecord) {
    upsert_with(rec, true);
}

/// `upsert` without the flush, for the record of a run that has burned
/// nothing yet (`RunRecord::save_unsynced`). The line is written under the
/// lock as every line is; it reaches the disk with the next flush of the
/// index (`sync_index`, which the run's first burn calls) or when the
/// system writes it back. A power cut before then can lose it or leave the
/// file ending mid-line: both are a cache miss, and the index is rebuilt
/// from the run folders.
pub fn upsert_unsynced(rec: &RunRecord) {
    upsert_with(rec, false);
}

/// Flush the index file to the disk: what an unflushed `upsert_unsynced`
/// left is made durable. A missing index has nothing to flush.
pub fn sync_index() -> io::Result<()> {
    match fs::OpenOptions::new().append(true).open(path()) {
        Ok(f) => f.sync_all(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

fn upsert_with(rec: &RunRecord, sync: bool) {
    let dir = rec
        .loaded_from
        .clone()
        .unwrap_or_else(|| runs_dir().join(&rec.id));
    let pinned = dir.join(crate::burn::runs::PIN_FILE).exists();
    let (mtime_ns, size) = stat_run_json(&dir).unwrap_or((0, 0));
    if let Err(e) = append_with(
        &Line::Set {
            pinned,
            mtime_ns,
            size,
            boxed: dir.join("box").exists(),
            dir_mtime_ns: 0,
            dir_nlink: 0,
            rec: Box::new(rec.clone()),
        },
        sync,
    ) {
        eprintln!("note: could not update the runs index: {e}");
    }
    let _ = compact_if_grown();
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

/// Mark the run gone (prune, forget, budget). Best effort. A prune
/// batch calls `compact()` once at the end instead of this per run
/// (#178), but `remove()` is kept as the one-off path and still
/// compacts if the heuristic trips, so a single `--forget` tidies up.
pub fn remove(id: &str) {
    if let Err(e) = append(&Line::Rm {
        id: id.to_string(),
        dir_mtime_ns: 0,
        dir_nlink: 0,
    }) {
        eprintln!("note: could not update the runs index: {e}");
    }
    let _ = compact_if_grown();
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
    // Read the folders once; `RunRecord::load` is used as `list()`
    // does, and the result is written back under the index's lock.
    let runs = runs_dir();
    let dir_entries = match fs::read_dir(&runs) {
        Ok(it) => it,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e),
    };
    let mut out: Vec<RunRecord> = Vec::new();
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
            Err(e) => out.push(RunRecord::unreadable(&id, &dir, &e)),
        }
    }
    out.sort_by(|a, b| b.started.cmp(&a.started).then_with(|| b.id.cmp(&a.id)));
    let n = out.len();
    write_fresh(&out)?;
    Ok(n)
}

/// Compact the index in place: read the current (parseable) map and
/// write a one-set-per-live-id file. Used after a prune batch and at
/// the end of `upsert`/`remove` when the file has grown past the
/// compaction heuristic (#178). Best effort: a failure here is noted,
/// not fatal (the folder is the source of truth).
///
/// No run folder is looked at (#299). Each run's line is written with
/// the pin, the time and size of `run.json` and the box flag its lines
/// had, so the rewrite costs the same whatever the folders hold, and a
/// record that changed behind the index still differs from its line: the
/// next `list()` reads it. Bringing the index level with the folders is
/// the work of the rewrites that start from them (`list()` on a miss,
/// `rebuild_from_folders`).
pub fn compact() -> io::Result<()> {
    let map = match read_index_as_map() {
        Ok(m) => m,
        // A torn or missing file is nothing to compact; `list()` will
        // rebuild it on its next call.
        Err(_) => return Ok(()),
    };
    write_lines(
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
        Source::Lines,
    )
}

/// Where the index's size at its last fresh write is kept, so an append
/// can tell the index has grown without reading it.
fn fresh_size_path() -> PathBuf {
    path().with_extension("fresh")
}

/// Under this, the index is left alone whatever its shape: a rewrite is
/// not worth it.
const COMPACT_SLACK: u64 = 64 * 1024;

/// After an append: compact when the index has grown past twice its size
/// at the last fresh write, plus 64 KiB. One `stat` and one tiny read, so
/// an append costs the same at ten thousand live runs as at ten. With
/// runs pruned as fast as they come (`keep_runs`), that bounds the file to
/// a few times the live view; with nothing pruned, it grows two lines a
/// run and is rewritten once for every time it doubles. An index from
/// before the size was kept is compacted at its first append past 64 KiB.
fn compact_if_grown() -> io::Result<()> {
    let size = match fs::metadata(path()) {
        Ok(m) => m.len(),
        Err(_) => return Ok(()),
    };
    if size <= COMPACT_SLACK {
        return Ok(());
    }
    let fresh = fs::read_to_string(fresh_size_path())
        .ok()
        .and_then(|t| t.trim().parse::<u64>().ok())
        .unwrap_or(0);
    if size > fresh.saturating_mul(2).saturating_add(COMPACT_SLACK) {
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

/// Where the view a whole index is written from came from.
#[derive(Clone, Copy)]
enum Source {
    /// A scan of the run folders: each run's facts were read in its
    /// folder, and the index is brought level with what is there.
    Folders,
    /// The index's own lines (a compaction): each run's facts are the
    /// ones its lines had, and no folder was looked at.
    Lines,
}

/// Write the full view (from a folder scan), replacing whatever was
/// there. Used when `--prune` or the retention pass has already reshaped
/// the history and we want one line per run again. Each run's facts are
/// read from its folder, under the index lock.
pub fn write_fresh(view: &[RunRecord]) -> io::Result<()> {
    write_lines(
        &mut view.iter().map(|rec| {
            let dir = rec
                .loaded_from
                .clone()
                .unwrap_or_else(|| runs_dir().join(&rec.id));
            (rec, Facts::of_folder(&dir))
        }),
        Source::Folders,
    )
}

/// How much of a rewritten index is gathered before it is handed to the
/// system: a whole index is written in pieces of this size, not in two
/// writes a line.
const REWRITE_BUFFER: usize = 64 * 1024;

/// Write a whole index, replacing whatever was there: one `set` line a
/// record, oldest first, each with the facts it is handed. The one
/// writer of a whole index, fed from the folders or from the lines
/// (`_from`; nothing written depends on it yet). `view` is read under the
/// index lock, after the runs folder's stamp is taken.
///
/// The lines go to a temporary file through a buffer, and the file takes
/// the index's place only once every byte has been written and flushed:
/// a write that fails, the buffer's last one included, returns its error
/// and leaves the index as it was.
fn write_lines(
    view: &mut dyn Iterator<Item = (&RunRecord, Facts)>,
    _from: Source,
) -> io::Result<()> {
    let p = path();
    let home = home_dir();
    fs::create_dir_all(&home)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&home, fs::Permissions::from_mode(0o700));
    }
    let _lock = exclusive_lock(&lock_path())?;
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
    let (dir_mtime_ns, dir_nlink) = dir_stamp();
    // Oldest first, so the end of the file is the newest run, as it is
    // when lines are appended as runs finish: `last_good` reads from there.
    let mut ordered: Vec<(&RunRecord, Facts)> = view.collect();
    ordered.sort_by(|a, b| {
        a.0.started
            .cmp(&b.0.started)
            .then_with(|| a.0.id.cmp(&b.0.id))
    });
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
        let text = serde_json::to_string(&line)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        out.write_all(text.as_bytes())?;
        out.write_all(b"\n")?;
    }
    // The buffer's last bytes. They are written like any others: where
    // that fails the error is returned here, before the flush to the disk
    // and before the rename.
    let f = out.into_inner().map_err(io::IntoInnerError::into_error)?;
    f.sync_all()?;
    drop(f);
    fs::rename(&tmp, &p)?;
    // A mark was of the file this one replaces.
    let _ = fs::remove_file(boxed_mark_path());
    let _ = fs::remove_file(good_mark_path());
    super::journal::sync_dir_pub(&home)?;
    // The size this write left, for `compact_if_grown`. Best effort: a
    // missing or stale number only makes the next compaction early.
    if let Ok(m) = fs::metadata(&p) {
        let _ = fs::write(fresh_size_path(), format!("{}\n", m.len()));
    }
    Ok(())
}

/// Say, before its layers are made, that a run may have box layers (`on`),
/// or that it has none. Best effort, like every index write: a failure
/// only means the next sweep falls back to the folder scan.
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

/// The text of a string field of one index line (ids and timestamps hold
/// no quote or escape), without parsing the line.
fn text_field<'a>(raw: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{key}\":\"");
    let at = raw.find(&needle)? + needle.len();
    let end = raw[at..].find('"')?;
    Some(&raw[at..at + end])
}

/// A script's last good run: the newest, by start time, of its runs
/// whose latest line says it went through, as `confirm` finds it in the
/// run's own `run.json` (the folder is the truth). `cig run` asks at
/// every start, so the answer comes from a mark and the lines appended
/// since (#252), and one `run.json` is read. Where the run the lines name
/// is no longer the one (`confirm` says no, or it was removed), the index
/// is read whole for the next ([`last_good_by_scan`]).
///
/// The outer `None` means the index cannot be trusted and the caller
/// must scan the folders.
pub fn last_good_candidates<T>(
    script_sha256: &str,
    mut confirm: impl FnMut(&str) -> Option<T>,
) -> Option<Option<T>> {
    let good: Good = from_mark(&good_mark_path(), fold_good)?;
    match good.get(script_sha256) {
        // No run of this script ever went through.
        None => Some(None),
        Some(best) if !best.id.is_empty() => match confirm(&best.id) {
            Some(hit) => Some(Some(hit)),
            None => last_good_by_scan(script_sha256, confirm),
        },
        Some(_) => last_good_by_scan(script_sha256, confirm),
    }
}

/// Candidates for a script's last good run, newest first by start time,
/// read from the whole index without parsing a line: each is tested for
/// the script's hash, status and mode as text, so the cost is a memory
/// scan, not a parse and an allocation per run. `confirm` is given each
/// candidate's record in turn, and the first `Some` wins. The outer
/// `None` means the index cannot be trusted and the caller must scan the
/// folders.
fn last_good_by_scan<T>(
    script_sha256: &str,
    mut confirm: impl FnMut(&str) -> Option<T>,
) -> Option<Option<T>> {
    let text = trusted_text()?;
    let needle = format!("\"script_sha256\":\"{script_sha256}\"");
    // id -> started, for runs whose latest line says ok and run. A later
    // line for the same id replaces an earlier one; an `rm` drops it.
    let mut good: std::collections::HashMap<&str, &str> = std::collections::HashMap::new();
    for raw in text.lines() {
        if raw.starts_with("{\"op\":\"rm\"") {
            if let Some(id) = text_field(raw, "id") {
                good.remove(id);
            }
        } else if raw.starts_with("{\"op\":\"set\"") && raw.contains(&needle) {
            let (Some(id), Some(started)) = (text_field(raw, "id"), text_field(raw, "started"))
            else {
                continue;
            };
            if raw.contains("\"status\":\"ok\"") && raw.contains("\"mode\":\"run\"") {
                good.insert(id, started);
            } else {
                good.remove(id);
            }
        }
    }
    let mut ranked: Vec<(&str, &str)> = good.into_iter().map(|(id, st)| (st, id)).collect();
    ranked.sort_unstable_by(|a, b| b.cmp(a));
    for (_, id) in ranked {
        if let Some(hit) = confirm(id) {
            return Some(Some(hit));
        }
    }
    Some(None)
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

/// Where a scan of the index left off, and what it had gathered by
/// then: a start reads the index from there, not from its first line
/// (#252).
#[derive(Serialize, Deserialize)]
struct Mark<S> {
    /// How many bytes of the index the scan had read: the end of a line.
    len: u64,
    /// The index's last bytes before `len`. A mark is of the index it is
    /// held against only where the index has these bytes there.
    tail: Vec<u8>,
    /// Which file the index was ([`file_id`]): one written afresh is
    /// another.
    file: u64,
    /// What the lines up to `len` say, of what the scan looks for.
    state: S,
}

/// The runs flagged as possibly holding box layers.
type Boxed = std::collections::BTreeSet<String>;

/// For each script (by its sha256), the newest of its runs that went
/// through.
type Good = std::collections::BTreeMap<String, Best>;

/// A script's newest good run: when it started and its id. An empty id
/// says the newest the lines named is one no longer (it was removed, or
/// its record changed), so the index has to be read whole to name the
/// next.
#[derive(Clone, Serialize, Deserialize)]
struct Best {
    started: String,
    id: String,
}

/// The mark of the scan for boxed runs, beside the index.
fn boxed_mark_path() -> PathBuf {
    path().with_extension("boxed")
}

/// The mark of the scan for each script's newest good run.
fn good_mark_path() -> PathBuf {
    path().with_extension("good")
}

/// How many of the index's last bytes a mark keeps.
const MARK_TAIL: u64 = 64;

/// A mark is written again once this much of the index has been appended
/// past it. Below it a start reads what was appended and writes nothing.
const MARK_SLACK: u64 = 64 * 1024;

/// What tells one index file from the one that replaces it when the
/// index is written afresh: its inode, or (Windows) when it was created.
fn file_id(meta: &fs::Metadata) -> u64 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        meta.ino()
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.creation_time()
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = meta;
        0
    }
}

#[cfg(test)]
thread_local! {
    /// How many bytes of the index this thread has read from a mark on.
    static INDEX_BYTES_READ: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// How many times this thread has looked into a run's folder for what
    /// a line caches of it: the pin file, `run.json`'s time and size, the
    /// `box` folder, as a writer of the whole index reads them.
    static FOLDER_LOOKS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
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

/// The runs folder's stamp a `set` or an `rm` line carries.
fn stamp_of(raw: &str) -> Option<(u64, u64)> {
    match serde_json::from_str::<Line>(raw).ok()? {
        Line::Set {
            dir_mtime_ns,
            dir_nlink,
            ..
        }
        | Line::Rm {
            dir_mtime_ns,
            dir_nlink,
            ..
        } => Some((dir_mtime_ns, dir_nlink)),
        Line::Box { .. } => None,
    }
}

/// A line that carries a stamp: `box` lines do not.
fn is_stamped(raw: &str) -> bool {
    raw.starts_with("{\"op\":\"set\"") || raw.starts_with("{\"op\":\"rm\"")
}

/// The stamp of the last line that carries one before byte `end` of the
/// index, which ends a line. Read from the end backwards, a piece at a
/// time: the line is almost always the one just before.
fn stamp_before(f: &mut fs::File, end: u64) -> Option<(u64, u64)> {
    let mut piece: u64 = 8 * 1024;
    loop {
        let from = end.saturating_sub(piece);
        let bytes = read_range(f, from, end)?;
        let text = String::from_utf8_lossy(&bytes);
        let mut lines = text.lines();
        // A piece that does not start the file starts mid-line.
        if from > 0 {
            lines.next();
        }
        if let Some(raw) = lines.rfind(|l| is_stamped(l)) {
            return stamp_of(raw);
        }
        if from == 0 {
            return None;
        }
        piece = piece.saturating_mul(4);
    }
}

/// The mark at `at`, when it is of the index `f` is: the same file, at
/// least as long, with the mark's last bytes where the mark ends.
fn read_mark<S: serde::de::DeserializeOwned>(
    at: &Path,
    f: &mut fs::File,
    meta: &fs::Metadata,
) -> Option<Mark<S>> {
    let text = fs::read_to_string(at).ok()?;
    let mark: Mark<S> = serde_json::from_str(&text).ok()?;
    let n = mark.tail.len() as u64;
    if mark.file != file_id(meta)
        || mark.len > meta.len()
        || n == 0
        || n > mark.len
        || mark.tail.last() != Some(&b'\n')
    {
        return None;
    }
    let there = read_range(f, mark.len - n, mark.len)?;
    (there == mark.tail).then_some(mark)
}

/// Leave a mark at `at` for byte `len` of the index, which ends a line.
/// Best effort: without one the next start reads the index from its
/// start.
fn write_mark<S: Serialize>(at: &Path, f: &mut fs::File, meta: &fs::Metadata, len: u64, state: S) {
    let Some(tail) = read_range(f, len.saturating_sub(MARK_TAIL), len) else {
        return;
    };
    let mark = Mark {
        len,
        tail,
        file: file_id(meta),
        state,
    };
    let Ok(text) = serde_json::to_string(&mark) else {
        return;
    };
    // A name of this process's own, so two starts never write one file.
    let mut name = at.as_os_str().to_owned();
    name.push(format!(".{}.tmp", std::process::id()));
    let tmp = PathBuf::from(name);
    let mut opts = fs::OpenOptions::new();
    opts.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let written = opts
        .open(&tmp)
        .and_then(|mut t| t.write_all(text.as_bytes()));
    if written.is_err() || fs::rename(&tmp, at).is_err() {
        let _ = fs::remove_file(&tmp);
    }
}

/// What the index says of something a start asks, read from the mark at
/// `at` on: the state the mark holds, with `fold` given each line
/// appended since. The first start, and one after the index was written
/// afresh, reads all of it and leaves a mark; so does one that has read
/// more than [`MARK_SLACK`] past the last.
///
/// `None` when the index cannot stand in for a look at the runs folder:
/// it is missing or empty, an append was cut short, a line `fold` reads
/// does not parse, or its last stamp is not the runs folder's stamp now
/// (something was added or removed outside the index).
fn from_mark<S>(at: &Path, mut fold: impl FnMut(&mut S, &str) -> Option<()>) -> Option<S>
where
    S: Default + Serialize + serde::de::DeserializeOwned,
{
    let mut f = fs::File::open(path()).ok()?;
    let meta = f.metadata().ok()?;
    let len = meta.len();
    if len == 0 {
        return None;
    }
    let mark: Option<Mark<S>> = read_mark(at, &mut f, &meta);
    let marked = mark.is_some();
    let (from, mut state) = match mark {
        Some(m) => (m.len, m.state),
        None => (0, S::default()),
    };
    let bytes = read_range(&mut f, from, len)?;
    let text = std::str::from_utf8(&bytes).ok()?;
    // An append cut short: the index ends mid-line.
    if !text.is_empty() && !text.ends_with('\n') {
        return None;
    }
    let mut stamped: Option<&str> = None;
    for raw in text.lines() {
        if is_stamped(raw) {
            stamped = Some(raw);
        }
        fold(&mut state, raw)?;
    }
    // The index's last stamp: in what was just read, or before it.
    let stamp = match stamped {
        Some(raw) => stamp_of(raw)?,
        None => stamp_before(&mut f, from)?,
    };
    if stamp.0 == 0 || stamp != dir_stamp() {
        return None;
    }
    if !marked || len - from > MARK_SLACK {
        write_mark(at, &mut f, &meta, len, &state);
    }
    Some(state)
}

/// The runs flagged as possibly holding box layers, or `None` when the
/// folder scan must stand in. Every start asks (`sweep_dead_layers`), so
/// it reads the index from a mark, not from its first line (#252). Only
/// lines that can change a flag are parsed.
pub fn boxed_runs() -> Option<Vec<String>> {
    let flagged: Boxed = from_mark(&boxed_mark_path(), |flagged: &mut Boxed, raw| {
        if raw.starts_with("{\"op\":\"box\"") || raw.starts_with("{\"op\":\"rm\"") {
        } else if !(raw.starts_with("{\"op\":\"set\"") && raw.contains("\"boxed\":true")) {
            return Some(());
        }
        match serde_json::from_str::<Line>(raw).ok()? {
            Line::Box { id, on: true } => {
                flagged.insert(id);
            }
            Line::Box { id, on: false } | Line::Rm { id, .. } => {
                flagged.remove(&id);
            }
            Line::Set { rec, .. } => {
                flagged.insert(rec.id.clone());
            }
        }
        Some(())
    })?;
    Some(flagged.into_iter().collect())
}

/// One line of the index, for each script's newest good run. No line is
/// parsed: a run's id, start, script and whether it went through are
/// read as text.
fn fold_good(good: &mut Good, raw: &str) -> Option<()> {
    if raw.starts_with("{\"op\":\"rm\"") {
        // The run is gone: a script whose newest it was has another, or
        // none, and the lines read so far do not say which.
        if let Some(id) = text_field(raw, "id") {
            for best in good.values_mut().filter(|b| b.id == id) {
                best.id.clear();
            }
        }
        return Some(());
    }
    if !raw.starts_with("{\"op\":\"set\"") {
        return Some(());
    }
    let (Some(script), Some(id), Some(started)) = (
        text_field(raw, "script_sha256"),
        text_field(raw, "id"),
        text_field(raw, "started"),
    ) else {
        return Some(());
    };
    let went_through = raw.contains("\"status\":\"ok\"") && raw.contains("\"mode\":\"run\"");
    match (went_through, good.get_mut(script)) {
        (true, None) => {
            good.insert(
                script.to_string(),
                Best {
                    started: started.to_string(),
                    id: id.to_string(),
                },
            );
        }
        // Newer than the newest so far. Where that one is not known any
        // more, a newer run does not settle which of the older ones is
        // next after it, so the entry stays as it is.
        (true, Some(best)) => {
            if !best.id.is_empty() && (started, id) > (best.started.as_str(), best.id.as_str()) {
                best.started = started.to_string();
                best.id = id.to_string();
            }
        }
        // The script's newest good run is good no longer.
        (false, Some(best)) => {
            if best.id == id {
                best.id.clear();
            }
        }
        (false, None) => {}
    }
    Some(())
}

/// Append one line under the exclusive index lock, fsync, release.
fn append(line: &Line) -> io::Result<()> {
    append_with(line, true)
}

/// `append`, with the fsync only when `sync` says.
fn append_with(line: &Line, sync: bool) -> io::Result<()> {
    let mut line = line.clone();
    let p = path();
    let home = home_dir();
    fs::create_dir_all(&home)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&home, fs::Permissions::from_mode(0o700));
    }
    let _lock = exclusive_lock(&lock_path())?;
    let mut opts = fs::OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(&p)?;
    // The runs folder's stamp, read under the lock so the stamps in the
    // file only ever move forward.
    let (m, n) = dir_stamp();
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
            *dir_mtime_ns = m;
            *dir_nlink = n;
        }
        Line::Box { .. } => {}
    }
    let text =
        serde_json::to_string(&line).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    f.write_all(text.as_bytes())?;
    f.write_all(b"\n")?;
    if sync {
        f.sync_all()?;
    }
    Ok(())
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

    /// How many bytes of the index `boxed_runs` reads, and what it says.
    fn asked() -> (u64, Option<Vec<String>>) {
        let before = INDEX_BYTES_READ.with(std::cell::Cell::get);
        let flagged = boxed_runs();
        (
            INDEX_BYTES_READ.with(std::cell::Cell::get) - before,
            flagged,
        )
    }

    #[test]
    fn a_start_reads_what_was_appended_since_its_mark_and_not_the_whole_index() {
        let _home = Home::new();
        for n in 0..400 {
            saved(n);
        }
        let len = fs::metadata(path()).unwrap().len();
        assert!(len > 100 * 1024, "an index of {len} bytes");
        // The first start reads all of it, and leaves a mark.
        let (read, flagged) = asked();
        assert_eq!(flagged, Some(vec![]));
        assert!(read >= len, "read {read} of {len}");
        assert!(boxed_mark_path().exists());
        // The next reads the mark's last bytes and the last line with a
        // stamp, whatever the index's length.
        let (read, flagged) = asked();
        assert_eq!(flagged, Some(vec![]));
        assert!(read < 16 * 1024, "read {read} of {len}");
        // Three runs later: those three lines, and the mark's bytes.
        for n in 400..403 {
            saved(n);
        }
        let grown = fs::metadata(path()).unwrap().len() - len;
        let (read, flagged) = asked();
        assert_eq!(flagged, Some(vec![]));
        assert_eq!(
            read,
            grown + MARK_TAIL,
            "the lines appended and the mark's bytes"
        );
        // Past the slack the mark moves up, and the start after that
        // reads next to nothing again.
        let mut n = 403;
        while fs::metadata(path()).unwrap().len() - len <= MARK_SLACK {
            saved(n);
            n += 1;
        }
        let (read, _) = asked();
        assert!(read > MARK_SLACK, "read {read}");
        let (read, flagged) = asked();
        assert_eq!(flagged, Some(vec![]));
        assert!(read < 16 * 1024, "read {read}");
    }

    #[test]
    fn a_flag_is_found_on_either_side_of_the_mark() {
        let _home = Home::new();
        let ids: Vec<String> = (0..6).map(|n| saved(n).id).collect();
        // Flagged before the first start: the mark holds it.
        mark_boxed(&ids[1], true);
        assert_eq!(boxed_runs(), Some(vec![ids[1].clone()]));
        // Flagged after it: read from the lines appended since.
        mark_boxed(&ids[4], true);
        assert_eq!(boxed_runs(), Some(vec![ids[1].clone(), ids[4].clone()]));
        // A flag the mark holds comes off by a line after it,
        mark_boxed(&ids[1], false);
        assert_eq!(boxed_runs(), Some(vec![ids[4].clone()]));
        // and a run that is removed is flagged no longer.
        fs::remove_dir_all(runs_dir().join(&ids[4])).unwrap();
        remove(&ids[4]);
        assert_eq!(boxed_runs(), Some(vec![]));
        // A record that says so itself (the index written afresh from
        // the folders carries the flag in the run's own line).
        fs::create_dir_all(runs_dir().join(&ids[2]).join("box")).unwrap();
        rebuild_from_folders().unwrap();
        assert!(
            !boxed_mark_path().exists(),
            "the mark was of the file replaced"
        );
        assert_eq!(boxed_runs(), Some(vec![ids[2].clone()]));
        assert!(boxed_mark_path().exists());
        assert_eq!(boxed_runs(), Some(vec![ids[2].clone()]));
    }

    #[test]
    fn a_mark_that_is_not_of_this_index_is_not_believed() {
        let _home = Home::new();
        let ids: Vec<String> = (0..5).map(|n| saved(n).id).collect();
        mark_boxed(&ids[0], true);
        assert_eq!(boxed_runs(), Some(vec![ids[0].clone()]));
        let good = fs::read_to_string(boxed_mark_path()).unwrap();
        let len = fs::metadata(path()).unwrap().len();
        // Cut short, not JSON, of another file, past the index's end, or
        // with other bytes where it ends: each is passed over, and the
        // index is read from its start.
        let mut other: Mark<Boxed> = serde_json::from_str(&good).unwrap();
        other.state = Boxed::from(["20990101T000000-ffffff".to_string()]);
        let mut of_another_file = other_mark(&other);
        of_another_file.file = of_another_file.file.wrapping_add(1);
        let mut past_the_end = other_mark(&other);
        past_the_end.len = len + 1;
        let mut other_bytes = other_mark(&other);
        other_bytes.tail[0] ^= 1;
        let mut mid_line = other_mark(&other);
        mid_line.len -= 1;
        mid_line.tail.pop();
        let bad = [
            good[..good.len() / 2].to_string(),
            "not a mark".to_string(),
            serde_json::to_string(&of_another_file).unwrap(),
            serde_json::to_string(&past_the_end).unwrap(),
            serde_json::to_string(&other_bytes).unwrap(),
            serde_json::to_string(&mid_line).unwrap(),
        ];
        for text in bad {
            fs::write(boxed_mark_path(), &text).unwrap();
            let (read, flagged) = asked();
            assert_eq!(flagged, Some(vec![ids[0].clone()]), "{text}");
            assert!(read >= len, "{text}: read {read} of {len}");
        }
    }

    /// A copy of a mark.
    fn other_mark(m: &Mark<Boxed>) -> Mark<Boxed> {
        Mark {
            len: m.len,
            tail: m.tail.clone(),
            file: m.file,
            state: m.state.clone(),
        }
    }

    #[test]
    fn an_index_that_cannot_stand_in_for_the_folder_still_sends_the_sweep_to_it() {
        let _home = Home::new();
        let ids: Vec<String> = (0..5).map(|n| saved(n).id).collect();
        assert_eq!(boxed_runs(), Some(vec![]));
        // A run folder made behind the index's back, mark or no mark.
        fs::create_dir_all(runs_dir().join("20270101T000000-abcdef")).unwrap();
        assert_eq!(boxed_runs(), None);
        fs::remove_dir_all(runs_dir().join("20270101T000000-abcdef")).unwrap();
        // The folder's stamp moved and came back differently: a record
        // saved through the index brings the two level again.
        saved(9);
        assert_eq!(boxed_runs(), Some(vec![]));
        // An append cut short after the mark.
        let mut f = fs::OpenOptions::new().append(true).open(path()).unwrap();
        f.write_all(b"{\"op\":\"box\",\"id\":\"x").unwrap();
        drop(f);
        assert_eq!(boxed_runs(), None);
        let _ = ids;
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
    fn a_scripts_last_good_run_is_found_from_the_mark_and_what_was_appended_since() {
        let _home = Home::new();
        let mut ids = Vec::new();
        for n in 0..300 {
            let script = ["aaa", "bbb", "ccc"][n as usize % 3];
            ids.push(run_of(n, script, "ok").id);
        }
        let len = fs::metadata(path()).unwrap().len();
        // The first start reads the index whole and leaves a mark; the
        // next reads its last bytes.
        let (read, hit) = last_good_of("bbb");
        assert_eq!(hit.as_deref(), Some(ids[298].as_str()));
        assert!(read >= len);
        let (read, hit) = last_good_of("bbb");
        assert_eq!(hit.as_deref(), Some(ids[298].as_str()));
        assert!(read < 16 * 1024, "read {read} of {len}");
        // Another script's, and one that never ran, from the same mark.
        assert_eq!(last_good_of("aaa").1.as_deref(), Some(ids[297].as_str()));
        let (read, hit) = last_good_of("zzz");
        assert_eq!(hit, None);
        assert!(read < 16 * 1024, "read {read}");
        // A newer run that went through, appended since.
        let newer = run_of(300, "bbb", "ok").id;
        assert_eq!(last_good_of("bbb").1, Some(newer.clone()));
        // A newer run that did not is no good run.
        run_of(301, "bbb", "failed");
        assert_eq!(last_good_of("bbb").1, Some(newer.clone()));
        // The newest is good no longer (its record was saved again, with
        // another status): the index is read whole for the next.
        run_of(300, "bbb", "unburned");
        assert_eq!(last_good_of("bbb").1.as_deref(), Some(ids[298].as_str()));
        // And one that was removed.
        fs::remove_dir_all(runs_dir().join(&ids[297])).unwrap();
        remove(&ids[297]);
        assert_eq!(last_good_of("aaa").1.as_deref(), Some(ids[294].as_str()));
    }

    #[test]
    fn a_run_the_folder_no_longer_confirms_sends_the_search_to_the_next() {
        let _home = Home::new();
        let ids: Vec<String> = (0..6).map(|n| run_of(n, "aaa", "ok").id).collect();
        assert_eq!(last_good_of("aaa").1.as_deref(), Some(ids[5].as_str()));
        // `confirm` is the folder's word: it turns down the two newest.
        let asked = std::cell::RefCell::new(Vec::new());
        let hit = last_good_candidates("aaa", |id| {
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

    #[test]
    fn the_mark_names_the_run_the_whole_index_names_whatever_was_appended() {
        // Three scripts, and a few hundred lines in an order made by a
        // fixed rule: runs that go through and runs that do not, a run
        // saved again with another status, a run removed. After each
        // the mark's answer is held to the whole index's, for every
        // script, with a mark left wherever the last ask left one.
        let _home = Home::new();
        let scripts = ["aaa", "bbb", "ccc"];
        let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = |n: u64| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) % n
        };
        let mut live: Vec<(u32, &str)> = Vec::new();
        for n in 0..240u32 {
            let script = scripts[next(3) as usize];
            match next(10) {
                // Saved again, with a status that is not good.
                0 | 1 if !live.is_empty() => {
                    let (m, s) = live[next(live.len() as u64) as usize];
                    run_of(m, s, "failed");
                }
                // Removed.
                2 if !live.is_empty() => {
                    let at = next(live.len() as u64) as usize;
                    let (m, _) = live.remove(at);
                    let id = format!("20260101T{:06}-{:06x}", m, m);
                    fs::remove_dir_all(runs_dir().join(&id)).unwrap();
                    remove(&id);
                }
                3 => {
                    run_of(n, script, "failed");
                    live.push((n, script));
                }
                _ => {
                    run_of(n, script, "ok");
                    live.push((n, script));
                }
            }
            // Not every time: a mark that is behind is the usual case.
            if next(3) == 0 {
                continue;
            }
            for script in scripts {
                let whole = last_good_by_scan(script, |id| Some(id.to_string())).unwrap();
                assert_eq!(last_good_of(script).1, whole, "{script} after line {n}");
            }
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
