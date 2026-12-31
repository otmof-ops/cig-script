// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! #254: `cig run` on the VM says and does what it says and does on the
//! tree-walker. Every script of the corpus runs three times: on the
//! tree-walker, on the VM with an empty tin (the run lowers the script and
//! keeps its module), and on the VM again (the run loads the module from
//! the tin). The three are compared, for a real run and for a dry run, in
//! everything a run leaves: its exit status, standard output and standard
//! error; the files in its folder; how its record says it went (status,
//! error and where, burns, whether it was rolled back); and its journal,
//! line for line. Each real run's record is read for the engine it names.
//!
//! Decision 0003: the same holds with a recording open. Every script runs
//! again through `cig __feedback`, which is `cig run --engine vm` with a
//! recording open from the run's first instruction and the record printed
//! after the script's own output: for the whole run, and for three steps.
//! What is above the record is compared as any run is, with the
//! tree-walker's run and with the VM's own with no recording open; the
//! record is read for the recording that was made, because a recording
//! that never opened would leave the same output.
//!
//! The corpus is the scripts written to fail and to resolve names
//! (`tests/walker`), the step-budget scripts (`tests/steps`), the language
//! tour (`tests/scripts`), the examples, the compute programs that finish
//! quickly in a debug build, and the burn programs (`tests/lower/burns.rs`:
//! every way into, through and out of a burn), which are what give the
//! journals something to hold.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use wait_timeout::ChildExt;

mod corpus_run;
use corpus_run::{
    corpus, files_in, first_difference, first_difference_of, normal, recorded, root, start, Tin,
};

/// What `cig run [--dry-run] --engine <engine> <script>` did in a fresh
/// folder, with `tin` as its state: its exit status, stdout and stderr,
/// the files it left, and what its record and journal say. No recording is
/// open in it, whatever the caller's own environment holds.
fn run(script: &Path, budget: &str, engine: &str, dry: bool, tin: &Tin) -> String {
    let mut args = vec!["run", "--engine", engine];
    if dry {
        args.push("--dry-run");
    }
    let ran = start(script, budget, &args, &[], tin);
    ran.text(&ran.stdout)
}

/// What `cig __feedback --steps <steps> [--dry-run] <script>` did: the run
/// as [`run`] gives one, without the record the command printed after the
/// script's own output, and that record's lines. The command is
/// `cig run --engine vm` with a recording open from the run's first
/// instruction for `steps` steps; `0` is the whole run.
fn run_recorded(
    script: &Path,
    budget: &str,
    steps: &str,
    dry: bool,
    tin: &Tin,
) -> (String, Vec<String>) {
    let mut args = vec!["__feedback", "--steps", steps];
    if dry {
        args.push("--dry-run");
    }
    let ran = start(script, budget, &args, &[], tin);
    let (own, record) = cut_record(&ran.stdout);
    (ran.text(own), record)
}

/// What `cig __feedback` prints in place of a record when the run was on
/// the tree-walker, which records nothing.
const NOT_ON_THE_VM: &str = "feedback: the run was not on the VM";

/// What `cig __feedback` printed, parted in two: what the script printed,
/// and the lines of the record after it. The record starts at the last
/// line the command heads one with and is the rest of the output; with no
/// such line all of it is the script's. The text is what `print` in
/// `src/vm/feedback.rs` writes, which is not a public format: this file,
/// `tests/differential.rs` and `tests/feedback.rs` read it, and a change to
/// it is a change to all three.
fn cut_record(stdout: &str) -> (&str, Vec<String>) {
    let at = ["feedback: recordings=", NOT_ON_THE_VM]
        .iter()
        .filter_map(|head| stdout.rfind(head))
        .max();
    match at {
        Some(at) => (
            &stdout[..at],
            stdout[at..].lines().map(str::to_string).collect(),
        ),
        None => (stdout, Vec::new()),
    }
}

/// A record's line for a function: `fn<index> <label> started|reached`.
fn is_function_line(line: &str) -> bool {
    line.strip_prefix("fn")
        .and_then(|rest| rest.split_once(' '))
        .is_some_and(|(index, rest)| {
            index.parse::<usize>().is_ok()
                && (rest.ends_with(" started") || rest.ends_with(" reached"))
        })
}

/// A record's line for a site: two spaces, the pc, and what the site saw.
fn is_site_line(line: &str) -> bool {
    line.strip_prefix("  ")
        .and_then(|rest| rest.split_once(' '))
        .is_some_and(|(pc, saw)| pc.parse::<usize>().is_ok() && !saw.is_empty())
}

/// The two scripts of the corpus the lowering declines: each reads a name
/// before its declaration has run, so `--engine vm` runs it on the
/// tree-walker with the reason recorded, and no recording can be made.
const DECLINED: [&str; 2] = [
    "tests/walker/err-name-before-chain.cig",
    "tests/walker/resolve-shadow.cig",
];

/// The scripts of the corpus that start no run: they do not parse or do
/// not check, so no engine runs them and the tin holds no record of them.
const NEVER_RUN: [&str; 2] = [
    "tests/walker/err-check-names.cig",
    "tests/walker/err-closure-late-name.cig",
];

/// What a script of the corpus is to a recording.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    /// The VM runs it: a recording is made.
    Vm,
    /// The lowering declines it: the tree-walker runs it, nothing is recorded.
    Declined,
    /// No run starts.
    NeverRuns,
}

fn kind_of(name: &str) -> Kind {
    if DECLINED.contains(&name) {
        Kind::Declined
    } else if NEVER_RUN.contains(&name) {
        Kind::NeverRuns
    } else {
        Kind::Vm
    }
}

/// How many sites `record` holds, the record `cig __feedback --steps
/// <steps>` printed for a script of `kind`; or why it is not the record
/// such a script leaves. For a script the VM runs that is: one recording
/// was made, for the steps asked, and it was started on the top level; and
/// every line under the first is a function's or a site's.
fn sites_recorded(kind: Kind, steps: &str, record: &[String]) -> Result<usize, String> {
    match kind {
        Kind::NeverRuns if record.is_empty() => Ok(0),
        Kind::NeverRuns => Err(format!("no run starts, yet a record: {record:?}")),
        Kind::Declined if record == [NOT_ON_THE_VM] => Ok(0),
        Kind::Declined => Err(format!(
            "the tree-walker runs it, yet the command printed {record:?}"
        )),
        Kind::Vm => {
            let steps = if steps == "0" { "all" } else { steps };
            let head = format!("feedback: recordings=1 steps={steps}");
            if record.first() != Some(&head) {
                return Err(format!(
                    "no recording was made: the record starts with {:?}, not {head:?}",
                    record.first()
                ));
            }
            if record.get(1).map(String::as_str) != Some("fn0 - started") {
                return Err(format!(
                    "no recording was started on the top level: {:?} follows {head:?}",
                    record.get(1)
                ));
            }
            let mut sites = 0;
            for line in &record[1..] {
                if is_site_line(line) {
                    sites += 1;
                } else if !is_function_line(line) {
                    return Err(format!("{line:?} is not a line of a record"));
                }
            }
            Ok(sites)
        }
    }
}

#[test]
fn a_run_on_the_vm_matches_the_tree_walker_cold_and_warm() {
    let mut differ = Vec::new();
    let mut on_tree = Vec::new();
    let mut not_cached = Vec::new();
    // How much of the corpus the comparison of records and journals is
    // about: scripts that ran at all, and scripts that burned.
    let (mut recorded_runs, mut journaled) = (0, 0);
    let (corpus, _written) = corpus();
    for (script, name, budget) in corpus {
        let tree = run(&script, budget, "tree", false, &Tin::new());
        let tin = Tin::new();
        let cold = run(&script, budget, "vm", false, &tin);
        let warm = run(&script, budget, "vm", false, &tin);
        if tree != cold {
            differ.push(format!(
                "{name} (lowered), {}",
                first_difference(&tree, &cold)
            ));
        }
        if tree != warm {
            differ.push(format!(
                "{name} (from the tin), {}",
                first_difference(&tree, &warm)
            ));
        }
        recorded_runs += usize::from(tree.contains("\nrecord status: "));
        journaled += usize::from(tree.contains("\njournal: {\"seq\":"));
        // What the two runs' records say ran them. A script that does not
        // parse or check has no run, so no record.
        let engines = tin.engines();
        match engines.as_slice() {
            [] => {}
            [first, second] => {
                if first["engine"] != "vm" {
                    on_tree.push((
                        name.clone(),
                        first["why"].as_str().unwrap_or("").to_string(),
                    ));
                } else if first["module"] != "lowered" || second["module"] != "cached" {
                    not_cached.push(format!("{name}: {first} then {second}"));
                }
            }
            other => panic!("{name}: two runs, {} records", other.len()),
        }
    }
    assert!(
        differ.is_empty(),
        "the VM and the tree-walker differ on:\n{}",
        differ.join("\n")
    );
    println!("{recorded_runs} scripts left a record, {journaled} of them a journal with burns");
    assert!(
        recorded_runs >= 70 && journaled >= 40,
        "the records and journals compared are too few to mean much: {recorded_runs} records, {journaled} journals"
    );
    assert!(
        not_cached.is_empty(),
        "a first run should lower and keep, a second load from the tin:\n{}",
        not_cached.join("\n")
    );
    // Two scripts of the corpus read a name before its declaration has
    // run: one calls a function before the chain it names is declared, one
    // before a name it reads is declared again further in. The interpreter
    // looks such a name up as the script runs; the lowering declines the
    // script, and it runs on the tree-walker with the reason recorded.
    // Any other script here is one the lowering takes: a new name in this
    // list is a lowering that lost ground.
    let names: Vec<&str> = on_tree.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        names, DECLINED,
        "asked for the VM, ran on the tree-walker: {on_tree:#?}"
    );
    for (name, why) in &on_tree {
        assert!(
            why.contains("is looked up as the script runs"),
            "{name}: {why}"
        );
    }
}

