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
//! [`live`] once, where it starts.
//!
//! [`print`] writes the records out for `cig __feedback`: what cig-cherry
//! would read of them.

use super::{compiled, Cell, Program, Proto};
use crate::interp::Interp;
use crate::shape;
use crate::value::Value;
use cig_bytecode::{DecodedInstr, Op};
use cig_native::tagset::TagSet;
use std::rc::Rc;

/// What one pc saw.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Seen {
    /// No recording reached this pc (0003 section 6).
    #[default]
    Nothing,
    /// An arithmetic, comparison or index instruction: one set an operand.
    Operands { left: TagSet, right: TagSet },
    /// A field read or write: the shapes seen, up to two (0 is no shape), and a mark.
    Field { shapes: [u32; 2], more: bool },
    /// A call: the callee, a function of the program by its index, and a mark.
    Call { callee: u32, more: bool },
    /// A method call: the receiver's set, and the method's slot (0 is none).
    Method { receiver: TagSet, slot: u32 },
}

/// `Seen::Call::callee` before a function of the program was the callee.
pub(crate) const NO_CALLEE: u32 = u32::MAX;

const _: () = assert!(std::mem::size_of::<Seen>() <= 12);

impl Seen {
    /// One more pair of operands: each side joins its own set, so a site
    /// that saw `int + float` is told from one that saw `int + int` and
    /// `float + float`.
    pub(crate) fn operands(self, left: TagSet, right: TagSet) -> Seen {
        let (l, r) = match self {
            Seen::Operands { left, right } => (left, right),
            _ => (TagSet::NONE, TagSet::NONE),
        };
        Seen::Operands {
            left: l.join(left),
            right: r.join(right),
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
    /// keeps the first, and the mark is set by any other and by a callee
    /// that is not a function of the program.
    pub(crate) fn call(self, callee: Option<u32>) -> Seen {
        let (mut first, mut more) = match self {
            Seen::Call { callee, more } => (callee, more),
            _ => (NO_CALLEE, false),
        };
        match callee {
            Some(i) if first == NO_CALLEE => first = i,
            Some(i) if first == i => {}
            _ => more = true,
        }
        Seen::Call {
            callee: first,
            more,
        }
    }

    /// One more receiver of a method call: its set joins, and the slot
    /// the method was found at, when it was found, replaces the last.
    pub(crate) fn method(self, receiver: TagSet, slot: Option<u32>) -> Seen {
        let (was, last) = match self {
            Seen::Method { receiver, slot } => (receiver, slot),
            _ => (TagSet::NONE, 0),
        };
        Seen::Method {
            receiver: was.join(receiver),
            slot: slot.unwrap_or(last),
        }
    }
}

impl std::fmt::Display for Seen {
    /// What a site holds as `cig __feedback` prints it after the pc and the
    /// mnemonic ([`print`]), and nothing the site does not hold:
    ///
    /// - `operands <left> <right>`, each set as [`TagSet`] prints itself;
    /// - `field`, then ` <shape>` for each shape seen, then ` more` when the
    ///   mark is set. A shape is its keys, first to last, each as a string
    ///   literal, between braces: its number is this run's own;
    /// - `call fn<callee>`, or `call -` before a function of the program was
    ///   the callee, then ` more` when the mark is set;
    /// - `method <receiver> <kind>:<row>`, the two halves of the method's
    ///   slot, or `method <receiver> -` when no method was found.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {
            Seen::Nothing => f.write_str("nothing"),
            Seen::Operands { left, right } => write!(f, "operands {left} {right}"),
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
            Seen::Call { callee, more } => {
                if callee == NO_CALLEE {
                    f.write_str("call -")?;
                } else {
                    write!(f, "call fn{callee}")?;
                }
                if more {
                    f.write_str(" more")?;
                }
                Ok(())
            }
            Seen::Method { receiver, slot: 0 } => write!(f, "method {receiver} -"),
            Seen::Method { receiver, slot } => {
                write!(f, "method {receiver} {}:{}", slot >> 16, slot & 0xffff)
            }
        }
    }
}

/// One function's record: per pc, what a recording saw there.
pub(crate) struct Record {
    /// A recording was started on this function: it gets no second one (0003 section 3).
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
pub(crate) const W: u64 = 1024;
/// The recordings a run may make (0003 section 3).
pub(crate) const MOST: u32 = 8;
/// A recording that lasts the whole run.
pub(crate) const WHOLE: u64 = u64::MAX;

/// A run's recordings: how long one lasts, how many the run may still make, and
/// the one that is open.
pub(crate) struct Recordings {
    w: u64,
    most: u32,
    made: u32,
    /// A recording is to start on whatever is on top when a driver next looks.
    asked: bool,
    /// The open recording ends when the run's count of steps reaches this.
    until: Option<u64>,
    /// The tests' plan asks again wherever a driver can start a recording.
    #[cfg(test)]
    every: bool,
    /// The tests' plan lets a function a recording was started on get another.
    #[cfg(test)]
    again: bool,
}

impl Recordings {
    /// A run that records from its first instruction for `steps` steps (one at least).
    pub(crate) fn from_start(steps: u64) -> Recordings {
        let mut recordings = Recordings {
            w: steps.max(1),
            most: MOST,
            made: 0,
            asked: false,
            until: None,
            #[cfg(test)]
            every: false,
            #[cfg(test)]
            again: false,
        };
        recordings.ask();
        recordings
    }

