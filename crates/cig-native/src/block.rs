// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! What native code knows of the block a value points to (since
//! interface 10).
//!
//! A value that owns memory is a tag and an address
//! ([`mod@value`](crate::value)), and the address is a block's. Of every
//! such block native code knows its first word, which says how many values
//! hold it. Of a list's and of a map's it knows where the items lie, and of a
//! function's which one it is and what it captured (since interface 11):
//!
//! ```text
//! offset  size
//!      0     8  count  how many values hold the block             every kind
//!
//!      8     4  busy   zero while nobody reads or changes it      lists, maps
//!     12     2         the runtime's own
//!     14     2  state  bits: see below
//!     48    16  each   the items, as long as the block has room for them
//!
//!     16     8  items  the address of the first item              lists
//!     24     8  len    how many items there are
//!     32     4  ints   zero, and so are the next two: see below
//!     36     4  floats
//!     40     4  bools
//!     44     4  room   how many items the memory at `items` takes
//!
//!     16     4         the runtime's own                          maps
//!     20     4  shape  the map's shape, and two bits: see below
//!     24     8         the runtime's own
//!     32     8  items  the address of the first item
//!     40     4  len    how many items there are
//!     44     4         the runtime's own
//!
//!     16     8  row    the address of the function's row, or zero functions
//!     64    16  captured   the variable it captured, of one
//!     64     8             the address of the first, of several
//! ```
//!
//! A list's items and a map's lie in the block itself or in memory of their own
//! (since interface 16). Whoever wants one goes to `items`, and never asks which
//! it is. They can move from the one to the other where an item is added, and
//! never back.
//!
//! **A map's shape and where its items lie are one word.** Its highest bits are
//! [`SHAPELESS`], where the map has no shape, and [`ELSEWHERE`], where its items don't lie
//! in the block. So a word that is the same as a shape is that of a map with this shape,
//! whose first item lies at [`VALUES`], and whoever knew the shape has nothing more to
//! ask.
//!
//! A list's item is a value ([`value::SIZE`](crate::value::SIZE)), and so is
//! an item of a map that has a shape (since interface 13): one for each key
//! that the shape has, in the order of those keys, which are nowhere in the
//! block. An item takes [`ENTRY`] bytes, and its value begins
//! [`ENTRY_VALUE`] bytes in. A map with no shape keeps its keys beside its
//! items or all of it somewhere else, and `items` and `len` say nothing of
//! which value is under which key.
//!
//! A function's row is the program's ([`frames::Functions`]); a value of a
//! function that is no program's has none. A captured variable takes as much
//! as a value: it is the value, where nobody writes the variable any more, and
//! otherwise a tag that no value has ([`SHARED`]) and the address of a block
//! that has the value [`SHARED_VALUE`] bytes in.
//!
//! [`frames::Functions`]: crate::frames::Functions
//!
//! **What native code may do.**
//!
//! - It may count one holder more, and one less while there is more than
//!   one. The last holder is the runtime's to take away, from the place where
//!   it lies ([`Helpers::let_go`](crate::Helpers::let_go)): that frees the
//!   block and what is in it.
//! - It may read the items and write over them. Behind the last of a list it
//!   may add one where there is room for it, which it then counts in `len`; a
//!   map has as many as its shape has keys.
//! - **A new block it may fill** (since interface 14). The runtime makes one
//!   with nothing in it and room for as many items as it is asked for
//!   ([`Helpers::new_map`](crate::Helpers::new_map),
//!   [`Helpers::new_list`](crate::Helpers::new_list)), and nobody else knows of
//!   it yet. Native code writes values to its items from the first on, each
//!   that owns memory with a holder counted for it, then their number to `len`.
//!   A map gets the shape whose keys the values are under, in that order: the
//!   one its literal's place in the code has, which is the runtime's word that
//!   maps of these keys have it. (Its items lie in the block, so that is the whole word
//!   at [`SHAPE`].) Until all of that is written nothing else of
//!   the runtime is asked, and the block goes nowhere. From then on it is a
//!   list or a map like any other. The items of a new one lie in the block, at
//!   [`VALUES`], where it was asked for with room for no more than [`OWN`].
//! - Such a list it may make one of whole numbers, floats or bools (since interface 23), while there
//!   is nothing in it: with [`FLAT`] in `busy`, the kind in its state beside the room that the block
//!   has ([`OWN_BITS`]), and in [`LIST_ROOM`] how many of these items its memory takes. That's what
//!   [`Helpers::new_flat`](crate::Helpers::new_flat) gives for more items than the block has room for.
//! - It writes nothing else of the block.
//!
//! **A block's state** is bits. Two say what has to be done before it is changed (since
//! interface 16): [`WALKED`], [`LENDS`]. Whoever sets one counts as a reader in `busy`
//! too, for as long as it is set. So the four bytes at [`BUSY`] say it all: they are
//! zero, and the block may be changed, or the change is the runtime's. Nobody sets
//! one of these yet, and until somebody does a body needn't ask.
//!
//! The others are the runtime's, and a list has some of them at all times ([`OWN_BITS`]). So no
//! body takes the state for zero, and none writes it.
//!
//! **A list whose items are all whole numbers, all floats or all bools has them as such** (since
//! interface 23): eight bytes for each of the first two, one for a bool, which is 0 or 1. There is
//! a length for each kind beside the one for values ([`LIST_INTS`], [`LIST_FLOATS`],
//! [`LIST_BOOLS`]), and at most one of the four isn't zero. So a body that has a list of floats
//! before it compares an index with the length for floats, and that asks two things at once:
//! whether the list is one of floats, and whether it's that long.
//!
//! - **Zero in one length doesn't say that the list is empty.** [`BUSY`] tells the two apart: it's
//!   [`FLAT`] in a list whose memory is for one of the three kinds, also while there is nothing in
//!   it, and zero in one of values.
//! - A body may write an item of the list's kind over another. It may put one behind the last where
//!   there is room, which [`LIST_ROOM`] counts in items of that kind, if there is one already. The
//!   first item of an empty list is the runtime's to put: it chooses by it how the items lie.
//! - Whatever else changes such a list may make it one of values, where it lies or elsewhere. Then
//!   nothing is where a body last saw it. A helper may do that which looks for its values and says
//!   where they are. No builtin does that says it changes nothing, no comparison, and nothing that
//!   makes a text or a new list out of it.
//! - No list of values becomes one of these but an empty one, by its first item.
//!
//! **Nobody has a list or a map open while native code runs** (since
//! interface 13): `busy` is zero in every one that a body can reach, or [`FLAT`], when it
//! is entered and when whatever it called has returned. So a body need not
//! ask. The runtime keeps to it by the way it is built. What runs a script's
//! function takes the interpreter to itself, and a function that has a list
//! or a map open never has that to give; what a helper opened it has closed
//! when it returns; and nothing that is dropped runs any code of a script's. A
//! program with cig built in that has native code run keeps to it as well: it
//! calls no function of a script's while it holds a borrow of a list or a map.
//!
//! **Who holds this true.** The parts that are cig's own types are held at
//! compile time, beside those types: the blocks of lists and of maps are, since
//! interface 16, and a text's is ([`mod@text`](crate::text)). The rest is laid out
//! by Rust's library, which promises none of it: where a counted pointer keeps its
//! count, and where a cell has its value. So nothing rests on its word. Before the
//! runtime lets machine code run it makes a variable that is shared and holds its
//! block to these constants. It has to begin with the count, which goes up with one
//! holder more and down again ([`counts`]): that is so for a function, a builtin, a
//! module and a chain as well then, which are counted pointers too. And it has to
//! have the value where it is looked for ([`shares`]). A program whose runtime was
//! laid out otherwise runs on its bytecode.

