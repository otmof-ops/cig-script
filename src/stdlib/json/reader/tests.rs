// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! The reader held to the one before it, which `serde_json` drove ([`before`]): the same values
//! down to their bits, their room and the shapes of their maps, and the same errors.

use super::super::{line_of, read, read_slice, SHOWN};
use super::scalar::nearest;
use super::ways::MOST;
use crate::held::New;
use crate::shape::{Entries, Key};
use crate::value::{AList, Value};
use serde::de::{DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
use std::collections::HashSet;

/// In a compiled program with machine code each list has its items as values. Under `cig run` one of
/// numbers has them as such. A script can't tell, and the maps are the same either way.
#[test]
fn lists_have_values_where_a_compiled_program_reads_them() {
    fn lists(of: &Value, all: &mut Vec<bool>) {
        match of {
            Value::List(list) => {
                all.push(list.is_of_numbers());
                list.items().iter().for_each(|item| lists(item, all));
            }
            Value::Map(map) => map.borrow().values().for_each(|item| lists(item, all)),
            _ => {}
        }
    }
    let long = (0..100)
        .map(|n| n.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    let text =
        format!("{{\"a\": [1, 2], \"b\": [[0.5, 1.5], [true], [], [1, \"x\"]], \"c\": [{long}]}}");
    let read = |lists_have_values: bool| {
        let mut reader = super::Reader {
            lists_have_values,
            ..Default::default()
        };
        // (The second text goes the way of the first.)
        let _ = reader.all(&text);
        reader.rest();
        reader.all(&text).unwrap_or_else(|at| panic!("at {at}"))
    };
    let (run, compiled) = (read(false), read(true));
    assert_eq!(run.repr(), compiled.repr());
    assert!(run.equals(&compiled));
    let kinds = |of: &Value| {
        let mut all = Vec::new();
        lists(of, &mut all);
        all
    };
    // `a`, `b` and its four, and `c`.
    assert_eq!(kinds(&run), [true, false, true, true, false, false, true]);
    assert_eq!(kinds(&compiled), [false; 7]);
}

/// The reader that was here before, with no limit to its levels. It calls itself for each.
fn before(text: &[u8]) -> Result<Value, serde_json::Error> {
    let mut de = serde_json::Deserializer::from_slice(text);
    de.disable_recursion_limit();
    let value = Reading(None).deserialize(&mut de)?;
    de.end()?;
    Ok(value)
}

/// One value being read, and the value it most likely repeats the keys of.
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

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let like = match self.0 {
            Some(Value::List(l)) => l.try_borrow().ok(),
            _ => None,
        };
        // It grows item by item, from no room.
        let mut items = New::<AList>::with_room(0);
        loop {
            let before = items.last().or_else(|| like.as_ref()?.first());
            match seq.next_element_seed(Reading(before))? {
                Some(item) => items.push(item),
                None => break,
            }
        }
        Ok(Value::List(items.into()))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let before = match self.0 {
            Some(Value::Map(m)) => Some(m),
            _ => None,
        };
        let held = before.and_then(|m| m.try_borrow().ok());
        let like = held.as_deref();
        let room = like.map_or(0, Entries::len).min(crate::shape::RECORD);
        let mut repeats = false;
        let made = Value::try_record_with(|out| {
            let mut values = like.map(|_| Vec::with_capacity(room));
            let mut entries = like.map(Entries::iter);
            if like.is_none() {
                out.for_data(room);
            }
            loop {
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
            if out.is_empty() {
                out.clear();
            }
            Ok(())
        })?;
        drop(held);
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

/// An object's key being read, and the key it most likely is.
struct KeyAt<'t>(Option<&'t Key>);

impl<'de> DeserializeSeed<'de> for KeyAt<'_> {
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

/// All there is to know of a value: every bit of a number, the room a list has, and of a map its
/// keys, its shape, whether it was asked for one and whether it is a row. Two that say the same
/// are the same value. `keys` gets each block that has a key of a map with no shape.
fn told(v: &Value, keys: &mut HashSet<usize>, out: &mut String) {
    use std::fmt::Write as _;
    match v {
        Value::Null => out.push('n'),
        Value::Bool(b) => out.push(if b.get() { 't' } else { 'f' }),
        Value::Int(i) => write!(out, "{i}").unwrap(),
        Value::Float(f) => write!(out, "x{:x}", f.get().to_bits()).unwrap(),
        Value::Str(s) => write!(out, "{:?}", &**s).unwrap(),
        Value::List(l) => {
            let l = l.borrow();
            write!(out, "{}[", l.capacity()).unwrap();
            for v in l.iter() {
                told(v, keys, out);
                out.push(' ');
            }
            out.push(']');
        }
        Value::Map(m) => {
            let m = m.borrow();
            let kind = if m.is_row() { "row" } else { "table" };
            let kind = if m.is_unasked() { "data" } else { kind };
            write!(out, "{kind} {}{{", m.shape()).unwrap();
            for (key, v) in m.iter() {
                if m.shape() == crate::shape::NONE {
                    keys.insert(key.as_ptr() as usize);
                }
                write!(out, "{:?}:", &**key).unwrap();
                told(v, keys, out);
                out.push(' ');
            }
            out.push('}');
        }
        _ => panic!("no value of JSON"),
    }
}

/// What a reader says of a text: the whole of its value, or its error. And how many blocks the
/// keys took that no shape has.
fn said(read: Result<Value, serde_json::Error>) -> (String, usize) {
    match read {
        Ok(v) => {
            let mut keys = HashSet::new();
            let mut out = String::new();
            told(&v, &mut keys, &mut out);
            (out, keys.len())
        }
        Err(e) => (format!("error: {e}"), 0),
    }
}

/// Runs `with` on a thread that has no shape yet, and room for the reader that calls itself.
fn alone<T: Send + 'static>(with: impl FnOnce() -> T + Send + 'static) -> T {
    let thread = std::thread::Builder::new().stack_size(256 << 20);
    thread.spawn(with).unwrap().join().expect("no panic")
}

/// A script reads a field of every map in there by its name: each has asked for its shape then.
fn ask_all(v: &Value) {
    match v {
        Value::List(l) => l.borrow().iter().for_each(ask_all),
        Value::Map(m) => {
            m.borrow_mut().read_by_name();
            m.borrow().iter().for_each(|(_, v)| ask_all(v));
        }
        _ => {}
    }
}

/// Whether `is` is what `was` says. One thing may be better: a map that nobody asked yet has its
/// shape where somebody has asked another one with these keys.
fn agree(is: &str, was: &str) -> bool {
    let mut maps = was.split("data 0{");
    let mut rest = maps.next().and_then(|first| is.strip_prefix(first));
    for behind in maps {
        rest = rest.and_then(|rest| {
            let (kind, rest) = rest.split_once('{')?;
            let shape = kind.strip_prefix("row ");
            let has_one = shape.is_some_and(|n| n != "0" && n.parse::<u32>().is_ok());
            rest.strip_prefix(behind)
                .filter(|_| kind == "data 0" || has_one)
        });
    }
    rest == Some("")
}

/// Holds the reader to the one before it on every one of `texts`, both with a tree of shapes of
/// their own. So a shape's number says too that they were made in the same order. A script reads
/// what is in every third text.
fn same(texts: Vec<Vec<u8>>) -> usize {
    let by = |read: fn(&[u8]) -> Result<Value, serde_json::Error>, texts: Vec<Vec<u8>>| {
        alone(move || {
            let said = texts.iter().enumerate().map(|(n, text)| {
                let read = read(text);
                let asked = read.as_ref().ok().filter(|_| n % 3 == 0).cloned();
                let said = said(read);
                asked.iter().for_each(ask_all);
                said
            });
            (said.collect::<Vec<_>>(), texts)
        })
    };
    let now = |text: &[u8]| match std::str::from_utf8(text) {
        Ok(text) => read(text),
        Err(_) => read_slice(text),
    };
    let (was, texts) = by(before, texts);
    let (is, texts) = by(now, texts);
    let mut wrong = 0;
    // One text may have a key once more than it was, all of them have fewer.
    let (mut keys_were, mut keys_are) = (0, 0);
    for (((was, were), (is, are)), text) in was.iter().zip(&is).zip(&texts) {
        let agree = agree(is, was);
        assert!(agree, "{}\n{is}\n{was}", String::from_utf8_lossy(text));
        wrong += usize::from(was.starts_with("error"));
        keys_were += were;
        keys_are += are;
    }
    assert!(
        keys_are <= keys_were,
        "{keys_are} blocks for keys, not {keys_were}"
    );
    wrong
}

/// A stream of numbers that is the same every run.
struct Rolls(u64);

impl Rolls {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        ((self.next() >> 32) as usize) % n
    }

    fn one<'a, T: ?Sized>(&mut self, of: &[&'a T]) -> &'a T {
        of[self.below(of.len())]
    }
}

