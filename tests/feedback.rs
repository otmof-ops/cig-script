// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! `cig __feedback`: the hidden command that runs a script on the VM with a
//! recording open from its first instruction and prints, after the script's
//! own output, what each function's sites saw
//! (`docs/decisions/0003-feedback-in-the-vm.md`). The run it makes is
//! `cig run --engine vm`'s; the text after it is what the records hold.
//! With `--profile FILE` it writes the same records as a profile
//! (`cig_native::profile`), which is read back here and held to the text.

use cig_native::profile::{self, Profile};
use cig_native::tagset::{Lists, TagSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// A state directory and a keys directory of one run's own.
struct Tin {
    dir: tempfile::TempDir,
}

impl Tin {
    fn new() -> Tin {
        Tin {
            dir: tempfile::tempdir().expect("tempdir"),
        }
    }

    fn home(&self) -> PathBuf {
        self.dir.path().join("home")
    }

    /// The `engine` of every run recorded here.
    fn engines(&self) -> Vec<serde_json::Value> {
        let runs: Vec<PathBuf> = fs::read_dir(self.home().join("runs"))
            .map(|d| d.filter_map(|e| e.ok().map(|e| e.path())).collect())
            .unwrap_or_default();
        runs.iter()
            .filter_map(|r| fs::read_to_string(r.join("run.json")).ok())
            .filter_map(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .map(|rec| rec["engine"].clone())
            .collect()
    }
}

/// A run id, as a run's errors name it: `YYYYMMDDTHHMMSS-xxxxxx`.
fn is_run_id(word: &str) -> bool {
    let b = word.as_bytes();
    b.len() == 22
        && b[8] == b'T'
        && b[15] == b'-'
        && b[..8].iter().all(u8::is_ascii_digit)
        && b[9..15].iter().all(u8::is_ascii_digit)
        && b[16..].iter().all(u8::is_ascii_hexdigit)
}

/// What a run printed, with what differs between any two runs taken out:
/// the folder it ran in, as it was given and as the system resolves it,
/// and its run id.
fn normal(text: &str, cwd: &Path) -> String {
    let mut text = text.to_string();
    let mut forms = vec![cwd.to_path_buf()];
    if let Ok(real) = cwd.canonicalize() {
        forms.push(real);
    }
    let mut names: Vec<String> = forms
        .iter()
        .map(|p| p.to_string_lossy().to_string())
        .flat_map(|n| [n.replace('\\', "/"), n.replace('\\', "\\\\"), n])
        .collect();
    names.sort_by_key(|n| std::cmp::Reverse(n.len()));
    names.dedup();
    for name in names {
        text = text.replace(&name, "<cwd>");
    }
    text.split_inclusive(|c: char| c.is_whitespace() || c == ',' || c == ')' || c == '(')
        .map(|piece| {
            let word = piece
                .trim_end_matches(|c: char| c.is_whitespace() || c == ',' || c == ')' || c == '(');
            if is_run_id(word) {
                piece.replacen(word, "<run>", 1)
            } else {
                piece.to_string()
            }
        })
        .collect()
}

/// One `cig` in a folder and a tin of its own: what it printed and how it
/// ended, with the two kept for what the test reads of them.
struct Ran {
    out: Output,
    cwd: tempfile::TempDir,
    tin: Tin,
}

impl Ran {
    fn stdout(&self) -> String {
        String::from_utf8(self.out.stdout.clone()).expect("utf-8")
    }

    fn stderr(&self) -> String {
        normal(&String::from_utf8_lossy(&self.out.stderr), self.cwd.path())
    }
}

/// `cig ARGS` in a new folder that holds `text` as `name`, with a new tin.
/// No variable of the caller's that chooses an engine or asks for a
/// recording reaches it.
fn cig_with(name: &str, text: &str, args: &[&str]) -> Ran {
    let (cwd, tin) = (tempfile::tempdir().expect("tempdir"), Tin::new());
    fs::write(cwd.path().join(name), text).expect("write the script");
    let out = Command::new(env!("CARGO_BIN_EXE_cig"))
        .args(args)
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
        .env_remove("CIG_INTERNAL_FEEDBACK")
        .env_remove("CIG_MAX_STEPS")
        .output()
        .expect("cig starts");
    Ran { out, cwd, tin }
}

/// `cig ARGS` on a copy of a script of the repository.
fn cig_on(script: &str, args: &[&str]) -> Ran {
    let path = root().join(script);
    let name = path.file_name().and_then(|n| n.to_str()).expect("a name");
    let text = fs::read_to_string(&path).expect("the script reads");
    cig_with(name, &text, args)
}

/// The record a `cig __feedback` printed after the output `run` printed:
/// its lines.
fn record_after(feedback: &Ran, run: &Ran) -> Vec<String> {
    record_in(&feedback.stdout(), &run.stdout())
}

/// The record in `all`, what a `cig __feedback` printed, after `own`, what
/// the run alone prints: its lines.
fn record_in(all: &str, own: &str) -> Vec<String> {
    let record = all
        .strip_prefix(own)
        .unwrap_or_else(|| panic!("{all:?} does not start with the run's {own:?}"));
    assert!(record.ends_with('\n'), "{record:?}");
    record.lines().map(str::to_string).collect()
}

/// A site line without its pc: `<mnemonic> <what the site holds>`.
fn site(line: &str) -> &str {
    let rest = line
        .strip_prefix("  ")
        .unwrap_or_else(|| panic!("{line:?} is not a site's line"));
    let (pc, rest) = rest.split_once(' ').expect("a pc and a site");
    assert!(pc.parse::<usize>().is_ok(), "{line:?}");
    rest
}

/// The sites printed under the function line `head`, each without its pc.
fn sites_under<'a>(record: &'a [String], head: &str) -> Vec<&'a str> {
    let at = record.iter().position(|l| l == head).expect("the head");
    record[at + 1..]
        .iter()
        .take_while(|l| l.starts_with(' '))
        .map(|l| site(l))
        .collect()
}

#[test]
fn the_feedback_command_runs_the_script_and_prints_its_record() {
    let run = cig_on(
        "bench/compute/hello.cig",
        &["run", "--engine", "vm", "hello.cig"],
    );
    assert!(run.out.status.success(), "{:?}", run.out);
    assert_eq!(run.stdout(), "hello\n");
    let feedback = cig_on("bench/compute/hello.cig", &["__feedback", "hello.cig"]);
    assert_eq!(feedback.out.status.code(), Some(0), "{:?}", feedback.out);
    let record = record_after(&feedback, &run);
    assert_eq!(record[0], "feedback: recordings=1 steps=all");
    assert_eq!(record[1], "fn0 - started");
    assert_eq!(feedback.stderr(), run.stderr());
    // The run is a run: recorded in the tin, on the VM, lowered by it.
    let engines = feedback.tin.engines();
    assert_eq!(engines.len(), 1, "{engines:?}");
    assert_eq!(engines[0]["engine"], "vm");
    assert_eq!(engines, run.tin.engines());
}

/// A named function handed to a builtin, which calls it back on a machine
/// of its own for each element.
const CALLBACK: &str =
    "pull bump(x) {\n  snuff x + 1\n}\nroll xs = [1, 2, 3]\nstick ys = xs.map(bump)\nexhale ys\n";

#[test]
fn the_feedback_command_records_a_callbacks_function() {
    let args = ["run", "--engine", "vm", "callback.cig"];
    let run = cig_with("callback.cig", CALLBACK, &args);
    assert_eq!(run.stdout(), "[2, 3, 4]\n", "{:?}", run.out);
    let feedback = cig_with("callback.cig", CALLBACK, &["__feedback", "callback.cig"]);
    assert_eq!(feedback.out.status.code(), Some(0), "{:?}", feedback.out);
    let record = record_after(&feedback, &run);
    assert_eq!(record[0], "feedback: recordings=1 steps=all");
    // The callback's machine joined the recording: its function was
    // reached, and its `add` saw an int.
    let head = record
        .iter()
        .find(|l| l.ends_with(" bump reached"))
        .unwrap_or_else(|| panic!("no line of bump in {record:?}"));
    let sites = sites_under(&record, head);
    assert!(
        sites
            .iter()
            .any(|s| s.starts_with("add") && s.contains("int")),
        "{sites:?}"
    );
}

