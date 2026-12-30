// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! What a `cig run` costs as its home fills (#299), held with the real
//! binary: a run late in a home's history makes the system calls an early
//! one made, a copied home's first start is an ordinary one, runs that
//! end at once leave the index whole and the newest named, and what cig
//! 1.25.0 writes into the home is read by the next start.
//!
//! The traces need Linux and `strace`. Where there is none a test says so
//! and holds what needs no trace; `CIG_REQUIRE_HISTORY_TRACE=1` turns that
//! into a failure.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Duration;

struct Sandbox {
    dir: tempfile::TempDir,
}

impl Sandbox {
    fn new() -> Sandbox {
        let dir = tempfile::tempdir().expect("a scratch folder");
        let s = Sandbox { dir };
        s.write("hello.cig", "exhale \"hello\"\n");
        s
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn home(&self) -> PathBuf {
        self.path().join("home")
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.path().join(name), text).expect("write a script");
    }

    /// `exe` in the sandbox, with `home` for its cig home: nothing of the
    /// caller's that chooses an engine or a budget, no child left behind.
    fn command(&self, exe: &Path, home: &Path) -> Command {
        let mut c = Command::new(exe);
        c.current_dir(self.path())
            .env("HOME", self.path())
            .env("CIGSCRIPT_HOME", home)
            .env("CIG_KEYS_DIR", self.path().join("keys"))
            .env("XDG_CONFIG_HOME", self.path().join("config"))
            .env("XDG_DATA_HOME", self.path().join("data"))
            .env("XDG_STATE_HOME", self.path().join("state"))
            .env("XDG_CACHE_HOME", self.path().join("cache"))
            .env("NO_COLOR", "1")
            .env("CIG_SEAL_KEY", "file")
            .env("CIG_AUTO_LOWER", "off")
            .env("CIG_DOCTOR", "0")
            .env("CIG_REPORTS", "never")
            .env("CIG_BUDGET_SYNC", "1")
            .env("CIG_INTERNAL_TRACKER_DIR", self.path().join("tracker"))
            .env("CIG_UPDATE_MANIFEST", self.path().join("no-releases.json"))
            .env_remove("CI")
            .env_remove("CIG_ENGINE")
            .env_remove("CIG_MAX_STEPS")
            .env_remove("CIG_DISPATCHED");
        c
    }

    fn cig_in(&self, home: &Path, args: &[&str]) -> Output {
        self.command(Path::new(env!("CARGO_BIN_EXE_cig")), home)
            .args(args)
            .output()
            .expect("run cig")
    }

    fn cig(&self, args: &[&str]) -> Output {
        self.cig_in(&self.home(), args)
    }

