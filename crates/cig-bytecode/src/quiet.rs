// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Which `try` takes an error, known before the function runs.
//!
//! A machine can keep a record of each `try` a frame is in: `try.enter` makes
//! one and `try.leave` takes it away. Then a `try` costs something each time,
//! though mostly nothing is raised in it. Of nearly every function all that such
//! a record would say is known from its code: where an error was raised says
//! which `try` it was raised in, and how many loops that is in. [`Quiet::of`]
//! finds out whether that is so of a function, and makes the table that says it.
//! For such a function `try.enter` and `try.leave` do nothing.
//!
//! A function is **quiet** where all of this holds, whichever way a run takes
//! through it:
//!
//! - an instruction is always reached with the same tries open;
//! - a `try.enter` is always reached in as many loops. The last `steps` before it
//!   says how many, and with none before it the function is in none;
//! - no `try` has a `finally`. What that goes on to when it ends is only known
//!   when it begins;
//! - no burn is opened in a `try`. The `try` would have to close what a `break`
//!   or an error left open;
//! - `pack` is in none: it asks whether one is open;
//! - a handler is opened by one `try.enter`, its body lies in its range for as
//!   long as it's open, and no `try.leave` stands where none is open.
//!
//! What a lowering of CigScript writes keeps the first two and the last. A module
//! written by hand need not, and the verifier takes it all the same: such a
//! function isn't quiet, and the VM keeps records for it.
//!
//! **One function decides.** The VM asks it when it loads a function, and so does
//! a compiler that makes machine code of it. If the two ever disagreed, the
//! machine code would leave out what the VM waits for, and an error would go past
//! its `try`.

use crate::instr::DecodedInstr;
use crate::module::{Function, HandlerEntry, RESERVED_U32};
use crate::opcode::{Op, OperandKind};

/// The tries of a function that needs no record of them: which one takes an
/// error, by the pc it was raised at. Only [`Quiet::of`] makes one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Quiet {
    /// By their first pc. No two of them share one.
    rows: Vec<Takes>,
}

/// Between two pcs, the handler that takes what is raised there: that of the
/// innermost `try` whose body it is. One whose catch it is takes nothing there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Takes {
    /// The first pc.
    pub from: u32,
    /// The pc after the last one.
    pub to: u32,
    /// The handler's place among the function's.
    pub handler: u32,
    /// How many loops the function is in where the `try` is opened: as many as
    /// it is in when its catch begins.
    pub nest: u32,
}

impl Quiet {
    /// The table of `f`, where that is quiet. `None` where it isn't, and where it
    /// has no handler at all: then there is nothing to say.
    ///
    /// `f` was verified, and `code` is its decoded table
    /// ([`crate::decode_table`]). Each instruction is looked at once, and those
    /// that are reached in different loops twice.
    pub fn of(f: &Function, code: &[Option<DecodedInstr>]) -> Option<Quiet> {
        let waits = |h: &HandlerEntry| h.finally_pc != RESERVED_U32;
        if f.handlers.is_empty() || f.handlers.iter().any(waits) {
            return None;
        }
        let mut walk = Walk {
            handlers: &f.handlers,
            code,
            at: vec![Reached::NEVER; code.len()],
            tries: Vec::with_capacity(f.handlers.len()),
            work: Vec::new(),
        };
        let start = Reached {
            open: NO_TRY,
            nest: 0,
        };
        walk.reach(0, start)?;
        let mut next = Some(0);
        while let Some(pc) = next {
            walk.follow(pc)?;
            next = walk.work.pop();
        }
        Some(walk.table())
    }

    /// The handler that takes an error raised at `pc`, by an instruction there or
    /// by what a call there called. `None` where none does: the error leaves the
    /// function.
    #[inline]
    pub fn at(&self, pc: usize) -> Option<&Takes> {
        let behind = self.rows.partition_point(|row| row.from as usize <= pc);
        let row = self.rows.get(behind.checked_sub(1)?)?;
        (pc < row.to as usize).then_some(row)
    }

    /// The whole table, by pc.
    pub fn rows(&self) -> &[Takes] {
        &self.rows
    }
}

/// How an instruction is reached.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Reached {
    /// The innermost open `try`: twice its place in [`Walk::tries`], and one more
    /// where its catch runs. Or [`NO_TRY`], or [`NOT_YET`].
    open: u32,
    /// In how many loops, or [`SEVERAL`].
    nest: u32,
}

/// No `try` is open.
const NO_TRY: u32 = u32::MAX;
/// Nothing has led there so far.
const NOT_YET: u32 = u32::MAX - 1;
/// Not always in as many loops. (A `steps` has sixteen bits for its number.)
const SEVERAL: u32 = u32::MAX;

impl Reached {
    const NEVER: Reached = Reached {
        open: NOT_YET,
        nest: 0,
    };
}

/// A `try` that the walk came to.
struct Try {
    handler: u32,
    nest: u32,
    /// What was open where it was opened, as [`Reached::open`] says it.
    around: u32,
    /// The innermost `try` around it whose body it is in, by its place among
    /// them: what takes an error of its catch.
    outer: Option<u32>,
}