/// A script with a site of each kind: a field read, arithmetic on ints and
/// on floats, an index, calls of two functions and of a builtin's method.
const SITES: &str = "pull get(m) {\n  snuff m.y\n}\npull add(a, b) {\n  snuff a + b\n}\npull never(a) {\n  snuff a - 1\n}\nroll xs = [1, 2, 3]\nroll t = 0\nfor i in 0..4 {\n  t += get({x: i, y: i * 2})\n}\nroll u = add(1, 2)\nroll v = add(1.5, 2.5)\nroll w = xs[1]\nxs.push(4)\nexhale t + u + w\n";

#[test]
fn the_feedback_command_prints_what_the_sites_of_a_script_saw() {
    let run = cig_with("sites.cig", SITES, &["run", "--engine", "vm", "sites.cig"]);
    assert_eq!(run.stdout(), "17\n", "{:?}", run.out);
    let feedback = cig_with("sites.cig", SITES, &["__feedback", "sites.cig"]);
    assert_eq!(feedback.out.status.code(), Some(0), "{:?}", feedback.out);
    let record = record_after(&feedback, &run);
    assert_eq!(record[0], "feedback: recordings=1 steps=all");
    // The functions a recording reached, by ascending index, and not the
    // one nothing called.
    let heads: Vec<&str> = record[1..]
        .iter()
        .filter(|l| !l.starts_with(' '))
        .map(String::as_str)
        .collect();
    let index_of = |name: &str| -> usize {
        let end = format!(" {name} reached");
        let head = heads
            .iter()
            .find(|h| h.ends_with(&end))
            .unwrap_or_else(|| panic!("no line of {name} in {heads:?}"));
        let number = head.strip_prefix("fn").and_then(|h| h.strip_suffix(&end));
        number.and_then(|n| n.parse().ok()).expect("fn<index>")
    };
    let (get, add) = (index_of("get"), index_of("add"));
    assert!(0 < get && get < add, "{heads:?}");
    assert_eq!(
        heads,
        [
            "fn0 - started",
            format!("fn{get} get reached").as_str(),
            format!("fn{add} add reached").as_str()
        ]
    );
    // What each function's sites saw, in the order the lines come.
    assert_eq!(
        sites_under(&record, &format!("fn{get} get reached")),
        ["getfield field {\"x\", \"y\"}"]
    );
    assert_eq!(
        sites_under(&record, &format!("fn{add} add reached")),
        ["add operands {int, float} {int, float}"]
    );
    let top = sites_under(&record, "fn0 - started");
    let count = |want: &str| top.iter().filter(|s| **s == want).count();
    // Both pulls need no closure: each is called by its index, and the
    // site holds its callee as a `call`'s does.
    assert_eq!(count(&format!("callf call fn{get}")), 1, "{top:#?}");
    assert_eq!(count(&format!("callf call fn{add}")), 2, "{top:#?}");
    assert_eq!(count("getindex operands {list} {int}"), 1, "{top:#?}");
    let methods: Vec<&&str> = top.iter().filter(|s| s.starts_with("callm ")).collect();
    assert_eq!(methods.len(), 1, "{top:#?}");
    assert!(methods[0].starts_with("callm method {list} 2:"), "{top:#?}");
    assert!(!record.iter().any(|l| l.contains("more")), "{record:#?}");

    // One function alone, one without a record, and one the module has not.
    let header = record[0].clone();
    let alone = |function: &str| {
        let args = ["__feedback", "--function", function, "sites.cig"];
        let ran = cig_with("sites.cig", SITES, &args);
        assert_eq!(ran.out.status.code(), Some(0), "{:?}", ran.out);
        record_after(&ran, &run)
    };
    assert_eq!(
        alone(&add.to_string())[..2],
        [header.clone(), format!("fn{add} add reached")]
    );
    assert_eq!(alone(&add.to_string()).len(), 3);
    let never = alone(&(add + 1).to_string());
    assert_eq!(
        never,
        [header.clone(), format!("fn{} never no record", add + 1)]
    );
    assert_eq!(alone("99"), [header, "fn99 no such function".to_string()]);
}

#[test]
fn the_feedback_command_records_for_the_steps_it_is_given() {
    let script = "bench/compute/closures.cig";
    let run = cig_on(script, &["run", "--engine", "vm", "closures.cig"]);
    assert!(run.out.status.success(), "{:?}", run.out);
    let feedback = cig_on(script, &["__feedback", "--steps", "5", "closures.cig"]);
    assert_eq!(feedback.out.status.code(), Some(0), "{:?}", feedback.out);
    let record = record_after(&feedback, &run);
    assert_eq!(record[0], "feedback: recordings=1 steps=5");
    assert_eq!(record[1], "fn0 - started");
    // Five steps reach the first call of `counter` and no call of the
    // closure it returns, which the whole run reaches.
    let heads = |record: &[String]| record.iter().filter(|l| l.starts_with("fn")).count();
    assert_eq!(heads(&record), 2, "{record:#?}");
    let whole = cig_on(script, &["__feedback", "--steps", "0", "closures.cig"]);
    let whole = record_after(&whole, &run);
    assert_eq!(whole[0], "feedback: recordings=1 steps=all");
    assert_eq!(heads(&whole), 3, "{whole:#?}");
}

#[test]
fn the_feedback_command_says_when_the_run_was_not_on_the_vm() {
    // The lowering declines this script (it reads a name before its
    // declaration has run), so `--engine vm` runs it on the tree-walker.
    let script = "tests/walker/resolve-shadow.cig";
    let run = cig_on(script, &["run", "--engine", "vm", "resolve-shadow.cig"]);
    let feedback = cig_on(script, &["__feedback", "resolve-shadow.cig"]);
    assert_eq!(feedback.out.status.code(), run.out.status.code());
    assert!(!run.stdout().is_empty());
    assert_eq!(
        record_after(&feedback, &run),
        ["feedback: the run was not on the VM"]
    );
    assert_eq!(feedback.stderr(), run.stderr());
    // The run's record names the tree-walker, as that run's does.
    let engines = feedback.tin.engines();
    assert_eq!(engines.len(), 1, "{engines:?}");
    assert_eq!(engines[0]["engine"], "tree");
    assert_eq!(engines, run.tin.engines());
}

#[test]
fn the_feedback_command_is_hidden() {
    let help = cig_with("unused.cig", "", &["--help"]);
    assert_eq!(help.out.status.code(), Some(0), "{:?}", help.out);
    assert!(help.stdout().contains("run"), "{:?}", help.out);
    for text in [help.stdout(), help.stderr()] {
        assert!(!text.contains("__feedback"), "{text}");
        assert!(!text.to_lowercase().contains("feedback"), "{text}");
    }
    // And `cig run` has no flag of it.
    let run_help = cig_with("unused.cig", "", &["run", "--help"]);
    assert_eq!(run_help.out.status.code(), Some(0), "{:?}", run_help.out);
    assert!(!run_help.stdout().to_lowercase().contains("feedback"));
}

// ----- the command is about this cig's VM: it hands the run to no other cig -----

