// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Global functions.

use super::{alone, b};
use crate::diagnostics::{runtime, type_error, Diagnostic, Kind};
use crate::interp::Interp;
use crate::syntax::span::Span;
use crate::value::{expect_int, expect_map, Builtin, Effect, Text, Value};

pub static GLOBALS: &[Builtin] = &[
    alone("len", 1, Some(1), len),
    alone("str", 1, Some(1), to_str),
    alone("repr", 1, Some(1), repr),
    alone("int", 1, Some(1), to_int),
    alone("float", 1, Some(1), to_float),
    alone("bool", 1, Some(1), to_bool),
    alone("type_of", 1, Some(1), type_of),
    alone("range", 1, Some(3), range),
    alone("keys", 1, Some(1), keys),
    alone("values", 1, Some(1), values),
    alone("entries", 1, Some(1), entries),
    b("assert", Effect::Pure, 1, Some(2), assert),
    b("exit", Effect::Pure, 0, Some(1), exit),
    b("stdin", Effect::Read, 0, Some(0), stdin).only_once(),
    b("light", Effect::Pure, 1, Some(2), super::chain::light)
        .calling_back()
        .only_once(),
];

fn len(args: &[Value], span: Span) -> Result<Value, Diagnostic> {
    Ok(Value::Int(match &args[0] {
        Value::Str(s) => Text::characters(s) as i64,
        Value::List(l) => l.len() as i64,
        Value::Map(m) => m.borrow().len() as i64,
        other => {
            return Err(type_error(format!("len: {} has no length", other.type_name())).at(span))
        }
    }))
}

/// `str(v)`: `v` as `exhale` shows it. A string is itself, shared; anything
/// else is written as a part of a text would be ([`crate::value::shown`]).
/// No `String` is made and dropped.
fn to_str(args: &[Value], span: Span) -> Result<Value, Diagnostic> {
    match &args[0] {
        Value::Str(_) => Ok(args[0].clone()),
        other => crate::value::shown(other).ok_or_else(|| crate::value::too_long(span)),
    }
}

fn repr(args: &[Value], span: Span) -> Result<Value, Diagnostic> {
    let mut out = String::new();
    match args[0].write_whole(&mut out) {
        true => Ok(Value::str(out)),
        false => Err(crate::value::too_long(span)),
    }
}

/// A float becomes an int only when it fits: a silent saturation turned
/// 1e300 into 9223372036854775807.
fn int_from_float(f: f64, span: Span) -> Result<Value, Diagnostic> {
    let t = f.trunc();
    if !(-9223372036854775808.0..9223372036854775808.0).contains(&t) {
        return Err(runtime(format!(
            "int: {} does not fit in an int",
            crate::value::format_float(f)
        ))
        .code("E503")
        .at(span)
        .with_hint("ints run from -9223372036854775808 to 9223372036854775807; keep it a float, or clamp it first"));
    }
    Ok(Value::Int(t as i64))
}

/// The number that `text` says in at most eighteen digits and nothing else but a
/// minus, as nearly every number that a script reads does. No more of them fit in
/// an int for certain.
#[inline]
fn plain_int(text: &[u8]) -> Option<i64> {
    let (is_less, digits) = match text {
        [b'-', digits @ ..] => (true, digits),
        digits => (false, digits),
    };
    if !(1..=18).contains(&digits.len()) {
        return None;
    }
    let mut int = 0;
    for byte in digits {
        let digit = byte.wrapping_sub(b'0');
        if digit > 9 {
            return None;
        }
        int = int * 10 + i64::from(digit);
    }
    Some(if is_less { -int } else { int })
}

pub(super) fn to_int(args: &[Value], span: Span) -> Result<Value, Diagnostic> {
    match &args[0] {
        Value::Int(i) => Ok(Value::Int(*i)),
        Value::Float(f) if f.get().is_finite() => int_from_float(f.get(), span),
        Value::Float(_) => Err(runtime("int: cannot convert a non-finite float").at(span)),
        Value::Bool(b) => Ok(Value::Int(i64::from(b.get()))),
        Value::Str(s) => {
            if let Some(i) = plain_int(s.as_bytes()) {
                return Ok(Value::Int(i));
            }
            let t = s.trim();
            if let Ok(i) = t.parse::<i64>() {
                return Ok(Value::Int(i));
            }
            match t.parse::<f64>() {
                Ok(f) if f.is_finite() => int_from_float(f, span),
                _ => Err(runtime(format!(
                    "int: `{}` is not a number",
                    crate::value::truncate(t, 30)
                ))
                .at(span)),
            }
        }
        other => Err(type_error(format!("int: cannot convert {}", other.type_name())).at(span)),
    }
}

