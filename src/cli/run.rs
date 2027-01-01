// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! `cig run`, `cig check`, `cig eval`.

use super::{exit, Ctx};
use crate::burn::{modcache, runs::RunRecord, Kernel, Mode, PlannedOp};
use crate::check;
use crate::config::Config;
use crate::crash::Kind as ReportKind;
use crate::diagnostics::{Diagnostic, Kind};
use crate::humidor;
use crate::interp::Interp;
use crate::pin::{self, Pin};
use crate::script::ScriptText;
use crate::syntax::ast::Program;
use crate::syntax::{parse, parse_expr_src};
use crate::trial;
use crate::update::Version;
use crate::NO_CIGARETTES;
use std::io::Write;
use std::path::Path;

/// Print a lock-or-strict-mode error: when the message was tagged by the
/// strict-mode check (`E721`), emit under that code with a pointer to
/// `cig explain E721`; otherwise emit under `E802` as before.
pub(crate) fn emit_lock_or_strict_error(ctx: &Ctx, e: &str) {
    if let Some(rest) = e.strip_prefix("E720 burn: ") {
        eprintln!("{} {rest}", ctx.red("error[E720 burn]:"));
        eprintln!("  = explain: cig explain E720");
    } else if let Some(rest) = e.strip_prefix("E721 burn: ") {
        eprintln!("{} {rest}", ctx.red("error[E721 burn]:"));
        eprintln!("  = explain: cig explain E721");
    } else {
        eprintln!("{} {e}", ctx.red("error[E802 usage]:"));
        eprintln!("  = explain: cig explain E802");
    }
}

/// A command's script, read: the one open of it this process makes
/// ([`ScriptText::read`]). What cannot be read is said (E801), and `Err` is
/// the exit status.
pub fn read_script(ctx: &Ctx, file: &Path) -> Result<ScriptText, i32> {
    ScriptText::read(file).map_err(|e| {
        let hint = match e.kind() {
            std::io::ErrorKind::NotFound => {
                "check the path; scripts resolve against the current directory"
            }
            std::io::ErrorKind::PermissionDenied => "chmod +r the file, or run as its owner",
            _ => "the operating system's reason is in the message",
        };
        let d = crate::diagnostics::usage(format!("cannot read {}: {e}", file.display()))
            .code("E801")
            .with_subject(file.display().to_string())
            .with_hint(hint);
        report(ctx, &d, None, None);
        exit::USAGE
    })
}

/// Print a diagnostic the way every command does. This is the one emit
/// point: doctor's automatic diagnosis fires here, after the diagnostic,
/// unless `--no-doctor` or `CIG_DOCTOR=0` switched it off.
pub fn report(ctx: &Ctx, diag: &Diagnostic, file: Option<&str>, source: Option<&str>) {
    report_inner(ctx, diag, file, source, None);
}

/// [`report`] without the quoted line, and a note that says why: a
/// `note` field in JSON, a `= note:` line after the diagnostic otherwise.
fn report_noted(ctx: &Ctx, diag: &Diagnostic, file: Option<&str>, note: &str) {
    report_inner(ctx, diag, file, None, Some(note));
}

fn report_inner(
    ctx: &Ctx,
    diag: &Diagnostic,
    file: Option<&str>,
    source: Option<&str>,
    note: Option<&str>,
) {
    let diagnosis = if ctx.doctor {
        crate::doctor::diagnose(diag, &crate::doctor::Context::here(source))
    } else {
        None
    };
    if ctx.json {
        let mut obj = serde_json::to_value(diag).unwrap_or_default();
        if let Some(f) = file {
            obj["file"] = serde_json::Value::String(f.to_string());
        }
        if let Some(dx) = &diagnosis {
            obj["diagnosis"] = serde_json::to_value(dx).unwrap_or_default();
        }
        if let Some(n) = note {
            obj["note"] = serde_json::Value::String(n.to_string());
        }
        outln!("{}", serde_json::to_string(&obj).unwrap_or_default());
        return;
    }
    if !ctx.plain {
        eprintln!("{}", ctx.red(NO_CIGARETTES));
    }
    eprint!("{}", diag.render(file, source));
    if let Some(n) = note {
        eprintln!("  = note: {n}");
    }
    if let Some(dx) = &diagnosis {
        eprint!("{}", super::doctor::render_diagnosis(ctx, dx));
    }
}

/// Several diagnostics from one check: the banner once, then each one
/// through the same hook. In JSON mode each error carries its diagnosis.
pub fn report_all(ctx: &Ctx, diags: &[Diagnostic], file: &str, source: &str) {
    if ctx.json {
        return;
    }
    if !ctx.plain {
        eprintln!("{}", ctx.red(NO_CIGARETTES));
    }
    for d in diags {
        eprint!("{}", d.render(Some(file), Some(source)));
        if ctx.doctor {
            if let Some(dx) =
                crate::doctor::diagnose(d, &crate::doctor::Context::here(Some(source)))
            {
                eprint!("{}", super::doctor::render_diagnosis(ctx, &dx));
            }
        }
    }
}

/// A check report's diagnostics as JSON, each with its diagnosis when
/// doctor is on.
pub fn diags_json(ctx: &Ctx, diags: &[Diagnostic], source: &str) -> Vec<serde_json::Value> {
    diags
        .iter()
        .map(|d| {
            let mut v = serde_json::to_value(d).unwrap_or_default();
            if ctx.doctor {
                if let Some(dx) =
                    crate::doctor::diagnose(d, &crate::doctor::Context::here(Some(source)))
                {
                    v["diagnosis"] = serde_json::to_value(dx).unwrap_or_default();
                }
            }
            v
        })
        .collect()
}

pub fn check(ctx: &Ctx, script: &ScriptText, deny_warnings: bool) -> i32 {
    let (file, source) = (script.path(), script.text());
    let name = file.to_string_lossy().to_string();
    let program = match parse(source) {
        Ok(p) => p,
        Err(d) => {
            report(ctx, &d, Some(&name), Some(source));
            return exit::SYNTAX_ERROR;
        }
    };
    let mut rep = check::check(&program, &[]);
    let pin = script.pin().clone().ok().flatten();
    rep.warnings
        .extend(pin_warnings(&program, pin.as_ref(), &name));
    let denied = deny_warnings && !rep.warnings.is_empty();
    if ctx.json {
        // `needs` is what the script uses for certain, and a pin below it
        // is what warns. `needs_at_most` is what `cig pin` writes: the two
        // differ where a method is called on a receiver the text does not
        // give the kind of, and such a use lists its `readings`, with
        // `own_field` where the script gives a map a field of that name.
        let uses = crate::since::uses(&program);
        let obj = serde_json::json!({
            "file": name,
            "ok": rep.ok(),
            "errors": diags_json(ctx, &rep.errors, source),
            "warnings": rep.warnings,
            "warnings_denied": denied,
            "pin": pin.as_ref().map(|p| p.constraint.to_string()),
            "needs": uses.iter().map(|u| u.since.clone()).max().unwrap_or(crate::since::FIRST).to_string(),
            "needs_at_most": crate::since::decided(&uses).0.to_string(),
            "uses": uses.iter().map(use_json).collect::<Vec<_>>(),
            "last_good": crate::burn::runs::last_good(&sha256(source)).map(|(v, _)| v.to_string()),
        });
        outln!("{}", serde_json::to_string(&obj).unwrap_or_default());
        return if rep.ok() && !denied {
            exit::OK
        } else {
            exit::SYNTAX_ERROR
        };
    }
    for w in &rep.warnings {
        eprint!(
            "{}",
            ctx.yellow(
                &w.render(Some(&name), Some(source))
                    .replacen("error[", "warning[", 1)
            )
        );
    }
    if rep.ok() && denied {
        eprintln!(
            "{} {} has {} warning{} and --deny-warnings is set",
            ctx.red("error[E300 check]:"),
            name,
            rep.warnings.len(),
            if rep.warnings.len() == 1 { "" } else { "s" }
        );
        exit::SYNTAX_ERROR
    } else if rep.ok() {
        eprintln!(
            "{} {} ({} statements, {} warning{})",
            ctx.green("ok:"),
            name,
            program.body.len(),
            rep.warnings.len(),
            if rep.warnings.len() == 1 { "" } else { "s" }
        );
        exit::OK
    } else {
        report_all(ctx, &rep.errors, &name, source);
        exit::SYNTAX_ERROR
    }
}

pub fn eval(ctx: &Ctx, code: &str) -> i32 {
    let kernel = Kernel::ephemeral(Mode::Run);
    let mut interp = Interp::new(kernel);
    // Try as an expression first so `cig eval "1 + 1"` prints 2.
    if let Ok(expr) = parse_expr_src(code, Default::default()) {
        let program = crate::syntax::ast::Program {
            body: vec![crate::syntax::ast::Stmt::Expr(expr)],
        };
        return finish_eval(ctx, &mut interp, &program, code);
    }
    match parse(code) {
        Ok(program) => finish_eval(ctx, &mut interp, &program, code),
        Err(d) => {
            report(ctx, &d, None, Some(code));
            exit::SYNTAX_ERROR
        }
    }
}

fn finish_eval(
    ctx: &Ctx,
    interp: &mut Interp,
    program: &crate::syntax::ast::Program,
    code: &str,
) -> i32 {
    match interp.eval_program(program) {
        Ok(Some(v)) => {
            if ctx.json {
                match crate::stdlib::json::line_of(&v) {
                    Ok(line) => outln!("{line}"),
                    Err(_) => outln!("{}", serde_json::Value::String(v.repr())),
                }
            } else {
                outln!("{}", v.repr());
            }
            interp.exit_requested.unwrap_or(exit::OK)
        }
        Ok(None) => interp.exit_requested.unwrap_or(exit::OK),
        Err(d) => {
            report(ctx, &d, None, Some(code));
            exit::SCRIPT_ERROR
        }
    }
}

/// `cig run` and `cig light` of a script that was read: `script` is the
/// one read of `args.file`, the text its pin was read from.
pub fn run(ctx: &Ctx, args: super::RunArgs, chain: Option<String>, script: ScriptText) -> i32 {
    // A script that was standard input has used it up: its `stdin()` says
    // so in place of an answer. A terminal is not used up: what is typed
    // after the script's end is still read.
    if script.from_standard_input() && !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        crate::script::standard_input_was_the_script();
    }
    run_script(ctx, args, chain, Script::Given(script), None)
}

/// Which engine a compiled program's run uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    /// The script, from the program's `source` section (format 1's
    /// record), on the tree-walker: stage `a`, or `--interp`.
    Source,
    /// The module, from the program's `bytecode` section, on the VM:
    /// stage `b` without `--interp`.
    Bytecode,
}

/// Which engine a script's run asks for: `--engine`, `CIG_ENGINE`, or the
/// config's `engine` (#254, #259). A compiled program has no say here: its
/// engine is its stage's ([`Engine`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum EngineArg {
    /// Bytecode on the VM when a module is kept for this script, the
    /// tree-walker when not; a tree-walker run leaves the lowering to a
    /// subprocess, so the next run on the VM starts with the module in
    /// place. The default.
    Auto,
    /// Bytecode on the VM: the script is lowered now and its module kept
    /// in the tin. A script the lowering does not take runs on the
    /// tree-walker, and the run's record says why.
    Vm,
    /// The tree-walker.
    Tree,
}

impl EngineArg {
    pub fn as_str(self) -> &'static str {
        match self {
            EngineArg::Auto => "auto",
            EngineArg::Vm => "vm",
            EngineArg::Tree => "tree",
        }
    }

    fn named(s: &str) -> Option<EngineArg> {
        match s.trim() {
            "auto" => Some(EngineArg::Auto),
            "vm" => Some(EngineArg::Vm),
            "tree" => Some(EngineArg::Tree),
            _ => None,
        }
    }
}

/// What the `auto_lower` config decides: under `on` a script of up to
/// [`LOWERED_AT_ONCE`] is lowered by its own first run and a longer one by
/// a `__lower` child its second run spawns; under `off` neither (the
/// tree-walker runs this script every time, until something else keeps a
/// module); `wait` is `on` with the child waited for, so a test is
/// deterministic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AutoLower {
    On,
    Off,
    Wait,
}

impl AutoLower {
    fn from_config(config: &Config) -> AutoLower {
        match config.get("auto_lower").trim() {
            "off" => AutoLower::Off,
            "wait" => AutoLower::Wait,
            _ => AutoLower::On,
        }
    }
}

/// The longest script, in bytes, that `auto` lowers in its own first run.
///
/// Lowering costs by the byte, and a first run cannot know whether it is
/// worth it: a script that computes runs in a fraction of the
/// tree-walker's time on the VM, and one that does not has paid for
/// nothing. Up to here the most it can pay is about half a millisecond,
/// once for each text it has had (docs/ENGINES-FIRST-RUNS-2026-12-23.md);
/// a longer script starts on the tree-walker, and its module is made
/// between runs.
const LOWERED_AT_ONCE: usize = 4 << 10;

/// The longest script that is lowered by its own first run because it waits
/// somewhere (decision 0016, section 4): 12 milliseconds of lowering.
const LOWERED_IF_IT_WAITS: usize = 64 << 10;

/// The script waits somewhere in its text: a game's loop does, and a script
/// that asks for something again and again. Such a run has done what is done
/// once by the time it could start over, and beside a wait nobody notices the
/// lowering.
pub(crate) fn waits(text: &str) -> bool {
    text.len() <= LOWERED_IF_IT_WAITS && sleeps(text)
}

/// The engine this run asks for: the flag, else `CIG_ENGINE`, else the
/// config's `engine`. The variable is read before the config, so one run
/// or one shell can choose whatever the default says. A value that names
/// no engine is a usage error, said before anything runs.
fn engine_asked(flag: Option<EngineArg>, config: &Config) -> Result<EngineArg, Diagnostic> {
    if let Some(e) = flag {
        return Ok(e);
    }
    if let Ok(v) = std::env::var("CIG_ENGINE") {
        if !v.trim().is_empty() {
            return EngineArg::named(&v).ok_or_else(|| {
                crate::diagnostics::usage(format!("CIG_ENGINE=`{v}` is not an engine"))
                    .code("E800")
                    .with_hint("the engines are auto, vm and tree; --engine chooses for one run")
            });
        }
    }
    Ok(EngineArg::named(&config.get("engine")).unwrap_or(EngineArg::Auto))
}

/// A pure function of (engine the run asks for, whether a module is
/// cached, whether a refusal is cached, whether the script is a short
/// one, whether it has been seen before): what the run actually does, so
/// every cell of `--engine`'s table can be unit-tested without starting
/// cig at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChoiceOutcome {
    /// Run this script on the VM, module from the cache.
    VmCached,
    /// Run on the VM, lowering now (the run keeps the module).
    VmLoweringNow,
    /// Run on the tree-walker, nothing to do afterwards.
    TreeWalker,
    /// Run on the tree-walker, and write a first-sighting mark beside
    /// the modules. No child is started: the second sighting will.
    TreeWalkerThenMarkSeen,
    /// Run on the tree-walker; a `__lower` subprocess spawns after the
    /// run to keep the module for the next one.
    TreeWalkerThenLower,
    /// Run on the tree-walker, then run `cig __lower` as a child and
    /// wait for it (`auto_lower = wait`, for deterministic tests).
    TreeWalkerThenLowerWait,
}

/// The run's engine choice by the table of `--engine`'s three settings
/// against what the cache says. A compiled program never reaches this:
/// its engine is its stage's. `no_check` is read first: a script that is
/// not checked runs as written, which only the tree-walker does, and the
/// cache has nothing to add here.
///
/// Under `auto` with nothing kept for the script, a `short` one
/// ([`LOWERED_AT_ONCE`]) is lowered by the run itself. For a longer one the
/// mark decides which run starts the lowering: a first sighting only
/// writes the mark; the second sighting (the mark is there) starts the
/// child.
pub(crate) fn choose(
    engine: EngineArg,
    no_check: bool,
    module_cached: bool,
    refusal_cached: bool,
    short: bool,
    seen: bool,
    auto: AutoLower,
) -> ChoiceOutcome {
    if no_check {
        return ChoiceOutcome::TreeWalker;
    }
    match engine {
        EngineArg::Tree => ChoiceOutcome::TreeWalker,
        EngineArg::Vm if module_cached => ChoiceOutcome::VmCached,
        EngineArg::Vm => ChoiceOutcome::VmLoweringNow,
        EngineArg::Auto if module_cached => ChoiceOutcome::VmCached,
        EngineArg::Auto if refusal_cached => ChoiceOutcome::TreeWalker,
        EngineArg::Auto => match (auto, seen) {
            (AutoLower::Off, _) => ChoiceOutcome::TreeWalker,
            _ if short => ChoiceOutcome::VmLoweringNow,
            (AutoLower::On, false) | (AutoLower::Wait, false) => {
                ChoiceOutcome::TreeWalkerThenMarkSeen
            }
            (AutoLower::On, true) => ChoiceOutcome::TreeWalkerThenLower,
            (AutoLower::Wait, true) => ChoiceOutcome::TreeWalkerThenLowerWait,
        },
    }
}

/// What a run runs: a script as it was given and read, a stage `a`
/// program's own text, or a stage `b` program's loaded module with the
/// program it came from, for the text a diagnostic quotes and `--light`'s
/// list of chains.
enum Script<'a> {
    Given(ScriptText),
    Text(String),
    Module {
        module: std::rc::Rc<crate::vm::Program>,
        program: &'a crate::program::Opened,
    },
}

impl Script<'_> {
    /// The script's text. A stage `b` program reads its `source` section
    /// the first time this is asked for, and checks it against its table
    /// and its record.
    fn text(&self) -> Result<&str, String> {
        match self {
            Script::Given(s) => Ok(s.text()),
            Script::Text(s) => Ok(s),
            Script::Module { program, .. } => program.source(),
        }
    }
}

/// A compiled program's run (see [`crate::program`]): the script from the
/// program's own binary, `args.file` the path it was compiled from, so an
/// error points where `cig run` would. The same run in everything else;
/// no pin (the program is its cig), and its record names the program.
///
/// [`Engine::Source`] reads the script through
/// [`crate::program::Opened::source`]: a format 2 program's `source`
/// section, checked against its table and its record, or a damaged program
/// (E1050). [`Engine::Bytecode`] reads the `bytecode` section and loads it
/// ([`load_bytecode`]); any failure there is E1050 and nothing runs: the
/// script is never run in its place.
pub fn run_program(
    ctx: &Ctx,
    args: super::RunArgs,
    program: &crate::program::Opened,
    chain: Option<String>,
    engine: Engine,
) -> i32 {
    let script = match engine {
        Engine::Source => match program.source() {
            Ok(s) => Script::Text(s.to_string()),
            Err(e) => return super::compiled::damaged(ctx, &e),
        },
        Engine::Bytecode => match load_bytecode(program) {
            Ok(module) => Script::Module { module, program },
            Err(e) => return super::compiled::damaged(ctx, &e),
        },
    };
    run_script(ctx, args, chain, script, Some(program))
}

/// A stage `b` program's module: section `bytecode` read (not hashed with
/// the table's sha256: cig-compile's decision 0004, section 5), then
/// opened by [`crate::vm::open`]: its magic, version, flags and the BLAKE3
/// over every byte after its header, its head, string pool, directory and
/// tree, every function's upvalues against its parent's counts, and the
/// top level read, verified and loaded. Every other function is read,
/// verified and loaded the first time the run enters it, before its first
/// instruction runs. With `CIG_VALIDATE=1` the whole module is parsed and
/// every function verified and loaded here instead (`parse_module`,
/// `verify_module`, `vm::load`), before anything runs. The head's sha256
/// covers the table entry that says where the body lies; the module's
/// header and its BLAKE3 cover every byte of the body. The error names the
/// rule, and `fn<i>+<pc>` where the verifier or the loader gives one, as
/// `docs/BYTECODE.md` words it.
///
/// The program is never dropped: it lives until the process ends, which
/// is right after the run, so its tables are not taken apart on the way
/// out.
fn load_bytecode(
    program: &crate::program::Opened,
) -> Result<std::rc::Rc<crate::vm::Program>, String> {
    let loaded = open_module(program.bytecode()?, "the program's bytecode")?;
    // A stage `c` program's native code is loaded the first time the run
    // calls one of the script's functions; with `CIG_VALIDATE=1`, here,
    // before anything runs, and a damaged section stops the start. A
    // section this machine cannot load never does: the bytecode is the
    // whole program.
    if let Some(source) = crate::native::Source::of(program) {
        loaded.offer_native(source);
        crate::stdlib::json::lists_have_values();
        if crate::program::validate_by_env() {
            loaded.load_native().map_err(|e| e.to_string())?;
        }
    }
    std::mem::forget(std::rc::Rc::clone(&loaded));
    Ok(loaded)
}

/// A module's bytes, opened on this cig's VM as a start opens them: the
/// header, the hash over every byte after it, and the top level, with
/// every other function verified at its first call. With `CIG_VALIDATE=1`
/// the whole module is parsed and every function verified and loaded
/// before anything runs. Either way the hash is checked first, which is
/// what ties a module kept in the tin to the MAC over its header.
fn open_module(body: Vec<u8>, what: &str) -> Result<std::rc::Rc<crate::vm::Program>, String> {
    if crate::program::validate_by_env() {
        let module =
            cig_bytecode::parse_module(&body).map_err(|e| format!("{what} does not read: {e}"))?;
        let verified =
            cig_bytecode::verify_module(&module).map_err(|e| crate::vm::refusal(&e).message)?;
        // The hash `parse_module` checked names the module, as it does
        // for one opened without the whole parse.
        match cig_bytecode::module_hash(&body) {
            Some(hash) => crate::vm::load_hashed(verified, hash),
            None => crate::vm::load(verified),
        }
        .map_err(|d| d.message)
    } else {
        crate::vm::open(body).map_err(|d| d.message)
    }
}

/// A script's run that found an entry for its kept module in the tin's
/// native cache ([`attach_native`]). When the run is over, by whatever way
/// it ends, it says once what came of the entry ([`note_attached`]): a
/// line for a test process to read, and nothing where none asked.
struct Attached {
    module: std::rc::Rc<crate::vm::Program>,
    /// The bodies in the tables of the entry that was offered: 0 for an
    /// entry whose head did not pass its checks, which was not offered.
    bodies: usize,
    /// The typed entries' rows in those tables: 0 likewise.
    entries: usize,
    /// What the entry's header says it was built from and by, for an
    /// entry whose head passed: the marks its bodies leave are kept only
    /// where that is the kept profile as it stands.
    built: Option<crate::vm::feedback::Built>,
    /// The generator the header names, for the run's record: of an entry
    /// whose head passed too.
    made_by: Option<String>,
    /// The entry is not used from the start: the run takes it at a sample of its
    /// bytecode ([`late_by_env`]).
    late: Option<ComesAt>,
    /// The steps a body is given at a time ([`slice_by_env`]), where a suite
    /// says how many.
    slice: Option<u32>,
    /// What its trials go by ([`tries_by_env`]), where a suite says so.
    tries: Option<crate::vm::trying::Rule>,
    /// The function whose body the entry holds to be tried, where it holds
    /// one (decision 0023): the run's trials begin soon.
    to_try: Option<u32>,
    /// The bodies and the typed entries' rows the run began with, where what
    /// came while it ran took their place.
    began_on: Option<(usize, usize)>,
}

/// The variable [`slice_by_env`] reads.
const SLICE_ENV: &str = "CIG_INTERNAL_SLICE";

/// For a suite that has machine code leave wherever it can (decision 0017,
/// section 1): with `CIG_INTERNAL_SLICE=<steps>` a body is given so many steps at
/// a time, and not a slice of the usual size. Read by a run that found an entry,
/// and by no other. Unset outside tests.
fn slice_by_env() -> Option<u32> {
    std::env::var(SLICE_ENV).ok()?.parse().ok()
}

/// The variable [`tries_by_env`] reads.
const TRYING_ENV: &str = "CIG_INTERNAL_TRYING";

/// For a suite whose runs try their functions all the time (decision 0017):
/// `CIG_INTERNAL_TRYING=<turn>:<first>`, with `:give-up` after it where every
/// trial is to end so, or `:whole` where all of them are off at once
/// ([`crate::vm::trying::Rule::read`]). Read by a run that
/// found an entry, and by no other. Unset outside tests.
fn tries_by_env() -> Option<crate::vm::trying::Rule> {
    crate::vm::trying::Rule::read(&std::env::var(TRYING_ENV).ok()?)
}

/// The variable [`late_by_env`] reads.
const NATIVE_AT_ENV: &str = "CIG_INTERNAL_NATIVE_AT";

/// When a suite's run takes the entry it found.
#[derive(Clone, Copy)]
struct ComesAt {
    /// The sample it takes it at.
    first: u64,
    /// The steps from one sample to the next.
    every: u64,
    /// How many samples later it takes it once more, as another build. 0: it doesn't.
    again: u64,
}

/// For a suite that has runs go over to their native code in the middle
/// (decision 0015): with `CIG_INTERNAL_NATIVE_AT=<n>:<steps>` a run that found
/// an entry takes it at its `n`th sample, and it takes a sample each `steps`
/// steps. With `:<more>` behind that it takes it again so many samples later, as
/// a run takes a second build that knows more. Read by a run that found an
/// entry, and by no other. Unset outside tests.
fn late_by_env() -> Option<ComesAt> {
    comes_at(&std::env::var(NATIVE_AT_ENV).ok()?)
}

/// What [`late_by_env`] reads.
fn comes_at(said: &str) -> Option<ComesAt> {
    let mut parts = said.split(':').map(|part| part.parse().ok());
    let (first, every) = (parts.next()??, parts.next()??);
    let again = parts.next().unwrap_or(Some(0))?;
    parts.next().is_none().then_some(ComesAt {
        first,
        every,
        again,
    })
}

impl Drop for Attached {
    fn drop(&mut self) {
        let held = self.module.native_worked();
        let (worked, unit) = (native_worked_line(held), unit_word(held));
        let line = stats_line(self.bodies, worked, self.entries, unit);
        let mut line = with_the_carried(line, held);
        if let Some(given_up) = held.map(|worked| worked.given_up).filter(|n| *n > 0) {
            line = format!("{} given_up={given_up}\n", line.trim_end());
        }
        if let Some(builds) = held.map(|worked| worked.builds).filter(|n| *n > 1) {
            line = format!("{} builds={builds}\n", line.trim_end());
        }
        if let Some(offs) = held.map(|worked| worked.offs).filter(|n| *n > 0) {
            line = format!("{} off={offs}\n", line.trim_end());
        }
        note_attached(&line);
    }
}

/// The variable [`note_attached`] reads: a file to append a run's line to.
const NATIVE_STATS_ENV: &str = "CIG_INTERNAL_NATIVE_STATS";

/// What the line says of the native code, from what the program holds
/// when the run has ended ([`crate::vm::Program::native_worked`]): whether
/// any was loaded, the functions whose body's code was loaded and held,
/// the steps the bodies counted, the functions whose body was asked for
/// and not used, and the resume points of the held bodies that the
/// give-up rule closed. Loaded is read from the program and from nothing
/// else: an offer whose tables do not fit the module, and one the run
/// never asked for, leave the program with no native code, and both say
/// `no`. For an entry it says the program holds the entry's tables: it
/// does not say any code was mapped, which `entered` does.
fn native_worked_line(held: Option<crate::vm::Worked>) -> (bool, usize, u64, usize, usize) {
    match held {
        Some(worked) => (
            true,
            worked.entered,
            worked.steps,
            worked.refused,
            worked.closed,
        ),
        None => (false, 0, 0, 0, 0),
    }
}

/// What the line says of the entries' unit, from what the program holds
/// when the run has ended: `yes` when a call found a typed entry for the
/// types of its arguments, with room on the stack to run it, and the
/// unit was loaded for it; `refused` when such a call came and the unit
/// did not load; `no` when no call got that far, and with no native code
/// held. It is read from where the unit is kept: nothing is counted at a
/// call.
fn unit_word(held: Option<crate::vm::Worked>) -> &'static str {
    match held.map(|worked| worked.unit) {
        Some(crate::vm::Unit::Loaded) => "yes",
        Some(crate::vm::Unit::Refused) => "refused",
        Some(crate::vm::Unit::NotAsked) | None => "no",
    }
}

/// What a run says of its loader when the script's work is done: in its
/// record, with its counters (`--stats`) and to `--explain-tiers`. Read
/// once, by [`LoaderSaid::of`]. A run that asked for no native code says
/// nothing: it was given none, or it called none of the script's
/// functions.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct LoaderSaid {
    /// The run holds native code it loaded.
    loaded: bool,
    /// The loader that code went through, or that would not take it: its
    /// word ([`crate::native::Loader`]). `None` where the run asked for
    /// none, and where this cig has no loader.
    loader: Option<&'static str>,
    /// Why native code the run was given did not load, where some did
    /// not: the loader's own reason, the first of the run.
    unloaded: Option<String>,
}

impl LoaderSaid {
    /// Of the program the run was on (`module`), which is a compiled
    /// program's or a script's kept module with an entry of the tin.
    fn of(module: Option<&crate::vm::Program>, compiled: bool) -> LoaderSaid {
        // Taken whether or not it is said, so that it is this run's alone.
        let whole = crate::native::take_unloaded();
        let Some(module) = module else {
            return LoaderSaid::default();
        };
        let loaded = module.native_loaded();
        // A program that holds native code says what part of it did not
        // load; one that holds none, why it holds none.
        let unloaded = match loaded {
            true => module.native_unloaded(),
            false => whole,
        };
        LoaderSaid::from(loaded, unloaded, crate::native::loader(compiled))
    }

