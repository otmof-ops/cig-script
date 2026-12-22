// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! One `cig` run of a script, and everything it leaves, as text two runs
//! can be compared in: the exit status, standard output and standard
//! error; the files in the run's folder; how its record says it went; and
//! its journal, line for line.
//!
//! Two test files hold runs to each other with it. `tests/engines.rs`
//! holds this build's engines to each other, whole ([`Ran::text`]).
//! `tests/release_corpus.rs` holds this build to another release of cig
//! (`docs/COMPATIBILITY.md`): the same run, read in its parts
//! ([`Ran::across`]) with what [`LEFT_OUT`] names taken out, which is the
//! wording of a diagnostic and nothing else today.

// Each of the two test files uses its own part of this module.
#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use wait_timeout::ChildExt;

#[path = "../lower/burns.rs"]
mod burns;

/// The compute programs that finish in about a second in a debug build.
pub const COMPUTE: [&str; 9] = [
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

pub fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

pub fn scripts_in(dir: &str, only: Option<&[&str]>) -> Vec<PathBuf> {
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

/// The corpus, each script with its name and its step budget: the scripts
/// written to fail run with one (one of them never ends); the rest run
/// without. The burn programs are written out under the folder returned
/// with it, which lasts as long as the caller keeps it.
pub fn corpus() -> (Vec<(PathBuf, String, &'static str)>, tempfile::TempDir) {
    let named = |p: PathBuf| {
        let name = p.strip_prefix(root()).unwrap_or(&p).display().to_string();
        (p, name.replace('\\', "/"))
    };
    let mut corpus: Vec<(PathBuf, String, &str)> = scripts_in("tests/walker", None)
        .into_iter()
        .chain(scripts_in("tests/steps", None))
        .map(named)
        .map(|(p, name)| (p, name, "5000"))
        .collect();
    corpus.extend(
        scripts_in("tests/scripts", None)
            .into_iter()
            .chain(scripts_in("examples", None))
            .chain(scripts_in("bench/compute", Some(&COMPUTE)))
            .map(named)
            .map(|(p, name)| (p, name, "0")),
    );
    // The burn programs, their files named beside the script.
    let written = tempfile::tempdir().expect("tempdir");
    for (name, template, files) in burns::burn_corpus() {
        let mut source = template.to_string();
        for (k, file) in files.iter().enumerate().rev() {
            source = source.replace(&format!("P{k}"), &format!("{file:?}"));
        }
        let path = written.path().join(format!("{name}.cig"));
        fs::write(&path, source).expect("write a burn program");
        corpus.push((path, format!("tests/lower/burns.rs: {name}"), "0"));
    }
    assert!(corpus.len() >= 70, "corpus is too small: {}", corpus.len());
    (corpus, written)
}

/// A state directory and a keys directory that outlive one run, so a second
/// run finds what the first kept.
pub struct Tin {
    pub dir: tempfile::TempDir,
}

impl Tin {
    pub fn new() -> Tin {
        Tin {
            dir: tempfile::tempdir().expect("tempdir"),
        }
    }

    pub fn home(&self) -> PathBuf {
        self.dir.path().join("home")
    }

    /// The `engine` of every run recorded here, oldest first.
    pub fn engines(&self) -> Vec<serde_json::Value> {
        let runs: Vec<PathBuf> = fs::read_dir(self.home().join("runs"))
            .map(|d| d.filter_map(|e| e.ok().map(|e| e.path())).collect())
            .unwrap_or_default();
        let mut records: Vec<serde_json::Value> = runs
            .iter()
            .filter_map(|r| fs::read_to_string(r.join("run.json")).ok())
            .filter_map(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .collect();
        // By when each started, to the millisecond: two runs in one second
        // have ids that sort by their salt, not by time.
        records.sort_by_key(|rec| rec["started"].as_str().unwrap_or_default().to_string());
        records
            .into_iter()
            .map(|rec| rec["engine"].clone())
            .collect()
    }
}

/// A run id, as a run's last line and its errors name it:
/// `YYYYMMDDTHHMMSS-xxxxxx`.
pub fn is_run_id(word: &str) -> bool {
    let b = word.as_bytes();
    b.len() == 22
        && b[8] == b'T'
        && b[15] == b'-'
        && b[..8].iter().all(u8::is_ascii_digit)
        && b[9..15].iter().all(u8::is_ascii_digit)
        && b[16..].iter().all(u8::is_ascii_hexdigit)
}

/// What a run printed, with what differs between any two runs taken out:
/// the folder it ran in, as it was given and as the system resolves it (a
/// temporary folder is often reached through a link), written with either
/// separator or as JSON writes it (a record's error quotes paths), and its
/// run id.
pub fn normal(text: &str, cwd: &Path) -> String {
    let mut text = text.to_string();
    let mut forms = vec![cwd.to_path_buf()];
    if let Ok(real) = cwd.canonicalize() {
        forms.push(real);
    }
    // The longest first, so one form inside another is taken whole.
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

/// The files under `dir`, each with its length and the SHA-256 of its
/// bytes: what a run left in its folder.
pub fn files_in(dir: &Path) -> String {
    use sha2::{Digest, Sha256};
    fn walk(dir: &Path, root: &Path, out: &mut Vec<String>) {
        let mut entries: Vec<PathBuf> = fs::read_dir(dir)
            .map(|d| d.filter_map(|e| e.ok().map(|e| e.path())).collect())
            .unwrap_or_default();
        entries.sort();
        for p in entries {
            let name = p
                .strip_prefix(root)
                .unwrap_or(&p)
                .to_string_lossy()
                .replace('\\', "/");
            match fs::symlink_metadata(&p) {
                Ok(m) if m.is_dir() => {
                    out.push(format!("{name}/"));
                    walk(&p, root, out);
                }
                Ok(m) if m.is_file() => {
                    let bytes = fs::read(&p).unwrap_or_default();
                    out.push(format!(
                        "{name} {} {}",
                        bytes.len(),
                        hex::encode(Sha256::digest(&bytes))
                    ));
                }
                Ok(_) => out.push(format!("{name} (not a file)")),
                Err(_) => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.join("\n")
}

/// A journal line or a record without what each run has its own of: when
/// it happened, the hash chain over those times, the run's id, and where
/// in its own tin a before-state was put (its being there still counts).
pub fn without_own(v: &mut serde_json::Value) {
    match v {
        serde_json::Value::Object(m) => {
            for k in ["at", "prev", "run", "mtime_ns"] {
                m.remove(k);
            }
            if let Some(s) = m.get_mut("snapshot") {
                *s = serde_json::Value::Bool(true);
            }
            for (_, inner) in m.iter_mut() {
                without_own(inner);
            }
        }
        serde_json::Value::Array(a) => a.iter_mut().for_each(without_own),
        _ => {}
    }
}

/// The run folders in `tin`.
pub fn run_folders(tin: &Tin) -> std::collections::BTreeSet<PathBuf> {
    fs::read_dir(tin.home().join("runs"))
        .map(|d| d.filter_map(|e| e.ok().map(|e| e.path())).collect())
        .unwrap_or_default()
}

/// What a run left in its state directory, `made` being the run folders
/// that were not there before it: how its record says it went, and its
/// journal. A run that never started (a script that does not parse or
/// check) left neither. `cwd` is the folder it ran in.
pub fn recorded(made: &[PathBuf], cwd: &Path) -> String {
    normal(&recorded_lines(made, false).join("\n"), cwd)
}

/// The lines of [`recorded`], before the folder and the run id are taken
/// out of them. `across` reads them as two releases are held to each
/// other: without what [`LEFT_OUT`] names.
fn recorded_lines(made: &[PathBuf], across: bool) -> Vec<String> {
    let left_out = |part: &str, name: &str| across && is_left_out(part, name);
    let mut out = Vec::new();
    for dir in made {
        let Some(record) = fs::read_to_string(dir.join("run.json"))
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        else {
            out.push("a run folder without a record that reads".to_string());
            continue;
        };
        // A message the script wrote itself is held whole ([`SCRIPTS_OWN`]).
        let own = record["diagnostic"]["code"]
            .as_str()
            .is_some_and(|code| SCRIPTS_OWN.contains(&code));
        for field in [
            "mode",
            "status",
            "error",
            "diagnostic",
            "burns",
            "irreversible",
            "rolled_back",
            "args",
        ] {
            if !own && left_out("record", field) {
                continue;
            }
            let mut value = record[field].clone();
            if let (false, "diagnostic", serde_json::Value::Object(m)) = (own, field, &mut value) {
                m.retain(|name, _| !left_out("diagnostic", name));
            }
            out.push(format!("record {field}: {value}"));
        }
        let journal = fs::read_to_string(dir.join("journal.jsonl")).unwrap_or_default();
        for line in journal.lines() {
            match serde_json::from_str::<serde_json::Value>(line) {
                Ok(mut v) => {
                    without_own(&mut v);
                    if across {
                        without_left_out(&mut v);
                    }
                    out.push(format!("journal: {v}"));
                }
                Err(_) => out.push(format!("journal (not JSON): {line}")),
            }
        }
    }
    out
}

/// One `cig` of the corpus in a fresh folder: how it ended, what it
/// printed, the folder it ran in, the files it left there, and what the
/// records and journals of the run folders it made in its tin say.
pub struct Ran {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
    pub cwd: tempfile::TempDir,
    pub files: String,
    pub recorded: String,
    /// The run folders it made in its tin, for a reader that takes
    /// something else from them than `recorded` did.
    pub made: Vec<PathBuf>,
    /// The home of the tin it was given.
    pub home: PathBuf,
}

impl Ran {
    /// What the run left, with `stdout` as what it printed there: its exit
    /// status, stdout and stderr, the files it left, and what its record
    /// and journal say.
    pub fn text(&self, stdout: &str) -> String {
        let cwd = self.cwd.path();
        format!(
            "exit {}\n--- stdout\n{}--- stderr\n{}--- files\n{}\n--- recorded\n{}\n",
            self.code,
            normal(stdout, cwd),
            normal(&self.stderr, cwd),
            self.files,
            self.recorded
        )
    }

    /// What the run left, as two releases of cig are held to each other
    /// in it: what [`Ran::text`] holds, each part under the name a
    /// difference in it is known by ([`PARTS`]), with what [`LEFT_OUT`]
    /// names taken out. The run folders are read again, so the tin the
    /// run was given must still be there.
    pub fn across(&self) -> Vec<(&'static str, String)> {
        let cwd = self.cwd.path();
        // A script can name the tin's home (`env.get("CIGSCRIPT_HOME")`),
        // which is each run's own as its folder is.
        let home = self.home.to_string_lossy().to_string();
        let plain = |text: &str| normal(text, cwd).replace(&home, "<tin>");
        let lines = recorded_lines(&self.made, true);
        let of = |journal: bool| {
            let part: Vec<&str> = lines
                .iter()
                .filter(|l| l.starts_with("journal") == journal)
                .map(String::as_str)
                .collect();
            plain(&part.join("\n"))
        };
        vec![
            ("exit", self.code.to_string()),
            ("output", plain(&self.stdout)),
            ("said", without_prose(&plain(&self.stderr))),
            ("files", self.files.clone()),
            ("record", of(false)),
            ("journal", of(true)),
        ]
    }
}

/// The parts of a run two releases are held to each other in, each with
/// what it is: the names [`Ran::across`] gives, in its order.
pub const PARTS: [(&str, &str); 6] = [
    ("exit", "the exit status"),
    ("output", "standard output: what the script exhaled"),
    (
        "said",
        "standard error: a dry run's plan, what a rollback put back, a diagnostic's code, kind and position",
    ),
    (
        "files",
        "the files in the run's folder, each with its length and SHA-256",
    ),
    (
        "record",
        "the run's record: mode, status, diagnostic, burns, irreversible, rolled_back, args",
    ),
    (
        "journal",
        "the run's journal, line for line, burns in their order",
    ),
];

/// What two releases of cig may differ in while a script still runs the
/// same on both (`docs/COMPATIBILITY.md`): the part of a run it is in,
/// its name there, and the reason. Two kinds of thing belong here. The
/// wording of a message, which a release may change: a diagnostic is held
/// by its code, its kind and its position. And a field a newer cig added
/// to a record or a journal line, which the older one does not write:
/// there is none today. A name is added with the change that makes it
/// one, and each is one more thing no release is held to.
pub const LEFT_OUT: [(&str, &str, &str); 6] = [
    (
        "said",
        "message",
        "a diagnostic's wording: the text after `error[E502 runtime]:`, and its further lines",
    ),
    (
        "said",
        "hint",
        "a `= hint:` line is wording, and a release may add one",
    ),
    (
        "said",
        "note",
        "a `= note:` line is wording, and a release may add one",
    ),
    (
        "record",
        "error",
        "the diagnostic's message again, as text; the `diagnostic` beside it is held",
    ),
    (
        "diagnostic",
        "message",
        "the wording; `code`, `kind`, `file`, `line` and `col` are held",
    ),
    ("diagnostic", "hint", "wording, as on standard error"),
];

/// The codes whose message is the script's own and no wording of cig's:
/// `cough "..."` raises `E600` with the text the script gave it. Such a
/// message is output, and is held like output.
pub const SCRIPTS_OWN: [&str; 1] = ["E600"];

fn is_left_out(part: &str, name: &str) -> bool {
    LEFT_OUT.iter().any(|(p, n, _)| *p == part && *n == name)
}

/// A journal line without the names [`LEFT_OUT`] has for the journal, at
/// any depth, as [`without_own`] takes out a run's own.
fn without_left_out(v: &mut serde_json::Value) {
    match v {
        serde_json::Value::Object(m) => {
            m.retain(|name, _| !is_left_out("journal", name));
            m.values_mut().for_each(without_left_out);
        }
        serde_json::Value::Array(a) => a.iter_mut().for_each(without_left_out),
        _ => {}
    }
}

/// The first line of a diagnostic as cig prints one, `error[E502 runtime]:
/// division by zero`, parted after the colon: the code and the kind, and
/// the code alone. A warning starts `warning[` and reads the same.
pub fn diagnostic_head(line: &str) -> Option<(&str, &str)> {
    let rest = line
        .strip_prefix("error[")
        .or_else(|| line.strip_prefix("warning["))?;
    let (inside, _) = rest.split_once("]:")?;
    let (code, kind) = inside.split_once(' ')?;
    let digits = code.strip_prefix('E')?;
    let is_code = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
    let is_kind = !kind.is_empty() && kind.bytes().all(|b| b.is_ascii_lowercase() || b == b'-');
    let head = line.len() - rest.len() + inside.len() + "]:".len();
    (is_code && is_kind).then(|| (&line[..head], code))
}

/// What cig said on standard error, without the wording of its
/// diagnostics. cig prints one as
///
/// ```text
/// error[E502 runtime]: division by zero
///   --> s.cig:3:12
///   |
/// 3 |   roll x = 1 / 0
///   |            ^^^^^
///   = hint: ...
///   = explain: cig explain E502
/// ```
///
/// What stays of it: the first line up to its colon (the code and the
/// kind), the `-->` line (the file, line and column), the quoted line
/// with its underline, and the `explain` line. What goes: the message
/// after the colon, with every line after it up to the next that starts
/// `  --> ` or `  = ` (a message of more than one line); and the
/// `  = hint: ` and `  = note: ` lines. A diagnostic whose code is one of
/// [`SCRIPTS_OWN`] keeps its message: the script wrote it. Every other
/// line of standard error stays as it is: the plan of a dry run, what a
/// rollback put back.
pub fn without_prose(said: &str) -> String {
    let mut out = String::new();
    let mut in_message = false;
    for line in said.split_inclusive('\n') {
        let text = line.trim_end_matches(['\n', '\r']);
        if let Some((head, code)) = diagnostic_head(text) {
            if SCRIPTS_OWN.contains(&code) || !is_left_out("said", "message") {
                in_message = false;
                out.push_str(line);
            } else {
                in_message = true;
                out.push_str(head);
                out.push('\n');
            }
            continue;
        }
        if text.starts_with("  --> ") || text.starts_with("  = ") {
            in_message = false;
        }
        let worded = ["hint", "note"]
            .iter()
            .any(|name| text.starts_with(&format!("  = {name}: ")) && is_left_out("said", name));
        if !in_message && !worded {
            out.push_str(line);
        }
    }
    out
}

/// One part two runs differ in: its name ([`PARTS`]), and the first line
/// that differs as each run has it. Where one is the other with lines
/// after it, the first of those lines, and nothing for the run that
/// stopped.
#[derive(Clone, Debug, PartialEq)]
pub struct Apart {
    pub part: &'static str,
    pub line: usize,
    pub old: String,
    pub new: String,
}

/// The parts `old` and `new` differ in, read as [`Ran::across`] reads a
/// run: nothing, when the script ran the same on both.
pub fn apart(old: &Ran, new: &Ran) -> Vec<Apart> {
    old.across()
        .into_iter()
        .zip(new.across())
        .filter(|((_, a), (_, b))| a != b)
        .map(|((part, a), (_, b))| {
            let (line, old, new) = match first_lines_apart(&a, &b) {
                Some((i, x, y)) => (i, x.to_string(), y.to_string()),
                None => {
                    let at = a.lines().count().min(b.lines().count());
                    let next = |text: &str| text.lines().nth(at).unwrap_or_default().to_string();
                    (at, next(&a), next(&b))
                }
            };
            Apart {
                part,
                line: line + 1,
                old,
                new,
            }
        })
        .collect()
}

/// `cig <args> <script>` on a copy of `script` in a fresh folder, with
/// `tin` as its state and `vars` set over the sandbox's own. No variable
/// of the caller's that chooses an engine or asks for a recording reaches
/// it: a run is recorded only when `args` or `vars` ask.
pub fn start(script: &Path, budget: &str, args: &[&str], vars: &[(&str, &str)], tin: &Tin) -> Ran {
    let cig = Path::new(env!("CARGO_BIN_EXE_cig"));
    start_on(
        cig,
        Duration::from_secs(120),
        script,
        budget,
        args,
        vars,
        tin,
    )
}

/// The `cig` at `cig`, to be run in `cwd` with `tin` as its state and no
/// other: its home, its keys and every folder a cig looks in are the
/// tin's or `cwd`, nothing is fetched, and no variable of the caller's
/// chooses an engine.
pub fn sandboxed(cig: &Path, cwd: &Path, tin: &Tin) -> Command {
    let mut command = Command::new(cig);
    command
        .current_dir(cwd)
        .env("HOME", cwd)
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
    command
}

/// [`start`] on the `cig` at `cig`, which is this build's or another
/// release's, with `limit` to finish in. A `budget` of `""` leaves the
/// step budget to the cig that runs, which is what a user gets.
pub fn start_on(
    cig: &Path,
    limit: Duration,
    script: &Path,
    budget: &str,
    args: &[&str],
    vars: &[(&str, &str)],
    tin: &Tin,
) -> Ran {
    let cwd = tempfile::tempdir().expect("tempdir");
    let name = script.file_name().expect("name");
    fs::copy(script, cwd.path().join(name)).expect("copy script");
    let before = run_folders(tin);
    let mut command = sandboxed(cig, cwd.path(), tin);
    if budget.is_empty() {
        command.env_remove("CIG_MAX_STEPS");
    } else {
        command.env("CIG_MAX_STEPS", budget);
    }
    let mut child = command
        .args(args)
        .arg(name)
        .env_remove("CIG_INTERNAL_FEEDBACK")
        .envs(vars.iter().copied())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("run cig");
    // Both pipes are read while the run goes on: a dry run of a thousand
    // burns prints a plan longer than a pipe holds, and a cig that waits
    // to write it never ends.
    let reader = |pipe: Option<Box<dyn std::io::Read + Send>>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut pipe) = pipe {
                std::io::Read::read_to_end(&mut pipe, &mut bytes).ok();
            }
            bytes
        })
    };
    let stdout = reader(child.stdout.take().map(|p| Box::new(p) as _));
    let stderr = reader(child.stderr.take().map(|p| Box::new(p) as _));
    let status = match child.wait_timeout(limit).expect("wait") {
        Some(s) => s,
        None => {
            child.kill().ok();
            child.wait().ok();
            panic!(
                "{}: cig did not finish in {} s",
                script.display(),
                limit.as_secs()
            );
        }
    };
    let stdout = stdout.join().expect("read standard output");
    let stderr = stderr.join().expect("read standard error");
    let made: Vec<PathBuf> = run_folders(tin).difference(&before).cloned().collect();
    Ran {
        code: status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&stdout).to_string(),
        stderr: String::from_utf8_lossy(&stderr).to_string(),
        files: files_in(cwd.path()),
        recorded: recorded(&made, cwd.path()),
        cwd,
        made,
        home: tin.home(),
    }
}

/// The first lines where two outputs part, for the failure message.
pub fn first_difference(a: &str, b: &str) -> String {
    first_difference_of(("tree", a), ("vm", b))
}

/// [`first_difference`] of two outputs, each under the name given with it.
pub fn first_difference_of((left, a): (&str, &str), (right, b): (&str, &str)) -> String {
    let width = left.len().max(right.len()) + 1;
    match first_lines_apart(a, b) {
        Some((i, x, y)) => format!(
            "line {}:\n  {:<width$} {x}\n  {:<width$} {y}",
            i + 1,
            format!("{left}:"),
            format!("{right}:")
        ),
        None => format!(
            "one stops where the other goes on ({} lines against {})",
            a.lines().count(),
            b.lines().count()
        ),
    }
}

/// The first line two outputs differ in, counted from zero, as each has
/// it; `None` where one is the other with lines after it.
pub fn first_lines_apart<'a>(a: &'a str, b: &'a str) -> Option<(usize, &'a str, &'a str)> {
    a.lines()
        .zip(b.lines())
        .enumerate()
        .find(|(_, (x, y))| x != y)
        .map(|(i, (x, y))| (i, x, y))
}
