// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! The order that `sort`, `sort_by`, `min` and `max` go by.
//!
//! Every two values have one, so sorting never fails: null, then false and
//! true, then numbers, strings, lists, maps, and functions and the like.
//!
//! - **Numbers** go by what they are, an int beside a float too. A NaN goes
//!   behind all the others.
//! - **A list** goes item by item, and one that ends first goes first. So a
//!   list is a key of several parts: `people.sort_by(pack(p) => [p.city, -p.age])`.
//! - **A map** goes as the list of its entries would, in the order they were
//!   put in: by the first key, then by the first value, and so on.
//!
//! It has to be an order in the strict sense, whatever a script holds. If `a`
//! goes before `b` and `b` before `c`, then `a` goes before `c`, and what's
//! equal to one is equal to all of its equals. The library's sort may give up
//! on anything else, and that would be a crash.

use crate::held::{Held, Kind};
use crate::value::Value;
use std::cmp::Ordering;
use std::collections::HashMap;

/// So many levels of a list or a map are looked at. What lies deeper is taken
/// for equal, as it all prints as `…`. With that a list that holds itself has
/// a place in the order as well.
const LEVELS: usize = Value::MAX_REPR_DEPTH;

/// What took more steps than this to compare isn't compared twice.
const DEAR: usize = 1_000;

/// Which of two values goes first.
pub(crate) fn compare(a: &Value, b: &Value) -> Ordering {
    match (a, b) {
        (Value::List(_), Value::List(_)) | (Value::Map(_), Value::Map(_)) => {
            Walk::default().compare(a, b, LEVELS)
        }
        _ => plain(a, b),
    }
}

/// [`compare`] of two that aren't both lists, and not both maps.
fn plain(a: &Value, b: &Value) -> Ordering {
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => x.cmp(y),
        (Value::Str(x), Value::Str(y)) => x.cmp(y),
        (Value::Bool(x), Value::Bool(y)) => x.get().cmp(&y.get()),
        (Value::Float(x), Value::Float(y)) => floats(x.get(), y.get()),
        (Value::Int(x), Value::Float(y)) => int_and_float(*x, y.get()),
        (Value::Float(x), Value::Int(y)) => int_and_float(*y, x.get()).reverse(),
        _ => rank(a).cmp(&rank(b)).then_with(|| a.repr().cmp(&b.repr())),
    }
}

fn rank(v: &Value) -> u8 {
    match v {
        Value::Null => 0,
        Value::Bool(_) => 1,
        Value::Int(_) | Value::Float(_) => 2,
        Value::Str(_) => 3,
        Value::List(_) => 4,
        Value::Map(_) => 5,
        _ => 6,
    }
}

/// Which of two floats goes first: a NaN behind all others, and as good as another.
pub(super) fn floats(x: f64, y: f64) -> Ordering {
    x.partial_cmp(&y)
        .unwrap_or_else(|| x.is_nan().cmp(&y.is_nan()))
}

/// An int and a float by the numbers that they are. A float can't say every
/// int above 2^53. If ints were made floats to be compared, two that differ
/// would both be equal to a third, and that's no order.
fn int_and_float(int: i64, float: f64) -> Ordering {
    /// 2^63: no int is as large, and the least one is that much below zero.
    const END: f64 = 9_223_372_036_854_775_808.0;
    if float.is_nan() || float >= END {
        return Ordering::Less;
    }
    if float < -END {
        return Ordering::Greater;
    }
    int.cmp(&(float.trunc() as i64))
        .then_with(|| floats(0.0, float.fract()))
}

/// Two lists or two maps, by where they lie.
type Pair = (usize, usize);

/// How a comparison of two lists or two maps comes along. Its first difference
/// ends it. So whatever it has been through was equal, and one part that lies
/// in many places isn't walked again for each of them.
#[derive(Default)]
struct Walk {
    /// How many items were compared so far.
    steps: usize,
    /// How often something was taken for equal because it lies too deep.
    cuts: usize,
    /// Pairs that took long, and for how many levels they're equal.
    equal: HashMap<Pair, usize, crate::shape::Quick>,
}