    fn from(
        loaded: bool,
        unloaded: Option<crate::native::Unused>,
        loader: Option<crate::native::Loader>,
    ) -> LoaderSaid {
        let asked = loaded || unloaded.is_some();
        LoaderSaid {
            loaded,
            loader: loader.filter(|_| asked).map(|loader| loader.word),
            unloaded: unloaded.map(|why| why.to_string()),
        }
    }

    /// Into the record's `engine`: `loader`, and `unloaded` with the
    /// reason where some native code did not load.
    fn note(&self, engine: &mut Option<serde_json::Value>) {
        let Some(v) = engine else { return };
        if let Some(loader) = self.loader {
            v["loader"] = serde_json::json!(loader);
        }
        if let Some(why) = &self.unloaded {
            v["unloaded"] = serde_json::json!(why);
        }
    }
}

/// The line a run that found an entry leaves: the bodies in the tables
/// that were offered, what [`native_worked_line`] gives, the typed
/// entries' rows in those tables, what came of their unit
/// ([`unit_word`]), and last the resume points the give-up rule closed.
/// `refused` is 0 and `unit` is never `refused` in a run where nothing
/// is wrong: a warmed run is told from one that fell back by `steps`
/// above 0 and `entered` at least 1, or `unit=yes`, with `refused=0`.
/// `closed` above 0 says a body's guesses failed at a resume point until
/// the bytecode took it back: right in any run, and what a build from a
/// profile that lies is held to by cig-compile's differential suite.
///
/// Where machine code left calls to the VM, `carried` and how many follow it
/// ([`with_the_carried`]), and where the run's trials gave functions up (decision 0017),
/// `given_up` and how many.
///
/// A compiled program writes the same line ([`Ran`]).
fn stats_line(
    bodies: usize,
    (loaded, entered, steps, refused, closed): (bool, usize, u64, usize, usize),
    entries: usize,
    unit: &str,
) -> String {
    format!(
        "attached={bodies} loaded={} entered={entered} steps={steps} refused={refused} entries={entries} unit={unit} closed={closed}\n",
        if loaded { "yes" } else { "no" }
    )
}

/// `line`, and behind it the calls that the VM made for machine code, if there are any. Such
/// a call takes some hundred instructions more than one that machine code makes, and
/// nothing else that a run says shows it: cig-compile holds programs to none.
fn with_the_carried(line: String, held: Option<crate::vm::Worked>) -> String {
    match held.map_or(0, |worked| worked.carried) {
        0 => line,
        carried => format!("{} carried={carried}\n", line.trim_end()),
    }
}

/// A compiled program's run, which says what its native code did when
/// the run is over, by whatever way it ends: the line a warmed run
/// writes ([`stats_line`]), for a test process to read, and nothing
/// where none asked. Only a program that loaded native code writes one,
/// and it looks for `CIG_INTERNAL_NATIVE_STATS` before it reads what the
/// code did: a program with no native code, or none it loaded, pays for
/// the line with one look at a cell, and one that loaded some with that
/// look and the variable's.
///
/// In the line, `attached` is the bodies in the section's tables,
/// `loaded` is always `yes`, `entries` is the program's own typed
/// entries' rows, and `unit` is always `no`: a compiled program's typed
/// entries are in the section's one mapping and have no unit of their
/// own. The others read as a warmed run's.
struct Ran {
    module: std::rc::Rc<crate::vm::Program>,
}

impl Drop for Ran {
    fn drop(&mut self) {
        if !self.module.native_loaded() {
            return;
        }
        let Some(path) = stats_file() else {
            return;
        };
        let held = self.module.native_worked();
        let bodies = held.map_or(0, |worked| worked.bodies);
        let entries = held.map_or(0, |worked| worked.entries);
        let line = stats_line(bodies, native_worked_line(held), entries, unit_word(held));
        append_line(&path, &with_the_carried(line, held));
    }
}

/// What a run did with the entry it found, for a test process to read:
/// with `CIG_INTERNAL_NATIVE_STATS` set to a file, `line` is appended
/// there. The variable is looked up here, so only a run that found an
/// entry, or a compiled program that loaded native code ([`Ran`]), reads
/// it. Unset outside tests.
fn note_attached(line: &str) {
    if let Some(path) = stats_file() {
        append_line(&path, line);
    }
}

/// The file `CIG_INTERNAL_NATIVE_STATS` names, when it names one.
fn stats_file() -> Option<std::ffi::OsString> {
    std::env::var_os(NATIVE_STATS_ENV).filter(|path| !path.is_empty())
}

/// `line` appended to the file at `path`, made where there is none.
/// Nothing is said where it cannot be: the line is for tests, and a run
/// does what it did whether or not it was written.
fn append_line(path: &std::ffi::OsStr, line: &str) {
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(Path::new(path))
    {
        let _ = f.write_all(line.as_bytes());
    }
}

/// Give a script's kept module its native code, when the tin's native
/// cache has an entry for it (`cig cherry warm` made one): `hash` is the
/// kept module's own hash, read from the bytes `module` was opened from,
/// which the module cache's MAC covers.
///
/// A module with no entry costs the one `stat` that asks for it
/// ([`crate::burn::nativecache::find`]), and on a system cig has no
/// loader for ([`crate::native::KEEPS`]) not even that. Nothing else is
/// done before that answer: `CIG_NATIVE`, `CIG_INTERNAL_FEEDBACK` and
/// `CIG_VALIDATE` are read only by a run that found an entry.
///
/// The entry's head is read and checked before anything is offered
/// ([`crate::burn::nativecache::Found::head`]): its header, rows and
/// tables, and no byte of its code. A head that does not pass leaves the
/// module exactly as it was opened, so that run is the run of a script
/// with no entry. One that passes is offered through the door a stage `c`
/// program's section takes (`load_bytecode`): the tables are taken when
/// the run first asks for native code, and each body's code is read,
/// checked, sealed and mapped the first time a frame of its function is
/// on top, so a function the run never enters costs no read of its code.
/// The typed entries' code is one unit, loaded the same way the first
/// time a call finds a typed entry for the types of its arguments: a run
/// that makes no such call never reads it. Under `CIG_VALIDATE=1` the
/// unit and every body are loaded here, and the entry is taken whole or
/// not at all. Whatever stops a load, the run goes on with its bytecode
/// and says nothing: a body that does not load leaves its function on the
/// bytecode and the others as they are, a unit that does not load leaves
/// every function with a typed entry on its bytecode and the bodies as
/// they are, and an entry never stops a start, as a stage `c` program's
/// section can.
///
/// Only the run's own machine calls a typed entry of the cache. A
/// function a builtin calls back (`xs.map(f)`, a sort's key) runs on a
/// machine of its own until it returns: it enters bodies there, and a
/// typed function it calls runs its bytecode.
///
/// A run `CIG_INTERNAL_FEEDBACK` records attaches nothing, as one `cig
/// __feedback` records looks for nothing (the caller's part): a recording
/// is of the bytecode, and native code records nothing.
/// What the environment says of an entry that was found: it is attached
/// where native code is not turned off (`native`) and
/// `CIG_INTERNAL_FEEDBACK` does not record the run from its first
/// instruction (`recorded`).
fn attaches_by_env(native: bool, recorded: bool) -> bool {
    native && !recorded
}

/// A run looks for its kept module's native code: never a compiled
/// program's run (`compiled`), and never one `cig __feedback` records
/// (`command`).
fn may_attach_native(compiled: bool, command: bool) -> bool {
    !compiled && !command
}

fn attach_native(
    module: &std::rc::Rc<crate::vm::Program>,
    hash: Option<[u8; 32]>,
    timing: &mut Timing,
    config: &Config,
) -> Option<Attached> {
    // Where cig has no loader there is no entry to find, and a run asks
    // the file system nothing.
    if !crate::native::KEEPS {
        return None;
    }
    let hash = hash?;
    let found = crate::burn::nativecache::find(&hash)?;
    let recorded = crate::vm::feedback::steps_from_env().is_some();
    if !attaches_by_env(crate::program::native_by_env(), recorded) {
        return None;
    }
    if let Some(late) = late_by_env() {
        timing.on = false;
        return Some(Attached {
            module: std::rc::Rc::clone(module),
            bodies: 0,
            entries: 0,
            built: None,
            made_by: None,
            late: Some(late),
            slice: slice_by_env(),
            tries: tries_by_env(),
            to_try: None,
            began_on: None,
        });
    }
    // The script's runs decide whether it is used (decision 0012): this
    // one may be drawn to run without it, or it lost.
    let validates = crate::program::validate_by_env();
    if timing.on && !recorded && !validates {
        let times = || config.warm().asks();
        let choice = crate::burn::paces::choose(&hash, &found.build(), times);
        timing.choice = Some(choice);
        if choice.path == crate::pace::Path::Bytecode {
            return None;
        }
    }
    let (profile, maker) = found.built();
    let generator = found.generator().to_string();
    let mut to_try = None;
    let (bodies, entries, made_by) = match found.head() {
        Some(head) => {
            let held = (head.bodies(), head.entries());
            to_try = head.tries();
            module.offer_native(crate::native::Source::cached(head));
            crate::stdlib::json::lists_have_values();
            if validates {
                let _ = module.load_native();
            }
            (held.0, held.1, Some(generator))
        }
        None => (0, 0, None),
    };
    let built = made_by
        .is_some()
        .then_some(crate::vm::feedback::Built { profile, maker });
    // An entry that is not used says nothing of its pace.
    if built.is_none() {
        timing.choice = None;
    }
    Some(Attached {
        module: std::rc::Rc::clone(module),
        bodies,
        entries,
        built,
        made_by,
        late: None,
        slice: slice_by_env(),
        tries: tries_by_env(),
        to_try,
        began_on: None,
    })
}

/// A run's part in deciding which of its script's two paths is the faster
/// (decision 0012).
struct Timing {
    /// The run goes by what its script's runs decided: a `cig run` of a
    /// script, for real ([`goes_by_its_runs`]). Where they have not
    /// decided it is timed itself, but not with the `warm` setting off:
    /// then cig does nothing about a script's tiers that it has not done.
    /// No compiler is asked, no run is timed, nothing is written, and what
    /// was decided stands.
    on: bool,
    /// What it was told to do, where it found native code.
    choice: Option<crate::pace::Choice>,
    /// What it took, where the script ended as it should.
    took: Option<crate::pace::Sample>,
    /// How much longer it would have taken without its native code, where it had that off now
    /// and then ([`crate::vm::trying::longer_without`]).
    longer: Option<f64>,
    /// What a step took on the bytecode, until the run got its native code
    /// ([`crate::vm::asking::began_at`]).
    began_at: Option<f64>,
}

/// A run goes by what its script's runs decided: never a compiled
/// program's (`compiled`), whose code is its own; one `cig __feedback`
/// records (`command`); or a dry run (`dry`), whose burns do nothing and
/// take no time.
fn goes_by_its_runs(compiled: bool, command: bool, dry: bool) -> bool {
    !compiled && !command && !dry
}

impl Timing {
    /// The script has ended after `steps`, as it should (`ended`) or by an
    /// error. The clock is read by a run that is timed, and by one that
    /// took a sample (`sampled`), which may leave its time for a build to
    /// come; by no other.
    fn ends(&mut self, ended: bool, sampled: bool, steps: u64) {
        if let (Some(pace), true) = (self.began_at, ended) {
            // It was on both paths, and is no sample of either. By how it began it says what
            // all of it would have taken on the bytecode.
            self.took = crate::burn::paces::sample(steps).map(|run| run.at_a_pace(pace));
            return;
        }
        let asks = self.choice.map_or(sampled, |choice| choice.timed);
        if self.on && ended && asks {
            self.took = crate::burn::paces::sample(steps);
        }
    }

    /// What the run leaves of its time, last of all it does: its sample
    /// where it was timed; and where there was no native code, a sample
    /// of the bytecode when the run `left` something for a build to come.
    /// What cannot be kept is not kept, and fails no run.
    fn keep(&self, module: Option<[u8; 32]>, left: bool, config: &Config) {
        let (Some(module), Some(took)) = (module, self.took) else {
            return;
        };
        let _ = match self.choice {
            Some(choice) => {
                let by_parts = self.longer.map(|longer| took.without_native_code(longer));
                crate::burn::paces::add(&module, &choice, took, by_parts)
            }
            None if left && config.warm().asks() => crate::burn::paces::add_before(&module, took),
            None => Ok(()),
        };
    }
}

/// A run takes samples (decision 0004, sections 3 and 4): a `cig run` on
/// the VM of a script whose module is kept in the tin (the caller's part),
/// and never a compiled program's (`compiled`), one `cig __feedback`
/// records (`command`), one `CIG_INTERNAL_FEEDBACK` records from its first
/// instruction (`recorded`), a dry run (`dry`), whose burns return what
/// stands in for an answer, one with the setting off (`setting`), or one
/// with raised rights (`raised`), which reads and keeps no profile.
fn may_sample(
    compiled: bool,
    command: bool,
    recorded: bool,
    dry: bool,
    setting: bool,
    raised: bool,
) -> bool {
    !compiled && !command && !recorded && !dry && setting && !raised
}

fn run_script(
    ctx: &Ctx,
    args: super::RunArgs,
    chain: Option<String>,
    script: Script<'_>,
    compiled: Option<&crate::program::Opened>,
) -> i32 {
    let dry_run = args.dry_run;
    // Phases and counters, when asked for by flag or by CIG_TIMINGS_FD /
    // CIG_STATS_FD; otherwise nothing is read or written (see `timings`).
    let t = match crate::timings::Timings::from_run(args.timings.as_deref(), args.stats.as_deref())
    {
        Ok(t) => t,
        Err(e) => {
            let d = crate::diagnostics::usage(format!("--timings/--stats: {e}")).code("E800");
            report(ctx, &d, None, None);
            return exit::USAGE;
        }
    };
    let code = run_source_inner(ctx, args, chain, &script, compiled, &t);
    // The retention settings, once the run is recorded (#105); then the
    // disk budget (#149), which is off by default.
    let retain_t = t.start();
    if !dry_run {
        // Read anew: the script may have changed them.
        let config = Config::load();
        crate::cli::runs::keep_by_config(&config);
        crate::cli::runs::budget_in_background(&config);
    }
    t.end("retain", retain_t);
    t.finish();
    code
}

/// A script this run lowered itself ([`lower_now`]).
struct LoweredNow {
    /// Its module as the lowering loaded it to check it.
    module: std::rc::Rc<crate::vm::Program>,
    /// The hash of the module's bytes, which the module does not know.
    hash: Option<[u8; 32]>,
    /// The tin keeps those bytes for the next run.
    kept: bool,
}

/// Lower a checked script and keep its module under `keeps`, or why the
/// lowering does not take it, for the runs to come. `None` where it does not:
/// the run is the tree-walker's, and `chosen` says why.
///
/// A module that cannot be kept is lowered again next time; the run goes on
/// either way. A mark an earlier `auto` run left under the key is cleared: a
/// module beside a mark is the cleanup case the sweep handles.
fn lower_now(
    program: &crate::syntax::ast::Program,
    keeps: Option<&modcache::Key>,
    warned: bool,
    t: &crate::timings::Timings,
    timings: Option<&crate::timings::Timings>,
    chosen: &mut Chosen,
) -> Option<LoweredNow> {
    let refused = |reason: String| {
        if let Some(key) = keeps {
            if modcache::store_refusal(key, &reason).is_ok() {
                modcache::clear_seen(key);
            }
        }
        Some(reason)
    };
    match crate::lower::module_loaded_timed(program, "", timings) {
        Ok((bytes, module)) => {
            let mut kept = false;
            if let Some(key) = keeps {
                let keep_t = t.start();
                if modcache::store(key, &bytes, warned).is_ok() {
                    modcache::clear_seen(key);
                    kept = true;
                }
                t.end("compile-keep", keep_t);
            }
            chosen.module = Some("lowered");
            return Some(LoweredNow {
                hash: cig_bytecode::module_hash(&bytes),
                module,
                kept,
            });
        }
        Err(crate::lower::Failure::Refused(what)) => {
            chosen.why_tree = refused(format!("the lowering does not take it yet: {what}"));
        }
        Err(crate::lower::Failure::Internal(e)) => {
            chosen.why_tree = refused(format!("the lowering failed on it: {e}"));
        }
        Err(crate::lower::Failure::Crashed(e)) => {
            // The crash hook has said what broke and where its report is;
            // this says what happens to the run.
            eprintln!("  = the lowering is what crashed: this run goes on, on the tree-walker");
            chosen.why_tree = Some(format!("the lowering crashed on it: {e}"));
        }
    }
    None
}

/// What lowering takes, in the processor's cycles for each byte of a script
/// (counted for scripts of 5 to 370 kB), and what a step takes on the
/// tree-walker: 156 over the 25 benchmark programs all together, 186 in the
/// median one.
const LOWERING_A_BYTE: u64 = 450;
const A_WALKED_STEP: u64 = 170;

/// The steps after which a run on the tree-walker looks whether it starts over
/// on the VM (decision 0016), for a script of `bytes`: when it has taken twice
/// as long as lowering the script will.
///
/// A run that ends before pays nothing for the possibility, and most do. One
/// that ends just after pays three quarters of its time. From four times what
/// the lowering takes on it is the faster way, and three to four times as fast
/// in the end.
fn looks_after(bytes: usize) -> u64 {
    let bytes = u64::try_from(bytes).unwrap_or(u64::MAX);
    bytes.saturating_mul(2 * LOWERING_A_BYTE) / A_WALKED_STEP
}

/// What a script's engine choice came to, for the run's record.
#[derive(Default)]
struct Chosen {
    /// The run asked for the VM.
    asked_vm: bool,
    /// Where the VM's module came from: `cached` (the tin) or `lowered`
    /// (by this run).
    module: Option<&'static str>,
    /// Ran on the tree-walker: why. `asked_vm` says whether the user
    /// asked for the VM or `auto` fell back from a cached refusal.
    why_tree: Option<String>,
    /// The run began on the tree-walker and started over on the VM after so
    /// many steps.
    over: Option<u64>,
}

impl Chosen {
    /// The record's `engine`: which engine ran, where its module came
    /// from, and why the tree-walker ran a script that asked for the VM
    /// or that `auto` had a cached refusal for. A compiled program's
    /// engine is its stage's and its module its own. `made_by` is what made
    /// the native code the run was given, where it was given some.
    fn note(
        &self,
        on_vm: bool,
        compiled: bool,
        made_by: Option<&str>,
    ) -> Option<serde_json::Value> {
        let mut v = serde_json::json!({ "engine": if on_vm { "vm" } else { "tree" } });
        if !compiled {
            if let (true, Some(from)) = (on_vm, self.module) {
                v["module"] = serde_json::json!(from);
            }
            if let Some(steps) = self.over {
                v["started_over"] = serde_json::json!(steps);
            }
            if !on_vm {
                if self.asked_vm {
                    v["asked"] = serde_json::json!("vm");
                    v["why"] = serde_json::json!(self.why_tree.as_deref().unwrap_or("no module"));
                } else if let Some(why) = &self.why_tree {
                    v["why"] = serde_json::json!(why);
                }
            }
        }
        if let Some(made_by) = made_by {
            v["native"] = serde_json::json!(made_by);
        }
        Some(v)
    }
}

/// `cig __lower <script>` reaches the lowering through this: it reads
/// the script, parses and checks it, and keeps the module (or a refusal)
/// in `modcache` under the same key `cig run --engine vm` keyed it
/// under. Nothing is burned, no run record is written, no ledger line is
/// added. The script is read with [`ScriptText::read`], not
/// [`read_script`], so no diagnostic is printed and no doctor is run:
/// nothing is written to a parent's stdio.
///
/// The marker is taken with `create_new` before anything else, so twenty
/// first runs that spawn one of these at once keep one module and leave
/// no leftover marker: the other nineteen find the marker there and
/// exit. A lowering refusal is kept too so a later run under `auto`
/// picks the tree-walker without starting another subprocess.
///
/// The exit code is always 0: a `__lower` whose work could not be done
/// is a run that will meet the same the next time, and nothing reads
/// this exit code anyway (the parent never waits for it under `on`, and
/// only reads its status under `wait`, where failure to lower is
/// correctly represented by an unchanged cache).
pub fn internal_lower(file: &std::path::Path, background: bool) -> i32 {
    // Where nobody waits for this process (the run that left it behind
    // said so), it steps out of every other's way first, before it reads
    // anything (#290).
    if background {
        let_go();
        give_way();
        name_self();
    }
    // A path that is not a regular file (a device, a pipe, a process
    // substitution): keeping a module for its one-time read would give a
    // later run the wrong module. Nothing to do. `fs::metadata` (not
    // `symlink_metadata`) follows a link, so a script reached through
    // `~/bin/x.cig` as a link still has its module made.
    // The path is asked before the open: a named pipe nobody writes to
    // would never open.
    if !is_regular_file(file) {
        return exit::OK;
    }
    match ScriptText::read(file) {
        Ok(script) => lower_read(&script),
        Err(_) => exit::OK,
    }
}

/// [`internal_lower`] of a script this process has read already (`cig
/// cherry warm` keeps the module of the text it checked): the same claim,
/// keep and clearing of the mark, with no second read. What the open file
/// said is asked again here: a path that became a stream between the look
/// and the open keeps nothing.
pub(crate) fn lower_read(script: &ScriptText) -> i32 {
    if script.once() {
        return exit::OK;
    }
    let (file, source) = (script.path(), script.text());
    let sha = sha256(source);
    let key = crate::burn::modcache::key_for(&sha);
    let Some(_lock) = crate::burn::modcache::claim_lowering(&key) else {
        // Someone else has the marker: one lowering at a time per script.
        return exit::OK;
    };
    keep_lowered(file, source, &key);
    // The first-sighting mark is spent by this attempt, whatever came of
    // it. Where a module or a refusal is kept, the next run finds that
    // under the same key and reads no mark. Where nothing could be kept
    // (a tin with no room, say), the script is unseen again: its next
    // run leaves a mark and the one after starts a lowering, so a tin
    // that cannot keep a module does not have a process started for it
    // on every run. The mark goes before the marker does (`_lock` is
    // dropped after this), and after the entry is in place.
    crate::burn::modcache::clear_seen(&key);
    // Nobody waits for this process: where the run index has grown past
    // twice its fresh size, its superseded lines go here (#299), so that
    // no run a user waits for rewrites it.
    let _ = crate::burn::runs_index::compact_if_grown();
    exit::OK
}

/// The work of `cig __lower` once it holds the marker for `key`: keep a
/// module for the script, or the reason there is none.
fn keep_lowered(file: &std::path::Path, source: &str, key: &crate::burn::modcache::Key) {
    // If a healthy module or a refusal for this build is already there
    // (for example, a `--engine vm` run just before the spawn), do no
    // work. A module whose body is damaged is detected by `vm::open`
    // (the MAC covers the header, not the body): treat such an entry as
    // absent so the fresh lowering below overwrites it.
    match crate::burn::modcache::lookup(key) {
        Some(crate::burn::modcache::Hit::Refused { .. }) => return,
        Some(crate::burn::modcache::Hit::Module { module, .. }) => {
            if crate::vm::open(module).is_ok() {
                return;
            }
            // The body does not open: the entry heals below.
        }
        None => {}
    }
    let Ok(program) = parse(source) else {
        return;
    };
    let rep = check::check(&program, &[]);
    if !rep.ok() {
        // A script that does not check is a run that will say so when the
        // tree-walker tries it; nothing is cached.
        return;
    }
    // `warned` is set the same way `cig run` sets it: the check's own
    // warnings and, when the pin lives in the script's own bytes, its
    // warnings too. One function so the two paths cannot drift.
    let warned = lowered_warned(file, source, &program, &rep);
    match crate::lower::module_loaded(&program, "") {
        Ok((bytes, _loaded)) => {
            let _ = crate::burn::modcache::store(key, &bytes, warned);
        }
        Err(crate::lower::Failure::Refused(what)) => {
            let _ = crate::burn::modcache::store_refusal(
                key,
                &format!("the lowering does not take it yet: {what}"),
            );
        }
        Err(crate::lower::Failure::Internal(e)) => {
            let _ = crate::burn::modcache::store_refusal(
                key,
                &format!("the lowering failed on it: {e}"),
            );
        }
        Err(crate::lower::Failure::Crashed(e)) => {
            // The crash hook has said what broke and where its report
            // is. A crash becomes a refusal for this build: nothing on
            // `auto` starts another child until the script or cig
            // changes, so a reproducible panic does not cost a report
            // on every run.
            let _ = crate::burn::modcache::store_refusal(
                key,
                &format!("the lowering crashed on it: {e}"),
            );
        }
    }
}

/// Was this script's check noisy enough that a later run has something
/// to say again? The script's own check warnings, and, when the pin is
/// the script's own header line, its warnings too. Shared by `cig run
/// --engine vm` and `cig __lower` so the two paths cannot drift (an
/// in-script pin that warned had its warning said on run 1 and not on
/// run 2 before this helper was pulled out).
fn lowered_warned(
    file: &std::path::Path,
    source: &str,
    program: &Program,
    rep: &check::Report,
) -> bool {
    if !rep.warnings.is_empty() {
        return true;
    }
    let pin = pin::pin_for(file, source).ok().flatten();
    let pin_in_script = !matches!(
        pin.as_ref().map(|p| &p.source),
        Some(pin::Source::VersionFile(_))
    );
    let name = file.to_string_lossy().to_string();
    let pinned = pin_warnings(program, pin.as_ref(), &name);
    pin_in_script && !pinned.is_empty()
}

/// Close every descriptor above the three standard streams: the first
/// thing a process does that a run left behind and nobody waits for.
/// Whatever the run's caller had open (a lock held by `flock -n 9 cig
/// run job.cig` from a job scheduler, a test harness's pipe on
/// descriptor 3), the run inherited, and so did its child; the caller's
/// lock stayed held, and its pipe open, for as long as the child worked.
/// The child uses none of them: it was started with its standard streams
/// on the null device and nothing else of its own.
///
/// In the child, and not between `fork` and `exec` in the run: the run
/// starts it by `posix_spawn`, which a closure there would turn into a
/// `fork` of a process as large as the run has become.
///
/// One call where the kernel has it (`close_range`, Linux 5.9); where it
/// has not, the open descriptors are read from the system's list of them
/// and closed one by one.
///
/// **On Windows** a process is handed every handle of its starter's that
/// may be inherited, and a run's own three streams are such handles
/// where whoever started the run reads them: a pipe that a program holds
/// until it has read the run's last byte. The standard library starts a
/// process no other way. So the run says which handles its three streams
/// are ([`LET_GO_ENV`], set by [`prepare_detached`]), and the process it
/// left behind closes those of them it was handed, which are the ones
/// that may be inherited and are not its own three streams. What else a
/// run's starter left open for inheriting is not known to the run and
/// stays open.
fn let_go() {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: `close_range` takes three integers and closes
        // descriptors this process inherited and has no handle for; it
        // touches no memory.
        let closed = unsafe {
            libc::syscall(
                libc::SYS_close_range,
                3 as libc::c_long,
                libc::c_uint::MAX as libc::c_long,
                0 as libc::c_long,
            )
        };
        if closed == 0 {
            return;
        }
    }
    #[cfg(unix)]
    {
        let list = match cfg!(target_os = "linux") {
            true => "/proc/self/fd",
            false => "/dev/fd",
        };
        // Listed whole first: the list is read through a descriptor of
        // its own, which is closed again before any other is.
        let open: Vec<libc::c_int> = std::fs::read_dir(list)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
            .filter(|fd| *fd > 2)
            .collect();
        for fd in open {
            // SAFETY: a descriptor above the standard three that this
            // process was handed and holds no handle for; one that is
            // closed already (the list's own) says so and nothing else.
            let _ = unsafe { libc::close(fd) };
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::{
            CloseHandle, GetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT,
        };
        let said = std::env::var(LET_GO_ENV).unwrap_or_default();
        std::env::remove_var(LET_GO_ENV);
        let own = [
            std::io::stdin().as_raw_handle(),
            std::io::stdout().as_raw_handle(),
            std::io::stderr().as_raw_handle(),
        ];
        for handle in handles_said(&said) {
            let handle = handle as HANDLE;
            if own.contains(&handle) {
                continue;
            }
            let mut flags = 0u32;
            // SAFETY: the first call writes one word, which lives on this
            // stack through it, or says that the value is no handle here.
            // The second closes a handle this process was handed by its
            // starter and uses nowhere: one that may be inherited is not
            // one this process opened, since it opens none that way.
            unsafe {
                if GetHandleInformation(handle, &mut flags) != 0 && flags & HANDLE_FLAG_INHERIT != 0
                {
                    let _ = CloseHandle(handle);
                }
            }
        }
    }
}

/// The variable a run sets for a process it leaves behind on Windows: the
/// handles of the run's own three streams that may be inherited, in
/// hexadecimal with commas between ([`let_go`]). Only such a process reads
/// it, and takes it out of its own environment.
#[cfg(any(test, windows))]
const LET_GO_ENV: &str = "CIG_INTERNAL_LET_GO";

