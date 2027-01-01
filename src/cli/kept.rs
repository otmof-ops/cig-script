// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! `cig __feedback --kept`: the kept profile of a script's module
//! ([`crate::burn::profiles`]), printed in the form `cig __feedback`
//! prints a run's record in. It runs no line of the script and keeps
//! nothing: the script is read, checked and lowered in memory to learn
//! which module it is, and the profile kept for that module is read as a
//! run reads it. The text is not a public format.
//!
//! ```text
//! kept: module=<64 hex> judged=<64 hex or -> maker=<64 hex or -> quantum=<n> window=<n> warm=<n> bytes=<n>
//! fn<index> <label> <reached | samples=2^k>[ settled][ lost=<n>][ tried=<yes | no | n>]
//!   <pc> <mnemonic> <what the record holds>
//! ```
//!
//! A function's line is its index, its label as the record's line has it
//! (`-` for the top level and a lambda), the most samples a run took in
//! it, and its state: `tried` is how a trial of native code the compiler's
//! rule refused it stands (decision 0023), `yes`, `no`, or the count of
//! runs that began one and ended before it had an answer. Under it comes a
//! line for each of its records, by
//! pc and then by kind: a site as a record prints one (`operands`,
//! `field`, `call`, `method`, the last without a slot, which a profile
//! does not keep), then `loop 2^k` for the samples that fell at a `steps`
//! instruction, `left <n>` for the windows of leaves on a guess there,
//! and `closed` for a resume point the runtime closed. `judged` is the
//! hash of what a compiler was handed when the profile was last judged
//! (`-` for never), `maker` the compiler its marks are of (`-` for
//! none), and `bytes` the profile's length without its MAC.
//!
//! Where no profile is kept for the module the one line is `kept: none`,
//! and where the lowering does not take the script, so that it has no
//! module, `kept: no module: <why>`. Both end with 0: neither is a
//! failure. A script that cannot be read, or does not parse or check,
//! ends as `cig run` ends on it.

use super::{exit, run, Ctx};
use cig_bytecode::{FuncKind, Reader};
use cig_native::profile::{Bucket, Function, Profile, Seen, Tried, NOT_JUDGED, NO_MAKER};
use cig_native::tagset::Lists;
use std::io::Write;
use std::path::Path;

/// `cig __feedback --kept <file>`, with `--function <only>` where one
/// was named.
pub fn kept(ctx: &Ctx, file: &Path, only: Option<usize>) -> i32 {
    let name = file.display().to_string();
    // The one read of the script: a stream's text has a module as a
    // file's has, and its kept profile is found by that module.
    let script = match run::read_script(ctx, file) {
        Ok(script) => script,
        Err(code) => return code,
    };
    let source = script.text();
    let program = match crate::syntax::parse(source) {
        Ok(program) => program,
        Err(error) => {
            run::report(ctx, &error, Some(&name), Some(source));
            return exit::SYNTAX_ERROR;
        }
    };
    let checked = crate::check::check(&program, &[]);
    if !checked.ok() {
        run::report_all(ctx, &checked.errors, &name, source);
        return exit::SYNTAX_ERROR;
    }
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    // The module the script lowers to here is the one a run keeps for
    // it: the lowering is the same, and so are its bytes.
    let module = match crate::lower::module_bytes(&program, "") {
        Ok(bytes) => Reader::open(bytes).ok(),
        Err(crate::lower::Failure::Refused(why)) => {
            let _ = writeln!(
                out,
                "kept: no module: the lowering does not take it yet: {why}"
            );
            return exit::OK;
        }
        // A defect of the lowering is not this command's to report: a
        // run of the script does that.
        Err(_) => None,
    };
    let Some(module) = module else {
        let _ = writeln!(out, "kept: no module: the lowering failed on the script");
        return exit::OK;
    };
    let kept = crate::burn::profiles::read(&module.hash());
    // A reader that has gone is no failure of the command.
    let _ = print(kept.as_ref(), &module, only, &mut out);
    exit::OK
}

/// The profile `kept` of `module`, as [`kept`] prints it; `only` is the
/// one function asked for.
fn print(
    kept: Option<&Profile>,
    module: &Reader,
    only: Option<usize>,
    out: &mut dyn Write,
) -> std::io::Result<()> {
    let Some(kept) = kept else {
        return writeln!(out, "kept: none");
    };
    let maker = match kept.maker {
        NO_MAKER => "-".to_string(),
        maker => hex::encode(maker),
    };
    let judged = match kept.judged {
        NOT_JUDGED => "-".to_string(),
        judged => hex::encode(judged),
    };
    writeln!(
        out,
        "kept: module={} judged={judged} maker={maker} quantum={} window={} warm={} bytes={}",
        hex::encode(kept.module),
        kept.quantum,
        kept.window,
        kept.warm,
        kept.encoded_len()
    )?;
    let Some(i) = only else {
        for function in &kept.functions {
            print_function(function, module, out)?;
        }
        return Ok(());
    };
    if i >= module.len() {
        return writeln!(out, "fn{i} no such function");
    }
    match kept.functions.iter().find(|f| f.index as usize == i) {
        Some(function) => print_function(function, module, out),
        None => writeln!(out, "fn{i} {} no record", label(module, i as u32)),
    }
}

/// A function's label as a record's line has it: its name, and `-` for
/// the top level, a lambda, and an index the module does not have.
fn label(module: &Reader, index: u32) -> String {
    match module.head(index) {
        Ok(head) if head.kind != FuncKind::Lambda && !head.name.is_empty() => head.name,
        _ => "-".to_string(),
    }
}

