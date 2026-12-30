// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! A script's last good run, found by the script's hash (#299).
//!
//! `$CIGSCRIPT_HOME/runs-good/<first two characters>/<script sha256>` is one
//! small file a script: when its newest run that went through started, and
//! that run's id. No file means no run of the script went through. A start
//! opens the one file of its script, so the look costs the same however
//! many runs and however many scripts the home has seen.
//!
//! `runs-good/mark` says how much of the run index those files account
//! for: the index's length, its last bytes, which file it was and when it
//! was last written, and the runs folder's stamp then, with the ids
//! flagged as holding box layers. Lines an older cig appends past the mark
//! are folded in by whoever reads or appends next. The mark also names the
//! runs folder it was written beside, so a mark that was copied with its
//! home (`cp -r`, a restore, a sync) is known for one: what a copy changes
//! (inodes, times) is then not held against it, and what a copy keeps
//! (lengths, bytes, the count of run folders) is.
//!
//! Both kinds of file are written in place, in one write, and never
//! renamed: a run adds no name to a folder for them after a script's
//! first. Neither is ever flushed. A reader takes a file's first line (the
//! mark's is held to a checksum on its second), so what a longer file
//! left behind it is never read. A file is opened as a plain file and as
//! nothing else: a link in its place is refused and a pipe is not waited
//! on, for reading and for writing.
//!
//! **What a power cut can do, and the boot rule.** The system writes
//! these files back when it likes, so after a power cut the mark on the
//! disk can account for a line whose script file is not on the disk: the
//! file then names the run before, and nothing in it says so. A mark is
//! therefore believed in full only in the boot it was written in. A mark
//! whose file is older than this boot does not cover the index's last
//! 64 KiB ([`UNSETTLED`]): those lines are read again as if they were past
//! the mark, by the start that meets it and by the next writer, which
//! folds them into the files and writes the mark anew. What that leaves
//! is written in `docs/BURN.md`.
//!
//! **Formats.** A mark with another format number is not read, and is
//! then written over by this cig. So a later format of the mark or of a
//! script's file takes a new file name (or a new folder), never a new
//! number under the names used here: this cig is the older cig of later
//! homes.
//!
//! Everything here is a cache of `runs-index.jsonl`, which is a cache of
//! the run folders. Removing `runs-good` is safe when the whole folder
//! goes, and it is then made again from the index; removing one file or
//! one folder inside it is not, because a script with no file reads as a
//! script that never went through. This module reads and writes the
//! files; the index's lock, and when each is written, are `runs_index`'s.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use super::runs::home_dir;

/// The folder of the per-script files and the mark.
pub fn dir() -> PathBuf {
    home_dir().join("runs-good")
}

/// The mark's file.
pub(crate) fn mark_path() -> PathBuf {
    dir().join("mark")
}

/// How many of the index's last bytes a mark keeps.
pub(crate) const MARK_TAIL: usize = 64;

/// How much of the index's end a mark from before this boot does not
/// cover: what a home appends in the time the system may hold a written
/// file back (about 58 runs).
pub(crate) const UNSETTLED: u64 = 64 * 1024;

/// The folder a `runs-good` that could not be written is moved to, once.
pub(crate) fn aside_path() -> PathBuf {
    home_dir().join("runs-good.aside")
}

/// Left where `runs-good` can be neither written nor replaced: starts
/// then answer from the index's text and try no repair.
fn refused_path() -> PathBuf {
    home_dir().join("runs-good.refused")
}

/// `runs-good` could be neither written nor replaced, and was said so.
pub(crate) fn refused() -> bool {
    refused_path().exists()
}

/// Say that `runs-good` can be neither written nor replaced. Best effort.
pub(crate) fn refuse() {
    let _ = fs::write(refused_path(), b"");
}

/// Take back [`refuse`]: the store is about to be made again on purpose.
pub(crate) fn allow() {
    let _ = fs::remove_file(refused_path());
}

