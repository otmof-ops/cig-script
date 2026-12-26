// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! What a system's clocks say of a process's and a thread's own work: the
//! questions to answer before cig times a script's runs (decision 0012)
//! and has a run try its functions (decision 0017) on macOS and Windows,
//! as it does on Linux (#349; decision 0024, "What stays off").
//!
//! `cargo run --release -p cig-native --example clock_probe` prints a
//! line a question: what was asked, what happened, and what was expected.
//! It decides nothing and its exit status is 0 whatever the answers are.
//!
//! Linux's lines are the ones cig goes by today, for the others to be
//! held to. The questions:
//!
//! 1. **How fine each clock is:** read a thousand times in a row, and
//!    again for twenty milliseconds of work: the smallest step, how many
//!    readings differ, and what a reading costs.
//! 2. **What each clock says over 1, 5 and 50 ms of work** by the wall
//!    clock, on one thread.
//! 3. **Whether a thread's clock stands still while the thread sleeps:**
//!    the same work twice, once with a sleep in the middle.
//! 4. **Which core the work was on,** at its start and its end.
//! 5. **Apple silicon:** the same work on a thread the system puts on a
//!    performance core and on one it puts on an efficiency core.
//! 6. **Windows:** the cycle counter over a known loop beside the
//!    thread's times, and the counter's rate by measurement and by the
//!    processor's own word.
//!
//! It is no part of `cig`. The declarations of the systems' functions it
//! needs are its own.

fn main() {
    probe::main();
}

mod probe {
    use std::hint::black_box;
    use std::time::{Duration, Instant};

    fn line(id: &str, asked: &str, happened: &str, expected: &str) {
        println!("{id} | asked: {asked} | happened: {happened} | expected: {expected}");
    }

    /// A count with a comma between each three digits.
    fn grouped(n: u64) -> String {
        let digits = n.to_string();
        let mut out = String::new();
        for (at, digit) in digits.chars().enumerate() {
            if at > 0 && (digits.len() - at) % 3 == 0 {
                out.push(',');
            }
            out.push(digit);
        }
        out
    }

    /// A clock of the system: a word for its line, what it is, the unit
    /// it counts in, and one reading (`None` where the call failed).
    pub(super) struct Clock {
        pub(super) id: &'static str,
        pub(super) what: &'static str,
        pub(super) unit: &'static str,
        pub(super) read: fn() -> Option<u64>,
    }

    /// One turn of work nothing can take out: a multiply and a rotate
    /// of a value the optimizer is told nothing about.
    #[inline(never)]
    fn turns(n: u64, seed: u64) -> u64 {
        let mut x = black_box(seed) | 1;
        for i in 0..n {
            x = x
                .wrapping_mul(6_364_136_223_846_793_005)
                .rotate_left(17)
                .wrapping_add(i);
        }
        black_box(x)
    }

    /// Work until `long` has passed by the wall clock: the turns done.
    fn work_for(long: Duration) -> u64 {
        const A_BITE: u64 = 2_000;
        let (start, mut done, mut x) = (Instant::now(), 0u64, 1u64);
        while start.elapsed() < long {
            x = turns(A_BITE, x);
            done += A_BITE;
        }
        black_box(x);
        done
    }

