// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! The native cache: a script's native code kept under the tin, one entry
//! for each bytecode module, so that `cig cherry warm` compiles a script's
//! typed entries and its planned loops once and every later `cig run`
//! loads them (#279).
//!
//! It sits beside the module cache ([`super::modcache`]) and works in its
//! manner. The entry's layout is [`cig_native::cache`]'s; what is here is
//! everything that needs the tin or a key: where an entry lives, its name,
//! its MACs, and how it is installed, found, read and swept.
//!
//! **The name.** An entry is found by the BLAKE3 over a fixed prefix, the
//! module's own hash, `cig-native`'s `INTERFACE` and the machine. Anything
//! that holds a module can compute it, and nothing of the running
//! executable is in it. The other versions the code depends on are fields
//! of the header, compared when an entry is found.
//!
//! **Trust.** A byte of an entry is used only when it verifies under this
//! machine's native key, a file of its own in the keys directory: never
//! the tin's master key and never the module key. Each body's code
//! is under its own MAC, with the entry's name and the body's place. The
//! typed entries call one another, so their code is one unit, the start of
//! the section's code, under one MAC of the same kind: the first row's.
//! The header, every row and the section's tables (the entry table and the
//! sites among them) are under the header's. All are keyed BLAKE3. `cig`
//! computes them at [`install`]; the compiler holds no key.
//!
//! **The compiler this cig trusts.** An entry is used only where the
//! compiler that made it is the one `cig cherry warm` last accepted on
//! this machine. The header names its maker: a BLAKE3 over the compiler's
//! executable and its answer for its versions, which `warm` computes. The
//! machine's record of the compiler it trusts lies in the native key's own
//! file, after the key ([`trust`] writes it): the maker, the mark of the
//! compiler's file as `warm` saw it, and the file's path. A run reads the
//! key's file to check an entry's MAC and has the record from the same
//! read. An entry of another maker is a miss: what its compiler got wrong
//! and the trusted one does not is not known, so its code is not run.
//!
//! **The mark** is the file's length, its modified time and its changed
//! time, each time to the nanosecond ([`Mark`]). The changed time is in
//! it because a copy can be given any modified time and the length is
//! often the same from one build to the next; the changed time is the
//! system's own, and writing a file or putting one in its place moves it.
//! While a file lies at the record's path whose mark is not the record's,
//! every entry is a miss: that is a compiler put there since and not yet
//! accepted by a `warm`, and the next `warm` either trusts the same maker
//! again (the same bytes under another time) or moves the trust. A file
//! that cannot be asked about (a folder that cannot be searched, a loop of
//! links, an error of the disk) is a miss too: nothing is known of it.
//!
//! **A compiler that is gone.** Only "nothing lies there" says so: the
//! path, or a folder on it, is not found. The run then looks once where
//! `warm` looks for its compiler (`cherry::compiler`: `PATH`, then the two
//! folders of cig's own). Where a compiler is found, it is one no `warm`
//! has accepted, put in another place than the last, and every entry is
//! a miss until a `warm` accepts it. Where none is found, the entries of
//! the trusted maker are used: a machine that was warmed and then had
//! its compiler taken away keeps its native code, since a compiler that
//! is gone has fixed nothing. While the trusted compiler's file lies
//! where it was, as it was, no other place is looked at: a second
//! compiler put before it on `PATH` changes nothing until a `warm` runs
//! it, because the trusted one is still the one `warm` last ran.
//!
//! **The native key's file,** every integer little-endian:
//!
//! ```text
//! offset  length  field
//!      0      32  the key
//!     32      32  maker          the compiler this cig trusts
//!     64       8  len            its file's length
//!     72       8  secs           its file's modified time, seconds
//!     80       4  nanos          and nanoseconds
//!     84       8  changed_secs   its file's changed time, seconds
//!     92       4  changed_nanos  and nanoseconds
//!     96       4  path_len       1 to 4096
//!    100  path_len  path         where its file lies
//! ```
//!
//! and after the path, only where there is something to say there:
//!
//! ```text
//!      4  "more"
//!      4  older          0 to 3: how many marks follow
//!  32 each               the marks its file had before the last, the
//!                        newest first, each as the five fields above
//!     32  exe            the BLAKE3 of its executable; zeros: not kept
//!      4  said_len       0 to 4096; 0: not kept
//! said_len  said         its answer to `--versions`
//! ```
//!
//! **The same bytes are the same compiler, whatever their mark.** A
//! home that two machines share, with the compiler outside it, gives
//! one path two changed times; a backup that links the file moves its
//! changed time and nothing else. So the record keeps the last four
//! marks seen of the maker it trusts ([`Trusted::knows`]), and a file
//! at the trusted path with any of them is the trusted compiler. A mark
//! it does not know costs a process nobody asked for one hash of the
//! file: `exe` tells the same bytes from others, with no start
//! ([`Stored`]). `exe` and `said` are kept so that such a process
//! neither hashes the file nor asks `--versions` where the mark is
//! known. They are no secret, and the maker is their hash, so what is
//! kept is believed only where it hashes to the maker beside it.
//!
//! **The key is the file's first 32 bytes, whatever follows them.** What
//! follows is the compiler, when it is exactly the table above. Anything
//! else there (nothing, a record cut short, bytes past its path, a shape
//! this cig does not know, more than a record holds) is a key that
//! trusts no compiler: no entry loads under it, and the next `warm`
//! writes the compiler after the same key. So a record this cig cannot
//! read never costs the key, and with it every entry: it costs one
//! `warm`. Only a file shorter than 32 bytes, or one that is not a plain
//! file of this user's alone, is no key, and that is said with the
//! file's name and what to do. The key's bytes are made once and never
//! replaced: [`trust`] writes a new file that starts with the same 32
//! bytes, flushes it, and renames it over the old.
//!
//! **The order of checks.** Plain values first, hashes last. [`find`]
//! compares plain values and computes no hash but the name: the magic and
//! the format, the versions against this cig's, the machine, the name and
//! the module, then the file's length. [`Found::head`] reads the native
//! key's file before anything more of the entry: it holds the header's
//! maker to the record's, and then the mark of the file at the record's
//! path, where one is there, to the record's (one `stat`, which follows
//! links as starting the compiler would). Then it reads the rows and the
//! part of the section that is not code, holds the file to that header
//! and the rows to their extents, and then checks the header's MAC, under
//! the key that same read gave. Only tables that passed are parsed and
//! held to what this cig runs from the tin. It reads no byte of code.
//! [`Head::body`] reads one body's code and checks it against the MAC in
//! its row, as the head holds it in memory: a body is read, and passes or
//! fails, alone. [`Head::unit`] reads the entries' unit the same way,
//! against the unit's row. Those three are the only ways an entry is
//! read: nothing reads one whole but this file's own tests, which join
//! them and hold the result to what was installed.
//!
//! **A head holds no descriptor.** [`Found::head`] closes the file before
//! it returns, and a head keeps the path the file was opened by. A body or
//! the unit is read by opening that path again as [`find`] opened it,
//! reading its bytes and closing it. So a run with an entry holds no
//! descriptor a run without one does not hold, and a script at its limit
//! of open files runs the same with an entry as without. What makes the
//! bytes read then this entry's is the MAC in the row the head holds,
//! whatever the path leads to by that time: an entry that was replaced
//! by another, removed or cut short gives no body, and its function runs
//! its bytecode.
//!
//! **A refusal is a miss, and says nothing.** An entry that is missing,
//! cut short, longer than its header says, not a plain file, for another
//! cig, another module or another machine, or that does not verify, gives
//! `None`: the run stays on the bytecode. Nothing a miss, a refusal or the
//! sweep does reaches outside `tin/native/` and the native key.
//!
//! **A module with no entry costs one `stat`.** [`find`] asks for the
//! entry's name once and, where there is none, opens nothing, reads no key
//! and makes nothing. A module with an entry costs, for the compiler, the
//! one `stat` of its path: the record comes with the key. Only where
//! nothing lies at that path are the folders `warm` searches asked too.

use super::modcache;
pub use super::shelf::Stats;
use super::shelf::{is_real_dir, Shelf, LEFTOVER_AFTER};
use cig_bytecode::serialize::HEADER_LEN as MODULE_HEADER_LEN;
use cig_native::cache::{self, Entry, Header, Row, Versions, HEADER_LEN, HEAD_LEN, ROW_LEN};
use cig_native::{Arch, Rule, Tables};
use std::collections::HashSet;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The folder under the tin that holds the entries.
pub const DIR: &str = "native";
const SHELF: Shelf = Shelf(DIR);
/// The file in that folder the one process that warms unasked holds
/// locked while it works ([`warming`]). It holds nothing.
pub const WARMING_LOCK: &str = "warming.lock";
/// How long another process waits for that one to end ([`wait_until_free`]): as long as a
/// compiler may take for its answer, and a little.
const WAITS_TO_WARM: Duration = Duration::from_secs(75);
/// The file in that folder that says what the last such process failed
/// on, for `cig doctor` ([`note_failure`]).
pub const LAST_FAILURE: &str = "last-failure";
/// What that file starts with.
const FAILURE_START: &str = "cig last failure 1";
/// The most that is read of it, and so the most a line of it is shown.
const MAX_FAILURE: u64 = 8192;
/// The native key's file name, in the keys directory.
pub const KEY_FILE: &str = "native.key";

/// What an entry's name is hashed under, with a zero behind it, before the module's hash. (The
/// zero isn't in here for the reason that `modcache::build` has.)
const NAME_PREFIX: &[u8] = b"cig native cache 1";
/// The key's length, which the native key's file starts with.
const KEY_LEN: usize = 32;
/// What follows the key before the path, in a file that names a compiler:
/// the maker, the mark's length, its two times (seconds and nanoseconds
/// each), and the path's length.
const TRUST_LEN: usize = cache::MAKER_LEN + 8 + (8 + 4) + (8 + 4) + 4;
/// The longest path of a compiler the native key's file holds.
const MAX_COMPILER_PATH: usize = 4096;
/// The longest native key's file: no more is read of one.
const MAX_RECORD: usize = KEY_LEN
    + TRUST_LEN
    + MAX_COMPILER_PATH
    + (4 + 4 + (MARKS - 1) * 32 + 32 + 4)
    + MAX_STORED_ANSWER;

/// Where the entries live: `<state>/tin/native`.
fn root() -> PathBuf {
    SHELF.root()
}

/// The number of Windows in an entry's name there ([`name_of`]).
#[cfg(any(test, windows, target_os = "macos"))]
pub(super) const WINDOWS: u32 = 1;
/// The number of macOS in an entry's name there ([`name_of`]), and in the
/// name of a record of timed runs ([`super::paces`]).
#[cfg(any(test, windows, target_os = "macos"))]
pub(super) const MACOS: u32 = 2;

/// The name of the entry for `module` (the BLAKE3 in the bytecode module's
/// header) on `arch`: `blake3("cig native cache 1\0" ‖ module ‖ INTERFACE ‖
/// arch)`, the two integers little-endian.
///
/// On Windows and on macOS the system's number follows the machine's
/// (1 for Windows, 2 for macOS), so an entry made on one system has another
/// name on every other: it is not found there, and one put under the
/// right name by hand says another name inside and is refused
/// ([`find`]). The code would be the same bytes; the key keeps the
/// systems apart all the same (cig-script#349). Linux's names have no
/// such number and are what they were, so no entry there is made again.
#[cfg(not(any(windows, target_os = "macos")))]
pub fn name_of(module: &[u8; 32], arch: Arch) -> [u8; 32] {
    // One buffer and one call: this is on the path of every run that
    // opens a kept module.
    let mut said = [0u8; NAME_PREFIX.len() + 1 + 32 + 4 + 4];
    let (prefix, rest) = said.split_at_mut(NAME_PREFIX.len() + 1);
    prefix[..NAME_PREFIX.len()].copy_from_slice(NAME_PREFIX);
    let (hash, rest) = rest.split_at_mut(32);
    hash.copy_from_slice(module);
    let (interface, machine) = rest.split_at_mut(4);
    interface.copy_from_slice(&cig_native::INTERFACE.to_le_bytes());
    machine.copy_from_slice(&arch.as_u32().to_le_bytes());
    *blake3::hash(&said).as_bytes()
}

/// [`name_of`] on Windows and on macOS: with the system's number in it.
#[cfg(any(windows, target_os = "macos"))]
pub fn name_of(module: &[u8; 32], arch: Arch) -> [u8; 32] {
    name_on(
        module,
        arch,
        Some(if cfg!(windows) { WINDOWS } else { MACOS }),
    )
}

/// The name of the entry for `module` on `arch` on a system: Linux's,
/// which names none (`None`), or one with the system's number after the
/// machine's. [`name_of`] is this for the system cig was built for; the
/// tests ask it for the others.
#[cfg(any(test, windows, target_os = "macos"))]
fn name_on(module: &[u8; 32], arch: Arch, system: Option<u32>) -> [u8; 32] {
    let mut said = Vec::with_capacity(NAME_PREFIX.len() + 1 + 32 + 4 + 4 + 4);
    said.extend_from_slice(NAME_PREFIX);
    said.push(0);
    said.extend_from_slice(module);
    said.extend_from_slice(&cig_native::INTERFACE.to_le_bytes());
    said.extend_from_slice(&arch.as_u32().to_le_bytes());
    if let Some(system) = system {
        said.extend_from_slice(&system.to_le_bytes());
    }
    *blake3::hash(&said).as_bytes()
}

/// Where the entry named `name` lies: `<state>/tin/native/<first two
/// hex>/<64 hex>`, as the module cache lays its own out.
pub fn path_of(name: &[u8; 32]) -> PathBuf {
    SHELF.path_of(name)
}

/// What this cig is: its `INTERFACE` and section format, the bytecode
/// format, the lowering's version and level, and its own version. It has
/// no generator.
pub fn this_cig() -> Versions {
    Versions {
        interface: cig_native::INTERFACE,
        section: cig_native::VERSION,
        bytecode: u32::from(cig_bytecode::FORMAT_VERSION),
        lower_version: crate::lower::VERSION,
        lower_level: u32::from(crate::lower::DEFAULT_LEVEL),
        built_for: crate::VERSION.to_string(),
        generator: String::new(),
    }
}

/// The MAC of one row, a body's or the unit's: the entry's name, the
/// extent's place, its code.
fn row_mac(
    key: &[u8; 32],
    name: &[u8; 32],
    (func, offset, len): (u32, u32, u32),
    code: &[u8],
) -> blake3::Hash {
    let mut h = blake3::Hasher::new_keyed(key);
    h.update(name);
    h.update(&cache::row_cover(func, offset, len));
    h.update(code);
    h.finalize()
}

/// The header's MAC: the header without its MAC, every row whole, and the
/// part of the section that is not code.
fn header_mac(key: &[u8; 32], head: &[u8], rows: &[u8], tables_part: &[u8]) -> blake3::Hash {
    let mut h = blake3::Hasher::new_keyed(key);
    h.update(head);
    h.update(rows);
    h.update(tables_part);
    h.finalize()
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// A time Windows counts, in units of 100 nanoseconds since 1601, as the
/// seconds since 1970 and the nanoseconds past that second, the way a
/// [`Mark`] holds a time (one before 1970 is the same bits, read as
/// unsigned).
#[cfg(any(windows, test))]
fn since_1970(ticks: i64) -> (u64, u32) {
    /// From 1601 to 1970, in those units.
    const TO_1970: i64 = 116_444_736_000_000_000;
    const A_SECOND: i64 = 10_000_000;
    let since = ticks.saturating_sub(TO_1970);
    let secs = since.div_euclid(A_SECOND);
    let nanos = since.rem_euclid(A_SECOND).saturating_mul(100);
    (
        u64::from_le_bytes(secs.to_le_bytes()),
        u32::try_from(nanos).unwrap_or(0),
    )
}

/// A file's mark: its length, its modified time and its changed time,
/// each time to the nanosecond. Two marks of one path that differ say the
/// file there was written, replaced or put there anew between them; two
/// that agree say nothing changed that a `stat` shows.
///
/// The modified time is what a copy can be given; the changed time is
/// the system's own record of when the file's bytes or its place last
/// changed, and no copy keeps it. Each part is compared whole: a file
/// system that keeps whole seconds only leaves the nanoseconds at zero
/// on both sides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mark {
    /// The file's length in bytes.
    pub len: u64,
    /// Its modified time: whole seconds since 1970, as the system keeps
    /// them (a time before 1970 is the same bits, read as unsigned).
    pub secs: u64,
    /// And the nanoseconds past that second.
    pub nanos: u32,
    /// Its changed time (`ctime`), in seconds the same way; 0 where the
    /// system keeps none.
    pub changed_secs: u64,
    /// And the nanoseconds past that second; 0 where the system keeps
    /// none.
    pub changed_nanos: u32,
}

impl Mark {
    /// The mark as text: what `cig-cherry --versions --file` is told, to see whether it is the
    /// file that was started.
    pub fn written(&self) -> String {
        let Mark {
            len,
            secs,
            nanos,
            changed_secs,
            changed_nanos,
        } = self;
        format!("{len}:{secs}.{nanos}:{changed_secs}.{changed_nanos}")
    }

    /// The mark of the file `path` leads to, through any link, as
    /// starting a program there would follow it: one `stat`.
    #[cfg(not(windows))]
    pub fn of(path: &Path) -> io::Result<Mark> {
        Mark::of_meta(&fs::metadata(path)?)
    }

    /// The mark of the file `path` leads to. On Windows the length and
    /// the modified time are what the system says of the open file, and
    /// the changed time is asked of the same handle (`FileBasicInfo`'s
    /// `ChangeTime`): the three are of one file at one moment. It is the
    /// system's own record of when the file's bytes, its name or its
    /// attributes last changed, and a copy that is given the old modified
    /// time does not have the old changed time.
    #[cfg(windows)]
    pub fn of(path: &Path) -> io::Result<Mark> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            FileBasicInfo, GetFileInformationByHandleEx, FILE_BASIC_INFO,
        };
        let file = fs::File::open(path)?;
        let mut mark = Mark::of_meta(&file.metadata()?)?;
        // SAFETY: zeroes are a value of the structure, which holds
        // integers.
        let mut info: FILE_BASIC_INFO = unsafe { std::mem::zeroed() };
        // SAFETY: the call writes the structure, which lives on this
        // stack through it and whose size it is told, for a handle that is
        // open until `file` is dropped, or says that it did not.
        let read = unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle() as _,
                FileBasicInfo,
                (&mut info as *mut FILE_BASIC_INFO).cast(),
                std::mem::size_of::<FILE_BASIC_INFO>() as u32,
            )
        };
        if read == 0 {
            return Err(io::Error::last_os_error());
        }
        (mark.changed_secs, mark.changed_nanos) = since_1970(info.ChangeTime);
        Ok(mark)
    }

    /// The mark in what the system said of a file: [`Mark::of`], for a
    /// caller that asked already and reads more of the answer.
    fn of_meta(meta: &fs::Metadata) -> io::Result<Mark> {
        #[cfg(unix)]
        let mark = {
            use std::os::unix::fs::MetadataExt;
            let seconds = |t: i64| u64::from_le_bytes(t.to_le_bytes());
            let part = |n: i64| u32::try_from(n).unwrap_or(0);
            Mark {
                len: meta.len(),
                secs: seconds(meta.mtime()),
                nanos: part(meta.mtime_nsec()),
                changed_secs: seconds(meta.ctime()),
                changed_nanos: part(meta.ctime_nsec()),
            }
        };
        #[cfg(not(unix))]
        let mark = {
            let since = meta
                .modified()?
                .duration_since(std::time::SystemTime::UNIX_EPOCH)
                .map_err(io::Error::other)?;
            Mark {
                len: meta.len(),
                secs: since.as_secs(),
                nanos: since.subsec_nanos(),
                changed_secs: 0,
                changed_nanos: 0,
            }
        };
        Ok(mark)
    }

    /// The mark as 32 bytes, each part little-endian in the order the
    /// native key's file has them: the length, the modified time's
    /// seconds and nanoseconds, the changed time's. What a judging of a
    /// kept profile is hashed over, beside the compiler's path
    /// ([`super::profiles::Judging`]).
    pub(super) fn said(&self) -> [u8; 32] {
        let mut out = [0u8; 32];
        let (len, rest) = out.split_at_mut(8);
        len.copy_from_slice(&self.len.to_le_bytes());
        let (secs, rest) = rest.split_at_mut(8);
        secs.copy_from_slice(&self.secs.to_le_bytes());
        let (nanos, rest) = rest.split_at_mut(4);
        nanos.copy_from_slice(&self.nanos.to_le_bytes());
        let (changed_secs, changed_nanos) = rest.split_at_mut(8);
        changed_secs.copy_from_slice(&self.changed_secs.to_le_bytes());
        changed_nanos.copy_from_slice(&self.changed_nanos.to_le_bytes());
        out
    }
}

/// The compiler this cig trusts, as the native key's file records it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trusted {
    /// Its maker: what an entry's header has to name to be used.
    pub maker: [u8; cache::MAKER_LEN],
    /// The mark of its file when it was last accepted.
    pub mark: Mark,
    /// Where its file lies.
    pub path: PathBuf,
    /// The marks its file had before that, the newest first, three at
    /// the most: the same bytes are the same compiler, whatever their
    /// mark ([`Trusted::knows`]).
    pub older: Vec<Mark>,
    /// What its file hashed to and what it answered to `--versions`,
    /// where that is kept ([`Stored`]).
    pub stored: Option<Stored>,
}

/// What identifies the trusted compiler beside its maker: the BLAKE3 of
/// its executable's bytes and the bytes of its answer to `--versions`.
/// The maker is a hash of the two; kept, they spare a process nobody
/// asked for the hash of the file and the start that asks, where the
/// file has a mark the record knows, and they tell the same bytes under
/// a new mark from other bytes with one hash and no start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stored {
    /// The BLAKE3 of the executable's bytes.
    pub exe: [u8; 32],
    /// Its answer to `--versions`, as it wrote it: at most
    /// [`MAX_STORED_ANSWER`] bytes, or it is not kept.
    pub said: Vec<u8>,
}

/// The most marks the record keeps of the compiler it trusts.
pub const MARKS: usize = 4;
/// The longest answer to `--versions` the record keeps. A compiler's is
/// some two hundred bytes.
pub const MAX_STORED_ANSWER: usize = 4096;
/// What starts the part of the record that follows the path.
const MORE: &[u8; 4] = b"more";

impl Trusted {
    /// The compiler whose maker is `maker`, at `path`, with `mark`, and
    /// nothing else known of it.
    pub fn new(maker: [u8; cache::MAKER_LEN], mark: Mark, path: PathBuf) -> Trusted {
        Trusted {
            maker,
            mark,
            path,
            older: Vec::new(),
            stored: None,
        }
    }

    /// `mark` is one the record has seen of this compiler's file: the
    /// last, or one of the three before it. A file at the trusted path
    /// with such a mark is the trusted compiler: a home that two
    /// machines share, and a backup that links the file, give one file
    /// more than one changed time, and its bytes are the same.
    pub fn knows(&self, mark: &Mark) -> bool {
        self.mark == *mark || self.older.contains(mark)
    }

    /// What is kept beside the maker ([`Stored`]), where it hashes to that
    /// maker. Anything else is not believed.
    pub(crate) fn kept(&self) -> Option<&Stored> {
        self.stored.as_ref().filter(|stored| {
            let exe = blake3::Hash::from_bytes(stored.exe);
            crate::cherry::maker_of(&exe, &stored.said) == self.maker
        })
    }
}

/// The native key's file, read: the key, and the compiler this cig
/// trusts, when it trusts one. It has no `Debug`: it holds the key.
struct Record {
    key: [u8; KEY_LEN],
    trusted: Option<Trusted>,
}

/// A compiler's path as the bytes that are written of it: in the native
/// key's file, and into the word a judging leaves in a kept profile
/// ([`super::profiles::Judging`]). `None` for a path that has none.
#[cfg(unix)]
pub(super) fn compiler_path_bytes(path: &Path) -> Option<&[u8]> {
    use std::os::unix::ffi::OsStrExt;
    Some(path.as_os_str().as_bytes())
}

/// A compiler's path as the bytes that are written of it: in the native
/// key's file, and into the word a judging leaves in a kept profile
/// ([`super::profiles::Judging`]). `None` for a path that has none.
#[cfg(not(unix))]
pub(super) fn compiler_path_bytes(path: &Path) -> Option<&[u8]> {
    path.to_str().map(str::as_bytes)
}

#[cfg(unix)]
fn compiler_path_of(bytes: &[u8]) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    Some(PathBuf::from(std::ffi::OsStr::from_bytes(bytes)))
}

#[cfg(not(unix))]
fn compiler_path_of(bytes: &[u8]) -> Option<PathBuf> {
    std::str::from_utf8(bytes).ok().map(PathBuf::from)
}

/// The native key's file for `key` and the compiler `trusted`: the key,
/// and then, for a compiler, its maker, its mark and its path. `None` for
/// a path the file does not hold: an empty one, or one longer than
/// [`MAX_COMPILER_PATH`].
fn record_bytes(key: &[u8; KEY_LEN], trusted: Option<&Trusted>) -> Option<Vec<u8>> {
    let mut out = key.to_vec();
    let Some(trusted) = trusted else {
        return Some(out);
    };
    let path = compiler_path_bytes(&trusted.path)?;
    if path.is_empty() || path.len() > MAX_COMPILER_PATH {
        return None;
    }
    out.reserve(TRUST_LEN + path.len());
    out.extend_from_slice(&trusted.maker);
    out.extend_from_slice(&trusted.mark.len.to_le_bytes());
    out.extend_from_slice(&trusted.mark.secs.to_le_bytes());
    out.extend_from_slice(&trusted.mark.nanos.to_le_bytes());
    out.extend_from_slice(&trusted.mark.changed_secs.to_le_bytes());
    out.extend_from_slice(&trusted.mark.changed_nanos.to_le_bytes());
    out.extend_from_slice(&u32::try_from(path.len()).ok()?.to_le_bytes());
    out.extend_from_slice(path);
    // What follows the path, only where there is something to say: a
    // record of a compiler with one mark and nothing stored is, byte for
    // byte, what it was before there was more.
    let stored = trusted
        .stored
        .as_ref()
        .filter(|stored| stored.said.len() <= MAX_STORED_ANSWER);
    if trusted.older.is_empty() && stored.is_none() {
        return Some(out);
    }
    let older = trusted.older.get(..trusted.older.len().min(MARKS - 1))?;
    out.extend_from_slice(MORE);
    out.extend_from_slice(&u32::try_from(older.len()).ok()?.to_le_bytes());
    for mark in older {
        out.extend_from_slice(&mark.said());
    }
    let (exe, said): (&[u8; 32], &[u8]) = match stored {
        Some(stored) => (&stored.exe, &stored.said),
        None => (&[0; 32], &[]),
    };
    out.extend_from_slice(exe);
    out.extend_from_slice(&u32::try_from(said.len()).ok()?.to_le_bytes());
    out.extend_from_slice(said);
    Some(out)
}

/// A mark from its 32 bytes ([`Mark::said`]).
fn mark_from(said: &[u8; 32]) -> Mark {
    let (len, rest) = said.split_at(8);
    let (secs, rest) = rest.split_at(8);
    let (nanos, rest) = rest.split_at(4);
    let (changed_secs, changed_nanos) = rest.split_at(8);
    let u64_of = |bytes: &[u8]| u64::from_le_bytes(bytes.try_into().unwrap_or([0; 8]));
    let u32_of = |bytes: &[u8]| u32::from_le_bytes(bytes.try_into().unwrap_or([0; 4]));
    Mark {
        len: u64_of(len),
        secs: u64_of(secs),
        nanos: u32_of(nanos),
        changed_secs: u64_of(changed_secs),
        changed_nanos: u32_of(changed_nanos),
    }
}

