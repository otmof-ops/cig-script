// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! The hash of a map's keys.
//!
//! **It has a secret.** A map's keys can come from outside (`json.parse`). Whoever
//! writes the data could choose keys that all walk one run of buckets, if they knew
//! the hash, and a map of a hundred thousand keys would take minutes to fill. So two
//! numbers that each thread draws at random are part of it. Nothing that a script can
//! see depends on them: a map goes in the order its keys were put in.
//!
//! **Two words of the key are multiplied, with the secret in both, and the two halves
//! of the product are folded into one word.** Each bit of the key has a say in each bit
//! of that. It's the idea of wyhash, by which Go's maps go too. A key of up to sixteen
//! bytes takes two such steps, and a longer one takes another for each sixteen bytes
//! more. The secret has to be in both factors: a key that makes one of them zero makes
//! the product zero, whatever the other says.
//!
//! **Where keys pile up all the same,** a table notices when it puts the next one in, and
//! hashes all of them again with the library's SipHash ([`Hashes::give_up`]). That one
//! was the hash of every table before. It's made to withstand somebody who tries, and
//! for that it takes three times as long.

use std::hash::{BuildHasher, RandomState};

/// How a table hashes its keys.
pub trait Hashes {
    fn hash(&self, key: &str) -> u64;

    /// The hash of `key`, whose [`words`] are at hand. The same as [`Hashes::hash`] gives.
    #[inline(always)]
    fn hash_with(&self, _words: (u64, u64), key: &str) -> u64 {
        self.hash(key)
    }

    /// The keys pile up: they are hashed another way from here on, if there is one.
    /// Whether there is.
    fn give_up(&mut self) -> bool {
        false
    }
}

/// One of the library's kind: what the tests choose their hashes with.
impl<S: BuildHasher> Hashes for S {
    #[inline(always)]
    fn hash(&self, key: &str) -> u64 {
        self.hash_one(key)
    }
}

/// The hash of a map: see the module.
#[derive(Clone)]
pub enum Keyed {
    Quick(Secret),
    Strong(RandomState),
}

impl Default for Keyed {
    #[inline]
    fn default() -> Keyed {
        thread_local! {
            static DRAWN: Secret = {
                let drawn = RandomState::new();
                Secret(drawn.hash_one(1_u8), drawn.hash_one(2_u8))
            };
        }
        Keyed::Quick(DRAWN.with(|drawn| *drawn))
    }
}

impl Hashes for Keyed {
    #[inline(always)]
    fn hash(&self, key: &str) -> u64 {
        match self {
            Keyed::Quick(secret) => secret.hash(key.as_bytes()),
            Keyed::Strong(state) => strong(state, key),
        }
    }

    #[inline(always)]
    fn hash_with(&self, words: (u64, u64), key: &str) -> u64 {
        match self {
            Keyed::Quick(secret) => secret.of(words, secret.0, key.len()),
            Keyed::Strong(state) => strong(state, key),
        }
    }

    fn give_up(&mut self) -> bool {
        let is_quick = matches!(self, Keyed::Quick(_));
        if is_quick {
            *self = Keyed::Strong(RandomState::new());
        }
        is_quick
    }
}

#[cold]
#[inline(never)]
fn strong(state: &RandomState, key: &str) -> u64 {
    state.hash_one(key)
}

#[derive(Clone, Copy)]
pub struct Secret(u64, u64);

/// The product of the two, one half of it over the other.
#[inline(always)]
fn fold(a: u64, b: u64) -> u64 {
    let product = u128::from(a) * u128::from(b);
    product as u64 ^ (product >> 64) as u64
}

/// The first eight bytes of `bytes`, as a word.
#[inline(always)]
fn eight(bytes: &[u8]) -> u64 {
    bytes.first_chunk().map_or(0, |b| u64::from_le_bytes(*b))
}

/// The first four.
#[inline(always)]
fn four(bytes: &[u8]) -> u64 {
    bytes
        .first_chunk()
        .map_or(0, |b| u64::from(u32::from_le_bytes(*b)))
}

/// The bytes of a key of up to sixteen as two words, which may overlap. With the key's length
/// they say every byte of it: two such keys of one length are the same where both words are.
#[inline(always)]
pub(super) fn words(key: &[u8]) -> (u64, u64) {
    let len = key.len();
    // The last so many bytes of it, which can be some of the first ones too.
    let last = |many: usize| key.get(len - many..).unwrap_or_default();
    match len {
        0 => (0, 0),
        1..=3 => {
            let at = |i: usize| key.get(i).map_or(0, |b| u64::from(*b));
            (at(0) | at(len / 2) << 8 | at(len - 1) << 16, 0)
        }
        4..=7 => (four(key), four(last(4))),
        _ => (eight(key), eight(last(8))),
    }
}

impl Secret {
    #[inline(always)]
    fn hash(&self, key: &[u8]) -> u64 {
        let Secret(first, second) = *self;
        let len = key.len();
        if len <= 16 {
            return self.of(words(key), first, len);
        }
        let mut state = first;
        // All but what the last sixteen bytes have the end of.
        for now in key[..len - 1].chunks_exact(16) {
            state = fold(eight(now) ^ second, eight(&now[8..]) ^ state);
        }
        self.of(words(&key[len - 16..]), state, len)
    }

