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
//! UTF-8 before the `Text` was made: [`Blank::done`] makes it, and only of a
//! block that is written to its end. The text is never written again, so
//! shared reads of it are sound. The two words of the header are only read
//! and written through a [`Cell`], by one thread: a `Text` is neither `Send`
//! nor `Sync`. Of the second only the lowest bit is ever changed, and every
//! reader of the length shifts it out ([`Head::bytes`]). The block is freed by the holder that finds the count at one, once. The
//! pointer to the text is made from the pointer to the block and not from a
//! reference to the header, which covers the header alone.

use core::borrow::Borrow;
use core::cell::Cell;
use core::cmp::Ordering;
use core::fmt;
use core::hash::{Hash, Hasher};
use core::marker::PhantomData;
use core::mem::{align_of, size_of, MaybeUninit};
use core::ops::Deref;
use core::ptr::NonNull;
use std::alloc::{alloc, dealloc, handle_alloc_error, Layout};
use std::rc::Rc;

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
/// The block is as long as the text needs and no longer. It lies at a multiple
/// of eight, as this does: whoever compares texts a word at a time reads a few
/// bytes behind the end of one, in the last word that has a byte of it, and
/// leaves them out.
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

/// A string that is never changed, shared by counting: one word.
///
/// It is read as a `&str` wherever one is asked for. Two texts are equal
/// when their characters are, and are compared by their pointers first.
#[repr(transparent)]
pub struct Text {
    at: NonNull<Head>,
    /// Held by one thread and dropped like an `Rc`.
    own: PhantomData<Rc<str>>,
}

/// The block of a text of `len` bytes, or `None` where there is no such
/// block: its size is past what an allocation may have.
fn layout_of(len: usize) -> Option<Layout> {
    let size = BYTES.checked_add(len)?;
    Layout::from_size_align(size, align_of::<Head>()).ok()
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
}

/// How many bytes `i` takes in decimal, with its sign.
#[inline]
fn width(i: i64) -> usize {
    let digits = (i.unsigned_abs() | 1).ilog10() as usize + 1;
    digits + usize::from(i < 0)
}

/// The numbers from 00 to 99, two bytes each.
const PAIRS: [[u8; 2]; 100] = {
    let mut all = [[b'0'; 2]; 100];
    let mut n = 0;
    while n < 100 {
        all[n] = [b'0' + (n / 10) as u8, b'0' + (n % 10) as u8];
        n += 1;
    }
    all
};

/// `i` in decimal in all of `place`, which is [`width`] bytes long.
///
/// # Panics
///
/// Where it isn't: no byte of it is left as it was.
#[inline]
fn write_int(i: i64, place: &mut [MaybeUninit<u8>]) {
    let mut n = i.unsigned_abs();
    let mut at = place.len();
    let mut put = |byte: u8| {
        at = at.wrapping_sub(1);
        place[at].write(byte);
    };
    while n >= 100 {
        let [tens, ones] = PAIRS[(n % 100) as usize];
        put(ones);
        put(tens);
        n /= 100;
    }
    let [tens, ones] = PAIRS[n as usize];
    put(ones);
    if n >= 10 {
        put(tens);
    }
    if i < 0 {
        put(b'-');
    }
    assert!(at == 0, "a number shorter than its room");
}

/// The block of a text that isn't written to its end yet. Nobody else has it.
struct Blank {
    at: NonNull<Head>,
    /// How long the text is to be, and how much of it there is.
    len: usize,
    written: usize,
}

