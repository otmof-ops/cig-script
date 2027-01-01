// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! A value as JSON text, written from the value itself in one walk, in the words that
//! `serde_json` has for the tree that [`super::Tree`] makes of it.
//!
//! Most of what is written are records: maps with the keys of the one before. So from the
//! second one on, keys go out as they are kept in [`Pieces`], in quotes already, each with
//! the comma in front of it and the colon behind.
//!
//! **A key and a short value are written with one look for room.** Short is what [`brief`] has
//! room for, 40 bytes: a text of up to 32 has two quotes more, a whole number has at most twenty,
//! and a float with up to three digits behind its point has seventeen. Whatever is longer looks
//! for room by itself.
//!
//! **Short values one after another are written by a loop of their own** ([`plain_fields`],
//! [`plain_items`]), which holds nothing but the place in the text and the values. Whoever has the
//! list or the map takes over at the first that isn't short.
//!
//! The walk goes into a list or a map by a call, up to [`NEAR`] of them. What lies further
//! in goes by a list of what is open ([`Far`]) and not by the thread's stack, so a value may
//! be nested as deep as memory goes.

use super::out::Out;
use super::quoted::{self, quoted};
use super::{contains_itself, no_json, not_finite, Of};
use crate::diagnostics::{runtime, Diagnostic};
use crate::shape::Key;
use crate::syntax::span::Span;
use crate::value::{int_bytes, may_go_on, short_float, taken_apart, too_long, until_a_look};
use crate::value::{List, Map, Value};
use std::collections::HashSet;

/// `v` as JSON behind `out`, in one line or `pretty`.
pub(super) fn write(out: &mut Vec<u8>, v: &Value, pretty: bool) -> Result<(), Diagnostic> {
    Writer::behind(out, pretty, v).one(v)
}

/// So many lists and maps are gone into by calls, and looked through one after another for
/// a value that contains itself. That is quicker than a set, and hardly a value is deeper.
pub(super) const NEAR: usize = 32;

/// So many plain items of a list are written before somebody asks how long the text is by now.
const AT_ONCE: usize = 4096;

/// A line is indented by two blanks a level, and below this level no further. The text of a deep
/// value would grow by the square of its depth, and nobody reads that by eye.
const INDENTED: usize = 64;

struct Writer<'a> {
    out: Out<'a>,
    pretty: bool,
    /// What is written, all of it.
    whole: &'a Value,
    /// How long the text may get before somebody asks whether there is memory for the rest
    /// ([`Writer::may_go_on`]).
    most: usize,
    /// How long it will be, once somebody has looked and if that's known ([`Value::text_length`]).
    long: Option<Option<u128>>,
    /// Where the lists and maps lie that the walk is inside of, up to [`NEAR`] of them.
    places: [usize; NEAR],
    /// How many those are.
    deep: usize,
    pieces: Pieces,
    /// What lies further in, once the walk has been there.
    far: Option<Box<Far>>,
}

/// The lists and maps that lie further in than [`NEAR`].
#[derive(Default)]
struct Far {
    /// Those that the walk is inside of. It is in the last one.
    open: Vec<Open>,
    /// Where they lie.
    places: HashSet<usize>,
}

/// A list or a map that is being written.
struct Open {
    /// The place where the walk goes on in it.
    at: usize,
    /// Whether a part of it is written.
    any: bool,
    of: Of,
}

/// `v` at the beginning of `to`, if it is short: so many bytes it takes.
#[inline(always)]
fn brief(v: &Value, to: &mut [u8; quoted::ROOM]) -> Option<usize> {
    let (word, many) = match v {
        Value::Str(text) => return quoted::short(to, text.as_bytes()),
        Value::Int(i) => return Some(digits(*i, to)),
        Value::Null => (*b"null    ", 4),
        Value::Bool(b) if b.get() => (*b"true    ", 4),
        Value::Bool(_) => (*b"false   ", 5),
        Value::Float(f) => return short_float(f.get(), to.first_chunk_mut()?),
        _ => return None,
    };
    *to.first_chunk_mut()? = word;
    Some(many)
}

