// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Methods on strings, lists and maps. Argument 0 is always the receiver.

use super::order::{compare, floats};
use super::pieces;
use super::{alone, b};
use crate::diagnostics::{runtime, type_error, Diagnostic};
use crate::held::{Look, New};
use crate::interp::Interp;
use crate::shape::Entries;
use crate::syntax::span::Span;
use crate::value::{
    expect_func, expect_int, expect_key, expect_list, expect_map, expect_str, expect_text, Builtin,
    Effect, List, Text, Value,
};
use crate::vm::{Items, Made, Makes, Walk};

pub static STR: &[Builtin] = &[
    alone("string.len", 1, Some(1), s_len),
    alone("string.upper", 1, Some(1), s_upper),
    alone("string.lower", 1, Some(1), s_lower),
    alone("string.trim", 1, Some(1), s_trim),
    alone("string.trim_start", 1, Some(1), s_trim_start),
    alone("string.trim_end", 1, Some(1), s_trim_end),
    alone("string.split", 1, Some(2), s_split),
    alone("string.lines", 1, Some(1), s_lines),
    alone("string.chars", 1, Some(1), s_chars),
    alone("string.contains", 2, Some(2), s_contains),
    alone("string.starts_with", 2, Some(2), s_starts_with),
    alone("string.ends_with", 2, Some(2), s_ends_with),
    alone("string.replace", 3, Some(3), s_replace),
    alone("string.find", 2, Some(2), s_find),
    alone("string.slice", 2, Some(3), s_slice),
    alone("string.repeat", 2, Some(2), s_repeat),
    alone("string.pad_left", 2, Some(3), s_pad_left),
    alone("string.pad_right", 2, Some(3), s_pad_right),
    alone("string.reverse", 1, Some(1), s_reverse),
    alone("string.is_empty", 1, Some(1), s_is_empty),
    alone("string.to_int", 1, Some(1), s_to_int),
    alone("string.to_float", 1, Some(1), s_to_float),
    alone("string.count", 2, Some(2), s_count),
];

pub static LIST: &[Builtin] = &[
    alone("list.len", 1, Some(1), l_len),
    alone("list.is_empty", 1, Some(1), l_is_empty),
    alone("list.push", 2, None, l_push).changing(),
    alone("list.pop", 1, Some(1), l_pop).changing(),
    alone("list.insert", 3, Some(3), l_insert).changing(),
    alone("list.remove", 2, Some(2), l_remove).changing(),
    alone("list.first", 1, Some(1), l_first),
    alone("list.last", 1, Some(1), l_last),
    alone("list.get", 2, Some(3), l_get),
    alone("list.slice", 2, Some(3), l_slice),
    alone("list.contains", 2, Some(2), l_contains),
    alone("list.index_of", 2, Some(2), l_index_of),
    b("list.map", Effect::Pure, 2, Some(2), l_map).calling_back(),
    b("list.filter", Effect::Pure, 2, Some(2), l_filter).calling_back(),
    b("list.reduce", Effect::Pure, 3, Some(3), l_reduce).calling_back(),
    b("list.each", Effect::Pure, 2, Some(2), l_each).calling_back(),
    b("list.any", Effect::Pure, 2, Some(2), l_any).calling_back(),
    b("list.all", Effect::Pure, 2, Some(2), l_all).calling_back(),
    b("list.find", Effect::Pure, 2, Some(2), l_find).calling_back(),
    alone("list.sort", 1, Some(1), l_sort),
    b("list.sort_by", Effect::Pure, 2, Some(2), l_sort_by).calling_back(),
    alone("list.reverse", 1, Some(1), l_reverse),
    alone("list.join", 1, Some(2), l_join),
    alone("list.unique", 1, Some(1), l_unique),
    alone("list.flatten", 1, Some(1), l_flatten),
    alone("list.sum", 1, Some(1), l_sum),
    alone("list.min", 1, Some(1), l_min),
    alone("list.max", 1, Some(1), l_max),
    alone("list.zip", 2, Some(2), l_zip),
    alone("list.enumerate", 1, Some(1), l_enumerate),
    alone("list.chunks", 2, Some(2), l_chunks),
    alone("list.copy", 1, Some(1), l_copy),
    alone("list.repeat", 2, Some(2), l_repeat),
    alone("list.counts", 1, Some(1), l_counts),
    alone("list.count", 2, Some(2), l_count),
    alone("list.extend", 2, Some(2), l_extend).changing(),
];

