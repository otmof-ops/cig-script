// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! A plain `cig run` line, read by hand (#306), and the line that a run
//! asks a compiler with (#388).
//!
//! clap makes every command of cig, with its flags and their help, before
//! it looks at the line: a fifth of what a one-line script's whole run
//! executed. The line nearly every start has names a script and a flag or
//! two, and [`plain_run`] reads that one.
//!
//! It takes a line only where it reads it exactly as the declarations do
//! ([`Cli`], [`RunArgs`]), and leaves every other to them, with their
//! messages: a flag given twice, a value that is not one, two flags that
//! exclude each other, a word it does not know. So nothing about cig's
//! command line is said here. A field added to either struct does not
//! compile until this file names it, and
//! `a_line_read_by_hand_is_what_the_declarations_read` holds the two
//! readers to one answer.

use super::cherry::CherryCommand;
use super::run::EngineArg;
use super::{Cli, Command, RunArgs};
use std::ffi::OsString;
use std::path::PathBuf;

/// The run that `line` asks for (the program's own name first, as a
/// process gets it), or `None` where the declarations are to read it.
pub(super) fn plain_run(line: &[OsString]) -> Option<Cli> {
    let mut words = line.get(1..)?.iter();
    if words.next()? != "run" {
        return None;
    }
    let mut cli = Cli {
        json: false,
        no_color: false,
        no_doctor: false,
        plain: false,
        seal_key_fd: None,
        command: Command::Repl,
    };
    let mut file = None;
    let mut run = RunArgs {
        file: PathBuf::new(),
        dry_run: false,
        no_rollback: false,
        no_check: false,
        max_steps: None,
        trial: false,
        no_trial: false,
        pin: false,
        engine: None,
        timings: None,
        stats: None,
        explain_tiers: false,
        args: Vec::new(),
        feedback: None,
    };
    while let Some(word) = words.next() {
        // A word that is no text is a path, or an error the declarations
        // word.
        let word = word.to_str()?;
        let flag = match word {
            "--" => {
                let own = words.map(|word| word.to_str().map(str::to_string));
                run.args = own.collect::<Option<Vec<String>>>()?;
                break;
            }
            "--json" => &mut cli.json,
            "--no-color" => &mut cli.no_color,
            "--no-doctor" => &mut cli.no_doctor,
            "--plain" => &mut cli.plain,
            "--dry-run" => &mut run.dry_run,
            "--no-rollback" => &mut run.no_rollback,
            "--no-check" => &mut run.no_check,
            "--trial" => &mut run.trial,
            "--no-trial" => &mut run.no_trial,
            "--pin" => &mut run.pin,
            _ => {
                if let Some(engine) = value_of("--engine", word, &mut words) {
                    given_once(&mut run.engine, engine_named(engine?)?)?;
                } else if let Some(steps) = value_of("--max-steps", word, &mut words) {
                    given_once(&mut run.max_steps, steps?.parse().ok()?)?;
                } else if word.is_empty() || word.starts_with('-') {
                    return None;
                } else {
                    given_once(&mut file, PathBuf::from(word))?;
                }
                continue;
            }
        };
        if std::mem::replace(flag, true) {
            return None;
        }
    }
    if run.trial && run.no_trial {
        return None;
    }
    run.file = file?;
    cli.command = Command::Run(run);
    Some(cli)
}

/// The question that `line` puts for a run, as a run writes it
/// ([`super::run::warm_command`]), or `None` where the declarations are to
/// read it. The run waits for what comes of it, and clap's part was a fifth
/// of all that is done before the compiler is started.
pub(super) fn a_question(line: &[OsString]) -> Option<Cli> {
    let mut words = line.get(1..)?.iter();
    if words.next()? != "cherry" || words.next()? != "__warm" {
        return None;
    }
    let (mut background, mut again) = (false, false);
    let (mut running, mut tries) = (None, None);
    loop {
        let mut value = || words.next()?.to_str();
        let flag = match value()? {
            "--" => break,
            "--background" => &mut background,
            "--again" => &mut again,
            "--running" => {
                let each = value()?.split(',').map(|one| one.parse().ok());
                given_once(&mut running, each.collect::<Option<Vec<u32>>>()?)?;
                continue;
            }
            "--try" => {
                given_once(&mut tries, value()?.parse().ok()?)?;
                continue;
            }
            _ => return None,
        };
        if std::mem::replace(flag, true) {
            return None;
        }
    }
    let file = words.next().filter(|file| !file.is_empty())?;
    if words.next().is_some() {
        return None;
    }
    Some(Cli {
        json: false,
        no_color: false,
        no_doctor: false,
        plain: false,
        seal_key_fd: None,
        command: Command::Cherry {
            command: CherryCommand::InternalWarm {
                file: PathBuf::from(file),
                background,
                running: running.unwrap_or_default(),
                again,
                tries,
            },
        },
    })
}