/// `i` at the beginning of `to`: so many bytes it takes.
///
/// Most have fewer than nine digits. Those are taken apart all at once, and written by one store.
#[inline(always)]
fn digits(i: i64, to: &mut [u8; quoted::ROOM]) -> usize {
    let n = i.unsigned_abs();
    let sign = usize::from(i < 0);
    if n < 100_000_000 {
        let digits = taken_apart(n / 10_000, n % 10_000);
        // Of nothing but zeros the last one stays.
        let zeros = (digits.trailing_zeros() / 8).min(7) as usize;
        let word = (digits | 0x3030_3030_3030_3030) >> (8 * zeros);
        to[0] = b'-';
        if let Some(to) = to[sign..].first_chunk_mut() {
            *to = word.to_le_bytes();
        }
        return sign + 8 - zeros;
    }
    let mut last = [0; 20];
    let text = int_bytes(i, &mut last);
    to[..text.len()].copy_from_slice(text);
    text.len()
}

impl<'a> Writer<'a> {
    fn behind(out: &'a mut Vec<u8>, pretty: bool, whole: &'a Value) -> Writer<'a> {
        Writer {
            out: Out::behind(out),
            pretty,
            whole,
            most: until_a_look(),
            long: None,
            places: [0; NEAR],
            deep: 0,
            pieces: Pieces::default(),
            far: None,
        }
    }
}

