// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2
//! What the writer asks of a value by its number: lists of the function's
//! length, made for one function and dropped with it.
//!
//! A function's values are numbered from zero with no gap, so each question
//! is a list with one place a value: who reads it ([`Readers`]), what
//! `plan` decided for it ([`Made`]), the register it has ([`Home`]) and the
//! position its register is free after ([`Deaths`]).

use crate::lower::cir::ir::{InstrId, ValueId, VarId};

/// "No such entry" in a list of numbers.
const NONE: u32 = u32::MAX;

/// Who reads each value: the reads counted, then laid out in one flat
/// list, each value's readers side by side in the order they were met.
#[derive(Default)]
pub(super) struct Readers {
    /// By value: where its readers start in `flat`; one more entry closes
    /// the last value's.
    first: Vec<u32>,
    flat: Vec<InstrId>,
}

impl Readers {
    /// The readers of the values `0..values`, from every read of one by
    /// an instruction, in the order the function is walked. A value an
    /// instruction reads twice has it for a reader twice.
    pub(super) fn of(values: usize, reads: &[(ValueId, InstrId)]) -> Readers {
        // A read of a value the function does not hold has no place.
        let held = |v: &ValueId| ((v.0 as usize) < values).then_some(v.0 as usize);
        let mut first = vec![0u32; values + 1];
        for v in reads.iter().filter_map(|(v, _)| held(v)) {
            first[v + 1] += 1;
        }
        for v in 0..values {
            first[v + 1] += first[v];
        }
        // Each value's next free place, counted up as its readers land.
        let mut next = first.clone();
        let mut flat = vec![InstrId(0); first[values] as usize];
        for (v, reader) in reads {
            if let Some(v) = held(v) {
                flat[next[v] as usize] = *reader;
                next[v] += 1;
            }
        }
        Readers { first, flat }
    }

    /// The instructions that read `v`, one for each read.
    #[inline]
    pub(super) fn of_value(&self, v: ValueId) -> &[InstrId] {
        let v = v.0 as usize;
        match (self.first.get(v), self.first.get(v + 1)) {
            (Some(from), Some(to)) => &self.flat[*from as usize..*to as usize],
            _ => &[],
        }
    }

    /// How many reads `v` has.
    #[inline]
    pub(super) fn count(&self, v: ValueId) -> usize {
        self.of_value(v).len()
    }
}

/// What `plan` decided for a value: how it is made, where that is not in
/// a register of its own at the instruction that defines it. The rules,
/// and why none of them can be observed, are `plan`'s. A value has one
/// decision at most: each rule excludes the values the others take.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub(super) enum Made {
    /// In a register of its own, where it is defined.
    #[default]
    Own,
    /// A comparison or a `not` that only a branch right after it reads:
    /// written there, as the branch's jump. Where that is, and whether it
    /// jumps where the value is truthy.
    Fused { at: InstrId, when: bool },
    /// An `and` or an `or` that only a branch right after it reads: written
    /// where it stands, as jumps out where it is truthy, or falsy, as `when`
    /// says. It has no register.
    Jumps { when: bool },
    /// A constant every reader takes as an operand: never loaded.
    Unloaded,
    /// A slot read with no copy: the value is the slot's own register.
    Alias,
    /// Made straight into the register of the slot the `decl` or store
    /// right after it writes (its one reader, or the first of several
    /// that may all read the slot).
    Dest(VarId),
    /// An argument, a callee or a receiver made straight in its call's
    /// window: the call, the value's place in the window (0 for the
    /// callee or receiver, `1 + k` for argument `k`), the window's
    /// length.
    Direct { call: InstrId, at: u32, n: u32 },
    /// Made straight in the result register of the value block (`and`,
    /// `or`, `??`, `?.`) that reads it: its subject, or the value its
    /// right side yields.
    Into(InstrId),
    /// A constant inside a loop, loaded once before the outermost loop
    /// around it: which of that loop's literals it is.
    Hoist(u32),
    /// `lo..hi` only a `for` reads, lowered as that loop's bounds.
    Bounds {
        by: InstrId,
        lo: ValueId,
        hi: ValueId,
    },
}

/// The register a value has while it is live.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub(super) enum Home {
    /// Not defined yet, or dead.
    #[default]
    None,
    /// A register of its own, free again when the value is dead.
    Own(u32),
    /// A register held for another (a slot's, a window's, a value
    /// block's, a hoisted constant's): never freed with the value.
    Held(u32),
}

