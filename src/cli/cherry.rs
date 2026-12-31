// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! `cig cherry`: native code for a script's typed entries and planned
//! loops, kept in the tin. `warm` is the one command a person types:
//! [`crate::cherry::warm`] does the work and prints nothing, and what a
//! user reads and what `cig` exits with is decided here.
//!
//! `cig cherry __warm <script>` is the other, hidden: what a run starts
//! by itself once the profile it keeps has settled
//! ([`run::internal_warm`]). It prints nothing for a person and always
//! exits with 0.
//! It is a command under `cherry` and not one of `cig`'s own because a
//! start of any `cig` builds every top-level command's name: the 33rd of
//! them made the list of commands grow, and every start, `hello`'s too,
//! executed 9,674 instructions more (counted). Under `cherry` it is
//! built only when `cherry` is the command.
//!
//! | what happened | standard output | standard error | exit |
//! |---|---|---|---|
//! | an entry is installed and loads | `warmed <script>: ...` | | 0 |
//! | nothing to compile, or not this cig's to warm | `nothing to warm in <script>: <why>` | | 0 |
//! | the script does not parse or check | | what `cig run` says | 2 |
//! | the script or its pin cannot be read | | what `cig run` says | 3 |
//! | the script is a stream (a pipe, a process substitution, a device) | | the diagnostic (`E810`) | 3 |
//! | the profile `--profile` names cannot be read, is no profile, or is of another module | | the diagnostic (`E800`) | 3 |
//! | there is no compiler | | two lines | 127 |
//! | a code of the `cherry` family | | the diagnostic | 1 |
//! | the tin or the disk | | one line | 1 |
//!
//! `cig cherry why <script>` asks the compiler what it makes of the
//! profile the script's runs kept, and says it a function a line
//! ([`crate::cherry::why`] asks and keeps nothing; [`why_lines`] is what
//! is said). It changes no file.
//!
//! | what happened | standard output | standard error | exit |
//! |---|---|---|---|
//! | the compiler weighed the profile | a line a function, the script's sum, where it stands now | | 0 |
//! | no profile is kept yet | what the script still lacks | | 0 |
//! | a stream, a compiled program, a script another cig runs or the lowering does not take | `nothing to weigh in <script>: <why>` | | 0 |
//! | anything `warm` stops on before it compiles | | what `warm` says | as `warm` |
//!
//! `cig cherry reset [<script>]` forgets what the script's runs were timed
//! at (decision 0012), or every script's: the next runs are timed from the
//! start. It is here for the same reason as `__warm`.
//!
//! `--profile <PROFILE>` names a profile of the script's module, in the
//! bytes `cig __feedback --profile` writes. `warm` reads it, holds it to
//! the module, and hands it to the compiler after the script's text or
//! its module; the entry records its hash.
//!
//! Without the option `warm` compiles from the profile kept for the
//! script's module, where ordinary runs of the script left one in the tin
//! and the `profile` setting is on: it is handed over the same way, and
//! the entry records the hash of what was handed. Where none is kept,
//! nothing is read and nothing more is handed over, and the entry says it
//! was built from no profile, as before there was a kept one.
//! `--no-profile` compiles from none whatever is kept. The two options
//! together are a usage error.
//!
//! `--backend <NAME>` says which of the compiler's back ends makes the
//! machine code, over what the `backend` setting says. A name it does not
//! list is one line on standard error and exit 1, with nothing compiled.
//! `own`, what cig Flint was called before it had a name, is a usage error
//! that says the name, wherever it was given.
//!
//! With `--verbose`, standard error also has what the compiler reported
//! and, where `warm` asked for the script's typed entries and kept its
//! loops alone, one line that says why, before the report. Before both
//! comes one line that says which profile the compiler was handed: the
//! kept one, with its length as handed; the file that was named; or
//! none, because `--no-profile` said so or the setting is off. Where
//! none is kept and nothing was said, there is no such line. Without
//! `--verbose` none of this is said: it is not a failure, and the
//! `warmed` line counts what was kept.
//!
//! Where `warm` accepted another compiler than the one this cig trusted
//! before, the entries that one made are no longer used. Standard error
//! then has one line that counts the other scripts it left so, whether
//! this script was warmed, had nothing to warm, or `warm` then failed,
//! with `--verbose` and without it; with none there is no line.

