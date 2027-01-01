// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! A builtin calls a function of the script's for one item after another (decision 0047).
//!
//! `xs.map(f)`, a sort key and the like: a [`Walk`] says where the items come from and what
//! becomes of what the function gives, and [`walk`] makes the calls. A call here is a call as
//! any other: the depth is counted (`E506`), the function starts on registers of its own, null
//! past its arguments, in a frame with nothing open, and whatever stops it leaves the
//! interpreter's counts what they were.
//!
//! What a call needs is made once for all of them, as far as that goes. There are three ways,
//! and the calls of one walk may go from one to another:
//!
//! - **On the fast loop alone** ([`Again::on_the_loop`]), where the function has no body and no
//!   cell: one window of registers and one frame serve every call, and a machine is not even
//!   made. The loop runs the function from its first instruction, and where it comes back at
//!   a `ret`, that is the end of the call.
//! - **In the function's body** ([`Machine::lends`]), where it has one that can be called: one
//!   context and one host serve every call. The body is lent the arguments and gives back the
//!   result, as machine code calls it, and nothing else runs in between.
//! - **On a machine of the VM** ([`Machine::turns`]) for all the rest: a function that calls
//!   others itself, an error, a burn, a cell, a body that leaves. A call that began in one of
//!   the other ways goes on here where it stands.
//!
//! Native code may come while a call runs. So behind each one it is asked whether what the
//! next is made with is still what the program has.
//!
//! **A body may have the whole of it in place** ([`cig_native::Placed`]): the walk over the
//! list, and the function where the call of it was. Then nothing here runs, unless the body
//! stops inside that function. The function goes on in a frame then that has [`TO_WALK`], and
//! what it gives comes to [`Machine::walks_on`], which has the builtin do the rest.

use super::feedback;
#[cfg(test)]
use super::native;
use super::native::{has_body_room, Has};
use super::{
    broken, captures_of, fast_run, frame_r0, held_for_a_frame, overwrite, release, Bodied,
    BodyHost, Capture, CompiledFn, Entry, Fault, Left, Lent, Machine, OnTop, Plain, Program, Proto,
    Tier, Window, NOTHING_LENT, REG_WINDOW,
};
use crate::diagnostics::Diagnostic;
use crate::held::{is_a_number, New};
use crate::interp::Interp;
use crate::syntax::span::Span;
use crate::value::{AList, Function, List, Value};
use cig_bytecode::{DecodedInstr, Op};
use cig_native::frames::{Frame, HERE, NO_UPVALUES};
use cig_native::{block, layout, Context as NativeCtx, Host, InTurn, Stop as NativeStop};
use std::rc::Rc;

// ----- what is walked, and what comes of it ----------------------------------------------

/// What a builtin does with a list and a function: it calls the function for one item after
/// another.
pub(crate) struct Walk<'a> {
    items: Items<'a>,
    makes: Makes,
    /// What the next call is given, in the first places, or the last one was, as far as it
    /// has not taken it. Null behind that.
    args: Lent,
    /// How many of them there are.
    gives: usize,
    /// The item is asked for when the call is over.
    keeps: bool,
}

/// Where the items come from.
pub(crate) enum Items<'a> {
    /// A copy of the list: the function may write to it, and sees none of that here.
    Copied(std::vec::IntoIter<Value>),
    /// The same of a list of numbers, which lie in the copy as they did there, and the place of
    /// the next.
    Numbers(List, usize),
    /// A copy that is needed after the calls too.
    Kept(std::slice::Iter<'a, Value>),
}

impl Items<'_> {
    #[inline(always)]
    fn next(&mut self) -> Option<Value> {
        match self {
            Items::Copied(items) => items.next(),
            Items::Kept(items) => items.next().cloned(),
            Items::Numbers(items, at) => {
                let item = items.item(*at)?;
                *at += 1;
                Some(item)
            }
        }
    }

    /// A copy of all items of `list`.
    #[inline(always)]
    pub(crate) fn of(list: &List) -> Items<'static> {
        match list.plain() {
            Some(all) => Items::Copied(Vec::from(&all[..]).into_iter()),
            None => Items::Numbers(list.part(0..list.len()), 0),
        }
    }
}

/// What becomes of what the function gives.
pub(crate) enum Makes {
    /// Nothing: `each`.
    Nothing,
    /// A list of it all: `map`.
    All(Made),
    /// All of it, for a while: the keys of `sort_by`.
    Keys(Vec<Value>),
    /// A list of the items for which it is true: `filter`.
    Those(Made),
    /// The first item for which it is so, and no call after that one: `find`, `any`, `all`.
    First(bool, Option<Value>),
    /// The next call is given it, in front of the item: `reduce`.
    One(Value),
}

impl Makes {
    /// A list of what `many` calls give.
    pub(crate) fn all(many: usize) -> Makes {
        Makes::All(Made::Empty(many))
    }
}

/// A list that a walk makes, one item after the other. The first one says how they lie.
pub(crate) enum Made {
    /// Nothing is in it yet, and there is to be room for so many.
    Empty(usize),
    /// Values. The first one was no number, so none is asked what it is.
    Values(New<AList>),
    /// One that is asked each time how its items lie. They are numbers that lie as such, or were
    /// until something else came, or machine code began the list.
    Asked(List),
}

