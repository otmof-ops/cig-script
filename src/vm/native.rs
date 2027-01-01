// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Native code under the VM (cig-compile's decisions 0005 and 0006).
//!
//! A stage `c` program holds machine code for some of its functions,
//! each compiled for one row of argument types (ints, floats, bools and
//! null, as raw 64-bit slots). At a `call` of such a function with
//! arguments of one of its rows the VM runs the native code instead of
//! pushing a frame ([`super::Machine::call_here`]); for any other call
//! it runs the bytecode, as it does for every other function.
//!
//! **Native code never makes an error.** Where the tree-walker would
//! raise one, it leaves with the place and the operands, and the error
//! is made here by the interpreter's own function from them
//! ([`Native::run`]): the operator, the range check, the step counter,
//! the depth error. So its code, message, hint and position are the
//! tree-walker's.
//!
//! **The counts stay exact.** Native code is given the steps left of the
//! budget and takes one at each step mark; what it took is added to the
//! interpreter's count when it comes back, however it comes back. It is
//! given the calls left before the depth limit, and is entered only
//! where the stack has room for that many ([`has_room`]).

use super::{Lines, Word};
#[cfg(test)]
use cig_bytecode::opcode::Op;

use crate::diagnostics::{internal, Diagnostic};
use crate::interp::ops::{binary, negate, range_fits};
use crate::interp::{depth_exceeded, Interp};
use crate::syntax::ast::BinOp;
use crate::syntax::span::Span;
use crate::value::Value;
use cig_bytecode::DecodedInstr;
#[cfg(test)]
use cig_native::by_hand;
use cig_native::frames::{signature, Functions};
#[cfg(test)]
use cig_native::frames::{Frame, NEW};
use cig_native::layout;
use cig_native::{
    op, Code, Context, Exit, Host, InTurn, Placed, Record, Rule, Site, Stop, Tables, Ty, MAX_ARGS,
    MAX_BODY_FRAME, MAX_FRAME,
};
use std::cell::{Cell, OnceCell, Ref, RefCell};
use std::rc::Rc;

/// A pc that is no resume point, in [`BodyEntry::resume_at`]. `u32::MAX`,
/// so a `.get(pc).copied().filter(...)` is a load and a compare.
pub(crate) const NO_RESUME: u32 = u32::MAX;

/// How many failed guesses of a body, entered at one resume point, are
/// counted before their rate is looked at.
const MISS_WINDOW: u32 = 64;

/// The guesses of a body entered at one resume point fail too often
/// when more than one fails in this many steps of its own: the steps
/// its machine code counted, entered there, which is the work the body
/// did in place of the interpreter.
const STEPS_A_MISS: u64 = 16;

/// The steps a call counts for there that machine code made by itself. The
/// runtime does not see the steps of such a call unless it looks while the call
/// runs, and what it saved is the call itself: hundreds of instructions, where
/// a step saves tens.
const STEPS_A_CALL: u64 = 8;

/// The steps a body is given at a time in a run that is to stay in hand
/// ([`BodyEntry::share`]; decision 0017, section 1). When they are counted its
/// machine code leaves, as it does where the budget ends, the run looks at what
/// is due, and the loop is machine code again from its next turn on. So a run
/// that is in one loop for hours comes by some twenty times a second, and that
/// costs it one turn on the bytecode each time.
pub(crate) const SLICE: u32 = 1 << 24;

/// The share of a body that is given whatever the budget holds.
pub(super) const WHOLE: u32 = u32::MAX;

/// A function's instructions with none at a resume point of its body:
/// the decoded code, and the words the fast loop reads, kept alike.
pub(crate) struct Between {
    pub(super) code: Box<[Option<DecodedInstr>]>,
    pub(super) words: Box<[Word]>,
}

/// There is a body: one value of a byte. The cell that a function's body is found in says by
/// the others that nobody has asked for it, or that there is none. Without them it would take
/// 64 bytes more.
#[repr(u8)]
#[derive(Clone, Copy)]
enum There {
    Is = 1,
}

/// One function's body as the VM finds it: where it lies in [`Code`], the
/// pc of each resume point, and (indexed by first-word pc) the resume
/// index at that pc, or [`NO_RESUME`].
///
/// Two lines of the cache, on both of them: the driver finds a function's body
/// by a multiple of that size, which is a shift.
#[repr(align(64))]
pub(crate) struct BodyEntry {
    /// The body's index in the tables. For a compiled program that is
    /// its index in the program's one mapped code. For a body of an
    /// entry of the native cache it finds the body's own code
    /// ([`Native::own`]), where the body is alone, at index 0.
    code_index: usize,
    /// For each first-word pc of the function, the resume index at that
    /// pc, else [`NO_RESUME`]: the driver's lookup is one load and one
    /// compare per instruction. A resume point the VM gave up
    /// ([`BodyEntry::missed`]) is [`NO_RESUME`] from then on.
    resume_at: Box<[Cell<u32>]>,
    /// The function's instructions as the fast loop reads them between
    /// two resume points: its decoded code, with no instruction where a
    /// resume point is. The loop stops where it finds none, so it stops
    /// before a resume point with no test of its own, and a function
    /// with a body runs the rest of its bytecode at the speed of one
    /// without. A resume point the VM gave up has its instruction back.
    between: RefCell<Between>,
    /// For each resume index, the instruction `between` has none for, and
    /// its word.
    taken: Box<[Option<(DecodedInstr, Word)>]>,
    /// For each resume index, its pc and the counts the give-up rule keeps
    /// of the body entered there ([`Pair`]). One pair a resume point, never one
    /// a body: a way in that fails at every entry is judged on what the
    /// body did entered that way, whatever a loop of the same body
    /// counts entered another (decision 0008, section 4).
    pairs: Box<[Pair]>,
    /// The steps the body counted that `pairs` no longer hold: each look of
    /// the give-up rule starts a point's count again.
    before: Cell<u64>,
    /// The steps its machine code is given at a time: a [`SLICE`], a trial's
    /// turn, none while it is off for one, or [`WHOLE`] for no end but the
    /// budget's. The code of a run has a way in at each of its loops
    /// ([`cig_native::INTERFACE`]), so it can be left at any step: the frame is
    /// back within a turn, or the loop is the bytecode's anyway.
    share: Cell<u32>,
    _there: There,
    /// A trial of the run found the bytecode the faster ([`BodyEntry::close`]).
    given_up: Cell<bool>,
    /// The calls that its machine code left to the VM to make.
    carried: Cell<u32>,
    /// The calls it has in place; `None`, for most, where it has none.
    calls: Option<Box<Calls>>,
}

/// The calls a body has in place ([`Placed`]), as the VM makes their frames:
/// reckoned once, from the instructions of the functions they are in.
#[derive(Default)]
pub(crate) struct Calls {
    each: Vec<Call>,
    /// The registers of theirs that have a function which nobody has made.
    late: Vec<Late>,
    /// The registers of the body's own function that have a cell in the bytecode for the sake of such
    /// functions alone. Nobody else shares the variable while machine code runs, so it lies in the
    /// register by itself: out of the cell where the body is entered, and in one where it stops
    /// ([`Machine::takes_out_of_cells`](super::Machine::takes_out_of_cells)).
    pub(super) alone: Vec<usize>,
    /// Where the bytecode of the body's own function has made a function by now that nobody has made
    /// here, or that shares one of those variables: from behind the `closure`, by its pc, up to the
    /// call that it's for. The body isn't entered there ([`Calls::is_half_way`]).
    half_way: Vec<(u32, u32)>,
    /// The lowest register that one of these calls leaves something in, when it's over: such a
    /// function can lie from there on, and nobody reads it any more.
    pub(super) left_from: usize,
    /// How many registers from the body's `R(0)` they reach, and where the
    /// last of their functions' registers start.
    pub(super) regs: usize,
    pub(super) last: usize,
    /// The most of them that are one in another.
    pub(super) deep: usize,
}

/// One call a body has in place.
#[derive(Clone, Copy)]
pub(crate) struct Call {
    /// The call it is inside of, counted from 1; 0 in the body's own function.
    pub(super) within: u32,
    /// The pc of the `callf`, in the function it is in, and the one after it.
    pub(super) pc: u32,
    pub(super) after: usize,
    /// The function it calls, and that one's `R(0)`, counted from the body's.
    pub(super) func: usize,
    pub(super) first: usize,
    /// The register that has the function that is called, if one has it.
    pub(super) holds: usize,
    pub(super) by: By,
}

/// A register of a call in place that has a function which nobody has made: in
/// `each(xs, pack(x) { .. })` that's the one of the argument, and in `each` the one that is called.
///
/// Machine code has that function in place where it's called, and what it captured where it lies. So
/// the register has null in it. The bytecode has the function there from the instruction that puts it
/// there up to the call, and a body can stop anywhere between the two, at the call as well. So
/// whoever makes frames puts the function into each register that has it where the frames stand, and
/// where machine code goes on after that, it's null again ([`Host::step_out`]).
#[derive(Clone, Copy)]
pub(crate) struct Late {
    /// The call in place whose function makes the call, counted from 1; 0 is the body's own.
    within: u32,
    /// The pcs of the instruction that puts it there, and of the call. There is one way from the one
    /// to the other.
    from: u32,
    to: u32,
    pub(super) is: Is,
    /// The register, counted from the body's `R(0)`.
    pub(super) register: usize,
}

/// Where such a function comes from.
#[derive(Clone, Copy)]
pub(crate) enum Is {
    /// The `closure` of this function, right in front of the call.
    Made(usize),
    /// A `mov` from this register, counted likewise, which has it: one of the function around.
    From(usize),
}

/// Who makes a call that a body has in place.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum By {
    /// A `callf`, which names the function.
    Name,
    /// A `call`, of the function that the register below its own holds.
    Value,
    /// A builtin, in a `callm`: for one item of a list after another, a function that is
    /// written there ([`layout::WALK_LIST`]).
    Builtin,
    /// The same of a function that the register behind the `callm`'s `R(A)` holds.
    Handed,
}

impl By {
    /// Whether it's a builtin that makes the call.
    pub(super) fn is_a_builtin(self) -> bool {
        matches!(self, By::Builtin | By::Handed)
    }
}

impl Calls {
    /// Another stretch of [`Calls::half_way`], and the lowest register that the call at its end leaves
    /// something in.
    pub(super) fn add_half_way(&mut self, (from, to): (u32, u32), first: usize) {
        self.left_from = match self.half_way.is_empty() {
            true => first,
            false => self.left_from.min(first),
        };
        self.half_way.push((from, to));
    }

    /// Whether the bytecode at `pc` of the body's own function has a function already that shares a
    /// variable with it which the body takes for its own, or that isn't there for it.
    fn is_half_way(&self, pc: u32) -> bool {
        self.half_way
            .iter()
            .any(|(from, to)| *from < pc && pc <= *to)
    }

    /// The call the body names `within` ([`Context::within`]).
    #[inline]
    pub(super) fn call(&self, within: u32) -> Option<Call> {
        self.each.get((within as usize).checked_sub(1)?).copied()
    }

    /// The call `placed` is one of these, after the ones that are there: its
    /// function has `regs` registers, and the instruction its `a` and its
    /// width. The function that the call is in has `own` registers.
    pub(super) fn add(
        &mut self,
        placed: Placed,
        (a, width, by): (u32, u32, By),
        (own, regs): (usize, usize),
    ) -> Option<()> {
        let around = match placed.within {
            0 => 0,
            within => self.call(within)?.first,
        };
        let first = match by.is_a_builtin() {
            true => own.checked_add(layout::WALK_FIRST as usize)?,
            false => (a as usize).checked_add(1)?,
        };
        let first = around.checked_add(first)?;
        // It's the register of a call's result, or a builtin's argument.
        let holds = (a as usize).checked_add(usize::from(by == By::Handed))?;
        self.each.push(Call {
            within: placed.within,
            pc: placed.pc,
            after: placed.pc.checked_add(width)? as usize,
            func: placed.func as usize,
            first,
            holds: around.checked_add(holds)?,
            by,
        });
        self.regs = self.regs.max(first.checked_add(regs)?);
        self.last = self.last.max(first);
        self.deep = self.deep.max(self.nested(self.each.len() as u32));
        Some(())
    }

    /// Call `call` has a function that nobody has made in register `a` of the function that it's
    /// made in: the instruction that puts it there, at `pc`, is a `closure` of a function, or a `mov`
    /// from another register there.
    pub(super) fn add_late(&mut self, call: u32, (pc, a): (u32, u32), is: Is) -> Option<()> {
        let of = self.call(call)?;
        let around = match of.within {
            0 => 0,
            within => self.call(within)?.first,
        };
        let register = around.checked_add(a as usize)?;
        let is = match is {
            Is::Made(func) => Is::Made(func),
            Is::From(from) => Is::From(around.checked_add(from)?),
        };
        // It's one of its arguments, or the function itself.
        (register >= of.first || register == of.holds).then_some(())?;
        // (And it's in front of the call.)
        (pc < of.pc).then_some(())?;
        self.late.push(Late {
            within: of.within,
            from: pc,
            to: of.pc,
            is,
            register,
        });
        Some(())
    }

    /// Whether nobody has made the function that the `closure` at `pc` of the body's own function makes.
    pub(super) fn is_late_at(&self, pc: u32) -> bool {
        let mut all = self.late.iter();
        all.any(|late| (late.within, late.from) == (0, pc) && matches!(late.is, Is::Made(_)))
    }

    /// The registers of call `within` (0 is the body's own function) that have a function which
    /// nobody has made, where that one stands at `pc`. One that's handed on comes behind the one
    /// that it's from.
    pub(super) fn late(&self, within: u32, pc: u32) -> impl Iterator<Item = Late> + '_ {
        let is_there = move |late: &&Late| late.within == within && late.from < pc && pc <= late.to;
        self.late.iter().filter(is_there).copied()
    }

    /// The call at `pc` of the function of call `within` (0 is the body's own), if that has only
    /// one in place there.
    pub(super) fn only_at(&self, within: u32, pc: u32) -> Option<&Call> {
        let mut all = self
            .each
            .iter()
            .filter(|call| (call.within, call.pc) == (within, pc));
        all.next().filter(|_| all.next().is_none())
    }

    /// How many calls call `within` is in, itself among them.
    fn nested(&self, within: u32) -> usize {
        let around = |within: &u32| self.call(*within).map(|call| call.within);
        std::iter::successors(Some(within), around)
            .take_while(|within| *within != 0)
            .count()
    }

    /// The call of `func` at `pc` of the function the body is in, `within`.
    pub(super) fn at(&self, within: u32, pc: u32, func: usize) -> Option<u32> {
        let it = (within, pc, func);
        let at = self
            .each
            .iter()
            .position(|c| (c.within, c.pc, c.func) == it);
        at.map(|at| at as u32 + 1)
    }
}

/// A function's body as the tables give it.
struct Row {
    /// Its index in them.
    index: usize,
    resumes: Vec<u32>,
    calls: Vec<Placed>,
}

impl Row {
    /// The body at `index` of the tables.
    fn of(index: usize, body: cig_native::Body) -> Row {
        Row {
            index,
            resumes: body.resumes,
            calls: body.calls,
        }
    }

    /// The tests' body `index`, with resume points `resumes`.
    #[cfg(test)]
    fn resuming(index: usize, resumes: Vec<u32>) -> Row {
        Row {
            index,
            resumes,
            calls: Vec::new(),
        }
    }
}

/// The give-up rule's counts of one resume point of a body: what the
/// body did, entered there, since the rule last looked
/// ([`BodyEntry::missed`]).
///
/// The VM finds a point's pair once, where it enters the body
/// ([`BodyEntry::pair`]), and the host holds it for that entry: the
/// steps the body counts are added through the reference, with no
/// lookup of their own.
pub(crate) struct Pair {
    /// The steps the body's machine code has counted, entered at this
    /// point, since `misses` was last zero: its own work, which its
    /// failed guesses are set against. Not the run's steps, and not the
    /// steps of the body entered at another point: what the rest of a
    /// program does, or the rest of the function, says nothing about
    /// whether this way in pays for itself.
    own: Cell<u64>,
    /// The guesses that failed in the body entered at this point since
    /// `misses` was last zero.
    misses: Cell<u32>,
    /// The first-word pc of the resume point.
    pc: u32,
}

impl Pair {
    /// Count `steps` the body's machine code took from the budget,
    /// entered at this pair's resume point: the work the failed guesses
    /// of that point are set against ([`BodyEntry::missed`]). The VM
    /// calls it wherever it takes a body's count of steps into the
    /// run's.
    #[inline]
    pub(crate) fn counted(&self, steps: u64) {
        self.own.set(self.own.get().saturating_add(steps));
    }
}

/// A leave on a guess ([`Native::left`]).
#[derive(Clone, Copy, Debug)]
pub(super) struct Leave {
    /// The function whose body left, and the resume index it was entered at.
    of: (usize, u32),
    /// Where it stopped: a function, its own or one it has a call of in place,
    /// and a pc of it.
    place: (usize, u32),
    /// How many frames there were up to the body's own, and the steps that the
    /// run had counted.
    pub(super) frames: usize,
    steps: u64,
}

impl BodyEntry {
    /// The body with index `code_index` in the mapped code and resume
    /// points `pcs`, held against its function's instructions, `lines`:
    /// one place a word, with an instruction where one starts, and the
    /// words the fast loop reads of a function without a body
    /// ([`Word::paired`]). `None` when a resume point starts none: such a
    /// body is never entered.
    ///
    /// Two `steps` counted in one stay so between two resume points, and
    /// the loop runs a turn there as it does anywhere. Where the second is
    /// a resume point they are two again: the loop would go on past it. (The
    /// same of any two that one word runs: [`Word::leave_out_tries`].)
    fn resolve(code_index: usize, pcs: &[u32], lines: Lines<'_>) -> Option<BodyEntry> {
        let resume_at: Box<[Cell<u32>]> = lines.code.iter().map(|_| Cell::new(NO_RESUME)).collect();
        let pair_at = |pc: &u32| Pair {
            own: Cell::new(0),
            misses: Cell::new(0),
            pc: *pc,
        };
        let mut code = lines.code.to_vec();
        let mut words = lines.words.to_vec();
        for before in pcs.iter().filter_map(|pc| pc.checked_sub(1)) {
            let before = before as usize;
            if let (Some(word), Some(Some(d))) = (words.get_mut(before), lines.code.get(before)) {
                *word = word.alone(d);
            }
        }
        let mut taken = Vec::with_capacity(pcs.len());
        for (at, pc) in pcs.iter().enumerate() {
            let p = *pc as usize;
            let here = (*lines.code.get(p)?)?;
            let word = *words.get(p)?;
            resume_at.get(p)?.set(u32::try_from(at).ok()?);
            *code.get_mut(p)? = None;
            *words.get_mut(p)? = Word::NONE;
            taken.push(Some((here, word)));
        }
        Some(BodyEntry {
            code_index,
            resume_at,
            between: RefCell::new(Between {
                code: code.into(),
                words: words.into(),
            }),
            taken: taken.into(),
            pairs: pcs.iter().map(pair_at).collect(),
            before: Cell::new(0),
            share: Cell::new(WHOLE),
            _there: There::Is,
            given_up: Cell::new(false),
            carried: Cell::new(0),
            calls: None,
        })
    }

    /// The calls it has in place, where it has any.
    #[inline]
    pub(super) fn calls(&self) -> Option<&Calls> {
        self.calls.as_deref()
    }

    /// What machine code does that has the VM run each of the function's instructions and
    /// counts the steps itself: it goes on from `pc` until it has no more of them, or the VM
    /// says that it isn't to.
    #[cfg(test)]
    fn goes_on<H: Host>(&self, mut pc: u32, ctx: &mut Context, host: &mut H) -> Stop {
        loop {
            let d = match self.at(pc as usize) {
                Some(at) => self.taken[at as usize].expect("a way in").0,
                None => {
                    let between = self.between().expect("no loop runs in a body's turn");
                    between.code[pc as usize].expect("an instruction")
                }
            };
            let next = pc + d.width;
            if d.op == Op::STEPS {
                let steps = i64::from(d.b_u);
                if ctx.steps_left < steps {
                    return Stop::At(pc);
                }
                ctx.steps_left -= steps;
                pc = next;
                continue;
            }
            match host.run(ctx, pc, next) {
                // What it leaves to the driver, as a return, it stops at.
                Stop::At(on) if on != pc => pc = on,
                stop => return stop,
            }
        }
    }

    /// The pc of the instruction after the one at `pc`: one word on, or two
    /// where the word there starts none.
    #[cfg(test)]
    fn next_after(&self, pc: u32) -> u32 {
        let next = pc.saturating_add(1);
        let between = self.between().expect("no loop runs in a body's turn");
        let starts = |pc: u32| {
            self.at(pc as usize).is_some()
                || between.code.get(pc as usize).is_some_and(Option::is_some)
        };
        match starts(next) {
            true => next,
            false => next.saturating_add(1),
        }
    }

