// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! `cig run --explain-tiers`: after a run, which engine ran the script
//! and why, what native code it had, where each of its warm functions
//! ran, and what comes next (#339).
//!
//! Everything said is of the run that just ended. [`Seen`] is what that
//! run holds when its work is done, read before it keeps or starts
//! anything ([`super::run`] fills it in, and only where the flag was
//! given); [`explain`] is a pure function of it, so every sentence has a
//! test that needs no process; [`lines`] and [`json`] write the same
//! [`Explained`] for a person and for a program.
//!
//! The lines go to standard error after everything else the run prints.
//! With `--json` they are one object, `{"tiers": ...}`, on standard
//! output after the run's own object:
//!
//! | key | what it holds |
//! |---|---|
//! | `script` | the script as it was named |
//! | `engine.ran` | `vm` or `tree` |
//! | `engine.module` | `kept` (the tin had it), `lowered` (this run made it), or null |
//! | `engine.why`, `engine.text` | a word for the reason, and the sentence |
//! | `native.state` | `loaded` or `none` |
//! | `native.why`, `native.text` | a word for the reason, and the sentence |
//! | `native.functions`, `.bodies`, `.entries`, `.bytes`, `.made`, `.compiler`, `.from` | what a loaded entry holds: the functions with native code, its loop bodies and typed entries, the length of its code, the time it was made at or before (RFC 3339: its file's time, which a load moves forward once a day), the compiler's version line, and `own-runs`, `another-profile` or `no-profile` |
//! | `native.asked` | the questions this run asked a compiler while it ran, where it asked any: `at` (the steps it had counted) and `took` (the steps it had counted when it took native code for an answer, or null) |
//! | `native.entered`, `.steps`, `.closed` | in this run: the functions whose native code was loaded, the steps that code counted, and the ways in it gave back to the bytecode where its guesses failed |
//! | `timing` | null where the run found no native code, or with the `warm` setting off and nothing decided; else `state` (`checking`, `trial`, `faster`, `same`, `slower`), `run` (`native` or `bytecode`: what this run was told to run on), `timed` (this run's time counts), `native_runs`, `bytecode_runs`, `held_to` (what the native code's runs are held to: `runs` on the bytecode, `parts` of themselves for which it was off, the `beginning` of a run that got it on its way, or null where there is nothing yet) and `ratio` (the native code's time over the bytecode's; null before a verdict), `decided` (RFC 3339, or null) and `text` |
//! | `functions[]` | one for each function that was warm in this run or has native code: `index`, `name`, `line`, `samples`, `steps` (on the bytecode: what its samples count times 2,039), `body` (`ran`, `loaded`, `not-entered`, `unused` or null), `native_steps`, `entries`, `closed`, `leaves`, `held` (`lost`, `closed`, `left` from earlier runs, or null), `tried` (what the run found when it had the function on its native code and on its bytecode in turns: `at`, the steps it had counted then, `ratio`, its time with the native code over its time without, and `given_up`; or null) and `text` |
//! | `next[]` | `what` (a word) and `text` for each thing that follows from this run |

use super::run::{AutoLower, ChoiceOutcome, EngineArg};
use crate::config::Warm;
use crate::pace::{Held, Path, Stage, Standing, Verdict, CHECKS, MOST};
use crate::vm::asking::During;
use crate::vm::feedback::{Body, Profiled, Ran, Told, KEPT, QUANTUM};
use crate::vm::{Unit, Worked};

/// What kind of run it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum What {
    /// A script from a file.
    Script,
    /// A script from a stream: a pipe, a process substitution, standard
    /// input.
    Stream,
    /// A dry run.
    DryRun,
    /// A compiled program.
    Compiled,
}

/// Who chose the engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChosenBy {
    /// `--engine`.
    Flag,
    /// `CIG_ENGINE`.
    Variable,
    /// `cig config engine`.
    Setting,
    /// Nobody: `auto`.
    Nobody,
}

/// The native code the tin had for the run's module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Entry {
    /// None.
    None,
    /// Some, which the run did not look at: native code was turned off.
    Unlooked,
    /// Some, made for another cig than this one, or that does not read.
    AnotherCig,
    /// Some, made by another compiler than the one this cig trusts.
    AnotherCompiler,
    /// Some, by the trusted compiler, that did not pass its checks.
    Refused,
    /// Some, and the run was told to do without it: its runs decide
    /// whether it is used ([`Paced`]).
    Without,
    /// The run was given it.
    Used(Made),
}

/// A run of a script whose native code is timed against its bytecode
/// (decision 0012).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Paced {
    /// What this run was told to run on.
    pub(crate) path: Path,
    /// This run was timed for it.
    pub(crate) timed: bool,
    /// How the timing stands with this run in it.
    pub(crate) standing: Standing,
}

/// A native entry a run was given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Made {
    /// Its loop bodies and its typed entries, as its tables count them.
    pub(crate) bodies: usize,
    pub(crate) entries: usize,
    /// What only the file says, where it is still the file the run was
    /// given: the functions with native code, the length of the code,
    /// when it was made, the compiler's version line, and what it was
    /// compiled from. `None` where another entry took its place while
    /// the run was going.
    pub(crate) file: Option<MadeFile>,
}

/// What an entry's file says of it ([`Made::file`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MadeFile {
    pub(crate) functions: usize,
    pub(crate) bytes: u64,
    /// The file's modified time, in seconds since 1970: when the entry
    /// was installed, or a later load of it (a load moves the time of
    /// an entry a day old forward, so that the sweep sees it in use).
    /// So the entry was made then or before.
    pub(crate) made: Option<i64>,
    pub(crate) compiler: String,
    pub(crate) from: From,
}

/// What an entry was compiled from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum From {
    /// The profile the script's own runs kept, as it stands.
    OwnRuns,
    /// Another profile: a file somebody named, or the kept one before
    /// it changed.
    Another,
    /// No profile.
    Nothing,
}

/// What the ask at the end of the run came to (decision 0009).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Asked {
    /// There is no compiler a run may start by itself; with what `cig
    /// doctor` says of one that was passed over.
    NoCompiler(Option<String>),
    /// A compiler judged this profile already, and nothing is kept;
    /// with what it last failed on, where that is known.
    Judged(Option<String>),
    /// A process was started for this profile three times and never
    /// finished.
    TriedOut,
    /// The process could not be started.
    NotStarted,
    /// The process was started, and how often one was started for this
    /// profile before; `waited` where the run waited for it.
    Started { before: u8, waited: bool },
    /// The run asked while it ran (decision 0015), and ended before there
    /// was an answer.
    Before,
    /// The compiler's verdict stands, and the process was started all the
    /// same, for one function to be tried (decision 0023): its index, and
    /// whether the run waited.
    Trying { func: u32, waited: bool },
    /// The run asked while it ran and had its answers, and found a function warm since: the
    /// process was started once more, and whether the run waited.
    More { waited: bool },
}

/// What a run holds when its work is done ([`explain`] reads it).
#[derive(Clone, Debug)]
pub(crate) struct Seen {
    /// The script as it was named.
    pub(crate) script: String,
    pub(crate) what: What,
    /// The run was on the VM.
    pub(crate) on_vm: bool,
    pub(crate) engine: EngineArg,
    pub(crate) chosen_by: ChosenBy,
    pub(crate) no_check: bool,
    pub(crate) auto_lower: AutoLower,
    pub(crate) plan: ChoiceOutcome,
    /// Where the VM's module came from: `cached` or `lowered`.
    pub(crate) module: Option<&'static str>,
    /// Why the tree-walker ran a script the VM could have had.
    pub(crate) why_tree: Option<String>,
    /// The run began on the tree-walker and started over after so many steps
    /// (decision 0016).
    pub(crate) over: Option<u64>,
    /// The script's length.
    pub(crate) bytes: usize,
    /// That is more than every first run lowers.
    pub(crate) long: bool,
    /// The tin keeps the module the run was on.
    pub(crate) module_kept: bool,
    /// This cig loads native code on this system.
    pub(crate) loads: bool,
    /// The process has more rights than its caller.
    pub(crate) raised: bool,
    /// `CIG_NATIVE=0`.
    pub(crate) native_off: bool,
    /// The run was recorded from its first instruction.
    pub(crate) recorded: bool,
    pub(crate) entry: Entry,
    /// The script's timed runs, where the run had a part in them.
    pub(crate) paced: Option<Paced>,
    /// What the native code did, where the run loaded any.
    pub(crate) worked: Option<Worked>,
    /// The questions the run asked while it ran (decision 0015).
    pub(crate) during: Vec<During>,
    /// The loop bodies and the typed entries of the native code the run
    /// began on, where what came while it ran took the place of it.
    pub(crate) began_on: Option<(usize, usize)>,
    pub(crate) warm: Warm,
    pub(crate) profile_on: bool,
    /// The run's samples and functions, where it was on the VM.
    pub(crate) told: Option<Told>,
    /// The bucket a function has to reach for a question, for a script
    /// this long.
    pub(crate) ask_bucket: u8,
    /// The run agreed with its profile, and a function of it is hot
    /// enough for a question.
    pub(crate) agreed: bool,
    /// The run came to the ask: what came of it.
    pub(crate) asked: Option<Asked>,
    /// Why native code the run was given did not load, where some did not:
    /// the loader's own reason, the first of the run.
    pub(crate) unloaded: Option<String>,
}

/// One thing said: a word a program can test, and the sentence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Said {
    pub(crate) why: &'static str,
    pub(crate) text: String,
}

fn said(why: &'static str, text: String) -> Said {
    Said { why, text }
}

/// What is said of a run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Explained {
    pub(crate) script: String,
    pub(crate) on_vm: bool,
    pub(crate) module: Option<&'static str>,
    pub(crate) engine: Said,
    pub(crate) native: Said,
    /// The entry the run was given, and what it did.
    pub(crate) loaded: Option<(Made, Option<Worked>)>,
    /// Why native code the run was given did not load, where some did not.
    pub(crate) unloaded: Option<String>,
    /// What the run asked while it ran.
    pub(crate) during: Vec<During>,
    /// What it began on, where what it asked for took the place of it.
    pub(crate) began_on: Option<(usize, usize)>,
    /// What the script's runs were timed at.
    pub(crate) timing: Option<(Paced, Said)>,
    pub(crate) functions: Vec<(Ran, String)>,
    pub(crate) next: Vec<Said>,
}

/// A count as a person reads it: exact below a thousand, then two
/// figures (`66,000`, `4.1 million`, `12 million`, `1.3 billion`).
pub(crate) fn about(n: u64) -> String {
    // Two figures, rounded half up: 65,524 is 66,000. The divisors are
    // written out, so that nothing here can fail and no panic's place
    // is kept in the binary for it (a place is an address the loader
    // settles at every start).
    let rounded = match n {
        0..=999 => return n.to_string(),
        1_000..=9_999 => n.saturating_add(50) / 100 * 100,
        10_000..=99_999 => n.saturating_add(500) / 1_000 * 1_000,
        100_000..=999_999 => n.saturating_add(5_000) / 10_000 * 10_000,
        1_000_000..=9_999_999 => n.saturating_add(50_000) / 100_000 * 100_000,
        10_000_000..=99_999_999 => n.saturating_add(500_000) / 1_000_000 * 1_000_000,
        100_000_000..=999_999_999 => n.saturating_add(5_000_000) / 10_000_000 * 10_000_000,
        1_000_000_000..=9_999_999_999 => n.saturating_add(50_000_000) / 100_000_000 * 100_000_000,
        _ => n.saturating_add(500_000_000) / 1_000_000_000 * 1_000_000_000,
    };
    if rounded < 1_000_000 {
        return format!("{},{:03}", rounded / 1000, rounded % 1000);
    }
    let (whole, tenth, word) = match rounded {
        0..=999_999_999 => (
            rounded / 1_000_000,
            rounded % 1_000_000 / 100_000,
            "million",
        ),
        _ => (
            rounded / 1_000_000_000,
            rounded % 1_000_000_000 / 100_000_000,
            "billion",
        ),
    };
    match (whole, tenth) {
        (1..=9, 1..) => format!("{whole}.{tenth} {word}"),
        _ => format!("{whole} {word}"),
    }
}

/// `n` of a thing, with its plural.
fn counted(n: u64, one: &str, many: &str) -> String {
    match n {
        1 => format!("1 {one}"),
        _ => format!("{} {many}", about(n)),
    }
}

