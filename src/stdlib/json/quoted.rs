// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! A text in quotes, as JSON has it.
//!
//! Most texts in JSON are keys and short words, and in nearly all of them there is nothing
//! to write another way. So a short one is asked for that in two words of eight bytes,
//! which overlap, and written in the same two. A longer one is copied sixteen bytes at a time and
//! looked at after that. Where one of them has to be written another way, the text goes on from
//! there, over what was copied too much.

use super::out::Out;
use super::reader::chunk::{self, Chunk};

/// So many bytes two words have.
const SHORT: usize = 16;

/// So many bytes a short text is written with: more than sixteen of them and two quotes.
pub(super) const ROOM: usize = 24;

/// Write `text` behind `out`, in quotes: byte for byte what `serde_json` writes. A quote, a
/// backslash and what comes before the blank are written another way, and nothing else.
#[inline]
pub(super) fn quoted(out: &mut Out, text: &str) {
    match short(out.room(), text.as_bytes()) {
        Some(many) => out.wrote(many),
        None => long(out, text.as_bytes()),
    }
}

/// `bytes` in quotes, at the beginning of `to`: so many bytes they take. `None`, with nothing that
/// counts in `to`, for more than sixteen and where one of them has to be written another way.
#[inline]
pub(super) fn short(to: &mut [u8; ROOM], bytes: &[u8]) -> Option<usize> {
    let len = bytes.len();
    // The two quotes around the text are there already then.
    *to = [b'"'; ROOM];
    let fits = match (bytes.first_chunk::<8>(), bytes.last_chunk::<8>()) {
        _ if len > SHORT => false,
        (Some(first), Some(last)) => {
            let (first, last) = (u64::from_le_bytes(*first), u64::from_le_bytes(*last));
            specials(first) | specials(last) == 0
                && put(to, 1, first.to_le_bytes())
                && put(to, len - 7, last.to_le_bytes())
        }
        _ => match (bytes.first_chunk::<4>(), bytes.last_chunk::<4>()) {
            (Some(first), Some(last)) => {
                let (a, b) = (u32::from_le_bytes(*first), u32::from_le_bytes(*last));
                specials(u64::from(a) | u64::from(b) << 32) == 0
                    && put(to, 1, *first)
                    && put(to, len - 3, *last)
            }
            _ => {
                let mut each = bytes.iter().zip(1..);
                each.all(|(b, at)| !is_special(*b) && put(to, at, [*b]))
            }
        },
    };
    fits.then_some(len + 2)
}

/// `bytes` at the place `at`, if there is room.
#[inline]
fn put<const N: usize>(to: &mut [u8], at: usize, bytes: [u8; N]) -> bool {
    let to = to.get_mut(at..).and_then(|to| to.first_chunk_mut());
    to.map(|to| *to = bytes).is_some()
}

/// Whether this byte has to be written another way.
#[inline]
fn is_special(b: u8) -> bool {
    b < b' ' || b == b'"' || b == b'\\'
}

/// Not zero if one of these eight bytes is special ([`is_special`]).
///
/// A byte less than `n` has its highest bit set once `n` is taken from it and it had none
/// before. For the quote and the backslash that's asked of what differs from them, which is
/// less than one where nothing does. A byte that is found so can make the one above it look
/// special as well, never the other way round.
#[inline]
fn specials(word: u64) -> u64 {
    const EACH: u64 = u64::MAX / 0xff;
    let less = |word: u64, n: u8| word.wrapping_sub(EACH * u64::from(n)) & !word;
    let is = |b: u8| less(word ^ (EACH * u64::from(b)), 1);
    (less(word, b' ') | is(b'"') | is(b'\\')) & (EACH * 0x80)
}