    /// The function's instructions with none at a resume point, for the
    /// fast loop between two of them. `None` while a resume point is
    /// being given up, which no run of that loop overlaps.
    #[inline]
    pub(crate) fn between(&self) -> Option<Ref<'_, Between>> {
        self.between.try_borrow().ok()
    }

    /// The counts of resume index `at`: where the steps the body counts,
    /// entered there, are kept ([`Pair::counted`]). `None` for an index
    /// the body has no resume point at. The VM asks once an entry.
    #[inline]
    pub(crate) fn pair(&self, at: u32) -> Option<&Pair> {
        self.pairs.get(at as usize)
    }

    /// How many words the function's code has: where the tests' plain-Rust
    /// body runs to.
    #[cfg(test)]
    fn code_len(&self) -> u32 {
        self.resume_at.len() as u32
    }

    /// The steps the body's machine code counted, entered at any of its
    /// resume points.
    pub(super) fn own_steps(&self) -> u64 {
        let own = self.pairs.iter().map(|pair| pair.own.get());
        own.fold(self.before.get(), u64::saturating_add)
    }

    /// The VM makes a call for the body's machine code, and carries it to its return.
    pub(super) fn carries_a_call(&self) {
        self.carried.set(self.carried.get().saturating_add(1));
    }

    /// The part of `budget` the body's machine code is given now: when it is
    /// entered, and each time the interpreter has run something for it.
    #[inline(always)]
    pub(crate) fn given(&self, budget: i64) -> i64 {
        match self.share.get() {
            WHOLE => budget,
            share => budget.min(i64::from(share)),
        }
    }

    /// What the body's machine code is given where it is entered, and the count at which that is
    /// used up, whatever it has the interpreter run in between.
    #[inline(always)]
    pub(super) fn share_of(&self, interp: &Interp) -> (i64, u64) {
        let given = self.given(budget_for(interp)).max(0) as u64;
        let steps = interp.steps();
        let until = steps.saturating_add(given).min(interp.code_until());
        (until.saturating_sub(steps) as i64, until)
    }

    /// Give its machine code `steps` at a time from here on.
    fn give(&self, steps: u32) {
        self.share.set(steps);
    }

    /// The body is entered nowhere any more, since a trial found the bytecode
    /// the faster: each of its resume points is closed, as
    /// [`BodyEntry::missed`] closes one.
    pub(super) fn close(&self) {
        self.given_up.set(true);
        (0..self.pairs.len()).for_each(|at| self.close_at(at));
    }

    /// Count a guess that failed in native code entered at resume index
    /// `at` (an inline form met operands it does not cover, and the
    /// interpreter ran the instruction). `true` when the guesses of the
    /// body entered there fail too often for its machine code to be
    /// worth entering there: more than one in [`STEPS_A_MISS`] steps of
    /// its own, over the last [`MISS_WINDOW`] failures. The resume point
    /// is then one no longer, and the caller gives the frame back to
    /// the bytecode. The body's other resume points stand, each with
    /// its own counts.
    ///
    /// What a failed guess costs is a call into the runtime where the
    /// interpreter would have run the instruction in a few nanoseconds;
    /// a loop that fails one every time round is slower compiled than
    /// not. So the loss is bounded: at most [`MISS_WINDOW`] such calls
    /// at that rate, twice over, before the bytecode has the loop back.
    ///
    /// The steps are the point's own ([`Pair::counted`]): the ones the
    /// body counted in the entries made there, never the run's and
    /// never another point's. Set against the run's, a body that failed
    /// at every entry kept its place in any program that did other work
    /// between two entries: the rest of the run supplied steps faster
    /// than the body could fail. Set against the whole body's, a way in
    /// that failed at every entry kept its place beside a loop of the
    /// same body that paid, and a loop that paid could lose its point
    /// to the failures of a way in beside it.
    ///
    /// `calls` says how often machine code called the function by itself since
    /// the last look ([`STEPS_A_CALL`]). It is asked at a look alone, and only of
    /// the way in at the function's first instruction, which such a call takes.
    ///
    /// Always inlined. It has two callers in the source: a host's
    /// `again`, and [`Native::left`]. The host is made once for each
    /// machine that enters bodies: left to the compiler this became a
    /// function of its own when the second machine came, and a compiled
    /// program's `again` paid the call.
    #[inline(always)]
    pub(crate) fn missed(&self, at: u32, calls: impl FnOnce() -> u64) -> bool {
        // An index with no resume point has nothing to count at and
        // nothing to close.
        let Some(pair) = self.pairs.get(at as usize) else {
            return false;
        };
        let n = pair.misses.get().saturating_add(1);
        if n < MISS_WINDOW {
            pair.misses.set(n);
            return false;
        }
        // The look. The point's window starts from nothing whatever it
        // finds: neither count is carried into the next.
        pair.misses.set(0);
        let own = pair.own.replace(0);
        self.before.set(self.before.get().saturating_add(own));
        let calls = match pair.pc {
            0 => calls().saturating_mul(STEPS_A_CALL),
            _ => 0,
        };
        if own.saturating_add(calls) >= u64::from(MISS_WINDOW).saturating_mul(STEPS_A_MISS) {
            return false;
        }
        self.close_at(at as usize);
        true
    }

    /// The last guess that was counted at resume index `at` hasn't failed after all.
    fn takes_back(&self, at: u32) {
        if let Some(pair) = self.pairs.get(at as usize) {
            pair.misses.set(pair.misses.get().saturating_sub(1));
        }
    }

    /// Resume point `at` is one no longer: the bytecode has its instruction
    /// back, and the frame that comes to it goes on there.
    fn close_at(&self, at: usize) {
        let pc = self.pairs.get(at).map(|pair| pair.pc);
        if let Some(cell) = pc.and_then(|pc| self.resume_at.get(pc as usize)) {
            cell.set(NO_RESUME);
        }
        // The fast loop no longer stops there: the instruction is back.
        // While that loop holds the table (it runs no body, so it never
        // does here) the instruction stays out, and the loop stops at a
        // pc that is no resume point: the VM runs it and goes on.
        if let (Some(pc), Some((instr, own)), Ok(mut between)) = (
            pc,
            self.taken.get(at).copied().flatten(),
            self.between.try_borrow_mut(),
        ) {
            let Between { code, words } = &mut *between;
            if let (Some(slot), Some(word)) =
                (code.get_mut(pc as usize), words.get_mut(pc as usize))
            {
                *slot = Some(instr);
                *word = own;
            }
        }
    }

    /// The pcs of the resume points the give-up rule closed, ascending
    /// ([`Self::closed`] counts them).
    fn closed_pcs(&self) -> Vec<u32> {
        self.pcs_closed().collect()
    }

    fn pcs_closed(&self) -> impl Iterator<Item = u32> + '_ {
        let closed = |pc: &u32| {
            self.resume_at
                .get(*pc as usize)
                .is_some_and(|cell| cell.get() == NO_RESUME)
        };
        self.pairs.iter().map(|pair| pair.pc).filter(closed)
    }

    /// Whether the give-up rule has closed the last way in.
    pub(super) fn is_given_up(&self) -> bool {
        self.closed() == self.pairs.len()
    }

    /// How many of the body's resume points the give-up rule closed
    /// ([`Self::missed`]), read when a run has ended from the table the
    /// driver reads, where a closed point is [`NO_RESUME`] and an open
    /// one never is. Nothing is counted where a point closes, so a
    /// machine pays nothing for the count. A body's resume points are
    /// strictly ascending (the section's format holds them so), so each
    /// pc here is one point, and a point closed twice counts once.
    fn closed(&self) -> usize {
        self.pcs_closed().count()
    }

    /// The resume index at `pc`, when `pc` is one of the body's resume
    /// points.
    #[inline(always)]
    pub(crate) fn at(&self, pc: usize) -> Option<u32> {
        match self.resume_at.get(pc).map(Cell::get) {
            Some(x) if x != NO_RESUME => Some(x),
            _ => None,
        }
    }
}

/// What a program's native code has for one of its functions: an
/// entry, a body, both or neither ([`Native::has`]). One byte, which
/// each loaded function carries, so that a call (it may run as native
/// code) and a frame that comes on top (the driver may have a body to
/// enter) read it of the function they hold already. The loaded
/// function's own byte says besides whether its registers carry cells:
/// what the loop across calls and returns asks of a frame that comes on
/// top is one question ([`Has::drivers`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Has(u8);

impl Has {
    /// Neither: the function is bytecode alone.
    pub(super) const NEITHER: Has = Has(0);
    /// Not known yet: the program was offered native code it has not
    /// loaded. Taken to have both, so that whoever asks goes the exact
    /// way, which loads the code; every function is told again then.
    pub(super) const UNKNOWN: Has = Has(Has::ENTRY | Has::BODY);
    const ENTRY: u8 = 1;
    const BODY: u8 = 2;
    const CELLS: u8 = 4;

    /// This, of a function whose registers carry cells or not.
    pub(super) fn with_cells(self, cells: bool) -> Has {
        Has(self.0 & !Has::CELLS | if cells { Has::CELLS } else { 0 })
    }

    /// This, of a function whose body is entered nowhere any more.
    pub(super) fn with_no_body(self) -> Has {
        Has(self.0 & !Has::BODY)
    }

    /// The function's frame may be the driver's to run: it has a body, or
    /// its registers carry cells.
    #[inline(always)]
    pub(super) fn drivers(self) -> bool {
        self.0 & (Has::BODY | Has::CELLS) != 0
    }

    /// The function has an entry: a call of it may run as native code
    /// ([`Native::entry`] says whether one fits the arguments).
    #[inline(always)]
    pub(super) fn entry(self) -> bool {
        self.0 & Has::ENTRY != 0
    }

    /// The function has a body in the section ([`Native::body_of`]
    /// says whether it is one that can be entered).
    #[inline(always)]
    pub(super) fn body(self) -> bool {
        self.0 & Has::BODY != 0
    }
}

/// What one held body leaves for the kept profile when a run has ended
/// ([`Native::marks`]; decision 0008, section 7).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Marks {
    /// The body's function, by its index in the program.
    pub(crate) func: usize,
    /// The pcs of its resume points the give-up rule closed, ascending.
    pub(crate) closed: Vec<u32>,
    /// The leaves on a guess, a pc the body stopped at, ascending by pc.
    pub(crate) left: Vec<(u32, u64)>,
}

/// What the native code has for one function and what came of it in a
/// run that has ended ([`Native::did`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Did {
    /// The function, by its index in the program.
    pub(crate) func: usize,
    /// Its body, where the tables have one.
    pub(crate) body: Option<Body>,
    /// How many typed entries the tables have for it: one for each row
    /// of argument types.
    pub(crate) entries: usize,
}

/// What came of a function's body in a run that has ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Body {
    /// No frame of the function came on top once the native code was
    /// loaded: the body's code was never read.
    NotCome,
    /// A frame came and the body is not used: its code did not load
    /// (the loader's reason), or one of its resume points starts no
    /// instruction of the function (`None`).
    Unused(Option<String>),
    /// The body's code is loaded and held against the function.
    Held {
        /// The steps its machine code counted.
        steps: u64,
        /// Its resume points: the places the bytecode hands a frame to
        /// it.
        points: usize,
        /// How many of them were closed in this run: by the give-up rule, or
        /// all of them after a trial.
        closed: usize,
        /// How often the body left on a guess that failed.
        leaves: u64,
        /// At how many places it did.
        left_at: usize,
    },
}

/// What the bodies did, read when a run has ended ([`Native::worked`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Worked {
    /// The functions whose body is held: its code loaded, and held
    /// against the function's own instructions.
    pub entered: usize,
    /// The steps those bodies' machine code counted.
    pub steps: u64,
    /// The functions with a body in the tables whose first frame came
    /// and whose body is not used: its code did not load, or one of its
    /// resume points starts no instruction of the function.
    pub refused: usize,
    /// The functions with a body in the tables, held or not.
    pub bodies: usize,
    /// The resume points of the held bodies that the give-up rule
    /// closed ([`BodyEntry::missed`]): a body's failed guesses and
    /// leaves outran its own work there, and the bytecode has that
    /// point back for the rest of the run.
    pub closed: usize,
    /// The functions a trial of the run gave back to the bytecode, which was
    /// the faster there.
    pub given_up: usize,
    /// The calls that the held bodies' machine code left to the VM to make.
    pub carried: u64,
    /// The builds that came while the program ran.
    pub builds: usize,
    /// How often all of the machine code was off for a part of the run.
    pub offs: usize,
    /// The typed entries' rows: a compiled program's own, or those of
    /// an entry of the native cache.
    pub entries: usize,
    /// What came of the entries' unit of an entry of the native cache.
    /// [`Unit::NotAsked`] for a compiled program, which has none.
    pub unit: Unit,
}

/// What came of the entries' unit of an entry of the native cache, read
/// when a run has ended. Nothing is counted at a call: this is the cell
/// the unit is kept in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Unit {
    /// No call found a typed entry for its arguments' types with room on
    /// the stack to run it: the unit was never read.
    #[default]
    NotAsked,
    /// Such a call came, and the unit was loaded for it.
    Loaded,
    /// Such a call came, and the unit did not load: every function with
    /// a typed entry ran its bytecode from then on.
    Refused,
}

/// A program's native code, as the VM calls it.
pub struct Native {
    /// The code mapped from the section, when there is one: entries
    /// ([`Code::call`]) and bodies ([`Code::enter`]). `None` for an
    /// entry of the native cache, whose bodies each have a mapping of
    /// their own ([`Native::own`]), and in a test-only [`Native`] that
    /// holds no machine code and runs its bodies as plain Rust.
    code: Option<Code>,
    /// An entry of the native cache: its bodies, each loaded the first
    /// time a frame of its function is on top ([`Native::body_of`]), and
    /// its entries' unit, loaded at the first call that could use a
    /// typed entry ([`Native::late_unit`]). Shared with the rows of its
    /// typed entries ([`Native::typed`]). `None` for a compiled program
    /// and in tests.
    lazy: Option<Rc<crate::native::Lazy>>,
    /// For each body of an entry's tables, at the tables' index, that
    /// body's own code: one mapping with the body alone in it, at index
    /// 0. A cell is filled once, by the load in [`Native::body_of`],
    /// and is never moved or emptied while the `Native` lives: a body
    /// that is running and one being loaded for the first time are two
    /// cells. Empty for a compiled program, whose bodies are in `code`,
    /// and in tests.
    own: Box<[OnceCell<Code>]>,
    /// Why a body of the entry did not load, by function: what
    /// [`Native::unloaded`] answers. Written where a load fails and
    /// nowhere else.
    unloaded: RefCell<Vec<(usize, crate::native::Unused)>>,
    sites: Vec<Site>,
    /// Every entry's row and result type, in the tables' order: an
    /// entry's index here is its index for [`Code::call`].
    rows: Vec<(Vec<Ty>, Ty)>,
    /// For each function of the module, where its entries start in
    /// `rows` and how many it has: none, for most.
    of: Vec<(usize, usize)>,
    /// For each function of the module, what the section has for it:
    /// nothing, for most. Each loaded function is told its own
    /// (`Program::stamp`), so the calls between two functions that are
    /// bytecode alone cost a program with native code what they cost
    /// one without.
    has: Vec<Has>,
    /// For each function of the module, its body as the section gives
    /// it.
    raw: Vec<Option<Row>>,
    /// For each function, its body held against the function's own
    /// instructions, the first time a frame of it is on top: `None`
    /// when one of its resume points starts no instruction of the
    /// function, when a call it has in place cannot be, or when it is a
    /// body of an entry and its code did not
    /// load, and the body is then never entered. A function is read
    /// and verified at its first entry, so its body is looked at then
    /// and not when the section is loaded.
    bodies: Vec<OnceCell<Option<BodyEntry>>>,
    /// The section was built with a body for every function
    /// ([`Rule::Every`], a build for tests): its bodies are entered
    /// whatever their guesses do, so that every one of them runs.
    patient: bool,
    /// The steps a body is given at a time that has a way in at each of its
    /// loops ([`BodyEntry::share`]): [`WHOLE`], but in a run that is to stay
    /// in hand ([`SLICE`]).
    slice: Cell<u32>,
    /// The leaves on a guess this run, a (function, pc its body stopped
    /// at), ascending: what the kept profile's `left` records are made
    /// of (decision 0008, section 7). Written where a leave is counted
    /// ([`Native::left`]) and read when the run has ended.
    leaves: RefCell<Vec<((usize, u32), u64)>>,
    /// The last of them, until somebody asks ([`Native::is_from_there`]).
    last_leave: Cell<Option<Leave>>,
    /// For an entry of the native cache that holds typed entries: their
    /// rows (`rows`, `of`), in a `Native` of their own that has no code,
    /// no site and no body. They are kept out of this one so that none
    /// but the two machines of an entry ([`Native::typed`]) finds a row
    /// it has no code to run: here `rows` is empty and [`Native::entry`]
    /// answers `None`. `None` for a compiled program, in the rows' own
    /// `Native` and in the unit's.
    typed: Option<Box<Native>>,
    /// In the rows' own `Native` ([`Native::typed`]): the entries' unit,
    /// its code and the entry's sites, held as a compiled program's are
    /// (`code`, `sites`), or why it did not load. Empty until a call
    /// first finds a row for its arguments ([`Native::late_unit`]);
    /// written once, and never elsewhere.
    unit: OnceCell<Result<Box<Native>, crate::native::Unused>>,
    /// The function whose body is there to be tried, where the entry holds
    /// one (decision 0023): no rule asked for that body.
    tries: Option<usize>,
    /// That function waits for its trial, on its bytecode: `true` until a
    /// run's trial of it begins or the kept profile's yes is taken.
    waits: Cell<bool>,
    /// The tests' native code: every function has a body, in plain
    /// Rust, and every instruction of it is a resume point.
    #[cfg(test)]
    every_pc: bool,
}

impl Native {
    /// `code` armed with `tables`, for a module of `funcs` functions.
    /// The tables were checked against that module when they were
    /// loaded (`crate::native::Source::load`): every entry is for one of
    /// its functions, with that function's parameter count, and every
    /// body is for one of its functions.
    pub(crate) fn new(code: Code, tables: Tables, funcs: usize) -> Native {
        let mut raw: Vec<Option<Row>> = (0..funcs).map(|_| None).collect();
        for (index, body) in tables.bodies.into_iter().enumerate() {
            if let Some(slot) = raw.get_mut(body.func as usize) {
                *slot = Some(Row::of(index, body));
            }
        }
        let bodies = (0..funcs).map(|_| OnceCell::new()).collect();
        let mut native =
            Native::build(Some(code), tables.sites, tables.entries, funcs, raw, bodies);
        native.patient = tables.rule == Rule::Every;
        native
    }

    /// An entry's native code, for a module of `funcs` functions: its
    /// tables now, and each body's code the first time a frame of its
    /// function is on top ([`Native::body_of`]). The tables were checked
    /// against that module when the entry was loaded
    /// (`crate::native::Source::load`), as [`Native::new`]'s were.
    /// Nothing is read and nothing is mapped here: each body of the
    /// tables gets an empty cell for its code ([`Native::own`]).
    ///
    /// The tables' typed entries are not this `Native`'s rows: it has
    /// none, and no site. They are the rows of a second one, which holds
    /// no code until the entries' unit is loaded ([`Native::typed`],
    /// [`Native::late_unit`]). A function with a typed entry is marked
    /// as having one all the same ([`Native::has`]), so its calls take
    /// the way that asks.
    pub(crate) fn lazy(lazy: crate::native::Lazy, funcs: usize) -> Native {
        let lazy = Rc::new(lazy);
        let tables = lazy.tables();
        let mut raw: Vec<Option<Row>> = (0..funcs).map(|_| None).collect();
        for (index, body) in tables.bodies.iter().enumerate() {
            if let Some(slot) = raw.get_mut(body.func as usize) {
                *slot = Some(Row::of(index, body.clone()));
            }
        }
        let bodies = (0..funcs).map(|_| OnceCell::new()).collect();
        let patient = tables.rule == Rule::Every;
        let own = tables.bodies.iter().map(|_| OnceCell::new()).collect();
        let mut native = Native::build(None, Vec::new(), Vec::new(), funcs, raw, bodies);
        native.patient = patient;
        native.own = own;
        native.tries = lazy.tries().and_then(|func| usize::try_from(func).ok());
        native.waits.set(native.tries.is_some());
        if !tables.entries.is_empty() {
            let entries = tables.entries.clone();
            let mut typed = Native::build(None, Vec::new(), entries, funcs, Vec::new(), Vec::new());
            typed.lazy = Some(Rc::clone(&lazy));
            for (has, &(_, count)) in native.has.iter_mut().zip(&typed.of) {
                if count != 0 {
                    has.0 |= Has::ENTRY;
                }
            }
            native.typed = Some(Box::new(typed));
        }
        native.lazy = Some(lazy);
        native
    }