/// The value `flag` is given at `word`, as `flag value` or `flag=value`:
/// `None` where `word` is not that flag, and `Some(None)` where it is and
/// no text follows.
fn value_of<'a>(
    flag: &str,
    word: &'a str,
    words: &mut std::slice::Iter<'a, OsString>,
) -> Option<Option<&'a str>> {
    match word.strip_prefix(flag)? {
        "" => Some(words.next().and_then(|value| value.to_str())),
        rest => rest.strip_prefix('=').map(Some),
    }
}

/// `value` put in `place`, which has none yet: `None` for a second one.
fn given_once<T>(place: &mut Option<T>, value: T) -> Option<()> {
    match place.replace(value) {
        None => Some(()),
        Some(_) => None,
    }
}

/// The engine of exactly this name.
fn engine_named(name: &str) -> Option<EngineArg> {
    let all = [EngineArg::Auto, EngineArg::Vm, EngineArg::Tree];
    all.into_iter().find(|engine| engine.as_str() == name)
}

#[cfg(test)]
mod tests {
    use super::super::{Cli, Command, RunArgs};
    use super::{a_question, plain_run, CherryCommand};
    use clap::Parser as _;
    use std::ffi::OsString;

    fn line(words: &[&str]) -> Vec<OsString> {
        let own = std::iter::once("cig").chain(words.iter().copied());
        own.map(OsString::from).collect()
    }

    /// Everything a read line says, each field by its name: one added to
    /// either struct does not compile until it is said here.
    fn said(cli: Cli) -> String {
        let Cli {
            json,
            no_color,
            no_doctor,
            plain,
            seal_key_fd,
            command,
        } = cli;
        let Command::Run(RunArgs {
            file,
            dry_run,
            no_rollback,
            no_check,
            max_steps,
            trial,
            no_trial,
            pin,
            engine,
            timings,
            stats,
            explain_tiers,
            args,
            feedback,
        }) = command
        else {
            panic!("a line of `cig run` is another command's");
        };
        format!(
            "{json} {no_color} {no_doctor} {plain} {seal_key_fd:?} | {file:?} {dry_run} \
             {no_rollback} {no_check} {max_steps:?} {trial} {no_trial} {pin} {engine:?} \
             {timings:?} {stats:?} {explain_tiers} {args:?} {}",
            feedback.is_some()
        )
    }

    /// Reads `words` both ways, and says whether the line was read by hand.
    fn held(words: &[&str]) -> bool {
        let Some(by_hand) = plain_run(&line(words)) else {
            return false;
        };
        match Cli::try_parse_from(line(words)) {
            Ok(declared) => assert_eq!(said(by_hand), said(declared), "cig {words:?}"),
            Err(refused) => panic!("cig {words:?} is refused, and was read by hand: {refused}"),
        }
        true
    }

    /// What a line is made of here: every flag of `cig run` and every
    /// global one, values that are ones and values that are not, a script,
    /// words that only look like something.
    const WORDS: [&str; 44] = [
        "--json",
        "--no-color",
        "--no-doctor",
        "--plain",
        "--dry-run",
        "--no-rollback",
        "--no-check",
        "--trial",
        "--no-trial",
        "--pin",
        "--engine",
        "--engine=vm",
        "--engine=tree",
        "--engine=",
        "--engine=VM",
        "--enginevm",
        "vm",
        "auto",
        "--max-steps",
        "--max-steps=12",
        "--max-steps=",
        "--max-steps=+1",
        "--max-steps=18446744073709551615",
        "--max-steps=18446744073709551616",
        "0",
        "007",
        "-1",
        "--timings",
        "--timings=9",
        "--stats",
        "--explain-tiers",
        "--seal-key-fd",
        "3",
        "s.cig",
        "a b.cig",
        "é.cig",
        "run",
        "",
        "-",
        "--",
        "-h",
        "--help",
        "--version",
        "--dry-run=true",
    ];