use super::{exit, run, Ctx};
#[cfg(test)]
use crate::cherry::WeighedFunction;
use crate::cherry::{Asked, Counted, Now, Stopped, Verdict, Warmed, Weighed, WhyCame};
use std::path::{Path, PathBuf};

#[derive(clap::Subcommand)]
#[command(defer = true)]
pub enum CherryCommand {
    /// Compile a script's planned loops to native code once and keep them in the tin, where every later `cig run` of the script loads them. Runs no line of the script; needs the compiler, `cig-cherry`.
    Warm {
        /// The script to warm.
        file: PathBuf,
        /// Also print, on standard error, what the compiler reported (a line a function, then a total) and, where the script's typed entries were not kept, why.
        #[arg(long)]
        verbose: bool,
        /// Hand the compiler this profile of the script, and not the one kept from its runs: what a run of it saw at its instructions, as `cig __feedback --profile <PROFILE> <FILE>` writes it. The compiler guesses types from it, each guess under a test. The profile has to be of the script as it is now (any change to its text makes another module), and the kept code records which profile it was built from.
        #[arg(long, value_name = "PROFILE")]
        profile: Option<PathBuf>,
        /// Hand the compiler no profile, whatever the script's runs left in the tin. Without this and without `--profile`, the profile kept for the script is handed over where there is one.
        #[arg(long, conflicts_with = "profile")]
        no_profile: bool,
        /// Which of the compiler's back ends makes the machine code: `auto` (its own choice) or a name `cig-cherry --versions` lists, as `flint` (cig's own) or `cranelift`. Without this the `backend` setting says which.
        #[arg(long, value_name = "NAME")]
        backend: Option<String>,
    },
    /// Ask cig-cherry what it makes of the profile a script's runs kept, and say it a function a line: how hot it was, what native code would save a run and cost to carry, whether it is compiled and why; then the script's sum against what a compile costs, and where the script stands now. Keeps nothing, changes no file and runs no line of the script; `cig run --explain-tiers` says what one run did.
    Why {
        /// The script to ask about.
        file: PathBuf,
    },
    /// Forget what a script's runs were timed at, so that its next runs find out again whether its native code or its bytecode is the faster (`cig run --explain-tiers` says how that stands). Without a script, forget every script's. The native code itself stays.
    Reset {
        /// The script to time again.
        file: Option<PathBuf>,
    },
    /// Ask cig-cherry what of a script pays to compile, from the profile its runs kept, and keep the answer as `warm` would (what a run starts in the background once that profile has settled; decision 0009). Prints nothing for a person; a failure is one line in `cig doctor`.
    #[command(hide = true, name = "__warm")]
    InternalWarm {
        /// The script to warm.
        file: PathBuf,
        /// Nobody waits for this process (what a run says that leaves it behind and ends): it takes the lowest priority there is first. Without this it keeps its priority, as a command somebody typed or waits for does.
        #[arg(long)]
        background: bool,
        /// The functions the run that asks has a frame of, by their index in the script's module, with a comma between two: it is not over, and they need a way into their loops.
        #[arg(long, value_name = "I,J,...", value_delimiter = ',')]
        running: Vec<u32>,
        /// The run that starts this asked before: wait for the process of that question to end, and then look at what the run left (decision 0015).
        #[arg(long)]
        again: bool,
        /// The function to try, by its index in the script's module: the compiler's rule gave it no native code, and it is hot on its bytecode all the same. Its body is kept beside what pays, for a run to time it (decision 0023).
        #[arg(long = "try", value_name = "I")]
        tries: Option<u32>,
    },
}

pub fn cherry_cmd(ctx: &Ctx, command: CherryCommand) -> i32 {
    match command {
        CherryCommand::Warm {
            file,
            verbose,
            profile,
            no_profile,
            backend,
        } => {
            let asked = match (&profile, no_profile) {
                (Some(file), _) => Asked::File(file),
                (None, true) => Asked::None,
                (None, false) => Asked::Kept,
            };
            warm(ctx, &file, verbose, asked, backend.as_deref())
        }
        CherryCommand::Why { file } => why(ctx, &file),
        CherryCommand::Reset { file } => reset(ctx, file.as_deref()),
        CherryCommand::InternalWarm {
            file,
            background,
            running,
            again,
            tries,
        } => run::internal_warm(&file, background, &running, again, tries),
    }
}