/// The steps that a function's samples stand for, by what they count.
fn steps_of(samples: u64) -> u64 {
    samples.saturating_mul(QUANTUM)
}

/// When an entry was made, as a person reads it: no later than its
/// file's time, which is all the file says ([`MadeFile::made`]).
fn when(made: Option<i64>) -> String {
    made.and_then(|secs| chrono::DateTime::from_timestamp(secs, 0))
        .map_or_else(
            || "at a time that does not read".to_string(),
            |at| at.format("on or before %Y-%m-%d at %H:%M UTC").to_string(),
        )
}

/// The engine and why.
fn engine(seen: &Seen) -> Said {
    let bytes = seen.bytes;
    if seen.what == What::Compiled {
        return match seen.on_vm {
            true => said(
                "compiled-bytecode",
                "the bytecode VM: a compiled program runs the bytecode it carries.".to_string(),
            ),
            false => said(
                "compiled-script",
                "the tree-walker: this compiled program carries no bytecode (stage a), or `--interp` was said.".to_string(),
            ),
        };
    }
    if let (true, Some(steps)) = (seen.on_vm, seen.over) {
        return said(
            "started-over",
            format!(
                "the bytecode VM: the script is longer than 4 KiB ({} bytes), so this run began on the tree-walker. After {} steps it had gone on for long and had done nothing that is done once, so it lowered the script itself{} and started over.",
                grouped(bytes as u64),
                about(steps),
                kept_or_not(seen)
            ),
        );
    }
    if seen.on_vm {
        return match (seen.module, seen.engine) {
            (Some("cached"), _) => said(
                "kept",
                "the bytecode VM, on the module the tin keeps for this text (an earlier run made it).".to_string(),
            ),
            (_, EngineArg::Vm) => said(
                "lowered-asked",
                format!(
                    "the bytecode VM: {} asks for it, and this run lowered the script itself{}.",
                    chosen(seen, "vm"),
                    kept_or_not(seen)
                ),
            ),
            _ if seen.long => said(
                "lowered-waits",
                format!(
                    "the bytecode VM: the script waits somewhere (time.sleep_ms), and beside that lowering its {} bytes is nothing, so this run did it itself{}.",
                    grouped(bytes as u64),
                    kept_or_not(seen)
                ),
            ),
            _ => said(
                "lowered-short",
                format!(
                    "the bytecode VM: the script is no longer than 4 KiB ({} bytes), so this run lowered it itself{}.",
                    grouped(bytes as u64),
                    kept_or_not(seen)
                ),
            ),
        };
    }
    if seen.no_check {
        return said(
            "no-check",
            "the tree-walker, because `--no-check` runs the script as written and only the tree-walker does that.".to_string(),
        );
    }
    if seen.engine == EngineArg::Tree {
        return said(
            "asked-tree",
            format!(
                "the tree-walker, because {} asks for it.",
                chosen(seen, "tree")
            ),
        );
    }
    if let Some(why) = &seen.why_tree {
        return said("refused", format!("the tree-walker, because {why}."));
    }
    let long = format!(
        "the script is longer than 4 KiB ({} bytes)",
        grouped(bytes as u64)
    );
    match seen.plan {
        ChoiceOutcome::TreeWalkerThenMarkSeen if seen.what == What::Stream => said(
            "long-stream",
            format!("the tree-walker, because {long} and came from a stream: nothing is kept for a stream, so every run of it is a first run."),
        ),
        ChoiceOutcome::TreeWalkerThenMarkSeen => said(
            "long-first",
            format!("the tree-walker, because {long} and this is its first run: a script that long takes the tree-walker twice before its bytecode is made."),
        ),
        ChoiceOutcome::TreeWalkerThenLower | ChoiceOutcome::TreeWalkerThenLowerWait => said(
            "long-second",
            format!("the tree-walker, because {long} and this is its second run: its bytecode is made after this run and not before."),
        ),
        _ if seen.auto_lower == AutoLower::Off => said(
            "auto-lower-off",
            "the tree-walker, because the `auto_lower` setting is off and the tin keeps no module for this text.".to_string(),
        ),
        _ => said(
            "no-module",
            "the tree-walker, because no module could be made or opened for it.".to_string(),
        ),
    }
}

/// What asked for the engine `word`, as the start of a clause.
fn chosen(seen: &Seen, word: &str) -> String {
    match seen.chosen_by {
        ChosenBy::Flag => format!("`--engine {word}`"),
        ChosenBy::Variable => format!("CIG_ENGINE={word}"),
        ChosenBy::Setting | ChosenBy::Nobody => format!("the `engine` setting ({word})"),
    }
}

/// How a sentence about a module this run lowered ends.
fn kept_or_not(seen: &Seen) -> &'static str {
    match (seen.module_kept, seen.what) {
        (true, _) => " and kept the module",
        (false, What::Stream) => "; it came from a stream, so the module is not kept",
        (false, What::DryRun) => "",
        (false, _) => "; the module could not be kept in the tin",
    }
}

/// A count in full, with a comma between each three digits.
fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// What an entry holds, as its tables count it.
fn holds(bodies: usize, entries: usize) -> String {
    match (bodies, entries) {
        (bodies, 0) => counted(bodies as u64, "loop body", "loop bodies"),
        (0, entries) => counted(entries as u64, "typed entry", "typed entries"),
        (bodies, entries) => format!(
            "{} and {}",
            counted(bodies as u64, "loop body", "loop bodies"),
            counted(entries as u64, "typed entry", "typed entries")
        ),
    }
}

/// What a loaded entry is, and what it did in this run.
fn loaded(made: &Made, worked: Option<Worked>, unloaded: Option<&str>) -> String {
    let holds = holds(made.bodies, made.entries);
    let what = match &made.file {
        Some(file) => format!(
            "{} ({holds}), {} bytes, made {} by {}, {}.",
            counted(file.functions as u64, "function", "functions"),
            grouped(file.bytes),
            when(file.made),
            file.compiler,
            match file.from {
                From::OwnRuns => "from the profile the script's own runs kept, as it stands",
                From::Another => "from another profile than the one kept now (a file somebody named, or the kept one before it changed)",
                From::Nothing => "from no profile",
            }
        ),
        None => format!(
            "{holds}; another entry took its place in the tin while this run was going, so no more is said of the one it had."
        ),
    };
    let did = match worked {
        None => match unloaded {
            Some(why) => format!(
                " This run did not load it, and ran on the bytecode: {}.",
                why.trim_end_matches('.')
            ),
            None => " This run never came to load it: it called none of the script's functions."
                .to_string(),
        },
        Some(worked) => {
            let mut parts = Vec::new();
            if made.bodies > 0 {
                parts.push(match (worked.entered, worked.steps) {
                    (0, _) => "none of its loop bodies was loaded".to_string(),
                    (entered, 0) => format!(
                        "the loop bodies of {} were loaded and counted no step",
                        counted(entered as u64, "function", "functions")
                    ),
                    (entered, steps) => format!(
                        "the loop bodies of {} were loaded and counted about {} steps",
                        counted(entered as u64, "function", "functions"),
                        about(steps)
                    ),
                });
            }
            if made.entries > 0 {
                parts.push(
                    match worked.unit {
                        Unit::Loaded => "calls ran its typed entries, whose steps are counted with the run's and not apart",
                        Unit::Refused => "its typed entries did not load, so the calls they are for ran on the bytecode",
                        Unit::NotAsked => "no call came to one of its typed entries",
                    }
                    .to_string(),
                );
            }
            let mut did = match parts.is_empty() {
                true => String::new(),
                false => format!(" In this run {}.", parts.join(", and ")),
            };
            if worked.refused > 0 {
                did.push_str(&format!(
                    " The loop bodies of {} did not load, and those ran on the bytecode.",
                    counted(worked.refused as u64, "function", "functions")
                ));
            }
            if worked.closed > 0 {
                did.push_str(&format!(
                    " It gave {} back to the bytecode, where its guesses failed too often.",
                    counted(worked.closed as u64, "way in", "ways in")
                ));
            }
            if worked.given_up > 0 {
                did.push_str(&format!(
                    " It gave {} back to the bytecode, which was the faster there when it tried both.",
                    counted(worked.given_up as u64, "function", "functions")
                ));
            }
            if let Some(why) = unloaded {
                did.push_str(&format!(
                    " What did not load, and first why: {}.",
                    why.trim_end_matches('.')
                ));
            }
            did
        }
    };
    format!("{what}{did}")
}

/// The one sentence for a run nothing is kept of, or that keeps
/// nothing: a stream, a dry run, a compiled program.
fn kind_sentence(seen: &Seen) -> Option<Said> {
    match seen.what {
        What::Script => None,
        What::Stream => Some(said(
            "stream",
            "none: the script came from a stream (a pipe, a process substitution, standard input), and nothing is kept for a stream: no profile and no native code, so nothing of it is ever compiled.".to_string(),
        )),
        What::DryRun => Some(said(
            "dry-run",
            "none looked at: this was a dry run, which takes no samples and keeps no profile, so it says nothing of where an ordinary run of the script goes.".to_string(),
        )),
        What::Compiled => Some(said(
            "compiled",
            match seen.worked {
                Some(worked) => format!(
                    "what the program was compiled with ({}, {}): in this run the native code of {} was loaded and counted {} steps.{} A compiled program takes no samples, and its runs do not warm it.",
                    counted(worked.bodies as u64, "loop body", "loop bodies"),
                    counted(worked.entries as u64, "typed entry", "typed entries"),
                    counted(worked.entered as u64, "function", "functions"),
                    match worked.steps {
                        0 => "no".to_string(),
                        steps => format!("about {}", about(steps)),
                    },
                    match worked.closed {
                        0 => String::new(),
                        closed => format!(
                            " It gave {} back to the bytecode, where its guesses failed too often.",
                            counted(closed as u64, "way in", "ways in")
                        ),
                    }
                ),
                None => match &seen.unloaded {
                    Some(why) => format!(
                        "none loaded, and the program ran on its bytecode: {}. A compiled program takes no samples, and its runs do not warm it.",
                        why.trim_end_matches('.')
                    ),
                    None => "none loaded: the program carries none, or none for this machine, or CIG_NATIVE=0 turned it off. A compiled program takes no samples, and its runs do not warm it.".to_string(),
                },
            },
        )),
    }
}