/// What follows the path in a record, when those bytes are exactly what
/// [`record_bytes`] writes there: the older marks and what is stored.
/// `None` for any other bytes.
fn more_from(rest: &[u8]) -> Option<(Vec<Mark>, Option<Stored>)> {
    let (tag, rest) = rest.split_first_chunk::<4>()?;
    if tag != MORE {
        return None;
    }
    let (count, mut rest) = rest.split_first_chunk::<4>()?;
    let count = usize::try_from(u32::from_le_bytes(*count)).ok()?;
    if count >= MARKS {
        return None;
    }
    let mut older = Vec::with_capacity(count);
    for _ in 0..count {
        let (mark, after) = rest.split_first_chunk::<32>()?;
        older.push(mark_from(mark));
        rest = after;
    }
    let (exe, rest) = rest.split_first_chunk::<32>()?;
    let (said_len, said) = rest.split_first_chunk::<4>()?;
    let said_len = usize::try_from(u32::from_le_bytes(*said_len)).ok()?;
    if said_len > MAX_STORED_ANSWER || said.len() != said_len {
        return None;
    }
    let stored = (said_len > 0).then(|| Stored {
        exe: *exe,
        said: said.to_vec(),
    });
    Some((older, stored))
}

/// The compiler in what follows the key, when those bytes are exactly
/// what [`record_bytes`] writes for one: as long as their path's length
/// says, with a path of 1 to [`MAX_COMPILER_PATH`] bytes. `None` for
/// anything else: no byte, bytes cut short, bytes past the path, or a
/// shape this cig does not write.
fn trusted_from(tail: &[u8]) -> Option<Trusted> {
    let (maker, rest) = tail.split_first_chunk::<{ cache::MAKER_LEN }>()?;
    let (len, rest) = rest.split_first_chunk::<8>()?;
    let (secs, rest) = rest.split_first_chunk::<8>()?;
    let (nanos, rest) = rest.split_first_chunk::<4>()?;
    let (changed_secs, rest) = rest.split_first_chunk::<8>()?;
    let (changed_nanos, rest) = rest.split_first_chunk::<4>()?;
    let (path_len, rest) = rest.split_first_chunk::<4>()?;
    let path_len = usize::try_from(u32::from_le_bytes(*path_len)).ok()?;
    if path_len == 0 || path_len > MAX_COMPILER_PATH {
        return None;
    }
    let (path, more) = rest.split_at_checked(path_len)?;
    let (older, stored) = match more.is_empty() {
        true => (Vec::new(), None),
        false => more_from(more)?,
    };
    Some(Trusted {
        older,
        stored,
        maker: *maker,
        mark: Mark {
            len: u64::from_le_bytes(*len),
            secs: u64::from_le_bytes(*secs),
            nanos: u32::from_le_bytes(*nanos),
            changed_secs: u64::from_le_bytes(*changed_secs),
            changed_nanos: u32::from_le_bytes(*changed_nanos),
        },
        path: compiler_path_of(path)?,
    })
}

/// A native key's file, from its bytes: the key is the first 32, and what
/// follows them is the compiler or is not ([`trusted_from`]). `None` only
/// for fewer than 32 bytes: whatever follows a key, the key is kept.
fn record_from(bytes: &[u8]) -> Option<Record> {
    let (key, rest) = bytes.split_first_chunk::<KEY_LEN>()?;
    Some(Record {
        key: *key,
        trusted: trusted_from(rest),
    })
}

/// What is short of a key, as an error says it.
const TOO_SHORT: &str = "it is shorter than the 32 bytes of a key";

/// The native key's file: `Ok(None)` where there is none, and `Err` with
/// the reason where something is there that is no key cig uses: not a
/// plain file, not this user's alone (as the module key's is held,
/// `modcache`'s `key_refusal`), shorter than a key, or not to be read.
/// Its place is asked about once, and then it is opened once and read
/// once: for as many bytes as it was said to hold, or, where that is more
/// than a record holds, for the key alone. Where no file is there nothing
/// is made, not the keys directory either.
fn record_at() -> Result<Option<Record>, String> {
    let path = super::seal::keys_dir().join(KEY_FILE);
    let meta = match fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("it cannot be asked about: {e}")),
    };
    if !meta.file_type().is_file() {
        return Err("it is not a plain file".to_string());
    }
    if let Some(why) = modcache::not_owners_alone(&meta) {
        return Err(why.to_string());
    }
    if meta.len() < KEY_LEN as u64 {
        return Err(TOO_SHORT.to_string());
    }
    let len = usize::try_from(meta.len())
        .ok()
        .filter(|len| *len <= MAX_RECORD)
        .unwrap_or(KEY_LEN);
    // The keys directory is held to what every reader of a key holds it.
    let dir = super::seal::ensure_keys_dir()
        .map_err(|e| format!("its folder is not one cig keeps keys in: {e}"))?;
    let mut bytes = vec![0u8; len];
    modcache::open_plain(&dir.join(KEY_FILE))
        .and_then(|mut file| file.read_exact(&mut bytes))
        .map_err(|e| format!("it cannot be read: {e}"))?;
    record_from(&bytes)
        .map(Some)
        .ok_or_else(|| TOO_SHORT.to_string())
}

/// [`record_at`], for a reader: the record, or `None` where there is no
/// key cig uses, whatever the reason.
fn read_record() -> Option<Record> {
    record_at().ok().flatten()
}

/// [`record_at`], with a key made where there is none: 32 random bytes,
/// written under another name and linked into place as the module cache
/// makes its own (`modcache`'s `mac_key`), so two cigs starting together
/// agree on the one that got there first. A key that is there is never
/// made anew, and a file in its place that is no key is left as it is:
/// the error names the file, says why it is no key, and says what to do.
fn record_or_new() -> io::Result<Record> {
    let file = super::seal::keys_dir().join(KEY_FILE);
    let unusable = |why: String| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "{} is not a native key cig uses ({why}); remove it and warm again: the native code kept under it is made again",
                crate::crash::tilde(&file)
            ),
        )
    };
    match record_at() {
        Ok(Some(record)) => return Ok(record),
        Ok(None) => {}
        Err(why) => return Err(unusable(why)),
    }
    // What it returns is not used: another cig may have linked its key in
    // and added its compiler since, and that file is read below as any is.
    let _ = modcache::mac_key(KEY_FILE, true);
    match record_at() {
        Ok(Some(record)) => Ok(record),
        Ok(None) => Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!(
                "no native key could be made at {}: check that its folder can be written",
                crate::crash::tilde(&file)
            ),
        )),
        Err(why) => Err(unusable(why)),
    }
}

/// The compiler this cig trusts, when it trusts one: what the native
/// key's file records, read as a run reads it.
pub fn trusted() -> Option<Trusted> {
    read_record()?.trusted
}

/// Why a compiler's file is not started with nobody asking
/// ([`unasked_mark`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unstarted {
    /// No program lies there: nothing, something that is no plain file,
    /// a file nobody may execute, or one that cannot be asked about.
    NotThere,
    /// A program lies there, and another user could put another in its
    /// place: what says so, as the rest of a sentence about the path.
    Others(&'static str),
}

/// What says that somebody other than this user can write the file or
/// folder with this metadata, as far as one `stat` tells: it belongs to
/// another user than this one and root; anyone may write it; or its
/// group may, and the group is not this process's own. `None` where
/// nothing says so.
///
/// A write bit for this process's own group passes: a system that gives
/// each user a group of their own leaves that bit on every file the user
/// makes (a umask of 002), and one `stat` cannot tell such a group from
/// one with other members.
#[cfg(unix)]
fn others_write(_path: &Path, meta: &fs::Metadata, folder: bool) -> Option<&'static str> {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: both take nothing and cannot fail.
    let (user, group) = unsafe { (libc::geteuid(), libc::getegid()) };
    let mode = meta.mode();
    match folder {
        _ if meta.uid() != user && meta.uid() != 0 => Some(match folder {
            false => "belongs to another user",
            true => "lies in a folder that belongs to another user",
        }),
        false if mode & 0o002 != 0 => Some("can be written by anyone"),
        true if mode & 0o002 != 0 => Some("lies in a folder anyone can write"),
        false if mode & 0o020 != 0 && meta.gid() != group => {
            Some("can be written by a group that is not yours")
        }
        true if mode & 0o020 != 0 && meta.gid() != group => {
            Some("lies in a folder a group that is not yours can write")
        }
        _ => None,
    }
}

/// On Windows the same question is asked of the file's or folder's owner
/// and its DACL ([`others_by_list`]). A list that cannot be read is no
/// answer, and a compiler nobody asked for is not started on no answer.
#[cfg(windows)]
fn others_write(path: &Path, _meta: &fs::Metadata, folder: bool) -> Option<&'static str> {
    match super::winacl::list_of(path) {
        Ok(read) => others_by_list(&read.user, &read.owner, read.list.as_deref(), folder),
        Err(_) => Some(match folder {
            false => "has an access list that cannot be read",
            true => "lies in a folder whose access list cannot be read",
        }),
    }
}

#[cfg(not(any(unix, windows)))]
fn others_write(_path: &Path, _meta: &fs::Metadata, _folder: bool) -> Option<&'static str> {
    None
}

/// One entry of a Windows access list (DACL), as far as the question who
/// may write reads it.
#[cfg(any(windows, test))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ace {
    /// The entry's kind: 0 allows, 1 denies; every other kind is one this
    /// does not read (an entry for a kind of object, one with a condition).
    pub kind: u8,
    /// Its flags. `0x08` is "inherit only": the entry is handed on to what
    /// is made beneath a folder and says nothing of the folder itself.
    pub flags: u8,
    /// The rights it gives or takes.
    pub mask: u32,
    /// Whose it is, as a SID's string; empty for a kind that is not read.
    pub sid: String,
}

/// What says that somebody other than this user can write a file or a
/// folder on Windows, by its `owner` and the entries of its DACL (`list`;
/// `None` where it has none, which lets everyone do everything). `None`
/// where nothing says so.
///
/// **Who is not "somebody other":** this user; the administrators and the
/// system, as root on Unix; the service that installs Windows' own files;
/// and the two names that stand for an object's owner in a list.
///
/// **What counts as writing:** for a file, writing or appending to it,
/// deleting it, and changing its list or its owner; for a folder also
/// adding a file or a folder and deleting what is in it. Reading and
/// running do not count: a compiler under `Program Files`, which every
/// user may read and run, passes.
///
/// A deny takes rights away and gives none, so it is passed over: the
/// answer is then stricter than the system's and never looser. An entry
/// of a kind this does not read is no answer, and that is a refusal.
#[cfg(any(windows, test))]
pub fn others_by_list(
    user: &str,
    owner: &str,
    list: Option<&[Ace]>,
    folder: bool,
) -> Option<&'static str> {
    /// The administrators, the system, the installer's service, and the
    /// owner's two stand-ins (CREATOR OWNER, OWNER RIGHTS).
    const OURS: [&str; 5] = [
        "S-1-5-32-544",
        "S-1-5-18",
        "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464",
        "S-1-3-0",
        "S-1-3-4",
    ];
    /// Write data or add a file (0x2), append or add a folder (0x4),
    /// delete (0x1_0000), change the list (0x4_0000) or the owner
    /// (0x8_0000), and the two generic rights that hold those
    /// (GENERIC_ALL, GENERIC_WRITE).
    const WRITES: u32 = 0x2 | 0x4 | 0x1_0000 | 0x4_0000 | 0x8_0000 | 0x1000_0000 | 0x4000_0000;
    /// And for a folder, deleting what is in it.
    const DELETE_CHILD: u32 = 0x40;
    const INHERIT_ONLY: u8 = 0x08;
    let ours = |sid: &str| sid.eq_ignore_ascii_case(user) || OURS.contains(&sid);
    let say = |file: &'static str, around: &'static str| match folder {
        false => Some(file),
        true => Some(around),
    };
    if !ours(owner) {
        return say(
            "belongs to another user",
            "lies in a folder that belongs to another user",
        );
    }
    let Some(list) = list else {
        return say(
            "can be written by anyone",
            "lies in a folder anyone can write",
        );
    };
    let writes = match folder {
        false => WRITES,
        true => WRITES | DELETE_CHILD,
    };
    for ace in list.iter().filter(|ace| ace.flags & INHERIT_ONLY == 0) {
        match ace.kind {
            0 if ace.mask & writes != 0 && !ours(&ace.sid) => {
                return say(
                    "can be written by others than you, the administrators and the system",
                    "lies in a folder that others than you, the administrators and the system can write",
                );
            }
            0 | 1 => {}
            _ => {
                return say(
                    "has an access list with an entry cig does not read",
                    "lies in a folder whose access list has an entry cig does not read",
                );
            }
        }
    }
    None
}

/// The mark of the compiler at `path`, where a process nobody asked for
/// may start it (decision 0009), and the path to start it by: a program
/// lies there (a plain file that somebody may execute), and neither the
/// file nor the folder it lies in can be written by anyone but this user
/// and root ([`others_write`]). Two `stat`s: the file's, which is also
/// where the mark comes from, and the folder's.
///
/// **A link is followed before it is judged.** Where `path` names a
/// link, the file and the folder that are checked are the ones the link
/// ends at, through every link on the way (the system's own resolving of
/// the name), and the link's own folder is checked too: whoever can
/// write that one can put another link there. The path that comes back
/// is then the one the checks were made on, and that is what is started,
/// so a link pointed elsewhere after the look starts nothing else. For a
/// name that is no link the path is `path` itself.
///
/// A compiler started with nobody asking runs as this user the moment a
/// script's run finds its profile settled. Where another user can
/// replace its file, that start is theirs to cause, so such a file is
/// left to `cig cherry warm`, which a person types.
///
/// Not asked: the folders further up the path (a folder on the way that
/// is itself a link among them), and whether this process's own group
/// has other members.
pub fn unasked_mark(path: &Path) -> Result<(Mark, PathBuf), Unstarted> {
    let named = fs::symlink_metadata(path).map_err(|_| Unstarted::NotThere)?;
    let folder_of = |file: &Path| {
        let folder = file.parent()?;
        (!folder.as_os_str().is_empty()).then(|| folder.to_path_buf())
    };
    let folder_passes = |folder: &Path| {
        let around = fs::metadata(folder).map_err(|_| Unstarted::NotThere)?;
        match others_write(folder, &around, true) {
            Some(why) => Err(Unstarted::Others(why)),
            None => Ok(()),
        }
    };
    // The file the name leads to, and what the system says of it: for a
    // plain name, what it said already.
    let (start, meta) = match named.file_type().is_symlink() {
        false => (path.to_path_buf(), named),
        true => {
            folder_passes(&folder_of(path).ok_or(Unstarted::NotThere)?)?;
            let real = fs::canonicalize(path).map_err(|_| Unstarted::NotThere)?;
            let meta = fs::symlink_metadata(&real).map_err(|_| Unstarted::NotThere)?;
            (real, meta)
        }
    };
    if !meta.is_file() {
        return Err(Unstarted::NotThere);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 == 0 {
            return Err(Unstarted::NotThere);
        }
    }
    if let Some(why) = others_write(&start, &meta, false) {
        return Err(Unstarted::Others(why));
    }
    folder_passes(&folder_of(&start).ok_or(Unstarted::NotThere)?)?;
    #[cfg(not(windows))]
    let mark = Mark::of_meta(&meta).map_err(|_| Unstarted::NotThere)?;
    // Windows' mark has a part the answer above does not hold: it is read
    // from the file itself.
    #[cfg(windows)]
    let mark = Mark::of(&start).map_err(|_| Unstarted::NotThere)?;
    Ok((mark, start))
}

/// The maker of the compiler this cig trusts, where the file at `compiler`
/// with the mark `mark` is that compiler as it was accepted: the record
/// names this path and this mark. `None` for any other file: one at
/// another path, one put at the trusted path since, and every file where
/// no compiler is trusted. Whose marks a kept profile hands to the
/// compiler at `compiler` is this maker's, and nobody's where there is
/// none ([`super::profiles::Judging`]).
pub fn maker_at(compiler: &Path, mark: &Mark) -> Option<[u8; cache::MAKER_LEN]> {
    trusted()
        .filter(|trusted| trusted.path == compiler && trusted.knows(mark))
        .map(|trusted| trusted.maker)
}

/// Record that the compiler whose maker is `maker`, whose file at `path`
/// has the mark `mark`, is the one this cig trusts: from then on an entry
/// loads only where its header names `maker`, and only while the file at
/// `path`, where there is one, has that mark. `path` is absolute: a run
/// asks about it from whatever folder it is started in.
///
/// Where the record already says exactly this, nothing is written.
/// Otherwise a private temporary file in the keys directory, holding the
/// same 32 bytes of key and then the compiler, is flushed to the disk and
/// renamed over the native key's file: a reader has the old record or the
/// new one, whole, and so does the disk after a crash. What followed the
/// key before, a compiler or bytes this cig does not read, is replaced.
/// Where there is no key yet one is made first ([`record_or_new`]).
///
/// Returns the maker trusted before, where there was one and it was
/// another: the trust moved, and the entries that one made are no longer
/// used ([`entries_of`] counts them).
pub fn trust(
    maker: &[u8; cache::MAKER_LEN],
    mark: Mark,
    path: &Path,
) -> io::Result<Option<[u8; cache::MAKER_LEN]>> {
    trust_as(maker, mark, path, None, false)
}

/// [`trust`], for a process nobody asked for (decision 0009): it records
/// the compiler where none is trusted yet, where the trusted one lies at
/// this same `path` (a newer file there is that compiler updated), and
/// where nothing lies at the trusted one's path any more (cig was put
/// into another folder). Where a compiler does lie at another path that
/// the record names, nothing is written and this is an error: moving the
/// trust away from it is a person's act, which `cig cherry warm` is.
///
/// The record is read and then written, as [`trust`] does it: a `warm`
/// by hand that trusts another path between the two is written over.
/// That `warm` then finds its entry made by a compiler no longer trusted
/// and says so.
pub fn trust_unasked(
    maker: &[u8; cache::MAKER_LEN],
    mark: Mark,
    path: &Path,
) -> io::Result<Option<[u8; cache::MAKER_LEN]>> {
    trust_as(maker, mark, path, None, true)
}

/// [`trust`], with what the compiler's file hashed to and answered
/// (`stored`, kept beside the maker: [`Stored`]); with `same_path`, as
/// [`trust_unasked`] does it, only where no compiler is trusted, or the
/// trusted one lies at `path` or nowhere any more.
///
/// **The marks.** Where the record already trusts this maker at this
/// path, `mark` becomes its last mark and the one before it is kept
/// behind it, [`MARKS`] in all, the oldest going: the same bytes under
/// another mark are the same compiler. Another maker, or another path,
/// starts with this mark alone. What was stored stays where nothing new
/// is given for the same maker.
pub fn trust_as(
    maker: &[u8; cache::MAKER_LEN],
    mark: Mark,
    path: &Path,
    stored: Option<&Stored>,
    same_path: bool,
) -> io::Result<Option<[u8; cache::MAKER_LEN]>> {
    let refused = |what: &'static str| io::Error::new(io::ErrorKind::InvalidInput, what);
    if !path.is_absolute() {
        return Err(refused("the compiler's path is not absolute"));
    }
    let record = record_or_new()?;
    let stored = stored.filter(|stored| stored.said.len() <= MAX_STORED_ANSWER);
    let said = match &record.trusted {
        Some(now) if now.maker == *maker && now.path == path => {
            let mut older: Vec<Mark> = std::iter::once(now.mark)
                .chain(now.older.iter().copied())
                .filter(|seen| *seen != mark)
                .collect();
            older.truncate(MARKS - 1);
            Trusted {
                maker: *maker,
                mark,
                path: path.to_path_buf(),
                older,
                stored: stored.cloned().or_else(|| now.stored.clone()),
            }
        }
        _ => Trusted {
            maker: *maker,
            mark,
            path: path.to_path_buf(),
            older: Vec::new(),
            stored: stored.cloned(),
        },
    };
    if record.trusted.as_ref() == Some(&said) {
        return Ok(None);
    }
    let lies_elsewhere =
        |now: &Trusted| now.path != path && unasked_mark(&now.path) != Err(Unstarted::NotThere);
    if same_path && record.trusted.as_ref().is_some_and(lies_elsewhere) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "this cig trusts a compiler at another path, and only cig cherry warm moves that",
        ));
    }
    let bytes = record_bytes(&record.key, Some(&said))
        .ok_or_else(|| refused("the compiler's path is longer than 4096 bytes"))?;
    let dir = super::seal::ensure_keys_dir().map_err(io::Error::other)?;
    let unique = modcache::nonce().ok_or_else(|| io::Error::other("no random number"))?;
    let tmp = dir.join(format!(".{KEY_FILE}.{unique}"));
    let written = modcache::private_file(&tmp).and_then(|mut file| {
        file.write_all(&bytes)?;
        file.sync_all()
    });
    let placed = written.and_then(|()| fs::rename(&tmp, dir.join(KEY_FILE)));
    if placed.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    placed?;
    Ok(record
        .trusted
        .map(|before| before.maker)
        .filter(|before| before != maker))
}

/// The one process that warms scripts with nobody asking, for this home:
/// an exclusive lock on `tin/native/warming.lock`, tried and never waited
/// for. `Ok(None)` where another process holds it: the caller then ends
/// quietly, and a later run asks again. The lock goes with the handle,
/// so a process that is killed holds nothing after it, and no later one
/// has a stale marker to take over.
///
/// A lock that cannot be taken is not a lock that is held: where the
/// folder or the file cannot be made, or the file system has no such
/// lock (`ENOLCK` or `ENOSYS` on some network homes), this is an error
/// with the system's reason, and the caller counts a try and says so in
/// `cig doctor`. Taken for "another is at work", it would have every
/// settled run start a process that ends at once, for good.
pub fn warming() -> io::Result<Option<fs::File>> {
    modcache::private_dirs()
        .recursive(true)
        .create(super::tin::dir())?;
    modcache::own_dir(&root())?;
    super::lock::try_lock_file(&root().join(WARMING_LOCK))
}

/// Wait until nobody holds [`warming`]: for the process that a run starts while the one that it
/// asked with before is there still, at work or at its end. `false` where that takes too long.
/// Nobody is told whose turn it is, so this looks again and again: soon at first, since one at its
/// end takes a millisecond, and then some forty times for a compile of a second.
pub fn wait_until_free() -> bool {
    let began = Instant::now();
    let mut pause = Duration::from_micros(200);
    while matches!(warming(), Ok(None)) {
        if began.elapsed() > WAITS_TO_WARM {
            return false;
        }
        std::thread::sleep(pause);
        pause = (2 * pause).min(Duration::from_millis(25));
    }
    true
}

/// What the note for `cig doctor` says where a process set out the last
/// time it may and no verdict was written over that: it was stopped
/// each time before it was done ([`note_failure`]).
pub const STOPPED_THRICE: &str = "stopped before it was done three times";

/// What the last process that warmed unasked failed on
/// ([`last_failure`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    /// When, in seconds since 1970.
    pub when: u64,
    /// The compiler's path.
    pub compiler: String,
    /// The script's path.
    pub script: String,
    /// What failed, in one line.
    pub what: String,
}

/// A value as one line of the failure's file holds it: no control
/// character, and no more than 1,024 characters.
fn one_line(value: &str) -> String {
    value
        .chars()
        .filter(|c| !c.is_control())
        .take(1024)
        .collect()
}

/// Keep what a process that warmed unasked failed on, for `cig doctor`:
/// `what` failed, on `script`, with the compiler at `compiler`, now. One
/// file, `tin/native/last-failure`, which the next failure replaces and
/// a success with the same compiler removes ([`forget_failure`]).
/// Written under a private temporary name and renamed into place.
/// Nothing reads it but `cig doctor`, and no run says anything of it.
pub fn note_failure(compiler: &Path, script: &Path, what: &str) -> io::Result<()> {
    let when = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let text = format!(
        "{FAILURE_START}\n{when}\n{}\n{}\n{}\n",
        one_line(&compiler.to_string_lossy()),
        one_line(&script.to_string_lossy()),
        one_line(what)
    );
    modcache::private_dirs()
        .recursive(true)
        .create(super::tin::dir())?;
    modcache::own_dir(&root())?;
    let unique = modcache::nonce().ok_or_else(|| io::Error::other("no random number"))?;
    let tmp = root().join(format!(".{LAST_FAILURE}.{unique}.tmp"));
    let written = modcache::private_file(&tmp).and_then(|mut f| f.write_all(text.as_bytes()));
    let placed = written.and_then(|()| fs::rename(&tmp, root().join(LAST_FAILURE)));
    if placed.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    placed
}

/// The failure [`note_failure`] kept, where one is kept and reads: a
/// plain file of this cig's own form, at most 8 KiB of it.
pub fn last_failure() -> Option<Failure> {
    let path = root().join(LAST_FAILURE);
    if !fs::symlink_metadata(&path).ok()?.file_type().is_file() {
        return None;
    }
    let mut text = String::new();
    modcache::open_plain(&path)
        .ok()?
        .take(MAX_FAILURE)
        .read_to_string(&mut text)
        .ok()?;
    let mut lines = text.lines();
    if lines.next()? != FAILURE_START {
        return None;
    }
    let when = lines.next()?.parse().ok()?;
    let mut line = || lines.next().map(one_line);
    Some(Failure {
        when,
        compiler: line()?,
        script: line()?,
        what: line()?,
    })
}

/// Remove the kept failure where it is of the compiler at `compiler`:
/// that compiler has since answered a script and the answer was taken.
/// A failure of another compiler stays.
pub fn forget_failure(compiler: &Path) {
    let same = last_failure()
        .is_some_and(|failure| failure.compiler == one_line(&compiler.to_string_lossy()));
    if same {
        let _ = fs::remove_file(root().join(LAST_FAILURE));
    }
}

/// An entry that is there: its file, open, the path it was opened by, and
/// its header as read (not yet trusted).
pub struct Found {
    file: fs::File,
    path: PathBuf,
    header: Header,
    /// The file's first [`HEADER_LEN`] bytes as [`find`] read them: the
    /// header's MAC is checked over these, and [`Found::head`] takes no
    /// file that starts otherwise.
    head: [u8; HEADER_LEN],
}

/// The entry for `module`, when one is there: one `stat` of its path, and
/// `None` when there is none. On a hit the file is opened and its first 304
/// bytes read; a head that does not parse, whose versions are not this
/// cig's ([`this_cig`]), that names another machine, another name or
/// another module, or whose lengths are not the file's, is `None`. With
/// raised rights nothing is looked for at all.
pub fn find(module: &[u8; 32]) -> Option<Found> {
    find_as(module, crate::program::privileged())
}

/// [`find`], told whether the process runs with more than its caller's
/// rights. Private: only [`find`] says what the process's rights are,
/// and only this module's tests say otherwise.
fn find_as(module: &[u8; 32], raised: bool) -> Option<Found> {
    if raised {
        return None;
    }
    let arch = Arch::host()?;
    let name = name_of(module, arch);
    let path = path_of(&name);
    // The one question a module with no entry costs.
    if !fs::symlink_metadata(&path).ok()?.file_type().is_file() {
        return None;
    }
    let mut file = modcache::open_plain(&path).ok()?;
    let mut head = [0u8; HEADER_LEN];
    file.read_exact(&mut head).ok()?;
    // The magic, the format and the limits on the two counts.
    let (header, _) = Header::parse(&head).ok()?;
    // Plain values first: the versions, then the machine.
    if this_cig().differs(&header.versions).is_some() || header.arch != arch {
        return None;
    }
    if header.name != name || header.module != *module {
        return None;
    }
    if file.metadata().ok()?.len() != entry_len(&header) {
        return None;
    }
    Some(Found {
        file,
        path,
        header,
        head,
    })
}

/// How long the file of an entry with this header is. `Header::parse` held
/// both counts to their limits, so the sum cannot overflow.
fn entry_len(header: &Header) -> u64 {
    HEADER_LEN as u64 + u64::from(header.rows) * ROW_LEN as u64 + header.section_len
}