/// `cig cherry why <script>`: what is said, and the exit status.
fn why(ctx: &Ctx, file: &Path) -> i32 {
    let name = file.to_string_lossy().to_string();
    match crate::cherry::why(file) {
        Ok(why) => {
            for line in why_lines(&name, &why) {
                outln!("{line}");
            }
            exit::OK
        }
        Err(stopped) => stopped_exit(ctx, &name, false, stopped),
    }
}

/// `cig cherry reset [<script>]`: what is said, and the exit status.
fn reset(ctx: &Ctx, file: Option<&Path>) -> i32 {
    let Some(file) = file else {
        let gone = crate::burn::paces::forget_all().removed;
        outln!(
            "forgot what the runs of {} were timed at",
            counted(gone, "script")
        );
        return exit::OK;
    };
    let name = file.to_string_lossy().to_string();
    match crate::cherry::reset(file) {
        Ok(true) => outln!(
            "forgot what the runs of {name} were timed at: the next ones are timed from the start"
        ),
        Ok(false) => {
            outln!("no run of {name} as it is now was timed, so there is nothing to forget")
        }
        Err(stopped) => return stopped_exit(ctx, &name, false, stopped),
    }
    exit::OK
}

/// The steps that one count of a sample stands for, and the counts that make a
/// function worth a profile, as `cig cherry why` says them.
const QUANTUM: u64 = crate::vm::feedback::QUANTUM;
const KEPT: u32 = crate::vm::feedback::KEPT;

/// What `cig cherry why` adds to a function's line where a run tried native
/// code the compiler's rule had given it none of, or is to (decision 0023):
/// what the trial came to, and what holds now.
fn tried_said(tried: cig_native::profile::Tried, trying: bool) -> Option<String> {
    use cig_native::profile::{Tried, TRIES_MOST};
    Some(match tried {
        Tried::Yes => "a run that tried it all the same was faster with it, so it is compiled whatever the rule says".to_string(),
        Tried::No => "a run that tried it all the same was no faster with it, so it stays on its bytecode".to_string(),
        Tried::Unanswered(runs) if runs >= TRIES_MOST => "three runs set out to try it all the same and ended before they had an answer, so it stays on its bytecode".to_string(),
        Tried::Unanswered(runs) => format!(
            "its native code was built all the same to be tried, and {} set out to and ended before there was an answer; a run that is long enough tries again",
            counted(u64::from(runs), "run")
        ),
        Tried::Never if trying => "its native code was built all the same, and a run that is long enough tries it against its bytecode".to_string(),
        Tried::Never => return None,
    })
}

/// Which kinds of values native code of `function` is for: behind "compiled", in `cig cherry
/// why`. Nothing where the compiler didn't say.
fn for_kinds(function: &crate::cherry::WeighedFunction) -> String {
    let places = match function.lean {
        0 if function.lost => {
            return " for any kind of value, since it has lost before".to_string()
        }
        0 => return String::new(),
        1 => "1 place".to_string(),
        n => format!("{n} places"),
    };
    format!(" for the kinds of values its runs met ({places}), and again for any kind once another comes")
}

