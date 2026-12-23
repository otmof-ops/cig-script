// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! The rank test cig compares timings with (Mann and Whitney's U).
//!
//! Timings have no known shape: a few runs of many are far slower than
//! the rest, and the rest lean to one side. So nothing here takes a mean
//! or a standard deviation. The two sides' values are put in one order,
//! and the question is how often an order that lopsided comes up when the
//! sides are the same.
//!
//! `cig bench a b` asks it of two commands (`cli::bench::ab`), and a run
//! that was timed asks it of a script's two paths ([`crate::pace`]).

/// How many orders of `n` values of one side and `m` of the other give
/// each count of pairs, a pair being one value of each side with the
/// second side's the larger: place `k` is for `k` pairs, from none to
/// `n * m`. All `C(n + m, n)` orders are as likely as each other when the
/// sides are the same and no two values are equal.
///
/// Of `i` and `j` values the largest is either one of the first side's,
/// which is in no pair, or one of the second's, which is in `i`. So the
/// counts for `(i, j)` are those for `(i - 1, j)` and, `i` places on,
/// those for `(i, j - 1)`: sums alone, in one table that is written over
/// for each `i`.
pub(crate) fn orders(n: usize, m: usize) -> Vec<f64> {
    let mut rows = vec![vec![0f64; n * m + 1]; m + 1];
    for row in &mut rows {
        if let Some(none) = row.first_mut() {
            *none = 1.0;
        }
    }
    for i in 1..=n {
        for j in 1..=m {
            let (fewer, here) = rows.split_at_mut(j);
            let (Some(fewer), Some(here)) = (fewer.last(), here.first_mut()) else {
                continue;
            };
            for (to, from) in here.iter_mut().skip(i).take(i * j - i + 1).zip(fewer) {
                *to += from;
            }
        }
    }
    rows.pop().unwrap_or_default()
}

/// Values of the two sides that may be compared with each other, and with
/// no value of another group.
pub(crate) struct Group {
    pub(crate) first: Vec<f64>,
    pub(crate) second: Vec<f64>,
}

/// How likely the second side comes out at least this much the larger of
/// the two when they are the same: one-sided and exact. Each group is
/// ranked by itself, and the groups' counts of pairs are added up, so a
/// group with one side alone says nothing. Equal values count as half a
/// pair, and a half left over at the end is dropped, which makes the
/// answer larger and never smaller. 1 where nothing can be compared.
pub(crate) fn second_is_larger(groups: &[Group]) -> f64 {
    let mut pairs = 0f64;
    // The orders of all groups so far, by their pairs together.
    let mut all = vec![1f64];
    for group in groups {
        let (n, m) = (group.first.len(), group.second.len());
        if n == 0 || m == 0 {
            continue;
        }
        for x in &group.first {
            for y in &group.second {
                pairs += match y.total_cmp(x) {
                    std::cmp::Ordering::Greater => 1.0,
                    std::cmp::Ordering::Equal => 0.5,
                    std::cmp::Ordering::Less => 0.0,
                };
            }
        }
        let one = orders(n, m);
        let mut both = vec![0f64; all.len() + one.len() - 1];
        for (at, a) in all.iter().enumerate() {
            for (to, b) in both.iter_mut().skip(at).zip(&one) {
                *to += a * b;
            }
        }
        all = both;
    }
    let total: f64 = all.iter().sum();
    let as_many: f64 = all.iter().skip(pairs as usize).sum();
    as_many / total
}

/// Complementary error function (Abramowitz and Stegun 7.1.26; absolute
/// error under 1.5e-7, far below the 0.01 a verdict cuts at).
pub(crate) fn erfc(x: f64) -> f64 {
    let z = x.abs();
    let t = 1.0 / (1.0 + 0.327_591_1 * z);
    let poly = t
        * (0.254_829_592
            + t * (-0.284_496_736
                + t * (1.421_413_741 + t * (-1.453_152_027 + t * 1.061_405_429))));
    let r = poly * (-z * z).exp();
    if x >= 0.0 {
        r
    } else {
        2.0 - r
    }
}

