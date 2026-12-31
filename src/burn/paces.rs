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
//! **On Windows and macOS the system's number is in the name too,** the
//! number an entry of native code has in its own name there
//! ([`nativecache::name_of`]). A sample is not the same thing on every
//! system. Its time is nanoseconds on Linux and macOS and cycles on
//! Windows ([`sample`]). What stands for its core is a core's number on
//! Linux and Windows and the kind of the core on macOS (`kinds`, below).
//! A home on a share that two such machines with a like processor both
//! use would otherwise hold one record for the two, and a run on the
//! bytecode from the one would be held against a run on native code from
//! the other: cycles against nanoseconds. A record carries no unit of its
//! own, and needs none: its name is its system's, so a record that is
//! read was written with this system's unit. Linux's names are what they
//! were, so no record there starts over.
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
use crate::pace::{Build, Choice, Kinds, Record, Sample, Stage, Verdict, MOST_BYTES};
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
#[cfg(not(any(windows, target_os = "macos")))]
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

/// [`name_of`] on Windows and on macOS: with the system's number after
/// the version.
#[cfg(any(windows, target_os = "macos"))]
fn name_of(module: &[u8; 32]) -> [u8; 32] {
    let system = match cfg!(windows) {
        true => nativecache::WINDOWS,
        false => nativecache::MACOS,
    };
    name_on(module, Some(system))
}

/// The name of the record of `module` for this cig and this processor on
/// a system: Linux's, which names none (`None`), or one with the system's
/// number, little-endian, after the version's 32 bytes. [`name_of`] is
/// this for the system cig was built for; the tests ask it for the others.
#[cfg(any(test, windows, target_os = "macos"))]
fn name_on(module: &[u8; 32], system: Option<u32>) -> [u8; 32] {
    let mut version = [0u8; 32];
    for (to, from) in version.iter_mut().zip(crate::VERSION.as_bytes()) {
        *to = *from;
    }
    let mut said = Vec::with_capacity(NAME_PREFIX.len() + 32 + 4 + 32 + 4);
    said.extend_from_slice(NAME_PREFIX);
    said.extend_from_slice(module);
    said.extend_from_slice(&processor().to_le_bytes());
    said.extend_from_slice(&version);
    if let Some(system) = system {
        said.extend_from_slice(&system.to_le_bytes());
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
///
/// `by_parts` is what the run would have been on the bytecode, by the parts of it that were.
pub(crate) fn add(
    module: &[u8; 32],
    choice: &Choice,
    sample: Sample,
    by_parts: Option<Sample>,
) -> io::Result<()> {
    let asked = RefCell::new(BTreeMap::new());
    let capacity = |core: u16| {
        *asked
            .borrow_mut()
            .entry(core)
            .or_insert_with(|| capacity(core))
    };
    keep(module, |record| {
        record.add_among(choice, (sample, by_parts), now(), &capacity, KINDS)
    })
}

/// What two capacities that differ say of their cores here
/// ([`capacity`]): which is the stronger, or on macOS only that they are
/// two kinds.
const KINDS: Kinds = if cfg!(target_os = "macos") {
    Kinds::Apart
} else {
    Kinds::Ordered
};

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

/// A millisecond by the clocks here: nanoseconds, or the cycles of a processor of 3 GHz where
/// it is cycles they count. For how long something waits, and for no verdict.
pub(crate) const A_MILLISECOND: u64 = if cfg!(windows) { 3_000_000 } else { 1_000_000 };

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
///
/// On macOS what stands for the core is its kind (`kinds`, below), and a
/// run on a core whose kind cannot be told leaves no sample.
///
/// On Windows the time is the cycles the kernel has charged this process
/// (`QueryProcessCycleTime`), and no nanoseconds. Its processor times
/// (`GetProcessTimes`) move once in 15.625 ms, which is longer than most
/// runs; the cycles moved at every reading on the machine that was asked,
/// grew with the work and stood still through a sleep. Summing them over
/// the process's threads took 14 to 17 microseconds there, once for a run
/// that is timed. Cycles are no time where a processor changes its
/// frequency, and need not be: a pace is held only to paces of the same
/// record.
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
            reckoned: false,
        })
    }
    #[cfg(target_os = "macos")]
    {
        let mut time = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: the call writes one value, which lives on this stack
        // through it, or says that it did not.
        let clock = unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut time) };
        let seconds = u64::try_from(time.tv_sec).ok().filter(|_| clock == 0)?;
        let nanos = u64::try_from(time.tv_nsec).ok()?;
        Some(Sample {
            steps,
            nanos: seconds.checked_mul(1_000_000_000)?.checked_add(nanos)?,
            core: kinds::here()?,
            reckoned: false,
        })
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use windows_sys::Win32::System::Kernel::PROCESSOR_NUMBER;
        use windows_sys::Win32::System::Threading::{
            GetCurrentProcess, GetCurrentProcessorNumberEx,
        };
        use windows_sys::Win32::System::WindowsProgramming::QueryProcessCycleTime;
        let mut cycles = 0u64;
        let mut at = PROCESSOR_NUMBER::default();
        // SAFETY: each call writes one value, which lives on this stack
        // through it; the second says where it did not. The handle is the
        // one that always stands for this process and is never closed.
        let counted = unsafe {
            GetCurrentProcessorNumberEx(&mut at);
            QueryProcessCycleTime(GetCurrentProcess(), &mut cycles)
        };
        if counted == 0 {
            return None;
        }
        Some(Sample {
            steps,
            nanos: cycles,
            core: classes::core_of(at.Group, at.Number)?,
            reckoned: false,
        })
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "macos",
        all(windows, target_arch = "x86_64")
    )))]
    None
}

