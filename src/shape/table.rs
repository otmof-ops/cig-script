// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! The table a map is past a row: its entries in the order they came,
//! and an index from a key's hash to its entry's place.
//!
//! **The entries** lie in one block, each a key and a value, in the
//! order the keys were put in. That order is the language's promise: a
//! loop, `keys()`, `json.stringify` and printing see it, and a key that
//! is removed and put in again comes last.
//!
//! **A removal** takes the entry out where it lies and leaves a **gap**:
//! an entry with no key (a key is one word that is never null, so a gap
//! costs no room of its own). Nothing behind it moves, so a removal
//! costs the same whatever the map holds. When more than half of the
//! block is gaps, and more than a [`HANDFUL`], the block is closed up
//! once, the entries that are left moving to its front in their order,
//! and the index is given their new places. That costs a step for each
//! place of the block and each bucket of the index, and the removals
//! that made the gaps pay for it: there were more of them than entries
//! moved. A gap at the block's end is no gap: the block ends there.
//!
//! **A place** is where an entry lies in the block, gaps counted. An
//! entry keeps its place until the block is closed up; the place of a
//! gap holds nothing ([`Table::get_index`] gives none there), so a
//! caller that kept a place asks again when the key there is not the one
//! it kept it for, which is what the callers that keep one do. In a
//! table nothing was removed from, an entry's place is its number among
//! the entries, as it always was.
//!
//! **The index** is open addressing with one word a bucket: the high
//! half of the key's hash beside the place of its entry and one, so that
//! a word of zeros is a free bucket and a new index is memory the system
//! hands out zeroed. A lookup starts at the bucket the hash names and
//! walks on; a bucket whose half of the hash differs is passed without a
//! look at any key, so a key that is not there is told from the index
//! alone, nearly always. A bucket that is taken out is closed by moving
//! the ones behind it back where their own start allows, so the index
//! has no marks of removed entries to walk over, and a walk ends at the
//! first free bucket. The index is at most half full, which keeps that
//! walk short: a key that is there is found after one bucket and a half
//! on average at the fullest, one that is not after two and a half.
//!
//! **Room is given back.** An index made for four times the entries it
//! holds, and a block with room for four times its places, are made
//! anew at the removal that finds them so, whether or not it left a gap.
//!
//! **The hash** has a secret that each thread draws at random ([`super::hash`]). A
//! map's keys can come from outside (`json.parse`), and a hash with no secret lets
//! whoever writes the data choose keys that all walk one run of buckets. If keys pile
//! up all the same, the table goes over to the library's SipHash ([`LONG`]).
//!
//! **A method's name is hardly ever a key.** `m.has(k)` calls a function that the map itself
//! holds under `has`, so somebody has to look for one at each call. The table knows whether
//! it was ever given a key of such a name ([`METHODS`]). While it wasn't, nobody looks.

use super::hash::{words, Hashes, Keyed};
use super::{same, Key};
use crate::value::{Text, Value};

/// A bucket that holds nothing.
const FREE: u64 = 0;

/// The buckets a table starts with, and the fewest it goes back to.
const LEAST: usize = 8;

/// Gaps are closed up when they are more than half of the block and more
/// than this many: under it a table's few gaps cost a walk nothing worth
/// a move of the entries.
const HANDFUL: usize = 16;

/// So many buckets from its start a new key's bucket lies at the most. An index is at
/// most half full. In one of four billion keys whose hashes are chance, the longest run
/// is some 115 buckets.
const LONG: usize = 256;

/// The most places a block has: a bucket keeps a place and one in half
/// a word.
const MOST: usize = u32::MAX as usize - 1;

/// The half of a hash a bucket keeps.
#[inline(always)]
fn part(hash: u64) -> u32 {
    (hash >> 32) as u32
}

/// A bucket for the entry at `place` whose key's hash has the part `part`.
#[inline(always)]
fn bucket(part: u32, place: usize) -> u64 {
    (u64::from(part) << 32) | ((place as u64 + 1) & 0xffff_ffff)
}

/// The place a bucket that is not free keeps.
#[inline(always)]
fn place_of(b: u64) -> usize {
    (b as u32).wrapping_sub(1) as usize
}

/// The buckets a table of `n` entries is given: a power of two, and at
/// least twice `n`.
#[inline(always)]
fn buckets_for(n: usize) -> usize {
    n.saturating_mul(2)
        .checked_next_power_of_two()
        .unwrap_or(1 << (usize::BITS - 1))
        .max(LEAST)
}

/// Put a bucket into the first free one from its start on. The index
/// has a free bucket.
#[inline(always)]
fn put(index: &mut [u64], b: u64) {
    let mask = index.len().wrapping_sub(1);
    let mut at = (b >> 32) as usize;
    loop {
        at &= mask;
        match index.get_mut(at) {
            Some(slot) if *slot == FREE => {
                *slot = b;
                return;
            }
            Some(_) => at = at.wrapping_add(1),
            None => return,
        }
    }
}

/// An index of free buckets.
///
/// Its memory comes from the system in pages that are made when they are
/// first touched. A bucket is read before it is written, and a page that is
/// read first is made twice: as the one page of zeros everybody shares, and
/// as its own at the first write. So each is written to here. It was a
/// thousand page faults for the index of a map of 50,000 keys and is half of
/// that, on a virtual machine a tenth of the time such a map takes to fill.
#[inline]
fn free_buckets(buckets: usize) -> Box<[u64]> {
    /// The buckets of the smallest page there is, 4,096 bytes.
    const PAGE: usize = 512;
    let mut index = vec![FREE; buckets].into_boxed_slice();
    if buckets > PAGE {
        for first in index.iter_mut().step_by(PAGE) {
            *first = std::hint::black_box(FREE);
        }
    }
    index
}

/// An index of `buckets` buckets with every bucket of `old`, each as
/// `moved` gives it. A bucket is put again by the part of the hash it
/// keeps: no key is hashed.
#[inline(always)]
fn anew(old: &[u64], buckets: usize, moved: impl Fn(u64) -> u64) -> Box<[u64]> {
    let mut index = free_buckets(buckets);
    for &b in old {
        if b != FREE {
            put(&mut index, moved(b));
        }
    }
    index
}

/// A map's entries past a row. See the module.
pub struct Table<S = Keyed> {
    /// The entries in the order they came; one with no key is a gap. The
    /// last one is never a gap.
    entries: Vec<(Option<Key>, Value)>,
    /// A bucket for each entry that is no gap, and at least as many that
    /// are free. Its length is a power of two.
    index: Box<[u64]>,
    /// How many entries are no gap. There are never more than [`MOST`]. (In four bytes, so that
    /// what follows lies beside it. A block of 88 bytes instead of 80 takes 96 of the allocator's.)
    live: u32,
    /// A key came in that is the name of a method of maps ([`METHODS`]).
    named: bool,
    /// The place of the first entry that is no gap; the block's length
    /// where there is none.
    head: usize,
    hasher: S,
}

/// The names of a map's methods, as `stdlib` has them.
const METHODS: [&str; 12] = [
    "len", "is_empty", "keys", "values", "entries", "has", "get", "set", "remove", "merge", "copy",
    "inc",
];

/// For each length that such a name has, the letters that one begins with, a bit for each.
const FIRST: [u32; 9] = {
    let mut first = [0; 9];
    let mut i = 0;
    while i < METHODS.len() {
        let name = METHODS[i].as_bytes();
        first[name.len()] |= 1 << (name[0] % 32);
        i += 1;
    }
    first
};