    /// `cig run --engine vm SCRIPT`, which must go through.
    fn run(&self, script: &str) {
        let out = self.cig(&["run", "--engine", "vm", script]);
        assert!(
            out.status.success(),
            "cig run {script}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// The script's last good version, as `cig --json check` says it.
    fn last_good_in(&self, home: &Path, script: &str) -> serde_json::Value {
        let out = self.cig_in(home, &["--json", "check", script]);
        let v: serde_json::Value =
            serde_json::from_slice(&out.stdout).expect("what check --json prints");
        v["last_good"].clone()
    }

    /// The first line of the mark: its JSON.
    fn mark_in(&self, home: &Path) -> serde_json::Value {
        let text = fs::read_to_string(home.join("runs-good").join("mark")).expect("the mark");
        serde_json::from_str(text.lines().next().unwrap_or("")).expect("the mark's first line")
    }

    /// The runs of the home, newest first, as `cig --json runs` lists them.
    fn runs(&self) -> Vec<serde_json::Value> {
        let out = self.cig(&["--json", "runs"]);
        assert!(
            !String::from_utf8_lossy(&out.stderr).contains("torn"),
            "the index was rebuilt: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).expect("what runs --json prints")
    }
}

fn sha256_of(text: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(text.as_bytes()))
}

/// The script's file under `runs-good`: its first line, as JSON.
fn script_file(home: &Path, sha: &str) -> serde_json::Value {
    let text =
        fs::read_to_string(home.join("runs-good").join(&sha[..2]).join(sha)).expect("its file");
    serde_json::from_str(text.lines().next().unwrap_or("")).expect("the file's first line")
}

fn have_strace() -> bool {
    Command::new("strace")
        .arg("-V")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Whether a run can be traced here: on Linux, with `strace` installed.
fn can_trace() -> bool {
    if cfg!(target_os = "linux") && have_strace() {
        return true;
    }
    assert!(
        std::env::var_os("CIG_REQUIRE_HISTORY_TRACE").is_none(),
        "strace is not installed"
    );
    eprintln!("skipped: strace is not installed");
    false
}

/// One system call of a run that names something under its cig home.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Did {
    /// The call, and the path under the home with the run's id taken out.
    what: String,
    /// How many bytes a read or a write moved; 0 for any other call.
    bytes: u64,
}

/// A run's id anywhere in `s` reads `<run>`, a process id in a name `<pid>`.
fn steady(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::new();
    let mut i = 0;
    let is_id = |at: usize| {
        b.len() >= at + 22
            && b[at..at + 8].iter().all(u8::is_ascii_digit)
            && b[at + 8] == b'T'
            && b[at + 9..at + 15].iter().all(u8::is_ascii_digit)
            && b[at + 15] == b'-'
            && b[at + 16..at + 22].iter().all(u8::is_ascii_hexdigit)
    };
    while i < b.len() {
        if is_id(i) {
            out.push_str("<run>");
            i += 22;
        } else {
            out.push(b[i] as char);
            i += 1;
        }
    }
    out
}

/// What a traced `cig run --engine vm hello.cig` in `home` did under that
/// home: every call that names a path, every read, write, listing, flush
/// and cut of a file there, in order.
fn traced(s: &Sandbox, home: &Path) -> Vec<Did> {
    traced_script(s, home, "hello.cig")
}

/// [`traced`], for another script of the sandbox.
fn traced_script(s: &Sandbox, home: &Path, script: &str) -> Vec<Did> {
    use wait_timeout::ChildExt;
    let trace = s.path().join("strace.txt");
    let mut child = s
        .command(Path::new("strace"), home)
        .args([
            "-f",
            "-y",
            "-s",
            "0",
            "-e",
            "trace=%file,read,pread64,write,pwrite64,getdents64,fsync,fdatasync,ftruncate",
            "-o",
        ])
        .arg(&trace)
        .arg(env!("CARGO_BIN_EXE_cig"))
        .args(["run", "--engine", "vm", script])
        // The process stays traceable once the tin's key is loaded, so
        // strace can name the files a run that burned writes and flushes.
        .env("CIG_ALLOW_DEBUG", "1")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("start strace");
    match child.wait_timeout(Duration::from_secs(120)).expect("wait") {
        Some(status) => assert!(status.success(), "the script failed under strace"),
        None => {
            child.kill().ok();
            child.wait().ok();
            panic!("the script did not finish in 120 s");
        }
    }
    let text = fs::read_to_string(&trace).expect("strace output");
    let _ = fs::remove_file(&trace);
    let home = home.canonicalize().expect("the home");
    let home = home.to_string_lossy().to_string();
    let mut out = Vec::new();
    for line in text.lines() {
        // `PID call(args) = result`.
        let Some(rest) = line.split_once(' ').map(|(_, r)| r.trim_start()) else {
            continue;
        };
        let Some(at) = rest.find(&home) else { continue };
        let Some((call, _)) = rest.split_once('(') else {
            continue;
        };
        // The path under the home: up to the quote or the `>` that ends it.
        let path = &rest[at + home.len()..];
        let end = path.find(['"', '>']).unwrap_or(path.len());
        let moved = matches!(call, "read" | "pread64" | "write" | "pwrite64");
        let bytes = if moved {
            rest.rsplit_once("= ")
                .and_then(|(_, n)| n.trim().parse::<u64>().ok())
                .unwrap_or(0)
        } else {
            0
        };
        // A read that finds the end of its file moves nothing and is
        // the same call again: left out, so a file read in one piece or
        // two reads the same.
        if moved && bytes == 0 {
            continue;
        }
        // An older `open` and `openat` are one call here, and so are the
        // ways to ask about a path.
        let call = match call {
            "open" | "openat" => "open",
            "stat" | "lstat" | "newfstatat" | "statx" | "access" | "faccessat2" => "stat",
            other => other,
        };
        let failed = rest.contains(" = -1 ");
        let how = if call == "open" {
            if rest.contains("O_APPEND") {
                " append"
            } else if rest.contains("O_WRONLY") || rest.contains("O_RDWR") {
                " write"
            } else {
                " read"
            }
        } else {
            ""
        };
        out.push(Did {
            what: format!(
                "{call}{how} {}{}",
                steady(&path[..end]),
                if failed { " (no)" } else { "" }
            ),
            bytes,
        });
    }
    out
}

/// The calls of `did`, a line each.
fn shape(did: &[Did]) -> Vec<&str> {
    did.iter().map(|d| d.what.as_str()).collect()
}

/// How far two counts of bytes may lie apart and still be the same
/// read: a record holds a process id and the mark a length, and those
/// are a digit longer now and then.
const SLACK: u64 = 48;

/// `late` did what `early` did: the same calls on the same files in the
/// same order, moving the same bytes within [`SLACK`].
fn assert_the_same_work(early: &[Did], late: &[Did], when: &str) {
    assert_eq!(
        shape(early),
        shape(late),
        "{when}: the calls of the two runs"
    );
    for (a, b) in early.iter().zip(late) {
        assert!(
            a.bytes.abs_diff(b.bytes) <= SLACK,
            "{when}: {} moved {} bytes, then {}",
            a.what,
            a.bytes,
            b.bytes
        );
    }
}

/// A traced run, held to what no start may do: list the runs folder,
/// open the index to read it, or read another run's record than the one
/// that confirms the script's last good run.
fn assert_an_ordinary_start(did: &[Did], when: &str) {
    let lines = shape(did);
    assert!(
        !lines.iter().any(|l| l.starts_with("getdents64 /runs")),
        "{when}: the runs folder was listed:\n{}",
        lines.join("\n")
    );
    assert!(
        !lines.contains(&"open read /runs-index.jsonl"),
        "{when}: the index was opened to be read:\n{}",
        lines.join("\n")
    );
    let records = lines
        .iter()
        .filter(|l| **l == "open read /runs/<run>/run.json")
        .count();
    assert_eq!(records, 1, "{when}: records read:\n{}", lines.join("\n"));
    assert!(
        lines.iter().any(|l| l.starts_with("open read /runs-good/")),
        "{when}: no script file was read:\n{}",
        lines.join("\n")
    );
}

/// Where in `lines` each call that starts with `what` is.
fn places(lines: &[&str], what: &str) -> Vec<usize> {
    (0..lines.len())
        .filter(|at| lines[*at].starts_with(what))
        .collect()
}

/// The writes of a run that burned nothing, in the order that makes a
/// process stopped between any two of them harmless: for its first line,
/// the line and then the mark; for its last, the script's file, the line,
/// the mark. And no flush at all.
fn assert_the_order_of_a_quiet_runs_writes(did: &[Did]) {
    let lines = shape(did);
    let index = places(&lines, "write /runs-index.jsonl");
    let mark = places(&lines, "write /runs-good/mark");
    let file: Vec<usize> = places(&lines, "write /runs-good/")
        .into_iter()
        .filter(|at| !mark.contains(at))
        .collect();
    assert_eq!(
        (index.len(), mark.len(), file.len()),
        (2, 2, 1),
        "two lines, two marks and one script file:\n{}",
        lines.join("\n")
    );
    assert!(
        index[0] < mark[0] && mark[0] < file[0] && file[0] < index[1] && index[1] < mark[1],
        "the order of the writes:\n{}",
        lines.join("\n")
    );
    assert!(
        !lines
            .iter()
            .any(|l| l.starts_with("fsync") || l.starts_with("fdatasync")),
        "a run that burned nothing flushed:\n{}",
        lines.join("\n")
    );
}

/// What a run that burned waits for on the disk, each once and in this
/// order: its record and the names in its folder, before anything is done;
/// the journal's line of each burn, before that one; and at the end what the
/// burn wrote over, and the record as it ended. The run index and what is under `runs-good` are
/// never flushed: they are caches, and what a power cut does to them is the
/// boot rule's.
#[test]
fn a_run_that_burned_waits_for_the_disk_as_seldom_as_it_can() {
    let s = Sandbox::new();
    s.write(
        "burn.cig",
        "burn {\n  fs.write_text(\"out.txt\", \"1\\n\")\n}\n",
    );
    s.run("burn.cig");
    if !can_trace() {
        s.run("burn.cig");
        return;
    }
    let did = traced_script(&s, &s.home(), "burn.cig");
    let lines = shape(&did);
    let flushed: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|l| l.starts_with("fsync") || l.starts_with("fdatasync"))
        // The file it writes over is kept in a pack with a name of its own.
        .map(|l| match l.matches('/').count() {
            4 if l.contains(" /tin/packs/") => "fsync /tin/packs, what was there before",
            3 if l.contains(" /tin/packs/") => "fsync /tin/packs, its folder",
            _ => l,
        })
        .collect();
    assert_eq!(
        flushed,
        [
            "fsync /runs/<run>/run.json",
            "fsync /runs/<run>",
            "fdatasync /runs/<run>/journal.jsonl",
            "fsync /tin/packs, what was there before",
            "fsync /tin/packs, its folder",
            "fsync /runs/<run>/run.json.tmp",
            "fsync /runs/<run>",
        ],
        "in all of this:\n{}",
        lines.join("\n")
    );
    // Its script's file and the mark were written all the same.
    let mark = places(&lines, "write /runs-good/mark");
    assert_eq!(places(&lines, "write /runs-good/").len(), mark.len() + 1);
    assert_eq!(s.runs().len(), 2);
}

#[test]
fn a_run_costs_what_the_last_one_did() {
    let s = Sandbox::new();
    // The module is kept by the first run, and the second is the first
    // that finds a last good run.
    for _ in 0..3 {
        s.run("hello.cig");
    }
    if !can_trace() {
        // Without a trace: sixty runs later the mark still stands at the
        // index's end and no run compacted the index.
        for _ in 0..60 {
            s.run("hello.cig");
        }
        let index = fs::read_to_string(s.home().join("runs-index.jsonl")).unwrap();
        assert_eq!(index.lines().count(), 126, "two lines a run, none dropped");
        assert_eq!(
            s.mark_in(&s.home())["len"].as_u64(),
            Some(index.len() as u64)
        );
        return;
    }
    let early = traced(&s, &s.home());
    assert_an_ordinary_start(&early, "the fourth run");
    assert_the_order_of_a_quiet_runs_writes(&early);
    // Sixty more runs of the script, then forty other scripts once each:
    // 130 KiB of index and 41 scripts with a last good run.
    for _ in 0..60 {
        s.run("hello.cig");
    }
    let after_runs = traced(&s, &s.home());
    assert_the_same_work(&early, &after_runs, "after 60 more runs");
    for n in 0..40 {
        let name = format!("other{n}.cig");
        s.write(&name, &format!("exhale \"other {n}\"\n"));
        s.run(&name);
    }
    let after_scripts = traced(&s, &s.home());
    assert_an_ordinary_start(&after_scripts, "after 40 more scripts");
    assert_the_same_work(&early, &after_scripts, "after 40 more scripts");
    // No run rewrote the index: two lines a run, every one still there.
    let index = fs::read_to_string(s.home().join("runs-index.jsonl")).unwrap();
    assert!(
        index.len() > 100 * 1024,
        "an index of {} bytes",
        index.len()
    );
    assert_eq!(index.lines().count(), 2 * (3 + 1 + 60 + 1 + 40 + 1));
    assert!(!s.home().join("runs-index.fresh").exists());
}

/// A copy of `from` at `to`, as `cp -r` makes one: new files, new folders,
/// and the time of the copy on each.
fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).unwrap();
        }
    }
}

