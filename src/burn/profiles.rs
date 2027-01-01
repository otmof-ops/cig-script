// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! The kept profile: what ordinary runs of a script found, kept under the
//! tin, one file for each bytecode module, so that `cig cherry warm`
//! compiles from what the script does and not only from what it says
//! (`docs/decisions/0004-warm-functions-and-the-kept-profile.md`).
//!
//! It sits beside the module cache ([`super::modcache`]) and the native
//! cache ([`super::nativecache`]) and works in their manner, with their
//! helpers. The profile's bytes are [`cig_native::profile`]'s; what is
//! here is everything that needs the tin or a key: where a profile lies,
//! its name, its MAC, its bound, and how it is read, kept and swept.
//!
//! **The name.** A profile is found by the BLAKE3 over a fixed prefix and
//! the module's own hash. Anything that holds a module can compute it,
//! and nothing of the running executable is in it: a cig built again at
//! the same version finds the profile its runs kept before, as it finds
//! the native entry that was compiled from it (decision 0007, point 1).
//!
//! **The file** is a profile's bytes and, after them, 32 bytes of MAC: a
//! keyed BLAKE3 over every byte before it, under this machine's profile
//! key, a file of its own in the keys directory, made the first time a
//! profile is kept as the module key is made. Never the tin's master key,
//! which a run that burns nothing never loads, and never another cache's
//! key: one key does one job. A profile whose MAC does not hold is no
//! profile.
//!
//! **The bound.** A file is at most [`MAX_FILE`] bytes, MAC and all. The
//! writer holds it by keeping what fits, hottest first: the functions in
//! the order of their buckets from the highest, the lowest index first
//! among equals, each one that still fits beside those already kept. So
//! the functions that were only reached go before any that was sampled,
//! and a small cold function stays where a large one before it did not
//! fit. A function whose own record is longer than half of what a file
//! holds first loses its longest sites, the highest pc first among
//! equals, until it is not: the hottest function of a script over wide
//! records is kept with the sites that fit, and not dropped whole. A
//! longer file in a profile's place is never read.
//!
//! **The order of checks.** Plain values first, hashes last. [`read`]
//! asks for the file's name once; where one is there it opens it once,
//! holds its length to the bound, and reads it once, whole. Then the
//! start, the format's number and the module, each compared as it lies;
//! then the profile key is read and the MAC checked; and only bytes that
//! passed are handed to the profile's reader, which takes nothing in them
//! on trust either.
//!
//! **A refusal is no profile, and says nothing.** A file that is missing,
//! not a plain file, shorter than a header and a MAC, longer than the
//! bound, of another format (format 1 among them) or another module,
//! under a MAC that does not hold or under another machine's key, or one
//! the profile's reader refuses, gives `None`. With raised rights nothing
//! is looked for, as no native entry is. The next [`keep`] writes over a
//! file that cannot be read: what it held is found again by the runs
//! that found it. A file in use is known by its time: a read that
//! verified moves it forward, through the handle it was read by, once
//! it is a day old, as a module's load does.
//!
//! **Keeping.** [`keep`] reads the kept profile again just before it
//! writes, merges what the run found into it, holds the bound, and writes
//! nothing where that is what the file already holds. A merge is the
//! same either way round ([`Profile::merge`]), so two runs that keep at
//! once agree on everything both wrote; the later rename wins. The file
//! is written under a private temporary name beside its place and
//! renamed over it, so it is whole or the one before it, to a reader and
//! after a kill. It is not flushed to the disk: a profile lost to a
//! power cut is found again. Nothing here fails a run: a profile that
//! cannot be kept is an error the caller drops.
//!
//! **Settled is checked.** A run says a function is settled when it made
//! every recording the function was due. [`keep`] takes that only where
//! the function's record, merged and bounded, has exactly the sites and
//! the marks the file held when it was read again: then all the run saw
//! of it was there already. Where the keep added a site or a mark, or
//! the bound took a site, the function is written unsettled, whoever
//! said otherwise, and the next run records it once more. The file may
//! hold another record than the one the run read: another run wrote over
//! it, it was replaced, or the bound took the function. The same
//! comparison holds then, and it is what makes a lost write harmless:
//! what the earlier of two writers alone had found is not in the file,
//! the function is not settled over the file's narrower record, and a
//! later run finds it again.
//!
//! **The judging.** A profile's header holds one word of whoever last
//! decided what to compile from it (`Profile::judged`): a BLAKE3 over
//! this cig's version, the hash of what a compiler is handed of the
//! profile, who that compiler is (its maker, or its file's mark where
//! the maker is not known), its path, and whether a compiler gave a
//! verdict or a process only set out to ask, and how often
//! ([`Judging`]; decision 0009). So a judging is of a profile and a
//! compiler, both: a profile that changed, a compiler at another path
//! and another compiler at the same path each read as not judged, and
//! one `stat` of the compiler's file is all a run needs to tell. A
//! [`keep`] never sets the word and never clears it: what a run found
//! changes what would be handed over, and the word in the header then
//! no longer is that judging's, which is how a change since the judging
//! is known; where a run changes nothing of what is handed over, the
//! word, a count of tries among them, is carried. [`judge`] sets it,
//! and only where the file, read again, still hands over what was
//! looked at: a judging of bytes another writer has since replaced is
//! not written over what replaced them.
//!
//! **Marks are one compiler's.** A profile's marks say what the native
//! code of one compiler did (`Profile::maker`). Before it merges, the
//! writer drops the marks, in the kept profile and in what the run
//! found, of any maker but the one this cig trusts
//! ([`nativecache::trusted`]); with no trusted compiler every mark goes.
//! [`handed`] does the same for what a compiler is given, so a compiler
//! never reads another's marks.

use super::shelf::Shelf;
pub use super::shelf::Stats;
use super::{modcache, nativecache};
use crate::vm::feedback;
use cig_native::profile::{self, Bucket, Function, Mismatch, Profile};
use std::collections::HashSet;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

/// The folder under the tin that holds the profiles.
pub const DIR: &str = "profiles";
const SHELF: Shelf = Shelf(DIR);
/// The profile key's file name, in the keys directory.
pub const KEY_FILE: &str = "profile.key";
/// The longest file a profile is kept in, its MAC with it: the writer
/// drops functions to hold it, and a longer file is never read. A choice,
/// made against two counts: the longest profile ten runs of a benchmark
/// program left was 1,516 bytes, and the 200 runs of cigo's thirteen
/// commands left 180.
pub const MAX_FILE: u64 = 32_768;

/// The MAC's length, which a file ends with.
const MAC_LEN: usize = 32;
/// The longest profile a file holds: the bound, less the MAC.
const MOST_PROFILE: usize = MAX_FILE as usize - MAC_LEN;
/// The longest record of one function the bound leaves whole: half of
/// what a file holds. A longer one loses sites first, so that no single
/// function can take the file from every other, or be dropped whole for
/// its length.
const MOST_RECORD: usize = MOST_PROFILE / 2;
/// What a profile's name is hashed under, before the module's hash.
const NAME_PREFIX: &[u8] = b"cig kept profile 1\0";
/// What a judging's word is hashed under, before the handed hash.
const JUDGED_PREFIX: &[u8] = b"cig profile judged 2\0";
/// Where a profile's bytes say which module they are of.
const MODULE_AT: usize = 12;

/// Where the profiles live: `<state>/tin/profiles`.
fn root() -> PathBuf {
    SHELF.root()
}

/// The name of the kept profile of `module` (the BLAKE3 in the bytecode
/// module's header): `blake3("cig kept profile 1\0" ‖ module)`.
pub fn name_of(module: &[u8; 32]) -> [u8; 32] {
    let mut said = [0u8; NAME_PREFIX.len() + 32];
    let (prefix, hash) = said.split_at_mut(NAME_PREFIX.len());
    prefix.copy_from_slice(NAME_PREFIX);
    hash.copy_from_slice(module);
    *blake3::hash(&said).as_bytes()
}

/// Where the profile named `name` lies: `<state>/tin/profiles/<first two
/// hex>/<64 hex>`, as the two caches lay their own out.
pub fn path_of(name: &[u8; 32]) -> PathBuf {
    SHELF.path_of(name)
}

/// The MAC of a profile's bytes under the profile key.
fn mac(key: &[u8; 32], said: &[u8]) -> blake3::Hash {
    blake3::keyed_hash(key, said)
}

/// The kept profile of `module`, when there is one this machine kept and
/// this cig reads: one `stat` of its name, and `None` when no file lies
/// there. Where one does it is opened once and read once, at most
/// [`MAX_FILE`] bytes of it, and is `None` unless every check holds: its
/// length, its start, its format, its module, its MAC under the profile
/// key, and the profile's own reader. With raised rights nothing is
/// looked for at all. A read makes nothing: no key, no folder. A file
/// that passed every check and was last written or marked a day ago or
/// more has its time moved to now, through the handle it was read by:
/// one call at the most, and none for a file read within the day
/// (`modcache::touch_if_old`, the rule a module's load has). That time
/// is what [`sweep`] reads to tell a profile in use from one left
/// behind.
pub fn read(module: &[u8; 32]) -> Option<Profile> {
    read_as(module, crate::program::privileged())
}

/// [`read`], with nothing written: a profile a day old keeps its time.
/// What `cig cherry why` reads, which changes no file of the tin. So
/// the sweep learns nothing from it: only a run, or a warming, says
/// that a profile is in use.
pub fn peek(module: &[u8; 32]) -> Option<Profile> {
    if crate::program::privileged() {
        return None;
    }
    let path = path_of(&name_of(module));
    if !fs::symlink_metadata(&path).ok()?.file_type().is_file() {
        return None;
    }
    let key = || modcache::mac_key(KEY_FILE, false);
    read_at(&path, module, key).map(|read| read.kept)
}

/// [`read`], told whether the process runs with more than its caller's
/// rights. Private: only [`read`] says what the process's rights are,
/// and only this module's tests say otherwise.
fn read_as(module: &[u8; 32], raised: bool) -> Option<Profile> {
    if raised {
        return None;
    }
    let path = path_of(&name_of(module));
    // The one question a module with no kept profile costs.
    if !fs::symlink_metadata(&path).ok()?.file_type().is_file() {
        return None;
    }
    let key = || modcache::mac_key(KEY_FILE, false);
    let read = read_at(&path, module, key)?;
    // Only a file that verified is touched, and never by its name.
    modcache::touch_if_old(&read.file, &read.meta);
    Some(read.kept)
}

/// A kept profile's file, read and checked.
struct KeptFile {
    /// The profile.
    kept: Profile,
    /// Its bytes as they lie in the file, before the MAC.
    said: Vec<u8>,
    /// The handle it was read by, and what the system said of the file
    /// through it.
    file: fs::File,
    meta: fs::Metadata,
}

/// The profile in the file at `path`, held to `module`. `key` is asked
/// for the profile key only once the plain values have passed.
fn read_at(
    path: &Path,
    module: &[u8; 32],
    key: impl FnOnce() -> Option<[u8; 32]>,
) -> Option<KeptFile> {
    let mut file = modcache::open_plain(path).ok()?;
    let meta = file.metadata().ok()?;
    let len = meta.len();
    // A header and a MAC at the least, and the bound at the most: no
    // memory is asked for on a longer file's word.
    if len < (profile::HEADER_LEN + MAC_LEN) as u64 || len > MAX_FILE {
        return None;
    }
    let mut bytes = vec![0u8; usize::try_from(len).ok()?];
    // One read, of the length the file had when it was asked: a file
    // that grew since is cut there, and its MAC then does not hold.
    file.read_exact(&mut bytes).ok()?;
    let (said, tag) = bytes.split_at_checked(bytes.len() - MAC_LEN)?;
    // Plain values first: the start, the format, the module.
    let format = profile::FORMAT.to_le_bytes();
    if !said.starts_with(&profile::MAGIC)
        || said.get(profile::MAGIC.len()..profile::MAGIC.len() + format.len())? != format
        || said.get(MODULE_AT..MODULE_AT + module.len())? != module
    {
        return None;
    }
    // Then the MAC, under the key. `blake3::Hash` compares in constant
    // time.
    let key = key()?;
    if mac(&key, said) != blake3::Hash::from_bytes(tag.try_into().ok()?) {
        return None;
    }
    // Only bytes that passed are read as a profile.
    let kept = Profile::from_bytes(said).ok()?;
    bytes.truncate(bytes.len() - MAC_LEN);
    Some(KeptFile {
        kept,
        said: bytes,
        file,
        meta,
    })
}

/// What [`keep`] came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kept {
    /// The file was written: the kept profile now holds what it held
    /// and what was found, within the bound.
    Written,
    /// Nothing was written: the file already holds that, or there is no
    /// file and nothing to keep in one.
    Same,
}

fn invalid(what: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, what)
}

/// Keep what a run found of a module: `found` is merged into the kept
/// profile of `found.module`, read again here, and the file is written
/// only where that changes it.
///
/// - **The marks** of any maker but the one this cig trusts are dropped
///   first, the kept profile's and `found`'s alike.
/// - **A kept profile measured with other values** (another quantum,
///   window or warm count) does not merge with `found`: `found` takes
///   its place where it holds a function, and nothing is written where
///   it holds none. A file that cannot be read is written over the same
///   way.
/// - **The bound** is held before anything is compared or written
///   ([`MAX_FILE`]): what fits is kept, hottest first, and a record
///   longer than half the bound loses its longest sites.
/// - **A function is written settled** only where its record, merged
///   and bounded, has the sites the file held when it was read again:
///   `found`'s word for it, and the file's own, are held to that. A
///   function the file did not hold is written unsettled, and so is one
///   that gained a mark: a guess that failed says the record it was made
///   from is not whole.
/// - **`judged` is the file's own:** `found.judged` is not read, and what
///   the file names stays, whatever is merged in ([`judge`] sets it).
///   Where `found` takes the file's place, nothing was judged.
/// - **Nothing is written** where the result is what the file holds
///   byte for byte, and where there is no file and the result holds no
///   function.
///
/// The file is written to a private temporary file in its own folder
/// and renamed over its place, not flushed to the disk. The profile key
/// is made here where there is none, and only where something is
/// written.
///
/// Refused, with nothing made or written: a process with raised rights,
/// and a `found` the profile's writer refuses ([`Profile::check`]). An
/// error says the profile was not kept and nothing else: the caller
/// drops it, and no run fails on it.
pub fn keep(found: &Profile) -> io::Result<Kept> {
    keep_as(found, crate::program::privileged())
}

fn raised_rights(what: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, what)
}

/// [`keep`], told whether the process runs with more than its caller's
/// rights.
fn keep_as(found: &Profile, raised: bool) -> io::Result<Kept> {
    if raised {
        return Err(raised_rights(
            "cig is running with more rights than its caller, and with those it keeps no profile",
        ));
    }
    found.check().map_err(invalid)?;
    let trusted = nativecache::trusted().map(|trusted| trusted.maker);
    keep_under(found, trusted.as_ref())
}

/// The kept file of `module` as it lies now, read and checked; `None`
/// where there is none that reads.
fn read_again(module: &[u8; 32]) -> Option<KeptFile> {
    let path = path_of(&name_of(module));
    let there = fs::symlink_metadata(&path).is_ok_and(|meta| meta.file_type().is_file());
    match there {
        true => read_at(&path, module, || modcache::mac_key(KEY_FILE, false)),
        false => None,
    }
}

/// [`keep`] for a `found` that passed [`Profile::check`], under the maker
/// this cig trusts, when it trusts one.
fn keep_under(found: &Profile, trusted: Option<&[u8; 32]>) -> io::Result<Kept> {
    // The kept profile, read again now: what another run kept since this
    // one last looked is merged in, not written over.
    let was = read_again(&found.module);
    let held = |mut one: Profile| {
        if Some(&one.maker) != trusted {
            one.drop_marks();
        }
        one
    };
    // A run judges nothing: what the file names is the file's.
    let mine = Profile {
        judged: was
            .as_ref()
            .map_or(profile::NOT_JUDGED, |read| read.kept.judged),
        ..held(found.clone())
    };
    // The record the file holds, for the functions it still answers for:
    // none where `found` takes the file's place.
    let mut base = was.as_ref().map(|read| &read.kept);
    let mut merged = match &was {
        None => mine,
        Some(read) => {
            let mut both = held(read.kept.clone());
            match both.merge(&mine) {
                Ok(()) => both,
                // Measured with other values. A run that found a
                // function takes the file's place, and one that found
                // none (it had only a word to add) leaves the file.
                Err(Mismatch::Quantum | Mismatch::Window | Mismatch::Warm) => {
                    if mine.functions.is_empty() {
                        return Ok(Kept::Same);
                    }
                    base = None;
                    Profile {
                        judged: profile::NOT_JUDGED,
                        ..mine
                    }
                }
                // The file was read for this module and both were held
                // to one maker, so neither is the file's doing.
                Err(caller @ (Mismatch::Module | Mismatch::Maker)) => return Err(invalid(caller)),
            }
        }
    };
    bound(&mut merged);
    settle(&mut merged, base);
    let mut bytes = merged.to_bytes().map_err(invalid)?;
    match &was {
        None if merged.functions.is_empty() => return Ok(Kept::Same),
        Some(read) if read.said == bytes => return Ok(Kept::Same),
        _ => {}
    }
    let key = modcache::mac_key(KEY_FILE, true)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no profile key"))?;
    let tag = mac(&key, &bytes);
    bytes.extend_from_slice(tag.as_bytes());
    SHELF.place(&name_of(&found.module), &bytes)?;
    Ok(Kept::Written)
}