/// Fill `buf` from `file` at `at`. On Unix the read is positioned: it
/// neither uses nor moves the handle's own place, so two reads through
/// one handle cannot cross. Elsewhere it is a seek and a read, which
/// share the handle's place: of two at once either may come short or
/// take the other's bytes, and what either took is still held to its
/// MAC.
fn read_at(file: &fs::File, buf: &mut [u8], at: u64) -> io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::FileExt::read_exact_at(file, buf, at)
    }
    #[cfg(not(unix))]
    {
        use std::io::Seek;
        let mut file = file;
        file.seek(io::SeekFrom::Start(at))?;
        file.read_exact(buf)
    }
}

/// An entry's head, read and checked with no byte of its code: the header
/// [`find`] compared, every row, and the section's tables, all of which
/// passed the header's MAC under this machine's native key; with the path
/// of the entry's file and the key, for the unit and the bodies.
///
/// Only [`Found::head`] makes one: its fields are private and it has no
/// other constructor. It is not `Clone`, and it has no `Debug`: it holds
/// the key. Holding a `Head` is therefore the proof that its rows and its
/// tables were checked, and a body or the unit is checked against the row
/// held here ([`Head::body`], [`Head::unit`]), never against anything read
/// from the file later.
///
/// It holds no descriptor: the file it was read from is closed before the
/// head is given out, and opened again, by its path, for each read.
pub struct Head {
    /// The path [`find`] opened the entry's file by. A body and the unit
    /// are read from whatever plain file lies there when they are asked
    /// for, and only bytes that pass the MAC of a row held here are
    /// given out.
    path: PathBuf,
    /// The native key, read once.
    key: [u8; 32],
    /// The entry's name, from the header.
    name: [u8; 32],
    /// Where the section starts in the file: after the header and the
    /// rows.
    code_at: u64,
    /// The file's rows, which are the tables' extents
    /// ([`cache::extents`]): the row of the entries' unit first, exactly
    /// when the tables hold an entry, and then a row a body, in the order
    /// of the tables' bodies.
    rows: Vec<Row>,
    /// The section's own tables.
    tables: Tables,
}

impl Found {
    /// What the header says the entry was built from and by: the hash of
    /// the profile bytes its compiler was handed, and that compiler. As
    /// read: it is to be believed only of an entry whose head passed
    /// ([`Found::head`], whose MAC covers the header).
    pub fn built(&self) -> ([u8; cache::PROFILE_LEN], [u8; cache::MAKER_LEN]) {
        (self.header.profile, self.header.maker)
    }

    /// The generator the header names, as read, like [`Found::built`].
    pub(crate) fn generator(&self) -> &str {
        &self.header.versions.generator
    }

    /// Which build this is: the header's MAC, which covers every byte of
    /// the entry. The same answer of the same compiler to the same profile
    /// is the same build, made again or not. As read, like
    /// [`Found::built`]: who writes another one here has a script timed
    /// from the start and nothing more.
    pub(crate) fn build(&self) -> crate::pace::Build {
        let mac = self
            .head
            .get(HEAD_LEN..)
            .and_then(|mac| mac.try_into().ok());
        mac.unwrap_or(crate::pace::NO_BUILD)
    }

    /// What the header says made the code, the length of the section,
    /// and the file's modified time: for `cig run --explain-tiers` and
    /// nothing else. As read, like [`Found::built`]. The time is when
    /// the entry was installed or, where a load found it a day old and
    /// moved its time ([`modcache::touch_if_old`]), that load: the entry
    /// was made then or before. (The file's birth would say exactly
    /// when. It is not asked for: std's reader of it keeps a message in
    /// the binary whose address the loader settles at every start of
    /// every command.)
    pub fn made(&self) -> (String, u64, Option<std::time::SystemTime>) {
        let written = self.file.metadata().and_then(|meta| meta.modified()).ok();
        (
            self.header.versions.generator.clone(),
            self.header.section_len,
            written,
        )
    }

    /// How many rows the header says: a row a body, and one more when
    /// the entry holds the entries' unit. Trusted for nothing, and not
    /// the count of bodies where there is a unit: that is
    /// [`Head::bodies`], of tables that passed.
    pub fn bodies(&self) -> usize {
        self.header.rows as usize
    }

    /// The head, checked, through the handle [`find`] opened. First the
    /// compiler: the native key's file is read, and the entry is refused
    /// where that file trusts no compiler, where the header's maker is
    /// not the trusted one, where a file lies at the trusted compiler's
    /// path whose mark is not the recorded one ([`Mark::of`]) or that
    /// cannot be asked about, and where nothing lies there and a
    /// compiler is found where `cig cherry warm` looks for one. Where
    /// nothing lies there and none is found, the entry goes on.
    /// Then the entry, under the key that read gave: that the
    /// file is still exactly as long as its header says and still starts
    /// with the header `find` compared; that the rows lie end to end from
    /// the code's first byte, none empty; the header's MAC, over the
    /// header as `find` read it, the rows and the part of the section
    /// that is not code; and then that the tables are ones this cig runs
    /// from the tin (they parse, they are for this machine and for the
    /// header's module, their rule is [`Rule::Loops`], and the rows are
    /// their extents as [`cache::extents`] gives them: the entries' unit
    /// first when the tables hold an entry, every entry inside it, then a
    /// row a body). `None` on any failure, with nothing said.
    ///
    /// What the tables' entries are entries of is not held here: that
    /// every one is for a function of the module, with that function's
    /// parameter count, is `cig cherry warm`'s to check before it
    /// installs and the load's to check against the module it runs.
    ///
    /// No byte of code is read. The header and the rows are one read
    /// from the file's first byte and the tables part is another, from
    /// where the rows say the code ends.
    ///
    /// Moves the file's time forward when it is a day old, as the module
    /// cache does, so the sweep can tell an entry in use.
    ///
    /// The file is closed before this returns, whatever it returns: the
    /// head keeps the path, and no descriptor.
    pub fn head(self) -> Option<Head> {
        let (head, _, meta, file) = self.checked()?;
        modcache::touch_if_old(&file, &meta);
        Some(head)
    }

    /// [`Found::head`] with the file's time left as it is: for a command
    /// that says what is kept and does not use it (`cig cherry why`).
    pub fn looked_at(self) -> Option<Head> {
        self.checked().map(|(head, ..)| head)
    }

    /// What [`Found::head`] checks, and beside the head three things: the
    /// bytes the tables were parsed from, which are what the section has
    /// after its code and passed the header's MAC (the tests' whole read
    /// puts the bodies before them);
    /// the file's times as they were before any read, for the mark; and
    /// the open file, for the mark too, which the caller closes. On a
    /// failure the file is closed here.
    fn checked(self) -> Option<(Head, Vec<u8>, fs::Metadata, fs::File)> {
        let Found {
            file,
            path,
            header,
            head,
        } = self;
        // The compiler first, before anything more of the entry is read:
        // plain values, and one `stat`. The key comes with the record,
        // and is used last.
        let Record { key, trusted } = read_record()?;
        let trusted = trusted?;
        if header.maker != trusted.maker {
            return None;
        }
        match Mark::of(&trusted.path) {
            // The trusted compiler, where it was and as it was.
            Ok(now) if trusted.knows(&now) => {}
            // Nothing lies there. A compiler found where `warm` looks is
            // one no `warm` has accepted, in another place than the
            // last; with none found, a compiler that is gone has fixed
            // nothing.
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) =>
            {
                if crate::cherry::compiler().is_some() {
                    return None;
                }
            }
            // A file with another mark is a compiler put there since,
            // which no `warm` has accepted; one that cannot be asked
            // about is not known to be anything.
            _ => return None,
        }
        // The file is as long as its header says, now as when it was
        // found: one that has grown since is not this entry.
        let meta = file.metadata().ok()?;
        if meta.len() != entry_len(&header) {
            return None;
        }
        // Both lengths are the header's, which `find` held to the entry's
        // limits.
        let section_len = usize::try_from(header.section_len).ok()?;
        let rows_len = header.rows as usize * ROW_LEN;
        // The header again and the rows, in one read: a file rewritten in
        // place since it was found, under another header rightly signed
        // over the same rows and tables, is not the entry `find` compared.
        let mut start = vec![0u8; HEADER_LEN + rows_len];
        read_at(&file, &mut start, 0).ok()?;
        let (again, row_bytes) = start.split_at_checked(HEADER_LEN)?;
        if again != head.as_slice() {
            return None;
        }
        let code_at = start.len() as u64;

        // The lengths: the rows lie end to end from the code's first
        // byte, none empty.
        let mut rows = Vec::with_capacity(header.rows as usize);
        let mut code_len: u32 = 0;
        for row in row_bytes.chunks_exact(ROW_LEN) {
            // The format's own reader of a row: its fourth word is 0 or 1.
            let row = Row::parse(row).ok()?;
            if row.offset != code_len || row.len == 0 {
                return None;
            }
            code_len = code_len.checked_add(row.len)?;
            rows.push(row);
        }

        // What the section holds after its code, and no room for the code: a
        // buffer as long as the whole section, for one of 100 KB, had the
        // system clear 2 MB for it.
        let mut tables_part = vec![0u8; section_len.checked_sub(code_len as usize)?];
        read_at(&file, &mut tables_part, code_at + u64::from(code_len)).ok()?;

        // The MAC, last of what is compared. `blake3::Hash` compares in
        // constant time.
        let (said, mac) = head.split_at(HEAD_LEN);
        if header_mac(&key, said, row_bytes, &tables_part)
            != blake3::Hash::from_bytes(mac.try_into().ok()?)
        {
            return None;
        }

        // The rows and the tables part are now what one `install` wrote
        // under this header. What is left is that the tables are ones
        // this cig runs from the tin, and that the rows are the tables'
        // extents: when the tables hold an entry the first row is the
        // unit's, from the code's first byte to the first body, and row
        // `i + 1` is body `i`; when they hold none, row `i` is body `i`.
        let tables = Tables::parse_end(&tables_part, header.section_len).ok()?;
        if tables.arch != header.arch
            || tables.module != header.module
            || tables.rule != Rule::Loops
            || tables.code_len != code_len
            || !cache::extents(&tables)
                .ok()?
                .into_iter()
                .eq(rows.iter().map(|row| (row.func, row.offset, row.len)))
        {
            return None;
        }
        // At most one body is there to be tried, and never the unit.
        cache::tried_of(&rows).ok()?;
        let head = Head {
            path,
            key,
            name: header.name,
            code_at,
            rows,
            tables,
        };
        Some((head, tables_part, meta, file))
    }
}

impl Head {
    /// The section's tables.
    pub fn tables(&self) -> &Tables {
        &self.tables
    }

    /// How many bodies the entry has: a row each.
    pub fn bodies(&self) -> usize {
        self.tables.bodies.len()
    }

    /// How many typed entries the tables hold.
    pub fn entries(&self) -> usize {
        self.tables.entries.len()
    }

    /// The function whose body is there to be tried, where the entry holds
    /// one (decision 0023): no rule asked for that body, and a run keeps the
    /// function on its bytecode until it has timed both. The head was made
    /// only of rows of which at most one says so, and never the unit's.
    pub fn tries(&self) -> Option<u32> {
        self.rows.iter().find(|row| row.tried).map(|row| row.func)
    }

    /// How many of the head's rows lie before the bodies': the unit's
    /// one, when the tables hold an entry, and none when they do not.
    /// The head was made only of rows that are its tables' extents.
    fn rows_before_bodies(&self) -> usize {
        usize::from(!self.tables.entries.is_empty())
    }

    /// The bytes of one row's extent: the file at the head's path opened
    /// as [`find`] opened it (a link is refused, what is not a plain file
    /// is refused and never waited on), read from where the row says and
    /// as many bytes as it says, in one positioned read, and closed; then
    /// the bytes checked against the row's MAC (the entry's name, the
    /// row's function, offset and length, the bytes). `None` when there
    /// is no such file to open or no descriptor to open it with, for a
    /// read that comes short, and for bytes that do not pass. `row` is
    /// one this head holds.
    ///
    /// Nothing is asked of the file but those bytes: not its length, its
    /// header or its rows. Whether it is the file the head was read from
    /// does not matter and is not looked into; whether the bytes are the
    /// ones this entry was signed with at this place is what the MAC
    /// says, and the row it is in has been in memory since the head was
    /// made.
    fn extent(&self, row: &Row) -> Option<Vec<u8>> {
        // At most the code's length, which the head held to the section's.
        let mut code = vec![0u8; row.len as usize];
        {
            let file = modcache::open_plain(&self.path).ok()?;
            read_at(&file, &mut code, self.code_at + u64::from(row.offset)).ok()?;
            // Closed here, before the MAC and before anything is made of
            // the bytes: no descriptor outlives the read.
        }
        let place = (row.func, row.offset, row.len);
        if row_mac(&self.key, &self.name, place, &code) != blake3::Hash::from_bytes(row.mac) {
            return None;
        }
        Some(code)
    }

    /// The entries' unit: its bytes read from the entry's file, opened
    /// for this read and closed after it, at the code's first byte, as
    /// many as the unit's row says, in one positioned read, and checked
    /// against the unit's row's MAC. The
    /// row is the one this head holds, which passed the header's MAC
    /// when the head was made: nothing read now says what the bytes have
    /// to be. `None` when the entry has no unit (its tables hold no
    /// entry), when its file is gone or cannot be opened, on a read that
    /// comes short, or when the bytes do not pass.
    ///
    /// What is read is the unit's extent and nothing beside it: no body's
    /// bytes are read, and the unit passes or fails whatever they are.
    pub fn unit(&self) -> Option<CheckedUnit> {
        if self.rows_before_bodies() == 0 {
            return None;
        }
        // The first row is the unit's: it starts the code.
        let row = self.rows.first()?;
        let code = self.extent(row)?;
        Some(CheckedUnit {
            code,
            tables: Tables {
                arch: self.tables.arch,
                module: self.tables.module,
                code_len: row.len,
                entries: self.tables.entries.clone(),
                sites: self.tables.sites.clone(),
                bodies: Vec::new(),
                rule: self.tables.rule,
            },
        })
    }

    /// Body `index`, by its place in [`Head::tables`]' bodies, which
    /// gives its row (row `index`, or row `index + 1` when the entry has
    /// a unit, whose row is first): its bytes read from the entry's
    /// file, opened for this read and closed after it, from where its
    /// row says and as many as its row says,
    /// and checked against its row's MAC (the entry's name, the row's
    /// function, offset and length, the bytes). The row is the one this
    /// head holds, which passed the header's MAC when the head was made:
    /// nothing read now says what the bytes have to be. `None` for no
    /// such body, a file that is gone or cannot be opened, a read that
    /// comes short, or bytes that do not pass.
    ///
    /// So an entry that was replaced by another entry of the module, or
    /// removed, after the head was taken gives no body from then on; one
    /// replaced by the same bytes gives them.
    ///
    /// What is read is that body's extent and nothing beside it, so a
    /// body passes or fails alone.
    pub fn body(&self, index: usize) -> Option<CheckedBody> {
        // A body of the tables first: `index` is then below the count of
        // bodies, and the sum below cannot overflow.
        let said = self.tables.bodies.get(index)?;
        let row = self.rows.get(index + self.rows_before_bodies())?;
        let code = self.extent(row)?;
        Some(CheckedBody {
            code,
            tables: Tables {
                arch: self.tables.arch,
                module: self.tables.module,
                code_len: row.len,
                entries: Vec::new(),
                sites: Vec::new(),
                bodies: vec![cig_native::Body {
                    func: said.func,
                    offset: 0,
                    resumes: said.resumes.clone(),
                    calls: said.calls.clone(),
                }],
                rule: self.tables.rule,
            },
        })
    }
}

/// One body's code, every byte of which passed its row's MAC under this
/// machine's native key, and tables that hold that body alone: the head's
/// machine, module and rule, the body's length for the code's, no entry,
/// no site, and the one body at offset 0 with the function, the resume
/// points and the calls in place the head's tables give it.
///
/// Only [`Head::body`] makes one, and nothing else can: its fields are
/// private and it has no other constructor, no `Clone` and no `Debug`.
/// Holding a `CheckedBody` is the proof that its bytes were checked, and
/// the buffer it owns is the one that was read and hashed.
pub struct CheckedBody {
    code: Vec<u8>,
    tables: Tables,
}

impl CheckedBody {
    /// The body's bytes, as [`install`] was given them.
    pub fn code(&self) -> &[u8] {
        &self.code
    }

    /// Tables for this body alone, at offset 0.
    pub fn tables(&self) -> &Tables {
        &self.tables
    }
}

/// The unit's code, every byte of which passed its row's MAC under this
/// machine's native key, and tables that hold the unit alone: the head's
/// machine, module, rule, entries and sites, the unit's length for the
/// code's, and no body. Every entry's offset is inside that code: the
/// head was made only of tables whose entries all lie in the unit.
///
/// Only [`Head::unit`] makes one, and nothing else can: its fields are
/// private and it has no other constructor, no `Clone` and no `Debug`.
/// Holding a `CheckedUnit` is the proof that its bytes were checked, and
/// the buffer it owns is the one that was read and hashed.
pub struct CheckedUnit {
    code: Vec<u8>,
    tables: Tables,
}

impl CheckedUnit {
    /// The unit's bytes, as [`install`] was given them: the section's
    /// code from its first byte to its first body.
    pub fn code(&self) -> &[u8] {
        &self.code
    }

    /// Tables for the unit alone: every entry and site, and no body.
    pub fn tables(&self) -> &Tables {
        &self.tables
    }
}

/// Stops the build when a type named in it is `Clone` or `Debug`. Each
/// type is asked for a trait that everything has once, and that a type
/// which is `Clone`, or `Debug`, has a second time: with two to pick
/// from the compiler cannot say which is meant, and says so.
macro_rules! neither_clone_nor_debug {
    ($($proof:ty),+ $(,)?) => {
        const _: fn() = || {
            trait Neither<Which> {
                fn held() {}
            }
            impl<T: ?Sized> Neither<()> for T {}
            #[allow(dead_code)]
            struct Cloned;
            impl<T: ?Sized + Clone> Neither<Cloned> for T {}
            #[allow(dead_code)]
            struct Printed;
            impl<T: ?Sized + std::fmt::Debug> Neither<Printed> for T {}
            $(let _ = <$proof as Neither<_>>::held;)+
        };
    };
}

// The proof types stay what they are. A copy of one would be a second
// proof nothing checked for, and a printed one would print the key or
// stand in for the bytes it holds.
neither_clone_nor_debug!(Head, CheckedBody, CheckedUnit);

fn refused(e: cache::CacheError) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, e)
}

/// An entry's file for `section`, under the name `module` and the
/// section's machine give it ([`name_of`]), with every MAC computed: a
/// row for each extent [`cache::extents`] gives, the entries' unit first
/// when the section has an entry. Refuses what the entry's format refuses:
/// a section whose code is not the entries' unit and then the bodies in
/// order, end to end, or with an entry outside the unit; more rows than an
/// entry holds; tables that are not the section's; a header that names
/// another module or machine than the section; and a version or generator
/// that is not text of the field's length. `profile` and `maker` are the
/// header's own fields, written as they are given. `tries` is the function
/// whose body is there to be tried: its row says so, and a function the
/// section has no body for is refused.
#[allow(clippy::too_many_arguments)]
fn entry_bytes(
    key: &[u8; 32],
    module: &[u8; 32],
    section: &[u8],
    tables: &Tables,
    made_by: &Versions,
    profile: &[u8; cache::PROFILE_LEN],
    maker: &[u8; cache::MAKER_LEN],
    tries: Option<u32>,
) -> io::Result<Vec<u8>> {
    let short = || {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "the tables are not the section's",
        )
    };
    let name = &name_of(module, tables.arch);
    let places = cache::extents(tables).map_err(refused)?;
    if let Some(func) = tries {
        let bodied = func != cache::UNIT && places.iter().any(|(of, _, _)| *of == func);
        if !bodied {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the section has no body for the function that is to be tried",
            ));
        }
    }
    let header = Header {
        versions: made_by.clone(),
        arch: tables.arch,
        rows: u32::try_from(places.len())
            .map_err(|_| refused(cache::CacheError::TooMany("bodies")))?,
        module: *module,
        name: *name,
        section_len: section.len() as u64,
        profile: *profile,
        maker: *maker,
    };
    let head = header.to_bytes().map_err(refused)?;
    let (code, tables_part) = section
        .split_at_checked(tables.code_len as usize)
        .ok_or_else(short)?;
    let mut rows = Vec::with_capacity(places.len());
    let mut row_bytes = Vec::with_capacity(places.len() * ROW_LEN);
    for place in places {
        let (func, offset, len) = place;
        let extent = code
            .get(offset as usize..offset as usize + len as usize)
            .ok_or_else(short)?;
        let row = Row {
            func,
            offset,
            len,
            tried: tries == Some(func),
            mac: *row_mac(key, name, place, extent).as_bytes(),
        };
        row_bytes.extend_from_slice(&row.to_bytes());
        rows.push(row);
    }
    let mac = *header_mac(key, &head, &row_bytes, tables_part).as_bytes();
    Entry {
        header,
        mac,
        rows,
        section: section.to_vec(),
    }
    .to_bytes()
    .map_err(refused)
}

/// Install the entry for `module` from a section already accepted, with
/// `tables` the section's own, `made_by` what the compiler said of
/// itself and `maker` which compiler it is: makes the native key if there
/// is none, computes the MACs,
/// writes a private temporary file in the entry's folder and renames it
/// over the entry. The entry's rows are the section's extents
/// ([`cache::extents`]): one for the typed entries' unit when the section
/// has an entry, then one a body. The entry is named for the section's
/// machine. Returns the entry's length in the tin, in bytes.
///
/// `made_by.generator` has to say something: the entry's format holds no
/// empty text, so [`this_cig`]'s own answer is refused as it stands.
///
/// `maker` is the caller's word for the compiler, written into the header
/// as it is given. Installing trusts nothing: a run uses the entry only
/// where `maker` is the compiler [`trust`] recorded, so an entry
/// installed under a maker this cig does not trust is there and is a
/// miss.
///
/// The entry says its code was compiled from no profile
/// ([`cache::NO_PROFILE`]); [`install_from`] is for code that was.
pub fn install(
    module: &[u8; 32],
    section: &[u8],
    tables: &Tables,
    made_by: &Versions,
    maker: &[u8; cache::MAKER_LEN],
) -> io::Result<u64> {
    install_from(module, section, tables, made_by, &cache::NO_PROFILE, maker)
}

/// [`install`], for a section compiled from a profile: `profile` is the
/// BLAKE3 of the profile's bytes as the compiler was handed them, and the
/// entry's header records it, under the header's MAC with the rest
/// (decision 0008, section 8). It is the caller's word: the cache holds
/// it to nothing, and no read of an entry compares it. An entry is one a
/// module whatever it was compiled from, so this replaces an entry made
/// from another profile or from none.
pub fn install_from(
    module: &[u8; 32],
    section: &[u8],
    tables: &Tables,
    made_by: &Versions,
    profile: &[u8; cache::PROFILE_LEN],
    maker: &[u8; cache::MAKER_LEN],
) -> io::Result<u64> {
    install_trying(module, section, tables, made_by, profile, maker, None)
}

/// [`install_from`], for a section that holds a body no rule asked for
/// (decision 0023): `tries` is the function it is of, and the entry's row
/// for that body says that it is there to be tried. A run that loads the
/// entry keeps the function on its bytecode until it has timed both. The
/// word is under the header's MAC, so this entry is another build than the
/// same section installed with nothing to try. Refused: a function the
/// section has no body for.
pub fn install_trying(
    module: &[u8; 32],
    section: &[u8],
    tables: &Tables,
    made_by: &Versions,
    profile: &[u8; cache::PROFILE_LEN],
    maker: &[u8; cache::MAKER_LEN],
    tries: Option<u32>,
) -> io::Result<u64> {
    let name = name_of(module, tables.arch);
    let key = record_or_new()?.key;
    let bytes = entry_bytes(
        &key, module, section, tables, made_by, profile, maker, tries,
    )?;
    SHELF.place(&name, &bytes)?;
    Ok(bytes.len() as u64)
}

