// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! The records of the calls a machine is in, and the functions machine code
//! may call by itself (since interface 11).
//!
//! The VM has one record for each call that has not returned ([`Frame`]), one
//! after the other in one piece of memory ([`Frames`]). A body that calls a
//! function which has a body too can enter that one by itself
//! ([`ARGUMENTS`](crate::layout::ARGUMENTS)), with no word to the runtime. The two
//! leave behind what the runtime needs to find out about the call later, where
//! it ever looks:
//!
//! - **A record of one word.** Whoever makes the call writes [`NEW`] with the pc of
//!   the call into the record behind its own ([`Frame::marks`]), beside what
//!   the function is given. All else is said by the function that makes the call,
//!   and by its registers: which one it calls, where that one's registers are,
//!   how deep it is. The runtime works that out for a record it has to look at,
//!   and most are gone before it looks. Beside the word lies how many steps
//!   were left ([`Frame::entered`]), which cannot be found out later.
//!
//! How many loops the caller is in ([`Frame::nest`]) nobody says: the pc of the call
//! does, since the code of a loop lies together. The runtime looks there.
//!
//! Which record is the innermost [`Context::top`] says, where somebody looks: a body writes
//! its own there before it asks the runtime for something that has to do with a frame. A call
//! and a return leave it as it is, and so does a stop: whoever called the body gave it the
//! record.
//!
//! **Nobody leaves anything behind** (since interface 15). The registers of a
//! call lie over those of the one before it, and whoever writes to one that owns
//! something has to let go of that first. So that nobody has to ask:
//!
//! - A function that returns has let go of all its registers held, those of its
//!   calls in place among them.
//! - Before a call nothing above the register that gets its result owns anything,
//!   but for a fifth argument and those behind it. Behind the call nothing does.
//! - The runtime sees to the same before machine code goes on: when it enters a
//!   body, and when a helper comes back that ran functions of the program. Its own
//!   frames leave what they had in their registers. They let go of what they find
//!   when they begin.
//!
//! **What a call hands over** (since interface 16). The first four arguments and
//! the result come in registers of the machine's, a tag and a word each
//! ([`ARGUMENTS`](crate::layout::ARGUMENTS), [`RETURNED`](crate::layout::RETURNED)),
//! and the frame has none of them:
//!
//! - **An argument is lent.** Whoever calls holds it until the call is over, in
//!   whatever way it ends. The function counts it where it keeps it: in a list, a
//!   map or a variable, as its result, and in its own register where somebody looks
//!   at the frame.
//! - **A fifth argument and those behind it** are in the function's registers, each
//!   with a holder, which is the function's from there on.
//! - **The result has a holder,** which whoever called gets.
//! - **A function that doesn't get to its return** leaves its frame as the bytecode
//!   needs it to go on: the arguments that are read again lie in their registers,
//!   each with a holder of its own. The runtime runs it on to its end from there
//!   ([`Host::carry`](crate::Host::carry)), and puts the result into the register
//!   below the function's own.
//! - **What a call through a value calls** stays in that register while the function
//!   runs, which finds there what it captured.
//!
//! **A call inside a call in place** ([`Placed`](crate::Placed)) is made the
//! same way. The function it is in has no frame, so its caller leaves a record
//! of the same one word for that one first, with the mark [`IN_PLACE`], and
//! for each it is inside of, the outermost first. It takes them away when the
//! call is over.
//!
//! **How the runtime notices.** A body's host stands at one record, and that
//! one has the mark [`HERE`]. When a helper is called and the record on top
//! has it not, machine code made calls or ended some since the last one, and
//! the host moves to where it is now ([`Host::stand`](crate::Host::stand)).
//! That is one load and one test for a helper to pay.
//!
//! Every word of the memory was written before machine code can see it, and
//! every pattern of bits is a record. So a record that was not made as it
//! should be is a wrong one and never an unsound one.
//!
//! [`Context::top`]: crate::Context::top

use crate::layout::DOOR;
use crate::room::{Pile, Zero};
use crate::Ty;
use core::cell::Cell;
use core::sync::atomic::AtomicU64;

