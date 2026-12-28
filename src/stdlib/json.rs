// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! JSON in and out.

use super::b;
use crate::burn::{Decision, Op};
use crate::diagnostics::{runtime, type_error, Diagnostic};
use crate::interp::Interp;
use crate::shape::{Entries, Key};
use crate::syntax::span::Span;
use crate::value::{expect_str, Builtin, Effect, Items, Value};
use serde::de::{DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::ser::Serialize;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;

pub static TABLE: &[Builtin] = &[
    b("json.parse", Effect::Pure, 1, Some(1), parse),
    b("json.stringify", Effect::Pure, 1, Some(2), stringify),
    b("json.load", Effect::Read, 1, Some(1), load),
    b("json.save", Effect::Write, 2, Some(3), save),
];

/// A parsed document as a value. Each key is copied out of the document
/// into the string the map holds: text that is still to be parsed goes
/// through [`read`], which makes a key once.
pub fn to_value(j: serde_json::Value) -> Value {
    match j {
        serde_json::Value::Null => Value::Null,
        serde_json::Value::Bool(b) => Value::bool(b),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Value::Int(i)
            } else {
                Value::float(n.as_f64().unwrap_or(f64::NAN))
            }
        }
        serde_json::Value::String(s) => Value::str(s),
        serde_json::Value::Array(items) => Value::list(items.into_iter().map(to_value).collect()),
        serde_json::Value::Object(map) => {
            let mut out = Entries::unshaped(map.len());
            for (k, v) in map {
                out.insert(Key::from(k.as_str()), to_value(v));
            }
            // With no entry it is the new map a script's `{}` is.
            if out.is_empty() {
                out.clear();
            }
            Value::record(out)
        }
    }
}

/// JSON text as a value, read in one pass with no document built in
/// between: the value [`to_value`] gives for what `serde_json` parses,
/// and its error where the text is no JSON.
///
/// A key is made once. An array's objects mostly repeat their keys, and
/// an object whose key at some place is the key the object before it
/// has at that place shares that string: found by one compare with the
/// key at that place, and no table of the keys seen.
pub fn read(text: &str) -> Result<Value, serde_json::Error> {
    let mut de = serde_json::Deserializer::from_str(text);
    let value = Reading(None).deserialize(&mut de)?;
    de.end()?;
    Ok(value)
}

/// So many levels of a text that cig wrote itself are read, and so many it writes.
pub const OWN_LEVELS: usize = 10_000;

/// [`read`] of a text that cig wrote itself, with no more than [`OWN_LEVELS`]: a value that a
/// script made nests as deep as it likes, and `serde_json` reads 128 levels.
pub fn read_own(text: &[u8]) -> Result<Value, serde_json::Error> {
    read_slice(text).or_else(|_| {
        let mut de = serde_json::Deserializer::from_slice(text);
        de.disable_recursion_limit();
        let value = Reading(None).deserialize(&mut de)?;
        de.end()?;
        Ok(value)
    })
}

/// [`read`] of bytes.
pub fn read_slice(bytes: &[u8]) -> Result<Value, serde_json::Error> {
    let mut de = serde_json::Deserializer::from_slice(bytes);
    let value = Reading(None).deserialize(&mut de)?;
    de.end()?;
    Ok(value)
}

/// One value being read, and the value it most likely repeats the keys
/// of: the item before it in its array, or what the object before its
/// own has at its place.
struct Reading<'t>(Option<&'t Value>);

impl<'de> DeserializeSeed<'de> for Reading<'_> {
    type Value = Value;

    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Value, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Reading<'_> {
    type Value = Value;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("any valid JSON value")
    }

    fn visit_bool<E>(self, b: bool) -> Result<Value, E> {
        Ok(Value::bool(b))
    }

    fn visit_i64<E>(self, i: i64) -> Result<Value, E> {
        Ok(Value::Int(i))
    }

    fn visit_u64<E>(self, u: u64) -> Result<Value, E> {
        // Past an int's range a number is a float, as it is in
        // `to_value`.
        Ok(i64::try_from(u).map_or(Value::float(u as f64), Value::Int))
    }

    fn visit_f64<E>(self, f: f64) -> Result<Value, E> {
        Ok(Value::float(f))
    }

    fn visit_str<E>(self, s: &str) -> Result<Value, E> {
        Ok(Value::str(s))
    }

    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_none<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<Value, D::Error> {
        d.deserialize_any(self)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        // The first item is read against the first item of the list this
        // one repeats, and each one after against the item before it.
        let like = match self.0 {
            Some(Value::List(l)) => l.try_borrow().ok(),
            _ => None,
        };
        let mut items: Vec<Value> = Vec::new();
        loop {
            let before = items.last().or_else(|| like.as_ref()?.first());
            match seq.next_element_seed(Reading(before))? {
                Some(item) => items.push(item),
                None => break,
            }
        }
        Ok(Value::list(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let before = match self.0 {
            Some(Value::Map(m)) => Some(m),
            _ => None,
        };
        let held = before.and_then(|m| m.try_borrow().ok());
        let like = held.as_deref();
        // Room as the object before it had, up to a row: an object after
        // a large one starts small, and as a row.
        let room = like.map_or(0, Entries::len).min(crate::shape::RECORD);
        let mut repeats = false;
        let made = Value::try_record_with(|out| {
            // For as long as its keys are those of the object before it, each in
            // its place, there is nothing to keep of this one but its values.
            let mut values = like.map(|_| Vec::with_capacity(room));
            let mut entries = like.map(Entries::iter);
            if like.is_none() {
                out.for_data(room);
            }
            loop {
                // What the one before it has at the place a new key goes to. A key
                // the object has twice keeps its first place and takes its last
                // value, so that place is the count so far.
                let there = match values {
                    Some(_) => entries.as_mut().and_then(Iterator::next),
                    None => like.and_then(|like| like.get_index(out.len())),
                };
                let Some(key) = map.next_key_seed(KeyAt(there.map(|(key, _)| key)))? else {
                    break;
                };
                let before = match &key {
                    None => there.map(|(_, value)| value),
                    Some(_) => {
                        // Another key than the one there: it has a list of its own
                        // from here on.
                        if let (Some(like), Some(values)) = (like, values.take()) {
                            out.fill_like(like, values);
                            out.reshape();
                        }
                        None
                    }
                };
                let value = map.next_value_seed(Reading(before))?;
                match &mut values {
                    Some(values) => values.push(value),
                    None => {
                        let shared = || there.map(|(key, _)| key.clone());
                        if let Some(key) = key.or_else(shared) {
                            out.insert(key, value);
                        }
                    }
                }
            }
            if let (Some(like), Some(values)) = (like, values) {
                repeats = values.len() == like.len();
                out.fill_like(like, values);
            }
            // One with no key is the new map a script's `{}` is.
            if out.is_empty() {
                out.clear();
            }
            Ok(())
        })?;
        drop(held);
        // An object after another is a record, and so is the one it repeats. One by
        // itself is when a script reads it.
        if let (Some(before), Value::Map(made)) = (before, &made) {
            if !repeats {
                made.borrow_mut().read_by_name();
            } else if before.borrow().is_unasked() {
                before.borrow_mut().read_by_name();
                made.borrow_mut().repeats(&before.borrow());
            }
        }
        Ok(made)
    }
}

/// An object's key being read, and the key it most likely is: the one that
/// the object before it has at the place this one goes to if it is new.
struct KeyAt<'t>(Option<&'t Key>);

