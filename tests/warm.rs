// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! A script whose kept profile has settled is warmed by its own run
//! (decision 0009): which run starts `cig cherry __warm`, which runs start
//! nothing, which compiler the process may start, and what it leaves
//! where the compiler fails, hangs, lies or is killed.
//!
//! Every test starts a child `cig` in a tin of its own with
//! `CIG_SEAL_KEY=file`. The compiler is a stand-in, as in
//! `tests/cherry.rs`: a shell script named `cig-cherry` that logs each
//! start with its arguments, answers `--versions` with this build's own
//! constants and the line `auto 1`, and for `entries` and `bodies` does
//! what the test says. Unless a test puts it elsewhere it lies in
//! `$CIGSCRIPT_HOME/bin`, one of cig's own places. The section it gives
//! back is `cig_native::fixture::stopping_section`: bodies that each
//! stop where they are entered, which is a correct body for any
//! function.
//!
//! A run is told to wait for the process (`CIG_WARM=wait`) wherever a
//! test reads what the process left; the tests of not waiting use the
//! default. `CIG_INTERNAL_WARM_LOG` names a file each `cig cherry __warm`
//! appends a line to when it starts and one when it ends, so a test
//! counts processes and not only compilers.

// Where a run starts a compiler by itself: Linux and macOS (`WARMS_ITSELF`
// in `src/native.rs`), and on both a script's runs are timed (`TIMES`). A
// test that reads what only Linux has says so and is Linux's: `/proc`,
// `strace` and the idle scheduling class.
#![cfg(all(
    any(target_os = "linux", target_os = "macos"),
    any(target_arch = "x86_64", target_arch = "aarch64")
))]

use cigscript::cig_native::{self, Arch};
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

mod corpus_run;
use corpus_run::{sandboxed, Tin};

/// `sum` turns its loop 100,000 times: 200,000 steps in one run, and a run asks after 225,000.
const HOT: &str =
    "pull sum(n) {\n  roll t = 0\n  for i in 0..n {\n    t += i\n  }\n  snuff t\n}\nexhale sum(100000)\n";

/// The same with another count: another text, so another module.
const HOT_TOO: &str =
    "pull sum(n) {\n  roll t = 0\n  for i in 0..n {\n    t += i\n  }\n  snuff t\n}\nexhale sum(100001)\n";

/// `sum` takes 120,000 steps in one run: enough for a script this short.
const MILD: &str =
    "pull sum(n) {\n  roll t = 0\n  for i in 0..n {\n    t += i\n  }\n  snuff t\n}\nexhale sum(60000)\n";

/// No function of it takes a sample.
const COLD: &str = "pull sum(n) {\n  roll t = 0\n  for i in 0..n {\n    t += i\n  }\n  snuff t\n}\nexhale sum(10)\n";

/// [`MILD`] after 100 kB of comments: a script that long is asked about
/// where a function took 130,000 steps in one run, and `sum` takes 120,000.
fn mild_and_long() -> String {
    after_comments(100_000, MILD)
}

/// `script` after `bytes` of comments, at least.
fn after_comments(bytes: usize, script: &str) -> String {
    let comment = "# a line that says nothing and makes the script a line longer\n";
    comment.repeat(bytes / comment.len() + 1) + script
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).to_string()
}

fn host() -> Arch {
    Arch::host().expect("a machine with a loader")
}

fn machine() -> &'static str {
    match host() {
        Arch::X86_64 => "x86-64",
        Arch::Aarch64 => "aarch64",
    }
}

/// A script's module, lowered as `cig run` lowers it, and its hash.
fn module_of(source: &str) -> (Vec<u8>, [u8; 32]) {
    let program = cigscript::syntax::parse(source).expect("parses");
    assert!(cigscript::check::check(&program, &[]).ok(), "checks");
    let bytes = cigscript::lower::module_bytes(&program, "").expect("lowers");
    let hash = cigscript::cig_bytecode::module_hash(&bytes).expect("a module's hash");
    (bytes, hash)
}

/// The section a compiler would give for `source`: a body that stops at
/// once for each of its functions.
fn stopping(source: &str) -> Vec<u8> {
    let (bytes, _) = module_of(source);
    let functions = cigscript::cig_bytecode::Reader::open(bytes)
        .expect("reads")
        .len() as u32;
    stopping_in(source, functions)
}

/// The same for the first `functions` of them alone, the top level among those.
fn stopping_in(source: &str, functions: u32) -> Vec<u8> {
    let (_, hash) = module_of(source);
    let funcs: Vec<u32> = (0..functions).collect();
    cig_native::fixture::stopping_section(host(), hash, &funcs)
        .expect("a loader here")
        .to_bytes()
        .expect("a section")
}

/// What `cig-cherry --versions` prints for a compiler built against this
/// cig; with `auto`, one that takes `--auto`.
fn versions(auto: bool) -> String {
    format!(
        "cig-cherry 0.0.0\ncigscript {}\nlowering {}\nlevel {}\nbytecode {}\nsection {}\ninterface {}\ngenerator stand-in-1\narch x86-64 aarch64{}",
        cigscript::VERSION,
        cigscript::lower::VERSION,
        cigscript::lower::DEFAULT_LEVEL,
        cigscript::cig_bytecode::FORMAT_VERSION,
        cig_native::VERSION,
        cig_native::INTERFACE,
        if auto { "\nauto 1" } else { "" },
    )
}

/// The shell that prints `text`.
fn print(text: &str) -> String {
    format!("cat <<'VERSIONS'\n{text}\nVERSIONS")
}

/// A tin, and a folder with `s.cig` in it that is the run's home too.
struct Place {
    tin: Tin,
    cwd: tempfile::TempDir,
}

impl Place {
    fn new(script: &str) -> Place {
        let cwd = tempfile::tempdir().expect("tempdir");
        fs::write(cwd.path().join("s.cig"), script).expect("the script");
        fs::create_dir_all(cwd.path().join("path")).expect("a PATH folder");
        Place {
            tin: Tin::new(),
            cwd,
        }
    }

    fn at(&self, name: &str) -> PathBuf {
        self.cwd.path().join(name)
    }

    /// `cig ARGS` on `cig`, in this place: its home and keys are the
    /// tin's, `PATH` is a folder of the place's own, and no variable of
    /// the caller's that this file's tests turn reaches it.
    fn command_on(&self, cig: &Path, args: &[&str], vars: &[(&str, &str)]) -> Command {
        let mut command = sandboxed(cig, self.cwd.path(), &self.tin);
        command
            .args(args)
            .env("PATH", self.at("path"))
            .env("CIG_INTERNAL_WARM_LOG", self.at("warm-log"))
            .env_remove("CIG_PROFILE")
            .env_remove("CIG_WARM")
            .env_remove("CIG_NATIVE")
            .env_remove("CIG_AUTO_LOWER")
            .env_remove("CIG_VALIDATE")
            .env_remove("CIG_MAX_STEPS")
            .env_remove("CIG_INTERNAL_FEEDBACK")
            .env_remove("CIG_INTERNAL_CHERRY_LIMIT_MS")
            .env_remove("CIG_INTERNAL_NATIVE_STATS");
        for (name, value) in vars {
            command.env(name, value);
        }
        command
    }

    fn command(&self, args: &[&str], vars: &[(&str, &str)]) -> Command {
        self.command_on(Path::new(env!("CARGO_BIN_EXE_cig")), args, vars)
    }

    fn cig(&self, args: &[&str], vars: &[(&str, &str)]) -> Output {
        self.command(args, vars).output().expect("cig runs")
    }

    /// `cig run --engine vm NAME` with `vars`; the run's output is held
    /// to `says`.
    fn run_of(&self, name: &str, says: &str, vars: &[(&str, &str)]) -> Output {
        let out = self.cig(&["run", "--engine", "vm", name], vars);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert_eq!(text(&out.stdout), says);
        out
    }

    /// A run of `s.cig`, the hot script, that waits for the process it
    /// starts, if it starts one.
    fn run(&self) -> Output {
        self.run_with(&[])
    }

    fn run_with(&self, vars: &[(&str, &str)]) -> Output {
        let mut all = vec![("CIG_WARM", "wait")];
        all.extend_from_slice(vars);
        self.run_of("s.cig", "4999950000\n", &all)
    }

    /// Two runs that settle the kept profile of `s.cig` and ask nothing.
    fn settle(&self) {
        for _ in 0..2 {
            self.run_with(&[("CIG_WARM", "0")]);
        }
        assert!(self.settled(), "{}", self.kept());
        assert_eq!(self.judged(), "-");
    }

    /// cig's own folder for a compiler in this place:
    /// `$CIGSCRIPT_HOME/bin`.
    fn own_bin(&self) -> PathBuf {
        self.tin.home().join("bin")
    }

    /// Put a stand-in compiler in `bin`: it appends its arguments to
    /// `log` at each start, and runs `versions`, `entries` and `bodies`
    /// (shell) for the command of that name.
    fn stand_in_in(&self, bin: &Path, log: &str, versions: &str, entries: &str, bodies: &str) {
        fs::create_dir_all(bin).expect("the compiler's folder");
        let exe = bin.join("cig-cherry");
        let script = format!(
            "#!/bin/sh\necho \"$*\" >> '{log}'\ncase \"$1\" in\n--versions)\n{versions}\n;;\nentries)\n{entries}\n;;\nbodies)\n{bodies}\n;;\n*) exit 2 ;;\nesac\n",
            log = self.at(log).display(),
        );
        // Written beside and renamed in, so the file `cig` starts is
        // never one this process still holds open for writing.
        let tmp = bin.join("cig-cherry.new");
        fs::write(&tmp, script).expect("writes");
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755)).expect("chmod");
        fs::rename(&tmp, &exe).expect("renames");
    }

    /// A `cig` in a folder of its own, with a compiler next to it that
    /// logs its starts to `started-beside`.
    fn a_cig_with_a_compiler_beside_it(&self, section: &[u8]) -> (tempfile::TempDir, PathBuf) {
        let folder = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("a folder for a cig");
        let cig = folder.path().join("cig");
        let built = Path::new(env!("CARGO_BIN_EXE_cig"));
        if fs::hard_link(built, &cig).is_err() {
            fs::copy(built, &cig).expect("a copy of cig");
        }
        self.stand_in_in(
            folder.path(),
            "started-beside",
            &print(&versions(true)),
            "exit 2",
            &self.answer(section),
        );
        (folder, cig)
    }

    /// A stand-in in cig's own folder, from before `entries`, with what
    /// it does for `--versions` and for `bodies`.
    fn stand_in(&self, versions: &str, bodies: &str) {
        self.stand_in_in(&self.own_bin(), "started", versions, "exit 2", bodies);
    }

    /// A stand-in in cig's own folder that takes `--auto` and answers
    /// `bodies` with `section`.
    fn good_stand_in(&self, section: &[u8]) {
        self.stand_in(&print(&versions(true)), &self.answer(section));
    }

    /// The shell of a compiler that swallows what it is handed, prints
    /// `section` (kept in a file of this place) and reports.
    fn answer(&self, section: &[u8]) -> String {
        // Named by what it holds: two answers are two files, so two
        // stand-ins that answer otherwise are other bytes, as two
        // compilers are.
        let name = hex::encode(&blake3::hash(section).as_bytes()[..8]);
        let file = self.at(&format!("section-{name}.bin"));
        fs::write(&file, section).expect("writes");
        format!(
            "cat > /dev/null\ncat '{}'\necho 'fn1 auto saves 12,300,000 carries 8,620: compiled' >&2",
            file.display()
        )
    }

    /// The lines of a log in this place. Which file a compiler is told that it was started
    /// from is left out: it's another each time.
    fn lines(&self, log: &str) -> Vec<String> {
        let whole = self.whole_lines(log);
        let named = |line: String| match line.starts_with("--versions --file ") {
            true => "--versions".to_string(),
            false => line,
        };
        whole.into_iter().map(named).collect()
    }

    fn whole_lines(&self, log: &str) -> Vec<String> {
        fs::read_to_string(self.at(log))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    /// Each start of the stand-in in cig's own folder, with its arguments.
    fn started(&self) -> Vec<String> {
        self.lines("started")
    }

    /// How many `cig cherry __warm` were started.
    fn processes(&self) -> usize {
        let log = self.lines("warm-log");
        log.iter().filter(|line| *line == "started").count()
    }

    /// What each `cig cherry __warm` that ended came to.
    fn ended(&self) -> Vec<String> {
        let log = self.lines("warm-log");
        log.iter()
            .filter_map(|line| line.strip_prefix("ended "))
            .map(str::to_string)
            .collect()
    }

    /// The entries in the tin's native cache, by path.
    fn entries(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let shards = fs::read_dir(self.tin.home().join("tin").join("native"));
        for shard in shards.into_iter().flatten().flatten() {
            for file in fs::read_dir(shard.path()).into_iter().flatten().flatten() {
                let name = file.file_name().to_string_lossy().to_string();
                if name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit()) {
                    out.push(file.path());
                }
            }
        }
        out.sort();
        out
    }

    /// What `cig __feedback --kept s.cig` prints.
    fn kept(&self) -> String {
        let out = self.cig(&["__feedback", "--kept", "s.cig"], &[]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        text(&out.stdout)
    }

    /// The word in the kept profile's header: `-` where nobody judged it.
    fn judged(&self) -> String {
        let kept = self.kept();
        let head = kept.lines().next().unwrap_or_default();
        let word = head.split(' ').find_map(|w| w.strip_prefix("judged="));
        word.unwrap_or_else(|| panic!("no kept profile: {kept}"))
            .to_string()
    }

    /// The kept profile calls `sum` settled.
    fn settled(&self) -> bool {
        self.kept()
            .lines()
            .any(|l| l.starts_with("fn1 ") && l.contains("settled"))
    }

    /// The compiler this place trusts: its maker and its path, from the
    /// native key's file.
    fn trusted(&self) -> Option<(Vec<u8>, PathBuf)> {
        let record = fs::read(self.tin.dir.path().join("keys").join("native.key")).ok()?;
        let maker = record.get(32..64)?.to_vec();
        let len = u32::from_le_bytes(record.get(96..100)?.try_into().ok()?) as usize;
        let path = String::from_utf8(record.get(100..100 + len)?.to_vec()).ok()?;
        Some((maker, PathBuf::from(path)))
    }

    /// The lines `cig doctor` has about warming.
    fn doctor(&self) -> Vec<String> {
        let out = self.cig(&["__doctor"], &[]);
        text(&out.stdout)
            .lines()
            .filter(|l| l.trim_start().starts_with("warming "))
            .map(|l| l.trim().to_string())
            .collect()
    }

    /// Nothing of a warming is anywhere: no process was started, no
    /// compiler, nothing lies under `tin/native`, no compiler is
    /// trusted, and the kept profile, where there is one, is not judged.
    fn untouched(&self, what: &str) {
        assert_eq!(self.processes(), 0, "{what}: a process was started");
        assert_eq!(self.started(), Vec::<String>::new(), "{what}");
        assert!(
            !self.tin.home().join("tin").join("native").exists(),
            "{what}: tin/native was made"
        );
        assert_eq!(self.trusted(), None, "{what}: a compiler is trusted");
        let kept = self.kept();
        assert!(
            kept == "kept: none\n" || kept.contains(" judged=- "),
            "{what}: {kept}"
        );
        assert_eq!(self.doctor(), Vec::<String>::new(), "{what}");
    }
}

/// The three questions a process puts to a compiler that has no typed
/// entries, in order, for a profile of `bytes` bytes.
fn asked(log: &[String]) -> bool {
    let entries = format!("entries --arch {} --report --profile ", machine());
    let bodies = format!("bodies --arch {} --report --profile ", machine());
    matches!(log, [versions, first, second]
        if versions == "--versions"
            && first.starts_with(&entries) && first.ends_with(" --auto")
            && second.starts_with(&bodies) && second.ends_with(" --auto"))
}

#[test]
fn the_second_sampled_run_of_a_settled_script_starts_one_process_and_later_runs_none() {
    let place = Place::new(HOT);
    place.good_stand_in(&stopping(HOT));
    // The first run keeps the module and a profile that is not settled:
    // nothing is asked.
    place.run();
    assert!(!place.settled(), "{}", place.kept());
    place.untouched("a script run once");
    // The second agrees with it, settles it, and starts the process,
    // once: the compiler is asked with `--auto` and the kept profile,
    // and what it answers is kept.
    place.run();
    assert!(place.settled(), "{}", place.kept());
    assert_eq!(place.processes(), 1);
    assert_eq!(place.ended(), ["Kept"]);
    assert!(asked(&place.started()), "{:?}", place.started());
    assert_eq!(place.entries().len(), 1, "one entry a module");
    let judged = place.judged();
    assert_ne!(judged, "-");
    assert_eq!(
        place.trusted().map(|(_, path)| path),
        Some(place.own_bin().join("cig-cherry")),
        "the compiler found in cig's own folder is the one trusted"
    );
    assert_eq!(place.doctor(), Vec::<String>::new());
    // The third and later: no process, and the entry is used.
    let stats = place.at("native-stats");
    for _ in 0..3 {
        let _ = fs::remove_file(&stats);
        place.run_with(&[("CIG_INTERNAL_NATIVE_STATS", stats.to_str().expect("utf-8"))]);
        let line = fs::read_to_string(&stats).expect("the run found the entry");
        assert!(line.starts_with("attached=2 loaded=yes "), "{line}");
    }
    assert_eq!(place.processes(), 1, "{:?}", place.ended());
    assert_eq!(place.started().len(), 3);
    assert_eq!(place.judged(), judged);
    // What the process kept is byte for byte what `cig cherry warm`
    // keeps from the same profile and the same answer.
    let entry = place.entries().remove(0);
    let unasked = fs::read(&entry).expect("the entry");
    let by_hand = place.cig(&["cherry", "warm", "s.cig"], &[]);
    assert_eq!(by_hand.status.code(), Some(0), "{}", text(&by_hand.stderr));
    assert_eq!(fs::read(&entry).expect("the entry"), unasked);
    assert_eq!(place.judged(), judged, "and it leaves the same judging");
    assert_eq!(place.processes(), 1);
    // The compiler's file changes: one more, from the next run that
    // agrees, and none after it. The trust follows the file.
    let before = place.trusted().expect("trusted");
    let (questions, starts) = (place.started().len(), place.processes());
    place.stand_in(
        &print(&versions(true).replace("stand-in-1", "stand-in-2")),
        &place.answer(&stopping(HOT)),
    );
    place.run();
    assert_eq!(place.processes(), starts + 1, "{:?}", place.ended());
    assert_eq!(place.started().len(), questions + 3);
    let after = place.trusted().expect("trusted");
    assert_eq!(after.1, before.1, "the same path");
    assert_ne!(after.0, before.0, "another compiler at it");
    assert_ne!(place.judged(), judged, "judged by the newer file");
    place.run();
    place.run();
    assert_eq!(place.processes(), starts + 1);
    // The script's text changes: another module, whose first run keeps a
    // profile and whose second starts one process more.
    let starts = place.processes();
    fs::write(place.at("s.cig"), HOT_TOO).expect("the script");
    place.good_stand_in(&stopping(HOT_TOO));
    place.run_of("s.cig", "5000050000\n", &[("CIG_WARM", "wait")]);
    assert_eq!(place.processes(), starts);
    place.run_of("s.cig", "5000050000\n", &[("CIG_WARM", "wait")]);
    assert_eq!(place.processes(), starts + 1, "{:?}", place.ended());
    place.run_of("s.cig", "5000050000\n", &[("CIG_WARM", "wait")]);
    assert_eq!(place.processes(), starts + 1);
    assert_eq!(place.entries().len(), 2, "one entry a module");
}

/// The profile changes under a script whose text does not: one process
/// more. A profile is of a module and changes only by what runs find, so
/// the test writes what a run would have found, as a run keeps it: the
/// file's bytes under the profile key's MAC.
#[test]
fn a_profile_that_changes_is_judged_once_more() {
    let place = Place::new(HOT);
    place.good_stand_in(&stopping(HOT));
    place.run();
    place.run();
    place.run();
    assert_eq!(place.processes(), 1);
    let judged = place.judged();
    // A loop of `sum` that the profile now says ran hotter.
    place.rewrite_kept(HOT, |kept| {
        let sum = kept
            .functions
            .iter_mut()
            .find(|f| f.index == 1)
            .expect("sum");
        sum.bucket = cig_native::profile::Bucket::Samples(9);
    });
    assert_eq!(place.judged(), judged, "the word stands in the header");
    place.run();
    assert_eq!(place.processes(), 2, "{:?}", place.ended());
    assert_ne!(place.judged(), judged);
    // The compiler's file is as it was trusted: it was neither hashed
    // again nor asked what it is, only what of the script pays.
    let started = place.started();
    assert_eq!(started.len(), 5, "{started:?}");
    assert!(started[3].starts_with("entries ") && started[4].starts_with("bodies "));
    place.run();
    place.run();
    assert_eq!(place.processes(), 2);
}

impl Place {
    /// Change the kept profile of the script whose text is `source` as
    /// `change` says and put it back under its MAC, as a run that found
    /// that would have kept it.
    fn rewrite_kept(&self, source: &str, change: impl FnOnce(&mut cig_native::profile::Profile)) {
        let key: [u8; 32] = fs::read(self.tin.dir.path().join("keys").join("profile.key"))
            .expect("the profile key")
            .try_into()
            .expect("32 bytes");
        let (_, module) = module_of(source);
        let name = hex::encode(cigscript::burn::profiles::name_of(&module));
        let profiles = self.tin.home().join("tin").join("profiles");
        let file = profiles.join(&name[..2]).join(&name);
        let bytes = fs::read(&file).expect("the kept profile");
        let (said, _) = bytes.split_at(bytes.len() - 32);
        let mut kept = cig_native::profile::Profile::from_bytes(said).expect("a profile");
        change(&mut kept);
        let mut bytes = kept.to_bytes().expect("still a profile");
        let mac = blake3::keyed_hash(&key, &bytes);
        bytes.extend_from_slice(mac.as_bytes());
        let tmp = file.with_extension("new");
        fs::write(&tmp, bytes).expect("writes");
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600)).expect("chmod");
        fs::rename(&tmp, &file).expect("renames");
    }
}

#[test]
fn a_run_that_gains_nothing_starts_nothing_and_writes_nothing() {
    // A script with no warm function, and one whose warm function is
    // never sampled as often in a run as a script of its length asks
    // for: run again and again, with a compiler in cig's own folder and
    // every setting on.
    let long = mild_and_long();
    for (script, says) in [(COLD, "45\n"), (long.as_str(), "1799970000\n")] {
        let place = Place::new(script);
        place.good_stand_in(&stopping(script));
        for _ in 0..5 {
            place.run_of("s.cig", says, &[("CIG_WARM", "wait")]);
        }
        place.untouched(says);
    }
    // The same function in a script of its own length is asked about.
    let place = Place::new(MILD);
    place.good_stand_in(&stopping(MILD));
    for _ in 0..5 {
        place.run_of("s.cig", "1799970000\n", &[("CIG_WARM", "wait")]);
    }
    assert_eq!(place.ended(), ["Kept"]);
    // The hot script, with each thing that keeps a run from asking. The
    // control at the end shows the same place asks without them.
    let place = Place::new(HOT);
    place.good_stand_in(&stopping(HOT));
    let hot = "4999950000\n";
    // The setting off, by the variable in each of its words and by the
    // config.
    for off in ["0", "off", "false", "OFF"] {
        place.run_with(&[("CIG_WARM", off)]);
    }
    assert!(place.settled(), "{}", place.kept());
    place.untouched("CIG_WARM off");
    let set = place.cig(&["config", "warm", "off"], &[]);
    assert_eq!(set.status.code(), Some(0), "{}", text(&set.stderr));
    place.run_of("s.cig", hot, &[]);
    place.run_of("s.cig", hot, &[("CIG_WARM", "wait")]);
    place.untouched("cig config warm off");
    // The hidden command itself starts nothing with the setting off.
    let direct = place.cig(&["cherry", "__warm", "s.cig"], &[]);
    assert_eq!(
        (
            direct.status.code(),
            text(&direct.stdout),
            text(&direct.stderr)
        ),
        (Some(0), String::new(), String::new())
    );
    assert_eq!(place.ended(), ["NotAsked(\"the setting is off\")"]);
    fs::remove_file(place.at("warm-log")).expect("the log");
    // `on` is taken, and the setting is then left to the variable again.
    let set = place.cig(&["config", "warm", "on"], &[]);
    assert_eq!(set.status.code(), Some(0), "{}", text(&set.stderr));
    let unset = place.cig(&["config", "warm", "--unset"], &[]);
    assert_eq!(unset.status.code(), Some(0), "{}", text(&unset.stderr));
    // Native code turned off.
    place.run_with(&[("CIG_NATIVE", "0")]);
    place.untouched("CIG_NATIVE=0");
    // A dry run.
    let dry = place.cig(
        &["run", "--dry-run", "--engine", "vm", "s.cig"],
        &[("CIG_WARM", "wait")],
    );
    assert_eq!(dry.status.code(), Some(0), "{}", text(&dry.stderr));
    place.untouched("a dry run");
    // The script from a stream.
    let stream = fs::File::open(place.at("s.cig")).expect("opens");
    let out = place
        .command(
            &["run", "--engine", "vm", "/dev/stdin"],
            &[("CIG_WARM", "wait")],
        )
        .stdin(Stdio::from(stream))
        .output()
        .expect("cig runs");
    assert_eq!(text(&out.stdout), hot, "{}", text(&out.stderr));
    place.untouched("a script on standard input");
    // The tree-walker, and a run `cig __feedback` records.
    place.cig(
        &["run", "--engine", "tree", "s.cig"],
        &[("CIG_WARM", "wait")],
    );
    place.cig(&["__feedback", "s.cig"], &[("CIG_WARM", "wait")]);
    place.untouched("the tree-walker and cig __feedback");
    // The profile setting off: no run samples, so none agrees.
    place.run_with(&[("CIG_PROFILE", "off")]);
    place.untouched("CIG_PROFILE=off");
    // No compiler: the stand-in is taken away.
    let exe = place.own_bin().join("cig-cherry");
    let aside = place.at("cig-cherry.aside");
    fs::rename(&exe, &aside).expect("moves");
    place.run();
    place.untouched("no compiler");
    fs::rename(&aside, &exe).expect("moves back");
    // The control: with none of them, the next run asks.
    place.run();
    assert_eq!(place.processes(), 1);
    assert_eq!(place.ended(), ["Kept"]);
    assert_eq!(place.entries().len(), 1);
}

