// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Sorting by what a key begins with.
//!
//! `sort` and `sort_by` go by the order of all values ([`super::order`]). To ask
//! that of two values means to look at both kinds, follow two pointers and compare
//! two texts, some sixteen times for each item of a long list. But most pairs differ
//! in their first bytes. So each key is made into a number that goes where the key
//! goes ([`Key`]), and the numbers are sorted. The values themselves are asked only
//! where two numbers are equal and don't say all there is.
//!
//! That goes for keys that are all of one kind: ints, numbers, texts, or lists of
//! such parts that are as long as one another, where each part is of one kind
//! ([`Column`]). Any others are sorted by comparing them.

use super::order::compare;
use crate::value::{Text, Value};
use std::cmp::Ordering;

/// Fewer keys than this are sorted by comparing them: that costs less than to make
/// a row for each.
const FEW: usize = 12;

/// So many bytes of a text are in its key.
const BYTES: usize = 11;

/// Every int up to this one, on both sides of zero, is a float too.
const EXACT: u64 = 1 << 53;

/// The items of a list in their order, as a list of its own.
pub(super) fn sorted(items: &[Value]) -> Vec<Value> {
    let compared = || {
        let mut items = items.to_vec();
        items.sort_by(compare);
        items
    };
    if items.len() < FEW {
        return compared();
    }
    // Two equal ints are the same, so nothing but the ints is needed.
    let int = |v: &Value| match v {
        Value::Int(x) => Some(*x),
        _ => None,
    };
    if let Some(mut ints) = items.iter().map(int).collect::<Option<Vec<i64>>>() {
        ints.sort_unstable();
        return ints.into_iter().map(Value::Int).collect();
    }
    match places(items) {
        Some(places) => {
            let at = |place: u32| items.get(place as usize).cloned();
            places.into_iter().filter_map(at).collect()
        }
        None => compared(),
    }
}

/// `items` in the order of `keys`, one of them for each.
pub(super) fn sorted_by(keys: Vec<Value>, mut items: Vec<Value>) -> Vec<Value> {
    if let Some(places) = places(&keys) {
        let mut taken = |place: u32| {
            let item = items.get_mut(place as usize)?;
            Some(std::mem::replace(item, Value::Null))
        };
        return places.into_iter().filter_map(&mut taken).collect();
    }
    let mut keyed: Vec<(Value, Value)> = keys.into_iter().zip(items).collect();
    keyed.sort_by(|x, y| compare(&x.0, &y.0));
    keyed.into_iter().map(|(_, item)| item).collect()
}

/// What a value begins with, as a number. Of two values of one kind the one that
/// goes first has the smaller one, or both have the same.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct Key(u64, u32);

/// What all keys are, or one part of them all.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Column {
    Ints,
    /// Floats, or both. Every int there is a float too.
    Numbers,
    /// Texts that all begin with the same so many bytes, 0 or at least eight. Those say
    /// nothing, so a key starts behind them: names in one folder, addresses of one site.
    Texts(usize),
}

/// What the values of a column have been so far.
#[derive(Default)]
struct Seen {
    ints: bool,
    floats: bool,
    /// An int that no float is.
    long: bool,
    /// The first text, and with how many of its bytes the others begin as well
    /// ([`alike`]).
    texts: Option<(Text, usize)>,
}

impl Seen {
    /// One value more. `false` where it's of a kind that no column has.
    fn add(&mut self, v: &Value) -> bool {
        match v {
            Value::Int(x) => {
                self.ints = true;
                self.long |= x.unsigned_abs() > EXACT;
            }
            Value::Float(_) => self.floats = true,
            Value::Str(s) => {
                let (first, shared) = self.texts.get_or_insert_with(|| (s.clone(), s.len()));
                *shared = alike(first.as_bytes(), s.as_bytes(), *shared);
            }
            _ => return false,
        }
        true
    }

    /// The column they make, where they are of one kind.
    fn column(&self) -> Option<Column> {
        match (self.ints, self.floats, &self.texts) {
            (true, false, None) => Some(Column::Ints),
            (_, true, None) if !self.long => Some(Column::Numbers),
            (false, false, Some((_, shared))) => Some(Column::Texts(*shared)),
            _ => None,
        }
    }
}