#[test]
fn a_copied_homes_first_start_is_an_ordinary_start() {
    let s = Sandbox::new();
    for _ in 0..12 {
        s.run("hello.cig");
    }
    let copy = s.path().join("copy");
    copy_tree(&s.home(), &copy);
    let mark = fs::read(copy.join("runs-good").join("mark")).unwrap();
    let index = fs::read(copy.join("runs-index.jsonl")).unwrap();
    // A look that changes nothing: the copy is level as it stands, so
    // nothing is repaired, and the script's last good run is known.
    assert_eq!(
        s.last_good_in(&copy, "hello.cig"),
        env!("CARGO_PKG_VERSION")
    );
    assert_eq!(
        fs::read(copy.join("runs-good").join("mark")).unwrap(),
        mark,
        "the mark was written again"
    );
    assert_eq!(fs::read(copy.join("runs-index.jsonl")).unwrap(), index);
    if can_trace() {
        // The first run in the copy lists no folder and reads one record.
        // It does read the index's last 64 bytes, to hold the mark against
        // them where inodes and times say nothing: once at its start, and
        // once under the lock before its first line.
        let first = traced(&s, &copy);
        let lines = shape(&first);
        assert!(
            !lines.iter().any(|l| l.starts_with("getdents64 /runs")),
            "the runs folder was listed:\n{}",
            lines.join("\n")
        );
        let read: u64 = first
            .iter()
            .filter(|d| d.what.ends_with(" /runs-index.jsonl") && !d.what.starts_with("write"))
            .map(|d| d.bytes)
            .sum();
        assert!(read <= 2 * 64, "{read} bytes of the index were read");
        let records = lines
            .iter()
            .filter(|l| **l == "open read /runs/<run>/run.json")
            .count();
        assert_eq!(records, 1, "records read:\n{}", lines.join("\n"));
        // That run stamped the mark for this home: the next is a run
        // like any in the home it was copied from.
        let second = traced(&s, &copy);
        assert_an_ordinary_start(&second, "the second run in the copy");
        let original = traced(&s, &s.home());
        assert_the_same_work(&original, &second, "the copy against its original");
    } else {
        s.cig_in(&copy, &["run", "--engine", "vm", "hello.cig"]);
    }
    let mark = s.mark_in(&copy);
    let len = fs::metadata(copy.join("runs-index.jsonl")).unwrap().len();
    assert_eq!(mark["len"].as_u64(), Some(len));
    // A folder a copy brought along that the index does not name (the
    // count of run folders is one more than the mark's) is found.
    let again = s.path().join("again");
    copy_tree(&s.home(), &again);
    let sha = sha256_of("exhale \"hello\"\n");
    let id = "20991231T000000-aaaaaa";
    let dir = again.join("runs").join(id);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("run.json"),
        serde_json::json!({"id": id, "format": 1, "version": "1.0.0", "script": "hello.cig",
            "script_sha256": sha, "args": [], "cwd": "", "mode": "run",
            "started": "2099-12-31T00:00:00.000Z", "finished": "2099-12-31T00:00:00.000Z",
            "status": "ok", "burns": 0, "irreversible": 0})
        .to_string(),
    )
    .unwrap();
    assert_eq!(s.last_good_in(&again, "hello.cig"), "1.0.0");
}

