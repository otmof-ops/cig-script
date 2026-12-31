// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! [`Text`]: a counted string of one word.
//!
//! `Rc<str>` is two words, a pointer and a length, and it was the one kind
//! of value that needed them: a register, a list's element and a map's
//! entry carried a third word for it whatever they held. A `Text` is a
//! pointer to a block that holds the length itself:
//!
//! ```text
//! offset  size
//!      0     8  count  how many `Text`s hold the block
//!      8     8  said   twice the text's length in bytes, and one more where
//!                      the text is known to be one byte a character
//!     16   len  the text, UTF-8
//! ```
//!
//! (Where a pointer is 32 bits the two words of the header are 4 bytes each,
//! and the text begins at 8.) The block is as long as `Rc<str>`'s for the
//! same text: the second word stands where the count of weak pointers stood,
//! and nothing here is weak.
//!
//! **The count lies where every other kind of value that owns memory has
//! its own:** a word at the start of the block the value points to, as `Rc`
//! lays it out today. Nothing rests on that but speed: a copy of a value is
//! then the same few instructions whatever its kind, and the compiler makes
//! them once.
//!
//! **The count cannot come round to zero under a holder.** It is as wide as
//! an address, so memory is full of `Text`s long before it is; only clones
//! that are forgotten could fill it, and the one that would is where the
//! process ends, as in `Rc`.
//!
//! **A text remembers that it is one byte a character.** The character at
//! `i` is then the byte at `i`, and there are as many as bytes; in any other
//! text both are found by walking it. To know which it is the whole text has
//! to be read, and a program that takes a text apart asks at every step. So
//! the answer yes is kept in the block, for every holder
//! ([`Text::is_one_byte`]). A block is shorter than half of what an address
//! can say, so twice a length is a word. Whoever reads the length shifts it
//! by one, which costs a program that only looks words up 1.2% of its
//! instructions. Two other places were built and cost more: a bit at the top
//! of the word (1.4%), and a byte behind the text, which puts every block
//! whose text filled it into the next size (3.4%, and 6.7% where texts are
//! made).
//!
//! **What the `unsafe` rests on.** Every `Text` holds a pointer that
//! [`Blank::new`] got from the allocator for a block of [`layout_of`] its
//! length, with the header written and every byte of the text written as
//! UTF-8 before the `Text` was made: [`Blank::whole`] makes it, and only of a
//! block that is written to its end. No byte of a text is ever written again,
//! so shared reads of it are sound. Behind its end a block may have room, and
//! the only holder of it may write there and say then that the text is longer
//! ([`Text::push`]). A `&str` into a text is borrowed from one of its holders,
//! so there is none while the only one is lent to be changed. The two words of
//! the header are only read and written through a [`Cell`], by one thread: a
//! `Text` is neither `Send` nor `Sync`. Every reader of the length shifts the
//! lowest bit of the second word out ([`Head::bytes`]). The block is freed by
//! the holder that finds the count at one, once. The pointer to the text is
//! made from the pointer to the block and not from a reference to the header,
//! which covers the header alone.
//!
//! **Whoever remembers a text by its address has to hold it.** A text that
//! nobody else holds may be another one at the same address a moment later,
//! as an address that was given back may be.

mod places;

use core::borrow::Borrow;
use core::cell::Cell;
use core::cmp::Ordering;
use core::fmt;
use core::hash::{Hash, Hasher};
use core::marker::PhantomData;
use core::mem::{align_of, size_of, MaybeUninit};
use core::ops::Deref;
use core::ptr::NonNull;
use core::sync::atomic::{self, AtomicUsize};
use std::alloc::{alloc, alloc_zeroed, dealloc, handle_alloc_error, realloc, Layout};
use std::rc::Rc;
use std::sync::OnceLock;

/// What stands before the text in its block.
#[repr(C)]
struct Head {
    count: Cell<usize>,
    /// Twice the length in bytes, and [`ONE_BYTE`].
    said: Cell<usize>,
}

/// In [`Head::said`]: the text was read and is one byte a character. Not set,
/// nothing is known.
///
/// For native code too (since interface 11), which finds a text's length and
/// its bytes by [`SAID`] and [`BYTES`].
pub const ONE_BYTE: usize = 1;

/// Where a text's block says how long the text is: twice its length in bytes,
/// and [`ONE_BYTE`]. A word.
pub const SAID: usize = 8;

impl Head {
    /// The text's length in bytes.
    #[inline(always)]
    fn bytes(&self) -> usize {
        self.said.get() >> 1
    }
}

/// Where the text begins in its block.
///
/// The block is as long as the text needs, and on to the next of the sizes that
/// blocks have. It lies at a multiple of eight, as this does: whoever compares
/// texts a word at a time reads a few bytes behind the end of one, in the last
/// word that has a byte of it, and leaves them out. And whoever wants the first
/// byte may read it before it's known that there is one: an empty text has room
/// for it.
pub const BYTES: usize = size_of::<Head>();

// The header is what the page above says, on every target cig is built
// for, and the text needs no room between.
const _: () = {
    // Native code counts a text's holders where it counts every block's.
    assert!(core::mem::offset_of!(Head, count) == crate::block::COUNT);
    assert!(core::mem::offset_of!(Head, said) == size_of::<usize>());
    assert!(BYTES == 2 * size_of::<usize>());
    // The two that native code reads by, which is made for words of eight
    // bytes and no others.
    assert!(size_of::<usize>() != 8 || (SAID == size_of::<usize>() && BYTES == 16));
    assert!(size_of::<Text>() == size_of::<usize>());
    assert!(size_of::<Option<Text>>() == size_of::<usize>());
};

/// A string shared by counting: one word. As long as more than one hold it, it's never
/// changed. Whoever holds it alone may make it longer ([`Text::push`]).
///
/// It is read as a `&str` wherever one is asked for. Two texts are equal
/// when their characters are, and are compared by their pointers first.
#[repr(transparent)]
pub struct Text {
    at: NonNull<Head>,
    /// Held by one thread and dropped like an `Rc`.
    own: PhantomData<Rc<str>>,
}

/// How long the block of a text of `len` bytes is: as long as it has to be, and on to the
/// next of the sizes that blocks have. Those are 16 bytes apart up to 128, and four for
/// each doubling from there on. They are the allocator's own sizes, so this takes no memory
/// that a shorter block wouldn't take, and a text that is made longer again and again
/// ([`Text::push`]) moves once for each of them. An empty text's block is as long as one of a
/// single byte. `None` where there is no such block: its size is past what an allocation may
/// have.
#[inline]
const fn size_of_block(len: usize) -> Option<usize> {
    match BYTES.checked_add(len) {
        Some(size) if size <= LARGEST.size() => Some(size_of_its_block(len)),
        _ => None,
    }
}

/// [`size_of_block`] of a text that is there: so it has a block.
#[inline]
const fn size_of_its_block(len: usize) -> usize {
    let size = BYTES + if len == 0 { 1 } else { len };
    let step = match size {
        ..=128 => 16,
        _ => 1usize << ((size - 1).ilog2() - 2),
    };
    // No text is so long that this goes past what an address can say.
    let size = (size + step - 1) & !(step - 1);
    if size > LARGEST.size() {
        LARGEST.size()
    } else {
        size
    }
}

/// The block of a text of `len` bytes, or `None` where there is none
/// ([`size_of_block`]).
#[inline]
fn layout_of(len: usize) -> Option<Layout> {
    Layout::from_size_align(size_of_block(len)?, align_of::<Head>()).ok()
}

/// The largest block there is a layout for.
const LARGEST: Layout = {
    let most = isize::MAX as usize - (align_of::<Head>() - 1);
    match Layout::from_size_align(most, align_of::<Head>()) {
        Ok(layout) => layout,
        Err(_) => Layout::new::<Head>(),
    }
};

/// A text longer than any block can be, which two long ones joined could
/// come to where an address is 32 bits: refused as the allocator refuses a
/// block it has no memory for.
#[cold]
#[inline(never)]
fn too_long() -> ! {
    handle_alloc_error(LARGEST)
}

