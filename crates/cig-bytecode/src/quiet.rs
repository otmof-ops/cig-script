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
//! - only an error comes into a `finally`. Each other way out of its `try` closes that
//!   (`try.leave 1`) and has a copy of the block behind it. A `finally` that a
//!   `try.leave 0` leads into goes on, when it ends, to what is only known when it
//!   begins;
//! - no burn is opened in a `try`. The `try` would have to close what a `break`
//!   or an error left open;
//! - `pack` is in none: it asks whether one is open;
//! - a handler is opened by one `try.enter`, its body lies in its range for as
//!   long as it's open, and no `try.leave` stands where none is open.
//!
//! **An error that waits** is the one thing that is recorded. It comes into a `finally`,
//! which may run anything before it is raised again: the VM keeps it until then, and the
//! table says of each place how many of them there are, so that an error which lands
//! somewhere else drops the ones it goes past. Where nothing is raised there is none.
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

/// The tries of a function that needs no record of them: where an error lands, by the pc
/// it was raised at. Only [`Quiet::of`] makes one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Quiet {
    /// By their first pc. No two of them share one.
    rows: Vec<Row>,
    /// The `try.leave`s in a `finally` of its own, by pc: an error waits there, and no longer
    /// behind them.
    ends: Vec<u32>,
}

/// Between two pcs, where what is raised there lands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    /// The first pc.
    pub from: u32,
    /// The pc after the last one.
    pub to: u32,
    /// An error. `None` where it leaves the function.
    pub error: Option<Takes>,
    /// What ends a script that has asked for its end (`exit`): no catch takes that.
    pub exit: Option<Takes>,
}

/// The handler that takes what is raised.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Takes {
    /// Its place among the function's.
    pub handler: u32,
    /// How many loops the function is in where the `try` is opened: as many as
    /// it is in when its catch or its `finally` begins.
    pub nest: u32,
    /// The error lands in the `finally`, and waits there until that ends. Otherwise the
    /// catch has it.
    pub waits: bool,
    /// How many others wait around the `try`, in `finally`s that it stands in. Any more
    /// than these are dropped: the error comes out of the `finally`s they wait in.
    pub others: u32,
}

impl Quiet {
    /// The table of `f`, where that is quiet. `None` where it isn't, and where it
    /// has no handler at all: then there is nothing to say.
    ///
    /// `f` was verified, and `code` is its decoded table
    /// ([`crate::decode_table`]). Each instruction is looked at once, and those
    /// that are reached in different loops twice.
    pub fn of(f: &Function, code: &[Option<DecodedInstr>]) -> Option<Quiet> {
        if f.handlers.is_empty() {
            return None;
        }
        let mut walk = Walk {
            handlers: &f.handlers,
            code,
            at: vec![Reached::NEVER; code.len()],
            tries: Vec::with_capacity(f.handlers.len()),
            work: Vec::new(),
            ends: Vec::new(),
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
        self.row(pc)?.error.as_ref()
    }

    /// The same once the script has asked for its end. Then no catch takes what is raised,
    /// and a `finally` does.
    pub fn after_exit(&self, pc: usize) -> Option<&Takes> {
        self.row(pc)?.exit.as_ref()
    }

    #[inline]
    fn row(&self, pc: usize) -> Option<&Row> {
        let behind = self.rows.partition_point(|row| row.from as usize <= pc);
        let row = self.rows.get(behind.checked_sub(1)?)?;
        (pc < row.to as usize).then_some(row)
    }

    /// Whether an error waits at the `try.leave` at `pc`: with `A = 0` it goes on there, and
    /// is dropped with any other. Every other `try.leave` has nothing to do.
    #[inline]
    pub fn ends_a_finally(&self, pc: u32) -> bool {
        !self.ends.is_empty() && self.ends.binary_search(&pc).is_ok()
    }

    /// The whole table, by pc.
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }
}

/// How an instruction is reached.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Reached {
    /// The innermost open `try` and which part of it this is ([`within`]). Or [`NO_TRY`],
    /// or [`NOT_YET`].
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

/// The parts of a `try`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Body,
    Catch,
    /// Its `finally`, which an error came into.
    Finally,
}

/// So many of them.
const PARTS: u32 = 3;

/// The `part` of the `try` with this place in [`Walk::tries`], as [`Reached::open`] says it.
fn within(of: usize, part: Part) -> Option<u32> {
    let of = u32::try_from(of).ok()?.checked_mul(PARTS)?;
    let open = of.checked_add(part as u32)?;
    (open < NOT_YET).then_some(open)
}

/// The other way round.
fn part_of(open: u32) -> (usize, Part) {
    let part = match open % PARTS {
        0 => Part::Body,
        1 => Part::Catch,
        _ => Part::Finally,
    };
    ((open / PARTS) as usize, part)
}

/// Where something lands: in a `try` by its place in [`Walk::tries`], and whether in its
/// `finally`.
type Lands = Option<(u32, bool)>;