impl Writer<'_> {
    /// Writes `v`.
    #[inline(always)]
    fn one(&mut self, v: &Value) -> Result<(), Diagnostic> {
        match brief(v, self.out.room()) {
            Some(many) => {
                self.out.wrote(many);
                Ok(())
            }
            None => self.other(v),
        }
    }

    /// [`Writer::one`] where a list or a map is as likely as anything else: those aren't asked
    /// whether they are short.
    #[inline]
    fn any(&mut self, v: &Value) -> Result<(), Diagnostic> {
        match v {
            Value::Map(_) | Value::List(_) => self.other(v),
            _ => self.one(v),
        }
    }

    /// [`Writer::one`] for what isn't short: a long text or one with escapes, a float with many
    /// digits, a list, a map, and what has no JSON.
    #[inline(never)]
    fn other(&mut self, v: &Value) -> Result<(), Diagnostic> {
        match v {
            Value::Str(text) => {
                self.may_take(text)?;
                quoted::long(&mut self.out, text.as_bytes());
                Ok(())
            }
            Value::List(list) if self.deep < NEAR => self.list(list),
            Value::Map(map) if self.deep < NEAR => self.map(map),
            Value::List(list) => self.further_in(Of::List(List::clone(list))),
            Value::Map(map) => self.further_in(Of::Map(Map::clone(map))),
            Value::Float(f) if f.get().is_finite() => {
                self.may_go_on()?;
                // The longest one has 24 bytes: a sign, seventeen digits, a point and a power.
                let room: &mut [u8; FLOAT] = self.out.room();
                let mut to = room.as_mut_slice();
                serde_json::to_writer(&mut to, &f.get())
                    .map_err(|e| runtime(format!("json: {e}")))?;
                let left = to.len();
                self.out.wrote(FLOAT - left);
                Ok(())
            }
            Value::Float(_) => Err(not_finite()),
            other => Err(no_json(other)),
        }
    }

    fn list(&mut self, list: &List) -> Result<(), Diagnostic> {
        self.goes_into(List::address(list), list.is_open())?;
        self.out.push(b'[');
        let mut any = false;
        list.look().in_pieces(|items| {
            if self.pretty {
                for v in items {
                    self.may_go_on()?;
                    self.part(&mut any);
                    self.one(v)?;
                }
                return Ok(());
            }
            any |= !items.is_empty();
            self.each_with_its_comma(items)
        })?;
        if !self.pretty {
            // In place of the last comma comes the end.
            self.out.back(usize::from(any));
        }
        self.comes_out(self.pretty && any, b']');
        Ok(())
    }

    fn each_with_its_comma(&mut self, items: &[Value]) -> Result<(), Diagnostic> {
        let mut n = 0;
        while let Some(v) = items.get(n) {
            // (A list of records doesn't look for plain ones between each two of them.)
            if matches!(v, Value::Map(_) | Value::List(_)) {
                self.other(v)?;
                self.out.push(b',');
                n += 1;
                continue;
            }
            let next = items.get(n..).unwrap_or_default();
            let next = next.get(..AT_ONCE).unwrap_or(next);
            let (many, stop) = plain_items(&mut self.out, next);
            n += many;
            if many == AT_ONCE {
                self.may_go_on()?;
            }
            if let Some(v) = items.get(n) {
                match stop {
                    Stop::Value => self.other(v)?,
                    Stop::Else => self.any(v)?,
                }
                self.out.push(b',');
                n += 1;
            }
        }
        Ok(())
    }

    fn map(&mut self, map: &Map) -> Result<(), Diagnostic> {
        self.goes_into(Map::address(map), map.is_open())?;
        let entries = map.borrow();
        let row = match self.pretty {
            true => None,
            false => entries.as_row(),
        };
        if let Some((keys, values)) = row {
            if let Some(first) = self.pieces.of(keys) {
                self.record(first, keys, values)?;
                self.comes_out(false, b'}');
                return Ok(());
            }
        }
        self.out.push(b'{');
        let mut any = false;
        for (key, v) in entries.iter() {
            self.key(&mut any, key)?;
            self.one(v)?;
        }
        self.comes_out(any, b'}');
        Ok(())
    }

    /// The fields of a record whose pieces begin at `first`, and the bracket in front of them.
    #[inline]
    fn record(&mut self, first: usize, keys: &[Key], values: &[Value]) -> Result<(), Diagnostic> {
        let mut n = 0;
        while let Some(rest) = values.get(n..).filter(|rest| !rest.is_empty()) {
            // (Where a list or a map comes next, there is nothing plain to look for.)
            let stop = match rest.first() {
                Some(Value::Map(_) | Value::List(_)) => Stop::Else,
                _ => {
                    let pieces = self.pieces.of_fields(first + n, rest.len());
                    let (many, stop) = plain_fields(&mut self.out, pieces, rest);
                    n += many;
                    stop
                }
            };
            let (Some(key), Some(v)) = (keys.get(n), values.get(n)) else {
                break;
            };
            match stop {
                Stop::Value => self.other(v)?,
                Stop::Else => {
                    if key.len() > MOST {
                        self.may_take(key)?;
                    }
                    self.pieces.write(&mut self.out, first + n, n == 0, key);
                    self.any(v)?;
                }
            }
            n += 1;
        }
        Ok(())
    }

    /// The walk goes into what lies at `place`, unless it's in there already.
    ///
    /// Whatever it is inside of it reads just now, so that's looked for only if somebody has this
    /// one open (`is_open`): mostly nobody has.
    #[inline]
    fn goes_into(&mut self, place: usize, is_open: bool) -> Result<(), Diagnostic> {
        if is_open
            && self
                .places
                .iter()
                .take(self.deep)
                .any(|in_it| *in_it == place)
        {
            return Err(contains_itself());
        }
        self.may_go_on()?;
        if let Some(next) = self.places.get_mut(self.deep) {
            *next = place;
        }
        self.deep += 1;
        Ok(())
    }

    /// A value is about to be gone into. If the text is long by now, is there memory for all of
    /// it? A list of a few items can have more than any machine: `l = [l, l]`, some forty times.
    #[inline(always)]
    fn may_go_on(&mut self) -> Result<(), Diagnostic> {
        if self.out.len() > self.most {
            self.has_room("")?;
        }
        Ok(())
    }

    /// `next` is about to be written, in quotes.
    #[inline]
    fn may_take(&mut self, next: &str) -> Result<(), Diagnostic> {
        let next_at_most = next.len().saturating_mul(quoted::WIDEST);
        match self.out.len().saturating_add(next_at_most) <= self.most {
            true => Ok(()),
            false => self.has_room(next),
        }
    }

    #[cold]
    #[inline(never)]
    fn has_room(&mut self, next: &str) -> Result<(), Diagnostic> {
        // JSON is hardly ever shorter than the value as `exhale` shows it.
        let whole = self.whole;
        let long = *self.long.get_or_insert_with(|| whole.text_length());
        let now = self.out.len().saturating_add(quoted::length(next));
        self.most = may_go_on(now, long).ok_or_else(|| too_long(Span::default()))?;
        Ok(())
    }

    /// The walk is through with the last one, which has `any` parts.
    #[inline]
    fn comes_out(&mut self, any: bool, end: u8) {
        self.deep -= 1;
        if self.pretty && any {
            self.line(self.deep);
        }
        self.out.push(end);
    }

    /// What stands before the next part of the list or the map that the walk is in,
    /// which has `any` already.
    #[inline]
    fn part(&mut self, any: &mut bool) {
        if std::mem::replace(any, true) {
            self.out.push(b',');
        }
        if self.pretty {
            self.line(self.deep);
        }
    }

    /// The next part of a map, up to its value.
    #[inline]
    fn key(&mut self, any: &mut bool, key: &Key) -> Result<(), Diagnostic> {
        self.part(any);
        if key.len() > MOST || self.out.len() > self.most {
            self.may_take(key)?;
        }
        quoted(&mut self.out, key);
        self.out.push(b':');
        if self.pretty {
            self.out.push(b' ');
        }
        Ok(())
    }

    /// A new line, `deep` steps in.
    fn line(&mut self, deep: usize) {
        self.out.push(b'\n');
        self.out.blanks(2 * deep.min(INDENTED));
    }

    /// Writes a list or a map that lies further in than [`NEAR`], and everything in it.
    #[cold]
    fn further_in(&mut self, of: Of) -> Result<(), Diagnostic> {
        self.enter(of)?;
        while let Some((mut at, mut any, of)) = self.last() {
            let deep = self.deep;
            match &of {
                Of::List(list) => {
                    let items = list.items();
                    while let Some(v) = items.get(at) {
                        self.part(&mut any);
                        at += 1;
                        if self.is_open(v)? {
                            break;
                        }
                    }
                }
                Of::Map(map) => {
                    let entries = map.borrow();
                    while let Some((place, key, v)) = entries.entry_from(at) {
                        self.key(&mut any, key)?;
                        at = place + 1;
                        if self.is_open(v)? {
                            break;
                        }
                    }
                }
            }
            let far = self.far.get_or_insert_with(Default::default);
            if self.deep > deep {
                // A part of it is written first, and then it goes on.
                let here = far.open.len().checked_sub(2);
                if let Some(here) = here.and_then(|here| far.open.get_mut(here)) {
                    (here.at, here.any) = (at, any);
                }
            } else {
                far.open.pop();
                far.places.remove(&of.place());
                let end = match of {
                    Of::List(_) => b']',
                    Of::Map(_) => b'}',
                };
                self.comes_out(any, end);
            }
        }
        Ok(())
    }

    /// The last one that is open further in, and where the walk is in it.
    fn last(&self) -> Option<(usize, bool, Of)> {
        let open = self.far.as_ref()?.open.last()?;
        Some((open.at, open.any, open.of.clone()))
    }

    /// Writes `v`, or the beginning of it if it is a list or a map: that is open then.
    fn is_open(&mut self, v: &Value) -> Result<bool, Diagnostic> {
        let of = match v {
            Value::List(list) => Of::List(List::clone(list)),
            Value::Map(map) => Of::Map(Map::clone(map)),
            _ => return self.one(v).map(|()| false),
        };
        self.enter(of).map(|()| true)
    }

    fn enter(&mut self, of: Of) -> Result<(), Diagnostic> {
        let place = of.place();
        let far = self.far.get_or_insert_with(Default::default);
        if self.places.contains(&place) || !far.places.insert(place) {
            return Err(contains_itself());
        }
        self.may_go_on()?;
        let far = self.far.get_or_insert_with(Default::default);
        self.out.push(match of {
            Of::List(_) => b'[',
            Of::Map(_) => b'{',
        });
        self.deep += 1;
        far.open.push(Open {
            at: 0,
            any: false,
            of,
        });
        Ok(())
    }
}

