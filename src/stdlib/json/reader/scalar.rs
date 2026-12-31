// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! What is neither a list nor a map: numbers, strings, `true`, `false` and
//! `null`. And the blanks between everything.
//!
//! Each function is told where something begins, `at`, and says where it ends. It
//! gives nothing where the text is no JSON there, and leaves `at` where it was or
//! moves it over blanks: all before it is read then, and what is wrong is behind
//! it.

use super::chunk::{self, Chunk};
use crate::value::{Text, Value};

/// The value that begins at `at`, or behind blanks there.
#[inline(always)]
pub(super) fn scalar(text: &str, at: &mut usize, spare: &mut String) -> Option<Value> {
    let bytes = text.as_bytes();
    let mut first = *bytes.get(*at)?;
    if first <= b' ' {
        *at = blanks(bytes, *at);
        first = *bytes.get(*at)?;
    }
    let from = *at;
    if first == b'"' {
        let to = plain(bytes, from + 1);
        let value = match bytes.get(to)? {
            b'"' => {
                let value = Text::new(text.get(from + 1..to)?);
                *at = to + 1;
                value
            }
            b'\\' => {
                *at = string(text, from, spare)?;
                Text::new(spare)
            }
            _ => return None,
        };
        return Some(Value::Str(value));
    }
    if first.wrapping_sub(b'0') < 10 {
        return number(text, at, false);
    }
    let (word, value): (&[u8], _) = match first {
        b'-' => return number(text, at, true),
        b't' => (b"true", Value::bool(true)),
        b'f' => (b"false", Value::bool(false)),
        b'n' => (b"null", Value::Null),
        _ => return None,
    };
    let to = from + word.len();
    if bytes.get(from..to) != Some(word) {
        return None;
    }
    *at = to;
    Some(value)
}

/// Where the blanks that begin at `at` end. Mostly there are none, or there is one.
#[inline(always)]
pub(super) fn blanks(text: &[u8], at: usize) -> usize {
    match text.get(at) {
        Some(b) if *b > b' ' => at,
        Some(b' ') if text.get(at + 1).is_some_and(|b| *b > b' ') => at + 1,
        _ => more_blanks(text, at),
    }
}

#[inline(never)]
fn more_blanks(text: &[u8], mut at: usize) -> usize {
    while let Some(chunk) = chunk(text, at) {
        if let Some(dark) = chunk::dark(chunk) {
            return at + dark;
        }
        at += chunk::SIZE;
    }
    while let Some(b' ' | b'\n' | b'\t' | b'\r') = text.get(at) {
        at += 1;
    }
    at
}

#[inline(always)]
fn chunk(text: &[u8], at: usize) -> Option<&Chunk> {
    text.get(at..)?.first_chunk()
}

/// The first byte from `at` on that a string can't have as it is: a quote, a backslash, a
/// control character. The text's end where there is none.
#[inline(always)]
pub(super) fn plain(text: &[u8], at: usize) -> usize {
    // Most strings end in here.
    match chunk(text, at).map(chunk::odd) {
        Some(Some(odd)) => at + odd,
        Some(None) => more_plain(text, at + chunk::SIZE),
        None => last_plain(text, at),
    }
}

#[inline(never)]
fn more_plain(text: &[u8], mut at: usize) -> usize {
    while let Some(block) = text.get(at..).and_then(|rest| rest.first_chunk()) {
        if !chunk::is_plain(block) {
            break;
        }
        at += block.len();
    }
    while let Some(chunk) = chunk(text, at) {
        if let Some(odd) = chunk::odd(chunk) {
            return at + odd;
        }
        at += chunk::SIZE;
    }
    last_plain(text, at)
}

/// [`plain`] byte by byte, for the text's end.
#[inline(never)]
fn last_plain(text: &[u8], mut at: usize) -> usize {
    while let Some(&b) = text.get(at) {
        if b < b' ' || b == b'"' || b == b'\\' {
            break;
        }
        at += 1;
    }
    at
}

