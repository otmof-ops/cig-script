// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! The layout of a `native` section's body: the code, the entry table,
//! the site table, the body table, the call table, the resume table and the
//! footer.
//!
//! ```text
//! code           the machine code, from the body's first byte
//! zero padding   to a multiple of 8
//! entry table    count x 24 bytes
//! site table     count x 24 bytes
//! body table     count x 24 bytes: func u32, offset u32, and the first and
//!                the count, u32 each, of its resume points and of its calls
//! call table     count x 16 bytes: within u32, pc u32, func u32, 4 reserved
//! resume table   count x 4 bytes:  pc u32
//! zero padding   to a multiple of 8
//! footer         80 bytes, at the body's end
//! ```
//!
//! Every integer is little-endian. [`Section::to_bytes`] writes a body
//! and [`Tables::parse`] and [`Section::parse`] read one. A body is
//! hostile data to the reader: it never panics, never reads out of
//! bounds, and allocates nothing a body's own length does not bound.
//!
//! **A section has exactly one encoding.** The writer and the reader
//! apply the same rules (`check`, below), every reserved byte is
//! zero, and every field that a site's kind does not use is zero. So
//! `parse` of what `to_bytes` wrote gives the section back, and
//! `to_bytes` of what `parse` read gives the same bytes back.

#![forbid(unsafe_code)]

use core::cmp::Ordering;
use core::fmt;

/// The footer's first eight bytes.
pub const MAGIC: [u8; 8] = *b"CIGNATV1";

/// The format version this crate writes and reads. Version 3 has the calls a
/// body has in place ([`Placed`]), and version 4 the function each is of.
pub const VERSION: u32 = 4;

/// The interface version this crate writes and reads: the context's
/// layout, the entry convention, [`MAX_FRAME`], and the body's
/// signature and the helpers' table ([`MAX_BODY_FRAME`]). Interface 3
/// has a field's distance in its site's cell ([`Context::sites`](crate::Context::sites)),
/// where 2 had its place alone and the step from one value to the next
/// came with each map. Interface 4 has registers of 16 bytes
/// ([`value::SIZE`](crate::value::SIZE)), where they were 24. Interface 5
/// has [`Helpers::take`](crate::Helpers::take) where 4 had `elem`, and
/// [`Helpers::look`](crate::Helpers::look) after it. Interface 6 has
/// [`Helpers::captured`](crate::Helpers::captured) after those. Interface 7
/// has calls in place ([`Placed`]): [`Context::within`](crate::Context::within),
/// [`Context::placed`](crate::Context::placed),
/// [`Helpers::run_in`](crate::Helpers::run_in) and the two after it.
/// Interface 8 has them of calls through a value too:
/// [`Helpers::which`](crate::Helpers::which) and
/// [`Helpers::captured_in`](crate::Helpers::captured_in). Interface 9 has
/// [`Context::ways`](crate::Context::ways), and a push whose value moves.
/// Interface 10 has the layout of a list's block and of a map's
/// ([`mod@block`](crate::block)), and the count every block begins with.
/// Interface 11 has the records of the calls and a row for each function
/// ([`mod@frames`](crate::frames)), a body that is entered by another one
/// ([`layout::ARGUMENTS`](crate::layout::ARGUMENTS)), and
/// [`Helpers::carry`](crate::Helpers::carry). It has the layout of a function
/// value's block ([`block::ROW`](crate::block::ROW)) and of a text's
/// ([`text::SAID`](crate::text::SAID)). A body's site cells are in its
/// function's row, where they were in the context, and beside them is a typed
/// entry of the function for machine code to call
/// ([`layout::FUNCTION_ENTRY`](crate::layout::FUNCTION_ENTRY)). In interface
/// 12 [`Helpers::quick`](crate::Helpers::quick) runs a write of a field its map
/// has not got: the map has another shape after it, and its entries may lie
/// elsewhere. Before that it left such a write to the interpreter. Interface
/// 13 has the values of a map that has a shape side by side, 16 bytes each
/// ([`block::ENTRY`](crate::block::ENTRY)), where a key lay in front of each,
/// and the shape itself four bytes earlier in the map's block
/// ([`block::SHAPE`](crate::block::SHAPE)). And a function's row says where
/// its site cells are from the time it is loaded
/// ([`layout::FUNCTION_SITES`](crate::layout::FUNCTION_SITES)), where that was
/// so once it had a body that ran. And no list and no map is borrowed while a
/// body runs, which a body had to ask before it read or wrote one
/// ([`mod@block`](crate::block)). Interface 14 has new blocks that native code
/// fills by itself ([`Helpers::new_map`](crate::Helpers::new_map),
/// [`Helpers::new_list`](crate::Helpers::new_list)), and
/// [`Helpers::let_go`](crate::Helpers::let_go) for what a body lets go of.
/// Interface 15 has the texts of one character in the context
/// ([`Context::letters`](crate::Context::letters)), a list that is made longer
/// where it lies ([`Helpers::repeated`](crate::Helpers::repeated)), and an answer
/// to whether two values are equal or in order that needs no frame
/// ([`Helpers::compares`](crate::Helpers::compares)). And in it a function that
/// returns leaves nothing in its registers, and nothing is left above a body's when
/// it is entered or a helper comes back ([`mod@frames`](crate::frames)): before that
/// whoever was called there next let go of what it found. In interface 16 a call's
/// first arguments and its result come in registers of the machine's, and the
/// arguments are lent ([`layout::ARGUMENTS`](crate::layout::ARGUMENTS)). And the VM
/// waits for no `try.enter` and no `try.leave` of a function that is quiet (cig-script's
/// decision 0038): a body leaves them out, and an error that leaves it finds its
/// handler by the pc it was raised at. A VM before that would send it past its `try`.
/// The blocks of lists and of maps are cig's own since then, too, and lie otherwise: the
/// values of either can be in the block itself, and the second half of the word that says
/// whether somebody has it open is its state ([`block::STATE`](crate::block::STATE)). The
/// word that has a map's shape says by a bit whether they are
/// ([`block::ELSEWHERE`](crate::block::ELSEWHERE)). And an `add`, an `addk` or an
/// `interp.l` that writes the register of its first operand may make a text or a list
/// longer in the place into which the next instruction puts it (cig-script's decision 0033,
/// point 9). So a body that has the VM run one has the registers that the next instruction
/// reads in the frame, too. In interface 17
/// [`Helpers::captured`](crate::Helpers::captured) says where the value of a cell lies that a
/// register of the body's own function carries
/// ([`layout::OWN_CELL`](crate::layout::OWN_CELL)), and a function that has such registers
/// may have calls in place, which was no body before. In interface 18 a body in the code of
/// a script's runs has a way in at the first instruction of each loop that is machine code.
/// A run leaves any body at any step (cig-script's decision 0017), and a loop without a way
/// in is the bytecode's from its first turn to its last. The builtins that look at nothing but
/// their arguments are called with no frame since then, and texts are put together the same way
/// ([`Helpers::builtin`](crate::Helpers::builtin)). And the runtime says where the value under
/// a key of a map lies ([`Helpers::at_key`](crate::Helpers::at_key)), and gives a list room for
/// an item that the body puts there ([`Helpers::make_room`](crate::Helpers::make_room)). And a body may have the
/// walk of a list's `map` or `filter` in place, with the function that it calls: a row at a
/// `callm` says so ([`Placed`], [`layout::WALK_LIST`](crate::layout::WALK_LIST)). A VM without
/// that refuses the row, and with it the body. And the cell of an instruction that writes a
/// field says which shape a map had before it got it
/// ([`layout::FIELD_FROM`](crate::layout::FIELD_FROM)), so a body gives a map its field by itself.
/// Interface 19 has functions made with no frame, from what a body says that they capture
/// ([`Helpers::new_function`](crate::Helpers::new_function)).
/// In interface 20 a list's block has a length for whole numbers, floats and bools each beside the
/// one for values ([`block::LIST_INTS`](crate::block::LIST_INTS)), and how much room it has in the
/// four bytes behind those ([`block::LIST_ROOM`](crate::block::LIST_ROOM)). No list has anything but
/// values in it yet.
/// Interface 21 has another way to call a body ([`layout::ARGUMENTS`](crate::layout::ARGUMENTS)): who
/// makes the call writes its record, and hands over where that is, the steps that are left and the
/// function's registers. The registers and the records of a machine stay where they are from then on
/// ([`mod@room`](crate::room)), and a function's row always says something that can be called and
/// read ([`Functions`](crate::frames::Functions)).
/// From interface 22 on a function that is handed to a call in place needn't be made: behind the
/// rows of a body's calls there may be one for each register that would have such a function
/// ([`Placed::LATE`]). And a variable that only such functions share needs no cell while machine
/// code runs, which a row says as well. A VM before that refuses such a row, and with it the body.
/// From interface 24 on a body says to the runtime where it put a list, a map or a function into a
/// list or a map that was there ([`Helpers::stored`](crate::Helpers::stored)). That may have closed
/// a ring of them, which the runtime looks for since then (cig-script's decision 0050).
pub const INTERFACE: u32 = 24;

