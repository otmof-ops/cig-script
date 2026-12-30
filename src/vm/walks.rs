// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! What is known of a loop over a list: whether it walks the list itself (decision 0039).
//!
//! The rule is [`crate::walks`]'. It's asked once for each loop, when that first begins over a
//! list, and the answer goes into the cell that [`Proto::hints`] has for its `iterprep`: one
//! word, which says all there is to look at when the loop begins again.

use super::{Program, Proto};
use crate::syntax::span::Span;
use crate::value::{List, Value};
use crate::walks::{of_a_loop, Code, Through, Writes};
use cig_bytecode::instr::DecodedInstr;
use cig_bytecode::Operand;
use std::borrow::Borrow;

/// Nothing yet.
pub(super) const UNASKED: u32 = 0;
/// It walks a copy.
pub(super) const COPIES: u32 = 1;
/// It walks the list itself.
pub(super) const HOLDS: u32 = 2;
/// It walks the list itself if that is none of those that certain registers hold. Which ones,
/// the rest of the word says: up to [`MOST`] rows of [`ROW`] bits, the first one lowest, each
/// a register and what [`Through`] says of it.
const LOOKS: u32 = 3;

const KIND: u32 = 3;
const KIND_BITS: u32 = 2;
const ROW: u32 = 10;
const MOST: usize = 3;
const WRITES: u32 = 1 << 8;
const CALLS: u32 = 1 << 9;

/// What the loop is that the `iterprep` `d` of `proto` begins.
#[cold]
#[inline(never)]
pub(super) fn asks(program: &Program, proto: &Proto, d: &DecodedInstr) -> u32 {
    match of_a_loop(&Ready { program, proto }, OWN, d) {
        Writes::Nothing => HOLDS,
        Writes::Only(all) => in_a_word(&all).unwrap_or(COPIES),
        Writes::Anything => COPIES,
    }
}

/// The word for a loop that writes through these registers, if they fit into one.
fn in_a_word(all: &[Through]) -> Option<u32> {
    if all.len() > MOST {
        return None;
    }
    let mut word = LOOKS;
    for (n, through) in (0u32..).zip(all) {
        let register = u32::from(u8::try_from(through.register).ok()?);
        let writes = if through.writes { WRITES } else { 0 };
        let calls = if through.calls { CALLS } else { 0 };
        word |= (register | writes | calls) << (KIND_BITS + n * ROW);
    }
    Some(word)
}

/// Whether the loop of which this is `known` walks `list` itself. `held` gives what a register of
/// its frame holds.
#[inline]
pub(super) fn holds<V: Borrow<Value>>(
    known: u32,
    list: &List,
    held: impl FnMut(u32) -> Option<V>,
) -> bool {
    known == HOLDS || known & KIND == LOOKS && is_in_none(known, list, held)
}

/// Whether none of the registers that the word `known` names has the list, if it's written to, or
/// a map, if methods are called.
fn is_in_none<V: Borrow<Value>>(
    known: u32,
    list: &List,
    mut held: impl FnMut(u32) -> Option<V>,
) -> bool {
    let rows = (0..MOST as u32).map(|n| known >> (KIND_BITS + n * ROW));
    let mut rows = rows.filter(|row| row & (WRITES | CALLS) != 0);
    rows.all(|row| {
        let Some(value) = held(row & 0xFF) else {
            return false;
        };
        match value.borrow() {
            Value::List(other) => row & WRITES == 0 || !List::ptr_eq(other, list),
            // These have the library's methods and no others.
            Value::Null | Value::Bool(_) | Value::Int(_) | Value::Float(_) | Value::Str(_) => true,
            _ => row & CALLS == 0,
        }
    })
}

/// The number that the function with the loop goes by. The others go by theirs in
/// [`Program::funcs`].
const OWN: u32 = u32::MAX;

/// A program for the rule to read. A function that can't be made ready isn't looked into: it says
/// so when it's called.
struct Ready<'a> {
    program: &'a Program,
    proto: &'a Proto,
}

impl Ready<'_> {
    fn of(&self, func: u32) -> Option<&Proto> {
        if func == OWN {
            return Some(self.proto);
        }
        let func = func as usize;
        self.program.ready(func, Span::default()).ok()?;
        self.program.funcs.get(func)
    }
}

impl crate::walks::Program for Ready<'_> {
    fn code(&self, func: u32) -> Option<Code<'_>> {
        let proto = self.of(func)?;
        Some(Code {
            instrs: &proto.code,
            handlers: &proto.handlers,
        })
    }

    fn callee(&self, _: u32, d: &DecodedInstr) -> Option<u32> {
        // A `callf` that is ready has the function's own number.
        Some(d.c)
    }

    fn method(&self, func: u32, d: &DecodedInstr) -> Option<&str> {
        match self.of(func)?.consts.get(d.b_u as usize)? {
            Value::Str(name) => Some(name),
            _ => None,
        }
    }

    fn operands(&self, func: u32, d: &DecodedInstr) -> &[Operand] {
        let lists = self
            .of(func)
            .and_then(|proto| proto.lists.get(d.c as usize));
        lists.map_or(&[], |list| list)
    }
}
