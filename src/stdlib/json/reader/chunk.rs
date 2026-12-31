// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Sixteen bytes of a text, looked at all at once.
//!
//! Each function here is a question that every byte of a [`Chunk`] is asked, and
//! says at which place the first one lies that answers with yes. The bytes are
//! given as an array, so whoever has them has checked that they are there, and
//! nothing in this file reads anything else.
//!
//! **None is an answer of its own,** and not the place behind the last byte. Who
//! looks through many chunks goes on by [`SIZE`] then, a constant: the processor
//! reads the next one while it still looks at this. With a place that is counted
//! each time it waits for the count, and reading took four times as long.
//!
//! The instructions are SSE2 on x86-64 and NEON on aarch64, which no processor of
//! the two is without. Any other gets the same answers from two words of eight
//! bytes.

/// So many bytes are looked at at once.
pub(in crate::stdlib::json) const SIZE: usize = 16;

pub(in crate::stdlib::json) type Chunk = [u8; SIZE];

/// The first byte that a string can't have as it is: a quote, a backslash or a control character.
#[inline(always)]
pub(in crate::stdlib::json) fn odd(chunk: &Chunk) -> Option<usize> {
    by::odd(chunk)
}

/// Whether none of these bytes is one that [`odd`] asks for: of two words that are in registers.
///
/// (Put side by side in memory and read back as a chunk, they would have to be waited for.)
#[inline(always)]
pub(in crate::stdlib::json) fn are_plain(words: [u64; 2]) -> bool {
    by::are_plain(words)
}

/// Four chunks at once, for long strings.
pub(super) type Block = [u8; 4 * SIZE];

/// Whether none of these bytes is one that [`odd`] asks for.
#[inline(always)]
pub(super) fn is_plain(block: &Block) -> bool {
    by::is_plain(block)
}

/// The first byte that is no blank.
#[inline(always)]
pub(super) fn dark(chunk: &Chunk) -> Option<usize> {
    by::dark(chunk)
}

/// The chunks of a block.
#[inline(always)]
fn four(block: &Block) -> [&Chunk; 4] {
    const NONE: &Chunk = &[0; SIZE];
    // (Each is there, so none is left out.)
    let part = |n: usize| block[n * SIZE..].first_chunk().unwrap_or(NONE);
    [part(0), part(1), part(2), part(3)]
}

#[cfg(target_arch = "x86_64")]
mod by {
    use super::{four, Block, Chunk};
    use core::arch::x86_64::{
        __m128i, _mm_cmpeq_epi8, _mm_loadu_si128, _mm_min_epu8, _mm_movemask_epi8, _mm_or_si128,
        _mm_set1_epi8, _mm_set_epi64x, _mm_xor_si128,
    };

    /// `yes` has each bit set in the bytes that answer with yes, and none in the others.
    #[inline(always)]
    fn first(yes: __m128i) -> Option<usize> {
        // SAFETY: SSE2 is all this needs, and every x86-64 processor has it.
        let bits = unsafe { _mm_movemask_epi8(yes) };
        (bits != 0).then(|| bits.trailing_zeros() as usize)
    }

    /// Each bit set in the bytes of `chunk` that a string can't have as they are.
    #[inline(always)]
    fn all_odd(chunk: __m128i) -> __m128i {
        // SAFETY: SSE2 is all this needs, and every x86-64 processor has it.
        unsafe {
            // With its second bit turned over a quote is 0x20, and a control character is below
            // that still. Every other byte is above.
            let turned = _mm_xor_si128(chunk, _mm_set1_epi8(2));
            let low = _mm_cmpeq_epi8(_mm_min_epu8(turned, _mm_set1_epi8(0x20)), turned);
            _mm_or_si128(low, _mm_cmpeq_epi8(chunk, _mm_set1_epi8(b'\\' as i8)))
        }
    }

    #[inline(always)]
    pub(super) fn odd(chunk: &Chunk) -> Option<usize> {
        // SAFETY: the load is of the array's sixteen bytes and asks for no alignment.
        first(all_odd(unsafe { _mm_loadu_si128(chunk.as_ptr().cast()) }))
    }

    #[inline(always)]
    pub(super) fn are_plain([a, b]: [u64; 2]) -> bool {
        // SAFETY: SSE2 is all this needs, and every x86-64 processor has it.
        first(all_odd(unsafe { _mm_set_epi64x(b as i64, a as i64) })).is_none()
    }