/// The handles [`LET_GO_ENV`] names: every part that is a hexadecimal
/// number and not zero. What is no number names nothing.
#[cfg(any(test, windows))]
fn handles_said(said: &str) -> Vec<usize> {
    said.split(',')
        .filter_map(|part| usize::from_str_radix(part.trim(), 16).ok())
        .filter(|handle| *handle != 0)
        .collect()
}

/// What a run puts into [`LET_GO_ENV`]: those of its three streams'
/// handles that a process it starts is handed.
#[cfg(windows)]
fn own_streams() -> String {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{GetHandleInformation, HANDLE_FLAG_INHERIT};
    let streams = [
        std::io::stdin().as_raw_handle(),
        std::io::stdout().as_raw_handle(),
        std::io::stderr().as_raw_handle(),
    ];
    let mut said: Vec<String> = Vec::new();
    for handle in streams {
        let mut flags = 0u32;
        // Neither no handle nor the value that stands for none.
        if handle.is_null() || handle as isize == -1 {
            continue;
        }
        // SAFETY: the call writes one word, which lives on this stack
        // through it, or says that the value is no handle.
        let read = unsafe { GetHandleInformation(handle, &mut flags) };
        if read != 0 && flags & HANDLE_FLAG_INHERIT != 0 {
            said.push(format!("{:x}", handle as usize));
        }
    }
    said.sort();
    said.dedup();
    said.join(",")
}

/// Take the lowest priority the system has for a user's process: what a
/// process nobody waits for does first, before it reads anything, so
/// that the next run of anything does not wait behind it (#290: on one
/// CPU a run started right after another waited behind that one's
/// lowering). On Unix the niceness goes to 19; on Linux the scheduling
/// class is the idle one besides, which runs only when nothing else
/// wants the CPU. macOS has no idle class: there the process puts itself
/// in the background state (`PRIO_DARWIN_BG`), in which the system gives
/// it the lowest priority and throttles what it reads and writes on the
/// disk, which a thread's quality-of-service class would do for one
/// thread and for no process it starts. On Windows it takes the idle
/// priority class, the lowest there is, whose threads run when no thread
/// of a higher class wants the processor. Each is a hint: where the
/// system refuses one, the process goes on as it was. Whatever this
/// process starts afterwards (`cig-cherry`, for `cig cherry __warm`)
/// inherits them: on Windows a process started by one of the idle class
/// is of the idle class, and the job the compiler is put into holds it
/// there ([`start_in_job`]).
///
/// It is the process's own act, on itself: the run that started it set
/// nothing, in itself or between `fork` and `exec`: it says only that
/// nobody waits (`--background`), which it alone knows. A process
/// somebody waits for (`auto_lower = wait`, `warm = wait`, a command a
/// person or a test typed) is not told so and does not call this: on
/// a busy machine an idle-class process may not run for a long time, and
/// the one who waits would wait with it.
///
/// On Linux both are asked of the kernel by number (`syscall`), which
/// this binary calls already: a C library function it did not call
/// before is one more address settled at every start of every `cig`,
/// and no start but this command's has any use for these two.
pub(crate) fn give_way() {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: `setpriority` takes three integers and changes nothing
        // but the calling thread's niceness; `sched_setscheduler` takes
        // two and a pointer to a priority, which is zero for the idle
        // class and lives through the call. Each says so or fails.
        unsafe {
            // A word of a system call, whatever type a C library gives
            // the constant (and a `long` is 32 bits on 32-bit ARM).
            let which = libc::PRIO_PROCESS as libc::c_long;
            let (this, lowest): (libc::c_long, libc::c_long) = (0, 19);
            let _ = libc::syscall(libc::SYS_setpriority, which, this, lowest);
            let idle: libc::c_int = 0;
            let _ = libc::syscall(
                libc::SYS_sched_setscheduler,
                this,
                libc::c_long::from(libc::SCHED_IDLE),
                std::ptr::from_ref(&idle),
            );
        }
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        // SAFETY: `setpriority` takes three integers, changes nothing but
        // this process's niceness, and says so or fails.
        let _ = unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 19) };
    }
    #[cfg(target_os = "macos")]
    {
        // SAFETY: the same call with the system's own `which`, for this
        // process: it changes its background state and nothing else.
        let _ = unsafe { libc::setpriority(libc::PRIO_DARWIN_PROCESS, 0, libc::PRIO_DARWIN_BG) };
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{
            GetCurrentProcess, SetPriorityClass, IDLE_PRIORITY_CLASS,
        };
        // SAFETY: the call takes the handle that always stands for this
        // process and a number, changes this process's priority class and
        // nothing else, and says so or fails.
        let _ = unsafe { SetPriorityClass(GetCurrentProcess(), IDLE_PRIORITY_CLASS) };
    }
}

/// Somewhere in its text the script sleeps, whatever its length.
fn sleeps(text: &str) -> bool {
    text.contains("time.sleep_ms")
}

/// Whether the compiler that a run of `script` asks while it goes on keeps an ordinary
/// priority until the run is over. The run asks this of itself, and so does the process it
/// starts.
///
/// The run is waiting for it: until the machine code is there it takes ten or thirty times
/// as long. A process that gives way to everything runs where nobody else wants the
/// processor, and on a busy machine that is never. So the compiler gets its turn like the
/// run itself, for the tens of milliseconds that it takes. Where a script sleeps, as a game
/// does between two frames, it gets that turn by itself, and no frame comes late for it
/// (decision 0015).
fn is_waited_for(script: &std::path::Path) -> bool {
    cfg!(unix) && std::fs::read_to_string(script).is_ok_and(|text| !sleeps(&text))
}

/// Whether this process has one processor and no more: the machine has one, it was put on
/// one, or its container's share is no larger. Asked where a system has niceness.
///
/// A process of the idle class runs where nobody else wants the processor. With one
/// processor and a script that computes that's never: the compiler which the run asked
/// got its turn when the run was over, and a first run was as slow as one without a
/// compiler (#388: 0.39 s where two processors take 0.11). So the compiler shares the
/// processor there ([`is_waited_for`]). That costs the run what the compile takes, and a run
/// asks when it has taken as long as that already (decision 0015, section 2): whenever it
/// ends, it's never twice as long for it.
fn on_one_processor() -> bool {
    cfg!(unix) && std::thread::available_parallelism().is_ok_and(|n| n.get() == 1)
}

/// The processes that share the processors with this run, by their numbers, each for as long as
/// the number is its own ([`shared_until_over`]): the one that was asked last, and the one before
/// it where that's at its end still. Each leads a process group.
#[cfg(unix)]
static SHARES: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());

/// The run is over: whoever shares its processor, with all it started, has the lowest niceness
/// from here on. Nobody waits for that work now, and nobody is to wait behind it.
fn nobody_shares_any_more() {
    #[cfg(unix)]
    {
        // Held until the call is made: the number stays its own for as long.
        let Ok(shares) = SHARES.lock() else { return };
        let lowest = 19;
        for leader in shares.iter() {
            // SAFETY: `setpriority` takes three integers, and changes nothing but the niceness
            // of the processes of a group, which a child of this process leads.
            #[cfg(target_os = "linux")]
            let _ = unsafe {
                // By number, and in the types a C library leaves open, as in `give_way`.
                let which = libc::PRIO_PGRP as libc::c_long;
                let lowest: libc::c_long = lowest;
                libc::syscall(
                    libc::SYS_setpriority,
                    which,
                    *leader as libc::c_long,
                    lowest,
                )
            };
            // SAFETY: the same call by its name.
            #[cfg(not(target_os = "linux"))]
            let _ = unsafe { libc::setpriority(libc::PRIO_PGRP, *leader as _, lowest) };
        }
        drop(shares);
    }
}

/// Wait until `child` is over, which shares this run's one processor until then. `meanwhile` is
/// done behind its start.
///
/// A process that has ended keeps its number until somebody waits for it. So it's waited for
/// in two goes: first until it has ended and no more, then its number leaves [`SHARES`], and
/// then it goes. Nobody ever finds another's number there.
#[cfg(unix)]
fn shared_until_over(child: &mut std::process::Child, meanwhile: impl FnOnce()) {
    let id = child.id();
    if let Ok(mut shares) = SHARES.lock() {
        shares.push(id);
    }
    meanwhile();
    let look = libc::WEXITED | libc::WNOWAIT;
    // SAFETY: `waitid` writes one record, which lives on this stack through the call (all zeros
    // are one of it), and with `WNOWAIT` it leaves the process as it is. A call that fails or
    // is cut short leaves the wait to the one below, and the number goes a little early.
    unsafe {
        let mut record: libc::siginfo_t = std::mem::zeroed();
        #[cfg(target_os = "linux")]
        let _ = libc::syscall(
            libc::SYS_waitid,
            libc::P_PID as libc::c_long,
            child.id() as libc::c_long,
            std::ptr::from_mut(&mut record),
            look as libc::c_long,
            std::ptr::null_mut::<libc::c_void>(),
        );
        #[cfg(not(target_os = "linux"))]
        let _ = libc::waitid(libc::P_PID, child.id() as _, &mut record, look);
    }
    if let Ok(mut shares) = SHARES.lock() {
        shares.retain(|one| *one != id);
    }
    let _ = child.wait();
}

/// No other system shares ([`on_one_processor`]).
#[cfg(not(unix))]
fn shared_until_over(child: &mut std::process::Child, meanwhile: impl FnOnce()) {
    meanwhile();
    let _ = child.wait();
}

/// Have the process `child`, just started in the background, give way to
/// everything else, as it has itself give way when it gets that far
/// ([`give_way`]): set on it from here, by its process id, the moment the
/// run that started it has the CPU again.
///
/// On one CPU that is what lets the run finish. A process is loaded and
/// started before it can set anything itself, 0.6 ms that the exit of the
/// run that left it behind waited for (#290).
fn have_it_give_way(child: u32) {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: `sched_setscheduler` takes two integers and a pointer
        // to a priority, which is zero for the idle class and lives
        // through the call, for a process this one started and has not
        // reaped. It says so or fails.
        unsafe {
            let idle: libc::c_int = 0;
            let _ = libc::syscall(
                libc::SYS_sched_setscheduler,
                child as libc::c_long,
                libc::c_long::from(libc::SCHED_IDLE),
                std::ptr::from_ref(&idle),
            );
        }
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        // SAFETY: `setpriority` takes three integers, changes nothing but
        // that process's niceness, and says so or fails.
        let _ = unsafe { libc::setpriority(libc::PRIO_PROCESS, child as _, 19) };
    }
    #[cfg(target_os = "macos")]
    {
        // SAFETY: the same call with the system's own `which`, for a
        // process this one started: it changes that process's background
        // state and nothing else.
        let _ = unsafe {
            libc::setpriority(libc::PRIO_DARWIN_PROCESS, child as _, libc::PRIO_DARWIN_BG)
        };
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{
            OpenProcess, SetPriorityClass, IDLE_PRIORITY_CLASS, PROCESS_SET_INFORMATION,
        };
        // SAFETY: the process is one this one started and still holds its
        // own handle of, so the id is that process's and no other's. The
        // handle asked for here may set its priority class and nothing
        // else, and is closed again before this returns.
        unsafe {
            let process = OpenProcess(PROCESS_SET_INFORMATION, 0, child);
            if !process.is_null() {
                let _ = SetPriorityClass(process, IDLE_PRIORITY_CLASS);
                let _ = CloseHandle(process);
            }
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = child;
    }
}

/// Start a process by `start` and hold it to `seconds` of its own
/// processor time, on Windows: a job with that limit is made first, the
/// process is started, and it is put into the job by the handle its
/// starter holds of it. It is the kernel's limit, as on Linux and macOS:
/// at it the system ends the process, with the status
/// `STATUS_QUOTA_EXCEEDED` (0xC0000044).
///
/// **It holds when the starter is gone.** A job lives for as long as a
/// process is in it. This function closes its own handle of the job as
/// soon as the process is in, and the job is not one that ends its
/// processes when its last handle closes
/// (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` is not set): a compiler whose
/// `cig` was killed goes on to its limit and ends there. The job has no
/// name and its handle is not inherited, so nothing else can open it.
///
/// **The one who asks is in no job.** A process never leaves a job, and
/// the one that asks for a compiler is not always one that ends right
/// after: `cig cherry why` in a person's terminal is one, and a test
/// program that asks for many compilers is another. So the limit is put
/// on what was started, as Linux puts its limit on the compiler by its
/// id ([`limit_cpu`]), and is `seconds` with nothing added.
///
/// **What that gives up** is the moment between the start and the job, as
/// on Linux: a starter that is killed inside it leaves a process under no
/// limit. The job is made before the start, so that where none can be
/// made nothing is started; and a process that cannot be put into it is
/// ended again.
///
/// **The job holds the priority class as well,** where this process has
/// given way ([`give_way`]): what is started is of the idle class by its
/// start, and in the job it cannot raise itself out of it. A process that
/// somebody waits for has not given way, and its job holds the time alone.
///
/// What a job counts is time in user mode, which is where a compiler
/// works; the system looks at it every few seconds, so a process is ended
/// a little after its limit and not at it. Where the starter is in a job
/// already, that job's limits hold as well: the system holds a process to
/// every job around it.
#[cfg(windows)]
pub(crate) fn start_in_job(
    seconds: u64,
    start: impl FnOnce() -> std::io::Result<std::process::Child>,
) -> Result<std::process::Child, NotInJob> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectBasicLimitInformation,
        SetInformationJobObject, JOBOBJECT_BASIC_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_PRIORITY_CLASS, JOB_OBJECT_LIMIT_PROCESS_TIME,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetPriorityClass, IDLE_PRIORITY_CLASS,
    };
    let failed = std::io::Error::last_os_error;
    // SAFETY: the call takes the handle that always stands for this
    // process and reads its priority class.
    let gave_way = unsafe { GetPriorityClass(GetCurrentProcess()) } == IDLE_PRIORITY_CLASS;
    let mut limit = JOBOBJECT_BASIC_LIMIT_INFORMATION {
        PerProcessUserTimeLimit: job_limit(seconds),
        LimitFlags: JOB_OBJECT_LIMIT_PROCESS_TIME,
        ..Default::default()
    };
    if gave_way {
        limit.LimitFlags |= JOB_OBJECT_LIMIT_PRIORITY_CLASS;
        limit.PriorityClass = IDLE_PRIORITY_CLASS;
    }
    // SAFETY: no attributes and no name: a job nobody else can open, with
    // a handle that is not inherited.
    let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if job.is_null() {
        return Err(NotInJob::Job(failed()));
    }
    let len = std::mem::size_of::<JOBOBJECT_BASIC_LIMIT_INFORMATION>() as u32;
    // SAFETY: the call reads `len` bytes of the structure, which lives on
    // this stack through it, for the job just made.
    let set = unsafe {
        SetInformationJobObject(
            job,
            JobObjectBasicLimitInformation,
            std::ptr::from_ref(&limit).cast(),
            len,
        )
    };
    // The job is this function's alone, and its handle is closed on each
    // way out of here.
    // SAFETY: a handle this function made and nothing else holds; the
    // closure is called once on each way out.
    let close = || unsafe { CloseHandle(job) };
    if set == 0 {
        let why = failed();
        let _ = close();
        return Err(NotInJob::Job(why));
    }
    // The limit is there: now the start, and the process into the job.
    let mut child = match start() {
        Ok(child) => child,
        Err(why) => {
            let _ = close();
            return Err(NotInJob::Start(why));
        }
    };
    // SAFETY: the job is the one just made, and the process handle is the
    // one `child` holds, which is open for as long as `child` lives.
    let put = unsafe { AssignProcessToJobObject(job, child.as_raw_handle() as _) };
    let why = failed();
    let _ = close();
    if put == 0 {
        // A process that has ended by itself cannot be put into a job, and
        // needs no limit any more.
        if matches!(child.try_wait(), Ok(Some(_))) {
            return Ok(child);
        }
        // Under no limit: it is ended.
        let _ = child.kill();
        let _ = child.wait();
        return Err(NotInJob::Job(why));
    }
    Ok(child)
}

/// Why [`start_in_job`] has no process to give.
#[cfg(windows)]
#[derive(Debug)]
pub(crate) enum NotInJob {
    /// The start itself failed, with the system's reason.
    Start(std::io::Error),
    /// No job could be made, or what was started could not be put into it
    /// and was ended: nothing runs. Whoever asked may ask again.
    Job(std::io::Error),
}

/// What a process on Windows was started as, read by itself: for the
/// test in which a compiler says so (`crate::cherry`).
#[cfg(all(test, windows))]
#[derive(Debug)]
pub(crate) struct StartedAs {
    /// Its priority class.
    pub(crate) class: u32,
    /// Its class after it asked for the normal one.
    pub(crate) raised: u32,
    /// The limits of the job it is in ([`own_job`]).
    pub(crate) job: Result<(u32, u32, i64), String>,
    /// It has a console with a window that is shown.
    pub(crate) window: bool,
}

#[cfg(all(test, windows))]
#[link(name = "kernel32")]
extern "system" {
    fn GetConsoleWindow() -> *mut std::ffi::c_void;
}

#[cfg(all(test, windows))]
#[link(name = "user32")]
extern "system" {
    fn IsWindowVisible(window: *mut std::ffi::c_void) -> i32;
}

/// The limits of the job this process is in: the flags, the priority
/// class and the limit on a process's time in user mode, in ten
/// millionths of a second. `Err` where it is in none. It changes nothing.
#[cfg(all(test, windows))]
pub(crate) fn own_job() -> Result<(u32, u32, i64), String> {
    use windows_sys::Win32::System::JobObjects::{
        JobObjectExtendedLimitInformation, QueryInformationJobObject,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    };
    // SAFETY: zeroes are a value of the structure, which holds integers.
    // The call reads the limits of this process's own job (no job named)
    // into it, and it lives on this stack through the call.
    let (read, limits) = unsafe {
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        let read = QueryInformationJobObject(
            std::ptr::null_mut(),
            JobObjectExtendedLimitInformation,
            std::ptr::from_mut(&mut limits).cast(),
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            std::ptr::null_mut(),
        );
        (read, limits.BasicLimitInformation)
    };
    match read {
        0 => Err(std::io::Error::last_os_error().to_string()),
        _ => Ok((
            limits.LimitFlags,
            limits.PriorityClass,
            limits.PerProcessUserTimeLimit,
        )),
    }
}

