// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Pure path manipulation. Nothing here touches the disk except `abs`,
//! which needs the current directory.

use super::{alone, b};
use crate::diagnostics::{runtime, Diagnostic};
use crate::interp::Interp;
use crate::syntax::span::Span;
use crate::value::{expect_str, Builtin, Effect, Value};
use std::path::{Component, Path, PathBuf};

pub static TABLE: &[Builtin] = &[
    alone("path.join", 1, None, join),
    alone("path.base", 1, Some(1), base),
    alone("path.dir", 1, Some(1), dir),
    alone("path.ext", 1, Some(1), ext),
    alone("path.stem", 1, Some(1), stem),
    alone("path.with_ext", 2, Some(2), with_ext),
    alone("path.normalize", 1, Some(1), normalize),
    alone("path.is_abs", 1, Some(1), is_abs),
    b("path.abs", Effect::Read, 1, Some(1), abs),
    alone("path.parts", 1, Some(1), parts),
];

fn join(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let mut whole = 0;
    for i in 0..a.len() {
        whole += expect_str(a, i, "path.join", s)?.len() as u128 + 1;
    }
    crate::value::check_room(whole, "path.join", s)?;
    let mut out = PathBuf::new();
    for i in 0..a.len() {
        out.push(expect_str(a, i, "path.join", s)?);
    }
    Ok(Value::str(out.to_string_lossy()))
}

fn base(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let p = expect_str(a, 0, "path.base", s)?;
    Ok(Value::str(
        Path::new(p)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default(),
    ))
}

fn dir(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let p = expect_str(a, 0, "path.dir", s)?;
    Ok(Value::str(
        Path::new(p)
            .parent()
            .map(|n| n.to_string_lossy().to_string())
            .filter(|d| !d.is_empty())
            .unwrap_or_else(|| ".".to_string()),
    ))
}

fn ext(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let p = expect_str(a, 0, "path.ext", s)?;
    Ok(Value::str(
        Path::new(p)
            .extension()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default(),
    ))
}

fn stem(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let p = expect_str(a, 0, "path.stem", s)?;
    Ok(Value::str(
        Path::new(p)
            .file_stem()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default(),
    ))
}

fn with_ext(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let p = expect_str(a, 0, "path.with_ext", s)?;
    let e = expect_str(a, 1, "path.with_ext", s)?.trim_start_matches('.');
    crate::value::check_room(p.len() as u128 + e.len() as u128 + 1, "path.with_ext", s)?;
    Ok(Value::str(Path::new(p).with_extension(e).to_string_lossy()))
}

pub(crate) fn normalize_path(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in p.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    if out.as_os_str().is_empty() {
        out.push(".");
    }
    out
}

fn normalize(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let p = expect_str(a, 0, "path.normalize", s)?;
    Ok(Value::str(normalize_path(Path::new(p)).to_string_lossy()))
}

fn is_abs(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    Ok(Value::bool(
        Path::new(expect_str(a, 0, "path.is_abs", s)?).is_absolute(),
    ))
}

fn abs(i: &mut Interp, a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let p = Path::new(expect_str(a, 0, "path.abs", s)?);
    if i.recording() && !p.is_absolute() {
        let _ = super::fs::rec_abs(i, p);
    }
    let joined = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|e| runtime(format!("path.abs: {e}")).at(s))?
            .join(p)
    };
    Ok(Value::str(normalize_path(&joined).to_string_lossy()))
}

fn parts(a: &[Value], s: Span) -> Result<Value, Diagnostic> {
    let p = expect_str(a, 0, "path.parts", s)?;
    Ok(Value::list(
        Path::new(p)
            .components()
            .map(|c| Value::str(c.as_os_str().to_string_lossy()))
            .collect(),
    ))
}
