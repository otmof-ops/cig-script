// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! A text in quotes, as JSON has it.
//!
//! Most texts in JSON are keys, short words, dates and addresses, and in nearly all of them there
//! is nothing to write another way. So a text of up to 32 bytes is taken as its first half and its
//! last one, which overlap: they are written, and asked for such bytes all at once ([`short`]). A
//! longer one goes sixteen bytes at a time ([`long`]).
//!
//! **Sixteen bytes with one that is written another way go byte by byte,** and for each its way is
//! looked up ([`WAYS`]). So nothing hangs on where in the text such bytes lie, which no processor
//! can guess.

use super::out::Out;
use super::reader::chunk;

/// So many bytes two chunks have: a text of so many is a short one.
const SHORT: usize = 2 * chunk::SIZE;

/// So many bytes a short text is written with: two more for its quotes, up to a whole word.
pub(super) const ROOM: usize = 40;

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
/// counts in `to`, for more than [`SHORT`] and where one of them has to be written another way.
#[inline(always)]
pub(super) fn short(to: &mut [u8; ROOM], bytes: &[u8]) -> Option<usize> {
    let len = bytes.len();
    if len > SHORT {
        return None;
    }
    // The first bytes and the last ones, which overlap: all are asked, and all are written.
    let is_plain = if let Some((first, last)) = ends::<{ chunk::SIZE }>(bytes) {
        put(to, 1, first);
        put(to, len - (chunk::SIZE - 1), last);
        chunk::odd(&first).is_none() && chunk::odd(&last).is_none()
    } else if let Some((first, last)) = ends::<8>(bytes) {
        put(to, 1, first);
        put(to, len - 7, last);
        chunk::are_plain([u64::from_le_bytes(first), u64::from_le_bytes(last)])
    } else if let Some((first, last)) = ends::<4>(bytes) {
        put(to, 1, first);
        put(to, len - 3, last);
        let (first, last) = (u32::from_le_bytes(first), u32::from_le_bytes(last));
        chunk::are_plain([u64::from(first) | (u64::from(last) << 32); 2])
    } else {
        let mut each = bytes.iter().zip(1..);
        each.all(|(b, at)| {
            put(to, at, [*b]);
            !matches!(b, 0..b' ' | b'"' | b'\\')
        })
    };
    put(to, 0, *b"\"");
    put(to, len + 1, *b"\"");
    is_plain.then_some(len + 2)
}

/// The first `N` bytes and the last ones, if there are so many.
#[inline(always)]
fn ends<const N: usize>(bytes: &[u8]) -> Option<([u8; N], [u8; N])> {
    Some((*bytes.first_chunk()?, *bytes.last_chunk()?))
}

/// `bytes` at the place `at`, if there is room.
#[inline(always)]
fn put<const N: usize>(to: &mut [u8], at: usize, bytes: [u8; N]) {
    if let Some(to) = to.get_mut(at..).and_then(|to| to.first_chunk_mut()) {
        *to = bytes;
    }
}

/// [`quoted`] for a text of any length, for whoever knows that it isn't a [`short`] one.
#[inline(never)]
pub(super) fn long(out: &mut Out, bytes: &[u8]) {
    out.push(b'"');
    let mut rest = bytes;
    while let Some((chunk, behind)) = rest.split_first_chunk::<{ chunk::SIZE }>() {
        if chunk::odd(chunk).is_none() {
            *out.room() = *chunk;
            out.wrote(chunk::SIZE);
        } else {
            one_by_one(out, chunk);
        }
        rest = behind;
    }
    match bytes.last_chunk() {
        // The last sixteen are written as they are. So were those of them that are written already.
        Some(last) if chunk::odd(last).is_none() => {
            out.back(chunk::SIZE - rest.len());
            *out.room() = *last;
            out.wrote(chunk::SIZE);
        }
        _ => one_by_one(out, rest),
    }
    out.push(b'"');
}

