// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Feedback: what a function's sites saw while a recording was open
//! (`docs/decisions/0003-feedback-in-the-vm.md`).
//!
//! A **record** is one function's table: per pc, what the operands of the
//! instruction there have been ([`Seen`]). A **recording** is one stretch
//! of the run, a number of steps long, during which the machine runs its
//! frames on the general path with the observer ([`observe`]) in front of
//! every instruction. A run makes a bounded number of recordings
//! ([`Recordings`]), and a function a recording was started on gets no
//! second one.
//!
//! The observer reads registers and writes records. It never clones a
//! value, counts no step, raises nothing, and neither reads nor writes
//! the runtime's own caches (`Proto::hints`, `Proto::sites`). Nothing here
//! is on a fast loop's path: a run that records nothing asks
//! [`live`] once, where it starts, and pays one test for recordings at
//! each miss a body hands to its host's `again` ([`missed`]).
//!
//! [`print`] writes the records out for `cig __feedback`: what cig-cherry
//! would read of them. [`profile`] makes of them what cig-cherry does read:
//! a profile, whose bytes are `cig_native::profile`'s.
//!
//! An ordinary `cig run` on the VM finds its warm functions by itself
//! (`docs/decisions/0004-warm-functions-and-the-kept-profile.md`): a
//! **sample** is taken each [`QUANTUM`] steps, where the countdown the fast
//! loops keep ends anyway ([`sample`]); a function's [`WARM`]th sample asks
//! for a recording of it ([`warm`]); and when the run has ended, what it
//! found and the kept profile lacks is one profile ([`found`]) for
//! `crate::burn::profiles::keep`.

pub(crate) use super::native::Body;
#[cfg(test)]
pub(crate) use super::native::Did;
use super::{compiled, Cell, Frame, Program, Proto};
use crate::interp::{Apart, Interp};
use crate::shape;
use crate::value::Value;
use cig_bytecode::{DecodedInstr, Op, Operand};
use cig_native::profile::{self, Profile};
use cig_native::tagset::{Lists, TagSet};
use std::rc::Rc;

/// What one pc saw.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Seen {
    /// No recording reached this pc (0003 section 6).
    #[default]
    Nothing,
    /// An arithmetic, comparison or index instruction: one set an operand, and how the lists lay that
    /// an index looks into. The `iterprep` and the `iternext` of a `for` have the one that it walks on
    /// the left.
    Operands {
        left: TagSet,
        right: TagSet,
        lists: Lists,
    },
    /// A field read or write: the shapes seen, up to two (0 is no shape), and a mark.
    Field { shapes: [u32; 2], more: bool },
    /// A call: the callees, each a function of the program by its index, up to
    /// four ([`NO_CALLEE`] is none), and a mark.
    Call { callees: [u16; 4], more: bool },
    /// A method call: the receiver's set, how the lists among them lay, and the method's slot (0 is
    /// none).
    Method {
        receiver: TagSet,
        lists: Lists,
        slot: u32,
    },
}

/// No callee, in [`Seen::Call`]. A function whose index is this or above is
/// none a site keeps: it sets the mark.
pub(crate) const NO_CALLEE: u16 = u16::MAX;

const _: () = assert!(std::mem::size_of::<Seen>() <= 12);
const _: () = assert!(NO_CALLEES.len() == profile::MAX_CALLEES);

/// A call's site before a function of the program was called there.
const NO_CALLEES: [u16; 4] = [NO_CALLEE; 4];

impl Seen {
    /// One more pair of operands: each side joins its own set, so a site
    /// that saw `int + float` is told from one that saw `int + int` and
    /// `float + float`.
    pub(crate) fn operands(self, left: TagSet, right: TagSet) -> Seen {
        self.looks_into((left, Lists::NONE), right)
    }

    /// The same of an instruction that looks into the left one, with how that lies if it's a list.
    pub(crate) fn looks_into(self, (left, lists): (TagSet, Lists), right: TagSet) -> Seen {
        let (l, r, lay) = match self {
            Seen::Operands { left, right, lists } => (left, right, lists),
            _ => (TagSet::NONE, TagSet::NONE, Lists::NONE),
        };
        Seen::Operands {
            left: l.join(left),
            right: r.join(right),
            lists: lay.join(lists),
        }
    }

    /// One more receiver of a field read or write, by its shape. A shape
    /// the site holds changes nothing; a new one takes the first free
    /// cell; a third shape, and a receiver without a shape
    /// ([`shape::NONE`]), set the mark.
    pub(crate) fn field(self, shape: u32) -> Seen {
        let (mut shapes, mut more) = match self {
            Seen::Field { shapes, more } => (shapes, more),
            _ => ([shape::NONE; 2], false),
        };
        if shape == shape::NONE {
            more = true;
        } else if !shapes.contains(&shape) {
            match shapes.iter_mut().find(|s| **s == shape::NONE) {
                Some(free) => *free = shape,
                None => more = true,
            }
        }
        Seen::Field { shapes, more }
    }

    /// One more callee: `Some` for a function of the program. The site
    /// keeps the first four, and the mark is set by any other and by a callee
    /// that is not a function of the program.
    pub(crate) fn call(self, callee: Option<u32>) -> Seen {
        let (mut callees, mut more) = match self {
            Seen::Call { callees, more } => (callees, more),
            _ => (NO_CALLEES, false),
        };
        let callee = callee.and_then(|index| u16::try_from(index).ok());
        match callee.filter(|index| *index != NO_CALLEE) {
            None => more = true,
            Some(index) if callees.contains(&index) => {}
            Some(index) => match callees.iter_mut().find(|c| **c == NO_CALLEE) {
                Some(free) => *free = index,
                None => more = true,
            },
        }
        Seen::Call { callees, more }
    }

    /// One more receiver of a method call: its set joins, and the slot
    /// the method was found at, when it was found, replaces the last.
    pub(crate) fn method(self, (receiver, lists): (TagSet, Lists), slot: Option<u32>) -> Seen {
        let (was, lay, last) = match self {
            Seen::Method {
                receiver,
                lists,
                slot,
            } => (receiver, lists, slot),
            _ => (TagSet::NONE, Lists::NONE, 0),
        };
        Seen::Method {
            receiver: was.join(receiver),
            lists: lay.join(lists),
            slot: slot.unwrap_or(last),
        }
    }
}

/// ` lists [ints]`: how the lists lay that a site met, behind what else it holds.
fn how(lists: Lists, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match lists.is_empty() {
        true => Ok(()),
        false => write!(f, " lists {lists}"),
    }
}

impl std::fmt::Display for Seen {
    /// What a site holds as `cig __feedback` prints it after the pc and the
    /// mnemonic ([`print`]), and nothing the site does not hold:
    ///
    /// - `operands <left> <right>`, each set as [`TagSet`] prints itself, then ` lists <how>` when the
    ///   left one was a list that is looked into, as [`Lists`] prints itself;
    /// - `field`, then ` <shape>` for each shape seen, then ` more` when the
    ///   mark is set. A shape is its keys, first to last, each as a string
    ///   literal, between braces: its number is this run's own;
    /// - `call`, then ` fn<callee>` for each callee, or ` -` before a function
    ///   of the program was one, then ` more` when the mark is set;
    /// - `method <receiver> <kind>:<row>`, the two halves of the method's
    ///   slot, or `method <receiver> -` when no method was found, then ` lists <how>` likewise.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {
            Seen::Nothing => f.write_str("nothing"),
            Seen::Operands { left, right, lists } => {
                write!(f, "operands {left} {right}")?;
                how(lists, f)
            }
            Seen::Field { shapes, more } => {
                f.write_str("field")?;
                for shape in shapes.into_iter().filter(|s| *s != shape::NONE) {
                    f.write_str(" {")?;
                    for (n, key) in shape::keys(shape).iter().enumerate() {
                        if n > 0 {
                            f.write_str(", ")?;
                        }
                        write!(f, "{:?}", &**key)?;
                    }
                    f.write_str("}")?;
                }
                if more {
                    f.write_str(" more")?;
                }
                Ok(())
            }
            Seen::Call { callees, more } => {
                f.write_str("call")?;
                if callees == NO_CALLEES {
                    f.write_str(" -")?;
                }
                for callee in callees.into_iter().filter(|c| *c != NO_CALLEE) {
                    write!(f, " fn{callee}")?;
                }
                if more {
                    f.write_str(" more")?;
                }
                Ok(())
            }
            Seen::Method {
                receiver,
                lists,
                slot,
            } => {
                write!(f, "method {receiver} ")?;
                match slot {
                    0 => f.write_str("-")?,
                    slot => write!(f, "{}:{}", (slot >> 16) & 0xff, slot & 0xffff)?,
                }
                how(lists, f)
            }
        }
    }
}

/// One function's record: per pc, what a recording saw there.
pub(crate) struct Record {
    /// A recording was started on this function, and did not only pass
    /// through it.
    started: std::cell::Cell<bool>,
    /// One entry a pc, as `Proto::hints` and `Proto::sites` have one.
    seen: Box<[std::cell::Cell<Seen>]>,
}

impl Record {
    /// A record of `len` pcs that saw nothing, not started.
    pub(crate) fn new(len: usize) -> Record {
        Record {
            started: std::cell::Cell::new(false),
            seen: (0..len).map(|_| std::cell::Cell::default()).collect(),
        }
    }

    /// A recording was started on this function.
    pub(crate) fn started(&self) -> bool {
        self.started.get()
    }

    fn start(&self) {
        self.started.set(true);
    }

    /// The entry at `pc` with one more observation. Nothing for a pc past
    /// the function.
    fn merge(&self, pc: usize, with: impl FnOnce(Seen) -> Seen) {
        if let Some(entry) = self.seen.get(pc) {
            entry.set(with(entry.get()));
        }
    }

    /// What `pc` saw: [`Seen::Nothing`] past the function.
    #[cfg(test)]
    pub(crate) fn at(&self, pc: usize) -> Seen {
        self.seen
            .get(pc)
            .map(std::cell::Cell::get)
            .unwrap_or_default()
    }

    /// Every pc that saw something, ascending.
    pub(crate) fn sites(&self) -> impl Iterator<Item = (usize, Seen)> + '_ {
        self.seen
            .iter()
            .map(std::cell::Cell::get)
            .enumerate()
            .filter(|(_, seen)| *seen != Seen::Nothing)
    }
}

/// The steps a recording lasts (0003 section 2).
pub(crate) const W: u64 = 256;
/// A recording that lasts the whole run.
pub(crate) const WHOLE: u64 = u64::MAX;

/// A run's recordings: how long one lasts, how many it made, and the one
/// that is open. When one is made, and of what, is for whoever asks: the
/// samples of a `cig run` ([`windows`]), or a run recorded from its first
/// instruction, which asks once ([`record_from_start`]).
pub(crate) struct Recordings {
    w: u64,
    made: u32,
    /// A recording is to start on whatever is on top when a driver next
    /// looks: the run's count when it was asked for, which is where its
    /// steps are counted from.
    asked: Option<u64>,
    /// The open recording ends when the run's count of steps reaches this.
    until: Option<u64>,
    /// The function whose sample asked for the recording that is asked for.
    wanted: Option<usize>,
    /// The functions whose sample asked for one they did not get: no driver
    /// took it within its steps, or it started on another function. Native
    /// code under the machine does that, and nothing else.
    missed: Vec<usize>,
    /// The tests' plan, for a run that has one.
    #[cfg(test)]
    plan: Option<TestPlan>,
    /// How many recordings were started on each function.
    #[cfg(test)]
    times: std::collections::BTreeMap<usize, u32>,
}

impl Recordings {
    /// The recordings of a run whose recordings last `steps` steps (one at
    /// least): none asked for yet.
    pub(crate) fn lasting(steps: u64) -> Recordings {
        Recordings {
            w: steps.max(1),
            made: 0,
            asked: None,
            until: None,
            wanted: None,
            missed: Vec::new(),
            #[cfg(test)]
            plan: None,
            #[cfg(test)]
            times: std::collections::BTreeMap::new(),
        }
    }

    /// Ask, with the run's count at `steps`, for a recording on whatever is
    /// on top when a driver next looks. `false`, with nothing changed, when
    /// one is open or asked for already.
    fn ask(&mut self, steps: u64) -> bool {
        if self.live() {
            return false;
        }
        self.asked = Some(steps);
        true
    }

    /// A recording is open or asked for: a driver has to look.
    pub(crate) fn live(&self) -> bool {
        self.asked.is_some() || self.until.is_some()
    }

    /// How many recordings the run has made: the ones it started, and the
    /// ones it asked for that no driver took within their steps.
    pub(crate) fn made(&self) -> u32 {
        self.made
    }

    /// The steps one recording of this run lasts.
    pub(crate) fn w(&self) -> u64 {
        self.w
    }

    /// How many recordings the run has started on `func`.
    #[cfg(test)]
    pub(crate) fn times(&self, func: usize) -> u32 {
        self.times.get(&func).copied().unwrap_or(0)
    }

    /// A window that function `func` asked for was not made of it.
    fn missed(&self, func: usize) -> bool {
        self.missed.contains(&func)
    }

    /// The recording that was asked for is not to be one of whoever asked,
    /// unless it is of `got`.
    fn answered(&mut self, got: Option<usize>) {
        if let Some(wanted) = self.wanted.take().filter(|func| Some(*func) != got) {
            self.missed.push(wanted);
        }
    }

    /// Start the recording that was asked for, on function `func`, whose
    /// record is `record`: where it ends, which is its steps on from the
    /// count it was asked for at. `None`, with nothing started, when none
    /// was asked for.
    fn start(&mut self, record: &Record, func: usize) -> Option<u64> {
        let asked = self.asked.take()?;
        record.start();
        self.made = self.made.saturating_add(1);
        self.answered(Some(func));
        #[cfg(test)]
        self.times.entry(func).and_modify(|n| *n += 1).or_insert(1);
        let until = asked.saturating_add(self.w);
        self.until = Some(until);
        Some(until)
    }

    /// The open recording's end, while the run's count is below it. At or
    /// past it the recording is closed here: one whose machine ended before
    /// its steps did is closed by whoever looks next.
    fn until(&mut self, steps: u64) -> Option<u64> {
        let until = self.until?;
        if steps < until {
            return Some(until);
        }
        self.until = None;
        None
    }

    /// A driver that can carry a recording has one to carry, with the
    /// run's count at `steps`: one is open, or one is asked for. One whose
    /// steps have passed is closed here. An ask whose steps have passed
    /// with no driver to take it (every `steps` since was counted under a
    /// body) is spent here: it counts as a recording the run made, and
    /// nothing is started.
    fn due(&mut self, steps: u64) -> bool {
        if self.until(steps).is_some() {
            return true;
        }
        match self.asked {
            None => false,
            Some(asked) if steps > asked.saturating_add(self.w) => {
                self.asked = None;
                self.made = self.made.saturating_add(1);
                self.answered(None);
                false
            }
            Some(_) => true,
        }
    }

    fn close(&mut self) {
        self.until = None;
    }

    /// A call that counts no step is over, and takes a step's part of the
    /// open recording.
    fn counts_a_call(&mut self) {
        self.until = self.until.map(|until| until.saturating_sub(1));
    }

    /// A recording is open with the run's count at `steps`: one was
    /// started and the run has not counted its steps. Nothing is closed
    /// here: one at its end is closed by whoever looks next
    /// ([`Self::until`]).
    fn open_at(&self, steps: u64) -> bool {
        self.until.is_some_and(|until| steps < until)
    }
}

/// A recording is open or asked for in this run. The driver of a machine
/// with bodies asks where a `steps` has answered that one is
/// ([`at_the_stop`]), and nothing a run that records nothing executes asks.
#[inline(always)]
pub(super) fn live(interp: &Interp) -> bool {
    interp.recordings.as_deref().is_some_and(Recordings::live)
}