/// A home with run folders and no index, one record of each kind cig
/// cannot read: cut short with nothing else on the disk, and damaged beside
/// a journal that holds a line. A start opens neither run's journal (a
/// journal that would block a reader for ever proves it, in
/// `tests/cli.rs`), so what the run was is said by the listing after it.
#[test]
fn a_start_with_no_index_leaves_a_damaged_run_to_the_next_listing() {
    let s = Sandbox::new();
    s.write("s.cig", "exhale 1\n");
    let runs = s.home().join("runs");
    let (quiet, burned) = ("20200101T000000-aaaaaa", "20200101T000001-bbbbbb");
    for id in [quiet, burned] {
        fs::create_dir_all(runs.join(id)).expect("a run's folder");
        fs::write(runs.join(id).join("run.json"), "{\"id\":").expect("a record cut short");
    }
    fs::write(runs.join(burned).join("journal.jsonl"), "{}\n").expect("a journal with a line");
    s.run("s.cig");
    let index = fs::read_to_string(s.home().join("runs-index.jsonl")).expect("the index");
    for id in [quiet, burned] {
        let line = index
            .lines()
            .find(|l| l.contains(id))
            .expect("the run has a line");
        let line: serde_json::Value = serde_json::from_str(line).expect("a line of the index");
        // Damaged, and nothing known of its `run.json`: no listing takes
        // this line for what the run was.
        assert_eq!(line["status"], "damaged", "{id}");
        assert_eq!(line["mtime_ns"], 0, "{id}");
    }
    let status = |id: &str| {
        let listed = s.runs();
        let run = listed.iter().find(|r| r["id"] == id);
        run.map(|r| r["status"].clone()).expect("the run is listed")
    };
    assert_eq!(status(quiet), "interrupted", "it burned nothing");
    assert_eq!(status(burned), "damaged");
    // The listing wrote what it found, and the next one says the same.
    assert_eq!(status(quiet), "interrupted");
}