#[test]
fn a_compiler_that_only_path_names_is_never_started_unasked() {
    let place = Place::new(HOT);
    // On `PATH` alone, and under the folder the run is started in.
    let section = stopping(HOT);
    let on_path = place.at("path");
    place.stand_in_in(
        &on_path,
        "started-path",
        &print(&versions(true)),
        "exit 2",
        &place.answer(&section),
    );
    place.stand_in_in(
        &place.at("bin"),
        "started-cwd",
        &print(&versions(true)),
        "exit 2",
        &place.answer(&section),
    );
    for _ in 0..4 {
        place.run();
    }
    assert!(place.settled());
    place.untouched("a compiler on PATH alone");
    assert_eq!(place.lines("started-path"), Vec::<String>::new());
    assert_eq!(place.lines("started-cwd"), Vec::<String>::new());
    // The process itself, started by hand, takes neither: `PATH` is not
    // one of cig's own places, and the folder it is started in is none.
    let direct = place.cig(&["cherry", "__warm", "s.cig"], &[]);
    assert_eq!(direct.status.code(), Some(0));
    assert_eq!(place.ended(), ["NotAsked(\"no compiler\")"]);
    assert_eq!(place.lines("started-cwd"), Vec::<String>::new());
    fs::remove_file(place.at("warm-log")).expect("the log");
    // A person types `cig cherry warm`: that looks on `PATH`, finds it,
    // and trusts it.
    let by_hand = place.cig(&["cherry", "warm", "s.cig"], &[]);
    assert_eq!(by_hand.status.code(), Some(0), "{}", text(&by_hand.stderr));
    let trusted = on_path.join("cig-cherry");
    assert_eq!(place.trusted().map(|(_, path)| path), Some(trusted.clone()));
    assert_eq!(place.lines("started-path").len(), 3);
    // It judged the kept profile too: the runs that follow ask nothing.
    assert_ne!(place.judged(), "-");
    place.run();
    place.run();
    assert_eq!(place.processes(), 0);
    // From then on the trusted compiler is the one a process may start,
    // where it lies, whatever cig's own folder holds: and only the very
    // file the person warmed with. Another script settles while other
    // bytes lie at the trusted path, which is none of cig's own places:
    // they are not started, the compiler in cig's own folder is not
    // asked in their place, and the doctor says what to type.
    place.good_stand_in(&stopping(HOT_TOO));
    place.stand_in_in(
        &on_path,
        "started-path",
        &print(&versions(true)),
        "exit 2",
        &place.answer(&stopping(HOT_TOO)),
    );
    fs::write(place.at("s.cig"), HOT_TOO).expect("the script");
    let too = "5000050000\n";
    place.run_of("s.cig", too, &[("CIG_WARM", "wait")]);
    place.run_of("s.cig", too, &[("CIG_WARM", "wait")]);
    assert_eq!(place.processes(), 1, "{:?}", place.ended());
    let ended = place.ended();
    assert!(
        ended.len() == 1
            && ended[0].starts_with("Failed(")
            && ended[0].contains("cig-cherry changed since you warmed with it")
            && ended[0].contains("cig cherry warm s.cig takes it as it is now"),
        "{ended:?}"
    );
    assert_eq!(
        place.lines("started-path").len(),
        3,
        "the changed file was started"
    );
    assert_eq!(place.started(), Vec::<String>::new(), "cig's own folder");
    assert_eq!(place.trusted().map(|(_, path)| path), Some(trusted.clone()));
    assert_eq!(
        place.entries().len(),
        1,
        "the first script's entry and no other"
    );
    let said = place.doctor();
    assert!(
        said.len() == 1 && said[0].contains("changed since you warmed with it"),
        "{said:?}"
    );
    // That is a verdict on the file that lies there: no run starts a
    // process for it again.
    place.run_of("s.cig", too, &[("CIG_WARM", "wait")]);
    place.run_of("s.cig", too, &[("CIG_WARM", "wait")]);
    assert_eq!(place.processes(), 1);
    // A person types it: the compiler that lies there is taken, the
    // script is warmed, and the doctor's line is gone.
    let by_hand = place.cig(&["cherry", "warm", "s.cig"], &[]);
    assert_eq!(by_hand.status.code(), Some(0), "{}", text(&by_hand.stderr));
    assert_eq!(place.lines("started-path").len(), 6);
    assert_eq!(place.entries().len(), 2);
    assert_eq!(place.doctor(), Vec::<String>::new());
    let judged = place.judged();
    // The same bytes under another mark (the file's changed time moves,
    // as a backup that links it or a second machine's view of it moves
    // it): one process, which hashes the file, finds the compiler it
    // trusts, starts nothing, and leaves the verdict that stood.
    fs::set_permissions(&trusted, fs::Permissions::from_mode(0o750)).expect("chmod");
    fs::set_permissions(&trusted, fs::Permissions::from_mode(0o755)).expect("chmod");
    place.run_of("s.cig", too, &[("CIG_WARM", "wait")]);
    assert_eq!(place.processes(), 2, "{:?}", place.ended());
    assert_eq!(
        place.ended().last().map(String::as_str),
        Some("NotAsked(\"the profile is judged\")")
    );
    assert_eq!(place.lines("started-path").len(), 6, "nothing was started");
    assert_eq!(place.judged(), judged, "the verdict that stood");
    assert_eq!(place.doctor(), Vec::<String>::new());
    // And the run after it knows the mark: no process.
    place.run_of("s.cig", too, &[("CIG_WARM", "wait")]);
    assert_eq!(place.processes(), 2);
    // The trusted compiler is gone, as it is when somebody puts cig into
    // another folder. The one in cig's own folder is asked then, as in a
    // home that never trusted any, and the trust is that one's.
    fs::remove_file(&trusted).expect("removes");
    place.rewrite_kept(HOT_TOO, |kept| {
        let sum = kept.functions.iter_mut().find(|f| f.index == 1);
        sum.expect("sum").bucket = cig_native::profile::Bucket::Samples(9);
    });
    place.run_of("s.cig", too, &[("CIG_WARM", "wait")]);
    assert_eq!(place.processes(), 3, "{:?}", place.ended());
    assert_eq!(
        place.started().first().map(String::as_str),
        Some("--versions")
    );
    let (_, now) = place.trusted().expect("a compiler is trusted");
    assert_eq!(now, place.own_bin().join("cig-cherry"));
    let starts = place.started().len();
    place.run_of("s.cig", too, &[("CIG_WARM", "wait")]);
    assert_eq!(place.processes(), 3, "asked once: {:?}", place.ended());
    assert_eq!(place.started().len(), starts);
    assert_eq!(place.doctor(), Vec::<String>::new());
}

/// Where a run finds a compiler by itself, a person who types `cig cherry
/// warm` finds it too: beside the running `cig`, before the two homes. One
/// on `PATH` comes first for them, since they chose what is on it.
#[test]
fn a_person_finds_the_compiler_where_a_run_does() {
    let section = stopping(HOT);
    let place = Place::new(HOT);
    place.good_stand_in(&section);
    let (beside, cig) = place.a_cig_with_a_compiler_beside_it(&section);
    let warm = |place: &Place| {
        let out = place
            .command_on(&cig, &["cherry", "warm", "s.cig"], &[])
            .output()
            .expect("cig runs");
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        place.trusted().map(|(_, path)| path)
    };
    assert_eq!(warm(&place), Some(beside.path().join("cig-cherry")));
    assert_eq!(place.started(), Vec::<String>::new(), "the home's is not");
    let on_path = place.at("path");
    place.stand_in_in(
        &on_path,
        "started-path",
        &print(&versions(true)),
        "exit 2",
        &place.answer(&section),
    );
    assert_eq!(warm(&place), Some(on_path.join("cig-cherry")));
}

#[test]
fn cigs_own_places_are_the_executables_folder_then_the_two_homes() {
    let section = stopping(HOT);
    // `~/.cigscript/bin`, where `HOME` is the place's folder.
    let place = Place::new(HOT);
    let user = place.at(".cigscript").join("bin");
    place.stand_in_in(
        &user,
        "started-user",
        &print(&versions(true)),
        "exit 2",
        &place.answer(&section),
    );
    place.run();
    place.run();
    assert_eq!(place.ended(), ["Kept"]);
    assert_eq!(
        place.trusted().map(|(_, path)| path),
        Some(user.join("cig-cherry"))
    );
    // Beside the running executable, before both homes: a `cig` of its
    // own folder, with a compiler next to it.
    let place = Place::new(HOT);
    place.good_stand_in(&section);
    let (beside, cig) = place.a_cig_with_a_compiler_beside_it(&section);
    for _ in 0..2 {
        let out = place
            .command_on(
                &cig,
                &["run", "--engine", "vm", "s.cig"],
                &[("CIG_WARM", "wait")],
            )
            .output()
            .expect("cig runs");
        assert_eq!(text(&out.stdout), "4999950000\n", "{}", text(&out.stderr));
    }
    assert_eq!(place.ended(), ["Kept"]);
    assert_eq!(place.lines("started-beside").len(), 3);
    assert_eq!(place.started(), Vec::<String>::new(), "cig's own home");
    assert_eq!(
        place.trusted().map(|(_, path)| path),
        Some(beside.path().join("cig-cherry"))
    );
}

#[test]
fn a_compiler_another_user_could_replace_is_passed_over_and_doctor_says_so() {
    let place = Place::new(HOT);
    place.good_stand_in(&stopping(HOT));
    let exe = place.own_bin().join("cig-cherry");
    let mode = |path: &Path, mode: u32| {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("chmod");
    };
    // Anyone may write the file.
    mode(&exe, 0o757);
    for _ in 0..3 {
        place.run();
    }
    assert_eq!(place.processes(), 0);
    assert_eq!(place.started(), Vec::<String>::new());
    assert_eq!(place.trusted(), None);
    assert_eq!(place.judged(), "-");
    let said = place.doctor();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].starts_with("warming       not started: ")
            && said[0].contains("cig-cherry can be written by anyone, so no run starts it"),
        "{said:?}"
    );
    let json = place.cig(&["--json", "__doctor"], &[]);
    let json: serde_json::Value = serde_json::from_str(&text(&json.stdout)).expect("JSON");
    let finding = json["findings"]
        .as_array()
        .and_then(|all| all.iter().find(|f| f["check"] == "warm-compiler"))
        .unwrap_or_else(|| panic!("no finding in {json}"));
    assert_eq!(finding["severity"], "warn");
    // Anyone may write the folder it lies in.
    mode(&exe, 0o755);
    mode(&place.own_bin(), 0o777);
    place.run();
    assert_eq!(place.processes(), 0);
    let said = place.doctor();
    assert!(
        said.len() == 1 && said[0].contains("lies in a folder anyone can write"),
        "{said:?}"
    );
    // What to do about a folder is to install the compiler where cig
    // looks, with the installer: not to change the folder.
    assert!(
        said[0].contains("install cig-cherry with ciginstaller") && !said[0].contains("chmod"),
        "{said:?}"
    );
    // A person can still warm with it.
    let by_hand = place.cig(&["cherry", "warm", "--no-profile", "s.cig"], &[]);
    assert_eq!(by_hand.status.code(), Some(0), "{}", text(&by_hand.stderr));
    assert_eq!(place.entries().len(), 1);
    // And once it is this user's alone, a run starts it: the next one
    // that has something to ask, since the person's `warm` judged the
    // profile as it stood.
    mode(&place.own_bin(), 0o755);
    assert_eq!(place.doctor(), Vec::<String>::new());
    place.run();
    assert_eq!(place.processes(), 0);
    place.rewrite_kept(HOT, |kept| {
        let sum = kept.functions.iter_mut().find(|f| f.index == 1);
        sum.expect("sum").bucket = cig_native::profile::Bucket::Samples(9);
    });
    place.run();
    assert_eq!(place.processes(), 1);
    assert_eq!(place.ended(), ["Kept"]);
}

/// One way a compiler fails a process that asked it.
struct Failing {
    /// What it does, for a failed assertion to name.
    what: &'static str,
    /// The shell of its `--versions`, its `entries` and its `bodies`; an
    /// empty `bodies` answers a section of another module.
    versions: String,
    entries: String,
    bodies: String,
    /// What the run that asks is started with besides.
    vars: &'static [(&'static str, &'static str)],
    /// What the line kept for `cig doctor` says of it.
    phrase: &'static str,
    /// How often the compiler is started before the look stops.
    starts: usize,
}

/// What a compiler that does not answer leaves: no entry, one judging,
/// one line for `cig doctor`, and no second start until something
/// changes.
#[test]
fn a_compiler_that_fails_is_judged_once_and_said_once_and_not_started_again() {
    let (_, other) = module_of(HOT_TOO);
    let another = cig_native::fixture::stopping_section(host(), other, &[0, 1])
        .expect("a loader here")
        .to_bytes()
        .expect("a section");
    let auto = print(&versions(true));
    let cases = [
        Failing {
            what: "its generator fails",
            versions: auto.clone(),
            entries: "cat > /dev/null\necho 'the plan broke' >&2\nexit 4".to_string(),
            bodies: "exit 9".to_string(),
            vars: &[],
            phrase: "its generator failed on the script with the profile (exit status 4): the plan broke",
            starts: 2,
        },
        Failing {
            what: "it answers damaged bytes",
            versions: auto.clone(),
            entries: "exit 2".to_string(),
            bodies: "cat > /dev/null\nprintf 'this is no section of native code at all'".to_string(),
            vars: &[],
            phrase: "cig-cherry failed on s.cig: ",
            starts: 3,
        },
        Failing {
            what: "it answers for another module",
            versions: auto.clone(),
            entries: "exit 2".to_string(),
            bodies: String::new(),
            vars: &[],
            phrase: "its section was compiled from another module",
            starts: 3,
        },
        Failing {
            what: "it does not say auto 1",
            versions: print(&versions(false)),
            entries: "exit 9".to_string(),
            bodies: "exit 9".to_string(),
            vars: &[],
            phrase: "does not say `auto 1` in its answer to `--versions`",
            starts: 1,
        },
        Failing {
            what: "it was built for another cig",
            versions: print(&versions(true).replace("interface ", "interface 9")),
            entries: "exit 9".to_string(),
            bodies: "exit 9".to_string(),
            vars: &[],
            phrase: "was built for another cig",
            starts: 1,
        },
    ];
    for case in cases {
        let Failing {
            what,
            versions,
            entries,
            bodies,
            vars,
            phrase,
            starts,
        } = case;
        let place = Place::new(HOT);
        place.settle();
        let bodies = match bodies.is_empty() {
            true => place.answer(&another),
            false => bodies,
        };
        place.stand_in_in(&place.own_bin(), "started", &versions, &entries, &bodies);
        let ran = place.run_with(vars);
        assert_eq!(text(&ran.stderr), "", "{what}: the run says nothing");
        assert_eq!(place.processes(), 1, "{what}");
        let ended = place.ended();
        assert!(
            ended.len() == 1 && ended[0].starts_with("Failed(") && ended[0].contains(phrase),
            "{what}: {ended:?}"
        );
        assert_eq!(
            place.started().len(),
            starts,
            "{what}: {:?}",
            place.started()
        );
        assert_eq!(place.entries(), Vec::<PathBuf>::new(), "{what}");
        // One judging, by this compiler as its file lies there.
        let judged = place.judged();
        assert_ne!(judged, "-", "{what}");
        // One line for `cig doctor`: when, the script, the compiler, what.
        let said = place.doctor();
        assert_eq!(said.len(), 1, "{what}: {said:?}");
        assert!(
            said[0].starts_with("warming       last failed 20")
                && said[0].contains(" UTC, on ")
                && said[0].contains("s.cig with ")
                && said[0].contains("cig-cherry: ")
                && said[0].contains(phrase)
                && said[0].ends_with("s.cig asks the compiler again and keeps nothing")
                && said[0].contains("; cig cherry why "),
            "{what}: {said:?}"
        );
        let json = place.cig(&["--json", "__doctor"], &[]);
        assert!(text(&json.stdout).contains("\"warm-failed\""), "{what}");
        // No second start, of the process or of the compiler, at the
        // runs that follow.
        for _ in 0..3 {
            let ran = place.run_with(vars);
            assert_eq!(text(&ran.stderr), "", "{what}");
        }
        assert_eq!(place.processes(), 1, "{what}: {:?}", place.ended());
        assert_eq!(place.started().len(), starts, "{what}");
        assert_eq!(place.judged(), judged, "{what}");
        assert_eq!(place.doctor().len(), 1, "{what}");
        // The compiler's file changes: it is started once more, and what
        // it gives now is kept. A success with the same compiler takes
        // the line away.
        place.good_stand_in(&stopping(HOT));
        place.run();
        assert_eq!(place.processes(), 2, "{what}: {:?}", place.ended());
        assert_eq!(place.ended().last().map(String::as_str), Some("Kept"));
        assert_eq!(place.entries().len(), 1, "{what}");
        assert_eq!(place.doctor(), Vec::<String>::new(), "{what}");
        place.run();
        assert_eq!(place.processes(), 2, "{what}");
    }
}

#[test]
fn two_runs_at_once_start_at_most_one_compiler() {
    let place = Place::new(HOT);
    place.settle();
    // A compiler that takes its time to say what it is.
    place.stand_in(
        &format!("sleep 3\n{}", print(&versions(true))),
        &place.answer(&stopping(HOT)),
    );
    let runs: Vec<_> = (0..4)
        .map(|_| {
            place
                .command(&["run", "--engine", "vm", "s.cig"], &[("CIG_WARM", "wait")])
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("cig starts")
        })
        .collect();
    for run in runs {
        let out = run.wait_with_output().expect("cig ends");
        assert_eq!(text(&out.stdout), "4999950000\n", "{}", text(&out.stderr));
        assert_eq!(text(&out.stderr), "");
    }
    // More than one run asked (each one, on a machine that is not
    // slowed); one process held the lock and looked.
    let asked = place.processes();
    assert!((2..=4).contains(&asked), "{asked} processes");
    let ended = place.ended();
    assert_eq!(ended.len(), asked);
    assert_eq!(
        ended.iter().filter(|e| *e == "Kept").count(),
        1,
        "{ended:?}"
    );
    assert!(
        ended
            .iter()
            .all(|e| e == "Kept" || e.starts_with("NotAsked(")),
        "{ended:?}"
    );
    let versions = place.started();
    let versions = versions.iter().filter(|l| *l == "--versions").count();
    assert_eq!(versions, 1, "{:?}", place.started());
    assert_eq!(place.started().len(), 3);
    assert_eq!(place.entries().len(), 1);
    // And a later run finds it judged.
    place.run();
    assert_eq!(place.processes(), asked);
}

#[test]
fn a_process_that_finds_another_at_work_ends_at_once_and_a_later_run_asks_again() {
    let place = Place::new(HOT);
    fs::write(place.at("t.cig"), HOT_TOO).expect("the other script");
    let too = "5000050000\n";
    place.settle();
    for _ in 0..2 {
        place.run_of("t.cig", too, &[("CIG_WARM", "0")]);
    }
    // The process for `s.cig` holds the lock while its compiler sleeps.
    place.stand_in(
        &format!(
            "touch '{}'\nsleep 8\n{}",
            place.at("reached").display(),
            print(&versions(true))
        ),
        &place.answer(&stopping(HOT)),
    );
    let mut first = place
        .command(&["cherry", "__warm", "s.cig"], &[])
        .spawn()
        .expect("cig cherry __warm starts");
    wait_for(&place.at("reached"), "the first process's compiler");
    // The run of the other script asks, and its process ends at once:
    // before the first, whose compiler is still asleep.
    place.run_of("t.cig", too, &[("CIG_WARM", "wait")]);
    assert_eq!(place.ended(), ["NotAsked(\"another is at work\")"]);
    assert!(first.wait().expect("ends").success());
    assert_eq!(place.ended().len(), 2);
    // A later run of it asks again, and this time is answered.
    place.stand_in(&print(&versions(true)), &place.answer(&stopping(HOT_TOO)));
    place.run_of("t.cig", too, &[("CIG_WARM", "wait")]);
    assert_eq!(place.processes(), 3);
    assert_eq!(place.ended().last().map(String::as_str), Some("Kept"));
}