/// Hold every function of `merged` that is said to be settled to the
/// record the file held (`base`, the profile as it was read again; none
/// where there was no file or `merged` takes its place): it stays
/// settled where its sites are exactly the file's, and is unsettled
/// where the file held other sites, fewer or more, or no record of it.
///
/// `merged` is what a merge and the bound left: a function both sides
/// held has its sites in the one order a profile's bytes have, which is
/// the order the file's were read in, so the two lists are compared as
/// they are.
fn settle(merged: &mut Profile, base: Option<&Profile>) {
    for function in merged.functions.iter_mut().filter(|f| f.settled) {
        let had = base.and_then(|base| base.functions.iter().find(|f| f.index == function.index));
        function.settled =
            had.is_some_and(|had| had.sites == function.sites && same_marks(had, function));
    }
}

/// The marks of two records of one function are at the same places, and it
/// lost as many builds. How often a place was left is not compared: more
/// of the same says nothing new of the function.
pub(crate) fn same_marks(had: &Function, has: &Function) -> bool {
    let left = |f: &Function| f.left.iter().map(|l| l.pc).collect::<Vec<_>>();
    had.closed == has.closed && had.lost == has.lost && left(had) == left(has)
}

/// A function is warm in `now` that was not in `was`, or calls machine code from its bytecode
/// all the time, which it has a place for and no sample: a compiler that knew only `was` left
/// it out, or could not tell what it does. Or machine code of one lost, and `was` has no such
/// mark: the build that is made next has what that one was made without.
///
/// `outside` are the calls that a function without machine code made into it all the time
/// ([`crate::vm::feedback::Found::outside`]). It may have been warm in `was` by its samples, but
/// if that doesn't tell of the call, the compiler took what it does for the callee's.
pub(crate) fn has_more(was: &Profile, now: &Profile, outside: &[(u32, u32)]) -> bool {
    let is_hot = |f: &Function| f.bucket > Bucket::Reached || !f.loops.is_empty();
    let is_more = |f: &Function| {
        let had = was.functions.iter().find(|had| had.index == f.index);
        let was_hot = had.is_some_and(is_hot);
        let had_lost = had.is_some_and(|had| same_marks(had, f));
        (is_hot(f) && !was_hot) || (f.marked() && !had_lost)
    };
    let is_told = |&(func, pc): &(u32, u32)| {
        let had = was.functions.iter().find(|had| had.index == func);
        had.is_some_and(|had| had.loops.iter().any(|call| call.pc == pc))
    };
    now.functions.iter().any(is_more) || !outside.iter().all(is_told)
}

/// What a run's findings come to, held against the profile it read.
pub(crate) struct Outcome {
    /// Keeping them would change the file: what [`keep`] would make of the
    /// two, the bound and the settling included, is not what is kept. What
    /// a run asks before it writes.
    pub(crate) news: bool,
    /// The kept profile as it stands after the run, where the run agreed
    /// with it and a function of it is hot: what the run found changes
    /// nothing of it but which functions are settled, and a function of it
    /// was sampled as often in one run as makes a question worth its cost
    /// for a script as long as this one ([`ask_bucket`]). It is the first
    /// thing a run asks before it starts a compiler nobody asked for
    /// (decision 0009).
    pub(crate) agreed: Option<Profile>,
}

/// What the findings of a run come to that read `kept` (`None` where there
/// was none). `ask` is the script's own floor for a question
/// ([`ask_bucket`]).
pub(crate) fn outcome(kept: Option<&Profile>, found: &Profile, ask: u8) -> Outcome {
    match (kept, after(kept, found)) {
        (Some(kept), Some(mut after)) => {
            let news = after != *kept;
            let agreed = agrees(kept, &mut after, ask).then_some(after);
            Outcome { news, agreed }
        }
        // Nothing was kept, or what was is of another measure and gives
        // its place to a run that found a function.
        _ => Outcome {
            news: !found.functions.is_empty(),
            agreed: None,
        },
    }
}

/// What a question costs, in machine instructions, however short the
/// script is: the process, the compiler started twice, a small script
/// read, checked, lowered and compiled, and what cig pays to keep the
/// answer. Counted with its kernel's part, and for a compiler this home
/// has asked before (docs/research/cost-model.md, "What a question
/// costs").
const QUESTION: u64 = 15_000_000;

/// The same, for each byte of the script.
const QUESTION_A_BYTE: u64 = 3_900;

/// The most machine code saves of one step, in machine instructions: what
/// it saves of a step of `fib`, whose steps are calls, the greatest of the
/// 25 benchmark programs (the same page).
const SAVED_A_STEP: u64 = 300;

/// The runs to come a compile is weighed against, as the compiler weighs
/// it (cig-compile's decision 0010).
const RUNS: u64 = 16;

/// The fewest samples in one run that make a function of a script of
/// `bytes` worth asking a compiler about, as the bucket a profile keeps
/// them in.
///
/// Two to that many counts are as many quanta of steps, and a run cannot
/// save more than [`SAVED_A_STEP`] of each. The floor is where [`RUNS`]
/// runs of that pay for the question: below it the answer is no whatever
/// the compiler finds, and the question alone would cost more than the
/// script can win. For a script of up to 75 kB that is any function warm
/// enough to be in the profile; a script of a megabyte needs 64 samples.
pub(crate) fn ask_bucket(bytes: usize) -> u8 {
    let bytes = u64::try_from(bytes).unwrap_or(u64::MAX);
    let question = QUESTION_A_BYTE
        .saturating_mul(bytes)
        .saturating_add(QUESTION);
    let a_sample = RUNS * feedback::QUANTUM * SAVED_A_STEP;
    let least = u64::from(feedback::KEPT).ilog2() as u8;
    let mut bucket = least;
    while bucket < 63 && a_sample.saturating_mul(1 << bucket) < question {
        bucket += 1;
    }
    bucket
}

/// What a question takes, in the processor's cycles, its kernel's part
/// included (decision 0015): two processes, a small script read, checked,
/// lowered and weighed, and a hot loop or two of it compiled. In time, and not
/// in instructions as [`QUESTION`] has it: a compiler that starts executes
/// hardly two instructions a cycle, and a loop of bytecode five or six.
const ASKING: u64 = 30_000_000;

/// The same, for each byte of the script.
const ASKING_A_BYTE: u64 = 1_500;

/// What a step of bytecode takes, in cycles: 41 over the 25 benchmark programs
/// all together, 61 in the median one.
const A_STEP: u64 = 50;

/// What a run's samples count when it asks for the first time, where the compiler has a
/// processor to itself: 225,000 steps of its bytecode, some three milliseconds.
///
/// What the question takes is that processor's time, so [`asks_after`] says nothing here. It's a
/// measured number (decision 0015, section 2). A run that asks after 75,000 or 150,000 steps
/// gets no machine code from some scripts, since what has run of them by then wouldn't pay for
/// it, and has to ask again. One that asks after 600,000 has waited for nothing.
pub(crate) const ASKS_BESIDE_AFTER: u64 = 110;

/// The samples of its bytecode a run takes before it asks a compiler while it
/// still runs (decision 0015), for a script of `bytes`.
///
/// By then the run has taken as long as the question will. So a question never
/// doubles what a run costs, however soon the run ends after it, and a run
/// that goes on for as long again has its answer for most of that. For a
/// script of 2 kB that is 40 samples, some seven milliseconds; for one of a
/// megabyte 1,900.
pub(crate) fn asks_after(bytes: usize) -> u64 {
    let bytes = u64::try_from(bytes).unwrap_or(u64::MAX);
    let takes = ASKING_A_BYTE.saturating_mul(bytes).saturating_add(ASKING);
    (takes / (feedback::QUANTUM * A_STEP)).max(u64::from(feedback::WARM))
}

/// What it takes to compile an instruction of bytecode, in the processor's cycles, all told: in
/// 13 scripts that had 23 to 380 instructions in warm functions it was 0.4 to 3.3 million for
/// each, and one million in the middle (30 December 2026).
const ASKING_AN_INSTRUCTION: u64 = 1_000_000;

/// [`asks_after`] where the run pays for the compile itself, since there's one processor for both
/// (decision 0015): the samples it takes before it asks with `warm` instructions of bytecode in
/// its warm functions.
///
/// With processors to spare a question costs a run nothing, and it comes early. Here a run that
/// ends while the compiler works has paid for nothing. So it asks when it has taken as long as
/// that work will: then it's half as long again at the worst, and one that goes on for four times
/// as long comes out ahead. Before that it's what it was with no compiler at all.
pub(crate) fn asks_alone_after(warm: u64) -> u64 {
    warm.saturating_mul(ASKING_AN_INSTRUCTION) / (feedback::QUANTUM * A_STEP)
}

/// `after`, the kept profile with a run's findings merged in, holds a
/// function that was sampled `ask`'s count or more in one run, and is
/// `kept` but for which functions are settled: the run found no
/// site, no wider set, no higher bucket and no mark that the file did
/// not hold.
///
/// The cheaper question first: a script with a warm function that never
/// ran so long (most of them) is told no after one look at each of its
/// functions' buckets, and nothing is compared or copied for it. The
/// comparison itself copies nothing either: `after` is given the file's
/// word for which functions are settled, compared whole, and given its
/// own word back.
fn agrees(kept: &Profile, after: &mut Profile, ask: u8) -> bool {
    let hot = Bucket::Samples(ask);
    if !after.functions.iter().any(|f| f.bucket >= hot) {
        return false;
    }
    if after.functions.len() != kept.functions.len() {
        return false;
    }
    let own: Vec<bool> = after.functions.iter().map(|f| f.settled).collect();
    for (function, was) in after.functions.iter_mut().zip(&kept.functions) {
        function.settled = was.settled;
    }
    let same = *after == *kept;
    for (function, settled) in after.functions.iter_mut().zip(own) {
        function.settled = settled;
    }
    same
}

/// What the kept profile is with `found` merged into it, held to the
/// bound and settled, as [`keep`] makes it. `None` where the two do not
/// merge.
pub(crate) fn after(kept: Option<&Profile>, found: &Profile) -> Option<Profile> {
    let mut after = found.clone();
    after.judged = profile::NOT_JUDGED;
    if let Some(kept) = kept {
        after = kept.clone();
        after.merge(found).ok()?;
        // A merge with a profile nobody judged clears the judging, and a
        // run's write never touches it.
        after.judged = kept.judged;
    }
    bound(&mut after);
    settle(&mut after, kept);
    Some(after)
}

/// The kept profile is so near its bound that a function it holds no
/// record of would find no room, or put another one out.
pub(crate) fn full(kept: &Profile) -> bool {
    kept.encoded_len() > MOST_PROFILE / 4 * 3
}

/// This process may write where the profiles are kept: `false` on a file
/// system that is read-only, and where the folder is a link or is not this
/// user's own, which no profile is written through ([`modcache::own_dir`]).
/// A run asks once, before it records anything for a file it could not
/// write. What only the write itself finds out (a full disk, a file that is
/// no key in the profile key's place) it does not say.
pub(crate) fn writable() -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let own = root();
        let at = match fs::symlink_metadata(&own) {
            Ok(_) if !modcache::is_own_dir(&own) => return false,
            Ok(_) => own,
            Err(_) => super::tin::dir(),
        };
        let Ok(at) = std::ffi::CString::new(at.as_os_str().as_bytes()) else {
            return false;
        };
        // SAFETY: `access` reads the path it is handed, which ends in a
        // zero byte and lives until the call is over.
        unsafe { libc::access(at.as_ptr(), libc::W_OK) == 0 }
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Hold `kept` to the bound, where it is past it. First a function whose
/// own record is longer than [`MOST_RECORD`] loses sites ([`trim`]).
/// Then what fits is kept, hottest first: by bucket from the highest
/// (one that was only reached is below every count), the lowest index
/// first among equals, each function that still fits beside those
/// already kept. Where the last mark goes with a function, the maker
/// goes too.
fn bound(kept: &mut Profile) {
    if kept.encoded_len() <= MOST_PROFILE {
        return;
    }
    kept.functions.iter_mut().for_each(trim);
    let mut order: Vec<(std::cmp::Reverse<Bucket>, u32, usize)> = kept
        .functions
        .iter()
        .map(|function| {
            (
                std::cmp::Reverse(function.bucket),
                function.index,
                function.encoded_len(),
            )
        })
        .collect();
    order.sort_unstable();
    let mut len = profile::HEADER_LEN;
    let mut stays = HashSet::new();
    for (_, index, takes) in order {
        if len + takes <= MOST_PROFILE {
            stays.insert(index);
            len += takes;
        }
    }
    kept.functions
        .retain(|function| stays.contains(&function.index));
    if !kept.marked() {
        kept.maker = profile::NO_MAKER;
    }
}

/// Cut a function's record to [`MOST_RECORD`] bytes, where it is longer:
/// its longest sites go, whole, the highest pc first among sites of one
/// length, until the record fits or no site is left. A site that goes is
/// a pc with no record, which a compiler reads as a pc nothing is known
/// of. Its loops and its marks are a few bytes each and stay.
fn trim(function: &mut Function) {
    let mut len = function.encoded_len();
    if len <= MOST_RECORD {
        return;
    }
    let mut order: Vec<(usize, u32)> = function
        .sites
        .iter()
        .map(|site| (site.encoded_len(), site.pc))
        .collect();
    // The longest first, and of one length the highest pc first.
    order.sort_unstable_by_key(|&site| std::cmp::Reverse(site));
    let mut gone = HashSet::new();
    for (takes, pc) in order {
        if len <= MOST_RECORD {
            break;
        }
        gone.insert(pc);
        len -= takes;
    }
    function.sites.retain(|site| !gone.contains(&site.pc));
}

/// What [`judge`] came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Judged {
    /// The file now holds the word.
    Written,
    /// It held it already: nothing was written.
    Same,
    /// Nothing was written: the kept profile no longer hands over what
    /// was looked at, or there is none. What was judged is not what is
    /// kept, and the next look judges that.
    Changed,
}

/// Whose judging a word is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By<'a> {
    /// The compiler this cig trusts, by its maker: the file at the
    /// trusted path under any mark the trust record knows of it
    /// ([`nativecache::maker_at`]). The same bytes are the same compiler,
    /// whatever their mark.
    Maker(&'a [u8; 32]),
    /// A file whose maker is not known, by its mark: one no `warm` has
    /// accepted, which a run cannot hash.
    Mark(&'a nativecache::Mark),
}

/// What a word says of a judging.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// A process set out to ask a compiler, for the first, second or
    /// third time (1 to [`MOST_TRIES`]), and no verdict was written over
    /// it: it was stopped, or what stopped it may pass.
    Tried(u8),
    /// A compiler was asked, or was refused for good, and what came of
    /// it stands until the profile or the compiler changes.
    Final,
}

/// How often a process sets out to ask a compiler about one judging
/// before runs stop starting it.
pub const MOST_TRIES: u8 = 3;

/// One judging of a kept profile: of what the profile hands over, by one
/// compiler at one path, for this cig. It gives the four words a
/// profile's header can hold of it ([`Judging::word`]) and reads one
/// back ([`Judging::read`]).
///
/// A word is `blake3("cig profile judged 2\0" ‖ version ‖ 0 ‖ looked ‖
/// tag ‖ who ‖ path ‖ k)`:
///
/// - `version`: this cig's version. Two cigs that share a home keep the
///   same profile where they lower a script to the same module, and a
///   compiler built for one is refused by the other: neither's verdict
///   is the other's.
/// - `looked`: the hash of what the compiler is handed of the profile,
///   with every function unsettled ([`looked_at`]).
/// - `tag` and `who`: `m` and the maker, or `f` and the file's mark in
///   its 32 bytes ([`By`]).
/// - `path`: the bytes of the compiler's path. Everything before it has
///   a length of its own and one byte follows it, so it needs none.
/// - `k`, one byte: 0 for a verdict, 1 to 3 for a try ([`Verdict`]).
///
/// Everything but `k` is taken into one hasher once; each word is that
/// state with one byte more. A reader spends one such end for each
/// value it has to tell apart, and never hashes the profile twice.
///
/// This is the one place a word is computed: [`judge`] writes what this
/// gives and every reader compares with it.
pub struct Judging {
    /// The hasher after everything but the last byte.
    said: blake3::Hasher,
    /// The hash of what was looked at.
    looked: [u8; 32],
}

