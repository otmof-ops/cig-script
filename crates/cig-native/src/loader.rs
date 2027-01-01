// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! A section's code, mapped from the file it lies in, and the call into
//! it.
//!
//! Three steps, and the middle one is the caller's word:
//!
//! 1. [`Mapped::map`] maps a section's code read and execute, private.
//!    It is safe: nothing can read the mapping or call into it.
//! 2. [`Mapped::arm`] is `unsafe`: the caller vouches that the bytes are
//!    the code generator's for this machine, and that the file will not
//!    change while the code can be called. It checks what can be
//!    checked: that the mapping holds exactly the bytes the caller read
//!    and verified, and that every entry lies in them.
//! 3. [`Code::call`] is safe: it calls an entry by its index, with as
//!    many argument slots as that entry takes, or does nothing.
//!
//! The mapping is never writable, never anonymous and never changed
//! with `mprotect`: no page is ever both writable and executable. Only
//! the code is mapped; the tables and the footer are read as data.
//!
//! **A program's code comes a piece at a time**, on Linux. A large
//! program has megabytes of it, and a run enters a few functions. So
//! [`Mapped::room_for`] sets aside the addresses for all of it, with nothing
//! behind them: they can be neither read nor run. [`Mapped::arm_in_pieces`] is
//! told who can say of a piece that it's right. And [`Code::brings`] fetches a
//! body: it reads the pieces the body lies in, has them checked, maps them
//! from the file, read and execute, and compares the mapping with the bytes
//! that were checked. Until then the body can't be entered. So every byte that
//! is mapped was checked first, as where all are mapped at once.
//!
//! **Code that lies in no file of its own.** A program's code is mapped
//! from the file the program runs. Code kept anywhere else (an entry of
//! the tin's native cache, a file that can be written after it was
//! read) is not mapped from where it is kept. [`sealed`] makes a
//! memory file, writes into it the bytes its caller read and checked,
//! seals it against every change, and gives it out only once the
//! seals have been read back from it; [`Mapped::map`] maps that file
//! as it maps any other. What is new is that a file is made. What
//! stands is the rest: the mapping is of a file, from its descriptor,
//! never `MAP_ANONYMOUS`; it is read and execute from the start and
//! never changed with `mprotect`; and the file is written once, through
//! its descriptor, before it is sealed and before any of it is mapped,
//! so no page of the code is ever mapped writable.

use crate::format::{Arch, Tables, MAX_ARGS};
use crate::frames::{self, Frame};
use crate::{layout, value, Context};
use core::cell::Cell;

// ----- the convention ---------------------------------------------------

/// The convention with its name given: [`native!`] gives it, and nothing
/// else calls this.
macro_rules! of_convention {
    ($abi:literal; fn($($arg:tt)*) $(-> $ret:ty)?) => {
        unsafe extern $abi fn($($arg)*) $(-> $ret)?
    };
    ($abi:literal; $(#[$meta:meta])* $vis:vis unsafe fn $($rest:tt)*) => {
        $(#[$meta])* $vis unsafe extern $abi fn $($rest)*
    };
}

/// A function of **the convention**: the one calling convention a
/// processor's native code is made for, whatever the system. Every
/// function native code is called by, and every one it calls, is of it,
/// so a section's code is the same bytes on Linux, macOS and Windows and
/// only the loader differs by system.
///
/// | processor | the convention | Rust's name for it |
/// |---|---|---|
/// | x86-64 | System V AMD64 | `"sysv64"` |
/// | aarch64 | AAPCS64 | `"C"` |
///
/// On x86-64 that is the system's own on Linux and macOS, and not on
/// Windows: there the Rust function that calls native code saves what
/// its own callers expect kept and System V lets a callee lose (`rsi`,
/// `rdi`, `xmm6` to `xmm15`), and no shadow space is given or expected.
/// On aarch64 the three systems differ from AAPCS64 only in what the
/// boundary never uses: arguments on the stack, and `x18`, which native
/// code never names.
///
/// **This macro is the one place the convention is written.** It has two
/// forms:
///
/// - `native!(fn(a: A, b: B) -> R)` is the type of a pointer to such a
///   function: an entry's ([`EntryFn`]), a body's ([`BodyFn`]) and each
///   field of the helpers' table ([`Helpers`]).
/// - `native! { unsafe fn name(a: A) -> R { .. } }` defines one: the
///   crate's glue between a body and a [`Host`].
///
/// Written out by hand it does not build for both processors: `"sysv64"`
/// is no convention of aarch64, and a function declared `extern "C"` is
/// not, on x86-64, of the type the helpers' table takes, on Linux as on
/// Windows. What no type holds is an address made into a function: it is
/// made into an [`EntryFn`] or a [`BodyFn`] and into nothing else, and a
/// test reads the crate's sources for a convention written out anywhere
/// but here (`loader/tests.rs`, `the_convention_is_written_in_one_place`).
#[cfg(target_arch = "x86_64")]
macro_rules! native {
    ($($it:tt)*) => { of_convention! { "sysv64"; $($it)* } };
}

/// [`native!`] for every other processor: `"C"`, which is AAPCS64 on
/// aarch64. No native code is made for any but these two
/// ([`Arch`]), and on the rest the types only have to compile.
#[cfg(not(target_arch = "x86_64"))]
macro_rules! native {
    ($($it:tt)*) => { of_convention! { "C"; $($it)* } };
}

/// The convention's name on this processor, as Rust has it: what
/// [`EntryFn`], [`BodyFn`] and the helpers are declared with.
pub const CONVENTION: &str = if cfg!(target_arch = "x86_64") {
    "sysv64"
} else {
    "C"
};

/// An entry, in the convention: `args` is one 64-bit slot an argument,
/// `ret` one slot for the result, and what it returns is its status, 0
/// or the kind of exit.
pub type EntryFn = native!(fn(ctx: *mut Context, args: *const u64, ret: *mut u64) -> u32);

/// A body, in the convention. The `record` says how it is entered.
///
/// - **By the runtime,** at a resume index of its function: `at` is that index, there is
///   no record, and it returns a stop's bits ([`Stop::bits`]). Everything behind the
///   record says nothing. It is there all the
///   same: some of it may lie on the machine's stack, and a function may use the
///   place where an argument of its own lay for something else.
/// - **By another body,** which calls its function
///   ([`ARGUMENTS`](crate::layout::ARGUMENTS)): the function's registers are the ones
///   from `at` on, `steps` are left, and `record` is the call's, which
///   has the tags of the first arguments and says where the call was made. Their
///   words are `a` to `d`.
pub type BodyFn = native!(
    fn(
        ctx: *mut Context,
        at: *mut u8,
        steps: i64,
        record: *mut Frame,
        a: u64,
        b: u64,
        c: u64,
        d: u64,
    ) -> Gave
);

/// The body of no function, `$name`: it refuses every call, by either way in
/// ([`layout::DOOR`]). By the first one it is a [`BodyFn`], and the context has the steps as
/// they were given.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
macro_rules! refuses_by {
    ($name:literal: $($line:literal)+) => {
        core::arch::global_asm!(
            ".text",
            ".p2align 6",
            concat!(".globl ", $name),
            concat!($name, ":"),
            $($line,)+
        );
    };
}

// In bytes, so that the second way in lies where it has to on every system: `mov [rdi], rdx`,
// `mov rax, -17`, `ret`, and the last two again.
#[cfg(all(target_arch = "x86_64", not(target_vendor = "apple")))]
refuses_by!("cig_native_refuses":
    ".byte 0x48, 0x89, 0x17, 0x48, 0xc7, 0xc0, 0xef, 0xff, 0xff, 0xff, 0xc3"
    ".fill 53, 1, 0xcc"
    ".byte 0x48, 0xc7, 0xc0, 0xef, 0xff, 0xff, 0xff, 0xc3");
// In Apple's object files a name of C has an underscore before it.
#[cfg(all(target_arch = "x86_64", target_vendor = "apple"))]
refuses_by!("_cig_native_refuses":
    ".byte 0x48, 0x89, 0x17, 0x48, 0xc7, 0xc0, 0xef, 0xff, 0xff, 0xff, 0xc3"
    ".fill 53, 1, 0xcc"
    ".byte 0x48, 0xc7, 0xc0, 0xef, 0xff, 0xff, 0xff, 0xc3");
#[cfg(all(target_arch = "aarch64", not(target_vendor = "apple")))]
refuses_by!("cig_native_refuses":
    "str x2, [x0]" "mov x0, #-17" "ret" ".rept 13" "brk #1" ".endr" "mov x0, #-17" "ret");
#[cfg(all(target_arch = "aarch64", target_vendor = "apple"))]
refuses_by!("_cig_native_refuses":
    "str x2, [x0]" "mov x0, #-17" "ret" ".rept 13" "brk #1" ".endr" "mov x0, #-17" "ret");

const _: () = {
    assert!(layout::DOOR == 64 && layout::REFUSED as i64 == -17);
    assert!(layout::CONTEXT_STEPS_LEFT == 0);
};

/// Where the code is that machine code calls of a function that has no body to be entered
/// ([`Functions`](crate::frames::Functions)).
pub(crate) fn refuses() -> u64 {
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    {
        extern "C" {
            fn cig_native_refuses();
        }
        cig_native_refuses as *const () as usize as u64
    }
    // Nobody calls it where no machine code runs.
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        core::ptr::from_ref(&layout::DOOR) as usize as u64
    }
}

/// Enter `body` at resume index `at`: what it gives back.
///
/// # Safety
///
/// `body` is a body that has such an index, and `ctx` is as it needs it.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
#[inline(always)]
unsafe fn resumed(body: BodyFn, ctx: *mut Context, at: u32) -> Gave {
    let at = core::ptr::null_mut::<u8>().wrapping_byte_add(at as usize);
    // SAFETY: the caller vouches for the body and the context, and a body looks at
    // nothing else where it is entered so.
    unsafe { body(ctx, at, 0, core::ptr::null_mut(), 0, 0, 0, 0) }
}

/// What a body gives back: [`RETURNED`](crate::layout::RETURNED) and the tag of the
/// function's result, with its word; or a stop's bits, and then the word is nothing; or, where
/// it was called, [`REFUSED`](crate::layout::REFUSED). The convention has the two in the
/// registers of a first and a second result.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Gave {
    /// How the call ended.
    pub what: u64,
    /// The word of the function's result, where it has one.
    pub word: u64,
}

// ----- where native code loads ------------------------------------------

/// Whether cig loads native code on the target this crate is built for:
/// Linux and macOS on x86-64 and aarch64, and Windows on x86-64. Where it
/// is false a program runs its bytecode and nothing is asked of the
/// system.
///
/// Each of them is here because it was asked and answered: the probe
/// (`examples/loader_probe.rs`) ran [`Mapped::of_bytes`] there, armed and
/// called. A target is added when it has answered, and not before.
pub const LOADS: bool = cfg!(any(
    all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ),
    all(windows, target_arch = "x86_64"),
    all(
        target_os = "macos",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )
));

/// The way [`Mapped::of_bytes`] takes on this system, as one word a reader
/// can compare: what a run writes of its loader. `none` where [`LOADS`] is
/// off.
pub const WAY: &str = if !LOADS {
    "none"
} else if cfg!(windows) {
    "page-file-section"
} else if cfg!(target_os = "macos") {
    "anonymous-mapping"
} else {
    "sealed-memory-file"
};

/// The targets [`LOADS`] is true for, as a sentence names them.
pub const LOADS_ON: &str = "Linux and macOS (x86-64, aarch64) and Windows (x86-64)";

/// How a body, or [`Host::run`], came back: the low 32 bits are a pc,
/// and the bits from 32 up say what happened there.
///
/// | bits 32.. | name          | meaning                                                                                                  |
/// |---:|---|---|
/// | 0 | [`Stop::At`]     | the bytecode goes on at this pc. The frame is whole and `steps_left` in the context is current |
/// | 1 | [`Stop::Raised`] | a helper raised while the frame's pc was this one. The host holds the error                              |
/// | 2 | [`Stop::Defect`] | a register was not of its proven type when native code read it from the frame at this pc: a compiler bug |
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stop {
    /// The bytecode goes on at this pc.
    At(u32),
    /// A helper raised while the frame's pc was this one. That's all the host is told,
    /// and by it the host finds the handler that takes the error (interface 16).
    Raised(u32),
    /// A register was not of its proven type when native code read it
    /// from the frame at this pc: a defect in the compiler.
    Defect(u32),
}

impl Stop {
    /// The stop's bits: the pc in the low 32, the kind in bits 32 and
    /// up.
    pub const fn bits(self) -> u64 {
        match self {
            Stop::At(pc) => pc as u64,
            Stop::Raised(pc) => pc as u64 | (1u64 << 32),
            Stop::Defect(pc) => pc as u64 | (2u64 << 32),
        }
    }

    /// The stop a `u64` names, if it names one: [`None`] when bits 32
    /// and up are not 0, 1 or 2.
    pub const fn from_bits(bits: u64) -> Option<Stop> {
        let pc = bits as u32;
        match bits >> 32 {
            0 => Some(Stop::At(pc)),
            1 => Some(Stop::Raised(pc)),
            2 => Some(Stop::Defect(pc)),
            _ => None,
        }
    }
}

