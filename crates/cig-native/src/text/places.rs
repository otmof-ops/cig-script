// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Where the characters of a long text lie that isn't one byte a character.
//!
//! A character's place is counted in characters, and a text is UTF-8. So
//! `t[i]`, `t.len()` and `t.slice(i, j)` had to walk such a text from an end,
//! and a script that read one of 40,000 characters from start to end walked it
//! 40,000 times. One `é` in a source file was enough for that.
//!
//! A text that is asked again gets marks: for each [`EACH`] bytes, how many
//! characters begin before them. Any place is a few steps from a mark then, and
//! the next one is a step from the last. To make them takes about as long as to
//! count the characters, and they are a sixteenth of what the text is.
//!
//! **The marks hold their text.** That's what makes its address mean anything
//! ([the text's page](super) says so). There are marks of [`TEXTS`] texts at once,
//! so at the most so many live longer than the script needs them, until others
//! take their places. A text that nobody else holds can still grow: its marks let
//! go of it for that, and hold what it has become ([`growing`]).
//!
//! No `unsafe`: every number here was counted in the text it is about.

use super::Text;
use std::cell::RefCell;

/// From so many bytes on a text can get marks. A shorter one is walked in less
/// time than it takes to look its marks up.
pub(super) const LONG: usize = 128;
/// There is a mark for each so many bytes. Fewer than 256, so that a byte can
/// count the characters between two of them ([`beginning_in`]).
pub(super) const EACH: usize = 64;
/// Of how many texts there are marks at once: two that are compared, and what is
/// made of them.
const TEXTS: usize = 4;
/// A text gets marks once so many bytes of it were read for the same answers.
/// That's the second question to a long one. A short one, whose marks take
/// longer to put away than to make, waits for a few more: most lines are asked
/// for their length once.
const ENOUGH: usize = 2048;

/// Whether a character begins with this byte of a text.
#[inline(always)]
fn is_first(byte: &u8) -> bool {
    // The others are 0b10......, the lowest that a signed byte can be.
    *byte as i8 >= -0x40
}

/// How many characters begin in `bytes`, of which there are [`EACH`] at the most.
#[inline]
fn beginning_in(bytes: &[u8]) -> usize {
    // In a byte: sixteen are counted at once then.
    usize::from(bytes.iter().map(|b| u8::from(is_first(b))).sum::<u8>())
}

/// The marks of one text.
#[derive(Default)]
struct Marks {
    /// The text they are of. `None` while it grows.
    of: Option<Text>,
    /// How many characters begin before byte `EACH * i`.
    before: Vec<u32>,
    /// How many there are in all.
    characters: usize,
    /// The character that was asked for last, and the byte at which it begins.
    near: (usize, usize),
}

impl Marks {
    /// These are `text`'s from now on. What they were made of is it, or was it until
    /// it grew: its last block is counted again, and what's behind it for the first
    /// time. `None` where a mark can't say a place in it.
    fn hold(mut self, text: &Text) -> Option<Marks> {
        u32::try_from(text.len()).ok()?;
        let whole = self.before.len().saturating_sub(1);
        let mut characters = self.before.pop().unwrap_or(0) as usize;
        let rest = text.as_bytes().get(whole * EACH..)?;
        self.before.reserve(rest.len().div_ceil(EACH));
        for block in rest.chunks(EACH) {
            self.before.push(characters as u32);
            characters += beginning_in(block);
        }
        self.characters = characters;
        self.of = Some(Text::clone(text));
        Some(self)
    }

    /// The byte at which character `i` begins, and the text's end for as many as it
    /// has. `None` past that.
    fn byte_of(&mut self, i: usize) -> Option<usize> {
        let text = self.of.as_ref()?;
        let (near, byte) = self.near;
        if i == self.characters {
            return Some(text.len());
        }
        let at = if i.abs_diff(near) <= EACH {
            match i.checked_sub(near) {
                Some(on) => forward(text, byte, on)?,
                None => back(text, byte, near - i)?,
            }
        } else {
            // The last block that no more characters begin before. None of them has
            // more characters than bytes, so it isn't before this one.
            let from = i / EACH;
            let later = self.before.get(from..)?;
            let block = from + later.partition_point(|n| *n as usize <= i) - 1;
            let further = i - *self.before.get(block)? as usize;
            let bytes = text.as_bytes().iter().enumerate().skip(block * EACH);
            bytes.filter(|(_, b)| is_first(b)).nth(further)?.0
        };
        self.near = (i, at);
        Some(at)
    }
}

