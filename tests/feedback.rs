// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! `cig __feedback`: the hidden command that runs a script on the VM with a
//! recording open from its first instruction and prints, after the script's
//! own output, what each function's sites saw
//! (`docs/decisions/0003-feedback-in-the-vm.md`). The run it makes is
//! `cig run --engine vm`'s; the text after it is what the records hold.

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
    let (all, own) = (feedback.stdout(), run.stdout());
    let record = all
        .strip_prefix(&own)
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
    assert_eq!(count(&format!("call call fn{get}")), 1, "{top:#?}");
    assert_eq!(count(&format!("call call fn{add}")), 2, "{top:#?}");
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
#[cfg(unix)]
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