    /// The last two words of a key of `len` bytes, with what came of those in front.
    #[inline(always)]
    fn of(&self, (a, b): (u64, u64), state: u64, len: usize) -> u64 {
        let Secret(first, second) = *self;
        fold(fold(a ^ second, b ^ state) ^ first, len as u64 ^ second)
    }
}

/// The secret that nobody draws, for tests with keys that are chosen for it.
#[cfg(test)]
pub(super) fn known() -> Keyed {
    Keyed::Quick(Secret(0, 0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn secrets() -> Vec<Secret> {
        let drawn = RandomState::new();
        (0..8_u64)
            .map(|n| Secret(drawn.hash_one(n), drawn.hash_one(!n)))
            .collect()
    }

    #[test]
    fn every_byte_of_a_key_and_its_length_count() {
        for secret in secrets() {
            for len in 1..100 {
                let key = vec![b'a'; len];
                let hash = secret.hash(&key);
                assert_ne!(hash, secret.hash(&key[1..]), "{len}");
                for at in 0..len {
                    let mut other = key.clone();
                    other[at] = b'b';
                    assert_ne!(hash, secret.hash(&other), "{at} of {len}");
                }
            }
            // Zeros are bytes like others.
            let zeros = [0_u8; 100];
            let hashes: HashSet<u64> = (0..100).map(|n| secret.hash(&zeros[..n])).collect();
            assert_eq!(hashes.len(), 100);
        }
    }

    #[test]
    fn a_bit_of_the_key_changes_half_of_the_hash() {
        for secret in secrets() {
            for len in [1, 2, 3, 4, 7, 8, 9, 15, 16, 17, 31, 32, 33, 60] {
                for bit in 0..len * 8 {
                    let changed: u32 = (0..64_u8)
                        .map(|n| {
                            let mut key: Vec<u8> =
                                (0..len).map(|i| n ^ (i as u8).wrapping_mul(37)).collect();
                            let hash = secret.hash(&key);
                            key[bit / 8] ^= 1 << (bit % 8);
                            (hash ^ secret.hash(&key)).count_ones()
                        })
                        .sum();
                    let mean = f64::from(changed) / 64.0;
                    assert!((26.0..38.0).contains(&mean), "bit {bit} of {len}: {mean}");
                }
            }
        }
    }

    /// Keys as scripts have them, a hundred thousand of a kind.
    fn kinds() -> Vec<Vec<String>> {
        let of = |f: &dyn Fn(usize) -> String| (0..100_000).map(f).collect();
        vec![
            of(&|i| i.to_string()),
            of(&|i| format!("word{i}")),
            of(&|i| format!("{i:08}")),
            of(&|i| format!("https://example.org/a/long/way/to/item/{i}/index.html")),
            // Zeros where one of the two factors is read, and then where the other is.
            of(&|i| format!("{}{i:08}", "\0".repeat(8))),
            of(&|i| format!("{i:08}{}", "\0".repeat(8))),
            of(&|i| format!("{i:b}").replace('0', "a").replace('1', "b")),
            of(&|i| (i as f64 * 0.37).to_string()),
        ]
    }

    #[test]
    fn keys_as_scripts_have_them_spread() {
        for secret in secrets() {
            for keys in kinds() {
                let hashes: Vec<u64> = keys.iter().map(|k| secret.hash(k.as_bytes())).collect();
                // What a bucket keeps of a hash: two of a hundred thousand have the same
                // 32 bits about once.
                let parts: HashSet<u32> = hashes.iter().map(|h| (h >> 32) as u32).collect();
                assert!(
                    hashes.len() - parts.len() < 12,
                    "{}: {}",
                    keys[1],
                    parts.len()
                );
                // And where they start: in as many buckets as there are keys, each has
                // one in the mean, and none has many. Dice put twelve into one of them in
                // one run of this test in 3,000, and sixteen in one in 400 million.
                let mut starts = vec![0_u8; 1 << 17];
                for part in &parts {
                    starts[*part as usize & ((1 << 17) - 1)] += 1;
                }
                assert!(starts.iter().all(|n| *n < 16), "{}", keys[1]);
            }
        }
    }

    #[test]
    fn two_secrets_give_two_hashes() {
        let all = secrets();
        let hashes: HashSet<u64> = all.iter().map(|s| s.hash(b"a key")).collect();
        assert_eq!(hashes.len(), all.len());
    }

    #[test]
    fn it_gives_up_once() {
        let mut hash = Keyed::default();
        let quick = hash.hash("a key");
        assert_eq!(
            quick,
            Keyed::default().hash("a key"),
            "a thread has one secret"
        );
        assert!(hash.give_up());
        assert_ne!(quick, hash.hash("a key"));
        assert_eq!(hash.hash("a key"), hash.clone().hash("a key"));
        assert!(!hash.give_up());
    }

    #[test]
    fn a_known_secret_can_be_used() {
        let same = |i: u32| known().hash(&format!("{}{i:08}", "\0".repeat(8)));
        assert_eq!(same(1), same(2));
    }
}
