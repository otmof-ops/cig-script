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
//!      0     8  count  how many `Held`s hold the block
//!      8     4  busy   zero while nobody reads or changes what is in it, how
//!                      many read it, or less than zero: somebody changes it
//!     12     4  state  zero in a plain block
//!
//!     16     8  items  the address of the first value                  a list
//!     24     8  len    how many values there are
//!     32     8  room   how many the memory at `items` takes
//!     40     8  own    how many the block itself has room for
//!
//!     16    16         what a map has beside its values                 a map
//!     32     8  items
//!     40     4  len
//!     44     2  room
//!     46     2  own
//!
//!     48  16 each      the values                                 both of them
//! ```
//!
//! (Where a pointer is 32 bits, so are the words, and the head is as long.)
//! Whoever wants a value goes to `items`, wherever that is. It
//! is in the block itself as long as the values fit there. The one that doesn't
//! takes them all to memory of their own, a `Vec`'s, and there they stay: the
//! room behind the head isn't used again.
//!
//! **The state** is bits that say what has to be done before the block is changed.
//! Nobody sets one yet, so every block is plain. Two have a name
//! (`cig_native::block`):
//!
//! - `WALKED`: a loop walks this list itself, and not a copy of it. Whoever is about
//!   to change the list gives the loop its own copy of the items first.
//! - `LENDS`: this is the head by which such a loop finds the items. They belong to
//!   the list that is walked, and this one neither changes nor drops them.
//!
//! **Whoever sets one counts as a reader too, for as long as it is set.** So `busy`
//! alone says whether a block may be changed. Where it isn't zero there is one door,
//! [`make_plain`], and that one looks at the state. A state that matters to who only
//! reads as well, such as values that lie otherwise, would need a question of its own
//! at every read. There is none of that kind yet.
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
//!    out. [`Row::insert`] puts a value in the last of them, and only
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

use crate::drops;
use crate::shape::{AMap, Has, OwnKeys, Table};
use crate::value::{AList, Value};
use std::alloc::{alloc, dealloc, handle_alloc_error, Layout};
use std::cell::Cell;
use std::marker::PhantomData;
use std::mem::{align_of, size_of, ManuallyDrop};
use std::ops::{Deref, DerefMut};
use std::ptr::NonNull;

/// The most values that lie in the block itself. Whoever is made with more has them
/// in memory of their own from the start, which can be made longer where it is.
pub const OWN: usize = 32;

/// How wide a row's numbers are. A list's are as wide as an address. A map's row has
/// a few values at most (`crate::shape::RECORD`) and says so in less.
///
/// There are these three and no others: what a row does rests on what they say.
pub trait Width: Copy + 'static + ours::Ours {
    /// How wide it says how much room there is.
    type Room: Width;
    /// The largest number it can say.
    const MOST: usize;
    fn get(self) -> usize;
    /// `n`, which is no more than [`Width::MOST`].
    fn cut(n: usize) -> Self;
}

mod ours {
    pub trait Ours {}
    impl Ours for usize {}
    impl Ours for u32 {}
    impl Ours for u16 {}
}

/// What a block is for: a list, or a map. Whatever it has beside its values, they are
/// found: [`New::with_room`] asks where they begin when it is compiled.
pub trait Kind: 'static {
    /// What there is beside the values.
    type Beside: Default;
    /// How wide a row's numbers are.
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

impl Width for usize {
    type Room = usize;
    const MOST: usize = usize::MAX;
    #[inline(always)]
    fn get(self) -> usize {
        self
    }
    #[inline(always)]
    fn cut(n: usize) -> usize {
        n
    }
}

/// (The number that is read and written with every value has four bytes. A processor
/// hands one of two on from a store to the next load less quickly.)
impl Width for u32 {
    type Room = u16;
    const MOST: usize = u32::MAX as usize;
    #[inline(always)]
    fn get(self) -> usize {
        self as usize
    }
    #[inline(always)]
    fn cut(n: usize) -> u32 {
        debug_assert!(u32::try_from(n).is_ok());
        n as u32
    }
}

impl Width for u16 {
    type Room = u16;
    const MOST: usize = u16::MAX as usize;
    #[inline(always)]
    fn get(self) -> usize {
        usize::from(self)
    }
    #[inline(always)]
    fn cut(n: usize) -> u16 {
        debug_assert!(u16::try_from(n).is_ok());
        n as u16
    }
}

// ----- a row of values ----------------------------------------------------------

