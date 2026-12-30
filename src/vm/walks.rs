// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Which loops walk their list itself (decision 0039).
//!
//! `for x in xs` sees each item as it was when the loop began. So `iterprep` copies the list:
//! the loop may write to `xs`, and so may whatever it calls. Where nothing that runs before
//! the loop is over writes to any list, the list stays as it is for as long, and is its own
//! copy: the loop holds it, and nothing is copied.
//!
//! That is read from the bytecode, once for each loop, when it first begins over a list:
//!
//! - every instruction of the loop is one that writes to no list and calls no function of the
//!   script's but by name, and the same goes for every instruction of the functions it calls
//!   ([`is_harmless`]). An instruction that may do it doesn't have to: whatever the list is
//!   that `xs[i] = v` or `ys.push(v)` writes to, the loop gets its copy;
//! - the loop is entered at its beginning and nowhere else. The lowering writes no other, and
//!   a module may: whoever came in from the side could have written to the list out there.

use super::{jump_target, Program, Proto};
use crate::syntax::span::Span;
use cig_bytecode::instr::DecodedInstr;
use cig_bytecode::module::RESERVED_U32;
use cig_bytecode::opcode::Op;
use std::ops::Range;

/// What is known of the loop that an `iterprep` begins, in the cell that [`Proto::hints`] has
/// for it. Nothing yet:
pub(super) const UNASKED: u32 = 0;
/// It walks a copy.
pub(super) const COPIES: u32 = 1;
/// It walks the list itself.
pub(super) const HOLDS: u32 = 2;

/// So many functions are looked through for one loop. What calls more than these gets its
/// copy.
const MOST: usize = 32;

/// What the loop is that the `iterprep` `d` of `proto` begins: [`HOLDS`] or [`COPIES`].
#[cold]
#[inline(never)]
pub(super) fn asks(program: &Program, proto: &Proto, d: &DecodedInstr) -> u32 {
    match is_harmless(program, proto, d) {
        true => HOLDS,
        false => COPIES,
    }
}

/// Whether nothing writes to a list from the `iterprep` `d` on until its loop is over.
fn is_harmless(program: &Program, proto: &Proto, d: &DecodedInstr) -> bool {
    let Some(turns) = turns(proto, d) else {
        return false;
    };
    if !is_entered_at_its_beginning(proto, d, &turns) {
        return false;
    }
    let mut calls = Vec::new();
    let own = proto.code.get(turns).unwrap_or(&[]);
    let mut all = own.iter().flatten();
    if !all.all(|d| writes_no_list(d, &mut calls)) {
        return false;
    }
    let mut looked = 0;
    while let Some(func) = calls.get(looked).copied() {
        looked += 1;
        // A function that can't be made ready says so when it's called.
        if looked > MOST || program.ready(func, Span::default()).is_err() {
            return false;
        }
        let Some(callee) = program.funcs.get(func) else {
            return false;
        };
        let mut all = callee.code.iter().flatten();
        if !all.all(|d| writes_no_list(d, &mut calls)) {
            return false;
        }
    }
    true
}

/// The instructions of the loop that the `iterprep` `d` begins: from behind it up to where its
/// `iternext` goes when there are no more items. The lowering puts that one right behind it,
/// or behind a `steps`.
fn turns(proto: &Proto, d: &DecodedInstr) -> Option<Range<usize>> {
    let from = d.pc as usize + d.width as usize;
    let mut code = proto.code.get(from..)?.iter().flatten();
    let next = code.find(|next| !matches!(next.op, Op::STEPS | Op::NOP))?;
    let end = jump_target(next).filter(|end| *end > next.pc as usize)?;
    (next.op == Op::ITERNEXT && next.a == d.a && end <= proto.code.len()).then_some(from..end)
}

/// Whether nobody comes into the instructions `turns` but from the `iterprep` `d`.
fn is_entered_at_its_beginning(proto: &Proto, d: &DecodedInstr, turns: &Range<usize>) -> bool {
    let is_outside = |pc: u32| pc != d.pc && !turns.contains(&(pc as usize));
    let goes_in = |d: &DecodedInstr| jump_target(d).is_some_and(|to| turns.contains(&to));
    let mut all = proto.code.iter().flatten();
    !all.any(|d| is_outside(d.pc) && goes_in(d))
        && proto.handlers.iter().all(|h| {
            // An error goes to these from anywhere in its `try`.
            let to = [h.handler_pc, h.finally_pc];
            let is_in = |pc: u32| pc != RESERVED_U32 && turns.contains(&(pc as usize));
            !to.into_iter().any(is_in)
                || turns.start <= h.pc_start as usize && h.pc_end as usize <= turns.end
        })
}

/// Whether the instruction `d` writes to no list and runs no function of the script's but one
/// that it names, which goes into `calls`.
///
/// `newlist`, `listof` and an operator make a list of their own, which nobody walks. A field
/// is a map's. `setindex` and `appendlist` write to whatever list they find in a register, and
/// a method may be a function that a map has under that name.
fn writes_no_list(d: &DecodedInstr, calls: &mut Vec<usize>) -> bool {
    match d.op {
        Op::NOP | Op::MOV | Op::LOADK | Op::LOADNULL | Op::LOADBOOL | Op::LOADINT => true,
        Op::LOADG | Op::GETUP | Op::SETUP | Op::CELLNEW | Op::CELLGET | Op::CELLSET => true,
        Op::ADD | Op::SUB | Op::MUL | Op::DIV | Op::MOD | Op::POW | Op::NEG => true,
        Op::ADDK | Op::SUBK | Op::MULK | Op::DIVK | Op::MODK | Op::POWK => true,
        Op::EQ | Op::LT | Op::LE | Op::NOT | Op::EQK | Op::LTK | Op::LEK => true,
        Op::EQJ | Op::NEJ | Op::LTJ | Op::LEJ => true,
        Op::JMP | Op::LOOP | Op::TEST | Op::TESTN | Op::TESTSET | Op::STEPS => true,
        Op::FORPREP | Op::FORLOOP | Op::ITERPREP | Op::ITERNEXT => true,
        Op::NEWLIST | Op::NEWMAP | Op::LISTOF | Op::MAPOF | Op::INSERTMAP => true,
        Op::GETFIELD | Op::SETFIELD | Op::GETINDEX => true,
        Op::INTERP | Op::INTERP_L | Op::EXHALE | Op::CLOSURE | Op::RET => true,
        Op::TRY_ENTER | Op::TRY_LEAVE | Op::THROW => true,
        Op::CALLB | Op::CALLB_L => {
            let builtin = crate::stdlib::builtin_catalogue().get(d.b_u as usize);
            builtin.is_some_and(|b| !b.calls_back)
        }
        Op::CALLF => {
            let func = d.c as usize;
            if !calls.contains(&func) {
                calls.push(func);
            }
            true
        }
        _ => false,
    }
}
