// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Where the context's fields and the helpers' lie for native code: the
//! layout of the 64-bit targets, as constants.
//!
//! Native code is made for x86-64 and aarch64 ([`Arch`](crate::Arch)),
//! and reads [`Context`](crate::Context) and [`Helpers`](crate::Helpers)
//! by offset. The code generator writes those offsets into the code it
//! emits, and it runs on any machine: a compiler built for a 32-bit host
//! still makes code for a 64-bit target. So the offsets are stated here
//! as numbers, and they are the same in every build of this crate,
//! whatever the build's own pointer width. A code generator reads these.
//!
//! `offset_of!` and `size_of` on the two types say something else: the
//! layout of the build they are compiled in. That is this layout only
//! where pointers are 64 bits. With 32-bit pointers each pointer takes
//! four bytes, both types are smaller, and every field after a pointer
//! lies elsewhere.
//!
//! Where pointers are 64 bits, every constant is held to its field at
//! compile time, by the assertions beside each type: a field that moves
//! does not compile until its constant moves with it. In every build,
//! whatever its pointer width, the constants are also held to the 64-bit
//! layout written out field by field, so a constant taken from the
//! build's own types fails where pointers are narrower. A change to any
//! of these numbers is a change to the interface
//! ([`INTERFACE`](crate::INTERFACE)).
//!
//! A register's layout is stated the same way, in
//! [`mod@value`](crate::value): the 64-bit register, as numbers. The
//! size of the runtime's own value type is no substitute: with narrower
//! pointers it has another size.

/// The context's size: 184 bytes, aligned to 8.
pub const CONTEXT_SIZE: usize = 184;

/// Where [`Context::steps_left`](crate::Context::steps_left) is: an
/// `i64`.
pub const CONTEXT_STEPS_LEFT: usize = 0;

/// Where [`Context::depth_left`](crate::Context::depth_left) is: an
/// `i64`.
pub const CONTEXT_DEPTH_LEFT: usize = 8;

/// Where [`Context::site`](crate::Context::site) is: a `u32`.
pub const CONTEXT_SITE: usize = 16;

/// Where [`Context::flags`](crate::Context::flags) is: a `u32`.
pub const CONTEXT_FLAGS: usize = 20;

/// Where [`Context::left`](crate::Context::left) is: a `u64`.
pub const CONTEXT_LEFT: usize = 24;

/// Where [`Context::right`](crate::Context::right) is: a `u64`.
pub const CONTEXT_RIGHT: usize = 32;

/// Where [`Context::frame`](crate::Context::frame) is: a pointer of
/// eight bytes.
pub const CONTEXT_FRAME: usize = 40;

/// Where [`Context::helpers`](crate::Context::helpers) is: a pointer of
/// eight bytes, to a table laid out as the `HELPERS_` constants say.
pub const CONTEXT_HELPERS: usize = 48;

/// Where [`Context::host`](crate::Context::host) is: a pointer of eight
/// bytes. Native code never reads it; it is here so that the constants
/// name every field.
pub const CONTEXT_HOST: usize = 56;

/// Where [`Context::free`](crate::Context::free) is: a `u32`.
pub const CONTEXT_FREE: usize = 64;

/// Where [`Context::within`](crate::Context::within) is: a `u32`.
pub const CONTEXT_WITHIN: usize = 68;

/// Where [`Context::ways`](crate::Context::ways) is: a pointer of eight
/// bytes, to [`WAYS`] rows of [`WAY_SIZE`] bytes.
pub const CONTEXT_WAYS: usize = 72;

/// Where [`Context::functions`](crate::Context::functions) is: a pointer of
/// eight bytes, to a row of [`FUNCTION_SIZE`] bytes for each function.
pub const CONTEXT_FUNCTIONS: usize = 80;

/// Where [`Context::top`](crate::Context::top) is: a pointer of eight bytes,
/// to a record of [`FRAME_SIZE`] bytes.
pub const CONTEXT_TOP: usize = 88;

/// Where [`Context::top_end`](crate::Context::top_end) is: a pointer of eight
/// bytes.
pub const CONTEXT_TOP_END: usize = 96;

