// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! CSV (RFC 4180 quoting). Rows are lists of strings, or maps when a header
//! row is used.

use super::{alone, b};
use crate::burn::{Decision, Op};
use crate::diagnostics::{runtime, type_error, Diagnostic};
use crate::interp::Interp;
use crate::shape::{Entries, Key};
use crate::syntax::span::Span;
use crate::value::{expect_list, expect_str, opt_map, Builtin, Effect, Value};
use std::path::PathBuf;

pub static TABLE: &[Builtin] = &[
    alone("csv.parse", 1, Some(2), parse),
    alone("csv.stringify", 1, Some(2), stringify),
    b("csv.read", Effect::Read, 1, Some(2), read),
    b("csv.write", Effect::Write, 2, Some(3), write),
];

struct Opts {
    header: bool,
    sep: char,
}

fn opts(a: &[Value], i: usize, name: &str, s: Span) -> Result<Opts, Diagnostic> {
    let mut o = Opts {
        header: false,
        sep: ',',
    };
    if let Some(m) = opt_map(a, i, name, s)? {
        for (k, v) in m.borrow().iter() {
            match (&**k, v) {
                ("header", v) => o.header = v.truthy(),
                ("sep", Value::Str(sep)) => {
                    o.sep = sep
                        .chars()
                        .next()
                        .ok_or_else(|| runtime(format!("{name}: `sep` is empty")).at(s))?
                }
                (other, _) => {
                    return Err(runtime(format!("{name}: unknown option `{other}`"))
                        .at(s)
                        .with_hint("use header (bool) or sep (string)"))
                }
            }
        }
    }
    Ok(o)
}

pub(crate) fn parse_rows(text: &str, sep: char) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut chars = text.chars().peekable();
    let mut in_quotes = false;
    let mut any = false;
    while let Some(c) = chars.next() {
        any = true;
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(c);
            }
            continue;
        }
        match c {
            '"' => in_quotes = true,
            '\r' => {}
            '\n' => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            c if c == sep => row.push(std::mem::take(&mut field)),
            c => field.push(c),
        }
    }
    if any && (!field.is_empty() || !row.is_empty()) {
        row.push(field);
        rows.push(row);
    }
    rows
}

pub(crate) fn rows_to_value(rows: Vec<Vec<String>>, header: bool) -> Value {
    if !header {
        return Value::list(
            rows.into_iter()
                .map(|r| Value::list(r.into_iter().map(Value::str).collect()))
                .collect(),
        );
    }
    let mut it = rows.into_iter();
    let Some(head) = it.next() else {
        return Value::list(vec![]);
    };
    // The header's names are made into keys once, and every row shares
    // them. A name the header has twice is one key, at the place of its
    // first column and with the value of its last, as putting each
    // column in turn leaves it: `column[place]` is that last column.
    let mut keys = Entries::unshaped(head.len());
    let mut column = Vec::with_capacity(head.len());
    for (i, name) in head.iter().enumerate() {
        match keys.insert_full(Key::from(name.as_str()), Value::Null) {
            (_, None) => column.push(i),
            (place, Some(_)) => {
                if let Some(last) = column.get_mut(place) {
                    *last = i;
                }
            }
        }
    }
    // The rows are records of one shape.
    keys.read_by_name();
    Value::list(
        it.map(|r| {
            Value::record(keys.like(|place| {
                let field = column.get(place).and_then(|i| r.get(*i));
                field.map(Value::str).unwrap_or(Value::Null)
            }))
        })
        .collect(),
    )
}

/// What `out` has from `from` on is a field: it goes into quotes if it has one itself, what
/// parts two fields, or the end of a line.
fn quote(out: &mut String, from: usize, sep: char) {
    let field = out.get(from..).unwrap_or_default();
    let is_odd = |c: char| matches!(c, '"' | '\n' | '\r') || c == sep;
    let is_plain = match sep.is_ascii() {
        true => !field.bytes().any(|b| is_odd(char::from(b))),
        false => !field.contains(is_odd),
    };
    if !is_plain {
        let field = format!("\"{}\"", field.replace('"', "\"\""));
        out.truncate(from);
        out.push_str(&field);
    }
}

