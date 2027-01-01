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
//! # What was made right can't be written any more
//!
//! Most of those pointers are constants: tables of functions, and addresses of texts. A program says
//! in its headers which part of it that is, to be read and no more to be written once the addresses
//! are right (RELRO). For a dynamic program the loader sees to it. A static one on musl has nobody, so
//! up to 1.26.0 those 277 KB of cig could be written as long as it ran. Now [`closes`] is the first
//! function that the C library calls, on x86-64 and on 64-bit ARM, and takes the right away.
//!
//! A binary has all of this by one line at its root, [`begins_at_once!`](crate::begins_at_once).
//! Its `build.rs` names them to the linker, and asks for the packed table:
//! `-Wl,--entry=cig_entry` and `-Wl,-z,pack-relative-relocs`.

/// What of this program has had its addresses added can't be written from here on, as its headers ask.
/// Where a system refuses, the program goes on as it is.
///
/// # Safety
/// Once, when the addresses are right, and before anybody else runs.
#[cfg(all(target_os = "linux", target_env = "musl", target_pointer_width = "64"))]
#[doc(hidden)]
pub unsafe extern "C" fn closes() {
    extern "C" {
        static __ehdr_start: libc::Elf64_Ehdr;
    }
    // SAFETY: the program's own headers, which the linker has at this name and which are in memory
    // with the first part of it. Nobody writes what they say is not to be written.
    unsafe {
        let program = core::ptr::addr_of!(__ehdr_start);
        let first = program.cast::<u8>().add((*program).e_phoff as usize);
        let parts = core::slice::from_raw_parts(
            first.cast::<libc::Elf64_Phdr>(),
            usize::from((*program).e_phnum),
        );
        // Where the file begins in memory, and where the headers say it does.
        let said = |p: &&libc::Elf64_Phdr| p.p_type == libc::PT_LOAD && p.p_offset == 0;
        let Some(said) = parts.iter().find(said) else {
            return;
        };
        let moved = (program as usize).wrapping_sub(said.p_vaddr as usize);
        let page = libc::sysconf(libc::_SC_PAGESIZE) as usize;
        for part in parts.iter().filter(|p| p.p_type == libc::PT_GNU_RELRO) {
            let from = moved.wrapping_add(part.p_vaddr as usize);
            let end = (from + part.p_memsz as usize) & !(page - 1);
            let from = from & !(page - 1);
            if from < end {
                libc::mprotect(from as *mut libc::c_void, end - from, libc::PROT_READ);
            }
        }
    }
}

/// The first instructions of a static binary on x86-64 ([`mod@crate::begin`]), what closes the part
/// that they made right, there and on 64-bit ARM, and nothing on any other target.
#[macro_export]
macro_rules! begins_at_once {
    () => {
        #[cfg(all(target_os = "linux", target_env = "musl", target_pointer_width = "64"))]
        const _: () = {
            // The C library calls what stands here before `main`, in the order of their numbers.
            #[used]
            #[link_section = ".init_array.00098"]
            static CLOSES: unsafe extern "C" fn() = $crate::begin::closes;
        };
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
