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

use super::{compiled, Cell, Program, Proto};
use crate::interp::Interp;
use crate::shape;
use crate::value::Value;
use cig_bytecode::{DecodedInstr, Op};
use cig_native::profile::{self, Profile};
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

    /// A recording is open with the run's count at `steps`: one was
    /// started and the run has not counted its steps. Nothing is closed
    /// here: one at its end is closed by whoever looks next
    /// ([`Self::until`]).
    fn open_at(&self, steps: u64) -> bool {
        self.until.is_some_and(|until| steps < until)
    }
}

/// A recording is open or asked for in this run. `run_function` asks once a run.
/// A run that records nothing pays that, and the test for recordings a host's
/// `again` makes at each miss ([`missed`]).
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
                (set_of(v), slot)
            });
            if let Some((receiver, slot)) = seen {
                record.merge(pc, |seen| seen.method(receiver, slot));
            }
        }
        _ => {}
    }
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
/// ([`Recordings::from_start`]), so 0 says nothing else.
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
/// - **Every function that has a record is written,** one with no site
///   too: its bucket [`profile::Bucket::Reached`], as no sample was taken
///   in it, and `started` as [`Record::started`] says.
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
            index,
            bucket: profile::Bucket::Reached,
            started: record.started(),
            sites,
        });
    }
    Ok(Profile {
        module,
        quantum: 0,
        window,
        warm: 0,
        functions,
    })
}

/// What a profile keeps of what one pc saw. `None` for a pc that saw
/// nothing, which has no site: [`Seen::Nothing`], operands whose two sets
/// are both empty, a call with no callee and no mark, and a method call
/// whose receiver's set is empty (a set is empty when every value there
/// had a tag the lattice has no member for).
///
/// - **Operands** are their two sets, as they are.
/// - **A field's shapes** are each its keys, first to last
///   ([`shape::keys`]), in the order the site saw them (the writer sorts
///   them). A shape the format has no bytes for is left out and the mark
///   set ([`keys_of`]), and so is one past [`profile::MAX_SHAPES`] and one
///   whose keys a shape before it has. The mark the run set stays set.
/// - **A call** keeps its callee, and [`NO_CALLEE`] is `None`; its mark is
///   the run's.
/// - **A method call** keeps the receiver's set alone: the slot is a row of
///   this build's tables.
fn site(seen: Seen) -> Option<profile::Seen> {
    let kept = match seen {
        Seen::Nothing => return None,
        Seen::Operands { left, right } => {
            if left.is_empty() && right.is_empty() {
                return None;
            }
            profile::Seen::Operands { left, right }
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
        Seen::Call { callee, more } => {
            if callee == NO_CALLEE && !more {
                return None;
            }
            profile::Seen::Call {
                callee: (callee != NO_CALLEE).then_some(callee),
                more,
            }
        }
        Seen::Method { receiver, .. } => {
            if receiver.is_empty() {
                return None;
            }
            profile::Seen::Method { receiver }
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
        assert_eq!(window(W), 1024);
        let past_32_bits = u64::from(u32::MAX) + 1;
        assert_eq!(window(past_32_bits), past_32_bits);
        assert_eq!(window(WHOLE - 1), WHOLE - 1);
        // The steps a run's recordings say are one at least, so no number
        // of steps is written as the whole run is.
        assert_eq!(window(Recordings::from_start(0).w()), 1);
    }

    #[test]
    fn a_profile_keeps_operands_a_callee_and_a_receiver_as_the_record_has_them() {
        let both = INT.join(FLOAT);
        assert_eq!(
            site(Seen::Nothing.operands(INT, INT).operands(FLOAT, FLOAT)),
            Some(profile::Seen::Operands {
                left: both,
                right: both
            })
        );
        // A negation's right set is empty, and the site saw something.
        assert_eq!(
            site(Seen::Nothing.operands(INT, TagSet::NONE)),
            Some(profile::Seen::Operands {
                left: INT,
                right: TagSet::NONE
            })
        );
        let callee = Seen::Nothing.call(Some(3));
        assert_eq!(
            site(callee),
            Some(profile::Seen::Call {
                callee: Some(3),
                more: false
            })
        );
        assert_eq!(
            site(callee.call(Some(4))),
            Some(profile::Seen::Call {
                callee: Some(3),
                more: true
            })
        );
        assert_eq!(
            site(Seen::Nothing.call(None)),
            Some(profile::Seen::Call {
                callee: None,
                more: true
            })
        );
        // The slot is this build's own: with one and without, the same.
        let list = profile::Seen::Method {
            receiver: TagSet::LIST,
        };
        let found = Seen::Nothing.method(TagSet::LIST, Some(0x2_0001));
        assert_eq!(site(found), Some(list.clone()));
        assert_eq!(site(Seen::Nothing.method(TagSet::LIST, None)), Some(list));
    }

    #[test]
    fn a_site_that_saw_nothing_is_no_site_of_a_profile() {
        let nothing = [
            Seen::Nothing,
            Seen::Nothing.operands(TagSet::NONE, TagSet::NONE),
            Seen::Call {
                callee: NO_CALLEE,
                more: false,
            },
            Seen::Nothing.method(TagSet::NONE, None),
            Seen::Nothing.method(TagSet::NONE, Some(0x2_0001)),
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
                module: [7; 32],
                quantum: 0,
                window: 0,
                warm: 0,
                functions: vec![profile::Function {
                    index: 0,
                    bucket: profile::Bucket::Reached,
                    started: true,
                    sites: vec![profile::Site {
                        pc: 1,
                        seen: site(seen).expect("the site saw something"),
                    }],
                }],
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
        interp.recordings = Some(Box::new(Recordings::from_start(steps)));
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
                if let profile::Seen::Call { callee, more } = site.seen {
                    let op = top
                        .code
                        .get(site.pc as usize)
                        .copied()
                        .flatten()
                        .map(|d| d.op);
                    by_op.push((op, callee, more));
                }
            }
            by_op.sort_by_key(|s| s.0.map(Op::as_byte));
            assert_eq!(
                by_op,
                [
                    (Some(Op::CALL), Some(f), false),
                    (Some(Op::CALLF), Some(f), false)
                ],
                "opened {opened}"
            );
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
            recorded.push((i as u32, record.started(), sites));
        }
        let held: Vec<(u32, bool, Vec<profile::Site>)> = made
            .functions
            .iter()
            .map(|f| (f.index, f.started, f.sites.clone()))
            .collect();
        assert_eq!(held, recorded);
        for function in &made.functions {
            assert_eq!(function.bucket, profile::Bucket::Reached, "{function:?}");
        }
        // The top level was started on, the three it calls were reached,
        // and the one nothing calls has no record.
        let label = |f: &profile::Function| {
            let head = program.heads.get(f.index as usize);
            let label = head.and_then(|h| h.label.as_deref()).unwrap_or("-");
            (label.to_string(), f.started, f.sites.len())
        };
        let functions: Vec<(String, bool, usize)> = made.functions.iter().map(label).collect();
        assert_eq!(functions.len(), 4, "{functions:?}");
        assert_eq!(functions[0].0, "-");
        assert!(functions[0].1);
        let of = |name: &str| {
            let found = functions.iter().find(|f| f.0.contains(name));
            found.unwrap_or_else(|| panic!("no {name} in {functions:?}"))
        };
        assert_eq!((of("get").1, of("get").2), (false, 1));
        assert_eq!((of("add").1, of("add").2), (false, 1));
        // A function with a record and no site is written, with none.
        assert_eq!((of("one").1, of("one").2), (false, 0));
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
                profile::Seen::Call {
                    callee: Some(_),
                    more: false
                }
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