pub(crate) fn rows_to_text(
    rows: &Value,
    sep: char,
    header: bool,
    s: Span,
) -> Result<String, Diagnostic> {
    let Value::List(list) = rows else {
        return Err(type_error(format!(
            "csv: expected a list of rows, got {}",
            rows.type_name()
        ))
        .at(s));
    };
    let list = list.borrow();
    let mut out = String::new();
    // How long it may get before somebody asks for memory.
    let mut most = crate::value::max_alloc();
    let mut columns: Option<Vec<Key>> = None;
    // A cell's text, and nothing where there is none.
    let put = |out: &mut String, n: usize, v: Option<&Value>| {
        if n > 0 {
            out.push(sep);
        }
        let from = out.len();
        if !v.is_none_or(|v| v.write_display(out)) {
            return Err(crate::value::too_long(s));
        }
        quote(out, from, sep);
        Ok(())
    };
    for (n, row) in list.iter().enumerate() {
        match row {
            Value::List(r) => {
                for (n, v) in r.borrow().iter().enumerate() {
                    put(&mut out, n, Some(v))?;
                }
            }
            Value::Map(m) => {
                let m = m.borrow();
                let cols = columns.get_or_insert_with(|| m.keys().cloned().collect());
                if header && n == 0 {
                    for (n, name) in cols.iter().enumerate() {
                        if n > 0 {
                            out.push(sep);
                        }
                        let from = out.len();
                        out.push_str(name);
                        quote(&mut out, from, sep);
                    }
                    out.push('\n');
                }
                for (n, name) in cols.iter().enumerate() {
                    put(&mut out, n, m.get(name))?;
                }
            }
            other => {
                return Err(type_error(format!(
                    "csv: row {n} must be a list or a map, got {}",
                    other.type_name()
                ))
                .at(s))
            }
        }
        out.push('\n');
        if out.len() > most {
            let next = crate::value::may_go_on(out.len(), None);
            most = next.ok_or_else(|| crate::value::too_long(s))?;
        }
    }
    match crate::value::has_room(out.len() as u128) {
        true => Ok(out),
        false => Err(crate::value::too_long(s)),
    }
}

fn parse(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let text = expect_str(a, 0, "csv.parse", s)?;
    let o = opts(a, 1, "csv.parse", s)?;
    Ok(rows_to_value(parse_rows(text, o.sep), o.header))
}

fn stringify(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    expect_list(a, 0, "csv.stringify", s)?;
    let o = opts(a, 1, "csv.stringify", s)?;
    let header = a.get(1).is_none() || o.header || matches!(a.get(1), Some(Value::Null));
    Ok(Value::str(rows_to_text(&a[0], o.sep, header, s)?))
}

fn read(i: &mut Interp, a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let p = expect_str(a, 0, "csv.read", s)?;
    let o = opts(a, 1, "csv.read", s)?;
    let text = match super::fs::ghost_text(i, "csv.read", std::path::Path::new(p), s)? {
        Some(t) => t,
        None if i.recording() => {
            let b = super::fs::rec_read(i, "csv.read", std::path::Path::new(p), s)?;
            String::from_utf8_lossy(&b).into_owned()
        }
        None => {
            super::fs::check_read_size("csv.read", std::path::Path::new(p), s)?;
            std::fs::read_to_string(p).map_err(|e| {
                runtime(format!("csv.read: {p}: {}", super::fs::describe_io(&e)))
                    .code("E508")
                    .at(s)
                    .with_subject(p.to_string())
            })?
        }
    };
    Ok(rows_to_value(parse_rows(&text, o.sep), o.header))
}