pub static MAP: &[Builtin] = &[
    alone("map.len", 1, Some(1), m_len),
    alone("map.is_empty", 1, Some(1), m_is_empty),
    alone("map.keys", 1, Some(1), m_keys),
    alone("map.values", 1, Some(1), m_values),
    alone("map.entries", 1, Some(1), m_entries),
    alone("map.has", 2, Some(2), m_has),
    alone("map.get", 2, Some(3), m_get),
    alone("map.set", 3, Some(3), m_set).changing(),
    alone("map.remove", 2, Some(2), m_remove).changing(),
    alone("map.merge", 2, Some(2), m_merge),
    alone("map.copy", 1, Some(1), m_copy),
    alone("map.inc", 2, Some(3), m_inc).changing(),
];

/// The row of [`STR`] that holds the string method `name`.
pub(super) fn str_row(name: &str) -> Option<usize> {
    Some(match name {
        "len" => 0,
        "upper" => 1,
        "lower" => 2,
        "trim" => 3,
        "trim_start" => 4,
        "trim_end" => 5,
        "split" => 6,
        "lines" => 7,
        "chars" => 8,
        "contains" => 9,
        "starts_with" => 10,
        "ends_with" => 11,
        "replace" => 12,
        "find" => 13,
        "slice" => 14,
        "repeat" => 15,
        "pad_left" => 16,
        "pad_right" => 17,
        "reverse" => 18,
        "is_empty" => 19,
        "to_int" => 20,
        "to_float" => 21,
        "count" => 22,
        _ => return None,
    })
}

/// The row of [`LIST`] that holds `push`.
pub(super) const PUSH_ROW: u32 = 2;

/// The row of [`LIST`] that holds the list method `name`.
pub(super) fn list_row(name: &str) -> Option<usize> {
    Some(match name {
        "len" => 0,
        "is_empty" => 1,
        "push" => PUSH_ROW as usize,
        "pop" => 3,
        "insert" => 4,
        "remove" => 5,
        "first" => 6,
        "last" => 7,
        "get" => 8,
        "slice" => 9,
        "contains" => 10,
        "index_of" => 11,
        "map" => 12,
        "filter" => 13,
        "reduce" => 14,
        "each" => 15,
        "any" => 16,
        "all" => 17,
        "find" => 18,
        "sort" => 19,
        "sort_by" => 20,
        "reverse" => 21,
        "join" => 22,
        "unique" => 23,
        "flatten" => 24,
        "sum" => 25,
        "min" => 26,
        "max" => 27,
        "zip" => 28,
        "enumerate" => 29,
        "chunks" => 30,
        "copy" => 31,
        "repeat" => 32,
        "counts" => 33,
        "count" => 34,
        "extend" => 35,
        _ => return None,
    })
}

/// The row of [`MAP`] that holds the map method `name`.
pub(super) fn map_row(name: &str) -> Option<usize> {
    Some(match name {
        "len" => 0,
        "is_empty" => 1,
        "keys" => 2,
        "values" => 3,
        "entries" => 4,
        "has" => 5,
        "get" => 6,
        "set" => 7,
        "remove" => 8,
        "merge" => 9,
        "copy" => 10,
        "inc" => 11,
        _ => return None,
    })
}

// ----- strings -----------------------------------------------------------------

fn s_len(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let text = expect_text(a, 0, "len", s)?;
    Ok(Value::Int(Text::characters(text) as i64))
}
fn s_upper(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    Ok(pieces::upper(expect_text(a, 0, "upper", s)?))
}
fn s_lower(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    Ok(pieces::lower(expect_text(a, 0, "lower", s)?))
}
fn s_trim(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let text = expect_text(a, 0, "trim", s)?;
    Ok(pieces::within(text, text.trim()))
}
fn s_trim_start(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let text = expect_text(a, 0, "trim_start", s)?;
    Ok(pieces::within(text, text.trim_start()))
}
fn s_trim_end(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let text = expect_text(a, 0, "trim_end", s)?;
    Ok(pieces::within(text, text.trim_end()))
}
fn s_split(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let text = expect_text(a, 0, "split", s)?;
    if a.len() < 2 {
        let words = text.split_whitespace();
        return Ok(Value::list(
            words.map(|word| pieces::within(text, word)).collect(),
        ));
    }
    let sep = expect_str(a, 1, "split", s)?;
    match sep.is_empty() {
        true => each_char(text, "split", s),
        false => pieces::split(text, sep, s),
    }
}
fn s_lines(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    pieces::lines(expect_text(a, 0, "lines", s)?, "lines", s)
}
fn s_chars(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    each_char(expect_text(a, 0, "chars", s)?, "chars", s)
}