/// The native code: what there is, or none and why.
fn native(seen: &Seen) -> Said {
    let script = &seen.script;
    if let Entry::Used(made) = &seen.entry {
        let has = loaded(made, seen.worked, seen.unloaded.as_deref());
        return match seen
            .during
            .iter()
            .rev()
            .find_map(|d| d.took_at.map(|at| (d.asked_at, at)))
        {
            Some((asked, took)) => {
                let (began, what) = match seen.began_on {
                    Some((bodies, entries)) => (
                        format!(
                            "began on what the tin had for the script ({}), ",
                            holds(bodies, entries)
                        ),
                        "what came",
                    ),
                    None => (String::new(), "it"),
                };
                said(
                    "came",
                    format!(
                        "came while the script ran: this run {began}asked cig-cherry after {} steps and has had {what} since step {}. It is {has}",
                        about(asked),
                        about(took),
                    ),
                )
            }
            None => said("loaded", has),
        };
    }
    if let Some(kind) = kind_sentence(seen) {
        return kind;
    }
    if !seen.on_vm {
        return said(
            "tree-walker",
            "none: native code is entered from the bytecode VM, and this run was on the tree-walker.".to_string(),
        );
    }
    if !seen.module_kept {
        return said(
            "module-not-kept",
            "none: the tin does not keep the module this run was on, and native code is kept for a kept module.".to_string(),
        );
    }
    if !seen.loads {
        return said(
            "not-this-machine",
            format!(
                "none: not for this machine. This cig loads native code on {}.",
                cig_native::loader::LOADS_ON
            ),
        );
    }
    if seen.raised {
        return said(
            "raised-rights",
            "none: cig is running with more rights than its caller, and with those it loads no native code and keeps no profile.".to_string(),
        );
    }
    if seen.native_off {
        return said(
            "turned-off",
            match seen.entry {
                Entry::None => "none: CIG_NATIVE=0 turns native code off for this run, and nothing is asked of a compiler.".to_string(),
                _ => "none in this run: CIG_NATIVE=0 turns native code off. The tin has some for this script, and a run without the variable uses it.".to_string(),
            },
        );
    }
    if seen.recorded {
        return said(
            "recorded",
            "none: this run was recorded from its first instruction, and a recording is of the bytecode.".to_string(),
        );
    }
    match seen.entry {
        Entry::AnotherCig => {
            return said(
                "another-cig",
                format!("none: the tin has native code for it that was made for another cig than this one, or that does not read, so it is not used. cig cherry warm {script} makes it again."),
            )
        }
        Entry::AnotherCompiler => {
            return said(
                "another-compiler",
                format!("none: the tin has native code for it that another compiler made than the cig-cherry this cig trusts now, so it is not used. cig cherry warm {script} makes it again."),
            )
        }
        Entry::Refused => {
            return said(
                "refused",
                format!("none: the tin has native code for it that did not pass its checks (the compiler's file changed since it was made, or the entry is damaged), so it is not used. cig cherry warm {script} makes it again."),
            )
        }
        Entry::Without => {
            let slower = seen.paced.is_some_and(|paced| !paced.timed);
            return match slower {
                true => said(
                    "timed-slower",
                    "none in this run: the tin has some for this script, and its runs were slower with it.".to_string(),
                ),
                false => said(
                    "drawn-without",
                    "none in this run: the tin has some for this script, and this run was drawn to go without it, so that the two can be compared.".to_string(),
                ),
            };
        }
        Entry::None | Entry::Unlooked | Entry::Used(_) => {}
    }
    if !seen.warm.asks() {
        return said(
            "warm-off",
            format!("none: warming is turned off (the `warm` setting, or CIG_WARM), so no run asks a compiler. cig cherry warm {script} compiles it by hand."),
        );
    }
    if !seen.profile_on {
        return said(
            "profile-off",
            "none: the `profile` setting is off, so runs take no samples and nothing says what is hot.".to_string(),
        );
    }
    let Some(told) = seen.told.as_ref().filter(|told| told.sampled) else {
        return said(
            "not-sampled",
            "none: this run took no samples, so it learned nothing of what is hot.".to_string(),
        );
    };
    if told.hottest < KEPT {
        let busiest = match told.hottest {
            0 => "no function enough of them to be seen".to_string(),
            counts => {
                let steps = about(steps_of(u64::from(counts)));
                format!("its busiest function about {steps}")
            }
        };
        return said(
            "no-warm-function",
            format!(
                "none: no function ran long enough to be looked at. That's about {} steps of its own in one run; this run took {} in all, and {busiest}.",
                about(steps_of(u64::from(KEPT))),
                about(told.steps),
            ),
        );
    }
    match told.profile {
        Profiled::Never | Profiled::NotRead => {
            return said(
                "no-profile-kept",
                "none: no profile can be kept for this script (the tin cannot be written), so its runs cannot be held against each other.".to_string(),
            )
        }
        Profiled::First => {
            return said(
                "not-settled-first",
                "none yet: the profile has not settled. This is the first run that kept one, and a compiler is asked when a later run agrees with it.".to_string(),
            )
        }
        Profiled::Changed => {
            return said(
                "not-settled",
                "none yet: the profile has not settled. This run found something the runs before it had not (a new place, another type, a hotter loop), and a compiler is asked when a run agrees with what is kept.".to_string(),
            )
        }
        Profiled::Settled | Profiled::Same => {}
    }
    let Some(asked) = &seen.asked else {
        if seen.agreed {
            return said(
                "profile-not-written",
                "none: its runs agree now, and the profile could not be written into the tin, so no compiler was asked about it.".to_string(),
            );
        }
        // The run agreed, and no function was hot enough for a question.
        let need = 1u64 << seen.ask_bucket.min(62);
        let top = told
            .kept_hottest
            .unwrap_or(0)
            .max(told.hottest.max(1).ilog2() as u8);
        let below = 1u64 << (top + 1).min(62);
        return said(
            "not-hot-enough",
            format!(
                "none: its runs agree, and no function is hot enough to ask a compiler about. For a script of {} bytes that takes about {} steps of its own in one run, and none has taken {}.",
                grouped(seen.bytes as u64),
                about(steps_of(need)),
                about(steps_of(below)),
            ),
        );
    };
    match asked {
        Asked::NoCompiler(passed) => said(
            "no-compiler",
            match passed {
                Some(found) => format!("none: there is no compiler a run may start by itself. {found}."),
                None => "none: no compiler is there. A run starts only the cig-cherry this cig trusts or one in cig's own folders (beside cig, $CIGSCRIPT_HOME/bin, ~/.cigscript/bin), never one that only PATH names.".to_string(),
            },
        ),
        Asked::Judged(Some(failed)) => said(
            "judged-failed",
            format!("none: cig-cherry was asked about this profile and failed ({failed}). No run asks again until the profile or the compiler changes; cig cherry why {script} asks now and keeps nothing."),
        ),
        Asked::Judged(None) => said(
            "judged-nothing",
            format!("none: cig-cherry judged this profile and nothing was kept. By its count nothing of the script pays, or it could not do the work; cig cherry why {script} says which, and no run asks again until the profile or the compiler changes."),
        ),
        Asked::Trying { func, .. } => said(
            "trying",
            format!("none: cig-cherry judged this profile and nothing was kept. By its count nothing of the script pays. fn{func} is hot on its bytecode all the same, so its native code is being built to be tried."),
        ),
        Asked::TriedOut => said(
            "tried-out",
            format!("none: a compiler was started for this profile three times and was stopped each time before it was done, so no run starts it again. cig cherry warm {script} does it while you wait."),
        ),
        Asked::NotStarted => said(
            "not-started",
            "none: its runs agree now, and the process that asks a compiler could not be started. A later run tries again.".to_string(),
        ),
        Asked::Started { .. } | Asked::Before | Asked::More { .. } => said(
            "bytecode",
            "none in this run: every step of it ran on the bytecode.".to_string(),
        ),
    }
}

/// How a script's timing stands, in a word and a sentence about its
/// native code: what `--explain-tiers` and `cig cherry why` say of it.
pub(crate) fn paced(standing: &Standing, script: &str) -> Said {
    // Where no run is timed, nothing stands and nothing is under way.
    if !crate::native::TIMES {
        return said(
            "not-timed-here",
            "its runs are not timed on this system: every run that finds it uses it.".to_string(),
        );
    }
    let came = &standing.came;
    let day = i64::try_from(standing.decided)
        .ok()
        .and_then(|secs| chrono::DateTime::from_timestamp(secs, 0))
        .map_or(String::new(), |at| at.format(" on %Y-%m-%d").to_string());
    let hundredths = came.ratio.saturating_add(50) / 100;
    let runs = counted(u64::from(came.native), "run", "runs");
    let held = match came.held {
        Held::Runs => format!("{runs} with it and {} without", came.bytecode),
        Held::Parts => format!("{runs} with it, held to parts of them for which it was off"),
        Held::Beginning => {
            format!("{runs} with it, held to how a run began before it was there")
        }
    };
    let timed = format!(
        "it takes {}.{:02} of the time the bytecode takes ({held}, timed{day})",
        hundredths / 100,
        hundredths % 100,
    );
    match standing.stage {
        Stage::Before => said("not-timed", "no run with it was timed yet.".to_string()),
        Stage::Checking if standing.native >= CHECKS && standing.held.is_none() => said(
            "checking",
            format!(
                "whether it is faster is being timed: {} with it are done, and the next is on the bytecode, to hold them to.",
                counted(standing.native as u64, "run", "runs"),
            ),
        ),
        Stage::Landed | Stage::Checking => {
            let held = match standing.held {
                Some(Held::Runs) => "held to the script's runs from before it was there",
                _ => "held to parts of them for which it is off",
            };
            let runs = match standing.native {
                more if more >= CHECKS => counted(more as u64, "run", "runs"),
                so_far => format!("{so_far} of {CHECKS} runs"),
            };
            said(
                "checking",
                format!("whether it is faster is being timed: {runs} so far, {held}."),
            )
        }
        Stage::Trial => said(
            "trial",
            format!(
                "it is not plainly faster than the bytecode, so each run draws whether to use it: {} with it and {} without so far, {MOST} of each at the most.",
                counted(standing.native as u64, "run", "runs"),
                standing.bytecode
            ),
        ),
        Stage::Decided(Verdict::Faster) => said("faster", format!("{timed}, so it is used.")),
        Stage::Decided(Verdict::Same) => said(
            "same",
            format!("{timed}, which is no difference so many runs can tell, so it is used."),
        ),
        Stage::Decided(Verdict::Slower) => said(
            "slower",
            format!("{timed}, so the script runs on the bytecode alone. It is timed again in thirty days, when there is other native code, or after cig cherry reset {script}."),
        ),
    }
}

/// One function's name as a line starts with it.
fn named(ran: &Ran) -> String {
    let name = match (&ran.name, ran.index) {
        (Some(name), _) => name.clone(),
        (None, 0) => "the top level".to_string(),
        (None, _) => "a function with no name".to_string(),
    };
    match ran.line {
        Some(line) => format!("{name} (line {line})"),
        None => name,
    }
}

/// One function: how hot it was, where it ran, what was given up in
/// this run, and what the profile holds against it.
fn function(ran: &Ran, any_native: bool) -> String {
    let on_bytecode = match ran.samples {
        0 => None,
        samples => Some(about(steps_of(u64::from(samples)))),
    };
    let body = ran.native.as_ref().and_then(|did| did.body.as_ref());
    let entries = ran.native.as_ref().map_or(0, |did| did.entries);
    let bytecode = match &on_bytecode {
        Some(on) => format!("about {on} steps on the bytecode"),
        None => "no sample fell on its bytecode".to_string(),
    };
    let mut parts = Vec::new();
    match body {
        Some(Body::Held { steps, .. }) if *steps > 0 => {
            parts.push(format!("about {} steps in native code", about(*steps)));
            parts.push(bytecode);
        }
        Some(Body::Held { .. }) => {
            parts.push(bytecode);
            parts.push("its native code was loaded and counted no step".to_string());
        }
        Some(Body::NotCome) => {
            parts.push(bytecode);
            parts.push("its native code was never entered".to_string());
        }
        Some(Body::Unused(why)) => {
            parts.push(bytecode);
            parts.push(match why {
                Some(why) => format!("its native code did not load ({why})"),
                None => "its native code does not fit the function and is not used".to_string(),
            });
        }
        None if any_native && entries == 0 => {
            parts.push(bytecode);
            parts.push("it has no native code".to_string());
        }
        None => parts.push(bytecode),
    }
    if entries > 0 {
        parts.push(format!(
            "it has {} for calls with typed arguments",
            counted(entries as u64, "typed entry", "typed entries")
        ));
    }
    if let Some(Body::Held {
        points,
        closed,
        leaves,
        left_at,
        ..
    }) = body
    {
        if *closed > 0 && !ran.tried.is_some_and(|tried| tried.given_up) {
            parts.push(format!(
                "in this run it gave {closed} of its {} into native code back to the bytecode",
                counted(*points as u64, "way", "ways")
            ));
        }
        if *leaves > 0 {
            parts.push(format!(
                "it left its native code on a guess that failed {} at {}",
                counted(*leaves, "time", "times"),
                counted(*left_at as u64, "place", "places")
            ));
        }
    }
    if let Some(tried) = &ran.tried {
        let ratio = f64::from(tried.ratio) / 1_000.0;
        parts.push(match tried.given_up {
            true => format!(
                "this run tried it both ways and took {ratio:.2} times as long with its native code, so from step {} on it is on its bytecode",
                about(tried.at)
            ),
            false => format!(
                "this run tried it both ways and took {ratio:.2} of the time with its native code"
            ),
        });
    }
    if let Some(said) = refused_said(ran) {
        parts.push(said);
    }
    if let Some((lost, closed, left)) = ran.held {
        let mut against = Vec::new();
        if lost > 0 {
            against.push(counted(
                u64::from(lost),
                "build of it that lost",
                "builds of it that lost",
            ));
        }
        if closed > 0 {
            against.push(counted(
                closed as u64,
                "way in that closed",
                "ways in that closed",
            ));
        }
        if left > 0 {
            against.push(counted(
                left as u64,
                "place where a guess kept failing",
                "places where a guess kept failing",
            ));
        }
        if !against.is_empty() {
            parts.push(format!(
                "from earlier runs the profile holds against it {}",
                against.join(", ")
            ));
        }
    }
    format!("{}: {}.", named(ran), parts.join("; "))
}

