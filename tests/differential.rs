// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! #146: the faster evaluator prints what 1.20.0, the last release before it, printed. The corpus (the
//! error and resolution scripts under `tests/walker`, the step scripts under
//! `tests/steps` and the programs of the compute set that finish quickly)
//! runs under the 1.20.0 release and under this build, and the exit status,
//! standard output and standard error of each are compared.
//! A second test runs the corpus on the VM, with a recording open and
//! without, and holds both to 1.20.0 the same way (decision 0003).
//!
//! The 1.20.0 binary is `CIG_DIFF_BIN` when set, otherwise the Linux x86_64
//! release asset, fetched once into `target/` and accepted only when its
//! SHA-256 is the one pinned below. Offline, on another platform, or without
//! `curl`, the test says so and skips; `CIG_REQUIRE_DIFFERENTIAL=1` turns a
//! skip into a failure.

use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use wait_timeout::ChildExt;

const RELEASE_URL: &str =
    "https://github.com/otmof-ops/cig-script/releases/download/v1.20.0/cig-v1.20.0-linux-x86_64";
const RELEASE_SHA256: &str = "4649fda09236ada8a2ade2460c33db9cfa4b2f4dba40186099118a6a3b2dc8e3";

/// The compute programs that finish in about a second in a debug build.
const COMPUTE: [&str; 9] = [
    "hello",
    "startup-0",
    "startup-1",
    "startup-10",
    "closures",
    "dispatch",
    "lists",
    "maps",
    "regex-ish",
];

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn sha256_of(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    Some(hex::encode(Sha256::digest(bytes)))
}

/// The 1.20.0 binary, or why there is none. It is looked for once: the
/// tests of this file run side by side, and two fetches into the one file
/// would spoil each other.
fn old_binary() -> Result<PathBuf, String> {
    static OLD: std::sync::OnceLock<Result<PathBuf, String>> = std::sync::OnceLock::new();
    OLD.get_or_init(find_old_binary).clone()
}

fn find_old_binary() -> Result<PathBuf, String> {
    if let Some(p) = std::env::var_os("CIG_DIFF_BIN") {
        return Ok(PathBuf::from(p));
    }
    if !(cfg!(target_os = "linux") && cfg!(target_arch = "x86_64")) {
        return Err("the pinned 1.20.0 asset is the Linux x86_64 one".into());
    }
    let dir = root().join("target").join("differential");
    let bin = dir.join("cig-v1.20.0-linux-x86_64");
    if sha256_of(&bin).as_deref() == Some(RELEASE_SHA256) {
        return Ok(bin);
    }
    fs::create_dir_all(&dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
    let part = dir.join("download.part");
    let done = Command::new("curl")
        .args(["-fsSL", "--max-time", "120", "-o"])
        .arg(&part)
        .arg(RELEASE_URL)
        .status()
        .map_err(|e| format!("no curl: {e}"))?;
    if !done.success() {
        return Err("the release asset could not be fetched (offline?)".into());
    }
    if sha256_of(&part).as_deref() != Some(RELEASE_SHA256) {
        let _ = fs::remove_file(&part);
        return Err("the fetched asset does not match the pinned SHA-256".into());
    }
    fs::rename(&part, &bin).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&bin, fs::Permissions::from_mode(0o755));
    }
    Ok(bin)
}

/// What `cig __feedback` prints in place of a record when the run was on
/// the tree-walker, which records nothing.
const NOT_ON_THE_VM: &str = "feedback: the run was not on the VM";

/// One run of a script in a scratch home.
struct Side {
    /// Its exit status, stdout and stderr, without the record
    /// `cig __feedback` prints after the script's own output.
    text: String,
    /// That record's lines; none for a run that printed no record.
    record: Vec<String>,
    /// The engine the run's record in its state directory names: none when
    /// no run started, and none for 1.20.0, whose records name no engine.
    engine: Option<String>,
}