/// A `native` body starts at a file offset that is a multiple of this:
/// the largest unit any target maps a file in (4 KiB pages on x86-64
/// Linux, up to 64 KiB on aarch64 Linux, 16 KiB on Apple's systems, a
/// 64 KiB granularity on Windows), so the code can be mapped where it
/// lies.
pub const ALIGN: u64 = 65_536;

/// The most arguments an entry takes.
pub const MAX_ARGS: usize = 8;

/// The most entries one function has: the rows of argument types it is
/// compiled for. A caller looks through them at a call.
pub const MAX_ROWS: usize = 16;

/// The most stack one call of any function in a section uses through
/// its entry, in bytes: its frame, with the return address and the
/// saved frame pointer. It is part of interface 2. The code generator
/// compiles no function whose entry needs more, and a caller that lets
/// native code go `depth_left` calls deep counts on `depth_left *
/// MAX_FRAME` bytes of stack being enough.
///
/// It is no larger than the smallest guard page, so a chain of calls
/// that did run off a stack would touch the guard page and not jump it.
pub const MAX_FRAME: usize = 4096;

/// The most stack one call of any body in a section uses, in bytes.
/// The code generator compiles no body whose frame is larger, and the
/// VM enters a body only where the stack has room for it.
pub const MAX_BODY_FRAME: usize = 65_536;

/// The footer's length.
pub const FOOTER_LEN: usize = 80;

/// An entry's length in the table.
pub const ENTRY_LEN: usize = 24;

/// A site's length in the table.
pub const SITE_LEN: usize = 24;

/// A body's length in the table.
pub const BODY_LEN: usize = 24;

/// A call in place's length in the table.
pub const PLACED_LEN: usize = 16;

/// A resume point's length in the table.
pub const RESUME_LEN: usize = 4;

/// The type of a value native code holds.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Ty {
    /// `null`. Its slot is zero.
    Null = 0,
    /// A bool: its slot is 0 or 1.
    Bool = 1,
    /// A 64-bit signed integer.
    Int = 2,
    /// A 64-bit IEEE 754 float: its slot is the float's bits.
    Float = 3,
}

impl Ty {
    /// The type's code in a table.
    pub const fn as_u8(self) -> u8 {
        self as u8
    }

    /// The type a code names.
    pub const fn from_u8(v: u8) -> Option<Ty> {
        match v {
            0 => Some(Ty::Null),
            1 => Some(Ty::Bool),
            2 => Some(Ty::Int),
            3 => Some(Ty::Float),
            _ => None,
        }
    }

    const fn is_number(self) -> bool {
        matches!(self, Ty::Int | Ty::Float)
    }
}

/// The machine a section's code is for.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Arch {
    /// x86-64.
    X86_64 = 1,
    /// 64-bit ARM.
    Aarch64 = 2,
}

impl Arch {
    /// The architecture's code in the footer.
    pub const fn as_u32(self) -> u32 {
        self as u32
    }

    /// The architecture a code names.
    pub const fn from_u32(v: u32) -> Option<Arch> {
        match v {
            1 => Some(Arch::X86_64),
            2 => Some(Arch::Aarch64),
            _ => None,
        }
    }

    /// The architecture this crate was built for, when it has a code.
    pub const fn host() -> Option<Arch> {
        if cfg!(target_arch = "x86_64") {
            Some(Arch::X86_64)
        } else if cfg!(target_arch = "aarch64") {
            Some(Arch::Aarch64)
        } else {
            None
        }
    }

    /// What every entry's offset and the code's length are a multiple
    /// of: an instruction's size where it is fixed, 1 where it is not. A
    /// jump to an address that is not a multiple of it faults.
    pub const fn code_align(self) -> u32 {
        match self {
            Arch::X86_64 => 1,
            Arch::Aarch64 => 4,
        }
    }
}

/// Why native code left: the status an entry returns. 0 is not an exit:
/// the entry returned its result.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Exit {
    /// A binary operator cannot give a result. The site names the
    /// operator and the operands' types; the context holds the operands.
    Operator = 1,
    /// Unary minus overflowed. The context's `left` is the operand.
    Negate = 2,
    /// A range wider than the limit. The context's `left` and `right`
    /// are its bounds.
    Range = 3,
    /// The step budget is spent.
    Budget = 4,
    /// The call depth is reached.
    Depth = 5,
}

impl Exit {
    /// The exit's code: a site's kind byte and an entry's status.
    pub const fn as_u8(self) -> u8 {
        self as u8
    }

    /// The exit a code names. `None` for 0 and for any other value.
    pub const fn from_u8(v: u8) -> Option<Exit> {
        match v {
            1 => Some(Exit::Operator),
            2 => Some(Exit::Negate),
            3 => Some(Exit::Range),
            4 => Some(Exit::Budget),
            5 => Some(Exit::Depth),
            _ => None,
        }
    }
}

/// A binary operator, numbered as cig's own `BinOp` is.
pub type Op = u8;

