// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Tables keyed by numbers the lowering gives out itself: a variable, a
//! value, an instruction, a function, a region.
//!
//! The standard library's tables hash a key with SipHash under a key of
//! their own, so that nobody who picks the keys can make them collide.
//! Nobody picks these: they are small, dense and counted up from zero, and
//! that hash was a third of what a lowering executed. [`IdHasher`]
//! multiplies instead. A table keyed by a script's own text keeps the
//! standard hasher.
//!
//! No order is ever read from one of these: what a lowering writes is the
//! same from run to run, and was with a random key in every table.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};

/// A table by id.
pub type IdMap<K, V> = HashMap<K, V, BuildHasherDefault<IdHasher>>;
/// A set of ids.
pub type IdSet<K> = HashSet<K, BuildHasherDefault<IdHasher>>;

/// One multiply a word. The product's low bits place an entry and its high
/// ones tell it from its neighbors, and dense numbers spread over both.
#[derive(Default, Clone, Copy)]
pub struct IdHasher(u64);

impl IdHasher {
    #[inline]
    fn add(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(0x517C_C1B7_2722_0A95);
    }
}

impl Hasher for IdHasher {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.add(u64::from(*byte));
        }
    }
    #[inline]
    fn write_u8(&mut self, n: u8) {
        self.add(u64::from(n));
    }
    #[inline]
    fn write_u32(&mut self, n: u32) {
        self.add(u64::from(n));
    }
    #[inline]
    fn write_u64(&mut self, n: u64) {
        self.add(n);
    }
    #[inline]
    fn write_usize(&mut self, n: usize) {
        self.add(n as u64);
    }
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
}

/// `new` for a table whose hasher is not the standard library's own.
pub(crate) trait New {
    fn new() -> Self;
}

impl<K, V> New for IdMap<K, V> {
    fn new() -> Self {
        Self::default()
    }
}

impl<K> New for IdSet<K> {
    fn new() -> Self {
        Self::default()
    }
}

/// A table by dense ids: one place for each id there is room for, and
/// nothing behind an id nothing was put at.
pub(crate) struct Table<T> {
    near: Vec<Option<T>>,
    /// What was put at an id past the room. The lowering gives out none.
    far: IdMap<u32, T>,
}

impl<T> Table<T> {
    /// An empty table with room for the ids `0..n`.
    pub(crate) fn with_room(n: usize) -> Table<T> {
        let mut near = Vec::new();
        near.resize_with(n, || None);
        Table {
            near,
            far: IdMap::new(),
        }
    }

    /// Put `value` at `id`, in place of what was there.
    #[inline]
    pub(crate) fn put(&mut self, id: u32, value: T) {
        match self.near.get_mut(id as usize) {
            Some(place) => *place = Some(value),
            None => {
                self.far.insert(id, value);
            }
        }
    }

    #[inline]
    pub(crate) fn get(&self, id: u32) -> Option<&T> {
        match self.near.get(id as usize) {
            Some(place) => place.as_ref(),
            None => self.far.get(&id),
        }
    }
}

/// A list by dense ids: one entry for each id of `0..n`, `T::default()`
/// until something else is put there. It takes no room before the first
/// put.
pub(crate) struct List<T> {
    room: usize,
    held: Vec<T>,
}

impl<T: Copy + Default> List<T> {
    /// A list of `n` default entries.
    pub(crate) fn with_room(n: usize) -> List<T> {
        List {
            room: n,
            held: Vec::new(),
        }
    }

    /// The entry at `id`: the default for an id past the room.
    #[inline]
    pub(crate) fn get(&self, id: u32) -> T {
        self.held.get(id as usize).copied().unwrap_or_default()
    }

    /// Put `value` at `id`: `false` for an id past the room, which holds
    /// nothing.
    #[inline]
    pub(crate) fn put(&mut self, id: u32, value: T) -> bool {
        if self.held.is_empty() {
            self.held.resize(self.room, T::default());
        }
        match self.held.get_mut(id as usize) {
            Some(entry) => {
                *entry = value;
                true
            }
            None => false,
        }
    }

