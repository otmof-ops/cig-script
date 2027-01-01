// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! What the methods of a text have in common: how one text is looked for in
//! another, and how what they find becomes a value.
//!
//! - **A search looks at many bytes at once.** The library's own makes a plan for
//!   what it looks for first, and that takes longer than most texts are.
//! - **What is all of a text is that text**, and nothing is copied. That's the usual
//!   case: a name with nothing in it to escape, a line with nothing to trim, a word
//!   that is in small letters already.
//! - **One character of one byte** is the one that the thread keeps of it, which
//!   `s[i]` gives too.
//! - Any other part is a text of its own. It's known to be one byte a character where
//!   the whole is, so nobody reads it for that again.

use crate::diagnostics::Diagnostic;
use crate::syntax::span::Span;
use crate::value::{char_str, part_of, Text, Value};
use memchr::{memchr, memchr_iter, memmem};

/// In a text of no more bytes, one that's longer than a byte is looked for by its
/// first byte. In a longer one the plan for a search pays.
const NEAR: usize = 256;

/// In a text of no more bytes, one byte is looked for eight at a time. To begin with more of
/// them at once takes longer than that.
const SHORT: usize = 64;

/// So many places are kept when a text is to be put together anew. Most have one or two.
const KEPT: usize = 16;

/// Where `what` begins in `text`, the first time. `what` isn't empty.
#[inline]
pub(super) fn first(text: &[u8], what: &[u8]) -> Option<usize> {
    let (&begins, rest) = what.split_first()?;
    if rest.is_empty() {
        return memchr(begins, text);
    }
    if text.len() > NEAR {
        return memmem::find(text, what);
    }
    let starts = text.get(..=text.len().checked_sub(what.len())?)?;
    memchr_iter(begins, starts).find(|&at| text.get(at + 1..at + what.len()) == Some(rest))
}

/// `see` for every place of the byte `one` in `text`, first to last, as long as it says yes.
#[inline]
fn each_one(text: &[u8], one: u8, mut see: impl FnMut(usize) -> bool) {
    const ONES: u64 = u64::MAX / 255;
    const UPPER: u64 = ONES << 7;
    if text.len() > SHORT {
        memchr_iter(one, text).all(see);
        return;
    }
    let mut words = text.chunks_exact(8);
    for (n, word) in words.by_ref().enumerate() {
        let Ok(word) = <[u8; 8]>::try_from(word) else {
            break;
        };
        // The byte that is the one is zero here, and gets no upper bit from either.
        let odd = u64::from_le_bytes(word) ^ (ONES * u64::from(one));
        let mut hits = !(((odd & !UPPER) + !UPPER) | odd) & UPPER;
        while hits != 0 {
            if !see(8 * n + hits.trailing_zeros() as usize / 8) {
                return;
            }
            hits &= hits - 1;
        }
    }
    let left = words.remainder();
    let from = text.len() - left.len();
    let mut its = left.iter().enumerate().filter(|(_, byte)| **byte == one);
    its.all(|(at, _)| see(from + at));
}

/// `see` for every place where `what` begins in `text`, first to last, as long as it says yes.
/// None of them lies in the one before. `what` isn't empty.
#[inline]
fn each(text: &[u8], what: &[u8], mut see: impl FnMut(usize) -> bool) {
    if let [one] = what {
        return each_one(text, *one, see);
    }
    if text.len() > NEAR {
        memmem::find_iter(text, what).all(see);
        return;
    }
    let mut from = 0;
    while let Some(at) = text.get(from..).and_then(|rest| first(rest, what)) {
        if !see(from + at) {
            return;
        }
        from += at + what.len();
    }
}

/// How often `what`, which isn't empty, comes in `text`.
pub(super) fn count(text: &str, what: &str) -> usize {
    if let [one] = what.as_bytes() {
        return memchr_iter(*one, text.as_bytes()).count();
    }
    let mut many = 0;
    each(text.as_bytes(), what.as_bytes(), |_| {
        many += 1;
        true
    });
    many
}