    fn build(
        code: Option<Code>,
        sites: Vec<Site>,
        entries: Vec<cig_native::Entry>,
        funcs: usize,
        raw: Vec<Option<Row>>,
        bodies: Vec<OnceCell<Option<BodyEntry>>>,
    ) -> Native {
        let mut of = vec![(0, 0); funcs];
        let mut rows = Vec::with_capacity(entries.len());
        for (i, e) in entries.into_iter().enumerate() {
            // Entries are sorted by function: one function's are one run.
            if let Some((first, count)) = of.get_mut(e.func as usize) {
                if *count == 0 {
                    *first = i;
                }
                *count += 1;
            }
            rows.push((e.args, e.ret));
        }
        let has = (0..funcs)
            .map(|func| {
                let entry = of.get(func).is_some_and(|&(_, count)| count != 0);
                let body = raw.get(func).is_some_and(Option::is_some);
                Has((if entry { Has::ENTRY } else { 0 }) | (if body { Has::BODY } else { 0 }))
            })
            .collect();
        Native {
            code,
            lazy: None,
            own: Box::default(),
            unloaded: RefCell::new(Vec::new()),
            sites,
            rows,
            of,
            has,
            raw,
            bodies,
            patient: false,
            slice: Cell::new(WHOLE),
            leaves: RefCell::new(Vec::new()),
            last_leave: Cell::new(None),
            typed: None,
            unit: OnceCell::new(),
            tries: None,
            waits: Cell::new(false),
            #[cfg(test)]
            every_pc: false,
        }
    }

    /// Machine code enters `body`, function `func`'s, by itself from here on,
    /// by its row in `functions`: the VM has entered it at the function's first
    /// instruction, and nothing stands against it that the VM knows of the
    /// function ([`super::Proto::can_be_called`]).
    ///
    /// Not a function whose body is on trial: its turns on the bytecode are the
    /// VM's to give it, and its steps are a turn's. And not with a body of an
    /// earlier build, which a frame that was made before this one came may
    /// still be on: a row is of the build there is now.
    #[cold]
    #[inline(never)]
    pub(super) fn opens(&self, functions: &Functions, func: usize, body: &BodyEntry) {
        let held = self.held_body(func);
        if !held.is_some_and(|held| std::ptr::eq(held, body)) {
            return;
        }
        if body.share.get() != self.slice.get() {
            return;
        }
        // Nobody asks whether there is room for the registers of a call.
        let regs = body.calls().map_or(0, |calls| calls.regs);
        if regs >= layout::REGISTERS as usize {
            return;
        }
        let code = match &self.code {
            Some(code) => code.address(body.code_index),
            None => {
                let own = self.own.get(body.code_index).and_then(OnceCell::get);
                own.and_then(|own| own.address(0))
            }
        };
        #[cfg(test)]
        let code = code.or_else(|| {
            // The tests' bodies are no machine code: they look whether there is
            // something, and enter the function's body themselves.
            CALLING
                .with(|c| c.borrow().is_some())
                .then_some(std::ptr::NonNull::<u8>::dangling().as_ptr().cast_const())
        });
        if let Some(code) = code {
            functions.open(func, code);
        }
    }

    /// Machine code calls entry `entry`, function `func`'s, by itself from here
    /// on, by the function's row in `functions`: the VM has called it. `coded` is
    /// where its code is, which is this, but for an entry of the native cache
    /// ([`Native::late_unit`]).
    #[inline]
    pub(super) fn opens_entry(
        &self,
        coded: &Native,
        functions: &Functions,
        func: usize,
        entry: usize,
    ) {
        let code = coded.code.as_ref();
        let at = code.and_then(|code| code.entry_address(entry));
        let (Some(at), Some((row, ret))) = (at, self.rows.get(entry)) else {
            return;
        };
        if functions.entry(func).map(|(open, _)| open) != Some(at) {
            functions.open_entry(func, at, signature(row, *ret));
        }
    }

    /// For tests: this native code, with the body of `func` there to be
    /// tried, as an entry's row says it.
    #[cfg(test)]
    pub(crate) fn with_a_try_for_tests(mut self, func: usize) -> Native {
        self.tries = Some(func);
        self.waits.set(true);
        self
    }

    /// The function whose body is there to be tried, whatever came of it.
    pub(crate) fn tries(&self) -> Option<usize> {
        self.tries
    }

    /// The function that is kept on its bytecode until its trial: the one
    /// whose body is there to be tried, while it waits.
    pub(super) fn held_back(&self) -> Option<usize> {
        self.tries.filter(|_| self.waits.get())
    }

    /// The function that waited has its native code as a trial, or the kept
    /// profile, gives it from here on.
    pub(super) fn lets_go(&self) {
        self.waits.set(false);
    }

    /// The tests' [`Native`], for a module of `funcs` functions: no
    /// mapped code, and for every function a body in plain Rust that
    /// has the interpreter run everything (one call of `Host::run` from
    /// where it is entered to the function's end). Every pc that starts
    /// an instruction is a resume point, so every instruction the VM
    /// runs is reached through the driver. A function's body is made
    /// when a frame of it first comes on top, as a mapped body's table
    /// is: nothing is read or verified earlier than without it.
    #[cfg(test)]
    pub(crate) fn for_tests_every_pc(funcs: usize) -> Native {
        Native::for_tests_every_pc_of(funcs, &(0..funcs).collect::<Vec<_>>())
    }

    /// [`Native::for_tests_every_pc`] with a body for the functions
    /// `with` names and none for the others: a program whose native
    /// code covers part of it, as most do.
    #[cfg(test)]
    pub(crate) fn for_tests_every_pc_of(funcs: usize, with: &[usize]) -> Native {
        let raw = (0..funcs)
            .map(|i| with.contains(&i).then(|| Row::resuming(i, Vec::new())))
            .collect();
        let bodies = (0..funcs).map(|_| OnceCell::new()).collect();
        let mut native = Native::build(None, Vec::new(), Vec::new(), funcs, raw, bodies);
        native.every_pc = true;
        native.patient = true;
        native
    }

    /// The tests' [`Native`] with one body, for function `func`, whose
    /// resume points are `pcs` and no other pc: a body as a build
    /// makes one, entered at its landings alone. It is in plain Rust as
    /// [`Native::for_tests_every_pc`]'s are, and entered whatever its
    /// guesses do until a test says otherwise ([`IMPATIENT`]).
    #[cfg(test)]
    pub(crate) fn for_tests_resuming_at(funcs: usize, func: usize, pcs: &[u32]) -> Native {
        Native::for_tests_resuming(funcs, &[(func, pcs)])
    }

    /// The same with a body for each function `with` names, and its resume
    /// points.
    #[cfg(test)]
    pub(crate) fn for_tests_resuming(funcs: usize, with: &[(usize, &[u32])]) -> Native {
        let row = |i: usize| {
            let (_, pcs) = with.iter().find(|(func, _)| *func == i)?;
            Some(Row::resuming(i, pcs.to_vec()))
        };
        let raw = (0..funcs).map(row).collect();
        let bodies = (0..funcs).map(|_| OnceCell::new()).collect();
        let mut native = Native::build(None, Vec::new(), Vec::new(), funcs, raw, bodies);
        native.patient = true;
        native
    }

    /// The tests' [`Native`] with one body, for function `func`, that is entered at `pcs`. Its
    /// tables say that it has `calls` in place.
    #[cfg(test)]
    pub(crate) fn for_tests_with_calls(
        funcs: usize,
        (func, pcs): (usize, &[u32]),
        calls: &[Placed],
    ) -> Native {
        let mut native = Native::for_tests_resuming_at(funcs, func, pcs);
        if let Some(Some(row)) = native.raw.get_mut(func) {
            row.calls = calls.to_vec();
        }
        native
    }

    /// For tests only: forget the last row of an entry's typed entries,
    /// so that the rows are one fewer than the entries of the unit's
    /// code. The one test that asks is of a target with a loader.
    #[cfg(all(
        test,
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    pub(crate) fn forget_a_typed_row_for_tests(&mut self) {
        if let Some(typed) = self.typed.as_deref_mut() {
            typed.rows.pop();
        }
    }

    /// How many entries it has.
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// It has no entry.
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Its bodies are entered whatever their guesses do.
    pub(crate) fn patient(&self) -> bool {
        #[cfg(test)]
        if IMPATIENT.with(Cell::get) {
            return false;
        }
        self.patient
    }

    /// How many bodies it has.
    pub fn bodies(&self) -> usize {
        self.raw.iter().filter(|b| b.is_some()).count()
    }