/// Writes documents: every kind of value, and rows of objects that repeat their keys, mostly.
struct Writes {
    rolls: Rolls,
    out: String,
    /// What stands wherever a blank may: nothing, something else each time, or lines.
    style: usize,
    deep: usize,
}

impl Writes {
    fn new(seed: u64) -> Writes {
        Writes {
            rolls: Rolls(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1),
            out: String::new(),
            style: 0,
            deep: 0,
        }
    }

    fn document(&mut self) -> String {
        self.out.clear();
        self.style = self.rolls.below(5);
        self.blank(false);
        match self.rolls.below(8) {
            0..=2 => self.rows(3),
            _ => self.value(3),
        }
        self.blank(false);
        std::mem::take(&mut self.out)
    }

    /// Where a blank may stand; `is_line` where an indented file has a new line.
    fn blank(&mut self, is_line: bool) {
        match self.style {
            0 | 1 => {}
            2 => {
                if is_line {
                    self.out.push('\n');
                    let deep = 2 * self.deep;
                    self.out.extend(std::iter::repeat_n(' ', deep));
                }
            }
            3 => {
                if self.rolls.below(3) == 0 {
                    self.out.push(' ');
                }
            }
            _ => {
                for _ in 0..self.rolls.below(4) {
                    let blank =
                        self.rolls
                            .one(&[" ", "\n", "\t", "\r", "\r\n", "                 "]);
                    self.out.push_str(blank);
                }
            }
        }
    }

    fn value(&mut self, deep: usize) {
        match self.rolls.below(if deep == 0 { 8 } else { 14 }) {
            0 => self.out.push_str("null"),
            1 => self.out.push_str("true"),
            2 => self.out.push_str("false"),
            3 | 4 => self.number(),
            5..=7 => self.string(),
            8 | 9 => {
                let many = match self.rolls.below(12) {
                    0 => self.rolls.below(80),
                    _ => self.rolls.below(6),
                };
                self.list(many, |to, _| to.value(deep - 1));
            }
            10..=12 => {
                let keys = self.keys();
                self.object(&keys, deep);
            }
            _ => self.rows(deep),
        }
    }

    fn list(&mut self, many: usize, mut item: impl FnMut(&mut Writes, usize)) {
        self.out.push('[');
        self.deep += 1;
        for n in 0..many {
            if n > 0 {
                self.out.push(',');
            }
            self.blank(true);
            item(self, n);
            self.blank(false);
        }
        self.deep -= 1;
        self.blank(many > 0);
        self.out.push(']');
    }

    fn object(&mut self, keys: &[String], deep: usize) {
        self.out.push('{');
        self.deep += 1;
        for (n, key) in keys.iter().enumerate() {
            if n > 0 {
                self.out.push(',');
            }
            self.blank(true);
            self.out.push_str(key);
            self.blank(false);
            self.out.push(':');
            if self.style == 2 {
                self.out.push(' ');
            }
            self.blank(false);
            self.value(deep.saturating_sub(1));
            self.blank(false);
        }
        self.deep -= 1;
        self.blank(!keys.is_empty());
        self.out.push('}');
    }

    /// Objects that have the keys of the one before them, but for a few.
    fn rows(&mut self, deep: usize) {
        let mut keys = self.keys();
        let many = 1 + self.rolls.below(8);
        self.list(many, |to, _| {
            let other = to.key();
            let at = to.rolls.below(keys.len() + 1);
            match to.rolls.below(24) {
                0 => keys.insert(at, other),
                1 if at < keys.len() => drop(keys.remove(at)),
                2 if at < keys.len() => keys[at] = other,
                3 => keys.reverse(),
                4 if at < keys.len() => keys.push(keys[at].clone()),
                5 => keys = to.keys(),
                6 => return to.value(deep.saturating_sub(1)),
                _ => {}
            }
            to.object(&keys, deep);
        });
    }

    fn keys(&mut self) -> Vec<String> {
        let many = match self.rolls.below(30) {
            0 => 30 + self.rolls.below(10),
            1 => self.rolls.below(16),
            _ => self.rolls.below(6),
        };
        (0..many).map(|_| self.key()).collect()
    }

    /// A key as it is written, with its quotes.
    fn key(&mut self) -> String {
        let n = self.rolls.below(60);
        match self.rolls.below(40) {
            0 => {
                let out = std::mem::take(&mut self.out);
                self.string();
                std::mem::replace(&mut self.out, out)
            }
            1 => format!("\"{}{n}\"", "k".repeat(n)),
            2 => format!("\"{}\"", "k".repeat(60 + n / 6)),
            // The same key as another one, written otherwise.
            3 => format!("\"\\u0061{}\"", n % 4),
            4 => String::from("\"\""),
            5..=20 => format!("\"a{}\"", n % 4),
            21..=30 => format!("\"key{n}\""),
            _ => {
                let names = [
                    "id",
                    "name",
                    "at",
                    "x",
                    "y",
                    "tags",
                    "ok",
                    "balance",
                    "description_of_it",
                ];
                format!("\"{}\"", names[n % names.len()])
            }
        }
    }

    fn digits(&mut self, many: usize) {
        for _ in 0..many {
            let digit = b'0' + self.rolls.below(10) as u8;
            self.out.push(char::from(digit));
        }
    }