/// A `try` that the walk came to.
struct Try {
    handler: u32,
    nest: u32,
    has_a_catch: bool,
    has_a_finally: bool,
    /// What was open where it was opened, as [`Reached::open`] says it.
    around: u32,
    /// The innermost `try` around it whose body it is in, by its place among them.
    outer: Option<u32>,
    /// Where an error lands that it doesn't take, and what is raised after `exit()`.
    error: Lands,
    exit: Lands,
    /// How many errors wait where it is opened.
    others: u32,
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
    /// The `try.leave`s that end a `finally`.
    ends: Vec<u32>,
}

impl Walk<'_> {
    /// The innermost of the open tries whose body this is.
    fn body(&self, open: u32) -> Option<u32> {
        if open == NO_TRY {
            return None;
        }
        match part_of(open) {
            (of, Part::Body) => u32::try_from(of).ok(),
            (of, _) => self.tries.get(of)?.outer,
        }
    }

    /// Where an error lands with these tries open, and what is raised after `exit()`.
    fn lands(&self, open: u32) -> (Lands, Lands) {
        if open == NO_TRY {
            return (None, None);
        }
        let (at, part) = part_of(open);
        let Some(of) = self.tries.get(at) else {
            return (None, None);
        };
        let its = |waits| Some((at as u32, waits));
        let waits = part != Part::Finally && of.has_a_finally;
        let exit = if waits { its(true) } else { of.exit };
        let error = match part {
            Part::Body if of.has_a_catch => its(false),
            _ if waits => its(true),
            _ => of.error,
        };
        (error, exit)
    }

    /// How many errors wait with these tries open.
    fn waiting(&self, open: u32) -> u32 {
        if open == NO_TRY {
            return 0;
        }
        let (at, part) = part_of(open);
        let others = self.tries.get(at).map_or(0, |of| of.others);
        others + u32::from(part == Part::Finally)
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
                Op::TRY_LEAVE => {
                    let (at, part) = part_of(open);
                    let of = self.tries.get(at)?;
                    let around = of.around;
                    match part {
                        Part::Finally => {
                            self.ends.push(pc);
                            if d.a == 0 {
                                // The error that waits is raised again.
                                return Some(());
                            }
                        }
                        // It goes on somewhere when it ends, and only who comes knows where.
                        _ if of.has_a_finally && d.a == 0 => return None,
                        _ => {}
                    }
                    open = around;
                }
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

    /// A `try.enter` of `handler` is reached, with these tries open. Its catch and its
    /// `finally` can be reached from anywhere in its body. What is open in the body.
    ///
    /// It counts as another `try` each time. So where the walk comes here again,
    /// since it's reached in different loops, what stands behind it is reached with
    /// other tries open than before, and the function isn't quiet. The same goes for
    /// the catch of a handler that is opened at two places.
    fn open(&mut self, handler: u32, around: u32, nest: u32) -> Option<u32> {
        let of = self.handlers.get(handler as usize)?;
        let (catch, finally) = (of.handler_pc, of.finally_pc);
        let at = self.tries.len();
        let (error, exit) = self.lands(around);
        let outer = self.body(around);
        // What is raised in this body after `exit()` may be for the one around it. That takes
        // it if its range does.
        if let Some(outer) = outer {
            let handler = self.tries.get(outer as usize)?.handler;
            let outer = self.handlers.get(handler as usize)?;
            if of.pc_start < outer.pc_start || outer.pc_end < of.pc_end {
                return None;
            }
        }
        let its = Try {
            handler,
            nest,
            has_a_catch: catch != finally,
            has_a_finally: finally != RESERVED_U32,
            around,
            outer,
            error,
            exit,
            others: self.waiting(around),
        };
        let has = [
            (its.has_a_catch, catch, Part::Catch),
            (its.has_a_finally, finally, Part::Finally),
        ];
        self.tries.push(its);
        for (_, pc, part) in has.into_iter().filter(|(has, ..)| *has) {
            let open = within(at, part)?;
            self.lead(pc, Reached { open, nest })?;
        }
        within(at, Part::Body)
    }

    /// The table, once everything was followed. An instruction that nothing leads
    /// to doesn't part two rows.
    fn table(&mut self) -> Quiet {
        let takes = |lands: Lands| {
            let (at, waits) = lands?;
            let of = self.tries.get(at as usize)?;
            Some(Takes {
                handler: of.handler,
                nest: of.nest,
                waits,
                others: of.others,
            })
        };
        let mut rows: Vec<Row> = Vec::new();
        let mut last = (None, None);
        for d in self.code.iter().flatten() {
            let open = self.at.get(d.pc as usize).map_or(NOT_YET, |at| at.open);
            if open == NOT_YET {
                continue;
            }
            let now = self.lands(open);
            let to = d.pc + d.width;
            match rows.last_mut() {
                _ if now == (None, None) => {}
                Some(row) if now == last => row.to = to,
                _ => rows.push(Row {
                    from: d.pc,
                    to,
                    error: takes(now.0),
                    exit: takes(now.1),
                }),
            }
            last = now;
        }
        let mut ends = std::mem::take(&mut self.ends);
        ends.sort_unstable();
        ends.dedup();
        Quiet { rows, ends }
    }
}