/// Why a loop over short values ends.
enum Stop {
    /// The next value isn't short. If it has a key, that is written.
    Value,
    /// There is no next one, its key is a long one, or there is no room for it.
    Else,
}

/// Writes the fields of a record for as long as each is a short key and a short value: how many
/// those are, and what ends them.
///
/// A function by itself, as the reader's loops are: the place in the text lies in a register, and
/// nothing has to be remembered beside it.
#[inline(never)]
fn plain_fields(out: &mut Out, pieces: &[Piece], values: &[Value]) -> (usize, Stop) {
    let to = out.rest();
    let (mut end, mut many, mut stop) = (0, 0, Stop::Else);
    while let (Some(piece), Some(v)) = (pieces.get(many), values.get(many)) {
        let room = to.get_mut(end..).and_then(|to| to.first_chunk_mut());
        let Some(room): Option<&mut [u8; MOST + quoted::ROOM]> = room else {
            break;
        };
        if let Some(to) = room.first_chunk_mut() {
            *to = piece.bytes;
        }
        // A long key leaves no room behind it.
        let behind = room.get_mut(piece.len..);
        let Some(behind) = behind.and_then(|to| to.first_chunk_mut()) else {
            break;
        };
        end += piece.len;
        let Some(len) = brief(v, behind) else {
            stop = Stop::Value;
            break;
        };
        end += len;
        many += 1;
    }
    out.wrote(end);
    (many, stop)
}