/// Move `runs-good` aside whole, so that it can be made again by this
/// user. The folder's parent is the cig home, which this user owns, so
/// the move needs nothing of what is inside. Once: where a folder set
/// aside earlier is still there, this fails.
pub(crate) fn set_aside() -> io::Result<()> {
    if aside_path().exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "a runs-good set aside earlier is still there",
        ));
    }
    match fs::rename(dir(), aside_path()) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Is this the kind of failure that making the store again can mend? No
/// room is not: the files are right as far as the mark says, and the
/// next writer tries again.
pub(crate) fn mends(e: &io::Error) -> bool {
    !matches!(
        e.kind(),
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded
    )
}

/// When this boot began, in nanoseconds since the epoch: the wall clock
/// less the time since boot, sleep included. `None` where cig knows no
/// clock that counts from the boot: a mark is then believed whatever its
/// age, and the index's lines are flushed (`runs_index`).
pub(crate) fn boot_ns() -> Option<u64> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    u64::try_from(now.as_nanos())
        .ok()?
        .checked_sub(since_boot_ns()?)
}

/// How long the machine has been up, sleep included, in nanoseconds. Read
/// without a system call on Linux and Windows. What Apple calls the
/// monotonic clock is the wall clock less the time of the boot.
#[cfg(any(target_os = "linux", target_vendor = "apple"))]
fn since_boot_ns() -> Option<u64> {
    #[cfg(target_os = "linux")]
    const UP: libc::clockid_t = libc::CLOCK_BOOTTIME;
    #[cfg(not(target_os = "linux"))]
    const UP: libc::clockid_t = libc::CLOCK_MONOTONIC;
    // SAFETY: `clock_gettime` fills the timespec it is handed.
    let mut t: libc::timespec = unsafe { std::mem::zeroed() };
    if unsafe { libc::clock_gettime(UP, &mut t) } != 0 {
        return None;
    }
    u64::try_from(t.tv_sec)
        .ok()?
        .checked_mul(1_000_000_000)?
        .checked_add(u64::try_from(t.tv_nsec).ok()?)
}

#[cfg(windows)]
fn since_boot_ns() -> Option<u64> {
    // SAFETY: it takes nothing and only reads a count of the system's.
    let ms = unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() };
    ms.checked_mul(1_000_000)
}

#[cfg(not(any(target_os = "linux", target_vendor = "apple", windows)))]
fn since_boot_ns() -> Option<u64> {
    None
}

/// Is a line that a power cut took from the end of the index found again?
/// Where the boot can be told, the first look after it reads the index's
/// last lines and the records of the runs they call running
/// (`runs_index`); nothing of the index has to be flushed for that.
pub(crate) fn finds_lost_lines() -> bool {
    boot_ns().is_some()
}

/// A script's newest good run: when it started, and its id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Best {
    pub started: String,
    pub id: String,
}

impl Best {
    /// Newest is greatest: by start time, then by id.
    fn rank(&self) -> (&str, &str) {
        (&self.started, &self.id)
    }

    pub(crate) fn newer_than(&self, other: &Best) -> bool {
        self.rank() > other.rank()
    }
}

/// What a script's file says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Entry {
    /// No file: no run of the script went through.
    None,
    Is(Best),
    /// A file that cannot be read, or a script whose hash cannot name a
    /// file: the index has to be asked.
    Unreadable,
}

/// A name that is one path component and nothing else. Ids and hashes come
/// from files in the home, and become file names here.
pub(crate) fn plain_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'T')
}

/// The file of the script whose hash is `script`, when it is one: 64
/// lowercase hex digits, as every record cig writes has it. Nothing else
/// names a file (a record from elsewhere may carry any text there).
fn entry_path(script: &str) -> Option<PathBuf> {
    let fits = script.len() == 64
        && script
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if !fits {
        return None;
    }
    Some(dir().join(&script[..2]).join(script))
}

