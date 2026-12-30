// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! A text in quotes, as JSON has it.
//!
//! Most texts in JSON are keys and short words, and in nearly all of them there is nothing
//! to write another way. So a short one is asked for that in two words of eight bytes,
//! which overlap, and written in the same two. A longer one is asked eight bytes at a
//! time, and copied in one piece up to the next byte that has to be written another way.

/// So many bytes two words have.
const SHORT: usize = 16;

/// Write `text` behind `out`, in quotes: byte for byte what `serde_json` writes. A quote, a
/// backslash and what comes before the blank are written another way, and nothing else.
#[inline]
pub(super) fn quoted(out: &mut Vec<u8>, text: &str) {
    let bytes = text.as_bytes();
    if bytes.len() > SHORT || !short(out, bytes) {
        long(out, bytes);
    }
}

/// [`quoted`] for up to sixteen bytes. `false`, with nothing written, where one of them
/// has to be written another way.
#[inline]
fn short(out: &mut Vec<u8>, bytes: &[u8]) -> bool {
    let len = bytes.len();
    let at = out.len();
    let fits = match (bytes.first_chunk::<8>(), bytes.last_chunk::<8>()) {
        (Some(first), Some(last)) => {
            let (first, last) = (u64::from_le_bytes(*first), u64::from_le_bytes(*last));
            if specials(first) | specials(last) != 0 {
                return false;
            }
            let to = room(out);
            put(to, 1, first.to_le_bytes()) && put(to, len - 7, last.to_le_bytes())
        }
        _ => match (bytes.first_chunk::<4>(), bytes.last_chunk::<4>()) {
            (Some(first), Some(last)) => {
                let (a, b) = (u32::from_le_bytes(*first), u32::from_le_bytes(*last));
                if specials(u64::from(a) | u64::from(b) << 32) != 0 {
                    return false;
                }
                let to = room(out);
                put(to, 1, *first) && put(to, len - 3, *last)
            }
            _ => {
                if bytes.iter().any(|b| is_special(*b)) {
                    return false;
                }
                let to = room(out);
                let each = bytes.iter().zip(1..);
                each.fold(true, |_, (b, at)| put(to, at, [*b]))
            }
        },
    };
    debug_assert!(fits, "{len} bytes have room");
    out.truncate(at + len + 2);
    true
}

/// So much room a short text is given: more than sixteen bytes and two quotes.
const ROOM: usize = 24;

/// Room behind `out`, full of quotes. So the two around the text are there already.
#[inline]
fn room(out: &mut Vec<u8>) -> &mut [u8] {
    let at = out.len();
    out.extend_from_slice(&[b'"'; ROOM]);
    out.get_mut(at..).unwrap_or_default()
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
fn long(out: &mut Vec<u8>, bytes: &[u8]) {
    out.reserve(bytes.len() + 2);
    out.push(b'"');
    let mut rest = bytes;
    loop {
        let (plain, behind) = rest.split_at(plain(rest));
        out.extend_from_slice(plain);
        let Some((special, behind)) = behind.split_first() else {
            break;
        };
        another_way(out, *special);
        rest = behind;
    }
    out.push(b'"');
}

/// How many bytes stand before the first one that is special, or before the end.
fn plain(bytes: &[u8]) -> usize {
    let mut at = 0;
    for word in bytes.chunks_exact(8) {
        let word = word
            .first_chunk()
            .map_or(0, |word| u64::from_le_bytes(*word));
        let found = specials(word);
        if found != 0 {
            // The lowest of them is the first byte's, and that one is special.
            return at + found.trailing_zeros() as usize / 8;
        }
        at += 8;
    }
    let mut rest = bytes.iter().skip(at);
    at + rest
        .position(|b| is_special(*b))
        .unwrap_or(bytes.len() - at)
}

/// A byte that JSON has no other way of its own for is written by its number.
fn another_way(out: &mut Vec<u8>, special: u8) {
    let short = match special {
        b'"' | b'\\' => special,
        0x08 => b'b',
        0x0c => b'f',
        b'\n' => b'n',
        b'\r' => b'r',
        b'\t' => b't',
        _ => {
            let digit = |n: u8| char::from_digit(u32::from(n), 16).map_or(b'0', |d| d as u8);
            out.extend_from_slice(b"\\u00");
            out.extend_from_slice(&[digit(special >> 4), digit(special & 15)]);
            return;
        }
    };
    out.extend_from_slice(&[b'\\', short]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn holds(text: &str) {
        for before in ["", "[1,", "{\"a\":\"b\","] {
            let mut out = before.as_bytes().to_vec();
            quoted(&mut out, text);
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
