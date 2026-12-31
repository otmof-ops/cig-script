// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! A script that says a lot into a file or a pipe has its lines gathered (`src/said.rs`).
//! Nobody outside can tell: these tests are somebody outside. Each script here says enough
//! lines, fast enough, to have a block before it does what the test looks at.

#![cfg(unix)]

use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Read};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

struct Place(tempfile::TempDir);

impl Place {
    fn new() -> Place {
        Place(tempfile::tempdir().expect("a folder"))
    }

    fn at(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }

    /// `cig run` on this script, in a home of its own.
    fn cig(&self, script: &str) -> Command {
        let path = self.at("script.cig");
        fs::write(&path, script).expect("the script");
        let bin = std::env::var_os("CIG_TEST_BIN");
        let mut cig = Command::new(bin.unwrap_or_else(|| env!("CARGO_BIN_EXE_cig").into()));
        cig.arg("run").arg(path).current_dir(self.0.path());
        cig.env("HOME", self.at("home"));
        cig.env("CIGSCRIPT_HOME", self.at("home/cig"));
        cig.env("CIG_SEAL_KEY", "file").env("CIG_WARM", "off");
        cig.stdin(Stdio::null());
        cig
    }

    /// What a run of it leaves in one file for both outputs, and its status.
    fn both_in_one(&self, script: &str) -> (String, Option<i32>) {
        let path = self.at("both.txt");
        let to = File::create(&path).expect("a file");
        let mut cig = self.cig(script);
        cig.stdout(to.try_clone().expect("the same file"));
        let status = cig.stderr(to).status().expect("cig runs");
        (read(&path), status.code())
    }
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

fn lines(name: &str, n: usize) -> String {
    (0..n).map(|i| format!("{name} {i}\n")).collect()
}

/// Lines in a hurry: more than it takes to have a block.
const SAYS: &str = "for i in 0..700 { exhale \"a\", i }\n";

#[test]
fn a_hundred_thousand_lines_are_the_same_bytes() {
    let place = Place::new();
    let mut cig = place.cig("for i in 0..100000 { exhale \"line\", i }\n");
    let out = cig.output().expect("cig runs");
    assert!(out.status.success(), "{out:?}");
    assert!(
        out.stdout == lines("line", 100_000).as_bytes(),
        "they differ"
    );
}

/// The script counts the calls that write, itself: without blocks there's one for each line.
#[test]
#[cfg(target_os = "linux")]
fn lines_are_gathered_and_not_written_one_by_one() {
    let place = Place::new();
    let mut cig = place.cig(
        "for i in 0..20000 { exhale i }\n\
         for l in fs.read_lines(\"/proc/self/io\") { if l.starts_with(\"syscw\") { log.info(l) } }\n",
    );
    let out = cig.output().expect("cig runs");
    let said = String::from_utf8_lossy(&out.stderr).into_owned();
    let calls = said
        .split("syscw: ")
        .nth(1)
        .and_then(|n| n.trim().parse::<u32>().ok());
    let calls = calls.unwrap_or_else(|| panic!("no count in {said:?}"));
    // Some hundred lines before the first block, and one call for each 32 KB or 5 ms.
    assert!(
        (100..2_000).contains(&calls),
        "{calls} calls for 20,000 lines"
    );
}

#[test]
fn standard_error_stands_behind_what_was_said_before_it() {
    let place = Place::new();
    let script = format!(
        "{SAYS}log.info(\"in between\")\n{SAYS}log.warn(\"and once more\")\nexhale \"last\"\n"
    );
    let (both, status) = place.both_in_one(&script);
    assert_eq!(status, Some(0), "{both}");
    let a = lines("a", 700);
    let want = [
        &a,
        "info: in between\n",
        &a,
        "warn: and once more\n",
        "last\n",
    ]
    .concat();
    assert_eq!(both, want);
}

#[test]
fn an_error_stands_behind_all_that_was_said() {
    let place = Place::new();
    let (both, status) = place.both_in_one(&format!("{SAYS}cough \"no\"\n"));
    assert_ne!(status, Some(0));
    let (said, error) = both.split_at(lines("a", 700).len());
    assert_eq!(said, lines("a", 700));
    assert!(error.contains("no") && error.contains("error"), "{error}");
}

/// A child process writes to the same file.
#[test]
fn a_child_process_speaks_behind_what_was_said_before_it() {
    let place = Place::new();
    let run = "burn (\"a child\") { proc.run(\"sh\", [\"-c\", \"echo child\"], {stream: true}) }\n";
    let (both, status) = place.both_in_one(&format!("{SAYS}{run}exhale \"last\"\n"));
    assert_eq!(status, Some(0), "{both}");
    let said = lines("a", 700);
    assert!(
        both.starts_with(&said),
        "something came before the last line"
    );
    let rest = both.strip_prefix(said.as_str()).unwrap_or_default();
    let (child, last) = (rest.find("child\n"), rest.find("last\n"));
    assert!(child.is_some() && child < last, "{rest}");
}

/// What a script changes can be seen by somebody who reads along: the file isn't there
/// before the last line that was said in front of it.
#[test]
fn an_effect_comes_behind_what_was_said_before_it() {
    let place = Place::new();
    let mut cig = place.cig(&format!(
        "{SAYS}burn (\"a file\") {{ fs.write_text(\"there.txt\", \"x\") }}\ntime.sleep_ms(300)\n"
    ));
    let mut child = cig.stdout(Stdio::piped()).spawn().expect("cig runs");
    let mut pipe = child.stdout.take().expect("a pipe");
    let end = Instant::now() + Duration::from_secs(20);
    while !place.at("there.txt").exists() && Instant::now() < end {
        std::thread::yield_now();
    }
    // To read would wait for what isn't there yet.
    let mut there: libc::c_int = 0;
    // SAFETY: it writes one number, and the pipe is open.
    let asked = unsafe { libc::ioctl(pipe.as_raw_fd(), libc::FIONREAD, &mut there) };
    assert_eq!((asked, there), (0, lines("a", 700).len() as libc::c_int));
    let mut said = String::new();
    pipe.read_to_string(&mut said).expect("all of it");
    assert_eq!(said, lines("a", 700));
    assert!(child.wait().expect("it ends").success());
}

/// Nobody takes away what was said a moment ago.
#[test]
fn a_script_that_is_killed_has_said_what_it_said() {
    let place = Place::new();
    let path = place.at("out.txt");
    let mut cig = place.cig(&format!("{SAYS}time.sleep_ms(60000)\n"));
    let mut child = cig
        .stdout(File::create(&path).expect("a file"))
        .spawn()
        .expect("cig runs");
    let (want, end) = (lines("a", 700), Instant::now() + Duration::from_secs(20));
    while read(&path) != want && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
    }
    child.kill().expect("it can be killed");
    child.wait().expect("it ends");
    assert_eq!(read(&path), want);
}