#[cfg(test)]
thread_local! {
    /// How many script files this thread has read.
    pub(crate) static ENTRY_READS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// How many script files this thread has written or removed.
    pub(crate) static ENTRY_WRITES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The most a file of this folder is read: nothing cig writes here comes
/// near it.
const SMALL_FILE_MOST: usize = 1024 * 1024;

/// Open a file of this folder that is there: a plain file and nothing
/// else. A link is refused, and a pipe put in a file's place is not
/// waited on (as `modcache::open_plain` opens). With the file comes what
/// the system says of it.
fn open_plain(p: &Path, write: bool) -> io::Result<(fs::File, fs::Metadata)> {
    let mut opts = fs::OpenOptions::new();
    opts.read(!write).write(write);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = opts.open(p)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a plain file",
        ));
    }
    Ok((file, meta))
}

/// A small file, whole, with what the system says of it: one `read` for
/// one that fits the buffer.
fn read_small(p: &Path) -> io::Result<(Vec<u8>, fs::Metadata)> {
    let (mut f, meta) = open_plain(p, false)?;
    let mut bytes = vec![0u8; 1024];
    let mut at = 0;
    loop {
        let n = f.read(&mut bytes[at..])?;
        at += n;
        if at < bytes.len() {
            bytes.truncate(at);
            return Ok((bytes, meta));
        }
        if bytes.len() >= SMALL_FILE_MOST {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "not a file of the runs-good folder",
            ));
        }
        bytes.resize(bytes.len() * 2, 0);
    }
}

/// The first line of `bytes`, without its newline.
fn first_line(bytes: &[u8]) -> &[u8] {
    let end = bytes
        .iter()
        .position(|b| *b == b'\n')
        .unwrap_or(bytes.len());
    &bytes[..end]
}

/// The script's file, read.
pub(crate) fn read_entry(script: &str) -> Entry {
    let Some(p) = entry_path(script) else {
        return Entry::Unreadable;
    };
    #[cfg(test)]
    ENTRY_READS.with(|c| c.set(c.get() + 1));
    match read_small(&p) {
        Ok((bytes, _)) => match serde_json::from_slice::<Best>(first_line(&bytes)) {
            Ok(best) if plain_name(&best.id) => Entry::Is(best),
            _ => Entry::Unreadable,
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => Entry::None,
        Err(_) => Entry::Unreadable,
    }
}

/// Write `bytes` at the start of the file at `p`, in one write, making the
/// file (for this user alone) and its folder when they are not there.
/// What a longer file held after them stays, behind the first line.
fn write_in_place(p: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut f = match open_plain(p, true) {
        Ok((f, _)) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if let Some(parent) = p.parent().filter(|d| !d.is_dir()) {
                fs::create_dir_all(parent)?;
            }
            // A new file, and never through a link.
            let mut opts = fs::OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
            }
            opts.open(p)?
        }
        Err(e) => return Err(e),
    };
    f.write_all(bytes)
}

/// Write the script's file: in place and in one write, so a reader finds
/// the old line or the new one. Not flushed.
pub(crate) fn write_entry(script: &str, best: &Best) -> io::Result<()> {
    let p = entry_path(script).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "the script's hash names no file",
        )
    })?;
    #[cfg(test)]
    ENTRY_WRITES.with(|c| c.set(c.get() + 1));
    let mut text =
        serde_json::to_string(best).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    text.push('\n');
    write_in_place(&p, text.as_bytes())
}