/// A list of the text's characters.
fn each_char(text: &Text, name: &str, s: Span) -> Result<Value, Diagnostic> {
    crate::value::check_list(Text::characters(text), name, s)?;
    Ok(Value::list(crate::value::char_strs(text)))
}
fn s_contains(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let text = expect_str(a, 0, "contains", s)?.as_bytes();
    let needle = expect_str(a, 1, "contains", s)?.as_bytes();
    Ok(Value::bool(
        needle.is_empty() || pieces::first(text, needle).is_some(),
    ))
}
fn s_starts_with(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    Ok(Value::bool(
        expect_str(a, 0, "starts_with", s)?.starts_with(expect_str(a, 1, "starts_with", s)?),
    ))
}
fn s_ends_with(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    Ok(Value::bool(
        expect_str(a, 0, "ends_with", s)?.ends_with(expect_str(a, 1, "ends_with", s)?),
    ))
}
fn s_replace(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let text = expect_text(a, 0, "replace", s)?;
    let what = expect_str(a, 1, "replace", s)?;
    let with = expect_text(a, 2, "replace", s)?;
    if what.is_empty() {
        let places = Text::characters(text) as u128 + 1;
        let whole = text.len() as u128 + places * with.len() as u128;
        crate::value::check_room(whole, "replace", s)?;
        return Ok(Value::str(text.replace(what, with)));
    }
    pieces::replace(text, what, with, s)
}
fn s_find(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let text = expect_text(a, 0, "find", s)?;
    let needle = expect_str(a, 1, "find", s)?;
    if needle.is_empty() {
        return Ok(Value::Int(0));
    }
    Ok(match pieces::first(text.as_bytes(), needle.as_bytes()) {
        Some(byte) if Text::is_known_one_byte(text) => Value::Int(byte as i64),
        Some(byte) => Value::Int(text[..byte].chars().count() as i64),
        None => Value::Int(-1),
    })
}
/// `s.slice(start[, end])`, by characters. The whole text is the string
/// itself, shared; one character is [`crate::value::char_str`]'s; a text
/// of one-byte characters is cut where its bytes lie, and is read for that
/// at its first slice alone ([`Text::is_one_byte`]); any other says where a
/// character begins ([`Text::byte_of`]). No list of the characters is made.
fn s_slice(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    // The everyday one: two numbers, and a text that's known to be one byte a character.
    if let [Value::Str(text), Value::Int(start), Value::Int(end)] = a {
        if Text::is_known_one_byte(text) {
            let (start, end) = (within(*start, text.len()), within(*end, text.len()));
            return Ok(match end.saturating_sub(start) {
                n if n == text.len() => a[0].clone(),
                1 => crate::value::char_str(char::from(text.as_bytes()[start])),
                n => Value::Str(Text::part(text, start, start + n)),
            });
        }
    }
    let text = expect_text(a, 0, "slice", s)?;
    let count = Text::characters(text);
    let (start, end) = slice_bounds(a, count, "slice", s)?;
    if start == 0 && end == count {
        return Ok(a[0].clone());
    }
    // Where the characters `start` and `end` begin, in bytes. Neither is past
    // the text's end.
    let from = Text::byte_of(text, start).unwrap_or(text.len());
    let to = Text::byte_of(text, end).unwrap_or(text.len());
    let mut chars = text[from..to].chars();
    Ok(match (chars.next(), chars.next()) {
        (Some(one), None) => crate::value::char_str(one),
        _ => Value::Str(Text::part(text, from, to)),
    })
}
fn s_repeat(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let n = expect_int(a, 1, "repeat", s)?;
    if n < 0 {
        return Err(runtime("repeat: count cannot be negative").at(s));
    }
    let text = expect_str(a, 0, "repeat", s)?;
    crate::value::check_alloc(text.len() as u128 * n as u128, "repeat", s)?;
    Ok(Value::str(text.repeat(n as usize)))
}
fn pad(a: &[Value], name: &str, s: Span, left: bool) -> Result<Value, Diagnostic> {
    let text = expect_text(a, 0, name, s)?;
    let width = expect_int(a, 1, name, s)?.max(0) as usize;
    crate::value::check_alloc(width as u128 * 4, name, s)?;
    let fill = match a.get(2) {
        Some(_) => expect_str(a, 2, name, s)?.chars().next().unwrap_or(' '),
        None => ' ',
    };
    let n = Text::characters(text);
    if n >= width {
        return Ok(a[0].clone());
    }
    Ok(crate::value::build_str(|out| {
        if !left {
            out.push_str(text);
        }
        out.extend(std::iter::repeat_n(fill, width - n));
        if left {
            out.push_str(text);
        }
    }))
}
fn s_pad_left(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    pad(a, "pad_left", s, true)
}
fn s_pad_right(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    pad(a, "pad_right", s, false)
}
fn s_reverse(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let text = expect_str(a, 0, "reverse", s)?;
    Ok(crate::value::build_str(|out| {
        out.extend(text.chars().rev())
    }))
}
fn s_is_empty(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    Ok(Value::bool(expect_str(a, 0, "is_empty", s)?.is_empty()))
}
fn s_to_int(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    super::core::to_int(&a[..1], s)
}
fn s_to_float(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    super::core::to_float(&a[..1], s)
}
/// Non-overlapping count of `sub` in the receiver. An empty `sub` is 0:
/// the alternative, as Python has it, is `len(s) + 1`, which is rarely
/// what a count asks for and invites a loop that never finishes.
fn s_count(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let text = expect_str(a, 0, "count", s)?;
    let sub = expect_str(a, 1, "count", s)?;
    Ok(Value::Int(if sub.is_empty() {
        0
    } else {
        pieces::count(text, sub) as i64
    }))
}