/// [`quoted`] for a text of any length.
#[inline(never)]
fn long(out: &mut Out, bytes: &[u8]) {
    out.push(b'"');
    let mut rest = bytes;
    while let Some((chunk, behind)) = rest.split_first_chunk() {
        rest = match up_to_a_special(out, chunk) {
            None => behind,
            Some(at) => rest.get(at + 1..).unwrap_or_default(),
        };
    }
    // Fewer than sixteen are left. Behind them come zeros, which are special too: that's the end.
    while !rest.is_empty() {
        let mut chunk = [0; chunk::SIZE];
        match bytes.last_chunk::<{ chunk::SIZE }>() {
            Some(last) => {
                let gone = 8 * (chunk::SIZE - rest.len());
                chunk = (u128::from_le_bytes(*last) >> gone).to_le_bytes();
            }
            None => chunk[..rest.len()].copy_from_slice(rest),
        }
        let end = |at: &usize| *at < rest.len();
        *out.room() = chunk;
        match chunk::odd(&chunk).filter(end) {
            None => {
                out.wrote(rest.len());
                break;
            }
            Some(at) => {
                out.wrote(at);
                another_way(out, chunk[at]);
                rest = rest.get(at + 1..).unwrap_or_default();
            }
        }
    }
    out.push(b'"');
}

/// The bytes of `chunk` are written, up to the first one that is special, and that one another
/// way: its place is given back.
#[inline(always)]
fn up_to_a_special(out: &mut Out, chunk: &Chunk) -> Option<usize> {
    *out.room() = *chunk;
    let special = chunk::odd(chunk);
    out.wrote(special.unwrap_or(chunk::SIZE));
    if let Some(at) = special {
        another_way(out, chunk[at]);
    }
    special
}

/// A byte that JSON has no other way of its own for is written by its number.
fn another_way(out: &mut Out, special: u8) {
    let short = match special {
        b'"' | b'\\' => special,
        0x08 => b'b',
        0x0c => b'f',
        b'\n' => b'n',
        b'\r' => b'r',
        b'\t' => b't',
        _ => {
            let digit = |n: u8| char::from_digit(u32::from(n), 16).map_or(b'0', |d| d as u8);
            let (high, low) = (digit(special >> 4), digit(special & 15));
            *out.room() = [b'\\', b'u', b'0', b'0', high, low];
            out.wrote(6);
            return;
        }
    };
    *out.room() = [b'\\', short];
    out.wrote(2);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn holds(text: &str) {
        for before in ["", "[1,", "{\"a\":\"b\","] {
            let mut out = before.as_bytes().to_vec();
            quoted(&mut Out::behind(&mut out), text);
            let want = before.to_string() + &serde_json::to_string(text).expect("a text");
            assert_eq!(String::from_utf8(out).expect("whole characters"), want);
        }
    }

    #[test]
    fn every_byte_at_every_place_is_written_as_serde_json_writes_it() {
        for len in 0..=50 {
            holds(&"x".repeat(len));
            for at in 0..len {
                for b in 0..128_u8 {
                    let mut text = "y".repeat(len).into_bytes();
                    text[at] = b;
                    holds(std::str::from_utf8(&text).expect("one byte each"));
                }
            }
        }
    }

    #[test]
    fn so_are_characters_of_several_bytes_and_special_ones_side_by_side() {
        let some = [
            "\u{80}", "é", "ÿ", "€", "\u{ffff}", "😀", "\u{7f}", "\"", "\\", "\n", "\u{1f}", "a",
        ];
        for (n, a) in some.iter().enumerate() {
            for b in &some[n..] {
                for len in 0..=20 {
                    holds(&(a.to_string() + &b.repeat(len)));
                    holds(&("k".repeat(len) + a + b));
                    holds(&(a.to_string() + &"k".repeat(len) + b));
                }
            }
        }
    }

    #[test]
    fn a_word_is_special_exactly_where_a_byte_of_it_is() {
        for other in [0x20, 0x21, 0x23, 0x5b, 0x5d, 0x7f, 0x80, 0xff] {
            for at in 0..8 {
                for b in 0..=255 {
                    let mut bytes = [other; 8];
                    bytes[at] = b;
                    let found = specials(u64::from_le_bytes(bytes)) != 0;
                    assert_eq!(found, is_special(b), "{b} at {at} among {other}");
                }
            }
        }
    }
}
