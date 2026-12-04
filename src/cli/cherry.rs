// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! `cig cherry`: native code for a script's planned loops, kept in the
//! tin. `warm` is the one command: [`crate::cherry::warm`] does the work
//! and prints nothing, and what a user reads and what `cig` exits with
//! is decided here.
//!
//! | what happened | standard output | standard error | exit |
//! |---|---|---|---|
//! | an entry is installed and loads | `warmed <script>: ...` | | 0 |
//! | nothing to compile, or not this cig's to warm | `nothing to warm in <script>: <why>` | | 0 |
//! | the script does not parse or check | | what `cig run` says | 2 |
//! | the script or its pin cannot be read | | what `cig run` says | 3 |
//! | there is no compiler | | two lines | 127 |
//! | a code of the `cherry` family | | the diagnostic | 1 |
//! | the tin or the disk | | one line | 1 |

use super::{exit, run, Ctx};
use crate::cherry::{Stopped, Warmed};
use std::path::{Path, PathBuf};

#[derive(clap::Subcommand)]
#[command(defer = true)]
pub enum CherryCommand {
    /// Compile a script's planned loops to native code once and keep them in the tin, where every later `cig run` of the script loads them. Runs no line of the script; needs the compiler, `cig-cherry`.
    Warm {
        /// The script to warm.
        file: PathBuf,
        /// Also print what the compiler reported (a line a function, then a total), on standard error.
        #[arg(long)]
        verbose: bool,
    },
}

pub fn cherry_cmd(ctx: &Ctx, command: CherryCommand) -> i32 {
    match command {
        CherryCommand::Warm { file, verbose } => warm(ctx, &file, verbose),
    }
}

/// `n` of a thing, with its plural where there is not exactly one.
fn counted(n: u64, one: &str) -> String {
    match n {
        1 => format!("1 {one}"),
        _ => format!("{n} {one}s"),
    }
}

/// The line for an installed entry.
fn warmed_line(script: &str, functions: usize, bytes: u64) -> String {
    format!(
        "warmed {script}: {}, {} of native code",
        counted(functions as u64, "function"),
        counted(bytes, "byte")
    )
}

/// What the compiler wrote on standard error, as it wrote it.
fn say_report(report: &str) {
    let report = report.trim_end();
    if !report.is_empty() {
        eprintln!("{report}");
    }
}

fn warm(ctx: &Ctx, file: &Path, verbose: bool) -> i32 {
    let name = file.to_string_lossy().to_string();
    match crate::cherry::warm(file) {
        Ok(Warmed::Installed {
            functions,
            bytes,
            report,
            ..
        }) => {
            if verbose {
                say_report(&report);
            }
            outln!("{}", warmed_line(&name, functions, bytes));
            exit::OK
        }
        Ok(Warmed::Nothing { why, report }) => {
            if verbose {
                say_report(&report);
            }
            outln!("nothing to warm in {name}: {why}");
            exit::OK
        }
        Err(Stopped::Usage(diagnostic)) => {
            run::report(ctx, &diagnostic, None, None);
            exit::USAGE
        }
        // As `cig run` says it: a script that does not parse, by its one
        // error with the line it quotes; one that does not check, by the
        // check's errors together.
        Err(Stopped::Unchecked {
            source,
            errors,
            parsed,
        }) => {
            match (parsed, ctx.json) {
                (true, false) => run::report_all(ctx, &errors, &name, &source),
                (true, true) => errors
                    .iter()
                    .for_each(|e| run::report(ctx, e, Some(&name), None)),
                (false, _) => errors
                    .iter()
                    .for_each(|e| run::report(ctx, e, Some(&name), Some(&source))),
            }
            exit::SYNTAX_ERROR
        }
        Err(Stopped::Missing(lines)) => {
            eprintln!("{lines}");
            crate::installer::MISSING
        }
        Err(Stopped::Failed(diagnostic, said)) => {
            if verbose {
                say_report(&said);
            }
            run::report(ctx, &diagnostic, None, None);
            exit::SCRIPT_ERROR
        }
        Err(Stopped::Tin(line)) => {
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
}
