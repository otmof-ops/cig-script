// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Append-only journal of executed ops with before-state snapshots, and
//! the rollback that replays it in reverse.
//!
//! The journal is write-ahead: the entry and its snapshot are on disk, and
//! synced, before the effect happens. A process killed mid-burn leaves a
//! record `cig unburn` can replay. Symlinks are recorded as links (their
//! target), never as copies of what they point at.

use super::Op;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// What a path looked like before an op touched it.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Before {
    Absent,
    File {
        snapshot: PathBuf,
        sha256: String,
        bytes: u64,
        /// The file's own mode, when the snapshot is a shared tin object
        /// whose mode is not the file's.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<u32>,
        /// The file's modification time, nanoseconds since the epoch, put
        /// back on restore so mtime-driven tools see what they saw before.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mtime_ns: Option<u64>,
        /// Where the bytes are when git holds them: the repository and the
        /// blob, instead of a copy in the tin (`snapshot` is empty then).
        /// Our own hash travels too, so the bytes are checked on the way
        /// back whatever git says.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        git: Option<GitBlob>,
    },
    Dir {
        snapshot: PathBuf,
    },
    /// A directory stood here, its contents journaled on their own: a hop
    /// deleted it, or replaced it with a file. Rollback makes the directory
    /// again, with its mode, before the entries for what was inside it.
    Directory {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mtime_ns: Option<u64>,
    },
    /// A symbolic link: restored as a link to the same target.
    Symlink {
        target: PathBuf,
    },
    /// The path was moved; rollback moves it back from `to`.
    Moved {
        to: PathBuf,
    },
}

impl Before {
    /// The (mtime, size) a restore of this state leaves, when it is a file
    /// whose time was recorded.
    pub fn stamp(&self) -> Option<(u64, u64)> {
        match self {
            Before::File {
                mtime_ns: Some(m),
                bytes,
                ..
            } => Some((*m, *bytes)),
            _ => None,
        }
    }

    /// This state as `after.json` would record it, for the kinds a
    /// changed-since check can compare.
    pub fn as_path_state(&self) -> Option<PathState> {
        match self {
            Before::Absent => Some(PathState::Absent),
            Before::File { sha256, bytes, .. } => Some(PathState::File {
                sha256: sha256.clone(),
                bytes: *bytes,
            }),
            _ => None,
        }
    }
}

/// A blob in a git repository: the bytes a run refers to without copying.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitBlob {
    /// The work tree, as the disk spells it.
    pub repo: PathBuf,
    /// The object id, as the repository hashes (SHA-1, or SHA-256).
    pub blob: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BeforeState {
    pub path: PathBuf,
    #[serde(flatten)]
    pub before: Before,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub seq: u64,
    pub at: String,
    pub reversible: bool,
    pub op: Op,
    pub before: Vec<BeforeState>,
    /// Rolled back already, by a retry inside the run; skipped by `unburn`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub undone: bool,
    /// Put back whole by a rollback that left other entries failed, so the
    /// plain `unburn` that finishes the job skips it. Kept as a marker line
    /// after the entry, never in the entry itself.
    #[serde(skip)]
    pub restored: bool,
    /// What a rollback of this entry moved into the tin instead of
    /// destroying: a file saved while the hop ran, or the hop's own output.
    /// `cig unburn <id> --give-back` puts them back. Kept as a marker line
    /// after the entry; the newest marker is the current list.
    #[serde(skip)]
    pub took: Vec<BeforeState>,
    /// What the newest `--give-back` of this entry left at each path it
    /// put back, so the next one can tell an edit made since from its own
    /// work. Kept in the same marker line as `took`.
    #[serde(skip)]
    pub left_after: Vec<LeftState>,
    /// An irreversible op inside a `burn { } unburn { }` block: the
    /// compensation covers it, so the plan says `compensated`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub compensated: bool,
    /// For `Op::Compensate`: the compensation itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compensation: Option<Compensation>,
}

/// A compensation: the `unburn { }` block's source and the state map it
/// was journaled with. It runs later, in another process, from this alone.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Compensation {
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_name: Option<String>,
    #[serde(default)]
    pub state: serde_json::Value,
    /// The state map as rows, where it nests too deep for the tree that `state` is
    /// ([`crate::stdlib::json::keep`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub state_rows: Vec<serde_json::Value>,
    pub line: u32,
    /// The burn's name (`burn (s, "deploy")`), used in place of the line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// A command instead of source: what a hop said undoes it, through the
    /// burn protocol (`docs/PROTOCOL.md`). Run with no shell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<Vec<String>>,
    /// Where that command runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<PathBuf>,
}

/// The shape of `journal.jsonl` and `after.json` this cig writes. The
/// journal's first line says which; a cig that reads an older format reads
/// it as it always did, and a newer one is refused by its number (E808).
/// Format 3 (1.9.0) signs the chain: `prev` is an HMAC-SHA256 under the
/// `journal-mac` subkey of the line before it, so a script that rewrites the
/// journal cannot recompute it without the key; `journal_sign = off` keeps
/// writing format 2 for anyone who needs older cigs to read new runs.
/// Format 2 (1.5.0) chains the lines: each carries `prev`, the SHA-256 of
/// the line before it as written, and the first line that of the run's id,
/// so a line edited, removed or reordered after the run no longer fits.
pub const JOURNAL_FORMAT: u32 = 3;

/// What a journal says of itself, on a line of its own, before the first state
/// map in it that is kept as rows ([`Compensation::state_rows`]). An older cig
/// doesn't know those and would run the undo with no state. It refuses the run
/// by this number instead, as it refuses a journal of a newer format, and the
/// cig that wrote it does the undo. A journal without such a state never says it,
/// and older cigs read it.
pub const ROWS_FORMAT: u32 = 4;

/// The state of a journal's hash chain, found when it was loaded. A format
/// 1 journal has no chain and is never checked.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Chain {
    /// The format the journal declared (0 for one from before 1.2.0).
    pub format: u32,
    /// The run id the first line names (format 2), which the chain seeds from.
    pub run: Option<String>,
    /// Lines read, the format line included and a damaged last line aside.
    pub lines: usize,
    /// The first line whose `prev` is not the hash of the line before it.
    pub broken_at: Option<ChainBreak>,
    /// A signed journal (format 3) whose very first link does not verify
    /// under this machine's key: signed by another key. Not tampering,
    /// which breaks the chain part-way (E708, not E760).
    #[serde(default)]
    pub other_key: bool,
    /// A signed journal this cig could not check: the tin's key is not
    /// available. Nothing is judged; a note, never a refusal.
    #[serde(default)]
    pub unverified: bool,
    /// The links of the journal's last entry and of every mark behind it: a
    /// record saved at any of these is of this journal, which has only been
    /// marked since.
    #[serde(skip)]
    last_links: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ChainBreak {
    /// The line in `journal.jsonl`, counted from 1.
    pub line: usize,
    pub reason: String,
}

impl Chain {
    /// Does this journal carry a chain at all?
    pub fn checked(&self) -> bool {
        self.format >= 2
    }

    /// Every line fits the one before it (true for a journal with no chain).
    pub fn intact(&self) -> bool {
        self.broken_at.is_none()
    }

    /// Does this journal go on from `head`, a record's, with nothing but
    /// marks (restored, undone) signed by this machine's key? An unburn
    /// that was cut short leaves it so: its marks are written, and the
    /// record is saved after them. Only a signed journal can say it. The
    /// links of any other are hashes that whoever adds a line can make.
    pub fn only_marked_since(&self, head: &str) -> bool {
        self.format >= 3
            && self.intact()
            && !self.other_key
            && !self.unverified
            && self.last_links.iter().rev().skip(1).any(|l| l == head)
    }
}

/// HMAC-SHA256 under the journal's MAC key, hex.
fn hmac_hex(key: &[u8; 32], bytes: &[u8]) -> String {
    use hmac::Mac;
    let mut m = hmac::Hmac::<sha2::Sha256>::new_from_slice(key).expect("HMAC takes any key length");
    m.update(bytes);
    hex::encode(m.finalize().into_bytes())
}

/// One link of the chain: keyed (format 3) or plain (format 2). A `Key`
/// here is the format-3 journal MAC subkey.
fn link(key: Option<&super::seal::Key>, bytes: &[u8]) -> String {
    match key {
        Some(k) => hmac_hex(k.as_bytes(), bytes),
        None => sha256_hex(bytes),
    }
}

/// The journal MAC subkey, when the master key can be had. The key wipes
/// itself when it is let go.
fn journal_key() -> Option<super::seal::Key> {
    super::seal::key()
        .ok()
        .map(|(m, _)| super::seal::derive(&m, super::seal::LABEL_JOURNAL_MAC))
}

/// Every candidate journal MAC subkey: the current one, plus one derived
/// from each stash key a rekey left on disk. A rekey that has re-signed a
/// journal under the NEW master but not yet swapped the keeper leaves the
/// journal under NEW while `seal::key()` still gives OLD; the stash's
/// derivation covers that gap (and the reverse one). The stashes are
/// honoured only when they prove the primary (SEC-004 H2).
fn candidate_journal_keys() -> Vec<super::seal::Key> {
    let mut keys = Vec::new();
    let Ok((master, _)) = super::seal::key() else {
        return keys;
    };
    keys.push(super::seal::derive(&master, super::seal::LABEL_JOURNAL_MAC));
    for sk in super::seal::secondary_keys(&master) {
        keys.push(super::seal::derive(&sk, super::seal::LABEL_JOURNAL_MAC));
    }
    keys
}

/// Pick the journal MAC subkey this journal was signed with, by trying
/// each candidate against the header line's `prev`. The header's `prev`
/// is `link(mac_key, id_bytes)`, so the key whose derivation matches is
/// the one that signed the chain. Returns `None` when no candidate is
/// available (no primary and no stashes), or when no candidate matches.
fn pick_journal_mac_key(header: &serde_json::Value) -> Option<super::seal::Key> {
    let id = header.get("run").and_then(|r| r.as_str())?;
    let header_prev = header.get("prev").and_then(|p| p.as_str())?;
    // No candidate match: the journal is from another machine, or the
    // key is simply not available here. Returning None leaves the
    // chain-check path to mark the journal `other_key`, same as before.
    candidate_journal_keys()
        .into_iter()
        .find(|k| link(Some(k), id.as_bytes()) == header_prev)
}

/// Does the setting ask for signed journals? (`journal_sign`, on by default.)
fn signing_wanted() -> bool {
    crate::config::Config::load().get("journal_sign") != "off"
}

/// What `tail_head` found in a journal file without reading every line
/// (#177). The computed `Head` is `link(mac_key, last_line_bytes)` for
/// the last complete line on disk: the hash a run.json records when the
/// run ends, so it compares directly with `rec.journal_head` and with
/// the ledger's `head` for the run.
pub enum TailHead {
    /// The last line's head: compare with `rec.journal_head` and with the
    /// ledger line's `head` for this run.
    Head(String),
    /// Format 1 (from before 1.5.0): no chain, nothing to compare.
    NoChain,
    /// Format 3 header does not fit any key this cig has: the journal was
    /// signed by another key (another machine's, one since replaced).
    /// Comparing the head would mean nothing, and `cig unburn` would
    /// refuse this run with E708 as it stands.
    OtherKey,
    /// Format 3 but no MAC key is available here (no primary, no
    /// stash): nothing is judged, as `load()` does.
    Unverifiable,
    /// The journal is empty or has only its header line (no body): a
    /// run that burned nothing, or one whose header was written but no
    /// burn landed. A record with `journal_head = None` is consistent
    /// with this; a record with a head is not, and the caller flags it.
    Empty,
    /// The journal is missing (`NotFound`).
    Missing,
}

/// Compute a journal's chain head from its tail alone: the first line
/// gives the format and (for format 3) picks the MAC key, and the file
/// is read back from the end to find the last complete line, whose
/// bytes are hashed under that key. One cheap read per run — kept
/// bounded by `TAIL_WINDOW` and doubled when a journal's last line is
/// long enough to cross the window boundary — so a whole-history check
/// (`cig runs --verify`) stays quick at ten thousand runs (#177, #149).
pub fn tail_head(run_dir: &Path) -> io::Result<TailHead> {
    let path = run_dir.join("journal.jsonl");
    match fs::File::open(&path) {
        Ok(mut f) => {
            let len = f.metadata()?.len();
            tail_head_of(&mut f, len)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            // A compressed journal: its tail is read from the stream.
            match super::pack::read_journal_text(run_dir) {
                Ok(text) => {
                    let len = text.len() as u64;
                    tail_head_of(&mut io::Cursor::new(text.into_bytes()), len)
                }
                Err(z) if z.kind() == io::ErrorKind::NotFound => Ok(TailHead::Missing),
                Err(z) => Err(z),
            }
        }
        Err(e) => Err(e),
    }
}

fn tail_head_of<F: Read + Seek>(f: &mut F, len: u64) -> io::Result<TailHead> {
    if len == 0 {
        return Ok(TailHead::Empty);
    }
    // --- the first line: format, and the MAC key for a signed journal ---
    // A journal's header line is comfortably shorter than 4 KiB.
    let mut head_buf = vec![0u8; 4096];
    f.seek(SeekFrom::Start(0))?;
    let read = f.read(&mut head_buf)?;
    let head_bytes = &head_buf[..read];
    let first_end = head_bytes
        .iter()
        .position(|&b| b == b'\n')
        .unwrap_or(head_bytes.len());
    let first_line = &head_bytes[..first_end];
    let header: serde_json::Value = match serde_json::from_slice(first_line) {
        Ok(v) => v,
        // No parseable header: not a chain this tool can judge.
        Err(_) => return Ok(TailHead::NoChain),
    };
    let format = header.get("format").and_then(|f| f.as_u64()).unwrap_or(0) as u32;
    if format < 2 {
        return Ok(TailHead::NoChain);
    }
    let mac_key: Option<super::seal::Key> = if format >= 3 {
        match pick_journal_mac_key(&header) {
            Some(k) => Some(k),
            // The header does not fit any candidate key. When this
            // machine has no key at all (no primary, no stash), the
            // journal is simply unverifiable here. When it has a key
            // but none fits, the journal was signed by another key.
            None => {
                if candidate_journal_keys().is_empty() {
                    return Ok(TailHead::Unverifiable);
                }
                return Ok(TailHead::OtherKey);
            }
        }
    } else {
        None
    };
    // The file has lines beyond the header: find the last complete one.
    // Read back from the end in TAIL_WINDOW-sized bites; double the
    // window if a line is long enough to cross it, so a very long
    // last line still fits in at most a handful of reads.
    const TAIL_WINDOW: u64 = 64 * 1024;
    let mut window = TAIL_WINDOW;
    loop {
        let off = len.saturating_sub(window);
        f.seek(SeekFrom::Start(off))?;
        let mut buf = Vec::with_capacity((len - off) as usize);
        io::Read::by_ref(f).take(len - off).read_to_end(&mut buf)?;
        // Strip a torn tail (a crashed append left half a line without
        // a newline). A journal that ends mid-line is truncated; the
        // last *complete* line is the one we report.
        if !buf.is_empty() && buf[buf.len() - 1] != b'\n' {
            if let Some(i) = buf.iter().rposition(|&b| b == b'\n') {
                buf.truncate(i + 1);
            } else {
                // The whole window is one torn line. Widen if we can.
                if off == 0 {
                    return Ok(TailHead::Empty);
                }
                window = window.saturating_mul(2);
                continue;
            }
        }
        // buf now ends on '\n' (or is empty). Find the last line by
        // the penultimate newline.
        if buf.is_empty() {
            return Ok(TailHead::Empty);
        }
        let last_line_end = buf.len() - 1; // drop trailing '\n'
        let before = &buf[..last_line_end];
        let line_start = before
            .iter()
            .rposition(|&b| b == b'\n')
            .map(|i| i + 1)
            .unwrap_or(0);
        if line_start == 0 && off > 0 {
            // The last line reaches further back than this window;
            // widen and try again.
            window = window.saturating_mul(2);
            continue;
        }
        let line = &buf[line_start..last_line_end];
        // The header's own hash is not an "end of run" head: a
        // header-only file reads as Empty.
        if off == 0 && line_start == 0 && line == first_line {
            return Ok(TailHead::Empty);
        }
        return Ok(TailHead::Head(link(mac_key.as_ref(), line)));
    }
}

/// Rewrite a journal's chain under another link: this machine's keyed chain
/// (format 3) when a parcel's run is taken in, or the plain chain (format 2)
/// when `to_key` is `None`. Every line's `prev` is recomputed from the
/// header's seed; the header's `format` is set to match; nothing else in a
/// line changes. Returns the new text and the new head.
pub fn rechain(text: &str, to_key: Option<&super::seal::Key>) -> (String, String) {
    let mut out = String::new();
    let mut prev: Option<String> = None;
    let lines = lines_of(text);
    for (n, (raw, _)) in lines.iter().enumerate() {
        // One that nests too deep to be read whole keeps what is in it: only its
        // link is written anew.
        let is_deep = levels(raw) > OLD_LEVELS + AROUND;
        let own = prev.as_ref().filter(|_| is_deep);
        if let Some(line) = own.and_then(|prev| relinked(raw, prev)) {
            prev = Some(link(to_key, line.as_bytes()));
            out.push_str(&line);
            out.push('\n');
            continue;
        }
        let mut v = match line_json(raw) {
            Ok(v) => v,
            Err(_) => match behind_a_cut(raw) {
                Some((_, v)) => v,
                // The rest of a line that a crash cut off is nothing to keep.
                None if lines.get(n + 1).is_none_or(|(_, is_behind)| *is_behind) => continue,
                None => {
                    out.push_str(raw);
                    out.push('\n');
                    continue;
                }
            },
        };
        // The header is the first line. One further down that has a number says
        // what a cig has to know to read on ([`ROWS_FORMAT`]), and that stays.
        if n == 0 && v.get("format").is_some() && v.get("op").is_none() {
            v["format"] =
                serde_json::Value::from(if to_key.is_some() { JOURNAL_FORMAT } else { 2 });
            if let Some(id) = v.get("run").and_then(|r| r.as_str()).map(str::to_string) {
                prev = Some(link(to_key, id.as_bytes()));
            }
        }
        if let Some(p) = &prev {
            v["prev"] = serde_json::Value::String(p.clone());
        }
        let line = serde_json::to_string(&v).unwrap_or_else(|_| raw.to_string());
        prev = Some(link(to_key, line.as_bytes()));
        out.push_str(&line);
        out.push('\n');
    }
    (out, prev.unwrap_or_default())
}

/// Re-sign a run's journal under this machine's key, in place, and return
/// the new head (to record on the run). Used when a parcel's run is taken
/// in: the record then verifies here like any other. With no key to be
/// had, the journal is left as it came (it reads as another key's, E708).
pub fn resign_in_place(run_dir: &Path) -> io::Result<Option<String>> {
    let Some(key) = journal_key() else {
        return Ok(None);
    };
    resign_in_place_under(run_dir, &key)
}

/// `resign_in_place` with the MAC subkey given explicitly. `cig tin rekey`
/// calls this with the new journal-mac subkey, because the in-process
/// cached master is still the old one (the `OnceLock` for `seal::key()`
/// was filled before the swap); working from a cached stale key would
/// write an old MAC over the new one.
pub fn resign_in_place_under(
    run_dir: &Path,
    mac_key: &super::seal::Key,
) -> io::Result<Option<String>> {
    super::pack::ensure_plain(run_dir)?;
    let path = run_dir.join("journal.jsonl");
    let text = match fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let (new_text, head) = rechain(&text, Some(mac_key));
    let tmp = run_dir.join("journal.jsonl.resign");
    fs::write(&tmp, new_text.as_bytes())?;
    let f = fs::File::open(&tmp)?;
    full_sync_data(&f)?;
    drop(f);
    fs::rename(&tmp, &path)?;
    sync_dir(run_dir)?;
    Ok(Some(head))
}

/// Only re-sign a journal that was signed to begin with. A format-2
/// journal (no MAC key, plain-SHA chain) is left as-is: the master key
/// never signed it, so there is no signature of ours to rotate, and
/// quietly upgrading it to signed would make a run that was never
/// vouched for look like one that was (finding 3). Returns the new head
/// when the journal was signed and re-signed, `None` otherwise.
pub fn resign_signed_in_place_under(
    run_dir: &Path,
    mac_key: &super::seal::Key,
) -> io::Result<Option<String>> {
    super::pack::ensure_plain(run_dir)?;
    let path = run_dir.join("journal.jsonl");
    let text = match fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    // Peek at the first intact line's declared format.
    let first_format: Option<u32> = text
        .lines()
        .find(|l| !l.trim().is_empty())
        .and_then(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .and_then(|v| v.get("format").and_then(|f| f.as_u64()).map(|n| n as u32));
    match first_format {
        Some(f) if f >= 3 => resign_in_place_under(run_dir, mac_key),
        _ => Ok(None),
    }
}

/// A state map was written into its line as the tree it is up to cig 1.26.0, however deep.
/// So many levels of one are read back.
const OLD_LEVELS: usize = 1_000;

/// What stands around a state map in its line: the entry, the compensation, and the map.
const AROUND: usize = 3;

/// A line of a journal. `serde_json` reads 128 levels and calls a line that nests deeper
/// damaged, and then nothing of that run could be undone.
///
/// A state map that is deeper than [`OLD_LEVELS`] is left where it is, and the undo that
/// needs it says so when it is run. The rest of the run is undone.
pub fn line_json(line: &str) -> serde_json::Result<serde_json::Value> {
    let read = serde_json::from_str(line);
    let deep = match &read {
        Ok(_) => 0,
        Err(_) => levels(line),
    };
    if deep < 128 {
        return read;
    }
    if deep > OLD_LEVELS + AROUND {
        let without = without_state(line);
        return without.map_or(read, |line| serde_json::from_str(&line));
    }
    let mut from = serde_json::Deserializer::from_str(line);
    from.disable_recursion_limit();
    let v = serde_json::Value::deserialize(&mut from)?;
    from.end()?;
    Ok(v)
}

/// `line` with rows that are none ([`Compensation::state_rows`]) in the place of its state
/// map, if it is an entry with one.
fn without_state(line: &str) -> Option<String> {
    const STATE: &str = "\"state\":";
    let (mut depth, mut from) = (0_usize, None);
    for (at, byte) in outside_texts(line) {
        match byte {
            b'"' if depth == 2 && from.is_none() && line[at..].starts_with(STATE) => {
                from = Some(at);
            }
            b'[' | b'{' => depth += 1,
            b']' | b'}' => {
                depth = depth.saturating_sub(1);
                if let (Some(from), 2) = (from, depth) {
                    let (before, behind) = (&line[..from], &line[at + 1..]);
                    return Some(format!("{before}\"state_rows\":[null]{behind}"));
                }
            }
            _ => {}
        }
    }
    None
}

/// The bytes of a line of JSON that are in no text, and the quote that begins each text.
fn outside_texts(line: &str) -> impl Iterator<Item = (usize, u8)> + '_ {
    let (mut in_text, mut is_escaped) = (false, false);
    line.bytes().enumerate().filter(move |(_, byte)| {
        let was_in = in_text;
        match byte {
            _ if is_escaped => is_escaped = false,
            b'\\' if in_text => is_escaped = true,
            b'"' => in_text = !in_text,
            _ => {}
        }
        !was_in
    })
}