/// The byte `n` characters behind the one that begins at byte `at`.
fn forward(text: &str, at: usize, n: usize) -> Option<usize> {
    let mut rest = text.get(at..)?.chars();
    if let Some(before) = n.checked_sub(1) {
        rest.nth(before)?;
    }
    Some(text.len() - rest.as_str().len())
}

/// The byte `n` characters before the one that begins at byte `at`.
fn back(text: &str, at: usize, n: usize) -> Option<usize> {
    let mut rest = text.get(..at)?.chars();
    if let Some(behind) = n.checked_sub(1) {
        rest.nth_back(behind)?;
    }
    Some(rest.as_str().len())
}

/// A text that was asked and has no marks yet. Nobody holds it, so another as long
/// that has come to lie there is taken for it. It gets its marks a little early.
#[derive(Clone, Copy, PartialEq)]
struct Asked {
    address: usize,
    len: usize,
    /// How many bytes were read for the answers so far.
    read: usize,
}

/// What is kept in one thread.
struct Kept {
    marks: [Marks; TEXTS],
    /// Whose place the next ones take.
    next: usize,
    asked: [Asked; TEXTS],
    next_asked: usize,
}

const NO_MARKS: Marks = Marks {
    of: None,
    before: Vec::new(),
    characters: 0,
    near: (0, 0),
};
const NOBODY: Asked = Asked {
    address: 0,
    len: 0,
    read: 0,
};

thread_local! {
    static KEPT: RefCell<Kept> = const {
        RefCell::new(Kept {
            marks: [NO_MARKS; TEXTS],
            next: 0,
            asked: [NOBODY; TEXTS],
            next_asked: 0,
        })
    };
}

impl Kept {
    /// `text`'s marks, where it has some.
    #[inline]
    fn marks_of(&mut self, text: &Text) -> Option<&mut Marks> {
        self.place_of(text).map(|(_, marks)| marks)
    }

    /// The same, and which of the places it is.
    #[inline]
    fn place_of(&mut self, text: &Text) -> Option<(usize, &mut Marks)> {
        let mut all = self.marks.iter_mut().enumerate();
        all.find(|(_, m)| m.of.as_ref().is_some_and(|of| Text::ptr_eq(of, text)))
    }

    /// Whether `text` was asked often enough by now to get marks.
    fn is_enough(&mut self, text: &Text) -> bool {
        let (address, len) = (text.at.as_ptr() as usize, text.len());
        let mut all = self.asked.iter_mut();
        if let Some(asked) = all.find(|a| (a.address, a.len) == (address, len)) {
            asked.read = asked.read.saturating_add(len);
            return asked.read > ENOUGH;
        }
        if let Some(place) = self.asked.get_mut(self.next_asked) {
            *place = Asked {
                address,
                len,
                read: len,
            };
        }
        self.next_asked = (self.next_asked + 1) % TEXTS;
        false
    }

    /// `marks` are `text`'s, in the place of those that are the oldest.
    fn put(&mut self, marks: Marks, text: &Text) -> Option<&mut Marks> {
        let marks = marks.hold(text)?;
        let place = self.marks.get_mut(self.next)?;
        self.next = (self.next + 1) % TEXTS;
        *place = marks;
        Some(place)
    }
}

/// What `ask` says of `text`'s marks. `None` where it gets none yet.
fn with<T>(text: &Text, ask: impl FnOnce(&mut Marks) -> T) -> Option<T> {
    if text.len() < LONG {
        return None;
    }
    let asked = KEPT.try_with(|kept| {
        let mut kept = kept.try_borrow_mut().ok()?;
        if let Some(marks) = kept.marks_of(text) {
            return Some(ask(marks));
        }
        if !kept.is_enough(text) {
            return None;
        }
        #[cfg(test)]
        tests::MADE.with(|n| n.set(n.get() + 1));
        kept.put(Marks::default(), text).map(ask)
    });
    asked.ok().flatten()
}

