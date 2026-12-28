// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Room for scripts that recurse: work that is done on a stack of a size it
//! names.
//!
//! On most systems that is the stack of a thread made for it, while the main
//! thread waits. cig's static builds for Linux have no use for the thread, and
//! it is dear at a start (cig-script#388): the kernel makes it, wakes it and
//! ends it, and mimalloc gives it a heap of its own, in which every size of
//! block begins a piece of memory that the main thread's heap had begun
//! already. There the main thread moves to a new stack itself, and back when
//! the work is done.
//!
//! What differs is what is said where a stack ends. A thread that runs into
//! its end is named on standard error before the process ends by `SIGABRT`.
//! Here it ends by `SIGSEGV`, and nothing is said. Calls and texts that nest too deep
//! are errors before they get there. `==` of two values that nest some two million
//! levels deep would come that far, after the better part of an hour.

/// Do `work` on a stack of `size` bytes, and give back what it says, or
/// `None` where it panicked.
pub fn with_room<F>(size: usize, work: F) -> Option<i32>
where
    F: FnOnce() -> i32 + Send + 'static,
{
    #[cfg(all(
        target_os = "linux",
        target_env = "musl",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    return moved::with_room(size, work);
    #[cfg(not(all(
        target_os = "linux",
        target_env = "musl",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )))]
    std::thread::Builder::new()
        .name("cig".into())
        .stack_size(size)
        .spawn(work)
        .expect("could not start the interpreter thread")
        .join()
        .ok()
}

/// A thread that moves to another stack. (Built for the other Linux targets
/// for its tests.)
#[cfg(all(
    target_os = "linux",
    any(target_env = "musl", test),
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod moved {
    use std::panic::{catch_unwind, AssertUnwindSafe};

    /// What lies below the stack and can't be touched: the largest page any
    /// machine has here.
    const GUARD: usize = 64 << 10;
    /// What lies above it and is zero. Whoever walks the stack to its end (a
    /// crash report does) reads the caller of the work from there: none.
    const END: usize = 4 << 10;
    /// What a start uses of the stack, asked for in one call. A page fault for
    /// each page otherwise.
    const FIRST: usize = 32 << 10;
    /// `MADV_POPULATE_WRITE`, Linux 5.14 and later. A kernel that does not
    /// know it says so, and the pages come in as they are touched.
    const POPULATE_WRITE: libc::c_int = 23;

    /// The work, and then what it said or what it panicked with.
    struct Call<F> {
        work: Option<F>,
        said: Option<std::thread::Result<i32>>,
    }

    /// Where the work begins on the new stack. No panic leaves it.
    extern "C" fn begin<F: FnOnce() -> i32>(call: *mut Call<F>) {
        // SAFETY: `with_room`'s own, which it does not touch until this is back.
        let call = unsafe { &mut *call };
        if let Some(work) = call.work.take() {
            call.said = Some(catch_unwind(AssertUnwindSafe(work)));
        }
    }

    pub fn with_room<F: FnOnce() -> i32>(size: usize, work: F) -> Option<i32> {
        let whole = GUARD + size + END;
        // SAFETY: memory of this function's own, which nothing else knows of. Its
        // lowest part is taken away again before anything uses it.
        let stack = unsafe {
            let at = libc::mmap(
                std::ptr::null_mut(),
                whole,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE | libc::MAP_STACK,
                -1,
                0,
            );
            assert!(
                at != libc::MAP_FAILED && libc::mprotect(at, GUARD, libc::PROT_NONE) == 0,
                "could not make the interpreter's stack: {}",
                std::io::Error::last_os_error()
            );
            at.cast::<u8>()
        };
        let mut call = Call {
            work: Some(work),
            said: None,
        };
        // SAFETY: the top lies inside the mapping, at a multiple of 16 as a
        // call needs it (a page's start less a page). `begin` returns, since no
        // panic leaves it, and the stack is put back as it was. The register
        // that keeps it is one that a called function leaves alone.
        unsafe {
            let top = stack.add(GUARD + size);
            libc::madvise(top.sub(FIRST).cast(), FIRST, POPULATE_WRITE);
            let begin: extern "C" fn(*mut Call<F>) = begin::<F>;
            #[cfg(target_arch = "x86_64")]
            core::arch::asm!(
                "mov r12, rsp",
                "mov rsp, {top}",
                "call {begin}",
                "mov rsp, r12",
                top = in(reg) top,
                begin = in(reg) begin,
                in("rdi") &raw mut call,
                out("r12") _,
                clobber_abi("C"),
            );
            #[cfg(target_arch = "aarch64")]
            core::arch::asm!(
                "mov x20, sp",
                "mov sp, {top}",
                "blr {begin}",
                "mov sp, x20",
                top = in(reg) top,
                begin = in(reg) begin,
                in("x0") &raw mut call,
                out("x20") _,
                clobber_abi("C"),
            );
            libc::munmap(stack.cast(), whole);
        }
        call.said?.ok()
    }
}

#[cfg(all(
    test,
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod tests {
    use super::moved::with_room;

    /// Calls itself until `most` bytes of the stack lie between `top` and here, and says
    /// how many calls that took. A frame has a kilobyte at the least, and up to three in
    /// a build that isn't optimized.
    #[inline(never)]
    fn deep(top: usize, most: usize) -> u32 {
        let frame = std::hint::black_box([1_u32; 256]);
        match top - &raw const frame as usize >= most {
            true => frame[0],
            false => deep(top, most) + frame[255],
        }
    }

    #[test]
    fn work_on_a_stack_of_its_own_says_what_it_says() {
        let here = std::hint::black_box(0u8);
        let mut there = 0;
        let said = with_room(1 << 20, || {
            let inside = std::hint::black_box(0u8);
            there = &raw const inside as usize;
            41 + i32::from(inside)
        });
        assert_eq!(said, Some(41));
        assert!(there.abs_diff(&raw const here as usize) > 64 << 10);
        // Twice, and one inside another.
        assert_eq!(
            with_room(1 << 20, || with_room(1 << 20, || 7).unwrap_or(0) + 1),
            Some(8)
        );
    }

    #[test]
    fn the_whole_of_a_stack_of_its_own_can_be_used() {
        // All but one of the interpreter's 256 MB, where a thread of the tests has 2.
        let said = with_room(256 << 20, || {
            let top = std::hint::black_box(0u8);
            deep(&raw const top as usize, 255 << 20) as i32
        });
        assert!(said.is_some_and(|calls| calls > 50_000), "{said:?}");
    }

    #[test]
    fn a_panic_on_a_stack_of_its_own_stops_there() {
        let hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let said = with_room(1 << 20, || panic!("on the other stack"));
        std::panic::set_hook(hook);
        assert_eq!(said, None);
        assert_eq!(with_room(1 << 20, || 3), Some(3));
    }

    /// The crash report of a panic there names what was called: whoever walks
    /// the stack finds its end, and not what lies beside it.
    #[test]
    fn a_stack_of_its_own_can_be_walked_to_its_end() {
        #[inline(never)]
        fn walked_from_here() -> String {
            std::backtrace::Backtrace::force_capture().to_string()
        }
        let mut text = String::new();
        assert_eq!(
            with_room(1 << 20, || {
                text = walked_from_here();
                0
            }),
            Some(0)
        );
        assert!(text.contains("walked_from_here"), "{text}");
        assert!(text.lines().count() < 200, "{text}");
    }
}
