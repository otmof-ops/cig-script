// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! `cig cherry`: native code for a script's typed entries and planned
//! loops, kept in the tin. `warm` is the one command a person types:
//! [`crate::cherry::warm`] does the work and prints nothing, and what a
//! user reads and what `cig` exits with is decided here.
//!
//! `cig cherry __warm <script>` is the other, hidden: what a run starts
//! by itself once the profile it keeps has settled
//! ([`run::internal_warm`]). It prints nothing and always exits with 0.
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
use crate::cherry::{Asked, Stopped, Warmed};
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
    },
    /// Ask cig-cherry what of a script pays to compile, from the profile its runs kept, and keep the answer as `warm` would (what a run starts in the background once that profile has settled; decision 0009). Prints nothing; a failure is one line in `cig doctor`.
    #[command(hide = true, name = "__warm")]
    InternalWarm {
        /// The script to warm.
        file: PathBuf,
        /// Nobody waits for this process (what a run says that leaves it behind and ends): it takes the lowest priority there is first. Without this it keeps its priority, as a command somebody typed or waits for does.
        #[arg(long)]
        background: bool,
    },
}

pub fn cherry_cmd(ctx: &Ctx, command: CherryCommand) -> i32 {
    match command {
        CherryCommand::Warm {
            file,
            verbose,
            profile,
            no_profile,
        } => {
            let asked = match (&profile, no_profile) {
                (Some(file), _) => Asked::File(file),
                (None, true) => Asked::None,
                (None, false) => Asked::Kept,
            };
            warm(ctx, &file, verbose, asked)
        }
        CherryCommand::InternalWarm { file, background } => run::internal_warm(&file, background),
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

fn warm(ctx: &Ctx, file: &Path, verbose: bool, profile: Asked<'_>) -> i32 {
    let name = file.to_string_lossy().to_string();
    match crate::cherry::warm(file, profile) {
        Ok(Warmed::Installed {
            functions,
            bytes,
            report,
            loops_alone,
            others,
            from,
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