/// With how many bytes, `most` at the most, the two begin alike. 0 for fewer than
/// eight: a key has room for those.
fn alike(a: &[u8], b: &[u8], most: usize) -> usize {
    match (a.first_chunk::<8>(), b.first_chunk::<8>()) {
        (Some(x), Some(y)) if x == y => {
            let both = a.iter().zip(b).take(most);
            both.take_while(|(a, b)| a == b).count()
        }
        _ => 0,
    }
}

impl Column {
    fn key(self, v: &Value) -> Key {
        match (self, v) {
            (Column::Ints, Value::Int(x)) => Key(x.cast_unsigned() ^ (1 << 63), 0),
            (Column::Texts(shared), Value::Str(s)) => {
                text(s.as_bytes().get(shared..).unwrap_or_default())
            }
            _ => Key(number(v.as_f64().unwrap_or(f64::NAN)), 0),
        }
    }

    /// Two values with this key are equal.
    fn says_all(self, key: Key) -> bool {
        !matches!(self, Column::Texts(_)) || (key.1 & 0xff) as usize <= BYTES
    }
}

/// A float as a number that goes where the float goes: a NaN behind all others, and
/// zero where minus zero goes.
fn number(x: f64) -> u64 {
    if x.is_nan() {
        return u64::MAX;
    }
    let bits = (x + 0.0).to_bits();
    match bits >> 63 {
        0 => bits | 1 << 63,
        _ => !bits,
    }
}

/// The first bytes of what's left of a text, and behind them how long that is: of two that begin
/// alike and end in there, the one that ends first goes first. All longer ones say
/// the same, one more than there is room for.
fn text(s: &[u8]) -> Key {
    let mut first = [0; BYTES + 1];
    for (to, from) in first.iter_mut().zip(s.iter().take(BYTES)) {
        *to = *from;
    }
    let [a, b, c, d, e, f, g, h, rest @ ..] = first;
    let [i, j, k, _] = rest;
    let long = s.len().min(BYTES + 1) as u8;
    Key(
        u64::from_be_bytes([a, b, c, d, e, f, g, h]),
        u32::from_be_bytes([i, j, k, long]),
    )
}

/// A key and its place among the others, as one number: the key's bits in front.
fn row(key: Key, place: u32) -> u128 {
    u128::from(key.0) << 64 | u128::from(key.1) << 32 | u128::from(place)
}

/// The place in a [`row`].
fn place(row: u128) -> u32 {
    row as u32
}

/// The places of `keys` in their order, equal ones as they stand. `None` where there
/// are few, or where they aren't of one kind.
fn places(keys: &[Value]) -> Option<Vec<u32>> {
    if keys.len() < FEW || u32::try_from(keys.len()).is_err() {
        return None;
    }
    let rows = match keys.first()? {
        Value::List(first) => {
            let width = first.borrow().len();
            by_parts(keys, width)?
        }
        _ => {
            let mut seen = Seen::default();
            let column = match keys.iter().all(|key| seen.add(key)) {
                true => seen.column()?,
                false => return None,
            };
            let key = |v| column.key(v);
            let ties = |a: u32, b: u32| both(keys, a, b).map_or(Ordering::Equal, by_comparing);
            in_order(keys.iter().map(key), |key| column.says_all(key), ties)
        }
    };
    Some(rows.into_iter().map(place).collect())
}

/// The two keys at these places.
fn both(keys: &[Value], a: u32, b: u32) -> Option<(&Value, &Value)> {
    keys.get(a as usize).zip(keys.get(b as usize))
}

fn by_comparing((a, b): (&Value, &Value)) -> Ordering {
    compare(a, b)
}

/// The rows of `keys`, in order. Where two keys are equal and don't say all
/// (`says_all`), `ties` compares what is at the two places. Where that's equal too, the
/// first stays the first.
fn in_order(
    keys: impl Iterator<Item = Key>,
    says_all: impl Fn(Key) -> bool,
    ties: impl Fn(u32, u32) -> Ordering,
) -> Vec<u128> {
    let mut all = true;
    let rows = keys.zip(0..).map(|(key, place)| {
        all &= says_all(key);
        row(key, place)
    });
    let mut rows: Vec<u128> = rows.collect();
    if all {
        rows.sort_unstable();
        return rows;
    }
    rows.sort_unstable_by(|a, b| {
        if (a ^ b) >> 32 != 0 {
            return a.cmp(b);
        }
        ties(place(*a), place(*b)).then(a.cmp(b))
    });
    rows
}