/// What comes next, where something does.
fn next(seen: &Seen) -> Vec<Said> {
    let mut out = Vec::new();
    if seen.what != What::Script && seen.what != What::DryRun {
        return out;
    }
    if seen.what == What::DryRun {
        if matches!(seen.entry, Entry::Used(_)) {
            out.push(said(
                "dry-run",
                "this was a dry run: it takes no samples and keeps no profile, so nothing follows from it.".to_string(),
            ));
        }
        return out;
    }
    if !seen.on_vm && !seen.no_check && seen.engine == EngineArg::Auto && seen.why_tree.is_none() {
        match seen.plan {
            ChoiceOutcome::TreeWalkerThenMarkSeen => out.push(said(
                "lowered-after-next",
                "the next run is on the tree-walker too, and makes the script's bytecode in the background when it ends; the run after that is on the VM.".to_string(),
            )),
            ChoiceOutcome::TreeWalkerThenLower => out.push(said(
                "lowering",
                "the script's bytecode is being made in the background now, so the next run is on the VM.".to_string(),
            )),
            ChoiceOutcome::TreeWalkerThenLowerWait => out.push(said(
                "lowered",
                "the script's bytecode was made when this run ended (auto_lower = wait), so the next run is on the VM.".to_string(),
            )),
            _ => {}
        }
    }
    if seen.on_vm && seen.module == Some("lowered") && seen.module_kept {
        out.push(said(
            "module-kept",
            "the module is kept, so the next run starts on the VM without lowering anything."
                .to_string(),
        ));
    }
    let sampled = seen
        .told
        .as_ref()
        .filter(|told| told.sampled && told.hottest >= KEPT);
    let again = match seen.entry {
        Entry::Used(_) => " again",
        _ => "",
    };
    match sampled.map(|told| told.profile) {
        Some(Profiled::First) => out.push(said(
            "profile-kept",
            "this run kept a first profile of the script; when a later run agrees with it, cig-cherry is asked what pays.".to_string(),
        )),
        Some(Profiled::Changed) => out.push(said(
            "profile-changed",
            format!("the profile changed in this run; when a run agrees with what is kept, cig-cherry is asked{again}."),
        )),
        _ => {}
    }
    if seen.asked == Some(Asked::Before) {
        out.push(said(
            "asked-during",
            "this run asked cig-cherry while it ran and ended before there was an answer: where something pays, the next run finds it compiled.".to_string(),
        ));
    }
    if let Some(Asked::More { waited }) = &seen.asked {
        let started = match waited {
            false => "cig-cherry was started once more in the background",
            true => "cig-cherry was asked once more and this run waited for it (warm = wait)",
        };
        out.push(said(
            "asked-again",
            format!("this run found something to compile that cig-cherry wasn't asked about before, so {started}: where something pays, the next run finds it compiled."),
        ));
    }
    if let Some(Asked::Trying { func, waited }) = &seen.asked {
        let started = match waited {
            false => "cig-cherry was started in the background",
            true => "cig-cherry was asked and this run waited for it (warm = wait)",
        };
        out.push(said(
            "trying",
            format!("by the compiler's count fn{func} does not pay, and it is hot on its bytecode all the same, so {started} to build its native code beside what pays: a later run that is long enough times it both ways, and it is kept only if it is faster."),
        ));
    }
    if let Some(Asked::Started { before, waited }) = &seen.asked {
        let tries = match before {
            0 => String::new(),
            before => format!(
                " (a process was started for this profile {} before and did not finish; this is try {} of 3)",
                counted(u64::from(*before), "time", "times"),
                before + 1
            ),
        };
        out.push(said(
            "asked",
            match waited {
                false => format!("two runs agree now, so cig-cherry was started in the background{tries}: where something pays, the next run finds it compiled."),
                true => format!("two runs agree now, so cig-cherry was asked and this run waited for it (warm = wait){tries}: where something pays, the next run finds it compiled."),
            },
        ));
    }
    out
}

/// What is said of the run `seen` is of.
pub(crate) fn explain(seen: &Seen) -> Explained {
    let used = match &seen.entry {
        Entry::Used(made) => Some((made.clone(), seen.worked)),
        _ => None,
    };
    // A stream, a dry run and a compiled program get their one sentence
    // and no line a function, unless the run had an entry of the tin.
    let listed = seen.what == What::Script || used.is_some();
    let functions = match (&seen.told, listed) {
        (Some(told), true) => told
            .functions
            .iter()
            .map(|ran| (ran.clone(), function(ran, used.is_some())))
            .collect(),
        _ => Vec::new(),
    };
    Explained {
        script: seen.script.clone(),
        on_vm: seen.on_vm,
        module: match (seen.on_vm, seen.what, seen.module) {
            (true, What::Compiled, _) => None,
            (true, _, Some("cached")) => Some("kept"),
            (true, _, Some(_)) => Some("lowered"),
            _ => None,
        },
        engine: engine(seen),
        native: native(seen),
        loaded: used,
        unloaded: seen.unloaded.clone(),
        during: seen.during.clone(),
        began_on: seen.began_on,
        timing: seen
            .paced
            .map(|run| (run, paced(&run.standing, &seen.script))),
        functions,
        next: next(seen),
    }
}

/// What is said, a line each, for a person.
pub(crate) fn lines(explained: &Explained) -> Vec<String> {
    let mut out = vec![
        format!("tiers of {}, this run:", explained.script),
        format!("  engine: {}", explained.engine.text),
        format!("  native code: {}", explained.native.text),
    ];
    if let Some((_, timing)) = &explained.timing {
        out.push(format!("  its timing: {}", timing.text));
    }
    out.extend(
        explained
            .functions
            .iter()
            .map(|(_, text)| format!("  {text}")),
    );
    out.extend(
        explained
            .next
            .iter()
            .map(|next| format!("  next: {}", next.text)),
    );
    out
}

/// What is said, as one object for a program. The object is put
/// together key by key and not by `serde_json::json!`: the macro keeps a
/// panic's place in the binary for each value it converts, and a place
/// is an address the loader settles at every start.
pub(crate) fn json(explained: &Explained) -> serde_json::Value {
    use serde_json::Value;
    fn object(pairs: Vec<(&str, Value)>) -> Value {
        let pairs = pairs
            .into_iter()
            .map(|(key, value)| (key.to_string(), value));
        Value::Object(pairs.collect())
    }
    let text = |text: &str| Value::from(text);
    let mut native = vec![
        (
            "state",
            text(if explained.loaded.is_some() {
                "loaded"
            } else {
                "none"
            }),
        ),
        ("why", text(explained.native.why)),
        ("text", text(&explained.native.text)),
    ];
    if !explained.during.is_empty() {
        let asked = explained.during.iter().map(|question| {
            object(vec![
                ("at", Value::from(question.asked_at)),
                ("took", Value::from(question.took_at)),
            ])
        });
        native.push(("asked", Value::Array(asked.collect())));
    }
    if let Some((bodies, entries)) = explained.began_on {
        let began_on = vec![
            ("bodies", Value::from(bodies)),
            ("entries", Value::from(entries)),
        ];
        native.push(("began_on", object(began_on)));
    }
    if let Some((made, worked)) = &explained.loaded {
        native.push(("bodies", Value::from(made.bodies)));
        native.push(("entries", Value::from(made.entries)));
        if let Some(file) = &made.file {
            let at = file
                .made
                .and_then(|secs| chrono::DateTime::from_timestamp(secs, 0));
            native.push(("functions", Value::from(file.functions)));
            native.push(("bytes", Value::from(file.bytes)));
            native.push(("made", Value::from(at.map(|at| at.to_rfc3339()))));
            native.push(("compiler", text(&file.compiler)));
            native.push((
                "from",
                text(match file.from {
                    From::OwnRuns => "own-runs",
                    From::Another => "another-profile",
                    From::Nothing => "no-profile",
                }),
            ));
        }
        if let Some(worked) = worked {
            native.push(("entered", Value::from(worked.entered)));
            native.push(("steps", Value::from(worked.steps)));
            native.push(("closed", Value::from(worked.closed)));
        }
    }
    if let Some(why) = &explained.unloaded {
        native.push(("unloaded", text(why)));
    }
    let timing = explained
        .timing
        .as_ref()
        .map_or(Value::Null, |(run, said)| {
            let standing = &run.standing;
            let decided = matches!(standing.stage, Stage::Decided(_));
            let runs = match decided {
                true => (
                    usize::from(standing.came.native),
                    usize::from(standing.came.bytecode),
                ),
                false => (standing.native, standing.bytecode),
            };
            let at = i64::try_from(standing.decided)
                .ok()
                .filter(|_| decided)
                .and_then(|secs| chrono::DateTime::from_timestamp(secs, 0));
            let ratio = decided.then(|| f64::from(standing.came.ratio) / 10_000.0);
            object(vec![
                ("state", text(said.why)),
                (
                    "run",
                    text(match run.path {
                        Path::Native => "native",
                        Path::Bytecode => "bytecode",
                    }),
                ),
                ("timed", Value::from(run.timed)),
                ("native_runs", Value::from(runs.0)),
                ("bytecode_runs", Value::from(runs.1)),
                (
                    "held_to",
                    match if decided {
                        Some(standing.came.held)
                    } else {
                        standing.held
                    } {
                        None => Value::Null,
                        Some(Held::Runs) => text("runs"),
                        Some(Held::Parts) => text("parts"),
                        Some(Held::Beginning) => text("beginning"),
                    },
                ),
                ("ratio", Value::from(ratio)),
                ("decided", Value::from(at.map(|at| at.to_rfc3339()))),
                ("text", text(&said.text)),
            ])
        });
    let functions: Vec<Value> = explained
        .functions
        .iter()
        .map(|(ran, said)| {
            let did = ran.native.as_ref();
            let body = did.and_then(|did| did.body.as_ref());
            let (word, steps, closed, leaves) = match body {
                None => (None, None, 0, 0),
                Some(Body::NotCome) => (Some("not-entered"), None, 0, 0),
                Some(Body::Unused(_)) => (Some("unused"), None, 0, 0),
                Some(Body::Held {
                    steps,
                    closed,
                    leaves,
                    ..
                }) => (
                    Some(if *steps > 0 { "ran" } else { "loaded" }),
                    Some(*steps),
                    *closed,
                    *leaves,
                ),
            };
            let held = ran.held.map(|(lost, closed, left)| {
                object(vec![
                    ("lost", Value::from(lost)),
                    ("closed", Value::from(closed)),
                    ("left", Value::from(left)),
                ])
            });
            let tried = ran.tried.map(|tried| {
                object(vec![
                    ("at", Value::from(tried.at)),
                    ("ratio", Value::from(f64::from(tried.ratio) / 1_000.0)),
                    ("given_up", Value::from(tried.given_up)),
                ])
            });
            let refused = refused_word(ran).map(|(word, ratio, at)| {
                object(vec![
                    ("stands", text(word)),
                    ("ratio", Value::from(ratio.map(|r| f64::from(r) / 1_000.0))),
                    ("at", Value::from(at)),
                ])
            });
            object(vec![
                ("index", Value::from(ran.index)),
                ("name", Value::from(ran.name.clone())),
                ("line", Value::from(ran.line)),
                ("samples", Value::from(ran.samples)),
                ("steps", Value::from(steps_of(u64::from(ran.samples)))),
                ("body", Value::from(word)),
                ("native_steps", Value::from(steps)),
                ("entries", Value::from(did.map_or(0, |did| did.entries))),
                ("closed", Value::from(closed)),
                ("leaves", Value::from(leaves)),
                ("held", held.unwrap_or(Value::Null)),
                ("tried", tried.unwrap_or(Value::Null)),
                ("refused", refused.unwrap_or(Value::Null)),
                ("text", text(said)),
            ])
        })
        .collect();
    let next: Vec<Value> = explained
        .next
        .iter()
        .map(|next| object(vec![("what", text(next.why)), ("text", text(&next.text))]))
        .collect();
    let engine = object(vec![
        ("ran", text(if explained.on_vm { "vm" } else { "tree" })),
        ("module", Value::from(explained.module)),
        ("why", text(explained.engine.why)),
        ("text", text(&explained.engine.text)),
    ]);
    object(vec![(
        "tiers",
        object(vec![
            ("script", text(&explained.script)),
            ("engine", engine),
            ("native", object(native)),
            ("timing", timing),
            ("functions", Value::from(functions)),
            ("next", Value::from(next)),
        ]),
    )])
}

