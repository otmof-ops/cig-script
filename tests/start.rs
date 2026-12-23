// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! What a start does of its own, held with the real binary (#306): each
//! thing is looked for once and read in one piece, a folder that is there
//! is not made again, and a process that is done ends.
//!
//! The trace needs Linux and `strace`. Where there is none that test says
//! so and holds nothing; `CIG_REQUIRE_START_TRACE=1` turns that into a
//! failure.

#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;
use wait_timeout::ChildExt;

struct Sandbox {
    dir: tempfile::TempDir,
}

impl Sandbox {
    fn new() -> Sandbox {
        let dir = tempfile::tempdir().expect("a scratch folder");
        Sandbox { dir }
    }

    /// The sandbox's folder, with no link in its path: a trace names it so.
    fn path(&self) -> PathBuf {
        self.dir.path().canonicalize().expect("the scratch folder")
    }

    fn write(&self, name: &str, text: &str) -> PathBuf {
        let file = self.path().join(name);
        fs::create_dir_all(file.parent().expect("a folder")).expect("make its folder");
        fs::write(&file, text).expect("write a script");
        file
    }

    fn command(&self, exe: &str) -> Command {
        let mut c = Command::new(exe);
        let dir = self.path();
        c.current_dir(&dir)
            .env("HOME", &dir)
            .env("CIGSCRIPT_HOME", dir.join("home"))
            .env("CIG_KEYS_DIR", dir.join("keys"))
            .env("XDG_CONFIG_HOME", dir.join("config"))
            .env("NO_COLOR", "1")
            .env("CIG_SEAL_KEY", "file")
            .env("CIG_AUTO_LOWER", "off")
            .env("CIG_WARM", "off")
            .env("CIG_DOCTOR", "0")
            .env("CIG_REPORTS", "never")
            .env("CIG_INTERNAL_TRACKER_DIR", dir.join("tracker"))
            .env_remove("CI")
            .env_remove("CIG_ENGINE")
            .env_remove("CIG_MAX_STEPS")
            .env_remove("CIG_DISPATCHED");
        c
    }
}

fn can_trace() -> bool {
    let there = Command::new("strace")
        .arg("-V")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if cfg!(target_os = "linux") && there {
        return true;
    }
    assert!(
        std::env::var_os("CIG_REQUIRE_START_TRACE").is_none(),
        "strace is not installed"
    );
    eprintln!("skipped: strace is not installed");
    false
}

/// The system calls of one `cig run --engine vm SCRIPT` that name a file,
/// read one, move in one or give memory back, a line each: `call(args) =
/// result`, with the path of every descriptor in it.
fn traced(s: &Sandbox, script: &Path) -> Vec<String> {
    let trace = s.path().join("strace.txt");
    let mut child = s
        .command("strace")
        .args(["-f", "-y", "-s", "0", "-e"])
        .arg("trace=%file,read,pread64,lseek,madvise,exit_group")
        .arg("-o")
        .arg(&trace)
        .arg(env!("CARGO_BIN_EXE_cig"))
        .args(["run", "--engine", "vm"])
        .arg(script)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start strace");
    let status = child
        .wait_timeout(Duration::from_secs(120))
        .expect("wait")
        .expect("the script did not finish in 120 s");
    assert!(status.success(), "the script failed under strace");
    let text = fs::read_to_string(&trace).expect("strace output");
    // `PID call(args) = result`.
    let calls = text.lines().filter_map(|l| l.split_once(' '));
    let calls = calls.map(|(_, call)| call.trim_start().to_string());
    calls.collect()
}