/// A script that asks and waits for an answer has asked.
#[test]
fn a_question_is_out_before_the_answer_is_read() {
    let place = Place::new();
    let mut cig = place.cig(&format!(
        "{SAYS}exhale \"who?\"\nexhale \"hello\", stdin().trim()\n"
    ));
    let mut child = cig
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("cig runs");
    let mut reader = BufReader::new(child.stdout.take().expect("a pipe"));
    let mut line = String::new();
    while line != "who?\n" {
        line.clear();
        assert_ne!(
            reader.read_line(&mut line).expect("a line"),
            0,
            "it never asked"
        );
    }
    let mut to = child.stdin.take().expect("a pipe");
    std::io::Write::write_all(&mut to, b"you\n").expect("the answer");
    drop(to);
    line.clear();
    reader.read_to_string(&mut line).expect("the rest");
    assert_eq!(line, "hello you\n");
    assert!(child.wait().expect("it ends").success());
}

/// The reader went away: the script ends quietly, and before its next effect.
#[test]
fn nothing_happens_any_more_when_nobody_reads() {
    let place = Place::new();
    let mut cig = place.cig(&format!(
        "{SAYS}time.sleep_ms(200)\nfor i in 0..200 {{ exhale \"b\", i }}\nburn (\"a file\") {{ fs.write_text(\"there.txt\", \"x\") }}\n"
    ));
    let mut child = cig
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("cig runs");
    let mut reader = BufReader::new(child.stdout.take().expect("a pipe"));
    let mut said = String::new();
    for _ in 0..700 {
        reader.read_line(&mut said).expect("a line");
    }
    drop(reader);
    let mut error = String::new();
    child
        .stderr
        .take()
        .expect("a pipe")
        .read_to_string(&mut error)
        .expect("what it says");
    assert_eq!(child.wait().expect("it ends").code(), Some(0), "{error}");
    assert_eq!((said, error.as_str()), (lines("a", 700), ""));
    assert!(
        !place.at("there.txt").exists(),
        "the file was written all the same"
    );
}