use core::mem::size_of;
use std::rc::Rc;

/// Where a block says how many values hold it: a word, for every kind of
/// value from [`value::OWNS`](crate::value::OWNS) on.
pub const COUNT: usize = 0;

/// Where a list's or a map's block has four bytes that are zero while nobody
/// reads or changes what is in it. No body meets another number there: it is
/// for a build that looks after itself to see that this is so.
pub const BUSY: usize = 8;

/// Where it has two bytes that say how many functions hold it that captured it. They aren't in
/// [`COUNT`]. A body has no use for this: it hands the last of the others to the runtime, which
/// asks for them.
pub const FUNCTIONS: usize = 12;

/// Where it has its state: two bytes, right in front of a list's address.
pub const STATE: usize = 14;

/// The bit of a list's state that says that a loop walks this list itself, and not a
/// copy: before the list is changed, the loop gets a copy of the items.
pub const WALKED: u16 = 1;

/// The bit of a list's state that says that the items belong to another list, one that
/// is walked: this is the head by which the loop finds them.
pub const LENDS: u16 = 1 << 1;

/// The bits of the state that say that something has to be done before a change. Who set one is
/// among those that [`BUSY`] counts, so that is what is asked for.
pub const BEFORE_A_CHANGE: u16 = WALKED | LENDS;

/// The bit that says that nothing lies in it but null, bools, numbers and texts, so that nothing
/// in it leads to a list or a map. (A chain can: its steps are functions.) Where it's zero, nobody
/// has said so: whoever makes a block needn't know. Nobody sets it yet.
pub const LEAF: u16 = 1 << 2;

/// The bit that says that the block stands on the runtime's list of those that may be held by
/// nobody but themselves. Nobody sets it yet.
pub const WRITTEN: u16 = 1 << 3;