impl Made {
    /// `v` behind the others.
    #[inline(always)]
    fn takes(&mut self, v: Value) {
        match self {
            Made::Values(all) => all.push(v),
            Made::Asked(all) => {
                if let Err(v) = all.push_item(v) {
                    all.borrow_mut().push(v);
                }
            }
            Made::Empty(room) => *self = Made::begins_with(v, *room),
        }
    }

    #[inline(never)]
    fn begins_with(first: Value, room: usize) -> Made {
        if !is_a_number(&first) {
            let mut all = New::<AList>::with_room(room);
            all.push(first);
            return Made::Values(all);
        }
        if room > 0 {
            return Made::Asked(List::that_begins_with(first, room));
        }
        // It gets the room that any list gets with its first item.
        let mut all = Made::Asked(crate::value::new_list(0));
        all.takes(first);
        all
    }
}

impl From<Made> for List {
    fn from(made: Made) -> List {
        match made {
            Made::Empty(_) => crate::value::new_list(0),
            Made::Values(all) => all.into(),
            Made::Asked(all) => all,
        }
    }
}

impl<'a> Walk<'a> {
    pub(crate) fn new(items: Items<'a>, makes: Makes) -> Walk<'a> {
        Walk {
            args: NOTHING_LENT,
            gives: if matches!(makes, Makes::One(_)) { 2 } else { 1 },
            keeps: matches!(makes, Makes::Those(_) | Makes::First(..)),
            items,
            makes,
        }
    }

    /// What came of it, when the calls are over. (Folded in where it's called. To hand this over as a
    /// whole costs more than the call of a short function: its parts were written a moment ago, one by
    /// one, and the processor waits for that.)
    #[inline(always)]
    pub(crate) fn made(self) -> Makes {
        self.makes
    }

    /// How many arguments a call is given.
    pub(crate) fn gives(&self) -> usize {
        self.gives
    }

    /// How many calls there may be after the next one.
    fn len(&self) -> usize {
        match &self.items {
            Items::Copied(items) => items.len(),
            Items::Kept(items) => items.len(),
            Items::Numbers(items, at) => items.len() - at,
        }
    }

    /// The arguments of the call that is about to be made.
    pub(crate) fn args(&self) -> &[Value] {
        self.args.get(..self.gives).unwrap_or(&self.args)
    }

    /// Have the arguments of the next call. `false` where there is no item left.
    #[inline(always)]
    pub(crate) fn next(&mut self) -> bool {
        let Some(item) = self.items.next() else {
            return false;
        };
        let [first, second, ..] = &mut self.args;
        match &mut self.makes {
            Makes::One(so_far) => {
                overwrite(first, std::mem::replace(so_far, Value::Null));
                overwrite(second, item);
            }
            _ => overwrite(first, item),
        }
        true
    }

    /// The arguments go to the registers of the call, which are null behind them. The item
    /// stays here as well where it is asked for when the call is over.
    #[inline(always)]
    pub(crate) fn hands_over(&mut self, regs: &mut [Value]) {
        let [first, second, ..] = &mut self.args;
        let its = match self.keeps {
            true => first.clone(),
            false => std::mem::replace(first, Value::Null),
        };
        let second = std::mem::replace(second, Value::Null);
        call_with(regs, its, (self.gives == 2).then_some(second));
    }

    /// [`Walk::next`] and [`Walk::hands_over`] in one, for a call that is made at once.
    #[inline(always)]
    fn next_on(&mut self, regs: &mut [Value]) -> bool {
        let Some(item) = self.items.next() else {
            return false;
        };
        if self.keeps {
            let [first, ..] = &mut self.args;
            overwrite(first, item.clone());
        }
        match &mut self.makes {
            Makes::One(so_far) => {
                call_with(regs, std::mem::replace(so_far, Value::Null), Some(item));
            }
            _ => call_with(regs, item, None),
        }
        true
    }

    /// The first call was made elsewhere, for `item`, and it gave `v`.
    fn began_with(&mut self, item: Value, v: Value) {
        let [first, ..] = &mut self.args;
        overwrite(first, item);
        self.gave(v);
    }

    /// The loan is over, though the call isn't.
    fn lent_no_more(&mut self) {
        for arg in self.args.iter_mut().skip(usize::from(self.keeps)) {
            overwrite(arg, Value::Null);
        }
    }

    /// The call is over, and the function gave `v`. `false` where that says that no other
    /// call is to be made.
    #[inline(always)]
    pub(crate) fn gave(&mut self, v: Value) -> bool {
        let [first, second, ..] = &mut self.args;
        let item = std::mem::replace(first, Value::Null);
        match &mut self.makes {
            Makes::All(out) => {
                release(item);
                out.takes(v);
            }
            Makes::Keys(out) => {
                release(item);
                out.push(v);
            }
            Makes::Those(out) => {
                match v.truthy() {
                    true => out.takes(item),
                    false => release(item),
                }
                release(v);
            }
            Makes::First(is, found) => {
                let ends = v.truthy() == *is;
                release(v);
                if ends {
                    *found = Some(item);
                    return false;
                }
                release(item);
            }
            Makes::One(so_far) => {
                release(item);
                overwrite(second, Value::Null);
                overwrite(so_far, v);
            }
            Makes::Nothing => {
                release(item);
                release(v);
            }
        }
        true
    }
}

/// The registers of a function that is called: its one or two arguments, and null behind
/// them.
#[inline(always)]
fn call_with(regs: &mut [Value], first: Value, second: Option<Value>) {
    let mut regs = regs.iter_mut();
    if let Some(reg) = regs.next() {
        overwrite(reg, first);
    }
    if let Some(second) = second {
        if let Some(reg) = regs.next() {
            overwrite(reg, second);
        }
    }
    for reg in regs {
        overwrite(reg, Value::Null);
    }
}

// ----- the calls -------------------------------------------------------------------------

/// Windows of registers for calls on the fast loop alone, all null while nobody has them: one
/// for each walk that is inside another.
#[derive(Default)]
pub(crate) struct Windows {
    kept: Vec<Box<Window>>,
    out: usize,
}

#[cfg(test)]
thread_local! {
    /// How many calls went each way: on the fast loop alone, in a body, on a machine.
    pub(super) static WAYS: std::cell::Cell<[u64; 3]> = const { std::cell::Cell::new([0; 3]) };
    /// How often the program had another build behind a call in a body than in front of it.
    pub(super) static ANOTHER: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
thread_local! {
    /// How many walks that a body had in place the builtin went on with.
    pub(super) static WALKED_ON: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// A call goes that `way`.
#[cfg(test)]
fn goes(way: usize) {
    super::AGAIN.with(|n| n.set(n.get() + 1));
    WAYS.with(|ways| {
        let mut all = ways.get();
        all[way] += 1;
        ways.set(all);
    });
}

/// So many walks inside one another have a window each. Those further inside are on machines,
/// which take no more registers than the function has: a script may nest thousands.
const DEEP: usize = 4;

impl Windows {
    fn take(&mut self) -> Option<Box<Window>> {
        if self.out >= DEEP {
            return None;
        }
        let window = match self.kept.pop() {
            Some(window) => window,
            None => vec![Value::Null; REG_WINDOW].try_into().ok()?,
        };
        self.out += 1;
        Some(window)
    }

    #[cfg(test)]
    pub(super) fn are_back_and_null(&self) -> bool {
        let null = |window: &Window| window.iter().all(Value::is_null);
        self.out == 0 && self.kept.iter().all(|window| null(window))
    }

    /// `window` is given back, all null but for its first `used` registers.
    fn put(&mut self, mut window: Box<Window>, used: usize) {
        for reg in window.iter_mut().take(used) {
            overwrite(reg, Value::Null);
        }
        self.out = self.out.saturating_sub(1);
        self.kept.push(window);
    }
}

/// A function that comes to an instruction that isn't the fast loop's gets a mark so high, and
/// one less for each call that is. From [`STRAYS`] on the loop isn't tried any more: it's three
/// calls in a row. (The first time at a method the VM looks which one it is, off the loop.)
const A_STRAY: u32 = 16;
pub(super) const STRAYS: u32 = 3 * A_STRAY;

/// From how many calls on the fast loop's registers are laid out once for
/// all of them on a machine ([`Machine::make_window`]). Fewer do not earn back the filling
/// of [`REG_WINDOW`] registers.
const WINDOW_CALLS: usize = 16;

/// A compiled function that a builtin calls for one item after another.
#[derive(Clone, Copy)]
pub(super) struct Again<'f> {
    program: &'f Rc<Program>,
    index: usize,
    proto: &'f Proto,
    /// The function value, when it captured something.
    closure: Option<&'f Rc<Function>>,
}

/// How the calls went in one of the ways.
enum Went {
    /// All there are to make are made.
    All,
    /// The next one is made in another way, or in the same one with what the program has now.
    Elsewhere,
}

/// What came of the calls that a body was lent the arguments of ([`Machine::lends`]).
pub(super) enum Lends {
    /// All there are to make are made.
    All,
    /// The last call has begun, and the frame on top stands where the driver goes on with it.
    Begun(Result<Option<usize>, Fault>),
    /// The next call is made in another way: there is no body that can be called.
    Not,
}

/// A call that the fast loop began and doesn't end.
struct Begun {
    regs: Box<Window>,
    /// The loops it is in there.
    nest: u32,
    /// Where it stands: at an instruction that isn't the loop's to run, or at the one that
    /// raised an error.
    pc: usize,
    raised: Option<Fault>,
}

/// Call the compiled function `f` for the items of `walk`, which has the arguments of the first
/// call: as many as the function takes. It is read, verified and loaded here, or `E1050`.
pub(crate) fn walk(
    interp: &mut Interp,
    (f, cf): (&Rc<Function>, &CompiledFn),
    walk: &mut Walk<'_>,
    span: Span,
) -> Result<(), Diagnostic> {
    let (program, index) = (&cf.program, cf.index());
    program.ready(index, span)?;
    let proto = program.funcs.get(index);
    let proto = proto.ok_or_else(|| broken("no such function", span))?;
    let closure = held_for_a_frame(f, cf);
    let of = Again {
        program,
        index,
        proto,
        closure: closure.as_ref(),
    };
    interp.enter_call(span)?;
    let went = of.calls(interp, walk);
    interp.leave_call();
    went.map_err(|e| *e)
}

impl Again<'_> {
    fn calls(self, interp: &mut Interp, walk: &mut Walk<'_>) -> Result<(), Fault> {
        loop {
            let mut begun = None;
            if self.is_the_loops(interp, walk) {
                if let Some(regs) = interp.vm_windows.take() {
                    begun = match self.on_the_loop(interp, regs, walk) {
                        Ok(Went::All) => return Ok(()),
                        Ok(Went::Elsewhere) => continue,
                        Err(begun) => Some(begun),
                    };
                }
            }
            let went = match self.program.has_bodies.get() {
                true => self.on_a_machine::<Bodied>(interp, walk, begun)?,
                false => self.on_a_machine::<Plain>(interp, walk, begun)?,
            };
            if let Went::All = went {
                return Ok(());
            }
        }
    }

    /// How many calls the bytecode makes until a sample falls in the function: one that counts
    /// no step, in a run that takes samples of its program. One at the least.
    #[inline(always)]
    fn calls_to_a_sample(&self, interp: &Interp) -> u32 {
        if !self.proto.uncounted {
            return u32::MAX;
        }
        let quantum = interp.samples_of(Rc::as_ptr(self.program) as usize);
        let quantum = quantum.map_or(u32::MAX, |n| u32::try_from(n).unwrap_or(u32::MAX));
        let since = self.proto.since_sampled.get();
        quantum.saturating_sub(since).max(1)
    }

    /// The bytecode made `many` calls more.
    fn count(&self, many: u32) {
        for calls in [&self.proto.called_back, &self.proto.since_sampled] {
            calls.set(calls.get().saturating_add(many));
        }
    }

    /// The bytecode made `many` calls more, and the sample is taken that is due with them.
    /// Native code may come here.
    fn have_run(&self, interp: &mut Interp, many: u32) {
        let quantum = interp.samples_of(Rc::as_ptr(self.program) as usize);
        let Some(quantum) = quantum.filter(|_| self.proto.uncounted) else {
            return;
        };
        self.count(many);
        let since = &self.proto.since_sampled;
        let Some(rest) = u64::from(since.get()).checked_sub(quantum) else {
            return;
        };
        since.set(u32::try_from(rest).unwrap_or(0));
        feedback::sample_of_calls(interp, self.program, self.index);
    }

    /// A recording is on, and the calls are to be carried through it: no `steps` in the
    /// function would find it.
    #[inline(always)]
    fn is_recorded(&self, interp: &Interp) -> bool {
        self.proto.uncounted && feedback::live(interp)
    }

    /// Native code of the function's own can be entered.
    #[inline(always)]
    pub(super) fn has_a_body(&self) -> bool {
        self.program.has_bodies.get() && self.proto.native.get().body()
    }

    /// Whether so `many` calls are over sooner on the fast loop than in the function's body.
    /// The loop takes some 8 cycles for an instruction and a body half a one, and a call in a
    /// body 11 more than one on the loop. But the machine that bodies are entered from takes
    /// 240 before the first.
    fn is_soon_over(&self, many: usize) -> bool {
        let more = (2 * self.proto.code.len()).saturating_sub(3);
        many.saturating_mul(more) < 60 && !self.proto.has_a_loop()
    }

    /// How many builds of native code the program had, and what the function has of it now.
    #[inline(always)]
    fn has(&self) -> (usize, Has) {
        (self.program.builds.get(), self.proto.native.get())
    }

    /// Whether the fast loop alone may run the function for the rest of the `walk`: its
    /// registers carry no cell and are in the window, it was the loop's before, and there is
    /// no body of it that would be worth it.
    #[inline(always)]
    fn is_the_loops(&self, interp: &Interp, walk: &Walk<'_>) -> bool {
        let proto = self.proto;
        let quick = proto.plain && proto.reg_count <= REG_WINDOW && proto.strays.get() < STRAYS;
        let quick = quick && (!self.has_a_body() || self.is_soon_over(walk.len() + 1));
        let quick = quick && !self.is_recorded(interp);
        #[cfg(test)]
        let quick = quick && !super::QUICK_OFF.with(std::cell::Cell::get);
        #[cfg(test)]
        let quick = quick && !feedback::wants_a_driver(interp);
        quick
    }

    /// The calls on the fast loop, one after another in one frame, as far as each runs from
    /// the function's first instruction to a `ret` with nothing in between that isn't the
    /// loop's, and up to the next sample. The one that doesn't has begun.
    #[inline(never)]
    fn on_the_loop(
        self,
        interp: &mut Interp,
        mut regs: Box<Window>,
        walk: &mut Walk<'_>,
    ) -> Result<Went, Begun> {
        let (proto, native) = (self.proto, self.proto.native.get());
        let most = self.calls_to_a_sample(interp);
        let is_sampled = most != u32::MAX;
        let captures: &[Capture] = self.closure.map_or(&[], |f| captures_of(f));
        let mut frame = Frame::new(self.index, 0, 0, NO_UPVALUES, 0, 0);
        let (used, mut done) = (proto.reg_count, 0u32);
        // What is known of the function's calls when so many more are done.
        let marks = |done: u32| proto.strays.get().saturating_sub(done);
        walk.hands_over(regs.get_mut(..used).unwrap_or_default());
        loop {
            #[cfg(test)]
            goes(0);
            let left = fast_run::<Window>(&mut regs, interp, &mut frame, proto, 0, captures);
            let (pc, raised) = match left {
                Left::Here(pc) | Left::Wide(pc) => (pc, None),
                Left::Raised(e) => (frame.pc, Some(e)),
            };
            let result = match proto.code.get(pc) {
                Some(Some(d)) if d.op == Op::RET && raised.is_none() => regs.get_mut(d.a as usize),
                _ => None,
            };
            let Some(result) = result else {
                // A `steps` that counts for the whole run stops the loop now and then.
                let op = proto.code.get(pc).and_then(Option::as_ref);
                let is_the_runs = raised.is_none() && op.is_some_and(|d| d.op == Op::STEPS);
                let stray = if is_the_runs { 0 } else { A_STRAY };
                proto.strays.set(marks(done) + stray);
                // No sample is taken in the middle of a call: one that is due waits.
                if is_sampled {
                    self.count(done);
                }
                return Err(Begun {
                    regs,
                    nest: frame.nest,
                    pc,
                    raised,
                });
            };
            // The call ends here, and no register of it is read again before a write: the
            // value is moved out, not copied. It may have returned out of a loop.
            let v = std::mem::replace(result, Value::Null);
            done = done.saturating_add(1);
            if frame.nest != 0 {
                interp.loop_depth = interp.loop_depth.saturating_sub(frame.nest);
                frame.nest = 0;
            }
            // Nothing that the loop runs can have a build of native code come.
            debug_assert!(
                proto.native.get() == native,
                "a build came on the fast loop"
            );
            let goes_on = walk.gave(v);
            if goes_on && done < most && walk.next_on(regs.get_mut(..used).unwrap_or_default()) {
                continue;
            }
            proto.strays.set(marks(done));
            interp.vm_windows.put(regs, used);
            if is_sampled {
                self.have_run(interp, done);
            }
            // With a sample behind this one the next call is made with what there is then.
            let is_due = done >= most;
            return Ok(match is_due && goes_on && walk.next() {
                true => Went::Elsewhere,
                false => Went::All,
            });
        }
    }

    /// The calls on a machine of the VM, the one that has `begun` first.
    #[inline(never)]
    fn on_a_machine<T: Tier>(
        self,
        interp: &mut Interp,
        walk: &mut Walk<'_>,
        begun: Option<Begun>,
    ) -> Result<Went, Fault> {
        let mut m: Machine<'_, T> = Machine::start(interp, walk.len() >= WINDOW_CALLS);
        let went = m.turns(self, walk, begun);
        // Whatever stopped the calls, the interpreter's depth and loop
        // counters go back to what they were, as the tree-walker's do on
        // its way out. (The registers go, with the cells they carry.)
        while let Some(f) = m.frames.pop() {
            m.release(&f);
        }
        debug_assert!(
            m.closures.is_empty(),
            "a frame that ended still holds the closure it ran"
        );
        m.give_back();
        went
    }
}

impl<T: Tier> Machine<'_, T> {
    fn turns(
        &mut self,
        of: Again<'_>,
        walk: &mut Walk<'_>,
        begun: Option<Begun>,
    ) -> Result<Went, Fault> {
        let (program, proto) = (of.program, of.proto);
        if self.stack.len() < proto.reg_count {
            let first = proto.spans.first().copied().unwrap_or_default();
            self.grow_to(proto.reg_count, first)?;
        }
        if let Some(begun) = begun {
            let v = self.goes_on_with(of, begun)?;
            of.have_run(self.interp, 1);
            if !walk.gave(v) || !walk.next() {
                return Ok(Went::All);
            }
            let is_behind = !T::BODIED && program.has_bodies.get();
            if is_behind || of.is_the_loops(self.interp, walk) {
                return Ok(Went::Elsewhere);
            }
        }
        loop {
            let is_recorded = of.is_recorded(self.interp);
            let v = match T::lends(self, of, walk) {
                Lends::All => return Ok(Went::All),
                Lends::Begun(from) => {
                    let kept = usize::from(walk.keeps);
                    let mut lent = walk.args.iter().skip(kept);
                    debug_assert!(lent.all(Value::is_null), "the call holds them itself now");
                    self.exec(program, from)?
                }
                Lends::Not => {
                    let v = self.turn(of, walk)?;
                    of.have_run(self.interp, 1);
                    v
                }
            };
            if !walk.gave(v) || !walk.next() {
                return Ok(Went::All);
            }
            // The recording is over, and the rest may be the fast loop's.
            let is_quick = is_recorded && of.is_the_loops(self.interp, walk);
            if is_quick || (!T::BODIED && program.has_bodies.get()) {
                return Ok(Went::Elsewhere);
            }
        }
    }

