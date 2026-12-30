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
//!      8     8         the runtime's own
//!     16     8  busy   zero while nobody reads or changes it      lists, maps
//!     24     8  room   how many items the memory at `items` takes
//!     32     8  items  the address of the first item
//!     40     8  len    how many items there are
//!     48     4         the runtime's own                          maps
//!     52     4  shape  the map's shape, or zero for none
//!     56     8         the runtime's own
//!
//!     16     8  row    the address of the function's row, or zero functions
//!     64    16  captured   the variable it captured, of one
//!     64     8             the address of the first, of several
//! ```
//!
//! A list's item is a value ([`value::SIZE`](crate::value::SIZE)), and so is
//! an item of a map that has a shape (since interface 13): one for each key
//! that the shape has, in the order of those keys, which are nowhere in the
//! block. An item takes [`ENTRY`] bytes, and its value begins
//! [`ENTRY_VALUE`] bytes in. A map with no shape keeps its keys beside its
//! items or all of it somewhere else, and `room`, `items` and `len` say
//! nothing of which value is under which key.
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
//!   maps of these keys have it. Until all of that is written nothing else of
//!   the runtime is asked, and the block goes nowhere. From then on it is a
//!   list or a map like any other.
//! - It writes nothing else of the block.
//!
//! **Nobody has a list or a map open while native code runs** (since
//! interface 13): `busy` is zero in every one that a body can reach, when it
//! is entered and when whatever it called has returned. So a body need not
//! ask. The runtime keeps to it by the way it is built. What runs a script's
//! function takes the interpreter to itself, and a function that has a list
//! or a map open never has that to give; what a helper opened it has closed
//! when it returns; and nothing that is dropped runs any code of a script's. A
//! program with cig built in that has native code run keeps to it as well: it
//! calls no function of a script's while it holds a borrow of a list or a map.
//!
//! **Who holds this true.** The parts that are cig's own types are held at
//! compile time, beside those types. The rest is laid out by Rust's library,
//! which promises none of it: where a counted pointer keeps its count, a
//! cell its flag, and a vector its three words. So nothing rests on its
//! word. Before the runtime lets machine code run it makes a list and a map
//! and holds their blocks to these constants ([`agrees`]), and a program
//! whose runtime was laid out otherwise runs on its bytecode.

use core::cell::RefCell;
use core::mem::size_of;
use std::rc::Rc;

/// Where a block says how many values hold it: a word, for every kind of
/// value from [`value::OWNS`](crate::value::OWNS) on.
pub const COUNT: usize = 0;

/// Where a list's or a map's block has a word that is zero while nobody
/// reads or changes what is in it. No body meets another number there: it is
/// for a build that looks after itself to see that this is so.
pub const BUSY: usize = 16;

/// Where a list's or a map's block says how many items the memory at
/// [`ITEMS`] has room for.
pub const ROOM: usize = 24;

/// Where a list's or a map's block has the address of its first item. It
/// is an address even where there is no item, and never zero.
pub const ITEMS: usize = 32;

/// Where a list's or a map's block says how many items there are.
pub const LEN: usize = 40;

/// Where a map's block has its shape: four bytes, zero for none.
pub const SHAPE: usize = 52;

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

/// The address of `held`'s block, as native code has it, and the holder that
/// `held` was goes with it: whoever has the address holds the block from here
/// on. It is let go of like any other once machine code has written it to a
/// register, a list or a map, with the tag of its kind.
#[inline(always)]
pub fn given_up<T>(held: Rc<T>) -> u64 {
    let block = address_of(&held);
    core::mem::forget(held);
    block as u64
}

