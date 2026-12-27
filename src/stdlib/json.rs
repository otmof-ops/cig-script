// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! JSON in and out.

use super::b;
use crate::burn::{Decision, Op};
use crate::diagnostics::{runtime, type_error, Diagnostic};
use crate::interp::Interp;
use crate::shape::{Entries, Key};
use crate::syntax::span::Span;
use crate::value::{expect_str, Builtin, Effect, Value};
use serde::de::{DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
use std::path::PathBuf;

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
        let mut repeats = like.is_some();
        let made = Value::try_record_with(|out| {
            out.for_data(room);
            // A key the object has twice keeps its first place and takes its
            // last value, so the place a new key goes to is the count so far.
            while let Some((key, shared)) = map.next_key_seed(KeyAt(like, out.len()))? {
                let before = match (shared, like.and_then(|l| l.get_index(out.len()))) {
                    (true, Some((_, value))) => Some(value),
                    _ => None,
                };
                let value = map.next_value_seed(Reading(before))?;
                repeats &= shared;
                // The keys of the one before it all differ.
                match repeats {
                    true => out.put_next(key, value),
                    false => {
                        out.insert(key, value);
                    }
                }
            }
            repeats &= like.is_some_and(|like| like.len() == out.len());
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
            if repeats {
                if before.borrow().is_unasked() {
                    before.borrow_mut().read_by_name();
                }
                made.borrow_mut().repeats(&before.borrow());
            } else {
                made.borrow_mut().read_by_name();
            }
        }
        Ok(made)
    }
}

/// An object's key being read, for the place it goes to if it is new,
/// and the object whose key at that place it most likely is.
struct KeyAt<'t>(Option<&'t Entries>, usize);

impl<'de> DeserializeSeed<'de> for KeyAt<'_> {
    /// The key, and whether it is the other object's string.
    type Value = (Key, bool);

    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<(Key, bool), D::Error> {
        d.deserialize_str(self)
    }
}

impl Visitor<'_> for KeyAt<'_> {
    type Value = (Key, bool);

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a string key")
    }

    fn visit_str<E>(self, s: &str) -> Result<(Key, bool), E> {
        match self.0.and_then(|like| like.get_index(self.1)) {
            Some((key, _)) if **key == *s => Ok((key.clone(), true)),
            _ => Ok((Key::from(s), false)),
        }
    }
}

pub fn from_value(v: &Value, span: Span) -> Result<serde_json::Value, Diagnostic> {
    from_value_in(v, span, &mut Vec::new())
}

/// `seen` holds the lists and maps being encoded further up the walk: a
/// value that contains itself has no JSON, and says so instead of
/// overflowing the stack.
fn from_value_in(
    v: &Value,
    span: Span,
    seen: &mut Vec<usize>,
) -> Result<serde_json::Value, Diagnostic> {
    let contains_itself = || {
        runtime(
            "json: the value contains itself; a list or map that holds itself cannot be encoded",
        )
        .at(span)
        .with_hint("encode the parts, or replace the inner reference with an id")
    };
    Ok(match v {
        Value::Null => serde_json::Value::Null,
        Value::Bool(b) => serde_json::Value::Bool(b.get()),
        Value::Int(i) => serde_json::Value::from(*i),
        Value::Float(f) => serde_json::Number::from_f64(f.get())
            .map(serde_json::Value::Number)
            .ok_or_else(|| runtime("json: cannot encode a non-finite float").at(span))?,
        Value::Str(s) => serde_json::Value::String(s.to_string()),
        Value::List(l) => {
            let key = std::rc::Rc::as_ptr(l) as *const () as usize;
            if seen.contains(&key) {
                return Err(contains_itself());
            }
            seen.push(key);
            let mut out = Vec::with_capacity(l.borrow().len());
            for item in l.borrow().iter() {
                out.push(from_value_in(item, span, seen)?);
            }
            seen.pop();
            serde_json::Value::Array(out)
        }
        Value::Map(m) => {
            let key = std::rc::Rc::as_ptr(m) as *const () as usize;
            if seen.contains(&key) {
                return Err(contains_itself());
            }
            seen.push(key);
            let mut out = serde_json::Map::with_capacity(m.borrow().len());
            for (k, v) in m.borrow().iter() {
                out.insert(k.to_string(), from_value_in(v, span, seen)?);
            }
            seen.pop();
            serde_json::Value::Object(out)
        }
        other => {
            return Err(type_error(format!("json: cannot encode a {}", other.type_name())).at(span))
        }
    })
}

fn parse(_: &mut Interp, a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let text = expect_str(a, 0, "json.parse", s)?;
    read(text).map_err(|e| runtime(format!("json.parse: {e}")).code("E511").at(s))
}

fn stringify(_: &mut Interp, a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let j = from_value(&a[0], s)?;
    let pretty = a.get(1).is_some_and(|p| p.truthy());
    let text = if pretty {
        serde_json::to_string_pretty(&j)
    } else {
        serde_json::to_string(&j)
    }
    .map_err(|e| runtime(format!("json.stringify: {e}")).at(s))?;
    Ok(Value::str(text))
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
    let j = from_value(&a[1], s)?;
    let pretty = a.get(2).is_none_or(|p| p.truthy());
    let mut text = if pretty {
        serde_json::to_string_pretty(&j)
    } else {
        serde_json::to_string(&j)
    }
    .map_err(|e| runtime(format!("json.save: {e}")).at(s))?;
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
}