/// What `cig cherry why` says of `name`, a line each.
fn why_lines(name: &str, why: &WhyCame) -> Vec<String> {
    use super::tiers::about;
    let weighed = match why {
        WhyCame::Nothing(why) => return vec![format!("nothing to weigh in {name}: {why}")],
        WhyCame::NoProfile { off } => {
            let mut lines = vec![
                format!("no profile is kept for {name} as it is now, so there is nothing to weigh yet."),
                format!(
                    "  what it lacks: a run on the VM in which one of its functions takes about {} steps of its own (or as many calls by builtins, where it counts none). Such a run keeps a profile, and when a later run agrees with it, cig-cherry is asked what pays. A run that goes on asks by itself.",
                    about(u64::from(KEPT) * QUANTUM)
                ),
            ];
            if *off {
                lines.push("  the `profile` setting is off, so its runs take no samples and keep none: cig config profile on turns it on.".to_string());
            }
            lines.push(format!(
                "  cig run --explain-tiers {name} says what one run of it does."
            ));
            return lines;
        }
        WhyCame::Weighed(weighed) => weighed,
    };
    let Weighed {
        compiler,
        functions,
        script,
        notes,
        now,
    } = weighed;
    let mut lines = vec![format!(
        "{name}: what {compiler} makes of the profile its runs kept. The numbers are machine instructions a run."
    )];
    for function in functions {
        let named = match (&function.name, function.index) {
            (Some(name), _) => name.clone(),
            (None, 0) => "the top level".to_string(),
            (None, _) => "a function with no name".to_string(),
        };
        let named = match function.line {
            Some(line) => format!("{named} (line {line})"),
            None => named,
        };
        let hot = match (function.bucket, function.counted) {
            (_, Some(Counted::Called(times))) => {
                format!(
                    "builtins called it at least {} times in one run",
                    about(times)
                )
            }
            (Some(bucket), _) => format!(
                "at least {} steps in one run",
                about((1u64 << bucket.min(40)) * QUANTUM)
            ),
            (None, Some(Counted::IntoCode(times))) => format!(
                "not warm in any run, but it called machine code at least {} times in one",
                about(times)
            ),
            (None, None) => "not warm in any run".to_string(),
        };
        let came = match &function.weighed {
            Verdict::Weighed {
                saves,
                carries,
                left_out,
            } => {
                let sum = match saves {
                    0 => "native code would save nothing".to_string(),
                    1.. => format!(
                        "native code would save about {} and cost {} to carry",
                        about(saves.unsigned_abs()),
                        about(*carries)
                    ),
                    _ => format!(
                        "native code would lose about {} and cost {} to carry",
                        about(saves.unsigned_abs()),
                        about(*carries)
                    ),
                };
                match left_out {
                    // Nobody has counted it, and it goes with what it calls.
                    None if *saves == 0 => {
                        "it calls what is hot, so it is compiled with that".to_string()
                    }
                    None => format!("{sum}: compiled{}", for_kinds(function)),
                    Some(why) => format!("{sum}: left out, {why}"),
                }
            }
            Verdict::NotPlanned(why) => {
                format!("not weighed, the plan gives it no native code: {why}")
            }
            Verdict::Unsaid => "the compiler said nothing of it".to_string(),
        };
        let came = match tried_said(function.tried, function.trying) {
            Some(tried) => format!("{came}; {tried}"),
            None => came,
        };
        lines.push(format!("  {named}: {hot}; {came}."));
    }
    lines.extend(notes.iter().map(|note| format!("  the compiler: {note}.")));
    if let Some((saves, carries, costs, pays)) = script {
        let sum = match saves {
            0.. => format!("would save about {}", about(saves.unsigned_abs())),
            _ => format!("would lose about {}", about(saves.unsigned_abs())),
        };
        lines.push(format!(
            "  the script: its native code {sum} and carry {}, against {} to compile it once: {}.",
            about(*carries),
            about(*costs),
            match pays {
                true => "that pays, so it is compiled",
                false => "that does not pay, so nothing is compiled",
            }
        ));
    }
    lines.push(format!("  now: {}", now_line(name, now)));
    lines
}

/// Where the script stands now, as the last line of `cig cherry why`
/// says it: the first of these that holds.
fn now_line(name: &str, now: &Now) -> String {
    let Now {
        kept,
        warm,
        by_itself,
        settled,
        hot,
        judged,
        timing,
    } = *now;
    match (judged, timing) {
        (_, Some(timing)) if kept => format!(
            "native code from this compiler is kept for it: {}",
            super::tiers::paced(&timing, name).text
        ),
        _ if kept => "native code from this compiler is kept for it, and its runs use it.".to_string(),
        _ if !warm => format!("warming is turned off (cig config warm on turns it on), so no run asks a compiler; cig cherry warm {name} compiles it by hand."),
        _ if !by_itself => format!("this cig-cherry is one that only PATH names, so no run starts it by itself; cig cherry warm {name} uses it."),
        (Some(0), _) => "a run has asked this compiler about this profile already, and nothing was kept; no run asks again until the profile or the compiler changes.".to_string(),
        (Some(tries), _) if tries >= crate::burn::profiles::MOST_TRIES => format!("a compiler was started for this profile three times and never finished, so no run starts it again; cig cherry warm {name} does it while you wait."),
        (Some(tries), _) => format!("a compiler was started for this profile {} and did not finish; a later run starts it again.", counted(u64::from(tries), "time")),
        (None, _) if !settled => "the profile has not settled, so no run has asked yet: a run asks when it agrees with the one before it.".to_string(),
        (None, _) if !hot => format!("no function is hot enough for a run to ask by itself about a script this long; cig cherry warm {name} compiles it whatever its volume."),
        (None, _) => "nothing is kept yet: the next run that agrees with this profile asks by itself.".to_string(),
    }
}