    /// The call that the fast loop has `begun`, on this machine to its end.
    fn goes_on_with(&mut self, of: Again<'_>, mut begun: Begun) -> Result<Value, Fault> {
        let used = of.proto.reg_count;
        for (reg, had) in self.stack.iter_mut().zip(begun.regs.iter_mut()).take(used) {
            std::mem::swap(reg, had);
        }
        self.interp.vm_windows.put(begun.regs, used);
        self.begins(of);
        if let Some(f) = self.frames.last_mut() {
            f.nest = begun.nest;
            f.pc = begun.pc;
        }
        match begun.raised {
            Some(e) => self.exec(of.program, Err(e)),
            None => self.goes_on(of, begun.pc),
        }
    }

    /// One call on the bytecode, from the function's first instruction to its return.
    #[inline(always)]
    fn turn(&mut self, of: Again<'_>, walk: &mut Walk<'_>) -> Result<Value, Fault> {
        #[cfg(test)]
        goes(2);
        let proto = of.proto;
        walk.hands_over(self.stack.get_mut(..proto.reg_count).unwrap_or_default());
        // A frame takes its cells with it, and an error ends the walk.
        debug_assert!(
            self.cells.iter().all(Option::is_none),
            "the last call's cells"
        );
        self.begins(of);
        if of.is_recorded(self.interp) {
            self.recorded(of.program)?;
            feedback::counts_a_call(self.interp);
            return self.exec(of.program, Ok(None));
        }
        // The driver may enter a body somewhere on the way, and looks after cells.
        let quick = proto.plain && !(T::BODIED && of.has_a_body());
        #[cfg(test)]
        let quick = quick
            && !feedback::wants_a_driver(self.interp)
            && !super::QUICK_OFF.with(std::cell::Cell::get);
        if !quick {
            return self.exec(of.program, Ok(None));
        }
        match self.run_fast(proto, 0, 0) {
            Ok(at) => match self.returns(proto, at) {
                Some(v) => Ok(v),
                None => self.goes_on(of, at),
            },
            Err(e) => self.exec(of.program, Err(e)),
        }
    }