/// Whether `key` is one of [`METHODS`]. Asked of each new key, and nearly none gets past
/// its length and its first letter.
#[inline(always)]
fn is_a_methods(key: &str) -> bool {
    #[cold]
    #[inline(never)]
    fn is_one(key: &str) -> bool {
        METHODS.contains(&key)
    }
    let letters = FIRST.get(key.len()).copied().unwrap_or(0);
    let begins = key.as_bytes().first().map_or(0, |b| 1 << (b % 32));
    letters & begins != 0 && is_one(key)
}

impl<S: Hashes + Default> Table<S> {
    /// No entries, with room for `n` before anything grows.
    pub(super) fn with_capacity(n: usize) -> Table<S> {
        Table {
            entries: Vec::with_capacity(n),
            index: free_buckets(buckets_for(n)),
            live: 0,
            head: 0,
            hasher: S::default(),
            named: false,
        }
    }
}

/// What one look for a key says ([`Table::look`]).
enum Look {
    /// It's at this place.
    Here(usize),
    /// The table hasn't got it. Its hash is this.
    Nowhere(u64),
    /// It may lie further on. Its hash is this, or [`UNKNOWN`].
    Further(u64),
}

/// The hash of a key whose hash nobody has worked out. (Of one that has this very hash it's worked
/// out again.)
pub(super) const UNKNOWN: u64 = 0;

impl<S: Hashes> Table<S> {
    /// How many entries.
    #[inline(always)]
    pub(super) fn len(&self) -> usize {
        self.live as usize
    }

    /// How many gaps the block holds.
    #[inline(always)]
    fn gaps(&self) -> usize {
        self.entries.len() - self.len()
    }

    /// The bucket of `key`, whose hash is `hash`, and its entry's place;
    /// or the free bucket the walk ended at, which is where a bucket for
    /// the key goes.
    #[inline(always)]
    fn find(&self, key: &str, hash: u64) -> Result<(usize, usize), usize> {
        let part = part(hash);
        let index = &*self.index;
        let mask = index.len().wrapping_sub(1);
        let mut at = part as usize;
        loop {
            at &= mask;
            let Some(&b) = index.get(at) else {
                return Err(at);
            };
            if b == FREE {
                return Err(at);
            }
            if (b >> 32) as u32 == part {
                let place = place_of(b);
                if let Some((Some(have), _)) = self.entries.get(place) {
                    if same(have, key) {
                        return Ok((at, place));
                    }
                }
            }
            at = at.wrapping_add(1);
        }
    }

    /// One look for `key`, at the bucket where it is if it's in the table, four times of five. If
    /// it isn't, this bucket is mostly free, and that says so.
    ///
    /// Nothing is called for this and nothing gone round, so whoever asks saves no register.
    /// The key is read once, as two words, and these are hashed and compared.
    #[inline(always)]
    fn look(&self, key: &str) -> Look {
        // Written out for either kind, so that the length is asked for once. Shorter and longer
        // ones are left to the walk.
        match key.len() {
            8..=16 => self.look_for(key),
            4..=7 => self.look_for(key),
            _ => Look::Further(UNKNOWN),
        }
    }

    #[inline(always)]
    fn look_for(&self, key: &str) -> Look {
        let (is, len) = (words(key.as_bytes()), key.len());
        let hash = self.hasher.hash_with(is, key);
        let part = part(hash);
        let first = part as usize & self.index.len().wrapping_sub(1);
        let b = self.index.get(first).copied().unwrap_or(FREE);
        if b == FREE {
            return Look::Nowhere(hash);
        }
        if (b >> 32) as u32 == part {
            let place = place_of(b);
            if let Some((Some(have), _)) = self.entries.get(place) {
                if have.len() == len && words(have.as_bytes()) == is {
                    return Look::Here(place);
                }
            }
        }
        Look::Further(hash)
    }

    /// The hash of `key`, which is `known` unless that is [`UNKNOWN`].
    #[inline(always)]
    fn hash_of(&self, key: &str, known: u64) -> u64 {
        match known {
            UNKNOWN => self.hasher.hash(key),
            known => known,
        }
    }

    /// The first free bucket from the start of a hash with the part
    /// `part` on: where a bucket for a key the table does not hold goes.
    #[inline(always)]
    fn room(&self, part: u32) -> usize {
        let index = &*self.index;
        let mask = index.len().wrapping_sub(1);
        let mut at = part as usize;
        loop {
            at &= mask;
            match index.get(at) {
                Some(&b) if b != FREE => at = at.wrapping_add(1),
                _ => return at,
            }
        }
    }

    /// Whether a key came in that is the name of a method of maps. It may be gone again.
    #[inline(always)]
    pub(super) fn has_a_methods_name(&self) -> bool {
        self.named
    }

    /// The place of `key`. A function of its own wherever it is asked
    /// from, as the two below are: the loops of the VM that ask hold no
    /// walk of the index. (Nor does this one: whoever doesn't lie at the
    /// first place is looked for by another.)
    #[inline(never)]
    pub(super) fn get_index_of(&self, key: &str) -> Option<usize> {
        match self.look(key) {
            Look::Here(place) => Some(place),
            Look::Nowhere(_) => None,
            Look::Further(hash) => self.search(key, hash),
        }
    }

    /// [`Table::get_index_of`] behind the first look, which knew this `hash`.
    #[inline(never)]
    fn search(&self, key: &str, hash: u64) -> Option<usize> {
        let hash = self.hash_of(key, hash);
        self.find(key, hash).ok().map(|(_, place)| place)
    }

    /// The value under `key`.
    #[inline(never)]
    pub(super) fn get(&self, key: &str) -> Option<&Value> {
        match self.look(key) {
            Look::Here(place) => self.entries.get(place).map(|(_, value)| value),
            Look::Nowhere(_) => None,
            Look::Further(hash) => self.get_from_further_on(key, hash),
        }
    }

    /// The value under `key`, if one look finds it. Otherwise what [`Table::place_or_put`] wants
    /// to know of the key's hash.
    #[inline(always)]
    pub(super) fn get_at_once(&self, key: &str) -> Result<&Value, u64> {
        match self.look(key) {
            Look::Here(place) => match self.entries.get(place) {
                Some((_, value)) => Ok(value),
                None => Err(UNKNOWN),
            },
            Look::Nowhere(hash) | Look::Further(hash) => Err(hash),
        }
    }

    /// [`Table::get`] behind the first look, which knew this `hash`.
    #[inline(never)]
    fn get_from_further_on(&self, key: &str, hash: u64) -> Option<&Value> {
        let (_, place) = self.find(key, self.hash_of(key, hash)).ok()?;
        self.entries.get(place).map(|(_, value)| value)
    }

    /// The value under `key`, to change it in place.
    #[inline(never)]
    pub(super) fn get_mut(&mut self, key: &str) -> Option<&mut Value> {
        let place = self.get_index_of(key)?;
        self.entries.get_mut(place).map(|(_, value)| value)
    }

    /// The first entry at `place` or behind it, and where that is: a place that a
    /// removed key left is passed over.
    #[inline]
    pub(super) fn entry_from(&self, place: usize) -> Option<(usize, &Key, &Value)> {
        let mut entries = self.entries.iter().enumerate().skip(place);
        entries.find_map(|(at, (key, value))| Some((at, key.as_ref()?, value)))
    }

    /// The entry at `place`; none where a gap is, and none past the end.
    #[inline(always)]
    pub(super) fn get_index(&self, place: usize) -> Option<(&Key, &Value)> {
        match self.entries.get(place) {
            Some((Some(key), value)) => Some((key, value)),
            _ => None,
        }
    }

    /// [`Table::get_index`], the value to change in place.
    #[inline(always)]
    pub(super) fn get_index_mut(&mut self, place: usize) -> Option<(&Key, &mut Value)> {
        match self.entries.get_mut(place) {
            Some((Some(key), value)) => Some((&*key, value)),
            _ => None,
        }
    }