/// Remove the script's file: no run of it goes through any more.
pub(crate) fn remove_entry(script: &str) -> io::Result<()> {
    let Some(p) = entry_path(script) else {
        return Ok(());
    };
    #[cfg(test)]
    ENTRY_WRITES.with(|c| c.set(c.get() + 1));
    match fs::remove_file(&p) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// What tells one file from another that takes its name: its inode, or
/// (Windows) when it was created.
pub(crate) fn file_id(meta: &fs::Metadata) -> u64 {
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

/// The mark's format. A mark with another number is not read.
const MARK_FORMAT: u32 = 1;

/// How much of the index the script files account for, and what else a
/// start asks of the index.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Mark {
    v: u32,
    /// How many bytes of the index are accounted for: the end of a line.
    pub len: u64,
    /// The index's last bytes before `len`, in hex.
    pub tail: String,
    /// Which file the index was ([`file_id`]), and its modified time when
    /// the mark was written: an index that still has this identity, this
    /// time and `len` bytes is the one the mark was written for, and a
    /// start reads none of it.
    pub index: u64,
    pub index_mtime: u64,
    /// The runs folder's stamp when the mark was written.
    pub dir: (u64, u64),
    /// Which folder the runs folder was. Another one is a copy of the
    /// home (`cp -r`, a restore, a sync).
    pub home: u64,
    /// The runs flagged as possibly holding box layers.
    pub boxed: BTreeSet<String>,
}

impl Mark {
    /// The mark of a home with no index yet.
    pub(crate) fn empty() -> Mark {
        Mark {
            v: MARK_FORMAT,
            len: 0,
            tail: String::new(),
            index: 0,
            index_mtime: 0,
            dir: (0, 0),
            home: 0,
            boxed: BTreeSet::new(),
        }
    }

    /// Move the mark over `appended`, which was written at its `len`.
    pub(crate) fn advance(&mut self, appended: &[u8]) {
        if appended.len() >= MARK_TAIL {
            // The usual case, a whole line: its own last bytes.
            self.tail = hex::encode(&appended[appended.len() - MARK_TAIL..]);
        } else if !appended.is_empty() {
            let mut bytes = hex::decode(&self.tail).unwrap_or_default();
            bytes.extend_from_slice(appended);
            let from = bytes.len().saturating_sub(MARK_TAIL);
            self.tail = hex::encode(&bytes[from..]);
        }
        self.len += appended.len() as u64;
    }

    /// Set the mark at the end of an index whose last bytes are `end`.
    pub(crate) fn set_at(&mut self, len: u64, end: &[u8]) {
        let from = end.len().saturating_sub(MARK_TAIL);
        self.tail = hex::encode(&end[from..]);
        self.len = len;
    }

    /// The mark is of the index whose metadata is `meta`: which file, and
    /// when it was last written.
    pub(crate) fn set_index(&mut self, meta: &fs::Metadata) {
        self.index = file_id(meta);
        self.index_mtime = mtime_ns(meta);
    }
}

/// A file's modified time, as a Unix epoch in nanoseconds; 0 where the
/// filesystem reports none.
pub(crate) fn mtime_ns(meta: &fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// What the mark's second line holds of its first: FNV-1a, 64 bits. A
/// reader that met the mark while it was being written, or a mark a power
/// cut left in two halves, does not pass.
fn checksum(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// The mark, when it is there and whole, and whether its file is older
/// than this boot: such a mark does not cover the index's last
/// [`UNSETTLED`] bytes.
pub(crate) fn read_mark() -> Option<(Mark, bool)> {
    let (bytes, meta) = read_small(&mark_path()).ok()?;
    let json = first_line(&bytes);
    let sum = first_line(bytes.get(json.len() + 1..)?);
    if sum != format!("{:016x}", checksum(json)).as_bytes() {
        return None;
    }
    let mark: Mark = serde_json::from_slice(json).ok()?;
    if mark.v != MARK_FORMAT {
        return None;
    }
    let before_boot = boot_ns().is_some_and(|boot| mtime_ns(&meta) < boot);
    Some((mark, before_boot))
}

/// Write the mark, in place and in one write. Not flushed: a mark the
/// system loses is an older mark, and what lies past an older mark is
/// folded in again. A mark the system keeps while it loses a script's
/// file is what the boot rule is for.
pub(crate) fn write_mark(mark: &Mark) -> io::Result<()> {
    let json =
        serde_json::to_string(mark).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    write_in_place(&mark_path(), mark_text(&json).as_bytes())
}

/// A mark's file: its JSON on the first line, that line's checksum on
/// the second.
pub(crate) fn mark_text(json: &str) -> String {
    format!("{json}\n{:016x}\n", checksum(json.as_bytes()))
}

/// The text of a string field of one index line, at its first place in
/// the line, without parsing the line. The fields read this way (a run's
/// id, its script's hash, its start, its status and its mode) come before
/// every value that could hold the same key, and a string's own quotes
/// are escaped, so the first place is the record's.
pub(crate) fn text_field<'a>(raw: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{key}\":\"");
    let at = raw.find(&needle)? + needle.len();
    let end = raw[at..].find('"')?;
    Some(&raw[at..at + end])
}

/// A whole number field of one index line, at its first place.
fn number_field(raw: &str, key: &str) -> Option<u64> {
    let needle = format!("\"{key}\":");
    let at = raw.find(&needle)? + needle.len();
    let digits = raw[at..].bytes().take_while(u8::is_ascii_digit).count();
    raw[at..at + digits].parse().ok()
}

/// What one line of the index says, of what a start asks.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Said<'a> {
    /// A run added or updated.
    Set {
        id: &'a str,
        script: &'a str,
        started: &'a str,
        /// It went through: status `ok`, mode `run`.
        good: bool,
        running: bool,
        /// The line says the run has box layers.
        boxed: bool,
    },
    /// The run's folder was removed.
    Rm { id: &'a str },
    /// The run may (`on`) or may not hold box layers.
    Box { id: &'a str, on: bool },
    /// Nothing: a blank line.
    Blank,
}

/// Read one line. `None` for a line that is none of the index's: the
/// index then cannot stand in for the run folders.
pub(crate) fn said(raw: &str) -> Option<Said<'_>> {
    if raw.trim().is_empty() {
        return Some(Said::Blank);
    }
    if !raw.ends_with('}') {
        return None;
    }
    if raw.starts_with("{\"op\":\"set\"") {
        let id = text_field(raw, "id")?;
        let head = &raw[..raw.find("\"id\":\"")?];
        let status = text_field(raw, "status").unwrap_or("");
        Some(Said::Set {
            id,
            script: text_field(raw, "script_sha256").unwrap_or(""),
            started: text_field(raw, "started").unwrap_or(""),
            good: status == "ok" && text_field(raw, "mode") == Some("run"),
            running: status == "running",
            boxed: head.contains("\"boxed\":true"),
        })
    } else if raw.starts_with("{\"op\":\"rm\"") {
        Some(Said::Rm {
            id: text_field(raw, "id")?,
        })
    } else if raw.starts_with("{\"op\":\"box\"") {
        Some(Said::Box {
            id: text_field(raw, "id")?,
            on: raw.contains("\"on\":true"),
        })
    } else {
        None
    }
}

/// The runs folder's stamp a `set` or an `rm` line carries: `(0, 0)` for a
/// line from a cig that wrote none (1.20.0). `None` for a `box` line,
/// which carries none.
pub(crate) fn stamp_of(raw: &str) -> Option<(u64, u64)> {
    if !(raw.starts_with("{\"op\":\"set\"") || raw.starts_with("{\"op\":\"rm\"")) {
        return None;
    }
    Some((
        number_field(raw, "dir_mtime_ns").unwrap_or(0),
        number_field(raw, "dir_nlink").unwrap_or(0),
    ))
}

/// Fold one line into the set of flagged runs.
pub(crate) fn fold_boxed(boxed: &mut BTreeSet<String>, line: &Said<'_>) {
    match *line {
        Said::Set {
            id, boxed: true, ..
        }
        | Said::Box { id, on: true } => {
            boxed.insert(id.to_string());
        }
        Said::Rm { id } | Said::Box { id, on: false } => {
            boxed.remove(id);
        }
        Said::Set { .. } | Said::Blank => {}
    }
}

/// What the script's file and the lines past the mark say together.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    /// The script's newest good run, or none.
    Is(Option<Best>),
    /// The newest is one no longer (removed, or saved again with another
    /// status), or the file cannot be read: the index names the next.
    Rescan,
}

/// The script's newest good run by its file and the lines the files may
/// not account for, without writing anything. `pending` is whole lines in
/// the index's order; some may be accounted for already (behind a mark
/// from before this boot they are read again), so a run is taken by its
/// last line there and not by each.
pub(crate) fn answer(script: &str, entry: &Entry, pending: &str) -> Answer {
    let held = match entry {
        Entry::None => None,
        Entry::Is(b) => Some(b),
        Entry::Unreadable => return Answer::Rescan,
    };
    if pending.is_empty() {
        return Answer::Is(held.cloned());
    }
    // id -> (started, went through), for this script's runs; `None` for a
    // run that was removed.
    let mut last: HashMap<&str, Option<(&str, bool)>> = HashMap::new();
    for raw in pending.lines() {
        match said(raw) {
            Some(Said::Set {
                id,
                script: of,
                started,
                good,
                ..
            }) if of == script => {
                last.insert(id, Some((started, good)));
            }
            Some(Said::Rm { id }) => {
                last.insert(id, None);
            }
            _ => {}
        }
    }
    let mut best = held.cloned();
    // The run the file names is good no longer: the index names the next.
    if let Some(b) = &best {
        if matches!(last.get(b.id.as_str()), Some(None | Some((_, false)))) {
            return Answer::Rescan;
        }
    }
    for (id, state) in last {
        if let Some((started, true)) = state {
            let this = Best {
                started: started.to_string(),
                id: id.to_string(),
            };
            if best.as_ref().is_none_or(|b| this.newer_than(b)) {
                best = Some(this);
            }
        }
    }
    Answer::Is(best)
}

/// The script's good runs as the whole index names them, newest first.
/// Lines are tested as text: a memory scan, no parse.
pub(crate) fn candidates(script: &str, text: &str) -> Vec<Best> {
    let needle = format!("\"script_sha256\":\"{script}\"");
    let mut good: HashMap<&str, &str> = HashMap::new();
    for raw in text.lines() {
        if raw.starts_with("{\"op\":\"rm\"") {
            if let Some(id) = text_field(raw, "id") {
                good.remove(id);
            }
        } else if raw.contains(&needle) {
            if let Some(Said::Set {
                id,
                script: of,
                started,
                good: went_through,
                ..
            }) = said(raw)
            {
                if of != script {
                    continue;
                }
                if went_through {
                    good.insert(id, started);
                } else {
                    good.remove(id);
                }
            }
        }
    }
    let mut ranked: Vec<Best> = good
        .into_iter()
        .map(|(id, started)| Best {
            started: started.to_string(),
            id: id.to_string(),
        })
        .collect();
    ranked.sort_unstable_by(|a, b| b.rank().cmp(&a.rank()));
    ranked
}

/// What a whole index says.
#[derive(Debug, Default)]
pub(crate) struct Replayed<'a> {
    /// Every script's newest good run.
    pub good: BTreeMap<String, Best>,
    /// The runs flagged as possibly holding box layers.
    pub boxed: BTreeSet<String>,
    /// The runs whose latest line says they are still running.
    pub running: Vec<&'a str>,
    /// Every run the index names.
    pub ids: std::collections::HashSet<&'a str>,
    /// The stamp of the last line that carries one.
    pub stamp: Option<(u64, u64)>,
}