/// The nanoseconds a processor has worked on this thread since it began,
/// where the system says them. A run that sleeps, as a game does between two
/// frames, has the same clock before and after.
///
/// On Windows it is the thread's cycles (`QueryThreadCycleTime`), for the
/// reason [`sample`] has: one reading took 274 ns on the machine that was
/// asked, and its smallest step was 489 cycles.
pub(crate) fn worked() -> Option<u64> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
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
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        use windows_sys::Win32::System::Threading::GetCurrentThread;
        use windows_sys::Win32::System::WindowsProgramming::QueryThreadCycleTime;
        let mut cycles = 0u64;
        // SAFETY: the call writes one value, which lives on this stack
        // through it, or says that it did not. The handle is the one that
        // always stands for this thread and is never closed.
        let counted = unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut cycles) };
        (counted != 0).then_some(cycles)
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "macos",
        all(windows, target_arch = "x86_64")
    )))]
    None
}

/// How much `core` gets done beside the machine's strongest, which has
/// 1024, as the kernel's scheduler has it; 1024 where it does not say,
/// which is a machine whose cores are all one kind.
#[cfg(not(any(target_os = "macos", all(windows, target_arch = "x86_64"))))]
fn capacity(core: u16) -> u32 {
    let file = format!("/sys/devices/system/cpu/cpu{core}/cpu_capacity");
    fs::read_to_string(file)
        .ok()
        .and_then(|said| said.trim().parse().ok())
        .unwrap_or(1024)
}

/// On macOS a sample's core is its kind, and a kind's number stands for
/// it ([`kinds::number_of`]): no figure for what it gets done.
#[cfg(target_os = "macos")]
fn capacity(kind: u16) -> u32 {
    kinds::number_of(kind)
}

/// On Windows what the system says of a core is its efficiency class
/// ([`classes`]), asked once a process: the machine's cores do not change
/// under it.
#[cfg(all(windows, target_arch = "x86_64"))]
fn capacity(core: u16) -> u32 {
    static CORES: std::sync::OnceLock<Vec<classes::Core>> = std::sync::OnceLock::new();
    classes::capacity_of(core, CORES.get_or_init(classes::here))
}