/// The bytes `from..to` of `text`, which begin and end between two characters.
#[inline]
pub(super) fn piece(text: &Text, from: usize, to: usize) -> Value {
    if to - from == text.len() {
        return Value::Str(Text::clone(text));
    }
    match text.as_bytes().get(from..to) {
        Some(&[one]) => char_str(char::from(one)),
        _ => Value::Str(Text::part(text, from, to)),
    }
}

/// `part`, which is a slice of `text`, as a value.
#[inline]
pub(super) fn within(text: &Text, part: &str) -> Value {
    let from = part.as_ptr() as usize - text.as_ptr() as usize;
    piece(text, from, from + part.len())
}

/// What lies between the places where `by`, which isn't empty, comes in `text`.
pub(super) fn split(text: &Text, by: &str, s: Span) -> Result<Value, Diagnostic> {
    let many = count(text, by) + 1;
    crate::value::check_list(many, "split", s)?;
    Ok(Value::list_with(many, |to| {
        let mut from = 0;
        each(text.as_bytes(), by.as_bytes(), |at| {
            to.push(piece(text, from, at));
            from = at + by.len();
            true
        });
        to.push(piece(text, from, text.len()));
    }))
}

/// The lines of `text`, without what ends them, as `str::lines` has them. `name` is who asks.
pub(super) fn lines(text: &Text, name: &str, s: Span) -> Result<Value, Diagnostic> {
    let bytes = text.as_bytes();
    let is_open = !matches!(bytes.last(), None | Some(b'\n'));
    let many = memchr_iter(b'\n', bytes).count() + usize::from(is_open);
    crate::value::check_list(many, name, s)?;
    Ok(Value::list_with(many, |to| {
        let mut from = 0;
        for at in memchr_iter(b'\n', bytes) {
            // One that ends in `\r\n` has neither.
            let end = match bytes.get(from..at) {
                Some([.., b'\r']) => at - 1,
                _ => at,
            };
            to.push(piece(text, from, end));
            from = at + 1;
        }
        if is_open {
            to.push(piece(text, from, bytes.len()));
        }
    }))
}

/// `text` with `with` in each place of `what`, which isn't empty.
///
/// The places say how long that is, so it's written once, where it stays. Where there are more
/// of them than are kept nobody looks for the rest: it's written into the thread's buffer first,
/// and a text with thousands of them is looked through once. But for one that could get longer
/// than any may without a question ([`crate::value::check_room`]): its places are counted first.
pub(super) fn replace(text: &Text, what: &str, with: &Text, s: Span) -> Result<Value, Diagnostic> {
    let most = (text.len() / what.len()) as u128 * with.len() as u128 + text.len() as u128;
    if with.len() > what.len() && most > crate::value::max_alloc() as u128 {
        let mut many = 0u128;
        each(text.as_bytes(), what.as_bytes(), |_| {
            many += 1;
            true
        });
        let whole = text.len() as u128 + many * (with.len() - what.len()) as u128;
        crate::value::check_room(whole, "replace", s)?;
    }
    let (mut places, mut many) = ([0; KEPT], 0);
    each(text.as_bytes(), what.as_bytes(), |at| {
        if let Some(place) = places.get_mut(many) {
            *place = at;
        }
        many += 1;
        many <= KEPT
    });
    if many == 0 {
        return Ok(Value::Str(Text::clone(text)));
    }
    if let Some(places) = places.get(..many) {
        let made = Text::with_instead(text, places, what.len(), with);
        return Ok(Value::Str(made));
    }
    Ok(crate::value::build_str(|out| {
        let mut from = 0;
        each(text.as_bytes(), what.as_bytes(), |at| {
            out.push_str(&text[from..at]);
            out.push_str(with);
            from = at + what.len();
            true
        });
        out.push_str(&text[from..]);
    }))
}