/// The hash of what a compiler whose maker is `maker` is handed of
/// `kept`, as a judging holds it: [`handed`]'s profile (no judging, no
/// maker's name, no mark but that maker's own, and none at all for a
/// file whose maker is not known), with every function unsettled.
///
/// Which functions are settled is a run's word about its own
/// recordings: it tells the next run what to record, and a compiler
/// nothing it compiles from. A run that settles one function more
/// changes no site, no set, no count and no mark, so it does not
/// un-judge the profile: a compiler asked again would be handed the
/// same to weigh. (What a compiler is handed, and what an entry records
/// it was built from, keeps the word as it is: [`handed`].)
fn looked_at(kept: &Profile, maker: Option<&[u8; 32]>) -> Option<[u8; 32]> {
    let mut theirs = kept.for_compiler();
    if Some(&kept.maker) != maker {
        theirs.drop_marks();
    }
    for function in &mut theirs.functions {
        function.settled = false;
    }
    let bytes = theirs.to_bytes().ok()?;
    Some(*blake3::hash(&bytes).as_bytes())
}

impl Judging {
    /// The judging of `kept` as it stands by the compiler at `compiler`.
    /// `None` for a profile the writer refuses and for a path that has
    /// no bytes to hash (one that is not text, on a system whose paths
    /// are not bytes).
    pub fn of(kept: &Profile, compiler: &Path, by: By<'_>) -> Option<Judging> {
        let maker = match by {
            By::Maker(maker) => Some(maker),
            By::Mark(_) => None,
        };
        let looked = looked_at(kept, maker)?;
        let mut said = blake3::Hasher::new();
        said.update(JUDGED_PREFIX);
        said.update(crate::VERSION.as_bytes());
        said.update(&[0]);
        said.update(&looked);
        match by {
            By::Maker(maker) => {
                said.update(b"m");
                said.update(maker);
            }
            By::Mark(mark) => {
                said.update(b"f");
                said.update(&mark.said());
            }
        }
        said.update(nativecache::compiler_path_bytes(compiler)?);
        Some(Judging { said, looked })
    }

    /// The word that says `verdict` of this judging.
    pub fn word(&self, verdict: Verdict) -> [u8; 32] {
        let k = match verdict {
            Verdict::Final => 0,
            Verdict::Tried(k) => k.clamp(1, MOST_TRIES),
        };
        let mut said = self.said.clone();
        said.update(&[k]);
        *said.finalize().as_bytes()
    }

    /// What `word`, a profile's `judged`, says of this judging: `None`
    /// where it is the word of another judging (another profile, another
    /// compiler, another cig) or of none.
    pub fn read(&self, word: &[u8; 32]) -> Option<Verdict> {
        if *word == profile::NOT_JUDGED {
            return None;
        }
        let tries = (1..=MOST_TRIES).map(Verdict::Tried);
        std::iter::once(Verdict::Final)
            .chain(tries)
            .find(|verdict| self.word(*verdict) == *word)
    }

    /// No run starts a process for this judging any more: `word` says a
    /// verdict, or that a process set out [`MOST_TRIES`] times. What a
    /// run asks, with two ends of the hash; anything less asks again.
    pub fn stands(&self, word: &[u8; 32]) -> bool {
        *word != profile::NOT_JUDGED
            && (self.word(Verdict::Final) == *word
                || self.word(Verdict::Tried(MOST_TRIES)) == *word)
    }
}

/// Write what `verdict` says of `looked`, a judging of the kept profile
/// of `module` by the compiler at `compiler`, into that profile's
/// header. The file is read again, and the word is written only where
/// the profile still hands that compiler what was looked at. Where
/// another writer changed the profile since the look, nothing is
/// written and the answer is [`Judged::Changed`]: the word in the header
/// stays whatever it was, and is the word of no judging of what is
/// kept, so the profile reads as not judged.
///
/// A verdict ([`Verdict::Final`]) is written whatever came of the look:
/// a compiler that failed on the script, or was refused, is asked about
/// this profile again when the profile or the compiler changes, and at
/// no run before. A try ([`Verdict::Tried`]) is written before a
/// compiler is started, so that a process that is stopped leaves a
/// trace, and a run counts it.
///
/// Refused with raised rights, as [`keep`] is.
pub fn judge(
    module: &[u8; 32],
    looked: &Judging,
    compiler: &Path,
    by: By<'_>,
    verdict: Verdict,
) -> io::Result<Judged> {
    let raised = crate::program::privileged();
    judge_as(module, looked, compiler, by, verdict, raised)
}

/// [`judge`], told whether the process runs with more than its caller's
/// rights.
fn judge_as(
    module: &[u8; 32],
    looked: &Judging,
    compiler: &Path,
    by: By<'_>,
    verdict: Verdict,
    raised: bool,
) -> io::Result<Judged> {
    if raised {
        return Err(raised_rights(
            "cig is running with more rights than its caller, and with those it judges no profile",
        ));
    }
    let Some(read) = read_again(module) else {
        return Ok(Judged::Changed);
    };
    let now = Judging::of(&read.kept, compiler, by)
        .ok_or_else(|| invalid("the compiler's path has no bytes to judge by"))?;
    if now.looked != looked.looked {
        return Ok(Judged::Changed);
    }
    let word = now.word(verdict);
    if read.kept.judged == word {
        return Ok(Judged::Same);
    }
    let judged = Profile {
        judged: word,
        ..read.kept
    };
    let mut bytes = judged.to_bytes().map_err(invalid)?;
    let key = modcache::mac_key(KEY_FILE, false)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no profile key"))?;
    let tag = mac(&key, &bytes);
    bytes.extend_from_slice(tag.as_bytes());
    SHELF.place(&name_of(module), &bytes)?;
    Ok(Judged::Written)
}

/// What a compiler is handed of a kept profile, and what an entry built
/// from it records.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Handed {
    /// The profile's bytes as the compiler is handed them.
    pub bytes: Vec<u8>,
    /// Their BLAKE3: the hash the entry's header records (decision
    /// 0008, section 8).
    pub hash: [u8; 32],
}

/// What a compiler whose maker is `maker` is handed of `kept`: the
/// profile without the marks of any other maker, and without its judging
/// and its maker's name ([`Profile::for_compiler`]), in its bytes, with
/// their hash.
///
/// `cig cherry warm` hands over the bytes and records the hash, for a
/// kept profile and for a file the user names alike. A run that holds an
/// entry and the kept profile asks the same question to learn whether
/// the entry was built from the profile as it stands: it was where this
/// hash is the one in the entry's header. And the hash is what a
/// judging's word is made of ([`Judging`]). `None` for a profile the
/// writer refuses.
pub fn handed(kept: &Profile, maker: &[u8; 32]) -> Option<Handed> {
    handed_to(kept, Some(maker))
}

/// [`handed`], for a compiler whose maker isn't known yet: every mark is another's.
pub fn handed_to_any(kept: &Profile) -> Option<Handed> {
    handed_to(kept, None)
}

/// [`handed`], for the compiler this cig trusts or for none: with no
/// compiler trusted every mark is another's.
fn handed_to(kept: &Profile, maker: Option<&[u8; 32]>) -> Option<Handed> {
    let mut theirs = kept.for_compiler();
    if Some(&kept.maker) != maker {
        theirs.drop_marks();
    }
    let bytes = theirs.to_bytes().ok()?;
    Some(Handed {
        hash: *blake3::hash(&bytes).as_bytes(),
        bytes,
    })
}

/// The kept profiles and their size, for `cig tin`.
pub fn stats() -> Stats {
    SHELF.stats()
}