/// Where [`Context::slots`](crate::Context::slots) start: a `u64` for each of
/// [`MAX_ARGS`](crate::MAX_ARGS) arguments, and one for a result.
pub const CONTEXT_SLOTS: usize = 104;

/// Where [`Context::letters`](crate::Context::letters) is: a pointer of eight
/// bytes, or null. What it points to is an address of eight bytes for each
/// character of one byte.
pub const CONTEXT_LETTERS: usize = 176;

/// The size of a call's record ([`Frame`](crate::Frame)).
pub const FRAME_SIZE: usize = 64;

/// Where, in a record, [`Frame::marks`](crate::Frame::marks) is: a `u32`.
pub const FRAME_MARKS: usize = 4;

/// Where, in a record, [`Frame::entered`](crate::Frame::entered) is: a `u64`.
pub const FRAME_ENTERED: usize = 56;

/// The size of a function's row in the table at `functions`.
pub const FUNCTION_SIZE: usize = 48;

/// Where, in a row, the address of the function's body is, [`DOOR`] bytes on: a `u64`. Where the
/// runtime makes the calls it's that of code which refuses every call.
pub const FUNCTION_CODE: usize = 0;

/// Where, in a row, the address of the function's site cells is: a `u64`.
pub const FUNCTION_SITES: usize = 8;

/// Where, in a row, the address of the function's constants is: a `u64`. They
/// are values, one after the other.
pub const FUNCTION_CONSTS: usize = 16;

/// Where, in a row, is how many times machine code called the function by
/// itself: a `u64`, which the called body counts up.
pub const FUNCTION_CALLS: usize = 24;

/// Where, in a row, is how many arguments the function takes: a `u32`.
pub const FUNCTION_ARITY: usize = 32;

/// Where, in a row, is what the typed entry at [`FUNCTION_ENTRY`] takes and
/// gives: a `u32` ([`frames::signature`](crate::frames::signature)).
pub const FUNCTION_TAKES: usize = 36;

/// Where, in a row, the address of a typed entry of the function is: a `u64`,
/// zero where the runtime makes the calls of it.
///
/// Machine code calls it as the loader does ([`Code::call`](crate::Code::call)),
/// with the address of the context, of the arguments' slots and of the result's,
/// which are the context's own ([`CONTEXT_SLOTS`]).
/// The context has the steps that are left then, and in
/// [`Context::depth_left`](crate::Context::depth_left) no more calls than there
/// are records left for ([`Context::top_end`](crate::Context::top_end)). An
/// entry works on its arguments and on nothing else. So where it gives a status
/// that is not 0, whoever called it puts the steps back and has the runtime make
/// the call: that comes to the same error, and raises it as the interpreter does.
pub const FUNCTION_ENTRY: usize = 40;

/// So many bytes behind its first one a body may have a way in for other bodies alone. They go in
/// there by whatever convention the back end has that made them all, and a function's row has
/// that address ([`FUNCTION_CODE`]). The runtime goes in at the first byte. So does a body
/// whose back end has no other way: it takes as much away from what the row says.
///
/// The code that refuses every call does so at either of the two. By the second it leaves every
/// register as it was, but for the two of the result.
pub const DOOR: usize = 64;

/// A body may read the cells of a function that isn't loaded yet, for as many pcs as this:
/// they are zeros. For a pc behind that it has to know that the function is loaded.
pub const CELLS_AT_LEAST: u32 = 1 << 16;

/// A body that machine code calls has fewer registers than this with those of its calls
/// in place. Nobody asks whether there is room for them: the runtime gives records
/// ([`Context::top_end`](crate::Context::top_end)) for no more calls than it has so many
/// registers for each, and it opens no row to a body that has more
/// ([`Functions::open`](crate::frames::Functions::open)).
pub const REGISTERS: u32 = 1024;