/// Wait until this process is in a job that limits a process's time, for
/// `most` at the longest: a process is put into its job a moment after it
/// is started ([`start_in_job`]), and one that looks at once looks too
/// early.
#[cfg(all(test, windows))]
pub(crate) fn in_its_job_within(most: std::time::Duration) -> bool {
    use windows_sys::Win32::System::JobObjects::JOB_OBJECT_LIMIT_PROCESS_TIME;
    let began = std::time::Instant::now();
    loop {
        if own_job().is_ok_and(|(flags, ..)| flags & JOB_OBJECT_LIMIT_PROCESS_TIME != 0) {
            return true;
        }
        if began.elapsed() > most {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// [`StartedAs`] of this process. It asks for the normal priority class
/// on the way, to say whether it got it.
#[cfg(all(test, windows))]
pub(crate) fn started_as() -> StartedAs {
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetPriorityClass, SetPriorityClass, NORMAL_PRIORITY_CLASS,
    };
    let job = own_job();
    // SAFETY: the calls read this process's own priority class, ask for
    // another, and read one bit of its console's window, where it has
    // one; none takes a pointer.
    unsafe {
        let own = GetCurrentProcess();
        let class = GetPriorityClass(own);
        let _ = SetPriorityClass(own, NORMAL_PRIORITY_CLASS);
        let raised = GetPriorityClass(own);
        let window = GetConsoleWindow();
        StartedAs {
            class,
            raised,
            job,
            window: !window.is_null() && IsWindowVisible(window) != 0,
        }
    }
}

/// The limit [`start_in_job`] sets, in the system's unit of a ten
/// millionth of a second.
#[cfg(any(test, windows))]
fn job_limit(seconds: u64) -> i64 {
    i64::try_from(seconds.saturating_mul(10_000_000)).unwrap_or(i64::MAX)
}

/// Start a process by `start` that is held to `seconds` of its own CPU
/// time, on macOS, where a limit cannot be set on another process by its
/// id ([`limit_cpu`] is Linux's). This process sets its own soft limit
/// (`RLIMIT_CPU`) to what it has used so far and `seconds` more, starts
/// the other, and has its old limit back: what is started has a copy of
/// the limit from its start on, and begins at nothing. So a compiler has
/// `seconds` and what its starter had used, which for a process that asks
/// a compiler is milliseconds.
///
/// It is the kernel's limit, as on Linux: it holds when the starter is
/// gone, and a compiler that is given no CPU does not run out of it. At
/// the limit the kernel sends `SIGXCPU`.
///
/// The limit this process came with is never passed: what somebody set
/// for it (`ulimit -t`) stays the most the compiler gets. One start at a
/// time: a second one would take the first one's limit for the old one.
#[cfg(target_os = "macos")]
pub(crate) fn start_within<T>(seconds: u64, start: impl FnOnce() -> T) -> T {
    use std::sync::Mutex;
    static ONE: Mutex<()> = Mutex::new(());
    let _alone = ONE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut was = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: zeroes are a value of the structure, which holds integers.
    let mut used: libc::rusage = unsafe { std::mem::zeroed() };
    // SAFETY: each call writes its structure, which lives on this stack
    // through it, or says that it did not.
    let known = unsafe {
        libc::getrlimit(libc::RLIMIT_CPU, &mut was) == 0
            && libc::getrusage(libc::RUSAGE_SELF, &mut used) == 0
    };
    if !known {
        return start();
    }
    let limit = libc::rlimit {
        rlim_cur: own_limit(
            (used.ru_utime.tv_sec, used.ru_stime.tv_sec),
            seconds,
            (was.rlim_cur, was.rlim_max),
        ),
        rlim_max: was.rlim_max,
    };
    // SAFETY: `setrlimit` reads the two words of the structure, which
    // lives on this stack through the call, and changes this process's
    // limit or says that it did not.
    let _ = unsafe { libc::setrlimit(libc::RLIMIT_CPU, &limit) };
    let started = start();
    // SAFETY: as above. A soft limit may be raised as far as the hard one,
    // which was not touched.
    let _ = unsafe { libc::setrlimit(libc::RLIMIT_CPU, &was) };
    started
}

/// The soft limit [`start_within`] sets: the whole seconds the process
/// has `used` as the system counts them (its own and the system's for
/// it), two more for the parts of a second that were cut off, and
/// `seconds`; never more than the limit that was there before or than
/// the hard one (`most`).
#[cfg(any(test, target_os = "macos"))]
fn own_limit(used: (i64, i64), seconds: u64, most: (u64, u64)) -> u64 {
    let whole = |t: i64| u64::try_from(t).unwrap_or(0);
    let wanted = whole(used.0)
        .saturating_add(whole(used.1))
        .saturating_add(2)
        .saturating_add(seconds);
    wanted.min(most.0).min(most.1)
}

/// Hold the process `child`, just started, to `seconds` of its own CPU
/// time: the kernel's limit (`RLIMIT_CPU`), set on it from here by its
/// process id. At the limit the kernel sends it `SIGXCPU`, which ends a
/// program that does not catch it, and two seconds later ends it
/// whatever it does.
///
/// A limit of the kernel's and not a clock of the starter's: it holds
/// when the starter is gone, and a child that is given no CPU (the idle
/// class on a busy machine) does not run out of it. It counts the CPU
/// time the child has used since it began, so setting it a moment after
/// the start bounds the same total. Where the child already has a lower
/// limit, that one stays. On a system with no such call the child runs
/// with no limit of this kind.
///
/// **Not between `fork` and `exec`,** where decision 0009 first put it:
/// that needs a closure handed to the starter, and a closure's table of
/// two addresses is settled at every start of every `cig` (counted: 28
/// instructions more for `hello`, which has nothing to do with any of
/// this). What is given up is the moment between the start and this
/// call: a starter that is killed inside it leaves a child with no
/// limit.
///
/// The call is made by its number, as [`give_way`]'s are: a C library
/// function this binary did not call is one more address settled at
/// every start.
pub(crate) fn limit_cpu(child: u32, seconds: u64) {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: `prlimit64` reads and writes the two words of each
        // structure it is handed, which live on this stack through the
        // call, for a process this one started and has not reaped.
        unsafe {
            let who = child as libc::c_long;
            let which = libc::RLIMIT_CPU as libc::c_long;
            let mut has = [u64::MAX; 2];
            let none = std::ptr::null::<[u64; 2]>();
            let _ = libc::syscall(libc::SYS_prlimit64, who, which, none, has.as_mut_ptr());
            let wants = [seconds.min(has[1]), seconds.saturating_add(2).min(has[1])];
            let nowhere = std::ptr::null_mut::<[u64; 2]>();
            let _ = libc::syscall(libc::SYS_prlimit64, who, which, wants.as_ptr(), nowhere);
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (child, seconds);
    }
}

/// `cig cherry __warm <script>`: the process a run starts once its kept profile
/// has settled ([`warm_after`]). All of it is [`crate::cherry::warm_unasked`];
/// here it takes its priority first, where nobody waits for it. It prints
/// one byte at the most: that the entry is kept, to a run that waits for it
/// ([`says_so`]). Its exit status is always 0: nothing reads it, and what
/// it could not do is in the tin (a profile judged or not, one line for
/// `cig doctor`).
pub fn internal_warm(
    file: &std::path::Path,
    background: bool,
    running: &[u32],
    again: bool,
    tries: Option<u32>,
) -> i32 {
    if background {
        let_go();
        crate::room::goes_first();
        // A run that isn't over names what it's in, and waits for what comes of
        // this. On its only processor it shares.
        if running.is_empty() || !is_waited_for(file) {
            give_way();
        }
        name_self();
    }
    // For a test process to read: a line when the process starts and one
    // when it ends, with what it came to. Unset outside tests.
    let log = std::env::var_os(WARM_LOG_ENV).filter(|path| !path.is_empty());
    if let Some(log) = &log {
        append_line(log, "started\n");
    }
    // The run that waits reads one byte: the entry is kept ([`says_so`]).
    let tells = || {
        use std::io::Write;
        let mut out = std::io::stdout();
        let _ = out.write_all(b"+").and_then(|()| out.flush());
    };
    let tells = (!running.is_empty()).then_some(&tells as &dyn Fn());
    let looked = match tries {
        None => crate::cherry::warm_unasked(file, running, again, tells),
        Some(func) => crate::cherry::try_unasked(file, running, func),
    };
    if let Some(log) = &log {
        append_line(log, &format!("ended {looked:?}\n"));
    }
    exit::OK
}

/// The variable [`internal_warm`] reads: a file to append its two lines
/// to. Only `cig cherry __warm` looks for it.
const WARM_LOG_ENV: &str = "CIG_INTERNAL_WARM_LOG";

/// The `cig cherry __warm <script>` command this cig would run, started as a
/// `__lower` child is ([`prepare_detached`]): its three standard streams
/// on the null device, so it holds no pipe of the run's open, and a
/// process group of its own. (A run that goes on listens to it, through a
/// pipe of their own: [`asked_of`].) `--` stands before the script, so a script
/// whose name starts with a dash is a script. Unless the run waits for
/// it (`waited`), the child is told that nobody does (`--background`).
/// A run that is not over names the functions it has a frame of
/// (`running`), one that asked before has the child wait for the one it asked
/// with where that is there still (`again`, decision 0015, section 5), and one that asks
/// for a function to be tried names it (`tries`, decision 0023).
pub(crate) fn warm_command(
    script: &std::path::Path,
    waited: bool,
    running: &[u32],
    again: bool,
    tries: Option<u32>,
) -> Option<std::process::Command> {
    let mut cmd = crate::program::self_command().ok()?;
    cmd.arg("cherry").arg("__warm");
    if !waited {
        cmd.arg("--background");
    }
    if !running.is_empty() {
        cmd.arg("--running").arg(crate::cherry::listed(running));
    }
    if again {
        cmd.arg("--again");
    }
    if let Some(func) = tries {
        cmd.arg("--try").arg(func.to_string());
    }
    cmd.arg("--").arg(script);
    prepare_detached(&mut cmd);
    named_cig(&mut cmd);
    Some(cmd)
}

/// What the end of a run tells whoever watches it: nobody (`()`), or
/// `--explain-tiers` ([`Explaining`]). Every call is in line, so a run
/// nobody watches executes what it did before there was a watcher.
trait Watch {
    /// What the run's samples came to, before anything of it is kept.
    fn found(
        &mut self,
        _interp: &Interp,
        _module: &crate::vm::Program,
        _found: Option<&crate::vm::feedback::Found>,
    ) {
    }
    /// The run agreed with the profile that stands, and is about to ask.
    fn settled(&mut self, _stands: &cig_native::profile::Profile, _script: &std::path::Path) {}
    /// What the ask came to.
    fn asked(&mut self, _came: Asked) {}
    /// What came of asking once more, for what the run found since it asked.
    fn more(&mut self, _came: Asked) {}
}

impl Watch for () {}

/// `--explain-tiers`, watching the end of its run.
struct Explaining {
    /// What the run holds, as it is said ([`super::tiers::explain`]).
    seen: super::tiers::Seen,
    /// What the profile's header said of the compiler before the run
    /// started anything ([`judged_before`]).
    before: (Option<crate::burn::profiles::Verdict>, Option<String>),
}

impl Watch for Explaining {
    fn found(
        &mut self,
        interp: &Interp,
        module: &crate::vm::Program,
        found: Option<&crate::vm::feedback::Found>,
    ) {
        self.seen.told = Some(crate::vm::feedback::told(interp, module, found));
        self.seen.agreed = found.is_some_and(|found| found.agreed.is_some());
    }

    fn settled(&mut self, stands: &cig_native::profile::Profile, script: &std::path::Path) {
        self.before = judged_before(stands, script);
    }

    fn asked(&mut self, came: Asked) {
        self.seen.asked = asked_seen(came, std::mem::take(&mut self.before));
    }
    fn more(&mut self, came: Asked) {
        self.seen.asked = match came {
            Asked::Started | Asked::Waited => Some(super::tiers::Asked::More {
                waited: came == Asked::Waited,
            }),
            _ => None,
        };
    }
}

/// What the run's samples and recordings found goes to the kept profile
/// here, after the script's own work and whatever the run leaves
/// behind, and only where it is more than the profile the run read
/// (decision 0004, section 7). A run that took no sample finds nothing
/// and reads nothing. A profile that cannot be kept fails no run and is
/// not said (`cig doctor` says a profile key or folder it cannot use).
///
/// Then the last thing a run does: where its samples agree with the
/// profile it keeps and nobody judged that profile, it starts the
/// process that asks a compiler, and does not wait (decision 0009,
/// [`warm_after`]). How hot a function has to be for that goes by the
/// script's length, `bytes` (`profiles::ask_bucket`).
///
/// Or it asks once more for what it found and nobody was asked about
/// ([`has_more_to_ask`]), where the script came to its own end (`ended`). One that was cut
/// short is about to be changed, or run once more by somebody who knows why.
///
/// `true` where the run wrote the profile or started that process: it left
/// something for a build to come.
#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn keep_and_ask<W: Watch>(
    interp: &mut Interp,
    module: &std::rc::Rc<crate::vm::Program>,
    built: Option<&crate::vm::feedback::Built>,
    bytes: usize,
    script: &std::path::Path,
    config: &Config,
    ended: bool,
    watch: &mut W,
) -> bool {
    let ask = crate::burn::profiles::ask_bucket(bytes);
    let found = crate::vm::feedback::found_at_the_end(interp, module, built, ask);
    watch.found(interp, module, found.as_ref());
    if let Some(mut found) = found {
        // What it asks about once more has all in it that took a sample at all.
        let mut more = has_more_to_ask(interp, &found).filter(|_| ended);
        if more.is_some() {
            if let Some(all) = crate::vm::feedback::found_at_all(interp, module, built, ask) {
                more = crate::vm::feedback::stands(interp, all.news.as_ref());
                found = all;
            }
        }
        // Kept first, where there is something to keep: the process
        // the ask starts judges the profile as this run leaves it.
        let kept = match &found.news {
            Some(news) => crate::burn::profiles::keep(news).is_ok(),
            None => true,
        };
        let mut left = kept && found.news.is_some();
        let more = more.filter(|_| kept);
        nobody_shares_any_more();
        // A process the run started is at work for this script still, and
        // one works at a time.
        if crate::vm::asking::is_awaited(interp) {
            watch.asked(Asked::Before);
            if let Some(stands) = more {
                watch.more(warm_after(script, &stands, config, true));
            }
            return true;
        }
        // One that has given its answer may be at its end still.
        let again = is_at_its_end();
        if let (true, Some(stands)) = (kept, &found.agreed) {
            watch.settled(stands, script);
            let mut came = warm_after(script, stands, config, again);
            // The model has said all it can. What it refused is tried, one
            // function at a time and within a budget (decision 0023).
            if came == Asked::Stands {
                came = try_after(interp, module, script, stands, config, bytes).unwrap_or(came);
            }
            left |= matches!(came, Asked::Started | Asked::Waited | Asked::Trying(..));
            watch.asked(came);
        } else if let Some(stands) = more {
            let came = warm_after(script, &stands, config, again);
            left |= matches!(came, Asked::Started | Asked::Waited);
            watch.more(came);
        }
        return left;
    }
    false
}

/// The profile as it stands after a run that asked while it ran, where a function turned warm
/// since it did, or called machine code from its bytecode all the time: the run was over before
/// it would have asked again. It doesn't wait for a run that agrees (decision 0015, section 5).
/// Only a run that began without native code asks so, and that's one for a script's text and its
/// compiler.
fn has_more_to_ask(
    interp: &Interp,
    found: &crate::vm::feedback::Found,
) -> Option<cig_native::profile::Profile> {
    let was = crate::vm::asking::about(interp)?;
    interp.asks.filter(|asks| asks.built.is_none())?;
    let now = crate::vm::feedback::stands(interp, found.news.as_ref())?;
    crate::burn::profiles::has_more(was, &now, &found.outside).then_some(now)
}

/// The ask at the end of an ordinary run (decision 0009): where the run
/// agreed with the profile it keeps, and no compiler has judged that
/// profile, `cig cherry __warm <script>` is started, once, and not waited for.
///
/// Every test, in this order, each cheaper than what follows it:
///
/// 1. The run was sampled, a function turned warm in it, and it read
///    its kept profile.
/// 2. A function of the profile was sampled as often as a script of this
///    length asks for ([`crate::burn::profiles::ask_bucket`]) in one
///    run, and what the run found changes nothing of the profile but
///    which functions are settled: no site, no set, no bucket, no mark.
///    For a script whose runs are alike that is its second sampled run,
///    which settles it. The caller wrote the settled profile before it
///    came here, so the process judges what stands.
/// 3. The `warm` setting is not off.
/// 4. Native code is not turned off (`CIG_NATIVE=0`), and this cig loads
///    it on this system.
/// 5. A compiler is there that may be started with nobody asking
///    ([`crate::cherry::unasked`]): one read of the native key's file
///    and at most four `stat`s, and no process.
/// 6. The profile is not judged by that compiler as its file lies there
///    (one hash).
///
/// A run that fails any of them does nothing and says nothing. The
/// first two are answered before this is called
/// ([`crate::burn::profiles::agreed`]), so that a run with no warm
/// function fails with one look at a cell and calls nothing, and one
/// whose warm functions never ran so long with one look at each of
/// their buckets: `stands` is the profile as it stands after a run that
/// passed both. A run with raised rights, a
/// dry run, a script on a stream and a run with the `profile` setting
/// off take no samples, and never come this far.
///
/// With `warm = wait` the run waits for the process, for a test and for
/// a benchmark whose settling waits.
///
/// With `again` the process that this run asked before is at work still, and
/// this one waits for that.
fn warm_after(
    script: &std::path::Path,
    stands: &cig_native::profile::Profile,
    config: &Config,
    again: bool,
) -> Asked {
    use crate::burn::profiles;
    let setting = config.warm();
    if !setting.asks() {
        return Asked::Off;
    }
    if !crate::native::WARMS_ITSELF || !crate::program::native_by_env() {
        return Asked::NoNative;
    }
    let Some(compiler) = crate::cherry::unasked() else {
        return Asked::NoCompiler;
    };
    // A verdict of that compiler, or three tries with none, and nothing
    // is started: two ends of one hash. A profile nobody ever judged
    // (the first time a script settles) is told by its empty word, and
    // nothing of it is hashed.
    if stands.judged != cig_native::profile::NOT_JUDGED {
        match profiles::Judging::of(stands, &compiler.path, compiler.by()) {
            None => return Asked::NotStarted,
            Some(judging) if judging.stands(&stands.judged) => return Asked::Stands,
            Some(_) => {}
        }
    }
    let waited = setting == crate::config::Warm::Wait;
    let Some(mut cmd) = warm_command(script, waited, &[], again, None) else {
        return Asked::NotStarted;
    };
    // A start that fails changes nothing about the run.
    match waited {
        true => match cmd.status() {
            Ok(_) => Asked::Waited,
            Err(_) => Asked::NotStarted,
        },
        false => match cmd.spawn() {
            Ok(child) => {
                have_it_give_way(child.id());
                Asked::Started
            }
            Err(_) => Asked::NotStarted,
        },
    }
}

/// The try at the end of an ordinary run (decision 0023): a compiler's rule
/// gave a function no native code, and the function is hot on its bytecode
/// all the same. Only a build can say whether the rule was right, so one is
/// asked for, with that function's body beside what pays, and a later run
/// times it.
///
/// It comes after [`warm_after`] found that the compiler's verdict on the
/// profile stands, so the setting allows it, native code is on, and a
/// compiler is there. Every test here, each cheaper than what follows it:
///
/// 1. The run's trials are armed, and its native code holds no body to be
///    tried: a run on its bytecode alone, one with raised rights, a
///    recording and a compiled program never try, and one function is tried
///    at a time.
/// 2. The run was long enough to hold a whole trial twice
///    ([`crate::vm::trying::holds_a_trial_twice`]).
/// 3. A function has no native code, no answer in its mark, and did a
///    fiftieth of the run's steps on its bytecode: the one that did the
///    most ([`crate::vm::feedback::refused_and_hot`]). A mark counts only
///    where it is of the compiler that would be asked, which is the one
///    [`warm_after`] has just looked at.
/// 4. **The budget.** A try costs a question. It is started with the chance
///    that the steps this run did on that function's bytecode are of a
///    hundred times the steps a question costs
///    ([`crate::vm::trying::draws`]). So when a try is asked the script has
///    spent, in the mean, a hundred times its cost on the bytecode in
///    doubt, and nothing is written to know that.
/// 5. The verdict that stands is a verdict, and not three tries with none.
///
/// A run that fails one does nothing more: no draw is made before 4, and
/// nothing is read before 5.
fn try_after(
    interp: &Interp,
    module: &crate::vm::Program,
    script: &std::path::Path,
    stands: &cig_native::profile::Profile,
    config: &Config,
    bytes: usize,
) -> Option<Asked> {
    use crate::burn::profiles::{self, Verdict};
    use crate::vm::{feedback, trying};
    if interp.trying.is_none() || module.tries().is_some() {
        return None;
    }
    if !trying::holds_a_trial_twice(interp.steps()) {
        return None;
    }
    // Whose marks are believed: the compiler's that would be asked.
    let compiler = crate::cherry::unasked()?;
    let believed = match compiler.by() {
        profiles::By::Maker(maker) => Some(*maker),
        profiles::By::Mark(_) => None,
    };
    let (func, on_bytecode) = feedback::refused_and_hot(interp, module, stands, believed)?;
    let costs = profiles::asks_after(bytes).saturating_mul(feedback::QUANTUM);
    if !trying::draws(on_bytecode, costs) {
        return None;
    }
    let judging = profiles::Judging::of(stands, &compiler.path, compiler.by())?;
    if judging.read(&stands.judged) != Some(Verdict::Final) {
        return None;
    }
    let waited = config.warm() == crate::config::Warm::Wait;
    let mut cmd = warm_command(script, waited, &[], false, Some(func))?;
    match waited {
        true => cmd.status().ok().map(|_| Asked::Trying(func, true)),
        false => {
            let child = cmd.spawn().ok()?;
            have_it_give_way(child.id());
            Some(Asked::Trying(func, false))
        }
    }
}

/// How much more of its bytecode a run that started with native code runs
/// before it asks. It has what the runs before it asked for, and its time may
/// count for or against that (decision 0012): only one that goes on for long
/// on its bytecode all the same has something new to ask about.
const HAS_SOME: u64 = 16;

/// What a run is given to ask a compiler with while it runs (decision 0015):
/// nothing where the script's runs decided, or this one was drawn, to go
/// without native code (`path`). Whether the `warm` setting lets it is read
/// when it comes to ask: most runs never do.
fn asks_while_it_runs(
    path: Option<crate::pace::Path>,
    built: Option<crate::vm::feedback::Built>,
    bytes: usize,
) -> Option<crate::vm::asking::Asks> {
    if path == Some(crate::pace::Path::Bytecode) {
        return None;
    }
    use crate::burn::profiles::{asks_after, ASKS_BESIDE_AFTER};
    let costs = asks_after(bytes);
    let times = if built.is_none() { 1 } else { HAS_SOME };
    Some(crate::vm::asking::Asks {
        // The compiler reads the whole script. With a processor of its own that's no time of the
        // run's, which would only wait for its code the longer.
        first: match built {
            None => ASKS_BESIDE_AFTER,
            Some(_) => asks_after(0).saturating_mul(HAS_SOME),
        },
        alone: costs.saturating_mul(times),
        a_try: costs.saturating_mul(crate::vm::trying::BUDGET),
        built,
        whom: crate::vm::asking::Whom::ACompiler(ask_beside),
        shares: |interp| {
            on_one_processor() && interp.script_path.as_deref().is_some_and(is_waited_for)
        },
    })
}

/// A run that lasts tries its functions with their native code and without it
/// (decision 0017): not one that is on its bytecode alone (`path`), and not with
/// the `warm` setting off, which is read when the first trial is due: most runs
/// are over long before.
///
/// `expects` says that the entry the run has holds a body to be tried
/// (decision 0023): its first look comes soon.
fn tries_while_it_runs(
    path: Option<crate::pace::Path>,
    rule: Option<crate::vm::trying::Rule>,
    expects: bool,
) -> Option<crate::vm::trying::Trying> {
    // No trial where the thread's clock is not read: a trial is a
    // comparison of two times.
    if path == Some(crate::pace::Path::Bytecode) || !crate::native::TIMES {
        return None;
    }
    let may = || Config::load().warm().asks();
    Some(crate::vm::trying::Trying::new(may, rule).expecting(expects))
}

/// Ask a compiler about what a run has seen so far, beside the run: on a
/// thread of its own that looks whether there is one to ask, keeps the
/// profile, starts the process the end of a run would ([`warm_command`]),
/// waits for it, and reads what it left. Under `warm = wait` the run does it
/// itself.
///
/// The process is the one that decides what may be kept (decision 0009), it
/// has none of the run's streams, and it goes on where the run ends first:
/// what it keeps is then the next run's.
fn ask_beside(
    interp: &Interp,
    question: crate::vm::asking::Question,
) -> Option<crate::vm::asking::Asked> {
    use crate::vm::asking::{Asked, Came};
    let script = interp.script_path.clone()?;
    let setting = Config::load().warm();
    if !setting.asks() {
        return Some(Asked::Answered(Came::Never));
    }
    let (tell, answer) = std::sync::mpsc::sync_channel(1);
    // The run may be over: then nobody listens.
    let came = move |came| {
        let _ = tell.send(came);
    };
    if setting == crate::config::Warm::Wait {
        asked_beside(&script, &question, true, false, &came);
        return Some(Asked::Answered(answer.try_recv().ok()?));
    }
    // The process that gave the last answer may be at its end still.
    let again = is_at_its_end();
    let work = move || asked_beside(&script, &question, false, again, &came);
    // A thread that cannot be started is a question that is not asked.
    let thread = std::thread::Builder::new().name("cig-ask".into());
    let thread = thread.spawn(work).ok()?;
    if let Ok(mut asks) = ASKS.lock() {
        *asks = Some(thread);
    }
    Some(Asked::AtWork(answer))
}

/// The thread that asked last, which is over when its process is. The run has its answer sooner
/// ([`says_so`]).
static ASKS: std::sync::Mutex<Option<std::thread::JoinHandle<()>>> = std::sync::Mutex::new(None);

/// Whether the process that was asked last is there still, though its answer is too. One at a time
/// asks in a home, and the next one is told to wait for it ([`warm_command`]).
fn is_at_its_end() -> bool {
    let asks = ASKS.lock();
    asks.is_ok_and(|asks| asks.as_ref().is_some_and(|thread| !thread.is_finished()))
}

/// [`ask_beside`]'s work. What came of it goes to `came`, once, as soon as it's known; this is
/// over when the process is that was started for it.
fn asked_beside(
    script: &std::path::Path,
    question: &crate::vm::asking::Question,
    waits: bool,
    again: bool,
    came: &dyn Fn(crate::vm::asking::Came),
) {
    use crate::vm::asking::Came;
    if !crate::native::WARMS_ITSELF || !crate::program::native_by_env() {
        return came(Came::Never);
    }
    let Some(compiler) = crate::cherry::unasked() else {
        return came(Came::Never);
    };
    let Some(mut child) = asked_of(&compiler, script, question, waits, again) else {
        return came(Came::Nothing);
    };
    let told = child.stdout.take();
    let left = || match left_for(&question.stands) {
        Some(entry) => came(Came::Entry(Box::new(entry))),
        None => came(Came::Nothing),
    };
    // Where it says that the entry is there, that is looked for at once: what the process has to
    // do behind that is nothing to this run.
    let is_said = std::cell::Cell::new(false);
    let listens = || {
        is_said.set(told.is_some_and(says_so));
        if is_said.get() {
            left();
        }
    };
    if !waits && is_waited_for(script) {
        shared_until_over(&mut child, listens);
    } else {
        if !waits {
            have_it_give_way(child.id());
        }
        listens();
        let _ = child.wait();
    }
    if !is_said.get() {
        left();
    }
}

/// Whether the process that writes there says that the entry is kept, with one byte: this waits
/// for that, or for its end. The byte is no authority for anything: what is kept is found, read
/// and checked as any entry is ([`left_for`]).
fn says_so(mut out: std::process::ChildStdout) -> bool {
    use std::io::Read;
    let mut one = [0];
    out.read_exact(&mut one).is_ok()
}

/// The process that asks `compiler` about what a run has seen, started: none where there's
/// nothing to ask.
fn asked_of(
    compiler: &crate::cherry::Unasked,
    script: &std::path::Path,
    question: &crate::vm::asking::Question,
    waits: bool,
    again: bool,
) -> Option<std::process::Child> {
    use crate::burn::profiles;
    let stands = &question.stands;
    // That compiler judged this very profile, or was started three times for
    // it and never finished.
    // The compiler's verdict on it stands: then the one thing left to ask
    // for is a function to be tried, where the run named one (decision
    // 0023), and nothing where it named none.
    let mut tries = None;
    if stands.judged != cig_native::profile::NOT_JUDGED {
        let judging = profiles::Judging::of(stands, &compiler.path, compiler.by())?;
        if judging.stands(&stands.judged) {
            let verdict = judging.read(&stands.judged) == Some(profiles::Verdict::Final);
            tries = Some(question.tries.filter(|_| verdict)?);
        }
    }
    // A function that compiler's trial has answered is not asked about.
    if let (Some(func), profiles::By::Maker(maker)) = (tries, compiler.by()) {
        let said = stands.functions.iter().find(|f| f.index == func);
        if stands.maker == *maker && said.is_some_and(|f| f.tried.answer().is_some()) {
            return None;
        }
    }
    // Kept first: the process reads the profile where it is kept.
    if let Some(news) = &question.news {
        profiles::keep(news).ok()?;
    }
    let mut process = warm_command(script, waits, &question.running, again, tries)?;
    // Its one word to a run goes through a pipe that is nobody else's.
    process.stdout(std::process::Stdio::piped());
    process.spawn().ok()
}

/// The entry that is kept for the profile's module, where a run is to take it.
fn left_for(stands: &cig_native::profile::Profile) -> Option<crate::vm::asking::Entry> {
    use crate::burn::{nativecache, paces};
    let found = nativecache::find(&stands.module)?;
    // Not where the script's runs were slower with this very code.
    let choice = paces::choose(&stands.module, &found.build(), || false);
    if choice.path == crate::pace::Path::Bytecode {
        return None;
    }
    entry_of(found)
}

/// An entry that was found, its head read and checked, for a run that is
/// running to take.
fn entry_of(found: crate::burn::nativecache::Found) -> Option<crate::vm::asking::Entry> {
    let (profile, maker) = found.built();
    let made_by = found.generator().to_string();
    let head = found.head()?;
    Some(crate::vm::asking::Entry {
        head,
        built: crate::vm::feedback::Built { profile, maker },
        made_by,
    })
}

/// The run took native code while it ran: from here on that is the entry it
/// had. Its time is no sample of either path (decision 0012), since it was on
/// both.
fn took_while_it_ran(
    interp: &Interp,
    module: &std::rc::Rc<crate::vm::Program>,
    attached: &mut Option<Attached>,
    timing: &mut Timing,
) {
    let Some(took) = crate::vm::asking::took(interp) else {
        return;
    };
    let had_none = attached.as_ref().is_none_or(|has| has.built.is_none());
    timing.began_at = { crate::vm::asking::began_at(interp) }.filter(|_| timing.on && had_none);
    timing.on = false;
    timing.choice = None;
    let began_on = attached
        .as_ref()
        .filter(|has| has.built.is_some())
        .map(|has| (has.bodies, has.entries));
    let has = attached.get_or_insert_with(|| Attached {
        module: std::rc::Rc::clone(module),
        bodies: 0,
        entries: 0,
        built: None,
        made_by: None,
        late: None,
        slice: None,
        tries: None,
        to_try: None,
        began_on: None,
    });
    has.began_on = began_on;
    has.bodies = took.bodies;
    has.entries = took.entries;
    has.built = Some(took.built);
    has.made_by = Some(took.made_by.clone());
}

/// What [`warm_after`] came to. No run says it; `--explain-tiers` reads
/// it ([`asked_seen`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Asked {
    /// The `warm` setting is off.
    Off,
    /// Native code is turned off, or this cig loads none here.
    NoNative,
    /// There is no compiler a run may start.
    NoCompiler,
    /// A verdict of that compiler stands, or three tries with none.
    Stands,
    /// The process could not be started, or the profile is one no
    /// judging can be made of.
    NotStarted,
    /// The process was started, and the run did not wait.
    Started,
    /// The process was started, and the run waited for it.
    Waited,
    /// The run asked while it ran, and ended before there was an answer.
    Before,
    /// The verdict stands, and the process was started for one function to
    /// be tried all the same (decision 0023): the function, and whether the
    /// run waited.
    Trying(u32, bool),
}

/// `--explain-tiers`: who chose the engine the run asked for
/// ([`engine_asked`]'s order).
fn chosen_by(flag: Option<EngineArg>, config: &Config) -> super::tiers::ChosenBy {
    use super::tiers::ChosenBy;
    if flag.is_some() {
        return ChosenBy::Flag;
    }
    if std::env::var("CIG_ENGINE").is_ok_and(|v| !v.trim().is_empty()) {
        return ChosenBy::Variable;
    }
    match EngineArg::named(&config.get("engine")) {
        Some(EngineArg::Vm | EngineArg::Tree) => ChosenBy::Setting,
        _ => ChosenBy::Nobody,
    }
}

/// `--explain-tiers`: the native code the tin has for the module the
/// run is on, and what the run was given of it. Read when the script's
/// work is done and before the run keeps or starts anything, so it is
/// the entry this run had: where the file that lies there now was built
/// from another profile or by another compiler than the entry the run
/// was given, another took its place meanwhile, and only what the run
/// holds itself is said.
fn entry_seen(attached: Option<&Attached>, module: Option<[u8; 32]>) -> super::tiers::Entry {
    use super::tiers::{Entry, From, Made, MadeFile};
    use crate::burn::{nativecache, profiles};
    let Some(hash) = module.filter(|_| crate::native::KEEPS) else {
        return Entry::None;
    };
    let found = nativecache::find(&hash);
    let Some(attached) = attached else {
        // The run was given none: there is none, the run did not look
        // (native code is turned off), or the file that lies there is
        // not one this cig reads.
        let lies = || {
            let name = nativecache::name_of(&hash, cig_native::Arch::host()?);
            let meta = std::fs::symlink_metadata(nativecache::path_of(&name)).ok()?;
            meta.file_type().is_file().then_some(())
        };
        return match found {
            Some(_) => Entry::Unlooked,
            None if !crate::program::privileged() && lies().is_some() => Entry::AnotherCig,
            None => Entry::None,
        };
    };
    let Some(built) = attached.built else {
        // An entry was found and its head did not pass.
        let trusted = nativecache::trusted().map(|trusted| trusted.maker);
        return match (found.map(|found| found.built().1), trusted) {
            (Some(maker), Some(trusted)) if maker != trusted => Entry::AnotherCompiler,
            (Some(_), None) => Entry::AnotherCompiler,
            _ => Entry::Refused,
        };
    };
    let same = found.filter(|found| found.built() == (built.profile, built.maker));
    let file = same.and_then(|found| {
        let (generator, _, born) = found.made();
        let head = found.head()?;
        // The compiler's own first line where it is the one this cig
        // trusts, whose answer the trust record keeps.
        let said = nativecache::trusted()
            .filter(|trusted| trusted.maker == built.maker)
            .and_then(|trusted| trusted.stored)
            .and_then(|stored| {
                let said = String::from_utf8_lossy(&stored.said).to_string();
                let line: String = said.lines().next()?.chars().take(80).collect();
                (!line.trim().is_empty() && !line.chars().any(char::is_control)).then_some(line)
            });
        let from = match built.profile {
            cig_native::cache::NO_PROFILE => From::Nothing,
            profile => {
                match profiles::peek(&hash).and_then(|kept| profiles::handed(&kept, &built.maker)) {
                    Some(handed) if handed.hash == profile => From::OwnRuns,
                    _ => From::Another,
                }
            }
        };
        Some(MadeFile {
            functions: crate::cherry::functions_of(head.tables()),
            bytes: u64::from(head.tables().code_len),
            made: born
                .and_then(|born| born.duration_since(std::time::UNIX_EPOCH).ok())
                .and_then(|since| i64::try_from(since.as_secs()).ok()),
            compiler: said.unwrap_or_else(|| format!("the generator {generator}")),
            from,
        })
    });
    Entry::Used(Made {
        bodies: attached.bodies,
        entries: attached.entries,
        file,
    })
}

/// `--explain-tiers`: how the timing of the script's two paths stands
/// with this run in it, where the run had a part in it.
fn paced_seen(timing: &Timing, module: Option<[u8; 32]>) -> Option<super::tiers::Paced> {
    let choice = timing.choice?;
    let record = crate::burn::paces::read(&module?).filter(|r| *r.build() == choice.build);
    // With nothing timed and nothing decided there is nothing to say.
    if record.is_none() && !choice.timed {
        return None;
    }
    Some(super::tiers::Paced {
        path: choice.path,
        timed: choice.timed,
        standing: record.unwrap_or_else(crate::pace::Record::new).standing(),
    })
}

/// `--explain-tiers`: what the header of the profile a run agreed with
/// says of the compiler a run would start, read before the run starts
/// anything: a verdict, the tries so far, or nothing; and what a process
/// last failed on for this script, where `cig doctor` has that.
fn judged_before(
    stands: &cig_native::profile::Profile,
    script: &std::path::Path,
) -> (Option<crate::burn::profiles::Verdict>, Option<String>) {
    use crate::burn::{nativecache, profiles};
    let verdict = crate::cherry::unasked().and_then(|compiler| {
        profiles::Judging::of(stands, &compiler.path, compiler.by())?.read(&stands.judged)
    });
    let lies_at = std::path::absolute(script).unwrap_or_else(|_| script.to_path_buf());
    let failed = nativecache::last_failure()
        .filter(|failure| failure.script == lies_at.to_string_lossy())
        .filter(|failure| failure.what != nativecache::STOPPED_THRICE)
        .map(|failure| failure.what);
    (verdict, failed)
}

/// `--explain-tiers`: what the ask came to, as it is said.
fn asked_seen(
    came: Asked,
    (verdict, failed): (Option<crate::burn::profiles::Verdict>, Option<String>),
) -> Option<super::tiers::Asked> {
    use super::tiers;
    use crate::burn::profiles::{Verdict, MOST_TRIES};
    match came {
        // Said by what turned it off, before the ask is looked at.
        Asked::Off | Asked::NoNative => None,
        Asked::Before => Some(tiers::Asked::Before),
        Asked::NoCompiler => {
            // A back end that is asked for by its old name comes first: no
            // compiler is looked at then.
            let renamed = Config::load().back_end_by_its_old_name(None);
            let renamed = renamed.map(|renamed| {
                let instead = renamed.hint.unwrap_or_default();
                format!("{}: {instead}", renamed.message)
            });
            Some(tiers::Asked::NoCompiler(renamed.or_else(|| {
                crate::cherry::passed_over().map(|(found, _)| found)
            })))
        }
        Asked::Stands => Some(match verdict {
            Some(Verdict::Tried(tries)) if tries >= MOST_TRIES => tiers::Asked::TriedOut,
            _ => tiers::Asked::Judged(failed),
        }),
        Asked::NotStarted => Some(tiers::Asked::NotStarted),
        Asked::Trying(func, waited) => Some(tiers::Asked::Trying { func, waited }),
        Asked::Started | Asked::Waited => Some(tiers::Asked::Started {
            before: match verdict {
                Some(Verdict::Tried(tries)) => tries,
                _ => 0,
            },
            waited: came == Asked::Waited,
        }),
    }
}

/// Configure `cmd` the way a `__lower` child is: three standard
/// streams on the null device, and (on Unix) a process group of its
/// own; on Windows the detached-process creation flags, which give it no
/// console and so no window, and the handles of this process's own three
/// streams by name, for the child to close where nobody waits for it
/// ([`let_go`]). Shared with a test that spawns a small shell command
/// under the same settings to read them back.
pub(crate) fn prepare_detached(cmd: &mut std::process::Command) {
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP, as `ashtray` uses.
        cmd.creation_flags(0x0000_0008 | 0x0000_0200);
        match own_streams() {
            said if said.is_empty() => cmd.env_remove(LET_GO_ENV),
            said => cmd.env(LET_GO_ENV, said),
        };
    }
}