    /// Ask for a recording on whatever is on top when a driver next looks. `false`,
    /// with nothing changed, when one is open or asked for already, or the run has
    /// made its bound.
    pub(crate) fn ask(&mut self) -> bool {
        if self.live() || self.made >= self.most {
            return false;
        }
        self.asked = true;
        true
    }

    /// A recording is open or asked for: a driver has to look.
    pub(crate) fn live(&self) -> bool {
        self.asked || self.until.is_some()
    }

    /// How many recordings the run has started.
    pub(crate) fn made(&self) -> u32 {
        self.made
    }

    /// The steps one recording of this run lasts.
    pub(crate) fn w(&self) -> u64 {
        self.w
    }

    /// A function a recording was started on may get another: never, outside
    /// the tests' plan.
    fn again(&self) -> bool {
        #[cfg(test)]
        return self.again;
        #[cfg(not(test))]
        false
    }

    /// Start the recording that was asked for, on the function `record` is
    /// of, with the run's count at `steps`: where it ends. `None`, with no
    /// recording started and none asked for any more, when the run has made
    /// its bound or a recording was started on that function before.
    fn start(&mut self, record: &Record, steps: u64) -> Option<u64> {
        self.asked = false;
        if self.made >= self.most || (record.started() && !self.again()) {
            return None;
        }
        record.start();
        self.made = self.made.saturating_add(1);
        let until = steps.saturating_add(self.w);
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

    fn close(&mut self) {
        self.until = None;
    }
}

/// A recording is open or asked for in this run. `run_function` asks once a run:
/// the one thing a run that records nothing pays.
#[inline(always)]
pub(super) fn live(interp: &Interp) -> bool {
    interp.recordings.as_deref().is_some_and(Recordings::live)
}

/// The end of the recording a driver is to carry now, as a count of the run's steps.
/// When none is open and one is asked for, it is started here, on `top`: the function
/// on top of the frame stack (0003 section 2). `None` when none is open and none
/// could be started.
pub(super) fn open(interp: &mut Interp, top: &Proto) -> Option<u64> {
    let steps = interp.steps();
    let recordings = interp.recordings.as_deref_mut()?;
    if let Some(until) = recordings.until(steps) {
        return Some(until);
    }
    if !recordings.asked {
        return None;
    }
    recordings.start(top.record(), steps)
}

/// The open recording has ended.
pub(super) fn close(interp: &mut Interp) {
    if let Some(recordings) = interp.recordings.as_deref_mut() {
        recordings.close();
    }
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
        Op::ADD
        | Op::SUB
        | Op::MUL
        | Op::DIV
        | Op::MOD
        | Op::POW
        | Op::EQ
        | Op::LT
        | Op::LE
        | Op::GETINDEX => {
            if let (Some(l), Some(r)) = (set(d.b_u), set(d.c)) {
                record.merge(pc, |seen| seen.operands(l, r));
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
        Op::EQJ | Op::NEJ | Op::LTJ | Op::LEJ | Op::SETINDEX => {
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
                compiled(v, program).and_then(|(_, cf)| u32::try_from(cf.index).ok())
            });
            if let Some(callee) = callee {
                record.merge(pc, |seen| seen.call(callee));
            }
        }
        Op::CALLM => {
            let name = match proto.consts.get(d.b_u as usize) {
                Some(Value::Str(name)) => Some(&**name),
                _ => None,
            };
            let seen = reg(proto, stack, cells, at(d.a), |v| {
                let slot = name.and_then(|name| crate::stdlib::method_slot(v, name));
                (set_of(v), slot)
            });
            if let Some((receiver, slot)) = seen {
                record.merge(pc, |seen| seen.method(receiver, slot));
            }
        }
        _ => {}
    }
}

/// What `CIG_INTERNAL_FEEDBACK` asks for: `all` is the whole run, `on` is `W`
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

/// How this thread's test runs record.
#[cfg(test)]
#[derive(Clone, Copy)]
pub(crate) struct TestPlan {
    pub(crate) w: u64,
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
/// `every` is asked for at once, so the run's own starter carries it; a plan
/// with `every` waits for the hook.
#[cfg(test)]
pub(super) fn arm_for_tests(interp: &mut Interp) {
    if interp.recordings.is_some() {
        return;
    }
    let Some(plan) = TEST.with(std::cell::Cell::get) else {
        return;
    };
    let mut recordings = Recordings {
        w: plan.w.max(1),
        most: plan.most,
        made: 0,
        asked: false,
        until: None,
        every: plan.every,
        again: plan.again,
    };
    if !plan.every {
        recordings.ask();
    }
    interp.recordings = Some(Box::new(recordings));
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
    if !recordings.every {
        return false;
    }
    // A recording whose machine ended before its steps did is closed here,
    // by whoever looks next; one still open is not this machine's to start.
    if recordings.until(steps).is_some() {
        return false;
    }
    let may_start = recordings.again || !top.recorded().is_some_and(Record::started);
    may_start && recordings.ask()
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
                right: FLOAT
            }
        );
        let alike = Seen::Nothing.operands(INT, INT).operands(FLOAT, FLOAT);
        let both = INT.join(FLOAT);
        assert_eq!(
            alike,
            Seen::Operands {
                left: both,
                right: both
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

    #[test]
    fn a_call_site_keeps_its_first_callee_and_marks_any_other() {
        let one = Seen::Nothing.call(Some(3)).call(Some(3));
        assert_eq!(
            one,
            Seen::Call {
                callee: 3,
                more: false
            }
        );
        assert_eq!(
            one.call(Some(4)),
            Seen::Call {
                callee: 3,
                more: true
            }
        );
        let other = Seen::Nothing.call(None);
        assert_eq!(
            other,
            Seen::Call {
                callee: NO_CALLEE,
                more: true
            }
        );
        assert_eq!(
            other.call(Some(3)),
            Seen::Call {
                callee: 3,
                more: true
            }
        );
    }

    #[test]
    fn a_method_site_joins_its_receivers_and_keeps_the_last_slot() {
        let (a, b) = (0x2_0001, 0x1_0004);
        let two = Seen::Nothing
            .method(TagSet::LIST, Some(a))
            .method(TagSet::STR, Some(b));
        assert_eq!(
            two,
            Seen::Method {
                receiver: TagSet::STR.join(TagSet::LIST),
                slot: b
            }
        );
        assert_eq!(
            two.method(TagSet::MAP, None),
            Seen::Method {
                receiver: TagSet::STR.join(TagSet::LIST).join(TagSet::MAP),
                slot: b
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
        let list = Seen::Nothing.method(TagSet::LIST, Some(0x2_0001));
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
            (callee.call(Some(4)), "call fn3 more"),
            (Seen::Nothing.call(None), "call - more"),
            (list, "method {list} 2:1"),
            (
                list.method(TagSet::LIST, Some(0x2_0010)),
                "method {list} 2:16",
            ),
            (Seen::Nothing.method(TagSet::MAP, None), "method {map} -"),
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
                    right: FLOAT
                }
            )]
        );
    }