/// What goes wrong in a function that a value is piped into is marked where that stands: a pipe may
/// have many, and one of them failed. Where the right side is worked out first, it's the whole pipe.
#[test]
fn what_a_value_is_piped_into_fails_at_its_own_place() {
    let folder = tempfile::tempdir().expect("a folder");
    for (fails, at) in [
        ("5 >> len", "1:6"),
        ("\"x\" >> int >> str", "1:8"),
        ("\"5\" >> int >> len >> str", "1:15"),
        ("\"x\" >> math.floor", "1:8"),
        ("5 >> text.wrap(\"a\")", "1:6"),
        ("5 >> [1].join()", "1:6"),
        ("5 >> 6", "1:1"),
        ("5 >> {f: len}.f", "1:1"),
        ("5 >>\n  len", "2:3"),
        ("5 >> pack(x) => x + \"a\"", "1:17"),
    ] {
        let script = folder.path().join("piped.cig");
        fs::write(&script, format!("{fails}\n")).expect("a script");
        for engine in ["tree", "vm"] {
            let tin = Tin::new();
            let said = run(&script, "5000", engine, false, &tin);
            let place = format!("--> piped.cig:{at}\n");
            assert!(said.contains(&place), "{engine}: {fails}\n{said}");
        }
    }
}

#[test]
fn a_dry_run_on_the_vm_plans_what_the_tree_walker_plans() {
    let mut differ = Vec::new();
    let (corpus, _written) = corpus();
    for (script, name, budget) in corpus {
        let tree = run(&script, budget, "tree", true, &Tin::new());
        let tin = Tin::new();
        let cold = run(&script, budget, "vm", true, &tin);
        let warm = run(&script, budget, "vm", true, &tin);
        if tree != cold {
            differ.push(format!(
                "{name} (lowered), {}",
                first_difference(&tree, &cold)
            ));
        }
        if tree != warm {
            differ.push(format!(
                "{name} (from the tin), {}",
                first_difference(&tree, &warm)
            ));
        }
    }
    assert!(
        differ.is_empty(),
        "the VM's dry run and the tree-walker's differ on:\n{}",
        differ.join("\n")
    );
}

/// What running the corpus with a recording open came to.
#[derive(Default)]
struct Recorded {
    /// A recorded run that left something else than the tree-walker's run
    /// or than the VM's with no recording open.
    differ: Vec<String>,
    /// A run whose record does not show the recording its script is to have.
    unrecorded: Vec<String>,
    /// A script whose runs' records do not name the engine its kind says.
    engines: Vec<String>,
    /// Scripts the VM ran with a recording open, how many of them have a
    /// site in the whole run's record, and the sites in those records.
    on_the_vm: usize,
    with_sites: usize,
    sites: usize,
}

/// Every script of the corpus four times, as real runs or as dry runs: on
/// the tree-walker; on the VM with no recording open; through
/// `cig __feedback` with a recording open for the whole run, on a new tin
/// (the run lowers the script); and through it again with a recording of
/// three steps, on that tin (the run loads the module, and after three
/// steps the recording loop hands the frames back to the driver). Each
/// recorded run is compared with the first two in everything a run leaves,
/// and its record is read for the recording that was made.
fn the_corpus_recorded(dry: bool) -> Recorded {
    let mut all = Recorded::default();
    let (corpus, _written) = corpus();
    for (script, name, budget) in corpus {
        let kind = kind_of(&name);
        let tree = run(&script, budget, "tree", dry, &Tin::new());
        let plain = run(&script, budget, "vm", dry, &Tin::new());
        let tin = Tin::new();
        let whole = run_recorded(&script, budget, "0", dry, &tin);
        let short = run_recorded(&script, budget, "3", dry, &tin);
        for (what, steps, (text, record)) in [
            ("the whole run recorded", "0", &whole),
            ("three steps recorded", "3", &short),
        ] {
            if tree != *text {
                all.differ.push(format!(
                    "{name} ({what}) and the tree-walker, {}",
                    first_difference_of(("tree", &tree), ("recorded", text))
                ));
            }
            if plain != *text {
                all.differ.push(format!(
                    "{name} ({what}) and the VM with no recording open, {}",
                    first_difference_of(("vm", &plain), ("recorded", text))
                ));
            }
            match sites_recorded(kind, steps, record) {
                Ok(sites) if steps == "0" && kind == Kind::Vm => {
                    all.on_the_vm += 1;
                    all.with_sites += usize::from(sites > 0);
                    all.sites += sites;
                }
                Ok(_) => {}
                Err(why) => all.unrecorded.push(format!("{name} ({what}): {why}")),
            }
        }
        // What the two recorded runs' records say ran them. A dry run
        // leaves no record: there the command's own lines are what shows
        // the VM ran.
        let engines = tin.engines();
        let as_its_kind = match (kind, engines.as_slice()) {
            (_, []) if dry => true,
            (Kind::NeverRuns, []) => true,
            (Kind::Declined, [first, second]) => {
                first["engine"] == "tree" && second["engine"] == "tree"
            }
            (Kind::Vm, [first, second]) => {
                first["engine"] == "vm"
                    && first["module"] == "lowered"
                    && second["engine"] == "vm"
                    && second["module"] == "cached"
            }
            _ => false,
        };
        if !as_its_kind {
            all.engines.push(format!(
                "{name}: {kind:?}, and its records name {engines:?}"
            ));
        }
    }
    println!(
        "{} scripts recorded on the VM, {} of them with a site in the record, {} sites",
        all.on_the_vm, all.with_sites, all.sites
    );
    all
}

impl Recorded {
    /// Each recorded run left what the unrecorded runs left, and a
    /// recording was made in every run the VM ran. The last is what a
    /// comparison alone cannot show: a recording that never opens, or an
    /// observer that writes nothing, leaves the same output as no
    /// recording at all.
    fn hold(&self) {
        assert!(
            self.differ.is_empty(),
            "a run with a recording open differs on:\n{}",
            self.differ.join("\n")
        );
        assert!(
            self.unrecorded.is_empty(),
            "the record does not show the recording on:\n{}",
            self.unrecorded.join("\n")
        );
        assert!(
            self.engines.is_empty(),
            "a first recorded run should lower and keep, a second load from the tin, each on its script's engine:\n{}",
            self.engines.join("\n")
        );
        let floors = [
            ("scripts recorded on the VM", self.on_the_vm, 70),
            (
                "scripts with a site in the record",
                self.with_sites,
                SITES_FLOOR,
            ),
            ("sites in the records", self.sites, SITE_TOTAL_FLOOR),
        ];
        let under: Vec<String> = floors
            .iter()
            .filter(|(_, count, floor)| count < floor)
            .map(|(what, count, floor)| format!("{count} {what}, under the floor of {floor}"))
            .collect();
        assert!(
            under.is_empty(),
            "the observer wrote too little for the records to mean much:\n{}",
            under.join("\n")
        );
    }
}

/// The fewest scripts of the corpus whose whole run's record holds a site.
const SITES_FLOOR: usize = 60;