/// The runtime's functions a body calls, through the context.
///
/// **A pc is of the body's own function,** and the instruction there is run on
/// its registers. The three helpers that take one have a second each, for the
/// function of the call in place that [`Context::within`] names (`run_in`,
/// `again_in`, `quick_in`): functions of their own, so that the first ones,
/// which a body may ask for in every turn of a loop, have nothing to tell
/// apart. A register given by its number is counted from the body's own
/// `R(0)`, wherever the body is.
///
/// Each field's offset in this table is part of the interface: a body
/// loads a function pointer by its offset here and calls through it in
/// the convention ([`BodyFn`] says which that is on a processor).
/// [`mod@layout`](crate::layout) states the offsets as constants.
#[repr(C)]
pub struct Helpers {
    /// Offset 0. `run(ctx, from, to)`: run the frame's bytecode from
    /// pc `from` while the pc stays in `from..to`. Returns a stop's
    /// bits: [`Stop::At`] with the pc it stands at now (outside the
    /// range, or inside it at an instruction `run` does not run), or
    /// [`Stop::Raised`]. A call in the range that the runtime can
    /// carry is made and its callee run to its return before `run`
    /// goes on; at one it cannot carry, and at what ends the frame (a
    /// return, a tail call), `run` stands at the instruction.
    pub run: native!(fn(ctx: *mut Context, from: u32, to: u32) -> u64),
    /// Offset 8. `list(ctx, reg)`: 1 when register `reg` holds a list
    /// whose elements native code may read and write where they lie
    /// until its next call of a helper, with `ctx.left` set to the
    /// address of the first and `ctx.right` to how many there are; 0
    /// otherwise, with nothing written.
    pub list: native!(fn(ctx: *mut Context, reg: u32) -> u32),
    /// Offset 16. `again(ctx, pc)`: the instruction at `pc` has machine
    /// code in the body for some operands, and these are not among
    /// them: run that one instruction. Returns a stop's bits:
    /// [`Stop::At`] with the pc the bytecode goes on at, or
    /// [`Stop::Raised`]. When the stop is [`Stop::At`]`(pc)` itself the
    /// runtime ran nothing and takes the frame back: the body returns
    /// that stop as it is. The runtime counts these calls, which is how
    /// it finds a body whose guesses keep failing.
    pub again: native!(fn(ctx: *mut Context, pc: u32) -> u64),
    /// Offset 24. `push(ctx, list, value, dst)`: `list.push(value)` for
    /// the list in register `list` and the value in register `value`,
    /// its result (the list) put in register `dst`. 1 when the runtime
    /// did it; 0, with nothing changed, when register `list` holds no
    /// list it can add to now. Native code cannot do this where the
    /// list lies: adding an element may move them all, and a value that
    /// owns memory is shared by a count only the runtime keeps.
    pub push: native!(fn(ctx: *mut Context, list: u32, value: u32, dst: u32) -> u32),
    /// Offset 32. `copy(ctx, dst, src)`: register `dst` takes register
    /// `src`'s value, whatever either holds: what `mov` does. 1 when
    /// the runtime did it; 0, with nothing changed, when it cannot (a
    /// register of the two carries a cell). Native code copies a value
    /// that owns no memory itself, and asks for this where the value,
    /// or the one it replaces, owns some: a value that owns memory is
    /// shared and freed by a count only the runtime keeps. It runs no
    /// instruction: the frame's address, the steps left and every list
    /// in view stand, but for a view of register `dst`.
    pub copy: native!(fn(ctx: *mut Context, dst: u32, src: u32) -> u32),
    /// Offset 40. `clear(ctx, reg)`: register `reg` holds null, and
    /// what it held is freed. 1 when the runtime did it; 0, with
    /// nothing changed, when it cannot (the register carries a cell).
    /// Native code asks for this before it writes a number over a
    /// register that holds a value that owns memory. It runs no
    /// instruction, as `copy` runs none.
    pub clear: native!(fn(ctx: *mut Context, reg: u32) -> u32),
    /// Offset 48. `fields(ctx, reg)`: 1 when register `reg` holds a map
    /// that has a shape, whose values native code may read and write
    /// where they lie until its next call of a helper. `ctx.left` is
    /// then the address of the map's first value, and `ctx.right` the
    /// map's shape. 0 otherwise (no map, a map without a shape or
    /// without a value, one something else holds), with nothing written.
    /// A map of a given shape has the same keys in the same places as
    /// every other of it, so how far a field's value lies from the first,
    /// found once ([`Context::sites`]), is how far it lies in each.
    pub fields: native!(fn(ctx: *mut Context, reg: u32) -> u32),
    /// Offset 56. `quick(ctx, pc)`: run the one instruction at `pc`
    /// where the frame stands, without the interpreter's loop, when it
    /// is one the runtime can run that way with the operands it has: a
    /// field or an element read or written, an upvalue read, a call of
    /// a builtin that calls no script function, a string built, a list
    /// or a map added to, a loop over one begun. Never one that jumps,
    /// counts a step or ends the frame. Returns 1 when it ran: the
    /// bytecode goes on at the next instruction (past the `nop`s that
    /// follow an index instruction). 0, with nothing changed, when it
    /// did not: the body has the interpreter run it
    /// ([`Helpers::again`]). 2 when the instruction raised: the body
    /// returns [`Stop::Raised`]`(pc)`.
    ///
    /// Every register the instruction reads is read from the frame, so
    /// the body writes there what it holds of them first. It is not a
    /// guess that failed: the runtime counts none. The frame's address
    /// and the steps left stand after it; what is in view stands when
    /// the instruction only reads, or writes a value where one was, and
    /// is no longer where machine code saw it when the instruction may
    /// add to a list or a map or take from one. A write of a field may:
    /// it adds the field to a map that has not got it.
    pub quick: native!(fn(ctx: *mut Context, pc: u32) -> u32),
    /// Offset 64. `take(ctx, dst, at)`: register `dst` takes the value that
    /// lies at `at`, shared, as `copy` takes a register's: 1. 0, with
    /// nothing changed, when the host cannot (the register carries a
    /// cell). What the register held is freed, after the value is shared.
    ///
    /// It is for a value that owns memory, which native code cannot share
    /// itself. **`at` is an address in view:** where the first value of a
    /// view lies ([`Helpers::list`], [`Helpers::fields`],
    /// [`Helpers::look`]) or another value of the same view, a list's
    /// element by its index or a map's value by its site's distance, while
    /// the view holds. It runs no instruction and changes nothing but
    /// register `dst`, so what is in view stays in view, `dst`'s own and
    /// what it led to apart.
    pub take: native!(fn(ctx: *mut Context, dst: u32, at: u64) -> u32),
    /// Offset 72. `look(ctx, at)`: a view on what the value at `at` holds,
    /// where it lies. [`Item::MAP`] for a map that has a shape and a value:
    /// `ctx.left` is then the address of its first value and `ctx.right`
    /// its shape, as `fields` gives them for a map in a register.
    /// [`Item::LIST`] for a list: `ctx.left` is the address of its first
    /// element and `ctx.right` how many there are, as `list` gives them.
    /// [`Item::NEITHER`] for anything else (another value, or a map or a
    /// list something else holds), with nothing written.
    ///
    /// `at` is an address in view, as for `take`. It is what `rows[i].x`
    /// and `grid[y][x]` need of the row: no register takes it, so no count
    /// is kept and nothing is freed. The new view holds as long as the one
    /// it was reached from. It runs no instruction and changes nothing.
    pub look: native!(fn(ctx: *mut Context, at: u64) -> u32),
    /// Offset 80. `captured(ctx, up)`: the address of the value that the
    /// variable captured as upvalue `up` holds, in the closure whose body
    /// this is, or 0 when there is no such capture. It is an address `take`
    /// and `look` take, and native code reads and writes the value there as
    /// it does an element of a list in view.
    ///
    /// **The address stands for as long as the body runs:** the frame holds
    /// the closure, and neither the closure nor the cell of a variable that
    /// is shared moves. What lies there is another value once the variable
    /// is written, by an instruction of this function (`setup`) or by any
    /// other while the interpreter runs; a view reached from it ends with
    /// that, as one reached from a register does when the register is
    /// written.
    ///
    /// With [`layout::OWN_CELL`] in `up` it is a variable that the body's own
    /// function shares with one made in it: the address of the value in the
    /// cell that the register of that number carries, or 0 where it carries
    /// none. That one stands for as long as the register carries the cell: until
    /// a `cellnew` gives it another, or an instruction of a loop writes it.
    pub captured: native!(fn(ctx: *mut Context, up: u32) -> u64),
    /// Offset 88. `run_in(ctx, from, to)`: [`run`](Helpers::run) in the
    /// function of the call in place the context names ([`Context::within`]).
    /// The frames of that call and of the ones around it are there while it
    /// runs, and gone again when it returns.
    pub run_in: native!(fn(ctx: *mut Context, from: u32, to: u32) -> u64),
    /// Offset 96. `again_in(ctx, pc)`: [`again`](Helpers::again) there, with
    /// the frames as `run_in` has them.
    pub again_in: native!(fn(ctx: *mut Context, pc: u32) -> u64),
    /// Offset 104. `quick_in(ctx, pc)`: [`quick`](Helpers::quick) there, on the
    /// function's registers. No frame is made for it.
    pub quick_in: native!(fn(ctx: *mut Context, pc: u32) -> u32),
    /// Offset 112. `which(ctx, reg)`: which function of the program register
    /// `reg` holds: one more than its index in the module, and 0 for any other
    /// value. It runs no instruction and changes nothing, so the answer stands
    /// until the register is written: a body can ask once ahead of a loop that
    /// calls the function in it.
    pub which: native!(fn(ctx: *mut Context, reg: u32) -> u32),
    /// Offset 120. `captured_in(ctx, reg, up)`: [`captured`](Helpers::captured)
    /// of the closure in register `reg`: where the value of its captured
    /// variable `up` lies, for as long as the register holds the closure. 0 when
    /// it holds none, or one with no such capture.
    pub captured_in: native!(fn(ctx: *mut Context, reg: u32, up: u32) -> u64),
    /// Offset 128. `carry(ctx, stop)`: the body called a function by itself
    /// ([`mod@frames`]), and that one's body came back with the bits `stop`
    /// before the function returned. The runtime runs it on to its return, as
    /// [`run`](Helpers::run) does with a call it carries. Its record is gone
    /// then, and so are those of the calls in place it was made in. Returns a
    /// stop's bits, for the function the call is in: [`Stop::At`] with the pc
    /// after the call, whose result is in its register, or [`Stop::Raised`] with
    /// the pc of the call.
    pub carry: native!(fn(ctx: *mut Context, stop: u64) -> u64),
    /// Offset 136. `new_map(ctx, room)`: the address of a new map's block, with
    /// nothing in it and room for exactly `room` items, which are no more than a
    /// map with a shape has keys. It is held once, by whoever asked, who fills it
    /// ([`mod@block`](crate::block) says what is written, and in which order).
    ///
    /// **This and those after it ask nothing of the frame.** They take memory
    /// or give it back, run no instruction and raise no error. So a register's
    /// number is in none of their arguments, the host does not stand at the
    /// record on top for them ([`Host::stand`]), and nothing has to be in the
    /// frame that the body has in the machine's registers. Everything that is in
    /// view stands. An allocation that fails ends the process, as it does
    /// anywhere in the runtime.
    ///
    /// **A panic in `new_map` or `new_list` ends the process as well.** What they
    /// give is an address, which the body writes to at once, and no number would
    /// tell it that there is none.
    pub new_map: native!(fn(ctx: *mut Context, room: u32) -> u64),
    /// Offset 144. `new_list(ctx, room)`: the same of a list.
    pub new_list: native!(fn(ctx: *mut Context, room: u32) -> u64),
    /// Offset 152. `let_go(ctx, n, at)`: the `n` values that lie one behind the other
    /// from `at` on are let go of, each by one holder less, and freed where that was
    /// the last one, with what only it held. Nothing that owns memory lies there
    /// after it.
    ///
    /// `at` is the address of a register, or of any other place that is the body's
    /// alone, as [`Context::slots`] is. It is none in a list or a map: what lies there
    /// may be the last holder of the very list or map, which would be gone while it
    /// is written to. So a body that puts a value where another one was takes that
    /// out first and lets go of it when the new one lies there. And what it was lent,
    /// and reads later, it counts before.
    pub let_go: native!(fn(ctx: *mut Context, n: u32, at: u64)),
    /// Offset 160. `repeated(ctx, times, at)`: the list that lies at `at` has its items
    /// `times` times over, one round behind the other, and each that owns memory a
    /// holder more for every round. What comes back is the address of its block, which
    /// may be another one from here on: the list at `at` is that one, and the address it
    /// had before is nothing any more.
    ///
    /// Zero where it isn't done, and then nothing has changed: for a list that somebody
    /// else holds as well, for less than one round, and for more values than a program may
    /// make at once. A script's `repeat` is a new list then, or an error, and the runtime
    /// runs that instruction.
    ///
    /// `at` is a place that is the body's alone, as [`Helpers::let_go`]'s is. This one asks
    /// nothing of the frame either, and a panic in it ends the process.
    pub repeated: native!(fn(ctx: *mut Context, times: i64, at: u64) -> u64),
    /// Offset 168. `compares(ctx, how, tag_x, x, tag_y, y)`: whether two values are equal
    /// ([`layout::EQUAL`]), or the first is less than the second ([`layout::LESS`]), or no
    /// more than it ([`layout::LESS_OR_EQUAL`]). The body has each as its tag and its word,
    /// wherever they lie, and somebody holds them. 1 where it is so and 0 where not, as a
    /// script has it, whatever the two are. [`layout::NO_ORDER`] where a script has an error
    /// there, as for a text and a number, and the bytecode says which.
    ///
    /// This one asks nothing of the frame either. It changes nothing and runs none of a
    /// script's code, so all that the body knows stands. A panic is no order.
    pub compares:
        native!(fn(ctx: *mut Context, how: u32, tag_x: u32, x: u64, tag_y: u32, y: u64) -> u32),
    /// Offset 176. `builtin(ctx, which, tags, a, b, c)`: what a builtin or a method of the
    /// runtime's gives that is handed its arguments and nothing else. `which` names it: a number
    /// that the runtime told whoever made the code. `a`, `b` and `c` are the words of up to
    /// [`layout::BUILTIN_TAKES`] values. The bytes of `tags` are their tags, the first one's
    /// lowest, and the highest is how many there are ([`layout::BUILTIN_COUNT`]).
    ///
    /// It gives the tag and the word of the result, which has a holder for whoever asked. Or
    /// [`layout::RAISED`]: the builtin has an error, and the host keeps it. The body returns
    /// [`Stop::Raised`] with the pc of the instruction then, and by that the error gets its
    /// place. So nothing is called twice. Or [`layout::ANOTHER_WAY`], with nothing done: the
    /// runtime runs that instruction where a frame stands, as for a map with a function of
    /// its own under a method's name.
    ///
    /// **The values are lent.** Somebody holds each for as long as this runs, and a builtin
    /// counts a holder of what it keeps or gives back.
    ///
    /// **A text that grows is handed over** ([`layout::BUILTIN_GROWS`]). It's made longer where
    /// it lies if nobody else holds it, and what comes back is that one, in its block or in
    /// another. Of a text that somebody else holds too this holder goes, and a new text comes
    /// back. Whoever asked puts it where the old one was, and lets go of nothing.
    ///
    /// This one asks nothing of the frame either, and none of a script's code runs in it. It
    /// may change a list or a map that it is lent, if the builtin is one that does. All else
    /// that the body knows stands.
    pub builtin:
        native!(fn(ctx: *mut Context, which: u32, tags: u32, a: u64, b: u64, c: u64) -> Gave),
    /// Offset 184. `at_key(ctx, how, map, key)`: the address of the value that the map at `map`
    /// has under the text at `key`. Both are addresses of blocks that somebody holds.
    /// [`layout::NO_KEY`] where the map has no such key.
    ///
    /// The value lies there until the map gets another key or one is taken away, or until any
    /// of a script's code runs. Until then the body may read it and put another one there, as
    /// with a field that it found by the map's shape.
    ///
    /// `how` is what the script does with it: [`layout::BY_KEY`] and [`layout::SET`] for `m[k]`,
    /// and a number for each of three methods. A map may have a function of its own under a
    /// method's name, and then that is called. So the answer is [`layout::NOT_BY_KEY`] there,
    /// and wherever the runtime can't say it.
    ///
    /// **Two of them make a key that isn't there:** `SET` with null under it, and
    /// [`layout::INC`] with 0. The body puts the value there, and knows of no other key and
    /// field of any map where they lie: they may have moved.
    ///
    /// This one asks nothing of the frame either, lets go of nothing and runs none of a
    /// script's code.
    pub at_key: native!(fn(ctx: *mut Context, how: u32, map: u64, key: u64) -> u64),
    /// Offset 192. `make_room(ctx, list)`: the list whose block is at `list` gets room for one
    /// item more, or for many. What comes back is the address where its items lie from here on.
    /// They stay the same, and so does how many there are. The body puts the new one behind them
    /// and says that there is one more, as it does by itself where there was room.
    ///
    /// Somebody holds the list, and nobody has it open: that holds of every list while a body
    /// runs. How much room it gets is the runtime's to say. A list that grows by an item at a
    /// time isn't moved for each.
    ///
    /// **A list keeps its kind.** The room is for an item as those are that it has: a value, a
    /// whole number, a float or a bool that lies as such ([`mod@block`](crate::block)). So a body
    /// asks this for a list with one item at least, and puts one of the same kind there. The
    /// first item of a list, and one of another kind, go by way of [`Helpers::push`].
    ///
    /// This one asks nothing of the frame either, and runs none of a script's code. A panic in
    /// it ends the process, since what it gives is an address that the body writes to.
    pub make_room: native!(fn(ctx: *mut Context, list: u64) -> u64),
    /// Offset 200. `new_function(ctx, which, n, at)`: a new value of the program's function `which`,
    /// by its number among the program's, as a `closure` makes one. What comes back is the
    /// address of its block, whose one holder is the body's.
    ///
    /// `at` is the first of `n` places side by side, one for each variable that the function
    /// captures, in the order in which the bytecode says them. Each is two words: the variable's
    /// value, its kind in the first one, or [`block::SHARED`](crate::block::SHARED) and the
    /// address of a register of the body's own. The variable is a shared one then, and that
    /// register carries its cell. All of it is lent ([`LaidDown`]). The runtime counts the function as
    /// one holder more of each.
    ///
    /// Zero, with nothing made, where the runtime has no such function, or one that captures
    /// another number of variables, and where a register carries no cell.
    ///
    /// This one asks nothing of the frame either, and runs none of a script's code. It may let go
    /// of what nobody can ask for any more: a search for that begins where functions are made. A
    /// panic in it ends the process, since what it gives is an address that the body reads and
    /// writes.
    pub new_function: native!(fn(ctx: *mut Context, which: u32, n: u32, at: u64) -> u64),
    /// Offset 208. `item_of(ctx, list, index)`: the item of the list whose block is at `list` at the
    /// place `index`, however its items lie: its tag, and its word. An index below zero counts from
    /// the end, as a script's does. [`layout::NO_ITEM`] in the tag's place where there is no such
    /// item.
    ///
    /// **The value is lent.** No holder is counted for it: it's the list's for as long as nobody
    /// changes that.
    ///
    /// The list stays as it is, whatever kind it has. This one asks nothing of the frame either,
    /// lets go of nothing and runs none of a script's code.
    pub item_of: native!(fn(ctx: *mut Context, list: u64, index: i64) -> Gave),
    /// Offset 216. `new_flat(ctx, kind, room)`: a new list as [`Helpers::new_list`] makes one, whose
    /// memory is for `room` items of a kind that lies as such: [`block::INTS`](crate::block::INTS),
    /// [`block::FLOATS`](crate::block::FLOATS) or [`block::BOOLS`](crate::block::BOOLS). All of its
    /// lengths are zero. The body writes the items from the first on and then the length of their
    /// kind, before anything else of the runtime is asked.
    ///
    /// Any other `kind` gives a list of values. A panic in it ends the process, as in `new_list`.
    pub new_flat: native!(fn(ctx: *mut Context, kind: u32, room: u32) -> u64),
    /// Offset 224. `settles(ctx, list)`: the list whose block is at `list` has its items as such
    /// from here on, if they lie in it as values and are all whole numbers, all floats or all bools.
    /// Any other stays as it is. It's for a list that the body made and has filled, whose items it
    /// didn't know when it was compiled: then the rule for how a list is made is the same as
    /// anywhere else.
    ///
    /// The body is its one holder, and nobody else has seen it. What the body knew of where its
    /// items lie, and of how many there are, isn't so any more.
    ///
    /// This one asks nothing of the frame either, and runs none of a script's code.
    pub settles: native!(fn(ctx: *mut Context, list: u64)),
    /// Offset 232. `append(ctx, list, tag, word)`: the value of this tag and word goes behind the last
    /// item of the list whose block is at `list`, in whatever form the items lie. The list chooses
    /// that with its first item, gets memory where it has none left, and has its items as values
    /// from here on if this one is of another kind.
    ///
    /// The holder that the value had is the list's now, and the body has it no longer. Where the
    /// items lie, and how many there are, is to be read anew.
    ///
    /// This one asks nothing of the frame, and runs none of a script's code. A panic in it ends the
    /// process: the body goes on as if the item were there.
    pub append: native!(fn(ctx: *mut Context, list: u64, tag: u32, word: u64)),
    /// Offset 240. `put_over(ctx, list, index, tag, word)`: the same in place of the item at the
    /// place `index`, which an index below zero counts from the end. 1 where that is done. The item
    /// that was there has lost the list for a holder, and is gone if that was its last.
    ///
    /// 0 where the list has no such item. Then nothing has changed, and the value is the body's
    /// still.
    ///
    /// This one asks nothing of the frame either, and runs none of a script's code.
    pub put_over: native!(fn(ctx: *mut Context, list: u64, index: i64, tag: u32, word: u64) -> u64),
    /// Offset 248. `made_plain(ctx, list, more)`: the list whose block is at `list` has its items as
    /// values from here on, whatever they were, and room for `more` items behind them. What comes
    /// back is the address where the first one lies. How many there are stays as it is, and is to be
    /// read anew: the length that a list of values has may have been zero.
    ///
    /// **This is for code that takes a list for one of values since nobody could tell it how the
    /// items lie.** The list stays one of values for good. So it's asked once for each list, and all
    /// that reads that list later finds values. Nothing that only looks at a list for a script, a
    /// builtin that changes nothing among it, may do that by itself: other code may expect its
    /// numbers as such.
    ///
    /// Somebody holds the list, and nobody has it open. A loop that walks it goes by the index, and
    /// finds each item where it lies by then. This one asks nothing of the frame either, lets go of
    /// nothing, and runs none of a script's code. A panic in it ends the process, as in `make_room`.
    pub made_plain: native!(fn(ctx: *mut Context, list: u64, more: u32) -> u64),
}

/// What [`Helpers::look`] found, as it answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Item {
    /// Neither of the two, or none at all.
    Neither = 0,
    /// A map with a shape.
    Map = 1,
    /// A list.
    List = 2,
}

impl Item {
    /// What native code compares the answer with.
    pub const NEITHER: u32 = Item::Neither as u32;
    /// A map with a shape is in view.
    pub const MAP: u32 = Item::Map as u32;
    /// A list is in view.
    pub const LIST: u32 = Item::List as u32;
}

// The layout the body is compiled against: pointers of eight bytes,
// which `layout` states as constants. Each constant is held to its field
// on every target with 64-bit pointers, as the context's are and for the
// same reason (`context.rs`); with narrower pointers each slot is four
// bytes, and nothing is compiled against that or mapped there.
#[cfg(target_pointer_width = "64")]
const _: () = {
    use crate::layout;

    assert!(core::mem::size_of::<Helpers>() == layout::HELPERS_SIZE);
    assert!(core::mem::align_of::<Helpers>() == 8);
    assert!(core::mem::offset_of!(Helpers, run) == layout::HELPERS_RUN);
    assert!(core::mem::offset_of!(Helpers, list) == layout::HELPERS_LIST);
    assert!(core::mem::offset_of!(Helpers, again) == layout::HELPERS_AGAIN);
    assert!(core::mem::offset_of!(Helpers, push) == layout::HELPERS_PUSH);
    assert!(core::mem::offset_of!(Helpers, copy) == layout::HELPERS_COPY);
    assert!(core::mem::offset_of!(Helpers, clear) == layout::HELPERS_CLEAR);
    assert!(core::mem::offset_of!(Helpers, fields) == layout::HELPERS_FIELDS);
    assert!(core::mem::offset_of!(Helpers, quick) == layout::HELPERS_QUICK);
    assert!(core::mem::offset_of!(Helpers, take) == layout::HELPERS_TAKE);
    assert!(core::mem::offset_of!(Helpers, look) == layout::HELPERS_LOOK);
    assert!(core::mem::offset_of!(Helpers, captured) == layout::HELPERS_CAPTURED);
    assert!(core::mem::offset_of!(Helpers, run_in) == layout::HELPERS_RUN_IN);
    assert!(core::mem::offset_of!(Helpers, again_in) == layout::HELPERS_AGAIN_IN);
    assert!(core::mem::offset_of!(Helpers, quick_in) == layout::HELPERS_QUICK_IN);
    assert!(core::mem::offset_of!(Helpers, which) == layout::HELPERS_WHICH);
    assert!(core::mem::offset_of!(Helpers, captured_in) == layout::HELPERS_CAPTURED_IN);
    assert!(core::mem::offset_of!(Helpers, carry) == layout::HELPERS_CARRY);
    assert!(core::mem::offset_of!(Helpers, new_map) == layout::HELPERS_NEW_MAP);
    assert!(core::mem::offset_of!(Helpers, new_list) == layout::HELPERS_NEW_LIST);
    assert!(core::mem::offset_of!(Helpers, let_go) == layout::HELPERS_LET_GO);
    assert!(core::mem::offset_of!(Helpers, repeated) == layout::HELPERS_REPEATED);
    assert!(core::mem::offset_of!(Helpers, compares) == layout::HELPERS_COMPARES);
    assert!(core::mem::offset_of!(Helpers, builtin) == layout::HELPERS_BUILTIN);
    assert!(core::mem::offset_of!(Helpers, at_key) == layout::HELPERS_AT_KEY);
    assert!(core::mem::offset_of!(Helpers, make_room) == layout::HELPERS_MAKE_ROOM);
    assert!(core::mem::offset_of!(Helpers, new_function) == layout::HELPERS_NEW_FUNCTION);
    assert!(core::mem::offset_of!(Helpers, item_of) == layout::HELPERS_ITEM_OF);
    assert!(core::mem::offset_of!(Helpers, new_flat) == layout::HELPERS_NEW_FLAT);
    assert!(core::mem::offset_of!(Helpers, settles) == layout::HELPERS_SETTLES);
    assert!(core::mem::offset_of!(Helpers, append) == layout::HELPERS_APPEND);
    assert!(core::mem::offset_of!(Helpers, put_over) == layout::HELPERS_PUT_OVER);
    assert!(core::mem::offset_of!(Helpers, made_plain) == layout::HELPERS_MADE_PLAIN);

    // Every helper by name, with no `..`, as the context's fields are.
    const _: fn(&Helpers) = |it| {
        let Helpers {
            run: _,
            list: _,
            again: _,
            push: _,
            copy: _,
            clear: _,
            fields: _,
            quick: _,
            take: _,
            look: _,
            captured: _,
            run_in: _,
            again_in: _,
            quick_in: _,
            which: _,
            captured_in: _,
            carry: _,
            new_map: _,
            new_list: _,
            let_go: _,
            repeated: _,
            compares: _,
            builtin: _,
            at_key: _,
            make_room: _,
            new_function: _,
            item_of: _,
            new_flat: _,
            settles: _,
            append: _,
            put_over: _,
            made_plain: _,
        } = it;
    };
};

/// What a body asks of two values ([`Helpers::compares`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Compare {
    /// Whether they are equal.
    Equal = layout::EQUAL,
    /// Whether the first is less than the second.
    Less = layout::LESS,
    /// Whether the first is less than the second, or equal to it.
    LessOrEqual = layout::LESS_OR_EQUAL,
}

impl Compare {
    /// The question of this number, where it is one.
    const fn of(how: u32) -> Option<Compare> {
        match how {
            layout::EQUAL => Some(Compare::Equal),
            layout::LESS => Some(Compare::Less),
            layout::LESS_OR_EQUAL => Some(Compare::LessOrEqual),
            _ => None,
        }
    }
}

/// What a body looks for a key for ([`Helpers::at_key`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ByKey {
    /// `m[k]`, to read it.
    Item,
    /// `m.has(k)`.
    Has,
    /// `m.get(k)`.
    Get,
    /// `m.inc(k)`, which makes the key where there is none, with 0 under it.
    Inc,
    /// `m[k] = v`, which makes it with null.
    Set,
}

impl ByKey {
    fn of(how: u32) -> Option<ByKey> {
        match how {
            layout::BY_KEY => Some(ByKey::Item),
            layout::HAS => Some(ByKey::Has),
            layout::GET => Some(ByKey::Get),
            layout::INC => Some(ByKey::Inc),
            layout::SET => Some(ByKey::Set),
            _ => None,
        }
    }