    /// The first entry.
    #[inline]
    pub(super) fn first(&self) -> Option<(&Key, &Value)> {
        self.get_index(self.head)
    }

    /// The last entry: the block never ends with a gap.
    #[inline]
    pub(super) fn last(&self) -> Option<(&Key, &Value)> {
        self.get_index(self.entries.len().checked_sub(1)?)
    }

    /// `key` under `value`: the entry's place, and the value that was
    /// there where the key was. A new key goes at the block's end.
    #[inline(never)]
    pub(super) fn insert_full(&mut self, key: Key, value: Value) -> (usize, Option<Value>) {
        match self.place(&key) {
            Ok(place) => (place, self.replace(place, value)),
            // The walk that did not find the key ended where its bucket
            // goes: nothing is walked twice.
            Err((hash, free)) => (self.push(key, value, hash, free), None),
        }
    }

    /// [`Table::insert_full`] without the place.
    #[inline]
    pub(super) fn insert(&mut self, key: Key, value: Value) -> Option<Value> {
        self.insert_full(key, value).1
    }

    /// [`Table::insert`] for who holds the key and goes on holding it: it is shared only where
    /// it's new.
    #[inline(never)]
    pub(super) fn set(&mut self, key: &Key, value: Value) -> Option<Value> {
        match self.place(key) {
            Ok(place) => self.replace(place, value),
            Err((hash, free)) => {
                self.push(Text::clone(key), value, hash, free);
                None
            }
        }
    }

    /// The place of `key`, which has `first` there from now on if it isn't in the table yet. Its
    /// hash is what [`Table::get_at_once`] said, or [`UNKNOWN`]. (Written out where it's asked:
    /// that's one place, a function of its own.)
    #[inline]
    pub(super) fn place_or_put(&mut self, key: &Key, hash: u64, first: Value) -> usize {
        let hash = self.hash_of(key, hash);
        match self.find(key, hash) {
            Ok((_, place)) => place,
            Err(free) => self.push(Text::clone(key), first, hash, free),
        }
    }

    /// `value` for the one at `place`, which is given back.
    #[inline(always)]
    fn replace(&mut self, place: usize, value: Value) -> Option<Value> {
        let (_, slot) = self.entries.get_mut(place)?;
        Some(std::mem::replace(slot, value))
    }

    /// A key the table does not hold, put at the block's end: its place.
    /// For a caller that knows the key is new (the entries of a row, the
    /// keys of another map), which is not checked.
    #[inline(never)]
    pub(super) fn push_new(&mut self, key: Key, value: Value) -> usize {
        let hash = self.hasher.hash(&key);
        let free = self.room(part(hash));
        self.push(key, value, hash, free)
    }

    /// The place of `key`; or its hash, and the free bucket that is for it.
    #[inline(always)]
    fn place(&self, key: &str) -> Result<usize, (u64, usize)> {
        let hash = self.hasher.hash(key);
        match self.find(key, hash) {
            Ok((_, place)) => Ok(place),
            Err(free) => Err((hash, free)),
        }
    }

    /// The entry at the block's end, and its bucket at `free`, the free
    /// bucket a walk from its start ended at.
    #[inline(always)]
    fn push(&mut self, key: Key, value: Value, hash: u64, free: usize) -> usize {
        let (mut hash, mut free) = (hash, free);
        if self.entries.len() >= MOST || (self.len() + 1) * 2 > self.index.len() {
            self.widen();
            free = self.room(part(hash));
        }
        let far = free.wrapping_sub(part(hash) as usize) & (self.index.len() - 1);
        if far > LONG && self.hasher.give_up() {
            self.hash_all_again();
            hash = self.hasher.hash(&key);
            free = self.room(part(hash));
        }
        let place = self.entries.len();
        self.named |= is_a_methods(&key);
        self.entries.push((Some(key), value));
        self.live += 1;
        if let Some(slot) = self.index.get_mut(free) {
            *slot = bucket(part(hash), place);
        }
        place
    }

    /// An index by the hash that the table has now.
    #[cold]
    #[inline(never)]
    fn hash_all_again(&mut self) {
        let mut index = free_buckets(self.index.len());
        for (place, (key, _)) in self.entries.iter().enumerate() {
            if let Some(key) = key {
                put(&mut index, bucket(part(self.hasher.hash(key)), place));
            }
        }
        self.index = index;
    }

    /// Room for one entry more: an index twice the size where this one
    /// would be more than half full, and the block closed up where it
    /// has as many places as a bucket can name.
    #[cold]
    #[inline(never)]
    fn widen(&mut self) {
        if self.entries.len() >= MOST {
            self.close_up();
            assert!(
                self.entries.len() < MOST,
                "a map holds no more than {MOST} entries"
            );
        }
        if (self.len() + 1) * 2 > self.index.len() {
            self.index = anew(&self.index, buckets_for(self.len() + 1), |b| b);
        }
    }

    /// Take `key` out: its value. The entries behind it stay where they
    /// are, and the place is a gap from here on.
    #[inline(never)]
    pub(super) fn remove(&mut self, key: &str) -> Option<Value> {
        let (at, place) = self.find(key, self.hasher.hash(key)).ok()?;
        let (gone, value) = self.entries.get_mut(place)?;
        let value = std::mem::replace(value, Value::Null);
        *gone = None;
        self.live -= 1;
        self.free(at);
        // The block does not end with a gap, and `head` is no gap.
        while matches!(self.entries.last(), Some((None, _))) {
            self.entries.pop();
        }
        while matches!(self.entries.get(self.head), Some((None, _))) {
            self.head += 1;
        }
        self.head = self.head.min(self.entries.len());
        let gaps = self.gaps();
        if gaps > self.len() && gaps > HANDFUL {
            self.close_up();
        } else if self.roomy() {
            self.give_back();
        }
        Some(value)
    }

    /// Free the bucket at `at`, and move back each bucket behind it that
    /// its own start lets lie there, so that every walk from a start to
    /// its bucket still meets no free one.
    #[inline]
    fn free(&mut self, at: usize) {
        let index = &mut *self.index;
        let mask = index.len().wrapping_sub(1);
        let (mut hole, mut next) = (at, at.wrapping_add(1) & mask);
        while let Some(&b) = index.get(next) {
            if b == FREE {
                break;
            }
            let start = (b >> 32) as usize & mask;
            // How far `b` lies from its start, and how far behind the
            // hole: it may move back when the hole is not before its start.
            if (next.wrapping_sub(start) & mask) >= (next.wrapping_sub(hole) & mask) {
                if let Some(slot) = index.get_mut(hole) {
                    *slot = b;
                }
                hole = next;
            }
            next = next.wrapping_add(1) & mask;
        }
        if let Some(slot) = index.get_mut(hole) {
            *slot = FREE;
        }
    }

    /// Whether the index was made for four times the entries there are.
    #[inline(always)]
    fn sparse(&self) -> bool {
        buckets_for(self.len()) * 4 <= self.index.len()
    }

    /// Whether the index, or the block's room, is four times what the
    /// entries need.
    #[inline(always)]
    fn roomy(&self) -> bool {
        self.sparse() || self.entries.capacity() / 4 > self.entries.len().max(LEAST)
    }

    /// Close the gaps: the entries that are left move to the front of
    /// the block in their order, and each bucket is given its entry's new
    /// place. Room far past what is left is given back.
    #[cold]
    #[inline(never)]
    fn close_up(&mut self) {
        if self.gaps() > 0 {
            let to = self.closed();
            let moved = |b: u64| {
                let place = to.get(place_of(b)).copied().unwrap_or(0);
                bucket(part(b), place as usize)
            };
            if self.sparse() {
                self.index = anew(&self.index, buckets_for(self.len()), moved);
            } else {
                for b in self.index.iter_mut().filter(|b| **b != FREE) {
                    *b = moved(*b);
                }
            }
            self.entries.retain(|(key, _)| key.is_some());
            self.head = 0;
        }
        self.give_back();
    }