/// The fewest sites the whole-run records of the corpus hold together: a
/// floor under the count, which was 512 for the real runs and 515 for the
/// dry runs when this was written, with room for a script or two to change
/// and for a system where a burn's write or its program fails. An observer
/// that goes silent for a kind of site can leave most scripts with some
/// site and far fewer in all. To count again, run either corpus test with
/// `--nocapture`: it prints the three numbers these floors are under.
const SITE_TOTAL_FLOOR: usize = 400;

#[test]
fn a_run_on_the_vm_with_a_recording_open_matches_the_tree_walker() {
    the_corpus_recorded(false).hold();
}

#[test]
fn a_dry_run_on_the_vm_with_a_recording_open_plans_what_the_tree_walker_plans() {
    the_corpus_recorded(true).hold();
}

#[test]
fn the_recording_variable_changes_nothing_on_the_tree_walker() {
    let asks = [("CIG_INTERNAL_FEEDBACK", "all")];
    let (corpus, _written) = corpus();
    let closures = corpus
        .iter()
        .find(|(_, name, _)| name == "bench/compute/closures.cig")
        .expect("the corpus holds closures");
    let burn = corpus
        .iter()
        .find(|(_, name, _)| name.starts_with("tests/lower/burns.rs: "))
        .expect("the corpus holds a burn program");
    for (script, name, budget) in [closures, burn] {
        // The variable asks for a recording of the whole run, and the
        // tree-walker reads nothing of it.
        let plain = run(script, budget, "tree", false, &Tin::new());
        let tin = Tin::new();
        let asked = start(script, budget, &["run", "--engine", "tree"], &asks, &tin);
        assert_eq!(plain, asked.text(&asked.stdout), "{name}");
        let engines = tin.engines();
        assert_eq!(engines.len(), 1, "{name}: {engines:?}");
        assert_eq!(engines[0]["engine"], "tree", "{name}");
        // Asked twice over, by the variable and by the command, on a run
        // that only the tree-walker makes (a script that is not checked
        // runs as written): no recording is made, the command says so,
        // and the run is the tree-walker's.
        let unchecked = ["run", "--engine", "tree", "--no-check"];
        let unchecked = start(script, budget, &unchecked, &[], &Tin::new());
        let tin = Tin::new();
        let asked = start(script, budget, &["__feedback", "--no-check"], &asks, &tin);
        let (own, record) = cut_record(&asked.stdout);
        assert_eq!(record, [NOT_ON_THE_VM], "{name}");
        assert_eq!(unchecked.text(&unchecked.stdout), asked.text(own), "{name}");
        let engines = tin.engines();
        assert_eq!(engines.len(), 1, "{name}: {engines:?}");
        assert_eq!(engines[0]["engine"], "tree", "{name}");
    }
}

#[test]
fn the_engine_is_chosen_by_flag_then_variable_then_config() {
    let script = root().join("bench/compute/hello.cig");
    let engine_of = |flag: Option<&str>, var: Option<&str>, config: Option<&str>| -> String {
        let tin = Tin::new();
        let cwd = tempfile::tempdir().expect("tempdir");
        fs::copy(&script, cwd.path().join("hello.cig")).expect("copy");
        let base = |cmd: &mut Command| {
            cmd.current_dir(cwd.path())
                .env("HOME", cwd.path())
                .env("CIGSCRIPT_HOME", tin.home())
                .env("CIG_KEYS_DIR", tin.dir.path().join("keys"))
                .env("XDG_CONFIG_HOME", tin.dir.path().join("config"))
                .env("CIG_SEAL_KEY", "file")
                .env("CIG_DOCTOR", "0")
                .env("NO_COLOR", "1")
                .env("CIG_INTERNAL_TRACKER_DIR", tin.dir.path().join("tracker"))
                .env(
                    "CIG_UPDATE_MANIFEST",
                    tin.dir.path().join("no-releases.json"),
                )
                .env_remove("CI")
                .env_remove("CIG_ENGINE");
        };
        if let Some(value) = config {
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_cig"));
            base(&mut cmd);
            let out = cmd
                .args(["config", "engine", value])
                .output()
                .expect("config");
            assert!(out.status.success(), "cig config engine {value}: {out:?}");
        }
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_cig"));
        base(&mut cmd);
        cmd.arg("run");
        if let Some(f) = flag {
            cmd.args(["--engine", f]);
        }
        if let Some(v) = var {
            cmd.env("CIG_ENGINE", v);
        }
        let out = cmd.arg("hello.cig").output().expect("run");
        assert!(out.status.success(), "{out:?}");
        let engines = tin.engines();
        assert_eq!(engines.len(), 1, "one run, one record");
        engines[0]["engine"].as_str().unwrap_or("?").to_string()
    };
    assert_eq!(engine_of(Some("vm"), Some("tree"), Some("tree")), "vm");
    assert_eq!(engine_of(Some("tree"), Some("vm"), Some("vm")), "tree");
    assert_eq!(engine_of(None, Some("vm"), Some("tree")), "vm");
    assert_eq!(engine_of(None, Some("tree"), Some("vm")), "tree");
    assert_eq!(engine_of(None, None, Some("vm")), "vm");
    assert_eq!(engine_of(None, None, Some("tree")), "tree");
}

#[test]
fn a_variable_that_names_no_engine_is_refused_before_anything_runs() {
    let tin = Tin::new();
    let cwd = tempfile::tempdir().expect("tempdir");
    fs::copy(
        root().join("bench/compute/hello.cig"),
        cwd.path().join("hello.cig"),
    )
    .expect("copy");
    let out = Command::new(env!("CARGO_BIN_EXE_cig"))
        .args(["run", "hello.cig"])
        .current_dir(cwd.path())
        .env("HOME", cwd.path())
        .env("CIGSCRIPT_HOME", tin.home())
        .env("CIG_KEYS_DIR", tin.dir.path().join("keys"))
        .env("XDG_CONFIG_HOME", tin.dir.path().join("config"))
        .env("CIG_SEAL_KEY", "file")
        .env("CIG_DOCTOR", "0")
        .env("NO_COLOR", "1")
        .env("CIG_ENGINE", "fast")
        .env_remove("CI")
        .output()
        .expect("run");
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(3), "{err}");
    assert!(err.contains("CIG_ENGINE=`fast` is not an engine"), "{err}");
    assert!(err.contains("E800"), "{err}");
    assert!(out.stdout.is_empty(), "nothing ran");
    assert!(tin.engines().is_empty(), "and nothing was recorded");
}

/// #259: `--engine auto` runs a long script on the tree-walker on its first
/// run and leaves the lowering to a `__lower` subprocess that keeps the
/// module for the run after; the third run uses the VM. With
/// `CIG_AUTO_LOWER=wait` the second run's child is waited for, so this
/// test sleeps on nothing and leaves no process behind.
#[test]
fn auto_runs_a_long_script_on_the_tree_walker_twice_before_the_vm() {
    let script = root().join("bench/compute/hello.cig");
    let tin = Tin::new();
    let cwd = tempfile::tempdir().expect("tempdir");
    copy_long(&script, &cwd.path().join("hello.cig"));
    let base = |cmd: &mut Command| {
        cmd.current_dir(cwd.path())
            .env("HOME", cwd.path())
            .env("CIGSCRIPT_HOME", tin.home())
            .env("CIG_KEYS_DIR", tin.dir.path().join("keys"))
            .env("XDG_CONFIG_HOME", tin.dir.path().join("config"))
            .env("XDG_DATA_HOME", tin.dir.path().join("data"))
            .env("XDG_STATE_HOME", tin.dir.path().join("state"))
            .env("XDG_CACHE_HOME", tin.dir.path().join("cache"))
            .env("CIG_SEAL_KEY", "file")
            .env("CIG_DOCTOR", "0")
            .env("NO_COLOR", "1")
            .env("CIG_INTERNAL_TRACKER_DIR", tin.dir.path().join("tracker"))
            .env(
                "CIG_UPDATE_MANIFEST",
                tin.dir.path().join("no-releases.json"),
            )
            .env_remove("CI")
            .env_remove("CIG_ENGINE");
    };
    let run = |label: &str| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_cig"));
        base(&mut cmd);
        let out = cmd
            .args(["run", "--engine", "auto", "hello.cig"])
            .env("CIG_AUTO_LOWER", "wait")
            .output()
            .unwrap_or_else(|e| panic!("{label}: {e}"));
        assert!(out.status.success(), "{label}: {out:?}");
    };
    let modules = tin.home().join("tin").join("modules");
    // First run: tree-walker, a mark is written, no module yet.
    run("first");
    let engines = tin.engines();
    assert_eq!(engines.len(), 1);
    assert_eq!(engines[0]["engine"], "tree", "first: tree");
    assert!(engines[0]["asked"].is_null(), "auto is not `asked`");
    let (modules_now, marks_now) = count_modules_and_marks(&modules);
    assert_eq!(modules_now, 0, "no module after the first sighting");
    assert_eq!(marks_now, 1, "the mark is written");
    // Second run: tree-walker again, the child runs and keeps a
    // module, and clears the mark.
    run("second");
    let engines = tin.engines();
    assert_eq!(engines.len(), 2);
    assert_eq!(engines[1]["engine"], "tree", "second: still tree");
    let (modules_now, marks_now) = count_modules_and_marks(&modules);
    assert_eq!(modules_now, 1, "the second sighting keeps a module");
    assert_eq!(marks_now, 0, "and clears the mark");
    // Third run: the VM, module from the tin.
    run("third");
    let engines = tin.engines();
    assert_eq!(engines.len(), 3);
    assert_eq!(engines[2]["engine"], "vm");
    assert_eq!(engines[2]["module"], "cached");
}