/// `n` of a thing, with its plural where there is not exactly one.
fn counted(n: u64, one: &str) -> String {
    match n {
        1 => format!("1 {one}"),
        _ => format!("{n} {one}s"),
    }
}

/// The line for an installed entry: `functions` is the functions with a
/// body or a typed entry.
fn warmed_line(script: &str, functions: usize, bytes: u64) -> String {
    format!(
        "warmed {script}: {}, {} of native code",
        counted(functions as u64, "function"),
        counted(bytes, "byte")
    )
}

/// The line for a `warm` that moved the trust to another compiler and
/// left `others` other scripts' entries unused; `None` where it left
/// none.
fn moved_note(others: u64) -> Option<String> {
    let of = match others {
        0 => return None,
        1 => "1 other script is".to_string(),
        n => format!("{n} other scripts is"),
    };
    Some(format!(
        "note: cig-cherry has changed, so the native code of {of} not used until each is warmed again"
    ))
}

/// Say [`moved_note`]'s line on standard error, where there is one.
fn say_moved(others: u64) {
    if let Some(note) = moved_note(others) {
        eprintln!("{note}");
    }
}

/// What the compiler wrote on standard error, as it wrote it.
fn say_report(report: &str) {
    let report = report.trim_end();
    if !report.is_empty() {
        eprintln!("{report}");
    }
}

/// The script's runs were slower with its native code.
const SLOWER: crate::pace::Stage = crate::pace::Stage::Decided(crate::pace::Verdict::Slower);

fn warm(ctx: &Ctx, file: &Path, verbose: bool, profile: Asked<'_>, by: Option<&str>) -> i32 {
    let name = file.to_string_lossy().to_string();
    match crate::cherry::warm(file, profile, by) {
        Ok(Warmed::Installed {
            functions,
            bytes,
            report,
            loops_alone,
            others,
            from,
            timing,
            ..
        }) => {
            say_moved(others);
            if verbose {
                // Which profile the compiler had, before what it said.
                if let Some(line) = from.line(&name) {
                    eprintln!("{line}");
                }
                // Why the typed entries were not kept, before the report
                // of what was.
                if let Some(why) = loops_alone {
                    eprintln!("{why}");
                }
                say_report(&report);
            }
            outln!("{}", warmed_line(&name, functions, bytes));
            // The same code as one its runs were timed with: what they
            // came to stands, and where it is against the code, whoever
            // warmed the script would wait for nothing.
            if let Some(timing) = timing.filter(|timing| timing.stage == SLOWER) {
                outln!(
                    "  its runs were timed with this code before: {}",
                    super::tiers::paced(&timing, &name).text
                );
            }
            exit::OK
        }
        Ok(Warmed::Nothing {
            why,
            report,
            loops_alone,
            others,
            from,
        }) => {
            say_moved(others);
            if verbose {
                if let Some(line) = from.line(&name) {
                    eprintln!("{line}");
                }
                // Why the typed entries were not kept, before the report,
                // as for an install: a fallback that ended with nothing is
                // still a fallback.
                if let Some(why) = loops_alone {
                    eprintln!("{why}");
                }
                say_report(&report);
            }
            outln!("nothing to warm in {name}: {why}");
            exit::OK
        }
        Err(stopped) => stopped_exit(ctx, &name, verbose, stopped),
    }
}