/// `items` one after another as they are shown, with `sep` between them. `None` where there is
/// no memory for that.
pub(super) fn joined(items: &[Value], sep: &Text) -> Option<Value> {
    // Texts and whole numbers say how long they are, and each is written once, where it stays.
    if let Some(text) = Text::with_between(items.iter().map(|v| part_of(Some(v))), sep) {
        return Some(Value::Str(text));
    }
    if items.iter().all(|v| part_of(Some(v)).is_some()) {
        // All of them say it, and it's too long.
        return None;
    }
    // How long it may get before somebody asks for memory.
    let mut most = crate::value::max_alloc();
    let made = crate::value::try_build_str(|out| {
        for (n, v) in items.iter().enumerate() {
            let its = if let Value::Str(text) = v {
                text.len()
            } else {
                0
            };
            let len = out.len() + sep.len() + its;
            if len > most {
                most = crate::value::may_go_on(len, None).ok_or(())?;
            }
            if n > 0 {
                out.push_str(sep);
            }
            if !v.write_display(out) {
                return Err(());
            }
        }
        let is_there = crate::value::has_room(out.len() as u128);
        is_there.then_some(()).ok_or(())
    });
    made.ok()
}

/// `text` in small letters.
pub(super) fn lower(text: &Text) -> Value {
    if !Text::is_one_byte(text) {
        return Value::str(text.to_lowercase());
    }
    if !has(text, u8::is_ascii_uppercase) {
        return Value::Str(Text::clone(text));
    }
    crate::value::build_str(|out| {
        out.push_str(text);
        out.make_ascii_lowercase();
    })
}

/// `text` in capitals.
pub(super) fn upper(text: &Text) -> Value {
    if !Text::is_one_byte(text) {
        return Value::str(text.to_uppercase());
    }
    if !has(text, u8::is_ascii_lowercase) {
        return Value::Str(Text::clone(text));
    }
    crate::value::build_str(|out| {
        out.push_str(text);
        out.make_ascii_uppercase();
    })
}