/// Writes the items of a list for as long as each is short, with a comma behind each: how many
/// those are, and what ends them.
#[inline(never)]
fn plain_items(out: &mut Out, items: &[Value]) -> (usize, Stop) {
    let to = out.rest();
    let (mut end, mut many, mut stop) = (0, 0, Stop::Else);
    while let Some(v) = items.get(many) {
        let room = to.get_mut(end..).and_then(|to| to.first_chunk_mut());
        let Some(room): Option<&mut [u8; quoted::ROOM + 1]> = room else {
            break;
        };
        let Some(len) = room.first_chunk_mut().and_then(|to| brief(v, to)) else {
            stop = Stop::Value;
            break;
        };
        if let Some(to) = room.get_mut(len) {
            *to = b',';
        }
        end += len + 1;
        many += 1;
    }
    out.wrote(end);
    (many, stop)
}

/// The keys of records as they are written. All maps of a shape have one list of keys, and
/// so have those that came with the same data. Nothing is made or let go of while a value is
/// written, so a list is known by where it lies.
#[derive(Default)]
struct Pieces {
    /// The lists that were met, as many as [`KINDS`].
    known: Vec<Known>,
    /// The one that was met last.
    last: usize,
    pieces: Vec<Piece>,
}

struct Known {
    keys: *const Key,
    len: usize,
    /// Where its first piece is, once it was met twice.
    first: Option<usize>,
}

/// So many kinds of records are known. The records of any more are written key by key.
const KINDS: usize = 16;

/// So many bytes a piece has at the most: a key of twenty with its quotes, comma and colon.
/// They are copied all at once, however many it has.
const MOST: usize = 24;

/// Any float has room in so many bytes.
const FLOAT: usize = 32;

/// What stands before a value of a record: `{"name":` before the first one, and
/// `,"name":` before each of the others.
#[derive(Clone, Copy)]
struct Piece {
    bytes: [u8; MOST],
    /// More than [`MOST`] for a longer one. That is written from its key.
    len: usize,
}

impl Pieces {
    /// Where the pieces for a record with these keys begin, if they were met before.
    #[inline]
    fn of(&mut self, keys: &[Key]) -> Option<usize> {
        // One that lies in another comes behind it each time, so the next one is asked first.
        let is_it =
            |known: &Known| std::ptr::eq(known.keys, keys.as_ptr()) && known.len == keys.len();
        let next = self.last + 1;
        let at = match self.known.get(next).is_some_and(is_it) {
            true => next,
            false => match self.known.iter().position(is_it) {
                Some(at) => at,
                None => return self.meet(keys),
            },
        };
        self.last = at;
        match self.known.get(at)?.first {
            Some(first) => Some(first),
            None => self.make(at, keys),
        }
    }