    /// The method's name, where it is one: a map may have a function of its own under it.
    pub fn method(self) -> Option<&'static str> {
        match self {
            ByKey::Item | ByKey::Set => None,
            ByKey::Has => Some("has"),
            ByKey::Get => Some("get"),
            ByKey::Inc => Some("inc"),
        }
    }
}

/// Where the value under a key lies ([`Host::at_key`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lies<V> {
    /// There.
    At(*const V),
    /// The map has no such key.
    Nowhere,
    /// The runtime runs the instruction where a frame stands.
    AnotherWay,
}

/// What came of a builtin that a body asked for ([`Host::builtin`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Came<V> {
    /// This, with a holder for the body.
    Back(V),
    /// An error, which the host has.
    Raised,
    /// Nothing was done: the instruction is run where a frame stands.
    AnotherWay,
}

/// What a body has laid down of the variables that a new function captures, one behind the other
/// ([`Helpers::new_function`]).
pub struct LaidDown<'a, V> {
    places: &'a [[u64; 2]],
    of: core::marker::PhantomData<&'a V>,
}

/// What it says of one of them.
pub enum Laid<'a, V> {
    /// The variable's value, which somebody holds for as long as this runs.
    Value(&'a V),
    /// The address of the register that carries the cell the variable is shared in.
    Shared(u64),
}

impl<'a, V> LaidDown<'a, V> {
    /// The `n` places from `at` on.
    ///
    /// # Safety
    ///
    /// They are there and stay as they are for as long as the row is. A value of the host's is
    /// laid out as native code knows it ([`value::is_laid_out`]). And each place has the bytes of
    /// such a value, or a first word that is [`block::SHARED`](crate::block::SHARED).
    unsafe fn lent(at: *const [u64; 2], n: usize) -> LaidDown<'a, V> {
        LaidDown {
            places: match n {
                0 => &[],
                // SAFETY: what the caller says.
                _ => unsafe { core::slice::from_raw_parts(at, n) },
            },
            of: core::marker::PhantomData,
        }
    }

    /// How many there are.
    pub fn count(&self) -> usize {
        self.places.len()
    }

    /// Each of them, in their order.
    #[inline(always)]
    pub fn each(&self) -> impl Iterator<Item = Laid<'a, V>> + '_ {
        self.places.iter().map(|place| match place {
            [kind, at] if *kind == u64::from(crate::block::SHARED) => Laid::Shared(*at),
            // SAFETY: what whoever made the row said: these are the bytes of a value.
            value => Laid::Value(unsafe { &*value.as_ptr().cast::<V>() }),
        })
    }
}

/// What the helpers are on the runtime's side: safe code the crate's
/// glue, functions of the convention, calls through [`Code::enter`]. A panic in any
/// method is caught there, the body is told [`Stop::Raised`] and
/// [`Code::enter`] resumes the panic once the body has returned.
pub trait Host {
    /// A value of the runtime, as it lies in a list and in a map: what
    /// `ctx.left` is the address of when [`Host::list`], [`Host::fields`]
    /// or [`Host::look`] gave a view, and what
    /// [`value`](mod@crate::value) says native code knows of. The glue
    /// reads one at the address native code hands [`Helpers::take`] and
    /// [`Helpers::look`].
    type Value: Clone;
    /// Run the frame's bytecode from `from` while the pc stays in
    /// `from..to`. Returns the stop the body sees. Never
    /// [`Stop::Defect`]. A host may carry a call through to its return
    /// here, on frames above the body's; when it comes back from one,
    /// the body's frame is on top again and whole, and no register above
    /// the call's result owns anything.
    fn run(&mut self, ctx: &mut Context, from: u32, to: u32) -> Stop;
    /// Give native code a view on register `reg`'s list, when it holds
    /// one: set `ctx.left` to the address of its first element and
    /// `ctx.right` to how many there are, and return `true`. Return
    /// `false` with nothing written otherwise.
    fn list(&mut self, ctx: &mut Context, reg: u32) -> bool;
    /// Run the one instruction at `pc`, whose machine code in the body
    /// did not cover the operands it met. Returns the stop the body
    /// sees: [`Stop::At`] with the pc the bytecode goes on at, or with
    /// `pc` itself when the host ran nothing and takes the frame back.
    /// Never [`Stop::Defect`].
    fn again(&mut self, ctx: &mut Context, pc: u32) -> Stop;
    /// `list.push(value)`, for the list in register `list` and the
    /// value in register `value`, with the list put in register `dst`
    /// (the call's result), or nowhere
    /// ([`PUSH_NOWHERE`](crate::layout::PUSH_NOWHERE)): `true` when it is
    /// done. The value moves, as an argument does: its register holds null
    /// after it. `value` may say that it is shared instead, or is a constant
    /// ([`PUSH_SHARED`](crate::layout::PUSH_SHARED),
    /// [`PUSH_CONSTANT`](crate::layout::PUSH_CONSTANT)). `false`, with
    /// nothing changed, when register `list` holds no list the host can
    /// add to now; the body then has the interpreter run the
    /// instructions. After it, no list is where native code last saw
    /// it.
    fn push(&mut self, ctx: &mut Context, list: u32, value: u32, dst: u32) -> bool;
    /// Register `dst` takes register `src`'s value, as `mov` gives it:
    /// `true` when it is done, `false` with nothing changed when the
    /// host cannot (a register of the two carries a cell). It runs no
    /// instruction, and changes nothing but register `dst`.
    fn copy(&mut self, ctx: &mut Context, dst: u32, src: u32) -> bool;
    /// Register `reg` holds null, and what it held is freed: `true`
    /// when it is done, `false` with nothing changed when the host
    /// cannot (the register carries a cell). It runs no instruction.
    fn clear(&mut self, ctx: &mut Context, reg: u32) -> bool;
    /// Give native code a view on the values of register `reg`'s map,
    /// when it holds one that has a shape and a value: set `ctx.left`
    /// to the address of the first value and `ctx.right` to the shape,
    /// and return `true`. Return `false` with nothing written
    /// otherwise.
    fn fields(&mut self, ctx: &mut Context, reg: u32) -> bool;
    /// Run the one instruction at `pc` without the interpreter's loop,
    /// when the host can ([`Helpers::quick`]): 1 when it ran, 0 with
    /// nothing changed when it did not, 2 when it raised (the error is
    /// the host's to give when the body returns `Stop::Raised(pc)`).
    fn quick(&mut self, ctx: &mut Context, pc: u32) -> u32;
    /// Register `dst` takes `value`, which is shared already, and what it
    /// held is freed: `true` when it is done, `false` with nothing changed
    /// when the host cannot. It runs no instruction, and changes nothing
    /// but register `dst`.
    fn take(&mut self, ctx: &mut Context, dst: u32, value: Self::Value) -> bool;
    /// Give native code a view on the map or the list `value` holds, which
    /// lies in one that is in view: `ctx.left` and `ctx.right` as
    /// [`Host::fields`] sets them for a map and [`Host::list`] for a list.
    /// [`Item::Neither`] with nothing written otherwise. It runs no
    /// instruction and changes no value.
    fn look(&mut self, ctx: &mut Context, value: &Self::Value) -> Item;
    /// Where the value lies that the variable captured as upvalue `up` of
    /// the body's closure holds: an address that stands for as long as the
    /// body's frame does ([`Helpers::captured`]), or in the cell that a register
    /// of the frame carries ([`layout::OWN_CELL`]). Null when there is no such
    /// capture or cell. It runs no instruction and changes nothing.
    fn captured(&mut self, up: u32) -> *const Self::Value;
    /// Stand in the call in place the context names ([`Context::within`]), with
    /// the frames made of it and of the ones around it: the next [`Host::run`]
    /// or [`Host::again`] is for that call's function, on its registers
    /// ([`Helpers::run_in`], [`Helpers::again_in`]), and goes on at `pc` there. So the
    /// registers of these frames have what the bytecode has in them at that place, the
    /// functions that nobody has made as well ([`Placed::LATE`](crate::Placed::LATE)).
    /// `false` with nothing changed when the body has no such call.
    fn step_in(&mut self, ctx: &mut Context, pc: u32) -> bool;
    /// Stand in the body's own function again, after [`Host::step_in`], with
    /// the frames gone and the context the body's. Those functions are gone, too.
    fn step_out(&mut self, ctx: &mut Context);
    /// [`Host::quick`] for the instruction at `pc` of the function of the call
    /// in place the context names, on its registers ([`Helpers::quick_in`]).
    /// `0` when the body has no such call.
    fn quick_in(&mut self, ctx: &mut Context, pc: u32) -> u32;
    /// Which function of the program register `reg` of the body's frame holds:
    /// one more than its index, or 0 ([`Helpers::which`]).
    fn which(&mut self, reg: u32) -> u32;
    /// [`Host::captured`] of the closure register `reg` of the body's frame
    /// holds ([`Helpers::captured_in`]). Null when it holds none.
    fn captured_in(&mut self, reg: u32, up: u32) -> *const Self::Value;
    /// The body of a function that machine code called by itself came back with
    /// `stop` before the function returned: run it on to its return
    /// ([`Helpers::carry`]). Returns the stop the caller sees. Never
    /// [`Stop::Defect`]. None of the function's registers owns anything then. Only
    /// a host is asked that says of a function that it may be called so
    /// ([`frames::Functions::open`]).
    fn carry(&mut self, _ctx: &mut Context, stop: Stop) -> Stop {
        stop
    }
    /// The record on top ([`Context::top`]) has no [`frames::HERE`]: since the
    /// host was last asked for anything, machine code called functions by
    /// itself or came back from some. From here on the host is that call's: the
    /// registers and pcs it is told are of its function, and the mark is on that
    /// record. It is asked nothing else before, and it is asked once more when
    /// the body it was given to has returned: it stands at that body's own
    /// record then.
    fn stand(&mut self, _ctx: &mut Context) {}
    /// The address of a new map's block, with nothing in it and room for `room`
    /// items, held once by whoever asked ([`Helpers::new_map`]). No host is asked:
    /// it has nothing to say to this. A panic ends the process. So does a body that
    /// asks a runtime with no maps to give, which is what this one is where nobody
    /// writes another.
    fn new_map(_room: u32) -> u64 {
        none_to_give("map")
    }
    /// The same of a list ([`Helpers::new_list`]).
    fn new_list(_room: u32) -> u64 {
        none_to_give("list")
    }
    /// The list `value`, where nobody else holds it, has its items `times` times over
    /// ([`Helpers::repeated`]). `false`, with nothing changed, where that isn't done.
    fn repeated(_value: &mut Self::Value, _times: i64) -> bool {
        false
    }
    /// Whether what `how` asks is so of `x` and `y` ([`Helpers::compares`]). `None` where a
    /// script has an error there.
    fn compares(_how: Compare, _x: &Self::Value, _y: &Self::Value) -> Option<bool> {
        None
    }
    /// Where the value lies that `map` has under `key`, both of which it is lent
    /// ([`Helpers::at_key`]).
    fn at_key(_how: ByKey, _map: &Self::Value, _key: &Self::Value) -> Lies<Self::Value> {
        Lies::AnotherWay
    }
    /// The list `list` has room for one item more of its own kind: the address where its items lie
    /// ([`Helpers::make_room`]).
    fn make_room(_list: &Self::Value) -> u64 {
        none_to_give("room in a list")
    }
    /// The tag and the word of the item of `list` at the place `index`, which stays the list's
    /// ([`Helpers::item_of`]). `None` where there is no such item.
    fn item_of(_list: &Self::Value, _index: i64) -> Option<(u8, u64)> {
        None
    }
    /// The address of a new list's block whose memory is for `room` items of this kind
    /// ([`Helpers::new_flat`]).
    fn new_flat(_kind: u16, room: u32) -> u64 {
        Self::new_list(room)
    }
    /// `list`, which nobody else holds, has its items as such if it can
    /// ([`Helpers::settles`]).
    fn settles(_list: &Self::Value) {}
    /// `value` goes behind the last item of `list`, which it is lent ([`Helpers::append`]).
    fn append(_list: &Self::Value, _value: Self::Value) {
        none_to_give("place for an item");
    }
    /// The items of `list` are values from here on, with room for `more` behind them
    /// ([`Helpers::made_plain`]): the address where they lie.
    fn made_plain(_list: &Self::Value, _more: u32) -> u64 {
        none_to_give("values in a list")
    }
    /// `value` in place of the item of `list` at the place `index` ([`Helpers::put_over`]): the one
    /// that was there. `value` itself is given back where there is none, with nothing changed.
    fn put_over(
        _list: &Self::Value,
        _index: i64,
        value: Self::Value,
    ) -> Result<Self::Value, Self::Value> {
        Err(value)
    }
    /// A new value of the program's function `which` over what the body `laid` down for it
    /// ([`Helpers::new_function`]). The host stands where it stood: nothing of a frame is looked at.
    fn new_function(
        &mut self,
        _which: u32,
        _laid: LaidDown<'_, Self::Value>,
    ) -> Option<Self::Value> {
        None
    }
    /// What the builtin that `which` names gives for these arguments, which it is lent
    /// ([`Helpers::builtin`]). An error stays with the host until the body has returned: the
    /// pc it returns with is the call's. The host stands where it stood, which may be
    /// anywhere: nothing of a frame is looked at.
    fn builtin(&mut self, _which: u32, _args: &[Self::Value]) -> Came<Self::Value> {
        Came::AnotherWay
    }
    /// `text`, whose holder is the host's to use, gets longer by what `which` says of these
    /// arguments ([`layout::BUILTIN_GROWS`]). `false`, with nothing done, where that isn't
    /// said.
    fn grows(&mut self, _which: u32, _text: &mut Self::Value, _args: &[Self::Value]) -> bool {
        false
    }
}

/// A body asked for a new `what`, and its runtime makes none. It would write to
/// whatever came back, so nothing does.
#[cold]
fn none_to_give(what: &str) -> ! {
    eprintln!("cig: machine code asked for a new {what}, and this runtime makes none");
    std::process::abort()
}

/// Why there is no mapping, or no [`Code`].
#[derive(Debug)]
pub enum MapError {
    /// The offset is not a multiple of the system's page size.
    NotPageAligned {
        /// The offset asked for.
        offset: u64,
        /// The page size.
        page: u64,
    },
    /// Nothing to map: the length is zero.
    Empty,
    /// The range does not lie inside the file.
    PastEnd {
        /// The offset asked for.
        offset: u64,
        /// The length asked for.
        len: u64,
        /// The file's length.
        file_len: u64,
    },
    /// This target has no loader for what was asked. Linux on x86-64
    /// and aarch64 has one for a file's code and for code that lies in
    /// no file. Windows on x86-64 and macOS have one for code that lies
    /// in no file ([`Mapped::of_bytes`]) and none yet for a file's.
    Unsupported,
    /// The system refused: the file's length could not be read, or
    /// `mmap` failed (a file system mounted `noexec` gives `EPERM`), or
    /// [`sealed`] got no memory file, could not fill it, or found it
    /// without its seals.
    Refused(std::io::Error),
    /// What [`Mapped::arm`] was given does not fit the mapping or this
    /// machine.
    Mismatch(&'static str),
}

impl core::fmt::Display for MapError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            MapError::NotPageAligned { offset, page } => {
                write!(
                    f,
                    "offset {offset} is not a multiple of the page size, {page}"
                )
            }
            MapError::Empty => write!(f, "there is no code to map"),
            MapError::PastEnd {
                offset,
                len,
                file_len,
            } => write!(
                f,
                "{len} bytes at offset {offset} do not lie inside the file's {file_len}"
            ),
            MapError::Unsupported => write!(f, "this target cannot load native code"),
            MapError::Refused(e) => write!(f, "the system refused the mapping: {e}"),
            MapError::Mismatch(what) => write!(f, "{what}"),
        }
    }
}

impl std::error::Error for MapError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            MapError::Refused(e) => Some(e),
            _ => None,
        }
    }
}

/// A section's code mapped read and execute. Nothing reads it and
/// nothing calls it until [`Mapped::arm`].
///
/// It holds a raw pointer, so it is neither `Send` nor `Sync`: the VM
/// that owns one runs on one thread, and nothing here was made to be
/// shared.
pub struct Mapped {
    inner: sys::Inner,
}

impl Mapped {
    /// Map `len` bytes of `file` from `offset`, read and execute,
    /// private. `offset` is a multiple of the page size, `len` is not
    /// zero, and the range lies inside the file: each is checked before
    /// the system is asked. On a target without a loader this is
    /// [`MapError::Unsupported`] and the file is not touched.
    ///
    /// This is safe because it gives nothing back but the mapping's
    /// length: no reference into the mapped bytes, and no way to run
    /// them.
    pub fn map(file: &std::fs::File, offset: u64, len: usize) -> Result<Mapped, MapError> {
        sys::Inner::map(file, offset, len).map(|inner| Mapped { inner })
    }

    /// The addresses for the `len` bytes of code that lie in `file` from `offset`
    /// on, and nothing behind them: none can be read, written or run. What lies there
    /// comes a piece at a time ([`Mapped::arm_in_pieces`], [`Code::brings`]).
    ///
    /// The offset, the length and the file are looked at as [`Mapped::map`] does.
    /// [`MapError::Unsupported`] on a target that maps no file's code.
    pub fn room_for(
        file: std::fs::File,
        offset: u64,
        len: usize,
    ) -> Result<(Mapped, InFile), MapError> {
        let (inner, page) = sys::Inner::room_for(&file, offset, len)?;
        let lies = InFile { file, offset, page };
        Ok((Mapped { inner }, lies))
    }

    /// Map `bytes`, code that lies in no file of its own (an entry of
    /// the tin's native cache, which can be written after it was read):
    /// the very bytes the caller checked, read and execute, in memory
    /// nothing outside this process can write. Each system has its own
    /// way to that, and what comes of it is armed and called as any
    /// mapping is: [`Mapped::arm`] compares it with the bytes that were
    /// checked.
    ///
    /// - **Linux:** [`sealed`] and then [`Mapped::map`] from the memory
    ///   file's first byte: the two calls as one.
    /// - **Windows on x86-64:** a section of the page file with no name.
    ///   Arbitrary Code Guard is asked for first, and where the process
    ///   prohibits dynamic code nothing is tried. The section is made,
    ///   the bytes and one unwind record are written through a view
    ///   that is unmapped again, a view that is read and execute is
    ///   mapped, and the section's handle is closed: the view keeps the
    ///   section, and with no handle and no name nobody can ask for
    ///   another view of it. What the system says of the view is read
    ///   back (`PAGE_EXECUTE_READ`, a mapped view) before it is given
    ///   out. [`Mapped::arm`] tells the system of the record once the
    ///   comparison has passed.
    /// - **macOS:** anonymous memory, private, read and write; the bytes
    ///   copied in; `mprotect` to read and execute, once; the
    ///   instruction cache told; the maximum protection lowered to read
    ///   and execute (`vm_protect`); and both protections read back
    ///   (`mach_vm_region`), the mapping given out only when both are
    ///   read and execute.
    /// - Every other target: [`MapError::Unsupported`].
    ///
    /// On none of them is a page of the code ever both writable and
    /// executable, and on each it is written before it can be run. A
    /// call the system refuses is [`MapError::Refused`] with the call's
    /// name and the system's error, and the caller runs the bytecode.
    /// `docs/research/loaders.md`, section 7, says what each of the two
    /// gives less than Linux's seals.
    ///
    /// Zero bytes are [`MapError::Empty`]. This is safe for the reason
    /// `map` is: it gives back nothing but the mapping's length.
    //
    // `#[inline]`, and on Linux made of the crate's two public calls and
    // of nothing in `sys`: so no code of it is made in this crate where
    // nothing here calls it, and `map`'s own code is what it was. With a
    // second caller of `sys::Inner::map` in the crate, twelve bytes of
    // `Mapped::map` were laid out another way in `cig` (measured).
    #[inline]
    pub fn of_bytes(bytes: &[u8]) -> Result<Mapped, MapError> {
        #[cfg(all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        ))]
        {
            if bytes.is_empty() {
                return Err(MapError::Empty);
            }
            let file = sealed(bytes)?;
            Mapped::map(&file, 0, bytes.len())
        }
        #[cfg(not(all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        )))]
        {
            sys::Inner::of_bytes(bytes).map(|inner| Mapped { inner })
        }
    }

    /// The mapping's length in bytes.
    pub fn len(&self) -> usize {
        self.inner.len()
    }

    /// A mapping is never empty.
    pub fn is_empty(&self) -> bool {
        self.inner.len() == 0
    }

