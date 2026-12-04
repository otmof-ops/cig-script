// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! A section for tests, made with no compiler: bodies that each stop at
//! once.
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
//! It is not for a program: nothing but tests calls it, and the module
//! is left out of the crate's documentation.
//!
//! [`Stop::At`]: crate::Stop::At

#![forbid(unsafe_code)]

use crate::format::{Arch, Body, Rule, Section};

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
    if !HAS_LOADER {
        return None;
    }
    let stop: &[u8] = match arch {
        Arch::X86_64 => &STOP_X86_64,
        Arch::Aarch64 => &STOP_AARCH64,
    };
    let mut code = Vec::with_capacity(stop.len() * funcs.len());
    let mut bodies = Vec::with_capacity(funcs.len());
    for func in funcs {
        bodies.push(Body {
            func: *func,
            // Past what a section holds, the offset is one its writer
            // refuses.
            offset: u32::try_from(code.len()).unwrap_or(u32::MAX),
            resumes: vec![0],
        });
        code.extend_from_slice(stop);
    }
    Some(Section {
        arch,
        module,
        code,
        entries: Vec::new(),
        sites: Vec::new(),
        bodies,
        rule: Rule::Loops,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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

    /// What the tests of a target with a loader use.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    mod with_loader {
        pub(super) use crate::cache::extents;
        pub(super) use crate::format::Tables;
        pub(super) use crate::loader::tests::on_linux::armed_fixture;
        pub(super) use crate::{Context, Host, Stop};

        /// A host that counts how often a body called it, and does
        /// nothing.
        #[derive(Default)]
        pub struct Untouched {
            pub calls: u32,
        }

        impl Host for Untouched {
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
            fn elem(&mut self, _ctx: &mut Context, _dst: u32, _list: u32, _index: u32) -> bool {
                self.calls += 1;
                false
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
}