    /// A list of keys that wasn't met before. There are no pieces for its first record.
    #[inline(never)]
    fn meet(&mut self, keys: &[Key]) -> Option<usize> {
        if self.known.len() < KINDS && !keys.is_empty() {
            self.last = self.known.len();
            self.known.push(Known {
                keys: keys.as_ptr(),
                len: keys.len(),
                first: None,
            });
        }
        None
    }

    #[inline(never)]
    fn make(&mut self, at: usize, keys: &[Key]) -> Option<usize> {
        let first = self.pieces.len();
        for (n, key) in keys.iter().enumerate() {
            let mut bytes = [0; MOST];
            let mut text = Vec::with_capacity(MOST);
            Pieces::plain(&mut Out::behind(&mut text), n == 0, key);
            if let Some(to) = bytes.get_mut(..text.len()) {
                to.copy_from_slice(&text);
            }
            let len = text.len();
            self.pieces.push(Piece { bytes, len });
        }
        self.known.get_mut(at)?.first = Some(first);
        Some(first)
    }

    /// So many pieces from the one at `at` on.
    #[inline(always)]
    fn of_fields(&self, at: usize, many: usize) -> &[Piece] {
        let pieces = self.pieces.get(at..);
        pieces.and_then(|all| all.get(..many)).unwrap_or_default()
    }

    /// The piece at `at` behind `out`, which is `key`'s.
    #[inline(always)]
    fn write(&self, out: &mut Out, at: usize, is_first: bool, key: &Key) {
        match self.pieces.get(at) {
            Some(piece) if piece.len <= MOST => {
                *out.room() = piece.bytes;
                out.wrote(piece.len);
            }
            _ => Pieces::long(out, is_first, key),
        }
    }

    /// [`Pieces::write`] of one that is longer than [`MOST`].
    #[cold]
    #[inline(never)]
    fn long(out: &mut Out, is_first: bool, key: &Key) {
        Pieces::plain(out, is_first, key);
    }

