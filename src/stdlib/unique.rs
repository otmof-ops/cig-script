// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! The items of a list that are equal to none before them: what `unique` keeps.
//!
//! Each item used to be compared with all that were kept, so 16,000 numbers took
//! 0.27 seconds and a hundred thousand would have taken ten. From [`FEW`] kept
//! ones on, an item is compared with those that have its hash.
//!
//! **What decides is [`Value::equals`]**, as it was. [`hash_of`] has to say the
//! same of two values that are equal, and may say it of others. That's why it
//! says as little as it does of a number (`1 == 1.0`), of a map (whose keys may
//! come in another order) and of what lies deep in a value.

use crate::value::{List, Map, Value};
use std::collections::HashSet;
use std::hash::{BuildHasher, Hash, Hasher, RandomState};

/// As long as so few are kept, an item is compared with each of them. That's
/// less work than a hash, and a list with many items of a few kinds never gets
/// further.
const FEW: usize = 16;

/// An item is read whole for its hash, all of a record's fields. What lies in it
/// is read as far as this: of a longer list only so many items, and of a larger map
/// only how many it has. So a value that holds another a thousand times isn't read
/// a thousand times.
const WIDE: usize = 16;

/// How deep a value is read for its hash: a list in a list, and no further. So
/// one that holds itself has an end.
const DEEP: usize = 2;

/// A list or a map with so many items is known by its address when it comes again, and
/// isn't read another time. A list that has one long list a thousand times would have it
/// read as often.
const LARGE: usize = 64;

/// The same for a text, in bytes.
const LONG: usize = 1024;

/// The items of `items` that are equal to none before them, in their order.
pub(super) fn unique(items: Vec<Value>) -> Vec<Value> {
    let mut kept = Kept::default();
    for item in items {
        kept.take(item);
    }
    kept.items
}

/// The items that were kept, and where each lies by its hash.
#[derive(Default)]
struct Kept {
    items: Vec<Value>,
    /// The hash of each of them, once there are more than [`FEW`].
    hashes: Vec<u64>,
    /// Which item has a hash: at the first free place from the one the hash
    /// names. One more than where it lies in `items`; 0 is a free place. As
    /// many as a power of two, and at least twice as many as there are items.
    places: Vec<u32>,
    /// What the hashes are made with. Drawn at random, as a map's is: a list
    /// from outside can't be made of items that all have one hash.
    state: RandomState,
    /// Where the large ones lie that were taken, kept or not. All items are there from the
    /// start, so no other one ever lies at such an address.
    large: HashSet<usize>,
}

impl Kept {
    fn take(&mut self, item: Value) {
        if address_of_large(&item).is_some_and(|at| !self.large.insert(at)) {
            return;
        }
        if self.items.len() < FEW {
            if !self.items.iter().any(|kept| kept.equals(&item)) {
                self.items.push(item);
            }
            return;
        }
        // At the start, and where half of the places are taken.
        if self.items.len() * 2 >= self.places.len() {
            self.make_room();
        }
        let hash = hash_of(&item, &self.state);
        let last = self.places.len() - 1;
        let mut at = hash as usize & last;
        while let Some(kept) = self.places[at].checked_sub(1) {
            let kept = kept as usize;
            if self.hashes[kept] == hash && self.items[kept].equals(&item) {
                return;
            }
            at = (at + 1) & last;
        }
        self.items.push(item);
        self.hashes.push(hash);
        self.places[at] = self.items.len() as u32;
    }

    /// Four places for each item, and each item's place found again.
    fn make_room(&mut self) {
        for item in self.items.iter().skip(self.hashes.len()) {
            self.hashes.push(hash_of(item, &self.state));
        }
        let many = (self.items.len() * 4).next_power_of_two();
        self.places.clear();
        self.places.resize(many, 0);
        for (i, hash) in self.hashes.iter().enumerate() {
            let mut at = *hash as usize & (many - 1);
            while self.places[at] != 0 {
                at = (at + 1) & (many - 1);
            }
            self.places[at] = i as u32 + 1;
        }
    }
}

/// Where `v` lies, if it's one that takes long to read.
fn address_of_large(v: &Value) -> Option<usize> {
    match v {
        Value::Str(text) if text.len() >= LONG => Some(text.as_ptr() as usize),
        Value::List(list) if list.borrow().len() >= LARGE => Some(List::address(list)),
        Value::Map(map) if map.borrow().len() >= LARGE => Some(Map::address(map)),
        _ => None,
    }
}

/// A number that two equal values share.
fn hash_of(v: &Value, state: &RandomState) -> u64 {
    #[cfg(test)]
    tests::READ.with(|n| n.set(n.get() + 1));
    let mut into = state.build_hasher();
    read_into(v, state, &mut into, 0);
    into.finish()
}