/// The module the file at `path` says it is a profile of, when it starts
/// as a profile of this format does, is no longer than a profile is
/// kept, and lies under the name that module gives it. Read from its
/// first bytes alone, with no MAC checked: a wrong answer here keeps or
/// drops a profile and never hands one to anything.
fn module_of(path: &Path, meta: &fs::Metadata) -> Option<[u8; 32]> {
    if meta.len() > MAX_FILE {
        return None;
    }
    let mut head = [0u8; MODULE_AT + 32];
    modcache::open_plain(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .ok()?;
    let (start, module) = head.split_at(MODULE_AT);
    let format = profile::FORMAT.to_le_bytes();
    if !start.starts_with(&profile::MAGIC)
        || start.get(profile::MAGIC.len()..profile::MAGIC.len() + format.len())? != format
    {
        return None;
    }
    let module: [u8; 32] = module.try_into().ok()?;
    let named = path.file_name().and_then(|n| n.to_str());
    (named == Some(hex::encode(name_of(&module)).as_str())).then_some(module)
}

/// Why no profile is kept on this machine, when none can be: something
/// stands in the place of the profile key, of the profiles' folder or of
/// one of the folders in it that cig will not use. `None` when nothing is
/// wrong, which includes a machine that never kept a profile. For `cig
/// doctor`: nothing else says so, because a profile that cannot be kept
/// fails no run, and one that cannot be read is no profile.
pub fn problem() -> Option<String> {
    let key = super::seal::keys_dir().join(KEY_FILE);
    if let Some(why) = modcache::key_refusal(&key) {
        return Some(format!(
            "the profile key {} is not used ({why}); remove it and the next run that keeps a profile makes a new one",
            crate::crash::tilde(&key)
        ));
    }
    let root = root();
    if fs::symlink_metadata(&root).is_err() {
        return None;
    }
    if !modcache::is_own_dir(&root) {
        return Some(format!(
            "{} is not a folder of your own, so no profile is kept there; remove it and the next run that keeps a profile makes it",
            crate::crash::tilde(&root)
        ));
    }
    // One of the 256 folders a name's first two digits choose: the
    // profiles that belong in it are not kept while it is another's.
    let is_shard = |path: &Path| {
        let name = path.file_name().and_then(|name| name.to_str());
        name.is_some_and(|name| name.len() == 2 && name.bytes().all(|b| b.is_ascii_hexdigit()))
    };
    let shard = fs::read_dir(&root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .find(|path| is_shard(path) && !modcache::is_own_dir(path))?;
    Some(format!(
        "{} is not a folder of your own, so the profiles that belong in it are not kept; remove it and the next run that keeps one of them makes it",
        crate::crash::tilde(&shard)
    ))
}

/// What `cig tin gc` removes, run after the module cache's own sweep: a
/// profile whose module no kept module has any more and whose own file
/// was not read or written for as long as a module is kept unloaded
/// ([`modcache::KEEP`]), both; a file that is no profile this cig reads
/// (another start or format, longer than the bound) or lies under
/// another name than its own; and a temporary file older than an hour.
/// Folders left empty go too. Returns what was removed and what is left.
///
/// A module is kept under a key that takes in cig's own build, so the
/// sweep before this one removes every module an earlier build kept, the
/// moment cig is built or installed again. A profile is named by the
/// module's own hash so that the new build finds it: it stays through
/// that sweep, and goes only when no run has read it or kept into it
/// for those thirty days too. While its module is kept, it is not aged
/// at all. Every profile is safe to remove: the runs of its script find
/// it again.
pub fn sweep() -> Stats {
    let kept = nativecache::kept_modules();
    SHELF.sweep(|path, meta, old| {
        module_of(path, meta).is_none_or(|module| old && !kept.contains(&module))
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use cig_native::profile::{Left, Loop, Seen, Site};
    use cig_native::tagset::{Lists, TagSet};
    use std::cell::Cell;
    use std::time::{Duration, SystemTime};

    /// A scratch state directory and keys directory for one test.
    pub(crate) struct Home {
        tmp: tempfile::TempDir,
        _lock: std::sync::MutexGuard<'static, ()>,
        old: [Option<std::ffi::OsString>; 2],
    }

    const VARS: [&str; 2] = ["CIGSCRIPT_HOME", "CIG_KEYS_DIR"];

    impl Home {
        pub(crate) fn new() -> Home {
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

    // The values a run's samples are taken with: any three, the same in
    // every profile here but where a test says otherwise.
    const QUANTUM: u32 = 16_381;
    const WINDOW: u64 = 256;
    const WARM: u32 = 4;

    const MODULE: [u8; 32] = [7; 32];
    const MAKER: [u8; 32] = [0xC1; 32];
    const OTHER_MAKER: [u8; 32] = [0xC2; 32];

    fn found_of(module: [u8; 32], functions: Vec<Function>) -> Profile {
        Profile {
            functions,
            ..Profile::new(module, QUANTUM, WINDOW, WARM)
        }
    }

    fn found(functions: Vec<Function>) -> Profile {
        found_of(MODULE, functions)
    }

    fn int_site(pc: u32) -> Site {
        Site {
            pc,
            seen: Seen::Operands {
                left: TagSet::INT,
                right: TagSet::INT,
                lists: Lists::NONE,
            },
        }
    }

    /// A function sampled to bucket `k`, with an operand site at each of
    /// `pcs`.
    fn warm(index: u32, k: u8, pcs: &[u32]) -> Function {
        Function {
            sites: pcs.iter().copied().map(int_site).collect(),
            ..Function::new(index, Bucket::Samples(k))
        }
    }

    fn file_of(module: &[u8; 32]) -> PathBuf {
        path_of(&name_of(module))
    }

    fn profile_key() -> [u8; 32] {
        modcache::mac_key(KEY_FILE, false).expect("the profile key")
    }

    /// Put `said` in the place of `module`'s profile, under a MAC made
    /// with `key`: a file no `keep` wrote.
    fn put(module: &[u8; 32], said: &[u8], key: &[u8; 32]) {
        let mut bytes = said.to_vec();
        bytes.extend_from_slice(mac(key, said).as_bytes());
        put_raw(module, &bytes);
    }

    fn put_raw(module: &[u8; 32], bytes: &[u8]) {
        let path = file_of(module);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let _ = fs::remove_file(&path);
        fs::write(&path, bytes).unwrap();
    }

    /// The test's compiler: a file in the scratch folder, made where
    /// there is none, with its mark.
    fn compiler(home: &Home) -> (PathBuf, nativecache::Mark) {
        let compiler = home.tmp.path().join("cig-cherry");
        if fs::symlink_metadata(&compiler).is_err() {
            fs::write(&compiler, b"a compiler").unwrap();
        }
        let mark = nativecache::Mark::of(&compiler).unwrap();
        (compiler, mark)
    }

    /// Record `maker` as the compiler this cig trusts, as a `warm` does.
    fn trust(home: &Home, maker: &[u8; 32]) {
        let (compiler, mark) = compiler(home);
        nativecache::trust(maker, mark, &compiler).unwrap();
    }

    fn set_age(path: &Path, age: Duration) {
        let f = fs::OpenOptions::new().write(true).open(path).unwrap();
        f.set_modified(SystemTime::now() - age).unwrap();
    }

    /// A function whose record is exactly `len` bytes: one field site
    /// with one shape of one key, as long as it takes. 22 bytes at the
    /// least and 4,117 at the most.
    fn long(index: u32, bucket: Bucket, len: usize) -> Function {
        // The function's 10 bytes, the site's 5, the counts of shapes,
        // of keys and of the key's bytes, 2 each, and the mark.
        let key = "k".repeat(len - 22 + 1);
        let function = Function {
            sites: vec![Site {
                pc: 1,
                seen: Seen::Field {
                    shapes: vec![vec![key]],
                    more: false,
                },
            }],
            ..Function::new(index, bucket)
        };
        assert_eq!(function.encoded_len(), len);
        function
    }

    /// A profile of `MODULE` whose bytes are exactly `len` long, every
    /// function sampled warm.
    fn sized(len: usize) -> Profile {
        let mut rest = len - profile::HEADER_LEN;
        let mut functions = Vec::new();
        while rest > 4117 {
            functions.push(long(functions.len() as u32, Bucket::Samples(3), 4000));
            rest -= 4000;
        }
        functions.push(long(functions.len() as u32, Bucket::Samples(3), rest));
        let whole = found(functions);
        assert_eq!(whole.encoded_len(), len);
        whole
    }

    /// The indexes of the functions the kept profile of `MODULE` holds.
    fn kept_indexes() -> Vec<u32> {
        let kept = read(&MODULE).expect("a kept profile");
        kept.functions.iter().map(|f| f.index).collect()
    }

    #[test]
    fn the_name_is_a_hash_of_the_module_and_the_file_lies_in_a_folder_of_its_own() {
        let _home = Home::new();
        let said = [b"cig kept profile 1\0".as_slice(), &MODULE].concat();
        let name = name_of(&MODULE);
        assert_eq!(name, *blake3::hash(&said).as_bytes());
        assert_ne!(name, name_of(&[8; 32]));
        // Not the native entry's name for the module, nor the module's
        // own hash: a tag of its own.
        if let Some(arch) = cig_native::Arch::host() {
            assert_ne!(name, nativecache::name_of(&MODULE, arch));
        }
        assert_ne!(name, MODULE);
        let digits = hex::encode(name);
        assert_eq!(
            path_of(&name),
            crate::burn::tin::dir()
                .join("profiles")
                .join(&digits[..2])
                .join(&digits)
        );
        assert_eq!(
            (DIR, KEY_FILE, MAX_FILE),
            ("profiles", "profile.key", 32_768)
        );
    }

    #[test]
    fn a_kept_profile_reads_back_and_keeping_it_again_writes_nothing() {
        let home = Home::new();
        assert_eq!(read(&MODULE), None);
        let ran = found(vec![warm(3, 2, &[9, 4]), warm(1, 5, &[2])]);
        assert_eq!(keep(&ran).unwrap(), Kept::Written);
        // What was found, as its bytes read back.
        let want = Profile::from_bytes(&ran.to_bytes().unwrap()).unwrap();
        assert_eq!(read(&MODULE), Some(want.clone()));
        // The file is the profile's bytes and then their MAC under the
        // profile key, which is a file of its own.
        let path = file_of(&MODULE);
        let file = fs::read(&path).unwrap();
        let said = want.to_bytes().unwrap();
        assert_eq!(file.len(), said.len() + 32);
        assert_eq!(file[..said.len()], said);
        assert_eq!(file[said.len()..], *mac(&profile_key(), &said).as_bytes());
        assert!(home.made("keys/profile.key"));
        assert!(!home.made("keys/module.key") && !home.made("keys/native.key"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let mode = |path: &Path| fs::symlink_metadata(path).unwrap().mode() & 0o777;
            assert_eq!(mode(&path), 0o600);
            assert_eq!(mode(path.parent().unwrap()), 0o700);
            assert_eq!(mode(&home.tmp.path().join("keys/profile.key")), 0o600);
        }
        // The same again: nothing is written. The file is the one that
        // was there, not one put in its place with the same bytes.
        #[cfg(unix)]
        let inode = std::os::unix::fs::MetadataExt::ino(&fs::symlink_metadata(&path).unwrap());
        set_age(&path, Duration::from_secs(600));
        let aged = fs::symlink_metadata(&path).unwrap().modified().unwrap();
        assert_eq!(keep(&ran).unwrap(), Kept::Same);
        let after = fs::symlink_metadata(&path).unwrap();
        assert_eq!(after.modified().unwrap(), aged, "it was written again");
        #[cfg(unix)]
        assert_eq!(
            std::os::unix::fs::MetadataExt::ino(&after),
            inode,
            "another file is in its place"
        );
        assert_eq!(fs::read(&path).unwrap(), file);
        // Nor where the run found less than is kept.
        assert_eq!(keep(&found(vec![warm(3, 1, &[9])])).unwrap(), Kept::Same);
        assert_eq!(fs::read(&path).unwrap(), file);
        // No temporary file is left beside it.
        let beside: Vec<_> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .flatten()
            .map(|f| f.file_name())
            .collect();
        assert_eq!(beside.len(), 1, "{beside:?}");
    }

    #[test]
    fn a_read_makes_nothing_and_so_does_a_keep_of_nothing() {
        let home = Home::new();
        assert_eq!(read(&MODULE), None);
        assert!(!home.made("home") && !home.made("keys"));
        // A profile with no function, where no file is: nothing to keep.
        assert_eq!(keep(&found(Vec::new())).unwrap(), Kept::Same);
        assert!(!home.made("home/tin/profiles") && !home.made("keys/profile.key"));
        assert_eq!(read(&MODULE), None);
        assert_eq!(stats(), Stats::default());
    }

    #[test]
    fn a_keep_merges_into_what_is_kept_and_writes_only_what_changes_it() {
        let _home = Home::new();
        assert_eq!(keep(&found(vec![warm(1, 2, &[5])])).unwrap(), Kept::Written);
        // Another function, another site of the first, and a wider set at
        // the site both saw: each is in the file afterwards.
        let mut wider = warm(1, 1, &[5, 8]);
        wider.sites[0].seen = Seen::Operands {
            left: TagSet::FLOAT,
            right: TagSet::INT,
            lists: Lists::NONE,
        };
        assert_eq!(
            keep(&found(vec![wider, warm(4, 0, &[1])])).unwrap(),
            Kept::Written
        );
        let kept = read(&MODULE).unwrap();
        assert_eq!(kept_indexes(), [1, 4]);
        assert_eq!(kept.functions[0].bucket, Bucket::Samples(2));
        assert_eq!(
            kept.functions[0].sites,
            [
                Site {
                    pc: 5,
                    seen: Seen::Operands {
                        left: TagSet::INT.join(TagSet::FLOAT),
                        right: TagSet::INT,
                        lists: Lists::NONE,
                    },
                },
                int_site(8)
            ]
        );
        // What it holds already changes nothing.
        assert_eq!(keep(&found(vec![warm(1, 2, &[5])])).unwrap(), Kept::Same);
        // A higher bucket and a loop's bucket are changes, each written
        // once.
        let mut hotter = warm(1, 6, &[]);
        hotter.loops = vec![Loop { pc: 3, bucket: 4 }];
        assert_eq!(keep(&found(vec![hotter.clone()])).unwrap(), Kept::Written);
        assert_eq!(keep(&found(vec![hotter])).unwrap(), Kept::Same);
        let kept = read(&MODULE).unwrap();
        assert_eq!(kept.functions[0].bucket, Bucket::Samples(6));
        assert_eq!(kept.functions[0].loops, [Loop { pc: 3, bucket: 4 }]);
        assert_eq!(kept_indexes(), [1, 4]);
        // Nothing here was judged, and a run's word for it is not read.
        assert_eq!(kept.judged, profile::NOT_JUDGED);
        let said = Profile {
            judged: [9; 32],
            ..found(vec![warm(1, 2, &[5])])
        };
        assert_eq!(keep(&said).unwrap(), Kept::Same);
        let said = Profile {
            judged: [9; 32],
            ..found(vec![warm(7, 2, &[5])])
        };
        assert_eq!(keep(&said).unwrap(), Kept::Written);
        assert_eq!(read(&MODULE).unwrap().judged, profile::NOT_JUDGED);
    }

    /// A function with a site at each of `pcs`, said to be settled.
    fn settled(index: u32, pcs: &[u32]) -> Function {
        Function {
            settled: true,
            ..warm(index, 2, pcs)
        }
    }

    /// What the kept profile of `MODULE` holds of function 1: whether it
    /// is settled, and the pcs of its sites.
    fn kept_of_1() -> (bool, Vec<u32>) {
        let kept = read(&MODULE).expect("a kept profile");
        let f = kept.functions.iter().find(|f| f.index == 1).expect("fn1");
        (f.settled, f.sites.iter().map(|site| site.pc).collect())
    }

    #[test]
    fn a_function_is_written_settled_only_over_the_sites_the_file_held() {
        let _home = Home::new();
        let path = file_of(&MODULE);
        // The file holds site 5 of the function, not settled. Two runs
        // read that. Each records the function, finds a site of its own,
        // records it again to nothing new, and says it is settled.
        assert_eq!(keep(&found(vec![warm(1, 2, &[5])])).unwrap(), Kept::Written);
        let both_read = fs::read(&path).unwrap();
        let (run_a, run_b) = (
            found(vec![settled(1, &[5, 8])]),
            found(vec![settled(1, &[5, 9])]),
        );
        // The first keeps: it added a site to the file, so the file's
        // record is not one its run added nothing to.
        assert_eq!(keep(&run_a).unwrap(), Kept::Written);
        assert_eq!(kept_of_1(), (false, vec![5, 8]));
        // The second had read the file before that rename and renames
        // over it: the file as both read it, and then its keep.
        fs::write(&path, &both_read).unwrap();
        assert_eq!(keep(&run_b).unwrap(), Kept::Written);
        // Site 8 is lost with the first one's write, and the function is
        // not settled without it: the next run records it again.
        assert_eq!(kept_of_1(), (false, vec![5, 9]));
        // That run finds site 8 again, and its keep adds it: not settled
        // yet.
        assert_eq!(
            keep(&found(vec![settled(1, &[5, 8, 9])])).unwrap(),
            Kept::Written
        );
        assert_eq!(kept_of_1(), (false, vec![5, 8, 9]));
        // The run after it adds nothing to the file: settled, written
        // once.
        assert_eq!(
            keep(&found(vec![settled(1, &[5, 8, 9])])).unwrap(),
            Kept::Written
        );
        assert_eq!(kept_of_1(), (true, vec![5, 8, 9]));
        assert_eq!(
            keep(&found(vec![settled(1, &[5, 8, 9])])).unwrap(),
            Kept::Same
        );
        // A run that says it of fewer sites than the file holds added
        // nothing either, and changes nothing.
        assert_eq!(keep(&found(vec![settled(1, &[5])])).unwrap(), Kept::Same);
        // A settled function that a later keep adds a site to is not
        // settled over the wider record, whoever says so.
        assert_eq!(
            keep(&found(vec![settled(1, &[5, 12])])).unwrap(),
            Kept::Written
        );
        assert_eq!(kept_of_1(), (false, vec![5, 8, 9, 12]));

        // The file vanished between a run's read and its keep, or held
        // no record of the function: written as the run found it, and
        // not settled.
        fs::remove_file(&path).unwrap();
        assert_eq!(keep(&run_a).unwrap(), Kept::Written);
        assert_eq!(kept_of_1(), (false, vec![5, 8]));
        assert_eq!(
            keep(&found(vec![settled(1, &[5, 8]), settled(2, &[3])])).unwrap(),
            Kept::Written
        );
        let kept = read(&MODULE).unwrap();
        assert_eq!(
            kept.functions.iter().map(|f| f.settled).collect::<Vec<_>>(),
            [true, false]
        );
        // A function with no site at all is no other: the file has to have
        // held it before a run that agrees settles it.
        let of_6 = || read(&MODULE).unwrap().functions[2].settled;
        assert_eq!(keep(&found(vec![settled(6, &[])])).unwrap(), Kept::Written);
        assert!(!of_6());
        assert_eq!(keep(&found(vec![settled(6, &[])])).unwrap(), Kept::Written);
        assert!(of_6());
    }

    #[test]
    fn a_function_that_gains_a_mark_is_not_settled_until_a_run_agrees_with_it() {
        // A guess that failed says the record it was made from is not
        // whole: the next run records the function again.
        let marked = |closed: &[u32], left: &[(u32, u8)], lost: u8| {
            let mut f = settled(1, &[5]);
            f.closed = closed.to_vec();
            f.left = left.iter().map(|&(pc, count)| Left { pc, count }).collect();
            f.lost = lost;
            f
        };
        let was = Profile {
            maker: [7; 32],
            ..found(vec![marked(&[], &[(9, 1)], 0)])
        };
        for (what, gains) in [
            ("a closed point", marked(&[4], &[], 1)),
            ("a place left on a guess", marked(&[], &[(12, 1)], 0)),
        ] {
            let run = Profile {
                maker: [7; 32],
                ..found(vec![gains])
            };
            let once = after(Some(&was), &run).unwrap();
            assert!(!once.functions[0].settled, "{what}");
            assert!(would_change(Some(&was), &run), "{what}");
            // A run that says the same of the file as it is now settles
            // it, and the one after that has nothing to say.
            let twice = after(Some(&once), &run).unwrap();
            assert!(twice.functions[0].settled, "{what}");
            assert!(!would_change(Some(&twice), &run), "{what}");
        }
        // More of what is there already is no news of the function.
        let run = Profile {
            maker: [7; 32],
            ..found(vec![marked(&[], &[(9, 3)], 0)])
        };
        assert!(after(Some(&was), &run).unwrap().functions[0].settled);
    }

    #[test]
    fn a_judging_is_no_news_to_a_run_that_agrees() {
        // What was last judged is the file's, and a run that found what is
        // there writes nothing for it: not once, and not at every run.
        let run = found(vec![settled(1, &[5])]);
        let once = after(None, &run).unwrap();
        let mut kept = after(Some(&once), &run).unwrap();
        assert!(kept.functions[0].settled && !would_change(Some(&kept), &run));
        kept.judged = [3; 32];
        assert!(!would_change(Some(&kept), &run));
        // A run with news leaves the word on what was judged as it is.
        let more = found(vec![settled(1, &[5, 6])]);
        assert!(would_change(Some(&kept), &more));
        assert_eq!(after(Some(&kept), &more).unwrap().judged, [3; 32]);
    }

    #[test]
    fn what_the_bound_drops_again_is_no_news() {
        // Functions that fill the file, hotter than the one the run found:
        // its record does not fit, and a run that finds it again and again
        // has nothing to keep.
        let mut full = found(Vec::new());
        for index in 0..200 {
            let next = Function {
                bucket: Bucket::Samples(9),
                sites: (0..60).map(int_site).collect(),
                ..Function::new(index, Bucket::Samples(9))
            };
            full.functions.push(next);
        }
        let kept = after(None, &full).unwrap();
        assert!(kept.functions.len() < 200 && self::full(&kept));
        let cold = found(vec![Function {
            sites: (0..60).map(int_site).collect(),
            ..Function::new(900, Bucket::Samples(2))
        }]);
        assert!(!would_change(Some(&kept), &cold));
        // One that is hotter than some of them takes a place.
        let hot = found(vec![Function {
            sites: (0..60).map(int_site).collect(),
            ..Function::new(900, Bucket::Samples(12))
        }]);
        assert!(would_change(Some(&kept), &hot));
        assert!(!self::full(&found(vec![settled(1, &[5])])));
    }

    #[cfg(unix)]
    #[test]
    fn a_tin_that_cannot_be_written_is_known_before_anything_is_recorded() {
        use std::os::unix::fs::PermissionsExt;
        let _home = Home::new();
        assert_eq!(keep(&found(vec![warm(1, 2, &[5])])).unwrap(), Kept::Written);
        assert!(writable());
        let to = |mode: u32| fs::set_permissions(root(), fs::Permissions::from_mode(mode)).unwrap();
        to(0o500);
        // Root writes where it likes.
        // SAFETY: `geteuid` only returns the caller's user id.
        let root_user = unsafe { libc::geteuid() } == 0;
        assert_eq!(writable(), root_user);
        to(0o700);
        assert!(writable());
        // A link in the folder's place leads to one that can be written,
        // and nothing is written through it.
        let elsewhere = root().with_file_name("elsewhere");
        fs::rename(root(), &elsewhere).unwrap();
        // Gone, it would be made in the tin.
        assert!(writable());
        std::os::unix::fs::symlink(&elsewhere, root()).unwrap();
        assert!(!writable());
        assert!(keep(&found(vec![warm(1, 2, &[7])])).is_err());
    }

    #[test]
    fn a_word_is_written_only_over_what_was_looked_at() {
        let home = Home::new();
        let (at, mark) = compiler(&home);
        let by = By::Mark(&mark);
        let looked = |kept: &Profile| Judging::of(kept, &at, by).expect("a judging");
        // Nothing kept: nothing to judge.
        let nothing = looked(&found(vec![warm(1, 2, &[5])]));
        let none = judge(&MODULE, &nothing, &at, by, Verdict::Final);
        assert_eq!(none.unwrap(), Judged::Changed);
        assert!(!home.made("home/tin"));
        // Two runs read one file and each keeps: the first's file is
        // looked at, and then the second's lies in its place.
        assert_eq!(keep(&found(vec![warm(1, 2, &[5])])).unwrap(), Kept::Written);
        let base = fs::read(file_of(&MODULE)).unwrap();
        assert_eq!(keep(&found(vec![warm(2, 2, &[5])])).unwrap(), Kept::Written);
        let looked_at = looked(&read(&MODULE).unwrap());
        fs::write(file_of(&MODULE), &base).unwrap();
        assert_eq!(keep(&found(vec![warm(3, 2, &[5])])).unwrap(), Kept::Written);
        let lies_now = looked(&read(&MODULE).unwrap());
        assert_ne!(looked_at.looked, lies_now.looked);
        // The judging of the first is not written over the second: the
        // file is as it was, and reads as not judged.
        let before = fs::read(file_of(&MODULE)).unwrap();
        let stale = judge(&MODULE, &looked_at, &at, by, Verdict::Final);
        assert_eq!(stale.unwrap(), Judged::Changed);
        assert_eq!(fs::read(file_of(&MODULE)).unwrap(), before);
        assert_eq!(read(&MODULE).unwrap().judged, profile::NOT_JUDGED);
        // A judging of what lies there is written, once: a word, and not
        // the hash of what was looked at.
        let judge_now = |verdict| judge(&MODULE, &lies_now, &at, by, verdict);
        assert_eq!(judge_now(Verdict::Final).unwrap(), Judged::Written);
        let kept = read(&MODULE).unwrap();
        assert_eq!(kept.judged, lies_now.word(Verdict::Final));
        assert_ne!(kept.judged, lies_now.looked);
        assert_eq!(kept_indexes(), [1, 3]);
        assert_eq!(judge_now(Verdict::Final).unwrap(), Judged::Same);
        // The word is no part of what is handed over: the judging of the
        // judged file is the same judging.
        assert_eq!(looked(&kept).looked, lies_now.looked);
        // A keep that changes nothing leaves the file, judged as it was.
        assert_eq!(keep(&found(vec![warm(3, 2, &[5])])).unwrap(), Kept::Same);
        assert_eq!(read(&MODULE).unwrap().judged, kept.judged);
        // A keep that changes it leaves the word: it is now the word of
        // no judging of what the file hands over, which is how the
        // change shows.
        assert_eq!(keep(&found(vec![warm(4, 2, &[5])])).unwrap(), Kept::Written);
        let grown = read(&MODULE).unwrap();
        assert_eq!(grown.judged, kept.judged);
        assert_eq!(looked(&grown).read(&grown.judged), None);
        assert_eq!(judge_now(Verdict::Final).unwrap(), Judged::Changed);
        // With raised rights nothing is judged, and nothing read.
        let again = looked(&grown);
        let error = judge_as(&MODULE, &again, &at, by, Verdict::Final, true).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(read(&MODULE).unwrap().judged, kept.judged);
    }

    /// Keeping `found` would change the file of a module kept as `kept`.
    fn would_change(kept: Option<&Profile>, found: &Profile) -> bool {
        outcome(kept, found, 4).news
    }

    /// What a run is told at its end: that it agreed with the profile it
    /// read, where what it found changes nothing of that profile but
    /// which functions are settled.
    #[test]
    fn a_profile_has_more_than_another_where_a_function_turned_warm() {
        let has_more = |was: &Profile, now: &Profile| super::has_more(was, now, &[]);
        let of = |functions: &[(u32, Bucket)]| {
            let functions = functions.iter();
            found(
                functions
                    .map(|(index, bucket)| Function::new(*index, *bucket))
                    .collect(),
            )
        };
        let (cold, warm, hot) = (Bucket::Reached, Bucket::Samples(2), Bucket::Samples(9));
        let was = of(&[(1, warm), (2, cold)]);
        // Hotter is no more, nor is one that was only reached.
        assert!(!has_more(&was, &was));
        assert!(!has_more(&was, &of(&[(1, hot), (2, cold), (3, cold)])));
        assert!(has_more(&was, &of(&[(1, warm), (2, warm)])));
        assert!(has_more(&was, &of(&[(1, warm), (4, warm)])));
        assert!(!has_more(&of(&[(1, warm), (4, hot)]), &was));
        // One that calls machine code all the time has a place for that and no sample. In a warm
        // function a place is no more: that one was asked about.
        let calling = |index: u32| {
            let mut now = was.clone();
            now.functions.retain(|f| f.index != index);
            let mut f = Function::new(index, if index == 1 { warm } else { cold });
            f.loops.push(Loop { pc: 7, bucket: 13 });
            now.functions.push(f);
            now
        };
        assert!(has_more(&was, &calling(2)));
        assert!(has_more(&was, &calling(3)));
        assert!(!has_more(&was, &calling(1)));
        assert!(!has_more(&calling(2), &calling(2)));
        // Its machine code lost: at a place that is new, or once more. How often doesn't matter.
        let lost = |lost: u8, closed: &[u32], left: &[(u32, u8)]| {
            let mut now = was.clone();
            let f = &mut now.functions[0];
            (f.lost, f.closed) = (lost, closed.to_vec());
            let left = left.iter();
            f.left = left
                .map(|(pc, count)| Left {
                    pc: *pc,
                    count: *count,
                })
                .collect();
            now
        };
        let one = lost(0, &[], &[(7, 1)]);
        assert!(has_more(&was, &one) && !has_more(&one, &one));
        assert!(!has_more(&one, &lost(0, &[], &[(7, 9)])));
        assert!(has_more(&one, &lost(0, &[], &[(7, 1), (9, 1)])));
        assert!(has_more(&was, &lost(1, &[7], &[])));
        assert!(has_more(&lost(1, &[7], &[]), &lost(2, &[7], &[])));
        // Warm by its samples when it was asked about, and since then it called machine code all
        // the time, which nobody knew.
        let outside = |at: &[(u32, u32)]| super::has_more(&was, &calling(1), at);
        assert!(outside(&[(1, 7)]) && !outside(&[]));
        let known = calling(1);
        assert!(!super::has_more(&known, &known, &[(1, 7)]));
        assert!(super::has_more(&known, &known, &[(1, 7), (1, 9)]));
    }

    #[test]
    fn a_run_that_agrees_with_its_kept_profile_is_told_so() {
        let ask = 4;
        let agreed = |kept: &Profile, found: &Profile| outcome(Some(kept), found, ask).agreed;
        let kept = found(vec![warm(1, 4, &[5]), warm(2, 2, &[7])]);
        // The same again, claimed settled: nothing but `settled` changes.
        let again = found(vec![settled(1, &[5]), warm(2, 2, &[7])]);
        assert!(would_change(Some(&kept), &again), "it settles one");
        let stands = agreed(&kept, &again).expect("the run agreed");
        assert_eq!(stands, after(Some(&kept), &again).unwrap());
        assert!(stands.functions[0].settled && !stands.functions[1].settled);
        // Nothing new at all: agreed, and nothing to write.
        assert!(!would_change(Some(&stands), &again));
        assert_eq!(agreed(&stands, &again), Some(stands.clone()));
        // A profile no function of which was sampled as often as the
        // script asks for is not one to ask a compiler about, however
        // well a run agrees.
        let mild = found(vec![warm(1, ask - 1, &[5]), warm(2, 2, &[7])]);
        assert!(!would_change(Some(&mild), &mild));
        assert_eq!(agreed(&mild, &mild), None);
        let hot = found(vec![warm(1, ask, &[5]), warm(2, 2, &[7])]);
        assert!(!would_change(Some(&hot), &hot));
        assert_eq!(agreed(&hot, &hot), Some(hot));
        // A site more, a higher bucket, a function more, a mark: each is
        // news, and no agreement.
        let mut marked = settled(1, &[5]);
        marked.closed = vec![5];
        let news = [
            found(vec![warm(1, 4, &[5, 9])]),
            found(vec![warm(1, 5, &[5])]),
            found(vec![warm(3, 2, &[5])]),
            Profile {
                maker: MAKER,
                ..found(vec![marked])
            },
        ];
        for found in &news {
            assert!(would_change(Some(&stands), found), "{found:?}");
            assert_eq!(agreed(&stands, found), None, "{found:?}");
        }
        // With no kept profile there is nothing to agree with, and with
        // one of another measure neither.
        assert!(would_change(None, &again));
        assert_eq!(outcome(None, &again, ask).agreed, None);
        let other = Profile {
            quantum: 4096,
            ..again.clone()
        };
        assert_eq!(agreed(&stands, &other), None);
    }

    /// How often a function must have been sampled goes by the script's
    /// length: any warm function of a short one, more of a long one, and
    /// never fewer for more bytes. At the floor sixteen runs of the most
    /// that can be saved pay for the question, and one bucket under it
    /// they do not.
    #[test]
    fn a_longer_script_asks_only_about_a_hotter_function() {
        assert_eq!(1 << ask_bucket(0), feedback::KEPT, "as warm as a kept one");
        assert_eq!(ask_bucket(4 << 10), 5);
        assert_eq!(ask_bucket(74_000), 5);
        assert_eq!(ask_bucket(80_000), 6);
        assert_eq!(ask_bucket(1_000_000), 9);
        // Past any script: no overflow, and no function so hot.
        assert!(ask_bucket(usize::MAX) > 30);
        let mut last = 0;
        for bytes in (0..2_000_000).step_by(997) {
            let ask = ask_bucket(bytes);
            assert!(ask >= last, "{bytes}");
            last = ask;
            let question = QUESTION + QUESTION_A_BYTE * bytes as u64;
            let saved = |bucket: u8| (RUNS * feedback::QUANTUM * SAVED_A_STEP) << bucket;
            assert!(saved(ask) >= question, "{bytes}");
            assert!(ask == 5 || saved(ask - 1) < question, "{bytes}");
        }
    }

    /// A run asks while it runs once it has taken as long as the question
    /// will: a longer script later, and never before a function can be warm.
    #[test]
    fn a_run_asks_once_it_has_taken_as_long_as_the_question_will() {
        assert_eq!(asks_after(0), 294);
        assert_eq!(asks_after(2_000), 323);
        assert_eq!(asks_after(1_000_000), 15_007);
        assert!(asks_after(usize::MAX) > 1 << 40);
        // On one processor by what there is to compile: 23 instructions are fewer samples than
        // the least for any script, 200 are some 45 milliseconds, and nothing is no wait.
        assert_eq!([0, 23, 200].map(asks_alone_after), [0, 225, 1_961]);
        assert!(asks_alone_after(u64::MAX) > 1 << 40);
        let mut last = u64::from(feedback::WARM);
        for bytes in (0..2_000_000).step_by(997) {
            let after = asks_after(bytes);
            assert!(after >= last, "{bytes}");
            last = after;
            let ran = |counts: u64| counts * feedback::QUANTUM * A_STEP;
            let takes = ASKING + ASKING_A_BYTE * bytes as u64;
            assert!(ran(after) <= takes && ran(after + 1) > takes, "{bytes}");
        }
    }

    /// What a judging is of: the profile as it is handed over, the
    /// compiler's path, who the compiler is (its maker, or its file's
    /// mark where the maker is not known), and this cig. The same read
    /// as judged, and another of any one does not.
    #[test]
    fn a_profile_is_judged_by_one_compiler_at_one_path() {
        let home = Home::new();
        let (at, mark) = compiler(&home);
        assert_eq!(keep(&found(vec![warm(1, 4, &[5])])).unwrap(), Kept::Written);
        let kept = read(&MODULE).unwrap();
        let by_mark = |kept: &Profile, at: &Path, mark: &nativecache::Mark| {
            Judging::of(kept, at, By::Mark(mark)).expect("a judging")
        };
        let judging = by_mark(&kept, &at, &mark);
        // Nobody judged it.
        assert_eq!(judging.read(&kept.judged), None);
        assert!(!judging.stands(&kept.judged));
        let written = judge(&MODULE, &judging, &at, By::Mark(&mark), Verdict::Final);
        assert_eq!(written.unwrap(), Judged::Written);
        let kept = read(&MODULE).unwrap();
        // The same profile, the same path, the same file.
        assert_eq!(judging.read(&kept.judged), Some(Verdict::Final));
        assert!(by_mark(&kept, &at, &mark).stands(&kept.judged));
        // Another path: the same file under another name.
        let elsewhere = home.tmp.path().join("bin").join("cig-cherry");
        assert!(!by_mark(&kept, &elsewhere, &mark).stands(&kept.judged));
        // Another mark, each part of it alone: the file at that path was
        // written, replaced or put there anew, and nobody knows its maker.
        let others = [
            nativecache::Mark {
                len: mark.len + 1,
                ..mark
            },
            nativecache::Mark {
                secs: mark.secs + 1,
                ..mark
            },
            nativecache::Mark {
                nanos: mark.nanos ^ 1,
                ..mark
            },
            nativecache::Mark {
                changed_secs: mark.changed_secs + 1,
                ..mark
            },
            nativecache::Mark {
                changed_nanos: mark.changed_nanos ^ 1,
                ..mark
            },
        ];
        for other in &others {
            let another = by_mark(&kept, &at, other);
            assert_eq!(another.read(&kept.judged), None, "{other:?}");
        }
        // A compiler whose maker is known is judged by its maker, and
        // that is another judging than one by a mark: a maker's word
        // holds under every mark of its file.
        let by_maker = Judging::of(&kept, &at, By::Maker(&MAKER)).unwrap();
        assert_eq!(by_maker.read(&kept.judged), None);
        let other_maker = Judging::of(&kept, &at, By::Maker(&OTHER_MAKER)).unwrap();
        assert_ne!(
            by_maker.word(Verdict::Final),
            other_maker.word(Verdict::Final)
        );
        // Another profile: a run found a site more, and the header's word
        // is no longer of what is handed over.
        assert_eq!(
            keep(&found(vec![warm(1, 4, &[5, 9])])).unwrap(),
            Kept::Written
        );
        let grown = read(&MODULE).unwrap();
        assert_eq!(grown.judged, kept.judged, "a keep leaves the word");
        assert_eq!(by_mark(&grown, &at, &mark).read(&grown.judged), None);
        // The word, part by part: the prefix, this cig's version and a
        // zero byte, what was looked at, who looked, the path, and the
        // verdict's byte.
        let mut parts = blake3::Hasher::new();
        parts.update(b"cig profile judged 2\0");
        parts.update(crate::VERSION.as_bytes());
        parts.update(&[0]);
        parts.update(&judging.looked);
        parts.update(b"f");
        parts.update(&mark.said());
        parts.update(nativecache::compiler_path_bytes(&at).unwrap());
        let mut tried = parts.clone();
        parts.update(&[0]);
        assert_eq!(judging.word(Verdict::Final), *parts.finalize().as_bytes());
        tried.update(&[2]);
        assert_eq!(
            judging.word(Verdict::Tried(2)),
            *tried.finalize().as_bytes()
        );
    }

    /// The four words of one judging: a verdict, and a first, second and
    /// third try. A try is counted, a verdict is written over it, and a
    /// run's own write carries whichever is there.
    #[test]
    fn a_try_is_counted_in_the_word_and_a_verdict_is_written_over_it() {
        let home = Home::new();
        let (at, mark) = compiler(&home);
        let by = By::Mark(&mark);
        assert_eq!(
            keep(&found(vec![warm(1, 4, &[5]), warm(2, 2, &[7])])).unwrap(),
            Kept::Written
        );
        let judging = Judging::of(&read(&MODULE).unwrap(), &at, by).unwrap();
        let words = [
            judging.word(Verdict::Final),
            judging.word(Verdict::Tried(1)),
            judging.word(Verdict::Tried(2)),
            judging.word(Verdict::Tried(3)),
        ];
        for (i, a) in words.iter().enumerate() {
            assert_ne!(*a, profile::NOT_JUDGED);
            assert!(words[..i].iter().all(|b| a != b), "two of the four agree");
        }
        // A count past the last try is the last try, and none is a first.
        assert_eq!(judging.word(Verdict::Tried(9)), words[3]);
        assert_eq!(judging.word(Verdict::Tried(0)), words[1]);
        assert_eq!(judging.read(&profile::NOT_JUDGED), None);
        assert!(!judging.stands(&profile::NOT_JUDGED));
        // Each try is written and read back as itself. One and two ask
        // again; the third stands, as a verdict does.
        for (k, stands) in [(1, false), (2, false), (3, true)] {
            let tried = judge(&MODULE, &judging, &at, by, Verdict::Tried(k));
            assert_eq!(tried.unwrap(), Judged::Written, "try {k}");
            let kept = read(&MODULE).unwrap();
            assert_eq!(judging.read(&kept.judged), Some(Verdict::Tried(k)));
            assert_eq!(judging.stands(&kept.judged), stands, "try {k}");
            // A run that keeps the profile again, and changes nothing of
            // what is handed over, carries the count: here it finds
            // function 2 once more and adds nothing.
            assert_eq!(keep(&found(vec![warm(2, 2, &[7])])).unwrap(), Kept::Same);
            assert_eq!(
                judging.read(&read(&MODULE).unwrap().judged),
                Some(Verdict::Tried(k))
            );
        }
        // A verdict is written over a try, and stands.
        let verdict = judge(&MODULE, &judging, &at, by, Verdict::Final);
        assert_eq!(verdict.unwrap(), Judged::Written);
        let kept = read(&MODULE).unwrap();
        assert_eq!(judging.read(&kept.judged), Some(Verdict::Final));
        assert!(judging.stands(&kept.judged));
        // A try of another judging (another file at the path) is no try
        // of this one: it counts from nothing.
        let newer = nativecache::Mark {
            len: mark.len + 1,
            ..mark
        };
        let other = Judging::of(&kept, &at, By::Mark(&newer)).unwrap();
        assert_eq!(other.read(&kept.judged), None);
    }

    /// Which functions are settled does not un-judge a profile: a run
    /// that settles one more finds the verdict where it was.
    #[test]
    fn a_function_more_settled_leaves_a_profile_judged() {
        let home = Home::new();
        let (at, mark) = compiler(&home);
        let by = By::Mark(&mark);
        let run = found(vec![warm(1, 4, &[5]), warm(2, 2, &[7])]);
        assert_eq!(keep(&run).unwrap(), Kept::Written);
        let kept = read(&MODULE).unwrap();
        let judging = Judging::of(&kept, &at, by).unwrap();
        let judged = judge(&MODULE, &judging, &at, by, Verdict::Final);
        assert_eq!(judged.unwrap(), Judged::Written);
        assert!(kept.functions.iter().all(|f| !f.settled));
        // The same profile with a function settled, and with both: the
        // same judging, word for word, though what a compiler is handed
        // (and an entry records) is other bytes.
        let mut one = kept.clone();
        one.functions[0].settled = true;
        let mut both = one.clone();
        both.functions[1].settled = true;
        for settled in [&one, &both] {
            let same = Judging::of(settled, &at, by).unwrap();
            assert_eq!(same.looked, judging.looked);
            assert_eq!(same.word(Verdict::Final), judging.word(Verdict::Final));
            assert_ne!(
                handed_to(settled, None).unwrap().hash,
                handed_to(&kept, None).unwrap().hash
            );
        }
        // A site more is another judging, settled or not.
        let mut grown = both.clone();
        grown.functions[0].sites.push(int_site(9));
        assert_ne!(Judging::of(&grown, &at, by).unwrap().looked, judging.looked);
        // And a verdict is written over a file whose functions settled
        // since the look: it is still what was looked at.
        let settles = found(vec![settled(1, &[5]), warm(2, 2, &[7])]);
        assert_eq!(keep(&settles).unwrap(), Kept::Written);
        let now = read(&MODULE).unwrap();
        assert!(now.functions[0].settled, "the run settled function 1");
        assert!(judging.stands(&now.judged), "a run's keep un-judged it");
        let again = judge(&MODULE, &judging, &at, by, Verdict::Tried(1));
        assert_ne!(again.unwrap(), Judged::Changed);
    }

    #[test]
    fn a_judging_is_of_what_the_trusted_compiler_is_handed() {
        let home = Home::new();
        trust(&home, &MAKER);
        let ran = Profile {
            maker: MAKER,
            ..found(vec![marks(1)])
        };
        assert_eq!(keep(&ran).unwrap(), Kept::Written);
        let kept = read(&MODULE).unwrap();
        assert!(kept.marked());
        let (at, mark) = compiler(&home);
        // The trusted compiler is handed its own marks; a file whose
        // maker is not known, and another maker, are handed none.
        let own = Judging::of(&kept, &at, By::Maker(&MAKER)).unwrap();
        let other = Judging::of(&kept, &at, By::Maker(&OTHER_MAKER)).unwrap();
        let unknown = Judging::of(&kept, &at, By::Mark(&mark)).unwrap();
        assert_ne!(own.looked, other.looked);
        assert_eq!(other.looked, unknown.looked);
        // No function of it is settled, so what is looked at is what
        // is handed over, to the byte.
        assert_eq!(own.looked, handed(&kept, &MAKER).unwrap().hash);
        assert_eq!(nativecache::maker_at(&at, &mark), Some(MAKER));
        // A judging by one is not written as the other's look.
        let by = By::Maker(&MAKER);
        let stale = judge(&MODULE, &other, &at, by, Verdict::Final);
        assert_eq!(stale.unwrap(), Judged::Changed);
        let written = judge(&MODULE, &own, &at, by, Verdict::Final);
        assert_eq!(written.unwrap(), Judged::Written);
        let kept = read(&MODULE).unwrap();
        assert!(own.stands(&kept.judged));
        assert!(!other.stands(&kept.judged));
        assert!(!unknown.stands(&kept.judged));
    }

    #[test]
    fn a_profile_the_writer_refuses_is_not_kept() {
        let home = Home::new();
        // A maker over no mark, and a site that saw nothing.
        let named = Profile {
            maker: MAKER,
            ..found(vec![warm(1, 2, &[5])])
        };
        let mut nothing = found(vec![warm(1, 2, &[5])]);
        nothing.functions[0].sites[0].seen = Seen::Operands {
            left: TagSet::NONE,
            right: TagSet::NONE,
            lists: Lists::NONE,
        };
        for refused in [named, nothing] {
            let error = keep(&refused).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{error}");
        }
        assert!(!home.made("home/tin/profiles") && !home.made("keys/profile.key"));
        // Nor is it merged into a profile that is kept.
        assert_eq!(keep(&found(vec![warm(2, 2, &[5])])).unwrap(), Kept::Written);
        let file = fs::read(file_of(&MODULE)).unwrap();
        let named = Profile {
            maker: MAKER,
            ..found(vec![warm(1, 2, &[5])])
        };
        assert!(keep(&named).is_err());
        assert_eq!(fs::read(file_of(&MODULE)).unwrap(), file);
    }

    /// A profile of `MODULE` as format 1 wrote one, by hand from that
    /// format's layout: a header of 64 bytes, one function and five
    /// operand sites. Long enough that its length refuses nothing.
    fn format_1() -> Vec<u8> {
        let mut said = b"cigprof\0".to_vec();
        said.extend([1, 0, 0, 0]);
        said.extend(MODULE);
        said.extend(QUANTUM.to_le_bytes());
        said.extend(WINDOW.to_le_bytes());
        said.extend(WARM.to_le_bytes());
        said.extend(1u32.to_le_bytes());
        said.extend(1u32.to_le_bytes());
        said.extend([2, 1]);
        said.extend(5u32.to_le_bytes());
        for pc in 0..5u32 {
            said.extend(pc.to_le_bytes());
            said.extend([1, 4, 0, 4, 0]);
        }
        assert_eq!(said.len(), 64 + 10 + 5 * 9);
        said
    }

    #[test]
    fn a_file_that_is_no_profile_is_none_and_the_next_keep_replaces_it() {
        let _home = Home::new();
        let ran = found(vec![warm(3, 2, &[9, 4]), warm(1, 5, &[2])]);
        assert_eq!(keep(&ran).unwrap(), Kept::Written);
        let key = profile_key();
        let good = fs::read(file_of(&MODULE)).unwrap();
        let said = &good[..good.len() - 32];
        let kept = read(&MODULE).expect("the control: the file as it was kept reads");

        let mut cases: Vec<(String, Vec<u8>)> = Vec::new();
        let signed = |said: &[u8], key: &[u8; 32]| -> Vec<u8> {
            [said, mac(key, said).as_bytes().as_slice()].concat()
        };
        // Damaged: every byte of it, the MAC's among them, changed alone.
        for at in 0..good.len() {
            let mut damaged = good.clone();
            damaged[at] ^= 0x40;
            cases.push((format!("byte {at} changed"), damaged));
        }
        // Cut short, at its end and inside its header, and empty.
        for len in [good.len() - 1, profile::HEADER_LEN + 31, 64, 1, 0] {
            cases.push((format!("cut to {len} bytes"), good[..len].to_vec()));
        }
        // Longer than it was signed.
        cases.push((
            "a byte after its MAC".to_string(),
            [good.as_slice(), &[0]].concat(),
        ));
        // Whole and rightly laid out, under another key.
        cases.push(("another key".to_string(), signed(said, &[0x5A; 32])));
        // Format 1, under this machine's key.
        cases.push(("format 1".to_string(), signed(&format_1(), &key)));
        // Another module's profile, under this machine's key, in this
        // module's place.
        let other = found_of([8; 32], vec![warm(3, 2, &[9, 4])]);
        cases.push((
            "another module's".to_string(),
            signed(&other.to_bytes().unwrap(), &key),
        ));
        // Rightly signed bytes the profile's reader refuses: a reserved
        // bit of the first function's state.
        let mut reserved = said.to_vec();
        reserved[profile::HEADER_LEN + 5] |= 0x80;
        cases.push(("a reserved state bit".to_string(), signed(&reserved, &key)));
        // One byte longer than a file is kept, whole and rightly signed.
        let over = sized(MOST_PROFILE + 1).to_bytes().unwrap();
        assert_eq!(over.len() as u64 + 32, MAX_FILE + 1);
        cases.push(("one byte too long".to_string(), signed(&over, &key)));

        assert!(cases.len() > good.len() + 10);
        for (what, bytes) in cases {
            put_raw(&MODULE, &bytes);
            assert_eq!(read(&MODULE), None, "{what}");
            // The next writer puts a profile in its place: what it found,
            // written once.
            assert_eq!(keep(&ran).unwrap(), Kept::Written, "{what}");
            assert_eq!(read(&MODULE), Some(kept.clone()), "{what}");
            assert_eq!(fs::read(file_of(&MODULE)).unwrap(), good, "{what}");
        }
        // The control for the last case: a profile of exactly the bound
        // is read. It was no other fault that refused the longer one.
        let most = sized(MOST_PROFILE);
        put(&MODULE, &most.to_bytes().unwrap(), &key);
        assert_eq!(
            fs::symlink_metadata(file_of(&MODULE)).unwrap().len(),
            MAX_FILE
        );
        assert_eq!(read(&MODULE), Some(most));
    }

    #[test]
    fn the_plain_values_are_held_before_the_key_is_asked_for() {
        let _home = Home::new();
        let ran = found(vec![warm(3, 2, &[9, 4])]);
        assert_eq!(keep(&ran).unwrap(), Kept::Written);
        let key = profile_key();
        let good = fs::read(file_of(&MODULE)).unwrap();
        let path = file_of(&MODULE);
        // Whether the key was asked for, reading the file as it lies.
        let asked = |module: &[u8; 32]| -> (bool, bool) {
            let asked = Cell::new(false);
            let read = read_at(&path, module, || {
                asked.set(true);
                Some(key)
            });
            (asked.get(), read.is_some())
        };
        // The control: a good file is read, and its key was asked for.
        assert_eq!(asked(&MODULE), (true, true));
        // A failed MAC is found with the key: asked, and not read.
        let mut damaged = good.clone();
        *damaged.last_mut().unwrap() ^= 1;
        put_raw(&MODULE, &damaged);
        assert_eq!(asked(&MODULE), (true, false));
        // Each plain value is held first: no key is asked for.
        let signed = |said: &[u8]| [said, mac(&key, said).as_bytes().as_slice()].concat();
        let said = &good[..good.len() - 32];
        let mut other_start = said.to_vec();
        other_start[0] = b'C';
        let mut other_format = said.to_vec();
        other_format[8] = profile::FORMAT as u8 + 1;
        let over = sized(MOST_PROFILE + 1).to_bytes().unwrap();
        let plain: [(&str, Vec<u8>, [u8; 32]); 6] = [
            ("another start", signed(&other_start), MODULE),
            ("another format", signed(&other_format), MODULE),
            ("format 1", signed(&format_1()), MODULE),
            ("another module", good.clone(), [8; 32]),
            ("too long", signed(&over), MODULE),
            (
                "too short",
                good[..profile::HEADER_LEN + 31].to_vec(),
                MODULE,
            ),
        ];
        for (what, bytes, module) in plain {
            put_raw(&MODULE, &bytes);
            assert_eq!(asked(&module), (false, false), "{what}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn what_is_not_a_plain_file_is_never_read() {
        let home = Home::new();
        let ran = found(vec![warm(3, 2, &[9, 4])]);
        assert_eq!(keep(&ran).unwrap(), Kept::Written);
        let path = file_of(&MODULE);
        assert!(read(&MODULE).is_some());
        // The good file moved aside, and a link to it in its place.
        let aside = home.tmp.path().join("aside");
        fs::rename(&path, &aside).unwrap();
        std::os::unix::fs::symlink(&aside, &path).unwrap();
        assert_eq!(read(&MODULE), None, "a link was followed");
        fs::remove_file(&path).unwrap();
        // A folder, and a pipe nobody writes to: neither is waited on.
        fs::create_dir(&path).unwrap();
        assert_eq!(read(&MODULE), None);
        fs::remove_dir(&path).unwrap();
        let c = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
        // SAFETY: a NUL-terminated path that outlives the call.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        assert_eq!(read(&MODULE), None);
        fs::remove_file(&path).unwrap();
        // Put back, it reads.
        fs::rename(&aside, &path).unwrap();
        assert!(read(&MODULE).is_some());
    }

    #[test]
    fn nothing_is_read_or_kept_with_raised_rights() {
        let home = Home::new();
        let ran = found(vec![warm(3, 2, &[9, 4])]);
        // With no profile kept: nothing is made, not the key either.
        let error = keep_as(&ran, true).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert!(!home.made("home/tin") && !home.made("keys"));
        assert_eq!(read_as(&MODULE, true), None);
        // With one kept: it is not read, and not written over.
        assert_eq!(keep_as(&ran, false).unwrap(), Kept::Written);
        let file = fs::read(file_of(&MODULE)).unwrap();
        assert_eq!(read_as(&MODULE, true), None);
        let more = found(vec![warm(5, 2, &[1])]);
        assert!(keep_as(&more, true).is_err());
        assert_eq!(fs::read(file_of(&MODULE)).unwrap(), file);
        // The same two, without them: read, and merged in.
        assert!(read_as(&MODULE, false).is_some());
        assert_eq!(keep_as(&more, false).unwrap(), Kept::Written);
        assert_eq!(kept_indexes(), [3, 5]);
    }

    #[test]
    fn a_read_moves_an_old_files_time_and_leaves_a_young_ones() {
        let _home = Home::new();
        assert_eq!(keep(&found(vec![warm(3, 2, &[9])])).unwrap(), Kept::Written);
        let path = file_of(&MODULE);
        let time = || fs::symlink_metadata(&path).unwrap().modified().unwrap();
        // Read within the day it was written: nothing is written to it.
        set_age(&path, Duration::from_secs(3600));
        let young = time();
        assert!(read(&MODULE).is_some());
        assert_eq!(time(), young, "a young file was touched");
        // Three days old: the read says it is in use.
        set_age(&path, Duration::from_secs(3 * 24 * 3600));
        let old = time();
        assert!(read(&MODULE).is_some());
        assert!(time() > old, "its time did not move");
        assert!(modcache::age(&fs::symlink_metadata(&path).unwrap())
            .is_some_and(|age| age < Duration::from_secs(60)));
        // A file that does not verify is not touched, nor is one that
        // is asked for with raised rights.
        set_age(&path, Duration::from_secs(3 * 24 * 3600));
        let old = time();
        assert_eq!(read_as(&MODULE, true), None);
        assert_eq!(read(&[8; 32]), None);
        assert_eq!(time(), old, "a file that was not read was touched");
        let good = fs::read(&path).unwrap();
        let mut damaged = good.clone();
        *damaged.last_mut().unwrap() ^= 1;
        fs::write(&path, &damaged).unwrap();
        set_age(&path, Duration::from_secs(3 * 24 * 3600));
        let old_damaged = time();
        assert_eq!(read(&MODULE), None);
        assert_eq!(
            time(),
            old_damaged,
            "a file that did not verify was touched"
        );
    }

    #[test]
    fn the_bound_keeps_what_fits_hottest_first() {
        let _home = Home::new();
        // Twelve functions of 4,000 bytes each: 48,128 bytes, where a
        // file holds a profile of 32,736. Eight fit.
        let buckets = [
            Bucket::Samples(9),
            Bucket::Reached,
            Bucket::Samples(0),
            Bucket::Reached,
            Bucket::Samples(5),
            Bucket::Samples(0),
            Bucket::Samples(31),
            Bucket::Reached,
            Bucket::Samples(2),
            Bucket::Samples(1),
            Bucket::Samples(7),
            Bucket::Samples(3),
        ];
        let functions: Vec<Function> = buckets
            .iter()
            .enumerate()
            .map(|(index, bucket)| long(index as u32, *bucket, 4000))
            .collect();
        let ran = found(functions);
        assert_eq!(ran.encoded_len(), 128 + 12 * 4000);
        assert_eq!((MOST_PROFILE, MOST_RECORD), (32_736, 16_368));
        assert_eq!(keep(&ran).unwrap(), Kept::Written);
        // From the highest bucket down, the eighth is the first of the
        // two in the lowest, by its index: function 2 and not 5. None
        // that was only reached is kept.
        assert_eq!(kept_indexes(), [0, 2, 4, 6, 8, 9, 10, 11]);
        let len = fs::symlink_metadata(file_of(&MODULE)).unwrap().len();
        assert_eq!(len, 128 + 8 * 4000 + 32);
        // No more went than had to: one function more is past the bound.
        assert!(len <= MAX_FILE && len + 4000 > MAX_FILE);
        // The same run again finds the same and writes nothing: the
        // bound keeps the same of the same.
        assert_eq!(keep(&ran).unwrap(), Kept::Same);
        // A function of a higher bucket takes the place of the lowest
        // kept: function 2 goes, bucket 0.
        let hot = found(vec![long(20, Bucket::Samples(4), 4000)]);
        assert_eq!(keep(&hot).unwrap(), Kept::Written);
        assert_eq!(kept_indexes(), [0, 4, 6, 8, 9, 10, 11, 20]);
        // One that was only reached does not get in.
        let cold = found(vec![long(21, Bucket::Reached, 4000)]);
        assert_eq!(keep(&cold).unwrap(), Kept::Same);
        assert_eq!(kept_indexes(), [0, 4, 6, 8, 9, 10, 11, 20]);
        // A small one does, where what is left of the file holds it:
        // each that still fits is kept, whatever did not fit before it.
        let small = found(vec![long(22, Bucket::Reached, 600)]);
        assert_eq!(keep(&small).unwrap(), Kept::Written);
        assert_eq!(kept_indexes(), [0, 4, 6, 8, 9, 10, 11, 20, 22]);
    }

    /// A function whose record is exactly `len` bytes, in sites of at
    /// most 4,000 bytes each: longer than one site can be.
    fn of_sites(index: u32, k: u8, len: usize) -> Function {
        let mut function = Function::new(index, Bucket::Samples(k));
        let mut rest = len - function.encoded_len();
        while rest > 0 {
            let takes = if rest > 4100 { 4000 } else { rest };
            let site = long(0, Bucket::Reached, takes + 10).sites.remove(0);
            function.sites.push(Site {
                pc: function.sites.len() as u32,
                ..site
            });
            rest -= takes;
        }
        assert_eq!(function.encoded_len(), len);
        function
    }

    #[test]
    fn a_function_that_does_not_fit_takes_no_other_with_it() {
        let _home = Home::new();
        // Of what a file holds beside its header: two functions at
        // bucket 1 take 40 parts in 100 each, and one at bucket 0 takes
        // 15. A run finds a fourth, 40 parts, at bucket 2.
        let part = (MOST_PROFILE - profile::HEADER_LEN) / 100;
        let kept = found(vec![
            of_sites(1, 1, 40 * part),
            of_sites(2, 1, 40 * part),
            of_sites(4, 0, 15 * part),
        ]);
        let hot = found(vec![of_sites(3, 2, 40 * part)]);
        assert!(40 * part <= MOST_RECORD, "no record here is cut");
        assert_eq!(keep(&kept).unwrap(), Kept::Written);
        assert_eq!(kept_indexes(), [1, 2, 4]);
        assert_eq!(keep(&hot).unwrap(), Kept::Written);
        // The hottest is kept, and the first of the two at bucket 1
        // beside it. The second does not fit. The coldest does, and
        // stays: it is not dropped for lying behind one that did not.
        assert_eq!(kept_indexes(), [1, 3, 4]);
        // And it is the same whichever of the two was kept first.
        fs::remove_file(file_of(&MODULE)).unwrap();
        assert_eq!(keep(&hot).unwrap(), Kept::Written);
        assert_eq!(keep(&kept).unwrap(), Kept::Written);
        assert_eq!(kept_indexes(), [1, 3, 4]);
        assert_eq!(keep(&hot).unwrap(), Kept::Same);
        assert_eq!(keep(&kept).unwrap(), Kept::Same);
    }

    /// A field site at `pc` that saw two shapes of `keys` keys each: the
    /// keys of a wide record, and the same with one more.
    fn wide_site(pc: u32, keys: usize) -> Site {
        let names = |last: &str| -> Vec<String> {
            let mut names: Vec<String> =
                (0..keys - 1).map(|k| format!("attribute_{k:02}")).collect();
            names.push(last.to_string());
            names
        };
        Site {
            pc,
            seen: Seen::Field {
                shapes: vec![names("last_of_first"), names("last_of_other")],
                more: false,
            },
        }
    }

    #[test]
    fn one_function_longer_than_the_bound_keeps_its_place_and_the_others_theirs() {
        let _home = Home::new();
        // Two small warm functions are kept. Then a run finds a third,
        // hotter than both, whose record alone is longer than a file.
        assert_eq!(
            keep(&found(vec![warm(1, 2, &[5]), warm(2, 3, &[5, 6])])).unwrap(),
            Kept::Written
        );
        let mut hot = Function::new(3, Bucket::Samples(9));
        hot.sites = (0..40).map(|pc| wide_site(pc, 40)).collect();
        hot.loops = vec![Loop { pc: 2, bucket: 8 }];
        assert!(hot.encoded_len() > 36_000, "{}", hot.encoded_len());
        assert_eq!(keep(&found(vec![hot.clone()])).unwrap(), Kept::Written);
        // All three are kept: the long one lost sites, and nothing else.
        assert_eq!(kept_indexes(), [1, 2, 3]);
        let kept = read(&MODULE).unwrap();
        assert_eq!(kept.functions[0], warm(1, 2, &[5]));
        assert_eq!(kept.functions[1], warm(2, 3, &[5, 6]));
        let cut = &kept.functions[2];
        assert_eq!((cut.bucket, &cut.loops), (hot.bucket, &hot.loops));
        assert!(cut.encoded_len() <= MOST_RECORD);
        // As many sites as fit in half the bound, and no fewer: one more
        // would not. They are of one length, so the highest pcs went.
        let one = wide_site(0, 40).encoded_len();
        assert!(cut.encoded_len() + one > MOST_RECORD);
        let pcs: Vec<u32> = cut.sites.iter().map(|site| site.pc).collect();
        assert_eq!(pcs, (0..pcs.len() as u32).collect::<Vec<u32>>());
        assert!(!pcs.is_empty() && pcs.len() < 40);
        assert_eq!(cut.sites[0], wide_site(0, 40));
        // The same run again writes nothing.
        assert_eq!(keep(&found(vec![hot])).unwrap(), Kept::Same);
    }

    #[test]
    fn the_longest_sites_of_a_long_record_go_first() {
        let _home = Home::new();
        // Sites of three lengths in one record: two of 60 keys at pcs 0
        // and 1, two of 40 keys at pcs 2 and 3, and ten between the two
        // in length at pcs 4 to 13.
        let mut hot = Function::new(3, Bucket::Samples(9));
        hot.sites = vec![
            wide_site(0, 60),
            wide_site(1, 60),
            wide_site(2, 40),
            wide_site(3, 40),
        ];
        let middle = long(0, Bucket::Reached, 1500).sites.remove(0);
        hot.sites.extend((4..14).map(|pc| Site {
            pc,
            ..middle.clone()
        }));
        let (longest, shortest) = (hot.sites[0].encoded_len(), hot.sites[2].encoded_len());
        assert!(longest > middle.encoded_len() && middle.encoded_len() > shortest);
        // Past half the bound by more than the two longest, and by less
        // than those two and one of the middle length.
        let before = hot.encoded_len();
        assert!(before < MOST_PROFILE);
        assert!(before - 2 * longest > MOST_RECORD);
        assert!(before - 2 * longest - middle.encoded_len() <= MOST_RECORD);
        // With others beside it, so that the profile is past the bound.
        let others: Vec<Function> = (10..15)
            .map(|index| long(index, Bucket::Samples(1), 4000))
            .collect();
        let ran = found([vec![hot.clone()], others].concat());
        assert!(ran.encoded_len() > MOST_PROFILE);
        assert_eq!(keep(&ran).unwrap(), Kept::Written);
        let kept = read(&MODULE).unwrap();
        let cut = kept.functions.iter().find(|f| f.index == 3).expect("fn3");
        // The two longest went, and then, of the ten of one length, the
        // one at the highest pc. The two shortest stayed, and no more
        // went than had to.
        let pcs: Vec<u32> = cut.sites.iter().map(|site| site.pc).collect();
        let gone: Vec<u32> = (0..14).filter(|pc| !pcs.contains(pc)).collect();
        assert_eq!(gone, [0, 1, 13]);
        assert!(cut.encoded_len() <= MOST_RECORD);
        // A record of half the bound or less is not cut, in the same
        // profile: every other function's is as it was found.
        assert!(kept
            .functions
            .iter()
            .filter(|f| f.index != 3)
            .all(|f| f.sites.len() == 1));
    }

    #[test]
    fn the_hottest_function_of_a_script_over_wide_records_is_kept_and_settles() {
        let _home = Home::new();
        // The top level of a script that reads fields of wide records at
        // 34 places: each site saw two shapes of 40 keys. Its record
        // alone is longer than a file holds.
        let top = |is_settled: bool| {
            let mut top = Function::new(0, Bucket::Samples(7));
            top.sites = (0..34).map(|n| wide_site(10 + 3 * n, 40)).collect();
            top.settled = is_settled;
            found(vec![top, warm(1, 2, &[4])])
        };
        assert!(top(false).functions[0].encoded_len() > MOST_PROFILE);
        // The first run records it. It is kept, with the sites that fit.
        assert_eq!(keep(&top(false)).unwrap(), Kept::Written);
        assert_eq!(kept_indexes(), [0, 1]);
        let first = read(&MODULE).unwrap();
        let sites = first.functions[0].sites.len();
        assert!(sites > 0 && sites < 34, "{sites}");
        assert!(first.functions[0].encoded_len() <= MOST_RECORD);
        assert!(!first.functions[0].settled);
        // Two keeps of one `found` write once: the bound cuts the same
        // record the same way.
        assert_eq!(keep(&top(false)).unwrap(), Kept::Same);
        // The next run records it again, finds every site again, adds
        // nothing a second time and says so. What is kept of it is what
        // the file held, so it settles, and the run after records it no
        // more.
        assert_eq!(keep(&top(true)).unwrap(), Kept::Written);
        let second = read(&MODULE).unwrap();
        assert!(second.functions[0].settled);
        assert_eq!(second.functions[0].sites, first.functions[0].sites);
        assert_eq!(second.functions[1], first.functions[1]);
        assert_eq!(keep(&top(true)).unwrap(), Kept::Same);
        // A run that said it was settled at its first keep, with no
        // file there, is held to the same: not settled until a keep adds
        // nothing to the file.
        fs::remove_file(file_of(&MODULE)).unwrap();
        assert_eq!(keep(&top(true)).unwrap(), Kept::Written);
        assert!(!read(&MODULE).unwrap().functions[0].settled);
        assert_eq!(keep(&top(true)).unwrap(), Kept::Written);
        assert!(read(&MODULE).unwrap().functions[0].settled);
        assert_eq!(keep(&top(true)).unwrap(), Kept::Same);
    }

    #[test]
    fn a_profile_of_exactly_the_bound_is_kept_whole_and_one_byte_more_is_not() {
        let _home = Home::new();
        let most = sized(MOST_PROFILE);
        let count = most.functions.len();
        assert_eq!(keep(&most).unwrap(), Kept::Written);
        assert_eq!(
            fs::symlink_metadata(file_of(&MODULE)).unwrap().len(),
            MAX_FILE
        );
        assert_eq!(kept_indexes().len(), count);
        fs::remove_file(file_of(&MODULE)).unwrap();
        // One byte more: a function goes, and the file is under the bound.
        let over = sized(MOST_PROFILE + 1);
        assert_eq!(over.functions.len(), count);
        assert_eq!(keep(&over).unwrap(), Kept::Written);
        assert_eq!(kept_indexes().len(), count - 1);
        assert!(fs::symlink_metadata(file_of(&MODULE)).unwrap().len() < MAX_FILE);
        // The highest index went: all are of one bucket.
        assert_eq!(kept_indexes(), (0..count as u32 - 1).collect::<Vec<u32>>());
        fs::remove_file(file_of(&MODULE)).unwrap();
        // A profile that comes to exactly the bound once one function is
        // gone loses that one and no other.
        let mut with_one = sized(MOST_PROFILE);
        with_one.functions.push(long(900, Bucket::Reached, 100));
        assert_eq!(keep(&with_one).unwrap(), Kept::Written);
        assert_eq!(kept_indexes(), (0..count as u32).collect::<Vec<u32>>());
        assert_eq!(
            fs::symlink_metadata(file_of(&MODULE)).unwrap().len(),
            MAX_FILE
        );
    }

    #[test]
    fn the_maker_goes_with_the_last_mark_the_bound_drops() {
        let home = Home::new();
        trust(&home, &MAKER);
        // The one function with a mark is one that was only reached.
        let mut functions: Vec<Function> = (0..9)
            .map(|index| long(index, Bucket::Samples(3), 4000))
            .collect();
        functions[4].bucket = Bucket::Reached;
        functions[4].closed = vec![2];
        let ran = Profile {
            maker: MAKER,
            ..found(functions)
        };
        assert_eq!(ran.check(), Ok(()));
        assert_eq!(keep(&ran).unwrap(), Kept::Written);
        let kept = read(&MODULE).unwrap();
        assert_eq!(kept_indexes(), [0, 1, 2, 3, 5, 6, 7, 8]);
        assert!(!kept.marked());
        assert_eq!(kept.maker, profile::NO_MAKER);
    }

    /// A function with a mark of every kind, a loop and a site.
    fn marks(index: u32) -> Function {
        Function {
            lost: 2,
            loops: vec![Loop { pc: 3, bucket: 4 }],
            left: vec![Left { pc: 5, count: 9 }],
            closed: vec![6],
            ..warm(index, 3, &[5])
        }
    }

    #[test]
    fn marks_of_another_maker_than_the_trusted_one_are_dropped_by_the_next_writer() {
        let home = Home::new();
        let marked = |maker: [u8; 32], functions: Vec<Function>| Profile {
            maker,
            ..found(functions)
        };
        // With no compiler trusted, a run's marks are no compiler's this
        // cig knows: they are not kept. What is of the bytecode is.
        assert_eq!(keep(&marked(MAKER, vec![marks(1)])).unwrap(), Kept::Written);
        let kept = read(&MODULE).unwrap();
        assert!(!kept.marked());
        assert_eq!(kept.maker, profile::NO_MAKER);
        let mut unmarked = marks(1);
        (unmarked.lost, unmarked.left, unmarked.closed) = (0, Vec::new(), Vec::new());
        assert_eq!(kept.functions, [unmarked.clone()]);

        // Under the trusted maker the marks are kept, and join by
        // maximum and union with what a later run finds.
        trust(&home, &MAKER);
        assert_eq!(keep(&marked(MAKER, vec![marks(1)])).unwrap(), Kept::Written);
        let mut more = marks(1);
        (more.lost, more.left, more.closed) = (1, vec![Left { pc: 5, count: 200 }], vec![8]);
        assert_eq!(keep(&marked(MAKER, vec![more])).unwrap(), Kept::Written);
        let kept = read(&MODULE).unwrap();
        assert_eq!(kept.maker, MAKER);
        let mut both = marks(1);
        (both.left, both.closed) = (vec![Left { pc: 5, count: 200 }], vec![6, 8]);
        assert_eq!(kept.functions, [both.clone()]);
        // A run that found no mark leaves them as they are.
        assert_eq!(keep(&found(vec![warm(1, 3, &[5])])).unwrap(), Kept::Same);

        // A run whose marks are another maker's: its marks are dropped,
        // the kept ones stay, and what it saw of the bytecode is merged.
        let mut theirs = marks(1);
        theirs.closed = vec![99];
        theirs.sites.push(int_site(7));
        assert_eq!(
            keep(&marked(OTHER_MAKER, vec![theirs])).unwrap(),
            Kept::Written
        );
        let kept = read(&MODULE).unwrap();
        assert_eq!(kept.maker, MAKER);
        assert_eq!(kept.functions[0].closed, [6, 8]);
        assert_eq!(kept.functions[0].sites, [int_site(5), int_site(7)]);

        // The trust moves. A reader still reads the file as it lies.
        trust(&home, &OTHER_MAKER);
        assert_eq!(read(&MODULE).unwrap().maker, MAKER);
        // The next writer drops the marks of the maker trusted before,
        // even where the run itself found nothing new: that is a change.
        assert_eq!(keep(&found(vec![warm(1, 3, &[5])])).unwrap(), Kept::Written);
        let kept = read(&MODULE).unwrap();
        assert!(!kept.marked());
        assert_eq!(kept.maker, profile::NO_MAKER);
        let mut left = unmarked;
        left.sites.push(int_site(7));
        assert_eq!(kept.functions, [left]);
        // And the newly trusted maker's marks are kept from then on.
        assert_eq!(
            keep(&marked(OTHER_MAKER, vec![marks(1)])).unwrap(),
            Kept::Written
        );
        assert_eq!(read(&MODULE).unwrap().maker, OTHER_MAKER);
        assert_eq!(read(&MODULE).unwrap().functions[0].closed, [6]);
    }

    #[test]
    fn what_a_compiler_is_handed_holds_its_own_marks_and_no_others() {
        let kept = Profile {
            judged: [3; 32],
            maker: MAKER,
            ..found(vec![marks(1), warm(2, 1, &[4])])
        };
        // Its own maker: the marks, with no judging and no name.
        let own = handed(&kept, &MAKER).expect("handed");
        assert_eq!(own.bytes, kept.for_compiler().to_bytes().unwrap());
        assert_eq!(own.hash, *blake3::hash(&own.bytes).as_bytes());
        let read = Profile::from_bytes(&own.bytes).unwrap();
        assert!(read.marked());
        assert_eq!(
            (read.judged, read.maker),
            (profile::NOT_JUDGED, profile::NO_MAKER)
        );
        // Another maker: the same without the marks.
        let other = handed(&kept, &OTHER_MAKER).expect("handed");
        let mut dropped = kept.clone();
        dropped.drop_marks();
        assert_eq!(other.bytes, dropped.for_compiler().to_bytes().unwrap());
        assert_ne!(other.hash, own.hash);
        assert!(!Profile::from_bytes(&other.bytes).unwrap().marked());
        // A profile with no mark is the same to every compiler, and the
        // same whatever was judged of it.
        let plain = found(vec![warm(2, 1, &[4])]);
        let later = Profile {
            judged: [9; 32],
            ..plain.clone()
        };
        assert_eq!(handed(&plain, &MAKER), handed(&plain, &OTHER_MAKER));
        assert_eq!(handed(&plain, &MAKER), handed(&later, &MAKER));
        assert_eq!(
            handed(&plain, &MAKER).unwrap().bytes,
            plain.to_bytes().unwrap()
        );
        // One the writer refuses is handed to no one.
        let mut refused = found(vec![warm(2, 1, &[4])]);
        refused.functions[0].sites.push(int_site(4));
        assert!(refused.check().is_err());
        assert_eq!(handed(&refused, &MAKER), None);
    }

    #[test]
    fn a_kept_profile_measured_with_other_values_is_replaced_by_a_run_that_found_a_function() {
        let _home = Home::new();
        assert_eq!(keep(&found(vec![warm(1, 2, &[5])])).unwrap(), Kept::Written);
        assert_eq!(
            keep(&found(vec![settled(1, &[5]), warm(2, 2, &[5])])).unwrap(),
            Kept::Written
        );
        let (at, mark) = compiler(&_home);
        let by = By::Mark(&mark);
        let judging = Judging::of(&read(&MODULE).unwrap(), &at, by).unwrap();
        let judged = judge(&MODULE, &judging, &at, by, Verdict::Final);
        assert_eq!(judged.unwrap(), Judged::Written);
        let full = fs::read(file_of(&MODULE)).unwrap();
        // The same module, sampled another count of steps apart: its
        // buckets do not join with the kept ones. A run that found no
        // function has nothing to put in the file's place, and the file
        // stays as it is, to the byte: each of the three values alone.
        let others: [fn(&mut Profile); 3] =
            [|p| p.quantum = 4096, |p| p.window = 1024, |p| p.warm = 8];
        for other in others {
            let mut nothing = found(Vec::new());
            other(&mut nothing);
            assert_eq!(keep(&nothing).unwrap(), Kept::Same);
            assert_eq!(fs::read(file_of(&MODULE)).unwrap(), full);
        }
        // One that found a function takes its place: its own values, its
        // own functions, nothing judged, and nothing settled, since the
        // record it is held to is not this file's.
        let other = Profile {
            quantum: 4096,
            ..found(vec![settled(1, &[5]), settled(3, &[6])])
        };
        assert_eq!(keep(&other).unwrap(), Kept::Written);
        let kept = read(&MODULE).unwrap();
        assert_eq!(kept.quantum, 4096);
        assert_eq!(kept_indexes(), [1, 3]);
        assert_eq!(kept.judged, profile::NOT_JUDGED);
        // Function 1 too, whose sites are the ones the file it replaced
        // held: that file's record was counted otherwise.
        assert!(kept.functions.iter().all(|f| !f.settled));
        // Again, it adds nothing to the file: settled, and then the same.
        assert_eq!(keep(&other).unwrap(), Kept::Written);
        assert!(read(&MODULE).unwrap().functions.iter().all(|f| f.settled));
        assert_eq!(keep(&other).unwrap(), Kept::Same);
    }

    #[test]
    fn doctor_is_told_when_no_profile_can_be_kept() {
        let home = Home::new();
        // Nothing was ever kept, and then something was: no problem.
        assert_eq!(problem(), None);
        assert_eq!(keep(&found(vec![warm(1, 2, &[5])])).unwrap(), Kept::Written);
        assert_eq!(problem(), None);
        let key = home.tmp.path().join("keys").join(KEY_FILE);
        let good_key = fs::read(&key).unwrap();
        // A key that is not one: every read is none and every keep
        // fails, and nothing else says so.
        fs::write(&key, b"too short to be a key").unwrap();
        assert_eq!(read(&MODULE), None);
        assert!(keep(&found(vec![warm(2, 2, &[5])])).is_err());
        let said = problem().expect("a problem");
        assert!(
            said.contains("profile.key is not used (it is not 32 bytes long); remove it and the next run that keeps a profile makes a new one"),
            "{said}"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::write(&key, &good_key).unwrap();
            fs::set_permissions(&key, fs::Permissions::from_mode(0o644)).unwrap();
            let said = problem().expect("a problem");
            assert!(said.contains("(others can read it)"), "{said}");
            fs::set_permissions(&key, fs::Permissions::from_mode(0o600)).unwrap();
        }
        fs::write(&key, &good_key).unwrap();
        assert_eq!(problem(), None);
        assert!(read(&MODULE).is_some());
        // One of the folders a name's first digits choose is not a
        // folder of the user's own: here, a link to one.
        let shard = file_of(&MODULE).parent().unwrap().to_path_buf();
        #[cfg(unix)]
        {
            let aside = home.tmp.path().join("aside");
            fs::rename(&shard, &aside).unwrap();
            std::os::unix::fs::symlink(&aside, &shard).unwrap();
            let said = problem().expect("a problem");
            assert!(
                said.contains(
                    "is not a folder of your own, so the profiles that belong in it are not kept"
                ),
                "{said}"
            );
            assert!(keep(&found(vec![warm(2, 2, &[5])])).is_err());
            fs::remove_file(&shard).unwrap();
            fs::rename(&aside, &shard).unwrap();
            assert_eq!(problem(), None);
        }
        // A file of another name beside the folders is nobody's problem.
        fs::write(shard.parent().unwrap().join("notes.txt"), b"x").unwrap();
        assert_eq!(problem(), None);
        // The profiles' folder itself is something else.
        let root = shard.parent().unwrap().to_path_buf();
        let aside = home.tmp.path().join("profiles-aside");
        fs::rename(&root, &aside).unwrap();
        fs::write(&root, b"a file where the folder goes").unwrap();
        let said = problem().expect("a problem");
        assert!(
            said.contains("profiles is not a folder of your own, so no profile is kept there"),
            "{said}"
        );
    }

    #[test]
    fn a_leftover_disturbs_nothing_and_the_sweep_takes_an_old_one() {
        let _home = Home::new();
        let source = "roll total = 0\nfor n in [1, 2, 3] { total = total + n }\nexhale total\n";
        let module = keep_module("aa", source);
        let ran = found_of(module, vec![warm(1, 2, &[5])]);
        assert_eq!(keep(&ran).unwrap(), Kept::Written);
        let path = file_of(&module);
        let name = hex::encode(name_of(&module));
        // What a write that was killed leaves: one from a moment ago,
        // one from two hours ago.
        let shard = path.parent().unwrap();
        let young = shard.join(format!(".{name}.11.tmp"));
        let old = shard.join(format!(".{name}.22.tmp"));
        for leftover in [&young, &old] {
            fs::write(leftover, b"half a profile").unwrap();
            assert!(modcache::is_leftover(leftover));
        }
        set_age(&old, Duration::from_secs(2 * 3600));
        // The profile reads, is kept into, and is the one file counted.
        assert!(read(&module).is_some());
        let more = found_of(module, vec![warm(2, 2, &[5])]);
        assert_eq!(keep(&more).unwrap(), Kept::Written);
        let len = fs::symlink_metadata(&path).unwrap().len();
        let there = Stats {
            entries: 1,
            bytes: len,
            ..Stats::default()
        };
        assert_eq!(stats(), there);
        // The sweep takes the old leftover and leaves the young one and
        // the profile, whose module is kept.
        assert_eq!(sweep(), there);
        assert!(fs::symlink_metadata(&old).is_err(), "the old one stayed");
        assert!(fs::symlink_metadata(&young).is_ok(), "the young one went");
        assert!(read(&module).is_some());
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

    #[test]
    fn the_sweep_removes_a_profile_whose_module_is_gone_and_that_no_run_has_used_since() {
        let home = Home::new();
        let stays = keep_module("aa", LOOP_A);
        let goes = keep_module("ab", LOOP_B);
        let orphan = [9u8; 32];
        assert_ne!(stays, goes);
        for module in [stays, goes, orphan] {
            let ran = found_of(module, vec![warm(1, 2, &[5])]);
            assert_eq!(keep(&ran).unwrap(), Kept::Written);
        }
        let len = fs::symlink_metadata(file_of(&stays)).unwrap().len();
        let all = Stats {
            entries: 3,
            bytes: 3 * len,
            ..Stats::default()
        };
        assert_eq!(stats(), all);
        let month = Duration::from_secs(31 * 24 * 3600);
        // A profile with no module, written a moment ago: it stays. That
        // is every profile of a script not yet run since cig was built
        // again, whose modules the sweep before this one has taken.
        assert_eq!(sweep(), all);
        assert!(read(&orphan).is_some());
        // Not read or written for longer than a module is kept
        // unloaded: it goes, and its folder with it where that held
        // nothing else.
        set_age(&file_of(&orphan), month);
        let first = sweep();
        assert_eq!((first.removed, first.removed_bytes), (1, len));
        assert_eq!((first.entries, first.bytes), (2, 2 * len));
        assert!(read(&stays).is_some() && read(&goes).is_some());
        assert_eq!(read(&orphan), None);
        let orphans = file_of(&orphan);
        let shared = [file_of(&stays), file_of(&goes)]
            .iter()
            .any(|kept| kept.parent() == orphans.parent());
        assert_eq!(
            fs::symlink_metadata(orphans.parent().unwrap()).is_ok(),
            shared
        );

        // While its module is kept a profile is not aged at all.
        set_age(&file_of(&stays), Duration::from_secs(365 * 24 * 3600));
        // The module of the second goes. Its profile stays through the
        // sweep that follows, and through any within the month.
        fs::remove_file(modcache::path_of(&modcache::key_for("ab"))).unwrap();
        let second = sweep();
        assert_eq!((second.removed, second.entries), (0, 2));
        assert!(read(&goes).is_some(), "it went with its module's entry");
        // An old one that a run reads is in use: the read moves its
        // time, and the sweep after it leaves it.
        set_age(&file_of(&goes), month);
        assert!(read(&goes).is_some());
        assert_eq!(sweep().removed, 0);
        // Old, and read by nothing since: it goes. The first's stays,
        // older still, with its module.
        set_age(&file_of(&goes), month);
        let third = sweep();
        assert_eq!(
            third,
            Stats {
                entries: 1,
                bytes: len,
                removed: 1,
                removed_bytes: len,
            }
        );
        assert_eq!(read(&goes), None, "old, with no module, and it stayed");
        assert!(read(&stays).is_some(), "its module is kept and it went");

        // A file that is no profile this cig reads, and a profile under
        // another name than its own, go, whatever their age; a file of
        // any other name is not the folder's own, and is not touched or
        // counted.
        let shard = file_of(&stays).parent().unwrap().to_path_buf();
        let junk = shard.join("ab".repeat(32));
        fs::write(&junk, b"not a profile, under a name a profile could have").unwrap();
        let misnamed = shard.join("cd".repeat(32));
        fs::copy(file_of(&stays), &misnamed).unwrap();
        let format_1 = shard.join("ef".repeat(32));
        fs::write(&format_1, format_1_of(&stays)).unwrap();
        let notes = shard.join("notes.txt");
        fs::write(&notes, b"someone's own").unwrap();
        assert_eq!(stats().entries, 4);
        let fourth = sweep();
        assert_eq!((fourth.removed, fourth.entries), (3, 1));
        for gone in [&junk, &misnamed, &format_1] {
            assert!(fs::symlink_metadata(gone).is_err(), "{gone:?} stayed");
        }
        assert!(fs::symlink_metadata(&notes).is_ok());
        assert!(read(&stays).is_some());
        // Under the name of a module that is kept, too: a file of format
        // 1 and one longer than a profile is kept are no profile, and
        // go. The control is the sweep above, which left the profile
        // that lay under this name.
        for (what, bytes) in [
            ("format 1", format_1_of(&stays)),
            (
                "too long",
                [
                    fs::read(file_of(&stays)).unwrap(),
                    vec![0; MAX_FILE as usize],
                ]
                .concat(),
            ),
        ] {
            put_raw(&stays, &bytes);
            let swept = sweep();
            assert_eq!((swept.removed, swept.entries), (1, 0), "{what}");
            assert!(fs::symlink_metadata(file_of(&stays)).is_err(), "{what}");
        }
        // Nothing outside the folder was touched: the modules, the key.
        assert!(modcache::lookup(&modcache::key_for("aa")).is_some());
        assert!(home.made("keys/profile.key"));
    }

    /// [`format_1`]'s bytes for another module.
    fn format_1_of(module: &[u8; 32]) -> Vec<u8> {
        let mut said = format_1();
        said[MODULE_AT..MODULE_AT + 32].copy_from_slice(module);
        said
    }

    /// What the helper below keeps: which of the two it is, and how many
    /// rounds.
    const KEEPS_VAR: &str = "CIG_TEST_PROFILE_KEEPS";

    /// What child `which` keeps in round `round`: a function of its own
    /// for the round, and one both children raise the bucket of.
    fn kept_in_round(which: u32, round: u32) -> Profile {
        found(vec![
            warm(0, (round % 32) as u8, &[round]),
            warm(1000 * (which + 1) + round, 1, &[2]),
        ])
    }

    /// Not a test of its own: the test below runs two of it at once, as
    /// children, in one scratch home.
    #[test]
    #[ignore = "a helper the test beside it runs as two children at once"]
    fn helper_keeps() {
        let Some(asked) = std::env::var_os(KEEPS_VAR) else {
            return;
        };
        let asked = asked.into_string().expect("text");
        let (which, rounds) = asked.split_once(':').expect("which:rounds");
        let (which, rounds): (u32, u32) = (which.parse().unwrap(), rounds.parse().unwrap());
        let mut written = 0;
        for round in 0..rounds {
            match keep(&kept_in_round(which, round)).expect("kept") {
                Kept::Written => written += 1,
                Kept::Same => {}
            }
        }
        // Each round brings a function no other does: each is a change.
        assert_eq!(written, rounds);
    }

    #[test]
    fn two_processes_keeping_at_once_leave_a_whole_profile() {
        use std::process::{Command, Stdio};
        use wait_timeout::ChildExt;
        const ROUNDS: u32 = 150;
        let home = Home::new();
        let start = |which: u32| {
            Command::new(std::env::current_exe().unwrap())
                .args(["--ignored", "--exact", "--test-threads=1"])
                .arg("burn::profiles::tests::helper_keeps")
                .env("CIGSCRIPT_HOME", home.tmp.path().join("home"))
                .env("CIG_KEYS_DIR", home.tmp.path().join("keys"))
                .env(KEEPS_VAR, format!("{which}:{ROUNDS}"))
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("start a child")
        };
        let mut children = [start(0), start(1)];
        // While they write, every read is a whole profile or none yet:
        // once there is one, there is always one.
        let (mut reads, mut seen) = (0u32, 0u32);
        let mut running = true;
        while running {
            running = children
                .iter_mut()
                .any(|child| child.try_wait().expect("wait").is_none());
            match read(&MODULE) {
                Some(_) => seen += 1,
                None => assert_eq!(seen, 0, "a profile that was there read as none"),
            }
            reads += 1;
            assert!(reads < 50_000_000, "the children did not finish");
        }
        for mut child in children {
            let status = child
                .wait_timeout(Duration::from_secs(120))
                .expect("wait")
                .expect("it had finished");
            let out = child.wait_with_output().expect("its output");
            let said = String::from_utf8_lossy(&out.stdout);
            assert!(
                status.success() && said.contains("1 passed"),
                "a child failed:\n{said}\n{}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
        assert!(seen > 0, "no read saw the profile while it was written");
        // What is left is a whole profile, of functions the two kept and
        // no other, with no temporary file beside it and one key.
        let kept = read(&MODULE).expect("a whole profile");
        let theirs = |index: u32| index == 0 || (1000..1000 + ROUNDS).contains(&index);
        let both = |index: u32| theirs(index) || (2000..2000 + ROUNDS).contains(&index);
        assert!(kept.functions.iter().all(|f| both(f.index)), "{kept:?}");
        // The last writer merged what it read: each child's last round
        // is there or was written over by the other's last, never both
        // missing.
        let last = |which: u32| 1000 * (which + 1) + ROUNDS - 1;
        assert!(kept
            .functions
            .iter()
            .any(|f| f.index == last(0) || f.index == last(1)));
        let beside: Vec<_> = fs::read_dir(file_of(&MODULE).parent().unwrap())
            .unwrap()
            .flatten()
            .map(|f| f.file_name())
            .collect();
        assert_eq!(beside.len(), 1, "{beside:?}");
        assert_eq!(profile_key().len(), 32);
        // What a round's write lost to the other comes back when that
        // round is kept again, and then nothing is left to write.
        for which in 0..2 {
            for round in 0..ROUNDS {
                keep(&kept_in_round(which, round)).expect("kept");
            }
        }
        let kept = read(&MODULE).expect("a whole profile");
        assert_eq!(kept.functions.len() as u32, 1 + 2 * ROUNDS);
        assert_eq!(kept.functions[0].bucket, Bucket::Samples(31));
        for which in 0..2 {
            for round in 0..ROUNDS {
                assert_eq!(keep(&kept_in_round(which, round)).unwrap(), Kept::Same);
            }
        }
    }
}