/// How many arguments of a call come in registers of the machine's: the first
/// ones. The others are in the function's own.
///
/// A body is one function ([`BodyFn`](crate::loader::BodyFn)) that is entered in two
/// ways. The record it is handed says which:
///
/// - **By the runtime, at a resume index:** there is no record, and the word behind the
///   context is the index. The context has the steps that are left, where the frame is, and its
///   record ([`Context::top`](crate::Context::top)).
/// - **By another body, which calls its function.** The word behind the context is the
///   address of the function's `R(0)`, and behind that come the steps that are left, the
///   call's record, and the words of its own first four arguments. An argument that it
///   doesn't take is null.
///
/// Whoever makes the call has written its record: the one after its own, or behind those of
/// the calls in place that it makes the call in. It says how the function is called
/// ([`FRAME_HOW`]) and how many steps were left then ([`FRAME_ENTERED`]).
///
/// The body that is called looks whether there may be so many records
/// ([`Context::top_end`](crate::Context::top_end)), and returns [`REFUSED`] where not.
/// Otherwise the record is the innermost from there on, and it goes on at the function's first
/// instruction. Nothing lies in the function's registers then
/// but a fifth argument and those behind it, and nothing behind them
/// ([`mod@frames`](crate::frames) says who holds what).
///
/// **It gives back the same whoever entered it.** A function that gets to its return gives its
/// result ([`RETURNED`]), and none of its registers has anything that the body kept there. A
/// body that was entered at a resume index doesn't know that. Whoever did so ends the frame.
pub const ARGUMENTS: usize = 4;

/// Where a builtin's walk has its registers that a body has in place
/// ([`Placed`](crate::Placed)), counted from the first behind all those of the function that
/// makes the builtin's call. (A `callm` leaves every register of that one as it was, but for
/// its `R(A)`.) Here is the list that is walked: its items are what they were when the walk
/// began.
///
/// The function has no register here. It's what the call's argument has, or the one whose
/// `closure` stands in front of the call. Of that the runtime makes a value where it needs one,
/// from the registers of the function around: those that it captures are as they were there.
pub const WALK_LIST: u32 = 1;

/// Which item comes next: an int.
pub const WALK_NEXT: u32 = 2;

/// The item that the function was called for last.
pub const WALK_ITEM: u32 = 3;

/// The list that is made: what the function gave so far, or the items that stay. The walk
/// is its one holder.
pub const WALK_MADE: u32 = 4;

/// The function's own `R(0)`: the item.
pub const WALK_FIRST: u32 = 5;

/// Where, in a call's record, whoever makes the call says how. The lower half of these eight
/// bytes has the tags of the function's first four arguments, a byte each, the first one's
/// lowest: so one comparison says that it is called with values of such kinds. The upper half
/// is [`Frame::marks`](crate::Frame::marks). In a record that the runtime has seen the lower
/// half says something else, so a body reads it before it asks the runtime for anything.
pub const FRAME_HOW: usize = 0;

/// How far up in that word the marks are.
pub const MARKS: u32 = 32;

/// What a body returns that was called and did nothing: the runtime makes the
/// call. It lies right below [`RETURNED`], so one comparison says of a call whether
/// the function has returned, with whatever.
pub const REFUSED: u64 = RETURNED - 1;

/// What a body returns that has made its function's return: this
/// and the tag of the result ([`returned`]), whose word comes with it.
///
/// None of the function's own registers owns anything any more that the body had, and the one
/// below them is as the caller left it. No [`Stop`](crate::Stop) has such bits, nor has
/// [`REFUSED`], and what the runtime's helpers are told is never one of either.
///
/// However a body comes back, [`Context::steps_left`](crate::Context::steps_left) says how many
/// steps are left.
pub const RETURNED: u64 = u64::MAX - 0xF;

/// The tag of the value that a function gave back whose body returned `what`.
/// `None` where that isn't the end of a call.
#[inline(always)]
pub const fn returned(what: u64) -> Option<u8> {
    let tag = what.wrapping_sub(RETURNED);
    if tag < crate::value::TAG_COUNT as u64 {
        Some(tag as u8)
    } else {
        None
    }
}

const _: () = {
    assert!(returned(REFUSED).is_none());
    assert!(returned(RETURNED).is_some());
    assert!(crate::value::TAG_COUNT < 0xF);
    assert!(FRAME_HOW as u32 * 8 + MARKS == FRAME_MARKS as u32 * 8);
};

/// How many rows the table at `ways` has.
pub const WAYS: usize = 1024;