#[repr(C, align(8))]
struct RowHead<N: Width> {
    items: NonNull<Value>,
    len: N,
    room: N::Room,
    /// In its lowest byte how many values the block has room for, and above that how many
    /// places are free in front of the first value: [`RowHead::own`], [`RowHead::gone`].
    sides: N::Room,
    /// A row lies as values do, and what is right behind one does too.
    _lies: [Value; 0],
}

const _: () = assert!(OWN <= 0xFF);

impl<N: Width> RowHead<N> {
    /// So many places in front of the first value can be said to be free: none in a map's
    /// row. That has a few values, and moves them.
    const MOST_GONE: usize = if N::Room::MOST < usize::MAX {
        0
    } else {
        usize::MAX >> 8
    };

    /// How many values the block has room for.
    #[inline(always)]
    fn own(&self) -> usize {
        self.sides.get() & 0xFF
    }

    /// How many places are free in front of the first value. There are none where the
    /// values lie in the block, or where there is no room for any.
    #[inline(always)]
    fn gone(&self) -> usize {
        match Self::MOST_GONE {
            0 => 0,
            _ => self.sides.get() >> 8,
        }
    }

    #[inline(always)]
    fn has_gone(&mut self, gone: usize) {
        debug_assert!(gone <= Self::MOST_GONE);
        self.sides = N::Room::cut(self.own() | gone << 8);
    }
}

/// Values one after the other, which are read and changed as a slice, and which
/// more can be put to: a `Vec` whose values lie right behind it while there is
/// room. There is none but in a block ([`Held`]), and it can't be moved (4).
#[repr(C)]
pub struct Row<N: Width> {
    head: RowHead<N>,
    _stays: [()],
}