/// The classes of core a Windows machine has.
///
/// Windows gives each core an efficiency class
/// (`GetLogicalProcessorInformationEx`, `RelationProcessorCore`): a core
/// of a higher class does more and takes more power than one of a lower.
/// That is an order and no figure, and an order is all a record uses of a
/// capacity ([`Kinds::Ordered`]): the highest class there is stands as
/// 1024 and each class below it as half of the one above, so that no two
/// classes are within an eighth of each other, which is what a record
/// takes for one kind. A machine whose cores are all one class, and a
/// Windows that says no class, has 1024 for every core.
///
/// A sample's core is its number among all the machine's: its processor
/// group times 64, and its number in the group.
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
mod classes {
    /// The logical processors of one core: their group, a bit for each of
    /// them in it, and the core's efficiency class.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(super) struct Core {
        pub(super) group: u16,
        pub(super) mask: u64,
        pub(super) class: u8,
    }

    /// What stands for the processor `number` of `group` in a sample.
    pub(super) fn core_of(group: u16, number: u8) -> Option<u16> {
        group.checked_mul(64)?.checked_add(u16::from(number))
    }

    /// The cores in what `GetLogicalProcessorInformationEx` wrote for
    /// `RelationProcessorCore` on a 64-bit Windows: records one after
    /// another, each with its kind (0 for a core) and its own length in its
    /// first eight bytes, then the flags, the class, twenty bytes kept
    /// free, the count of groups, and sixteen bytes a group: the mask and
    /// the group's number. A record that is no core's is passed over, and
    /// one that is cut short ends the reading.
    pub(super) fn read(mut bytes: &[u8]) -> Vec<Core> {
        const HEAD: usize = 32;
        const GROUP: usize = 16;
        let word = |bytes: &[u8], at: usize| -> Option<u32> {
            Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
        };
        let mut cores = Vec::new();
        while let (Some(kind), Some(size)) = (word(bytes, 0), word(bytes, 4)) {
            let Some(record) = usize::try_from(size)
                .ok()
                .and_then(|size| bytes.get(..size))
            else {
                break;
            };
            if record.len() < 8 {
                break;
            }
            bytes = bytes.get(record.len()..).unwrap_or_default();
            let (Some(class), Some(groups)) = (record.get(9), record.get(30..HEAD)) else {
                continue;
            };
            if kind != 0 {
                continue;
            }
            let groups = usize::from(u16::from_le_bytes([groups[0], groups[1]]));
            let masks = record.get(HEAD..).unwrap_or_default().chunks_exact(GROUP);
            for group in masks.take(groups) {
                let (mask, rest) = group.split_at(8);
                let (Ok(mask), Some(number)) = (mask.try_into(), rest.get(..2)) else {
                    continue;
                };
                cores.push(Core {
                    group: u16::from_le_bytes([number[0], number[1]]),
                    mask: u64::from_le_bytes(mask),
                    class: *class,
                });
            }
        }
        cores
    }

    /// What stands for `core` ([`core_of`]) among `cores`: 1024 for the
    /// highest class there is, half for each class below it, and 1024 for a
    /// core nothing is said of.
    pub(super) fn capacity_of(core: u16, cores: &[Core]) -> u32 {
        let (group, number) = (core / 64, core % 64);
        let own = cores
            .iter()
            .find(|of| of.group == group && of.mask >> number & 1 == 1);
        let highest = cores.iter().map(|of| of.class).max();
        match (own, highest) {
            (Some(own), Some(highest)) => 1024 >> (highest - own.class).min(10),
            _ => 1024,
        }
    }

    /// This machine's cores, as the system says them; none where it does
    /// not.
    #[cfg(all(windows, target_arch = "x86_64"))]
    pub(super) fn here() -> Vec<Core> {
        use windows_sys::Win32::System::SystemInformation::{
            GetLogicalProcessorInformationEx, RelationProcessorCore,
        };
        let mut len = 0u32;
        // SAFETY: with no buffer and a length of nothing the call writes
        // the length it needs, which lives on this stack, and no more.
        unsafe {
            GetLogicalProcessorInformationEx(RelationProcessorCore, std::ptr::null_mut(), &mut len)
        };
        let Ok(bytes) = usize::try_from(len) else {
            return Vec::new();
        };
        // Words of eight bytes, so that the records lie as the system
        // aligns them.
        let mut held = vec![0u64; bytes.div_ceil(8)];
        // SAFETY: the buffer is `len` bytes or more, aligned for the
        // records, and lives through the call, which writes at most `len`
        // bytes and says how many.
        let said = unsafe {
            GetLogicalProcessorInformationEx(
                RelationProcessorCore,
                held.as_mut_ptr().cast(),
                &mut len,
            )
        };
        if said == 0 {
            return Vec::new();
        }
        let all: Vec<u8> = held.iter().flat_map(|word| word.to_ne_bytes()).collect();
        read(
            all.get(..usize::try_from(len).unwrap_or(0))
                .unwrap_or_default(),
        )
    }
}

