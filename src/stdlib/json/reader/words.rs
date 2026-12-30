// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Short texts that stood in a document before.
//!
//! Data says the same few words over and over: a state, a country, a kind. Each was
//! a text of its own, with a block that was made, filled and given back. Now a text
//! of up to sixteen bytes is looked for among the last ones, and if it's there it is
//! that one, with one holder more. So two values from a document that say the same
//! may be one text, as two literals of a script are. Nobody can tell but by the
//! time it takes: a text that somebody else holds is copied before it's changed.
//!
//! **What doesn't repeat isn't looked for long.** Names and numbers in quotes are new
//! each time, and to look for one and to keep it costs a third of what making it
//! does. So the reader counts how it goes ([`Words::luck`]). And in a short document
//! nothing comes often enough ([`WORTH`]).
//!
//! **Nothing stays when the document is read.** The table lets go of its texts then
//! ([`Words::rest`]), and what is in the value holds itself.

use crate::value::Text;

/// So many texts are kept, each in the one place that its bytes choose.
const MANY: usize = 128;

/// The longest that is, in bytes.
const LONG: usize = 16;

/// A document shorter than that, in bytes, is read without the table.
const WORTH: usize = 2048;

/// So often a document's texts may be new ones before nobody looks any more. One that was there
/// is worth as much as [`FOUND`] of them cost.
const LUCK: i32 = 64;
const FOUND: i32 = 3;

#[derive(Default)]
struct Word {
    /// The bytes, and nothing behind them. No text in a document has a zero in it, so they say
    /// how long it is.
    bytes: u128,
    text: Option<Text>,
}

#[derive(Default)]
pub(super) struct Words {
    /// [`MANY`] places, or none before the first text.
    all: Vec<Word>,
    /// The places that have one.
    used: Vec<u8>,
    luck: i32,
}

const _: () = assert!(MANY <= 256);

impl Words {
    /// A document of so many bytes begins. How it went with the last one says little about
    /// this one.
    #[inline(always)]
    pub(super) fn begin(&mut self, long: usize) {
        self.luck = if long < WORTH { 0 } else { LUCK };
    }

    /// The document is read, or it was none.
    #[inline(always)]
    pub(super) fn rest(&mut self) {
        if !self.used.is_empty() {
            self.let_go();
        }
    }

    #[inline(never)]
    fn let_go(&mut self) {
        for at in self.used.drain(..) {
            if let Some(word) = self.all.get_mut(usize::from(at)) {
                *word = Word::default();
            }
        }
    }

    /// The text that `word` is, which begins at `at` in `text`.
    #[inline(always)]
    pub(super) fn text(&mut self, text: &[u8], at: usize, word: &str) -> Text {
        let long = word.len();
        if self.luck > 0 && (1..=LONG).contains(&long) {
            // (Near the end of a document nothing is looked for.)
            if let Some(front) = text.get(at..).and_then(|rest| rest.first_chunk()) {
                let bytes = u128::from_le_bytes(*front) & (u128::MAX >> (8 * (LONG - long)));
                return self.word(bytes, word);
            }
        }
        Text::new(word)
    }

    #[inline(always)]
    fn word(&mut self, bytes: u128, word: &str) -> Text {
        match self.all.get_mut(place(bytes)) {
            Some(Word {
                bytes: its,
                text: Some(text),
            }) if *its == bytes => {
                self.luck = (self.luck + FOUND).min(LUCK);
                Text::clone(text)
            }
            _ => self.new_word(bytes, word),
        }
    }

    #[inline(never)]
    fn new_word(&mut self, bytes: u128, word: &str) -> Text {
        self.luck -= 1;
        if self.all.is_empty() {
            self.all.resize_with(MANY, Word::default);
        }
        let text = Text::new(word);
        let at = place(bytes);
        if let Some(there) = self.all.get_mut(at) {
            if there.text.is_none() {
                self.used.push(at as u8);
            }
            let text = Some(Text::clone(&text));
            *there = Word { bytes, text };
        }
        text
    }
}

/// Where a text with these bytes lies, if it's there.
#[inline(always)]
fn place(bytes: u128) -> usize {
    const MIX: u64 = 0xd6e8_feb8_6659_fd93;
    let both = bytes as u64 ^ ((bytes >> 64) as u64).rotate_left(29);
    (both.wrapping_mul(MIX) >> (64 - MANY.ilog2())) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(words: &mut Words, all: &str) -> Vec<Text> {
        let mut at = 0;
        let mut got = Vec::new();
        for word in all.split_inclusive(' ') {
            let one = word.trim_end();
            got.push(words.text(all.as_bytes(), at, one));
            at += word.len();
        }
        got
    }

    #[test]
    fn a_word_that_stood_there_before_is_the_same_text() {
        let mut words = Words::default();
        words.begin(WORTH);
        let long = "a-word-of-seventeen";
        let all = format!("paid new paid sixteen-bytes-ok sixteen-bytes-ok {long} {long} new é é end-of-all-of-it-here");
        let got = read(&mut words, &all);
        let want: Vec<&str> = all.split(' ').collect();
        assert!(got.iter().map(|text| &**text).eq(want));
        let same = |one: usize, other: usize| Text::ptr_eq(&got[one], &got[other]);
        assert!(same(0, 2) && same(3, 4) && same(1, 7) && same(8, 9));
        assert!(!same(5, 6), "a longer one is made each time");
        // Whoever has one of them holds it, and so does the table until the document is read.
        assert_eq!(Text::count(&got[0]), 3);
        words.rest();
        assert_eq!(Text::count(&got[0]), 2);
        assert!(words.all.iter().all(|word| word.text.is_none()) && words.used.is_empty());
        // A short document has no use for it.
        words.begin(WORTH - 1);
        let got = read(&mut words, &all);
        assert!(got.iter().all(|text| Text::count(text) == 1));
    }

    /// Words that agree in all but one byte, or in all but how many there are, are two texts.
    #[test]
    fn words_that_are_nearly_alike_are_two_texts() {
        let mut words = Words::default();
        for long in 1..=LONG {
            let one = "x".repeat(long);
            for at in 0..long {
                let mut other = one.clone().into_bytes();
                other[at] ^= 1;
                let other = String::from_utf8(other).expect("ASCII");
                let all = format!("{one} {other} {one} {other} ................");
                words.begin(WORTH);
                let got = read(&mut words, &all);
                assert_eq!((&*got[0], &*got[1]), (&*one, &*other));
                assert_eq!((&*got[2], &*got[3]), (&*one, &*other));
            }
            if long < LONG {
                let all = format!("{one} {one}x {one} {one}x ................");
                let got = read(&mut words, &all);
                assert_eq!((got[2].len(), got[3].len()), (long, long + 1));
            }
        }
    }

    #[test]
    fn nobody_looks_for_what_is_new_each_time() {
        let mut words = Words::default();
        words.begin(WORTH);
        let all: String = (0..3 * LUCK).map(|n| format!("name-{n} ")).collect();
        let got = read(&mut words, &(all.clone() + "................"));
        let kept = got.iter().filter(|text| Text::count(text) == 2).count();
        assert!(kept <= LUCK as usize, "{kept} are kept");
        assert_eq!(words.luck, 0);
        // Where every other one was there before, it goes on.
        words.begin(WORTH);
        let all: String = (0..3 * LUCK).map(|n| format!("name-{n} paid ")).collect();
        read(&mut words, &(all + "................"));
        assert!(words.luck > 0);
    }
}