    #[inline(always)]
    pub(super) fn is_plain(block: &Block) -> bool {
        // SAFETY: as in `odd`, four times.
        first(unsafe {
            let chunks = four(block).map(|chunk| _mm_loadu_si128(chunk.as_ptr().cast()));
            // The least of four bytes, one of each chunk, says whether any of them is as low.
            let least = |turn: u8| {
                let turn = _mm_set1_epi8(turn as i8);
                let [a, b, c, d] = chunks.map(|chunk| _mm_xor_si128(chunk, turn));
                _mm_min_epu8(_mm_min_epu8(a, b), _mm_min_epu8(c, d))
            };
            let turned = least(2);
            let low = _mm_cmpeq_epi8(turned, _mm_min_epu8(turned, _mm_set1_epi8(0x20)));
            _mm_or_si128(low, _mm_cmpeq_epi8(least(b'\\'), _mm_set1_epi8(0)))
        })
        .is_none()
    }

    #[inline(always)]
    pub(super) fn dark(chunk: &Chunk) -> Option<usize> {
        // SAFETY: as in `odd`.
        first(unsafe {
            let chunk = _mm_loadu_si128(chunk.as_ptr().cast());
            let is = |b: u8| _mm_cmpeq_epi8(chunk, _mm_set1_epi8(b as i8));
            let blank = _mm_or_si128(
                _mm_or_si128(is(b' '), is(b'\n')),
                _mm_or_si128(is(b'\t'), is(b'\r')),
            );
            _mm_cmpeq_epi8(blank, _mm_set1_epi8(0))
        })
    }
}

#[cfg(target_arch = "aarch64")]
mod by {
    use super::{four, Block, Chunk};
    use core::arch::aarch64::{
        uint8x16_t, vceqq_u8, vcleq_u8, vcombine_u8, vcreate_u8, vdupq_n_u8, veorq_u8,
        vget_lane_u64, vld1q_u8, vminq_u8, vmvnq_u8, vorrq_u8, vreinterpret_u64_u8,
        vreinterpretq_u16_u8, vshrn_n_u16,
    };

    /// `yes` has each bit set in the bytes that answer with yes, and none in the others.
    #[inline(always)]
    fn first(yes: uint8x16_t) -> Option<usize> {
        // SAFETY: NEON is all this needs, and every aarch64 processor that cig is built for has
        // it.
        let bits = unsafe {
            // Four bits of each byte, in their order.
            let bits = vshrn_n_u16::<4>(vreinterpretq_u16_u8(yes));
            vget_lane_u64::<0>(vreinterpret_u64_u8(bits))
        };
        (bits != 0).then(|| (bits.trailing_zeros() / 4) as usize)
    }

    /// Each bit set in the bytes of `chunk` that a string can't have as they are.
    #[inline(always)]
    fn all_odd(chunk: uint8x16_t) -> uint8x16_t {
        // SAFETY: NEON is all this needs, and every aarch64 processor that cig is built for has
        // it.
        unsafe {
            // With its second bit turned over a quote is 0x20, and a control character is below
            // that still. Every other byte is above.
            let low = vcleq_u8(veorq_u8(chunk, vdupq_n_u8(2)), vdupq_n_u8(0x20));
            vorrq_u8(low, vceqq_u8(chunk, vdupq_n_u8(b'\\')))
        }
    }

    #[inline(always)]
    pub(super) fn odd(chunk: &Chunk) -> Option<usize> {
        // SAFETY: the load is of the array's sixteen bytes and asks for no alignment.
        first(all_odd(unsafe { vld1q_u8(chunk.as_ptr()) }))
    }

    #[inline(always)]
    pub(super) fn are_plain([a, b]: [u64; 2]) -> bool {
        // SAFETY: NEON is all this needs, and every aarch64 processor that cig is built for has
        // it.
        first(all_odd(unsafe {
            vcombine_u8(vcreate_u8(a), vcreate_u8(b))
        }))
        .is_none()
    }

    #[inline(always)]
    pub(super) fn is_plain(block: &Block) -> bool {
        // SAFETY: as in `odd`, four times.
        first(unsafe {
            let chunks = four(block).map(|chunk| vld1q_u8(chunk.as_ptr()));
            // The least of four bytes, one of each chunk, says whether any of them is as low.
            let least = |turn: u8| {
                let turn = vdupq_n_u8(turn);
                let [a, b, c, d] = chunks.map(|chunk| veorq_u8(chunk, turn));
                vminq_u8(vminq_u8(a, b), vminq_u8(c, d))
            };
            let low = vcleq_u8(least(2), vdupq_n_u8(0x20));
            vorrq_u8(low, vceqq_u8(least(b'\\'), vdupq_n_u8(0)))
        })
        .is_none()
    }