#[test]
fn the_feedback_command_refuses_another_engine_and_a_trial() {
    let hello = "bench/compute/hello.cig";
    let refused: [(&[&str], &str); 3] = [
        (
            &["__feedback", "--engine", "tree", "hello.cig"],
            "--engine tree",
        ),
        (
            &["__feedback", "--engine", "auto", "hello.cig"],
            "--engine auto",
        ),
        (&["__feedback", "--trial", "hello.cig"], "--trial"),
    ];
    for (args, word) in refused {
        let ran = cig_on(hello, args);
        let stderr = ran.stderr();
        assert_eq!(ran.out.status.code(), Some(3), "{word}: {:?}", ran.out);
        assert!(stderr.contains("error[E800 usage]:"), "{word}: {stderr}");
        assert!(stderr.contains("cig __feedback"), "{word}: {stderr}");
        assert!(stderr.contains(word), "{word}: {stderr}");
        // Refused before anything ran: no output, and no run in the tin.
        assert_eq!(ran.stdout(), "", "{word}");
        assert!(ran.tin.engines().is_empty(), "{word}");
    }
    // What the command does anyway may be said.
    let said = ["__feedback", "--engine", "vm", "--no-trial", "hello.cig"];
    let ran = cig_on(hello, &said);
    assert_eq!(ran.out.status.code(), Some(0), "{:?}", ran.out);
    let stdout = ran.stdout();
    let record = stdout.strip_prefix("hello\n").expect("the script's line");
    assert!(
        record.starts_with("feedback: recordings=1 steps=all\nfn0 - started\n"),
        "{stdout}"
    );
}

/// Another `cig ARGS` in the folder and the tin of `ran`, set up as
/// `cig_with` sets one up, and reading a journal written here by hand.
fn cig_in(ran: &Ran, args: &[&str]) -> Command {
    let (cwd, dir) = (ran.cwd.path(), ran.tin.dir.path());
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_cig"));
    cmd.args(args)
        .current_dir(cwd)
        .env("HOME", cwd)
        .env("CIGSCRIPT_HOME", ran.tin.home())
        .env("CIG_KEYS_DIR", dir.join("keys"))
        .env("XDG_CONFIG_HOME", dir.join("config"))
        .env("XDG_DATA_HOME", dir.join("data"))
        .env("XDG_STATE_HOME", dir.join("state"))
        .env("XDG_CACHE_HOME", dir.join("cache"))
        .env("CIG_SEAL_KEY", "file")
        .env("CIG_DOCTOR", "0")
        .env("NO_COLOR", "1")
        .env("CIG_AUTO_LOWER", "off")
        .env("CIG_JOURNAL_ZST", "off")
        .env("CIG_BUDGET_SYNC", "1")
        .env("CIG_INTERNAL_TRACKER_DIR", dir.join("tracker"))
        .env("CIG_UPDATE_MANIFEST", dir.join("no-releases.json"))
        .env_remove("CI")
        .env_remove("CIG_ENGINE")
        .env_remove("CIG_INTERNAL_FEEDBACK")
        .env_remove("CIG_MAX_STEPS");
    cmd
}

/// What `cig ARGS` in the folder and the tin of `ran` printed, and how it ended.
#[cfg(unix)]
fn ran_in(ran: &Ran, args: &[&str]) -> (Option<i32>, String, String) {
    let out = cig_in(ran, args).output().expect("cig starts");
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

/// The shelf of `ran`'s tin as a trial needs it for `script`: a fake cig
/// of `version` that hands back `plan` for a dry run and names itself and
/// its arguments for a real one, and a good run of the script on that
/// version in the tin's history.
#[cfg(unix)]
fn shelve_last_good(ran: &Ran, script: &str, version: &str, plan: &str) {
    use std::os::unix::fs::PermissionsExt;
    let plan_path = ran.cwd.path().join("plan.json");
    fs::write(&plan_path, plan).expect("write the plan");
    let shelf = ran.tin.home().join("humidor").join(version);
    fs::create_dir_all(&shelf).expect("the shelf");
    let fake = shelf.join("cig");
    let text = format!(
        "#!/bin/sh\ncase \"$*\" in\n  *--dry-run*) cat \"{}\" ;;\n  *) echo \"fake cig {version} ran it: $*\" ;;\nesac\n",
        plan_path.display()
    );
    fs::write(&fake, text).expect("write the fake cig");
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).expect("chmod");
    let sha = cigscript::burn::journal::sha256_file(&ran.cwd.path().join(script)).expect("sha");
    let id = format!("20990101T000000-{}", &sha[..6]);
    let dir = ran.tin.home().join("runs").join(&id);
    fs::create_dir_all(dir.join("snapshots")).expect("the run's folder");
    let run = serde_json::json!({"id": id, "format": 1, "version": version, "script": script,
        "script_sha256": sha, "args": [], "cwd": "", "mode": "run",
        "started": "2099-01-01T00:00:00.000Z", "finished": "2099-01-01T00:00:01.000Z",
        "status": "ok", "burns": 1, "irreversible": 0});
    fs::write(dir.join("run.json"), run.to_string()).expect("write the run");
    fs::write(dir.join("journal.jsonl"), "{\"format\":1}\n").expect("write the journal");
}

/// A script with a last good version on the shelf is trialed by `cig run`
/// and handed to that version when the plans differ, or when it fails here
/// after burns that all came back. `cig __feedback` does neither: an older
/// cig has no such command, and the record is of this cig's VM.
#[cfg(unix)]
#[test]
fn the_feedback_command_never_hands_the_run_to_the_last_good_cig() {
    // Plans that differ: `cig run` hands the run over before it starts.
    let script = "burn { fs.write_text(\"out.txt\", \"made\") }\nexhale \"done\"\n";
    let dry = cig_with("s.cig", script, &["--json", "run", "--dry-run", "s.cig"]);
    assert!(dry.out.status.success(), "{:?}", dry.out);
    let plan = dry.stdout();
    assert!(plan.contains("write "), "{plan}");
    let other = plan.replace("write ", "write elsewhere/");
    shelve_last_good(&dry, "s.cig", "1.0.0", &other);
    let (code, stdout, stderr) = ran_in(&dry, &["run", "s.cig"]);
    assert_eq!(code, Some(0), "{stderr}");
    assert_eq!(stdout, "fake cig 1.0.0 ran it: run s.cig\n", "{stderr}");
    assert!(stderr.contains("running on cig 1.0.0"), "{stderr}");
    let (code, stdout, stderr) = ran_in(&dry, &["__feedback", "s.cig"]);
    assert_eq!(code, Some(0), "{stdout}{stderr}");
    assert!(
        stdout.starts_with("done\nfeedback: recordings=1 steps=all\nfn0 - started\n"),
        "{stdout}{stderr}"
    );
    assert!(!stdout.contains("fake cig"), "{stdout}");
    assert!(!stderr.contains("trial:"), "{stderr}");
    let made = fs::read_to_string(dry.cwd.path().join("out.txt")).ok();
    assert_eq!(made.as_deref(), Some("made"));

    // The same plan, and a run that fails here after a burn that comes
    // back: `cig run` rolls back and tries the last good version.
    let script = "burn { fs.write_text(\"a.txt\", \"1\") }\nroll t = [1, 2][0]\ncough \"boom\"\n";
    let dry = cig_with("f.cig", script, &["--json", "run", "--dry-run", "f.cig"]);
    shelve_last_good(&dry, "f.cig", "1.0.0", &dry.stdout());
    let (code, stdout, stderr) = ran_in(&dry, &["run", "f.cig"]);
    assert_eq!(code, Some(0), "{stderr}");
    assert_eq!(stdout, "fake cig 1.0.0 ran it: run f.cig\n", "{stderr}");
    assert!(stderr.contains("trying cig 1.0.0"), "{stderr}");
    let (code, stdout, stderr) = ran_in(&dry, &["__feedback", "f.cig"]);
    assert_eq!(code, Some(1), "{stdout}{stderr}");
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(
        lines[..2],
        ["feedback: recordings=1 steps=all", "fn0 - started"],
        "{stdout}{stderr}"
    );
    let indexed = lines
        .iter()
        .filter(|l| l.ends_with(" getindex operands {list} {int}"));
    assert_eq!(indexed.count(), 1, "{stdout}");
    assert!(!stdout.contains("fake cig"), "{stdout}");
    assert!(stderr.contains("boom"), "{stderr}");
    assert!(!stderr.contains("trial:"), "{stderr}");
    assert!(!stderr.contains("cig 1.0.0"), "{stderr}");
    assert!(!dry.cwd.path().join("a.txt").exists(), "rolled back");
}