/// The lines of a journal, and of each whether it stood right behind the one before it.
/// A crash can cut off a line's end alone, and cigs up to 1.26.0 wrote the next line there.
/// `}{` is in no JSON, not in a text either with the quote that follows here.
fn lines_of(text: &str) -> Vec<(&str, bool)> {
    let mut all = Vec::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let (mut rest, mut is_behind) = (line, false);
        while let Some(at) = rest.find("}{\"seq\":") {
            let (one, behind) = rest.split_at(at + 1);
            all.push((one, is_behind));
            (rest, is_behind) = (behind, true);
        }
        all.push((rest, is_behind));
    }
    all
}

/// What stands whole behind the rest of a line that a crash cut off. Cigs up to 1.26.0
/// wrote the first marker of an undo there.
fn behind_a_cut(line: &str) -> Option<(&str, serde_json::Value)> {
    let marks = line.match_indices("{\"seq\":").filter(|(at, _)| *at > 0);
    marks.into_iter().find_map(|(at, _)| {
        let marker = line.get(at..)?;
        let v: serde_json::Value = serde_json::from_str(marker).ok()?;
        (v.get("op").is_none() && v["prev"].is_string()).then_some((marker, v))
    })
}

/// `line` with another link to the one before it. That is the last thing in a line.
fn relinked(line: &str, prev: &str) -> Option<String> {
    let at = line.rfind("\"prev\":\"")?;
    let link = line.get(at..)?;
    let is_last = link.ends_with("\"}") && link.matches('"').count() == 4;
    is_last.then(|| format!("{}\"prev\":\"{prev}\"}}", &line[..at]))
}

/// The name that a compensation's source has in a line with rows. A cig that doesn't know
/// rows finds no source there and can't run the undo, whoever took the number out of the
/// journal before: an older cig writes its own over it when a run comes in a parcel.
const SOURCE: &str = "source_with_rows";

/// The line of an entry whose state map is kept as rows says its source by another name.
fn rename_source(v: &mut serde_json::Value, from: &str, to: &str) {
    let own = v.get_mut("compensation").and_then(|c| c.as_object_mut());
    if let Some(own) = own {
        if let Some(source) = own.shift_remove(from) {
            own.insert(to.to_string(), source);
        }
    }
}

/// How deep the lists and maps of a line of JSON nest.
fn levels(line: &str) -> usize {
    let (mut now, mut most) = (0_usize, 0);
    for (_, byte) in outside_texts(line) {
        match byte {
            b'[' | b'{' => {
                now += 1;
                most = most.max(now);
            }
            b']' | b'}' => now = now.saturating_sub(1),
            _ => {}
        }
    }
    most
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(bytes))
}

/// The id a run directory was made under, for the chain's first line.
fn dir_id(run_dir: &Path) -> String {
    run_dir
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default()
}

/// What the first line of a run's journal carries as `prev`: the hash of
/// the run's id, which the line names too (`run`), so a renamed directory
/// still verifies and `--verify` can say the name no longer matches.
fn chain_seed(run_id: &str) -> String {
    sha256_hex(run_id.as_bytes())
}

/// Paths a stretch's combined restore (#149) treats specially, by run
/// folder: `.1` the paths this run does not write back (an older run of the
/// stretch restores them to an earlier state, so the write would be undone
/// at once), `.2` the paths whose "changed since" check this run skips (a
/// newer run of the stretch already checked them and left them as it found
/// them). Set by `cig unburn --to/--since/--last`, empty otherwise.
type PathSet = std::collections::BTreeSet<PathBuf>;
static COMBINED: std::sync::Mutex<Vec<(PathBuf, PathSet, PathSet)>> =
    std::sync::Mutex::new(Vec::new());

/// Does the stretch in progress leave `path` of this run's journal for an
/// older run to put back? The after-rollback check does not judge such a
/// path: it is the older run's to restore.
pub fn left_for_older_run(run_dir: &Option<PathBuf>, path: &Path) -> bool {
    combined_for(run_dir).0.contains(path)
}

/// Install the combined-restore plan for the stretch in progress.
pub fn set_combined(plan: Vec<(PathBuf, PathSet, PathSet)>) {
    if let Ok(mut g) = COMBINED.lock() {
        *g = plan;
    }
}

fn combined_for(run_dir: &Option<PathBuf>) -> (PathSet, PathSet) {
    let Some(dir) = run_dir else {
        return Default::default();
    };
    COMBINED
        .lock()
        .ok()
        .and_then(|g| {
            g.iter()
                .find(|(d, _, _)| d == dir)
                .map(|(_, a, b)| (a.clone(), b.clone()))
        })
        .unwrap_or_default()
}

pub struct Journal {
    run_dir: Option<PathBuf>,
    file: Option<fs::File>,
    entries: Vec<Entry>,
    /// What the rollbacks of this journal wrote down before they began.
    begun: Begun,
    /// The format the journal on disk declares; 0 for one from before 1.2.0.
    format: u32,
    /// The last line on disk was cut short (a crash mid-append); what came
    /// before it loaded.
    truncated: bool,
    /// The SHA-256 of the last line on disk, which the next line carries as
    /// `prev`; `run.json` records it when the run ends.
    head: String,
    /// What the chain check found when the journal was loaded.
    chain: Chain,
    /// The MAC key a signed journal (format 3) links with; `None` for an
    /// unsigned one, or when the key could not be had. Wiped on drop.
    mac_key: Option<super::seal::Key>,
    /// The first line is not written yet. It is written, and the key asked
    /// for, with the first entry, so a run that burns nothing never touches
    /// the keyring (#129).
    pending: bool,
    /// The run's record, its folder and its line in the run index are
    /// written but not yet flushed to the disk (`open_new_run`). They are
    /// flushed before anything else the first burn does, in the order the
    /// start of a run used to flush them, so a run that burns nothing
    /// makes nothing durable and a run that burns is as durable as before
    /// from its first burn on.
    undurable: bool,
    /// The line with [`ROWS_FORMAT`] is in it.
    says_rows: bool,
    /// Where the rest of a line lies that a crash cut off, or where the end of
    /// the last one is missing. The next line is written there, on a line of
    /// its own, and not behind it, where nobody could read it.
    torn_at: Option<u64>,
}

impl Drop for Journal {
    fn drop(&mut self) {
        // Snapshots flushed in a group are never left unflushed past the
        // journal that points at them.
        let _ = super::tin::sync_deferred();
    }
}

#[derive(Debug, Default, Serialize)]
pub struct RollbackReport {
    pub restored: Vec<String>,
    pub irreversible: Vec<String>,
    /// Irreversible ops a compensation covers.
    pub compensated: Vec<String>,
    /// Compensations found and not run (no runner was given), newest first.
    pub compensations: Vec<Compensation>,
    pub failed: Vec<String>,
    /// Files the rollback moved into the tin instead of destroying, so a
    /// save made while a hop ran can be given back.
    pub took: Vec<String>,
    /// Everything that happened, in the order it happened: (label, text).
    /// Labels: restored, compensated, cannot undo, failed, left, gave back.
    pub actions: Vec<(String, String)>,
}

/// Runs a compensation on the journal's behalf; `Err` is the message.
pub type CompensationRunner<'a> = &'a mut dyn FnMut(&Compensation) -> Result<(), String>;

impl RollbackReport {
    pub fn clean(&self) -> bool {
        self.failed.is_empty()
    }
}

impl Journal {
    pub fn open(run_dir: Option<PathBuf>) -> Result<Self, io::Error> {
        Self::open_inner(run_dir, false)
    }

    /// `open` for the journal of a run that has just begun: its record was
    /// saved without a flush (`RunRecord::save_unsynced`), and its folder is
    /// not flushed here either. Both are flushed by the first burn
    /// (`make_durable`), before its before-state is taken and before its
    /// journal line is written.
    pub fn open_new_run(run_dir: PathBuf) -> Result<Self, io::Error> {
        Self::open_inner(Some(run_dir), true)
    }

    fn open_inner(run_dir: Option<PathBuf>, new_run: bool) -> Result<Self, io::Error> {
        let mut head = String::new();
        let mut chain = Chain::default();
        let mut format = JOURNAL_FORMAT;
        let mut mac_key: Option<super::seal::Key> = None;
        let mut pending = false;
        let mut says_rows = false;
        let mut torn_at = None;
        let file = match &run_dir {
            Some(dir) => {
                fs::create_dir_all(dir.join("snapshots"))?;
                super::pack::ensure_plain(dir)?;
                let f = fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(dir.join("journal.jsonl"))?;
                if f.metadata()?.len() == 0 {
                    // The first line is written with the first entry
                    // (`write_header`), not now: a run that burns nothing
                    // never asks for the key.
                    pending = true;
                    chain.format = format;
                } else {
                    // Reopened: the chain goes on from the last intact line.
                    let mut loaded = Self::load(dir)?;
                    says_rows = loaded.says_rows;
                    torn_at = loaded.torn_at;
                    head = std::mem::take(&mut loaded.head);
                    chain = std::mem::take(&mut loaded.chain);
                    format = loaded.format;
                    mac_key = loaded.mac_key.take();
                }
                if !new_run {
                    sync_dir(dir)?;
                }
                Some(f)
            }
            None => None,
        };
        // Every new run's record is flushed by its first burn, whatever its
        // folder held before (a folder reused by an id that came round
        // again keeps its journal lines, and its fresh record is still
        // unflushed).
        let undurable = new_run && run_dir.is_some();
        Ok(Self {
            run_dir,
            file,
            entries: Vec::new(),
            begun: Begun::default(),
            format,
            truncated: false,
            head,
            chain,
            mac_key,
            pending,
            undurable,
            says_rows,
            torn_at,
        })
    }

    /// The run's record and folder are flushed to the disk: always, except
    /// for a run opened with `open_new_run` that has not burned yet.
    pub fn record_durable(&self) -> bool {
        !self.undurable
    }

    /// What the start of a run left unflushed, flushed now, at the first
    /// burn: the record (`run.json`), then the run's folder, with the names
    /// of the record, the journal and the snapshots in it. Nothing of the
    /// burn has happened yet: its before-state is taken after this, and its
    /// effect after its journal line is durable. A failure here refuses the
    /// burn (E702), as a journal that cannot be written does. The run index
    /// is not flushed: it is a cache of the run folders, and a line it lost
    /// to a power cut is found again (`runs_index`).
    pub(crate) fn make_durable(&mut self) -> io::Result<()> {
        if !self.undurable {
            return Ok(());
        }
        let Some(dir) = self.run_dir.clone() else {
            self.undurable = false;
            return Ok(());
        };
        // A record is never made durable ahead of the snapshots it stands
        // for (`RunRecord::save`); none can be pending before a first burn.
        super::tin::sync_deferred()?;
        sync_file(&dir.join("run.json"))?;
        sync_dir(&dir)?;
        self.undurable = false;
        Ok(())
    }

    /// The first line: it names the format and seeds the chain. It has no
    /// `op`, so a cig from before formats reads it as a marker and goes on.
    /// Signed (format 3) when the setting asks and the key can be had; else
    /// format 2. Written with the first entry, so a run that burns nothing
    /// never asks for the key (#129), and flushed with it: the entry's flush
    /// is of the same file, and nothing happens between the two. The
    /// journal's name is on the disk already (`make_durable`, `open_inner`).
    fn write_header(&mut self) -> io::Result<()> {
        let Some(dir) = self.run_dir.clone() else {
            return Ok(());
        };
        let Some(f) = &mut self.file else {
            return Ok(());
        };
        let mac_key = if signing_wanted() {
            journal_key()
        } else {
            None
        };
        let format = if mac_key.is_some() { JOURNAL_FORMAT } else { 2 };
        let id = dir_id(&dir);
        let line = format!(
            "{{\"format\":{format},\"run\":\"{id}\",\"prev\":\"{}\"}}",
            link(mac_key.as_ref(), id.as_bytes())
        );
        append_whole(f, format!("{line}\n").as_bytes())?;
        self.head = link(mac_key.as_ref(), line.as_bytes());
        self.format = format;
        self.chain.format = format;
        self.chain.lines = 1;
        self.mac_key = mac_key;
        self.pending = false;
        Ok(())
    }

    /// Nothing was ever written: the run burned nothing, so it has no head
    /// and the ledger has nothing to keep for it (#129).
    pub fn wrote_nothing(&self) -> bool {
        self.pending
    }

    /// Load a finished run's journal for `cig unburn`.
    pub fn load(run_dir: &Path) -> Result<Self, io::Error> {
        // Take the process's shared rekey lock BEFORE reading the
        // journal text (SEC-004 N2): a `cig tin rekey` that holds the
        // exclusive lock cannot then rewrite the file out from under
        // us. Without this order, an unburn that enters mid-rekey
        // reads the pre-rekey chain, the `seal::key()` call under
        // `journal_key()` blocks on the same lock, and when the rekey
        // finishes the appended compensation markers chain to a stale
        // head. Shared lock, held once per process; a verify-only
        // call pays the cost once and later `key()` calls skip it.
        super::seal::hold_shared_rekey_lock().map_err(io::Error::other)?;
        let text = super::pack::read_journal_text(run_dir)?;
        // A run that came in a parcel reads through its path map: the
        // lines stay as written (the chain holds), the paths are ours.
        let map = super::parcel::path_map_of(run_dir);
        let mut entries: Vec<Entry> = Vec::new();
        let mut begun = Begun::default();
        let mut truncated = false;
        let mut format = 0;
        let mut chain = Chain::default();
        // What this line's `prev` must be: the hash of the line before it,
        // or of the run's id for the first (the id the first line names;
        // the directory's name when it does not, as 1.4 journals do not).
        let mut expect = chain_seed(&dir_id(run_dir));
        // Set when the header says format 3: the key, or none (then nothing
        // is checked and the chain reads as another key's).
        let mut mac_key: Option<super::seal::Key> = None;
        let mut unverifiable = false;
        let mut says_rows = false;
        let mut torn_at = None;
        let lines = lines_of(&text);
        // Where each entry sits, by its number: a marker finds its entry in
        // one lookup, not a walk over every entry before it.
        let mut index: std::collections::HashMap<u64, usize> =
            std::collections::HashMap::with_capacity(lines.len());
        for (i, (line, _)) in lines.iter().enumerate() {
            let behind = || behind_a_cut(line).filter(|(_, v)| v["prev"] == expect.as_str());
            let (line, mut v) = match line_json(line).map_err(|e| (e, behind())) {
                Ok(v) => (*line, v),
                Err((_, Some(whole))) => whole,
                Err(_) if lines.get(i + 1).is_some_and(|(_, is_behind)| *is_behind) => continue,
                // Only the last line may be damaged: that is what a crash
                // mid-append leaves. Everything before it is intact and usable.
                Err(_) if i + 1 == lines.len() => {
                    truncated = true;
                    torn_at = Some((line.as_ptr() as usize - text.as_ptr() as usize) as u64);
                    break;
                }
                Err((e, _)) => return Err(io::Error::new(io::ErrorKind::InvalidData, e)),
            };
            if let Some(f) = v.get("format").and_then(|f| f.as_u64()) {
                if v.get("op").is_none() {
                    // The first line never says more than what this cig writes there.
                    let most = if i == 0 { JOURNAL_FORMAT } else { ROWS_FORMAT };
                    if f > u64::from(most) {
                        let version = fs::read_to_string(run_dir.join("run.json"))
                            .ok()
                            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
                            .and_then(|r| r["version"].as_str().map(str::to_string))
                            .unwrap_or_default();
                        return Err(super::runs::newer_format(
                            "journal.jsonl",
                            (f as u32, most),
                            &version,
                        ));
                    }
                    says_rows |= f == u64::from(ROWS_FORMAT);
                }
                // The header is the first line, and says how the lines are chained.
                if i == 0 && v.get("op").is_none() {
                    format = f as u32;
                    chain.format = format;
                    if format >= 3 {
                        // During a rekey mid-transition a signed journal
                        // may be under either the current or a stash's
                        // derivation. Pick the one whose link matches
                        // this header's own `prev`; if none does, the
                        // key is simply not available and the chain is
                        // left `unverified` as before.
                        mac_key = pick_journal_mac_key(&v).or_else(journal_key);
                        if mac_key.is_none() {
                            unverifiable = true;
                            chain.unverified = true;
                        }
                    }
                    if let Some(id) = v.get("run").and_then(|r| r.as_str()) {
                        expect = link(mac_key.as_ref(), id.as_bytes());
                        chain.run = Some(id.to_string());
                    }
                }
            }
            // From format 2 on, every line names the hash of the line before
            // it. The first break is kept; what follows it is read all the
            // same, so the record can still be shown.
            if chain.format >= 2 && chain.broken_at.is_none() && !unverifiable {
                let reason = match v.get("prev").and_then(|p| p.as_str()) {
                    Some(p) if p == expect => None,
                    Some(_) if i == 0 && chain.format >= 3 => {
                        // The very first link does not verify: this journal
                        // was signed by another key (another machine, a key
                        // since replaced). Nothing after it can be judged.
                        chain.other_key = true;
                        unverifiable = true;
                        None
                    }
                    // A signed journal's links are MACs under the tin's
                    // key: one that does not match was not signed by it.
                    Some(_) if chain.format >= 3 => Some(
                        "its signature does not match: this line was not signed by your key (edited, removed or reordered, or re-chained by something without the key)",
                    ),
                    Some(_) => Some(
                        "its prev is not the hash of the line before it: a line was edited, removed or reordered",
                    ),
                    None => Some("it carries no prev, which every line of this format does"),
                };
                if let Some(reason) = reason {
                    chain.broken_at = Some(ChainBreak {
                        line: i + 1,
                        reason: reason.to_string(),
                    });
                }
            }
            expect = link(mac_key.as_ref(), line.as_bytes());
            chain.lines = i + 1;
            if v.get("op").is_some() {
                chain.last_links.clear();
                // The run went on: that rollback was a retry's.
                begun.before = false;
            }
            chain.last_links.push(expect.clone());
            // Markers: `{"seq": N, "undone": true}` says an earlier entry was
            // rolled back by a retry, or never happened (`"failed": true`);
            // `{"seq": N, "compensated": true}` says its block completed and
            // the compensation recorded after it covers the op.
            if v.get("op").is_none() {
                if v.get("rollback").is_some() {
                    if let Ok(mut b) = serde_json::from_value::<Begun>(v) {
                        for l in &mut b.left {
                            l.path = super::parcel::remap(&l.path, &map);
                        }
                        begun.moved.append(&mut b.moved);
                        begun.left.append(&mut b.left);
                        begun.before = true;
                    }
                    continue;
                }
                let seq = v.get("seq").and_then(|n| n.as_u64());
                let target = seq
                    .and_then(|seq| index.get(&seq).copied())
                    .and_then(|at| entries.get_mut(at));
                if let Some(e) = target {
                    if v.get("undone").and_then(|u| u.as_bool()) == Some(true) {
                        e.undone = true;
                    }
                    if v.get("going_home").is_some() {
                        begun.going_home.insert(e.seq);
                    }
                    if v.get("home").is_some() {
                        begun.home.insert(e.seq);
                    }
                    // What a move was to bring home, with "going_home".
                    if let Some(found) = v.get("found") {
                        let found: Vec<LeftState> =
                            serde_json::from_value(found.clone()).unwrap_or_default();
                        begun.left.extend(found.into_iter().map(|mut l| {
                            l.path = super::parcel::remap(&l.path, &map);
                            l
                        }));
                    }
                    if v.get("restored").and_then(|u| u.as_bool()) == Some(true) {
                        e.restored = true;
                    }
                    if v.get("compensated").and_then(|u| u.as_bool()) == Some(true) {
                        e.compensated = true;
                    }
                    if let Some(t) = v.get("took") {
                        if let Ok(mut states) =
                            serde_json::from_value::<Vec<BeforeState>>(t.clone())
                        {
                            for st in &mut states {
                                remap_state(st, &map);
                            }
                            e.took = states;
                        }
                        let mut left = v
                            .get("left")
                            .and_then(|l| serde_json::from_value::<Vec<LeftState>>(l.clone()).ok())
                            .unwrap_or_default();
                        for l in &mut left {
                            l.path = super::parcel::remap(&l.path, &map);
                        }
                        e.left_after = left;
                    }
                }
                continue;
            }
            rename_source(&mut v, SOURCE, "source");
            let mut e: Entry = serde_json::from_value(v)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            if !map.is_empty() {
                remap_entry(&mut e, &map);
            }
            index.entry(e.seq).or_insert(entries.len());
            entries.push(e);
        }
        // The last line is whole, and its end is missing.
        if torn_at.is_none() && !text.is_empty() && !text.ends_with('\n') {
            torn_at = Some(text.len() as u64);
        }
        // A journal with no line is a run that burned nothing (#129): read
        // as the current format with nothing in it, and a first append
        // writes its header then.
        let empty = text.lines().all(|l| l.trim().is_empty());
        let format = if empty { JOURNAL_FORMAT } else { format };
        if empty {
            chain.format = JOURNAL_FORMAT;
        }
        Ok(Self {
            run_dir: Some(run_dir.to_path_buf()),
            file: None,
            entries,
            begun,
            format,
            truncated,
            head: expect,
            chain,
            mac_key,
            pending: empty,
            undurable: false,
            says_rows,
            torn_at,
        })
    }

    /// The format the journal on disk declared (0: from before 1.2.0).
    pub fn format(&self) -> u32 {
        self.format
    }

    /// The hash of the last line on disk: the chain's head.
    pub fn head(&self) -> &str {
        &self.head
    }

    /// What the chain check found when the journal was loaded.
    pub fn chain(&self) -> &Chain {
        &self.chain
    }

    /// True when the journal on disk ended mid-line (a crash while appending)
    /// and only the entries before that line were loaded.
    pub fn truncated(&self) -> bool {
        self.truncated
    }

    pub fn run_dir(&self) -> Option<&Path> {
        self.run_dir.as_deref()
    }