/// How each byte is written, in a word: so many of its bytes as the last one says, the first one
/// lowest.
///
/// A byte that JSON has no other way of its own for is written by its number.
static WAYS: [u64; 256] = {
    let mut ways = [0; 256];
    let mut b = 0;
    while b < ways.len() {
        let byte = b as u8;
        let digits = b"0123456789abcdef";
        ways[b] = u64::from_le_bytes(match byte {
            b'"' | b'\\' => [b'\\', byte, 0, 0, 0, 0, 0, 2],
            0x08 => *b"\\b\0\0\0\0\0\x02",
            0x0c => *b"\\f\0\0\0\0\0\x02",
            b'\n' => *b"\\n\0\0\0\0\0\x02",
            b'\r' => *b"\\r\0\0\0\0\0\x02",
            b'\t' => *b"\\t\0\0\0\0\0\x02",
            0..b' ' => [
                b'\\',
                b'u',
                b'0',
                b'0',
                digits[b >> 4],
                digits[b & 15],
                0,
                6,
            ],
            _ => [byte, 0, 0, 0, 0, 0, 0, 1],
        });
        b += 1;
    }
    ways
};

/// No byte takes more than so many.
pub(super) const WIDEST: usize = 6;

/// How many bytes `text` takes in quotes.
pub(super) fn length(text: &str) -> usize {
    let each = text.bytes().map(|b| (WAYS[usize::from(b)] >> 56) as usize);
    2 + each.sum::<usize>()
}

/// So many bytes are written for each byte, however many of them count.
const WAY: usize = 8;

/// A chunk of bytes has no more than so many in JSON.
const LONGEST: usize = chunk::SIZE * WAY;

/// Fewer than a chunk of bytes, or one, each as JSON has it.
///
/// The place where the next one goes comes from the table, and no jump hangs on it.
#[inline(always)]
fn one_by_one(out: &mut Out, bytes: &[u8]) {
    let to: &mut [u8; LONGEST + WAY] = out.room();
    let mut at = 0;
    let mut write = |b: u8| {
        let way = WAYS[usize::from(b)];
        put(to, at % LONGEST, way.to_le_bytes());
        at += (way >> 56) as usize;
    };
    match bytes.first_chunk::<{ chunk::SIZE }>() {
        // From a register, where each one is a shift away.
        Some(chunk) => {
            let word = u128::from_le_bytes(*chunk);
            for half in [word as u64, (word >> 64) as u64] {
                (0..8).for_each(|n| write((half >> (8 * n)) as u8));
            }
        }
        None => bytes.iter().for_each(|b| write(*b)),
    }
    out.wrote(at);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn holds(text: &str) {
        for before in ["", "[1,", "{\"a\":\"b\","] {
            let mut out = before.as_bytes().to_vec();
            quoted(&mut Out::behind(&mut out), text);
            let quoted = serde_json::to_string(text).expect("a text");
            assert_eq!(length(text), quoted.len());
            assert!(quoted.len() <= WIDEST * text.len() + 2);
            let want = before.to_string() + &quoted;
            assert_eq!(String::from_utf8(out).expect("whole characters"), want);
        }
    }

    #[test]
    fn every_byte_at_every_place_is_written_as_serde_json_writes_it() {
        for len in 0..=70 {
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

    /// Every byte beside each other one, wherever a chunk ends between them.
    #[test]
    fn two_special_bytes_are_written_wherever_they_lie() {
        let some: Vec<u8> = (0..b' ').chain(*b"\"\\ a\x7f").collect();
        for a in &some {
            for b in &some {
                for len in [2, 15, 16, 17, 31, 32, 33, 47, 48, 49, 64] {
                    for at in 0..len {
                        let mut text = vec![b'z'; len];
                        text[at] = *a;
                        text[len - 1 - at / 2] = *b;
                        holds(std::str::from_utf8(&text).expect("one byte each"));
                    }
                }
            }
        }
    }
}