/// The kinds of core a Mac has: its performance levels.
///
/// A Mac with Apple's own processor has cores of two kinds, and the system
/// moves a thread between them as it sees fit: the same work takes a
/// different time on each. The system says how many kinds there are
/// (`hw.nperflevels`), how many cores each has (`hw.perflevelN.logicalcpu`,
/// level 0 the one that does the most) and the number of the core a thread
/// is on (`pthread_cpu_number_np`). It publishes no figure for how much
/// one kind does beside the other, and none is used: a sample says which
/// kind its run ended on, and samples of two kinds are never held to each
/// other ([`Kinds::Apart`]).
///
/// **Which numbers are which level's is not published either.** What is
/// taken here: the cores of the last level have the first numbers, and
/// level 0's follow. That is how the machines known to us are numbered,
/// and no Mac with two levels was asked when this was written: GitHub's
/// runners are virtual machines that say one level. Where it is not so,
/// some samples stand under the other kind's name and like is held to
/// unlike; the order of the two is used nowhere. A number outside all
/// levels, more levels than two, or a system that does not say its levels
/// (macOS 11) is no kind, and the run is no sample.
///
/// An Intel Mac has one kind and is asked nothing.
#[cfg(any(test, target_os = "macos"))]
mod kinds {
    /// The kind of the core numbered `core` (`None`: the system gave no
    /// number) on a machine whose performance levels have so many cores
    /// each, level 0 first: the level's number.
    pub(super) fn kind_of(core: Option<usize>, levels: &[usize]) -> Option<u16> {
        match *levels {
            // One kind: whichever core it is.
            [_] => Some(0),
            [first, last] => match core? {
                core if core < last => Some(1),
                core if core - last < first => Some(0),
                _ => None,
            },
            _ => None,
        }
    }

    /// What stands for a kind where a core's capacity is asked: 1024 for
    /// level 0, and for each level after it half of the one before, so
    /// that no two are within an eighth of each other, which is what the
    /// record takes for one kind. The halves say nothing of the cores.
    pub(super) fn number_of(kind: u16) -> u32 {
        1024 >> kind.min(10)
    }