impl<N: Width> Row<N> {
    /// How many values it takes where they lie.
    #[inline(always)]
    pub fn capacity(&self) -> usize {
        self.head.room.get()
    }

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
            .wrapping_add(size_of::<RowHead<N>>());
        std::ptr::eq(self.head.items.as_ptr().cast(), behind)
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
        let len = self.head.len.get();
        if len == self.head.room.get() {
            return Err(value);
        }
        // SAFETY: there is room for more than `len` values at `items`, and no value
        // of this row lies behind the first `len` (5).
        unsafe { self.head.items.as_ptr().add(len).write(value) };
        // No more than the room, which is of this width.
        self.head.len = N::cut(len + 1);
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
                self.0.head.len = N::cut(self.1);
            }
        }
        self.reserve_exact(n);
        let (first, len) = (self.head.items.as_ptr(), self.len());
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
    fn room_for(&self, more: usize) -> usize {
        let least = self.len().saturating_add(more);
        let some = self.len().saturating_add(more.max(self.len())).max(4);
        some.min(N::Room::MOST).max(least)
    }

    /// The last value, taken out.
    #[inline(always)]
    pub fn pop(&mut self) -> Option<Value> {
        let last = self.head.len.get().checked_sub(1)?;
        self.head.len = N::cut(last);
        // SAFETY: it was the last of the values that are there (5), and is none of
        // this row's any more.
        Some(unsafe { self.head.items.as_ptr().add(last).read() })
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
            // one's from here on, with a value in it.
            unsafe {
                self.head.items = self.head.items.sub(1);
                self.head.items.write(value);
            }
            self.head.len = N::cut(len + 1);
            self.head.room = N::Room::cut(self.capacity() + 1);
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
        let (len, gone) = (self.len(), self.head.gone());
        if at < len / 2 && gone < RowHead::<N>::MOST_GONE && !self.is_own() {
            // The ones in front of it are fewer than those behind it: they go one further, and
            // the row begins behind the place that is free then. There are two values at least,
            // so there is still room for one.
            self[..=at].rotate_right(1);
            let first = self.head.items;
            self.head.len = N::cut(len - 1);
            self.head.room = N::Room::cut(self.capacity() - 1);
            self.head.has_gone(gone + 1);
            // SAFETY: the first value is there, and another behind it (5). It's none of this
            // row's any more, which begins at the next.
            unsafe {
                self.head.items = first.add(1);
                return first.read();
            }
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
        self.head.items.as_ptr() as usize as u64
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
            let (from, to) = (self.head.items, self.head.items.sub(gone));
            std::ptr::copy(from.as_ptr(), to.as_ptr(), len);
            self.head.items = to;
            self.head.room = N::Room::cut(room);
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
        if len <= OWN || RowHead::<N>::MOST_GONE == 0 {
            return false;
        }
        debug_assert!(self.head.gone() == 0 && !self.is_own());
        self.reserve(len / 2);
        let free = ((self.capacity() - len) / 2).min(RowHead::<N>::MOST_GONE);
        // SAFETY: so many don't lie in a block, and no place is free in front of them: the
        // row's memory begins at the first value, and there is room for `free` behind the
        // last (5). So the places they go to are in it. Where the two overlap they are moved
        // as one, and the numbers are true again before anything else runs.
        unsafe {
            let from = self.head.items;
            self.head.items = from.add(free);
            std::ptr::copy(from.as_ptr(), self.head.items.as_ptr(), len);
            left_behind(from.as_ptr(), free);
        }
        self.head.room = N::Room::cut(self.capacity() - free);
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
        assert!(room <= N::Room::MOST, "a row that can't say {room}");
        if self.is_own() || self.capacity() == 0 {
            let mut all = ManuallyDrop::new(self.take_with_room(room));
            self.adopt(&mut all);
        } else {
            let mut all = ManuallyDrop::new(self.take_with_room(0));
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
            let to = self.head.items.as_ptr().add(len);
            std::ptr::copy_nonoverlapping(from.as_ptr().add(at), to, more);
            from.set_len(at);
            left_behind(from.as_mut_ptr().add(at), more);
        }
        self.head.len = N::cut(len + more);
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
            let to = self.head.items.as_ptr().add(len);
            std::ptr::copy_nonoverlapping(from.head.items.as_ptr(), to, more);
            left_behind(from.head.items.as_ptr(), more);
        }
        from.head.len = M::cut(0);
        self.head.len = N::cut(len + more);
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
        assert!(all.len() <= N::Room::MOST, "more values than a row can say");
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
    /// (This and [`Row::adopt`] are part of who asks for them. The three words of a
    /// `Vec` that is handed on lie on the stack, where they are written one by one and
    /// read two at once, and the processor waits for that.)
    #[inline(always)]
    fn take_with_room(&mut self, at_least: usize) -> Vec<Value> {
        let RowHead {
            items, len, room, ..
        } = self.head;
        let (len, room, gone) = (len.get(), room.get(), self.head.gone());
        if self.is_own() {
            let mut all = Vec::with_capacity(at_least.max(len));
            self.head.len = N::cut(0);
            // SAFETY: the first `len` values here are there (5), and they are the
            // `Vec`'s from here on and not this row's. It was just made with room
            // for them.
            unsafe {
                std::ptr::copy_nonoverlapping(items.as_ptr(), all.as_mut_ptr(), len);
                all.set_len(len);
                left_behind(items.as_ptr(), len);
            }
            return all;
        }
        self.head.items = NonNull::dangling();
        self.head.len = N::cut(0);
        self.head.room = N::Room::cut(0);
        if room == 0 {
            return Vec::with_capacity(at_least);
        }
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

    /// The memory of `all` is this row's from here on, which has none but the block's
    /// now. Whoever asks doesn't use `all` again.
    #[inline(always)]
    fn adopt(&mut self, all: &mut ManuallyDrop<Vec<Value>>) {
        debug_assert!(self.head.gone() == 0);
        if all.capacity() > N::Room::MOST {
            // The memory has room for more than this row can say: it gives the rest back.
            all.shrink_to(N::Room::MOST);
        }
        assert!(
            all.capacity() <= N::Room::MOST,
            "more values than a row can say"
        );
        if let Some(items) = NonNull::new(all.as_mut_ptr()) {
            self.head.items = items;
            self.head.len = N::cut(all.len());
            self.head.room = N::Room::cut(all.capacity());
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

impl<N: Width> Deref for Row<N> {
    type Target = [Value];

    #[inline(always)]
    fn deref(&self) -> &[Value] {
        // SAFETY: so many values are there (5). They are this row's, and stay as
        // they are while it is borrowed.
        unsafe { std::slice::from_raw_parts(self.head.items.as_ptr(), self.head.len.get()) }
    }
}

impl<N: Width> DerefMut for Row<N> {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut [Value] {
        // SAFETY: as above, and whoever has this row to change has its values.
        unsafe { std::slice::from_raw_parts_mut(self.head.items.as_ptr(), self.head.len.get()) }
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
        // One by one also where the row can't say how many a `Vec` might take: then it
        // refuses the first that is one too many, and has the others.
        if fits || N::Room::MOST < usize::MAX {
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
    /// (No value of cig's fails while it is dropped. Were there one that did, the ones
    /// behind it would never be dropped, and memory of the row's own would not be given
    /// back: a leak, and no value is dropped twice. A `Vec` goes on behind such a one. That
    /// would be two to six instructions here for every list and map that goes.)
    #[inline(always)]
    fn drop(&mut self) {
        let (items, len) = (self.head.items.as_ptr(), self.head.len.get());
        self.head.len = N::cut(0);
        for at in 0..len {
            // SAFETY: each of the first `len` values was there (5). None is this
            // row's any more, so each is taken out once.
            let_go(unsafe { items.add(at).read() });
        }
        if !self.is_own() {
            drop(self.take());
        }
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
    row: RowHead<K::Width>,
}

/// A block up to its values.
#[repr(C)]
struct Head<K: Kind> {
    count: Cell<usize>,
    busy: Cell<i32>,
    state: Cell<u16>,
    captured: Cell<u16>,
    part: PartHead<K>,
}

// Both heads are as long in any build, so the values of both begin at the same place and a
// block of the one can be made one of the other ([`New::becomes`]).
const _: () = {
    assert!(size_of::<Head<AList>>() == 48 && size_of::<Head<AMap>>() == 48);
};

// Where native code finds the parts of a list's block and of a map's.
#[cfg(target_pointer_width = "64")]
const _: () = {
    use cig_native::block;
    use std::mem::offset_of;
    assert!(offset_of!(Head<AList>, count) == block::COUNT);
    assert!(offset_of!(Head<AList>, busy) == block::BUSY);
    assert!(offset_of!(Head<AList>, state) == block::STATE);
    assert!(offset_of!(Head<AList>, part.row.items) == block::LIST_ITEMS);
    assert!(offset_of!(Head<AList>, part.row.len) == block::LIST_LEN);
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
    assert!(size_of::<<<AMap as Kind>::Width as Width>::Room>() == 2);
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
        // of that is the count.
        unsafe { &(*self.0.as_ptr()).count }
    }

    /// Whether somebody reads or changes what is in it.
    #[inline(always)]
    fn busy(&self) -> &Cell<i32> {
        // SAFETY: as above.
        unsafe { &(*self.0.as_ptr()).busy }
    }

    /// What has to be done before it is changed ([`make_plain`]).
    #[inline(always)]
    fn state(&self) -> &Cell<u16> {
        // SAFETY: as above.
        unsafe { &(*self.0.as_ptr()).state }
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
            assert!(row + size_of::<RowHead<K::Width>>() == size_of::<Head<K>>());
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
                busy: Cell::new(0),
                state: Cell::new(0),
                captured: Cell::new(0),
                part: PartHead {
                    beside: K::Beside::default(),
                    row: RowHead {
                        items,
                        len: K::Width::cut(0),
                        room: Width::cut(own),
                        sides: Width::cut(own),
                        _lies: [],
                    },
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
        let RowHead {
            items, len, room, ..
        } = self.row.head;
        let (len, room, own) = (len.get(), room.get(), self.row.head.own());
        let row = RowHead {
            items,
            len: L::Width::cut(len),
            room: Width::cut(room),
            sides: Width::cut(own),
            _lies: [],
        };
        let says = (row.len.get(), row.room.get(), row.own());
        assert!(says == (len, room, own), "more than this kind can say");
        let at = self.0.at.0;
        std::mem::forget(self);
        // SAFETY: the block was this one's alone, and is forgotten here but for `at`. A
        // head of the other kind is as long and as aligned (asked above), so the block's
        // layout is the one that kind has for as much room, and its values lie right
        // behind the head, where a row looks for its own. Its count, `busy` and `state`
        // are the same in both and stay. What the first kind had beside its values is
        // dropped once, and its row, which had nothing to drop but the values, is
        // written over by one that has the same.
        unsafe {
            std::ptr::addr_of_mut!((*at.as_ptr()).part.beside).drop_in_place();
            let to = at.cast::<Head<L>>();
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
        self.at.busy().get() != 0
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
            return Err(Busy);
        }
        busy.set(readers);
        Ok(Reading {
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
fn make_plain<K: Kind>(at: At<K>) -> Result<(), Busy> {
    let state = at.state().get();
    if state == 0 || at.busy().get() != 1 {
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
            drops::later(Box::new(part.let_go()));
        }
        at.part().drop_in_place();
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
    let all_in = held
        .try_borrow()
        .is_ok_and(|part| crate::holds::are_all_in(&part.row, Held::address(&held), functions));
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

#[cfg(test)]
mod tests;