    /// Make the mapping callable: `code` is the section's code as the
    /// caller read and verified it, `tables` its tables.
    ///
    /// Checked here, each a [`MapError::Mismatch`] that drops the
    /// mapping: the tables are for this machine; `code` is as long as
    /// the tables say and as the mapping is; the mapping holds exactly
    /// `code`'s bytes; every entry has at most [`MAX_ARGS`] arguments
    /// and an offset inside the code, on an instruction boundary; every
    /// body's offset is inside the code, on an instruction boundary.
    ///
    /// # Safety
    ///
    /// The caller vouches for two things nothing here can check.
    ///
    /// **The file does not change under the mapping.** From the moment
    /// the caller read `code` from the file until the returned [`Code`]
    /// is dropped, the mapped range of the file is not written and the
    /// file is not shortened. The image a process is running is such a
    /// file to exactly the extent the process's own code is: the system
    /// maps that code from the same file in the same way, and Linux
    /// refuses to open a running executable for writing. A memory file
    /// from [`sealed`] is such a file by its seals, for as long as it
    /// exists.
    ///
    /// **The bytes are the code generator's.** `code` and `tables` are
    /// the code and the tables of one native section made by cig's code
    /// generator for this machine. So each entry's offset is the first
    /// instruction of a function that follows the entry convention
    /// ([`EntryFn`]); reads
    /// exactly as many argument slots as the entry has arguments; writes
    /// at most the one result slot; touches no other memory than the
    /// context, those slots and its own stack, of which one call uses at
    /// most [`MAX_FRAME`](crate::MAX_FRAME) bytes and calls nest no
    /// deeper than the context's `depth_left`; and returns. Each body's
    /// offset is the first instruction of a function of the body
    /// signature ([`BodyFn`]) that calls nothing but the helpers, through
    /// the context's table, in the same convention. `code` and
    /// `tables` may be one body of such a section, with tables that hold
    /// that body alone at offset 0.
    ///
    /// The caller's evidence is where the bytes came from: a section of
    /// the program's own file, whose sha256 the program's section table
    /// gives and whose footer names the bytecode module it was compiled
    /// from.
    pub unsafe fn arm(self, code: &[u8], tables: &Tables) -> Result<Code, MapError> {
        if Arch::host() != Some(tables.arch) {
            return Err(MapError::Mismatch("the code is for another machine"));
        }
        if code.len() != tables.code_len as usize {
            return Err(MapError::Mismatch(
                "the code is not as long as its tables say",
            ));
        }
        if code.len() != self.inner.len() {
            return Err(MapError::Mismatch("the mapping is not as long as the code"));
        }
        // SAFETY: the caller vouched that the file does not change under
        // the mapping, which is what reading it needs.
        if !unsafe { self.inner.holds(0, code) } {
            return Err(MapError::Mismatch(
                "the mapping does not hold the code that was read",
            ));
        }
        // Windows is told where the frames of the code are once the code
        // is known to be the code that was checked.
        #[cfg(all(windows, target_arch = "x86_64"))]
        self.inner.tell()?;
        self.armed(tables, None)
    }

    /// Make the code callable whose addresses [`Mapped::room_for`] set aside, a piece
    /// at a time: `lies` is what it gave beside them. A piece is `piece` bytes long, a
    /// power of two, or what is left at the end. `is_right` is asked with whole pieces,
    /// one or several that lie side by side: how far the first lies from the code's
    /// first byte, and their bytes.
    ///
    /// Nothing is read here. No body can be entered before [`Code::brings`] has
    /// brought it, and no entry before [`Code::brings_the_entries`]. The tables are
    /// looked at as [`Mapped::arm`] does.
    ///
    /// # Safety
    ///
    /// The caller vouches for what [`Mapped::arm`] asks: that the file does not change
    /// for as long as the [`Code`] is there, and that the bytes of which `is_right` says
    /// yes are the code generator's, with `tables` the tables of the same section.
    pub unsafe fn arm_in_pieces(
        self,
        lies: InFile,
        tables: &Tables,
        piece: usize,
        is_right: IsRight,
    ) -> Result<Code, MapError> {
        if Arch::host() != Some(tables.arch) {
            return Err(MapError::Mismatch("the code is for another machine"));
        }
        if tables.code_len as usize != self.inner.len() {
            return Err(MapError::Mismatch("the mapping is not as long as the code"));
        }
        if !piece.is_power_of_two() {
            return Err(MapError::Mismatch("a piece of the code has an odd length"));
        }
        // As long as a body has none, its code isn't there.
        if tables.bodies.iter().any(|b| b.resumes.is_empty()) {
            return Err(MapError::Mismatch("a body has no place to enter it"));
        }
        // What is mapped is mapped by the page.
        let unit = piece.max(lies.page);
        let units = self.inner.len().div_ceil(unit);
        let late = Late {
            lies,
            unit,
            there: (0..units).map(|_| Cell::new(false)).collect(),
            is_right,
        };
        self.armed(tables, Some(late))
    }

    /// The code with its entries and its bodies, each held to where the code is.
    fn armed(self, tables: &Tables, late: Option<Late>) -> Result<Code, MapError> {
        let align = tables.arch.code_align();
        let mut entries = Vec::with_capacity(tables.entries.len());
        for e in &tables.entries {
            let Ok(args) = u8::try_from(e.args.len()) else {
                return Err(MapError::Mismatch("an entry has too many arguments"));
            };
            if usize::from(args) > MAX_ARGS {
                return Err(MapError::Mismatch("an entry has too many arguments"));
            }
            if e.offset >= tables.code_len {
                return Err(MapError::Mismatch("an entry lies outside the code"));
            }
            if e.offset % align != 0 {
                return Err(MapError::Mismatch(
                    "an entry is not on an instruction boundary",
                ));
            }
            entries.push(Armed {
                offset: e.offset,
                args,
            });
        }
        let mut bodies = Vec::with_capacity(tables.bodies.len());
        for b in &tables.bodies {
            if b.offset >= tables.code_len {
                return Err(MapError::Mismatch("a body lies outside the code"));
            }
            if b.offset % align != 0 {
                return Err(MapError::Mismatch(
                    "a body is not on an instruction boundary",
                ));
            }
            let resumes = u32::try_from(b.resumes.len()).unwrap_or(u32::MAX);
            bodies.push(ArmedBody {
                offset: b.offset,
                resumes: Cell::new(if late.is_some() { 0 } else { resumes }),
                all: resumes,
            });
        }
        let entries_are_there = Cell::new(late.is_none());
        Ok(Code {
            inner: self.inner,
            entries,
            bodies,
            entries_are_there,
            late,
        })
    }
}

/// Where code lies that comes a piece at a time ([`Mapped::room_for`]).
pub struct InFile {
    file: std::fs::File,
    /// Where its first byte is in the file.
    offset: u64,
    /// How long a page of this system is.
    page: usize,
}

/// Who says of whole pieces of the code whether they are right
/// ([`Mapped::arm_in_pieces`]).
pub type IsRight = Box<dyn Fn(usize, &[u8]) -> bool>;

/// The pieces of a code that comes one at a time, and which of them are there.
struct Late {
    lies: InFile,
    /// How much is brought at once: a piece, or a page where that is longer.
    unit: usize,
    /// For each such stretch, whether it's mapped.
    there: Box<[Cell<bool>]>,
    is_right: IsRight,
}

/// A call of the system's that was refused, with the system's error:
/// what [`MapError::Refused`] holds on Windows and macOS, so that what
/// is said names the call.
#[cfg(any(
    all(windows, target_arch = "x86_64"),
    all(
        target_os = "macos",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )
))]
#[derive(Debug)]
struct Call {
    name: &'static str,
    error: std::io::Error,
}

#[cfg(any(
    all(windows, target_arch = "x86_64"),
    all(
        target_os = "macos",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )
))]
impl core::fmt::Display for Call {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}: {}", self.name, self.error)
    }
}

#[cfg(any(
    all(windows, target_arch = "x86_64"),
    all(
        target_os = "macos",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )
))]
impl std::error::Error for Call {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.error)
    }
}

/// The refusal of the call `name` with `error`.
#[cfg(any(
    all(windows, target_arch = "x86_64"),
    all(
        target_os = "macos",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )
))]
fn refused_at(name: &'static str, error: std::io::Error) -> MapError {
    MapError::Refused(std::io::Error::new(error.kind(), Call { name, error }))
}

/// `a` and `b` hold the same bytes, compared eight at a time.
///
/// A slice's `==` is the C library's `memcmp`, and musl's goes a byte
/// at a time: about seven instructions a byte, which was most of what
/// loading a large section cost (61% for one of 155 KiB).
///
/// Every difference is gathered and tested once at the end. The loop
/// over the words then has one bound and no way out of its own, which
/// is the shape a compiler turns into wide loads: it runs to the end
/// whether the bytes differ or not, and they differ only for a file
/// that was changed. Nothing compared here is secret.
///
/// Never inlined: it is one function wherever it is called from, so
/// what it costs a byte does not depend on its caller (inlined into
/// two callers it was once compiled two ways, one of them a third
/// slower).
// Where there is no loader nothing is mapped, and only the tests call it.
#[cfg_attr(
    not(any(
        all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        ),
        all(windows, target_arch = "x86_64"),
        all(
            target_os = "macos",
            any(target_arch = "x86_64", target_arch = "aarch64")
        )
    )),
    allow(dead_code)
)]
#[inline(never)]
fn same(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    // Both cut at the same place: whole words, then fewer than eight
    // bytes.
    let cut = a.len() - a.len() % 8;
    let (a_words, a_rest) = a.split_at(cut);
    let (b_words, b_rest) = b.split_at(cut);
    let word = |bytes: &[u8]| {
        let mut w = [0u8; 8];
        w.copy_from_slice(bytes);
        u64::from_ne_bytes(w)
    };
    let words = a_words
        .chunks_exact(8)
        .zip(b_words.chunks_exact(8))
        .fold(0u64, |differ, (p, q)| differ | (word(p) ^ word(q)));
    let rest = a_rest
        .iter()
        .zip(b_rest)
        .fold(0u8, |differ, (p, q)| differ | (p ^ q));
    words == 0 && rest == 0
}

/// A memory file that `bytes` were written to, sealed against every
/// change: it cannot be written, grown or shortened, and the seals
/// cannot be taken off. It has no name in any file system and is
/// closed on `exec`.
///
/// It is for code that is kept where it could change after it was
/// checked. The caller hands over the very bytes it checked, and
/// [`Mapped::map`]`(&file, 0, bytes.len())` maps them from here: the
/// kernel then refuses, for as long as the file exists, every write to
/// it, every shared mapping that could write it, and every change of
/// its length, through this descriptor or any other.
///
/// In order: the file is made (`memfd_create` with `MFD_CLOEXEC`,
/// `MFD_ALLOW_SEALING` and `MFD_NOEXEC_SEAL`, and without the last on
/// a kernel that answers `EINVAL` because it does not know it, before
/// 6.3); `bytes` are written; the four seals are added (`F_SEAL_WRITE`,
/// `F_SEAL_GROW`, `F_SEAL_SHRINK`, `F_SEAL_SEAL`); and the seals are
/// read back. The file is given out only when all four are found on
/// it. `MFD_NOEXEC_SEAL` says the file cannot be run as a program,
/// which it never is; mapping it read and execute is not that, and is
/// allowed.
///
/// **What the file holds is settled by [`Mapped::arm`], not here.**
/// Between the file's making and its sealing another process of the
/// same user can reach it through this process's descriptors and write
/// to it. So the file is not read back here, and a caller does not
/// take its contents on trust: it arms the mapping with the very bytes
/// it checked. `arm` compares the mapping with those bytes, as it does
/// for every file, and for this one the comparison is made after the
/// seals, of bytes that can no longer change.
///
/// [`MapError::Unsupported`] on a target without a loader;
/// [`MapError::Refused`] when the system gives no such file, the bytes
/// cannot be written, or it will not seal it.
///
/// This is safe: it makes a file and returns it. Nothing is mapped and
/// nothing can be run.
pub fn sealed(bytes: &[u8]) -> Result<std::fs::File, MapError> {
    sys::sealed(bytes)
}

/// The helpers' table for the host `$host`: the crate's glue, a function
/// of the convention for each helper.
macro_rules! helpers_of {
    ($host:ty) => {
        Helpers {
            run: glue::host_run_c::<$host>,
            list: glue::host_list_c::<$host>,
            again: glue::host_again_c::<$host>,
            push: glue::host_push_c::<$host>,
            copy: glue::host_copy_c::<$host>,
            clear: glue::host_clear_c::<$host>,
            fields: glue::host_fields_c::<$host>,
            quick: glue::host_quick_c::<$host>,
            take: glue::host_take_c::<$host>,
            look: glue::host_look_c::<$host>,
            captured: glue::host_captured_c::<$host>,
            run_in: glue::host_run_in_c::<$host>,
            again_in: glue::host_again_in_c::<$host>,
            quick_in: glue::host_quick_in_c::<$host>,
            which: glue::host_which_c::<$host>,
            captured_in: glue::host_captured_in_c::<$host>,
            carry: glue::host_carry_c::<$host>,
            new_map: glue::new_map_c::<$host>,
            new_list: glue::new_list_c::<$host>,
            let_go: glue::let_go_c::<$host>,
            repeated: glue::repeated_c::<$host>,
            compares: glue::compares_c::<$host>,
            builtin: glue::builtin_c::<$host>,
            at_key: glue::at_key_c::<$host>,
            make_room: glue::make_room_c::<$host>,
            new_function: glue::new_function_c::<$host>,
            item_of: glue::item_of_c::<$host>,
            new_flat: glue::new_flat_c::<$host>,
            settles: glue::settles_c::<$host>,
            append: glue::append_c::<$host>,
            put_over: glue::put_over_c::<$host>,
            made_plain: glue::made_plain_c::<$host>,
        }
    };
}

/// The one table of a host's helpers.
struct Table<H>(core::marker::PhantomData<H>);

impl<H: Host> Table<H> {
    const HELPERS: Helpers = helpers_of!(H);
}

/// What a call needs of an entry.
#[derive(Clone, Copy)]
struct Armed {
    offset: u32,
    args: u8,
}

/// What `enter` needs of a body: where its code starts and how many
/// resume points it has.
struct ArmedBody {
    offset: u32,
    /// None as long as its code isn't there ([`Code::brings`]): then it can't be
    /// entered at any.
    resumes: Cell<u32>,
    /// What its tables say.
    all: u32,
}

impl ArmedBody {
    /// Its code is there.
    #[inline(always)]
    fn is_there(&self) -> bool {
        self.resumes.get() == self.all
    }
}

/// A section's code, callable: a mapping its caller vouched for
/// ([`Mapped::arm`]).
pub struct Code {
    inner: sys::Inner,
    entries: Vec<Armed>,
    bodies: Vec<ArmedBody>,
    /// The entries' code is there ([`Code::brings_the_entries`]).
    entries_are_there: Cell<bool>,
    /// What comes a piece at a time. `None` where all of the code is there.
    late: Option<Late>,
}

impl Code {
    /// How many entries it has.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// It has no entry.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// How many bodies it has.
    pub fn bodies(&self) -> usize {
        self.bodies.len()
    }

    /// Have body `body`'s code here: done already, but where the code comes a piece at a
    /// time ([`Mapped::arm_in_pieces`]). There the pieces it lies in are read, checked and
    /// mapped, those that aren't yet. What a body needs of the code reaches to where the
    /// next one begins.
    ///
    /// On an error the body can't be entered, and nothing is mapped that wasn't checked.
    /// Another body that was brought before stays.
    pub fn brings(&self, body: usize) -> Result<(), MapError> {
        let Some(b) = self.bodies.get(body) else {
            return Err(MapError::Mismatch("there is no such body"));
        };
        if !b.is_there() {
            let behind = self.bodies.iter().map(|other| other.offset);
            let next = behind.filter(|at| *at > b.offset).min();
            self.brings_from(b.offset as usize, next)?;
            b.resumes.set(b.all);
        }
        Ok(())
    }

    /// The same for the entries, which lie in front of all bodies and call one another.
    pub fn brings_the_entries(&self) -> Result<(), MapError> {
        if !self.entries_are_there.get() {
            self.brings_from(0, self.bodies.iter().map(|b| b.offset).min())?;
            self.entries_are_there.set(true);
        }
        Ok(())
    }

    /// The pieces from the one that has the byte `from` up to the one before `to`, or to the
    /// last one there is.
    fn brings_from(&self, from: usize, to: Option<u32>) -> Result<(), MapError> {
        let Some(late) = &self.late else {
            return Ok(());
        };
        let len = self.inner.len();
        let to = to.map_or(len, |to| to as usize).min(len);
        let mut units = from / late.unit..to.div_ceil(late.unit);
        let is_there = |unit: usize| late.there.get(unit).is_none_or(Cell::get);
        // Those that lie side by side and are missing, all at once.
        while let Some(first) = units.find(|unit| !is_there(*unit)) {
            let more = units.clone().take_while(|unit| !is_there(*unit)).count();
            let last = first + more;
            let (at, end) = (first * late.unit, ((last + 1) * late.unit).min(len));
            self.brings_these(late, at, end - at)?;
            late.there
                .iter()
                .take(last + 1)
                .skip(first)
                .for_each(|there| there.set(true));
        }
        Ok(())
    }

    /// `len` bytes from the byte `at` on, whole pieces: read, checked, mapped, and the
    /// mapping compared with what was checked.
    fn brings_these(&self, late: &Late, at: usize, len: usize) -> Result<(), MapError> {
        let InFile { file, offset, .. } = &late.lies;
        let bytes = sys::read_at(file, *offset + at as u64, len).map_err(MapError::Refused)?;
        if !(late.is_right)(at, &bytes) {
            return Err(MapError::Mismatch(
                "a piece of the code is not as it was made",
            ));
        }
        self.inner.maps(file, *offset + at as u64, at, len)?;
        // SAFETY: these bytes were mapped just now, and whoever armed the code vouched that
        // the file does not change under the mapping.
        if !unsafe { self.inner.holds(at, &bytes) } {
            self.inner.takes_back(at, len);
            return Err(MapError::Mismatch(
                "the mapping does not hold the code that was read",
            ));
        }
        Ok(())
    }

    /// Where body `body`'s first instruction is: what a machine says of it to
    /// machine code that may enter it by itself
    /// ([`Callee::code`](crate::frames::Callee::code)). The address holds for as
    /// long as this does. `None` for a body whose code isn't there
    /// ([`Code::brings`]).
    pub fn address(&self, body: usize) -> Option<*const u8> {
        let b = self.bodies.get(body).filter(|b| b.is_there())?;
        Some(self.inner.address(b.offset))
    }

    /// Where typed entry `entry`'s first instruction is: what a machine says of
    /// it to machine code that may call it by itself
    /// ([`Functions::open_entry`](crate::frames::Functions::open_entry)). The
    /// address holds for as long as this does. `None` as long as the entries' code isn't
    /// there ([`Code::brings_the_entries`]).
    pub fn entry_address(&self, entry: usize) -> Option<*const u8> {
        let e = self.entries.get(entry)?;
        if !self.entries_are_there.get() {
            return None;
        }
        Some(self.inner.address(e.offset))
    }

    /// Call entry `entry` (its index in the tables' entries) with
    /// `args`, one 64-bit slot an argument: the status it returned and
    /// its result slot. `None`, having run nothing, when there is no
    /// such entry or `args` is not as many slots as it takes.
    ///
    /// `ctx.depth_left` is how deep the code's own calls may nest: the
    /// caller sets it to what its stack has room for, at
    /// [`MAX_FRAME`](crate::MAX_FRAME) bytes a call.
    pub fn call(&self, entry: usize, ctx: &mut Context, args: &[u64]) -> Option<(u32, u64)> {
        let e = *self.entries.get(entry)?;
        if args.len() != usize::from(e.args) || !self.entries_are_there.get() {
            return None;
        }
        // SAFETY: `e.offset` is an entry of the tables this mapping was
        // armed with, so `arm`'s caller vouched that it starts a
        // function of the entry convention that reads `e.args` argument
        // slots, and `args` holds exactly that many.
        Some(unsafe { self.inner.call(e.offset, ctx, args) })
    }

    /// Enter body `body` (its index in the tables) at its resume point
    /// `at` (that point's index in the body's `resumes`), with `host`
    /// behind the helpers. [`None`], with
    /// nothing run, when there is no such body or that body has no such
    /// resume point. Sets `ctx.helpers` and `ctx.host`; the caller sets
    /// every other field.
    ///
    /// A panic in a method of `host` is caught, the body is told
    /// [`Stop::Raised`] and the panic is resumed once the body has
    /// returned. A stop whose bits are not one of the three kinds comes
    /// back as [`Stop::Defect`]`(0)`. On a target without a loader this
    /// is always [`None`].
    pub fn enter<H: Host>(
        &self,
        body: usize,
        at: u32,
        ctx: &mut Context,
        host: &mut H,
    ) -> Option<Stop> {
        let b = self.bodies.get(body)?;
        // One that isn't there has none.
        if at >= b.resumes.get() {
            return None;
        }
        // SAFETY: `b.offset` is a body of the tables this mapping was
        // armed with, so `arm`'s caller vouched that it starts a body
        // of the signature `BodyFn`.
        let enter = |ctx: &mut Context| {
            let top = ctx.top;
            // SAFETY: as above.
            let gave = unsafe { self.inner.enter_at(b.offset, ctx, at) };
            ctx.top = top;
            gave.what
        };
        Some(stopped(entered(ctx, host, enter)))
    }