/// How the trial of a function the compiler's rule refused stands, in one
/// word for `--json`, with what the trial measured (the run's time a step
/// with its native code over its time without, in thousandths) and the step
/// it was known at. `None` for a function nothing of that kind is known of.
///
/// - `faster`, `not-faster`: this run tried it, and that is its answer;
/// - `unanswered`: this run began to, and ended before there was one;
/// - `cannot`: its native code cannot be tried;
/// - `kept-faster`, `kept-not-faster`: an earlier run's answer, which this
///   run went by;
/// - `waits`: its native code is there to be tried, and this run did not
///   come to it.
fn refused_word(ran: &Ran) -> Option<(&'static str, Option<u32>, Option<u64>)> {
    use crate::vm::trying::Stands;
    use cig_native::profile::Tried;
    Some(match (ran.refused, ran.kept_tried) {
        (Some(Stands::Came { faster, ratio, at }), _) => {
            let word = if faster { "faster" } else { "not-faster" };
            (word, Some(ratio), Some(at))
        }
        (Some(Stands::Unanswered | Stands::Began), _) => ("unanswered", None, None),
        (Some(Stands::CannotBe), _) => ("cannot", None, None),
        (Some(Stands::Held(true)), _) | (None, Tried::Yes) => ("kept-faster", None, None),
        (Some(Stands::Held(false)), _) => ("kept-not-faster", None, None),
        (None, kept) if kept.answer() == Some(false) => ("kept-not-faster", None, None),
        (None, _) if ran.to_try => ("waits", None, None),
        (None, _) => return None,
    })
}