impl Home {
    #[inline]
    pub(super) fn reg(self) -> Option<u32> {
        match self {
            Home::None => None,
            Home::Own(r) | Home::Held(r) => Some(r),
        }
    }
}

/// The values that are dead after each position: by position the first of
/// them, by value the next one dead after the same position.
#[derive(Default)]
pub(super) struct Deaths {
    first: Vec<u32>,
    next: Vec<u32>,
}

impl Deaths {
    /// No value dead anywhere, for the positions `0..positions` and the
    /// values `0..values`.
    pub(super) fn new(positions: usize, values: usize) -> Deaths {
        Deaths {
            first: vec![NONE; positions],
            next: vec![NONE; values],
        }
    }

    /// Value `v` is dead after position `at`. Told from the last value
    /// down to the first, the values of a position are read in their
    /// order.
    #[inline]
    pub(super) fn add(&mut self, at: u32, v: u32) {
        if let (Some(first), Some(next)) = (
            self.first.get_mut(at as usize),
            self.next.get_mut(v as usize),
        ) {
            *next = std::mem::replace(first, v);
        }
    }

    /// The first value dead after `at`.
    #[inline]
    pub(super) fn first_at(&self, at: u32) -> Option<ValueId> {
        self.first.get(at as usize).and_then(|v| Self::value(*v))
    }

    /// The first value dead after `at`, and no value is dead after it
    /// any more.
    #[inline]
    pub(super) fn take(&mut self, at: u32) -> Option<ValueId> {
        self.first
            .get_mut(at as usize)
            .and_then(|v| Self::value(std::mem::replace(v, NONE)))
    }

    /// The value dead after the same position as `v`, next in order.
    #[inline]
    pub(super) fn after(&self, v: ValueId) -> Option<ValueId> {
        self.next.get(v.0 as usize).and_then(|v| Self::value(*v))
    }

    #[inline]
    fn value(v: u32) -> Option<ValueId> {
        (v != NONE).then_some(ValueId(v))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_read_is_a_reader_in_the_order_it_was_met() {
        let read = |v: u32, by: u32| (ValueId(v), InstrId(by));
        // Value 1 is read by 7 twice; value 3 by no one; value 9 is not
        // one of the function's.
        let reads = [
            read(2, 5),
            read(0, 6),
            read(1, 7),
            read(1, 7),
            read(2, 8),
            read(9, 8),
            read(0, 9),
        ];
        let readers = Readers::of(4, &reads);
        assert_eq!(readers.of_value(ValueId(0)), [InstrId(6), InstrId(9)]);
        assert_eq!(readers.of_value(ValueId(1)), [InstrId(7), InstrId(7)]);
        assert_eq!(readers.of_value(ValueId(2)), [InstrId(5), InstrId(8)]);
        assert_eq!(readers.count(ValueId(3)), 0);
        assert_eq!(readers.count(ValueId(9)), 0);
        assert_eq!(readers.count(ValueId(u32::MAX)), 0);
        let all: usize = (0..4).map(|v| readers.count(ValueId(v))).sum();
        assert_eq!(
            all,
            reads.len() - 1,
            "each read of a value of the function, once"
        );
        assert_eq!(Readers::of(0, &reads).count(ValueId(0)), 0);
    }

    #[test]
    fn the_dead_of_a_position_are_read_in_order_and_taken_once() {
        let mut deaths = Deaths::new(6, 5);
        for (v, at) in [(4, 3), (3, 5), (2, 3), (1, 0), (0, 3)] {
            deaths.add(at, v);
        }
        let at = |deaths: &Deaths, pos: u32| {
            let mut vs = Vec::new();
            let mut next = deaths.first_at(pos);
            while let Some(v) = next {
                vs.push(v.0);
                next = deaths.after(v);
            }
            vs
        };
        assert_eq!(at(&deaths, 3), [0, 2, 4]);
        assert_eq!(at(&deaths, 5), [3]);
        assert_eq!(at(&deaths, 0), [1]);
        assert_eq!(at(&deaths, 2), [0u32; 0]);
        assert_eq!(
            at(&deaths, 4),
            [0u32; 0],
            "not a position early, not one late"
        );
        assert_eq!(deaths.take(3), Some(ValueId(0)));
        assert_eq!(deaths.after(ValueId(0)), Some(ValueId(2)));
        assert_eq!(deaths.take(3), None, "taken once");
        assert_eq!(deaths.first_at(9), None);
    }
}