    /// [`Code::enter`] for a body that may get to its function's return: where another body can
    /// call the function ([`Code::enter_called`]), the body gives back what the function gives,
    /// whoever entered it. `result` has that then, which was null, and the bits are
    /// [`RETURNED`](crate::layout::RETURNED) with its tag. Otherwise they are those of a stop.
    ///
    /// The frame is as the VM made it. Nothing that the body kept lies in its registers any
    /// more, and what the VM put there, and nobody took away, does still. The host ends it.
    #[inline(always)]
    pub fn enter_frame<H: Host>(
        &self,
        body: usize,
        at: u32,
        result: &mut H::Value,
        ctx: &mut Context,
        host: &mut H,
    ) -> Option<u64> {
        let b = self.bodies.get(body)?;
        // One that isn't there has none.
        if at >= b.resumes.get() {
            return None;
        }
        let mut word = 0;
        let enter = |ctx: &mut Context| {
            let (r0, top) = (ctx.frame, ctx.top);
            // SAFETY: as in `enter`.
            let gave = unsafe { self.inner.enter_at(b.offset, ctx, at) };
            is_back(ctx, (r0, top), top, gave.what);
            word = gave.word;
            gave.what
        };
        let what = entered(ctx, host, enter);
        if let Some(tag) = layout::returned(what) {
            // One whose values aren't laid out so has no use for a result.
            if !value::is_laid_out::<H::Value>() {
                return Some(Stop::Defect(0).bits());
            }
            // SAFETY: a function's result, which has a holder for whoever called.
            unsafe { value::put_together(result, tag, word) };
        }
        Some(what)
    }

    /// Call body `body` as the body of another function calls it
    /// ([`mod@crate::frames`]), `on` a record: its function's registers are the
    /// ones from `ctx.frame` on. The `args` are lent for as long as this runs: the
    /// function's first four, and any others lie in its registers.
    ///
    /// What it gives back is [`RETURNED`](crate::layout::RETURNED) with a tag, and
    /// then `result`, which was null, has what the function gave;
    /// [`REFUSED`](crate::layout::REFUSED), with nothing done; or the bits of a stop,
    /// and then the host stands at the record of the call that stopped. [`None`],
    /// with nothing done, when there is no such body, or when the runtime's values
    /// aren't what machine code takes them for.
    ///
    /// Everything else is as [`Code::enter`] has it.
    pub fn enter_called<H: Host>(
        &self,
        body: usize,
        on: Record,
        (args, result): (&[H::Value; layout::ARGUMENTS], &mut H::Value),
        ctx: &mut Context,
        host: &mut H,
    ) -> Option<u64> {
        let b = self.bodies.get(body).filter(|b| b.is_there())?;
        if !value::is_laid_out::<H::Value>() {
            return None;
        }
        if ctx.top.is_null() {
            return Some(layout::REFUSED);
        }
        let (r0, top, steps) = (ctx.frame, ctx.top, ctx.steps_left);
        let (tags, words) = handed(args);
        let record = on.begins(ctx, tags);
        // SAFETY: `b.offset` is a body of the tables this mapping was armed
        // with, so `arm`'s caller vouched that it starts a body, and that every
        // body can be called so.
        let code =
            unsafe { core::mem::transmute::<*const u8, BodyFn>(self.inner.address(b.offset)) };
        let ([a, b, c, d], mut word) = (words, 0);
        let call = |ctx: &mut Context| {
            // SAFETY: the body signature's own terms.
            let gave = unsafe { code(ctx, r0, steps, record, a, b, c, d) };
            is_back(ctx, (r0, top), record, gave.what);
            word = gave.word;
            gave.what
        };
        let what = entered(ctx, host, call);
        if let Some(tag) = layout::returned(what) {
            // SAFETY: a function's result, which has a holder for whoever called.
            unsafe { value::put_together(result, tag, word) };
        }
        Some(what)
    }

    /// [`Code::enter_called`] on [`Record::Ours`], for one of the `calls` after another as long
    /// as they go on and each comes to its return. What is the same for all of them is done
    /// once: the context has the helpers and the host throughout.
    ///
    /// `None` where the calls are over. Otherwise what the last one gave back, which has no
    /// result: [`REFUSED`](crate::layout::REFUSED), with nothing done for it, or the bits of a
    /// stop.
    #[inline(always)]
    pub fn enter_each<H: Host>(
        &self,
        body: usize,
        closure: Option<*const u8>,
        calls: &mut impl InTurn<H>,
        ctx: &mut Context,
        host: &mut H,
    ) -> Option<u64> {
        let can_be = value::is_laid_out::<H::Value>() && !ctx.top.is_null();
        let Some(b) = self.bodies.get(body).filter(|b| can_be && b.is_there()) else {
            return Some(layout::REFUSED);
        };
        // SAFETY: `b.offset` is a body of the tables this mapping was armed
        // with, so `arm`'s caller vouched that it starts a body, and that every
        // body can be called so.
        let code =
            unsafe { core::mem::transmute::<*const u8, BodyFn>(self.inner.address(b.offset)) };
        // The host is this function's alone until it returns. While a body runs it is the
        // helpers', and in between it is `calls`', each time by this one pointer.
        let host: *mut H = host;
        ctx.helpers = &Table::<H>::HELPERS;
        ctx.host = host.cast();
        let on = Record::Ours(closure);
        let (r0, top) = (ctx.frame, ctx.top);
        let stop = loop {
            let (tags, words) = handed(calls.lent());
            let steps = ctx.steps_left;
            let record = on.begins(ctx, tags);
            let [a, b, c, d] = words;
            // SAFETY: the body signature's own terms.
            let gave = unsafe { code(ctx, r0, steps, record, a, b, c, d) };
            is_back(ctx, (r0, top), record, gave.what);
            let Some(tag) = layout::returned(gave.what) else {
                break Some(gave.what);
            };
            // SAFETY: a function's result, which has a holder for whoever called, and
            // `can_be` says that such a value is laid out so.
            let v = unsafe { value::made_of::<H::Value>(tag, gave.word) };
            // SAFETY: the body has returned, so nobody has the host but this one.
            let host = unsafe { &mut *host };
            if glue::has_a_panic() || !calls.gave(v, ctx, host) {
                break None;
            }
        };
        // What `entered` does behind one call.
        // SAFETY: no body runs any more, and `ctx.top` is a record.
        let host = unsafe { &mut *host };
        if unsafe { (*ctx.top).marks } & frames::HERE == 0 {
            host.stand(ctx);
        }
        ctx.helpers = core::ptr::null();
        ctx.host = core::ptr::null_mut();
        if let Some(payload) = glue::take_panic() {
            std::panic::resume_unwind(payload);
        }
        stop
    }
}

/// Calls of one body, one after another ([`Code::enter_each`]).
pub trait InTurn<H: Host> {
    /// What the next call is lent: the function's arguments, as many as it takes and no more
    /// than [`ARGUMENTS`](crate::layout::ARGUMENTS).
    fn lent(&self) -> &[H::Value];
    /// The call is over, and gave `v`. Whether there is another call to make.
    ///
    /// The host stands where it stood when it was last asked for something, if it was at all
    /// while the body ran: at the call that asked, which may be over. Before it is asked for
    /// anything here it has to come back ([`Host::stand`]).
    fn gave(&mut self, v: H::Value, ctx: &mut Context, host: &mut H) -> bool;
}

/// What a body is lent: the tags of its first arguments, a byte each and the first one's lowest,
/// and their words. One that isn't there is null.
#[inline(always)]
fn handed<T>(args: &[T]) -> (u32, [u64; layout::ARGUMENTS]) {
    let (mut tags, mut words) = (0, [0; layout::ARGUMENTS]);
    // The tags are put together in a register: four bytes that were stored one by one can't be
    // read at once until all of them have left for the cache.
    for ((arg, word), at) in args.iter().zip(&mut words).zip((0..).step_by(8)) {
        let tag;
        (tag, *word) = value::taken_apart(arg);
        tags |= u32::from(tag) << at;
    }
    (tags, words)
}

/// The record a body begins on that is called ([`Code::enter_called`]).
#[derive(Debug, Clone, Copy)]
pub enum Record {
    /// One of its own, the one after `ctx.top`'s, with these marks: they say where
    /// the call was made. Where the function captured something, the register below
    /// its own holds its value.
    Its(u32),
    /// The runtime's, which is `ctx.top`'s: it made the call, and would enter the body
    /// at the function's first instruction. Where the function captured something, its
    /// block is there, wherever its value lies ([`address_of`](crate::block::address_of)).
    ///
    /// Parts of that record are written over as those of any call's are, so the host
    /// puts them back when it is asked for something or when the call is over,
    /// whichever comes first ([`Host::stand`]).
    Ours(Option<*const u8>),
}

impl Record {
    /// The record that the body is called with: it says so, and that the first arguments
    /// have these tags, a byte each and the first one's lowest. The context is as a body finds
    /// it then: with the closure in the first of the slots, where the record is the runtime's own.
    ///
    /// `ctx.top` is a record of [`Frames::room`](frames::Frames::room)'s.
    #[inline(always)]
    pub fn begins(self, ctx: &mut Context, tags: u32) -> *mut Frame {
        let (record, marks) = match self {
            Record::Its(marks) => (ctx.top.wrapping_add(1), marks),
            Record::Ours(closure) => {
                if let Some(closure) = closure {
                    ctx.slots[0] = closure as u64;
                }
                (ctx.top, 0)
            }
        };
        let how = u64::from(marks) << layout::MARKS | u64::from(tags);
        // SAFETY: the record on top, or the one behind it. There is memory for that wherever
        // the one on top is, and nobody else has either while this runs.
        unsafe {
            record.byte_add(layout::FRAME_HOW).cast::<u64>().write(how);
            let entered = record.byte_add(layout::FRAME_ENTERED).cast::<i64>();
            entered.write(ctx.steps_left);
        }
        record
    }
}

/// A body that the runtime has called on `record` gave back `what`. Whatever ran meanwhile has
/// said of other calls in the context which registers and which record they have. If the
/// function has returned, the context has those again that it had before the call. If the body
/// stopped, its record is the innermost, and a body that did nothing has said nothing.
#[inline(always)]
pub fn is_back(ctx: &mut Context, (r0, top): (*mut u8, *mut Frame), record: *mut Frame, what: u64) {
    if layout::returned(what).is_some() {
        (ctx.frame, ctx.top) = (r0, top);
    } else if what != layout::REFUSED {
        ctx.top = record;
    }
}

/// The stop whose bits a body gave back that gives back nothing else.
#[inline(always)]
fn stopped(bits: u64) -> Stop {
    Stop::from_bits(bits).unwrap_or(Stop::Defect(0))
}

/// What a body gave back that `enter` enters with the context as it needs it:
/// with the helpers and with `host` behind them, for as long as it runs.
#[inline(always)]
fn entered<H: Host>(
    ctx: &mut Context,
    host: &mut H,
    enter: impl FnOnce(&mut Context) -> u64,
) -> u64 {
    // `host` is borrowed exclusively until the body has returned.
    ctx.helpers = &Table::<H>::HELPERS;
    ctx.host = host as *mut H as *mut core::ffi::c_void;
    // A host that keeps no records has one here for the helpers to find, and one behind it that
    // a body may write before it hears that no call can nest.
    let mut own = [Frame::default(); 2];
    own[0].marks = frames::HERE;
    let has_none = ctx.top.is_null();
    if has_none {
        ctx.top = own.as_mut_ptr();
    }
    let bits = enter(ctx);
    // SAFETY: a record, as every helper finds it (`glue::asked`).
    if unsafe { (*ctx.top).marks } & frames::HERE == 0 {
        host.stand(ctx);
    }
    // Whatever the body returned, clear the pointers so that the
    // next call of `enter` does not see stale ones.
    ctx.helpers = core::ptr::null();
    ctx.host = core::ptr::null_mut();
    if has_none {
        ctx.top = core::ptr::null_mut();
    }
    // Resume the panic a helper caught, if any.
    if let Some(payload) = glue::take_panic() {
        std::panic::resume_unwind(payload);
    }
    bits
}

/// Call the entry whose first instruction lies at `entry` with `args`,
/// one 64-bit slot an argument: the status it returned and its result
/// slot. What [`Code::call`] does once it has found the entry in its
/// mapping, for code that no [`Mapped`] holds.
///
/// It is for this crate's tests of the convention and for its probe
/// (`examples/loader_probe.rs`), which run code on systems that have no
/// loader yet: code the test program was linked with, or code the probe
/// mapped by a system's own calls. A program reaches native code through
/// [`Mapped::arm`] and no other way.
///
/// # Safety
///
/// `entry` is the first instruction of a function of the entry
/// convention ([`EntryFn`]) that reads `args.len()` argument slots, in
/// memory that can be run and does not change while it runs; and the
/// function keeps what [`Mapped::arm`] asks of an entry.
#[doc(hidden)]
#[cfg(all(
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
pub unsafe fn call_at(entry: *const u8, ctx: &mut Context, args: &[u64]) -> (u32, u64) {
    let mut result = 0u64;
    // SAFETY: a function pointer is an address, and the caller vouched
    // that a function of this signature starts at this one.
    let entry: EntryFn = unsafe { core::mem::transmute::<*const u8, EntryFn>(entry) };
    // SAFETY: the entry convention's own terms. `ctx` is one context,
    // exclusively borrowed for the call; `args` points to as many slots
    // as the function reads; `result` is one slot.
    let status = unsafe { entry(ctx, args.as_ptr(), &mut result) };
    (status, result)
}

/// Enter the body whose first instruction lies at `body` at its resume
/// index `at`, with `host` behind the helpers: what [`Code::enter`] does
/// once it has found the body in its mapping, for code that no
/// [`Mapped`] holds. The helpers are the crate's own glue, a panic in a
/// method of `host` is caught there and resumed once the body has
/// returned, and a stop that is none of the three kinds comes back as
/// [`Stop::Defect`]`(0)`, all as [`Code::enter`] has it.
///
/// It is for what [`call_at`] is for, and for nothing else.
///
/// # Safety
///
/// `body` is the first instruction of a function of the body signature
/// ([`BodyFn`]) that has a resume index `at`, in memory that can be run
/// and does not change while it runs; and the function keeps what
/// [`Mapped::arm`] asks of a body.
#[doc(hidden)]
#[cfg(all(
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
pub unsafe fn enter_at<H: Host>(body: *const u8, at: u32, ctx: &mut Context, host: &mut H) -> Stop {
    // SAFETY: a function pointer is an address, and the caller vouched
    // that a function of the body signature starts at this one.
    let body: BodyFn = unsafe { core::mem::transmute::<*const u8, BodyFn>(body) };
    // SAFETY: the body signature's own terms.
    stopped(entered(
        ctx,
        host,
        |ctx| unsafe { resumed(body, ctx, at) }.what,
    ))
}

mod glue {
    //! The glue between a body and a [`super::Host`]: a function of the
    //! convention for each helper, the same on every system. Each finds
    //! its host by the context, asks it, and catches a panic: none
    //! crosses a frame of native code.

    use super::{ByKey, Came, Compare, Gave, Host, Item, LaidDown, Lies, Stop};
    use crate::frames::HERE;
    use crate::{block, layout, value, Context};
    use core::mem::{align_of, size_of};
    use std::any::Any;
    use std::cell::{Cell, RefCell};
    use std::panic::{catch_unwind, AssertUnwindSafe};

    thread_local! {
        /// Whether there is one in [`CAUGHT`]: what each entry of a body asks,
        /// at the price of one load.
        static HAS_ONE: Cell<bool> = const { Cell::new(false) };
        /// Where a helper's panic is kept for [`super::Code::enter`] to
        /// resume once the body has returned. One payload at a time:
        /// a second panic is dropped (the body still sees it as
        /// [`Stop::Raised`]).
        static CAUGHT: RefCell<Option<Box<dyn Any + Send + 'static>>> =
            const { RefCell::new(None) };
    }

    /// Put `payload` aside so [`super::Code::enter`] resumes it after
    /// the body returns.
    fn store_panic(payload: Box<dyn Any + Send + 'static>) {
        CAUGHT.with(|cell| {
            let mut slot = cell.borrow_mut();
            // Keep the first; a second panic reaches [`super::Code::enter`]
            // through the first one's resume.
            if slot.is_none() {
                *slot = Some(payload);
                HAS_ONE.set(true);
            }
        });
    }