/// What `yes | head` does: a script that never ends does when nobody reads any more.
#[test]
fn an_endless_script_ends_when_its_reader_goes() {
    let place = Place::new();
    let mut cig = place.cig("roll i = 0\nwhile true {\n  exhale \"y\", i\n  i += 1\n}\n");
    let cig = cig.env("CIG_MAX_STEPS", "0").stdout(Stdio::piped());
    let mut child = cig.stderr(Stdio::piped()).spawn().expect("cig runs");
    let mut reader = BufReader::new(child.stdout.take().expect("a pipe"));
    let mut line = String::new();
    for _ in 0..5_000 {
        line.clear();
        reader.read_line(&mut line).expect("a line");
    }
    assert_eq!(line, "y 4999\n");
    drop(reader);
    let end = Instant::now() + Duration::from_secs(20);
    while child.try_wait().expect("it can be asked").is_none() {
        if Instant::now() > end {
            child.kill().expect("it can be killed");
            panic!("it went on for twenty seconds");
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let out = child.wait_with_output().expect("it has ended");
    let error = String::from_utf8_lossy(&out.stderr);
    assert_eq!((out.status.code(), &*error), (Some(0), ""));
}

/// A disk that is full is an error of the script, for its last lines as for any other, and
/// also where it asks to end. An error of its own is the one that's told.
#[test]
fn lines_that_go_nowhere_are_an_error() {
    use std::os::unix::process::CommandExt as _;
    let place = Place::new();
    let full = "could not write output";
    // There's room for all but the last lines.
    let says = "for i in 0..4000 { exhale \"a\", i }\n";
    let room = lines("a", 4000).len() as u64 - 100;
    let run = |ends: &str| {
        let mut cig = place.cig(&format!("{says}{ends}"));
        // SAFETY: both calls may be made between a fork and what it runs. A file that would
        // be longer than this is an error then, and no longer a signal.
        unsafe {
            cig.pre_exec(move || {
                libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
                let most = libc::rlimit {
                    rlim_cur: room as libc::rlim_t,
                    rlim_max: room as libc::rlim_t,
                };
                match libc::setrlimit(libc::RLIMIT_FSIZE, &most) {
                    0 => Ok(()),
                    _ => Err(std::io::Error::last_os_error()),
                }
            });
        }
        let to = File::create(place.at("out.txt")).expect("a file");
        let out = cig.stdout(to).output().expect("cig runs");
        let error = String::from_utf8_lossy(&out.stderr).into_owned();
        assert_eq!(out.status.code(), Some(1), "{ends}: {error}");
        error
    };
    for ends in ["", "log.info(1)\n", "exit(0)\n", "exit(3)\n"] {
        let error = run(ends);
        assert!(error.contains(full), "{ends}: {error}");
    }
    // A machine that has other things to do for some milliseconds writes the last lines before
    // the script gets to its own error, and then the disk's comes first. One run in twenty
    // is quick enough.
    let own = |error: String| {
        let is_own = error.contains("its own");
        assert!(is_own || error.contains(full), "{error}");
        is_own
    };
    assert!((0..20).any(|_| own(run("cough \"its own\"\n"))));
}

/// A script that reads the file its output goes to finds all that it said.
#[test]
fn a_script_can_read_what_it_has_said() {
    let place = Place::new();
    let path = place.at("out.txt");
    let reads = "stick t = fs.read_text(\"out.txt\")\nstick n = fs.size(\"out.txt\")\n";
    let mut cig = place.cig(&format!("{SAYS}{reads}exhale t.len(), n\n"));
    let to = File::create(&path).expect("a file");
    assert!(cig.stdout(to).status().expect("cig runs").success());
    let said = lines("a", 700);
    assert_eq!(read(&path), format!("{said}{0} {0}\n", said.len()));
}

/// Two that write to one file, by turns: what the other one appended stays where it is.
#[test]
fn a_file_that_is_appended_to_has_whole_lines() {
    let place = Place::new();
    let path = place.at("log.txt");
    fs::write(&path, "first\n").expect("a file");
    let to = OpenOptions::new()
        .append(true)
        .open(&path)
        .expect("the file");
    let status = place.cig(SAYS).stdout(to).status().expect("cig runs");
    assert!(status.success());
    assert_eq!(read(&path), ["first\n", &lines("a", 700)].concat());
}
