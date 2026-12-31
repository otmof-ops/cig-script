// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! The first instructions of a static binary on x86-64 that has cig in it: `cig`, and the
//! runtime that a compiled program is made of. It is loaded at an address
//! the kernel picks, and that address has to be added to every pointer in the
//! program's data before anything else runs: 13,000 of them, on every one of
//! the 70 pages the data has.
//!
//! Each of those pages is the file's until it is written to, and is copied
//! then, at a page fault each. Asked for beforehand they come in with one call.
//! A kernel before 5.14 does not know the request, and nothing is lost: the
//! pages come in as they are written.
//!
//! The C library's start would add the address, from a table with 24 bytes for
//! each pointer: 325 KB that every start read in. `build.rs` asks the linker for
//! the packed one, which is 4 KB: an address, and then words with a bit for each
//! of the next 63 words of data that are pointers. The C library takes such a
//! word a bit at a time, and the processor cannot tell beforehand which are set.
//! So these do it, from one set bit to the next, and then write into the
//! program's own list of tables that this one is empty. A binary whose linker
//! packed nothing has no such table, and the C library does what it did.
//!
//! Nothing of the program can be used here: its pointers are not right yet.
//! So it is these instructions alone, which find everything relative to
//! themselves, and then the C library's own start with the stack as it was.
//!
//! (On aarch64 the C library does all of it.)
//!
//! A binary that is linked to the system's C library needs none of this: the loader that
//! brings the library has added the address already, and made the data read-only. Such a
//! one names the library it needs, and goes on at once. (cargo doesn't tell a `build.rs`
//! which of the two is built.)
//!
//! A binary has them by one line at its root, [`begins_at_once!`](crate::begins_at_once).
//! Its `build.rs` names them to the linker, and asks for the packed table:
//! `-Wl,--entry=cig_entry` and `-Wl,-z,pack-relative-relocs`.

/// The first instructions of a static binary on x86-64 ([`mod@crate::begin`]), and nothing on any
/// other target.
#[macro_export]
macro_rules! begins_at_once {
    () => {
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
    };
}