    /// Take the panic payload a helper left behind, if any.
    #[inline(always)]
    pub(super) fn take_panic() -> Option<Box<dyn Any + Send + 'static>> {
        match HAS_ONE.get() {
            true => taken(),
            false => None,
        }
    }

    /// Whether a helper left a panic behind that nobody has taken yet.
    #[inline(always)]
    pub(super) fn has_a_panic() -> bool {
        HAS_ONE.get()
    }

    #[cold]
    #[inline(never)]
    fn taken() -> Option<Box<dyn Any + Send + 'static>> {
        HAS_ONE.set(false);
        CAUGHT.with(|cell| cell.borrow_mut().take())
    }

    /// What `ask` gives, of a body's host and the context the body runs with.
    /// The host stands at the record the body is on then. Where one of the two
    /// panics it is `or`, with the panic put aside for [`super::Code::enter`]
    /// to resume.
    ///
    /// Part of every helper: what each pays for the calls machine code makes by
    /// itself is one load and one test.
    ///
    /// # Safety
    ///
    /// `ctx` is what a body gives a helper ([`super::Code::enter`]).
    #[inline(always)]
    unsafe fn asked<H: Host, R>(
        ctx: *mut Context,
        or: R,
        ask: impl FnOnce(&mut H, &mut Context) -> R,
    ) -> R {
        // SAFETY: `enter`'s caller borrows `host` exclusively for the
        // length of the body's run, and the body has not returned yet,
        // so `ctx.host` is a valid `*mut H` to a live `H` (set by
        // `enter` before the body was entered). `ctx` itself is the
        // same exclusive borrow.
        let (host, cx) = unsafe { (&mut *((*ctx).host as *mut H), &mut *ctx) };
        let result = catch_unwind(AssertUnwindSafe(|| {
            // SAFETY: `ctx.top` is a record: the one the body was entered with,
            // which `enter` saw to, or one that machine code wrote in the room
            // the host said there was behind it.
            if unsafe { (*cx.top).marks } & HERE == 0 {
                host.stand(cx);
            }
            ask(host, cx)
        }));
        result.unwrap_or_else(|payload| {
            store_panic(payload);
            or
        })
    }

    /// What `does` does, for a helper that asks nothing of the frame: the host is
    /// left alone, and stands where it stood. A panic is put aside for
    /// [`super::Code::enter`] to resume.
    #[inline(always)]
    fn by_itself(does: impl FnOnce()) {
        if let Err(payload) = catch_unwind(AssertUnwindSafe(does)) {
            store_panic(payload);
        }
    }

    /// The address that `does` gives. The body writes to it at once, so there is no
    /// answer for one that isn't there: a panic ends the process. (It has said by
    /// then what it was about.)
    #[inline(always)]
    fn an_address(does: impl FnOnce() -> u64) -> u64 {
        catch_unwind(AssertUnwindSafe(does)).unwrap_or_else(|_| std::process::abort())
    }

    /// A stop as a helper gives it. None is ever [`Stop::Defect`] but for a
    /// host's own mistake.
    fn bits(stop: Stop) -> u64 {
        match stop {
            Stop::Defect(_) => Stop::Defect(0).bits(),
            other => other.bits(),
        }
    }

    native! {
        /// The glue for `Host::run`. A panic comes back as
        /// [`Stop::Raised`]`(from)`.
        pub(super) unsafe fn host_run_c<H: Host>(ctx: *mut Context, from: u32, to: u32) -> u64 {
            // SAFETY: the context is a body's.
            bits(unsafe { asked::<H, _>(ctx, Stop::Raised(from), |host, cx| host.run(cx, from, to)) })
        }
    }

    native! {
        /// The glue for `Host::list`.
        pub(super) unsafe fn host_list_c<H: Host>(ctx: *mut Context, reg: u32) -> u32 {
            // SAFETY: the context is a body's.
            unsafe { asked::<H, _>(ctx, false, |host, cx| host.list(cx, reg)) as u32 }
        }
    }

    native! {
        /// The glue for `Host::again`. A panic comes back as
        /// [`Stop::Raised`]`(pc)`.
        pub(super) unsafe fn host_again_c<H: Host>(ctx: *mut Context, pc: u32) -> u64 {
            // SAFETY: the context is a body's.
            bits(unsafe { asked::<H, _>(ctx, Stop::Raised(pc), |host, cx| host.again(cx, pc)) })
        }
    }

    native! {
        /// The glue for `Host::push`.
        pub(super) unsafe fn host_push_c<H: Host>(
            ctx: *mut Context,
            list: u32,
            value: u32,
            dst: u32,
        ) -> u32 {
            // SAFETY: the context is a body's.
            unsafe { asked::<H, _>(ctx, false, |host, cx| host.push(cx, list, value, dst)) as u32 }
        }
    }

    native! {
        /// The glue for `Host::copy`.
        pub(super) unsafe fn host_copy_c<H: Host>(ctx: *mut Context, dst: u32, src: u32) -> u32 {
            // SAFETY: the context is a body's.
            unsafe { asked::<H, _>(ctx, false, |host, cx| host.copy(cx, dst, src)) as u32 }
        }
    }

    native! {
        /// The glue for `Host::clear`.
        pub(super) unsafe fn host_clear_c<H: Host>(ctx: *mut Context, reg: u32) -> u32 {
            // SAFETY: the context is a body's.
            unsafe { asked::<H, _>(ctx, false, |host, cx| host.clear(cx, reg)) as u32 }
        }
    }

    native! {
        /// The glue for `Host::fields`.
        pub(super) unsafe fn host_fields_c<H: Host>(ctx: *mut Context, reg: u32) -> u32 {
            // SAFETY: the context is a body's.
            unsafe { asked::<H, _>(ctx, false, |host, cx| host.fields(cx, reg)) as u32 }
        }
    }

    /// What `quick` and `quick_in` answer: what is none of the three answers is
    /// "it did not run".
    fn answer(done: u32) -> u32 {
        match done {
            1 | 2 => done,
            _ => 0,
        }
    }

    native! {
        /// The glue for `Host::quick`.
        pub(super) unsafe fn host_quick_c<H: Host>(ctx: *mut Context, pc: u32) -> u32 {
            // SAFETY: the context is a body's.
            answer(unsafe { asked::<H, _>(ctx, 0, |host, cx| host.quick(cx, pc)) })
        }
    }

    native! {
        /// The glue for `Host::quick_in`.
        pub(super) unsafe fn host_quick_in_c<H: Host>(ctx: *mut Context, pc: u32) -> u32 {
            // SAFETY: the context is a body's.
            answer(unsafe { asked::<H, _>(ctx, 0, |host, cx| host.quick_in(cx, pc)) })
        }
    }

    native! {
        /// The glue for `Host::take`.
        pub(super) unsafe fn host_take_c<H: Host>(ctx: *mut Context, dst: u32, at: u64) -> u32 {
            let take = |host: &mut H, cx: &mut Context| {
                // SAFETY: native code hands an address in view
                // ([`Helpers::take`]): one the host gave it for a value of its
                // own type, or counted from that inside the same list or map,
                // which has not moved or been freed since. It is shared here,
                // before the host writes the register: what the register held
                // may be the last to hold what the value lies in.
                let value = unsafe { (*(at as *const H::Value)).clone() };
                host.take(cx, dst, value)
            };
            // SAFETY: the context is a body's.
            unsafe { asked::<H, _>(ctx, false, take) as u32 }
        }
    }

    native! {
        /// The glue for `Host::look`.
        pub(super) unsafe fn host_look_c<H: Host>(ctx: *mut Context, at: u64) -> u32 {
            let look = |host: &mut H, cx: &mut Context| {
                // SAFETY: an address in view, as in `host_take_c`; nothing is
                // written or freed while the host looks at the value.
                host.look(cx, unsafe { &*(at as *const H::Value) })
            };
            // SAFETY: the context is a body's.
            unsafe { asked::<H, _>(ctx, Item::Neither, look) as u32 }
        }
    }

    native! {
        /// The glue for `Host::captured`.
        pub(super) unsafe fn host_captured_c<H: Host>(ctx: *mut Context, up: u32) -> u64 {
            // SAFETY: the context is a body's.
            unsafe { asked::<H, _>(ctx, 0, |host, _| host.captured(up) as u64) }
        }
    }

    native! {
        /// The glue for `Host::which`.
        pub(super) unsafe fn host_which_c<H: Host>(ctx: *mut Context, reg: u32) -> u32 {
            // SAFETY: the context is a body's.
            unsafe { asked::<H, _>(ctx, 0, |host, _| host.which(reg)) }
        }
    }

    native! {
        /// The glue for `Host::captured_in`.
        pub(super) unsafe fn host_captured_in_c<H: Host>(
            ctx: *mut Context,
            reg: u32,
            up: u32,
        ) -> u64 {
            // SAFETY: the context is a body's.
            unsafe { asked::<H, _>(ctx, 0, |host, _| host.captured_in(reg, up) as u64) }
        }
    }

    native! {
        /// The glue for `Host::carry`. A panic comes back as
        /// [`Stop::Raised`]`(0)`.
        pub(super) unsafe fn host_carry_c<H: Host>(ctx: *mut Context, stop: u64) -> u64 {
            let stop = Stop::from_bits(stop).unwrap_or(Stop::Defect(0));
            // SAFETY: the context is a body's.
            bits(unsafe { asked::<H, _>(ctx, Stop::Raised(0), |host, cx| host.carry(cx, stop)) })
        }
    }

    native! {
        /// The glue for `Host::new_map`.
        pub(super) unsafe fn new_map_c<H: Host>(_ctx: *mut Context, room: u32) -> u64 {
            an_address(|| H::new_map(room))
        }
    }

    native! {
        /// The glue for `Host::new_list`.
        pub(super) unsafe fn new_list_c<H: Host>(_ctx: *mut Context, room: u32) -> u64 {
            an_address(|| H::new_list(room))
        }
    }

    native! {
        /// The glue for `Host::repeated`: the word of the value that lies there, which is
        /// its block's address, or zero.
        pub(super) unsafe fn repeated_c<H: Host>(_ctx: *mut Context, times: i64, at: u64) -> u64 {
            // As in `let_go_c`: no body knows the values of such a host.
            if size_of::<H::Value>() != value::SIZE || align_of::<H::Value>() > value::PAYLOAD {
                return 0;
            }
            let place = at as usize as *mut u8;
            an_address(|| {
                // SAFETY: `at` is a place of the body's own with a value of the host's in
                // it, as in `let_go_c`. The body has handed it over until this returns, and
                // nobody else has a way to it: the host is left alone, and what it is given
                // here is gone when it returns.
                let list = unsafe { &mut *place.cast::<H::Value>() };
                if !H::repeated(list, times) {
                    return 0;
                }
                // SAFETY: a value of the host's lies there still, and one that is a list
                // has the address of its block in this word ([`mod@value`]).
                unsafe { place.add(value::PAYLOAD).cast::<u64>().read() }
            })
        }
    }

    /// What becomes of the first value, by what `which` and the others say (`Host::grows`).
    /// These are what [`builtin_c`] is given. It's a function of its own, so that every other
    /// request keeps the registers that this one would take.
    ///
    /// # Safety
    ///
    /// As for `builtin`. The first value's holder is this function's.
    #[inline(never)]
    unsafe fn grown<H: Host>(
        ctx: *mut Context,
        which: u32,
        tags: u32,
        (a, b, c): (u64, u64, u64),
    ) -> Gave {
        let mut given = [
            Given::of(tags, a),
            Given::of(tags >> 8, b),
            Given::of(tags >> 16, c),
        ];
        let n = (tags >> layout::BUILTIN_COUNT) as usize;
        if n == 0 {
            return Gave {
                what: layout::ANOTHER_WAY,
                word: 0,
            };
        }
        // SAFETY: as in `builtin_c`. The host is told of no frame.
        let host = unsafe { &mut *((*ctx).host as *mut H) };
        let came = catch_unwind(AssertUnwindSafe(|| {
            let first = given.as_mut_ptr().cast::<H::Value>();
            // SAFETY: what the caller says. They lie side by side, and the first one is apart
            // from those behind it. None is dropped here: what the first one holds goes to the
            // body.
            unsafe {
                let args = core::slice::from_raw_parts(first.add(1), n.min(given.len()) - 1);
                host.grows(which, &mut *first, args)
            }
        }));
        match came {
            Ok(true) => Gave {
                what: u64::from(given[0].tag),
                word: given[0].word,
            },
            Ok(false) => Gave {
                what: layout::ANOTHER_WAY,
                word: 0,
            },
            Err(payload) => {
                store_panic(payload);
                Gave {
                    what: layout::RAISED,
                    word: 0,
                }
            }
        }
    }

    /// A value as a body has it in two registers, laid out as one of the runtime's.
    #[repr(C)]
    struct Given {
        tag: u8,
        none: [u8; 7],
        word: u64,
    }

    impl Given {
        fn of(tag: u32, word: u64) -> Given {
            let (tag, none) = (tag as u8, [0; 7]);
            Given { tag, none, word }
        }
    }

    const _: () = {
        assert!(core::mem::offset_of!(Given, tag) == value::TAG);
        assert!(core::mem::offset_of!(Given, word) == value::PAYLOAD);
        assert!(size_of::<Given>() == value::SIZE);
    };

    native! {
        /// The glue for `Host::compares`.
        pub(super) unsafe fn compares_c<H: Host>(
            _ctx: *mut Context,
            how: u32,
            tag_x: u32,
            x: u64,
            tag_y: u32,
            y: u64,
        ) -> u32 {
            let mut said = layout::NO_ORDER;
            // As in `let_go_c`: no body knows the values of such a host.
            let is_laid_out = size_of::<H::Value>() == size_of::<Given>()
                && align_of::<H::Value>() <= align_of::<Given>();
            let (Some(how), true) = (Compare::of(how), is_laid_out) else {
                return said;
            };
            let (x, y) = (Given::of(tag_x, x), Given::of(tag_y, y));
            by_itself(|| {
                // SAFETY: the tag and the word of a value of the host's lie where such a
                // value has them, in a place as long as one and as well aligned (both asked
                // above). The body took the two out of a value that somebody holds for as
                // long as this runs. The host only looks: it is lent both, and neither is
                // dropped here.
                let (x, y) = unsafe {
                    let lent = |it: &Given| &*core::ptr::from_ref(it).cast::<H::Value>();
                    (lent(&x), lent(&y))
                };
                said = H::compares(how, x, y).map_or(layout::NO_ORDER, u32::from);
            });
            said
        }
    }

    native! {
        /// The glue for `Host::at_key`.
        pub(super) unsafe fn at_key_c<H: Host>(
            _ctx: *mut Context,
            how: u32,
            map: u64,
            key: u64,
        ) -> u64 {
            let mut lies = layout::NOT_BY_KEY;
            // As in `let_go_c`: no body knows the values of such a host.
            let (Some(how), true) = (ByKey::of(how), value::is_laid_out::<H::Value>()) else {
                return lies;
            };
            let map = Given::of(u32::from(value::MAP), map);
            let key = Given::of(u32::from(value::STR), key);
            by_itself(|| {
                // SAFETY: as in `compares_c`: a map and a text that somebody holds for as long
                // as this runs. The host is lent both, and neither is dropped here.
                let (map, key) = unsafe {
                    let lent = |it: &Given| &*core::ptr::from_ref(it).cast::<H::Value>();
                    (lent(&map), lent(&key))
                };
                lies = match H::at_key(how, map, key) {
                    Lies::At(at) => at as usize as u64,
                    Lies::Nowhere => layout::NO_KEY,
                    Lies::AnotherWay => layout::NOT_BY_KEY,
                };
            });
            lies
        }
    }

    native! {
        /// The glue for `Host::make_room`.
        pub(super) unsafe fn make_room_c<H: Host>(_ctx: *mut Context, list: u64) -> u64 {
            let list = Given::of(u32::from(value::LIST), list);
            an_address(|| {
                // As in `let_go_c`: no body knows the values of such a host.
                assert!(value::is_laid_out::<H::Value>(), "a value of another host's");
                // SAFETY: as in `compares_c`: a list that somebody holds for as long as this
                // runs. The host is lent it, and it is not dropped here.
                H::make_room(unsafe { &*core::ptr::from_ref(&list).cast::<H::Value>() })
            })
        }
    }

    native! {
        /// The glue for `Host::item_of`.
        pub(super) unsafe fn item_of_c<H: Host>(_ctx: *mut Context, list: u64, index: i64) -> Gave {
            let mut gave = Gave {
                what: layout::NO_ITEM,
                word: 0,
            };
            // As in `let_go_c`: no body knows the values of such a host.
            if !value::is_laid_out::<H::Value>() {
                return gave;
            }
            let list = Given::of(u32::from(value::LIST), list);
            by_itself(|| {
                // SAFETY: as in `compares_c`: a list that somebody holds for as long as this
                // runs. The host is lent it, and it is not dropped here.
                let list = unsafe { &*core::ptr::from_ref(&list).cast::<H::Value>() };
                if let Some((tag, word)) = H::item_of(list, index) {
                    gave = Gave {
                        what: u64::from(tag),
                        word,
                    };
                }
            });
            gave
        }
    }

    native! {
        /// The glue for `Host::new_flat`.
        pub(super) unsafe fn new_flat_c<H: Host>(
            _ctx: *mut Context,
            kind: u32,
            room: u32,
        ) -> u64 {
            an_address(|| H::new_flat(kind as u16 & block::KIND_BITS, room))
        }
    }

    native! {
        /// The glue for `Host::settles`.
        pub(super) unsafe fn settles_c<H: Host>(_ctx: *mut Context, list: u64) {
            // As in `let_go_c`: no body knows the values of such a host.
            if !value::is_laid_out::<H::Value>() {
                return;
            }
            let list = Given::of(u32::from(value::LIST), list);
            by_itself(|| {
                // SAFETY: as in `make_room_c`.
                H::settles(unsafe { &*core::ptr::from_ref(&list).cast::<H::Value>() });
            });
        }
    }

    native! {
        /// The glue for `Host::append`.
        pub(super) unsafe fn append_c<H: Host>(
            _ctx: *mut Context,
            list: u64,
            tag: u32,
            word: u64,
        ) {
            let (list, value) = (Given::of(u32::from(value::LIST), list), Given::of(tag, word));
            an_address(|| {
                // As in `let_go_c`: no body knows the values of such a host.
                assert!(value::is_laid_out::<H::Value>(), "a value of another host's");
                // SAFETY: as in `make_room_c` for the list. The value is a tag and a word of the
                // host's too, and the holder that the body had of it goes to the host here: the
                // body has it no longer.
                let (list, value) = unsafe {
                    let lent = &*core::ptr::from_ref(&list).cast::<H::Value>();
                    (lent, core::ptr::from_ref(&value).cast::<H::Value>().read())
                };
                H::append(list, value);
                0
            });
        }
    }

    native! {
        /// The glue for `Host::put_over`.
        pub(super) unsafe fn put_over_c<H: Host>(
            _ctx: *mut Context,
            list: u64,
            index: i64,
            tag: u32,
            word: u64,
        ) -> u64 {
            // As in `let_go_c`: no body knows the values of such a host.
            if !value::is_laid_out::<H::Value>() {
                return 0;
            }
            // Only a value that is given back is the body's still. A panic takes it along, and
            // the body doesn't touch it any more.
            let mut is_done = true;
            let (list, value) = (Given::of(u32::from(value::LIST), list), Given::of(tag, word));
            by_itself(|| {
                // SAFETY: as in `append_c`. Where the host gives the value back it's forgotten
                // here, and the body has the holder that it had.
                let (list, value) = unsafe {
                    let lent = &*core::ptr::from_ref(&list).cast::<H::Value>();
                    (lent, core::ptr::from_ref(&value).cast::<H::Value>().read())
                };
                match H::put_over(list, index, value) {
                    Ok(old) => drop(old),
                    Err(value) => {
                        core::mem::forget(value);
                        is_done = false;
                    }
                }
            });
            u64::from(is_done)
        }
    }

    native! {
        /// The glue for `Host::made_plain`.
        pub(super) unsafe fn made_plain_c<H: Host>(
            _ctx: *mut Context,
            list: u64,
            more: u32,
        ) -> u64 {
            let list = Given::of(u32::from(value::LIST), list);
            an_address(|| {
                // As in `let_go_c`: no body knows the values of such a host.
                assert!(value::is_laid_out::<H::Value>(), "a value of another host's");
                // SAFETY: as in `make_room_c`.
                H::made_plain(
                    unsafe { &*core::ptr::from_ref(&list).cast::<H::Value>() },
                    more,
                )
            })
        }
    }

    native! {
        /// The glue for `Host::new_function`.
        pub(super) unsafe fn new_function_c<H: Host>(
            ctx: *mut Context,
            which: u32,
            n: u32,
            at: u64,
        ) -> u64 {
            // As in `let_go_c`: no body knows the values of such a host.
            if !value::is_laid_out::<H::Value>() {
                return 0;
            }
            // SAFETY: as in `asked`. The host is told of no frame.
            let host = unsafe { &mut *((*ctx).host as *mut H) };
            an_address(|| {
                // SAFETY: `at` is the first of `n` places of the body's own, two words each,
                // which it wrote for this and nobody writes to while this runs. What it says in
                // them is what `LaidDown::lent` asks for.
                let row = unsafe { LaidDown::lent(at as usize as *const [u64; 2], n as usize) };
                match host.new_function(which, row) {
                    // Its holder is the body from here on.
                    Some(made) => value::taken_apart(&core::mem::ManuallyDrop::new(made)).1,
                    None => 0,
                }
            })
        }
    }

    native! {
        /// The glue for `Host::builtin`. A panic is an error, and is resumed where the body has
        /// returned.
        pub(super) unsafe fn builtin_c<H: Host>(
            ctx: *mut Context,
            which: u32,
            tags: u32,
            a: u64,
            b: u64,
            c: u64,
        ) -> Gave {
            // As in `let_go_c`: no body knows the values of such a host.
            if !value::is_laid_out::<H::Value>() {
                return Gave { what: layout::ANOTHER_WAY, word: 0 };
            }
            if which & layout::BUILTIN_GROWS == layout::BUILTIN_GROWS {
                // SAFETY: what the caller says. The first value is handed over.
                return unsafe { grown::<H>(ctx, which, tags, (a, b, c)) };
            }
            let given = [Given::of(tags, a), Given::of(tags >> 8, b), Given::of(tags >> 16, c)];
            let n = (tags >> layout::BUILTIN_COUNT) as usize;
            // SAFETY: as in `asked`. The host is told of no frame.
            let host = unsafe { &mut *((*ctx).host as *mut H) };
            let came = catch_unwind(AssertUnwindSafe(|| {
                // SAFETY: as in `compares_c`, side by side in an array: each of the first `n` is
                // a value of the host's that somebody holds for as long as this runs, and they
                // are no more than there are places. The host is lent them, and none is dropped
                // here.
                let args = unsafe {
                    core::slice::from_raw_parts(given.as_ptr().cast::<H::Value>(), n.min(given.len()))
                };
                match host.builtin(which, args) {
                    Came::Back(value) => {
                        // What it holds goes to the body.
                        let value = core::mem::ManuallyDrop::new(value);
                        let (tag, word) = value::taken_apart::<H::Value>(&value);
                        Gave { what: u64::from(tag), word }
                    }
                    Came::Raised => Gave { what: layout::RAISED, word: 0 },
                    Came::AnotherWay => Gave { what: layout::ANOTHER_WAY, word: 0 },
                }
            }));
            came.unwrap_or_else(|payload| {
                store_panic(payload);
                Gave { what: layout::RAISED, word: 0 }
            })
        }
    }

    native! {
        /// `let_go`: each value is taken out of its place, which has null then, and
        /// dropped.
        pub(super) unsafe fn let_go_c<H: Host>(_ctx: *mut Context, n: u32, at: u64) {
            // A host whose values are laid out otherwise has no body that knows
            // them ([`value::agrees`]).
            if size_of::<H::Value>() != value::SIZE || align_of::<H::Value>() > value::PAYLOAD {
                return;
            }
            for n in 0..n as usize {
                let place = (at as usize as *mut u8).wrapping_add(n * value::SIZE);
                // SAFETY: `at` is the first of so many places that are the body's
                // own, each with a value of the host's: what native code writes is
                // one, since the runtime was held to its layout before it let a body
                // run. The value is read out, and null written to the byte that says
                // what lies there, so it is there once.
                let held = unsafe {
                    if place.add(value::TAG).read() < value::OWNS {
                        continue;
                    }
                    let held = place.cast::<H::Value>().read();
                    place.add(value::TAG).write(value::NULL);
                    held
                };
                by_itself(|| drop(held));
            }
        }
    }

    /// What `ask` gives with the host standing in the call in place the context
    /// names ([`Host::step_in`]): `run` or `again`, asked for through the
    /// body's own table, as the body asks for them. Where there is no such
    /// call it is [`Stop::Defect`] at `pc`, and nothing is asked.
    ///
    /// # Safety
    ///
    /// `ctx` is what a body gives a helper ([`super::Code::enter`]).
    unsafe fn within<H: Host>(
        ctx: *mut Context,
        pc: u32,
        ask: impl FnOnce(&super::Helpers) -> u64,
    ) -> u64 {
        // SAFETY: the caller's word. The host and the context are borrowed for
        // the length of each question alone: `ask` begins after the first and
        // ends before the second.
        if !unsafe { asked::<H, _>(ctx, false, |host, cx| host.step_in(cx, pc)) } {
            return Stop::Defect(pc).bits();
        }
        // SAFETY: the table is the one `Code::enter` made for this call of the
        // body, on its own stack.
        let given = ask(unsafe { &*(*ctx).helpers });
        // SAFETY: as above.
        unsafe { asked::<H, _>(ctx, (), |host, cx| host.step_out(cx)) };
        given
    }

    native! {
        /// The glue for `run` in a call in place ([`within`]).
        pub(super) unsafe fn host_run_in_c<H: Host>(ctx: *mut Context, from: u32, to: u32) -> u64 {
            // SAFETY: the context is a body's, and so is the helper asked for.
            unsafe { within::<H>(ctx, from, |it| (it.run)(ctx, from, to)) }
        }
    }

    native! {
        /// The glue for `again` in a call in place ([`within`]).
        pub(super) unsafe fn host_again_in_c<H: Host>(ctx: *mut Context, pc: u32) -> u64 {
            // SAFETY: as in `host_run_in_c`.
            unsafe { within::<H>(ctx, pc, |it| (it.again)(ctx, pc)) }
        }
    }
}