/// `cig <args> <script>` in a scratch home, with `vars` set over the
/// sandbox's own. A recording is open in it only when `args` or `vars`
/// ask for one, whatever the caller's own environment holds.
fn side(cig: &Path, script: &Path, budget: &str, args: &[&str], vars: &[(&str, &str)]) -> Side {
    let home = tempfile::tempdir().expect("tempdir");
    let name = script.file_name().expect("name");
    fs::copy(script, home.path().join(name)).expect("copy script");
    let mut child = Command::new(cig)
        .args(args)
        .arg(name)
        .current_dir(home.path())
        .env("HOME", home.path())
        .env("CIGSCRIPT_HOME", home.path().join("home"))
        .env("XDG_CONFIG_HOME", home.path().join("config"))
        .env("XDG_DATA_HOME", home.path().join("data"))
        .env("XDG_STATE_HOME", home.path().join("state"))
        .env("XDG_CACHE_HOME", home.path().join("cache"))
        .env("CIG_SEAL_KEY", "file")
        .env("CIG_AUTO_LOWER", "off")
        .env("CIG_DOCTOR", "0")
        .env("NO_COLOR", "1")
        .env("CIG_MAX_STEPS", budget)
        .env("CIG_INTERNAL_TRACKER_DIR", home.path().join("tracker"))
        .env("CIG_UPDATE_MANIFEST", home.path().join("no-releases.json"))
        .env_remove("CI")
        .env_remove("CIG_INTERNAL_FEEDBACK")
        .envs(vars.iter().copied())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("run cig");
    let status = match child.wait_timeout(Duration::from_secs(120)).expect("wait") {
        Some(s) => s,
        None => {
            child.kill().ok();
            child.wait().ok();
            panic!("{}: cig did not finish in 120 s", script.display());
        }
    };
    let out = child.wait_with_output().expect("output");
    let stdout = String::from_utf8_lossy(&out.stdout);
    // The record is the rest of the output from the last line the command
    // heads one with. No other command prints one. The text is what `print`
    // in `src/vm/feedback.rs` writes, which is not a public format: this
    // file, `tests/engines.rs` and `tests/feedback.rs` read it, and a change
    // to it is a change to all three.
    let at = ["feedback: recordings=", NOT_ON_THE_VM]
        .iter()
        .filter(|_| args.first() == Some(&"__feedback"))
        .filter_map(|head| stdout.rfind(head))
        .max()
        .unwrap_or(stdout.len());
    let engine = fs::read_dir(home.path().join("home").join("runs"))
        .into_iter()
        .flatten()
        .filter_map(|e| fs::read_to_string(e.ok()?.path().join("run.json")).ok())
        .filter_map(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .find_map(|rec| rec["engine"]["engine"].as_str().map(str::to_string));
    Side {
        text: format!(
            "exit {}\n--- stdout\n{}--- stderr\n{}",
            status.code().unwrap_or(-1),
            &stdout[..at],
            String::from_utf8_lossy(&out.stderr)
        ),
        record: stdout[at..].lines().map(str::to_string).collect(),
        engine,
    }
}

/// Exit status, stdout and stderr of `cig run <script>` in a scratch home.
fn run(cig: &Path, script: &Path, budget: &str) -> String {
    side(cig, script, budget, &["run"], &[]).text
}

fn scripts_in(dir: &str, only: Option<&[&str]>) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(root().join(dir))
        .expect("corpus folder")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "cig"))
        .filter(|p| {
            only.is_none_or(|names| {
                p.file_stem()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| names.contains(&s))
            })
        })
        .collect();
    v.sort();
    v
}

/// The corpus, each script with its step budget: the scripts written to
/// fail run with one (one of them never ends); the compute programs run
/// without one.
fn corpus() -> Vec<(PathBuf, &'static str)> {
    let mut corpus: Vec<(PathBuf, &str)> = scripts_in("tests/walker", None)
        .into_iter()
        .chain(scripts_in("tests/steps", None))
        .map(|p| (p, "5000"))
        .collect();
    corpus.extend(
        scripts_in("bench/compute", Some(&COMPUTE))
            .into_iter()
            .map(|p| (p, "0")),
    );
    assert!(corpus.len() >= 20, "corpus is too small: {}", corpus.len());
    corpus
}