/// The point follows the recordings: it is held exactly while one is open or
/// asked for, so that the next `steps` of any machine brings its driver to
/// [`at_the_stop`]. Every function here that changes the one ends with this,
/// and nothing else holds the point or lets it go.
fn settle(interp: &mut Interp) {
    let live = live(interp);
    if live != interp.point_held() {
        match live {
            true => interp.hold_point(),
            false => interp.release_point(),
        }
    }
}

/// Ask for a recording on whatever is on top when a driver next looks, and hold
/// the point so that the next `steps` of any machine brings its driver here.
/// `false`, with nothing changed, when the run has no recordings, or one is
/// open or asked for already.
pub(crate) fn ask(interp: &mut Interp) -> bool {
    let steps = interp.steps();
    let Some(recordings) = interp.recordings.as_deref_mut() else {
        return false;
    };
    let asked = recordings.ask(steps);
    settle(interp);
    asked
}

/// A run that records from its first instruction for `steps` steps: its
/// recordings, asked for at the count the run starts with, and the point held.
/// The run starts on its own machine like any other, and the first `steps`
/// it counts finds the recording.
pub(crate) fn record_from_start(interp: &mut Interp, steps: u64) {
    interp.recordings = Some(Box::new(Recordings::lasting(steps)));
    ask(interp);
}

/// A `steps` the countdown did not hold has been counted: is there a
/// recording for a driver to carry? A recording whose steps have passed is
/// closed here first, an ask whose steps have passed is spent
/// ([`Recordings::due`]), and the point is let go with either.
pub(super) fn at_the_stop(interp: &mut Interp) -> bool {
    debug_assert_eq!(
        interp.point_held(),
        live(interp),
        "the point and the recordings"
    );
    let steps = interp.steps();
    let Some(recordings) = interp.recordings.as_deref_mut() else {
        return false;
    };
    let due = recordings.due(steps);
    settle(interp);
    due
}

/// The end of the recording a driver is to carry now, as a count of the run's steps.
/// When none is open and one is asked for, it is started here, on `top`: the function
/// on top of the frame stack, `func` of its program (0003 section 2). `None` when
/// none is open and none could be started, and the point is let go.
pub(super) fn open(interp: &mut Interp, top: &Proto, func: usize) -> Option<u64> {
    debug_assert_eq!(
        interp.point_held(),
        live(interp),
        "the point and the recordings"
    );
    let steps = interp.steps();
    let recordings = interp.recordings.as_deref_mut()?;
    let until = match recordings.until(steps) {
        // The record is made only for a function a recording starts on.
        None if recordings.asked.is_some() => recordings.start(top.record(), func),
        until => until,
    };
    settle(interp);
    until
}

/// The script's own work has ended. No sample is taken from here on, and a
/// recording one of them asked for is over: what follows in this
/// interpreter (a chain lit by name, a rollback's compensations) is not
/// recorded. What the run found stays to be read ([`found`]).
pub(crate) fn end(interp: &mut Interp) {
    interp.stop_sampling();
    if interp.sampling().is_none() {
        return;
    }
    if let Some(recordings) = interp.recordings.as_deref_mut() {
        recordings.asked = None;
        recordings.until = None;
    }
    settle(interp);
}

/// A builtin has called a function that counts no step, with the recording
/// that is open carried through it: this call is one step of it. (A list of a
/// million items is not to be recorded to its end.)
pub(super) fn counts_a_call(interp: &mut Interp) {
    if let Some(recordings) = interp.recordings.as_deref_mut() {
        recordings.counts_a_call();
    }
}

/// The open recording has ended, and the point is let go.
pub(super) fn close(interp: &mut Interp) {
    if let Some(recordings) = interp.recordings.as_deref_mut() {
        recordings.close();
    }
    settle(interp);
}

/// What `R(r)` of the frame at `base` holds, read where it lies: the
/// register's cell when the function's registers carry cells and this one
/// has one, else the register. `None` for a register that is not there and
/// for a cell that is borrowed.
fn reg<T>(
    proto: &Proto,
    stack: &[Value],
    cells: &[Option<Cell>],
    at: usize,
    read: impl FnOnce(&Value) -> T,
) -> Option<T> {
    if !proto.plain {
        if let Some(Some(cell)) = cells.get(at) {
            return cell.try_borrow().ok().map(|v| read(&v));
        }
    }
    stack.get(at).map(read)
}

/// A value's set: the one tag it has.
fn set_of(v: &Value) -> TagSet {
    TagSet::of(v.tag()).unwrap_or(TagSet::NONE)
}

/// A value's set, and how it lies if it's a list.
fn set_and_way_of(v: &Value) -> (TagSet, Lists) {
    let lists = match v {
        Value::List(list) => list.lies(),
        _ => Lists::NONE,
    };
    (set_of(v), lists)
}

/// A field receiver's shape: the map's own, and [`shape::NONE`] for a map
/// that is borrowed and for a receiver that is not a map.
fn shape_of(v: &Value) -> u32 {
    match v {
        Value::Map(map) => map.try_borrow().map_or(shape::NONE, |m| m.shape()),
        _ => shape::NONE,
    }
}

/// What the frame at `base` holds at the operands `d` reads, written to `proto`'s record.
/// It reads registers and writes the record, and does nothing else: it raises nothing,
/// counts no step, and changes no register, cell, hint or site.
pub(super) fn observe(
    program: &Rc<Program>,
    proto: &Proto,
    d: &DecodedInstr,
    stack: &[Value],
    cells: &[Option<Cell>],
    base: usize,
) {
    // The record is made when a recording first reaches the function.
    let record = proto.record();
    let pc = d.pc as usize;
    let at = |r: u32| base.saturating_add(r as usize);
    let set = |r: u32| reg(proto, stack, cells, at(r), set_of);
    match d.op {
        Op::ADD | Op::SUB | Op::MUL | Op::DIV | Op::MOD | Op::POW | Op::EQ | Op::LT | Op::LE => {
            if let (Some(l), Some(r)) = (set(d.b_u), set(d.c)) {
                record.merge(pc, |seen| seen.operands(l, r));
            }
        }
        // These look into the one on the left.
        Op::GETINDEX | Op::SETINDEX => {
            let (of, index) = match d.op {
                Op::GETINDEX => (d.b_u, d.c),
                _ => (d.a, d.b_u),
            };
            let of = reg(proto, stack, cells, at(of), set_and_way_of);
            if let (Some(l), Some(r)) = (of, set(index)) {
                record.merge(pc, |seen| seen.looks_into(l, r));
            }
        }
        Op::ITERPREP => {
            if let Some(l) = reg(proto, stack, cells, at(d.a), set_and_way_of) {
                record.merge(pc, |seen| seen.looks_into(l, TagSet::NONE));
            }
        }
        // Each turn says it as well. A recording is a short stretch of the run, and a loop that it's
        // worth anything for has all of that to itself: where it began nobody was recording yet.
        Op::ITERNEXT => {
            if let Some(l) = reg(proto, stack, cells, at(d.a + 1), set_and_way_of) {
                record.merge(pc, |seen| seen.looks_into(l, TagSet::NONE));
            }
        }
        Op::ADDK
        | Op::SUBK
        | Op::MULK
        | Op::DIVK
        | Op::MODK
        | Op::POWK
        | Op::EQK
        | Op::LTK
        | Op::LEK => {
            let k = proto.consts.get(d.c as usize).map(set_of);
            if let (Some(l), Some(r)) = (set(d.b_u), k) {
                record.merge(pc, |seen| seen.operands(l, r));
            }
        }
        Op::NEG => {
            if let Some(l) = set(d.b_u) {
                record.merge(pc, |seen| seen.operands(l, TagSet::NONE));
            }
        }
        Op::EQJ | Op::NEJ | Op::LTJ | Op::LEJ => {
            if let (Some(l), Some(r)) = (set(d.a), set(d.b_u)) {
                record.merge(pc, |seen| seen.operands(l, r));
            }
        }
        Op::GETFIELD | Op::SETFIELD => {
            let receiver = match d.op {
                Op::GETFIELD => d.b_u,
                _ => d.a,
            };
            if let Some(shape) = reg(proto, stack, cells, at(receiver), shape_of) {
                record.merge(pc, |seen| seen.field(shape));
            }
        }
        Op::CALL | Op::TAILCALL => {
            let callee = reg(proto, stack, cells, at(d.a), |v| {
                compiled(v, program).map(|(_, cf)| cf.index)
            });
            if let Some(callee) = callee {
                record.merge(pc, |seen| seen.call(callee));
            }
        }
        // The callee is in the instruction: its index in the program,
        // which is what a `call`'s site holds of the function it found in
        // `R(A)`. A profile names the callee the same way for both.
        Op::CALLF => record.merge(pc, |seen| seen.call(Some(d.c))),
        Op::CALLM => {
            let name = match proto.consts.get(d.b_u as usize) {
                Some(Value::Str(name)) => Some(&**name),
                _ => None,
            };
            let seen = reg(proto, stack, cells, at(d.a), |v| {
                let slot = name.and_then(|name| crate::stdlib::method_slot(v, name));
                (set_and_way_of(v), slot)
            });
            if let Some((receiver, slot)) = seen {
                record.merge(pc, |seen| seen.method(receiver, slot));
            }
        }
        // The receiver is the first operand of the list, read where it
        // lies: a register, or a constant of the function's pool. The
        // site holds of it what a `callm`'s holds of its `R(A)`.
        Op::CALLM_L => {
            let name = match proto.consts.get(d.b_u as usize) {
                Some(Value::Str(name)) => Some(&**name),
                _ => None,
            };
            let read = |v: &Value| {
                let slot = name.and_then(|name| crate::stdlib::method_slot(v, name));
                (set_and_way_of(v), slot)
            };
            let seen = match proto.lists.get(d.c as usize).and_then(|l| l.first()) {
                Some(Operand::Reg(r)) => reg(proto, stack, cells, at(u32::from(*r)), read),
                Some(Operand::Const(k)) => proto.consts.get(usize::from(*k)).map(read),
                None => None,
            };
            if let Some((receiver, slot)) = seen {
                record.merge(pc, |seen| seen.method(receiver, slot));
            }
        }
        _ => debug_assert!(!observes(d.op), "{:?}", d.op),
    }
}

/// [`observe`] writes something of an instruction of this kind.
fn observes(op: Op) -> bool {
    matches!(
        op,
        Op::ADD
            | Op::SUB
            | Op::MUL
            | Op::DIV
            | Op::MOD
            | Op::POW
            | Op::EQ
            | Op::LT
            | Op::LE
            | Op::GETINDEX
            | Op::ADDK
            | Op::SUBK
            | Op::MULK
            | Op::DIVK
            | Op::MODK
            | Op::POWK
            | Op::EQK
            | Op::LTK
            | Op::LEK
            | Op::NEG
            | Op::EQJ
            | Op::NEJ
            | Op::LTJ
            | Op::LEJ
            | Op::SETINDEX
            | Op::ITERPREP
            | Op::ITERNEXT
            | Op::GETFIELD
            | Op::SETFIELD
            | Op::CALL
            | Op::TAILCALL
            | Op::CALLF
            | Op::CALLM
            | Op::CALLM_L
    )
}

/// A recording of this run has been at the statement whose `steps` is at
/// `pc` of function `func`, or has nothing to write there: it saw something
/// at an instruction between that `steps` and the next, or none of them is
/// one it writes of. (A function that counts no step has no `steps`, and its
/// samples are at its first instruction.)
fn been_at(program: &Program, func: usize, pc: u32) -> bool {
    let Some(proto) = program.funcs.get(func) else {
        return true;
    };
    let from = pc as usize + usize::from(!proto.uncounted);
    let after = proto.code.iter().skip(from).flatten();
    let mut sites = after
        .take_while(|d| d.op != Op::STEPS)
        .filter(|d| observes(d.op))
        .peekable();
    if sites.peek().is_none() {
        return true;
    }
    let seen = |d: &DecodedInstr| {
        let record = proto.recorded();
        record.is_some_and(|r| {
            r.seen
                .get(d.pc as usize)
                .is_some_and(|s| s.get() != Seen::Nothing)
        })
    };
    sites.any(seen)
}

/// A guess of a body missed at `d`, and the runtime runs the instruction
/// in the body's place (`Host::again`; decision 0008, section 7): where a
/// recording is open, the site's record is widened by what the operands
/// are, as the recording's own loop widens it in front of an instruction
/// it runs ([`observe`]). Where none is open, nothing is written and no
/// record is made.
///
/// `uncounted` is the steps the body's machine code has counted that the
/// run has not taken yet: a recording that those steps end is not open.
///
/// A host asks this only in a run that has recordings at all, which is the
/// one test a run that records nothing pays on a miss. A compiled program
/// has none (decision 0004, section 3).
#[allow(clippy::too_many_arguments)]
pub(super) fn missed(
    interp: &Interp,
    uncounted: u64,
    program: &Rc<Program>,
    proto: &Proto,
    d: &DecodedInstr,
    stack: &[Value],
    cells: &[Option<Cell>],
    base: usize,
) {
    let steps = interp.steps().saturating_add(uncounted);
    let open = interp
        .recordings
        .as_deref()
        .is_some_and(|recordings| recordings.open_at(steps));
    if open {
        observe(program, proto, d, stack, cells, base);
    }
}

/// What `CIG_INTERNAL_FEEDBACK` asks for: `all` is the whole run, `on` is [`W`]
/// steps, a number of 1 or more is that many steps. Anything else is nothing.
///
/// A recording covers the instructions in front of which the run has counted
/// fewer than its steps, and a statement counts its step before it does its
/// work. So from the first instruction a recording of `n` steps sees the work
/// of `n - 1` statements, and a recording of one step sees nothing.
pub(crate) fn steps_named(value: &str) -> Option<u64> {
    match value.trim() {
        "all" => Some(WHOLE),
        "on" => Some(W),
        number => number.parse::<u64>().ok().filter(|n| *n >= 1),
    }
}

/// `steps_named` of `CIG_INTERNAL_FEEDBACK`; `None` when it is not set.
pub(crate) fn steps_from_env() -> Option<u64> {
    std::env::var("CIG_INTERNAL_FEEDBACK")
        .ok()
        .and_then(|value| steps_named(&value))
}

/// What `cig __feedback` prints: every function a recording reached, or `only`.
/// Every line ends with one newline.
///
/// 1. `feedback: recordings=<made> steps=<all|N>`: the recordings the run
///    started, and the steps one lasts (`all` is [`WHOLE`]). A run nothing
///    asked to record prints `recordings=0 steps=-`.
/// 2. For each function that has a record, by ascending index,
///    `fn<index> <label> <started|reached>`: the name a closure of it
///    carries, or `-`; `started` when a recording was started on it,
///    `reached` when one only passed through it.
/// 3. Under it, for each pc that saw something, ascending: two spaces, then
///    `<pc> <mnemonic> ` and what the site holds ([`Seen`]'s `Display`).
/// 4. With `only`, that function alone: `fn<i> <label> no record` when no
///    recording reached it, and `fn<i> no such function` when the module
///    has none.
///
/// Each word is read from the run's recordings and the functions' records:
/// a kind, a shape or a callee the observer did not write is not printed.
/// The text is for people and for cig-cherry's own tools. It is not a public
/// format and may change with any release.
pub(crate) fn print(
    recordings: Option<&Recordings>,
    program: &Program,
    only: Option<usize>,
    out: &mut dyn std::io::Write,
) -> std::io::Result<()> {
    let made = recordings.map_or(0, Recordings::made);
    match recordings.map(Recordings::w) {
        None => writeln!(out, "feedback: recordings={made} steps=-")?,
        Some(WHOLE) => writeln!(out, "feedback: recordings={made} steps=all")?,
        Some(w) => writeln!(out, "feedback: recordings={made} steps={w}")?,
    }
    let label = |i: usize| {
        let head = program.heads.get(i);
        head.and_then(|h| h.label.as_deref()).unwrap_or("-")
    };
    let recorded = |i: usize| {
        let proto = program.funcs.get(i)?;
        Some((proto, proto.record.get()?))
    };
    let Some(i) = only else {
        for i in 0..program.heads.len() {
            if let Some((proto, record)) = recorded(i) {
                print_function(i, label(i), proto, record, out)?;
            }
        }
        return Ok(());
    };
    if i >= program.heads.len() {
        return writeln!(out, "fn{i} no such function");
    }
    match recorded(i) {
        Some((proto, record)) => print_function(i, label(i), proto, record, out),
        None => writeln!(out, "fn{i} {} no record", label(i)),
    }
}