/// A record that cannot be written is said on standard error and changes
/// nothing of the run.
#[cfg(target_os = "linux")]
#[test]
fn the_feedback_command_warns_when_its_record_cannot_be_written() {
    let quiet = cig_with("q.cig", "roll q = 1\n", &["__feedback", "q.cig"]);
    assert_eq!(quiet.out.status.code(), Some(0), "{:?}", quiet.out);
    assert_eq!(quiet.stderr(), "");
    let full = fs::File::options()
        .write(true)
        .open("/dev/full")
        .expect("/dev/full opens");
    let out = cig_in(&quiet, &["__feedback", "q.cig"])
        .stdout(full)
        .output()
        .expect("cig starts");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{stderr}");
    let lines: Vec<&str> = stderr.lines().collect();
    assert_eq!(lines.len(), 1, "{stderr}");
    assert!(
        lines[0].starts_with("warning: could not write the feedback record: "),
        "{stderr}"
    );
}

/// A reader that went away is not an error: nothing is said, as for a
/// script's own output.
#[cfg(unix)]
#[test]
fn the_feedback_command_is_quiet_when_its_reader_has_gone() {
    let quiet = cig_with("q.cig", "roll q = 1\n", &["__feedback", "q.cig"]);
    assert_eq!(quiet.out.status.code(), Some(0), "{:?}", quiet.out);
    let (reader, writer) = std::os::unix::net::UnixStream::pair().expect("a pair");
    drop(reader);
    let out = cig_in(&quiet, &["__feedback", "q.cig"])
        .stdout(std::os::fd::OwnedFd::from(writer))
        .output()
        .expect("cig starts");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{stderr}");
    assert_eq!(stderr, "");
}

// ----- `--profile FILE`: the records as a profile, in `cig_native::profile`'s bytes -----

/// A script with a site of each kind a profile keeps: arithmetic on ints
/// and on floats, a field read of maps of two shapes and one of maps of
/// three, a field written to a map with no key, calls of the script's
/// functions and one of a builtin alone, an index and a method call.
const KINDS: &str = "pull get(m) {\n  snuff m.y\n}\npull wide(m) {\n  snuff m.k\n}\npull add(a, b) {\n  snuff a + b\n}\npull apply(f, x) {\n  snuff f(x)\n}\npull never(a) {\n  snuff a - 1\n}\nroll xs = [1, 2, 3]\nroll t = get({x: 1, y: 2}) + get({y: 3})\nroll s = wide({k: 1}) + wide({j: 1, k: 2}) + wide({i: 1, j: 2, k: 3})\nroll u = add(1, 2)\nroll v = add(1.5, 2.5)\nroll w = xs[1]\nxs.push(4)\nroll e = {}\ne.q = apply(len, xs)\nexhale t + s + u + w\n";

/// `text` as `name`, run once on the VM in a new folder and a new tin,
/// which keeps its module there: the next run in them opens that module.
fn kept(name: &str, text: &str) -> Ran {
    cig_with(name, text, &["run", "--engine", "vm", name])
}

/// `cig ARGS` in the folder and the tin of `ran`: how it ended, and what
/// it printed and said.
fn then(ran: &Ran, args: &[&str]) -> (Option<i32>, String, String) {
    let out = cig_in(ran, args).output().expect("cig starts");
    (
        out.status.code(),
        String::from_utf8(out.stdout).expect("utf-8"),
        normal(&String::from_utf8_lossy(&out.stderr), ran.cwd.path()),
    )
}

/// The profile in the file `name` of `ran`'s folder, read back.
fn profile_in(ran: &Ran, name: &str) -> Profile {
    let bytes = fs::read(ran.cwd.path().join(name)).expect("the profile's file reads");
    Profile::from_bytes(&bytes).unwrap_or_else(|refused| panic!("not a profile: {refused}"))
}

/// The files of `ran`'s folder, by name, in order.
fn files_of(ran: &Ran) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(ran.cwd.path())
        .expect("the folder reads")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .collect();
    names.sort();
    names
}

/// A shape as a record prints it: its keys, each as a string literal,
/// between braces.
fn shape_text(keys: &[String]) -> String {
    let keys: Vec<String> = keys.iter().map(|key| format!("{key:?}")).collect();
    format!("{{{}}}", keys.join(", "))
}

/// How the lists lay that a site met, as it stands behind what else it holds.
fn how(lists: Lists) -> String {
    match lists.is_empty() {
        true => String::new(),
        false => format!(" lists {lists}"),
    }
}

/// A profile as `cig __feedback` prints a record, without what a profile
/// does not keep: `fn<index>` for a function, and under it `  <pc> <what
/// the site holds>` for a site, a method call without its slot. A
/// field's shapes come in the profile's order.
fn printed(profile: &Profile) -> Vec<String> {
    let mut lines = Vec::new();
    for function in &profile.functions {
        lines.push(format!("fn{}", function.index));
        for site in &function.sites {
            let holds = match &site.seen {
                profile::Seen::Operands { left, right, lists } => {
                    format!("operands {left} {right}{}", how(*lists))
                }
                profile::Seen::Field { shapes, more } => {
                    let mut text = String::from("field");
                    for shape in shapes {
                        text.push(' ');
                        text.push_str(&shape_text(shape));
                    }
                    if *more {
                        text.push_str(" more");
                    }
                    text
                }
                profile::Seen::Call { callees, more } => {
                    let named: Vec<String> = callees.iter().map(|i| format!("fn{i}")).collect();
                    let callees = match named.is_empty() {
                        true => "-".to_string(),
                        false => named.join(" "),
                    };
                    format!("call {callees}{}", if *more { " more" } else { "" })
                }
                profile::Seen::Method { receiver, lists } => {
                    format!("method {receiver}{}", how(*lists))
                }
            };
            lines.push(format!("  {} {holds}", site.pc));
        }
    }
    lines
}

/// The shapes a printed field site lists, each as its keys. The keys of
/// the scripts here hold no quote, brace or comma.
fn shapes_of(mut holds: &str) -> (Vec<Vec<String>>, bool) {
    let mut shapes = Vec::new();
    while let Some(rest) = holds.strip_prefix(" {") {
        let (inside, rest) = rest.split_once('}').expect("a shape's closing brace");
        let keys = inside
            .split(", ")
            .filter(|key| !key.is_empty() || inside == "\"\"");
        shapes.push(
            keys.map(|key| key.trim_matches('"').to_string())
                .collect::<Vec<String>>(),
        );
        holds = rest;
    }
    assert!(holds.is_empty() || holds == " more", "{holds:?}");
    (shapes, holds == " more")
}