/// The most bytes a script has that `auto` lowers in its own first run.
const AT_ONCE: usize = 4096;

/// `text` with a comment after it that makes the script `bytes` long, or
/// a byte longer than what `auto` lowers in its own first run.
fn padded(text: &str, bytes: usize) -> String {
    let text = format!("{}\n# ", text.trim_end());
    let rest = bytes.checked_sub(text.len() + 1).expect("a shorter text");
    format!("{text}{}\n", "x".repeat(rest))
}

fn long(text: &str) -> String {
    padded(text, AT_ONCE + 1)
}

/// The repository's `script` as a long one, written to `to`.
fn copy_long(script: &Path, to: &Path) {
    let text = fs::read_to_string(script).expect("the script");
    fs::write(to, long(&text)).expect("write");
}

/// `auto` lowers a short script in its own first run, keeps the module and
/// runs it on the VM; the second run finds it kept. No mark is left, and no
/// process. A byte over the line the script is a long one.
#[test]
fn auto_lowers_a_short_script_in_its_first_run() {
    let text = "exhale \"hi\"\n";
    for (script, short) in [
        (text.to_string(), true),
        (padded(text, AT_ONCE), true),
        (padded(text, AT_ONCE + 1), false),
    ] {
        let tin = Tin::new();
        let cwd = tempfile::tempdir().expect("tempdir");
        fs::write(cwd.path().join("s.cig"), &script).expect("write");
        let base = with_env(&cwd, &tin, "wait");
        for _ in 0..2 {
            let mut c = Command::new(env!("CARGO_BIN_EXE_cig"));
            base(&mut c);
            let out = c.args(["run", "s.cig"]).output().expect("run");
            assert!(out.status.success(), "{out:?}");
            assert_eq!(String::from_utf8_lossy(&out.stdout), "hi\n");
        }
        let engines = tin.engines();
        let ran: Vec<_> = engines
            .iter()
            .map(|e| (&e["engine"], &e["module"]))
            .collect();
        let (vm, tree) = (serde_json::json!("vm"), serde_json::json!("tree"));
        let (lowered, cached) = (serde_json::json!("lowered"), serde_json::json!("cached"));
        let null = serde_json::Value::Null;
        let want = match short {
            true => [(&vm, &lowered), (&vm, &cached)],
            false => [(&tree, &null), (&tree, &null)],
        };
        assert_eq!(ran, want, "{} bytes", script.len());
        assert!(engines.iter().all(|e| e["asked"].is_null()), "{engines:?}");
        let left = count_modules_and_marks(&tin.home().join("tin").join("modules"));
        assert_eq!(left, (1, 0), "{} bytes: a module and no mark", script.len());
    }
}

/// Count the modules and the first-sighting marks under the tin's
/// modules folder, by filename.
fn count_modules_and_marks(modules: &Path) -> (usize, usize) {
    let mut n_mods = 0;
    let mut n_marks = 0;
    if modules.exists() {
        for shard in fs::read_dir(modules).unwrap().flatten() {
            if shard.file_type().unwrap().is_dir() {
                for f in fs::read_dir(shard.path()).unwrap().flatten() {
                    let name = f.file_name().to_string_lossy().to_string();
                    if name.len() == 64 {
                        n_mods += 1;
                    } else if name.ends_with(".seen") {
                        n_marks += 1;
                    }
                }
            }
        }
    }
    (n_mods, n_marks)
}

/// A script the lowering does not take (a name looked up at run time):
/// the first run under `auto` keeps a refusal in the cache, and the
/// second run reads it, runs on the tree-walker and never spawns another
/// lowering. The record carries the reason.
#[test]
fn auto_remembers_a_refusal_and_does_not_retry_it() {
    let script = root().join("tests/walker/resolve-shadow.cig");
    assert!(script.exists(), "the corpus still has this script");
    let tin = Tin::new();
    let cwd = tempfile::tempdir().expect("tempdir");
    let name = script.file_name().unwrap();
    fs::copy(&script, cwd.path().join(name)).expect("copy");
    let base = |cmd: &mut Command| {
        cmd.current_dir(cwd.path())
            .env("HOME", cwd.path())
            .env("CIGSCRIPT_HOME", tin.home())
            .env("CIG_KEYS_DIR", tin.dir.path().join("keys"))
            .env("XDG_CONFIG_HOME", tin.dir.path().join("config"))
            .env("XDG_DATA_HOME", tin.dir.path().join("data"))
            .env("XDG_STATE_HOME", tin.dir.path().join("state"))
            .env("XDG_CACHE_HOME", tin.dir.path().join("cache"))
            .env("CIG_SEAL_KEY", "file")
            .env("CIG_DOCTOR", "0")
            .env("NO_COLOR", "1")
            .env("CIG_INTERNAL_TRACKER_DIR", tin.dir.path().join("tracker"))
            .env(
                "CIG_UPDATE_MANIFEST",
                tin.dir.path().join("no-releases.json"),
            )
            .env_remove("CI")
            .env_remove("CIG_ENGINE")
            .env("CIG_AUTO_LOWER", "wait");
    };
    // Three runs: the first writes the mark, the second spawns the
    // `wait` child which tries to lower and stores the refusal, the
    // third reads the refusal at lookup time and the record carries
    // its reason.
    for _ in 0..3 {
        let mut c = Command::new(env!("CARGO_BIN_EXE_cig"));
        base(&mut c);
        let _out = c
            .args(["run", "--engine", "auto", name.to_str().unwrap()])
            .output()
            .expect("run");
    }
    let engines = tin.engines();
    assert_eq!(engines.len(), 3);
    assert_eq!(engines[0]["engine"], "tree", "first: tree");
    assert_eq!(engines[1]["engine"], "tree", "second: still tree");
    assert_eq!(engines[2]["engine"], "tree", "third: still tree");
    assert!(
        engines[2]["why"]
            .as_str()
            .is_some_and(|w| w.contains("looked up as the script runs")
                || w.contains("lowering does not take it yet")),
        "the refusal is carried on the third run: {}",
        engines[2]
    );
}

/// The default path: `cig run` with no `--engine`, no `CIG_ENGINE` and
/// no config picks `auto`. A long script's three runs: tree, tree + child
/// keeps the module, vm. This proves the default is `auto`, which no other
/// test does for a long script (every other one sets the engine).
#[test]
fn the_default_engine_is_auto() {
    let script = root().join("bench/compute/hello.cig");
    let tin = Tin::new();
    let cwd = tempfile::tempdir().expect("tempdir");
    copy_long(&script, &cwd.path().join("hello.cig"));
    let base = |cmd: &mut Command| {
        cmd.current_dir(cwd.path())
            .env("HOME", cwd.path())
            .env("CIGSCRIPT_HOME", tin.home())
            .env("CIG_KEYS_DIR", tin.dir.path().join("keys"))
            .env("XDG_CONFIG_HOME", tin.dir.path().join("config"))
            .env("XDG_DATA_HOME", tin.dir.path().join("data"))
            .env("XDG_STATE_HOME", tin.dir.path().join("state"))
            .env("XDG_CACHE_HOME", tin.dir.path().join("cache"))
            .env("CIG_SEAL_KEY", "file")
            .env("CIG_DOCTOR", "0")
            .env("NO_COLOR", "1")
            .env("CIG_AUTO_LOWER", "wait")
            .env("CIG_INTERNAL_TRACKER_DIR", tin.dir.path().join("tracker"))
            .env(
                "CIG_UPDATE_MANIFEST",
                tin.dir.path().join("no-releases.json"),
            )
            .env_remove("CI")
            .env_remove("CIG_ENGINE");
    };
    for _ in 0..3 {
        let mut c = Command::new(env!("CARGO_BIN_EXE_cig"));
        base(&mut c);
        let out = c.args(["run", "hello.cig"]).output().expect("run");
        assert!(out.status.success(), "{out:?}");
    }
    let engines = tin.engines();
    assert_eq!(engines.len(), 3, "three runs recorded");
    assert_eq!(engines[0]["engine"], "tree", "first: tree (default auto)");
    assert_eq!(engines[1]["engine"], "tree", "second: still tree");
    assert_eq!(engines[2]["engine"], "vm", "third: vm (default auto)");
    assert_eq!(engines[2]["module"], "cached");
}