    /// The functions that have a body.
    pub(crate) fn with_bodies(&self) -> impl Iterator<Item = usize> + '_ {
        self.raw
            .iter()
            .enumerate()
            .filter_map(|(func, b)| b.as_ref().map(|_| func))
    }

    /// What the bodies did, read when a run has ended: how many
    /// functions have their body held (its code loaded, and held
    /// against their own instructions, the first time a frame of the
    /// function was on top), the steps those bodies' machine code
    /// counted, how many functions with a body in the tables were
    /// asked for theirs and have none in use, how many have a body in
    /// the tables, and how many resume points of the held bodies the
    /// give-up rule closed.
    pub(crate) fn worked(&self) -> Worked {
        let mut worked = Worked {
            entries: self.rows.len(),
            ..Worked::default()
        };
        if let Some(typed) = &self.typed {
            worked.entries = typed.rows.len();
            worked.unit = match typed.unit.get() {
                None => Unit::NotAsked,
                Some(Ok(_)) => Unit::Loaded,
                Some(Err(_)) => Unit::Refused,
            };
        }
        worked.bodies = self.raw.iter().filter(|row| row.is_some()).count();
        for (cell, row) in self.bodies.iter().zip(&self.raw) {
            match cell.get() {
                Some(Some(body)) => {
                    worked.entered += 1;
                    worked.steps = worked.steps.saturating_add(body.own_steps());
                    worked.carried += u64::from(body.carried.get());
                    match body.given_up.get() {
                        true => worked.given_up += 1,
                        false => worked.closed += body.closed(),
                    }
                }
                // Asked, and not held. A function with no body in the
                // tables is asked too, and is none of these.
                Some(None) if row.is_some() => worked.refused += 1,
                _ => {}
            }
        }
        worked
    }

    /// Give every body `steps` at a time that can be left at any of them,
    /// those that come later too.
    pub(super) fn in_slices(&self, steps: u32) {
        self.slice.set(steps);
        self.held_bodies().for_each(|(_, body)| body.give(steps));
    }

    /// The bodies that were asked for and are held, by their function.
    fn held_bodies(&self) -> impl Iterator<Item = (usize, &BodyEntry)> {
        let held = self.bodies.iter().enumerate();
        held.filter_map(|(func, cell)| Some((func, cell.get()?.as_ref()?)))
    }

    /// The body of function `func`, where it is held.
    pub(super) fn held_body(&self, func: usize) -> Option<&BodyEntry> {
        self.bodies.get(func)?.get()?.as_ref()
    }

    /// This build holds `body`, for whichever function. Asked by assertions alone: it
    /// looks at all of them.
    fn holds(&self, body: &BodyEntry) -> bool {
        self.held_bodies().any(|(_, its)| std::ptr::eq(its, body))
    }

    /// `body` is the one that this build holds for function `func`: this very one, and
    /// not one that an earlier build of the run had for it.
    pub(super) fn is_its(&self, func: usize, body: &BodyEntry) -> bool {
        let its = self.held_body(func);
        its.is_some_and(|its| std::ptr::eq(its, body))
    }

    /// The functions whose bodies are held, so that their native code can be off
    /// for a while. With each the steps its body counted.
    pub(super) fn to_try(&self) -> Vec<(usize, u64)> {
        let held = self.held_bodies();
        held.map(|(func, body)| (func, body.own_steps())).collect()
    }

    /// The functions whose bodies are held and entered.
    pub(super) fn all_to_try(&self) -> Vec<usize> {
        let held = self.held_bodies().filter(|(_, body)| !body.is_given_up());
        held.map(|(func, _)| func).collect()
    }

    /// Give the body of function `func` `steps` at a time, where it is held.
    pub(super) fn give(&self, func: usize, steps: u32) {
        if let Some(body) = self.held_body(func) {
            body.give(steps);
        }
    }

    /// What each held body leaves for the kept profile, read when a run
    /// has ended: the resume points the give-up rule closed and the
    /// leaves on a guess a pc. A function a body has in place has leaves
    /// of its own there, held body or none. Nothing is counted for it on
    /// any path but the one a leave already takes out of line
    /// ([`Native::left`]).
    pub(crate) fn marks(&self) -> Vec<Marks> {
        let each = self.bodies.iter().enumerate();
        each.filter_map(|(func, cell)| {
            let held = cell.get().and_then(Option::as_ref);
            let left = self.leaves_of(func);
            (held.is_some() || !left.is_empty()).then(|| Marks {
                func,
                closed: held.map(BodyEntry::closed_pcs).unwrap_or_default(),
                left,
            })
        })
        .collect()
    }

    /// What the native code has for each function it has anything for,
    /// and what came of it, read when a run has ended: for `cig run
    /// --explain-tiers`. Ascending by function. Nothing is counted for
    /// it anywhere: the steps are the ones the give-up rule keeps of
    /// each resume point ([`BodyEntry::own_steps`]), the closed points
    /// are read from the table the driver reads, and the leaves are the
    /// ones [`Native::left`] counts out of line.
    pub(crate) fn did(&self) -> Vec<Did> {
        let rows = |func: usize| {
            let of = match &self.typed {
                Some(typed) => &typed.of,
                None => &self.of,
            };
            of.get(func).map_or(0, |&(_, count)| count)
        };
        let funcs = self.raw.len().max(self.of.len());
        (0..funcs)
            .filter_map(|func| {
                let body = match (self.raw.get(func), self.bodies.get(func)) {
                    (Some(Some(_)), Some(cell)) => Some(match cell.get() {
                        None => Body::NotCome,
                        Some(None) => Body::Unused(self.unloaded(func).map(|why| why.to_string())),
                        Some(Some(body)) => {
                            let leaves = self.leaves_of(func);
                            Body::Held {
                                steps: body.own_steps(),
                                points: body.pairs.len(),
                                closed: body.closed(),
                                leaves: leaves.iter().map(|(_, n)| *n).fold(0, u64::saturating_add),
                                left_at: leaves.len(),
                            }
                        }
                    }),
                    _ => None,
                };
                let entries = rows(func);
                (body.is_some() || entries > 0).then_some(Did {
                    func,
                    body,
                    entries,
                })
            })
            .collect()
    }

    /// A guess failed in `body`, function `func`'s, entered at resume index
    /// `at` ([`BodyEntry::missed`]). `true` when that closed the resume point:
    /// machine code no longer enters the body by itself then, where the point
    /// is the function's first instruction, or where it is any other until the
    /// VM has entered it there again.
    #[inline(always)]
    pub(super) fn missed(
        &self,
        functions: &Functions,
        func: usize,
        body: &BodyEntry,
        at: u32,
    ) -> bool {
        let closed = body.missed(at, || functions.take_calls(func));
        if closed {
            functions.shut(func);
        }
        closed
    }

    /// `body`, function `func`'s, which was entered at resume index `at`, left
    /// on a guess (decision 0008, sections 4 and 5), and stopped at `place`: a function, its own or one it has a call
    /// of in place, and a pc of it.
    ///
    /// The leave is counted against the body at the resume point `at` it was
    /// entered at, as [`Native::missed`] counts a guess an operand failed: the
    /// two are judged together, against the steps the body counted entered
    /// there. `true` when that closed the resume point. A landing whose guard
    /// fails at every entry counts no step: it is closed at its first look,
    /// after [`MISS_WINDOW`] leaves, whatever the body counts entered at its
    /// other points, or at the second where it had counted [`MISS_WINDOW`] times
    /// [`STEPS_A_MISS`] steps or more, entered there, before the first. A body
    /// that is entered whatever its guesses do ([`Native::patient`]) is not
    /// counted against.
    ///
    /// And it is counted here, at `place`, whether or not the bodies are
    /// patient: a pc that takes a window of leaves in one run is a mark of the
    /// kept profile ([`Native::marks`]). The mark is cleared in `ctx`, the
    /// context the body returned with. The VM calls this where it takes the
    /// stop, after the body's steps are counted ([`Pair::counted`]). `now` is
    /// how many frames there are up to the body's own, and the run's steps:
    /// by those an error that is raised next is known to be from there
    /// ([`Native::is_from_there`]).
    ///
    /// The counts lie here, beside the bodies' cells and not in them: a
    /// field more in [`BodyEntry`] moves the size the driver indexes the
    /// cells by. Out of line and cold, as the count it wraps: a stop
    /// with no mark pays the read of the bit and nothing of this.
    #[cold]
    #[inline(never)]
    pub(crate) fn left(
        &self,
        functions: &Functions,
        (func, body, at): (usize, &BodyEntry, u32),
        place: (usize, u32),
        now: (usize, u64),
        ctx: &mut Context,
    ) -> bool {
        self.last_leave.set(Some(Leave {
            of: (func, at),
            place,
            frames: now.0,
            steps: now.1,
        }));
        if let Ok(mut leaves) = self.leaves.try_borrow_mut() {
            match leaves.binary_search_by_key(&place, |e| e.0) {
                Ok(i) => {
                    if let Some(e) = leaves.get_mut(i) {
                        e.1 = e.1.saturating_add(1);
                    }
                }
                Err(i) => leaves.insert(i, (place, 1)),
            }
        }
        ctx.flags &= !Context::LEFT_ON_A_GUESS;
        !self.patient() && self.missed(functions, func, body, at)
    }

    /// The leave on a guess that an error comes from, which was raised at
    /// `place` when the run had counted so many steps: a body stopped at that
    /// very instruction, and nothing has run in between. (Whoever comes to an
    /// instruction again comes by the head of a loop or the start of a
    /// function, and that counts a step.) `None` for any other error.
    pub(super) fn is_from_there(&self, place: (usize, u32), steps: u64) -> Option<Leave> {
        let last = self.last_leave.take()?;
        (last.place == place && last.steps == steps).then_some(last)
    }

    /// The error that came from `leave` ends the function whose body left there,
    /// or the call of it: so that was no guess that failed, but an error of the
    /// script's, which the bytecode raises whoever runs the function (decision
    /// 0008, section 4). Neither count has it any more: the resume point's, and
    /// the one of the place.
    #[cold]
    pub(super) fn takes_back(&self, leave: Leave) {
        let (func, at) = leave.of;
        self.takes_back_at(func, at);
        if let Ok(mut leaves) = self.leaves.try_borrow_mut() {
            if let Ok(i) = leaves.binary_search_by_key(&leave.place, |e| e.0) {
                match leaves.get_mut(i) {
                    Some(e) if e.1 > 1 => e.1 -= 1,
                    _ => {
                        leaves.remove(i);
                    }
                }
            }
        }
    }

    /// The last guess that was counted against function `func`'s body, entered at
    /// resume index `at`, hasn't failed after all.
    pub(super) fn takes_back_at(&self, func: usize, at: u32) {
        if let Some(body) = self.held_body(func) {
            body.takes_back(at);
        }
    }

    /// The leaves on a guess this run in function `func`, a pc its body
    /// stopped at, ascending by pc.
    fn leaves_of(&self, func: usize) -> Vec<(u32, u64)> {
        let Ok(leaves) = self.leaves.try_borrow() else {
            return Vec::new();
        };
        let of = leaves.iter().filter(|((f, _), _)| *f == func);
        of.map(|((_, pc), n)| (*pc, *n)).collect()
    }

    /// Why the body of function `func` did not load, when the function
    /// was asked for its body ([`Native::body_of`]) and loading the
    /// body's code failed: the loader's own reason. `None` for a body
    /// that is held, one never asked for, and one that was not read
    /// because a resume point of it starts no instruction.
    pub(crate) fn unloaded(&self, func: usize) -> Option<crate::native::Unused> {
        let unloaded = self.unloaded.borrow();
        let why = unloaded.iter().find(|(f, _)| *f == func);
        why.map(|(_, why)| why.clone())
    }

    /// No body runs, since the system has no room for the registers it would run on. That's
    /// said once.
    #[cold]
    pub(super) fn has_no_room(&self) {
        let mut unloaded = self.unloaded.borrow_mut();
        let no_room = (0, crate::native::Unused::NoRoom);
        if !unloaded.contains(&no_room) {
            unloaded.push(no_room);
        }
    }

    /// The first reason a part of this code did not load, where a call came
    /// to one that did not: a function's body, or else the entries' unit.
    pub(crate) fn first_unloaded(&self) -> Option<crate::native::Unused> {
        if let Some((_, why)) = self.unloaded.borrow().first() {
            return Some(why.clone());
        }
        match self.typed()?.unit.get() {
            Some(Err(why)) => Some(why.clone()),
            _ => None,
        }
    }

    /// The body of function `func`, when it has one that can be
    /// entered: `lines` is the function's instructions, one place a
    /// word, with an instruction where one starts. The body is held
    /// against it the first time, and found by one load after that.
    ///
    /// The first time, in order: the function's row of the tables (none,
    /// no body); its resume points held against the function's
    /// instructions (a body that cannot be entered is never read); its
    /// calls in place, which `place` reckons from their functions (`None`,
    /// no body, where one of them cannot be); and,
    /// for a body of an entry of the native cache, its code, loaded
    /// into the body's own cell ([`Native::own`]). A failed load leaves
    /// the function with no body for the rest of the run, and touches
    /// no other function. A compiled program's code is in one mapping, and
    /// the pieces of it that the body lies in come now, where they aren't
    /// there ([`Code::brings`]).
    #[inline]
    pub(super) fn body_of(
        &self,
        func: usize,
        lines: Lines<'_>,
        place: impl FnOnce(&[Placed]) -> Option<Calls>,
    ) -> Option<&BodyEntry> {
        self.bodies
            .get(func)?
            .get_or_init(|| {
                let row = self.raw.get(func)?.as_ref()?;
                let (index, pcs) = (&row.index, &row.resumes[..]);
                #[cfg(test)]
                let all: Vec<u32> = (0..lines.code.len())
                    .filter(|pc| lines.code.get(*pc).is_some_and(Option::is_some))
                    .filter_map(|pc| u32::try_from(pc).ok())
                    .collect();
                #[cfg(test)]
                let pcs = if self.every_pc { &all[..] } else { pcs };
                let mut body = BodyEntry::resolve(*index, pcs, lines)?;
                let some = !row.calls.is_empty();
                // The tests' bodies have every call in place that can be.
                #[cfg(test)]
                let some = some || PLACING.with(|p| p.borrow().is_some());
                if some {
                    let Some(calls) = place(&row.calls) else {
                        let why = "a call it has in place is none that can be";
                        let why = crate::native::Unused::Damaged(why.to_string());
                        self.unloaded.borrow_mut().push((func, why));
                        return None;
                    };
                    // No compiler has a way in there, and none is taken from one that does.
                    for (at, pc) in pcs.iter().enumerate() {
                        if calls.is_half_way(*pc) {
                            body.close_at(at);
                        }
                    }
                    body.calls = Some(Box::new(calls));
                }
                body.give(self.slice.get());
                #[cfg(test)]
                if self.every_pc {
                    return Some(body);
                }
                // A compiled program's bodies are in its one mapping,
                // each at its index in the tables, and what isn't there
                // of it comes below. A body of an entry is read, checked, sealed and
                // mapped here, alone in a mapping of its own, and kept
                // in the cell at its index in the tables, where
                // `enter_body` finds it.
                if let Some(lazy) = &self.lazy {
                    // The function that asks is named to the load, which
                    // refuses a body made for another. A function past
                    // what a body can be for is given the one number no
                    // body has.
                    let asked = u32::try_from(func).unwrap_or(u32::MAX);
                    let placed = lazy.load(*index, asked).and_then(|own| {
                        let cell = self.own.get(*index);
                        cell.and_then(|cell| cell.set(own).ok()).ok_or_else(|| {
                            crate::native::Unused::Damaged(format!(
                                "body {index} has no place of its own, or was loaded before"
                            ))
                        })
                    });
                    if let Err(why) = placed {
                        self.unloaded.borrow_mut().push((func, why));
                        return None;
                    }
                }
                // A compiled program's code may come a piece at a time: what
                // this body needs of it is read, checked and mapped now.
                if let Some(Err(why)) = self.code.as_ref().map(|code| code.brings(*index)) {
                    let why = crate::native::refused(why);
                    self.unloaded.borrow_mut().push((func, why));
                    return None;
                }
                Some(body)
            })
            .as_ref()
    }

    /// Enter `body`, a body of an entry of the native cache, at resume
    /// index `at`: in the body's own code, where it is alone, at index 0
    /// ([`Native::own`]). The machine of an entry with bodies calls this where the
    /// others call [`Native::enter_body`]: the lookup is in line here,
    /// with no other way beside it, where `enter_body` reaches the same
    /// code through a call ([`Native::enter_own`]) so that the arm a
    /// compiled program runs stays as it was.
    ///
    /// A body is held only when its code was loaded into its cell
    /// ([`Native::body_of`]), so the cell is found filled. Where it is
    /// not: a test's plain-Rust body, which [`Native::enter_body`] runs;
    /// outside tests, [`Stop::Defect`]`(0)`.
    #[inline]
    pub(crate) fn enter_late<H: Host<Value = Value>>(
        &self,
        body: &BodyEntry,
        at: u32,
        result: &mut Value,
        ctx: &mut Context,
        host: &mut H,
    ) -> u64 {
        debug_assert!(self.holds(body), "a body is entered in the build it is of");
        let none = Stop::Defect(0).bits();
        match self.own.get(body.code_index).and_then(OnceCell::get) {
            Some(own) => own.enter_frame(0, at, result, ctx, host).unwrap_or(none),
            None => {
                #[cfg(test)]
                {
                    self.enter_body(body, at, result, ctx, host)
                }
                #[cfg(not(test))]
                {
                    let _ = (at, result, ctx, host);
                    none
                }
            }
        }
    }

    /// Enter a body of an entry of the native cache in its own code,
    /// where it is alone, at index 0. `None` when the body has no code
    /// of its own: a test's plain-Rust body.
    ///
    /// Out of line, and marked cold, on purpose. Written into
    /// [`Native::enter_body`]'s second arm, this lookup and its entry
    /// were joined by the compiler with the first arm's, the one a
    /// compiled program runs, and that arm paid for the join: one
    /// instruction more at each entry into a body, counted. Kept apart,
    /// a compiled program's arm is laid out as it was when it was the
    /// only one. A warmed script pays the call.
    #[cold]
    #[inline(never)]
    fn enter_own<H: Host<Value = Value>>(
        &self,
        body: &BodyEntry,
        at: u32,
        result: &mut Value,
        ctx: &mut Context,
        host: &mut H,
    ) -> Option<u64> {
        let own = self.own.get(body.code_index).and_then(OnceCell::get)?;
        let bits = own.enter_frame(0, at, result, ctx, host);
        Some(bits.unwrap_or(Stop::Defect(0).bits()))
    }

    /// Enter `body` at resume index `at`: machine code when a section
    /// is mapped; a body of an entry of the native cache in its own
    /// code; or a plain-Rust body (test-only) otherwise. Returns what the
    /// body gave back ([`Code::enter_frame`]): the bits of a stop, or of the return of its
    /// function, and `result` has what that gives. Bits that are neither are for the
    /// caller to take for [`Stop::Defect`]`(0)`.
    #[inline]
    pub(crate) fn enter_body<H: Host<Value = Value>>(
        &self,
        body: &BodyEntry,
        at: u32,
        result: &mut Value,
        ctx: &mut Context,
        host: &mut H,
    ) -> u64 {
        debug_assert!(self.holds(body), "a body is entered in the build it is of");
        let bits = match &self.code {
            Some(code) => code.enter_frame(body.code_index, at, result, ctx, host),
            // A body of an entry: its own code, loaded when a frame
            // of its function was first on top, where it is alone.
            None => self.enter_own(body, at, result, ctx, host),
        };
        #[cfg(test)]
        let bits = match &self.code {
            None => bits.or_else(|| Some(self.enter_plain(body, at, ctx, host).bits())),
            Some(_) => bits,
        };
        bits.unwrap_or(Stop::Defect(0).bits())
    }

    /// Test-only body: the interpreter runs everything, again
    /// from wherever `run` stops inside the function's range.
    /// Every pc is a resume point for the driver; one call of
    /// `host.run` from the entered pc covers the function.
    #[cfg(test)]
    fn enter_plain<H: Host<Value = Value>>(
        &self,
        body: &BodyEntry,
        at: u32,
        ctx: &mut Context,
        host: &mut H,
    ) -> Stop {
        if let Some(pc) = DEFECT.with(Cell::take) {
            return Stop::Defect(pc);
        }
        let pc = body.pair(at).map_or(0, |pair| pair.pc);
        // Steps a body's machine code would have counted
        // by the time it is where a test says.
        if let Some((here, steps, once)) = OWN_AT.with(Cell::get) {
            if here == pc {
                ctx.steps_left -= steps;
                if once {
                    OWN_AT.with(|c| c.set(None));
                }
            }
        }
        // A held guess that fails at a landing: the body
        // leaves `At` the pc it was entered at with nothing
        // run, and sets the mark when the test has it set.
        if let Some((here, mark)) = LEAVE_AT.with(Cell::get) {
            if here == pc {
                if mark {
                    ctx.flags |= Context::LEFT_ON_A_GUESS;
                }
                return Stop::At(pc);
            }
        }
        // A held guess that fails after work of the body's
        // own: the interpreter runs up to the pc the body
        // leaves at, the steps are counted after that (the
        // host took none of them: they are in the context
        // when the body returns), and the mark is set.
        if let Some((from, to, steps)) = RUN_AND_LEAVE.with(Cell::get) {
            if from == pc {
                let stop = host.run(ctx, pc, to);
                if stop == Stop::At(to) {
                    ctx.steps_left -= steps;
                    ctx.flags |= Context::LEFT_ON_A_GUESS;
                }
                return stop;
            }
        }
        // What a test has its body ask the host for.
        if let Some((here, ask, next)) = ASK_AT.with(Cell::get) {
            let asked_here = ASK_IN.with(Cell::get).is_none_or(|f| f == body.code_index);
            if asked_here && pc <= here {
                // The interpreter runs up to the
                // instruction, the host is asked in its
                // place, and the interpreter runs the rest
                // from where that leaves the bytecode.
                let stop = match pc < here {
                    true => host.run(ctx, pc, here),
                    false => Stop::At(here),
                };
                if stop != Stop::At(here) {
                    return stop;
                }
                let done = match ask {
                    Ask::Push(list, value, dst) => host.push(ctx, list, value, dst),
                    Ask::Copy(dst, src) => host.copy(ctx, dst, src),
                    Ask::Clear(reg) => host.clear(ctx, reg),
                    Ask::Take(dst) => {
                        let value = HANDED.with(|h| h.borrow().clone());
                        host.take(ctx, dst, value.expect("a value to take"))
                    }
                    Ask::Quick => {
                        // Steps a body's machine code
                        // would have counted by now.
                        ctx.steps_left -= ASK_STEPS.with(Cell::get);
                        let ways = ctx.ways;
                        let answer = host.quick(ctx, here);
                        QUICK.with(|q| q.set(Some(answer)));
                        if ctx.ways != ways {
                            NEW_WAYS.with(|n| n.set(n.get() + 1));
                        }
                        match answer {
                            1 => true,
                            2 => return Stop::Raised(here),
                            _ => false,
                        }
                    }
                    Ask::Look => {
                        let found =
                            HANDED.with(|h| host.look(ctx, h.borrow().as_ref().expect("a value")));
                        let given = match found {
                            cig_native::Item::Neither => None,
                            found => Some((ctx.left, ctx.right, found as usize)),
                        };
                        VIEW.with(|v| v.set(Some(given)));
                        false
                    }
                    Ask::Builtin(which, dst) => {
                        let args = HANDED.with(|h| match &*h.borrow() {
                            Some(Value::List(args)) => args.items().to_vec(),
                            _ => Vec::new(),
                        });
                        ctx.steps_left -= ASK_STEPS.with(Cell::get);
                        match host.builtin(which, &args) {
                            cig_native::Came::Back(value) => host.take(ctx, dst, value),
                            cig_native::Came::Raised => return Stop::Raised(here),
                            cig_native::Came::AnotherWay => false,
                        }
                    }
                    Ask::Captured(up) => {
                        let at = host.captured(up);
                        // The test compares addresses, and reads
                        // nothing by this one.
                        CAPTURED.with(|c| c.set(Some(at as usize)));
                        false
                    }
                    Ask::CapturedIn(reg, up) => {
                        let at = host.captured_in(reg, up);
                        CAPTURED.with(|c| c.set(Some(at as usize)));
                        false
                    }
                    Ask::Fields(reg) => {
                        let given = host.fields(ctx, reg).then_some((
                            ctx.left,
                            ctx.right,
                            by_hand::sites(ctx, body.code_index) as usize,
                        ));
                        VIEW.with(|v| v.set(Some(given)));
                        false
                    }
                };
                let from = if done { next } else { here };
                return host.run(ctx, from, body.code_len());
            }
        }
        if let Some(mut placing) = PLACING.with(|p| p.borrow().clone()) {
            placing.calling = CALLING.with(|c| c.borrow().clone());
            return placing.body(body, pc, ctx, host);
        }
        if let Some(calling) = CALLING.with(|c| c.borrow().clone()) {
            return calling.body(body.code_index, pc, ctx, host);
        }
        if THROUGH_AGAIN.with(Cell::get) {
            // One instruction, as a guess that failed.
            return host.again(ctx, pc);
        }
        if THROUGH_QUICK.with(Cell::get) {
            // One instruction, by the host's `quick` where it
            // runs it: what machine code asks for, and goes on
            // after, at the next instruction.
            return match host.quick(ctx, pc) {
                1 => {
                    QUICK_RAN.with(|n| n.set(n.get() + 1));
                    Stop::At(body.next_after(pc))
                }
                2 => Stop::Raised(pc),
                _ => host.run(ctx, pc, pc.saturating_add(1)),
            };
        }
        if GOES_ON.with(Cell::get) {
            return body.goes_on(pc, ctx, host);
        }
        let to = match ONE_AT_A_TIME.with(Cell::get) {
            true => pc.saturating_add(1),
            false => body.code_len(),
        };
        host.run(ctx, pc, to)
    }

    /// [`Native::enter_body`] as machine code enters the body of a function it
    /// calls ([`Code::enter_called`]): `body`'s own row is open. The `args` are lent
    /// for as long as that takes, null where the function takes fewer, and `result`
    /// gets what it gives.
    #[inline(always)]
    pub(super) fn call_body<H: Host<Value = Value>>(
        &self,
        body: &BodyEntry,
        on: Record,
        (args, result): (&[Value; layout::ARGUMENTS], &mut Value),
        ctx: &mut Context,
        host: &mut H,
    ) -> u64 {
        #[cfg(test)]
        if let Some(calling) = CALLING.with(|c| c.borrow().clone()) {
            let (r0, top) = (ctx.frame, ctx.top);
            let lent = by_hand::lends(args);
            let record = on.begins(ctx, by_hand::tags(&lent));
            let (bits, gives) = calling.called(body.code_index, (r0, record), lent, ctx, host);
            cig_native::loader::is_back(ctx, (r0, top), record, bits);
            by_hand::asks(ctx, host);
            let way = match bits {
                _ if layout::returned(bits).is_some() => {
                    by_hand::becomes(result, gives);
                    0
                }
                layout::REFUSED => 2,
                _ => 1,
            };
            if let Record::Its(_) = on {
                BY_THE_LOOP.with(|c| {
                    let mut counts = c.get();
                    counts[way] += 1;
                    c.set(counts);
                });
            }
            return bits;
        }
        let bits = match &self.code {
            Some(code) => code.enter_called(body.code_index, on, (args, result), ctx, host),
            // A body of an entry of the native cache is alone in its code.
            None => {
                let own = self.own.get(body.code_index).and_then(OnceCell::get);
                own.and_then(|own| own.enter_called(0, on, (args, result), ctx, host))
            }
        };
        bits.unwrap_or(layout::REFUSED)
    }

    /// [`Native::call_body`] on a frame of the VM's, for one of the `calls` after another
    /// ([`Code::enter_each`]): `None` where they are over, or what the last one gave back.
    #[inline(always)]
    pub(super) fn call_each<H: Host<Value = Value>>(
        &self,
        body: &BodyEntry,
        closure: Option<*const u8>,
        calls: &mut impl InTurn<H>,
        ctx: &mut Context,
        host: &mut H,
    ) -> Option<u64> {
        // The tests' bodies are called one at a time.
        #[cfg(test)]
        if CALLING.with(|c| c.borrow().is_some()) {
            loop {
                let mut lent = [const { Value::Null }; layout::ARGUMENTS];
                for (arg, its) in lent.iter_mut().zip(calls.lent()) {
                    *arg = its.clone();
                }
                let mut gives = Value::Null;
                let on = Record::Ours(closure);
                let bits = self.call_body(body, on, (&lent, &mut gives), ctx, host);
                if layout::returned(bits).is_none() {
                    return Some(bits);
                }
                if !calls.gave(gives, ctx, host) {
                    return None;
                }
            }
        }
        let code = match &self.code {
            Some(code) => Some((code, body.code_index)),
            // A body of an entry of the native cache is alone in its code.
            None => {
                let own = self.own.get(body.code_index).and_then(OnceCell::get);
                own.map(|own| (own, 0))
            }
        };
        match code {
            Some((code, at)) => code.enter_each(at, closure, calls, ctx, host),
            None => Some(layout::REFUSED),
        }
    }

    /// What the section has for function `func`: neither an entry nor
    /// a body, for most, and for one the module does not have.
    #[inline(always)]
    pub(super) fn has(&self, func: usize) -> Has {
        self.has.get(func).copied().unwrap_or(Has::NEITHER)
    }

    /// The entry of function `func` that takes the `n` arguments
    /// `slot(k, ty)` gives a slot for (`None` when argument `k` is not a
    /// `ty`): its index, its result type and the arguments' slots.
    /// `None` when the function has no entry of that row.
    #[inline]
    pub(super) fn entry(
        &self,
        func: usize,
        n: usize,
        slot: impl Fn(usize, Ty) -> Option<u64>,
    ) -> Option<(usize, Ty, [u64; MAX_ARGS])> {
        let &(first, count) = self.of.get(func)?;
        if count == 0 {
            return None;
        }
        self.rows
            .get(first..first.saturating_add(count))?
            .iter()
            .enumerate()
            .find_map(|(k, (row, ret))| {
                if row.len() != n {
                    return None;
                }
                let mut slots = [0u64; MAX_ARGS];
                for ((to, ty), arg) in slots.iter_mut().zip(row).zip(0..) {
                    *to = slot(arg, *ty)?;
                }
                Some((first.saturating_add(k), *ret, slots))
            })
    }

    /// The typed entries of an entry of the native cache: their rows,
    /// with no code yet ([`Native::late_unit`]). `None` for a compiled
    /// program, whose rows are its own, and for an entry that holds no
    /// typed entry. Only the two machines of an entry ask.
    #[inline(always)]
    pub(super) fn typed(&self) -> Option<&Native> {
        self.typed.as_deref()
    }

    /// The entries' unit, for the rows of an entry of the native cache
    /// (`self` is what [`Native::typed`] gave): its code and its sites,
    /// loaded now the first time and found by one load after that.
    /// `None` when it did not load, this time or before: it is asked for
    /// once, and nothing asks the tin again.
    #[inline(always)]
    pub(super) fn late_unit(&self) -> Option<&Native> {
        match self.unit.get() {
            Some(Ok(unit)) => Some(unit),
            Some(Err(_)) => None,
            None => self.load_unit(),
        }
    }

    /// [`Native::late_unit`] the first time: the unit read, checked,
    /// sealed, mapped and made callable ([`crate::native::Lazy::unit`]),
    /// and held with the entry's sites as a compiled program's code is
    /// held, so that [`Native::run`] runs in it as it does in a
    /// program's. Entry `i` of these rows is entry `i` of the unit's
    /// code, both in the tables' order: a unit with another count of
    /// entries than there are rows is not used.
    #[cold]
    #[inline(never)]
    fn load_unit(&self) -> Option<&Native> {
        use crate::native::Unused;
        self.unit
            .get_or_init(|| {
                let Some(lazy) = &self.lazy else {
                    return Err(Unused::Damaged(
                        "these typed entries are of no entry of the native cache".to_string(),
                    ));
                };
                let code = lazy.unit()?;
                if code.len() != self.rows.len() {
                    return Err(Unused::Damaged(format!(
                        "the entries' unit has {} entries, and the tables have {}",
                        code.len(),
                        self.rows.len()
                    )));
                }
                let sites = lazy.tables().sites.clone();
                let unit = Native::build(Some(code), sites, Vec::new(), 0, Vec::new(), Vec::new());
                Ok(Box::new(unit))
            })
            .as_deref()
            .ok()
    }

    /// [`Native::run`] in the entries' unit, for the rows of an entry of
    /// the native cache: a machine of an entry calls this where the
    /// others call `run`, after [`Native::late_unit`] gave the unit for
    /// the same call. Without a unit it is an internal error, and runs
    /// nothing.
    #[inline(never)]
    pub(super) fn run_unit(
        &self,
        interp: &mut Interp,
        entry: usize,
        ret: Ty,
        args: &[u64],
    ) -> Result<Value, Diagnostic> {
        match self.unit.get() {
            Some(Ok(unit)) => unit.run(interp, entry, ret, args),
            _ => Err(internal(
                "the VM called a typed entry of the native cache with no unit loaded".to_string(),
            )),
        }
    }

    /// The entries' unit of an entry of the native cache loads: loaded
    /// now when it was not asked for before. `Ok` with no typed entry to
    /// load one for; otherwise the loader's own reason, of its own kind.
    pub(crate) fn check_unit(&self) -> Result<(), crate::native::Unused> {
        use crate::native::Unused;
        let Some(typed) = self.typed() else {
            return Ok(());
        };
        if typed.late_unit().is_some() {
            return Ok(());
        }
        Err(match typed.unit.get() {
            Some(Err(Unused::Damaged(why))) => {
                Unused::Damaged(format!("the entries' unit did not load: {why}"))
            }
            Some(Err(other)) => other.clone(),
            _ => Unused::Damaged("the entries' unit did not load".to_string()),
        })
    }

    /// Run entry `entry` on `args`: its result, or the error the
    /// tree-walker raises where native code left. The caller has counted
    /// the call's own depth ([`Interp::enter_call`]) and undoes it; the
    /// interpreter's step count is brought up to date here either way.
    pub(super) fn run(
        &self,
        interp: &mut Interp,
        entry: usize,
        ret: Ty,
        args: &[u64],
    ) -> Result<Value, Diagnostic> {
        let budget = budget_for(interp);
        let depth = i64::try_from(interp.calls_left()).unwrap_or(i64::MAX);
        let mut ctx = Context::new(budget, depth);
        let Some(code) = self.code.as_ref() else {
            return Err(internal(
                "the VM called a native entry on a code mapping it does not have".to_string(),
            ));
        };
        let Some((status, slot)) = code.call(entry, &mut ctx, args) else {
            return Err(internal(format!(
                "the VM called native entry {entry} with {} arguments it does not take",
                args.len()
            )));
        };
        let before = interp.steps();
        // One step for each mark native code passed.
        let took = u64::try_from(budget.saturating_sub(ctx.steps_left)).unwrap_or(0);
        if status == 0 {
            interp.add_steps_of_code(took);
            // It passed no more marks than the budget had steps for, and
            // gave none back.
            if ctx.steps_left < 0 || ctx.steps_left > budget {
                return Err(internal(format!(
                    "native entry {entry} returned with {} steps left of {budget}",
                    ctx.steps_left
                )));
            }
            return Ok(value(ret, slot));
        }
        let Some(site) = self.sites.get(ctx.site as usize) else {
            interp.add_steps_of_code(took);
            return Err(internal(format!(
                "native code left with status {status} at site {}, which the program does not have",
                ctx.site
            )));
        };
        let span = Span::new(site.start as usize, site.end as usize, site.line, site.col);
        let wrong = |what: &str| {
            internal(format!(
                "native code left at site {} with status {status} {what}",
                ctx.site
            ))
            .at(span)
        };
        if u8::try_from(status).ok().and_then(Exit::from_u8) != Some(site.kind) {
            interp.add_steps_of_code(took);
            return Err(wrong("that is not the site's kind"));
        }
        if site.kind == Exit::Budget {
            // Native code takes a step at a mark and leaves when that
            // took it below zero: with -1, having passed every mark the
            // budget had steps for and the one that spent it.
            if ctx.steps_left != -1 {
                interp.add_steps_of_code(took);
                return Err(wrong("and not with the budget one step overspent"));
            }
            // Every mark but that last is counted here. The last is the
            // interpreter's own tick, which raises E515 at the mark, and
            // words it by whether a loop is running: one of the VM's
            // frames' (the interpreter's count), the mark's own, or one
            // of a native caller's on the way out (the flag).
            interp.set_steps(before.saturating_add(u64::try_from(budget).unwrap_or(0)));
            let in_loop = site.in_loop || ctx.flags & 1 != 0;
            if in_loop {
                interp.loop_depth = interp.loop_depth.saturating_add(1);
            }
            let spent = interp.tick(span);
            if in_loop {
                interp.loop_depth = interp.loop_depth.saturating_sub(1);
            }
            return Err(spent
                .err()
                .unwrap_or_else(|| wrong("and the step budget is not spent")));
        }
        interp.add_steps_of_code(took);
        let raised = match site.kind {
            Exit::Operator => match bin_op(site.op) {
                Some(op) => binary(
                    op,
                    value(site.left, ctx.left),
                    value(site.right, ctx.right),
                    span,
                )
                .err(),
                None => None,
            },
            Exit::Negate => negate(value(Ty::Int, ctx.left), span).err(),
            Exit::Range => range_fits(int(ctx.left), int(ctx.right), span).err(),
            Exit::Depth => Some(depth_exceeded(span)),
            Exit::Budget => None,
        };
        Err(raised.unwrap_or_else(|| wrong("where the interpreter raises nothing")))
    }
}