/// What a `warm` that stopped prints, and its exit status. One that had
/// moved the trust first says the note about the other scripts before
/// what stopped it, as a `warm` that did not fail says it.
fn stopped_exit(ctx: &Ctx, name: &str, verbose: bool, stopped: Stopped) -> i32 {
    match stopped {
        Stopped::Moved { others, stopped } => {
            say_moved(others);
            stopped_exit(ctx, name, verbose, *stopped)
        }
        Stopped::Usage(diagnostic) => {
            run::report(ctx, &diagnostic, None, None);
            exit::USAGE
        }
        // As `cig run` says it: a script that does not parse, by its one
        // error with the line it quotes; one that does not check, by the
        // check's errors together.
        Stopped::Unchecked {
            source,
            errors,
            parsed,
        } => {
            match (parsed, ctx.json) {
                (true, false) => run::report_all(ctx, &errors, name, &source),
                (true, true) => errors
                    .iter()
                    .for_each(|e| run::report(ctx, e, Some(name), None)),
                (false, _) => errors
                    .iter()
                    .for_each(|e| run::report(ctx, e, Some(name), Some(&source))),
            }
            exit::SYNTAX_ERROR
        }
        Stopped::Missing(lines) => {
            eprintln!("{lines}");
            crate::installer::MISSING
        }
        Stopped::Failed(diagnostic, said) => {
            if verbose {
                say_report(&said);
            }
            run::report(ctx, &diagnostic, None, None);
            exit::SCRIPT_ERROR
        }
        Stopped::Tin(line) => {
            eprintln!("{line}");
            exit::SCRIPT_ERROR
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_warmed_line_counts_what_was_installed() {
        assert_eq!(
            warmed_line("s.cig", 3, 412),
            "warmed s.cig: 3 functions, 412 bytes of native code"
        );
        assert_eq!(
            warmed_line("dir/one.cig", 1, 96),
            "warmed dir/one.cig: 1 function, 96 bytes of native code"
        );
    }

    #[test]
    fn the_line_says_which_profile_the_compiler_was_handed() {
        use crate::cherry::{BuiltFrom, NoProfile};
        let kept = BuiltFrom::Kept { bytes: 180 };
        assert_eq!(
            kept.line("s.cig").as_deref(),
            Some("the compiler was handed the kept profile of s.cig (180 bytes)")
        );
        assert_eq!(
            BuiltFrom::File(PathBuf::from("runs/s.cigprof"))
                .line("s.cig")
                .as_deref(),
            Some("the compiler was handed the profile runs/s.cigprof")
        );
        assert_eq!(
            BuiltFrom::None(NoProfile::Refused).line("s.cig").as_deref(),
            Some("the compiler was handed no profile: --no-profile")
        );
        assert_eq!(
            BuiltFrom::None(NoProfile::Off).line("s.cig").as_deref(),
            Some("the compiler was handed no profile: profile is off (cig config profile on reads the kept one)")
        );
        // Where none is kept and nothing was said, `warm` says what it
        // said before there was a kept profile: nothing.
        assert_eq!(BuiltFrom::None(NoProfile::NotKept).line("s.cig"), None);
        assert_eq!(BuiltFrom::None(NoProfile::NotReached).line("s.cig"), None);
    }

    fn weighed(weighed: Verdict) -> WeighedFunction {
        WeighedFunction {
            index: 1,
            name: Some("sum".to_string()),
            line: Some(1),
            bucket: Some(7),
            counted: None,
            weighed,
            tried: cig_native::profile::Tried::Never,
            trying: false,
            lean: 0,
            lost: false,
        }
    }

    fn now() -> Now {
        Now {
            kept: false,
            warm: true,
            by_itself: true,
            settled: true,
            hot: true,
            judged: None,
            timing: None,
        }
    }

    #[test]
    fn why_says_a_function_a_line_then_the_scripts_sum_and_where_it_stands() {
        let top = WeighedFunction {
            index: 0,
            name: None,
            line: Some(1),
            bucket: None,
            counted: None,
            weighed: Verdict::Weighed {
                saves: -1200,
                carries: 0,
                left_out: Some("by the profile it would lose".to_string()),
            },
            tried: cig_native::profile::Tried::Never,
            trying: false,
            lean: 0,
            lost: false,
        };
        let lambda = WeighedFunction {
            index: 2,
            name: None,
            line: None,
            bucket: Some(5),
            counted: None,
            weighed: Verdict::NotPlanned("it has no loop".to_string()),
            tried: cig_native::profile::Tried::Never,
            trying: false,
            lean: 0,
            lost: false,
        };
        let came = WhyCame::Weighed(Weighed {
            compiler: "cig-cherry 0.6.0".to_string(),
            functions: vec![
                top,
                weighed(Verdict::Weighed {
                    saves: 12_300_000,
                    carries: 8_620,
                    left_out: None,
                }),
                lambda,
            ],
            script: Some((12_300_000, 179_508, 24_976_088, true)),
            notes: Vec::new(),
            now: now(),
        });
        assert_eq!(
            why_lines("s.cig", &came),
            [
                "s.cig: what cig-cherry 0.6.0 makes of the profile its runs kept. The numbers are machine instructions a run.",
                "  the top level (line 1): not warm in any run; native code would lose about 1,200 and cost 0 to carry: left out, by the profile it would lose.",
                "  sum (line 1): at least 260,000 steps in one run; native code would save about 12 million and cost 8,600 to carry: compiled.",
                "  a function with no name: at least 65,000 steps in one run; not weighed, the plan gives it no native code: it has no loop.",
                "  the script: its native code would save about 12 million and carry 180,000, against 25 million to compile it once: that pays, so it is compiled.",
                "  now: nothing is kept yet: the next run that agrees with this profile asks by itself.",
            ]
        );
        // What the runs counted where steps say nothing: builtins' calls of a function that
        // counts none, and calls into machine code. A function that has samples says those.
        let hot = |bucket: Option<u8>, counted: Counted| {
            let function = WeighedFunction {
                bucket,
                counted: Some(counted),
                ..weighed(Verdict::Unsaid)
            };
            let came = WhyCame::Weighed(Weighed {
                compiler: "cig-cherry 0.6.0".to_string(),
                functions: vec![function],
                script: None,
                notes: Vec::new(),
                now: now(),
            });
            why_lines("s.cig", &came).swap_remove(1)
        };
        let said = |of: &str| format!("  sum (line 1): {of}; the compiler said nothing of it.");
        assert_eq!(
            hot(Some(3), Counted::Called(1 << 17)),
            said("builtins called it at least 130,000 times in one run")
        );
        assert_eq!(
            hot(None, Counted::IntoCode(1 << 14)),
            said("not warm in any run, but it called machine code at least 16,000 times in one")
        );
        assert_eq!(
            hot(Some(7), Counted::IntoCode(1 << 14)),
            said("at least 260,000 steps in one run")
        );
        // One that is compiled for what its runs met, and one that was and lost.
        let compiled_for = |lean: u32, lost: bool| {
            let function = WeighedFunction {
                lean,
                lost,
                ..weighed(Verdict::Weighed {
                    saves: 12_300_000,
                    carries: 8_620,
                    left_out: None,
                })
            };
            let came = WhyCame::Weighed(Weighed {
                compiler: "cig-cherry 0.6.0".to_string(),
                functions: vec![function],
                script: None,
                notes: Vec::new(),
                now: now(),
            });
            let line = why_lines("s.cig", &came).swap_remove(1);
            let (_, after) = line.split_once(" to carry: ").expect("what it costs");
            after.to_string()
        };
        assert_eq!(compiled_for(0, false), "compiled.");
        assert_eq!(
            compiled_for(1, false),
            "compiled for the kinds of values its runs met (1 place), and again for any kind once another comes."
        );
        assert_eq!(
            compiled_for(7, false),
            "compiled for the kinds of values its runs met (7 places), and again for any kind once another comes."
        );
        assert_eq!(
            compiled_for(0, true),
            "compiled for any kind of value, since it has lost before."
        );
        // One that is compiled though nobody knows what it saves.
        let along = weighed(Verdict::Weighed {
            saves: 0,
            carries: 900,
            left_out: None,
        });
        let came = WhyCame::Weighed(Weighed {
            compiler: "cig-cherry 0.6.0".to_string(),
            functions: vec![WeighedFunction {
                bucket: None,
                ..along
            }],
            script: None,
            notes: Vec::new(),
            now: now(),
        });
        assert_eq!(
            why_lines("s.cig", &came)[1],
            "  sum (line 1): not warm in any run; it calls what is hot, so it is compiled with that."
        );
        // The sum that does not pay, a function that saves nothing, one
        // the compiler said nothing of, and what it said in place of a
        // weighing.
        let came = WhyCame::Weighed(Weighed {
            compiler: "cig-cherry 0.6.0".to_string(),
            functions: vec![
                weighed(Verdict::Weighed {
                    saves: 0,
                    carries: 0,
                    left_out: Some(
                        "the profile has no sample in what would be machine code".to_string(),
                    ),
                }),
                weighed(Verdict::Unsaid),
            ],
            script: Some((-40, 170_888, 6_300_000, false)),
            notes: vec!["the plan names nothing to compile: nothing is weighed".to_string()],
            now: now(),
        });
        let said = why_lines("s.cig", &came);
        assert_eq!(said[1], "  sum (line 1): at least 260,000 steps in one run; native code would save nothing: left out, the profile has no sample in what would be machine code.");
        assert_eq!(
            said[2],
            "  sum (line 1): at least 260,000 steps in one run; the compiler said nothing of it."
        );
        assert_eq!(
            said[3],
            "  the compiler: the plan names nothing to compile: nothing is weighed."
        );
        assert_eq!(said[4], "  the script: its native code would lose about 40 and carry 170,000, against 6.3 million to compile it once: that does not pay, so nothing is compiled.");
        // No sum where the compiler gave none.
        let came = WhyCame::Weighed(Weighed {
            compiler: "cig-cherry 0.6.0".to_string(),
            functions: Vec::new(),
            script: None,
            notes: Vec::new(),
            now: now(),
        });
        assert_eq!(why_lines("s.cig", &came).len(), 2);
    }

    #[test]
    fn why_says_what_a_script_with_no_profile_lacks_and_a_sentence_where_nothing_is_weighed() {
        assert_eq!(
            why_lines("s.cig", &WhyCame::NoProfile { off: false }),
            [
                "no profile is kept for s.cig as it is now, so there is nothing to weigh yet.",
                "  what it lacks: a run on the VM in which one of its functions takes about 65,000 steps of its own (or as many calls by builtins, where it counts none). Such a run keeps a profile, and when a later run agrees with it, cig-cherry is asked what pays. A run that goes on asks by itself.",
                "  cig run --explain-tiers s.cig says what one run of it does.",
            ]
        );
        let off = why_lines("s.cig", &WhyCame::NoProfile { off: true });
        assert_eq!(off.len(), 4);
        assert_eq!(off[2], "  the `profile` setting is off, so its runs take no samples and keep none: cig config profile on turns it on.");
        assert_eq!(
            why_lines(
                "p",
                &WhyCame::Nothing("it is a compiled program".to_string())
            ),
            ["nothing to weigh in p: it is a compiled program"]
        );
    }

    #[test]
    fn where_a_script_stands_now_is_the_first_thing_that_holds() {
        let line = |now: Now| now_line("s.cig", &now);
        let all = Now {
            kept: true,
            warm: false,
            by_itself: false,
            settled: false,
            hot: false,
            judged: Some(0),
            timing: None,
        };
        assert_eq!(
            line(all),
            "native code from this compiler is kept for it, and its runs use it."
        );
        let all = Now { kept: false, ..all };
        assert_eq!(line(all), "warming is turned off (cig config warm on turns it on), so no run asks a compiler; cig cherry warm s.cig compiles it by hand.");
        let all = Now { warm: true, ..all };
        assert_eq!(line(all), "this cig-cherry is one that only PATH names, so no run starts it by itself; cig cherry warm s.cig uses it.");
        let all = Now {
            by_itself: true,
            ..all
        };
        assert_eq!(line(all), "a run has asked this compiler about this profile already, and nothing was kept; no run asks again until the profile or the compiler changes.");
        assert_eq!(line(Now { judged: Some(3), ..all }), "a compiler was started for this profile three times and never finished, so no run starts it again; cig cherry warm s.cig does it while you wait.");
        assert_eq!(line(Now { judged: Some(1), ..all }), "a compiler was started for this profile 1 time and did not finish; a later run starts it again.");
        assert_eq!(line(Now { judged: Some(2), ..all }), "a compiler was started for this profile 2 times and did not finish; a later run starts it again.");
        let all = Now {
            judged: None,
            ..all
        };
        assert_eq!(line(all), "the profile has not settled, so no run has asked yet: a run asks when it agrees with the one before it.");
        let all = Now {
            settled: true,
            ..all
        };
        assert_eq!(line(all), "no function is hot enough for a run to ask by itself about a script this long; cig cherry warm s.cig compiles it whatever its volume.");
        assert_eq!(
            line(Now { hot: true, ..all }),
            "nothing is kept yet: the next run that agrees with this profile asks by itself."
        );
    }

    #[test]
    fn the_note_counts_the_other_scripts_and_says_nothing_of_none() {
        assert_eq!(moved_note(0), None);
        assert_eq!(
            moved_note(1).as_deref(),
            Some("note: cig-cherry has changed, so the native code of 1 other script is not used until each is warmed again")
        );
        assert_eq!(
            moved_note(3).as_deref(),
            Some("note: cig-cherry has changed, so the native code of 3 other scripts is not used until each is warmed again")
        );
    }
}