/// Replay a whole index: the last line wins per id, and a removed id
/// drops out. `None` when a line is none of the index's.
pub(crate) fn replay(text: &str) -> Option<Replayed<'_>> {
    // id -> (script, started, went through, running)
    let mut runs: HashMap<&str, (&str, &str, bool, bool)> = HashMap::new();
    let mut out = Replayed::default();
    for raw in text.lines() {
        let line = said(raw)?;
        fold_boxed(&mut out.boxed, &line);
        match line {
            Said::Set {
                id,
                script,
                started,
                good,
                running,
                ..
            } => {
                runs.insert(id, (script, started, good, running));
            }
            Said::Rm { id } => {
                runs.remove(id);
            }
            Said::Box { .. } | Said::Blank => {}
        }
        if let Some(stamp) = stamp_of(raw) {
            out.stamp = Some(stamp);
        }
    }
    for (id, (script, started, good, running)) in runs {
        out.ids.insert(id);
        if running {
            out.running.push(id);
        }
        if good {
            note_good(&mut out.good, script, started, id);
        }
    }
    Some(out)
}

/// Keep `(started, id)` as the script's newest good run when it is newer
/// than the one held.
pub(crate) fn note_good(good: &mut BTreeMap<String, Best>, script: &str, started: &str, id: &str) {
    let this = Best {
        started: started.to_string(),
        id: id.to_string(),
    };
    match good.get_mut(script) {
        Some(best) => {
            if this.newer_than(best) {
                *best = this;
            }
        }
        None => {
            good.insert(script.to_string(), this);
        }
    }
}