/// One function of [`print`]: its line, and a line for each pc that saw something.
fn print_function(
    index: usize,
    label: &str,
    proto: &Proto,
    record: &Record,
    out: &mut dyn std::io::Write,
) -> std::io::Result<()> {
    let state = if record.started() {
        "started"
    } else {
        "reached"
    };
    writeln!(out, "fn{index} {label} {state}")?;
    for (pc, seen) in record.sites() {
        let instr = proto.code.get(pc).and_then(Option::as_ref);
        let mnemonic = instr.map_or("-", |d| d.op.mnemonic());
        writeln!(out, "  {pc} {mnemonic} {seen}")?;
    }
    Ok(())
}

/// Why a run's records are no profile ([`profile`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NoProfile {
    /// The module was loaded without its hash and nothing else gave one,
    /// and every index and pc of a profile is some one module's.
    NoHash,
    /// The module numbers a function, or a function a pc, past 32 bits.
    Numbering,
}

impl std::fmt::Display for NoProfile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            NoProfile::NoHash => "the module has no hash",
            NoProfile::Numbering => "the module numbers a function or an instruction past 32 bits",
        })
    }
}

/// What a profile's `window` says of a recording that lasted `steps` steps:
/// the steps as they are, and 0 for one that lasted the whole run
/// ([`WHOLE`]). A recording lasts one step at least
/// ([`Recordings::lasting`]), so 0 says nothing else.
pub(crate) fn window(steps: u64) -> u64 {
    match steps {
        WHOLE => 0,
        steps => steps,
    }
}

/// A run's records as a profile: what `cig __feedback --profile` writes,
/// in the bytes [`Profile::to_bytes`] gives it. It is read from what
/// [`print`] is read from, so the two say the same of a run; this one says
/// it of every function that has a record.
///
/// - **`module`** is the module's own hash: the program's, when it was
///   opened from its bytes, and else `lowered`, the hash in the header of
///   the bytes it was lowered to (`cig_bytecode::module_hash`), which is
///   the hash a run that opens those bytes finds. The run that lowers a
///   script holds its module as the lowering loaded it, without the hash,
///   and has the bytes; both loaders number the functions and the pcs
///   alike, so the profile of that run is the profile of the kept module.
///   With neither there is no profile ([`NoProfile::NoHash`]): an index
///   and a pc mean nothing for another module, and nothing else says
///   which this one is.
/// - **`quantum` and `warm` are 0:** the run took no samples.
/// - **`window`** is the steps one recording of the run lasted, and 0 for
///   the whole run ([`window`]).
/// - **It was never judged and no maker is named:** the profile is of
///   this run and of no kept file, and holds no mark. It is in the
///   form a compiler is handed (`Profile::for_compiler` changes nothing
///   in it).
/// - **Every function that has a record is written,** one with no site
///   too: its bucket [`profile::Bucket::Reached`], as no sample was taken
///   in it, not settled, with no lost build, no loop and no mark. The
///   format has no place for [`Record::started`], which says where this
///   run's recording began and nothing a later run or a compiler reads.
/// - **Every pc that saw something is a site,** and a pc that saw nothing
///   is none ([`site`]).
///
/// The profile says no more than the run saw, and holds nothing its
/// writer refuses for what a script did: where the format has no bytes
/// for a thing a site holds, the thing is left out and the site's mark
/// says it saw more than it keeps.
pub(crate) fn profile(
    recordings: &Recordings,
    program: &Program,
    lowered: Option<[u8; 32]>,
) -> Result<Profile, NoProfile> {
    let module = program.hash.or(lowered).ok_or(NoProfile::NoHash)?;
    let window = window(recordings.w());
    Ok(Profile {
        functions: recorded(program)?,
        ..Profile::new(module, 0, window, 0)
    })
}

/// Every function of `program` that has a record, ascending by index, as a
/// profile holds one a recording reached: its sites ([`site`]), the bucket
/// [`profile::Bucket::Reached`], not settled, no loop and no mark.
fn recorded(program: &Program) -> Result<Vec<profile::Function>, NoProfile> {
    let mut functions = Vec::new();
    for i in 0..program.heads.len() {
        let Some(record) = program.funcs.get(i).and_then(|proto| proto.record.get()) else {
            continue;
        };
        let index = u32::try_from(i).map_err(|_| NoProfile::Numbering)?;
        let mut sites = Vec::new();
        for (pc, seen) in record.sites() {
            let pc = u32::try_from(pc).map_err(|_| NoProfile::Numbering)?;
            if let Some(seen) = site(seen) {
                sites.push(profile::Site { pc, seen });
            }
        }
        functions.push(profile::Function {
            sites,
            ..profile::Function::new(index, profile::Bucket::Reached)
        });
    }
    Ok(functions)
}

/// What a profile keeps of what one pc saw. `None` for a pc that saw
/// nothing, which has no site: [`Seen::Nothing`], operands whose two sets
/// are both empty, a call with no callee and no mark, and a method call
/// whose receiver's set is empty (a set is empty when every value there
/// had a tag the lattice has no member for).
///
/// - **Operands** are their two sets, as they are, and how the lists lay.
/// - **A field's shapes** are each its keys, first to last
///   ([`shape::keys`]), in the order the site saw them (the writer sorts
///   them). A shape the format has no bytes for is left out and the mark
///   set ([`keys_of`]), and so is one past [`profile::MAX_SHAPES`] and one
///   whose keys a shape before it has. The mark the run set stays set.
/// - **A call** keeps its callees, and [`NO_CALLEE`] is none; its mark is
///   the run's.
/// - **A method call** keeps the receiver's set and how the lists lay: the slot
///   is a row of this build's tables.
fn site(seen: Seen) -> Option<profile::Seen> {
    let kept = match seen {
        Seen::Nothing => return None,
        Seen::Operands { left, right, lists } => {
            if left.is_empty() && right.is_empty() {
                return None;
            }
            profile::Seen::Operands { left, right, lists }
        }
        Seen::Field { shapes, mut more } => {
            let mut kept: Vec<Vec<String>> = Vec::new();
            for shape in shapes.into_iter().filter(|s| *s != shape::NONE) {
                match keys_of(shape) {
                    Some(keys) if kept.len() < profile::MAX_SHAPES && !kept.contains(&keys) => {
                        kept.push(keys);
                    }
                    _ => more = true,
                }
            }
            if kept.is_empty() && !more {
                return None;
            }
            profile::Seen::Field { shapes: kept, more }
        }
        Seen::Call { callees, more } => {
            if callees == NO_CALLEES && !more {
                return None;
            }
            let kept = callees.into_iter().filter(|c| *c != NO_CALLEE);
            let mut callees: Vec<u32> = kept.map(u32::from).collect();
            callees.sort_unstable();
            profile::Seen::Call { callees, more }
        }
        Seen::Method {
            receiver, lists, ..
        } => {
            if receiver.is_empty() {
                return None;
            }
            profile::Seen::Method { receiver, lists }
        }
    };
    Some(kept)
}

/// A shape as a profile keeps it: its keys, first to last. The shape of a
/// map with no key ([`shape::EMPTY`]) is the empty list. `None` for a shape
/// the format has no bytes for: one with a key that is empty or longer than
/// [`profile::MAX_KEY`] (a script can write both), and one whose keys this
/// run cannot say (any other shape [`shape::keys`] gives no key of).
fn keys_of(shape: u32) -> Option<Vec<String>> {
    let keys = shape::keys(shape);
    if keys.is_empty() && shape != shape::EMPTY {
        return None;
    }
    if keys
        .iter()
        .any(|key| key.is_empty() || key.len() > profile::MAX_KEY)
    {
        return None;
    }
    Some(keys.iter().map(|key| key.to_string()).collect())
}

// ----- samples: which functions a run is in, and what it keeps (decision 0004) -----

/// The steps that one count of a sample stands for (decision 0004, section 1).
/// A run's first samples lie so far apart: a prime just under 2^11. A loop whose
/// period divides the distance is sampled at the same statement every time; a
/// prime has no such loop shorter than itself, and the same run still takes the
/// same samples.
pub(crate) const QUANTUM: u64 = 2_039;
/// The steps between two samples otherwise, and to the first one: a prime just
/// under 2^14. Such a sample counts [`COUNTS`].
pub(crate) const APART: u64 = 16_381;
/// What a sample counts that stands for [`APART`] steps.
pub(crate) const COUNTS: u32 = 8;
/// So many samples lie [`QUANTUM`] steps apart, behind the first one: half a
/// million steps, a few milliseconds more than it takes a run to ask a compiler.
pub(crate) const NEARS: u32 = 288;
/// The counts of one run that make a function warm: it's looked at, and it's
/// among what a run asks a compiler about while it runs.
pub(crate) const WARM: u32 = 4;
/// The counts of one run that make a function worth a profile: a run that ends
/// keeps one only where a function took so many, 65,000 steps of its own. Most
/// scripts have none, and a profile is a file to write and to read.
pub(crate) const KEPT: u32 = 32;

/// What a run has asked the tin about its kept profile.
#[derive(Default)]
enum Kept {
    /// Nothing yet: no function has turned warm.
    #[default]
    NotAsked,
    /// No profile is kept for this run: its script is no plain file.
    Never,
    /// What the tin held when the run asked, which it does once.
    Read(Option<Profile>),
}

/// A run's samples: the one table a run makes, at its first sample.
#[derive(Default)]
pub(crate) struct Samples {
    /// One count a function of the run's program.
    by_function: Vec<u32>,
    /// Beside it: how many recordings the run has asked for at a sample
    /// of this function, where it asks at all ([`Asks`]).
    asks: Vec<Asks>,
    /// One count a `steps` instruction a sample fell at, ascending by
    /// its key: the function's index in the high half, the pc in the low.
    by_pc: Vec<(u64, u32)>,
    /// Where in `by_pc` the last sample was counted.
    last: usize,
    /// The samples credited to no function: one of another program's
    /// function, and one taken with no frame.
    none: u32,
    /// The samples credited to a function of the run's program.
    pub(super) taken: u64,
    /// The kept profile, once the run has asked for it.
    kept: Kept,
    /// What it asks a compiler while it runs, and what came of it.
    pub(super) asking: super::asking::Asking,
}

/// What a run asks of one of its functions.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
enum Asks {
    /// Nothing decided: the function is not warm yet.
    #[default]
    Open,
    /// Nothing more: the kept profile calls it settled, or has no room
    /// for it. Where the run goes further than the runs before it did, in
    /// the function or at a place of it, it is opened again ([`warm`]).
    Nothing,
    /// To be recorded at its fourth sample and at each doubling after it,
    /// so many of which have been asked for ([`windows`]), and at a place
    /// that turns warm with no recording there yet ([`been_at`]).
    Recordings(u32),
}

/// How many recordings a function is due after `n` samples: one at
/// [`WARM`] of them, and one more at each doubling. The windows lie over
/// the whole of a run by its length: a function that parses, then sorts,
/// then prints is seen doing each.
///
/// `n` samples are never due more than `n / WARM` windows, so however many
/// functions are warm, these come to under [`W`] recorded steps in each
/// `WARM * QUANTUM`, 0.4% of the run's; the windows of places that no
/// recording has been at ([`been_at`]) have the same bound, and one window
/// covers the places of a loop. A fixed number a run would do harm: with
/// two functions due five each and eight to give, neither would ever have
/// all of its own, and no run of the script would settle either.
fn windows(n: u32) -> u32 {
    (n / WARM).checked_ilog2().map_or(0, |k| k + 1)
}

impl Samples {
    /// The samples function `func` took.
    #[cfg(test)]
    pub(crate) fn of(&self, func: usize) -> u32 {
        self.by_function.get(func).copied().unwrap_or(0)
    }

    /// The samples that fell at the `steps` instruction at `pc` of `func`.
    pub(crate) fn at(&self, func: usize, pc: u32) -> u32 {
        let key = pc_key(func, pc);
        let at = self.by_pc.binary_search_by_key(&key, |e| e.0);
        at.ok().and_then(|i| self.by_pc.get(i)).map_or(0, |e| e.1)
    }

    /// The samples credited to no function.
    #[cfg(test)]
    pub(crate) fn none(&self) -> u32 {
        self.none
    }

    /// Every sample the run took.
    #[cfg(test)]
    pub(crate) fn all(&self) -> u64 {
        let credited: u64 = self.by_function.iter().map(|n| u64::from(*n)).sum();
        credited + u64::from(self.none)
    }

    /// A function of the run took `counts` or more.
    fn any_took(&self, counts: u32) -> bool {
        self.by_function.iter().any(|n| *n >= counts)
    }

    /// The instructions of the functions that are warm: what a compiler is asked about, and
    /// what it takes goes with them.
    pub(super) fn warm_code(&self, program: &Program) -> u64 {
        let warm = self
            .by_function
            .iter()
            .enumerate()
            .filter(|(_, n)| **n >= WARM);
        let long = warm.filter_map(|(func, _)| Some(program.funcs.get(func)?.code.len()));
        long.map(|n| n as u64).sum()
    }

    /// The `steps` instructions of `func` that took a sample, each with
    /// the power-of-two bucket of its samples, ascending by pc.
    fn loops_of(&self, func: usize) -> Vec<profile::Loop> {
        let (from, to) = (pc_key(func, 0), pc_key(func, u32::MAX));
        self.by_pc
            .iter()
            .filter(|(key, _)| (from..=to).contains(key))
            .map(|(key, n)| profile::Loop {
                pc: (*key & u64::from(u32::MAX)) as u32,
                bucket: bucket_of(*n),
            })
            .collect()
    }

    fn set(&mut self, func: usize, asks: Asks) {
        if let Some(slot) = self.asks.get_mut(func) {
            *slot = asks;
        }
    }

    /// The run asked for every recording `func` was due by its samples,
    /// and it was due one: what it holds of the function is all a run of
    /// this length sees of it.
    fn seen_whole(&self, func: usize) -> bool {
        let n = self.by_function.get(func).copied().unwrap_or(0);
        matches!(self.asks.get(func), Some(Asks::Recordings(asked)) if *asked >= windows(n))
    }
}

/// The key of a (function, pc) in [`Samples::by_pc`].
fn pc_key(func: usize, pc: u32) -> u64 {
    ((func as u64) << 32) | u64::from(pc)
}

/// The power-of-two bucket of `n` samples, one at least: the `k` with
/// `2^k <= n < 2^(k+1)` (`profile::Bucket::Samples`).
fn bucket_of(n: u32) -> u8 {
    (31 - n.max(1).leading_zeros()) as u8
}

/// Arm a `cig run`'s samples (decision 0004): `program` is the module the
/// run starts on the VM, and `module` its hash, which its kept profile is
/// found by. The caller has asked the setting, the rights, and whether the
/// module is kept in the tin; nothing is allocated, read or opened here.
pub(crate) fn sample_run(interp: &mut Interp, program: &Rc<Program>, module: [u8; 32]) {
    let apart = Apart {
        far: (APART, COUNTS),
        near: (QUANTUM, 1),
        nears: NEARS,
    };
    interp.arm_samples((QUANTUM, apart), Rc::as_ptr(program) as usize, module);
}