/// One of the things that a text is put together from ([`Text::of`]).
#[derive(Clone, Copy)]
pub enum Part<'a> {
    /// What this text says.
    Text(&'a Text),
    /// This number in decimal.
    Int(i64),
    /// This word, of one byte a character.
    Word(&'static str),
    /// What was written for it: a float, or all of a list.
    Written(&'a str),
}

/// How many bytes `i` takes in decimal, with its sign.
#[inline]
fn width(i: i64) -> usize {
    digits_in(i.unsigned_abs()) + usize::from(i < 0)
}

/// How many digits `n` has.
#[inline]
fn digits_in(n: u64) -> usize {
    /// The first number of so many digits and one more. (That of twenty has no more.)
    const NEXT: [u64; 20] = {
        let mut all = [u64::MAX; 20];
        let mut at = 0;
        let mut ten = 1u64;
        while at < 19 {
            ten *= 10;
            all[at] = ten;
            at += 1;
        }
        all
    };
    // As many as its highest bit tells, 1233 being 4096 times the decimal logarithm of two,
    // or one more.
    let least = (((n | 1).ilog2() as usize + 1) * 1233) >> 12;
    match NEXT.get(least.wrapping_sub(1)) {
        Some(next) => least + usize::from(n >= *next),
        // Below 8.
        None => 1,
    }
}

/// The eight digits of `n`, which is below 100,000,000, zeros in front among them: the first
/// one in the word's lowest byte.
#[inline]
fn eight_digits(n: u32) -> u64 {
    // Twice four digits side by side, then four times two, then each by itself. The factors
    // are 1/100 and 1/10 for numbers of so few digits.
    let fours = u64::from(n / 10_000) | u64::from(n % 10_000) << 32;
    let hundreds = ((fours * 10_486) >> 20) & 0x7f_0000_007f;
    let twos = hundreds | (fours - hundreds * 100) << 16;
    let tens = ((twos * 103) >> 10) & 0x000f_000f_000f_000f;
    let ones = tens | (twos - tens * 10) << 8;
    ones | 0x3030_3030_3030_3030
}

/// A text of more bytes is made only where there is memory for it, which [`JUDGE`] says.
static LARGE: AtomicUsize = AtomicUsize::new(usize::MAX);

/// Whether a text may have so many bytes, and whether it needs no memory for that, as one that
/// gets longer in the block it has.
static JUDGE: OnceLock<fn(usize, bool) -> bool> = OnceLock::new();

/// From here on whoever puts a text together of parts whose lengths are known ([`Text::of`],
/// [`Text::with_between`], [`Text::push`]) asks `judge` first if it would have more than `large`
/// bytes, and makes none where that says no. So a script gets an error, where the process would
/// end if the allocator had nothing to give. The judge hears how long the text gets, and whether
/// its block has room for that already. The first who says it is heard.
pub fn judged_by(large: usize, judge: fn(usize, bool) -> bool) {
    if JUDGE.set(judge).is_ok() {
        LARGE.store(large, atomic::Ordering::Relaxed);
    }
}

#[inline]
fn is_large(len: usize) -> bool {
    len > LARGE.load(atomic::Ordering::Relaxed)
}

/// Whether a text may have `len` bytes. `fits` says that its block has room for them already.
#[inline]
fn may_have(len: usize, fits: bool) -> bool {
    !is_large(len) || is_judged(len, fits)
}

#[cold]
#[inline(never)]
fn is_judged(len: usize, fits: bool) -> bool {
    JUDGE.get().is_none_or(|judge| judge(len, fits))
}

/// How long the text of `parts` is behind one of `had` bytes, and whether all of it is known
/// to be one byte a character, where `known` says so of the one in front. `None` where one of
/// them is.
#[inline]
fn measured<'a>(
    (mut len, mut known): (usize, bool),
    parts: impl Iterator<Item = Option<Part<'a>>>,
) -> Option<(usize, bool)> {
    for part in parts {
        let more = match part? {
            Part::Text(text) => {
                known &= Text::is_known_one_byte(text);
                text.len()
            }
            Part::Int(i) => width(i),
            Part::Word(word) => word.len(),
            Part::Written(said) => {
                known &= said.is_ascii();
                said.len()
            }
        };
        len = match len.checked_add(more) {
            Some(len) => len,
            None => too_long(),
        };
    }
    Some((len, known))
}

/// So many bytes lie behind the head in the block of any text, whether or not all are the
/// text's: a block has a multiple of sixteen, and an empty text's is no shorter than another's
/// ([`size_of_block`]).
const PIECE: usize = 16 - BYTES % 16;

/// `s` into `place`, which is as long. Most parts of a text are short, and calling the C
/// library's `memcpy` takes longer than they do.
#[inline]
fn copy(s: &[u8], place: &mut [MaybeUninit<u8>]) {
    /// The first `N` bytes and the last `N`, which may be some of the same, if there are
    /// so many: two loads and two stores.
    #[inline(always)]
    fn ends<const N: usize>(s: &[u8], place: &mut [MaybeUninit<u8>]) -> bool {
        let Some(behind) = s.len().min(place.len()).checked_sub(N) else {
            return false;
        };
        // SAFETY: both have `N` bytes, and `N` behind the first `behind` ones. What is lent to
        // be read is never lent to be written.
        unsafe {
            let (from, to) = (s.as_ptr(), place.as_mut_ptr().cast::<u8>());
            let (first, last) = (from.cast::<[u8; N]>(), from.add(behind).cast::<[u8; N]>());
            to.cast::<[u8; N]>().write(first.read());
            to.add(behind).cast::<[u8; N]>().write(last.read());
        }
        true
    }
    assert!(s.len() == place.len(), "a text longer than its room");
    if s.len() > 16 {
        // SAFETY: both are so long, and what is lent to be read is never lent to be written.
        unsafe {
            let to = place.as_mut_ptr().cast::<u8>();
            core::ptr::copy_nonoverlapping(s.as_ptr(), to, s.len());
        }
        return;
    }
    let _ =
        ends::<8>(s, place) || ends::<4>(s, place) || ends::<2>(s, place) || ends::<1>(s, place);
}

/// The bytes of a text that nobody has written yet, up to its end.
struct Rest<'b>(&'b mut [MaybeUninit<u8>]);