/// The bit of a list's state that says that places in front of its first item are free. The word
/// right in front of that says how many.
pub const GONE: u16 = 1 << 4;

/// The two bits of a list's state that say what the memory at [`LIST_ITEMS`] is for, also while
/// there is nothing in it: values, which is none of them, or one of the next three.
pub const KIND_BITS: u16 = 0b11 << 6;

/// Whole numbers, eight bytes each.
pub const INTS: u16 = 1 << 6;

/// Floats, eight bytes each.
pub const FLOATS: u16 = 2 << 6;

/// Bools, a byte each, which is 0 or 1.
pub const BOOLS: u16 = 3 << 6;

/// What a list has at [`BUSY`] whose memory isn't for values, while nobody has it open. How many
/// read it is counted up from there. So whoever asks whether a list may be read as one of values,
/// or changed as one, finds that it may not.
pub const FLAT: i32 = i32::MIN;

/// The bits of a list's state that say how many items the block itself has room for.
pub const OWN_BITS: u16 = 0b11_1111 << OWN_SHIFT;

/// How far up in the state those bits are.
pub const OWN_SHIFT: u32 = 8;

/// Where a list's block has the address of its first item. It is an address
/// even where there is no item, and never zero.
pub const LIST_ITEMS: usize = 16;

/// Where a list's block says how many items there are, if they are values: a word.
pub const LIST_LEN: usize = 24;

/// Where a list's block says how many whole numbers there are, if the items lie as such, eight bytes
/// each, and not as values: four bytes. It's zero in every other list.
pub const LIST_INTS: usize = 32;

/// Where it says how many floats there are, if the items lie as such, eight bytes each.
pub const LIST_FLOATS: usize = 36;

/// Where it says how many bools there are, if the items lie as such, a byte each.
pub const LIST_BOOLS: usize = 40;

/// Where a list's block says how many items the memory at [`LIST_ITEMS`] has
/// room for, of the kind that it is for: four bytes. So the word at [`LIST_LEN`], which is never
/// more, has nothing in its upper half.
pub const LIST_ROOM: usize = 44;

/// Where a map's block has the word that says its shape: four bytes. The lower ones of
/// their bits are the shape ([`SHAPE_BITS`]), and the two above are [`ELSEWHERE`] and
/// [`SHAPELESS`].
///
/// So one compare answers all there is to ask. A body that knows a shape holds the whole
/// word to it. If they are the same, the map has that shape, and its first value lies at
/// [`VALUES`] in the block. And no map's word is zero, as the cell of a site is that has met
/// no map yet. If they aren't, the map may have the shape and its values elsewhere: the
/// word is compared again without [`ELSEWHERE`], and the address at [`MAP_ITEMS`] says
/// where the values lie. That one bit is taken off and not the other, or the word of a map
/// without a shape would be the zero of such a cell.
pub const SHAPE: usize = 20;

/// The bits of the word at [`SHAPE`] that are the map's shape, zero for none.
pub const SHAPE_BITS: u32 = (1 << 30) - 1;

/// The bit of the word at [`SHAPE`] that is there where the map's values lie elsewhere than in
/// its own block. The runtime sets it in the same function that moves them, and it's there
/// for as long as they are.
pub const ELSEWHERE: u32 = 1 << 30;

/// The bit of the word at [`SHAPE`] that is there where the map has no shape.
pub const SHAPELESS: u32 = 1 << 31;

/// Where a map's block has the address of its first item, as a list's has at
/// [`LIST_ITEMS`].
pub const MAP_ITEMS: usize = 32;

/// Where a map's block says how many items there are: four bytes.
pub const MAP_LEN: usize = 40;

/// Where it says how many items the memory at [`MAP_ITEMS`] has room for: two bytes,
/// right behind those.
pub const MAP_ROOM: usize = 44;

/// Where the items of a list or a map lie that has them in its own block.
pub const VALUES: usize = 48;

/// The most items that a new block has room for in itself.
pub const OWN: usize = 32;

/// A list of up to so many numbers or bools has the room that they take as values. Whoever needs
/// them so has them written over where they lie, with no memory asked for. One of more has as many
/// places of a value as they fill.
pub const FEW: usize = 4;

/// A map's item, which is a value: the bytes from one to the next.
pub const ENTRY: usize = 16;

/// Where the value begins in it.
pub const ENTRY_VALUE: usize = 0;

/// Where a function's block has the address of the function's row.
pub const ROW: usize = 16;

/// Where a function's block has what it captured: the variable itself, of a
/// function that captures one, and of one that captures several the address of
/// the first, with the others behind it.
pub const CAPTURED: usize = 64;

/// A captured variable is shared where its tag is this or more: the first that
/// no value has. Which of them it is, is Rust's to choose.
pub const SHARED: u8 = crate::value::TAG_COUNT;

