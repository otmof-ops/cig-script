// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! [`Held`]: the counted pointer of a list and of a map, and the block it
//! points to.
//!
//! A list or a map is one block that every value of it points to. The block
//! begins with a head of 48 bytes, and the values lie behind it:
//!
//! ```text
//! offset  size
//!      0     8  count     how many `Held`s hold the block
//!      8     4  busy      zero while nobody reads or changes what is in it, how
//!                         many read it, or less than zero: somebody changes it
//!     12     2  captured  how many functions hold it that aren't in `count`
//!     14     2  state     bits: see below
//!
//!     16     8  items     the address of the first value               a list
//!     24     8  len       how many values there are
//!     32    12            zero
//!     44     4  room      how many the memory at `items` takes
//!
//!     16    16            what a map has beside its values              a map
//!     32     8  items
//!     40     4  len
//!     44     2  room
//!     46     2  own       how many the block itself has room for
//!
//!     48  16 each         the values                              both of them
//! ```
//!
//! (Where a pointer is 32 bits it has four bytes behind it, and so has the count. So all of it
//! lies at the same places.)
//!
//! Whoever wants a value goes to `items`, wherever that is. It
//! is in the block itself as long as the values fit there. The one that doesn't
//! takes them all to memory of their own, a `Vec`'s, and there they stay: the
//! room behind the head isn't used again.
//!
//! **A list's state** says how many values the block has room for (`OWN_BITS`), and whether
//! places in front of the first value are free (`GONE`). It belongs to the row, and lies right in
//! front of its address. Two say what kind of thing the items are (7). The others say what is in
//! the list, and what has to be done before it is changed. All of them have a name
//! (`cig_native::block`). Nobody sets one of those yet. Two are about changes:
//!
//! - `WALKED`: a loop walks this list itself, and not a copy of it. Whoever is about
//!   to change the list gives the loop its own copy of the items first.
//! - `LENDS`: this is the head by which such a loop finds the items. They belong to
//!   the list that is walked, and this one neither changes nor drops them.
//!
//! **Whoever sets one counts as a reader too, for as long as it is set.** So `busy`
//! alone says whether a block may be changed. Where it isn't zero there is one door,
//! [`make_plain`], and that one looks at the state. A list whose items don't lie as values has
//! `busy` below zero for that, so whoever wants to read them as values comes to the door too.
//!
//! **All that is `unsafe` about lists and maps is in this file.** It rests on
//! this:
//!
//! 1. **A `Held` points to a block that is there.** Its pointer came from the
//!    allocator for the layout that [`layout`] says, and the whole head was
//!    written before anybody got it ([`New::with_room`]). The count is the
//!    number of `Held`s: one more is counted before it is made
//!    ([`Held::clone`]), and one that is dropped is taken off. The one that
//!    finds none left takes the block apart, once ([`last`]).
//! 2. **The count can't come round to zero under a holder.** It is as wide as an
//!    address, so memory is full of `Held`s long before. Only ones that are
//!    forgotten could fill it, and the clone that would ends the process, as
//!    `Rc`'s does.
//! 3. **What is in a block is borrowed by one who changes it or by any number who
//!    read it.** Outside this file nobody gets at it but through [`Reading`] and
//!    [`Changing`], which are made when `busy` allows it and put it back when
//!    they are dropped, and through [`New`] and [`Held::get_mut`], where there is
//!    one holder and that one is borrowed. A guard that is forgotten leaves
//!    `busy` as it is, and then the block can't be borrowed the other way any
//!    more. Guards borrow the `Held` they are of, so a block lives longer than
//!    they do. And whoever gets a block to change gets a plain one.
//! 4. **A [`Row`] stays where it was made.** It has to while its values lie in
//!    its own block: it has their address, and they wouldn't come along. So a
//!    `Row` ends in a slice. That one has no bytes, but with it nobody knows the
//!    row's size when cig is compiled, and of such a thing safe code can have
//!    references only: it can't move one, swap two, or put one in another's
//!    place, nor the [`Part`] it is in.
//! 5. **A row's numbers are true.** The first `len` values at `items` are there,
//!    `len` is no more than `room`, and `items` is one of three: the place right
//!    behind the row, where the block has room for `own` values and `room` is
//!    `own`; the memory of a `Vec`, `gone` places behind its beginning, that has room
//!    for `gone` and `room` values together; or, with no room at all, an address that
//!    nobody reads. The `gone` places are the row's and free: what lay in them was taken
//!    out. If there are any, the last of them says how many ([`OfAList::gone`]).
//!    [`Row::insert`] puts a value in that one, and only
//!    [`Row::take_with_room`] and [`Row::goes_back`] go to the first, where the memory
//!    begins: whoever wants it whole gets it from there. The numbers are written in this
//!    file only, and
//!    are true again before anything runs that isn't in it. Room is made in one
//!    place ([`Row::make_room`]), and who comes back from there has what was asked
//!    for: a row whose numbers are too narrow to say it refuses there. And a map says
//!    beside its values whether they lie in its block, because machine code goes by that
//!    (`cig_native::block::ELSEWHERE`). So both, what a map has beside its values and its
//!    row, are this file's own. There is one function by which the row gets room,
//!    [`Part::moving`], and that says it in the same breath. And nobody gets what is beside
//!    the values to change it, or another map's could be put in its place.
//! 6. **One thread.** `Held` has a raw pointer in it and is neither `Send` nor
//!    `Sync`. So the count, `busy` and `state` are numbers like any other.
//! 7. **A list whose items lie as such is no list of values to anybody.** Whole numbers, floats
//!    and bools can lie by themselves ([`Flat`]). The state says of which kind the items are
//!    (`KIND_BITS`), the length of that kind how many there are, and the one for values is zero.
//!    `room` and the places that are free in front count such items, and both together are as much
//!    memory as some number of values takes: it came from the allocator for so many values, or is
//!    the block's own. `busy` rests at `cig_native::block::FLAT` for as long as the list is one of
//!    these, also while it's empty. So nobody gets its [`Row`] as it is: who asks for that finds the
//!    door, and behind it the list is one of values. Who wants to see the items as they lie, and
//!    change nothing by it, has [`Held::look`], and whoever puts one there or takes one out has a
//!    door for that. What those do with the row is in this file, and calls nothing of anybody's.

use crate::drops;
use crate::shape::{AMap, Has, OwnKeys, Table};
use crate::value::{AList, Real, Value};
use cig_native::block;
use cig_native::tagset::Lists;
use std::alloc::{alloc, dealloc, handle_alloc_error, realloc, Layout};
use std::cell::Cell;
use std::marker::PhantomData;
use std::mem::{align_of, size_of, ManuallyDrop};
use std::ops::{Deref, DerefMut};
use std::ptr::NonNull;

/// The most values that lie in the block itself. Whoever is made with more has them
/// in memory of their own from the start, which can be made longer where it is.
pub const OWN: usize = 32;

/// A list of up to so many numbers has the room that they take as values. Whoever needs them so has
/// them written over where they lie ([`Held::made_plain`]), with no memory asked for, and a pair out of
/// a function that nobody compiled comes to such a one in every turn. As values they took as much.
const FEW: usize = block::FEW;

/// Whose row it is, and so how its numbers lie: a list's, or a map's. (They are called by how
/// wide the number is that says how many values there are.)
///
/// There are these two and no others: what a row does rests on what they say.
pub trait Width: 'static + ours::Ours + Sized {
    type Numbers: Numbers;
    /// How many items a row has that lie as such, if it's for those and not for values (7).
    #[inline(always)]
    fn such_items(_: &Row<Self>) -> Option<usize> {
        None
    }
    /// A row whose items lie as such has them as values from here on.
    fn is_plain_now(_: &mut Row<Self>) {}
    /// If its items lie as such, elsewhere than in the block: they are gone, and their memory is
    /// given back.
    #[inline(always)]
    fn gives_back_such_memory(_: &mut Row<Self>) -> bool {
        false
    }
}

impl Width for usize {
    type Numbers = OfAList;

    #[inline(always)]
    fn such_items(row: &Row<usize>) -> Option<usize> {
        let [ints, floats, bools] = row.head.flat;
        (row.kind() != 0).then_some((ints | floats | bools) as usize)
    }

    fn is_plain_now(row: &mut Row<usize>) {
        row.is_plain_now();
    }

    #[inline(always)]
    fn gives_back_such_memory(row: &mut Row<usize>) -> bool {
        // (Whole numbers and floats are as large as each other.)
        match row.kind() {
            0 => return false,
            block::BOOLS => Lies::<u8>(row, PhantomData).gives_memory_back(),
            _ => Lies::<i64>(row, PhantomData).gives_memory_back(),
        }
        row.head.flat = [0; 3];
        true
    }
}

impl Width for u32 {
    type Numbers = OfAMap;
}

mod ours {
    pub trait Ours {}
    impl Ours for usize {}
    impl Ours for u32 {}
    pub trait Lies {}
    impl Lies for i64 {}
    impl Lies for f64 {}
    impl Lies for u8 {}
}

/// What a block is for: a list, or a map. Whatever it has beside its values, they are
/// found: [`New::with_room`] asks where they begin when it is compiled.
pub trait Kind: 'static {
    /// What there is beside the values.
    type Beside: Default;
    /// The state of a map's block, which lies in front of what it has beside its values. A
    /// list's is the row's own, and it has nothing there.
    type State: Default;
    /// How its row's numbers lie.
    type Width: Width;
    /// The values lie elsewhere than in the block from here on. A kind that says so beside
    /// them does it here. ([`Part::moving`] calls this, and nobody else.)
    #[inline(always)]
    fn values_moved(_: &mut Self::Beside) {}
    /// Whether the two halves of a block go together, where the kind has a say in that.
    /// Asked in a build that checks, where a block of another kind becomes one of this.
    fn go_together(_: &Part<Self>) -> bool
    where
        Self: Sized,
    {
        true
    }
}

// ----- a row of values ----------------------------------------------------------

/// A row's numbers, and where its values lie.
pub trait Numbers: Sized {
    /// The most values that a row can say it has, or has room for.
    const MOST: usize;
    /// Places in front of the first value can be free.
    const HAS_GONE: bool;
    /// No values, and room for `own` at `items`, right behind the head.
    fn new(items: NonNull<Value>, own: usize) -> Self;
    fn items(&self) -> NonNull<Value>;
    /// How many values there are.
    fn many(&self) -> usize;
    /// How many the memory at `items` takes.
    fn room(&self) -> usize;
    /// There are as many as that.
    fn is_full(&self) -> bool;
    /// How many values the block has room for.
    fn own(&self) -> usize;
    fn lie_at(&mut self, items: NonNull<Value>);
    /// `len` is no more than [`Numbers::MOST`], and neither is `room`.
    fn has_len(&mut self, len: usize);
    fn has_room(&mut self, room: usize);
    /// How many places are free in front of the first value. There are none where the
    /// values lie in the block, or where there is no room for any.
    fn gone(&self) -> usize;
    /// So many are free there from here on. With `gone` above zero the values lie in a `Vec`'s
    /// memory already, that many places behind its beginning.
    fn has_gone(&mut self, gone: usize);
    /// Somebody wants room for more than [`Numbers::MOST`].
    fn too_many(room: usize) -> !;
}

/// A list's numbers. Its state is one of them, since it says how much room the block has, and
/// lies in the two bytes in front of the address.
///
/// (With no gap between those, nothing of this has to lie at more than an even address, as far as
/// anybody is told. It does: the head begins at a multiple of eight, and so do its words.)
#[repr(C, packed(2))]
pub struct OfAList {
    state: Cell<u16>,
    items: NonNull<Value>,
    _wide: [u8; WIDE],
    len: u64,
    /// How many whole numbers, floats or bools it has, if they lie as such and not as values (7).
    flat: [u32; 3],
    room: u32,
}

/// What a pointer has behind it where it isn't as wide as a word of native code's.
const WIDE: usize = 8 - size_of::<usize>();

const _: () = assert!(OWN <= (block::OWN_BITS >> block::OWN_SHIFT) as usize);

// As many values as a list can say take no more than memory can have.
#[cfg(target_pointer_width = "64")]
const _: () = assert!(OfAList::MOST <= isize::MAX as usize / size_of::<Value>());

impl Numbers for OfAList {
    const MOST: usize = u32::MAX as usize;
    const HAS_GONE: bool = true;

    #[inline(always)]
    fn new(items: NonNull<Value>, own: usize) -> OfAList {
        debug_assert!(own <= OWN);
        OfAList {
            state: Cell::new((own as u16) << block::OWN_SHIFT),
            items,
            _wide: [0; WIDE],
            len: 0,
            flat: [0; 3],
            room: own as u32,
        }
    }

    #[inline(always)]
    fn items(&self) -> NonNull<Value> {
        self.items
    }

    #[inline(always)]
    fn many(&self) -> usize {
        self.len as usize
    }

    #[inline(always)]
    fn room(&self) -> usize {
        self.room as usize
    }

    /// (Neither number is more than four bytes say. So that's all that is compared, where one of
    /// them lies.)
    #[inline(always)]
    fn is_full(&self) -> bool {
        self.len as u32 == self.room
    }

    #[inline(always)]
    fn own(&self) -> usize {
        usize::from((self.state.get() & block::OWN_BITS) >> block::OWN_SHIFT)
    }

    #[inline(always)]
    fn lie_at(&mut self, items: NonNull<Value>) {
        self.items = items;
    }

    #[inline(always)]
    fn has_len(&mut self, len: usize) {
        debug_assert!(len <= Self::MOST);
        self.len = len as u64;
    }

    #[inline(always)]
    fn has_room(&mut self, room: usize) {
        debug_assert!(room <= Self::MOST);
        self.room = room as u32;
    }

    /// The last of the places that are free says how many they are, in the word right in front of
    /// the first value.
    #[inline(always)]
    fn gone(&self) -> usize {
        if self.state.get() & block::GONE == 0 {
            return 0;
        }
        // SAFETY: there is a free place in front of the first value (5), and whoever said so
        // wrote this word in it.
        unsafe { self.items.cast::<u64>().sub(1).read() as usize }
    }

    #[inline(always)]
    fn has_gone(&mut self, gone: usize) {
        let state = self.state.get_mut();
        if gone == 0 {
            *state &= !block::GONE;
            return;
        }
        *state |= block::GONE;
        // SAFETY: so many places are free in front of the first value, says whoever calls this.
        // They are the row's (5), and as large and aligned as a value. The last eight bytes of
        // the last one are these.
        unsafe { self.items.cast::<u64>().sub(1).write(gone as u64) };
    }

    /// So many take 64 GB: it's what a script is told whose list doesn't fit into memory.
    fn too_many(room: usize) -> ! {
        no_room(room)
    }
}

/// A map's numbers. Its row has a few values at most (`crate::shape::RECORD`) and says so in less.
///
/// (The number that is read and written with every value has four bytes. A processor
/// hands one of two on from a store to the next load less quickly.)
#[repr(C, align(8))]
pub struct OfAMap {
    items: NonNull<Value>,
    _wide: [u8; WIDE],
    len: u32,
    room: u16,
    own: u16,
}

/// No place in front of a map's values is ever free: there are a few, and they are moved.
impl Numbers for OfAMap {
    const MOST: usize = u16::MAX as usize;
    const HAS_GONE: bool = false;

    #[inline(always)]
    fn new(items: NonNull<Value>, own: usize) -> OfAMap {
        debug_assert!(own <= OWN);
        OfAMap {
            items,
            _wide: [0; WIDE],
            len: 0,
            room: own as u16,
            own: own as u16,
        }
    }

    #[inline(always)]
    fn items(&self) -> NonNull<Value> {
        self.items
    }

    #[inline(always)]
    fn many(&self) -> usize {
        self.len as usize
    }

    #[inline(always)]
    fn room(&self) -> usize {
        usize::from(self.room)
    }

    #[inline(always)]
    fn is_full(&self) -> bool {
        self.len == u32::from(self.room)
    }

    #[inline(always)]
    fn own(&self) -> usize {
        usize::from(self.own)
    }

    #[inline(always)]
    fn lie_at(&mut self, items: NonNull<Value>) {
        self.items = items;
    }

    #[inline(always)]
    fn has_len(&mut self, len: usize) {
        debug_assert!(len <= Self::MOST);
        self.len = len as u32;
    }

    #[inline(always)]
    fn has_room(&mut self, room: usize) {
        debug_assert!(room <= Self::MOST);
        self.room = room as u16;
    }

    #[inline(always)]
    fn gone(&self) -> usize {
        0
    }

    #[inline(always)]
    fn has_gone(&mut self, gone: usize) {
        debug_assert!(gone == 0);
    }

    /// (A map of so many is a table, whose values lie elsewhere.)
    fn too_many(room: usize) -> ! {
        panic!("a row that can't say {room}")
    }
}