    /// Question 1.
    fn fineness(clock: &Clock) {
        const READINGS: usize = 1_000;
        let mut seen = Vec::with_capacity(READINGS);
        let start = Instant::now();
        for _ in 0..READINGS {
            seen.push((clock.read)());
        }
        let cost = start.elapsed().as_nanos() / READINGS as u128;
        let Some(seen) = seen.into_iter().collect::<Option<Vec<u64>>>() else {
            line(
                &format!("fine-{}", clock.id),
                &format!("{}, read {READINGS} times in a row", clock.what),
                "the call failed",
                "a reading",
            );
            return;
        };
        let steps = |seen: &[u64]| {
            let mut steps: Vec<u64> = seen.windows(2).map(|w| w[1].wrapping_sub(w[0])).collect();
            let back = steps.iter().filter(|s| **s > u64::MAX / 2).count();
            steps.retain(|s| *s != 0 && *s <= u64::MAX / 2);
            let differ = steps.len() + 1;
            (steps.into_iter().min(), differ, back)
        };
        let (least, differ, back) = steps(&seen);
        // And over work: a clock that moves at a tick shows its tick here.
        let mut over = Vec::new();
        let start = Instant::now();
        let mut x = 1u64;
        while start.elapsed() < Duration::from_millis(20) {
            x = turns(500, x);
            over.extend((clock.read)());
        }
        black_box(x);
        let (least_over, differ_over, back_over) = steps(&over);
        let said = |least: Option<u64>| match least {
            Some(step) => format!("{} {}", grouped(step), clock.unit),
            None => "none: it never moved".to_string(),
        };
        line(
            &format!("fine-{}", clock.id),
            &format!(
                "{}, read {READINGS} times in a row, and then through 20 ms of work",
                clock.what
            ),
            &format!(
                "in a row: smallest step {}, {differ} readings differ, {back} went back, {cost} ns a reading; through 20 ms of work: smallest step {}, {differ_over} of {} readings differ, {back_over} went back",
                said(least),
                said(least_over),
                over.len()
            ),
            "Linux and macOS: steps of nanoseconds, most readings differ; Windows: times that move at the clock's interrupt (15.6 ms), cycles that move at every reading",
        );
    }

    /// Question 2.
    fn over_work(clocks: &[Clock]) {
        for ms in [1u64, 5, 50] {
            let before: Vec<Option<u64>> = clocks.iter().map(|c| (c.read)()).collect();
            let start = Instant::now();
            let done = work_for(Duration::from_millis(ms));
            let wall = start.elapsed().as_nanos();
            let said: Vec<String> = clocks
                .iter()
                .zip(before)
                .map(|(clock, before)| match (before, (clock.read)()) {
                    (Some(a), Some(b)) => {
                        format!(
                            "{}: {} {}",
                            clock.id,
                            grouped(b.wrapping_sub(a)),
                            clock.unit
                        )
                    }
                    _ => format!("{}: the call failed", clock.id),
                })
                .collect();
            line(
                &format!("work-{ms}ms"),
                &format!("each clock over {ms} ms of work on one thread, by the wall clock"),
                &format!(
                    "{} turns in {} ns by the wall clock; {}",
                    grouped(done),
                    grouped(wall as u64),
                    said.join("; ")
                ),
                "a thread's and a process's processor time within a few per cent of the wall clock's where nothing else ran; a tick-driven time 0 or a whole tick",
            );
        }
    }

    /// Question 3.
    fn through_a_sleep(clocks: &[Clock]) {
        // The turns 5 ms take, done twice: once whole, once with 20 ms
        // of sleep in the middle.
        let n = work_for(Duration::from_millis(5));
        let half = n / 2;
        let over = |sleeps: bool| -> (u128, Vec<Option<u64>>) {
            let before: Vec<Option<u64>> = clocks.iter().map(|c| (c.read)()).collect();
            let start = Instant::now();
            black_box(turns(half, 3));
            if sleeps {
                std::thread::sleep(Duration::from_millis(20));
            }
            black_box(turns(half, 5));
            let wall = start.elapsed().as_nanos();
            let after = clocks
                .iter()
                .zip(before)
                .map(|(c, before)| Some((c.read)()?.wrapping_sub(before?)));
            (wall, after.collect())
        };
        let (wall_plain, plain) = over(false);
        let (wall_slept, slept) = over(true);
        let said: Vec<String> = clocks
            .iter()
            .zip(plain.iter().zip(&slept))
            .map(|(clock, pair)| match pair {
                (Some(plain), Some(slept)) => format!(
                    "{}: {} and with the sleep {} {}",
                    clock.id,
                    grouped(*plain),
                    grouped(*slept),
                    clock.unit
                ),
                _ => format!("{}: the call failed", clock.id),
            })
            .collect();
        line(
            "sleep",
            &format!(
                "{} turns twice, the second time with 20 ms of sleep in the middle",
                grouped(half * 2)
            ),
            &format!(
                "by the wall clock {} ns and {} ns; {}",
                grouped(wall_plain as u64),
                grouped(wall_slept as u64),
                said.join("; ")
            ),
            "a thread's processor time and its cycles the same both times; the wall clock 20 ms more",
        );
    }