/// One call that has not returned: 64 bytes that own nothing.
///
/// Where `marks` and `entered` lie is part of the interface:
/// [`mod@layout`](crate::layout) states it as constants, which are held to the
/// fields below. The rest is the runtime's own.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Frame {
    /// The function it runs, by its number in the program. Of a record that is
    /// [`NEW`] it is nothing: the runtime finds the function out.
    pub func: u32,
    /// [`NEW`] with the pc of the call, and [`IN_PLACE`] where that is one. Of
    /// a record the runtime has seen, the marks [`HERE`] and [`IN_PLACE`], and
    /// beside them what it likes ([`BUILD`]).
    pub marks: u32,
    /// Where the function goes on.
    pub pc: usize,
    /// The frame's `R(0)` in the register stack.
    pub base: usize,
    /// The pc of the call this frame is waiting on (`pc` is where it goes
    /// on after it): where an error from the callee is offered to this
    /// frame's tries.
    pub site: u32,
    /// How many registers after the call's own the call's result row covers.
    pub extra: u32,
    /// Calls this frame holds on the interpreter's depth count: its own
    /// call, and each tail call that replaced a frame in it.
    pub held_calls: u32,
    /// The frame's loop nesting, as the last `steps` set it that the VM ran, or as it
    /// is where a body was when the runtime last had to know.
    pub nest: u32,
    /// Loop nesting held for frames a tail call replaced.
    pub held_nest: u32,
    /// The closure it runs, by its place among the machine's, or
    /// [`NO_UPVALUES`].
    pub up: u32,
    /// Where its open tries begin.
    pub tries: u32,
    /// Where its open burns begin.
    pub burns: u32,
    /// Of a record that is [`NEW`]: the steps that were left when the call was
    /// made ([`Context::steps_left`](crate::Context::steps_left)). Of one the
    /// runtime has seen and has a body on: how deep it is ([`Frame::depth`]).
    pub entered: u64,
}

/// [`Frame::up`] of a frame whose function captured nothing.
pub const NO_UPVALUES: u32 = u32::MAX;

/// In [`Frame::marks`]: machine code made the call, and the runtime has not
/// seen it. The rest of the word is the pc of the call, in the function of the
/// record before.
pub const NEW: u32 = 1 << 31;

/// In [`Frame::marks`]: the host of the body that runs stands at this record.
pub const HERE: u32 = 1 << 30;

/// In [`Frame::marks`]: the call is in place in the body that runs on the first
/// record below this one without the mark.
pub const IN_PLACE: u32 = 1 << 29;

/// The pcs a call can be at that machine code makes: what is left of
/// [`Frame::marks`].
pub const MAX_CALL_PC: u32 = IN_PLACE - 1;

/// Of a record the runtime has seen: which of the program's builds of native
/// code the body is of that runs on it.
pub const BUILD: u32 = MAX_CALL_PC;

impl Frame {
    /// A frame of function `func` at `base`, with nothing open yet: those tries
    /// and burns will be its own that come after the `tries` and `burns` there
    /// are now.
    #[inline(always)]
    pub fn new(func: usize, base: usize, extra: u32, up: u32, tries: usize, burns: usize) -> Frame {
        Frame {
            func: func as u32,
            marks: 0,
            pc: 0,
            base,
            site: 0,
            extra,
            held_calls: 1,
            nest: 0,
            held_nest: 0,
            up,
            tries: tries as u32,
            burns: burns as u32,
            entered: 0,
        }
    }

    /// The pc of the call, of a record the runtime has not seen.
    #[inline(always)]
    pub fn called_at(&self) -> Option<u32> {
        (self.marks & NEW != 0).then_some(self.marks & MAX_CALL_PC)
    }

    /// The steps that were left when it was made, of such a record.
    #[inline(always)]
    pub fn steps_then(&self) -> i64 {
        self.entered as i64
    }

