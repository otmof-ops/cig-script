// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Where a function lies in the program.
//!
//! A processor fetches and keeps decoded code by lines of 64 bytes, and a
//! compiler gives a function an address that is a multiple of 16. So a
//! loop of a few dozen instructions runs from other lines when anything
//! linked before it changes its length, and the VM's loop, which is run
//! for every instruction of a script, took 3% to 6% more or less time for
//! the same instructions in builds that differed elsewhere.
//! [`starts_on_a_line`] makes a function start on a line in every build.

/// Makes the function this is made part of start on a line of 64 bytes, on
/// the systems whose linkers place each function by the alignment it asks
/// for: Linux, and Windows on x86-64.
///
/// Not Windows on ARM. A function's entry in that system's unwind tables
/// holds its exact length, which the assembler works out before it knows
/// how far such a filling reaches, and it refuses the function
/// ("Failed to evaluate function length in SEH unwind info").
///
/// The assembler gives a piece of code the largest alignment asked for
/// anywhere in it, and a compiler hands it each function as a piece of its
/// own. Where the call stands, the code is filled up to the next line: up
/// to 63 bytes that do nothing. So it stands on a path that is not taken.
#[inline(always)]
pub fn starts_on_a_line() {
    #[cfg(all(
        any(target_arch = "x86_64", target_arch = "aarch64"),
        not(any(
            miri,
            target_vendor = "apple",
            all(target_arch = "aarch64", target_os = "windows")
        ))
    ))]
    // SAFETY: the assembler writes instructions that do nothing, or none;
    // no register, no memory and no flag is read or written.
    unsafe {
        core::arch::asm!(".p2align 6", options(nomem, nostack, preserves_flags));
    }
}