    /// Question 4.
    fn the_core() {
        let before = sys::core();
        let done = work_for(Duration::from_millis(100));
        let after = sys::core();
        let said = |core: Option<u64>| core.map_or("not said".to_string(), |c| c.to_string());
        let cores = std::thread::available_parallelism().map_or(0, |n| n.get());
        line(
            "core",
            "the core this thread is on, before and after 100 ms of work",
            &format!(
                "before: {}, after: {}, of {cores} this process may use ({} turns); {}",
                said(before),
                said(after),
                grouped(done),
                sys::about_cores()
            ),
            "a number both times; whether a short run changes its core is what is asked",
        );
    }

    pub(super) fn main() {
        println!(
            "clock-probe: {} on {}",
            std::env::consts::OS,
            std::env::consts::ARCH
        );
        let clocks = sys::clocks();
        for clock in &clocks {
            fineness(clock);
        }
        over_work(&clocks);
        through_a_sleep(&clocks);
        the_core();
        sys::its_own(&clocks, line, grouped, turns, work_for);
        println!("clock-probe: done");
    }

    type Line = fn(&str, &str, &str, &str);
    type Grouped = fn(u64) -> String;
    type Turns = fn(u64, u64) -> u64;
    type WorkFor = fn(Duration) -> u64;

    // ----- Linux and macOS ----------------------------------------------