    /// The place each place of the block has once its gaps are closed.
    fn closed(&self) -> Vec<u32> {
        let mut next = 0u32;
        self.entries
            .iter()
            .map(|(key, _)| {
                let place = next;
                next += u32::from(key.is_some());
                place
            })
            .collect()
    }

    /// An index and a block with room for what there is, where either
    /// has four times that. The places stay.
    #[cold]
    #[inline(never)]
    fn give_back(&mut self) {
        if self.sparse() {
            self.index = anew(&self.index, buckets_for(self.len()), |b| b);
        }
        if self.entries.capacity() / 4 > self.entries.len().max(LEAST) {
            self.entries.shrink_to((self.entries.len() * 2).max(LEAST));
        }
    }

    /// Every entry, first to last.
    #[inline]
    pub(super) fn iter(&self) -> Iter<'_> {
        Iter {
            entries: self.entries.get(self.head..).unwrap_or_default().iter(),
            left: self.len(),
        }
    }

    /// Every entry, its value to change in place.
    #[inline]
    pub(super) fn iter_mut(&mut self) -> IterMut<'_> {
        IterMut {
            left: self.len(),
            entries: self
                .entries
                .get_mut(self.head..)
                .unwrap_or_default()
                .iter_mut(),
        }
    }

    /// What lies in the table as it lies there: each value with its key, and with none where an
    /// entry went.
    pub(super) fn as_it_lies(&self) -> &[(Option<Key>, Value)] {
        &self.entries
    }

    /// The same, taken out. Nothing can be asked of the table after that.
    pub(super) fn is_emptied(&mut self) -> Vec<(Option<Key>, Value)> {
        std::mem::take(&mut self.entries)
    }

    /// How much memory it has for its entries, about: most keys of a table are short, and nobody
    /// else's.
    pub(super) fn weighs(&self) -> usize {
        const A_KEY: usize = 48;
        let own = self.entries.capacity() * size_of::<(Option<Key>, Value)>();
        own + self.len() * A_KEY + size_of_val(&*self.index)
    }

    /// Every entry, the table given up: in their order.
    pub(super) fn into_entries(self) -> impl Iterator<Item = (Key, Value)> {
        self.entries
            .into_iter()
            .filter_map(|(key, value)| Some((key?, value)))
    }
}

impl<S: Hashes + Clone> Clone for Table<S> {
    /// The same entries in the same order, with no gap: the keys are
    /// shared, and none is hashed.
    fn clone(&self) -> Table<S> {
        let (entries, index) = if self.gaps() == 0 {
            (self.entries.clone(), self.index.clone())
        } else {
            let to = self.closed();
            let moved = |b: u64| {
                let place = to.get(place_of(b)).copied().unwrap_or(0);
                bucket(part(b), place as usize)
            };
            let mut entries = Vec::with_capacity(self.len());
            entries.extend(self.iter().map(|(k, v)| (Some(Key::clone(k)), v.clone())));
            (entries, anew(&self.index, buckets_for(self.len()), moved))
        };
        Table {
            entries,
            index,
            live: self.live,
            head: 0,
            hasher: self.hasher.clone(),
            named: self.named,
        }
    }
}

/// A walk of a table's entries, first to last, gaps passed over.
#[derive(Clone)]
pub(super) struct Iter<'a> {
    entries: std::slice::Iter<'a, (Option<Key>, Value)>,
    /// How many entries the walk has yet to give.
    left: usize,
}

impl<'a> Iterator for Iter<'a> {
    type Item = (&'a Key, &'a Value);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let (Some(key), value) = self.entries.next()? {
                self.left -= 1;
                return Some((key, value));
            }
        }
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.left, Some(self.left))
    }

    #[inline]
    fn fold<B, F: FnMut(B, Self::Item) -> B>(self, init: B, mut f: F) -> B {
        self.entries.fold(init, |acc, (key, value)| match key {
            Some(key) => f(acc, (key, value)),
            None => acc,
        })
    }
}

impl ExactSizeIterator for Iter<'_> {
    #[inline]
    fn len(&self) -> usize {
        self.left
    }
}

impl DoubleEndedIterator for Iter<'_> {
    #[inline]
    fn next_back(&mut self) -> Option<Self::Item> {
        loop {
            if let (Some(key), value) = self.entries.next_back()? {
                self.left -= 1;
                return Some((key, value));
            }
        }
    }
}

/// [`Iter`], each value to change in place.
pub(super) struct IterMut<'a> {
    entries: std::slice::IterMut<'a, (Option<Key>, Value)>,
    left: usize,
}

impl<'a> Iterator for IterMut<'a> {
    type Item = (&'a Key, &'a mut Value);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let (Some(key), value) = self.entries.next()? {
                self.left -= 1;
                return Some((&*key, value));
            }
        }
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.left, Some(self.left))
    }
}

impl ExactSizeIterator for IterMut<'_> {
    #[inline]
    fn len(&self) -> usize {
        self.left
    }
}

#[cfg(test)]
impl<S: Hashes> Table<S> {
    /// How many places the block has, gaps counted, and how many of them
    /// are gaps: what the tests hold a table's places to.
    pub(super) fn block(&self) -> (usize, usize) {
        (self.entries.len(), self.gaps())
    }

    /// How many buckets the index has, and how many places the block
    /// has room for.
    pub(super) fn rooms(&self) -> (usize, usize) {
        (self.index.len(), self.entries.capacity())
    }

    /// Close the gaps now, however few: for the tests, which close them
    /// up at every step a history has.
    pub(super) fn close_up_now(&mut self) {
        self.close_up();
    }