/// The operators a site can name.
pub mod op {
    use super::Op;
    /// `+`
    pub const ADD: Op = 0;
    /// `-`
    pub const SUB: Op = 1;
    /// `*`
    pub const MUL: Op = 2;
    /// `/`
    pub const DIV: Op = 3;
    /// `%`
    pub const REM: Op = 4;
    /// `<`
    pub const LT: Op = 7;
    /// `<=`
    pub const LE: Op = 8;
    /// `>`
    pub const GT: Op = 9;
    /// `>=`
    pub const GE: Op = 10;
}

/// Which functions of the module the build gave a body.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Rule {
    /// No function has a body.
    None = 0,
    /// A function has a body when one of its loops is faster as machine
    /// code, by the compiler's own reckoning, and the body is entered
    /// at those loops.
    Loops = 1,
    /// Every function has a body, entered at every resume point the
    /// bytecode has: a build for tests, where every body should run. A
    /// runtime enters such a body whatever its guesses do.
    Every = 2,
}

impl Rule {
    /// The rule's code in the footer.
    pub const fn as_u32(self) -> u32 {
        self as u32
    }

    /// The rule a code names.
    pub const fn from_u32(v: u32) -> Option<Rule> {
        match v {
            0 => Some(Rule::None),
            1 => Some(Rule::Loops),
            2 => Some(Rule::Every),
            _ => None,
        }
    }
}

/// A call a body has in place: machine code of the function it calls
/// is where the call was, and no frame is made for it.
///
/// **Which function.** A `callf` names it. A `call` calls the function in
/// `R(A)`, so machine code of one is behind a question
/// ([`Helpers::which`](crate::Helpers::which)), and one place can have a row
/// for each function it is made for.
///
/// **On which registers.** The ones the call would give it: the function's
/// `R(0)` is `R(A + 1)` of the function the call is in, so its arguments are
/// where the bytecode puts them, and every register of it is at a place in the
/// body's frame that both sides reckon from the bytecode alone.
///
/// **By a builtin.** A `callm` of a list's `map` or `filter` calls a function for each
/// item. A body has all of it in place: the walk over the list, on registers behind those of
/// the function ([`layout::WALK_LIST`](crate::layout::WALK_LIST) and those that follow it),
/// and the call of the function that is made in there, which is this row. If the runtime
/// has to go on inside that call, what it gives goes to the walk, and the rest of the
/// walk is the builtin's. So whatever the body has done by then stays done, and nothing is
/// done twice. Between two calls no body stops.
///
/// **What the runtime does for one.** Nothing while machine code runs. Where
/// somebody has to see the frame, it makes it, from this row: when the body
/// asks for an instruction of the function to be run, and when the body
/// returns a stop inside it ([`Context::within`](crate::Context::within)).
///
/// **A function that nobody has made.** In `each(xs, pack(x) { .. })` a body can have the call of
/// `each` in place, and in there the one of the function that it's handed. Then nobody needs a value
/// of that function, and the body makes none: null lies in the register of the argument. Whoever makes
/// the frame of `each` wants the value, since the bytecode calls what that register has. So behind the
/// rows of all calls there is one for each such register ([`Placed::LATE`]). Its `within` is the call
/// whose frame wants it, and its `pc` the instruction of the function around that call which would have
/// put it there: the `closure`, or a `mov` from another such register, that hands it on. Its `func` is
/// the function. When a body goes on by itself inside of such a call, null is in these registers again.
///
/// **A variable that nobody shares.** What `total` is in `each(xs, pack(x) { total += x })` the bytecode
/// has in a cell, since two functions share it. Where no value is made of any function that would, a
/// body has it in the register by itself. A row says so that is of no call: [`Placed::LATE`] alone is
/// its `within`, its `pc` the `cellnew`, and its `func` the body's own function. The runtime takes the
/// value out of the cell before the body is entered, and makes a cell for it where that has stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Placed {
    /// The call it is inside of, by its place among the body's
    /// [`calls`](Body::calls) counted from 1; 0 where it is a call of the
    /// body's own function.
    pub within: u32,
    /// The pc of the `callf` or the `call` in that function.
    pub pc: u32,
    /// The function it calls, by its index in the module.
    pub func: u32,
}

impl Placed {
    /// With this in [`within`](Placed::within) the row is no call's: a register of the call that the
    /// other bits name has a function that nobody has made, or a variable of the body's own function
    /// has no cell where they name none. All such rows are behind those of the calls.
    pub const LATE: u32 = 1 << 31;
}

/// One function's body: the function's index in the module (0 is the
/// top level), where its code starts, and the pcs it can be entered at.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Body {
    /// The function's index in the bytecode module. 0 is the top level.
    pub func: u32,
    /// The offset of the body's first instruction in the code.
    pub offset: u32,
    /// The pcs the body can be entered at, strictly ascending. The
    /// first is `0`. Its index here is the `at` the body is entered
    /// with.
    pub resumes: Vec<u32>,
    /// The calls it has in place, each after the one it is inside of. Machine
    /// code names one by its place here, counted from 1. Behind them are the registers of theirs that
    /// have a function which nobody has made ([`Placed::LATE`]).
    pub calls: Vec<Placed>,
}

/// One specialization: a function, a row of argument types, and where
/// its entry is in the code.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Entry {
    /// The function's index in the bytecode module.
    pub func: u32,
    /// The offset of the entry's first instruction in the code.
    pub offset: u32,
    /// The arguments' types, at most [`MAX_ARGS`]. Every entry of one
    /// function has as many as the function has parameters.
    pub args: Vec<Ty>,
    /// The result's type.
    pub ret: Ty,
}

/// A place native code can leave from.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Site {
    /// Where the instruction starts in the source, in bytes.
    pub start: u32,
    /// Where it ends.
    pub end: u32,
    /// Its line.
    pub line: u32,
    /// Its column.
    pub col: u32,
    /// What happens there.
    pub kind: Exit,
    /// For [`Exit::Operator`], the operator ([`op`]); otherwise 0.
    pub op: Op,
    /// The left operand's type. [`Ty::Null`] where the kind has none.
    pub left: Ty,
    /// The right operand's type. [`Ty::Null`] where the kind has none.
    pub right: Ty,
    /// The place is inside a loop of its function.
    pub in_loop: bool,
}

/// A section, whole: what the code generator makes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    /// The machine the code is for.
    pub arch: Arch,
    /// The BLAKE3 in the header of the bytecode module the code was
    /// compiled from.
    pub module: [u8; 32],
    /// The machine code.
    pub code: Vec<u8>,
    /// The entries, sorted by function and then by argument types.
    pub entries: Vec<Entry>,
    /// The sites. Native code names one by its index.
    pub sites: Vec<Site>,
    /// The bodies, strictly ascending by function.
    pub bodies: Vec<Body>,
    /// Which functions of the module the build gave a body.
    pub rule: Rule,
}