/// What a system's part has that maps no file's code: [`Mapped::room_for`] is refused, and
/// nothing else of this is ever asked.
#[cfg(not(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
)))]
macro_rules! maps_no_file {
    () => {
        pub(super) fn read_at(
            _file: &std::fs::File,
            _at: u64,
            _len: usize,
        ) -> std::io::Result<Vec<u8>> {
            Err(std::io::ErrorKind::Unsupported.into())
        }

        impl Inner {
            pub(super) fn room_for(
                _file: &std::fs::File,
                _offset: u64,
                _len: usize,
            ) -> Result<(Inner, usize), MapError> {
                Err(MapError::Unsupported)
            }

            pub(super) fn maps(
                &self,
                _file: &std::fs::File,
                _offset: u64,
                _at: usize,
                _len: usize,
            ) -> Result<(), MapError> {
                Err(MapError::Unsupported)
            }

            pub(super) fn takes_back(&self, _at: usize, _len: usize) {}
        }
    };
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod sys {
    //! Linux on x86-64 and aarch64: `mmap`, the comparison, the call,
    //! `munmap` and the sealed memory file.

    // Native code is compiled against the 64-bit layout of the context
    // and the helpers. x86-64 and aarch64 also have targets with 32-bit
    // pointers (`x86_64-unknown-linux-gnux32`, `aarch64-unknown-linux-gnu_ilp32`):
    // the loader is not built for them.
    const _: () = assert!(core::mem::size_of::<usize>() == 8);

    use super::MapError;
    use super::{resumed, BodyFn, EntryFn, Gave};
    use crate::Context;
    use std::io::Write;
    use std::os::unix::io::{AsRawFd, FromRawFd};

    /// The seals a memory file holds before [`sealed`] gives it out: no
    /// write and no writable shared mapping, no change of its length
    /// either way, and no change of its seals.
    pub(super) const SEALS: libc::c_int =
        libc::F_SEAL_SEAL | libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_WRITE;

    /// The memory file's name. It names no file anywhere: it is what
    /// `/proc/<pid>/maps` shows beside the mapping.
    const NAME: &core::ffi::CStr = c"cig-native";

    /// [`super::sealed`].
    pub(super) fn sealed(bytes: &[u8]) -> Result<std::fs::File, MapError> {
        sealed_as(bytes, libc::MFD_NOEXEC_SEAL, SEALS)
    }

    /// [`super::sealed`], with what it asks for as arguments: `first`
    /// is the flag asked for beside the two every memory file here is
    /// made with, and left out when the kernel answers `EINVAL`; `add`
    /// is the seals added. Whatever is asked, a file is given out only
    /// when it holds all of [`SEALS`]. The tests call it with a flag no
    /// kernel knows and with a seal too few; nothing else calls it but
    /// [`sealed`].
    pub(super) fn sealed_as(
        bytes: &[u8],
        first: libc::c_uint,
        add: libc::c_int,
    ) -> Result<std::fs::File, MapError> {
        let refused = || MapError::Refused(std::io::Error::last_os_error());
        let flags = libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING;
        // SAFETY: a foreign call that reads `NAME`, a C string that
        // lives as long as the program, and takes flags by value. It
        // touches no memory of this process, and returns a new
        // descriptor or -1, tested before it is used.
        let mut fd = unsafe { libc::memfd_create(NAME.as_ptr(), flags | first) };
        if fd == -1 {
            let e = std::io::Error::last_os_error();
            // A kernel that does not know a flag says `EINVAL`. Any
            // other answer is a refusal, and stands.
            if e.raw_os_error() != Some(libc::EINVAL) {
                return Err(MapError::Refused(e));
            }
            // SAFETY: as the call above, without `first`.
            fd = unsafe { libc::memfd_create(NAME.as_ptr(), flags) };
            if fd == -1 {
                return Err(refused());
            }
        }
        // SAFETY: `fd` is the descriptor `memfd_create` just returned,
        // tested not to be -1, and nothing else owns it or knows its
        // number: from here `file` does, and closes it.
        let mut file = unsafe { std::fs::File::from_raw_fd(fd) };
        // Before the seals: once sealed, the file takes no write.
        file.write_all(bytes).map_err(MapError::Refused)?;
        // SAFETY: a foreign call on a descriptor `file` owns and keeps
        // open for the length of the call, with two integers. It
        // changes the file's seals and no memory.
        if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_ADD_SEALS, add) } == -1 {
            return Err(refused());
        }
        // SAFETY: as the call above; `F_GET_SEALS` takes no argument
        // and changes nothing.
        let held = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GET_SEALS) };
        if held == -1 {
            return Err(refused());
        }
        // The file leaves here only with every seal read back from it.
        if held & SEALS != SEALS {
            return Err(MapError::Refused(std::io::Error::other(
                "the memory file does not hold its seals",
            )));
        }
        Ok(file)
    }

    /// A mapping: `len` bytes at `ptr`, read and execute, until it is
    /// dropped.
    pub(super) struct Inner {
        ptr: *mut libc::c_void,
        len: usize,
    }

    /// `len` bytes of `file` from `at` on.
    pub(super) fn read_at(file: &std::fs::File, at: u64, len: usize) -> std::io::Result<Vec<u8>> {
        let mut bytes = vec![0; len];
        std::os::unix::fs::FileExt::read_exact_at(file, &mut bytes, at)?;
        Ok(bytes)
    }

    /// Whether `len` bytes from `offset` on lie inside of `file` and can be mapped: where
    /// they start, and how long a page is.
    fn lies_in(
        file: &std::fs::File,
        offset: u64,
        len: usize,
    ) -> Result<(libc::off_t, u64), MapError> {
        if len == 0 {
            return Err(MapError::Empty);
        }
        // SAFETY: `sysconf` only reads a constant of the system.
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        // A system that does not say is taken at the smallest page
        // there is: `mmap` itself refuses an offset its real page
        // size does not divide.
        let page = u64::try_from(page).ok().filter(|p| *p > 0).unwrap_or(4096);
        if offset % page != 0 {
            return Err(MapError::NotPageAligned { offset, page });
        }
        let file_len = file.metadata().map_err(MapError::Refused)?.len();
        let past = || MapError::PastEnd {
            offset,
            len: len as u64,
            file_len,
        };
        match offset.checked_add(len as u64) {
            Some(end) if end <= file_len => {}
            _ => return Err(past()),
        }
        let start = libc::off_t::try_from(offset).map_err(|_| past())?;
        Ok((start, page))
    }

    impl Inner {
        pub(super) fn map(
            file: &std::fs::File,
            offset: u64,
            len: usize,
        ) -> Result<Inner, MapError> {
            let (start, _) = lies_in(file, offset, len)?;
            // SAFETY: a new mapping at an address the system picks
            // (`addr` null), of `len` (not zero) bytes of an open file
            // from an offset inside it; read and execute, never
            // writable; private. The descriptor is `file`'s, open for
            // the length of the call, and the mapping does not need it
            // afterwards. Failure is `MAP_FAILED`, tested before the
            // pointer is used.
            let ptr = unsafe {
                libc::mmap(
                    core::ptr::null_mut(),
                    len,
                    libc::PROT_READ | libc::PROT_EXEC,
                    libc::MAP_PRIVATE,
                    file.as_raw_fd(),
                    start,
                )
            };
            if ptr == libc::MAP_FAILED {
                return Err(MapError::Refused(std::io::Error::last_os_error()));
            }
            Ok(Inner { ptr, len })
        }

        pub(super) fn len(&self) -> usize {
            self.len
        }

        /// Addresses for `len` bytes with nothing behind them, for code that lies in
        /// `file` from `offset` on; and how long a page is.
        pub(super) fn room_for(
            file: &std::fs::File,
            offset: u64,
            len: usize,
        ) -> Result<(Inner, usize), MapError> {
            let (_, page) = lies_in(file, offset, len)?;
            // SAFETY: a new mapping at an address the system picks (`addr` null), of
            // `len` (not zero) bytes of no file, which nobody can read, write or run.
            // Failure is `MAP_FAILED`, tested before the pointer is used.
            let ptr = unsafe {
                libc::mmap(
                    core::ptr::null_mut(),
                    len,
                    libc::PROT_NONE,
                    libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE,
                    -1,
                    0,
                )
            };
            if ptr == libc::MAP_FAILED {
                return Err(MapError::Refused(std::io::Error::last_os_error()));
            }
            Ok((Inner { ptr, len }, page as usize))
        }

        /// Map `len` bytes of `file` from `offset` on, read and execute, over the addresses
        /// from `at` on that [`Inner::room_for`] set aside.
        pub(super) fn maps(
            &self,
            file: &std::fs::File,
            offset: u64,
            at: usize,
            len: usize,
        ) -> Result<(), MapError> {
            let (start, page) = lies_in(file, offset, len)?;
            self.has(at, len, page)?;
            // SAFETY: `at..at + len` are addresses of `self` (tested above), whole pages up
            // to its end, so what is replaced is this mapping's own. Nothing refers to
            // what was there: a body can't be entered and an address isn't given out
            // before its pieces are here. The new pages are a view of an open file from an
            // offset inside of it, read and execute, never writable, private.
            let ptr = unsafe {
                libc::mmap(
                    self.ptr.cast::<u8>().add(at).cast(),
                    len,
                    libc::PROT_READ | libc::PROT_EXEC,
                    libc::MAP_PRIVATE | libc::MAP_FIXED,
                    file.as_raw_fd(),
                    start,
                )
            };
            match ptr == libc::MAP_FAILED {
                true => Err(MapError::Refused(std::io::Error::last_os_error())),
                false => Ok(()),
            }
        }

        /// What [`Inner::maps`] put there goes again: the addresses stay, with nothing
        /// behind them.
        pub(super) fn takes_back(&self, at: usize, len: usize) {
            if self.has(at, len, 1).is_err() {
                return;
            }
            // SAFETY: as in `maps`, and nobody was told of what is there. A failure leaves
            // it mapped, with nobody told.
            unsafe {
                libc::mmap(
                    self.ptr.cast::<u8>().add(at).cast(),
                    len,
                    libc::PROT_NONE,
                    libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE | libc::MAP_FIXED,
                    -1,
                    0,
                );
            }
        }

        /// `at` begins a page, and the `len` bytes from there on lie in the mapping: whole
        /// pages, or up to its end.
        fn has(&self, at: usize, len: usize, page: u64) -> Result<(), MapError> {
            let page = page as usize;
            let to = at.checked_add(len).filter(|to| *to <= self.len);
            match to.is_some_and(|to| to % page == 0 || to == self.len) && at % page == 0 {
                true => Ok(()),
                false => Err(MapError::Mismatch("a piece of the code is no whole page")),
            }
        }

        /// The mapping holds exactly `bytes` from the byte `at` on, up to its end or for as
        /// many as they are.
        ///
        /// # Safety
        ///
        /// Those pages can be read, and the file is not written or shortened under the
        /// mapping while this runs.
        pub(super) unsafe fn holds(&self, at: usize, bytes: &[u8]) -> bool {
            if at.checked_add(bytes.len()).is_none_or(|to| to > self.len) {
                return false;
            }
            // SAFETY: `ptr` is the start of `len` mapped bytes, alive as long as `self`,
            // and these lie among them; the caller vouched that they can be read and do
            // not change while they are read.
            let mapped =
                unsafe { core::slice::from_raw_parts(self.ptr.cast::<u8>().add(at), bytes.len()) };
            super::same(mapped, bytes)
        }

        /// Call the function at `offset`.
        ///
        /// # Safety
        ///
        /// `offset` is inside the mapping and is the first instruction
        /// of a function of the entry convention that reads
        /// `args.len()` argument slots, as [`super::Mapped::arm`]'s
        /// caller vouched; and the file has not changed under the
        /// mapping.
        pub(super) unsafe fn call(
            &self,
            offset: u32,
            ctx: &mut Context,
            args: &[u64],
        ) -> (u32, u64) {
            let mut result = 0u64;
            // SAFETY: `offset` is inside the mapping, so the address
            // is; a function pointer is an address, and the caller
            // vouched that a function of this signature starts there.
            let entry: EntryFn = unsafe {
                core::mem::transmute::<*mut u8, EntryFn>(self.ptr.cast::<u8>().add(offset as usize))
            };
            // SAFETY: the entry convention's own terms. `ctx` is one
            // context, exclusively borrowed for the call; `args` points
            // to as many slots as the function reads (when it reads
            // none, the pointer is not used); `result` is one slot.
            let status = unsafe { entry(ctx, args.as_ptr(), &mut result) };
            (status, result)
        }

        /// The address `offset` bytes into the code. Nothing is read there.
        pub(super) fn address(&self, offset: u32) -> *const u8 {
            self.ptr
                .cast::<u8>()
                .wrapping_add(offset as usize)
                .cast_const()
        }

        /// Enter the body at `offset` at resume index `at`.
        ///
        /// # Safety
        ///
        /// `offset` is inside the mapping and is the first instruction
        /// of a body of signature `BodyFn`, as [`super::Mapped::arm`]'s
        /// caller vouched; `ctx` is borrowed exclusively for the call
        /// and has `helpers` and `host` set; and the file has not
        /// changed under the mapping.
        pub(super) unsafe fn enter_at(&self, offset: u32, ctx: &mut Context, at: u32) -> Gave {
            // SAFETY: `offset` is inside the mapping, and a function
            // of the body signature starts there, as above.
            let body: BodyFn = unsafe {
                core::mem::transmute::<*mut u8, BodyFn>(self.ptr.cast::<u8>().add(offset as usize))
            };
            // SAFETY: the body signature's own terms.
            unsafe { resumed(body, ctx, at) }
        }
    }

    impl Drop for Inner {
        fn drop(&mut self) {
            // SAFETY: `ptr` and `len` are one mapping `mmap` made, owned
            // by `self` alone, and nothing borrows from it: no reference
            // into it outlives the call that made one. A failure leaves
            // the mapping in place, which harms nothing.
            unsafe {
                libc::munmap(self.ptr, self.len);
            }
        }
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
mod sys {
    //! Windows on x86-64: code that lies in no file, in a section of the
    //! page file (`docs/research/loaders.md`, section 7, step 2). A
    //! file's code is not mapped here yet (step 1): `map` is
    //! `Unsupported`, and so is `sealed`, since there is no file to
    //! give.
    //!
    //! What holds: no view is ever both writable and executable; the
    //! pages are written through a view that is gone before a view that
    //! can be run exists; and once that view exists the section has no
    //! handle and no name, so nothing can ask for another view of it. A
    //! handle with less access would not do: one with read and execute
    //! access gives, duplicated, one that writes (measured, the probe's
    //! `win-section-more-access`).

    const _: () = assert!(core::mem::size_of::<usize>() == 8);

    use super::{refused_at, resumed, BodyFn, Gave, MapError};
    use crate::Context;
    use core::cell::Cell;
    use core::ffi::c_void;
    use core::ptr::null;

    maps_no_file!();

    type Handle = *mut c_void;

    /// `MEMORY_BASIC_INFORMATION` of a 64-bit process. Every field is
    /// there for its place, read or not.
    #[allow(dead_code)]
    #[repr(C)]
    struct MemoryBasicInformation {
        base_address: *mut c_void,
        allocation_base: *mut c_void,
        allocation_protect: u32,
        partition_id: u16,
        region_size: usize,
        state: u32,
        protect: u32,
        kind: u32,
    }

    // kernel32's own, as the system's headers have them for a 64-bit
    // process.
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateFileMappingW(
            file: Handle,
            security: *const c_void,
            protect: u32,
            size_high: u32,
            size_low: u32,
            name: *const u16,
        ) -> Handle;
        fn MapViewOfFile(
            mapping: Handle,
            access: u32,
            offset_high: u32,
            offset_low: u32,
            bytes: usize,
        ) -> *mut c_void;
        fn UnmapViewOfFile(base: *const c_void) -> i32;
        fn VirtualQuery(
            address: *const c_void,
            info: *mut MemoryBasicInformation,
            len: usize,
        ) -> usize;
        #[cfg(test)]
        fn VirtualProtect(address: *mut c_void, size: usize, protect: u32, old: *mut u32) -> i32;
        fn GetCurrentProcess() -> Handle;
        fn CloseHandle(handle: Handle) -> i32;
        fn FlushInstructionCache(process: Handle, base: *const c_void, size: usize) -> i32;
        fn GetProcessMitigationPolicy(
            process: Handle,
            policy: i32,
            buffer: *mut c_void,
            len: usize,
        ) -> i32;
        fn RtlAddFunctionTable(table: *const c_void, count: u32, base: u64) -> u8;
        fn RtlDeleteFunctionTable(table: *const c_void) -> u8;
    }

    const INVALID_HANDLE_VALUE: Handle = usize::MAX as Handle;
    #[cfg(test)]
    const PAGE_READWRITE: u32 = 0x04;
    const PAGE_EXECUTE_READ: u32 = 0x20;
    const PAGE_EXECUTE_READWRITE: u32 = 0x40;
    const FILE_MAP_WRITE: u32 = 0x02;
    const FILE_MAP_READ: u32 = 0x04;
    const FILE_MAP_EXECUTE: u32 = 0x20;
    const MEM_MAPPED: u32 = 0x4_0000;
    /// `ProcessDynamicCodePolicy`, and the bit of its one word that is
    /// `ProhibitDynamicCode`.
    const PROCESS_DYNAMIC_CODE_POLICY: i32 = 2;
    const PROHIBIT_DYNAMIC_CODE: u32 = 1;
    /// `ERROR_DYNAMIC_CODE_BLOCKED`: what the system answers a view that
    /// can be run where the process prohibits dynamic code.
    const ERROR_DYNAMIC_CODE_BLOCKED: i32 = 1655;

    /// How long the unwind record is that follows the code in the
    /// section: a `RUNTIME_FUNCTION` of 12 bytes and an `UNWIND_INFO` of
    /// 8.
    const RECORD_LEN: usize = 20;

    /// The record the system is told the code's frames by: one
    /// `RUNTIME_FUNCTION` for all `code_len` bytes of the code, and the
    /// one `UNWIND_INFO` that says a function begins `push rbp; mov rbp,
    /// rsp`, which every function of cig's that has a frame does. It
    /// lies `at` bytes from the view's start, and every place in it is
    /// counted from there.
    fn record(code_len: u32, at: u32) -> [u8; RECORD_LEN] {
        let mut record = [0u8; RECORD_LEN];
        // RUNTIME_FUNCTION: the function begins at 0, ends at
        // `code_len`, and its unwind information follows these twelve
        // bytes.
        record[4..8].copy_from_slice(&code_len.to_le_bytes());
        record[8..12].copy_from_slice(&(at + 12).to_le_bytes());
        // UNWIND_INFO: version 1, no flags; a prolog of 4 bytes; two
        // codes; the frame register is rbp (5), at offset 0. The codes,
        // the later first: at offset 4, UWOP_SET_FPREG (3); at offset 1,
        // UWOP_PUSH_NONVOL (0) of rbp (5).
        record[12..20].copy_from_slice(&[0x01, 0x04, 0x02, 0x05, 0x04, 0x03, 0x01, 0x50]);
        record
    }

    /// This process.
    fn this_process() -> Handle {
        // SAFETY: a call that gives a constant.
        unsafe { GetCurrentProcess() }
    }

    /// Whether this process prohibits dynamic code (Arbitrary Code
    /// Guard). A system that does not answer is taken not to: the calls
    /// that follow are refused where it does.
    fn prohibits_dynamic_code() -> bool {
        let mut policy = 0u32;
        // SAFETY: a pointer to a local of the four bytes given.
        let read = unsafe {
            GetProcessMitigationPolicy(
                this_process(),
                PROCESS_DYNAMIC_CODE_POLICY,
                (&mut policy as *mut u32).cast(),
                4,
            )
        };
        read != 0 && policy & PROHIBIT_DYNAMIC_CODE != 0
    }

    /// There is no file to seal: the section of [`Inner::of_bytes`] has
    /// none.
    pub(super) fn sealed(_bytes: &[u8]) -> Result<std::fs::File, MapError> {
        Err(MapError::Unsupported)
    }

    /// A view of a section, read and execute, until it is dropped: the
    /// code's `len` bytes at `at`, and the unwind record after them.
    pub(super) struct Inner {
        at: *mut c_void,
        len: usize,
        /// How far from `at` the record lies.
        record_at: usize,
        /// Whether the system was told of the record.
        told: Cell<bool>,
    }

    impl Inner {
        /// [`super::Mapped::of_bytes`].
        pub(super) fn of_bytes(bytes: &[u8]) -> Result<Inner, MapError> {
            if bytes.is_empty() {
                return Err(MapError::Empty);
            }
            // The record's places are 32 bits, counted from the view's
            // start.
            let record_at = bytes.len().div_ceil(16) * 16;
            let whole = record_at + RECORD_LEN;
            let (Ok(code_len), Ok(record_from), Ok(size)) = (
                u32::try_from(bytes.len()),
                u32::try_from(record_at),
                u32::try_from(whole),
            ) else {
                return Err(MapError::Mismatch(
                    "the code is longer than a section holds",
                ));
            };

            // Asked first, and named: under Arbitrary Code Guard the
            // system refuses the view that can be run, whatever was done
            // before it (measured: the probe's `win-acg-section-call`).
            if prohibits_dynamic_code() {
                return Err(refused_at(
                    "the process prohibits dynamic code (Arbitrary Code Guard)",
                    std::io::Error::from_raw_os_error(ERROR_DYNAMIC_CODE_BLOCKED),
                ));
            }

            // SAFETY: no file and no name; numbers. A null answer is
            // tested before the handle is used.
            let section = unsafe {
                CreateFileMappingW(
                    INVALID_HANDLE_VALUE,
                    null(),
                    PAGE_EXECUTE_READWRITE,
                    0,
                    size,
                    null(),
                )
            };
            if section.is_null() {
                return Err(refused_at(
                    "CreateFileMappingW",
                    std::io::Error::last_os_error(),
                ));
            }
            // From here the handle is closed on every way out.
            let closed = |error: MapError| {
                // SAFETY: the handle made above, which nothing else
                // holds.
                unsafe { CloseHandle(section) };
                error
            };

            // The pages are written through a view that cannot be run,
            // and that view is gone before any other exists.
            // SAFETY: the section made above, whole.
            let writable = unsafe { MapViewOfFile(section, FILE_MAP_WRITE, 0, 0, whole) };
            if writable.is_null() {
                return Err(closed(refused_at(
                    "MapViewOfFile(FILE_MAP_WRITE)",
                    std::io::Error::last_os_error(),
                )));
            }
            // SAFETY: `writable` is `whole` bytes this process just
            // mapped read and write; the code and the record fit in them
            // and overlap neither each other nor their sources.
            let unmapped = unsafe {
                core::ptr::copy_nonoverlapping(bytes.as_ptr(), writable.cast::<u8>(), bytes.len());
                core::ptr::copy_nonoverlapping(
                    record(code_len, record_from).as_ptr(),
                    writable.cast::<u8>().add(record_at),
                    RECORD_LEN,
                );
                UnmapViewOfFile(writable)
            };
            if unmapped == 0 {
                return Err(closed(refused_at(
                    "UnmapViewOfFile",
                    std::io::Error::last_os_error(),
                )));
            }

            // SAFETY: the same section, whole, read and execute.
            let at =
                unsafe { MapViewOfFile(section, FILE_MAP_READ | FILE_MAP_EXECUTE, 0, 0, whole) };
            if at.is_null() {
                return Err(closed(refused_at(
                    "MapViewOfFile(FILE_MAP_READ | FILE_MAP_EXECUTE)",
                    std::io::Error::last_os_error(),
                )));
            }
            // The view is `inner`'s from here: dropped, it is unmapped.
            let inner = Inner {
                at,
                len: bytes.len(),
                record_at,
                told: Cell::new(false),
            };
            // The one handle goes. The view keeps the section; with no
            // handle and no name there is no way left to a second view.
            // SAFETY: the handle made above, which nothing else holds.
            if unsafe { CloseHandle(section) } == 0 {
                return Err(refused_at("CloseHandle", std::io::Error::last_os_error()));
            }

            // What the system says of the view, read back before it is
            // given out.
            // SAFETY: every bit pattern is a value of the structure.
            let mut info: MemoryBasicInformation = unsafe { core::mem::zeroed() };
            let size = core::mem::size_of::<MemoryBasicInformation>();
            // SAFETY: `info` is a local of the size given.
            if unsafe { VirtualQuery(at, &mut info, size) } == 0 {
                return Err(refused_at("VirtualQuery", std::io::Error::last_os_error()));
            }
            if info.protect != PAGE_EXECUTE_READ || info.kind != MEM_MAPPED {
                return Err(MapError::Refused(std::io::Error::other(
                    "the view does not read back as a mapped view that is read and execute",
                )));
            }
            // SAFETY: the view mapped above.
            if unsafe { FlushInstructionCache(this_process(), at, whole) } == 0 {
                return Err(refused_at(
                    "FlushInstructionCache",
                    std::io::Error::last_os_error(),
                ));
            }
            Ok(inner)
        }

        /// A file's code is not mapped on Windows yet.
        pub(super) fn map(
            _file: &std::fs::File,
            _offset: u64,
            _len: usize,
        ) -> Result<Inner, MapError> {
            Err(MapError::Unsupported)
        }

        pub(super) fn len(&self) -> usize {
            self.len
        }

        /// Tell the system of the unwind record, once: a walk of the
        /// stack then goes through a frame of the code as through any
        /// other. [`super::Mapped::arm`] asks for it when the code has
        /// compared equal.
        pub(super) fn tell(&self) -> Result<(), MapError> {
            if self.told.get() {
                return Ok(());
            }
            // SAFETY: the record lies in the view, which stays mapped
            // until `self` is dropped, and the system is told to forget
            // it before that; it says one function, inside the view.
            let told = unsafe {
                RtlAddFunctionTable(
                    self.at.cast::<u8>().add(self.record_at).cast(),
                    1,
                    self.at as u64,
                )
            };
            if told == 0 {
                return Err(MapError::Refused(std::io::Error::other(
                    "RtlAddFunctionTable did not take the code's unwind record",
                )));
            }
            self.told.set(true);
            Ok(())
        }

        /// The mapping holds exactly `bytes` from the byte `from` on, up to its end or for
        /// as many as they are.
        ///
        /// # Safety
        ///
        /// Nothing: the view cannot change. It is `unsafe` as the other
        /// systems' is, whose file can.
        pub(super) unsafe fn holds(&self, from: usize, bytes: &[u8]) -> bool {
            // SAFETY: `at` is the start of at least `len` mapped,
            // readable bytes, alive as long as `self`.
            let mapped = unsafe { core::slice::from_raw_parts(self.at.cast::<u8>(), self.len) };
            let these = from
                .checked_add(bytes.len())
                .and_then(|to| mapped.get(from..to));
            these.is_some_and(|these| super::same(these, bytes))
        }

        /// Call the function at `offset`.
        ///
        /// # Safety
        ///
        /// `offset` is inside the code and is the first instruction of
        /// a function of the entry convention that reads `args.len()`
        /// argument slots, as [`super::Mapped::arm`]'s caller vouched.
        pub(super) unsafe fn call(
            &self,
            offset: u32,
            ctx: &mut Context,
            args: &[u64],
        ) -> (u32, u64) {
            // SAFETY: the caller's word, and `offset` is inside the
            // view.
            unsafe { super::call_at(self.at.cast::<u8>().add(offset as usize), ctx, args) }
        }

        /// The address `offset` bytes into the code. Nothing is read there.
        pub(super) fn address(&self, offset: u32) -> *const u8 {
            self.at
                .cast::<u8>()
                .wrapping_add(offset as usize)
                .cast_const()
        }

        /// Enter the body at `offset` at resume index `at`.
        ///
        /// # Safety
        ///
        /// `offset` is inside the code and is the first instruction of
        /// a body of signature `BodyFn`, as [`super::Mapped::arm`]'s
        /// caller vouched; `ctx` is borrowed exclusively for the call
        /// and has `helpers` and `host` set.
        pub(super) unsafe fn enter_at(&self, offset: u32, ctx: &mut Context, at: u32) -> Gave {
            // SAFETY: `offset` is inside the view, and a function of the
            // body signature starts there, as above.
            let body: BodyFn = unsafe {
                core::mem::transmute::<*mut u8, BodyFn>(self.at.cast::<u8>().add(offset as usize))
            };
            // SAFETY: the body signature's own terms.
            unsafe { resumed(body, ctx, at) }
        }

        /// What the system let be done to the view that it has to
        /// refuse: each protection that can be written which
        /// `VirtualProtect` gave it. Empty when it refused both.
        #[cfg(test)]
        pub(super) fn changed(&self) -> Vec<&'static str> {
            let mut done = Vec::new();
            for (protect, name) in [
                (PAGE_READWRITE, "PAGE_READWRITE"),
                (PAGE_EXECUTE_READWRITE, "PAGE_EXECUTE_READWRITE"),
            ] {
                let mut old = 0u32;
                // SAFETY: the view's code, whole; `old` is a local the
                // call writes. Where the system does change it, nothing
                // writes through it.
                if unsafe { VirtualProtect(self.at, self.len, protect, &mut old) } != 0 {
                    done.push(name);
                }
            }
            done
        }
    }

    impl Drop for Inner {
        fn drop(&mut self) {
            // SAFETY: the record the system was told of lies in this
            // view, and the view is this value's own; nothing points
            // into it any more. A failure leaves it in place, which
            // harms nothing.
            unsafe {
                if self.told.get() {
                    RtlDeleteFunctionTable(self.at.cast::<u8>().add(self.record_at).cast());
                }
                UnmapViewOfFile(self.at);
            }
        }
    }
}