/// Build the `cig __lower <script>` command this cig would run, in
/// the shape [`spawn_background_lower`] and [`lower_in_foreground`]
/// spawn it. Every environment variable the parent is running under
/// carries over, so `CIGSCRIPT_HOME`, `CIG_KEYS_DIR`, `CIG_SEAL_KEY`
/// and the rest reach the child.
pub(crate) fn lower_command(script: &std::path::Path) -> Option<std::process::Command> {
    // `self_command` marks this as cig's call to itself, as
    // `runs::budget_in_background` does for `__budget`.
    let mut cmd = crate::program::self_command().ok()?;
    cmd.arg("__lower").arg(script);
    prepare_detached(&mut cmd);
    named_cig(&mut cmd);
    Some(cmd)
}

/// Have what `cmd` starts show as `cig` where processes are listed: its
/// own first argument is `cig`, and not the path cig starts itself by
/// (`/proc/self/exe`, which a listing would show as `exe`). So `ps`
/// shows `cig cherry __warm --background -- s.cig`, and a person who
/// finds a compiler at work sees what started it.
fn named_cig(cmd: &mut std::process::Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.arg0("cig");
    }
    #[cfg(not(unix))]
    {
        let _ = cmd;
    }
}

/// The other half of [`named_cig`], which only the process itself can
/// do: its name as the kernel keeps it (what `ps -o comm`, `top` and
/// `pgrep` show) is the name of the file it was started from, `exe`.
/// A process a run left behind makes it `cig`. Where that cannot be
/// written, the name stays.
fn name_self() {
    #[cfg(target_os = "linux")]
    {
        let _ = std::fs::write("/proc/self/comm", "cig");
    }
}

/// Is `file` a regular file (links followed)? A device, a pipe, a
/// process substitution or a missing path is not one. The parent asks
/// before it starts a `__lower` child, and the child asks again before
/// it reads: a script on `/dev/stdin` never gets a module made for its
/// one-time read.
fn is_regular_file(file: &std::path::Path) -> bool {
    std::fs::metadata(file).is_ok_and(|m| m.file_type().is_file())
}

/// Start a `__lower` child in the background. The spawn is the last
/// thing a run does before it exits (like `__budget`'s spawn in
/// `runs::budget_in_background`), so between spawn and exit the child
/// is the parent's; the kernel reparents it when the parent exits. A
/// spawn that fails changes nothing about the run.
fn spawn_background_lower(script: &std::path::Path) {
    if !is_regular_file(script) {
        return;
    }
    if let Some(mut cmd) = lower_command(script) {
        // Nobody waits for this one: it is told so, and gives way.
        cmd.arg("--background");
        if let Ok(child) = cmd.spawn() {
            have_it_give_way(child.id());
        }
    }
}

/// Run `cig __lower <script>` as a child, waited for and reaped: the
/// deterministic form of the background spawn for a test under
/// `auto_lower = wait`. The child is a separate process (as
/// [`spawn_background_lower`] starts one), so it keys the script by the
/// bytes it reads itself. The parent waits for its status rather than
/// exiting, so no test leaves a child behind. `wait` refuses what `on`
/// refuses: a script that is not a regular file (a pipe, a process
/// substitution, `/dev/stdin`) starts no child.
fn lower_in_foreground(script: &std::path::Path) {
    if !is_regular_file(script) {
        return;
    }
    if let Some(mut cmd) = lower_command(script) {
        // Somebody waits for this one: it keeps its priority.
        let _ = cmd.status();
    }
}

/// How many steps of this run are recorded from its first instruction, if any:
/// the command's own word first (`flag`, of `cig __feedback`), then what the
/// variable asks for (`var`). A compiled program records nothing (decision
/// 0004, section 3).
pub(crate) fn feedback_steps(compiled: bool, flag: Option<u64>, var: Option<u64>) -> Option<u64> {
    if compiled {
        return None;
    }
    flag.or(var)
}

/// What `cig __feedback` asked of a run.
#[derive(Clone)]
pub struct Feedback {
    /// The steps the recording lasts, from the run's first instruction.
    pub steps: u64,
    /// The one function whose record is printed, by its index; every
    /// function that has a record without it.
    pub only: Option<usize>,
    /// The file the run's records are written to as a profile
    /// (`--profile`), every function's whatever `only` is; none without it.
    pub profile: Option<std::path::PathBuf>,
}

/// Why `cig __feedback --profile` wrote no file.
enum Unwritten {
    /// The run has no profile: what is said is why.
    None(String),
    /// The run has one, and the file could not be made of it.
    File(String),
}

/// `cig __feedback --profile`: the run's records as a profile
/// ([`crate::vm::feedback::profile`]), in its canonical bytes, at `path`
/// ([`place_whole`]). `lowered` is the hash of the module's bytes when this
/// run lowered the script itself: such a module was loaded without its
/// hash, and the profile names it by the one its bytes carry.
///
/// No file is written for a run that was not on the VM, which has no
/// record, for a module with no hash from either, and for a profile the
/// format has no bytes for (`Profile::to_bytes` says which; the conversion
/// leaves out what a script can do to make one).
///
/// The file is the command's own and not a burn of the script's: a dry run
/// writes it, and a rollback leaves it.
fn write_feedback_profile(
    path: &Path,
    module: Option<&crate::vm::Program>,
    recordings: Option<&crate::vm::feedback::Recordings>,
    lowered: Option<[u8; 32]>,
) -> Result<(), Unwritten> {
    let (Some(module), Some(recordings)) = (module, recordings) else {
        return Err(Unwritten::None("the run was not on the VM".to_string()));
    };
    let profile = crate::vm::feedback::profile(recordings, module, lowered)
        .map_err(|why| Unwritten::None(why.to_string()))?;
    let bytes = profile
        .to_bytes()
        .map_err(|refused| Unwritten::File(refused.to_string()))?;
    place_whole(path, &bytes).map_err(|e| Unwritten::File(e.to_string()))
}

/// How many names [`place_whole`] tries for its temporary file.
const PLACE_TRIES: u32 = 16;

/// `bytes` as the file at `path`, whole or not at all: written to a new
/// file beside it and renamed over it, so `path` holds the file that was
/// there or the new one, never a part of one.
///
/// The temporary file is `.cigprof.<this process's id>.<n>.tmp`, for the
/// first `n` from 0 whose name is free. The name does not grow with the
/// file's own, so a name at the file system's limit is written like any
/// other. The file is made new and never through a link (`create_new`,
/// with `O_NOFOLLOW` where there is one): a name that is taken, by a file
/// or by a link, is passed over and left as it is, and after
/// [`PLACE_TRIES`] of them the write fails. A write or a rename that fails
/// takes away the temporary file this call made, and no other.
///
/// The edges:
///
/// - **A symlink at `path` is replaced by the file.** The rename takes the
///   link's place, and what the link pointed to is left as it was.
/// - **The mode of a file that was at `path` is not kept:** the new file
///   has the mode a new file gets.
/// - **A run killed during the write can leave the temporary file
///   behind.** Nothing takes it away later; a later write passes over it.
fn place_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::ErrorKind;
    if path.file_name().is_none() {
        return Err(std::io::Error::new(
            ErrorKind::InvalidInput,
            "it names no file",
        ));
    }
    for n in 0..PLACE_TRIES {
        let tmp = path.with_file_name(format!(".cigprof.{}.{n}.tmp", std::process::id()));
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.custom_flags(libc::O_NOFOLLOW);
        }
        let mut file = match opts.open(&tmp) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        };
        // From here the temporary file is this call's own.
        let written = file.write_all(bytes);
        drop(file);
        let placed = written.and_then(|()| std::fs::rename(&tmp, path));
        if placed.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        return placed;
    }
    Err(std::io::Error::new(
        ErrorKind::AlreadyExists,
        "every name for its temporary file is taken",
    ))
}

/// `cig __feedback`: `cig run --engine vm --no-trial` of the same arguments,
/// recorded from its first instruction, with the record printed when the
/// script has ended (`crate::vm::feedback::print` says in what form; it is not
/// a public one). The run is a run in every way: its exit status, its output,
/// its record and its journal are that run's. A script the lowering declines
/// runs on the tree-walker, which records nothing, and the command says so in
/// place of a record. `--steps 0` is the whole run, as no `--steps` is.
///
/// `--profile FILE` writes the records to FILE as a profile besides
/// ([`write_feedback_profile`]), when the script has ended, whether it
/// ended well or not. A FILE that names no file (`..`, or a path that ends
/// in it) is refused before anything runs (E800). A profile that is not
/// written is said on standard error, and changes nothing of the run but
/// the command's exit status: a run that did not end with 0 ends with its
/// own, and a run that did, with no profile written, ends with 1. The
/// run's record in the tin says what the run did, either way.
///
/// The command is about this cig's VM, so the run never leaves this cig: it
/// is never trialed against the script's last good version and never falls
/// back to it (both hand this process's own arguments to a cig that has no
/// such command), and a pin does not send it elsewhere. `--engine` with
/// anything but `vm`, and `--trial`, are refused (E800); `CIG_ENGINE` and the
/// config's `engine` and `trial` are not read.
pub fn internal_feedback(
    ctx: &Ctx,
    mut args: super::RunArgs,
    steps: Option<u64>,
    function: Option<usize>,
    profile: Option<std::path::PathBuf>,
) -> i32 {
    let no_file = profile.as_deref().filter(|p| p.file_name().is_none());
    let refused = match args.engine {
        Some(engine) if engine != EngineArg::Vm => Some((
            format!(
                "`cig __feedback` runs the script on the VM and takes no other engine (`--engine {}`)",
                engine.as_str()
            ),
            "leave --engine out, or give --engine vm",
        )),
        _ if args.trial => Some((
            "`cig __feedback` runs the script on this cig and takes no `--trial`".to_string(),
            "leave --trial out: a trial may hand the run to the script's last good cig, which has no such command",
        )),
        _ => no_file.map(|path| {
            (
                format!(
                    "`cig __feedback` writes its profile to a file, and `--profile {}` names none",
                    path.display()
                ),
                "give --profile the name of a file; the folder it lies in has to be there",
            )
        }),
    };
    if let Some((message, hint)) = refused {
        let d = crate::diagnostics::usage(message)
            .code("E800")
            .with_hint(hint);
        report(ctx, &d, None, None);
        return exit::USAGE;
    }
    args.engine = Some(EngineArg::Vm);
    // No trial before the run and, as the fallback is offered only to a run
    // that could have been trialed, no fallback after it.
    args.no_trial = true;
    args.trial = false;
    args.feedback = Some(Feedback {
        steps: steps
            .filter(|n| *n > 0)
            .unwrap_or(crate::vm::feedback::WHOLE),
        only: function,
        profile,
    });
    // Read after the refusals above, and once: no pin sends this run
    // elsewhere, so nothing read the script before.
    match read_script(ctx, &args.file) {
        Ok(script) => run(ctx, args, None, script),
        Err(code) => code,
    }
}