#[test]
fn a_start_asks_for_each_thing_once_and_reads_it_in_one_piece() {
    if !can_trace() {
        return;
    }
    let s = Sandbox::new();
    // Deep enough that a second look up the tree would show, and longer
    // than the pieces a reader that knows no length takes.
    let line = "exhale \"hello\"  # the only thing this script does, said at some length\n";
    let script = s.write("a/b/c/hello.cig", &line.repeat(4));
    for _ in 0..2 {
        let done = s
            .command(env!("CARGO_BIN_EXE_cig"))
            .args(["run", "--engine", "vm"])
            .arg(&script)
            .stdout(Stdio::null())
            .status();
        assert!(done.expect("run cig").success());
    }
    let calls = traced(&s, &script);
    let all = calls.join("\n");
    let having = |what: &[&str]| -> Vec<&String> {
        let has = |call: &&String| what.iter().all(|w| call.contains(w));
        calls.iter().filter(has).collect()
    };
    let opened = |path: &str| {
        let quoted = format!("\"{path}\"");
        let opens = having(&["open", &quoted]);
        opens.iter().filter(|c| c.starts_with("open")).count()
    };

    // The script: one open, and one read beside the one that finds the end.
    let name = script.to_string_lossy();
    assert_eq!(opened(&name), 1, "{all}");
    let reads = having(&["read(", &format!("<{name}>")]).len();
    assert!(reads <= 2, "the script came in {reads} reads:\n{all}");

    // The version file is looked for in each folder above it, once.
    let mut folder = script.parent();
    while let Some(dir) = folder {
        let file = dir.join(".cig-version");
        assert_eq!(opened(&file.to_string_lossy()), 1, "{file:?}:\n{all}");
        folder = dir.parent();
    }

    // Its own file, read at the places it names with no call to go there.
    let own = env!("CARGO_BIN_EXE_cig");
    assert_eq!(opened("/proc/self/exe"), 1, "{all}");
    assert_eq!(having(&["lseek(", own]).len(), 0, "{all}");
    let reads = having(&["read64(", own]).len();
    assert!(reads <= 4, "its own file in {reads} reads:\n{all}");
    assert_eq!(having(&["cig.exe.old"]).len(), 0, "{all}");

    // Who it is, from one file of `/proc`.
    assert_eq!(having(&["/proc/", "/comm"]).len(), 0, "{all}");
    let reads = having(&["read(", "/proc/", "/stat>"]).len();
    assert!(reads <= 2, "who it is in {reads} reads:\n{all}");

    // No folder is made that is there, and the home's mode is left alone.
    assert_eq!(having(&["mkdir", "EEXIST"]).len(), 0, "{all}");
    assert_eq!(having(&["chmod"]).len(), 0, "{all}");

    // Where cig has its own allocator, nothing is given back at the end.
    if cfg!(target_env = "musl") {
        assert_eq!(having(&["madvise(", "MADV_DONTNEED"]).len(), 0, "{all}");
    }
}

/// A process that left its hop's group outlives the hop's timeout and
/// holds the stream cig was showing: the run ends when its script does,
/// with everything the script printed.
#[cfg(target_os = "linux")]
#[test]
fn a_run_ends_with_its_script_whoever_still_holds_a_stream_it_shows() {
    let s = Sandbox::new();
    // Told from any other by its length, to be stopped at the end.
    let left = format!("sleep 41.{}", std::process::id());
    let hop = format!("setsid {left} & echo now; sleep 40");
    let script = s.write(
        "left.cig",
        &format!(
            "burn {{\n  try {{\n    proc.run(\"sh\", [\"-c\", \"{hop}\"], {{stream: true, timeout_ms: 500, grace_ms: 100}})\n  }} ashtray err {{\n    exhale \"stopped\"\n  }}\n}}\nexhale \"done\"\n"
        ),
    );
    let mut child = s
        .command(env!("CARGO_BIN_EXE_cig"))
        .arg("run")
        .arg(&script)
        .stdout(fs::File::create(s.path().join("out.txt")).expect("a file"))
        .stderr(Stdio::null())
        .spawn()
        .expect("run cig");
    let ended = child.wait_timeout(Duration::from_secs(20)).expect("wait");
    if ended.is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
    let _ = Command::new("pkill").args(["-f", &left]).status();
    let said = fs::read_to_string(s.path().join("out.txt")).expect("what it printed");
    assert!(
        ended.is_some_and(|status| status.success()),
        "it waited: {said:?}"
    );
    assert_eq!(said, "now\nstopped\ndone\n");
}