/// A printed record's lines after its first, with what a profile does not
/// keep taken out, as [`printed`] writes a profile: a function without its
/// label and without where the run's recording began, a site without its
/// mnemonic, a method call without its slot, and a field's shapes in
/// ascending order, which is the profile's.
fn kept_of(record: &[String]) -> Vec<String> {
    let mut lines = Vec::new();
    for line in record {
        let Some(site) = line.strip_prefix("  ") else {
            let index = line.split(' ').next().expect("fn<i>");
            lines.push(index.to_string());
            continue;
        };
        let mut words = site.splitn(3, ' ');
        let (pc, _mnemonic) = (words.next().expect("a pc"), words.next());
        let holds = words.next().expect("what the site holds");
        let holds = if let Some(shapes) = holds.strip_prefix("field") {
            let (mut shapes, more) = shapes_of(shapes);
            shapes.sort();
            let shapes: Vec<String> = shapes.iter().map(|keys| shape_text(keys)).collect();
            let mut text = String::from("field");
            for shape in shapes {
                text.push(' ');
                text.push_str(&shape);
            }
            text + if more { " more" } else { "" }
        } else if holds.starts_with("method ") {
            // (How the lists lay is behind the slot, and a profile has it.)
            let (holds, lists) = match holds.split_once(" lists ") {
                Some((holds, how)) => (holds, format!(" lists {how}")),
                None => (holds, String::new()),
            };
            let (set, _slot) = holds.rsplit_once(' ').expect("a slot");
            format!("{set}{lists}")
        } else {
            holds.to_string()
        };
        lines.push(format!("  {pc} {holds}"));
    }
    lines
}

#[test]
fn the_feedback_command_writes_the_record_it_prints_as_a_profile() {
    let run = kept("kinds.cig", KINDS);
    assert_eq!(run.stdout(), "16\n", "{:?}", run.out);
    // A file that was there is replaced whole.
    fs::write(run.cwd.path().join("kinds.prof"), b"an older file").expect("write");
    let args = ["__feedback", "--profile", "kinds.prof", "kinds.cig"];
    let (code, stdout, stderr) = then(&run, &args);
    assert_eq!(code, Some(0), "{stdout}{stderr}");
    assert_eq!(stderr, run.stderr());
    let record = record_in(&stdout, &run.stdout());
    assert_eq!(record[0], "feedback: recordings=1 steps=all");
    let made = profile_in(&run, "kinds.prof");
    // The header: this module, a run that took no samples, the whole run.
    let ast = cigscript::syntax::parse(KINDS).expect("parses");
    let Ok(module) = cigscript::lower::module_bytes(&ast, "") else {
        panic!("the script does not lower");
    };
    assert_eq!(Some(made.module), cig_bytecode::module_hash(&module));
    assert_eq!((made.quantum, made.window, made.warm), (0, 0, 0));
    // It is of this run and of no kept file: it was never judged, and
    // it names no maker. So it is already what a compiler is handed.
    assert_eq!(made.judged, profile::NOT_JUDGED);
    assert_eq!(made.maker, profile::NO_MAKER);
    assert_eq!(made.for_compiler(), made);
    // Every function and every site the record prints, and no other.
    assert_eq!(printed(&made), kept_of(&record[1..]), "{record:#?}");
    // No sample, and no native code under a recorded run: each function
    // is reached, with no state, no loop and no mark.
    for function in &made.functions {
        assert_eq!(function.bucket, profile::Bucket::Reached, "{function:?}");
        assert!(!function.settled && !function.marked(), "{function:?}");
        assert!(function.loops.is_empty(), "{function:?}");
    }
    // And what was printed held a site of each kind.
    let heads: Vec<&String> = record[1..].iter().filter(|l| !l.starts_with(' ')).collect();
    let labels: Vec<&str> = heads
        .iter()
        .map(|h| h.split(' ').nth(1).expect("label"))
        .collect();
    assert_eq!(labels, ["-", "get", "wide", "add", "apply"], "{heads:?}");
    assert_eq!(made.functions.len(), 5);
    let index = |n: usize| made.functions[n].index;
    let seen = |n: usize| -> Vec<&profile::Seen> {
        made.functions[n].sites.iter().map(|s| &s.seen).collect()
    };
    let keys = |shape: &[&str]| shape.iter().map(|k| k.to_string()).collect::<Vec<String>>();
    assert_eq!(
        seen(1),
        [&profile::Seen::Field {
            shapes: vec![keys(&["x", "y"]), keys(&["y"])],
            more: false
        }]
    );
    assert_eq!(
        seen(2),
        [&profile::Seen::Field {
            shapes: vec![keys(&["j", "k"]), keys(&["k"])],
            more: true
        }]
    );
    let both = TagSet::INT.join(TagSet::FLOAT);
    assert_eq!(
        seen(3),
        [&profile::Seen::Operands {
            left: both,
            right: both,
            lists: Lists::NONE
        }]
    );
    // A site that saw a builtin alone has no callee, and its mark.
    assert_eq!(
        seen(4),
        [&profile::Seen::Call {
            callees: Vec::new(),
            more: true
        }]
    );
    let top = seen(0);
    let calls = |of: usize| {
        let want = profile::Seen::Call {
            callees: vec![index(of)],
            more: false,
        };
        top.iter().filter(|s| ***s == want).count()
    };
    assert_eq!(
        (calls(1), calls(2), calls(3), calls(4)),
        (2, 3, 2, 1),
        "{top:#?}"
    );
    // The shape of a map with no key is a shape, with no key.
    let no_key = profile::Seen::Field {
        shapes: vec![Vec::new()],
        more: false,
    };
    assert_eq!(top.iter().filter(|s| ***s == no_key).count(), 1, "{top:#?}");
    let list = profile::Seen::Method {
        receiver: TagSet::LIST,
        lists: Lists::INTS,
    };
    assert_eq!(top.iter().filter(|s| ***s == list).count(), 1, "{top:#?}");
    let indexed = profile::Seen::Operands {
        left: TagSet::LIST,
        right: TagSet::INT,
        lists: Lists::INTS,
    };
    assert_eq!(
        top.iter().filter(|s| ***s == indexed).count(),
        1,
        "{top:#?}"
    );
    // Nothing is left beside the profile.
    assert_eq!(files_of(&run), ["kinds.cig", "kinds.prof"]);

    // `--function` chooses what is printed, and the profile is the run's.
    let alone = [
        "__feedback",
        "--function",
        "1",
        "--profile",
        "one.prof",
        "kinds.cig",
    ];
    let (code, stdout, stderr) = then(&run, &alone);
    assert_eq!(code, Some(0), "{stdout}{stderr}");
    assert_eq!(record_in(&stdout, &run.stdout()).len(), 3, "{stdout}");
    assert_eq!(profile_in(&run, "one.prof"), made);
}

#[test]
fn the_feedback_command_writes_the_steps_its_recording_lasted() {
    let script = fs::read_to_string(root().join("bench/compute/closures.cig")).expect("reads");
    let run = kept("closures.cig", &script);
    assert!(run.out.status.success(), "{:?}", run.out);
    let export = |steps: &[&str]| {
        let args = [
            &["__feedback", "--profile", "p.prof"],
            steps,
            &["closures.cig"],
        ]
        .concat();
        let (code, stdout, stderr) = then(&run, &args);
        assert_eq!(code, Some(0), "{stdout}{stderr}");
        let record = record_in(&stdout, &run.stdout());
        let made = profile_in(&run, "p.prof");
        assert_eq!(printed(&made), kept_of(&record[1..]), "{record:#?}");
        (record[0].clone(), made)
    };
    let (head, five) = export(&["--steps", "5"]);
    assert_eq!(head, "feedback: recordings=1 steps=5");
    assert_eq!(five.window, 5);
    assert_eq!(five.functions.len(), 2, "{five:?}");
    // A whole run says 0, with `--steps 0` and with none.
    let (head, whole) = export(&["--steps", "0"]);
    assert_eq!(head, "feedback: recordings=1 steps=all");
    assert_eq!(whole.window, 0);
    assert_eq!(whole.functions.len(), 3, "{whole:?}");
    let (head, unsaid) = export(&[]);
    assert_eq!(head, "feedback: recordings=1 steps=all");
    assert_eq!(unsaid, whole);
    assert_eq!((five.module, five.quantum, five.warm), (whole.module, 0, 0));
    // More steps than 32 bits count are said as they are: the whole run's
    // sites, under the steps the recording was given.
    let (head, long) = export(&["--steps", "5000000000"]);
    assert_eq!(head, "feedback: recordings=1 steps=5000000000");
    assert_eq!(long.window, 5_000_000_000);
    assert_eq!(long.functions, whole.functions);
}