/// A section without its code: what a runtime keeps while the code
/// stays in the file it is mapped from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tables {
    /// The machine the code is for.
    pub arch: Arch,
    /// The BLAKE3 in the header of the bytecode module the code was
    /// compiled from.
    pub module: [u8; 32],
    /// The code's length: the body's first `code_len` bytes.
    pub code_len: u32,
    /// The entries, sorted by function and then by argument types.
    pub entries: Vec<Entry>,
    /// The sites.
    pub sites: Vec<Site>,
    /// The bodies, strictly ascending by function.
    pub bodies: Vec<Body>,
    /// Which functions of the module the build gave a body.
    pub rule: Rule,
}

/// Why bytes are not a section's body, or a [`Section`] is not one
/// [`Section::to_bytes`] writes. `at` is an entry's or a site's index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormatError {
    /// The body is shorter than a footer.
    TooShort {
        /// The body's length.
        len: usize,
    },
    /// The footer does not start with [`MAGIC`].
    BadMagic {
        /// What it starts with.
        found: [u8; 8],
    },
    /// The format version is not [`VERSION`].
    BadVersion {
        /// The version found.
        found: u32,
    },
    /// The architecture's code names none.
    BadArch {
        /// The code found.
        found: u32,
    },
    /// The interface version is not [`INTERFACE`].
    BadInterface {
        /// The version found.
        found: u32,
    },
    /// The code, its padding, the two tables and the footer do not add
    /// up to the body.
    BadLength {
        /// The body's length.
        body: u64,
        /// What the footer's counts add up to.
        declared: u64,
    },
    /// More code, entries or sites than a 32-bit count holds.
    TooMany {
        /// `"bytes of code"`, `"entries"` or `"sites"`.
        what: &'static str,
        /// How many.
        count: usize,
    },
    /// A byte of the padding after the code is not zero.
    NonzeroPadding {
        /// The byte's offset in the body.
        offset: usize,
    },
    /// A reserved byte is not zero.
    NonzeroReserved {
        /// `"entry"`, `"site"` or `"footer"`.
        region: &'static str,
        /// The entry's or site's index; 0 for the footer.
        at: usize,
        /// The byte's offset in the entry, the site or the footer.
        offset: usize,
    },
    /// An entry has more than [`MAX_ARGS`] arguments.
    TooManyArgs {
        /// The entry.
        at: usize,
        /// How many it has.
        count: usize,
    },
    /// A byte that should name a [`Ty`] names none.
    BadType {
        /// `"an entry's result"`, `"an entry's argument"`, `"a site's
        /// left operand"` or `"a site's right operand"`.
        what: &'static str,
        /// The entry or site.
        at: usize,
        /// The byte.
        value: u8,
    },
    /// An argument slot past an entry's argument count is not zero.
    NonzeroUnusedArg {
        /// The entry.
        at: usize,
        /// The slot.
        slot: usize,
    },
    /// An entry's offset is not inside the code.
    EntryOutsideCode {
        /// The entry.
        at: usize,
        /// Its offset.
        offset: u32,
        /// The code's length.
        code_len: u32,
    },
    /// The code's length or an entry's offset is not a multiple of the
    /// architecture's instruction size ([`Arch::code_align`]).
    Misaligned {
        /// `"the code's length"` or `"an entry's offset"`.
        what: &'static str,
        /// The entry; 0 for the code's length.
        at: usize,
        /// The value.
        value: u32,
        /// What it must be a multiple of.
        align: u32,
    },
    /// Two entries of one function have different argument counts.
    ArgCountDiffers {
        /// The later entry.
        at: usize,
    },
    /// A function has more than [`MAX_ROWS`] entries.
    TooManyRows {
        /// The first entry past the limit.
        at: usize,
    },
    /// An entry sorts before the one it follows (by function, then by
    /// argument types).
    EntriesOutOfOrder {
        /// The later entry.
        at: usize,
    },
    /// An entry has the function and the argument types of the one it
    /// follows.
    DuplicateEntry {
        /// The later entry.
        at: usize,
    },
    /// A site's kind byte names no [`Exit`].
    BadExit {
        /// The site.
        at: usize,
        /// The byte.
        value: u8,
    },
    /// A site's operator is not one its kind allows: an operator that
    /// can leave for [`Exit::Operator`], 0 for every other kind.
    BadOp {
        /// The site.
        at: usize,
        /// The operator.
        value: u8,
    },
    /// A site's operand types are not ones its kind and operator leave
    /// with.
    BadOperands {
        /// The site.
        at: usize,
    },
    /// A site's flags set a bit other than bit 0.
    BadFlags {
        /// The site.
        at: usize,
        /// The flags.
        value: u8,
    },
    /// A site ends before it starts.
    BadSpan {
        /// The site.
        at: usize,
    },
    /// A body's offset is not inside the code.
    BodyOutsideCode {
        /// The body.
        at: usize,
        /// Its offset.
        offset: u32,
        /// The code's length.
        code_len: u32,
    },
    /// A body sorts the same as, or before, the one it follows (by
    /// function).
    BodiesOutOfOrder {
        /// The later body.
        at: usize,
    },
    /// A body has no resume point.
    BodyWithoutResume {
        /// The body.
        at: usize,
    },
    /// A body's resume points are not strictly ascending.
    ResumesOutOfOrder {
        /// The body.
        at: usize,
        /// The pc that sorts out of order.
        pc: u32,
    },
    /// A body's `first` or `count` does not place its resume points as
    /// the run of pcs following the previous body's.
    ResumeRunMismatch {
        /// The body.
        at: usize,
        /// The `first` and `count` found.
        found: (u32, u32),
        /// Where the run should start, and how many are left.
        expected: (u32, u32),
    },
    /// The resume table has pcs no body's `first`/`count` reaches.
    ResumeTableHasExtra {
        /// How many pcs are past the last body's run.
        extra: u32,
    },
    /// The same as [`FormatError::ResumeRunMismatch`], of a body's calls.
    CallRunMismatch {
        /// The body.
        at: usize,
        /// The `first` and `count` found.
        found: (u32, u32),
        /// Where the run should start, and how many are left.
        expected: (u32, u32),
    },
    /// The call table has rows no body's run reaches.
    CallTableHasExtra {
        /// How many rows are past the last body's run.
        extra: u32,
    },
    /// A call in place says it is inside of itself, a later one, or none.
    CallWithinNone {
        /// The body.
        at: usize,
        /// The call, by its place among the body's.
        call: usize,
        /// What it says it is inside of.
        within: u32,
    },
    /// The footer's `rule` is not 0, 1 or 2.
    BadRule {
        /// The code found.
        found: u32,
    },
}