    pub fn run_dir_of(&self) -> Option<PathBuf> {
        self.run_dir.clone()
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Burns still standing: not undone by a retry, and not a compensation
    /// record (which is the undo, not an effect).
    pub fn len(&self) -> usize {
        self.entries
            .iter()
            .filter(|e| !e.undone && e.compensation.is_none())
            .count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Every entry, undone ones included: a position for `rollback_since`.
    pub fn mark(&self) -> usize {
        self.entries.len()
    }

    /// Irreversible entries recorded since `mark`.
    pub fn irreversible_since(&self, mark: usize) -> usize {
        self.entries
            .iter()
            .skip(mark)
            .filter(|e| !e.reversible && !e.undone)
            .count()
    }

    /// Roll back the entries recorded since `mark`, newest first, and mark
    /// them undone in the journal so a later `unburn` skips them. The op
    /// numbers stay; the retry's own entries follow.
    pub fn rollback_since(&mut self, mark: usize) -> RollbackReport {
        let report = self.rollback_from(mark, None, false);
        let mut markers = Vec::new();
        for e in self.entries.iter_mut().skip(mark) {
            if !e.undone {
                e.undone = true;
                markers.push(serde_json::json!({"seq": e.seq, "undone": true}));
            }
        }
        self.append_markers(markers);
        report
    }

    /// Append one line to the journal on disk, chained to the one before it
    /// and made durable. A journal loaded for `unburn` has no file open: it
    /// is opened to append. An in-memory journal writes nothing.
    ///
    /// The process-level shared rekey lock is taken the first time this
    /// process asks for the key (`seal::key()`), so a `cig tin rekey`
    /// holding the exclusive lock cannot sign anything out from under a
    /// run that lives (SEC-004 H1). This method itself is lock-free.
    fn append_line(&mut self, v: serde_json::Value) -> io::Result<()> {
        self.append_line_inner(v, true)
    }

    fn append_line_inner(&mut self, mut v: serde_json::Value, sync: bool) -> io::Result<()> {
        self.make_durable()?;
        // A finished run's journal may have been compressed under an open
        // handle: lines go to the plain file, made again from the stream.
        if let Some(dir) = &self.run_dir {
            if self.file.is_some() && !dir.join("journal.jsonl").exists() {
                self.file = None;
            }
            if self.file.is_none() {
                super::pack::ensure_plain(dir)?;
            }
        }
        if let (Some(at), Some(dir)) = (self.torn_at.take(), &self.run_dir) {
            let journal = dir.join("journal.jsonl");
            let mut journal = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(journal)?;
            journal.set_len(at)?;
            if at > 0 {
                let mut last = [0];
                journal.seek(SeekFrom::Start(at - 1))?;
                journal.read_exact(&mut last)?;
                if last != *b"\n" {
                    journal.write_all(b"\n")?;
                }
            }
        }
        if self.file.is_none() {
            if let Some(dir) = &self.run_dir {
                let journal = dir.join("journal.jsonl");
                let new = !journal.exists();
                self.file = Some(
                    fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(journal)?,
                );
                if new {
                    sync_dir(dir)?;
                }
            }
        }
        if self.pending {
            self.write_header()?;
        }
        let Some(f) = &mut self.file else {
            return Ok(());
        };
        // A format 1 journal (one an older cig wrote) stays format 1: its
        // markers carry no `prev`, as none of its lines do.
        if self.format >= 2 {
            v["prev"] = serde_json::Value::String(self.head.clone());
        }
        let mut line =
            serde_json::to_string(&v).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let head = link(self.mac_key.as_ref(), line.as_bytes());
        line.push('\n');
        append_whole(f, line.as_bytes())?;
        if sync {
            full_sync_data(f)?;
        }
        self.head = head;
        self.chain.lines += 1;
        Ok(())
    }

    /// Append marker lines; a marker that cannot be written is not fatal to
    /// the rollback it describes, which already happened.
    ///
    /// Markers are not write-ahead: the rollback or compensation they
    /// describe already happened, and the restored files and their
    /// directories are synced before the batch is written. One `fsync` at
    /// the end of the batch: a crash before it loses a suffix of the
    /// markers, and the restores they stood for are redone by the next
    /// unburn. That is safe only because `mark_restored` writes newest
    /// first, the order the restores ran in. Batched because an unburn of
    /// N ops writes N markers and the per-line sync cost dominates.
    fn append_markers(&mut self, markers: Vec<serde_json::Value>) {
        let count = markers.len();
        for (i, m) in markers.into_iter().enumerate() {
            // Sync once, after the last line of the batch.
            let sync = i + 1 == count;
            let _ = self.append_line_inner(m, sync);
        }
    }

    /// The newest entry's effect never happened (its syscall refused before
    /// changing anything): mark it undone, in memory and on disk, so
    /// rollback skips it. Returns the entry's (reversible, compensated).
    pub fn mark_last_failed(&mut self) -> Option<(bool, bool)> {
        let e = self.entries.last_mut()?;
        if e.undone || e.compensation.is_some() {
            return None;
        }
        e.undone = true;
        let out = (e.reversible, e.compensated);
        let seq = e.seq;
        self.append_markers(vec![
            serde_json::json!({"seq": seq, "undone": true, "failed": true}),
        ]);
        Some(out)
    }

    /// The block that began at `mark` completed and its compensation is
    /// recorded: stamp its irreversible ops `compensated`, in memory and
    /// on disk. Returns how many were stamped.
    pub fn mark_compensated_since(&mut self, mark: usize) -> usize {
        let mut markers = Vec::new();
        for e in self.entries.iter_mut().skip(mark) {
            if !e.reversible && !e.undone && !e.compensated && e.compensation.is_none() {
                e.compensated = true;
                markers.push(serde_json::json!({"seq": e.seq, "compensated": true}));
            }
        }
        let count = markers.len();
        self.append_markers(markers);
        count
    }

    /// Snapshot everything `op` will change, sync it, then append and sync
    /// the entry. Only after both are durable does the effect happen.
    pub fn record(&mut self, seq: u64, op: Op) -> Result<(), io::Error> {
        self.record_with(seq, op, None, false)
    }

    /// `record`, with a compensation attached (for `Op::Compensate`) or the
    /// `compensated` label (an irreversible op inside a compensating burn).
    pub fn record_with(
        &mut self,
        seq: u64,
        op: Op,
        compensation: Option<Compensation>,
        compensated: bool,
    ) -> Result<(), io::Error> {
        // The first burn makes the run's record durable before it takes
        // anything: the before-state, the line, the effect all follow it.
        self.make_durable()?;
        let before = self.capture_before(seq, &op)?;
        self.record_with_before(seq, op, before, compensation, compensated)
    }

    /// `record_with` for an op whose before-state was captured earlier: a
    /// file the tin kept before a hop changed it.
    pub fn record_with_before(
        &mut self,
        seq: u64,
        op: Op,
        before: Vec<BeforeState>,
        compensation: Option<Compensation>,
        compensated: bool,
    ) -> Result<(), io::Error> {
        self.make_durable()?;
        // The snapshots kept since the last flush are flushed together: when
        // the group is due, and always before a process runs. The line below
        // is still synced on its own, as every line is.
        if matches!(op, Op::Proc { .. }) {
            super::tin::sync_deferred()?;
        } else {
            super::tin::sync_deferred_if_due()?;
        }
        let entry = Entry {
            seq,
            at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            reversible: op.reversible(),
            op,
            before,
            undone: false,
            restored: false,
            took: Vec::new(),
            left_after: Vec::new(),
            compensated,
            compensation,
        };
        if self.file.is_some() {
            let own = entry.compensation.as_ref();
            let has_rows = own.is_some_and(|c| !c.state_rows.is_empty());
            if has_rows && !self.says_rows {
                // Flushed with the entry, which follows it in the same file.
                self.append_line_inner(serde_json::json!({ "format": ROWS_FORMAT }), false)?;
                self.says_rows = true;
            }
            let mut v = serde_json::to_value(&entry)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            if has_rows {
                rename_source(&mut v, "source", SOURCE);
            }
            self.append_line(v)?;
        }
        self.entries.push(entry);
        Ok(())
    }

    /// Before-states are listed outermost-first (a created parent, then the
    /// path itself); rollback applies them innermost-first.
    fn capture_before(&self, seq: u64, op: &Op) -> Result<Vec<BeforeState>, io::Error> {
        Ok(match op {
            Op::Write { path, sensitive } | Op::Append { path, sensitive } => {
                self.destination_states(seq, path, 0, *sensitive)?
            }
            Op::Delete { path } => vec![self.snapshot(seq, path, 0, false)?],
            Op::Mkdir { path } => {
                // `mkdir -p` may create several levels; remember the highest
                // one that is about to appear so rollback removes all of them.
                let created_root = first_missing_ancestor(path);
                vec![self.snapshot(seq, &created_root, 0, false)?]
            }
            Op::Copy { to, .. } => self.destination_states(seq, to, 0, false)?,
            Op::Move { from, to } => {
                let mut states = vec![BeforeState {
                    path: from.clone(),
                    before: Before::Moved { to: to.clone() },
                }];
                // A move between two spellings of one name on a
                // case-insensitive filesystem has no destination of its
                // own: what is at `to` is the file itself, and a snapshot
                // of it restored after the move back would only put the
                // same bytes under the other spelling.
                if !(super::case_variants(from, to) && super::same_object(from, to)) {
                    states.extend(self.destination_states(seq, to, 1, false)?);
                }
                states
            }
            // A hop created this file: it did not exist before the hop.
            Op::HopCreated { path, .. } => vec![BeforeState {
                path: path.clone(),
                before: Before::Absent,
            }],
            Op::HopChanged { .. }
            | Op::Compensate { .. }
            | Op::Proc { .. }
            | Op::EnvSet { .. }
            | Op::EnvUnset { .. } => Vec::new(),
        })
    }

    /// Before-states for a path that is about to receive bytes: the highest
    /// directory that will be created, the path itself, and, when the path
    /// is a symlink, the place the bytes actually land.
    fn destination_states(
        &self,
        seq: u64,
        path: &Path,
        slot: usize,
        sensitive: bool,
    ) -> Result<Vec<BeforeState>, io::Error> {
        let mut states = Vec::new();
        let created_root = first_missing_ancestor(path);
        if created_root != *path {
            states.push(self.snapshot(seq, &created_root, slot, false)?);
        }
        states.push(self.snapshot(seq, path, slot + 1, sensitive)?);
        if is_symlink(path) {
            let landing = resolve_symlink_chain(path);
            if landing != *path {
                states.push(self.snapshot(seq, &landing, slot + 2, sensitive)?);
            }
        }
        Ok(states)
    }

    /// The before-image of one path, in the run's own directory. A secret
    /// (the op said so, or the name is a secret's and sealing is on) is kept
    /// sealed, under `<name>.cig-sealed`, with its mode in the journal.
    fn snapshot(
        &self,
        seq: u64,
        path: &Path,
        slot: usize,
        sensitive: bool,
    ) -> Result<BeforeState, io::Error> {
        let meta = match fs::symlink_metadata(path) {
            Ok(m) => m,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Ok(BeforeState {
                    path: path.to_path_buf(),
                    before: Before::Absent,
                })
            }
            Err(e) => return Err(e),
        };
        if meta.file_type().is_symlink() {
            // A link is recorded as a link, whatever it points at, and
            // whether or not the target exists.
            return Ok(BeforeState {
                path: path.to_path_buf(),
                before: Before::Symlink {
                    target: fs::read_link(path)?,
                },
            });
        }
        if !meta.is_dir() && !meta.is_file() {
            // A pipe would block the copy forever; a socket or device has
            // no content to keep. The op is refused before anything changes.
            return Err(io::Error::other(format!(
                "{} is not a regular file or directory (a pipe, socket or device); the kernel cannot snapshot it",
                path.display()
            )));
        }
        let Some(dir) = &self.run_dir else {
            // In-memory journal (eval/repl): remember only that it existed.
            return Ok(BeforeState {
                path: path.to_path_buf(),
                before: if meta.is_dir() {
                    Before::Dir {
                        snapshot: PathBuf::new(),
                    }
                } else {
                    Before::File {
                        snapshot: PathBuf::new(),
                        sha256: String::new(),
                        bytes: meta.len(),
                        mode: None,
                        mtime_ns: None,
                        git: None,
                    }
                },
            });
        };
        let base = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "root".to_string());
        let snap = dir
            .join("snapshots")
            .join(format!("{seq:05}-{slot}-{base}"));
        if meta.is_dir() {
            copy_tree_durable(path, &snap)?;
            sync_dir(&dir.join("snapshots"))?;
            Ok(BeforeState {
                path: path.to_path_buf(),
                before: Before::Dir { snapshot: snap },
            })
        } else if super::seal::policy() != super::seal::Policy::Never
            && (sensitive || super::seal::should_seal_here(path))
        {
            let sealed = snap.with_file_name(format!(
                "{}{}",
                snap.file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default(),
                super::seal::SUFFIX
            ));
            let (sha256, _) = super::seal::seal_file(path, &sealed, &super::seal::aad_of(&sealed))?;
            sync_dir(&dir.join("snapshots"))?;
            Ok(BeforeState {
                path: path.to_path_buf(),
                before: Before::File {
                    snapshot: sealed,
                    sha256,
                    bytes: meta.len(),
                    mode: super::tin::mode_of(&meta),
                    mtime_ns: mtime_ns(&meta),
                    git: None,
                },
            })
        } else {
            // The bytes go into the tin, like a hop's: packed when small,
            // chunked when large, deduplicated by content, flushed with the
            // group (#147).
            let st = super::tin::stash_native(path, dir)?;
            Ok(BeforeState {
                path: path.to_path_buf(),
                before: Before::File {
                    snapshot: st.object,
                    sha256: st.sha256,
                    bytes: st.bytes,
                    mode: st.mode,
                    mtime_ns: st.mtime_ns,
                    git: None,
                },
            })
        }
    }

    /// Everything a rollback would need, checked before anything is touched.
    /// Returns one line per problem; empty means safe to proceed.
    pub fn verify(&self) -> Vec<String> {
        let mut problems = Vec::new();
        // The newest entry that puts each path back: "does a later entry
        // restore this path" is then one lookup, not a walk over every
        // later entry (the walk was quadratic in the run's length).
        let mut newest: std::collections::HashMap<&Path, usize> = std::collections::HashMap::new();
        for (idx, e) in self.entries.iter().enumerate() {
            if e.reversible && !e.undone {
                for b in &e.before {
                    newest.insert(b.path.as_path(), idx);
                }
            }
        }
        let left_by_run = std::cell::OnceCell::new();
        let only = std::cell::OnceCell::new();
        for (idx, entry) in self.entries.iter().enumerate() {
            if !entry.reversible || entry.undone {
                continue;
            }
            // Rollback runs newest-first, so a later entry's before-state
            // for a path puts it back before this entry needs it.
            // It may be a folder's above it: one that was moved on with the
            // file in it, or removed, comes back with the file.
            let later_restores = |path: &Path| {
                path.ancestors()
                    .any(|p| newest.get(p).is_some_and(|n| *n > idx))
            };
            for state in &entry.before {
                match &state.before {
                    Before::File {
                        snapshot,
                        sha256,
                        bytes,
                        git: Some(g),
                        ..
                    } => {
                        // The bytes live in git; a copy in the tin (a parcel
                        // brought one) stands in when git has lost them.
                        let fallback = super::tin::object_for(sha256);
                        if fallback.is_none() || snapshot.as_os_str().is_empty() {
                            for p in super::git::check_blob(&g.repo, &g.blob, *bytes) {
                                if fallback.is_some() {
                                    break;
                                }
                                problems.push(format!(
                                    "op {}: {} for {}",
                                    entry.seq,
                                    p,
                                    state.path.display()
                                ));
                            }
                        }
                    }
                    Before::File {
                        snapshot, sha256, ..
                    } => {
                        if snapshot.as_os_str().is_empty() {
                            problems.push(format!(
                                "op {}: no snapshot was taken for {} (in-memory journal)",
                                entry.seq,
                                state.path.display()
                            ));
                        } else if let Some(found) = super::tin::check_by_name(snapshot, sha256) {
                            for p in found {
                                problems.push(format!(
                                    "op {}: {} for {} (expected in {})",
                                    entry.seq,
                                    p,
                                    state.path.display(),
                                    snapshot.display()
                                ));
                            }
                        } else if !snapshot.is_file() && !super::vault::heal(snapshot) {
                            problems.push(format!(
                                "op {}: snapshot missing for {} (expected {})",
                                entry.seq,
                                state.path.display(),
                                snapshot.display()
                            ));
                        } else if super::seal::is_sealed_path(snapshot) {
                            let mut found = super::tin::check_sealed(snapshot, sha256);
                            // A tin object that no longer opens: the vault's
                            // copy goes back in its place, and is checked again.
                            if !found.is_empty() && super::vault::heal(snapshot) {
                                found = super::tin::check_sealed(snapshot, sha256);
                            }
                            for p in found {
                                problems.push(format!(
                                    "op {}: {} for {}",
                                    entry.seq,
                                    p,
                                    state.path.display()
                                ));
                            }
                        } else if super::tin::is_recipe(snapshot) {
                            let mut found = super::tin::check_recipe(snapshot, sha256);
                            if !found.is_empty() && super::vault::heal(snapshot) {
                                found = super::tin::check_recipe(snapshot, sha256);
                            }
                            for p in found {
                                problems.push(format!(
                                    "op {}: {} for {}",
                                    entry.seq,
                                    p,
                                    state.path.display()
                                ));
                            }
                        } else if !sha256.is_empty() {
                            let mut now = sha256_file(snapshot);
                            if now.as_ref().map_or(true, |a| a != sha256)
                                && super::vault::heal(snapshot)
                            {
                                now = sha256_file(snapshot);
                            }
                            match now {
                                Ok(actual) if &actual == sha256 => {}
                                Ok(actual) => problems.push(format!(
                                    "op {}: snapshot for {} is corrupt (sha256 {} recorded, {} on disk)",
                                    entry.seq,
                                    state.path.display(),
                                    &sha256[..12],
                                    &actual[..12]
                                )),
                                Err(e) => problems.push(format!(
                                    "op {}: cannot read snapshot for {}: {e}",
                                    entry.seq,
                                    state.path.display()
                                )),
                            }
                        }
                    }
                    Before::Dir { snapshot } => {
                        if snapshot.as_os_str().is_empty() || !snapshot.is_dir() {
                            problems.push(format!(
                                "op {}: directory snapshot missing for {}",
                                entry.seq,
                                state.path.display()
                            ));
                        }
                    }
                    Before::Moved { to } => {
                        if fs::symlink_metadata(to).is_err() && !later_restores(to) && {
                            let after = left_by_run.get_or_init(|| self.after_state()).as_ref();
                            let only = only.get_or_init(|| carry_the_only_copy(&self.entries, 0));
                            let needed = only.contains(&idx);
                            let way = self.which_way(entry.seq, &state.path, to, needed, after);
                            way == MoveBack::Lost
                        } {
                            problems.push(format!(
                                "op {}: {} is no longer at {} to move back",
                                entry.seq,
                                state.path.display(),
                                to.display()
                            ));
                        }
                    }
                    Before::Absent | Before::Symlink { .. } | Before::Directory { .. } => {}
                }
            }
        }
        problems
    }

    /// Restore every before-state, newest entry first. Call `verify` first;
    /// this does what it can and reports what it could not.
    pub fn rollback(&mut self) -> RollbackReport {
        self.rollback_from(0, None, false)
    }

    /// Roll back with compensations run in place, newest first, by `runner`.
    pub fn rollback_with(&mut self, runner: CompensationRunner<'_>) -> RollbackReport {
        self.rollback_from(0, Some(runner), false)
    }

    /// Roll back everything again, the entries an earlier pass put back
    /// included: `cig unburn --force`.
    pub fn rollback_again_with(&mut self, runner: CompensationRunner<'_>) -> RollbackReport {
        self.rollback_from(0, Some(runner), true)
    }

