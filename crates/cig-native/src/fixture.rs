// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Sections for tests, made with no compiler: bodies that each stop at
//! once, and typed entries that each add a number to their argument.
//!
//! The tin's native cache, the command that fills it and the run that
//! loads from it are each tested with a section of real machine code,
//! and none of those tests has a code generator at hand. This is that
//! section. Its code is the loader tests' hand-assembled constant-stop
//! body (`loader/tests.rs`, `body_code`), with the stop made
//! [`Stop::At`]`(0)`: the body returns to the VM without having run an
//! instruction, read the context or called a helper, and the VM runs
//! the function's bytecode from its first instruction. That is a
//! correct body for any function whatever, which is what lets one
//! fixture stand in for every script's code.
//!
//! A script's typed entries are kept and loaded another way than its
//! bodies, as one unit of code at the section's start, so the tests of
//! that need a section with entries too: [`entry_section`]. Its entries
//! are after the loader tests' hand-assembled `add` (`loader/tests.rs`,
//! `code`): each takes one `int`, adds a number the test picked and
//! returns. With 0 that is a correct entry for a function that returns
//! its argument; with any other number the entry answers differently
//! from its function, which is how a test sees which of the two ran.
//!
//! Every stopping body is the same bytes, so nothing a test sees can
//! tell one entered in its own code from one entered in a neighbor's.
//! [`resuming_section`] makes bodies that differ: each has the resume
//! points its caller gives it, as many as the caller likes, and stops at
//! the pc of the one it was entered at. That is still a correct body for
//! its function, and code that is another function's shows: it has
//! other resume points, or other pcs at them.
//!
//! An adding entry returns at once and leaves at no site, so it shows
//! nothing of how a typed entry leaves. Two more do: the entries of
//! [`leaving_section`] leave as soon as they are called, at the
//! section's one site, with the status of the kind the caller gives
//! that site; and those of [`counting_section`] take a step of the
//! budget, return their argument, and leave at the site when the step
//! was one the budget did not have. They are after the loader tests'
//! `mark` and `tick`.
//!
//! None of them is for a program: nothing but tests calls them, and the
//! module is left out of the crate's documentation.
//!
//! [`Stop::At`]: crate::Stop::At

#![forbid(unsafe_code)]

use crate::format::{Arch, Body, Entry, Rule, Section, Site, Ty};

/// x86-64, System V: the result in rax. Writing eax clears the upper
/// half of rax, so the 64 bits returned are zero: `Stop::At(0)`.
#[rustfmt::skip]
const STOP_X86_64: [u8; 6] = [
    0xB8, 0x00, 0x00, 0x00, 0x00, // mov eax, 0
    0xC3,                         // ret
];

/// aarch64, AAPCS64: the result in x0. Each instruction is one 32-bit
/// word, little-endian.
#[rustfmt::skip]
const STOP_AARCH64: [u8; 8] = [
    0x00, 0x00, 0x80, 0xD2, // mov x0, #0
    0xC0, 0x03, 0x5F, 0xD6, // ret
];

/// A body for x86-64, System V, that stops where it was entered: `ctx`
/// in rdi, the resume index in esi, the result in rax. It returns the
/// pc at that index of a table of 32-bit pcs that follows these 13
/// bytes, as [`Stop::At`](crate::Stop::At)'s bits: writing eax clears
/// the upper half of rax. The table is found from the instruction after
/// the `lea`, four bytes before it, so the body reads no byte outside
/// its own extent wherever it is mapped.
#[rustfmt::skip]
const RESUME_X86_64: [u8; 13] = [
    0x89, 0xF0,                               // mov eax, esi
    0x48, 0x8D, 0x0D, 0x04, 0x00, 0x00, 0x00, // lea rcx, [rip + 4]
    0x8B, 0x04, 0x81,                         // mov eax, [rcx + rax*4]
    0xC3,                                     // ret
];

/// The same body for aarch64, AAPCS64: `ctx` in x0, the resume index in
/// w1, the result in x0. Three instructions, and then the table: a load
/// into w0 clears the upper half of x0.
#[rustfmt::skip]
const RESUME_AARCH64: [u8; 12] = [
    0x68, 0x00, 0x00, 0x10, // adr x8, #12
    0x00, 0x59, 0x61, 0xB8, // ldr w0, [x8, w1, uxtw #2]
    0xC0, 0x03, 0x5F, 0xD6, // ret
];

/// A typed entry for x86-64, System V, of the entry convention
/// (`extern "C" fn(ctx: *mut Context, args: *const u64, ret: *mut u64)
/// -> u32`): `ctx` in rdi, `args` in rsi, `ret` in rdx, the status in
/// eax. `*ret = args[0] + add; return 0`, the sum wrapping. 22 bytes,
/// whatever `add` is.
#[rustfmt::skip]
fn entry_x86_64(add: i64) -> Vec<u8> {
    let [a, b, c, d, e, f, g, h] = add.to_le_bytes();
    vec![
        0x48, 0x8B, 0x06,                   // mov rax, [rsi]
        0x48, 0xB9, a, b, c, d, e, f, g, h, // movabs rcx, add
        0x48, 0x01, 0xC8,                   // add rax, rcx
        0x48, 0x89, 0x02,                   // mov [rdx], rax
        0x31, 0xC0,                         // xor eax, eax
        0xC3,                               // ret
    ]
}