/// `--no-check` always runs the tree-walker, even when a module is
/// kept for the script: `choose` is the authority, and the cache is
/// not read under `--no-check`.
#[test]
fn no_check_runs_on_the_tree_walker_even_with_a_kept_module() {
    let script = root().join("bench/compute/hello.cig");
    let tin = Tin::new();
    let cwd = tempfile::tempdir().expect("tempdir");
    fs::copy(&script, cwd.path().join("hello.cig")).expect("copy");
    let base = |cmd: &mut Command| {
        cmd.current_dir(cwd.path())
            .env("HOME", cwd.path())
            .env("CIGSCRIPT_HOME", tin.home())
            .env("CIG_KEYS_DIR", tin.dir.path().join("keys"))
            .env("XDG_CONFIG_HOME", tin.dir.path().join("config"))
            .env("XDG_DATA_HOME", tin.dir.path().join("data"))
            .env("XDG_STATE_HOME", tin.dir.path().join("state"))
            .env("XDG_CACHE_HOME", tin.dir.path().join("cache"))
            .env("CIG_SEAL_KEY", "file")
            .env("CIG_DOCTOR", "0")
            .env("NO_COLOR", "1")
            .env("CIG_AUTO_LOWER", "off")
            .env("CIG_INTERNAL_TRACKER_DIR", tin.dir.path().join("tracker"))
            .env(
                "CIG_UPDATE_MANIFEST",
                tin.dir.path().join("no-releases.json"),
            )
            .env_remove("CI")
            .env_remove("CIG_ENGINE");
    };
    // Run once with `--engine vm` to keep a module.
    let mut c = Command::new(env!("CARGO_BIN_EXE_cig"));
    base(&mut c);
    let out = c
        .args(["run", "--engine", "vm", "hello.cig"])
        .output()
        .expect("warm");
    assert!(out.status.success(), "{out:?}");
    assert_eq!(tin.engines()[0]["engine"], "vm");
    // Now run with `--no-check`: must run on the tree-walker.
    let mut c = Command::new(env!("CARGO_BIN_EXE_cig"));
    base(&mut c);
    let out = c
        .args(["run", "--engine", "vm", "--no-check", "hello.cig"])
        .output()
        .expect("no-check");
    assert!(out.status.success(), "{out:?}");
    let engines = tin.engines();
    assert_eq!(engines.len(), 2);
    assert_eq!(engines[1]["engine"], "tree", "no-check: tree");
    assert_eq!(engines[1]["asked"], "vm");
    assert!(
        engines[1]["why"]
            .as_str()
            .is_some_and(|w| w.contains("--no-check")),
        "{}",
        engines[1]
    );
    // And under `--engine auto` with no_check, the record says tree.
    let mut c = Command::new(env!("CARGO_BIN_EXE_cig"));
    base(&mut c);
    let out = c
        .args(["run", "--engine", "auto", "--no-check", "hello.cig"])
        .output()
        .expect("auto no-check");
    assert!(out.status.success(), "{out:?}");
    let engines = tin.engines();
    assert_eq!(engines[2]["engine"], "tree", "auto + no-check: tree");
}

/// Three runs under `auto` print, record and leave behind the same
/// thing as the tree-walker. A long script: a first sighting (tree +
/// mark), a second sighting (tree + the `wait` child keeps the module) and
/// a third (VM). A short one: the VM from the first. This reuses the
/// comparison the main
/// `a_run_on_the_vm_matches_the_tree_walker_cold_and_warm` test does,
/// against the `auto` engine.
#[test]
fn auto_matches_the_tree_walker_through_three_runs() {
    let hello = root().join("bench/compute/hello.cig");
    let folder = tempfile::tempdir().expect("tempdir");
    let longer = folder.path().join("hello.cig");
    copy_long(&hello, &longer);
    for (script, engines) in [
        (&hello, ["vm", "vm", "vm"]),
        (&longer, ["tree", "tree", "vm"]),
    ] {
        let tree = run(script, "0", "tree", false, &Tin::new());
        let tin = Tin::new();
        for (n, engine) in engines.iter().enumerate() {
            let auto = run_auto(script, "0", false, &tin);
            assert_eq!(tree, auto, "run {n}: {}", first_difference(&tree, &auto));
            assert_eq!(tin.engines()[n]["engine"], *engine, "run {n}");
        }
        assert_eq!(tin.engines()[2]["module"], "cached");
    }
}