    /// The run this journal belongs to, for the hints a rollback prints.
    fn run_id(&self) -> String {
        self.run_dir
            .as_ref()
            .and_then(|d| d.file_name())
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "<run>".to_string())
    }

    /// Put back what a rollback of this run moved into the tin: the files
    /// it displaced go back where they were, and what is there now goes to
    /// the tin in their place, so the step is as reversible as the rollback
    /// was. `cig unburn <id> --give-back`.
    pub fn give_back(&mut self) -> RollbackReport {
        let mut report = RollbackReport::default();
        let mut took: Vec<(u64, Vec<BeforeState>, Vec<LeftState>)> = Vec::new();
        for entry in self.entries.iter().rev() {
            if entry.took.is_empty() {
                continue;
            }
            let mut now_taken = Vec::new();
            let mut left = Vec::new();
            for state in &entry.took {
                match restore(state, true) {
                    Ok((_, taken)) => {
                        now_taken.extend(taken);
                        if let Some(l) = PathState::from_before(&state.before) {
                            left.push(LeftState {
                                path: state.path.clone(),
                                state: l,
                            });
                        }
                        let text = format!(
                            "{} (the rollback of {} had moved it to the tin)",
                            state.path.display(),
                            entry.op.describe()
                        );
                        report.restored.push(text.clone());
                        report.actions.push(("gave back".to_string(), text));
                    }
                    Err(e) => {
                        let text = format!("{}: {e}", state.path.display());
                        report.failed.push(text.clone());
                        report.actions.push(("failed".to_string(), text));
                    }
                }
            }
            took.push((entry.seq, now_taken, left));
        }
        self.mark_took(took);
        report
    }

    /// What `--give-back` would do, without doing it: each file the
    /// rollback moved into the tin, what the tin holds for it, what is at
    /// the path now, and whether that is still what the rollback left.
    pub fn give_back_plan(&self) -> Vec<GiveBack> {
        let mut out = Vec::new();
        for entry in self.entries.iter().rev() {
            for state in &entry.took {
                let (sha256, bytes) = match &state.before {
                    Before::File { sha256, bytes, .. } => (sha256.clone(), *bytes),
                    _ => (String::new(), 0),
                };
                let left = rollback_left(entry, &state.path);
                let now = PathState::observe(&state.path);
                let changed = left.as_ref().is_some_and(|l| !now.same_as(l));
                out.push(GiveBack {
                    seq: entry.seq,
                    path: state.path.clone(),
                    sha256,
                    bytes,
                    now,
                    left,
                    changed,
                });
            }
        }
        out
    }

    fn rollback_from(
        &mut self,
        from: usize,
        mut runner: Option<CompensationRunner<'_>>,
        again: bool,
    ) -> RollbackReport {
        let mut report = RollbackReport::default();
        let run_id = self.run_id();
        // Entries put back whole, stamped in the journal when the pass is
        // over so that a later pass, retrying what failed, skips them.
        let mut done: Vec<u64> = Vec::new();
        // What the pass moved into the tin, by entry.
        let mut took: Vec<(u64, Vec<BeforeState>, Vec<LeftState>)> = Vec::new();
        // The compensation just run failed: the irreversible ops it covers,
        // which follow it in this newest-first order, are not undone, and
        // the report must not call them compensated.
        let mut undo_failed = false;
        // What the run last left at each path a hop touched: the `left` of
        // the newest entry for the path. A file the run's own later hop
        // changed again is the run's, not someone else's.
        let mut latest_left: std::collections::BTreeMap<PathBuf, Option<(u64, u64)>> =
            std::collections::BTreeMap::new();
        // The bytes expected at a path, where an entry's restore (this pass
        // or an earlier one) decides them rather than the run's after-state.
        let mut latest_sha: std::collections::BTreeMap<PathBuf, String> =
            std::collections::BTreeMap::new();
        // Paths a newer native op's before-state covers: a directory it
        // deleted or replaced accounts for every file under it, so a hop's
        // file inside is the run's own work too, however it reads now.
        let mut covered: Vec<PathBuf> = Vec::new();
        for e in self.entries.iter().skip(from).rev() {
            if e.undone {
                continue;
            }
            if let Some(p) = e.op.path() {
                // A hop's path is absolute; a native op's is as the script
                // wrote it. Both are read the same way before they are compared.
                let abs = super::normalize_root(&p.to_string_lossy());
                let under_newer = covered.iter().any(|d| {
                    let d = super::normalize_root(&d.to_string_lossy());
                    abs.starts_with(&d) && d != abs
                });
                latest_left.entry(p.clone()).or_insert_with(|| {
                    if under_newer {
                        None
                    } else if e.restored && !again {
                        // An earlier pass put this entry back: the path holds
                        // its before-state now, not what it left (#125).
                        e.before.first().and_then(|b| b.before.stamp())
                    } else {
                        e.op.left()
                    }
                });
                if e.restored && !again {
                    if let Some(Before::File { sha256, .. }) = e.before.first().map(|b| &b.before) {
                        latest_sha
                            .entry(p.clone())
                            .or_insert_with(|| sha256.clone());
                    }
                }
            }
            for b in &e.before {
                latest_left.entry(b.path.clone()).or_insert(None);
                if e.op.path().is_none() {
                    covered.push(b.path.clone());
                }
            }
        }
        // What the run recorded leaving at each path, by hash: a file whose
        // time or size differs from the hop's stamp but whose bytes are
        // still the run's (copied to another machine, touched) is the
        // run's own work, not someone else's.
        // What each move has to bring back is written down before anything
        // is put back. A disk with no room for the line does not stop the
        // rollback: it may be why there is one.
        let _ = self.begin(from);
        let left_by_run = self.after_state();
        let after = if again { None } else { left_by_run.clone() };
        let (combined_skip, _) = combined_for(&self.run_dir);
        // The journal is written to on the way: its entries stand beside it.
        let entries = std::mem::take(&mut self.entries);
        let only = carry_the_only_copy(&entries, from);
        let mut pass = Homeward::default();
        let homes = Homes::of(&entries, &self.begun.home, again);
        for (idx, entry) in entries.iter().enumerate().skip(from).rev() {
            if entry.undone || (entry.restored && !again) {
                continue;
            }
            let goes_home = only.contains(&idx) && !self.begun.home.contains(&entry.seq);
            if !goes_home || !pass.under_way.contains(&entry.seq) {
                self.arrived(&mut pass);
                if goes_home && self.begun.going_home.contains(&entry.seq) {
                    // A rollback that was cut short had written it down.
                    pass.under_way.push(entry.seq);
                } else if goes_home && is_at_its_new_place(entry) {
                    let batch = that_go_home_with(&entries, from, idx, &only);
                    self.send_home(&entries, &batch, &done, &mut pass);
                }
            }
            if let Some(c) = &entry.compensation {
                undo_failed = false;
                match runner.as_mut() {
                    Some(run) => match run(c) {
                        Ok(()) => {
                            let text = match &c.label {
                                Some(l) => format!("ran the compensation for {l}"),
                                None => {
                                    format!("ran the compensation for the burn at line {}", c.line)
                                }
                            };
                            report.actions.push(("compensated".to_string(), text));
                            done.push(entry.seq);
                        }
                        Err(e) => {
                            undo_failed = true;
                            // Named for the burn, once: a tool written in
                            // CigScript labels its burns with the user's words,
                            // and its own line number is noise to that user.
                            let text = match &c.label {
                                Some(l) => format!("{l} is NOT undone: its compensation failed: {e}"),
                                None => format!(
                                    "the burn at line {} was not undone: its compensation failed: {e}",
                                    c.line
                                ),
                            };
                            report.failed.push(text.clone());
                            report.actions.push(("failed".to_string(), text));
                        }
                    },
                    None => report.compensations.push(c.clone()),
                }
                continue;
            }
            if !entry.reversible {
                if entry.compensated && undo_failed {
                    let text = format!(
                        "{} (its compensation failed, so it stands; once the compensation is fixed, cig unburn {run_id} runs it again)",
                        entry.op.describe()
                    );
                    report.irreversible.push(text.clone());
                    report.actions.push(("not undone".to_string(), text));
                } else if entry.compensated {
                    report.compensated.push(entry.op.describe());
                    report
                        .actions
                        .push(("compensated".to_string(), entry.op.describe()));
                } else {
                    report.irreversible.push(entry.op.describe());
                    report
                        .actions
                        .push(("cannot undo".to_string(), entry.op.describe()));
                }
                continue;
            }
            // Before-states are captured outermost-first (created parent, then
            // the path itself) and restored innermost-first, except that a
            // move is always moved back before anything else.
            let mut order: Vec<&BeforeState> = entry.before.iter().collect();
            order.reverse();
            if let Some(pos) = order
                .iter()
                .position(|s| matches!(s.before, Before::Moved { .. }))
            {
                let moved = order.remove(pos);
                order.insert(0, moved);
            }
            let failed_before = report.failed.len();
            // A hop's write set was observed, not performed: the kernel
            // cannot tell the hop's bytes from a save made while it ran, so
            // nothing a hop entry's rollback displaces is destroyed. It goes
            // to the tin, and the record says how to get it back.
            let hop = matches!(entry.op, Op::HopCreated { .. } | Op::HopChanged { .. });
            // A file the hop left that changed again after the hop ended is
            // someone else's work now: it stays, unless `--force` asks for
            // the old bytes on purpose.
            if hop && !again {
                if let (Some(left), Some(state)) = (
                    entry
                        .before
                        .first()
                        .and_then(|st| latest_left.get(&st.path).copied().flatten()),
                    entry.before.first(),
                ) {
                    if let Some(now) = file_stamp(&state.path) {
                        let same_bytes = || {
                            let now = sha256_file(&state.path).ok();
                            if let Some(want) = latest_sha.get(&state.path) {
                                return now.as_deref() == Some(want.as_str());
                            }
                            after
                                .as_ref()
                                .and_then(|a| a.paths.get(&state.path))
                                .is_some_and(|was| match was {
                                    PathState::File { sha256, .. } => {
                                        now.as_deref() == Some(sha256.as_str())
                                    }
                                    _ => false,
                                })
                        };
                        if now != left && !same_bytes() && !is_back(state) {
                            let text = format!(
                                "{}: {} changed after the hop ran, so it was left alone (cig unburn {run_id} --force restores over it)",
                                entry.op.describe(),
                                state.path.display()
                            );
                            report.failed.push(text.clone());
                            report.actions.push(("left".to_string(), text));
                            continue;
                        }
                    }
                }
            }
            let mut kept: Option<PathBuf> = None;
            let mut taken_here: Vec<BeforeState> = Vec::new();
            for state in order {
                if kept.as_deref() == Some(state.path.as_path()) {
                    // The move back failed: the file at the destination is
                    // the only copy, so the "remove the destination" step
                    // that would follow is skipped.
                    let text = format!(
                        "{}: kept {} (the move back failed; it is the only copy)",
                        entry.op.describe(),
                        state.path.display()
                    );
                    report.failed.push(text.clone());
                    report.actions.push(("kept".to_string(), text));
                    continue;
                }
                // Combined restore (#149): an older run of the stretch puts
                // this file back to an earlier state, so a plain write here
                // would only be written over.
                let skipped = !hop
                    && combined_skip.contains(&state.path)
                    && matches!(state.before, Before::File { .. } | Before::Absent);
                let back = match &state.before {
                    Before::Moved { to } => {
                        let needed = only.contains(&idx);
                        let after = left_by_run.as_ref();
                        pass.folders
                            .extend(folders_of(entry).map(Path::to_path_buf));
                        self.which_way(entry.seq, &state.path, to, needed, after) == MoveBack::Done
                    }
                    // Done again over a file that is home since: it stays.
                    _ if homes.has(idx, &state.path) => true,
                    _ => hop && is_back(state),
                };
                let restored_now = if skipped {
                    Ok((Some("left for the older run's restore of it"), Vec::new()))
                } else if back {
                    Ok((Some("it was back already"), Vec::new()))
                } else {
                    match restore(state, hop) {
                        // Behind an unburn that was cut short.
                        Err(_) if self.begun.before && clear_the_way(&entries[..idx], state) => {
                            restore(state, hop)
                        }
                        restored => restored,
                    }
                };
                match restored_now {
                    Ok((note, taken)) => {
                        let to_tin = match taken.len() {
                            0 => String::new(),
                            1 => format!(
                                "; its bytes went to the tin, cig unburn {run_id} --give-back puts them back"
                            ),
                            n => format!(
                                "; {n} files went to the tin, cig unburn {run_id} --give-back puts them back"
                            ),
                        };
                        for t in &taken {
                            report.took.push(t.path.display().to_string());
                        }
                        taken_here.extend(taken);
                        let text = format!(
                            "{} ({} {}{}{to_tin})",
                            entry.op.describe(),
                            match state.before {
                                Before::Absent => "removed",
                                Before::File { .. } => "file restored:",
                                Before::Dir { .. } => "directory restored:",
                                Before::Directory { .. } => "directory made again:",
                                Before::Symlink { .. } => "link restored:",
                                Before::Moved { .. } => "moved back:",
                            },
                            state.path.display(),
                            note.map(|n| format!(", {n}")).unwrap_or_default()
                        );
                        report.actions.push(("restored".to_string(), text));
                        report.restored.push(format!(
                            "{} ({})",
                            entry.op.describe(),
                            match state.before {
                                Before::Absent => "removed",
                                Before::File { .. } => "file restored",
                                Before::Dir { .. } => "directory restored",
                                Before::Directory { .. } => "directory made again",
                                Before::Symlink { .. } => "link restored",
                                Before::Moved { .. } => "moved back",
                            }
                        ))
                    }
                    Err(e) => {
                        if let Before::Moved { to } = &state.before {
                            kept = Some(to.clone());
                            // It stays where it is, and is not said to be home.
                            pass.under_way.retain(|seq| *seq != entry.seq);
                        }
                        let text =
                            format!("{}: {} ({e})", entry.op.describe(), state.path.display());
                        report.failed.push(text.clone());
                        report.actions.push(("failed".to_string(), text));
                    }
                }
            }
            if !taken_here.is_empty() {
                took.push((entry.seq, taken_here, Vec::new()));
            }
            if report.failed.len() == failed_before {
                done.push(entry.seq);
                // An older entry for the same path is checked against what
                // this one just put back, not against what the run left: two
                // hops that wrote one file roll back to the start (#125).
                for state in &entry.before {
                    latest_left.insert(state.path.clone(), file_stamp(&state.path));
                    match &state.before {
                        Before::File { sha256, .. } => {
                            latest_sha.insert(state.path.clone(), sha256.clone());
                        }
                        _ => {
                            latest_sha.remove(&state.path);
                        }
                    }
                }
            }
        }
        self.arrived(&mut pass);
        let marked = std::mem::take(&mut pass.marked);
        drop(pass);
        self.entries = entries;
        for e in &mut self.entries {
            e.restored |= marked.contains(&e.seq);
        }
        // The restored files are synced as they are written; their
        // directories (the renames) are synced once here, before any marker
        // says the restore happened.
        let mut dirs: std::collections::BTreeMap<PathBuf, bool> = std::collections::BTreeMap::new();
        for e in self.entries.iter().filter(|e| done.contains(&e.seq)) {
            for dir in folders_of(e) {
                dirs.entry(dir.to_path_buf())
                    .or_insert_with_key(|d| sync_dir(d).is_ok());
            }
        }
        // An entry whose folder the disk would not confirm gets no marker,
        // and a later pass puts it back again.
        if dirs.values().any(|sure| !sure) {
            let unsure: Vec<u64> = self
                .entries
                .iter()
                .filter(|e| folders_of(e).any(|d| dirs.get(d) == Some(&false)))
                .map(|e| e.seq)
                .collect();
            done.retain(|seq| !unsure.contains(seq));
        }
        self.mark_restored(&done);
        self.mark_took(took);
        report
    }

    /// Was a rollback of the whole journal begun before this one?
    pub(crate) fn rollback_was_begun(&self) -> bool {
        self.begun.before
    }

    /// Write down what this rollback has to bring back by its moves
    /// ([`Begun`]), before it puts anything back. `cig unburn` writes a line
    /// without a move too, so that one that is cut short shows. What an
    /// earlier rollback wrote stays as it is: the numbers are of the files
    /// themselves, wherever they lie by now.
    fn begin(&mut self, from: usize) -> io::Result<()> {
        // A loaded journal has no file open before its first mark.
        let unburn = self.file.is_none();
        let mut now_at: std::collections::HashMap<&Path, PathBuf> =
            std::collections::HashMap::new();
        // Where a path of an older entry lies until the moves are undone.
        let lies = |now_at: &std::collections::HashMap<&Path, PathBuf>, p: &Path| {
            if now_at.is_empty() {
                return None;
            }
            p.ancestors().find_map(|a| {
                let to = now_at.get(a)?;
                Some(joined(to, p.strip_prefix(a).ok()?))
            })
        };
        let mut begun = Begun::default();
        for e in self.entries.iter().skip(from).rev() {
            if !e.reversible || e.undone || e.restored {
                continue;
            }
            for b in e.before.iter().rev() {
                if let Before::Moved { to } = &b.before {
                    let at = lies(&now_at, to).unwrap_or_else(|| to.clone());
                    if !self.begun.moved.contains_key(&e.seq) {
                        if let Ok(m) = fs::symlink_metadata(&at) {
                            begun.moved.insert(e.seq, super::runs_good::file_id(&m));
                        }
                    }
                    now_at.insert(&b.path, at);
                } else if let Some(at) = lies(&now_at, &b.path) {
                    begun.left.push(LeftState {
                        path: b.path.clone(),
                        state: PathState::observe(&at),
                    });
                }
            }
        }
        if begun.moved.is_empty() && (self.begun.before || !unburn) {
            return Ok(());
        }
        let mut line = serde_json::to_value(&begun)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        line["rollback"] = "begun".into();
        self.begun.moved.extend(begun.moved);
        self.begun.left.extend(begun.left);
        self.append_line(line)
    }

    /// Which way the move back of entry `seq` is to go: `path` is the old
    /// place, `to` the new one, and `needed` says that there is no copy of
    /// what it carries ([`carry_the_only_copy`]).
    fn which_way(
        &self,
        seq: u64,
        path: &Path,
        to: &Path,
        needed: bool,
        after: Option<&AfterState>,
    ) -> MoveBack {
        if self.begun.home.contains(&seq) {
            return MoveBack::Done;
        }
        if fs::symlink_metadata(to).is_ok() {
            return MoveBack::Do;
        }
        // It was about to go home when a rollback was cut short, and it is
        // not here. Or it doesn't matter where it is: all of it is the
        // run's, and goes with what older entries put in its place.
        if self.begun.going_home.contains(&seq) || (self.begun.before && !needed) {
            return MoveBack::Done;
        }
        // Put back by hand, or by a rollback of a cig that wrote no such
        // line.
        let here = fs::symlink_metadata(path).is_ok();
        if here && moved_back(path, after.and_then(|a| a.paths.get(to))) {
            MoveBack::Done
        } else {
            MoveBack::Lost
        }
    }

    /// Write down that the moves back of the entries `batch` are about to be
    /// made, with everything newer (`done`) in place and on the disk. With
    /// each stands what older entries will find where it comes to: work of
    /// the run's that nothing else says the state of. Best effort: a disk
    /// with no room for a line does not stop a rollback.
    fn send_home<'a>(
        &mut self,
        entries: &'a [Entry],
        batch: &[u64],
        done: &[u64],
        pass: &mut Homeward<'a>,
    ) {
        pass.know(entries);
        let entry = |seq: &u64| entries.get(*pass.place.get(seq)?);
        let new: Vec<&Entry> = done[pass.seen..]
            .iter()
            .filter_map(entry)
            .filter(|e| !e.restored)
            .collect();
        pass.seen = done.len();
        let folders: std::collections::BTreeSet<&Path> =
            new.iter().flat_map(|e| folders_of(e)).collect();
        if folders.into_iter().any(|dir| sync_dir(dir).is_err()) {
            return;
        }
        let mut marks: Vec<serde_json::Value> = new
            .iter()
            .map(|e| serde_json::json!({"seq": e.seq, "restored": true}))
            .collect();
        for seq in batch {
            let mut found = Vec::new();
            for b in entry(seq).iter().flat_map(|e| &e.before) {
                let Before::Moved { to } = &b.before else {
                    continue;
                };
                // A path and all below it stand one behind the other.
                let below = pass.oldest.range(b.path.as_path()..);
                for (path, oldest) in below.take_while(|(p, _)| p.starts_with(&b.path)) {
                    if pass.place.get(seq).is_some_and(|idx| oldest < idx) {
                        let rest = path.strip_prefix(&b.path).unwrap_or(Path::new(""));
                        found.push(LeftState {
                            path: path.to_path_buf(),
                            state: PathState::observe(&joined(to, rest)),
                        });
                    }
                }
            }
            let mut mark = serde_json::json!({"seq": seq, "going_home": true});
            if !found.is_empty() {
                mark["found"] = serde_json::to_value(&found).unwrap_or_default();
                self.begun.left.extend(found);
            }
            marks.push(mark);
        }
        pass.marked.extend(new.iter().map(|e| e.seq));
        pass.under_way.extend(batch);
        self.begun.going_home.extend(batch);
        self.append_markers(marks);
    }

    /// Write down that the moves back under way are made, before anything
    /// older is touched.
    fn arrived(&mut self, pass: &mut Homeward<'_>) {
        if pass.under_way.is_empty() {
            return;
        }
        let sure = pass.folders.iter().all(|dir| sync_dir(dir).is_ok());
        pass.folders.clear();
        let home = std::mem::take(&mut pass.under_way);
        if sure {
            let mark = |seq: &u64| serde_json::json!({"seq": seq, "home": true});
            self.append_markers(home.iter().map(mark).collect());
            self.begun.home.extend(home);
        }
    }

    /// Take away what a restore that was cut short (a power cut, a kill)
    /// left beside the files of this journal: the copy it was staging, under
    /// a name only cig gives (`staging_path`), of a process that is gone.
    /// `cig unburn` calls it once it has put the files back.
    pub(crate) fn sweep_staging(&self) {
        let mut names: std::collections::BTreeMap<&Path, Vec<&std::ffi::OsStr>> =
            std::collections::BTreeMap::new();
        for b in self.entries.iter().flat_map(|e| &e.before) {
            if let (Some(dir), Some(name)) = (b.path.parent(), b.path.file_name()) {
                names.entry(dir).or_default().push(name);
            }
        }
        for (dir, names) in names {
            let Ok(there) = fs::read_dir(here_if_empty(dir)) else {
                continue;
            };
            for entry in there.flatten() {
                let staged = entry.file_name();
                let own = staged.to_str().and_then(staged_for);
                if own.is_some_and(|(name, _)| names.iter().any(|n| *n == name))
                    && is_left_over(&staged)
                {
                    let _ = remove_any(&entry.path());
                }
            }
        }
    }

    /// Stamp the entries a rollback put back whole, in memory and on disk.
    fn mark_restored(&mut self, seqs: &[u64]) {
        if seqs.is_empty() {
            return;
        }
        let mut markers = Vec::new();
        let seqs: std::collections::HashSet<u64> = seqs.iter().copied().collect();
        // Newest first, the order the restores ran in: a crash part way
        // through the batch keeps a prefix, so an older entry is never
        // marked while a newer one on the same path is not (a re-run would
        // put the newer entry's before-state back over the older one's and
        // skip the older one).
        for e in self.entries.iter_mut().rev() {
            if seqs.contains(&e.seq) && !e.restored {
                e.restored = true;
                markers.push(serde_json::json!({"seq": e.seq, "restored": true}));
            }
        }
        self.append_markers(markers);
    }

    /// Record what a pass moved into the tin, per entry, and what it left
    /// at the paths it gave back, in memory and on disk. The newest marker
    /// for an entry is its current list.
    fn mark_took(&mut self, took: Vec<(u64, Vec<BeforeState>, Vec<LeftState>)>) {
        if took.is_empty() {
            return;
        }
        let mut markers = Vec::new();
        for (seq, states, left) in took {
            let mut m = serde_json::json!({"seq": seq, "took": states});
            if !left.is_empty() {
                m["left"] = serde_json::to_value(&left).unwrap_or_default();
            }
            markers.push(m);
            if let Some(e) = self.entries.iter_mut().find(|e| e.seq == seq) {
                e.took = states;
                e.left_after = left;
            }
        }
        self.append_markers(markers);
    }

    /// Does any entry hold files a rollback displaced into the tin?
    pub fn has_taken(&self) -> bool {
        self.entries.iter().any(|e| !e.took.is_empty())
    }
}

/// What a pass left at one path it put back, as `cig unburn --give-back`
/// records it beside what it took.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LeftState {
    pub path: PathBuf,
    #[serde(flatten)]
    pub state: PathState,
}

/// One file `cig unburn <id> --give-back` would put back.
#[derive(Clone, Debug, Serialize)]
pub struct GiveBack {
    pub seq: u64,
    pub path: PathBuf,
    /// The bytes the tin holds for it.
    pub sha256: String,
    pub bytes: u64,
    /// What is at the path now.
    pub now: PathState,
    /// What the rollback left at the path, when the journal can tell.
    pub left: Option<PathState>,
    /// The path is no longer as the rollback left it: giving back would
    /// write over work done since.
    pub changed: bool,
}

/// What a rollback of `entry` left at `path`, as far as its before-states
/// say: the file's old bytes, nothing (the path had not existed, or lay
/// under a directory that had not), a link, a directory. None when the
/// journal cannot tell.
fn rollback_left(entry: &Entry, path: &Path) -> Option<PathState> {
    // A give-back since the rollback put the tin's bytes at the path, and
    // wrote down that it did.
    if let Some(l) = entry.left_after.iter().find(|l| l.path == *path) {
        return Some(l.state.clone());
    }
    if let Some(b) = entry.before.iter().find(|b| b.path == *path) {
        return PathState::from_before(&b.before);
    }
    if entry
        .before
        .iter()
        .any(|b| matches!(b.before, Before::Absent) && path.starts_with(&b.path) && b.path != *path)
    {
        return Some(PathState::Absent);
    }
    None
}

/// A regular file's (mtime, len) as hop watching records it, or None for
/// anything else at the path.
fn file_stamp(path: &Path) -> Option<(u64, u64)> {
    let m = fs::symlink_metadata(path).ok()?;
    if !m.is_file() {
        return None;
    }
    Some((mtime_ns(&m).unwrap_or(0), m.len()))
}

/// Clear `path` for a restore without destroying anything: a regular file
/// goes to the tin (recorded in `taken`), a directory is emptied the same
/// way and removed, a link is removed (its target is all it is).
fn displace(path: &Path, taken: &mut Vec<BeforeState>, seal: bool) -> io::Result<()> {
    let take_file = |p: &Path, taken: &mut Vec<BeforeState>| -> io::Result<()> {
        let st = super::tin::take_with(p, seal)?;
        taken.push(BeforeState {
            path: p.to_path_buf(),
            before: Before::File {
                snapshot: st.object,
                sha256: st.sha256,
                bytes: st.bytes,
                mode: st.mode,
                mtime_ns: st.mtime_ns,
                git: None,
            },
        });
        Ok(())
    };
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(m) if m.file_type().is_symlink() => fs::remove_file(path),
        Ok(m) if m.is_dir() => {
            displace_tree(path, taken)?;
            fs::remove_dir(path)
        }
        Ok(m) if m.is_file() => take_file(path, taken),
        Ok(_) => fs::remove_file(path),
    }
}

/// Empty a directory the way `displace` empties a path: files go to the
/// tin, links and empty directories go, and a tree hop watching never looks
/// into (`.git`, `node_modules`, `target`: rebuilt, not restored) goes whole.
fn displace_tree(dir: &Path, taken: &mut Vec<BeforeState>) -> io::Result<()> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            // A directory the hop made unreadable is still the hop's to
            // lose: its mode is opened so what is inside can be taken.
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
            }
            fs::read_dir(dir)?
        }
        Err(e) => return Err(e),
    };
    for entry in entries {
        let entry = entry?;
        let p = entry.path();
        let ft = entry.file_type()?;
        if ft.is_symlink() {
            fs::remove_file(&p)?;
        } else if ft.is_dir() {
            let name = entry.file_name().to_string_lossy().to_string();
            if super::tin::SKIPPED_ALWAYS.contains(&name.as_str()) {
                super::overlay::remove_tree_force(&p)?;
            } else {
                displace_tree(&p, taken)?;
                fs::remove_dir(&p)?;
            }
        } else if ft.is_file() {
            let st = super::tin::take(&p)?;
            taken.push(BeforeState {
                path: p.clone(),
                before: Before::File {
                    snapshot: st.object,
                    sha256: st.sha256,
                    bytes: st.bytes,
                    mode: st.mode,
                    mtime_ns: st.mtime_ns,
                    git: None,
                },
            });
        } else {
            fs::remove_file(&p)?;
        }
    }
    Ok(())
}