impl Walk {
    /// [`compare`] with `left` levels to look at.
    fn compare(&mut self, a: &Value, b: &Value, left: usize) -> Ordering {
        match (a, b) {
            (Value::List(x), Value::List(y)) => self.once(pair(x, y), left, |walk| {
                let (x, y) = (x.items(), y.items());
                walk.steps += x.len().min(y.len());
                for (x, y) in x.iter().zip(y.iter()) {
                    let found = walk.compare(x, y, left - 1);
                    if found.is_ne() {
                        return found;
                    }
                }
                x.len().cmp(&y.len())
            }),
            (Value::Map(x), Value::Map(y)) => self.once(pair(x, y), left, |walk| {
                let (x, y) = (x.borrow(), y.borrow());
                walk.steps += x.len().min(y.len());
                for ((key, x), (other, y)) in x.iter().zip(y.iter()) {
                    let found = str::cmp(key, other);
                    let found = found.then_with(|| walk.compare(x, y, left - 1));
                    if found.is_ne() {
                        return found;
                    }
                }
                x.len().cmp(&y.len())
            }),
            _ => plain(a, b),
        }
    }

    /// What `look` finds in the two of `pair`, unless they're known to be
    /// equal, or lie too deep to be looked at.
    fn once(
        &mut self,
        pair: Pair,
        left: usize,
        look: impl FnOnce(&mut Walk) -> Ordering,
    ) -> Ordering {
        if pair.0 == pair.1 {
            return Ordering::Equal;
        }
        if left == 0 {
            self.cuts += 1;
            return Ordering::Equal;
        }
        if let Some(&levels) = self.equal.get(&pair) {
            if levels >= left {
                self.cuts += usize::from(levels != usize::MAX);
                return Ordering::Equal;
            }
        }
        let (steps, cuts) = (self.steps, self.cuts);
        let found = look(self);
        if found.is_eq() && self.steps - steps > DEAR {
            // Where nothing was cut off, they are equal however deep one looks.
            let levels = if self.cuts == cuts { usize::MAX } else { left };
            self.equal.insert(pair, levels);
        }
        found
    }
}