/// The run that lowers a script holds its module as the lowering loaded it,
/// and a later run opens the bytes the tin kept: two loaders, which number
/// the functions and the pcs alike. So the first run's profile, named by
/// the hash of the bytes it lowered, is the second run's, byte for byte.
#[test]
fn the_feedback_command_writes_the_same_profile_on_the_run_that_lowers_the_script() {
    let read = |name: &str| fs::read_to_string(root().join(name)).expect("the script reads");
    let scripts = [
        ("kinds.cig", KINDS.to_string(), &[][..]),
        ("sites.cig", SITES.to_string(), &[][..]),
        ("closures.cig", read("bench/compute/closures.cig"), &[][..]),
        (
            "closures.cig",
            read("bench/compute/closures.cig"),
            &["--steps", "5"][..],
        ),
        (
            "trees.cig",
            read("bench/compute/trees.cig"),
            &["--steps", "3000"][..],
        ),
        (
            "richards.cig",
            read("bench/compute/richards.cig"),
            &["--steps", "3000"][..],
        ),
    ];
    for (name, text, steps) in scripts {
        let args =
            |file: &'static str| [&["__feedback", "--profile", file][..], steps, &[name]].concat();
        // The first run in a new tin lowers the script, and writes.
        let first = cig_with(name, &text, &args("first.prof"));
        assert!(first.out.status.success(), "{name}: {:?}", first.out);
        assert!(!first.stderr().contains("feedback profile"), "{name}");
        let (code, stdout, stderr) = then(&first, &args("second.prof"));
        assert_eq!(code, first.out.status.code(), "{name}: {stderr}");
        // The two printed the same record, and each run's module came from
        // where it is said to: lowered here, then kept and opened.
        assert_eq!(stdout, first.stdout(), "{name}");
        let mut from: Vec<String> = first
            .tin
            .engines()
            .iter()
            .map(|engine| engine["module"].as_str().unwrap_or("-").to_string())
            .collect();
        from.sort();
        assert_eq!(from, ["cached", "lowered"], "{name}");
        // One profile, byte for byte, with a site in it.
        let bytes = |file: &str| fs::read(first.cwd.path().join(file)).expect("the file reads");
        assert_eq!(
            bytes("first.prof"),
            bytes("second.prof"),
            "{name} {steps:?}"
        );
        let made = profile_in(&first, "first.prof");
        assert!(made.functions.iter().any(|f| !f.sites.is_empty()), "{name}");
        // The hash is the one in the header of the module's bytes.
        let ast = cigscript::syntax::parse(&text).expect("parses");
        let Ok(module) = cigscript::lower::module_bytes(&ast, "") else {
            panic!("{name} does not lower");
        };
        assert_eq!(
            Some(made.module),
            cig_bytecode::module_hash(&module),
            "{name}"
        );
        let mut files = ["first.prof", name, "second.prof"];
        files.sort_unstable();
        assert_eq!(files_of(&first), files, "{name}");
    }
}

#[test]
fn the_feedback_command_leaves_out_a_shape_the_profile_cannot_hold() {
    // A script can write a key that is empty and one longer than a profile
    // holds. The record holds such a shape and prints it; the profile
    // leaves it out and marks the site, which then says no more than the
    // run saw.
    let long = "k".repeat(profile::MAX_KEY + 1);
    let script = format!(
        "pull get(m) {{\n  snuff m.y\n}}\npull far(m) {{\n  snuff m.y\n}}\nroll a = get({{x: 1, y: 2}}) + get({{\"\": 1, y: 2}})\nroll b = far({{\"{long}\": 1, y: 2}})\nexhale a + b\n"
    );
    let run = kept("keys.cig", &script);
    assert_eq!(run.stdout(), "6\n", "{:?}", run.out);
    let args = ["__feedback", "--profile", "keys.prof", "keys.cig"];
    let (code, stdout, stderr) = then(&run, &args);
    assert_eq!(code, Some(0), "{stdout}{stderr}");
    assert_eq!(stderr, "");
    let record = record_in(&stdout, &run.stdout());
    let fields: Vec<&str> = record
        .iter()
        .filter_map(|l| l.split_once(" getfield "))
        .map(|(_, holds)| holds)
        .collect();
    let far = format!("field {{\"{long}\", \"y\"}}");
    assert_eq!(fields, ["field {\"x\", \"y\"} {\"\", \"y\"}", far.as_str()]);
    let made = profile_in(&run, "keys.prof");
    let fields: Vec<&profile::Seen> = made
        .functions
        .iter()
        .flat_map(|f| &f.sites)
        .map(|s| &s.seen)
        .filter(|s| matches!(s, profile::Seen::Field { .. }))
        .collect();
    assert_eq!(
        fields,
        [
            &profile::Seen::Field {
                shapes: vec![vec!["x".to_string(), "y".to_string()]],
                more: true
            },
            &profile::Seen::Field {
                shapes: Vec::new(),
                more: true
            }
        ]
    );
    // Every other line of the record is the profile's, as it is.
    let other = |lines: Vec<String>| -> Vec<String> {
        let kept = lines.into_iter().filter(|l| !l.contains(" field"));
        kept.collect()
    };
    let printed_record: Vec<String> = record[1..]
        .iter()
        .filter(|l| !l.contains(" getfield "))
        .cloned()
        .collect();
    assert_eq!(other(printed(&made)), kept_of(&printed_record));
}

#[test]
fn the_feedback_command_writes_the_profile_of_a_run_that_fails() {
    let script = "pull half(n) {\n  snuff n / 2\n}\nroll t = half([4, 2][0])\ncough \"boom\"\nroll u = half(1.5)\n";
    let run = kept("fails.cig", script);
    assert_eq!(run.out.status.code(), Some(1), "{:?}", run.out);
    let args = ["__feedback", "--profile", "fails.prof", "fails.cig"];
    let (code, stdout, stderr) = then(&run, &args);
    // The run's own end: its status and its error, and nothing of the profile.
    assert_eq!(code, Some(1), "{stdout}{stderr}");
    assert_eq!(stderr, run.stderr());
    assert!(stderr.contains("boom"), "{stderr}");
    // The profile is of the steps the run ran: the record it printed.
    let record = record_in(&stdout, &run.stdout());
    assert_eq!(record[0], "feedback: recordings=1 steps=all");
    let made = profile_in(&run, "fails.prof");
    assert_eq!(printed(&made), kept_of(&record[1..]), "{record:#?}");
    assert_eq!(made.functions.len(), 2, "{made:?}");
    let halved: Vec<&profile::Seen> = made.functions[1].sites.iter().map(|s| &s.seen).collect();
    assert_eq!(
        halved,
        [&profile::Seen::Operands {
            left: TagSet::INT,
            right: TagSet::INT,
            lists: Lists::NONE
        }]
    );
    assert_eq!(files_of(&run), ["fails.cig", "fails.prof"]);
}