fn is_symlink(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
}

/// Follow a chain of symlinks without requiring the end to exist: where a
/// write through `path` would land. Stops at 40 hops or a loop.
pub(crate) fn resolve_symlink_chain(path: &Path) -> PathBuf {
    let mut current = path.to_path_buf();
    for _ in 0..40 {
        if !is_symlink(&current) {
            return current;
        }
        let Ok(target) = fs::read_link(&current) else {
            return current;
        };
        let next = if target.is_absolute() {
            target
        } else {
            current.parent().map(|d| d.join(&target)).unwrap_or(target)
        };
        if next == current {
            return current;
        }
        current = next;
    }
    current
}

// ----- after-state: what the run left, so unburn can tell what changed since -----

/// What a path looks like at one moment, in enough detail to notice a change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum PathState {
    Absent,
    File {
        sha256: String,
        bytes: u64,
    },
    /// A directory, fingerprinted by its entries (names, kinds, sizes and
    /// mtimes) so that a file added or changed inside it since the run is
    /// seen before rollback removes the directory. Records written before
    /// 1.1.1 carry no fingerprint and compare as unknown.
    Dir {
        #[serde(default)]
        fingerprint: String,
        #[serde(default)]
        entries: u64,
    },
    Symlink {
        target: PathBuf,
    },
}

/// Directory entries a fingerprint covers before it gives up and records
/// only the count.
const FINGERPRINT_CAP: u64 = 200_000;

/// An entry's metadata read from the file itself, not from the directory
/// listing: on NTFS the listing's copy of a size or a time is refreshed only
/// when the file's last handle closes, so a fingerprint taken from it as a
/// run ends could differ from one taken a moment later with nothing changed,
/// and `cig unburn` refused the run (E704). On Unix both reads are `lstat`.
pub(crate) fn fresh_metadata(entry: &walkdir::DirEntry) -> std::io::Result<fs::Metadata> {
    if entry.path_is_symlink() {
        fs::symlink_metadata(entry.path())
    } else {
        fs::metadata(entry.path())
    }
}

fn dir_fingerprint(dir: &Path) -> (String, u64) {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    let mut count = 0u64;
    for entry in walkdir::WalkDir::new(dir)
        .min_depth(1)
        .follow_links(false)
        .sort_by_file_name()
    {
        let Ok(entry) = entry else { continue };
        count += 1;
        if count > FINGERPRINT_CAP {
            return (String::new(), count);
        }
        let rel = entry.path().strip_prefix(dir).unwrap_or(entry.path());
        let kind = if entry.file_type().is_symlink() {
            "l"
        } else if entry.file_type().is_dir() {
            "d"
        } else {
            "f"
        };
        let (len, mtime) = fresh_metadata(&entry)
            .map(|m| {
                (
                    m.len(),
                    m.modified()
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_nanos())
                        .unwrap_or(0),
                )
            })
            .unwrap_or((0, 0));
        hasher.update(rel.to_string_lossy().as_bytes());
        hasher.update([0]);
        hasher.update(kind.as_bytes());
        hasher.update(len.to_le_bytes());
        hasher.update(mtime.to_le_bytes());
        hasher.update([0]);
    }
    (hex::encode(hasher.finalize()), count)
}

impl PathState {
    /// The state a restore of this before-state leaves at its path, when
    /// that can be said without looking: the old bytes, nothing, a link, a
    /// directory (its fingerprint unknown).
    pub fn from_before(before: &Before) -> Option<Self> {
        match before {
            Before::Absent => Some(PathState::Absent),
            Before::File { sha256, bytes, .. } => Some(PathState::File {
                sha256: sha256.clone(),
                bytes: *bytes,
            }),
            Before::Symlink { target } => Some(PathState::Symlink {
                target: target.clone(),
            }),
            Before::Dir { .. } | Before::Directory { .. } => Some(PathState::Dir {
                fingerprint: String::new(),
                entries: 0,
            }),
            Before::Moved { .. } => None,
        }
    }

    pub fn observe(path: &Path) -> Self {
        match fs::symlink_metadata(path) {
            Err(_) => PathState::Absent,
            Ok(m) if m.file_type().is_symlink() => PathState::Symlink {
                target: fs::read_link(path).unwrap_or_default(),
            },
            Ok(m) if m.is_dir() => {
                let (fingerprint, entries) = dir_fingerprint(path);
                PathState::Dir {
                    fingerprint,
                    entries,
                }
            }
            Ok(m) => PathState::File {
                sha256: sha256_file(path).unwrap_or_default(),
                bytes: m.len(),
            },
        }
    }

    /// Same kind and same content, as far as each kind can be compared.
    /// Two directories compare by fingerprint; when one side has none (a
    /// record from before 1.1.1) nothing can be claimed and they count as
    /// unchanged; when both were too large to fingerprint, the counts decide.
    pub fn same_as(&self, other: &PathState) -> bool {
        match (self, other) {
            (
                PathState::Dir {
                    fingerprint: a,
                    entries: ea,
                },
                PathState::Dir {
                    fingerprint: b,
                    entries: eb,
                },
            ) => {
                if !a.is_empty() && !b.is_empty() {
                    a == b
                } else if *ea > 0 && *eb > 0 {
                    ea == eb
                } else {
                    true
                }
            }
            _ => self == other,
        }
    }

    pub fn describe(&self) -> String {
        match self {
            PathState::Absent => "absent".to_string(),
            PathState::File { sha256, bytes } => {
                format!(
                    "a file, {bytes} bytes, sha256 {}",
                    &sha256[..sha256.len().min(12)]
                )
            }
            PathState::Dir {
                fingerprint,
                entries,
            } if fingerprint.is_empty() && *entries == 0 => "a directory".to_string(),
            PathState::Dir { entries, .. } => format!(
                "a directory with {entries} entr{}",
                if *entries == 1 { "y" } else { "ies" }
            ),
            PathState::Symlink { target } => format!("a symlink to {}", target.display()),
        }
    }
}

/// `after.json`: every path the run touched, as the run left it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AfterState {
    /// The record's format; 0 for one from before 1.2.0.
    #[serde(default)]
    pub format: u32,
    pub recorded: String,
    pub paths: std::collections::BTreeMap<PathBuf, PathState>,
}

/// A path that is no longer as the run left it.
#[derive(Clone, Debug, Serialize)]
pub struct Change {
    pub path: PathBuf,
    /// The first journal entry that touched the path.
    pub seq: u64,
    pub was: PathState,
    pub now: PathState,
}

/// What `changed_since` knows: nothing at all for a run that predates
/// after-state records, or the list of changes (possibly empty).
#[derive(Clone, Debug, Serialize)]
pub struct ChangedSince {
    pub known: bool,
    pub changes: Vec<Change>,
}

impl Journal {
    /// Every path a rollback would touch, with the entry that first names it.
    pub fn touched_paths(&self) -> Vec<(PathBuf, u64)> {
        self.touched_paths_of(false)
    }

    /// The paths a retry would touch: those of the entries an earlier pass
    /// did not put back. What it did put back may have been edited since,
    /// and that is nobody's business but the editor's.
    pub fn touched_paths_pending(&self) -> Vec<(PathBuf, u64)> {
        self.touched_paths_of(true)
    }

    fn touched_paths_of(&self, pending_only: bool) -> Vec<(PathBuf, u64)> {
        let mut seen: Vec<(PathBuf, u64)> = Vec::new();
        for e in &self.entries {
            if !e.reversible || e.undone || (pending_only && e.restored) {
                continue;
            }
            for b in &e.before {
                if !seen.iter().any(|(p, _)| p == &b.path) {
                    seen.push((b.path.clone(), e.seq));
                }
                if let Before::Moved { to } = &b.before {
                    if !seen.iter().any(|(p, _)| p == to) {
                        seen.push((to.clone(), e.seq));
                    }
                }
            }
        }
        seen
    }

    /// Record what the run left behind, once its effects are complete.
    pub fn write_after_state(&self) -> Result<(), io::Error> {
        let Some(dir) = &self.run_dir else {
            return Ok(());
        };
        let mut after = AfterState {
            format: JOURNAL_FORMAT,
            recorded: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            paths: Default::default(),
        };
        for (path, _) in self.touched_paths() {
            after.paths.insert(path.clone(), PathState::observe(&path));
        }
        let text = serde_json::to_string_pretty(&after)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        fs::write(dir.join("after.json"), text)?;
        Ok(())
    }

    pub fn after_state(&self) -> Option<AfterState> {
        let dir = self.run_dir.as_ref()?;
        let text = fs::read_to_string(dir.join("after.json")).ok()?;
        let mut after: AfterState = serde_json::from_str(&text).ok()?;
        let map = super::parcel::path_map_of(dir);
        if !map.is_empty() {
            after.paths = after
                .paths
                .into_iter()
                .map(|(p, s)| (super::parcel::remap(&p, &map), s))
                .collect();
        }
        Some(after)
    }

    /// A stretch stopped: put the paths the finished runs left for an older
    /// run's restore back to where the oldest finished run found them, so
    /// the files are as if each run had been undone on its own. Newest entry
    /// first, as a rollback goes, so the oldest before-state lands last.
    /// Returns what could not be written.
    pub fn flush_skipped(&self, paths: &PathSet) -> Vec<String> {
        let mut failed = Vec::new();
        for e in self.entries.iter().rev() {
            for b in e.before.iter().rev() {
                if paths.contains(&b.path)
                    && matches!(b.before, Before::File { .. } | Before::Absent)
                {
                    if let Err(err) = restore(b, false) {
                        failed.push(format!("{}: {err}", b.path.display()));
                    }
                }
            }
        }
        failed
    }

    /// For the combined restore: the paths this journal restores with a
    /// plain write of a file or its absence (`.0`), and those it restores
    /// any other way (`.1`: a hop's, a directory, a link, a move, a
    /// compensation). Only a path that is plain in every run of a stretch
    /// is restored once.
    pub fn restore_profile(&self) -> (PathSet, PathSet) {
        let (mut plain, mut other) = (PathSet::new(), PathSet::new());
        for e in &self.entries {
            if e.undone || e.restored {
                continue;
            }
            let hop = matches!(e.op, Op::HopCreated { .. } | Op::HopChanged { .. });
            for b in &e.before {
                let simple = !hop
                    && e.reversible
                    && e.compensation.is_none()
                    && e.took.is_empty()
                    && matches!(b.before, Before::File { .. } | Before::Absent);
                if simple {
                    plain.insert(b.path.clone());
                } else {
                    other.insert(b.path.clone());
                }
            }
            if let Some(p) = e.op.path() {
                if hop || !e.reversible {
                    other.insert(p.to_path_buf());
                }
            }
        }
        (plain, other)
    }

    /// Which touched paths are no longer as the run left them. Restoring
    /// over one of these would overwrite work done since.
    pub fn changed_since(&self) -> ChangedSince {
        self.changed_since_of(self.touched_paths())
    }

    /// `changed_since` over the paths a retry would touch alone.
    pub fn changed_since_pending(&self) -> ChangedSince {
        self.changed_since_of(self.touched_paths_pending())
    }

    /// What a rollback of this journal leaves, at its end or on its way.
    /// `after` is what the run left.
    fn on_the_way_back<'a>(&'a self, after: &'a AfterState) -> OnTheWayBack<'a> {
        let mut way = OnTheWayBack {
            states: Default::default(),
            folders: Default::default(),
            left: Default::default(),
            moved: self.begun.moved.values().copied().collect(),
            going_home: Vec::new(),
            after,
        };
        for l in &self.begun.left {
            way.left.entry(&l.path).or_default().push(&l.state);
        }
        for e in self.entries.iter().filter(|e| e.reversible && !e.undone) {
            for b in &e.before {
                way.states.entry(&b.path).or_default().push(&b.before);
                if let Before::Moved { to } = &b.before {
                    if self.begun.going_home.contains(&e.seq) {
                        way.going_home.push((&b.path, to));
                    }
                }
            }
            let named = e.before.iter().map(|b| &b.path).chain(e.op.path());
            for folder in named.flat_map(|p| p.ancestors()) {
                // The folders above one that is known are known.
                if !way.folders.insert(folder) {
                    break;
                }
            }
        }
        way
    }

    fn changed_since_of(&self, paths: Vec<(PathBuf, u64)>) -> ChangedSince {
        let Some(after) = self.after_state() else {
            return ChangedSince {
                known: false,
                changes: Vec::new(),
            };
        };
        // A path an earlier pass put back holds the before-state of the
        // oldest entry it restored there (a rollback goes newest first), not
        // what the run left: a retry compares with that (#125).
        let mut restored: std::collections::BTreeMap<PathBuf, PathState> =
            std::collections::BTreeMap::new();
        for e in &self.entries {
            if !e.restored || e.undone {
                continue;
            }
            for b in &e.before {
                if let Some(st) = b.before.as_path_state() {
                    restored.entry(b.path.clone()).or_insert(st);
                }
            }
        }
        let (_, ignore) = combined_for(&self.run_dir);
        let way_back = std::cell::OnceCell::new();
        let mut changes = Vec::new();
        for (path, seq) in paths {
            if ignore.contains(&path) {
                continue;
            }
            let Some(was) = restored.get(&path).or_else(|| after.paths.get(&path)) else {
                continue;
            };
            let now = PathState::observe(&path);
            if !now.same_as(was) {
                // An unburn that was cut short (a kill, a power cut) has put
                // back files that it could not mark any more. Restoring
                // over one of them loses nothing.
                if self.begun.before {
                    let way = way_back.get_or_init(|| self.on_the_way_back(&after));
                    if way.leads_past(&path, &now) {
                        continue;
                    }
                }
                changes.push(Change {
                    path,
                    seq,
                    was: was.clone(),
                    now,
                });
            }
        }
        ChangedSince {
            known: true,
            changes,
        }
    }
}

/// The topmost path component that does not exist yet (or `path` itself).
fn first_missing_ancestor(path: &Path) -> PathBuf {
    let mut candidate = path.to_path_buf();
    for ancestor in path.ancestors().skip(1) {
        if ancestor.as_os_str().is_empty() || fs::symlink_metadata(ancestor).is_ok() {
            break;
        }
        candidate = ancestor.to_path_buf();
    }
    candidate
}

/// Put one path back. `Ok((Some(note), taken))` says how, when it was not
/// the ordinary way (a file restored in place because another program held
/// it), and lists what went to the tin to make room: with `keep`, nothing
/// at the path is destroyed, a file there is moved into the tin first.
fn restore(
    state: &BeforeState,
    keep: bool,
) -> Result<(Option<&'static str>, Vec<BeforeState>), io::Error> {
    step();
    let path = &state.path;
    let mut taken = Vec::new();
    // What replaced a sealed file is kept sealed too when it is displaced.
    let sealed = match &state.before {
        Before::File { snapshot, .. } => super::seal::is_sealed_path(snapshot),
        _ => false,
    };
    match &state.before {
        Before::Absent => {
            if !keep {
                return remove_at_once(path).map(|()| (None, taken));
            }
            // What is at the path goes to the tin before it goes: the hop's
            // output, or a save made while the hop ran, either way recoverable.
            displace(path, &mut taken, sealed)?;
            if fs::symlink_metadata(path).is_ok() {
                // Windows: another program holds the file, so it could not be
                // removed; its bytes are kept all the same.
                return Err(io::Error::other(
                    "it is held open by another program and could not be removed (its bytes are in the tin); close that program, then `cig unburn <run>` finishes the job",
                ));
            }
            Ok((None, taken))
        }
        Before::Directory { mode, .. } => {
            match fs::symlink_metadata(path) {
                Ok(m) if m.is_dir() => {}
                Ok(_) => {
                    if keep {
                        displace(path, &mut taken, sealed)?;
                    } else {
                        remove_any(path)?;
                    }
                    fs::create_dir_all(path)?;
                }
                Err(_) => fs::create_dir_all(path)?,
            }
            #[cfg(unix)]
            if let Some(m) = mode {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(path, fs::Permissions::from_mode(*m))?;
            }
            #[cfg(not(unix))]
            let _ = mode;
            Ok((None, taken))
        }
        Before::File {
            snapshot,
            sha256,
            mode,
            mtime_ns,
            git,
            ..
        } => {
            if git.is_none() && snapshot.as_os_str().is_empty() {
                return Err(io::Error::other(
                    "no snapshot was taken (in-memory journal)",
                ));
            }
            if git.is_none() && !snapshot.is_file() && !super::tin::found_by_name(snapshot) {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("snapshot {} is missing", snapshot.display()),
                ));
            }
            let _ = mode;
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            // The before-image comes beside the destination first, verified
            // as it is written (a tin object against its name, a recipe's
            // chunks against theirs, a git blob against our hash), so
            // nothing that fails the check ever reaches the path.
            let staged = staging_path(path);
            match git {
                Some(g) => {
                    // A copy in the tin (a parcel brought one) stands in
                    // when git no longer has the blob.
                    match super::tin::object_for(sha256) {
                        Some(object) if !g.repo.is_dir() => {
                            super::tin::materialize(&object, sha256, &staged)?
                        }
                        Some(object) => {
                            if let Err(e) =
                                super::git::materialize(&g.repo, &g.blob, sha256, &staged)
                            {
                                if e.kind() != io::ErrorKind::NotFound {
                                    return Err(e);
                                }
                                super::tin::materialize(&object, sha256, &staged)?;
                            }
                        }
                        None => super::git::materialize(&g.repo, &g.blob, sha256, &staged)?,
                    }
                }
                None => super::tin::materialize(snapshot, sha256, &staged)?,
            }
            if keep {
                // Whatever is at the path now (the hop's output, or a save
                // made while it ran) goes to the tin before the old bytes
                // come back, unless it already is the old bytes.
                let same = fs::symlink_metadata(path)
                    .map(|m| m.is_file())
                    .unwrap_or(false)
                    && !sha256.is_empty()
                    && sha256_file(path).ok().as_deref() == Some(sha256.as_str());
                if !same {
                    displace(path, &mut taken, sealed)?;
                }
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if let Ok(m) = fs::symlink_metadata(path) {
                    if m.is_file() && m.nlink() > 1 {
                        // Other names share this inode: put the bytes back
                        // in place so every link sees them, instead of
                        // swapping in a new file and leaving the other
                        // names with the run's content.
                        let copied = (|| -> io::Result<()> {
                            let mut src = fs::File::open(&staged)?;
                            let mut dst = fs::OpenOptions::new()
                                .write(true)
                                .truncate(true)
                                .open(path)?;
                            io::copy(&mut src, &mut dst)?;
                            dst.sync_all()?;
                            drop(dst);
                            fs::set_permissions(path, fs::metadata(&staged)?.permissions())
                        })();
                        let _ = fs::remove_file(&staged);
                        copied?;
                        #[cfg(unix)]
                        if let Some(m) = mode {
                            use std::os::unix::fs::PermissionsExt;
                            fs::set_permissions(path, fs::Permissions::from_mode(*m))?;
                        }
                        if let Some(ns) = mtime_ns {
                            set_mtime(path, *ns)?;
                        }
                        inject_wrong_mode(path);
                        return Ok((None, taken));
                    }
                }
            }
            // Then swap in, so a failure half-way leaves whatever is there
            // untouched.
            #[cfg(unix)]
            if let Some(m) = mode {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&staged, fs::Permissions::from_mode(*m))?;
            }
            if fs::symlink_metadata(path)
                .map(|m| m.is_dir())
                .unwrap_or(false)
            {
                remove_at_once(path)?;
            }
            step();
            let note = swap_in(&staged, path)?;
            if let Some(ns) = mtime_ns {
                set_mtime(path, *ns)?;
            }
            inject_wrong_mode(path);
            Ok((note, taken))
        }
        Before::Dir { snapshot } => {
            if snapshot.as_os_str().is_empty() {
                return Err(io::Error::other(
                    "no snapshot was taken (in-memory journal)",
                ));
            }
            if !snapshot.is_dir() {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("snapshot {} is missing", snapshot.display()),
                ));
            }
            let staged = staging_path(path);
            restore_tree(snapshot, &staged)?;
            remove_at_once(path)?;
            step();
            fs::rename(&staged, path).map(|()| (None, taken))
        }
        Before::Symlink { target } => {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            if keep {
                displace(path, &mut taken, sealed)?;
            } else {
                remove_any(path)?;
            }
            make_symlink(target, path).map(|()| (None, taken))
        }
        Before::Moved { to } => {
            if fs::symlink_metadata(to).is_err() {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("{} is no longer there to move back", to.display()),
                ));
            }
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            // A move between two spellings of one name on a case-insensitive
            // filesystem: the destination is the file, so there is nothing
            // at the source to clear away, and clearing it would delete the
            // only copy.
            if !(super::case_variants(path, to) && super::same_object(path, to)) {
                remove_at_once(path)?;
            }
            step();
            match fs::rename(to, path) {
                Ok(()) => {
                    step();
                    Ok((None, taken))
                }
                // Across devices (the run moved it with a copy): copy it
                // back the same way, and only then let go of the copy.
                Err(e) if crosses_disks(&e) => {
                    copy_across(to, path)?;
                    remove_at_once(to).map(|()| (None, taken))
                }
                Err(e) => Err(e),
            }
        }
    }
}

/// Swap a staged before-image over `path`: a rename, which is atomic and
/// leaves the old content untouched until the new is in place. Windows
/// refuses to replace a file another program holds open without delete
/// sharing (an editor, a scanner, an indexer): the swap is retried for a
/// moment, then the content is written back in place through a handle the
/// other program's sharing does allow, and the note says so. When even that
/// is refused, the error names the program's hold and what to do.
fn swap_in(staged: &Path, path: &Path) -> Result<Option<&'static str>, io::Error> {
    #[cfg(windows)]
    {
        // A read-only destination refuses the swap with "access is
        // denied", the code a held-open file gives too: the attribute is
        // lifted first, so the wait below is for a real hold. The staged
        // copy carries the mode the file gets back.
        if let Ok(m) = fs::metadata(path) {
            if m.permissions().readonly() {
                let mut p = m.permissions();
                #[allow(clippy::permissions_set_readonly_false)]
                p.set_readonly(false);
                let _ = fs::set_permissions(path, p);
            }
        }
    }
    match fs::rename(staged, path) {
        Ok(()) => Ok(None),
        #[cfg(windows)]
        Err(e) if matches!(e.raw_os_error(), Some(5) | Some(32) | Some(33)) => {
            for wait_ms in [50u64, 100, 200, 400, 800] {
                std::thread::sleep(std::time::Duration::from_millis(wait_ms));
                if fs::rename(staged, path).is_ok() {
                    return Ok(None);
                }
            }
            let in_place = (|| -> Result<(), io::Error> {
                let mut src = fs::File::open(staged)?;
                let mut dst = fs::OpenOptions::new()
                    .write(true)
                    .truncate(true)
                    .open(path)?;
                io::copy(&mut src, &mut dst)?;
                dst.sync_all()?;
                drop(dst);
                let _ = fs::set_permissions(path, fs::metadata(staged)?.permissions());
                fs::remove_file(staged)
            })();
            match in_place {
                Ok(()) => Ok(Some("in place: another program held it open")),
                Err(inner) => {
                    let _ = fs::remove_file(staged);
                    Err(io::Error::new(
                        e.kind(),
                        format!(
                            "{} is held open by another program and could not be replaced or rewritten ({inner}); close that program, then `cig unburn <run>` finishes the job",
                            path.display()
                        ),
                    ))
                }
            }
        }
        Err(e) => Err(e),
    }
}