impl<'b> Rest<'b> {
    /// Those behind the first `from` bytes of a text of `len`, in the block at `at`.
    ///
    /// # Safety
    ///
    /// The block is as long as such a text's, and nobody reads or writes these bytes while the
    /// result lives.
    #[inline]
    unsafe fn of(at: NonNull<Head>, from: usize, len: usize) -> Rest<'b> {
        // SAFETY: what the caller says. The bytes may hold anything, as `MaybeUninit` may.
        Rest(unsafe {
            let first = at.as_ptr().cast::<u8>().add(BYTES + from);
            core::slice::from_raw_parts_mut(first.cast(), len - from)
        })
    }

    /// The next of them are `s`.
    ///
    /// # Panics
    ///
    /// Where there are not so many.
    #[inline]
    fn put(&mut self, s: &[u8]) {
        let all = core::mem::take(&mut self.0);
        assert!(s.len() <= all.len(), "a text longer than its room");
        let (now, later) = all.split_at_mut(s.len());
        copy(s, now);
        self.0 = later;
    }

    /// The next of them are what `text` says.
    ///
    /// Most texts are short, and one that isn't longer than a [`PIECE`] is copied as a whole
    /// piece, if there's room. What that is too much is written over by what comes next.
    ///
    /// # Panics
    ///
    /// Where there are not so many.
    #[inline]
    fn text(&mut self, text: &Text) {
        let len = text.len();
        match self.0.first_chunk_mut::<PIECE>() {
            Some(piece) if len <= PIECE => {
                // SAFETY: a text's block has a piece behind the head. It may have bytes that
                // nobody wrote, as `MaybeUninit` may. No text that is lent to be read lies in the
                // block of one that isn't written yet.
                *piece = unsafe {
                    let first = text.at.as_ptr().cast::<u8>().add(BYTES);
                    first.cast::<[MaybeUninit<u8>; PIECE]>().read()
                };
                let all = core::mem::take(&mut self.0);
                self.0 = all.split_at_mut(len).1;
            }
            _ => self.put(text.as_bytes()),
        }
    }

    /// `i` in decimal.
    #[inline]
    fn int(&mut self, i: i64) {
        const EIGHT: u64 = 100_000_000;
        if i < 0 {
            self.put(b"-");
        }
        let n = i.unsigned_abs();
        // Its first digits, one to eight of them, and then eight at a time.
        let after = (digits_in(n) - 1) / 8;
        let first = (0..after).fold(n, |n, _| n / EIGHT);
        let many = digits_in(first);
        self.put(&eight_digits(first as u32).to_le_bytes()[8 - many..]);
        for left in (0..after).rev() {
            let these = (0..left).fold(n, |n, _| n / EIGHT) % EIGHT;
            self.put(&eight_digits(these as u32).to_le_bytes());
        }
    }

    /// Each of `parts`, one after another, and `None` where one of them is.
    #[inline]
    fn parts<'a>(&mut self, parts: impl Iterator<Item = Option<Part<'a>>>) -> Option<()> {
        for part in parts {
            match part? {
                Part::Text(text) => self.text(text),
                Part::Int(i) => self.int(i),
                Part::Word(word) => self.put(word.as_bytes()),
                Part::Written(said) => self.put(said.as_bytes()),
            }
        }
        Some(())
    }

    /// All of the text is written.
    ///
    /// # Panics
    ///
    /// Where it isn't.
    #[inline]
    fn ends_here(self) {
        assert!(self.0.is_empty(), "a text shorter than its room");
    }
}

/// The block of a text that isn't written yet. Nobody else has it.
struct Blank {
    at: NonNull<Head>,
    /// How long the text is to be.
    len: usize,
}

impl Blank {
    /// A block for a text of `len` bytes, its header written. `known` says that it's one
    /// byte a character.
    #[inline]
    fn new((len, known): (usize, bool)) -> Blank {
        let Some(layout) = layout_of(len) else {
            too_long()
        };
        // SAFETY: the layout's size is not zero: it has the header.
        let block = unsafe { alloc(layout) };
        let Some(at) = NonNull::new(block.cast::<Head>()) else {
            handle_alloc_error(layout)
        };
        // SAFETY: the block begins with room for a header and is aligned for one.
        unsafe {
            // A length whose double is no word has no layout.
            at.as_ptr().write(Head {
                count: Cell::new(1),
                said: Cell::new(len << 1 | usize::from(known)),
            });
        }
        Blank { at, len }
    }

    /// All of its text, to be written.
    #[inline]
    fn rest(&mut self) -> Rest<'_> {
        // SAFETY: the block is one of a text of `len` bytes, and nobody else has a reference
        // into it while this one lives.
        unsafe { Rest::of(self.at, 0, self.len) }
    }

    /// The text.
    ///
    /// # Safety
    ///
    /// Each byte of it was written, and all are UTF-8.
    #[inline]
    unsafe fn whole(self) -> Text {
        let at = self.at;
        core::mem::forget(self);
        Text {
            at,
            own: PhantomData,
        }
    }
}

/// Only a panic drops one: the block goes with it.
impl Drop for Blank {
    fn drop(&mut self) {
        if let Some(layout) = layout_of(self.len) {
            // SAFETY: the block of this layout, which nobody else has.
            unsafe { dealloc(self.at.as_ptr().cast::<u8>(), layout) };
        }
    }
}

/// The block of a text that somebody writes from the front and says at the end how long it is.
/// Every byte of its room is written: with a zero, as long as nobody wrote another one.
struct Room(Blank);

impl Room {
    fn new(len: usize) -> Room {
        let Some(layout) = layout_of(len) else {
            too_long()
        };
        // SAFETY: the layout's size is not zero: it has the header.
        let block = unsafe { alloc_zeroed(layout) };
        let Some(at) = NonNull::new(block.cast::<Head>()) else {
            handle_alloc_error(layout)
        };
        // SAFETY: the block begins with room for a header and is aligned for one.
        unsafe {
            at.as_ptr().write(Head {
                count: Cell::new(1),
                said: Cell::new(0),
            });
        }
        Room(Blank { at, len })
    }

    fn bytes(&mut self) -> &mut [u8] {
        // SAFETY: the block is one of a text of `len` bytes, all of which are written, and
        // nobody else has a reference into it while this one lives.
        unsafe {
            let first = self.0.at.as_ptr().cast::<u8>().add(BYTES);
            core::slice::from_raw_parts_mut(first, self.0.len)
        }
    }

    /// It has room for `len` bytes. What was written up to there stays.
    fn resize(&mut self, len: usize) {
        let Blank { at, len: had } = &mut self.0;
        let (Some(was), Some(is)) = (layout_of(*had), layout_of(len)) else {
            too_long()
        };
        if was != is {
            // SAFETY: the block has the layout `was`, and `is` has a header's size at least.
            let block = unsafe { realloc(at.as_ptr().cast::<u8>(), was, is.size()) };
            let Some(new) = NonNull::new(block.cast::<Head>()) else {
                handle_alloc_error(is)
            };
            *at = new;
        }
        if let Some(more) = len.checked_sub(*had) {
            // SAFETY: the block is one of a text of `len` bytes, and these are its last ones.
            unsafe {
                let first = at.as_ptr().cast::<u8>().add(BYTES + *had);
                first.write_bytes(0, more);
            }
        }
        *had = len;
    }

    /// The text it has, if that is one.
    fn text(mut self) -> Option<Text> {
        let known = self.bytes().is_ascii();
        if !known && core::str::from_utf8(self.bytes()).is_err() {
            return None;
        }
        let said = self.0.len << 1 | usize::from(known);
        // SAFETY: the block begins with its header, and nobody has a reference to it.
        unsafe { (*self.0.at.as_ptr()).said.set(said) };
        // SAFETY: every byte was written, and all of them are UTF-8, as was just asked.
        Some(unsafe { self.0.whole() })
    }
}

/// So much room somebody gets who doesn't know how long the text will be.
const UNKNOWN: usize = 8 * 1024 - BYTES;

impl Text {
    /// A text that `read` writes to where it stays. It's given room, writes there from the
    /// front and says how many bytes it wrote. None is the end. `expected` is how long the
    /// text will be, as far as anybody knows: if that's right nothing is moved.
    ///
    /// `None` where the bytes are no text.
    ///
    /// # Errors
    ///
    /// What `read` says.
    ///
    /// # Panics
    ///
    /// Where `read` says that it wrote more than it had room for.
    pub fn from_reader<E>(
        expected: usize,
        mut read: impl FnMut(&mut [u8]) -> Result<usize, E>,
    ) -> Result<Option<Text>, E> {
        // One byte more, so that the end shows without more room.
        let mut room = Room::new(match expected {
            0 => UNKNOWN,
            _ => expected.saturating_add(1),
        });
        let mut len = 0;
        loop {
            let (_, left) = room.bytes().split_at_mut(len);
            if left.is_empty() {
                room.resize(len.saturating_mul(2));
                continue;
            }
            let most = left.len();
            let wrote = read(left)?;
            assert!(wrote <= most, "more was read than there was room for");
            if wrote == 0 {
                break;
            }
            len += wrote;
        }
        room.resize(len);
        Ok(room.text())
    }

    /// A text of its own with what `s` says.
    #[inline]
    pub fn new(s: &str) -> Text {
        let mut blank = Blank::new((s.len(), false));
        let mut rest = blank.rest();
        rest.put(s.as_bytes());
        rest.ends_here();
        // SAFETY: nothing is left of what there was to write, and what was written is a text.
        unsafe { blank.whole() }
    }

