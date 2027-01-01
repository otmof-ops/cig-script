// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

// musl's allocator is slow under an interpreter's allocation pattern; musl
// builds (the released Linux binaries) use mimalloc instead (#146), its first
// megabytes in small pages: `crates/cig-heap`. It is nothing on any other
// target.
#[cfg(not(feature = "bench-stats"))]
cig_heap::take!();

// The first instructions of a static cig on x86-64, which make its pointers right with one call
// to the system (`src/begin.rs`). `build.rs` names them to the linker.
cigscript::begins_at_once!();

// A function of the unwinder that would say things beside a crash's one line
// (`src/unwinding.rs`). `build.rs` has the linker wrap it.
cigscript::unwinds_quietly!();

// What no run of a release's training came to is packed in its file, and comes out when somebody
// comes there: `crates/cig-cold`. It is nothing in a build that packs nothing.
cig_cold::take!();

// musl's `memcpy` and `memmove` on x86_64 start slowly on the small sizes cig
// copies most; the static x86_64 build takes both from `crates/cig-copy`
// (cig-script#243, step 0). `build.rs` has the linker wrap the two names for
// this binary.
#[cfg(all(target_arch = "x86_64", target_env = "musl"))]
cig_copy::take!();

// musl's `memcmp` goes byte by byte on every processor, and each `==` and `<` on
// texts ends in it. Every static build takes that and `bcmp` from there too.
#[cfg(target_env = "musl")]
cig_copy::take_compare!();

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