/// `fs::copy`, then the source's full mode applied again: the copy sets
/// the mode when it creates the file, and writing the bytes afterwards
/// clears a setuid or setgid bit.
fn copy_file_with_mode(from: &Path, to: &Path) -> Result<u64, io::Error> {
    let n = fs::copy(from, to)?;
    #[cfg(unix)]
    fs::set_permissions(to, fs::metadata(from)?.permissions())?;
    Ok(n)
}

/// The folders that hold what an entry's rollback puts back.
fn folders_of(e: &Entry) -> impl Iterator<Item = &Path> {
    e.before.iter().flat_map(|b| {
        let moved_to = match &b.before {
            Before::Moved { to } => to.parent(),
            _ => None,
        };
        b.path.parent().into_iter().chain(moved_to)
    })
}

/// What a rollback of this journal wrote into it before this one.
///
/// Every step of a rollback can be done twice but one: a move back. The
/// journal keeps no copy of what a run moves, so there is only the file
/// itself, on its way home. A rollback that is cut short (a kill, a power
/// cut) and done again from its beginning would clear the way for newer
/// entries first, and that may be the very place the file has come home to.
/// So a move back is written down twice: that it is about to be made, with
/// everything newer than it in place, and that it is made, before anything
/// older is touched. What goes on from there goes on behind it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Begun {
    /// By the entry's number, which file or folder its move is about
    /// ([`super::runs_good::file_id`]). It keeps its number wherever it is
    /// moved, and whatever is changed inside it.
    moved: std::collections::BTreeMap<u64, u64>,
    /// What entries older than a move find at their paths once it is undone:
    /// the run's own work, which lies elsewhere until then.
    left: Vec<LeftState>,
    /// The line was read at the journal's end, behind the last entry: a
    /// rollback of all of it was begun before this one.
    #[serde(skip)]
    before: bool,
    /// The entries whose move back is about to be made, or is made.
    #[serde(skip)]
    going_home: std::collections::HashSet<u64>,
    /// The entries whose move back is made.
    #[serde(skip)]
    home: std::collections::HashSet<u64>,
}

/// One pass of a rollback over the moves it undoes ([`Begun`]).
#[derive(Default)]
struct Homeward<'a> {
    /// Written down as about to go home, and not yet as home.
    under_way: Vec<u64>,
    /// The folders they left and came to.
    folders: std::collections::BTreeSet<PathBuf>,
    /// The entries of this pass that the journal calls restored already.
    marked: std::collections::HashSet<u64>,
    /// How many of the entries that are done have been looked at for that.
    seen: usize,
    /// Where an entry stands, by its number.
    place: std::collections::HashMap<u64, usize>,
    /// The oldest entry of each path.
    oldest: std::collections::BTreeMap<&'a Path, usize>,
}

impl<'a> Homeward<'a> {
    /// Look the entries over: asked for with the first move home.
    fn know(&mut self, entries: &'a [Entry]) {
        if !self.place.is_empty() {
            return;
        }
        for (idx, e) in entries.iter().enumerate() {
            self.place.insert(e.seq, idx);
            for b in e.before.iter().filter(|_| e.reversible && !e.undone) {
                self.oldest.entry(&b.path).or_insert(idx);
            }
        }
    }
}

/// Which way a move back is to go.
#[derive(Clone, Copy, PartialEq, Eq)]
enum MoveBack {
    /// It is still to be done.
    Do,
    /// It was done, and what older entries did since is theirs.
    Done,
    /// There is nothing at the new place, and what is at the old one, if
    /// anything, is not what the run moved.
    Lost,
}

/// The states that a rollback leaves behind it: what each path was before
/// each entry, the folders that the entries are in, and what the moves carry.
struct OnTheWayBack<'a> {
    states: std::collections::HashMap<&'a Path, Vec<&'a Before>>,
    folders: std::collections::HashSet<&'a Path>,
    left: std::collections::HashMap<&'a Path, Vec<&'a PathState>>,
    moved: std::collections::HashSet<u64>,
    /// The moves back that were written down before the cut: the old place,
    /// and the new one. The file is at one of the two.
    going_home: Vec<(&'a Path, &'a Path)>,
    after: &'a AfterState,
}

impl OnTheWayBack<'_> {
    /// Is `now`, what is at `path`, what the rollback leaves there, once it
    /// is over or in between?
    fn leads_past(&self, path: &Path, now: &PathState) -> bool {
        if *now == PathState::Absent {
            return true;
        }
        // One that was on its way when the rollback was cut short: it is at
        // the one place or at the other.
        if self
            .going_home
            .iter()
            .any(|(old, new)| path == *new || path == *old && fs::symlink_metadata(new).is_err())
        {
            return true;
        }
        // The file or folder that a move carries, at either end of it.
        if !self.moved.is_empty()
            && fs::symlink_metadata(path)
                .is_ok_and(|m| self.moved.contains(&super::runs_good::file_id(&m)))
        {
            return true;
        }
        let of = |at: &Path| self.states.get(at).map_or(&[][..], Vec::as_slice);
        let own = of(path).iter().any(|before| match before {
            Before::Moved { to } => {
                *now != PathState::Absent
                    && fs::symlink_metadata(to).is_err()
                    && (self.after.paths.get(to)).is_some_and(|left| now.same_as(left))
            }
            Before::Dir { snapshot } => path.is_dir() && self.is_as_kept(snapshot, path),
            Before::Directory { .. } => matches!(now, PathState::Dir { entries: 0, .. }),
            // A folder that the run made goes last, and until then its
            // files go one by one.
            Before::Absent if matches!(now, PathState::Dir { .. }) => self.holds_own(path),
            before => PathState::from_before(before).is_some_and(|b| now.same_as(&b)),
        });
        own || self
            .left
            .get(path)
            .is_some_and(|left| left.iter().any(|l| now.same_as(l)))
            // In a folder that was put back as it was kept.
            || path.ancestors().skip(1).any(|folder| {
                of(folder).iter().any(|before| match (before, path.strip_prefix(folder)) {
                    (Before::Dir { snapshot }, Ok(rest)) => {
                        now.same_as(&PathState::observe(&snapshot.join(rest)))
                    }
                    _ => false,
                })
            })
    }

    /// Is a file as the run left it, or on its way back?
    fn is_own(&self, path: &Path) -> bool {
        let now = PathState::observe(path);
        (self.after.paths.get(path)).is_some_and(|left| now.same_as(left))
            || self.leads_past(path, &now)
    }

    /// Does this folder hold nothing but the run's own files? What a restore
    /// that was cut short left there is no one's.
    fn holds_own(&self, folder: &Path) -> bool {
        walkdir::WalkDir::new(folder)
            .min_depth(1)
            .follow_links(false)
            .into_iter()
            .filter_entry(|entry| !is_left_over(entry.file_name()))
            .all(|entry| {
                entry.is_ok_and(|entry| {
                    if entry.file_type().is_dir() {
                        self.folders.contains(entry.path())
                    } else {
                        self.is_own(entry.path())
                    }
                })
            })
    }

    /// Does the folder `at` hold what `snapshot` does, but for files that are
    /// further on their way back? A secret that the snapshot keeps sealed
    /// has another name there, so a tree with one is never the same.
    fn is_as_kept(&self, snapshot: &Path, at: &Path) -> bool {
        let walk = |of: &Path| {
            let all = walkdir::WalkDir::new(of).min_depth(1).follow_links(false);
            all.sort_by_file_name()
                .into_iter()
                .filter_entry(|entry| !is_left_over(entry.file_name()))
                .map(|e| e.map(|e| (e.path().strip_prefix(of).map(Path::to_path_buf), e)))
                .collect::<Result<Vec<_>, _>>()
                .ok()
        };
        let (Some(kept), Some(there)) = (walk(snapshot), walk(at)) else {
            return false;
        };
        let same = |a: &walkdir::DirEntry, b: &walkdir::DirEntry| {
            let kind = a.file_type();
            kind == b.file_type()
                && if kind.is_symlink() {
                    fs::read_link(a.path()).ok() == fs::read_link(b.path()).ok()
                } else if kind.is_file() {
                    a.metadata().ok().map(|m| m.len()) == b.metadata().ok().map(|m| m.len())
                        && sha256_file(a.path()).ok() == sha256_file(b.path()).ok()
                } else {
                    true
                }
        };
        // Both are in the order of their names.
        let (mut kept, mut there) = (kept.iter().peekable(), there.iter().peekable());
        loop {
            match (kept.peek(), there.peek()) {
                (None, None) => return true,
                (Some((a, x)), Some((b, y))) if a == b => {
                    if !same(x, y) && !self.is_own(y.path()) {
                        return false;
                    }
                    kept.next();
                    there.next();
                }
                // One that is gone, or came, on the way back.
                (Some((a, _)), other) if other.is_none_or(|(b, _)| paths_before(a, b)) => {
                    match a {
                        Ok(rest) if self.is_own(&at.join(rest)) => kept.next(),
                        _ => return false,
                    };
                }
                (_, Some((_, y))) => {
                    if !self.is_own(y.path()) {
                        return false;
                    }
                    there.next();
                }
                (Some(_), None) => return false,
            }
        }
    }
}

/// Does one relative path come before another as a walk by names has them?
fn paths_before<E>(a: &Result<PathBuf, E>, b: &Result<PathBuf, E>) -> bool {
    match (a, b) {
        (Ok(a), Ok(b)) => a.components().lt(b.components()),
        _ => false,
    }
}

/// The entries, from `from` on, whose move carries something that there is
/// no copy of: a file or a folder from before the run, by itself or in a
/// folder that the run made. What an entry has kept of a place is in the
/// tin, and what lies there from then on is the run's, until a move brings
/// something else.
fn carry_the_only_copy(entries: &[Entry], from: usize) -> std::collections::HashSet<usize> {
    let mut only = std::collections::HashSet::new();
    let mut kept: std::collections::HashSet<&Path> = std::collections::HashSet::new();
    // Where what is from before the run lies, once a move has taken it from
    // its place. A path and all below it stand one behind the other here.
    let mut afield: std::collections::BTreeSet<PathBuf> = std::collections::BTreeSet::new();
    let below = |afield: &std::collections::BTreeSet<PathBuf>, path: &PathBuf| -> Vec<PathBuf> {
        let from_here = afield.range(path.clone()..);
        from_here
            .take_while(|p| p.starts_with(path))
            .cloned()
            .collect()
    };
    for (idx, e) in entries.iter().enumerate().skip(from) {
        if !e.reversible || e.undone {
            continue;
        }
        if let Op::Delete { path } = &e.op {
            // In the tin from here on.
            for gone in below(&afield, path) {
                afield.remove(&gone);
            }
        }
        for b in &e.before {
            let Before::Moved { to } = &b.before else {
                continue;
            };
            let carried = below(&afield, &b.path);
            let from_before = !b.path.ancestors().any(|p| kept.contains(p))
                || b.path.ancestors().any(|p| afield.contains(p));
            if carried.is_empty() && !from_before {
                continue;
            }
            only.insert(idx);
            for old in carried {
                afield.remove(&old);
                let rest = old.strip_prefix(&b.path).unwrap_or(Path::new(""));
                afield.insert(joined(to, rest));
            }
            if from_before {
                afield.insert(to.clone());
            }
        }
        let own = e.before.iter();
        kept.extend(own.filter_map(|b| match b.before {
            Before::Moved { .. } => None,
            _ => Some(b.path.as_path()),
        }));
    }
    only
}

/// `rest` below `folder`, or `folder` itself where nothing is left.
fn joined(folder: &Path, rest: &Path) -> PathBuf {
    if rest.as_os_str().is_empty() {
        folder.to_path_buf()
    } else {
        folder.join(rest)
    }
}

/// Is what an entry moved where it was moved to? If not, there is nothing to
/// write down of it: an announced move that isn't there counts as made.
fn is_at_its_new_place(e: &Entry) -> bool {
    e.before.iter().all(|b| match &b.before {
        Before::Moved { to } => fs::symlink_metadata(to).is_ok(),
        _ => true,
    })
}

/// The entries whose moves back can be written down with that of entry
/// `idx`: the ones before it in the run, one after the other, as long as
/// each goes from a place to another that nothing was at, and none has to do
/// with a place of the others.
fn that_go_home_with(
    entries: &[Entry],
    from: usize,
    idx: usize,
    only: &std::collections::HashSet<usize>,
) -> Vec<u64> {
    let mut batch = Vec::new();
    let mut places: std::collections::HashSet<&Path> = std::collections::HashSet::new();
    let mut above: std::collections::HashSet<&Path> = std::collections::HashSet::new();
    for (i, e) in entries.iter().enumerate().take(idx + 1).skip(from).rev() {
        if e.undone || e.restored {
            continue;
        }
        let mut own = Vec::new();
        let mut plain = true;
        for b in &e.before {
            match &b.before {
                Before::Moved { to } if only.contains(&i) => {
                    own.extend([b.path.as_path(), to.as_path()]);
                }
                Before::Absent => {}
                _ => plain = false,
            }
        }
        let apart = own
            .iter()
            .all(|p| !above.contains(p) && !p.ancestors().any(|a| places.contains(a)));
        if i != idx && (own.is_empty() || !plain || !apart || !is_at_its_new_place(e)) {
            break;
        }
        batch.push(e.seq);
        if !plain {
            break;
        }
        above.extend(own.iter().flat_map(|p| p.ancestors().skip(1)));
        places.extend(own);
    }
    batch
}

/// The places that files have come home to, each with the oldest entry that
/// brought one there, and the folders above them. What a newer entry kept of
/// such a place, or of one below or above it, is from after the file had
/// left it: a rollback that is done again (`--force`) must not put that
/// over the file.
#[derive(Default)]
struct Homes<'a> {
    at: std::collections::HashMap<&'a Path, usize>,
    above: std::collections::HashMap<&'a Path, usize>,
}

impl<'a> Homes<'a> {
    fn of(entries: &'a [Entry], home: &std::collections::HashSet<u64>, again: bool) -> Homes<'a> {
        let mut homes = Homes::default();
        for (idx, e) in entries.iter().enumerate() {
            if !again || !home.contains(&e.seq) {
                continue;
            }
            for b in &e.before {
                if matches!(b.before, Before::Moved { .. }) {
                    homes.at.entry(&b.path).or_insert(idx);
                    for folder in b.path.ancestors().skip(1) {
                        homes.above.entry(folder).or_insert(idx);
                    }
                }
            }
        }
        homes
    }

    /// Has an entry older than `idx` brought a file home that has to do with
    /// `path`?
    fn has(&self, idx: usize, path: &Path) -> bool {
        let older = |i: &usize| *i < idx;
        self.above.get(path).is_some_and(older)
            || (!self.at.is_empty()) && path.ancestors().any(|p| self.at.get(p).is_some_and(older))
    }
}

/// Is what lies at `path` the file that a run moved away from there? `left`
/// is how the run left it at its new place, where nothing is any more. A run
/// that was cut short said nothing of it: a file at the old place is then
/// all there is to go by.
fn moved_back(path: &Path, left: Option<&PathState>) -> bool {
    left.is_none_or(|left| PathState::observe(path).same_as(left))
}

/// Take a file away that lies where a folder of this path was, if there is
/// one. An unburn that was cut short had come further than here, and its
/// later steps, or a move that is made again, may have left one. It is the
/// journal's own: one of these older entries has kept what was at its place,
/// or at a folder's above it, and puts that there in the end.
fn clear_the_way(older: &[Entry], state: &BeforeState) -> bool {
    let mut folders = state.path.ancestors().skip(1);
    let Some(file) = folders.find(|p| fs::metadata(p).is_ok_and(|m| !m.is_dir())) else {
        return false;
    };
    let kept = older.iter().filter(|e| e.reversible && !e.undone);
    let mut kept = kept.flat_map(|e| &e.before);
    kept.any(|b| !matches!(b.before, Before::Moved { .. }) && file.starts_with(&b.path))
        && remove_any(file).is_ok()
}

/// Is a file already as this before-state has it: its bytes, its mode and its
/// time, or its absence?
fn is_back(state: &BeforeState) -> bool {
    match &state.before {
        Before::Absent => fs::symlink_metadata(&state.path).is_err(),
        Before::File {
            sha256,
            bytes,
            mode,
            mtime_ns: at,
            ..
        } => fs::symlink_metadata(&state.path).is_ok_and(|m| {
            m.is_file()
                && m.len() == *bytes
                && (mode.is_none() || super::tin::mode_of(&m) == *mode)
                && (at.is_none() || mtime_ns(&m) == *at)
                && sha256_file(&state.path).is_ok_and(|now| now == *sha256)
        }),
        _ => false,
    }
}

/// A sibling path to stage a restore in before swapping it into place.
fn staging_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "root".to_string());
    let parent = path.parent().unwrap_or(Path::new("."));
    let mut n = 0u32;
    loop {
        let candidate = parent.join(format!(".{name}.cig-restore-{}-{n}", std::process::id()));
        if fs::symlink_metadata(&candidate).is_err() {
            return candidate;
        }
        n += 1;
    }
}

/// Does this error of a rename say that the two places are on two disks?
/// `EXDEV` on every Unix, `ERROR_NOT_SAME_DEVICE` on Windows.
pub(crate) fn crosses_disks(e: &io::Error) -> bool {
    e.raw_os_error() == Some(if cfg!(windows) { 17 } else { 18 })
}

/// The first half of a move across disks: a copy of `from` at `to`, whole
/// and on the disk, or nothing at all. The journal keeps no copy of what a
/// run moves. So the copy is made beside its place, under a staging name,
/// and takes the place in one step: a disk that fills up on the way leaves
/// `to` as it was, and the caller lets go of `from` only after this.
pub(crate) fn copy_across(from: &Path, to: &Path) -> Result<(), io::Error> {
    let staged = staging_path(to);
    let copy = || {
        let meta = fs::symlink_metadata(from)?;
        if meta.file_type().is_symlink() {
            make_symlink(&fs::read_link(from)?, &staged)?;
        } else if meta.is_dir() {
            copy_tree_inner(from, &staged, Copying::Synced)?;
        } else {
            copy_file_with_mode(from, &staged)?;
            sync_file(&staged)?;
        }
        fs::rename(&staged, to)
    };
    if let Err(e) = copy() {
        let _ = remove_any(&staged);
        return Err(e);
    }
    to.parent().map_or(Ok(()), sync_dir)
}

/// The name a staging file is for, and the process that made it:
/// `staging_path`'s names read back. `None` for any other name.
fn staged_for(staged: &str) -> Option<(&str, u32)> {
    let (name, made_by) = staged.strip_prefix('.')?.rsplit_once(".cig-restore-")?;
    let (pid, n) = made_by.split_once('-')?;
    n.parse::<u32>().ok()?;
    Some((name, pid.parse().ok()?))
}

/// Is this the name of a staging file whose process is gone?
fn is_left_over(name: &std::ffi::OsStr) -> bool {
    name.to_str().and_then(staged_for).is_some_and(|(_, pid)| {
        let gone = pid != std::process::id() && super::runs::process_identity(pid).is_none();
        // A process that `cuts` ends is the test's own.
        gone || cfg!(test) && pid == std::process::id()
    })
}

/// The folder of a path that names none. `Path::parent` says "" for
/// `old.txt`: that is the folder the process works in, and as "" it opens
/// nothing.
fn here_if_empty(dir: &Path) -> &Path {
    if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    }
}

/// The test hook that proves the rollback tripwire on a real fault: with
/// `CIG_INTERNAL_FAULT=restore-mode` a restored file gets one mode bit
/// wrong, exactly the bug the tripwire exists to catch.
fn inject_wrong_mode(path: &Path) {
    #[cfg(unix)]
    {
        if crate::tripwire::injected("restore-mode") {
            use std::os::unix::fs::PermissionsExt;
            if let Ok(m) = fs::metadata(path) {
                let wrong = (m.permissions().mode() ^ 0o100) & 0o7777;
                let _ = fs::set_permissions(path, fs::Permissions::from_mode(wrong));
            }
        }
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// `remove_any`, for the box's apply.
pub(crate) fn remove_any_pub(path: &Path) -> Result<(), io::Error> {
    remove_any(path)
}

/// `remove_at_once`, for a move across disks: the second half of
/// [`copy_across`].
pub(crate) fn let_go(path: &Path) -> Result<(), io::Error> {
    remove_at_once(path)
}

/// `make_symlink`, for the box's apply.
pub(crate) fn make_symlink_pub(target: &Path, at: &Path) -> Result<(), io::Error> {
    make_symlink(target, at)
}

/// Remove a file, a directory tree, or a link (never following the link).
/// A tree goes whatever the modes inside it: what a hop made unreadable
/// (overlayfs's work directory, a `chmod 000`) is still the hop's to lose.
fn remove_any(path: &Path) -> Result<(), io::Error> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => fs::remove_file(path),
        Ok(m) if m.is_dir() => super::overlay::remove_tree_force(path),
        Ok(_) => fs::remove_file(path),
        Err(e) if nothing_there(&e) => Ok(()),
        Err(e) => Err(e),
    }
}

/// Does this error of a look at a path say that nothing is there? A file
/// where the path has a folder says it as well.
fn nothing_there(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::NotFound || cfg!(unix) && e.raw_os_error() == Some(20)
}

/// `remove_any`, with a folder gone from its place in one step: it is moved
/// aside, under a staging name, and taken down there. A rollback that is cut
/// short leaves the folder whole or not at all, and `sweep_staging` takes
/// what was left aside.
fn remove_at_once(path: &Path) -> Result<(), io::Error> {
    if fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) {
        let aside = staging_path(path);
        if fs::rename(path, &aside).is_ok() {
            step();
            return remove_any(&aside);
        }
    }
    remove_any(path)
}

fn make_symlink(target: &Path, at: &Path) -> Result<(), io::Error> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, at)
    }
    #[cfg(windows)]
    {
        // A relative target is read from the link's own directory, not
        // from the process: `..\shared` beside `p\sub\ldir` is `p\shared`.
        let resolved = if target.is_relative() {
            at.parent()
                .map(|d| d.join(target))
                .unwrap_or_else(|| target.to_path_buf())
        } else {
            target.to_path_buf()
        };
        if resolved.is_dir() {
            std::os::windows::fs::symlink_dir(target, at)
        } else {
            std::os::windows::fs::symlink_file(target, at)
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (target, at);
        Err(io::Error::other(
            "symlinks are not supported on this platform",
        ))
    }
}

/// Copy a tree, preserving links as links. Directory permissions are applied
/// after the walk so a read-only directory still receives its children.
pub fn copy_tree(from: &Path, to: &Path) -> Result<(), io::Error> {
    copy_tree_inner(from, to, Copying::Plain)
}

/// What a copy of a tree is for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Copying {
    Plain,
    /// Every file and folder is on the disk when the copy is done.
    Synced,
    /// Synced, and secrets are sealed: a snapshot.
    Keeping,
    /// Synced, and what is sealed is opened: from a snapshot.
    Restoring,
}

/// `copy_tree` for a snapshot: every copied file is synced to disk and the
/// directories fsynced, so the journal entry that follows never points at
/// bytes that were still in the page cache when the power went. A secret
/// inside the tree is kept sealed, as `<name>.<mode>.cig-sealed`.
fn copy_tree_durable(from: &Path, to: &Path) -> Result<(), io::Error> {
    copy_tree_inner(from, to, Copying::Keeping)
}