#[test]
fn runs_that_end_at_once_leave_the_index_whole_and_the_newest_named() {
    let s = Sandbox::new();
    s.run("hello.cig");
    let children: Vec<_> = (0..8)
        .map(|_| {
            s.command(Path::new(env!("CARGO_BIN_EXE_cig")), &s.home())
                .args(["run", "--engine", "vm", "hello.cig"])
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .expect("start a run")
        })
        .collect();
    for child in children {
        let out = child.wait_with_output().expect("a run");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    // Every line is whole and the mark stands at the end.
    let index = fs::read_to_string(s.home().join("runs-index.jsonl")).unwrap();
    assert!(index.ends_with('\n'));
    for line in index.lines() {
        let v: serde_json::Value = serde_json::from_str(line).expect("a whole line");
        assert_eq!(v["op"], "set", "{line}");
    }
    assert_eq!(index.lines().count(), 18, "two lines a run");
    assert_eq!(
        s.mark_in(&s.home())["len"].as_u64(),
        Some(index.len() as u64)
    );
    // The script's file names the run that started last, whichever
    // ended last.
    let runs = s.runs();
    assert_eq!(runs.len(), 9);
    assert!(runs.iter().all(|r| r["status"] == "ok"), "{runs:?}");
    let newest = runs
        .iter()
        .map(|r| {
            (
                r["started"].as_str().unwrap().to_string(),
                r["id"].as_str().unwrap().to_string(),
            )
        })
        .max()
        .unwrap();
    let file = script_file(&s.home(), &sha256_of("exhale \"hello\"\n"));
    assert_eq!(
        (
            file["started"].as_str().unwrap().to_string(),
            file["id"].as_str().unwrap().to_string()
        ),
        newest
    );
}

/// The two lines cig 1.25.0 appends to the run index for a run that went
/// through, and the record it writes, as the released binary wrote them
/// (taken from a run of `exhale 1` in a scratch home on 2026-12-22). Only
/// what has to fit the home they are planted in is replaced: the run's id
/// and start, the record's time and size, the runs folder's stamp, and
/// the folder the script ran in.
#[cfg(unix)]
const OLDER_START_LINE: &str = r#"{"op":"set","mtime_ns":MTIME_A,"size":555,"dir_mtime_ns":DIR_MTIME,"dir_nlink":DIR_NLINK,"id":"RUN_ID","format":1,"version":"1.25.0","script":"s.cig","script_sha256":"6c6d7ce146c0ff0d488fb8e5f9d26568e0eb04fd751f6591fbcfb5bb3fb20b69","args":[],"cwd":"/work","mode":"run","started":"STARTED","finished":null,"status":"running","error":null,"burns":0,"irreversible":0,"rolled_back":false,"pid":1475025,"pid_started":"ticks:1576581","engine":{"engine":"tree"}}"#;
#[cfg(unix)]
const OLDER_END_LINE: &str = r#"{"op":"set","mtime_ns":MTIME_B,"size":SIZE_B,"dir_mtime_ns":DIR_MTIME,"dir_nlink":DIR_NLINK,"id":"RUN_ID","format":1,"version":"1.25.0","script":"s.cig","script_sha256":"6c6d7ce146c0ff0d488fb8e5f9d26568e0eb04fd751f6591fbcfb5bb3fb20b69","args":[],"cwd":"/work","mode":"run","started":"STARTED","finished":"STARTED","status":"ok","error":null,"burns":0,"irreversible":0,"rolled_back":false,"pid":1475025,"pid_started":"ticks:1576581","engine":{"engine":"tree"}}"#;
#[cfg(unix)]
const OLDER_RECORD: &str = r#"{
  "id": "RUN_ID",
  "format": 1,
  "version": "1.25.0",
  "script": "s.cig",
  "script_sha256": "6c6d7ce146c0ff0d488fb8e5f9d26568e0eb04fd751f6591fbcfb5bb3fb20b69",
  "args": [],
  "cwd": "/work",
  "mode": "run",
  "started": "STARTED",
  "finished": "STARTED",
  "status": "ok",
  "error": null,
  "burns": 0,
  "irreversible": 0,
  "rolled_back": false,
  "pid": 1475025,
  "pid_started": "ticks:1576581",
  "engine": {
    "engine": "tree"
  }
}"#;