/// The steps left of the budget as native code sees it: all there are
/// when there is no budget or more is left than a count holds. `Native`
/// gives this to an entry at a call and to a body at [`enter_body`].
pub(crate) fn budget_for(interp: &Interp) -> i64 {
    match interp.max_steps() {
        0 => i64::MAX,
        max => i64::try_from(max.saturating_sub(interp.steps())).unwrap_or(i64::MAX),
    }
}

/// A slot's bits as an int.
fn int(slot: u64) -> i64 {
    i64::from_ne_bytes(slot.to_ne_bytes())
}

/// The value a slot of type `ty` holds.
fn value(ty: Ty, slot: u64) -> Value {
    match ty {
        Ty::Null => Value::Null,
        Ty::Bool => Value::bool(slot != 0),
        Ty::Int => Value::Int(int(slot)),
        Ty::Float => Value::float(f64::from_bits(slot)),
    }
}

/// `v` as a slot of type `ty`, when it is of that type.
#[inline(always)]
pub(super) fn slot(ty: Ty, v: &Value) -> Option<u64> {
    match (ty, v) {
        (Ty::Int, Value::Int(i)) => Some(u64::from_ne_bytes(i.to_ne_bytes())),
        (Ty::Float, Value::Float(f)) => Some(f.get().to_bits()),
        (Ty::Bool, Value::Bool(b)) => Some(u64::from(b.get())),
        (Ty::Null, Value::Null) => Some(0),
        _ => None,
    }
}

/// The operator a site names, among those that can leave.
fn bin_op(o: cig_native::Op) -> Option<BinOp> {
    Some(match o {
        op::ADD => BinOp::Add,
        op::SUB => BinOp::Sub,
        op::MUL => BinOp::Mul,
        op::DIV => BinOp::Div,
        op::REM => BinOp::Rem,
        op::LT => BinOp::Lt,
        op::LE => BinOp::Le,
        op::GT => BinOp::Gt,
        op::GE => BinOp::Ge,
        _ => return None,
    })
}

#[cfg(test)]
thread_local! {
    /// How many times this thread entered a body: a test that runs a
    /// program through the driver reads it to know the driver ran.
    pub(crate) static ENTERED: Cell<u64> = const { Cell::new(0) };
    /// A pc the tests' body reports a defect at, once, when it is next
    /// entered: how a test sees what the VM does with one.
    pub(crate) static DEFECT: Cell<Option<u32>> = const { Cell::new(None) };
    /// The tests' body hands the interpreter one instruction and comes
    /// back, instead of the rest of the function: the body and the
    /// bytecode then take turns at every instruction.
    pub(crate) static ONE_AT_A_TIME: Cell<bool> = const { Cell::new(false) };
    /// After how many more instructions so handed over the tests' body makes every list that its frame has
    /// in a register one of values, and how many there are from then on between one time and the next:
    /// none ends it. Machine code does that which can't tell how the lists lie that it reads
    /// ([`Host::made_plain`]).
    pub(crate) static MAKES_PLAIN: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
    /// A test's body goes on by itself ([`BodyEntry::goes_on`]).
    pub(crate) static GOES_ON: Cell<bool> = const { Cell::new(false) };
    /// The tests' bodies run the instruction they are entered at
    /// through `Host::again`, as a guess that failed, and come back.
    pub(crate) static THROUGH_AGAIN: Cell<bool> = const { Cell::new(false) };
    /// The tests' bodies run the instruction they are entered at through
    /// `Host::quick`, and where it runs it come back at the next.
    pub(crate) static THROUGH_QUICK: Cell<bool> = const { Cell::new(false) };
    /// How many instructions `Host::quick` ran for this thread's bodies
    /// so.
    pub(crate) static QUICK_RAN: Cell<u64> = const { Cell::new(0) };
    /// The tests' bodies are given up when their guesses keep failing,
    /// as a program's are.
    pub(crate) static IMPATIENT: Cell<bool> = const { Cell::new(false) };
    /// The tests' body, entered at this pc, leaves `At` it at once, as
    /// a held guess that failed at a landing does: with the mark of a
    /// guess's leave when the flag is set, and without it as a body
    /// that stops for any other reason.
    pub(crate) static LEAVE_AT: Cell<Option<(u32, bool)>> = const { Cell::new(None) };
    /// The tests' body, entered at this pc, first takes this many
    /// steps from the context, as its machine code would have counted
    /// them: at every entry there, or at the next one alone when the
    /// flag is set.
    pub(crate) static OWN_AT: Cell<Option<(u32, i64, bool)>> = const { Cell::new(None) };
    /// The tests' body, entered at the first pc, has the interpreter
    /// run the function up to the second, then takes this many steps
    /// from the context, as its machine code would have counted them
    /// since, and leaves there with the mark of a guess's leave: a held
    /// guess that fails after the body did work of its own, at a pc
    /// that is not the one the body was entered at.
    pub(crate) static RUN_AND_LEAVE: Cell<Option<(u32, u32, i64)>> = const { Cell::new(None) };
    /// A body's `run` stops at a call of a compiled function instead of
    /// carrying it through, as it does where the stack has no room: the
    /// VM's own loop makes every call.
    pub(crate) static LEAVE_AT_CALLS: Cell<bool> = const { Cell::new(false) };
    /// How many calls this thread's bodies carried through to their
    /// return (`run` made the call and ran the callee under the body).
    pub(crate) static CARRIED: Cell<u64> = const { Cell::new(0) };
    /// The tests' body, when it reaches this pc, asks the host for
    /// this and, when the host did it, goes on at the last pc: as
    /// machine code does where it has the runtime do what an
    /// instruction would.
    pub(crate) static ASK_AT: Cell<Option<(u32, Ask, u32)>> = const { Cell::new(None) };
    /// The function whose body asks ([`ASK_AT`]); every function's
    /// when none is named.
    pub(crate) static ASK_IN: Cell<Option<usize>> = const { Cell::new(None) };
    /// How many steps a test's body takes from the context, as its
    /// machine code would have counted them, before it asks for
    /// `quick`.
    pub(crate) static ASK_STEPS: Cell<i64> = const { Cell::new(0) };
    /// What the host last answered a test's body that asked for
    /// `quick`.
    pub(crate) static QUICK: Cell<Option<u32>> = const { Cell::new(None) };
    /// How often that `quick` gave the body another table of the fields'
    /// places ([`Context::ways`]) than it was entered with.
    pub(crate) static NEW_WAYS: Cell<u64> = const { Cell::new(0) };
    /// What the host last answered a test's body that asked for a
    /// map's `fields`: `None` inside when it gave no view, else
    /// `ctx.left`, `ctx.right` and where the function's site cells are.
    pub(crate) static VIEW: Cell<Option<Option<(u64, u64, usize)>>> = const { Cell::new(None) };
    /// The address a test's body was last given by the host's `captured`
    /// ([`Ask::Captured`]).
    pub(crate) static CAPTURED: Cell<Option<usize>> = const { Cell::new(None) };
    /// The value a test's body hands the host with [`Ask::Take`] and
    /// [`Ask::Look`].
    pub(crate) static HANDED: RefCell<Option<Value>> = const { RefCell::new(None) };
    /// The tests' bodies have calls in place ([`Placing`]).
    pub(crate) static PLACING: RefCell<Option<Placing>> = const { RefCell::new(None) };
    /// Those of functions with a loop stay calls ([`LoopsApart`]).
    static LOOPS_APART: Cell<bool> = const { Cell::new(false) };
    /// How many calls this thread's bodies had in place, and in how many of
    /// them they stopped with the call's frame open.
    pub(crate) static PLACED: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
    /// How many times they stopped in front of one ([`Placing::in_front`]).
    pub(crate) static IN_FRONT: Cell<u64> = const { Cell::new(0) };
    /// The kind of a first argument that the tests' bodies refuse to be called with, as machine
    /// code does that was made for others.
    pub(crate) static REFUSES: Cell<Option<u8>> = const { Cell::new(None) };
    /// The tests' bodies call functions by themselves ([`Calling`]).
    pub(crate) static CALLING: RefCell<Option<Calling>> = const { RefCell::new(None) };
    /// How many calls this thread's bodies made by themselves: that returned,
    /// that came back before they had, and that there was no room for.
    pub(crate) static CALLED: Cell<[u64; 3]> = const { Cell::new([0; 3]) };
    /// The same of the calls this thread's VMs had such a body run
    /// ([`Native::call_body`]).
    pub(crate) static BY_THE_LOOP: Cell<[u64; 3]> = const { Cell::new([0; 3]) };
    /// How many times a host moved to another record ([`Host::stand`]), and
    /// how many calls it took in then.
    pub(crate) static TAKEN_IN: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
    /// How many calls that were made inside a call in place, and returned.
    pub(crate) static INSIDE: Cell<u64> = const { Cell::new(0) };
    /// The most closures this thread's frames held at a time when a call of one
    /// was taken in.
    pub(crate) static CLOSURES: Cell<usize> = const { Cell::new(0) };
    /// And how far up the registers were in use then, at the most.
    pub(crate) static HIGHEST: Cell<usize> = const { Cell::new(0) };
}

/// A body is entered or called: the tests count that, and their bodies read the program.
#[cfg(test)]
pub(super) fn called_in_tests(program: &Rc<super::Program>) {
    ENTERED.with(|n| n.set(n.get() + 1));
    PLACING.with(|p| {
        if let Some(placing) = &mut *p.borrow_mut() {
            placing.program = Some(Rc::clone(program));
        }
    });
    CALLING.with(|c| {
        if let Some(calling) = &mut *c.borrow_mut() {
            calling.program = Some(Rc::clone(program));
        }
    });
}

/// How the tests' bodies call functions by themselves: what machine code does
/// ([`cig_native::frames`]), in plain Rust ([`cig_native::by_hand`]).
#[cfg(test)]
#[derive(Clone)]
pub(crate) struct Calling {
    /// How many instructions of a function so called its body has done when it
    /// stops; `None` to go on to the return.
    pub(crate) stops_after: Option<u32>,
    /// Such a stop is a leave on a guess.
    pub(crate) on_a_guess: bool,
    /// The program whose body is entered: a compiler has the instructions in
    /// what it made of them, and the tests' body reads them here.
    pub(crate) program: Option<Rc<super::Program>>,
}

#[cfg(test)]
impl Calling {
    fn program(&self) -> &Rc<super::Program> {
        self.program.as_ref().expect("a body that was entered")
    }

    fn instr(&self, func: usize, pc: u32) -> Option<&DecodedInstr> {
        let of = self.program.as_deref()?.funcs.get(func)?;
        of.code.get(pc as usize)?.as_ref()
    }

    /// The body of `func`, entered by the VM at `pc`: the call that is there,
    /// where it can make it, or one instruction, and the call it leads to. The
    /// host stands at its record when it has returned, as the loader sees to.
    fn body<H: Host>(&self, func: usize, pc: u32, ctx: &mut Context, host: &mut H) -> Stop {
        let stop = match self.call(func, pc, ctx, host) {
            Some(stop) => stop,
            None => match self.one(func, pc, ctx, host) {
                Stop::At(next) if next != pc => {
                    let call = self.call(func, next, ctx, host);
                    call.unwrap_or(Stop::At(next))
                }
                stop => stop,
            },
        };
        by_hand::asks(ctx, host);
        stop
    }

    /// The function the call `d` is of, where a body can make it: the one it
    /// names, or that of the value in the register, which says which it is.
    fn callee(&self, d: &DecodedInstr, r0: *mut u8) -> Option<usize> {
        let functions = &self.program().functions;
        let func = match d.op {
            Op::CALLF => d.c as usize,
            Op::CALL if d.c == 0 => {
                let of = by_hand::function(r0, d.a as usize, functions)?;
                (of.arity == d.b_u).then_some(of.func)?
            }
            _ => return None,
        };
        functions.is_open(func).then_some(func)
    }

    /// The call at `pc` of `func`, on the registers at the context's frame,
    /// where it is one the body can make: the stop it goes on with, or has to
    /// give back. `None` where it can not, and for any other instruction.
    fn call<H: Host>(&self, func: usize, pc: u32, ctx: &mut Context, host: &mut H) -> Option<Stop> {
        let regs = self.program().funcs.get(func)?.reg_count;
        self.call_inside((func, 0, regs), &[], pc, ctx, host)
    }

    /// [`Calling::call`] in a function whose registers start so many above the
    /// context's: one the body has in place, inside the calls at `around`. The body
    /// has `regs` registers with those of its calls in place.
    fn call_inside<H: Host>(
        &self,
        (func, above, regs): (usize, usize, usize),
        around: &[u32],
        pc: u32,
        ctx: &mut Context,
        host: &mut H,
    ) -> Option<Stop> {
        let d = self.instr(func, pc)?;
        let proto = self.program().funcs.get(func)?;
        if !proto.plain {
            return None;
        }
        let own = ctx.frame;
        let its = own.wrapping_add(above * cig_native::value::SIZE);
        let callee = self.callee(d, its)?;
        let (below, takes) = (above + d.a as usize, d.b_u as usize);
        let first = below + 1;
        by_hand::lets_go(ctx, host, first + takes..regs);
        let far = first * cig_native::value::SIZE;
        let r0 = ctx.frame.wrapping_add(far);
        if !by_hand::goes_inside(ctx, around) {
            return None;
        }
        let args = by_hand::hands_over(ctx, first, takes);
        let count = |n: usize| {
            CALLED.with(|c| {
                let mut counts = c.get();
                counts[n] += 1;
                c.set(counts);
            });
        };
        let record = Record::Its(NEW | pc).begins(ctx, by_hand::tags(&args));
        let (what, gives) = self.called(callee, (r0, record), args, ctx, host);
        match what {
            _ if layout::returned(what).is_some() => {
                count(0);
                by_hand::comes_out(ctx, around.len());
                ctx.frame = own;
                by_hand::holds_again(ctx, first, takes, &args);
                by_hand::lets_go(ctx, host, first..first + takes);
                by_hand::gets(ctx, host, below, gives);
                if !around.is_empty() {
                    INSIDE.with(|n| n.set(n.get() + 1));
                    // The rest of that body asks its host with no look at who it
                    // stands for.
                    by_hand::asks(ctx, host);
                }
                Some(Stop::At(pc + d.width))
            }
            layout::REFUSED => {
                count(2);
                by_hand::comes_out(ctx, around.len());
                by_hand::holds_again(ctx, first, takes, &args);
                None
            }
            bits => {
                count(1);
                let stop = Stop::from_bits(bits).expect("a stop");
                by_hand::asks(ctx, host);
                let on = host.carry(ctx, stop);
                // The call is over, whatever became of it, and so is the loan.
                by_hand::holds_again(ctx, first, takes, &args);
                by_hand::lets_go(ctx, host, first..first + takes);
                Some(on)
            }
        }
    }

    /// The body of `func`, whose `R(0)` is at `r0`, entered by another one's machine
    /// code. These are its first arguments.
    fn called<H: Host>(
        &self,
        func: usize,
        (r0, record): (*mut u8, *mut Frame),
        args: by_hand::Arguments,
        ctx: &mut Context,
        host: &mut H,
    ) -> (u64, by_hand::Handed) {
        let none = (cig_native::value::NULL, 0);
        let of = self.program().funcs.get(func);
        let of = of.expect("a function that was entered");
        let functions = &self.program().functions;
        let is_expected = REFUSES.with(Cell::get) != Some(args[0].0);
        if !is_expected || !by_hand::enters(ctx, functions, func, r0, record) {
            return (layout::REFUSED, none);
        }
        let is_by_a_body = by_hand::is_by_a_body(record);
        for reg in (0..args.len()).chain(of.arity..of.reg_count) {
            let is_empty = reg >= of.reg_count || by_hand::is_null_now(r0, reg);
            assert!(is_empty, "something is left in R{reg} of fn {func}");
        }
        by_hand::finds(ctx, &args, of.arity);
        let ours = ctx.slots[0] as *const u8;
        let (mut pc, mut done) = (0, 0);
        loop {
            let Some(d) = self.instr(func, pc) else {
                return (Stop::At(pc).bits(), none);
            };
            if self.stops_after == Some(done) {
                if self.on_a_guess {
                    ctx.flags |= Context::LEFT_ON_A_GUESS;
                }
                return (Stop::At(pc).bits(), none);
            }
            done += 1;
            match d.op {
                Op::RET => {
                    let gives = by_hand::returns(ctx, host, d.a as usize, of.reg_count);
                    return (layout::RETURNED + u64::from(gives.0), gives);
                }
                // Machine code counts its own.
                Op::STEPS => {
                    let left = ctx.steps_left - i64::from(d.b_u);
                    if left < 0 {
                        return (Stop::At(pc).bits(), none);
                    }
                    ctx.steps_left = left;
                    pc += d.width;
                    continue;
                }
                // And reads what its closure captured where that lies.
                Op::GETUP => {
                    let ups = of.upvalues(self.program(), func);
                    let closure = match is_by_a_body {
                        false => ours,
                        true => by_hand::closure_below(ctx),
                    };
                    if by_hand::getup(ctx, closure, d.a as usize, (d.b_u as usize, ups)) {
                        pc += d.width;
                        continue;
                    }
                }
                _ => {}
            }
            let stop = match self.call(func, pc, ctx, host) {
                Some(stop) => stop,
                None => {
                    by_hand::asks(ctx, host);
                    self.one(func, pc, ctx, host)
                }
            };
            match stop {
                Stop::At(next) if next != pc => pc = next,
                // Nothing goes on here: the VM has the frame.
                stop => return (stop.bits(), none),
            }
        }
    }