    #[test]
    fn a_recording_is_open_for_its_steps_and_closed_by_whoever_looks_after() {
        let record = Record::new(1);
        let mut recordings = Recordings::from_start(10);
        assert!(recordings.live());
        assert_eq!(recordings.start(&record, 100), Some(110));
        assert!(record.started());
        assert_eq!(recordings.until(100), Some(110));
        assert_eq!(recordings.until(109), Some(110));
        assert_eq!(recordings.until(110), None);
        assert_eq!(recordings.until(105), None);
        assert!(!recordings.live());
    }

    #[test]
    fn a_run_starts_no_more_recordings_than_its_bound() {
        let mut recordings = Recordings::from_start(4);
        recordings.most = 2;
        let (first, second, third) = (Record::new(1), Record::new(1), Record::new(1));
        assert_eq!(recordings.start(&first, 0), Some(4));
        recordings.close();
        assert!(recordings.ask());
        assert_eq!(recordings.start(&second, 10), Some(14));
        recordings.close();
        assert!(!recordings.ask());
        assert!(!recordings.live());
        assert_eq!(recordings.made(), 2);
        // And a start nothing asked for is refused by the bound itself.
        assert_eq!(recordings.start(&third, 20), None);
        assert!(!third.started());
        assert_eq!(recordings.made(), 2);
    }

    #[test]
    fn a_function_a_recording_started_on_is_not_started_again() {
        let record = Record::new(1);
        let mut recordings = Recordings::from_start(4);
        assert_eq!(recordings.start(&record, 0), Some(4));
        recordings.close();
        assert!(recordings.ask());
        assert!(recordings.live());
        assert_eq!(recordings.start(&record, 10), None);
        assert_eq!(recordings.made(), 1);
        assert!(!recordings.live());
    }

    #[test]
    fn a_recording_lasts_one_step_at_least() {
        let record = Record::new(1);
        let mut recordings = Recordings::from_start(0);
        assert_eq!(recordings.start(&record, 5), Some(6));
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