/// One sample (decision 0004, section 1), taken by the cold function of a
/// machine after the budget's own logic ([`super::Machine`]'s
/// `steps_at_the_stop`): `frames` are that machine's, the function on top is
/// sampled, `program` is the program it runs, and `pc` the pc of the `steps`
/// instruction the sample fell at. The next sample point is set from the
/// count. A sample of another program's function, or with no frame, is
/// credited to none and counted.
///
/// From a function's [`WARM`]th sample on the run looks whether to record
/// it ([`warm`]): at each doubling of its samples, and at those of a place
/// of it, where one `steps` instruction takes its [`WARM`]th.
///
/// And at each of them a run that may ask a compiler looks whether it is
/// time to, or whether an answer is there ([`super::asking`]).
pub(super) fn sample(interp: &mut Interp, program: &Rc<Program>, frames: &[Frame], pc: u32) {
    let func = frames.last().map(|f| f.func as usize);
    #[cfg(test)]
    SAMPLING.with(|s| {
        if let Some(plan) = s.borrow_mut().as_mut() {
            plan.at.push((interp.steps(), func, pc));
        }
    });
    let counts = interp.sample_from_here();
    let own = Rc::as_ptr(program) as usize == interp.sampled_program();
    let table = interp.samples.get_or_insert_with(Default::default);
    let Some(func) = func.filter(|_| own) else {
        table.none = table.none.saturating_add(counts);
        return;
    };
    credit(interp, program, frames, (func, pc, counts));
}

/// A sample of function `func` of the run's program, which counts no step:
/// builtins had the bytecode run it a quantum of times since the last one.
///
/// `people.sort_by(pack(p) => [p.city, p.name])` may be all that a script does,
/// and the count of steps stands still for all of it: no sample fell in the
/// function, and it stayed on the bytecode for ever. So each call counts as a
/// step does, and the sample is at the function's first instruction. (Where it
/// is called by a function of the script, that one's samples say how often.)
pub(super) fn sample_of_calls(interp: &mut Interp, program: &Rc<Program>, func: usize) {
    // In a part of the run for which all native code is off it says nothing, as any other
    // does ([`super::Machine`]'s `steps_at_the_stop`).
    if !super::trying::has_all_off(interp) {
        interp.samples.get_or_insert_with(Default::default);
        let counts = interp.sample_of_calls();
        credit(interp, program, &[], (func, 0, counts));
    }
}

/// A sample that counts `counts` fell in function `func` of the run's program at the
/// instruction at `pc`.
fn credit(
    interp: &mut Interp,
    program: &Rc<Program>,
    frames: &[Frame],
    (func, pc, counts): (usize, u32, u32),
) {
    let Some(table) = interp.samples.as_deref_mut() else {
        return;
    };
    if table.by_function.len() <= func {
        // The table is made at the run's first sample in its program.
        let functions = program.heads.len().max(func.saturating_add(1));
        table.by_function.resize(functions, 0);
        table.asks.resize(functions, Asks::Open);
    }
    table.taken += u64::from(counts);
    let mut count = 0;
    if let Some(n) = table.by_function.get_mut(func) {
        *n = n.saturating_add(counts);
        count = *n;
    }
    // A loop is sampled at few of its `steps`, and often at the one the
    // sample before it fell at: that one is looked at first.
    let key = pc_key(func, pc);
    if !matches!(table.by_pc.get(table.last), Some(e) if e.0 == key) {
        table.last = match table.by_pc.binary_search_by_key(&key, |e| e.0) {
            Ok(at) => at,
            Err(at) => {
                table.by_pc.insert(at, (key, 0));
                at
            }
        };
    }
    let mut here = 0;
    if let Some(e) = table.by_pc.get_mut(table.last) {
        e.1 = e.1.saturating_add(counts);
        here = e.1;
    }
    // A count passes a power of two, or gets there, with this sample.
    let doubled = |n: u32| n >= WARM && bucket_of(n) > bucket_of(n - counts.min(n - 1));
    let look = match table.asks.get(func) {
        Some(Asks::Nothing) => doubled(count) || (here >= WARM && here - counts.min(here) < WARM),
        Some(Asks::Recordings(asked)) => *asked < windows(count) || doubled(here),
        _ => count >= WARM,
    };
    if look {
        warm(interp, program, func, pc);
    }
    #[cfg(test)]
    super::asking::comes_in_tests(program, interp.samples.as_deref().map_or(0, |t| t.taken));
    if interp.asks.is_some() {
        super::asking::at_a_sample(interp, program, frames);
    }
}

/// The steps function `func` took on its bytecode in this run, as its samples
/// have them.
pub(super) fn steps_on_bytecode(interp: &Interp, func: usize) -> u64 {
    let taken = interp
        .samples
        .as_deref()
        .and_then(|table| table.by_function.get(func));
    let quantum = interp.sampling().map_or(0, |(quantum, _, _)| quantum);
    quantum.saturating_mul(taken.copied().unwrap_or(0).into())
}

/// How the kept profile says the trial of function `func` stands, for a run
/// whose entry holds that function's body to be tried (decision 0023). The
/// kept profile is read here where the run has not read it.
///
/// `None` where an answer of this run could not be kept, and the function
/// then stays on its bytecode untried: no profile is kept for this run, or
/// the native code the run has was not built from the kept profile as it
/// stands (another run changed the profile since, and the next question
/// replaces the entry). A mark of another compiler than the one that made
/// the entry says nothing of this entry's code: never tried.
///
/// **The trial's own answer is no change.** The run after the one that
/// tried finds the entry that was tried and a profile that says yes or no,
/// which is not what the entry was built from. So the profile is held to
/// the entry with this function's trial taken out, and what the trial said
/// is the word that is given.
pub(super) fn kept_tried(interp: &mut Interp, func: usize) -> Option<profile::Tried> {
    let built = super::asking::built(interp)?;
    if !read_once(interp) {
        return None;
    }
    let table = interp.samples.as_deref()?;
    let Kept::Read(kept) = &table.kept else {
        return None;
    };
    let from = table.asking.about.as_ref().or(kept.as_ref())?;
    let index = u32::try_from(func).ok()?;
    let mut before = from.clone();
    let mut said = profile::Tried::Never;
    if let Some(record) = before.functions.iter_mut().find(|f| f.index == index) {
        said = std::mem::take(&mut record.tried);
    }
    let handed = crate::burn::profiles::handed(&before, &built.maker)?;
    if handed.hash != built.profile {
        return None;
    }
    match from.maker == built.maker {
        true => Some(said),
        false => Some(profile::Tried::Never),
    }
}

/// The function a try would be of (decision 0023), with the steps it did on
/// its bytecode in this run: the one that did the most, of those that did a
/// fiftieth of the run's steps or more, have no native code in what the run
/// holds, and have no answer in their mark in `stands`, the kept profile as
/// it stands after the run. `None` for a run that took no sample.
///
/// **A mark is believed only where it is of the compiler that would be
/// asked** (`believed`, its maker; `None` where that is not known). A mark
/// of another compiler says what that one's code did. Nothing drops it
/// until a run has something to write, so a yes or a no of a compiler that
/// was replaced would keep the function from ever being asked about again.
/// Where the maker is not known no mark is believed, and the process that
/// keeps the answer looks again ([`crate::cherry::try_unasked_as`]).
pub(crate) fn refused_and_hot(
    interp: &Interp,
    program: &Program,
    stands: &Profile,
    believed: Option<[u8; 32]>,
) -> Option<(u32, u64)> {
    let table = interp.samples.as_deref()?;
    let (quantum, _, _) = interp.sampling()?;
    let least = (interp.steps() / 50).max(1);
    let answered = |func: usize| {
        let record = stands.functions.iter().find(|f| f.index as usize == func);
        believed == Some(stands.maker) && record.is_some_and(|f| f.tried.answer().is_some())
    };
    let each = table.by_function.iter().enumerate();
    each.map(|(func, samples)| (func, quantum.saturating_mul(u64::from(*samples))))
        .filter(|(func, on)| *on >= least && !program.has_code_for(*func) && !answered(*func))
        // The most steps, and of two that did as many the first.
        .max_by_key(|(func, on)| (*on, std::cmp::Reverse(*func)))
        .and_then(|(func, on)| Some((u32::try_from(func).ok()?, on)))
}

/// What a run's trial of the function its entry held to be tried leaves in
/// the kept profile, over what the profile said before (`was`): its answer,
/// or one run more that began a trial and had none. `None` where the run
/// has nothing to add: it went by the profile's own answer, the trial is
/// still on, or the run never came to it.
fn tried_mark(stands: super::trying::Stands, was: profile::Tried) -> Option<profile::Tried> {
    use super::trying::Stands;
    let now = match stands {
        Stands::Came { faster: true, .. } => profile::Tried::Yes,
        // A function that cannot be tried is not asked about again.
        Stands::Came { faster: false, .. } | Stands::CannotBe => profile::Tried::No,
        Stands::Unanswered => was.unanswered_once_more(),
        Stands::Began | Stands::Held(_) => return None,
    };
    (now > was).then_some(now)
}

/// A sample fell in `func`, which is warm, at the `steps` at `pc`: is it to
/// be recorded now?
///
/// The first time any function of the run turns warm the kept profile is
/// read, once ([`read_once`]). What it says of the function decides:
///
/// - **settled,** and the run is where the runs before it were, at a place
///   the profile saw warm and after no more samples of the function than
///   its bucket holds: nothing is asked of it;
/// - **settled, and the run goes further:** four samples at a `steps` that
///   no run before it spent as many at, or more samples of the function
///   than any run took. What it does there no run has recorded. The
///   function is recorded as if it were not settled;
/// - **no room for it** ([`crate::burn::profiles::full`]): nothing is asked;
///   what was found would be dropped again;
/// - otherwise it is recorded at its fourth sample, and once more at each
///   doubling of them ([`windows`]); and at a place that turns warm where
///   no recording of this run has been ([`been_at`]). One that is due
///   while another is asked for is asked for at a later sample.
#[cold]
#[inline(never)]
fn warm(interp: &mut Interp, program: &Program, func: usize, pc: u32) {
    if !read_once(interp) {
        return;
    }
    let armed = interp.sampling();
    let window = recording_steps();
    let Some(table) = interp.samples.as_deref_mut() else {
        return;
    };
    let kept = kept_for(&table.kept, armed, window);
    let index = u32::try_from(func).ok();
    let record = kept.and_then(|k| k.functions.iter().find(|f| Some(f.index) == index));
    let count = table.by_function.get(func).copied().unwrap_or(0);
    let here = table.at(func, pc);
    let asked = match table.asks.get(func) {
        Some(Asks::Recordings(asked)) => *asked,
        _ => {
            let further = |r: &profile::Function| {
                let known = |l: &profile::Loop| l.pc == pc && l.bucket >= bucket_of(WARM);
                profile::Bucket::Samples(bucket_of(count)) > r.bucket
                    || (here >= WARM && !r.loops.iter().any(known))
            };
            let nothing = match record {
                Some(r) => r.settled && !further(r),
                None => kept.is_some_and(crate::burn::profiles::full),
            };
            if nothing {
                table.set(func, Asks::Nothing);
                return;
            }
            table.set(func, Asks::Recordings(0));
            0
        }
    };
    let due = windows(count);
    let recordings = interp
        .recordings
        .get_or_insert_with(|| Box::new(Recordings::lasting(window)));
    let new_place = here >= WARM && !been_at(program, func, pc);
    if recordings.live() || (asked >= due && !new_place) {
        return;
    }
    // The window it is in now stands for any it was due before this one.
    recordings.wanted = Some(func);
    if let Some(table) = interp.samples.as_deref_mut() {
        table.set(func, Asks::Recordings(due));
    }
    ask(interp);
}

/// The kept profile of a run, where it was measured as this run measures.
/// One measured with other values says nothing of this run's functions:
/// `profiles::keep` puts this run's in its place.
fn kept_for(kept: &Kept, armed: Option<(u64, usize, [u8; 32])>, window: u64) -> Option<&Profile> {
    let Kept::Read(Some(kept)) = kept else {
        return None;
    };
    let (quantum, _, _) = armed?;
    let quantum = u32::try_from(quantum).ok()?;
    kept.measured_with(quantum, self::window(window), WARM)
        .then_some(kept)
}

/// The steps one recording a sample asks for lasts: [`W`].
fn recording_steps() -> u64 {
    #[cfg(test)]
    if let Some(w) = SAMPLING.with(|s| s.borrow().as_ref().map(|plan| plan.w)) {
        return w;
    }
    W
}

/// The run's records as a profile measured as a sampled run measures:
/// every function a recording reached, with its sites.
fn run_sites(program: &Program, module: [u8; 32], quantum: u64, window: u64) -> Option<Profile> {
    Some(Profile {
        functions: recorded(program).ok()?,
        ..Profile::new(
            module,
            u32::try_from(quantum).ok()?,
            self::window(window),
            WARM,
        )
    })
}

/// The calls of one place that say something of it: so many go into machine code from the
/// bytecode for a millisecond of a run.
const OFTEN: u32 = 4_096;

/// Which calls of `proto` went into machine code from the bytecode, and how often, as a
/// profile has them: those that did so [`OFTEN`].
///
/// A loop that does nothing but call what is hot has hardly a sample. `for i in 0..n { step() }`
/// counts two steps a turn, and `step` a hundred. So `step` was machine code, and the loop went
/// into it from the bytecode in each turn, for ten times what the call costs otherwise.
fn into_code(proto: &Proto) -> Vec<profile::Loop> {
    let counted = proto.into_code.get().into_iter().flat_map(|all| all.iter());
    let counted = (0u32..).zip(counted.map(std::cell::Cell::get));
    counted
        .filter(|(_, times)| *times >= OFTEN)
        .map(|(pc, times)| profile::Loop {
            pc,
            bucket: bucket_of(times),
        })
        .collect()
}

/// The run asks for its kept profile, once: at the first function that
/// turns warm, or at its end where native code left a mark and no function
/// did. `false` where no profile is kept for this run: its script is no
/// plain file, or is named through a descriptor ([`plain_script`]: a
/// pipe, a process substitution, standard input), so it is a text for one
/// run; or the tin cannot be written, so every run would be a first run.
/// Such a run takes no further sample.
fn read_once(interp: &mut Interp) -> bool {
    let Some((_, _, module)) = interp.sampling() else {
        return false;
    };
    let table = interp.samples.get_or_insert_with(Default::default);
    match table.kept {
        Kept::Read(_) => return true,
        Kept::Never => return false,
        Kept::NotAsked => {}
    }
    table.kept = read_kept(interp.script_path.as_deref(), &module);
    if matches!(table.kept, Kept::Never) {
        interp.stop_sampling();
        return false;
    }
    true
}

/// What the tin keeps for `module`, the module of the script at `script`.
/// A test's plan gives its own and reads no tin.
fn read_kept(script: Option<&std::path::Path>, module: &[u8; 32]) -> Kept {
    #[cfg(test)]
    {
        let planned = SAMPLING.with(|s| {
            s.borrow_mut().as_mut().map(|plan| {
                plan.reads += 1;
                plan.kept.clone()
            })
        });
        if let Some(kept) = planned {
            return Kept::Read(kept);
        }
    }
    if !script.is_some_and(plain_script) || !crate::burn::profiles::writable() {
        return Kept::Never;
    }
    Kept::Read(crate::burn::profiles::read(module))
}

/// The script at `path` is one a later run can be given again: a plain
/// file (links followed), and not one named through a descriptor
/// ([`crate::script::names_a_descriptor`]), which is standard input or a
/// substitution whatever lies behind it: a pipe, or a file the shell made
/// for one command's text.
fn plain_script(path: &std::path::Path) -> bool {
    !crate::script::names_a_descriptor(path)
        && std::fs::metadata(path).is_ok_and(|m| m.file_type().is_file())
}

/// What the native entry a run attached says it was built from and by: the
/// hash of the profile bytes its compiler was handed, and that compiler
/// (the entry's header, decision 0007, points 2 and 12).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Built {
    pub(crate) profile: [u8; 32],
    pub(crate) maker: [u8; 32],
}