    /// The call goes on at `at`, with an instruction that is not the fast loop's: mostly a
    /// call that the function makes itself. Then it may come to its `ret` by the loop across
    /// calls alone, and any other way is the driver's.
    #[inline(never)]
    fn goes_on(&mut self, of: Again<'_>, at: usize) -> Result<Value, Fault> {
        let (program, proto) = (of.program, of.proto);
        let (at, top) = match self.run_fast_frames(program, (proto, None), at, 0, 0) {
            Ok(went) => went,
            Err(e) => return self.exec(program, Err(e)),
        };
        if top == OnTop::TheSame {
            if let Some(f) = self.frames.last_mut() {
                f.pc = at;
            }
        }
        // The function's own frame is on top again, if it is the only one there is and no
        // other function took its place.
        let pc = match self.frames.as_slice() {
            [f] if f.func as usize == of.index => Some(f.pc),
            _ => None,
        };
        if let Some(v) = pc.and_then(|pc| self.returns(proto, pc)) {
            return Ok(v);
        }
        let just_at = self.frames.last().map(|f| f.pc);
        self.exec(program, Ok(just_at.filter(|_| top == OnTop::CameBack)))
    }

    /// The frame of a call, the machine's first.
    #[inline(always)]
    fn begins(&mut self, of: Again<'_>) {
        let up = match of.closure {
            None => NO_UPVALUES,
            Some(f) => {
                self.closures.push(Rc::clone(f));
                0
            }
        };
        let mut frame = Frame::new(of.index, 0, 0, up, 0, 0);
        frame.held_calls = 0;
        self.frames.push(frame);
    }