/// Values one after the other, which are read and changed as a slice, and which
/// more can be put to: a `Vec` whose values lie right behind it while there is
/// room. There is none but in a block ([`Held`]), and it can't be moved (4).
#[repr(C)]
pub struct Row<N: Width> {
    head: N::Numbers,
    _stays: [()],
}

impl<N: Width> Row<N> {
    /// How many values it takes where they lie.
    #[inline(always)]
    pub fn capacity(&self) -> usize {
        self.head.room()
    }

    /// The most values it can say it has.
    const MOST: usize = <N::Numbers as Numbers>::MOST;

    /// Whether the values lie in the block itself.
    #[inline(always)]
    fn is_own(&self) -> bool {
        // Where the block has no room, what lies behind it is somebody else's, and
        // could be this row's `Vec`.
        self.head.own() > 0 && self.lies_behind()
    }

    /// Whether the first value lies right behind the head, or would if there were one.
    #[inline(always)]
    pub(crate) fn lies_behind(&self) -> bool {
        let behind = std::ptr::from_ref(self)
            .cast::<u8>()
            .wrapping_add(size_of::<N::Numbers>());
        std::ptr::eq(self.head.items().as_ptr().cast(), behind)
    }

    /// `value` behind the others.
    #[inline(always)]
    pub fn push(&mut self, value: Value) {
        if let Err(value) = self.push_in_room(value) {
            self.push_elsewhere(value);
        }
    }

    /// `value` behind the others, if there is room for it where they lie. Otherwise it
    /// is given back.
    #[inline(always)]
    pub fn push_in_room(&mut self, value: Value) -> Result<(), Value> {
        if self.head.is_full() {
            return Err(value);
        }
        let len = self.head.many();
        // SAFETY: there is room for more than `len` values at `items`, and no value
        // of this row lies behind the first `len` (5).
        unsafe { self.head.items().as_ptr().add(len).write(value) };
        // No more than the room, which the row can say.
        self.head.has_len(len + 1);
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn push_elsewhere(&mut self, value: Value) {
        self.push_with_more_room(value);
    }

    /// `value` behind the others, for which there is no room where they lie.
    #[inline(always)]
    fn push_with_more_room(&mut self, value: Value) {
        self.reserve(1);
        self.push(value);
    }

    /// `n` values behind the others, which `value` gives by their number, in one go: how
    /// many there are is written when all of them are there. `None` where `value` has
    /// none to give, and those that came before stay.
    #[inline(always)]
    pub fn fill(&mut self, n: usize, mut value: impl FnMut(usize) -> Option<Value>) -> Option<()> {
        /// Says how many there are, also when `value` fails.
        struct Filled<'r, N: Width>(&'r mut Row<N>, usize);
        impl<N: Width> Drop for Filled<'_, N> {
            #[inline(always)]
            fn drop(&mut self) {
                self.0.head.has_len(self.1);
            }
        }
        self.reserve_exact(n);
        let (first, len) = (self.head.items().as_ptr(), self.len());
        let mut filled = Filled(self, len);
        for at in 0..n {
            let value = value(at)?;
            // SAFETY: room was made for `n` values behind the ones that were there, and
            // `filled` has the row, so nothing of it changes meanwhile but this (5).
            unsafe { first.add(filled.1).write(value) };
            filled.1 += 1;
        }
        Some(())
    }

    /// The room for `more` values and for some that may follow them, as a `Vec`
    /// makes it when it grows: twice what there is, and no less than four. Where the row
    /// can't say so much, as much as it can, if that is enough for `more`.
    #[inline]
    fn room_for(&self, more: usize) -> usize {
        let least = self.len().saturating_add(more);
        let some = self.len().saturating_add(more.max(self.len())).max(4);
        some.min(Self::MOST).max(least)
    }

    /// The last value, taken out.
    #[inline(always)]
    pub fn pop(&mut self) -> Option<Value> {
        let last = self.head.many().checked_sub(1)?;
        self.head.has_len(last);
        // SAFETY: it was the last of the values that are there (5), and is none of
        // this row's any more.
        Some(unsafe { self.head.items().as_ptr().add(last).read() })
    }

    /// `value` at the place `at`, and those from there on one further.
    ///
    /// # Panics
    ///
    /// Where the row ends before `at`.
    pub fn insert(&mut self, at: usize, value: Value) {
        let len = self.len();
        assert!(at <= len, "a place past the end");
        if at < len / 2 && (self.head.gone() > 0 || len > OWN && self.makes_places_in_front()) {
            let gone = self.head.gone();
            // SAFETY: there is a free place in front of the first value (5), and it's the first
            // one's from here on, with a value in it. (What that place said was read above.)
            unsafe {
                let first = self.head.items().sub(1);
                self.head.lie_at(first);
                first.write(value);
            }
            self.head.has_len(len + 1);
            self.head.has_room(self.capacity() + 1);
            self.head.has_gone(gone - 1);
            return self[..=at].rotate_left(1);
        }
        self.push(value);
        self[at..].rotate_right(1);
    }

    /// The value at the place `at`, taken out, and those behind it one nearer.
    ///
    /// # Panics
    ///
    /// Where there is no such place.
    pub fn remove(&mut self, at: usize) -> Value {
        let len = self.len();
        if at < len / 2 && <N::Numbers as Numbers>::HAS_GONE && !self.is_own() {
            // The ones in front of it are fewer than those behind it: they go one further, and
            // the row begins behind the place that is free then. There are two values at least,
            // so there is still room for one.
            self[..=at].rotate_right(1);
            let (first, gone) = (self.head.items(), self.head.gone());
            // SAFETY: the first value is there, and another behind it (5). It's none of this
            // row's any more, which begins at the next.
            let value = unsafe {
                self.head.lie_at(first.add(1));
                first.read()
            };
            self.head.has_len(len - 1);
            self.head.has_room(self.capacity() - 1);
            // Its place is free, and says so.
            self.head.has_gone(gone + 1);
            return value;
        }
        self[at..].rotate_left(1);
        self.pop().unwrap_or(Value::Null)
    }

    /// No more than the first `n` values.
    pub fn truncate(&mut self, n: usize) {
        while self.len() > n {
            drop(self.pop());
        }
    }

    /// No values. The room stays.
    pub fn clear(&mut self) {
        self.truncate(0);
    }

    /// The address of the first value's place, for machine code that puts one behind the others
    /// ([`cig_native::Helpers::make_room`]).
    pub(crate) fn items_lie_at(&self) -> u64 {
        self.head.items().as_ptr() as usize as u64
    }

    /// Room for `more` values, and for some that may follow them.
    #[inline(always)]
    pub fn reserve(&mut self, more: usize) {
        if self.capacity() - self.len() < more && !(self.head.gone() > 0 && self.goes_back(more)) {
            self.make_room(self.room_for(more));
        }
    }

    /// Room for `more` values and for none behind them, if it has to be made.
    #[inline(always)]
    pub fn reserve_exact(&mut self, more: usize) {
        if self.capacity() - self.len() < more && !(self.head.gone() > 0 && self.goes_back(more)) {
            self.make_room(self.len().saturating_add(more));
        }
    }

    /// The values go back to where the row's memory begins, if that makes room for `more`:
    /// for one that has free places in front. `false`, with nothing moved, if not.
    ///
    /// At least half as many are free then as there are values. So a value is moved no more
    /// than twice for each that was taken out in front, whatever a queue does.
    #[cold]
    #[inline(never)]
    fn goes_back(&mut self, more: usize) -> bool {
        let (len, gone) = (self.len(), self.head.gone());
        let room = self.capacity() + gone;
        if gone < len / 2 || room - len < more {
            return false;
        }
        // SAFETY: the row's memory begins `gone` places in front of the first value, and has
        // room for `room` from there on (5). So the first `len` places there are in it, as
        // the values are now. Where the two overlap they are moved as one. Nobody has the
        // values meanwhile, and the numbers are true again before anything else runs.
        unsafe {
            let from = self.head.items();
            let to = from.sub(gone);
            std::ptr::copy(from.as_ptr(), to.as_ptr(), len);
            self.head.lie_at(to);
            self.head.has_room(room);
            self.head.has_gone(0);
            left_behind(to.add(len).as_ptr(), gone);
        }
        #[cfg(test)]
        MOVED.with(|n| n.set(n.get() + len));
        true
    }

    /// Free places in front of the first value, for who puts one there and may put more: the
    /// values go to the middle of their memory, which has room for half as many more at least.
    /// (With all the free places at one end, a list that is used at both would move at every
    /// few turns, however long it is.) `false`, with nothing moved, for the few that would fit
    /// in a block: those are moved each time.
    #[cold]
    #[inline(never)]
    fn makes_places_in_front(&mut self) -> bool {
        let len = self.len();
        if len <= OWN || !<N::Numbers as Numbers>::HAS_GONE {
            return false;
        }
        debug_assert!(self.head.gone() == 0 && !self.is_own());
        self.reserve(len / 2);
        let free = (self.capacity() - len) / 2;
        // SAFETY: so many don't lie in a block, and no place is free in front of them: the
        // row's memory begins at the first value, and there is room for `free` behind the
        // last (5). So the places they go to are in it. Where the two overlap they are moved
        // as one, and the numbers are true again before anything else runs.
        unsafe {
            let from = self.head.items();
            let to = from.add(free);
            std::ptr::copy(from.as_ptr(), to.as_ptr(), len);
            self.head.lie_at(to);
            left_behind(from.as_ptr(), free);
        }
        self.head.has_room(self.capacity() - free);
        self.head.has_gone(free);
        #[cfg(test)]
        MOVED.with(|n| n.set(n.get() + len));
        true
    }

    /// How many places are free in front of the first value.
    #[cfg(test)]
    pub(crate) fn gone(&self) -> usize {
        self.head.gone()
    }

    /// Room for `room` values, which is more than there is: elsewhere, and for good.
    ///
    /// **Who comes back from here has the room.** All that put a value behind the last one
    /// rest on it and don't ask again. So it is asked here, for all of them.
    ///
    /// # Panics
    ///
    /// Where the row can't say that it has room for so many, or there is no memory for
    /// them. The values that are here stay as they are.
    #[cold]
    #[inline(never)]
    fn make_room(&mut self, room: usize) {
        if room > Self::MOST {
            N::Numbers::too_many(room);
        }
        if self.capacity() == 0 {
            // `[]` and its first item, more often than not.
            self.adopt(&mut ManuallyDrop::new(Vec::with_capacity(room)));
        } else if self.is_own() {
            let mut all = ManuallyDrop::new(self.take_out_of_the_block(room));
            self.adopt(&mut all);
        } else {
            let mut all = ManuallyDrop::new(self.take_with_its_memory());
            #[cfg(test)]
            MOVED.with(|n| n.set(n.get() + all.len()));
            let more = room - all.len();
            let made = all.try_reserve_exact(more);
            // The values are this row's again, whether there is more room now or not.
            self.adopt(&mut all);
            if made.is_err() {
                no_room(room);
            }
        }
        assert!(self.capacity() >= room, "less room than was asked for");
    }

    /// Room for no more than `n` values, or for as many as there are.
    pub fn shrink_to(&mut self, n: usize) {
        if !self.is_own() {
            self.elsewhere(0, |all| all.shrink_to(n));
        }
    }

    /// The values of `from` from the place `at` on, taken out of it and put behind
    /// the ones that are here.
    ///
    /// # Panics
    ///
    /// Where `from` ends before `at`.
    #[inline]
    pub fn take_from(&mut self, from: &mut Vec<Value>, at: usize) {
        let more = from[at..].len();
        self.reserve(more);
        let len = self.len();
        // SAFETY: `from` has `more` values from `at` on, and here is room for them
        // behind the first `len` (5). The two are not one memory: `from` is somebody
        // else's `Vec`. They are this row's from here on, and `from` doesn't have them
        // any more before anything else runs.
        unsafe {
            let to = self.head.items().as_ptr().add(len);
            std::ptr::copy_nonoverlapping(from.as_ptr().add(at), to, more);
            from.set_len(at);
            left_behind(from.as_mut_ptr().add(at), more);
        }
        self.head.has_len(len + more);
    }

    /// Every value of `from`, taken out of it and put behind the ones that are here, with
    /// room for no more than that if room has to be made.
    pub fn append<M: Width>(&mut self, from: &mut Row<M>) {
        let more = from.len();
        self.reserve_exact(more);
        let len = self.len();
        // SAFETY: `from` has `more` values, and here is room for them behind the first
        // `len` (5). They are two rows, since both are borrowed to be changed, so they
        // are not one memory. The values are this row's from here on, and `from` has
        // none any more before anything else runs.
        unsafe {
            let to = self.head.items().as_ptr().add(len);
            std::ptr::copy_nonoverlapping(from.head.items().as_ptr(), to, more);
            left_behind(from.head.items().as_ptr(), more);
        }
        from.head.has_len(0);
        self.head.has_len(len + more);
    }

    /// `all` in place of what is here. A few go into the block itself, as far as it
    /// has the room and they are not elsewhere yet. Of more the memory they lie in is
    /// this row's from here on.
    ///
    /// # Panics
    ///
    /// Where they are more than this row can say. What is here stays.
    #[inline]
    pub fn put(&mut self, mut all: Vec<Value>) {
        assert!(all.len() <= Self::MOST, "more values than a row can say");
        self.clear();
        if self.is_own() && all.len() <= self.capacity() {
            return self.take_from(&mut all, 0);
        }
        drop(self.take());
        self.adopt(&mut ManuallyDrop::new(all));
    }

    /// Every value, taken out.
    pub fn take(&mut self) -> Vec<Value> {
        self.take_with_room(0)
    }

    /// [`Row::take`], in a `Vec` with this much room at least where it is made here.
    ///
    /// (This and the next two are part of who asks for them, and so is [`Row::adopt`]. The three
    /// words of a `Vec` that is handed on lie on the stack, where they are written one by one and
    /// read two at once, and the processor waits for that.)
    #[inline(always)]
    fn take_with_room(&mut self, at_least: usize) -> Vec<Value> {
        if self.capacity() == 0 {
            Vec::with_capacity(at_least)
        } else if self.is_own() {
            self.take_out_of_the_block(at_least)
        } else {
            self.take_with_its_memory()
        }
    }

    /// The values of a row that has them in the block, in a `Vec` that is made for them.
    #[inline(always)]
    fn take_out_of_the_block(&mut self, at_least: usize) -> Vec<Value> {
        debug_assert!(self.is_own());
        let (items, len) = (self.head.items(), self.head.many());
        let mut all = Vec::with_capacity(at_least.max(len));
        self.head.has_len(0);
        // SAFETY: the first `len` values here are there (5), and they are the
        // `Vec`'s from here on and not this row's. It was just made with room
        // for them.
        unsafe {
            std::ptr::copy_nonoverlapping(items.as_ptr(), all.as_mut_ptr(), len);
            all.set_len(len);
            left_behind(items.as_ptr(), len);
        }
        all
    }

    /// The values of a row that has them elsewhere, and the memory they lie in.
    #[inline(always)]
    fn take_with_its_memory(&mut self) -> Vec<Value> {
        debug_assert!(!self.is_own() && self.capacity() > 0);
        let (items, len, room) = (self.head.items(), self.head.many(), self.head.room());
        let gone = self.head.gone();
        self.head.lie_at(NonNull::dangling());
        self.head.has_len(0);
        self.head.has_room(0);
        if gone > 0 {
            self.head.has_gone(0);
            // SAFETY: the memory begins so many places in front of the first value, and has
            // room for both (5). The values go there, where a `Vec` has them, as one: the two
            // places may overlap. This row doesn't have it any more.
            return unsafe {
                let first = items.as_ptr().sub(gone);
                std::ptr::copy(items.as_ptr(), first, len);
                left_behind(first.add(len), gone);
                #[cfg(test)]
                MOVED.with(|n| n.set(n.get() + len));
                Vec::from_raw_parts(first, len, gone + room)
            };
        }
        // SAFETY: what is not the block's own and has room is a `Vec`'s memory with
        // `room` for so many, and `len` values are in it (5). This row doesn't have
        // it any more.
        unsafe { Vec::from_raw_parts(items.as_ptr(), len, room) }
    }

    /// Drops every value, and gives back the memory they lie in if it isn't the block's: what is left
    /// has none.
    ///
    /// (No value of cig's fails while it is dropped. Were there one that did, the ones
    /// behind it would never be dropped, and memory of the row's own would not be given
    /// back: a leak, and no value is dropped twice. A `Vec` goes on behind such a one. That
    /// would be two to six instructions here for every list and map that goes.)
    ///
    /// How much room the block has is still said when this is done ([`Numbers::own`]). So who keeps
    /// the block's memory for a while finds in it how large it is.
    #[inline(always)]
    fn lets_all_go(&mut self) {
        let (items, len) = (self.head.items().as_ptr(), self.head.many());
        self.head.has_len(0);
        for at in 0..len {
            // SAFETY: each of the first `len` values was there (5). None is this
            // row's any more, so each is taken out once.
            let_go(unsafe { items.add(at).read() });
        }
        // (A `[]` that never grew has no memory to give back.)
        if !self.is_own() && self.capacity() > 0 {
            self.gives_its_memory_back();
        }
    }

    /// For a row that lies elsewhere and has let go of its values. (By itself, or what every list
    /// and map does that goes would be too much to be a part of who drops one.)
    #[inline(never)]
    fn gives_its_memory_back(&mut self) {
        if !N::gives_back_such_memory(self) {
            drop(self.take_with_its_memory());
        }
    }

    /// The memory of `all` is this row's from here on, which has none but the block's
    /// now. Whoever asks doesn't use `all` again.
    #[inline(always)]
    fn adopt(&mut self, all: &mut ManuallyDrop<Vec<Value>>) {
        debug_assert!(self.head.gone() == 0);
        if all.capacity() > Self::MOST {
            // The memory has room for more than this row can say: it gives the rest back.
            all.shrink_to(Self::MOST);
        }
        assert!(
            all.capacity() <= Self::MOST,
            "more values than a row can say"
        );
        if let Some(items) = NonNull::new(all.as_mut_ptr()) {
            self.head.lie_at(items);
            self.head.has_len(all.len());
            self.head.has_room(all.capacity());
        }
    }

    /// `change` with the values in a `Vec`, whose memory is this row's from then on:
    /// for all that takes more room than there is. Values that lay in the block
    /// itself get one with room for `room`.
    fn elsewhere(&mut self, room: usize, change: impl FnOnce(&mut Vec<Value>)) {
        /// The row has the values again, also when `change` fails.
        struct Back<'r, N: Width>(&'r mut Row<N>, Vec<Value>);
        impl<N: Width> Drop for Back<'_, N> {
            fn drop(&mut self) {
                let all = std::mem::take(&mut self.1);
                self.0.adopt(&mut ManuallyDrop::new(all));
            }
        }
        let all = self.take_with_room(room);
        change(&mut Back(self, all).1);
    }
}