#[cfg(all(
    target_os = "macos",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod sys {
    //! macOS on x86-64 and aarch64: code that lies in no file, in
    //! anonymous memory (`docs/research/loaders.md`, section 7, step 4).
    //! A file's code is not mapped here yet (step 5): `map` is
    //! `Unsupported`, and so is `sealed`, since there is no file to
    //! give.
    //!
    //! What holds: the memory is never both writable and executable; it
    //! is written while it cannot be run, made read and execute with
    //! one `mprotect`, and then its maximum protection is lowered to
    //! read and execute, which the system only ever lowers; both are
    //! read back before the mapping is given out. Unlike Linux's it is
    //! anonymous memory, and it was changed with `mprotect`, once.

    const _: () = assert!(core::mem::size_of::<usize>() == 8);

    use super::{refused_at, resumed, BodyFn, Gave, MapError};
    use crate::Context;
    use core::ffi::c_void;

    maps_no_file!();

    // The C library's and the kernel's own, as their headers have them
    // for a 64-bit process.
    unsafe extern "C" {
        fn mmap(
            addr: *mut c_void,
            len: usize,
            prot: i32,
            flags: i32,
            fd: i32,
            offset: i64,
        ) -> *mut c_void;
        fn mprotect(addr: *mut c_void, len: usize, prot: i32) -> i32;
        fn munmap(addr: *mut c_void, len: usize) -> i32;
        fn sys_icache_invalidate(start: *mut c_void, len: usize);
        fn vm_protect(
            task: u32,
            address: usize,
            size: usize,
            set_maximum: u32,
            new_protection: i32,
        ) -> i32;
        fn mach_vm_region(
            task: u32,
            address: *mut u64,
            size: *mut u64,
            flavor: i32,
            info: *mut i32,
            count: *mut u32,
            object_name: *mut u32,
        ) -> i32;
        fn getpagesize() -> i32;
        #[link_name = "mach_task_self_"]
        static MACH_TASK_SELF: u32;
    }

    const PROT_READ: i32 = 1;
    const PROT_WRITE: i32 = 2;
    const PROT_EXEC: i32 = 4;
    const MAP_PRIVATE: i32 = 0x0002;
    const MAP_ANON: i32 = 0x1000;
    const MAP_FAILED: *mut c_void = usize::MAX as *mut c_void;
    /// `VM_REGION_BASIC_INFO_64`, and how many 32-bit words its answer
    /// has. The first two are the protection and the maximum
    /// protection.
    const VM_REGION_BASIC_INFO_64: i32 = 9;
    const VM_REGION_BASIC_INFO_COUNT_64: u32 = 9;

    /// The task this process is.
    fn task() -> u32 {
        // SAFETY: a word of the C library's, set before `main` and never
        // written again.
        unsafe { MACH_TASK_SELF }
    }

    /// A `kern_return_t` that is not success, as an error.
    fn kern(answer: i32) -> std::io::Error {
        std::io::Error::other(format!("kern_return_t {answer}"))
    }

    /// There is no file to seal: the memory of [`Inner::of_bytes`] is
    /// anonymous.
    pub(super) fn sealed(_bytes: &[u8]) -> Result<std::fs::File, MapError> {
        Err(MapError::Unsupported)
    }

    /// A mapping: the code's `len` bytes at `at`, in `whole` bytes of
    /// pages that are read and execute, until it is dropped.
    pub(super) struct Inner {
        at: *mut c_void,
        len: usize,
        whole: usize,
    }

    impl Inner {
        /// [`super::Mapped::of_bytes`].
        pub(super) fn of_bytes(bytes: &[u8]) -> Result<Inner, MapError> {
            if bytes.is_empty() {
                return Err(MapError::Empty);
            }
            // SAFETY: a call that reads a constant of the system.
            let page = usize::try_from(unsafe { getpagesize() })
                .ok()
                .filter(|p| *p > 0)
                .unwrap_or(16_384);
            let Some(whole) = bytes.len().checked_next_multiple_of(page) else {
                return Err(MapError::Mismatch("the code is longer than memory holds"));
            };

            // SAFETY: a new mapping at an address the system picks, of
            // no file; read and write, private. Failure is `MAP_FAILED`,
            // tested before the pointer is used.
            let at = unsafe {
                mmap(
                    core::ptr::null_mut(),
                    whole,
                    PROT_READ | PROT_WRITE,
                    MAP_PRIVATE | MAP_ANON,
                    -1,
                    0,
                )
            };
            if at == MAP_FAILED {
                return Err(refused_at("mmap", std::io::Error::last_os_error()));
            }
            // The mapping is `inner`'s from here: dropped, it is
            // unmapped.
            let inner = Inner {
                at,
                len: bytes.len(),
                whole,
            };
            // SAFETY: `at` is `whole` bytes this process just mapped
            // read and write, `bytes` is no longer, and the two do not
            // overlap.
            unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr(), at.cast::<u8>(), bytes.len()) };

            // Read and execute, once: from here no byte of it is
            // written.
            // SAFETY: the whole mapping, and nothing points into it.
            if unsafe { mprotect(at, whole, PROT_READ | PROT_EXEC) } != 0 {
                return Err(refused_at(
                    "mprotect(read and execute)",
                    std::io::Error::last_os_error(),
                ));
            }
            // SAFETY: the mapping made above.
            unsafe { sys_icache_invalidate(at, whole) };

            // The most it may ever be made is read and execute, too: the
            // system lowers a maximum and never raises one.
            // SAFETY: the whole mapping; the call changes what it may be
            // made, and no byte of it.
            let lowered =
                unsafe { vm_protect(task(), at as usize, whole, 1, PROT_READ | PROT_EXEC) };
            if lowered != 0 {
                return Err(refused_at(
                    "vm_protect(maximum, read and execute)",
                    kern(lowered),
                ));
            }

            // Both read back, as the seals of Linux's memory file are:
            // the mapping is given out only when both are read and
            // execute for all of it.
            let (mut address, mut size) = (at as u64, 0u64);
            let mut info = [0i32; VM_REGION_BASIC_INFO_COUNT_64 as usize];
            let mut count = VM_REGION_BASIC_INFO_COUNT_64;
            let mut object = 0u32;
            // SAFETY: every pointer is to a local of the size the call
            // writes: `count` says how many words `info` has.
            let read = unsafe {
                mach_vm_region(
                    task(),
                    &mut address,
                    &mut size,
                    VM_REGION_BASIC_INFO_64,
                    info.as_mut_ptr(),
                    &mut count,
                    &mut object,
                )
            };
            if read != 0 {
                return Err(refused_at("mach_vm_region", kern(read)));
            }
            let covers = address <= at as u64
                && address.saturating_add(size) >= (at as u64).saturating_add(whole as u64);
            let (now, most) = (info[0], info[1]);
            if !covers || now != PROT_READ | PROT_EXEC || most != PROT_READ | PROT_EXEC {
                return Err(MapError::Refused(std::io::Error::other(
                    "the memory does not read back as read and execute, now and at most",
                )));
            }
            Ok(inner)
        }

        /// A file's code is not mapped on macOS yet.
        pub(super) fn map(
            _file: &std::fs::File,
            _offset: u64,
            _len: usize,
        ) -> Result<Inner, MapError> {
            Err(MapError::Unsupported)
        }

        pub(super) fn len(&self) -> usize {
            self.len
        }

        /// The mapping holds exactly `bytes` from the byte `from` on, up to its end or for
        /// as many as they are.
        ///
        /// # Safety
        ///
        /// Nothing: the memory cannot change. It is `unsafe` as Linux's
        /// is, whose file can.
        pub(super) unsafe fn holds(&self, from: usize, bytes: &[u8]) -> bool {
            // SAFETY: `at` is the start of at least `len` mapped,
            // readable bytes, alive as long as `self`.
            let mapped = unsafe { core::slice::from_raw_parts(self.at.cast::<u8>(), self.len) };
            let these = from
                .checked_add(bytes.len())
                .and_then(|to| mapped.get(from..to));
            these.is_some_and(|these| super::same(these, bytes))
        }

        /// Call the function at `offset`.
        ///
        /// # Safety
        ///
        /// `offset` is inside the code and is the first instruction of
        /// a function of the entry convention that reads `args.len()`
        /// argument slots, as [`super::Mapped::arm`]'s caller vouched.
        pub(super) unsafe fn call(
            &self,
            offset: u32,
            ctx: &mut Context,
            args: &[u64],
        ) -> (u32, u64) {
            // SAFETY: the caller's word, and `offset` is inside the
            // mapping.
            unsafe { super::call_at(self.at.cast::<u8>().add(offset as usize), ctx, args) }
        }

        /// The address `offset` bytes into the code. Nothing is read there.
        pub(super) fn address(&self, offset: u32) -> *const u8 {
            self.at
                .cast::<u8>()
                .wrapping_add(offset as usize)
                .cast_const()
        }

        /// Enter the body at `offset` at resume index `at`.
        ///
        /// # Safety
        ///
        /// `offset` is inside the code and is the first instruction of
        /// a body of signature `BodyFn`, as [`super::Mapped::arm`]'s
        /// caller vouched; `ctx` is borrowed exclusively for the call
        /// and has `helpers` and `host` set.
        pub(super) unsafe fn enter_at(&self, offset: u32, ctx: &mut Context, at: u32) -> Gave {
            // SAFETY: `offset` is inside the mapping, and a function of
            // the body signature starts there, as above.
            let body: BodyFn = unsafe {
                core::mem::transmute::<*mut u8, BodyFn>(self.at.cast::<u8>().add(offset as usize))
            };
            // SAFETY: the body signature's own terms.
            unsafe { resumed(body, ctx, at) }
        }

        /// What the system let be done to the memory that it has to
        /// refuse: each of the two calls that asked for read and write
        /// again and got it. Empty when it refused both.
        #[cfg(test)]
        pub(super) fn changed(&self) -> Vec<&'static str> {
            let mut done = Vec::new();
            // SAFETY: the whole mapping. Where the system does change
            // it, nothing writes through it.
            if unsafe { mprotect(self.at, self.whole, PROT_READ | PROT_WRITE) } == 0 {
                done.push("mprotect(read and write)");
            }
            // SAFETY: as above.
            let again = unsafe {
                vm_protect(
                    task(),
                    self.at as usize,
                    self.whole,
                    0,
                    PROT_READ | PROT_WRITE,
                )
            };
            if again == 0 {
                done.push("vm_protect(read and write)");
            }
            done
        }
    }

    impl Drop for Inner {
        fn drop(&mut self) {
            // SAFETY: `at` and `whole` are one mapping `mmap` made,
            // owned by `self` alone, and nothing borrows from it. A
            // failure leaves the mapping in place, which harms nothing.
            unsafe {
                munmap(self.at, self.whole);
            }
        }
    }
}

#[cfg(not(any(
    all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ),
    all(windows, target_arch = "x86_64"),
    all(
        target_os = "macos",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )
)))]
mod sys {
    //! Every other target: there is no mapping, so there is nothing to
    //! compare or call.

    use super::{Gave, MapError};

    use crate::Context;

    maps_no_file!();

    /// There is no memory file to seal where nothing could map it.
    pub(super) fn sealed(_bytes: &[u8]) -> Result<std::fs::File, MapError> {
        Err(MapError::Unsupported)
    }

    /// No value of it exists: `map` never makes one.
    pub(super) enum Inner {}

    impl Inner {
        pub(super) fn of_bytes(_bytes: &[u8]) -> Result<Inner, MapError> {
            Err(MapError::Unsupported)
        }

        pub(super) fn map(
            _file: &std::fs::File,
            _offset: u64,
            _len: usize,
        ) -> Result<Inner, MapError> {
            Err(MapError::Unsupported)
        }

        pub(super) fn len(&self) -> usize {
            match *self {}
        }

        pub(super) unsafe fn holds(&self, _from: usize, _bytes: &[u8]) -> bool {
            match *self {}
        }

        pub(super) unsafe fn call(
            &self,
            _offset: u32,
            _ctx: &mut Context,
            _args: &[u64],
        ) -> (u32, u64) {
            match *self {}
        }

        pub(super) fn address(&self, _offset: u32) -> *const u8 {
            match *self {}
        }

        pub(super) unsafe fn enter_at(&self, _offset: u32, _ctx: &mut Context, _at: u32) -> Gave {
            match *self {}
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