impl fmt::Display for FormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use FormatError::*;
        match self {
            TooShort { len } => write!(f, "the body is {len} bytes, shorter than its footer"),
            BadMagic { found } => write!(f, "the footer starts with {found:02x?}, not `CIGNATV1`"),
            BadVersion { found } => write!(f, "format version {found}; this reads {VERSION}"),
            BadArch { found } => write!(f, "architecture code {found} names none"),
            BadInterface { found } => {
                write!(f, "interface version {found}; this reads {INTERFACE}")
            }
            BadLength { body, declared } => write!(
                f,
                "the body is {body} bytes, and its footer's counts add up to {declared}"
            ),
            TooMany { what, count } => write!(f, "{count} {what}, more than a section holds"),
            NonzeroPadding { offset } => {
                write!(f, "the padding byte at offset {offset} is not zero")
            }
            NonzeroReserved { region, at, offset } => write!(
                f,
                "reserved byte {offset} of {region} {at} is not zero"
            ),
            TooManyArgs { at, count } => write!(
                f,
                "entry {at} has {count} arguments, more than {MAX_ARGS}"
            ),
            BadType { what, at, value } => write!(f, "{what} ({at}) has type code {value}"),
            NonzeroUnusedArg { at, slot } => write!(
                f,
                "entry {at}'s argument slot {slot} is past its argument count and not zero"
            ),
            EntryOutsideCode {
                at,
                offset,
                code_len,
            } => write!(
                f,
                "entry {at} is at offset {offset}, outside the {code_len} bytes of code"
            ),
            Misaligned {
                what,
                at,
                value,
                align,
            } => write!(f, "{what} ({at}) is {value}, not a multiple of {align}"),
            TooManyRows { at } => write!(
                f,
                "entry {at} is its function's entry number {}, and a function has at most {MAX_ROWS}",
                MAX_ROWS + 1
            ),
            ArgCountDiffers { at } => write!(
                f,
                "entry {at} has another argument count than the entry before it, of the same function"
            ),
            EntriesOutOfOrder { at } => write!(
                f,
                "entry {at} sorts before the entry it follows (by function, then by argument types)"
            ),
            DuplicateEntry { at } => write!(
                f,
                "entry {at} repeats the function and the argument types of the entry before it"
            ),
            BadExit { at, value } => write!(f, "site {at} has kind {value}, which names no exit"),
            BadOp { at, value } => write!(
                f,
                "site {at} has operator {value}, which its kind does not allow"
            ),
            BadOperands { at } => write!(
                f,
                "site {at} has operand types its kind and operator do not leave with"
            ),
            BadFlags { at, value } => {
                write!(f, "site {at} has flags {value:#04x}; only bit 0 is defined")
            }
            BadSpan { at } => write!(f, "site {at} ends before it starts"),
            BodyOutsideCode {
                at,
                offset,
                code_len,
            } => write!(
                f,
                "body {at} is at offset {offset}, outside the {code_len} bytes of code"
            ),
            BodiesOutOfOrder { at } => write!(
                f,
                "body {at} sorts before the body it follows, or shares its function"
            ),
            BodyWithoutResume { at } => write!(f, "body {at} has no resume point"),
            ResumesOutOfOrder { at, pc } => write!(
                f,
                "body {at}'s resume point {pc} sorts before the pc it follows"
            ),
            ResumeRunMismatch {
                at,
                found,
                expected,
            } => write!(
                f,
                "body {at}'s resume run (first {}, count {}) does not follow the previous body's (expected first {}, up to {} left)",
                found.0, found.1, expected.0, expected.1
            ),
            ResumeTableHasExtra { extra } => write!(
                f,
                "the resume table has {extra} pcs past the last body's run"
            ),
            CallRunMismatch {
                at,
                found,
                expected,
            } => write!(
                f,
                "body {at}'s run of calls (first {}, count {}) does not follow the previous body's (expected first {}, up to {} left)",
                found.0, found.1, expected.0, expected.1
            ),
            CallTableHasExtra { extra } => write!(
                f,
                "the call table has {extra} rows past the last body's run"
            ),
            CallWithinNone { at, call, within } if within & Placed::LATE != 0 => write!(
                f,
                "row {} of body {at} is of a register of call {}, which is none of the calls before it",
                call + 1,
                within & !Placed::LATE
            ),
            CallWithinNone { at, call, within } => write!(
                f,
                "call {} of body {at} is inside of call {within}, which is none before it",
                call + 1
            ),
            BadRule { found } => write!(f, "rule code {found} names none"),
        }
    }
}

impl std::error::Error for FormatError {}

/// The rules a section's tables obey beyond each field's own range, for
/// the writer and the reader alike.
///
/// Entries: at most [`MAX_ARGS`] arguments; an offset inside the code and
/// a multiple of the architecture's instruction size; sorted by function
/// and then by argument types, no two alike; one argument count a
/// function, and at most [`MAX_ROWS`] entries of it.
///
/// Sites: a span that does not end before it starts, and only what its
/// kind uses, with every other field zero:
///
/// | kind | operator | left | right |
/// |---|---|---|---|
/// | `Operator` | `+ - *` | int | int |
/// | `Operator` | `%` | int | int |
/// | `Operator` | `/`, `< <= > >=` | int or float | int or float, not both ints |
/// | `Negate` | 0 | int | null |
/// | `Range` | 0 | int | int |
/// | `Budget`, `Depth` | 0 | null | null |
///
/// Bodies: strictly ascending by function; an offset inside the code and
/// a multiple of the architecture's instruction size; at least one
/// resume point, and strictly ascending; with their
/// `first` and `count` running back-to-back over the resume table and
/// covering it exactly, and the same of their calls and the call table; and
/// each call inside of none or of one before it.
fn check(
    arch: Arch,
    code_len: u32,
    entries: &[Entry],
    sites: &[Site],
    bodies: &[Body],
) -> Result<(), FormatError> {
    let align = arch.code_align();
    if code_len % align != 0 {
        return Err(FormatError::Misaligned {
            what: "the code's length",
            at: 0,
            value: code_len,
            align,
        });
    }
    let mut prev: Option<&Entry> = None;
    let mut rows = 0;
    for (at, e) in entries.iter().enumerate() {
        if e.args.len() > MAX_ARGS {
            return Err(FormatError::TooManyArgs {
                at,
                count: e.args.len(),
            });
        }
        if e.offset >= code_len {
            return Err(FormatError::EntryOutsideCode {
                at,
                offset: e.offset,
                code_len,
            });
        }
        if e.offset % align != 0 {
            return Err(FormatError::Misaligned {
                what: "an entry's offset",
                at,
                value: e.offset,
                align,
            });
        }
        if let Some(p) = prev {
            match p.func.cmp(&e.func) {
                Ordering::Less => rows = 0,
                Ordering::Greater => return Err(FormatError::EntriesOutOfOrder { at }),
                Ordering::Equal => {
                    if p.args.len() != e.args.len() {
                        return Err(FormatError::ArgCountDiffers { at });
                    }
                    match p.args.cmp(&e.args) {
                        Ordering::Less => {}
                        Ordering::Equal => return Err(FormatError::DuplicateEntry { at }),
                        Ordering::Greater => return Err(FormatError::EntriesOutOfOrder { at }),
                    }
                }
            }
        }
        rows += 1;
        if rows > MAX_ROWS {
            return Err(FormatError::TooManyRows { at });
        }
        prev = Some(e);
    }
    for (at, s) in sites.iter().enumerate() {
        if s.start > s.end {
            return Err(FormatError::BadSpan { at });
        }
        let (l, r) = (s.left, s.right);
        let both_ints = l == Ty::Int && r == Ty::Int;
        let mixed = l.is_number() && r.is_number() && !both_ints;
        let operands = match s.kind {
            Exit::Operator => match s.op {
                op::ADD | op::SUB | op::MUL | op::REM => both_ints,
                op::DIV | op::LT | op::LE | op::GT | op::GE => mixed,
                _ => return Err(FormatError::BadOp { at, value: s.op }),
            },
            _ if s.op != 0 => return Err(FormatError::BadOp { at, value: s.op }),
            Exit::Negate => l == Ty::Int && r == Ty::Null,
            Exit::Range => both_ints,
            Exit::Budget | Exit::Depth => l == Ty::Null && r == Ty::Null,
        };
        if !operands {
            return Err(FormatError::BadOperands { at });
        }
    }
    let mut prev_func: Option<u32> = None;
    for (at, b) in bodies.iter().enumerate() {
        if let Some(p) = prev_func {
            if b.func <= p {
                return Err(FormatError::BodiesOutOfOrder { at });
            }
        }
        prev_func = Some(b.func);
        if b.offset >= code_len {
            return Err(FormatError::BodyOutsideCode {
                at,
                offset: b.offset,
                code_len,
            });
        }
        if b.offset % align != 0 {
            return Err(FormatError::Misaligned {
                what: "a body's offset",
                at,
                value: b.offset,
                align,
            });
        }
        if b.resumes.is_empty() {
            return Err(FormatError::BodyWithoutResume { at });
        }
        for w in b.resumes.windows(2) {
            if w[1] <= w[0] {
                return Err(FormatError::ResumesOutOfOrder { at, pc: w[1] });
            }
        }
        let mut calls = 0;
        for (row, placed) in b.calls.iter().enumerate() {
            let within = placed.within;
            let is_of_one = match within & Placed::LATE {
                // Each call is behind the one that it's in, and none is behind a row of the others.
                0 => calls == row && within as usize <= row,
                // (A row of no call is of the body's own function.)
                _ => (within & !Placed::LATE) as usize <= calls,
            };
            if !is_of_one {
                return Err(FormatError::CallWithinNone {
                    at,
                    call: row,
                    within,
                });
            }
            calls += usize::from(within & Placed::LATE == 0);
        }
    }
    Ok(())
}