/// The same, as a clause of the function's line: that the compiler's rule
/// refused it, what the trial measured, and what holds now.
fn refused_said(ran: &Ran) -> Option<String> {
    use cig_native::profile::Tried;
    let (word, ratio, at) = refused_word(ran)?;
    let ratio = ratio.map_or(0.0, |ratio| f64::from(ratio) / 1_000.0);
    let at = at.map(about).unwrap_or_default();
    let refused =
        "the compiler's rule gave it no native code, and it was built all the same to be tried";
    Some(match word {
        "faster" => format!(
            "{refused}: this run took {ratio:.2} of the time with it, so from step {at} on it has it, and the next build keeps it"
        ),
        "not-faster" => format!(
            "{refused}: this run took {ratio:.2} times as long with it, which is no gain that shows, so it stays on its bytecode, and the next build leaves it out"
        ),
        "unanswered" => format!(
            "{refused}: this run began to and ended before there was an answer, so it stays on its bytecode and a later run tries again, three at the most"
        ),
        "cannot" => format!(
            "{refused}, and cannot be: its native code did not load, or a frame that left it would not get back. It stays on its bytecode and is not asked about again"
        ),
        "kept-faster" => "the compiler's rule gave it no native code, and a run that tried it all the same was faster with it: it has native code whatever the rule says".to_string(),
        "kept-not-faster" => match ran.kept_tried {
            Tried::Unanswered(_) => "the compiler's rule gave it no native code, and three runs that set out to try it ended before they had an answer: it stays on its bytecode".to_string(),
            _ => "the compiler's rule gave it no native code, and a run that tried it all the same was no faster with it: it stays on its bytecode".to_string(),
        },
        _ => format!(
            "{refused}: this run did not come to it, so it is on its bytecode still"
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::feedback::Did;
    use crate::vm::trying::Tried;

    fn sum(samples: u32) -> Ran {
        Ran {
            index: 1,
            name: Some("sum".to_string()),
            line: Some(1),
            samples,
            native: None,
            held: None,
            tried: None,
            to_try: false,
            refused: None,
            kept_tried: cig_native::profile::Tried::Never,
        }
    }

    fn told(profile: Profiled, hottest: u32) -> Told {
        Told {
            sampled: true,
            steps: 500_000,
            profile,
            hottest,
            kept_hottest: None,
            functions: match hottest {
                0..KEPT => Vec::new(),
                _ => vec![sum(hottest)],
            },
        }
    }

    /// A run of a script from a file on the VM, on its kept module,
    /// with everything on and no function warm.
    fn seen() -> Seen {
        Seen {
            script: "s.cig".to_string(),
            what: What::Script,
            on_vm: true,
            engine: EngineArg::Auto,
            chosen_by: ChosenBy::Nobody,
            no_check: false,
            auto_lower: AutoLower::On,
            plan: ChoiceOutcome::VmCached,
            module: Some("cached"),
            why_tree: None,
            over: None,
            bytes: 92,
            long: false,
            module_kept: true,
            loads: true,
            raised: false,
            native_off: false,
            recorded: false,
            entry: Entry::None,
            paced: None,
            worked: None,
            during: Vec::new(),
            began_on: None,
            warm: Warm::On,
            profile_on: true,
            told: Some(told(Profiled::NotRead, 16)),
            ask_bucket: 5,
            agreed: false,
            asked: None,
            unloaded: None,
        }
    }

    /// The same run on the tree-walker, with no module.
    fn on_tree(plan: ChoiceOutcome) -> Seen {
        Seen {
            on_vm: false,
            plan,
            module: None,
            module_kept: false,
            bytes: 5000,
            told: None,
            ..seen()
        }
    }

    fn made(bodies: usize, entries: usize, from: From) -> Made {
        Made {
            bodies,
            entries,
            file: Some(MadeFile {
                functions: 2,
                bytes: 4120,
                made: Some(1_798_000_000),
                compiler: "cig-cherry 0.6.0".to_string(),
                from,
            }),
        }
    }

    fn worked(entered: usize, steps: u64) -> Worked {
        Worked {
            entered,
            steps,
            bodies: 2,
            ..Worked::default()
        }
    }

    #[test]
    fn a_count_is_said_in_two_figures_a_person_reads() {
        for (n, said) in [
            (0, "0"),
            (649, "649"),
            (999, "999"),
            (1_000, "1,000"),
            (8_620, "8,600"),
            (65_524, "66,000"),
            (170_888, "170,000"),
            (999_499, "1 million"),
            (1_040_000, "1 million"),
            (4_095_250, "4.1 million"),
            (12_300_000, "12 million"),
            (88_400_000, "88 million"),
            (123_456_789, "120 million"),
            (999_600_000, "1 billion"),
            (1_260_000_000, "1.3 billion"),
            (12_345_678_901, "12 billion"),
            (u64::MAX, "18446744073 billion"),
        ] {
            assert_eq!(about(n), said, "{n}");
        }
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(16_381), "16,381");
        assert_eq!(grouped(1_234_567), "1,234,567");
    }

    #[test]
    fn the_engine_line_says_which_engine_and_the_one_reason_for_it() {
        let kept = explain(&seen());
        assert_eq!(kept.engine.why, "kept");
        assert_eq!(
            kept.engine.text,
            "the bytecode VM, on the module the tin keeps for this text (an earlier run made it)."
        );
        assert_eq!((kept.on_vm, kept.module), (true, Some("kept")));
        // Lowered by this run: because it is short, or because the VM
        // was asked for; kept, or not and why.
        let short = Seen {
            module: Some("lowered"),
            plan: ChoiceOutcome::VmLoweringNow,
            ..seen()
        };
        let said = explain(&short);
        assert_eq!(
            (said.engine.why, said.module),
            ("lowered-short", Some("lowered"))
        );
        assert_eq!(
            said.engine.text,
            "the bytecode VM: the script is no longer than 4 KiB (92 bytes), so this run lowered it itself and kept the module."
        );
        let asked = Seen {
            engine: EngineArg::Vm,
            chosen_by: ChosenBy::Flag,
            bytes: 9000,
            ..short.clone()
        };
        let said = explain(&asked);
        assert_eq!(said.engine.why, "lowered-asked");
        assert_eq!(
            said.engine.text,
            "the bytecode VM: `--engine vm` asks for it, and this run lowered the script itself and kept the module."
        );
        let stream = Seen {
            what: What::Stream,
            module_kept: false,
            ..short.clone()
        };
        assert!(explain(&stream).engine.text.ends_with(
            "so this run lowered it itself; it came from a stream, so the module is not kept."
        ));
        let unkept = Seen {
            module_kept: false,
            ..short.clone()
        };
        assert!(explain(&unkept)
            .engine
            .text
            .ends_with("lowered it itself; the module could not be kept in the tin."));
        let dry = Seen {
            what: What::DryRun,
            module_kept: false,
            ..short
        };
        assert!(explain(&dry)
            .engine
            .text
            .ends_with("so this run lowered it itself."));
    }

    #[test]
    fn the_engine_line_says_why_the_tree_walker_ran_it() {
        let said = |seen: &Seen| {
            let explained = explain(seen);
            assert!(!explained.on_vm);
            assert_eq!(explained.module, None);
            (explained.engine.why, explained.engine.text)
        };
        let first = on_tree(ChoiceOutcome::TreeWalkerThenMarkSeen);
        assert_eq!(
            said(&first),
            (
                "long-first",
                "the tree-walker, because the script is longer than 4 KiB (5,000 bytes) and this is its first run: a script that long takes the tree-walker twice before its bytecode is made.".to_string()
            )
        );
        for plan in [
            ChoiceOutcome::TreeWalkerThenLower,
            ChoiceOutcome::TreeWalkerThenLowerWait,
        ] {
            let (why, text) = said(&on_tree(plan));
            assert_eq!(why, "long-second");
            assert!(
                text.contains(
                    "(5,000 bytes) and this is its second run: its bytecode is made after this run"
                ),
                "{text}"
            );
        }
        let stream = Seen {
            what: What::Stream,
            ..first.clone()
        };
        let (why, text) = said(&stream);
        assert_eq!(why, "long-stream");
        assert!(text.ends_with("came from a stream: nothing is kept for a stream, so every run of it is a first run."), "{text}");
        // The lowering's refusal, with its reason, whichever run met it.
        let refused = Seen {
            why_tree: Some("the lowering does not take it yet: a `vault` block".to_string()),
            ..on_tree(ChoiceOutcome::TreeWalker)
        };
        assert_eq!(
            said(&refused),
            (
                "refused",
                "the tree-walker, because the lowering does not take it yet: a `vault` block."
                    .to_string()
            )
        );
        // Asked for, by a flag, a variable or the setting.
        for (by, how) in [
            (ChosenBy::Flag, "`--engine tree`"),
            (ChosenBy::Variable, "CIG_ENGINE=tree"),
            (ChosenBy::Setting, "the `engine` setting (tree)"),
        ] {
            let asked = Seen {
                engine: EngineArg::Tree,
                chosen_by: by,
                // What a refusal would say is not the reason here.
                why_tree: Some("a refusal".to_string()),
                ..on_tree(ChoiceOutcome::TreeWalker)
            };
            assert_eq!(
                said(&asked),
                (
                    "asked-tree",
                    format!("the tree-walker, because {how} asks for it.")
                )
            );
        }
        let unchecked = Seen {
            no_check: true,
            engine: EngineArg::Tree,
            ..on_tree(ChoiceOutcome::TreeWalker)
        };
        assert_eq!(said(&unchecked).0, "no-check");
        assert!(said(&unchecked)
            .1
            .contains("`--no-check` runs the script as written"));
        let off = Seen {
            auto_lower: AutoLower::Off,
            ..on_tree(ChoiceOutcome::TreeWalker)
        };
        assert_eq!(said(&off).0, "auto-lower-off");
        assert!(said(&off).1.contains("the `auto_lower` setting is off"));
        assert_eq!(said(&on_tree(ChoiceOutcome::TreeWalker)).0, "no-module");
        // A compiled program: its stage's engine.
        let program = Seen {
            what: What::Compiled,
            no_check: true,
            engine: EngineArg::Tree,
            ..seen()
        };
        let on_vm = explain(&program);
        assert_eq!(
            (on_vm.engine.why, on_vm.module),
            ("compiled-bytecode", None)
        );
        assert!(on_vm
            .engine
            .text
            .contains("a compiled program runs the bytecode it carries"));
        let interp = Seen {
            on_vm: false,
            ..program
        };
        assert_eq!(said(&interp).0, "compiled-script");
        assert!(said(&interp).1.contains("`--interp` was said"));
    }

    #[test]
    fn the_native_line_says_none_and_the_first_reason_that_holds() {
        let why = |seen: &Seen| {
            let explained = explain(seen);
            assert_eq!(explained.loaded, None);
            (explained.native.why, explained.native.text)
        };
        let has = |seen: &Seen, word: &str, phrase: &str| {
            let (code, text) = why(seen);
            assert_eq!(code, word, "{text}");
            assert!(text.contains(phrase), "{word}: {text}");
            assert!(text.starts_with("none"), "{text}");
        };
        // No warm function: how a function turns warm, and what this
        // run came to.
        assert_eq!(
            why(&seen()),
            (
                "no-warm-function",
                "none: no function ran long enough to be looked at. That's about 65,000 steps of its own in one run; this run took 500,000 in all, and its busiest function about 33,000.".to_string()
            )
        );
        let with = |profile: Profiled| Seen {
            told: Some(told(profile, 240)),
            ..seen()
        };
        has(
            &with(Profiled::First),
            "not-settled-first",
            "This is the first run that kept one",
        );
        has(
            &with(Profiled::Changed),
            "not-settled",
            "This run found something the runs before it had not",
        );
        has(
            &with(Profiled::Never),
            "no-profile-kept",
            "the tin cannot be written",
        );
        // Its runs agree: hot enough or not, for a script this long.
        for profile in [Profiled::Settled, Profiled::Same] {
            let mild = Seen {
                told: Some(Told {
                    kept_hottest: Some(5),
                    ..told(profile, 56)
                }),
                bytes: 100_100,
                ask_bucket: 6,
                ..seen()
            };
            assert_eq!(
                why(&mild),
                (
                    "not-hot-enough",
                    "none: its runs agree, and no function is hot enough to ask a compiler about. For a script of 100,100 bytes that takes about 130,000 steps of its own in one run, and none has taken 130,000.".to_string()
                )
            );
            // The profile's own count is what stands where it is the
            // higher: a run before this one took more.
            let was_hotter = Seen {
                told: Some(Told {
                    kept_hottest: Some(7),
                    ..told(profile, 56)
                }),
                ask_bucket: 9,
                ..seen()
            };
            has(&was_hotter, "not-hot-enough", "that takes about 1 million steps of its own in one run, and none has taken 520,000");
            let unwritten = Seen {
                agreed: true,
                ..with(profile)
            };
            has(
                &unwritten,
                "profile-not-written",
                "the profile could not be written into the tin",
            );
        }
        // It came to the ask.
        let asked = |asked: Asked| Seen {
            agreed: true,
            asked: Some(asked),
            ..with(Profiled::Same)
        };
        has(&asked(Asked::NoCompiler(None)), "no-compiler", "no compiler is there. A run starts only the cig-cherry this cig trusts or one in cig's own folders");
        has(
            &asked(Asked::NoCompiler(Some("~/bin/cig-cherry can be written by anyone, so no run starts it".to_string()))),
            "no-compiler",
            "there is no compiler a run may start by itself. ~/bin/cig-cherry can be written by anyone, so no run starts it.",
        );
        has(&asked(Asked::Judged(None)), "judged-nothing", "cig-cherry judged this profile and nothing was kept. By its count nothing of the script pays, or it could not do the work; cig cherry why s.cig says which");
        has(
            &asked(Asked::Judged(Some("its generator failed on the script (exit status 4)".to_string()))),
            "judged-failed",
            "was asked about this profile and failed (its generator failed on the script (exit status 4)). No run asks again",
        );
        has(
            &asked(Asked::Trying { func: 3, waited: false }),
            "trying",
            "fn3 is hot on its bytecode all the same, so its native code is being built to be tried.",
        );
        {
            let explained = explain(&asked(Asked::Trying {
                func: 3,
                waited: true,
            }));
            let next: Vec<&str> = explained.next.iter().map(|next| next.why).collect();
            assert!(next.contains(&"trying"), "{next:?}");
            let said = explained.next.iter().find(|next| next.why == "trying");
            let text = said.map(|next| next.text.clone()).unwrap_or_default();
            assert!(
                text.contains("fn3 does not pay") && text.contains("this run waited for it"),
                "{text}"
            );
        }
        has(&asked(Asked::TriedOut), "tried-out", "started for this profile three times and was stopped each time before it was done, so no run starts it again. cig cherry warm s.cig does it while you wait.");
        has(
            &asked(Asked::NotStarted),
            "not-started",
            "the process that asks a compiler could not be started",
        );
        // The run that asks ran on its bytecode, whatever the process
        // has made by the time this is said.
        for waited in [false, true] {
            let started = asked(Asked::Started { before: 0, waited });
            assert_eq!(
                why(&started),
                (
                    "bytecode",
                    "none in this run: every step of it ran on the bytecode.".to_string()
                )
            );
        }
        // What turns it off, each before anything of the profile.
        let hot = asked(Asked::Started {
            before: 0,
            waited: false,
        });
        has(
            &Seen {
                profile_on: false,
                ..hot.clone()
            },
            "profile-off",
            "the `profile` setting is off",
        );
        has(&Seen { warm: Warm::Off, ..hot.clone() }, "warm-off", "warming is turned off (the `warm` setting, or CIG_WARM), so no run asks a compiler. cig cherry warm s.cig compiles it by hand.");
        has(
            &Seen {
                native_off: true,
                ..hot.clone()
            },
            "turned-off",
            "CIG_NATIVE=0 turns native code off for this run, and nothing is asked of a compiler.",
        );
        has(
            &Seen {
                native_off: true,
                entry: Entry::Unlooked,
                ..hot.clone()
            },
            "turned-off",
            "The tin has some for this script, and a run without the variable uses it.",
        );
        has(
            &Seen {
                recorded: true,
                ..hot.clone()
            },
            "recorded",
            "a recording is of the bytecode",
        );
        has(
            &Seen {
                raised: true,
                ..hot.clone()
            },
            "raised-rights",
            "more rights than its caller",
        );
        has(
            &Seen {
                loads: false,
                ..hot.clone()
            },
            "not-this-machine",
            &format!(
                "not for this machine. This cig loads native code on {}.",
                cig_native::loader::LOADS_ON
            ),
        );
        has(
            &Seen {
                module_kept: false,
                ..hot.clone()
            },
            "module-not-kept",
            "the tin does not keep the module this run was on",
        );
        has(
            &Seen {
                told: Some(Told {
                    sampled: false,
                    ..told(Profiled::NotRead, 0)
                }),
                ..hot.clone()
            },
            "not-sampled",
            "this run took no samples",
        );
        has(
            &Seen {
                told: None,
                ..hot.clone()
            },
            "not-sampled",
            "this run took no samples",
        );
        // An entry that is there and is not used.
        has(&Seen { entry: Entry::AnotherCig, ..hot.clone() }, "another-cig", "made for another cig than this one, or that does not read, so it is not used. cig cherry warm s.cig makes it again.");
        has(
            &Seen {
                entry: Entry::AnotherCompiler,
                ..hot.clone()
            },
            "another-compiler",
            "another compiler made than the cig-cherry this cig trusts now",
        );
        has(
            &Seen {
                entry: Entry::Refused,
                ..hot.clone()
            },
            "refused",
            "did not pass its checks",
        );
        // The order: the tree-walker before everything, then the module,
        // the machine, the rights, the variable.
        let all = Seen {
            loads: false,
            raised: true,
            native_off: true,
            recorded: true,
            warm: Warm::Off,
            profile_on: false,
            entry: Entry::AnotherCig,
            ..hot.clone()
        };
        assert_eq!(why(&all).0, "not-this-machine");
        assert_eq!(
            why(&Seen {
                loads: true,
                ..all.clone()
            })
            .0,
            "raised-rights"
        );
        assert_eq!(
            why(&Seen {
                loads: true,
                raised: false,
                ..all.clone()
            })
            .0,
            "turned-off"
        );
        assert_eq!(
            why(&Seen {
                loads: true,
                raised: false,
                native_off: false,
                ..all.clone()
            })
            .0,
            "recorded"
        );
        assert_eq!(
            why(&Seen {
                loads: true,
                raised: false,
                native_off: false,
                recorded: false,
                ..all.clone()
            })
            .0,
            "another-cig"
        );
        assert_eq!(
            why(&Seen {
                loads: true,
                raised: false,
                native_off: false,
                recorded: false,
                entry: Entry::None,
                ..all.clone()
            })
            .0,
            "warm-off"
        );
        assert_eq!(
            why(&Seen {
                module_kept: false,
                ..all.clone()
            })
            .0,
            "module-not-kept"
        );
        let tree = Seen {
            on_vm: false,
            ..all
        };
        assert_eq!(
            why(&tree),
            (
                "tree-walker",
                "none: native code is entered from the bytecode VM, and this run was on the tree-walker.".to_string()
            )
        );
    }

    #[test]
    fn a_stream_a_dry_run_and_a_compiled_program_get_a_sentence_each() {
        let one = |what: What, worked: Option<Worked>| {
            let explained = explain(&Seen {
                what,
                worked,
                told: Some(told(Profiled::First, 240)),
                ..seen()
            });
            assert_eq!(explained.functions, Vec::new(), "{what:?}");
            assert_eq!(explained.next, Vec::new(), "{what:?}");
            assert_eq!(lines(&explained).len(), 3, "{what:?}");
            (explained.native.why, explained.native.text)
        };
        let (why, text) = one(What::Stream, None);
        assert_eq!(why, "stream");
        assert_eq!(text, "none: the script came from a stream (a pipe, a process substitution, standard input), and nothing is kept for a stream: no profile and no native code, so nothing of it is ever compiled.");
        let (why, text) = one(What::DryRun, None);
        assert_eq!(why, "dry-run");
        assert_eq!(text, "none looked at: this was a dry run, which takes no samples and keeps no profile, so it says nothing of where an ordinary run of the script goes.");
        let (why, text) = one(What::Compiled, None);
        assert_eq!(why, "compiled");
        assert_eq!(text, "none loaded: the program carries none, or none for this machine, or CIG_NATIVE=0 turned it off. A compiled program takes no samples, and its runs do not warm it.");
        // One whose section the loader would not take says the loader's
        // reason, and not the three it could have been.
        let refused = explain(&Seen {
            what: What::Compiled,
            unloaded: Some("the system did not map section `native`: MapViewOfFile: the policy named Arbitrary Code Guard forbids it (os error 1655)".to_string()),
            ..seen()
        });
        assert_eq!(refused.native.why, "compiled");
        assert_eq!(
            json(&refused)["tiers"]["native"]["unloaded"],
            "the system did not map section `native`: MapViewOfFile: the policy named Arbitrary Code Guard forbids it (os error 1655)"
        );
        assert_eq!(
            json(&explain(&seen()))["tiers"]["native"].get("unloaded"),
            None
        );
        assert_eq!(refused.native.text, "none loaded, and the program ran on its bytecode: the system did not map section `native`: MapViewOfFile: the policy named Arbitrary Code Guard forbids it (os error 1655). A compiled program takes no samples, and its runs do not warm it.");
        let (why, text) = one(
            What::Compiled,
            Some(Worked {
                entries: 1,
                ..worked(1, 250_000)
            }),
        );
        assert_eq!(why, "compiled");
        assert_eq!(text, "what the program was compiled with (2 loop bodies, 1 typed entry): in this run the native code of 1 function was loaded and counted about 250,000 steps. A compiled program takes no samples, and its runs do not warm it.");
        let (_, text) = one(What::Compiled, Some(worked(0, 0)));
        assert!(text.contains("the native code of 0 functions was loaded and counted no steps. A compiled program"), "{text}");
        let (_, text) = one(
            What::Compiled,
            Some(Worked {
                closed: 2,
                ..worked(1, 0)
            }),
        );
        assert!(text.contains("counted no steps. It gave 2 ways in back to the bytecode, where its guesses failed too often. A compiled program takes no samples"), "{text}");
        // A dry run that was given an entry of the tin says what it had,
        // and that nothing follows from it.
        let dry = explain(&Seen {
            what: What::DryRun,
            entry: Entry::Used(made(2, 0, From::OwnRuns)),
            worked: Some(worked(1, 9000)),
            told: Some(Told {
                sampled: false,
                ..told(Profiled::NotRead, 0)
            }),
            ..seen()
        });
        assert_eq!(dry.native.why, "loaded");
        assert_eq!(
            dry.next,
            [said(
                "dry-run",
                "this was a dry run: it takes no samples and keeps no profile, so nothing follows from it.".to_string()
            )]
        );
    }

    #[test]
    fn a_long_script_on_the_vm_in_its_first_run_says_how_it_got_there() {
        let long = Seen {
            module: Some("lowered"),
            bytes: 18_740,
            long: true,
            ..seen()
        };
        let engine = |seen: &Seen| {
            let said = explain(seen).engine;
            (said.why, said.text)
        };
        let over = Seen {
            over: Some(99_211),
            ..long.clone()
        };
        assert_eq!(
            engine(&over),
            ("started-over", "the bytecode VM: the script is longer than 4 KiB (18,740 bytes), so this run began on the tree-walker. After 99,000 steps it had gone on for long and had done nothing that is done once, so it lowered the script itself and kept the module and started over.".to_string())
        );
        assert_eq!(
            engine(&long),
            ("lowered-waits", "the bytecode VM: the script waits somewhere (time.sleep_ms), and beside that lowering its 18,740 bytes is nothing, so this run did it itself and kept the module.".to_string())
        );
    }

    #[test]
    fn a_run_that_asked_while_it_ran_says_when_and_what_came_of_it() {
        let during = |took_at: Option<u64>| During {
            asked_at: 900_955,
            took_at,
        };
        // It asked twice and took what came the second time.
        let explained = explain(&Seen {
            entry: Entry::Used(made(2, 0, From::OwnRuns)),
            worked: Some(worked(2, 4_095_250)),
            during: vec![during(None), during(Some(2_620_960))],
            ..seen()
        });
        assert_eq!(explained.native.why, "came");
        assert_eq!(
            explained.native.text,
            "came while the script ran: this run asked cig-cherry after 900,000 steps and has had it since step 2.6 million. It is 2 functions (2 loop bodies), 4,120 bytes, made on or before 2026-12-23 at 04:26 UTC by cig-cherry 0.6.0, from the profile the script's own runs kept, as it stands. In this run the loop bodies of 2 functions were loaded and counted about 4.1 million steps."
        );
        let asked = &json(&explained)["tiers"]["native"]["asked"];
        assert_eq!(
            asked,
            &serde_json::json!([
                {"at": 900_955, "took": null},
                {"at": 900_955, "took": 2_620_960},
            ])
        );
        // It began on what the tin had, and what came took the place of it:
        // both are said.
        let explained = explain(&Seen {
            entry: Entry::Used(made(2, 0, From::OwnRuns)),
            worked: Some(worked(2, 4_095_250)),
            during: vec![during(Some(2_620_960))],
            began_on: Some((1, 0)),
            ..seen()
        });
        assert_eq!(explained.native.why, "came");
        assert!(
            explained.native.text.starts_with("came while the script ran: this run began on what the tin had for the script (1 loop body), asked cig-cherry after 900,000 steps and has had what came since step 2.6 million. It is 2 functions (2 loop bodies)"),
            "{}",
            explained.native.text
        );
        assert_eq!(
            json(&explained)["tiers"]["native"]["began_on"],
            serde_json::json!({"bodies": 1, "entries": 0})
        );
        // It started with native code, asked for more, and nothing came.
        let explained = explain(&Seen {
            entry: Entry::Used(made(2, 0, From::OwnRuns)),
            during: vec![during(None)],
            ..seen()
        });
        assert_eq!(explained.native.why, "loaded");
        assert!(json(&explained)["tiers"]["native"]
            .get("began_on")
            .is_none());
        // It ended before there was an answer.
        let explained = explain(&Seen {
            during: vec![during(None)],
            told: Some(told(Profiled::Same, 512)),
            asked: Some(Asked::Before),
            ..seen()
        });
        assert_eq!(explained.native.why, "bytecode");
        let next: Vec<_> = explained.next.iter().map(|said| said.why).collect();
        assert_eq!(next, ["asked-during"]);
    }

    #[test]
    fn the_native_line_says_what_an_entry_holds_who_made_it_and_what_it_did() {
        let with = |made: Made, worked: Option<Worked>| {
            let explained = explain(&Seen {
                entry: Entry::Used(made.clone()),
                worked,
                ..seen()
            });
            assert_eq!(explained.native.why, "loaded");
            assert_eq!(explained.loaded, Some((made, worked)));
            explained.native.text
        };
        assert_eq!(
            with(made(2, 0, From::OwnRuns), Some(worked(2, 4_095_250))),
            "2 functions (2 loop bodies), 4,120 bytes, made on or before 2026-12-23 at 04:26 UTC by cig-cherry 0.6.0, from the profile the script's own runs kept, as it stands. In this run the loop bodies of 2 functions were loaded and counted about 4.1 million steps."
        );
        let typed = with(
            made(0, 1, From::Nothing),
            Some(Worked {
                unit: Unit::Loaded,
                ..Worked::default()
            }),
        );
        assert!(
            typed.starts_with("2 functions (1 typed entry), 4,120 bytes,"),
            "{typed}"
        );
        assert!(typed.ends_with("from no profile. In this run calls ran its typed entries, whose steps are counted with the run's and not apart."), "{typed}");
        let both = with(
            made(1, 3, From::Another),
            Some(Worked {
                refused: 1,
                closed: 2,
                unit: Unit::Refused,
                ..worked(0, 0)
            }),
        );
        assert!(both.contains("(1 loop body and 3 typed entries)"), "{both}");
        assert!(both.contains("from another profile than the one kept now (a file somebody named, or the kept one before it changed)"), "{both}");
        assert!(both.contains("In this run none of its loop bodies was loaded, and its typed entries did not load, so the calls they are for ran on the bytecode."), "{both}");
        assert!(
            both.contains(
                "The loop bodies of 1 function did not load, and those ran on the bytecode."
            ),
            "{both}"
        );
        assert!(
            both.ends_with(
                "It gave 2 ways in back to the bytecode, where its guesses failed too often."
            ),
            "{both}"
        );
        // Why what did not load did not, in the loader's words, where the
        // run kept them: of a part, and of an entry the run loaded none of.
        let said = |worked: Option<Worked>| {
            explain(&Seen {
                entry: Entry::Used(made(1, 3, From::Another)),
                worked,
                unloaded: Some("the system did not map section `native`: mprotect: Permission denied (os error 13)".to_string()),
                ..seen()
            })
            .native
            .text
        };
        let partly = said(Some(Worked {
            refused: 1,
            ..worked(0, 0)
        }));
        assert!(
            partly.ends_with("The loop bodies of 1 function did not load, and those ran on the bytecode. What did not load, and first why: the system did not map section `native`: mprotect: Permission denied (os error 13)."),
            "{partly}"
        );
        let wholly = said(None);
        assert!(
            wholly.ends_with("from another profile than the one kept now (a file somebody named, or the kept one before it changed). This run did not load it, and ran on the bytecode: the system did not map section `native`: mprotect: Permission denied (os error 13)."),
            "{wholly}"
        );
        let idle = with(made(1, 1, From::OwnRuns), Some(worked(1, 0)));
        assert!(idle.ends_with("In this run the loop bodies of 1 function were loaded and counted no step, and no call came to one of its typed entries."), "{idle}");
        let never = with(made(1, 0, From::OwnRuns), None);
        assert!(
            never.ends_with(
                "This run never came to load it: it called none of the script's functions."
            ),
            "{never}"
        );
        // An entry whose file is another by now: only what the run held.
        let replaced = Made {
            bodies: 2,
            entries: 0,
            file: None,
        };
        assert_eq!(
            with(replaced, Some(worked(1, 9000))),
            "2 loop bodies; another entry took its place in the tin while this run was going, so no more is said of the one it had. In this run the loop bodies of 1 function were loaded and counted about 9,000 steps."
        );
        // A time that does not read is said so.
        let mut undated = made(1, 0, From::OwnRuns);
        if let Some(file) = &mut undated.file {
            file.made = None;
        }
        assert!(
            with(undated, None).contains("made at a time that does not read by cig-cherry 0.6.0")
        );
    }

    #[test]
    fn a_functions_line_says_what_became_of_a_function_the_rule_refused() {
        use crate::vm::trying::Stands;
        use cig_native::profile::Tried;
        let refused =
            "the compiler's rule gave it no native code, and it was built all the same to be tried";
        let line = |ran: &Ran| function(ran, true);
        let word = |ran: &Ran| refused_word(ran).map(|(word, _, _)| word);
        // This run's own answer, with what it measured and from where on.
        let came = |faster: bool, ratio: u32| Ran {
            to_try: true,
            refused: Some(Stands::Came {
                faster,
                ratio,
                at: 2_400_000,
            }),
            ..sum(240)
        };
        assert_eq!(word(&came(true, 240)), Some("faster"));
        assert!(
            line(&came(true, 240)).ends_with(&format!(
                "{refused}: this run took 0.24 of the time with it, so from step 2.4 million on it has it, and the next build keeps it."
            )),
            "{}",
            line(&came(true, 240))
        );
        assert_eq!(word(&came(false, 1_012)), Some("not-faster"));
        assert!(
            line(&came(false, 1_012)).ends_with(&format!(
                "{refused}: this run took 1.01 times as long with it, which is no gain that shows, so it stays on its bytecode, and the next build leaves it out."
            )),
            "{}",
            line(&came(false, 1_012))
        );
        // A run that did not get that far, one that ended in the trial, and
        // a function that cannot be tried.
        let stands = |stands: Option<Stands>| Ran {
            to_try: true,
            refused: stands,
            ..sum(240)
        };
        assert_eq!(word(&stands(None)), Some("waits"));
        assert!(line(&stands(None)).contains("this run did not come to it"));
        assert_eq!(word(&stands(Some(Stands::Unanswered))), Some("unanswered"));
        assert!(line(&stands(Some(Stands::Unanswered))).contains("three at the most"));
        assert_eq!(word(&stands(Some(Stands::CannotBe))), Some("cannot"));
        assert!(line(&stands(Some(Stands::CannotBe))).contains("is not asked about again"));
        // An earlier run's answer, which this run went by or only read.
        let kept = |kept_tried: Tried, refused: Option<Stands>| Ran {
            kept_tried,
            refused,
            ..sum(240)
        };
        for ran in [
            kept(Tried::Yes, Some(Stands::Held(true))),
            kept(Tried::Yes, None),
        ] {
            assert_eq!(word(&ran), Some("kept-faster"));
            assert!(line(&ran).contains("it has native code whatever the rule says"));
        }
        for ran in [
            kept(Tried::No, Some(Stands::Held(false))),
            kept(Tried::No, None),
        ] {
            assert_eq!(word(&ran), Some("kept-not-faster"));
            assert!(line(&ran).contains("was no faster with it: it stays on its bytecode"));
        }
        let thrice = kept(Tried::Unanswered(3), None);
        assert_eq!(word(&thrice), Some("kept-not-faster"));
        assert!(line(&thrice).contains("three runs that set out to try it"));
        // One or two runs without an answer are said by the entry that
        // still holds the body, and a function nothing is known of says
        // nothing.
        assert_eq!(word(&kept(Tried::Unanswered(2), None)), None);
        assert_eq!(word(&sum(240)), None);
        assert!(!line(&sum(240)).contains("rule"));
    }

    #[test]
    fn a_functions_line_says_how_hot_it_was_where_it_ran_and_what_was_given_up() {
        let body = |body: Body, entries: usize| {
            Some(Did {
                func: 1,
                body: Some(body),
                entries,
            })
        };
        let held = |steps: u64, closed: usize, leaves: u64| Body::Held {
            steps,
            points: 2,
            closed,
            leaves,
            left_at: usize::from(leaves > 0),
        };
        assert_eq!(
            function(&sum(240), false),
            "sum (line 1): about 490,000 steps on the bytecode."
        );
        assert_eq!(
            function(&sum(240), true),
            "sum (line 1): about 490,000 steps on the bytecode; it has no native code."
        );
        let ran = Ran {
            native: body(held(4_095_250, 0, 0), 0),
            ..sum(32)
        };
        assert_eq!(
            function(&ran, true),
            "sum (line 1): about 4.1 million steps in native code; about 65,000 steps on the bytecode."
        );
        let gave_up = Ran {
            native: body(held(900, 1, 128), 0),
            held: Some((2, 1, 3)),
            ..sum(0)
        };
        assert_eq!(
            function(&gave_up, true),
            "sum (line 1): about 900 steps in native code; no sample fell on its bytecode; in this run it gave 1 of its 2 ways into native code back to the bytecode; it left its native code on a guess that failed 128 times at 1 place; from earlier runs the profile holds against it 2 builds of it that lost, 1 way in that closed, 3 places where a guess kept failing."
        );
        let tried = |given_up: bool, ratio: u32| Ran {
            native: body(held(9_000_000, if given_up { 2 } else { 0 }, 0), 0),
            tried: Some(Tried {
                func: 1,
                given_up,
                ratio,
                at: 540_000_000,
            }),
            ..sum(32)
        };
        assert_eq!(
            function(&tried(true, 1_183), true),
            "sum (line 1): about 9 million steps in native code; about 65,000 steps on the bytecode; this run tried it both ways and took 1.18 times as long with its native code, so from step 540 million on it is on its bytecode."
        );
        assert_eq!(
            function(&tried(false, 836), true),
            "sum (line 1): about 9 million steps in native code; about 65,000 steps on the bytecode; this run tried it both ways and took 0.84 of the time with its native code."
        );
        let idle = Ran {
            native: body(held(0, 0, 0), 2),
            ..sum(64)
        };
        assert_eq!(
            function(&idle, true),
            "sum (line 1): about 130,000 steps on the bytecode; its native code was loaded and counted no step; it has 2 typed entries for calls with typed arguments."
        );
        let not_come = Ran {
            native: body(Body::NotCome, 0),
            ..sum(0)
        };
        assert_eq!(
            function(&not_come, true),
            "sum (line 1): no sample fell on its bytecode; its native code was never entered."
        );
        let unused = |why: Option<&str>| Ran {
            native: body(Body::Unused(why.map(str::to_string)), 0),
            held: Some((1, 0, 0)),
            ..sum(40)
        };
        assert_eq!(
            function(&unused(Some("the system refused the mapping")), true),
            "sum (line 1): about 82,000 steps on the bytecode; its native code did not load (the system refused the mapping); from earlier runs the profile holds against it 1 build of it that lost."
        );
        assert!(function(&unused(None), true)
            .contains("its native code does not fit the function and is not used"));
        let typed = Ran {
            native: Some(Did {
                func: 1,
                body: None,
                entries: 1,
            }),
            ..sum(0)
        };
        assert_eq!(
            function(&typed, true),
            "sum (line 1): no sample fell on its bytecode; it has 1 typed entry for calls with typed arguments."
        );
        // The top level, a lambda, and a function that was never loaded.
        let top = Ran {
            index: 0,
            name: None,
            ..sum(32)
        };
        assert!(function(&top, false).starts_with("the top level (line 1): "));
        let lambda = Ran {
            index: 3,
            name: None,
            line: None,
            ..sum(32)
        };
        assert!(function(&lambda, false).starts_with("a function with no name: "));
    }

    #[test]
    fn what_comes_next_is_said_where_something_does() {
        let next = |seen: &Seen| explain(seen).next;
        let words = |seen: &Seen| next(seen).iter().map(|n| n.why).collect::<Vec<_>>();
        assert_eq!(next(&seen()), Vec::new());
        // The tree-walker's three, by what the run leaves behind.
        let first = on_tree(ChoiceOutcome::TreeWalkerThenMarkSeen);
        assert_eq!(
            next(&first),
            [said("lowered-after-next", "the next run is on the tree-walker too, and makes the script's bytecode in the background when it ends; the run after that is on the VM.".to_string())]
        );
        assert_eq!(
            next(&on_tree(ChoiceOutcome::TreeWalkerThenLower)),
            [said("lowering", "the script's bytecode is being made in the background now, so the next run is on the VM.".to_string())]
        );
        assert_eq!(
            next(&on_tree(ChoiceOutcome::TreeWalkerThenLowerWait)),
            [said("lowered", "the script's bytecode was made when this run ended (auto_lower = wait), so the next run is on the VM.".to_string())]
        );
        // Nothing follows for a script nothing is kept of, or that the
        // tree-walker runs for good.
        assert_eq!(
            next(&Seen {
                what: What::Stream,
                ..first.clone()
            }),
            Vec::new()
        );
        assert_eq!(
            next(&Seen {
                engine: EngineArg::Tree,
                ..first.clone()
            }),
            Vec::new()
        );
        assert_eq!(
            next(&Seen {
                no_check: true,
                ..first.clone()
            }),
            Vec::new()
        );
        assert_eq!(
            next(&Seen {
                why_tree: Some("refused".to_string()),
                ..first
            }),
            Vec::new()
        );
        assert_eq!(next(&on_tree(ChoiceOutcome::TreeWalker)), Vec::new());
        // A first run on the VM keeps its module, and a profile where a
        // function was warm.
        let lowered = Seen {
            module: Some("lowered"),
            told: Some(told(Profiled::First, 240)),
            ..seen()
        };
        assert_eq!(words(&lowered), ["module-kept", "profile-kept"]);
        assert_eq!(
            next(&lowered)[0].text,
            "the module is kept, so the next run starts on the VM without lowering anything."
        );
        assert_eq!(next(&lowered)[1].text, "this run kept a first profile of the script; when a later run agrees with it, cig-cherry is asked what pays.");
        assert_eq!(
            words(&Seen {
                module_kept: false,
                ..lowered.clone()
            }),
            ["profile-kept"]
        );
        // No function warm: no profile was kept, whatever the run read.
        assert_eq!(
            words(&Seen {
                told: Some(told(Profiled::First, 24)),
                ..lowered
            }),
            ["module-kept"]
        );
        let changed = Seen {
            told: Some(told(Profiled::Changed, 240)),
            ..seen()
        };
        assert_eq!(
            next(&changed),
            [said("profile-changed", "the profile changed in this run; when a run agrees with what is kept, cig-cherry is asked.".to_string())]
        );
        let changed_under_code = Seen {
            entry: Entry::Used(made(1, 0, From::OwnRuns)),
            ..changed
        };
        assert!(next(&changed_under_code)[0]
            .text
            .ends_with("cig-cherry is asked again."));
        // The run that asks.
        let asked = |before: u8, waited: bool| Seen {
            told: Some(told(Profiled::Settled, 240)),
            agreed: true,
            asked: Some(Asked::Started { before, waited }),
            ..seen()
        };
        assert_eq!(
            next(&asked(0, false)),
            [said("asked", "two runs agree now, so cig-cherry was started in the background: where something pays, the next run finds it compiled.".to_string())]
        );
        assert_eq!(
            next(&asked(0, true))[0].text,
            "two runs agree now, so cig-cherry was asked and this run waited for it (warm = wait): where something pays, the next run finds it compiled."
        );
        assert!(next(&asked(1, false))[0].text.contains("started in the background (a process was started for this profile 1 time before and did not finish; this is try 2 of 3): where"));
        assert!(next(&asked(2, false))[0]
            .text
            .contains("2 times before and did not finish; this is try 3 of 3"));
        // An ask that started nothing leaves nothing to come.
        let judged = Seen {
            asked: Some(Asked::Judged(None)),
            ..asked(0, false)
        };
        assert_eq!(next(&judged), Vec::new());
    }

    #[test]
    fn the_lines_and_the_object_say_the_same_in_the_same_order() {
        let ran = Ran {
            native: Some(Did {
                func: 1,
                body: Some(Body::Held {
                    steps: 4_095_250,
                    points: 2,
                    closed: 1,
                    leaves: 64,
                    left_at: 1,
                }),
                entries: 1,
            }),
            held: Some((1, 2, 3)),
            tried: Some(Tried {
                func: 1,
                given_up: false,
                ratio: 840,
                at: 540_000_000,
            }),
            ..sum(32)
        };
        let seen = Seen {
            entry: Entry::Used(made(1, 1, From::OwnRuns)),
            worked: Some(Worked {
                closed: 1,
                entries: 1,
                ..worked(1, 4_095_250)
            }),
            told: Some(Told {
                functions: vec![ran, sum(240)],
                ..told(Profiled::Changed, 240)
            }),
            ..seen()
        };
        let explained = explain(&seen);
        let said = lines(&explained);
        assert_eq!(said.len(), 6, "{said:?}");
        assert_eq!(said[0], "tiers of s.cig, this run:");
        assert!(said[1].starts_with("  engine: the bytecode VM, on the module the tin keeps"));
        assert!(said[2].starts_with(
            "  native code: 2 functions (1 loop body and 1 typed entry), 4,120 bytes, made on or before "
        ));
        assert!(said[3].starts_with("  sum (line 1): about 4.1 million steps in native code; about 65,000 steps on the bytecode; it has 1 typed entry"));
        assert_eq!(
            said[4],
            "  sum (line 1): about 490,000 steps on the bytecode; it has no native code."
        );
        assert_eq!(said[5], "  next: the profile changed in this run; when a run agrees with what is kept, cig-cherry is asked again.");
        let object = json(&explained);
        let tiers = &object["tiers"];
        assert_eq!(tiers["script"], "s.cig");
        assert_eq!(
            tiers["engine"],
            serde_json::json!({
                "ran": "vm",
                "module": "kept",
                "why": "kept",
                "text": explained.engine.text,
            })
        );
        assert_eq!(
            tiers["native"],
            serde_json::json!({
                "state": "loaded",
                "why": "loaded",
                "text": explained.native.text,
                "bodies": 1,
                "entries": 1,
                "functions": 2,
                "bytes": 4120,
                "made": "2026-12-23T04:26:40+00:00",
                "compiler": "cig-cherry 0.6.0",
                "from": "own-runs",
                "entered": 1,
                "steps": 4_095_250,
                "closed": 1,
            })
        );
        assert_eq!(
            tiers["functions"][0],
            serde_json::json!({
                "index": 1,
                "name": "sum",
                "line": 1,
                "samples": 32,
                "steps": 65_248,
                "body": "ran",
                "native_steps": 4_095_250,
                "entries": 1,
                "closed": 1,
                "leaves": 64,
                "held": { "lost": 1, "closed": 2, "left": 3 },
                "tried": { "at": 540_000_000, "ratio": 0.84, "given_up": false },
                "refused": null,
                "text": explained.functions[0].1,
            })
        );
        assert_eq!(tiers["functions"][1]["body"], serde_json::Value::Null);
        assert_eq!(tiers["functions"][1]["held"], serde_json::Value::Null);
        assert_eq!(tiers["functions"][1]["tried"], serde_json::Value::Null);
        assert_eq!(tiers["functions"][1]["steps"], 489_360);
        assert_eq!(
            tiers["next"],
            serde_json::json!([{
                "what": "profile-changed",
                "text": explained.next[0].text,
            }])
        );
        // A run with no native code and nothing to come.
        let plain = json(&explain(&super::tests::seen()));
        assert_eq!(plain["tiers"]["native"]["state"], "none");
        assert_eq!(plain["tiers"]["native"]["why"], "no-warm-function");
        assert_eq!(plain["tiers"]["native"].get("bytes"), None);
        assert_eq!(plain["tiers"]["functions"], serde_json::json!([]));
        assert_eq!(plain["tiers"]["next"], serde_json::json!([]));
        // The tree-walker has no module; the other words of a body.
        let tree = json(&explain(&on_tree(ChoiceOutcome::TreeWalker)));
        assert_eq!(tree["tiers"]["engine"]["ran"], "tree");
        assert_eq!(tree["tiers"]["engine"]["module"], serde_json::Value::Null);
        for (body, word) in [
            (Body::NotCome, "not-entered"),
            (Body::Unused(None), "unused"),
            (
                Body::Held {
                    steps: 0,
                    points: 1,
                    closed: 0,
                    leaves: 0,
                    left_at: 0,
                },
                "loaded",
            ),
        ] {
            let ran = Ran {
                native: Some(Did {
                    func: 1,
                    body: Some(body),
                    entries: 0,
                }),
                ..sum(0)
            };
            let one = Seen {
                entry: Entry::Used(Made {
                    bodies: 1,
                    entries: 0,
                    file: None,
                }),
                told: Some(Told {
                    functions: vec![ran],
                    ..told(Profiled::NotRead, 0)
                }),
                ..super::tests::seen()
            };
            let object = json(&explain(&one));
            assert_eq!(object["tiers"]["functions"][0]["body"], word);
            assert_eq!(object["tiers"]["native"].get("made"), None);
        }
    }
}