#[cfg(test)]
thread_local! {
    /// How many values this thread's rows moved because places in front of them were free,
    /// or because they needed more room than there was.
    pub(crate) static MOVED: Cell<usize> = const { Cell::new(0) };
}

/// Values that moved leave behind what they were, and whoever still looked for them there
/// would mostly find the right ones. A build that counts what is left behind writes
/// another value over them, so that it shows. (What is taken out one by one, by
/// [`Row::pop`] and by who calls that, stays as it was.)
///
/// # Safety
///
/// A row or a `Vec` has room for `n` values from `at` on, and has none there any more.
#[inline(always)]
unsafe fn left_behind(at: *mut Value, n: usize) {
    if cfg!(any(test, feature = "bench-stats")) {
        for at in (0..n).map(|k| at.wrapping_add(k)) {
            // SAFETY: as whoever calls this says.
            unsafe { at.write(Value::Int(-0x0110_1ED0_BAD0_0BAD)) };
        }
    }
}

/// There is no memory for so many values: what a `Vec` does then.
#[cold]
#[inline(never)]
fn no_room(room: usize) -> ! {
    match Layout::array::<Value>(room) {
        Ok(layout) => handle_alloc_error(layout),
        Err(_) => panic!("capacity overflow"),
    }
}

#[cfg(test)]
impl At<AList> {
    fn state_room(&self) -> usize {
        // SAFETY: nobody has the list to change it while a test asks.
        unsafe { &(*self.part()).row }.capacity()
    }

    fn state_gone(&self) -> usize {
        // SAFETY: as above.
        unsafe { &(*self.part()).row }.gone()
    }

    /// How many values have room in its memory, from where that begins.
    fn whole_in_values(&self) -> usize {
        // SAFETY: as above.
        let row = unsafe { &(*self.part()).row };
        let many = match row.kind() {
            0 => 1,
            block::BOOLS => 16,
            _ => 2,
        };
        (row.gone() + row.capacity()) / many
    }
}

#[cfg(test)]
impl Row<usize> {
    /// What a list says of itself, and how many whole numbers, floats and bools it has.
    pub(crate) fn state_and_flat(&self) -> (u16, [u32; 3]) {
        (self.head.state.get(), self.head.flat)
    }
}

impl<N: Width> Deref for Row<N> {
    type Target = [Value];

    #[inline(always)]
    fn deref(&self) -> &[Value] {
        // SAFETY: so many values are there (5). They are this row's, and stay as
        // they are while it is borrowed.
        unsafe { std::slice::from_raw_parts(self.head.items().as_ptr(), self.head.many()) }
    }
}

impl<N: Width> DerefMut for Row<N> {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut [Value] {
        // SAFETY: as above, and whoever has this row to change has its values.
        unsafe { std::slice::from_raw_parts_mut(self.head.items().as_ptr(), self.head.many()) }
    }
}

impl<N: Width> Extend<Value> for Row<N> {
    #[inline]
    fn extend<I: IntoIterator<Item = Value>>(&mut self, more: I) {
        let more = more.into_iter();
        let least = more.size_hint().0;
        // (A list that was a queue doesn't go back to where its memory begins for a few.)
        if self.head.gone() > 0 {
            self.reserve(least);
        }
        let there = self.is_own() || self.head.gone() > 0;
        let fits = there && self.capacity() - self.len() >= least;
        // One by one also in a map's row, which can't say how many a `Vec` might take: then it
        // refuses the first that is one too many, and has the others.
        if fits || !<N::Numbers as Numbers>::HAS_GONE {
            return more.for_each(|value| self.push(value));
        }
        // A `Vec` has a way of its own to take many, and asks for more room as it needs
        // it.
        let room = match self.is_own() {
            true => self.room_for(least),
            false => least,
        };
        self.elsewhere(room, |all| all.extend(more));
    }
}

impl<N: Width> Drop for Row<N> {
    #[inline(always)]
    fn drop(&mut self) {
        self.lets_all_go();
    }
}

/// Drops `value`: with a call only where it owns something.
#[inline(always)]
fn let_go(value: Value) {
    /// Each kind by its own drop, so that the value stays in the two registers it comes
    /// in: dropped as a value it is written to the stack for that.
    #[inline(never)]
    fn drop_it(value: Value) {
        match value {
            Value::Str(text) => drop(text),
            Value::List(list) => drop(list),
            Value::Map(map) => drop(map),
            Value::Func(function) => drop(function),
            other => drop(other),
        }
    }
    match value {
        Value::Null | Value::Bool(_) | Value::Int(_) | Value::Float(_) => {
            std::mem::forget(value);
        }
        owns => drop_it(owns),
    }
}

// ----- what is in a block ---------------------------------------------------------

/// What is in a block: the values, and what the thing has beside them.
#[repr(C)]
pub struct Part<K: Kind> {
    // Nobody outside this file changes these two but by what stands here.
    beside: K::Beside,
    row: Row<K::Width>,
}

impl<K: Kind> Part<K> {
    /// The values, to be read.
    #[inline(always)]
    pub fn row(&self) -> &Row<K::Width> {
        &self.row
    }

    /// What there is beside the values, to be read.
    #[inline(always)]
    pub fn beside(&self) -> &K::Beside {
        &self.beside
    }

    /// The same, and the values to be changed where they lie.
    #[inline(always)]
    pub fn beside_and_values(&mut self) -> (&K::Beside, &mut [Value]) {
        (&self.beside, &mut self.row)
    }

    /// For tests that make what nobody else can, and see that it is told from what is right.
    #[cfg(test)]
    pub(crate) fn beside_mut(&mut self) -> &mut K::Beside {
        &mut self.beside
    }

    /// **The one way for the values to come to lie elsewhere.** Whatever may make room for
    /// more of them, or put others in their place, does it in `change`. Behind that, before
    /// anybody else sees either, the thing is told where its values lie now, if that isn't
    /// right behind its head any more ([`Kind::values_moved`]). It is told as well where
    /// `change` fails.
    #[inline(always)]
    fn moving<R>(&mut self, change: impl FnOnce(&mut Row<K::Width>) -> R) -> R {
        struct Told<'p, K: Kind>(&'p mut Part<K>);
        impl<K: Kind> Drop for Told<'_, K> {
            #[inline(always)]
            fn drop(&mut self) {
                if !self.0.row.lies_behind() {
                    K::values_moved(&mut self.0.beside);
                }
            }
        }
        change(&mut Told(self).0.row)
    }

    /// All there is in it, taken out. What is left is what a new one has, but that values
    /// which come next will lie elsewhere if these did.
    pub fn let_go(&mut self) -> (K::Beside, Vec<Value>) {
        let beside = std::mem::take(&mut self.beside);
        (beside, self.moving(Row::take))
    }
}

impl Part<AList> {
    /// A list's row, for all that a row can do. A list says nothing of where its items lie.
    #[inline(always)]
    pub fn row_mut(&mut self) -> &mut Row<usize> {
        &mut self.row
    }
}

/// What may be done to a map's values, and to what it has beside them. That the two go
/// together is for whoever calls this to look after (`crate::shape`).
impl Part<AMap> {
    /// The map has this beside its values from here on ([`Beside::becomes`]).
    #[inline(always)]
    pub(crate) fn now_has(&mut self, has: Has) {
        self.beside.becomes(has);
    }

    /// The map has a shape, and has this one from here on ([`Beside::goes_on_as`]).
    #[inline(always)]
    pub(crate) fn has_shape(&mut self, to: u32) {
        let behind = self.row.lies_behind();
        self.beside.goes_on_as(to, behind);
    }

    /// The table of a map that is one.
    #[inline(always)]
    pub(crate) fn table_mut(&mut self) -> Option<&mut Table> {
        self.beside.table_mut()
    }

    /// The keys of a row that has no shape, and whether somebody asked for one.
    #[inline(always)]
    pub(crate) fn own_keys_mut(&mut self) -> Option<OwnKeys<'_>> {
        self.beside.own_keys_mut()
    }

    /// `value` behind the others, if there is room for it where they lie. Otherwise it is given
    /// back.
    #[inline(always)]
    pub(crate) fn push_value_in_room(&mut self, value: Value) -> Result<(), Value> {
        self.row.push_in_room(value)
    }

    /// `value` behind the others, for which there is no room where they lie.
    #[inline(always)]
    pub(crate) fn push_value_with_more_room(&mut self, value: Value) {
        self.moving(|row| row.push_with_more_room(value));
    }

    /// `value` behind the others.
    #[inline(always)]
    pub(crate) fn push_value(&mut self, value: Value) {
        if let Err(value) = self.row.push_in_room(value) {
            self.push_value_elsewhere(value);
        }
    }

    #[cold]
    #[inline(never)]
    fn push_value_elsewhere(&mut self, value: Value) {
        self.moving(|row| row.push(value));
    }

    /// Room for `more` values, and for none behind them if it has to be made.
    #[inline(always)]
    pub(crate) fn room_for_values(&mut self, more: usize) {
        if self.row.capacity() - self.row.len() < more {
            self.moving(|row| row.reserve_exact(more));
        }
    }

    /// [`Row::fill`].
    #[inline(always)]
    pub(crate) fn fill_values(
        &mut self,
        n: usize,
        value: impl FnMut(usize) -> Option<Value>,
    ) -> Option<()> {
        self.room_for_values(n);
        self.row.fill(n, value)
    }

    /// [`Row::put`].
    pub(crate) fn put_values(&mut self, all: Vec<Value>) {
        self.moving(|row| row.put(all));
    }

    /// Every value, taken out.
    pub(crate) fn take_values(&mut self) -> Vec<Value> {
        self.moving(Row::take)
    }

    /// The value at the place `at`, taken out, and those behind it one nearer.
    pub(crate) fn remove_value(&mut self, at: usize) -> Value {
        self.row.remove(at)
    }

    /// No values. The room stays, and where it is.
    pub(crate) fn clear_values(&mut self) {
        self.row.clear();
    }
}

/// Writes all four bytes of `at` in one store.
///
/// Where a word gets one bit more, the compiler would write the one byte with that bit. A
/// processor hands a store that is still on its way on to who reads no more than was
/// written, and whoever asks for the whole word right behind such a one waits until it's done.
#[inline(always)]
pub(crate) fn write_whole(at: &mut u32, value: u32) {
    // SAFETY: it's a reference, and nobody else has it.
    unsafe { std::ptr::from_mut(at).write_volatile(value) }
}

/// A [`Part`] as it is written, before there is one: the same fields in the same
/// order, of a size that is known.
#[repr(C)]
struct PartHead<K: Kind> {
    beside: K::Beside,
    row: <K::Width as Width>::Numbers,
}

/// A block up to its values.
#[repr(C)]
struct Head<K: Kind> {
    count: Cell<usize>,
    _wide: [u8; WIDE],
    busy: Cell<i32>,
    captured: Cell<u16>,
    state: K::State,
    part: PartHead<K>,
}

// Both heads are as long in any build, so the values of both begin at the same place and a
// block of the one can be made one of the other ([`New::becomes`]).
const _: () = {
    assert!(size_of::<Head<AList>>() == 48 && size_of::<Head<AMap>>() == 48);
};

/// Where both have their state: a map's is a part of its head, a list's one of its row.
const STATE: usize = std::mem::offset_of!(Head<AMap>, state);

const _: () = assert!(std::mem::offset_of!(Head<AList>, part.row.state) == STATE);

// Where native code finds the parts of a list's block and of a map's.
#[cfg(target_pointer_width = "64")]
const _: () = {
    use std::mem::offset_of;
    assert!(offset_of!(Head<AList>, count) == block::COUNT);
    assert!(offset_of!(Head<AList>, busy) == block::BUSY);
    assert!(offset_of!(Head<AList>, captured) == block::FUNCTIONS);
    assert!(offset_of!(Head<AList>, part.row.state) == block::STATE);
    assert!(offset_of!(Head<AList>, part.row.items) == block::LIST_ITEMS);
    assert!(offset_of!(Head<AList>, part.row.len) == block::LIST_LEN);
    assert!(offset_of!(Head<AList>, part.row.flat) == block::LIST_INTS);
    assert!(
        block::LIST_FLOATS == block::LIST_INTS + 4 && block::LIST_BOOLS == block::LIST_INTS + 8
    );
    assert!(offset_of!(Head<AList>, part.row.room) == block::LIST_ROOM);
    assert!(size_of::<Head<AList>>() == block::VALUES);
    assert!(offset_of!(Head<AMap>, count) == block::COUNT);
    assert!(offset_of!(Head<AMap>, busy) == block::BUSY);
    assert!(offset_of!(Head<AMap>, state) == block::STATE);
    assert!(offset_of!(Head<AMap>, captured) == block::FUNCTIONS);
    // Its shape lies four bytes into what a map has beside its values, whichever kind
    // that is: `crate::shape` has a test for each.
    assert!(offset_of!(Head<AMap>, part.beside) + 4 == block::SHAPE);
    assert!(offset_of!(Head<AMap>, part.row.items) == block::MAP_ITEMS);
    assert!(offset_of!(Head<AMap>, part.row.len) == block::MAP_LEN);
    assert!(offset_of!(Head<AMap>, part.row.room) == block::MAP_ROOM);
    assert!(size_of::<Head<AMap>>() == block::VALUES);
    assert!(OWN == block::OWN);
};

/// The layout of a block with room for `own` values, which are no more than [`OWN`].
#[inline(always)]
fn layout<K: Kind>(own: usize) -> Layout {
    debug_assert!(own <= OWN);
    let size = size_of::<Head<K>>() + own * size_of::<Value>();
    // SAFETY: the alignment is a type's, and the size, of a few hundred bytes, is
    // far from the largest there may be.
    unsafe { Layout::from_size_align_unchecked(size, align_of::<Head<K>>()) }
}

/// The address of a block that is there: whoever has one is a holder, or borrows one.
#[repr(transparent)]
struct At<K: Kind>(NonNull<Head<K>>);

impl<K: Kind> Clone for At<K> {
    #[inline(always)]
    fn clone(&self) -> At<K> {
        *self
    }
}

impl<K: Kind> Copy for At<K> {}

impl<K: Kind> At<K> {
    /// How many hold the block.
    #[inline(always)]
    fn count(&self) -> &Cell<usize> {
        // SAFETY: the head was written whole before anybody got the address, and the
        // block is there (1). What is borrowed of a block is a [`Part`], and no part
        // of that is the count, nor `busy`, nor who captured it.
        unsafe { &(*self.0.as_ptr()).count }
    }