    fn number(&mut self) {
        let edges = [
            "0",
            "-0",
            "1",
            "-1",
            "9223372036854775807",
            "9223372036854775808",
            "-9223372036854775808",
            "-9223372036854775809",
            "18446744073709551615",
            "18446744073709551616",
            "999999999999999999",
            "1000000000000000000",
            "9999999999999999999",
            "10000000000000000000",
            "9007199254740993",
            "0.1",
            "-0.0",
            "1e23",
            "1E+2",
            "0e0",
            "-0e5",
            "1e-400",
            "0e99999999999",
            "1e-99999999999",
            "1.7976931348623157e308",
            "2.2250738585072011e-308",
            "5e-324",
            "2.5e-324",
            "9007199254740993.0",
            "0.000000000000000000000000000000000000000000000000000000000000001e63",
            "179.99",
            "1e22",
            "1e-22",
        ];
        match self.rolls.below(10) {
            0 | 1 => self.out.push_str(edges[self.rolls.below(edges.len())]),
            2..=5 => {
                let n = self.rolls.next() >> self.rolls.below(64);
                let sign = self.rolls.one(&["", "", "-"]);
                self.out.push_str(&format!("{sign}{n}"));
            }
            6 => {
                let x = f64::from_bits(self.rolls.next());
                let x = if x.is_finite() { x } else { 0.1 };
                self.out.push_str(&serde_json::to_string(&x).unwrap());
            }
            7 => {
                let x = self.rolls.below(1 << 30) as f64 / 1000.0;
                self.out.push_str(&serde_json::to_string(&x).unwrap());
            }
            _ => {
                let sign = self.rolls.one(&["", "-"]);
                self.out.push_str(sign);
                let whole = self.rolls.below(24);
                match whole {
                    0 => self.out.push('0'),
                    _ => {
                        self.out.push(char::from(b'1' + self.rolls.below(9) as u8));
                        self.digits(whole - 1);
                    }
                }
                let part = self.rolls.below(30);
                if part > 0 && self.rolls.below(3) > 0 {
                    self.out.push('.');
                    self.digits(part);
                }
                if self.rolls.below(3) == 0 {
                    let e = self.rolls.one(&["e", "E", "e+", "E-", "e-"]);
                    self.out.push_str(e);
                    // Rarely more than a float has: that is an error then.
                    let many =
                        1 + usize::from(self.rolls.below(4) == 0) + self.rolls.below(30) / 29;
                    self.digits(many);
                }
            }
        }
    }

    fn string(&mut self) {
        self.out.push('"');
        let many = match self.rolls.below(6) {
            0 => self.rolls.below(80),
            1 => 0,
            _ => self.rolls.below(18),
        };
        // Most have nothing special in them.
        let kinds = if self.rolls.below(3) == 0 { 12 } else { 1 };
        for _ in 0..many {
            match self.rolls.below(kinds) {
                0..=5 => {
                    let c = b' ' + self.rolls.below(95) as u8;
                    let c = if matches!(c, b'"' | b'\\') { b'a' } else { c };
                    self.out.push(char::from(c));
                }
                6 => {
                    let c = self.rolls.one(&[
                        "é", "ß", "大", "🚬", "\u{7f}", "\u{80}", "\u{2028}", "\u{ffff}",
                    ]);
                    self.out.push_str(c);
                }
                7 | 8 => {
                    let c = self
                        .rolls
                        .one(&["\\\"", "\\\\", "\\/", "\\b", "\\f", "\\n", "\\r", "\\t"]);
                    self.out.push_str(c);
                }
                9 => {
                    let c = self.rolls.below(0xd800);
                    self.out.push_str(&format!("\\u{c:04x}"));
                }
                10 => {
                    let c = 0xe000 + self.rolls.below(0x2000);
                    self.out.push_str(&format!("\\u{c:04X}"));
                }
                _ => {
                    let (one, two) = (self.rolls.below(0x400), self.rolls.below(0x400));
                    let pair = format!("\\u{:04x}\\u{:04X}", 0xd800 + one, 0xdc00 + two);
                    self.out.push_str(&pair);
                }
            }
        }
        self.out.push('"');
    }
}

/// `text` with one thing wrong with it, or with none that matters.
fn damaged(text: &str, rolls: &mut Rolls) -> Vec<u8> {
    let mut bytes = text.as_bytes().to_vec();
    let at = rolls.below(bytes.len().max(1));
    let odd = b"\"\\{}[],:0123456789.-+eEtfnul \n\t\x00\x1f\x7f\x80\xc3\xff";
    match rolls.below(8) {
        0 if at < bytes.len() => bytes[at] = rolls.next() as u8,
        1..=3 if at < bytes.len() => bytes[at] = odd[rolls.below(odd.len())],
        4 if at < bytes.len() => drop(bytes.remove(at)),
        5 if at < bytes.len() => bytes.insert(at, bytes[at]),
        6 => bytes.insert(at, odd[rolls.below(odd.len())]),
        _ => bytes.truncate(at),
    }
    bytes
}

/// So many of `all`, which a build that isn't optimized does in a reasonable time.
fn few(all: u64) -> u64 {
    match cfg!(debug_assertions) {
        true => all / 10,
        false => all,
    }
}

/// `rounds` threads' worth of documents, 200 each, and each of them damaged five times.
fn random(rounds: std::ops::Range<u64>) {
    let (mut texts, mut damages, mut wrong) = (0, 0, 0);
    for round in rounds {
        let mut writes = Writes::new(round + 1);
        let documents: Vec<String> = (0..200).map(|_| writes.document()).collect();
        let mut rolls = Rolls(round + 1);
        let bad: Vec<Vec<u8>> = documents
            .iter()
            .flat_map(|text| [text; 5])
            .map(|text| damaged(text, &mut rolls))
            .collect();
        texts += documents.len();
        damages += bad.len();
        // A float past the largest is the only thing that may be wrong with a document.
        let whole = documents.into_iter().map(String::into_bytes).collect();
        assert!(same(whole) < 20, "round {round}");
        wrong += same(bad);
    }
    println!("{texts} documents, {damages} damaged ones, {wrong} of them no JSON");
    assert!(wrong * 2 > damages && wrong < damages);
}

#[test]
fn random_documents_whole_and_damaged_are_read_as_before() {
    random(0..few(40));
}

#[test]
#[ignore = "minutes: cargo test --release --lib -- --ignored --nocapture two_hundred_thousand"]
fn two_hundred_thousand_documents_and_a_million_damaged_ones() {
    random(1_000..2_000);
}

#[test]
fn a_text_cut_at_every_place_is_refused_as_before() {
    let mut writes = Writes::new(77);
    let mut texts = Vec::new();
    while texts.len() < few(20_000) as usize {
        let text = writes.document();
        if text.len() < 200 {
            texts.extend((0..=text.len()).map(|to| text.as_bytes()[..to].to_vec()));
        }
    }
    same(texts);
}