    /// The instruction at `pc` of `func`, by the helper this body runs its
    /// instructions with.
    fn one<H: Host>(&self, func: usize, pc: u32, ctx: &mut Context, host: &mut H) -> Stop {
        let ahead = Registers::ahead(self.program(), func, pc, ctx);
        let stop = self.one_unseen(func, pc, ctx, host);
        if let Some(ahead) = ahead {
            ahead.behind(stop, ctx);
        }
        stop
    }

    fn one_unseen<H: Host>(&self, func: usize, pc: u32, ctx: &mut Context, host: &mut H) -> Stop {
        let next = pc + self.instr(func, pc).map_or(1, |d| d.width);
        if THROUGH_AGAIN.with(Cell::get) {
            return host.again(ctx, pc);
        }
        if THROUGH_QUICK.with(Cell::get) {
            match host.quick(ctx, pc) {
                1 => {
                    QUICK_RAN.with(|n| n.set(n.get() + 1));
                    return Stop::At(next);
                }
                2 => return Stop::Raised(pc),
                _ => {}
            }
        }
        host.run(ctx, pc, next)
    }
}

/// The registers of a function ahead of an instruction that a host runs for its body, to be
/// held to what they are behind it. Machine code goes on with what it knew: it looks at no
/// register that the instruction doesn't write, and takes everything above a call's result
/// for empty.
#[cfg(test)]
struct Registers<'p> {
    d: &'p DecodedInstr,
    func: usize,
    had: Vec<(u8, u64)>,
}

#[cfg(test)]
impl<'p> Registers<'p> {
    /// Those that the instruction at `pc` of `func` is about to run on.
    fn ahead(program: &'p super::Program, func: usize, pc: u32, ctx: &Context) -> Option<Self> {
        let of = program.funcs.get(func)?;
        let d = of.code.get(pc as usize)?.as_ref()?;
        let had = (0..of.reg_count).map(|reg| by_hand::holds(ctx.frame, reg));
        // One whose registers carry cells is no body's to know.
        let had = if of.plain { had.collect() } else { Vec::new() };
        Some(Registers { d, func, had })
    }

    /// The host came back with `stop`: if the body goes on, it finds these.
    fn behind(self, stop: Stop, ctx: &Context) {
        let (d, a) = (self.d, self.d.a as usize);
        if !matches!(stop, Stop::At(next) if next != d.pc) {
            return;
        }
        for (reg, had) in self.had.into_iter().enumerate() {
            let is_written = match d.op {
                Op::CALL | Op::CALLF if reg > a => {
                    let is_empty = by_hand::holds(ctx.frame, reg).0 < cig_native::value::OWNS;
                    let func = self.func;
                    assert!(
                        is_empty,
                        "something is left in R{reg} of fn {func} behind {d:?}"
                    );
                    continue;
                }
                Op::FORPREP => reg == a + 3,
                Op::FORLOOP => reg == a || reg == a + 3,
                Op::ITERPREP => reg == a + 1 || reg == a + 2,
                Op::ITERNEXT => reg == a + 2 || reg == a + 3,
                Op::JMP | Op::LOOP | Op::TEST | Op::TESTN | Op::STEPS | Op::NOP => false,
                Op::EQJ | Op::NEJ | Op::LTJ | Op::LEJ | Op::THROW | Op::EXHALE => false,
                Op::SETFIELD | Op::SETINDEX | Op::APPENDLIST | Op::INSERTMAP => false,
                Op::SETUP | Op::CELLSET | Op::PACK | Op::TRY_ENTER | Op::TRY_LEAVE => false,
                Op::BURN_ENTER | Op::BURN_LEAVE | Op::COMP_ENTER | Op::COMP_LEAVE => false,
                _ => reg == a,
            };
            if !is_written {
                let has = by_hand::holds(ctx.frame, reg);
                assert_eq!(
                    has, had,
                    "R{reg} of fn {} is another behind {d:?}",
                    self.func
                );
            }
        }
    }
}

/// How the tests' bodies have calls in place.
#[cfg(test)]
#[derive(Clone)]
pub(crate) struct Placing {
    /// How many instructions of a call in place the body has done when it
    /// stops inside it; `None` to go on to the return.
    pub(crate) stops_after: Option<u32>,
    /// It stops in front of each call that it has in place, as machine code does that has to let go of
    /// something there. That's in its own function, and nothing of the call is done but that the
    /// registers of the one that's called have null.
    pub(crate) in_front: bool,
    /// A stop inside is a leave on a guess.
    pub(crate) on_a_guess: bool,
    /// The program whose body is entered: a compiler has the functions it
    /// writes where they are called, and the tests' body reads them here.
    pub(crate) program: Option<Rc<super::Program>>,
    /// The calls inside those it has in place that are none themselves are the
    /// body's own to make, as [`Calling`] makes one.
    pub(crate) calling: Option<Calling>,
}

/// The most calls in place one in another, and the most a body has: a
/// function that calls itself would have itself in place for as long as calls
/// may nest.
#[cfg(test)]
const DEEPEST: usize = 3;
#[cfg(test)]
const MOST: usize = 200;
/// The functions one call through a value has a row for.
#[cfg(test)]
const EACH: usize = 3;

/// As long as this is there, the tests' bodies on its thread call a function that has a loop,
/// as a compiler does where one is long or calls somebody itself.
#[cfg(test)]
pub(crate) struct LoopsApart;

#[cfg(test)]
impl LoopsApart {
    pub(crate) fn from_here() -> LoopsApart {
        LOOPS_APART.set(true);
        LoopsApart
    }
}

#[cfg(test)]
impl Drop for LoopsApart {
    fn drop(&mut self) {
        LOOPS_APART.set(false);
    }
}

#[cfg(test)]
impl Placing {
    fn instr(&self, func: usize, pc: u32) -> Option<&DecodedInstr> {
        let of = self.program.as_deref()?.funcs.get(func)?;
        of.code.get(pc as usize)?.as_ref()
    }

    /// What the tables of the body of `func` say of its calls in place: every
    /// `callf` whose function can be, and every `call` for each of the first
    /// [`EACH`] functions that can be and take its arguments, [`DEEPEST`] deep.
    pub(super) fn rows(program: &super::Program, func: usize) -> Vec<Placed> {
        let takes = |d: &DecodedInstr, func: usize| {
            let of = program.funcs.get(func);
            of.is_some_and(|of| of.arity == d.b_u as usize)
        };
        let can_be = |func: usize| {
            // That loads the function.
            let can = program.can_be_in_place(func);
            let has_a_loop = || program.funcs.get(func).is_some_and(|of| of.has_a_loop());
            can && !(LOOPS_APART.get() && has_a_loop())
        };
        let of_a_value = |d: &DecodedInstr| {
            let every = 1..program.heads.len();
            let can = every.filter(|func| can_be(*func) && takes(d, *func));
            can.take(EACH).collect::<Vec<_>>()
        };
        // A builtin has the function in place that is written in its call, or some that its
        // argument's register may have.
        let handed_over = |of: &super::Proto, d: &DecodedInstr| {
            let one = |func: &usize| {
                let head = program.heads.get(*func);
                head.is_some_and(|head| head.arity == 1) && can_be(*func)
            };
            match super::again::written_in(of, d) {
                Some(func) => Some(func).into_iter().filter(one).collect(),
                // Those that are made in the function around first.
                None if super::again::is_a_walk(of, d) => {
                    let own = of.children.iter().copied();
                    let every = own.chain(1..program.heads.len());
                    every.filter(one).take(EACH).collect::<Vec<_>>()
                }
                None => Vec::new(),
            }
        };
        let calls = |func: usize| {
            let _ = program.ready(func, Span::default());
            let of = program.funcs.get(func);
            let code = of.map(|of| of.code.iter().flatten().map(move |d| (of, d)));
            let mut calls = Vec::new();
            for (of, d) in code.into_iter().flatten() {
                if of.ends_a_cell(d) {
                    continue;
                }
                let named = d.c as usize;
                let funcs = match d.op {
                    Op::CALLF if can_be(named) => vec![named],
                    Op::CALL if d.c == 0 => of_a_value(d),
                    Op::CALLM => handed_over(of, d),
                    _ => continue,
                };
                calls.extend(funcs.into_iter().map(|func| (d.pc, func)));
            }
            calls
        };
        let mut rows = Vec::new();
        let mut around = vec![(0, func)];
        for _ in 0..DEEPEST {
            for (within, func) in std::mem::take(&mut around) {
                for (pc, func) in calls(func) {
                    if rows.len() < MOST {
                        let func = func as u32;
                        rows.push(Placed { within, pc, func });
                        let func = func as usize;
                        around.push((rows.len() as u32, func));
                    }
                }
            }
        }
        rows
    }

    /// The body `entry` of `func`, entered at `pc`: the call that is there, in
    /// place, or one instruction, and the call it leads to. So it has every
    /// call of the function in place that it can: the bytecode runs what a
    /// body stops at.
    fn body<H: Host>(&self, entry: &BodyEntry, pc: u32, ctx: &mut Context, host: &mut H) -> Stop {
        assert_eq!(ctx.within, 0, "a body is entered in its own function");
        let call = self.at(entry, pc, ctx, host);
        if let Some(stop) = call.or_else(|| self.leaves_out(entry, pc, ctx, host)) {
            return stop;
        }
        match self.one(entry.code_index, pc, false, ctx, host) {
            Stop::At(next) if next != pc => {
                let call = self.at(entry, next, ctx, host);
                call.unwrap_or(Stop::At(next))
            }
            stop => stop,
        }
    }

    /// What the body does at a `closure` of its own whose function nobody wants but a call in place
    /// ([`Late`]): the register has null, and the body goes on up to that call and into it. `None`
    /// at any other instruction.
    fn leaves_out<H: Host>(
        &self,
        entry: &BodyEntry,
        pc: u32,
        ctx: &mut Context,
        host: &mut H,
    ) -> Option<Stop> {
        let d = self.instr(entry.code_index, pc)?;
        let mut now = pc + d.width;
        let is_it = |late: &Late| late.from == pc && matches!(late.is, Is::Made(_));
        entry.calls()?.late(0, now).find(is_it)?;
        assert!(d.op == Op::CLOSURE && host.clear(ctx, d.a));
        loop {
            if let Some(stop) = self.at(entry, now, ctx, host) {
                return Some(stop);
            }
            match self.one(entry.code_index, now, false, ctx, host) {
                Stop::At(next) if next != now => now = next,
                // Whoever goes on makes it, and does what is behind it again.
                _ => return Some(Stop::At(pc)),
            }
        }
    }

    /// What the body does at `pc` of its own function where a `callf` it has
    /// in place is there: the callee's instructions one after another on the
    /// registers the call would give it, each by a helper that is told where
    /// the body is ([`Context::within`]), and at its `ret` what a `ret` does.
    /// It stops after the call, or inside it. `None` where there is no such
    /// call: it is an instruction like any other then.
    fn at<H: Host>(
        &self,
        entry: &BodyEntry,
        pc: u32,
        ctx: &mut Context,
        host: &mut H,
    ) -> Option<Stop> {
        let calls = entry.calls()?;
        let mut within = self.into(calls, 0, entry.code_index, pc, ctx, host)?;
        if self.in_front {
            IN_FRONT.with(|n| n.set(n.get() + 1));
            return Some(Stop::At(pc));
        }
        let (mut placed, mut now, mut done) = (1, 0, 0);
        let stop = loop {
            let here = calls.call(within)?;
            let first = here.first as u32;
            let d = self.instr(here.func, now)?;
            if self.stops_after == Some(done) {
                if self.on_a_guess {
                    ctx.flags |= Context::LEFT_ON_A_GUESS;
                }
                break Stop::At(now);
            }
            done += 1;
            // A `mov` that hands on a function which nobody has made hands on null.
            let hands_on = |late: Late| late.from == now && matches!(late.is, Is::From(_));
            if calls.late(within, now + d.width).any(hands_on) {
                assert!(host.clear(ctx, first + d.a));
                now += d.width;
                continue;
            }
            if d.op == Op::RET && here.by.is_a_builtin() {
                let of = (entry.code_index, within);
                match self.gives_the_walk(calls, of, first + d.a, ctx, host) {
                    Some(true) => now = 0,
                    Some(false) => {
                        (within, now) = (here.within, here.after as u32);
                        if within == 0 {
                            break Stop::At(now);
                        }
                    }
                    None => break Stop::At(now),
                }
                continue;
            }
            if d.op == Op::RET {
                // The result is moved, as a return moves it: nothing the
                // function held is held any longer.
                let given = first + d.a;
                assert!(host.copy(ctx, first - 1, given) && host.clear(ctx, given));
                (within, now) = (here.within, here.after as u32);
                match within {
                    0 => break Stop::At(now),
                    _ => continue,
                }
            }
            if let Some(call) = self.into(calls, within, here.func, now, ctx, host) {
                placed += 1;
                (within, now) = (call, 0);
                continue;
            }
            if let Some(stop) = self.calls(calls, within, now, ctx, host) {
                match stop {
                    Stop::At(next) if next != now => {
                        now = next;
                        continue;
                    }
                    stop => break stop,
                }
            }
            ctx.within = within;
            let stop = self.one(here.func, now, true, ctx, host);
            assert_eq!(ctx.within, within, "where the body is, is its own to say");
            if stop == Stop::At(now) || !matches!(stop, Stop::At(_)) {
                // Nothing goes on here: the bytecode has the frames.
                break stop;
            }
            // Null is in every register again that had such a function for the VM's sake.
            let mut at = Some((within, now));
            while let Some((within, pc)) = at {
                for late in calls.late(within, pc) {
                    let (tag, _) = by_hand::holds(ctx.frame, late.register);
                    assert_eq!(tag, cig_native::value::NULL, "call {within} at {pc}");
                }
                at = calls.call(within).map(|call| (call.within, call.pc));
            }
            ctx.within = 0;
            // The context is the body's own: as a helper leaves it that is
            // asked for nothing there. (Steps that a call of the body's own
            // counted are taken from it then.)
            let (frame, left) = (ctx.frame, ctx.steps_left);
            assert_eq!(host.run(ctx, pc, pc), Stop::At(pc));
            assert_eq!(ctx.frame, frame);
            assert!(self.calling.is_some() || ctx.steps_left == left);
            if let Stop::At(next) = stop {
                now = next;
            }
        };
        ctx.within = within;
        PLACED.with(|n| {
            let (in_place, stopped) = n.get();
            n.set((in_place + placed, stopped + u64::from(within != 0)));
        });
        Some(stop)
    }

    /// The call at `pc` of the function of the call in place `within`, where the
    /// body makes it by itself: the stop that function goes on with, or has to
    /// give back. `None` where it can not, and for any other instruction.
    fn calls<H: Host>(
        &self,
        calls: &Calls,
        within: u32,
        pc: u32,
        ctx: &mut Context,
        host: &mut H,
    ) -> Option<Stop> {
        let calling = self.calling.as_ref()?;
        let here = calls.call(within)?;
        let mut around = Vec::new();
        let mut at = within;
        while let Some(call) = calls.call(at) {
            // A frame of a call through a value holds the closure, which is the
            // runtime's to make. If nobody has made that one, the call's row says who it is.
            let is_its = |late: Late| late.register == call.holds;
            if call.by == By::Value && !calls.late(call.within, call.pc).any(is_its) {
                return None;
            }
            around.insert(0, call.pc);
            at = call.within;
        }
        let of = (here.func, here.first, calls.regs);
        calling.call_inside(of, &around, pc, ctx, host)
    }

    /// The body goes into the call at `pc` of `caller`, where it is `within`,
    /// when it has that one in place: a call gives its function null in every
    /// register past the arguments.
    fn into<H: Host>(
        &self,
        calls: &Calls,
        within: u32,
        caller: usize,
        pc: u32,
        ctx: &mut Context,
        host: &mut H,
    ) -> Option<u32> {
        let d = self.instr(caller, pc)?;
        let first = calls.call(within).map_or(0, |call| call.first as u32);
        let func = match d.op {
            Op::CALLF => d.c as usize,
            // Whatever the register holds is what is called. If nobody made that one, its row
            // says who it is.
            Op::CALL => {
                let reg = first + d.a;
                let mut late = calls.late(within, pc);
                match late.any(|late| late.register == reg as usize) {
                    true => calls.only_at(within, pc)?.func,
                    false => host.which(reg).checked_sub(1)? as usize,
                }
            }
            Op::CALLM => {
                let of = self.program.as_deref()?.funcs.get(caller)?;
                match super::again::written_in(of, d) {
                    Some(func) => func,
                    None if !super::again::is_a_walk(of, d) => return None,
                    None => host.which(first + d.a + 1).checked_sub(1)? as usize,
                }
            }
            _ => return None,
        };
        let id = calls.at(within, pc, func)?;
        let call = calls.call(id)?;
        let of = self.program.as_deref()?.funcs.get(call.func)?;
        if call.by.is_a_builtin() {
            return self
                .begins_a_walk(call, first + d.a, ctx, host)
                .then_some(id);
        }
        for reg in d.b_u..of.reg_count as u32 {
            assert!(host.clear(ctx, call.first as u32 + reg));
        }
        Some(id)
    }

    /// The walk of a builtin over the list in register `of`: its registers are made, and the
    /// function has the first item. `false`, with nothing changed, where there is no list or
    /// nothing in it: the call is one like any other then.
    fn begins_a_walk<H: Host>(&self, call: Call, of: u32, ctx: &mut Context, host: &mut H) -> bool {
        let at = call.first as u32 - layout::WALK_FIRST;
        // The function may write to the list, and the walk is over what it was: a copy.
        let items = (0..).map_while(|n| by_hand::item(ctx.frame, of as usize, n));
        let items: Vec<_> = items.collect();
        if items.is_empty() {
            return false;
        }
        for n in layout::WALK_LIST..layout::WALK_FIRST {
            assert!(host.clear(ctx, at + n));
        }
        let list = H::new_list(items.len() as u32);
        by_hand::fills(list, &items, None);
        let list = (cig_native::value::LIST, list);
        let walked = (at + layout::WALK_LIST) as usize;
        by_hand::puts(ctx.frame, walked, list);
        let item = by_hand::item(ctx.frame, walked, 0).unwrap_or_default();
        by_hand::puts(ctx.frame, (at + layout::WALK_ITEM) as usize, item);
        // No value of a function that is written there is left: whoever needs one makes it.
        if call.by == By::Builtin {
            assert!(host.clear(ctx, of + 1));
        }
        let made = (cig_native::value::LIST, H::new_list(0));
        by_hand::puts(ctx.frame, (at + layout::WALK_MADE) as usize, made);
        self.has_the_item(call, at, 1, ctx, host);
        true
    }

    /// The function `call` has the item that the walk is at, and null in all other registers;
    /// item `next` is the one behind it.
    fn has_the_item<H: Host>(
        &self,
        call: Call,
        at: u32,
        next: u64,
        ctx: &mut Context,
        host: &mut H,
    ) {
        let of = self.program.as_deref().and_then(|p| p.funcs.get(call.func));
        for reg in 0..of.map_or(0, |of| of.reg_count) {
            assert!(host.clear(ctx, (call.first + reg) as u32));
        }
        let int = (cig_native::value::INT, next);
        by_hand::puts(ctx.frame, (at + layout::WALK_NEXT) as usize, int);
        assert!(host.copy(ctx, call.first as u32, at + layout::WALK_ITEM));
    }