/// Wait, so long and no longer, for a file a stand-in makes.
fn wait_for(file: &Path, what: &str) {
    let began = Instant::now();
    while !file.exists() {
        assert!(
            began.elapsed() < Duration::from_secs(120),
            "{what} was not reached in 120 s"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The compiler is one file throughout: it stops at one of its three
/// answers until it is let go, and gives them all after that. So the later
/// run asks the compiler that was being asked when the process was killed,
/// and does it because no verdict stands, not because another compiler is
/// there.
#[test]
fn a_process_killed_at_any_point_leaves_a_whole_entry_or_none_and_a_later_run_asks_again() {
    for at in ["--versions", "entries", "bodies"] {
        let place = Place::new(HOT);
        place.settle();
        let answer = |of: &str, given: &str| match of == at {
            true => format!(
                "[ -e '{}' ] || {{ touch '{}'; exec sleep 8; }}\n{given}",
                place.at("let-go").display(),
                place.at("reached").display()
            ),
            false => given.to_string(),
        };
        place.stand_in_in(
            &place.own_bin(),
            "started",
            &answer("--versions", &print(&versions(true))),
            &answer("entries", "exit 2"),
            &answer("bodies", &place.answer(&stopping(HOT))),
        );
        let mut process = place
            .command(&["cherry", "__warm", "s.cig"], &[])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("cig cherry __warm starts");
        wait_for(&place.at("reached"), at);
        process.kill().expect("kills the process this test started");
        let out = process.wait_with_output().expect("reaped");
        assert_eq!(
            (text(&out.stdout), text(&out.stderr)),
            (String::new(), String::new())
        );
        // No entry, no verdict, no line: only that it set out, once.
        assert_eq!(place.entries(), Vec::<PathBuf>::new(), "{at}");
        let tried = place.judged();
        assert_ne!(tried, "-", "{at}: the try is written before the start");
        assert_eq!(place.doctor(), Vec::<String>::new(), "{at}");
        assert_eq!((place.processes(), place.ended().len()), (1, 0), "{at}");
        // A later run asks again, holds the lock the killed one let go,
        // and keeps a whole entry that the run after it loads.
        fs::write(place.at("let-go"), "").expect("lets the compiler go");
        place.run();
        assert_eq!(place.processes(), 2, "{at}");
        assert_eq!(place.ended(), ["Kept"], "{at}");
        assert_eq!(place.entries().len(), 1, "{at}");
        assert_ne!(place.judged(), tried, "{at}: a verdict over the try");
        let stats = place.at("native-stats");
        place.run_with(&[("CIG_INTERNAL_NATIVE_STATS", stats.to_str().expect("utf-8"))]);
        let line = fs::read_to_string(&stats).expect("the run found the entry");
        assert!(line.starts_with("attached=2 loaded=yes "), "{at}: {line}");
        assert_eq!(place.processes(), 2, "{at}");
    }
}

#[test]
fn a_script_changed_while_it_is_compiled_keeps_an_entry_of_the_module_that_was_read() {
    let place = Place::new(HOT);
    place.settle();
    // The compiler puts another text in the script's place before it
    // answers for the one it was handed.
    let changed = place.at("changed.cig");
    fs::write(&changed, HOT_TOO).expect("the other text");
    let bodies = format!(
        "cp '{}' '{}'\n{}",
        changed.display(),
        place.at("s.cig").display(),
        place.answer(&stopping(HOT))
    );
    place.stand_in(&print(&versions(true)), &bodies);
    let direct = place.cig(&["cherry", "__warm", "s.cig"], &[]);
    assert_eq!(
        (
            direct.status.code(),
            text(&direct.stdout),
            text(&direct.stderr)
        ),
        (Some(0), String::new(), String::new())
    );
    assert_eq!(place.ended(), ["Kept"]);
    assert_eq!(
        fs::read_to_string(place.at("s.cig")).expect("reads"),
        HOT_TOO
    );
    // The entry is the old module's: named by its hash, and no other.
    let (_, old) = module_of(HOT);
    let name = cigscript::burn::nativecache::name_of(&old, host());
    let entries = place.entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(
        entries[0].file_name().and_then(|n| n.to_str()),
        Some(hex::encode(name).as_str())
    );
    // The script as it is now runs as its own text says, and finds no
    // entry: none was made for its module.
    let stats = place.at("native-stats");
    let ran = place.run_of(
        "s.cig",
        "5000050000\n",
        &[
            ("CIG_WARM", "0"),
            ("CIG_INTERNAL_NATIVE_STATS", stats.to_str().expect("utf-8")),
        ],
    );
    assert_eq!(text(&ran.stderr), "");
    assert!(!stats.exists(), "the run found an entry");
}

/// An entry that is there, and what an answer does to it.
#[test]
fn an_empty_answer_leaves_an_entry_that_is_there_unless_the_profile_holds_its_losses() {
    let place = Place::new(HOT);
    place.settle();
    place.good_stand_in(&stopping(HOT));
    // A person warms the script by hand, from no profile.
    let by_hand = place.cig(&["cherry", "warm", "--no-profile", "s.cig"], &[]);
    assert_eq!(by_hand.status.code(), Some(0), "{}", text(&by_hand.stderr));
    let entry = place.entries().remove(0);
    let made_by_hand = fs::read(&entry).expect("the entry");
    // The process asks, and the compiler says nothing pays: the entry a
    // person made stays as it is, to the byte, and the profile is judged.
    let (questions, auto) = (place.started().len(), print(&versions(true)));
    place.stand_in(&auto, "cat > /dev/null");
    // (The same compiler's bytes would be the same maker, whose verdict
    // the person's `warm` left; this one's differ, in cig's own folder,
    // so it is the compiler updated and is asked.)
    place.run();
    assert_eq!(place.ended(), ["Nothing"]);
    assert_eq!(place.started().len(), questions + 3);
    assert_eq!(fs::read(&entry).expect("the entry"), made_by_hand);
    assert_ne!(place.judged(), "-");
    assert_eq!(place.doctor(), Vec::<String>::new());
    place.run();
    assert_eq!(place.processes(), 1);
    // An answer that is not empty is the script's entry from then on:
    // built from the kept profile, which the entry now names.
    let place = Place::new(HOT);
    place.settle();
    place.good_stand_in(&stopping(HOT));
    let by_hand = place.cig(&["cherry", "warm", "--no-profile", "s.cig"], &[]);
    assert_eq!(by_hand.status.code(), Some(0), "{}", text(&by_hand.stderr));
    let entry = place.entries().remove(0);
    let from_none = fs::read(&entry).expect("the entry");
    assert_eq!(from_none[208..240], [0u8; 32], "built from no profile");
    // The person's word stands while the profile is what it was: no run
    // asks. Then the runs find more, and one does.
    place.run();
    assert_eq!(place.processes(), 0);
    place.rewrite_kept(HOT, |kept| {
        let sum = kept.functions.iter_mut().find(|f| f.index == 1);
        sum.expect("sum").bucket = cig_native::profile::Bucket::Samples(9);
    });
    place.run();
    assert_eq!(place.ended(), ["Kept"]);
    let from_kept = fs::read(&entry).expect("the entry");
    assert_ne!(from_kept[208..240], [0u8; 32], "built from the kept one");
}

/// The marks of the trusted compiler's own entry, and an empty answer
/// from that same compiler: the entry goes.
#[test]
fn an_empty_answer_removes_an_entry_whose_losses_the_profile_holds() {
    let place = Place::new(HOT);
    place.settle();
    // One compiler, whose answer a file of the place decides: the
    // section while `answer` is there, nothing once it is gone. Its own
    // file never changes, so it stays the trusted compiler as accepted.
    let section = place.at("answer");
    fs::write(&section, stopping(HOT)).expect("the section");
    let bodies = format!(
        "cat > /dev/null\nif [ -f '{0}' ]; then cat '{0}'; fi",
        section.display()
    );
    place.stand_in(&print(&versions(true)), &bodies);
    place.run();
    assert_eq!(place.ended(), ["Kept"]);
    assert_eq!(place.entries().len(), 1);
    let maker: [u8; 32] = place.trusted().expect("trusted").0.try_into().expect("32");
    // A run of that entry lost a point of `sum`: the profile holds it.
    place.rewrite_kept(HOT, |kept| {
        kept.maker = maker;
        let sum = kept.functions.iter_mut().find(|f| f.index == 1);
        let sum = sum.expect("sum");
        sum.lost = 1;
        sum.closed = vec![sum.loops.first().map_or(0, |l| l.pc)];
    });
    // The compiler now finds nothing that pays.
    fs::remove_file(&section).expect("removes");
    place.run();
    assert_eq!(place.processes(), 2, "{:?}", place.ended());
    assert_eq!(place.ended().last().map(String::as_str), Some("Nothing"));
    assert_eq!(
        place.entries(),
        Vec::<PathBuf>::new(),
        "its losses would go on"
    );
    // And it is not asked again.
    place.run();
    place.run();
    assert_eq!(place.processes(), 2);
}

#[test]
fn the_run_that_asks_is_byte_for_byte_the_run_that_does_not() {
    // A script that says something, burns a file, and has a hot loop.
    let source = "exhale \"RAN\"\nburn {\n  fs.write_text(\"made.txt\", \"x\")\n}\npull sum(n) {\n  roll t = 0\n  for i in 0..n {\n    t += i\n  }\n  snuff t\n}\nexhale sum(100000)\n";
    let dir = tempfile::tempdir().expect("tempdir");
    let script = dir.path().join("s.cig");
    fs::write(&script, source).expect("the script");
    let section = stopping(source);
    let runs = |warm: &str| {
        let tin = Tin::new();
        // The stand-in, in the tin's own folder.
        let bin = tin.home().join("bin");
        fs::create_dir_all(&bin).expect("the compiler's folder");
        let answer = tin.dir.path().join("section.bin");
        fs::write(&answer, &section).expect("writes");
        let log = tin.dir.path().join("started");
        let exe = bin.join("cig-cherry");
        fs::write(
            &exe,
            format!(
                "#!/bin/sh\necho \"$*\" >> '{}'\ncase \"$1\" in\n--versions)\n{}\n;;\nbodies)\ncat > /dev/null\ncat '{}'\n;;\n*) exit 2 ;;\nesac\n",
                log.display(),
                print(&versions(true)),
                answer.display()
            ),
        )
        .expect("writes");
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).expect("chmod");
        let vars = [
            ("CIG_WARM", warm),
            ("CIG_PROFILE", "on"),
            ("CIG_NATIVE", "1"),
        ];
        let first = corpus_run::start(&script, "", &["run", "--engine", "vm"], &vars, &tin);
        let second = corpus_run::start(&script, "", &["run", "--engine", "vm"], &vars, &tin);
        let started = fs::read_to_string(&log).unwrap_or_default().lines().count();
        (
            first.text(&first.stdout),
            second.text(&second.stdout),
            started,
        )
    };
    let (first_asking, second_asking, started) = runs("wait");
    // What it is, `entries` and `bodies`. And with more than one processor `entries` once before
    // that, as only this cig's own compiler takes it.
    assert!(
        (3..=4).contains(&started),
        "the second run asked, and the compiler was started: {started}"
    );
    let (first_plain, second_plain, started) = runs("0");
    assert_eq!(started, 0);
    assert!(
        second_asking.contains("RAN\n4999950000\n"),
        "{second_asking}"
    );
    assert_eq!(first_asking, first_plain);
    assert_eq!(
        second_asking,
        second_plain,
        "{}",
        corpus_run::first_difference(&second_asking, &second_plain)
    );
}

/// The run does not wait for the process, and the process holds nothing
/// of the run's open: with a compiler that sleeps for ten seconds, the
/// run's output ends when the run does.
#[test]
fn the_run_does_not_wait_and_nothing_holds_its_output_open() {
    let place = Place::new(HOT);
    place.settle();
    place.stand_in_in(
        &place.own_bin(),
        "started",
        &print(&versions(true)),
        &format!(
            "touch '{}'\nsleep 10\nexit 2",
            place.at("reached").display()
        ),
        &place.answer(&stopping(HOT)),
    );
    // Without a compiler to start, for the time a run takes here.
    let began = Instant::now();
    place.run_with(&[("CIG_WARM", "0")]);
    let plain = began.elapsed();
    // The run that asks, read to the end of both its pipes, as `cig run
    // s.cig | cat` reads it: the end comes when every holder has let go.
    let began = Instant::now();
    let mut run = place
        .command(&["run", "--engine", "vm", "s.cig"], &[])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("cig starts");
    let mut errors = run.stderr.take().expect("a pipe");
    let errors = std::thread::spawn(move || {
        let mut said = String::new();
        errors.read_to_string(&mut said).expect("reads");
        said
    });
    let mut said = String::new();
    run.stdout
        .take()
        .expect("a pipe")
        .read_to_string(&mut said)
        .expect("reads");
    let errors = errors.join().expect("reads");
    let status = run.wait().expect("ends");
    let took = began.elapsed();
    assert!(status.success());
    assert_eq!((said.as_str(), errors.as_str()), ("4999950000\n", ""));
    assert!(
        took < plain + Duration::from_secs(4),
        "the run and its pipes took {took:?}, and {plain:?} with nothing to start"
    );
    // The process was started, and its compiler was still asleep when
    // the run and both its pipes had ended.
    wait_for(&place.at("reached"), "the compiler");
    assert_eq!(place.processes(), 1);
    assert_eq!(place.ended(), Vec::<String>::new(), "it had ended already");
    // It goes on by itself, and ends with the script warmed.
    let began = Instant::now();
    while place.ended().is_empty() {
        assert!(began.elapsed() < Duration::from_secs(180), "it never ended");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(place.ended(), ["Kept"]);
    assert_eq!(place.entries().len(), 1);
}

/// A process's niceness and scheduling policy, as `/proc/<pid>/stat`
/// has them: fields 19 and 41.
#[cfg(target_os = "linux")]
fn priority(stat: &str) -> (i64, u32) {
    let after = stat.rsplit_once(')').expect("a stat line").1;
    let fields: Vec<&str> = after.split_whitespace().collect();
    // `after` starts at field 3.
    (
        fields[16].parse().expect("nice"),
        fields[38].parse().expect("policy"),
    )
}

/// How early the kernel ends a process when memory runs out, from -1000 to 1000. A process it
/// starts has the same.
#[cfg(target_os = "linux")]
const GOES: &str = "/proc/self/oom_score_adj";

// Linux's: it reads the niceness and the scheduling class in `/proc`.
#[cfg(target_os = "linux")]
#[test]
fn the_process_gives_way_before_it_starts_a_compiler_unless_somebody_waits_for_it() {
    let own = priority(&fs::read_to_string("/proc/self/stat").expect("this test's stat"));
    let own_goes = fs::read_to_string(GOES).expect("this test's place in the line");
    let place = Place::new(HOT);
    place.settle();
    let stat = place.at("stat");
    let goes = place.at("goes");
    // `cat` is the compiler's child: it has what the compiler inherited.
    place.stand_in(
        &format!(
            "cat {GOES} > '{2}'\ncat /proc/self/stat > '{0}.new'\nmv '{0}.new' '{0}'\n{1}",
            stat.display(),
            print(&versions(true)),
            goes.display()
        ),
        &place.answer(&stopping(HOT)),
    );
    // Nobody waits: niceness 19, and the idle class (policy 5).
    let run = place.run_with(&[("CIG_WARM", "on")]);
    assert_eq!(text(&run.stderr), "");
    wait_for(&stat, "the compiler");
    let unwaited = priority(&fs::read_to_string(&stat).expect("the stat"));
    assert_eq!(unwaited, (19, 5), "nice and policy of an unasked compiler");
    let unwaited = fs::read_to_string(&goes).expect("its place in the line");
    assert_eq!(unwaited, "1000\n", "the first to go when memory runs out");
    let began = Instant::now();
    while place.ended().is_empty() {
        assert!(began.elapsed() < Duration::from_secs(180), "it never ended");
        std::thread::sleep(Duration::from_millis(50));
    }
    // The run that started it set nothing on itself: a compiler started
    // by a process somebody waits for has this test's own priority.
    fs::remove_file(&stat).expect("removes");
    place.stand_in(
        &format!(
            "cat {GOES} > '{2}'\ncat /proc/self/stat > '{0}.new'\nmv '{0}.new' '{0}'\n{1}\n# again",
            stat.display(),
            print(&versions(true)),
            goes.display()
        ),
        &place.answer(&stopping(HOT)),
    );
    place.run();
    let waited = priority(&fs::read_to_string(&stat).expect("the stat"));
    assert_eq!(
        waited, own,
        "a process that is waited for keeps its priority"
    );
    let waited = fs::read_to_string(&goes).expect("its place in the line");
    assert_eq!(waited, own_goes, "and goes no sooner than others");
    assert_eq!(place.processes(), 2);
}

/// A script whose run ends when somebody has written `began`: [`LONG`]'s work, and then a wait
/// that computes.
fn long_until_it_began() -> String {
    LONG.to_string() + "roll turns = 0\nwhile not fs.exists(\"began\") { turns += 1 }\n"
}

/// The same with a short sleep in each turn, as a game has between two frames.
fn long_with_pauses_until_it_began() -> String {
    long_until_it_began().replace("{ turns += 1 }", "{ time.sleep_ms(1) }")
}

/// The run of `s.cig` in `place`, on the first processor that this test may use where `alone`.
#[cfg(target_os = "linux")]
fn on_the_first_processor(place: &Place, alone: bool) -> Output {
    use std::os::unix::process::CommandExt;
    let vars = [("CIG_WARM", "on"), ("CIG_MAX_STEPS", "0")];
    let mut run = place.command(&["run", "--engine", "vm", "s.cig"], &vars);
    if alone {
        // SAFETY: two system calls that read and write one set of processors on the stack, in the
        // child between `fork` and `exec`. Neither allocates or locks.
        unsafe {
            run.pre_exec(|| {
                let mut all: libc::cpu_set_t = std::mem::zeroed();
                let size = std::mem::size_of_val(&all);
                if libc::sched_getaffinity(0, size, &mut all) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                let mut one: libc::cpu_set_t = std::mem::zeroed();
                let first = (0..libc::CPU_SETSIZE as usize).find(|cpu| libc::CPU_ISSET(*cpu, &all));
                libc::CPU_SET(first.unwrap_or(0), &mut one);
                match libc::sched_setaffinity(0, size, &one) {
                    0 => Ok(()),
                    _ => Err(std::io::Error::last_os_error()),
                }
            });
        }
    }
    run.output().expect("cig runs")
}

/// A run that goes on asks a compiler and waits for what comes of it. So that one has its turn
/// like the run itself, on one processor as on several: one of the idle class gets none where
/// everybody computes. When the run is over and the compiler is still at work, it gives way. It
/// does so from the start beside a script that sleeps, where it has its turns anyway.
// Linux's: it reads the niceness and the scheduling class in `/proc`.
#[cfg(target_os = "linux")]
#[test]
fn a_compiler_that_a_run_waits_for_has_its_turn_until_the_run_is_over() {
    let own = priority(&fs::read_to_string("/proc/self/stat").expect("this test's stat"));
    let several = std::thread::available_parallelism().is_ok_and(|n| n.get() > 1);
    let computes = long_until_it_began();
    let sleeps = long_with_pauses_until_it_began();
    for (script, alone) in [(&computes, true), (&sleeps, true), (&computes, false)] {
        if !alone && !several {
            continue;
        }
        let place = Place::new(script);
        // `cat` is the compiler's child: it has what the compiler has when it starts it.
        let says = |file: &str| {
            let file = place.at(file).display().to_string();
            format!("cat /proc/self/stat > '{file}.new'\nmv '{file}.new' '{file}'\n")
        };
        let go = place.at("go").display().to_string();
        place.stand_in(
            &format!(
                "cat {GOES} > '{}'\n{}{}",
                place.at("goes").display(),
                says("began"),
                print(&versions(true))
            ),
            &format!(
                "while [ ! -e '{go}' ]; do sleep 0.05; done\n{}{}",
                says("later"),
                place.answer(&stopping(script))
            ),
        );
        let out = on_the_first_processor(&place, alone);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert_eq!(text(&out.stdout), LONG_SAYS);
        let of = |file: &str| priority(&fs::read_to_string(place.at(file)).expect("the stat"));
        fs::write(place.at("go"), "").expect("lets it go");
        wait_for(&place.at("later"), "the compiler, after the run");
        let expected = if script == &computes {
            (own, (19, own.1))
        } else {
            ((19, 5), (19, 5))
        };
        assert_eq!(
            (of("began"), of("later")),
            expected,
            "alone: {alone}, {script}"
        );
        // It's the first to go all the same, if memory runs out.
        let goes = fs::read_to_string(place.at("goes")).expect("its place in the line");
        assert_eq!(goes, "1000\n", "alone: {alone}, {script}");
        let began = Instant::now();
        while place.ended().is_empty() {
            assert!(began.elapsed() < Duration::from_secs(180), "it never ended");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(place.ended()[0], "Kept", "what it made is the next run's");
        // (A run that has found more by its end leaves a second, and a slow machine finds more.)
        assert!(matches!(place.processes(), 1 | 2), "{:?}", place.ended());
    }
}

/// `cig __lower` takes the same priority first, before it opens the
/// script, where it is told that nobody waits for it (`--background`,
/// which a run says that leaves it behind), and keeps its own where it
/// is not: a run that waits for it, a test, a person. Read from the
/// calls it makes, under `strace`; skipped where there is none.
// Linux's: it reads the calls in `strace`'s log.
#[cfg(target_os = "linux")]
#[test]
fn the_lowering_gives_way_before_it_reads_unless_somebody_waits_for_it() {
    // One that is there and may trace: a machine can have it and forbid
    // the call it is made of.
    let have = Command::new("strace")
        .args(["-o", "/dev/null", "true"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    if !have {
        eprintln!("skipped: no strace that can trace on this machine");
        return;
    }
    let place = Place::new(COLD);
    let calls = |args: &[&str]| -> Vec<String> {
        let trace = place.at("trace");
        let cig = Path::new(env!("CARGO_BIN_EXE_cig"));
        let mut command = place.command_on(Path::new("strace"), &[], &[]);
        let status = command
            .args([
                "-f",
                "-e",
                "trace=setpriority,sched_setscheduler,close_range,%file",
                "-o",
            ])
            .arg(&trace)
            .arg(cig)
            .args(args)
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("strace runs");
        assert!(status.success(), "{args:?}");
        // Every call that names a file (a C library opens one by `open`
        // or by `openat`, and asks about one in more ways), but for the
        // start of the command itself, whose arguments name the script.
        let text = fs::read_to_string(&trace).expect("the trace");
        text.lines()
            .filter(|line| !line.contains("execve("))
            .map(str::to_string)
            .collect()
    };
    for command in [&["__lower"][..], &["cherry", "__warm"][..]] {
        let with = |more: &[&'static str]| [command, more].concat();
        let lines = calls(&with(&["--background", "s.cig"]));
        let at = |what: &str| lines.iter().position(|l| l.contains(what));
        let nice = at("setpriority(PRIO_PROCESS, 0, 19)");
        let idle = at("SCHED_IDLE");
        let script = at("s.cig");
        // Before either: every descriptor above the standard three is
        // let go, whatever the caller had open.
        let let_go = at("close_range(3, ");
        assert!(let_go.is_some() && let_go < nice, "{command:?}: {lines:#?}");
        assert!(nice.is_some() && idle.is_some(), "{command:?}: {lines:#?}");
        // The script is asked about and read, and both come after.
        assert!(script.is_some(), "{command:?}: {lines:#?}");
        assert!(nice < script && idle < script, "{command:?}: {lines:#?}");
        let waited = calls(&with(&["s.cig"]));
        assert!(
            !waited.iter().any(|l| l.contains("setpriority(")
                || l.contains("sched_setscheduler(")
                || l.contains("close_range(")),
            "{command:?} with nobody told to give way: {waited:#?}"
        );
    }
}

/// A process is loaded and started before it can give way itself, and
/// on one CPU the run that left it behind waits for that (#290). So the
/// run gives it the idle class as soon as it has started it, by its
/// process id: the last thing it asks of the system about it. Read from
/// the calls the run itself makes, under `strace`; skipped where there is
/// none.
// Linux's: it reads the calls in `strace`'s log.
#[cfg(target_os = "linux")]
#[test]
fn a_run_has_what_it_leaves_behind_give_way_from_the_start() {
    let have = Command::new("strace")
        .args(["-o", "/dev/null", "true"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    if !have {
        eprintln!("skipped: no strace that can trace on this machine");
        return;
    }
    // Every process that was started to be left behind, and every call
    // that sets another process's priority: what a process asks for
    // itself names no process (0).
    let calls =
        |place: &Place, script: &str, vars: &[(&str, &str)]| -> (Vec<String>, Vec<String>) {
            let trace = place.at("trace");
            let cig = Path::new(env!("CARGO_BIN_EXE_cig"));
            let mut command = place.command_on(Path::new("strace"), &[], vars);
            let status = command
                .args([
                    "-f",
                    "-e",
                    "trace=setpriority,sched_setscheduler,execve",
                    "-o",
                ])
                .arg(&trace)
                .arg(cig)
                .args(["run", script])
                .env("PATH", std::env::var_os("PATH").unwrap_or_default())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .expect("strace runs");
            assert!(status.success(), "{script}");
            let text = fs::read_to_string(&trace).expect("the trace");
            let id = |line: &str| {
                line.split_whitespace()
                    .next()
                    .unwrap_or_default()
                    .to_string()
            };
            let started: Vec<String> = text
                .lines()
                .filter(|l| l.contains("execve(") && l.contains("--background"))
                .map(id)
                .collect();
            let another = |line: &str, call: &str| {
                line.split_once(call)
                    .is_some_and(|(_, args)| !args.starts_with("0,"))
            };
            let set = text
                .lines()
                .filter(|l| {
                    another(l, "sched_setscheduler(") || another(l, "setpriority(PRIO_PROCESS, ")
                })
                .map(str::to_string)
                .collect();
            (started, set)
        };
    let given_way = |(started, set): &(Vec<String>, Vec<String>)| {
        assert_eq!(started.len(), 1, "{started:?} {set:?}");
        // As far as the class: how a version of `strace` writes the
        // priority behind it (`[0]`, `{sched_priority=0}`) is its own.
        let what = format!("sched_setscheduler({}, SCHED_IDLE, ", started[0]);
        assert_eq!(set.len(), 1, "one call, about that process: {set:?}");
        assert!(set[0].contains(&what), "{what}: {set:?}");
    };
    // The lowering a long script's second run leaves behind.
    let place = Place::new(HOT);
    // Longer than a first run lowers.
    fs::write(place.at("long.cig"), after_comments(5_000, COLD)).expect("the script");
    let on = [("CIG_AUTO_LOWER", "on"), ("CIG_WARM", "on")];
    assert_eq!(calls(&place, "long.cig", &on), (Vec::new(), Vec::new()));
    given_way(&calls(&place, "long.cig", &on));
    // The process that has a settled script compiled.
    let place = Place::new(HOT);
    place.settle();
    place.good_stand_in(&stopping(HOT));
    given_way(&calls(&place, "s.cig", &on));
}

#[test]
fn cig_cherry_warm_by_hand_judges_the_kept_profile_so_no_run_asks_behind_it() {
    let place = Place::new(HOT);
    place.settle();
    place.good_stand_in(&stopping(HOT));
    let by_hand = place.cig(&["cherry", "warm", "s.cig"], &[]);
    assert_eq!(by_hand.status.code(), Some(0), "{}", text(&by_hand.stderr));
    // By hand the compiler is asked without `--auto`: what the plan says
    // pays by its rates, and no rule of volume.
    let started = place.started();
    assert_eq!(started.len(), 3);
    assert!(
        started.iter().all(|line| !line.contains("--auto")),
        "{started:?}"
    );
    assert_ne!(place.judged(), "-");
    for _ in 0..3 {
        place.run();
    }
    assert_eq!(place.processes(), 0);
    assert_eq!(place.started().len(), 3);
    // A `warm` that fails after it accepted the compiler judges too: no
    // run starts that compiler on this profile behind the person's back.
    let place = Place::new(HOT);
    place.settle();
    place.stand_in(&print(&versions(true)), "exit 9");
    let by_hand = place.cig(&["cherry", "warm", "s.cig"], &[]);
    assert_eq!(by_hand.status.code(), Some(1));
    assert_ne!(place.judged(), "-");
    for _ in 0..2 {
        place.run();
    }
    assert_eq!(place.processes(), 0);
    // A failure a person saw is not a line of the doctor's.
    assert_eq!(place.doctor(), Vec::<String>::new());
    // A person's word stands whichever profile the compiler was handed:
    // none (`--no-profile`), or a file the person named. The kept
    // profile is judged by it all the same, and no run asks behind it
    // until the runs find something new.
    for by_hand in [&["--no-profile"][..], &["--profile", "named.prof"][..]] {
        let place = Place::new(HOT);
        place.settle();
        place.good_stand_in(&stopping(HOT));
        let named = place.cig(&["__feedback", "--profile", "named.prof", "s.cig"], &[]);
        assert_eq!(named.status.code(), Some(0), "{}", text(&named.stderr));
        assert_eq!(place.judged(), "-", "{by_hand:?}");
        let args = [&["cherry", "warm"][..], by_hand, &["s.cig"][..]].concat();
        let warmed = place.cig(&args, &[]);
        assert_eq!(warmed.status.code(), Some(0), "{}", text(&warmed.stderr));
        let judged = place.judged();
        assert_ne!(judged, "-", "{by_hand:?}");
        for _ in 0..3 {
            place.run();
        }
        assert_eq!(place.processes(), 0, "{by_hand:?}");
        assert_eq!(place.judged(), judged, "{by_hand:?}");
        place.rewrite_kept(HOT, |kept| {
            let sum = kept.functions.iter_mut().find(|f| f.index == 1);
            sum.expect("sum").bucket = cig_native::profile::Bucket::Samples(9);
        });
        place.run();
        assert_eq!(place.processes(), 1, "{by_hand:?}");
    }
}

/// With `--auto`, `entries` can say that nothing pays: a section with no
/// code that names the kept module. The compiler is started once for
/// it, and `bodies` is not asked.
#[test]
fn an_empty_verdict_from_entries_is_one_question_and_no_second_start() {
    let place = Place::new(HOT);
    place.settle();
    let (_, hash) = module_of(HOT);
    let nothing = cig_native::Section {
        arch: host(),
        module: hash,
        code: Vec::new(),
        entries: Vec::new(),
        sites: Vec::new(),
        bodies: Vec::new(),
        rule: cig_native::Rule::Loops,
    }
    .to_bytes()
    .expect("a section with no code");
    let auto = print(&versions(true));
    place.stand_in_in(
        &place.own_bin(),
        "started",
        &auto,
        &place.answer(&nothing),
        "exit 9",
    );
    place.run();
    assert_eq!(place.ended(), ["Nothing"]);
    let started = place.started();
    assert_eq!(started.len(), 2, "{started:?}");
    assert!(
        started[1].starts_with("entries ") && started[1].ends_with(" --auto"),
        "{started:?}"
    );
    assert_eq!(place.entries(), Vec::<PathBuf>::new());
    assert_ne!(place.judged(), "-");
    assert_eq!(place.doctor(), Vec::<String>::new());
    place.run();
    assert_eq!(place.processes(), 1);
    // Of another module, the same answer says only that the compiler
    // lowered the text otherwise: the bodies of the kept module are asked
    // for, as `cig cherry warm` asks.
    let place = Place::new(HOT);
    place.settle();
    let (_, other) = module_of(HOT_TOO);
    let elsewhere = cig_native::Section {
        arch: host(),
        module: other,
        code: Vec::new(),
        entries: Vec::new(),
        sites: Vec::new(),
        bodies: Vec::new(),
        rule: cig_native::Rule::Loops,
    }
    .to_bytes()
    .expect("a section with no code");
    place.stand_in_in(
        &place.own_bin(),
        "started",
        &auto,
        &place.answer(&elsewhere),
        &place.answer(&stopping(HOT)),
    );
    place.run();
    assert_eq!(place.ended(), ["Kept"]);
    assert!(asked(&place.started()), "{:?}", place.started());
    // By hand, with no `--auto`, a section with nothing in it is no
    // answer: `warm` says so, as it always did.
    let place = Place::new(HOT);
    place.settle();
    place.stand_in_in(
        &place.own_bin(),
        "started",
        &auto,
        &place.answer(&nothing),
        "exit 9",
    );
    let by_hand = place.cig(&["cherry", "warm", "s.cig"], &[]);
    assert_eq!(by_hand.status.code(), Some(1));
    assert!(
        text(&by_hand.stderr).contains("its section holds no body"),
        "{}",
        text(&by_hand.stderr)
    );
}

/// A process that is stopped each time it sets out (a service manager
/// that ends everything a job left behind, a container whose first
/// process is the run) is started three times and no more, and `cig
/// doctor` says so.
#[test]
fn a_process_stopped_each_time_is_started_three_times_and_no_more() {
    let place = Place::new(HOT);
    place.settle();
    place.stand_in_in(
        &place.own_bin(),
        "started",
        &print(&versions(true)),
        &format!("touch '{}'\nexec sleep 8", place.at("reached").display()),
        "exit 9",
    );
    let mut words = vec![place.judged()];
    for tried in 1..=3 {
        let mut process = place
            .command(&["cherry", "__warm", "s.cig"], &[])
            .spawn()
            .expect("cig cherry __warm starts");
        wait_for(&place.at("reached"), "the compiler");
        process.kill().expect("kills the process this test started");
        process.wait().expect("reaped");
        fs::remove_file(place.at("reached")).expect("removes");
        // Each start left its trace before it started anything: another
        // word in the header than every one before it.
        let word = place.judged();
        assert!(!words.contains(&word), "try {tried}: {words:?}");
        words.push(word);
        assert_eq!(place.processes(), tried);
        // The doctor has nothing to say of one stop, or of two.
        let said = place.doctor();
        match tried {
            3 => {
                assert_eq!(said.len(), 1, "{said:?}");
                assert!(
                    said[0]
                        .starts_with("warming       stopped before it was done three times (on ")
                        && said[0].contains("s.cig with ")
                        && said[0].contains("s.cig does it while you wait, and cig cherry why ")
                        && said[0].ends_with("s.cig says what the compiler makes of it")
                        && said[0].contains("): cig cherry warm "),
                    "{said:?}"
                );
            }
            _ => assert_eq!(said, Vec::<String>::new(), "try {tried}"),
        }
    }
    assert_eq!(place.ended(), Vec::<String>::new(), "none ended by itself");
    // No run starts a fourth, and the command itself declines.
    for _ in 0..3 {
        place.run();
    }
    assert_eq!(place.processes(), 3);
    // And a run that is asked says why it has no native code.
    let said = place.explained(&[]);
    assert_eq!(
        said[2],
        "  native code: none: a compiler was started for this profile three times and was stopped each time before it was done, so no run starts it again. cig cherry warm s.cig does it while you wait."
    );
    assert_eq!(said.len(), 4, "{said:?}");
    assert_eq!(place.processes(), 3);
    let direct = place.cig(&["cherry", "__warm", "s.cig"], &[]);
    assert_eq!(direct.status.code(), Some(0));
    assert_eq!(place.ended(), ["NotAsked(\"it was tried three times\")"]);
    // (Once for each try's question. And once to say what it is, which the trust record then
    // keeps. A try that was ended in front of that, or beside it, leaves it to the next one.)
    let started = place.started();
    let questions = started.iter().filter(|line| *line != "--versions").count();
    assert_eq!(
        questions, 3,
        "the compiler was started no more: {started:?}"
    );
    assert!(started.len() <= 6, "{started:?}");
    assert_eq!(place.judged(), words[3]);
    // A person types it, and waits: the script is warmed, the word is a
    // verdict, and the doctor's line is gone.
    place.good_stand_in(&stopping(HOT));
    let by_hand = place.cig(&["cherry", "warm", "s.cig"], &[]);
    assert_eq!(by_hand.status.code(), Some(0), "{}", text(&by_hand.stderr));
    assert_eq!(place.entries().len(), 1);
    assert!(!words.contains(&place.judged()));
    assert_eq!(place.doctor(), Vec::<String>::new());
    place.run();
    assert_eq!(place.processes(), 4, "the direct start and no other");
}

/// A lock that cannot be taken is not a lock that is held: it is a
/// failure the doctor says, with the try counted, and after three no run
/// starts a process for it.
#[test]
fn a_lock_that_cannot_be_taken_is_said_and_counted_and_not_taken_for_another_at_work() {
    let place = Place::new(HOT);
    place.settle();
    place.good_stand_in(&stopping(HOT));
    // Something in the lock's place that is no file to lock.
    let lock = place
        .tin
        .home()
        .join("tin")
        .join("native")
        .join("warming.lock");
    fs::create_dir_all(&lock).expect("a folder in the lock's place");
    for tried in 1..=3 {
        place.run();
        assert_eq!(place.processes(), tried);
        let ended = place.ended();
        let last = ended.last().expect("it ended");
        assert!(
            last.starts_with(&format!("Passed({tried}, \"cannot take the lock"))
                && last.contains("warming.lock"),
            "{ended:?}"
        );
        let said = place.doctor();
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(
            said[0].contains("cannot take the lock that lets one process warm at a time"),
            "{said:?}"
        );
    }
    assert_eq!(
        place.started(),
        Vec::<String>::new(),
        "no compiler was started"
    );
    assert_eq!(place.entries(), Vec::<PathBuf>::new());
    for _ in 0..3 {
        place.run();
    }
    assert_eq!(place.processes(), 3, "{:?}", place.ended());
}

/// A compiler that runs out of time, by the clock or by the kernel's
/// count, leaves a try and no verdict: it is started again, three times
/// at the most. A compiler that crashes has given its verdict.
#[test]
fn a_compiler_out_of_time_is_tried_again_and_one_that_crashes_is_not() {
    let auto = print(&versions(true));
    for (what, entries, vars, phrase) in [
        (
            "no answer in time",
            "exec sleep 30",
            &[("CIG_INTERNAL_CHERRY_LIMIT_MS", "2000")][..],
            "it did not answer in 2 seconds and was stopped",
        ),
        (
            "stopped at its CPU limit",
            "kill -XCPU $$\nsleep 5",
            &[][..],
            "it was ended by signal 24",
        ),
    ] {
        let place = Place::new(HOT);
        place.settle();
        place.stand_in_in(&place.own_bin(), "started", &auto, entries, "exit 9");
        let mut words = vec![place.judged()];
        for tried in 1..=3 {
            let ran = place.run_with(vars);
            assert_eq!(text(&ran.stderr), "", "{what}");
            let ended = place.ended();
            assert_eq!(ended.len(), tried as usize, "{what}: {ended:?}");
            let last = ended.last().expect("it ended");
            assert!(
                last.starts_with(&format!("Passed({tried}, ")) && last.contains(phrase),
                "{what}: {ended:?}"
            );
            let word = place.judged();
            assert!(!words.contains(&word), "{what}: try {tried}");
            words.push(word);
            let said = place.doctor();
            assert!(
                said.len() == 1 && said[0].contains(phrase),
                "{what}: {said:?}"
            );
        }
        // Asked what it is once, and its question at each try.
        assert_eq!(place.started().len(), 4, "{what}");
        for _ in 0..2 {
            place.run_with(vars);
        }
        assert_eq!(place.processes(), 3, "{what}: {:?}", place.ended());
        assert_eq!(place.entries(), Vec::<PathBuf>::new(), "{what}");
    }
    // A crash is a verdict: once, and not again.
    let place = Place::new(HOT);
    place.settle();
    place.stand_in_in(
        &place.own_bin(),
        "started",
        &auto,
        "kill -SEGV $$\nsleep 5",
        "exit 9",
    );
    place.run();
    let ended = place.ended();
    assert!(
        ended.len() == 1 && ended[0].starts_with("Failed(") && ended[0].contains("signal 11"),
        "{ended:?}"
    );
    place.run();
    place.run();
    assert_eq!(place.processes(), 1);
}

/// A compiler started with nobody waiting is held to its own CPU time,
/// by the kernel: ten seconds to say what it is, sixty for each
/// question. `cig cherry warm`, which a person waits for, sets no such
/// limit and keeps its clock.
#[test]
fn a_compiler_nobody_waits_for_is_held_to_its_own_cpu_time_by_the_kernel() {
    let own = Command::new("sh")
        .args(["-c", "ulimit -t"])
        .output()
        .expect("sh runs");
    let own = text(&own.stdout);
    let place = Place::new(HOT);
    place.settle();
    // The limit is set on the compiler as soon as it is started: the
    // stand-in waits until its own limit is no longer the test's, three
    // seconds at the most, and writes what it is then.
    let waits = own.trim().to_string();
    let limit = |name: &str| {
        format!(
            "i=0\nwhile [ \"$(ulimit -t)\" = '{waits}' ] && [ $i -lt 300 ]; do sleep 0.01; i=$((i+1)); done\nulimit -t > '{}'\n",
            place.at(name).display()
        )
    };
    let said = |name: &str| fs::read_to_string(place.at(name)).unwrap_or_default();
    place.stand_in_in(
        &place.own_bin(),
        "started",
        &(limit("cpu-versions") + &print(&versions(true))),
        &(limit("cpu-entries") + "exit 2"),
        &(limit("cpu-bodies") + &place.answer(&stopping(HOT))),
    );
    place.run();
    assert_eq!(place.ended(), ["Kept"]);
    assert_eq!(
        (
            said("cpu-versions"),
            said("cpu-entries"),
            said("cpu-bodies")
        ),
        // Linux sets the compiler's limit on the compiler. macOS has the
        // asking process take it before the start, where it has used no
        // whole second yet, and two seconds stand for the parts of a
        // second the system's count cuts off.
        match cfg!(target_os = "linux") {
            true => ("10\n".to_string(), "60\n".to_string(), "60\n".to_string()),
            false => ("12\n".to_string(), "62\n".to_string(), "62\n".to_string()),
        }
    );
    // By hand: whatever limit the person's own shell has, and no other.
    for name in ["cpu-versions", "cpu-entries", "cpu-bodies"] {
        fs::remove_file(place.at(name)).expect("removes");
    }
    let plain = |name: &str| format!("sleep 0.2\nulimit -t > '{}'\n", place.at(name).display());
    place.stand_in_in(
        &place.own_bin(),
        "started",
        &(plain("cpu-versions") + &print(&versions(true))),
        &(plain("cpu-entries") + "exit 2"),
        &(plain("cpu-bodies") + &place.answer(&stopping(HOT))),
    );
    let by_hand = place.cig(&["cherry", "warm", "s.cig"], &[]);
    assert_eq!(by_hand.status.code(), Some(0), "{}", text(&by_hand.stderr));
    assert_eq!(
        (
            said("cpu-versions"),
            said("cpu-entries"),
            said("cpu-bodies")
        ),
        (own.clone(), own.clone(), own)
    );
}

/// Nothing is held that was the caller's: a job that runs under a lock
/// on a descriptor of its own (`flock -n 9 cig run job.cig`) can take
/// that lock again as soon as the run has ended, while the process the
/// run left behind still works.
#[test]
fn a_lock_the_caller_holds_on_a_descriptor_is_free_when_the_run_ends() {
    let Some(flock) = std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .map(|dir| dir.join("flock"))
            .find(|tool| tool.is_file())
    }) else {
        eprintln!("skipped: no flock on this machine");
        return;
    };
    let place = Place::new(HOT);
    place.settle();
    place.stand_in_in(
        &place.own_bin(),
        "started",
        &print(&versions(true)),
        &format!("touch '{}'\nsleep 6\nexit 2", place.at("reached").display()),
        &place.answer(&stopping(HOT)),
    );
    let lock = place.at("job.lock");
    // The job: a lock on descriptor 9, then the run in the shell's
    // place, which so inherits the descriptor and the lock on it.
    let job = format!(
        "exec 9>'{}'\n'{}' -n 9 || exit 99\nexec \"$0\" \"$@\"",
        lock.display(),
        flock.display()
    );
    let cig = env!("CARGO_BIN_EXE_cig");
    let run = place
        .command_on(
            Path::new("/bin/sh"),
            &["-c", &job, cig, "run", "--engine", "vm", "s.cig"],
            &[],
        )
        .output()
        .expect("the job runs");
    assert_eq!(run.status.code(), Some(0), "{}", text(&run.stderr));
    assert_eq!(text(&run.stdout), "4999950000\n");
    // The process the run left behind is at work on its compiler.
    wait_for(&place.at("reached"), "the compiler");
    assert_eq!(place.processes(), 1);
    assert_eq!(place.ended(), Vec::<String>::new(), "it had ended already");
    // The next job takes the lock: neither the process nor the compiler
    // it started holds the caller's descriptor.
    let next = Command::new(&flock)
        .arg("-n")
        .arg(&lock)
        .arg("true")
        .status()
        .expect("flock runs");
    assert!(
        next.success(),
        "the lock is still held while the child works"
    );
    assert_eq!(place.ended(), Vec::<String>::new(), "it had ended already");
    let began = Instant::now();
    while place.ended().is_empty() {
        assert!(began.elapsed() < Duration::from_secs(180), "it never ended");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(place.ended(), ["Kept"]);
}

/// A compiler behind a link is judged where the link ends, and started
/// by that path: a link in cig's own folder to a compiler in a folder
/// anyone can write starts nothing.
#[test]
fn a_compiler_behind_a_link_is_judged_and_started_where_the_link_ends() {
    let place = Place::new(HOT);
    place.settle();
    let real_at = place.at("real");
    place.stand_in_in(
        &real_at,
        "started",
        &print(&versions(true)),
        "exit 2",
        &place.answer(&stopping(HOT)),
    );
    fs::set_permissions(&real_at, fs::Permissions::from_mode(0o755)).expect("chmod");
    fs::create_dir_all(place.own_bin()).expect("cig's own folder");
    let named = place.own_bin().join("cig-cherry");
    std::os::unix::fs::symlink(real_at.join("cig-cherry"), &named).expect("links");
    place.run();
    assert_eq!(place.ended(), ["Kept"]);
    assert_eq!(place.started().len(), 3);
    // It is trusted under its name, where cig found it.
    assert_eq!(place.trusted().map(|(_, path)| path), Some(named.clone()));
    assert_eq!(place.doctor(), Vec::<String>::new());
    // The folder the link ends in becomes one anyone can write: nothing
    // is started for a profile that has something to ask, and the
    // doctor says which compiler is passed over.
    fs::set_permissions(&real_at, fs::Permissions::from_mode(0o777)).expect("chmod");
    place.rewrite_kept(HOT, |kept| {
        let sum = kept.functions.iter_mut().find(|f| f.index == 1);
        sum.expect("sum").bucket = cig_native::profile::Bucket::Samples(9);
    });
    place.run();
    place.run();
    assert_eq!(place.processes(), 1);
    assert_eq!(place.started().len(), 3);
    let said = place.doctor();
    assert!(
        said.len() == 1
            && said[0]
                .contains("cig-cherry lies in a folder anyone can write, so no run starts it"),
        "{said:?}"
    );
}

/// This place as the cig before this one left it. The compiler it
/// trusted, whose file is `launcher`, said it was built for that cig:
/// only the version in the kept answer differs, and the maker, which is
/// a hash of the file and the answer. And the kept profile holds that
/// cig's word for its judging, which is none of this one's.
fn left_by_an_older_cig(place: &Place, launcher: &Path) {
    let file = place.tin.dir.path().join("keys").join("native.key");
    let mut record = fs::read(&file).expect("the native key's file");
    let ours = format!("cigscript {}\n", cigscript::VERSION);
    let older: String = ours
        .chars()
        .map(|c| if c.is_ascii_digit() { '0' } else { c })
        .collect();
    let at = record
        .windows(ours.len())
        .position(|w| w == ours.as_bytes())
        .expect("the record keeps the compiler's answer");
    record[at..at + older.len()].copy_from_slice(older.as_bytes());
    let mut said = versions(true) + "\n";
    said = said.replace(&ours, &older);
    assert!(record.ends_with(said.as_bytes()), "the answer ends it");
    let mut maker = blake3::Hasher::new();
    maker.update(b"cig native maker 1\0");
    maker.update(blake3::hash(&fs::read(launcher).expect("reads")).as_bytes());
    maker.update(said.as_bytes());
    record[32..64].copy_from_slice(maker.finalize().as_bytes());
    fs::write(&file, record).expect("writes");
    place.rewrite_kept(HOT, |kept| kept.judged = [7; 32]);
}

/// Put a launcher in cig's own folder, as an installer does: a file that
/// never changes and starts the compiler at `real`. Its path.
fn a_launcher_of(place: &Place, real: &Path) -> PathBuf {
    let bin = place.own_bin();
    fs::create_dir_all(&bin).expect("cig's own folder");
    let launcher = bin.join("cig-cherry");
    let text = format!("#!/bin/sh\nexec '{}' \"$@\"\n", real.display());
    fs::write(&launcher, text).expect("writes");
    fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755)).expect("chmod");
    launcher
}

/// The stand-in at `real_at`, behind the launcher, saying it was built
/// for `cigscript`.
fn behind_the_launcher(place: &Place, real_at: &Path, cigscript: &str) {
    let ours = format!("cigscript {}\n", cigscript::VERSION);
    let says = versions(true).replace(&ours, &format!("cigscript {cigscript}\n"));
    let answer = place.answer(&stopping(HOT));
    place.stand_in_in(real_at, "started", &print(&says), "exit 2", &answer);
}

/// What the trust record keeps of a launcher is what the compiler behind
/// it said to the cig before this one, once an installer has updated the
/// two together. That is no reason to refuse it: it is asked again, and
/// taken.
#[test]
fn a_launcher_whose_compiler_was_updated_with_cig_is_asked_again() {
    let place = Place::new(HOT);
    place.settle();
    let real_at = place.at("toolchain");
    behind_the_launcher(&place, &real_at, cigscript::VERSION);
    let launcher = a_launcher_of(&place, &real_at.join("cig-cherry"));
    place.run();
    assert_eq!(place.ended(), ["Kept"]);
    let trusted = place.trusted().expect("a compiler is trusted");
    assert_eq!(trusted.1, launcher);
    let starts = place.started().len();

    left_by_an_older_cig(&place, &launcher);
    assert_ne!(place.trusted().expect("still").0, trusted.0);
    place.run();
    assert_eq!(place.ended(), ["Kept", "Kept"]);
    let since = place.started()[starts..].to_vec();
    assert!(asked(&since), "{since:?}");
    assert_eq!(place.trusted(), Some(trusted));
    assert_eq!(place.doctor(), Vec::<String>::new());
    // And that settles it: no later run asks.
    place.run();
    assert_eq!(place.processes(), 2);
}

/// `cig` was updated and the compiler behind the launcher was not: it is
/// asked once more, says what it said, and is refused, and no later run
/// asks about this profile again.
#[test]
fn a_compiler_an_update_of_cig_left_behind_is_asked_once_and_refused() {
    let place = Place::new(HOT);
    place.settle();
    let real_at = place.at("toolchain");
    behind_the_launcher(&place, &real_at, cigscript::VERSION);
    let launcher = a_launcher_of(&place, &real_at.join("cig-cherry"));
    place.run();
    assert_eq!(place.ended(), ["Kept"]);
    let starts = place.started().len();

    left_by_an_older_cig(&place, &launcher);
    let record = place.trusted();
    let zeros: String = cigscript::VERSION
        .chars()
        .map(|c| if c.is_ascii_digit() { '0' } else { c })
        .collect();
    behind_the_launcher(&place, &real_at, &zeros);
    place.run();
    let ended = place.ended();
    assert_eq!(ended.len(), 2, "{ended:?}");
    assert!(ended[1].contains("was built for another cig"), "{ended:?}");
    assert_eq!(place.started()[starts..], ["--versions"]);
    for _ in 0..3 {
        place.run();
    }
    assert_eq!(place.processes(), 2, "judged once");
    assert_eq!(place.trusted(), record, "the trust moved to it");
    let said = place.doctor();
    assert!(
        said.len() == 1 && said[0].contains("built for another cig"),
        "{said:?}"
    );
}

/// Outside cig's own places the kept answer does refuse: a person warmed
/// with that file, and no run starts it for a cig it is not for.
#[test]
fn a_compiler_elsewhere_that_an_update_left_behind_is_not_started() {
    let place = Place::new(HOT);
    place.settle();
    let path = place.at("path");
    let answer = place.answer(&stopping(HOT));
    place.stand_in_in(&path, "started", &print(&versions(true)), "exit 2", &answer);
    let out = place.cig(&["cherry", "warm", "s.cig"], &[]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let starts = place.started().len();
    left_by_an_older_cig(&place, &path.join("cig-cherry"));
    let kept = place.kept();
    place.run();
    assert_eq!(place.started().len(), starts, "{:?}", place.started());
    let ended = place.ended();
    assert!(
        ended.len() == 1 && ended[0].contains("was built for another cig"),
        "{ended:?} {kept}"
    );
    place.run();
    assert_eq!(place.processes(), 1);
}

/// What a person who lists processes sees of the one a run left behind:
/// `cig cherry __warm --background -- s.cig`, under the name `cig`.
// Linux's: a process's name and command line are read in `/proc`.
#[cfg(target_os = "linux")]
#[test]
fn the_process_a_run_leaves_behind_shows_as_cig_and_says_what_it_does() {
    let place = Place::new(HOT);
    place.settle();
    let (line, name) = (place.at("ps-line"), place.at("ps-name"));
    // The compiler's parent is the process: its command line, each
    // argument on a line of its own, and its name as the kernel has it.
    let look = format!(
        "tr '\\0' '\\n' < /proc/$PPID/cmdline > '{0}.new'\ncat /proc/$PPID/comm > '{1}.new'\nmv '{0}.new' '{0}'\nmv '{1}.new' '{1}'\n",
        line.display(),
        name.display()
    );
    place.stand_in(
        &(look + &print(&versions(true))),
        &place.answer(&stopping(HOT)),
    );
    let run = place.run_with(&[("CIG_WARM", "on")]);
    assert_eq!(text(&run.stderr), "");
    wait_for(&name, "the compiler");
    assert_eq!(
        fs::read_to_string(&line).expect("the line"),
        "cig\ncherry\n__warm\n--background\n--\ns.cig\n"
    );
    assert_eq!(fs::read_to_string(&name).expect("the name"), "cig\n");
    let began = Instant::now();
    while place.ended().is_empty() {
        assert!(began.elapsed() < Duration::from_secs(180), "it never ended");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(place.ended(), ["Kept"]);
}

// ----- native code in the run that asked for it (decision 0015) -----

/// `sum` turns its loop two million times, where a run asks after 225,000 steps.
const LONG: &str =
    "pull sum(n) {\n  roll t = 0\n  for i in 0..n {\n    t += i\n  }\n  snuff t\n}\nexhale sum(2000000)\n";

/// What [`LONG`] prints.
const LONG_SAYS: &str = "1999999000000\n";

#[test]
fn a_run_that_goes_on_has_its_native_code_before_it_ends() {
    let place = Place::new(LONG);
    place.good_stand_in(&stopping(LONG));
    let stats = place.at("stats");
    let stats = stats.to_str().expect("a path");
    // The first run there is of the script: it asks, waits, as it is told
    // to, and goes on in what came.
    let args = ["run", "--explain-tiers", "--json", "s.cig"];
    let vars = [("CIG_WARM", "wait"), ("CIG_INTERNAL_NATIVE_STATS", stats)];
    let out = place.cig(&args, &vars);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let said = tiers_object(&out);
    assert_eq!(said["native"]["why"], "came", "{said}");
    assert!(
        text(&out.stdout).starts_with(LONG_SAYS),
        "{}",
        text(&out.stdout)
    );
    assert!(asked(&place.started()), "{:?}", place.started());
    assert_eq!((place.processes(), place.ended()), (1, vec!["Kept".into()]));
    let line = place.lines("stats");
    assert_eq!(line.len(), 1, "{line:?}");
    assert!(
        line[0].starts_with("attached=2 loaded=yes entered="),
        "{line:?}"
    );
    // Its record names what made the code it ended with.
    let runs = place.cig(&["runs", "--json"], &[]);
    let runs: serde_json::Value = serde_json::from_slice(&runs.stdout).expect("the runs");
    let native = runs.to_string();
    assert!(native.contains("stand-in-1"), "{native}");
    // It was on both paths, so its time is no sample of either. But it left what a step took
    // on its bytecode until the code came.
    let paces = place.tin.home().join("tin").join("paces");
    assert!(paces.exists(), "nothing to hold the next runs to");
    // The next run starts with it.
    let out = place.cig(&args, &vars);
    let said = tiers_object(&out);
    assert_eq!(said["native"]["why"], "loaded", "{said}");
    // And its runs are timed from here on, held to that beginning.
    assert_eq!(said["timing"]["state"], "checking", "{said}");
    assert_eq!(said["timing"]["held_to"], "beginning", "{said}");
}

/// A script that goes on until the file `over` is there.
fn until_it_is_over() -> String {
    LONG.to_string() + "while not fs.exists(\"over\") { sum(20000) }\n"
}

/// Wait until `is` says so.
fn until(what: &str, is: impl Fn() -> bool) {
    let began = Instant::now();
    while !is() {
        assert!(began.elapsed() < Duration::from_secs(180), "never: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The run has its answer as soon as that is whole and kept. This compiler is there still when
/// the run is over: it ends when it is let.
#[test]
fn a_run_has_its_native_code_before_the_compiler_has_ended() {
    let script = until_it_is_over();
    let runs_on_for = |seconds| {
        let place = Place::new(&script);
        let lingers = format!(
            "{}\nwhile [ ! -e '{}' ]; do sleep 0.02; done",
            place.answer(&stopping(&script)),
            place.at("go").display()
        );
        place.stand_in_in(
            &place.own_bin(),
            "started",
            &print(&versions(true)),
            &lingers,
            "exit 4",
        );
        let args = ["run", "--explain-tiers", "--json", "s.cig"];
        let vars = [("CIG_WARM", "on"), ("CIG_MAX_STEPS", "0")];
        let mut run = place.command(&args, &vars);
        let run = run.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
        let run = run.expect("cig runs");
        until("an entry", || !place.entries().is_empty());
        std::thread::sleep(Duration::from_secs(seconds));
        fs::write(place.at("over"), "").expect("ends the run");
        let out = run.wait_with_output().expect("cig ends");
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        // The compiler hasn't been let yet.
        assert!(place.ended().is_empty(), "{:?}", place.ended());
        let came = tiers_object(&out)["native"]["why"] == "came";
        // What is left of the process does what it always did. What turned warm since is asked
        // about behind it.
        fs::write(place.at("go"), "").expect("lets it go");
        until("the end", || place.ended().len() == place.processes());
        assert_eq!(place.ended()[0], "Kept");
        came
    };
    // The run takes its answer at a sample, which is soon. A machine with much else to do may
    // need longer.
    assert!([1, 5, 25].into_iter().any(runs_on_for));
}

/// A compiler that fails behind a whole answer has failed, and is said to `cig doctor` and
/// judged as any that does. What the run got is kept: it was whole and right. One whose answer
/// is cut short gave none.
#[test]
fn a_compiler_that_fails_behind_its_answer_is_reported_and_the_answer_stays() {
    let section = stopping(LONG);
    // All of it but its last byte.
    let cut = format!("\nhead -c {} '", section.len() - 1);
    for (is_kept, ends) in [
        (true, "echo 'it broke' >&2\nexit 4"),
        (true, "kill -SEGV $$"),
        (false, "kill -SEGV $$"),
    ] {
        let place = Place::new(LONG);
        let mut does = format!("{}\n{ends}", place.answer(&section));
        if !is_kept {
            does = does.replace("\ncat '", &cut);
        }
        place.stand_in_in(
            &place.own_bin(),
            "started",
            &print(&versions(true)),
            &does,
            "exit 4",
        );
        let args = ["run", "--explain-tiers", "--json", "s.cig"];
        let out = place.cig(&args, &[("CIG_WARM", "wait")]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        let said = tiers_object(&out);
        let has_come = said["native"]["why"] == "came";
        assert_eq!(has_come, is_kept, "{ends}: {said}");
        assert_eq!(place.entries().len(), usize::from(is_kept), "{ends}");
        // Without an answer the run goes on by its bytecode, and asks again about what else
        // turned hot.
        let ended = place.ended();
        let failed = ended.iter().all(|came| came.starts_with("Failed("));
        assert!(failed && !ended.is_empty(), "{ended:?}");
        assert_eq!(place.doctor().len(), 1, "{ends}: {:?}", place.doctor());
    }
}

/// The process says that the entry is there with one byte, to a run that waits for it, and only
/// where that is so. One compiler has the cache's folder gone before it answers, and one is
/// another file by then.
#[test]
fn a_process_says_that_an_entry_is_kept_to_a_run_that_waits_and_only_then() {
    let waits = &["cherry", "__warm", "--running", "0", "s.cig"][..];
    let gone = |cache: &str| format!("mv '{cache}' '{cache}-was'\n: > '{cache}'\n");
    let another = |_: &str| "cp \"$0\" \"$0.new\"\nmv \"$0.new\" \"$0\"\n".to_string();
    let nothing = |_: &str| String::new();
    for (args, first, says, came) in [
        (waits, nothing as fn(&str) -> String, "+", "Kept"),
        (&["cherry", "__warm", "s.cig"], nothing, "", "Kept"),
        (waits, gone, "", "cannot keep the native code"),
        (waits, another, "", "was replaced while it ran"),
    ] {
        let place = Place::new(HOT);
        for _ in 0..4 {
            place.run_with(&[("CIG_WARM", "off")]);
        }
        assert!(place.settled(), "{}", place.kept());
        let cache = place.tin.home().join("tin").join("native");
        let first = first(&cache.display().to_string());
        place.stand_in_in(
            &place.own_bin(),
            "started",
            &print(&versions(true)),
            &(first + &place.answer(&stopping(HOT))),
            "exit 4",
        );
        let out = place.cig(args, &[]);
        assert_eq!(text(&out.stderr), "");
        assert_eq!(text(&out.stdout), says, "{came}");
        assert_eq!(place.entries().len(), usize::from(came == "Kept"), "{came}");
        let ended = place.ended();
        assert!(ended.len() == 1 && ended[0].contains(came), "{ended:?}");
    }
}

/// One process asks at a time in a home, and none waits for another. A run that has its answer
/// while the process is at its end still asks its next question behind that. When the run is over
/// and that second one is at work, it gives way.
#[test]
fn a_question_right_behind_an_answer_waits_for_the_process_that_gave_it() {
    if std::thread::available_parallelism().map_or(1, |n| n.get()) == 1 {
        return; // There the next question comes much later.
    }
    // The run goes on until its second question has come to the compiler.
    let until_then = "roll k = 0\nwhile k < 100000 and not fs.exists(\"twice\") {\n  \
                      s += second(10000)\n  k += 1\n}\n";
    let script = TWO_PHASES.replace("for k in 0..25 { s += second(10000) }\n", until_then);
    assert!(script.contains(until_then), "{script}");
    let place = Place::new(&script);
    let at = |name: &str| place.at(name).display().to_string();
    let does = format!(
        "if [ -e '{once}' ]; then\n: > '{twice}'\nwhile [ ! -e '{go}' ]; do sleep 0.02; done\n\
         cat /proc/self/stat > '{later}.new'\nmv '{later}.new' '{later}'\nfi\n\
         : > '{once}'\n{answer}\nsleep 0.3",
        once = at("once"),
        twice = at("twice"),
        go = at("go"),
        later = at("later"),
        answer = place.answer(&stopping_in(&script, 2)),
    );
    place.stand_in_in(
        &place.own_bin(),
        "started",
        &print(&versions(true)),
        &does,
        "exit 4",
    );
    let args = ["run", "--explain-tiers", "--json", "s.cig"];
    let out = place.cig(&args, &[("CIG_WARM", "on"), ("CIG_MAX_STEPS", "0")]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert!(place.at("twice").exists(), "{}", tiers_object(&out));
    fs::write(place.at("go"), "").expect("lets it go");
    wait_for(&place.at("later"), "the second question, after the run");
    #[cfg(target_os = "linux")]
    {
        let stat = |file: &Path| priority(&fs::read_to_string(file).expect("a stat"));
        let own = stat(Path::new("/proc/self/stat"));
        assert_eq!(stat(&place.at("later")), (19, own.1));
    }
    until("the end", || place.ended().len() == place.processes());
    let ended = place.ended();
    let kept = ended.iter().filter(|came| *came == "Kept").count();
    assert!(kept >= 2, "{ended:?}");
    let in_vain = ended.iter().any(|came| came.contains("another is at work"));
    assert!(!in_vain, "{ended:?}");
}

/// `sum` asks after 225,000 steps. By the end `rest` has taken 70,000, and no other question was
/// due: it begins right behind a look for something new, and is over before the next one.
const LATER: &str =
    "pull sum(n) {\n  roll t = 0\n  for i in 0..n {\n    t += i\n  }\n  snuff t\n}\n\
     pull rest(n) {\n  roll t = 1\n  for i in 0..n {\n    t += i\n  }\n  snuff t\n}\n\
     exhale sum(180000) + rest(35000)\n";

/// What [`LATER`] prints.
const LATER_SAYS: &str = "16812392501\n";

#[test]
fn a_run_asks_once_more_at_its_end_for_what_turned_warm_since_it_asked() {
    let place = Place::new(LATER);
    place.good_stand_in(&stopping(LATER));
    let args = ["run", "--explain-tiers", "--json", "s.cig"];
    let out = place.cig(&args, &[("CIG_WARM", "wait")]);
    let printed = text(&out.stdout);
    assert!(printed.starts_with(LATER_SAYS), "{printed}");
    let said = tiers_object(&out);
    let during = said["native"]["asked"].as_array().map(Vec::len);
    assert_eq!(during, Some(1), "while it ran: {said}");
    let next = said["next"].to_string();
    assert!(next.contains("asked-again"), "{next}");
    assert_eq!(
        (place.processes(), place.ended()),
        (2, vec!["Kept".into(), "Kept".into()])
    );
    // What the second one was asked about is what the next run finds, so nobody asks then.
    let out = place.cig(&args, &[("CIG_WARM", "wait")]);
    assert_eq!(tiers_object(&out)["native"]["why"], "loaded");
    assert_eq!(place.processes(), 2);
}

/// What it asks about then has each function in it that took a sample at all. `few` has two or
/// three: had it been left out, the next run would have it as bytecode, for as long as it takes
/// there.
#[test]
fn the_question_at_the_end_has_what_took_a_sample_or_two() {
    let few = "pull few(n) {\n  roll t = 2\n  for i in 0..n {\n    t += i\n  }\n  snuff t\n}\n";
    let kept_of = |source: &str| {
        let place = Place::new(source);
        place.good_stand_in(&stopping(source));
        let run = place.cig(&["run", "s.cig"], &[("CIG_WARM", "wait")]);
        assert_eq!(run.status.code(), Some(0), "{}", text(&run.stderr));
        let kept = place.cig(&["__feedback", "--kept", "s.cig"], &[]);
        let kept = text(&kept.stdout);
        let its = kept.lines().find(|line| line.contains("few"));
        (place.processes(), its.map(str::to_string))
    };
    let asks_again = format!("{few}{LATER}exhale few(20000)\n");
    let (asked, its) = kept_of(&asks_again);
    assert_eq!(asked, 2);
    let its = its.expect("a record of it");
    assert!(its.contains("samples=2^4"), "{its}");
    // One that is over before the first sample is in no question.
    let asks_once = format!("{few}exhale few(4000)\n{LONG}");
    let (asked, its) = kept_of(&asks_once);
    assert_eq!((asked, its), (1, None));
}

/// A loop that only calls what is hot, `turns` times: three steps a turn, and 203 in what it
/// calls. The run asks at some 1,100 turns, and the loop has a sample or two at the end.
fn calls_only(turns: u32) -> String {
    format!(
        "pull step(n) {{\n  roll t = 0\n  for i in 0..100 {{\n    t += i\n  }}\n  snuff t + n\n}}\n\
         roll s = 0\nfor i in 0..{turns} {{\n  s = step(s) % 1000\n}}\nexhale s\n"
    )
}

/// The bytecode calls machine code in a loop that has no sample to speak of. The run that got
/// the code while it ran asks once more at its end, if it went on for long enough. Otherwise the
/// next has it in the profile, and it's asked about when a run agrees. Then nobody asks again.
#[test]
fn a_run_whose_bytecode_calls_machine_code_all_the_time_asks_for_the_caller() {
    let args = ["run", "--explain-tiers", "--json", "s.cig"];
    for (turns, once_more) in [(9_000, true), (4_500, false)] {
        let source = calls_only(turns);
        let place = Place::new(&source);
        place.good_stand_in(&stopping(&source));
        // Now and then a run is drawn to go without its native code, to be held to the others.
        let run = |whys: &[&str]| {
            let said = tiers_object(&place.cig(&args, &[("CIG_WARM", "wait")]));
            let why = said["native"]["why"].as_str().unwrap_or_default();
            assert!(whys.contains(&why), "{said}");
            said["next"].to_string().contains("asked-again")
        };
        assert_eq!(run(&["came"]), once_more, "{turns}");
        let first = place.processes();
        assert_eq!(first, 1 + usize::from(once_more), "{turns}");
        // The second one makes all of the calls into machine code, more than any before it. That's
        // another profile, and one that agrees with it asks. While a run is checked in parts its
        // samples fall on other places each time, so one may have found some place hotter than
        // the runs before it, and doesn't agree yet.
        let mut runs = 1;
        loop {
            let stood = (place.kept(), place.processes());
            assert!(!run(&["loaded", "drawn-without"]), "{turns}");
            runs += 1;
            let kept = place.kept();
            if kept == stood.0 {
                assert_eq!(place.processes(), stood.1, "run {runs} of {turns}");
                if stood.1 > first {
                    break;
                }
            }
            assert!(runs < 24, "nobody asked, or each run finds more: {kept}");
        }
        let kept = place.kept();
        let mut calls = kept.lines().filter(|line| line.contains("callf loop"));
        assert!(calls.next().is_some(), "{kept}");
    }
}

/// What keeps a run from asking at all keeps it from asking once more.
#[test]
fn nobody_asks_once_more_with_the_setting_off_or_where_no_profile_can_be_kept() {
    let place = Place::new(LATER);
    place.good_stand_in(&stopping(LATER));
    place.run_of("s.cig", LATER_SAYS, &[("CIG_WARM", "off")]);
    assert_eq!(place.processes(), 0);
    // The run reads that there is no profile, and finds out at its first question that none
    // can be written.
    let place = Place::new(LATER);
    place.good_stand_in(&stopping(LATER));
    let profiles = place.tin.home().join("tin").join("profiles");
    fs::create_dir_all(profiles.parent().expect("the tin")).expect("the tin");
    fs::write(&profiles, "no folder").expect("a file in its place");
    place.run_of("s.cig", LATER_SAYS, &[("CIG_WARM", "wait")]);
    assert_eq!(place.processes(), 0);
}

/// [`LATER`], but that it goes on until the compiler it asked has begun, and does `more` after
/// it has printed.
fn later_until_it_began(more: &str) -> String {
    let last = "exhale sum(180000) + rest(35000)\n";
    let waits = "stick first = sum(180000)\nwhile not fs.exists(\"began\") { time.sleep_ms(1) }\nexhale first + rest(35000)\n";
    let script = LATER.replace(last, waits) + more;
    assert!(script.contains("began"));
    script
}

impl Place {
    /// A compiler that says when it has begun, and has no answer before somebody
    /// [lets it go](Self::let_go).
    fn stand_in_that_is_held(&self, source: &str) {
        let held = format!(
            "touch '{}'\nwhile [ ! -e '{}' ]; do sleep 0.02; done\n{}",
            self.at("began").display(),
            self.at("let-go").display(),
            self.answer(&stopping(source))
        );
        self.stand_in(&print(&versions(true)), &held);
    }

    fn let_go(&self) {
        fs::write(self.at("let-go"), "").expect("lets the compiler go");
    }

    /// What each `cig cherry __warm` came to, when so many were started and `ended` of them are
    /// over: a run is over before the ones it leaves.
    fn after(&self, processes: usize, ended: usize) -> Vec<String> {
        let began = Instant::now();
        while self.processes() < processes || self.ended().len() < ended {
            assert!(
                began.elapsed() < Duration::from_secs(180),
                "{} started, {:?}",
                self.processes(),
                self.ended()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(self.processes(), processes);
        self.ended()
    }

    /// What each `cig cherry __warm` came to, when `least` were started at the least, and all that
    /// were are over. A slow machine has one more here and there: a run finds more on it, or
    /// hasn't taken its answer yet when it goes on.
    fn all_over(&self, least: usize) -> Vec<String> {
        until("all of them over", || {
            let started = self.processes();
            let over = started >= least && self.ended().len() == started;
            over && {
                std::thread::sleep(Duration::from_millis(100));
                self.processes() == started
            }
        });
        self.ended()
    }

    /// How often a compiler was asked for the bodies of a script.
    fn questions(&self) -> usize {
        let started = self.started();
        started
            .iter()
            .filter(|line| line.contains("bodies"))
            .count()
    }
}

/// The run is over while the process that it asked with is at work. It leaves another, which
/// asks when that one has ended: about the profile as the run left it.
#[test]
fn a_run_that_ends_before_its_answer_leaves_one_that_waits_for_it() {
    let source = later_until_it_began("");
    let place = Place::new(&source);
    place.stand_in_that_is_held(&source);
    let out = place.run_of("s.cig", LATER_SAYS, &[("CIG_WARM", "on")]);
    assert_eq!(text(&out.stderr), "");
    until("one more behind it", || place.processes() > 1);
    assert!(place.ended().is_empty(), "{:?}", place.ended());
    place.let_go();
    let came = place.all_over(2);
    let kept = came.iter().filter(|came| *came == "Kept").count();
    assert_eq!(kept, 2, "{came:?}");
    assert_eq!(place.questions(), 2, "{:?}", place.started());
}

/// The same where the run has its answer already, and the process that gave it is at its end
/// still. (Where the run doesn't come to take it, it ends as in the test above.)
#[test]
fn a_run_that_ends_while_the_process_is_at_its_end_asks_once_more_behind_it() {
    let source = later_until_it_began("").replace("began", "kept");
    let place = Place::new(&source);
    let lingers = format!(
        "{}\nwhile [ ! -e '{}' ]; do sleep 0.02; done",
        place.answer(&stopping_in(&source, 2)),
        place.at("let-go").display()
    );
    place.stand_in_in(
        &place.own_bin(),
        "started",
        &print(&versions(true)),
        &lingers,
        "exit 4",
    );
    let mut run = place.command(&["run", "--engine", "vm", "s.cig"], &[("CIG_WARM", "on")]);
    let run = run.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let run = run.expect("cig starts");
    until("an entry", || !place.entries().is_empty());
    std::thread::sleep(Duration::from_millis(200));
    fs::write(place.at("kept"), "").expect("lets the run go on");
    let out = run.wait_with_output().expect("cig ends");
    assert_eq!(text(&out.stdout), LATER_SAYS, "{}", text(&out.stderr));
    until("one more behind it", || place.processes() > 1);
    assert!(place.ended().is_empty(), "{:?}", place.ended());
    place.let_go();
    let came = place.all_over(2);
    let kept = came.iter().filter(|came| *came == "Kept").count();
    assert_eq!(kept, 2, "{came:?}");
}

/// Two runs of one script, side by side. Each asks while it runs and has more to ask at its
/// end. One process is at work for them then. When that has ended one more asks, and whoever
/// comes behind it finds the verdict.
#[test]
fn two_runs_at_once_ask_once_more_between_them() {
    // Each goes on when both have asked and the compiler has the first question. A busy machine had
    // the first at its end before the second had begun, and that one found nothing that it would
    // have to ask for. And where the first process took its time, both were at their end before it
    // read the profile, and there was one thing to ask and not two.
    let source = later_until_it_began("").replace("\"began\"", "\"both-asked\"");
    let place = Place::new(&source);
    place.stand_in_that_is_held(&source);
    let start = || {
        let mut run = place.command(&["run", "--engine", "vm", "s.cig"], &[("CIG_WARM", "on")]);
        let run = run.stdout(Stdio::piped()).stderr(Stdio::piped());
        run.spawn().expect("cig starts")
    };
    let both = [start(), start()];
    until("one process each", || place.processes() > 1);
    until("the first question", || place.questions() > 0);
    fs::write(place.at("both-asked"), "").expect("lets both go on");
    for run in both {
        let out = run.wait_with_output().expect("cig ends");
        assert_eq!(text(&out.stdout), LATER_SAYS, "{}", text(&out.stderr));
    }
    until("one more each", || place.processes() > 3);
    place.let_go();
    let came = place.all_over(4);
    let kept = came.iter().filter(|came| *came == "Kept").count();
    assert_eq!((kept, place.questions()), (2, 2), "{came:?}");
}

/// A script that is cut short leaves no process for what it found last. The one that it asked
/// with while it ran goes on.
#[test]
fn a_run_that_is_cut_short_asks_nothing_more() {
    for (more, ends) in [("cough \"no\"\n", 1), ("exit(0)\n", 0), ("exit(3)\n", 3)] {
        // Its answer came while it ran.
        let script = LATER.to_string() + more;
        let place = Place::new(&script);
        place.good_stand_in(&stopping(&script));
        let run = ["run", "--engine", "vm", "s.cig"];
        let out = place.cig(&run, &[("CIG_WARM", "wait")]);
        assert_eq!(out.status.code(), Some(ends), "{}", text(&out.stderr));
        assert_eq!(text(&out.stdout), LATER_SAYS);
        assert_eq!((place.processes(), place.questions()), (1, 1), "{more}");
        // And it didn't.
        let script = later_until_it_began(more);
        let place = Place::new(&script);
        place.stand_in_that_is_held(&script);
        let out = place.cig(&run, &[("CIG_WARM", "on")]);
        assert_eq!(out.status.code(), Some(ends), "{}", text(&out.stderr));
        place.let_go();
        assert_eq!(place.after(1, 1), ["Kept"], "{more}");
        assert_eq!(place.questions(), 1, "{more}");
    }
}

/// The same for one that a signal ends, as Ctrl-C does. It leaves no file that is half
/// written either.
#[test]
fn a_run_that_a_signal_ends_asks_nothing_more() {
    for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGKILL] {
        let source = later_until_it_began("while true { time.sleep_ms(5) }\n");
        let place = Place::new(&source);
        place.stand_in_that_is_held(&source);
        let mut run = place
            .command(&["run", "--engine", "vm", "s.cig"], &[("CIG_WARM", "on")])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("cig starts");
        let mut line = String::new();
        let printed = run.stdout.as_mut().expect("its output");
        BufReader::new(printed).read_line(&mut line).expect("reads");
        assert_eq!(line, LATER_SAYS);
        // SAFETY: a signal to a process this test started and has not waited for.
        assert_eq!(unsafe { libc::kill(run.id() as i32, signal) }, 0);
        let ended = run.wait().expect("cig ends");
        assert_eq!(ended.signal(), Some(signal), "{ended}");
        place.let_go();
        assert_eq!(place.after(1, 1), ["Kept"], "{signal}");
        assert_eq!(place.questions(), 1, "{signal}");
        let profiles = place.tin.home().join("tin").join("profiles");
        for shard in fs::read_dir(profiles).expect("the profiles").flatten() {
            for file in fs::read_dir(shard.path()).into_iter().flatten().flatten() {
                let name = file.file_name().to_string_lossy().to_string();
                assert_eq!(name.len(), 64, "{name}");
            }
        }
    }
}

#[test]
fn a_run_that_began_on_kept_native_code_says_so_when_newer_code_came() {
    // A run that has some native code asks after sixteen times as many samples
    // as one that has none, so this one goes on for longer.
    let longer = LONG.replace("2000000", "6000000");
    // The compiler has the top level alone where somebody asks by hand, so
    // `sum` is on its bytecode and the run asks, and both functions for a run.
    let place = Place::new(&longer);
    let (_, hash) = module_of(&longer);
    let top = cig_native::fixture::stopping_section(host(), hash, &[0]).expect("a loader here");
    let at_hand = place.answer(&top.to_bytes().expect("a section"));
    let for_a_run = place.answer(&stopping(&longer));
    place.stand_in(
        &print(&versions(true)),
        &format!("case \"$*\" in\n*--auto*)\n{for_a_run}\n;;\n*)\n{at_hand}\n;;\nesac"),
    );
    let warmed = place.cig(&["cherry", "warm", "s.cig"], &[]);
    assert_eq!(warmed.status.code(), Some(0), "{}", text(&warmed.stderr));
    let args = ["run", "--explain-tiers", "--json", "s.cig"];
    let out = place.cig(&args, &[("CIG_WARM", "wait"), ("CIG_MAX_STEPS", "0")]);
    let said = tiers_object(&out);
    let native = &said["native"];
    assert_eq!(native["why"], "came", "{said}");
    let began_on = serde_json::json!({"bodies": 1, "entries": 0});
    assert_eq!(native["began_on"], began_on, "{said}");
    assert_eq!(native["bodies"], 2, "{said}");
    let words = native["text"].as_str().expect("a sentence");
    assert!(
        words.contains("this run began on what the tin had for the script (1 loop body), asked"),
        "{words}"
    );
}

#[test]
fn a_run_that_goes_on_says_what_it_is_in_to_a_compiler_that_asks() {
    // `sum` is called once, and the run is in its loop when it asks. A
    // compiler that says it takes them is told the functions with a frame:
    // the top level and `sum`.
    let place = Place::new(LONG);
    let says = format!("{}\nrunning 1", versions(true));
    place.stand_in(&print(&says), &place.answer(&stopping(LONG)));
    place.run_of("s.cig", LONG_SAYS, &[("CIG_WARM", "wait")]);
    let started = place.started();
    assert_eq!(started[0], "--versions", "{started:?}");
    assert!(started.len() > 1, "{started:?}");
    for line in &started[1..] {
        assert!(line.ends_with(" --auto --running 0,1"), "{started:?}");
    }
    assert_eq!(place.ended(), ["Kept"]);
    // One that a run asks when it is over is in nothing any more.
    let place = Place::new(HOT);
    place.stand_in(&print(&says), &place.answer(&stopping(HOT)));
    place.settle();
    place.run();
    let started = place.started();
    assert!(asked(&started), "{started:?}");
}

/// `second` turns warm when the run has asked about `first` already.
const TWO_PHASES: &str = "\
pull first(n) {
  roll t = 0
  for i in 0..n { t += i % 7 }
  snuff t
}
pull second(n) {
  roll t = 1
  for i in 0..n { t += i % 5 }
  snuff t
}
roll s = 0
for k in 0..14 { s += first(10000) }
for k in 0..25 { s += second(10000) }
exhale s
";

#[test]
fn a_run_asks_again_at_once_for_what_turned_hot_since() {
    let place = Place::new(TWO_PHASES);
    // The compiler has code for the top level and for `first`.
    let first = stopping_in(TWO_PHASES, 2);
    place.stand_in(&print(&versions(true)), &place.answer(&first));
    let args = ["run", "--explain-tiers", "--json", "s.cig"];
    let out = place.cig(&args, &[("CIG_WARM", "wait"), ("CIG_MAX_STEPS", "0")]);
    let said = tiers_object(&out);
    let asked = said["native"]["asked"].as_array().expect("its questions");
    let at: Vec<u64> = asked
        .iter()
        .map(|q| q["at"].as_u64().expect("steps"))
        .collect();
    // The first question is about `first`. The run is over long before it has run as much
    // again, and with one processor for both that's when it would ask next.
    match std::thread::available_parallelism().map_or(1, |n| n.get()) {
        1 => assert_eq!(at.len(), 1, "{said}"),
        _ => {
            // The compiler has nothing for `second` the second time either, so a third
            // question may follow.
            assert!(at.len() >= 2 && at[1] < 2 * at[0], "{said}");
        }
    }
}

#[test]
fn a_compiler_that_takes_threads_is_told_how_many_processors_are_free() {
    let all = std::thread::available_parallelism().map_or(1, |n| n.get());
    let told = |threads: usize| match threads > 1 {
        true => format!(" --threads {threads}"),
        false => String::new(),
    };
    let says = format!("{}\nrunning 1\nthreads 1", versions(true));
    // A run that goes on needs one for itself.
    let place = Place::new(LONG);
    place.stand_in(&print(&says), &place.answer(&stopping(LONG)));
    place.run_of("s.cig", LONG_SAYS, &[("CIG_WARM", "wait")]);
    let started = place.started();
    assert!(started.len() > 1, "{started:?}");
    let ends = format!(" --auto --running 0,1{}", told(all - 1));
    assert!(
        started[1..].iter().all(|line| line.ends_with(&ends)),
        "{started:?}"
    );
    // Nobody has it who asks by hand.
    let place = Place::new(LONG);
    place.stand_in(&print(&says), &place.answer(&stopping(LONG)));
    let warmed = place.cig(&["cherry", "warm", "s.cig"], &[]);
    assert_eq!(warmed.status.code(), Some(0), "{}", text(&warmed.stderr));
    let started = place.started();
    let with = |line: &&String| line.contains("--threads");
    let want = if all > 1 { started.len() - 1 } else { 0 };
    assert_eq!(started.iter().filter(with).count(), want, "{started:?}");
    assert!(
        started[1..].iter().all(|line| line.ends_with(&told(all))),
        "{started:?}"
    );
    // And one that doesn't say that it takes the option isn't told.
    let place = Place::new(LONG);
    let says = format!("{}\nrunning 1", versions(true));
    place.stand_in(&print(&says), &place.answer(&stopping(LONG)));
    place.run_of("s.cig", LONG_SAYS, &[("CIG_WARM", "wait")]);
    assert_eq!(place.started().iter().filter(with).count(), 0);
}

#[test]
fn a_compiler_is_told_which_file_was_started_and_one_that_does_not_take_that_is_asked_without() {
    let place = Place::new(HOT);
    place.good_stand_in(&stopping(HOT));
    place.settle();
    place.run();
    let exe = place.own_bin().join("cig-cherry");
    let mark = cigscript::burn::nativecache::Mark::of(&exe).expect("a file");
    let told = format!("--versions --file {}", mark.written());
    assert_eq!(place.whole_lines("started")[0], told);
    assert_eq!(place.ended(), ["Kept"]);
    // One from before that refuses the line, and is asked again.
    let place = Place::new(HOT);
    let says = format!("[ $# -gt 1 ] && exit 2\n{}", print(&versions(true)));
    place.stand_in(&says, &place.answer(&stopping(HOT)));
    place.settle();
    place.run();
    let started = place.whole_lines("started");
    assert!(started[0].starts_with("--versions --file "), "{started:?}");
    assert_eq!(started[1], "--versions", "{started:?}");
    assert_eq!(place.ended(), ["Kept"]);
}

/// Two million calls of a function that does next to nothing.
const CALLS: &str =
    "pull one(n) { snuff n + 1 }\nroll t = 0\nwhile t < 2000000 { t = one(t) }\nexhale t\n";

#[test]
fn a_run_that_lasts_gives_a_function_up_that_is_slower_with_its_native_code() {
    // The stand-in's bodies stop where they are entered: a call of `one` goes
    // into machine code and out again, and runs on the bytecode all the same.
    // So does the top level, which a run may give up as well.
    let place = Place::new(CALLS);
    place.good_stand_in(&stopping(CALLS));
    let warmed = place.cig(&["cherry", "warm", "s.cig"], &[]);
    assert_eq!(warmed.status.code(), Some(0), "{}", text(&warmed.stderr));
    let stats = place.at("stats");
    // Trials from the first steps on, as a run has them later.
    let vars = [
        ("CIG_INTERNAL_TRYING", "60000:60000"),
        ("CIG_INTERNAL_NATIVE_STATS", stats.to_str().expect("a path")),
    ];
    // A run decides by what it measures of itself, and on a machine that is
    // busy with something else one may not see enough. It then changes nothing
    // and leaves its time as any run does. That is taken away, so that what is
    // there in the end is the deciding run's.
    let paces = place.tin.home().join("tin").join("paces");
    let mut asked = 0;
    let (said, one) = loop {
        asked += 1;
        let _ = std::fs::remove_file(&stats);
        let _ = std::fs::remove_dir_all(&paces);
        let out = place.cig(&["run", "--explain-tiers", "--json", "s.cig"], &vars);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert!(text(&out.stdout).starts_with("2000000\n"));
        let said = tiers_object(&out);
        let functions = said["functions"].as_array().expect("its functions");
        let one = functions.iter().find(|f| f["name"] == "one").expect("one");
        if one["tried"]["given_up"] == true {
            let line = &place.lines("stats")[0];
            assert!(line.contains(" given_up="), "{line}");
            break (said.clone(), one.clone());
        }
        assert!(asked < 8, "no run of {asked} gave it up: {said}");
    };
    assert!(one["tried"]["ratio"].as_f64().expect("a ratio") > 1.01);
    assert_eq!(one["closed"], 1, "{said}");
    // It was on both paths, so its time is no sample of either, and the marks
    // it leaves are for the next build.
    assert!(!paces.exists(), "the run left its time");
}

#[test]
fn a_run_does_not_wait_for_an_answer_and_the_next_run_has_it() {
    // The run ends when the compiler was started, and not before: the process that starts it
    // has read the profile by then, which the run's end writes anew.
    let script = long_with_pauses_until_it_began();
    let place = Place::new(&script);
    let go = place.at("go");
    // A compiler that answers when it is let: long after the run.
    let slow = format!(
        "while [ ! -e '{}' ]; do sleep 0.05; done\n{}",
        go.display(),
        place.answer(&stopping(&script))
    );
    let began = format!("touch '{}'\n", place.at("began").display());
    place.stand_in(&(began + &print(&versions(true))), &slow);
    let explained = ["run", "--explain-tiers", "--json", "s.cig"];
    let out = place.cig(&explained, &[]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let said = tiers_object(&out);
    assert_eq!(said["native"]["state"], "none", "{said}");
    let next = said["next"].to_string();
    assert!(next.contains("asked-during"), "{said}");
    // One process, and the end of the run started no other.
    assert_eq!((place.processes(), place.ended().len()), (1, 0));
    // The run was on the bytecode to its end: its time is what the native
    // code to come is held to.
    let paces = place.tin.home().join("tin").join("paces");
    assert!(paces.exists(), "the run's time");
    fs::write(&go, "").expect("lets it go");
    let began = Instant::now();
    while place.ended().is_empty() {
        assert!(began.elapsed() < Duration::from_secs(180), "it never ended");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(place.ended(), ["Kept"]);
    let out = place.cig(&explained, &[]);
    assert_eq!(tiers_object(&out)["native"]["why"], "loaded");
}

#[test]
fn a_compiler_that_goes_wrong_costs_the_run_that_asked_nothing() {
    let wrong = [
        ("crashes", "kill -SEGV $$"),
        ("aborts", "kill -ABRT $$"),
        ("fails", "echo 'thread main panicked' >&2\nexit 101"),
        ("answers nonsense", "cat > /dev/null\necho nonsense"),
        ("says nothing", "exit 0"),
    ];
    for (what, does) in wrong {
        let place = Place::new(LONG);
        place.stand_in_in(
            &place.own_bin(),
            "started",
            &print(&versions(true)),
            does,
            does,
        );
        for vars in [[("CIG_WARM", "wait")], [("CIG_WARM", "on")]] {
            let out = place.run_of("s.cig", LONG_SAYS, &vars);
            assert_eq!(text(&out.stderr), "", "{what}");
        }
        assert!(place.entries().is_empty(), "{what}");
    }
}

#[test]
fn a_run_asks_nobody_with_warming_off_or_with_no_compiler() {
    let place = Place::new(LONG);
    place.good_stand_in(&stopping(LONG));
    place.run_of("s.cig", LONG_SAYS, &[("CIG_WARM", "off")]);
    place.run_of("s.cig", LONG_SAYS, &[("CIG_NATIVE", "0")]);
    place.untouched("turned off");
    let alone = Place::new(LONG);
    alone.run_of("s.cig", LONG_SAYS, &[("CIG_WARM", "wait")]);
    alone.untouched("no compiler");
    // What such a run saw is kept at its end all the same, so that the next
    // one like it settles the profile and the ones after it record nothing.
    alone.run_of("s.cig", LONG_SAYS, &[("CIG_WARM", "wait")]);
    assert!(place.settled(), "{}", place.kept());
    assert!(alone.settled(), "{}", alone.kept());
    // And a run that ends before a question would pay asks at its end, as it
    // did: at the second one that agrees.
    let place = Place::new(HOT);
    place.good_stand_in(&stopping(HOT));
    place.run();
    assert_eq!(place.processes(), 0);
}

// ----- a long script's first run that goes on (decision 0016) -----

/// [`LONG`] after 5 kB of comments, printing a hundred lines before its loop:
/// a script a first run leaves to the tree-walker, which looks after 26,000
/// steps whether it starts over.
fn long_and_talkative() -> String {
    let lines = "for i in 0..100 {\n  exhale \"line\", i\n}\n";
    after_comments(5_000, &format!("{lines}{LONG}"))
}

#[test]
fn a_long_scripts_first_run_starts_over_on_the_vm_when_it_goes_on() {
    let place = Place::new(&long_and_talkative());
    let off = [("CIG_WARM", "off")];
    let explained = ["run", "--explain-tiers", "--json", "s.cig"];
    let walked = place.cig(&["run", "--engine", "tree", "s.cig"], &off);
    let out = place.cig(&explained, &off);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    // Every line once, in its order, whatever was out when it started over.
    assert!(
        text(&out.stdout).starts_with(&text(&walked.stdout)),
        "{}",
        text(&out.stdout)
    );
    assert_eq!(text(&walked.stdout).lines().count(), 101);
    let said = tiers_object(&out);
    assert_eq!(said["engine"]["why"], "started-over", "{said}");
    assert_eq!(said["engine"]["ran"], "vm");
    assert_eq!(said["engine"]["module"], "lowered");
    // Its record says so, and that it was one run.
    let runs = place.cig(&["runs", "--json"], &[]);
    let runs = text(&runs.stdout);
    assert_eq!(runs.matches("started_over").count(), 1, "{runs}");
    let folders = fs::read_dir(place.tin.home().join("runs")).expect("the runs");
    let shown: String = folders
        .flatten()
        .filter(|run| run.path().is_dir())
        .map(|run| run.file_name().to_string_lossy().to_string())
        .map(|id| text(&place.cig(&["runs", &id], &[]).stdout))
        .collect();
    let said = "it began on the tree-walker and started over after 2";
    assert_eq!(shown.matches(said).count(), 1, "{shown}");
    // The module is kept: the next run starts on the VM.
    let said = tiers_object(&place.cig(&explained, &off));
    assert_eq!(said["engine"]["why"], "kept", "{said}");
}

#[test]
fn a_long_scripts_first_run_that_did_what_is_done_once_stays_where_it_is() {
    let off = [("CIG_WARM", "off")];
    let explained = ["run", "--explain-tiers", "--json", "s.cig"];
    for once in [
        "log.info(\"begins\")\n",
        "pack { \".\" }\nburn {\n  fs.write_text(\"made\", \"once\")\n}\n",
    ] {
        let place = Place::new(&after_comments(5_000, &format!("{once}{LONG}")));
        for why in ["long-first", "long-second"] {
            let out = place.cig(&explained, &off);
            assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
            let said = tiers_object(&out);
            assert_eq!(said["engine"]["why"], why, "{once}{said}");
        }
    }
    // One that ends before it looks is what it was, and so is one that was
    // told which engine to take.
    let place = Place::new(&cold_and_long());
    let said = tiers_object(&place.cig(&explained, &off));
    assert_eq!(said["engine"]["why"], "long-first", "{said}");
    let place = Place::new(&long_and_talkative());
    let asked = [
        "run",
        "--explain-tiers",
        "--json",
        "--engine",
        "tree",
        "s.cig",
    ];
    let said = tiers_object(&place.cig(&asked, &off));
    assert_eq!(said["engine"]["why"], "asked-tree", "{said}");
}

#[test]
fn a_long_script_that_waits_is_on_the_vm_from_its_first_run() {
    let off = [("CIG_WARM", "off")];
    let explained = ["run", "--explain-tiers", "--json", "s.cig"];
    let waits = "for i in 0..3 {\n  time.sleep_ms(1)\n}\n";
    let place = Place::new(&after_comments(5_000, waits));
    let said = tiers_object(&place.cig(&explained, &off));
    assert_eq!(said["engine"]["why"], "lowered-waits", "{said}");
    // One so long that lowering it would be a wait of its own does not.
    let place = Place::new(&after_comments(70_000, waits));
    let said = tiers_object(&place.cig(&explained, &off));
    assert_eq!(said["engine"]["why"], "long-first", "{said}");
}

#[test]
fn a_long_scripts_very_first_run_has_native_code_before_it_ends() {
    let script = long_and_talkative();
    let place = Place::new(&script);
    place.good_stand_in(&stopping(&script));
    let args = ["run", "--explain-tiers", "--json", "s.cig"];
    let out = place.cig(&args, &[("CIG_WARM", "wait")]);
    let said = tiers_object(&out);
    assert_eq!(said["engine"]["why"], "started-over", "{said}");
    assert_eq!(said["native"]["why"], "came", "{said}");
}

// ----- `cig run --explain-tiers` and `cig cherry why` (#339) -----

/// What `--explain-tiers` wrote: standard error from its first line on.
fn tiers(out: &Output) -> Vec<String> {
    let said = text(&out.stderr);
    let lines = said.lines().skip_while(|l| !l.starts_with("tiers of "));
    lines.map(str::to_string).collect()
}

/// The three words of what was said: the engine's, the native code's,
/// and each `next`, from the object `--json` writes last.
fn tiers_object(out: &Output) -> serde_json::Value {
    let said = text(&out.stdout);
    let last = said.lines().last().expect("a last line");
    let object: serde_json::Value = serde_json::from_str(last).expect("an object");
    object["tiers"].clone()
}

/// One file of a tin as it lies: its path, its bytes, and its modified
/// and changed times, each in seconds and nanoseconds.
type Lies = (PathBuf, Vec<u8>, i64, i64, i64, i64);

/// [`COLD`] after 5 kB of comments: longer than a first run lowers.
fn cold_and_long() -> String {
    let comment = "# a line that says nothing and makes the script a line longer\n";
    let mut script = comment.repeat(5_000 / comment.len() + 1);
    script.push_str(COLD);
    script
}

impl Place {
    /// `cig run --engine vm --explain-tiers s.cig`, waiting for a process
    /// it starts: what it said of itself. The run's own output and exit
    /// status are held to what the script gives without the flag.
    fn explained(&self, vars: &[(&str, &str)]) -> Vec<String> {
        let mut all = vec![("CIG_WARM", "wait")];
        all.extend_from_slice(vars);
        let out = self.cig(&["run", "--engine", "vm", "--explain-tiers", "s.cig"], &all);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert_eq!(text(&out.stdout), "4999950000\n");
        let said = tiers(&out);
        assert_eq!(said[0], "tiers of s.cig, this run:", "{said:?}");
        said
    }

    /// `cig cherry why s.cig`: what it printed, having ended with 0 and
    /// written nothing on standard error.
    fn why(&self) -> Vec<String> {
        let out = self.cig(&["cherry", "why", "s.cig"], &[]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert_eq!(text(&out.stderr), "");
        text(&out.stdout).lines().map(str::to_string).collect()
    }

    /// Every file under the tin's folder (the home, with the tin, the
    /// runs and the config, and the keys beside it): its bytes, its
    /// length, and its modified and changed times to the nanosecond.
    fn tin_as_it_lies(&self) -> Vec<Lies> {
        use std::os::unix::fs::MetadataExt;
        fn walk(dir: &Path, out: &mut Vec<Lies>) {
            let mut entries: Vec<PathBuf> = fs::read_dir(dir)
                .map(|d| d.filter_map(|e| e.ok().map(|e| e.path())).collect())
                .unwrap_or_default();
            entries.sort();
            for path in entries {
                let meta = fs::symlink_metadata(&path).expect("a file's times");
                let times = (
                    meta.mtime(),
                    meta.mtime_nsec(),
                    meta.ctime(),
                    meta.ctime_nsec(),
                );
                let bytes = match meta.is_file() {
                    true => fs::read(&path).expect("a file's bytes"),
                    false => Vec::new(),
                };
                out.push((path.clone(), bytes, times.0, times.1, times.2, times.3));
                if meta.is_dir() {
                    walk(&path, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(self.tin.dir.path(), &mut out);
        out
    }

    /// Make every file of the tin three days old, as a tin that was not
    /// used since is: a read that marks a file as in use moves the time
    /// of one that old.
    fn age_the_tin(&self) {
        fn walk(dir: &Path) {
            for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
                let path = entry.path();
                let meta = fs::symlink_metadata(&path).expect("a file's kind");
                if meta.is_dir() {
                    walk(&path);
                } else if meta.is_file() {
                    let old = std::time::SystemTime::now() - Duration::from_secs(3 * 86_400);
                    let file = fs::OpenOptions::new().write(true).open(&path);
                    file.and_then(|file| file.set_modified(old)).expect("ages");
                }
            }
        }
        walk(&self.tin.home().join("tin"));
    }
}

#[test]
fn explain_tiers_says_of_each_run_what_that_run_was() {
    let place = Place::new(HOT);
    place.good_stand_in(&stopping(HOT));
    // The first run lowers the script and keeps a first profile.
    let first = place.explained(&[]);
    assert_eq!(
        first,
        [
            "tiers of s.cig, this run:".to_string(),
            "  engine: the bytecode VM: `--engine vm` asks for it, and this run lowered the script itself and kept the module.".to_string(),
            "  native code: none yet: the profile has not settled. This is the first run that kept one, and a compiler is asked when a later run agrees with it.".to_string(),
            "  sum (line 1): about 200,000 steps on the bytecode.".to_string(),
            "  next: the module is kept, so the next run starts on the VM without lowering anything.".to_string(),
            "  next: this run kept a first profile of the script; when a later run agrees with it, cig-cherry is asked what pays.".to_string(),
        ]
    );
    assert_eq!(place.processes(), 0);
    // The second agrees with it and has the script compiled. What it
    // says is of itself: it ran on the bytecode, though the entry is
    // there by the time it says so.
    let second = place.explained(&[]);
    assert_eq!(place.ended(), ["Kept"]);
    assert_eq!(place.entries().len(), 1);
    assert_eq!(
        second,
        [
            "tiers of s.cig, this run:",
            "  engine: the bytecode VM, on the module the tin keeps for this text (an earlier run made it).",
            "  native code: none in this run: every step of it ran on the bytecode.",
            "  sum (line 1): about 200,000 steps on the bytecode.",
            "  next: two runs agree now, so cig-cherry was asked and this run waited for it (warm = wait): where something pays, the next run finds it compiled.",
        ]
    );
    // The third has the native code: what it is, who made it, when and
    // from what, and what each function did with it. The stand-in's
    // bodies stop where they are entered, so they count no step.
    let third = place.explained(&[]);
    assert_eq!(third.len(), 6, "{third:?}");
    assert_eq!(third[1], second[1]);
    let made = chrono::Utc::now().format("%Y-%m-%d").to_string();
    assert!(
        third[2].starts_with("  native code: 2 functions (2 loop bodies), ")
            && third[2].contains(&format!(" bytes, made on or before {made} at "))
            && third[2].ends_with(" UTC by cig-cherry 0.0.0, from the profile the script's own runs kept, as it stands. In this run the loop bodies of 2 functions were loaded and counted no step."),
        "{third:?}"
    );
    assert_eq!(third[3], "  its timing: whether it is faster is being timed: 0 of 3 runs so far, held to the script's runs from before it was there.");
    assert_eq!(third[4], "  the top level (line 1): no sample fell on its bytecode; its native code was loaded and counted no step.");
    assert_eq!(third[5], "  sum (line 1): about 200,000 steps on the bytecode; its native code was loaded and counted no step.");
    assert_eq!(place.processes(), 1, "the third run asks nothing");
    // The same as one object on standard output, after the run's own.
    let out = place.cig(
        &[
            "--json",
            "run",
            "--engine",
            "vm",
            "--explain-tiers",
            "s.cig",
        ],
        &[],
    );
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(
        tiers(&out),
        Vec::<String>::new(),
        "nothing on standard error"
    );
    let stdout = text(&out.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 3, "{stdout}");
    assert_eq!(lines[0], "4999950000");
    assert!(lines[1].starts_with("{\"run\":"), "{stdout}");
    let object = tiers_object(&out);
    assert_eq!(object["script"], "s.cig");
    assert_eq!(object["engine"]["ran"], "vm");
    assert_eq!(object["engine"]["module"], "kept");
    assert_eq!(object["engine"]["why"], "kept");
    assert_eq!(object["native"]["state"], "loaded");
    assert_eq!(
        object["native"]["text"]
            .as_str()
            .map(|t| format!("  native code: {t}")),
        Some(third[2].clone())
    );
    assert_eq!(object["native"]["bodies"], 2);
    assert_eq!(object["native"]["functions"], 2);
    assert_eq!(object["native"]["compiler"], "cig-cherry 0.0.0");
    assert_eq!(object["native"]["from"], "own-runs");
    assert!(
        object["native"]["made"]
            .as_str()
            .is_some_and(|at| at.starts_with(&made)),
        "{object}"
    );
    assert_eq!(object["native"]["entered"], 2);
    assert_eq!(object["functions"][1]["name"], "sum");
    assert_eq!(object["functions"][1]["line"], 1);
    // This run is checked. Now and then it goes without its native code for some thousand steps,
    // and takes no sample meanwhile (decision 0017, section 6). How often that is hangs on how
    // fast the machine is. But for each it has five times as many steps for itself, so most of
    // its 200,000 steps are in its samples on any.
    let samples = object["functions"][1]["samples"].as_u64();
    let samples = samples.expect("a number");
    assert!((50..=98).contains(&samples), "{samples}");
    assert_eq!(object["functions"][1]["body"], "loaded");
    assert_eq!(object["next"], serde_json::json!([]));
    // Native code turned off for one run: it is there, and not used.
    let off = place.explained(&[("CIG_NATIVE", "0")]);
    assert_eq!(off[2], "  native code: none in this run: CIG_NATIVE=0 turns native code off. The tin has some for this script, and a run without the variable uses it.");
    assert_eq!(off[3], second[3]);
    assert_eq!(off.len(), 4, "{off:?}");
    // The script is edited: another text, another module, and its first
    // run again.
    fs::write(place.at("s.cig"), HOT_TOO).expect("the script");
    let out = place.cig(
        &["run", "--explain-tiers", "s.cig"],
        &[("CIG_WARM", "wait")],
    );
    assert_eq!(text(&out.stdout), "5000050000\n");
    let edited = tiers(&out);
    assert_eq!(
        edited[1],
        format!(
            "  engine: the bytecode VM: the script is no longer than 4 KiB ({} bytes), so this run lowered it itself and kept the module.",
            HOT_TOO.len()
        )
    );
    assert_eq!(edited[2..], first[2..]);
    assert_eq!(place.processes(), 1);
}

#[test]
fn explain_tiers_says_why_a_script_has_no_native_code() {
    // No function of it is warm.
    let place = Place::new(COLD);
    place.good_stand_in(&stopping(COLD));
    let out = place.cig(&["run", "--explain-tiers", "s.cig"], &[]);
    let cold = tiers(&out);
    assert_eq!(text(&out.stdout), "45\n");
    assert_eq!(cold.len(), 4, "{cold:?}");
    assert!(
        cold[2].starts_with("  native code: none: no function ran long enough to be looked at. That's about 65,000 steps of its own in one run; this run took ")
            && cold[2].ends_with(" in all, and no function enough of them to be seen."),
        "{cold:?}"
    );
    assert_eq!(
        cold[3],
        "  next: the module is kept, so the next run starts on the VM without lowering anything."
    );
    // Warm, and never hot enough for a script this long.
    let place = Place::new(&mild_and_long());
    place.good_stand_in(&stopping(&mild_and_long()));
    let says = "1799970000\n";
    for _ in 0..2 {
        place.run_of("s.cig", says, &[("CIG_WARM", "wait")]);
    }
    let out = place.cig(
        &["run", "--explain-tiers", "s.cig"],
        &[("CIG_WARM", "wait")],
    );
    assert_eq!(text(&out.stdout), says);
    let mild = tiers(&out);
    assert_eq!(
        mild[2],
        format!(
            "  native code: none: its runs agree, and no function is hot enough to ask a compiler about. For a script of {} bytes that takes about 130,000 steps of its own in one run, and none has taken 130,000.",
            {
                let n = mild_and_long().len().to_string();
                format!("{},{}", &n[..n.len() - 3], &n[n.len() - 3..])
            }
        )
    );
    let line = mild_and_long()
        .lines()
        .take_while(|l| l.starts_with('#'))
        .count()
        + 1;
    assert_eq!(
        mild[3],
        format!("  sum (line {line}): about 120,000 steps on the bytecode.")
    );
    assert_eq!(mild.len(), 4, "{mild:?}");
    place.untouched("a script that is not hot enough");
    assert_eq!(
        place.why().last().map(String::as_str),
        Some("  now: no function is hot enough for a run to ask by itself about a script this long; cig cherry warm s.cig compiles it whatever its volume.")
    );
    // Hot and settled, with no compiler anywhere cig starts one from.
    let place = Place::new(HOT);
    place.explained(&[]);
    let none = place.explained(&[]);
    assert_eq!(none[2], "  native code: none: no compiler is there. A run starts only the cig-cherry this cig trusts or one in cig's own folders (beside cig, $CIGSCRIPT_HOME/bin, ~/.cigscript/bin), never one that only PATH names.");
    assert_eq!(none.len(), 4, "{none:?}");
    // Warming turned off.
    place.good_stand_in(&stopping(HOT));
    let off = place.explained(&[("CIG_WARM", "0")]);
    assert_eq!(off[2], "  native code: none: warming is turned off (the `warm` setting, or CIG_WARM), so no run asks a compiler. cig cherry warm s.cig compiles it by hand.");
    place.untouched("warming turned off");
    // The profile setting off: no sample, so nothing to say of a
    // function.
    let unprofiled = place.explained(&[("CIG_PROFILE", "0")]);
    assert_eq!(unprofiled[2], "  native code: none: the `profile` setting is off, so runs take no samples and nothing says what is hot.");
    assert_eq!(unprofiled.len(), 3, "{unprofiled:?}");
}

#[test]
fn explain_tiers_says_what_a_compiler_made_of_the_script() {
    // Judged, and nothing pays: the compiler's empty answer.
    let place = Place::new(HOT);
    place.settle();
    let (_, hash) = module_of(HOT);
    let nothing = cig_native::Section {
        arch: host(),
        module: hash,
        code: Vec::new(),
        entries: Vec::new(),
        sites: Vec::new(),
        bodies: Vec::new(),
        rule: cig_native::Rule::Loops,
    }
    .to_bytes()
    .expect("a section with no code");
    let report = "echo 'fn1 auto saves 10 carries 0: left out, it does not save 1.57 times what it carries' >&2\necho 'auto saves 0 carries 170,888 costs 6,300,000: does not pay' >&2";
    let answer = place.answer(&nothing);
    let answer = answer.lines().take(2).collect::<Vec<_>>().join("\n");
    place.stand_in_in(
        &place.own_bin(),
        "started",
        &print(&versions(true)),
        &format!("{answer}\n{report}"),
        "exit 9",
    );
    let asks = place.explained(&[]);
    assert_eq!(place.ended(), ["Nothing"]);
    assert_eq!(
        asks[2],
        "  native code: none in this run: every step of it ran on the bytecode."
    );
    let judged = place.explained(&[]);
    assert_eq!(judged[2], "  native code: none: cig-cherry judged this profile and nothing was kept. By its count nothing of the script pays, or it could not do the work; cig cherry why s.cig says which, and no run asks again until the profile or the compiler changes.");
    assert_eq!(judged.len(), 4, "{judged:?}");
    assert_eq!(place.processes(), 1);
    // And `why` says which: the compiler's own count, function by
    // function and in all.
    assert_eq!(
        place.why(),
        [
            "s.cig: what cig-cherry 0.0.0 makes of the profile its runs kept. The numbers are machine instructions a run.",
            "  sum (line 1): at least 130,000 steps in one run; native code would save about 10 and cost 0 to carry: left out, it does not save 1.57 times what it carries.",
            "  the script: its native code would save about 0 and carry 170,000, against 6.3 million to compile it once: that does not pay, so nothing is compiled.",
            "  now: a run has asked this compiler about this profile already, and nothing was kept; no run asks again until the profile or the compiler changes.",
        ]
    );
    assert_eq!(place.processes(), 1, "`why` starts no process of cig's");
    // Judged, and the compiler failed: what `cig doctor` holds of it.
    let place = Place::new(HOT);
    place.settle();
    place.stand_in_in(
        &place.own_bin(),
        "started",
        &print(&versions(true)),
        "cat > /dev/null\necho 'the plan broke' >&2\nexit 4",
        "exit 9",
    );
    place.explained(&[]);
    assert_eq!(place.ended().len(), 1, "{:?}", place.ended());
    let failed = place.explained(&[]);
    assert!(
        failed[2].starts_with("  native code: none: cig-cherry was asked about this profile and failed (")
            && failed[2].contains("cig-cherry failed on s.cig: asked for the typed entries, its generator failed on the script with the profile (exit status 4): the plan broke). No run asks again until the profile or the compiler changes; cig cherry why s.cig asks now and keeps nothing."),
        "{failed:?}"
    );
    // `why` meets the same failure, says it as `warm` does, and leaves
    // the doctor's line as it is.
    let doctor = place.doctor();
    let out = place.cig(&["cherry", "why", "s.cig"], &[]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
    assert!(
        text(&out.stderr).contains("error[E2382 "),
        "{}",
        text(&out.stderr)
    );
    assert_eq!(text(&out.stdout), "");
    assert_eq!(place.doctor(), doctor);
    // Another compiler's: the trust moved, by a person's `warm` of
    // another script, to a compiler that did not make this entry.
    let place = Place::new(HOT);
    place.good_stand_in(&stopping(HOT));
    for _ in 0..2 {
        place.run();
    }
    assert_eq!(place.entries().len(), 1);
    fs::write(place.at("t.cig"), HOT_TOO).expect("another script");
    place.stand_in(
        &print(&versions(true).replace("stand-in-1", "stand-in-2")),
        &place.answer(&stopping(HOT_TOO)),
    );
    let by_hand = place.cig(&["cherry", "warm", "t.cig"], &[]);
    assert_eq!(by_hand.status.code(), Some(0), "{}", text(&by_hand.stderr));
    let others = place.explained(&[("CIG_WARM", "0")]);
    assert_eq!(others[2], "  native code: none: the tin has native code for it that another compiler made than the cig-cherry this cig trusts now, so it is not used. cig cherry warm s.cig makes it again.");
    // What a build of it lost is in the profile, and said of the
    // function it is held against.
    let place = Place::new(HOT);
    place.good_stand_in(&stopping(HOT));
    for _ in 0..2 {
        place.run();
    }
    let trusted = place.trusted();
    let what = (place.ended(), place.started(), place.doctor());
    let maker: [u8; 32] = trusted
        .unwrap_or_else(|| panic!("nobody is trusted: {what:?}"))
        .0
        .try_into()
        .expect("32");
    place.rewrite_kept(HOT, |kept| {
        kept.maker = maker;
        let sum = kept.functions.iter_mut().find(|f| f.index == 1);
        let sum = sum.expect("sum");
        sum.lost = 1;
        sum.closed = vec![sum.loops.first().map_or(0, |l| l.pc)];
    });
    let mut lost = place.explained(&[]);
    // Its runs are timed, and there is a line for that.
    assert!(lost.remove(3).starts_with("  its timing: "), "{lost:?}");
    assert_eq!(lost.len(), 6, "{lost:?}");
    assert!(
        lost[2].contains(" by cig-cherry 0.0.0, from another profile than the one kept now (a file somebody named, or the kept one before it changed). In this run "),
        "{lost:?}"
    );
    assert_eq!(lost[4], "  sum (line 1): about 200,000 steps on the bytecode; its native code was loaded and counted no step; from earlier runs the profile holds against it 1 build of it that lost, 1 way in that closed.");
    assert_eq!(lost[5], "  next: two runs agree now, so cig-cherry was asked and this run waited for it (warm = wait): where something pays, the next run finds it compiled.");
    assert_eq!(place.processes(), 2, "{:?}", place.ended());
}

#[test]
fn explain_tiers_says_when_a_run_leaves_the_compiler_behind() {
    let place = Place::new(HOT);
    place.good_stand_in(&stopping(HOT));
    place.run_with(&[("CIG_WARM", "0")]);
    let out = place.cig(&["run", "--engine", "vm", "--explain-tiers", "s.cig"], &[]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let said = tiers(&out);
    assert_eq!(
        said[2],
        "  native code: none in this run: every step of it ran on the bytecode."
    );
    assert_eq!(said[4], "  next: two runs agree now, so cig-cherry was started in the background: where something pays, the next run finds it compiled.");
    // The process it left behind ends by itself.
    let began = Instant::now();
    while place.ended().is_empty() {
        assert!(
            began.elapsed() < Duration::from_secs(120),
            "the process did not end"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(place.ended(), ["Kept"]);
}

#[test]
fn explain_tiers_says_why_the_tree_walker_ran_a_script() {
    let long = cold_and_long();
    let bytes = {
        let n = long.len().to_string();
        format!("{},{}", &n[..n.len() - 3], &n[n.len() - 3..])
    };
    let place = Place::new(&long);
    let run = |vars: &[(&str, &str)], more: &[&str]| {
        let mut args = vec!["run", "--explain-tiers"];
        args.extend_from_slice(more);
        args.push("s.cig");
        let out = place.cig(&args, vars);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert_eq!(text(&out.stdout), "45\n");
        tiers(&out)
    };
    let wait = [("CIG_AUTO_LOWER", "wait")];
    // Asked for, before anything is kept: by the flag, by the variable.
    assert_eq!(
        run(&[], &["--engine", "tree"]),
        [
            "tiers of s.cig, this run:",
            "  engine: the tree-walker, because `--engine tree` asks for it.",
            "  native code: none: native code is entered from the bytecode VM, and this run was on the tree-walker.",
        ]
    );
    assert_eq!(
        run(&[("CIG_ENGINE", "tree")], &[])[1],
        "  engine: the tree-walker, because CIG_ENGINE=tree asks for it."
    );
    assert_eq!(
        run(&[], &["--no-check"])[1],
        "  engine: the tree-walker, because `--no-check` runs the script as written and only the tree-walker does that."
    );
    // The setting that keeps a long script off the VM.
    assert_eq!(
        run(&[("CIG_AUTO_LOWER", "off")], &[]),
        [
            "tiers of s.cig, this run:",
            "  engine: the tree-walker, because the `auto_lower` setting is off and the tin keeps no module for this text.",
            "  native code: none: native code is entered from the bytecode VM, and this run was on the tree-walker.",
        ]
    );
    // Its first run, its second, and its third.
    assert_eq!(
        run(&wait, &[]),
        [
            "tiers of s.cig, this run:".to_string(),
            format!("  engine: the tree-walker, because the script is longer than 4 KiB ({bytes} bytes) and this is its first run: a script that long takes the tree-walker twice before its bytecode is made."),
            "  native code: none: native code is entered from the bytecode VM, and this run was on the tree-walker.".to_string(),
            "  next: the next run is on the tree-walker too, and makes the script's bytecode in the background when it ends; the run after that is on the VM.".to_string(),
        ]
    );
    assert_eq!(
        run(&wait, &[])[1..],
        [
            format!("  engine: the tree-walker, because the script is longer than 4 KiB ({bytes} bytes) and this is its second run: its bytecode is made after this run and not before."),
            "  native code: none: native code is entered from the bytecode VM, and this run was on the tree-walker.".to_string(),
            "  next: the script's bytecode was made when this run ended (auto_lower = wait), so the next run is on the VM.".to_string(),
        ]
    );
    let third = run(&wait, &[]);
    assert_eq!(third[1], "  engine: the bytecode VM, on the module the tin keeps for this text (an earlier run made it).");
    assert!(
        third[2].starts_with("  native code: none: no function ran long enough to be looked at."),
        "{third:?}"
    );
    assert_eq!(third.len(), 3, "{third:?}");
    // A script the lowering does not take, at the run that finds that
    // out and at the run that reads it from the tin.
    let refused = fs::read_to_string(corpus_run::root().join("tests/walker/resolve-shadow.cig"))
        .expect("the corpus has this script");
    let place = Place::new(&refused);
    for _ in 0..2 {
        let out = place.cig(&["run", "--explain-tiers", "s.cig"], &[]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        let said = tiers(&out);
        assert!(
            said[1].starts_with(
                "  engine: the tree-walker, because the lowering does not take it yet: "
            ) && said[1].ends_with('.'),
            "{said:?}"
        );
        assert_eq!(said[2], "  native code: none: native code is entered from the bytecode VM, and this run was on the tree-walker.");
        assert_eq!(said.len(), 3, "{said:?}");
    }
}

#[test]
fn a_run_with_explain_tiers_is_the_run_without_it() {
    // A script that says something, burns a file, and has a hot loop;
    // and one that fails after it burned.
    let good = "exhale \"RAN\"\nburn {\n  fs.write_text(\"made.txt\", \"x\")\n}\npull sum(n) {\n  roll t = 0\n  for i in 0..n {\n    t += i\n  }\n  snuff t\n}\nexhale sum(100000)\n";
    let bad = format!("{good}exhale 1 % 0\n");
    for (source, status) in [(good, 0), (bad.as_str(), 1)] {
        let run = |explain: bool| {
            let place = Place::new(source);
            place.good_stand_in(&stopping(source));
            let mut outs = Vec::new();
            for _ in 0..3 {
                let mut args = vec!["run"];
                if explain {
                    args.push("--explain-tiers");
                }
                args.push("s.cig");
                let before = corpus_run::run_folders(&place.tin);
                let out = place.cig(&args, &[("CIG_WARM", "wait")]);
                let made: Vec<PathBuf> = corpus_run::run_folders(&place.tin)
                    .difference(&before)
                    .cloned()
                    .collect();
                let record = corpus_run::recorded(&made, place.cwd.path());
                let stderr = text(&out.stderr);
                let own: Vec<String> = stderr
                    .lines()
                    .take_while(|l| !l.starts_with("tiers of "))
                    .map(|l| corpus_run::normal(l, place.cwd.path()))
                    .collect();
                let said = tiers(&out);
                assert_eq!(said.is_empty(), !explain, "{stderr}");
                // What is said comes after everything else the run
                // writes there.
                assert_eq!(own.len() + said.len(), stderr.lines().count(), "{stderr}");
                let made = fs::read_to_string(place.at("made.txt")).ok();
                outs.push((out.status.code(), text(&out.stdout), own, record, made));
                let _ = fs::remove_file(place.at("made.txt"));
            }
            // (The word of the judging names the compiler by its path,
            // which is each place's own.)
            let judged = place.judged() != "-";
            (outs, place.processes(), place.entries().len(), judged)
        };
        let (plain, explained) = (run(false), run(true));
        assert_eq!(plain.0[0].0, Some(status));
        assert_eq!(plain.0.len(), 3);
        assert_eq!(plain, explained);
    }
}

#[test]
fn explain_tiers_has_a_sentence_for_a_stream_and_for_a_dry_run() {
    let place = Place::new(HOT);
    place.good_stand_in(&stopping(HOT));
    let stream = |args: &[&str]| {
        let mut child = place
            .command(args, &[("CIG_WARM", "wait")])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("cig starts");
        use std::io::Write;
        let mut stdin = child.stdin.take().expect("its standard input");
        stdin.write_all(HOT.as_bytes()).expect("the script");
        drop(stdin);
        let out = child.wait_with_output().expect("cig ends");
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert_eq!(text(&out.stdout), "4999950000\n");
        tiers(&out)
    };
    for _ in 0..3 {
        assert_eq!(
            stream(&["run", "--explain-tiers", "/dev/stdin"]),
            [
                "tiers of /dev/stdin, this run:".to_string(),
                format!("  engine: the bytecode VM: the script is no longer than 4 KiB ({} bytes), so this run lowered it itself; it came from a stream, so the module is not kept.", HOT.len()),
                "  native code: none: the script came from a stream (a pipe, a process substitution, standard input), and nothing is kept for a stream: no profile and no native code, so nothing of it is ever compiled.".to_string(),
            ]
        );
    }
    place.untouched("a script from a stream");
    // `why` of a stream reads nothing and says the same in a sentence:
    // of a pipe, and of a descriptor a file lies behind, which the
    // shell opened for this one command.
    for behind_a_file in [false, true] {
        let mut command = place.command(&["cherry", "why", "/dev/stdin"], &[]);
        command.stdin(match behind_a_file {
            true => Stdio::from(fs::File::open(place.at("s.cig")).expect("opens")),
            false => Stdio::piped(),
        });
        let child = command
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        let out = child
            .expect("cig starts")
            .wait_with_output()
            .expect("cig ends");
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert_eq!(text(&out.stderr), "");
        assert_eq!(text(&out.stdout), "nothing to weigh in /dev/stdin: it comes from a stream (a pipe, a process substitution, standard input), and nothing is kept for a stream: no profile, so there is nothing to weigh, and no native code\n");
    }
    // A dry run, of a script nothing is kept for and of one that is
    // warmed: it says what it is, and nothing of the functions.
    let dry = |place: &Place| {
        let out = place.cig(&["run", "--dry-run", "--explain-tiers", "s.cig"], &[]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        tiers(&out)
    };
    assert_eq!(
        dry(&place)[1..],
        [
            format!("  engine: the bytecode VM: the script is no longer than 4 KiB ({} bytes), so this run lowered it itself and kept the module.", HOT.len()),
            "  native code: none looked at: this was a dry run, which takes no samples and keeps no profile, so it says nothing of where an ordinary run of the script goes.".to_string(),
        ]
    );
    for _ in 0..3 {
        place.run();
    }
    assert_eq!(place.entries().len(), 1);
    let warmed = dry(&place);
    assert!(
        warmed[2].starts_with("  native code: 2 functions (2 loop bodies), "),
        "{warmed:?}"
    );
    assert_eq!(
        warmed.last().map(String::as_str),
        Some("  next: this was a dry run: it takes no samples and keeps no profile, so nothing follows from it.")
    );
}

#[test]
fn why_says_what_the_compiler_makes_of_the_kept_profile_and_changes_no_file() {
    // A warmed script: a line a function, and where it stands.
    let place = Place::new(HOT);
    place.good_stand_in(&stopping(HOT));
    for _ in 0..3 {
        place.run();
    }
    let (starts, processes) = (place.started().len(), place.processes());
    place.age_the_tin();
    let before = place.tin_as_it_lies();
    assert!(before.len() > 10, "{} files", before.len());
    let said = place.why();
    assert_eq!(
        said,
        [
            "s.cig: what cig-cherry 0.0.0 makes of the profile its runs kept. The numbers are machine instructions a run.",
            "  sum (line 1): at least 130,000 steps in one run; native code would save about 12 million and cost 8,600 to carry: compiled.",
            "  now: native code from this compiler is kept for it: whether it is faster is being timed: 0 of 3 runs so far, held to the script's runs from before it was there.",
        ]
    );
    // The tin as it was: every file's bytes and both of its times.
    let after = place.tin_as_it_lies();
    assert_eq!(before.len(), after.len());
    for (was, is) in before.iter().zip(&after) {
        assert_eq!(was, is, "{}", was.0.display());
    }
    // It asked the compiler what a run's process asks it, and started
    // no process of cig's own.
    let started = place.started();
    assert_eq!(started.len(), starts + 2, "{started:?}");
    assert!(
        started[starts].starts_with(&format!("entries --arch {} --report --profile ", machine()))
            && started[starts].ends_with(" --auto")
            && started[starts + 1].starts_with("bodies ")
            && started[starts + 1].ends_with(" --auto"),
        "{started:?}"
    );
    assert_eq!(place.processes(), processes);
    // A settled script nobody has asked about: what the compiler would
    // make of it, with nothing kept, trusted or judged for it.
    let place = Place::new(HOT);
    place.good_stand_in(&stopping(HOT));
    place.settle();
    place.age_the_tin();
    let before = place.tin_as_it_lies();
    let said = place.why();
    assert_eq!(said.len(), 3, "{said:?}");
    assert_eq!(
        said[2],
        "  now: nothing is kept yet: the next run that agrees with this profile asks by itself."
    );
    assert_eq!(before, place.tin_as_it_lies());
    assert_eq!(place.processes(), 0);
    assert!(!place.tin.home().join("tin").join("native").exists());
    assert_eq!(place.trusted(), None, "`why` trusts no compiler");
    assert_eq!(place.judged(), "-", "and judges no profile");
    assert_eq!(place.doctor(), Vec::<String>::new());
    // It asked what it is first: nothing is kept that would say.
    let started = place.started();
    assert_eq!(started.len(), 3, "{started:?}");
    assert_eq!(started[0], "--versions");
    // One run, so a profile that has not settled.
    let place = Place::new(HOT);
    place.good_stand_in(&stopping(HOT));
    place.run();
    assert_eq!(
        place.why().last().map(String::as_str),
        Some("  now: the profile has not settled, so no run has asked yet: a run asks when it agrees with the one before it.")
    );
    // A compiler that only PATH names: `why` asks it, a person typed
    // that, and says that no run would.
    let place = Place::new(HOT);
    place.settle();
    place.stand_in_in(
        &place.at("path"),
        "started",
        &print(&versions(true)),
        "exit 2",
        &place.answer(&stopping(HOT)),
    );
    let said = place.why();
    assert_eq!(said[2], "  now: this cig-cherry is one that only PATH names, so no run starts it by itself; cig cherry warm s.cig uses it.");
    assert_eq!(place.trusted(), None);
    // No profile yet: what the script lacks.
    let place = Place::new(COLD);
    place.good_stand_in(&stopping(COLD));
    place.run_of("s.cig", "45\n", &[]);
    assert_eq!(
        place.why(),
        [
            "no profile is kept for s.cig as it is now, so there is nothing to weigh yet.",
            "  what it lacks: a run on the VM in which one of its functions takes about 65,000 steps of its own (or as many calls by builtins, where it counts none). Such a run keeps a profile, and when a later run agrees with it, cig-cherry is asked what pays. A run that goes on asks by itself.",
            "  cig run --explain-tiers s.cig says what one run of it does.",
        ]
    );
    assert_eq!(
        place.started(),
        Vec::<String>::new(),
        "no compiler is asked"
    );
    // A profile, and no compiler anywhere: as `warm` ends.
    let place = Place::new(HOT);
    place.settle();
    let out = place.cig(&["cherry", "why", "s.cig"], &[]);
    assert_eq!(out.status.code(), Some(127), "{}", text(&out.stderr));
    assert!(
        text(&out.stderr).starts_with("cig cherry why needs cig-cherry, which is not installed\nlooked for it on PATH, then in "),
        "{}",
        text(&out.stderr)
    );
    assert_eq!(text(&out.stdout), "");
}

/// The flag on the command line of the built `cig`: `run --help` has
/// its lines after clap's own, a line with it runs, a line that gives
/// it to another command is refused, and after `--` it is the script's.
#[test]
fn run_help_lists_explain_tiers_and_a_line_with_it_is_read() {
    let place = Place::new("exhale args\n");
    for help in ["--help", "-h"] {
        let out = place.cig(&["run", help], &[]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        let said = text(&out.stdout);
        assert!(said.contains("Usage: cig run "), "{said}");
        assert!(
            said.trim_end().ends_with("`cig cherry why` asks the compiler what it makes of the script")
                && said.contains("\n      --explain-tiers\n          After the run, say on standard error which engine ran the script and why"),
            "{said}"
        );
    }
    let other = place.cig(&["check", "--help"], &[]);
    assert!(
        !text(&other.stdout).contains("--explain-tiers"),
        "{}",
        text(&other.stdout)
    );
    let why = place.cig(&["cherry", "why", "--help"], &[]);
    assert_eq!(why.status.code(), Some(0));
    assert!(
        text(&why.stdout)
            .contains("Ask cig-cherry what it makes of the profile a script's runs kept"),
        "{}",
        text(&why.stdout)
    );
    // Before the script, after it, and after `--`.
    for args in [
        &["run", "--explain-tiers", "s.cig", "--", "a"][..],
        &["run", "s.cig", "--explain-tiers", "--", "a"],
    ] {
        let out = place.cig(args, &[]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert_eq!(text(&out.stdout), "[\"a\"]\n");
        assert_eq!(
            tiers(&out).first().map(String::as_str),
            Some("tiers of s.cig, this run:")
        );
    }
    let own = place.cig(&["run", "s.cig", "--", "--explain-tiers"], &[]);
    assert_eq!(own.status.code(), Some(0), "{}", text(&own.stderr));
    assert_eq!(text(&own.stdout), "[\"--explain-tiers\"]\n");
    assert_eq!(tiers(&own), Vec::<String>::new());
    // Another command's line with it: a usage error, as any other.
    let refused = place.cig(&["check", "--explain-tiers", "s.cig"], &[]);
    assert_eq!(refused.status.code(), Some(3), "{}", text(&refused.stderr));
    assert!(
        text(&refused.stderr).contains("`--explain-tiers` is a flag of `cig run`"),
        "{}",
        text(&refused.stderr)
    );
    assert_eq!(text(&refused.stdout), "");
}

/// Where the bytes of a record of timed runs say what (`src/pace.rs`).
mod pace {
    pub const STAGE: usize = 10;
    pub const LOOKS: usize = 11;
    pub const BEFORE: usize = 12;
    pub const NATIVE: usize = 13;
    pub const BYTECODE: usize = 14;
    pub const DECIDED: usize = 16;
    pub const RATIO: usize = 24;
    pub const RUNS: usize = 28;
    pub const SAMPLES: usize = 96;
    pub const SEAL: usize = 32;
    pub const FASTER: u8 = 4;
    pub const SAME: u8 = 5;
    pub const SLOWER: u8 = 6;
}

fn now() -> u64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.expect("a clock").as_secs()
}

impl Place {
    /// The records of timed runs in this place's tin, by path.
    fn records(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let shards = fs::read_dir(self.tin.home().join("tin").join("paces"));
        for shard in shards.into_iter().flatten().flatten() {
            for file in fs::read_dir(shard.path()).into_iter().flatten().flatten() {
                out.push(file.path());
            }
        }
        out.sort();
        out
    }

    /// The bytes of the one record there is.
    fn record(&self) -> Vec<u8> {
        match &self.records()[..] {
            [one] => fs::read(one).expect("a record"),
            other => panic!("not one record: {other:?}"),
        }
    }

    /// Change the one record there is, under a seal that holds.
    fn rewrite_record(&self, change: impl FnOnce(&mut Vec<u8>)) {
        let mut bytes = self.record();
        bytes.truncate(bytes.len() - pace::SEAL);
        change(&mut bytes);
        let seal = blake3::hash(&bytes);
        bytes.extend_from_slice(seal.as_bytes());
        fs::write(&self.records()[0], bytes).expect("writes");
    }

    /// Make it say that the script's runs decided `stage`, `ago` seconds
    /// ago, at 1.07 of the bytecode's time in 20 runs and 18.
    fn decide(&self, stage: u8, ago: u64) {
        self.rewrite_record(|bytes| {
            bytes[pace::STAGE] = stage;
            for count in [pace::LOOKS, pace::BEFORE, pace::NATIVE, pace::BYTECODE] {
                bytes[count] = 0;
            }
            bytes.truncate(pace::SAMPLES);
            bytes[pace::DECIDED..][..8].copy_from_slice(&(now() - ago).to_le_bytes());
            bytes[pace::RATIO..][..4].copy_from_slice(&10_668u32.to_le_bytes());
            bytes[pace::RUNS..][..4].copy_from_slice(&[20, 0, 18, 0]);
        });
    }

    /// What a run says of the script's timing and of its native code.
    fn timing(&self, vars: &[(&str, &str)]) -> (serde_json::Value, String) {
        let mut all = vec![("CIG_WARM", "wait")];
        all.extend_from_slice(vars);
        let args = [
            "--json",
            "run",
            "--engine",
            "vm",
            "--explain-tiers",
            "s.cig",
        ];
        let out = self.cig(&args, &all);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert!(text(&out.stdout).starts_with("4999950000\n"));
        let object = tiers_object(&out);
        let why = object["native"]["why"].as_str().expect("a word");
        (object["timing"].clone(), why.to_string())
    }

    /// The script with native code its own runs had made, and one run of
    /// it since.
    fn warmed() -> Place {
        let place = Place::new(HOT);
        place.good_stand_in(&stopping(HOT));
        for _ in 0..3 {
            place.run();
        }
        assert_eq!(place.entries().len(), 1);
        place
    }

    /// What lies in the tin's folder, as it lies.
    fn in_the_tin(&self) -> Vec<Lies> {
        let tin = self.tin.home().join("tin");
        let mut all = self.tin_as_it_lies();
        all.retain(|lies| lies.0.starts_with(&tin));
        all
    }
}

#[test]
fn the_runs_of_a_script_decide_between_its_two_paths_and_then_leave_nothing() {
    let place = Place::new(HOT);
    place.good_stand_in(&stopping(HOT));
    // The two runs before there is native code each leave a sample.
    place.run();
    assert_eq!(
        (place.record()[pace::STAGE], place.record()[pace::BEFORE]),
        (0, 1)
    );
    place.run();
    assert_eq!(
        (place.record()[pace::STAGE], place.record()[pace::BEFORE]),
        (0, 2)
    );
    // The first run with it is no sample, and the next three are.
    for n in 0..3 {
        let (timing, native) = place.timing(&[]);
        assert_eq!(native, "loaded");
        assert_eq!(timing["state"], "checking", "{timing}");
        assert_eq!(
            (&timing["run"], &timing["timed"]),
            (&"native".into(), &true.into())
        );
        assert_eq!(timing["native_runs"], n, "{timing}");
        assert!(timing["ratio"].is_null() && timing["decided"].is_null());
    }
    // Then it is plainly faster, or each run draws, until they decide.
    let (mut drawn, mut last) = ([0, 0], serde_json::Value::Null);
    for n in 0..90 {
        let (timing, native) = place.timing(&[]);
        let on_the_bytecode = timing["run"] == "bytecode";
        assert_eq!(timing["timed"], true, "{timing}");
        assert_eq!(
            native == "drawn-without",
            on_the_bytecode,
            "{native}: {timing}"
        );
        drawn[usize::from(on_the_bytecode)] += 1;
        last = timing;
        if last["state"] != "trial" {
            break;
        }
        assert!(
            n > 0 || drawn == [1, 0],
            "the last check is on the native code"
        );
    }
    let state = last["state"].as_str().expect("a word").to_string();
    assert!(
        ["faster", "same", "slower"].contains(&state.as_str()),
        "{last}"
    );
    assert!(
        last["ratio"].as_f64().is_some_and(|ratio| ratio > 0.0),
        "{last}"
    );
    assert!(
        last["decided"].as_str().is_some_and(|at| at.contains('T')),
        "{last}"
    );
    // Three runs with it that are plainly faster end it wherever they come:
    // the three checks, or three of the trial's after a check that something
    // else on this machine made slow. Without them both paths have five runs.
    let plainly = state == "faster" && last["native_runs"] == 3;
    assert!(
        plainly || (drawn[0] >= 5 && drawn[1] >= 5),
        "{drawn:?}: {last}"
    );
    // From here on a run times nothing and writes nothing into the tin.
    let before = place.in_the_tin();
    for _ in 0..3 {
        let (timing, native) = place.timing(&[]);
        assert_eq!(
            (&timing["state"], &timing["timed"]),
            (&state.clone().into(), &false.into())
        );
        assert_eq!(native == "timed-slower", state == "slower");
        assert_eq!(timing["run"] == "bytecode", state == "slower");
        assert_eq!(
            (&timing["ratio"], &timing["decided"]),
            (&last["ratio"], &last["decided"])
        );
    }
    assert_eq!(place.in_the_tin(), before);
    assert_eq!(place.processes(), 1, "and no compiler was asked again");
}

#[test]
fn a_script_that_was_slower_with_its_native_code_runs_without_until_something_changes() {
    let place = Place::warmed();
    place.decide(pace::SLOWER, 5);
    let day = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let slower = format!("it takes 1.07 of the time the bytecode takes (20 runs with it and 18 without, timed on {day}), so the script runs on the bytecode alone. It is timed again in thirty days, when there is other native code, or after cig cherry reset s.cig.");
    // With the `warm` setting off nothing is timed, and that stands.
    for vars in [&[][..], &[("CIG_WARM", "0")]] {
        let said = place.explained(vars);
        assert_eq!(said[2], "  native code: none in this run: the tin has some for this script, and its runs were slower with it.");
        assert_eq!(said[3], format!("  its timing: {slower}"));
        assert_eq!(
            said[4],
            "  sum (line 1): about 200,000 steps on the bytecode."
        );
        assert_eq!(said.len(), 5, "{said:?}");
    }
    let (timing, native) = place.timing(&[]);
    assert_eq!(native, "timed-slower");
    let wants = serde_json::json!({
        "state": "slower", "run": "bytecode", "timed": false, "native_runs": 20, "bytecode_runs": 18, "held_to": "runs",
        "ratio": 1.0668, "decided": timing["decided"], "text": slower,
    });
    assert_eq!(timing, wants);
    // `why` says it, and so does a person's own warm of the same code.
    let why = place.why();
    assert_eq!(
        why.last(),
        Some(&format!(
            "  now: native code from this compiler is kept for it: {slower}"
        ))
    );
    let warm = place.cig(&["cherry", "warm", "s.cig"], &[]);
    assert_eq!(warm.status.code(), Some(0), "{}", text(&warm.stderr));
    let said = text(&warm.stdout);
    assert!(said.starts_with("warmed s.cig: 2 functions, "), "{said}");
    assert_eq!(
        said.lines().nth(1),
        Some(format!("  its runs were timed with this code before: {slower}").as_str())
    );
    assert_eq!(place.timing(&[]).1, "timed-slower", "the same build again");
    // Thirty days on it is timed again.
    place.decide(pace::SLOWER, 31 * 86_400);
    let (timing, native) = place.timing(&[("CIG_WARM", "0")]);
    assert_eq!(
        (native.as_str(), &timing["timed"]),
        ("loaded", &false.into())
    );
    let (timing, native) = place.timing(&[]);
    assert_eq!(
        (native.as_str(), &timing["state"]),
        ("loaded", &"checking".into())
    );
    // And at once when there is other native code.
    place.decide(pace::SLOWER, 5);
    let (bytes, hash) = module_of(HOT);
    let functions = cigscript::cig_bytecode::Reader::open(bytes)
        .expect("reads")
        .len() as u32;
    let fewer: Vec<u32> = (1..functions).collect();
    let other = cig_native::fixture::stopping_section(host(), hash, &fewer).expect("a loader");
    place.good_stand_in(&other.to_bytes().expect("a section"));
    let warm = place.cig(&["cherry", "warm", "s.cig"], &[]);
    assert_eq!(warm.status.code(), Some(0), "{}", text(&warm.stderr));
    assert_eq!(
        text(&warm.stdout).lines().count(),
        1,
        "nothing was timed with it"
    );
    let (timing, native) = place.timing(&[]);
    assert_eq!(
        (native.as_str(), &timing["state"]),
        ("loaded", &"checking".into())
    );
    assert_eq!(timing["native_runs"], 0);
}

#[test]
fn what_the_runs_were_timed_at_can_be_forgotten() {
    let place = Place::warmed();
    let said = |args: &[&str]| {
        let out = place.cig(args, &[]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        text(&out.stdout)
    };
    for (stage, native) in [
        (pace::SLOWER, "timed-slower"),
        (pace::FASTER, "loaded"),
        (pace::SAME, "loaded"),
    ] {
        place.decide(stage, 5);
        let (timing, came) = place.timing(&[]);
        assert_eq!((came.as_str(), &timing["timed"]), (native, &false.into()));
        assert_eq!(
            said(&["cherry", "reset", "s.cig"]),
            "forgot what the runs of s.cig were timed at: the next ones are timed from the start\n"
        );
        assert_eq!(place.records(), Vec::<PathBuf>::new());
        assert_eq!(
            said(&["cherry", "reset", "s.cig"]),
            "no run of s.cig as it is now was timed, so there is nothing to forget\n"
        );
        let (timing, came) = place.timing(&[]);
        assert_eq!(
            (came.as_str(), &timing["state"]),
            ("loaded", &"checking".into())
        );
    }
    let tin = said(&["tin", "du"]);
    assert!(
        tin.contains("what the runs of 1 script were timed at ("),
        "{tin}"
    );
    let object: serde_json::Value =
        serde_json::from_str(&said(&["--json", "tin", "du"])).expect("an object");
    assert_eq!(
        (&object["timings"], &object["timings_bytes"]),
        (&1.into(), &place.record().len().into())
    );
    let counts = || -> [serde_json::Value; 2] {
        let object: serde_json::Value =
            serde_json::from_str(&said(&["--json", "tin", "du"])).expect("an object");
        ["timings_open", "timings_slower"].map(|key| object[key].clone())
    };
    assert_eq!(counts(), [1, 0], "its runs have not decided");
    place.decide(pace::FASTER, 5);
    assert_eq!(counts(), [0, 0]);
    place.decide(pace::SLOWER, 5);
    assert_eq!(counts(), [0, 1]);
    assert!(said(&["tin", "du"]).contains(" its bytecode (1 on the bytecode); "));
    assert_eq!(
        said(&["cherry", "reset"]),
        "forgot what the runs of 1 script were timed at\n"
    );
    assert_eq!(
        said(&["cherry", "reset"]),
        "forgot what the runs of 0 scripts were timed at\n"
    );
    assert_eq!(place.entries().len(), 1, "the native code stays");
    let out = place.cig(&["cherry", "reset", "none.cig"], &[]);
    assert_eq!(out.status.code(), Some(3), "{}", text(&out.stderr));
}

#[test]
fn a_run_that_is_not_the_scripts_own_is_not_timed() {
    // Before there is native code: a script with no warm function, and one
    // whose runs keep no profile.
    let place = Place::new(COLD);
    place.run_of("s.cig", "45\n", &[]);
    place.run_of("s.cig", "45\n", &[]);
    assert!(!place.tin.home().join("tin").join("paces").exists());
    let place = Place::new(HOT);
    for vars in [("CIG_PROFILE", "0"), ("CIG_WARM", "0")] {
        place.run_with(&[vars]);
        assert_eq!(place.records(), Vec::<PathBuf>::new(), "{vars:?}");
    }
    // With it: nothing is written by a run on the bytecode because
    // somebody said so, a dry run, or one with the setting off.
    let place = Place::warmed();
    let before = place.record();
    assert_eq!((before[pace::STAGE], before[pace::NATIVE]), (2, 0));
    place.run_with(&[("CIG_NATIVE", "0")]);
    place.run_with(&[("CIG_WARM", "0")]);
    place.run_with(&[("CIG_VALIDATE", "1")]);
    let dry = place.cig(&["run", "--dry-run", "s.cig"], &[]);
    assert_eq!(dry.status.code(), Some(0), "{}", text(&dry.stderr));
    assert_eq!(place.record(), before);
    place.run();
    assert_eq!(place.record()[pace::NATIVE], 1, "and an ordinary run is");
    // One that ends in an error has done a part of its work.
    let failing = format!("{HOT}exhale sum(\"a word\")\n");
    let place = Place::new(&failing);
    place.good_stand_in(&stopping(&failing));
    for _ in 0..5 {
        let out = place.cig(&["run", "--engine", "vm", "s.cig"], &[("CIG_WARM", "wait")]);
        assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
    }
    assert_eq!(place.entries().len(), 1, "it is compiled all the same");
    assert_eq!(place.records(), Vec::<PathBuf>::new());
}