/// Whether `text` has marks, so it isn't one byte a character.
#[inline]
pub(super) fn has(text: &Text) -> bool {
    text.len() >= LONG
        && KEPT
            .try_with(|kept| {
                let kept = kept.try_borrow_mut();
                kept.is_ok_and(|mut kept| kept.marks_of(text).is_some())
            })
            .unwrap_or(false)
}

/// How many characters `text` has, which isn't one byte a character.
pub(super) fn characters(text: &Text) -> usize {
    with(text, |marks| marks.characters).unwrap_or_else(|| text.chars().count())
}

/// The byte at which character `i` of `text` begins, which isn't one byte a
/// character, and its end for as many as it has. `None` past that.
pub(super) fn byte_of(text: &Text, i: usize) -> Option<usize> {
    with(text, |marks| marks.byte_of(i)).unwrap_or_else(|| forward(text, 0, i))
}

/// Whether `text`, which two hold, was made longer by `grow`. If its marks are the
/// other one, they let go of it for that. It keeps them, and what `grow` put behind
/// it is counted. `false`, and nothing has changed, where somebody else holds it.
#[cold]
#[inline(never)]
pub(super) fn growing(text: &mut Text, grow: impl FnOnce(&mut Text) -> bool) -> bool {
    // It may have been read since, and be one byte a character: no matter.
    let taken = KEPT.try_with(|kept| {
        let mut kept = kept.try_borrow_mut().ok()?;
        let (place, marks) = kept.place_of(text)?;
        Some((place, std::mem::take(marks)))
    });
    let Some((place, mut marks)) = taken.ok().flatten() else {
        return false;
    };
    // This lets go of it, and it has one holder left.
    marks.of = None;
    let grown = grow(text);
    // Back where they were: a text that grows all day takes nobody else's place.
    let _ = KEPT.try_with(|kept| {
        if let (Ok(mut kept), Some(marks)) = (kept.try_borrow_mut(), marks.hold(text)) {
            if let Some(place) = kept.marks.get_mut(place) {
                *place = marks;
            }
        }
    });
    grown
}

#[cfg(test)]
mod tests {
    use super::super::Part;
    use super::*;
    use std::cell::Cell;

    thread_local! {
        /// How many texts this thread has made marks of.
        pub(super) static MADE: Cell<usize> = const { Cell::new(0) };
    }

    fn made() -> usize {
        MADE.with(Cell::get)
    }

    /// All marks of this thread go.
    fn let_all_go() {
        KEPT.with(|kept| kept.borrow_mut().marks = [NO_MARKS; TEXTS]);
    }

    /// The first and the last character of two, three and four bytes, and one of each
    /// in between.
    const WIDE: [char; 9] = [
        '\u{80}',
        'é',
        '\u{7ff}',
        '\u{800}',
        '€',
        '\u{ffff}',
        '\u{10000}',
        '\u{1f600}',
        '\u{10ffff}',
    ];

    /// Texts with characters of one to four bytes, in every arrangement that lies on
    /// an edge: how many bytes there are around [`EACH`] and [`LONG`], and where the
    /// wide ones are.
    fn samples() -> Vec<String> {
        let mut out = Vec::new();
        // Miri takes some thousand times as long for a step.
        let some = [1, 2, 64, 129, 260];
        let lengths = [0, 1, 2, 63, 64, 65, 127, 128, 129, 191, 192, 193, 700];
        for n in if cfg!(miri) { &some[..] } else { &lengths[..] } {
            let n = *n;
            let plain: Vec<char> = ('a'..='z').cycle().take(n).collect();
            for wide in WIDE.into_iter().step_by(if cfg!(miri) { 4 } else { 1 }) {
                out.push(std::iter::repeat_n(wide, n).collect());
                for at in [0, n / 2, n.saturating_sub(1)] {
                    let mut one = plain.clone();
                    if let Some(c) = one.get_mut(at) {
                        *c = wide;
                    }
                    out.push(one.into_iter().collect());
                }
                let mixed = |(i, c): (usize, &char)| if i % 7 == 3 { wide } else { *c };
                out.push(plain.iter().enumerate().map(mixed).collect());
            }
        }
        out.retain(|s: &String| !s.is_ascii());
        out
    }