/// One function of [`print`]: its line, and a line for each record.
fn print_function(
    function: &Function,
    module: &Reader,
    out: &mut dyn Write,
) -> std::io::Result<()> {
    let bucket = match function.bucket {
        Bucket::Reached => "reached".to_string(),
        Bucket::Samples(k) => format!("samples=2^{k}"),
    };
    write!(
        out,
        "fn{} {} {bucket}",
        function.index,
        label(module, function.index)
    )?;
    if function.settled {
        write!(out, " settled")?;
    }
    if function.lost != 0 {
        write!(out, " lost={}", function.lost)?;
    }
    match function.tried {
        Tried::Never => {}
        Tried::Unanswered(runs) => write!(out, " tried={runs}")?,
        Tried::No => write!(out, " tried=no")?,
        Tried::Yes => write!(out, " tried=yes")?,
    }
    writeln!(out)?;
    // The instruction at each pc, for its mnemonic: `-` where the module
    // has none there, as for a pc no function of it has.
    let code = module.function(function.index).ok();
    let mnemonic = |pc: u32| -> &'static str {
        code.as_ref()
            .and_then(|f| cig_bytecode::decode(&f.instrs, pc).ok())
            .map_or("-", |d| d.op.mnemonic())
    };
    // By pc, and a pc's by kind: the order the records lie in the bytes.
    let mut lines: Vec<(u32, u8, String)> = Vec::new();
    for site in &function.sites {
        lines.push((site.pc, 0, seen(&site.seen)));
    }
    for at in &function.loops {
        lines.push((at.pc, 1, format!("loop 2^{}", at.bucket)));
    }
    for at in &function.left {
        lines.push((at.pc, 2, format!("left {}", at.count)));
    }
    for pc in &function.closed {
        lines.push((*pc, 3, "closed".to_string()));
    }
    lines.sort();
    for (pc, _, holds) in lines {
        writeln!(out, "  {pc} {} {holds}", mnemonic(pc))?;
    }
    Ok(())
}

/// What a site holds, as a record prints it after the pc and the
/// mnemonic (`crate::vm::feedback`'s `Seen`): a shape is its keys, each
/// as a string literal, between braces, and a method call has no slot.
fn seen(seen: &Seen) -> String {
    match seen {
        Seen::Operands { left, right, lists } => format!("operands {left} {right}{}", how(*lists)),
        Seen::Field { shapes, more } => {
            let mut text = String::from("field");
            for shape in shapes {
                let keys: Vec<String> = shape.iter().map(|key| format!("{key:?}")).collect();
                text.push_str(&format!(" {{{}}}", keys.join(", ")));
            }
            if *more {
                text.push_str(" more");
            }
            text
        }
        Seen::Call { callees, more } => {
            let mut text = String::from("call");
            if callees.is_empty() {
                text.push_str(" -");
            }
            for callee in callees {
                text.push_str(&format!(" fn{callee}"));
            }
            if *more {
                text.push_str(" more");
            }
            text
        }
        Seen::Method { receiver, lists } => format!("method {receiver}{}", how(*lists)),
    }
}

/// How the lists lay that a site met, behind what else it holds.
fn how(lists: Lists) -> String {
    match lists.is_empty() {
        true => String::new(),
        false => format!(" lists {lists}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The module of a script with one function beside its top level.
    fn module() -> Reader {
        let program = crate::syntax::parse("pull twice(n) {\n  snuff n + n\n}\nexhale twice(2)\n")
            .expect("the script parses");
        let bytes = crate::lower::module_bytes(&program, "").unwrap_or_default();
        Reader::open(bytes).expect("a module")
    }

    fn printed(functions: Vec<Function>, module: &Reader) -> Vec<String> {
        let kept = Profile {
            maker: [7; 32],
            functions,
            ..Profile::new(module.hash(), 16_381, 256, 4)
        };
        let mut out = Vec::new();
        print(Some(&kept), module, None, &mut out).expect("a vector takes it");
        let text = String::from_utf8(out).expect("text");
        text.lines().skip(1).map(str::to_string).collect()
    }

    #[test]
    fn a_functions_line_says_how_its_trial_stands() {
        let module = module();
        let tried = |index: u32, tried: Tried| Function {
            tried,
            ..Function::new(index, Bucket::Samples(3))
        };
        // Each stage has its own word, after what the line said before
        // there were trials, and a function never tried says nothing.
        for (stage, said) in [
            (Tried::Unanswered(1), "fn1 twice samples=2^3 tried=1"),
            (Tried::Unanswered(3), "fn1 twice samples=2^3 tried=3"),
            (Tried::No, "fn1 twice samples=2^3 tried=no"),
            (Tried::Yes, "fn1 twice samples=2^3 tried=yes"),
        ] {
            assert_eq!(printed(vec![tried(1, stage)], &module), [said]);
        }
        let all = Function {
            settled: true,
            lost: 2,
            ..tried(1, Tried::Yes)
        };
        assert_eq!(
            printed(vec![all], &module),
            ["fn1 twice samples=2^3 settled lost=2 tried=yes"]
        );
        let never = Function {
            lost: 1,
            ..tried(1, Tried::Never)
        };
        assert_eq!(
            printed(vec![never], &module),
            ["fn1 twice samples=2^3 lost=1"]
        );
    }
}
