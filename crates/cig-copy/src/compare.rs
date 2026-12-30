// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2
//! `memcmp` and `bcmp`, sixteen bytes at a time, for every static build.
//!
//! musl has one `memcmp` for all processors, and it goes byte by byte:
//! eight instructions each on x86_64. A Rust `==` or `<` on two texts is a
//! call of it, so comparing two names of 47 characters took over 370
//! instructions, and a table looked a key up through it.
//!
//! From four bytes on every read is of whole words inside the two ranges. The last
//! ones end where the ranges end and may lie over what was read before, so there is
//! no loop over single bytes, and nothing past the end is touched. Two or three
//! bytes are read one by one, which is cheaper than to put them together.

/// Eight bytes at `p`, as they lie.
///
/// # Safety
/// `p` is valid for a read of 8 bytes.
#[inline(always)]
unsafe fn eight(p: *const u8) -> u64 {
    // SAFETY: the caller's contract; the read is unaligned.
    unsafe { p.cast::<u64>().read_unaligned() }
}

/// Four bytes at `p`, as they lie.
///
/// # Safety
/// `p` is valid for a read of 4 bytes.
#[inline(always)]
unsafe fn four(p: *const u8) -> u32 {
    // SAFETY: the caller's contract; the read is unaligned.
    unsafe { p.cast::<u32>().read_unaligned() }
}

/// Two bytes at `p`, as they lie.
///
/// # Safety
/// `p` is valid for a read of 2 bytes.
#[inline(always)]
unsafe fn two(p: *const u8) -> u16 {
    // SAFETY: the caller's contract; the read is unaligned.
    unsafe { p.cast::<u16>().read_unaligned() }
}

/// Which of two words that differ comes first, when their bytes are read in the
/// order they lie in: the first byte counts most.
#[inline(always)]
fn order(a: u64, b: u64) -> i32 {
    if u64::from_be(a) < u64::from_be(b) {
        -1
    } else {
        1
    }
}

/// `memcmp`: less than zero, zero, or more, by the first byte that differs.
///
/// Most texts that are compared are short, and most that differ do so in their first
/// bytes. So nothing is worked out before it's asked for: of a short text the first four
/// bytes decide, or each byte by itself, and only then the rest is read.
///
/// # Safety
/// `a` and `b` are valid for a read of `n` bytes.
#[inline(always)]
pub(crate) unsafe fn compare(a: *const u8, b: *const u8, n: usize) -> i32 {
    // SAFETY: every read is inside of `[0, n)`. A turn of the loop reads `[at, at + 16)`, which
    // ends before `n`. Behind it the last sixteen bytes are read, or of eight to fifteen the
    // first eight and the last; of four to seven the first four and the last.
    unsafe {
        if n >= 8 {
            let mut at = 0;
            while at + 16 < n {
                let (x, y) = (eight(a.add(at)), eight(b.add(at)));
                if x != y {
                    return order(x, y);
                }
                let (x, y) = (eight(a.add(at + 8)), eight(b.add(at + 8)));
                if x != y {
                    return order(x, y);
                }
                at += 16;
            }
            let first = n.saturating_sub(16);
            let (x, y) = (eight(a.add(first)), eight(b.add(first)));
            if x != y {
                return order(x, y);
            }
            let (x, y) = (eight(a.add(n - 8)), eight(b.add(n - 8)));
            if x != y {
                return order(x, y);
            }
            return 0;
        }
        if n >= 4 {
            let (x, y) = (four(a), four(b));
            if x != y {
                return order(u64::from(x), u64::from(y));
            }
            let (x, y) = (four(a.add(n - 4)), four(b.add(n - 4)));
            if x != y {
                return order(u64::from(x), u64::from(y));
            }
            return 0;
        }
        let mut at = 0;
        while at < n {
            let (x, y) = (a.add(at).read(), b.add(at).read());
            if x != y {
                return i32::from(x) - i32::from(y);
            }
            at += 1;
        }
        0
    }
}

/// `bcmp`: zero where the bytes are the same, and anything else where they aren't.
///
/// Nobody is told which bytes differ, so both ends of a short text are asked in one go.
///
/// # Safety
/// `a` and `b` are valid for a read of `n` bytes.
#[inline(always)]
pub(crate) unsafe fn differ(a: *const u8, b: *const u8, n: usize) -> i32 {
    // SAFETY: as in `compare`; and of two or three the first two bytes and the last two.
    unsafe {
        if n >= 8 {
            let mut at = 0;
            while at + 16 < n {
                let one = eight(a.add(at)) ^ eight(b.add(at));
                let other = eight(a.add(at + 8)) ^ eight(b.add(at + 8));
                if one | other != 0 {
                    return 1;
                }
                at += 16;
            }
            let first = n.saturating_sub(16);
            let one = eight(a.add(first)) ^ eight(b.add(first));
            let other = eight(a.add(n - 8)) ^ eight(b.add(n - 8));
            return i32::from(one | other != 0);
        }
        if n >= 4 {
            let one = four(a) ^ four(b);
            let other = four(a.add(n - 4)) ^ four(b.add(n - 4));
            return i32::from(one | other != 0);
        }
        if n >= 2 {
            let one = two(a) ^ two(b);
            let other = two(a.add(n - 2)) ^ two(b.add(n - 2));
            return i32::from(one | other);
        }
        if n == 1 {
            return i32::from(a.read() ^ b.read());
        }
        0
    }
}