impl Blank {
    /// A block for a text of `len` bytes, its header written. `one_byte` says that it's known
    /// to be one byte a character.
    #[inline]
    fn new(len: usize, one_byte: bool) -> Blank {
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
                said: Cell::new(len << 1 | usize::from(one_byte)),
            });
        }
        Blank {
            at,
            len,
            written: 0,
        }
    }

    /// The next `n` bytes, which the caller writes all of, as UTF-8.
    ///
    /// # Panics
    ///
    /// Where there are not so many.
    #[inline]
    fn next(&mut self, n: usize) -> &mut [MaybeUninit<u8>] {
        assert!(n <= self.len - self.written, "a text longer than its room");
        // SAFETY: the block has `len` bytes behind its header, of which `written` and these
        // `n` are some, and nobody has a reference into it: this one ends before the next.
        // They may hold anything, as `MaybeUninit` may.
        let place = unsafe {
            let to = self.at.as_ptr().cast::<u8>().add(BYTES + self.written);
            core::slice::from_raw_parts_mut(to.cast::<MaybeUninit<u8>>(), n)
        };
        self.written += n;
        place
    }

    #[inline]
    fn text(&mut self, s: &str) {
        let place = self.next(s.len());
        // SAFETY: as many bytes as `place` has, out of a text that is another block's.
        unsafe {
            let to = place.as_mut_ptr().cast::<u8>();
            core::ptr::copy_nonoverlapping(s.as_ptr(), to, s.len());
        }
    }

    /// The text, all of it written.
    ///
    /// # Panics
    ///
    /// Where it isn't.
    #[inline]
    fn done(self) -> Text {
        assert!(self.written == self.len, "a text shorter than its room");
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

impl Text {
    /// A text of its own with what `s` says.
    #[inline]
    pub fn new(s: &str) -> Text {
        Text::filled([s], false)
    }

    /// The text of `parts`, one after another: how long it is comes first, and then each is
    /// written once, where it stays. `None` where one of them is, and nothing is made. The
    /// text is known to be one byte a character where each part is.
    #[inline]
    pub fn of<'a>(parts: impl Iterator<Item = Option<Part<'a>>> + Clone) -> Option<Text> {
        let (mut len, mut one_byte) = (0usize, true);
        for part in parts.clone() {
            let more = match part? {
                Part::Text(text) => {
                    one_byte &= Text::is_known_one_byte(text);
                    text.len()
                }
                Part::Int(i) => width(i),
                Part::Word(word) => word.len(),
            };
            len = match len.checked_add(more) {
                Some(len) => len,
                None => too_long(),
            };
        }
        // Parts that are others the second time round don't fit, and that is a panic.
        let mut blank = Blank::new(len, one_byte);
        for part in parts {
            match part? {
                Part::Text(text) => blank.text(text),
                Part::Int(i) => write_int(i, blank.next(width(i))),
                Part::Word(word) => blank.text(word),
            }
        }
        Some(blank.done())
    }

    /// The text of `a` and then `b`, copied once each into its block. It's known to be one
    /// byte a character where both are.
    #[inline]
    pub fn joined(a: &Text, b: &Text) -> Text {
        let one_byte = Text::is_known_one_byte(a) && Text::is_known_one_byte(b);
        Text::filled([a, b], one_byte)
    }

    /// The text of `parts`, one after another.
    #[inline]
    fn filled<const N: usize>(parts: [&str; N], one_byte: bool) -> Text {
        let mut len = 0usize;
        for part in parts {
            // Parts that together are longer than an address can say.
            len = match len.checked_add(part.len()) {
                Some(len) => len,
                None => too_long(),
            };
        }
        let mut blank = Blank::new(len, one_byte);
        parts.into_iter().for_each(|part| blank.text(part));
        blank.done()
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

    /// The text is read, and the answer yes is kept.
    #[inline(never)]
    fn find_out(this: &Text) -> bool {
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

    /// How many characters the text has.
    #[inline]
    pub fn characters(this: &Text) -> usize {
        match Text::is_one_byte(this) {
            true => this.len(),
            false => this.chars().count(),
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
            assert_eq!(&*one, i.to_string());
            assert_eq!(width(i), i.to_string().len());
            assert!(Text::is_known_one_byte(&one));
        }
        assert_eq!(&*Text::of(std::iter::empty()).expect("a text"), "");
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
        for (i, room) in [(12345, 4), (12345, 6), (-1, 1), (0, 2)] {
            let mut place = [MaybeUninit::uninit(); 8];
            let wrong = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                write_int(i, &mut place[..room]);
            }));
            assert!(wrong.is_err(), "{i} in {room}");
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
        let most = layout_of(100).expect("a block");
        assert_eq!(
            (most.size(), most.align()),
            (BYTES + 100, align_of::<Head>())
        );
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