/// The string that begins with the quote at `at`, put together in `out`, and where it ends: for
/// one that has escapes in it.
///
/// Between two escapes there are mostly few characters, and to call the C library's `memcpy` for
/// them takes longer than to copy them. So sixteen bytes are copied at a time, and those behind
/// the piece go again. Where the sixteenth is in the middle of a character, or behind the text's
/// end, the piece is copied by its length.
#[inline(never)]
pub(super) fn string(text: &str, at: usize, out: &mut String) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut from = at + 1;
    out.clear();
    loop {
        let next = text.get(from..from + chunk::SIZE);
        let next = next.and_then(|next| Some((next, next.as_bytes().first_chunk()?)));
        let to = match next {
            Some((next, chunk)) => {
                let had = out.len();
                out.push_str(next);
                let Some(odd) = chunk::odd(chunk) else {
                    from += chunk::SIZE;
                    continue;
                };
                out.truncate(had + odd);
                from + odd
            }
            None => {
                let to = plain(bytes, from);
                out.push_str(text.get(from..to)?);
                to
            }
        };
        match bytes.get(to)? {
            b'"' => return Some(to + 1),
            b'\\' => {}
            _ => return None,
        }
        from = to + 2;
        out.push(match bytes.get(to + 1)? {
            b'"' => '"',
            b'\\' => '\\',
            b'/' => '/',
            b'b' => '\u{8}',
            b'f' => '\u{c}',
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            b'u' => {
                let mut code = four_digits(bytes, from)?;
                from += 4;
                // The first half of a character past 65,535: the second has to follow.
                if (0xd800..0xdc00).contains(&code) {
                    if bytes.get(from..from + 2) != Some(b"\\u") {
                        return None;
                    }
                    let half = four_digits(bytes, from + 2)?;
                    if !(0xdc00..0xe000).contains(&half) {
                        return None;
                    }
                    code = 0x10000 + ((code - 0xd800) << 10) + (half - 0xdc00);
                    from += 6;
                }
                // A second half by itself is no character.
                char::from_u32(code)?
            }
            _ => return None,
        });
    }
}

fn four_digits(text: &[u8], at: usize) -> Option<u32> {
    let digits = text.get(at..at + 4)?;
    let mut code = 0;
    for digit in digits {
        code = code * 16 + char::from(*digit).to_digit(16)?;
    }
    Some(code)
}

/// The digits that `word` begins with, the first one in its lowest byte: so many bits they take,
/// and the number they make. (Of none it says nothing.)
#[inline(always)]
fn eight(word: u64) -> (u32, u64) {
    // What is a digit is less than ten now. The first byte that isn't has its highest bit set in
    // `others`; nothing is said of those behind it.
    let digits = word ^ 0x3030_3030_3030_3030;
    let others = (digits.wrapping_add(0x7676_7676_7676_7676) | digits) & 0x8080_8080_8080_8080;
    let bits = others.trailing_zeros() & !7;
    // Zeros in front, and then the eight digits by pairs, by fours and all.
    let digits = digits.wrapping_shl(64 - bits);
    let pairs = digits.wrapping_mul(0xa01) >> 8 & 0x00ff_00ff_00ff_00ff;
    let fours = pairs.wrapping_mul(0x64_0001) >> 16 & 0x0000_ffff_0000_ffff;
    (bits, fours.wrapping_mul(0x2710_0000_0001) >> 32)
}

#[inline(always)]
fn word(text: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(*text.get(at..)?.first_chunk()?))
}