    /// Where each character of `s` begins, and its end.
    fn places(s: &str) -> Vec<usize> {
        s.char_indices()
            .map(|(at, _)| at)
            .chain([s.len()])
            .collect()
    }

    /// Asked until it has marks, where it can get some.
    fn marked(s: &str) -> Text {
        let text = Text::new(s);
        for _ in 0..=ENOUGH / LONG {
            characters(&text);
        }
        assert_eq!(has(&text), s.len() >= LONG, "{} bytes", s.len());
        text
    }

    /// Every place, asked for in several orders, is where a walk from the start finds
    /// it, by the marks and without them.
    #[test]
    fn a_place_is_where_a_walk_from_the_start_finds_it() {
        for s in samples()
            .into_iter()
            .step_by(if cfg!(miri) { 9 } else { 1 })
        {
            let want = places(&s);
            let n = want.len();
            let hold = |order: &mut dyn Iterator<Item = usize>, text: &Text| {
                for i in order.step_by(if cfg!(miri) { 17 } else { 1 }) {
                    assert_eq!(byte_of(text, i), want.get(i).copied(), "{i} of {s:?}");
                    assert_eq!(characters(text), n - 1, "{s:?}");
                }
            };
            hold(&mut (0..n + 3), &Text::new(&s));
            let text = marked(&s);
            hold(&mut (0..n + 3), &text);
            hold(&mut (0..n + 3).rev(), &text);
            // Far apart; near one another, over a mark and back.
            hold(&mut (0..n + 3).map(|i| i * 137 % (n + 3)), &text);
            hold(
                &mut (0..n + 3).flat_map(|i| [i, i + 5, i.saturating_sub(3)]),
                &text,
            );
            // Each one from each of a few, so that none is a step from the last.
            for from in [0, n / 3, n - 1] {
                hold(&mut (0..n).flat_map(|i| [from, i]), &text);
            }
        }
    }

    /// Marks are made once so much was read for the same answers: at the second
    /// question to a long text, after some more to a short one, and only once. One
    /// under [`LONG`] never gets any.
    #[test]
    fn marks_are_made_when_enough_was_read_for_nothing() {
        for (chars, questions) in [(1200, 2), (600, 2), (500, 3), (LONG / 2, 17)] {
            let_all_go();
            let text = Text::from("é".repeat(chars));
            let before = made();
            for i in 1..questions {
                assert_eq!(characters(&text), chars);
                assert_eq!((made(), Text::count(&text)), (before, 1), "{chars}: {i}");
            }
            for i in (0..chars).step_by(if cfg!(miri) { 97 } else { 1 }) {
                assert_eq!(byte_of(&text, i), Some(2 * i));
                assert_eq!((made(), Text::count(&text)), (before + 1, 2), "{chars}");
            }
        }
        let before = made();
        let short = Text::from("é".repeat(LONG / 2 - 1));
        for _ in 0..ENOUGH {
            assert_eq!(characters(&short), LONG / 2 - 1);
        }
        assert_eq!((made(), Text::count(&short)), (before, 1));
    }

    /// Several texts are asked by turns, and each keeps its marks. One more takes the
    /// place of the first, which is let go of.
    #[test]
    fn so_many_texts_have_marks_at_once() {
        let_all_go();
        let long = |i| Text::from("€".repeat(ENOUGH + i));
        let texts: Vec<Text> = (0..=TEXTS).map(long).collect();
        let (last, first) = texts.split_last().expect("there are some");
        let before = made();
        for _ in 0..5 {
            for (i, t) in first.iter().enumerate() {
                assert_eq!(characters(t), ENOUGH + i);
            }
        }
        assert_eq!(made(), before + TEXTS);
        assert!(first.iter().all(|t| Text::count(t) == 2));
        for _ in 0..2 {
            assert_eq!(characters(last), ENOUGH + TEXTS);
        }
        assert_eq!(made(), before + TEXTS + 1);
        let held: Vec<usize> = texts.iter().map(Text::count).collect();
        assert_eq!(held, [1, 2, 2, 2, 2]);
        let_all_go();
        assert!(texts.iter().all(|t| Text::count(t) == 1));
    }