/// What the linker makes of every `memcmp` in a static build (`--wrap=memcmp`, from
/// the build script of the binary's crate).
///
/// # Safety
/// `memcmp`'s contract.
#[cfg(target_env = "musl")]
#[no_mangle]
pub unsafe extern "C" fn __wrap_memcmp(
    a: *const core::ffi::c_void,
    b: *const core::ffi::c_void,
    n: usize,
) -> core::ffi::c_int {
    // SAFETY: `memcmp`'s contract is `compare`'s.
    unsafe { compare(a.cast(), b.cast(), n) }
}

/// What the linker makes of every `bcmp` in a static build (`--wrap=bcmp`). That's
/// what a comparison for equality alone is compiled to.
///
/// # Safety
/// `bcmp`'s contract.
#[cfg(target_env = "musl")]
#[no_mangle]
pub unsafe extern "C" fn __wrap_bcmp(
    a: *const core::ffi::c_void,
    b: *const core::ffi::c_void,
    n: usize,
) -> core::ffi::c_int {
    // SAFETY: `bcmp`'s contract is `differ`'s.
    unsafe { differ(a.cast(), b.cast(), n) }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::{compare, differ};
    use std::boxed::Box;
    use std::vec::Vec;

    /// `n` bytes in a block of just that size, so that a reader past the end is one past
    /// a block (Miri and a heap that looks say so). None is 0 or 255: a byte beside the
    /// range, or one more and one less than its own, is never the same as one of them.
    fn bytes(n: usize) -> Box<[u8]> {
        (0..n).map(|i| (i * 37 % 200) as u8 + 20).collect()
    }

    fn sign(n: i32) -> i32 {
        n.signum()
    }

    /// The two functions beside a walk over single bytes.
    fn held(a: &[u8], b: &[u8]) {
        assert_eq!(a.len(), b.len());
        let by_hand = a.iter().cmp(b.iter()) as i32;
        // SAFETY: both ranges are whole slices of one length.
        let (order, equal) = unsafe {
            let (p, q, n) = (a.as_ptr(), b.as_ptr(), a.len());
            (compare(p, q, n), differ(p, q, n))
        };
        assert_eq!(sign(order), by_hand, "{a:?} beside {b:?}");
        assert_eq!(equal != 0, by_hand != 0, "{a:?} beside {b:?}");
    }

    /// Every size to 100: the same bytes, and one byte that's one more, one less, the least
    /// and the most there is, at each place in turn.
    #[test]
    fn the_first_byte_that_differs_decides_wherever_it_is() {
        for n in 0..=100 {
            let a = bytes(n);
            held(&a, &bytes(n));
            for at in 0..n {
                for new in [a[at] + 1, a[at] - 1, 0, 255] {
                    let mut b = bytes(n);
                    b[at] = new;
                    held(&a, &b);
                    held(&b, &a);
                }
            }
        }
    }

    /// Two bytes that differ in opposite ways: the nearer one decides, whether the two lie in
    /// one word, in two, or where the last words lie over the ones before.
    #[test]
    fn a_later_difference_the_other_way_changes_nothing() {
        for n in 2..=70 {
            let a = bytes(n);
            for one in 0..n {
                for two in one + 1..n {
                    let mut b = bytes(n);
                    b[one] += 1;
                    b[two] -= 1;
                    held(&a, &b);
                    held(&b, &a);
                }
            }
        }
    }

    /// At each alignment of the two, with other bytes on both sides of the ranges.
    #[test]
    fn what_lies_beside_the_ranges_is_not_looked_at() {
        for n in [
            0, 1, 3, 4, 7, 8, 9, 15, 16, 17, 31, 32, 33, 48, 63, 64, 65, 200,
        ] {
            for (at, to) in (0..16).flat_map(|at| (0..16).map(move |to| (at, to))) {
                let mut a: Vec<u8> = std::vec![0; at + n + 16];
                let mut b: Vec<u8> = std::vec![255; to + n + 16];
                a[at..at + n].copy_from_slice(&bytes(n));
                b[to..to + n].copy_from_slice(&bytes(n));
                held(&a[at..at + n], &b[to..to + n]);
                if n > 0 {
                    b[to + n - 1] += 1;
                    held(&a[at..at + n], &b[to..to + n]);
                }
            }
        }
    }
}