    /// What the call returns whose frame is the machine's first and on top, where its `ret`
    /// is at `at` and it has no burn open. The frame is gone then.
    #[inline(always)]
    fn returns(&mut self, proto: &Proto, at: usize) -> Option<Value> {
        let d = proto.code.get(at)?.as_ref()?;
        if d.op != Op::RET || !self.burns.is_empty() {
            return None;
        }
        // The frame ends here, and no register of it is read again before a
        // write: the value is moved out, not copied.
        let v = std::mem::replace(self.stack.get_mut(d.a as usize)?, Value::Null);
        if let Some(f) = self.frames.pop() {
            self.release(&f);
        }
        Some(v)
    }
}

// ----- a walk that a body has in place ---------------------------------------------------

/// In a frame's `extra`: its function was called by a builtin that a body has in place, and
/// what it gives goes to the walk ([`Machine::walks_on`]).
pub(super) const TO_WALK: u32 = 1 << 30;

/// Whether the method call `d` of the function `of` may be one that a body has in place, with
/// the function that it's given: the method is one of a list's that calls a function for each
/// item and makes a list, and is given nothing else.
pub(super) fn is_a_walk(of: &Proto, d: &DecodedInstr) -> bool {
    let name = of.consts.get(d.b_u as usize);
    let is_one = matches!(name, Some(Value::Str(s)) if ["map", "filter"].contains(&&**s));
    d.op == Op::CALLM && d.c == 1 && is_one
}

