// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2
//! A program for the test of `scripts/pack_cold.py` (`scripts/test-release-scripts.py`): its cold
//! functions lie in the section `.text.seldom`, six to a block of 64 KB, and its first argument says who
//! comes there, and what the system lets it do. It says how the steps add up. Nothing but a word
//! on other targets than the static builds on Linux.

#[cfg(not(all(target_os = "linux", target_env = "musl", target_pointer_width = "64")))]
fn main() {
    println!("nothing is packed here");
}

#[cfg(all(target_os = "linux", target_env = "musl", target_pointer_width = "64"))]
cig_cold::take!();

#[cfg(all(target_os = "linux", target_env = "musl", target_pointer_width = "64"))]
fn main() {
    steps::main()
}

#[cfg(all(target_os = "linux", target_env = "musl", target_pointer_width = "64"))]
mod steps {
    use std::hint::black_box;

    /// Twenty functions of ten kilobytes each, which add a number of their own: most of each is
    /// never run, as in a cold function.
    macro_rules! seldom {
        ($($name:ident $number:literal),*) => {
            $(
                #[link_section = ".text.seldom"]
                #[inline(never)]
                fn $name(to: u64) -> u64 {
                    if black_box(to) == u64::MAX {
                        // SAFETY: nobody comes here, and there is nothing in it to come to.
                        unsafe { core::arch::asm!(".fill 2560, 4, {n}", n = const $number) };
                    }
                    black_box(to).wrapping_mul(31).wrapping_add($number)
                }
            )*
            const SELDOM: &[fn(u64) -> u64] = &[$($name),*];
        };
    }
    seldom!(
        a 1, b 2, c 3, d 4, e 5, f 6, g 7, h 8, i 9, j 10, k 11, l 12, m 13, n 14, o 15, p 16, q 17,
        r 18, s 19, t 20
    );

    /// One that panics in there, and is unwound through.
    #[link_section = ".text.seldom"]
    #[inline(never)]
    fn panics(text: String) -> u64 {
        if black_box(text.len()) == 4 {
            panic!("{text} is four long");
        }
        text.len() as u64
    }

    fn all() -> u64 {
        SELDOM.iter().fold(7, |sum, step| step(sum))
    }

    /// How many kilobytes of this program nobody may read, write or run. And nothing of the process
    /// can be written and run.
    fn closed() -> usize {
        let maps = std::fs::read_to_string("/proc/self/maps").expect("the system's list");
        let own = std::env::current_exe().expect("a path");
        let mut closed = 0;
        for line in maps.lines() {
            let mut words = line.split_whitespace();
            let (Some(place), Some(rights)) = (words.next(), words.next()) else {
                continue;
            };
            assert!(!(rights.contains('w') && rights.contains('x')), "{line}");
            if rights.starts_with("---") && line.ends_with(own.to_str().expect("a name")) {
                let ends = place.split('-').map(|end| usize::from_str_radix(end, 16));
                let ends: Vec<usize> = ends.map(|end| end.expect("an address")).collect();
                closed += (ends[1] - ends[0]) / 1024;
            }
        }
        closed
    }

    /// From here on the system refuses `calls` with the error `EPERM`: a number, and the bits of its
    /// third argument that make it refused, or 0 for always.
    fn refused(calls: &[(i64, u32)]) {
        const LOAD: u16 = (libc::BPF_LD | libc::BPF_W | libc::BPF_ABS) as u16;
        const SAME: u16 = (libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K) as u16;
        const HAS: u16 = (libc::BPF_JMP | libc::BPF_JSET | libc::BPF_K) as u16;
        const SAY: u16 = (libc::BPF_RET | libc::BPF_K) as u16;
        let one = |code, jt, jf, k| libc::sock_filter { code, jt, jf, k };
        let mut filter = Vec::new();
        for (call, bits) in calls {
            // The number of the call lies in front, its third argument at byte 32.
            filter.push(one(LOAD, 0, 0, 0));
            filter.push(one(SAME, 0, 3, *call as u32));
            filter.push(one(LOAD, 0, 0, 32));
            filter.push(one(
                HAS,
                0,
                u8::from(*bits != 0),
                if *bits == 0 { u32::MAX } else { *bits },
            ));
            filter.push(one(SAY, 0, 0, libc::SECCOMP_RET_ERRNO | libc::EPERM as u32));
        }
        filter.push(one(SAY, 0, 0, libc::SECCOMP_RET_ALLOW));
        let program = libc::sock_fprog {
            len: filter.len() as u16,
            filter: filter.as_mut_ptr(),
        };
        // SAFETY: a filter for this process, which the system copies.
        let set = unsafe {
            libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0
                && libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER, &program) == 0
        };
        assert!(set, "no filter");
    }

    fn limited(what: i32) {
        let none = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: a limit for this process.
        unsafe { libc::setrlimit(what, &none) };
    }

    pub fn main() {
        let rights = (libc::SYS_mprotect, libc::PROT_EXEC as u32);
        let files = (libc::SYS_memfd_create, 0);
        match std::env::args().nth(1).unwrap_or_default().as_str() {
            "plain" => {}
            // Who comes to one function has the one block that it's in.
            "closed" => {
                let start = closed();
                a(1);
                let one = closed();
                all();
                println!("{start} {one} {}", closed());
            }
            // Twelve threads come to the same blocks in the same moment.
            "threads" => {
                let start = std::sync::Barrier::new(12);
                let sums: Vec<u64> = std::thread::scope(|scope| {
                    let each = || {
                        start.wait();
                        all()
                    };
                    let all: Vec<_> = (0..12).map(|_| scope.spawn(each)).collect();
                    all.into_iter()
                        .map(|one| one.join().expect("it ends"))
                        .collect()
                });
                assert!(sums.iter().all(|sum| *sum == sums[0]), "{sums:?}");
            }
            // A child comes there by itself, and its parent after it.
            "fork" => {
                let mut ended = 0;
                // SAFETY: a child that adds numbers and ends.
                unsafe {
                    match libc::fork() {
                        0 => libc::_exit((all() % 100) as i32),
                        child => libc::waitpid(child, &mut ended, 0),
                    };
                }
                assert_eq!(libc::WEXITSTATUS(ended) as u64, all() % 100);
            }
            "no-rights" => refused(&[rights]),
            "no-files" => refused(&[files]),
            "neither" => refused(&[rights, files]),
            "no-descriptors" => limited(libc::RLIMIT_NOFILE),
            "no-file-size" => limited(libc::RLIMIT_FSIZE),
            // What the unwinder reads comes out too.
            "panic" => {
                let caught = std::panic::catch_unwind(|| panics("four".to_string()));
                let said = caught.expect_err("it panics");
                println!("{}", said.downcast_ref::<String>().expect("a text"));
            }
            // A fault that has nothing to do with any of it ends the process as ever.
            "fault" => {
                // SAFETY: it isn't.
                unsafe { black_box(8 as *mut u8).write_volatile(1) };
            }
            // And one that is about what is packed: nobody may write there, unpacked or not.
            "written" => {
                // SAFETY: it isn't.
                unsafe { black_box(a as *const () as *mut u8).write_volatile(1) };
            }
            other => panic!("nobody knows {other}"),
        }
        println!("{}", all());
    }
}