/// Whether the block `held` points to begins with the count of its holders,
/// as native code takes the block of any value that owns memory to
/// ([`COUNT`]).
pub fn counts<T>(held: &Rc<T>) -> bool {
    let block = address_of(held);
    let what = Rc::as_ptr(held).cast::<u8>();
    // The value lies behind the two counts, so the first word is one of them.
    if (what as usize).checked_sub(block as usize) != Some(BUSY) {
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

/// Whether the block of `held`, a list or a map, lies as this module says:
/// its count, its flag, and the vector of its items, which is the first
/// thing in `T`. `items` is what that vector says of itself: the address of
/// its first item, how many it has room for, and how many it has.
///
/// The answer is worth most for a vector whose three words differ, and
/// differ from the count. Nothing is changed. A `held` that somebody reads or
/// changes just now is not as it should be, and the answer is `false`.
pub fn agrees<T>(held: &Rc<RefCell<T>>, items: (*const u8, usize, usize)) -> bool {
    const VECTOR: usize = 3 * size_of::<u64>();
    if size_of::<usize>() != size_of::<u64>()
        || size_of::<T>() < VECTOR
        || size_of::<RefCell<T>>() != size_of::<T>() + size_of::<u64>()
    {
        return false;
    }
    let block = address_of(held);
    let what = held.as_ptr().cast::<u8>().cast_const();
    // The flag is the one word of the cell that is not `T`'s: in front of it.
    if (what as usize).checked_sub(block as usize) != Some(ROOM) || !counts(held) {
        return false;
    }
    // SAFETY: `at` is one of the constants from `BUSY` to `LEN`. The word at
    // `BUSY` is the cell's flag: the block's 16 bytes of counts end there
    // (`counts`), `T` begins eight bytes on, and the cell has no other byte.
    // The three behind it are the first 24 bytes of `T`, a vector: three
    // words, each written when the vector was made. `held` keeps the block
    // alive, and nothing writes to it while this reads.
    let word = |at: usize| unsafe { block.add(at).cast::<usize>().read() };
    let quiet = word(BUSY) == 0;
    let read = held.try_borrow().is_ok_and(|_reading| word(BUSY) != 0);
    let changed = held.try_borrow_mut().is_ok_and(|_changing| word(BUSY) != 0);
    let (first, room, len) = items;
    quiet
        && read
        && changed
        && word(ITEMS) == first as usize
        && word(ROOM) == room
        && word(LEN) == len
}

/// Whether the block of `held`, a map, has its shape where native code reads it
/// ([`SHAPE`]). `shape` is the word the runtime reads it from.
pub fn says_shape<T>(held: &Rc<RefCell<T>>, shape: *const u32) -> bool {
    (shape as usize).checked_sub(address_of(held) as usize) == Some(SHAPE)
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

    fn list(room: usize, items: &[[u64; 2]]) -> Rc<RefCell<Vec<[u64; 2]>>> {
        let mut made = Vec::with_capacity(room);
        made.extend_from_slice(items);
        Rc::new(RefCell::new(made))
    }

    fn said(list: &Rc<RefCell<Vec<[u64; 2]>>>) -> (*const u8, usize, usize) {
        let items = list.borrow();
        (items.as_ptr().cast(), items.capacity(), items.len())
    }

    /// The library this crate is built with lays a counted cell of a vector
    /// out as the constants say. Where this fails, machine code does not run
    /// and no result is wrong: the constants have to follow the library.
    #[test]
    fn a_vector_in_a_counted_cell_lies_as_the_constants_say() {
        let one = list(7, &[[1, 2], [3, 4], [5, 6]]);
        let _two = Rc::clone(&one);
        assert!(agrees(&one, said(&one)));
        assert!(agrees(&list(0, &[]), (8 as *const u8, 0, 0)));
    }

    /// Each part of the answer is asked for: with one of them wrong it is no.
    #[test]
    fn one_word_that_differs_is_no_agreement() {
        let one = list(7, &[[1, 2], [3, 4], [5, 6]]);
        let (first, room, len) = said(&one);
        assert!(agrees(&one, (first, room, len)));
        assert!(!agrees(&one, (first.wrapping_add(16), room, len)));
        assert!(!agrees(&one, (first, room + 1, len)));
        assert!(!agrees(&one, (first, room, len + 1)));
        assert!(!agrees(&one, (first, len, room)));
        let reading = one.borrow();
        assert!(!agrees(&one, (first, room, len)));
        drop(reading);
        let changing = one.borrow_mut();
        assert!(!agrees(&one, (first, room, len)));
        drop(changing);
        assert!(agrees(&one, (first, room, len)));
        // What is no vector in a cell of one word more than itself.
        assert!(!agrees(&Rc::new(RefCell::new(5u64)), (first, room, len)));
    }

    /// A map's shape is one word of its own block, and no other word is.
    #[test]
    fn a_shape_is_the_word_at_its_place_in_the_maps_own_block() {
        #[allow(dead_code)]
        #[repr(C)]
        struct Map {
            row: Vec<[u64; 2]>,
            kind: u8,
            shape: u32,
        }
        let made = || {
            Rc::new(RefCell::new(Map {
                row: Vec::new(),
                kind: 1,
                shape: 7,
            }))
        };
        let word = |map: &Rc<RefCell<Map>>| -> *const u32 { &map.borrow().shape };
        let (one, other) = (made(), made());
        assert!(says_shape(&one, word(&one)));
        assert!(!says_shape(&one, word(&one).wrapping_sub(1)));
        assert!(!says_shape(&one, word(&one).wrapping_add(1)));
        assert!(!says_shape(&one, word(&other)));
    }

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

    /// A block that is given up is held once, by whoever has its address, and
    /// lies as native code takes it to: empty, with the room it was made with.
    #[test]
    fn a_block_that_is_given_up_is_its_address_and_one_holder() {
        let made = list(3, &[]);
        let what = Rc::as_ptr(&made);
        let block = given_up(made) as usize as *const u8;
        // SAFETY: the list was given up a line ago, so its block is held once and
        // nobody else reads or writes it. The words are the ones `agrees` asks for.
        let word = |at: usize| unsafe { block.add(at).cast::<usize>().read() };
        assert_eq!([COUNT, BUSY, ROOM, LEN].map(word), [1, 0, 3, 0]);
        assert_eq!(what as usize - block as usize, BUSY);
        // SAFETY: `what` came from a counted pointer whose one holder is taken
        // back here, once.
        let made = unsafe { Rc::from_raw(what) };
        assert_eq!((Rc::strong_count(&made), made.borrow().len()), (1, 0));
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