/// The number at `at`: whole if it is written so and an int holds it, and else the float that is
/// nearest to it. `is_negative` says that it begins with a sign.
///
/// Most have no more than seven digits, or that many in front of a point. Those are read in a few
/// steps with no loop. What is read of a number is handed on. A digit is looked at again only
/// where there are more than a word has room for, or where the library has to find the float.
#[inline(always)]
fn number(text: &str, at: &mut usize, is_negative: bool) -> Option<Value> {
    let bytes = text.as_bytes();
    let first = *at + usize::from(is_negative);
    let mut front = (0, 0);
    if let Some(word) = word(bytes, first) {
        front = eight(word);
        let (bits, n) = front;
        // A zero in front is a number by itself.
        if bits != 0 && bits != 64 && !(word as u8 == b'0' && bits > 8) {
            let next = (word >> bits) as u8;
            let end = first + (bits / 8) as usize;
            if next == b'.' {
                return fraction(text, at, n, first, end);
            }
            if next | 0x20 == b'e' {
                return whole_and_power(text, at, n, first, end);
            }
            // With a sign a zero is a float: no int is that.
            if !(is_negative && n == 0) {
                *at = end;
                let n = n as i64;
                return Some(Value::Int(if is_negative { -n } else { n }));
            }
        }
    }
    long_number(text, at, front)
}

/// The digits from `at` on, behind those that `n` has, and where they end. More than nineteen
/// have no meaning in `n`.
#[inline(always)]
fn digits(text: &[u8], mut at: usize, mut n: u64) -> (u64, usize) {
    static TENS: [u64; 8] = [1, 10, 100, 1_000, 10_000, 100_000, 1_000_000, 10_000_000];
    while let Some(word) = word(text, at) {
        let (bits, more) = eight(word);
        if bits == 0 {
            return (n, at);
        }
        if bits < 64 {
            let many = (bits / 8) as usize;
            return (n.wrapping_mul(TENS[many & 7]).wrapping_add(more), at + many);
        }
        // All of them are digits: on by a constant, as in [`chunk`].
        n = n.wrapping_mul(100_000_000).wrapping_add(more);
        at += 8;
    }
    while let Some(digit @ b'0'..=b'9') = text.get(at) {
        n = n.wrapping_mul(10).wrapping_add(u64::from(digit - b'0'));
        at += 1;
    }
    (n, at)
}

/// [`number`], if it begins with the whole number `n`, which is `first..point` of the text, and a
/// point.
#[inline(never)]
fn fraction(text: &str, at: &mut usize, n: u64, first: usize, point: usize) -> Option<Value> {
    let bytes = text.as_bytes();
    let (n, end) = digits(bytes, point + 1, n);
    let part = end - point - 1;
    if part == 0 {
        return None;
    }
    if point - first + part > DIGITS || matches!(bytes.get(end), Some(b'e' | b'E')) {
        let digits = Digits {
            n,
            first,
            part,
            end,
        };
        return float(text, at, digits);
    }
    let x = over(n, part);
    let is_negative = *at != first;
    *at = end;
    Some(Value::float(if is_negative { -x } else { x }))
}

/// [`number`], if it begins with the whole number `n`, which is `first..end` of the text, and an
/// `e`.
#[inline(never)]
fn whole_and_power(text: &str, at: &mut usize, n: u64, first: usize, end: usize) -> Option<Value> {
    let digits = Digits {
        n,
        first,
        part: 0,
        end,
    };
    float(text, at, digits)
}

/// [`number`], whatever it is. `front` is what [`eight`] says of its beginning.
#[inline(never)]
fn long_number(text: &str, at: &mut usize, front: (u32, u64)) -> Option<Value> {
    let bytes = text.as_bytes();
    let is_negative = bytes.get(*at) == Some(&b'-');
    let first = *at + usize::from(is_negative);
    let (n, end) = match front {
        (64, n) => digits(bytes, first + 8, n),
        _ => digits(bytes, first, 0),
    };
    let many = end - first;
    if many == 0 || (many > 1 && bytes.get(first) == Some(&b'0')) {
        return None;
    }
    match bytes.get(end) {
        Some(b'.') => return fraction(text, at, n, first, end),
        Some(b'e' | b'E') => return whole_and_power(text, at, n, first, end),
        _ if !has_room(bytes, first, many, n) => {
            return whole_and_power(text, at, n, first, end);
        }
        _ => {}
    }
    *at = end;
    let whole = match is_negative {
        // (A zero with a sign is a float.)
        true => 0_i64.checked_sub_unsigned(n).filter(|n| *n != 0),
        false => i64::try_from(n).ok(),
    };
    let x = n as f64;
    Some(whole.map_or_else(
        || Value::float(if is_negative { -x } else { x }),
        Value::Int,
    ))
}