    /// Whether somebody reads or changes what is in it.
    #[inline(always)]
    fn busy(&self) -> &Cell<i32> {
        // SAFETY: as above.
        unsafe { &(*self.0.as_ptr()).busy }
    }

    /// What has to be done before it is changed ([`make_plain`]), and of a list how much room its
    /// block has.
    ///
    /// # Safety
    ///
    /// A list's is a part of its row. So nobody has that to change it as long as this is there.
    #[inline(always)]
    unsafe fn state(&self) -> &Cell<u16> {
        // SAFETY: the block is there (1), and both kinds have their state in the same place of
        // the head, which the lines below its declaration ask. Whoever calls this answers for
        // the rest.
        unsafe { &*self.0.as_ptr().cast::<u8>().add(STATE).cast() }
    }

    /// How many functions hold it that aren't in [`At::count`] ([`Held::captured`]),
    /// or [`AMONG_OTHERS`].
    #[inline(always)]
    fn captured(&self) -> &Cell<u16> {
        // SAFETY: as above.
        unsafe { &(*self.0.as_ptr()).captured }
    }

    /// How many of those who hold the block aren't in its count.
    #[inline(always)]
    fn functions(&self) -> usize {
        match self.captured().get() {
            AMONG_OTHERS => 0,
            functions => usize::from(functions),
        }
    }

    /// What is in it. A [`Part`] is another name for the end of a head.
    #[inline(always)]
    fn part(&self) -> *mut Part<K> {
        // SAFETY: the block is there (1), and what is asked for is an address in it.
        let part = unsafe { std::ptr::addr_of_mut!((*self.0.as_ptr()).part) };
        std::ptr::slice_from_raw_parts_mut(part.cast::<()>(), 0) as *mut Part<K>
    }
}

// ----- the pointers -----------------------------------------------------------------

/// A counted pointer to a list or a map: a copy of it is one holder more of the same
/// one. What it holds goes with its last holder.
#[repr(transparent)]
pub struct Held<K: Kind> {
    at: At<K>,
    /// Its drop may drop what is in the block.
    own: PhantomData<Head<K>>,
}

/// A list or a map that is being made: nobody else holds it, so it is changed without
/// a borrow. It becomes a [`Held`] when it is done.
pub struct New<K: Kind>(Held<K>);

/// Somebody else reads or changes the thing just now.
#[derive(Debug)]
pub struct Busy;

impl<K: Kind> New<K> {
    /// One with no values and room for `room`: in its own block if they are no more
    /// than [`OWN`].
    #[inline(always)]
    pub fn with_room(room: usize) -> New<K> {
        const {
            // A row looks for its own values right behind its head ([`Row::is_own`]).
            let row = std::mem::offset_of!(Head<K>, part.row);
            assert!(row + size_of::<<K::Width as Width>::Numbers>() == size_of::<Head<K>>());
            assert!(size_of::<Head<K>>() % align_of::<Value>() == 0);
        }
        let own = if room <= OWN { room } else { 0 };
        let layout = layout::<K>(own);
        // SAFETY: a head has more than no bytes, so a block does.
        let block = unsafe { alloc(layout) }.cast::<Head<K>>();
        let Some(at) = NonNull::new(block) else {
            handle_alloc_error(layout)
        };
        // SAFETY: the block is this moment's, as large and aligned as a head and
        // `own` values behind it are. So the place behind the head is in it, or its
        // end, it is aligned for a value, and it is where the row looks for its own:
        // the lines above say so.
        unsafe {
            let items = NonNull::new_unchecked(block.add(1).cast::<Value>());
            block.write(Head {
                count: Cell::new(1),
                _wide: [0; WIDE],
                busy: Cell::new(0),
                captured: Cell::new(0),
                state: K::State::default(),
                part: PartHead {
                    beside: K::Beside::default(),
                    row: Numbers::new(items, own),
                },
            });
        }
        drops::one_more();
        let mut new = New(Held {
            at: At(at),
            own: PhantomData,
        });
        if room > own {
            new.moving(|row| row.reserve_exact(room));
        }
        new
    }
}

impl<K: Kind> New<K> {
    /// The same block with the same values, as one of another kind that has `beside`
    /// beside them: for whoever puts values together where they stay, and says at the
    /// end what they are.
    #[inline(always)]
    pub fn becomes<L: Kind>(mut self, beside: L::Beside) -> New<L> {
        const {
            assert!(size_of::<Head<K>>() == size_of::<Head<L>>());
            assert!(align_of::<Head<K>>() == align_of::<Head<L>>());
        }
        // What the other kind can't say of its row isn't so any more: no place in front of the
        // values is free. (Nobody who puts values together takes one out there.)
        if self.row.head.gone() > 0 {
            self.moving(|row| row.elsewhere(0, |_| ()));
        }
        let was = &self.row.head;
        let (items, len, room, own) = (was.items(), was.many(), was.room(), was.own());
        assert!(room <= Row::<L::Width>::MOST, "more than this kind can say");
        let mut row = <L::Width as Width>::Numbers::new(items, own);
        row.has_len(len);
        row.has_room(room);
        let at = self.0.at.0;
        std::mem::forget(self);
        // SAFETY: the block was this one's alone, and is forgotten here but for `at`. A
        // head of the other kind is as long and as aligned (asked above), so the block's
        // layout is the one that kind has for as much room, and its values lie right
        // behind the head, where a row looks for its own. Its count, `busy` and who captured
        // it are the same in both and stay, and it has no state. What the first kind had
        // beside its values is dropped once, and its row, which had nothing to drop but the
        // values, is written over by one that has the same.
        unsafe {
            std::ptr::addr_of_mut!((*at.as_ptr()).part.beside).drop_in_place();
            let to = at.cast::<Head<L>>();
            std::ptr::addr_of_mut!((*to.as_ptr()).state).write(L::State::default());
            std::ptr::addr_of_mut!((*to.as_ptr()).part).write(PartHead { beside, row });
            let mut new = New(Held {
                at: At(to),
                own: PhantomData,
            });
            // They lie where they lay, and the new kind doesn't know yet where that is.
            new.moving(|_| ());
            debug_assert!(L::go_together(&new), "two halves of different things");
            new
        }
    }
}

impl<K: Kind> Deref for New<K> {
    type Target = Part<K>;

    #[inline(always)]
    fn deref(&self) -> &Part<K> {
        // SAFETY: this is the one holder (3), and it is borrowed for as long as what
        // is given out is.
        unsafe { &*self.0.at.part() }
    }
}

impl<K: Kind> DerefMut for New<K> {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut Part<K> {
        // SAFETY: as above.
        unsafe { &mut *self.0.at.part() }
    }
}

impl<K: Kind> Default for New<K> {
    fn default() -> New<K> {
        New::with_room(0)
    }
}

impl<K: Kind> From<New<K>> for Held<K> {
    #[inline(always)]
    fn from(new: New<K>) -> Held<K> {
        new.0
    }
}

impl Held<AMap> {
    /// The address of the value under `key`, which is null where there is none. It's for machine
    /// code, which asks this in the innermost loops ([`cig_native::Helpers::at_key`]): what
    /// [`Held::borrow`] and [`get`](crate::shape::Entries::get) say, with no reader counted who
    /// is gone before anybody can meet him.
    ///
    /// `None` where somebody changes the map just now. And where `is_a_method` and a method's
    /// name may be a key of the map: that has to be looked for first.
    #[inline(always)]
    pub fn lies_under(&self, key: &str, is_a_method: bool) -> Option<*const Value> {
        let map = self.to_look_in(is_a_method)?;
        let found = map.get_here(key);
        Some(found.map_or(std::ptr::null(), std::ptr::from_ref))
    }

    /// The same for a key that is put in if it isn't there. It's looked for where it most likely
    /// is. If it isn't there, this gives what
    /// [`get_at_once`](crate::shape::Entries::get_at_once) says of its hash, or zero.
    #[inline(always)]
    pub fn lies_at_once_under(&self, key: &str, is_a_method: bool) -> Result<*const Value, u64> {
        let map = self.to_look_in(is_a_method).ok_or(0u64)?;
        map.get_at_once(key).map(std::ptr::from_ref)
    }

    /// The map, unless one of the two reasons above speaks against it.
    #[inline(always)]
    fn to_look_in(&self, is_a_method: bool) -> Option<&Part<AMap>> {
        if self.at.busy().get() < 0 {
            return None;
        }
        // SAFETY: nobody changes the map: that was asked. And nobody begins to while the two
        // functions above run, since they hash and compare texts and call nothing of anybody's.
        // What they give is an address. Whoever follows it answers for that.
        let map = unsafe { &*self.at.part() };
        (!is_a_method || !map.may_have_a_methods_name()).then_some(map)
    }
}

impl<K: Kind> Held<K> {
    /// How many hold it.
    #[inline(always)]
    pub fn strong_count(this: &Held<K>) -> usize {
        this.at.count().get() + this.at.functions()
    }

    /// A holder for a function that captures it.
    ///
    /// Such holders are counted by themselves. An object and its functions hold each other, so
    /// with one count for all it would never come to nothing. This way it does as soon as nobody
    /// but functions holds the thing, and that's when somebody looks whether they are all its
    /// own ([`only_functions_hold`]).
    #[inline(always)]
    pub(crate) fn captured(this: &Held<K>) -> Held<K> {
        let functions = this.at.captured().get();
        if functions >= AMONG_OTHERS - 1 {
            return Held::clone(this);
        }
        this.at.captured().set(functions + 1);
        Held {
            at: this.at,
            own: PhantomData,
        }
    }

    /// The function goes that has the holder `this` ([`Held::captured`]): whoever lets go of that
    /// next finds it counted as any other is.
    #[inline(always)]
    pub(crate) fn captured_once_less(this: &Held<K>) {
        if let Some(functions) = this.at.functions().checked_sub(1) {
            this.at.captured().set(functions as u16);
            this.at.count().set(this.at.count().get() + 1);
        }
    }

    /// Whether the two hold one and the same thing.
    #[inline(always)]
    pub fn ptr_eq(a: &Held<K>, b: &Held<K>) -> bool {
        a.at.0 == b.at.0
    }

    /// Where the thing's block lies: another number than any other thing's for as
    /// long as somebody holds it.
    #[inline(always)]
    pub fn address(this: &Held<K>) -> usize {
        this.at.0.as_ptr() as usize
    }

    /// Where the block lies, for machine code (`cig_native::block`). The holder that
    /// `this` was goes with the address: whoever has that holds the block from here
    /// on, and it is let go of like any other once it is the word of a value.
    #[inline(always)]
    pub fn given_up(this: Held<K>) -> u64 {
        let block = this.at.0.as_ptr() as usize;
        std::mem::forget(this);
        block as u64
    }

    /// What is in the block, for its only holder. `None` where somebody else holds it
    /// too.
    #[inline(always)]
    pub fn get_mut(this: &mut Held<K>) -> Option<&mut Part<K>> {
        if Held::strong_count(this) != 1 {
            return None;
        }
        if this.at.busy().get() != 0 {
            make_plain(this.at).ok()?;
        }
        // SAFETY: `this` is the one holder, and it is borrowed for as long as what is
        // given out is: nobody can come to the block meanwhile. A guard borrows its
        // holder too, so there is none now (3).
        Some(unsafe { &mut *this.at.part() })
    }

    /// Whether somebody reads or changes it just now.
    #[inline(always)]
    pub fn is_open(&self) -> bool {
        !matches!(self.at.busy().get(), 0 | block::FLAT)
    }

    /// To read it. Any number may at once.
    ///
    /// # Panics
    ///
    /// Where somebody changes it just now.
    #[inline(always)]
    #[track_caller]
    pub fn borrow(&self) -> Reading<'_, K> {
        match self.try_borrow() {
            Ok(reading) => reading,
            Err(Busy) => is_changed(),
        }
    }

    /// [`Held::borrow`], for who has another way where it can't be read.
    #[inline(always)]
    pub fn try_borrow(&self) -> Result<Reading<'_, K>, Busy> {
        // Less than one is what somebody who changes it leaves there. So is what comes
        // of one reader more than 31 bits can count.
        let busy = self.at.busy();
        let readers = busy.get().wrapping_add(1);
        if readers <= 0 {
            return self.not_plain();
        }
        busy.set(readers);
        Ok(Reading {
            at: self.at,
            held: PhantomData,
        })
    }

    /// Somebody changes it, or its items lie as such: then it's made one of values.
    #[cold]
    #[inline(never)]
    #[track_caller]
    fn not_plain(&self) -> Result<Reading<'_, K>, Busy> {
        make_plain(self.at)?;
        self.at.busy().set(1);
        Ok(Reading {
            at: self.at,
            held: PhantomData,
        })
    }

    /// [`Held::try_borrow`] of a thing whose values can be read where they lie, and `None` of any
    /// other: nothing is made one of values by it.
    #[inline(always)]
    pub fn plain(&self) -> Option<Reading<'_, K>> {
        let busy = self.at.busy();
        let readers = busy.get().wrapping_add(1);
        if readers <= 0 {
            return None;
        }
        busy.set(readers);
        Some(Reading {
            at: self.at,
            held: PhantomData,
        })
    }

    /// To change it. Nobody else reads or changes it meanwhile.
    ///
    /// # Panics
    ///
    /// Where somebody reads or changes it just now.
    #[inline(always)]
    #[track_caller]
    pub fn borrow_mut(&self) -> Changing<'_, K> {
        match self.try_borrow_mut() {
            Ok(changing) => changing,
            Err(Busy) => is_borrowed(),
        }
    }

    /// [`Held::borrow_mut`], for who has another way where it can't be changed.
    #[inline(always)]
    pub fn try_borrow_mut(&self) -> Result<Changing<'_, K>, Busy> {
        match self.plain_mut() {
            Some(changing) => Ok(changing),
            None => self.not_plain_mut(),
        }
    }

    /// [`Held::try_borrow_mut`] of a plain block, and `None` of any other: for the VM's
    /// loops, which leave those to the general way.
    #[inline(always)]
    pub fn plain_mut(&self) -> Option<Changing<'_, K>> {
        let busy = self.at.busy();
        if busy.get() != 0 {
            return None;
        }
        busy.set(-1);
        Some(Changing {
            at: self.at,
            held: PhantomData,
        })
    }

    /// Somebody has it open, or it has a state.
    #[cold]
    #[inline(never)]
    fn not_plain_mut(&self) -> Result<Changing<'_, K>, Busy> {
        make_plain(self.at)?;
        self.plain_mut().ok_or(Busy)
    }
}

/// **The one door to a block that has a state.** Whoever is about to change what is in
/// a block whose `busy` isn't zero comes here first. If the state's own reader is the only
/// one, what the state asks for is done here, and the block is plain afterwards. If
/// somebody else has it open too, that is the error it always was.
///
/// Nobody gives a block a state yet, so there is nothing to be done for one. Whoever
/// does so later says it here, and in [`last`] what becomes of such a block.
#[cold]
#[inline(never)]
#[track_caller]
fn make_plain<K: Kind>(at: At<K>) -> Result<(), Busy> {
    if at.busy().get() == block::FLAT {
        // SAFETY: nobody has it open, so nobody has its row (3).
        let row = unsafe { &mut (*at.part()).row };
        counted::made_plain(K::Width::such_items(row).unwrap_or(0));
        K::Width::is_plain_now(row);
        at.busy().set(0);
        return Ok(());
    }
    if at.busy().get() != 1 {
        return Err(Busy);
    }
    // SAFETY: one reads it, so nobody has it to change it (3).
    let state = unsafe { at.state() }.get() & block::BEFORE_A_CHANGE;
    if state == 0 {
        return Err(Busy);
    }
    panic!("a list or a map has the state {state:#x}, and nobody gives one any")
}

#[cold]
#[inline(never)]
#[track_caller]
fn is_changed() -> ! {
    panic!("a list or a map is read while somebody changes it")
}

#[cold]
#[inline(never)]
#[track_caller]
fn is_borrowed() -> ! {
    panic!("a list or a map is changed while somebody reads or changes it")
}

/// Another holder is counted, before there is one.
#[inline(always)]
fn one_more_holder(count: &Cell<usize>) {
    let holders = count.get().wrapping_add(1);
    count.set(holders);
    if holders == 0 {
        // (2)
        std::process::abort();
    }
}

impl<K: Kind> Clone for Held<K> {
    #[inline(always)]
    fn clone(&self) -> Held<K> {
        one_more_holder(self.at.count());
        Held {
            at: self.at,
            own: PhantomData,
        }
    }
}

impl<K: Kind> Drop for Held<K> {
    #[inline(always)]
    fn drop(&mut self) {
        let count = self.at.count();
        let holders = count.get().wrapping_sub(1);
        count.set(holders);
        if holders == 0 {
            // SAFETY: the count went from one to nothing with this holder, which is
            // not used again.
            unsafe { last(self.at) };
        }
    }
}

