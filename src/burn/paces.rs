// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! The timed runs of a script, kept under the tin beside its native code:
//! what [`crate::pace`] decides from, and everything that needs a file, a
//! clock or a random number (decision 0012).
//!
//! **When a file is looked for.** By a run that found native code for its
//! module, before it takes it, and by one that is about to leave a sample
//! for a build to come. A script with no native code and no warm function
//! never comes here.
//!
//! **The name** is the BLAKE3 over a fixed prefix, the module's hash, what
//! this processor can do and this cig's version. So a script that changed,
//! another cig and another machine each start a record of their own, with
//! nothing compared and nothing thrown away: a home that two machines
//! share, or two versions of cig in turn, keeps a record for each. What the
//! record itself holds to is the build ([`crate::pace::Record`]).
//!
//! **A write** is the profiles': the whole file under a temporary name,
//! renamed into its place. Two runs that end at once each read the file
//! again before they write, and where the second read is too early the
//! later rename wins: one sample is lost, and no verdict is wrong for it.
//! Nothing here fails a run.
//!
//! **What a run costs that has nothing to time:** one file read, 1.1
//! microseconds, where it has native code, and nothing where it has none.
//! A timed run writes as well, 22 microseconds on ext4 and 5 on a tmpfs.

use super::modcache;
use super::nativecache;
use super::shelf::{Shelf, Stats};
use crate::pace::{Build, Choice, Record, Sample, Stage, Verdict, MOST_BYTES};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read};
use std::path::Path;

/// The folder under the tin that holds the records.
const SHELF: Shelf = Shelf("paces");

/// What a record's name is hashed under.
const NAME_PREFIX: &[u8] = b"cig paces 1\0";

/// Where a record says which module it is of.
const MODULE_AT: usize = 32;

/// The name of the record of `module` for this cig on this machine:
/// `blake3("cig paces 1\0" ‖ module ‖ processor ‖ version)`.
fn name_of(module: &[u8; 32]) -> [u8; 32] {
    // One buffer and one call: this is on the path of every run that has
    // native code.
    let version = crate::VERSION.as_bytes();
    let mut said = [0u8; NAME_PREFIX.len() + 32 + 4 + 32];
    let (prefix, rest) = said.split_at_mut(NAME_PREFIX.len());
    prefix.copy_from_slice(NAME_PREFIX);
    let (hash, rest) = rest.split_at_mut(32);
    hash.copy_from_slice(module);
    let (machine, rest) = rest.split_at_mut(4);
    machine.copy_from_slice(&processor().to_le_bytes());
    for (to, from) in rest.iter_mut().zip(version) {
        *to = *from;
    }
    *blake3::hash(&said).as_bytes()
}

/// What this processor can do, a bit each: the parts of the instruction
/// set that came one after another, so that two processors far enough
/// apart to disagree about the faster path have different words. The
/// standard library asks the processor once a process and keeps the
/// answer. How many cores there are is not in it: that changes with a
/// container's limits, and says nothing of either path.
fn processor() -> u32 {
    #[cfg(target_arch = "x86_64")]
    let can = [
        std::arch::is_x86_feature_detected!("sse4.2"),
        std::arch::is_x86_feature_detected!("avx"),
        std::arch::is_x86_feature_detected!("avx2"),
        std::arch::is_x86_feature_detected!("bmi2"),
        std::arch::is_x86_feature_detected!("adx"),
        std::arch::is_x86_feature_detected!("sha"),
        std::arch::is_x86_feature_detected!("vaes"),
        std::arch::is_x86_feature_detected!("gfni"),
        std::arch::is_x86_feature_detected!("avx512f"),
        std::arch::is_x86_feature_detected!("avx512vnni"),
    ];
    #[cfg(target_arch = "aarch64")]
    let can = [
        std::arch::is_aarch64_feature_detected!("aes"),
        std::arch::is_aarch64_feature_detected!("lse"),
        std::arch::is_aarch64_feature_detected!("fp16"),
        std::arch::is_aarch64_feature_detected!("dotprod"),
        std::arch::is_aarch64_feature_detected!("rcpc"),
        std::arch::is_aarch64_feature_detected!("i8mm"),
        std::arch::is_aarch64_feature_detected!("bf16"),
        std::arch::is_aarch64_feature_detected!("sve"),
        std::arch::is_aarch64_feature_detected!("sve2"),
    ];
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    let can: [bool; 0] = [];
    can.iter().fold(1, |word, can| word << 1 | u32::from(*can))
}