    /// How deep the frame is: the calls that nest up to its own, and the loops
    /// that all frames below it are in together. Right of a record the runtime
    /// has seen, while a body runs on the frame or on one above it.
    #[inline(always)]
    pub fn depth(&self) -> (u32, u32) {
        (self.entered as u32, (self.entered >> 32) as u32)
    }

    /// Say how deep it is.
    #[inline(always)]
    pub fn set_depth(&mut self, calls: u32, loops: u32) {
        self.entered = u64::from(loops) << 32 | u64::from(calls);
    }

    /// The loops the frame is in, with those it holds for frames a tail call
    /// replaced.
    #[inline(always)]
    pub fn loops(&self) -> u32 {
        self.nest.saturating_add(self.held_nest)
    }
}

// SAFETY: numbers alone, for which zero is one.
unsafe impl Zero for Frame {
    const ZERO: Frame = Frame {
        func: 0,
        marks: 0,
        pc: 0,
        base: 0,
        site: 0,
        extra: 0,
        held_calls: 0,
        nest: 0,
        held_nest: 0,
        up: 0,
        tries: 0,
        burns: 0,
        entered: 0,
    };
}

/// The records of a machine's calls, the innermost one last.
///
/// Once machine code runs on them they stay where they are ([`Frames::settle`]), and all that
/// there is room for are records too.
#[derive(Debug, Default)]
pub struct Frames {
    all: Pile<Frame>,
}

impl core::ops::Deref for Frames {
    type Target = [Frame];

    #[inline(always)]
    fn deref(&self) -> &[Frame] {
        &self.all
    }
}

impl core::ops::DerefMut for Frames {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut [Frame] {
        &mut self.all
    }
}

impl Frames {
    /// One call more.
    #[inline(always)]
    pub fn push(&mut self, frame: Frame) {
        self.all.push(frame);
    }

    /// The innermost call has ended.
    #[inline(always)]
    pub fn pop(&mut self) -> Option<Frame> {
        self.all.pop()
    }

    /// No call is left. The room is kept.
    pub fn clear(&mut self) {
        self.all.cut(0);
    }

    /// All of them.
    #[inline(always)]
    pub fn as_slice(&self) -> &[Frame] {
        &self.all
    }

    /// They stay where they are from here on, and there is room for `most` of them, with memory
    /// for the `first`. `false` where the system has no memory of that length for them.
    #[inline(always)]
    pub fn settle(&mut self, most: usize, first: usize) -> bool {
        self.all.settle(most, first)
    }

    /// There is memory for `len` of them from here on, where they stay ([`Pile::opens`]).
    pub fn opens(&mut self, len: usize) {
        if len > self.all.capacity() {
            self.all.opens(len);
        }
    }

    /// Where record `number` is, and where the room ends that machine code has
    /// for calls: at `most` records in all, or one before the memory does. There is none for
    /// records that may move.
    ///
    /// One before: who makes a call writes its record, and the body that is called looks
    /// whether there may be so many.
    #[inline(always)]
    pub fn room(&mut self, number: usize, most: usize) -> (*mut Frame, *const Frame) {
        let first = self.all.as_mut_ptr();
        let most = match self.all.stay() {
            true => most.min(self.all.capacity().saturating_sub(1)),
            false => 0,
        };
        let end = first.wrapping_add(most);
        (first.wrapping_add(number), end.cast_const())
    }

    /// Which record is at `top`, an address in the room that [`Frames::room`]
    /// gave out: its number, counted from the outermost. `None` for any other
    /// address, and where they may move.
    #[inline(always)]
    pub fn number_of(&self, top: *const Frame) -> Option<usize> {
        let far = (top as usize).wrapping_sub(self.all.as_ptr() as usize);
        let number = far / size_of::<Frame>();
        let is_one = far % size_of::<Frame>() == 0 && number < self.all.capacity();
        (is_one && self.all.stay()).then_some(number)
    }