impl<'de> DeserializeSeed<'de> for KeyAt<'_> {
    /// The key; `None` where it is the other object's, which is no key to
    /// make and none to count.
    type Value = Option<Key>;

    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Option<Key>, D::Error> {
        d.deserialize_str(self)
    }
}

impl Visitor<'_> for KeyAt<'_> {
    type Value = Option<Key>;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a string key")
    }

    fn visit_str<E>(self, s: &str) -> Result<Option<Key>, E> {
        match self.0 {
            Some(key) if **key == *s => Ok(None),
            _ => Ok(Some(Key::from(s))),
        }
    }
}

/// `v` as JSON text, in one line or `pretty`, for the builtin `name`: written from the
/// value itself in one walk, in the words `serde_json` has for the tree that
/// [`Tree`] makes of it. Where the walk is lies in a list, not on the thread's
/// stack, so a value may be nested as deep as memory goes.
fn text_of(v: &Value, pretty: bool, name: &str, span: Span) -> Result<String, Diagnostic> {
    let mut to = Writer {
        out: Vec::with_capacity(128),
        pretty,
        open: Vec::new(),
        far: HashSet::new(),
    };
    to.all(v).map_err(|wrong| wrong.at(span))?;
    // Every word is made of whole characters, so this fails for no value.
    String::from_utf8(to.out).map_err(|e| runtime(format!("{name}: {e}")).at(span))
}

/// A list or a map that is being written.
struct Open {
    /// The place where the walk goes on in it.
    at: usize,
    /// Whether a part of it is written.
    any: bool,
    of: Of,
}

#[derive(Clone)]
enum Of {
    List(Rc<RefCell<Items>>),
    Map(Rc<RefCell<Entries>>),
}

impl Of {
    /// Where it lies: two that are written at once are one, if that's the same.
    fn place(&self) -> usize {
        match self {
            Of::List(list) => Rc::as_ptr(list).cast::<()>() as usize,
            Of::Map(map) => Rc::as_ptr(map).cast::<()>() as usize,
        }
    }
}

struct Writer {
    out: Vec<u8>,
    pretty: bool,
    /// The lists and maps that the walk is inside of. It is in the last one.
    open: Vec<Open>,
    /// The places of those that lie further in than [`NEAR`].
    far: HashSet<usize>,
}

/// So many open lists and maps are looked through one after another for a value that
/// contains itself. That is quicker than a set, and hardly a value is deeper.
const NEAR: usize = 32;

impl Writer {
    fn all(&mut self, v: &Value) -> Result<(), Diagnostic> {
        self.one(v)?;
        while let Some(Open {
            mut at,
            mut any,
            of,
        }) = self.open.last().map(|o| Open {
            of: o.of.clone(),
            ..*o
        }) {
            let deep = self.open.len();
            match &of {
                Of::List(list) => {
                    let items = list.borrow();
                    while let Some(v) = items.get(at) {
                        self.part(&mut any);
                        at += 1;
                        self.one(v)?;
                        if self.open.len() > deep {
                            break;
                        }
                    }
                }
                Of::Map(map) => {
                    let entries = map.borrow();
                    while let Some((place, key, v)) = entries.entry_from(at) {
                        self.part(&mut any);
                        at = place + 1;
                        self.word(&**key)?;
                        self.out
                            .extend_from_slice(if self.pretty { b": " } else { b":" });
                        self.one(v)?;
                        if self.open.len() > deep {
                            break;
                        }
                    }
                }
            }
            if self.open.len() > deep {
                // A part of it is written first, and then it goes on.
                if let Some(here) = self.open.get_mut(deep - 1) {
                    (here.at, here.any) = (at, any);
                }
            } else {
                self.leave(any);
            }
        }
        Ok(())
    }

    /// Writes `v`, or the beginning of it if it is a list or a map: that is open then.
    #[inline]
    fn one(&mut self, v: &Value) -> Result<(), Diagnostic> {
        match v {
            Value::Null => self.out.extend_from_slice(b"null"),
            Value::Bool(b) => self.word(&b.get())?,
            Value::Int(i) => self.word(i)?,
            Value::Float(f) if f.get().is_finite() => self.word(&f.get())?,
            Value::Float(_) => return Err(not_finite()),
            Value::Str(text) => self.word(&**text)?,
            Value::List(list) => {
                self.out.push(b'[');
                self.enter(Of::List(Rc::clone(list)))?;
            }
            Value::Map(map) => {
                self.out.push(b'{');
                self.enter(Of::Map(Rc::clone(map)))?;
            }
            other => return Err(no_json(other)),
        }
        Ok(())
    }

    /// A number, a truth value or a text, as `serde_json` writes it.
    #[inline]
    fn word<T: Serialize + ?Sized>(&mut self, of: &T) -> Result<(), Diagnostic> {
        serde_json::to_writer(&mut self.out, of).map_err(|e| runtime(format!("json: {e}")))
    }

    /// What stands before the next part of the list or the map that the walk is in,
    /// which has `any` already.
    #[inline]
    fn part(&mut self, any: &mut bool) {
        if std::mem::replace(any, true) {
            self.out.push(b',');
        }
        if self.pretty {
            self.line(self.open.len());
        }
    }

    /// A new line, `deep` steps in.
    fn line(&mut self, deep: usize) {
        self.out.push(b'\n');
        self.out.resize(self.out.len() + 2 * deep, b' ');
    }

    /// The walk goes into `of`, unless it's in there already.
    #[inline]
    fn enter(&mut self, of: Of) -> Result<(), Diagnostic> {
        let place = of.place();
        let mut near = self.open.iter().take(NEAR);
        if near.any(|open| open.of.place() == place) {
            return Err(contains_itself());
        }
        if self.open.len() >= NEAR && !self.far.insert(place) {
            return Err(contains_itself());
        }
        self.open.push(Open {
            at: 0,
            any: false,
            of,
        });
        Ok(())
    }

    /// The walk is through with the last one, which has `any` parts.
    #[inline]
    fn leave(&mut self, any: bool) {
        let Some(open) = self.open.pop() else { return };
        if self.pretty && any {
            self.line(self.open.len());
        }
        self.out.push(match open.of {
            Of::List(_) => b']',
            Of::Map(_) => b'}',
        });
        if self.open.len() >= NEAR {
            self.far.remove(&open.of.place());
        }
    }
}

fn contains_itself() -> Diagnostic {
    runtime("json: the value contains itself; a list or map that holds itself cannot be encoded")
        .with_hint("encode the parts, or replace the inner reference with an id")
}

fn not_finite() -> Diagnostic {
    runtime("json: cannot encode a non-finite float")
}