/// The size of a row.
pub const WAY_SIZE: usize = 16;

/// Where, in a row, the address of the cell is that the row is of: a `u64`.
pub const WAY_SITE: usize = 0;

/// Where, in a row, that cell's content for the row's shape is: eight bytes
/// laid out as the cell itself, by the `FIELD_` constants.
pub const WAY_CELL: usize = 8;

/// What a shape is multiplied by to choose a row ([`way_at`]): the rows of a
/// stretch of 64 instructions are apart for every shape.
pub const WAY_SPREAD: u32 = 8 * 67;

/// The bits of the sum of a cell's address and a multiplied shape that choose a
/// row.
pub const WAY_BITS: u64 = 8 * (WAYS as u64 - 1);

/// How far from the start of the table the row lies that the cell at `site`
/// shares with a map of `shape`, in bytes. A cell has eight bytes, so the
/// lowest bits of its address that differ from another's are the ones above
/// those three: instructions one after the other have rows one after the other,
/// and each shape a stretch of them.
#[inline(always)]
pub const fn way_at(shape: u32, site: u64) -> usize {
    let spread = shape.wrapping_mul(WAY_SPREAD) as u64;
    (site.wrapping_add(spread) & WAY_BITS) as usize * (WAY_SIZE / 8)
}

/// Where, in a field instruction's site cell
/// ([`Context::functions`](crate::Context::functions)), the shape is: a `u32`.
pub const FIELD_SHAPE: usize = 4;

/// Where, in that cell, the distance of the field's value from the
/// map's first is, in bytes: a `u16`.
pub const FIELD_OFFSET: usize = 2;

/// Where, in the cell of an instruction that writes a field, the shape is
/// that a map of the cell's had before it got this field: a `u16`. It is zero
/// where the field isn't the last key of the cell's shape.
///
/// A map of that older shape doesn't have the field. It gets it when the value
/// is put behind its last one, where the cell says, as long as there is room
/// ([`block::MAP_ROOM`](crate::block::MAP_ROOM)). Then it has one value more
/// and the cell's shape.
pub const FIELD_FROM: usize = 0;

/// A field instruction's cell for a map of `shape`: the field's value is
/// `offset` bytes from the map's first, and `from` is the shape before the map
/// got the field ([`FIELD_FROM`]). The one way a cell is written, so that it
/// reads as the constants above say.
#[inline(always)]
pub const fn field_cell(shape: u32, offset: u16, from: u16) -> u64 {
    (shape as u64) << (8 * FIELD_SHAPE)
        | (offset as u64) << (8 * FIELD_OFFSET)
        | (from as u64) << (8 * FIELD_FROM)
}

/// The size of the helpers' table: thirty-two function pointers of eight bytes each.
pub const HELPERS_SIZE: usize = 256;

/// Where [`Helpers::run`](crate::Helpers::run) is.
pub const HELPERS_RUN: usize = 0;

/// Where [`Helpers::list`](crate::Helpers::list) is.
pub const HELPERS_LIST: usize = 8;

/// Where [`Helpers::again`](crate::Helpers::again) is.
pub const HELPERS_AGAIN: usize = 16;

/// Where [`Helpers::push`](crate::Helpers::push) is.
pub const HELPERS_PUSH: usize = 24;

/// Where [`Helpers::copy`](crate::Helpers::copy) is.
pub const HELPERS_COPY: usize = 32;

/// Where [`Helpers::clear`](crate::Helpers::clear) is.
pub const HELPERS_CLEAR: usize = 40;

/// Where [`Helpers::fields`](crate::Helpers::fields) is.
pub const HELPERS_FIELDS: usize = 48;

/// Where [`Helpers::quick`](crate::Helpers::quick) is.
pub const HELPERS_QUICK: usize = 56;

/// Where [`Helpers::take`](crate::Helpers::take) is.
pub const HELPERS_TAKE: usize = 64;

/// Where [`Helpers::look`](crate::Helpers::look) is.
pub const HELPERS_LOOK: usize = 72;

/// Where [`Helpers::captured`](crate::Helpers::captured) is.
pub const HELPERS_CAPTURED: usize = 80;