/// `(start, end)` for `.slice(start[, end])` with negative indexes counting
/// from the end, clamped into range.
///
/// Part of each of its two callers, as it was while both were small:
/// left to the compiler it became a function of its own when the
/// string's slice grew, and a list's slice paid a call for it (counted,
/// `fannkuch`, which copies a list a permutation: 1.002 times its
/// instructions).
#[inline(always)]
fn slice_bounds(
    a: &[Value],
    len: usize,
    name: &str,
    s: Span,
) -> Result<(usize, usize), Diagnostic> {
    let start = within(expect_int(a, 1, name, s)?, len);
    let end = match a.get(2) {
        Some(Value::Null) | None => len,
        Some(_) => within(expect_int(a, 2, name, s)?, len),
    };
    Ok((start, end.max(start)))
}

/// The place `i` in what has `len` of something, counted from its end where that's below zero. What
/// lies outside is the end it's nearer to.
#[inline(always)]
fn within(i: i64, len: usize) -> usize {
    let len = len as i64;
    let i = if i < 0 { len + i } else { i };
    i.clamp(0, len) as usize
}

// ----- lists -------------------------------------------------------------------

fn l_len(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    Ok(Value::Int(expect_list(a, 0, "len", s)?.len() as i64))
}
fn l_is_empty(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    Ok(Value::bool(expect_list(a, 0, "is_empty", s)?.is_empty()))
}
fn l_push(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let list = expect_list(a, 0, "push", s)?;
    for item in &a[1..] {
        if let Err(item) = list.push_item(item.copy()) {
            list.borrow_mut().push(item);
        }
    }
    Ok(a[0].clone())
}
fn l_pop(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let list = expect_list(a, 0, "pop", s)?;
    let v = match list.pop_item() {
        Ok(v) => v,
        Err(_) => list.borrow_mut().pop(),
    };
    Ok(v.unwrap_or(Value::Null))
}
fn l_insert(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let list = expect_list(a, 0, "insert", s)?;
    let i = expect_int(a, 1, "insert", s)?;
    let len = list.len();
    let pos = if i == len as i64 {
        len
    } else {
        crate::interp::normalize_index(i, len).ok_or_else(|| {
            runtime(format!(
                "insert: index {i} is out of range for a list of {len}"
            ))
            .at(s)
        })?
    };
    if !list.insert_item(pos, &a[2]) {
        list.borrow_mut().insert(pos, a[2].clone());
    }
    Ok(a[0].clone())
}
fn l_remove(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let list = expect_list(a, 0, "remove", s)?;
    let i = expect_int(a, 1, "remove", s)?;
    let len = list.len();
    let pos = crate::interp::normalize_index(i, len).ok_or_else(|| {
        runtime(format!(
            "remove: index {i} is out of range for a list of {len}"
        ))
        .at(s)
    })?;
    Ok(match list.remove_item(pos) {
        Some(v) => v,
        None => list.borrow_mut().remove(pos),
    })
}
fn l_first(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let list = expect_list(a, 0, "first", s)?;
    Ok(list.item(0).unwrap_or(Value::Null))
}
fn l_last(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let list = expect_list(a, 0, "last", s)?;
    let at = list.len().checked_sub(1);
    Ok(at.and_then(|at| list.item(at)).unwrap_or(Value::Null))
}
fn l_get(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let list = expect_list(a, 0, "get", s)?;
    let i = expect_int(a, 1, "get", s)?;
    Ok(crate::interp::normalize_index(i, list.len())
        .and_then(|p| list.item(p))
        .unwrap_or_else(|| a.get(2).cloned().unwrap_or(Value::Null)))
}
fn l_slice(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let list = expect_list(a, 0, "slice", s)?;
    let (start, end) = slice_bounds(a, list.len(), "slice", s)?;
    Ok(Value::List(list.part(start..end)))
}
/// Whether an item is the one that is asked for, by cig's own equality (ints and floats compare
/// numerically). Two ints are held against each other where they're matched, with no call an item.
#[inline(always)]
fn is_it(item: &Value, wanted: &Value) -> bool {
    match (item, wanted) {
        (Value::Int(x), Value::Int(y)) => x == y,
        _ => item.equals(wanted),
    }
}
/// The first place at which `list` has an item that equals `wanted`. (Folded in where it's called:
/// most lists that are asked for an item have a handful.)
#[inline(always)]
fn first_place_of(list: &List, wanted: &Value) -> Option<usize> {
    match list.plain() {
        Some(all) => all.iter().position(|item| is_it(item, wanted)),
        None => list.place_of_a_number(wanted),
    }
}
/// All the places at which it has one. `each` hears of one after the other for as long as it wants
/// more.
fn places_of(list: &List, wanted: &Value, mut each: impl FnMut(usize) -> bool) {
    #[inline(always)]
    fn go<T: Copy>(all: &[T], is: impl Fn(T) -> bool, mut each: impl FnMut(usize) -> bool) {
        let mut from = 0;
        while let Some(n) = all[from..].iter().position(|item| is(*item)) {
            if !each(from + n) {
                return;
            }
            from += n + 1;
        }
    }
    match (list.look(), wanted) {
        (Look::Ints(all), Value::Int(n)) => go(&all, |item| item == *n, each),
        (Look::Ints(all), Value::Float(x)) => go(&all, |item| item as f64 == x.get(), each),
        (Look::Floats(all), Value::Float(x)) => go(&all, |item| item == x.get(), each),
        (Look::Floats(all), Value::Int(n)) => go(&all, |item| item == *n as f64, each),
        (Look::Bools(all), Value::Bool(is)) => go(&all, |item| (item != 0) == is.get(), each),
        (Look::Values(all), _) => {
            let mut from = 0;
            while let Some(n) = all[from..].iter().position(|item| is_it(item, wanted)) {
                if !each(from + n) {
                    return;
                }
                from += n + 1;
            }
        }
        // A number equals no bool, no text and no list.
        _ => {}
    }
}
fn l_contains(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let list = expect_list(a, 0, "contains", s)?;
    Ok(Value::bool(first_place_of(list, &a[1]).is_some()))
}
fn l_index_of(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let list = expect_list(a, 0, "index_of", s)?;
    let at = first_place_of(list, &a[1]);
    Ok(Value::Int(at.map_or(-1, |at| at as i64)))
}
/// `f` called for one item of the list after another, and `makes` what becomes of it.
///
/// The function may write to the list. It sees that, and the walk doesn't: it goes over the
/// items as they were when it began. So it goes over a copy.
fn walk(
    i: &mut Interp,
    a: &[Value],
    name: &str,
    s: Span,
    makes: impl FnOnce(usize) -> Makes,
) -> Result<Makes, Diagnostic> {
    let list = expect_list(a, 0, name, s)?;
    let f = expect_func(a, 1, name, s)?;
    let makes = makes(list.len());
    i.walk(&f, Walk::new(Items::of(list), makes), s)
}
/// The list that `makes` has put together.
#[inline(always)]
fn list_of(makes: Makes) -> Value {
    match makes {
        Makes::All(list) | Makes::Those(list) => Value::List(list.into()),
        _ => Value::Null,
    }
}
/// The item that `makes` stopped at.
fn found(makes: Makes) -> Option<Value> {
    match makes {
        Makes::First(_, found) => found,
        _ => None,
    }
}
fn l_map(i: &mut Interp, a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    walk(i, a, "map", s, Makes::all).map(list_of)
}
fn l_filter(i: &mut Interp, a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    // Those of a list of values are a list of values.
    let made = match a.first() {
        Some(Value::List(list)) if !list.has_numbers() => Made::Values(New::with_room(0)),
        _ => Made::Empty(0),
    };
    walk(i, a, "filter", s, |_| Makes::Those(made)).map(list_of)
}
fn l_reduce(i: &mut Interp, a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    match walk(i, a, "reduce", s, |_| Makes::One(a[2].clone()))? {
        Makes::One(v) => Ok(v),
        _ => Ok(Value::Null),
    }
}
fn l_each(i: &mut Interp, a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    walk(i, a, "each", s, |_| Makes::Nothing).map(|_| Value::Null)
}
fn l_any(i: &mut Interp, a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let any = walk(i, a, "any", s, |_| Makes::First(true, None)).map(found)?;
    Ok(Value::bool(any.is_some()))
}
fn l_all(i: &mut Interp, a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let other = walk(i, a, "all", s, |_| Makes::First(false, None)).map(found)?;
    Ok(Value::bool(other.is_none()))
}
fn l_find(i: &mut Interp, a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let found = walk(i, a, "find", s, |_| Makes::First(true, None)).map(found)?;
    Ok(found.unwrap_or(Value::Null))
}