/// Texts at the edges of what JSON is, each with what is read or said.
const CORNERS: &[(&str, &str)] = &[
    ("-0", "x8000000000000000"),
    ("-0.0", "x8000000000000000"),
    ("0", "0"),
    ("1e400", "error: number out of range at line 1 column 5"),
    ("-1e400", "error: number out of range at line 1 column 6"),
    ("1E+2", "x4059000000000000"),
    ("0e99999999999", "x0"),
    ("1e-99999999999", "x0"),
    ("1e99999999999", "error: number out of range at line 1 column 12"),
    ("01", "error: invalid number at line 1 column 2"),
    ("-01", "error: invalid number at line 1 column 3"),
    ("00", "error: invalid number at line 1 column 2"),
    ("-", "error: EOF while parsing a value at line 1 column 1"),
    ("- 1", "error: invalid number at line 1 column 2"),
    ("+1", "error: expected value at line 1 column 1"),
    ("1.", "error: EOF while parsing a value at line 1 column 2"),
    ("1.x", "error: invalid number at line 1 column 3"),
    ("1.e5", "error: invalid number at line 1 column 3"),
    (".5", "error: expected value at line 1 column 1"),
    ("1e", "error: EOF while parsing a value at line 1 column 2"),
    ("1e+", "error: EOF while parsing a value at line 1 column 3"),
    ("1e+-1", "error: invalid number at line 1 column 4"),
    ("0x10", "error: trailing characters at line 1 column 2"),
    ("NaN", "error: expected value at line 1 column 1"),
    ("Infinity", "error: expected value at line 1 column 1"),
    ("inf", "error: expected value at line 1 column 1"),
    ("999999999999999999", "999999999999999999"),
    ("1000000000000000000", "1000000000000000000"),
    ("9223372036854775807", "9223372036854775807"),
    ("9223372036854775808", "x43e0000000000000"),
    ("-9223372036854775808", "-9223372036854775808"),
    ("-9223372036854775809", "xc3e0000000000000"),
    ("9999999999999999999", "x43e158e460913d00"),
    ("18446744073709551615", "x43f0000000000000"),
    ("18446744073709551616", "x43f0000000000000"),
    ("12345678901234567890", "x43e56a95319d63e1"),
    ("\"\\ud800\"", "error: unexpected end of hex escape at line 1 column 8"),
    ("\"\\ud800\\n\"", "error: unexpected end of hex escape at line 1 column 9"),
    ("\"\\ud800\\ud800\"", "error: lone leading surrogate in hex escape at line 1 column 13"),
    ("\"\\udc00\"", "error: lone leading surrogate in hex escape at line 1 column 7"),
    ("\"\\ud83d\\ude00\"", "\"😀\""),
    ("\"\\uD83D\\uDE00\"", "\"😀\""),
    ("\"\\u0000\"", "\"\\0\""),
    ("\"\\u00e9\\u5927\"", "\"é大\""),
    ("\"\\u00g0\"", "error: invalid escape at line 1 column 7"),
    ("\"\\u+123\"", "error: invalid escape at line 1 column 7"),
    ("\"\\u12\"", "error: EOF while parsing a string at line 1 column 6"),
    ("\"\\x41\"", "error: invalid escape at line 1 column 3"),
    ("\"\\", "error: EOF while parsing a string at line 1 column 2"),
    ("\"a\tb\"", "error: control character (\\u0000-\\u001F) found while parsing a string at line 1 column 3"),
    ("\"a\nb\"", "error: control character (\\u0000-\\u001F) found while parsing a string at line 2 column 0"),
    ("\"\u{7f}\"", "\"\\u{7f}\""),
    ("\"", "error: EOF while parsing a string at line 1 column 1"),
    ("\"abc", "error: EOF while parsing a string at line 1 column 4"),
    ("'a'", "error: expected value at line 1 column 1"),
    ("\u{feff}1", "error: expected value at line 1 column 1"),
    ("\u{a0}1", "error: expected value at line 1 column 1"),
    ("\u{b}1", "error: expected value at line 1 column 1"),
    ("\u{c}1", "error: expected value at line 1 column 1"),
    ("", "error: EOF while parsing a value at line 1 column 0"),
    (" \n\t\r ", "error: EOF while parsing a value at line 2 column 3"),
    ("\0", "error: expected value at line 1 column 1"),
    (" \r\n\t1 ", "1"),
    ("[]", "0[]"),
    ("[ ]", "0[]"),
    ("{ }", "row 1{}"),
    ("[1,]", "error: trailing comma at line 1 column 4"),
    ("[,1]", "error: expected value at line 1 column 2"),
    ("[1,,2]", "error: expected value at line 1 column 4"),
    ("[1 2]", "error: expected `,` or `]` at line 1 column 4"),
    ("[1", "error: EOF while parsing a list at line 1 column 2"),
    ("[1,", "error: EOF while parsing a value at line 1 column 3"),
    ("[", "error: EOF while parsing a list at line 1 column 1"),
    ("]", "error: expected value at line 1 column 1"),
    ("[1}", "error: expected `,` or `]` at line 1 column 3"),
    ("{\"a\":1,}", "error: trailing comma at line 1 column 8"),
    ("{\"a\"}", "error: expected `:` at line 1 column 5"),
    ("{\"a\":}", "error: expected value at line 1 column 6"),
    ("{\"a\" 1}", "error: expected `:` at line 1 column 6"),
    ("{\"a\":1 \"b\":2}", "error: expected `,` or `}` at line 1 column 8"),
    ("{\"a\":1]", "error: expected `,` or `}` at line 1 column 7"),
    ("{,}", "error: key must be a string at line 1 column 2"),
    ("{a:1}", "error: key must be a string at line 1 column 2"),
    ("{1:1}", "error: key must be a string at line 1 column 2"),
    ("{", "error: EOF while parsing an object at line 1 column 1"),
    ("{\"a\"", "error: EOF while parsing an object at line 1 column 4"),
    ("{\"a\":", "error: EOF while parsing a value at line 1 column 5"),
    ("{\"a\":1", "error: EOF while parsing an object at line 1 column 6"),
    ("{\"a\":1,", "error: EOF while parsing a value at line 1 column 7"),
    ("nul", "error: EOF while parsing a value at line 1 column 3"),
    ("nulL", "error: expected ident at line 1 column 4"),
    ("tru", "error: EOF while parsing a value at line 1 column 3"),
    ("trux", "error: expected ident at line 1 column 4"),
    ("fals ", "error: expected ident at line 1 column 5"),
    ("True", "error: expected value at line 1 column 1"),
    ("nullx", "error: trailing characters at line 1 column 5"),
    ("1 2", "error: trailing characters at line 1 column 3"),
    ("[1] [2]", "error: trailing characters at line 1 column 5"),
    ("{} {}", "error: trailing characters at line 1 column 4"),
    ("1,", "error: trailing characters at line 1 column 2"),
    ("[1] // no", "error: trailing characters at line 1 column 5"),
];