fn run_source_inner(
    ctx: &Ctx,
    args: super::RunArgs,
    chain: Option<String>,
    script: &Script<'_>,
    compiled: Option<&crate::program::Opened>,
    t: &crate::timings::Timings,
) -> i32 {
    let name = args.file.to_string_lossy().to_string();
    // A script's own text. A stage `b` program's module was read and
    // loaded before the run began, and its text is read only when
    // something needs it (a diagnostic's quoted line, `--light`'s list of
    // chains).
    let source: Option<&str> = match script {
        Script::Given(given) => Some(given.text()),
        Script::Text(source) => Some(source.as_str()),
        Script::Module { .. } => None,
    };
    // A script that came from a stream was read once and cannot be read
    // again: no other process is handed its path, and nothing is left
    // behind that only its path would find.
    let once = matches!(script, Script::Given(given) if given.once());
    let script_sha = source.map(sha256);
    let config = Config::load();
    let pin = match (compiled, script) {
        (None, Script::Given(given)) => given.pin().clone().ok().flatten(),
        (None, Script::Text(source)) => pin::pin_for(&args.file, source).ok().flatten(),
        _ => None,
    };
    // A version file's pin is not in the script's bytes, so what it warns
    // about cannot be told from them: such a script is checked on every run.
    let pin_in_script = !matches!(
        pin.as_ref().map(|p| &p.source),
        Some(pin::Source::VersionFile(_))
    );
    // The engine a script asks for (#254, #259). `--no-check` runs a
    // script as written, which only the tree-walker does, and `auto`
    // picks between the two based on what the cache holds.
    let mut chosen = Chosen::default();
    let mut engine_choice = EngineArg::Tree;
    let auto_lower = AutoLower::from_config(&config);
    if let (None, Some(_)) = (compiled, source) {
        match engine_asked(args.engine, &config) {
            Ok(e) => engine_choice = e,
            Err(d) => {
                report(ctx, &d, None, None);
                return exit::USAGE;
            }
        }
        if engine_choice == EngineArg::Vm {
            if args.no_check {
                chosen.asked_vm = true;
                chosen.why_tree = Some(
                    "--no-check runs the script as written, which only the tree-walker does"
                        .to_string(),
                );
            } else {
                chosen.asked_vm = true;
            }
        }
    }
    let mut module: Option<std::rc::Rc<crate::vm::Program>> = match script {
        Script::Module { module, .. } => Some(module.clone()),
        Script::Given(_) | Script::Text(_) => None,
    };
    // The script's module or refusal, when the tin holds one this machine
    // made for this cig. With nothing to say again (no warnings when it was
    // checked) the run starts from the module; otherwise the script is
    // checked first, so what it warns about is said as on every run.
    // The cache is asked only when the plan may read it: neither
    // `--no-check` (the tree-walker runs the script as written) nor
    // `--engine tree` ever uses a kept module, and a compiled program
    // (`compiled.is_some()`) sets the module already.
    let key = match (
        &script_sha,
        !args.no_check && matches!(engine_choice, EngineArg::Auto | EngineArg::Vm),
    ) {
        (Some(sha), true) => Some(modcache::key_for(sha)),
        _ => None,
    };
    let mut kept: Option<Vec<u8>> = None;
    let mut cached_refusal: Option<String> = None;
    let mut safe_to_use_cached: Option<Vec<u8>> = None;
    if let Some(key) = &key {
        let module_t = t.start();
        match modcache::lookup(key) {
            Some(modcache::Hit::Module { module: m, warned }) => {
                if warned || !pin_in_script {
                    kept = Some(m);
                } else {
                    // The kept bytes are safe to load without re-parsing
                    // or re-checking; the open itself is timed outside
                    // the `module` phase, as `compile-load`, so the
                    // lookup's phase is only the lookup and its MAC.
                    safe_to_use_cached = Some(m);
                }
            }
            Some(modcache::Hit::Refused { reason }) => {
                cached_refusal = Some(reason);
            }
            None => {}
        }
        t.end("module", module_t);
    }
    // The mark lives beside the modules under the same key; the first
    // run of a script writes it, the second run reads it, and `__lower`
    // clears it when it keeps a module or a refusal. Read it only where
    // `choose` uses it: `auto`, no module, no refusal, a script that is
    // not short, and `auto_lower` not `off`. Every other cell is settled
    // without the mark.
    let module_cached_initially = kept.is_some() || safe_to_use_cached.is_some();
    let short = source.is_some_and(|text| text.len() <= LOWERED_AT_ONCE || waits(text));
    let want_seen = !args.no_check
        && engine_choice == EngineArg::Auto
        && !module_cached_initially
        && cached_refusal.is_none()
        && !short
        && !matches!(auto_lower, AutoLower::Off);
    let seen = want_seen && key.as_ref().is_some_and(modcache::is_seen);
    // What auto picks on this run, and what to do afterwards. `choose` is
    // the one authority: what runs and what the record says both follow
    // its result, so a cached module cannot sneak through `--no-check`
    // nor a cached refusal through `--engine vm`.
    let initial_plan = choose(
        engine_choice,
        args.no_check,
        module_cached_initially,
        cached_refusal.is_some(),
        short,
        seen,
        auto_lower,
    );
    // The kept bytes are opened only when the plan picked the VM from
    // the cache; a tree-walker plan leaves them where they are. An open
    // failure degrades the plan below: a damaged body gives
    // `module = None` here, and the entry is overwritten (`vm` lowers
    // inline; `auto` leaves it to the child, which skips the
    // early-return when the lookup's module cannot be opened).
    let mut open_failed_on_cached = false;
    // A kept module's native code, from the tin's native cache: looked
    // for once, where the kept module is opened (here, or after the check
    // below), and never for a compiled program, a module this run lowers
    // itself, or a run `cig __feedback` records. What is attached says
    // what came of it when this function returns, wherever it returns.
    let may_attach = may_attach_native(compiled.is_some(), args.feedback.is_some());
    let mut attached: Option<Attached> = None;
    // Nothing is timed where the clocks it goes by are not read: a run
    // that found native code there runs it, and no path is drawn.
    let mut timing = Timing {
        on: crate::native::TIMES
            && goes_by_its_runs(compiled.is_some(), args.feedback.is_some(), args.dry_run),
        choice: None,
        took: None,
        longer: None,
        began_at: None,
    };
    // A compiled program's module, which says what its native code did
    // when this function returns, wherever it returns ([`Ran`]).
    let _ran = match (compiled, &module) {
        (Some(_), Some(module)) => Some(Ran {
            module: module.clone(),
        }),
        _ => None,
    };
    // The hash of the module's bytes, when this run lowers the script
    // itself: the module it then runs was loaded without it, and `cig
    // __feedback --profile` names the module by it.
    let mut lowered_hash: Option<[u8; 32]> = None;
    // The hash of the module the run is on, when the tin keeps that
    // module: one it was opened from, or one this run lowered and stored.
    // Only such a run takes samples, since only its profile is kept.
    let mut kept_module: Option<[u8; 32]> = None;
    if matches!(initial_plan, ChoiceOutcome::VmCached) {
        if let Some(bytes) = safe_to_use_cached.take() {
            let load_t = t.start();
            let hash = cig_bytecode::module_hash(&bytes);
            let opened = open_module(bytes, "the kept module");
            if let (true, Ok(opened)) = (may_attach, &opened) {
                attached = attach_native(opened, hash, &mut timing, &config);
            }
            t.end("compile-load", load_t);
            match opened {
                Ok(opened) => {
                    module = Some(opened);
                    chosen.module = Some("cached");
                    kept_module = hash;
                }
                Err(_) => open_failed_on_cached = true,
            }
        }
    }
    // The run's plan after any open failure: a second call to `choose`
    // keeps it the one authority. A kept module whose body no longer
    // opens is the script having been seen, by definition, so the heal
    // path asks `choose` for "no module, no refusal, seen" and reads
    // its answer (lower now under `vm`, or the `on`/`wait` child under
    // `auto`, or the tree-walker under `off`).
    let plan = if open_failed_on_cached && module.is_none() {
        choose(
            engine_choice,
            args.no_check,
            false,
            false,
            short,
            true,
            auto_lower,
        )
    } else {
        initial_plan
    };
    let wants_module = matches!(plan, ChoiceOutcome::VmCached | ChoiceOutcome::VmLoweringNow);
    // Under `auto` a cached refusal means the tree-walker runs it and the
    // record carries the reason even though the user did not ask for the
    // VM: say it on the tree-walker side of the record so a reader of a
    // run on `auto` knows why.
    if let (EngineArg::Auto, Some(reason)) = (engine_choice, &cached_refusal) {
        chosen.asked_vm = false; // The user asked for auto, not vm.
        chosen.why_tree = Some(reason.clone());
    }
    // The script is parsed unless a module stands ready for it. The tree
    // is as large as the script, and goes with the process.
    let parsed = std::mem::ManuallyDrop::new(match (source, &module) {
        (Some(source), None) => {
            let lower_t = t.start();
            let parsed = parse(source);
            t.end("lower", lower_t);
            match parsed {
                Ok(p) => Some(p),
                Err(d) => {
                    report(ctx, &d, Some(&name), Some(source));
                    return exit::SYNTAX_ERROR;
                }
            }
        }
        _ => None,
    });
    let tree = parsed.as_ref().map(|p| (p, source.unwrap_or_default()));
    // Does a later run have something to say again? The check's own
    // warnings, and a pin's when the pin is the script's own line.
    let mut warned = false;
    // A program was checked when it was compiled (`no_check`); a module
    // has no tree to check.
    if let (false, Some((program, source))) = (args.no_check, tree) {
        let check_t = t.start();
        let mut rep = check::check(program, &[]);
        warned = lowered_warned(&args.file, source, program, &rep);
        rep.warnings
            .extend(pin_warnings(program, pin.as_ref(), &name));
        t.end("check", check_t);
        if !rep.ok() {
            if ctx.json {
                for e in &rep.errors {
                    report(ctx, e, Some(&name), None);
                }
            } else {
                report_all(ctx, &rep.errors, &name, source);
            }
            return exit::SYNTAX_ERROR;
        }
        if !ctx.json {
            for w in &rep.warnings {
                eprint!(
                    "{}",
                    ctx.yellow(
                        &w.render(Some(&name), Some(source))
                            .replacen("error[", "warning[", 1)
                    )
                );
            }
        }
    } else if let Some((program, _)) = tree {
        // Unchecked here (a compiled program, `--interp`, `--no-check`): its
        // names are still resolved, by the check's own walk without its
        // diagnostics, so the tree-walker reads them by position as it does
        // after the check.
        let resolve_t = t.start();
        check::resolve(program);
        t.end("resolve", resolve_t);
    }
    // The checked script's module: the one the tin kept, else lowered now
    // and kept for the next run. A script the lowering does not take yet
    // runs on the tree-walker, as does one whose module will not load; the
    // run's record says which engine ran and why. No script fails to run
    // because of the VM.
    if let (true, None, Some((program, _))) = (wants_module, &module, tree) {
        if let Some(bytes) = kept.take() {
            // The lookup found a module the check meant to check again
            // (warnings, or a version-file pin not in the script). The
            // check has run by now; open the kept bytes, timed as
            // `compile-load` only.
            let load_t = t.start();
            let hash = cig_bytecode::module_hash(&bytes);
            let opened = open_module(bytes, "the kept module");
            if let (true, Ok(opened)) = (may_attach, &opened) {
                attached = attach_native(opened, hash, &mut timing, &config);
            }
            t.end("compile-load", load_t);
            if let Ok(m) = opened {
                module = Some(m);
                chosen.module = Some("cached");
                kept_module = hash;
            }
            // If the open failed (a damaged body): fall through to
            // lower fresh, as a missing module would. The healing path
            // is the same the vm engine took before `kept` was split
            // from `safe_to_use_cached`.
        }
        if module.is_none() {
            // The module is named by what is in it, not by where the
            // script lies: the same script anywhere is the same module.
            // Each stage of the lowering is one phase under `--timings`
            // (`compile-cir`, `compile-passes`, `compile-bytecode`,
            // `compile-verify`, `compile-load`); `compile-keep` here
            // times the store.
            let timings = if t.active() { Some(t) } else { None };
            // A stream leaves nothing behind under `auto`: what it gave is
            // as a rule given once.
            let leaves = !once || engine_choice == EngineArg::Vm;
            let keeps = key.as_ref().filter(|_| leaves);
            if let Some(lowered) = lower_now(program, keeps, warned, t, timings, &mut chosen) {
                lowered_hash = lowered.hash;
                kept_module = lowered.hash.filter(|_| lowered.kept);
                module = Some(lowered.module);
            }
        }
    }
    // What `--engine auto` does after the real work: write the
    // first-sighting mark (`TreeWalkerThenMarkSeen`), spawn a `__lower`
    // child (`TreeWalkerThenLower`), or run the child and wait
    // (`TreeWalkerThenLowerWait`). Nothing else leaves anything behind.
    // A stream leaves nothing: a later run could not be told from this
    // one by its path, and a `__lower` child could not read it.
    let mut after_work = match plan {
        _ if once => None,
        ChoiceOutcome::TreeWalkerThenMarkSeen => Some(AfterWork::MarkSeen),
        ChoiceOutcome::TreeWalkerThenLower => Some(AfterWork::Spawn),
        ChoiceOutcome::TreeWalkerThenLowerWait => Some(AfterWork::SpawnWait),
        _ => None,
    };

    // Everything between the check and the first line of the script: the
    // trial's plan comparison, the run's record and the kernel.
    let begin_t = t.start();
    if let Ok(v) = std::env::var("CIG_MAX_STEPS") {
        if v.trim().parse::<u64>().is_err() {
            let d = crate::diagnostics::usage(format!(
                "CIG_MAX_STEPS=`{v}` is not a step count"
            ))
            .code("E800")
            .with_hint("give a whole number of steps, or 0 to disable the budget; --max-steps does the same");
            report(ctx, &d, None, None);
            return exit::USAGE;
        }
    }
    // The trial: on a cig this script has not been proved on, compare plans
    // with its last good version first, and let that version run it when
    // they differ.
    let trial_mode = if args.no_trial {
        "never".to_string()
    } else if args.trial {
        "always".to_string()
    } else {
        config.get("trial")
    };
    let mut trial_note = None;
    // One look at the run history for the trial and for the sweep below.
    let history = crate::burn::runs::history();
    let last_good = match (script, &script_sha) {
        (Script::Given(given), Some(sha))
            if compiled.is_none()
                && !args.dry_run
                && !pin::dispatched()
                && trial_mode != "never" =>
        {
            let (handed, note, last) = trial_before_run(
                ctx,
                &args,
                given,
                sha,
                parsed.as_ref(),
                &name,
                &trial_mode,
                &history,
            );
            if let Some(code) = handed {
                return code;
            }
            trial_note = note;
            last
        }
        _ => None,
    };

    let mode = if args.dry_run {
        Mode::DryRun
    } else {
        Mode::Run
    };
    // What a run that died in a boxed hop left behind goes before this one
    // starts: its layers were never the pack's.
    history.sweep_dead_layers();
    if let Err(e) = crate::burn::ensure_private_by(&config) {
        eprintln!("{} {e}", ctx.red("error[E707 burn]:"));
        eprintln!("  = explain: cig explain E707");
        return exit::SCRIPT_ERROR;
    }
    // A run holds the tin key's lock from before its first op, so a `cig
    // tin rekey` cannot change the key under it; where the lock cannot be
    // had, the run refuses before anything burns rather than run without
    // its record (#105).
    if !args.dry_run {
        if let Err(e) = crate::burn::seal::hold_shared_rekey_lock() {
            emit_lock_or_strict_error(ctx, &e);
            return exit::SCRIPT_ERROR;
        }
    }
    let mut record = RunRecord::begin_hashed(
        &args.file,
        script_sha.unwrap_or_else(|| sha256("")),
        &args.args,
        if args.dry_run { "dry-run" } else { "run" },
    );
    let made_by = attached.as_ref().and_then(|a| a.made_by.as_deref());
    record.engine = chosen.note(module.is_some(), compiled.is_some(), made_by);
    if let Some(p) = compiled {
        // The script's sha256 as the program's record gives it, at either
        // stage: `cig runs` and `--unburn` see one program.
        record.script_sha256 = p.sha256().to_string();
        record.script = p.name().to_string();
        let mut v = p.summary();
        v["binary"] = serde_json::json!(std::env::current_exe()
            .map(|e| e.to_string_lossy().to_string())
            .unwrap_or_default());
        record.program = Some(v);
    }
    // The record is written now, so `cig runs` lists the run while it
    // runs, but not flushed: a run that burns nothing makes nothing
    // durable. The first burn flushes the record, the run's folder and the
    // index before anything else it does (`Kernel::new_run`).
    let run_dir = if args.dry_run {
        None
    } else {
        if let Err(e) = record.save_unsynced() {
            eprintln!(
                "{} cannot create the run record under {}: {e}",
                ctx.red("error[E802 usage]:"),
                crate::burn::runs::runs_dir().display()
            );
            eprintln!("  = hint: set CIGSCRIPT_HOME to a directory you can write");
            eprintln!("  = explain: cig explain E802");
            return exit::USAGE;
        }
        Some(record.dir())
    };
    let kernel = match run_dir {
        Some(dir) => Kernel::new_run(mode, dir),
        None => Kernel::new(mode, None),
    };
    let kernel = match kernel {
        Ok(k) => k,
        Err(d) => {
            report(ctx, &d, Some(&name), None);
            return exit::USAGE;
        }
    };
    crate::crash::set_active_run(if args.dry_run {
        None
    } else {
        Some(record.id.clone())
    });
    let mut interp = Interp::new(kernel);
    interp.ends_with_the_process();
    interp.script_name = Some(name.clone());
    // A pass that vouches for the script's code reads its file by this
    // path: a stream has none.
    interp.script_path = match once {
        true => None,
        false => std::path::absolute(&args.file).ok(),
    };
    interp.set_args(&args.args);
    if let Some(n) = args.max_steps {
        interp.set_max_steps(n);
    }

    t.end("begin", begin_t);
    let run_t = t.start();
    // A long script's first runs are the tree-walker's. One that goes on for
    // long starts over on the VM, where it did nothing that is done once
    // (decision 0016).
    let mut ended = None;
    let looks = matches!(
        plan,
        ChoiceOutcome::TreeWalkerThenMarkSeen
            | ChoiceOutcome::TreeWalkerThenLower
            | ChoiceOutcome::TreeWalkerThenLowerWait
    ) && !args.dry_run;
    if let (true, None, Some(program)) = (looks, &module, &*parsed) {
        interp.looks_at(looks_after(source.map_or(0, str::len)));
        let result = interp.run_program(program);
        match interp.starts_over() {
            false => ended = Some(result),
            true => {
                chosen.over = Some(interp.steps());
                interp.start_over();
                interp.set_args(&args.args);
                // The script is lowered here and its module kept, or it is
                // known that it cannot be: nothing is left to do at the end.
                after_work = None;
                let timings = if t.active() { Some(t) } else { None };
                let keeps = key.as_ref().filter(|_| !once);
                if let Some(lowered) = lower_now(program, keeps, warned, t, timings, &mut chosen) {
                    lowered_hash = lowered.hash;
                    kept_module = lowered.hash.filter(|_| lowered.kept);
                    module = Some(lowered.module);
                }
            }
        }
    }
    // The module on the VM when the run has one, else the tree on the
    // tree-walker. One of the two is always there: a script without a
    // module was parsed.
    let mut result = match (&module, &*parsed) {
        _ if ended.is_some() => ended.unwrap_or(Ok(())),
        (Some(module), _) => {
            // One count more: the module goes with the process, too.
            std::mem::forget(std::rc::Rc::clone(module));
            let flag = args.feedback.as_ref().map(|f| f.steps);
            let var = crate::vm::feedback::steps_from_env();
            let recorded = feedback_steps(compiled.is_some(), flag, var);
            if let Some(steps) = recorded {
                crate::vm::feedback::record_from_start(&mut interp, steps);
            }
            // The run's samples (decision 0004): armed here, where a `cig
            // run` starts on the VM, and nowhere else. A run that takes no
            // sample pays this and nothing more.
            let late = attached.as_ref().and_then(|a| a.late);
            let slice = attached.as_ref().and_then(|a| a.slice);
            let tries = attached.as_ref().and_then(|a| a.tries);
            if let (Some(late), Some(hash)) = (late, kept_module) {
                let program = std::rc::Rc::as_ptr(module) as usize;
                let apart = crate::interp::Apart::always(late.every);
                interp.arm_samples((late.every, apart), program, hash);
                interp.asks = Some(crate::vm::asking::Asks {
                    first: late.first,
                    alone: 0,
                    a_try: 0,
                    built: None,
                    whom: crate::vm::asking::Whom::TheTin {
                        entry: |module| entry_of(crate::burn::nativecache::find(module)?),
                        again: late.again,
                    },
                    shares: |_| false,
                });
                if let Some(slice) = slice {
                    module.in_slices(slice);
                }
                if tries.is_some() {
                    interp.trying = tries_while_it_runs(None, tries, false);
                }
            } else if let Some(hash) = kept_module {
                if may_sample(
                    compiled.is_some(),
                    args.feedback.is_some(),
                    recorded.is_some(),
                    args.dry_run,
                    config.profile_on(),
                    crate::program::privileged(),
                ) {
                    // A run that has a function to try does that, and is no sample of its build.
                    let has_a_try = attached.as_ref().is_some_and(|a| a.to_try.is_some());
                    let in_parts =
                        !has_a_try && timing.choice.is_some_and(|choice| choice.in_parts);
                    crate::vm::feedback::sample_run(&mut interp, module, hash);
                    interp.asks = asks_while_it_runs(
                        timing.choice.map(|choice| choice.path),
                        attached.as_ref().and_then(|a| a.built),
                        source.as_ref().map_or(0, |s| s.len()),
                    );
                    if goes_by_its_runs(compiled.is_some(), args.feedback.is_some(), args.dry_run) {
                        let path = timing.choice.map(|choice| choice.path);
                        interp.trying = tries_while_it_runs(path, tries, has_a_try)
                            .map(|trying| trying.checking(in_parts));
                    }
                    // A run that is checked comes by from its first steps on.
                    let is_checked = interp.trying.as_ref().is_some_and(|t| t.is_checked());
                    module.in_slices(slice.unwrap_or(match is_checked {
                        true => crate::vm::trying::CHECKED,
                        false => crate::vm::SLICE,
                    }));
                }
            }
            let result = crate::vm::run_script(&mut interp, module);
            let result = result.and_then(|()| interp.printed_it_all());
            took_while_it_ran(&interp, module, &mut attached, &mut timing);
            timing.longer = crate::vm::trying::longer_without(&interp);
            // It was on its native code for a while and then on less of it: its
            // time is no sample of either path.
            if crate::vm::trying::told(&interp).iter().any(|t| t.given_up) {
                timing.on = false;
                timing.choice = None;
            }
            // And so is one that tried a function the compiler's rule had
            // refused, or took the kept profile's yes for it on its way: it
            // was on less of its native code and then on more.
            crate::vm::trying::ends(&mut interp);
            if crate::vm::trying::refused(&interp).is_some_and(|refused| {
                use crate::vm::trying::Stands;
                !matches!(refused.stands, Stands::Held(false) | Stands::CannotBe)
            }) {
                timing.on = false;
                timing.choice = None;
            }
            let (sampled, steps) = (interp.samples.is_some(), interp.steps());
            timing.ends(result.is_ok(), sampled, steps);
            // What follows the script's own work in this interpreter (a
            // chain lit by name, a rollback's compensations) is not sampled,
            // and no recording goes on in it.
            crate::vm::feedback::end(&mut interp);
            result
        }
        (None, Some(program)) => interp.run_program(program),
        (None, None) => Err(Diagnostic::new(
            Kind::Internal,
            "the run has neither a module nor a tree",
        )
        .code("E900")),
    };
    // `cig __feedback --profile` was asked for a profile and wrote none.
    let mut unwritten = false;
    if let Some(asked) = &args.feedback {
        // `cig __feedback`: the record, when the script has ended. It follows
        // the script's own output and comes before what the end of the run
        // writes: a failed run's error and rollback (with anything its
        // `unburn` blocks exhale), a dry run's plan, `--json`'s object.
        let written = match &module {
            Some(module) => crate::vm::feedback::print(
                interp.recordings.as_deref(),
                module,
                asked.only,
                &mut *interp.out,
            ),
            None => writeln!(interp.out, "feedback: the run was not on the VM"),
        }
        .and_then(|()| interp.out.flush());
        // A record that cannot be written changes nothing of the run, and is
        // said. A reader that went away is not an error, as for `exhale`.
        if let Err(e) = written {
            if e.kind() != std::io::ErrorKind::BrokenPipe {
                eprintln!(
                    "{} could not write the feedback record: {e}",
                    ctx.yellow("warning:")
                );
            }
        }
        // The profile is of the same records, read here as the print read
        // them: before a rollback's compensations run in this interpreter.
        if let Some(path) = &asked.profile {
            let written = write_feedback_profile(
                path,
                module.as_deref(),
                interp.recordings.as_deref(),
                lowered_hash,
            );
            if let Err(why) = written {
                match why {
                    Unwritten::None(why) => eprintln!(
                        "{} no feedback profile is written to {}: {why}",
                        ctx.red("error:"),
                        path.display()
                    ),
                    Unwritten::File(why) => eprintln!(
                        "{} could not write the feedback profile to {}: {why}",
                        ctx.red("error:"),
                        path.display()
                    ),
                }
                unwritten = true;
            }
        }
    }
    if result.is_ok() {
        if let Some(chain_name) = &chain {
            result = light_named_chain(&mut interp, chain_name, || match &*parsed {
                Some(program) => Ok(super::chains::declared(program)),
                None => {
                    let text = script.text()?;
                    parse(text)
                        .map(|p| super::chains::declared(&p))
                        .map_err(|d| format!("its script does not parse: {}", d.message))
                }
            });
            result = interp.has_ended(result);
        }
    }
    let _ = interp.out.flush();
    t.end("run", run_t);
    // What the run says of its loader: read once, here, for the record,
    // the counters and `--explain-tiers`.
    let loader_said = LoaderSaid::of(module.as_deref(), compiled.is_some());
    if loader_said.loaded || loader_said.unloaded.is_some() {
        t.native(
            loader_said.loaded,
            loader_said.loader,
            loader_said.unloaded.as_deref(),
        );
    }
    // The burn phase: what the run leaves behind once the program has ended
    // (a rollback, the record, the journal's head, the ledger, the report).
    let burn_t = t.start();

    // The script came to its own end: by no error, and not by `exit`.
    let ended = result.is_ok() && interp.exit_requested.is_none();
    let mut code = match &result {
        Ok(()) => interp.exit_requested.unwrap_or(exit::OK),
        // A check-family error reached at run time (`--no-check`, or a
        // name the checker could not see) exits like the checker would.
        Err(d) if d.kind == crate::diagnostics::Kind::Check => exit::SYNTAX_ERROR,
        Err(_) => exit::SCRIPT_ERROR,
    };
    let mut rolled_back = None;
    // The error as it was shown, where that is not as the run raised it:
    // a program lowered from another file shows the place in that file
    // (section `written`, decision 0021), and the run's record keeps it so.
    let mut as_written: Option<Diagnostic> = None;
    if let Err(d) = &result {
        // Only an error reads the section. A program without one, and a
        // script, go the way they always went.
        let written = compiled.and_then(|p| p.written());
        let placed = match &written {
            Some(Ok(w)) => w.shown(d).map(|shown| (*w, shown)),
            _ => None,
        };
        if let Some((w, shown)) = placed {
            report(ctx, &shown, Some(&name), Some(w.text()));
            as_written = Some(shown);
        } else {
            // A section that does not read never hides the program's own
            // error: it is shown in the script, and the reason is said.
            let note = match &written {
                Some(Err(e)) => Some(format!(
                    "the place is shown as lowered: this program's written section is damaged (E1050): {e}"
                )),
                _ => None,
            };
            // The quoted line comes from the script's text; a stage `b`
            // program whose `source` section does not match still reports
            // its own error, without the line, and says why.
            match script.text() {
                Ok(text) => report_inner(ctx, d, Some(&name), Some(text), note.as_deref()),
                Err(e) => report_noted(
                    ctx,
                    d,
                    Some(&name),
                    &format!(
                        "the line is not shown: this program's source section is damaged (E1050): {e}"
                    ),
                ),
            }
        }
        if !args.dry_run && !args.no_rollback && !interp.kernel.journal().is_empty() {
            // Compensations run in place, newest first, in this interpreter
            // with an ephemeral kernel standing in for the real one.
            let mut real = std::mem::replace(&mut interp.kernel, Kernel::ephemeral(Mode::Run));
            let rep =
                real.rollback_with(&mut |c| interp.run_compensation(c).map_err(|e| e.message));
            interp.kernel = real;
            if !ctx.json {
                eprintln!("{}", ctx.bold("unburn: rolling back this run's burns"));
                for (label, text) in &rep.actions {
                    eprintln!("  {} {text}", super::runs::paint_action(ctx, label));
                }
            }
            rolled_back = Some(rep);
        }
    }

    if args.dry_run {
        print_plan_with_pack(
            ctx,
            interp.kernel.dry_run_plan().collect(),
            "dry-run plan",
            "would burn",
            interp.kernel.pack(),
        );
    }
    let intents: Vec<&PlannedOp> = interp.kernel.intents().collect();
    if !intents.is_empty() {
        print_plan(
            ctx,
            intents.clone(),
            "unlit intents",
            "declared, never burned",
        );
    }

    if !args.dry_run {
        record.burns = interp.kernel.journal().len();
        record.no_rollback = args.no_rollback;
        record.irreversible = interp.kernel.irreversible;
        record.pack = interp
            .kernel
            .pack()
            .map(<[std::path::PathBuf]>::to_vec)
            .unwrap_or_default();
        record.rolled_back = rolled_back.as_ref().is_some_and(|r| !r.restored.is_empty());
        record.rollback_failed = rolled_back
            .as_ref()
            .map(|r| r.failed.clone())
            .unwrap_or_default();
        record.rollback_took = rolled_back.as_ref().map(|r| r.took.len()).unwrap_or(0);
        let (status, error) = match &result {
            Ok(()) => ("ok", None),
            Err(d) => (
                if !record.rollback_failed.is_empty() {
                    "rollback_incomplete"
                } else if record.rolled_back {
                    "rolled_back"
                } else {
                    "error"
                },
                Some(d.message.clone()),
            ),
        };
        if let Err(d) = &result {
            let mut v = serde_json::to_value(as_written.as_ref().unwrap_or(d)).unwrap_or_default();
            v["file"] = serde_json::Value::String(name.clone());
            record.diagnostic = Some(v);
        }
        record.trial = trial_note.clone();
        // A run that burned nothing wrote no journal line: it has no head,
        // and the ledger has nothing to keep for it (#129).
        let wrote = !interp.kernel.journal().wrote_nothing();
        record.journal_head = wrote.then(|| interp.kernel.journal().head().to_string());
        let took = crate::vm::asking::took(&interp);
        if took.is_some() || chosen.over.is_some() {
            let made_by = took.map(|took| took.made_by.as_str());
            record.engine = chosen.note(module.is_some(), false, made_by);
        }
        loader_said.note(&mut record.engine);
        record.finish(status, error);
        // The ledger: where this run's record ended, under this machine's
        // key, so a journal cut short or swapped is caught later.
        if wrote && interp.kernel.journal().format() >= 3 {
            if let Err(e) = crate::burn::ledger::append(
                "run",
                &record.id,
                interp.kernel.journal().head(),
                &record.status,
                interp.kernel.journal().chain().lines as u64,
            ) {
                eprintln!("{} could not write the ledger: {e}", ctx.yellow("warning:"));
            }
        }
        if !record.rolled_back && !interp.kernel.journal().is_empty() {
            if let Err(e) = interp.kernel.journal().write_after_state() {
                eprintln!(
                    "{} could not record the run's after-state: {e}",
                    ctx.yellow("warning:")
                );
            }
        }
        // A run that burned is finished durably, as it always was; one that
        // burned nothing is finished as it began, unflushed.
        let durable = interp.kernel.journal().record_durable();
        let save = |r: &RunRecord| {
            if durable {
                r.save()
            } else {
                r.save_unsynced()
            }
        };
        if let Err(e) = save(&record) {
            eprintln!(
                "{} could not finish the run record: {e}",
                ctx.yellow("warning:")
            );
        } else if args.pin {
            // `--pin`: the run is kept whatever the budget says, as if
            // `cig runs pin <id>` had been said once it ended.
            let marker = record.dir().join(crate::burn::runs::PIN_FILE);
            match std::fs::write(&marker, format!("{}\n", chrono::Utc::now().to_rfc3339())) {
                Ok(()) => crate::burn::runs_index::upsert(&record),
                Err(e) => eprintln!(
                    "{} could not pin {}: {e}",
                    ctx.yellow("warning:"),
                    record.id
                ),
            }
        }
        // The inbox of this run's hops, if a hop died with it still there.
        let _ = crate::burn::overlay::remove_tree_force(&crate::burn::overlay::inbox_dir(
            &record.dir(),
        ));
        save_intents(&record, &interp);
        settle_own_bugs(ctx, &result, rolled_back.as_ref(), &interp, &record);
        // The run is over: its journal is kept compressed (#147).
        crate::burn::pack::settle(&record.dir());
        // A run that a hop of another cig started reports to its parent
        // (the burn protocol): the parent's rollback puts this run back
        // through this run's own journal, which is exact.
        if result.is_ok() && !interp.kernel.journal().is_empty() {
            if let Some(report) = std::env::var_os(crate::burn::protocol::ENV) {
                let me = std::env::current_exe()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_else(|_| "cig".to_string());
                // A program takes `--unburn`: its first word is its own.
                let line = match compiled {
                    Some(p) => serde_json::json!({
                        "op": "compensate",
                        "label": format!("{} (run {})", p.name(), record.id),
                        "undo": [me, "--unburn", record.id],
                    }),
                    None => serde_json::json!({
                        "op": "compensate",
                        "label": format!("cig run {name} (run {})", record.id),
                        "undo": [me, "unburn", record.id],
                    }),
                };
                use std::io::Write as _;
                if let Ok(mut f) = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(report)
                {
                    let _ = writeln!(f, "{line}");
                }
            }
        }
        // The fallback: the run failed on this cig after burns that all came
        // back, and the script has a last good version on the shelf. Run it
        // there. Never after an irreversible op: a trial never repeats one.
        if let (Err(d), Some((last, bin))) = (&result, &last_good) {
            let clean = rolled_back.as_ref().is_some_and(|r| r.failed.is_empty())
                || interp.kernel.journal().is_empty();
            let current = Version::current();
            if interp.kernel.irreversible == 0 && clean && !args.no_rollback {
                eprintln!(
                    "{} {current}: failed ({}); rolled back ({} op{}); trying cig {last}, the last good version for this script",
                    ctx.bold("trial:"),
                    truncate_message(&d.message),
                    interp.kernel.journal().len(),
                    if interp.kernel.journal().len() == 1 { "" } else { "s" }
                );
                record.trial = Some(serde_json::json!({
                    "fallback": last.to_string(),
                    "failed_on": current.to_string(),
                    "rolled_back_ops": interp.kernel.journal().len(),
                }));
                let _ = save(&record);
                humidor::touch(last);
                let fallback = match humidor::dispatch_run(bin, args.engine.map(EngineArg::as_str))
                {
                    Ok(code) => code,
                    Err(e) => {
                        eprintln!("{} {e}", ctx.red("error[E807 usage]:"));
                        exit::USAGE
                    }
                };
                if fallback == exit::OK {
                    eprintln!(
                        "{} this script works on cig {last} and not on {current}; cig report {} bundles the failure for an issue",
                        ctx.bold("trial:"),
                        record.id
                    );
                } else {
                    eprintln!(
                        "{} this script failed on cig {last} too (exit {fallback}); cig report {} bundles the failure on {current}",
                        ctx.bold("trial:"),
                        record.id
                    );
                }
                return fallback;
            } else if interp.kernel.irreversible > 0 {
                eprintln!(
                    "{} the failed run did {} irreversible op{}; not trying it again on cig {last} (a trial never repeats one)",
                    ctx.dim("trial:"),
                    interp.kernel.irreversible,
                    if interp.kernel.irreversible == 1 { "" } else { "s" }
                );
            }
        }
        if ctx.json {
            let obj = serde_json::json!({
                "run": record,
                "rollback": rolled_back,
                "intents": interp.kernel.intents().collect::<Vec<_>>(),
            });
            outln!("{}", serde_json::to_string(&obj).unwrap_or_default());
        } else if result.is_ok() && !interp.kernel.journal().is_empty() {
            eprintln!(
                "{}",
                ctx.dim(&format!(
                    "burned {} op{} ({} irreversible), run {}",
                    interp.kernel.journal().len(),
                    if interp.kernel.journal().len() == 1 {
                        ""
                    } else {
                        "s"
                    },
                    interp.kernel.irreversible,
                    record.id
                ))
            );
        }
    } else if ctx.json {
        let obj = serde_json::json!({
            "mode": "dry-run",
            "ok": result.is_ok(),
            "plan": interp.kernel.dry_run_plan().collect::<Vec<_>>(),
            "intents": interp.kernel.intents().collect::<Vec<_>>(),
        });
        outln!("{}", serde_json::to_string(&obj).unwrap_or_default());
    }
    if let Err(d) = &result {
        if d.kind == Kind::Burn {
            code = exit::SCRIPT_ERROR;
        }
    }
    t.end("burn", burn_t);
    // Under `--engine auto` what is left behind happens after the
    // script's own work, so nothing it prints or burns waits on it: a
    // first sighting writes the mark, a second sighting starts (or
    // waits for) the `__lower` child. A failure to write the mark or
    // to spawn changes nothing about the run.
    if let Some(step) = after_work {
        match step {
            AfterWork::MarkSeen => {
                // A script that is not a regular file (a pipe, a
                // process substitution, `/dev/stdin`) is not keyed by
                // the bytes a later run will see, so a mark for it
                // would linger: no mark for it, as no child either.
                if let Some(key) = &key {
                    if is_regular_file(&args.file) {
                        let _ = modcache::mark_seen(key);
                    }
                }
            }
            AfterWork::Spawn => spawn_background_lower(&args.file),
            AfterWork::SpawnWait => lower_in_foreground(&args.file),
        }
    }
    // A suite's run, with samples of its own measure, keeps none of them.
    if attached.as_ref().is_some_and(|a| a.late.is_some()) {
        return code;
    }
    // The end of a run: what its samples found is kept, and where they
    // agree with the kept profile a compiler may be asked
    // ([`keep_and_ask`]). `--explain-tiers` watches that, and says last,
    // after everything else the run prints, what this run was. What it
    // says is read here, when the script's work is done and before the
    // run keeps or starts anything: so it is of this run, and not of
    // what the run leaves for the next. A run without the flag takes
    // the other way, which reads none of it.
    if args.explain_tiers {
        use super::tiers;
        let bytes = source.as_ref().map_or(0, |s| s.len());
        let mut watch = Explaining {
            before: (None, None),
            seen: tiers::Seen {
                script: name.clone(),
                what: match (compiled.is_some(), args.dry_run, once) {
                    (true, _, _) => tiers::What::Compiled,
                    (_, true, _) => tiers::What::DryRun,
                    (_, _, true) => tiers::What::Stream,
                    _ => tiers::What::Script,
                },
                on_vm: module.is_some(),
                engine: engine_choice,
                chosen_by: chosen_by(args.engine, &config),
                no_check: args.no_check,
                auto_lower,
                plan,
                module: chosen.module,
                why_tree: chosen.why_tree.clone(),
                bytes,
                long: bytes > LOWERED_AT_ONCE,
                module_kept: kept_module.is_some(),
                loads: crate::native::KEEPS,
                raised: crate::program::privileged(),
                native_off: !crate::program::native_by_env(),
                recorded: args.feedback.is_some()
                    || crate::vm::feedback::steps_from_env().is_some(),
                entry: match (compiled, timing.choice) {
                    (Some(_), _) => tiers::Entry::None,
                    (None, Some(choice)) if choice.path == crate::pace::Path::Bytecode => {
                        tiers::Entry::Without
                    }
                    (None, _) => entry_seen(attached.as_ref(), kept_module),
                },
                paced: None,
                worked: module.as_ref().and_then(|module| module.native_worked()),
                during: crate::vm::asking::told(&interp).to_vec(),
                began_on: attached.as_ref().and_then(|a| a.began_on),
                over: chosen.over,
                warm: config.warm(),
                profile_on: config.profile_on(),
                told: None,
                ask_bucket: crate::burn::profiles::ask_bucket(bytes),
                agreed: false,
                asked: None,
                unloaded: loader_said.unloaded.clone(),
            },
        };
        if let Some(module) = &module {
            let built = attached.as_ref().and_then(|a| a.built);
            let left = keep_and_ask(
                &mut interp,
                module,
                built.as_ref(),
                bytes,
                &args.file,
                &config,
                ended,
                &mut watch,
            );
            timing.keep(kept_module, left, &config);
        }
        watch.seen.paced = paced_seen(&timing, kept_module);
        let explained = tiers::explain(&watch.seen);
        match ctx.json {
            true => outln!("{}", tiers::json(&explained)),
            false => tiers::lines(&explained)
                .iter()
                .for_each(|line| eprintln!("{line}")),
        }
    } else if let Some(module) = &module {
        let built = attached.as_ref().and_then(|a| a.built);
        let bytes = source.as_ref().map_or(0, |s| s.len());
        let left = keep_and_ask(
            &mut interp,
            module,
            built.as_ref(),
            bytes,
            &args.file,
            &config,
            ended,
            &mut (),
        );
        timing.keep(kept_module, left, &config);
    }
    // The run is over: what came of an entry in the native cache is said
    // here, as it is on every earlier way out of this function.
    drop(attached);
    // A run that did not end with 0 ends with its own status. One that did,
    // and whose profile `cig __feedback --profile` did not write, does not
    // end as if it had been written.
    if unwritten && code == exit::OK {
        return exit::SCRIPT_ERROR;
    }
    code
}

/// What `--engine auto` leaves behind after the script's own work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AfterWork {
    /// First sighting: write `<key>.seen` beside the modules.
    MarkSeen,
    /// Second sighting: start `cig __lower` in the background.
    Spawn,
    /// `auto_lower = wait`: run `cig __lower` as a child and wait.
    SpawnWait,
}

/// Whose fault was it, and did cig keep its promises? A cough, a runtime
/// or type error in the script is the script's business. An internal error
/// (E900) is cig's, and so is anything a tripwire finds after the work:
/// each becomes a report in the ashtray, said in one line, under the
/// person's consent. Nothing here changes the run's outcome.
fn settle_own_bugs(
    ctx: &Ctx,
    result: &Result<(), Diagnostic>,
    rolled_back: Option<&crate::burn::journal::RollbackReport>,
    interp: &Interp,
    record: &RunRecord,
) {
    let mut found: Vec<Finding> = Vec::new();
    if let Err(d) = result {
        if d.kind == Kind::Internal {
            found.push(Finding {
                kind: ReportKind::Internal,
                location: format!("{} internal error", d.code),
                title: d.message.clone(),
                details: Some(serde_json::to_value(d).unwrap_or_default()),
            });
        }
    }
    let journal = interp.kernel.journal();
    let mut trips = Vec::new();
    if let Some(rep) = rolled_back {
        trips.extend(crate::tripwire::after_rollback(journal, rep));
    }
    if !journal.is_empty() {
        trips.extend(crate::tripwire::journal_reread(journal));
        let sample =
            crate::tripwire::sample_size(&crate::config::Config::load().get("verify_sample"));
        if sample > 0 {
            trips.extend(crate::tripwire::tin_sample(journal));
            trips.extend(crate::tripwire::tin_random_sample(sample));
        }
    }
    for (check, what) in &interp.kernel.trips {
        trips.push(crate::tripwire::Trip {
            check,
            what: what.clone(),
            details: serde_json::json!({}),
        });
    }
    found.extend(trips.into_iter().map(Finding::from_trip));
    settle_findings(ctx, found, record, journal);
}

/// One thing cig found wrong with itself, before it is a report: its text
/// still names the person's paths.
pub(crate) struct Finding {
    kind: ReportKind,
    location: String,
    title: String,
    details: Option<serde_json::Value>,
}

impl Finding {
    fn from_trip(t: crate::tripwire::Trip) -> Finding {
        Finding {
            kind: ReportKind::Tripwire,
            location: format!("tripwire {}", t.check),
            title: t.what,
            details: Some(serde_json::json!({"check": t.check, "found": t.details})),
        }
    }
}

/// The tripwires' findings after a rollback outside a run (`cig unburn`):
/// reports, like a run's.
pub(crate) fn settle_trips(
    ctx: &Ctx,
    trips: Vec<crate::tripwire::Trip>,
    record: &RunRecord,
    journal: &crate::burn::journal::Journal,
) {
    settle_findings(
        ctx,
        trips.into_iter().map(Finding::from_trip).collect(),
        record,
        journal,
    );
}

/// Each finding becomes a report: the repro built from the journal with
/// placeholder paths, and the same placeholders standing in for the
/// person's paths everywhere the report names one (its title, its details,
/// the working directory), before the fingerprint is taken. Then queued
/// and settled under the person's consent.
fn settle_findings(
    ctx: &Ctx,
    found: Vec<Finding>,
    record: &RunRecord,
    journal: &crate::burn::journal::Journal,
) {
    use crate::crash::CrashReport;
    for f in found {
        let (check, expect) = match f.kind {
            ReportKind::Tripwire => {
                let c = f
                    .details
                    .as_ref()
                    .and_then(|d| d["check"].as_str())
                    .unwrap_or("")
                    .to_string();
                (format!("tripwire:{c}"), format!("the `{c}` tripwire trips"))
            }
            ReportKind::Internal => (
                "internal".to_string(),
                "an internal error (E900)".to_string(),
            ),
            _ => ("crash".to_string(), "a crash".to_string()),
        };
        let (repro, mut mapping) = match crate::repro::build(record, journal, &check, &expect) {
            Some((x, m)) => (Some(x), m),
            None => (None, crate::repro::Mapping::for_run(record, journal)),
        };
        let title = mapping.anonymise_text(&f.title);
        let details = f.details.map(|mut d| {
            mapping.anonymise_value(&mut d);
            d
        });
        let mut r = CrashReport::new(
            f.kind,
            &f.location,
            &title,
            details,
            Some(record.id.clone()),
        );
        r.cwd = mapping.map(std::path::Path::new(&record.cwd));
        r.repro = repro;
        if let Err(e) = crate::ashtray::queue(&mut r) {
            eprintln!(
                "{} cig noticed something it got wrong and could not save the report: {e}",
                ctx.yellow("warning:")
            );
            continue;
        }
        super::crash::settle_new(ctx, &mut r);
    }
}

fn save_intents(record: &RunRecord, interp: &Interp) -> Option<()> {
    let intents: Vec<&PlannedOp> = interp.kernel.intents().collect();
    if intents.is_empty() {
        return None;
    }
    let mut text = String::new();
    for i in intents {
        text.push_str(&serde_json::to_string(i).ok()?);
        text.push('\n');
    }
    std::fs::write(record.dir().join("intents.jsonl"), text).ok()
}

fn print_plan(ctx: &Ctx, ops: Vec<&PlannedOp>, title: &str, verb: &str) {
    print_plan_with_pack(ctx, ops, title, verb, None)
}

