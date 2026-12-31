// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! What native code and its caller share for the length of one call.

use crate::frames::Frame;
use crate::loader::Helpers;

/// The 184 bytes native code and its caller share for one call from the
/// caller: the two counts native code spends, where it writes why it
/// left, and (for a body) the frame, the helper table and the host the
/// helpers find their host by.
///
/// The layout is part of the interface ([`INTERFACE`](crate::INTERFACE)):
/// native code reads and writes these fields by their offsets, which
/// [`mod@layout`](crate::layout) states as constants and which are
/// asserted below on every target with 64-bit pointers. Native code is
/// made for no other ([`Arch`](crate::Arch)).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Context {
    /// The steps left before the step budget is spent. At each step mark
    /// native code takes one, and leaves with
    /// [`Exit::Budget`](crate::Exit) (an entry) or stops `At` the mark
    /// (a body) when that took it below zero. However it comes back,
    /// what it took from this is the steps it ran. `i64::MAX` when there
    /// is no budget.
    ///
    /// A body has the number in a register while it runs, and hands it to one that it
    /// calls. It writes it here before it calls a helper that wants to know, and before it
    /// returns.
    pub steps_left: i64,
    /// How deep native code's own calls may nest from here. An entry
    /// leaves with [`Exit::Depth`](crate::Exit) at a call that finds it
    /// at zero.
    pub depth_left: i64,
    /// Entries: on an exit, the index of the site it left from. Bodies
    /// do not write this field.
    pub site: u32,
    /// Entries: on an exit, bit 0 is set when a function on the way out
    /// was called from inside one of its caller's loops. The other bits
    /// are zero. Bodies: zero at every entry, and a body that leaves on
    /// a guess sets [`Context::LEFT_ON_A_GUESS`] before it returns. A
    /// body writes no other bit.
    pub flags: u32,
    /// Entries: on an exit that has one, the left operand's slot.
    /// Bodies: after [`Helpers::list`] returns 1, the address of the
    /// list's first element.
    pub left: u64,
    /// Entries: on an exit that has one, the right operand's slot.
    /// Bodies: after [`Helpers::list`] returns 1, how many elements the
    /// list has.
    pub right: u64,
    /// Bodies: the address of the frame's `R(0)`, for one that is entered at a
    /// resume index. Register `r` is at `frame + r * value::SIZE`, and stays there
    /// for as long as the body runs ([`mod@room`](crate::room)): a body reads this
    /// once. Null for an entry.
    pub frame: *mut u8,
    /// Bodies: the runtime's functions. Native code calls each through
    /// this table ([`Helpers`]). Null for an entry.
    pub helpers: *const Helpers,
    /// Bodies: what the helpers find their host by; native code never
    /// reads it. Null for an entry.
    pub host: *mut core::ffi::c_void,
    /// Nobody's, and zero. Bodies that audit themselves tell each other here where the
    /// registers of a function are, and take it back at once.
    pub free: u32,
    /// Bodies: the call in place the body is in, by its place among the
    /// body's calls counted from 1 ([`Placed`](crate::Placed)); 0 in the
    /// body's own function, and at every entry.
    ///
    /// **The body writes it** where somebody has to see the call's frame:
    /// before it has an instruction of the call's function run
    /// ([`Helpers::run_in`], [`Helpers::again_in`], [`Helpers::quick_in`]),
    /// and before it returns a stop inside the call. The pc it gives is that function's
    /// then. It writes 0 again when it goes on after such a helper.
    ///
    /// **The runtime reads it** there: it makes the frames of that call and of
    /// the ones around it, from what the bytecode says of each, with the
    /// registers as they lie. After a helper they are gone again. After a stop
    /// they stay, and the bytecode goes on in the innermost.
    pub within: u32,
    /// Bodies: where a field instruction may find the shapes it met before the
    /// one its cell has: [`layout::WAYS`](crate::layout::WAYS) rows, of which
    /// the cell's address and a map's shape choose one
    /// ([`layout::way_at`](crate::layout::way_at)). A row is of the cell whose
    /// address it has, and holds what that cell would hold for the shape in it.
    /// Never null in a body; null for an entry. Native code reads the rows, and
    /// only the runtime writes them. It may put another table here when a
    /// helper runs.
    pub ways: *const u64,
    /// Bodies: a row for each function of the program
    /// ([`Functions`](crate::frames::Functions)), by its number: where its body
    /// is, for a body that calls the function by itself, and where the
    /// function's site cells are, for its own body. It stays as long as the
    /// body does.
    ///
    /// **A site cell** is eight bytes, one for each pc of a function's code:
    /// what a field instruction at that pc last found in a map that has a
    /// shape. In a cell, the shape
    /// ([`layout::FIELD_SHAPE`](crate::layout::FIELD_SHAPE)); how far the
    /// field's value lies from the map's first, in bytes
    /// ([`layout::FIELD_OFFSET`](crate::layout::FIELD_OFFSET)); and where the
    /// instruction writes, the shape before a map got the field
    /// ([`layout::FIELD_FROM`](crate::layout::FIELD_FROM)). Zero until the
    /// runtime has found one there. Native code reads the cells; only the
    /// runtime writes them.
    ///
    /// Null for an entry.
    pub functions: *const u64,
    /// Bodies: the record of the innermost call ([`Frame`]), which is the one
    /// the running body is on. A record stays where it is for as long as
    /// its call takes. Null for an entry.
    ///
    /// **The body writes it** before it calls a helper that looks at a frame. At any other
    /// time it may be the record of a call around this one, or of one that is over: nobody
    /// moves it where a function is called or returns, or where a body stops. Whoever called
    /// that one knows which record it gave it. A helper leaves there what the body that
    /// called it wrote, and the runtime writes there the record of the body it enters at a
    /// resume index.
    pub top: *mut Frame,
    /// Bodies: a call can be made where its record would lie below this
    /// address. The runtime sees to it that there is memory for the record and
    /// for the registers of the call ([`layout::REGISTERS`](crate::layout::REGISTERS)),
    /// that so many calls may still nest, and that the machine's own stack has room
    /// for the bodies of them all. Null for an entry.
    pub top_end: *const Frame,
    /// Bodies: where machine code puts the arguments of a typed entry it calls
    /// by itself ([`layout::FUNCTION_ENTRY`](crate::layout::FUNCTION_ENTRY)),
    /// and in the last of them the entry puts its result. It reads them before
    /// it calls anything, so nobody keeps anything here. A value that a body took
    /// out of a list or a map to let go of it is handed over in the first two
    /// ([`Helpers::let_go`]).
    pub slots: [u64; crate::MAX_ARGS + 1],
    /// Bodies: a row of 128 texts, one for each character of one byte, at the
    /// character's own number. It is what `s[i]` is where every character of `s`
    /// is known to be one byte ([`text::ONE_BYTE`](crate::text::ONE_BYTE)). Each
    /// is the address of a text's block, and is held for as long as the thread
    /// runs: a body counts a holder more where it puts one somewhere, and none
    /// to look at it.
    ///
    /// Null as long as the program has taken no text apart. The runtime makes
    /// the row when it does so for the first time, and says it here to the body
    /// that asked for that. Null for an entry.
    pub letters: *const u64,
}