    #[cfg(all(
        any(target_os = "linux", target_os = "macos"),
        target_pointer_width = "64"
    ))]
    mod unix {
        /// `struct timespec` where a `time_t` and a `long` are 64 bits.
        #[repr(C)]
        pub(super) struct Timespec {
            pub(super) sec: i64,
            pub(super) nsec: i64,
        }

        unsafe extern "C" {
            pub(super) fn clock_gettime(clock: i32, time: *mut Timespec) -> i32;
        }

        /// A clock's reading in nanoseconds.
        pub(super) fn nanos(clock: i32) -> Option<u64> {
            let mut time = Timespec { sec: 0, nsec: 0 };
            // SAFETY: the call writes one structure, which lives on this
            // stack through it, or says that it did not.
            if unsafe { clock_gettime(clock, &mut time) } != 0 {
                return None;
            }
            let secs = u64::try_from(time.sec).ok()?;
            secs.checked_mul(1_000_000_000)?
                .checked_add(u64::try_from(time.nsec).ok()?)
        }
    }

    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    mod sys {
        use super::unix::nanos;
        use super::{Clock, Grouped, Line, Turns, WorkFor};

        const MONOTONIC: i32 = 1;
        const PROCESS: i32 = 2;
        const THREAD: i32 = 3;

        unsafe extern "C" {
            fn sched_getcpu() -> i32;
        }

        pub(super) fn clocks() -> Vec<Clock> {
            vec![
                Clock {
                    id: "process",
                    what: "the process's processor time (CLOCK_PROCESS_CPUTIME_ID), which decision 0012 reads",
                    unit: "ns",
                    read: || nanos(PROCESS),
                },
                Clock {
                    id: "thread",
                    what: "this thread's processor time (CLOCK_THREAD_CPUTIME_ID), which decision 0017 reads",
                    unit: "ns",
                    read: || nanos(THREAD),
                },
                Clock {
                    id: "monotonic",
                    what: "the monotonic clock (CLOCK_MONOTONIC)",
                    unit: "ns",
                    read: || nanos(MONOTONIC),
                },
            ]
        }

        pub(super) fn core() -> Option<u64> {
            // SAFETY: the call takes nothing and gives a number or -1.
            u64::try_from(unsafe { sched_getcpu() }).ok()
        }

        /// What the kernel says a core gets done beside the strongest,
        /// which is what cig weighs a sample by.
        pub(super) fn about_cores() -> String {
            let said = |core: u64| {
                let file = format!("/sys/devices/system/cpu/cpu{core}/cpu_capacity");
                std::fs::read_to_string(file)
                    .ok()
                    .map(|s| s.trim().to_string())
            };
            match core().and_then(said) {
                Some(capacity) => {
                    format!("the kernel gives this core a capacity of {capacity} of 1024")
                }
                None => "the kernel gives no capacity for a core: they are of one kind".to_string(),
            }
        }

        pub(super) fn its_own(_: &[Clock], _: Line, _: Grouped, _: Turns, _: WorkFor) {}
    }

    #[cfg(all(target_os = "macos", target_pointer_width = "64"))]
    mod sys {
        use super::unix::nanos;
        use super::{Clock, Grouped, Line, Turns, WorkFor};
        use std::time::{Duration, Instant};

        const MONOTONIC: i32 = 6;
        const UPTIME_RAW: i32 = 8;
        const PROCESS: i32 = 12;
        const THREAD: i32 = 16;
        /// `QOS_CLASS_USER_INTERACTIVE` and `QOS_CLASS_BACKGROUND`.
        const INTERACTIVE: u32 = 0x21;
        const BACKGROUND: u32 = 0x09;

        unsafe extern "C" {
            fn dlsym(
                handle: *mut core::ffi::c_void,
                name: *const core::ffi::c_char,
            ) -> *mut core::ffi::c_void;
            fn sysctlbyname(
                name: *const core::ffi::c_char,
                old: *mut core::ffi::c_void,
                old_len: *mut usize,
                new: *mut core::ffi::c_void,
                new_len: usize,
            ) -> i32;
            fn pthread_set_qos_class_self_np(class: u32, relative: i32) -> i32;
        }

        pub(super) fn clocks() -> Vec<Clock> {
            vec![
                Clock {
                    id: "process",
                    what: "the process's processor time (CLOCK_PROCESS_CPUTIME_ID)",
                    unit: "ns",
                    read: || nanos(PROCESS),
                },
                Clock {
                    id: "thread",
                    what: "this thread's processor time (CLOCK_THREAD_CPUTIME_ID)",
                    unit: "ns",
                    read: || nanos(THREAD),
                },
                Clock {
                    id: "monotonic",
                    what: "the monotonic clock (CLOCK_MONOTONIC)",
                    unit: "ns",
                    read: || nanos(MONOTONIC),
                },
                Clock {
                    id: "uptime-raw",
                    what: "the clock that neither sleeps nor is adjusted (CLOCK_UPTIME_RAW)",
                    unit: "ns",
                    read: || nanos(UPTIME_RAW),
                },
            ]
        }

        /// `pthread_cpu_number_np`, which macOS has from 11 on: looked up
        /// by name, so that the probe starts on a system without it.
        pub(super) fn core() -> Option<u64> {
            // "system" is the C convention on this system: the crate's
            // own convention is written in one place, and this is not it.
            type CpuNumber = unsafe extern "system" fn(*mut usize) -> i32;
            /// `RTLD_DEFAULT`.
            const EVERYWHERE: isize = -2;
            // SAFETY: looks a name up among the libraries this process has
            // loaded; the name ends in a NUL byte.
            let found = unsafe { dlsym(EVERYWHERE as *mut _, c"pthread_cpu_number_np".as_ptr()) };
            if found.is_null() {
                return None;
            }
            // SAFETY: the system's function of that name has this type.
            let cpu_number: CpuNumber = unsafe { core::mem::transmute(found) };
            let mut core = 0usize;
            // SAFETY: the call writes one number, which lives on this stack
            // through it, or says that it did not.
            (unsafe { cpu_number(&mut core) } == 0).then_some(core as u64)
        }

        /// A number the system keeps under `name`, where it keeps one.
        fn kept(name: &core::ffi::CStr) -> Option<u64> {
            let mut value = 0u64;
            let mut len = core::mem::size_of::<u64>();
            // SAFETY: the call writes at most `len` bytes of `value`, both
            // of which live on this stack through it, and reads a name
            // that ends in a NUL byte.
            let read = unsafe {
                sysctlbyname(
                    name.as_ptr(),
                    (&mut value as *mut u64).cast(),
                    &mut len,
                    core::ptr::null_mut(),
                    0,
                )
            };
            (read == 0).then_some(value)
        }

        pub(super) fn about_cores() -> String {
            let said = |n: Option<u64>| n.map_or("not said".to_string(), |n| n.to_string());
            format!(
                "kinds of core (hw.nperflevels): {}; of the first kind {} (hw.perflevel0.logicalcpu), of the second {} (hw.perflevel1.logicalcpu)",
                said(kept(c"hw.nperflevels")),
                said(kept(c"hw.perflevel0.logicalcpu")),
                said(kept(c"hw.perflevel1.logicalcpu"))
            )
        }

        /// Question 5: the same work on a thread of the class the system
        /// keeps for what a person waits for, and on one of the class it
        /// keeps for what nobody waits for.
        pub(super) fn its_own(
            _: &[Clock],
            line: Line,
            grouped: Grouped,
            turns: Turns,
            work_for: WorkFor,
        ) {
            /// What a thread of one class made of the work: what setting
            /// the class answered, the core before and after, the
            /// thread's own time, and the wall clock's.
            type OnAClass = (i32, Option<u64>, Option<u64>, Option<u64>, u64);
            let n = work_for(Duration::from_millis(50));
            let on = |class: u32| {
                std::thread::spawn(move || {
                    // SAFETY: the call sets this thread's own class.
                    let set = unsafe { pthread_set_qos_class_self_np(class, 0) };
                    // A moment for the system to move the thread.
                    std::thread::sleep(Duration::from_millis(20));
                    let (core_before, before, start) = (core(), nanos(THREAD), Instant::now());
                    std::hint::black_box(turns(n, 7));
                    let wall = start.elapsed().as_nanos() as u64;
                    let took = nanos(THREAD)
                        .zip(before)
                        .map(|(after, before)| after - before);
                    (set, core_before, core(), took, wall)
                })
                .join()
                .ok()
            };
            let said = |what: &str, ran: Option<OnAClass>| match ran {
                Some((set, from, to, took, wall)) => format!(
                    "{what}: set {}, core {} then {}, thread time {} ns, wall {} ns",
                    if set == 0 {
                        "yes".to_string()
                    } else {
                        format!("no ({set})")
                    },
                    from.map_or("?".to_string(), |c| c.to_string()),
                    to.map_or("?".to_string(), |c| c.to_string()),
                    took.map_or("?".to_string(), grouped),
                    grouped(wall)
                ),
                None => format!("{what}: the thread ended badly"),
            };
            line(
                "mac-kinds-of-core",
                &format!(
                    "{} turns on a thread of the user-interactive class, and the same on one of the background class",
                    grouped(n)
                ),
                &format!(
                    "{}; {}",
                    said("user-interactive", on(INTERACTIVE)),
                    said("background", on(BACKGROUND))
                ),
                "Apple silicon: the background thread on an efficiency core, with more thread time for the same turns: the ratio is what a sample would have to be weighed by; Intel: the same time",
            );
        }
    }

    // ----- Windows ---------------------------------------------------------

    #[cfg(all(windows, target_pointer_width = "64"))]
    mod sys {
        use super::{Clock, Grouped, Line, Turns, WorkFor};
        use std::time::{Duration, Instant};

        type Handle = *mut core::ffi::c_void;

        /// `FILETIME`: a count of 100 nanoseconds in two halves.
        #[repr(C)]
        #[derive(Clone, Copy, Default)]
        struct FileTime {
            low: u32,
            high: u32,
        }

        impl FileTime {
            fn count(self) -> u64 {
                u64::from(self.high) << 32 | u64::from(self.low)
            }
        }

        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentProcess() -> Handle;
            fn GetCurrentThread() -> Handle;
            fn GetProcessTimes(
                process: Handle,
                created: *mut FileTime,
                exited: *mut FileTime,
                kernel: *mut FileTime,
                user: *mut FileTime,
            ) -> i32;
            fn GetThreadTimes(
                thread: Handle,
                created: *mut FileTime,
                exited: *mut FileTime,
                kernel: *mut FileTime,
                user: *mut FileTime,
            ) -> i32;
            fn QueryProcessCycleTime(process: Handle, cycles: *mut u64) -> i32;
            fn QueryThreadCycleTime(thread: Handle, cycles: *mut u64) -> i32;
            fn GetCurrentProcessorNumber() -> u32;
            fn QueryPerformanceFrequency(frequency: *mut i64) -> i32;
        }

        /// Kernel and user time together, in units of 100 ns.
        fn times(of_thread: bool) -> Option<u64> {
            let mut t = [FileTime::default(); 4];
            let [created, exited, kernel, user] = &mut t;
            // SAFETY: each call writes four structures, which live on this
            // stack through it, for this process's or this thread's own
            // handle, or says that it did not.
            let read = unsafe {
                match of_thread {
                    true => GetThreadTimes(GetCurrentThread(), created, exited, kernel, user),
                    false => GetProcessTimes(GetCurrentProcess(), created, exited, kernel, user),
                }
            };
            (read != 0).then(|| t[2].count() + t[3].count())
        }

        fn cycles(of_thread: bool) -> Option<u64> {
            let mut cycles = 0u64;
            // SAFETY: each call writes one number, which lives on this
            // stack through it, for this process's or this thread's own
            // handle, or says that it did not.
            let read = unsafe {
                match of_thread {
                    true => QueryThreadCycleTime(GetCurrentThread(), &mut cycles),
                    false => QueryProcessCycleTime(GetCurrentProcess(), &mut cycles),
                }
            };
            (read != 0).then_some(cycles)
        }

        pub(super) fn clocks() -> Vec<Clock> {
            vec![
                Clock {
                    id: "process-times",
                    what: "the process's kernel and user time (GetProcessTimes)",
                    unit: "x 100 ns",
                    read: || times(false),
                },
                Clock {
                    id: "thread-times",
                    what: "this thread's kernel and user time (GetThreadTimes)",
                    unit: "x 100 ns",
                    read: || times(true),
                },
                Clock {
                    id: "process-cycles",
                    what: "the process's cycles (QueryProcessCycleTime)",
                    unit: "cycles",
                    read: || cycles(false),
                },
                Clock {
                    id: "thread-cycles",
                    what: "this thread's cycles (QueryThreadCycleTime)",
                    unit: "cycles",
                    read: || cycles(true),
                },
            ]
        }

        pub(super) fn core() -> Option<u64> {
            // SAFETY: the call takes nothing and gives a number.
            Some(u64::from(unsafe { GetCurrentProcessorNumber() }))
        }

        pub(super) fn about_cores() -> String {
            let mut frequency = 0i64;
            // SAFETY: the call writes one number, which lives on this
            // stack through it.
            let read = unsafe { QueryPerformanceFrequency(&mut frequency) };
            match read {
                0 => "the performance counter's rate is not said".to_string(),
                _ => format!("the performance counter counts {frequency} a second"),
            }
        }

        /// What the processor says of its own counter, on x86-64: whether
        /// it runs at one rate whatever the core does (leaf 0x8000_0007,
        /// bit 8 of `edx`), and the rate where it says one (leaf 0x15, or
        /// the base frequency of leaf 0x16).
        #[cfg(target_arch = "x86_64")]
        fn the_processors_word() -> String {
            use core::arch::x86_64::__cpuid;
            #[allow(unused_unsafe)]
            // SAFETY: `cpuid` is an instruction every x86-64 processor has.
            let (most, most_extended) = unsafe { (__cpuid(0).eax, __cpuid(0x8000_0000).eax) };
            let leaf = |leaf: u32, most: u32| {
                #[allow(unused_unsafe)]
                // SAFETY: as above, for a leaf the processor says it has.
                (leaf <= most).then(|| unsafe { __cpuid(leaf) })
            };
            let invariant = leaf(0x8000_0007, most_extended).map(|r| r.edx & (1 << 8) != 0);
            let by_crystal = leaf(0x15, most).and_then(|r| {
                (r.eax != 0 && r.ebx != 0 && r.ecx != 0)
                    .then(|| u64::from(r.ecx) * u64::from(r.ebx) / u64::from(r.eax))
            });
            let base_mhz = leaf(0x16, most)
                .map(|r| r.eax & 0xFFFF)
                .filter(|mhz| *mhz != 0);
            format!(
                "the counter runs at one rate: {}; its rate by leaf 0x15: {}; the base frequency by leaf 0x16: {}",
                invariant.map_or("not said".to_string(), |yes| yes.to_string()),
                by_crystal.map_or("not said".to_string(), |hz| format!("{hz} Hz")),
                base_mhz.map_or("not said".to_string(), |mhz| format!("{mhz} MHz"))
            )
        }

        #[cfg(not(target_arch = "x86_64"))]
        fn the_processors_word() -> String {
            "this processor has no `cpuid`: its counter's rate is asked of the system".to_string()
        }

        /// Question 6: a known loop three times, each four times the one
        /// before: this thread's cycles, its times, and the wall clock.
        pub(super) fn its_own(
            _: &[Clock],
            line: Line,
            grouped: Grouped,
            turns: Turns,
            work_for: WorkFor,
        ) {
            let n = work_for(Duration::from_millis(2));
            let mut rates = Vec::new();
            for (nth, times_n) in [1u64, 4, 16].into_iter().enumerate() {
                let (c0, t0, start) = (cycles(true), times(true), Instant::now());
                std::hint::black_box(turns(n * times_n, 11));
                let wall = start.elapsed().as_nanos() as u64;
                let took = cycles(true).zip(c0).map(|(after, before)| after - before);
                let ticks = times(true).zip(t0).map(|(after, before)| after - before);
                if let (Some(took), true) = (took, wall > 0) {
                    rates.push(took as f64 / wall as f64);
                }
                line(
                    &format!("win-cycles-{}", nth + 1),
                    &format!(
                        "{} turns on this thread: its cycles (QueryThreadCycleTime) beside its times (GetThreadTimes) and the wall clock",
                        grouped(n * times_n)
                    ),
                    &format!(
                        "cycles {}, thread times {} x 100 ns, wall {} ns",
                        took.map_or("?".to_string(), grouped),
                        ticks.map_or("?".to_string(), grouped),
                        grouped(wall)
                    ),
                    "cycles that grow fourfold with the work; thread times 0 or whole ticks of 156,250",
                );
            }
            let rate = |r: &f64| format!("{r:.4}");
            line(
                "win-cycle-rate",
                "the cycle counter's rate: cycles a nanosecond of the wall clock in each of the three loops, and the processor's own word",
                &format!(
                    "{} cycles a nanosecond; {}",
                    rates.iter().map(rate).collect::<Vec<_>>().join(", "),
                    the_processors_word()
                ),
                "the same rate in all three, and the processor's rate where it says one: then cycles are a time",
            );
        }
    }

    /// No clock is asked on any other target.
    #[cfg(not(all(
        target_pointer_width = "64",
        any(target_os = "linux", target_os = "macos", windows)
    )))]
    mod sys {
        use super::{Clock, Grouped, Line, Turns, WorkFor};

        pub(super) fn clocks() -> Vec<Clock> {
            Vec::new()
        }

        pub(super) fn core() -> Option<u64> {
            None
        }

        pub(super) fn about_cores() -> String {
            "nothing is asked on this target".to_string()
        }

        pub(super) fn its_own(_: &[Clock], _: Line, _: Grouped, _: Turns, _: WorkFor) {}
    }
}