/// Remove the entry for `module` on this machine, if there is one.
pub fn remove(module: &[u8; 32]) -> io::Result<bool> {
    let Some(arch) = Arch::host() else {
        return Ok(false);
    };
    match fs::remove_file(path_of(&name_of(module, arch))) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// The entries and their size, for `cig tin`.
pub fn stats() -> Stats {
    SHELF.stats()
}

/// The hash of every module the module cache keeps, read from the
/// module's own header in each of its files, with no MAC checked: a wrong
/// answer here keeps or drops an entry and never runs one. The kept
/// profiles' sweep asks the same ([`super::profiles::sweep`]).
pub(super) fn kept_modules() -> HashSet<[u8; 32]> {
    let mut kept = HashSet::new();
    for (path, _) in modcache::files() {
        if !modcache::is_entry(&path) {
            continue;
        }
        let mut head = [0u8; modcache::HEADER_LEN + MODULE_HEADER_LEN];
        if modcache::open_plain(&path)
            .and_then(|mut f| f.read_exact(&mut head))
            .is_err()
        {
            continue;
        }
        let (cache_head, module_head) = head.split_at(modcache::HEADER_LEN);
        let refusal =
            u32_at(cache_head, 12).is_none_or(|flags| flags & modcache::FLAG_REFUSED != 0);
        if !cache_head.starts_with(&modcache::MAGIC) || refusal {
            continue;
        }
        if let Some(hash) = cig_bytecode::module_hash(module_head) {
            kept.insert(hash);
        }
    }
    kept
}

/// The header of the entry in the file at `path`, when its first bytes
/// are one's: read alone, with nothing checked that needs a key.
fn header_of(path: &Path) -> Option<Header> {
    let mut head = [0u8; HEADER_LEN];
    modcache::open_plain(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .ok()?;
    Header::parse(&head).ok().map(|(header, _)| header)
}

/// How many entries in the tin name `maker` as their compiler, the entry
/// for `but` (a module's hash) left out: counted from their headers
/// alone, with no MAC checked. It is what `cig cherry warm` says when the
/// trust moves away from `maker`: so many other scripts' native code is
/// not used until each is warmed again.
pub fn entries_of(maker: &[u8; cache::MAKER_LEN], but: &[u8; 32]) -> u64 {
    SHELF
        .files()
        .iter()
        .filter(|(path, _)| modcache::is_entry(path))
        .filter_map(|(path, _)| header_of(path))
        .filter(|header| header.maker == *maker && header.module != *but)
        .count() as u64
}

/// Is the file at `path` an entry a run of this cig could still load: its
/// head is an entry's, under the name its module and machine give it, made
/// for this cig, for a module that is kept, by the compiler this cig
/// trusts (`trusted`) where it trusts one? Read from its header alone.
///
/// The trusted compiler's own file is not asked about: one that changed
/// may be the same bytes put back, and the next `cig cherry warm` then
/// trusts the same maker again, with every entry it made still there.
fn still_loads(
    path: &Path,
    kept: &HashSet<[u8; 32]>,
    mine: &Versions,
    trusted: Option<&[u8; cache::MAKER_LEN]>,
) -> bool {
    let mut head = [0u8; HEADER_LEN];
    if modcache::open_plain(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .is_err()
    {
        return false;
    }
    let Ok((header, _)) = Header::parse(&head) else {
        return false;
    };
    let named = path.file_name().and_then(|n| n.to_str());
    named == Some(hex::encode(header.name).as_str())
        && header.name == name_of(&header.module, header.arch)
        && mine.differs(&header.versions).is_none()
        && kept.contains(&header.module)
        && trusted.is_none_or(|maker| header.maker == *maker)
}

/// What `cig tin gc` removes, run after the module cache's own sweep: an
/// entry whose module no kept module has any more; one not read for the
/// module cache's 30 days ([`modcache::KEEP`]); one whose header is not
/// this cig's; one made by another compiler than the one this cig trusts,
/// where it trusts one; a file that is no entry's head (an entry of an
/// earlier format is none), or lies under another name than its own; and
/// a temporary file older than an hour. Folders left
/// empty go too. Returns what was removed and what is left. Every entry is
/// safe to remove: `cig cherry warm` makes it again, and until then its
/// script runs on the bytecode. A run that has taken an entry keeps what
/// it has loaded, which is its own sealed copy, and is served nothing
/// more of an entry that is gone: a [`Head`] holds no descriptor, and a
/// body it cannot read is a function that runs its bytecode.
pub fn sweep() -> Stats {
    let kept = kept_modules();
    let mine = this_cig();
    let trusted = trusted().map(|trusted| trusted.maker);
    let swept =
        SHELF.sweep(|path, _, old| old || !still_loads(path, &kept, &mine, trusted.as_ref()));
    // Beside the entries' folders, what a note of a failure that was never
    // finished left behind ([`note_failure`]) goes after an hour.
    let root = root();
    if is_real_dir(&root) {
        for beside in fs::read_dir(&root).into_iter().flatten().flatten() {
            let path = beside.path();
            let old = is_failure_leftover(&path)
                && fs::symlink_metadata(&path)
                    .ok()
                    .filter(|meta| meta.file_type().is_file())
                    .and_then(|meta| modcache::age(&meta))
                    .is_some_and(|age| age > LEFTOVER_AFTER);
            if old {
                let _ = fs::remove_file(&path);
            }
        }
    }
    swept
}

/// A name [`note_failure`] writes under before it renames:
/// `.last-failure.<digits>.tmp`.
fn is_failure_leftover(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_prefix(".last-failure."))
        .and_then(|rest| rest.strip_suffix(".tmp"))
        .is_some_and(|unique| !unique.is_empty() && unique.bytes().all(|b| b.is_ascii_digit()))
}

// A section is made for the machine the tests run on, so they are built
// only where there is one.
#[cfg(all(test, any(target_arch = "x86_64", target_arch = "aarch64")))]
mod tests {
    use super::*;
    use cig_native::{Body, Section};
    use std::time::{Duration, SystemTime};

    /// A scratch state directory and keys directory for one test.
    struct Home {
        tmp: tempfile::TempDir,
        _lock: std::sync::MutexGuard<'static, ()>,
        old: [Option<std::ffi::OsString>; 2],
    }

    const VARS: [&str; 2] = ["CIGSCRIPT_HOME", "CIG_KEYS_DIR"];

    impl Home {
        fn new() -> Home {
            let lock = crate::burn::test_env_lock();
            let tmp = tempfile::tempdir().unwrap();
            let old = VARS.map(std::env::var_os);
            std::env::set_var("CIGSCRIPT_HOME", tmp.path().join("home"));
            std::env::set_var("CIG_KEYS_DIR", tmp.path().join("keys"));
            Home {
                tmp,
                _lock: lock,
                old,
            }
        }

        fn made(&self, name: &str) -> bool {
            fs::symlink_metadata(self.tmp.path().join(name)).is_ok()
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            for (name, old) in VARS.iter().zip(&self.old) {
                match old {
                    Some(v) => std::env::set_var(name, v),
                    None => std::env::remove_var(name),
                }
            }
        }
    }

    fn host() -> Arch {
        Arch::host().expect("the tests are built only for a machine with a code")
    }

    /// A section as `cig cherry warm` installs one: a body of 16 bytes for
    /// each of `funcs`, no entry, no site, the plan's rule. The code is
    /// never run; `fill` makes one section's bytes another's.
    fn section_of(module: [u8; 32], funcs: &[u32], fill: u8) -> Section {
        Section {
            arch: host(),
            module,
            code: (0..funcs.len() * 16)
                .map(|i| fill.wrapping_add(i as u8))
                .collect(),
            entries: Vec::new(),
            sites: Vec::new(),
            bodies: funcs
                .iter()
                .enumerate()
                .map(|(i, func)| Body {
                    func: *func,
                    offset: i as u32 * 16,
                    resumes: if i == 0 {
                        vec![0]
                    } else {
                        vec![0, 8 + i as u32]
                    },
                    calls: vec![],
                })
                .collect(),
            rule: Rule::Loops,
        }
    }

    fn written(section: &Section) -> (Vec<u8>, Tables) {
        let bytes = section.to_bytes().unwrap();
        let tables = Tables::parse(&bytes).unwrap();
        (bytes, tables)
    }

    /// What a compiler built for this cig says of itself.
    fn made_by() -> Versions {
        Versions {
            generator: "a-generator-1.0".to_string(),
            ..this_cig()
        }
    }

    /// The maker the tests' entries name: no compiler's.
    const MAKER: [u8; cache::MAKER_LEN] = [0x4D; cache::MAKER_LEN];

    /// The file the tests' record names as the trusted compiler: this
    /// test binary, which lies there as long as a test runs. A load asks
    /// about it once, finds it as it was trusted, and looks nowhere else.
    fn a_compiler() -> PathBuf {
        std::env::current_exe().expect("this test binary")
    }

    /// Trust that file under `maker`, as `cig cherry warm` trusts the
    /// compiler it accepted: the maker trusted before, where it moved.
    fn trust_as(maker: &[u8; cache::MAKER_LEN]) -> Option<[u8; cache::MAKER_LEN]> {
        let compiler = a_compiler();
        let mark = Mark::of(&compiler).expect("its mark");
        trust(maker, mark, &compiler).expect("trusted")
    }

    /// Trust the compiler the tests' entries name, as `cig cherry warm`
    /// does before it installs.
    fn trusting() {
        trust_as(&MAKER);
    }

    /// [`super::install`], as `cig cherry warm` gets there: the compiler
    /// is trusted, and then the entry is installed under its maker.
    fn install(
        module: &[u8; 32],
        section: &[u8],
        tables: &Tables,
        made_by: &Versions,
    ) -> io::Result<u64> {
        install_from(module, section, tables, made_by, &cache::NO_PROFILE)
    }

    /// [`super::install_from`], the same way.
    fn install_from(
        module: &[u8; 32],
        section: &[u8],
        tables: &Tables,
        made_by: &Versions,
        profile: &[u8; cache::PROFILE_LEN],
    ) -> io::Result<u64> {
        trusting();
        super::install_from(module, section, tables, made_by, profile, &MAKER)
    }

    /// Install a section of three bodies for `module`; its bytes and
    /// tables.
    fn installed(module: [u8; 32], fill: u8) -> (Vec<u8>, Tables) {
        let (bytes, tables) = written(&section_of(module, &[0, 2, 5], fill));
        install(&module, &bytes, &tables, &made_by()).unwrap();
        (bytes, tables)
    }

    fn entry_path(module: &[u8; 32]) -> PathBuf {
        path_of(&name_of(module, host()))
    }

    /// An entry read whole: the section's bytes and its tables, every
    /// byte of which passed a MAC. For these tests alone. A run takes an
    /// entry's head and then its bodies, one at a time, and nothing
    /// outside this module reads an entry whole or holds one of these.
    #[derive(Debug, Clone, PartialEq, Eq)]
    struct Checked {
        section: Vec<u8>,
        tables: Tables,
    }

    impl Checked {
        /// The section's bytes, as [`install`] was given them.
        fn section(&self) -> &[u8] {
            &self.section
        }

        /// The section's tables.
        fn tables(&self) -> &Tables {
            &self.tables
        }

        /// The section's bytes and its tables, apart.
        fn into_parts(self) -> (Vec<u8>, Tables) {
            (self.section, self.tables)
        }
    }

    impl Found {
        /// The whole entry, as the reads give it: the head
        /// ([`Found::head`]'s checks), then the unit when there is one
        /// ([`Head::unit`]) and every body ([`Head::body`]),
        /// joined with the tables part into the section's bytes. `None`
        /// on any failure. It is how the tests that were written for one
        /// read of a whole entry go through the two reads a run makes.
        ///
        /// Moves the file's time forward when it is a day old, and only
        /// for an entry that passed whole.
        fn read(&self) -> Option<Checked> {
            let found = Found {
                file: self.file.try_clone().ok()?,
                path: self.path.clone(),
                header: self.header.clone(),
                head: self.head,
            };
            let (head, tables_part, meta, file) = found.checked()?;
            let mut section = vec![0u8; head.tables.code_len as usize];
            section.extend_from_slice(&tables_part);
            if head.entries() > 0 {
                let unit = head.unit()?;
                section
                    .get_mut(..unit.code().len())?
                    .copy_from_slice(unit.code());
            }
            for (index, said) in head.tables.bodies.iter().enumerate() {
                let body = head.body(index)?;
                let at = said.offset as usize;
                section
                    .get_mut(at..at + body.code().len())?
                    .copy_from_slice(body.code());
            }
            modcache::touch_if_old(&file, &meta);
            Some(Checked {
                section,
                tables: head.tables,
            })
        }
    }

    fn read_back(module: &[u8; 32]) -> Option<(Vec<u8>, Tables)> {
        find(module)
            .and_then(|found| found.read())
            .map(Checked::into_parts)
    }

    fn set_age(path: &Path, age: Duration) {
        let f = fs::OpenOptions::new().write(true).open(path).unwrap();
        f.set_modified(SystemTime::now() - age).unwrap();
    }

    fn modified(path: &Path) -> SystemTime {
        fs::symlink_metadata(path).unwrap().modified().unwrap()
    }

    fn native_key() -> [u8; 32] {
        read_record().expect("the native key").key
    }

    /// An installed entry's file with its header changed by `change` and
    /// the header's MAC made again under the native key.
    fn with_header(file: &[u8], change: impl FnOnce(&mut Header)) -> Vec<u8> {
        let (mut header, _) = Header::parse(file).unwrap();
        let rows_end = HEADER_LEN + header.rows as usize * ROW_LEN;
        let tables = Tables::parse(&file[rows_end..]).unwrap();
        change(&mut header);
        let head = header.to_bytes().unwrap();
        let mac = header_mac(
            &native_key(),
            &head,
            &file[HEADER_LEN..rows_end],
            cache::tables_part(&file[rows_end..], &tables),
        );
        let mut out = file.to_vec();
        out[..HEAD_LEN].copy_from_slice(&head);
        out[HEAD_LEN..HEADER_LEN].copy_from_slice(mac.as_bytes());
        out
    }

    /// A real module: a script lowered as `cig run` lowers it.
    fn lowered(source: &str) -> Vec<u8> {
        let passes = crate::lower::cir::pass::level(crate::lower::DEFAULT_LEVEL);
        let m = crate::lower::bc::compile(source, "", &passes).expect("lowers");
        cig_bytecode::serialize_module(&m)
    }

    /// Keep a real module in the module cache under the key for `script`;
    /// the module's own hash.
    fn keep_module(script: &str, source: &str) -> [u8; 32] {
        let bytes = lowered(source);
        modcache::store(&modcache::key_for(script), &bytes, false).unwrap();
        cig_bytecode::module_hash(&bytes).unwrap()
    }

    const LOOP_A: &str = "roll total = 0\nfor n in [1, 2, 3] { total = total + n }\nexhale total\n";
    const LOOP_B: &str = "roll total = 1\nfor n in [4, 5] { total = total * n }\nexhale total\n";
    const LOOP_C: &str = "roll words = [\"a\", \"b\"]\nfor w in words { exhale w }\n";

    #[test]
    fn the_name_is_a_hash_of_the_module_the_interface_and_the_machine() {
        let _home = Home::new();
        let module = [7u8; 32];
        let mut said = b"cig native cache 1\0".to_vec();
        said.extend_from_slice(&module);
        said.extend_from_slice(&cig_native::INTERFACE.to_le_bytes());
        said.extend_from_slice(&Arch::X86_64.as_u32().to_le_bytes());
        // And the system's number, where a name has one.
        if cfg!(windows) {
            said.extend_from_slice(&WINDOWS.to_le_bytes());
        } else if cfg!(target_os = "macos") {
            said.extend_from_slice(&MACOS.to_le_bytes());
        }
        let name = name_of(&module, Arch::X86_64);
        assert_eq!(name, *blake3::hash(&said).as_bytes());
        // Linux's name is the one without a system, as it always was;
        // each of the other two has its own.
        let here = if cfg!(windows) {
            Some(WINDOWS)
        } else if cfg!(target_os = "macos") {
            Some(MACOS)
        } else {
            None
        };
        assert_eq!(name, name_on(&module, Arch::X86_64, here));
        let names = [None, Some(WINDOWS), Some(MACOS)].map(|s| name_on(&module, Arch::X86_64, s));
        assert!(names[0] != names[1] && names[1] != names[2] && names[0] != names[2]);
        assert_ne!(
            name,
            name_of(&module, Arch::Aarch64),
            "the machine is in it"
        );
        assert_ne!(
            name,
            name_of(&[8u8; 32], Arch::X86_64),
            "the module is in it"
        );
        let hex = hex::encode(name);
        assert_eq!(
            path_of(&name),
            crate::burn::tin::dir()
                .join("native")
                .join(&hex[..2])
                .join(&hex)
        );
    }

    #[test]
    fn an_installed_entry_is_found_and_read() {
        let _home = Home::new();
        let module = [3u8; 32];
        let (bytes, tables) = written(&section_of(module, &[0, 2, 5], 1));
        let len = install(&module, &bytes, &tables, &made_by()).unwrap();
        let path = entry_path(&module);
        assert_eq!(len, fs::metadata(&path).unwrap().len(), "what it returns");
        assert_eq!(
            len as usize,
            HEADER_LEN + 3 * ROW_LEN + bytes.len(),
            "a header, a row a body and the section"
        );
        let found = find(&module).expect("the entry is where its name says");
        assert_eq!(found.bodies(), 3);
        let (section, read_tables) = found.read().expect("it reads").into_parts();
        assert_eq!(section, bytes);
        assert_eq!(read_tables, tables);
        assert_eq!(
            found.read().map(Checked::into_parts),
            Some((bytes, tables)),
            "and reads again"
        );
        assert_eq!(stats().entries, 1);
        assert_eq!(stats().bytes, len);
        assert!(remove(&module).unwrap());
        assert!(find(&module).is_none());
        assert!(!remove(&module).unwrap(), "nothing left to remove");
    }

    #[test]
    fn a_module_with_no_entry_costs_one_stat_and_makes_nothing() {
        let home = Home::new();
        assert!(find(&[1u8; 32]).is_none());
        assert!(!remove(&[1u8; 32]).unwrap());
        assert_eq!(stats(), Stats::default());
        assert_eq!(sweep(), Stats::default());
        assert!(
            !home.made("home") && !home.made("keys"),
            "a miss left something behind"
        );
        // Beside another module's entry too: nothing is made for the miss.
        installed([2u8; 32], 1);
        let before = stats();
        assert!(find(&[1u8; 32]).is_none());
        assert_eq!(stats(), before);
        let other = entry_path(&[1u8; 32]);
        assert!(fs::symlink_metadata(&other).is_err());
        assert!(
            other.parent().unwrap() == entry_path(&[2u8; 32]).parent().unwrap()
                || fs::symlink_metadata(other.parent().unwrap()).is_err(),
            "the miss made its folder"
        );
    }

    #[test]
    fn any_changed_byte_of_an_entry_is_a_miss() {
        let _home = Home::new();
        let module = [3u8; 32];
        let (bytes, tables) = installed(module, 1);
        let path = entry_path(&module);
        let good = fs::read(&path).unwrap();
        for at in 0..good.len() {
            for bit in 0..8 {
                let mut bad = good.clone();
                bad[at] ^= 1 << bit;
                fs::write(&path, &bad).unwrap();
                assert!(
                    read_back(&module).is_none(),
                    "bit {bit} of byte {at} changed and still read"
                );
            }
        }
        fs::write(&path, &good[..good.len() - 1]).unwrap();
        assert!(read_back(&module).is_none(), "cut short and still read");
        let mut longer = good.clone();
        longer.push(0);
        fs::write(&path, &longer).unwrap();
        assert!(read_back(&module).is_none(), "a byte added and still read");
        // An entry that grows after it was found is refused by the read.
        fs::write(&path, &good).unwrap();
        let found = find(&module).expect("whole again");
        fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .and_then(|mut f| f.write_all(&[0]))
            .unwrap();
        assert!(found.read().is_none(), "grown since it was found");
        fs::write(&path, &good).unwrap();
        assert_eq!(read_back(&module), Some((bytes, tables)));
    }

    /// Each body's MAC stands for that body alone, and it is the header's
    /// MAC over the rows that says which bodies are this entry's: a body
    /// signed for one entry of a module does not pass in another.
    #[test]
    fn a_body_signed_for_another_entry_of_the_module_is_a_miss() {
        let _home = Home::new();
        let module = [3u8; 32];
        let path = entry_path(&module);
        // Two entries for one module, laid out alike: other code, and
        // other places to enter the second body at.
        let one = section_of(module, &[0, 2, 5], 1);
        let mut two = section_of(module, &[0, 2, 5], 101);
        two.bodies[1].resumes = vec![0, 12];
        let mut files = Vec::new();
        for section in [&one, &two] {
            let (bytes, tables) = written(section);
            install(&module, &bytes, &tables, &made_by()).unwrap();
            assert_eq!(read_back(&module), Some((bytes, tables)));
            files.push(fs::read(&path).unwrap());
        }
        let (first, second) = (&files[0], &files[1]);
        assert_eq!(first.len(), second.len());
        let rows = HEADER_LEN..HEADER_LEN + 3 * ROW_LEN;
        let code = rows.end..rows.end + 3 * 16;
        // The second body alone: its row and its code.
        let mut mixed = first.clone();
        let row = rows.start + ROW_LEN..rows.start + 2 * ROW_LEN;
        let body = code.start + 16..code.start + 32;
        mixed[row.clone()].copy_from_slice(&second[row]);
        mixed[body.clone()].copy_from_slice(&second[body]);
        fs::write(&path, &mixed).unwrap();
        assert!(read_back(&module).is_none(), "one body of another entry");
        // Every body: the other entry's rows and code under this header
        // and these tables.
        let mut mixed = first.clone();
        mixed[rows.clone()].copy_from_slice(&second[rows]);
        mixed[code.clone()].copy_from_slice(&second[code]);
        fs::write(&path, &mixed).unwrap();
        assert!(read_back(&module).is_none(), "the bodies of another entry");
        fs::write(&path, first).unwrap();
        assert!(read_back(&module).is_some());
    }

    #[test]
    fn an_entry_built_for_another_cig_is_a_miss_before_any_mac() {
        let _home = Home::new();
        let module = [3u8; 32];
        let (bytes, tables) = installed(module, 1);
        let path = entry_path(&module);
        let good = fs::read(&path).unwrap();
        type Change = fn(&mut Header);
        let changes: [(&str, Change); 7] = [
            ("interface", |h| h.versions.interface += 1),
            ("section", |h| h.versions.section += 1),
            ("bytecode", |h| h.versions.bytecode += 1),
            ("lower_version", |h| h.versions.lower_version += 1),
            ("lower_level", |h| h.versions.lower_level += 1),
            ("built_for", |h| h.versions.built_for.push_str("-next")),
            ("arch", |h| {
                h.arch = match h.arch {
                    Arch::X86_64 => Arch::Aarch64,
                    Arch::Aarch64 => Arch::X86_64,
                }
            }),
        ];
        for (what, change) in changes {
            fs::write(&path, with_header(&good, change)).unwrap();
            assert!(
                find(&module).is_none(),
                "another {what} and still found, its MAC made again"
            );
        }
        // The generator is recorded and not compared: the same change
        // there, with the MAC made the same way, is found and reads.
        fs::write(
            &path,
            with_header(&good, |h| h.versions.generator.push_str("-next")),
        )
        .unwrap();
        assert_eq!(read_back(&module), Some((bytes, tables)));
        // And without the MAC made again it is found and does not read.
        let mut unsigned = good.clone();
        unsigned[144] ^= 1;
        fs::write(&path, &unsigned).unwrap();
        assert!(find(&module).is_some_and(|found| found.read().is_none()));
    }

    /// An entry of another system is never loaded here (cig-script#349):
    /// installed under the name another system gives the module, it is
    /// not found; put under this system's name with the other's name
    /// inside, its MAC made again, it is refused.
    #[test]
    fn an_entry_of_another_system_is_not_found_and_is_refused() {
        let _home = Home::new();
        let mine = [3u8; 32];
        installed(mine, 1);
        let path = entry_path(&mine);
        let good = fs::read(&path).unwrap();
        assert!(find(&mine).is_some(), "this system's own is found");
        let here = name_of(&mine, host());
        let others: Vec<[u8; 32]> = [None, Some(WINDOWS), Some(MACOS)]
            .into_iter()
            .map(|system| name_on(&mine, host(), system))
            .filter(|name| *name != here)
            .collect();
        assert_eq!(
            others.len(),
            2,
            "two other systems, each with a name of its own"
        );
        for other in others {
            // As another system installs it: under its name, with its
            // name inside. Nothing lies under this system's name.
            fs::remove_file(&path).unwrap();
            let theirs = path_of(&other);
            fs::create_dir_all(theirs.parent().unwrap()).unwrap();
            fs::write(&theirs, with_header(&good, |h| h.name = other)).unwrap();
            assert!(find(&mine).is_none(), "another system's entry was found");
            // The same file under this system's name: its header names
            // another system.
            fs::copy(&theirs, &path).unwrap();
            assert!(
                find(&mine).is_none(),
                "an entry whose header names another system was taken"
            );
            fs::remove_file(&theirs).unwrap();
            fs::write(&path, &good).unwrap();
            assert!(find(&mine).is_some());
        }
    }

    #[test]
    fn an_entry_under_another_name_is_a_miss() {
        let _home = Home::new();
        let (mine, other) = ([3u8; 32], [4u8; 32]);
        installed(mine, 1);
        // Moved to another module's place: the name inside says whose it is.
        let to = entry_path(&other);
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::copy(entry_path(&mine), &to).unwrap();
        assert!(find(&other).is_none());
        // An entry for the right module that says another name, its MAC
        // made again.
        let path = entry_path(&mine);
        let good = fs::read(&path).unwrap();
        fs::write(
            &path,
            with_header(&good, |h| h.name = name_of(&other, host())),
        )
        .unwrap();
        assert!(find(&mine).is_none(), "another name inside and still found");
        // And one under the right name that says another module.
        fs::write(&path, with_header(&good, |h| h.module = other)).unwrap();
        assert!(
            find(&mine).is_none(),
            "another module inside and still found"
        );
        fs::write(&path, &good).unwrap();
        assert!(read_back(&mine).is_some());
    }

    #[test]
    fn read_refuses_a_section_this_cig_does_not_run_from_the_tin() {
        let _home = Home::new();
        let plain = |n: u8| section_of([n; 32], &[0, 2], 1);
        let mut every = plain(3);
        every.rule = Rule::Every;
        let mut none = plain(4);
        none.rule = Rule::None;
        for (what, section) in [("the rule for tests", every), ("no rule", none)] {
            let (bytes, tables) = written(&section);
            // Rightly signed: `install` signs what the format takes.
            install(&section.module, &bytes, &tables, &made_by()).unwrap();
            let found = find(&section.module).expect("it is an entry of this cig's");
            assert!(found.read().is_none(), "a section with {what} was read");
        }
        let (bytes, tables) = written(&plain(5));
        install(&[5; 32], &bytes, &tables, &made_by()).unwrap();
        assert_eq!(read_back(&[5; 32]), Some((bytes, tables)));
    }

    #[test]
    fn install_refuses_what_an_entry_cannot_say() {
        let home = Home::new();
        let module = [3u8; 32];
        let (bytes, tables) = written(&section_of(module, &[0, 2], 1));
        let refused = |r: io::Result<u64>| {
            assert_eq!(r.unwrap_err().kind(), io::ErrorKind::InvalidInput);
        };
        // This cig's own answer has no generator, and an entry holds no
        // empty text.
        refused(install(&module, &bytes, &tables, &this_cig()));
        // A header for another module than the section's footer names.
        refused(install(&[4u8; 32], &bytes, &tables, &made_by()));
        // Tables that are not the section's.
        let (_, others) = written(&section_of(module, &[0, 2, 5], 1));
        refused(install(&module, &bytes, &others, &made_by()));
        let mut shifted = tables.clone();
        shifted.bodies[1].offset = 8;
        refused(install(&module, &bytes, &shifted, &made_by()));
        assert!(!home.made("home"), "a refused install wrote to the tin");
        assert!(find(&module).is_none());
    }

    #[test]
    fn the_key_is_a_file_of_its_own() {
        let home = Home::new();
        let keys = home.tmp.path().join("keys");
        let module = [3u8; 32];
        // The module cache's key is made by its own first store, and that
        // makes no native key.
        modcache::store(&modcache::key_for("aa"), &lowered(LOOP_A), false).unwrap();
        assert!(fs::symlink_metadata(keys.join(KEY_FILE)).is_err());
        installed(module, 1);
        let native = fs::read(keys.join(KEY_FILE)).unwrap();
        let modules = fs::read(keys.join(modcache::KEY_FILE)).unwrap();
        // The key, and then the compiler the install's `warm` trusted.
        assert_eq!(
            native.len(),
            KEY_LEN + TRUST_LEN + a_compiler().as_os_str().len()
        );
        assert_ne!(
            native[..KEY_LEN],
            modules,
            "the module key is not the native key"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let mode = |name: &str| fs::metadata(keys.join(name)).unwrap().mode() & 0o7777;
            assert_eq!(mode(KEY_FILE), 0o600);
            assert_eq!(mode(KEY_FILE), mode(modcache::KEY_FILE));
        }
        // A second install uses the key that is there.
        installed([4u8; 32], 2);
        assert_eq!(fs::read(keys.join(KEY_FILE)).unwrap(), native);
        // An entry verifies under the native key alone: with the module
        // key in its place nothing reads, and `find`, which reads no key,
        // still finds.
        fs::write(keys.join(KEY_FILE), &modules).unwrap();
        assert!(find(&module).is_some_and(|found| found.read().is_none()));
        fs::remove_file(keys.join(KEY_FILE)).unwrap();
        assert!(find(&module).is_some_and(|found| found.read().is_none()));
        // The key is never replaced under an entry: the next install makes
        // a new one, and the old entry stays a miss until it is installed
        // again.
        installed([5u8; 32], 3);
        assert!(read_back(&[5u8; 32]).is_some());
        assert!(read_back(&module).is_none());
        assert_eq!(
            fs::read(keys.join(modcache::KEY_FILE)).unwrap(),
            modules,
            "the module key was written"
        );
    }

    #[test]
    fn an_entry_says_which_function_is_there_to_be_tried() {
        let _home = Home::new();
        let module = [0x54u8; 32];
        let (bytes, tables) = written(&section_of(module, &[0, 2, 5], 1));
        trusting();
        let install = |tries: Option<u32>| {
            let profile = &cache::NO_PROFILE;
            super::install_trying(&module, &bytes, &tables, &made_by(), profile, &MAKER, tries)
        };
        // An entry as it always was has nothing to try.
        install(None).unwrap();
        let plain = find(&module).expect("the entry");
        let plain_build = plain.build();
        assert_eq!(plain.head().expect("its head").tries(), None);
        // With one named, the head says which, every body still reads and
        // passes its own MAC, and the entry is another build: a script
        // is timed anew with it.
        for func in [0u32, 2, 5] {
            install(Some(func)).unwrap();
            let found = find(&module).expect("the entry");
            assert_ne!(found.build(), plain_build, "{func}");
            let head = found.head().expect("its head");
            assert_eq!(head.tries(), Some(func));
            assert_eq!(head.tables(), &tables);
            assert!((0..3).all(|index| head.body(index).is_some()), "{func}");
            assert_eq!(read_back(&module), Some((bytes.clone(), tables.clone())));
        }
        // A function the section has no body for is refused, and so is the
        // number that names the entries' unit: the entry that is there
        // stays.
        for func in [1u32, 3, 6, cache::UNIT] {
            let refused = install(Some(func)).unwrap_err();
            assert_eq!(refused.kind(), io::ErrorKind::InvalidInput, "{func}");
            let head = find(&module).and_then(Found::head).expect("its head");
            assert_eq!(head.tries(), Some(5), "{func}");
        }
        // A row changed in place to say so is not what the header's MAC is
        // over: no head.
        install(None).unwrap();
        let path = entry_path(&module);
        let mut file = fs::read(&path).unwrap();
        file[HEADER_LEN + 12] = 1;
        fs::write(&path, &file).unwrap();
        assert!(find(&module).and_then(Found::head).is_none());
    }

    #[test]
    fn install_replaces_an_entry_whole() {
        let _home = Home::new();
        let module = [3u8; 32];
        let first = written(&section_of(module, &[0, 2, 5], 1));
        let second = written(&section_of(module, &[0, 2, 5], 101));
        install(&module, &first.0, &first.1, &made_by()).unwrap();
        // A reader that found the first entry takes the first entry's
        // head after the second is in its place, and no body under it:
        // the bodies are read where the second entry now lies. It reads
        // one entry whole or none, never some of each.
        let early = find(&module).expect("the first entry");
        install(&module, &second.0, &second.1, &made_by()).unwrap();
        assert!(
            early.read().is_none(),
            "a head of one and bodies of another"
        );
        let head = early.head().expect("the head of the entry it found");
        assert_eq!(head.tables(), &first.1);
        assert!((0..3).all(|index| head.body(index).is_none()));
        assert_eq!(read_back(&module).as_ref(), Some(&second));
        // Readers while the entry is replaced over and over: each finds an
        // entry and reads one of the two, whole, or none where the entry
        // was replaced between its head and a body.
        let stop = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|scope| {
            let readers: Vec<_> = (0..2)
                .map(|_| {
                    scope.spawn(|| {
                        let mut reads = 0u32;
                        while !stop.load(std::sync::atomic::Ordering::Relaxed) || reads == 0 {
                            let read = read_back(&module);
                            assert!(
                                read.is_none()
                                    || read.as_ref() == Some(&first)
                                    || read.as_ref() == Some(&second),
                                "a read during a replace was neither entry"
                            );
                            reads += 1;
                        }
                        reads
                    })
                })
                .collect();
            for round in 0..40 {
                let (bytes, tables) = if round % 2 == 0 { &first } else { &second };
                install(&module, bytes, tables, &made_by()).unwrap();
            }
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            for reader in readers {
                assert!(reader.join().unwrap() > 0);
            }
        });
        // With the replacing over, the entry reads whole: the last one
        // installed.
        assert_eq!(read_back(&module).as_ref(), Some(&second));
        let shard = entry_path(&module).parent().unwrap().to_path_buf();
        let left: Vec<_> = fs::read_dir(&shard)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(
            left,
            [entry_path(&module).file_name().unwrap().to_os_string()],
            "the entry alone is left in its folder"
        );
    }

    #[test]
    fn the_sweep_removes_an_entry_whose_module_is_gone_and_keeps_one_that_is_kept() {
        let _home = Home::new();
        let stays = keep_module("aa", LOOP_A);
        let goes = keep_module("ab", LOOP_B);
        let orphan = [9u8; 32];
        assert_ne!(stays, goes);
        let kept_len = HEADER_LEN as u64 + 3 * ROW_LEN as u64 + installed(stays, 1).0.len() as u64;
        installed(goes, 2);
        installed(orphan, 3);
        // A refusal is not a module, whatever its text holds where a
        // module's hash would lie.
        let refusal = [b'r'; 64];
        modcache::store_refusal(
            &modcache::key_for("ac"),
            std::str::from_utf8(&refusal).unwrap(),
        )
        .unwrap();
        installed([b'r'; 32], 4);
        assert_eq!(stats().entries, 4);

        let first = sweep();
        assert_eq!((first.removed, first.entries), (2, 2));
        assert!(read_back(&stays).is_some() && read_back(&goes).is_some());
        assert!(find(&orphan).is_none() && find(&[b'r'; 32]).is_none());

        fs::remove_file(modcache::path_of(&modcache::key_for("ab"))).unwrap();
        let second = sweep();
        assert_eq!(
            second,
            Stats {
                entries: 1,
                bytes: kept_len,
                removed: 1,
                removed_bytes: kept_len,
            }
        );
        assert!(find(&goes).is_none(), "its module is gone and it stayed");
        assert!(
            read_back(&stays).is_some(),
            "its module is kept and it went"
        );
        assert_eq!(stats().entries, 1);
    }

    #[test]
    fn the_sweep_removes_an_entry_unread_for_thirty_days_and_one_of_another_cig() {
        let _home = Home::new();
        let fresh = keep_module("aa", LOOP_A);
        let unread = keep_module("ab", LOOP_B);
        let theirs = keep_module("ac", LOOP_C);
        let in_use = keep_module("ad", "exhale 1\n");
        let long = modcache::KEEP + Duration::from_secs(60);
        installed(fresh, 1);
        installed(unread, 2);
        set_age(&entry_path(&unread), long);
        // Made for another version of cig: found by no run of this one.
        let (bytes, tables) = written(&section_of(theirs, &[0], 3));
        let other_cig = Versions {
            built_for: "0.0.1".to_string(),
            ..made_by()
        };
        install(&theirs, &bytes, &tables, &other_cig).unwrap();
        assert!(find(&theirs).is_none());
        // As old as the unread one, and read since: reading is what keeps it.
        installed(in_use, 4);
        set_age(&entry_path(&in_use), long);
        assert!(read_back(&in_use).is_some(), "an old entry still reads");
        // A file under an entry's name that is no entry, a write that never
        // finished, and one in flight.
        let shard = entry_path(&fresh).parent().unwrap().to_path_buf();
        let junk = shard.join(hex::encode([0xEEu8; 32]));
        fs::write(&junk, "not an entry").unwrap();
        let name = hex::encode(name_of(&fresh, host()));
        let stale = shard.join(format!(".{name}.456.tmp"));
        let in_flight = shard.join(format!(".{name}.123.tmp"));
        fs::write(&stale, "half").unwrap();
        fs::write(&in_flight, "half").unwrap();
        set_age(&stale, Duration::from_secs(2 * 3600));

        let swept = sweep();
        assert_eq!((swept.removed, swept.entries), (3, 2));
        assert!(read_back(&fresh).is_some() && read_back(&in_use).is_some());
        assert!(find(&unread).is_none(), "unread for 30 days and it stayed");
        assert!(
            fs::symlink_metadata(entry_path(&theirs)).is_err(),
            "another cig's and it stayed"
        );
        assert!(!junk.exists() && !stale.exists());
        assert!(in_flight.exists(), "a write in flight is left alone");
        assert_eq!(sweep().removed, 0, "nothing more to take");
    }

    /// A file's bytes and time, to see that nothing touched it.
    fn print_of(path: &Path) -> (Vec<u8>, SystemTime) {
        (fs::read(path).unwrap(), modified(path))
    }

    #[test]
    fn the_sweep_touches_nothing_outside_its_folder() {
        let home = Home::new();
        let long = modcache::KEEP + Duration::from_secs(60);
        let module = keep_module("aa", LOOP_A);
        installed(module, 1);
        installed([9u8; 32], 2);
        let tin = crate::burn::tin::dir();
        let entry_name = hex::encode([0xEEu8; 32]);
        // Under `modules/`: the kept module, and a file under an entry's
        // name that is neither cache's. Beside `native/`: the same two
        // shapes. In a real shard of the cache: a file under another name.
        let kept = modcache::path_of(&modcache::key_for("aa"));
        let in_modules = kept.parent().unwrap().join(&entry_name);
        let beside = tin.join(&entry_name);
        let beside_tmp = tin.join(format!(".{entry_name}.7.tmp"));
        let stray = entry_path(&module).parent().unwrap().join("README");
        // Only Unix adds a link's files to the list.
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut outside = vec![
            kept,
            in_modules,
            beside,
            beside_tmp,
            stray.clone(),
            home.tmp.path().join("keys").join(KEY_FILE),
            home.tmp.path().join("keys").join(modcache::KEY_FILE),
        ];
        // A folder elsewhere, linked in as a shard, holding the cache's
        // own names.
        #[cfg(unix)]
        {
            let elsewhere = home.tmp.path().join("elsewhere");
            fs::create_dir_all(&elsewhere).unwrap();
            std::os::unix::fs::symlink(&elsewhere, root().join("zz")).unwrap();
            outside.push(elsewhere.join(&entry_name));
            outside.push(elsewhere.join(format!(".{entry_name}.7.tmp")));
        }
        for path in &outside {
            if !path.exists() {
                fs::write(path, "someone's").unwrap();
            }
            set_age(path, long);
        }
        let before: Vec<_> = outside.iter().map(|p| print_of(p)).collect();
        // Every one of them but `moved` is as it was.
        let untouched = |moved: Option<&Path>| {
            outside
                .iter()
                .zip(&before)
                .filter(|(path, _)| Some(path.as_path()) != moved)
                .all(|(path, print)| path.exists() && print_of(path) == *print)
        };

        assert_eq!(stats().entries, 2, "only the cache's own are counted");
        let swept = sweep();
        assert_eq!((swept.removed, swept.entries), (1, 1), "the orphan alone");
        assert!(
            untouched(None),
            "the sweep changed a file that is not its own"
        );
        assert!(read_back(&module).is_some());

        // The same with a link where the cache's own folder goes: nothing
        // behind it is counted, removed or tidied away.
        #[cfg(unix)]
        {
            let elsewhere = home.tmp.path().join("elsewhere");
            fs::remove_file(root().join("zz")).unwrap();
            fs::rename(root(), home.tmp.path().join("moved")).unwrap();
            fs::create_dir_all(elsewhere.join("ab")).unwrap();
            fs::create_dir_all(elsewhere.join("cd")).unwrap();
            let theirs = elsewhere.join("ab").join(&entry_name);
            fs::write(&theirs, "someone's").unwrap();
            set_age(&theirs, long);
            std::os::unix::fs::symlink(&elsewhere, root()).unwrap();
            assert_eq!(stats(), Stats::default());
            assert_eq!(sweep(), Stats::default());
            assert!(theirs.exists() && elsewhere.join("cd").is_dir());
            // The stray file went aside with the folder it was in.
            assert!(untouched(Some(&stray)));
        }
    }

    #[test]
    fn nothing_is_looked_for_with_raised_rights() {
        let _home = Home::new();
        let module = [3u8; 32];
        installed(module, 1);
        let path = entry_path(&module);
        // Old enough that a read would move its time forward.
        set_age(&path, Duration::from_secs(3 * 24 * 3600));
        let before = modified(&path);
        assert!(find_as(&module, true).is_none());
        assert_eq!(modified(&path), before, "its time moved");
        // The same entry, without them: found, read, and marked as in use.
        assert!(find_as(&module, false).is_some_and(|found| found.read().is_some()));
        assert!(modified(&path) > before);
    }

    /// The folder the helper below marks its lookups in.
    #[cfg(target_os = "linux")]
    const LOOKUPS_VAR: &str = "CIG_TEST_NATIVE_LOOKUPS";

    /// Not a test of its own: the test below runs it as a child under
    /// `strace`, in a scratch home. Before and after each lookup it asks
    /// for a name that does not exist, so the trace can be cut there.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "a helper the test beside it runs as a child, under strace"]
    fn helper_lookups() {
        let Some(dir) = std::env::var_os(LOOKUPS_VAR) else {
            return;
        };
        let mark = |n: u32| {
            let _ = fs::symlink_metadata(Path::new(&dir).join(format!("mark-{n}")));
        };
        let (absent, there) = ([1u8; 32], [2u8; 32]);
        installed(there, 1);
        mark(1);
        let miss = find_as(&absent, false).is_none();
        mark(2);
        let raised_miss = find_as(&absent, true).is_none();
        mark(3);
        let plain_miss = find(&absent).is_none();
        mark(4);
        let raised_hit = find_as(&there, true).is_none();
        mark(5);
        assert!(miss && raised_miss && plain_miss && raised_hit);
        assert!(read_back(&there).is_some());
    }

    /// What a lookup asks the system, counted: a module with no entry
    /// costs one `stat` of the entry's name and nothing else that touches
    /// a file, and with raised rights nothing is asked at all, whether or
    /// not there is an entry. No test in the same process can see a
    /// `stat`, so the lookups are run in a child under `strace`.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_lookup_asks_the_file_system_once_and_with_raised_rights_never() {
        use std::process::{Command, Stdio};
        use wait_timeout::ChildExt;
        let traced = Command::new("strace")
            .arg("-V")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !traced {
            eprintln!("skipped: strace is not installed");
            return;
        }
        // The child's environment is the one this process has when it
        // starts: no other test changes it meanwhile.
        let _lock = crate::burn::test_env_lock();
        let tmp = tempfile::tempdir().unwrap();
        let trace = tmp.path().join("trace.txt");
        let mut child = Command::new("strace")
            // Every call that names a file, and every call that reads,
            // writes, lists or closes one.
            .args(["-f", "-e"])
            .arg("trace=%file,read,pread64,readv,write,close,fstat,lseek,getdents64")
            .arg("-o")
            .arg(&trace)
            .arg(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "--test-threads=1"])
            .arg("burn::nativecache::tests::helper_lookups")
            .env("CIGSCRIPT_HOME", tmp.path().join("home"))
            .env("CIG_KEYS_DIR", tmp.path().join("keys"))
            .env(LOOKUPS_VAR, tmp.path())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start strace");
        if child
            .wait_timeout(Duration::from_secs(120))
            .expect("wait")
            .is_none()
        {
            child.kill().ok();
            child.wait().ok();
            panic!("the lookups did not finish in 120 s");
        }
        let out = child.wait_with_output().expect("the helper's output");
        let said = String::from_utf8_lossy(&out.stdout);
        let errors = String::from_utf8_lossy(&out.stderr);
        if !out.status.success() && errors.contains("ptrace") {
            eprintln!("skipped: strace may not trace a process here: {errors}");
            return;
        }
        assert!(
            out.status.success() && said.contains("1 passed"),
            "the helper did not run:\n{said}\n{errors}"
        );
        let text = fs::read_to_string(&trace).expect("the trace");
        let lines: Vec<&str> = text.lines().collect();
        // The calls the helper's thread made between two marks.
        let between = |from: u32, to: u32| -> Vec<&str> {
            let at = |n: u32| {
                let mark = format!("/mark-{n}\"");
                lines
                    .iter()
                    .position(|l| l.contains(&mark))
                    .unwrap_or_else(|| panic!("mark {n} is not in the trace:\n{text}"))
            };
            let (from, to) = (at(from), at(to));
            let thread = lines[from].split_whitespace().next().unwrap();
            lines[from + 1..to]
                .iter()
                .filter(|l| l.split_whitespace().next() == Some(thread))
                .filter(|l| !l.contains("resumed>"))
                .copied()
                .collect()
        };
        let one_stat = |calls: Vec<&str>| {
            let stat = ["statx(", "newfstatat(", "fstatat64(", "lstat(", "lstat64("];
            assert!(
                calls.len() == 1
                    && stat.iter().any(|name| calls[0].contains(name))
                    && calls[0].contains("/native/")
                    && calls[0].contains("ENOENT"),
                "a module with no entry cost other than one stat of its name: {calls:#?}"
            );
        };
        one_stat(between(1, 2));
        one_stat(between(3, 4));
        for (from, to, what) in [(2, 3, "no entry"), (4, 5, "an entry")] {
            let calls = between(from, to);
            assert!(
                calls.is_empty(),
                "with raised rights and {what}, something was asked: {calls:#?}"
            );
        }
    }

    /// The header `find` compared is the header `read` checks: a file
    /// rewritten in place after it was found, with another header rightly
    /// signed, is not read. Also: `find` itself refuses a file that is not
    /// as long as its header says.
    #[test]
    fn an_entry_rewritten_in_place_after_it_was_found_is_a_miss() {
        let _home = Home::new();
        let module = [3u8; 32];
        installed(module, 1);
        let path = entry_path(&module);
        let good = fs::read(&path).unwrap();
        // The same entry made for another cig, its MAC made again: `find`
        // refuses it, so `read` must not take it through a handle `find`
        // opened on the entry that was there before.
        let other = with_header(&good, |h| h.versions.built_for = "0.0.1".to_string());
        assert_eq!(other.len(), good.len());
        let found = find(&module).expect("the entry as installed");
        fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .and_then(|mut f| f.write_all(&other))
            .unwrap();
        assert!(
            found.read().is_none(),
            "another header under the handle and still read"
        );
        assert!(find(&module).is_none(), "another cig's and found");
        // `find` holds the file's length to the header before any read.
        fs::write(&path, &good[..good.len() - 1]).unwrap();
        assert!(find(&module).is_none(), "cut short and still found");
        let mut longer = good.clone();
        longer.push(0);
        fs::write(&path, &longer).unwrap();
        assert!(find(&module).is_none(), "a byte added and still found");
        fs::write(&path, &good).unwrap();
        assert!(read_back(&module).is_some());
    }

    /// The MACs in an installed file are the ones the format names: a
    /// row's is over the entry's name, the row's place and that body's
    /// code; the header's over the head, every row and the tables part.
    #[test]
    fn the_macs_are_the_ones_the_format_names() {
        let _home = Home::new();
        let module = [3u8; 32];
        let (section, tables) = installed(module, 1);
        let file = fs::read(entry_path(&module)).unwrap();
        let key = native_key();
        let name = name_of(&module, host());
        let rows_end = HEADER_LEN + 3 * ROW_LEN;
        let code = &section[..tables.code_len as usize];
        let places = cache::extents(&tables).unwrap();
        assert_eq!(places.len(), 3);
        for (i, (func, offset, len)) in places.into_iter().enumerate() {
            let row = &file[HEADER_LEN + i * ROW_LEN..HEADER_LEN + (i + 1) * ROW_LEN];
            let mut h = blake3::Hasher::new_keyed(&key);
            h.update(&name);
            h.update(&func.to_le_bytes());
            h.update(&offset.to_le_bytes());
            h.update(&len.to_le_bytes());
            h.update(&code[offset as usize..(offset + len) as usize]);
            assert_eq!(&row[16..], h.finalize().as_bytes(), "row {i}");
        }
        let mut h = blake3::Hasher::new_keyed(&key);
        h.update(&file[..HEAD_LEN]);
        h.update(&file[HEADER_LEN..rows_end]);
        h.update(&section[tables.code_len as usize..]);
        assert_eq!(&file[HEAD_LEN..HEADER_LEN], h.finalize().as_bytes());
    }

    /// A read that fails leaves no mark: an entry that does not verify
    /// keeps its time, and a read with no key makes none.
    #[test]
    fn a_read_that_fails_marks_no_entry_and_makes_no_key() {
        let home = Home::new();
        let keys = home.tmp.path().join("keys");
        let module = [3u8; 32];
        installed(module, 1);
        let path = entry_path(&module);
        let mut bad = fs::read(&path).unwrap();
        // The first byte of the first body's code.
        bad[HEADER_LEN + 3 * ROW_LEN] ^= 1;
        fs::write(&path, &bad).unwrap();
        set_age(&path, Duration::from_secs(3 * 24 * 3600));
        let before = modified(&path);
        assert!(find(&module).is_some_and(|found| found.read().is_none()));
        assert_eq!(
            modified(&path),
            before,
            "an entry that did not verify was marked as in use"
        );
        fs::remove_file(keys.join(KEY_FILE)).unwrap();
        assert!(find(&module).is_some_and(|found| found.read().is_none()));
        assert!(
            fs::symlink_metadata(keys.join(KEY_FILE)).is_err(),
            "a read made a key"
        );
    }

    /// An entry copied under another entry's name is no run's: the sweep
    /// takes it and leaves the one under its own name.
    #[test]
    fn the_sweep_removes_an_entry_that_lies_under_another_name() {
        let _home = Home::new();
        let module = keep_module("aa", LOOP_A);
        installed(module, 1);
        let path = entry_path(&module);
        let other = path.parent().unwrap().join(hex::encode([0xABu8; 32]));
        fs::copy(&path, &other).unwrap();
        let swept = sweep();
        assert_eq!((swept.removed, swept.entries), (1, 1));
        assert!(!other.exists(), "under another name and it stayed");
        assert!(read_back(&module).is_some());
    }

    /// The bodies of one entry under the head and the tables of another
    /// entry of the same module, laid out alike, both ways round: an old
    /// entry's tables under a new entry's bodies, and the reverse.
    #[test]
    fn the_bodies_of_one_entry_under_the_tables_of_another_are_a_miss() {
        let _home = Home::new();
        let module = [3u8; 32];
        let path = entry_path(&module);
        let old = section_of(module, &[0, 2, 5], 1);
        let mut new = section_of(module, &[0, 2, 5], 101);
        new.bodies[2].resumes = vec![0, 4];
        let mut files = Vec::new();
        for section in [&old, &new] {
            let (bytes, tables) = written(section);
            install(&module, &bytes, &tables, &made_by()).unwrap();
            files.push(fs::read(&path).unwrap());
        }
        assert_eq!(files[0].len(), files[1].len());
        let rows = HEADER_LEN..HEADER_LEN + 3 * ROW_LEN;
        let code = rows.end..rows.end + 3 * 16;
        for (tables_of, bodies_of) in [(0, 1), (1, 0)] {
            let mut mixed = files[tables_of].clone();
            mixed[rows.clone()].copy_from_slice(&files[bodies_of][rows.clone()]);
            mixed[code.clone()].copy_from_slice(&files[bodies_of][code.clone()]);
            fs::write(&path, &mixed).unwrap();
            assert!(
                read_back(&module).is_none(),
                "the bodies of entry {bodies_of} read under the tables of entry {tables_of}"
            );
        }
        fs::write(&path, &files[1]).unwrap();
        assert!(read_back(&module).is_some());
    }

    /// The head of the entry for `module`, as a run takes it.
    fn head_of(module: &[u8; 32]) -> Option<Head> {
        find(module).and_then(Found::head)
    }

    /// Body `index`'s bytes under `head`, when it passes.
    fn code_of(head: &Head, index: usize) -> Option<Vec<u8>> {
        head.body(index).map(|body| body.code().to_vec())
    }

    /// Write `bytes` over a file where it lies: the same file, so a
    /// handle opened on it before reads them.
    fn write_in_place(path: &Path, bytes: &[u8]) {
        fs::OpenOptions::new()
            .write(true)
            .open(path)
            .and_then(|mut f| f.write_all(bytes))
            .unwrap();
    }

    /// Where the code of an entry [`installed`] made starts in its file,
    /// after the header and three rows; and where its tables part
    /// starts, after three bodies of 16 bytes.
    const CODE_AT: usize = HEADER_LEN + 3 * ROW_LEN;
    const TABLES_AT: usize = CODE_AT + 3 * 16;

    #[test]
    fn the_head_is_read_and_checked_with_no_byte_of_code() {
        let _home = Home::new();
        let module = [3u8; 32];
        let (bytes, tables) = installed(module, 1);
        let path = entry_path(&module);
        let mut file = fs::read(&path).unwrap();
        assert_eq!(file[CODE_AT..TABLES_AT], bytes[..3 * 16], "the code");
        assert_eq!(file[TABLES_AT..], bytes[3 * 16..], "the tables part");
        // Every byte of the code becomes another byte.
        for byte in &mut file[CODE_AT..TABLES_AT] {
            *byte = !*byte;
        }
        fs::write(&path, &file).unwrap();
        let head = head_of(&module).expect("the head stands whatever the code is");
        assert_eq!(head.tables(), &tables);
        assert_eq!(head.bodies(), 3);
        // The code is checked where it is read: no body of it passes, and
        // the whole read, which reads every body, is a miss.
        for index in 0..3 {
            assert!(
                head.body(index).is_none(),
                "body {index} of other code passed"
            );
        }
        assert!(read_back(&module).is_none());
    }

    #[test]
    fn any_changed_byte_of_the_header_the_rows_or_the_tables_is_no_head() {
        let _home = Home::new();
        let module = [3u8; 32];
        let (_, tables) = installed(module, 1);
        let path = entry_path(&module);
        let good = fs::read(&path).unwrap();
        // Every byte but the code's: the header, each row, the tables part.
        for at in (0..CODE_AT).chain(TABLES_AT..good.len()) {
            for bit in 0..8 {
                let mut bad = good.clone();
                bad[at] ^= 1 << bit;
                // Changed before the entry is found.
                fs::write(&path, &bad).unwrap();
                assert!(
                    head_of(&module).is_none(),
                    "bit {bit} of byte {at} changed and the head stood"
                );
                // And changed under the handle, after it was found.
                fs::write(&path, &good).unwrap();
                let found = find(&module).expect("whole again");
                write_in_place(&path, &bad);
                assert!(
                    found.head().is_none(),
                    "bit {bit} of byte {at} changed after the entry was found and the head stood"
                );
            }
        }
        fs::write(&path, &good).unwrap();
        assert_eq!(head_of(&module).expect("whole again").tables(), &tables);
    }

    #[test]
    fn a_body_is_read_and_checked_alone() {
        let _home = Home::new();
        let module = [3u8; 32];
        let (bytes, tables) = installed(module, 1);
        let path = entry_path(&module);
        let head = head_of(&module).expect("the head");
        // Tables for one body of the section: the head's machine, module
        // and rule, that body's length, and the body at offset 0.
        let alone = |said: &Body| Tables {
            arch: host(),
            module,
            code_len: 16,
            entries: Vec::new(),
            sites: Vec::new(),
            bodies: vec![Body {
                func: said.func,
                offset: 0,
                resumes: said.resumes.clone(),
                calls: vec![],
            }],
            rule: Rule::Loops,
        };
        let second = Body {
            func: 2,
            offset: 16,
            resumes: vec![0, 9],
            calls: vec![],
        };
        assert_eq!(tables.bodies[1], second, "what the section says of it");
        for (index, said) in tables.bodies.iter().enumerate() {
            let body = head.body(index).expect("a body of the entry");
            assert_eq!(body.code(), &bytes[index * 16..(index + 1) * 16]);
            assert_eq!(body.tables(), &alone(said), "body {index}");
        }
        // Its neighbors' bytes are not its own: with every byte of the
        // first and the third body changed under the handle, the second
        // passes as it did, and they do not.
        let mut file = fs::read(&path).unwrap();
        for at in (CODE_AT..CODE_AT + 16).chain(CODE_AT + 32..TABLES_AT) {
            file[at] = !file[at];
        }
        write_in_place(&path, &file);
        let body = head.body(1).expect("the second body, alone");
        assert_eq!(body.code(), &bytes[16..32]);
        assert_eq!(body.tables(), &alone(&second));
        assert!(head.body(0).is_none(), "the first body's bytes changed");
        assert!(head.body(2).is_none(), "the third body's bytes changed");
        // No such body.
        assert!(head.body(3).is_none());
        assert!(head.body(usize::MAX).is_none());
    }

    #[test]
    fn any_changed_byte_of_a_body_refuses_that_body_and_no_other() {
        let _home = Home::new();
        let module = [3u8; 32];
        installed(module, 1);
        let path = entry_path(&module);
        let good = fs::read(&path).unwrap();
        // One head taken before any change, and one after each.
        let held = head_of(&module).expect("the head");
        for at in CODE_AT..TABLES_AT {
            let own = (at - CODE_AT) / 16;
            for bit in 0..8 {
                let mut bad = good.clone();
                bad[at] ^= 1 << bit;
                write_in_place(&path, &bad);
                let fresh = head_of(&module).expect("the head covers no code");
                for head in [&held, &fresh] {
                    for index in 0..3 {
                        assert_eq!(
                            head.body(index).is_some(),
                            index != own,
                            "bit {bit} of byte {at} changed: body {index}"
                        );
                    }
                }
            }
        }
        write_in_place(&path, &good);
        assert!((0..3).all(|index| held.body(index).is_some()));
    }

    /// What ties a body to its entry is the row the head holds, which the
    /// header's MAC fixed when the head was made. Two entries of one
    /// module share a name, so every MAC of the first entry's file is
    /// right for that name; its bodies still do not pass under the
    /// second entry's head.
    #[test]
    fn a_body_of_another_entry_of_the_module_does_not_pass_under_this_head() {
        let _home = Home::new();
        let module = [3u8; 32];
        let path = entry_path(&module);
        // Two entries of one module, laid out alike, with other code.
        let (first, _) = installed(module, 1);
        let first_file = fs::read(&path).unwrap();
        let (second, tables) = installed(module, 101);
        assert_eq!(first_file.len(), fs::read(&path).unwrap().len());
        let head = head_of(&module).expect("the second entry's head");
        for index in 0..3 {
            assert_eq!(
                code_of(&head, index).as_deref(),
                Some(&second[index * 16..(index + 1) * 16]),
                "its own body {index}"
            );
        }
        // The first entry's whole file, written where the second lies:
        // its header, its rows, its code and its tables.
        write_in_place(&path, &first_file);
        for index in 0..3 {
            assert!(
                head.body(index).is_none(),
                "body {index} of another entry passed under this head"
            );
        }
        assert_eq!(head.tables(), &tables);
        // What lies there is an entry, whole: a head of its own reads its
        // bodies.
        let other = head_of(&module).expect("the first entry's head");
        for index in 0..3 {
            assert_eq!(
                code_of(&other, index).as_deref(),
                Some(&first[index * 16..(index + 1) * 16]),
                "the first entry's body {index} under its own head"
            );
        }
    }

    /// A head holds no descriptor, so what it reads is what lies at the
    /// entry's path when it is asked. An entry replaced by another entry
    /// of the module, or removed, serves no body from then on; the head
    /// stands, and nothing of the other entry passes under it. Replaced
    /// by the same bytes, it serves them.
    #[test]
    fn a_body_read_after_the_entry_was_replaced_or_removed_is_no_body() {
        let _home = Home::new();
        let module = [3u8; 32];
        let (first, tables) = installed(module, 1);
        let head = head_of(&module).expect("the first entry's head");
        assert_eq!(code_of(&head, 1).as_deref(), Some(&first[16..32]));
        // Replaced: another entry is installed under the name.
        let (second, _) = installed(module, 101);
        for index in 0..3 {
            assert!(
                head.body(index).is_none(),
                "body {index}, read after the entry was replaced by another"
            );
        }
        assert_eq!(head.tables(), &tables, "the head is the one that was taken");
        // The entry that lies there serves a head of its own.
        let other = head_of(&module).expect("the second entry's head");
        for index in 0..3 {
            assert_eq!(
                code_of(&other, index).as_deref(),
                Some(&second[index * 16..(index + 1) * 16])
            );
        }
        // Replaced by the first entry's own bytes: the first head's
        // bodies pass again, and the second's do not.
        installed(module, 1);
        for index in 0..3 {
            assert_eq!(
                code_of(&head, index).as_deref(),
                Some(&first[index * 16..(index + 1) * 16]),
                "body {index}, with its own bytes at the path again"
            );
            assert!(other.body(index).is_none(), "body {index} of the other");
        }
        // Removed: the name is gone, and no body is read.
        assert!(remove(&module).unwrap());
        assert!(find(&module).is_none());
        for index in 0..3 {
            assert!(
                head.body(index).is_none(),
                "body {index}, read after the entry was removed"
            );
        }
        // Installed again, it is served again: nothing of a head goes
        // stale but what the path holds.
        installed(module, 1);
        assert!((0..3).all(|index| head.body(index).is_some()));
    }

    /// What is not a plain file at the entry's path is not opened to be
    /// read: a link to the entry's own bytes, a folder, and a pipe, which
    /// is not waited on.
    #[cfg(unix)]
    #[test]
    fn a_body_is_not_read_through_a_link_a_folder_or_a_pipe() {
        let _home = Home::new();
        let module = [3u8; 32];
        installed(module, 1);
        let path = entry_path(&module);
        let aside = path.with_extension("aside");
        let head = head_of(&module).expect("the head");
        // The entry's own file, moved aside and linked to from its name.
        fs::rename(&path, &aside).unwrap();
        std::os::unix::fs::symlink(&aside, &path).unwrap();
        assert!((0..3).all(|index| head.body(index).is_none()), "a link");
        fs::remove_file(&path).unwrap();
        // A folder under the name.
        fs::create_dir(&path).unwrap();
        assert!((0..3).all(|index| head.body(index).is_none()), "a folder");
        fs::remove_dir(&path).unwrap();
        // A pipe under the name, with nobody writing to it.
        let made = std::process::Command::new("mkfifo").arg(&path).status();
        if made.is_ok_and(|status| status.success()) {
            assert!((0..3).all(|index| head.body(index).is_none()), "a pipe");
            fs::remove_file(&path).unwrap();
        }
        // The file under its own name again: served.
        fs::rename(&aside, &path).unwrap();
        assert!((0..3).all(|index| head.body(index).is_some()));
    }

    #[test]
    fn the_whole_read_is_the_head_and_every_body() {
        let _home = Home::new();
        let module = [3u8; 32];
        let (bytes, tables) = installed(module, 1);
        let path = entry_path(&module);
        let good = fs::read(&path).unwrap();
        let checked = find(&module)
            .and_then(|found| found.read())
            .expect("it reads");
        assert_eq!(checked.section(), bytes, "the section as installed");
        assert_eq!(checked.tables(), &tables);
        // The same from the two reads: the head's tables; and the bodies
        // end to end, then the tables part as it lies in the file.
        let head = head_of(&module).expect("the head");
        assert_eq!(head.tables(), checked.tables());
        let mut joined = Vec::new();
        for index in 0..head.bodies() {
            joined.extend_from_slice(&code_of(&head, index).expect("a body"));
        }
        joined.extend_from_slice(&good[TABLES_AT..]);
        assert_eq!(joined, checked.section());
        // Where one of the two refuses, the whole read does: the last
        // byte of the last body, then the first byte of the tables part.
        let mut bad = good.clone();
        bad[TABLES_AT - 1] ^= 1;
        fs::write(&path, &bad).unwrap();
        let head = head_of(&module).expect("the head covers no code");
        assert!(head.body(0).is_some() && head.body(1).is_some() && head.body(2).is_none());
        assert!(read_back(&module).is_none(), "a body did not pass");
        let mut bad = good.clone();
        bad[TABLES_AT] ^= 1;
        fs::write(&path, &bad).unwrap();
        assert!(head_of(&module).is_none());
        assert!(read_back(&module).is_none(), "the head did not pass");
        fs::write(&path, &good).unwrap();
        assert_eq!(read_back(&module), Some((bytes, tables)));
    }

    /// The head marks an entry as in use when it passes, with no body
    /// read; a head that does not pass leaves the file's time alone.
    #[test]
    fn a_head_that_passes_marks_the_entry_in_use_and_one_that_does_not_marks_nothing() {
        let _home = Home::new();
        let module = [3u8; 32];
        installed(module, 1);
        let path = entry_path(&module);
        let good = fs::read(&path).unwrap();
        let old = Duration::from_secs(3 * 24 * 3600);
        let mut bad = good.clone();
        bad[TABLES_AT] ^= 1;
        fs::write(&path, &bad).unwrap();
        set_age(&path, old);
        let before = modified(&path);
        assert!(head_of(&module).is_none());
        assert_eq!(modified(&path), before, "a head that did not pass marked");
        fs::write(&path, &good).unwrap();
        set_age(&path, old);
        let before = modified(&path);
        assert!(head_of(&module).is_some());
        assert!(modified(&path) > before, "a head that passed did not mark");
    }

    // ----- entries put together by hand ------------------------------------

    /// An entry's file put together by hand, from the format's table and
    /// with nothing of its writer: the header's fields each at its place,
    /// a row for each of `places`, and the section. A row's MAC is over
    /// the entry's name, the row's place and those bytes of the code; the
    /// header's is over the header, the rows and the section from
    /// `code_len` on; both under the native key, made here when there is
    /// none. The header is for `module` on this machine. Nothing holds
    /// `places` to the section or the section to the header, so a test
    /// can sign what `install` refuses.
    fn by_hand(
        module: &[u8; 32],
        made_by: &Versions,
        places: &[(u32, u32, u32)],
        section: &[u8],
        code_len: usize,
    ) -> Vec<u8> {
        by_hand_in(Some(&MAKER), module, made_by, places, section, code_len)
    }

    /// [`by_hand`], in either format: with `maker`, this one, whose
    /// header ends with those 32 bytes before its MAC; with `None`,
    /// format 2, its number 2 and its header's MAC at byte 240. Both
    /// say they were built from no profile, and both are signed the same
    /// way, each over its own header. The tests' compiler is trusted.
    fn by_hand_in(
        maker: Option<&[u8; 32]>,
        module: &[u8; 32],
        made_by: &Versions,
        places: &[(u32, u32, u32)],
        section: &[u8],
        code_len: usize,
    ) -> Vec<u8> {
        trusting();
        let key = native_key();
        let name = name_of(module, host());
        let mut file = b"CIGNCAC1".to_vec();
        for word in [
            if maker.is_some() { 4 } else { 2 },
            made_by.interface,
            host().as_u32(),
            places.len() as u32,
            made_by.bytecode,
            made_by.lower_version,
            made_by.lower_level,
            made_by.section,
        ] {
            file.extend_from_slice(&word.to_le_bytes());
        }
        file.extend_from_slice(module);
        file.extend_from_slice(&name);
        file.extend_from_slice(&(section.len() as u64).to_le_bytes());
        for (text, len) in [(&made_by.built_for, 32), (&made_by.generator, 64)] {
            let mut field = vec![0u8; len];
            field[..text.len()].copy_from_slice(text.as_bytes());
            file.extend_from_slice(&field);
        }
        assert_eq!(file.len(), 208, "the header to its last text");
        file.extend_from_slice(&cache::NO_PROFILE);
        assert_eq!(file.len(), 240, "the header to its profile");
        if let Some(maker) = maker {
            file.extend_from_slice(maker);
            assert_eq!(file.len(), 272, "the header without its MAC");
        }
        let mut rows = Vec::new();
        for (func, offset, len) in places {
            let mut said = Vec::new();
            for word in [func, offset, len] {
                said.extend_from_slice(&word.to_le_bytes());
            }
            let mut h = blake3::Hasher::new_keyed(&key);
            h.update(&name);
            h.update(&said);
            h.update(&section[*offset as usize..(*offset + *len) as usize]);
            rows.extend_from_slice(&said);
            rows.extend_from_slice(&[0; 4]);
            rows.extend_from_slice(h.finalize().as_bytes());
        }
        let mut h = blake3::Hasher::new_keyed(&key);
        h.update(&file);
        h.update(&rows);
        h.update(&section[code_len..]);
        file.extend_from_slice(h.finalize().as_bytes());
        file.extend_from_slice(&rows);
        file.extend_from_slice(section);
        file
    }

    /// Put `file` where the entry for `module` lies, as `install` puts
    /// one there.
    fn put(module: &[u8; 32], file: &[u8]) {
        SHELF.place(&name_of(module, host()), file).expect("placed");
    }

    /// The extents of the bodies [`section_of`] makes for three
    /// functions, written out.
    const THREE: [(u32, u32, u32); 3] = [(0, 0, 16), (2, 16, 16), (5, 32, 16)];

    /// The rows are held to the tables on the reader's side, after the
    /// header's MAC passed: an entry whose every MAC is right, and whose
    /// rows lie end to end, gives no head when its rows are not its
    /// tables' extents.
    #[test]
    fn rows_signed_for_other_functions_than_the_tables_say_are_no_head() {
        let _home = Home::new();
        let module = [3u8; 32];
        let (section, tables) = written(&section_of(module, &[0, 2, 5], 1));
        let code_len = tables.code_len as usize;
        // The signing by hand is `install`'s: the same file, byte for
        // byte, and it gives a head.
        let good = by_hand(&module, &made_by(), &THREE, &section, code_len);
        install(&module, &section, &tables, &made_by()).unwrap();
        assert_eq!(fs::read(entry_path(&module)).unwrap(), good);
        put(&module, &good);
        assert_eq!(head_of(&module).expect("signed by hand").tables(), &tables);
        for (what, places) in [
            (
                "the first two functions changed places",
                [(2, 0, 16), (0, 16, 16), (5, 32, 16)],
            ),
            (
                "the last two functions changed places",
                [(0, 0, 16), (5, 16, 16), (2, 32, 16)],
            ),
            (
                "a row for a function with no body",
                [(0, 0, 16), (3, 16, 16), (5, 32, 16)],
            ),
            (
                "eight bytes of the second body given to the first",
                [(0, 0, 24), (2, 24, 8), (5, 32, 16)],
            ),
        ] {
            put(
                &module,
                &by_hand(&module, &made_by(), &places, &section, code_len),
            );
            let found = find(&module).expect("its header is this entry's");
            assert!(found.head().is_none(), "{what}, and the head stood");
        }
        // Two rows where the tables have three bodies, covering the code.
        let two = [(0, 0, 16), (2, 16, 32)];
        put(
            &module,
            &by_hand(&module, &made_by(), &two, &section, code_len),
        );
        let found = find(&module).expect("its header is this entry's");
        assert!(found.head().is_none(), "a row for two bodies");
        put(&module, &good);
        assert!(head_of(&module).is_some());
    }

    /// The tables are held to the header after the header's MAC passed:
    /// a header for one module rightly signed over a section that names
    /// another, or over a section for another machine, gives no head.
    #[test]
    fn a_header_signed_over_a_section_for_another_module_or_machine_is_no_head() {
        let _home = Home::new();
        let (mine, other) = ([3u8; 32], [4u8; 32]);
        let sign = |section: &Section| {
            let (bytes, tables) = written(section);
            by_hand(&mine, &made_by(), &THREE, &bytes, tables.code_len as usize)
        };
        // The section of this module on this machine, signed the same
        // way, gives a head.
        put(&mine, &sign(&section_of(mine, &[0, 2, 5], 1)));
        assert!(head_of(&mine).is_some(), "signed by hand");

        put(&mine, &sign(&section_of(other, &[0, 2, 5], 1)));
        let found = find(&mine).expect("the header names this module");
        assert!(
            found.head().is_none(),
            "a section that names another module"
        );

        let mut elsewhere = section_of(mine, &[0, 2, 5], 1);
        elsewhere.arch = match host() {
            Arch::X86_64 => Arch::Aarch64,
            Arch::Aarch64 => Arch::X86_64,
        };
        put(&mine, &sign(&elsewhere));
        let found = find(&mine).expect("the header names this machine");
        assert!(found.head().is_none(), "a section for another machine");
    }

    /// Cut `path`'s file to `len` bytes where it lies: the same file, so
    /// a handle opened on it before sees it shorter.
    fn cut(path: &Path, len: usize) {
        fs::OpenOptions::new()
            .write(true)
            .open(path)
            .and_then(|f| f.set_len(len as u64))
            .unwrap();
    }

    /// A head that passed says nothing of the code that is read later: a
    /// file cut short under it gives no body whose bytes are gone.
    #[test]
    fn a_file_cut_short_under_a_held_head_gives_no_body() {
        let _home = Home::new();
        let module = [3u8; 32];
        let (bytes, _) = installed(module, 1);
        let path = entry_path(&module);
        let good = fs::read(&path).unwrap();
        let head = head_of(&module).expect("the head");
        assert!((0..3).all(|index| head.body(index).is_some()));
        // Before the code's first byte, and to nothing: no body.
        for len in [CODE_AT, CODE_AT - 1, HEADER_LEN, 0] {
            cut(&path, len);
            for index in 0..3 {
                assert!(
                    head.body(index).is_none(),
                    "body {index} of a file cut to {len} bytes"
                );
            }
            write_in_place(&path, &good);
            assert!((0..3).all(|index| head.body(index).is_some()));
        }
        // One byte into the second body, and one byte short of its end:
        // the first passes, and the two that are cut do not.
        for len in [CODE_AT + 17, CODE_AT + 31] {
            cut(&path, len);
            assert_eq!(code_of(&head, 0).as_deref(), Some(&bytes[..16]));
            assert!(head.body(1).is_none(), "cut to {len} bytes");
            assert!(head.body(2).is_none(), "cut to {len} bytes");
            write_in_place(&path, &good);
        }

        // Code that is all zeros, which is what a buffer holds that no
        // read filled: a read that came short is refused as short, not
        // left to the MAC.
        let blank = [4u8; 32];
        let mut section = section_of(blank, &[0, 2, 5], 1);
        section.code.fill(0);
        let (bytes, tables) = written(&section);
        install(&blank, &bytes, &tables, &made_by()).unwrap();
        let path = entry_path(&blank);
        let head = head_of(&blank).expect("the head");
        for index in 0..3 {
            assert_eq!(code_of(&head, index), Some(vec![0; 16]), "body {index}");
        }
        cut(&path, CODE_AT);
        for index in 0..3 {
            assert!(
                head.body(index).is_none(),
                "body {index} of zeros, with no byte of it left in the file"
            );
        }
        cut(&path, CODE_AT + 24);
        assert!(head.body(0).is_some());
        assert!(head.body(1).is_none(), "half of a body of zeros");
        assert!(head.body(2).is_none());
    }

    // ----- what an entry was before it could hold a unit -------------------

    /// A section with no typed entry has the rows it always had: a row a
    /// body, the first from the code's first byte, and the file `install`
    /// writes for it is the one put together by hand from the format's
    /// table.
    #[test]
    fn a_section_with_no_entry_has_todays_rows() {
        let _home = Home::new();
        let module = [3u8; 32];
        // Bodies of equal lengths, and of 16, 8 and 24 bytes.
        let even = section_of(module, &[0, 2, 5], 1);
        let mut uneven = section_of(module, &[0, 2, 5], 101);
        uneven.bodies[2].offset = 24;
        for (section, places) in [
            (&even, THREE),
            (&uneven, [(0, 0, 16), (2, 16, 8), (5, 24, 24)]),
        ] {
            let (bytes, tables) = written(section);
            assert_eq!(cache::extents(&tables).unwrap(), places);
            let len = install(&module, &bytes, &tables, &made_by()).unwrap();
            let file = fs::read(entry_path(&module)).unwrap();
            assert_eq!(len as usize, file.len());
            assert_eq!(file.len(), HEADER_LEN + 3 * ROW_LEN + bytes.len());
            assert_eq!(
                file,
                by_hand(&module, &made_by(), &places, &bytes, 48),
                "the file is not the one the format's table gives"
            );
            assert_eq!(&file[8..12], &[4, 0, 0, 0], "format 4");
            assert_eq!(&file[20..24], &[3, 0, 0, 0], "a row a body");
        }
        // One body is one row, all of the code.
        let (bytes, tables) = written(&section_of(module, &[7], 1));
        assert_eq!(cache::extents(&tables).unwrap(), [(7, 0, 16)]);
        install(&module, &bytes, &tables, &made_by()).unwrap();
        assert_eq!(
            fs::read(entry_path(&module)).unwrap(),
            by_hand(&module, &made_by(), &[(7, 0, 16)], &bytes, 16)
        );
    }

    /// An entry as one was before an entry could hold a unit (bodies
    /// only, a row a body), its bytes put together by hand and never
    /// through `install`, is found, and its head and every body pass: a
    /// unit changed nothing of the rows of an entry without one.
    #[test]
    fn an_entry_from_before_stays_good() {
        let _home = Home::new();
        let module = [3u8; 32];
        let (bytes, tables) = written(&section_of(module, &[0, 2, 5], 1));
        let file = by_hand(&module, &made_by(), &THREE, &bytes, 48);
        put(&module, &file);
        assert!(find(&module).is_some_and(|found| found.bodies() == 3));
        let head = head_of(&module).expect("its head");
        assert_eq!(head.tables(), &tables);
        assert_eq!((head.entries(), head.bodies()), (0, 3));
        assert!(head.unit().is_none(), "it has no unit");
        for index in 0..3 {
            let body = head.body(index).expect("a body of it");
            assert_eq!(body.code(), &bytes[index * 16..(index + 1) * 16]);
            assert_eq!(body.tables().bodies[0].func, tables.bodies[index].func);
            assert_eq!(
                body.tables().bodies[0].resumes,
                tables.bodies[index].resumes
            );
        }
        assert!(head.body(3).is_none());
        assert_eq!(read_back(&module), Some((bytes, tables)));
    }

    // ----- the profile an entry was built from, and the format before -------

    /// An entry says which profile its code was compiled from: the hash
    /// `install_from` was given lies at byte 208 of the header, under the
    /// header's MAC, and `install` writes 32 zeros there. Nothing else of
    /// the file depends on it but that MAC, and an entry from a profile
    /// loads as one from none does.
    #[test]
    fn an_entry_says_which_profile_it_was_built_from() {
        let _home = Home::new();
        let module = [3u8; 32];
        let (bytes, tables) = written(&section_of(module, &[0, 2, 5], 1));
        let profile = *blake3::hash(b"a profile's bytes").as_bytes();
        let path = entry_path(&module);
        let field = HEAD_LEN - cache::MAKER_LEN - cache::PROFILE_LEN..HEAD_LEN - cache::MAKER_LEN;
        assert_eq!(field, 208..240);

        // From no profile: zeros, by `install` and by `install_from`
        // alike, byte for byte.
        install(&module, &bytes, &tables, &made_by()).unwrap();
        let none = fs::read(&path).unwrap();
        assert_eq!(none[field.clone()], cache::NO_PROFILE);
        assert_eq!(Header::parse(&none).unwrap().0.profile, cache::NO_PROFILE);
        install_from(&module, &bytes, &tables, &made_by(), &cache::NO_PROFILE).unwrap();
        assert_eq!(fs::read(&path).unwrap(), none);

        // From a profile: its hash, in place of the entry from none.
        let len = install_from(&module, &bytes, &tables, &made_by(), &profile).unwrap();
        let with = fs::read(&path).unwrap();
        assert_eq!(len, with.len() as u64);
        assert_eq!(with.len(), none.len(), "the field is every entry's");
        assert_eq!(with[field.clone()], profile);
        assert_eq!(Header::parse(&with).unwrap().0.profile, profile);
        let differ: Vec<usize> = (0..with.len())
            .filter(|at| with[*at] != none[*at])
            .collect();
        assert!(
            differ
                .iter()
                .all(|at| (field.start..HEADER_LEN).contains(at)),
            "only the field and the header's MAC differ: {differ:?}"
        );
        assert!(
            differ.iter().any(|at| *at >= HEAD_LEN),
            "the MAC covers the field"
        );
        // It is found and read as any entry is.
        assert!(find(&module).is_some_and(|found| found.bodies() == 3));
        assert_eq!(read_back(&module), Some((bytes.clone(), tables.clone())));

        // The field is under the header's MAC: an entry that names
        // another profile, or none, over the same MAC has no head.
        for at in field.clone() {
            let mut bad = with.clone();
            bad[at] ^= 1;
            fs::write(&path, &bad).unwrap();
            assert!(find(&module).is_some(), "byte {at}: a plain value");
            assert!(head_of(&module).is_none(), "byte {at} is not under the MAC");
        }
        let mut cleared = with.clone();
        cleared[field.clone()].copy_from_slice(&cache::NO_PROFILE);
        fs::write(&path, &cleared).unwrap();
        assert!(head_of(&module).is_none(), "the field cleared");
        // Signed again with the field changed, it is an entry: the hash
        // is recorded, and held to nothing.
        let other = with_header(&with, |h| h.profile = [0xFF; 32]);
        fs::write(&path, &other).unwrap();
        assert_eq!(read_back(&module), Some((bytes, tables)));
    }

    /// An entry of the format before (format 2: no `maker`, the
    /// header's MAC at byte 240), whole and signed under this machine's
    /// key as that format was signed, is not used: it is not found, a
    /// lookup leaves it as it is, `install` replaces it, and the sweep
    /// removes it though its module is kept. It is what an entry of
    /// another cig is.
    #[test]
    fn an_entry_of_the_format_before_is_a_miss_that_warm_replaces_and_the_sweep_removes() {
        let _home = Home::new();
        let module = keep_module("old.cig", "exhale 1\n");
        let (bytes, tables) = written(&section_of(module, &[0], 1));
        let places = [(0u32, 0u32, 16u32)];
        let path = entry_path(&module);

        // The same parts in this format are an entry, so nothing below
        // is refused for anything but the format.
        let new = by_hand_in(Some(&MAKER), &module, &made_by(), &places, &bytes, 16);
        put(&module, &new);
        assert_eq!(read_back(&module), Some((bytes.clone(), tables.clone())));

        let old = by_hand_in(None, &module, &made_by(), &places, &bytes, 16);
        assert_eq!(old.len() + 32, new.len(), "format 2 has no such field");
        assert_eq!(old[8..12], [2, 0, 0, 0]);
        assert_eq!(
            Header::parse(&old).map(|_| ()),
            Err(cache::CacheError::BadFormat(2))
        );
        put(&module, &old);
        assert!(find(&module).is_none(), "an entry of format 2 was found");
        assert!(read_back(&module).is_none());
        assert_eq!(fs::read(&path).unwrap(), old, "a lookup changed the entry");

        // `install` replaces it whole, as it replaces any entry.
        install(&module, &bytes, &tables, &made_by()).unwrap();
        assert_eq!(fs::read(&path).unwrap(), new, "the entry `install` writes");
        assert_eq!(read_back(&module), Some((bytes, tables)));

        // And where nothing warmed the script again, the sweep takes it:
        // its module is kept and it is seconds old, and it is no entry
        // this cig could load.
        put(&module, &old);
        let swept = sweep();
        assert_eq!((swept.removed, swept.entries), (1, 0));
        assert_eq!(swept.removed_bytes, old.len() as u64);
        assert!(fs::symlink_metadata(&path).is_err(), "the entry is gone");
    }

    // ----- the compiler this cig trusts --------------------------------------

    /// Another maker than the tests' own: another compiler's.
    const OTHER: [u8; cache::MAKER_LEN] = [0x4E; cache::MAKER_LEN];

    fn key_file() -> PathBuf {
        crate::burn::seal::keys_dir().join(KEY_FILE)
    }

    /// Write `bytes` over the native key's file, in place: its owner and
    /// its mode stay what they were.
    fn rewrite_key(bytes: &[u8]) {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(key_file())
            .unwrap();
        file.write_all(bytes).unwrap();
    }

    /// An entry is used only while the record trusts the maker its header
    /// names. Trusting another compiler leaves the entry where it is,
    /// found and not loaded, and says which maker was trusted before;
    /// trusting the first again loads it again, with nothing installed
    /// in between.
    #[test]
    fn an_entry_loads_only_under_the_maker_the_record_trusts() {
        let _home = Home::new();
        let (mine, theirs) = ([3u8; 32], [4u8; 32]);
        let (bytes, tables) = installed(mine, 1);
        assert_eq!(trusted().map(|t| t.maker), Some(MAKER));
        assert_eq!(read_back(&mine), Some((bytes.clone(), tables.clone())));
        // The maker is the header's field, under the header's MAC.
        let file = fs::read(entry_path(&mine)).unwrap();
        assert_eq!(file[240..272], MAKER);
        assert_eq!(Header::parse(&file).unwrap().0.maker, MAKER);

        // What the first compiler made, by its headers: this entry, and
        // none when this module's own is left out.
        assert_eq!(entries_of(&MAKER, &theirs), 1);
        assert_eq!(entries_of(&MAKER, &mine), 0);
        assert_eq!(entries_of(&OTHER, &theirs), 0);

        // Another compiler is trusted: the trust moved, and from whom.
        let moved = trust_as(&OTHER);
        assert_eq!(moved, Some(MAKER));
        assert!(find(&mine).is_some(), "the entry is still found");
        assert!(head_of(&mine).is_none(), "another maker's entry loaded");
        assert!(read_back(&mine).is_none());
        assert_eq!(fs::read(entry_path(&mine)).unwrap(), file, "a miss wrote");
        // An entry that compiler made loads beside it.
        let (other_bytes, other_tables) = written(&section_of(theirs, &[0, 2, 5], 2));
        super::install(&theirs, &other_bytes, &other_tables, &made_by(), &OTHER).unwrap();
        assert_eq!(read_back(&theirs), Some((other_bytes, other_tables)));
        assert!(read_back(&mine).is_none());

        // The same compiler again moves nothing and says so.
        assert_eq!(trust_as(&OTHER), None);
        // Back to the first: its entry loads as it lies, and the other's
        // does not.
        assert_eq!(trust_as(&MAKER), Some(OTHER));
        assert_eq!(read_back(&mine), Some((bytes, tables)));
        assert!(read_back(&theirs).is_none());
    }

    /// While a file lies at the trusted compiler's path, its mark is held
    /// to the record's: a file of another length or another time is a
    /// compiler no `warm` has accepted, and no entry loads. The same maker
    /// trusted again under the file's new mark loads every entry it made,
    /// as they lie. The path is asked through a link, as starting the
    /// compiler would follow it.
    #[test]
    fn a_file_at_the_trusted_compilers_path_is_held_to_its_mark() {
        let home = Home::new();
        let module = [3u8; 32];
        let (bytes, tables) = written(&section_of(module, &[0, 2, 5], 1));
        let bin = home.tmp.path().join("bin");
        fs::create_dir_all(&bin).unwrap();
        let real = bin.join("the-compiler");
        fs::write(&real, "one build").unwrap();
        #[cfg(unix)]
        let compiler = {
            let link = bin.join("cig-cherry");
            std::os::unix::fs::symlink(&real, &link).unwrap();
            link
        };
        #[cfg(not(unix))]
        let compiler = real.clone();
        let loads = || read_back(&module).is_some();

        let seen = Mark::of(&compiler).unwrap();
        assert_eq!(seen.len, 9, "the mark is of the file the link leads to");
        assert_eq!(trust(&MAKER, seen, &compiler).unwrap(), None);
        super::install(&module, &bytes, &tables, &made_by(), &MAKER).unwrap();
        assert!(loads(), "the compiler is as it was trusted");
        assert_eq!(trusted(), Some(Trusted::new(MAKER, seen, compiler.clone())));

        // Replaced in place by another build: another length.
        fs::write(&real, "another build").unwrap();
        assert!(find(&module).is_some());
        assert!(!loads(), "a compiler put there since was not asked about");
        // The same bytes put back, under another time.
        fs::write(&real, "one build").unwrap();
        set_age(&real, Duration::from_secs(90));
        let now = Mark::of(&compiler).unwrap();
        assert_eq!(now.len, seen.len);
        assert_ne!(now, seen, "the time is part of the mark");
        assert!(!loads(), "the same length under another time");
        // The same maker trusted again, as the next `warm` of any script
        // does: nothing moved, and the entry loads as it lies.
        let file = fs::read(entry_path(&module)).unwrap();
        assert_eq!(trust(&MAKER, now, &compiler).unwrap(), None);
        assert!(loads(), "one `warm` trusts the same compiler again");
        assert_eq!(fs::read(entry_path(&module)).unwrap(), file);
        // A relative path is no place a run can ask about.
        assert!(trust(&MAKER, now, Path::new("bin/cig-cherry")).is_err());
    }

    /// Each part of the mark is held alone: the length, the seconds and
    /// the nanoseconds of the modified time, and the seconds and the
    /// nanoseconds of the changed time. A record that differs from the
    /// Who may write a file or a folder on Windows, from its owner and
    /// its list: this user, the administrators, the system and the
    /// installer's service are nobody else; a right to read or run is no
    /// right to write; an entry that is only handed on says nothing of
    /// the object itself; a deny gives nothing; no list at all is
    /// everyone; and an entry of a kind that is not read is no answer.
    #[test]
    fn who_may_write_on_windows_is_said_by_the_owner_and_the_list() {
        const ME: &str = "S-1-5-21-1-2-3-1001";
        const OTHER: &str = "S-1-5-21-1-2-3-1002";
        const ADMINS: &str = "S-1-5-32-544";
        const SYSTEM: &str = "S-1-5-18";
        const USERS: &str = "S-1-5-32-545";
        const EVERYONE: &str = "S-1-1-0";
        const INSTALLER: &str = "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464";
        // Full control, and what the users of a machine have under
        // `Program Files`: read and run.
        const ALL: u32 = 0x001F_01FF;
        const READ_RUN: u32 = 0x0012_00A9;
        let ace = |kind: u8, flags: u8, mask: u32, sid: &str| Ace {
            kind,
            flags,
            mask,
            sid: sid.to_string(),
        };
        let allow = |mask: u32, sid: &str| ace(0, 0, mask, sid);
        let mine = [allow(ALL, ME), allow(ALL, SYSTEM), allow(ALL, ADMINS)];
        let with = |more: &[Ace]| [&mine[..], more].concat();
        let said = |owner: &str, list: Option<&[Ace]>, folder: bool| {
            others_by_list(ME, owner, list, folder)
        };
        for folder in [false, true] {
            // A user's own folder, and a compiler the system installed.
            assert_eq!(said(ME, Some(&mine), folder), None);
            let installed = [
                allow(ALL, INSTALLER),
                allow(ALL, SYSTEM),
                allow(ALL, ADMINS),
                allow(READ_RUN, USERS),
                ace(0, 0x0B, 0x1000_0000, "S-1-3-0"),
            ];
            assert_eq!(said(INSTALLER, Some(&installed), folder), None);
            assert_eq!(said(ADMINS, Some(&mine), folder), None);
            // A SID is the same in either case of its letters.
            assert_eq!(said(&ME.to_lowercase(), Some(&mine), folder), None);
            // Somebody else's.
            let theirs = said(OTHER, Some(&mine), folder).expect("another's");
            assert!(theirs.contains("belongs to another user"), "{theirs}");
            // No list: everyone.
            let open = said(ME, None, folder).expect("no list");
            assert!(open.contains("anyone"), "{open}");
            // Rights to read and run for everyone change nothing.
            assert_eq!(
                said(ME, Some(&with(&[allow(READ_RUN, EVERYONE)])), folder),
                None
            );
            // Each right that writes, alone, for somebody else.
            for right in [
                0x2,
                0x4,
                0x1_0000,
                0x4_0000,
                0x8_0000,
                0x1000_0000,
                0x4000_0000,
            ] {
                let list = with(&[allow(right, USERS)]);
                let why = said(ME, Some(&list), folder).expect("a right that writes");
                assert!(why.contains("others than you"), "{right:#x}: {why}");
            }
            // Handed on only: it is of what is made beneath.
            let handed_on = with(&[ace(0, 0x08 | 0x03, ALL, EVERYONE)]);
            assert_eq!(said(ME, Some(&handed_on), folder), None);
            // A deny gives nothing, whoever it is for.
            assert_eq!(
                said(ME, Some(&with(&[ace(1, 0, ALL, EVERYONE)])), folder),
                None
            );
            // A kind that is not read is no answer.
            let odd = said(ME, Some(&with(&[ace(9, 0, 0, "")])), folder).expect("no answer");
            assert!(odd.contains("cig does not read"), "{odd}");
        }
        // Deleting what is in a folder is writing the folder, and says
        // nothing of a file, which has nothing in it.
        let deletes = with(&[allow(0x40, USERS)]);
        assert_eq!(said(ME, Some(&deletes), false), None);
        assert!(said(ME, Some(&deletes), true).is_some());
        // The two sentences: the file's, and its folder's.
        assert_eq!(
            said(OTHER, Some(&mine), false),
            Some("belongs to another user")
        );
        assert_eq!(
            said(OTHER, Some(&mine), true),
            Some("lies in a folder that belongs to another user")
        );
    }

    /// Windows counts a file's times from 1601 in units of 100
    /// nanoseconds: a mark holds them as seconds since 1970 and the
    /// nanoseconds past, as it holds a Unix time.
    #[test]
    fn a_windows_time_is_a_marks_time() {
        const TO_1970: i64 = 116_444_736_000_000_000;
        assert_eq!(since_1970(TO_1970), (0, 0));
        assert_eq!(since_1970(TO_1970 + 10_000_000), (1, 0));
        assert_eq!(since_1970(TO_1970 + 15_000_001), (1, 500_000_100));
        // 2026-12-26 00:00:00 UTC, and 100 nanoseconds past it.
        let day = 1_798_243_200i64;
        assert_eq!(
            since_1970(TO_1970 + day * 10_000_000 + 1),
            (1_798_243_200, 100)
        );
        // Before 1970: the same bits, read as unsigned, and the part of
        // a second counted forward.
        let (secs, nanos) = since_1970(TO_1970 - 1);
        assert_eq!(
            (i64::from_le_bytes(secs.to_le_bytes()), nanos),
            (-1, 999_999_900)
        );
        assert_eq!(since_1970(0).1, 0);
    }

    /// On Windows a mark has a changed time, read from the file itself:
    /// a file written again with the same length and given its old
    /// modified time has the old length and the old modified time, and
    /// another changed time.
    #[cfg(windows)]
    #[test]
    fn a_mark_has_a_changed_time_on_windows() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("cig-cherry.exe");
        fs::write(&file, b"one build").unwrap();
        let first = Mark::of(&file).unwrap();
        assert_ne!(
            (first.changed_secs, first.changed_nanos),
            (0, 0),
            "{first:?}"
        );
        assert_eq!(Mark::of(&file).unwrap(), first, "a look changes nothing");
        let modified = fs::metadata(&file).unwrap().modified().unwrap();
        std::thread::sleep(Duration::from_millis(50));
        fs::write(&file, b"two build").unwrap();
        let written = fs::OpenOptions::new().write(true).open(&file).unwrap();
        written.set_modified(modified).unwrap();
        drop(written);
        let second = Mark::of(&file).unwrap();
        assert_eq!(
            (second.len, second.secs, second.nanos),
            (first.len, first.secs, first.nanos),
            "the same length under the same modified time"
        );
        assert_ne!(
            (second.changed_secs, second.changed_nanos),
            (first.changed_secs, first.changed_nanos),
            "{first:?} {second:?}"
        );
    }

    /// file in one of them, and in nothing else, loads no entry, and the
    /// record gives each part back as it was written.
    #[test]
    fn every_part_of_the_mark_is_held_alone() {
        let home = Home::new();
        let module = [3u8; 32];
        let (bytes, tables) = written(&section_of(module, &[0, 2, 5], 1));
        let compiler = home.tmp.path().join("cig-cherry");
        fs::write(&compiler, "one build").unwrap();
        let mark = Mark::of(&compiler).unwrap();
        trust(&MAKER, mark, &compiler).unwrap();
        super::install(&module, &bytes, &tables, &made_by(), &MAKER).unwrap();
        assert!(read_back(&module).is_some(), "the file's own mark");
        // Another value of a part that counts below a second.
        let beside = |part: u32| if part == 0 { 1 } else { part - 1 };
        let others = [
            (
                "the length",
                Mark {
                    len: mark.len + 1,
                    ..mark
                },
            ),
            (
                "the modified time's seconds",
                Mark {
                    secs: mark.secs + 1,
                    ..mark
                },
            ),
            (
                "the modified time's nanoseconds",
                Mark {
                    nanos: beside(mark.nanos),
                    ..mark
                },
            ),
            (
                "the changed time's seconds",
                Mark {
                    changed_secs: mark.changed_secs + 1,
                    ..mark
                },
            ),
            (
                "the changed time's nanoseconds",
                Mark {
                    changed_nanos: beside(mark.changed_nanos),
                    ..mark
                },
            ),
        ];
        for (what, other) in others {
            // The record is to know this mark of the maker and no other:
            // another maker's turn empties what it knew of this one.
            trust(&[0xEE; 32], other, &compiler).unwrap();
            assert_eq!(trust(&MAKER, other, &compiler).unwrap(), Some([0xEE; 32]));
            assert_eq!(trusted().map(|t| t.mark), Some(other), "{what}");
            assert!(find(&module).is_some());
            assert!(
                read_back(&module).is_none(),
                "{what} alone is another's, and the entry loaded"
            );
            trust(&MAKER, mark, &compiler).unwrap();
            assert!(read_back(&module).is_some(), "{what}: the file's own");
        }
        // The changed time is the system's own, where it keeps one.
        #[cfg(unix)]
        assert_ne!((mark.changed_secs, mark.changed_nanos), (0, 0));
    }

    /// `cig tin gc` removes the entries of a compiler this cig no longer
    /// trusts and keeps the trusted one's. A key that names no compiler
    /// holds no entry to one, and a trusted compiler whose file changed
    /// removes nothing: the same bytes may be put back.
    #[test]
    fn the_sweep_removes_an_entry_of_a_maker_no_longer_trusted_and_keeps_the_trusted_ones() {
        let home = Home::new();
        let stays = keep_module("aa", LOOP_A);
        let goes = keep_module("ab", LOOP_B);
        let compiler = home.tmp.path().join("cig-cherry");
        fs::write(&compiler, "one build").unwrap();
        let place = |module: &[u8; 32], fill: u8, maker: &[u8; 32]| {
            let (bytes, tables) = written(&section_of(*module, &[0], fill));
            super::install(module, &bytes, &tables, &made_by(), maker).unwrap()
        };
        // No compiler is trusted yet: nothing is held to one.
        let kept_len = place(&stays, 1, &MAKER);
        place(&goes, 2, &OTHER);
        assert_eq!(fs::read(key_file()).unwrap().len(), KEY_LEN);
        let swept = sweep();
        assert_eq!((swept.removed, swept.entries), (0, 2));

        trust(&MAKER, Mark::of(&compiler).unwrap(), &compiler).unwrap();
        assert!(read_back(&stays).is_some() && read_back(&goes).is_none());
        let swept = sweep();
        assert_eq!(
            swept,
            Stats {
                entries: 1,
                bytes: kept_len,
                removed: 1,
                removed_bytes: kept_len,
            }
        );
        assert!(find(&goes).is_none(), "another maker's entry stayed");
        assert!(read_back(&stays).is_some(), "the trusted maker's went");

        // The trusted compiler's file changes: its entry is not used, and
        // the sweep leaves it for the `warm` that trusts the maker again.
        fs::write(&compiler, "another build").unwrap();
        assert!(read_back(&stays).is_none());
        let swept = sweep();
        assert_eq!((swept.removed, swept.entries), (0, 1));
        assert!(find(&stays).is_some());
    }

    /// The key is the file's first 32 bytes, whatever follows them. A
    /// file of 32 bytes trusts no compiler, and `trust` adds one after
    /// the same key. So does every tail this cig does not read: cut
    /// short, past its path, of another shape, longer than a record. No
    /// entry loads under one, and the next `trust` writes the compiler
    /// after the same key. Only a file shorter than a key, or one that
    /// others can read, is no key: the error names the file and says
    /// what to do, and the file is left as it is.
    #[test]
    fn the_key_is_the_first_32_bytes_and_a_tail_cig_does_not_read_trusts_no_compiler() {
        let _home = Home::new();
        let module = [3u8; 32];
        let (bytes, tables) = written(&section_of(module, &[0, 2, 5], 1));
        super::install(&module, &bytes, &tables, &made_by(), &MAKER).unwrap();
        let key = fs::read(key_file()).unwrap();
        assert_eq!(key.len(), KEY_LEN, "an install makes the key alone");
        assert_eq!(trusted(), None);
        assert!(find(&module).is_some());
        assert!(head_of(&module).is_none(), "no compiler is trusted yet");

        // The compiler is added to the same key, laid out as the module's
        // comment has it, and the entry signed under the key loads.
        trusting();
        let compiler = a_compiler();
        let mark = Mark::of(&compiler).unwrap();
        let path = compiler.as_os_str().as_encoded_bytes();
        let record = fs::read(key_file()).unwrap();
        assert_eq!((TRUST_LEN, KEY_LEN + TRUST_LEN), (68, 100));
        assert_eq!(record.len(), 100 + path.len());
        assert_eq!(record[..32], key[..], "the key's bytes were replaced");
        assert_eq!(record[32..64], MAKER);
        assert_eq!(record[64..72], mark.len.to_le_bytes());
        assert_eq!(record[72..80], mark.secs.to_le_bytes());
        assert_eq!(record[80..84], mark.nanos.to_le_bytes());
        assert_eq!(record[84..92], mark.changed_secs.to_le_bytes());
        assert_eq!(record[92..96], mark.changed_nanos.to_le_bytes());
        assert_eq!(record[96..100], (path.len() as u32).to_le_bytes());
        assert_eq!(&record[100..], path);
        assert_eq!(read_back(&module), Some((bytes.clone(), tables.clone())));
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(fs::metadata(key_file()).unwrap().mode() & 0o7777, 0o600);
        }
        let dir = key_file().parent().unwrap().to_path_buf();
        let left: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|f| f.file_name())
            .collect();
        assert_eq!(left, [std::ffi::OsString::from(KEY_FILE)], "{left:?}");

        // Every tail this cig does not read: the key is kept, no compiler
        // is trusted, and the next `trust` writes the record anew.
        let mut no_path = record[..100].to_vec();
        no_path[96..100].copy_from_slice(&0u32.to_le_bytes());
        let mut past_a_record = record[..100].to_vec();
        past_a_record[96..100].copy_from_slice(&4097u32.to_le_bytes());
        past_a_record.resize(MAX_RECORD + 1, b'a');
        assert!(past_a_record.len() > MAX_RECORD);
        // A record without the changed time: another shape of the tail.
        let another_shape = [&record[..84], &record[96..]].concat();
        let shapes: [(&str, Vec<u8>); 9] = [
            ("the key alone", key.clone()),
            ("cut short by a byte", record[..record.len() - 1].to_vec()),
            ("cut inside its numbers", record[..40].to_vec()),
            ("a byte past its path", [&record[..], b"x"].concat()),
            ("a byte past the key", [&key[..], b"x"].concat()),
            ("a path of no byte", no_path),
            ("more than a record holds", past_a_record),
            ("another shape", another_shape),
            (
                "bytes that are no record",
                [&key[..], &[0xA5u8; 200][..]].concat(),
            ),
        ];
        for (what, shape) in &shapes {
            rewrite_key(shape);
            let read = read_record().unwrap_or_else(|| panic!("{what} is no key"));
            assert_eq!(read.key[..], key[..], "{what}: the key");
            assert!(read.trusted.is_none(), "{what} trusted a compiler");
            assert!(head_of(&module).is_none(), "{what}: an entry loaded");
            trusting();
            assert_eq!(
                fs::read(key_file()).unwrap(),
                record,
                "{what}: the next trust wrote the record after the same key"
            );
            assert_eq!(read_back(&module), Some((bytes.clone(), tables.clone())));
        }
        // The longest path a record holds is one.
        let mut longest = record[..100].to_vec();
        longest[96..100].copy_from_slice(&4096u32.to_le_bytes());
        longest.resize(100 + 4096, b'a');
        longest[100] = b'/';
        assert_eq!(longest.len(), KEY_LEN + TRUST_LEN + MAX_COMPILER_PATH);
        rewrite_key(&longest);
        assert!(read_record().is_some_and(|r| r.trusted.is_some()));
        // And with all that may follow such a path, the longest record:
        // three older marks and the longest answer that is kept.
        let mut fullest = longest.clone();
        fullest.extend_from_slice(MORE);
        fullest.extend_from_slice(&3u32.to_le_bytes());
        fullest.extend_from_slice(&[7; 3 * 32]);
        fullest.extend_from_slice(&[5; 32]);
        fullest.extend_from_slice(&(MAX_STORED_ANSWER as u32).to_le_bytes());
        fullest.resize(fullest.len() + MAX_STORED_ANSWER, b'v');
        assert_eq!(fullest.len(), MAX_RECORD);
        rewrite_key(&fullest);
        let read = read_record()
            .and_then(|r| r.trusted)
            .expect("the fullest record");
        assert_eq!(read.older.len(), 3);
        assert_eq!(read.stored.map(|s| s.said.len()), Some(MAX_STORED_ANSWER));

        // No key: shorter than one. Nothing is trusted or signed under
        // it, the error says which file, why, and what to do, and the
        // file is left as it is.
        let short = key[..31].to_vec();
        rewrite_key(&short);
        assert!(read_record().is_none());
        assert!(head_of(&module).is_none());
        let trusted_under = trust(&MAKER, mark, &compiler).map(|_| ());
        let signed_under = super::install(&module, &bytes, &tables, &made_by(), &MAKER).map(|_| ());
        for said in [trusted_under, signed_under] {
            let said = said.expect_err("a file shorter than a key").to_string();
            assert!(
                said.contains(KEY_FILE)
                    && said.contains(
                        "is not a native key cig uses (it is shorter than the 32 bytes of a key)"
                    )
                    && said.contains("remove it and warm again"),
                "{said}"
            );
        }
        assert_eq!(fs::read(key_file()).unwrap(), short, "it was replaced");
        // No key: one that others can read.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            rewrite_key(&record);
            fs::set_permissions(key_file(), fs::Permissions::from_mode(0o644)).unwrap();
            assert!(head_of(&module).is_none(), "a key others can read");
            let said = trust(&OTHER, mark, &compiler).unwrap_err().to_string();
            assert!(
                said.contains("(others can read it)") && said.contains("remove it and warm again"),
                "{said}"
            );
            assert_eq!(fs::read(key_file()).unwrap(), record);
            fs::set_permissions(key_file(), fs::Permissions::from_mode(0o600)).unwrap();
        }
        rewrite_key(&record);
        assert_eq!(read_back(&module), Some((bytes, tables)));
    }

    // ----- an entry with the typed entries' unit ----------------------------

    /// A section with typed entries, as `cig cherry warm` installs one: a
    /// unit of 24 bytes that two entries lie in, a site, and after the
    /// unit a body of 16 bytes for each of functions 0 and 3. The code is
    /// never run; `fill` makes one section's bytes another's.
    fn unit_section(module: [u8; 32], fill: u8) -> Section {
        use cig_native::Ty;
        Section {
            arch: host(),
            module,
            code: (0..56).map(|i| fill.wrapping_add(i as u8)).collect(),
            entries: vec![
                cig_native::Entry {
                    func: 1,
                    offset: 0,
                    args: vec![Ty::Int],
                    ret: Ty::Int,
                },
                cig_native::Entry {
                    func: 3,
                    offset: 12,
                    args: vec![Ty::Int, Ty::Float],
                    ret: Ty::Bool,
                },
            ],
            sites: vec![cig_native::Site {
                start: 4,
                end: 9,
                line: 2,
                col: 3,
                kind: cig_native::Exit::Budget,
                op: 0,
                left: Ty::Null,
                right: Ty::Null,
                in_loop: true,
            }],
            bodies: vec![
                Body {
                    func: 0,
                    offset: 24,
                    resumes: vec![0],
                    calls: vec![],
                },
                Body {
                    func: 3,
                    offset: 40,
                    resumes: vec![0, 7],
                    calls: vec![],
                },
            ],
            rule: Rule::Loops,
        }
    }

    /// A row's place: its function, or the unit's number, its offset
    /// and its length.
    type Place = (u32, u32, u32);

    /// The rows of an entry made from [`unit_section`], written out: the
    /// unit's, then the two bodies'.
    const UNIT_ROWS: [Place; 3] = [(u32::MAX, 0, 24), (0, 24, 16), (3, 40, 16)];

    /// Where the code of such an entry starts in its file, which is where
    /// the unit starts; where its first body starts; and where its tables
    /// part starts: the entry table (two entries of 24 bytes), then the
    /// site table (one site of 24).
    const UNIT_AT: usize = HEADER_LEN + 3 * ROW_LEN;
    const UNIT_BODIES_AT: usize = UNIT_AT + 24;
    const UNIT_TABLES_AT: usize = UNIT_AT + 56;

    /// Tables for one body of [`unit_section`], alone at offset 0.
    fn body_alone(module: [u8; 32], func: u32, resumes: &[u32]) -> Tables {
        Tables {
            arch: host(),
            module,
            code_len: 16,
            entries: Vec::new(),
            sites: Vec::new(),
            bodies: vec![Body {
                func,
                offset: 0,
                resumes: resumes.to_vec(),
                calls: vec![],
            }],
            rule: Rule::Loops,
        }
    }

    #[test]
    fn an_entry_with_a_unit_is_installed_found_and_read() {
        let _home = Home::new();
        let module = [3u8; 32];
        let section = unit_section(module, 1);
        let (bytes, tables) = written(&section);
        assert_eq!(cache::UNIT, u32::MAX);
        assert_eq!(cache::extents(&tables).unwrap(), UNIT_ROWS);
        let len = install(&module, &bytes, &tables, &made_by()).unwrap();
        let file = fs::read(entry_path(&module)).unwrap();
        assert_eq!(len as usize, file.len(), "what it returns");
        assert_eq!(
            file.len(),
            HEADER_LEN + 3 * ROW_LEN + bytes.len(),
            "a header, the unit's row, a row a body, and the section"
        );
        // Format 4, and the file the format's table gives: the unit's row
        // is a row as a body's is, with its MAC over the entry's name,
        // its place and its bytes.
        assert_eq!(&file[8..12], &[4, 0, 0, 0]);
        assert_eq!(
            &file[HEADER_LEN..HEADER_LEN + 16],
            &[0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0, 24, 0, 0, 0, 0, 0, 0, 0],
            "the first row is the unit's"
        );
        assert_eq!(file, by_hand(&module, &made_by(), &UNIT_ROWS, &bytes, 56));

        let found = find(&module).expect("the entry is where its name says");
        assert_eq!(found.bodies(), 3, "the header counts rows");
        let head = found.head().expect("its head");
        // The tables, with their entries and their sites.
        assert_eq!(head.tables(), &tables);
        assert_eq!(head.tables().entries, section.entries);
        assert_eq!(head.tables().sites, section.sites);
        assert_eq!((head.entries(), head.bodies()), (2, 2));

        // The bodies come from the rows after the unit's.
        let first = head.body(0).expect("the first body");
        assert_eq!(first.code(), &bytes[24..40], "not the unit's bytes");
        assert_eq!(first.tables(), &body_alone(module, 0, &[0]));
        let second = head.body(1).expect("the second body");
        assert_eq!(second.code(), &bytes[40..56]);
        assert_eq!(second.tables(), &body_alone(module, 3, &[0, 7]));
        assert!(
            head.body(2).is_none(),
            "two bodies, whatever the rows count"
        );
        assert!(head.body(usize::MAX).is_none());

        // The unit: the code before the first body, and tables that hold
        // the entries and the sites and no body.
        let unit = head.unit().expect("its unit");
        assert_eq!(unit.code(), &bytes[..24]);
        assert_eq!(
            unit.tables(),
            &Tables {
                arch: host(),
                module,
                code_len: 24,
                entries: section.entries.clone(),
                sites: section.sites.clone(),
                bodies: Vec::new(),
                rule: Rule::Loops,
            }
        );
        assert_eq!(head.unit().expect("and again").code(), &bytes[..24]);
        // The unit and the bodies, end to end, are the code.
        let joined = [unit.code(), first.code(), second.code()].concat();
        assert_eq!(joined, &bytes[..56]);
        assert_eq!(read_back(&module), Some((bytes, tables)));

        // Entries and no body: one row, the unit's, which is all of the
        // code.
        let other = [4u8; 32];
        let mut alone = unit_section(other, 1);
        alone.bodies.clear();
        let (bytes, tables) = written(&alone);
        assert_eq!(cache::extents(&tables).unwrap(), [(u32::MAX, 0, 56)]);
        install(&other, &bytes, &tables, &made_by()).unwrap();
        assert_eq!(
            fs::read(entry_path(&other)).unwrap(),
            by_hand(&other, &made_by(), &[(u32::MAX, 0, 56)], &bytes, 56)
        );
        let found = find(&other).expect("found");
        assert_eq!(found.bodies(), 1, "the one row is the unit's");
        let head = found.head().expect("its head");
        assert_eq!((head.entries(), head.bodies()), (2, 0));
        assert_eq!(head.unit().expect("its unit").code(), &bytes[..56]);
        assert_eq!(head.unit().expect("its unit").tables().code_len, 56);
        assert!(head.body(0).is_none(), "the unit's row is no body's");
        assert_eq!(read_back(&other), Some((bytes, tables)));
        assert_eq!(stats().entries, 2);
    }

    #[test]
    fn any_changed_byte_of_the_unit_refuses_the_unit_and_no_body() {
        let _home = Home::new();
        let module = [3u8; 32];
        let (bytes, tables) = written(&unit_section(module, 1));
        install(&module, &bytes, &tables, &made_by()).unwrap();
        let path = entry_path(&module);
        let good = fs::read(&path).unwrap();
        assert_eq!(good[UNIT_AT..UNIT_TABLES_AT], bytes[..56], "the code");
        // One head taken before any change, and one after each.
        let held = head_of(&module).expect("the head");
        for at in UNIT_AT..UNIT_BODIES_AT {
            for bit in 0..8 {
                let mut bad = good.clone();
                bad[at] ^= 1 << bit;
                write_in_place(&path, &bad);
                let fresh = head_of(&module).expect("the head covers no code");
                for head in [&held, &fresh] {
                    assert!(
                        head.unit().is_none(),
                        "bit {bit} of byte {at} of the unit changed and it passed"
                    );
                    assert!(
                        head.body(0).is_some() && head.body(1).is_some(),
                        "bit {bit} of byte {at} of the unit changed: a body"
                    );
                }
            }
        }
        // And the other way round: a changed byte of a body refuses that
        // body, and neither the other nor the unit.
        for at in UNIT_BODIES_AT..UNIT_TABLES_AT {
            let own = (at - UNIT_BODIES_AT) / 16;
            for bit in 0..8 {
                let mut bad = good.clone();
                bad[at] ^= 1 << bit;
                write_in_place(&path, &bad);
                let fresh = head_of(&module).expect("the head covers no code");
                for head in [&held, &fresh] {
                    assert!(head.unit().is_some(), "byte {at} of a body: the unit");
                    for index in 0..2 {
                        assert_eq!(
                            head.body(index).is_some(),
                            index != own,
                            "bit {bit} of byte {at} changed: body {index}"
                        );
                    }
                }
            }
        }
        write_in_place(&path, &good);

        // The entry table and the sites are the tables part's first 72
        // bytes: the first entry's function, and the site's start.
        assert_eq!(good[UNIT_TABLES_AT..UNIT_TABLES_AT + 4], [1, 0, 0, 0]);
        assert_eq!(good[UNIT_TABLES_AT + 48..UNIT_TABLES_AT + 52], [4, 0, 0, 0]);
        // Every byte of them, and of the rest of what is not code (the
        // header, the rows, the unit's among them, and the tables to the
        // file's end): no head.
        for at in (0..UNIT_AT).chain(UNIT_TABLES_AT..good.len()) {
            for bit in 0..8 {
                let mut bad = good.clone();
                bad[at] ^= 1 << bit;
                // Changed before the entry is found.
                fs::write(&path, &bad).unwrap();
                assert!(
                    head_of(&module).is_none(),
                    "bit {bit} of byte {at} changed and the head stood"
                );
                // And changed under the handle, after it was found.
                fs::write(&path, &good).unwrap();
                let found = find(&module).expect("whole again");
                write_in_place(&path, &bad);
                assert!(
                    found.head().is_none(),
                    "bit {bit} of byte {at} changed after the entry was found and the head stood"
                );
            }
        }
        fs::write(&path, &good).unwrap();
        let head = head_of(&module).expect("whole again");
        assert_eq!(head.tables(), &tables);
        assert!(head.unit().is_some() && head.body(0).is_some() && head.body(1).is_some());
    }

    /// What ties the unit to its entry is the row the head holds. Two
    /// entries of one module share a name, so every MAC of the first
    /// entry's file is right for that name; its unit still does not pass
    /// under the second entry's head.
    #[test]
    fn a_unit_of_another_entry_of_the_module_does_not_pass() {
        let _home = Home::new();
        let module = [3u8; 32];
        let path = entry_path(&module);
        // Two entries of one module that differ in their units alone:
        // every byte of the unit another byte, the bodies and the tables
        // the same.
        let one = unit_section(module, 1);
        let mut two = unit_section(module, 1);
        for byte in &mut two.code[..24] {
            *byte = !*byte;
        }
        let (first, _) = written(&one);
        install(&module, &first, &Tables::parse(&first).unwrap(), &made_by()).unwrap();
        let first_file = fs::read(&path).unwrap();
        let (second, tables) = written(&two);
        install(&module, &second, &tables, &made_by()).unwrap();
        assert_eq!(first_file.len(), fs::read(&path).unwrap().len());

        let head = head_of(&module).expect("the second entry's head");
        assert_eq!(head.unit().expect("its own unit").code(), &second[..24]);
        // The first entry's whole file, written where the second lies:
        // its header, its rows, its code and its tables.
        write_in_place(&path, &first_file);
        assert!(
            head.unit().is_none(),
            "the unit of another entry passed under this head"
        );
        // The bodies are the same bytes at the same places under the
        // same name, and pass: only the unit is another's.
        assert_eq!(code_of(&head, 0).as_deref(), Some(&second[24..40]));
        assert_eq!(code_of(&head, 1).as_deref(), Some(&second[40..56]));
        assert_eq!(head.tables(), &tables);
        // What lies there is an entry, whole: a head of its own reads
        // its unit.
        let other = head_of(&module).expect("the first entry's head");
        assert_eq!(other.unit().expect("its unit").code(), &first[..24]);
        // And the unit read after the entry was replaced by another, or
        // removed, is no unit: a head reads what lies at the path.
        install(&module, &second, &tables, &made_by()).unwrap();
        assert!(other.unit().is_none(), "replaced by another entry");
        assert_eq!(head.unit().expect("its own again").code(), &second[..24]);
        assert!(remove(&module).unwrap());
        assert!(other.unit().is_none() && head.unit().is_none(), "removed");
    }

    /// The reader holds the rows to the tables with a unit as without:
    /// entries whose every MAC is right give no head when their rows are
    /// not the unit's and then the bodies'.
    #[test]
    fn rows_signed_with_no_unit_or_another_over_tables_with_entries_are_no_head() {
        let _home = Home::new();
        let module = [3u8; 32];
        let (section, tables) = written(&unit_section(module, 1));
        let good = by_hand(&module, &made_by(), &UNIT_ROWS, &section, 56);
        put(&module, &good);
        let head = head_of(&module).expect("signed by hand");
        assert_eq!(head.tables(), &tables);
        assert!(head.unit().is_some() && head.body(1).is_some());
        let unit = u32::MAX;
        let cases: [(&str, &[Place]); 7] = [
            (
                "the unit's code in the first body's row",
                &[(0, 0, 40), (3, 40, 16)],
            ),
            (
                "the unit's row under a function's number",
                &[(1, 0, 24), (0, 24, 16), (3, 40, 16)],
            ),
            (
                "the first body's code in the unit's row",
                &[(unit, 0, 40), (3, 40, 16)],
            ),
            (
                "half of the unit given to the first body",
                &[(unit, 0, 12), (0, 12, 28), (3, 40, 16)],
            ),
            (
                "four bytes of the first body given to the unit",
                &[(unit, 0, 28), (0, 28, 12), (3, 40, 16)],
            ),
            ("all of the code in the unit's row", &[(unit, 0, 56)]),
            (
                "the bodies' functions changed places",
                &[(unit, 0, 24), (3, 24, 16), (0, 40, 16)],
            ),
        ];
        for (what, places) in cases {
            put(&module, &by_hand(&module, &made_by(), places, &section, 56));
            let found = find(&module).expect("its header is this entry's");
            assert!(found.head().is_none(), "{what}, and the head stood");
        }
        // A unit's row over tables with no entry.
        let (plain, _) = written(&section_of(module, &[0, 2, 5], 1));
        for places in [
            [(unit, 0, 16), (2, 16, 16), (5, 32, 16)],
            [(0, 0, 16), (2, 16, 16), (unit, 32, 16)],
        ] {
            put(&module, &by_hand(&module, &made_by(), &places, &plain, 48));
            let found = find(&module).expect("its header is this entry's");
            assert!(
                found.head().is_none(),
                "a row under the unit's number and no entry"
            );
        }
        put(&module, &good);
        assert!(head_of(&module).is_some());
    }

    #[test]
    fn a_file_cut_short_under_a_held_head_gives_no_unit() {
        let _home = Home::new();
        // Code that is all zeros, which is what a buffer holds that no
        // read filled.
        for blank in [false, true] {
            let module = [3 + u8::from(blank); 32];
            let mut section = unit_section(module, 1);
            if blank {
                section.code.fill(0);
            }
            let (bytes, tables) = written(&section);
            install(&module, &bytes, &tables, &made_by()).unwrap();
            let path = entry_path(&module);
            let good = fs::read(&path).unwrap();
            let head = head_of(&module).expect("the head");
            assert_eq!(head.unit().expect("its unit").code(), &bytes[..24]);
            // Before the code's first byte; half of the unit; a byte
            // short of it.
            for len in [0, UNIT_AT, UNIT_AT + 12, UNIT_BODIES_AT - 1] {
                cut(&path, len);
                assert!(head.unit().is_none(), "the unit of a file of {len} bytes");
                assert!(head.body(0).is_none() && head.body(1).is_none());
                write_in_place(&path, &good);
                assert!(head.unit().is_some());
            }
            // The unit whole and no byte after it: the unit passes, and
            // no body.
            cut(&path, UNIT_BODIES_AT);
            assert_eq!(head.unit().expect("its unit").code(), &bytes[..24]);
            assert!(head.body(0).is_none() && head.body(1).is_none());
        }
    }

    #[test]
    fn install_refuses_entries_that_have_no_unit_or_lie_outside_it() {
        let home = Home::new();
        let module = [3u8; 32];
        let refused = |section: &Section, what: &str| {
            let (bytes, tables) = written(section);
            let said = install(&module, &bytes, &tables, &made_by());
            assert_eq!(
                said.expect_err(what).kind(),
                io::ErrorKind::InvalidInput,
                "{what}"
            );
        };
        // An entry, and a first body that starts the code.
        let mut no_unit = section_of(module, &[0, 2], 1);
        no_unit.entries.push(cig_native::Entry {
            func: 2,
            offset: 16,
            args: vec![cig_native::Ty::Int],
            ret: cig_native::Ty::Int,
        });
        refused(&no_unit, "an entry and no unit");
        // An entry on a body's first byte, and inside the last body.
        for offset in [24, 44] {
            let mut outside = unit_section(module, 1);
            outside.entries[1].offset = offset;
            refused(&outside, "an entry in a body");
        }
        assert!(!home.made("home"), "a refused install wrote to the tin");
        assert!(find(&module).is_none());
    }

    /// A section with sites and no entry is one this cig runs from the
    /// tin: it has no unit, and its bodies read as any other's.
    #[test]
    fn a_section_with_a_site_and_no_entry_has_no_unit_and_reads() {
        let _home = Home::new();
        let module = [3u8; 32];
        let mut section = section_of(module, &[0, 2, 5], 1);
        section.sites = unit_section(module, 1).sites;
        let (bytes, tables) = written(&section);
        assert_eq!(cache::extents(&tables).unwrap(), THREE);
        install(&module, &bytes, &tables, &made_by()).unwrap();
        let head = head_of(&module).expect("its head");
        assert_eq!(head.tables().sites, section.sites);
        assert_eq!((head.entries(), head.bodies()), (0, 3));
        assert!(head.unit().is_none(), "no entry, no unit");
        assert!((0..3).all(|index| head.body(index).is_some()));
        assert_eq!(read_back(&module), Some((bytes, tables)));
    }

    #[test]
    fn the_units_row_is_one_of_the_rows_an_entry_holds() {
        let _home = Home::new();
        let module = [3u8; 32];
        let most = cache::MAX_ROWS as usize;
        // A unit of four bytes with one entry, then `bodies` bodies of
        // four bytes each.
        let with_bodies = |bodies: usize| Section {
            arch: host(),
            module,
            code: (0..4 + bodies * 4).map(|i| i as u8).collect(),
            entries: vec![cig_native::Entry {
                func: 0,
                offset: 0,
                args: Vec::new(),
                ret: cig_native::Ty::Null,
            }],
            sites: Vec::new(),
            bodies: (0..bodies)
                .map(|i| Body {
                    func: i as u32,
                    offset: 4 + i as u32 * 4,
                    resumes: vec![0],
                    calls: vec![],
                })
                .collect(),
            rule: Rule::Loops,
        };
        // One body more than fits beside the unit: refused, and nothing
        // written.
        let (bytes, tables) = written(&with_bodies(most));
        assert_eq!(cache::extents(&tables).unwrap().len(), most + 1);
        let said = install(&module, &bytes, &tables, &made_by());
        assert_eq!(said.unwrap_err().kind(), io::ErrorKind::InvalidInput);
        assert!(find(&module).is_none());
        // The unit's row and one fewer bodies' are as many rows as an
        // entry holds.
        let (bytes, tables) = written(&with_bodies(most - 1));
        install(&module, &bytes, &tables, &made_by()).unwrap();
        let found = find(&module).expect("found");
        assert_eq!(found.bodies(), most, "every row an entry holds");
        let head = found.head().expect("its head");
        assert_eq!((head.entries(), head.bodies()), (1, most - 1));
        assert_eq!(head.unit().expect("its unit").code(), &bytes[..4]);
        let last = most - 2;
        assert_eq!(
            code_of(&head, last).as_deref(),
            Some(&bytes[4 + last * 4..8 + last * 4])
        );
        assert_eq!(code_of(&head, 0).as_deref(), Some(&bytes[4..8]));
        assert!(head.body(most - 1).is_none());
    }

    // ----- a head holds no descriptor ---------------------------------------

    /// How many descriptors this process has open on `path`'s file, by
    /// what the system says each of its descriptors is on.
    #[cfg(target_os = "linux")]
    fn open_on(path: &Path) -> usize {
        let path = path.canonicalize().expect("the entry's own name");
        fs::read_dir("/proc/self/fd")
            .expect("this process's descriptors")
            .flatten()
            .filter(|fd| fs::read_link(fd.path()).is_ok_and(|on| on == path))
            .count()
    }

    /// An entry that was found is open; its head is not. A head keeps no
    /// descriptor, and a body or the unit read through it leaves none: the
    /// file is opened for the read and closed before the bytes come back.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_head_holds_no_descriptor_of_its_entry() {
        let _home = Home::new();
        let module = [3u8; 32];
        let (bytes, tables) = written(&unit_section(module, 1));
        install(&module, &bytes, &tables, &made_by()).unwrap();
        let path = entry_path(&module);
        assert_eq!(open_on(&path), 0);
        let found = find(&module).expect("the entry");
        assert_eq!(open_on(&path), 1, "an entry that was found is open");
        let head = found.head().expect("its head");
        assert_eq!(open_on(&path), 0, "the head holds a descriptor");
        let unit = head.unit().expect("its unit");
        assert_eq!(open_on(&path), 0, "the unit's read left a descriptor");
        let bodies: Vec<_> = (0..2)
            .map(|index| head.body(index).expect("a body"))
            .collect();
        assert_eq!(open_on(&path), 0, "a body's read left a descriptor");
        assert_eq!(unit.code(), &bytes[..24]);
        assert_eq!(bodies[1].code(), &bytes[40..56]);
        // A read that does not pass leaves none either.
        let mut bad = fs::read(&path).unwrap();
        bad[UNIT_AT] ^= 1;
        write_in_place(&path, &bad);
        assert!(head.unit().is_none());
        assert_eq!(open_on(&path), 0, "a read that did not pass left one");
        // And an entry whose head does not pass is closed with it.
        bad[UNIT_TABLES_AT] ^= 1;
        fs::write(&path, &bad).unwrap();
        let found = find(&module).expect("its header is this entry's");
        assert_eq!(open_on(&path), 1);
        assert!(found.head().is_none());
        assert_eq!(open_on(&path), 0, "a head that did not pass left one");
    }

    /// The trust a process nobody asked for may record: from no compiler
    /// to one, and a newer file at the trusted path. Another path only
    /// where nothing lies at the trusted one any more.
    #[cfg(unix)]
    #[test]
    fn an_unasked_trust_moves_only_away_from_a_path_where_nothing_is_left() {
        use std::os::unix::fs::PermissionsExt;
        let home = Home::new();
        let dir = home.tmp.path().join("bin");
        fs::create_dir_all(&dir).unwrap();
        let (here, there) = (dir.join("cig-cherry"), dir.join("another"));
        fs::write(&here, b"a compiler").unwrap();
        fs::write(&there, b"another compiler").unwrap();
        for program in [&here, &there] {
            fs::set_permissions(program, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let mark = Mark::of(&here).unwrap();
        // None is trusted: this one is, from here on.
        assert_eq!(trust_unasked(&[1; 32], mark, &here).unwrap(), None);
        assert_eq!(
            trusted().map(|t| (t.maker, t.path)),
            Some(([1; 32], here.clone()))
        );
        assert_eq!(maker_at(&here, &mark), Some([1; 32]));
        // The same again writes nothing.
        assert_eq!(trust_unasked(&[1; 32], mark, &here).unwrap(), None);
        // A newer file at that path is that compiler updated.
        fs::write(&here, b"a newer compiler").unwrap();
        let newer = Mark::of(&here).unwrap();
        assert_eq!(maker_at(&here, &newer), None, "not accepted yet");
        assert_eq!(
            trust_unasked(&[2; 32], newer, &here).unwrap(),
            Some([1; 32])
        );
        assert_eq!(maker_at(&here, &newer), Some([2; 32]));
        assert_eq!(maker_at(&here, &mark), None);
        // Another path: refused, and the record is as it was, to the byte.
        let record = fs::read(key_file()).unwrap();
        let other = Mark::of(&there).unwrap();
        let error = trust_unasked(&[3; 32], other, &there).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(fs::read(key_file()).unwrap(), record);
        assert_eq!(maker_at(&there, &other), None);
        // `cig cherry warm` moves it: a person typed that.
        assert_eq!(trust(&[3; 32], other, &there).unwrap(), Some([2; 32]));
        assert_eq!(maker_at(&there, &other), Some([3; 32]));
        // And from then on the first path is the other one.
        let error = trust_unasked(&[2; 32], newer, &here).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        // Nothing lies at the trusted path any more: then it's the other's.
        fs::remove_file(&there).unwrap();
        assert_eq!(
            trust_unasked(&[2; 32], newer, &here).unwrap(),
            Some([3; 32])
        );
        assert_eq!(trusted().map(|t| t.path), Some(here.clone()));
    }

    #[test]
    fn one_process_warms_at_a_time_and_a_dropped_lock_is_free() {
        let _home = Home::new();
        let first = warming().unwrap().expect("the first holds it");
        assert!(
            matches!(warming(), Ok(None)),
            "a second is not let in, and does not wait"
        );
        assert!(root().join(WARMING_LOCK).is_file());
        drop(first);
        let again = warming().unwrap().expect("free once the holder is gone");
        drop(again);
        // The lock's file is no entry: nothing counts it or sweeps it.
        assert_eq!(stats(), Stats::default());
        assert_eq!(sweep(), Stats::default());
        assert!(root().join(WARMING_LOCK).is_file());
    }

    #[test]
    fn a_process_waits_until_the_one_at_work_has_ended() {
        let _home = Home::new();
        let began = Instant::now();
        assert!(wait_until_free(), "nobody is at work");
        let works = warming().unwrap().expect("free");
        let ends = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            drop(works);
        });
        assert!(wait_until_free());
        assert!(began.elapsed() >= Duration::from_millis(200));
        ends.join().unwrap();
        assert!(warming().unwrap().is_some(), "it holds nothing itself");
    }

    #[test]
    fn a_failure_is_one_file_that_the_next_replaces_and_a_success_of_its_compiler_removes() {
        let _home = Home::new();
        assert_eq!(last_failure(), None);
        forget_failure(Path::new("/opt/bin/cig-cherry"));
        assert!(!root().exists(), "a look at nothing makes nothing");
        let (compiler, script) = (
            Path::new("/opt/bin/cig-cherry"),
            Path::new("/home/me/s.cig"),
        );
        note_failure(compiler, script, "it ended with exit status 9").unwrap();
        let kept = last_failure().expect("kept");
        assert_eq!(
            (
                kept.compiler.as_str(),
                kept.script.as_str(),
                kept.what.as_str()
            ),
            (
                "/opt/bin/cig-cherry",
                "/home/me/s.cig",
                "it ended with exit status 9"
            )
        );
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        assert!(kept.when <= now && kept.when + 60 > now, "{}", kept.when);
        // The next failure takes its place: one file, and no other.
        note_failure(compiler, Path::new("/home/me/t.cig"), "it did not answer").unwrap();
        let kept = last_failure().expect("kept");
        assert_eq!(kept.script, "/home/me/t.cig");
        let names: Vec<String> = fs::read_dir(root())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, [LAST_FAILURE]);
        // Nothing of another program reaches a line raw: no line's end,
        // no control character, and no more than a line holds.
        let long = "x".repeat(5000);
        note_failure(
            Path::new("/opt/bin/cig\ncherry"),
            script,
            &format!("it said\n\x1b[31mred\x07 {long}"),
        )
        .unwrap();
        let kept = last_failure().expect("kept");
        assert_eq!(kept.compiler, "/opt/bin/cigcherry");
        assert!(
            kept.what.starts_with("it said[31mred x"),
            "{}",
            &kept.what[..40]
        );
        assert_eq!(kept.what.chars().count(), 1024);
        // A success of another compiler leaves it; one of the same
        // compiler removes it.
        forget_failure(compiler);
        assert!(last_failure().is_some());
        forget_failure(Path::new("/opt/bin/cig\ncherry"));
        assert_eq!(last_failure(), None);
        assert!(!root().join(LAST_FAILURE).exists());
        // A file in its place that is not one cig wrote is no failure.
        fs::write(root().join(LAST_FAILURE), "something else\n1\na\nb\nc\n").unwrap();
        assert_eq!(last_failure(), None);
        // The sweep leaves the file, and takes what a note that never
        // finished left behind once it is an hour old.
        note_failure(compiler, script, "it ended with exit status 9").unwrap();
        let young = root().join(".last-failure.123.tmp");
        let old = root().join(".last-failure.456.tmp");
        fs::write(&young, "x").unwrap();
        fs::write(&old, "x").unwrap();
        set_age(&old, Duration::from_secs(2 * 3600));
        sweep();
        assert!(last_failure().is_some());
        assert!(young.exists() && !old.exists());
    }

    /// The same bytes are the same compiler, whatever their mark: the
    /// record keeps the last four marks seen of the maker it trusts, and
    /// the fifth pushes the oldest out.
    #[test]
    fn the_record_knows_the_last_four_marks_of_the_maker_it_trusts() {
        let home = Home::new();
        let dir = home.tmp.path().join("bin");
        fs::create_dir_all(&dir).unwrap();
        let here = dir.join("cig-cherry");
        fs::write(&here, b"a compiler").unwrap();
        let first = Mark::of(&here).unwrap();
        let later = |n: u64| Mark {
            changed_secs: first.changed_secs + n,
            ..first
        };
        assert_eq!(trust(&[1; 32], first, &here).unwrap(), None);
        // One mark and nothing stored: the record is what it always was.
        let plain = fs::read(key_file()).unwrap();
        assert_eq!(plain.len(), KEY_LEN + TRUST_LEN + here.as_os_str().len());
        // Three more marks of the same maker: all four are known, the
        // newest is the record's own, and nothing moved.
        for n in 1..=3 {
            assert_eq!(trust(&[1; 32], later(n), &here).unwrap(), None);
            assert_eq!(trusted().map(|t| t.mark), Some(later(n)));
        }
        let known = trusted().unwrap();
        assert_eq!(known.older, [later(2), later(1), first]);
        for mark in [first, later(1), later(2), later(3)] {
            assert!(known.knows(&mark));
            assert_eq!(maker_at(&here, &mark), Some([1; 32]), "{mark:?}");
        }
        // A mark seen before comes to the front and none is kept twice.
        assert_eq!(trust(&[1; 32], later(1), &here).unwrap(), None);
        assert_eq!(
            trusted().map(|t| (t.mark, t.older)),
            Some((later(1), vec![later(3), later(2), first]))
        );
        // The fifth: the oldest is known no more.
        assert_eq!(trust(&[1; 32], later(4), &here).unwrap(), None);
        let known = trusted().unwrap();
        assert_eq!(known.older.len(), MARKS - 1);
        assert!(!known.knows(&first), "five marks are kept");
        assert_eq!(maker_at(&here, &first), None);
        assert!([later(1), later(2), later(3), later(4)]
            .iter()
            .all(|mark| known.knows(mark)));
        // A mark never seen is nobody's, and at another path none is.
        assert_eq!(maker_at(&here, &later(9)), None);
        assert_eq!(maker_at(&dir.join("another"), &later(4)), None);
        // Another maker at the path starts with its own mark alone.
        assert_eq!(trust(&[2; 32], later(5), &here).unwrap(), Some([1; 32]));
        let known = trusted().unwrap();
        assert_eq!((known.mark, known.older.len()), (later(5), 0));
        assert_eq!(maker_at(&here, &later(4)), None);
    }

    /// What the record keeps of the compiler beside its maker reads back
    /// as it was written, stays where a later trust of the same maker
    /// brings none, and goes with the maker.
    #[test]
    fn what_a_compiler_hashed_to_and_answered_is_kept_beside_its_maker() {
        let home = Home::new();
        let here = home.tmp.path().join("cig-cherry");
        fs::write(&here, b"a compiler").unwrap();
        let mark = Mark::of(&here).unwrap();
        let stored = Stored {
            exe: [5; 32],
            said: b"cig-cherry 1\nauto 1\n".to_vec(),
        };
        assert_eq!(
            super::trust_as(&[1; 32], mark, &here, Some(&stored), false).unwrap(),
            None
        );
        assert_eq!(trusted().and_then(|t| t.stored), Some(stored.clone()));
        // The same again writes nothing.
        let record = fs::read(key_file()).unwrap();
        super::trust_as(&[1; 32], mark, &here, Some(&stored), true).unwrap();
        assert_eq!(fs::read(key_file()).unwrap(), record);
        // A later mark of the same maker, with nothing new to keep.
        let later = Mark {
            changed_secs: mark.changed_secs + 1,
            ..mark
        };
        trust(&[1; 32], later, &here).unwrap();
        let known = trusted().unwrap();
        assert_eq!(known.stored, Some(stored.clone()));
        assert_eq!((known.mark, known.older.as_slice()), (later, &[mark][..]));
        // Cut short anywhere in what follows the path, the record trusts
        // no compiler, and the key is still the key.
        let record = fs::read(key_file()).unwrap();
        let key = record[..KEY_LEN].to_vec();
        let path_ends = KEY_LEN + TRUST_LEN + here.as_os_str().len();
        for cut in [path_ends + 1, path_ends + 9, record.len() - 1] {
            fs::write(key_file(), &record[..cut]).unwrap();
            assert_eq!(trusted(), None, "cut at {cut}");
            assert_eq!(read_record().map(|r| r.key.to_vec()), Some(key.clone()));
        }
        // And with a byte more than it says, or another word where
        // "more" stands.
        let mut longer = record.clone();
        longer.push(0);
        fs::write(key_file(), &longer).unwrap();
        assert_eq!(trusted(), None);
        let mut other = record.clone();
        other[path_ends] ^= 1;
        fs::write(key_file(), &other).unwrap();
        assert_eq!(trusted(), None);
        fs::write(key_file(), &record).unwrap();
        assert!(trusted().is_some());
        // An answer longer than the record keeps is not kept, and the
        // compiler is trusted all the same.
        let long = Stored {
            exe: [6; 32],
            said: vec![b'a'; MAX_STORED_ANSWER + 1],
        };
        super::trust_as(&[2; 32], mark, &here, Some(&long), false).unwrap();
        assert_eq!(
            trusted().map(|t| (t.maker, t.stored)),
            Some(([2; 32], None))
        );
    }
}