#[test]
fn the_feedback_command_says_when_it_writes_no_profile() {
    let said = |stderr: &str, own: &str| -> Vec<String> {
        let rest = stderr.strip_prefix(own);
        let rest = rest.unwrap_or_else(|| panic!("{stderr:?} does not start with {own:?}"));
        rest.lines().map(str::to_string).collect()
    };
    let q = kept("q.cig", "roll q = 1 + 2\nexhale q\n");
    assert_eq!(q.out.status.code(), Some(0), "{:?}", q.out);
    let first = ["__feedback", "--profile", "q.prof", "q.cig"];
    let (code, stdout, stderr) = then(&q, &first);
    assert_eq!((code, stderr.as_str()), (Some(0), ""), "{stdout}");
    assert_eq!(profile_in(&q, "q.prof").functions.len(), 1);

    // A file that cannot be made: the folder it would lie in is not there.
    let nowhere = ["__feedback", "--profile", "none/q.prof", "q.cig"];
    let (code, stdout, stderr) = then(&q, &nowhere);
    assert_eq!(code, Some(1), "{stdout}{stderr}");
    assert!(stdout.starts_with("3\nfeedback: recordings=1 "), "{stdout}");
    let lines = said(&stderr, "");
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(
        lines[0].starts_with("error: could not write the feedback profile to none/q.prof: "),
        "{lines:?}"
    );
    // And one that cannot replace what is there: a folder. Nothing is left
    // of the try.
    fs::create_dir(q.cwd.path().join("held")).expect("a folder");
    let folder = ["__feedback", "--profile", "held", "q.cig"];
    let (code, stdout, stderr) = then(&q, &folder);
    assert_eq!(code, Some(1), "{stdout}{stderr}");
    let lines = said(&stderr, "");
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(
        lines[0].starts_with("error: could not write the feedback profile to held: "),
        "{lines:?}"
    );
    assert_eq!(files_of(&q), ["held", "q.cig", "q.prof"]);
    assert_eq!(profile_in(&q, "q.prof").functions.len(), 1);

    // A run that ends with a status of its own keeps it, written or not.
    let leaves = kept("leaves.cig", "roll q = 1 + 2\nexit(7)\n");
    assert_eq!(leaves.out.status.code(), Some(7), "{:?}", leaves.out);
    let unwritten = ["__feedback", "--profile", "none/l.prof", "leaves.cig"];
    let (code, _, stderr) = then(&leaves, &unwritten);
    assert_eq!(code, Some(7), "{stderr}");
    assert!(
        stderr.contains("error: could not write the feedback profile to none/l.prof: "),
        "{stderr}"
    );
    let written = ["__feedback", "--profile", "l.prof", "leaves.cig"];
    let (code, _, stderr) = then(&leaves, &written);
    assert_eq!(code, Some(7), "{stderr}");
    assert!(!stderr.contains("feedback profile"), "{stderr}");
    assert_eq!(profile_in(&leaves, "l.prof").functions.len(), 1);

    // A run that was not on the VM has no record, and no profile.
    let script = fs::read_to_string(root().join("tests/walker/resolve-shadow.cig")).expect("reads");
    let walked = kept("shadow.cig", &script);
    let args = ["__feedback", "--profile", "shadow.prof", "shadow.cig"];
    let (code, stdout, stderr) = then(&walked, &args);
    let own = walked.out.status.code();
    assert_eq!(code, if own == Some(0) { Some(1) } else { own }, "{stderr}");
    assert!(
        stdout.ends_with("feedback: the run was not on the VM\n"),
        "{stdout}"
    );
    assert_eq!(
        said(&stderr, &walked.stderr()),
        ["error: no feedback profile is written to shadow.prof: the run was not on the VM"]
    );
    assert_eq!(files_of(&walked), ["shadow.cig"]);
}

#[test]
fn the_feedback_command_refuses_a_profile_that_names_no_file() {
    for path in ["..", "sub/.."] {
        let args = ["__feedback", "--profile", path, "hello.cig"];
        let ran = cig_on("bench/compute/hello.cig", &args);
        let stderr = ran.stderr();
        assert_eq!(ran.out.status.code(), Some(3), "{path}: {:?}", ran.out);
        assert!(stderr.contains("error[E800 usage]:"), "{path}: {stderr}");
        assert!(stderr.contains("cig __feedback"), "{path}: {stderr}");
        assert!(stderr.contains(&format!("`--profile {path}`")), "{stderr}");
        // Refused before anything ran: no output, and no run in the tin.
        assert_eq!(ran.stdout(), "", "{path}");
        assert!(ran.tin.engines().is_empty(), "{path}");
        assert_eq!(files_of(&ran), ["hello.cig"], "{path}");
    }
}

// ----- `cig __feedback --kept`: the kept profile, printed ------------------

/// The file the helper below reads an exported profile from.
const KEPT_VAR: &str = "CIG_TEST_FEEDBACK_KEPT";

/// The maker the helper's marks are of.
const KEPT_MAKER: [u8; 32] = [0x4D; 32];

/// Not a test of its own: the test below runs it as a child, in a tin.
/// It reads the profile a `cig __feedback --profile` wrote, gives it what
/// an ordinary run and a warmed one add (a bucket, a settling, a loop, and
/// under a trusted compiler a lost build, a left and a closed point), and
/// keeps it.
#[test]
#[ignore = "a helper the test beside it runs as a child, in its tin"]
fn helper_keep() {
    use cigscript::burn::{nativecache, profiles};
    let Some(file) = std::env::var_os(KEPT_VAR) else {
        return;
    };
    let bytes = fs::read(file).expect("the exported profile");
    let mut found = Profile::from_bytes(&bytes).expect("a profile");
    let compiler = std::env::current_exe().expect("this test binary");
    let mark = nativecache::Mark::of(&compiler).expect("its mark");
    nativecache::trust(&KEPT_MAKER, mark, &compiler).expect("trusts");
    found.maker = KEPT_MAKER;
    let (first_pc, last_pc) = {
        let sites = &found.functions[0].sites;
        (sites[0].pc, sites[sites.len() - 1].pc)
    };
    found.functions[0].loops = vec![profile::Loop {
        pc: first_pc,
        bucket: 3,
    }];
    let get = &mut found.functions[1];
    get.bucket = profile::Bucket::Samples(5);
    get.settled = true;
    get.lost = 2;
    let pc = get.sites[0].pc;
    get.left = vec![profile::Left { pc, count: 7 }];
    get.closed = vec![pc, pc + 1000];
    found.functions[0].closed = vec![last_pc];
    assert_eq!(
        profiles::keep(&found).expect("kept"),
        profiles::Kept::Written
    );
    // A function is written settled by the keep that adds no site to
    // the file: the second of the same.
    let settled = |module: &[u8; 32]| profiles::read(module).expect("kept").functions[1].settled;
    assert!(!settled(&found.module));
    assert_eq!(
        profiles::keep(&found).expect("kept"),
        profiles::Kept::Written
    );
    assert!(settled(&found.module));
}