fn read_into(v: &Value, state: &RandomState, into: &mut impl Hasher, depth: usize) {
    let wide = if depth == 0 { usize::MAX } else { WIDE };
    match v {
        Value::Null => into.write_u8(0),
        Value::Bool(b) => into.write_u8(1 + u8::from(b.get())),
        // A whole number is equal to the float it becomes.
        Value::Int(i) => number_into(*i as f64, into),
        Value::Float(f) => number_into(f.get(), into),
        Value::Str(s) => s.hash(into),
        Value::List(list) => {
            let list = list.borrow();
            into.write_u8(4);
            into.write_usize(list.len());
            if depth < DEEP {
                for item in list.iter().take(wide) {
                    read_into(item, state, into, depth + 1);
                }
            }
        }
        // The same keys in another order are the same map: each entry has a
        // hash of its own, and their sum is no other in another order.
        Value::Map(map) => {
            let map = map.borrow();
            into.write_u8(5);
            into.write_usize(map.len());
            if depth < DEEP && map.len() <= wide {
                let entry = |(key, value): (&crate::value::Text, &Value)| {
                    let mut one = state.build_hasher();
                    key.hash(&mut one);
                    read_into(value, state, &mut one, depth + 1);
                    one.finish()
                };
                into.write_u64(map.iter().map(entry).fold(0, u64::wrapping_add));
            }
        }
        // Equal where they are one and the same. A list of many functions is
        // compared as it was.
        Value::Func(_) | Value::Builtin(_) | Value::Module(_) | Value::Chain(_) => into.write_u8(6),
    }
}