    /// The function of the call in place `within`, which a builtin made, gives what register
    /// `gives` has: whether there is another call to make, which has begun then. Where there
    /// is none, the builtin's call has its result. `None`, with nothing done, where this body
    /// can't say what `filter` makes of it.
    fn gives_the_walk<H: Host>(
        &self,
        calls: &Calls,
        (own, within): (usize, u32),
        gives: u32,
        ctx: &mut Context,
        host: &mut H,
    ) -> Option<bool> {
        let call = calls.call(within)?;
        let around = calls.call(call.within);
        let (caller, first) = around.map_or((own, 0), |around| (around.func, around.first));
        let d = self.instr(caller, call.pc)?;
        let of = self.program.as_deref()?.funcs.get(caller)?;
        let name = of.consts.get(d.b_u as usize);
        let filters = matches!(name, Some(Value::Str(name)) if &**name == "filter");
        let at = call.first as u32 - layout::WALK_FIRST;
        let (made, item) = (at + layout::WALK_MADE, at + layout::WALK_ITEM);
        // The push itself gives null, where nobody looks any more.
        let puts = match filters {
            false => Some((gives, item)),
            true => match by_hand::holds(ctx.frame, gives as usize) {
                (cig_native::value::BOOL, is) => (is != 0).then_some((item, call.first as u32)),
                _ => return None,
            },
        };
        if let Some((value, null)) = puts {
            assert!(host.push(ctx, made, value, null));
        }
        let (_, next) = by_hand::holds(ctx.frame, (at + layout::WALK_NEXT) as usize);
        if let Some(it) = by_hand::item(ctx.frame, (at + layout::WALK_LIST) as usize, next as usize)
        {
            assert!(host.clear(ctx, item));
            by_hand::puts(ctx.frame, item as usize, it);
            self.has_the_item(call, at, next + 1, ctx, host);
            return Some(true);
        }
        assert!(host.copy(ctx, first as u32 + d.a, made));
        let regs = self.program.as_deref()?.funcs.get(call.func)?.reg_count;
        for reg in at + 1..(call.first + regs) as u32 {
            assert!(host.clear(ctx, reg));
        }
        Some(false)
    }

    /// The instruction at `pc` of `func`, by the helper this body runs its
    /// instructions with; or all from there on, where it hands over what it
    /// can and `whole` says that it may. In a call in place the host is had to
    /// stand there first, as the loader's helpers for one do.
    fn one<H: Host>(
        &self,
        func: usize,
        pc: u32,
        whole: bool,
        ctx: &mut Context,
        host: &mut H,
    ) -> Stop {
        let inside = ctx.within != 0;
        let d = self.instr(func, pc);
        let next = pc + d.map_or(1, |d| d.width);
        let quick = THROUGH_QUICK.with(Cell::get);
        if quick {
            let done = match inside {
                true => host.quick_in(ctx, pc),
                false => host.quick(ctx, pc),
            };
            match done {
                1 => {
                    QUICK_RAN.with(|n| n.set(n.get() + 1));
                    return Stop::At(next);
                }
                2 => return Stop::Raised(pc),
                _ => {}
            }
        }
        let of = self.program.as_deref().and_then(|p| p.funcs.get(func));
        let to = match of {
            Some(of) if whole && !quick && !ONE_AT_A_TIME.with(Cell::get) => of.code.len() as u32,
            _ => next,
        };
        assert!(!inside || host.step_in(ctx, pc));
        if inside {
            // The context says after that where the registers of the call in place are.
            assert_eq!(host.run(ctx, pc, pc), Stop::At(pc));
        }
        let program = self.program.as_deref().filter(|_| to == next);
        let ahead = program.and_then(|p| Registers::ahead(p, func, pc, ctx));
        let stop = match THROUGH_AGAIN.with(Cell::get) {
            true => host.again(ctx, pc),
            false => host.run(ctx, pc, to),
        };
        if let Some(ahead) = ahead {
            ahead.behind(stop, ctx);
        }
        if inside {
            host.step_out(ctx);
        }
        stop
    }
}

/// What a test's body asks its host for ([`ASK_AT`]).
#[cfg(test)]
#[derive(Clone, Copy)]
pub(crate) enum Ask {
    /// `push(list, value, dst)`.
    Push(u32, u32, u32),
    /// `copy(dst, src)`.
    Copy(u32, u32),
    /// `clear(reg)`.
    Clear(u32),
    /// `quick(pc)`, at the pc the body asks at. What it answered is
    /// kept in [`QUICK`].
    Quick,
    /// `take(dst, at)`, with the value of [`HANDED`] where native code
    /// has an address: the glue between the two shares it.
    Take(u32),
    /// `fields(reg)`: what it gave is kept in [`VIEW`], and the
    /// bytecode goes on as if the host had done nothing.
    Fields(u32),
    /// `captured(up)`: the address is kept in [`CAPTURED`], and the bytecode
    /// goes on as if the host had done nothing.
    Captured(u32),
    /// `captured_in(reg, up)`, the same of the closure a register holds.
    CapturedIn(u32, u32),
    /// `look(at)`, at the value of [`HANDED`]: what it gave is kept in
    /// [`VIEW`], with which of the two it found in the last place, and the
    /// bytecode goes on as if the host had done nothing.
    Look,
    /// `builtin(which, ..)`, with the list of [`HANDED`] for its arguments. What it gives goes
    /// to register `dst`. The host isn't told where it stands before that.
    Builtin(u32, u32),
}

thread_local! {
    /// Where this thread's stack starts and how long it is, once the
    /// thread has said ([`stack_starts_here`]).
    static STACK: Cell<Option<(usize, usize)>> = const { Cell::new(None) };
}

/// The stack kept free under native code beyond what its own calls may
/// use: for the entry's frame, and for the VM to go on with whatever
/// comes back.
const SPARE: usize = 1 << 20;

/// Say that the calling frame is at the start of a stack of `size`
/// bytes. The thread a run is on says it once, before the run. A thread
/// that never says it runs no native code: every call runs the bytecode.
pub fn stack_starts_here(size: usize) {
    let mark = 0u8;
    let here = std::ptr::addr_of!(mark) as usize;
    STACK.with(|s| s.set(Some((here, size))));
}

/// The stack has room for `bytes` of native code and [`SPARE`] to
/// spare under it, from here down.
#[inline(never)]
fn has_room_for(bytes: usize) -> bool {
    stack_left().is_some_and(|left| left >= bytes.saturating_add(SPARE))
}

/// How much of the stack is left from here down; `None` on a thread that never
/// said how much there is.
#[inline(always)]
fn stack_left() -> Option<usize> {
    let mark = 0u8;
    let here = std::ptr::addr_of!(mark) as usize;
    let (start, size) = STACK.with(Cell::get)?;
    // The stack grows down from its start.
    Some(size.saturating_sub(start.saturating_sub(here)))
}

/// The stack has room for native code whose calls nest `calls` deep, at
/// [`MAX_FRAME`] bytes a call, with [`SPARE`] to spare. Native code is
/// entered only when it has: its depth is not cut to fit (that would
/// move E506), so a call that finds no room runs the bytecode.
#[inline]
pub(super) fn has_room(calls: usize) -> bool {
    has_room_for(calls.saturating_mul(MAX_FRAME))
}

/// The stack has room for one body's call, at [`MAX_BODY_FRAME`] bytes,
/// with [`SPARE`] to spare. A body is entered only where it has.
#[inline]
pub(super) fn has_body_room() -> bool {
    has_room_for(MAX_BODY_FRAME)
}