/// Whether `is` holds for a byte of `text`. All are asked: sixteen at once are
/// asked sooner than one after another until it's yes.
#[inline]
fn has(text: &str, is: impl Fn(&u8) -> bool) -> bool {
    text.as_bytes().iter().fold(false, |has, b| has | is(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [`replace`] where there is memory for it.
    fn replaced(text: &Text, what: &str, with: &str) -> Value {
        made(replace(text, what, &Text::new(with), Span::default()))
    }

    fn made(it: Result<Value, Diagnostic>) -> Value {
        it.unwrap_or_else(|e| panic!("{}", e.message))
    }

    /// [`super::split`] where there is memory for it.
    fn split(text: &Text, by: &str) -> Value {
        made(super::split(text, by, Span::default()))
    }

    /// [`super::lines`] where there is memory for it.
    fn lines(text: &Text) -> Value {
        made(super::lines(text, "lines", Span::default()))
    }

    #[test]
    fn a_texts_lines_are_those_of_a_str() {
        let mut x = 11_u64;
        let mut below = |limit: u64| {
            x = x * 16_807 % 2_147_483_647;
            x % limit
        };
        let of = ["\n", "\r", "\r\n", "a", "é", "a longer piece of a line", ""];
        for _ in 0..5_000 {
            let says: String = (0..below(9)).map(|_| of[below(7) as usize]).collect();
            let Value::List(got) = lines(&Text::new(&says)) else {
                panic!("a list")
            };
            let got: Vec<String> = got.borrow().iter().map(Value::display).collect();
            assert_eq!(got, says.lines().collect::<Vec<_>>(), "{says:?}");
        }
    }

    #[test]
    fn a_text_is_replaced_in_as_a_str_is() {
        let mut x = 11_u64;
        let mut below = |limit: u64| {
            x = x * 16_807 % 2_147_483_647;
            x % limit
        };
        let of = [
            "a",
            "b",
            "&",
            "é",
            "\u{a6}",
            "語",
            "\0",
            "ab",
            "a longer piece",
            "",
        ];
        let (mut found, mut most) = (0, 0);
        for n in 0..20_000 {
            // Short ones mostly, and some that have more places than are kept.
            let long = if n % 10 == 0 { 120 } else { 14 };
            let says: String = (0..below(long)).map(|_| of[below(10) as usize]).collect();
            let what = of[below(9) as usize];
            let with = of[below(10) as usize].repeat(below(3) as usize);
            let (text, with) = (Text::new(&says), Text::new(&with));
            if below(2) == 0 {
                let _ = (Text::is_one_byte(&text), Text::is_one_byte(&with));
            }
            let Ok(Value::Str(got)) = replace(&text, what, &with, Span::default()) else {
                panic!("a text")
            };
            assert_eq!(&*got, says.replace(what, &with), "{says:?}, {what:?}");
            // What it says of itself has to be so.
            assert!(!Text::is_known_one_byte(&got) || got.is_ascii(), "{got:?}");
            let many = says.matches(what).count();
            (found, most) = (found + usize::from(many > 0), most.max(many));
            // What nothing is found in is the same text, and nobody has to read a new one
            // where both were read.
            assert_eq!(Text::ptr_eq(&got, &text), many == 0, "{says:?}, {what:?}");
            if many > 0 && Text::is_known_one_byte(&text) && Text::is_known_one_byte(&with) {
                assert!(Text::is_known_one_byte(&got), "{says:?}, {what:?}");
            }
        }
        assert!(found > 5_000 && most > KEPT, "{found}, {most}");
    }

    #[test]
    fn a_byte_is_found_in_each_of_its_places() {
        for len in (0..=40).chain(SHORT - 1..=SHORT + 9) {
            for one in [0, 1, b'&', 127, 128, 255] {
                for every in 1..=9 {
                    let other = [
                        one ^ 1,
                        one ^ 0x80,
                        one.wrapping_sub(1),
                        one.wrapping_add(1),
                    ];
                    let byte = |at: usize| match at % every {
                        0 => one,
                        _ => other[at % 4],
                    };
                    let text: Vec<u8> = (0..len).map(byte).collect();
                    let mut got = Vec::new();
                    each_one(&text, one, |at| {
                        got.push(at);
                        true
                    });
                    let want: Vec<usize> = (0..len).step_by(every).collect();
                    assert_eq!(got, want, "{one} in {text:?}");
                }
            }
        }
    }

    /// Whoever looks for places has as many as it wants. A `replace` in a text with thousands of
    /// them looks for the first few, and then does it another way.
    #[test]
    fn nobody_is_shown_a_place_after_a_no() {
        for (what, long) in [("a", 5), ("a", 50), ("ab", 9), ("ab", 300)] {
            let text = "ab-".repeat(long);
            for most in 1..=long + 1 {
                let mut got = Vec::new();
                each(text.as_bytes(), what.as_bytes(), |at| {
                    got.push(at);
                    got.len() < most
                });
                let want: Vec<usize> = (0..long.min(most)).map(|n| 3 * n).collect();
                assert_eq!(got, want, "{most} of {what:?} in {long}");
            }
        }
    }

    #[test]
    fn a_list_is_joined_as_each_item_is_shown() {
        let int = Value::Int;
        let list = |of: &[i64]| Value::list(of.iter().copied().map(int).collect());
        let known = [
            Value::str("plain"),
            Value::str(""),
            Value::str("\u{e9}t\u{e9} \u{1F6AC}"),
            Value::str("x".repeat(300)),
            int(0),
            int(-7),
            int(i64::MIN),
            int(i64::MAX),
            Value::bool(true),
            Value::bool(false),
            Value::Null,
        ];
        // How long these are is known when they are written.
        let others = [
            Value::float(1.5),
            Value::float(-0.0),
            list(&[1, 2]),
            list(&[]),
        ];
        let all: Vec<Value> = known.iter().chain(&others).cloned().collect();
        let mut seed = 11_u64;
        let mut random = |limit: usize| {
            seed = seed * 16_807 % 2_147_483_647;
            seed as usize % limit
        };
        for round in 0..2_000 {
            let of = if round % 2 == 0 { &known[..] } else { &all[..] };
            let items: Vec<Value> = (0..random(9))
                .map(|_| of[random(of.len())].clone())
                .collect();
            let sep = ["", ",", ", ", "\u{20ac}", "a longer one between them"][random(5)];
            let shown: Vec<String> = items.iter().map(Value::display).collect();
            let want = shown.join(sep);
            let Some(Value::Str(got)) = joined(&items, &Text::new(sep)) else {
                panic!("a text")
            };
            assert_eq!(&*got, want);
            assert_eq!(Text::is_one_byte(&got), want.is_ascii(), "{want}");
        }
    }

    /// Texts and what to look for in them, all lengths around the edges of a search:
    /// a byte, a block of sixteen or thirty-two, [`NEAR`].
    fn cases() -> Vec<(String, String)> {
        let alphabets = [
            "ab",
            "a",
            "abc ,\"",
            "aé€",
            "x\u{1F6AC}y",
            // Capitals, and what lies beside them and beside the small letters.
            "aZz[@A`{",
            "ÄbÇß",
        ];
        let mut seed = 7_u64;
        let mut random = |limit: usize| {
            seed = seed * 16_807 % 2_147_483_647;
            seed as usize % limit
        };
        let mut made = |chars: &[char], many: usize| -> String {
            (0..many).map(|_| chars[random(chars.len())]).collect()
        };
        let mut all = Vec::new();
        for alphabet in alphabets {
            let chars: Vec<char> = alphabet.chars().collect();
            for many in [
                0, 1, 2, 3, 7, 15, 16, 17, 31, 33, 64, 85, 86, 128, 255, 256, 257, 600,
            ] {
                for what in [1, 2, 3, 5, 17] {
                    all.push((made(&chars, many), made(&chars, what)));
                }
            }
        }
        all
    }

    fn texts(v: &Value) -> Vec<String> {
        match v {
            Value::List(items) => items.borrow().iter().map(Value::display).collect(),
            _ => panic!("no list"),
        }
    }

    #[test]
    fn what_is_found_is_what_the_library_finds() {
        for (text, what) in cases() {
            let it = Text::new(&text);
            let (t, w) = (text.as_bytes(), what.as_bytes());
            assert_eq!(first(t, w), text.find(&*what), "{what:?} in {text:?}");
            assert_eq!(count(&text, &what), text.matches(&*what).count());
            assert_eq!(
                texts(&split(&it, &what)),
                text.split(&*what).collect::<Vec<_>>()
            );
            for with in ["", "-", "éé", &what] {
                assert_eq!(
                    replaced(&it, &what, with).display(),
                    text.replace(&*what, with)
                );
            }
            assert_eq!(lower(&it).display(), text.to_lowercase());
            assert_eq!(upper(&it).display(), text.to_uppercase());
        }
    }

    #[test]
    fn what_is_all_of_a_text_is_the_text_itself() {
        let same = |a: &Text, b: &Value| matches!(b, Value::Str(b) if Text::ptr_eq(a, b));
        let small = Text::new("small letters");
        assert!(same(&small, &lower(&small)));
        assert!(!same(&small, &upper(&small)));
        assert!(same(&small, &replaced(&small, "&", "&amp;")));
        assert!(same(&small, &within(&small, small.trim())));
        let one = Text::new("x");
        assert!(same(&one, &piece(&one, 0, 1)));
        let list = split(&small, ",");
        assert!(matches!(&list, Value::List(l) if same(&small, &l.borrow()[0])));
    }

    #[test]
    fn a_part_is_known_to_be_one_byte_a_character_where_the_whole_is() {
        let known = |v: &Value| matches!(v, Value::Str(t) if Text::is_known_one_byte(t));
        let line = Text::new("one,two,three");
        assert!(Text::is_one_byte(&line));
        assert!(texts(&split(&line, ",")).len() == 3);
        assert!(known(&piece(&line, 4, 7)));
        let other = Text::new("één,twee");
        assert!(!Text::is_one_byte(&other));
        assert!(!known(&piece(&other, 0, 5)));
    }
}