#[inline]
fn u32_at(b: &[u8], at: usize) -> u32 {
    let all = b.get(at..).unwrap_or_default();
    match all.first_chunk() {
        Some(whole) => u32::from_le_bytes(*whole),
        // Behind the end there are zeros.
        None => (0..)
            .step_by(8)
            .zip(all)
            .fold(0, |n, (by, b)| n | u32::from(*b) << by),
    }
}

/// An entry's 24 bytes.
fn put_entry(out: &mut Vec<u8>, e: &Entry) {
    out.extend_from_slice(&e.func.to_le_bytes());
    out.extend_from_slice(&e.offset.to_le_bytes());
    // At most `MAX_ARGS`: `check` ran.
    out.push(e.args.len() as u8);
    out.push(e.ret.as_u8());
    out.extend_from_slice(&[0; 2]);
    let mut row = [0u8; MAX_ARGS];
    for (slot, t) in row.iter_mut().zip(&e.args) {
        *slot = t.as_u8();
    }
    out.extend_from_slice(&row);
    out.extend_from_slice(&[0; 4]);
}

/// An entry from its 24 bytes: each field in its own range, each
/// reserved byte and unused slot zero.
fn get_entry(b: &[u8; ENTRY_LEN], at: usize) -> Result<Entry, FormatError> {
    for offset in [10, 11, 20, 21, 22, 23] {
        if b[offset] != 0 {
            return Err(FormatError::NonzeroReserved {
                region: "entry",
                at,
                offset,
            });
        }
    }
    let count = usize::from(b[8]);
    if count > MAX_ARGS {
        return Err(FormatError::TooManyArgs { at, count });
    }
    let ret = Ty::from_u8(b[9]).ok_or(FormatError::BadType {
        what: "an entry's result",
        at,
        value: b[9],
    })?;
    let mut args = Vec::with_capacity(count);
    for (slot, value) in b[12..12 + MAX_ARGS].iter().copied().enumerate() {
        if slot < count {
            args.push(Ty::from_u8(value).ok_or(FormatError::BadType {
                what: "an entry's argument",
                at,
                value,
            })?);
        } else if value != 0 {
            return Err(FormatError::NonzeroUnusedArg { at, slot });
        }
    }
    Ok(Entry {
        func: u32_at(b, 0),
        offset: u32_at(b, 4),
        args,
        ret,
    })
}

/// A site's 24 bytes.
fn put_site(out: &mut Vec<u8>, s: &Site) {
    for v in [s.start, s.end, s.line, s.col] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&[
        s.kind.as_u8(),
        s.op,
        s.left.as_u8(),
        s.right.as_u8(),
        u8::from(s.in_loop),
        0,
        0,
        0,
    ]);
}

/// A site from its 24 bytes: each field in its own range, each reserved
/// byte zero.
fn get_site(b: &[u8; SITE_LEN], at: usize) -> Result<Site, FormatError> {
    for offset in [21, 22, 23] {
        if b[offset] != 0 {
            return Err(FormatError::NonzeroReserved {
                region: "site",
                at,
                offset,
            });
        }
    }
    let kind = Exit::from_u8(b[16]).ok_or(FormatError::BadExit { at, value: b[16] })?;
    let left = Ty::from_u8(b[18]).ok_or(FormatError::BadType {
        what: "a site's left operand",
        at,
        value: b[18],
    })?;
    let right = Ty::from_u8(b[19]).ok_or(FormatError::BadType {
        what: "a site's right operand",
        at,
        value: b[19],
    })?;
    if b[20] & !1 != 0 {
        return Err(FormatError::BadFlags { at, value: b[20] });
    }
    Ok(Site {
        start: u32_at(b, 0),
        end: u32_at(b, 4),
        line: u32_at(b, 8),
        col: u32_at(b, 12),
        kind,
        op: b[17],
        left,
        right,
        in_loop: b[20] == 1,
    })
}

/// The zero bytes between the code and the entry table.
fn code_padding(code_len: u32) -> u32 {
    (8 - code_len % 8) % 8
}

/// The zero bytes between the resume table and the footer. The entry,
/// site, body and call tables are 8-byte aligned and have 8-byte-multiple
/// widths; only the resume table (4 bytes a row) can leave an odd
/// multiple of 4 behind.
fn resume_padding(resume_count: u32) -> u32 {
    // Zero or four bytes: an even number of resume points is already
    // an 8-byte multiple, an odd one needs four more. Taken `% 2`
    // first so the multiplication cannot overflow a u32.
    (resume_count % 2) * RESUME_LEN as u32
}