/// A file's modified time in nanoseconds, as an index line carries it.
#[cfg(unix)]
fn mtime_ns(p: &Path) -> u64 {
    let t = fs::metadata(p).unwrap().modified().unwrap();
    t.duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos() as u64
}

/// A run by cig 1.25.0 in `home`: its folder and record, and its two
/// lines appended to the index with the runs folder's stamp, as that cig
/// leaves them. Nothing under `runs-good` is touched: it knows of none.
#[cfg(unix)]
fn a_run_by_1_25_0(home: &Path, id: &str, started: &str) {
    use std::io::Write;
    use std::os::unix::fs::MetadataExt;
    let runs = home.join("runs");
    let dir = runs.join(id);
    fs::create_dir_all(dir.join("snapshots")).unwrap();
    let record = OLDER_RECORD
        .replace("RUN_ID", id)
        .replace("STARTED", started);
    fs::write(dir.join("run.json"), &record).unwrap();
    fs::write(dir.join("journal.jsonl"), "").unwrap();
    let fit = |line: &str| {
        line.replace("RUN_ID", id)
            .replace("STARTED", started)
            .replace("DIR_MTIME", &mtime_ns(&runs).to_string())
            .replace(
                "DIR_NLINK",
                &fs::metadata(&runs).unwrap().nlink().to_string(),
            )
            .replace("MTIME_A", "1797949843482451869")
            .replace("MTIME_B", &mtime_ns(&dir.join("run.json")).to_string())
            .replace("SIZE_B", &record.len().to_string())
    };
    let mut index = fs::OpenOptions::new()
        .append(true)
        .open(home.join("runs-index.jsonl"))
        .unwrap();
    for line in [OLDER_START_LINE, OLDER_END_LINE] {
        index.write_all(fit(line).as_bytes()).unwrap();
        index.write_all(b"\n").unwrap();
    }
}

