// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2
//! A set of a frame's registers, one bit each: the free ones, which the
//! writer asks for the lowest of at every value it defines.

/// A set of registers.
#[derive(Default)]
pub(super) struct RegSet {
    /// Register `r` is bit `r % 64` of word `r / 64`.
    words: Vec<u64>,
    /// No word before this one holds a register.
    low: usize,
}

impl RegSet {
    /// Put `r` in.
    #[inline]
    pub(super) fn insert(&mut self, r: u32) {
        let word = (r / 64) as usize;
        if word >= self.words.len() {
            self.words.resize(word + 1, 0);
        }
        self.words[word] |= 1 << (r % 64);
        self.low = self.low.min(word);
    }

    /// Take `r` out: `false` where it was not in.
    #[inline]
    pub(super) fn remove(&mut self, r: u32) -> bool {
        let bit = 1u64 << (r % 64);
        match self.words.get_mut((r / 64) as usize) {
            Some(word) => {
                let was = *word & bit != 0;
                *word &= !bit;
                was
            }
            None => false,
        }
    }

    #[inline]
    pub(super) fn contains(&self, r: u32) -> bool {
        self.words
            .get((r / 64) as usize)
            .is_some_and(|word| word & (1 << (r % 64)) != 0)
    }

    /// Take the lowest register out: one step where the lowest word
    /// holds one, as it does in a frame of up to 64 registers.
    #[inline]
    pub(super) fn pop_first(&mut self) -> Option<u32> {
        while let Some(word) = self.words.get_mut(self.low) {
            if *word != 0 {
                let bit = word.trailing_zeros();
                *word &= *word - 1;
                return Some(self.low as u32 * 64 + bit);
            }
            self.low += 1;
        }
        None
    }

    /// The registers in the set, lowest first.
    pub(super) fn iter(&self) -> impl Iterator<Item = u32> + '_ {
        let words = self.words.iter().enumerate().skip(self.low);
        words.flat_map(|(at, word)| {
            let mut left = *word;
            std::iter::from_fn(move || {
                (left != 0).then(|| {
                    let bit = left.trailing_zeros();
                    left &= left - 1;
                    at as u32 * 64 + bit
                })
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn a_set_of_registers_holds_what_an_ordered_set_holds() {
        let (mut ours, mut std) = (RegSet::default(), BTreeSet::new());
        let mut n = 3u32;
        for step in 0..20_000u32 {
            n = n.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            // Mostly a small frame; now and then a register far up, so
            // the lowest word runs empty and fills again.
            let r = match (n >> 9) % 11 {
                0 => (n >> 16) % 700,
                _ => (n >> 16) % 70,
            };
            match (n >> 5) % 5 {
                0 | 1 => {
                    ours.insert(r);
                    std.insert(r);
                }
                2 => assert_eq!(ours.remove(r), std.remove(&r), "step {step}"),
                3 => assert_eq!(ours.pop_first(), std.pop_first(), "step {step}"),
                _ => assert_eq!(ours.contains(r), std.contains(&r), "step {step}"),
            }
            if step % 64 == 0 {
                assert!(ours.iter().eq(std.iter().copied()), "step {step}");
            }
        }
        while let Some(r) = std.pop_first() {
            assert_eq!(ours.pop_first(), Some(r));
            assert!(!ours.contains(r), "a register taken is not free");
        }
        assert_eq!(ours.pop_first(), None);
        assert_eq!(ours.iter().next(), None);
        assert!(!RegSet::default().remove(5) && !RegSet::default().contains(5));
    }
}