/// A body's 24 bytes: `resumes` and `calls` are where its run of each starts.
fn put_body(out: &mut Vec<u8>, b: &Body, resumes: u32, calls: u32) {
    // At most `u32::MAX` of either: the writer's counts fit in a u32
    // because the tables' own lengths fit.
    let (of_resumes, of_calls) = (b.resumes.len() as u32, b.calls.len() as u32);
    for v in [b.func, b.offset, resumes, of_resumes, calls, of_calls] {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

/// A body from its 24 bytes: its function, its offset, and the `(first,
/// count)` of its resume points and of its calls, which are filled in after
/// their tables are read.
fn get_body_head(b: &[u8; BODY_LEN]) -> (u32, u32, Run, Run) {
    let run = |at| (u32_at(b, at), u32_at(b, at + 4));
    (u32_at(b, 0), u32_at(b, 4), run(8), run(16))
}

/// The first row of a body's run in a table, and how many rows it has.
type Run = (u32, u32);

/// The runs of one table as the bodies are read: each has to start where the
/// one before it ended, inside the table.
struct Runs {
    next: u32,
    left: u32,
}

impl Runs {
    /// The body's run is the next one; where it is not, what it should be.
    fn take(&mut self, (first, count): Run) -> Result<(), Run> {
        if first != self.next || count > self.left {
            return Err((self.next, self.left));
        }
        self.next = self.next.saturating_add(count);
        self.left -= count;
        Ok(())
    }
}

/// The rows of `run`, of `len` bytes each, in `table`.
fn rows(table: &[u8], (first, count): Run, len: usize) -> Option<core::slice::ChunksExact<'_, u8>> {
    let from = first as usize * len;
    Some(
        table
            .get(from..from + count as usize * len)?
            .chunks_exact(len),
    )
}

impl Section {
    /// The section's body. Refuses a section [`Section::parse`] would
    /// refuse, so what it writes is always read back.
    pub fn to_bytes(&self) -> Result<Vec<u8>, FormatError> {
        let count = |what: &'static str, n: usize| {
            u32::try_from(n).map_err(|_| FormatError::TooMany { what, count: n })
        };
        let code_len = count("bytes of code", self.code.len())?;
        let entries = count("entries", self.entries.len())?;
        let sites = count("sites", self.sites.len())?;
        let body_count = count("bodies", self.bodies.len())?;
        let resume_total: usize = self.bodies.iter().map(|b| b.resumes.len()).sum();
        let resume_count = count("resume points", resume_total)?;
        let call_total: usize = self.bodies.iter().map(|b| b.calls.len()).sum();
        let call_count = count("calls in place", call_total)?;
        check(
            self.arch,
            code_len,
            &self.entries,
            &self.sites,
            &self.bodies,
        )?;

        let mut out = Vec::with_capacity(
            self.code.len()
                + 8
                + self.entries.len() * ENTRY_LEN
                + self.sites.len() * SITE_LEN
                + self.bodies.len() * BODY_LEN
                + call_total * PLACED_LEN
                + resume_total * RESUME_LEN
                + 8
                + FOOTER_LEN,
        );
        out.extend_from_slice(&self.code);
        out.resize(out.len() + code_padding(code_len) as usize, 0);
        for e in &self.entries {
            put_entry(&mut out, e);
        }
        for s in &self.sites {
            put_site(&mut out, s);
        }
        // `check` ran: the totals fit a u32, so do the runs' firsts.
        let (mut resumes, mut calls) = (0, 0);
        for b in &self.bodies {
            put_body(&mut out, b, resumes, calls);
            resumes += b.resumes.len() as u32;
            calls += b.calls.len() as u32;
        }
        for call in self.bodies.iter().flat_map(|b| &b.calls) {
            for v in [call.within, call.pc, call.func, 0] {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        for b in &self.bodies {
            for pc in &b.resumes {
                out.extend_from_slice(&pc.to_le_bytes());
            }
        }
        out.resize(out.len() + resume_padding(resume_count) as usize, 0);
        out.extend_from_slice(&MAGIC);
        for v in [
            VERSION,
            self.arch.as_u32(),
            INTERFACE,
            code_len,
            entries,
            sites,
        ] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&self.module);
        for v in [body_count, resume_count, self.rule.as_u32(), call_count] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        Ok(out)
    }

    /// A body as a section, with a copy of its code. Refuses what
    /// [`Tables::parse`] refuses.
    pub fn parse(body: &[u8]) -> Result<Section, FormatError> {
        let t = Tables::parse(body)?;
        let code = body
            .get(..t.code_len as usize)
            .ok_or(FormatError::TooShort { len: body.len() })?
            .to_vec();
        Ok(Section {
            arch: t.arch,
            module: t.module,
            code,
            entries: t.entries,
            sites: t.sites,
            bodies: t.bodies,
            rule: t.rule,
        })
    }
}

/// How many bodies a section's footer says the section has: `footer`
/// is the section's last [`FOOTER_LEN`] bytes. `None` when they are not
/// a footer of this version. Nothing else of the section is looked at:
/// a caller that goes on to use the section reads it whole
/// ([`Tables::parse`]).
pub fn bodies_in(footer: &[u8]) -> Option<u32> {
    let footer: &[u8; FOOTER_LEN] = footer.try_into().ok()?;
    if footer[..8] != MAGIC || u32_at(footer, 8) != VERSION {
        return None;
    }
    Some(u32_at(footer, 64))
}

/// How many bytes a section has, by the counts in its footer. In 64 bits
/// the sum cannot overflow: each term is under 2^37.
fn declared(footer: &[u8; FOOTER_LEN]) -> u64 {
    let (code_len, resumes) = (u32_at(footer, 20), u32_at(footer, 68));
    let rows = [
        (u32_at(footer, 24), ENTRY_LEN),
        (u32_at(footer, 28), SITE_LEN),
        (u32_at(footer, 64), BODY_LEN),
        (u32_at(footer, 76), PLACED_LEN),
        (resumes, RESUME_LEN),
    ];
    let rows = rows
        .iter()
        .map(|(count, len)| u64::from(*count) * *len as u64);
    let padding = u64::from(code_padding(code_len)) + u64::from(resume_padding(resumes));
    u64::from(code_len) + rows.sum::<u64>() + padding + FOOTER_LEN as u64
}

/// Whether `bytes` are a section from its first byte to its last, as far as
/// its footer says: they end with one of this version, and what that counts
/// is as long as all of them.
///
/// The footer is a section's end, so one that is cut short has none. Nothing
/// else of it is looked at: a caller that goes on to use the section reads
/// it whole ([`Tables::parse`]).
pub fn is_whole(bytes: &[u8]) -> bool {
    bytes.last_chunk::<FOOTER_LEN>().is_some_and(|footer| {
        let is_ours = footer[..8] == MAGIC && u32_at(footer, 8) == VERSION;
        is_ours && declared(footer) == bytes.len() as u64
    })
}

impl Tables {
    /// A body's tables, without its code. Refuses a body that is not
    /// exactly what [`Section::to_bytes`] writes for some section: a
    /// wrong magic, version, architecture or interface version; counts
    /// that do not add up to the body; a byte of padding or a reserved
    /// byte that is not zero; a field out of its range; and whatever
    /// breaks the tables' rules (the entries' order, one argument count
    /// a function, offsets inside the code and on an instruction
    /// boundary, a site that says more than its kind uses).
    ///
    /// What it cannot check is what only the module knows: that an
    /// entry's function exists and takes that many arguments.
    pub fn parse(body: &[u8]) -> Result<Tables, FormatError> {
        Tables::parse_end(body, body.len() as u64)
    }

    /// [`Tables::parse`] of a body of `len` bytes of which only the last
    /// ones are at hand: `end`, from no later than where the code ends. The
    /// code is no part of what the tables say, and a caller that has not
    /// read it needs no room for it. Refuses what [`Tables::parse`]
    /// refuses, and an `end` that starts after the code or is longer than
    /// the body.
    pub fn parse_end(end: &[u8], len: u64) -> Result<Tables, FormatError> {
        let short = FormatError::TooShort { len: end.len() };
        let Some(footer) = end.last_chunk::<FOOTER_LEN>() else {
            return Err(short);
        };
        let mut magic = [0u8; 8];
        magic.copy_from_slice(&footer[..8]);
        if magic != MAGIC {
            return Err(FormatError::BadMagic { found: magic });
        }
        let version = u32_at(footer, 8);
        if version != VERSION {
            return Err(FormatError::BadVersion { found: version });
        }
        let arch = u32_at(footer, 12);
        let arch = Arch::from_u32(arch).ok_or(FormatError::BadArch { found: arch })?;
        let interface = u32_at(footer, 16);
        if interface != INTERFACE {
            return Err(FormatError::BadInterface { found: interface });
        }
        let (code_len, entries_n, sites_n) =
            (u32_at(footer, 20), u32_at(footer, 24), u32_at(footer, 28));
        let mut module = [0u8; 32];
        module.copy_from_slice(&footer[32..64]);
        let (bodies_n, resumes_n, rule_v) =
            (u32_at(footer, 64), u32_at(footer, 68), u32_at(footer, 72));
        let calls_n = u32_at(footer, 76);
        let rule = Rule::from_u32(rule_v).ok_or(FormatError::BadRule { found: rule_v })?;

        // The body is exactly its parts.
        let code_pad = code_padding(code_len);
        let resume_pad = resume_padding(resumes_n);
        let declared = declared(footer);
        if declared != len {
            return Err(FormatError::BadLength {
                body: len,
                declared,
            });
        }
        // What is not at hand is code, all of it.
        let before = len.checked_sub(end.len() as u64);
        let Some(before) = before.filter(|before| *before <= u64::from(code_len)) else {
            return Err(short);
        };
        let before = before as usize;
        let part = |from: usize, to: usize| end.get(from - before..to - before);
        // From here every count is bounded by the body's own length.
        let entries_at = code_len as usize + code_pad as usize;
        let sites_at = entries_at + entries_n as usize * ENTRY_LEN;
        let bodies_at = sites_at + sites_n as usize * SITE_LEN;
        let calls_at = bodies_at + bodies_n as usize * BODY_LEN;
        let resumes_at = calls_at + calls_n as usize * PLACED_LEN;
        let resume_pad_at = resumes_at + resumes_n as usize * RESUME_LEN;
        let footer_at = resume_pad_at + resume_pad as usize;
        let (
            Some(code_pad_bytes),
            Some(entry_bytes),
            Some(site_bytes),
            Some(body_bytes),
            Some(call_bytes),
            Some(resume_bytes),
            Some(resume_pad_bytes),
        ) = (
            part(code_len as usize, entries_at),
            part(entries_at, sites_at),
            part(sites_at, bodies_at),
            part(bodies_at, calls_at),
            part(calls_at, resumes_at),
            part(resumes_at, resume_pad_at),
            part(resume_pad_at, footer_at),
        )
        else {
            return Err(short);
        };
        if let Some(i) = code_pad_bytes.iter().position(|b| *b != 0) {
            return Err(FormatError::NonzeroPadding {
                offset: code_len as usize + i,
            });
        }
        if let Some(i) = resume_pad_bytes.iter().position(|b| *b != 0) {
            return Err(FormatError::NonzeroPadding {
                offset: resume_pad_at + i,
            });
        }
        let mut entries = Vec::with_capacity(entries_n as usize);
        for (at, chunk) in entry_bytes.chunks_exact(ENTRY_LEN).enumerate() {
            let Ok(b) = <&[u8; ENTRY_LEN]>::try_from(chunk) else {
                return Err(short);
            };
            entries.push(get_entry(b, at)?);
        }
        let mut sites = Vec::with_capacity(sites_n as usize);
        for (at, chunk) in site_bytes.chunks_exact(SITE_LEN).enumerate() {
            let Ok(b) = <&[u8; SITE_LEN]>::try_from(chunk) else {
                return Err(short);
            };
            sites.push(get_site(b, at)?);
        }
        for (at, row) in call_bytes.chunks_exact(PLACED_LEN).enumerate() {
            if let Some(i) = row[12..].iter().position(|b| *b != 0) {
                return Err(FormatError::NonzeroReserved {
                    region: "call",
                    at,
                    offset: 12 + i,
                });
            }
        }
        // Read the body heads, check that the runs cover their tables, then
        // slice out each body's calls and pcs.
        let mut heads = Vec::with_capacity(bodies_n as usize);
        let mut resume_runs = Runs {
            next: 0,
            left: resumes_n,
        };
        let mut call_runs = Runs {
            next: 0,
            left: calls_n,
        };
        for (at, chunk) in body_bytes.chunks_exact(BODY_LEN).enumerate() {
            let Ok(b) = <&[u8; BODY_LEN]>::try_from(chunk) else {
                return Err(short);
            };
            let head = get_body_head(b);
            let (_, _, found, calls) = head;
            if let Err(expected) = resume_runs.take(found) {
                return Err(FormatError::ResumeRunMismatch {
                    at,
                    found,
                    expected,
                });
            }
            if let Err(expected) = call_runs.take(calls) {
                return Err(FormatError::CallRunMismatch {
                    at,
                    found: calls,
                    expected,
                });
            }
            heads.push(head);
        }
        if resume_runs.left != 0 {
            return Err(FormatError::ResumeTableHasExtra {
                extra: resume_runs.left,
            });
        }
        if call_runs.left != 0 {
            return Err(FormatError::CallTableHasExtra {
                extra: call_runs.left,
            });
        }
        let mut bodies = Vec::with_capacity(bodies_n as usize);
        for (func, offset, resumes, calls) in heads {
            let (Some(resumes), Some(calls)) = (
                rows(resume_bytes, resumes, RESUME_LEN),
                rows(call_bytes, calls, PLACED_LEN),
            ) else {
                return Err(short);
            };
            // `check` below catches an empty resume list, resume points out
            // of order and a call inside of none; here the lists are built
            // and `check` sees them like any other.
            bodies.push(Body {
                func,
                offset,
                resumes: resumes.map(|row| u32_at(row, 0)).collect(),
                calls: calls
                    .map(|row| Placed {
                        within: u32_at(row, 0),
                        pc: u32_at(row, 4),
                        func: u32_at(row, 8),
                    })
                    .collect(),
            });
        }
        check(arch, code_len, &entries, &sites, &bodies)?;
        Ok(Tables {
            arch,
            module,
            code_len,
            entries,
            sites,
            bodies,
            rule,
        })
    }
}

#[cfg(test)]
mod tests;