/// Where [`Helpers::run_in`](crate::Helpers::run_in) is.
pub const HELPERS_RUN_IN: usize = 88;

/// Where [`Helpers::again_in`](crate::Helpers::again_in) is.
pub const HELPERS_AGAIN_IN: usize = 96;

/// Where [`Helpers::quick_in`](crate::Helpers::quick_in) is.
pub const HELPERS_QUICK_IN: usize = 104;

/// Where [`Helpers::which`](crate::Helpers::which) is.
pub const HELPERS_WHICH: usize = 112;

/// Where [`Helpers::captured_in`](crate::Helpers::captured_in) is.
pub const HELPERS_CAPTURED_IN: usize = 120;

/// Where [`Helpers::carry`](crate::Helpers::carry) is.
pub const HELPERS_CARRY: usize = 128;

/// Where [`Helpers::new_map`](crate::Helpers::new_map) is.
pub const HELPERS_NEW_MAP: usize = 136;

/// Where [`Helpers::new_list`](crate::Helpers::new_list) is.
pub const HELPERS_NEW_LIST: usize = 144;

/// Where [`Helpers::let_go`](crate::Helpers::let_go) is.
pub const HELPERS_LET_GO: usize = 152;

/// Where [`Helpers::repeated`](crate::Helpers::repeated) is.
pub const HELPERS_REPEATED: usize = 160;

/// Where [`Helpers::compares`](crate::Helpers::compares) is.
pub const HELPERS_COMPARES: usize = 168;

/// Where [`Helpers::builtin`](crate::Helpers::builtin) is.
pub const HELPERS_BUILTIN: usize = 176;

/// Where [`Helpers::at_key`](crate::Helpers::at_key) is.
pub const HELPERS_AT_KEY: usize = 184;

/// Where [`Helpers::make_room`](crate::Helpers::make_room) is.
pub const HELPERS_MAKE_ROOM: usize = 192;

/// Where [`Helpers::new_function`](crate::Helpers::new_function) is.
pub const HELPERS_NEW_FUNCTION: usize = 200;

/// Where [`Helpers::item_of`](crate::Helpers::item_of) is.
pub const HELPERS_ITEM_OF: usize = 208;

/// Where [`Helpers::new_flat`](crate::Helpers::new_flat) is.
pub const HELPERS_NEW_FLAT: usize = 216;

/// Where [`Helpers::settles`](crate::Helpers::settles) is.
pub const HELPERS_SETTLES: usize = 224;

/// Where [`Helpers::append`](crate::Helpers::append) is.
pub const HELPERS_APPEND: usize = 232;

/// Where [`Helpers::put_over`](crate::Helpers::put_over) is.
pub const HELPERS_PUT_OVER: usize = 240;

/// Where [`Helpers::made_plain`](crate::Helpers::made_plain) is.
pub const HELPERS_MADE_PLAIN: usize = 248;

/// What `item_of` gives in the place of a tag where the list has no such item. No tag is as large.
pub const NO_ITEM: u64 = 0x100;

/// What `at_key` is asked for: `m[k]`, to read it.
pub const BY_KEY: u32 = 0;

/// What `at_key` is asked for: `m.has(k)`.
pub const HAS: u32 = 1;

/// What `at_key` is asked for: `m.get(k)`.
pub const GET: u32 = 2;

/// What `at_key` is asked for: `m.inc(k)`. A key that isn't there is made, with 0 under it.
pub const INC: u32 = 3;

/// What `at_key` is asked for: `m[k] = v`. A key that isn't there is made, with null under it.
pub const SET: u32 = 4;

/// What `at_key` answers where the map has no such key.
pub const NO_KEY: u64 = 0;

/// What `at_key` answers where it can't say, and nothing was done: the runtime runs the
/// instruction. No value lies at such an address.
pub const NOT_BY_KEY: u64 = 1;

/// How many values [`Helpers::builtin`](crate::Helpers::builtin) takes.
pub const BUILTIN_TAKES: usize = 3;

/// In `builtin`'s `tags`, from this bit on: how many values there are.
pub const BUILTIN_COUNT: u32 = 24;