fn pair<K: Kind>(x: &Held<K>, y: &Held<K>) -> Pair {
    (Held::address(x), Held::address(y))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(items: Vec<Value>) -> Value {
        Value::list(items)
    }

    fn map(entries: Vec<(&str, Value)>) -> Value {
        Value::map(entries.into_iter().map(|(k, v)| (k.into(), v)).collect())
    }

    fn text(s: &str) -> Value {
        Value::str(s)
    }

    /// A list whose first item is itself.
    fn ring(second: i64) -> Value {
        let ring = list(vec![Value::Null, Value::Int(second)]);
        if let Value::List(items) = &ring {
            items.borrow_mut()[0] = ring.clone();
        }
        ring
    }

    /// The rings hold themselves, so nobody else lets go of them.
    fn open(ring: &Value) {
        if let Value::List(items) = ring {
            items.borrow_mut().clear();
        }
    }

    #[test]
    fn a_list_goes_by_its_items_and_not_by_how_it_prints() {
        let of = |city: &str, age: i64| list(vec![text(city), Value::Int(age)]);
        let mut keys = vec![
            of("Perth", -9),
            of("Albany", -9),
            of("Perth", -10),
            list(vec![text("Perth")]),
            list(vec![]),
            of("Albany", 10),
            of("Albany", 9),
        ];
        keys.sort_by(compare);
        assert_eq!(
            list(keys).repr(),
            r#"[[], ["Albany", -9], ["Albany", 9], ["Albany", 10], ["Perth"], ["Perth", -10], ["Perth", -9]]"#
        );
    }

    #[test]
    fn a_map_goes_by_its_entries() {
        let of = |a: i64, b: i64| map(vec![("a", Value::Int(a)), ("b", Value::Int(b))]);
        let mut rows = vec![
            of(10, 1),
            of(9, 10),
            of(9, 9),
            map(vec![("a", Value::Int(9))]),
            map(vec![("B", Value::Int(99))]),
        ];
        rows.sort_by(compare);
        assert_eq!(
            list(rows).repr(),
            "[{B: 99}, {a: 9}, {a: 9, b: 9}, {a: 9, b: 10}, {a: 10, b: 1}]"
        );
    }

    /// Values of every kind, among them all that ever made this no order.
    fn some_of_each() -> Vec<Value> {
        let two_to_53 = 1_i64 << 53;
        let mut all = vec![
            Value::Null,
            Value::bool(false),
            Value::bool(true),
            text(""),
            text("10"),
            text("9"),
            text("é"),
        ];
        for int in [
            i64::MIN,
            -two_to_53 - 1,
            -two_to_53,
            -2,
            -1,
            0,
            1,
            2,
            two_to_53,
            two_to_53 + 1,
            two_to_53 + 2,
            i64::MAX - 1,
            i64::MAX,
        ] {
            all.push(Value::Int(int));
        }
        for float in [
            f64::NAN,
            -f64::NAN,
            f64::NEG_INFINITY,
            f64::INFINITY,
            i64::MIN as f64,
            i64::MAX as f64,
            two_to_53 as f64,
            (two_to_53 + 2) as f64,
            -(two_to_53 as f64),
            -1.5,
            -1.0,
            -0.5,
            -0.0,
            0.0,
            0.5,
            1.0,
            1.5,
        ] {
            all.push(Value::float(float));
        }
        let scalars = all.clone();
        for (at, one) in scalars.iter().enumerate() {
            let next = scalars[(at * 7 + 3) % scalars.len()].clone();
            all.push(list(vec![one.clone()]));
            all.push(list(vec![next.clone(), one.clone()]));
            all.push(map(vec![("k", one.clone())]));
            all.push(map(vec![("k", next), ("l", list(vec![one.clone()]))]));
        }
        all.push(list(vec![]));
        all.push(map(vec![]));
        all
    }

    #[test]
    fn it_is_an_order_for_every_three_values() {
        let mut all = some_of_each();
        let rings = [ring(1), ring(2), ring(2)];
        all.extend(rings.iter().cloned());
        all.push(list(vec![rings[1].clone(), Value::Int(1)]));
        let many = all.len();
        let order: Vec<Vec<Ordering>> = all
            .iter()
            .map(|a| all.iter().map(|b| compare(a, b)).collect())
            .collect();
        for a in 0..many {
            assert_eq!(order[a][a], Ordering::Equal);
            for b in 0..many {
                assert_eq!(order[a][b], order[b][a].reverse());
                for c in 0..many {
                    // From a <= b <= c follows a <= c, and equal only if both are.
                    if order[a][b].is_le() && order[b][c].is_le() {
                        let both = order[a][b].is_eq() && order[b][c].is_eq();
                        assert!(order[a][c].is_le(), "{a} {b} {c}");
                        assert_eq!(order[a][c].is_eq(), both, "{a} {b} {c}");
                    }
                }
            }
        }
        rings.iter().for_each(open);
    }

    #[test]
    fn an_int_and_a_float_go_by_the_numbers_they_are() {
        let two_to_53 = 1_i64 << 53;
        let end = -(i64::MIN as f64);
        for (int, float, goes) in [
            (i64::MAX, end, Ordering::Less),
            (i64::MIN, -end, Ordering::Equal),
            (i64::MIN, -end * 2.0, Ordering::Greater),
            (two_to_53 + 1, two_to_53 as f64, Ordering::Greater),
            (two_to_53 + 1, (two_to_53 + 2) as f64, Ordering::Less),
            (-1, -1.5, Ordering::Greater),
            (-2, -1.5, Ordering::Less),
            (0, -0.0, Ordering::Equal),
        ] {
            let (int, float) = (Value::Int(int), Value::float(float));
            assert_eq!(compare(&int, &float), goes);
            assert_eq!(compare(&float, &int), goes.reverse());
        }
    }

    #[test]
    fn it_never_contradicts_less_than() {
        let all = some_of_each();
        for a in &all {
            for b in &all {
                let less = match (a, b) {
                    (Value::Str(x), Value::Str(y)) => x < y,
                    _ => match (a.as_f64(), b.as_f64()) {
                        (Some(x), Some(y)) => x < y,
                        _ => continue,
                    },
                };
                if less {
                    assert_eq!(compare(a, b), Ordering::Less, "{} {}", a.repr(), b.repr());
                }
            }
        }
    }

    #[test]
    fn a_list_with_nans_is_sorted_all_the_same() {
        let mut seed = 1_u64;
        let mut random = |limit: u64| {
            seed = seed * 16_807 % 2_147_483_647;
            seed % limit
        };
        for many in [2, 20, 21, 50, 51, 300, 2_000] {
            let mut items: Vec<Value> = (0..many)
                .map(|_| match random(7) {
                    0 => Value::float(f64::NAN),
                    1 => Value::Int(random(100) as i64),
                    _ => Value::float(random(1_000) as f64 / 10.0),
                })
                .collect();
            items.sort_by(compare);
            let numbers: Vec<f64> = items.iter().filter_map(Value::as_f64).collect();
            let first_nan = numbers.iter().take_while(|n| !n.is_nan()).count();
            assert!(numbers[..first_nan].windows(2).all(|two| two[0] <= two[1]));
            assert!(numbers[first_nan..].iter().all(|n| n.is_nan()));
        }
    }

    /// `leaf` in a list twice, that one in a list twice, and so on.
    fn doubled(leaf: Value, times: usize) -> Value {
        (0..times).fold(leaf, |inner, _| list(vec![inner.clone(), inner]))
    }

    #[test]
    fn a_part_in_many_places_is_walked_once() {
        let steps = |a: &Value, b: &Value| {
            let mut walk = Walk::default();
            let found = walk.compare(a, b, LEVELS);
            (found, walk.steps)
        };
        let one = doubled(Value::Int(1), 60);
        let (found, took) = steps(&one, &doubled(Value::Int(1), 60));
        assert_eq!(found, Ordering::Equal);
        assert!(took < 10_000, "{took}");
        // The same behind something that differs at the very end.
        let last = |leaf: i64| list(vec![doubled(Value::Int(1), 60), Value::Int(leaf)]);
        let (found, took) = steps(&last(2), &last(3));
        assert_eq!(found, Ordering::Less);
        assert!(took < 10_000, "{took}");
        // One that holds itself twice.
        let twice = || {
            let v = list(vec![Value::Null, Value::Null]);
            if let Value::List(items) = &v {
                items.borrow_mut()[0] = v.clone();
                items.borrow_mut()[1] = v.clone();
            }
            v
        };
        let (a, b) = (twice(), twice());
        let (found, took) = steps(&a, &b);
        assert_eq!(found, Ordering::Equal);
        assert!(took < 10_000, "{took}");
        open(&a);
        open(&b);
    }

    #[test]
    fn a_part_that_was_cut_off_is_looked_at_again_from_higher_up() {
        // `a` and `b` differ in their innermost item. The walk comes to them
        // first where that lies too deep, and then where it doesn't.
        let deep = |leaf: i64, levels: usize| {
            (0..levels).fold(Value::Int(leaf), |inner, _| {
                list(vec![inner, list(vec![Value::Null; 1_100])])
            })
        };
        let (a, b) = (deep(1, LEVELS - 50), deep(2, LEVELS - 50));
        let below = |v: &Value| (0..100).fold(v.clone(), |inner, _| list(vec![inner]));
        let both = |v: &Value| list(vec![below(v), v.clone()]);
        assert_eq!(compare(&below(&a), &below(&b)), Ordering::Equal);
        assert_eq!(compare(&a, &b), Ordering::Less);
        assert_eq!(compare(&both(&a), &both(&b)), Ordering::Less);
        assert_eq!(compare(&both(&b), &both(&a)), Ordering::Greater);
    }
}