fn write(i: &mut Interp, a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let p = PathBuf::from(expect_str(a, 0, "csv.write", s)?);
    expect_list(a, 1, "csv.write", s)?;
    let o = opts(a, 2, "csv.write", s)?;
    let header = a.get(2).is_none() || o.header;
    let text = rows_to_text(&a[1], o.sep, header, s)?;
    if i.effect(
        "csv.write",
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
                    "csv.write: {}: {}",
                    parent.display(),
                    super::fs::describe_io(&e)
                ))
                .at(s)
            })?;
        }
        std::fs::write(&p, &text).map_err(|e| {
            runtime(format!(
                "csv.write: {}: {}",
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

    /// A line is its fields, each in quotes if it needs them, whatever stands between two.
    #[test]
    fn a_field_goes_into_quotes_where_it_has_to() {
        let odd = [
            "",
            "a",
            "a,b",
            "a;b",
            "é",
            "aéb",
            "\"",
            "say \"no\"",
            "one\ntwo",
            "\r",
            " a ",
            "0.5",
        ];
        let mut cells: Vec<Value> = odd.iter().map(|text| Value::str(*text)).collect();
        cells.extend([
            Value::Null,
            Value::Int(-7),
            Value::float(2.5),
            Value::bool(true),
        ]);
        cells.push(Value::list(vec![Value::Int(1), Value::str("x, \"y\"")]));
        for sep in [',', ';', '\t', 'é'] {
            let field = |v: &Value| {
                let text = v.display();
                match text.contains([sep, '"', '\n', '\r']) {
                    true => format!("\"{}\"", text.replace('"', "\"\"")),
                    false => text,
                }
            };
            let fields: Vec<String> = cells.iter().map(field).collect();
            let want = fields.join(&sep.to_string()) + "\n\n";
            let rows = Value::list(vec![Value::list(cells.clone()), Value::list(vec![])]);
            let got = rows_to_text(&rows, sep, true, Span::default()).expect("a text");
            assert_eq!(got, want, "{sep}");
        }
    }

    #[test]
    fn parses_quotes_and_newlines() {
        let rows = parse_rows(
            "a,b\n\"x,1\",\"say \"\"hi\"\"\"\r\nlast,\"multi\nline\"\n",
            ',',
        );
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1], vec!["x,1", "say \"hi\""]);
        assert_eq!(rows[2][1], "multi\nline");
    }

    #[test]
    fn quoting_round_trips() {
        let quote = |field: &str, sep| {
            let mut out = format!("before,{field}");
            quote(&mut out, "before,".len(), sep);
            out.split_off("before,".len())
        };
        assert_eq!(quote("plain", ','), "plain");
        assert_eq!(quote("a,b", ','), "\"a,b\"");
        assert_eq!(quote("q\"q", ','), "\"q\"\"q\"");
    }
    /// The rows as each column put in turn into a map of its own would
    /// leave them: what `rows_to_value` was before the header's names
    /// were made into keys once.
    fn by_inserting(rows: &[Vec<String>]) -> String {
        let (head, rest) = rows.split_first().expect("a header");
        let rows = rest.iter().map(|r| {
            let mut m = indexmap::IndexMap::with_capacity(head.len());
            for (i, name) in head.iter().enumerate() {
                let field = r.get(i).map(Value::str).unwrap_or(Value::Null);
                m.insert(name.clone(), field);
            }
            Value::map(m)
        });
        Value::list(rows.collect()).repr()
    }

    #[test]
    fn rows_under_a_header_share_its_names_and_read_as_before() {
        let table = |head: &[&str], rows: &[&[&str]]| -> Vec<Vec<String>> {
            let line = |r: &[&str]| r.iter().map(|f| f.to_string()).collect::<Vec<_>>();
            std::iter::once(line(head))
                .chain(rows.iter().map(|r| line(r)))
                .collect()
        };
        let wide: Vec<String> = (0..20).map(|i| format!("c{i}")).collect();
        let wide: Vec<&str> = wide.iter().map(String::as_str).collect();
        let mut twice = wide.clone();
        twice[19] = "c3";
        let tables = [
            table(&["a", "b"], &[&["1", "2"], &["3", "4"]]),
            // Short rows, long rows, an empty row, no row at all.
            table(&["a", "b", "c"], &[&["1"], &["1", "2", "3", "4"], &[]]),
            table(&["a"], &[]),
            // A name twice, three times, and an empty name: one key at
            // its first column's place, with its last column's value.
            table(&["a", "b", "a"], &[&["1", "2", "3"], &["4", "5"], &["6"]]),
            table(&["x", "x", "x", ""], &[&["1", "2", "3", "4"], &["5", "6"]]),
            // More columns than a row of entries holds, with and without
            // a name twice.
            table(&wide, &[&wide, &["only"]]),
            table(&twice, &[&wide, &wide[..5]]),
        ];
        for rows in tables {
            let want = by_inserting(&rows);
            let got = rows_to_value(rows.clone(), true);
            assert_eq!(got.repr(), want, "{:?}", rows[0]);
            // Every row's keys are the first row's own strings.
            let Value::List(list) = &got else {
                panic!("a list")
            };
            let keys_of = |v: &Value| match v {
                Value::Map(m) => m.borrow().keys().cloned().collect::<Vec<_>>(),
                other => panic!("no map: {}", other.repr()),
            };
            let list = list.borrow();
            for row in list.iter().skip(1) {
                let (first, this) = (keys_of(&list[0]), keys_of(row));
                assert_eq!(first.len(), this.len());
                assert!(first
                    .iter()
                    .zip(&this)
                    .all(|(a, b)| crate::value::Text::ptr_eq(a, b)));
            }
            // The rows are records of one shape, with the header's keys.
            for row in list.iter() {
                let Value::Map(m) = row else { panic!("a map") };
                let m = m.borrow();
                let is_row = m.len() <= crate::shape::RECORD;
                assert_eq!(m.shape() != crate::shape::NONE, is_row);
                let names = crate::shape::keys(m.shape());
                assert!(!is_row || m.keys().eq(names.iter()));
            }
        }
        // No header asked for: lists, as before.
        let rows = table(&["a", "b"], &[&["1", "2"]]);
        assert_eq!(
            rows_to_value(rows, false).repr(),
            "[[\"a\", \"b\"], [\"1\", \"2\"]]"
        );
        assert_eq!(rows_to_value(Vec::new(), true).repr(), "[]");
    }
}