/// The function that is written in such a call `d` of the function `of`, by its number. Any
/// other is what the register behind `R(A)` holds.
///
/// Its `closure` stands in front of the call, and between the two other registers are copied,
/// none of them to a variable that it captures. (A way that leads from elsewhere to a place
/// between them brings another function. Whoever has the call in place has looked for one.)
pub(super) fn written_in(of: &Proto, d: &DecodedInstr) -> Option<usize> {
    if !is_a_walk(of, d) {
        return None;
    }
    let before = of.code.get(..d.pc as usize)?.iter().rev().flatten();
    let mut before = before.skip_while(|it| it.op == Op::MOV && it.a != d.a + 1);
    let made = before.next()?;
    let is_its = made.op == Op::CLOSURE && made.a == d.a + 1;
    is_its.then(|| of.children.get(made.b_u as usize).copied())?
}

impl<T: Tier> Machine<'_, T> {
    /// A value of function `func`, which is written in a call that the frame on top makes.
    pub(super) fn written(&self, program: &Rc<Program>, func: usize) -> Option<Value> {
        let (head, base) = (program.heads.get(func)?, self.frames.last()?.base);
        let can = self.can_capture(base, &head.upvalues);
        can.then(|| self.closure(program, func, head, base))
    }

    /// The function that the builtin is given in the call `d` of the frame on top, which is one
    /// of `of`: a value that is made now, or the one that its register has.
    pub(super) fn handed(
        &self,
        program: &Rc<Program>,
        of: &Proto,
        d: &DecodedInstr,
    ) -> Option<Value> {
        if let Some(func) = written_in(of, d) {
            return self.written(program, func);
        }
        let at = self.frames.last()?.base.checked_add(d.a as usize + 1)?;
        self.stack.get(at).cloned().filter(|_| is_a_walk(of, d))
    }

    /// The call is over that a builtin made of a function, and it gave `v`. A body had both
    /// in place and stopped inside of the function, whose frame is gone now: the one on top
    /// has the builtin's call, at its `site`. The builtin makes the rest of the calls, behind
    /// that item, and the frame goes on behind the call. Its registers for the walk have
    /// nothing any more ([`layout::WALK_LIST`]).
    ///
    /// An error in there is raised at the builtin's call, as any of its errors.
    #[cold]
    #[inline(never)]
    pub(super) fn walks_on(&mut self, program: &Rc<Program>, v: Value) -> Result<(), Fault> {
        #[cfg(test)]
        WALKED_ON.with(|n| n.set(n.get() + 1));
        let caller = self.frames.last().copied().unwrap_or_default();
        let of = program.funcs.get(caller.func as usize);
        let of = of.ok_or_else(|| broken("no such function", Span::default()))?;
        let span = super::span_at(of, caller.site);
        let call = of.code.get(caller.site as usize).and_then(Option::as_ref);
        let call = call.and_then(|d| Some((d, self.handed(program, of, d)?)));
        let (d, f) = call.ok_or_else(|| broken("a walk that no builtin made", span))?;
        let at = caller.base.saturating_add(d.a as usize);
        let behind = caller.base.saturating_add(of.reg_count);
        let mut takes = |n: u32| {
            let slot = self.stack.get_mut(behind.saturating_add(n as usize));
            slot.map_or(Value::Null, |slot| std::mem::replace(slot, Value::Null))
        };
        let (list, next) = (takes(layout::WALK_LIST), takes(layout::WALK_NEXT));
        let (item, made) = (takes(layout::WALK_ITEM), takes(layout::WALK_MADE));
        let (Value::List(list), Value::Int(next), Value::List(made)) = (list, next, made) else {
            return Err(broken("registers that hold no walk", span).into());
        };
        let next = usize::try_from(next).unwrap_or(usize::MAX);
        let next = next.min(list.len());
        let rest = list.part(next..list.len());
        drop(list);
        let name = of.consts.get(d.b_u as usize);
        let filters = matches!(name, Some(Value::Str(name)) if &**name == "filter");
        let makes = match filters {
            // Those of a list of values are a list of values, the first one as well.
            true if made.is_empty() && !rest.has_numbers() => {
                Makes::Those(Made::Values(New::with_room(0)))
            }
            true => Makes::Those(Made::Asked(made)),
            false => Makes::All(Made::Asked(made)),
        };
        let mut walk = Walk::new(Items::of(&rest), makes);
        walk.began_with(item, v);
        // Where an error of the walk is offered to the tries.
        if let Some(caller) = self.frames.last_mut() {
            caller.pc = caller.site as usize;
        }
        let made = self.interp.walk(&f, walk, span);
        let made = match made.map_err(|e| e.or_at(span))? {
            Makes::Those(all) | Makes::All(all) => Value::List(all.into()),
            _ => Value::Null,
        };
        self.store(at, made);
        if let Some(caller) = self.frames.last_mut() {
            caller.pc = caller.site as usize + d.width as usize;
        }
        Ok(())
    }
}