impl Context {
    /// The bit of [`Context::flags`] that says a body left on a guess:
    /// a register it held on an observed type failed its guard, and the
    /// body stopped `At` a pc with the frame whole
    /// ([`Stop::At`](crate::Stop)) for the bytecode to go on from.
    ///
    /// **A body's machine code writes it,** just before it returns from
    /// such a leave, and at no other return: a stop at a call, at a
    /// return, at a step mark the budget has no step for, or after the
    /// runtime took the frame back carries no mark.
    ///
    /// **The runtime reads it** where it takes a body's stop, and counts
    /// the leave as a failed guess of that body. A context is not used
    /// again after the stop it came back with, so nothing reads the bit
    /// a second time; the runtime keeps the field as every entry starts
    /// it. A runtime that did not read the bit would still go on
    /// correctly: the stop is whole without it, and only the count
    /// would be missing.
    ///
    /// It is bit 1. Bit 0 is what an entry's exit writes, and a body
    /// and an entry each have a context of their own, so the two could
    /// share a bit; they do not, so that a value of `flags` says which
    /// kind of code wrote it. It is in the field's low byte, where
    /// native code sets it and the runtime tests it with a one-byte
    /// immediate. The field is zero when a body is entered: the runtime
    /// makes a new context ([`Context::new`]) for every entry into a
    /// body, and the helpers a body calls do not write the field.
    pub const LEFT_ON_A_GUESS: u32 = 1 << 1;

    /// A context for one call: `steps_left` steps and calls nested
    /// `depth_left` deep, every other field null or zero.
    pub const fn new(steps_left: i64, depth_left: i64) -> Context {
        Context {
            steps_left,
            depth_left,
            site: 0,
            flags: 0,
            left: 0,
            right: 0,
            frame: core::ptr::null_mut(),
            helpers: core::ptr::null(),
            host: core::ptr::null_mut(),
            free: 0,
            within: 0,
            ways: core::ptr::null(),
            functions: core::ptr::null(),
            top: core::ptr::null_mut(),
            top_end: core::ptr::null(),
            slots: [0; crate::MAX_ARGS + 1],
            letters: core::ptr::null(),
        }
    }
}