/// `copy_tree` from a snapshot: a sealed entry comes back open, under its
/// own name and mode, checked on the way. Synced like the snapshot was: the
/// journal says "restored" of the tree once it is in its place, and an
/// empty file under a name that came back would be neither.
fn restore_tree(snapshot: &Path, to: &Path) -> Result<(), io::Error> {
    copy_tree_inner(snapshot, to, Copying::Restoring)
}

fn copy_tree_inner(from: &Path, to: &Path, how: Copying) -> Result<(), io::Error> {
    let synced = how != Copying::Plain;
    let mut files: Vec<PathBuf> = Vec::new();
    fs::create_dir_all(to)?;
    let mut dir_modes: Vec<(PathBuf, fs::Permissions)> = Vec::new();
    for entry in walkdir::WalkDir::new(from)
        .min_depth(1)
        .follow_links(false)
        .sort_by_file_name()
    {
        let entry = entry.map_err(io::Error::other)?;
        let rel = entry
            .path()
            .strip_prefix(from)
            .map_err(|e| io::Error::other(e.to_string()))?;
        let dest = to.join(rel);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        if entry.file_type().is_symlink() {
            let target = fs::read_link(entry.path())?;
            make_symlink(&target, &dest)?;
        } else if entry.file_type().is_dir() {
            fs::create_dir_all(&dest)?;
            let meta = entry.metadata().map_err(io::Error::other)?;
            dir_modes.push((dest, meta.permissions()));
        } else if entry.file_type().is_file() {
            let name = entry.file_name().to_string_lossy().to_string();
            if how == Copying::Restoring
                && name.ends_with(super::seal::SUFFIX)
                && starts_sealed(entry.path())
            {
                // `<name>.<mode>.cig-sealed`: back under its name and mode.
                let stem = &name[..name.len() - super::seal::SUFFIX.len()];
                let (base, mode) = match stem.rsplit_once('.') {
                    Some((b, m)) => (b.to_string(), u32::from_str_radix(m, 8).ok()),
                    None => (stem.to_string(), None),
                };
                let open = dest.with_file_name(&base);
                super::seal::unseal_file(
                    entry.path(),
                    &super::seal::aad_of(entry.path()),
                    "",
                    &open,
                )?;
                #[cfg(unix)]
                if let Some(m) = mode {
                    use std::os::unix::fs::PermissionsExt;
                    fs::set_permissions(&open, fs::Permissions::from_mode(m))?;
                }
                #[cfg(not(unix))]
                let _ = mode;
            } else if how == Copying::Keeping && super::seal::should_seal_here(entry.path()) {
                let mode =
                    super::tin::mode_of(&entry.metadata().map_err(io::Error::other)?).unwrap_or(0);
                let sealed = dest.with_file_name(format!("{name}.{mode:o}{}", super::seal::SUFFIX));
                super::seal::seal_file(entry.path(), &sealed, &super::seal::aad_of(&sealed))?;
            } else {
                copy_file_with_mode(entry.path(), &dest)?;
                if synced {
                    files.push(dest);
                }
            }
        } else {
            return Err(io::Error::other(format!(
                "{} is not a regular file (a pipe, socket or device); the kernel cannot snapshot it",
                entry.path().display()
            )));
        }
    }
    sync_files(&files)?;
    for (dir, perms) in dir_modes.into_iter().rev() {
        // Each directory's entries are made durable before its mode is set,
        // which may take away the right to open it for syncing.
        if synced {
            sync_dir(&dir)?;
        }
        fs::set_permissions(&dir, perms)?;
    }
    // The root of the tree keeps its own mode too (a sticky or read-only
    // directory comes back as it was).
    fs::set_permissions(to, fs::metadata(from)?.permissions())?;
    if synced {
        sync_dir(to)?;
    }
    Ok(())
}

/// Read an imported run's before-state through its path map.
fn remap_state(st: &mut BeforeState, map: &[(PathBuf, PathBuf)]) {
    st.path = super::parcel::remap(&st.path, map);
    match &mut st.before {
        Before::File { snapshot, .. } | Before::Dir { snapshot } => {
            *snapshot = super::parcel::remap(snapshot, map);
        }
        Before::Moved { to } => *to = super::parcel::remap(to, map),
        Before::Absent | Before::Directory { .. } | Before::Symlink { .. } => {}
    }
}

/// Read an imported run's entry through its path map: the op's paths and
/// every before-state's.
fn remap_entry(e: &mut Entry, map: &[(PathBuf, PathBuf)]) {
    let r = |p: &mut PathBuf| *p = super::parcel::remap(p, map);
    match &mut e.op {
        Op::Write { path, .. }
        | Op::Append { path, .. }
        | Op::Delete { path }
        | Op::Mkdir { path }
        | Op::HopCreated { path, .. }
        | Op::HopChanged { path, .. } => r(path),
        Op::Move { from, to } | Op::Copy { from, to } => {
            r(from);
            r(to);
        }
        Op::Proc { cwd: Some(c), .. } => r(c),
        Op::Proc { .. } | Op::EnvSet { .. } | Op::EnvUnset { .. } | Op::Compensate { .. } => {}
    }
    for st in &mut e.before {
        remap_state(st, map);
    }
    if let Some(c) = &mut e.compensation {
        if let Some(d) = &mut c.cwd {
            r(d);
        }
    }
}

/// Does the file begin with a sealed object's magic?
fn starts_sealed(path: &Path) -> bool {
    use std::io::Read as _;
    let mut head = [0u8; 8];
    fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .map(|()| &head == super::seal::MAGIC)
        .unwrap_or(false)
}

/// A file's modification time as the journal records it: nanoseconds since
/// the epoch, or nothing when the platform does not say.
pub(crate) fn mtime_ns(meta: &fs::Metadata) -> Option<u64> {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as u64)
}

/// Put a modification time back on a restored file. Unix sets it through a
/// read-only handle; Windows needs write access to the attributes, so a
/// read-only file has its attribute lifted around the call.
pub(crate) fn set_mtime(path: &Path, ns: u64) -> Result<(), io::Error> {
    let when = std::time::UNIX_EPOCH + std::time::Duration::from_nanos(ns);
    #[cfg(not(windows))]
    {
        fs::File::open(path)?.set_modified(when)
    }
    #[cfg(windows)]
    {
        match fs::OpenOptions::new().write(true).open(path) {
            Ok(f) => f.set_modified(when),
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                let perms = fs::metadata(path)?.permissions();
                let mut writable = perms.clone();
                #[allow(clippy::permissions_set_readonly_false)]
                writable.set_readonly(false);
                fs::set_permissions(path, writable)?;
                let set = fs::OpenOptions::new()
                    .write(true)
                    .open(path)
                    .and_then(|f| f.set_modified(when));
                fs::set_permissions(path, perms)?;
                set
            }
            Err(e) => Err(e),
        }
    }
}

/// Flush one file to the disk itself. On macOS `fsync` stops at the drive's
/// cache; `F_FULLFSYNC` asks the drive to write it out, and falls back to
/// `fsync` on a filesystem that does not take it. Everywhere else
/// `sync_all` is the platform's full flush.
#[cfg_attr(windows, allow(dead_code))]
pub(crate) fn full_sync(f: &fs::File) -> Result<(), io::Error> {
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::io::AsRawFd;
        // SAFETY: fcntl on a file descriptor this handle owns.
        let rc = unsafe { libc::fcntl(f.as_raw_fd(), libc::F_FULLFSYNC) };
        if rc == 0 {
            return Ok(());
        }
        // `sync_all` is F_FULLFSYNC again on Apple targets; what a
        // filesystem that refuses it (SMB, NFS, FUSE) needs is fsync(2).
        let err = io::Error::last_os_error();
        match err.raw_os_error() {
            Some(libc::ENOTSUP) | Some(libc::ENOTTY) | Some(libc::EINVAL) => {
                // SAFETY: fsync on a file descriptor this handle owns.
                if unsafe { libc::fsync(f.as_raw_fd()) } == 0 {
                    Ok(())
                } else {
                    Err(io::Error::last_os_error())
                }
            }
            _ => Err(err),
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        f.sync_all()
    }
}

/// A step of a rollback, at which a test ends the process (`cuts`).
#[inline(always)]
fn step() {
    #[cfg(test)]
    cuts::step();
}

/// Append these bytes or none of them. A disk with no room takes a part, and
/// what is appended next must not follow half a line.
fn append_whole(f: &mut fs::File, bytes: &[u8]) -> io::Result<()> {
    step();
    let before = f.metadata()?.len();
    let written = f.write_all(bytes).and_then(|()| f.flush());
    if written.is_err() {
        let _ = f.set_len(before);
    }
    written
}

/// Flush a file's data for an append: `sync_data` everywhere `fsync` reaches
/// the disk, the full flush on macOS where it does not.
pub(crate) fn full_sync_data(f: &fs::File) -> Result<(), io::Error> {
    #[cfg(target_os = "macos")]
    {
        full_sync(f)
    }
    #[cfg(not(target_os = "macos"))]
    {
        f.sync_data()
    }
}

/// fsync a snapshot file so it is durable before the op it protects runs.
/// The copy carries the source's mode, so it may be read-only (a tin
/// object, a `.git/objects` entry): Unix flushes a read-only handle, while
/// Windows refuses to ("access is denied") and needs the read-only
/// attribute lifted around the flush.
pub(crate) fn sync_file(path: &Path) -> Result<(), io::Error> {
    #[cfg(not(windows))]
    {
        full_sync(&fs::File::open(path)?)
    }
    #[cfg(windows)]
    {
        match fs::OpenOptions::new().write(true).open(path) {
            Ok(f) => f.sync_all(),
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                let perms = fs::metadata(path)?.permissions();
                let mut writable = perms.clone();
                #[allow(clippy::permissions_set_readonly_false)]
                writable.set_readonly(false);
                fs::set_permissions(path, writable)?;
                let synced = fs::OpenOptions::new()
                    .write(true)
                    .open(path)
                    .and_then(|f| f.sync_all());
                fs::set_permissions(path, perms)?;
                synced
            }
            Err(e) => Err(e),
        }
    }
}

/// `sync_file` for many of them. One after the other, each file has the disk
/// write and confirm by itself: 2,000 small ones took 7 seconds on an NVMe
/// disk. So the system is told to begin with all of them, and then each is
/// waited for: 0.3 seconds. On macOS each goes to the drive by itself, and
/// the drive is asked once, at the end, to write out what it holds.
fn sync_files(files: &[PathBuf]) -> Result<(), io::Error> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if files.len() > 1 {
        use std::os::unix::io::AsRawFd;
        for path in files {
            let f = fs::File::open(path)?;
            // SAFETY: a call on a descriptor that this handle owns.
            #[cfg(target_os = "linux")]
            unsafe {
                // Best effort: what counts is the wait below.
                libc::sync_file_range(f.as_raw_fd(), 0, 0, libc::SYNC_FILE_RANGE_WRITE);
            }
            // SAFETY: a call on a descriptor that this handle owns.
            #[cfg(target_os = "macos")]
            if unsafe { libc::fsync(f.as_raw_fd()) } != 0 {
                return Err(io::Error::last_os_error());
            }
        }
        #[cfg(target_os = "macos")]
        return files.last().map_or(Ok(()), |last| sync_file(last));
    }
    files.iter().try_for_each(|path| sync_file(path))
}

/// `sync_dir` for the tin and the run records, which live outside this file.
pub(crate) fn sync_dir_pub(dir: &Path) -> Result<(), io::Error> {
    sync_dir(dir)
}