/// What a sampled run found, when that is more than the kept profile it
/// read holds: the profile to hand to `profiles::keep`. `None` for a run
/// with nothing new, which is every run that took no sample and whose
/// native code left no mark; such a run reads nothing here.
///
/// - **A warm function** ([`WARM`] samples or more): the power-of-two
///   bucket of its samples, the bucket of each of its `steps`
///   instructions a sample fell at, its sites, and `settled` where the
///   run asked for every recording the function was due
///   ([`Samples::seen_whole`]). That is a claim: `profiles::keep` writes
///   it only where the function's record in the file has the sites and
///   the marks it had, so a run settles a function when all it saw of it,
///   first window to last, was there already.
/// - **A function a recording reached:** its sites, as `cig __feedback`
///   writes them ([`recorded`]).
/// - **The marks of the bodies that ran** (`built` is the entry they are
///   of), only where that entry was built from the kept profile as the
///   run read it (`profiles::handed` of it has the hash in the entry's
///   header): a resume point the give-up rule closed, a pc that took a
///   window of leaves on a guess or more, and `lost` one above the kept
///   count for a function a point of which closed. An entry built from
///   another profile, or from none, says nothing of a build from this
///   one. `maker` is named only where there is a mark.
/// - **The trial of a function the compiler's rule refused,** where the
///   entry held its body to be tried and the run came to it
///   ([`super::trying::refused`]): yes or no, or one run more that began a
///   trial and had no answer, under the same condition as the other marks.
/// - **`judged` is not set:** it is the chooser's.
///
/// New is: a site or a wider set, a higher bucket of a warm function or
/// of a loop in one, a newly settled function, a mark. That is every way
/// what was read can differ once this is kept, the bound included
/// ([`crate::burn::profiles::would_change`]): a function the profile has
/// no room for is no news.
///
/// Beside it, whether the run agreed with the profile it read
/// ([`Outcome::agreed`](crate::burn::profiles::Outcome::agreed)), with a
/// function in it sampled `ask`'s count or more
/// ([`ask_bucket`](crate::burn::profiles::ask_bucket)): what a run that has
/// nothing to keep can still say.
pub(crate) fn found(
    interp: &mut Interp,
    program: &Rc<Program>,
    built: Option<&Built>,
    ask: u8,
) -> Option<Found> {
    found_from(interp, program, built, (ask, WARM))
}

/// The same at a run's end: of the functions that are worth a profile ([`KEPT`]). One that has
/// asked a compiler while it ran has shown that already, and all that was warm in it is kept.
pub(crate) fn found_at_the_end(
    interp: &mut Interp,
    program: &Rc<Program>,
    built: Option<&Built>,
    ask: u8,
) -> Option<Found> {
    let least = match super::asking::told(interp) {
        [] => KEPT,
        _ => WARM,
    };
    found_from(interp, program, built, (ask, least))
}

/// The same, with every function that took a sample at all: what the last question for a while
/// is about. Where the run's native code came halfway, a function that is hot in the next run
/// from its beginning may have had two samples in this one. That's too few to look for in each
/// run, since it's another function each time.
pub(crate) fn found_at_all(
    interp: &mut Interp,
    program: &Rc<Program>,
    built: Option<&Built>,
    ask: u8,
) -> Option<Found> {
    found_from(interp, program, built, (ask, 1))
}

/// A leave of machine code costs what some eighty steps in it do (`otmof-ops/cig-compile`'s
/// decision 0010: 756 instructions). So one in so many steps is less than a hundredth of a run.
const SELDOM: u64 = 10_000;

/// Whether `leaves` on a guess at one place are worth a mark in the profile, in a run of so many
/// `steps`. A mark costs a build, and the next one asks there in each turn what this one takes
/// for granted. What seldom comes, as the null at the end of each text that a parser reads, is
/// cheaper as a leave.
fn costs_something(leaves: u64, steps: u64) -> bool {
    leaves >= profile::LEFT_WINDOW.max(steps / SELDOM)
}

/// What the run found of the functions that took `least` samples or more, as [`found`] says.
fn found_from(
    interp: &mut Interp,
    program: &Rc<Program>,
    built: Option<&Built>,
    (ask, least): (u8, u32),
) -> Option<Found> {
    let marks = match built {
        Some(_) => program.native_marks(),
        None => Vec::new(),
    };
    let steps = interp.steps();
    let costs = |n: u64| costs_something(n, steps);
    let leaves = |m: &super::native::Marks| m.left.iter().any(|(_, n)| costs(*n));
    let marked = marks.iter().any(|m| !m.closed.is_empty() || leaves(m));
    let warm = interp.samples.as_deref();
    let warm = warm.is_some_and(|table| table.any_took(least.max(WARM)));
    let calls =
        || (0..program.heads.len()).filter_map(|i| Some((i, into_code(program.funcs.get(i)?))));
    let calls: Vec<(usize, Vec<profile::Loop>)> = match program.native_loaded() {
        true => calls().filter(|(_, at)| !at.is_empty()).collect(),
        false => Vec::new(),
    };
    let outside = { calls.iter() }
        .filter(|(func, _)| !program.has_code_for(*func))
        .flat_map(|(func, at)| at.iter().map(|call| (*func, call.pc)))
        .filter_map(|(func, pc)| Some((u32::try_from(func).ok()?, pc)))
        .collect();
    // What became of the function the entry held to be tried.
    let refused = built.and(super::trying::refused(interp));
    let tried = refused.is_some_and(|r| tried_mark(r.stands, profile::Tried::Never).is_some());
    if !(warm || marked || tried || !calls.is_empty()) || !read_once(interp) {
        return None;
    }
    let window = recording_steps();
    let (quantum, _, module) = interp.sampling()?;
    let table = interp.samples.as_deref()?;
    let Kept::Read(kept) = &table.kept else {
        return None;
    };
    let kept = kept.as_ref();
    let mut found = run_sites(program, module, quantum, window)?;
    let place = |functions: &mut Vec<profile::Function>, index: u32| {
        let at = functions.binary_search_by_key(&index, |f| f.index);
        at.unwrap_or_else(|at| {
            let new = profile::Function::new(index, profile::Bucket::Reached);
            functions.insert(at, new);
            at
        })
    };
    for (func, n) in table.by_function.iter().enumerate() {
        if *n < least {
            continue;
        }
        let index = u32::try_from(func).ok()?;
        let at = place(&mut found.functions, index);
        let Some(f) = found.functions.get_mut(at) else {
            continue;
        };
        f.bucket = profile::Bucket::Samples(bucket_of(*n));
        f.loops = table.loops_of(func);
        if let Some(proto) = program.funcs.get(func).filter(|proto| proto.uncounted) {
            f.loops = vec![profile::Loop {
                pc: 0,
                bucket: bucket_of(proto.called_back.get()),
            }];
        }
        let recordings = interp.recordings.as_deref();
        f.settled = table.seen_whole(func) && !recordings.is_some_and(|r| r.missed(func));
    }
    for (func, calls) in calls {
        let at = place(&mut found.functions, u32::try_from(func).ok()?);
        let Some(f) = found.functions.get_mut(at) else {
            continue;
        };
        for call in calls {
            match f.loops.iter_mut().find(|l| l.pc == call.pc) {
                Some(had) => had.bucket = had.bucket.max(call.bucket),
                None => f.loops.push(call),
            }
        }
        f.loops.sort_unstable_by_key(|l| l.pc);
    }
    // The profile the native code was made from: the one the run asked about,
    // where the code came while it ran, or the one it read.
    let from = table.asking.about.as_ref().or(kept);
    let stands = match (built, from) {
        (Some(built), Some(from)) => crate::burn::profiles::handed(from, &built.maker)
            .is_some_and(|handed| handed.hash == built.profile),
        _ => false,
    };
    if let (true, Some(built), Some(from)) = (stands, built, from) {
        for mark in &marks {
            let left: Vec<profile::Left> = mark
                .left
                .iter()
                .filter(|(_, n)| costs(*n))
                .filter_map(|(pc, n)| {
                    profile::Left::count_of(*n).map(|count| profile::Left { pc: *pc, count })
                })
                .collect();
            if mark.closed.is_empty() && left.is_empty() {
                continue;
            }
            let index = u32::try_from(mark.func).ok()?;
            let at = place(&mut found.functions, index);
            let Some(f) = found.functions.get_mut(at) else {
                continue;
            };
            f.left = left;
            f.closed.clone_from(&mark.closed);
            if !mark.closed.is_empty() {
                let lost = from.functions.iter().find(|k| k.index == index);
                let lost = lost.map_or(0, |k| k.lost);
                f.lost = lost.saturating_add(1).min(profile::LOST_MOST);
            }
        }
        // The trial of a function the compiler's rule refused: its answer,
        // or one run more that had none (decision 0023). The marks of
        // another compiler say nothing of this entry's code.
        if let Some(refused) = refused {
            let index = u32::try_from(refused.func).ok()?;
            let was = from.functions.iter().find(|k| k.index == index);
            let was = match from.maker == built.maker {
                true => was.map_or(profile::Tried::Never, |k| k.tried),
                false => profile::Tried::Never,
            };
            if let Some(now) = tried_mark(refused.stands, was) {
                let at = place(&mut found.functions, index);
                if let Some(f) = found.functions.get_mut(at) {
                    f.tried = now;
                }
            }
        }
        if found.marked() {
            found.maker = built.maker;
        }
    }
    // A function a recording passed and saw nothing in is no news.
    let has_some = |f: &profile::Function| {
        let is_warm = f.bucket != profile::Bucket::Reached;
        is_warm || !f.sites.is_empty() || !f.loops.is_empty() || f.marked()
    };
    found.functions.retain(has_some);
    let outcome = crate::burn::profiles::outcome(kept, &found, ask);
    Some(Found {
        news: outcome.news.then_some(found),
        agreed: outcome.agreed,
        outside,
    })
}

/// The kept profile as the run read it, with `news` in it: what a run that
/// asks while it runs asks about. `None` where it read none and has none.
pub(crate) fn stands(interp: &Interp, news: Option<&Profile>) -> Option<Profile> {
    let Kept::Read(kept) = &interp.samples.as_deref()?.kept else {
        return None;
    };
    match news {
        Some(news) => crate::burn::profiles::after(kept.as_ref(), news),
        None => kept.clone(),
    }
}

/// `stands`, the profile as it is with what the run found, holds something
/// that the native code the run has could not know, made from the profile the
/// run asked about last, or from the one it read: a function
/// it has none for that turned warm, or hotter; or, in any function, a place,
/// a type or a guess that lost.
///
/// That a function with native code ran longer on its bytecode is none of
/// these: another build of it would be the one there is.
pub(super) fn is_worth_another_build(interp: &Interp, program: &Program, stands: &Profile) -> bool {
    let Some(table) = interp.samples.as_deref() else {
        return true;
    };
    let known = match (&table.asking.about, &table.kept) {
        (Some(about), _) => about,
        (None, Kept::Read(Some(kept))) => kept,
        _ => return true,
    };
    stands.functions.iter().any(|now| {
        let Some(was) = known.functions.iter().find(|f| f.index == now.index) else {
            return !program.has_code_for(now.index as usize);
        };
        // A trial's answer is something learned: the build that is there
        // holds a body to be tried, and the next one holds the function for
        // good or not at all (decision 0023).
        let answered = now.tried.answer() != was.tried.answer();
        let learned =
            now.sites != was.sites || !crate::burn::profiles::same_marks(was, now) || answered;
        let hotter = now.bucket != was.bucket || now.loops != was.loops;
        learned || (hotter && !program.has_code_for(now.index as usize))
    })
}

/// What a run's samples and recordings came to ([`found`]).
pub(crate) struct Found {
    /// What there is to keep, where it is more than the run read.
    pub(crate) news: Option<Profile>,
    /// The kept profile as it stands after the run, where the run agreed
    /// with it and a function of it is hot.
    pub(crate) agreed: Option<Profile>,
    /// The calls that went into machine code all the time ([`into_code`]) from the bytecode of
    /// a function that has none itself: the function's index and the call's pc.
    pub(crate) outside: Vec<(u32, u32)>,
}

/// What a run that has ended says of itself, for `cig run
/// --explain-tiers` ([`told`]). Everything here is read from what the
/// run holds already: its samples, the kept profile it read, and what
/// its native code counted. Nothing is read from the tin.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Told {
    /// The run took samples: it was armed where it started on the VM.
    pub(crate) sampled: bool,
    /// The steps the run counted, the VM's and its native code's.
    pub(crate) steps: u64,
    /// What the run knows of its kept profile.
    pub(crate) profile: Profiled,
    /// The most samples one function took in this run.
    pub(crate) hottest: u32,
    /// The highest bucket of a function in the kept profile as the run
    /// read it, where it read one that holds a sampled function.
    pub(crate) kept_hottest: Option<u8>,
    /// Each function that was warm in this run or that the native code
    /// has something for, ascending by index.
    pub(crate) functions: Vec<Ran>,
}

/// What a run that has ended knows of its kept profile.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Profiled {
    /// It never asked for it: no function turned warm.
    #[default]
    NotRead,
    /// None is kept for this run: its script is no plain file, or the
    /// tin cannot be written.
    Never,
    /// It asked and there was none: this run's is the first.
    First,
    /// It read one and found something the profile did not hold: a
    /// site, a wider set, a hotter function or loop, a mark.
    Changed,
    /// It read one and found nothing new but that a function is
    /// settled: the run agreed with the runs before it.
    Settled,
    /// It read one and changes nothing of it.
    Same,
}

/// One function of a run that has ended ([`Told::functions`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Ran {
    /// Its index in the program: 0 is the top level.
    pub(crate) index: usize,
    /// Its name; `None` for the top level and for a lambda.
    pub(crate) name: Option<String>,
    /// The line it starts at, where the function was loaded in this
    /// run.
    pub(crate) line: Option<u32>,
    /// The samples it took in this run: each stands for a quantum of
    /// the VM's own steps.
    pub(crate) samples: u32,
    /// What the native code has for it and what came of that.
    pub(crate) native: Option<super::native::Did>,
    /// What the kept profile, as the run read it, holds against native
    /// code of it from earlier runs: the builds that lost, the resume
    /// points that closed, and the places a guess kept failing at.
    pub(crate) held: Option<(u8, usize, usize)>,
    /// What a trial of this run came to that had the function on its native
    /// code and on its bytecode in turns: the last, where a new build had it
    /// tried again.
    pub(crate) tried: Option<super::trying::Tried>,
    /// The native code the run has holds this function's body to be tried:
    /// the compiler's rule refused it, and a run times it all the same
    /// (decision 0023).
    pub(crate) to_try: bool,
    /// How that trial stands in this run, where the run came to it.
    pub(crate) refused: Option<super::trying::Stands>,
    /// How the kept profile, as the run read it, says a trial of the
    /// function stands.
    pub(crate) kept_tried: profile::Tried,
}