    /// The kind of the core this thread is on.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    pub(super) fn here() -> Option<u16> {
        let levels = usize::try_from(asked(c"hw.nperflevels")?).ok()?;
        match levels {
            1 => kind_of(None, &[0]),
            2 => {
                let first = usize::try_from(asked(c"hw.perflevel0.logicalcpu")?).ok()?;
                let last = usize::try_from(asked(c"hw.perflevel1.logicalcpu")?).ok()?;
                let mut core: libc::size_t = 0;
                // SAFETY: the call writes one value, which lives on this
                // stack through it, or says that it did not. The function
                // is in every macOS this target runs on (11 and later).
                let said = unsafe { libc::pthread_cpu_number_np(&mut core) };
                kind_of((said == 0).then_some(core), &[first, last])
            }
            _ => None,
        }
    }

    /// An Intel Mac's cores are one kind.
    #[cfg(all(target_os = "macos", not(target_arch = "aarch64")))]
    pub(super) fn here() -> Option<u16> {
        kind_of(None, &[0])
    }

    /// One whole number the system keeps under `name`.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    fn asked(name: &std::ffi::CStr) -> Option<i32> {
        let mut value: libc::c_int = 0;
        let mut len = std::mem::size_of::<libc::c_int>();
        let nothing = std::ptr::null_mut();
        // SAFETY: the name ends in a zero byte, the value and its length
        // live on this stack through the call, and the call writes at most
        // the length it is given.
        let said = unsafe {
            libc::sysctlbyname(
                name.as_ptr(),
                (&mut value as *mut libc::c_int).cast(),
                &mut len,
                nothing,
                0,
            )
        };
        (said == 0 && len == std::mem::size_of::<libc::c_int>()).then_some(value)
    }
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
            reckoned: false,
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
            add(&MODULE, &choice, took(1000), None).unwrap();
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
                        let _ = add(&MODULE, &choice, took(3000 + (n * 7 + k) % 5), None);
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
    fn a_name_has_its_system_in_it_where_a_sample_is_another_thing() {
        // Linux's name is the one without a system, as it always was.
        let mut said = NAME_PREFIX.to_vec();
        said.extend_from_slice(&MODULE);
        said.extend_from_slice(&processor().to_le_bytes());
        let mut version = [0u8; 32];
        let own = crate::VERSION.as_bytes();
        version[..own.len()].copy_from_slice(own);
        said.extend_from_slice(&version);
        let linux = *blake3::hash(&said).as_bytes();
        assert_eq!(name_on(&MODULE, None), linux);
        // Windows' and macOS's have their number after that, so one home
        // holds a record for each and none reads another's: Windows'
        // samples are cycles, and a Mac's cores are kinds.
        let with = |system: u32| {
            let mut said = said.clone();
            said.extend_from_slice(&system.to_le_bytes());
            *blake3::hash(&said).as_bytes()
        };
        let (windows, macos) = (with(nativecache::WINDOWS), with(nativecache::MACOS));
        assert_eq!(name_on(&MODULE, Some(nativecache::WINDOWS)), windows);
        assert_eq!(name_on(&MODULE, Some(nativecache::MACOS)), macos);
        assert!(linux != macos && linux != windows && windows != macos);
        let here = if cfg!(windows) {
            windows
        } else if cfg!(target_os = "macos") {
            macos
        } else {
            linux
        };
        assert_eq!(name_of(&MODULE), here);
        // And a record under another system's name is not this one's: it
        // is not found, and a run starts its own.
        let _home = Home::new();
        let other = match cfg!(windows) {
            true => linux,
            false => windows,
        };
        let elsewhere = SHELF.path_of(&other);
        fs::create_dir_all(elsewhere.parent().unwrap()).unwrap();
        let mut theirs = Record::new();
        theirs.add_before(took(3000));
        fs::write(&elsewhere, theirs.to_bytes(&MODULE)).unwrap();
        assert!(read(&MODULE).is_none());
        add_before(&MODULE, took(1000)).unwrap();
        assert_eq!(fs::read(&elsewhere).unwrap(), theirs.to_bytes(&MODULE));
        assert_eq!(SHELF.files().len(), 2, "one for each system");
    }

    #[test]
    #[cfg(any(
        target_os = "linux",
        target_os = "macos",
        all(windows, target_arch = "x86_64")
    ))]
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
        // Linux's cores have numbers, and one there is not is as strong as
        // any. A Mac's sample has the kind of its core: the level's number.
        #[cfg(target_os = "linux")]
        assert_eq!(capacity(u16::MAX), 1024, "a core there is not");
        #[cfg(target_os = "macos")]
        assert!(second.core < 2, "kind {}", second.core);
        // Windows' cores have numbers too, and the one a sample names is
        // one the system lists with a class.
        #[cfg(windows)]
        {
            let cores = classes::here();
            let (group, number) = (second.core / 64, second.core % 64);
            let listed = |of: &classes::Core| of.group == group && of.mask >> number & 1 == 1;
            assert!(cores.iter().any(listed), "core {}: {cores:?}", second.core);
            assert_eq!(capacity(u16::MAX), 1024, "a core there is not");
        }
        // Waiting takes none.
        let before = sample(1).expect("a clock").nanos;
        std::thread::sleep(Duration::from_millis(30));
        let _ = before;
    }

    #[test]
    fn a_macs_core_is_of_the_level_its_number_lies_in() {
        use kinds::{kind_of, number_of};
        // One level, as an Intel Mac and a virtual machine have: whichever
        // core it is, and where the system gives no number too.
        for core in [None, Some(0), Some(7), Some(usize::MAX)] {
            assert_eq!(kind_of(core, &[8]), Some(0), "{core:?}");
        }
        // Two levels, made up: eight cores of level 0 and four of level 1.
        // The last level's cores have the first numbers.
        let levels = [8, 4];
        for (core, kind) in [
            (0, Some(1)),
            (3, Some(1)),
            (4, Some(0)),
            (11, Some(0)),
            (12, None),
            (usize::MAX, None),
        ] {
            assert_eq!(kind_of(Some(core), &levels), kind, "core {core}");
        }
        // Two cores of the first and ten of the last.
        assert_eq!(kind_of(Some(9), &[2, 10]), Some(1));
        assert_eq!(kind_of(Some(10), &[2, 10]), Some(0));
        assert_eq!(kind_of(Some(12), &[2, 10]), None);
        // No number, no levels, or more levels than two: no kind, and the
        // run is no sample.
        assert_eq!(kind_of(None, &levels), None);
        assert_eq!(kind_of(Some(0), &[]), None);
        assert_eq!(kind_of(Some(0), &[4, 4, 4]), None);
        // What stands for a kind keeps every two apart: none is within an
        // eighth of another, which is what a record takes for one kind.
        let numbers: Vec<u64> = (0..4).map(|kind| u64::from(number_of(kind))).collect();
        assert_eq!(numbers.first(), Some(&1024));
        for pair in numbers.windows(2) {
            assert!(pair[1] > 0 && pair[1] * 8 < pair[0] * 7, "{numbers:?}");
        }
    }

    /// What Windows writes of one core: its class, and a mask and a number
    /// for each group it has processors in. `kind` 0 is a core's record.
    fn windows_says(kind: u32, class: u8, groups: &[(u64, u16)]) -> Vec<u8> {
        let size = 32 + 16 * groups.len();
        let mut said = Vec::with_capacity(size);
        said.extend_from_slice(&kind.to_le_bytes());
        said.extend_from_slice(&(size as u32).to_le_bytes());
        // The flags, the class, twenty bytes kept free, the count.
        said.extend_from_slice(&[1, class]);
        said.extend_from_slice(&[0; 20]);
        said.extend_from_slice(&(groups.len() as u16).to_le_bytes());
        for (mask, group) in groups {
            said.extend_from_slice(&mask.to_le_bytes());
            said.extend_from_slice(&group.to_le_bytes());
            said.extend_from_slice(&[0; 6]);
        }
        said
    }

    #[test]
    fn a_windows_core_has_the_class_the_system_gives_it() {
        use classes::{capacity_of, core_of, read, Core};
        // A machine made up: two cores of class 1 with two processors
        // each, four of class 0 with one each, and one core of class 1 in
        // a second group. A record of another kind lies between them.
        let mut said = Vec::new();
        said.extend(windows_says(0, 1, &[(0b0011, 0)]));
        said.extend(windows_says(0, 1, &[(0b1100, 0)]));
        said.extend(windows_says(2, 9, &[(u64::MAX, 0)]));
        for n in 4..8 {
            said.extend(windows_says(0, 0, &[(1 << n, 0)]));
        }
        said.extend(windows_says(0, 1, &[(0b1, 1)]));
        let cores = read(&said);
        assert_eq!(cores.len(), 7, "{cores:?}");
        let first = Core {
            group: 0,
            mask: 0b0011,
            class: 1,
        };
        assert_eq!(cores[0], first);
        // The higher class is the stronger: 1024, and the lower half of it.
        for (group, number, capacity) in [
            (0, 0, 1024),
            (0, 3, 1024),
            (0, 4, 512),
            (0, 7, 512),
            (1, 0, 1024),
            // A processor nothing is said of.
            (0, 8, 1024),
            (1, 1, 1024),
            (2, 0, 1024),
        ] {
            let core = core_of(group, number).expect("a number");
            assert_eq!(capacity_of(core, &cores), capacity, "{group}:{number}");
        }
        assert_eq!(
            (core_of(1, 63), core_of(1023, 63)),
            (Some(127), Some(65_535))
        );
        assert_eq!(core_of(1024, 0), None, "no such group");
        // Two classes are never one kind to a record, and the order is the
        // system's: a core of the lower class is the weaker.
        let (weak, strong) = (capacity_of(4, &cores), capacity_of(0, &cores));
        assert!(u64::from(weak) * 8 < u64::from(strong) * 7);
        // Cores of one class, and a Windows that says none: all 1024.
        let alike: Vec<u8> = (0..4)
            .flat_map(|n| windows_says(0, 0, &[(1 << n, 0)]))
            .collect();
        assert_eq!(capacity_of(2, &read(&alike)), 1024);
        assert_eq!(capacity_of(2, &read(&[])), 1024);
        // Three classes: each half of the one above.
        let three: Vec<u8> = (0..3u8)
            .flat_map(|n| windows_says(0, n, &[(1 << n, 0)]))
            .collect();
        let three = read(&three);
        let stand: Vec<u32> = (0..3).map(|core| capacity_of(core, &three)).collect();
        assert_eq!(stand, [256, 512, 1024]);
        // What is cut short is read as far as it is whole, and never past
        // its end: a record that says it is longer than what is there, and
        // one that says it is shorter than its own start.
        let whole = windows_says(0, 3, &[(0b1, 0)]);
        for cut in 0..whole.len() {
            assert_eq!(read(&whole[..cut]), [], "{cut} bytes");
        }
        let mut two = whole.clone();
        two.extend_from_slice(&whole[..20]);
        assert_eq!(read(&two).len(), 1);
        let mut short = whole.clone();
        short[4..8].copy_from_slice(&4u32.to_le_bytes());
        assert_eq!(read(&short), []);
        // A core that says more groups than it holds gives those it holds.
        let mut more = whole;
        more[30..32].copy_from_slice(&7u16.to_le_bytes());
        assert_eq!(read(&more).len(), 1);
    }

    #[test]
    fn runs_on_two_kinds_of_a_macs_cores_are_never_held_to_each_other() {
        use kinds::number_of;
        let _home = Home::new();
        let on = |kind: u16, micros: u64| Sample {
            core: kind,
            ..took(micros)
        };
        // The bytecode's runs ended on one kind and the native code's on
        // the other, in a fifth of the time: on Linux, where a capacity
        // says which core does more, that is plainly faster one way
        // round. Here nobody knows which kind does more, so neither way
        // round says anything, and the runs go on to a trial.
        for (bytecode, native) in [(0, 1), (1, 0)] {
            let mut record = Record::new();
            let mut apart = Record::new();
            for record in [&mut record, &mut apart] {
                record.add_before(on(bytecode, 1000));
                record.add_before(on(bytecode, 1010));
            }
            for _ in 0..=crate::pace::CHECKS {
                for (record, kinds) in [(&mut record, Kinds::Ordered), (&mut apart, Kinds::Apart)] {
                    let choice = record.choose(&BUILD, 1000, || true, || true);
                    if choice.timed {
                        let run = on(native, 200);
                        assert_eq!(choice.path, Runs::Native);
                        record.add_among(
                            &choice,
                            (run, None),
                            1000,
                            &|kind| number_of(kind),
                            kinds,
                        );
                    }
                }
            }
            let plain = Stage::Decided(Verdict::Faster);
            let weaker = number_of(native) < number_of(bytecode);
            assert_eq!(record.standing().stage == plain, weaker, "{native}");
            assert_eq!(apart.standing().stage, Stage::Trial, "{native}");
        }
        // Of one kind they are held to each other as on any machine.
        for kind in [0, 1] {
            let mut record = Record::new();
            record.add_before(on(kind, 1000));
            for _ in 0..=crate::pace::CHECKS {
                let choice = record.choose(&BUILD, 1000, || true, || true);
                record.add_among(
                    &choice,
                    (on(kind, 200), None),
                    1000,
                    &|k| number_of(k),
                    Kinds::Apart,
                );
            }
            assert_eq!(
                record.standing().stage,
                Stage::Decided(Verdict::Faster),
                "{kind}"
            );
        }
        // And this build's own rule is the one its system has.
        assert_eq!(KINDS == Kinds::Apart, cfg!(target_os = "macos"));
    }

    #[test]
    fn a_draw_is_either() {
        let drawn: Vec<bool> = (0..200).map(|_| draw()).collect();
        assert!(drawn.contains(&true) && drawn.contains(&false));
    }
}