    /// What holds of a table whatever was done to it, or the first
    /// thing that does not.
    pub(super) fn sound(&self) -> Result<(), String> {
        let buckets = self.index.len();
        if !buckets.is_power_of_two() || buckets < LEAST {
            return Err(format!("an index of {buckets} buckets"));
        }
        if self.len() * 2 > buckets {
            return Err(format!("{} entries in {buckets} buckets", self.len()));
        }
        let live = self.entries.iter().filter(|(k, _)| k.is_some()).count();
        if live != self.len() {
            return Err(format!("{live} entries counted as {}", self.len()));
        }
        if matches!(self.entries.last(), Some((None, _))) {
            return Err("the block ends with a gap".to_string());
        }
        let first = self.entries.iter().position(|(k, _)| k.is_some());
        if first.unwrap_or(self.entries.len()) != self.head {
            return Err(format!(
                "the first entry is at {first:?}, not {}",
                self.head
            ));
        }
        let mask = buckets - 1;
        let mut named = vec![false; self.entries.len()];
        for (at, &b) in self.index.iter().enumerate() {
            if b == FREE {
                continue;
            }
            let place = place_of(b);
            let Some((Some(key), _)) = self.entries.get(place) else {
                return Err(format!(
                    "bucket {at} names place {place}, which holds no entry"
                ));
            };
            if std::mem::replace(&mut named[place], true) {
                return Err(format!("two buckets name place {place}"));
            }
            if part(self.hasher.hash(key)) != part(b) {
                return Err(format!("bucket {at} keeps another hash than its key's"));
            }
            // A walk from the key's start reaches its bucket.
            let mut walk = part(b) as usize & mask;
            while walk != at {
                if self.index[walk] == FREE {
                    return Err(format!("a free bucket before bucket {at}, from its start"));
                }
                walk = (walk + 1) & mask;
            }
        }
        match named.iter().filter(|named| **named).count() == self.len() {
            true => Ok(()),
            false => Err("an entry no bucket names".to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::hash::{BuildHasher, Hasher, RandomState};

    /// Whoever writes by a key has one search for the key and its place, and shares the text
    /// only where it's new.
    #[test]
    fn a_key_is_put_where_it_was_looked_for() {
        let mut t = Table::<Keyed>::with_capacity(0);
        let key = Key::from("customer 7");
        assert_eq!(t.place_or_put(&key, UNKNOWN, Value::Null), 0);
        assert_eq!(t.place_or_put(&key, UNKNOWN, Value::Int(1)), 0);
        assert!(matches!(t.get(&key), Some(Value::Null)));
        assert!(matches!(t.set(&key, Value::Int(2)), Some(Value::Null)));
        assert!(t.set(&Key::from("other"), Value::Int(3)).is_none());
        assert!(matches!(t.set(&key, Value::Int(4)), Some(Value::Int(2))));
        assert!(matches!(t.get("other"), Some(Value::Int(3))));
        assert_eq!(t.len(), 2);
        t.sound().expect("sound");
    }

    /// One look finds most keys, and half of those that the table hasn't got it knows to be nowhere.
    /// Of the others it says the hash, with which they are put where they belong.
    #[test]
    fn one_look_is_mostly_enough() {
        let name = |n: usize| Key::from(format!("{}{n}", ["k", "word ", "longer key "][n % 3]));
        let mut t = Table::<Keyed>::with_capacity(0);
        for n in 0..1000 {
            let key = name(n);
            let Err(hash) = t.get_at_once(&key) else {
                panic!("{n} is there already");
            };
            assert_eq!(t.place_or_put(&key, hash, Value::Int(n as i64)), n);
        }
        t.sound().expect("sound");
        let (mut here, mut nowhere) = (0, 0);
        for n in 0..2000 {
            let key = name(n);
            let hash = t.hasher.hash(&key);
            let found = t.find(&key, hash).ok().map(|(_, place)| place);
            assert_eq!(found, (n < 1000).then_some(n));
            assert_eq!(t.get_index_of(&key), found);
            match t.look(&key) {
                Look::Here(place) => {
                    assert_eq!(found, Some(place));
                    here += 1;
                }
                Look::Nowhere(said) => {
                    assert_eq!((found, said), (None, hash));
                    nowhere += 1;
                }
                Look::Further(said) => assert!(said == hash || said == UNKNOWN),
            }
        }
        // Three of four have their first bucket, and half of the buckets or more are free.
        assert!(here > 600 && nowhere > 400, "{here} and {nowhere}");
    }

    /// A hash a test chooses, so that keys meet in the index the way the
    /// test wants, the same in every run.
    #[derive(Clone, Copy, Default)]
    struct Chosen(u8);

    /// The same hash for every key: one run of buckets, and every key
    /// told from the others by the keys alone.
    const ONE: u8 = 0;
    /// Seven hashes: seven starts side by side, in runs that grow into
    /// one another.
    const SEVEN: u8 = 1;
    /// Four hashes that start at the index's last buckets, whatever its
    /// size: every walk goes round its end.
    const END: u8 = 2;
    /// Hashes that differ and start at one bucket in an index of up to
    /// 256: one run, and a key told from the others by the index alone.
    const RUN: u8 = 3;
    /// Hashes that spread.
    const SPREAD: u8 = 4;

    struct Sum(u8, u64);

    /// Two keys may have one hash and be alike in all but one word of them, or in all but their
    /// length. One look tells them from each other, as the walk does.
    #[test]
    fn one_look_tells_keys_of_one_hash_from_each_other() {
        let mut keys: Vec<String> = (4..=17).map(|n| "a".repeat(n)).collect();
        for key in [
            "order 1",
            "order 2",
            "customer 1",
            "customer 2",
            "Customer 1",
        ] {
            keys.push(key.to_string());
        }
        for there in &keys {
            let mut t = Table {
                hasher: Chosen(ONE),
                ..Table::with_capacity(0)
            };
            t.insert(Key::from(there.as_str()), Value::Null);
            for key in &keys {
                let (is, said) = (key == there, format!("{key} where {there} is"));
                assert_eq!(t.get(key).is_some(), is, "{said}");
                assert_eq!(t.get_index_of(key), is.then_some(0), "{said}");
                assert_eq!(t.get_at_once(key).is_ok(), is && key.len() <= 16, "{said}");
            }
        }
    }

    /// How many pages the system has made for this thread.
    #[cfg(target_os = "linux")]
    fn pages_made() -> u64 {
        let stat = std::fs::read_to_string("/proc/thread-self/stat").unwrap();
        let (_, behind_its_name) = stat.rsplit_once(')').unwrap();
        let mut words = behind_its_name.split_whitespace();
        words.nth(7).unwrap().parse().unwrap()
    }

    #[test]
    #[cfg(target_pointer_width = "64")]
    fn a_table_is_no_larger_than_its_block() {
        assert_eq!(size_of::<Table>(), 80);
    }

    #[test]
    fn it_knows_whether_a_key_is_a_methods_name() {
        let map = Value::map(Default::default());
        let mut names: Vec<&str> = crate::stdlib::method_names(&map).collect();
        names.sort_unstable();
        let mut known = METHODS;
        known.sort_unstable();
        assert_eq!(names, known);
        for name in names {
            let mut t: Table = filled(40);
            assert!(!t.has_a_methods_name());
            t.insert(Key::from(name), Value::Null);
            assert!(t.has_a_methods_name(), "{name}");
            assert!(t.clone().has_a_methods_name(), "{name}, in a copy");
        }
        let mut t: Table = filled(40);
        for other in [
            "", "le", "Len", "lens", "is_emptx", "has ", "hat", "removed", "sort", "\u{8}as",
        ] {
            t.insert(Key::from(other), Value::Null);
        }
        assert!(!t.has_a_methods_name());
        t.push_new(Key::from("inc"), Value::Null);
        assert!(t.has_a_methods_name());
    }

    #[test]
    fn keys_that_pile_up_are_hashed_another_way() {
        let mut t = Table {
            hasher: crate::shape::hash::known(),
            ..Table::with_capacity(0)
        };
        // For the hash that this secret gives they are all the same.
        let key = |i: usize| Key::from(format!("{}{i:08}", "\0".repeat(8)).as_str());
        for i in 0..5_000 {
            t.insert(key(i), Value::Int(i as i64));
            assert_eq!(matches!(t.hasher, Keyed::Strong(_)), i > LONG, "{i}");
            if i % 97 == 0 || i.abs_diff(LONG) < 3 {
                t.sound().unwrap();
            }
        }
        // One that was taken out before and put in again is where it belongs.
        for i in (0..5_000).step_by(3) {
            assert!(t.remove(&key(i)).is_some());
            t.insert(key(i), Value::Int(-1));
        }
        t.sound().unwrap();
        assert!((0..5_000).all(|i| t.get(&key(i)).is_some()));
        assert!(t.get(&key(5_000)).is_none());
        let copy = t.clone();
        copy.sound().unwrap();
        assert_eq!(copy.len(), 5_000);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_page_of_a_new_index_is_made_once() {
        const BUCKETS: usize = 1 << 17;
        let pages = (BUCKETS * size_of::<u64>() / 4096) as u64;
        let before = pages_made();
        let mut index = free_buckets(BUCKETS);
        for n in 0..BUCKETS / 2 {
            put(&mut index, bucket((n as u32).wrapping_mul(0x9e37_79b9), n));
        }
        // Fewer where the system's pages are larger. Read before it is
        // written, each would be made twice.
        let made = pages_made() - before;
        assert!(made < pages + pages / 4, "{made} times for {pages} pages");
    }

    impl BuildHasher for Chosen {
        type Hasher = Sum;

        fn build_hasher(&self) -> Sum {
            Sum(self.0, 0)
        }
    }

    impl Hasher for Sum {
        fn write(&mut self, bytes: &[u8]) {
            for b in bytes {
                self.1 = self.1.wrapping_mul(1_000_003).wrapping_add(u64::from(*b));
            }
        }

        fn finish(&self) -> u64 {
            let part = match self.0 {
                ONE => 7,
                SEVEN => self.1 % 7,
                END => 0xffff_fffc + self.1 % 4,
                RUN => (self.1 << 8) & 0xffff_ffff,
                _ => (self.1 ^ (self.1 >> 29)) & 0xffff_ffff,
            };
            part << 32
        }
    }

    fn chosen(how: u8) -> Table<Chosen> {
        Table {
            hasher: Chosen(how),
            ..Table::with_capacity(0)
        }
    }

    fn key(i: usize) -> Key {
        Key::from(format!("k{i}"))
    }

    fn int(value: &Value) -> i64 {
        match value {
            Value::Int(n) => *n,
            _ => panic!("a value that is no int"),
        }
    }

    /// A key under a number: its place, and the number it had.
    fn set<S: Hashes>(t: &mut Table<S>, i: usize, value: i64) -> (usize, Option<i64>) {
        let (place, old) = t.insert_full(key(i), Value::Int(value));
        (place, old.as_ref().map(int))
    }

    /// `n` keys, `k0` on, each under its number.
    fn filled<S: Hashes + Default>(n: usize) -> Table<S> {
        let mut t = Table::with_capacity(0);
        for i in 0..n {
            assert_eq!(t.insert_full(key(i), Value::Int(i as i64)).0, i);
        }
        t
    }

    /// The keys a table holds, in its order.
    fn keys<S: Hashes>(t: &Table<S>) -> Vec<String> {
        t.iter().map(|(k, _)| k.to_string()).collect()
    }

    /// The table reads as `model` every way it is read, and is sound.
    fn reads_as<S: Hashes>(t: &Table<S>, model: &[(String, i64)], after: &str) {
        if let Err(what) = t.sound() {
            panic!("{after}: {what}");
        }
        assert_eq!(t.len(), model.len(), "{after}: len");
        let walked: Vec<(String, i64)> = t.iter().map(|(k, v)| (k.to_string(), int(v))).collect();
        assert_eq!(walked, model, "{after}: the walk");
        assert_eq!(t.iter().len(), model.len(), "{after}: the walk's length");
        assert_eq!(t.iter().fold(0, |n, _| n + 1), model.len(), "{after}: fold");
        let mut back: Vec<String> = t.iter().rev().map(|(k, _)| k.to_string()).collect();
        back.reverse();
        assert_eq!(back, keys(t), "{after}: the walk from the end");
        let (block, gaps) = t.block();
        assert_eq!(block - gaps, model.len(), "{after}: the block");
        let mut before = None;
        for (number, (k, v)) in model.iter().enumerate() {
            let Some(place) = t.get_index_of(k) else {
                panic!("{after}: {k} is not found");
            };
            assert!(before < Some(place), "{after}: {k}'s place does not rise");
            before = Some(place);
            if gaps == 0 {
                assert_eq!(place, number, "{after}: {k}'s place with no gap");
            }
            let (have, value) = t.get_index(place).expect("an entry at its place");
            assert_eq!(
                (&**have, int(value)),
                (k.as_str(), *v),
                "{after}: at {place}"
            );
            assert_eq!(t.get(k).map(int), Some(*v), "{after}: {k}");
        }
        let entries = (0..block + 2).filter(|place| t.get_index(*place).is_some());
        assert_eq!(
            entries.count(),
            model.len(),
            "{after}: a gap reads as an entry"
        );
        let ends = |e: Option<(&Key, &Value)>| e.map(|(k, v)| (k.to_string(), int(v)));
        assert_eq!(ends(t.first()), model.first().cloned(), "{after}: first");
        assert_eq!(ends(t.last()), model.last().cloned(), "{after}: last");
        assert!(t.get_index_of("absent").is_none() && t.get("k").is_none());
    }

    /// Numbers that look random, the same in every run.
    struct Numbers(u64);

    impl Numbers {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) as usize % n.max(1)
        }
    }

    /// What the histories met, so that one that stopped meeting a case
    /// fails.
    #[derive(Default)]
    struct Met {
        put: u64,
        again: u64,
        taken: u64,
        absent: u64,
        closed: u64,
        closed_now: u64,
        given_back: u64,
        copies: u64,
        emptied: u64,
    }

    /// One history: `steps` changes to a table and to a list that says
    /// what it holds, the table read whole after each.
    fn history<S: Hashes + Clone>(
        mut t: Table<S>,
        seed: u64,
        steps: usize,
        pool: usize,
        met: &mut Met,
    ) {
        let mut rng = Numbers(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        let mut model: Vec<(String, i64)> = Vec::new();
        let take = |t: &mut Table<S>, model: &mut Vec<(String, i64)>, name: &str, met: &mut Met| {
            let at = model.iter().position(|(k, _)| k == name);
            let places = |t: &Table<S>, model: &[(String, i64)]| -> Vec<Option<usize>> {
                model.iter().map(|(k, _)| t.get_index_of(k)).collect()
            };
            let want = at.map(|at| model.remove(at).1);
            let (before, rooms) = (places(t, model), t.rooms());
            assert_eq!(t.remove(name).as_ref().map(int), want, "remove {name}");
            met.taken += u64::from(want.is_some());
            met.absent += u64::from(want.is_none());
            met.closed += u64::from(places(t, model) != before);
            met.given_back += u64::from(t.rooms().0 < rooms.0 || t.rooms().1 < rooms.1);
            met.emptied += u64::from(want.is_some() && model.is_empty());
        };
        for step in 0..steps {
            let name = format!("k{}", rng.below(pool));
            let value = step as i64;
            let what = rng.below(100);
            match what {
                0..=39 => {
                    let had = model.iter().position(|(k, _)| *k == name);
                    let place = t.get_index_of(&name);
                    let (at, old) = match (what < 4 && had.is_none(), t.block().0) {
                        (true, end) => (t.push_new(Key::from(name.as_str()), Value::Int(value)), {
                            assert_eq!(t.get_index_of(&name), Some(end), "a new key's place");
                            None
                        }),
                        (false, _) => t.insert_full(Key::from(name.as_str()), Value::Int(value)),
                    };
                    match had {
                        Some(had) => {
                            assert_eq!(Some(at), place, "a key that is there keeps its place");
                            assert_eq!(old.as_ref().map(int), Some(model[had].1));
                            model[had].1 = value;
                            met.again += 1;
                        }
                        None => {
                            assert!(old.is_none() && t.last().is_some_and(|(k, _)| **k == *name));
                            model.push((name, value));
                            met.put += 1;
                        }
                    }
                }
                40..=69 => take(&mut t, &mut model, &name, met),
                70..=79 => {
                    // A run of removals: from the front, from the end, or
                    // every other one, the table read after each.
                    for _ in 0..rng.below(model.len() + 1) {
                        let at = match what {
                            70..=73 => 0,
                            74..=76 => model.len().saturating_sub(1),
                            _ => rng.below(model.len()),
                        };
                        let Some((name, _)) = model.get(at).cloned() else {
                            break;
                        };
                        take(&mut t, &mut model, &name, met);
                        reads_as(&t, &model, &format!("seed {seed}, step {step}, in a run"));
                    }
                }
                80..=85 => {
                    t.close_up_now();
                    assert_eq!(t.block(), (model.len(), 0), "closed up");
                    met.closed_now += 1;
                }
                86..=90 => {
                    let copy = t.clone();
                    assert_eq!(copy.block(), (model.len(), 0), "a copy has no gap");
                    reads_as(&t, &model, &format!("seed {seed}, step {step}, copied"));
                    // Half the time the history goes on with the copy.
                    if what % 2 == 0 {
                        t = copy;
                    } else {
                        reads_as(
                            &copy,
                            &model,
                            &format!("seed {seed}, step {step}, the copy"),
                        );
                    }
                    met.copies += 1;
                }
                91..=94 => {
                    if let Some(slot) = t.get_mut(&name) {
                        *slot = Value::Int(value);
                    }
                    if let Some(at) = t.get_index_of(&name) {
                        assert!(t.get_index_mut(at).is_some_and(|(k, _)| **k == *name));
                    }
                    if let Some(entry) = model.iter_mut().find(|(k, _)| *k == name) {
                        entry.1 = value;
                    }
                }
                95..=97 => {
                    assert_eq!(t.iter_mut().len(), model.len());
                    for ((have, slot), (k, v)) in t.iter_mut().zip(model.iter_mut()) {
                        assert_eq!(**have, **k);
                        *v += 1;
                        *slot = Value::Int(*v);
                    }
                }
                _ => {
                    let all: Vec<(String, i64)> = t
                        .clone()
                        .into_entries()
                        .map(|(k, v)| (k.to_string(), int(&v)))
                        .collect();
                    assert_eq!(all, model, "the entries of a table given up");
                }
            }
            reads_as(
                &t,
                &model,
                &format!("seed {seed}, step {step}, case {what}"),
            );
        }
    }

    #[test]
    fn a_table_reads_as_its_entries_after_every_change_whatever_the_hash() {
        for how in [ONE, SEVEN, END, RUN, SPREAD] {
            let mut met = Met::default();
            for seed in 0..24 {
                let pool = [12, 40, 90][seed as usize % 3];
                history(chosen(how), seed, 300, pool, &mut met);
            }
            let Met {
                put,
                again,
                taken,
                absent,
                closed,
                closed_now,
                given_back,
                copies,
                emptied,
            } = met;
            let all = [
                put, again, taken, absent, closed, closed_now, given_back, copies, emptied,
            ];
            assert!(
                put > 500 && again > 300 && taken > 2_000 && absent > 300 && closed > 5,
                "hash {how}: {all:?}"
            );
            assert!(
                closed_now > 60 && given_back > 20 && copies > 200 && emptied > 20,
                "hash {how}: {all:?}"
            );
        }
    }

    #[test]
    fn a_table_reads_as_its_entries_under_the_hash_a_map_has() {
        let mut met = Met::default();
        for seed in 0..6 {
            let pool = [60, 200, 500][seed as usize % 3];
            history(
                Table::<RandomState>::with_capacity(0),
                seed,
                1_000,
                pool,
                &mut met,
            );
        }
        assert!(
            met.closed > 5 && met.given_back > 5 && met.put > 1_000,
            "{}",
            met.closed
        );
    }

    #[test]
    fn a_removal_leaves_a_gap_that_is_no_entry() {
        let mut t: Table = filled(40);
        assert_eq!(t.remove("k5").as_ref().map(int), Some(5));
        assert!(t.remove("k5").is_none(), "a key is taken out once");
        assert_eq!((t.len(), t.block()), (39, (40, 1)));
        assert!(t.get_index(5).is_none() && t.get_index_mut(5).is_none());
        assert_eq!(
            (t.iter().len(), t.iter().count(), t.iter().rev().count()),
            (39, 39, 39)
        );
        assert_eq!(t.iter_mut().count(), 39);
        assert!(!keys(&t).contains(&"k5".to_string()));
        // The entries behind it lie where they lay.
        assert_eq!(t.get_index_of("k6"), Some(6));
        assert_eq!(t.get_index_of("k39"), Some(39));
        // A gap at either end is none the block keeps or a walk starts at.
        t.remove("k39");
        t.remove("k0");
        assert_eq!((t.len(), t.block()), (37, (39, 2)));
        assert_eq!(t.first().map(|(k, _)| &**k), Some("k1"));
        assert_eq!(t.last().map(|(k, _)| &**k), Some("k38"));
        assert_eq!(t.sound(), Ok(()));
    }

    #[test]
    fn a_key_put_in_again_comes_last_at_a_new_place() {
        let mut t: Table = filled(40);
        t.remove("k5");
        assert_eq!(set(&mut t, 5, -5), (40, None));
        assert_eq!(t.get_index_of("k5"), Some(40));
        assert_eq!(keys(&t).last().map(String::as_str), Some("k5"));
        assert!(t.get_index(5).is_none(), "the place it had is a gap still");
        assert_eq!((t.len(), t.block()), (40, (41, 1)));
        // The last key taken out and put in again: the same place, since
        // the block ended before it.
        t.remove("k5");
        assert_eq!(t.insert_full(key(5), Value::Int(5)).0, 40);
        // The first key: the gap it leaves in front of the others is not
        // where it goes.
        t.remove("k0");
        assert_eq!(set(&mut t, 0, 0), (41, None));
        assert_eq!(t.first().map(|(k, _)| &**k), Some("k1"));
        assert_eq!(t.last().map(|(k, _)| &**k), Some("k0"));
        assert_eq!(keys(&t).len(), 40);
        assert_eq!(t.sound(), Ok(()));
    }

    #[test]
    fn the_gaps_are_closed_up_when_more_than_half_and_more_than_a_handful() {
        // A hundred entries: the 51st gap among them is more than the 49
        // entries left.
        let mut t: Table = filled(100);
        for i in 1..=50 {
            t.remove(&format!("k{i}"));
        }
        assert_eq!(t.block(), (100, 50), "as many gaps as entries");
        assert_eq!(t.get_index_of("k99"), Some(99));
        t.remove("k51");
        assert_eq!(t.block(), (49, 0), "one gap more");
        assert_eq!(t.get_index_of("k0"), Some(0));
        assert_eq!(t.get_index_of("k52"), Some(1));
        assert_eq!(t.get_index_of("k99"), Some(48));
        assert_eq!(t.sound(), Ok(()));
        // Twenty entries: sixteen gaps are more than half and no more
        // than a handful.
        let mut t: Table = filled(20);
        for i in 1..=HANDFUL {
            t.remove(&format!("k{i}"));
        }
        assert_eq!(t.block(), (20, HANDFUL));
        t.remove("k17");
        assert_eq!(t.block(), (3, 0));
        assert_eq!(keys(&t), ["k0", "k18", "k19"]);
        assert_eq!(t.sound(), Ok(()));
    }

    #[test]
    fn closing_up_into_a_smaller_index_gives_each_bucket_its_new_place() {
        // Room for a thousand is 2,048 buckets, which is four times what
        // 256 entries are given. The removal that leaves 256 is also the
        // one that makes the gaps more than the entries: the block is
        // closed up and the index made anew in one.
        let mut t: Table = Table::with_capacity(1_000);
        for i in 0..513 {
            assert_eq!(set(&mut t, i, i as i64), (i, None));
        }
        for i in 1..=256 {
            t.remove(&format!("k{i}"));
        }
        assert_eq!((t.block(), t.rooms().0), ((513, 256), 2_048));
        t.remove("k257");
        assert_eq!((t.block(), t.rooms().0), ((256, 0), 512));
        assert_eq!(t.sound(), Ok(()));
        assert_eq!(t.get_index_of("k0"), Some(0));
        for (number, i) in (258..513).enumerate() {
            let name = format!("k{i}");
            assert_eq!(t.get_index_of(&name), Some(number + 1), "{name}");
            assert_eq!(t.get(&name).map(int), Some(i as i64), "{name}");
        }
    }

    #[test]
    fn a_place_kept_across_a_closing_up_holds_another_key_or_none() {
        let mut t: Table = filled(100);
        let kept: Vec<(String, usize)> = (52..100)
            .map(|i| {
                (
                    format!("k{i}"),
                    t.get_index_of(&format!("k{i}")).expect("a place"),
                )
            })
            .collect();
        for i in 1..=51 {
            t.remove(&format!("k{i}"));
        }
        for (name, place) in kept {
            assert!(
                t.get_index(place).is_none_or(|(k, _)| **k != *name),
                "{name} at {place}"
            );
            let now = t.get_index_of(&name).expect("the key is there");
            assert_eq!(t.get_index(now).map(|(k, _)| &**k), Some(name.as_str()));
            assert_eq!(t.get(&name).map(int), name[1..].parse().ok());
        }
    }

    #[test]
    fn two_keys_of_one_hash_are_two_entries() {
        let mut t = chosen(ONE);
        for i in 0..30 {
            assert_eq!(set(&mut t, i, i as i64), (i, None));
        }
        assert_eq!(t.len(), 30);
        for i in 0..30 {
            assert_eq!(t.get(&format!("k{i}")).map(int), Some(i as i64));
        }
        assert!(t.get("k30").is_none() && t.remove("k30").is_none());
        assert_eq!(t.remove("k7").as_ref().map(int), Some(7));
        assert!(t.get("k7").is_none());
        assert_eq!(t.get("k8").map(int), Some(8));
        assert_eq!(t.insert_full(key(8), Value::Int(-8)).0, 8);
        assert_eq!(t.sound(), Ok(()));
    }

    #[test]
    fn a_walk_of_the_index_goes_round_its_end() {
        let mut t = chosen(END);
        for i in 0..40 {
            t.insert(key(i), Value::Int(i as i64));
        }
        // Each key taken out in its turn, the first put in first: every
        // bucket behind it, round the end, moves back as far as it may.
        for i in 0..40 {
            assert_eq!(t.remove(&format!("k{i}")).as_ref().map(int), Some(i as i64));
            assert_eq!(t.sound(), Ok(()));
            for j in i + 1..40 {
                assert_eq!(
                    t.get(&format!("k{j}")).map(int),
                    Some(j as i64),
                    "k{j} after k{i}"
                );
            }
        }
        assert_eq!((t.len(), t.block()), (0, (0, 0)));
    }

    #[test]
    fn a_queue_runs_in_a_block_of_its_own_size() {
        let mut t: Table = filled(100);
        let (mut most, mut rooms) = (0, (0, 0));
        for i in 0..20_000 {
            t.insert(key(100 + i), Value::Int(0));
            assert_eq!(t.first().map(|(k, _)| k.to_string()), Some(format!("k{i}")));
            t.remove(&format!("k{i}"));
            most = most.max(t.block().0);
            rooms = (rooms.0.max(t.rooms().0), rooms.1.max(t.rooms().1));
        }
        assert_eq!(t.len(), 100);
        assert!(
            most <= 2 * 100 + 2,
            "a block of {most} places for 100 entries"
        );
        assert!(rooms.0 <= 512 && rooms.1 <= 512, "{rooms:?}");
        assert_eq!(keys(&t).first().map(String::as_str), Some("k20000"));
        assert_eq!(t.sound(), Ok(()));
    }

    #[test]
    fn room_is_given_back_as_a_table_shrinks() {
        let small = |t: &Table| {
            let (index, block) = t.rooms();
            assert!(
                index <= 4 * buckets_for(t.len()),
                "{index} buckets for {}",
                t.len()
            );
            // The block has its entries and the gaps not yet closed up,
            // and room for no more than four times that.
            let places = t.block().0;
            assert!(places <= 2 * t.len() + HANDFUL, "{places} places");
            assert!(
                block <= 4 * places.max(LEAST) + 3,
                "room for {block}, {places}"
            );
        };
        // From the end, which leaves no gap behind.
        let mut t: Table = filled(100_000);
        assert!(t.rooms().0 >= 200_000 && t.rooms().1 >= 100_000);
        for i in (100..100_000).rev() {
            t.remove(&format!("k{i}"));
        }
        assert_eq!(t.block(), (100, 0));
        small(&t);
        // From the front.
        let mut t: Table = filled(100_000);
        for i in 0..99_900 {
            t.remove(&format!("k{i}"));
        }
        assert_eq!(t.len(), 100);
        small(&t);
        // Every key but each thousandth.
        let mut t: Table = filled(100_000);
        for i in (0..100_000).filter(|i| i % 1_000 != 0) {
            t.remove(&format!("k{i}"));
        }
        assert_eq!(t.len(), 100);
        small(&t);
        assert_eq!(keys(&t).get(1).map(String::as_str), Some("k1000"));
        // To nothing, and filled again.
        for i in (0..100_000).step_by(1_000) {
            t.remove(&format!("k{i}"));
        }
        assert_eq!((t.len(), t.block()), (0, (0, 0)));
        assert!(
            t.rooms().0 < 4 * LEAST && t.rooms().1 <= 4 * LEAST + 3,
            "{:?}",
            t.rooms()
        );
        assert_eq!(set(&mut t, 1, 1), (0, None));
        assert_eq!(t.sound(), Ok(()));
    }

    #[test]
    fn room_asked_for_is_there_before_anything_grows() {
        let mut t: Table = Table::with_capacity(1_000);
        let rooms = t.rooms();
        assert!(rooms.0 >= 2_000 && rooms.1 >= 1_000);
        for i in 0..1_000 {
            t.insert(key(i), Value::Null);
        }
        assert_eq!(t.rooms(), rooms);
    }

    #[test]
    fn a_copy_has_no_gap_and_shares_the_keys() {
        let mut t: Table = filled(60);
        for i in (0..60).step_by(4) {
            t.remove(&format!("k{i}"));
        }
        assert_eq!(t.block(), (60, 15));
        let copy = t.clone();
        assert_eq!((copy.len(), copy.block()), (45, (45, 0)));
        assert_eq!(keys(&copy), keys(&t));
        assert_eq!(copy.sound(), Ok(()));
        for ((a, x), (b, y)) in t.iter().zip(copy.iter()) {
            assert!(
                std::ptr::eq(a.as_ptr(), b.as_ptr()),
                "one string for {}",
                &**a
            );
            assert_eq!(int(x), int(y));
        }
        // The table it was made of is as it was.
        assert_eq!((t.block(), t.get_index_of("k59")), ((60, 15), Some(59)));
        assert_eq!(copy.get_index_of("k59"), Some(44));
    }

    #[test]
    fn many_keys_are_each_found_under_the_hash_a_map_has() {
        // Enough keys that some share the half of the hash a bucket
        // keeps: about seven pairs among 250,000.
        let n = 250_000;
        let mut t: Table = filled(n);
        assert_eq!(t.sound(), Ok(()));
        for i in (0..n).step_by(3) {
            assert_eq!(t.remove(&format!("k{i}")).as_ref().map(int), Some(i as i64));
        }
        assert_eq!(t.sound(), Ok(()));
        for i in 0..n {
            let want = (i % 3 != 0).then_some(i as i64);
            assert_eq!(t.get(&format!("k{i}")).map(int), want, "k{i}");
        }
        assert_eq!(t.len(), n - n.div_ceil(3));
    }
}