    /// [`Text::new`], and `s` is read on the way: whether it's one byte a character is known
    /// from the start.
    #[inline]
    pub fn read(s: &str) -> Text {
        let mut blank = Blank::new((s.len(), s.is_ascii()));
        let mut rest = blank.rest();
        rest.put(s.as_bytes());
        rest.ends_here();
        // SAFETY: as in [`Text::new`].
        unsafe { blank.whole() }
    }

    /// [`Text::read`] for bytes that may be no text.
    ///
    /// # Errors
    ///
    /// Where they aren't one, the place of the first byte that isn't.
    #[inline]
    pub fn from_bytes(s: &[u8]) -> Result<Text, core::str::Utf8Error> {
        // A byte below 128 is a character by itself.
        let is_one_byte = s.is_ascii();
        if !is_one_byte {
            core::str::from_utf8(s)?;
        }
        let mut blank = Blank::new((s.len(), is_one_byte));
        let mut rest = blank.rest();
        rest.put(s);
        rest.ends_here();
        // SAFETY: as in [`Text::new`]: all that was written was a text, as was just asked.
        Ok(unsafe { blank.whole() })
    }

    /// The text of this number by itself. ([`Text::of`] would have to ask what its one part is.)
    #[inline]
    pub fn of_int(i: i64) -> Text {
        let mut blank = Blank::new((width(i), true));
        let mut rest = blank.rest();
        rest.int(i);
        rest.ends_here();
        // SAFETY: as in [`Text::of`]: a number was all there was to write.
        unsafe { blank.whole() }
    }

    /// The text of `parts`, one after another: how long it is comes first, and then each is
    /// written once, where it stays. `None` where one of them is, or where a text may not get so
    /// long ([`judged_by`]), and nothing is made. The text is known to be one byte a character
    /// where each part is.
    ///
    /// # Panics
    ///
    /// Where the parts are others when they are written than when they were measured.
    #[inline]
    pub fn of<'a>(parts: impl Iterator<Item = Option<Part<'a>>> + Clone) -> Option<Text> {
        let (len, known) = measured((0, true), parts.clone())?;
        if !may_have(len, false) {
            return None;
        }
        let mut blank = Blank::new((len, known));
        let mut rest = blank.rest();
        rest.parts(parts)?;
        rest.ends_here();
        // SAFETY: nothing is left of what there was to write, and all that was written was a
        // text, a number or a word.
        Some(unsafe { blank.whole() })
    }

    /// [`Text::of`], with `between` between each two parts.
    ///
    /// # Panics
    ///
    /// Where [`Text::of`] does.
    #[inline]
    pub fn with_between<'a>(
        parts: impl ExactSizeIterator<Item = Option<Part<'a>>> + Clone,
        between: &Text,
    ) -> Option<Text> {
        let gaps = parts.len().saturating_sub(1);
        let (len, known) = measured((0, true), parts.clone())?;
        let more = between.len().checked_mul(gaps);
        let Some(len) = more.and_then(|more| len.checked_add(more)) else {
            too_long()
        };
        if !may_have(len, false) {
            return None;
        }
        let mut blank = Blank::new((len, known && (gaps == 0 || Text::is_one_byte(between))));
        let mut rest = blank.rest();
        for (n, part) in parts.enumerate() {
            if n > 0 {
                rest.text(between);
            }
            rest.parts(core::iter::once(part))?;
        }
        rest.ends_here();
        // SAFETY: as in [`Text::of`]: `between` is a text, too.
        Some(unsafe { blank.whole() })
    }

    /// This text with `with` in the place of the `len` bytes that begin at each of `places`,
    /// first to last. How long it gets is known before anything is written, and each byte is
    /// written once, where it stays. It's known to be one byte a character where both are.
    ///
    /// # Panics
    ///
    /// Where the places don't lie one behind the other in the text, and where one of them
    /// begins or ends inside a character.
    #[inline]
    pub fn with_instead(this: &Text, places: &[usize], len: usize, with: &Text) -> Text {
        let many = places.len();
        let goes = many.saturating_mul(len);
        assert!(goes <= this.len(), "places that a text doesn't have");
        let more = many.checked_mul(with.len());
        let Some(whole) = more.and_then(|more| more.checked_add(this.len() - goes)) else {
            too_long()
        };
        let known = Text::is_one_byte(this) && Text::is_one_byte(with);
        let mut blank = Blank::new((whole, known));
        let mut rest = blank.rest();
        let mut from = 0;
        for at in places {
            rest.put(this[from..*at].as_bytes());
            rest.text(with);
            from = at + len;
        }
        rest.put(this[from..].as_bytes());
        rest.ends_here();
        // SAFETY: nothing is left of what there was to write. What was written are texts and
        // pieces of one that begin and end between its characters.
        unsafe { blank.whole() }
    }

    /// Puts `parts` behind what `this` says, where it lies. Only the one holder of a text can
    /// do that: nobody can tell then that it isn't a new text. The block is a little longer
    /// than its text mostly ([`size_of_block`]), and when it's full, the text moves to one of
    /// the next size. So a text that grows by a little each time is copied a few times in all,
    /// and not each time.
    ///
    /// `false`, and nothing is changed, where somebody else holds the text too, where a part is
    /// `None`, or where the text may not get so long ([`judged_by`]).
    ///
    /// # Panics
    ///
    /// Where the parts are others when they are written than when they were measured. The
    /// text is what it was then.
    #[inline]
    pub fn push<'a>(
        this: &mut Text,
        parts: impl Iterator<Item = Option<Part<'a>>> + Clone,
    ) -> bool {
        match Text::count(this) {
            1 => Text::push_alone(this, parts),
            2 if Text::may_have_marks(this) => {
                places::growing(this, |this| Text::push_alone(this, parts))
            }
            _ => false,
        }
    }

    /// [`Text::push`] where nobody else holds the text.
    #[inline]
    fn push_alone<'a>(
        this: &mut Text,
        parts: impl Iterator<Item = Option<Part<'a>>> + Clone,
    ) -> bool {
        let had = this.len();
        let before = (had, Text::is_known_one_byte(this));
        let Some((len, known)) = measured(before, parts.clone()) else {
            return false;
        };
        let fits = size_of_block(len) == size_of_block(had);
        if !may_have(len, fits) {
            return false;
        }
        if !fits {
            let mut blank = Blank::new((len, known));
            let mut rest = blank.rest();
            rest.put(this.as_bytes());
            if rest.parts(parts).is_none() {
                return false;
            }
            rest.ends_here();
            // SAFETY: as in [`Text::of`].
            *this = unsafe { blank.whole() };
            return true;
        }
        // SAFETY: the block is one of a text of `len` bytes, too. This is the only holder, and
        // it is lent to this function to change, so nobody has a reference into the block.
        // What lies behind `had` is no part of any text yet.
        let mut rest = unsafe { Rest::of(this.at, had, len) };
        if rest.parts(parts).is_none() {
            return false;
        }
        rest.ends_here();
        // Each byte up to `len` is written now, and it's UTF-8.
        this.head().said.set(len << 1 | usize::from(known));
        true
    }

    /// [`Text::push`] of one text, which is what `t = t + x` is.
    #[inline]
    pub fn push_text(this: &mut Text, more: &Text) -> bool {
        if Text::count(this) != 1 {
            return Text::count(this) == 2
                && Text::may_have_marks(this)
                && places::growing(this, |this| Text::push_text(this, more));
        }
        let had = this.len();
        // Two texts that are there are shorter together than an address can say.
        let len = had + more.len();
        if BYTES + len > size_of_its_block(had) || is_large(len) {
            return Text::push(this, core::iter::once(Some(Part::Text(more))));
        }
        let known = Text::is_known_one_byte(this) && Text::is_known_one_byte(more);
        // SAFETY: a text of `len` bytes, which isn't shorter than this one, fits into the
        // block, so its own block is no other size. The rest is as in [`Text::push`].
        let mut rest = unsafe { Rest::of(this.at, had, len) };
        rest.put(more.as_bytes());
        rest.ends_here();
        this.head().said.set(len << 1 | usize::from(known));
        true
    }

    /// The text of `a` and then `b`, copied once each into its block. It's known to be one
    /// byte a character where both are.
    #[inline]
    pub fn joined(a: &Text, b: &Text) -> Text {
        let known = Text::is_known_one_byte(a) && Text::is_known_one_byte(b);
        // Two texts that are there are shorter together than an address can say.
        let mut blank = Blank::new((a.len() + b.len(), known));
        let mut rest = blank.rest();
        rest.put(a.as_bytes());
        rest.put(b.as_bytes());
        rest.ends_here();
        // SAFETY: as in [`Text::of`].
        unsafe { blank.whole() }
    }

    /// The block's header.
    #[inline(always)]
    fn head(&self) -> &Head {
        // SAFETY: a `Text` holds a block whose header was written before
        // the `Text` was made, and the block lives while any holder does.
        unsafe { self.at.as_ref() }
    }

    /// Whether two texts are one block.
    #[inline]
    pub fn ptr_eq(a: &Text, b: &Text) -> bool {
        a.at == b.at
    }

    /// Whether every character of the text is one byte. The text is read for
    /// it until the answer is yes, and never after that.
    #[inline]
    pub fn is_one_byte(this: &Text) -> bool {
        Text::is_known_one_byte(this) || Text::find_out(this)
    }

    /// [`Text::is_one_byte`] where that is known: the text is not read.
    #[inline]
    pub fn is_known_one_byte(this: &Text) -> bool {
        this.head().said.get() & ONE_BYTE != 0
    }

    /// The text is read, and the answer yes is kept. One that has marks of its
    /// characters isn't read again: only the others get those.
    #[inline(never)]
    fn find_out(this: &Text) -> bool {
        if places::has(this) {
            return false;
        }
        let is = this.is_ascii();
        if is {
            this.is_known();
        }
        is
    }

    /// Say that the text is one byte a character.
    #[inline]
    fn is_known(&self) {
        let said = &self.head().said;
        said.set(said.get() | ONE_BYTE);
    }

    /// How many characters the text has. One that isn't one byte a character is
    /// walked for it, a long one twice at the most ([`mod@places`]).
    #[inline]
    pub fn characters(this: &Text) -> usize {
        match Text::is_one_byte(this) {
            true => this.len(),
            false => places::characters(this),
        }
    }

    /// The byte at which character `i` begins, and the text's end for as many as it
    /// has. `None` past that. Found without a walk from an end, as
    /// [`Text::characters`] is.
    #[inline]
    pub fn byte_of(this: &Text, i: usize) -> Option<usize> {
        match Text::is_one_byte(this) {
            true => (i <= this.len()).then_some(i),
            false => places::byte_of(this, i),
        }
    }

    /// Whether the text can have marks of its characters, which hold it too
    /// ([`mod@places`]).
    #[inline]
    fn may_have_marks(this: &Text) -> bool {
        this.len() >= places::LONG && !Text::is_known_one_byte(this)
    }

    /// How many hold the text beside its marks. Where that's one, it may grow
    /// ([`Text::push`]).
    #[inline]
    pub fn holders(this: &Text) -> usize {
        match Text::count(this) {
            1 => 1,
            n => n - usize::from(Text::may_have_marks(this) && places::has(this)),
        }
    }

    /// A text of its own with the bytes `from..to` of this one. A part of a
    /// text that is known to be one byte a character is known to be too.
    ///
    /// # Panics
    ///
    /// Where `from` or `to` lies inside a character or past the end, as a
    /// slice of a `str` does.
    #[inline]
    pub fn part(this: &Text, from: usize, to: usize) -> Text {
        let part = Text::new(&this[from..to]);
        if Text::is_known_one_byte(this) {
            part.is_known();
        }
        part
    }

    /// How many hold this text's block: what a test asks of a copy that
    /// should have shared it, or let go of it.
    pub fn count(this: &Text) -> usize {
        this.head().count.get()
    }
}