/// The block at `at` lost its last holder: what is in it is dropped, and it is given
/// back.
///
/// What is in it can hold others of its kind, any number of levels deep. Past so many
/// of them it isn't dropped here: it is handed over whole to the outermost drop that
/// runs ([`crate::drops`]).
///
/// # Safety
///
/// `at` is a block nobody holds any more, and nobody else calls this for it.
#[inline(never)]
unsafe fn last<K: Kind>(at: At<K>) {
    if at.functions() > 0 {
        return only_functions_hold(at);
    }
    let _level = drops::Level::new();
    /// Gives the block back when it is dropped, after what was in it: also where that
    /// fails.
    struct Back<K: Kind>(At<K>, Layout);
    impl<K: Kind> Drop for Back<K> {
        #[inline(always)]
        fn drop(&mut self) {
            // SAFETY: the block came from the allocator with this layout, and nobody
            // comes to it any more.
            unsafe { dealloc(self.0 .0.as_ptr().cast(), self.1) };
            drops::one_less();
        }
    }
    // SAFETY: the block is there until `_back` goes. The room it was made with is what
    // its row says of it, which never changes. Nobody holds the block, so nobody reads
    // or changes what is in it (3), and it is dropped here only.
    unsafe {
        let own = (*at.part()).row.head.own();
        let _back = Back(at, layout::<K>(own));
        if !drops::enter() {
            let part = &mut *at.part();
            // (Below numbers and bools there is no other level.)
            if K::Width::such_items(&part.row).is_none() {
                drops::later(Box::new(part.let_go()));
            }
        }
        // One half after the other, in the order in which a [`Part`] is dropped. The compiler has
        // a function for the whole, and makes it a part of this one or not: that's 17
        // instructions for each list and map that goes.
        let part = at.part();
        std::ptr::addr_of_mut!((*part).beside).drop_in_place();
        let row = &mut (*part).row;
        row.lets_all_go();
    }
}

/// What [`At::captured`] says where the functions are counted among the others.
const AMONG_OTHERS: u16 = u16::MAX;

/// Nobody holds the block at `at` but functions that captured what is in it.
///
/// An object's own functions are values in it. If nobody else has any of those, and nobody but
/// those captured the object, then nobody can ask for any of this again: the functions go, and
/// what they held with them.
///
/// Otherwise somebody has a function that leads here: a method that was handed on, or a function
/// that was made over the thing and isn't in it. The functions are counted among the others from
/// here on, so that the thing goes with the last of them and nobody looks here a second time.
/// What holds itself by a longer way is found as ever ([`crate::holds`]).
#[inline(never)]
fn only_functions_hold<K: Kind>(at: At<K>) {
    let functions = at.functions();
    // Whoever looks holds it as well.
    at.count().set(1);
    let held = Held::<K> {
        at,
        own: PhantomData,
    };
    // (In a list of numbers there is no function.)
    let all_in = held
        .plain()
        .is_some_and(|part| crate::holds::are_all_in(&part.row, Held::address(&held), functions));
    if all_in {
        // Nobody sees what is in there any more, so each goes from where it lies.
        for value in held.borrow_mut().beside_and_values().1 {
            if matches!(value, Value::Func(_)) {
                drop(std::mem::replace(value, Value::Null));
            }
        }
    } else {
        at.count().set(1 + functions);
        at.captured().set(AMONG_OTHERS);
    }
}

/// Another of `value`: of what it points to there is one holder more.
///
/// The VM's loops do this in some dozens of places, and nearly always with a number, a
/// text, a list or a map. So there are two questions, and one way to count for the
/// three whose blocks are cig's own. (Asked kind by kind it was a jump through a table
/// at each value.)
#[inline(always)]
pub(crate) fn copy_of(value: &Value) -> Value {
    use cig_native::value::{LIST, MAP, OWNS, PAYLOAD, STR};
    const { assert!(OWNS == STR && LIST == STR + 1 && MAP == STR + 2) };
    let kind = value.tag();
    if kind >= OWNS {
        if kind <= MAP {
            // SAFETY: the word of a text, a list or a map is the address of its block,
            // which is there while it has a holder. The block begins with the count of
            // its holders: `cig_native::text` holds its own to that when it is
            // compiled, and a [`Head`] is laid out as it is written.
            let count = unsafe {
                let word = std::ptr::from_ref(value).cast::<u8>().add(PAYLOAD);
                &**word.cast::<*const Cell<usize>>()
            };
            one_more_holder(count);
        } else if let Value::Func(function) = value {
            std::mem::forget(function.clone());
        } else {
            // Rust's library counts these. No call for them: the loops would have to
            // save what they have in registers.
            match value {
                Value::Builtin(builtin) => std::mem::forget(builtin.clone()),
                Value::Module(module) => std::mem::forget(module.clone()),
                Value::Chain(chain) => std::mem::forget(chain.clone()),
                _ => {}
            }
        }
    }
    // SAFETY: a value is its kind and one word. The word owns nothing, or it is a
    // counted pointer, for which one holder more was counted just now: this one.
    unsafe { std::ptr::read(value) }
}

/// Somebody reads what a [`Held`] holds, until this is dropped.
pub struct Reading<'h, K: Kind> {
    at: At<K>,
    held: PhantomData<&'h Held<K>>,
}

impl<K: Kind> Deref for Reading<'_, K> {
    type Target = Part<K>;

    #[inline(always)]
    fn deref(&self) -> &Part<K> {
        // SAFETY: `busy` says that somebody reads it for as long as this is there, so
        // nobody changes it (3).
        unsafe { &*self.at.part() }
    }
}

impl<K: Kind> Drop for Reading<'_, K> {
    #[inline(always)]
    fn drop(&mut self) {
        let busy = self.at.busy();
        busy.set(busy.get() - 1);
    }
}

/// Somebody changes what a [`Held`] holds, until this is dropped.
pub struct Changing<'h, K: Kind> {
    at: At<K>,
    held: PhantomData<&'h Held<K>>,
}

impl<K: Kind> Deref for Changing<'_, K> {
    type Target = Part<K>;

    #[inline(always)]
    fn deref(&self) -> &Part<K> {
        // SAFETY: `busy` says that somebody changes it for as long as this is there:
        // that is who has this, and nobody else (3).
        unsafe { &*self.at.part() }
    }
}

impl<K: Kind> DerefMut for Changing<'_, K> {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut Part<K> {
        // SAFETY: as above, and this is borrowed for as long as what is given out is.
        unsafe { &mut *self.at.part() }
    }
}

impl<K: Kind> Drop for Changing<'_, K> {
    #[inline(always)]
    fn drop(&mut self) {
        self.at.busy().set(0);
    }
}

// ----- items that lie as such -------------------------------------------------------

/// What can lie in a list by itself and not as a value: a whole number or a float in eight bytes,
/// a bool in one.
///
/// There are these three and no others: what is done with them rests on what they say.
pub trait Flat: Copy + 'static + ours::Lies {
    /// What a list's state says of memory that is for these.
    const KIND: u16;
    /// Which of the three lengths behind the one for values is theirs.
    const LENGTH: usize;
    /// `value` as one of these, if it is one.
    fn of(value: &Value) -> Option<Self>;
    /// The items of a list that has these as such.
    fn all_of<'l>(look: &'l Look<'_>) -> Option<&'l [Self]>;
    fn value(self) -> Value;
}

impl Flat for i64 {
    const KIND: u16 = block::INTS;
    const LENGTH: usize = 0;

    #[inline(always)]
    fn of(value: &Value) -> Option<i64> {
        match value {
            Value::Int(n) => Some(*n),
            _ => None,
        }
    }

    #[inline(always)]
    fn all_of<'l>(look: &'l Look<'_>) -> Option<&'l [i64]> {
        match look {
            Look::Ints(all) => Some(all),
            _ => None,
        }
    }

    #[inline(always)]
    fn value(self) -> Value {
        Value::Int(self)
    }
}

impl Flat for f64 {
    const KIND: u16 = block::FLOATS;
    const LENGTH: usize = 1;

    #[inline(always)]
    fn of(value: &Value) -> Option<f64> {
        match value {
            Value::Float(x) => Some(x.get()),
            _ => None,
        }
    }

    #[inline(always)]
    fn all_of<'l>(look: &'l Look<'_>) -> Option<&'l [f64]> {
        match look {
            Look::Floats(all) => Some(all),
            _ => None,
        }
    }

    #[inline(always)]
    fn value(self) -> Value {
        Value::Float(Real::new(self))
    }
}

/// A bool, 0 or 1.
impl Flat for u8 {
    const KIND: u16 = block::BOOLS;
    const LENGTH: usize = 2;

    #[inline(always)]
    fn of(value: &Value) -> Option<u8> {
        match value {
            Value::Bool(is) => Some(u8::from(is.get())),
            _ => None,
        }
    }

    #[inline(always)]
    fn all_of<'l>(look: &'l Look<'_>) -> Option<&'l [u8]> {
        match look {
            Look::Bools(all) => Some(all),
            _ => None,
        }
    }

    #[inline(always)]
    fn value(self) -> Value {
        Value::bool(self != 0)
    }
}

/// How many of these lie where one value does. Memory for them is always as much as some number
/// of values takes: so there is one way to give it back, and a list that gets other items goes on
/// with what it has.
const fn in_one<T: Flat>() -> usize {
    size_of::<Value>() / size_of::<T>()
}

/// The least memory a list takes for its first item, in values: as a `Vec` does.
const FIRST: usize = 4;

/// The layout of memory elsewhere for so many values, which are no more than a list can say and
/// memory can have.
#[inline(always)]
const fn elsewhere(values: usize) -> Layout {
    debug_assert!(values <= isize::MAX as usize / size_of::<Value>());
    // SAFETY: the alignment is a type's, and the size is no more than the largest there may be:
    // [`Lies::make_room`] sees to that, and whoever had the memory for values had to.
    unsafe {
        let size = values * size_of::<Value>();
        Layout::from_size_align_unchecked(size, align_of::<Value>())
    }
}

/// The row of a list whose memory is for `T`s, for one who has the list to change it. (A [`Row`]
/// itself says of such a list that it's empty, and nobody outside this file gets it.)
struct Lies<'r, T: Flat>(&'r mut Row<usize>, PhantomData<T>);

impl<T: Flat> Lies<'_, T> {
    #[inline(always)]
    fn len(&self) -> usize {
        self.0.head.flat[T::LENGTH] as usize
    }

    #[inline(always)]
    fn has_len(&mut self, len: usize) {
        self.0.head.flat[T::LENGTH] = len as u32;
    }

    #[inline(always)]
    fn first(&self) -> NonNull<T> {
        self.0.head.items().cast()
    }

    /// How many values take as much as the memory has, from where it begins.
    #[inline(always)]
    fn whole(&self) -> usize {
        (self.0.head.gone() + self.0.head.room()) / in_one::<T>()
    }

    /// The memory at `items` has room for so many values, and none is free in front.
    #[inline(always)]
    fn lies_at(&mut self, items: NonNull<Value>, values: usize) {
        self.0.head.lie_at(items);
        self.0.head.has_room(values * in_one::<T>());
    }

    /// `item` behind the others, if there is room for it where they lie.
    #[inline(always)]
    fn push_in_room(&mut self, item: T) -> bool {
        let len = self.0.head.flat[T::LENGTH];
        if len == self.0.head.room {
            return false;
        }
        // SAFETY: there is room for more than `len` items where they lie (7), and it's aligned
        // for each of them, as it is for a value.
        unsafe { self.first().as_ptr().add(len as usize).write(item) };
        self.0.head.flat[T::LENGTH] = len + 1;
        true
    }

    #[inline(always)]
    fn push(&mut self, item: T) {
        if !self.push_in_room(item) {
            self.make_room(1);
            self.push_in_room(item);
        }
    }

    /// All of `items` behind the others.
    #[inline]
    fn push_all(&mut self, items: &[T]) {
        let len = self.len();
        if self.0.head.room() - len < items.len() {
            self.make_room(items.len());
        }
        // SAFETY: there is room for so many behind the others (7). They are another list's, which
        // is read meanwhile, so the two are not one memory.
        unsafe {
            let to = self.first().as_ptr().add(len);
            std::ptr::copy_nonoverlapping(items.as_ptr(), to, items.len());
        }
        self.has_len(len + items.len());
    }

    /// The items of `more` from the place `from` on behind the others, if all of them can lie so.
    /// `false`, with nothing changed, if one can't.
    fn takes_those_of(&mut self, more: &Look<'_>, from: usize) -> bool {
        if let Some(all) = T::all_of(more) {
            self.push_all(&all[from..]);
            return true;
        }
        let Look::Values(all) = more else {
            return false;
        };
        let all = &all[from..];
        if !all.iter().all(|item| T::of(item).is_some()) {
            return false;
        }
        if self.0.head.room() - self.len() < all.len() {
            self.make_room(all.len());
        }
        all.iter()
            .filter_map(T::of)
            .for_each(|item| self.push(item));
        true
    }

    /// Room for `more` items and for some that may follow them.
    ///
    /// # Panics
    ///
    /// Where a list can't say so many, or there is no memory for them.
    #[cold]
    #[inline(never)]
    fn make_room(&mut self, more: usize) {
        let len = self.len();
        self.begins_at_the_beginning();
        if self.0.head.room() - len >= more.max(len / 2) {
            // It was a queue: what was free in front is behind the items now.
            return;
        }
        let least = len.saturating_add(more).div_ceil(in_one::<T>());
        // (On a 32-bit machine memory ends before a list's numbers do.)
        let most = (OfAList::MOST / in_one::<T>()).min(isize::MAX as usize / size_of::<Value>());
        if least > most {
            no_room(least);
        }
        let values = least.max(self.whole().saturating_mul(2));
        self.has_memory_for(values.clamp(FIRST, most));
    }

    /// The memory is as much as so many values take, which is more than there is, and the items
    /// are where it begins. None is free in front of them.
    ///
    /// # Panics
    ///
    /// Where there isn't so much.
    fn has_memory_for(&mut self, values: usize) {
        let (len, now) = (self.len(), self.whole());
        debug_assert!(self.0.head.gone() == 0 && values > now);
        if now == 0 || self.0.is_own() {
            // SAFETY: the layout has a size, since `values` isn't zero. The items lie in the block,
            // or there are none, and the new memory has room for more.
            unsafe {
                let layout = elsewhere(values);
                let Some(to) = NonNull::new(alloc(layout).cast::<Value>()) else {
                    handle_alloc_error(layout)
                };
                std::ptr::copy_nonoverlapping(self.first().as_ptr(), to.cast().as_ptr(), len);
                self.lies_at(to, values);
            }
            return;
        }
        // SAFETY: the memory is as much as `now` values take, and came from the allocator for
        // that layout (7). It begins where the first item lies. Nobody has it meanwhile.
        unsafe {
            let (was, layout) = (elsewhere(now), elsewhere(values));
            let to = realloc(self.first().cast().as_ptr(), was, layout.size());
            let Some(to) = NonNull::new(to.cast::<Value>()) else {
                handle_alloc_error(layout)
            };
            self.lies_at(to, values);
        }
    }

    /// What lies elsewhere is given back, with whatever is in it. The row has none then, and says so.
    #[inline(always)]
    fn gives_memory_back(&mut self) {
        let (gone, whole) = (self.0.head.gone(), self.whole());
        // SAFETY: the memory begins so many places in front of the first item, is as much as `whole`
        // values take, and came from the allocator for that layout (7). Nobody goes there again.
        unsafe { dealloc(self.first().sub(gone).cast().as_ptr(), elsewhere(whole)) };
        self.0.head.lie_at(NonNull::dangling());
        self.0.head.has_room(0);
        self.0.head.has_gone(0);
    }

    /// `item` as the first of a list that has nothing in it, and no memory either more often than
    /// not.
    #[inline(always)]
    fn begins_with(&mut self, item: T) {
        debug_assert!(self.len() == 0 && self.0.head.gone() == 0);
        if self.0.head.room() == 0 {
            let layout = const { elsewhere(FIRST) };
            // SAFETY: the layout has a size.
            let Some(to) = NonNull::new(unsafe { alloc(layout) }.cast::<Value>()) else {
                handle_alloc_error(layout)
            };
            self.lies_at(to, FIRST);
        }
        self.push_in_room(item);
    }

    /// A long list of values has at least twice the room that it needs once they lie as such. It
    /// gives the rest back.
    fn takes_no_more_than_it_needs(&mut self) {
        let (now, need) = (self.whole(), self.len().div_ceil(in_one::<T>()));
        if self.0.is_own() || now <= 2 * OWN || need == 0 {
            return;
        }
        debug_assert!(self.0.head.gone() == 0);
        // SAFETY: as in [`Lies::make_room`]. What is kept has all of the items in it.
        unsafe {
            let size = elsewhere(need).size();
            let to = realloc(self.first().cast().as_ptr(), elsewhere(now), size);
            // (Memory that can't be made smaller stays as it is.)
            if let Some(to) = NonNull::new(to.cast::<Value>()) {
                self.lies_at(to, need);
            }
        }
    }

    /// The items go to where the memory begins, if places are free in front of them.
    fn begins_at_the_beginning(&mut self) {
        let gone = self.0.head.gone();
        if gone == 0 {
            return;
        }
        let room = self.0.head.room();
        // SAFETY: the memory begins so many places in front of the first item (7), and the two
        // places may overlap.
        unsafe {
            let from = self.first();
            let to = from.sub(gone);
            std::ptr::copy(from.as_ptr(), to.as_ptr(), self.len());
            self.0.head.lie_at(to.cast());
        }
        self.0.head.has_room(room + gone);
        self.0.head.has_gone(0);
    }

    /// The item at the place `at`, which there is, taken out.
    ///
    /// One in the front half leaves a place free in front, as [`Row::remove`] does it: so a queue
    /// of numbers moves none of them. (Bools are moved, a byte each: what is free in front is said
    /// in the last place that is, and eight of them have room for that.)
    fn remove(&mut self, at: usize) -> T {
        let (first, len) = (self.first(), self.len());
        assert!(at < len, "a place past the end");
        // SAFETY: there is an item at that place (7). Those in front of it go one further, over
        // it, or those behind it one nearer. No other memory is written.
        let item = unsafe {
            let item = first.add(at).read();
            if at < len / 2 && size_of::<T>() == size_of::<u64>() && !self.0.is_own() {
                let (gone, room) = (self.0.head.gone(), self.0.head.room());
                let on = first.add(1);
                std::ptr::copy(first.as_ptr(), on.as_ptr(), at);
                self.0.head.lie_at(on.cast());
                self.0.head.has_room(room - 1);
                self.0.head.has_gone(gone + 1);
            } else {
                let to = first.as_ptr().add(at);
                std::ptr::copy(to.add(1), to, len - at - 1);
            }
            item
        };
        self.has_len(len - 1);
        item
    }

    /// `item` at the place `at`, which is one of the list's or its end. A place that is free in
    /// front is used for one in the front half. `false`, with nothing changed, for one there of a
    /// long list with no such place.
    fn insert(&mut self, at: usize, item: T) -> bool {
        let len = self.len();
        let gone = self.0.head.gone();
        if at < len / 2 && gone > 0 {
            let room = self.0.head.room();
            let from = self.first();
            // SAFETY: there is a free place in front of the first item (7), and what it said was read
            // above. Those in front of `at` go one nearer, and `item` to where the last of them was.
            unsafe {
                let to = from.sub(1);
                std::ptr::copy(from.as_ptr(), to.as_ptr(), at);
                to.add(at).write(item);
                self.0.head.lie_at(to.cast());
            }
            self.0.head.has_room(room + 1);
            self.0.head.has_gone(gone - 1);
            self.has_len(len + 1);
            return true;
        }
        if at < len / 2 && len > 4 * OWN {
            return false;
        }
        if len == self.0.head.room() {
            self.make_room(1);
        }
        // SAFETY: there is room for one more (7). Those from `at` on go one further.
        unsafe {
            let to = self.first().as_ptr().add(at);
            std::ptr::copy(to, to.add(1), len - at);
            to.write(item);
        }
        self.has_len(len + 1);
        true
    }

    /// The items as they lie.
    #[inline(always)]
    fn items(&self) -> &[T] {
        // SAFETY: so many are there (7), and they stay as they are while the row is borrowed.
        unsafe { std::slice::from_raw_parts(self.first().as_ptr(), self.len()) }
    }

    /// The list is one of values from here on, with the same items, and `busy` is for whoever
    /// calls this to say.
    ///
    /// It has them where it had them if there's as much memory as they need as values. That is so
    /// for all that a list begins with: four items in the 64 bytes that the first one took. Else the
    /// memory grows first, and they become values in there. So a long list takes no more meanwhile
    /// than it does afterwards: its numbers and its values are never there both.
    ///
    /// # Panics
    ///
    /// Where there is no memory for them as values.
    fn becomes_plain(self) {
        let len = self.len();
        let mut lies = self;
        lies.begins_at_the_beginning();
        if len > lies.whole() {
            // (On a 32-bit machine memory ends before a list's numbers do.)
            if len > OfAList::MOST.min(isize::MAX as usize / size_of::<Value>()) {
                no_room(len);
            }
            lies.has_memory_for(len);
        }
        let values = lies.whole();
        let from = lies.first();
        let row = lies.0;
        row.head.flat = [0; 3];
        *row.head.state.get_mut() &= !block::KIND_BITS;
        row.head.has_room(values);
        let to = row.head.items().as_ptr();
        for at in (0..len).rev() {
            // SAFETY: `at` is one of the items, and there is room for a value at the same place,
            // `at` values on (7). From the last to the first: a value lies over no item that is
            // still to be read, since those lie in front of it. But for the first one, which lies
            // where its value goes: it's read before that is written.
            unsafe {
                let item = from.as_ptr().add(at).read();
                to.add(at).write(item.value());
            }
        }
        row.head.has_len(len);
    }
}

