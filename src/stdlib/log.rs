// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Diagnostics to stderr. Program output belongs on stdout via `exhale`;
//! commentary about the run belongs here.

use super::b;
use crate::diagnostics::Diagnostic;
use crate::interp::Interp;
use crate::syntax::span::Span;
use crate::value::{Builtin, Effect, Value};

pub static TABLE: &[Builtin] = &[
    b("log.debug", Effect::Pure, 1, None, debug).only_once(),
    b("log.info", Effect::Pure, 1, None, info).only_once(),
    b("log.warn", Effect::Pure, 1, None, warn).only_once(),
    b("log.error", Effect::Pure, 1, None, error).only_once(),
];

fn emit(i: &mut Interp, level: &str, a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let mut text = String::new();
    for (n, v) in a.iter().enumerate() {
        if !crate::interp::exhale_part(&mut text, n, v) {
            return Err(crate::value::too_long(s));
        }
    }
    let _ = writeln!(i.err, "{level}: {text}");
    Ok(Value::Null)
}

use std::io::Write as _;

fn debug(i: &mut Interp, a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    if std::env::var_os("CIG_DEBUG").is_none() {
        return Ok(Value::Null);
    }
    emit(i, "debug", a, s)
}

fn info(i: &mut Interp, a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    emit(i, "info", a, s)
}

fn warn(i: &mut Interp, a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    emit(i, "warn", a, s)
}

fn error(i: &mut Interp, a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    emit(i, "error", a, s)
}