/// So many digits make a number that a word has room for, whichever they are.
const DIGITS: usize = 19;

/// Whether `n` is what the digits make of which the first is at `lead`, and `many` in all: a word
/// has room for some numbers with one digit more than [`DIGITS`].
#[inline(always)]
fn has_room(text: &[u8], lead: usize, many: usize, n: u64) -> bool {
    // (Any other that begins with a one lost its highest bit, and is less.)
    let is_one = || text.get(lead) == Some(&b'1') && n >= 10_u64.pow(DIGITS as u32);
    many <= DIGITS || (many == DIGITS + 1 && is_one())
}

/// What is read of a number that is a float: `first..end` of the text, `part` of its digits behind
/// a point. All of them together make `n`, if a word has room for that.
struct Digits {
    n: u64,
    first: usize,
    part: usize,
    end: usize,
}

/// The float that begins with `digits`: with a power behind them, or with more than [`DIGITS`].
#[inline(always)]
fn float(text: &str, at: &mut usize, digits: Digits) -> Option<Value> {
    let bytes = text.as_bytes();
    let Digits {
        n,
        first,
        part,
        end,
    } = digits;
    let (written, end) = match bytes.get(end) {
        Some(b'e' | b'E') => power(bytes, end + 1)?,
        _ => (0, end),
    };
    let power = written - part as i64;
    let many = digits.end - first - usize::from(part > 0);
    let x = if many <= DIGITS && n <= WHOLE && power.unsigned_abs() < TENS.len() as u64 {
        // Both are floats as they are, so what one step makes of them is the nearest one.
        let ten = TENS[power.unsigned_abs() as usize];
        match power < 0 {
            true => n as f64 / ten,
            false => n as f64 * ten,
        }
    } else {
        let x = match many {
            ..=DIGITS => nearest(n, power),
            _ => nearest_to_many(bytes, &digits, power),
        };
        let x = x.or_else(|| by_library(text.get(first..end)?, written))?;
        if x.is_infinite() {
            return None;
        }
        x
    };
    let is_negative = *at != first;
    *at = end;
    Some(Value::float(if is_negative { -x } else { x }))
}

/// The power whose sign or first digit is at `at`, and where it ends.
#[inline(always)]
fn power(text: &[u8], mut at: usize) -> Option<(i64, usize)> {
    let sign = text.get(at);
    let is_less = sign == Some(&b'-');
    if is_less || sign == Some(&b'+') {
        at += 1;
    }
    let first = at;
    let mut power = 0;
    while let Some(digit @ b'0'..=b'9') = text.get(at) {
        // No text has so many digits that this one doesn't settle it.
        if power < 1 << 56 {
            power = 10 * power + i64::from(digit - b'0');
        }
        at += 1;
    }
    let power = if is_less { -power } else { power };
    (at > first).then_some((power, at))
}

/// The float nearest to `digits`, of which there are more than [`DIGITS`], times ten to the
/// `power`; if a few steps have it.
#[inline(never)]
fn nearest_to_many(text: &[u8], digits: &Digits, power: i64) -> Option<f64> {
    let Digits {
        n,
        first,
        part,
        end,
    } = *digits;
    // Zeros in front are no digits of it.
    let (mut lead, mut many) = (first, end - first - usize::from(part > 0));
    if text.get(first) == Some(&b'0') {
        lead = first + 2;
        lead += text
            .get(lead..end)?
            .iter()
            .take_while(|b| **b == b'0')
            .count();
        many = end - lead;
    }
    if has_room(text, lead, many, n) {
        return nearest(n, power);
    }
    let power = power + (many - DIGITS) as i64;
    if power > f64::MAX_10_EXP.into() {
        return Some(f64::INFINITY);
    }
    // It lies between what its first digits make and the next number. Mostly one float is the
    // nearest to both.
    let behind = text.get(lead..).unwrap_or_default().iter();
    let behind = behind.filter(|b| **b != b'.').take(DIGITS);
    let n = behind.fold(0, |n, digit| 10 * n + u64::from(digit - b'0'));
    nearest(n, power).filter(|x| nearest(n + 1, power) == Some(*x))
}