impl Row<usize> {
    #[inline(always)]
    fn kind(&self) -> u16 {
        self.head.state.get() & block::KIND_BITS
    }

    /// How many items it has, however they lie.
    #[inline(always)]
    fn many_of_any(&self) -> usize {
        let [ints, floats, bools] = self.head.flat;
        self.head.many() | (ints | floats | bools) as usize
    }

    /// Whether as much memory as this empty list of values has can be said in `T`s. (It has four
    /// gigabytes if it can't.)
    fn can_be_for<T: Flat>(&self) -> bool {
        self.head.gone() + self.head.room() <= OfAList::MOST / in_one::<T>()
    }

    /// An empty list of values has its memory for `T`s from here on. `busy` is for whoever calls
    /// this to say.
    #[inline(always)]
    fn is_for<T: Flat>(&mut self) -> Lies<'_, T> {
        debug_assert!(self.is_empty() && self.kind() == 0 && self.can_be_for::<T>());
        let gone = self.head.gone();
        if gone > 0 {
            // SAFETY: the memory begins so many places in front (5).
            self.head.lie_at(unsafe { self.head.items().sub(gone) });
            self.head.has_gone(0);
        }
        let values = self.head.room() + gone;
        self.head.has_room(values * in_one::<T>());
        *self.head.state.get_mut() |= T::KIND;
        Lies(self, PhantomData)
    }

    /// Whichever items it has, it's a list of values from here on.
    #[cold]
    #[inline(never)]
    fn is_plain_now(&mut self) {
        match self.kind() {
            block::INTS => Lies::<i64>(self, PhantomData).becomes_plain(),
            block::FLOATS => Lies::<f64>(self, PhantomData).becomes_plain(),
            block::BOOLS => Lies::<u8>(self, PhantomData).becomes_plain(),
            _ => {}
        }
    }
}

/// A list's items, as they lie.
pub enum Look<'h> {
    Values(Reading<'h, AList>),
    Ints(Flats<'h, i64>),
    Floats(Flats<'h, f64>),
    Bools(Flats<'h, u8>),
}

/// Somebody reads a list whose items lie as such, until this is dropped.
pub struct Flats<'h, T: Flat> {
    at: At<AList>,
    held: PhantomData<(&'h Held<AList>, T)>,
}

impl<T: Flat> Deref for Flats<'_, T> {
    type Target = [T];

    #[inline(always)]
    fn deref(&self) -> &[T] {
        // SAFETY: `busy` says that somebody reads the list for as long as this is there, so
        // nobody changes it or makes it one of values (3), and such items are what it has: that
        // was asked when this was made (7).
        unsafe {
            let row = &(*self.at.part()).row;
            let many = row.head.flat[T::LENGTH] as usize;
            std::slice::from_raw_parts(row.head.items().cast().as_ptr(), many)
        }
    }
}

impl<T: Flat> Drop for Flats<'_, T> {
    #[inline(always)]
    fn drop(&mut self) {
        let busy = self.at.busy();
        busy.set(busy.get() - 1);
    }
}

/// A list's items as values, for one who only reads them.
///
/// **The list stays as it is.** One that has its items as such gives a copy of them, and that is
/// the point of this: machine code keeps where a list's items lie over everything that only
/// reads. Whoever is asked often, or for one item of many, has a better way ([`Held::look`],
/// [`Held::item`]).
pub enum AsValues<'h> {
    Here(Reading<'h, AList>),
    Copied(Vec<Value>),
}

impl Deref for AsValues<'_> {
    type Target = [Value];

    #[inline(always)]
    fn deref(&self) -> &[Value] {
        match self {
            AsValues::Here(here) => here,
            AsValues::Copied(all) => all,
        }
    }
}

/// So many numbers at a time are made values for one who reads them ([`Look::in_pieces`]).
const PIECE: usize = 64;

/// Up to here `busy` of a list whose items lie as such counts who reads it.
const MOST_READERS: i32 = block::FLAT + (1 << 30);