/// In the number of a builtin: both bits say that the first value is a text that gets longer,
/// and the rest says by what. That one isn't lent. It's handed over with the holder that it
/// has, and what comes back is what became of it.
pub const BUILTIN_GROWS: u32 = 0b11 << 30;

/// What `builtin` gives in the place of a tag where there is an error, which the host
/// keeps. No tag is as large, so one comparison says whether there is a value.
pub const RAISED: u64 = 0x100;

/// What `builtin` gives there where it did nothing: the runtime runs the instruction
/// another way ([`Helpers::quick`](crate::Helpers::quick),
/// [`Helpers::run`](crate::Helpers::run)).
pub const ANOTHER_WAY: u64 = 0x101;

/// What `compares` is asked: whether the two are equal.
pub const EQUAL: u32 = 0;

/// What `compares` is asked: whether the first is less than the second.
pub const LESS: u32 = 1;

/// What `compares` is asked: whether the first is less than the second, or equal to it.
pub const LESS_OR_EQUAL: u32 = 2;

/// What `compares` answers where a script has an error instead.
pub const NO_ORDER: u32 = 2;

/// In `captured`'s `up`: a register of the body's own function is asked for, and where the
/// value lies of the cell that it carries. Such a cell is a variable that the function
/// shares with one that was made in it.
pub const OWN_CELL: u32 = 1 << 31;

/// `push`'s `dst` where nobody reads the call's result: the list stays where it
/// is, and no register is written.
pub const PUSH_NOWHERE: u32 = u32::MAX;

/// In `push`'s `value`, beside the register's number: the register keeps its
/// value, and the list shares it. Without it the value moves, and the register
/// holds null.
pub const PUSH_SHARED: u32 = 1 << 30;

/// In `push`'s `value`: the number is a constant's, of the function the body is
/// of, and not a register's.
pub const PUSH_CONSTANT: u32 = 1 << 31;