fn no_json(v: &Value) -> Diagnostic {
    type_error(format!("json: cannot encode a {}", v.type_name()))
}

/// `v` as a line of JSON. A value that has none (a function, one that contains itself)
/// says so.
pub fn line_of(v: &Value) -> Result<String, Diagnostic> {
    text_of(v, false, "json", Span::default())
}

/// So many levels a value may have to be kept as the tree it is. `serde_json` reads 128,
/// and what a value is kept in takes some of them.
const TREE: usize = 100;

/// So many parts of a value are made into a tree without a look at how often it holds the
/// same one.
const PARTS: u64 = 100_000;

/// A value that is kept as JSON and read again: the tree of it, or `null` and its rows.
///
/// It is rows if it nests deeper than [`TREE`], which can be read however deep that is. It
/// is rows as well if it's large and mostly the same parts in many places: a tree has them
/// all again in each place, and forty lists that each hold the last one twice would be
/// 2 to the 40th.
pub fn keep(
    v: &Value,
    span: Span,
) -> Result<(serde_json::Value, Vec<serde_json::Value>), Diagnostic> {
    let mut walk = Tree::new(PARTS);
    if let Some(tree) = walk.of(v).map_err(|e| e.at(span))? {
        return Ok((tree, Vec::new()));
    }
    let rows = rows_of(v).map_err(|e| e.at(span))?;
    // A large one of no great depth stays a tree, which older cigs can read.
    if !walk.is_deep && parts_of_tree(&rows) <= 2 * parts_of(&rows) {
        if let Some(tree) = Tree::new(u64::MAX).of(v).map_err(|e| e.at(span))? {
            return Ok((tree, Vec::new()));
        }
    }
    Ok((serde_json::Value::Null, rows))
}

/// How many parts there are in these rows.
fn parts_of(rows: &[serde_json::Value]) -> u64 {
    rows.iter().map(|row| parts_in(row).count() as u64).sum()
}

/// How many parts the tree has that these are the rows of.
fn parts_of_tree(rows: &[serde_json::Value]) -> u64 {
    let mut each: Vec<u64> = Vec::with_capacity(rows.len());
    for row in rows {
        let all = parts_in(row).map(|part| {
            let of = part.as_array().and_then(|of| of.first()?.as_u64());
            let of = of.and_then(|n| each.get(usize::try_from(n).ok()?));
            of.copied().unwrap_or(0).saturating_add(1)
        });
        each.push(all.fold(0, u64::saturating_add));
    }
    each.pop().unwrap_or(0)
}

/// The items or the values of a row.
fn parts_in(row: &serde_json::Value) -> Box<dyn Iterator<Item = &serde_json::Value> + '_> {
    match row {
        serde_json::Value::Array(items) => Box::new(items.iter()),
        serde_json::Value::Object(map) => Box::new(map.values()),
        _ => Box::new(std::iter::empty()),
    }
}

/// The value that [`keep`] kept, or `None` if `rows` are none of its.
pub fn kept(tree: &serde_json::Value, rows: &[serde_json::Value]) -> Option<Value> {
    match rows.is_empty() {
        true => Some(to_value(tree.clone())),
        false => of_rows(rows),
    }
}

/// The walk that makes a value a tree of `serde_json`'s.
struct Tree {
    /// The lists and maps being encoded further up the walk: a value that
    /// contains itself has no JSON, and says so.
    seen: Vec<usize>,
    /// How many parts it may still have.
    left: u64,
    /// It ended at a value that nests deeper than [`TREE`].
    is_deep: bool,
}

impl Tree {
    fn new(left: u64) -> Tree {
        Tree {
            seen: Vec::new(),
            left,
            is_deep: false,
        }
    }

    /// `v` as a tree, or `None` if it nests too deep or has too many parts.
    fn of(&mut self, v: &Value) -> Result<Option<serde_json::Value>, Diagnostic> {
        self.left = match self.left.checked_sub(1) {
            Some(left) => left,
            None => return Ok(None),
        };
        let place = match v {
            Value::List(l) => Rc::as_ptr(l).cast::<()>() as usize,
            Value::Map(m) => Rc::as_ptr(m).cast::<()>() as usize,
            _ => return scalar(v).map(Some),
        };
        if self.seen.contains(&place) {
            return Err(contains_itself());
        }
        if self.seen.len() == TREE {
            self.is_deep = true;
            return Ok(None);
        }
        self.seen.push(place);
        let tree = match v {
            Value::List(l) => {
                let mut out = Vec::with_capacity(l.borrow().len());
                for item in l.borrow().iter() {
                    match self.of(item)? {
                        Some(item) => out.push(item),
                        None => return Ok(None),
                    }
                }
                serde_json::Value::Array(out)
            }
            Value::Map(m) => {
                let mut out = serde_json::Map::with_capacity(m.borrow().len());
                for (k, v) in m.borrow().iter() {
                    match self.of(v)? {
                        Some(v) => out.insert(k.to_string(), v),
                        None => return Ok(None),
                    };
                }
                serde_json::Value::Object(out)
            }
            _ => serde_json::Value::Null,
        };
        self.seen.pop();
        Ok(Some(tree))
    }
}

/// What is neither a list nor a map.
fn scalar(v: &Value) -> Result<serde_json::Value, Diagnostic> {
    Ok(match v {
        Value::Null => serde_json::Value::Null,
        Value::Bool(b) => serde_json::Value::Bool(b.get()),
        Value::Int(i) => serde_json::Value::from(*i),
        Value::Float(f) => serde_json::Number::from_f64(f.get())
            .map(serde_json::Value::Number)
            .ok_or_else(not_finite)?,
        Value::Str(s) => serde_json::Value::String(s.to_string()),
        other => return Err(no_json(other)),
    })
}

/// A list or a map that is becoming a row.
struct Row {
    of: Of,
    /// The place where the walk goes on in it.
    at: usize,
    json: serde_json::Value,
}

impl Row {
    fn new(of: Of) -> Row {
        let json = match &of {
            Of::List(_) => serde_json::Value::Array(Vec::new()),
            Of::Map(_) => serde_json::Value::Object(serde_json::Map::new()),
        };
        Row { of, at: 0, json }
    }

    /// Its next part and, if it is a map, the key of that.
    fn next(&self) -> Option<(usize, Option<String>, Value)> {
        match &self.of {
            Of::List(list) => {
                let v = list.borrow().get(self.at)?.clone();
                Some((self.at + 1, None, v))
            }
            Of::Map(map) => {
                let map = map.borrow();
                let (place, key, v) = map.entry_from(self.at)?;
                Some((place + 1, Some(key.to_string()), v.clone()))
            }
        }
    }

    fn put(&mut self, key: Option<String>, part: serde_json::Value) {
        match (&mut self.json, key) {
            (serde_json::Value::Array(items), _) => items.push(part),
            (serde_json::Value::Object(map), Some(key)) => {
                map.insert(key, part);
            }
            _ => {}
        }
    }
}