/// The calls of a walk while the function's body makes them ([`Machine::lends`]).
struct InItsBody<'w, 'a> {
    walk: &'w mut Walk<'a>,
    /// The frame they are all on, as it was made.
    made: Frame,
    /// There is another call to make, whoever makes it.
    goes_on: bool,
    of: Again<'w>,
    /// What the program had when the first was made: so many builds, and this for the
    /// function. As long as both are so, the body is the function's.
    had: (usize, Has),
}

impl InTurn<BodyHost<'_, '_, '_>> for InItsBody<'_, '_> {
    #[inline(always)]
    fn lent(&self) -> &[Value] {
        self.walk.args()
    }

    #[inline(always)]
    fn gave(&mut self, v: Value, ctx: &mut NativeCtx, host: &mut BodyHost<'_, '_, '_>) -> bool {
        if host.made.is_none() {
            // The host was asked for something. It stands at the frame again, which is in no
            // loop any more, and which the next call writes over as this one did.
            if host.number != 0 {
                host.stand(ctx);
            }
            host.is_at(0);
            host.made = Some(self.made);
        }
        self.goes_on = self.walk.gave(v) && self.walk.next();
        let goes_on = self.goes_on && self.of.has() == self.had;
        #[cfg(test)]
        ANOTHER.with(|n| n.set(n.get() + u64::from(self.goes_on && !goes_on)));
        #[cfg(test)]
        if goes_on {
            let now = host.program.native();
            let is_its = now.is_some_and(|now| now.is_its(self.of.index, host.entry.runs.1));
            assert!(is_its, "a call in the body of an earlier build");
            native::called_in_tests(host.program);
            goes(1);
        }
        goes_on
    }
}