fn l_sort(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let list = expect_list(a, 0, "sort", s)?;
    let numbers = list.changed(
        <[i64]>::sort_unstable,
        super::sorting::sorts_floats,
        <[u8]>::sort_unstable,
    );
    Ok(match numbers {
        Some(sorted) => Value::List(sorted),
        None => Value::list_like(list, super::sorting::sorted(&list.items())),
    })
}
fn l_sort_by(i: &mut Interp, a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let list = expect_list(a, 0, "sort_by", s)?;
    let items = list.copied();
    let f = expect_func(a, 1, "sort_by", s)?;
    let keys = Makes::Keys(Vec::with_capacity(items.len()));
    match i.walk(&f, Walk::new(Items::Kept(items.iter()), keys), s)? {
        Makes::Keys(keys) => Ok(Value::list_like(
            list,
            super::sorting::sorted_by(keys, items),
        )),
        _ => Ok(Value::list_like(list, items)),
    }
}
fn l_reverse(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let list = expect_list(a, 0, "reverse", s)?;
    let numbers = list.changed(<[i64]>::reverse, <[f64]>::reverse, <[u8]>::reverse);
    Ok(match numbers {
        Some(reversed) => Value::List(reversed),
        None => {
            let mut items = list.copied();
            items.reverse();
            Value::list_like(list, items)
        }
    })
}
fn l_join(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let list = expect_list(a, 0, "join", s)?;
    let nothing;
    let sep = match a.get(1) {
        Some(_) => expect_text(a, 1, "join", s)?,
        None => {
            nothing = Text::new("");
            &nothing
        }
    };
    if let Look::Ints(all) = list.look() {
        // (They say how long they are.)
        let parts = all.iter().map(|n| Some(cig_native::text::Part::Int(*n)));
        if let Some(text) = Text::with_between(parts, sep) {
            return Ok(Value::Str(text));
        }
    }
    pieces::joined(&list.items(), sep).ok_or_else(|| crate::value::too_long(s))
}
fn l_unique(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let list = expect_list(a, 0, "unique", s)?;
    Ok(Value::list_like(list, super::unique::unique(list.copied())))
}
fn l_flatten(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let items = expect_list(a, 0, "flatten", s)?.copied();
    let many = items.iter().map(|item| match item {
        Value::List(inner) => inner.len(),
        _ => 1,
    });
    let many = many.fold(0, usize::saturating_add);
    crate::value::check_list(many, "flatten", s)?;
    let mut out = Vec::with_capacity(many);
    for item in items {
        match item {
            Value::List(inner) => out.extend(inner.items().iter().cloned()),
            other => out.push(other),
        }
    }
    Ok(Value::list_of_values(out.into_iter()))
}
fn l_sum(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let items = expect_list(a, 0, "sum", s)?;
    let too_large = || runtime("sum: integer overflow").at(s);
    match items.look() {
        // (Nothing at all is the whole number 0.)
        Look::Floats(all) if !all.is_empty() => {
            return Ok(Value::float(all.iter().fold(0.0, |sum, x| sum + x)));
        }
        Look::Ints(all) => {
            let sum = all.iter().try_fold(0i64, |sum, n| sum.checked_add(*n));
            return sum.map(Value::Int).ok_or_else(too_large);
        }
        _ => {}
    }
    let mut int_sum: i64 = 0;
    let mut float_sum = 0.0;
    let mut any_float = false;
    for v in items.items().iter() {
        match v {
            Value::Int(i) => int_sum = int_sum.checked_add(*i).ok_or_else(too_large)?,
            Value::Float(f) => {
                any_float = true;
                float_sum += f.get();
            }
            other => return Err(type_error(format!("sum: cannot add {}", other.type_name())).at(s)),
        }
    }
    Ok(if any_float {
        Value::float(float_sum + int_sum as f64)
    } else {
        Value::Int(int_sum)
    })
}
fn l_min(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let items = expect_list(a, 0, "min", s)?;
    match items.look() {
        Look::Ints(all) if !all.is_empty() => {
            return Ok(all.iter().min().map_or(Value::Null, |n| Value::Int(*n)));
        }
        Look::Floats(all) if !all.is_empty() => {
            let least = all.iter().min_by(|x, y| floats(**x, **y));
            return Ok(least.map_or(Value::Null, |x| Value::float(*x)));
        }
        _ => {}
    }
    let items = items.items();
    Ok(items
        .iter()
        .min_by(|x, y| compare(x, y))
        .cloned()
        .unwrap_or(Value::Null))
}
fn l_max(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let items = expect_list(a, 0, "max", s)?;
    match items.look() {
        Look::Ints(all) if !all.is_empty() => {
            return Ok(all.iter().max().map_or(Value::Null, |n| Value::Int(*n)));
        }
        Look::Floats(all) if !all.is_empty() => {
            let most = all.iter().max_by(|x, y| floats(**x, **y));
            return Ok(most.map_or(Value::Null, |x| Value::float(*x)));
        }
        _ => {}
    }
    let items = items.items();
    Ok(items
        .iter()
        .max_by(|x, y| compare(x, y))
        .cloned()
        .unwrap_or(Value::Null))
}
fn l_zip(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let x = expect_list(a, 0, "zip", s)?;
    let y = expect_list(a, 1, "zip", s)?;
    let (x, y) = (x.items(), y.items());
    let pairs = x.iter().zip(y.iter());
    Ok(Value::list_of_values(pairs.map(|(p, q)| {
        Value::list_of_values([p, q].into_iter().map(|v| v.copy()))
    })))
}
fn l_enumerate(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let x = expect_list(a, 0, "enumerate", s)?;
    let x = x.items();
    Ok(Value::list_of_values(x.iter().enumerate().map(|(i, v)| {
        Value::list_of_values([Value::Int(i as i64), v.copy()].into_iter())
    })))
}
fn l_chunks(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let x = expect_list(a, 0, "chunks", s)?;
    let n = expect_int(a, 1, "chunks", s)?;
    if n <= 0 {
        return Err(runtime("chunks: size must be positive").at(s));
    }
    let x = x.items();
    Ok(Value::list_of_values(x.chunks(n as usize).map(|c| {
        Value::list_of_values(c.iter().map(|v| v.copy()))
    })))
}
fn l_copy(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let list = expect_list(a, 0, "copy", s)?;
    Ok(Value::List(list.part(0..list.len())))
}
/// A new list of `n` copies of the receiver end to end, as the string's
/// `repeat` does to its characters. A negative `n` is the error a
/// string's `repeat` gives; the value ceiling (E514) stops a request
/// that would need too much memory before anything is built.
fn l_repeat(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let n = expect_int(a, 1, "repeat", s)?;
    if n < 0 {
        return Err(runtime("repeat: count cannot be negative").at(s));
    }
    let list = expect_list(a, 0, "repeat", s)?;
    // Nothing to copy, or no copies asked for: an empty list at once,
    // however large the count (a loop of `n` turns over no elements
    // would otherwise run outside the step budget).
    if n == 0 || list.is_empty() {
        return Ok(Value::list(Vec::new()));
    }
    let n = n as u128;
    let len = list.len() as u128;
    crate::value::check_values(len.saturating_mul(n), "repeat", s)?;
    // `.saturating_mul` might have clamped: the ceiling check already
    // refused anything that big, but a pedantic cast here keeps the
    // allocation itself from overflowing `usize` on a 32-bit build.
    let total = (len * n) as usize;
    let numbers = match list.has_numbers() {
        true => list.rounds(total),
        false => None,
    };
    if let Some(numbers) = numbers {
        return Ok(Value::List(numbers));
    }
    Ok(Value::list_of_values_with(total, |to| {
        crate::value::rounds(&list.items(), total, to);
    }))
}
/// A map from each value in the receiver to how many times it appears,
/// in first-seen order (cig's maps keep insertion order). A list
/// element that cannot be a map key is the same type error map keys
/// give elsewhere (`map keys must be strings, got X`).
fn l_counts(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let list = expect_list(a, 0, "counts", s)?;
    let items = list.items();
    // A map made of data: it has no shape, and a key that is a string
    // of the list is that string, shared.
    let mut out = Entries::unshaped(0);
    for item in items.iter() {
        let key = crate::interp::map_key(item.clone(), s)?;
        match out.get_mut(&key) {
            // A tally cannot pass the number of elements a list holds.
            Some(Value::Int(n)) => *n += 1,
            _ => {
                out.insert(key, Value::Int(1));
            }
        }
    }
    if out.is_empty() {
        // Of an empty list: the new map a script's `{}` is.
        out.clear();
    }
    Ok(Value::record(out))
}
/// How many elements equal `x`, by cig's own equality (ints and floats
/// compare numerically, as `list.contains` does).
fn l_count(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let mut many = 0;
    places_of(expect_list(a, 0, "count", s)?, &a[1], |_| {
        many += 1;
        true
    });
    Ok(Value::Int(many))
}
/// Append every element of `ys` to the receiver in place, sized once.
/// `xs.extend(xs)` works: the elements to append are snapshotted first,
/// so the loop that places them does not see what it is appending. The
/// receiver is returned.
fn l_extend(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let xs = expect_list(a, 0, "extend", s)?;
    let ys = expect_list(a, 1, "extend", s)?;
    // The to-append side has to be read first to work with
    // `xs.extend(xs)`: a `borrow_mut` on `xs` below would refuse the
    // second borrow, and a `borrow()` on `ys` after it would refuse the
    // other way round.
    let many = xs.len() as u128 + ys.len() as u128;
    crate::value::check_values(many, "extend", s)?;
    if !xs.takes(ys) {
        let mut appended = ys.copied();
        xs.borrow_mut().take_from(&mut appended, 0);
    }
    Ok(a[0].clone())
}