#[test]
fn differential_suite_against_1_20_0() {
    let old = match old_binary() {
        Ok(p) => p,
        Err(why) => {
            if std::env::var_os("CIG_REQUIRE_DIFFERENTIAL").is_some() {
                panic!("differential suite needs the 1.20.0 binary: {why}");
            }
            eprintln!("SKIPPED: differential suite against 1.20.0: {why}");
            return;
        }
    };
    let new = PathBuf::from(env!("CARGO_BIN_EXE_cig"));
    let mut differ = Vec::new();
    for (script, budget) in &corpus() {
        if run(&old, script, budget) != run(&new, script, budget) {
            differ.push(script.display().to_string());
        }
    }
    assert!(
        differ.is_empty(),
        "output differs from 1.20.0 for: {differ:#?}"
    );
}

/// The scripts of the corpus the lowering declines: each reads a name
/// before its declaration has run, so a run asked for the VM is the
/// tree-walker's and no recording can be made.
const DECLINED: [&str; 2] = ["err-name-before-chain.cig", "resolve-shadow.cig"];

/// The scripts of the corpus that start no run: they do not check, so no
/// engine runs them.
const NEVER_RUN: [&str; 2] = ["err-check-names.cig", "err-closure-late-name.cig"];

/// The scripts of the corpus the VM runs whose whole run's record holds no
/// site: none of them computes, reads a field or calls a function of its
/// own (`startup-1.cig` calls a builtin on `-1`, a constant). Every other
/// script the VM runs must leave at least one.
const NO_SITES: [&str; 3] = ["hello.cig", "startup-0.cig", "startup-1.cig"];

/// The fewest sites the whole-run records of the corpus hold together: a
/// floor under the count, which was 216 when this was written, with
/// room for a script or two to change. An observer that goes silent for a
/// kind of site leaves every script but those of [`NO_SITES`] with some
/// site and far fewer in all. To count again, run this test with
/// `--nocapture`: it prints the number.
const SITE_TOTAL_FLOOR: usize = 170;