    /// The records from `first` up to `last`, whichever of them are of calls
    /// still. Where one is of none any more, or of another call, it says of the
    /// last one there what machine code does not write. None where there is no room for so
    /// many, or they may move.
    pub fn ever(&self, first: usize, last: usize) -> &[Frame] {
        if first > last || last > self.all.capacity() || !self.all.stay() {
            return &[];
        }
        // SAFETY: every record of a room was zeros at first, and is one whatever anybody
        // wrote there: they are integers alone. Nobody writes while this is borrowed.
        unsafe { core::slice::from_raw_parts(self.all.as_ptr().add(first), last - first) }
    }

    /// Machine code made calls or ended some: the innermost is record `number`
    /// now ([`Frames::number_of`]). `false`, with nothing changed, where there can be none.
    #[inline(always)]
    pub fn set_innermost(&mut self, number: usize) -> bool {
        if number < self.all.len() {
            self.all.cut(number + 1);
            return true;
        }
        self.all.stay() && self.all.grow_to(number.saturating_add(1))
    }
}

/// What machine code finds of each function of a program, by its number: a row
/// of six words, the [`layout`](crate::layout)'s `FUNCTION_` constants.
///
/// A body looks in its own row for where its site cells and its constants are,
/// and in those of the functions whose calls it has in place. And in the row of a function it
/// calls for whether it may enter that one's body by itself. The runtime says
/// so ([`Functions::open`]) when it has entered the body itself at the
/// function's first instruction, and takes it back ([`Functions::shut`]) where
/// the body is not to be entered.
///
/// A function value has the address of its function's row in its block
/// ([`block::ROW`](crate::block::ROW)): so a call of a value finds the body it
/// is to enter, and a row that lies in this table is of a function of this
/// program.
///
/// **Nobody asks a row whether it has anything** before it reads or calls what the row
/// says: of a function that has no body to be entered it says a function that refuses every
/// call, and of one that isn't loaded yet it says cells that are all zeros.
#[derive(Debug)]
pub struct Functions {
    rows: Box<[Row]>,
    /// What the row of a function says that has no body to be entered.
    refuses: u64,
}

/// The site cells of a function that isn't loaded: nothing was found at any pc of it.
/// Machine code reads them, and nobody writes there. (They could be written to, and only so do
/// half a megabyte of zeros take no place in every program's file.)
static NO_CELLS: [AtomicU64; crate::layout::CELLS_AT_LEAST as usize] =
    [const { AtomicU64::new(0) }; crate::layout::CELLS_AT_LEAST as usize];

/// Where those are.
fn no_cells() -> *const u64 {
    NO_CELLS.as_ptr().cast()
}

/// One function's row.
#[repr(C)]
#[derive(Debug, Default)]
struct Row {
    /// The address of the body's code, or of a function that does nothing and says so where
    /// the runtime makes the calls ([`REFUSED`](crate::layout::REFUSED)): [`DOOR`] bytes on.
    code: Cell<u64>,
    /// The address of the function's site cells: one of eight bytes for each
    /// pc of its code ([`mod@layout`](crate::layout)). Until the runtime
    /// has loaded the function, which it does before it first runs, the cells there are
    /// nobody's and all zeros, and there are
    /// [`CELLS_AT_LEAST`](crate::layout::CELLS_AT_LEAST) of them.
    sites: Cell<u64>,
    /// The address of the function's constants: a value for each, in their
    /// order, which stay as they are for as long as the program does. Zero as long as the
    /// function isn't loaded.
    consts: Cell<u64>,
    /// How many times machine code called the function by itself.
    calls: Cell<u64>,
    /// How many arguments the function takes.
    arity: u32,
    /// What the typed entry takes and gives ([`signature`]), or zero where the
    /// runtime makes the calls of it.
    takes: Cell<u32>,
    /// The address of a typed entry, or zero as well.
    entry: Cell<u64>,
}