/// The same entry for aarch64, AAPCS64: `ctx` in x0, `args` in x1,
/// `ret` in x2, the status in w0. Nine instructions, each one 32-bit
/// word, little-endian: 36 bytes, whatever `add` is, because `add` is
/// put into x9 sixteen bits at a time. An instruction that moves
/// sixteen bits holds them from its bit 5.
#[rustfmt::skip]
fn entry_aarch64(add: i64) -> Vec<u8> {
    let [a, b, c, d, e, f, g, h] = add.to_le_bytes();
    let bits = |low: u8, high: u8| u32::from(u16::from_le_bytes([low, high])) << 5;
    let words: [u32; 9] = [
        0xF940_0028,              // ldr x8, [x1]
        0xD280_0009 | bits(a, b), // movz x9, #(add's bits 0 to 15)
        0xF2A0_0009 | bits(c, d), // movk x9, #(bits 16 to 31), lsl #16
        0xF2C0_0009 | bits(e, f), // movk x9, #(bits 32 to 47), lsl #32
        0xF2E0_0009 | bits(g, h), // movk x9, #(bits 48 to 63), lsl #48
        0x8B09_0108,              // add x8, x8, x9
        0xF900_0048,              // str x8, [x2]
        0x5280_0000,              // mov w0, #0
        0xD65F_03C0,              // ret
    ];
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

/// A typed entry for x86-64, System V, that leaves at once: `ctx` in
/// rdi, `args` in rsi, the status in eax. `ctx.site = 0; ctx.left =
/// args[0]; return status`: the loader tests' `mark`, at site 0. It
/// writes no result. 20 bytes.
#[rustfmt::skip]
fn leaving_x86_64(status: u8) -> Vec<u8> {
    vec![
        0xC7, 0x47, 0x10, 0x00, 0x00, 0x00, 0x00, // mov dword [rdi+16], 0
        0x48, 0x8B, 0x06,                         // mov rax, [rsi]
        0x48, 0x89, 0x47, 0x18,                   // mov [rdi+24], rax
        0xB8, status, 0x00, 0x00, 0x00,           // mov eax, status
        0xC3,                                     // ret
    ]
}

/// The same entry for aarch64, AAPCS64: `ctx` in x0, `args` in x1, the
/// status in w0. Six instructions, 24 bytes. A move of a small number
/// into w0 holds it from its bit 5.
#[rustfmt::skip]
fn leaving_aarch64(status: u8) -> Vec<u8> {
    let words: [u32; 6] = [
        0x5280_0008,                            // mov w8, #0
        0xB900_1008,                            // str w8, [x0, #16]
        0xF940_0029,                            // ldr x9, [x1]
        0xF900_0C09,                            // str x9, [x0, #24]
        0x5280_0000 | u32::from(status) << 5,   // mov w0, #status
        0xD65F_03C0,                            // ret
    ];
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

/// A typed entry for x86-64 that takes a step: `ctx` in rdi, `args` in
/// rsi, `ret` in rdx, the status in eax. `ctx.steps_left -= 1`; where
/// that took it below zero, `ctx.site = 0; return 4`, which is
/// [`Exit::Budget`](crate::Exit::Budget); otherwise `*ret = args[0];
/// return 0`. The first three instructions are the loader tests'
/// `tick`.
#[rustfmt::skip]
const COUNTING_X86_64: [u8; 34] = [
    0x48, 0x8B, 0x07,                         // mov rax, [rdi]
    0x48, 0x83, 0xE8, 0x01,                   // sub rax, 1
    0x48, 0x89, 0x07,                         // mov [rdi], rax
    0x78, 0x09,                               // js spent
    0x48, 0x8B, 0x06,                         // mov rax, [rsi]
    0x48, 0x89, 0x02,                         // mov [rdx], rax
    0x31, 0xC0,                               // xor eax, eax
    0xC3,                                     // ret
    0xC7, 0x47, 0x10, 0x00, 0x00, 0x00, 0x00, // spent: mov dword [rdi+16], 0
    0xB8, 0x04, 0x00, 0x00, 0x00,             // mov eax, 4
    0xC3,                                     // ret
];

/// The same entry for aarch64: `ctx` in x0, `args` in x1, `ret` in x2,
/// the status in w0. Eleven instructions, 44 bytes.
#[rustfmt::skip]
const COUNTING_AARCH64: [u8; 44] = [
    0x08, 0x00, 0x40, 0xF9, // ldr x8, [x0]
    0x08, 0x05, 0x00, 0xF1, // subs x8, x8, #1
    0x08, 0x00, 0x00, 0xF9, // str x8, [x0]
    0xA4, 0x00, 0x00, 0x54, // b.mi spent
    0x29, 0x00, 0x40, 0xF9, // ldr x9, [x1]
    0x49, 0x00, 0x00, 0xF9, // str x9, [x2]
    0x00, 0x00, 0x80, 0x52, // mov w0, #0
    0xC0, 0x03, 0x5F, 0xD6, // ret
    0x1F, 0x10, 0x00, 0xB9, // spent: str wzr, [x0, #16]
    0x80, 0x00, 0x80, 0x52, // mov w0, #4
    0xC0, 0x03, 0x5F, 0xD6, // ret
];

/// Whether this target has a loader ([`crate::loader`]): Linux on
/// x86-64 and aarch64.
const HAS_LOADER: bool = cfg!(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
));

/// A section of bodies that each stop at once: body `i` is for function
/// `funcs[i]`, has one resume point, pc 0, and returns
/// [`Stop::At`](crate::Stop::At)`(0)`. A correct body for any function:
/// the VM runs the function's bytecode from there.
///
/// The section is for `arch` and names `module`. It has no entry and no
/// site, its rule is [`Rule::Loops`], and each body has code of its
/// own, one after another from the code's first byte, so the bodies'
/// extents cover the code end to end.
///
/// `None` on a machine with no loader, and only there: a test that
/// cannot run native code has nothing to do with one. `funcs` is
/// strictly ascending; where it is not, or is empty, the section comes
/// back all the same and [`Section::to_bytes`], or whoever reads its
/// bytes, refuses it.
pub fn stopping_section(arch: Arch, module: [u8; 32], funcs: &[u32]) -> Option<Section> {
    entry_section(arch, module, &[], 0, funcs)
}

/// A section with one typed entry for each function of `entries`, each
/// taking one `int` and returning its argument plus `add`, and a
/// stopping body for each function of `bodies`: the unit first, the
/// bodies after it, as the generator lays a section out.
///
/// Entry `i` of the table is for function `entries[i]`: one argument,
/// an `int`, and an `int` back. It is a function of the entry
/// convention with code of its own, one after another from the code's
/// first byte: it reads its one argument slot, writes the sum to the
/// result slot and returns status 0. It touches nothing else, leaves at
/// no site and calls nothing, so the section has no site. The bodies
/// are [`stopping_section`]'s, and follow the last entry with no byte
/// between: an entry's code is whole instructions on both machines, so
/// the first body needs no padding to start on one. The rule is
/// [`Rule::Loops`]. With no entry this is `stopping_section`'s section,
/// byte for byte.
///
/// With `add` 0 an entry is a correct entry for a function that returns
/// its one argument, called with an `int`. With any other `add` it
/// answers differently from that function: a test that sees the sum saw
/// the entry run, and not the bytecode.
///
/// `None` on a machine with no loader, and only there. `entries` and
/// `bodies` are each strictly ascending; where one is not, or both are
/// empty, the section comes back all the same and
/// [`Section::to_bytes`], or whoever reads its bytes, refuses it.
pub fn entry_section(
    arch: Arch,
    module: [u8; 32],
    entries: &[u32],
    add: i64,
    bodies: &[u32],
) -> Option<Section> {
    let entry = match arch {
        Arch::X86_64 => entry_x86_64(add),
        Arch::Aarch64 => entry_aarch64(add),
    };
    typed_section(arch, module, entries, &entry, Vec::new(), bodies)
}

/// A section with a typed entry for each function of `entries`, each
/// the bytes `entry` (code of its own, one after another from the code's
/// first byte, taking one `int` and giving an `int`), the sites `sites`,
/// and a stopping body for each function of `bodies` after the last
/// entry: the unit first, the bodies after it. `None` on a machine with
/// no loader.
fn typed_section(
    arch: Arch,
    module: [u8; 32],
    entries: &[u32],
    entry: &[u8],
    sites: Vec<Site>,
    bodies: &[u32],
) -> Option<Section> {
    if !HAS_LOADER {
        return None;
    }
    let stop: &[u8] = match arch {
        Arch::X86_64 => &STOP_X86_64,
        Arch::Aarch64 => &STOP_AARCH64,
    };
    // Past what a section holds, an offset is one its writer refuses.
    let at = |code: &Vec<u8>| u32::try_from(code.len()).unwrap_or(u32::MAX);
    let mut code = Vec::with_capacity(entry.len() * entries.len() + stop.len() * bodies.len());
    let mut typed = Vec::with_capacity(entries.len());
    for func in entries {
        typed.push(Entry {
            func: *func,
            offset: at(&code),
            args: vec![Ty::Int],
            ret: Ty::Int,
        });
        code.extend_from_slice(entry);
    }
    let mut stopping = Vec::with_capacity(bodies.len());
    for func in bodies {
        stopping.push(Body {
            func: *func,
            offset: at(&code),
            resumes: vec![0],
            calls: vec![],
        });
        code.extend_from_slice(stop);
    }
    Some(Section {
        arch,
        module,
        code,
        entries: typed,
        sites,
        bodies: stopping,
        rule: Rule::Loops,
    })
}

/// A section with one typed entry for each function of `entries` that
/// leaves as soon as it is called, the one site `site`, and a stopping
/// body for each function of `bodies`: the unit first, the bodies after
/// it, as [`entry_section`] lays one out.
///
/// Each entry takes one `int`. Called, it writes 0, the index of the
/// section's one site, to the context's `site`, its argument to the
/// context's `left`, and returns the status of `site`'s kind
/// ([`Exit::as_u8`](crate::Exit::as_u8)). It writes no result, takes no
/// step and calls nothing. So it is how a typed function leaves at a
/// site: what the VM then raises is what the site says, at the site's
/// span, line and column.
///
/// - A site of [`Exit::Depth`](crate::Exit::Depth): the call depth is
///   said to be reached.
/// - A site of [`Exit::Operator`](crate::Exit::Operator): the operator
///   is applied to the argument (the left operand, which the site says
///   is an `int`) and to a right operand whose slot is zero. With `%`
///   on two ints that is a remainder by zero, which the interpreter
///   refuses: for a function whose body is `x % 0`, with the site at
///   that expression, the entry leaves exactly as the function fails.
/// - A site of [`Exit::Budget`](crate::Exit::Budget) is for
///   [`counting_section`]: this entry leaves with the budget untouched,
///   which the VM does not take for a spent one.
///
/// `None` on a machine with no loader, and only there. `entries` and
/// `bodies` are each strictly ascending, and `site` is one the format
/// takes; where that is not so the section comes back all the same and
/// [`Section::to_bytes`], or whoever reads its bytes, refuses it.
pub fn leaving_section(
    arch: Arch,
    module: [u8; 32],
    entries: &[u32],
    site: Site,
    bodies: &[u32],
) -> Option<Section> {
    let status = site.kind.as_u8();
    let entry = match arch {
        Arch::X86_64 => leaving_x86_64(status),
        Arch::Aarch64 => leaving_aarch64(status),
    };
    typed_section(arch, module, entries, &entry, vec![site], bodies)
}

/// A section with one typed entry for each function of `entries` that
/// takes a step of the budget, the one site `site`, and a stopping body
/// for each function of `bodies`: the unit first, the bodies after it.
///
/// Each entry takes one `int` and gives an `int`. Called, it takes one
/// from the context's `steps_left`. Where that leaves zero or more it
/// writes its argument to the result and returns status 0: an entry
/// that answers as a function that returns its argument does, and that
/// counted one step. Where it took the count below zero it writes 0,
/// the index of the section's one site, to the context's `site` and
/// leaves with the status of [`Exit::Budget`](crate::Exit::Budget),
/// writing no result: with a `site` of that kind, a step budget is seen
/// to stop it there. It calls nothing and touches nothing else.
///
/// `None` on a machine with no loader, and only there; what
/// [`leaving_section`] says of `entries`, `bodies` and `site` holds
/// here.
pub fn counting_section(
    arch: Arch,
    module: [u8; 32],
    entries: &[u32],
    site: Site,
    bodies: &[u32],
) -> Option<Section> {
    let entry: &[u8] = match arch {
        Arch::X86_64 => &COUNTING_X86_64,
        Arch::Aarch64 => &COUNTING_AARCH64,
    };
    typed_section(arch, module, entries, entry, vec![site], bodies)
}

/// A section of bodies that each stop where they were entered, and that
/// differ from one another: body `i` is for function `bodies[i].0` and
/// has the resume points `bodies[i].1`, the pcs it can be entered at.
/// Entered at its resume point `at`, a body returns
/// [`Stop::At`](crate::Stop::At) of that point's pc, without having run
/// an instruction, read the context or called a helper, and the VM runs
/// the function's bytecode on from the pc it was at. That is a correct
/// body for any function that has an instruction starting at each of
/// those pcs.
///
/// A body's code is a few instructions and then its own pcs, four bytes
/// each, which it reads by its resume index. So two bodies with other
/// resume points are other bytes, and a body entered for another
/// function than its own shows: at a resume index it does not have, the
/// loader enters nothing; at one it has, it stops at a pc of its own
/// function and not of the one that was running.
///
/// The index a body is entered with is held to the count of its resume
/// points before it is entered ([`Code::enter`](crate::Code::enter)), so
/// the table is never read past its end: that is what makes these bytes
/// a body of the body signature.
///
/// The section is for `arch` and names `module`. It has no entry and no
/// site, its rule is [`Rule::Loops`], and the bodies lie one after
/// another from the code's first byte.
///
/// `None` on a machine with no loader, and only there. The functions
/// are strictly ascending and each list of pcs starts with 0 and
/// ascends; where that is not so the section comes back all the same
/// and [`Section::to_bytes`], or whoever reads its bytes, refuses it.
pub fn resuming_section(arch: Arch, module: [u8; 32], bodies: &[(u32, &[u32])]) -> Option<Section> {
    if !HAS_LOADER {
        return None;
    }
    let resume: &[u8] = match arch {
        Arch::X86_64 => &RESUME_X86_64,
        Arch::Aarch64 => &RESUME_AARCH64,
    };
    let mut code = Vec::new();
    let mut resuming = Vec::with_capacity(bodies.len());
    for (func, pcs) in bodies {
        resuming.push(Body {
            func: *func,
            // Past what a section holds, an offset is one its writer
            // refuses.
            offset: u32::try_from(code.len()).unwrap_or(u32::MAX),
            resumes: pcs.to_vec(),
            calls: vec![],
        });
        code.extend_from_slice(resume);
        for pc in *pcs {
            code.extend_from_slice(&pc.to_le_bytes());
        }
    }
    Some(Section {
        arch,
        module,
        code,
        entries: Vec::new(),
        sites: Vec::new(),
        bodies: resuming,
        rule: Rule::Loops,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::Exit;

    #[cfg(not(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )))]
    #[test]
    fn there_is_no_stopping_section_where_there_is_no_loader() {
        for arch in [Arch::X86_64, Arch::Aarch64] {
            assert_eq!(stopping_section(arch, [1; 32], &[0, 2]), None);
        }
    }

    #[cfg(not(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )))]
    #[test]
    fn there_is_no_entry_section_where_there_is_no_loader() {
        for arch in [Arch::X86_64, Arch::Aarch64] {
            assert_eq!(entry_section(arch, [1; 32], &[1], 1, &[0, 2]), None);
            assert_eq!(entry_section(arch, [1; 32], &[1], 0, &[]), None);
            assert_eq!(entry_section(arch, [1; 32], &[], 0, &[0]), None);
        }
    }

    #[cfg(not(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )))]
    #[test]
    fn there_is_no_resuming_section_where_there_is_no_loader() {
        for arch in [Arch::X86_64, Arch::Aarch64] {
            assert_eq!(resuming_section(arch, [1; 32], &[(1, &[0, 4])]), None);
            assert_eq!(resuming_section(arch, [1; 32], &[]), None);
        }
    }

    /// The resuming body's bytes are the ones an assembler gives for the
    /// instructions beside them (GNU `as` 2.42, with the table as a label
    /// after the `ret`), on every target: which is what holds the body
    /// for the machine the tests do not run on.
    #[test]
    fn the_resuming_bodys_code_is_what_an_assembler_gives_for_it() {
        #[rustfmt::skip]
        let x86_64: [u8; 13] = [
            0x89, 0xF0,
            0x48, 0x8D, 0x0D, 0x04, 0x00, 0x00, 0x00,
            0x8B, 0x04, 0x81,
            0xC3,
        ];
        assert_eq!(RESUME_X86_64, x86_64);
        let words: Vec<u32> = RESUME_AARCH64
            .chunks_exact(4)
            .map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]))
            .collect();
        assert_eq!(words, [0x1000_0068, 0xB861_5900, 0xD65F_03C0]);
        // The table lies where each body looks for it: at the end of the
        // x86-64 instructions, four bytes after the `lea`'s end; and
        // twelve bytes from the aarch64 `adr`, which is the first word.
        assert_eq!(RESUME_X86_64.len(), 9 + 4);
        assert_eq!(RESUME_AARCH64.len(), 12);
    }

    /// A resuming section is laid out as its caller asked: a body for
    /// each function, with its own resume points in the tables and, in
    /// its code, the same pcs after the instructions; bodies with other
    /// resume points are other bytes; and the extents cover the code.
    /// It holds on every target with a loader, for both machines. That
    /// the code runs, and stops at the pc it was entered at, is held
    /// where an entry's body is loaded and entered (`cig`'s own tests of
    /// the load): this crate's tests arm no section but the two above.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn a_resuming_section_has_a_body_of_its_own_for_each_function() {
        use with_loader::{extents, Tables};
        let bodies: [(u32, &[u32]); 3] = [(1, &[0]), (2, &[0, 7]), (5, &[0, 9, 300])];
        for arch in [Arch::X86_64, Arch::Aarch64] {
            let section = resuming_section(arch, [5; 32], &bodies).expect("a loader");
            assert_eq!((section.arch, section.module), (arch, [5; 32]));
            assert!(section.entries.is_empty() && section.sites.is_empty());
            assert_eq!(section.rule, Rule::Loops);
            let head = match arch {
                Arch::X86_64 => RESUME_X86_64.len(),
                Arch::Aarch64 => RESUME_AARCH64.len(),
            };
            let bytes = section.to_bytes().expect("written");
            assert_eq!(Section::parse(&bytes).as_ref(), Ok(&section));
            let tables = Tables::parse(&bytes).expect("its tables");
            let places = extents(&tables).expect("its extents");
            assert_eq!(places.len(), 3);
            let mut codes = Vec::new();
            for ((body, (func, pcs)), (said, offset, len)) in
                section.bodies.iter().zip(bodies).zip(places)
            {
                assert_eq!((body.func, body.resumes.as_slice()), (func, pcs));
                assert_eq!((said, offset), (func, body.offset));
                assert_eq!(len as usize, head + 4 * pcs.len(), "fn{func}");
                let code = &section.code[offset as usize..(offset + len) as usize];
                // The instructions, and then the body's own pcs.
                let table: Vec<u32> = code[head..]
                    .chunks_exact(4)
                    .map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]))
                    .collect();
                assert_eq!(table, pcs, "fn{func}");
                codes.push(code);
            }
            assert_eq!(codes[0][..head], codes[1][..head], "the same instructions");
            assert!(
                codes[0] != codes[1] && codes[1] != codes[2] && codes[0] != codes[2],
                "bodies with other resume points are other bytes"
            );
        }
        let host = Arch::host().expect("a target with a loader");
        // A body with no resume point, and functions that do not ascend,
        // are for the section's writer to refuse.
        let none = resuming_section(host, [0; 32], &[(1, &[])]).expect("a loader");
        assert!(none.to_bytes().is_err());
        let unordered = resuming_section(host, [0; 32], &[(2, &[0]), (2, &[0])]).expect("a loader");
        assert!(unordered.to_bytes().is_err());
    }

    #[cfg(not(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )))]
    #[test]
    fn there_is_no_leaving_or_counting_section_where_there_is_no_loader() {
        for arch in [Arch::X86_64, Arch::Aarch64] {
            assert_eq!(
                leaving_section(arch, [1; 32], &[1], a_site(Exit::Depth), &[]),
                None
            );
            assert_eq!(
                counting_section(arch, [1; 32], &[1], a_site(Exit::Budget), &[2]),
                None
            );
        }
    }

    /// A site of `kind` that the format takes, at a place of its own.
    fn a_site(kind: Exit) -> Site {
        let (op, operand) = match kind {
            Exit::Operator => (crate::op::REM, Ty::Int),
            _ => (0, Ty::Null),
        };
        Site {
            start: 30,
            end: 35,
            line: 3,
            col: 9,
            kind,
            op,
            left: operand,
            right: operand,
            in_loop: false,
        }
    }

    /// The leaving and the counting entry's bytes are the ones an
    /// assembler gives for the instructions beside them (GNU `as` 2.42,
    /// the leaving entry with status 5), on every target: which is what
    /// holds each entry for the machine the tests do not run on.
    #[test]
    fn the_leaving_and_counting_entries_code_is_what_an_assembler_gives_for_it() {
        let words = |code: &[u8]| -> Vec<u32> {
            code.chunks_exact(4)
                .map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]))
                .collect()
        };
        #[rustfmt::skip]
        let leaving: [u8; 20] = [
            0xC7, 0x47, 0x10, 0x00, 0x00, 0x00, 0x00,
            0x48, 0x8B, 0x06,
            0x48, 0x89, 0x47, 0x18,
            0xB8, 0x05, 0x00, 0x00, 0x00,
            0xC3,
        ];
        assert_eq!(leaving_x86_64(5), leaving);
        assert_eq!(
            words(&leaving_aarch64(5)),
            [
                0x5280_0008,
                0xB900_1008,
                0xF940_0029,
                0xF900_0C09,
                0x5280_00A0,
                0xD65F_03C0
            ]
        );
        // Each kind's status is the one byte, or the one field, that
        // differs: `Exit::Operator` is 1 and `Exit::Depth` 5.
        for (kind, status) in [(Exit::Operator, 1u8), (Exit::Depth, 5)] {
            assert_eq!(kind.as_u8(), status);
            let mut x86 = leaving;
            x86[15] = status;
            assert_eq!(leaving_x86_64(status), x86);
            let arm = words(&leaving_aarch64(status));
            assert_eq!(arm[4], 0x5280_0000 | u32::from(status) << 5);
            assert_eq!(
                (arm[..4].to_vec(), arm[5]),
                (words(&leaving_aarch64(5))[..4].to_vec(), 0xD65F_03C0)
            );
        }

        #[rustfmt::skip]
        let counting: [u8; 34] = [
            0x48, 0x8B, 0x07,
            0x48, 0x83, 0xE8, 0x01,
            0x48, 0x89, 0x07,
            0x78, 0x09,
            0x48, 0x8B, 0x06,
            0x48, 0x89, 0x02,
            0x31, 0xC0,
            0xC3,
            0xC7, 0x47, 0x10, 0x00, 0x00, 0x00, 0x00,
            0xB8, 0x04, 0x00, 0x00, 0x00,
            0xC3,
        ];
        assert_eq!(COUNTING_X86_64, counting);
        assert_eq!(
            words(&COUNTING_AARCH64),
            [
                0xF940_0008,
                0xF100_0508,
                0xF900_0008,
                0x5400_00A4,
                0xF940_0029,
                0xF900_0049,
                0x5280_0000,
                0xD65F_03C0,
                0xB900_101F,
                0x5280_0080,
                0xD65F_03C0,
            ]
        );
        // The status the counting entry leaves with is the budget's.
        assert_eq!(Exit::Budget.as_u8(), 4);
        // The branch lands on the first instruction after the first
        // `ret`: nine bytes on from its own end, and five words on.
        assert_eq!(COUNTING_X86_64[10..12], [0x78, 9]);
        assert_eq!(COUNTING_X86_64[12 + 9 - 1], 0xC3);
        assert_eq!(words(&COUNTING_AARCH64)[3 + 5], 0xB900_101F);
    }

    /// The entries' bytes are the ones an assembler gives for the
    /// instructions beside them: GNU `as` 2.42, for `add`
    /// 0x1122334455667788, each half of which is its own value. It holds
    /// on every target, which is what holds the entry for the machine
    /// the tests do not run on.
    #[test]
    fn the_entries_code_is_what_an_assembler_gives_for_it() {
        let add = 0x1122_3344_5566_7788;
        #[rustfmt::skip]
        let x86_64: [u8; 22] = [
            0x48, 0x8B, 0x06,
            0x48, 0xB9, 0x88, 0x77, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11,
            0x48, 0x01, 0xC8,
            0x48, 0x89, 0x02,
            0x31, 0xC0,
            0xC3,
        ];
        assert_eq!(entry_x86_64(add), x86_64);
        let aarch64: [u32; 9] = [
            0xF940_0028,
            0xD28E_F109,
            0xF2AA_ACC9,
            0xF2C6_6889,
            0xF2E2_2449,
            0x8B09_0108,
            0xF900_0048,
            0x5280_0000,
            0xD65F_03C0,
        ];
        let words = |code: &[u8]| -> Vec<u32> {
            code.chunks_exact(4)
                .map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]))
                .collect()
        };
        assert_eq!(words(&entry_aarch64(add)), aarch64);
        // Every bit of `add` set, and none: the four moves hold all of
        // it, and nothing else of the entry changes.
        let all = words(&entry_aarch64(-1));
        assert_eq!(
            all[1..5],
            [0xD29F_FFE9, 0xF2BF_FFE9, 0xF2DF_FFE9, 0xF2FF_FFE9]
        );
        let none = words(&entry_aarch64(0));
        assert_eq!(
            none[1..5],
            [0xD280_0009, 0xF2A0_0009, 0xF2C0_0009, 0xF2E0_0009]
        );
        assert_eq!((all[0], &all[5..]), (none[0], &none[5..]));
        assert_eq!(entry_x86_64(-1)[5..13], [0xFF; 8]);
        // As long whatever is added, and whole instructions.
        for add in [0, 1, -1, i64::MIN, i64::MAX] {
            assert_eq!(entry_x86_64(add).len(), 22);
            assert_eq!(entry_aarch64(add).len(), 36);
        }
    }

    /// What the tests of a target with a loader use.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    mod with_loader {
        pub(super) use crate::cache::extents;
        pub(super) use crate::cache::UNIT;
        pub(super) use crate::format::Tables;
        pub(super) use crate::loader::tests::on_linux::{
            armed_counting_fixture, armed_entry_fixture, armed_fixture, armed_leaving_fixture,
        };
        pub(super) use crate::{Context, Host, Stop};

        /// A host that counts how often a body called it, and does
        /// nothing.
        #[derive(Default)]
        pub struct Untouched {
            pub calls: u32,
        }

        impl Host for Untouched {
            type Value = u64;
            fn run(&mut self, _ctx: &mut Context, from: u32, _to: u32) -> Stop {
                self.calls += 1;
                Stop::At(from)
            }
            fn list(&mut self, _ctx: &mut Context, _reg: u32) -> bool {
                self.calls += 1;
                false
            }
            fn again(&mut self, _ctx: &mut Context, pc: u32) -> Stop {
                self.calls += 1;
                Stop::At(pc)
            }
            fn push(&mut self, _ctx: &mut Context, _list: u32, _value: u32, _dst: u32) -> bool {
                self.calls += 1;
                false
            }
            fn copy(&mut self, _ctx: &mut Context, _dst: u32, _src: u32) -> bool {
                self.calls += 1;
                false
            }
            fn clear(&mut self, _ctx: &mut Context, _reg: u32) -> bool {
                self.calls += 1;
                false
            }
            fn fields(&mut self, _ctx: &mut Context, _reg: u32) -> bool {
                self.calls += 1;
                false
            }
            fn quick(&mut self, _ctx: &mut Context, _pc: u32) -> u32 {
                self.calls += 1;
                0
            }
            fn take(&mut self, _ctx: &mut Context, _dst: u32, _value: u64) -> bool {
                false
            }
            fn look(&mut self, _ctx: &mut Context, _value: &u64) -> crate::Item {
                crate::Item::Neither
            }
            fn captured(&mut self, _up: u32) -> *const u64 {
                core::ptr::null()
            }
            fn step_in(&mut self, _ctx: &mut Context) -> bool {
                false
            }
            fn step_out(&mut self, _ctx: &mut Context) {}
            fn quick_in(&mut self, _ctx: &mut Context, _pc: u32) -> u32 {
                0
            }
            fn which(&mut self, _reg: u32) -> u32 {
                0
            }
            fn captured_in(&mut self, _reg: u32, _up: u32) -> *const u64 {
                core::ptr::null()
            }
        }
    }

    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn a_stopping_section_reads_and_arms() {
        use with_loader::*;
        let host = Arch::host().expect("a target with a loader");
        for arch in [Arch::X86_64, Arch::Aarch64] {
            let section = stopping_section(arch, [5; 32], &[0, 2]).expect("a loader");
            assert_eq!((section.arch, section.module), (arch, [5; 32]));
            assert!(section.entries.is_empty() && section.sites.is_empty());
            assert_eq!(section.rule, Rule::Loops);
            let funcs: Vec<u32> = section.bodies.iter().map(|b| b.func).collect();
            assert_eq!(funcs, [0, 2]);
            for body in &section.bodies {
                assert_eq!(body.resumes, [0], "one resume point, pc 0");
            }

            // It is written, and what is written is read back.
            let bytes = section.to_bytes().expect("written");
            assert_eq!(Section::parse(&bytes).as_ref(), Ok(&section));
            let tables = Tables::parse(&bytes).expect("its tables");

            // Each body has code of its own, and the bodies cover the
            // code end to end: what an entry's rows need.
            let each = tables.code_len / 2;
            assert_eq!(
                extents(&tables).expect("its extents"),
                [(0, 0, each), (2, each, each)]
            );
            let (first, second) = section.code.split_at(each as usize);
            assert_eq!(first, second, "every body is the same stop");
        }

        // One body, and many.
        let one = stopping_section(host, [0; 32], &[7]).expect("a loader");
        assert_eq!(one.bodies.len(), 1);
        assert!(one.to_bytes().is_ok());
        let funcs: Vec<u32> = (0..500).map(|f| f * 3).collect();
        let many = stopping_section(host, [0; 32], &funcs).expect("a loader");
        let tables = Tables::parse(&many.to_bytes().expect("written")).expect("its tables");
        assert_eq!(extents(&tables).expect("its extents").len(), 500);

        // Functions that do not ascend, and none at all, are for the
        // section's writer and its readers to refuse.
        let unordered = stopping_section(host, [0; 32], &[2, 2]).expect("a loader");
        assert!(unordered.to_bytes().is_err());
        let none = stopping_section(host, [0; 32], &[]).expect("a loader");
        assert!(none.bodies.is_empty() && none.code.is_empty());

        // This machine's is mapped and armed.
        let code = armed_fixture(&[0, 2]);
        assert_eq!((code.bodies(), code.len()), (2, 0));
    }

    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn a_stopping_body_stops_where_it_was_entered() {
        use with_loader::*;
        let funcs = [0, 2, 9];
        let code = armed_fixture(&funcs);
        assert_eq!(code.bodies(), funcs.len());
        let mut host = Untouched::default();
        for body in 0..funcs.len() {
            let mut ctx = Context::new(50, 5);
            assert_eq!(
                code.enter(body, 0, &mut ctx, &mut host),
                Some(Stop::At(0)),
                "body {body}"
            );
            assert_eq!(ctx, Context::new(50, 5), "it took no step");
            // It has no second resume point.
            assert_eq!(code.enter(body, 1, &mut ctx, &mut host), None);
        }
        let mut ctx = Context::new(50, 5);
        assert_eq!(code.enter(funcs.len(), 0, &mut ctx, &mut host), None);
        assert_eq!(host.calls, 0, "a stopping body calls no helper");
    }

    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn an_entry_section_reads_arms_and_answers() {
        use with_loader::*;
        for arch in [Arch::X86_64, Arch::Aarch64] {
            let section = entry_section(arch, [5; 32], &[1, 3], 1, &[0, 3]).expect("a loader");
            assert_eq!((section.arch, section.module), (arch, [5; 32]));
            assert!(section.sites.is_empty());
            assert_eq!(section.rule, Rule::Loops);
            for (i, (entry, func)) in section.entries.iter().zip([1, 3]).enumerate() {
                assert_eq!(entry.func, func);
                assert_eq!(
                    (entry.args.as_slice(), entry.ret),
                    (&[Ty::Int][..], Ty::Int)
                );
                assert_eq!(
                    entry.offset as usize,
                    i * section.entries[1].offset as usize
                );
            }
            let unit = section.bodies[0].offset;
            assert_eq!(
                unit,
                2 * section.entries[1].offset,
                "two entries, then the bodies"
            );

            // It is written, and what is written is read back.
            let bytes = section.to_bytes().expect("written");
            assert_eq!(Section::parse(&bytes).as_ref(), Ok(&section));
            let tables = Tables::parse(&bytes).expect("its tables");

            // The unit first, and the bodies after it to the code's end:
            // what an entry's rows need.
            let stop = (tables.code_len - unit) / 2;
            assert_eq!(
                extents(&tables).expect("its extents"),
                [(UNIT, 0, unit), (0, unit, stop), (3, unit + stop, stop)]
            );
            assert_eq!(unit + 2 * stop, tables.code_len);
            // The bodies are the stopping section's own.
            let stopping = stopping_section(arch, [5; 32], &[0, 3]).expect("a loader");
            assert_eq!(section.code[unit as usize..], stopping.code[..]);

            // Entries alone: the unit is all of the code.
            let alone = entry_section(arch, [5; 32], &[1, 3], 1, &[]).expect("a loader");
            let tables = Tables::parse(&alone.to_bytes().expect("written")).expect("its tables");
            assert_eq!(
                extents(&tables).expect("its extents"),
                [(UNIT, 0, tables.code_len)]
            );
            assert_eq!(alone.code[..], section.code[..unit as usize]);
            // And with no entry it is the stopping section.
            assert_eq!(
                entry_section(arch, [5; 32], &[], 7, &[0, 3]),
                Some(stopping)
            );
        }
        let host = Arch::host().expect("a target with a loader");
        // Functions that do not ascend are for the section's writer to
        // refuse.
        let unordered = entry_section(host, [0; 32], &[3, 3], 1, &[]).expect("a loader");
        assert!(unordered.to_bytes().is_err());

        // This machine's is mapped, armed and called: each entry answers
        // its argument and what was to be added, with status 0.
        let code = armed_entry_fixture(&[1, 3], 1, &[0, 3]);
        assert_eq!((code.len(), code.bodies()), (2, 2));
        let mut ctx = Context::new(100, 10);
        for entry in 0..2 {
            assert_eq!(code.call(entry, &mut ctx, &[41]), Some((0, 42)), "{entry}");
            assert_eq!(
                code.call(entry, &mut ctx, &[u64::MAX]),
                Some((0, 0)),
                "the sum wraps: these are raw slots"
            );
            // One slot, as its entry says, or nothing is run.
            assert_eq!(code.call(entry, &mut ctx, &[]), None);
            assert_eq!(code.call(entry, &mut ctx, &[41, 1]), None);
        }
        assert_eq!(code.call(2, &mut ctx, &[41]), None, "no third entry");
        assert_eq!(
            ctx,
            Context::new(100, 10),
            "an entry leaves the context alone"
        );
        // The bodies after the unit stop as the stopping section's do.
        let mut untouched = Untouched::default();
        for body in 0..2 {
            assert_eq!(
                code.enter(body, 0, &mut ctx, &mut untouched),
                Some(Stop::At(0))
            );
        }
        assert_eq!(untouched.calls, 0);

        // What is added is the number asked for: nothing, a number that
        // fills all eight bytes, and negative ones.
        for (add, want) in [
            (0i64, 41u64),
            (0x1122_3344_5566_7788, 0x1122_3344_5566_7788 + 41),
            (-1, 40),
            (-42, u64::MAX),
            (i64::MIN, (1 << 63) + 41),
            (i64::MAX, (1 << 63) + 40),
        ] {
            let code = armed_entry_fixture(&[1], add, &[]);
            assert_eq!((code.len(), code.bodies()), (1, 0));
            let mut ctx = Context::new(100, 10);
            assert_eq!(code.call(0, &mut ctx, &[41]), Some((0, want)), "{add}");
        }
    }

    /// A leaving section is an entry section with one site and entries
    /// that leave: it reads, its unit is its first extent, and, armed,
    /// each entry leaves at site 0 with the status of the site's kind
    /// and its argument in the context's left operand, writing no
    /// result, taking no step and leaving the rest of the context as it
    /// was.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn a_leaving_section_reads_arms_and_leaves_at_its_site() {
        use with_loader::*;
        for arch in [Arch::X86_64, Arch::Aarch64] {
            for kind in [Exit::Depth, Exit::Operator] {
                let site = a_site(kind);
                let section = leaving_section(arch, [5; 32], &[1, 3], site.clone(), &[0, 3])
                    .expect("a loader");
                assert_eq!(section.sites, std::slice::from_ref(&site), "its one site");
                assert_eq!(section.rule, Rule::Loops);
                let bytes = section.to_bytes().expect("written");
                assert_eq!(Section::parse(&bytes).as_ref(), Ok(&section));
                let tables = Tables::parse(&bytes).expect("its tables");
                let unit = tables.bodies[0].offset;
                assert_eq!(unit, 2 * tables.entries[1].offset, "two entries");
                let places = extents(&tables).expect("its extents");
                assert_eq!(places[0], (UNIT, 0, unit));
                assert_eq!(places.len(), 3);
                // The bodies after the unit are the stopping section's.
                let stopping = stopping_section(arch, [5; 32], &[0, 3]).expect("a loader");
                assert_eq!(section.code[unit as usize..], stopping.code[..]);
            }
        }

        for (kind, status) in [(Exit::Depth, 5u32), (Exit::Operator, 1)] {
            let code = armed_leaving_fixture(&[1, 3], a_site(kind), &[0]);
            assert_eq!((code.len(), code.bodies()), (2, 1));
            for entry in 0..2 {
                // A site and a left operand that are not the ones it
                // writes, so that what it writes shows.
                let mut ctx = Context::new(100, 10);
                ctx.site = 9;
                ctx.left = 7;
                assert_eq!(
                    code.call(entry, &mut ctx, &[41]),
                    Some((status, 0)),
                    "{kind:?}: its status, and no result"
                );
                let mut want = Context::new(100, 10);
                want.left = 41;
                assert_eq!(ctx, want, "{kind:?}: site 0, the argument, and no step");
                assert_eq!(code.call(entry, &mut ctx, &[]), None, "one slot");
            }
        }
    }

    /// A counting section's entries take a step each: with steps left,
    /// an entry returns its argument with status 0 and one step fewer in
    /// the context; with none left it leaves at site 0 with the budget's
    /// status, the count at -1, and writes no result.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn a_counting_section_takes_a_step_and_leaves_when_the_budget_is_spent() {
        use with_loader::*;
        let site = a_site(Exit::Budget);
        for arch in [Arch::X86_64, Arch::Aarch64] {
            let section =
                counting_section(arch, [5; 32], &[1, 3], site.clone(), &[]).expect("a loader");
            assert_eq!(section.sites, std::slice::from_ref(&site));
            let bytes = section.to_bytes().expect("written");
            assert_eq!(Section::parse(&bytes).as_ref(), Ok(&section));
            let tables = Tables::parse(&bytes).expect("its tables");
            assert_eq!(
                extents(&tables).expect("its extents"),
                [(UNIT, 0, tables.code_len)]
            );
        }

        let code = armed_counting_fixture(&[1, 3], site, &[]);
        assert_eq!((code.len(), code.bodies()), (2, 0));
        let mut ctx = Context::new(2, 10);
        ctx.site = 9;
        // Two steps, taken by either entry.
        assert_eq!(code.call(0, &mut ctx, &[41]), Some((0, 41)));
        assert_eq!(ctx.steps_left, 1);
        assert_eq!(code.call(1, &mut ctx, &[u64::MAX]), Some((0, u64::MAX)));
        assert_eq!(ctx.steps_left, 0);
        let mut want = Context::new(0, 10);
        want.site = 9;
        assert_eq!(ctx, want, "a step each, and nothing else of the context");
        // The third is one the budget does not have.
        assert_eq!(
            code.call(0, &mut ctx, &[41]),
            Some((4, 0)),
            "the budget's status, and no result"
        );
        assert_eq!(ctx, Context::new(-1, 10), "one step overspent, at site 0");
        // With no budget the count is the largest there is, and a step
        // is taken from it all the same.
        let mut ctx = Context::new(i64::MAX, 10);
        assert_eq!(code.call(1, &mut ctx, &[5]), Some((0, 5)));
        assert_eq!(ctx.steps_left, i64::MAX - 1);
    }
}