#[test]
fn the_corners_of_json_are_read_as_they_say() {
    let mut wrong = Vec::new();
    for (text, want) in CORNERS {
        for (said, _) in [said(read(text)), said(read_slice(text.as_bytes()))] {
            if said != *want {
                wrong.push(format!("{text:?} is {said:?} and not {want:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    let texts = CORNERS.iter().map(|(text, _)| *text);
    // By itself, in a list, in an object, and where another object had something else.
    let around = texts.flat_map(|text| {
        [
            text.to_string(),
            format!("[{text}]"),
            format!("[0, {text} ,1]"),
            format!("{{\"k\":{text}}}"),
            format!("[{{\"k\":[]}},\n {{\"k\":{text}}}, {{\"k\":{text}}}, {{\"k\": {text}}}]"),
        ]
    });
    same(around.map(String::into_bytes).collect());
}

#[test]
fn bytes_that_are_no_text_are_refused_as_before() {
    let mut texts: Vec<Vec<u8>> = Vec::new();
    for bad in [
        &b"\xff"[..],
        b"\xc3",
        b"\xe5\xa4",
        b"\xf0\x9f\x98",
        b"\xed\xa0\x80",
        b"\x80",
        b"\xc0\xaf",
    ] {
        for (front, back) in [
            ("", ""),
            ("\"", "\""),
            ("\"a", "b\""),
            ("\"\\n", "\\n\""),
            ("[1, \"é", "\"]"),
            ("{\"k", "\": 1}"),
            ("[1] ", ""),
            ("[1", "]"),
            // Something else is wrong before it, or behind it.
            ("[1 2, \"", "\"]"),
            ("[\"", "\", 1 2]"),
        ] {
            texts.push([front.as_bytes(), bad, back.as_bytes()].concat());
            let deep = "[".repeat(300);
            texts.push([deep.as_bytes(), front.as_bytes(), bad, back.as_bytes()].concat());
        }
    }
    let many = texts.len();
    assert_eq!(same(texts), many);
}

/// So many lists and maps by turns, with `inside` in the last.
fn nested(deep: usize, inside: &str) -> String {
    let front = |n: usize| if n % 2 == 0 { "[" } else { "{\"a\":" };
    let back = |n: usize| if n % 2 == 0 { "]" } else { "}" };
    let fronts: String = (0..deep).map(front).collect();
    let backs: String = (0..deep).rev().map(back).collect();
    fronts + inside + &backs
}

#[test]
fn a_text_of_any_depth_is_read() {
    for deep in [1, 126, 127, 128, 129, 1_000, 5_000] {
        same(vec![
            nested(deep, "7").into_bytes(),
            nested(deep, "[]").into_bytes(),
        ]);
    }
    // On a stack of 2 MB, as a test has: no level of a text takes any of it.
    for deep in [100_000, 1_000_000] {
        let text = nested(deep, "[1,{\"b\":2}]");
        let value = read(&text).expect("a value");
        assert_eq!(line_of(&value).unwrap(), text);
        // As the second of two, it is read against the first.
        let two = format!("[{text},{text}]");
        assert_eq!(line_of(&read(&two).expect("a value")).unwrap(), two);
        drop(value);
    }
}

#[test]
fn a_mistake_in_a_deep_text_is_said_where_it_is() {
    // The words of the reader that calls itself, on a stack that is large enough for it.
    let mut texts = Vec::new();
    let mut rolls = Rolls(9);
    for (text, _) in CORNERS {
        for deep in [120, 126, 127, 128, 129, 700] {
            texts.push(nested(deep, text));
            // Behind something deep that is right, and inside of something that has more.
            let right = nested(200, "[\"]}\\\"\", {\"[\": 1}]");
            texts.push(format!(
                "[{right},\n {right}, {{\"b\": {}, \"c\": 1}}]",
                nested(deep, text)
            ));
            texts.push(format!("{{\"a\": {right}, \"b\":\n{text}}}"));
        }
    }
    for deep in [100, 127, 128, 129, 130, 1_000, 3_000] {
        let text = nested(deep, "[1, {\"b\": \"x\"}]");
        texts.push(format!("{text}]"));
        texts.push(format!("{text} {text}"));
        texts.push(text.replace(":", ":\n"));
        for _ in 0..40 {
            let at = rolls.below(text.len());
            texts.push(text[..at].to_string());
            texts.push(format!("{}?{}", &text[..at], &text[at + 1..]));
            texts.push(format!("{}{}", &text[..at], &text[at + 1..]));
        }
    }
    let wrong = same(texts.into_iter().map(String::into_bytes).collect());
    assert!(wrong > 1_000, "{wrong}");
    // One that nobody could look for by calling itself.
    let text = "[".repeat(1_000_000);
    let said = read(&text).map(|_| ()).expect_err("no JSON").to_string();
    assert_eq!(said, "EOF while parsing a list at line 1 column 1000000");
    let text = format!("[{},\n 1 2]", nested(1_000_000, "{}"));
    let said = read(&text).map(|_| ()).expect_err("no JSON").to_string();
    assert_eq!(said, "expected `,` or `]` at line 2 column 4");
}

/// `serde_json` gets to see the first bytes from the place on, and more of them where the mistake is
/// at the end of those.
#[test]
fn a_mistake_behind_a_long_word_is_said_where_it_is() {
    let mut texts = Vec::new();
    let near = |shown: usize, behind: usize| shown - 24..shown + behind;
    for long in near(SHOWN, 8).chain(near(16 * SHOWN, 2).step_by(3)) {
        let (word, digits, blanks) = ("x".repeat(long), "7".repeat(long), " ".repeat(long));
        for wrong in [
            format!("\"{word}"),
            format!("\"{word}\\q\""),
            format!("\"{word}\\ud800\""),
            format!("\"{word}\n\""),
            format!("\"{word}\" 1"),
            format!("\"{word}\":1 2"),
            digits.clone(),
            format!("{digits}."),
            format!("0.{digits}e"),
            format!("1{blanks}2"),
            format!("[1{blanks}2]"),
            format!("{{\"a\"{blanks}2}}"),
        ] {
            for front in ["", "[", "[1,\n", "{\"a\":[2],", "{\"a\":"] {
                texts.push(format!("{front}{wrong}"));
                texts.push(format!("{front}{wrong}, and more {word}"));
            }
        }
    }
    let many = texts.len();
    let wrong = same(texts.into_iter().map(String::into_bytes).collect());
    assert_eq!(wrong, many);
}

/// Memory whose last byte is the last one that may be read: the page behind it is taken away.
#[cfg(unix)]
struct Edge {
    at: *mut u8,
    page: usize,
}

#[cfg(unix)]
impl Edge {
    fn new() -> Edge {
        // SAFETY: both pages are new and nobody else's. The second may not be touched from here on.
        unsafe {
            let page = libc::sysconf(libc::_SC_PAGESIZE) as usize;
            let (read, new) = (
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANON,
            );
            let at = libc::mmap(std::ptr::null_mut(), 2 * page, read, new, -1, 0);
            assert_ne!(at, libc::MAP_FAILED);
            let at = at.cast::<u8>();
            assert_eq!(
                libc::mprotect(at.add(page).cast(), page, libc::PROT_NONE),
                0
            );
            Edge { at, page }
        }
    }

    /// `text` again, with its end at the edge.
    fn put(&mut self, text: &str) -> &str {
        assert!(text.len() <= self.page);
        // SAFETY: the bytes are written into the first page, up to its end, and read from there
        // as the text they were.
        unsafe {
            let to = self.at.add(self.page - text.len());
            std::ptr::copy_nonoverlapping(text.as_ptr(), to, text.len());
            std::str::from_utf8(std::slice::from_raw_parts(to, text.len())).unwrap()
        }
    }
}

#[cfg(unix)]
impl Drop for Edge {
    fn drop(&mut self) {
        // SAFETY: nothing of the two pages is lent out any more.
        unsafe { libc::munmap(self.at.cast(), 2 * self.page) };
    }
}

#[cfg(unix)]
#[test]
fn nothing_behind_a_text_is_read() {
    let mut edge = Edge::new();
    let mut hold = |text: &str| {
        let want = said(read(text));
        assert_eq!(said(read(edge.put(text))), want, "{text:?}");
    };
    // Whatever ends a text, so many bytes from its end and at every place among sixteen: a
    // string, a number, blanks, a key like the one before it.
    for front in 0..17 {
        let front = " ".repeat(front);
        for long in 0..40 {
            let word = "é".repeat(long / 7) + &"x".repeat(long);
            let digits = "1234567890".repeat(4);
            for text in [
                format!("{front}\"{word}\""),
                format!("{front}\"{word}"),
                format!("{front}\"{word}\\n{word}\""),
                format!("{front}\"{word}\\"),
                format!("{front}\"{word}\\u00e9"),
                format!("{front}\"{word}\\ud83d\\ude0"),
                format!("{front}{}", &digits[..long]),
                format!("{front}-{}", &digits[..long]),
                format!("{front}0.{}", &digits[..long]),
                format!("{front}1{}", " ".repeat(long)),
                format!("{front}[{}", "\n".repeat(long)),
                format!("{front}[1,{}]", " ".repeat(long)),
                format!("{front}[{{\"{word}\":1}},{{\"{word}\":1}},{{\"{word}\":1}}]"),
                format!("{front}[{{\"{word}\":1}},{{\"{word}\":1}},{{\"{word}\":"),
                format!("{front}[{{\"{word}\":1}},{{\"{word}\":1}},{{\"{word}"),
                format!(
                    "{front}[{{\"a\":1,\"{word}\":1}},{{\"a\":1,\"{word}\":1}},{{\"a\":1,\"{word}"
                ),
            ] {
                hold(&text);
            }
        }
    }
    // And a text that is right, cut at every place.
    let text = Writes::new(5).document();
    for (to, _) in text.char_indices().take_while(|(to, _)| *to < 3_000) {
        hold(&text[..to]);
    }
}

#[test]
fn objects_that_go_no_way_are_records_as_before() {
    let rows = |keys: &[&str], many: usize| {
        let row: Vec<String> = keys.iter().map(|key| format!("\"{key}\":1")).collect();
        vec![format!("{{{}}}", row.join(",")); many].join(",")
    };
    // So many objects by themselves that there is no way left. None of them has a shape.
    let full: Vec<String> = (0..MOST + 50)
        .map(|n| format!("\"k{n}\":{{\"a{n}\":1}}"))
        .collect();
    let full = full.join(",");
    // So many places with an object that not all of them know how the last one began.
    let places: Vec<String> = (0..300)
        .map(|n| format!("{{\"k{n}\":{{\"x\":1}}}},{{\"k{n}\":{{\"x\":2}}}}"))
        .collect();
    let places = format!("\"places\":[{}]", places.join(","));
    let long = "k".repeat(70);
    let wide: Vec<String> = (0..40).map(|n| format!("wide{n}")).collect();
    let wide: Vec<&str> = wide.iter().map(String::as_str).collect();
    let mut texts = Vec::new();
    for front in ["", &full, &places] {
        let front = format!(
            "{{{front}{}\"rows\":[",
            if front.is_empty() { "" } else { "," }
        );
        for keys in [
            &["x", "y"][..],
            &["x"],
            &["x", "y", "x"],
            &["x", "x"],
            &["x", &long],
            &wide,
            &wide[..32],
            &wide[..33],
            &[
                "a",
                "b",
                "c",
                "d",
                "e",
                "f",
                "g",
                "h",
                "one key that is longer than that",
            ],
        ] {
            for many in 1..4 {
                let more = [
                    String::new(),
                    format!(",{}", rows(&["x", "z"], 2)),
                    format!(",{}", rows(&["x"], 1)),
                    format!(",{}", rows(&[], 1)),
                    format!(",7,{}", rows(keys, 1)),
                    // The keys of the one before it, but one is there twice.
                    format!(",{}", rows(&[keys, &keys[..1]].concat(), 2)),
                    format!(",{},{}", rows(&["y", "x"], 1), rows(keys, 2)),
                ];
                for more in more {
                    texts.push(format!("{front}{}{more}]}}", rows(keys, many)).into_bytes());
                }
            }
        }
    }
    assert_eq!(same(texts), 0);
}

/// Rust's library is the judge: it gives the float nearest to a text, and of two the even one.
#[test]
fn a_float_is_the_one_nearest_to_its_digits() {
    let mut rolls = Rolls(3);
    let right = |n: u64, power: i64| -> f64 { format!("{n}e{power}").parse().unwrap() };
    let check = |n: u64, power: i64| {
        let is = nearest(n, power).map(f64::to_bits);
        assert_eq!(is, Some(right(n, power).to_bits()), "{n}e{power}");
    };
    for power in -27..=27 {
        for n in [
            0,
            1,
            9,
            1 << 53,
            (1 << 53) + 1,
            (1 << 54) + 2,
            i64::MAX as u64,
            9_999_999_999_999_999_999,
            u64::MAX,
        ] {
            check(n, power);
        }
        for _ in 0..few(20_000) {
            check(rolls.next() >> rolls.below(64), power);
            // Digits as programs write them: a float's own, and some with a few zeros behind.
            let x = rolls.next() >> 11;
            check(x * 1_000 + x % 1_000, power);
            check(x * 10, power);
        }
    }
    // Beyond that it has some, and says nothing of the others.
    let (mut some, mut none) = (0, 0);
    for power in (-40..-27).chain(28..50) {
        for _ in 0..few(5_000) {
            let n = rolls.next() >> rolls.below(64);
            match nearest(n, power) {
                Some(x) => assert_eq!(x.to_bits(), right(n, power).to_bits(), "{n}e{power}"),
                None => none += 1,
            }
            some += usize::from(n != 0 && nearest(n, power).is_some());
        }
    }
    assert!(some > 1_000 && none > 10_000, "{some} and {none}");
    // The middle between two floats, which goes to the even one, and its neighbors on both sides.
    // It is an odd number of 54 bits, moved up or down by some.
    let mut middles = 0;
    for _ in 0..few(400_000) {
        // Over ten to a power: that is five to it, and then it's moved down.
        let odd = rolls.next() >> 10 | 1 | 1 << 53;
        let power = rolls.below(5) as u32;
        let down = odd
            .checked_mul(5_u64.pow(power))
            .map(|n| (n, -i64::from(power)));
        // Times ten to a power: the odd number has to have that many fives in it.
        let power = rolls.below(24) as u32;
        let fives = 5_u64.pow(power);
        let (least, most) = ((1 << 53) / fives + 1, ((1 << 54) - 1) / fives);
        let odd = (least + rolls.next() % (most - least + 1).max(1)) | 1;
        let is_middle = odd <= most && (1 << 53..1 << 54).contains(&(odd * fives));
        let up = is_middle.then(|| {
            let room = rolls.below(odd.leading_zeros() as usize + 1);
            (odd << room, i64::from(power))
        });
        for (n, power) in down.into_iter().chain(up) {
            for n in [n - 1, n, n.saturating_add(1)] {
                check(n, power);
            }
            middles += 1;
        }
    }
    assert!(middles > few(500_000), "{middles}");
}

/// `numbers` are ints where they are written so and have room, and else the floats that Rust's
/// library finds nearest to them.
fn are_nearest(numbers: &[String]) {
    let Ok(Value::List(list)) = read(&format!("[{}]", numbers.join(","))) else {
        panic!("a list of {}", numbers.len());
    };
    assert_eq!(list.borrow().len(), numbers.len());
    for (is, number) in list.borrow().iter().zip(numbers) {
        match is {
            Value::Int(n) => assert_eq!(n.to_string(), *number),
            Value::Float(x) => {
                let want: f64 = number.parse().unwrap();
                assert_eq!(x.get().to_bits(), want.to_bits(), "{number}");
                assert!(number.parse::<i64>().is_err(), "{number}");
            }
            other => panic!("{number} is a {}", other.type_name()),
        }
    }
}

#[test]
fn numbers_as_programs_write_them_are_the_nearest_floats() {
    let mut rolls = Rolls(11);
    for _ in 0..few(100) {
        let mut numbers = Vec::new();
        for _ in 0..1_000 {
            let share = |rolls: &mut Rolls| (rolls.next() >> 11) as f64 / (1_u64 << 53) as f64;
            let power = rolls.below(57) as i32 - 28;
            let x = share(&mut rolls);
            let sign = if rolls.below(4) == 0 { "-" } else { "" };
            numbers.push(format!(
                "{sign}{}.{}e{power}",
                rolls.below(10),
                rolls.below(1_000)
            ));
            numbers.push(format!(
                "{sign}{}E+{}",
                1 + rolls.below(99_999),
                rolls.below(40)
            ));
            numbers.push(format!(
                "{}",
                10_u64.pow(19) + rolls.next() % 8_446_744_073_709_551_615
            ));
            numbers.push(format!("{sign}{:.3e}", x * 10_f64.powi(power)));
            numbers.push(format!("{sign}{}", 1e-4 + 9e-4 * x));
            numbers.push(format!("{sign}{:e}", x * 10_f64.powi(power)));
            numbers.push(format!("{sign}{x:.0$}", 15 + rolls.below(15)));
            // The middle between two floats, all its digits written: an odd number of 54 bits,
            // moved down as far as 38 digits go. And what is next to it, and a little more.
            let down = rolls.below(32);
            let odd = u128::from(rolls.next() >> 10 | 1 | 1 << 53);
            let middle = odd * 5_u128.pow(down as u32);
            for (n, more) in [
                (middle, ""),
                (middle, "000"),
                (middle, "0001"),
                (middle - 1, "9"),
                (middle + 1, ""),
            ] {
                // As it is, with a point before the last ones, and with a power in place of that.
                let digits = format!("{n:0>width$}", width = down + 1);
                let (whole, part) = digits.split_at(digits.len() - down);
                let point = if down == 0 && more.is_empty() {
                    ""
                } else {
                    "."
                };
                numbers.push(format!("{sign}{whole}{point}{part}{more}"));
                numbers.push(format!("{sign}{n}{more}e-{}", down + more.len()));
                let digits = format!("{n}");
                let power = digits.len() as i32 - 1 - down as i32;
                let (first, others) = digits.split_at(1);
                numbers.push(format!("{sign}{first}.{others}{more}e{power}"));
            }
        }
        are_nearest(&numbers);
    }
}

#[test]
fn numbers_of_any_length_are_read_as_before() {
    let digits = "9081726354".repeat(5);
    let mut texts = Vec::new();
    // Whole and behind a point, and with whatever may stand behind them, or may not.
    for whole in 0..24 {
        for part in 0..24 {
            for sign in ["", "-"] {
                for end in ["", "e3", "E-5", "e", "x", ".", "-", "0"] {
                    let mut number = format!("{sign}{}", &digits[..whole]);
                    if part > 0 {
                        number += &format!(".{}", &digits[part..2 * part]);
                    }
                    number += end;
                    texts.push(format!("[{number}]"));
                    texts.push(format!("{{\"a\":[1,{number} ,2],\"b\":{number}}}"));
                    texts.push(number);
                }
            }
        }
    }
    // Zeros in front, behind and nothing else.
    for many in 0..24 {
        let zeros = "0".repeat(many);
        for number in [
            format!("{zeros}1"),
            format!("1{zeros}"),
            format!("-1{zeros}"),
            format!("0.{zeros}"),
            format!("-0.{zeros}"),
            format!("0.{zeros}1"),
            format!("-0.{zeros}1"),
            format!("1{zeros}.5"),
            format!("1.{zeros}1"),
            format!("1.5{zeros}"),
            format!("1e{zeros}"),
            format!("1e{zeros}7"),
            format!("1e-{zeros}7"),
            format!("1{zeros}e-{many}"),
            format!("0.{zeros}1e{many}"),
        ] {
            texts.push(format!("[{number}, {number}]"));
        }
    }
    // As many zeros as a power says, more than the library reads powers to.
    let far = "0".repeat(700_000);
    texts.push(format!("0.{far}1e700001"));
    texts.push(format!("1{far}e-700000"));
    texts.push(format!("0.{far}1e700101"));
    texts.push(format!("1{far}e-700100"));
    texts.push(format!("[1{far}]"));
    let many = texts.len();
    let wrong = same(texts.into_iter().map(String::into_bytes).collect());
    assert!(wrong > many / 3 && wrong < many, "{wrong} of {many}");
}

/// What the reader of this thread keeps now.
fn kept<T>(of: impl FnOnce(&super::Reader) -> T) -> T {
    let reader = super::READER.take().expect("a reader");
    let told = of(&reader);
    super::READER.set(Some(reader));
    told
}

#[test]
fn a_reader_starts_afresh_after_any_text() {
    let is_clean = || {
        kept(|reader| {
            assert_eq!(reader.deep, 0);
            assert!(reader.own.is_empty());
            assert!(reader.open.len() <= super::KEPT_LEVELS);
            assert!(reader.own.capacity() <= super::KEPT_LEVELS);
            assert!(reader.spare.capacity() <= super::KEPT_BYTES);
            assert!(reader.ways.are_kept());
            for open in &reader.open {
                assert!(open.values.is_none() && open.like.is_none());
                assert!(open.like_list.is_none());
            }
        });
    };
    let texts = [
        "[1,{\"a\":[2,{\"b\":".to_string(),
        "[[{\"a\":1,\"a\":[{\"a\":2,\"a\":[3".to_string(),
        nested(5_000, "\"x\""),
        nested(5_000, "?"),
        "{\"a\":1,\"a\":[".repeat(300),
        format!("[\"{}\"]", "\\n".repeat(10_000)),
        format!("\"{}", "\\n".repeat(10_000)),
        format!("{{\"{}\":1}}", "k".repeat(5_000)),
        format!("[{{\"{0}\":1}},{{\"{0}\":1}}]", "k".repeat(65)),
        {
            let keys: Vec<String> = (0..600).map(|n| format!("{{\"k{n}\":[]}}")).collect();
            format!("[{}]", keys.join(","))
        },
    ];
    let small = "[{\"a\":1,\"b\":[2]},{\"a\":3,\"b\":[4]}]";
    let want = said(before(small.as_bytes()));
    assert_eq!(said(read(small)), want);
    is_clean();
    for text in &texts {
        drop(read(text));
        is_clean();
        assert_eq!(said(read(small)), want);
        is_clean();
    }
    // The second time the ways are there: no key is made.
    let ways = kept(|reader| reader.ways.keys(2).len());
    assert_eq!(ways, 2);
    let first = kept(|reader| reader.ways.keys(2)[0].as_ptr());
    drop(read(small));
    assert_eq!(kept(|reader| reader.ways.keys(2)[0].as_ptr()), first);
}

/// An object by itself asks for its shape when a script first names one of its fields: nobody pays
/// for a name that nobody reads. But the script that did so with one does so with the next. So
/// that comes with its shape, and the first alone had to ask.
#[test]
fn an_object_has_its_shape_once_a_script_has_asked_one_like_it() {
    alone(|| {
        let map = |text: &str| match read(text) {
            Ok(Value::Map(map)) => map,
            _ => panic!("no map: {text}"),
        };
        let unasked = |text: &str| map(text).borrow().is_unasked();
        let of = |n: usize| format!("{{\"n\": {n}, \"t\": \"a{n}\", \"of\": {{\"x\": {n}}}}}");
        assert!(unasked(&of(1)) && unasked(&of(2)), "nobody has read any");
        let third = map(&of(3));
        third.borrow_mut().read_by_name();
        let shape = third.borrow().shape();
        assert_ne!(shape, crate::shape::NONE);
        for n in 4..9 {
            let next = map(&of(n));
            let next = next.borrow();
            assert_eq!((next.is_unasked(), next.shape()), (false, shape), "{n}");
            assert_eq!(
                next.keys().map(|key| &**key).collect::<Vec<_>>(),
                ["n", "t", "of"]
            );
            // Nobody has asked what is in it.
            let Some(Value::Map(of)) = next.get("of") else {
                panic!("it's a map");
            };
            assert!(of.borrow().is_unasked());
        }
        // Other keys, or the same in another order, are other maps.
        assert!(unasked("{\"t\": \"a\", \"n\": 1, \"of\": {\"x\": 1}}"));
        assert!(unasked("{\"n\": 1, \"t\": \"a\"}"));
        // Where a key is too long for a shape nothing is remembered: each asks, and gets none.
        let long = format!("{{\"{}\": 1}}", "k".repeat(65));
        for _ in 0..3 {
            let next = map(&long);
            assert!(next.borrow().is_unasked());
            next.borrow_mut().read_by_name();
            assert_eq!(next.borrow().shape(), crate::shape::NONE);
        }
    });
}

#[test]
fn a_shape_that_a_script_makes_between_two_texts_is_found() {
    // Data makes none for a key this long, and a script does.
    let key = "k".repeat(65);
    let text = format!("[{{\"{key}\":1}},{{\"{key}\":2}},{{\"{key}\":3}}]");
    let by = |read: fn(&str) -> Result<Value, serde_json::Error>| {
        let (key, text) = (key.clone(), text.clone());
        alone(move || {
            let first = said(read(&text)).0;
            let mut map = Entries::new();
            map.add_field(&key, Value::Null);
            assert_ne!(map.shape(), crate::shape::NONE);
            (first, said(read(&text)).0)
        })
    };
    let was = by(|text| before(text.as_bytes()));
    assert_eq!(by(read), was);
    assert_ne!(was.0, was.1);
}

/// The end of a string is looked for sixteen bytes at a time, and one with escapes is put together
/// piece by piece. So each escape stands at each place of sixteen, with every number of characters
/// behind it and between it and the next.
#[test]
fn an_escape_is_read_wherever_it_stands() {
    let escapes = [
        "\\\"",
        "\\\\",
        "\\/",
        "\\b",
        "\\f",
        "\\n",
        "\\r",
        "\\t",
        "\\u0041",
        "\\u0000",
        "\\u00e9",
        "\\u5927",
        "\\ud83d\\ude00",
        // And some that are none.
        "\\x",
        "\\u12",
        "\\ud83d",
        "\\ude00",
        "\n",
    ];
    let plain = |many: usize| "abcdefghijklmnopqrstuvwxyz0123456789ABCDEF"[..many].to_string();
    let mut texts = Vec::new();
    for (n, escape) in escapes.iter().enumerate() {
        for before in 0..=34 {
            for behind in 0..=34 {
                let other = escapes[(n + before + behind) % 13];
                let (before, behind) = (plain(before), plain(behind));
                let one = format!("\"{before}{escape}{behind}");
                texts.push(format!("{one}\"").into_bytes());
                texts.push(format!("{one}{other}é\"").into_bytes());
                texts.push(format!("{{{one}\": 1, {one}\": 2}}").into_bytes());
                texts.push(one.into_bytes());
            }
        }
    }
    let wrong = same(texts);
    assert!(wrong > 35 * 35 * 13, "{wrong}");
}

/// The room of every map's row in a value, the outermost first.
fn rooms(v: &Value, out: &mut Vec<usize>) {
    match v {
        Value::List(l) => l.borrow().iter().for_each(|v| rooms(v, out)),
        Value::Map(m) => {
            out.push(m.borrow().row_room().unwrap_or(0));
            m.borrow().values().for_each(|v| rooms(v, out));
        }
        _ => {}
    }
}

#[test]
fn no_map_has_more_room_than_it_had() {
    let mut writes = Writes::new(41);
    let (mut all_were, mut all_are) = (0, 0);
    for _ in 0..few(4_000) {
        let text = writes.document();
        let (Ok(was), Ok(is)) = (before(text.as_bytes()), read(&text)) else {
            continue;
        };
        let (mut were, mut are) = (Vec::new(), Vec::new());
        rooms(&was, &mut were);
        rooms(&is, &mut are);
        assert_eq!(were.len(), are.len());
        for (was, is) in were.iter().zip(&are) {
            assert!(is <= was, "room for {is}, not {was}: {text}");
        }
        all_were += were.iter().sum::<usize>();
        all_are += are.iter().sum::<usize>();
    }
    assert!(all_are < all_were, "{all_are} of {all_were}");
}

/// A script that reads a list of objects often gives each of them another key. The maps have no
/// room for that the first time. Those of the next text do, and for as many as they got.
#[test]
fn a_text_leaves_room_for_the_keys_that_the_last_ones_maps_got() {
    let one = |n| format!(r#"{{"a":{n},"b":1,"c":2,"d":3,"e":4}}"#);
    let text = format!("[{},{},{}]", one(1), one(2), one(3));
    let got: [&'static [&'static str]; 8] = [
        &[],
        &[],
        &["f"],
        &["f"],
        &["f"],
        &["f", "g"],
        &["f", "g"],
        &["f", "g"],
    ];
    let all = alone(move || {
        got.map(|names| {
            let read = read(&text).expect("a list of objects");
            let mut has = Vec::new();
            rooms(&read, &mut has);
            if let Value::List(all) = &read {
                for one in all.borrow().iter() {
                    let Value::Map(one) = one else { continue };
                    let mut one = one.borrow_mut();
                    for name in names {
                        one.add_field(*name, Value::Null);
                    }
                }
            }
            has
        })
    });
    let rooms = [
        [8, 5, 5],
        [5, 5, 5],
        [5, 5, 5],
        // The first one's room is what the last one at its place had.
        [5, 6, 6],
        [6, 6, 6],
        [6, 6, 6],
        [6, 7, 7],
        [7, 7, 7],
    ];
    assert_eq!(all, rooms.map(Vec::from));
}