impl Held<AList> {
    /// The items, as they lie.
    ///
    /// # Panics
    ///
    /// Where somebody changes the list just now.
    #[inline]
    #[track_caller]
    pub fn look(&self) -> Look<'_> {
        let busy = self.at.busy();
        if busy.get() >= 0 {
            return Look::Values(self.borrow());
        }
        if busy.get() >= MOST_READERS {
            is_changed();
        }
        busy.set(busy.get() + 1);
        // SAFETY: nobody changes it, or `busy` would say so (3).
        let kind = unsafe { &(*self.at.part()).row }.kind();
        fn of<'h, T: Flat>(at: At<AList>) -> Flats<'h, T> {
            Flats {
                at,
                held: PhantomData,
            }
        }
        match kind {
            block::INTS => Look::Ints(of(self.at)),
            block::FLOATS => Look::Floats(of(self.at)),
            _ => Look::Bools(of(self.at)),
        }
    }

    /// The items as values, for one who only reads them ([`AsValues`]).
    ///
    /// # Panics
    ///
    /// Where somebody changes the list just now.
    #[inline(always)]
    #[track_caller]
    pub fn items(&self) -> AsValues<'_> {
        match self.plain() {
            Some(here) => AsValues::Here(here),
            None => self.copied_as_values(),
        }
    }

    /// [`Held::items`] of a list that has them as such.
    #[inline(never)]
    #[track_caller]
    fn copied_as_values(&self) -> AsValues<'_> {
        match self.look() {
            Look::Values(here) => AsValues::Here(here),
            other => {
                counted::a_copy(other.len());
                AsValues::Copied(other.to_vec())
            }
        }
    }

    /// A copy of all items, as values.
    #[track_caller]
    pub fn copied(&self) -> Vec<Value> {
        self.look().to_vec()
    }

    /// A list of the items from the place `of.start` on up to `of.end`, which there are. They lie
    /// in it as they lie here: nobody looks what they are.
    #[inline]
    #[track_caller]
    pub fn part(&self, of: std::ops::Range<usize>) -> Held<AList> {
        match self.plain() {
            Some(all) => Held::with_copies(&all[of]),
            None => self.part_of_numbers(of),
        }
    }

    /// A list of these.
    #[inline(always)]
    fn with_copies(all: &[Value]) -> Held<AList> {
        let mut new = New::<AList>::with_room(all.len());
        let mut items = all.iter();
        let _ = new.row.fill(all.len(), |_| Some(copy_of(items.next()?)));
        new.into()
    }

    /// [`Held::part`] of a list that has its items as such.
    #[inline(never)]
    #[track_caller]
    fn part_of_numbers(&self, of: std::ops::Range<usize>) -> Held<AList> {
        match self.look() {
            Look::Values(all) => Held::with_copies(&all[of]),
            Look::Ints(all) => Held::of_all(&all[of]),
            Look::Floats(all) => Held::of_all(&all[of]),
            Look::Bools(all) => Held::of_all(&all[of]),
        }
    }

    /// What its memory is for: [`block::INTS`] and its like, or 0 for values.
    #[inline(always)]
    fn kind(&self) -> u16 {
        // SAFETY: nobody changes it while this reads (3).
        unsafe { &(*self.at.part()).row }.kind()
    }

    /// Whether there is memory for the items of both, where this one's lie or elsewhere
    /// ([`crate::value::may_have`]). Nobody has it open.
    #[inline]
    fn may_take(&self, more: &Held<AList>) -> bool {
        // SAFETY: nobody changes it while this reads (3).
        let room = unsafe { &(*self.at.part()).row }.capacity();
        let many = self.len() + more.len();
        crate::value::may_have(many, self.kind() == more.kind() && many <= room)
    }

    /// All items of `more` behind the ones that are here. `false`, with nothing changed, where
    /// somebody has this list open, or changes the other, and where there is no memory for so many.
    /// The two may be one.
    ///
    /// They lie as the ones here do, if all of them can: numbers go to numbers as such, though the
    /// other list has them as values. Where one can't, this is a list of values from here on. One
    /// that has no memory yet chooses by what comes, as it does with a push.
    #[inline]
    pub fn takes(&self, more: &Held<AList>) -> bool {
        if self.at.busy().get() == 0 && !Held::ptr_eq(self, more) {
            // SAFETY: nobody has this one open (3).
            let has_memory = unsafe { &(*self.at.part()).row }.head.room() > 0;
            let all = more.plain();
            let all = all.filter(|all| has_memory || !all.first().is_some_and(is_a_number));
            if let Some(all) = all {
                if !self.may_take(more) {
                    return false;
                }
                // SAFETY: nobody has this one open (3), and the other is another.
                let row = unsafe { &mut (*self.at.part()).row };
                row.extend(all.iter().map(copy_of));
                return true;
            }
        }
        self.takes_in(more)
    }

    /// [`Held::takes`] where one of the two has its items as such, or they are one.
    #[inline(never)]
    fn takes_in(&self, more: &Held<AList>) -> bool {
        if !matches!(self.at.busy().get(), 0 | block::FLAT) || !more.can_be_read() {
            return false;
        }
        if !self.may_take(more) {
            return false;
        }
        // SAFETY: nobody has this one open (3).
        let has_no_memory = unsafe { &(*self.at.part()).row }.head.room() == 0;
        if has_no_memory && self.at.busy().get() == 0 {
            let Some(first) = more.item(0) else {
                return true;
            };
            if is_a_number(&first) {
                self.push_item_by_its_kind(first);
                return self.takes_from(more, 1);
            }
        }
        more.is_empty() || self.takes_from(more, 0)
    }

    /// [`Held::takes`], from the item at `from` on.
    fn takes_from(&self, more: &Held<AList>, from: usize) -> bool {
        if Held::ptr_eq(self, more) {
            let all = self.part(from..self.len());
            return self.takes_from(&all, 0);
        }
        let look = more.look();
        // SAFETY: nobody has this one open (3): that was asked, and the other is another.
        let row = unsafe { &mut (*self.at.part()).row };
        let is_done = match row.kind() {
            block::INTS => Lies::<i64>(row, PhantomData).takes_those_of(&look, from),
            block::FLOATS => Lies::<f64>(row, PhantomData).takes_those_of(&look, from),
            block::BOOLS => Lies::<u8>(row, PhantomData).takes_those_of(&look, from),
            _ => false,
        };
        if !is_done {
            if row.kind() != 0 {
                counted::made_plain(row.many_of_any());
                row.is_plain_now();
                self.at.busy().set(0);
            }
            look.put_behind(from, row);
        }
        true
    }

    /// A new list of the items of this one and those of `more` behind them. They lie in it as this
    /// one's do, if all of the other's can lie so too.
    #[inline]
    pub fn joined(&self, more: &Held<AList>) -> Held<AList> {
        let (Some(some), Some(more)) = (self.plain(), more.plain()) else {
            return self.numbers_joined(more);
        };
        let mut new = New::<AList>::with_room(some.len() + more.len());
        new.row.extend(some.iter().map(copy_of));
        new.row.extend(more.iter().map(copy_of));
        new.into()
    }

    /// [`Held::joined`] where one of the two has its items as such.
    #[inline(never)]
    fn numbers_joined(&self, more: &Held<AList>) -> Held<AList> {
        fn of<T: Flat>(some: &[T], more: &Look<'_>) -> Option<Held<AList>> {
            if let Some(more) = T::all_of(more) {
                let many = some.len() + more.len();
                return Some(Held::with_so_many::<T>(many, |to| {
                    // SAFETY: there is room for all of these, in memory that is the new list's alone.
                    unsafe {
                        let to = to.as_ptr();
                        std::ptr::copy_nonoverlapping(some.as_ptr(), to, some.len());
                        std::ptr::copy_nonoverlapping(
                            more.as_ptr(),
                            to.add(some.len()),
                            more.len(),
                        );
                    }
                    many
                }));
            }
            let mut all_can = false;
            let made = Held::with_these(some.len() + more.len(), |mut to| {
                to.push_all(some);
                all_can = to.takes_those_of(more, 0);
            });
            all_can.then_some(made)
        }
        // (One with nothing in it has nothing to say about how they lie.)
        if self.is_empty() {
            return more.part(0..more.len());
        }
        let (some, more) = (self.look(), more.look());
        let numbers = match &some {
            Look::Values(_) => None,
            Look::Ints(some) => of(some, &more),
            Look::Floats(some) => of(some, &more),
            Look::Bools(some) => of(some, &more),
        };
        numbers.unwrap_or_else(|| {
            let mut new = New::<AList>::with_room(some.len() + more.len());
            some.put_behind(0, &mut new.row);
            more.put_behind(0, &mut new.row);
            new.into()
        })
    }

    /// The address where the items lie, with room for one more of their kind behind them.
    ///
    /// # Panics
    ///
    /// Where somebody has the list open, or there is no memory for more.
    pub fn makes_room(&self) -> u64 {
        fn of<T: Flat>(row: &mut Row<usize>) {
            let mut lies = Lies::<T>(row, PhantomData);
            if lies.len() == lies.0.head.room() {
                lies.make_room(1);
            }
        }
        if self.at.busy().get() != block::FLAT {
            let mut list = self.borrow_mut();
            list.row_mut().reserve(1);
            return list.row().items_lie_at();
        }
        // SAFETY: nobody has it open (3).
        let row = unsafe { &mut (*self.at.part()).row };
        match row.kind() {
            block::INTS => of::<i64>(row),
            block::FLOATS => of::<f64>(row),
            _ => of::<u8>(row),
        }
        row.items_lie_at()
    }

    /// The items are values from here on, whatever they were, with room for `more` behind them: the
    /// address where the first one lies.
    ///
    /// This is for code that nobody could tell how the items lie, and that takes every list for one of
    /// values. What only looks at a list for a script never does this: other code may expect its
    /// numbers as such.
    ///
    /// # Panics
    ///
    /// Where somebody has the list open, or there is no memory for that.
    #[inline(always)]
    pub fn made_plain(&self, more: usize) -> u64 {
        if self.at.busy().get() != 0 {
            return self.made_plain_now(more);
        }
        // SAFETY: nobody has it open (3), and making room calls nothing of anybody's.
        let row = unsafe { &mut (*self.at.part()).row };
        if more > 0 {
            row.reserve(more);
        }
        row.items_lie_at()
    }

    #[cold]
    #[inline(never)]
    fn made_plain_now(&self, more: usize) -> u64 {
        let mut list = self.borrow_mut();
        if more > 0 {
            list.row_mut().reserve(more);
        }
        list.row().items_lie_at()
    }

    /// The tag and the word of the item at the place `at`, which is lent: no holder is counted
    /// for it. `None` where there is no such place, or somebody changes the list just now.
    #[inline]
    pub fn lends_item(&self, at: usize) -> Option<(u8, u64)> {
        if self.at.busy().get() >= 0 {
            // SAFETY: nobody changes it, and nobody can as long as this runs.
            let row = unsafe { &(*self.at.part()).row };
            return row.get(at).map(cig_native::value::taken_apart);
        }
        // (A number has no holders.)
        self.item(at)
            .map(|item| cig_native::value::taken_apart(&item))
    }

    /// A list with nothing in it, whose memory is for `room` items of `kind` ([`block::INTS`] and
    /// its like), or for values where that says none.
    pub fn empty_of(kind: u16, room: usize) -> Held<AList> {
        match kind {
            block::INTS => Held::with_so_many::<i64>(room, |_| 0),
            block::FLOATS => Held::with_so_many::<f64>(room, |_| 0),
            block::BOOLS => Held::with_so_many::<u8>(room, |_| 0),
            _ => New::<AList>::with_room(room).0,
        }
    }

    /// How its items lie, for a record of what an instruction met. One with no memory yet says
    /// nothing, and neither does one that somebody changes just now.
    pub fn lies(&self) -> Lists {
        if !self.can_be_read() {
            return Lists::NONE;
        }
        // SAFETY: nobody changes it while this reads, and nobody can as long as it does (3).
        let row = unsafe { &(*self.at.part()).row };
        match row.kind() {
            0 if row.head.room() == 0 => Lists::NONE,
            kind => Lists::of_kind(kind),
        }
    }

    /// Whether it has its items as such, which are numbers or bools then.
    #[inline(always)]
    pub fn has_numbers(&self) -> bool {
        self.at.busy().get() < 0
    }

    /// The items lie as such from here on, if they are values and all of one kind that can. The
    /// list has one holder, who has just made it.
    pub fn settles(&self) {
        if self.at.busy().get() != 0 || Held::strong_count(self) != 1 {
            return;
        }
        // SAFETY: nobody has it open (3).
        let row = unsafe { &mut (*self.at.part()).row };
        if row.settles() {
            self.at.busy().set(block::FLAT);
        }
    }

    /// How many items of its kind have room where they lie.
    #[cfg(test)]
    pub(crate) fn room(&self) -> usize {
        // SAFETY: nobody has it to change it while a test asks.
        unsafe { &(*self.at.part()).row }.capacity()
    }

    /// Whether its items lie as such, or would if it had any.
    #[cfg(test)]
    pub(crate) fn is_of_numbers(&self) -> bool {
        self.at.busy().get() < -1
    }

    /// Whether nobody changes it just now.
    #[inline(always)]
    pub fn can_be_read(&self) -> bool {
        !(MOST_READERS..0).contains(&self.at.busy().get())
    }

    /// This list has the numbers of `of` from here on, written over its own in the memory that it has.
    /// `false`, with nothing changed, where that can't be: both have to have theirs as such and of one
    /// kind, nobody else may have this one, and all have to find room. A loop that writes to the list it
    /// walks walks a copy, and its next walk has that one's memory.
    ///
    /// Nor does it keep the room of more than `kept` items for less than an eighth of that.
    pub fn has_those_of(&self, of: &Held<AList>, kept: usize) -> bool {
        fn over<T: Flat>(row: &mut Row<usize>, numbers: &[T], kept: usize) -> bool {
            let mut lies = Lies::<T>(row, PhantomData);
            let room = lies.0.head.room();
            if numbers.len() > room || room > kept && room / 8 > numbers.len() {
                return false;
            }
            lies.has_len(0);
            lies.push_all(numbers);
            true
        }
        let is_free = self.at.busy().get() == block::FLAT && Held::strong_count(self) == 1;
        if !is_free || Held::ptr_eq(self, of) {
            return false;
        }
        let numbers = of.look();
        // SAFETY: nobody has this one open (3), and the other is another.
        let row = unsafe { &mut (*self.at.part()).row };
        match (row.kind(), &numbers) {
            (block::INTS, Look::Ints(numbers)) => over(row, numbers, kept),
            (block::FLOATS, Look::Floats(numbers)) => over(row, numbers, kept),
            (block::BOOLS, Look::Bools(numbers)) => over(row, numbers, kept),
            _ => false,
        }
    }

    /// A list of `total` items, which are this one's over and over, if it has them as such.
    pub fn rounds(&self, total: usize) -> Option<Held<AList>> {
        fn of<T: Flat>(round: &[T], total: usize) -> Held<AList> {
            Held::with_these(total, |mut to| match round {
                [] => {}
                [one] => (0..total).for_each(|_| to.push(*one)),
                round => {
                    let mut left = total;
                    while left > 0 {
                        let more = round.len().min(left);
                        to.push_all(&round[..more]);
                        left -= more;
                    }
                }
            })
        }
        match self.look() {
            Look::Values(_) => None,
            Look::Ints(all) => Some(of(&all, total)),
            Look::Floats(all) => Some(of(&all, total)),
            Look::Bools(all) => Some(of(&all, total)),
        }
    }

    /// How many items it has.
    ///
    /// # Panics
    ///
    /// Where somebody changes the list just now.
    #[inline(always)]
    #[track_caller]
    pub fn len(&self) -> usize {
        if !self.can_be_read() {
            is_changed();
        }
        // SAFETY: nobody changes it, and nobody can as long as this runs.
        unsafe { &(*self.at.part()).row }.many_of_any()
    }

    #[inline(always)]
    #[track_caller]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// A copy of the item at the place `at`. `None` where there is no such place, and where
    /// somebody changes the list just now.
    #[inline(always)]
    pub fn item(&self, at: usize) -> Option<Value> {
        let busy = self.at.busy().get();
        if busy >= 0 {
            // SAFETY: nobody changes it, and nobody can as long as this runs: a holder more is
            // counted, and nothing else is called.
            let row = unsafe { &(*self.at.part()).row };
            return Some(copy_of(row.get(at)?));
        }
        if busy >= MOST_READERS {
            return None;
        }
        // SAFETY: nobody changes it here either. Such items are there if one of the lengths says so
        // (7), and none is more than a number.
        unsafe {
            let head = &(*self.at.part()).row.head;
            let first = head.items();
            if at < head.flat[<i64 as Flat>::LENGTH] as usize {
                return Some(first.cast::<i64>().add(at).read().value());
            }
            if at < head.flat[<f64 as Flat>::LENGTH] as usize {
                return Some(first.cast::<f64>().add(at).read().value());
            }
            if at < head.flat[<u8 as Flat>::LENGTH] as usize {
                return Some(first.cast::<u8>().add(at).read().value());
            }
        }
        None
    }

    /// The first place with an item that equals `wanted`, by cig's own equality, in a list that has its
    /// items as such. `None` in any other.
    ///
    /// Numbers are held against each other, and nothing is called that could change the list. So nobody
    /// is counted as one who reads it.
    ///
    /// # Panics
    ///
    /// Where somebody changes the list just now.
    #[inline(always)]
    #[track_caller]
    pub fn place_of_a_number(&self, wanted: &Value) -> Option<usize> {
        #[inline(always)]
        fn of<T: Flat>(row: &Row<usize>, is: impl Fn(&T) -> bool) -> Option<usize> {
            let many = row.head.flat[T::LENGTH] as usize;
            // SAFETY: so many of them lie there, side by side (7), and nobody changes them while
            // this runs.
            let all = unsafe { std::slice::from_raw_parts(row.head.items().cast().as_ptr(), many) };
            all.iter().position(is)
        }
        if !self.can_be_read() {
            is_changed();
        }
        // SAFETY: nobody changes it, and nobody can as long as this runs.
        let row = unsafe { &(*self.at.part()).row };
        match (row.kind(), wanted) {
            (block::INTS, Value::Int(n)) => of::<i64>(row, |item| item == n),
            (block::INTS, Value::Float(x)) => of::<i64>(row, |item| *item as f64 == x.get()),
            (block::FLOATS, Value::Float(x)) => of::<f64>(row, |item| *item == x.get()),
            (block::FLOATS, Value::Int(n)) => of::<f64>(row, |item| *item == *n as f64),
            (block::BOOLS, Value::Bool(is)) => of::<u8>(row, |item| (*item != 0) == is.get()),
            // A number equals no bool, no text and no list.
            _ => None,
        }
    }

    /// `value` in place of the item at the place `at`, if the list has its items as such and it's
    /// of their kind. `false`, with nothing changed, for any other: that goes by way of
    /// [`Held::borrow_mut`].
    #[inline(always)]
    pub fn put_item(&self, at: usize, value: &Value) -> bool {
        if self.at.busy().get() != block::FLAT {
            return false;
        }
        // SAFETY: nobody has it open (3).
        let row = unsafe { &mut (*self.at.part()).row };
        #[inline(always)]
        fn puts<T: Flat>(row: &mut Row<usize>, at: usize, item: T) -> bool {
            // (Of a list of another kind this length is zero.)
            let lies = Lies::<T>(row, PhantomData);
            let is_there = at < lies.len();
            if is_there {
                // SAFETY: there is an item at that place (7).
                unsafe { lies.first().add(at).write(item) };
            }
            is_there
        }
        match value {
            Value::Int(n) => puts::<i64>(row, at, *n),
            Value::Float(x) => puts::<f64>(row, at, x.get()),
            Value::Bool(is) => puts::<u8>(row, at, u8::from(is.get())),
            _ => false,
        }
    }

    /// `value` behind the other items.
    ///
    /// **A list chooses how its items lie when it gets its first memory.** `[]` has none, and the
    /// first item says it. A list whose memory is for values goes on with values, also when it has
    /// run empty. So a push to one of those is what it always was: is there room?
    ///
    /// The value is given back where somebody has the list open, or walks it: that is for
    /// [`Held::borrow_mut`] to say.
    #[inline(always)]
    pub fn push_item(&self, value: Value) -> Result<(), Value> {
        let busy = self.at.busy().get();
        if busy == 0 {
            // SAFETY: nobody has it open (3), and nothing of anybody's is called.
            let row = unsafe { &mut (*self.at.part()).row };
            if let Err(value) = row.push_in_room(value) {
                // (No memory for more, or none yet: then a number says how all of them lie.)
                match row.is_empty() && is_a_number(&value) {
                    true => self.begins_with_a_number(value),
                    false => row.push_elsewhere(value),
                }
            }
            return Ok(());
        }
        if busy != block::FLAT {
            return Err(value);
        }
        // SAFETY: as above.
        let row = unsafe { &mut (*self.at.part()).row };
        let is_put = match (&value, row.kind()) {
            (Value::Int(n), block::INTS) => Lies::<i64>(row, PhantomData).push_in_room(*n),
            (Value::Float(x), block::FLOATS) => Lies::<f64>(row, PhantomData).push_in_room(x.get()),
            (Value::Bool(is), block::BOOLS) => {
                Lies::<u8>(row, PhantomData).push_in_room(u8::from(is.get()))
            }
            _ => false,
        };
        match is_put {
            // (It owns nothing.)
            true => std::mem::forget(value),
            false => self.push_item_by_its_kind(value),
        }
        Ok(())
    }

    /// The next item of a literal that is put together in parts. It has room for all of them from
    /// the start, and its first item says how they lie.
    pub fn append_item(&self, value: Value) -> Result<(), Value> {
        if self.at.busy().get() == 0 && self.is_empty() {
            self.push_item_by_its_kind(value);
            return Ok(());
        }
        self.push_item(value)
    }

    /// The first item of a list that has no memory yet, and nobody open: a number, which says how all
    /// of them lie.
    #[inline(never)]
    fn begins_with_a_number(&self, value: Value) {
        // SAFETY: that's what whoever calls this has asked (3).
        let row = unsafe { &mut (*self.at.part()).row };
        let may_be = may_be_flat() && row.capacity() == 0 && row.head.gone() == 0;
        match &value {
            Value::Int(n) if may_be => row.is_for::<i64>().begins_with(*n),
            Value::Float(x) if may_be => row.is_for::<f64>().begins_with(x.get()),
            Value::Bool(is) if may_be => row.is_for::<u8>().begins_with(u8::from(is.get())),
            _ => return self.push_item_by_its_kind(value),
        }
        // (It owns nothing.)
        std::mem::forget(value);
        self.at.busy().set(block::FLAT);
    }

    /// The same for a list with no room for one more, or that has its items as such and gets one of
    /// another kind. An empty one chooses. Nobody has it open.
    #[cold]
    #[inline(never)]
    fn push_item_by_its_kind(&self, value: Value) {
        let busy = self.at.busy();
        // SAFETY: that's what whoever calls this has asked (3).
        let row = unsafe { &mut (*self.at.part()).row };
        fn is_put<T: Flat>(row: &mut Row<usize>, value: &Value) -> bool {
            let mut lies = Lies::<T>(row, PhantomData);
            T::of(value).map(|item| lies.push(item)).is_some()
        }
        let is_done = match row.kind() {
            block::INTS => is_put::<i64>(row, &value),
            block::FLOATS => is_put::<f64>(row, &value),
            block::BOOLS => is_put::<u8>(row, &value),
            _ => false,
        };
        if is_done {
            return;
        }
        // An item of another kind, or the first one.
        let many = row.many_of_any();
        if row.kind() != 0 {
            if many > 0 {
                counted::made_plain(many);
            }
            row.is_plain_now();
            busy.set(0);
        }
        if many == 0 && may_be_flat() {
            let is_flat = match &value {
                Value::Int(n) if row.can_be_for::<i64>() => {
                    row.is_for::<i64>().begins_with(*n);
                    true
                }
                Value::Float(x) if row.can_be_for::<f64>() => {
                    row.is_for::<f64>().begins_with(x.get());
                    true
                }
                Value::Bool(is) if row.can_be_for::<u8>() => {
                    row.is_for::<u8>().begins_with(u8::from(is.get()));
                    true
                }
                _ => false,
            };
            if is_flat {
                busy.set(block::FLAT);
                return;
            }
        }
        row.push(value);
    }

    /// The last item, taken out. `Err` where somebody has the list open, or walks it.
    #[inline]
    pub fn pop_item(&self) -> Result<Option<Value>, Busy> {
        let busy = self.at.busy().get();
        if busy != 0 && busy != block::FLAT {
            return Err(Busy);
        }
        // SAFETY: nobody has it open (3), and nothing of anybody's is called.
        let row = unsafe { &mut (*self.at.part()).row };
        if busy == 0 {
            return Ok(row.pop());
        }
        fn last<T: Flat>(row: &mut Row<usize>) -> Option<Value> {
            let mut lies = Lies::<T>(row, PhantomData);
            let item = lies.items().last().copied()?;
            let len = lies.len();
            lies.has_len(len - 1);
            Some(item.value())
        }
        Ok(match row.kind() {
            block::INTS => last::<i64>(row),
            block::FLOATS => last::<f64>(row),
            _ => last::<u8>(row),
        })
    }

    /// `value` at the place `at`, and those from there on one further, if the list has its items as
    /// such and it's of their kind. `false`, with nothing changed, for any other, for a place that
    /// isn't there, and where many items would be moved each time: [`Row::insert`] has a way to
    /// put things in front of a long list.
    pub fn insert_item(&self, at: usize, value: &Value) -> bool {
        if self.at.busy().get() != block::FLAT || at > self.len() {
            return false;
        }
        // SAFETY: nobody has it open (3).
        let row = unsafe { &mut (*self.at.part()).row };
        match (value, row.kind()) {
            (Value::Int(n), block::INTS) => Lies::<i64>(row, PhantomData).insert(at, *n),
            (Value::Float(x), block::FLOATS) => Lies::<f64>(row, PhantomData).insert(at, x.get()),
            (Value::Bool(is), block::BOOLS) => {
                Lies::<u8>(row, PhantomData).insert(at, u8::from(is.get()))
            }
            _ => false,
        }
    }

    /// The item at the place `at`, taken out, if the list has its items as such and there is such
    /// a place. `None`, with nothing changed, for any other: that goes by way of
    /// [`Held::borrow_mut`].
    pub fn remove_item(&self, at: usize) -> Option<Value> {
        if self.at.busy().get() != block::FLAT || at >= self.len() {
            return None;
        }
        // SAFETY: nobody has it open (3).
        let row = unsafe { &mut (*self.at.part()).row };
        Some(match row.kind() {
            block::INTS => Lies::<i64>(row, PhantomData).remove(at).value(),
            block::FLOATS => Lies::<f64>(row, PhantomData).remove(at).value(),
            _ => Lies::<u8>(row, PhantomData).remove(at).value(),
        })
    }

    /// A list of these, which has them as such: in its own block, if they are few.
    #[inline]
    pub fn of_these<T: Flat>(items: impl ExactSizeIterator<Item = T>) -> Held<AList> {
        // (If it gives more than it had said, room is made for them.)
        Held::with_these(items.len(), |mut to| items.for_each(|item| to.push(item)))
    }

    /// A list of so many items, which `item` gives by their number, if each of them is a `T`.
    /// `None` at the first one that isn't.
    #[inline(always)]
    pub fn of_so_many<T: Flat>(
        many: usize,
        mut item: impl FnMut(usize) -> Option<T>,
    ) -> Option<Held<AList>> {
        let mut are_all = true;
        let made = Held::with_so_many(many, |to| {
            for at in 0..many {
                let Some(item) = item(at) else {
                    are_all = false;
                    return at;
                };
                // SAFETY: there is room for `many` from this address on: that's what it is.
                unsafe { to.add(at).write(item) };
            }
            many
        });
        are_all.then_some(made)
    }

    /// A list of up to `many` `T`s. `puts` writes them side by side from the address that it's
    /// given, which has room for so many, and says how many it wrote.
    ///
    /// A few are in the list's own block, and that is all there is to write: head and items.
    #[inline(always)]
    fn with_so_many<T: Flat>(many: usize, puts: impl FnOnce(NonNull<T>) -> usize) -> Held<AList> {
        let own = takes::<T>(many);
        if own > OWN || !may_be_flat() {
            return Held::with_these(many, |mut to| {
                let put = puts(to.first());
                assert!(put <= many, "more than there is room for");
                to.has_len(put);
            });
        }
        let layout = layout::<AList>(own);
        // SAFETY: a head has more than no bytes, so a block does.
        let block = unsafe { alloc(layout) }.cast::<Head<AList>>();
        let Some(at) = NonNull::new(block) else {
            handle_alloc_error(layout)
        };
        // SAFETY: as in [`New::with_room`]: the items lie right behind the head, and there is room
        // for `own` values, which is for `many` items at least.
        let items = unsafe { at.add(1) }.cast::<Value>();
        let put = puts(items.cast());
        assert!(put <= many, "more than there is room for");
        let mut row = OfAList::new(items, own);
        *row.state.get_mut() |= T::KIND;
        row.room = (own * in_one::<T>()) as u32;
        row.flat[T::LENGTH] = put as u32;
        // SAFETY: the block is this moment's, and as large and aligned as a head is.
        unsafe {
            at.write(Head {
                count: Cell::new(1),
                _wide: [0; WIDE],
                busy: Cell::new(block::FLAT),
                captured: Cell::new(0),
                state: (),
                part: PartHead { beside: (), row },
            });
        }
        drops::one_more();
        Held {
            at: At(at),
            own: PhantomData,
        }
    }

    /// A new list of the same numbers, which one of the three changes before anybody else has it:
    /// what `sort` and `reverse` give. `None` of a list of values.
    pub fn changed(
        &self,
        ints: impl FnOnce(&mut [i64]),
        floats: impl FnOnce(&mut [f64]),
        bools: impl FnOnce(&mut [u8]),
    ) -> Option<Held<AList>> {
        fn all<T: Flat>(of: &[T], change: impl FnOnce(&mut [T])) -> Held<AList> {
            let made = Held::of_all(of);
            // SAFETY: nobody else has it (3), it has these items (7), and a change of numbers
            // calls nothing that could come to it.
            unsafe {
                let row = &mut (*made.at.part()).row;
                if row.kind() == T::KIND {
                    let lies = Lies::<T>(row, PhantomData);
                    let (first, many) = (lies.first().as_ptr(), lies.len());
                    change(std::slice::from_raw_parts_mut(first, many));
                }
            }
            made
        }
        if !may_be_flat() {
            return None;
        }
        match self.look() {
            Look::Values(_) => None,
            Look::Ints(of) => Some(all(&of, ints)),
            Look::Floats(of) => Some(all(&of, floats)),
            Look::Bools(of) => Some(all(&of, bools)),
        }
    }

    /// A list with `first` in it, and room for so many like it in all.
    pub fn that_begins_with(first: Value, room: usize) -> Held<AList> {
        #[inline(always)]
        fn of<T: Flat>(first: T, room: usize) -> Held<AList> {
            Held::with_so_many(room, |at| {
                // SAFETY: there's room for one at least.
                unsafe { at.write(first) };
                1
            })
        }
        let room = room.max(1);
        let list = match &first {
            Value::Int(n) => of(*n, room),
            Value::Float(x) => of(x.get(), room),
            Value::Bool(is) => of(u8::from(is.get()), room),
            _ => {
                let mut list = New::<AList>::with_room(room);
                list.push(first);
                return list.0;
            }
        };
        // (A number owns nothing.)
        std::mem::forget(first);
        list
    }

    /// A list of all of these.
    #[inline]
    pub fn of_all<T: Flat>(items: &[T]) -> Held<AList> {
        Held::with_so_many(items.len(), |to| {
            // SAFETY: there is room for so many, and it's nobody else's memory.
            unsafe { std::ptr::copy_nonoverlapping(items.as_ptr(), to.as_ptr(), items.len()) };
            items.len()
        })
    }

    /// A list with room for so many `T`s, which `fill` puts there.
    #[inline(always)]
    fn with_these<T: Flat>(room: usize, fill: impl FnOnce(Lies<'_, T>)) -> Held<AList> {
        let mut new = New::<AList>::with_room(takes::<T>(room));
        if new.row.can_be_for::<T>() {
            fill(new.row.is_for::<T>());
            new.0.at.busy().set(block::FLAT);
        } else {
            // Four gigabytes of bools: more than a list can say.
            no_room(room);
        }
        if !may_be_flat() {
            drop(new.0.borrow());
        }
        new.0
    }

    /// The list that `new` is: one that has its items as such, if they are all of one kind that
    /// can lie so. They stay in the memory that they are in.
    #[inline]
    pub fn made(mut new: New<AList>) -> Held<AList> {
        if new.row.settles() {
            new.0.at.busy().set(block::FLAT);
        }
        new.0
    }
}