// ----- maps ----------------------------------------------------------------------

fn m_len(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    Ok(Value::Int(expect_map(a, 0, "len", s)?.borrow().len() as i64))
}
fn m_is_empty(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    Ok(Value::bool(
        expect_map(a, 0, "is_empty", s)?.borrow().is_empty(),
    ))
}
fn m_keys(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    Ok(Value::list_of(
        expect_map(a, 0, "keys", s)?
            .borrow()
            .keys()
            .map(|k| Value::Str(k.clone())),
    ))
}
fn m_values(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    Ok(Value::list_of_values(
        expect_map(a, 0, "values", s)?
            .borrow()
            .values()
            .map(|v| v.copy()),
    ))
}
fn m_entries(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let m = expect_map(a, 0, "entries", s)?.borrow();
    Ok(Value::list_of_values(m.iter().map(|(k, v)| {
        Value::list_of_values([Value::Str(k.clone()), v.copy()].into_iter())
    })))
}
fn m_has(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let m = expect_map(a, 0, "has", s)?;
    let k = expect_str(a, 1, "has", s)?;
    let has = m.borrow().contains_key(k);
    Ok(Value::bool(has))
}
fn m_get(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let m = expect_map(a, 0, "get", s)?;
    let k = expect_str(a, 1, "get", s)?;
    let found = m.borrow().get(k).cloned();
    Ok(found.unwrap_or_else(|| a.get(2).cloned().unwrap_or(Value::Null)))
}
fn m_set(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let m = expect_map(a, 0, "set", s)?;
    let k = expect_key(a, 1, "set", s)?;
    m.borrow_mut().set(k, a[2].clone());
    Ok(a[0].clone())
}
fn m_remove(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let m = expect_map(a, 0, "remove", s)?;
    let k = expect_str(a, 1, "remove", s)?;
    let v = m.borrow_mut().shift_remove(k);
    Ok(v.unwrap_or(Value::Null))
}
fn m_merge(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let x = expect_map(a, 0, "merge", s)?;
    let y = expect_map(a, 1, "merge", s)?;
    let mut out = x.borrow().copied();
    out.takes_in(&y.borrow());
    Ok(Value::record(out))
}
fn m_copy(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    Ok(Value::record(
        expect_map(a, 0, "copy", s)?.borrow().copied(),
    ))
}
/// `m.inc(key)` adds 1, `m.inc(key, by)` adds `by`, to the entry at
/// `key`. A missing entry is created at 0 first, so one lookup covers
/// `has`, the read and the write. The new value is returned. An
/// existing entry that is not a number is the type error map arithmetic
/// gives elsewhere.
fn m_inc(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let map = expect_map(a, 0, "inc", s)?;
    let key = expect_key(a, 1, "inc", s)?;
    // By default, 1. `by` may be an int or a float.
    enum By {
        Int(i64),
        Float(f64),
    }
    let by = match a.get(2) {
        None => By::Int(1),
        Some(Value::Int(n)) => By::Int(*n),
        Some(Value::Float(f)) => By::Float(f.get()),
        Some(other) => {
            return Err(type_error(format!(
                "inc: argument 3 must be a number, got {} ({})",
                other.type_name(),
                other.brief(40)
            ))
            .code("E402")
            .at(s));
        }
    };
    // One lookup: the entry is found (or made, at the end, where a new
    // key goes) and then read and written by its index.
    let mut inner = map.borrow_mut();
    let idx = match inner.get_index_of(key) {
        Some(idx) => idx,
        None => inner.insert_full(key.clone(), Value::Int(0)).0,
    };
    let slot = inner.value_at_mut(idx).expect("just-inserted entry");
    let new = match (&slot, &by) {
        (Value::Int(n), By::Int(d)) => Value::Int(
            n.checked_add(*d)
                .ok_or_else(|| runtime("inc: integer overflow").code("E503").at(s))?,
        ),
        (Value::Int(n), By::Float(d)) => Value::float(*n as f64 + d),
        (Value::Float(n), By::Int(d)) => Value::float(n.get() + *d as f64),
        (Value::Float(n), By::Float(d)) => Value::float(n.get() + d),
        (other, _) => {
            // It may hold the map itself, and showing it reads that.
            let other = Value::clone(other);
            drop(inner);
            return Err(type_error(format!(
                "inc: the entry at {} is {}, not a number ({})",
                Value::str(key).brief(40),
                other.type_name(),
                other.brief(40)
            ))
            .code("E402")
            .at(s));
        }
    };
    *slot = new.clone();
    Ok(new)
}