/// Where the block of a shared variable has its value.
pub const SHARED_VALUE: usize = 24;

/// The first word of `held`'s block, which is its count when a counted
/// pointer lies as [`COUNT`] says.
#[inline(always)]
pub fn address_of<T>(held: &Rc<T>) -> *const u8 {
    const { assert!(size_of::<Rc<T>>() == size_of::<*const u8>()) }
    // SAFETY: a counted pointer to a sized value is one pointer wide
    // (asserted above for this `T`), and its bytes are read as a pointer.
    // Nothing is taken out of `held`, which goes on holding its block.
    unsafe { core::mem::transmute_copy::<Rc<T>, *const u8>(held) }
}

/// Whether the block `held` points to begins with the count of its holders,
/// as native code takes the block of any value that owns memory to
/// ([`COUNT`]).
pub fn counts<T>(held: &Rc<T>) -> bool {
    let block = address_of(held);
    let what = Rc::as_ptr(held).cast::<u8>();
    // The value lies behind the two counts, so the first word is one of them.
    if (what as usize).checked_sub(block as usize) != Some(2 * size_of::<usize>()) {
        return false;
    }
    let one = Rc::strong_count(held);
    // SAFETY: the 16 bytes in front of the value are the block's counts, two
    // words the library wrote when it made the block. `held` keeps the block
    // alive, and nothing writes to it while this reads.
    let first = || unsafe { block.add(COUNT).cast::<usize>().read() };
    let more = Rc::clone(held);
    let counted = first() == one + 1;
    drop(more);
    counted && first() == one
}

/// Whether a shared variable lies as native code reads one: `captured` is what
/// a closure has of it, `held` its block and `at` where that has the value.
///
/// `C` is a type of two kinds, a value and a counted pointer, in the room of a
/// value, and `captured` is of the second.
pub fn shares<C, T, V>(captured: &C, held: &Rc<T>, at: *const V) -> bool {
    use crate::value::{PAYLOAD, SIZE, TAG};
    if size_of::<usize>() != size_of::<u64>() || size_of::<C>() != SIZE {
        return false;
    }
    let block = address_of(held);
    let it = core::ptr::from_ref(captured).cast::<u8>();
    // SAFETY: `captured` is as long as a value. In that room a pointer has two
    // places, and the first has the byte by which the two kinds are told
    // apart: a value has no other byte that every value of it writes. So the
    // pointer is in the second place, and both reads are of written bytes.
    let (tag, payload) = unsafe { (it.add(TAG).read(), it.add(PAYLOAD).cast::<usize>().read()) };
    tag >= SHARED
        && payload == block as usize
        && (at as usize).checked_sub(block as usize) == Some(SHARED_VALUE)
}

#[cfg(all(test, target_pointer_width = "64"))]
mod tests {
    use super::*;
    use crate::text::Text;
    use core::cell::RefCell;

    /// What a closure has of a variable: the value, or a shared block.
    #[allow(dead_code)]
    enum Captured {
        Value(Kind),
        Shared(Rc<RefCell<Kind>>),
    }

    /// Laid out as the runtime's values are: a tag, and a word.
    #[allow(dead_code)]
    #[repr(u8)]
    enum Kind {
        Null,
        Int(u64),
        Chain(u64) = crate::value::CHAIN,
    }

    #[test]
    fn a_shared_variable_is_told_from_a_value_by_a_tag_no_value_has() {
        assert_eq!(size_of::<Captured>(), crate::value::SIZE);
        let block = Rc::new(RefCell::new(Kind::Int(7)));
        let shared = Captured::Shared(Rc::clone(&block));
        assert!(shares(&shared, &block, block.as_ptr()));
        // Each part of the answer is asked for.
        let other = Rc::new(RefCell::new(Kind::Null));
        assert!(!shares(&shared, &other, other.as_ptr()));
        assert!(!shares(
            &shared,
            &block,
            block.as_ptr().wrapping_byte_add(8)
        ));
        let value = Captured::Value(Kind::Chain(address_of(&block) as u64));
        assert!(!shares(&value, &block, block.as_ptr()));
        // A type with room for a word more has its tag somewhere else.
        assert!(!shares(&(shared, 1u64), &block, block.as_ptr()));
    }

    /// Every kind of block begins with its count, whatever is in it.
    #[test]
    fn a_block_begins_with_its_count() {
        assert!(counts(&Rc::new(5u8)));
        assert!(counts(&Rc::new([0u64; 9])));
        assert!(counts(&Rc::new(String::from("text"))));
        assert!(counts(&Rc::new(RefCell::new(Text::new("text")))));
        // A block whose value has to lie further on has its counts further on
        // as well, and is no block native code may count in.
        #[repr(align(64))]
        struct Far(#[allow(dead_code)] u8);
        assert!(!counts(&Rc::new(Far(1))));
    }
}