#[test]
fn the_feedback_command_prints_the_kept_profile_of_a_scripts_module() {
    let run = kept("kinds.cig", KINDS);
    assert_eq!(run.stdout(), "16\n", "{:?}", run.out);
    let runs_before = run.tin.engines().len();
    // Nothing is kept yet: one line, and no failure.
    let (code, stdout, stderr) = then(&run, &["__feedback", "--kept", "kinds.cig"]);
    assert_eq!(
        (code, stdout.as_str(), stderr.as_str()),
        (Some(0), "kept: none\n", "")
    );

    // A profile of the module, from a recorded run, kept by the helper
    // with what ordinary runs add to one.
    let args = ["__feedback", "--profile", "kinds.prof", "kinds.cig"];
    let (code, stdout, _) = then(&run, &args);
    assert_eq!(code, Some(0));
    let record = record_in(&stdout, &run.stdout());
    let export = profile_in(&run, "kinds.prof");
    let helper = Command::new(std::env::current_exe().expect("this test binary"))
        .args(["--ignored", "--exact", "helper_keep"])
        .env("CIGSCRIPT_HOME", run.tin.home())
        .env("CIG_KEYS_DIR", run.tin.dir.path().join("keys"))
        .env("CIG_SEAL_KEY", "file")
        .env(KEPT_VAR, run.cwd.path().join("kinds.prof"))
        .output()
        .expect("run the helper");
    let said = String::from_utf8_lossy(&helper.stdout);
    assert!(
        helper.status.success() && said.contains("1 passed"),
        "the helper did not keep:\n{said}\n{}",
        String::from_utf8_lossy(&helper.stderr)
    );
    let runs_kept = run.tin.engines().len();
    assert_eq!(runs_kept, runs_before + 1, "the recorded run, and no other");

    let (code, stdout, stderr) = then(&run, &["__feedback", "--kept", "kinds.cig"]);
    assert_eq!((code, stderr.as_str()), (Some(0), ""), "{stdout}");
    // It ran nothing: no line of the script's output, and no run's record.
    assert!(!stdout.contains("16\n"), "{stdout}");
    assert_eq!(run.tin.engines().len(), runs_kept);
    let lines: Vec<&str> = stdout.lines().collect();
    // The first line: the module, never judged, the maker, what the
    // buckets were measured with, and the profile's length.
    let kept_len = {
        let files: Vec<PathBuf> = fs::read_dir(run.tin.home().join("tin/profiles"))
            .expect("the profiles' folder")
            .flatten()
            .flat_map(|shard| fs::read_dir(shard.path()).expect("a shard").flatten())
            .map(|file| file.path())
            .collect();
        assert_eq!(files.len(), 1, "{files:?}");
        fs::metadata(&files[0]).expect("the file").len() - 32
    };
    assert_eq!(
        lines[0],
        format!(
            "kept: module={} judged=- maker={} quantum=0 window=0 warm=0 bytes={kept_len}",
            hex(&export.module),
            hex(&KEPT_MAKER)
        )
    );
    // Each function's line: its index and its label as the record has
    // them, then its bucket and its state.
    let heads: Vec<&str> = lines[1..]
        .iter()
        .copied()
        .filter(|l| !l.starts_with(' '))
        .collect();
    assert_eq!(
        heads,
        [
            "fn0 - reached",
            "fn1 get samples=2^5 settled lost=2",
            "fn2 wide reached",
            "fn3 add reached",
            "fn4 apply reached"
        ]
    );
    let record_heads: Vec<String> = record[1..]
        .iter()
        .filter(|l| !l.starts_with(' '))
        .map(|l| l.rsplit_once(' ').expect("a state").0.to_string())
        .collect();
    let kept_heads: Vec<String> = heads
        .iter()
        .map(|l| l.splitn(3, ' ').take(2).collect::<Vec<&str>>().join(" "))
        .collect();
    assert_eq!(kept_heads, record_heads, "index and label, as the record's");
    // Each site's line is the record's own, pc and mnemonic and what it
    // holds, but for what a profile does not keep (a method's slot) and
    // the order of a field's shapes. The lines of the three other kinds
    // lie where their pc and kind put them.
    let sites_of = |all: &[&str]| -> Vec<String> {
        all.iter()
            .filter(|l| l.starts_with(' '))
            .filter(|l| {
                let holds = l.trim_start().splitn(3, ' ').nth(2).unwrap_or("");
                !(holds.starts_with("loop ") || holds.starts_with("left ") || holds == "closed")
            })
            .map(|l| l.to_string())
            .collect()
    };
    // A line as its mnemonic and what `kept_of` leaves of the rest: of
    // the record's, which takes the slot and sorts the shapes; the kept
    // profile's has neither to lose.
    let normal = |line: &str, of_the_record: bool| -> String {
        let mut words = line.trim_start().splitn(3, ' ');
        let (pc, mnemonic) = (words.next().expect("pc"), words.next().expect("mnemonic"));
        let holds = words.next().expect("holds");
        match of_the_record {
            true => {
                let kept = kept_of(&[format!("  {pc} {mnemonic} {holds}")]);
                format!("{mnemonic} {}", kept[0])
            }
            false => format!("{mnemonic}   {pc} {holds}"),
        }
    };
    let record_lines: Vec<&str> = record[1..].iter().map(String::as_str).collect();
    let want: Vec<String> = sites_of(&record_lines)
        .iter()
        .map(|l| normal(l, true))
        .collect();
    let got: Vec<String> = sites_of(&lines[1..])
        .iter()
        .map(|l| normal(l, false))
        .collect();
    assert_eq!(got, want);
    assert!(
        got.iter().all(|l| !l.starts_with("- ")),
        "a pc with no mnemonic: {got:?}"
    );
    // The other three kinds, in the top level and in `get`.
    let top = &export.functions[0].sites;
    let (first, last) = (top[0].pc, top[top.len() - 1].pc);
    let get_pc = export.functions[1].sites[0].pc;
    let under = |head: &str| -> Vec<&str> {
        let at = lines.iter().position(|l| *l == head).expect("its line");
        lines[at + 1..]
            .iter()
            .copied()
            .take_while(|l| l.starts_with(' '))
            .collect()
    };
    let top_lines = under("fn0 - reached");
    assert!(
        top_lines[0].starts_with(&format!("  {first} ")),
        "{top_lines:?}"
    );
    assert!(
        top_lines[1].starts_with(&format!("  {first} ")) && top_lines[1].ends_with(" loop 2^3"),
        "the loop follows the site of its pc: {top_lines:?}"
    );
    let closed = top_lines.last().expect("a line");
    assert!(
        closed.starts_with(&format!("  {last} ")) && closed.ends_with(" closed"),
        "{top_lines:?}"
    );
    let get_lines = under("fn1 get samples=2^5 settled lost=2");
    assert_eq!(get_lines.len(), 4, "{get_lines:?}");
    assert!(get_lines[0].starts_with(&format!("  {get_pc} ")) && get_lines[0].contains(" field "));
    let mnemonic = get_lines[0].split(' ').nth(3).expect("a mnemonic");
    assert_eq!(get_lines[1], format!("  {get_pc} {mnemonic} left 7"));
    assert_eq!(get_lines[2], format!("  {get_pc} {mnemonic} closed"));
    // A pc the function does not have has no mnemonic.
    assert_eq!(get_lines[3], format!("  {} - closed", get_pc + 1000));

    // One function of it; one with no record; one the module has not.
    let (code, one, _) = then(
        &run,
        &["__feedback", "--kept", "--function", "1", "kinds.cig"],
    );
    assert_eq!(code, Some(0));
    let mut want = vec![lines[0], "fn1 get samples=2^5 settled lost=2"];
    want.extend(&get_lines);
    assert_eq!(one.lines().collect::<Vec<&str>>(), want);
    let (_, none, _) = then(
        &run,
        &["__feedback", "--kept", "--function", "5", "kinds.cig"],
    );
    assert_eq!(none.lines().nth(1), Some("fn5 never no record"));
    let (_, past, _) = then(
        &run,
        &["__feedback", "--kept", "--function", "99", "kinds.cig"],
    );
    assert_eq!(past.lines().nth(1), Some("fn99 no such function"));

    // Another text is another module, with no profile; and a script that
    // is not there ends as `cig run` ends on it.
    fs::write(run.cwd.path().join("other.cig"), "exhale 1\n").expect("write");
    let (code, stdout, _) = then(&run, &["__feedback", "--kept", "other.cig"]);
    assert_eq!((code, stdout.as_str()), (Some(0), "kept: none\n"));
    let (code, stdout, stderr) = then(&run, &["__feedback", "--kept", "not-there.cig"]);
    assert_eq!((code, stdout.as_str()), (Some(3), ""), "{stderr}");
    assert!(stderr.contains("E801"), "{stderr}");
    // It is a command of its own: it takes neither of the two options
    // that are about a run.
    for with in [["--steps", "5"], ["--profile", "x.prof"]] {
        let args = ["__feedback", "--kept", with[0], with[1], "kinds.cig"];
        let (code, stdout, stderr) = then(&run, &args);
        assert_eq!((code, stdout.as_str()), (Some(3), ""), "{stderr}");
        assert!(stderr.contains("--kept"), "{stderr}");
    }
    assert_eq!(run.tin.engines().len(), runs_kept, "none of these ran");
}

/// Bytes as hexadecimal digits.
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