/// fsync a directory so newly created entries in it are durable. A no-op
/// where directories cannot be opened for syncing.
fn sync_dir(dir: &Path) -> Result<(), io::Error> {
    let dir = here_if_empty(dir);
    #[cfg(unix)]
    {
        match fs::File::open(dir) {
            Ok(f) => full_sync(&f),
            Err(e) if nothing_there(&e) => Ok(()),
            Err(e) => Err(e),
        }
    }
    #[cfg(windows)]
    {
        // A directory handle needs FILE_FLAG_BACKUP_SEMANTICS and write
        // access for FlushFileBuffers to flush its entries on NTFS. Where
        // the open is refused (a filesystem without it), the entry is left
        // to the filesystem's own journal, as it was before.
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        match fs::OpenOptions::new()
            .write(true)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(dir)
        {
            Ok(f) => match f.sync_all() {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == io::ErrorKind::PermissionDenied => Ok(()),
                Err(e) if e.raw_os_error() == Some(1) => Ok(()),
                Err(e) => Err(e),
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(_) => Ok(()),
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = dir;
        Ok(())
    }
}

pub fn sha256_file(path: &Path) -> Result<String, io::Error> {
    use sha2::{Digest, Sha256};
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    io::copy(&mut file, &mut hasher)?;
    Ok(hex::encode(hasher.finalize()))
}

#[cfg(test)]
mod cuts;

#[cfg(test)]
mod tests {
    use super::*;

    /// A native snapshot lives in the tin, so a test that records ops has a
    /// home of its own for as long as it runs; every test that names a home
    /// takes the same lock.
    struct ScratchHome {
        _lock: std::sync::MutexGuard<'static, ()>,
        _dir: tempfile::TempDir,
        old: Option<std::ffi::OsString>,
    }
    impl Drop for ScratchHome {
        fn drop(&mut self) {
            match self.old.take() {
                Some(v) => std::env::set_var("CIGSCRIPT_HOME", v),
                None => std::env::remove_var("CIGSCRIPT_HOME"),
            }
        }
    }
    fn scratch_home() -> ScratchHome {
        let lock = super::super::test_env_lock();
        let dir = tempfile::tempdir().unwrap();
        let old = std::env::var_os("CIGSCRIPT_HOME");
        std::env::set_var("CIGSCRIPT_HOME", dir.path().join("home"));
        ScratchHome {
            _lock: lock,
            _dir: dir,
            old,
        }
    }
    use std::collections::BTreeMap;

    #[test]
    fn a_new_runs_record_is_made_durable_by_its_first_burn_only() {
        let _home = scratch_home();
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let run_dir = root.join("run");
        fs::create_dir_all(&run_dir).unwrap();
        fs::write(run_dir.join("run.json"), "{}").unwrap();
        let f = root.join("f.txt");
        let mut j = Journal::open_new_run(run_dir.clone()).unwrap();
        assert!(!j.record_durable(), "nothing is flushed before a burn");
        assert!(j.wrote_nothing());
        j.record(
            1,
            Op::Write {
                path: f.clone(),
                sensitive: false,
            },
        )
        .unwrap();
        assert!(j.record_durable(), "the first burn flushes the record");
        assert!(!j.wrote_nothing());
        // A journal opened the old way, or loaded, is durable from the start.
        assert!(Journal::open(Some(root.join("other")))
            .unwrap()
            .record_durable());
        assert!(Journal::load(&run_dir).unwrap().record_durable());
    }

    #[test]
    fn a_new_run_whose_record_cannot_be_flushed_refuses_its_first_burn() {
        let _home = scratch_home();
        let tmp = tempfile::tempdir().unwrap();
        let run_dir = tmp.path().join("run");
        fs::create_dir_all(&run_dir).unwrap();
        // No run.json: the flush the first burn owes cannot be made, and
        // the burn is refused before its line, and so before its effect.
        let f = tmp.path().join("g.txt");
        let mut j = Journal::open_new_run(run_dir.clone()).unwrap();
        assert!(j
            .record(
                1,
                Op::Write {
                    path: f.clone(),
                    sensitive: false,
                },
            )
            .is_err());
        assert!(j.is_empty());
        assert!(!j.record_durable());
        assert_eq!(fs::read(run_dir.join("journal.jsonl")).unwrap().len(), 0);
    }

    /// A hop that says it only reads (`reads: true`) is not journaled
    /// before it runs: the pack is watched around it and what it changed is
    /// journaled after. The run's record is made durable before the watch
    /// and the child, with the hop's folder in the flush, so a power cut
    /// mid-hop never leaves the run reading as one that burned nothing.
    #[test]
    fn a_reads_hop_makes_the_record_durable_before_it_runs() {
        use super::super::{Kernel, Mode};
        let _home = scratch_home();
        let tmp = tempfile::tempdir().unwrap();
        let pack = tmp.path().join("pack");
        fs::create_dir_all(&pack).unwrap();
        let pack = pack.canonicalize().unwrap();
        let run_dir = tmp.path().join("20260101T000000-abcdef");
        fs::create_dir_all(&run_dir).unwrap();
        fs::write(run_dir.join("run.json"), "{}").unwrap();
        let mut k = Kernel::new_run(Mode::Run, run_dir.clone()).unwrap();
        k.set_pack(vec![pack.clone()]).unwrap();
        assert!(!k.journal().record_durable());
        let mark = k.mark();
        // What `proc.run(..., {reads: true})` does before the watch.
        k.before_unjournaled_hop().unwrap();
        assert!(k.journal().record_durable(), "durable before the hop runs");
        assert!(
            run_dir.join("hops").is_dir(),
            "the hop's folder is flushed with it"
        );
        let watch = k.pack_watch_begin(None, &[], &[], &[]).expect("watched");
        fs::write(pack.join("made-by-hop.txt"), "x").unwrap();
        // A power cut now, the record torn by hand: not "burned nothing".
        let e = io::Error::new(io::ErrorKind::InvalidData, "EOF while parsing");
        let shown =
            super::super::runs::RunRecord::unreadable("20260101T000000-abcdef", &run_dir, &e);
        assert_eq!(shown.status, "damaged");
        let writes = k.pack_watch_end(watch, Vec::new(), None, mark);
        assert_eq!(writes.created, vec![pack.join("made-by-hop.txt")]);
        assert_eq!(k.journal().len(), 1);
    }

    /// A refused flush before a `reads: true` hop leaves nothing of the hop
    /// behind: the hop never ran, and its folder would read as one whose
    /// hop started.
    #[test]
    fn a_refused_flush_before_a_reads_hop_leaves_no_hops_folder() {
        use super::super::{Kernel, Mode};
        let _home = scratch_home();
        let tmp = tempfile::tempdir().unwrap();
        let run_dir = tmp.path().join("20260101T000000-abcdef");
        fs::create_dir_all(&run_dir).unwrap();
        // No run.json: the flush the hop owes cannot be made.
        let mut k = Kernel::new_run(Mode::Run, run_dir.clone()).unwrap();
        assert!(k.before_unjournaled_hop().is_err());
        assert!(!run_dir.join("hops").exists());
        assert!(super::super::runs::changed_nothing_on_disk(&run_dir));
        // A folder that was there before the call is not taken away.
        fs::create_dir_all(run_dir.join("hops")).unwrap();
        assert!(k.before_unjournaled_hop().is_err());
        assert!(run_dir.join("hops").is_dir());
    }

    /// A run id that names a folder whose journal already has lines (an id
    /// that came round again) is still a new run: its record, saved
    /// without a flush, is flushed by its first burn.
    #[test]
    fn a_new_run_over_a_folder_with_journal_lines_is_made_durable_by_its_first_burn() {
        let _home = scratch_home();
        let tmp = tempfile::tempdir().unwrap();
        let run_dir = tmp.path().join("run");
        fs::create_dir_all(&run_dir).unwrap();
        fs::write(run_dir.join("run.json"), "{}").unwrap();
        {
            let mut j = Journal::open(Some(run_dir.clone())).unwrap();
            j.record(
                1,
                Op::Write {
                    path: tmp.path().join("a.txt"),
                    sensitive: false,
                },
            )
            .unwrap();
        }
        let mut j = Journal::open_new_run(run_dir.clone()).unwrap();
        assert!(!j.record_durable(), "the fresh record is not flushed yet");
        j.record(
            2,
            Op::Write {
                path: tmp.path().join("b.txt"),
                sensitive: false,
            },
        )
        .unwrap();
        assert!(j.record_durable());
    }

    #[test]
    fn restored_markers_are_written_newest_first() {
        let _home = scratch_home();
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let run_dir = root.join("run");
        let f = root.join("f.txt");
        fs::write(&f, "v0").unwrap();
        let mut j = Journal::open(Some(run_dir.clone())).unwrap();
        for (seq, next) in [(1, "v1"), (2, "v2")] {
            j.record(
                seq,
                Op::Write {
                    path: f.clone(),
                    sensitive: false,
                },
            )
            .unwrap();
            fs::write(&f, next).unwrap();
        }
        let mut loaded = Journal::load(&run_dir).unwrap();
        let report = loaded.rollback();
        assert!(report.clean(), "{report:?}");
        assert_eq!(fs::read_to_string(&f).unwrap(), "v0");
        // The markers come in the order the restores ran, newest first, so
        // a crash that keeps only a prefix never marks the older entry
        // alone (a re-run would then leave the file at v1).
        let text = fs::read_to_string(run_dir.join("journal.jsonl")).unwrap();
        let marked: Vec<u64> = text
            .lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .filter(|v| v["restored"] == true)
            .filter_map(|v| v["seq"].as_u64())
            .collect();
        assert_eq!(marked, vec![2, 1], "{text}");
    }

    /// An undo block's own op, and one with so many lists in one another as its state.
    fn undo_block() -> Op {
        Op::Compensate {
            line: 1,
            label: None,
        }
    }

    fn with_state(levels: usize) -> Compensation {
        let mut v = crate::value::Value::Int(7);
        for _ in 0..levels {
            v = crate::value::Value::list(vec![v]);
        }
        let kept = crate::stdlib::json::keep(&v, Default::default()).unwrap();
        Compensation {
            source: "exhale s".into(),
            state_name: Some("s".into()),
            state: kept.0,
            state_rows: kept.1,
            line: 1,
            label: None,
            command: None,
            cwd: None,
        }
    }

    /// `test` with the stack that a run has: a test has 2 MB, and a line that nests a
    /// thousand levels is read by a function that calls itself.
    fn as_a_run(test: impl FnOnce() + Send + 'static) {
        let thread = std::thread::Builder::new().stack_size(256 << 20);
        if let Err(panic) = thread.spawn(test).unwrap().join() {
            std::panic::resume_unwind(panic);
        }
    }

    /// The journal of a run that wrote `a.txt` to `f.txt`, each `old` before, with an undo
    /// block behind the first.
    fn some_writes(root: &Path, files: usize, state: Option<usize>) -> String {
        let run_dir = root.join("run");
        let mut journal = Journal::open(Some(run_dir.clone())).unwrap();
        let mut seq = 0;
        for name in ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt", "f.txt"]
            .iter()
            .take(files)
        {
            let path = root.join(name);
            fs::write(&path, "old").unwrap();
            seq += 1;
            let op = Op::Write {
                path: path.clone(),
                sensitive: false,
            };
            journal.record(seq, op).unwrap();
            fs::write(&path, "new").unwrap();
            if let (1, Some(levels)) = (seq, state) {
                seq += 1;
                let own = Some(with_state(levels));
                journal.record_with(seq, undo_block(), own, false).unwrap();
            }
        }
        drop(journal);
        fs::read_to_string(run_dir.join("journal.jsonl")).unwrap()
    }

    #[test]
    fn a_number_that_this_cig_does_not_know_is_refused_by_name() {
        let _home = scratch_home();
        let tmp = tempfile::tempdir().unwrap();
        let run_dir = tmp.path().join("run");
        let text = some_writes(tmp.path(), 1, None);
        let (first, rest) = text.split_once('\n').unwrap();
        let newer = first.replace("\"format\":3", "\"format\":4");
        // In front the 4 is another cig's; further down it is this one's, and 5 is not.
        for (text, most) in [
            (format!("{newer}\n{rest}"), Some(3)),
            (format!("{first}\n{{\"format\":4}}\n{rest}"), None),
            (format!("{first}\n{{\"format\":5}}\n{rest}"), Some(4)),
        ] {
            fs::write(run_dir.join("journal.jsonl"), text).unwrap();
            let said = Journal::load(&run_dir).err().map(|e| e.to_string());
            let up_to = most.map(|n| format!("reads up to format {n} "));
            assert_eq!(said.is_some(), most.is_some(), "{said:?}");
            assert!(up_to.is_none_or(|n| said.unwrap().contains(&n)));
        }
    }

    #[test]
    fn a_state_that_an_older_cig_wrote_costs_no_more_than_its_own_undo() {
        as_a_run(|| {
            // One more than there may be in a state map: this state is a list itself.
            let most = OLD_LEVELS + 1;
            for levels in [120, 126, most, most + 1, 5_000] {
                let _home = scratch_home();
                let tmp = tempfile::tempdir().unwrap();
                let run_dir = tmp.path().join("run");
                let text = some_writes(tmp.path(), 2, Some(1));
                let deep = format!("{}7{}", "[".repeat(levels), "]".repeat(levels));
                let older = text.replace("\"state\":[7]", &format!("\"state\":{deep}"));
                assert_ne!(older, text);
                let (older, _) = rechain(&older, journal_key().as_ref());
                assert!(older.contains(&deep), "its state is as it was");
                fs::write(run_dir.join("journal.jsonl"), &older).unwrap();
                let mut loaded = Journal::load(&run_dir).unwrap();
                assert!(loaded.chain().broken_at.is_none() && !loaded.truncated());
                let mut ran = Vec::new();
                let report = loaded.rollback_with(&mut |own| {
                    let state = crate::stdlib::json::kept(&own.state, &own.state_rows);
                    let state = state.ok_or("the state can't be read")?;
                    ran.push((own.source.clone(), state.repr().len()));
                    Ok(())
                });
                for name in ["a.txt", "b.txt"] {
                    let now = fs::read_to_string(tmp.path().join(name)).unwrap();
                    assert_eq!(now, "old", "{levels} levels: {report:?}");
                }
                assert_eq!(report.clean(), levels <= most, "{levels}: {report:?}");
                assert_eq!(ran.len(), usize::from(levels <= most));
                assert!(ran.iter().all(|(source, _)| source == "exhale s"));
            }
        });
    }

    #[test]
    fn what_a_crash_left_of_a_line_goes_before_the_next_is_written() {
        let line_at = |text: &str, n: usize| -> usize {
            let lines = text.split_inclusive('\n').take(n);
            lines.map(str::len).sum()
        };
        let parts = [0, 1, 2, 3, 40, 80, 99, 100];
        for (part, by_an_older_cig) in parts.into_iter().flat_map(|p| [(p, false), (p, true)]) {
            let _home = scratch_home();
            let tmp = tempfile::tempdir().unwrap();
            let run_dir = tmp.path().join("run");
            let journal = run_dir.join("journal.jsonl");
            let text = some_writes(tmp.path(), 3, None);
            assert_eq!(text.lines().count(), 4, "{text}");
            // The third write's line came as far as this, and the write itself never was.
            let (start, whole) = (line_at(&text, 3), text.len() - 1);
            let cut = start + (whole - start) * part / 100;
            fs::write(tmp.path().join("c.txt"), "old").unwrap();
            fs::write(&journal, &text[..cut]).unwrap();
            let mut loaded = Journal::load(&run_dir).unwrap();
            let is_torn = (1..100).contains(&part);
            assert_eq!(loaded.truncated(), is_torn, "{part}%");
            let left = if part == 100 { 3 } else { 2 };
            assert_eq!(loaded.entries().len(), left);
            // Cigs up to 1.26.0 wrote no line before they put anything back.
            loaded.begun.before = by_an_older_cig;
            assert!(loaded.rollback().clean());
            drop(loaded);
            let after = fs::read_to_string(&journal).unwrap();
            // Again, and once more after it was signed anew: every line is whole.
            let anew = rechain(&after, journal_key().as_ref()).0;
            for text in [&after, &anew] {
                fs::write(&journal, text).unwrap();
                let again = Journal::load(&run_dir).unwrap();
                assert!(!again.truncated() && again.chain().broken_at.is_none());
                assert!(again.entries().iter().all(|e| e.restored), "{part}%");
            }
            if part == 0 || !by_an_older_cig {
                continue;
            }
            // Cigs up to 1.26.0 wrote the first marker behind what was left, or right
            // behind the whole line that lost its end.
            let good = if is_torn { start } else { cut + 1 };
            let (good, markers) = after.split_at(good);
            let glued = match is_torn {
                true => format!("{good}{}{markers}", &text[start..cut]),
                false => format!("{}{markers}", good.trim_end()),
            };
            let anew = rechain(&glued, journal_key().as_ref()).0;
            assert_eq!(anew.len() < glued.len(), is_torn, "what was left is gone");
            for text in [&glued, &anew] {
                fs::write(&journal, text).unwrap();
                let again = Journal::load(&run_dir).unwrap();
                assert!(!again.truncated() && again.chain().broken_at.is_none());
                assert_eq!(again.entries().len(), left);
                assert!(again.entries().iter().all(|e| e.restored), "{part}%");
            }
            // Anything else behind it is no line of ours.
            let other = glued.replace("\"prev\":\"", "\"prev\":\"0");
            fs::write(&journal, other).unwrap();
            let other = Journal::load(&run_dir);
            assert!(other.map_or(true, |j| j.chain().other_key), "{part}%");
        }
    }

    #[test]
    fn a_line_is_read_from_as_deep_as_an_older_cig_wrote_it() {
        let line = |levels: usize| {
            let (open, close) = ("[".repeat(levels - 1), "]".repeat(levels - 1));
            format!(r#"{{"text":"[[{{\"","state":{open}7{close}}}"#)
        };
        as_a_run(move || {
            for deep in [2, 126, 127, 128, 129, 500, OLD_LEVELS + AROUND] {
                assert_eq!(levels(&line(deep)), deep);
                let v = line_json(&line(deep)).expect("read");
                assert_eq!(v["text"], "[[{\"");
            }
            // Deeper only where the state of an undo block is, and that isn't one.
            assert!(line_json(&line(OLD_LEVELS + AROUND + 1)).is_err());
            // A line that was cut off is damaged, however deep it was.
            for deep in [3, 200, 2_000] {
                let whole = line(deep);
                assert!(line_json(&whole[..whole.len() - 1]).is_err());
                assert!(line_json(&format!("{whole}]")).is_err());
            }
        });
    }

    #[test]
    fn a_journal_says_a_newer_format_before_a_state_that_needs_it() {
        let _home = scratch_home();
        let tmp = tempfile::tempdir().unwrap();
        let op = undo_block();
        let numbers = |text: &str| -> Vec<u64> {
            let lines = text.lines().map(|l| line_json(l).unwrap());
            lines.filter_map(|v| v["format"].as_u64()).collect()
        };
        for (n, levels) in [vec![3, 90], vec![3, 200, 4, 300]].into_iter().enumerate() {
            let run_dir = tmp.path().join(format!("run-{n}"));
            let mut journal = Journal::open(Some(run_dir.clone())).unwrap();
            for (seq, levels) in (1..).zip(&levels) {
                let own = Some(with_state(*levels));
                journal.record_with(seq, op.clone(), own, false).unwrap();
            }
            drop(journal);
            let text = fs::read_to_string(run_dir.join("journal.jsonl")).unwrap();
            // Once, and in front of the first one that is too deep for a tree.
            let want = [
                vec![u64::from(JOURNAL_FORMAT)],
                vec![3, u64::from(ROWS_FORMAT)],
            ];
            assert_eq!(numbers(&text), want[n], "{text}");
            assert!(n == 0 || text.lines().nth(2).unwrap().contains("\"format\":4"));
            // An older cig that lost the number finds no source to run with no state.
            let lines = text.lines().map(|l| line_json(l).unwrap());
            for own in lines.filter_map(|v| v.get("compensation").cloned()) {
                let (rows, names) = (own.get("state_rows"), [own.get("source"), own.get(SOURCE)]);
                assert_eq!(names.map(|n| n.is_some()), [rows.is_none(), rows.is_some()]);
            }
            let loaded = Journal::load(&run_dir).unwrap();
            assert_eq!(
                (loaded.format(), loaded.says_rows),
                (JOURNAL_FORMAT, n == 1)
            );
            assert!(loaded.chain().broken_at.is_none() && !loaded.chain().unverified);
            assert_eq!(loaded.entries().len(), levels.len());
            for (e, levels) in loaded.entries().iter().zip(&levels) {
                let own = e.compensation.as_ref().expect("its state");
                assert_eq!(own.source, "exhale s");
                let state = crate::stdlib::json::kept(&own.state, &own.state_rows).unwrap();
                let line = crate::stdlib::json::line_of(&state).unwrap();
                assert_eq!(line.len(), 2 * levels + 1, "{line}");
            }
            // Chained anew, it says the same of itself, and the chain holds.
            for key in [journal_key(), None] {
                let (again, _) = rechain(&text, key.as_ref());
                let header = if key.is_some() { 3 } else { 2 };
                let mut want = want[n].clone();
                want[0] = header;
                assert_eq!(numbers(&again), want);
                fs::write(run_dir.join("journal.jsonl"), &again).unwrap();
                let loaded = Journal::load(&run_dir).unwrap();
                assert!(loaded.chain().broken_at.is_none(), "{again}");
                assert_eq!(u64::from(loaded.format()), header);
                assert_eq!(loaded.entries().len(), levels.len());
            }
        }
    }

    #[test]
    fn write_delete_move_roll_back() {
        let _home = scratch_home();
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let run_dir = root.join("run");
        let a = root.join("a.txt");
        let b = root.join("b.txt");
        let c = root.join("c.txt");
        fs::write(&a, "original").unwrap();
        fs::write(&b, "to be deleted").unwrap();

        let mut j = Journal::open(Some(run_dir.clone())).unwrap();
        j.record(
            1,
            Op::Write {
                path: a.clone(),
                sensitive: false,
            },
        )
        .unwrap();
        fs::write(&a, "changed").unwrap();
        j.record(2, Op::Delete { path: b.clone() }).unwrap();
        fs::remove_file(&b).unwrap();
        j.record(
            3,
            Op::Move {
                from: a.clone(),
                to: c.clone(),
            },
        )
        .unwrap();
        fs::rename(&a, &c).unwrap();
        j.record(
            4,
            Op::Write {
                path: root.join("new.txt"),
                sensitive: false,
            },
        )
        .unwrap();
        fs::write(root.join("new.txt"), "brand new").unwrap();
        j.record(
            5,
            Op::Proc {
                cmd: "true".into(),
                args: vec![],
                cwd: None,
                touches: Vec::new(),
                touches_sealed: Vec::new(),
                skip: Vec::new(),
                boxed: false,
                box_terms: Vec::new(),
            },
        )
        .unwrap();

        assert!(!a.exists() && c.exists() && !b.exists());

        // Reload from disk to prove the journal round-trips.
        let mut loaded = Journal::load(&run_dir).unwrap();
        assert_eq!(loaded.len(), 5);
        assert!(loaded.verify().is_empty());
        let report = loaded.rollback();
        assert!(report.clean(), "{report:?}");
        assert_eq!(report.irreversible.len(), 1);
        assert_eq!(fs::read_to_string(&a).unwrap(), "original");
        assert_eq!(fs::read_to_string(&b).unwrap(), "to be deleted");
        assert!(!c.exists());
        assert!(!root.join("new.txt").exists());
    }

    #[test]
    fn directory_delete_rolls_back() {
        let _home = scratch_home();
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let d = root.join("dir");
        fs::create_dir_all(d.join("nested")).unwrap();
        fs::write(d.join("nested/f.txt"), "deep").unwrap();
        let mut j = Journal::open(Some(root.join("run"))).unwrap();
        j.record(1, Op::Delete { path: d.clone() }).unwrap();
        fs::remove_dir_all(&d).unwrap();
        let report = j.rollback();
        assert!(report.clean(), "{report:?}");
        assert_eq!(fs::read_to_string(d.join("nested/f.txt")).unwrap(), "deep");
    }

    #[cfg(unix)]
    #[test]
    fn symlink_restore_is_a_symlink() {
        let _home = scratch_home();
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(root.join("target.txt"), "t").unwrap();
        let live = root.join("live.lnk");
        let dangling = root.join("dangling.lnk");
        std::os::unix::fs::symlink("target.txt", &live).unwrap();
        std::os::unix::fs::symlink("nowhere/at/all", &dangling).unwrap();
        let mut j = Journal::open(Some(root.join("run"))).unwrap();
        j.record(1, Op::Delete { path: live.clone() }).unwrap();
        fs::remove_file(&live).unwrap();
        j.record(
            2,
            Op::Delete {
                path: dangling.clone(),
            },
        )
        .unwrap();
        fs::remove_file(&dangling).unwrap();
        // Overwriting a link with a file, then rolling back, gives the link back.
        j.record(
            3,
            Op::Write {
                path: root.join("target.txt"),
                sensitive: false,
            },
        )
        .unwrap();
        fs::write(root.join("target.txt"), "changed").unwrap();
        assert!(j.verify().is_empty());
        let report = j.rollback();
        assert!(report.clean(), "{report:?}");
        assert!(fs::symlink_metadata(&live)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(fs::read_link(&live).unwrap(), PathBuf::from("target.txt"));
        assert!(fs::symlink_metadata(&dangling)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(
            fs::read_link(&dangling).unwrap(),
            PathBuf::from("nowhere/at/all")
        );
        assert_eq!(fs::read_to_string(root.join("target.txt")).unwrap(), "t");
    }

    #[test]
    fn changed_since_sees_edits_after_the_run() {
        let _home = scratch_home();
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let run_dir = root.join("run");
        fs::write(root.join("f.txt"), "one").unwrap();
        let mut j = Journal::open(Some(run_dir.clone())).unwrap();
        j.record(
            1,
            Op::Write {
                path: root.join("f.txt"),
                sensitive: false,
            },
        )
        .unwrap();
        fs::write(root.join("f.txt"), "two").unwrap();
        j.record(
            2,
            Op::Write {
                path: root.join("g.txt"),
                sensitive: false,
            },
        )
        .unwrap();
        fs::write(root.join("g.txt"), "new").unwrap();
        j.write_after_state().unwrap();
        let loaded = Journal::load(&run_dir).unwrap();
        let c = loaded.changed_since();
        assert!(c.known && c.changes.is_empty(), "{c:?}");
        fs::write(root.join("f.txt"), "three").unwrap();
        fs::remove_file(root.join("g.txt")).unwrap();
        let c = loaded.changed_since();
        assert_eq!(c.changes.len(), 2, "{c:?}");
        assert!(matches!(c.changes[1].now, PathState::Absent));
        // A run without after.json knows nothing, and says so.
        fs::remove_file(run_dir.join("after.json")).unwrap();
        assert!(!loaded.changed_since().known);
    }

    #[test]
    fn verify_refuses_before_a_partial_restore() {
        let _home = scratch_home();
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let run_dir = root.join("run");
        fs::write(root.join("m1.txt"), "old1").unwrap();
        fs::write(root.join("m2.txt"), "old2").unwrap();
        let mut j = Journal::open(Some(run_dir.clone())).unwrap();
        j.record(
            1,
            Op::Write {
                path: root.join("m1.txt"),
                sensitive: false,
            },
        )
        .unwrap();
        fs::write(root.join("m1.txt"), "one").unwrap();
        j.record(
            2,
            Op::Write {
                path: root.join("m2.txt"),
                sensitive: false,
            },
        )
        .unwrap();
        fs::write(root.join("m2.txt"), "two").unwrap();
        // Lose the second snapshot: the last record of the run's pack (a
        // small before-state is a record there), as a cut write leaves it.
        let loaded = Journal::load(&run_dir).unwrap();
        for e in loaded.entries().iter().filter(|e| e.seq == 2) {
            for b in &e.before {
                if let Before::File { snapshot, .. } = &b.before {
                    assert!(super::super::tin::is_packed(snapshot), "{snapshot:?}");
                    let len = fs::metadata(snapshot).unwrap().len();
                    let cut = (super::super::tinpack::HEAD + "old2".len()) as u64;
                    fs::OpenOptions::new()
                        .write(true)
                        .open(snapshot)
                        .unwrap()
                        .set_len(len - cut)
                        .unwrap();
                }
            }
        }
        let problems = loaded.verify();
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("snapshot missing for"), "{problems:?}");
        // Nothing was touched by verifying.
        assert_eq!(fs::read_to_string(root.join("m1.txt")).unwrap(), "one");
    }

    // ----- the property test: random ops over random trees ------------------

    /// A tiny deterministic PRNG so the test needs no dependency and every
    /// failure is reproducible from its seed.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }
        fn chance(&mut self, one_in: usize) -> bool {
            self.below(one_in) == 0
        }
    }

    /// Byte-for-byte fingerprint of a tree: kind, mode, content or link target.
    fn fingerprint(root: &Path) -> BTreeMap<PathBuf, String> {
        let mut out = BTreeMap::new();
        for entry in walkdir::WalkDir::new(root)
            .min_depth(1)
            .follow_links(false)
            .sort_by_file_name()
        {
            let entry = entry.unwrap();
            let rel = entry.path().strip_prefix(root).unwrap().to_path_buf();
            let meta = fs::symlink_metadata(entry.path()).unwrap();
            let desc = if meta.file_type().is_symlink() {
                format!("link -> {}", fs::read_link(entry.path()).unwrap().display())
            } else if meta.is_dir() {
                "dir".to_string()
            } else {
                #[cfg(unix)]
                let mode = {
                    use std::os::unix::fs::PermissionsExt;
                    meta.permissions().mode() & 0o777
                };
                #[cfg(not(unix))]
                let mode = 0;
                format!("file mode={mode:o} {}", sha256_file(entry.path()).unwrap())
            };
            out.insert(rel, desc);
        }
        out
    }

    fn random_tree(rng: &mut Rng, root: &Path) -> Vec<PathBuf> {
        let mut files = Vec::new();
        let dirs = ["", "a", "a/b", "c"];
        for d in dirs {
            fs::create_dir_all(root.join(d)).unwrap();
        }
        for i in 0..(2 + rng.below(6)) {
            let d = dirs[rng.below(dirs.len())];
            let p = root.join(d).join(format!("f{i}.txt"));
            fs::write(&p, format!("content {i} {}", rng.next())).unwrap();
            #[cfg(unix)]
            if rng.chance(3) {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).unwrap();
            }
            files.push(p);
        }
        #[cfg(unix)]
        for i in 0..rng.below(3) {
            let l = root.join(format!("l{i}.lnk"));
            let target = match rng.below(3) {
                0 if !files.is_empty() => files[rng.below(files.len())]
                    .file_name()
                    .unwrap()
                    .to_os_string(),
                1 => format!("ghost{i}.txt").into(), // dangling, but a write lands
                _ => "missing/target".into(),        // dangling, nowhere to land
            };
            std::os::unix::fs::symlink(target, &l).unwrap();
            files.push(l);
        }
        files
    }

    /// Would `fs::write` succeed here? A regular file, an absent path whose
    /// parent exists, or a link whose (possibly absent) target has a parent.
    fn can_receive_bytes(path: &Path) -> bool {
        match fs::metadata(path) {
            Ok(m) => m.is_file(),
            Err(_) => {
                let landing = resolve_symlink_chain(path);
                landing.parent().map(|d| d.is_dir()).unwrap_or(false)
            }
        }
    }

    fn apply(op: &Op) -> io::Result<()> {
        match op {
            Op::Write { path, .. } => {
                if let Some(p) = path.parent() {
                    fs::create_dir_all(p)?;
                }
                fs::write(path, "written")
            }
            Op::Append { path, .. } => {
                let mut f = fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(path)?;
                f.write_all(b"+appended")
            }
            Op::Delete { path } => remove_any(path),
            Op::Move { from, to } => {
                if let Some(p) = to.parent() {
                    fs::create_dir_all(p)?;
                }
                remove_any(to)?;
                fs::rename(from, to)
            }
            Op::Copy { from, to } => {
                if let Some(p) = to.parent() {
                    fs::create_dir_all(p)?;
                }
                if fs::metadata(from)?.is_dir() {
                    copy_tree(from, to)
                } else {
                    fs::copy(from, to).map(|_| ())
                }
            }
            Op::Mkdir { path } => fs::create_dir_all(path),
            _ => Ok(()),
        }
    }

    #[test]
    fn rollback_property_over_random_trees() {
        let _home = scratch_home();
        for seed in 1..=60u64 {
            let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().join("tree");
            fs::create_dir_all(&root).unwrap();
            let mut paths = random_tree(&mut rng, &root);
            let before = fingerprint(&root);
            let run_dir = tmp.path().join("run");
            let mut j = Journal::open(Some(run_dir.clone())).unwrap();
            let steps = 1 + rng.below(8);
            for seq in 1..=steps as u64 {
                let fresh = root.join(format!("n{}.txt", rng.next() % 1000));
                let pick =
                    |rng: &mut Rng, paths: &Vec<PathBuf>| paths[rng.below(paths.len())].clone();
                let op = match rng.below(7) {
                    0 => Op::Write {
                        path: pick(&mut rng, &paths),
                        sensitive: false,
                    },
                    1 => Op::Write {
                        path: fresh.clone(),
                        sensitive: false,
                    },
                    2 => Op::Append {
                        path: pick(&mut rng, &paths),
                        sensitive: false,
                    },
                    3 => Op::Delete {
                        path: pick(&mut rng, &paths),
                    },
                    4 => Op::Move {
                        from: pick(&mut rng, &paths),
                        to: if rng.chance(2) {
                            fresh.clone()
                        } else {
                            pick(&mut rng, &paths)
                        },
                    },
                    5 => Op::Copy {
                        from: pick(&mut rng, &paths),
                        to: fresh.clone(),
                    },
                    _ => Op::Mkdir {
                        path: root.join(format!("d{}/deep", rng.next() % 100)),
                    },
                };
                // Ops the interpreter itself would refuse before journaling
                // (a missing source, a write that cannot land) are skipped.
                let source_ok = match &op {
                    Op::Delete { path } => fs::symlink_metadata(path).is_ok(),
                    Op::Write { path, .. } => can_receive_bytes(path),
                    Op::Append { path, .. } => {
                        fs::metadata(path).map(|m| m.is_file()).unwrap_or(false)
                    }
                    Op::Move { from, to } => fs::symlink_metadata(from).is_ok() && from != to,
                    Op::Copy { from, .. } => {
                        fs::metadata(from).map(|m| m.is_file()).unwrap_or(false)
                    }
                    _ => true,
                };
                if !source_ok {
                    continue;
                }
                j.record(seq, op.clone())
                    .unwrap_or_else(|e| panic!("seed {seed} seq {seq} record {op:?}: {e}"));
                apply(&op).unwrap_or_else(|e| panic!("seed {seed} seq {seq} apply {op:?}: {e}"));
                if let Op::Write { path, .. }
                | Op::Copy { to: path, .. }
                | Op::Move { to: path, .. } = &op
                {
                    if !paths.contains(path) {
                        paths.push(path.clone());
                    }
                }
            }
            let mut loaded = Journal::load(&run_dir).unwrap();
            assert!(
                loaded.verify().is_empty(),
                "seed {seed}: {:?}",
                loaded.verify()
            );
            let report = loaded.rollback();
            assert!(report.clean(), "seed {seed}: {report:?}");
            let after = fingerprint(&root);
            assert_eq!(before, after, "seed {seed}: tree differs after rollback");
        }
    }
}