/// The rows of keys that are lists of `width` parts, each part of one kind.
fn by_parts(keys: &[Value], width: usize) -> Option<Vec<u128>> {
    let fits = |key: &Value| matches!(key, Value::List(parts) if parts.borrow().len() == width);
    if width == 0 || !keys.iter().all(fits) {
        return None;
    }
    let columns: Vec<Column> = (0..width)
        .map(|n| column_of_parts(keys, n))
        .collect::<Option<_>>()?;
    let (first, behind) = columns.split_first()?;
    let key_of = |column: &Column, key: &Value, n: usize| match key {
        Value::List(parts) => parts.borrow().get(n).map(|part| column.key(part)),
        _ => None,
    };
    // The keys of the parts behind the first, those of one list side by side.
    let mut parts = Vec::with_capacity(keys.len() * behind.len());
    for key in keys {
        for (n, column) in behind.iter().enumerate() {
            parts.push(key_of(column, key, n + 1)?);
        }
    }
    let part = |place: u32, n: usize| parts.get(place as usize * behind.len() + n).copied();
    let whole = |a: u32, b: u32, n: usize| match both(keys, a, b) {
        Some((Value::List(x), Value::List(y))) => {
            let (x, y) = (x.borrow(), y.borrow());
            x.get(n).zip(y.get(n)).map_or(Ordering::Equal, by_comparing)
        }
        _ => Ordering::Equal,
    };
    let ties = |a: u32, b: u32| {
        // The first part's keys are equal.
        let shared = keys.get(a as usize).and_then(|key| key_of(first, key, 0));
        if !shared.is_some_and(|key| first.says_all(key)) {
            let found = whole(a, b, 0);
            if found.is_ne() {
                return found;
            }
        }
        for (n, column) in behind.iter().enumerate() {
            let (x, y) = (part(a, n), part(b, n));
            let mut found = x.cmp(&y);
            if found.is_eq() && !x.is_some_and(|key| column.says_all(key)) {
                found = whole(a, b, n + 1);
            }
            if found.is_ne() {
                return found;
            }
        }
        Ordering::Equal
    };
    let firsts = keys.iter().filter_map(|key| key_of(first, key, 0));
    let alone = behind.is_empty();
    Some(in_order(firsts, |key| alone && first.says_all(key), ties))
}