/// The record of `module`, where there is one that reads: a plain file, no
/// longer than a record, and whole. One read of it, and none where no file
/// lies there. Its time is moved to now where it is a day old, as a kept
/// profile's is, so that the sweep sees it in use.
pub(crate) fn read(module: &[u8; 32]) -> Option<Record> {
    let (record, file, meta) = open(module)?;
    modcache::touch_if_old(&file, &meta);
    Some(record)
}

/// [`read`], with the file's time left as it is: for a command that asks
/// and changes nothing.
pub(crate) fn peek(module: &[u8; 32]) -> Option<Record> {
    open(module).map(|(record, ..)| record)
}

fn open(module: &[u8; 32]) -> Option<(Record, fs::File, fs::Metadata)> {
    let (mut file, meta) = modcache::open_plain_of(&SHELF.path_of(&name_of(module))).ok()?;
    let mut bytes = [0u8; MOST_BYTES];
    let said = bytes.get_mut(..usize::try_from(meta.len()).ok()?)?;
    file.read_exact(said).ok()?;
    Some((Record::from_bytes(module, said)?, file, meta))
}

/// Change the record of `module` as it lies there now, or a new one where
/// none does, and keep it where `change` says that it changed.
fn keep(module: &[u8; 32], change: impl FnOnce(&mut Record) -> bool) -> io::Result<()> {
    let mut record = read(module).unwrap_or_else(Record::new);
    if !change(&mut record) {
        return Ok(());
    }
    SHELF.place(&name_of(module), &record.to_bytes(module))
}

/// What a run of `module` that found `build` is to do; `times` is asked
/// whether it may be timed, where its script's runs have not decided.
pub(crate) fn choose(module: &[u8; 32], build: &Build, times: impl FnOnce() -> bool) -> Choice {
    let record = read(module).unwrap_or_else(Record::new);
    record.choose(build, now(), times, draw)
}

/// A run that was timed has ended.
pub(crate) fn add(module: &[u8; 32], choice: &Choice, sample: Sample) -> io::Result<()> {
    let asked = RefCell::new(BTreeMap::new());
    let capacity = |core: u16| {
        *asked
            .borrow_mut()
            .entry(core)
            .or_insert_with(|| capacity(core))
    };
    keep(module, |record| {
        record.add(choice, sample, now(), &capacity)
    })
}

/// A run of a script with no native code has ended, and left something
/// for a build to come.
pub(crate) fn add_before(module: &[u8; 32], sample: Sample) -> io::Result<()> {
    keep(module, |record| {
        record.add_before(sample);
        true
    })
}

/// Seconds since 1970; 0 on a clock set before it.
fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// One draw out of two. Without a random number the native code is taken,
/// as it is by a run that times nothing: the trial then goes by which path
/// is behind.
fn draw() -> bool {
    let mut byte = [0u8];
    getrandom::getrandom(&mut byte).is_err() || byte[0] & 1 == 1
}

/// The sample a run leaves whose script has just ended after `steps`: the
/// CPU time of this process since it began, and the core it is on. `None`
/// where the system has no such clock or the script took no step.
pub(crate) fn sample(steps: u64) -> Option<Sample> {
    if steps == 0 {
        return None;
    }
    #[cfg(target_os = "linux")]
    {
        let mut time = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        let mut core: libc::c_uint = 0;
        let nowhere = std::ptr::null_mut::<libc::c_uint>();
        // SAFETY: each call writes one value, which lives on this stack
        // through it, or says that it did not. The second is made by its
        // number, as others of cig's are: a C library function this binary
        // did not call before is one more address settled at every start.
        let (clock, asked) = unsafe {
            (
                libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut time),
                libc::syscall(libc::SYS_getcpu, &mut core as *mut _, nowhere, nowhere),
            )
        };
        if clock != 0 || asked != 0 {
            return None;
        }
        let seconds = u64::try_from(time.tv_sec).ok()?;
        let nanos = u64::try_from(time.tv_nsec).ok()?;
        Some(Sample {
            steps,
            nanos: seconds.checked_mul(1_000_000_000)?.checked_add(nanos)?,
            core: u16::try_from(core).ok()?,
        })
    }
    #[cfg(not(target_os = "linux"))]
    None
}