/// What the run that has ended in `interp` on `program` says of itself:
/// `found` is what [`found`] gave for it. The profile's state is of the
/// profile the run read and what the run found, before anything of it
/// is kept: a run that settles its profile says [`Profiled::Settled`].
pub(crate) fn told(interp: &Interp, program: &Program, found: Option<&Found>) -> Told {
    let table = interp.samples.as_deref();
    let kept = match table.map(|table| &table.kept) {
        Some(Kept::Read(kept)) => kept.as_ref(),
        _ => None,
    };
    let profile = match (table.map(|table| &table.kept), found) {
        (Some(Kept::Never), _) => Profiled::Never,
        (Some(Kept::Read(None)), _) => Profiled::First,
        (Some(Kept::Read(Some(_))), Some(found)) => match &found.news {
            None => Profiled::Same,
            Some(news) => {
                // The same question the run asks before it starts a
                // compiler, with the lowest floor there is: the two
                // differ in nothing but which functions are settled.
                let least = bucket_of(WARM);
                match crate::burn::profiles::outcome(kept, news, least).agreed {
                    Some(_) => Profiled::Settled,
                    None => Profiled::Changed,
                }
            }
        },
        _ => Profiled::NotRead,
    };
    let samples = |func: usize| {
        table
            .and_then(|table| table.by_function.get(func).copied())
            .unwrap_or(0)
    };
    let did = program.held().map(super::Native::did).unwrap_or_default();
    let tried = super::trying::told(interp);
    let refused = super::trying::refused(interp);
    let to_try = program.tries();
    let mut indexes: Vec<usize> = (0..program.heads.len())
        .filter(|func| samples(*func) >= WARM)
        .chain(did.iter().map(|did| did.func))
        .collect();
    indexes.sort_unstable();
    indexes.dedup();
    let functions = indexes
        .into_iter()
        .map(|index| {
            let head = program.heads.get(index);
            let proto = program.funcs.get(index);
            let record =
                kept.and_then(|kept| kept.functions.iter().find(|f| f.index as usize == index));
            // A trial's mark alone is said in its own words, below.
            let against = record
                .filter(|f| f.lost != 0 || !f.closed.is_empty() || !f.left.is_empty())
                .map(|f| (f.lost, f.closed.len(), f.left.len()));
            Ran {
                index,
                name: head.and_then(|head| head.label.as_deref().map(str::to_string)),
                // The function's first token, as its module has it.
                line: proto
                    .and_then(|proto| proto.spans.rows.first())
                    .map(|span| span.line),
                samples: samples(index),
                native: did.iter().find(|did| did.func == index).cloned(),
                held: against,
                tried: tried.iter().rev().find(|t| t.func == index).copied(),
                to_try: to_try == Some(index),
                refused: refused.filter(|r| r.func == index).map(|r| r.stands),
                kept_tried: record.map_or(profile::Tried::Never, |f| f.tried),
            }
        })
        .collect();
    let sampled = |bucket: &profile::Bucket| match bucket {
        profile::Bucket::Samples(k) => Some(*k),
        profile::Bucket::Reached => None,
    };
    Told {
        sampled: interp.sampling().is_some(),
        steps: interp.steps(),
        profile,
        hottest: table
            .and_then(|table| table.by_function.iter().copied().max())
            .unwrap_or(0),
        kept_hottest: kept.and_then(|kept| {
            kept.functions
                .iter()
                .filter_map(|f| sampled(&f.bucket))
                .max()
        }),
        functions,
    }
}

/// A test's sampling: every run this thread starts takes a sample each
/// `quantum` steps, its recordings last `w` steps, and `kept` is what it
/// reads for its kept profile, from no tin.
#[cfg(test)]
pub(crate) struct TestSampling {
    pub(crate) quantum: u64,
    pub(crate) w: u64,
    pub(crate) kept: Option<Profile>,
    /// How many times a run asked for its kept profile.
    pub(crate) reads: u32,
    /// Every sample taken: the run's count, the function on top, the pc.
    pub(crate) at: Vec<(u64, Option<usize>, u32)>,
}

#[cfg(test)]
impl TestSampling {
    pub(crate) fn every(quantum: u64, w: u64) -> TestSampling {
        TestSampling {
            quantum,
            w,
            kept: None,
            reads: 0,
            at: Vec::new(),
        }
    }
}

#[cfg(test)]
thread_local! {
    pub(crate) static SAMPLING: std::cell::RefCell<Option<TestSampling>> =
        const { std::cell::RefCell::new(None) };
}

/// A run this thread starts while a test's sampling is set is armed with
/// its quantum, as `cig run` arms one with [`QUANTUM`].
#[cfg(test)]
pub(super) fn sample_in_tests(interp: &mut Interp, program: &Rc<Program>) {
    let quantum = SAMPLING.with(|s| s.borrow().as_ref().map(|plan| plan.quantum));
    if let Some(quantum) = quantum {
        let module = program.hash.unwrap_or([0; 32]);
        let apart = (quantum, Apart::always(quantum));
        interp.arm_samples(apart, Rc::as_ptr(program) as usize, module);
    }
}

/// How this thread's test runs record.
#[cfg(test)]
#[derive(Clone, Copy)]
pub(crate) struct TestPlan {
    pub(crate) w: u64,
    /// The recordings a plan with `every` asks for in a run.
    pub(crate) most: u32,
    /// Ask again wherever the driver reaches its general path with none open.
    pub(crate) every: bool,
    /// A function a recording was started on may get another.
    pub(crate) again: bool,
}

#[cfg(test)]
impl TestPlan {
    /// One recording, from the run's first instruction to its end, carried by the
    /// run's own starter.
    pub(crate) const WHOLE: TestPlan = TestPlan {
        w: WHOLE,
        most: 1,
        every: false,
        again: false,
    };
    /// Recordings of two steps, started wherever a driver can start one.
    pub(crate) const SHORT: TestPlan = TestPlan {
        w: 2,
        most: u32::MAX,
        every: true,
        again: true,
    };
}

#[cfg(test)]
thread_local! {
    pub(crate) static TEST: std::cell::Cell<Option<TestPlan>> = const { std::cell::Cell::new(None) };
}

/// An interpreter with no recordings gets this thread's plan. A plan without
/// `every` is asked for at once, and the run's own machine starts it at its
/// first instruction ([`starts_in_tests`]); a plan with `every` waits for the
/// hook.
#[cfg(test)]
pub(super) fn arm_for_tests(interp: &mut Interp) {
    if interp.recordings.is_some() {
        return;
    }
    let Some(plan) = TEST.with(std::cell::Cell::get) else {
        return;
    };
    let mut recordings = Recordings::lasting(plan.w);
    recordings.plan = Some(plan);
    interp.recordings = Some(Box::new(recordings));
    if !plan.every {
        ask(interp);
    }
}

/// This thread's plan asked at once and nothing has started: the machine
/// that is starting carries the recording from its first instruction. A
/// recording asked for with no plan is found at a `steps`, as in any build.
#[cfg(test)]
pub(super) fn starts_in_tests(interp: &Interp) -> bool {
    let recordings = interp.recordings.as_deref();
    recordings.is_some_and(|r| r.plan.is_some_and(|p| !p.every) && r.made == 0 && r.asked.is_some())
}

/// This thread's plan asks where a machine starts, or wherever a driver can: a call that
/// could do without a driver has one then.
#[cfg(test)]
pub(super) fn wants_a_driver(interp: &Interp) -> bool {
    let plan = interp.recordings.as_deref().and_then(|r| r.plan);
    starts_in_tests(interp) || plan.is_some_and(|p| p.every)
}

/// The plan asks at every chance and `top` may be started: asks, after
/// closing a recording whose machine ended before its steps did. One still
/// open is left alone. `true` only when a recording will in fact start, or
/// the driver would leave its loop and come back to the same instruction for
/// ever.
#[cfg(test)]
pub(super) fn asks_in_tests(interp: &mut Interp, top: &Proto) -> bool {
    let steps = interp.steps();
    let Some(recordings) = interp.recordings.as_deref_mut() else {
        return false;
    };
    let Some(plan) = recordings.plan.filter(|plan| plan.every) else {
        return false;
    };
    // A recording whose machine ended before its steps did is closed here,
    // by whoever looks next; one still open is not this machine's to start.
    let open = recordings.until(steps).is_some();
    let may_start = plan.again || !top.recorded().is_some_and(Record::started);
    let left = recordings.made < plan.most;
    let asked = !open && left && may_start && recordings.ask(steps);
    settle(interp);
    asked
}

#[cfg(test)]
mod tests {
    use super::*;

    const INT: TagSet = TagSet::INT;
    const FLOAT: TagSet = TagSet::FLOAT;

    #[test]
    fn an_operand_site_keeps_one_set_for_each_operand() {
        let mixed = Seen::Nothing.operands(INT, FLOAT);
        assert_eq!(
            mixed,
            Seen::Operands {
                left: INT,
                right: FLOAT,
                lists: Lists::NONE,
            }
        );
        let alike = Seen::Nothing.operands(INT, INT).operands(FLOAT, FLOAT);
        let both = INT.join(FLOAT);
        assert_eq!(
            alike,
            Seen::Operands {
                left: both,
                right: both,
                lists: Lists::NONE,
            }
        );
        assert_ne!(mixed, alike);
    }

    #[test]
    fn a_field_site_keeps_two_shapes_and_marks_a_third() {
        let two = Seen::Nothing.field(7).field(9).field(7);
        assert_eq!(
            two,
            Seen::Field {
                shapes: [7, 9],
                more: false
            }
        );
        assert_eq!(
            two.field(11),
            Seen::Field {
                shapes: [7, 9],
                more: true
            }
        );
    }

    #[test]
    fn a_field_site_marks_a_receiver_that_has_no_shape() {
        assert_eq!(
            Seen::Nothing.field(shape::NONE),
            Seen::Field {
                shapes: [0, 0],
                more: true
            }
        );
        assert_eq!(
            Seen::Nothing.field(7).field(shape::NONE),
            Seen::Field {
                shapes: [7, 0],
                more: true
            }
        );
    }

    /// A call's record: `callees`, and the mark.
    fn called(callees: &[u16], more: bool) -> Seen {
        let mut held = NO_CALLEES;
        held[..callees.len()].copy_from_slice(callees);
        Seen::Call {
            callees: held,
            more,
        }
    }

    #[test]
    fn a_call_site_keeps_its_first_four_callees_and_marks_any_other() {
        let one = Seen::Nothing.call(Some(3)).call(Some(3));
        assert_eq!(one, called(&[3], false));
        let four = one.call(Some(4)).call(Some(0)).call(Some(7));
        assert_eq!(four, called(&[3, 4, 0, 7], false));
        assert_eq!(four.call(Some(0)), four, "one it holds changes nothing");
        assert_eq!(four.call(Some(9)), called(&[3, 4, 0, 7], true));
        // One that is no function of the program, and one whose index is past
        // what a record holds.
        let other = Seen::Nothing.call(None);
        assert_eq!(other, called(&[], true));
        assert_eq!(other.call(Some(3)), called(&[3], true));
        for past in [u32::from(NO_CALLEE), 70_000] {
            assert_eq!(one.call(Some(past)), called(&[3], true));
        }
        assert_eq!(Seen::Nothing.call(Some(0xFFFE)), called(&[0xFFFE], false));
    }

    #[test]
    fn a_method_site_joins_its_receivers_and_keeps_the_last_slot() {
        let (a, b) = (0x2_0001, 0x1_0004);
        let two = Seen::Nothing
            .method((TagSet::LIST, Lists::NONE), Some(a))
            .method((TagSet::STR, Lists::NONE), Some(b));
        assert_eq!(
            two,
            Seen::Method {
                receiver: TagSet::STR.join(TagSet::LIST),
                slot: b,
                lists: Lists::NONE,
            }
        );
        assert_eq!(
            two.method((TagSet::MAP, Lists::NONE), None),
            Seen::Method {
                receiver: TagSet::STR.join(TagSet::LIST).join(TagSet::MAP),
                slot: b,
                lists: Lists::NONE,
            }
        );
    }

    #[test]
    fn a_site_prints_its_kind_and_what_it_holds_and_nothing_else() {
        let shape_of = |keys: &[&str]| {
            let mut entries = shape::Entries::new();
            for key in keys {
                entries.add_field(key, Value::Int(0));
            }
            entries.shape()
        };
        let (xy, y) = (shape_of(&["x", "y"]), shape_of(&["y"]));
        assert_ne!(xy, shape::NONE);
        assert_ne!(y, shape::NONE);
        let no_shape = Seen::Nothing.field(shape::NONE);
        let callee = Seen::Nothing.call(Some(3));
        let list = Seen::Nothing.method((TagSet::LIST, Lists::NONE), Some(0x2_0001));
        let printed = [
            (Seen::Nothing.operands(INT, FLOAT), "operands {int} {float}"),
            (
                Seen::Nothing.operands(INT, INT).operands(FLOAT, FLOAT),
                "operands {int, float} {int, float}",
            ),
            (
                Seen::Nothing.operands(INT, TagSet::NONE),
                "operands {int} {}",
            ),
            (Seen::Nothing.field(xy), "field {\"x\", \"y\"}"),
            (
                Seen::Nothing.field(xy).field(y),
                "field {\"x\", \"y\"} {\"y\"}",
            ),
            (
                Seen::Nothing.field(xy).field(y).field(shape_of(&["z"])),
                "field {\"x\", \"y\"} {\"y\"} more",
            ),
            (Seen::Nothing.field(shape::EMPTY), "field {}"),
            (
                Seen::Nothing.field(shape_of(&["a b", "q\"t"])),
                "field {\"a b\", \"q\\\"t\"}",
            ),
            (no_shape, "field more"),
            (no_shape.field(y), "field {\"y\"} more"),
            (callee, "call fn3"),
            (callee.call(Some(4)), "call fn3 fn4"),
            (callee.call(Some(4)).call(None), "call fn3 fn4 more"),
            (Seen::Nothing.call(None), "call - more"),
            (list, "method {list} 2:1"),
            (
                list.method((TagSet::LIST, Lists::NONE), Some(0x2_0010)),
                "method {list} 2:16",
            ),
            (
                Seen::Nothing.method((TagSet::MAP, Lists::NONE), None),
                "method {map} -",
            ),
            (Seen::Nothing, "nothing"),
        ];
        for (seen, want) in printed {
            assert_eq!(seen.to_string(), want, "{seen:?}");
        }
    }

    #[test]
    fn what_a_pc_saw_is_twelve_bytes_at_most() {
        assert!(std::mem::size_of::<Seen>() <= 12);
        assert_eq!(
            std::mem::size_of::<std::cell::Cell<Seen>>(),
            std::mem::size_of::<Seen>()
        );
    }

    #[test]
    fn a_record_starts_empty_and_a_pc_past_it_writes_nothing() {
        let record = Record::new(3);
        assert!(!record.started());
        for pc in 0..3 {
            assert_eq!(record.at(pc), Seen::Nothing);
        }
        assert_eq!(record.sites().count(), 0);
        record.merge(5, |seen| seen.operands(INT, INT));
        assert_eq!(record.at(5), Seen::Nothing);
        assert_eq!(record.sites().count(), 0);
        record.merge(1, |seen| seen.operands(INT, FLOAT));
        let sites: Vec<(usize, Seen)> = record.sites().collect();
        assert_eq!(
            sites,
            vec![(
                1,
                Seen::Operands {
                    left: INT,
                    right: FLOAT,
                    lists: Lists::NONE,
                }
            )]
        );
    }

    /// Recordings of `steps` steps, one asked for with the run's count at `at`.
    fn asked_at(steps: u64, at: u64) -> Recordings {
        let mut recordings = Recordings::lasting(steps);
        assert!(recordings.ask(at));
        recordings
    }

    #[test]
    fn a_recording_is_open_for_its_steps_and_closed_by_whoever_looks_after() {
        let record = Record::new(1);
        let mut recordings = asked_at(10, 100);
        assert!(recordings.live());
        assert_eq!(recordings.start(&record, 0), Some(110));
        assert!(record.started());
        assert_eq!(recordings.until(100), Some(110));
        assert_eq!(recordings.until(109), Some(110));
        assert_eq!(recordings.until(110), None);
        assert_eq!(recordings.until(105), None);
        assert!(!recordings.live());
    }

    #[test]
    fn a_recording_ends_its_steps_on_from_the_count_it_was_asked_for_at() {
        // Asked for at 100 and started by a driver that looked at 103: it
        // ends at 110 all the same.
        let record = Record::new(1);
        let mut recordings = asked_at(10, 100);
        assert!(recordings.due(103));
        assert_eq!(recordings.start(&record, 0), Some(110));
        assert!(recordings.due(109));
        assert!(!recordings.due(110));
        assert!(!recordings.live());
    }

    #[test]
    fn an_ask_no_driver_took_within_its_steps_is_spent() {
        let record = Record::new(1);
        let mut recordings = asked_at(4, 10);
        assert!(recordings.due(10));
        assert!(
            recordings.due(14),
            "a driver may still take it at its last step"
        );
        assert_eq!(recordings.made(), 0);
        assert!(!recordings.due(15));
        assert!(!recordings.live(), "the ask is gone");
        assert_eq!(
            recordings.made(),
            1,
            "and counts as a recording the run made"
        );
        assert_eq!(recordings.start(&record, 0), None);
        assert!(!record.started(), "nothing was started");
        // The whole run's is never spent.
        let mut whole = asked_at(WHOLE, 0);
        assert!(whole.due(u64::MAX));
        assert_eq!(whole.made(), 0);
    }