// The layout native code is compiled against, which `layout` states as
// constants. Each constant is held to its field here, on every target
// with 64-bit pointers and not only where the loader maps code: a code
// generator is built on macOS and Windows too, and its build fails with
// every other when a field and its constant part. With narrower pointers
// the four pointers take four bytes each and the fields after `frame`
// lie elsewhere; nothing is compiled against that layout and nothing is
// mapped there, so nothing is asserted of it. The constants say the
// 64-bit layout there too, and are what a code generator reads on any
// machine: never `offset_of!` of its own build.
#[cfg(target_pointer_width = "64")]
const _: () = {
    use crate::layout;

    assert!(core::mem::size_of::<Context>() == layout::CONTEXT_SIZE);
    assert!(core::mem::align_of::<Context>() == 8);
    assert!(core::mem::offset_of!(Context, steps_left) == layout::CONTEXT_STEPS_LEFT);
    assert!(core::mem::offset_of!(Context, depth_left) == layout::CONTEXT_DEPTH_LEFT);
    assert!(core::mem::offset_of!(Context, site) == layout::CONTEXT_SITE);
    assert!(core::mem::offset_of!(Context, flags) == layout::CONTEXT_FLAGS);
    assert!(core::mem::offset_of!(Context, left) == layout::CONTEXT_LEFT);
    assert!(core::mem::offset_of!(Context, right) == layout::CONTEXT_RIGHT);
    assert!(core::mem::offset_of!(Context, frame) == layout::CONTEXT_FRAME);
    assert!(core::mem::offset_of!(Context, helpers) == layout::CONTEXT_HELPERS);
    assert!(core::mem::offset_of!(Context, host) == layout::CONTEXT_HOST);
    assert!(core::mem::offset_of!(Context, free) == layout::CONTEXT_FREE);
    assert!(core::mem::offset_of!(Context, within) == layout::CONTEXT_WITHIN);
    assert!(core::mem::offset_of!(Context, ways) == layout::CONTEXT_WAYS);
    assert!(core::mem::offset_of!(Context, functions) == layout::CONTEXT_FUNCTIONS);
    assert!(core::mem::offset_of!(Context, top) == layout::CONTEXT_TOP);
    assert!(core::mem::offset_of!(Context, top_end) == layout::CONTEXT_TOP_END);
    assert!(core::mem::offset_of!(Context, slots) == layout::CONTEXT_SLOTS);
    assert!(core::mem::offset_of!(Context, letters) == layout::CONTEXT_LETTERS);

    // Every field by name, with no `..`: a field added to `Context` does
    // not compile until it is named here, with its constant and its
    // assertion above.
    const _: fn(&Context) = |it| {
        let Context {
            steps_left: _,
            depth_left: _,
            site: _,
            flags: _,
            left: _,
            right: _,
            frame: _,
            helpers: _,
            host: _,
            free: _,
            within: _,
            ways: _,
            functions: _,
            top: _,
            top_end: _,
            slots: _,
            letters: _,
        } = it;
    };
};

#[cfg(test)]
mod tests {
    use super::Context;

    #[test]
    fn a_new_context_holds_its_two_counts_and_nothing_else() {
        let c = Context::new(7, 3);
        assert_eq!((c.steps_left, c.depth_left), (7, 3));
        assert_eq!((c.site, c.flags, c.left, c.right), (0, 0, 0, 0));
        assert!(c.frame.is_null());
        assert!(c.helpers.is_null());
        assert!(c.host.is_null());
        assert_eq!(c.within, 0);
        assert!(c.ways.is_null() && c.functions.is_null());
        assert!(c.top.is_null() && c.top_end.is_null());
        assert_eq!(c.slots, [0; 9]);
    }

    #[test]
    fn the_mark_of_a_leave_on_a_guess_is_one_bit_and_not_the_one_an_entry_writes() {
        // Bit 0 is an entry's: a function on the way out was called
        // from inside a loop.
        const ENTRY: u32 = 1;
        // In the low byte: one byte of immediate sets it and tests it.
        const {
            assert!(Context::LEFT_ON_A_GUESS.count_ones() == 1);
            assert!(Context::LEFT_ON_A_GUESS & ENTRY == 0);
            assert!(Context::LEFT_ON_A_GUESS < 1 << 7);
        }
        // A new context does not carry it.
        assert_eq!(Context::new(7, 3).flags & Context::LEFT_ON_A_GUESS, 0);
    }
}