/// The values that take the memory which a list is made with for so many `T`s.
#[inline(always)]
const fn takes<T: Flat>(many: usize) -> usize {
    match many <= FEW {
        true => many,
        false => many.div_ceil(in_one::<T>()),
    }
}

/// Whether a list may have this as such.
#[inline(always)]
pub fn is_a_number(value: &Value) -> bool {
    matches!(value, Value::Int(_) | Value::Float(_) | Value::Bool(_))
}

impl Row<usize> {
    /// The items lie as such from here on, if they are all of one kind that can. `false`, with
    /// nothing changed, if not. `busy` is for whoever calls this to say.
    #[inline]
    fn settles(&mut self) -> bool {
        match self.first() {
            Some(Value::Int(_)) => self.lies_as_such::<i64>(),
            Some(Value::Float(_)) => self.lies_as_such::<f64>(),
            Some(Value::Bool(_)) => self.lies_as_such::<u8>(),
            _ => false,
        }
    }

    /// The items lie as such from here on, if each of them is a `T`. `false`, with nothing
    /// changed, if not.
    ///
    /// Each is looked at once, and goes to its place at once: most such lists are short, and made a
    /// moment ago. Where one turns out to be something else, those before it are values again.
    #[inline(never)]
    fn lies_as_such<T: Flat>(&mut self) -> bool {
        if !may_be_flat() || self.head.gone() > 0 || !self.can_be_for::<T>() {
            return false;
        }
        let (len, from) = (self.len(), self.head.items());
        let to = from.cast::<T>();
        let mut so_far = 0;
        // SAFETY: from the first to the last, each is read before anything is written where it
        // lay or behind that: an item goes to a place no further on than its value's. What is
        // written over is a number or a bool, which owns nothing, and nobody else has the row. The
        // way back is the same the other way round, as in [`Lies::becomes_plain`]: a value lies over
        // no item that is still to be read. Nothing in between can fail.
        unsafe {
            while so_far < len {
                let Some(item) = T::of(from.add(so_far).as_ref()) else {
                    for at in (0..so_far).rev() {
                        let item = to.add(at).read();
                        from.add(at).write(item.value());
                    }
                    return false;
                };
                to.add(so_far).write(item);
                so_far += 1;
            }
        }
        // (Not one of them owns anything.)
        self.head.has_len(0);
        let mut lies = self.is_for::<T>();
        lies.has_len(len);
        lies.takes_no_more_than_it_needs();
        true
    }
}

impl Look<'_> {
    /// The items as values, for one who reads them from the first to the last and keeps none. `with`
    /// gets those of a list of values all at once, and of numbers some after the other: so a long
    /// list isn't there twice to be written down. The first `Err` ends it.
    #[inline]
    pub fn in_pieces<E>(&self, mut with: impl FnMut(&[Value]) -> Result<(), E>) -> Result<(), E> {
        #[inline(never)]
        fn of<T: Flat, E>(
            all: &[T],
            with: &mut dyn FnMut(&[Value]) -> Result<(), E>,
        ) -> Result<(), E> {
            let mut piece = [const { Value::Null }; PIECE];
            for some in all.chunks(PIECE) {
                for (value, item) in piece.iter_mut().zip(some) {
                    *value = item.value();
                }
                with(piece.get(..some.len()).unwrap_or_default())?;
            }
            Ok(())
        }
        match self {
            Look::Values(all) => with(all),
            Look::Ints(all) => of(all, &mut with),
            Look::Floats(all) => of(all, &mut with),
            Look::Bools(all) => of(all, &mut with),
        }
    }

    /// The items from the place `from` on, as values, behind those that `to` has.
    pub fn put_behind(&self, from: usize, to: &mut Row<usize>) {
        match self {
            Look::Values(all) => to.extend(all[from..].iter().map(copy_of)),
            Look::Ints(all) => to.extend(all[from..].iter().map(|n| n.value())),
            Look::Floats(all) => to.extend(all[from..].iter().map(|x| x.value())),
            Look::Bools(all) => to.extend(all[from..].iter().map(|is| is.value())),
        }
    }

    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        match self {
            Look::Values(all) => all.row().len(),
            Look::Ints(all) => all.len(),
            Look::Floats(all) => all.len(),
            Look::Bools(all) => all.len(),
        }
    }

    /// The items as values.
    pub fn to_vec(&self) -> Vec<Value> {
        match self {
            Look::Values(all) => all.iter().map(copy_of).collect(),
            Look::Ints(all) => all.iter().map(|n| n.value()).collect(),
            Look::Floats(all) => all.iter().map(|x| x.value()).collect(),
            Look::Bools(all) => all.iter().map(|is| is.value()).collect(),
        }
    }
}

/// Whether a list may have its items as such. A build that counts can be told that none may
/// (`CIG_FLAT=never`): what a script prints has to be the same.
#[inline(always)]
fn may_be_flat() -> bool {
    #[cfg(feature = "bench-stats")]
    return counted::may_be_flat();
    #[cfg(not(feature = "bench-stats"))]
    true
}

#[cfg(test)]
thread_local! {
    /// How many lists whose items lay as such this thread made lists of values.
    pub(crate) static MADE_PLAIN: Cell<usize> = const { Cell::new(0) };
}

/// What becomes of lists whose items lie as such, for a build that counts: where one was made a
/// list of values, and where its items were copied for somebody who reads them as values. The file
/// that `CIG_INTERNAL_WIDENED` names gets a line for each such place in cig's own code when the
/// thread ends: what it was, where, how often, and how many items. That says what to teach next.
mod counted {
    #[cfg(not(feature = "bench-stats"))]
    #[inline(always)]
    pub(super) fn a_copy(_: usize) {}

    #[cfg(not(feature = "bench-stats"))]
    #[inline(always)]
    pub(super) fn made_plain(_: usize) {
        #[cfg(test)]
        super::MADE_PLAIN.with(|n| n.set(n.get() + 1));
    }

    #[cfg(feature = "bench-stats")]
    pub(super) use counts::{a_copy, made_plain, may_be_flat};

    #[cfg(feature = "bench-stats")]
    mod counts {
        use std::cell::{OnceCell, RefCell};
        use std::collections::BTreeMap;
        use std::fmt::Write as _;
        use std::io::Write as _;
        use std::panic::Location;

        type Places = BTreeMap<(&'static str, &'static str, u32), (u64, u64)>;

        #[derive(Default)]
        struct All(RefCell<Places>);

        thread_local! {
            static ALL: All = All::default();
            static MAY_BE: OnceCell<bool> = const { OnceCell::new() };
        }

        #[track_caller]
        fn one(what: &'static str, items: usize) {
            let at = Location::caller();
            let _ = ALL.try_with(|all| {
                if let Ok(mut all) = all.0.try_borrow_mut() {
                    let (times, sum) = all.entry((what, at.file(), at.line())).or_default();
                    *times += 1;
                    *sum += items as u64;
                }
            });
        }

        #[track_caller]
        pub(in super::super) fn a_copy(items: usize) {
            one("copied", items);
        }

        #[track_caller]
        pub(in super::super) fn made_plain(items: usize) {
            #[cfg(test)]
            super::super::MADE_PLAIN.with(|n| n.set(n.get() + 1));
            one("made plain", items);
        }

        /// `CIG_FLAT=never`: no list may have its items as such.
        pub(in super::super) fn may_be_flat() -> bool {
            let asked = || std::env::var_os("CIG_FLAT").is_none_or(|said| said != "never");
            MAY_BE
                .try_with(|may_be| *may_be.get_or_init(asked))
                .unwrap_or(true)
        }

        impl Drop for All {
            fn drop(&mut self) {
                let Some(path) = std::env::var_os("CIG_INTERNAL_WIDENED") else {
                    return;
                };
                let mut text = String::new();
                for ((what, file, line), (times, items)) in &*self.0.borrow() {
                    let _ = writeln!(text, "{what}\t{file}:{line}\t{times}\t{items}");
                }
                let to = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(path);
                if let Ok(mut to) = to {
                    let _ = to.write_all(text.as_bytes());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