#[cfg(unix)]
#[test]
fn what_cig_1_25_0_writes_into_the_home_is_read_by_the_next_start() {
    let s = Sandbox::new();
    s.write("s.cig", "exhale 1\n");
    assert_eq!(
        sha256_of("exhale 1\n"),
        "6c6d7ce146c0ff0d488fb8e5f9d26568e0eb04fd751f6591fbcfb5bb3fb20b69"
    );
    // This cig's run first: the script's file names it.
    s.run("s.cig");
    assert_eq!(
        s.last_good_in(&s.home(), "s.cig"),
        env!("CARGO_PKG_VERSION")
    );
    let mark = fs::read(s.home().join("runs-good").join("mark")).unwrap();
    // Then a later run by 1.25.0, as a pin hands a script to it.
    a_run_by_1_25_0(
        &s.home(),
        "20991231T000000-5d35e3",
        "2099-12-31T00:00:00.000Z",
    );
    assert_eq!(s.last_good_in(&s.home(), "s.cig"), "1.25.0");
    // Its two lines were past the mark and were folded in by the look,
    // which wrote nothing.
    assert_eq!(
        fs::read(s.home().join("runs-good").join("mark")).unwrap(),
        mark
    );
    // The listing shows the older cig's run as it shows any.
    let runs = s.runs();
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0]["id"], "20991231T000000-5d35e3");
    assert_eq!(runs[0]["version"], "1.25.0");
    // This cig's next append accounts for them: the mark is at the end and
    // the script's file names the older cig's run, which started later.
    s.run("hello.cig");
    let len = fs::metadata(s.home().join("runs-index.jsonl"))
        .unwrap()
        .len();
    assert_eq!(s.mark_in(&s.home())["len"].as_u64(), Some(len));
    let sha = sha256_of("exhale 1\n");
    assert_eq!(script_file(&s.home(), &sha)["id"], "20991231T000000-5d35e3");
    assert_eq!(s.last_good_in(&s.home(), "s.cig"), "1.25.0");
    // 1.25.0 compacts on its own appends: the index is a new file with a
    // line a run, and it writes the size beside it. The files are made
    // again from the index's text, and say the same.
    let index = s.home().join("runs-index.jsonl");
    let text = fs::read_to_string(&index).unwrap();
    let mut last: Vec<(String, &str)> = Vec::new();
    for line in text.lines() {
        let v: serde_json::Value = serde_json::from_str(line).unwrap();
        let id = v["id"].as_str().unwrap().to_string();
        last.retain(|(known, _)| *known != id);
        last.push((id, line));
    }
    last.sort_by_key(|(_, line)| {
        let v: serde_json::Value = serde_json::from_str(line).unwrap();
        v["started"].as_str().unwrap().to_string()
    });
    let fresh: String = last.iter().map(|(_, l)| format!("{l}\n")).collect();
    let tmp = s.home().join("runs-index.jsonl.tmp");
    fs::write(&tmp, &fresh).unwrap();
    fs::rename(&tmp, &index).unwrap();
    fs::write(
        s.home().join("runs-index.fresh"),
        format!("{}\n", fresh.len()),
    )
    .unwrap();
    fs::remove_file(s.home().join("runs-good").join(&sha[..2]).join(&sha)).unwrap();
    assert_eq!(s.last_good_in(&s.home(), "s.cig"), "1.25.0");
    assert_eq!(
        s.mark_in(&s.home())["len"].as_u64(),
        Some(fresh.len() as u64)
    );
    assert_eq!(script_file(&s.home(), &sha)["id"], "20991231T000000-5d35e3");
    assert_eq!(s.runs().len(), 3);
}

/// Everything below `dir`, by its path: a file's bytes, and none for a
/// folder or a pipe.
#[cfg(target_os = "linux")]
fn tree_of(dir: &Path) -> std::collections::BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut out = std::collections::BTreeMap::new();
    let mut to_do = vec![dir.to_path_buf()];
    while let Some(at) = to_do.pop() {
        for entry in fs::read_dir(&at).expect("a folder") {
            let entry = entry.expect("an entry");
            let kind = entry.file_type().expect("a kind");
            if kind.is_dir() {
                to_do.push(entry.path());
            }
            let bytes = kind
                .is_file()
                .then(|| fs::read(entry.path()).expect("a file"));
            let rel = entry.path().strip_prefix(dir).expect("below").to_path_buf();
            out.insert(rel, bytes);
        }
    }
    out
}