// What holds these numbers in every build, whatever its pointer width:
// the 64-bit layout written out field by field, each field after the one
// before it at that one's width (eight bytes for an `i64`, a `u64` or a
// pointer, four for a `u32`), and the helper table as twenty slots of
// eight bytes. A constant taken from the build's own types
// (`size_of::<usize>()`, `offset_of!`) passes the assertions beside the
// types where pointers are 64 bits and fails here where they are not.
// The assertions that hold each constant to its field, and the list of
// every field, are beside the types (`context.rs`, `loader.rs`).
const _: () = {
    assert!(CONTEXT_STEPS_LEFT == 0);
    assert!(CONTEXT_DEPTH_LEFT == CONTEXT_STEPS_LEFT + 8);
    assert!(CONTEXT_SITE == CONTEXT_DEPTH_LEFT + 8);
    assert!(CONTEXT_FLAGS == CONTEXT_SITE + 4);
    assert!(CONTEXT_LEFT == CONTEXT_FLAGS + 4);
    assert!(CONTEXT_RIGHT == CONTEXT_LEFT + 8);
    assert!(CONTEXT_FRAME == CONTEXT_RIGHT + 8);
    assert!(CONTEXT_HELPERS == CONTEXT_FRAME + 8);
    assert!(CONTEXT_HOST == CONTEXT_HELPERS + 8);
    assert!(CONTEXT_FREE == CONTEXT_HOST + 8);
    assert!(CONTEXT_WITHIN == CONTEXT_FREE + 4);
    assert!(CONTEXT_WAYS == CONTEXT_WITHIN + 4);
    assert!(CONTEXT_FUNCTIONS == CONTEXT_WAYS + 8);
    assert!(CONTEXT_TOP == CONTEXT_FUNCTIONS + 8);
    assert!(CONTEXT_TOP_END == CONTEXT_TOP + 8);
    assert!(CONTEXT_SLOTS == CONTEXT_TOP_END + 8);
    assert!(CONTEXT_LETTERS == CONTEXT_SLOTS + 8 * (crate::MAX_ARGS + 1));
    assert!(CONTEXT_SIZE == CONTEXT_LETTERS + 8);

    // A call's record: two numbers of four bytes, two of eight, eight of four
    // and one of eight, of which native code writes the second, the eighth and
    // the last.
    assert!(FRAME_MARKS == 4);
    assert!(FRAME_ENTERED == FRAME_MARKS + 4 + 2 * 8 + 8 * 4);
    assert!(FRAME_SIZE == FRAME_ENTERED + 8);

    // A function's row: four words, and half a word.
    assert!(FUNCTION_CODE == 0);
    assert!(FUNCTION_SITES == FUNCTION_CODE + 8);
    assert!(FUNCTION_CONSTS == FUNCTION_SITES + 8);
    assert!(FUNCTION_CALLS == FUNCTION_CONSTS + 8);
    assert!(FUNCTION_ARITY == FUNCTION_CALLS + 8);
    assert!(FUNCTION_TAKES == FUNCTION_ARITY + 4);
    assert!(FUNCTION_ENTRY == FUNCTION_ARITY + 8);
    assert!(FUNCTION_SIZE == FUNCTION_ENTRY + 8);

    // A field's cell: eight bytes, the shape in the last four.
    assert!(FIELD_FROM == 0);
    assert!(FIELD_OFFSET == FIELD_FROM + 2);
    assert!(FIELD_SHAPE == FIELD_OFFSET + 2);
    assert!(field_cell(0x1122_3344, 0x5566, 0x7788) == 0x1122_3344_5566_7788);

    assert!(HELPERS_RUN == 0);
    assert!(HELPERS_LIST == HELPERS_RUN + 8);
    assert!(HELPERS_AGAIN == HELPERS_LIST + 8);
    assert!(HELPERS_PUSH == HELPERS_AGAIN + 8);
    assert!(HELPERS_COPY == HELPERS_PUSH + 8);
    assert!(HELPERS_CLEAR == HELPERS_COPY + 8);
    assert!(HELPERS_FIELDS == HELPERS_CLEAR + 8);
    assert!(HELPERS_QUICK == HELPERS_FIELDS + 8);
    assert!(HELPERS_TAKE == HELPERS_QUICK + 8);
    assert!(HELPERS_LOOK == HELPERS_TAKE + 8);
    assert!(HELPERS_CAPTURED == HELPERS_LOOK + 8);
    assert!(HELPERS_RUN_IN == HELPERS_CAPTURED + 8);
    assert!(HELPERS_AGAIN_IN == HELPERS_RUN_IN + 8);
    assert!(HELPERS_QUICK_IN == HELPERS_AGAIN_IN + 8);
    assert!(HELPERS_WHICH == HELPERS_QUICK_IN + 8);
    assert!(HELPERS_CAPTURED_IN == HELPERS_WHICH + 8);
    assert!(HELPERS_CARRY == HELPERS_CAPTURED_IN + 8);
    assert!(HELPERS_NEW_MAP == HELPERS_CARRY + 8);
    assert!(HELPERS_NEW_LIST == HELPERS_NEW_MAP + 8);
    assert!(HELPERS_LET_GO == HELPERS_NEW_LIST + 8);
    assert!(HELPERS_REPEATED == HELPERS_LET_GO + 8);
    assert!(HELPERS_COMPARES == HELPERS_REPEATED + 8);
    assert!(HELPERS_BUILTIN == HELPERS_COMPARES + 8);
    assert!(HELPERS_AT_KEY == HELPERS_BUILTIN + 8);
    assert!(HELPERS_MAKE_ROOM == HELPERS_AT_KEY + 8);
    assert!(HELPERS_NEW_FUNCTION == HELPERS_MAKE_ROOM + 8);
    assert!(HELPERS_ITEM_OF == HELPERS_NEW_FUNCTION + 8);
    assert!(HELPERS_NEW_FLAT == HELPERS_ITEM_OF + 8);
    assert!(HELPERS_SETTLES == HELPERS_NEW_FLAT + 8);
    assert!(HELPERS_MADE_PLAIN == HELPERS_PUT_OVER + 8);
    assert!(HELPERS_SIZE == HELPERS_MADE_PLAIN + 8);
    // A byte for each value's tag, and one for how many there are.
    assert!(BUILTIN_COUNT as usize == 8 * BUILTIN_TAKES);
};