    /// The entry at `id`, which is the default again.
    #[inline]
    pub(crate) fn take(&mut self, id: u32) -> T {
        self.held
            .get_mut(id as usize)
            .map(std::mem::take)
            .unwrap_or_default()
    }

    /// Whether nothing was ever put.
    #[inline]
    pub(crate) fn is_untouched(&self) -> bool {
        self.held.is_empty()
    }
}

/// A set of dense ids: one flag for each there is room for.
#[derive(Default)]
pub(crate) struct Ids {
    has: Vec<bool>,
    /// The ids past the room. The lowering gives out none; a pass that made
    /// one up is told so by whoever finds nothing behind it.
    far: IdSet<u32>,
}

impl Ids {
    /// An empty set with room for the ids `0..n`.
    pub(crate) fn with_room(n: usize) -> Ids {
        let mut ids = Ids::default();
        ids.empty(n);
        ids
    }

    /// Take everything out, and have room for the ids `0..n`.
    pub(crate) fn empty(&mut self, n: usize) {
        self.has.clear();
        self.has.resize(n, false);
        self.far.clear();
    }

    #[inline]
    pub(crate) fn contains(&self, id: u32) -> bool {
        match self.has.get(id as usize) {
            Some(has) => *has,
            None => self.far.contains(&id),
        }
    }

    /// Add `id`: `false` where it was there.
    #[inline]
    pub(crate) fn add(&mut self, id: u32) -> bool {
        match self.has.get_mut(id as usize) {
            Some(has) => !std::mem::replace(has, true),
            None => self.far.insert(id),
        }
    }

    fn take(&mut self, id: u32) {
        match self.has.get_mut(id as usize) {
            Some(has) => *has = false,
            None => {
                self.far.remove(&id);
            }
        }
    }
}

/// A set of dense ids that fills as a walk goes in and is taken back as it
/// comes out, so that a scope is never copied: [`Marks::back_to`] takes out
/// what was added since [`Marks::mark`].
#[derive(Default)]
pub(crate) struct Marks {
    ids: Ids,
    /// What is in the set, in the order it was added.
    added: Vec<u32>,
}

impl Marks {
    /// Take everything out, and have room for the ids `0..n`.
    pub(crate) fn empty(&mut self, n: usize) {
        self.ids.empty(n);
        self.added.clear();
    }

    #[inline]
    pub(crate) fn contains(&self, id: u32) -> bool {
        self.ids.contains(id)
    }

    /// Add `id`: `false` where it was there.
    #[inline]
    pub(crate) fn add(&mut self, id: u32) -> bool {
        let new = self.ids.add(id);
        if new {
            self.added.push(id);
        }
        new
    }

    /// Where the set stands, for [`Marks::back_to`].
    #[inline]
    pub(crate) fn mark(&self) -> usize {
        self.added.len()
    }

