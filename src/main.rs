// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

// musl's allocator is slow under an interpreter's allocation pattern; musl
// builds (the released Linux binaries) use mimalloc instead (#146), its first
// megabytes in small pages: `crates/cig-heap`. It is nothing on any other
// target.
#[cfg(not(feature = "bench-stats"))]
cig_heap::take!();

// The first instructions of a static cig on x86-64. It is loaded at an address
// the kernel picks, and that address has to be added to every pointer in the
// program's data before anything else runs: 13,000 of them, on every one of
// the 70 pages the data has.
//
// Each of those pages is the file's until it is written to, and is copied
// then, at a page fault each. Asked for beforehand they come in with one call.
// A kernel before 5.14 does not know the request, and nothing is lost: the
// pages come in as they are written.
//
// The C library's start would add the address, from a table with 24 bytes for
// each pointer: 325 KB that every start read in. `build.rs` asks the linker for
// the packed one, which is 4 KB: an address, and then words with a bit for each
// of the next 63 words of data that are pointers. The C library takes such a
// word a bit at a time, and the processor cannot tell beforehand which are set.
// So this does it, from one set bit to the next, and then writes into the
// program's own list of tables that this one is empty. A cig whose linker
// packed nothing has no such table, and the C library does what it did.
//
// Nothing of the program can be used here: its pointers are not right yet.
// So it is these instructions alone, which find everything relative to
// themselves, and then the C library's own start with the stack as it was.
//
// (On aarch64 the C library does all of it.)
//
// A cig that is linked to the system's C library needs none of this: the loader that
// brings the library has added the address already, and made the data read-only. Such a
// cig names the library it needs, and goes on at once. (cargo doesn't tell `build.rs`
// which of the two is built.)
//
// `build.rs` names it to the linker.
#[cfg(all(target_os = "linux", target_env = "musl", target_arch = "x86_64"))]
core::arch::global_asm!(
    ".globl cig_entry",
    ".type cig_entry, @function",
    ".weak _DYNAMIC",
    ".hidden _DYNAMIC",
    "cig_entry:",
    // madvise(the page of __init_array_start, up to _edata, MADV_POPULATE_WRITE)
    "lea rdi, [rip + __init_array_start]",
    "and rdi, -4096",
    "lea rsi, [rip + _edata]",
    "sub rsi, rdi",
    "mov edx, 23",
    "mov eax, 28",
    "syscall",
    // Where the program lies, its packed table, and the entry with that table's length.
    "lea r8, [rip + __ehdr_start]",
    "lea rdx, [rip + _DYNAMIC]",
    "test rdx, rdx",
    "jz 9f",
    "xor r9d, r9d",
    "jmp 3f",
    "2:",
    "cmp rax, 1", // DT_NEEDED
    "je 9f",
    "cmp rax, 36", // DT_RELR
    "cmove r10, [rdx + 8]",
    "cmp rax, 35", // DT_RELRSZ
    "cmove r9, rdx",
    "add rdx, 16",
    "3:",
    "mov rax, [rdx]",
    "test rax, rax",
    "jnz 2b",
    "test r9, r9",
    "jz 9f",
    "mov r11, [r9 + 8]",
    "mov qword ptr [r9 + 8], 0",
    "add r10, r8",
    "add r11, r10",
    "jmp 8f",
    // An even entry is the place of a pointer. What follows it goes on behind that.
    "4:",
    "mov rax, [r10]",
    "add r10, 8",
    "test al, 1",
    "jnz 5f",
    "lea rdi, [r8 + rax]",
    "add [rdi], r8",
    "add rdi, 8",
    "jmp 8f",
    // An odd one is a bit for each of the next 63 words.
    "5:",
    "shr rax, 1",
    "jz 7f",
    "6:",
    "bsf rcx, rax",
    "add [rdi + rcx * 8], r8",
    "lea rdx, [rax - 1]",
    "and rax, rdx",
    "jnz 6b",
    "7:",
    "add rdi, 504",
    "8:",
    "cmp r10, r11",
    "jb 4b",
    "9:",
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