/// What a typed entry takes and gives, as one number: how many arguments, the
/// result's type and each argument's. Entries with the same one are called
/// alike, and the machine code that calls one was made for it. It is never 0,
/// which is what a row says that has no entry: one compare tells both.
pub fn signature(args: &[Ty], ret: Ty) -> u32 {
    const { assert!(crate::MAX_ARGS < 16) };
    let first = 1 << 31 | args.len() as u32 | u32::from(ret.as_u8()) << 4;
    let args = args.iter().zip(0..);
    args.fold(first, |said, (ty, k)| {
        said | u32::from(ty.as_u8()) << (6 + 2 * k)
    })
}

impl Functions {
    /// For a program whose functions take so many arguments each.
    pub fn of(arities: impl IntoIterator<Item = u32>) -> Functions {
        let refuses = crate::loader::refuses() + DOOR as u64;
        let row = |arity| Row {
            arity,
            code: Cell::new(refuses),
            sites: Cell::new(no_cells() as u64),
            ..Row::default()
        };
        let rows = arities.into_iter().map(row).collect();
        Functions { rows, refuses }
    }

    /// Where function `func`'s row is, for a value of it; zero for a function
    /// the table has not.
    #[inline(always)]
    pub fn row(&self, func: usize) -> usize {
        (self.rows.get(func)).map_or(0, |row| core::ptr::from_ref(row) as usize)
    }

    /// Where the first row is: what
    /// [`Context::functions`](crate::Context::functions) is.
    #[inline(always)]
    pub fn first(&self) -> *const u64 {
        self.rows.as_ptr().cast()
    }

    /// Where function `func`'s site cells are, and its constants: for its body,
    /// for one that has a call of it in place, and for one that asks which shape
    /// the maps of a literal in it have.
    pub fn know(&self, func: usize, sites: *const u64, consts: *const u8) {
        if let Some(row) = self.rows.get(func) {
            row.sites.set(sites as u64);
            row.consts.set(consts as u64);
        }
    }

    /// Where function `func`'s site cells are, as its body finds them.
    #[inline(always)]
    pub fn sites(&self, func: usize) -> *const u64 {
        let row = self.rows.get(func);
        row.map_or(no_cells(), |row| row.sites.get() as *const u64)
    }

    /// Whether the row of function `func` says where its cells are.
    #[inline(always)]
    pub fn is_known(&self, func: usize) -> bool {
        self.sites(func) != no_cells()
    }

    /// Machine code enters the body of function `func` by itself from now on:
    /// its first instruction is at `code`.
    pub fn open(&self, func: usize, code: *const u8) {
        if let Some(row) = self.rows.get(func) {
            row.code.set((code as u64).wrapping_add(DOOR as u64));
        }
    }

    /// Machine code calls the typed entry at `entry` by itself from now on, for
    /// a call of function `func` that fits it: it takes and gives what `takes`
    /// says ([`signature`]). A function has many, and here the one that was
    /// called last.
    pub fn open_entry(&self, func: usize, entry: *const u8, takes: u32) {
        if let Some(row) = self.rows.get(func) {
            row.takes.set(takes);
            row.entry.set(entry as u64);
        }
    }

    /// Where the typed entry of function `func` is that machine code calls, and
    /// what it takes. `None` where it calls none.
    #[inline(always)]
    pub fn entry(&self, func: usize) -> Option<(*const u8, u32)> {
        let row = self.rows.get(func)?;
        let entry = row.entry.get() as *const u8;
        (!entry.is_null()).then(|| (entry, row.takes.get()))
    }

    /// The runtime makes the calls of function `func` again, of its body and of
    /// its entries.
    pub fn shut(&self, func: usize) {
        if let Some(row) = self.rows.get(func) {
            row.code.set(self.refuses);
        }
        self.open_entry(func, core::ptr::null(), 0);
    }

    /// Whether machine code enters the body of function `func` by itself.
    #[inline(always)]
    pub fn is_open(&self, func: usize) -> bool {
        let row = self.rows.get(func);
        row.is_some_and(|row| row.code.get() != self.refuses)
    }

    /// How many times machine code called function `func` by itself since the
    /// last time somebody asked.
    pub fn take_calls(&self, func: usize) -> u64 {
        self.rows.get(func).map_or(0, |row| row.calls.take())
    }
}