    fn plain(out: &mut Out, is_first: bool, key: &Key) {
        out.push(match is_first {
            true => b'{',
            false => b',',
        });
        quoted(out, key);
        out.push(b':');
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shape::Entries;
    use crate::stdlib::json::tests::from_value;
    use crate::syntax::span::Span;

    /// Numbers by a generator whose every value is known.
    struct Random(u64);

    impl Random {
        fn below(&mut self, limit: usize) -> usize {
            self.0 = self.0 * 16_807 % 2_147_483_647;
            self.0 as usize % limit
        }

        /// A key that no other has, of any length around that of a [`Piece`].
        fn key(&mut self, number: usize) -> String {
            let filler = ["", "a", "é", "\"", "\\", "\n", "a b", "name"][self.below(8)];
            format!("{number}{}", filler.repeat(self.below(12)))
        }

        fn value(&mut self, kinds: &[Vec<String>], deep: usize) -> Value {
            match self.below(if deep == 0 { 5 } else { 8 }) {
                0 => Value::Int([0, -1, 7, i64::MIN, i64::MAX, 1_000][self.below(6)]),
                1 => Value::str("said \"yes\"\nand left".repeat(self.below(3))),
                2 => Value::str("a word"),
                3 => [Value::Null, Value::bool(true), Value::bool(false)][self.below(3)].clone(),
                4 => Value::float(self.below(1_000) as f64 / 8.0),
                5 => Value::list(
                    (0..self.below(4))
                        .map(|_| self.value(kinds, deep - 1))
                        .collect(),
                ),
                _ => self.record(kinds, deep - 1),
            }
        }

        /// A record of one of `kinds`.
        fn record(&mut self, kinds: &[Vec<String>], deep: usize) -> Value {
            let kind = &kinds[self.below(kinds.len())];
            let mut made = Entries::new();
            for key in kind {
                made.add_field(key.as_str(), self.value(kinds, deep));
            }
            Value::record(made)
        }
    }

    /// Both ways to write `v`, held to `serde_json`'s of its tree; and for how many kinds of
    /// records there were pieces.
    fn held_to_its_tree(v: &Value) -> usize {
        let tree = from_value(v, Span::default()).expect("a tree");
        let mut pretty = Vec::new();
        write(&mut pretty, v, true).expect("a text");
        let pretty = String::from_utf8(pretty).expect("a text");
        assert_eq!(pretty, serde_json::to_string_pretty(&tree).expect("a text"));
        let mut out = Vec::new();
        let mut to = Writer::behind(&mut out, false, &Value::Null);
        to.one(v).expect("a text");
        assert_eq!(to.deep, 0);
        let made = to.pieces.known.iter().filter(|known| known.first.is_some());
        let made = made.count();
        drop(to);
        let written = String::from_utf8(out).expect("a text");
        assert_eq!(written, serde_json::to_string(&tree).expect("a text"));
        made
    }

    #[test]
    fn records_of_many_kinds_are_written_as_their_trees() {
        let mut random = Random(7);
        for many in [1, 2, 3, KINDS - 1, KINDS, KINDS + 1, 3 * KINDS] {
            let mut kinds: Vec<Vec<String>> = Vec::new();
            for kind in 0..many {
                // A map of more, with a long key in it, is a table.
                let keys = 1 + random.below(8);
                kinds.push((0..keys).map(|n| random.key(kind * 100 + n)).collect());
            }
            let rows = (0..1_000).map(|_| random.record(&kinds, 2)).collect();
            let rows = Value::list(rows);
            let made = held_to_its_tree(&rows);
            assert_eq!(made, many.min(KINDS), "{many} kinds");
            // As data they have other lists of keys, which those that came one behind the other
            // share.
            let mut text = Vec::new();
            write(&mut text, &rows, false).expect("a text");
            let text = String::from_utf8(text).expect("a text");
            let data = crate::stdlib::json::read(&text).expect("a value");
            assert!(held_to_its_tree(&data) > 0, "{many} kinds of data");
            // Some of them lose a key and some get one.
            let Value::List(list) = &data else {
                panic!("a list")
            };
            for (n, row) in list.borrow().iter().enumerate() {
                let Value::Map(row) = row else {
                    panic!("a map")
                };
                let last = row.borrow().last().map(|(key, _)| Key::clone(key));
                match (n % 3, last) {
                    (0, Some(last)) => drop(row.borrow_mut().shift_remove(&last)),
                    (1, _) => drop(row.borrow_mut().insert("more".into(), Value::Int(n as i64))),
                    _ => {}
                }
            }
            held_to_its_tree(&data);
        }
    }

    #[test]
    fn a_number_is_written_as_the_standard_library_writes_it() {
        let mut random = Random(11);
        let mut numbers: Vec<i64> = (0..120_000).collect();
        for power in 0..19 {
            let ten = 10_i64.pow(power);
            numbers.extend([ten - 1, ten, ten + 1, 9 * ten, 3 * ten + ten / 7]);
            // And any with so many digits, or fewer.
            for _ in 0..2_000 {
                let any = ((random.below(1 << 30) << 30) | random.below(1 << 30)) as i64;
                numbers.push(any % ten);
            }
        }
        numbers.extend([99_999_999, 100_000_000, i64::MAX, i64::MAX - 1]);
        for n in numbers {
            for i in [n, -n, i64::MIN + n.unsigned_abs() as i64 % 1_000] {
                let mut to = [b'?'; quoted::ROOM];
                let many = digits(i, &mut to);
                assert_eq!(&to[..many], i.to_string().as_bytes());
            }
        }
    }

    /// A key's piece and what it stands before are written at once, whatever lengths they have.
    #[test]
    fn a_short_value_goes_behind_a_key_of_any_length() {
        let mut values = vec![Value::Null, Value::bool(true), Value::bool(false)];
        values.extend([0, -7, 1234, i64::MIN, i64::MAX].map(Value::Int));
        values.extend((0..=36).map(|n| Value::str("v".repeat(n))));
        values.extend((0..=36).map(|n| Value::str(format!("{}\"", "v".repeat(n)))));
        let few_digits = [0.0, -0.0, 0.5, 0.001, -31.75, 9_999.999, -9_999.999];
        values.extend(few_digits.map(Value::float));
        let many = [10_000.5, 0.1234, -1e300, 5e-324, 1.7976931348623157e308];
        values.extend(many.map(Value::float));
        for len in 0..=24 {
            // Twice, since the first record of a kind has no pieces yet.
            let row = |v: &Value| {
                let mut made = Entries::new();
                for key in ["k".repeat(len), format!("{}é", "m".repeat(len))] {
                    made.add_field(key.as_str(), v.clone());
                }
                Value::record(made)
            };
            let rows = values.iter().flat_map(|v| [row(v), row(v)]).collect();
            assert_eq!(held_to_its_tree(&Value::list(rows)), 1, "{len}");
        }
    }

    /// A script may write a list in a loop over that same list, or over a map in it: somebody
    /// reads them then, and it isn't this walk.
    #[test]
    fn what_somebody_reads_just_now_is_written_all_the_same() {
        let mut made = Entries::new();
        for key in ["a", "b"] {
            made.add_field(key, Value::Int(1));
        }
        let row = Value::record(made);
        let some = Value::list(vec![Value::Int(1), Value::Null]);
        let all = Value::list(vec![row.clone(), row.clone(), some.clone(), some.clone()]);
        let (Value::List(all_of_it), Value::Map(row), Value::List(some)) = (&all, &row, &some)
        else {
            panic!("two lists and a map")
        };
        let reading = (all_of_it.borrow(), row.borrow(), some.borrow());
        assert!(all_of_it.is_open() && row.is_open() && some.is_open());
        assert_eq!(held_to_its_tree(&all), 1);
        drop(reading);
        assert!(!all_of_it.is_open() && !row.is_open() && !some.is_open());
    }

    /// Lists and maps by turns, each with parts in front of the next one and behind it.
    #[test]
    fn what_lies_further_in_is_written_as_its_tree() {
        for deep in [1, NEAR - 2, NEAR - 1, NEAR, NEAR + 1, NEAR + 2, 2 * NEAR] {
            let mut v = Value::str("inside");
            for n in 0..deep {
                let word = Value::str(format!("level {n}"));
                v = match (n + deep) % 2 {
                    // Some lists have it twice, and are twice as long for it.
                    0 if n < 6 => Value::list(vec![word, v.clone(), Value::Int(1), v]),
                    0 => Value::list(vec![word, v, Value::Null]),
                    _ => {
                        let mut made = Entries::new();
                        for (key, v) in [("word", word), ("in it", v), ("n", Value::Int(2))] {
                            made.insert(key.into(), v);
                        }
                        Value::record(made)
                    }
                };
            }
            held_to_its_tree(&v);
        }
    }

    /// `v` holds itself so many levels further in, and that lies so many levels in. It's found
    /// as soon as the walk comes to it again: what stands in front of it is written once.
    #[test]
    fn a_value_in_itself_is_found_on_both_sides_of_the_border() {
        let filler = Value::str("x".repeat(1_000));
        for around in [0, 1, NEAR - 2, NEAR - 1, NEAR, NEAR + 1] {
            for between in [0, 1, 2, NEAR - 1, NEAR, NEAR + 1] {
                let own = Value::list(vec![filler.clone()]);
                let mut v = own.clone();
                for _ in 0..between {
                    v = Value::list(vec![Value::Int(1), v]);
                }
                let Value::List(list) = &own else {
                    panic!("a list")
                };
                list.borrow_mut().push(v);
                let mut v = own.clone();
                for _ in 0..around {
                    v = Value::map([("a".to_string(), v)].into_iter().collect());
                }
                for pretty in [false, true] {
                    let mut out = Vec::new();
                    let said = write(&mut out, &v, pretty).expect_err("no text");
                    assert_eq!(format!("{said:?}"), format!("{:?}", contains_itself()));
                    let fillers = out.iter().filter(|b| **b == b'x').count();
                    assert_eq!(fillers, 1_000, "{around} around, {between} between");
                }
                list.borrow_mut().clear();
            }
        }
    }
}