    #[test]
    fn a_start_nothing_asked_for_starts_nothing_and_each_function_has_its_own_count() {
        let (record, other) = (Record::new(1), Record::new(1));
        let mut recordings = Recordings::lasting(4);
        assert_eq!(recordings.start(&record, 7), None);
        assert!(!record.started());
        for turn in 0..20 {
            assert!(recordings.ask(turn * 10));
            assert!(!recordings.ask(turn * 10), "one is asked for already");
            assert_eq!(recordings.start(&record, 7), Some(turn * 10 + 4), "{turn}");
            assert!(!recordings.ask(turn * 10 + 1), "one is open");
            recordings.close();
        }
        assert!(recordings.ask(200));
        assert_eq!(recordings.start(&other, 9), Some(204));
        assert_eq!((recordings.times(7), recordings.times(9)), (20, 1));
        assert_eq!(recordings.made(), 21);
    }

    #[test]
    fn a_window_that_was_not_of_whoever_asked_is_missed() {
        let record = Record::new(1);
        let mut recordings = Recordings::lasting(4);
        let ask = |recordings: &mut Recordings, at: u64, func: usize| {
            assert!(recordings.ask(at));
            recordings.wanted = Some(func);
        };
        // Made of the function that asked: nothing is missed.
        ask(&mut recordings, 0, 7);
        assert_eq!(recordings.start(&record, 7), Some(4));
        recordings.close();
        assert!(!recordings.missed(7));
        // No driver took it within its steps.
        ask(&mut recordings, 10, 7);
        assert!(!recordings.due(15));
        assert!(recordings.missed(7) && !recordings.missed(9));
        // It started on another function.
        ask(&mut recordings, 20, 9);
        assert_eq!(recordings.start(&record, 7), Some(24));
        recordings.close();
        assert!(recordings.missed(9));
        // One nobody's sample asked for is missed by nobody.
        assert!(recordings.ask(30));
        assert!(!recordings.due(35));
        assert_eq!(recordings.missed, [7, 9]);
    }

    /// A window of leaves at the least, and in a long run one for each ten thousand steps.
    #[test]
    fn leaves_are_a_mark_where_they_cost_the_run_something() {
        for (leaves, steps, is_one) in [
            (63, 0, false),
            (64, 0, true),
            (64, 649_999, true),
            (64, 650_000, false),
            (65, 650_000, true),
            // A parser that meets the end of its texts, and two tables with an int here and there.
            (205, 100_000_000, false),
            (14_900, 30_000_000, true),
            (u64::MAX, u64::MAX, true),
        ] {
            assert_eq!(
                costs_something(leaves, steps),
                is_one,
                "{leaves} of {steps}"
            );
        }
    }

    #[test]
    fn a_function_is_due_a_recording_at_its_fourth_sample_and_at_each_doubling() {
        let due: Vec<u32> = (0..=17).map(windows).collect();
        assert_eq!(due, [0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 3, 3]);
        for k in 2..32 {
            assert_eq!(windows((1 << k) - 1), k - 2, "a sample short of 2^{k}");
            assert_eq!(windows(1 << k), k - 1, "2^{k} samples");
        }
        assert_eq!(windows(u32::MAX), 30);
    }

    #[test]
    fn a_function_is_never_due_more_than_a_window_for_four_samples() {
        for n in (0..100_000).chain((2..32).flat_map(|k| [(1 << k) - 1, 1 << k])) {
            assert!(windows(n) <= n / WARM, "{n}");
        }
    }

    #[test]
    fn a_function_is_seen_whole_when_every_window_it_was_due_was_asked_for() {
        let of = |samples: u32, asks: Asks| {
            let table = Samples {
                by_function: vec![samples],
                asks: vec![asks],
                ..Samples::default()
            };
            table.seen_whole(0)
        };
        // Eight samples are due two windows, and seven one.
        assert!(!of(8, Asks::Recordings(1)), "one of its two");
        assert!(of(8, Asks::Recordings(2)));
        assert!(of(7, Asks::Recordings(1)));
        assert!(!of(4, Asks::Recordings(0)), "due one, and none was made");
        // Nothing is claimed of one the run asked nothing of.
        assert!(!of(8, Asks::Nothing) && !of(3, Asks::Open));
        assert!(!Samples::default().seen_whole(0), "no such function");
    }

    #[cfg(unix)]
    #[test]
    fn a_run_asks_for_no_profile_where_none_could_be_kept() {
        use std::os::unix::fs::PermissionsExt;
        let _home = crate::burn::profiles::tests::Home::new();
        let tin = crate::burn::tin::dir();
        std::fs::create_dir_all(&tin).expect("a tin");
        let script = tin.join("s.cig");
        std::fs::write(&script, "exhale 1\n").expect("a script");
        let asked = |path: Option<&std::path::Path>| read_kept(path, &[7; 32]);
        assert!(matches!(asked(Some(&script)), Kept::Read(None)));
        // No path, a folder, and what a descriptor names.
        for path in [None, Some(tin.as_path()), Some("/dev/stdin".as_ref())] {
            assert!(matches!(asked(path), Kept::Never), "{path:?}");
        }
        // A tin that can only be read. (Root writes where it likes.)
        let to = |mode: u32| {
            std::fs::set_permissions(&tin, std::fs::Permissions::from_mode(mode)).expect("mode");
        };
        to(0o500);
        let probe = std::fs::write(tin.join("probe"), "").is_ok();
        assert_eq!(matches!(asked(Some(&script)), Kept::Never), !probe);
        to(0o700);
        assert!(matches!(asked(Some(&script)), Kept::Read(None)));
    }

    #[test]
    fn a_recording_lasts_one_step_at_least() {
        let record = Record::new(1);
        let mut recordings = asked_at(0, 5);
        assert_eq!(recordings.start(&record, 0), Some(6));
    }

    // ----- the records as a profile -----

    /// The shape a map gets from being given `keys` by name, in order.
    fn shape_with(keys: &[&str]) -> u32 {
        let mut entries = shape::Entries::new();
        for key in keys {
            entries.add_field(key, Value::Int(0));
        }
        entries.shape()
    }

    fn keys(shape: &[&str]) -> Vec<String> {
        shape.iter().map(|key| key.to_string()).collect()
    }

    fn field(shapes: &[&[&str]], more: bool) -> Option<profile::Seen> {
        Some(profile::Seen::Field {
            shapes: shapes.iter().map(|shape| keys(shape)).collect(),
            more,
        })
    }

    #[test]
    fn a_profiles_window_is_the_recordings_steps_and_zero_for_the_whole_run() {
        assert_eq!(window(WHOLE), 0);
        assert_eq!(window(1), 1);
        assert_eq!(window(W), 256);
        let past_32_bits = u64::from(u32::MAX) + 1;
        assert_eq!(window(past_32_bits), past_32_bits);
        assert_eq!(window(WHOLE - 1), WHOLE - 1);
        // The steps a run's recordings say are one at least, so no number
        // of steps is written as the whole run is.
        assert_eq!(window(Recordings::lasting(0).w()), 1);
    }

    #[test]
    fn a_profile_keeps_operands_a_callee_and_a_receiver_as_the_record_has_them() {
        let both = INT.join(FLOAT);
        assert_eq!(
            site(Seen::Nothing.operands(INT, INT).operands(FLOAT, FLOAT)),
            Some(profile::Seen::Operands {
                left: both,
                right: both,
                lists: Lists::NONE,
            })
        );
        // A negation's right set is empty, and the site saw something.
        assert_eq!(
            site(Seen::Nothing.operands(INT, TagSet::NONE)),
            Some(profile::Seen::Operands {
                left: INT,
                right: TagSet::NONE,
                lists: Lists::NONE,
            })
        );
        let callee = Seen::Nothing.call(Some(3));
        assert_eq!(
            site(callee),
            Some(profile::Seen::Call {
                callees: vec![3],
                more: false
            })
        );
        assert_eq!(
            site(callee.call(Some(1)).call(None)),
            Some(profile::Seen::Call {
                callees: vec![1, 3],
                more: true
            }),
            "ascending, whichever came first"
        );
        assert_eq!(
            site(Seen::Nothing.call(None)),
            Some(profile::Seen::Call {
                callees: Vec::new(),
                more: true
            })
        );
        // The slot is this build's own: with one and without, the same.
        let list = profile::Seen::Method {
            receiver: TagSet::LIST,
            lists: Lists::NONE,
        };
        let found = Seen::Nothing.method((TagSet::LIST, Lists::NONE), Some(0x2_0001));
        assert_eq!(site(found), Some(list.clone()));
        assert_eq!(
            site(Seen::Nothing.method((TagSet::LIST, Lists::NONE), None)),
            Some(list)
        );
    }

    #[test]
    fn a_site_that_saw_nothing_is_no_site_of_a_profile() {
        let nothing = [
            Seen::Nothing,
            Seen::Nothing.operands(TagSet::NONE, TagSet::NONE),
            called(&[], false),
            Seen::Nothing.method((TagSet::NONE, Lists::NONE), None),
            Seen::Nothing.method((TagSet::NONE, Lists::NONE), Some(0x2_0001)),
            Seen::Field {
                shapes: [shape::NONE; 2],
                more: false,
            },
        ];
        for seen in nothing {
            assert_eq!(site(seen), None, "{seen:?}");
        }
    }

    #[test]
    fn a_profile_keeps_a_fields_shapes_as_their_keys() {
        let (xy, y) = (shape_with(&["x", "y"]), shape_with(&["y"]));
        assert_eq!(site(Seen::Nothing.field(xy)), field(&[&["x", "y"]], false));
        // In the order the site saw them: the writer sorts.
        assert_eq!(
            site(Seen::Nothing.field(y).field(xy)),
            field(&[&["y"], &["x", "y"]], false)
        );
        assert_eq!(
            site(Seen::Nothing.field(xy).field(y).field(shape_with(&["z"]))),
            field(&[&["x", "y"], &["y"]], true)
        );
        // The shape of a map with no key is a shape, and has no key.
        assert_eq!(
            site(Seen::Nothing.field(shape::EMPTY)),
            field(&[&[]], false)
        );
        assert_eq!(
            site(Seen::Nothing.field(shape::EMPTY).field(y)),
            field(&[&[], &["y"]], false)
        );
        // A receiver with no shape is the mark alone.
        assert_eq!(site(Seen::Nothing.field(shape::NONE)), field(&[], true));
    }

    #[test]
    fn a_shape_the_format_cannot_hold_is_left_out_and_the_mark_set() {
        let y = shape_with(&["y"]);
        let longest = "k".repeat(profile::MAX_KEY);
        let long = "k".repeat(profile::MAX_KEY + 1);
        let empty_key = shape_with(&["a", ""]);
        let long_key = shape_with(&[long.as_str(), "b"]);
        assert_ne!(empty_key, shape::NONE);
        assert_ne!(long_key, shape::NONE);
        // The record itself holds the shape, and prints it.
        let held = Seen::Nothing.field(y).field(empty_key);
        assert_eq!(held.to_string(), "field {\"y\"} {\"a\", \"\"}");
        for bad in [empty_key, long_key] {
            assert_eq!(site(Seen::Nothing.field(bad)), field(&[], true));
            assert_eq!(
                site(Seen::Nothing.field(y).field(bad)),
                field(&[&["y"]], true)
            );
            assert_eq!(
                site(Seen::Nothing.field(bad).field(y)),
                field(&[&["y"]], true)
            );
        }
        // A key of the longest length the format holds is kept.
        let at_most = shape_with(&[longest.as_str()]);
        assert_eq!(
            site(Seen::Nothing.field(at_most)),
            field(&[&[longest.as_str()]], false)
        );
        // A number that is no shape of this run has no keys to say, and is
        // not the shape of no key.
        let unknown = u32::MAX - 1;
        assert!(shape::keys(unknown).is_empty());
        assert_eq!(site(Seen::Nothing.field(unknown)), field(&[], true));
        assert_eq!(
            site(Seen::Nothing.field(unknown).field(shape::EMPTY)),
            field(&[&[]], true)
        );
        // Whatever a site held, the writer takes what is kept of it.
        for seen in [
            Seen::Nothing.field(y).field(empty_key),
            Seen::Nothing.field(long_key).field(empty_key),
            Seen::Nothing.field(unknown),
        ] {
            let whole = Profile {
                functions: vec![profile::Function {
                    sites: vec![profile::Site {
                        pc: 1,
                        seen: site(seen).expect("the site saw something"),
                    }],
                    ..profile::Function::new(0, profile::Bucket::Reached)
                }],
                ..Profile::new([7; 32], 0, 0, 0)
            };
            let bytes = whole.to_bytes().expect("the writer takes it");
            assert_eq!(Profile::from_bytes(&bytes), Ok(whole));
        }
    }

    /// `src` lowered and run from its first instruction with a recording of
    /// `steps` steps: the module as a run opens it from its bytes (with its
    /// hash), or as the run that lowers it holds it (without), the run's
    /// recordings, and the hash in the header of the bytes it was lowered
    /// to.
    fn ran(src: &str, steps: u64, opened: bool) -> (Rc<Program>, Box<Recordings>, [u8; 32]) {
        let ast = crate::syntax::parse(src).expect("parses");
        let (bytes, loaded) = match crate::lower::module_loaded(&ast, "") {
            Ok(lowered) => lowered,
            Err(_) => panic!("{src}: does not lower"),
        };
        let hash = cig_bytecode::module_hash(&bytes).expect("the bytes have a header");
        let program = if opened {
            super::super::open(bytes).unwrap_or_else(|e| panic!("{src}: {}", e.message))
        } else {
            loaded
        };
        let mut interp = Interp::new(crate::burn::Kernel::ephemeral(crate::burn::Mode::Run));
        interp.out = Box::new(std::io::sink());
        interp.err = Box::new(std::io::sink());
        record_from_start(&mut interp, steps);
        if let Err(e) = super::super::run_script(&mut interp, &program) {
            panic!("{src}: {}", e.message);
        }
        let recordings = interp.recordings.take().expect("the run's recordings");
        (program, recordings, hash)
    }

    /// A function that reads a field of two shapes, one that adds, one
    /// whose one instruction no site is kept for, one nothing calls, and a
    /// top level that calls the first three and a method.
    const RECORDED: &str = "pull get(m) {\n  snuff m.y\n}\npull add(a, b) {\n  snuff a + b\n}\npull one() {\n  snuff 1\n}\npull never(a) {\n  snuff a - 1\n}\nroll xs = [1]\nroll t = get({x: 1, y: 2}) + get({y: 3})\nroll u = add(1, 2) + add(1.5, 2.5) + one()\nxs.push(u)\n";

    /// A function that loops, called once: warm under a quantum of 61.
    const TOLD: &str = "roll t = 0\npull sum(n) {\n  roll t = 0\n  for i in 0..n {\n    t += i\n  }\n  snuff t\n}\nexhale sum(2000)\n";

    /// A sampled run of [`TOLD`] that read `kept`, and what it says of
    /// itself: with its samples of `sum`, and what it would keep.
    fn told_of(quantum: u64, kept: Option<Profile>) -> (Told, Option<Profile>) {
        let ast = crate::syntax::parse(TOLD).expect("parses");
        let (bytes, _) = match crate::lower::module_loaded(&ast, "") {
            Ok(lowered) => lowered,
            Err(_) => panic!("does not lower"),
        };
        let program = super::super::open(bytes).unwrap_or_else(|e| panic!("{}", e.message));
        let mut interp = Interp::new(crate::burn::Kernel::ephemeral(crate::burn::Mode::Run));
        interp.out = Box::new(std::io::sink());
        interp.err = Box::new(std::io::sink());
        let mut plan = TestSampling::every(quantum, 16);
        plan.kept = kept;
        SAMPLING.with(|s| *s.borrow_mut() = Some(plan));
        let ran = super::super::run_script(&mut interp, &program);
        end(&mut interp);
        let found = found(&mut interp, &program, None, 2);
        let told = told(&interp, &program, found.as_ref());
        SAMPLING.with(|s| s.borrow_mut().take());
        assert!(ran.is_ok());
        assert_eq!(told.steps, interp.steps());
        (told, found.and_then(|found| found.news))
    }