/// A move to another disk is all or nothing. One that fails half way has
/// moved nothing: the rollback behind it took the original away to make room
/// for the half that had arrived, up to 1.26.0. A pipe in the folder ends the
/// copy here, as a disk that is full does.
#[cfg(target_os = "linux")]
#[test]
fn a_move_to_another_disk_that_fails_half_way_leaves_the_original_alone() {
    use std::os::unix::fs::MetadataExt;
    let s = Sandbox::new();
    let Ok(other) = tempfile::tempdir_in("/dev/shm") else {
        eprintln!("no /dev/shm here: a move across disks is not tried");
        return;
    };
    let disk = |p: &Path| fs::metadata(p).expect("a folder").dev();
    if disk(other.path()) == disk(s.path()) {
        eprintln!("/dev/shm is no other disk here: a move across disks is not tried");
        return;
    }
    let folder = s.path().join("folder");
    fs::create_dir_all(folder.join("deep")).unwrap();
    for name in ["a.txt", "b.txt", "deep/c.txt", "z.txt"] {
        fs::write(folder.join(name), name.repeat(500)).unwrap();
    }
    let before = tree_of(&folder);
    let to = other.path().join("moved");
    s.write(
        "mv.cig",
        &format!("burn {{ fs.mv(\"folder\", \"{}\") }}\n", to.display()),
    );
    // Whole, it arrives whole, and comes back.
    s.run("mv.cig");
    assert!(!folder.exists());
    assert_eq!(tree_of(&to), before);
    let id = s.runs()[0]["id"].as_str().unwrap().to_string();
    let out = s.cig(&["unburn", &id]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(tree_of(&folder), before);
    assert_eq!(fs::read_dir(other.path()).unwrap().count(), 0);
    // With a pipe in it the copy ends in the middle.
    let made = Command::new("mkfifo").arg(folder.join("p")).status();
    assert!(made.expect("mkfifo").success());
    let before = tree_of(&folder);
    let out = s.cig(&["run", "--engine", "vm", "mv.cig"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("E508"));
    assert_eq!(tree_of(&folder), before, "the original is as it was");
    assert_eq!(
        fs::read_dir(other.path()).unwrap().count(),
        0,
        "nothing of the copy is left"
    );
}

/// A file that was moved into a folder, and the folder moved on: `unburn`
/// refused the run (E703) as if the file were gone.
#[test]
fn a_file_in_a_folder_that_moved_on_comes_back_with_it() {
    let s = Sandbox::new();
    fs::create_dir_all(s.path().join("folder")).unwrap();
    s.write("a.txt", "a");
    s.write("folder/in.txt", "in");
    s.write(
        "mv.cig",
        "burn { fs.mv(\"a.txt\", \"folder/a.txt\") }\nburn { fs.mv(\"folder\", \"elsewhere\") }\n",
    );
    s.run("mv.cig");
    let id = s.runs()[0]["id"].as_str().unwrap().to_string();
    let out = s.cig(&["unburn", &id]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let read = |p: &str| fs::read_to_string(s.path().join(p)).ok();
    assert_eq!(read("a.txt").as_deref(), Some("a"));
    assert_eq!(read("folder/in.txt").as_deref(), Some("in"));
    assert_eq!(read("folder/a.txt"), None);
    assert!(!s.path().join("elsewhere").exists());
}

/// A journal on a disk that is full has whole lines only: what is left of
/// one that did not fit goes, and the next one follows the last whole line.
/// (A limit on a file's size stands in for the disk.)
#[cfg(unix)]
#[test]
fn a_journal_that_runs_out_of_room_keeps_no_half_line() {
    let s = Sandbox::new();
    s.write(
        "many.cig",
        "for i in 0..400 {\n  burn { fs.write_text(\"f${i}.txt\", \"x\") }\n}\n",
    );
    let mut room = 16;
    // Where the limit cuts a line depends on the paths: a few of them.
    while room < 24 {
        let limited = format!(
            "trap '' XFSZ; ulimit -f {room}; exec {:?} run --engine vm many.cig",
            env!("CARGO_BIN_EXE_cig")
        );
        let home = s.path().join(format!("home-{room}"));
        let out = s
            .command(Path::new("bash"), &home)
            .args(["-c", &limited])
            .output()
            .expect("run bash");
        assert!(!out.status.success(), "it had room for all 400");
        let left: Vec<_> = fs::read_dir(s.path())
            .unwrap()
            .filter_map(|e| e.unwrap().file_name().into_string().ok())
            .filter(|n| n.starts_with('f'))
            .collect();
        assert!(left.is_empty(), "the rollback left {left:?}");
        let run = fs::read_dir(home.join("runs")).unwrap().next().unwrap();
        let journal = fs::read_to_string(run.unwrap().path().join("journal.jsonl")).unwrap();
        assert!(
            journal.ends_with('\n'),
            "half a line: {:?}",
            journal.lines().last()
        );
        for line in journal.lines() {
            serde_json::from_str::<serde_json::Value>(line).expect("a whole line");
        }
        let out = s.cig_in(&home, &["runs", "--verify", "--deep"]);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
        room += 1;
    }
}

/// A run that burned nothing, whose empty journal a power cut took with its
/// name: there is nothing wrong with it, and `--verify --deep` says so.
#[test]
fn a_run_that_burned_nothing_and_lost_its_journal_is_no_problem() {
    let s = Sandbox::new();
    s.run("hello.cig");
    let id = s.runs()[0]["id"].as_str().unwrap().to_string();
    fs::remove_file(s.home().join("runs").join(&id).join("journal.jsonl")).unwrap();
    for args in [
        &["runs", "--verify", "--deep"][..],
        &["runs", "--verify"][..],
    ] {
        let out = s.cig(args);
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stdout)
        );
    }
}