/// A number with no sign, by Rust's library. `power` is the one that is written behind it.
#[cold]
#[inline(never)]
fn by_library(number: &str, power: i64) -> Option<f64> {
    // It reads no power past that to its end. With as many digits in front one means something
    // still.
    match power.unsigned_abs() < 1 << 16 {
        true => number.parse().ok(),
        false => serde_json::from_str(number).ok(),
    }
}

/// The powers of ten that a float has as they are.
///
/// (Not a `const`: of that each use would be a copy of its own, made on the stack each time.)
static TENS: [f64; 23] = [
    1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15, 1e16,
    1e17, 1e18, 1e19, 1e20, 1e21, 1e22,
];

/// The powers of five in a word. Ten to a power is five to it, moved up by as many bits.
static FIVES: [u64; 28] = {
    let mut fives = [1; 28];
    let mut at = 1;
    while at < fives.len() {
        fives[at] = 5 * fives[at - 1];
        at += 1;
    }
    fives
};

/// The largest whole number up to which a float has each one.
const WHOLE: u64 = 1 << f64::MANTISSA_DIGITS;

/// Two to the `power`.
#[inline(always)]
fn two_to(power: i32) -> f64 {
    f64::from_bits(((f64::MAX_EXP - 1 + power) as u64) << (f64::MANTISSA_DIGITS - 1))
}

/// The float nearest to `n` times ten to the `power`, if a step or two have it: for every power up
/// to 27 on both sides, and further up as far as `n` has room for the tens that are left.
#[inline(never)]
pub(super) fn nearest(n: u64, power: i64) -> Option<f64> {
    match power {
        _ if n == 0 => Some(0.0),
        -27..=-1 => Some(over(n, power.unsigned_abs() as usize)),
        0..=27 => Some(by(n, power as usize)),
        28..=46 => Some(by(n.checked_mul(10_u64.pow(power as u32 - 27))?, 27)),
        _ => None,
    }
}

/// The float nearest to `n` times ten to the `power`, which is no more than 27.
#[inline(always)]
fn by(n: u64, power: usize) -> f64 {
    if n <= WHOLE && power < TENS.len() {
        // Both are floats as they are, so what one step makes of them is the nearest one.
        return n as f64 * TENS[power];
    }
    // The product is whole and has room, so the nearest float to it is one step too. Moving that
    // up by a power of two changes no digit.
    let whole = u128::from(n) * u128::from(FIVES[power]);
    whole as f64 * two_to(power as i32)
}

/// The float nearest to `n` over ten to the `power`, which is no more than 27.
#[inline(always)]
fn over(n: u64, power: usize) -> f64 {
    if n <= WHOLE && power < TENS.len() {
        // As in [`by`].
        return n as f64 / TENS[power];
    }
    // Both are moved up until their highest bit is set. One over the other lies between a half
    // and two then, and with 63 bits more in front the quotient has 63 bits or 64.
    let five = FIVES[power];
    let (n_up, five_up) = (n.leading_zeros(), five.leading_zeros());
    let top = u128::from(n << n_up) << 63;
    let below = u128::from(five << five_up);
    let whole = (top / below) as u64;
    // A float has 53. The last bit of the quotient, far behind those, says whether anything is
    // left: so nothing is taken for the middle of two floats that is not.
    let is_left = u128::from(whole) * below != top;
    let nearest = (whole | u64::from(is_left)) as f64;
    // Moved back by a power of two, which changes no digit.
    nearest * two_to(five_up as i32 - n_up as i32 - 63 - power as i32)
}