pub(super) fn to_float(args: &[Value], span: Span) -> Result<Value, Diagnostic> {
    match &args[0] {
        Value::Int(i) => Ok(Value::float(*i as f64)),
        Value::Float(f) => Ok(Value::Float(*f)),
        Value::Bool(b) => Ok(Value::float(if b.get() { 1.0 } else { 0.0 })),
        Value::Str(s) => s.trim().parse::<f64>().map(Value::float).map_err(|_| {
            runtime(format!(
                "float: `{}` is not a number",
                crate::value::truncate(s.trim(), 30)
            ))
            .at(span)
        }),
        other => Err(type_error(format!("float: cannot convert {}", other.type_name())).at(span)),
    }
}

fn to_bool(args: &[Value], _: Span) -> Result<Value, Diagnostic> {
    Ok(Value::bool(args[0].truthy()))
}

fn type_of(args: &[Value], _: Span) -> Result<Value, Diagnostic> {
    Ok(Value::str(args[0].type_name()))
}

fn range(args: &[Value], span: Span) -> Result<Value, Diagnostic> {
    let (start, end, step) = match args.len() {
        1 => (0, expect_int(args, 0, "range", span)?, 1),
        2 => (
            expect_int(args, 0, "range", span)?,
            expect_int(args, 1, "range", span)?,
            1,
        ),
        _ => (
            expect_int(args, 0, "range", span)?,
            expect_int(args, 1, "range", span)?,
            expect_int(args, 2, "range", span)?,
        ),
    };
    if step == 0 {
        return Err(runtime("range: step cannot be 0").at(span));
    }
    // Two ints can be further from each other than an int says, and the number behind the last
    // one can lie past them. So the numbers are counted first, and then made.
    let apart = match (step > 0, start < end) {
        (true, true) => end.abs_diff(start),
        (false, false) => start.abs_diff(end),
        _ => 0,
    };
    let count = apart.div_ceil(step.unsigned_abs());
    if count > 10_000_000 {
        return Err(runtime("range: too large (limit 10,000,000)")
            .code("E512")
            .at(span));
    }
    let number = |n: usize| start.wrapping_add((n as i64).wrapping_mul(step));
    let numbers = (0..count as usize).map(number);
    Ok(Value::List(crate::value::List::of_these(numbers)))
}

fn keys(args: &[Value], span: Span) -> Result<Value, Diagnostic> {
    let m = expect_map(args, 0, "keys", span)?;
    let m = m.borrow();
    Ok(Value::list_of(m.keys().map(|k| Value::Str(k.clone()))))
}

fn values(args: &[Value], span: Span) -> Result<Value, Diagnostic> {
    let m = expect_map(args, 0, "values", span)?;
    let m = m.borrow();
    Ok(Value::list_of_values(m.values().map(|v| v.copy())))
}

fn entries(args: &[Value], span: Span) -> Result<Value, Diagnostic> {
    let m = expect_map(args, 0, "entries", span)?;
    let m = m.borrow();
    let entry = |(k, v): (&crate::value::Text, &Value)| {
        Value::list_of_values([Value::Str(k.clone()), v.copy()].into_iter())
    };
    Ok(Value::list_of(m.iter().map(entry)))
}

fn assert(interp: &mut Interp, args: &[Value], span: Span) -> Result<Value, Diagnostic> {
    if args[0].truthy() {
        return Ok(Value::Null);
    }
    let message = match args.get(1) {
        Some(m) => m.said(span)?,
        None => "assertion failed".to_string(),
    };
    interp.cough_payload = None;
    Err(Diagnostic::new(Kind::Cough, message).code("E601").at(span))
}