/// Fold one line into the script files, as its writer does under the
/// index lock, or as whoever finds it past the mark does. `rescan` gives
/// the script's good runs as the whole index names them, newest first: it
/// is asked only when the line takes the script's newest good run away.
/// An error means the files are not level with the line: the mark must
/// not move over it.
pub(crate) fn fold_entry(
    line: &Said<'_>,
    rescan: &mut dyn FnMut(&str) -> Option<Vec<Best>>,
) -> io::Result<()> {
    let Said::Set {
        id,
        script,
        started,
        good,
        running,
        ..
    } = *line
    else {
        // A removal is not folded here: the line does not name the
        // script. The compaction that ends every batch of removals does
        // it, and until then the run's own record says it is gone.
        return Ok(());
    };
    if entry_path(script).is_none() {
        return Ok(());
    }
    if good {
        let this = Best {
            started: started.to_string(),
            id: id.to_string(),
        };
        return match read_entry(script) {
            Entry::Is(held) if !this.newer_than(&held) => Ok(()),
            _ => write_entry(script, &this),
        };
    }
    // A run that has just begun was never a script's good run.
    if running {
        return Ok(());
    }
    match read_entry(script) {
        Entry::Is(held) if held.id == id => {
            let next = rescan(script)
                .ok_or_else(|| io::Error::other("the run index could not be read"))?
                .into_iter()
                .find(|b| b.id != id);
            match next {
                Some(best) => write_entry(script, &best),
                None => remove_entry(script),
            }
        }
        _ => Ok(()),
    }
}