    /// Take out everything added since the set stood at `mark`.
    #[inline]
    pub(crate) fn back_to(&mut self, mark: usize) {
        while self.added.len() > mark {
            if let Some(id) = self.added.pop() {
                self.ids.take(id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::hash::Hash;

    fn hash_of<T: Hash>(value: T) -> u64 {
        let mut hasher = IdHasher::default();
        value.hash(&mut hasher);
        hasher.finish()
    }

    #[test]
    fn dense_ids_spread_over_a_tables_places_and_tags() {
        // A table of 2^k places reads the low k bits, and tells the entries
        // of a group apart by the top seven.
        for bits in [4u32, 8, 12] {
            let places = 1u64 << bits;
            let mut taken = vec![0u32; places as usize];
            for id in 0..places as u32 {
                taken[(hash_of(id) & (places - 1)) as usize] += 1;
            }
            assert!(taken.iter().all(|n| *n == 1), "{bits} bits: one id a place");
        }
        let tags: std::collections::BTreeSet<u64> =
            (0u32..128).map(|id| hash_of(id) >> 57).collect();
        // A group holds 16 entries: two of them seldom share a tag.
        assert!(tags.len() > 48, "{} tags", tags.len());
    }

    #[test]
    fn a_pair_is_hashed_by_both_of_its_halves() {
        let all: std::collections::BTreeSet<u64> = (0u32..64)
            .flat_map(|a| (0u32..64).map(move |b| hash_of((a, b))))
            .collect();
        assert_eq!(all.len(), 64 * 64);
    }

    #[test]
    fn a_table_by_id_holds_what_a_table_holds() {
        let (mut ours, mut std) = (IdMap::<u32, u32>::new(), HashMap::new());
        let mut n = 7u32;
        for step in 0..5_000u32 {
            n = n.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            let id = (n >> 16) % 700;
            match step % 3 {
                0 => assert_eq!(ours.remove(&id), std.remove(&id)),
                _ => assert_eq!(ours.insert(id, step), std.insert(id, step)),
            }
            assert_eq!(ours.len(), std.len());
        }
        assert!(std.iter().all(|(k, v)| ours.get(k) == Some(v)));
    }

    #[test]
    fn a_table_by_id_holds_what_was_put_near_and_far() {
        let mut ours = Table::with_room(50);
        let mut std = HashMap::new();
        let mut n = 5u32;
        for step in 0..3_000u32 {
            n = n.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            // Most ids in the room, some past it, some far past it.
            let id = match (n >> 8) % 7 {
                0 => u32::MAX - (n >> 16) % 3,
                _ => (n >> 16) % 80,
            };
            ours.put(id, step);
            std.insert(id, step);
            let asked = (n >> 20) % 90;
            assert_eq!(ours.get(asked), std.get(&asked));
        }
        assert!(std.iter().all(|(k, v)| ours.get(*k) == Some(v)));
        assert_eq!(Table::<u32>::with_room(0).get(0), None);
    }

    #[test]
    fn a_list_by_id_holds_what_was_put_and_the_default_elsewhere() {
        let mut list = List::<u32>::with_room(8);
        assert!(list.is_untouched());
        assert_eq!(list.get(3), 0);
        assert_eq!(list.take(3), 0);
        assert!(list.is_untouched(), "a read takes no room");
        assert!(list.put(3, 7) && list.put(0, 5) && list.put(7, 9));
        assert!(!list.put(8, 1), "past the room");
        assert!(!list.is_untouched());
        assert_eq!(
            (list.get(0), list.get(3), list.get(7), list.get(8)),
            (5, 7, 9, 0)
        );
        assert_eq!((list.get(1), list.get(u32::MAX)), (0, 0));
        assert_eq!(list.take(3), 7);
        assert_eq!(list.get(3), 0, "taken");
        assert_eq!(list.get(0), 5, "its neighbors stay");
        // A second list starts empty: nothing is carried over.
        let other = List::<u32>::with_room(8);
        assert!((0..8).all(|id| other.get(id) == 0));
    }

    #[test]
    fn marks_go_back_to_where_they_stood() {
        // Against copies of a standard set, as a walk through nested blocks
        // would take them; some ids past the room.
        let mut marks = Marks::default();
        marks.empty(40);
        let mut scopes = vec![(0, HashSet::new())];
        let mut n = 11u32;
        for _ in 0..4_000 {
            n = n.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            let id = (n >> 16) % 60;
            match (n >> 24) % 8 {
                0 => {
                    let copy = scopes.last().expect("a scope").1.clone();
                    scopes.push((marks.mark(), copy));
                }
                1 if scopes.len() > 1 => marks.back_to(scopes.pop().expect("a scope").0),
                _ => assert_eq!(
                    marks.add(id),
                    scopes.last_mut().expect("a scope").1.insert(id)
                ),
            }
            let here = &scopes.last().expect("a scope").1;
            assert!((0..60).all(|id| marks.contains(id) == here.contains(&id)));
        }
        marks.back_to(0);
        assert!((0..60).all(|id| !marks.contains(id)));
        assert_eq!(marks.mark(), 0);
    }
}