impl Machine<'_, Bodied> {
    /// Call the function's body for one item after another, each lent to it, until there is
    /// no more or something is out of the ordinary.
    ///
    /// What is set up is what [`Machine::enter_body_at`] sets up for a function's first
    /// instruction, and for each reason that it has not to enter a body there is one here to
    /// say [`Lends::Not`]. What it does behind every call is done once here, behind the last:
    /// the steps the body counted stand in the context until then, and the frame is the same
    /// one throughout.
    #[inline(never)]
    pub(super) fn lends(&mut self, of: Again<'_>, walk: &mut Walk<'_>) -> Lends {
        let Again {
            program,
            index,
            proto,
            closure,
        } = of;
        if !proto.can_be_called() || !has_body_room() {
            return Lends::Not;
        }
        #[cfg(test)]
        if feedback::wants_a_driver(self.interp) {
            return Lends::Not;
        }
        let place = |rows: &[_]| program.calls_in_place(index, rows);
        let Some(native) = program.native() else {
            return Lends::Not;
        };
        let Some(body) = native.body_of(index, proto.paired_lines(), place) else {
            return Lends::Not;
        };
        let Some(at) = body.at(0) else {
            return Lends::Not;
        };
        let Some(pair) = body.pair(at) else {
            return Lends::Not;
        };
        let calls = body.calls();
        let regs = calls.map_or(0, |calls| calls.regs).max(proto.reg_count);
        let has_room = calls.is_none_or(|calls| self.has_room_in_place(calls, 0));
        let most = self.room_for_calls(program, regs);
        let Some(most) = most.filter(|_| has_room) else {
            // The bytecode makes the call, which has each limit where it is.
            return Lends::Not;
        };
        // The body finds nothing in any register: what an earlier call left there goes.
        for reg in self.stack.iter_mut().take(proto.reg_count) {
            overwrite(reg, Value::Null);
        }
        self.leave_nothing_from(proto.reg_count);
        let Some(r0) = frame_r0(&mut self.stack, 0) else {
            return Lends::Not;
        };
        if !program.functions.is_open(index) {
            native.opens(&program.functions, index, body);
        }
        self.begins(of);
        // All of the calls have one share of steps, and what they have the VM run takes from it.
        let (budget, until) = body.share_of(self.interp);
        let depth = i64::try_from(self.interp.calls_left()).unwrap_or(i64::MAX);
        let (calls_now, loops) = self.interp.depth();
        let Some(frame) = self.frames.last_mut() else {
            return Lends::Not;
        };
        // The host stands here first, and machine code may leave it here.
        frame.marks = HERE;
        frame.set_depth(calls_now, loops);
        let made = *frame;
        let mut ctx = NativeCtx::new(budget, depth);
        ctx.frame = r0;
        ctx.functions = program.functions.first();
        ctx.ways = program.ways.start();
        ctx.letters = program.letters.get();
        let mut host = BodyHost {
            m: self,
            program,
            native,
            number: 0,
            entry: Entry {
                number: 0,
                runs: (native, body, at),
            },
            most,
            proto,
            base: 0,
            body,
            at,
            pair,
            patient: native.patient(),
            last_given: budget,
            until,
            raised: None,
            quick_raised: false,
            again_raised: false,
            own: None,
            made: Some(made),
        };
        host.show_room(&mut ctx);
        let mut calls = InItsBody {
            walk: &mut *walk,
            made,
            goes_on: true,
            of,
            had: of.has(),
        };
        #[cfg(test)]
        native::called_in_tests(program);
        #[cfg(test)]
        goes(1);
        let closure = closure.map(block::address_of);
        let stop = native.call_each(body, closure, &mut calls, &mut ctx, &mut host);
        let goes_on = calls.goes_on;
        host.has_its_record();
        let Some(stop) = stop else {
            host.count_down_to(ctx.steps_left);
            if let Some(f) = self.frames.pop() {
                self.release(&f);
            }
            return match goes_on {
                true => Lends::Not,
                false => Lends::All,
            };
        };
        let from = match stop {
            // Nothing is done: the call begins on the bytecode, or where the body is entered
            // in another way.
            layout::REFUSED => {
                host.count_down_to(ctx.steps_left);
                walk.hands_over(self.stack.get_mut(..proto.reg_count).unwrap_or_default());
                Ok(None)
            }
            bits => {
                let stop = NativeStop::from_bits(bits).unwrap_or(NativeStop::Defect(0));
                let went = host.stopped(&mut ctx, stop);
                // What the function reads again lies in its registers.
                walk.lent_no_more();
                went.map(|_| self.frames.last().map(|f| f.pc))
            }
        };
        Lends::Begun(from)
    }
}