    #[test]
    fn a_line_read_by_hand_is_what_the_declarations_read() {
        // Every line of up to three words after `run`, each compared where
        // it is read by hand.
        let mut by_hand = 0;
        for a in WORDS {
            by_hand += usize::from(held(&["run", a]));
            for b in WORDS {
                by_hand += usize::from(held(&["run", a, b]));
                for c in WORDS {
                    by_hand += usize::from(held(&["run", a, b, c]));
                }
            }
        }
        // Longer ones, drawn with a script and mostly words that go
        // together.
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut draw = |below: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            usize::try_from(state >> 33).expect("31 bits") % below
        };
        for _ in 0..4_000 {
            let mut words: Vec<&str> = Vec::new();
            for _ in 0..3 + draw(6) {
                let among = if draw(8) == 0 { WORDS.len() } else { 13 };
                words.push(WORDS[draw(among)]);
                if words.last() == Some(&"--engine") {
                    words.push(["vm", "tree", "auto", "s.cig"][draw(4)]);
                }
            }
            words.insert(draw(words.len() + 1), "s.cig");
            if draw(3) == 0 {
                words.extend(["--", "x", "--dry-run", "--", ""]);
            }
            words.insert(0, "run");
            by_hand += usize::from(held(&words));
        }
        assert!(by_hand > 2_000, "only {by_hand} lines were read by hand");
    }

    #[test]
    fn the_lines_a_start_usually_has_are_read_by_hand() {
        for words in [
            &["run", "s.cig"][..],
            &["run", "s.cig", "--", "a", "b"],
            &["run", "--engine", "vm", "s.cig", "--", "--help"],
            &["run", "--engine=tree", "s.cig"],
            &["run", "s.cig", "--dry-run", "--json", "--plain"],
            &["run", "--no-check", "--no-rollback", "--no-color", "s.cig"],
            &["run", "--max-steps", "0", "--no-doctor", "s.cig"],
            &["run", "--max-steps=12", "--trial", "--pin", "s.cig"],
            &["run", "--no-trial", "/a path/s.cig", "--"],
        ] {
            assert!(held(words), "cig {words:?} was left to the declarations");
        }
    }

    /// Everything a read question says, each field by its name.
    fn asked(cli: Cli) -> String {
        let Cli {
            json,
            no_color,
            no_doctor,
            plain,
            seal_key_fd,
            command: Command::Cherry { command },
        } = cli
        else {
            panic!("a question is another command's");
        };
        let CherryCommand::InternalWarm {
            file,
            background,
            running,
            again,
            tries,
        } = command
        else {
            panic!("a question is another of cherry's commands");
        };
        format!(
            "{json} {no_color} {no_doctor} {plain} {seal_key_fd:?} | {file:?} {background} \
             {running:?} {again} {tries:?}"
        )
    }

    /// Reads a question both ways, and says whether it was read by hand.
    fn is_a_question(words: &[&str]) -> bool {
        let Some(by_hand) = a_question(&line(words)) else {
            return false;
        };
        match Cli::try_parse_from(line(words)) {
            Ok(declared) => assert_eq!(asked(by_hand), asked(declared), "cig {words:?}"),
            Err(refused) => panic!("cig {words:?} is refused, and was read by hand: {refused}"),
        }
        true
    }

    #[test]
    fn a_question_read_by_hand_is_what_the_declarations_read() {
        const PARTS: [&str; 24] = [
            "--background",
            "--running",
            "--running=1",
            "--again",
            "--try",
            "--try=1",
            "0",
            "0,3,12",
            "0,,3",
            "4294967295",
            "4294967296",
            "+7",
            "007",
            "-1",
            "s.cig",
            "a b.cig",
            "é.cig",
            "--verbose",
            "--json",
            "--help",
            "warm",
            "",
            "-",
            "--",
        ];
        let mut by_hand = 0;
        let mut holds = |words: &[&str]| {
            let all = [&["cherry", "__warm"][..], words].concat();
            by_hand += usize::from(is_a_question(&all));
        };
        // Every line of up to three words, with a script behind it and
        // without.
        for a in PARTS {
            holds(&[a]);
            holds(&[a, "--", "s.cig"]);
            for b in PARTS {
                holds(&[a, b]);
                holds(&[a, b, "--", "-s.cig"]);
                for c in PARTS {
                    holds(&[a, b, c]);
                    holds(&["--background", a, b, c, "--", "s.cig"]);
                }
            }
        }
        assert!(by_hand > 100, "only {by_hand} lines were read by hand");
        assert!(!is_a_question(&["cherry", "warm", "--", "s.cig"]));
        assert!(!is_a_question(&["run", "__warm", "--", "s.cig"]));
    }

    /// The lines are the ones a run writes, whatever it says: a flag that
    /// is new there is one to read here.
    #[test]
    fn a_runs_own_questions_are_read_by_hand() {
        for all in 0..16 {
            let is = |bit: u32| all & bit != 0;
            let running: &[u32] = if is(1) { &[0, 12] } else { &[] };
            let script = std::path::Path::new("-s.cig");
            let asks = super::super::run::warm_command;
            let asks = asks(script, is(2), running, is(4), is(8).then_some(3));
            let asks = asks.expect("this program has a name");
            let words = asks.get_args().map(|word| word.to_str().expect("text"));
            let words: Vec<&str> = words.collect();
            assert!(is_a_question(&words), "{words:?}");
        }
    }

    #[test]
    fn what_is_not_a_plain_run_is_the_declarations() {
        for words in [
            &[][..],
            &["run"],
            &["check", "s.cig"],
            &["--json", "run", "s.cig"],
            &["run", "s.cig", "t.cig"],
            &["run", "s.cig", "--dry-run", "--dry-run"],
            &["run", "s.cig", "--trial", "--no-trial"],
            &["run", "s.cig", "--explain-tiers"],
            &["run", "s.cig", "--timings=9"],
            &["run", "--help"],
        ] {
            assert!(!held(words), "cig {words:?} was read by hand");
        }
    }
}