fn exit(interp: &mut Interp, args: &[Value], span: Span) -> Result<Value, Diagnostic> {
    let code = if args.is_empty() {
        0
    } else {
        expect_int(args, 0, "exit", span)?
    };
    interp.exit_requested = Some(code.clamp(0, 255) as i32);
    // The interpreter recognises the exit request and treats this as a
    // clean stop rather than an error.
    Err(Diagnostic::new(Kind::Runtime, format!("exit({code})")).at(span))
}

fn stdin(i: &mut Interp, _: &[Value], span: Span) -> Result<Value, Diagnostic> {
    // Whoever answers has to have read the question.
    i.has_said_it_all()?;
    // A script that was itself standard input has read all of it as its
    // own text: there is no input, and an empty answer would say there
    // was none to give.
    if crate::script::standard_input_is_spent() {
        return Err(runtime(
            "stdin: the script itself came from standard input, so there is no input left to read",
        )
        .with_hint(
            "save the script to a file and run that; standard input is then the script's to read",
        )
        .at(span));
    }
    let left = left_of_stdin();
    crate::value::check_room(u128::from(left), "stdin", span)?;
    super::fs::text_from(std::io::stdin().lock(), left)
        .map(Value::Str)
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::OutOfMemory => crate::value::too_long(span),
            _ => runtime(format!("stdin: {e}")).at(span),
        })
}

/// How many bytes standard input still has, if it's a file. 0 where nobody knows: a pipe, a
/// terminal.
fn left_of_stdin() -> u64 {
    #[cfg(unix)]
    {
        use std::io::Seek;
        use std::os::fd::AsFd;
        let own = std::io::stdin().as_fd().try_clone_to_owned();
        let Ok(mut file) = own.map(std::fs::File::from) else {
            return 0;
        };
        let at = file.stream_position().unwrap_or(0);
        let len = file.metadata().map_or(0, |m| match m.is_file() {
            true => m.len(),
            false => 0,
        });
        len.saturating_sub(at)
    }
    #[cfg(not(unix))]
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_int_is_what_the_library_reads() {
        let nines = "9".repeat(18);
        for text in [
            "0",
            "7",
            "-7",
            "0042",
            "-0",
            "123456789",
            &nines,
            &format!("-{nines}"),
        ] {
            assert_eq!(plain_int(text.as_bytes()), text.parse().ok(), "{text}");
        }
        // These are for the slower way, which knows spaces, signs, points and errors.
        for text in [
            "", "-", "+7", " 7", "7 ", "1.5", "1e3", "x", "/", ":", "--7", "९",
        ] {
            assert_eq!(plain_int(text.as_bytes()), None, "{text}");
        }
        assert_eq!(plain_int("9".repeat(19).as_bytes()), None);
    }

    #[test]
    fn a_range_knows_the_ends_of_the_ints() {
        let (least, most) = (i64::MIN, i64::MAX);
        let of = |args: &[i64]| {
            let args: Vec<Value> = args.iter().copied().map(Value::Int).collect();
            match range(&args, Span::default()) {
                Ok(list) => list.repr(),
                Err(e) => e.code.to_string(),
            }
        };
        assert_eq!(of(&[2, 9, 3]), "[2, 5, 8]");
        assert_eq!(of(&[9, 2, -3]), "[9, 6, 3]");
        for none in [
            &[0][..],
            &[-4],
            &[9, 2],
            &[2, 9, -1],
            &[most, least],
            &[least, most, -1],
        ] {
            assert_eq!(of(none), "[]", "{none:?}");
        }
        for many in [
            &[least, most][..],
            &[-1, most],
            &[most, least, -1],
            &[10_000_001],
        ] {
            assert_eq!(of(many), "E512", "{many:?}");
        }
        assert_eq!(of(&[most - 1, most, 2]), format!("[{}]", most - 1));
        assert_eq!(of(&[least + 1, least, -9]), format!("[{}]", least + 1));
        assert_eq!(
            of(&[least, most, most]),
            format!("[{least}, -1, {}]", most - 1)
        );
        assert_eq!(of(&[most, least, least]), format!("[{most}, -1]"));
        assert_eq!(of(&[0, 5, 0]), "E500");
    }
}