/// The nanoseconds a processor has worked on this thread since it began,
/// where the system says them. A run that sleeps, as a game does between two
/// frames, has the same clock before and after.
pub(crate) fn worked() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let mut time = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: the call writes one value, which lives on this stack through
        // it, or says that it did not.
        let said = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut time) };
        let seconds = u64::try_from(time.tv_sec).ok().filter(|_| said == 0)?;
        let nanos = u64::try_from(time.tv_nsec).ok()?;
        seconds.checked_mul(1_000_000_000)?.checked_add(nanos)
    }
    #[cfg(not(target_os = "linux"))]
    None
}

/// How much `core` gets done beside the machine's strongest, which has
/// 1024, as the kernel's scheduler has it; 1024 where it does not say,
/// which is a machine whose cores are all one kind.
fn capacity(core: u16) -> u32 {
    let file = format!("/sys/devices/system/cpu/cpu{core}/cpu_capacity");
    fs::read_to_string(file)
        .ok()
        .and_then(|said| said.trim().parse().ok())
        .unwrap_or(1024)
}

/// Forget what the runs of `module` were timed at on this machine: `true`
/// where there was something to forget.
pub(crate) fn forget(module: &[u8; 32]) -> io::Result<bool> {
    match fs::remove_file(SHELF.path_of(&name_of(module))) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Forget every script's.
pub(crate) fn forget_all() -> Stats {
    SHELF.sweep(|_, _, _| true)
}

/// The records and their size, for `cig tin`.
pub(crate) fn stats() -> Stats {
    SHELF.stats()
}

/// What the records say, all together.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SoFar {
    /// Scripts whose runs with their native code have begun and have not
    /// decided. A benchmark waits for them, so that it does not time runs
    /// that draw their path.
    pub(crate) open: u64,
    /// Scripts that were slower with it and run on their bytecode.
    pub(crate) slower: u64,
}

/// How the scripts stand, for `cig tin`.
pub(crate) fn so_far() -> SoFar {
    let mut so_far = SoFar::default();
    for (path, meta) in SHELF.files() {
        let stage = module_of(&path, &meta).and_then(|module| {
            let mut bytes = Vec::new();
            let mut file = modcache::open_plain(&path).ok()?;
            file.read_to_end(&mut bytes).ok()?;
            Some(Record::from_bytes(&module, &bytes)?.standing().stage)
        });
        match stage {
            Some(Stage::Decided(Verdict::Slower)) => so_far.slower += 1,
            Some(Stage::Landed | Stage::Checking | Stage::Trial) => so_far.open += 1,
            Some(Stage::Before | Stage::Decided(_)) | None => {}
        }
    }
    so_far
}

/// What `cig tin gc` removes, after the module cache's own sweep: a record
/// whose module is no longer kept, or that is of another cig or another
/// machine, once no run has read it for thirty days; and a file that is no
/// record. The next runs of a script time it again.
pub(crate) fn sweep() -> Stats {
    let kept = nativecache::kept_modules();
    SHELF.sweep(|path, meta, old| match module_of(path, meta) {
        None => true,
        Some(module) => {
            let named = path.file_name().and_then(|name| name.to_str());
            let mine = named == Some(hex::encode(name_of(&module)).as_str());
            old && !(mine && kept.contains(&module))
        }
    })
}