/// Make the script files say exactly `good`: write the ones that differ,
/// and remove the ones no script in `good` has. Reads every file: the cost is the number of scripts, paid where
/// the whole index was read anyway.
pub(crate) fn rebuild(good: &BTreeMap<String, Best>) -> io::Result<()> {
    for (script, best) in good {
        if entry_path(script).is_none() {
            continue;
        }
        if read_entry(script) != Entry::Is(best.clone()) {
            write_entry(script, best)?;
        }
    }
    let fans = match fs::read_dir(dir()) {
        Ok(it) => it,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    for fan in fans.flatten() {
        if !fan.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        for file in fs::read_dir(fan.path())?.flatten() {
            let name = file.file_name();
            let known = name.to_str().is_some_and(|n| good.contains_key(n));
            if !known {
                fs::remove_file(file.path())?;
            }
        }
    }
    Ok(())
}

/// Set the script's file to `to` (remove it for `None`).
pub(crate) fn set_entry(script: &str, to: Option<&Best>) -> io::Result<()> {
    match to {
        Some(best) => write_entry(script, best),
        None => remove_entry(script),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SET: &str = "{\"op\":\"set\",\"boxed\":true,\"mtime_ns\":5,\"size\":9,\"dir_mtime_ns\":77,\"dir_nlink\":4,\"id\":\"20260101T000001-aaaaaa\",\"format\":1,\"version\":\"1.25.0\",\"script\":\"s.cig\",\"script_sha256\":\"abc\",\"args\":[\"\\\"status\\\":\\\"failed\\\"\"],\"cwd\":\"\",\"mode\":\"run\",\"started\":\"2026-01-01T00:00:01.000Z\",\"finished\":null,\"status\":\"ok\",\"error\":null,\"diagnostic\":{\"status\":\"failed\",\"id\":\"x\"},\"burns\":0}";

    #[test]
    fn a_line_is_read_by_its_own_fields_and_not_by_what_it_carries() {
        let Some(Said::Set {
            id,
            script,
            started,
            good,
            running,
            boxed,
        }) = said(SET)
        else {
            panic!("a set line");
        };
        assert_eq!(id, "20260101T000001-aaaaaa");
        assert_eq!(script, "abc");
        assert_eq!(started, "2026-01-01T00:00:01.000Z");
        assert!(good && !running && boxed);
        assert_eq!(stamp_of(SET), Some((77, 4)));
        // A line from a cig that wrote no stamp, a box line, and a line
        // that is none of the index's.
        let old = "{\"op\":\"set\",\"mtime_ns\":5,\"size\":9,\"id\":\"a\",\"mode\":\"run\",\"status\":\"running\"}";
        assert_eq!(stamp_of(old), Some((0, 0)));
        assert!(matches!(
            said(old),
            Some(Said::Set {
                good: false,
                running: true,
                boxed: false,
                ..
            })
        ));
        let flag = "{\"op\":\"box\",\"id\":\"a\",\"on\":true}";
        assert_eq!(stamp_of(flag), None);
        assert!(matches!(said(flag), Some(Said::Box { id: "a", on: true })));
        assert!(matches!(said("  "), Some(Said::Blank)));
        assert!(said("{\"op\":\"set\",\"id\":\"half").is_none());
        assert!(said("not a line}").is_none());
        assert!(said("{\"op\":\"set\",\"mtime_ns\":1}").is_none());
    }

    #[test]
    fn a_name_from_a_file_is_one_path_component() {
        assert!(plain_name("20260101T000001-aaaaaa"));
        for bad in ["", "..", "../x", "a/b", "a\\b", "A", "a b"] {
            assert!(!plain_name(bad), "{bad:?}");
        }
        // A script's file is named by 64 lowercase hex digits and by
        // nothing else: not a shorter name, not a device's.
        assert!(entry_path(&"a".repeat(64)).is_some());
        assert!(entry_path(&"0123456789abcdef".repeat(4)).is_some());
        for bad in [
            "",
            "abc",
            "con",
            "nul",
            "../abc",
            &"a".repeat(63),
            &"a".repeat(65),
            &"A".repeat(64),
            &"g".repeat(64),
            &format!("{}/", "a".repeat(63)),
        ] {
            assert!(entry_path(bad).is_none(), "{bad:?}");
            assert_eq!(read_entry(bad), Entry::Unreadable, "{bad:?}");
        }
    }

    #[test]
    fn a_mark_that_is_not_whole_does_not_pass_its_checksum() {
        assert_eq!(checksum(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(checksum(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(first_line(b"one\ntwo\n"), b"one");
        assert_eq!(first_line(b"one"), b"one");
        assert_eq!(first_line(b""), b"");
    }

    #[test]
    fn a_mark_moves_over_what_was_appended() {
        let mut mark = Mark::empty();
        mark.advance(b"short\n");
        assert_eq!((mark.len, mark.tail.as_str()), (6, "73686f72740a"));
        let long: Vec<u8> = (0..100u8).collect();
        mark.advance(&long);
        assert_eq!(mark.len, 106);
        assert_eq!(mark.tail, hex::encode(&long[100 - MARK_TAIL..]));
        mark.set_at(3, b"ab\n");
        assert_eq!((mark.len, mark.tail.as_str()), (3, "61620a"));
        // Nothing appended moves nothing; a short line keeps what came
        // before it.
        mark.advance(b"");
        assert_eq!((mark.len, mark.tail.as_str()), (3, "61620a"));
        mark.advance(b"c\n");
        assert_eq!((mark.len, mark.tail.as_str()), (5, "61620a630a"));
    }
}