fn print_plan_with_pack(
    ctx: &Ctx,
    ops: Vec<&PlannedOp>,
    title: &str,
    verb: &str,
    pack: Option<&[std::path::PathBuf]>,
) {
    if ctx.json {
        return;
    }
    eprintln!(
        "{}",
        ctx.bold(&format!(
            "{title}: {} op{}",
            ops.len(),
            if ops.len() == 1 { "" } else { "s" }
        ))
    );
    if let Some(roots) = pack {
        eprintln!(
            "  {} {}",
            ctx.dim("pack:"),
            roots
                .iter()
                .map(|r| crate::crash::tilde(r))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    for op in ops {
        let tag = if op.reversible {
            ctx.dim("reversible  ")
        } else if op.compensated {
            ctx.green("compensated ")
        } else {
            ctx.yellow("irreversible")
        };
        let owner = op
            .owner
            .as_ref()
            .map(|o| ctx.dim(&format!("  [{o}]")))
            .unwrap_or_default();
        eprintln!("  {:>4}  {tag}  {}{owner}", op.seq, op.summary);
    }
    if verb == "would burn" {
        eprintln!("{}", ctx.dim("nothing was changed"));
    }
}

/// After the script has run, find the named chain in its globals and light it.
/// `declared` lists the script's top-level chains for the hint when the
/// name is not one; it is asked for only then.
fn light_named_chain(
    interp: &mut Interp,
    name: &str,
    declared: impl FnOnce() -> Result<Vec<super::chains::ChainInfo>, String>,
) -> Result<(), Diagnostic> {
    let value = match interp.globals.get(name) {
        Some(v @ crate::value::Value::Chain(_)) => v,
        Some(other) => {
            return Err(Diagnostic::new(
                Kind::Runtime,
                format!("`{name}` is a {}, not a chain", other.type_name()),
            ))
        }
        None => {
            let mut d = Diagnostic::new(
                Kind::Usage,
                format!("no chain named `{name}` in this script"),
            )
            .code("E804");
            d = match declared() {
                Ok(c) if c.is_empty() => d.with_hint("declare one with: chain name { step, step }"),
                Ok(c) => d.with_hint(format!(
                    "chains here: {}",
                    c.into_iter().map(|c| c.name).collect::<Vec<_>>().join(", ")
                )),
                Err(e) => d.with_hint(format!(
                    "its chains cannot be listed: this program's source section is damaged (E1050): {e}"
                )),
            };
            return Err(d);
        }
    };
    let light = interp
        .globals
        .get("light")
        .expect("light is in the prelude");
    interp
        .call(&light, vec![value], Default::default())
        .map(|_| ())
}

fn sha256(source: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(source.as_bytes()))
}

fn truncate_message(m: &str) -> String {
    crate::crash::truncate(m, 120)
}

/// One use, as `cig check --json` lists it.
fn use_json(u: &crate::since::Use) -> serde_json::Value {
    let mut v = serde_json::json!({"what": u.what, "since": u.since.to_string()});
    if !u.readings.is_empty() {
        v["at_most"] = u.at_most.to_string().into();
        v["readings"] = u
            .readings
            .iter()
            .map(|(row, since)| serde_json::json!({"what": row, "since": since.to_string()}))
            .collect();
        v["own_field"] = u.own_field.into();
    }
    v
}

/// E309: the script uses something newer than its pin allows.
///
/// A method is known by its name alone: on a receiver the text does not
/// give the kind of, `xs.inc("a")` is `map.inc` or the function a map of
/// the script's holds under `inc`, and only the first needs a release. So
/// such a call is held to the oldest method of its name, and what is said
/// names both readings. Where the script's own text gives a map a key or
/// a field called `inc`, it has answered that itself and nothing is said
/// (`since::Use::own_field`); `cig pin` counts the method all the same.
fn pin_warnings(program: &Program, pin: Option<&Pin>, name: &str) -> Vec<Diagnostic> {
    let Some(pin) = pin else {
        return Vec::new();
    };
    let floor = pin.constraint.floor();
    crate::since::uses(program)
        .into_iter()
        .filter(|u| u.since > floor)
        .map(|u| {
            let (message, hint) = if u.readings.is_empty() {
                (
                    format!(
                        "`{}` arrived in cig {}, and the script is pinned to {} (which allows {})",
                        u.what, u.since, pin.constraint, floor
                    ),
                    format!(
                        "cig pin {name} --to >={} raises the pin; the pinned version would refuse this",
                        u.since
                    ),
                )
            } else {
                let called = u.what.trim_start_matches('.').trim_end_matches("()");
                let oldest: Vec<&str> = u
                    .readings
                    .iter()
                    .filter(|(_, since)| *since == u.since)
                    .map(|(row, _)| *row)
                    .collect();
                (
                    format!(
                        "`{}` is `{}`, which arrived in cig {}, or a function called `{called}` that a map of the script's holds, and the script is pinned to {} (which allows {})",
                        u.what,
                        oldest.join("` or `"),
                        u.since,
                        pin.constraint,
                        floor
                    ),
                    format!(
                        "cig pin {name} --to >={} raises the pin, which the method needs; a map's own function runs on the pinned version as it is",
                        u.at_most
                    ),
                )
            };
            Diagnostic::new(Kind::Check, message)
                .code("E309")
                .at(u.span)
                .with_hint(hint)
        })
        .collect()
}

/// Before a real run: find the script's last good version and, when this
/// cig is newer and that version is on the shelf, compare the two plans.
/// Returns the exit status when the run was handed to the last good
/// version, the note for the run record, and the last good version with
/// its binary for the fallback.
///
/// The last good version reads the script by its path, for the comparison
/// and again when the run is handed to it. A script that came from a
/// stream cannot be read again, so where that version is on the shelf (or
/// `--trial` would fetch it) the run is refused before anything of it has
/// run (E810), and the returned status is that refusal's.
///
/// `source_sha` is the sha256 of the script's text, which every run has
/// taken by now: of a large script it is a good part of the start, more
/// than any of what is done with it here.
#[allow(clippy::too_many_arguments)]
fn trial_before_run(
    ctx: &Ctx,
    args: &super::RunArgs,
    script: &ScriptText,
    source_sha: &str,
    program: Option<&Program>,
    name: &str,
    mode: &str,
    history: &crate::burn::runs::History,
) -> (
    Option<i32>,
    Option<serde_json::Value>,
    Option<(Version, std::path::PathBuf)>,
) {
    let source = script.text();
    let Some((last, run_id)) = history.last_good(source_sha) else {
        return (None, None, None);
    };
    let current = Version::current();
    if last >= current {
        return (None, None, None);
    }
    if script.once() && (mode == "always" || humidor::binary(&last).is_some()) {
        let d = crate::script::stream_refusal(
            script.path(),
            &format!(
                "this script last went through on cig {last} (run {run_id}), and the trial has that cig read it for the comparison"
            ),
            "that cig could not read it again",
            "save the script to a file and run that, or give --no-trial to run it on this cig alone",
        );
        report(ctx, &d, None, None);
        return (Some(exit::USAGE), None, None);
    }
    let bin = match humidor::binary(&last) {
        Some(b) => b,
        None if mode == "always" => {
            let repo = Config::load().get("issues_repo");
            eprintln!(
                "{}",
                ctx.dim(&format!(
                    "trial: cig {last}, the last good version for this script, is not in the humidor; fetching it from {repo}"
                ))
            );
            match humidor::add(&repo, &last) {
                Ok(_) => match humidor::binary(&last) {
                    Some(b) => b,
                    None => return (None, None, None),
                },
                Err(e) => {
                    eprintln!("{} {e}", ctx.yellow("trial skipped:"));
                    return (
                        None,
                        Some(serde_json::json!({"last_good": last.to_string(), "skipped": e})),
                        None,
                    );
                }
            }
        }
        None => {
            eprintln!(
                "{}",
                ctx.dim(&format!(
                    "trial skipped: this script last went through on cig {last} (run {run_id}), which is not in the humidor; cig versions add {last} enables the trial"
                ))
            );
            return (
                None,
                Some(
                    serde_json::json!({"last_good": last.to_string(), "skipped": "not in the humidor"}),
                ),
                None,
            );
        }
    };
    let (here_v, there_v) = (current.to_string(), last.to_string());
    if let Some(r) = trial::remembered(source_sha, &args.args, &here_v, &there_v) {
        if r.same {
            eprintln!(
                "{}",
                ctx.dim(&format!(
                    "trial: identical plans ({} op{}) on {last} and {current}, remembered: nothing the script read has changed; running on {current}",
                    r.ops,
                    if r.ops == 1 { "" } else { "s" }
                ))
            );
            let note = serde_json::json!({
                "compared": [last.to_string(), current.to_string()],
                "same": true,
                "ran_on": current.to_string(),
                "ops": r.ops,
                "remembered": true,
            });
            return (None, Some(note), Some((last, bin)));
        }
    }
    eprintln!(
        "{}",
        ctx.dim(&format!(
            "trial: this script last went through on cig {last} (run {run_id}); comparing its plan with {current}"
        ))
    );
    // The plan here is the tree-walker's, from the script's tree: the
    // run's own when it parsed one, else parsed now (a run that started
    // from its module in the tin has none). The script passed the check
    // when its module was made, so its names are resolved as an unchecked
    // run's are.
    let parsed_now;
    let program = match program {
        Some(p) => p,
        None => match parse(source) {
            Ok(p) => {
                check::resolve(&p);
                parsed_now = p;
                &parsed_now
            }
            Err(d) => {
                eprintln!("{} {}", ctx.yellow("trial skipped:"), d.message);
                return (
                    None,
                    Some(serde_json::json!({"last_good": last.to_string(), "skipped": d.message})),
                    Some((last, bin)),
                );
            }
        },
    };
    let (mine, recorded) = trial::plan_here_recorded(program, name, &args.args, args.max_steps);
    let mine = match mine {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{} {e}", ctx.yellow("trial skipped:"));
            return (
                None,
                Some(serde_json::json!({"last_good": last.to_string(), "skipped": e})),
                Some((last, bin)),
            );
        }
    };
    let theirs = match trial::plan_with(&bin, &args.file, &args.args) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{} {e}", ctx.yellow("trial skipped:"));
            return (
                None,
                Some(serde_json::json!({"last_good": last.to_string(), "skipped": e})),
                Some((last, bin)),
            );
        }
    };
    let diff = trial::diff(&mine, &theirs);
    trial::remember(
        recorded,
        &args.file,
        &bin,
        source_sha,
        &args.args,
        &here_v,
        &there_v,
        &trial::Remembered {
            same: diff.is_empty(),
            ops: mine.len(),
            diff: diff.clone(),
        },
    );
    if diff.is_empty() {
        eprintln!(
            "{}",
            ctx.dim(&format!(
                "trial: identical plans ({} op{}) on {last} and {current}; running on {current}",
                mine.len(),
                if mine.len() == 1 { "" } else { "s" }
            ))
        );
        let note = serde_json::json!({
            "compared": [last.to_string(), current.to_string()],
            "same": true,
            "ran_on": current.to_string(),
            "ops": mine.len(),
        });
        return (None, Some(note), Some((last, bin)));
    }
    eprintln!(
        "{} cig {last} plans {} op{}; {current} plans {}:",
        ctx.bold("trial:"),
        theirs.len(),
        if theirs.len() == 1 { "" } else { "s" },
        mine.len()
    );
    for line in &diff {
        eprintln!("  {line}");
    }
    eprintln!(
        "{} running on cig {last}, the version this script was proved on; cig run --no-trial {name} runs it on {current}",
        ctx.bold("trial:")
    );
    humidor::touch(&last);
    match humidor::dispatch_run(&bin, args.engine.map(EngineArg::as_str)) {
        Ok(code) => (Some(code), None, None),
        Err(e) => {
            eprintln!("{} {e}", ctx.red("error[E807 usage]:"));
            (Some(exit::USAGE), None, None)
        }
    }
}

#[cfg(test)]
mod engine_tests {
    use super::*;

    /// A run takes samples only where it is a `cig run` of a script: not a
    /// compiled program's, not one `cig __feedback` or the variable
    /// records, not with the setting off, and not with raised rights.
    #[test]
    fn only_an_ordinary_run_with_the_setting_on_and_no_raised_rights_takes_samples() {
        assert!(
            may_sample(false, false, false, false, true, false),
            "an ordinary run"
        );
        for (off, what) in [
            (
                may_sample(true, false, false, false, true, false),
                "a compiled program",
            ),
            (
                may_sample(false, true, false, false, true, false),
                "`cig __feedback`",
            ),
            (
                may_sample(false, false, true, false, true, false),
                "`CIG_INTERNAL_FEEDBACK`",
            ),
            (
                may_sample(false, false, false, true, true, false),
                "a dry run",
            ),
            (
                may_sample(false, false, false, false, false, false),
                "the setting off",
            ),
            (
                may_sample(false, false, false, false, true, true),
                "raised rights",
            ),
        ] {
            assert!(!off, "{what}");
        }
    }

    /// A recording asked for before the run is of the bytecode from the
    /// first instruction: such a run attaches no entry of the native
    /// cache, whether the command asked or the variable did.
    #[test]
    fn a_run_recorded_from_its_first_instruction_attaches_nothing() {
        // The command (`args.feedback`), and a compiled program.
        assert!(may_attach_native(false, false), "an ordinary run");
        assert!(!may_attach_native(false, true), "`cig __feedback`");
        assert!(!may_attach_native(true, false), "a compiled program");
        assert!(!may_attach_native(true, true));
        // The variable.
        assert!(attaches_by_env(true, false), "an ordinary run");
        assert!(!attaches_by_env(true, true), "`CIG_INTERNAL_FEEDBACK`");
        assert!(!attaches_by_env(false, false), "native code turned off");
        assert!(!attaches_by_env(false, true));
    }

    #[test]
    fn a_compiled_program_is_never_asked_to_record() {
        for asked in [None, Some(1), Some(crate::vm::feedback::WHOLE)] {
            assert_eq!(feedback_steps(true, None, asked), None, "{asked:?}");
            assert_eq!(feedback_steps(true, asked, None), None, "{asked:?}");
        }
    }

    /// The stats line says `loaded=yes` for native code the program holds
    /// when the run has ended, and for nothing else.
    #[test]
    fn the_stats_line_says_loaded_only_for_code_the_program_holds() {
        // None held: nothing was offered, the run never asked for it, or
        // the system refused the mapping.
        assert_eq!(native_worked_line(None), (false, 0, 0, 0, 0));
        // Held, with no body entered yet; and with two that counted steps.
        let worked = |entered, steps, refused| {
            Some(crate::vm::Worked {
                entered,
                steps,
                refused,
                ..crate::vm::Worked::default()
            })
        };
        assert_eq!(native_worked_line(worked(0, 0, 0)), (true, 0, 0, 0, 0));
        assert_eq!(native_worked_line(worked(2, 77, 0)), (true, 2, 77, 0, 0));
    }

    /// The line's first five fields, the last of them the functions
    /// whose body was asked for and not used: read from the program's
    /// `Worked`, and three zeros after `loaded=no` with none. The two
    /// that follow are of the typed entries.
    #[test]
    fn a_suite_says_when_native_code_comes_and_whether_it_comes_again() {
        let at = |said: &str| comes_at(said).map(|at| (at.first, at.every, at.again));
        assert_eq!(at("3:1"), Some((3, 1, 0)));
        assert_eq!(at("3:1:5"), Some((3, 1, 5)));
        for wrong in ["", "3", "3:", "3:x", "3:1:", "3:1:x", "3:1:5:2"] {
            assert_eq!(at(wrong), None, "{wrong:?}");
        }
    }

    #[test]
    fn the_stats_line_has_five_fields_and_says_what_was_refused() {
        let worked = crate::vm::Worked {
            entered: 2,
            steps: 77,
            refused: 1,
            ..crate::vm::Worked::default()
        };
        assert_eq!(native_worked_line(Some(worked)), (true, 2, 77, 1, 0));
        assert_eq!(
            stats_line(3, native_worked_line(Some(worked)), 0, "no"),
            "attached=3 loaded=yes entered=2 steps=77 refused=1 entries=0 unit=no closed=0\n"
        );
        // Calls that the VM made for machine code are said where there are any.
        let line = |carried| {
            let held = crate::vm::Worked { carried, ..worked };
            with_the_carried(
                stats_line(3, native_worked_line(Some(held)), 0, "no"),
                Some(held),
            )
        };
        assert_eq!(
            line(0),
            stats_line(3, native_worked_line(Some(worked)), 0, "no")
        );
        assert!(line(12).ends_with(" closed=0 carried=12\n"), "{}", line(12));
        assert_eq!(
            stats_line(3, native_worked_line(None), 0, "no"),
            "attached=3 loaded=no entered=0 steps=0 refused=0 entries=0 unit=no closed=0\n"
        );
        assert_eq!(
            stats_line(0, native_worked_line(None), 0, "no"),
            "attached=0 loaded=no entered=0 steps=0 refused=0 entries=0 unit=no closed=0\n"
        );
    }

    /// The line ends with the typed entries' rows in the tables that
    /// were offered and what came of their unit: `yes` when it was
    /// loaded for a call, `refused` when a call asked and it did not
    /// load, `no` when no call asked and when the program holds no
    /// native code. The rows are the offer's, whatever the run did.
    #[test]
    fn the_stats_line_says_the_entries_and_what_came_of_their_unit() {
        use crate::vm::{Unit, Worked};
        let held = |unit| {
            Some(Worked {
                entries: 2,
                unit,
                ..Worked::default()
            })
        };
        assert_eq!(unit_word(None), "no");
        assert_eq!(unit_word(held(Unit::NotAsked)), "no");
        assert_eq!(unit_word(held(Unit::Loaded)), "yes");
        assert_eq!(unit_word(held(Unit::Refused)), "refused");
        let line = |held| stats_line(1, native_worked_line(held), 2, unit_word(held));
        assert_eq!(
            line(held(Unit::Loaded)),
            "attached=1 loaded=yes entered=0 steps=0 refused=0 entries=2 unit=yes closed=0\n"
        );
        assert_eq!(
            line(held(Unit::Refused)),
            "attached=1 loaded=yes entered=0 steps=0 refused=0 entries=2 unit=refused closed=0\n"
        );
        assert_eq!(
            line(held(Unit::NotAsked)),
            "attached=1 loaded=yes entered=0 steps=0 refused=0 entries=2 unit=no closed=0\n"
        );
        assert_eq!(
            line(None),
            "attached=1 loaded=no entered=0 steps=0 refused=0 entries=2 unit=no closed=0\n"
        );
    }

    /// The line is appended to the file `CIG_INTERNAL_NATIVE_STATS`
    /// names, and nothing is written where the variable is unset or
    /// empty.
    #[test]
    fn the_stats_line_is_written_only_where_the_variable_names_a_file() {
        let _lock = crate::burn::test_env_lock();
        let old = std::env::var_os(NATIVE_STATS_ENV);
        let tmp = tempfile::tempdir().expect("tempdir");
        let stats = tmp.path().join("native-stats.txt");
        let line = stats_line(3, (true, 2, 77, 0, 0), 0, "no");
        std::env::remove_var(NATIVE_STATS_ENV);
        note_attached(&line);
        std::env::set_var(NATIVE_STATS_ENV, "");
        note_attached(&line);
        assert!(!stats.exists());
        std::env::set_var(NATIVE_STATS_ENV, &stats);
        note_attached(&line);
        note_attached(&stats_line(0, (false, 0, 0, 0, 0), 0, "no"));
        let written = std::fs::read_to_string(&stats).expect("the line");
        match old {
            Some(v) => std::env::set_var(NATIVE_STATS_ENV, v),
            None => std::env::remove_var(NATIVE_STATS_ENV),
        }
        assert_eq!(
            written,
            "attached=3 loaded=yes entered=2 steps=77 refused=0 entries=0 unit=no closed=0\nattached=0 loaded=no entered=0 steps=0 refused=0 entries=0 unit=no closed=0\n"
        );
    }

    /// `load_native` answers `Ok` whenever the section is not damaged:
    /// with nothing to load, as with a mapping the system refused. The
    /// program then holds no native code, and that is what the line reads.
    #[test]
    fn a_program_that_holds_no_native_code_says_loaded_no_whatever_load_native_said() {
        let Ok(ast) = parse("exhale 1\n") else {
            panic!("the script parses");
        };
        assert!(check::check(&ast, &[]).ok(), "the script checks");
        let Ok((_, module)) = crate::lower::module_loaded(&ast, "") else {
            panic!("the script lowers");
        };
        assert_eq!(module.native_worked(), None, "before anything asked");
        assert!(module.load_native().is_ok());
        assert_eq!(module.native_worked(), None, "after a load of nothing");
        assert_eq!(
            native_worked_line(module.native_worked()),
            (false, 0, 0, 0, 0)
        );
    }