/// The middle value, or the mean of the two in the middle; 0 of none.
pub(crate) fn median(values: &[f64]) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let half = sorted.len() / 2;
    let at = |i: usize| sorted.get(i).copied().unwrap_or(0.0);
    match sorted.len() % 2 {
        1 => at(half),
        _ => (at(half.wrapping_sub(1)) + at(half)) / 2.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every order of `n` and `m` values, counted one by one.
    fn by_hand(n: usize, m: usize) -> Vec<f64> {
        let mut counts = vec![0f64; n * m + 1];
        for mask in 0u32..1 << (n + m) {
            if mask.count_ones() as usize != n {
                continue;
            }
            let (mut firsts, mut pairs) = (0, 0);
            for place in 0..n + m {
                match mask >> place & 1 {
                    1 => firsts += 1,
                    _ => pairs += firsts,
                }
            }
            counts[pairs] += 1.0;
        }
        counts
    }

    #[test]
    fn the_orders_are_those_counted_one_by_one() {
        for n in 0..=5 {
            for m in 0..=6 {
                assert_eq!(orders(n, m), by_hand(n, m), "{n} and {m}");
            }
        }
        // Forty a side: C(80, 40) orders, and as many with k pairs as
        // with k short of all.
        let most = orders(40, 40);
        let total: f64 = most.iter().sum();
        let all = (1..=40).fold(1f64, |c, i| c * f64::from(40 + i) / f64::from(i));
        assert!((total / all - 1.0).abs() < 1e-12, "{total} of {all}");
        for (k, count) in most.iter().enumerate() {
            let other = most[most.len() - 1 - k];
            assert!((count / other - 1.0).abs() < 1e-9, "{k}: {count}, {other}");
        }
    }

    fn group(first: &[f64], second: &[f64]) -> Group {
        Group {
            first: first.to_vec(),
            second: second.to_vec(),
        }
    }

    #[test]
    fn the_chance_is_the_share_of_the_orders_as_lopsided() {
        let (low, high) = ([1.0, 2.0, 3.0, 4.0, 5.0], [6.0, 7.0, 8.0, 9.0, 10.0]);
        let near = |p: f64, says: f64| assert!((p - says).abs() < 1e-12, "{p}, not {says}");
        near(second_is_larger(&[group(&low, &high)]), 1.0 / 252.0);
        near(second_is_larger(&[group(&high, &low)]), 1.0);
        // One pair the other way round: two orders of 252 are as lopsided.
        near(
            second_is_larger(&[group(&[1.0, 2.0, 3.0, 4.0, 6.5], &high)]),
            2.0 / 252.0,
        );
        // An equal pair is half a pair, and the half is dropped.
        near(
            second_is_larger(&[group(&[1.0, 2.0, 3.0, 4.0, 6.0], &high)]),
            2.0 / 252.0,
        );
        // Two groups of three: one order of 20 each.
        let three = group(&low[..3], &high[..3]);
        let and = group(&[100.0, 200.0, 300.0], &[400.0, 500.0, 600.0]);
        near(second_is_larger(&[three, and]), 1.0 / 400.0);
        // A group with one side alone says nothing, and nothing says 1.
        near(
            second_is_larger(&[group(&low, &high), group(&[1.0], &[])]),
            1.0 / 252.0,
        );
        near(second_is_larger(&[]), 1.0);
        near(second_is_larger(&[group(&[], &high)]), 1.0);
    }

    #[test]
    fn a_median_is_the_middle() {
        assert_eq!(median(&[3.0, 1.0, 2.0]), 2.0);
        assert_eq!(median(&[4.0, 1.0, 2.0, 3.0]), 2.5);
        assert_eq!(median(&[7.0]), 7.0);
        assert_eq!(median(&[]), 0.0);
    }
}