    /// A text that only its marks hold beside its owner grows as any other does, and
    /// keeps them: they are made once, and what they say is said of the longer one.
    #[test]
    fn a_text_with_marks_grows_and_keeps_them() {
        let_all_go();
        for more in ["é", "x", "a€b", &"ü".repeat(200)] {
            let mut said = "é".repeat(LONG);
            let mut text = marked(&said);
            let more = Text::new(more);
            let before = made();
            for turn in 0..if cfg!(miri) { 3 } else { 300 } {
                // By both ways, and with a look at its end or its middle in between.
                assert!(match turn % 3 {
                    0 => Text::push(&mut text, [Some(Part::Text(&more))].into_iter()),
                    _ => Text::push_text(&mut text, &more),
                });
                said.push_str(&more);
                assert_eq!(&*text, said.as_str());
                assert_eq!(Text::count(&text), 2);
                let want = places(&said);
                assert_eq!(characters(&text), want.len() - 1);
                for i in [want.len() - 1, want.len() - 2, turn, want.len() / 2] {
                    assert_eq!(byte_of(&text, i), want.get(i).copied(), "{turn}: {i}");
                }
            }
            assert_eq!(made(), before);
            // Somebody else holds it too, and then only that one and the owner do.
            for _ in 0..2 {
                let other = text.clone();
                assert!(!Text::push_text(&mut text, &more));
                assert_eq!((&*text, &*other), (said.as_str(), said.as_str()));
                let_all_go();
            }
            assert!(Text::push_text(&mut text, &more));
        }
    }

    /// As many texts as can have marks, and one of them grows: the others keep theirs.
    #[test]
    fn a_text_that_grows_takes_no_other_ones_place() {
        let_all_go();
        let said: Vec<String> = (0..TEXTS).map(|i| "é".repeat(LONG + i)).collect();
        let mut texts: Vec<Text> = said.iter().map(|s| marked(s)).collect();
        let before = made();
        for turn in 0..3 * TEXTS {
            assert!(Text::push_text(&mut texts[1], &Text::new("ü")));
            assert_eq!(characters(&texts[1]), LONG + 2 + turn);
            assert!(texts.iter().all(has), "{turn}");
        }
        assert_eq!(made(), before);
    }

    /// What can't be put behind a text leaves it, and its marks, as they were.
    #[test]
    fn a_text_that_does_not_grow_after_all_keeps_its_marks() {
        let said = "ab€".repeat(LONG);
        let mut text = marked(&said);
        let parts = [Some(Part::Int(1)), None];
        assert!(!Text::push(&mut text, parts.into_iter()));
        assert_eq!(
            (&*text, has(&text), Text::count(&text)),
            (said.as_str(), true, 2)
        );
        assert_eq!(byte_of(&text, 3 * LONG - 1), Some(said.len() - 3));
    }

    /// A part that was written for the text says itself whether it's one byte a character:
    /// what was known of the text before is known of all of it only then.
    #[test]
    fn a_written_part_is_read_for_what_is_known_of_the_whole() {
        for start in ["", "ab", &"xyz".repeat(LONG)] {
            for (more, one_byte) in [("1.5", true), ("[1, 2]", true), ("[\"é\"]", false)] {
                let mut text = Text::new(start);
                assert!(Text::is_one_byte(&text));
                assert!(Text::is_known_one_byte(&text));
                assert!(Text::push(
                    &mut text,
                    [Some(Part::Written(more))].into_iter()
                ));
                let said = format!("{start}{more}");
                assert_eq!(&*text, said.as_str());
                assert_eq!(Text::is_known_one_byte(&text), one_byte);
                assert_eq!(Text::is_one_byte(&text), one_byte);
                assert_eq!(characters(&text), said.chars().count());
            }
        }
    }

    /// As many characters as a block can have, and none.
    #[test]
    fn a_block_is_counted_in_a_byte() {
        assert_eq!(beginning_in(&[b'x'; EACH]), EACH);
        assert_eq!(beginning_in(&[0x80; EACH]), 0);
        assert_eq!(beginning_in(&[0xbf; EACH]), 0);
        for s in samples() {
            let blocks = s.as_bytes().chunks(EACH);
            let sum: usize = blocks.map(beginning_in).sum();
            assert_eq!(sum, s.chars().count());
        }
    }
}