/// `v`, a list or a map, as rows: one for each list and each map in it, behind those it
/// holds, so that the last is `v` itself. In another's row it stands as `[n]`, the number
/// of its own; what is neither a list nor a map stands there as it is. What is held
/// in two places is one row. The walk is in a list, not on the thread's stack.
fn rows_of(v: &Value) -> Result<Vec<serde_json::Value>, Diagnostic> {
    let own = |v: &Value| match v {
        Value::List(list) => Some(Of::List(Rc::clone(list))),
        Value::Map(map) => Some(Of::Map(Rc::clone(map))),
        _ => None,
    };
    let mut rows = Vec::new();
    // The row of each that is done, by where it lies, and nothing for one that the walk
    // is in. `v` holds them all, so no place is used twice.
    let mut met: HashMap<usize, Option<usize>> = HashMap::new();
    let mut open: Vec<Row> = own(v).map(Row::new).into_iter().collect();
    if let Some(row) = open.first() {
        met.insert(row.of.place(), None);
    }
    while let Some(row) = open.last_mut() {
        let Some((on, key, part)) = row.next() else {
            if let Some(row) = open.pop() {
                met.insert(row.of.place(), Some(rows.len()));
                rows.push(row.json);
            }
            continue;
        };
        let Some(of) = own(&part) else {
            row.put(key, scalar(&part)?);
            row.at = on;
            continue;
        };
        match met.get(&of.place()) {
            Some(Some(n)) => {
                row.put(key, serde_json::json!([n]));
                row.at = on;
            }
            Some(None) => return Err(contains_itself()),
            // It is a row first, and then this part is looked at again.
            None => {
                met.insert(of.place(), None);
                open.push(Row::new(of));
            }
        }
    }
    Ok(rows)
}

/// The value that has these rows.
fn of_rows(rows: &[serde_json::Value]) -> Option<Value> {
    let mut made: Vec<Value> = Vec::with_capacity(rows.len());
    for row in rows {
        let part = |part: &serde_json::Value| match part {
            serde_json::Value::Array(of) => match of.as_slice() {
                [n] => made.get(usize::try_from(n.as_u64()?).ok()?).cloned(),
                _ => None,
            },
            serde_json::Value::Object(_) => None,
            scalar => Some(to_value(scalar.clone())),
        };
        let one = match row {
            serde_json::Value::Array(items) => {
                Value::list(items.iter().map(part).collect::<Option<_>>()?)
            }
            serde_json::Value::Object(map) => {
                let mut out = Entries::unshaped(map.len());
                for (k, v) in map {
                    out.insert(Key::from(k.as_str()), part(v)?);
                }
                if out.is_empty() {
                    out.clear();
                }
                Value::record(out)
            }
            _ => return None,
        };
        made.push(one);
    }
    made.pop()
}

fn parse(_: &mut Interp, a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let text = expect_str(a, 0, "json.parse", s)?;
    read(text).map_err(|e| runtime(format!("json.parse: {e}")).code("E511").at(s))
}

fn stringify(_: &mut Interp, a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let pretty = a.get(1).is_some_and(|p| p.truthy());
    Ok(Value::str(text_of(&a[0], pretty, "json.stringify", s)?))
}

fn load(i: &mut Interp, a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let p = expect_str(a, 0, "json.load", s)?;
    let text = match super::fs::ghost_text(i, "json.load", std::path::Path::new(p), s)? {
        Some(t) => t,
        None if i.recording() => {
            let b = super::fs::rec_read(i, "json.load", std::path::Path::new(p), s)?;
            String::from_utf8_lossy(&b).into_owned()
        }
        None => {
            super::fs::check_read_size("json.load", std::path::Path::new(p), s)?;
            std::fs::read_to_string(p).map_err(|e| {
                runtime(format!("json.load: {p}: {}", super::fs::describe_io(&e)))
                    .code("E508")
                    .at(s)
                    .with_subject(p.to_string())
            })?
        }
    };
    read(&text).map_err(|e| runtime(format!("json.load: {p}: {e}")).code("E511").at(s))
}

