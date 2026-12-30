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
//! ([`Column`]). Lists are sorted by their first parts, and then each run of those that
//! are equal by the second ones, and so on. Any other keys are sorted by comparing them.

use super::order::compare;
use crate::value::{Text, Value};
use std::cmp::Ordering;

/// Fewer ints than this are sorted by comparing them, fewer lists, and fewer of any other
/// kind: that costs less than to make a number of each. (Two lists take longest to
/// compare.)
const INTS: usize = 4;
const LISTS: usize = 8;
const OTHERS: usize = 12;

/// So many keys, or fewer, have their numbers on the stack. A block for them would
/// cost as much as the rest of a short sort.
const FEW: usize = 24;

/// Keys that are lists of more parts than this are sorted by comparing them. A script
/// writes two or three, and each part is a call of [`Keys::order`] in the one before.
const PARTS: usize = 16;

/// So many bytes of a text are in its key.
const BYTES: usize = 11;

/// Every int up to this one, on both sides of zero, is a float too.
const EXACT: u64 = 1 << 53;

/// The items of a list in their order, as a list of its own.
pub(super) fn sorted(items: &[Value]) -> Vec<Value> {
    // Two equal ints are the same, so nothing but the ints is needed.
    if items.len() >= INTS && matches!(items.first(), Some(Value::Int(_))) {
        let int = |v: &Value| match v {
            Value::Int(x) => Some(*x),
            _ => None,
        };
        let ints = in_place(items, int, |ints| {
            ints.sort_unstable();
            ints.iter().map(|x| Value::Int(*x)).collect()
        });
        if let Some(ints) = ints {
            return ints;
        }
    }
    let taken = |rows: &[u128]| {
        let mut all = Vec::with_capacity(rows.len());
        all.extend(
            rows.iter()
                .filter_map(|row| items.get(place(*row)).cloned()),
        );
        all
    };
    by_rows(items, taken).unwrap_or_else(|| {
        let mut items = items.to_vec();
        items.sort_by(compare);
        items
    })
}

/// `items` in the order of `keys`, one of them for each.
pub(super) fn sorted_by(keys: Vec<Value>, mut items: Vec<Value>) -> Vec<Value> {
    let taken = |rows: &[u128]| {
        let mut take = |row: &u128| {
            let item = items.get_mut(place(*row))?;
            Some(std::mem::replace(item, Value::Null))
        };
        let mut all = Vec::with_capacity(rows.len());
        all.extend(rows.iter().filter_map(&mut take));
        all
    };
    if let Some(all) = by_rows(&keys, taken) {
        return all;
    }
    let mut keyed: Vec<(Value, Value)> = keys.into_iter().zip(items).collect();
    keyed.sort_by(|x, y| compare(&x.0, &y.0));
    keyed.into_iter().map(|(_, item)| item).collect()
}

/// What `f` makes of the numbers that `number` gives these values, side by side and to be
/// changed: on the stack where there are few. `None` where one of them has none.
fn in_place<N: Copy + Default, T>(
    of: &[Value],
    number: impl Fn(&Value) -> Option<N>,
    f: impl FnOnce(&mut [N]) -> T,
) -> Option<T> {
    let (mut few, mut many);
    let numbers = match of.len() <= FEW {
        true => {
            few = [N::default(); FEW];
            few.get_mut(..of.len())?
        }
        false => {
            many = vec![N::default(); of.len()];
            &mut many[..]
        }
    };
    for (to, v) in numbers.iter_mut().zip(of) {
        *to = number(v)?;
    }
    Some(f(numbers))
}

/// What a value begins with, as a number. Of two values of one kind the one that
/// goes first has the smaller one, or both have the same.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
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
            (Column::Ints, Value::Int(x)) => Key(*x as u64 ^ (1 << 63), 0),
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
    let long = s.len().min(BYTES + 1) as u32;
    let four = |of: Option<&[u8; 4]>| of.map_or(0, |b| u64::from(u32::from_be_bytes(*b)));
    let some = |of: &[u8]| of.iter().fold(0, |all, b| all << 8 | u32::from(*b));
    let (first, behind) = match s.split_first_chunk::<8>() {
        Some((first, behind)) => {
            let behind = behind.get(..3).unwrap_or(behind);
            let behind = some(behind) << (8 * (3 - behind.len()));
            (u64::from_be_bytes(*first), behind)
        }
        // The last four bytes may be some of the first ones too, and say the same there.
        None if s.len() >= 4 => {
            let end = 8 * (8 - s.len());
            (four(s.first_chunk()) << 32 | four(s.last_chunk()) << end, 0)
        }
        None if s.is_empty() => (0, 0),
        None => (u64::from(some(s)) << (8 * (8 - s.len())), 0),
    };
    Key(first, behind << 8 | long)
}

/// A key and its place among the others, as one number: the key's bits in front.
fn row(key: Key, place: usize) -> u128 {
    u128::from(key.0) << 64 | u128::from(key.1) << 32 | place as u128
}

/// The key in a [`row`].
fn key(row: u128) -> Key {
    Key((row >> 64) as u64, (row >> 32) as u32)
}

/// The place in a [`row`].
fn place(row: u128) -> usize {
    row as u32 as usize
}