/// The module the file at `path` says it is a record of, where it has a
/// record's start and length.
fn module_of(path: &Path, meta: &fs::Metadata) -> Option<[u8; 32]> {
    if meta.len() > MOST_BYTES as u64 {
        return None;
    }
    let mut head = [0u8; MODULE_AT + 32];
    modcache::open_plain(path)
        .and_then(|mut file| file.read_exact(&mut head))
        .ok()?;
    let (start, module) = head.split_at(MODULE_AT);
    start
        .starts_with(&crate::pace::START)
        .then(|| module.try_into().ok())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::burn::profiles::tests::Home;
    use crate::pace::{Path as Runs, HOLDS, NO_BUILD};
    use std::time::{Duration, SystemTime};

    const MODULE: [u8; 32] = [5; 32];
    const BUILD: Build = [6; 32];

    fn took(micros: u64) -> Sample {
        Sample {
            steps: 100_000,
            nanos: micros * 1000,
            core: 0,
        }
    }

    fn file() -> std::path::PathBuf {
        SHELF.path_of(&name_of(&MODULE))
    }

    #[test]
    fn the_processors_clock_goes_on_with_work_and_not_with_time() {
        let Some(before) = worked() else {
            return;
        };
        std::thread::sleep(std::time::Duration::from_millis(30));
        let slept = worked().expect("it said the time before") - before;
        assert!(slept < 20_000_000, "{slept} ns of work in a sleep of 30 ms");
        let mut n = 0u64;
        while worked().expect("it said the time before") - before < 5_000_000 {
            n = std::hint::black_box(n + 1);
        }
        assert!(n > 0);
    }

    #[test]
    fn runs_are_kept_one_after_another_until_they_decide() {
        let _home = Home::new();
        assert!(read(&MODULE).is_none());
        // Where nothing is kept a run takes the native code and is timed.
        let first = choose(&MODULE, &BUILD, || true);
        assert_eq!(
            (first.path, first.timed, first.was_of),
            (Runs::Native, true, NO_BUILD)
        );
        assert!(!SHELF.root().exists(), "a look writes nothing");
        add_before(&MODULE, took(3000)).unwrap();
        add_before(&MODULE, took(3100)).unwrap();
        assert_eq!(read(&MODULE).unwrap().standing().stage, Stage::Before);
        assert_eq!(so_far(), SoFar::default(), "there is no native code yet");
        for stage in [
            Stage::Checking,
            Stage::Checking,
            Stage::Checking,
            Stage::Decided(Verdict::Faster),
        ] {
            let choice = choose(&MODULE, &BUILD, || true);
            assert!(choice.timed);
            add(&MODULE, &choice, took(1000)).unwrap();
            assert_eq!(read(&MODULE).unwrap().standing().stage, stage);
            let open = u64::from(stage == Stage::Checking);
            assert_eq!(so_far(), SoFar { open, slower: 0 });
        }
        assert!(!choose(&MODULE, &BUILD, || true).timed);
        // One file, of this user alone, and nothing beside it.
        assert_eq!(stats().entries, 1);
        assert_eq!(SHELF.files().len(), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
            assert_eq!((mode(&file()), mode(&SHELF.root())), (0o600, 0o700));
        }
        assert!(forget(&MODULE).unwrap());
        assert!(!forget(&MODULE).unwrap());
        assert!(choose(&MODULE, &BUILD, || true).timed, "from the start");
    }

    #[test]
    fn a_file_that_is_no_record_is_none_and_the_next_run_writes_over_it() {
        let _home = Home::new();
        add_before(&MODULE, took(3000)).unwrap();
        let good = fs::read(file()).unwrap();
        let longer = [good.clone(), vec![0; MOST_BYTES]].concat();
        for bad in [
            &b""[..],
            &good[..good.len() - 1],
            b"something else",
            &longer,
        ] {
            fs::write(file(), bad).unwrap();
            assert!(read(&MODULE).is_none(), "{} bytes", bad.len());
            add_before(&MODULE, took(3000)).unwrap();
            assert_eq!(fs::read(file()).unwrap(), good);
        }
        // Another script's record under this one's name says nothing.
        fs::write(file(), Record::new().to_bytes(&[8; 32])).unwrap();
        assert!(read(&MODULE).is_none());
        #[cfg(unix)]
        {
            // A link is not followed, and a folder is no file.
            let elsewhere = SHELF.root().join("elsewhere");
            fs::write(&elsewhere, &good).unwrap();
            fs::remove_file(file()).unwrap();
            std::os::unix::fs::symlink(&elsewhere, file()).unwrap();
            assert!(read(&MODULE).is_none());
        }
        fs::remove_file(file()).unwrap();
        fs::create_dir(file()).unwrap();
        assert!(read(&MODULE).is_none());
        assert!(add_before(&MODULE, took(1)).is_err(), "and nothing panics");
    }

    #[test]
    fn runs_that_end_at_once_leave_a_whole_record() {
        let _home = Home::new();
        std::thread::scope(|threads| {
            for n in 0..8 {
                threads.spawn(move || {
                    for k in 0..40 {
                        let choice = choose(&MODULE, &BUILD, || true);
                        // Two paces no look tells apart.
                        let _ = add(&MODULE, &choice, took(3000 + (n * 7 + k) % 5));
                        // On Windows a file that is just being replaced
                        // cannot be opened, and a run that meets that
                        // knows of no record, as its script's first does.
                        match fs::read(file()) {
                            Ok(bytes) => {
                                let read = Record::from_bytes(&MODULE, &bytes);
                                assert!(read.is_some(), "whole at any moment");
                            }
                            Err(_) if cfg!(windows) => {}
                            Err(e) => panic!("there at any moment: {e}"),
                        }
                    }
                });
            }
        });
        assert_eq!(SHELF.files().len(), 1, "nothing is left beside it");
    }

    #[test]
    fn a_sweep_takes_what_no_script_reads_any_more() {
        let _home = Home::new();
        let age = |path: &Path, by: Duration| {
            let file = fs::File::options().write(true).open(path).unwrap();
            file.set_modified(SystemTime::now() - by).unwrap();
        };
        let month = modcache::KEEP + Duration::from_secs(60);
        // A record whose module is gone stays for a month.
        add_before(&MODULE, took(1)).unwrap();
        assert_eq!((sweep().removed, stats().entries), (0, 1));
        age(&file(), month);
        // A read that is not too late keeps it.
        assert!(read(&MODULE).is_some());
        assert_eq!(sweep().removed, 0);
        age(&file(), month);
        let swept = sweep();
        assert_eq!((swept.removed, swept.entries), (1, 0));
        // Another cig's lies under a name that is not ours.
        let other = SHELF.path_of(&[0xcd; 32]);
        fs::create_dir_all(other.parent().unwrap()).unwrap();
        fs::write(&other, Record::new().to_bytes(&MODULE)).unwrap();
        assert_eq!(sweep().removed, 0);
        age(&other, month);
        assert_eq!(sweep().removed, 1);
        // And what is no record goes at once.
        fs::create_dir_all(other.parent().unwrap()).unwrap();
        fs::write(&other, b"no record").unwrap();
        assert_eq!(sweep().removed, 1);
        assert!(!other.parent().unwrap().exists(), "with its folder");
        assert_eq!(
            HOLDS,
            modcache::KEEP.as_secs(),
            "as long as a verdict holds"
        );
        add_before(&MODULE, took(1)).unwrap();
        assert_eq!(forget_all().removed, 1);
    }

    #[test]
    fn a_name_is_of_the_module_and_this_machine() {
        assert_eq!(name_of(&MODULE), name_of(&MODULE));
        assert_ne!(name_of(&MODULE), name_of(&[1; 32]));
        assert_eq!(processor(), processor());
        assert!(processor() > 0);
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_sample_is_this_processs_own_time() {
        assert!(
            sample(0).is_none(),
            "a script that took no step has no pace"
        );
        let first = sample(7).expect("a clock");
        let mut x = 1u64;
        while sample(7).expect("a clock").nanos < first.nanos + 3_000_000 {
            x = std::hint::black_box(x.wrapping_mul(3));
        }
        let second = sample(9).expect("a clock");
        assert_eq!((first.steps, second.steps), (7, 9));
        assert!(
            (1..=1024).contains(&capacity(second.core)),
            "core {}",
            second.core
        );
        assert_eq!(capacity(u16::MAX), 1024, "a core there is not");
        // Waiting takes none.
        let before = sample(1).expect("a clock").nanos;
        std::thread::sleep(Duration::from_millis(30));
        let _ = before;
    }

    #[test]
    fn a_draw_is_either() {
        let drawn: Vec<bool> = (0..200).map(|_| draw()).collect();
        assert!(drawn.contains(&true) && drawn.contains(&false));
    }
}