    /// What a run says of its loader: nothing where it asked for no native
    /// code; the loader's word where it loaded some; and the reason beside
    /// it where some, or all, did not load. The record's `engine` takes the
    /// two as `loader` and `unloaded` and is otherwise as it was.
    #[test]
    fn a_run_names_its_loader_and_why_native_code_did_not_load() {
        use crate::native::{Loader, Unused};
        let loader = Some(Loader {
            word: "page-file-section",
            said: "a section of the page file",
        });
        let engine = |said: &LoaderSaid| {
            let mut engine = Some(serde_json::json!({ "engine": "vm" }));
            said.note(&mut engine);
            engine.map(|engine| engine.to_string()).unwrap_or_default()
        };
        let none = LoaderSaid::from(false, None, loader);
        assert_eq!(none, LoaderSaid::default());
        assert_eq!(engine(&none), r#"{"engine":"vm"}"#);
        let loaded = LoaderSaid::from(true, None, loader);
        assert_eq!(
            (loaded.loaded, loaded.loader, loaded.unloaded.as_deref()),
            (true, Some("page-file-section"), None)
        );
        assert_eq!(
            engine(&loaded),
            r#"{"engine":"vm","loader":"page-file-section"}"#
        );
        let why = Unused::Refused("MapViewOfFile: error 1655".to_string());
        let refused = LoaderSaid::from(false, Some(why.clone()), loader);
        assert_eq!(refused.loader, Some("page-file-section"));
        assert_eq!(
            refused.unloaded.as_deref(),
            Some("the system did not map section `native`: MapViewOfFile: error 1655")
        );
        assert_eq!(
            engine(&refused),
            r#"{"engine":"vm","loader":"page-file-section","unloaded":"the system did not map section `native`: MapViewOfFile: error 1655"}"#
        );
        // Some of it loaded and a part did not: both are said.
        let partly = LoaderSaid::from(true, Some(why), loader);
        assert!(partly.loaded && partly.loader.is_some() && partly.unloaded.is_some());
        // A cig with no loader names none, and still says why.
        let nowhere = LoaderSaid::from(false, Some(Unused::Unsupported), None);
        assert_eq!(nowhere.loader, None);
        assert!(nowhere
            .unloaded
            .is_some_and(|why| why.contains("loads no native code")));
        // A record with no engine note gets none.
        let mut absent = None;
        loaded.note(&mut absent);
        assert_eq!(absent, None);
    }

    #[test]
    fn the_handles_a_run_names_are_read_as_numbers_and_nothing_else_is() {
        assert_eq!(handles_said("1a4,1A8, 1ac"), [0x1a4, 0x1a8, 0x1ac]);
        assert_eq!(handles_said("c"), [0xc]);
        // No handle, the value that stands for none, and what is no
        // number: nothing.
        for nothing in ["", ",", "0", "0,00", "-1", "0x1a4", "stdout", "1a4;1a8"] {
            assert_eq!(handles_said(nothing), Vec::<usize>::new(), "{nothing:?}");
        }
        assert_eq!(handles_said("zz,24,,0"), [0x24]);
        assert_eq!(LET_GO_ENV, "CIG_INTERNAL_LET_GO");
    }

    #[test]
    fn a_jobs_limit_is_the_compilers_seconds_in_the_systems_unit() {
        // In ten millionths of a second, and nothing of the starter's.
        assert_eq!(job_limit(60), 600_000_000);
        assert_eq!(job_limit(1), 10_000_000);
        assert_eq!(job_limit(0), 0);
        // Never past what the system's count holds, and never negative.
        assert_eq!(job_limit(u64::MAX), i64::MAX);
        assert_eq!(job_limit(i64::MAX as u64 / 10_000_000 + 1), i64::MAX);
    }

    /// What says which helper of the tests below a process is, and the
    /// folder they leave their notes in.
    #[cfg(windows)]
    const HELPER_VAR: &str = "CIG_TEST_LEFT_BEHIND";
    #[cfg(windows)]
    const NOTES_VAR: &str = "CIG_TEST_LEFT_BEHIND_NOTES";

    /// This test program as the helper `which`, with its notes in `notes`.
    #[cfg(windows)]
    fn helper(which: &str, notes: &std::path::Path) -> std::process::Command {
        let mut this = std::process::Command::new(std::env::current_exe().expect("this"));
        this.args([
            "--ignored",
            "--exact",
            "cli::run::engine_tests::helper_of_what_is_left_behind",
            "--nocapture",
        ])
        .env(HELPER_VAR, which)
        .env(NOTES_VAR, notes);
        this
    }

    /// Wait until `file` is there, for `most` at the longest.
    #[cfg(windows)]
    fn there_within(file: &std::path::Path, most: std::time::Duration) -> bool {
        let began = std::time::Instant::now();
        while !file.exists() {
            if began.elapsed() > most {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        true
    }

    /// Not a test of its own: the tests below run it as their children.
    #[cfg(windows)]
    #[test]
    #[ignore = "a helper the tests beside it run as a child"]
    fn helper_of_what_is_left_behind() {
        use std::time::{Duration, Instant};
        let (Ok(which), Some(notes)) = (std::env::var(HELPER_VAR), std::env::var_os(NOTES_VAR))
        else {
            return;
        };
        let notes = std::path::PathBuf::from(notes);
        let quiet = |cmd: &mut std::process::Command| {
            use std::process::Stdio;
            cmd.stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
        };
        match which.as_str() {
            // A process that asks a compiler: it starts what stands for
            // the compiler in a job with a second of processor time, says
            // which process that is, and is gone. It is in no job of its
            // own making afterwards: what it was in before, it is in still.
            "leaver" => {
                let before = own_job();
                let mut burner = helper("burner", &notes);
                quiet(&mut burner);
                // Never waited for: its starter is gone before it is.
                let burner = start_in_job(1, || burner.spawn())
                    .map(|burner| burner.id())
                    .expect("starts in a job");
                assert_eq!(own_job(), before, "the starter's own job");
                std::fs::write(notes.join("burner"), burner.to_string()).expect("notes");
            }
            // What stands for a compiler that never ends: it works until
            // the system ends it, and for two minutes where it does not.
            "burner" => {
                let began = Instant::now();
                let mut n = 1u64;
                while began.elapsed() < Duration::from_secs(120) {
                    for _ in 0..1_000_000 {
                        n = std::hint::black_box(n.wrapping_mul(3) | 1);
                    }
                }
                std::process::exit(3);
            }
            // A run: it says its last line, leaves a process behind as it
            // leaves `cig cherry __warm`, and ends without a look at it.
            "run" => {
                println!("the run's last line");
                let mut left = helper(&which.replace("run", "left"), &notes);
                prepare_detached(&mut left);
                left.spawn().map(|left| left.id()).expect("starts");
            }
            // What a run left behind, which lets go first, as
            // `cig cherry __warm --background` does, and then works until
            // it is told to end.
            "left" => {
                let_go();
                std::fs::write(notes.join("let-go"), "").expect("notes");
                there_within(&notes.join("go"), Duration::from_secs(60));
                std::fs::write(notes.join("ended"), "").expect("notes");
            }
            _ => {}
        }
        // The same run with what it leaves behind keeping all it was
        // handed, for three seconds: what the system does where nothing
        // lets go.
        if which == "run-held" {
            println!("the run's last line");
            let mut left = helper("left-held", &notes);
            prepare_detached(&mut left);
            left.spawn().map(|left| left.id()).expect("starts");
        }
        if which == "left-held" {
            std::thread::sleep(Duration::from_secs(3));
            std::fs::write(notes.join("ended"), "").expect("notes");
        }
    }

    /// The limit a compiler is started under holds when its starter is
    /// gone: the system ends a process that works on, at its limit, with
    /// the status [`crate::cherry`] reads as "out of time".
    #[cfg(windows)]
    #[test]
    fn a_jobs_limit_ends_what_was_started_when_its_starter_is_gone() {
        use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, WAIT_OBJECT_0};
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, GetProcessTimes, OpenProcess, TerminateProcess,
            WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
            PROCESS_TERMINATE,
        };
        let notes = tempfile::tempdir().unwrap();
        let mut leaver = helper("leaver", notes.path());
        leaver
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        let status = leaver.status().expect("starts");
        assert!(status.success(), "the starter: {status:?}");
        // The starter has ended. What it started has not.
        let burner = std::fs::read_to_string(notes.path().join("burner")).expect("its note");
        let burner: u32 = burner.trim().parse().expect("a process id");
        let rights = PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE;
        let none = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let (mut began, mut ended, mut kernel, mut user) = (none, none, none, none);
        let mut code = 0u32;
        // SAFETY: the handle is of a process by its id, asked for with
        // the rights to wait for it, read its times and end it, and
        // closed again; each call that writes, writes values that live on
        // this stack through it.
        let waited = unsafe {
            let process = OpenProcess(rights, 0, burner);
            assert!(
                !process.is_null(),
                "what was started is there when its starter is gone: {}",
                std::io::Error::last_os_error()
            );
            let waited = WaitForSingleObject(process, 90_000);
            if waited != WAIT_OBJECT_0 {
                let _ = TerminateProcess(process, 9);
            }
            let _ = GetExitCodeProcess(process, &mut code);
            let _ = GetProcessTimes(process, &mut began, &mut ended, &mut kernel, &mut user);
            let _ = CloseHandle(process);
            waited
        };
        assert_eq!(waited, WAIT_OBJECT_0, "the system ended it within 90 s");
        assert_eq!(
            code, 0xC000_0044,
            "by its limit on processor time: {code:#x}"
        );
        let worked =
            (u64::from(user.dwHighDateTime) << 32 | u64::from(user.dwLowDateTime)) as f64 / 1e7;
        // A second, and what the system let it have until it looked.
        assert!((0.9..60.0).contains(&worked), "{worked} s of its own work");
    }

    /// A program that reads a run's output to its end is not held up by
    /// what the run left behind (decision 0009, section 5).
    #[cfg(windows)]
    #[test]
    fn what_a_run_leaves_behind_lets_go_of_the_runs_streams() {
        use std::io::Read;
        use std::time::Duration;
        // First with nothing let go: the process a run leaves behind was
        // handed the run's standard output, and whoever reads that to its
        // end waits for the process. This is what the system does; where
        // it stops doing it, nothing needs to let go any more.
        // Then as cig does it: the end comes with the run's.
        for (which, lets_go) in [("run-held", false), ("run", true)] {
            let notes = tempfile::tempdir().unwrap();
            let mut run = helper(which, notes.path());
            run.stdin(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .stdout(std::process::Stdio::piped());
            let mut run = run.spawn().expect("starts");
            let mut said = String::new();
            let mut out = run.stdout.take().expect("a pipe");
            out.read_to_string(&mut said).expect("reads to its end");
            let ended_first = notes.path().join("ended").exists();
            assert!(run.wait().expect("ends").success());
            assert!(said.contains("the run's last line"), "{said}");
            assert_eq!(
                ended_first, !lets_go,
                "{which}: the run's output ended after what it left behind did"
            );
            // Let what was left behind end, so that its notes can go.
            let _ = std::fs::write(notes.path().join("go"), "");
            assert!(there_within(
                &notes.path().join("ended"),
                Duration::from_secs(90)
            ));
            if lets_go {
                assert!(notes.path().join("let-go").exists());
            }
        }
    }

    /// What says which half of the test below a process is.
    #[cfg(target_os = "macos")]
    const GIVES_WAY_VAR: &str = "CIG_TEST_GIVES_WAY";

    /// The soft limit on this process's own CPU time.
    #[cfg(target_os = "macos")]
    fn soft_limit() -> libc::rlim_t {
        let mut limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: `getrlimit` writes the structure, which lives on this
        // stack through the call.
        let read = unsafe { libc::getrlimit(libc::RLIMIT_CPU, &mut limit) };
        assert_eq!(read, 0);
        limit.rlim_cur
    }

    /// Not a test of its own: the test below runs it twice, as a child
    /// and as that child's child. The first is the process nobody waits
    /// for: it gives way and starts the second within a compiler's limit,
    /// as `cig cherry __warm` does. The second stands for the compiler and
    /// says what it was handed.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "a helper the test beside it runs as a child"]
    fn helper_gives_way() {
        let this = || {
            let mut this = std::process::Command::new(std::env::current_exe().expect("this"));
            this.args([
                "--ignored",
                "--exact",
                "cli::run::engine_tests::helper_gives_way",
            ]);
            this
        };
        match std::env::var(GIVES_WAY_VAR).as_deref() {
            Ok("starter") => {
                give_way();
                let was = soft_limit();
                let started = start_within(60, || {
                    this()
                        .env(GIVES_WAY_VAR, "started")
                        .stdout(std::process::Stdio::piped())
                        .stderr(std::process::Stdio::piped())
                        .spawn()
                });
                assert_eq!(soft_limit(), was, "the starter's own is what it was");
                let started = started.expect("starts").wait_with_output().expect("ends");
                let said = String::from_utf8_lossy(&started.stdout).to_string();
                assert!(
                    started.status.success() && said.contains("1 passed"),
                    "what was started:\n{said}\n{}",
                    String::from_utf8_lossy(&started.stderr)
                );
            }
            Ok("started") => {
                // SAFETY: each call reads one number of this process's.
                let (background, nice) = unsafe {
                    (
                        libc::getpriority(libc::PRIO_DARWIN_PROCESS, 0),
                        libc::getpriority(libc::PRIO_PROCESS, 0),
                    )
                };
                assert_eq!(
                    (background, nice),
                    (1, 19),
                    "the background state, and niceness"
                );
                // Sixty seconds, two for what the count cuts off, and the
                // whole seconds a test process had used: none or one.
                let limit = soft_limit();
                assert!((62..=64).contains(&limit), "{limit}");
            }
            _ => {}
        }
    }

    /// What a process nobody waits for does to itself is what the compiler
    /// it starts has too, on macOS: the background state and the niceness;
    /// and the compiler has the limit on its processor time that its
    /// starter took for the start, and the starter has its old one back.
    /// (Linux reads the same of a real compiler in `/proc`,
    /// `tests/warm.rs`.)
    #[cfg(target_os = "macos")]
    #[test]
    fn what_gives_way_and_its_limit_are_inherited_by_what_it_starts() {
        let starter = std::process::Command::new(std::env::current_exe().expect("this"))
            .args([
                "--ignored",
                "--exact",
                "cli::run::engine_tests::helper_gives_way",
            ])
            .env(GIVES_WAY_VAR, "starter")
            .output()
            .expect("starts");
        let said = String::from_utf8_lossy(&starter.stdout).to_string();
        assert!(
            starter.status.success() && said.contains("1 passed"),
            "the starter:\n{said}\n{}",
            String::from_utf8_lossy(&starter.stderr)
        );
    }

    /// The limit a process takes for what it starts next: what it has
    /// used, two seconds for the parts that were cut off, and the
    /// compiler's seconds; never past the limit that was there before it,
    /// or the hard one; and a time the system gives as less than nothing
    /// counts as none.
    #[test]
    fn the_limit_a_starter_takes_is_what_it_used_and_the_compilers_seconds() {
        const NONE: u64 = u64::MAX;
        assert_eq!(own_limit((0, 0), 60, (NONE, NONE)), 62);
        assert_eq!(own_limit((3, 1), 60, (NONE, NONE)), 66);
        // Somebody's own limit stays the most.
        assert_eq!(own_limit((3, 1), 60, (30, NONE)), 30);
        assert_eq!(own_limit((3, 1), 60, (NONE, 45)), 45);
        // The next start moves it on from what was used by then.
        assert_eq!(own_limit((70, 2), 60, (NONE, NONE)), 134);
        assert_eq!(own_limit((-1, -1), 5, (NONE, NONE)), 7);
        assert_eq!(own_limit((i64::MAX, i64::MAX), u64::MAX, (NONE, 9)), 9);
    }

    /// A program that was given nothing kept no reason, and the run that
    /// asks takes whatever reason there is, so that the next has none of
    /// it.
    #[test]
    fn a_run_takes_the_kept_reason_and_leaves_none() {
        let Ok(ast) = parse("exhale 1\n") else {
            panic!("the script parses");
        };
        let Ok((_, module)) = crate::lower::module_loaded(&ast, "") else {
            panic!("the script lowers");
        };
        let _ = crate::native::take_unloaded();
        assert!(module.load_native().is_ok());
        assert_eq!(LoaderSaid::of(Some(&module), false), LoaderSaid::default());
        // A reason that was kept is the one a run without native code says.
        let why = crate::native::Unused::Refused("no".to_string());
        crate::native::unloaded(&why);
        let said = LoaderSaid::of(Some(&module), false);
        assert_eq!(said.unloaded, Some(why.to_string()));
        assert_eq!(said.loader.is_some(), crate::native::KEEPS);
        assert_eq!(crate::native::take_unloaded(), None, "it was taken");
        // And a run with no program at all still takes it.
        crate::native::unloaded(&why);
        assert_eq!(LoaderSaid::of(None, true), LoaderSaid::default());
        assert_eq!(crate::native::take_unloaded(), None);
    }

    #[test]
    fn a_script_records_what_the_variable_asks_for() {
        assert_eq!(feedback_steps(false, None, Some(9)), Some(9));
        assert_eq!(feedback_steps(false, None, None), None);
    }

    #[test]
    fn the_feedback_commands_steps_come_before_the_variables() {
        assert_eq!(feedback_steps(false, Some(5), None), Some(5));
        assert_eq!(feedback_steps(false, Some(5), Some(9)), Some(5));
    }

    /// The choice table: for every cell of (engine asked, cache state,
    /// auto_lower, seen), what does the run do?
    #[test]
    fn choose_covers_every_cell_of_the_engine_table() {
        // no_check: always the tree-walker, before the cache,
        // auto_lower or the mark is read, whichever engine was asked
        // for.
        for engine in [EngineArg::Tree, EngineArg::Vm, EngineArg::Auto] {
            for (cache_mod, cache_ref) in [(false, false), (true, false), (false, true)] {
                for auto in [AutoLower::On, AutoLower::Off, AutoLower::Wait] {
                    for (short, seen) in
                        [(false, false), (false, true), (true, false), (true, true)]
                    {
                        assert_eq!(
                            choose(engine, true, cache_mod, cache_ref, short, seen, auto),
                            ChoiceOutcome::TreeWalker,
                            "no_check for {engine:?} / mod={cache_mod} ref={cache_ref} seen={seen} auto={auto:?}"
                        );
                    }
                }
            }
        }
        // tree: always the tree-walker, whatever the cache says.
        for (cache_mod, cache_ref) in [(false, false), (true, false), (false, true)] {
            for auto in [AutoLower::On, AutoLower::Off, AutoLower::Wait] {
                for seen in [false, true] {
                    assert_eq!(
                        choose(
                            EngineArg::Tree,
                            false,
                            cache_mod,
                            cache_ref,
                            seen,
                            seen,
                            auto
                        ),
                        ChoiceOutcome::TreeWalker
                    );
                }
            }
        }
        // vm: today's behavior; seen does not matter here.
        for seen in [false, true] {
            for auto in [AutoLower::On, AutoLower::Off, AutoLower::Wait] {
                assert_eq!(
                    choose(EngineArg::Vm, false, false, false, seen, seen, auto),
                    ChoiceOutcome::VmLoweringNow
                );
                assert_eq!(
                    choose(EngineArg::Vm, false, true, false, seen, seen, auto),
                    ChoiceOutcome::VmCached
                );
                // A refusal cached: `vm` still lowers now (and finds
                // the same refusal, which falls back to the
                // tree-walker in the run path).
                assert_eq!(
                    choose(EngineArg::Vm, false, false, true, seen, seen, auto),
                    ChoiceOutcome::VmLoweringNow
                );
            }
        }
        // auto: cache first, then the mark, then auto_lower. A module
        // or a refusal reads the same whether the mark is there.
        for seen in [false, true] {
            assert_eq!(
                choose(
                    EngineArg::Auto,
                    false,
                    true,
                    false,
                    seen,
                    seen,
                    AutoLower::On
                ),
                ChoiceOutcome::VmCached
            );
            assert_eq!(
                choose(
                    EngineArg::Auto,
                    false,
                    false,
                    true,
                    seen,
                    seen,
                    AutoLower::On
                ),
                ChoiceOutcome::TreeWalker
            );
        }
        // First sighting: the tree-walker and the mark (on, wait).
        // `off` leaves nothing, not even the mark.
        assert_eq!(
            choose(
                EngineArg::Auto,
                false,
                false,
                false,
                false,
                false,
                AutoLower::On
            ),
            ChoiceOutcome::TreeWalkerThenMarkSeen
        );
        assert_eq!(
            choose(
                EngineArg::Auto,
                false,
                false,
                false,
                false,
                false,
                AutoLower::Wait
            ),
            ChoiceOutcome::TreeWalkerThenMarkSeen
        );
        assert_eq!(
            choose(
                EngineArg::Auto,
                false,
                false,
                false,
                false,
                false,
                AutoLower::Off
            ),
            ChoiceOutcome::TreeWalker
        );
        // Second sighting: the mark is there; the child is started
        // (on) or waited for (wait). Off does nothing even seen. This
        // is also the cell the heal path asks for: a kept module
        // whose body no longer opens is the script having been seen,
        // by definition, and `run_source_inner` re-calls `choose`
        // with `seen = true` to get the heal plan.
        assert_eq!(
            choose(
                EngineArg::Auto,
                false,
                false,
                false,
                false,
                true,
                AutoLower::On
            ),
            ChoiceOutcome::TreeWalkerThenLower
        );
        assert_eq!(
            choose(
                EngineArg::Auto,
                false,
                false,
                false,
                false,
                true,
                AutoLower::Wait
            ),
            ChoiceOutcome::TreeWalkerThenLowerWait
        );
        assert_eq!(
            choose(
                EngineArg::Auto,
                false,
                false,
                false,
                false,
                true,
                AutoLower::Off
            ),
            ChoiceOutcome::TreeWalker
        );
        // Heal path for `--engine vm`: a kept module that would not
        // open is the same as not having one. `choose` with
        // `seen = true` and no module gives `VmLoweringNow`, which is
        // what the heal path reads.
        assert_eq!(
            choose(
                EngineArg::Vm,
                false,
                false,
                false,
                false,
                true,
                AutoLower::On
            ),
            ChoiceOutcome::VmLoweringNow
        );
        // A short script is lowered in its own run, whether it was seen
        // before or not, unless `auto_lower` is off.
        for seen in [false, true] {
            for auto in [AutoLower::On, AutoLower::Wait] {
                assert_eq!(
                    choose(EngineArg::Auto, false, false, false, true, seen, auto),
                    ChoiceOutcome::VmLoweringNow
                );
            }
            assert_eq!(
                choose(
                    EngineArg::Auto,
                    false,
                    false,
                    false,
                    true,
                    seen,
                    AutoLower::Off
                ),
                ChoiceOutcome::TreeWalker
            );
        }
    }

    /// `lowered_warned` returns true for an in-script pin that warns
    /// (a pin older than this cig that the script uses a feature past).
    /// The check's own warnings would be its only source without the
    /// pin walk, so a build sharing one function for both paths is the
    /// only way the `__lower` child and the run path agree.
    #[test]
    fn lowered_warned_sees_an_in_script_pin_warning() {
        use crate::check;
        use crate::syntax::parse;
        // A header pin on `cig 1.0`: a script that uses `finally` (a
        // 1.1.0 addition, see `src/since.rs`'s table) warns under E309.
        let src = "# cig 1.0\ntry { exhale 1 } finally { exhale 2 }\n";
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("p.cig");
        std::fs::write(&path, src).unwrap();
        let program = parse(src).unwrap();
        let rep = check::check(&program, &[]);
        // No check warning here (the use is valid in 1.25.0); the pin
        // is what warns, and `lowered_warned` must pick it up.
        assert!(rep.warnings.is_empty(), "the check itself says nothing");
        let warned = lowered_warned(&path, src, &program, &rep);
        assert!(
            warned,
            "a pin older than this cig that the script outgrows must set warned"
        );
    }

    /// `lower_command` runs cig with `__lower <script>`, and
    /// `prepare_detached` closes stdio and gives the child its own
    /// process group. The first is read from the configured command
    /// without starting it; the second runs a small `/bin/sh` command
    /// under the same `prepare_detached` and reads `/proc/self/fd/*`
    /// and the pgid back.
    #[test]
    fn lower_command_runs_cig_lower_with_the_script_path() {
        let script = std::path::Path::new("/tmp/script-does-not-need-to-exist.cig");
        let cmd = lower_command(script).expect("self_command is ok under tests");
        let program = cmd.get_program().to_string_lossy().to_string();
        assert!(!program.is_empty(), "program path is set");
        let args: Vec<String> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        assert_eq!(args[0], "__lower");
        assert_eq!(args[1], script.to_string_lossy());
    }

    #[test]
    fn a_run_on_its_bytecode_alone_tries_nothing() {
        use crate::pace::Path;
        assert!(tries_while_it_runs(Some(Path::Bytecode), None, false).is_none());
        // Not for a body that is there to be tried either: a run that is on
        // its bytecode alone leaves every function where the model put it.
        assert!(tries_while_it_runs(Some(Path::Bytecode), None, true).is_none());
        for path in [None, Some(Path::Native)] {
            let tries = tries_while_it_runs(path, None, false).is_some();
            assert_eq!(tries, crate::native::TIMES, "{path:?}");
        }
    }

    /// `warm_command` runs cig with `__warm -- <script>`, and tells the
    /// child that its parent waits only where it does. The `--` makes a
    /// script whose name starts with a dash a script.
    #[test]
    fn warm_command_runs_cig_warm_with_the_script_after_two_dashes() {
        let args_in = |script: &str, waited: bool, running: &[u32]| -> Vec<String> {
            let again = !running.is_empty();
            let cmd = warm_command(std::path::Path::new(script), waited, running, again, None)
                .expect("self_command is ok under tests");
            assert!(!cmd.get_program().is_empty(), "program path is set");
            cmd.get_args()
                .map(|a| a.to_string_lossy().to_string())
                .collect()
        };
        let args = |script: &str, waited: bool| args_in(script, waited, &[]);
        assert_eq!(
            args("s.cig", false),
            ["cherry", "__warm", "--background", "--", "s.cig"]
        );
        let of_a_run = args_in("s.cig", true, &[0, 3]);
        assert_eq!(
            of_a_run,
            [
                "cherry",
                "__warm",
                "--running",
                "0,3",
                "--again",
                "--",
                "s.cig"
            ]
        );
        assert_eq!(args("s.cig", true), ["cherry", "__warm", "--", "s.cig"]);
        // A function to be tried is named after the frames, and clap reads
        // it back as that function.
        let tried = |running: &[u32]| -> Vec<String> {
            let cmd = warm_command(
                std::path::Path::new("s.cig"),
                false,
                running,
                false,
                Some(7),
            );
            let cmd = cmd.expect("self_command is ok under tests");
            cmd.get_args()
                .map(|a| a.to_string_lossy().to_string())
                .collect()
        };
        assert_eq!(
            tried(&[]),
            [
                "cherry",
                "__warm",
                "--background",
                "--try",
                "7",
                "--",
                "s.cig"
            ]
        );
        assert_eq!(
            tried(&[2]),
            [
                "cherry",
                "__warm",
                "--background",
                "--running",
                "2",
                "--try",
                "7",
                "--",
                "s.cig"
            ]
        );
        {
            use crate::cli::{cherry::CherryCommand, Command};
            use clap::Parser;
            let line = std::iter::once("cig".to_string()).chain(tried(&[2]));
            let parsed = crate::cli::Cli::try_parse_from(line).map(|cli| cli.command);
            assert!(matches!(
                parsed,
                Ok(Command::Cherry {
                    command: CherryCommand::InternalWarm {
                        tries: Some(7),
                        background: true,
                        ..
                    }
                })
            ));
        }
        assert_eq!(
            args("--background", true),
            ["cherry", "__warm", "--", "--background"]
        );
        // As clap reads them: the script is the script, dash or no dash,
        // and that nobody waits is the parent's word alone.
        use clap::Parser;
        let parsed_in = |script: &str, waited: bool, running: &[u32]| {
            use crate::cli::{cherry::CherryCommand, Command};
            let mut line = vec!["cig".to_string()];
            line.extend(args_in(script, waited, running));
            match crate::cli::Cli::try_parse_from(line).map(|cli| cli.command) {
                Ok(Command::Cherry {
                    command:
                        CherryCommand::InternalWarm {
                            file,
                            background,
                            running,
                            again,
                            tries: None,
                        },
                }) => {
                    assert_eq!(again, !running.is_empty(), "{script}");
                    (file.to_string_lossy().to_string(), background, running)
                }
                _ => panic!("{script} does not parse as cig cherry __warm"),
            }
        };
        let parsed = |script: &str, waited: bool| {
            let (file, background, running) = parsed_in(script, waited, &[]);
            assert!(running.is_empty(), "{script}");
            (file, background)
        };
        for running in [vec![7], vec![0, 3, 12]] {
            let of = parsed_in("s.cig", false, &running);
            assert_eq!(of, ("s.cig".to_string(), true, running));
        }
        assert_eq!(parsed("s.cig", false), ("s.cig".to_string(), true));
        assert_eq!(parsed("s.cig", true), ("s.cig".to_string(), false));
        assert_eq!(
            parsed("--background", true),
            ("--background".to_string(), false)
        );
        assert_eq!(parsed("--json", false), ("--json".to_string(), true));
    }

    /// `is_regular_file` follows symlinks (`fs::metadata`, not
    /// `symlink_metadata`), so a script reached through `~/bin/x.cig`
    /// as a link is lowered; a directory, a missing path, or anything
    /// else that is not a regular file is refused.
    #[test]
    fn is_regular_file_follows_symlinks() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("real.cig");
        std::fs::write(&real, "exhale 1\n").unwrap();
        assert!(is_regular_file(&real), "a real file is a regular file");
        #[cfg(unix)]
        {
            let link = tmp.path().join("link.cig");
            std::os::unix::fs::symlink(&real, &link).unwrap();
            assert!(
                is_regular_file(&link),
                "a symlink to a file is a regular file"
            );
        }
        assert!(
            !is_regular_file(tmp.path()),
            "a directory is not a regular file"
        );
        assert!(
            !is_regular_file(&tmp.path().join("missing")),
            "a missing path is not a regular file"
        );
    }

    /// `prepare_detached` closes fd 0, 1 and 2 against /dev/null and
    /// starts the child in its own process group. Spawn a small shell
    /// under the same settings; the shell opens a new fd 3 to the
    /// output file (so the readlink of /dev/null on fd 1 is still true
    /// when it is read) and writes what its `/proc` fds point to and
    /// its pgid there.
    #[cfg(target_os = "linux")]
    #[test]
    fn prepare_detached_closes_stdio_and_starts_a_new_process_group() {
        let tmp = tempfile::tempdir().unwrap();
        let out_path = tmp.path().join("out");
        // `readlink /proc/self/fd/N` reads readlink's own fd (opened
        // with redirection by sh): use `$$` to read sh's. The pipe
        // keeps the writer out of the way: `readlink` writes to its
        // own stdout, captured by sh's `$()`, then written to fd 3.
        let script = format!(
            "exec 3>{out}\n\
             echo $(readlink /proc/$$/fd/0) >&3\n\
             echo $(readlink /proc/$$/fd/1) >&3\n\
             echo $(readlink /proc/$$/fd/2) >&3\n\
             ps -o pgid= -p $$ >&3\n",
            out = out_path.display()
        );
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.arg("-c").arg(&script);
        prepare_detached(&mut cmd);
        let status = cmd.status().expect("sh ran");
        assert!(status.success(), "sh exited {status:?}");
        let out = std::fs::read_to_string(&out_path).expect("output");
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 4, "four lines: {out}");
        for (i, l) in lines.iter().take(3).enumerate() {
            assert_eq!(l.trim(), "/dev/null", "fd {i} is not /dev/null: {l:?}");
        }
        // The last line is `ps`'s pgid, with leading whitespace. The
        // parent's pgid (this test's own) must differ: `process_group(0)`
        // puts the child in a new group of its own.
        let child_pgid: i32 = lines[3].trim().parse().expect("pgid is a number");
        // SAFETY: getpgrp is a safe, no-arg syscall.
        let parent_pgid = unsafe { libc::getpgrp() };
        assert_ne!(
            child_pgid, parent_pgid,
            "the child kept the parent's process group"
        );
    }

    // ----- `cig __feedback --profile`: the file, whole or not at all -----

    /// The names in `dir`, in order.
    fn names_in(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .expect("the folder reads")
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .collect();
        names.sort();
        names
    }

    /// The name [`place_whole`] gives its temporary file at its `n`th try.
    fn temporary(n: u32) -> String {
        format!(".cigprof.{}.{n}.tmp", std::process::id())
    }

    #[test]
    fn a_file_is_placed_whole_and_nothing_is_left_beside_it() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("p.prof");
        place_whole(&path, b"one").expect("placed");
        assert_eq!(std::fs::read(&path).expect("reads"), b"one");
        // A file that is there is replaced whole.
        place_whole(&path, b"two, and longer").expect("placed");
        assert_eq!(std::fs::read(&path).expect("reads"), b"two, and longer");
        assert_eq!(names_in(tmp.path()), ["p.prof"]);
        // A folder that is not there, and a folder where the file would be:
        // said, and nothing is left of the try.
        let nowhere = place_whole(&tmp.path().join("none").join("p.prof"), b"x");
        assert_eq!(
            nowhere.map_err(|e| e.kind()),
            Err(std::io::ErrorKind::NotFound)
        );
        std::fs::create_dir(tmp.path().join("held")).expect("a folder");
        assert!(place_whole(&tmp.path().join("held"), b"x").is_err());
        assert_eq!(names_in(tmp.path()), ["held", "p.prof"]);
        assert_eq!(names_in(&tmp.path().join("held")), [""; 0]);
        // A path that names no file is refused before anything is made.
        let no_file = place_whole(&tmp.path().join(".."), b"x");
        assert_eq!(
            no_file.map_err(|e| e.kind()),
            Err(std::io::ErrorKind::InvalidInput)
        );
        assert_eq!(names_in(tmp.path()), ["held", "p.prof"]);
    }

    /// The temporary name does not grow with the file's: a name at the
    /// file system's limit is written like any other.
    #[cfg(unix)]
    #[test]
    fn a_file_whose_name_is_as_long_as_a_name_may_be_is_placed() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let longest = "n".repeat(255);
        let path = tmp.path().join(&longest);
        place_whole(&path, b"whole").expect("placed");
        assert_eq!(std::fs::read(&path).expect("reads"), b"whole");
        assert_eq!(names_in(tmp.path()), [longest]);
    }

    #[test]
    fn a_temporary_name_that_is_taken_is_passed_over_and_left() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("p.prof");
        std::fs::write(tmp.path().join(temporary(0)), b"another's").expect("write");
        place_whole(&path, b"mine").expect("placed");
        assert_eq!(std::fs::read(&path).expect("reads"), b"mine");
        let theirs = std::fs::read(tmp.path().join(temporary(0))).expect("reads");
        assert_eq!(theirs, b"another's");
        assert_eq!(names_in(tmp.path()), [temporary(0), "p.prof".to_string()]);
        // With every name taken the write fails, the file that was there
        // stays, and each taken name is left as it was.
        for n in 1..PLACE_TRIES {
            std::fs::write(tmp.path().join(temporary(n)), b"another's").expect("write");
        }
        let full = place_whole(&path, b"never");
        assert_eq!(
            full.map_err(|e| e.kind()),
            Err(std::io::ErrorKind::AlreadyExists)
        );
        assert_eq!(std::fs::read(&path).expect("reads"), b"mine");
        assert_eq!(names_in(tmp.path()).len(), PLACE_TRIES as usize + 1);
        for n in 0..PLACE_TRIES {
            let theirs = std::fs::read(tmp.path().join(temporary(n))).expect("reads");
            assert_eq!(theirs, b"another's", "{n}");
        }
    }

    /// Neither the temporary file nor the file itself is written through a
    /// link: a link at the temporary's name is passed over, and a link at
    /// the file's name is replaced by the file.
    #[cfg(unix)]
    #[test]
    fn a_file_is_never_placed_through_a_link() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let tmp = tempfile::tempdir().expect("tempdir");
        let dir = tmp.path();
        let (path, aside) = (dir.join("p.prof"), dir.join("aside"));
        std::fs::write(&aside, b"aside").expect("write");
        // A link where the temporary file would be made, to a file and to
        // nothing: neither is followed, and both are left.
        symlink(&aside, dir.join(temporary(0))).expect("a link");
        symlink(dir.join("nothing"), dir.join(temporary(1))).expect("a link");
        place_whole(&path, b"mine").expect("placed");
        assert_eq!(std::fs::read(&path).expect("reads"), b"mine");
        assert_eq!(std::fs::read(&aside).expect("reads"), b"aside");
        assert!(!dir.join("nothing").exists());
        for n in [0, 1] {
            let link = std::fs::symlink_metadata(dir.join(temporary(n))).expect("is there");
            assert!(link.file_type().is_symlink(), "{n}");
        }
        assert_eq!(
            names_in(dir),
            [temporary(0), temporary(1), "aside".into(), "p.prof".into()]
        );
        // A link at the file's own name is replaced by the file, and what
        // it pointed to is left as it was.
        let linked = dir.join("linked.prof");
        symlink(&aside, &linked).expect("a link");
        place_whole(&linked, b"the profile").expect("placed");
        let now = std::fs::symlink_metadata(&linked).expect("is there");
        assert!(now.file_type().is_file());
        assert_eq!(std::fs::read(&linked).expect("reads"), b"the profile");
        assert_eq!(std::fs::read(&aside).expect("reads"), b"aside");
        // The mode of the file that was there is not kept: the new file
        // has what a new file gets here.
        let fresh = dir.join("fresh");
        std::fs::write(&fresh, b"").expect("write");
        let mode = |p: &Path| std::fs::metadata(p).expect("is there").permissions().mode() & 0o777;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o400)).expect("chmod");
        assert_eq!(mode(&path), 0o400);
        place_whole(&path, b"again").expect("placed");
        assert_eq!(std::fs::read(&path).expect("reads"), b"again");
        assert_eq!(mode(&path), mode(&fresh));
    }
}
