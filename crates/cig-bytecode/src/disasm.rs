// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! The text disassembler.
//!
//! Turns a [`Module`] into a human-readable listing. The disassembler
//! uses the shared decoder, so a `WIDE` prefix prints as one line with
//! the full operands and the prefix pc hidden behind the `w` marker in
//! the width column. A `callf` prints its entry of the function's
//! `callees` with the function the entry names: `C0 (fn 2 fib)`. A list
//! form prints its entry of the function's `lists` with the operands the
//! entry holds, each where it lies: `L0 [R3, K1 ("a")]`.

use crate::instr::{walk, DecodedInstr};
use crate::module::{Constant, Function, Module, Operand, RegionLabel};
use crate::opcode::{Fmt, OperandKind};
use core::fmt::Write as _;

/// Disassemble a module.
pub fn disassemble_module(m: &Module) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "; module: {}",
        if m.source_name.is_empty() {
            "<anonymous>"
        } else {
            &m.source_name
        }
    );
    // Every function in the module's pre-order: what a `callf` names.
    let mut fns = Vec::new();
    let mut stack = vec![&m.main];
    while let Some(f) = stack.pop() {
        fns.push(f);
        stack.extend(f.children.iter().rev());
    }
    disasm_function(&mut out, &m.main, 0, &mut 0, &fns);
    out
}

/// The layout of a module's bytes (layout 3, `docs/BYTECODE.md`): where
/// each region lies and, for each function in directory order (its
/// `fn<i>`), its parent, its body's offset and length, and its line rows'
/// bytes. The bytes are parsed first, so only a module that reads is
/// described.
pub fn describe_layout(bytes: &[u8]) -> Result<String, crate::ParseError> {
    crate::parse_module(bytes)?;
    // Parsed: every offset below lies inside `bytes`.
    let w =
        |at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    let n = w(40) as usize;
    let mut out = String::new();
    let _ = writeln!(
        out,
        "; layout {}: {} bytes; header 40, head 32, directory {} ({} functions), bodies {}, string pool {}, line region {}",
        crate::FORMAT_VERSION,
        bytes.len(),
        n * crate::serialize::ENTRY_LEN,
        n,
        w(56) - w(52),
        w(60),
        w(68),
    );
    for i in 0..n {
        let e = crate::serialize::DIRECTORY_AT + i * crate::serialize::ENTRY_LEN;
        let parent = match w(e + 8) {
            crate::RESERVED_U32 => "-".to_string(),
            p => format!("fn{p}"),
        };
        let _ = writeln!(
            out,
            "fn{i}: parent {parent}, body {:#x} +{}, {} words, {} children, line rows +{} ({} bytes)",
            w(e + 20),
            w(e + 24),
            w(e + 28),
            w(e + 52),
            w(e + 56),
            w(e + 60),
        );
    }
    Ok(out)
}

fn disasm_function(
    out: &mut String,
    f: &Function,
    depth: usize,
    counter: &mut u32,
    fns: &[&Function],
) {
    let idx = *counter;
    *counter += 1;
    let _ = writeln!(out);
    let indent = "  ".repeat(depth);
    let mut kind = match f.kind {
        crate::module::FuncKind::Main => "main",
        crate::module::FuncKind::Pull => "pull",
        crate::module::FuncKind::Lambda => "lambda",
    }
    .to_string();
    if f.requires_burn {
        kind.push_str(", requires_burn");
    }
    let name: &str = if f.name.is_empty() {
        "<anonymous>"
    } else {
        &f.name
    };
    let _ = writeln!(
        out,
        "{indent}fn {idx} {name} ({} args, {} regs, {}, {} consts, {} callees, {} lists, {} children, {} upvals, {} handlers, {} lines, {} regions, {} region rows):",
        f.arity,
        f.reg_count,
        kind,
        f.constants.len(),
        f.callees.len(),
        f.lists.len(),
        f.children.len(),
        f.upvalues.len(),
        f.handlers.len(),
        f.lines.len(),
        f.regions.len(),
        f.region_rows.len(),
    );
    for d in walk(&f.instrs) {
        match d {
            Ok(d) => disasm_instr(out, f, &d, depth, fns),
            Err(e) => {
                let _ = writeln!(out, "{indent}  <decode error: {e:?}>");
                break;
            }
        }
    }
    for c in &f.children {
        disasm_function(out, c, depth + 1, counter, fns);
    }
}

fn disasm_instr(out: &mut String, f: &Function, d: &DecodedInstr, depth: usize, fns: &[&Function]) {
    let indent = "  ".repeat(depth);
    let width_mark = if d.wide { "w" } else { " " };
    let info = d.op.info();
    let mut line = format!(
        "{indent}  {:04} {} {:<10}",
        d.pc,
        width_mark,
        d.op.mnemonic()
    );
    // A mnemonic as wide as its column (`burn.enter`, `chain.make`)
    // still takes a space before its operands.
    let wide_mnemonic = d.op.mnemonic().len() >= 10;
    let mut first = true;
    let mut push = |line: &mut String, s: String| {
        if !s.is_empty() {
            if !first {
                line.push_str(", ");
            } else if wide_mnemonic {
                line.push(' ');
            }
            line.push_str(&s);
            first = false;
        }
    };
    push(
        &mut line,
        format_operand(f, info.a, info.fmt, d.a as i64, d, OperandSlot::A, fns),
    );
    push(
        &mut line,
        format_operand(
            f,
            info.b,
            info.fmt,
            b_value(d, info),
            d,
            OperandSlot::B,
            fns,
        ),
    );
    push(
        &mut line,
        format_operand(
            f,
            info.c,
            info.fmt,
            c_value(d, info),
            d,
            OperandSlot::C,
            fns,
        ),
    );
    let _ = writeln!(out, "{line}");
}