struct Walk<'f> {
    handlers: &'f [HandlerEntry],
    code: &'f [Option<DecodedInstr>],
    /// By pc.
    at: Vec<Reached>,
    /// In the order they were come to. Each has one `try.enter`, which is reached
    /// with the same ones open: so two places with the same innermost one have
    /// all the same ones.
    tries: Vec<Try>,
    /// The pcs from which the walk is still to go on.
    work: Vec<u32>,
}

impl Walk<'_> {
    /// The innermost of the open tries whose body this is.
    fn body(&self, open: u32) -> Option<u32> {
        if open == NO_TRY {
            return None;
        }
        match open % 2 {
            0 => Some(open / 2),
            _ => self.tries.get(open as usize / 2)?.outer,
        }
    }

    /// The run can come to `pc` like this. `Some(true)` where that is news, and
    /// `None` where it came there before with other tries open.
    fn reach(&mut self, pc: u32, now: Reached) -> Option<bool> {
        let before = self.at.get_mut(pc as usize)?;
        if before.open == NOT_YET {
            *before = now;
            return Some(true);
        }
        if before.open != now.open {
            return None;
        }
        let differs = before.nest != now.nest && before.nest != SEVERAL;
        if differs {
            before.nest = SEVERAL;
        }
        Some(differs)
    }

    /// [`Walk::reach`], and the walk goes on from there where that is news.
    fn lead(&mut self, pc: u32, now: Reached) -> Option<()> {
        if self.reach(pc, now)? {
            self.work.push(pc);
        }
        Some(())
    }

    /// Follow the code from `pc`, which was reached, to where it ends or is known.
    /// `None` where the function isn't quiet.
    fn follow(&mut self, mut pc: u32) -> Option<()> {
        loop {
            let d = self.code.get(pc as usize)?.as_ref()?;
            let Reached { mut open, mut nest } = *self.at.get(pc as usize)?;
            // A body that was left with no `try.leave` is open and takes nothing.
            if let Some(inside) = self.body(open) {
                let handler = self.tries.get(inside as usize)?.handler;
                let of = self.handlers.get(handler as usize)?;
                if !(of.pc_start..of.pc_end).contains(&pc) {
                    return None;
                }
            }
            match d.op {
                Op::RET | Op::TAILCALL | Op::THROW => return Some(()),
                Op::STEPS => nest = d.a,
                Op::BURN_ENTER | Op::PACK if open != NO_TRY => return None,
                Op::TRY_LEAVE if open == NO_TRY => return None,
                Op::TRY_LEAVE => open = self.tries.get(open as usize / 2)?.around,
                Op::TRY_ENTER => open = self.open(d.b_u, open, nest)?,
                _ => {}
            }
            let on = Reached { open, nest };
            let info = d.op.info();
            for (kind, by) in [(info.b, d.b_s), (info.c, d.c_s)] {
                if kind == OperandKind::Jump {
                    let to = i64::from(d.pc) + 1 + i64::from(by);
                    self.lead(u32::try_from(to).ok()?, on)?;
                }
            }
            if matches!(d.op, Op::JMP | Op::LOOP) {
                return Some(());
            }
            pc = d.pc + d.width;
            if !self.reach(pc, on)? {
                return Some(());
            }
        }
    }

    /// A `try.enter` of `handler` is reached, with these tries open. Its catch can
    /// be reached from anywhere in its body. What is open in the body.
    ///
    /// It counts as another `try` each time. So where the walk comes here again,
    /// since it's reached in different loops, what stands behind it is reached with
    /// other tries open than before, and the function isn't quiet. The same goes for
    /// the catch of a handler that is opened at two places.
    fn open(&mut self, handler: u32, around: u32, nest: u32) -> Option<u32> {
        let catch = self.handlers.get(handler as usize)?.handler_pc;
        let body = u32::try_from(self.tries.len()).ok()?.checked_mul(2)?;
        let outer = self.body(around);
        self.tries.push(Try {
            handler,
            nest,
            around,
            outer,
        });
        let open = body + 1;
        self.lead(catch, Reached { open, nest })?;
        Some(body)
    }

    /// The table, once everything was followed. An instruction that nothing leads
    /// to doesn't part two rows.
    fn table(&self) -> Quiet {
        let mut rows: Vec<Takes> = Vec::new();
        let mut last = None;
        for d in self.code.iter().flatten() {
            let open = self.at.get(d.pc as usize).map_or(NOT_YET, |at| at.open);
            if open == NOT_YET {
                continue;
            }
            let body = self.body(open);
            let of = body.and_then(|body| self.tries.get(body as usize));
            let to = d.pc + d.width;
            match (of, rows.last_mut()) {
                (Some(_), Some(row)) if body == last => row.to = to,
                (Some(of), _) => rows.push(Takes {
                    from: d.pc,
                    to,
                    handler: of.handler,
                    nest: of.nest,
                }),
                (None, _) => {}
            }
            last = body;
        }
        Quiet { rows }
    }
}