    #[inline(always)]
    pub(super) fn dark(chunk: &Chunk) -> Option<usize> {
        // SAFETY: as in `odd`.
        first(unsafe {
            let chunk = vld1q_u8(chunk.as_ptr());
            let is = |b: u8| vceqq_u8(chunk, vdupq_n_u8(b));
            let blank = vorrq_u8(
                vorrq_u8(is(b' '), is(b'\n')),
                vorrq_u8(is(b'\t'), is(b'\r')),
            );
            vmvnq_u8(blank)
        })
    }
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
use words as by;

/// The same from two words, for any processor. (And for the tests of every other.)
#[cfg(any(test, not(any(target_arch = "x86_64", target_arch = "aarch64"))))]
mod words {
    use super::{four, Block, Chunk};

    /// One in each byte.
    const ONES: u64 = u64::MAX / 0xff;
    /// The highest bit of each byte.
    const HIGH: u64 = ONES << 7;

    /// The highest bit is set in the first byte of `word` that is `b`, and in none before it.
    /// Nothing is said of the bytes behind that.
    #[inline(always)]
    fn is(word: u64, b: u8) -> u64 {
        let zero = word ^ (ONES * u64::from(b));
        zero.wrapping_sub(ONES) & !zero & HIGH
    }

    #[inline(always)]
    fn first(chunk: &Chunk, yes: impl Fn(u64) -> u64) -> Option<usize> {
        let words = u128::from_le_bytes(*chunk);
        let (front, back) = (yes(words as u64), yes((words >> 64) as u64));
        match (front, back) {
            (0, 0) => None,
            (0, back) => Some(8 + (back.trailing_zeros() / 8) as usize),
            (front, _) => Some((front.trailing_zeros() / 8) as usize),
        }
    }

    pub(super) fn odd(chunk: &Chunk) -> Option<usize> {
        first(chunk, |word| {
            // A byte below 32 borrows. So may one behind it, of which nothing is said.
            let is_control = word.wrapping_sub(ONES * 0x20) & !word & HIGH;
            is(word, b'"') | is(word, b'\\') | is_control
        })
    }

    pub(super) fn are_plain([a, b]: [u64; 2]) -> bool {
        odd(&(u128::from(a) | (u128::from(b) << 64)).to_le_bytes()).is_none()
    }

    pub(super) fn is_plain(block: &Block) -> bool {
        four(block).iter().all(|chunk| odd(chunk).is_none())
    }

    pub(super) fn dark(chunk: &Chunk) -> Option<usize> {
        first(chunk, |word| {
            // Each byte by itself here: what is said of a byte has to be right for all of them.
            let other = |b: u8| {
                let other = word ^ (ONES * u64::from(b));
                (((other & !HIGH) + !HIGH) | other) & HIGH
            };
            other(b' ') & other(b'\n') & other(b'\t') & other(b'\r')
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every byte at every place, among plain ones and among ones that a question is for.
    #[test]
    fn a_chunk_is_told_as_its_bytes_are_one_by_one() {
        let is_odd = |b: u8| b < b' ' || b == b'"' || b == b'\\';
        let is_dark = |b: u8| !matches!(b, b' ' | b'\n' | b'\t' | b'\r');
        let place = |chunk: &Chunk, is: &dyn Fn(u8) -> bool| chunk.iter().position(|b| is(*b));
        for around in *b"a \"\\\n\t\r\0\x1f\x21\x7f\x80\xff!#[]" {
            for at in 0..SIZE {
                for b in 0..=255 {
                    for behind in [around, b] {
                        let mut chunk = [around; SIZE];
                        chunk[at..].fill(behind);
                        chunk[at] = b;
                        let (odd_at, dark_at) = (place(&chunk, &is_odd), place(&chunk, &is_dark));
                        assert_eq!(odd(&chunk), odd_at, "{chunk:?}");
                        assert_eq!(words::odd(&chunk), odd_at, "{chunk:?} by words");
                        let both = u128::from_le_bytes(chunk);
                        let both = [both as u64, (both >> 64) as u64];
                        assert_eq!(are_plain(both), odd_at.is_none(), "{chunk:?}");
                        assert_eq!(words::are_plain(both), odd_at.is_none(), "{chunk:?}");
                        let mut block = [b'a'; 4 * SIZE];
                        let from = b as usize % (3 * SIZE + 1);
                        block[from..from + SIZE].copy_from_slice(&chunk);
                        assert_eq!(is_plain(&block), odd_at.is_none(), "{block:?}");
                        assert_eq!(words::is_plain(&block), odd_at.is_none(), "{block:?}");
                        assert_eq!(dark(&chunk), dark_at, "{chunk:?}");
                        assert_eq!(words::dark(&chunk), dark_at, "{chunk:?} by words");
                    }
                }
            }
        }
    }
}