/// What part `n` of all these lists is.
fn column_of_parts(keys: &[Value], n: usize) -> Option<Column> {
    let mut seen = Seen::default();
    let mut fits = |key: &Value| match key {
        Value::List(parts) => parts.borrow().get(n).is_some_and(|part| seen.add(part)),
        _ => false,
    };
    keys.iter().all(&mut fits).then_some(())?;
    seen.column()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Numbers by a generator whose every value is known.
    struct Random(u64);

    impl Random {
        fn below(&mut self, limit: u64) -> u64 {
            self.0 = self.0 * 16_807 % 2_147_483_647;
            self.0 % limit
        }

        fn one<T: Clone>(&mut self, of: &[T]) -> T {
            of[self.below(of.len() as u64) as usize].clone()
        }

        fn text(&mut self) -> Value {
            let letters = ["a", "b", "ab", "\0", "é", "\u{1F6AC}", "z", "abcdefgh"];
            let many = self.below(6);
            Value::str((0..many).map(|_| self.one(&letters)).collect::<String>())
        }

        fn int(&mut self) -> Value {
            let ends = [i64::MIN, i64::MIN + 1, -1, 0, 1, i64::MAX - 1, i64::MAX];
            Value::Int(match self.below(4) {
                0 => self.one(&ends),
                _ => self.below(20) as i64 - 10,
            })
        }

        fn float(&mut self) -> Value {
            let ends = [
                f64::NAN,
                -f64::NAN,
                f64::INFINITY,
                f64::NEG_INFINITY,
                0.0,
                -0.0,
                f64::MIN_POSITIVE,
                -f64::MIN_POSITIVE,
            ];
            Value::float(match self.below(3) {
                0 => self.one(&ends),
                _ => self.below(40) as f64 / 4.0 - 5.0,
            })
        }

        fn number(&mut self) -> Value {
            match self.below(2) {
                0 => self.float(),
                _ => Value::Int(self.below(20) as i64 - 10),
            }
        }

        /// A value of the kind that `kind` names, or of any.
        fn of(&mut self, kind: char) -> Value {
            match kind {
                'i' => self.int(),
                'f' => self.float(),
                'n' => self.number(),
                't' => self.text(),
                'T' => Value::str(self.one(&["Perth", "Geraldton", "Broome", ""])),
                'p' => match self.text() {
                    Value::Str(s) => Value::str(format!("some/folder/{}", &*s)),
                    _ => Value::Null,
                },
                _ => match self.below(6) {
                    0 => Value::Null,
                    1 => Value::bool(self.below(2) == 0),
                    2 => Value::list(vec![self.int()]),
                    3 => self.text(),
                    4 => self.float(),
                    _ => self.int(),
                },
            }
        }

        /// So many keys. One letter is a plain key, more are the parts of a list.
        fn keys(&mut self, kinds: &str, many: usize) -> Vec<Value> {
            let mut key = || match kinds.len() {
                1 => self.of(kinds.chars().next().expect("a kind")),
                _ => Value::list(kinds.chars().map(|kind| self.of(kind)).collect()),
            };
            (0..many).map(|_| key()).collect()
        }
    }

    /// What tells two values apart that are equal in the order: minus zero, a NaN's sign.
    fn exactly(v: &Value) -> String {
        match v {
            Value::Float(x) => format!("{:?} {:x}", x.get(), x.get().to_bits()),
            Value::List(items) => items.borrow().iter().map(exactly).collect(),
            _ => v.repr(),
        }
    }

    #[test]
    fn it_is_the_order_that_comparing_gives() {
        let mut random = Random(11);
        // With what they're made of, and whether that's of one kind.
        let families = [
            ("i", true),
            ("f", true),
            ("n", true),
            ("t", true),
            ("T", true),
            ("p", true),
            ("pp", true),
            ("Ti", true),
            ("ti", true),
            ("it", true),
            ("nTt", true),
            ("ffi", true),
            ("x", false),
            ("ix", false),
            ("xt", false),
        ];
        for (kinds, of_one) in families {
            let mut by_keys = 0;
            for many in (0..40).chain([100, 1_000]) {
                let keys = random.keys(kinds, many);
                let mut want: Vec<(Value, i64)> = keys.iter().cloned().zip(0..).collect();
                want.sort_by(|a, b| compare(&a.0, &b.0));
                let items = (0..many as i64).map(Value::Int).collect();
                let got = sorted_by(keys.clone(), items);
                let place = |v: &Value| match v {
                    Value::Int(at) => *at,
                    _ => panic!("no place"),
                };
                let got: Vec<i64> = got.iter().map(place).collect();
                let places: Vec<i64> = want.iter().map(|(_, at)| *at).collect();
                assert_eq!(got, places, "{kinds}, {many}");
                let got: Vec<String> = sorted(&keys).iter().map(exactly).collect();
                let want: Vec<String> = want.iter().map(|(key, _)| exactly(key)).collect();
                assert_eq!(got, want, "{kinds}, {many}");
                by_keys += usize::from(super::places(&keys).is_some());
            }
            assert_eq!(by_keys > 25, of_one, "{kinds}: {by_keys} by their keys");
        }
    }

    #[test]
    fn lists_that_are_not_alike_are_compared() {
        let ints = |of: &[i64]| Value::list(of.iter().copied().map(Value::Int).collect());
        let mut keys = vec![ints(&[1, 2]); 20];
        assert!(places(&keys).is_some());
        for odd in [ints(&[1]), ints(&[]), ints(&[1, 2, 3]), Value::Int(1)] {
            keys[7] = odd;
            assert!(places(&keys).is_none());
            keys.rotate_left(7);
            assert!(places(&keys).is_none());
            keys = vec![ints(&[1, 2]); 20];
        }
        assert!(places(&vec![ints(&[]); 20]).is_none());
        // An int that no float is, beside a float.
        let mut long = vec![Value::Int(1); 20];
        long[3] = Value::Int((1 << 53) + 1);
        assert!(places(&long).is_some());
        long[4] = Value::float(0.5);
        assert!(places(&long).is_none());
    }

    #[test]
    fn a_key_never_contradicts_its_value() {
        let mut random = Random(5);
        for (kinds, column) in [
            ("i", Column::Ints),
            ("n", Column::Numbers),
            ("t", Column::Texts(0)),
        ] {
            let values = random.keys(kinds, 300);
            for a in &values {
                for b in &values {
                    let (x, y) = (column.key(a), column.key(b));
                    let goes = compare(a, b);
                    match x.cmp(&y) {
                        Ordering::Equal if !column.says_all(x) => {}
                        found => assert_eq!(found, goes, "{} {}", a.repr(), b.repr()),
                    }
                }
            }
        }
    }
}