/// Decision 0003: the VM prints what 1.20.0 printed, with a recording open
/// and without. The suite above reaches the VM only when `CIG_ENGINE` in
/// its own environment says so, as the second differential leg of CI does
/// for the whole file: its runs have the lowering off and name no engine,
/// which without that variable is the tree-walker. Here each run of this
/// build names its engine itself, whatever the variable holds, and each
/// script runs four times:
///
/// - under 1.20.0, given the script and nothing else: it knows no engine
///   but its own, no `CIG_ENGINE` and no `cig __feedback`;
/// - under this build with `CIG_ENGINE=vm`, which lowers the script in the
///   run and runs it on the VM;
/// - under this build through `cig __feedback`, which is that run with a
///   recording open from its first instruction to its last, and the record
///   printed after the script's own output;
/// - through `cig __feedback --steps 3`, where the recording ends after
///   three steps and the recording loop hands the frames back to the
///   driver for the rest of the run.
///
/// The four are compared in exit status, standard output and standard
/// error, the last two without their records. Each record is read for the
/// recording that was made: a recording that never opened would leave the
/// same output. The whole run's records are read for their sites too: an
/// observer that wrote nothing, or nothing of one kind, would leave the
/// same output as well. Each run of this build is also read for the
/// engine its own record names, so a run that fell back to the
/// tree-walker is not taken for a VM run.
#[test]
fn differential_suite_against_1_20_0_on_the_vm_with_a_recording_open_and_without() {
    let what = "differential suite against 1.20.0 on the VM";
    let old = match old_binary() {
        Ok(p) => p,
        Err(why) => {
            if std::env::var_os("CIG_REQUIRE_DIFFERENTIAL").is_some() {
                panic!("{what} needs the 1.20.0 binary: {why}");
            }
            eprintln!("SKIPPED: {what}: {why}");
            return;
        }
    };
    let new = PathBuf::from(env!("CARGO_BIN_EXE_cig"));
    let (mut differ, mut unrecorded) = (Vec::new(), Vec::new());
    let (mut on_tree, mut never_run) = (Vec::new(), Vec::new());
    let (mut on_the_vm, mut sites) = (0, 0);
    let mut without_sites = Vec::new();
    for (script, budget) in &corpus() {
        let name = script.file_name().and_then(|n| n.to_str()).unwrap_or("?");
        let released = run(&old, script, budget);
        let plain = side(&new, script, budget, &["run"], &[("CIG_ENGINE", "vm")]);
        let whole = side(&new, script, budget, &["__feedback"], &[]);
        let short = side(&new, script, budget, &["__feedback", "--steps", "3"], &[]);
        if released != plain.text {
            differ.push(format!("{name} (on the VM)"));
        }
        for (what, steps, recorded) in [
            ("with a recording open", "all", &whole),
            ("with a recording of three steps", "3", &short),
        ] {
            if released != recorded.text {
                differ.push(format!("{name} (on the VM {what})"));
            }
            if plain.engine != recorded.engine {
                unrecorded.push(format!(
                    "{name} ({what}): `cig run` was on {:?}, `cig __feedback` on {:?}",
                    plain.engine, recorded.engine
                ));
            }
            let record = &recorded.record;
            match plain.engine.as_deref() {
                None if record.is_empty() => {}
                None => unrecorded.push(format!(
                    "{name} ({what}): no run starts, yet a record: {record:?}"
                )),
                Some("vm") => {
                    let head = format!("feedback: recordings=1 steps={steps}");
                    let first = record.first().map(String::as_str);
                    let second = record.get(1).map(String::as_str);
                    if first != Some(head.as_str()) || second != Some("fn0 - started") {
                        unrecorded.push(format!(
                            "{name} ({what}): no recording was made: the record starts with {first:?} and {second:?}"
                        ));
                    }
                }
                Some(_) if record == &[NOT_ON_THE_VM] => {}
                Some(_) => unrecorded.push(format!(
                    "{name} ({what}): the tree-walker ran it, yet the command printed {record:?}"
                )),
            }
        }
        match plain.engine.as_deref() {
            None => never_run.push(name.to_string()),
            Some("vm") => {
                on_the_vm += 1;
                let count = whole
                    .record
                    .iter()
                    .filter(|line| line.starts_with("  "))
                    .count();
                sites += count;
                if count == 0 {
                    without_sites.push(name.to_string());
                }
            }
            Some(_) => on_tree.push(name.to_string()),
        }
    }
    assert!(
        differ.is_empty(),
        "output differs from 1.20.0 for: {differ:#?}"
    );
    assert!(
        unrecorded.is_empty(),
        "the record does not show the recording on: {unrecorded:#?}"
    );
    assert_eq!(
        on_tree, DECLINED,
        "asked for the VM, ran on the tree-walker"
    );
    assert_eq!(never_run, NEVER_RUN, "started no run");
    println!(
        "{on_the_vm} scripts recorded on the VM, {sites} sites in their records, none in {without_sites:?}"
    );
    assert!(
        on_the_vm >= 20,
        "too few scripts ran on the VM for the comparison to mean much: {on_the_vm}"
    );
    assert_eq!(
        without_sites, NO_SITES,
        "the scripts the VM ran whose whole run's record holds no site: the observer wrote nothing for one that has sites"
    );
    assert!(
        sites >= SITE_TOTAL_FLOOR,
        "the observer wrote too little for the records to mean much: {sites} sites in the records of {on_the_vm} scripts, under the floor of {SITE_TOTAL_FLOOR}"
    );
}