fn save(i: &mut Interp, a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let p = PathBuf::from(expect_str(a, 0, "json.save", s)?);
    let pretty = a.get(2).is_none_or(|p| p.truthy());
    let mut text = text_of(&a[1], pretty, "json.save", s)?;
    text.push('\n');
    if i.effect(
        "json.save",
        Op::Write {
            path: p.clone(),
            sensitive: false,
        },
        s,
    )? == Decision::Execute
    {
        if let Some(parent) = p.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).map_err(|e| {
                runtime(format!(
                    "json.save: {}: {}",
                    parent.display(),
                    super::fs::describe_io(&e)
                ))
                .at(s)
            })?;
        }
        std::fs::write(&p, &text).map_err(|e| {
            runtime(format!(
                "json.save: {}: {}",
                p.display(),
                super::fs::describe_io(&e)
            ))
            .at(s)
        })?;
    } else {
        i.ghost_put(&p, text.as_bytes(), false);
    }
    Ok(Value::Int(text.len() as i64))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a value is, with the numbers' kinds told apart and the maps'
    /// shapes named: two values that print alike here are the same value.
    fn told(v: &Value) -> String {
        match v {
            Value::Int(i) => format!("int {i}"),
            Value::Float(f) => format!("float {:?} {}", f.get().to_bits(), v.repr()),
            Value::List(l) => {
                let items: Vec<String> = l.borrow().iter().map(told).collect();
                format!("[{}]", items.join(", "))
            }
            Value::Map(m) => {
                // The one that was read in one pass may have asked before.
                m.borrow_mut().read_by_name();
                let m = m.borrow();
                let entries: Vec<String> = m
                    .iter()
                    .map(|(k, v)| format!("{k:?}: {}", told(v)))
                    .collect();
                format!("shape {} {{{}}}", m.shape(), entries.join(", "))
            }
            other => other.repr(),
        }
    }

    #[test]
    fn text_read_in_one_pass_is_the_parsed_document_as_a_value() {
        let texts = [
            "null",
            "true",
            " false ",
            "0",
            "-0",
            "-1",
            "9223372036854775807",
            "9223372036854775808",
            "-9223372036854775808",
            "-9223372036854775809",
            "18446744073709551615",
            "18446744073709551616",
            "1.0",
            "1e3",
            "-2.5e-3",
            "1e400",
            "\"\"",
            "\"a\\n\\u00e9\\ud83d\\ude00 b\"",
            "[]",
            "{}",
            "[{}]",
            "[[], [[]], {}]",
            "{\"a\": 1}",
            "{\"a\": 1, \"b\": [1, 2.5, \"x\", null, true], \"c\": {\"d\": {}}}",
            // A key twice: the first place, the last value.
            "{\"a\": 1, \"b\": 2, \"a\": 3}",
            "{\"a\": 1, \"a\": {\"a\": 2, \"a\": 3}, \"b\": 4}",
            // Rows that repeat their keys, rows that do not, and rows
            // that repeat them in another order or in part.
            "[{\"id\": 1, \"n\": \"a\"}, {\"id\": 2, \"n\": \"b\"}, {\"id\": 3, \"n\": \"c\"}]",
            "[{\"id\": 1, \"n\": \"a\"}, {\"n\": \"b\", \"id\": 2}, {\"id\": 3}, {\"id\": 4, \"n\": 5, \"x\": 6}]",
            "[{\"id\": 1}, 2, {\"id\": 3}, [], {\"id\": 4}, {}, {\"id\": 5}]",
            "[{\"a\": 1, \"a\": 2, \"b\": 3}, {\"a\": 4, \"b\": 5, \"a\": 6}, {\"b\": 7, \"a\": 8, \"b\": 9}]",
            "[{\"at\": {\"x\": 1, \"y\": 2}, \"k\": [{\"p\": 1}, {\"p\": 2}]}, {\"at\": {\"x\": 3, \"y\": 4}, \"k\": [{\"p\": 3}, {\"q\": 4}]}, {\"at\": [1], \"k\": {\"p\": 5}}]",
            "{\"\": 1, \"a b\": 2, \"\\u0061\": 3, \"a\": 4}",
            // No JSON: each with the parser's own words and position.
            "",
            "   ",
            "[1, 2",
            "[1,]",
            "{\"a\" 1}",
            "{\"a\": 1,}",
            "{a: 1}",
            "{1: 2}",
            "[1] 2",
            "nul",
            "\"unterminated",
            "\"bad \\x escape\"",
            "\"\\ud800\"",
            "01",
            "1.",
            "- 1",
            "[{\"a\": 1}, {\"a\": }]",
            "{\"a\": 1}{",
        ];
        let deep_ok = format!("{}{}", "[".repeat(100), "]".repeat(100));
        let too_deep = format!("{}{}", "[{\"a\":".repeat(100), "1");
        let wide: Vec<String> = (0..40).map(|i| format!("\"key{i}\": {i}")).collect();
        let wide = format!("[{{{0}}}, {{{0}}}, {{{0}, \"more\": 1}}]", wide.join(", "));
        let mut all: Vec<&str> = texts.to_vec();
        all.extend([deep_ok.as_str(), too_deep.as_str(), wide.as_str()]);
        for text in all {
            let before = serde_json::from_str::<serde_json::Value>(text).map(to_value);
            let now = read(text);
            let from_bytes = read_slice(text.as_bytes());
            match (&before, &now, &from_bytes) {
                (Ok(a), Ok(b), Ok(c)) => {
                    assert_eq!(told(b), told(a), "{text}");
                    assert_eq!(told(c), told(a), "{text}: from bytes");
                }
                (Err(a), Err(b), Err(c)) => {
                    assert_eq!(b.to_string(), a.to_string(), "{text}");
                    assert_eq!(c.to_string(), a.to_string(), "{text}: from bytes");
                }
                _ => panic!(
                    "{text}: before {:?}, now {:?}",
                    before.as_ref().map(told),
                    now.as_ref().map(told)
                ),
            }
        }
    }

    #[test]
    fn an_object_shares_the_keys_of_the_one_before_it_in_their_places() {
        let keys = |v: &Value, i: usize| -> Vec<Key> {
            let Value::List(l) = v else { panic!("a list") };
            match &l.borrow()[i] {
                Value::Map(m) => m.borrow().keys().cloned().collect(),
                other => panic!("no map: {}", other.repr()),
            }
        };
        let shared = |a: &[Key], b: &[Key]| -> Vec<bool> {
            a.iter()
                .zip(b)
                .map(|(x, y)| crate::value::Text::ptr_eq(x, y))
                .collect()
        };
        // The same keys in the same places: one string each.
        let v = read("[{\"id\": 1, \"n\": 2}, {\"id\": 3, \"n\": 4}, {\"id\": 5, \"n\": 6}]")
            .expect("json");
        assert_eq!(shared(&keys(&v, 0), &keys(&v, 1)), [true, true]);
        assert_eq!(shared(&keys(&v, 0), &keys(&v, 2)), [true, true]);
        // Another order: the key at each place is compared and no other,
        // so neither is shared; a key more is one string more; and an
        // item that is no object leaves the next with nothing to share.
        let v = read(
            "[{\"id\": 1, \"n\": 2}, {\"n\": 3, \"id\": 4}, {\"n\": 5, \"id\": 6, \"x\": 7}, 0, {\"n\": 8}]",
        )
        .expect("json");
        assert_eq!(shared(&keys(&v, 0), &keys(&v, 1)), [false, false]);
        assert_eq!(shared(&keys(&v, 1), &keys(&v, 2)), [true, true]);
        assert_eq!(keys(&v, 2).len(), 3);
        assert_eq!(shared(&keys(&v, 2), &keys(&v, 4)), [false]);
        // A key twice takes no place of its own: the key after it is
        // compared with the one at the place it goes to.
        let v = read("[{\"a\": 1, \"b\": 2}, {\"a\": 3, \"a\": 4, \"b\": 5}]").expect("json");
        assert_eq!(shared(&keys(&v, 0), &keys(&v, 1)), [true, true]);
        assert_eq!(v.repr(), "[{a: 1, b: 2}, {a: 4, b: 5}]");
        // An object inside one shares with the object at its key in the
        // one before, and a list's first item with that list's first.
        let v = read(
            "[{\"at\": {\"x\": 1}, \"ks\": [{\"p\": 1}]}, {\"at\": {\"x\": 2}, \"ks\": [{\"p\": 2}, {\"p\": 3}]}]",
        )
        .expect("json");
        let inner = |i: usize, key: &str| -> Value {
            let Value::List(l) = &v else { panic!("a list") };
            let Value::Map(m) = &l.borrow()[i] else {
                panic!("a map")
            };
            let got = m.borrow().get(key).cloned();
            got.expect("the key")
        };
        let at = |i: usize| keys(&Value::list(vec![inner(i, "at")]), 0);
        assert_eq!(shared(&at(0), &at(1)), [true]);
        assert_eq!(
            shared(&keys(&inner(0, "ks"), 0), &keys(&inner(1, "ks"), 0)),
            [true]
        );
        assert_eq!(
            shared(&keys(&inner(1, "ks"), 0), &keys(&inner(1, "ks"), 1)),
            [true]
        );
        // An object after a large one starts small, and as a row: its
        // room is the one before it's, up to what a row holds.
        let large: Vec<String> = (0..500).map(|i| format!("\"key{i}\": {i}")).collect();
        let text = format!(
            "[{{\"tags\": {{{0}}}}}, {{\"tags\": {{\"a\": 1}}}}, {{\"tags\": {{{0}}}}}]",
            large.join(", ")
        );
        let v = read(&text).expect("json");
        let tags = |i: usize| -> Value {
            let Value::List(l) = &v else { panic!("a list") };
            let Value::Map(m) = &l.borrow()[i] else {
                panic!("a map")
            };
            let got = m.borrow().get("tags").cloned();
            got.expect("the key")
        };
        let room = |v: &Value| match v {
            Value::Map(m) => (m.borrow().len(), m.borrow().row_room()),
            other => panic!("no map: {}", other.repr()),
        };
        assert_eq!(room(&tags(0)), (500, None), "a table");
        let (len, small) = room(&tags(1));
        assert_eq!(len, 1);
        assert!(
            small.is_some_and(|n| n <= crate::shape::RECORD),
            "{small:?}"
        );
        assert_eq!(
            room(&tags(2)),
            (500, None),
            "a table again, grown from a row"
        );
        assert_eq!(tags(0).repr(), tags(2).repr());
    }

    /// The shapes of the maps in a list, in their order.
    fn shapes_in(v: &Value) -> Vec<u32> {
        let Value::List(l) = v else { panic!("a list") };
        let of = |v: &Value| match v {
            Value::Map(m) => m.borrow().shape(),
            _ => panic!("no map: {}", v.repr()),
        };
        l.borrow().iter().map(of).collect()
    }

    #[test]
    fn objects_that_repeat_are_records_of_one_shape() {
        use crate::shape::{EMPTY, NONE};
        let v = read("[{\"id\": 1, \"n\": 2}, {\"id\": 3, \"n\": 4}, {\"id\": 5, \"n\": 6}]");
        let made = shapes_in(&v.expect("json"));
        assert_ne!(made[0], NONE);
        assert_eq!(made, [made[0]; 3]);
        assert_eq!(crate::shape::keys(made[0]).len(), 2);
        // One by itself has none till it is read by a name, and each one after
        // another has its own: with a key less or more, or in another order.
        let one = shapes_in(&read("[{\"id\": 1, \"n\": 2}]").expect("json"));
        assert_eq!(one, [NONE]);
        for (text, keys) in [
            ("[{\"id\": 1, \"n\": 2}, {\"id\": 3}]", vec!["id"]),
            ("[{\"id\": 1}, {\"id\": 3, \"n\": 2}]", vec!["id", "n"]),
            (
                "[{\"id\": 1, \"n\": 2}, {\"n\": 3, \"id\": 4}]",
                vec!["n", "id"],
            ),
        ] {
            let each = shapes_in(&read(text).expect("json"));
            assert_eq!(each[0], NONE, "{text}");
            let said = crate::shape::keys(each[1]);
            let said: Vec<&str> = said.iter().map(|key| &**key).collect();
            assert_eq!(said, keys, "{text}");
        }
        let each = shapes_in(&read("[{}, {}, {\"a\": 1}, {}]").expect("json"));
        assert_eq!([each[0], each[1], each[3]], [EMPTY; 3]);
        assert_eq!(crate::shape::keys(each[2]).len(), 1);
        // A key twice is one key.
        let each = read("[{\"a\": 1, \"b\": 2}, {\"a\": 3, \"a\": 4, \"b\": 5}]");
        let each = shapes_in(&each.expect("json"));
        assert_eq!(crate::shape::keys(each[1]).len(), 2);
        // Large ones are tables.
        let large: Vec<String> = (0..40).map(|i| format!("\"key{i}\": {i}")).collect();
        let each = read(&format!("[{{{0}}}, {{{0}}}]", large.join(", ")));
        assert_eq!(shapes_in(&each.expect("json")), [NONE, NONE]);
    }

    #[test]
    fn objects_that_repeat_and_have_no_shape_share_one_list_of_keys() {
        use crate::shape::NONE;
        // A key too long for data to make a shape of.
        let long = "k".repeat(65);
        let row = |n: i64| format!("{{\"id\": {n}, \"{long}\": {n}}}");
        let more = |n: i64| format!("{{\"id\": {n}, \"{long}\": {n}, \"x\": 0}}");
        let text = format!(
            "[{}, {}, {}, {}, {{\"id\": 5}}, {}]",
            row(1),
            row(2),
            row(3),
            more(4),
            row(6)
        );
        let v = read(&text).expect("json");
        assert_eq!(v.repr(), {
            let row = |n: i64, more: &str| format!("{{id: {n}, {long}: {n}{more}}}");
            let rows = [row(1, ""), row(2, ""), row(3, ""), row(4, ", x: 0")];
            format!("[{}, {{id: 5}}, {}]", rows.join(", "), row(6, ""))
        });
        let shapes = shapes_in(&v);
        assert_eq!(shapes[..4], [NONE; 4]);
        assert!(shapes[4] != NONE && shapes[5] == NONE);
        let Value::List(rows) = &v else {
            panic!("a list")
        };
        let rows = rows.borrow();
        let map = |i: usize| match &rows[i] {
            Value::Map(m) => m,
            other => panic!("no map: {}", other.repr()),
        };
        // The first three have one list, and the one with a key more and the
        // one after another kind have theirs.
        let one = |a: usize, b: usize| map(a).borrow().shares_keys_with(&map(b).borrow());
        assert!(one(0, 1) && one(1, 2));
        assert!(!one(2, 3) && !one(0, 5));
        // One of them gets a key, and another loses one: the third stays.
        map(0).borrow_mut().insert(Key::from("new"), Value::Int(0));
        map(1).borrow_mut().shift_remove("id");
        assert!(!one(0, 1) && !one(1, 2) && !one(0, 2));
        assert_eq!(map(0).borrow().keys().len(), 3);
        assert_eq!(map(1).borrow().keys().len(), 1);
        assert_eq!(rows[2].repr(), format!("{{id: 3, {long}: 3}}"));
    }

    /// Some value: the kinds of numbers at their edges, texts that need escapes, and
    /// lists and maps of them.
    fn some(rolls: &mut u64, deep: usize) -> Value {
        let mut roll = |n: u64| {
            *rolls ^= *rolls << 13;
            *rolls ^= *rolls >> 7;
            *rolls ^= *rolls << 17;
            *rolls % n
        };
        let text = |n: u64| {
            let all = [
                "", "a", "é", "\"", "\\", "/", "\n", "\u{0}", "\u{7f}", "\u{2028}", "🚬", "key",
            ];
            let of = |k: u64| all[(n / 13u64.pow(k as u32)) as usize % all.len()];
            [of(0), of(1), of(2)].concat()
        };
        match roll(if deep == 0 { 7 } else { 10 }) {
            0 => Value::Null,
            1 => Value::bool(roll(2) == 0),
            2 => Value::Int([0, -1, i64::MAX, i64::MIN, 1 << 53][roll(5) as usize]),
            3 => Value::Int(roll(u64::MAX) as i64),
            4 => Value::float([0.0, -0.0, 1.0, 0.1, 1e16, 1e17, 1e300, 5e-324][roll(8) as usize]),
            5 => {
                let x = f64::from_bits(roll(u64::MAX));
                Value::float(if x.is_finite() { x } else { 2.5 })
            }
            6 => Value::str(text(roll(u64::MAX))),
            7 | 8 => {
                let n = roll(5);
                Value::list((0..n).map(|_| some(rolls, deep - 1)).collect())
            }
            _ => {
                // One of eight is a table, and most of those have lost some keys.
                let many = roll(8) == 0;
                let keys: Vec<String> = match many {
                    true => (0..30 + roll(20)).map(|n| format!("{n}")).collect(),
                    false => (0..roll(5)).map(|_| text(roll(u64::MAX))).collect(),
                };
                let lost: Vec<String> = keys.iter().filter(|_| roll(4) == 0).cloned().collect();
                let entries = keys.into_iter().map(|key| (key, some(rolls, deep - 1)));
                let map = Value::map(entries.collect());
                if let (Value::Map(map), true) = (&map, many) {
                    for key in lost {
                        map.borrow_mut().shift_remove(&key);
                    }
                }
                map
            }
        }
    }

    /// The tree of a value that nests no deeper than one may.
    fn from_value(v: &Value, span: Span) -> Result<serde_json::Value, Diagnostic> {
        let tree = Tree::new(u64::MAX).of(v).map_err(|e| e.at(span));
        tree.map(|tree| tree.expect("no deeper than a tree may be"))
    }

    #[test]
    fn a_value_is_written_as_the_tree_of_it_would_be() {
        let mut rolls = 0x9E37_79B9_7F4A_7C15;
        for n in 0..4_000 {
            let v = some(&mut rolls, 4);
            let tree = from_value(&v, Span::default()).expect("a tree");
            let written = |pretty| text_of(&v, pretty, "", Span::default()).expect("a text");
            assert_eq!(written(false), serde_json::to_string(&tree).unwrap(), "{n}");
            assert_eq!(
                written(true),
                serde_json::to_string_pretty(&tree).unwrap(),
                "{n}"
            );
        }
    }

    #[test]
    fn what_has_no_json_is_the_same_error_both_ways() {
        let own = Value::list(vec![Value::Int(1)]);
        let Value::List(list) = &own else {
            panic!("a list")
        };
        list.borrow_mut().push(Value::list(vec![own.clone()]));
        let twice = Value::list(Vec::new());
        let odd = [
            Value::float(f64::NAN),
            Value::list(vec![Value::Null, Value::float(f64::INFINITY)]),
            own.clone(),
            Value::list(vec![twice.clone(), own.clone()]),
        ];
        for v in &odd {
            let span = Span {
                line: 7,
                ..Span::default()
            };
            let (tree, text) = (from_value(v, span), text_of(v, true, "", span));
            let (tree, text) = (tree.expect_err("no tree"), text.expect_err("no text"));
            assert_eq!(format!("{tree:?}"), format!("{text:?}"));
        }
        // The same list twice is no list in itself.
        let both = Value::list(vec![twice.clone(), twice]);
        assert_eq!(
            text_of(&both, false, "", Span::default()).unwrap(),
            "[[],[]]"
        );
        // What holds itself is let go of.
        list.borrow_mut().clear();
    }

    /// `v` in so many lists and maps by turns.
    fn wrapped(mut v: Value, deep: usize) -> Value {
        for n in 0..deep {
            v = match n % 2 {
                0 => Value::list(vec![v]),
                _ => Value::map([("a".to_string(), v)].into_iter().collect()),
            };
        }
        v
    }

    #[test]
    fn a_value_of_any_depth_is_written() {
        // On the thread's stack a level took some hundred bytes.
        let deep = 400_000;
        let text = text_of(&wrapped(Value::Int(7), deep), false, "", Span::default()).unwrap();
        let half = deep / 2;
        assert_eq!(text.len(), 1 + half * 2 + half * 6);
        assert!(text.starts_with(r#"{"a":[{"a":["#) && text.ends_with("]}]}"));
        assert!(text.contains("[7]"));
    }

    #[test]
    fn a_value_that_contains_itself_is_found_at_any_depth() {
        for deep in [0, 1, NEAR - 2, NEAR - 1, NEAR, NEAR + 1, 3 * NEAR, 20_000] {
            for above in [0, 1, NEAR, 200] {
                // `own` is `above` levels in, and `deep` levels further in it is again.
                let own = Value::list(Vec::new());
                let Value::List(list) = &own else {
                    panic!("a list")
                };
                list.borrow_mut().push(wrapped(own.clone(), deep));
                let v = wrapped(own.clone(), above);
                let said = text_of(&v, false, "", Span::default()).expect_err("no text");
                assert_eq!(
                    format!("{said:?}"),
                    format!("{:?}", contains_itself().at(Span::default()))
                );
                list.borrow_mut().clear();
                // One that comes twice, side by side and that deep, is no such value.
                let v = wrapped(Value::list(vec![own.clone(), own.clone()]), deep);
                let text = text_of(&v, false, "", Span::default()).unwrap();
                assert!(text.contains("[[],[]]"));
            }
        }
    }

    #[test]
    fn every_float_comes_back_as_it_was_written() {
        let mut bits = 0x9E37_79B9_7F4A_7C15_u64;
        let mut some = || {
            bits = bits.wrapping_mul(0xD134_2543_DE82_EF95).wrapping_add(1);
            bits ^ bits >> 29
        };
        for n in 0..60_000 {
            let x = match n % 3 {
                // Any float there is, and ones as scripts have them.
                0 => f64::from_bits(some()),
                1 => (some() >> 40) as f64 / 1000.0,
                _ => (some() >> 11) as f64 / (1_u64 << 53) as f64,
            };
            if !x.is_finite() {
                continue;
            }
            let text = line_of(&Value::float(x)).expect("a text");
            let Value::Float(back) = read(&text).expect("read") else {
                panic!("{text} is no float")
            };
            assert_eq!(back.get().to_bits(), x.to_bits(), "{text}");
            // The same as the language reads it.
            assert_eq!(text.parse::<f64>().map(f64::to_bits), Ok(x.to_bits()));
            let tree: serde_json::Value = serde_json::from_str(&text).expect("read");
            assert_eq!(tree.as_f64().map(f64::to_bits), Some(x.to_bits()));
        }
        // More digits than a float has, and ones between two of them.
        for text in [
            "0.1234567890123456789",
            "9007199254740993.0",
            "1e23",
            "5e-324",
            "2.2250738585072011e-308",
        ] {
            let Value::Float(back) = read(text).expect("read") else {
                panic!("{text} is no float")
            };
            assert_eq!(Ok(back.get()), text.parse::<f64>(), "{text}");
        }
    }

    /// What is kept of `v`, written, read and made a value again.
    fn again(v: &Value) -> (Value, bool) {
        let kept_as = keep(v, Span::default()).expect("kept");
        let text = serde_json::to_string(&kept_as).expect("written");
        // As much of it as an entry of a journal has around it.
        let line = format!("[[[{text}]]]");
        let line: serde_json::Value = serde_json::from_str(&line).expect("read");
        let (tree, rows): (_, Vec<serde_json::Value>) =
            serde_json::from_value(line[0][0][0].clone()).expect("both");
        (kept(&tree, &rows).expect("a value"), !rows.is_empty())
    }

    #[test]
    fn what_is_kept_is_read_again_from_any_depth() {
        let mut rolls = 0x5EED;
        for deep in [
            0,
            1,
            2,
            TREE - 4,
            TREE - 2,
            TREE - 1,
            TREE,
            TREE + 1,
            130,
            5_000,
        ] {
            for _ in 0..40 {
                let v = wrapped(some(&mut rolls, 3), deep);
                let (back, is_rows) = again(&v);
                assert!(v.equals(&back), "{deep} levels");
                assert_eq!(line_of(&v).unwrap(), line_of(&back).unwrap());
                assert!(!is_rows || deep + 4 > TREE, "{deep} levels as rows");
                assert!(is_rows || deep <= TREE, "{deep} levels as a tree");
            }
        }
    }

    #[test]
    fn what_two_places_hold_is_one_row() {
        // Each level holds the last one twice: 2 to the 200th lists, as a tree.
        let mut v = Value::list(vec![Value::Int(1)]);
        for _ in 0..200 {
            v = Value::list(vec![v.clone(), v]);
        }
        let v = Value::map([("a".to_string(), v)].into_iter().collect());
        // It isn't made as a tree first, and so on to 2 to the 100th.
        let rows = rows_of(&v).expect("rows");
        assert_eq!(rows.len(), 202);
        let back = of_rows(&rows).expect("a value");
        assert!(v.equals(&back));
    }

    #[test]
    fn a_state_of_the_same_parts_is_rows_and_a_large_one_is_a_tree() {
        let kept_as_rows = |v: &Value| {
            let kept = keep(v, Span::default()).expect("kept");
            let back = super::kept(&kept.0, &kept.1).expect("a value");
            assert!(v.equals(&back));
            !kept.1.is_empty()
        };
        // Forty levels that each hold the last one twice: no tree has room for that.
        let mut v = Value::list(vec![Value::Int(1)]);
        for _ in 0..40 {
            v = Value::list(vec![v.clone(), v]);
        }
        assert!(kept_as_rows(&v));
        // More parts than are looked at blindly, each its own.
        let one = |n: i64| Value::list(vec![Value::Int(n), Value::str("x")]);
        let many = PARTS as i64;
        assert!(!kept_as_rows(&Value::list((0..many).map(one).collect())));
        // Or each there twice at the most: a tree still, which older cigs can read.
        let all: Vec<Value> = (0..many / 2).map(one).collect();
        let twice = Value::list(all.iter().chain(&all).cloned().collect());
        assert!(!kept_as_rows(&twice));
        // One that is there a hundred thousand times.
        let one = one(1);
        assert!(kept_as_rows(&Value::list(vec![one; PARTS as usize])));
    }

    #[test]
    fn a_text_of_our_own_is_read_from_any_depth_it_has() {
        let read_back = || {
            for deep in [0, 126, 127, 128, 1_000, OWN_LEVELS] {
                let v = wrapped(Value::Int(7), deep);
                let text = line_of(&v).unwrap();
                assert_eq!(read(&text).is_ok(), deep < 128, "{deep} levels");
                assert!(read_own(text.as_bytes()).unwrap().equals(&v));
            }
        };
        // A run has 256 MB of stack, a test 2.
        let as_a_run = std::thread::Builder::new().stack_size(256 << 20);
        as_a_run.spawn(read_back).unwrap().join().expect("read");
        for wrong in ["", "[1", "[1]]", "nil"] {
            assert!(read_own(wrong.as_bytes()).is_err(), "{wrong}");
        }
    }

    #[test]
    fn what_cannot_be_kept_is_said_from_any_depth() {
        for deep in [1, TREE - 1, TREE, TREE + 1, 3 * TREE] {
            let nan = keep(&wrapped(Value::float(f64::NAN), deep), Span::default());
            assert_eq!(nan.expect_err("none").message, not_finite().message);
            let own = Value::list(Vec::new());
            let Value::List(list) = &own else {
                panic!("a list")
            };
            list.borrow_mut().push(wrapped(own.clone(), deep));
            let itself = keep(&own, Span::default()).expect_err("none");
            assert_eq!(itself.message, contains_itself().message);
            list.borrow_mut().clear();
        }
    }

    #[test]
    fn rows_that_are_none_give_nothing() {
        use serde_json::json;
        for rows in [
            vec![json!(1)],
            vec![json!([[0]])],
            vec![json!([1]), json!([[1]])],
            vec![json!([1]), json!([[0, 0]])],
            vec![json!([1]), json!([[]])],
            vec![json!([1]), json!([["0"]])],
            vec![json!([1]), json!([[-1]])],
            vec![json!([1]), json!([{"a": 1}])],
            vec![json!([1]), json!({"a": [7]})],
        ] {
            assert!(kept(&json!(null), &rows).is_none(), "{rows:?}");
        }
        let two = kept(&json!(null), &[json!([1]), json!({"a": [0], "b": 2.5})]);
        assert_eq!(line_of(&two.unwrap()).unwrap(), r#"{"a":[1],"b":2.5}"#);
    }

    #[test]
    fn a_map_past_a_row_and_one_that_lost_keys_are_written_as_their_trees() {
        for n in [0, 1, 8, 31, 32, 33, 100, 1_000] {
            let mut m = Entries::new();
            for i in 0..n {
                m.insert(format!("k{i}").as_str().into(), Value::Int(i));
            }
            for gone in 0..3 {
                for i in (gone..n).step_by(7) {
                    m.shift_remove(&format!("k{i}"));
                }
                let v = Value::Map(Rc::new(RefCell::new(m.clone())));
                let tree = from_value(&v, Span::default()).expect("a tree");
                for pretty in [false, true] {
                    let text = text_of(&v, pretty, "", Span::default()).expect("a text");
                    let want = match pretty {
                        true => serde_json::to_string_pretty(&tree),
                        false => serde_json::to_string(&tree),
                    };
                    assert_eq!(text, want.unwrap(), "{n} keys, {gone}");
                }
            }
        }
    }

    #[test]
    fn a_map_that_holds_itself_and_what_has_no_json_are_said_from_any_depth() {
        let own = Value::map(std::iter::once(("a".to_string(), Value::Null)).collect());
        let Value::Map(map) = &own else {
            panic!("a map")
        };
        let inner = Value::list(vec![Value::Int(1), own.clone()]);
        map.borrow_mut().insert("b".into(), inner);
        // Deeper than the walk looks through one by one. The tree is made by a function
        // that calls itself, and a level of it takes some kilobytes in a build that isn't
        // optimized.
        let mut deep = Value::float(f64::NAN);
        for i in 0..3 * NEAR {
            deep = match i % 2 {
                0 => Value::list(vec![Value::Null, deep]),
                _ => Value::map(std::iter::once(("k".to_string(), deep)).collect()),
            };
        }
        for v in [&own, &deep] {
            for pretty in [false, true] {
                let tree = from_value(v, Span::default()).expect_err("no tree");
                let text = text_of(v, pretty, "", Span::default()).expect_err("no text");
                assert_eq!(format!("{tree:?}"), format!("{text:?}"));
            }
        }
        // Nothing stays borrowed after an error in the middle of a walk.
        assert!(map.try_borrow_mut().is_ok());
        map.borrow_mut().clear();
    }
}