/// What `f` makes of the [`row`]s of `keys` in their order, equal ones as they stand. `None`
/// where there are very few, or where they aren't of one kind.
fn by_rows<T>(keys: &[Value], f: impl FnOnce(&[u128]) -> T) -> Option<T> {
    let first = keys.first()?;
    let least = match first {
        Value::List(_) => LISTS,
        _ => OTHERS,
    };
    if keys.len() < least || u32::try_from(keys.len()).is_err() {
        return None;
    }
    let (one, several);
    let columns: &[Column] = match first {
        Value::List(first) => {
            let width = first.borrow().len();
            let fits =
                |key: &Value| matches!(key, Value::List(parts) if parts.borrow().len() == width);
            if width == 0 || width > PARTS || !keys.iter().all(fits) {
                return None;
            }
            several = (0..width)
                .map(|n| column(keys, |key, seen| with_part(key, n, |part| seen.add(part))))
                .collect::<Option<Vec<_>>>()?;
            &several
        }
        _ => {
            one = [column(keys, |key, seen| Some(seen.add(key)))?];
            &one
        }
    };
    let keys = Keys { keys, columns };
    let (mut few, mut many);
    let rows = match keys.keys.len() <= FEW {
        true => {
            few = [0; FEW];
            few.get_mut(..keys.keys.len())?
        }
        false => {
            many = vec![0; keys.keys.len()];
            &mut many[..]
        }
    };
    for (at, to) in rows.iter_mut().enumerate() {
        *to = keys.row(at, 0);
    }
    keys.order(rows, 0);
    Some(f(rows))
}

/// What all of `keys` are, or one part of each, which `add` adds to what was seen.
fn column(
    keys: &[Value],
    mut add: impl FnMut(&Value, &mut Seen) -> Option<bool>,
) -> Option<Column> {
    let mut seen = Seen::default();
    let mut fits = |key| add(key, &mut seen) == Some(true);
    keys.iter().all(&mut fits).then_some(())?;
    seen.column()
}

/// What `f` says of part `n` of a key that is a list.
fn with_part<T>(key: &Value, n: usize, f: impl FnOnce(&Value) -> T) -> Option<T> {
    match key {
        Value::List(parts) => parts.borrow().get(n).map(f),
        _ => None,
    }
}

/// Keys, and what each part of them is: of one that is no list there is one.
struct Keys<'a> {
    keys: &'a [Value],
    columns: &'a [Column],
}

impl Keys<'_> {
    /// The row of the key at `place`, by its part `n`.
    fn row(&self, place: usize, n: usize) -> u128 {
        let of = self.keys.get(place).zip(self.columns.get(n));
        let of = of.and_then(|(key, column)| match key {
            Value::List(_) => with_part(key, n, |part| column.key(part)),
            _ => Some(column.key(key)),
        });
        row(of.unwrap_or_default(), place)
    }

    /// Put `rows` in order, whose keys are the same in all parts before `n`: by that part,
    /// and then each run of equal ones by the next.
    fn order(&self, rows: &mut [u128], n: usize) {
        let Some(column) = self.columns.get(n) else {
            return;
        };
        let is_last = n + 1 == self.columns.len();
        match is_last {
            // The place stands behind the key: equal ones stay as they stand.
            true => rows.sort_unstable(),
            false => rows.sort_unstable_by_key(|row| row >> 32),
        }
        if is_last && !matches!(column, Column::Texts(_)) {
            return;
        }
        for run in rows.chunk_by_mut(|a, b| a >> 32 == b >> 32) {
            let [first, _, ..] = run else {
                continue;
            };
            if !column.says_all(key(*first)) {
                run.sort_unstable_by(|a, b| self.compare(*a, *b).then(a.cmp(b)));
            } else if !is_last {
                for row in run.iter_mut() {
                    *row = self.row(place(*row), n + 1);
                }
                self.order(run, n + 1);
            }
        }
    }

    /// The keys of two rows, compared as values.
    #[inline(never)]
    fn compare(&self, a: u128, b: u128) -> Ordering {
        let both = self.keys.get(place(a)).zip(self.keys.get(place(b)));
        both.map_or(Ordering::Equal, |(a, b)| compare(a, b))
    }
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
                by_keys += usize::from(super::by_rows(&keys, |_| ()).is_some());
            }
            assert_eq!(by_keys > 25, of_one, "{kinds}: {by_keys} by their keys");
        }
    }

    #[test]
    fn lists_that_are_not_alike_are_compared() {
        let ints = |of: &[i64]| Value::list(of.iter().copied().map(Value::Int).collect());
        let mut keys = vec![ints(&[1, 2]); 20];
        assert!(by_rows(&keys, |_| ()).is_some());
        for odd in [ints(&[1]), ints(&[]), ints(&[1, 2, 3]), Value::Int(1)] {
            keys[7] = odd;
            assert!(by_rows(&keys, |_| ()).is_none());
            keys.rotate_left(7);
            assert!(by_rows(&keys, |_| ()).is_none());
            keys = vec![ints(&[1, 2]); 20];
        }
        assert!(by_rows(&vec![ints(&[]); 20], |_| ()).is_none());
        // An int that no float is, beside a float.
        let mut long = vec![Value::Int(1); 20];
        long[3] = Value::Int((1 << 53) + 1);
        assert!(by_rows(&long, |_| ()).is_some());
        long[4] = Value::float(0.5);
        assert!(by_rows(&long, |_| ()).is_none());
    }

    /// Part after part would be as many calls, one in the other.
    #[test]
    fn lists_of_very_many_parts_are_compared() {
        for width in [PARTS, PARTS + 1, 50_000] {
            let key = |last: i64| {
                let mut parts = vec![Value::Int(7); width];
                parts[width - 1] = Value::Int(last);
                Value::list(parts)
            };
            let keys: Vec<Value> = [5, 3, 9, 3, 1, 8, 2, 6, 3, 4].map(key).into();
            assert_eq!(by_rows(&keys, |_| ()).is_some(), width == PARTS);
            let got = sorted_by(keys, (0..10).map(Value::Int).collect());
            let got: Vec<String> = got.iter().map(Value::repr).collect();
            assert_eq!(got, ["4", "6", "1", "3", "8", "9", "0", "7", "5", "2"]);
        }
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