enum OperandSlot {
    A,
    B,
    C,
}

fn b_value(d: &DecodedInstr, info: crate::opcode::OpInfo) -> i64 {
    match (info.fmt, info.b) {
        (Fmt::AsBx, _) => d.b_s as i64,
        (_, OperandKind::Jump) => d.b_s as i64,
        _ => d.b_u as i64,
    }
}

fn c_value(d: &DecodedInstr, info: crate::opcode::OpInfo) -> i64 {
    match info.c {
        OperandKind::Jump => d.c_s as i64,
        _ => d.c as i64,
    }
}

#[allow(clippy::too_many_arguments)]
fn format_operand(
    f: &Function,
    kind: OperandKind,
    _fmt: Fmt,
    v: i64,
    d: &DecodedInstr,
    _slot: OperandSlot,
    fns: &[&Function],
) -> String {
    match kind {
        OperandKind::None => String::new(),
        OperandKind::Note if v == 0 => String::new(),
        OperandKind::Note => format!("{v}"),
        OperandKind::Reg => format!("R{v}"),
        OperandKind::RegRange => format!("R{v}"),
        OperandKind::RegRangeCount => format!("x{v}"),
        OperandKind::Const => pretty_const(f, v),
        OperandKind::StrConst => pretty_const(f, v),
        OperandKind::Func => format!("Fn{v}"),
        OperandKind::Callee => {
            let entry = usize::try_from(v).ok().and_then(|k| f.callees.get(k));
            match entry {
                None => format!("C{v} <out of range>"),
                Some(i) => match fns.get(*i as usize) {
                    None => format!("C{v} (fn {i} <not in the module>)"),
                    Some(g) if g.name.is_empty() => format!("C{v} (fn {i} <anonymous>)"),
                    Some(g) => format!("C{v} (fn {i} {})", g.name),
                },
            }
        }
        OperandKind::List => {
            let entry = usize::try_from(v).ok().and_then(|l| f.lists.get(l));
            match entry {
                None => format!("L{v} <out of range>"),
                Some(operands) => {
                    let shown: Vec<String> = operands
                        .iter()
                        .map(|o| match o {
                            Operand::Reg(r) => format!("R{r}"),
                            Operand::Const(k) => pretty_const(f, i64::from(*k)),
                        })
                        .collect();
                    format!("L{v} [{}]", shown.join(", "))
                }
            }
        }
        OperandKind::Upvalue => format!("U{v}"),
        OperandKind::Handler => format!("H{v}"),
        OperandKind::Region => {
            let region = usize::try_from(v).ok().and_then(|i| f.regions.get(i));
            match region.map(|r| r.label) {
                Some(RegionLabel::Const(k)) => {
                    format!("Rg{v} (label {})", pretty_const(f, i64::from(k)))
                }
                Some(RegionLabel::Reg(r)) => format!("Rg{v} (label R{r})"),
                _ => format!("Rg{v}"),
            }
        }
        OperandKind::Builtin => format!("B{v}"),
        OperandKind::Jump => {
            let target = (d.pc as i64) + 1 + v;
            format!("-> {target}")
        }
        OperandKind::Immediate => format!("{v}"),
        OperandKind::BurnClass => match v {
            0 => "class=normal".to_string(),
            1 => "class=unlit".to_string(),
            _ => format!("class={v}"),
        },
        OperandKind::BurnOpPacked => {
            let (kind_bits, argc) = if d.wide {
                (v & 0xFF, v >> 8)
            } else {
                (v & 0xF, v >> 4)
            };
            format!("kind={kind_bits}, argc={argc}")
        }
        OperandKind::Arity => format!("n={v}"),
        OperandKind::Wide => format!("wide={v:#x}"),
        OperandKind::Any => format!("{v}"),
    }
}

fn pretty_const(f: &Function, idx: i64) -> String {
    if idx < 0 || idx as usize >= f.constants.len() {
        return format!("K{idx} <out of range>");
    }
    let c = &f.constants[idx as usize];
    let pretty = match c {
        Constant::Bool(b) => format!("bool {b}"),
        Constant::Int(i) => format!("int {i}"),
        Constant::Float(fl) => format!("float {fl}"),
        Constant::Str(s) => {
            let mut short = s.clone();
            if short.len() > 48 {
                short.truncate(45);
                short.push_str("...");
            }
            format!("\"{}\"", short.replace('\\', "\\\\").replace('"', "\\\""))
        }
    };
    format!("K{idx} ({pretty})")
}