/// `0.0` and `-0.0` are equal. What isn't a number is equal to nothing.
fn number_into(f: f64, into: &mut impl Hasher) {
    into.write_u8(3);
    into.write_u64(if f == 0.0 { 0 } else { f.to_bits() });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::Text;
    use std::cell::Cell;

    thread_local! {
        /// How many items this thread has read for their hashes.
        pub(super) static READ: Cell<usize> = const { Cell::new(0) };
    }

    /// What `unique` did before: each item compared with all that were kept.
    fn one_by_one(items: &[Value]) -> Vec<Value> {
        let mut out: Vec<Value> = Vec::new();
        for item in items {
            if !out.iter().any(|v| v.equals(item)) {
                out.push(item.clone());
            }
        }
        out
    }

    fn map(entries: &[(&str, Value)]) -> Value {
        Value::map(
            entries
                .iter()
                .map(|(k, v)| ((*k).to_string(), v.clone()))
                .collect(),
        )
    }

    /// Values of every kind, near one another in every way that a hash could take
    /// for a difference that isn't one, or the other way.
    fn values() -> Vec<Value> {
        let mut out = vec![Value::Null, Value::bool(false), Value::bool(true)];
        let edge = 1i64 << 53;
        for i in [
            0,
            1,
            2,
            -1,
            edge - 1,
            edge,
            edge + 1,
            edge + 2,
            i64::MAX,
            i64::MAX - 1,
            i64::MIN,
        ] {
            out.push(Value::Int(i));
            out.push(Value::float(i as f64));
        }
        for f in [
            -0.0,
            0.5,
            1.5,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::MIN_POSITIVE,
        ] {
            out.push(Value::float(f));
        }
        for s in ["", "0", "1", "a", "aa", "é", "null", "true"] {
            out.push(Value::str(s));
        }
        let some = out.clone();
        for v in &some {
            out.push(Value::list(vec![v.clone()]));
            out.push(map(&[("k", v.clone())]));
            out.push(map(&[("k", v.clone()), ("l", Value::Null)]));
            out.push(map(&[("l", Value::Null), ("k", v.clone())]));
            // Behind what the hash reads: they differ only for `equals`.
            let mut long = vec![Value::Null; WIDE];
            long.push(v.clone());
            let long = Value::list(long);
            out.extend([Value::list(vec![long.clone()]), long]);
            out.push(Value::list(vec![Value::list(vec![Value::list(vec![
                v.clone()
            ])])]));
            let many: Vec<(String, Value)> = (0..WIDE)
                .map(|i| (format!("k{i}"), Value::Null))
                .chain([("last".to_string(), v.clone())])
                .collect();
            for many in [
                Value::map(many.iter().cloned().collect()),
                Value::map(many.into_iter().rev().collect()),
            ] {
                out.extend([Value::list(vec![many.clone()]), many]);
            }
        }
        out.push(Value::list(vec![]));
        out.push(map(&[]));
        out
    }

    #[test]
    fn two_values_that_are_equal_have_one_hash() {
        let state = RandomState::new();
        let all = values();
        let mut equal = 0;
        for a in &all {
            for b in &all {
                if a.equals(b) {
                    equal += 1;
                    let both = (hash_of(a, &state), hash_of(b, &state));
                    assert_eq!(both.0, both.1, "{} and {}", a.repr(), b.repr());
                }
            }
        }
        // More than each with itself.
        assert!(equal > all.len() + 100, "{equal} of {}", all.len());
    }

    /// The same items in the same order as one by one, in many orders: where a
    /// number is equal to two that aren't equal to each other, what comes first
    /// decides which are kept.
    #[test]
    fn what_is_kept_is_what_comparing_each_with_all_keeps() {
        let all = values();
        let n = all.len();
        let shown = |items: &[Value]| -> Vec<String> { items.iter().map(Value::repr).collect() };
        for step in [1, 7, 11, 29, 101, n - 1] {
            for from in [0, 3, n / 2] {
                let items: Vec<Value> = (0..2 * n)
                    .filter_map(|i| all.get((from + i * step) % n).cloned())
                    .collect();
                let (got, want) = (unique(items.clone()), one_by_one(&items));
                assert_eq!(shown(&got), shown(&want), "step {step} from {from}");
                // The very ones, and not others that are equal to them.
                let same = |(a, b): (&Value, &Value)| match (a, b) {
                    (Value::Str(a), Value::Str(b)) => Text::ptr_eq(a, b),
                    (Value::List(a), Value::List(b)) => List::ptr_eq(a, b),
                    (Value::Map(a), Value::Map(b)) => Map::ptr_eq(a, b),
                    _ => a.type_name() == b.type_name(),
                };
                assert!(got.iter().zip(&want).all(same), "step {step} from {from}");
            }
        }
    }

    /// Every number of items around the first and the next few places that are
    /// made, with each of them there twice.
    #[test]
    fn it_grows_and_keeps_its_places() {
        for n in (0..70).chain([127, 128, 129, 5000]) {
            let twice: Vec<Value> = (0..n).chain((0..n).rev()).map(Value::Int).collect();
            let want: Vec<String> = (0..n).map(|i| i.to_string()).collect();
            let got: Vec<String> = unique(twice).iter().map(Value::repr).collect();
            assert_eq!(got, want);
        }
    }

    /// Rows and records with many fields that differ in the last one only have hashes of
    /// their own. With one for all of them each would be compared with all others.
    #[test]
    fn a_wide_item_is_read_to_its_end() {
        let state = RandomState::new();
        let row = |last| Value::list((0..40).chain([last]).map(Value::Int).collect());
        let record = |last| {
            let fields = (0..40).chain([last]).enumerate();
            Value::map(
                fields
                    .map(|(i, v)| (format!("k{i}"), Value::Int(v)))
                    .collect(),
            )
        };
        let mut hashes: Vec<u64> = (0..100)
            .flat_map(|i| [hash_of(&row(i), &state), hash_of(&record(i), &state)])
            .collect();
        hashes.sort_unstable();
        hashes.dedup();
        assert_eq!(hashes.len(), 200);
    }

    /// A long text, a long list and a large map, each there a hundred times, and an equal
    /// one of each as often: that's six that are read, and not six hundred.
    #[test]
    fn what_takes_long_to_read_is_read_once() {
        let made = |_| {
            let ints = || (0..LARGE as i64).map(Value::Int);
            [
                Value::str("x".repeat(LONG)),
                Value::list(ints().collect()),
                Value::map(ints().map(|i| (i.repr(), i)).collect()),
            ]
        };
        let large: Vec<Value> = (0..2).flat_map(made).collect();
        for few in [0, FEW as i64 + 4] {
            let mut items: Vec<Value> = (0..few).map(Value::Int).collect();
            items.extend((0..100).flat_map(|_| large.iter().cloned()));
            let want = one_by_one(&items);
            READ.with(|n| n.set(0));
            let got = unique(items);
            assert_eq!(got.len(), few as usize + 3);
            assert!(got.iter().zip(&want).all(|(a, b)| a.equals(b)));
            assert!(READ.with(Cell::get) <= FEW + 4 + 6);
        }
    }

    /// A list that holds itself has a hash too.
    #[test]
    fn a_ring_ends() {
        let ring = Value::list(vec![Value::Int(1)]);
        if let Value::List(list) = &ring {
            list.borrow_mut().push(ring.clone());
        }
        let mut items: Vec<Value> = (0..40).map(Value::Int).collect();
        items.extend([ring.clone(), ring.clone()]);
        assert_eq!(unique(items).len(), 41);
        if let Value::List(list) = &ring {
            list.borrow_mut().clear();
        }
    }
}