/// How many bodies the stack has room for one inside the other, at as many
/// bytes each, with as much to spare: the calls machine code may make by itself
/// from here. Most bodies use a hundredth of that. Where one makes more calls
/// all the same, the VM makes the next, and looks again how much there is.
#[inline]
pub(super) fn bodies_that_fit() -> usize {
    stack_left().map_or(0, |left| left.saturating_sub(SPARE) / MAX_BODY_FRAME)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::Operands;
    use cig_bytecode::{Instr, Op};

    /// Machine code called the function by itself not once.
    const NONE: fn() -> u64 = || 0;

    /// A body of a ten-word function with resume points at pcs 0, 4
    /// and 7.
    fn entry() -> BodyEntry {
        resolved(&[0, 4, 7], &ten_nops()).expect("a body")
    }

    /// A body with resume points at `pcs` of the function `code`, whose
    /// registers carry no cell.
    fn resolved(pcs: &[u32], code: &[Option<DecodedInstr>]) -> Option<BodyEntry> {
        let words = Word::table(code, &[], &[]);
        BodyEntry::resolve(
            0,
            pcs,
            Lines {
                words: &words,
                code,
            },
        )
    }

    /// [`Native::body_of`] for a function of `code`.
    fn asked<'n>(
        native: &'n Native,
        func: usize,
        code: &[Option<DecodedInstr>],
    ) -> Option<&'n BodyEntry> {
        let words = Word::table(code, &[], &[]);
        native.body_of(
            func,
            Lines {
                words: &words,
                code,
            },
            |_| None,
        )
    }

    /// Count `steps` of `b`'s machine code, entered at resume index
    /// `at`, as the VM does through the pair it found at the entry.
    fn counted(b: &BodyEntry, at: u32, steps: u64) {
        b.pair(at).expect("a resume point").counted(steps);
    }

    /// A function of ten `nop`s.
    fn ten_nops() -> Vec<Option<DecodedInstr>> {
        let words = vec![cig_bytecode::Instr::abc(cig_bytecode::Op::NOP, 0, 0, 0); 10];
        let (_, code) = cig_bytecode::decode_table(&words).expect("decodes");
        code
    }

    #[test]
    fn one_load_says_what_the_section_has_for_a_function() {
        // Five functions: 1 has two entries, 2 a body, 3 both, 0 and 4
        // nothing.
        let entry = |func, args: Vec<Ty>| cig_native::Entry {
            func,
            offset: 0,
            args,
            ret: Ty::Int,
        };
        let entries = vec![
            entry(1, vec![Ty::Int]),
            entry(1, vec![Ty::Float]),
            entry(3, vec![Ty::Int]),
        ];
        let row = |index| Some(Row::resuming(index, vec![0]));
        let raw = vec![None, None, row(0), row(1), None];
        let bodies = (0..5).map(|_| OnceCell::new()).collect();
        let native = Native::build(None, Vec::new(), entries, 5, raw, bodies);
        let entries: Vec<bool> = (0..6).map(|f| native.has(f).entry()).collect();
        let bodied: Vec<bool> = (0..6).map(|f| native.has(f).body()).collect();
        // The sixth is no function of the module: it has nothing.
        assert_eq!(entries, [false, true, false, true, false, false]);
        assert_eq!(bodied, [false, false, true, true, false, false]);
        assert_eq!(native.with_bodies().collect::<Vec<_>>(), [2, 3]);
        assert_eq!((native.len(), native.bodies()), (3, 2));

        // The tests' own: a body for every function, no entry.
        let every = Native::for_tests_every_pc(3);
        assert!((0..3).all(|f| every.has(f).body() && !every.has(f).entry()));
        assert_eq!(every.has(3), Has::NEITHER);

        // Not known yet is taken to have both: the exact way is gone.
        assert!(Has::UNKNOWN.entry() && Has::UNKNOWN.body());
        assert!(!Has::NEITHER.entry() && !Has::NEITHER.body());
    }

    /// The cell a function's body is found in is 128 bytes. The driver
    /// indexes the cells by that size at every switch of the frame on
    /// top, and what the compiler makes of the multiply is part of what
    /// a compiled program runs each turn: a shift. A field added to
    /// [`BodyEntry`] past its eight bytes to spare moves it: the pc of a
    /// resume point is kept with its counts for that reason ([`Pair`]), and an
    /// entry's own code beside the cells ([`Native::own`]).
    #[cfg(target_pointer_width = "64")]
    #[test]
    fn the_cell_of_a_functions_body_keeps_its_size() {
        assert_eq!(std::mem::size_of::<OnceCell<Option<BodyEntry>>>(), 128);
    }

    #[test]
    fn a_body_is_given_its_share_of_the_budget() {
        use cig_bytecode::Instr;
        // A loop over pcs 0 to 2, and an instruction after it.
        let nop = Instr::abc(Op::NOP, 0, 0, 0);
        let words = [nop, nop, Instr::asbx(Op::LOOP, 0, -3), nop];
        let (_, code) = cig_bytecode::decode_table(&words).expect("decodes");
        let budgets = [i64::MAX, 1_000, 3];
        let given = |body: &BodyEntry| budgets.map(|budget| body.given(budget));
        // A body that is asked for after the run said so is given no more than
        // it said, and neither is one that was held before.
        let native = Native::for_tests_resuming_at(3, 1, &[1]);
        native.in_slices(100);
        let body = asked(&native, 1, &code).expect("a body");
        assert_eq!(given(body), [100, 100, 3]);
        native.in_slices(7);
        assert_eq!(given(body), [7, 7, 3]);
        native.give(1, 0);
        assert_eq!(given(body), [0, 0, 0]);
        native.give(1, WHOLE);
        assert_eq!(given(body), budgets);
        assert_eq!(native.to_try(), [(1, 0)]);
        // So is one with a loop that has no way in: that one is the bytecode's
        // anyway, as the compiler promises.
        let native = Native::for_tests_resuming_at(3, 2, &[3]);
        native.in_slices(100);
        let body = asked(&native, 2, &code).expect("a body");
        assert_eq!(given(body), [100, 100, 3]);
        assert_eq!(native.to_try(), [(2, 0)]);
    }

    #[test]
    fn what_the_bodies_did_counts_a_body_that_was_asked_for_and_is_not_used() {
        // Four functions: 1 and 2 have a body, and the second resume
        // point of 2's starts no instruction; 0 and 3 have none.
        let row = |index, resumes: &[u32]| Some(Row::resuming(index, resumes.to_vec()));
        let raw = vec![None, row(0, &[0, 4]), row(1, &[0, 99]), None];
        let bodies = (0..4).map(|_| OnceCell::new()).collect();
        let native = Native::build(None, Vec::new(), Vec::new(), 4, raw, bodies);
        let code = ten_nops();
        // Nothing asked yet: nothing held, nothing refused, and two
        // bodies in the tables.
        let tables = Worked {
            bodies: 2,
            ..Worked::default()
        };
        assert_eq!(native.worked(), tables);
        // A function with no body in the tables is asked too, and is
        // not one whose body was refused.
        assert!(asked(&native, 0, &code).is_none());
        assert_eq!(native.worked(), tables);
        // One held, with the steps its machine code counted, entered
        // at each of its two resume points.
        let held = asked(&native, 1, &code).expect("a body");
        counted(held, 0, 7);
        counted(held, 1, 5);
        assert!(native.own.is_empty(), "the tests' bodies hold no code");
        // One asked for and not used. Its load was never tried: there
        // is no reason of the loader's to give.
        assert!(asked(&native, 2, &code).is_none());
        assert!(
            asked(&native, 2, &code).is_none(),
            "asked again, as each frame asks"
        );
        assert_eq!(native.unloaded(2), None);
        assert_eq!(
            native.worked(),
            Worked {
                entered: 1,
                steps: 12,
                refused: 1,
                ..tables
            }
        );
        // The held body's guesses fail at its second resume point until
        // the give-up rule closes it. The window's end starts that
        // point's own count again, and what it held stays counted.
        for _ in 0..MISS_WINDOW - 1 {
            assert!(!held.missed(1, NONE));
        }
        assert!(held.missed(1, NONE));
        assert_eq!(
            native.worked(),
            Worked {
                entered: 1,
                steps: 12,
                refused: 1,
                closed: 1,
                ..tables
            }
        );
    }

    #[test]
    fn a_body_whose_guesses_keep_failing_loses_the_resume_point_it_was_entered_at() {
        let b = entry();
        // One short of the window, a step of its own for each: nothing
        // is decided.
        for n in 0..MISS_WINDOW - 1 {
            counted(&b, 1, 1);
            assert!(!b.missed(1, NONE), "miss {n}");
        }
        assert_eq!(b.at(4), Some(1));
        // The window's last, with a step a miss: given up.
        assert_eq!(b.closed(), 0);
        counted(&b, 1, 1);
        assert!(b.missed(1, NONE));
        assert_eq!(b.at(4), None, "the resume point is one no longer");
        assert_eq!((b.at(0), b.at(7)), (Some(0), Some(2)), "the others stay");
        assert_eq!(b.closed(), 1);
    }

    #[test]
    fn a_resume_point_closed_twice_is_counted_once_and_each_point_once() {
        let b = entry();
        let close = |at: u32| {
            for _ in 0..MISS_WINDOW - 1 {
                assert!(!b.missed(at, NONE));
            }
            assert!(b.missed(at, NONE), "the window's last closes it");
        };
        close(1);
        // The body was entered there before the point closed, and its
        // guesses go on failing: the point is closed again.
        close(1);
        assert_eq!(b.closed(), 1, "one point");
        close(2);
        assert_eq!(b.closed(), 2, "and another");
        assert_eq!((b.at(0), b.at(4), b.at(7)), (Some(0), None, None));
    }

    #[test]
    fn the_fast_loops_table_has_no_instruction_at_a_resume_point_until_it_is_given_up() {
        let b = entry();
        {
            let table = b.between().expect("nothing holds it");
            let blank: Vec<usize> = (0..10)
                .filter(|pc| {
                    table.code[*pc].is_none() && table.words[*pc].opcode() == cig_bytecode::Op::WIDE
                })
                .collect();
            assert_eq!(
                blank,
                vec![0, 4, 7],
                "the loop stops before each resume point"
            );
        }
        // The resume point at pc 4 is given up: its instruction is back,
        // and the loop runs through it.
        for _ in 0..MISS_WINDOW - 1 {
            assert!(!b.missed(1, NONE));
        }
        assert!(b.missed(1, NONE));
        let table = b.between().expect("nothing holds it");
        let blank: Vec<usize> = (0..10)
            .filter(|pc| {
                table.code[*pc].is_none() && table.words[*pc].opcode() == cig_bytecode::Op::WIDE
            })
            .collect();
        assert_eq!(blank, vec![0, 7]);
        assert_eq!(table.code[4].map(|d| d.pc), Some(4));
        assert!(
            table.words[4].opcode() != cig_bytecode::Op::WIDE,
            "and its word with it"
        );
    }

    #[test]
    fn a_body_of_a_function_with_cells_stops_the_fast_loop_where_the_function_does() {
        // `R1` carries a cell: the loop runs none of the instructions that
        // name it, between a body's resume points as without a body, and
        // still none when a resume point at one of them is given up.
        let instrs = [
            Instr::abc(Op::CELLNEW, 1, 0, 0),
            Instr::abc(Op::MOV, 0, 2, 0),
            Instr::abc(Op::MOV, 0, 1, 0),
            Instr::abc(Op::NOP, 0, 0, 0),
        ];
        let (_, code) = cig_bytecode::decode_table(&instrs).expect("decodes");
        let words = Word::table(&code, &[1], &[]);
        let lines = Lines {
            words: &words,
            code: &code,
        };
        let stops = |lines: Lines<'_>| -> Vec<bool> { (0..4).map(|pc| lines.stop(pc)).collect() };
        assert_eq!(stops(lines), [true, false, true, false]);
        let b = BodyEntry::resolve(0, &[2, 3], lines).expect("a body");
        let between = |b: &BodyEntry| {
            let t = b.between().expect("nothing holds it");
            stops(Lines {
                words: &t.words,
                code: &t.code,
            })
        };
        // No instruction at a resume point: the loop stops there too, and
        // the body is entered.
        assert_eq!(between(&b), [true, false, false, false]);
        for at in 0..2 {
            for _ in 0..MISS_WINDOW - 1 {
                assert!(!b.missed(at, NONE));
            }
            assert!(b.missed(at, NONE));
        }
        assert_eq!(between(&b), [true, false, true, false]);
    }

    #[test]
    fn a_bodys_table_keeps_a_pair_of_steps_but_where_a_resume_point_stands_in_it() {
        // steps, steps, mov, steps, steps, ret: pairs at 0 and at 3.
        let steps = |n| Instr::abx(Op::STEPS, 1, n);
        let instrs = [
            steps(1),
            steps(2),
            Instr::abc(Op::MOV, 0, 1, 0),
            steps(1),
            steps(3),
            Instr::abc(Op::RET, 0, 0, 0),
        ];
        let (_, code) = cig_bytecode::decode_table(&instrs).expect("decodes");
        let words = Word::paired(&code, &[], &[]);
        let lines = Lines {
            words: &words,
            code: &code,
        };
        // What the loop does at each pc: nothing (it stops), a pair's
        // steps, one `steps`' own, or any other instruction.
        let read = |words: &[Word]| -> Vec<String> {
            words
                .iter()
                .map(|w| match w.opcode() {
                    Op::WIDE => "-".to_string(),
                    Op::NOP => format!("pair {}", Operands::pair(*w)),
                    Op::STEPS => format!("steps {}", Operands::bx(*w)),
                    _ => ".".to_string(),
                })
                .collect()
        };
        let table = |pcs: &[u32]| {
            let b = BodyEntry::resolve(0, pcs, lines).expect("a body");
            let words = read(&b.between().expect("nothing holds it").words);
            (b, words)
        };
        assert_eq!(
            read(&words),
            ["pair 3", "steps 2", ".", "pair 4", "steps 3", "."]
        );
        for (pcs, want) in [
            (
                vec![2],
                ["pair 3", "steps 2", "-", "pair 4", "steps 3", "."],
            ),
            (vec![0], ["-", "steps 2", ".", "pair 4", "steps 3", "."]),
            (vec![1], ["steps 1", "-", ".", "pair 4", "steps 3", "."]),
            (vec![3, 4], ["pair 3", "steps 2", ".", "-", "-", "."]),
        ] {
            assert_eq!(table(&pcs).1, want, "{pcs:?}");
        }
        // A point given up has its instruction back, and not a pair that
        // would go past the point after it, which stands.
        let (b, _) = table(&[3, 4]);
        for _ in 0..MISS_WINDOW - 1 {
            assert!(!b.missed(0, NONE));
        }
        assert!(b.missed(0, NONE));
        let words = read(&b.between().expect("nothing holds it").words);
        assert_eq!(words, ["pair 3", "steps 2", ".", "steps 1", "-", "."]);
    }

    #[test]
    fn a_body_whose_resume_point_starts_no_instruction_is_not_one() {
        // The second word of a two-word instruction, and a pc past the
        // function.
        let mut code = ten_nops();
        code[3] = None;
        assert!(resolved(&[0, 3], &code).is_none());
        assert!(resolved(&[10], &code).is_none());
        assert!(resolved(&[0, 4], &code).is_some());
    }

    #[test]
    fn a_body_whose_guesses_fail_now_and_then_is_kept() {
        let b = entry();
        // A miss every STEPS_A_MISS steps of its own, for ten windows:
        // never given up, and the count starts again each time.
        for n in 0..u64::from(MISS_WINDOW) * 10 {
            counted(&b, 2, STEPS_A_MISS);
            assert!(!b.missed(2, NONE), "miss {n}");
        }
        assert_eq!(b.at(7), Some(2));
        // Then one a step: the next full window gives it up.
        let mut gave_up = false;
        for _ in 0..MISS_WINDOW * 2 {
            counted(&b, 2, 1);
            if b.missed(2, NONE) {
                gave_up = true;
                break;
            }
        }
        assert!(gave_up);
        assert_eq!(b.at(7), None);
    }

    #[test]
    fn a_bodys_failures_are_set_against_its_own_steps_not_the_runs() {
        // A body entered now and then by a program that does other
        // work: two steps of its own and a failed guess at each entry,
        // whatever the rest of the run counts meanwhile. Its own rate is
        // one failure in two steps, and the first window gives it up.
        let b = entry();
        for n in 0..MISS_WINDOW - 1 {
            counted(&b, 0, 2);
            assert!(!b.missed(0, NONE), "miss {n}");
        }
        counted(&b, 0, 2);
        assert!(b.missed(0, NONE), "the window's last");
        assert_eq!(b.at(0), None);
        // A window starts from nothing: the steps of the one before it
        // are not carried over to excuse the next.
        let b = entry();
        counted(&b, 1, u64::from(MISS_WINDOW) * STEPS_A_MISS);
        for _ in 0..MISS_WINDOW {
            assert!(!b.missed(1, NONE), "a window with enough work of its own");
        }
        let mut gave_up = false;
        for _ in 0..MISS_WINDOW {
            gave_up = b.missed(1, NONE);
        }
        assert!(gave_up, "and the next, with none");
        assert_eq!(b.at(4), None);
    }

    /// The give-up rule as it was while a body had one pair of counts,
    /// with its window and its weight written out: what a resume
    /// point's own pair is held against.
    #[derive(Default)]
    struct OnePair {
        misses: u32,
        own: u64,
    }

    impl OnePair {
        fn counted(&mut self, steps: u64) {
            self.own = self.own.saturating_add(steps);
        }

        /// A failed guess: `true` when it is the 64th since the last
        /// look and found fewer than 1,024 steps.
        fn missed(&mut self) -> bool {
            self.misses += 1;
            if self.misses < 64 {
                return false;
            }
            self.misses = 0;
            std::mem::take(&mut self.own) < 1024
        }
    }

    /// xorshift64*, for histories that are the same in every run.
    struct Dice(u64);

    impl Dice {
        fn below(&mut self, n: u64) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) % n.max(1)
        }
    }

    /// A history of `events` at the resume points of `b`, each held
    /// against a [`OnePair`] of its own: steps counted (about `mean` a
    /// failure) or a failed guess, at a point the dice pick. Every
    /// answer of [`BodyEntry::missed`] must be that point's old rule's.
    /// Returns how many looks kept their point and how many closed it.
    fn held_against_one_pair_a_point(
        b: &BodyEntry,
        pcs: &[u32],
        dice: &mut Dice,
        mean: u64,
        events: usize,
    ) -> (u32, u32) {
        let mut old: Vec<OnePair> = pcs.iter().map(|_| OnePair::default()).collect();
        let mut failures = vec![0u32; pcs.len()];
        let (mut kept, mut closed) = (0, 0);
        for event in 0..events {
            let at = dice.below(pcs.len() as u64) as usize;
            if dice.below(2) == 0 {
                let steps = dice.below(mean * 2 + 1);
                old[at].counted(steps);
                counted(b, at as u32, steps);
                continue;
            }
            failures[at] += 1;
            let want = old[at].missed();
            let got = b.missed(at as u32, NONE);
            assert_eq!(
                got, want,
                "event {event}: failure {} at point {at}",
                failures[at]
            );
            if failures[at] % 64 == 0 {
                match want {
                    true => closed += 1,
                    false => kept += 1,
                }
            }
            if want {
                assert_eq!(b.at(pcs[at] as usize), None, "event {event}: closed");
            }
        }
        (kept, closed)
    }

    #[test]
    fn a_body_with_one_resume_point_is_given_up_as_it_was_with_one_pair_a_body() {
        // One point, so one pair: the rule of a body with one resume
        // point is the rule it had, at the same failure of every
        // history. A mean of 16 steps a failure puts a look on either
        // side of the line.
        let mut dice = Dice(0x9E37_79B9_7F4A_7C15);
        let (mut kept, mut closed) = (0, 0);
        for history in 0..240u64 {
            let mean = [0, 3, 12, 15, 16, 16, 17, 20, 40, 400][(history % 10) as usize];
            let b = resolved(&[4], &ten_nops()).expect("a body");
            let (k, c) = held_against_one_pair_a_point(&b, &[4], &mut dice, mean, 2_000);
            kept += k;
            closed += c;
        }
        assert!(kept > 500 && closed > 500, "{kept} kept, {closed} closed");
    }

    #[test]
    fn each_resume_point_is_given_up_as_a_body_of_its_own_would_be() {
        // Three points, their steps and failures mixed in one history:
        // each is judged as the old rule would judge a body that had
        // that point alone. Steps counted at one never reach another's
        // look, and a look at one clears no other's counts.
        let mut dice = Dice(0xD1B5_4A32_D192_ED03);
        let (mut kept, mut closed) = (0, 0);
        for history in 0..240u64 {
            let mean = [0, 3, 12, 15, 16, 16, 17, 20, 40, 400][(history % 10) as usize];
            let b = entry();
            let (k, c) = held_against_one_pair_a_point(&b, &[0, 4, 7], &mut dice, mean, 6_000);
            kept += k;
            closed += c;
        }
        assert!(kept > 500 && closed > 500, "{kept} kept, {closed} closed");
    }

    #[test]
    fn of_two_resume_points_the_one_that_fails_is_closed_and_the_one_that_pays_is_kept() {
        // A way in that fails at every entry and counts no step, beside
        // a loop of the same body that counts 17 steps an entry and
        // fails one guess an entry: in either order in the body's table,
        // and with a third point between or beside them.
        let pcs = [0u32, 4, 7];
        for (failing, paying) in [(0u32, 1u32), (1, 0), (0, 2), (2, 0), (1, 2), (2, 1)] {
            let b = entry();
            let mut closed_at = None;
            for entry in 1..=MISS_WINDOW * 4 {
                // The loop is entered, counts and fails a guess.
                counted(&b, paying, 17);
                assert!(!b.missed(paying, NONE), "{paying}: the loop, entry {entry}");
                // The failing way in is entered until it is closed.
                if closed_at.is_none() && b.missed(failing, NONE) {
                    closed_at = Some(entry);
                }
            }
            assert_eq!(closed_at, Some(MISS_WINDOW), "{failing} beside {paying}");
            for (at, pc) in pcs.iter().enumerate() {
                let open = at as u32 != failing;
                assert_eq!(b.at(*pc as usize).is_some(), open, "point {at}");
            }
            assert_eq!(b.closed_pcs(), [pcs[failing as usize]]);
            assert_eq!(b.closed(), 1);
        }
    }

    #[test]
    fn steps_counted_at_one_resume_point_never_pay_for_anothers_failures() {
        let b = entry();
        // Point 0 counts more than any window asks for, and fails
        // nothing. Point 2 fails 63 times on 1,024 steps of its own.
        counted(&b, 0, 1 << 40);
        counted(&b, 2, 1024);
        for n in 1..MISS_WINDOW {
            assert!(!b.missed(2, NONE), "failure {n} at point 2");
        }
        // Point 1 counts nothing: its 64th failure closes it, whatever
        // the others counted.
        for n in 1..MISS_WINDOW {
            assert!(!b.missed(1, NONE), "failure {n} at point 1");
        }
        assert!(b.missed(1, NONE), "the look finds no step of point 1's");
        assert_eq!((b.at(0), b.at(4), b.at(7)), (Some(0), None, Some(2)));
        // That look took nothing from its neighbors: point 2 is entered
        // again, its 64th failure finds its own 1,024 steps, and it is
        // kept. Its next window has none, and closes it.
        assert!(!b.missed(2, NONE), "the look finds point 2's own steps");
        assert_eq!(b.at(7), Some(2));
        for n in 1..MISS_WINDOW {
            assert!(!b.missed(2, NONE), "failure {n} of point 2's second window");
        }
        assert!(b.missed(2, NONE), "a window with no step of its own");
        // Point 0 still has all it counted: a window of its failures is
        // kept on them, and the one after has nothing.
        for n in 1..=MISS_WINDOW {
            assert!(!b.missed(0, NONE), "failure {n} at point 0");
        }
        assert_eq!(b.at(0), Some(0));
        for n in 1..MISS_WINDOW {
            assert!(!b.missed(0, NONE), "failure {n} of point 0's second window");
        }
        assert!(b.missed(0, NONE));
        assert_eq!(b.closed_pcs(), [0, 4, 7]);
    }

    #[test]
    fn an_index_with_no_resume_point_has_no_counts_and_closes_nothing() {
        // Three points: index 3 is none of them. No driver enters a body
        // there; asked all the same, it has no pair, a failure counted
        // at it is no look, and every point stands.
        let b = entry();
        assert!(b.pair(2).is_some() && b.pair(3).is_none());
        assert!(b.pair(u32::MAX).is_none());
        for n in 1..=MISS_WINDOW * 3 {
            assert!(!b.missed(3, NONE), "failure {n}");
        }
        assert_eq!((b.at(0), b.at(4), b.at(7)), (Some(0), Some(1), Some(2)));
        assert_eq!(b.closed(), 0);
        // And it took no failure from a point's own window.
        for n in 1..MISS_WINDOW {
            assert!(!b.missed(2, NONE), "failure {n} at point 2");
        }
        assert!(b.missed(2, NONE), "point 2's own 64th");
    }

    #[test]
    fn the_look_is_at_the_64th_failure_of_a_resume_point_and_not_one_sooner_or_later() {
        // No step: 63 failures decide nothing, and the 64th closes.
        let b = entry();
        for n in 1..=63 {
            assert!(!b.missed(1, NONE), "failure {n}");
        }
        assert_eq!(b.at(4), Some(1), "63 failures");
        assert!(b.missed(1, NONE), "the 64th is the look");
        assert_eq!(b.at(4), None);

        // The failures are the point's own: 63 at one point and 63 at
        // another are no look, at either.
        let b = entry();
        for n in 1..=63 {
            assert!(!b.missed(0, NONE) && !b.missed(2, NONE), "failure {n}");
        }
        assert_eq!((b.at(0), b.at(7)), (Some(0), Some(2)));
        assert!(b.missed(2, NONE) && b.missed(0, NONE), "each one's 64th");

        // 1,024 steps keep the point at the 64th, and 1,023 do not.
        // Kept, the 65th failure is the first of a new window, which
        // has neither a failure nor a step of the one before: steps that
        // come after the look are the new window's, and the next look
        // is at the 128th.
        let b = entry();
        counted(&b, 1, 1023);
        for n in 1..=63 {
            assert!(!b.missed(1, NONE), "failure {n}");
        }
        assert!(b.missed(1, NONE), "1,023 steps at the 64th");
        let b = entry();
        counted(&b, 1, 1024);
        for n in 1..=64 {
            assert!(!b.missed(1, NONE), "failure {n}");
        }
        counted(&b, 1, 1023);
        for n in 65..=127 {
            assert!(!b.missed(1, NONE), "failure {n}");
        }
        assert_eq!(b.at(4), Some(1), "127 failures");
        assert!(
            b.missed(1, NONE),
            "the 128th, on the 1,023 steps since the 64th"
        );
    }

    #[test]
    fn the_marks_of_a_run_name_the_pc_of_each_closed_point_and_of_each_leave() {
        // One body, for function 1, with resume points at pcs 0, 4 and
        // 7, in a program whose bodies are given up.
        let native = Native::for_tests_resuming_at(3, 1, &[0, 4, 7]);
        let functions = Functions::of([0; 3]);
        let code = ten_nops();
        let body = asked(&native, 1, &code).expect("a body");
        let mut ctx = Context::new(0, 0);
        let mut leave = |at: u32, pc: u32| {
            ctx.flags |= Context::LEFT_ON_A_GUESS;
            IMPATIENT.with(|c| c.set(true));
            let closed = native.left(&functions, (1, body, at), (1, pc), (1, 0), &mut ctx);
            IMPATIENT.with(|c| c.set(false));
            assert_eq!(
                ctx.flags & Context::LEFT_ON_A_GUESS,
                0,
                "the mark is cleared"
            );
            closed
        };
        // Entered at pc 7, the body leaves at pc 9, 64 times with no
        // step of its own; entered at pc 0 it counts 17 steps before
        // each of 70 leaves at pc 2.
        for n in 1..=64 {
            assert_eq!(
                leave(2, 9),
                n == 64,
                "leave {n} of the body entered at pc 7"
            );
        }
        for n in 1..=70 {
            counted(body, 0, 17);
            assert!(!leave(0, 2), "leave {n} of the body entered at pc 0");
        }
        // The closed point is named by its own pc, and a leave by the pc
        // the body stopped at.
        assert_eq!(
            native.marks(),
            [Marks {
                func: 1,
                closed: vec![7],
                left: vec![(2, 70), (9, 64)],
            }]
        );
        assert_eq!(native.worked().closed, 1);
        // And function by function, for `cig run --explain-tiers`: the
        // steps are all the points counted, whatever looks there were (the
        // point entered at pc 0 had one after 64 leaves), and so are the
        // leaves.
        assert_eq!(
            native.did(),
            [Did {
                func: 1,
                body: Some(Body::Held {
                    steps: 70 * 17,
                    points: 3,
                    closed: 1,
                    leaves: 134,
                    left_at: 2,
                }),
                entries: 0,
            }]
        );
    }

    #[test]
    fn what_the_native_code_did_says_a_body_nobody_came_to_and_one_that_is_not_used() {
        // A body for function 1 of three: no frame of it has come.
        let native = Native::for_tests_resuming_at(3, 1, &[0, 4]);
        let waiting = [Did {
            func: 1,
            body: Some(Body::NotCome),
            entries: 0,
        }];
        assert_eq!(native.did(), waiting);
        // A function with no body is asked and is none of them.
        let code = ten_nops();
        assert!(asked(&native, 0, &code).is_none());
        assert_eq!(native.did(), waiting);
        // Held, with nothing counted yet.
        asked(&native, 1, &code).expect("a body");
        assert_eq!(
            native.did(),
            [Did {
                func: 1,
                body: Some(Body::Held {
                    steps: 0,
                    points: 2,
                    closed: 0,
                    leaves: 0,
                    left_at: 0,
                }),
                entries: 0,
            }]
        );
        // A body whose resume point starts no instruction is not used,
        // and no loader said why.
        let misplaced = Native::for_tests_resuming_at(3, 2, &[99]);
        assert!(asked(&misplaced, 2, &code).is_none());
        assert_eq!(
            misplaced.did(),
            [Did {
                func: 2,
                body: Some(Body::Unused(None)),
                entries: 0,
            }]
        );
        // A program with native code and no body has nothing to say.
        assert_eq!(Native::for_tests_resuming_at(3, 1, &[]).did().len(), 1);
    }

    const SIZE: usize = 64 << 20;

    /// `has_room(calls)` from `frames` frames further down the stack,
    /// each holding a page.
    fn from_deeper(frames: usize, calls: usize) -> bool {
        let page = [0u8; 4096];
        if frames == 0 {
            return has_room(calls);
        }
        let room = from_deeper(frames - 1, calls);
        std::hint::black_box(&page);
        room
    }

    #[test]
    fn native_code_is_entered_only_where_the_stack_is_known_to_have_room() {
        // A thread that never said where its stack starts has none.
        std::thread::spawn(|| assert!(!has_room(0))).join().unwrap();
        std::thread::Builder::new()
            .stack_size(SIZE)
            .spawn(|| {
                stack_starts_here(SIZE);
                // The deepest recursion the depth limit allows, with the
                // spare, is a quarter of this stack.
                assert!(has_room(0) && has_room(4000));
                // More calls than the whole stack holds, with or without
                // the spare.
                assert!(!has_room(SIZE / MAX_FRAME));
                assert!(!has_room(SIZE / MAX_FRAME - 200));
                assert!(!has_room(usize::MAX));
                // Calls that, with the spare, need all but a mebibyte of
                // the stack: they fit from here, and not from 4 MiB
                // further down.
                let most = (SIZE - (2 << 20)) / MAX_FRAME;
                assert!(has_room(most));
                assert!(!from_deeper(1024, most));
                assert!(from_deeper(1024, 4000));
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn a_slot_is_its_values_bits_and_only_of_its_own_type() {
        let cases = [
            (Ty::Int, Value::Int(-2)),
            (Ty::Int, Value::Int(i64::MIN)),
            (Ty::Float, Value::float(-0.0)),
            (Ty::Float, Value::float(f64::INFINITY)),
            (Ty::Bool, Value::bool(true)),
            (Ty::Bool, Value::bool(false)),
            (Ty::Null, Value::Null),
        ];
        for (ty, v) in &cases {
            let s = slot(*ty, v).expect("of its type");
            assert!(value(*ty, s).equals(v), "{ty:?}");
            // And of no other type.
            for other in [Ty::Null, Ty::Bool, Ty::Int, Ty::Float] {
                assert_eq!(
                    slot(other, v).is_some(),
                    other == *ty,
                    "{ty:?} as {other:?}"
                );
            }
        }
        assert_eq!(slot(Ty::Float, &Value::float(-0.0)), Some(1 << 63));
        assert!(
            matches!(value(Ty::Float, f64::NAN.to_bits()), Value::Float(f) if f.get().is_nan())
        );
        assert!(slot(Ty::Int, &Value::str("7")).is_none());
        // Every operator a site can name is one of cig's.
        for o in 0..=255u8 {
            let named = matches!(o, 0..=4 | 7..=10);
            assert_eq!(bin_op(o).is_some(), named, "{o}");
        }
    }

    /// A cell of an entry's own code is filled once, by the load of the
    /// function it is for. One that was filled before the function asks
    /// is not that load's: the function is left with no body, with the
    /// reason kept as damage, the code that was there is not entered for
    /// it, and the functions beside it load as they would.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn a_cell_that_was_filled_before_leaves_its_function_with_no_body() {
        use crate::native::tests::cached::{install, lazy, Home};
        use crate::native::Unused;
        let _home = Home::new();
        let module = [7u8; 32];
        install(module, &[1, 2, 3]);
        let arity = |i: u32| (i <= 3).then_some(0usize);
        let native = Native::lazy(lazy(&module, arity), 4);
        let code = ten_nops();

        // The cell of the second body (function 2), filled by hand with
        // that body's own code, before the function asks for it.
        let early = native
            .lazy
            .as_ref()
            .expect("an entry")
            .load(1, 2)
            .unwrap_or_else(|e| panic!("the body loads: {e}"));
        assert!(native.own[1].set(early).is_ok(), "the cell was empty");

        assert!(asked(&native, 2, &code).is_none(), "a body was held");
        assert_eq!(
            native.unloaded(2),
            Some(Unused::Damaged(
                "body 1 has no place of its own, or was loaded before".to_string()
            ))
        );
        // Asked again, it is not loaded again.
        assert!(asked(&native, 2, &code).is_none());
        // Its neighbors are held, each in a cell of its own.
        assert!(asked(&native, 1, &code).is_some());
        assert!(asked(&native, 3, &code).is_some());
        assert!(native.unloaded(1).is_none() && native.unloaded(3).is_none());
        let worked = native.worked();
        assert_eq!((worked.entered, worked.refused), (2, 1));
    }
}