/// The last holder let go: the block is given back.
#[cold]
#[inline(never)]
fn give_back(at: NonNull<Head>) {
    #[cfg(test)]
    tests::GIVEN_BACK.with(|n| n.set(n.get() + 1));
    // SAFETY: the count went from one to zero with the holder that is being
    // dropped, so nobody else has the block and nobody will, and its header
    // can still be read. The length is the one it was made with, so this is
    // the layout it was allocated with.
    unsafe {
        if let Some(layout) = layout_of((*at.as_ptr()).bytes()) {
            dealloc(at.as_ptr().cast::<u8>(), layout);
        }
    }
}

impl Clone for Text {
    #[inline(always)]
    fn clone(&self) -> Text {
        let count = &self.head().count;
        let n = count.get().wrapping_add(1);
        count.set(n);
        if n == 0 {
            // As many clones were forgotten as a word can count. One more
            // would be freed under them.
            std::process::abort();
        }
        Text {
            at: self.at,
            own: PhantomData,
        }
    }
}

impl Drop for Text {
    #[inline(always)]
    fn drop(&mut self) {
        let count = &self.head().count;
        let n = count.get().wrapping_sub(1);
        count.set(n);
        if n == 0 {
            give_back(self.at);
        }
    }
}

impl Deref for Text {
    type Target = str;

    #[inline]
    fn deref(&self) -> &str {
        // SAFETY: the block holds `len` bytes of UTF-8 from `BYTES` on,
        // written before the `Text` was made and never since, and lives at
        // least as long as this borrow of a holder. The pointer to them is
        // made from the block's own, which covers all of it.
        unsafe {
            let bytes = self.at.as_ptr().cast::<u8>().add(BYTES).cast_const();
            let len = (*self.at.as_ptr()).bytes();
            core::str::from_utf8_unchecked(core::slice::from_raw_parts(bytes, len))
        }
    }
}

impl AsRef<str> for Text {
    #[inline]
    fn as_ref(&self) -> &str {
        self
    }
}

/// A map keyed by texts is asked with a `&str`: a text hashes and compares
/// as its characters do.
impl Borrow<str> for Text {
    #[inline]
    fn borrow(&self) -> &str {
        self
    }
}

impl From<&str> for Text {
    #[inline]
    fn from(s: &str) -> Text {
        Text::new(s)
    }
}

impl From<String> for Text {
    #[inline]
    fn from(s: String) -> Text {
        Text::new(&s)
    }
}

impl From<Box<str>> for Text {
    #[inline]
    fn from(s: Box<str>) -> Text {
        Text::new(&s)
    }
}

impl PartialEq for Text {
    #[inline]
    fn eq(&self, other: &Text) -> bool {
        Text::ptr_eq(self, other) || **self == **other
    }
}

impl Eq for Text {}

impl PartialEq<str> for Text {
    #[inline]
    fn eq(&self, other: &str) -> bool {
        **self == *other
    }
}

impl PartialEq<&str> for Text {
    #[inline]
    fn eq(&self, other: &&str) -> bool {
        **self == **other
    }
}

impl PartialOrd for Text {
    #[inline]
    fn partial_cmp(&self, other: &Text) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Text {
    #[inline]
    fn cmp(&self, other: &Text) -> Ordering {
        (**self).cmp(&**other)
    }
}

impl Hash for Text {
    #[inline]
    fn hash<H: Hasher>(&self, state: &mut H) {
        (**self).hash(state);
    }
}

impl fmt::Display for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&**self, f)
    }
}

