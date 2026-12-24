// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

// musl's allocator is slow under an interpreter's allocation pattern; musl
// builds (the released Linux binaries) use mimalloc instead (#146), its first
// megabytes in small pages: `crates/cig-heap`. It is nothing on any other
// target.
#[cfg(not(feature = "bench-stats"))]
cig_heap::take!();

// The first instructions of a static cig on x86-64. It is loaded at an address
// the kernel picks, so the C library's start writes that address into every
// pointer of the program's data before anything else runs: 13,000 of them, on
// every one of the 70 pages the data has. Each page is the file's until it is
// written to, and is copied then, at a page fault each. Asked for beforehand
// they come in with one call. A kernel before 5.14 does not know the request,
// and nothing is lost: the pages come in as they are written.
//
// Nothing of the program can be used here: its pointers are not right yet.
// So it is these instructions alone, which find the data relative to
// themselves, and then the C library's own start with the stack as it was.
//
// (On aarch64 a static program is linked for one address: there is nothing to
// write, and pages asked for would be copied for nothing.)
//
// `build.rs` names it to the linker.
//
// `madvise(the page of __init_array_start, up to _edata, MADV_POPULATE_WRITE)`
#[cfg(all(target_os = "linux", target_env = "musl", target_arch = "x86_64"))]
core::arch::global_asm!(
    ".globl cig_entry",
    ".type cig_entry, @function",
    "cig_entry:",
    "lea rdi, [rip + __init_array_start]",
    "and rdi, -4096",
    "lea rsi, [rip + _edata]",
    "sub rsi, rdi",
    "mov edx, 23",
    "mov eax, 28",
    "syscall",
    "xor edx, edx",
    "jmp _start",
    ".size cig_entry, . - cig_entry",
);

// musl's `memcpy` and `memmove` on x86_64 start slowly on the small sizes cig
// copies most; the static x86_64 build takes both from `crates/cig-copy`
// (cig-script#243, step 0). `build.rs` has the linker wrap the two names for
// this binary.
#[cfg(all(target_arch = "x86_64", target_env = "musl"))]
cig_copy::take!();

// `--features bench-stats` wraps whichever allocator the platform uses in one
// that counts, for `cig bench --stats` (#179). Off in releases.
#[cfg(all(target_env = "musl", feature = "bench-stats"))]
#[global_allocator]
static ALLOCATOR: cigscript::benchstats::Counting<cig_heap::Mimalloc> =
    cigscript::benchstats::Counting(cig_heap::Mimalloc);
#[cfg(feature = "bench-stats")]
cig_heap::head!();
#[cfg(all(not(target_env = "musl"), feature = "bench-stats"))]
#[global_allocator]
static ALLOCATOR: cigscript::benchstats::Counting<std::alloc::System> =
    cigscript::benchstats::Counting(std::alloc::System);

fn main() {
    cigscript::cli::process()
}

#[cfg(all(test, feature = "bench-stats"))]
mod tests {
    use std::alloc::Layout;

    #[test]
    fn the_counting_wrapper_still_counts() {
        use std::alloc::{alloc, alloc_zeroed, dealloc, realloc};
        let counts = || cigscript::benchstats::snapshot().expect("a build that counts");
        // Three allocations of 100, 300 and 64 bytes and two frees, through
        // the process's own allocator. Another thread of the test binary may
        // allocate in the same moment, so the sequence is tried again until
        // it is counted alone.
        let mut seen = Vec::new();
        for _ in 0..50 {
            let before = counts();
            // SAFETY: layouts of sizes that are not zero; each block resized
            // with the layout it was made with and freed once with the
            // layout it then has.
            unsafe {
                let first = Layout::from_size_align(100, 8).expect("a layout");
                let p = alloc(first);
                let p = realloc(p, first, 300);
                let second = Layout::from_size_align(64, 16).expect("a layout");
                let q = alloc_zeroed(second);
                assert!(!p.is_null() && !q.is_null());
                dealloc(p, Layout::from_size_align(300, 8).expect("a layout"));
                dealloc(q, second);
            }
            let after = counts();
            let delta = (
                after.allocs - before.allocs,
                after.bytes - before.bytes,
                after.frees - before.frees,
            );
            if delta == (3, 464, 2) {
                return;
            }
            seen.push(delta);
        }
        panic!("three allocations of 464 bytes and two frees were never counted as that: {seen:?}");
    }
}