#[cfg(target_pointer_width = "64")]
const _: () = {
    use crate::layout;
    use core::mem::{offset_of, size_of};
    assert!(size_of::<Frame>() == layout::FRAME_SIZE);
    assert!(offset_of!(Frame, marks) == layout::FRAME_MARKS);
    assert!(offset_of!(Frame, entered) == layout::FRAME_ENTERED);
    assert!(size_of::<Row>() == layout::FUNCTION_SIZE);
    assert!(offset_of!(Row, code) == layout::FUNCTION_CODE);
    assert!(offset_of!(Row, sites) == layout::FUNCTION_SITES);
    assert!(offset_of!(Row, consts) == layout::FUNCTION_CONSTS);
    assert!(offset_of!(Row, calls) == layout::FUNCTION_CALLS);
    assert!(offset_of!(Row, arity) == layout::FUNCTION_ARITY);
    assert!(offset_of!(Row, takes) == layout::FUNCTION_TAKES);
    assert!(offset_of!(Row, entry) == layout::FUNCTION_ENTRY);
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout;
    use core::sync::atomic::Ordering::Relaxed;

    /// What machine code does at a call at `pc`, with `steps` left: where the
    /// record on top is then.
    fn called(top: *mut Frame, pc: u32, steps: i64) -> *mut Frame {
        let new = top.wrapping_byte_add(layout::FRAME_SIZE);
        // SAFETY: a record of the room `top` was given out with.
        unsafe {
            new.byte_add(layout::FRAME_MARKS)
                .cast::<u32>()
                .write(NEW | pc);
            new.byte_add(layout::FRAME_ENTERED)
                .cast::<i64>()
                .write(steps);
        }
        new
    }

    /// Frames of the functions `0..n`, and room for a hundred.
    fn frames(n: u32) -> Frames {
        let mut all = Frames::default();
        for func in 0..n {
            all.push(Frame {
                func,
                ..Frame::default()
            });
        }
        assert!(all.settle(100, 100));
        all
    }

    #[test]
    fn a_call_machine_code_made_is_a_record_behind_the_last() {
        let mut all = frames(3);
        let (top, end) = all.room(2, 100);
        assert_eq!(all.number_of(top), Some(2));
        let at = called(called(top, 7, 5000), 9, -1);
        assert!(at.cast_const() < end);
        // The machine knows of none until it is told where the last one is.
        assert_eq!(all.len(), 3);
        let innermost = all.number_of(at).expect("a record");
        assert!(all.set_innermost(innermost));
        assert_eq!(all.len(), 5);
        let new: Vec<_> = all.iter().map(|f| f.called_at()).collect();
        assert_eq!(new, [None, None, None, Some(7), Some(9)]);
        assert_eq!((all[3].steps_then(), all[4].steps_then()), (5000, -1));
        // And of ones that ended, the same way.
        assert!(all.set_innermost(1));
        let left: Vec<_> = all.iter().map(|f| f.func).collect();
        assert_eq!(left, [0, 1]);
    }

    /// The VM makes calls of its own while machine code waits, as many as there can be. They end,
    /// and so does the one before them. Machine code finds its record where it was.
    #[test]
    fn the_records_stay_where_they_are_however_many_there_are() {
        let mut all = frames(3);
        let (top, _) = all.room(2, 100);
        for func in 3..100 {
            all.push(Frame {
                func,
                ..Frame::default()
            });
        }
        assert_eq!((all.number_of(top), all.len()), (Some(2), 100));
        assert!(!all.set_innermost(100), "there are no more");
        assert!(all.set_innermost(1));
        let left: Vec<_> = all.iter().map(|f| f.func).collect();
        assert_eq!(left, [0, 1]);
        assert!(all.settle(100, 100));
        assert_eq!(all.room(2, 100).0, top);
    }

    #[test]
    fn the_room_is_as_many_records_as_may_be_and_as_there_is_memory_for() {
        let mut all = frames(5);
        let (top, end) = all.room(4, 9);
        let behind = |top: *mut Frame, end: *const Frame| {
            (end as usize).wrapping_sub(top as usize) as isize / size_of::<Frame>() as isize - 1
        };
        assert_eq!(behind(top, end), 4);
        // None where no more may be, and none where more are there already.
        for (most, left) in [(5, 0), (4, -1), (0, -5)] {
            let (top, end) = all.room(4, most);
            assert_eq!(behind(top, end), left);
            assert!(top.wrapping_add(1).cast_const() >= end);
        }
        // Where more may be than there is memory for, that many but for one, which is written
        // before anybody looks.
        let (top, end) = all.room(4, usize::MAX);
        assert_eq!((behind(top, end), all.number_of(end)), (94, Some(99)));
        assert!(all.number_of(end.wrapping_add(1)).is_none());
    }

    #[test]
    fn every_place_in_the_room_has_a_record() {
        let mut all = frames(2);
        assert!(all.set_innermost(99));
        assert!(all[2..].iter().all(|f| *f == Frame::ZERO));
        assert_eq!(Frame::ZERO, Frame::default());
        assert_eq!(all.ever(1, 100).len(), 99);
        assert!(all.ever(1, 101).is_empty() && all.ever(2, 1).is_empty());
        // What was pushed and popped is a record as well.
        while all.pop().is_some() {}
        assert!(all.is_empty() && all.last().is_none());
        assert_eq!(all.ever(0, 3)[1].func, 1);
    }

    #[test]
    fn an_address_outside_the_room_is_no_record() {
        let mut all = Frames::default();
        all.push(Frame::default());
        all.push(Frame::default());
        // Records that may move have no room behind them, and machine code none on them.
        let last: *const Frame = &all[1];
        assert_eq!(all.number_of(last), None);
        assert!(!all.set_innermost(2) && all.len() == 2);
        let (top, end) = all.room(1, usize::MAX);
        assert!(top.cast_const() >= end && all.ever(0, 1).is_empty());
        assert!(all.settle(10, 10));
        let (top, end) = all.room(1, usize::MAX);
        let top = top.cast_const();
        for wrong in [
            top.wrapping_sub(2),
            top.wrapping_byte_add(8),
            end.wrapping_add(1),
            core::ptr::null(),
        ] {
            assert_eq!(all.number_of(wrong), None);
        }
        assert!(!all.set_innermost(10));
        assert_eq!(all.len(), 2);
    }

    #[test]
    fn a_record_says_how_deep_it_is_once_the_runtime_saw_it() {
        let mut frame = Frame {
            marks: NEW | MAX_CALL_PC,
            entered: -7i64 as u64,
            nest: 2,
            held_nest: 3,
            ..Frame::default()
        };
        assert_eq!(frame.called_at(), Some(MAX_CALL_PC));
        assert_eq!((frame.steps_then(), frame.loops()), (-7, 5));
        frame.marks = HERE;
        assert_eq!(frame.called_at(), None);
        frame.set_depth(4000, 12);
        assert_eq!(frame.depth(), (4000, 12));
    }

    #[test]
    fn what_a_record_said_before_is_there_until_another_call_is_taken_in() {
        let mut all = frames(5);
        for (n, frame) in all.iter_mut().enumerate() {
            frame.up = n as u32 * 10;
        }
        let (top, _) = all.room(1, 100);
        // Three ended, and one was called there since.
        called(top, 7, 5000);
        assert!(all.set_innermost(2));
        let ups = |all: &Frames, first, last| -> Vec<u32> {
            all.ever(first, last).iter().map(|f| f.up).collect()
        };
        assert_eq!(all[2].called_at(), Some(7));
        assert_eq!(ups(&all, 2, 5), [20, 30, 40]);
        assert_eq!(ups(&all, 3, 3), [0u32; 0]);
        // Each place in the room has one, and behind it there is none.
        assert_eq!(all.ever(0, 100).len(), 100);
        assert!(all.ever(0, 101).is_empty());
        assert!(all.ever(3, 2).is_empty());
        assert!(Frames::default().ever(0, 1).is_empty());
    }

    #[test]
    fn machine_code_calls_what_is_open_and_nothing_else() {
        let functions = Functions::of([4, 1, 300]);
        let (sites, consts) = ([1u64, 2], [0u8; 16]);
        assert!((0..4).all(|f| !functions.is_known(f) && !functions.is_open(f)));
        functions.know(1, sites.as_ptr(), consts.as_ptr());
        functions.open(1, sites.as_ptr().cast());
        assert!(functions.is_known(1) && functions.is_open(1));
        assert!(!functions.is_known(0) && !functions.is_open(2));
        // As machine code finds it.
        let words = |func: usize| -> [u64; 6] {
            // SAFETY: a row of the table.
            unsafe { functions.first().cast::<[u64; 6]>().add(func).read() }
        };
        let (at, held) = (sites.as_ptr() as u64, consts.as_ptr() as u64);
        let door = at + DOOR as u64;
        assert_eq!(words(1), [door, at, held, 0, 1, 0]);
        // Of any other function there is code that refuses the call, and cells of nothing.
        let refuses = crate::loader::refuses() + DOOR as u64;
        let nothing = no_cells() as u64;
        assert_eq!(words(0), [refuses, nothing, 0, 0, 4, 0]);
        assert_eq!(words(2), [refuses, nothing, 0, 0, 300, 0]);
        assert!(refuses != 0 && NO_CELLS.iter().all(|cell| cell.load(Relaxed) == 0));
        // Where a function's own value says it is.
        let first = functions.first() as usize;
        let rows = [0, 1, 2, 3].map(|func| functions.row(func));
        assert_eq!(rows, [first, first + 48, first + 96, 0]);
        // What it counted there is taken once.
        // SAFETY: as above, and nobody else is in the table.
        unsafe { functions.first().cast_mut().add(6 + 3).write(12) };
        assert_eq!((functions.take_calls(1), functions.take_calls(1)), (12, 0));
        // A typed entry beside the body, with what it takes in the half of a
        // word that the arity leaves.
        let takes = signature(&[Ty::Int, Ty::Float], Ty::Bool);
        assert_eq!(functions.entry(1), None);
        functions.open_entry(1, sites.as_ptr().cast(), takes);
        assert_eq!(functions.entry(1), Some((sites.as_ptr().cast(), takes)));
        let arity = 1 | u64::from(takes) << 32;
        assert_eq!(words(1), [door, at, held, 0, arity, at]);
        assert_eq!(functions.entry(2), None);
        // A function that is shut keeps what its own body needs.
        functions.shut(1);
        assert!(functions.is_known(1) && !functions.is_open(1));
        assert_eq!(words(1)[..2], [refuses, at]);
        assert_eq!(functions.entry(1), None);
        // One the program does not have is none.
        functions.open(9, sites.as_ptr().cast());
        assert_eq!((functions.is_open(9), functions.take_calls(9)), (false, 0));
    }

    #[test]
    fn a_signature_tells_any_two_kinds_of_entry_apart() {
        let types = [Ty::Null, Ty::Bool, Ty::Int, Ty::Float];
        // Every row of up to four arguments, and the longest.
        let mut rows = vec![vec![]];
        for n in 1..=4 {
            let shorter: Vec<Vec<Ty>> = rows.iter().filter(|r| r.len() == n - 1).cloned().collect();
            for ty in types {
                rows.extend(shorter.iter().map(|r| [&r[..], &[ty]].concat()));
            }
        }
        for ty in types {
            rows.push(vec![ty; crate::MAX_ARGS]);
        }
        let mut seen = std::collections::BTreeSet::new();
        let all = rows.iter().flat_map(|row| types.map(|ret| (row, ret)));
        for (row, ret) in all.clone() {
            assert!(seen.insert(signature(row, ret)), "{row:?} {ret:?}");
            assert_ne!(signature(row, ret), 0);
        }
        assert_eq!(seen.len(), all.count());
        assert_eq!(seen.len(), 4 * (1 + 4 + 16 + 64 + 256 + 4));
    }
}