impl fmt::Debug for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&**self, f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::hash::BuildHasher;

    thread_local! {
        /// How many blocks this thread has given back.
        pub(super) static GIVEN_BACK: Cell<usize> = const { Cell::new(0) };
    }

    /// Texts of the lengths and characters that lie on an edge: none, one
    /// byte, around a word, past one, and more than one byte a character.
    fn samples() -> Vec<String> {
        let mut out: Vec<String> = [0usize, 1, 7, 8, 9, 15, 16, 17, 100, 5000]
            .iter()
            .map(|n| "x".repeat(*n))
            .collect();
        out.extend(["\u{0}", "é", "a€b", "\u{1f600}", "\u{0}\u{7f}\u{80}"].map(String::from));
        out
    }

    #[test]
    fn a_text_says_what_it_was_made_of() {
        for s in samples() {
            for t in [
                Text::new(&s),
                Text::from(s.as_str()),
                Text::from(s.clone()),
                Text::from(s.clone().into_boxed_str()),
            ] {
                assert_eq!(&*t, s.as_str());
                assert_eq!(t.len(), s.len());
                assert_eq!(t.as_ref() as &str, s.as_str());
                assert_eq!(Borrow::<str>::borrow(&t), s.as_str());
                assert_eq!(t.to_string(), s);
                assert_eq!(format!("{t:?}"), format!("{s:?}"));
                assert_eq!(Text::count(&t), 1);
            }
        }
    }

    /// The answer yes is found by reading the text once, is the same for every
    /// holder and for a part, and changes nothing else of it.
    #[test]
    fn a_text_remembers_that_it_is_one_byte_a_character() {
        let state = std::hash::RandomState::new();
        for s in samples() {
            let is = s.is_ascii();
            let t = Text::new(&s);
            let other = t.clone();
            assert!(!Text::is_known_one_byte(&t), "{s:?} is not read yet");
            assert_eq!(Text::is_one_byte(&t), is);
            for t in [&t, &other] {
                assert_eq!(Text::is_known_one_byte(t), is, "{s:?}");
                assert_eq!(Text::is_one_byte(t), is);
                assert_eq!(Text::characters(t), s.chars().count());
                assert_eq!((t.len(), &**t), (s.len(), s.as_str()));
                assert_eq!(Text::count(t), 2);
            }
            // It is no part of what the text is.
            let fresh = Text::new(&s);
            assert_eq!(fresh, t);
            assert_eq!(fresh.cmp(&t), Ordering::Equal);
            assert_eq!(state.hash_one(&fresh), state.hash_one(&t));
            // A part knows it where the whole does, and of any other text a
            // part is read for itself.
            for (from, to) in [(0, 0), (0, s.len()), (s.len(), s.len())] {
                let part = Text::part(&t, from, to);
                assert_eq!(&*part, &s[from..to]);
                assert_eq!(Text::is_known_one_byte(&part), is);
                assert_eq!(Text::is_one_byte(&part), s[from..to].is_ascii());
                assert!(!Text::is_known_one_byte(&Text::part(&fresh, from, to)));
            }
            // And its block goes back whole, whatever is known of it.
            let back = GIVEN_BACK.with(Cell::get);
            drop((t, other, fresh));
            assert_eq!(GIVEN_BACK.with(Cell::get), back + 2);
        }
    }

    #[test]
    fn two_texts_are_joined_in_one_block() {
        let texts: Vec<Text> = samples().iter().map(|s| Text::new(s)).collect();
        for a in &texts {
            for b in &texts {
                let t = Text::joined(a, b);
                assert_eq!(&*t, format!("{a}{b}").as_str());
                assert_eq!(Text::count(&t), 1);
                let both = Text::is_known_one_byte(a) && Text::is_known_one_byte(b);
                assert_eq!(Text::is_known_one_byte(&t), both);
                assert!(!both || t.is_ascii());
            }
            // From here on this one knows it, if it is so.
            Text::is_one_byte(a);
        }
    }

    /// Every count of digits, at its first and last number, and both signs.
    fn numbers() -> Vec<i64> {
        let mut out = vec![0, i64::MAX, i64::MIN, i64::MIN + 1];
        let tens = std::iter::successors(Some(1i64), |ten| ten.checked_mul(10));
        for ten in tens {
            out.extend([ten - 1, ten, ten + 1, 1 - ten, -ten, -ten - 1]);
        }
        out
    }

    #[test]
    fn a_text_of_parts_is_what_they_say_one_after_another() {
        for i in numbers() {
            let one = Text::of([Some(Part::Int(i))].into_iter()).expect("a text");
            assert_eq!(Text::of_int(i), one);
            assert!(Text::is_known_one_byte(&Text::of_int(i)));
            assert_eq!(&*one, i.to_string());
            assert_eq!(width(i), i.to_string().len());
            assert!(Text::is_known_one_byte(&one));
        }
        assert_eq!(&*Text::of(std::iter::empty()).expect("a text"), "");
        // With another text between them: before none, after none, and as wide as a word.
        let word = Text::new("w\u{f6}rd");
        let parts = [
            Part::Text(&word),
            Part::Int(-12_345),
            Part::Word("null"),
            Part::Written(""),
            Part::Written("a somewhat longer one"),
        ];
        for many in 0..=parts.len() {
            for between in ["", ",", "\u{20ac}", "sixteen and more bytes"] {
                let some = &parts[..many];
                let each = some.iter().map(|part| Text::of([Some(*part)].into_iter()));
                let each: Vec<Text> = each.map(|text| text.expect("a text")).collect();
                let want: Vec<&str> = each.iter().map(|text| &**text).collect();
                let want = want.join(between);
                let made = Text::with_between(some.iter().copied().map(Some), &Text::new(between));
                let made = made.expect("a text");
                assert_eq!(&*made, want);
                assert_eq!(Text::is_known_one_byte(&made), many < 2 && want.is_ascii());
            }
        }
        let none = [Some(Part::Int(1)), None, Some(Part::Int(2))];
        assert!(Text::with_between(none.into_iter(), &Text::new(",")).is_none());
        let texts: Vec<Text> = samples().iter().map(|s| Text::new(s)).collect();
        for (a, i) in texts.iter().zip(numbers().iter().cycle()) {
            for b in &texts {
                let parts = [Part::Text(a), Part::Int(*i), Part::Text(b), Part::Text(a)];
                let made = Text::of(parts.into_iter().map(Some)).expect("a text");
                assert_eq!(&*made, format!("{a}{i}{b}{a}"));
                assert_eq!(Text::count(&made), 1);
                // Known where both are, and then it's so.
                let both = Text::is_known_one_byte(a) && Text::is_known_one_byte(b);
                assert_eq!(Text::is_known_one_byte(&made), both);
                assert!(!both || made.is_ascii());
            }
            // From here on this one knows it, if it is so.
            Text::is_one_byte(a);
        }
    }

    /// A short text is copied with what lies behind it in its block: nobody sees that.
    #[test]
    fn what_a_piece_has_too_much_is_written_over() {
        for a in 0..=PIECE + 2 {
            for b in 0..=PIECE + 2 {
                let (one, other) = (Text::new(&"a".repeat(a)), Text::new(&"b".repeat(b)));
                // Longer once: its block has bytes behind the text that say something.
                let mut cut = Text::new(&"c".repeat(PIECE));
                cut = Text::new(&cut[..a.min(PIECE)]);
                for parts in [
                    [&one, &other, &cut],
                    [&other, &cut, &one],
                    [&cut, &one, &other],
                ] {
                    let each = parts.map(|text| Some(Part::Text(text)));
                    let made = Text::of(each.into_iter()).expect("a text");
                    let want: String = parts.iter().map(|text| &***text).collect();
                    assert_eq!(&*made, want);
                    let mut grown = Text::new("begun ");
                    assert!(Text::push(&mut grown, each.into_iter()));
                    assert_eq!(&*grown, format!("begun {want}"));
                }
            }
        }
    }

    /// A number is written by the word, and the last of them ends where the block does.
    #[test]
    fn a_number_is_the_same_wherever_the_block_ends() {
        for i in numbers() {
            for before in (0..34).step_by(if cfg!(miri) { 11 } else { 1 }) {
                let before = Text::new(&"x".repeat(before));
                let parts = [Part::Text(&before), Part::Int(i), Part::Text(&before)];
                for some in [&parts[..2], &parts[..]] {
                    let made = Text::of(some.iter().copied().map(Some)).expect("a text");
                    let after = if some.len() == 3 { &*before } else { "" };
                    assert_eq!(&*made, format!("{}{i}{after}", &*before));
                }
            }
        }
        // All of up to five digits, and a stride through the ones of eight.
        let (few, stride) = if cfg!(miri) {
            (200, 9_999_973)
        } else {
            (100_000, 9_973)
        };
        for n in (0..few)
            .chain((0..100_000_000).step_by(stride))
            .chain([99_999_999])
        {
            let said = eight_digits(n).to_le_bytes();
            assert_eq!(std::str::from_utf8(&said), Ok(format!("{n:08}").as_str()));
            assert_eq!(digits_in(u64::from(n)), n.to_string().len());
        }
        assert_eq!(digits_in(u64::MAX), 20);
    }

    #[test]
    fn a_part_that_is_not_there_makes_no_text() {
        let back = || GIVEN_BACK.with(Cell::get);
        let (a, before) = (Text::new("a"), back());
        for at in 0..3 {
            let mut parts = [
                Some(Part::Text(&a)),
                Some(Part::Int(7)),
                Some(Part::Text(&a)),
            ];
            parts[at] = None;
            assert!(Text::of(parts.into_iter()).is_none(), "{at}");
        }
        assert_eq!((Text::count(&a), back()), (1, before));
    }

    /// The sizes that blocks have, up to which a text may grow where it lies.
    #[test]
    fn a_text_grows_in_its_block_and_moves_when_that_is_full() {
        for start in samples() {
            let mut text = Text::new(&start);
            let mut want = start.clone();
            let (mut moved, mut blocks) = (0, 0);
            for i in 0..if cfg!(miri) { 200 } else { 3000 } {
                let (at, size) = (text.at, size_of_block(text.len()));
                let more = Text::new(["ab", "", "é", "c"][i % 4]);
                let number = i as i64 - 1500;
                assert!(Text::push(
                    &mut text,
                    [Part::Text(&more), Part::Int(number)].into_iter().map(Some)
                ));
                want.push_str(&format!("{}{number}", &*more));
                assert_eq!((Text::count(&text), text.len()), (1, want.len()));
                if i % 100 == 0 {
                    assert_eq!(&*text, want.as_str());
                }
                moved += usize::from(text.at != at);
                blocks += usize::from(size_of_block(text.len()) != size);
            }
            assert_eq!(&*text, want.as_str());
            // Not once in between, and no more often than there are sizes on the way.
            assert!(moved <= blocks, "{moved} moves for {blocks} sizes");
            assert!(blocks < 60, "{blocks}");
        }
    }

    #[test]
    fn a_text_that_another_holds_stays_as_it_is() {
        let back = || GIVEN_BACK.with(Cell::get);
        let before = back();
        let mut text = Text::new("abc");
        let other = text.clone();
        let more = Text::new("d");
        assert!(!Text::push(
            &mut text,
            [Some(Part::Text(&more))].into_iter()
        ));
        assert_eq!((&*text, &*other, Text::count(&text)), ("abc", "abc", 2));
        drop(other);
        assert!(!Text::push(
            &mut text,
            [Some(Part::Int(1)), None].into_iter()
        ));
        assert_eq!(&*text, "abc");
        assert!(Text::push(&mut text, [Some(Part::Text(&more))].into_iter()));
        assert_eq!((&*text, Text::count(&more), back()), ("abcd", 1, before));
        // Its block is another one when it's this much longer, and the old one goes back.
        assert!(Text::push(
            &mut text,
            std::iter::repeat_n(Some(Part::Int(77)), 100)
        ));
        assert_eq!((text.len(), back()), (204, before + 1));
    }

    /// Texts of all lengths around the first room there is, read in pieces of all sizes, with
    /// the right length expected, a wrong one and none.
    #[test]
    fn a_text_is_read_to_where_it_stays() {
        let lens: &[usize] = match cfg!(miri) {
            true => &[0, 1, 17, 300],
            false => &[
                0,
                1,
                15,
                16,
                17,
                300,
                UNKNOWN - 1,
                UNKNOWN,
                UNKNOWN + 1,
                40_000,
            ],
        };
        for &len in lens {
            for letters in ["abc", "aé€\u{1F6AC}", "\0"] {
                let says: String = letters.chars().cycle().take(len).collect();
                let bytes = says.as_bytes();
                for expected in [0, 1, bytes.len(), bytes.len() / 2, 2 * bytes.len() + 9] {
                    for piece in [1, 7, 4_096, usize::MAX] {
                        if piece < 100 && len > 1_000 {
                            continue;
                        }
                        let mut left = bytes;
                        let made = Text::from_reader(expected, |room| {
                            assert!(!room.is_empty());
                            let n = piece.min(room.len()).min(left.len());
                            let (now, later) = left.split_at(n);
                            room[..n].copy_from_slice(now);
                            left = later;
                            Ok::<usize, ()>(n)
                        });
                        let mut made = made.expect("no error").expect("a text");
                        assert_eq!(&*made, says, "{len}, {expected}, {piece}");
                        assert_eq!(Text::is_known_one_byte(&made), says.is_ascii());
                        // Its block is what one of this length has: it grows as any other.
                        assert!(Text::push_text(&mut made, &Text::new("and more")));
                        assert_eq!(&*made, says.clone() + "and more");
                    }
                }
            }
        }
    }

    /// Whoever asks such a text for its length goes by what it knows of itself.
    #[test]
    fn a_text_of_bytes_knows_whether_each_is_a_character() {
        for few in (0..70).step_by(if cfg!(miri) { 9 } else { 1 }) {
            for letter in ["", "a", "\0", "é", "€", "\u{1F6AC}"] {
                let says = "x".repeat(few) + letter + "y";
                let text = Text::from_bytes(says.as_bytes()).expect("a text");
                assert_eq!(&*text, says);
                assert_eq!(Text::is_known_one_byte(&text), says.is_ascii(), "{says:?}");
            }
        }
    }

    #[test]
    #[should_panic(expected = "more was read than there was room for")]
    fn nobody_says_that_more_was_read_than_there_was_room_for() {
        let _ = Text::from_reader(10, |room| Ok::<usize, ()>(room.len() + 1));
    }

    #[test]
    fn what_is_read_and_is_no_text_is_none_and_an_error_goes_on() {
        for expected in [0, 3, 100] {
            for bytes in [
                &b"ab\xff"[..],
                b"\xc3",
                &[b"x".repeat(50), vec![0xe2, 0x82]].concat(),
            ] {
                let mut left = bytes;
                let made = Text::from_reader(expected, |room| {
                    std::io::Read::read(&mut left, room).map_err(|e| e.to_string())
                });
                assert!(made.expect("no error").is_none());
            }
            let mut times = 0;
            let said = Text::from_reader(expected, |room| {
                times += 1;
                room[0] = b'a';
                match times {
                    3 => Err("the disk is gone"),
                    _ => Ok(1),
                }
            });
            assert_eq!(said.err(), Some("the disk is gone"));
        }
    }

    /// One text behind another, of every length around the sizes of short copies and of small
    /// blocks, says the same whichever way it's put there.
    #[test]
    fn a_text_goes_behind_another_in_every_way() {
        let of = |n: usize| -> String { ('a'..='z').cycle().skip(n % 7).take(n).collect() };
        let step = if cfg!(miri) { 5 } else { 1 };
        for had in (0..150).step_by(step) {
            for adds in (0..40).step_by(step).chain([200]) {
                let (a, b) = (of(had), of(adds));
                let (first, second) = (Text::new(&a), Text::new(&b));
                let want = format!("{a}{b}");
                assert_eq!(&*Text::joined(&first, &second), want);
                let mut one = Text::new(&a);
                assert!(Text::push_text(&mut one, &second));
                let mut other = Text::new(&a);
                let parts = [Some(Part::Text(&second))];
                assert!(Text::push(&mut other, parts.into_iter()));
                assert_eq!((&*one, &*other), (want.as_str(), want.as_str()));
                assert_eq!((Text::count(&one), Text::count(&second)), (1, 1));
                let shared = one.clone();
                assert!(!Text::push_text(&mut one, &second));
                assert_eq!((&*one, &*shared), (want.as_str(), want.as_str()));
            }
        }
    }

    /// What is known of a text that grows is what is known of all its parts.
    #[test]
    fn a_text_that_grows_knows_whether_it_is_one_byte_a_character() {
        for (start, more) in [("ab", "cd"), ("ab", "é"), ("é", "cd"), ("", "")] {
            for (ask, ask_more) in [(false, false), (true, false), (false, true), (true, true)] {
                let (mut text, more) = (Text::new(start), Text::new(more));
                let known =
                    [(ask, &text), (ask_more, &more)].map(|(ask, t)| ask && Text::is_one_byte(t));
                let mut by_text = Text::joined(&text, &Text::of(std::iter::empty()).unwrap());
                assert!(Text::push(&mut text, [Some(Part::Text(&more))].into_iter()));
                assert!(Text::push_text(&mut by_text, &more));
                for text in [&text, &by_text] {
                    assert_eq!(Text::is_known_one_byte(text), known == [true, true]);
                }
                assert_eq!(Text::is_one_byte(&text), text.is_ascii());
            }
        }
    }

    /// A block is as long as its text needs, in the allocator's own sizes.
    #[test]
    fn a_block_is_at_most_a_quarter_longer_than_it_has_to_be() {
        let mut last = 0;
        let up_to = if cfg!(miri) { 2_000 } else { 70_000 };
        for len in (0..up_to).chain([1 << 20, (1 << 20) + 1, 123_456_789]) {
            let (needs, size) = (BYTES + len, size_of_block(len).expect("a size"));
            assert!(size >= needs && size % 16 == 0, "{len}");
            // Machine code reads the first byte of a text that may be empty.
            assert!(size > BYTES, "{len}");
            let needs = needs.max(BYTES + 1);
            assert!(
                size - needs < 16 || size * 4 <= needs * 5,
                "{size} for {needs}"
            );
            assert!(size >= last, "{len}");
            last = size;
        }
    }

    /// Parts that are others when they are written than when their lengths were asked.
    #[test]
    fn a_text_is_never_shorter_or_longer_than_its_room() {
        let (long, short) = (Text::new("0123456789"), Text::new("0"));
        let said = |first: &Text, then: &Text| {
            let turn = Cell::new(0);
            let part = |_| {
                turn.set(turn.get() + 1);
                Some(Part::Text(if turn.get() == 1 { first } else { then }))
            };
            let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                Text::of((0..1).map(part))
            }));
            made.err()
                .and_then(|why| why.downcast_ref::<&str>().copied())
        };
        assert_eq!(said(&short, &long), Some("a text longer than its room"));
        assert_eq!(said(&long, &short), Some("a text shorter than its room"));
        assert_eq!(said(&long, &long), None);
        // And a number in a room of another width.
        for (i, left) in [(12345, 4), (12345, 6), (-1, 1), (0, 2), (i64::MIN, 19)] {
            let mut room = [MaybeUninit::uninit(); 40];
            let wrong = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut rest = Rest(&mut room[..left]);
                rest.int(i);
                rest.ends_here();
            }));
            assert!(wrong.is_err(), "{i} in {left}");
        }
    }

    #[test]
    fn a_clone_is_the_same_block_and_each_holder_lets_go_once() {
        for s in samples() {
            let a = Text::new(&s);
            let b = a.clone();
            assert!(Text::ptr_eq(&a, &b));
            assert_eq!((Text::count(&a), Text::count(&b)), (2, 2));
            let many: Vec<Text> = std::iter::repeat_with(|| a.clone()).take(50).collect();
            assert_eq!(Text::count(&b), 52);
            drop(many);
            assert_eq!(Text::count(&b), 2);
            drop(a);
            assert_eq!(Text::count(&b), 1);
            // The last holder still reads it.
            assert_eq!(&*b, s.as_str());
        }
    }

    #[test]
    fn a_block_is_given_back_once_with_its_last_holder() {
        let back = || GIVEN_BACK.with(Cell::get);
        for s in samples() {
            let before = back();
            let a = Text::new(&s);
            let b = a.clone();
            let c = Text::joined(&a, &b);
            drop(a);
            assert_eq!(back(), before, "one holder is left");
            drop(b);
            assert_eq!(back(), before + 1);
            drop(vec![c.clone(), c.clone()]);
            assert_eq!(back(), before + 1);
            drop(c);
            assert_eq!(back(), before + 2);
        }
    }

    /// A count is taken up to its top and back, and the block is there to
    /// the end. (One more clone ends the process, which a test cannot see
    /// from inside it.)
    #[test]
    fn a_count_at_its_top_is_still_a_count() {
        let a = Text::new("kept");
        a.head().count.set(usize::MAX - 1);
        let b = a.clone();
        assert_eq!(Text::count(&a), usize::MAX);
        drop(b);
        assert_eq!(Text::count(&a), usize::MAX - 1);
        assert_eq!(&*a, "kept");
        // Given its right count again, so that the block is freed.
        a.head().count.set(1);
    }

    #[test]
    fn texts_are_equal_by_what_they_say_and_ordered_and_hashed_as_strings_are() {
        let hash = |t: &dyn Fn(&mut std::collections::hash_map::DefaultHasher)| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            t(&mut h);
            h.finish()
        };
        let all = samples();
        for x in &all {
            for y in &all {
                let (a, b) = (Text::new(x), Text::new(y));
                assert_eq!(a == b, x == y, "{x:?} {y:?}");
                assert_eq!(a.cmp(&b), x.cmp(y));
                assert_eq!(a.partial_cmp(&b), x.partial_cmp(y));
                assert_eq!(a == *y.as_str(), x == y);
                assert_eq!(a == y.as_str(), x == y);
            }
            let t = Text::new(x);
            assert_eq!(t, t.clone(), "one block is equal to itself");
            assert_eq!(
                hash(&|h| t.hash(h)),
                hash(&|h| x.as_str().hash(h)),
                "so a map keyed by texts is asked with a &str"
            );
        }
        let map: HashMap<Text, usize> = all
            .iter()
            .zip(0..)
            .map(|(s, i)| (s.as_str().into(), i))
            .collect();
        for (s, i) in all.iter().zip(0..) {
            assert_eq!(map.get(s.as_str()), Some(&i));
        }
    }

    #[test]
    fn an_option_of_a_text_is_one_word_and_reads_back() {
        let some = Some(Text::new("a"));
        assert_eq!(some.as_deref(), Some("a"));
        let none: Option<Text> = None;
        assert!(none.is_none());
    }

    #[test]
    fn a_size_no_block_can_have_is_none_and_not_a_wrapped_one() {
        assert!(layout_of(usize::MAX).is_none());
        assert!(layout_of(usize::MAX - BYTES + 1).is_none());
        assert!(layout_of(isize::MAX as usize).is_none());
        assert_eq!(layout_of(LARGEST.size() - BYTES), Some(LARGEST));
        assert!(layout_of(LARGEST.size() - BYTES + 1).is_none());
        let some = layout_of(128 - BYTES).expect("a block");
        assert_eq!((some.size(), some.align()), (128, align_of::<Head>()));
    }

    #[test]
    fn a_text_held_by_a_threads_own_storage_is_dropped_with_it() {
        thread_local! {
            static HELD: std::cell::RefCell<Vec<Text>> = const { std::cell::RefCell::new(Vec::new()) };
        }
        std::thread::spawn(|| {
            HELD.with(|held| {
                let t = Text::new("dropped as the thread ends");
                held.borrow_mut().push(t.clone());
                held.borrow_mut().push(t);
            });
        })
        .join()
        .expect("the thread ended well");
    }
}