/// Two `__lower` of one script spawned together keep one module and
/// leave no marker. Whichever gets the claim first keeps the module;
/// the other sees it under `lookup` after its own `claim_lowering` (or
/// is refused the claim outright) and exits.
#[test]
fn two_lowers_at_once_keep_one_module_and_leave_no_marker() {
    let script = root().join("bench/compute/hello.cig");
    let tin = Tin::new();
    let cwd = tempfile::tempdir().expect("tempdir");
    fs::copy(&script, cwd.path().join("hello.cig")).expect("copy");
    let base = |cmd: &mut Command| {
        cmd.current_dir(cwd.path())
            .env("HOME", cwd.path())
            .env("CIGSCRIPT_HOME", tin.home())
            .env("CIG_KEYS_DIR", tin.dir.path().join("keys"))
            .env("XDG_CONFIG_HOME", tin.dir.path().join("config"))
            .env("XDG_DATA_HOME", tin.dir.path().join("data"))
            .env("XDG_STATE_HOME", tin.dir.path().join("state"))
            .env("XDG_CACHE_HOME", tin.dir.path().join("cache"))
            .env("CIG_SEAL_KEY", "file")
            .env("CIG_DOCTOR", "0")
            .env("NO_COLOR", "1")
            .env("CIG_INTERNAL_TRACKER_DIR", tin.dir.path().join("tracker"))
            .env(
                "CIG_UPDATE_MANIFEST",
                tin.dir.path().join("no-releases.json"),
            )
            .env_remove("CI")
            .env_remove("CIG_ENGINE");
    };
    let mut a = Command::new(env!("CARGO_BIN_EXE_cig"));
    base(&mut a);
    let child_a = a
        .args(["__lower", "hello.cig"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("a");
    let mut b = Command::new(env!("CARGO_BIN_EXE_cig"));
    base(&mut b);
    let child_b = b
        .args(["__lower", "hello.cig"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("b");
    for mut c in [child_a, child_b] {
        c.wait().expect("wait");
    }
    let modules = tin.home().join("tin").join("modules");
    let mut n_mods = 0;
    let mut n_markers = 0;
    if modules.exists() {
        for shard in fs::read_dir(&modules).unwrap().flatten() {
            if shard.file_type().unwrap().is_dir() {
                for f in fs::read_dir(shard.path()).unwrap().flatten() {
                    let name = f.file_name().to_string_lossy().to_string();
                    if name.len() == 64 {
                        n_mods += 1;
                    } else if name.ends_with(".lowering") {
                        n_markers += 1;
                    }
                }
            }
        }
    }
    assert_eq!(n_mods, 1, "one module kept");
    assert_eq!(n_markers, 0, "no marker left behind");
}

/// Mirrors [`run`] for `--engine auto` with `CIG_AUTO_LOWER=wait` so
/// the lowering finishes before the parent exits. No background work,
/// no sleeps.
fn run_auto(script: &Path, budget: &str, dry: bool, tin: &Tin) -> String {
    let cwd = tempfile::tempdir().expect("tempdir");
    let name = script.file_name().expect("name");
    fs::copy(script, cwd.path().join(name)).expect("copy script");
    let before: std::collections::BTreeSet<PathBuf> = fs::read_dir(tin.home().join("runs"))
        .map(|d| d.filter_map(|e| e.ok().map(|e| e.path())).collect())
        .unwrap_or_default();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_cig"));
    cmd.arg("run").arg("--engine").arg("auto");
    if dry {
        cmd.arg("--dry-run");
    }
    let mut child = cmd
        .arg(name)
        .current_dir(cwd.path())
        .env("HOME", cwd.path())
        .env("CIGSCRIPT_HOME", tin.home())
        .env("CIG_KEYS_DIR", tin.dir.path().join("keys"))
        .env("XDG_CONFIG_HOME", tin.dir.path().join("config"))
        .env("XDG_DATA_HOME", tin.dir.path().join("data"))
        .env("XDG_STATE_HOME", tin.dir.path().join("state"))
        .env("XDG_CACHE_HOME", tin.dir.path().join("cache"))
        .env("CIG_SEAL_KEY", "file")
        .env("CIG_DOCTOR", "0")
        .env("NO_COLOR", "1")
        .env("CIG_AUTO_LOWER", "wait")
        .env("CIG_MAX_STEPS", budget)
        .env("CIG_INTERNAL_TRACKER_DIR", tin.dir.path().join("tracker"))
        .env(
            "CIG_UPDATE_MANIFEST",
            tin.dir.path().join("no-releases.json"),
        )
        .env_remove("CI")
        .env_remove("CIG_ENGINE")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("run cig");
    let status = child
        .wait_timeout(Duration::from_secs(120))
        .expect("wait")
        .expect("done");
    let out = child.wait_with_output().expect("output");
    let after: std::collections::BTreeSet<PathBuf> = fs::read_dir(tin.home().join("runs"))
        .map(|d| d.filter_map(|e| e.ok().map(|e| e.path())).collect())
        .unwrap_or_default();
    let made: Vec<PathBuf> = after.difference(&before).cloned().collect();
    format!(
        "exit {}\n--- stdout\n{}--- stderr\n{}--- files\n{}\n--- recorded\n{}\n",
        status.code().unwrap_or(-1),
        normal(&String::from_utf8_lossy(&out.stdout), cwd.path()),
        normal(&String::from_utf8_lossy(&out.stderr), cwd.path()),
        files_in(cwd.path()),
        recorded(&made, cwd.path())
    )
}

/// `CIG_AUTO_LOWER=off` under `--engine auto`: no `__lower` is started,
/// no module appears, and auto stays the tree-walker.
#[test]
fn auto_lower_off_starts_no_subprocess_and_keeps_no_module() {
    let script = root().join("bench/compute/hello.cig");
    let tin = Tin::new();
    let cwd = tempfile::tempdir().expect("tempdir");
    fs::copy(&script, cwd.path().join("hello.cig")).expect("copy");
    let out = Command::new(env!("CARGO_BIN_EXE_cig"))
        .args(["run", "--engine", "auto", "hello.cig"])
        .current_dir(cwd.path())
        .env("HOME", cwd.path())
        .env("CIGSCRIPT_HOME", tin.home())
        .env("CIG_KEYS_DIR", tin.dir.path().join("keys"))
        .env("XDG_CONFIG_HOME", tin.dir.path().join("config"))
        .env("XDG_DATA_HOME", tin.dir.path().join("data"))
        .env("XDG_STATE_HOME", tin.dir.path().join("state"))
        .env("XDG_CACHE_HOME", tin.dir.path().join("cache"))
        .env("CIG_SEAL_KEY", "file")
        .env("CIG_DOCTOR", "0")
        .env("NO_COLOR", "1")
        .env("CIG_AUTO_LOWER", "off")
        .env("CIG_INTERNAL_TRACKER_DIR", tin.dir.path().join("tracker"))
        .env(
            "CIG_UPDATE_MANIFEST",
            tin.dir.path().join("no-releases.json"),
        )
        .env_remove("CI")
        .env_remove("CIG_ENGINE")
        .output()
        .expect("run");
    assert!(out.status.success(), "{out:?}");
    assert_eq!(tin.engines()[0]["engine"], "tree");
    let modules = tin.home().join("tin").join("modules");
    assert!(
        !modules.exists() || fs::read_dir(&modules).map(|d| d.count()).unwrap_or(0) == 0,
        "no module was kept under {}",
        modules.display()
    );
}

#[test]
fn no_check_runs_on_the_tree_walker_and_the_record_says_why() {
    let tin = Tin::new();
    let cwd = tempfile::tempdir().expect("tempdir");
    fs::copy(
        root().join("bench/compute/hello.cig"),
        cwd.path().join("hello.cig"),
    )
    .expect("copy");
    let out = Command::new(env!("CARGO_BIN_EXE_cig"))
        .args(["run", "--engine", "vm", "--no-check", "hello.cig"])
        .current_dir(cwd.path())
        .env("HOME", cwd.path())
        .env("CIGSCRIPT_HOME", tin.home())
        .env("CIG_KEYS_DIR", tin.dir.path().join("keys"))
        .env("XDG_CONFIG_HOME", tin.dir.path().join("config"))
        .env("CIG_SEAL_KEY", "file")
        .env("CIG_DOCTOR", "0")
        .env("NO_COLOR", "1")
        .env_remove("CI")
        .env_remove("CIG_ENGINE")
        .output()
        .expect("run");
    assert!(out.status.success(), "{out:?}");
    let engines = tin.engines();
    assert_eq!(engines.len(), 1);
    assert_eq!(engines[0]["engine"], "tree");
    assert_eq!(engines[0]["asked"], "vm");
    assert!(
        engines[0]["why"]
            .as_str()
            .is_some_and(|w| w.contains("--no-check")),
        "{}",
        engines[0]
    );
}

/// A script reached through a symlink is lowered: the first two runs
/// on `auto` record `tree` (the first writes the mark, the second
/// keeps the module), and the third uses the VM. The real script is in
/// one folder, a link to it in another, and `cig run` is given the
/// link.
#[cfg(unix)]
#[test]
fn a_symlinked_script_is_lowered_for_the_next_run() {
    let real = tempfile::tempdir().expect("real");
    let link = tempfile::tempdir().expect("link");
    let script = real.path().join("hello.cig");
    std::fs::write(&script, long("exhale \"hi\"\n")).expect("write");
    let via = link.path().join("via.cig");
    std::os::unix::fs::symlink(&script, &via).expect("symlink");
    let tin = Tin::new();
    let base = |cmd: &mut Command| {
        cmd.current_dir(link.path())
            .env("HOME", link.path())
            .env("CIGSCRIPT_HOME", tin.home())
            .env("CIG_KEYS_DIR", tin.dir.path().join("keys"))
            .env("XDG_CONFIG_HOME", tin.dir.path().join("config"))
            .env("XDG_DATA_HOME", tin.dir.path().join("data"))
            .env("XDG_STATE_HOME", tin.dir.path().join("state"))
            .env("XDG_CACHE_HOME", tin.dir.path().join("cache"))
            .env("CIG_SEAL_KEY", "file")
            .env("CIG_DOCTOR", "0")
            .env("NO_COLOR", "1")
            .env("CIG_AUTO_LOWER", "wait")
            .env("CIG_INTERNAL_TRACKER_DIR", tin.dir.path().join("tracker"))
            .env(
                "CIG_UPDATE_MANIFEST",
                tin.dir.path().join("no-releases.json"),
            )
            .env_remove("CI")
            .env_remove("CIG_ENGINE");
    };
    for _ in 0..3 {
        let mut c = Command::new(env!("CARGO_BIN_EXE_cig"));
        base(&mut c);
        let out = c
            .args(["run", "--engine", "auto", "via.cig"])
            .output()
            .expect("run");
        assert!(out.status.success(), "{out:?}");
    }
    let engines = tin.engines();
    assert_eq!(engines.len(), 3);
    assert_eq!(engines[0]["engine"], "tree");
    assert_eq!(engines[1]["engine"], "tree");
    assert_eq!(engines[2]["engine"], "vm", "symlinked script was lowered");
}

/// A kept module whose body is damaged (bytes past its header) opens
/// no longer. Under `--engine vm` the run heals: it lowers fresh and
/// writes a new entry. Under `--engine auto` the parent runs on the
/// tree-walker and the `__lower` child (seeing the lookup's damaged
/// module) heals the entry for the next run.
#[test]
fn a_damaged_kept_module_heals_on_the_next_run() {
    let script = root().join("bench/compute/hello.cig");
    let tin = Tin::new();
    let cwd = tempfile::tempdir().expect("tempdir");
    fs::copy(&script, cwd.path().join("hello.cig")).expect("copy");
    let base = |cmd: &mut Command| {
        cmd.current_dir(cwd.path())
            .env("HOME", cwd.path())
            .env("CIGSCRIPT_HOME", tin.home())
            .env("CIG_KEYS_DIR", tin.dir.path().join("keys"))
            .env("XDG_CONFIG_HOME", tin.dir.path().join("config"))
            .env("XDG_DATA_HOME", tin.dir.path().join("data"))
            .env("XDG_STATE_HOME", tin.dir.path().join("state"))
            .env("XDG_CACHE_HOME", tin.dir.path().join("cache"))
            .env("CIG_SEAL_KEY", "file")
            .env("CIG_DOCTOR", "0")
            .env("NO_COLOR", "1")
            .env("CIG_AUTO_LOWER", "wait")
            .env("CIG_INTERNAL_TRACKER_DIR", tin.dir.path().join("tracker"))
            .env(
                "CIG_UPDATE_MANIFEST",
                tin.dir.path().join("no-releases.json"),
            )
            .env_remove("CI")
            .env_remove("CIG_ENGINE");
    };
    // Warm: keep a module.
    let mut warm = Command::new(env!("CARGO_BIN_EXE_cig"));
    base(&mut warm);
    let out = warm
        .args(["run", "--engine", "vm", "hello.cig"])
        .output()
        .expect("warm");
    assert!(out.status.success());
    // Find and damage the body of the stored entry.
    let modules = tin.home().join("tin").join("modules");
    let mut entry = None;
    for shard in fs::read_dir(&modules).unwrap().flatten() {
        if shard.file_type().unwrap().is_dir() {
            for f in fs::read_dir(shard.path()).unwrap().flatten() {
                let name = f.file_name().to_string_lossy().to_string();
                if name.len() == 64 {
                    entry = Some(f.path());
                }
            }
        }
    }
    let entry = entry.expect("one module was kept");
    let mut bytes = fs::read(&entry).unwrap();
    // The entry's header is 128 bytes, the module's own header follows
    // the entry's for another 64 bytes; the body starts after that.
    // Flip a byte deep in the body.
    let at = bytes.len() - 1;
    bytes[at] ^= 0x01;
    fs::write(&entry, &bytes).expect("damage");
    // Under `--engine vm` the run heals: it lowers fresh and keeps a
    // new entry. The run itself succeeds.
    let mut vm = Command::new(env!("CARGO_BIN_EXE_cig"));
    base(&mut vm);
    let out = vm
        .args(["run", "--engine", "vm", "hello.cig"])
        .output()
        .expect("vm");
    assert!(out.status.success(), "vm healed: {out:?}");
    let engines = tin.engines();
    // Three records: the warm, the vm-heal, and nothing else yet.
    assert_eq!(engines.len(), 2);
    assert_eq!(engines[1]["engine"], "vm");
    assert_eq!(engines[1]["module"], "lowered", "vm healed and relowered");
    // Damage again, then run on `--engine auto` with the child in
    // `wait`: the parent uses the tree-walker (no VM open on a damaged
    // module), and the child heals the entry.
    let mut bytes = fs::read(&entry).unwrap();
    let at = bytes.len() - 1;
    bytes[at] ^= 0x01;
    fs::write(&entry, &bytes).expect("damage again");
    let mut au = Command::new(env!("CARGO_BIN_EXE_cig"));
    base(&mut au);
    let out = au
        .args(["run", "--engine", "auto", "hello.cig"])
        .output()
        .expect("auto heal");
    assert!(out.status.success());
    // The next run on `auto` finds the healed module.
    let mut next = Command::new(env!("CARGO_BIN_EXE_cig"));
    base(&mut next);
    let out = next
        .args(["run", "--engine", "auto", "hello.cig"])
        .output()
        .expect("auto next");
    assert!(out.status.success());
    let engines = tin.engines();
    assert_eq!(engines.len(), 4);
    assert_eq!(engines[3]["engine"], "vm", "auto healed between runs");
    assert_eq!(engines[3]["module"], "cached");
}

/// Build the sandbox env a short engine test needs. Returns a closure
/// that configures a `Command` the same way across tests.
fn with_env<'a>(
    cwd: &'a tempfile::TempDir,
    tin: &'a Tin,
    auto_lower: &'a str,
) -> impl Fn(&mut Command) + 'a {
    move |cmd: &mut Command| {
        cmd.current_dir(cwd.path())
            .env("HOME", cwd.path())
            .env("CIGSCRIPT_HOME", tin.home())
            .env("CIG_KEYS_DIR", tin.dir.path().join("keys"))
            .env("XDG_CONFIG_HOME", tin.dir.path().join("config"))
            .env("XDG_DATA_HOME", tin.dir.path().join("data"))
            .env("XDG_STATE_HOME", tin.dir.path().join("state"))
            .env("XDG_CACHE_HOME", tin.dir.path().join("cache"))
            .env("CIG_SEAL_KEY", "file")
            .env("CIG_DOCTOR", "0")
            .env("NO_COLOR", "1")
            .env("CIG_AUTO_LOWER", auto_lower)
            .env("CIG_INTERNAL_TRACKER_DIR", tin.dir.path().join("tracker"))
            .env(
                "CIG_UPDATE_MANIFEST",
                tin.dir.path().join("no-releases.json"),
            )
            .env_remove("CI")
            .env_remove("CIG_ENGINE");
    }
}

/// `--engine vm`, `--engine tree` and `--no-check` on a new home leave
/// no mark: the mark belongs to `auto` alone. `--engine vm` after a
/// first `auto` run leaves one module and no mark (the run clears
/// what the first sighting wrote).
#[test]
fn other_engines_leave_no_mark_and_vm_clears_a_mark_auto_left() {
    let script = root().join("bench/compute/hello.cig");
    let modules_of = |tin: &Tin| tin.home().join("tin").join("modules");
    for engine in ["vm", "tree"] {
        let tin = Tin::new();
        let cwd = tempfile::tempdir().unwrap();
        fs::copy(&script, cwd.path().join("hello.cig")).unwrap();
        let base = with_env(&cwd, &tin, "off");
        let mut c = Command::new(env!("CARGO_BIN_EXE_cig"));
        base(&mut c);
        let out = c
            .args(["run", "--engine", engine, "hello.cig"])
            .output()
            .expect("run");
        assert!(out.status.success(), "{engine}: {out:?}");
        let (_, marks) = count_modules_and_marks(&modules_of(&tin));
        assert_eq!(marks, 0, "{engine} left a mark");
    }
    // --no-check (under vm, to hit the no_check branch) leaves no mark.
    {
        let tin = Tin::new();
        let cwd = tempfile::tempdir().unwrap();
        fs::copy(&script, cwd.path().join("hello.cig")).unwrap();
        let base = with_env(&cwd, &tin, "off");
        let mut c = Command::new(env!("CARGO_BIN_EXE_cig"));
        base(&mut c);
        let out = c
            .args(["run", "--engine", "vm", "--no-check", "hello.cig"])
            .output()
            .expect("run");
        assert!(out.status.success(), "{out:?}");
        let (_, marks) = count_modules_and_marks(&modules_of(&tin));
        assert_eq!(marks, 0, "--no-check left a mark");
    }
    // After a long script's first `auto` run (a mark is written), `--engine vm`
    // keeps a module and clears the mark.
    let tin = Tin::new();
    let cwd = tempfile::tempdir().unwrap();
    copy_long(&script, &cwd.path().join("hello.cig"));
    let base = with_env(&cwd, &tin, "wait");
    let mut a = Command::new(env!("CARGO_BIN_EXE_cig"));
    base(&mut a);
    assert!(a
        .args(["run", "--engine", "auto", "hello.cig"])
        .output()
        .unwrap()
        .status
        .success());
    let (mods, marks) = count_modules_and_marks(&modules_of(&tin));
    assert_eq!((mods, marks), (0, 1), "after auto: one mark, no module");
    let mut b = Command::new(env!("CARGO_BIN_EXE_cig"));
    base(&mut b);
    assert!(b
        .args(["run", "--engine", "vm", "hello.cig"])
        .output()
        .unwrap()
        .status
        .success());
    let (mods, marks) = count_modules_and_marks(&modules_of(&tin));
    assert_eq!(
        (mods, marks),
        (1, 0),
        "--engine vm kept a module and cleared the mark"
    );
}

/// A script the lowering refuses leaves no mark once the refusal is
/// kept: the child clears it as it stores the refusal.
#[test]
fn a_refusal_leaves_no_mark() {
    let script = root().join("tests/walker/resolve-shadow.cig");
    assert!(script.exists());
    let tin = Tin::new();
    let cwd = tempfile::tempdir().unwrap();
    let name = script.file_name().unwrap();
    fs::copy(&script, cwd.path().join(name)).unwrap();
    let base = with_env(&cwd, &tin, "wait");
    // Three runs: the second spawns the child that stores the refusal
    // and clears the mark.
    for _ in 0..3 {
        let mut c = Command::new(env!("CARGO_BIN_EXE_cig"));
        base(&mut c);
        c.args(["run", "--engine", "auto", name.to_str().unwrap()])
            .output()
            .expect("run");
    }
    let (_, marks) = count_modules_and_marks(&tin.home().join("tin").join("modules"));
    assert_eq!(marks, 0, "the refusal cleared the mark");
}

/// An edited script is seen for the first time again: the key is over
/// the bytes, so a run, an edit and a run keeps the first run's
/// behavior for the second (tree-walker, no module, a mark under the
/// new key).
#[test]
fn an_edited_script_is_seen_for_the_first_time_again() {
    let tin = Tin::new();
    let cwd = tempfile::tempdir().unwrap();
    let script = cwd.path().join("s.cig");
    fs::write(&script, long("exhale \"hi\"\n")).unwrap();
    let base = with_env(&cwd, &tin, "wait");
    let mut a = Command::new(env!("CARGO_BIN_EXE_cig"));
    base(&mut a);
    assert!(a
        .args(["run", "--engine", "auto", "s.cig"])
        .output()
        .unwrap()
        .status
        .success());
    let modules = tin.home().join("tin").join("modules");
    let (mods, marks) = count_modules_and_marks(&modules);
    assert_eq!((mods, marks), (0, 1), "first run: a mark, no module");
    fs::write(&script, long("exhale \"hi2\"\n")).unwrap();
    let mut b = Command::new(env!("CARGO_BIN_EXE_cig"));
    base(&mut b);
    assert!(b
        .args(["run", "--engine", "auto", "s.cig"])
        .output()
        .unwrap()
        .status
        .success());
    let (mods, marks) = count_modules_and_marks(&modules);
    assert_eq!(
        (mods, marks),
        (0, 2),
        "the edit keyed a new mark; the old one stays (another script's)"
    );
    let engines = tin.engines();
    assert_eq!(engines[1]["engine"], "tree");
}

/// A mark that cannot be made (the modules folder is read-only) leaves
/// the run's output, exit code and stderr as the tree-walker's.
/// Skipped when running as root, which is not refused by `chmod`.
#[cfg(unix)]
#[test]
fn a_run_whose_mark_cannot_be_made_still_runs_cleanly() {
    use std::os::unix::fs::PermissionsExt;
    // SAFETY: `geteuid` takes nothing and cannot fail.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let script = root().join("bench/compute/hello.cig");
    let tin = Tin::new();
    let cwd = tempfile::tempdir().unwrap();
    fs::copy(&script, cwd.path().join("hello.cig")).unwrap();
    // Make the modules folder and strip write permission.
    let modules = tin.home().join("tin").join("modules");
    fs::create_dir_all(&modules).unwrap();
    fs::set_permissions(&modules, fs::Permissions::from_mode(0o500)).unwrap();
    let base = with_env(&cwd, &tin, "wait");
    let auto_out = {
        let mut c = Command::new(env!("CARGO_BIN_EXE_cig"));
        base(&mut c);
        c.args(["run", "--engine", "auto", "hello.cig"])
            .output()
            .expect("auto")
    };
    let tree_tin = Tin::new();
    let tree_out = {
        let base2 = with_env(&cwd, &tree_tin, "off");
        let mut c = Command::new(env!("CARGO_BIN_EXE_cig"));
        base2(&mut c);
        c.args(["run", "--engine", "tree", "hello.cig"])
            .output()
            .expect("tree")
    };
    // Restore permissions so TempDir can clean up.
    fs::set_permissions(&modules, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(auto_out.status.success(), "the run ran cleanly");
    assert_eq!(auto_out.status.code(), tree_out.status.code());
    assert_eq!(auto_out.stdout, tree_out.stdout);
    // Nothing is said about the mark: what the run wrote to stderr is
    // what the tree-walker's wrote, the run id and the folder apart.
    assert_eq!(
        normal(&String::from_utf8_lossy(&auto_out.stderr), cwd.path()),
        normal(&String::from_utf8_lossy(&tree_out.stderr), cwd.path()),
    );
}

/// A damaged kept module under `auto` is lowered again at once (the
/// heal path), then runs on the VM. Unlike the existing
/// `a_damaged_kept_module_heals_on_the_next_run`, this one asks the
/// heal to come from `--engine auto`'s very first run after the
/// damage, with no first-sighting mark involved (the module was there
/// before).
#[test]
fn a_damaged_kept_module_under_auto_heals_at_once() {
    let script = root().join("bench/compute/hello.cig");
    // A long script's module is made again by the child, a short one's by
    // the run itself.
    heals(|to| copy_long(&script, to), ["tree", "vm"]);
    let short = |to: &Path| fs::copy(&script, to).map(|_| ()).unwrap();
    heals(short, ["vm", "vm"]);
}

fn heals(write: impl Fn(&Path), then: [&str; 2]) {
    let tin = Tin::new();
    let cwd = tempfile::tempdir().unwrap();
    write(&cwd.path().join("hello.cig"));
    let base = with_env(&cwd, &tin, "wait");
    // Warm under `--engine vm` to keep a module (no mark).
    let mut w = Command::new(env!("CARGO_BIN_EXE_cig"));
    base(&mut w);
    assert!(w
        .args(["run", "--engine", "vm", "hello.cig"])
        .output()
        .unwrap()
        .status
        .success());
    // Damage the body.
    let modules = tin.home().join("tin").join("modules");
    let mut entry = None;
    for shard in fs::read_dir(&modules).unwrap().flatten() {
        if shard.file_type().unwrap().is_dir() {
            for f in fs::read_dir(shard.path()).unwrap().flatten() {
                let n = f.file_name().to_string_lossy().to_string();
                if n.len() == 64 {
                    entry = Some(f.path());
                }
            }
        }
    }
    let path = entry.expect("one module");
    let mut bytes = fs::read(&path).unwrap();
    let at = bytes.len() - 1;
    bytes[at] ^= 0x01;
    fs::write(&path, &bytes).unwrap();
    // First run under `auto`: the heal path takes over, the `wait`
    // child relowers, and the parent records tree.
    let mut a = Command::new(env!("CARGO_BIN_EXE_cig"));
    base(&mut a);
    assert!(a
        .args(["run", "--engine", "auto", "hello.cig"])
        .output()
        .unwrap()
        .status
        .success());
    // Second run under `auto`: the VM, module from the tin.
    let mut b = Command::new(env!("CARGO_BIN_EXE_cig"));
    base(&mut b);
    assert!(b
        .args(["run", "--engine", "auto", "hello.cig"])
        .output()
        .unwrap()
        .status
        .success());
    let engines = tin.engines();
    assert_eq!(engines.len(), 3);
    assert_eq!(engines[1]["engine"], then[0], "the run that heals");
    assert_eq!(engines[2]["engine"], then[1], "the run after it");
    assert_eq!(engines[2]["module"], "cached");
}

/// A script given as `/dev/stdin` under `auto` leaves no mark and keeps no
/// module, however often it comes: a short one is lowered by each run for
/// itself, a long one runs on the tree-walker each time.
#[cfg(unix)]
#[test]
fn a_dev_stdin_script_leaves_no_mark_and_no_module() {
    let tin = Tin::new();
    let cwd = tempfile::tempdir().unwrap();
    let base = with_env(&cwd, &tin, "wait");
    for script in ["exhale \"hi\"\n".to_string(), long("exhale \"hi\"\n")] {
        let mut c = Command::new(env!("CARGO_BIN_EXE_cig"));
        base(&mut c);
        // Feed the script on stdin.
        let mut child = c
            .args(["run", "--engine", "auto", "/dev/stdin"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("spawn");
        {
            use std::io::Write;
            let mut stdin = child.stdin.take().expect("stdin");
            stdin.write_all(script.as_bytes()).unwrap();
        }
        let out = child.wait_with_output().expect("wait");
        assert!(out.status.success(), "{out:?}");
    }
    let modules = tin.home().join("tin").join("modules");
    let (mods, marks) = count_modules_and_marks(&modules);
    assert_eq!((mods, marks), (0, 0), "no mark, no module for /dev/stdin");
    let engines = tin.engines();
    assert_eq!(engines.len(), 2);
    assert_eq!(engines[0]["engine"], "vm");
    assert_eq!(engines[0]["module"], "lowered");
    assert_eq!(engines[1]["engine"], "tree");
}