    #[test]
    fn a_run_that_has_ended_says_its_warm_functions_and_how_its_profile_stands() {
        // The first run that keeps a profile: `sum` is warm, by its
        // name, the line it starts at and its samples.
        let (first, kept) = told_of(61, None);
        assert!(first.sampled);
        assert_eq!(first.profile, Profiled::First);
        assert_eq!(first.kept_hottest, None);
        let [sum] = first.functions.as_slice() else {
            panic!("one warm function: {:?}", first.functions);
        };
        assert_eq!(
            (sum.index, sum.name.as_deref(), sum.line),
            (1, Some("sum"), Some(2))
        );
        assert!(sum.samples >= 32, "{sum:?}");
        assert_eq!(sum.samples, first.hottest);
        assert_eq!((&sum.native, sum.held), (&None, None));
        let kept = kept.expect("a profile to keep");
        let bucket = bucket_of(sum.samples);
        // A run that reads it finds nothing new, or nothing but that
        // the function is settled.
        let (second, news) = told_of(61, Some(kept.clone()));
        let merged = crate::burn::profiles::after(Some(&kept), news.as_ref().unwrap_or(&kept));
        assert!(
            matches!(second.profile, Profiled::Settled | Profiled::Same),
            "{:?}",
            second.profile
        );
        assert_eq!(second.profile == Profiled::Same, news.is_none());
        assert_eq!(second.kept_hottest, Some(bucket));
        assert_eq!(second.functions, first.functions);
        // The same profile with no function settled yet, as the tin
        // holds a first one: this run finds that and nothing else.
        let mut unsettled = kept.clone();
        for function in &mut unsettled.functions {
            function.settled = false;
        }
        let (settles, news) = told_of(61, Some(unsettled));
        assert_eq!(settles.profile, Profiled::Settled);
        assert!(news.is_some_and(|news| news.functions.iter().any(|f| f.settled)));
        // And one that reads what the second left says the same of it.
        let settled = merged.expect("the two merge");
        let (third, news) = told_of(61, Some(settled.clone()));
        assert_eq!((third.profile, news), (Profiled::Same, None));
        // A profile that held less: this run found something.
        let mut less = settled.clone();
        for function in &mut less.functions {
            function.bucket = profile::Bucket::Samples(2);
            function.loops.clear();
            function.sites.clear();
        }
        let (changed, _) = told_of(61, Some(less));
        assert_eq!(changed.profile, Profiled::Changed);
        assert_eq!(changed.kept_hottest, Some(2));
        // What the profile holds against a function's native code.
        let mut marked = settled;
        for function in marked.functions.iter_mut().filter(|f| f.index == 1) {
            function.lost = 2;
            function.closed = vec![3];
            function.left = vec![
                profile::Left { pc: 5, count: 1 },
                profile::Left { pc: 9, count: 1 },
            ];
        }
        let (held, _) = told_of(61, Some(marked));
        assert_eq!(held.functions[0].held, Some((2, 1, 2)));
        // No warm function: the run never asked for its profile, and
        // has no function to speak of.
        let (cold, news) = told_of(5000, None);
        assert!(cold.sampled);
        assert_eq!((cold.profile, news), (Profiled::NotRead, None));
        assert_eq!(cold.functions, Vec::new());
        assert!(cold.hottest < WARM, "{}", cold.hottest);
    }

    #[test]
    fn a_run_that_was_never_armed_says_it_took_no_sample() {
        let (program, _, _) = ran(RECORDED, WHOLE, true);
        let interp = Interp::new(crate::burn::Kernel::ephemeral(crate::burn::Mode::Run));
        let told = told(&interp, &program, None);
        assert_eq!(
            told,
            Told {
                sampled: false,
                steps: 0,
                profile: Profiled::NotRead,
                hottest: 0,
                kept_hottest: None,
                functions: Vec::new(),
            }
        );
    }

    #[test]
    fn a_profile_names_the_callee_of_a_call_by_index_as_it_names_a_calls() {
        // `f` is called by index (`callf`: it needs no closure) and
        // through a value that holds it (`call`). A profile's two sites
        // hold the same thing: the function's index in the module.
        let src = "pull f(a) {\n  snuff a + 1\n}\nstick g = f\nroll t = f(1)\nroll u = g(2)\n";
        for opened in [true, false] {
            let (program, recordings, hash) = ran(src, WHOLE, opened);
            let top = program.funcs.get(0).expect("the top level ran");
            let ops: Vec<Op> = top.code.iter().flatten().map(|d| d.op).collect();
            assert!(
                ops.contains(&Op::CALLF) && ops.contains(&Op::CALL),
                "{ops:?}"
            );
            let f = program
                .heads
                .iter()
                .position(|h| h.label.is_some())
                .expect("the pull") as u32;
            let made = profile(&recordings, &program, Some(hash)).expect("a profile");
            let top_sites = &made.functions.first().expect("the top level").sites;
            let mut by_op = Vec::new();
            for site in top_sites {
                if let profile::Seen::Call { callees, more } = &site.seen {
                    let op = top
                        .code
                        .get(site.pc as usize)
                        .copied()
                        .flatten()
                        .map(|d| d.op);
                    by_op.push((op, callees.clone(), *more));
                }
            }
            by_op.sort_by_key(|s| s.0.map(Op::as_byte));
            assert_eq!(
                by_op,
                [
                    (Some(Op::CALL), vec![f], false),
                    (Some(Op::CALLF), vec![f], false)
                ],
                "opened {opened}"
            );
        }
    }

    /// Where an instruction looks into a list the record says how it lay: an index, a write to one,
    /// a method and a `for`. Two lists that lay otherwise are both there. One that has had no memory
    /// yet says nothing, and neither does an instruction that only has a list for an operand.
    #[test]
    fn a_record_says_how_the_lists_lay_that_are_looked_into() {
        let looks = "pull f(xs, ys) {\n  roll last = null\n  for x in xs { last = x }\n  if xs.len() > 0 { xs[0] = xs[0] }\n  snuff ys == xs\n}\n";
        let kinds = [
            ("[1, 2]", Lists::INTS),
            ("[0.5]", Lists::FLOATS),
            ("[true, false]", Lists::BOOLS),
            ("[\"a\", 1]", Lists::VALUES),
            ("[]", Lists::NONE),
            // Made of a list it lies as that one does, and `map` goes by what it makes.
            ("[1, 2, 3].slice(1, 3)", Lists::INTS),
            ("[1, 2].map(pack(x) => x * 0.5)", Lists::FLOATS),
            // Put together from others it has values, whatever they are.
            ("[1, 2].zip([3, 4])[0]", Lists::VALUES),
            ("[1, 2].enumerate()[1]", Lists::VALUES),
            ("[1, 2, 3].chunks(2)[0]", Lists::VALUES),
            ("[[1, 2], [3]].flatten()", Lists::VALUES),
            ("{a: 1, b: 2}.values()", Lists::VALUES),
        ];
        let lay = |calls: &[&str]| {
            let calls: String = calls.iter().map(|of| format!("f({of}, [7])\n")).collect();
            let (program, recordings, hash) = ran(&format!("{looks}{calls}"), WHOLE, true);
            let made = profile(&recordings, &program, Some(hash)).expect("a profile");
            // It's written and read again as it is.
            let bytes = made.to_bytes().expect("it has bytes");
            assert_eq!(Profile::from_bytes(&bytes).as_ref(), Ok(&made));
            let of = made.functions.iter().find(|f| f.index == 1).expect("`f`");
            let code = &program.funcs.get(1).expect("it ran").code;
            let mut found = Vec::new();
            for site in &of.sites {
                let d = code[site.pc as usize].as_ref().expect("an instruction");
                match &site.seen {
                    profile::Seen::Operands { left, lists, .. }
                        if left.has(cig_native::value::LIST) =>
                    {
                        found.push((d.op, *lists));
                    }
                    profile::Seen::Method { lists, .. } => found.push((d.op, *lists)),
                    _ => {}
                }
            }
            found
        };
        for (n, (one, how)) in kinds.iter().enumerate() {
            let mut want = vec![
                (Op::ITERPREP, *how),
                (Op::ITERNEXT, *how),
                (Op::CALLM_L, *how),
            ];
            if !how.is_empty() {
                want.extend([(Op::GETINDEX, *how), (Op::SETINDEX, *how)]);
            }
            // (It's no list that `==` looks into, for the record.)
            want.push((Op::EQ, Lists::NONE));
            assert_eq!(lay(&[one]), want, "{one}");
            let (other, its) = kinds[(n + 1) % kinds.len()];
            let both = lay(&[one, other, one]);
            assert_eq!(both[0], (Op::ITERPREP, how.join(its)), "{one} and {other}");
            assert_eq!(both[1], (Op::ITERNEXT, how.join(its)), "{one} and {other}");
            assert_eq!(both[2], (Op::CALLM_L, how.join(its)), "{one} and {other}");
        }
    }

    #[test]
    fn a_runs_records_are_a_profile_of_every_function_that_has_one() {
        let (program, recordings, hash) = ran(RECORDED, WHOLE, true);
        let made = profile(&recordings, &program, None).expect("a profile");
        assert_eq!(Some(made.module), program.hash);
        assert_eq!(made.module, hash);
        assert_eq!((made.quantum, made.window, made.warm), (0, 0, 0));
        // Function for function and site for site, what the records hold.
        let mut recorded = Vec::new();
        for i in 0..program.heads.len() {
            let Some(record) = program.funcs.get(i).and_then(|proto| proto.record.get()) else {
                continue;
            };
            let sites: Vec<profile::Site> = record
                .sites()
                .map(|(pc, seen)| profile::Site {
                    pc: pc as u32,
                    seen: site(seen).expect("each site of this script saw something"),
                })
                .collect();
            recorded.push((i as u32, sites));
        }
        let held: Vec<(u32, Vec<profile::Site>)> = made
            .functions
            .iter()
            .map(|f| (f.index, f.sites.clone()))
            .collect();
        assert_eq!(held, recorded);
        // No sample was taken, the profile is of no kept file, and a
        // recorded run enters no native code: every function is reached,
        // with no state, no loop and no mark, under a header that names
        // no judging and no maker.
        for function in &made.functions {
            assert_eq!(function.bucket, profile::Bucket::Reached, "{function:?}");
            assert!(!function.settled && !function.marked(), "{function:?}");
            assert!(function.loops.is_empty(), "{function:?}");
        }
        assert_eq!(made.judged, profile::NOT_JUDGED);
        assert_eq!(made.maker, profile::NO_MAKER);
        assert_eq!(made.for_compiler(), made);
        // The top level and the three it calls have a record, and the one
        // nothing calls has none.
        let label = |f: &profile::Function| {
            let head = program.heads.get(f.index as usize);
            let label = head.and_then(|h| h.label.as_deref()).unwrap_or("-");
            (label.to_string(), f.sites.len())
        };
        let functions: Vec<(String, usize)> = made.functions.iter().map(label).collect();
        assert_eq!(functions.len(), 4, "{functions:?}");
        assert_eq!(functions[0].0, "-");
        let of = |name: &str| {
            let found = functions.iter().find(|f| f.0.contains(name));
            found.unwrap_or_else(|| panic!("no {name} in {functions:?}"))
        };
        assert_eq!(of("get").1, 1);
        assert_eq!(of("add").1, 1);
        // A function with a record and no site is written, with none.
        assert_eq!(of("one").1, 0);
        assert!(!functions.iter().any(|f| f.0.contains("never")));
        // A site of each kind.
        let kinds = |want: fn(&profile::Seen) -> bool| {
            let all = made.functions.iter().flat_map(|f| &f.sites);
            all.filter(|site| want(&site.seen)).count()
        };
        assert_eq!(
            kinds(
                |s| matches!(s, profile::Seen::Field { shapes, more: false } if shapes.len() == 2)
            ),
            1
        );
        assert_eq!(
            kinds(|s| matches!(
                s,
                profile::Seen::Call { callees, more: false } if callees.len() == 1
            )),
            5
        );
        assert_eq!(kinds(|s| matches!(s, profile::Seen::Method { .. })), 1);
        assert!(kinds(|s| matches!(s, profile::Seen::Operands { .. })) >= 2);
        // And it is one the writer takes and the reader gives back, with
        // the functions and sites in the order they were made in.
        let bytes = made.to_bytes().expect("the writer takes it");
        assert_eq!(Profile::from_bytes(&bytes), Ok(made));
    }

    #[test]
    fn a_profile_says_the_steps_its_recording_lasted() {
        let (program, recordings, _) = ran(RECORDED, 7, true);
        let made = profile(&recordings, &program, None).expect("a profile");
        assert_eq!(made.window, 7);
        // Seven steps end before the top level's last statements.
        let (whole_program, whole, _) = ran(RECORDED, WHOLE, true);
        let whole = profile(&whole, &whole_program, None).expect("a profile");
        let sites = |p: &Profile| p.functions.iter().map(|f| f.sites.len()).sum::<usize>();
        assert!(sites(&made) < sites(&whole), "{made:?}");
        assert_eq!(made.module, whole.module);
    }

    #[test]
    fn a_profile_says_a_recording_longer_than_32_bits_of_steps_as_it_is() {
        // More steps than the script runs: every site the whole run sees.
        let long = 5_000_000_000;
        let (program, recordings, _) = ran(RECORDED, long, true);
        let made = profile(&recordings, &program, None).expect("a profile");
        assert_eq!(made.window, 5_000_000_000);
        let bytes = made.to_bytes().expect("the writer takes it");
        let read = Profile::from_bytes(&bytes).expect("the reader takes it");
        assert_eq!(read.window, 5_000_000_000);
        assert_eq!(read, made);
        // The whole run's profile, but for the steps it says.
        let (whole_program, whole, _) = ran(RECORDED, WHOLE, true);
        let mut whole = profile(&whole, &whole_program, None).expect("a profile");
        assert_eq!(whole.window, 0);
        whole.window = long;
        assert_eq!(whole, made);
    }

    #[test]
    fn a_module_without_its_hash_takes_the_hash_of_the_bytes_it_was_lowered_to() {
        let (lowered, recordings, hash) = ran(RECORDED, WHOLE, false);
        assert_eq!(lowered.hash, None);
        let fresh = profile(&recordings, &lowered, Some(hash)).expect("a profile");
        assert_eq!(fresh.module, hash);
        // The same script's bytes, opened as a later run opens them: the
        // two loaders number the functions and the pcs alike, so the two
        // runs have one profile, byte for byte.
        let (opened, recordings, same) = ran(RECORDED, WHOLE, true);
        assert_eq!((opened.hash, same), (Some(hash), hash));
        let kept = profile(&recordings, &opened, None).expect("a profile");
        assert_eq!(fresh, kept);
        assert_eq!(fresh.to_bytes(), kept.to_bytes());
        assert!(fresh.functions.iter().map(|f| f.sites.len()).sum::<usize>() > 8);
        // A module's own hash is the one written, whatever else is given.
        let other = profile(&recordings, &opened, Some([9; 32])).expect("a profile");
        assert_eq!(other, kept);
    }

    #[test]
    fn a_module_with_no_hash_from_anywhere_has_no_profile() {
        let (program, recordings, _) = ran(RECORDED, WHOLE, false);
        assert_eq!(program.hash, None);
        assert_eq!(profile(&recordings, &program, None), Err(NoProfile::NoHash));
        assert_eq!(NoProfile::NoHash.to_string(), "the module has no hash");
    }

    #[test]
    fn the_variable_names_the_whole_run_w_steps_or_a_number_of_steps() {
        assert_eq!(steps_named("all"), Some(WHOLE));
        assert_eq!(steps_named("on"), Some(W));
        assert_eq!(steps_named("64"), Some(64));
        assert_eq!(steps_named(" 64 "), Some(64));
        for nothing in ["", "0", "off", "-1", "1e3"] {
            assert_eq!(steps_named(nothing), None, "{nothing:?}");
        }
    }
}
