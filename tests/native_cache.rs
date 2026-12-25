// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! `cig run` and the tin's native cache (src/cli/run.rs, src/native.rs):
//! a run that opens its script's kept module looks once for an entry
//! and, where one passes every check, runs the module with the entry's
//! native code. Everything a script can observe is then compared with
//! the same run in a tin that has no entry.
//!
//! No test here has a compiler. The entry is the fixture's section
//! (`cig_native::fixture`): a body for each named function that stops at
//! once, where it was entered, so the VM runs the function's bytecode
//! from there. That is real machine code, mapped and entered through
//! the same road a compiled body takes. It is installed by this test
//! binary run again as a child (`helper_install`), with the scratch home
//! in the child's environment, so no test changes its own.
//!
//! The tests of a script's typed entries install the fixture's section
//! with entries: each takes one `int` and answers it plus a number the
//! test picks. With 0 that is a correct entry for a function that
//! returns its argument; with 1 the entry answers differently from its
//! function, which is how a test sees that the entry ran.
//!
//! What tells a run that loaded its entry from one that fell back is
//! `CIG_INTERNAL_NATIVE_STATS`: a file the run appends one line to when
//! it found an entry. Every test that expects native code reads it.

use cigscript::burn::nativecache;
use cigscript::cig_bytecode as bc;
use cigscript::cig_native::{self as native, Arch, Tables};
use cigscript::program::{self, Build, Encoding, Section, Stage};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, SystemTime};

/// This target has a loader: the fixture's section is made, and its code
/// runs. Elsewhere there is nothing to install and the tests say so.
const LOADS: bool = cigscript::cig_native::loader::LOADS;

/// The script whose module the entry is for, as the helper reads it.
const SCRIPT_VAR: &str = "CIG_TEST_NATIVE_CACHE_SCRIPT";
/// The functions the entry has a body for, by index, with commas between.
const FUNCS_VAR: &str = "CIG_TEST_NATIVE_CACHE_FUNCS";
/// The functions the entry has a typed entry for, the same way: unset or
/// empty for none.
const ENTRIES_VAR: &str = "CIG_TEST_NATIVE_CACHE_ENTRIES";
/// What each typed entry adds to its argument.
const ADD_VAR: &str = "CIG_TEST_NATIVE_CACHE_ADD";
/// Where the typed entries leave, when they are to leave at once and not
/// to answer: the site's start, end, line and column, with commas
/// between. The site is of the remainder of two ints.
const LEAVE_VAR: &str = "CIG_TEST_NATIVE_CACHE_LEAVE";
/// The file a run that found an entry appends its line to.
const STATS_VAR: &str = "CIG_INTERNAL_NATIVE_STATS";

/// What a run that found no entry, or was not to look for one, wrote.
const NO_LINE: [&str; 0] = [];
/// The line of a run that found an entry which did not pass its checks.
const MISS: &str = "attached=0 loaded=no entered=0 steps=0 refused=0 entries=0 unit=no closed=0";

fn skipped() -> bool {
    if !LOADS {
        eprintln!("skipped: this target loads no native code");
    }
    !LOADS
}

/// A folder to run in, with a state directory of its own.
struct Sandbox {
    dir: tempfile::TempDir,
}

impl Sandbox {
    fn new() -> Sandbox {
        Sandbox {
            dir: tempfile::tempdir().expect("tempdir"),
        }
    }

    /// A sandbox that holds `source` as `s.cig`.
    fn with(source: &str) -> Sandbox {
        let s = Sandbox::new();
        s.write("s.cig", source);
        s
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.path().join(name), text).expect("write a file");
    }

    fn stats_file(&self) -> PathBuf {
        self.path().join("native-stats")
    }

    /// `exe` in the sandbox: its own home, the stats file named, and no
    /// variable of the caller's that chooses an engine, a budget, a
    /// recording or what is loaded.
    fn command(&self, exe: &Path) -> Command {
        let mut c = Command::new(exe);
        c.current_dir(self.path())
            .env("HOME", self.path())
            .env("CIGSCRIPT_HOME", self.path().join("home"))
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
            .env(STATS_VAR, self.stats_file())
            .env_remove("CI")
            .env_remove("CIG_ENGINE")
            .env_remove("CIG_MAX_STEPS")
            .env_remove("CIG_INTERNAL_FEEDBACK")
            .env_remove(program::VALIDATE_ENV)
            .env_remove(program::NATIVE_ENV)
            .env_remove(program::SELF_ENV);
        c
    }

    /// `cig ARGS`, with `vars` set.
    fn cig_env(&self, args: &[&str], vars: &[(&str, &str)]) -> Output {
        let mut c = self.command(Path::new(env!("CARGO_BIN_EXE_cig")));
        c.args(args);
        for (name, value) in vars {
            c.env(name, value);
        }
        c.output().expect("run cig")
    }

    fn cig(&self, args: &[&str]) -> Output {
        self.cig_env(args, &[])
    }

    /// Keep the module of `s.cig` in the tin, as `cig __lower` keeps it
    /// for a later run.
    fn keep(&self) {
        let out = self.cig(&["__lower", "s.cig"]);
        assert!(out.status.success(), "cig __lower: {}", text(&out.stderr));
        assert_eq!(
            files_under(&self.path().join("home/tin/modules")).len(),
            1,
            "`cig __lower` kept one module"
        );
    }

    /// Install an entry for the module of `s.cig`, with a stopping body
    /// for each function of `funcs`: the helper, as a child.
    fn install(&self, funcs: &[u32]) {
        self.install_typed(&[], 0, funcs);
    }

    /// Install an entry for the module of `s.cig`, with a typed entry
    /// that adds `add` for each function of `entries` and a stopping
    /// body for each function of `funcs`: the helper, as a child.
    fn install_typed(&self, entries: &[u32], add: i64, funcs: &[u32]) {
        let list = |of: &[u32]| {
            let of: Vec<String> = of.iter().map(u32::to_string).collect();
            of.join(",")
        };
        let helper = self
            .command(&std::env::current_exe().expect("this test binary"))
            .args(["--ignored", "--exact", "helper_install"])
            .env(SCRIPT_VAR, self.path().join("s.cig"))
            .env(FUNCS_VAR, list(funcs))
            .env(ENTRIES_VAR, list(entries))
            .env(ADD_VAR, add.to_string())
            .output()
            .expect("run the helper");
        let said = text(&helper.stdout);
        assert!(
            helper.status.success() && said.contains("1 passed"),
            "the helper did not install:\n{said}\n{}",
            text(&helper.stderr)
        );
        assert_eq!(self.entries().len(), 1, "one entry in the native cache");
    }

    /// A sandbox whose tin holds the module of `source` and an entry for
    /// it with a typed entry for each function of `entries` that leaves
    /// as soon as it is called, at a site of the remainder of two ints
    /// that lies where `at` is found in `source`.
    fn leaving(source: &str, entries: &[u32], at: &str) -> Sandbox {
        let start = source.find(at).expect("the place is in the script");
        let before = &source[..start];
        let line = before.matches('\n').count() + 1;
        let col = start - before.rfind('\n').map_or(0, |end| end + 1) + 1;
        let site = format!("{start},{},{line},{col}", start + at.len());
        let s = Sandbox::with(source);
        s.keep();
        let list: Vec<String> = entries.iter().map(u32::to_string).collect();
        let helper = s
            .command(&std::env::current_exe().expect("this test binary"))
            .args(["--ignored", "--exact", "helper_install"])
            .env(SCRIPT_VAR, s.path().join("s.cig"))
            .env(FUNCS_VAR, "")
            .env(ENTRIES_VAR, list.join(","))
            .env(LEAVE_VAR, site)
            .output()
            .expect("run the helper");
        let said = text(&helper.stdout);
        assert!(
            helper.status.success() && said.contains("1 passed"),
            "the helper did not install:\n{said}\n{}",
            text(&helper.stderr)
        );
        assert_eq!(s.entries().len(), 1, "one entry in the native cache");
        s
    }

    /// A sandbox whose tin holds the module of `source` and an entry for
    /// it with a body for each function of `funcs`.
    fn warmed(source: &str, funcs: &[u32]) -> Sandbox {
        let s = Sandbox::with(source);
        s.keep();
        s.install(funcs);
        s
    }

    /// A sandbox whose tin holds the module of `source` and an entry for
    /// it with a typed entry that adds `add` for each function of
    /// `entries` and a body for each function of `funcs`.
    fn typed(source: &str, entries: &[u32], add: i64, funcs: &[u32]) -> Sandbox {
        let s = Sandbox::with(source);
        s.keep();
        s.install_typed(entries, add, funcs);
        s
    }

    /// The entries of the native cache.
    fn entries(&self) -> Vec<PathBuf> {
        files_under(&self.path().join("home/tin").join(nativecache::DIR))
    }

    /// The lines the runs here wrote, oldest first: none when no run
    /// found an entry.
    fn lines(&self) -> Vec<String> {
        fs::read_to_string(self.stats_file())
            .map(|t| t.lines().map(str::to_string).collect())
            .unwrap_or_default()
    }

    /// The lines written since the last call, with the file taken away.
    fn take_lines(&self) -> Vec<String> {
        let lines = self.lines();
        let _ = fs::remove_file(self.stats_file());
        lines
    }

    /// Every run recorded here, by id, oldest first.
    fn runs(&self) -> Vec<String> {
        let mut ids: Vec<String> = fs::read_dir(self.path().join("home/runs"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        ids.sort();
        ids
    }

    /// A run's record and its journal as `cig runs <id> --json` gives
    /// them, without what differs between any two runs ([`steady`]; a
    /// journal line's time; a snapshot's name in the tin).
    fn record(&self, id: &str) -> (serde_json::Value, serde_json::Value) {
        let out = self.cig(&["runs", id, "--json"]);
        let mut v: serde_json::Value = serde_json::from_slice(&out.stdout)
            .unwrap_or_else(|e| panic!("cig runs {id} --json: {e}\n{}", text(&out.stderr)));
        let mut run = v["run"].take();
        steady(&mut run);
        let mut journal = v["journal"].take();
        for line in journal.as_array_mut().into_iter().flatten() {
            if let Some(o) = line.as_object_mut() {
                o.remove("at");
            }
        }
        // A snapshot is kept in the tin under a name of its own each run.
        let pack = regex::Regex::new(r#""[^"]*/tin/packs/[^"]*""#).expect("a pattern");
        let journal = pack
            .replace_all(&journal.to_string(), "\"<snapshot>\"")
            .to_string();
        let journal = serde_json::from_str(&self.normal(&journal)).expect("the journal");
        let run = serde_json::from_str(&self.normal(&run.to_string())).expect("the record");
        (run, journal)
    }

    /// Text a run wrote, without its run id and the sandbox's own name.
    fn normal(&self, s: &str) -> String {
        let id = regex::Regex::new(r"\d{8}T\d{6}-[0-9a-f]{6}").expect("a pattern");
        let mut s = id.replace_all(s, "<run>").to_string();
        let mut names = vec![self.path().to_string_lossy().to_string()];
        if let Ok(real) = self.path().canonicalize() {
            names.push(real.to_string_lossy().to_string());
        }
        names.sort_by_key(|n| std::cmp::Reverse(n.len()));
        for name in names {
            s = s.replace(&name, "<sandbox>");
        }
        s
    }

    /// The files of the sandbox's own folder that a script could have
    /// written (not its state directory, the stats file, or the script):
    /// each name with its bytes.
    fn written(&self) -> Vec<(String, Vec<u8>)> {
        let mut out: Vec<(String, Vec<u8>)> = fs::read_dir(self.path())
            .expect("the sandbox")
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|name| name != "s.cig" && name != "native-stats")
            .map(|name| {
                let bytes = fs::read(self.path().join(&name)).expect("read a file");
                (name, bytes)
            })
            .collect();
        out.sort();
        out
    }
}

/// Everything a run of a script leaves for anyone to see.
#[derive(Debug, PartialEq)]
struct Seen {
    code: Option<i32>,
    stdout: String,
    stderr: String,
    files: Vec<(String, Vec<u8>)>,
    record: Option<(serde_json::Value, serde_json::Value)>,
}

impl Sandbox {
    /// `cig ARGS` with `vars`, and all it left: what it printed, how it
    /// ended, the files in its folder, and the record and journal of the
    /// one run it recorded (`None` when it recorded none).
    fn seen(&self, args: &[&str], vars: &[(&str, &str)]) -> Seen {
        let before = self.runs();
        let out = self.cig_env(args, vars);
        let new: Vec<String> = self
            .runs()
            .into_iter()
            .filter(|id| !before.contains(id))
            .collect();
        assert!(new.len() <= 1, "one run at most: {new:?}");
        Seen {
            code: out.status.code(),
            stdout: steady_stdout(&self.normal(&text(&out.stdout))),
            stderr: self.normal(&text(&out.stderr)),
            files: self.written(),
            record: new.first().map(|id| self.record(id)),
        }
    }
}

#[cfg(unix)]
impl Sandbox {
    /// `cig ARGS` under a limit of `limit` open descriptors: a shell
    /// lowers its own limit and then becomes `cig`, which keeps it.
    fn cig_limited(&self, limit: u32, args: &[&str]) -> Output {
        let mut c = self.command(Path::new("sh"));
        c.args(["-c", "ulimit -n \"$0\" && exec \"$@\""])
            .arg(limit.to_string())
            .arg(env!("CARGO_BIN_EXE_cig"))
            .args(args);
        c.output().expect("run cig under a limit")
    }

    /// [`Sandbox::seen`], of `cig ARGS` under a limit of `limit` open
    /// descriptors, and how many run folders it made. A run that could
    /// not finish its record under the limit has a folder and may have
    /// no record to read: its record is then `None`. What is read of a
    /// record is read afterwards, under no limit.
    fn seen_limited(&self, limit: u32, args: &[&str]) -> (Seen, usize) {
        let before = self.runs();
        let out = self.cig_limited(limit, args);
        let new: Vec<String> = self
            .runs()
            .into_iter()
            .filter(|id| !before.contains(id))
            .collect();
        assert!(new.len() <= 1, "one run at most: {new:?}");
        let readable = |id: &&String| {
            let out = self.cig(&["runs", id, "--json"]);
            serde_json::from_slice::<serde_json::Value>(&out.stdout).is_ok()
        };
        let seen = Seen {
            code: out.status.code(),
            stdout: steady_stdout(&self.normal(&text(&out.stdout))),
            stderr: self.normal(&text(&out.stderr)),
            files: self.written(),
            record: new.first().filter(readable).map(|id| self.record(id)),
        };
        (seen, new.len())
    }
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).to_string()
}

/// Take out of a run's record what differs between any two runs: the
/// id, the folder, the times and the process, and between one with native
/// code and one without: what made it, the loader it went through, and
/// why a part of it did not load. The journal's head is a
/// hash over lines that carry a time: what is kept of it is whether the
/// run has one.
fn steady(run: &mut serde_json::Value) {
    for key in ["id", "cwd", "started", "finished", "pid"] {
        let had = run.as_object_mut().and_then(|o| o.remove(key));
        assert!(had.is_some(), "the record has no `{key}`: {run}");
    }
    // When the process started: Linux writes it, and a system that does
    // not give it leaves it out.
    let had = run.as_object_mut().and_then(|o| o.remove("pid_started"));
    assert!(
        had.is_some() || !cfg!(target_os = "linux"),
        "the record has no `pid_started`: {run}"
    );
    if let Some(head) = run.get_mut("journal_head").filter(|h| h.is_string()) {
        *head = serde_json::json!("<head>");
    }
    // What made its native code, which only a run that was given some says.
    let engine = run.get_mut("engine").and_then(|e| e.as_object_mut());
    let Some(engine) = engine else { return };
    if let Some(made_by) = engine.remove("native") {
        assert_eq!(made_by, "a-test", "the generator these entries name");
    }
    // The loader is this system's way for a kept entry, by its word.
    if let Some(loader) = engine.remove("loader") {
        assert_eq!(loader, cigscript::cig_native::loader::WAY);
    }
    // And a reason is the loader's own sentence, of one of its two kinds.
    if let Some(why) = engine.remove("unloaded") {
        let why = why.as_str().unwrap_or_default().to_string();
        let kinds = [
            "section `native` is damaged: ",
            "the system did not map section `native`: ",
        ];
        assert!(kinds.iter().any(|kind| why.starts_with(kind)), "{why}");
    }
}

/// The `engine` of the last run recorded in `s`, as it was written: with
/// its loader and its reason, which [`steady`] takes out.
fn engine_as_written(s: &Sandbox) -> serde_json::Value {
    let id = s.runs().pop().expect("a run");
    let out = s.cig(&["runs", &id, "--json"]);
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).expect("the run as JSON");
    v["run"]["engine"].clone()
}

/// What a run printed, with the record `--json` ends it with made
/// steady as a record read from the tin is.
fn steady_stdout(stdout: &str) -> String {
    stdout
        .split_inclusive('\n')
        .map(|line| {
            let object = line
                .starts_with("{\"run\":")
                .then(|| serde_json::from_str::<serde_json::Value>(line).ok())
                .flatten();
            match object {
                Some(mut v) => {
                    steady(&mut v["run"]);
                    format!("{v}\n")
                }
                None => line.to_string(),
            }
        })
        .collect()
}

/// Every file in the folders of `dir`: a cache's entries, laid out as
/// `<two hex>/<name>`.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for shard in fs::read_dir(dir).into_iter().flatten().flatten() {
        for file in fs::read_dir(shard.path()).into_iter().flatten().flatten() {
            out.push(file.path());
        }
    }
    out
}

/// A line's fields: `attached`, `loaded`, `entered`, `steps`, `refused`.
fn fields(line: &str) -> (u64, bool, u64, u64, u64) {
    let value = |name: &str| {
        line.split_whitespace()
            .find_map(|f| f.strip_prefix(name)?.strip_prefix('='))
            .unwrap_or_else(|| panic!("no `{name}` in `{line}`"))
    };
    let number = |name: &str| {
        value(name)
            .parse::<u64>()
            .unwrap_or_else(|_| panic!("`{name}` is no number in `{line}`"))
    };
    let loaded = match value("loaded") {
        "yes" => true,
        "no" => false,
        other => panic!("loaded={other} in `{line}`"),
    };
    (
        number("attached"),
        loaded,
        number("entered"),
        number("steps"),
        number("refused"),
    )
}

/// The script's module as `cig run` and `cig __lower` lower it: checked,
/// then lowered under no name. Its bytes and its hash.
fn lowered(source: &str) -> (Vec<u8>, [u8; 32]) {
    let ast = cigscript::syntax::parse(source).expect("the script parses");
    assert!(cigscript::check::check(&ast, &[]).ok(), "the script checks");
    let module = cigscript::lower::module_bytes(&ast, "").expect("the script lowers");
    let hash = bc::module_hash(&module).expect("a module has a header");
    (module, hash)
}

/// Not a test of its own: the tests here run it as a child, in their
/// scratch home. It lowers the script as `cig run` does and installs,
/// for that module, the fixture's section with a stopping body for each
/// function named and, where the caller names any, a typed entry for
/// each of those.
#[test]
#[ignore = "a helper the tests beside it run as a child, in their scratch home"]
fn helper_install() {
    let (Some(script), Some(funcs)) = (std::env::var_os(SCRIPT_VAR), std::env::var(FUNCS_VAR).ok())
    else {
        return;
    };
    let list = |text: &str| -> Vec<u32> {
        text.split(',')
            .filter(|f| !f.trim().is_empty())
            .map(|f| f.trim().parse().expect("a function's index"))
            .collect()
    };
    let funcs = list(&funcs);
    let entries = list(&std::env::var(ENTRIES_VAR).unwrap_or_default());
    let add: i64 = std::env::var(ADD_VAR)
        .ok()
        .map_or(0, |add| add.parse().expect("a number to add"));
    let source = fs::read_to_string(script).expect("the script");
    let (_, hash) = lowered(&source);
    let arch = Arch::host().expect("a machine native code is made for");
    let leave = std::env::var(LEAVE_VAR).ok().filter(|at| !at.is_empty());
    let section = match leave {
        None => native::fixture::entry_section(arch, hash, &entries, add, &funcs),
        Some(at) => {
            let at = list(&at);
            let site = native::Site {
                start: at[0],
                end: at[1],
                line: at[2],
                col: at[3],
                kind: native::Exit::Operator,
                op: native::op::REM,
                left: native::Ty::Int,
                right: native::Ty::Int,
                in_loop: false,
            };
            native::fixture::leaving_section(arch, hash, &entries, site, &funcs)
        }
    };
    let section = section
        .expect("a target with a loader")
        .to_bytes()
        .expect("a section");
    let tables = Tables::parse(&section).expect("its tables");
    let made_by = native::cache::Versions {
        generator: "a-test".to_string(),
        ..nativecache::this_cig()
    };
    // The compiler the entry names is the one this tin trusts: this
    // test binary, which lies where the record says, as it was.
    let compiler = std::env::current_exe().expect("this test binary");
    let mark = nativecache::Mark::of(&compiler).expect("its mark");
    nativecache::trust(&[0x4D; 32], mark, &compiler).expect("trusts");
    nativecache::install(&hash, &section, &tables, &made_by, &[0x4D; 32]).expect("installs");
    // The entry reads back as a run reads it: its head, then every body.
    let head = nativecache::find(&hash)
        .and_then(|found| found.head())
        .expect("the entry's head");
    assert_eq!(
        (head.entries(), head.bodies()),
        (entries.len(), funcs.len())
    );
    assert_eq!(head.unit().is_some(), !entries.is_empty());
    assert!((0..head.bodies()).all(|index| head.body(index).is_some()));
}

// ----- the scripts ------------------------------------------------------

/// A loop at the top level: one function, the top level itself.
const LOOP: &str = "\
roll total = 0
for i in 0..200 {
  total += i * 2
}
exhale total
";

/// Calls between functions, a closure among them: the top level, `add`,
/// `twice`, `counter` and the function `counter` makes.
const CALLS: &str = "\
pull add(a, b) {
  snuff a + b
}
pull twice(n) {
  snuff add(n, n)
}
pull counter(start) {
  roll n = start
  snuff pack() => n + 1
}
roll total = 0
for i in 0..50 {
  stick f = counter(i)
  total = add(total, twice(i)) + f()
}
exhale total
";

/// An error raised in a function and caught by its caller, time and
/// again, and one that is not caught: the run fails at its line.
const CAUGHT: &str = "\
pull risky(n) {
  if n % 3 == 0 {
    cough \"no ${n}\"
  }
  snuff n
}
roll caught = 0
roll sum = 0
for i in 1..20 {
  try {
    sum += risky(i)
  } ashtray e {
    caught += 1
    exhale e.message, e.line
  }
}
exhale caught, sum
exhale risky(9)
";

/// A burn inside a loop and one after it: files written, a journal, a
/// record that counts them.
const BURN: &str = "\
roll total = 0
for i in 0..3 {
  total += i
  burn {
    fs.write_text(\"w${i}.txt\", \"line ${i}\")
  }
}
burn {
  fs.write_text(\"sum.txt\", \"${total}\")
}
exhale total
";

/// A loop that needs more steps than the run is given.
const LONG: &str = "\
roll total = 0
for i in 0..100000 {
  total += i
}
exhale total
";

// ----- the tests ----------------------------------------------------------

/// A script, the functions its entry has a body for, the `cig` arguments
/// that run it, and the exit status that run ends with.
struct Case {
    what: &'static str,
    source: &'static str,
    funcs: &'static [u32],
    args: &'static [&'static str],
    code: i32,
}

/// Five scripts, each run from its kept module in two tins that differ
/// by the entry alone: what it prints, how it ends, the files it wrote,
/// its record and its journal are the same, and the run with the entry
/// says it loaded the entry's code and entered it.
#[test]
fn a_run_with_an_entry_loads_it_and_says_what_the_vm_says() {
    if skipped() {
        return;
    }
    let run: &[&str] = &["run", "s.cig"];
    let case = |what, source, funcs, args, code| Case {
        what,
        source,
        funcs,
        args,
        code,
    };
    // Every function of each script runs, so every body is entered.
    let cases = [
        case("a loop", LOOP, &[0], run, 0),
        case("calls", CALLS, &[0, 1, 2, 3, 4], run, 0),
        case("a caught error", CAUGHT, &[0, 1], run, 1),
        case("a burn", BURN, &[0], run, 0),
        case(
            "a budget that runs out mid-loop",
            LONG,
            &[0],
            &["run", "--max-steps", "5000", "s.cig"],
            1,
        ),
        case(
            "a burn, as --json",
            BURN,
            &[0],
            &["--json", "run", "s.cig"],
            0,
        ),
        case(
            "a burn, as a dry run",
            BURN,
            &[0],
            &["run", "--dry-run", "s.cig"],
            0,
        ),
    ];
    for Case {
        what,
        source,
        funcs,
        args,
        code,
    } in cases
    {
        // A dry run is not recorded: what shows it ran from the kept
        // module is that the run beside it loaded the entry.
        let recorded = !args.contains(&"--dry-run");
        let plain = Sandbox::with(source);
        plain.keep();
        let want = plain.seen(args, &[]);
        assert_eq!(want.code, Some(code), "{what}, no entry: {}", want.stderr);
        assert_eq!(want.record.is_some(), recorded, "{what}: its record");
        if let Some((run, _)) = &want.record {
            assert_eq!(
                run["engine"],
                serde_json::json!({"engine": "vm", "module": "cached"}),
                "{what}: the run was from the kept module"
            );
        }
        assert_eq!(plain.lines(), NO_LINE, "{what}: no entry, no line");

        let warm = Sandbox::warmed(source, funcs);
        let got = warm.seen(args, &[]);
        assert_eq!(got, want, "{what}: the run with an entry");

        let lines = warm.lines();
        assert_eq!(lines.len(), 1, "{what}: one line a run: {lines:?}");
        let bodies = funcs.len() as u64;
        assert_eq!(
            fields(&lines[0]),
            (bodies, true, bodies, 0, 0),
            "{what}: the entry's code was loaded and every body entered: {}",
            lines[0]
        );
    }
}

/// A run from a kept module with no entry: nothing says so, nothing is
/// made under the tin for it, and no key is made.
#[test]
fn a_run_with_no_entry_writes_no_stats_and_adds_no_mmap() {
    if skipped() {
        return;
    }
    let s = Sandbox::with(LOOP);
    s.keep();
    let out = s.cig(&["run", "s.cig"]);
    assert_eq!(text(&out.stdout), "39800\n", "{}", text(&out.stderr));
    assert!(!s.stats_file().exists(), "a run with no entry wrote a line");
    let tin = s.path().join("home/tin");
    assert!(
        !tin.join(nativecache::DIR).exists(),
        "a run with no entry made the native cache's folder"
    );
    let keys: Vec<String> = fs::read_dir(s.path().join("keys"))
        .expect("the keys directory")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    assert!(
        !keys.is_empty() && !keys.iter().any(|k| k == nativecache::KEY_FILE),
        "a run with no entry made the native key: {keys:?}"
    );
}

/// One byte of an entry changed: the run is the run with no entry, on
/// the machine a module without bodies runs on, and its line says that
/// nothing was attached.
#[test]
fn a_damaged_entry_is_a_silent_miss_on_the_plain_machine() {
    if skipped() {
        return;
    }
    let plain = Sandbox::with(CALLS);
    plain.keep();
    let want = plain.seen(&["run", "s.cig"], &[]);
    assert_eq!(want.code, Some(0), "{}", want.stderr);

    // Bytes that are never run, whatever a reader makes of them: one of
    // the header's MAC, one of the first row's MAC, and the file's last
    // (the footer of the section's tables).
    let head = native::cache::HEAD_LEN;
    let row_mac = native::cache::HEADER_LEN + 16;
    for (what, at) in [
        ("the header's MAC", Some(head)),
        ("a row's MAC", Some(row_mac)),
        ("the last byte", None),
    ] {
        let warm = Sandbox::warmed(CALLS, &[0, 1, 2, 3, 4]);
        let entry = warm.entries().pop().expect("the entry");
        let mut bytes = fs::read(&entry).expect("read the entry");
        let at = at.unwrap_or(bytes.len() - 1);
        bytes[at] ^= 0x01;
        fs::write(&entry, &bytes).expect("write the entry");

        let got = warm.seen(&["run", "s.cig"], &[]);
        assert_eq!(got, want, "{what} changed: the run");
        assert_eq!(warm.lines(), [MISS], "{what} changed: the line");
        assert_eq!(
            fs::read(&entry).expect("read the entry"),
            bytes,
            "{what} changed: the run left the entry as it found it"
        );
    }
}

/// `CIG_NATIVE=0`: the bytecode runs, nothing says an entry was found,
/// and the entry is not read: its bytes and its time are as they were.
#[test]
fn cig_native_0_leaves_the_entry_alone() {
    if skipped() {
        return;
    }
    let s = Sandbox::warmed(LOOP, &[0]);
    let entry = s.entries().pop().expect("the entry");
    // Two days old: a read moves an entry's time forward when it is a
    // day old, so a read would show.
    let old = SystemTime::now() - Duration::from_secs(2 * 24 * 3600);
    fs::OpenOptions::new()
        .write(true)
        .open(&entry)
        .and_then(|f| f.set_modified(old))
        .expect("set the entry's time");
    let state = || {
        let meta = fs::metadata(&entry).expect("the entry");
        (
            fs::read(&entry).expect("read the entry"),
            meta.modified().expect("its time"),
        )
    };
    let before = state();

    let out = s.cig_env(&["run", "s.cig"], &[(program::NATIVE_ENV, "0")]);
    assert_eq!(text(&out.stdout), "39800\n", "{}", text(&out.stderr));
    assert_eq!(s.lines(), NO_LINE, "CIG_NATIVE=0 wrote a line");
    let after = state();
    assert!(
        after.0 == before.0,
        "CIG_NATIVE=0 changed the entry's bytes"
    );
    assert_eq!(after.1, before.1, "CIG_NATIVE=0 moved the entry's time");

    // Without the variable the same entry is read and loaded: its time
    // moves, which is what the lines above would have seen.
    let out = s.cig(&["run", "s.cig"]);
    assert_eq!(text(&out.stdout), "39800\n", "{}", text(&out.stderr));
    let lines = s.lines();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(fields(&lines[0]).1, "{}", lines[0]);
    let after = state();
    assert!(after.0 == before.0, "a read changed the entry's bytes");
    assert!(after.1 > before.1, "a read did not move the entry's time");
}

/// A recorded run attaches nothing: `cig __feedback`, and a run the
/// variable asks to record, print what they print with no entry, and
/// write no line.
#[test]
fn a_recorded_run_attaches_nothing() {
    if skipped() {
        return;
    }
    let plain = Sandbox::with(CALLS);
    plain.keep();
    let warm = Sandbox::warmed(CALLS, &[0, 1, 2, 3, 4]);
    let same = |what: &str, args: &[&str], vars: &[(&str, &str)]| {
        let want = plain.seen(args, vars);
        assert_eq!(want.code, Some(0), "{what}: {}", want.stderr);
        let got = warm.seen(args, vars);
        assert_eq!(got, want, "{what}: the run with an entry");
        assert_eq!(warm.lines(), NO_LINE, "{what} wrote a line");
    };
    same("cig __feedback", &["__feedback", "s.cig"], &[]);
    same(
        "CIG_INTERNAL_FEEDBACK=all",
        &["run", "s.cig"],
        &[("CIG_INTERNAL_FEEDBACK", "all")],
    );
    let record = plain.seen(&["__feedback", "s.cig"], &[]).stdout;
    assert!(
        record.contains("feedback: recordings=") && !record.contains("recordings=0"),
        "`cig __feedback` recorded: {record}"
    );

    // The entry is one a run that records nothing loads.
    let got = warm.seen(&["run", "s.cig"], &[]);
    assert_eq!(got.code, Some(0), "{}", got.stderr);
    let lines = warm.lines();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(fields(&lines[0]).1, "{}", lines[0]);
}

/// Run a program just written. A multithreaded test process can hit
/// ETXTBSY: another test's fork still holds the file open for writing
/// between its fork and its exec. That passes in a moment; try again.
fn output(c: &mut Command) -> std::io::Result<Output> {
    for _ in 0..80 {
        match c.output() {
            Err(e) if cfg!(unix) && e.raw_os_error() == Some(26) => {
                std::thread::sleep(Duration::from_millis(25));
            }
            other => return other,
        }
    }
    c.output()
}

/// A compiled program runs its own module and looks for no entry, with
/// one for that very module in the tin.
#[test]
fn a_compiled_program_looks_for_no_entry() {
    if skipped() {
        return;
    }
    let s = Sandbox::warmed(LOOP, &[0]);

    // The stage `b` program a compiler makes of the script: the module
    // is the kept module, byte for byte, so the entry is for it.
    let (module, _) = lowered(LOOP);
    let target = format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS);
    let mut b = Build::new("s", "s.cig", LOOP, "test-compiler 0", &target);
    b.stage = Stage::B;
    b.sections.push(Section {
        id: "bytecode".to_string(),
        version: bc::FORMAT_VERSION,
        encoding: Encoding::Stored,
        required: true,
        bytes: module,
    });
    let runtime = fs::read(env!("CARGO_BIN_EXE_cig")).expect("read cig");
    let exe = s
        .path()
        .join(format!("s-program{}", std::env::consts::EXE_SUFFIX));
    fs::write(&exe, program::append2(&runtime, &b).expect("a program")).expect("write it");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).expect("make it runnable");
    }

    let out = output(&mut s.command(&exe)).expect("run the program");
    assert_eq!(text(&out.stdout), "39800\n", "{}", text(&out.stderr));
    assert_eq!(s.lines(), NO_LINE, "a compiled program wrote a line");

    // The script's own run, in the same tin, finds the entry and loads
    // it: it was there for the program to find.
    let out = s.cig(&["run", "s.cig"]);
    assert_eq!(text(&out.stdout), "39800\n", "{}", text(&out.stderr));
    let lines = s.lines();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(fields(&lines[0]).1, "{}", lines[0]);
}

/// An entry in a tin that holds no module yet: the run that lowers the
/// script and keeps its module does not attach, and the next run, from
/// the kept module, does. The entry was installed under the hash of a
/// module lowered apart from any run, so the kept module is that module.
#[test]
fn a_run_that_lowers_its_script_does_not_attach_and_the_next_does() {
    if skipped() {
        return;
    }
    let s = Sandbox::with(CALLS);
    s.install(&[0, 1, 2, 3, 4]);
    assert!(
        files_under(&s.path().join("home/tin/modules")).is_empty(),
        "no module is kept yet"
    );

    let first = s.seen(&["run", "--engine", "vm", "s.cig"], &[]);
    assert_eq!(first.code, Some(0), "{}", first.stderr);
    assert_eq!(
        first.record.as_ref().map(|(run, _)| run["engine"].clone()),
        Some(serde_json::json!({"engine": "vm", "module": "lowered"})),
    );
    assert_eq!(s.lines(), NO_LINE, "the run that lowered wrote a line");

    let second = s.seen(&["run", "--engine", "vm", "s.cig"], &[]);
    assert_eq!(second.code, Some(0), "{}", second.stderr);
    assert_eq!(
        second.record.as_ref().map(|(run, _)| run["engine"].clone()),
        Some(serde_json::json!({"engine": "vm", "module": "cached"})),
    );
    assert_eq!(second.stdout, first.stdout);
    let lines = s.lines();
    assert_eq!(lines.len(), 1, "{lines:?}");
    let (attached, loaded, entered, _, refused) = fields(&lines[0]);
    assert!(
        attached == 5 && loaded && entered >= 1 && refused == 0,
        "the run from the kept module: {}",
        lines[0]
    );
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

/// Every system call of `cig run s.cig` that names a path or makes a
/// memory file, a line each, as `strace` writes them.
fn traced(s: &Sandbox) -> Vec<String> {
    traced_as(s, "trace=%file,memfd_create", &[])
}

/// The system calls of `cig run s.cig`, run with `vars` set, that `calls`
/// names (what `strace -e` takes): a line each, as `strace` writes them.
fn traced_as(s: &Sandbox, calls: &str, vars: &[(&str, &str)]) -> Vec<String> {
    use wait_timeout::ChildExt;
    let trace = s.path().join("strace.txt");
    let mut child = s
        .command(Path::new("strace"))
        .args(["-f", "-e", calls, "-o"])
        .arg(&trace)
        .arg(env!("CARGO_BIN_EXE_cig"))
        .args(["run", "s.cig"])
        .envs(vars.iter().copied())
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
    text.lines().map(str::to_string).collect()
}

/// What a module with no entry costs: one question about the entry's
/// name, answered "no such file", and nothing else that has to do with
/// the native cache. No folder of it is read, no file under it opened,
/// the native key is not asked for, and no memory file is made. A run
/// with an entry, traced the same way, shows what the first would have
/// shown had it done more.
///
/// `CIG_REQUIRE_NATIVE_TRACE=1` turns a skipped trace (no `strace`) into
/// a failure.
#[test]
fn the_first_stat_is_the_only_cost_of_no_entry() {
    if skipped() {
        return;
    }
    if !cfg!(target_os = "linux") || !have_strace() {
        assert!(
            std::env::var_os("CIG_REQUIRE_NATIVE_TRACE").is_none(),
            "strace is not installed"
        );
        eprintln!("skipped: strace is not installed");
        return;
    }
    let call = |line: &str| {
        let rest = line.split_once(' ').map_or(line, |(_, rest)| rest);
        rest.split('(').next().unwrap_or("").trim().to_string()
    };
    let cache = format!("/tin/{}/", nativecache::DIR);
    let about_cache = |lines: &[String]| -> Vec<String> {
        lines
            .iter()
            .filter(|l| {
                l.contains(&cache)
                    || l.contains(nativecache::KEY_FILE)
                    || l.contains("memfd_create")
            })
            .cloned()
            .collect()
    };

    let s = Sandbox::with(LOOP);
    s.keep();
    let lines = traced(&s);
    assert!(
        lines.iter().any(|l| l.contains("/tin/modules/")),
        "the trace shows the run's files: {} lines",
        lines.len()
    );
    let ours = about_cache(&lines);
    assert_eq!(ours.len(), 1, "one call, and no more: {ours:#?}");
    assert!(
        matches!(call(&ours[0]).as_str(), "statx" | "newfstatat" | "lstat"),
        "the one call asks for the entry's name: {}",
        ours[0]
    );
    assert!(
        ours[0].contains("ENOENT"),
        "and is told there is none: {}",
        ours[0]
    );
    assert!(!s.stats_file().exists(), "a run with no entry wrote a line");

    // With an entry, the same trace shows the open, the key and the
    // memory file: the calls the run above did not make.
    let warm = Sandbox::warmed(LOOP, &[0]);
    let ours = about_cache(&traced(&warm));
    let has = |name: &str, what: &str| {
        ours.iter()
            .any(|l| call(l).starts_with(name) && l.contains(what))
    };
    assert!(has("open", &cache), "the entry is opened: {ours:#?}");
    assert!(
        has("open", nativecache::KEY_FILE),
        "the key is read: {ours:#?}"
    );
    assert!(
        has("memfd_create", "cig-native"),
        "a memory file is made: {ours:#?}"
    );
    let lines = warm.take_lines();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(fields(&lines[0]).1, "{}", lines[0]);
}

/// What the compiler costs a run. A tin's record of the compiler it
/// trusts lies in the native key's file, which a run with an entry reads
/// for the key: so the record costs no call of its own. What it does
/// cost is one question about the file at the compiler's path, asked
/// through any link, after the key's file was opened. A run with no
/// entry asks about neither.
///
/// `CIG_REQUIRE_NATIVE_TRACE=1` turns a skipped trace (no `strace`) into
/// a failure.
#[test]
fn a_run_with_an_entry_asks_once_about_the_trusted_compiler() {
    if skipped() || !can_trace() {
        return;
    }
    // Where the helper's record says the trusted compiler lies: this
    // test binary, which the helper is too.
    let compiler_path = std::env::current_exe().expect("this test binary");
    let compiler_path = compiler_path.to_str().expect("utf-8");
    let call = |line: &str| {
        let rest = line.split_once(' ').map_or(line, |(_, rest)| rest);
        rest.split('(').next().unwrap_or("").trim().to_string()
    };
    let about = |lines: &[String], what: &str| -> Vec<String> {
        lines.iter().filter(|l| l.contains(what)).cloned().collect()
    };
    // A question about a file, and whether it is about the link itself or
    // what it leads to: glibc asks both ways by one call with a flag, musl
    // by two calls.
    let asks = |line: &str| {
        matches!(
            call(line).as_str(),
            "stat" | "lstat" | "statx" | "newfstatat"
        )
    };
    let of_the_link = |line: &str| call(line) == "lstat" || line.contains("AT_SYMLINK_NOFOLLOW");

    let warm = Sandbox::warmed(LOOP, &[0]);
    let lines = traced(&warm);
    let compiler = about(&lines, compiler_path);
    assert_eq!(compiler.len(), 1, "one call, and no more: {compiler:#?}");
    assert!(
        asks(&compiler[0]),
        "it asks about the file: {}",
        compiler[0]
    );
    assert!(
        !of_the_link(&compiler[0]),
        "through a link, as starting it would: {}",
        compiler[0]
    );
    assert!(
        compiler[0].trim_end().ends_with("= 0"),
        "and it is there: {}",
        compiler[0]
    );
    // The key's file: asked about once, opened once, and nothing else
    // names it. The record is what that one open read.
    let key = about(&lines, nativecache::KEY_FILE);
    assert_eq!(key.len(), 2, "one question and one open: {key:#?}");
    assert!(asks(&key[0]) && of_the_link(&key[0]), "{}", key[0]);
    assert!(call(&key[1]).starts_with("open"), "{}", key[1]);
    let at = |line: &String| lines.iter().position(|l| l == line).expect("in the trace");
    assert!(
        at(&key[1]) < at(&compiler[0]),
        "the compiler is asked about once the record is read"
    );
    let said = warm.take_lines();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        fields(&said[0]).1,
        "the traced run loaded its entry: {}",
        said[0]
    );

    // With the record there and no entry: neither is asked about.
    for entry in warm.entries() {
        fs::remove_file(entry).expect("removes the entry");
    }
    let lines = traced(&warm);
    assert!(
        lines.iter().any(|l| l.contains("/tin/modules/")),
        "the trace shows the run's files"
    );
    assert_eq!(about(&lines, compiler_path), Vec::<String>::new());
    assert_eq!(about(&lines, nativecache::KEY_FILE), Vec::<String>::new());
}

// ----- when a body's code is loaded, and what the line says of it --------

/// A script with a function it never calls.
const UNCALLED: &str = "\
pull never(n) {
  snuff n + 1
}
pull once(n) {
  snuff n * 2
}
exhale once(21)
";

/// Three functions, and a top level that says `before` and then goes on
/// as `$calls` says. The entries the tests install for these scripts
/// have a body for each function and none for the top level, so no body
/// is asked for before `before` is said.
macro_rules! three_functions {
    ($calls:literal) => {
        concat!(
            "pull one(n) {\n  snuff n + 1\n}\n",
            "pull two(n) {\n  snuff n * 2\n}\n",
            "pull three(n) {\n  snuff n - 3\n}\n",
            "exhale \"before\"\n",
            $calls
        )
    };
}

/// Calls the second of the three, once.
const CALLS_ONE: &str = three_functions!("exhale two(21)\n");
/// Calls none of the three.
const CALLS_NONE: &str = three_functions!("exhale 42\n");
/// Calls each of the three, and the second a second time.
const CALLS_EACH: &str =
    three_functions!("exhale one(1)\nexhale two(21)\nexhale three(45)\nexhale two(4)\n");
/// What `CALLS_EACH` prints.
const EACH_SAYS: &str = "before\n2\n42\n42\n8\n";
/// The functions of those three scripts that get a body: each but the
/// top level.
const THREE: &[u32] = &[1, 2, 3];

/// The calls a trace of the lazy load is made of: what names a path,
/// what makes a memory file, a positioned read, a mapping, a write and
/// a close.
const LAZY: &str = "trace=%file,memfd_create,pread64,mmap,write,close";

/// Whether a run can be traced here: on Linux, with `strace` installed.
/// Where it cannot, a test that reads a trace says so and holds what
/// needs none; `CIG_REQUIRE_NATIVE_TRACE=1` turns that into a failure.
fn can_trace() -> bool {
    if cfg!(target_os = "linux") && have_strace() {
        return true;
    }
    assert!(
        std::env::var_os("CIG_REQUIRE_NATIVE_TRACE").is_none(),
        "strace is not installed"
    );
    eprintln!("skipped: strace is not installed");
    false
}

/// One thing a traced run did with its entry or its native code, or one
/// line its script said.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Did {
    /// A read of the entry through a descriptor the run has open on it
    /// at that moment: where in the file, and how many bytes.
    Read { at: u64, len: u64 },
    /// A memory file was made.
    MemoryFile,
    /// A memory file was mapped to be run.
    Mapped,
    /// The entry's own file was mapped to be run. No run does.
    MappedEntry,
    /// The script wrote this to its standard output.
    Said(String),
}

fn said(line: &str) -> Did {
    Did::Said(format!("{line}\n"))
}

/// What a run traced with [`LAZY`] did, in the order it did it: every
/// positioned read of the entry while the handle on it is open, every
/// memory file, every mapping that can be run of a memory file or of
/// the entry, and every write to the standard output.
fn did(lines: &[String]) -> Vec<Did> {
    let cache = format!("/tin/{}/", nativecache::DIR);
    // The descriptors that are open on the entry and on memory files.
    let mut entry: Option<String> = None;
    let mut memory: Vec<String> = Vec::new();
    let mut out = Vec::new();
    let number = |text: Option<&str>, line: &str| -> u64 {
        text.and_then(|t| t.trim().parse().ok())
            .unwrap_or_else(|| panic!("no number where one is read: {line}"))
    };
    for line in lines {
        // `<pid> <call>(<arguments>) = <result>`
        let rest = line.split_once(' ').map_or(line.as_str(), |(_, rest)| rest);
        let Some((call, after)) = rest.trim_start().split_once('(') else {
            continue;
        };
        // The result is what follows the last ` = `; a short call is
        // padded with spaces before it.
        let Some((args, result)) = after.rsplit_once(" = ") else {
            continue;
        };
        let Some(args) = args.trim_end().strip_suffix(')') else {
            continue;
        };
        let result = result.split_whitespace().next().unwrap_or("");
        let first = args.split(", ").next().unwrap_or("");
        match call {
            "open" | "openat" if args.contains(&cache) && result != "-1" => {
                entry = Some(result.to_string());
            }
            "memfd_create" if result != "-1" => {
                memory.push(result.to_string());
                out.push(Did::MemoryFile);
            }
            "close" => {
                if entry.as_deref() == Some(first) {
                    entry = None;
                }
                memory.retain(|fd| fd != first);
            }
            // `pread64(fd, "...", count, offset)`
            "pread64" if entry.as_deref() == Some(first) => {
                let mut ends = args.rsplitn(3, ", ");
                let at = number(ends.next(), line);
                let len = number(ends.next(), line);
                out.push(Did::Read { at, len });
            }
            // `mmap(addr, length, prot, flags, fd, offset)`
            "mmap" if args.contains("PROT_EXEC") => {
                let fd = args.rsplit(", ").nth(1).unwrap_or("");
                if memory.iter().any(|m| m == fd) {
                    out.push(Did::Mapped);
                } else if entry.as_deref() == Some(fd) {
                    out.push(Did::MappedEntry);
                }
            }
            // `write(1, "before\n", 7)`
            "write" if first == "1" => {
                let text = args
                    .split_once('"')
                    .and_then(|(_, text)| text.rsplit_once('"'))
                    .map_or("", |(text, _)| text);
                out.push(Did::Said(text.replace("\\n", "\n")));
            }
            _ => {}
        }
    }
    out
}

/// Where the parts of an entry lie in its file.
struct Layout {
    /// The code's first byte: after the header and the rows.
    code_at: u64,
    /// The first byte of the tables part: after the code.
    tables_at: u64,
    /// The first resume point of the tables' first body.
    resumes_at: u64,
    /// The file's length.
    len: u64,
    /// The entries' unit's place, when the entry has typed entries: its
    /// first byte, which is the code's, and its length.
    unit: Option<(u64, u64)>,
    /// Each body's place: its first byte, and its length.
    bodies: Vec<(u64, u64)>,
}

impl Layout {
    /// The layout of the sandbox's one entry, read from its file as it
    /// was installed.
    fn of(s: &Sandbox) -> Layout {
        let entry = s.entries().pop().expect("the entry");
        let bytes = fs::read(entry).expect("read the entry");
        let (parsed, tables) = native::cache::Entry::parse(&bytes).expect("an entry");
        let code_at = native::cache::HEADER_LEN + parsed.rows.len() * native::cache::ROW_LEN;
        let resumes: usize = tables.bodies.iter().map(|b| b.resumes.len()).sum();
        // The resume table ends the tables, before the footer and the
        // four bytes that pad an odd count of resume points.
        let resumes_at = bytes.len()
            - native::format::FOOTER_LEN
            - (resumes % 2) * native::format::RESUME_LEN
            - resumes * native::format::RESUME_LEN;
        let code_at = code_at as u64;
        // The unit's row is the first, exactly when the tables hold an
        // entry; a row a body follows.
        let mut rows = parsed
            .rows
            .iter()
            .map(|row| (code_at + u64::from(row.offset), u64::from(row.len)));
        let unit = match tables.entries.is_empty() {
            true => None,
            false => rows.next(),
        };
        Layout {
            code_at,
            tables_at: code_at + u64::from(tables.code_len),
            resumes_at: resumes_at as u64,
            len: bytes.len() as u64,
            unit,
            bodies: rows.collect(),
        }
    }

    /// The entries' unit loaded: read, its own bytes and no other, put
    /// in a memory file, and mapped.
    fn unit_loaded(&self) -> [Did; 3] {
        let (at, len) = self.unit.expect("an entry with typed entries");
        [Did::Read { at, len }, Did::MemoryFile, Did::Mapped]
    }

    /// The two reads of the head: the header with the rows, from the
    /// file's first byte to the code's; and the tables part, from the
    /// code's end to the file's.
    fn head(&self) -> Vec<Did> {
        vec![
            Did::Read {
                at: 0,
                len: self.code_at,
            },
            Did::Read {
                at: self.tables_at,
                len: self.len - self.tables_at,
            },
        ]
    }

    /// The read of body `index`: its own bytes, and no other.
    fn body(&self, index: usize) -> Did {
        let (at, len) = self.bodies[index];
        Did::Read { at, len }
    }

    /// Body `index` loaded: read, put in a memory file, and mapped.
    fn loaded(&self, index: usize) -> [Did; 3] {
        [self.body(index), Did::MemoryFile, Did::Mapped]
    }

    /// `what` read no byte of the code, made no memory file and mapped
    /// nothing to be run.
    fn touches_no_code(&self, what: &Did) -> bool {
        match what {
            Did::Read { at, len } => at + len <= self.code_at || *at >= self.tables_at,
            Did::Said(_) => true,
            Did::MemoryFile | Did::Mapped | Did::MappedEntry => false,
        }
    }
}

/// A body's code is read, checked, put in a memory file and mapped when
/// a frame of its function first comes on top, and not before. A script
/// with three functions that have bodies says `before` and then calls
/// one: the run reads the entry's head where it finds the entry (two
/// reads, no byte of code), then the script says `before`, and only
/// then is that one body read (its own bytes, in one read), one memory
/// file made and one mapping. The other two bodies are never read.
///
/// Without `strace` the trace is not read: what the run prints and its
/// line (three bodies, one entered) are held all the same.
#[test]
fn a_run_reads_no_body_before_its_functions_first_frame() {
    if skipped() {
        return;
    }
    let one_entered =
        ["attached=3 loaded=yes entered=1 steps=0 refused=0 entries=0 unit=no closed=0"];
    let s = Sandbox::warmed(CALLS_ONE, THREE);
    let out = s.cig(&["run", "s.cig"]);
    assert_eq!(text(&out.stdout), "before\n42\n", "{}", text(&out.stderr));
    assert_eq!(s.take_lines(), one_entered, "one function of three ran");

    // With a body for the top level too, that body is entered at the
    // run's first frame; the function the run never calls has a body
    // and it is not entered.
    let two_entered =
        ["attached=3 loaded=yes entered=2 steps=0 refused=0 entries=0 unit=no closed=0"];
    let top = Sandbox::warmed(UNCALLED, &[0, 1, 2]);
    let out = top.cig(&["run", "s.cig"]);
    assert_eq!(text(&out.stdout), "42\n", "{}", text(&out.stderr));
    assert_eq!(
        top.take_lines(),
        two_entered,
        "a plain run enters the bodies of the functions it runs"
    );

    if !can_trace() {
        return;
    }
    let at = Layout::of(&s);
    let mut want = at.head();
    want.push(said("before"));
    want.extend(at.loaded(1));
    want.push(said("42"));
    assert_eq!(
        did(&traced_as(&s, LAZY, &[])),
        want,
        "the head where the entry is found, and the one body after `before`"
    );
    assert_eq!(s.take_lines(), one_entered, "the traced run");

    // The top level's body is loaded at the run's first frame, before
    // the script does anything, and the called function's at its own.
    let at = Layout::of(&top);
    let mut want = at.head();
    want.extend(at.loaded(0));
    want.extend(at.loaded(2));
    want.push(said("42"));
    assert_eq!(
        did(&traced_as(&top, LAZY, &[])),
        want,
        "a body for the top level"
    );
    assert_eq!(top.take_lines(), two_entered, "the traced run");
}

/// One thing a traced run did with its entry's file, or one line its
/// script said: what [`steps`] reads of a trace.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Step {
    /// The entry's file was opened.
    Opened,
    /// It was read through that descriptor: where, and how many bytes.
    Read { at: u64, len: u64 },
    /// That descriptor was closed.
    Closed,
    /// A memory file was made.
    MemoryFile,
    /// The script wrote this to its standard output.
    Said(String),
}

/// What a run traced with [`LAZY`] did with its entry's file, in the
/// order it did it: each time it opened the file, each positioned read
/// through that descriptor, each time it closed it, every memory file it
/// made, and every write to the standard output.
fn steps(lines: &[String]) -> Vec<Step> {
    let cache = format!("/tin/{}/", nativecache::DIR);
    let mut entry: Option<String> = None;
    let mut out = Vec::new();
    for line in lines {
        // `<pid> <call>(<arguments>) = <result>`
        let rest = line.split_once(' ').map_or(line.as_str(), |(_, rest)| rest);
        let Some((call, after)) = rest.trim_start().split_once('(') else {
            continue;
        };
        let Some((args, result)) = after.rsplit_once(" = ") else {
            continue;
        };
        let Some(args) = args.trim_end().strip_suffix(')') else {
            continue;
        };
        let result = result.split_whitespace().next().unwrap_or("");
        let first = args.split(", ").next().unwrap_or("");
        match call {
            "open" | "openat" if args.contains(&cache) && result != "-1" => {
                assert_eq!(entry, None, "the entry opened twice at once: {line}");
                entry = Some(result.to_string());
                out.push(Step::Opened);
            }
            "close" if entry.as_deref() == Some(first) => {
                entry = None;
                out.push(Step::Closed);
            }
            "memfd_create" if result != "-1" => out.push(Step::MemoryFile),
            // `pread64(fd, "...", count, offset)`
            "pread64" if entry.as_deref() == Some(first) => {
                let mut ends = args.rsplitn(3, ", ");
                let number = |text: Option<&str>| -> u64 {
                    text.and_then(|t| t.trim().parse().ok())
                        .unwrap_or_else(|| panic!("no number where one is read: {line}"))
                };
                let at = number(ends.next());
                let len = number(ends.next());
                out.push(Step::Read { at, len });
            }
            // `write(1, "before\n", 7)`
            "write" if first == "1" => {
                let text = args
                    .split_once('"')
                    .and_then(|(_, text)| text.rsplit_once('"'))
                    .map_or("", |(text, _)| text);
                out.push(Step::Said(text.replace("\\n", "\n")));
            }
            _ => {}
        }
    }
    assert_eq!(entry, None, "the run ended with its entry open");
    out
}

/// A run holds its entry's file open only while it reads it. Where the
/// entry is found the file is opened, the head is read in two reads, and
/// the file is closed, before the script does anything. A body's first
/// frame opens it again, reads that body's bytes in one read and closes
/// it, and only then is the memory file made. So no descriptor of the
/// entry is open while the script runs, and none is open with a memory
/// file's. The same for the entries' unit, at the first call that could
/// use a typed entry.
#[test]
fn a_run_has_its_entry_open_only_while_it_reads_it() {
    if skipped() || !can_trace() {
        return;
    }
    let read = |what: Did| match what {
        Did::Read { at, len } => Step::Read { at, len },
        other => panic!("not a read: {other:?}"),
    };
    let said = |line: &str| Step::Said(format!("{line}\n"));

    let s = Sandbox::warmed(CALLS_ONE, THREE);
    let at = Layout::of(&s);
    let mut want = vec![Step::Opened];
    want.extend(at.head().into_iter().map(read));
    want.extend([Step::Closed, said("before")]);
    want.extend([
        Step::Opened,
        read(at.body(1)),
        Step::Closed,
        Step::MemoryFile,
        said("42"),
    ]);
    assert_eq!(
        steps(&traced_as(&s, LAZY, &[])),
        want,
        "the entry is closed after its head, and again after the one body"
    );

    // A unit and a body: each read has an open and a close of its own.
    let typed = Sandbox::typed(TYPED_CALL, SAME, 1, ONE);
    let at = Layout::of(&typed);
    let (unit_at, unit_len) = at.unit.expect("a unit");
    let mut want = vec![Step::Opened];
    want.extend(at.head().into_iter().map(read));
    want.extend([Step::Closed, said("before")]);
    want.extend([
        Step::Opened,
        Step::Read {
            at: unit_at,
            len: unit_len,
        },
        Step::Closed,
        Step::MemoryFile,
        said("42"),
    ]);
    want.extend([
        Step::Opened,
        read(at.body(0)),
        Step::Closed,
        Step::MemoryFile,
        said("45"),
    ]);
    assert_eq!(
        steps(&traced_as(&typed, LAZY, &[])),
        want,
        "the unit and the body, each under an open and a close of its own"
    );

    // A body that does not pass is read under an open and a close too,
    // and nothing is made of it.
    let warm = Sandbox::warmed(CALLS_ONE, THREE);
    let entry = warm.entries().pop().expect("the entry");
    let at = Layout::of(&warm);
    let mut bytes = fs::read(&entry).expect("read the entry");
    bytes[at.bodies[1].0 as usize] ^= 0x01;
    fs::write(&entry, &bytes).expect("write the entry");
    let mut want = vec![Step::Opened];
    want.extend(at.head().into_iter().map(read));
    want.extend([Step::Closed, said("before")]);
    want.extend([Step::Opened, read(at.body(1)), Step::Closed, said("42")]);
    assert_eq!(steps(&traced_as(&warm, LAZY, &[])), want, "a damaged body");
}

/// A function the run never enters costs no read of its body: the same
/// three functions with bodies and a script that calls none of them.
/// The entry is read twice, for its head, and neither read touches a
/// byte between the code's first and the tables' first; no memory file
/// is made and nothing is mapped to be run.
///
/// Without `strace` the trace is not read: what the run prints and its
/// line (three bodies, none entered, none refused) are held all the
/// same.
#[test]
fn a_function_never_entered_costs_no_read_of_its_body() {
    if skipped() {
        return;
    }
    let none_entered =
        ["attached=3 loaded=yes entered=0 steps=0 refused=0 entries=0 unit=no closed=0"];
    let s = Sandbox::warmed(CALLS_NONE, THREE);
    let out = s.cig(&["run", "s.cig"]);
    assert_eq!(text(&out.stdout), "before\n42\n", "{}", text(&out.stderr));
    assert_eq!(s.take_lines(), none_entered, "no function of three ran");

    if !can_trace() {
        return;
    }
    let at = Layout::of(&s);
    let got = did(&traced_as(&s, LAZY, &[]));
    assert!(
        got.iter().all(|what| at.touches_no_code(what)),
        "a body was read, or code was made ready, for a function never entered: {got:#?}"
    );
    let mut want = at.head();
    want.extend([said("before"), said("42")]);
    assert_eq!(got, want, "the head's two reads and nothing more");
    assert_eq!(s.take_lines(), none_entered, "the traced run");
}

/// One byte of one body changed in the tin: that function runs its
/// bytecode and the others their native code. What the run prints, how
/// it ends, the files it wrote, its record and its journal are those of
/// the run with no entry, and its line says two bodies entered and one
/// refused.
///
/// With `strace`: the damaged body is read once, at its function's
/// first frame, and nothing is made of it, not at that frame and not at
/// the function's next; the bodies on either side are loaded as they
/// would be.
#[test]
fn a_damaged_body_is_one_function_on_its_bytecode() {
    if skipped() {
        return;
    }
    let plain = Sandbox::with(CALLS_EACH);
    plain.keep();
    let want = plain.seen(&["run", "s.cig"], &[]);
    assert_eq!(want.code, Some(0), "{}", want.stderr);
    assert_eq!(want.stdout, EACH_SAYS);

    let warm = Sandbox::warmed(CALLS_EACH, THREE);
    let entry = warm.entries().pop().expect("the entry");
    let at = Layout::of(&warm);
    // The first byte of the second body's code.
    let mut bytes = fs::read(&entry).expect("read the entry");
    bytes[at.bodies[1].0 as usize] ^= 0x01;
    fs::write(&entry, &bytes).expect("write the entry");

    let one_refused =
        ["attached=3 loaded=yes entered=2 steps=0 refused=1 entries=0 unit=no closed=0"];
    let got = warm.seen(&["run", "s.cig"], &[]);
    assert_eq!(got, want, "the run with a damaged body");
    assert_eq!(warm.take_lines(), one_refused, "two bodies of three");
    // The run's record names the loader and says why a body did not load,
    // and `cig runs` shows both in a line.
    assert_eq!(
        engine_as_written(&warm),
        serde_json::json!({
            "engine": "vm",
            "module": "cached",
            "native": "a-test",
            "loader": cigscript::cig_native::loader::WAY,
            "unloaded": "section `native` is damaged: body 1 did not read back with the MAC of its row",
        })
    );
    let id = warm.runs().pop().expect("a run");
    let shown = text(&warm.cig(&["runs", &id]).stdout);
    let line = format!(
        "  loader    {}; native code did not load: section `native` is damaged: body 1 did not read back with the MAC of its row\n",
        cigscript::cig_native::loader::WAY
    );
    assert!(shown.contains(&line), "{shown}");
    assert_eq!(
        fs::read(&entry).expect("read the entry"),
        bytes,
        "the run left the entry as it found it"
    );

    if !can_trace() {
        return;
    }
    let mut want = at.head();
    want.push(said("before"));
    want.extend(at.loaded(0));
    want.push(said("2"));
    // `two`, the first time: its body is read and does not pass.
    want.push(at.body(1));
    want.push(said("42"));
    want.extend(at.loaded(2));
    want.push(said("42"));
    // `two`, the second time: nothing is read.
    want.push(said("8"));
    assert_eq!(
        did(&traced_as(&warm, LAZY, &[])),
        want,
        "the damaged body is read once and nothing is made of it"
    );
    assert_eq!(warm.take_lines(), one_refused, "the traced run");
}

/// One byte of a row changed, and in a second entry one byte of the
/// tables part: the head does not pass, so the run is a miss before any
/// code is read. The bytes are ones only the header's MAC holds: the
/// first byte of the second row's own MAC, and the first resume point
/// of the first body. The script calls every function that has a body,
/// and still no read of the entry touches its code, no memory file is
/// made and nothing is mapped to be run.
///
/// Without `strace` the trace is not read: what the run prints and its
/// line (nothing attached) are held all the same.
#[test]
fn a_damaged_row_or_tables_part_is_a_miss_before_any_code_is_read() {
    if skipped() {
        return;
    }
    let trace = can_trace();
    let second_row_mac = (native::cache::HEADER_LEN + native::cache::ROW_LEN + 16) as u64;
    for what in ["a row", "the tables part"] {
        let s = Sandbox::warmed(CALLS_EACH, THREE);
        let entry = s.entries().pop().expect("the entry");
        let at = Layout::of(&s);
        let place = match what {
            "a row" => second_row_mac,
            _ => at.resumes_at,
        };
        assert!(
            place < at.code_at || place >= at.tables_at,
            "{what}: byte {place} is code"
        );
        let mut bytes = fs::read(&entry).expect("read the entry");
        bytes[place as usize] ^= 0x01;
        fs::write(&entry, &bytes).expect("write the entry");

        let out = s.cig(&["run", "s.cig"]);
        assert_eq!(text(&out.stdout), EACH_SAYS, "{}", text(&out.stderr));
        assert_eq!(s.take_lines(), [MISS], "{what} changed: the line");

        if !trace {
            continue;
        }
        let got = did(&traced_as(&s, LAZY, &[]));
        assert!(
            got.iter().all(|did| at.touches_no_code(did)),
            "{what} changed, and code was read or made ready: {got:#?}"
        );
        let says: String = got
            .iter()
            .filter_map(|did| match did {
                Did::Said(line) => Some(line.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(says, EACH_SAYS, "{what} changed: the traced run");
        assert_eq!(s.take_lines(), [MISS], "{what} changed: the traced run");
    }
}

/// `CIG_VALIDATE=1` loads every body where the entry is found, before
/// the script does anything: with three functions that have bodies and
/// a script that calls none, each body is read, put in a memory file
/// and mapped before the script's first write, and nothing after it.
///
/// Without `strace` the trace is not read: what the run prints and its
/// line (three bodies, three entered) are held all the same, for that
/// script and for one with a body for the top level.
#[test]
fn cig_validate_loads_every_body_at_the_attach() {
    if skipped() {
        return;
    }
    let validate = [(program::VALIDATE_ENV, "1")];
    let all_entered =
        ["attached=3 loaded=yes entered=3 steps=0 refused=0 entries=0 unit=no closed=0"];
    let s = Sandbox::warmed(CALLS_NONE, THREE);
    let out = s.cig_env(&["run", "s.cig"], &validate);
    assert_eq!(text(&out.stdout), "before\n42\n", "{}", text(&out.stderr));
    assert_eq!(s.take_lines(), all_entered, "every body is held");

    let top = Sandbox::warmed(UNCALLED, &[0, 1, 2]);
    let out = top.cig_env(&["run", "s.cig"], &validate);
    assert_eq!(text(&out.stdout), "42\n", "{}", text(&out.stderr));
    assert_eq!(
        top.take_lines(),
        all_entered,
        "CIG_VALIDATE=1 holds every body before the run"
    );

    if !can_trace() {
        return;
    }
    let at = Layout::of(&s);
    let got = did(&traced_as(&s, LAZY, &validate));
    let first = got
        .iter()
        .position(|did| matches!(did, Did::Said(_)))
        .expect("the script said something");
    let (attach, run) = got.split_at(first);
    assert_eq!(
        run,
        [said("before"), said("42")],
        "nothing is loaded once the script runs"
    );
    let mut want = at.head();
    for index in 0..3 {
        want.extend(at.loaded(index));
    }
    assert_eq!(attach, want, "every body, before the script's first write");
    assert_eq!(s.take_lines(), all_entered, "the traced run");
}

/// An entry costs a run no descriptor it would not otherwise hold: under
/// a limit on open descriptors, the same kept script leaves the same
/// with an entry as without. The limit is the lowest at which the run
/// with no entry succeeds, found by trying, and the two above it: what
/// each run prints, how it ends, the files it wrote, its record and its
/// journal are the same in the two tins. A run that could not open its
/// entry, or one body of it, at such a limit runs that much on its
/// bytecode and says nothing.
#[cfg(unix)]
#[test]
fn a_run_at_its_descriptor_limit_is_the_same_with_an_entry_as_without() {
    if skipped() {
        return;
    }
    let run: &[&str] = &["run", "s.cig"];
    let plain = Sandbox::with(CALLS_EACH);
    plain.keep();
    let warm = Sandbox::warmed(CALLS_EACH, THREE);

    let lowest = (3..=64)
        .find(|limit| {
            let out = plain.cig_limited(*limit, run);
            out.status.code() == Some(0) && text(&out.stdout) == EACH_SAYS
        })
        .expect("a run with no entry succeeds under some limit of 64 or fewer");
    for limit in [lowest, lowest + 1, lowest + 2] {
        let want = plain.seen_limited(limit, run);
        assert_eq!(
            (want.0.code, want.0.stdout.as_str()),
            (Some(0), EACH_SAYS),
            "no entry, {limit} descriptors: {}",
            want.0.stderr
        );
        let got = warm.seen_limited(limit, run);
        assert_eq!(
            got, want,
            "the run with an entry under a limit of {limit} descriptors (the lowest a run with no entry succeeds under is {lowest})"
        );
    }

    // The entry is one a run loads: under a limit with room to spare
    // every body is entered, and the run is still the run with no entry.
    warm.take_lines();
    let want = plain.seen_limited(lowest + 16, run);
    assert!(want.0.record.is_some(), "with room, the run is recorded");
    let got = warm.seen_limited(lowest + 16, run);
    assert_eq!(got, want, "with room to spare");
    assert_eq!(
        warm.take_lines(),
        ["attached=3 loaded=yes entered=3 steps=0 refused=0 entries=0 unit=no closed=0"],
        "the entry was loaded"
    );
}

/// The script whose entry the helper below loads, as the helper reads it.
#[cfg(any(target_os = "linux", all(windows, target_arch = "x86_64")))]
const REFUSED_VAR: &str = "CIG_TEST_NATIVE_CACHE_REFUSED";

/// The system's answer the helper below holds every refusal to. On Linux
/// "File too large", the answer to a write past the limit; on Windows the
/// answer to executable memory under Arbitrary Code Guard.
#[cfg(target_os = "linux")]
const REFUSED_WITH: &str = "os error 27";
#[cfg(all(windows, target_arch = "x86_64"))]
const REFUSED_WITH: &str = "os error 1655";

/// The helper's own process may make no code from now on: Arbitrary Code
/// Guard, which a process can turn on for itself and never off.
#[cfg(all(windows, target_arch = "x86_64"))]
fn forbid_dynamic_code() {
    use windows_sys::Win32::System::Threading::{
        ProcessDynamicCodePolicy, SetProcessMitigationPolicy,
    };
    // The policy's flags: bit 0 is `ProhibitDynamicCode`.
    let flags: u32 = 1;
    // SAFETY: the policy's buffer is four bytes of flags, which live for
    // the call.
    let set = unsafe {
        SetProcessMitigationPolicy(
            ProcessDynamicCodePolicy,
            (&flags as *const u32).cast(),
            std::mem::size_of::<u32>(),
        )
    };
    assert_ne!(
        set,
        0,
        "the policy was not set: {}",
        std::io::Error::last_os_error()
    );
}

/// Not a test of its own: the test below runs it as a child in which the
/// system refuses the loader. On Linux the child's limit on a file's size
/// is zero, with the signal a write past that limit raises ignored: every
/// read succeeds and a memory file is made, and the write that fills it is
/// refused. On Windows the child forbids itself dynamic code, and the
/// loader's section is refused. It loads the entry of the script named,
/// which the parent installed under no limit, through the loader a run
/// uses and through a validating load, and holds every answer to a
/// refusal with the system's own reason.
#[cfg(any(target_os = "linux", all(windows, target_arch = "x86_64")))]
#[test]
#[ignore = "a helper the test beside it runs as a child, under a limit"]
fn helper_refused() {
    use cigscript::native::{Loaded, Source, Unused};
    let Some(script) = std::env::var_os(REFUSED_VAR) else {
        return;
    };
    #[cfg(windows)]
    forbid_dynamic_code();
    let source = fs::read_to_string(script).expect("the script");
    let (module, hash) = lowered(&source);
    let head = || {
        nativecache::find(&hash)
            .and_then(|found| found.head())
            .expect("the entry's head")
    };
    // Reading writes nothing: the entry is whole under the limit.
    let whole = head();
    let typed = whole.entries() > 0;
    assert_eq!(whole.unit().is_some(), typed);
    assert!((0..whole.bodies()).all(|index| whole.body(index).is_some()));

    let reader = bc::Reader::open(module.clone()).expect("the module reads");
    let arity = |i: u32| reader.head(i).ok().map(|h| usize::from(h.arity));
    let lazy = match Source::cached(whole).load(&hash, arity) {
        Ok(Loaded::Entry(lazy)) => lazy,
        Ok(Loaded::Section(..)) => panic!("an entry loaded as a program's section"),
        Err(e) => panic!("the entry's tables are taken: {e}"),
    };
    let too_large = REFUSED_WITH;
    let refused = |what: &str, loaded: Result<native::Code, Unused>| match loaded {
        Err(Unused::Refused(why)) => {
            assert!(why.contains(too_large), "{what}: refused with `{why}`")
        }
        Err(other) => panic!("{what}: the system's refusal came back as {other:?}"),
        Ok(_) => panic!("{what} loaded: the limit refused nothing"),
    };
    if typed {
        refused("the unit", lazy.unit());
    }
    let bodies = lazy.tables().bodies.len();
    assert!(typed || bodies > 0, "an entry with something to load");
    for (index, body) in lazy.tables().bodies.iter().enumerate() {
        refused(&format!("body {index}"), lazy.load(index, body.func));
    }

    // The run's own door, as `CIG_VALIDATE=1` and `cig cherry warm`'s
    // proof go through it: the refusal comes back a refusal.
    let program = cigscript::vm::open(module).expect("the module opens");
    program.offer_native(Source::cached(head()));
    match program.load_native() {
        Err(Unused::Refused(why)) => {
            assert!(why.contains(too_large), "a validating load: `{why}`")
        }
        other => panic!("a validating load under the limit: {other:?}"),
    }
}

/// A refusal by the system, for real, stays a refusal: with the write to
/// a memory file refused on Linux (a limit of zero on a file's size, which
/// stops nothing a load reads), and with dynamic code forbidden on Windows
/// (Arbitrary Code Guard, error 1655), the loader's answer for the entries' unit and
/// for every body is `Unused::Refused` with the system's reason, and so
/// is a validating load's, for an entry with typed entries and for one
/// of bodies alone. That is the answer `cig cherry warm` names `E2381`
/// and not `E2382`.
///
/// `warm` itself is not run under the limit: no limit lets it write its
/// entry and refuses the memory file, which is no larger; and a limit on
/// descriptors does not tell the memory file from the entry's own file,
/// each of which needs one.
///
/// macOS has no such test: nothing a process can set for itself there
/// refuses it anonymous memory and leaves the rest of a load alone. What
/// holds the sentence there is that the kind of a refusal is decided in
/// one place for every system (`native::refused`, with its own test) and
/// the loader's tests in `cig-native`.
#[cfg(any(target_os = "linux", all(windows, target_arch = "x86_64")))]
#[test]
fn the_systems_refusal_of_a_memory_file_is_a_refusal_and_not_damage() {
    if skipped() {
        return;
    }
    let entries = [
        (
            "typed entries and a body",
            Sandbox::typed(TYPED_CALL, SAME, 1, ONE),
        ),
        ("bodies alone", Sandbox::warmed(CALLS_EACH, THREE)),
    ];
    for (what, s) in entries {
        let this = std::env::current_exe().expect("this test binary");
        // Linux: under the limit, set by a shell before the helper starts.
        // Windows: the helper sets its own policy.
        #[cfg(target_os = "linux")]
        let mut helper = s.command(Path::new("sh"));
        #[cfg(target_os = "linux")]
        helper
            .args(["-c", "trap '' XFSZ; ulimit -f 0 && exec \"$@\"", "sh"])
            .arg(&this);
        #[cfg(windows)]
        let mut helper = s.command(&this);
        let helper = helper
            .args(["--ignored", "--exact", "helper_refused"])
            .env(REFUSED_VAR, s.path().join("s.cig"))
            .output()
            .expect("run the helper");
        let said = text(&helper.stdout);
        assert!(
            helper.status.success() && said.contains("1 passed"),
            "{what}: the helper under the limit:\n{said}\n{}",
            text(&helper.stderr)
        );
    }
}

/// A run that stops before its first instruction: the entry was found
/// and offered, and its code never asked for. The line says so.
#[test]
fn a_run_that_never_began_asks_for_no_code() {
    if skipped() {
        return;
    }
    let s = Sandbox::warmed(UNCALLED, &[0, 1, 2]);
    let out = s.cig_env(&["run", "s.cig"], &[("CIG_MAX_STEPS", "many")]);
    assert_eq!(out.status.code(), Some(3), "{}", text(&out.stderr));
    assert_eq!(
        s.take_lines(),
        ["attached=3 loaded=no entered=0 steps=0 refused=0 entries=0 unit=no closed=0"],
        "a run that never began"
    );
}

// ----- a script's typed entries -------------------------------------------

/// `same` returns its argument, and `one` has a loop: functions 1 and 2
/// of the module. The top level says `before` and then goes on as
/// `$calls` says.
macro_rules! typed_functions {
    ($calls:literal) => {
        concat!(
            "pull same(x) {\n  snuff x\n}\n",
            "pull one(n) {\n  roll t = 0\n  for i in 0..n {\n    t += i\n  }\n  snuff t\n}\n",
            "exhale \"before\"\n",
            $calls
        )
    };
}

/// Calls `same` with an int, and `one`.
const TYPED_CALL: &str = typed_functions!("exhale same(41)\nexhale one(10)\n");
/// Calls `same` with an int, and nothing else.
const TYPED_ONLY: &str = typed_functions!("exhale same(41)\n");
/// Calls neither.
const TYPED_NONE: &str = typed_functions!("exhale 42\n");
/// Calls `same` with a string: no typed entry is for one.
const TYPED_OTHER: &str = typed_functions!("exhale same(\"a\")\n");
/// `same`, among the functions of those scripts.
const SAME: &[u32] = &[1];
/// `one`.
const ONE: &[u32] = &[2];

/// A warmed script runs its typed entry. With an entry that is right
/// for its function (it adds 0) everything the run leaves is what the
/// run with no entry leaves; with one that adds 1 the run prints the
/// entry's answer, so the entry is what ran. The line says the entry's
/// one row and that its unit was loaded for a call, and the body of
/// the other function was entered as it is with no typed entry.
///
/// With `strace`: the unit is read (its own bytes, in one read), put in
/// a memory file and mapped after the script's first write and before
/// the answer, and the body after that, at its function's first frame.
#[test]
fn a_warmed_script_runs_its_typed_entry() {
    if skipped() {
        return;
    }
    let ran = ["attached=1 loaded=yes entered=1 steps=0 refused=0 entries=1 unit=yes closed=0"];
    let plain = Sandbox::with(TYPED_CALL);
    plain.keep();
    let want = plain.seen(&["run", "s.cig"], &[]);
    assert_eq!(want.code, Some(0), "{}", want.stderr);
    assert_eq!(want.stdout, "before\n41\n45\n");

    // An entry that answers as its function does.
    let right = Sandbox::typed(TYPED_CALL, SAME, 0, ONE);
    let got = right.seen(&["run", "s.cig"], &[]);
    assert_eq!(got, want, "the run with a typed entry");
    assert_eq!(right.take_lines(), ran, "the unit was loaded for a call");

    // An entry that answers one more: what the run prints is the entry's.
    let warm = Sandbox::typed(TYPED_CALL, SAME, 1, ONE);
    let out = warm.cig(&["run", "s.cig"]);
    assert_eq!(
        text(&out.stdout),
        "before\n42\n45\n",
        "{}",
        text(&out.stderr)
    );
    assert_eq!(warm.take_lines(), ran, "the entry ran");

    if !can_trace() {
        return;
    }
    let at = Layout::of(&warm);
    let mut want = at.head();
    want.push(said("before"));
    want.extend(at.unit_loaded());
    want.push(said("42"));
    want.extend(at.loaded(0));
    want.push(said("45"));
    assert_eq!(
        did(&traced_as(&warm, LAZY, &[])),
        want,
        "the unit at the first call that could use an entry, and not before"
    );
    assert_eq!(warm.take_lines(), ran, "the traced run");
}

/// A script whose entry holds typed entries and no body runs its typed
/// entry all the same, and holds no body: the line says nothing was
/// attached as a body, none entered, and the unit loaded.
#[test]
fn a_script_with_entries_and_no_body_runs_its_entry_and_holds_no_body() {
    if skipped() {
        return;
    }
    let s = Sandbox::typed(TYPED_ONLY, SAME, 1, &[]);
    let out = s.cig(&["run", "s.cig"]);
    assert_eq!(text(&out.stdout), "before\n42\n", "{}", text(&out.stderr));
    assert_eq!(
        s.take_lines(),
        ["attached=0 loaded=yes entered=0 steps=0 refused=0 entries=1 unit=yes closed=0"],
        "an entry with a unit and no body"
    );
}

/// Calls `same` with an int at every turn of a loop of the top level,
/// whose frame holds a captured variable, then `one`, then `same` from
/// inside `map`, and catches an error of its own.
const TYPED_LOOP: &str = typed_functions!(
    "roll total = 0\nstick grab = pack() => total\nfor i in 0..5 {\n  total += same(i)\n}\nexhale total, grab()\nexhale one(5)\nexhale [1, 2].map(pack(x) => same(x))\ntry {\n  cough \"no\"\n} ashtray e {\n  exhale e.message, e.line\n}\n"
);

/// A script whose entry holds typed entries and no body runs the rest
/// of its bytecode as the run with no entry does: a loop, a function
/// with no typed entry, a builtin's callback and a caught error. With
/// an entry that is right for its function everything the run leaves
/// is what the run with no entry leaves. With one that adds 1 the
/// loop's five calls each answer one more, and nothing else does: the
/// function called back from `map` runs its bytecode.
#[test]
fn a_script_with_entries_and_no_body_runs_its_other_bytecode_as_with_no_entry() {
    if skipped() {
        return;
    }
    let ran = ["attached=0 loaded=yes entered=0 steps=0 refused=0 entries=1 unit=yes closed=0"];
    let plain = Sandbox::with(TYPED_LOOP);
    plain.keep();
    let want = plain.seen(&["run", "s.cig"], &[]);
    assert_eq!(want.code, Some(0), "{}", want.stderr);
    assert_eq!(want.stdout, "before\n10 10\n10\n[1, 2]\nno 21\n");

    let right = Sandbox::typed(TYPED_LOOP, SAME, 0, &[]);
    let got = right.seen(&["run", "s.cig"], &[]);
    assert_eq!(got, want, "the run with a typed entry and no body");
    assert_eq!(right.take_lines(), ran, "the unit was loaded for a call");

    let warm = Sandbox::typed(TYPED_LOOP, SAME, 1, &[]);
    let out = warm.cig(&["run", "s.cig"]);
    assert_eq!(
        text(&out.stdout),
        "before\n15 15\n10\n[1, 2]\nno 21\n",
        "{}",
        text(&out.stderr)
    );
    assert_eq!(warm.take_lines(), ran, "the entry ran");
}

/// A run that calls no typed function reads no unit: the entry is read
/// twice, for its head, no memory file is made, and the line says
/// `unit=no`. The same holds for a run that calls the function with an
/// argument no typed entry is for: the bytecode answers.
///
/// Without `strace` the trace is not read: what the runs print and
/// their lines are held all the same.
#[test]
fn a_run_that_calls_no_typed_function_reads_no_unit() {
    if skipped() {
        return;
    }
    let cases = [
        (
            "no call",
            TYPED_NONE,
            "before\n42\n",
            "attached=0 loaded=no entered=0 steps=0 refused=0 entries=1 unit=no closed=0",
        ),
        (
            "a call with another type",
            TYPED_OTHER,
            "before\na\n",
            "attached=0 loaded=yes entered=0 steps=0 refused=0 entries=1 unit=no closed=0",
        ),
    ];
    let trace = can_trace();
    for (what, source, says, line) in cases {
        let s = Sandbox::typed(source, SAME, 1, &[]);
        let out = s.cig(&["run", "s.cig"]);
        assert_eq!(text(&out.stdout), says, "{what}: {}", text(&out.stderr));
        assert_eq!(s.take_lines(), [line], "{what}: the line");
        if !trace {
            continue;
        }
        let at = Layout::of(&s);
        let got = did(&traced_as(&s, LAZY, &[]));
        assert!(
            got.iter().all(|did| at.touches_no_code(did)),
            "{what}: the unit was read or made ready: {got:#?}"
        );
        let reads = got
            .iter()
            .filter(|did| matches!(did, Did::Read { .. }))
            .count();
        assert_eq!(reads, 2, "{what}: the head's two reads: {got:#?}");
        assert_eq!(s.take_lines(), [line], "{what}: the traced run");
    }
}

/// A recorded run, and a run with `CIG_NATIVE=0`, use no typed entry:
/// with an entry whose typed entry answers one more than its function,
/// each prints what the run with no entry prints and writes no line.
/// The run that neither records nor is told off prints the entry's
/// answer: the entry was there to use.
#[test]
fn a_recorded_run_and_cig_native_0_use_no_entry() {
    if skipped() {
        return;
    }
    let plain = Sandbox::with(TYPED_CALL);
    plain.keep();
    let warm = Sandbox::typed(TYPED_CALL, SAME, 1, ONE);
    let same = |what: &str, args: &[&str], vars: &[(&str, &str)]| {
        let want = plain.seen(args, vars);
        assert_eq!(want.code, Some(0), "{what}: {}", want.stderr);
        let got = warm.seen(args, vars);
        assert_eq!(got, want, "{what}: the run with an entry");
        assert_eq!(warm.lines(), NO_LINE, "{what} wrote a line");
    };
    same(
        "CIG_NATIVE=0",
        &["run", "s.cig"],
        &[(program::NATIVE_ENV, "0")],
    );
    same("cig __feedback", &["__feedback", "s.cig"], &[]);
    same(
        "CIG_INTERNAL_FEEDBACK=all",
        &["run", "s.cig"],
        &[("CIG_INTERNAL_FEEDBACK", "all")],
    );

    let out = warm.cig(&["run", "s.cig"]);
    assert_eq!(
        text(&out.stdout),
        "before\n42\n45\n",
        "{}",
        text(&out.stderr)
    );
    assert_eq!(
        warm.take_lines(),
        ["attached=1 loaded=yes entered=1 steps=0 refused=0 entries=1 unit=yes closed=0"]
    );
}

/// The unit's bytes changed in the tin: every function with a typed
/// entry runs its bytecode, the body beside it is entered, and what the
/// run leaves is what the run with no entry leaves. The line says the
/// unit was refused, and no body was.
#[test]
fn a_damaged_unit_is_its_functions_on_their_bytecode() {
    if skipped() {
        return;
    }
    let plain = Sandbox::with(TYPED_CALL);
    plain.keep();
    let want = plain.seen(&["run", "s.cig"], &[]);
    assert_eq!(want.code, Some(0), "{}", want.stderr);

    let warm = Sandbox::typed(TYPED_CALL, SAME, 1, ONE);
    let entry = warm.entries().pop().expect("the entry");
    let at = Layout::of(&warm);
    let mut bytes = fs::read(&entry).expect("read the entry");
    bytes[at.unit.expect("a unit").0 as usize] ^= 0x01;
    fs::write(&entry, &bytes).expect("write the entry");

    let got = warm.seen(&["run", "s.cig"], &[]);
    assert_eq!(got, want, "the run with a damaged unit");
    assert_eq!(
        warm.take_lines(),
        ["attached=1 loaded=yes entered=1 steps=0 refused=0 entries=1 unit=refused closed=0"]
    );
    assert_eq!(
        fs::read(&entry).expect("read the entry"),
        bytes,
        "the run left the entry as it found it"
    );
}

/// Three functions with a loop each, called once each, and then a loop
/// that needs more steps than the run is given.
const BUDGET: &str = "\
pull one(n) {
  roll t = 0
  for i in 0..n {
    t += i
  }
  snuff t
}
pull two(n) {
  roll t = 0
  for i in 0..n {
    t += i * 2
  }
  snuff t
}
pull three(n) {
  roll t = 0
  for i in 0..n {
    t += i * 3
  }
  snuff t
}
exhale one(10)
exhale two(10)
exhale three(10)
roll total = 0
for i in 0..100000 {
  total += two(i % 7)
}
exhale total
";

/// A run of an entry one of whose bodies does not pass, under a step
/// budget that runs out: what it prints, how it ends, the files it
/// wrote, its record and its journal are those of the same run with no
/// entry, and its line says one body was refused and two entered. The
/// function whose body was refused is the one the loop is calling when
/// the budget is spent.
#[test]
fn a_partly_refused_entry_under_a_step_budget_is_the_run_with_no_entry() {
    if skipped() {
        return;
    }
    let args: &[&str] = &["run", "--max-steps", "5000", "s.cig"];
    let plain = Sandbox::with(BUDGET);
    plain.keep();
    let want = plain.seen(args, &[]);
    assert_eq!(want.code, Some(1), "{}", want.stderr);
    assert_eq!(
        want.stdout, "45\n90\n135\n",
        "the budget ran out in the loop"
    );
    assert!(want.record.is_some(), "the run is recorded");

    let warm = Sandbox::warmed(BUDGET, THREE);
    let entry = warm.entries().pop().expect("the entry");
    let at = Layout::of(&warm);
    // The first byte of the second body's code.
    let mut bytes = fs::read(&entry).expect("read the entry");
    bytes[at.bodies[1].0 as usize] ^= 0x01;
    fs::write(&entry, &bytes).expect("write the entry");

    let got = warm.seen(args, &[]);
    assert_eq!(got, want, "the run with a body refused, under the budget");
    assert_eq!(
        warm.take_lines(),
        ["attached=3 loaded=yes entered=2 steps=0 refused=1 entries=0 unit=no closed=0"],
        "two bodies of three"
    );
}

// ----- a unit that does not load, as the script can see it ----------------

/// `same` returns its argument (function 1, the one with a typed entry);
/// `deep` recurses through it (function 2). The top level calls `same`
/// more often than the depth limit allows calls to nest, then goes deep.
macro_rules! many_calls_then_deep {
    ($depth:literal) => {
        concat!(
            "pull same(x) {\n  snuff x\n}\n",
            "pull deep(n) {\n  if n == 0 {\n    snuff same(0)\n  }\n  snuff deep(n - 1) + same(n)\n}\n",
            "exhale \"before\"\n",
            "roll total = 0\n",
            "for i in 0..12000 {\n  total += same(i)\n}\n",
            "exhale total\n",
            "try {\n  exhale deep(",
            $depth,
            ")\n} ashtray e {\n  exhale e.message, e.line\n}\n",
            "exhale same(7)\n",
            "exhale deep(",
            $depth,
            ")\n"
        )
    };
}

/// A unit that does not load is not seen by the script. A typed function
/// is called 12,000 times in a loop, three times what the depth limit
/// lets calls nest, and then recursed through: with the depth well
/// inside the limit, past it (caught, then not caught), and under a step
/// budget that runs out in the loop and one that runs out in the
/// recursion, everything the run leaves is what the run with no entry
/// leaves. A call that finds its unit refused is not counted before it
/// is given back to the bytecode: counted and given back, each such call
/// would leave the depth one deeper, and the loop would end at the limit.
#[test]
fn a_unit_that_does_not_load_is_not_seen_by_the_depth_or_a_budget() {
    if skipped() {
        return;
    }
    // Each case: the script, the arguments, how the run with no entry
    // ends and what it prints before it does.
    let whole = "before\n71994000\n4501500\n7\n4501500\n";
    let cases: [(&str, &str, &[&str], i32, &str); 5] = [
        (
            "inside the depth",
            many_calls_then_deep!("3000"),
            &["run", "s.cig"],
            0,
            whole,
        ),
        (
            "past the depth",
            many_calls_then_deep!("5000"),
            &["run", "s.cig"],
            1,
            "before\n71994000\ncall depth exceeded 4000; is there unbounded recursion? 8\n7\n",
        ),
        (
            "a budget spent in the loop",
            many_calls_then_deep!("3000"),
            &["run", "--max-steps", "5000", "s.cig"],
            1,
            "before\n",
        ),
        (
            "a budget spent in the first recursion",
            many_calls_then_deep!("3000"),
            &["run", "--max-steps", "40000", "s.cig"],
            1,
            "before\n71994000\n",
        ),
        (
            "a budget spent in the second recursion",
            many_calls_then_deep!("3000"),
            &["run", "--max-steps", "50000", "s.cig"],
            1,
            "before\n71994000\n4501500\n7\n",
        ),
    ];
    for (what, source, args, code, says) in cases {
        let plain = Sandbox::with(source);
        plain.keep();
        let want = plain.seen(args, &[]);
        assert_eq!(want.code, Some(code), "{what}, no entry: {}", want.stderr);
        assert_eq!(want.stdout, says, "{what}, no entry: {}", want.stderr);

        let warm = Sandbox::typed(source, SAME, 0, &[]);
        let entry = warm.entries().pop().expect("the entry");
        let at = Layout::of(&warm);
        let mut bytes = fs::read(&entry).expect("read the entry");
        bytes[at.unit.expect("a unit").0 as usize] ^= 0x01;
        fs::write(&entry, &bytes).expect("write the entry");

        let got = warm.seen(args, &[]);
        assert_eq!(got, want, "{what}: the run with a unit that does not load");
        assert_eq!(
            warm.take_lines(),
            ["attached=0 loaded=yes entered=0 steps=0 refused=0 entries=1 unit=refused closed=0"],
            "{what}: the unit was asked for and refused"
        );
    }
}

// ----- a typed entry that leaves -------------------------------------------

/// `rem` fails on every argument, with a remainder by zero in its own
/// line (function 1). The top level calls it, caught and then not.
const LEAVES: &str = "\
pull rem(x) {
  snuff x % 0
}
exhale \"before\"
try {
  exhale rem(41)
} ashtray e {
  exhale e.message, e.line
}
exhale rem(7)
exhale \"after\"
";

/// A typed entry of the cache that leaves at a site raises what the
/// tree-walker raises there. The entry for `rem` leaves as soon as it is
/// called, at a site of the remainder of two ints that lies where the
/// function's own remainder by zero does. Everything the run leaves is
/// what the run with no entry leaves: the error a `try` catches, with
/// its line, and the one that ends the run, at its line and column. The
/// line says the unit was loaded for a call: the entry is what ran.
#[test]
fn a_typed_entry_that_leaves_at_a_site_is_the_functions_own_error() {
    if skipped() {
        return;
    }
    let plain = Sandbox::with(LEAVES);
    plain.keep();
    let want = plain.seen(&["run", "s.cig"], &[]);
    assert_eq!(want.code, Some(1), "{}", want.stderr);
    assert!(want.stdout.starts_with("before\n"), "{}", want.stdout);
    assert!(
        want.stdout.trim_end().ends_with(" 2") && !want.stdout.contains("after"),
        "the caught error is of line 2, and the run ends at the next: {}",
        want.stdout
    );
    assert!(
        want.stderr.contains("s.cig:2:"),
        "the error is at the function's line, not the call's: {}",
        want.stderr
    );

    let warm = Sandbox::leaving(LEAVES, &[1], "x % 0");
    let got = warm.seen(&["run", "s.cig"], &[]);
    assert_eq!(got, want, "the run with an entry that leaves at its site");
    assert_eq!(
        warm.take_lines(),
        ["attached=0 loaded=yes entered=0 steps=0 refused=0 entries=1 unit=yes closed=0"],
        "the entry ran, and left"
    );
}

// ----- CIG_VALIDATE=1 with a unit ------------------------------------------

/// `CIG_VALIDATE=1` loads the entries' unit and every body where the
/// entry is found, before the script does anything: with a typed entry
/// and a body, and a script that calls neither function, the unit and
/// the body are each read, put in a memory file and mapped before the
/// script's first write, the unit first, and nothing after it. The line
/// says the unit was loaded and the body held.
///
/// A unit that does not pass under it is the entry not used at all: the
/// run is on its bytecode, with nothing said, and leaves what the run
/// with no entry leaves.
///
/// Without `strace` the trace is not read: what the runs print and their
/// lines are held all the same.
#[test]
fn cig_validate_loads_the_unit_and_every_body_at_the_attach() {
    if skipped() {
        return;
    }
    let validate = [(program::VALIDATE_ENV, "1")];
    let all = ["attached=1 loaded=yes entered=1 steps=0 refused=0 entries=1 unit=yes closed=0"];
    let s = Sandbox::typed(TYPED_NONE, SAME, 1, ONE);
    let out = s.cig_env(&["run", "s.cig"], &validate);
    assert_eq!(text(&out.stdout), "before\n42\n", "{}", text(&out.stderr));
    assert_eq!(s.take_lines(), all, "the unit and the body are held");
    // Without the variable the same run asks for neither.
    let out = s.cig(&["run", "s.cig"]);
    assert_eq!(text(&out.stdout), "before\n42\n", "{}", text(&out.stderr));
    assert_eq!(
        s.take_lines(),
        ["attached=1 loaded=yes entered=0 steps=0 refused=0 entries=1 unit=no closed=0"],
        "a run that calls neither function"
    );

    // A script that calls both runs its typed entry after a validating
    // load as it does without one.
    let calls = Sandbox::typed(TYPED_CALL, SAME, 1, ONE);
    let out = calls.cig_env(&["run", "s.cig"], &validate);
    assert_eq!(
        text(&out.stdout),
        "before\n42\n45\n",
        "{}",
        text(&out.stderr)
    );
    assert_eq!(calls.take_lines(), all);

    // The unit damaged: the run with the variable is the run with no
    // entry and the variable.
    let plain = Sandbox::with(TYPED_CALL);
    plain.keep();
    let want = plain.seen(&["run", "s.cig"], &validate);
    assert_eq!(want.code, Some(0), "{}", want.stderr);
    assert_eq!(want.stdout, "before\n41\n45\n");
    let damaged = Sandbox::typed(TYPED_CALL, SAME, 1, ONE);
    let entry = damaged.entries().pop().expect("the entry");
    let at = Layout::of(&damaged);
    let mut bytes = fs::read(&entry).expect("read the entry");
    bytes[at.unit.expect("a unit").0 as usize] ^= 0x01;
    fs::write(&entry, &bytes).expect("write the entry");
    let got = damaged.seen(&["run", "s.cig"], &validate);
    assert_eq!(got, want, "a damaged unit under CIG_VALIDATE=1");
    assert_eq!(
        damaged.take_lines(),
        ["attached=1 loaded=no entered=0 steps=0 refused=0 entries=1 unit=no closed=0"],
        "the entry was found and is not used: no body of it either"
    );

    if !can_trace() {
        return;
    }
    let at = Layout::of(&s);
    let got = did(&traced_as(&s, LAZY, &validate));
    let first = got
        .iter()
        .position(|did| matches!(did, Did::Said(_)))
        .expect("the script said something");
    let (attach, run) = got.split_at(first);
    assert_eq!(
        run,
        [said("before"), said("42")],
        "nothing is loaded once the script runs"
    );
    let mut want = at.head();
    want.extend(at.unit_loaded());
    want.extend(at.loaded(0));
    assert_eq!(
        attach, want,
        "the unit and then the body, before the script's first write"
    );
    assert_eq!(s.take_lines(), all, "the traced run");
}

// ----- the profile an entry was built from, and the format before -------

/// The hash of the profile an entry is installed as built from, in hex:
/// what [`helper_install_from`] reads.
const PROFILE_VAR: &str = "CIG_TEST_NATIVE_CACHE_PROFILE";

/// Not a test of its own: [`Sandbox::install_from`] runs it as a child,
/// in its scratch home. It installs what [`helper_install`] installs for
/// a script with no typed entry, a stopping body for each function
/// named, as code compiled from the profile whose hash the caller names.
#[test]
#[ignore = "a helper the tests beside it run as a child, in their scratch home"]
fn helper_install_from() {
    let (Some(script), Ok(funcs), Ok(profile)) = (
        std::env::var_os(SCRIPT_VAR),
        std::env::var(FUNCS_VAR),
        std::env::var(PROFILE_VAR),
    ) else {
        return;
    };
    let funcs: Vec<u32> = funcs
        .split(',')
        .filter(|f| !f.trim().is_empty())
        .map(|f| f.trim().parse().expect("a function's index"))
        .collect();
    let profile: [u8; 32] = (0..32)
        .map(|i| u8::from_str_radix(&profile[2 * i..2 * i + 2], 16).expect("hex"))
        .collect::<Vec<u8>>()
        .try_into()
        .expect("32 bytes");
    let source = fs::read_to_string(script).expect("the script");
    let (_, hash) = lowered(&source);
    let arch = Arch::host().expect("a machine native code is made for");
    let section = native::fixture::stopping_section(arch, hash, &funcs)
        .expect("a target with a loader")
        .to_bytes()
        .expect("a section");
    let tables = Tables::parse(&section).expect("its tables");
    let made_by = native::cache::Versions {
        generator: "a-test".to_string(),
        ..nativecache::this_cig()
    };
    // The compiler the entry names is the one this tin trusts: this
    // test binary, which lies where the record says, as it was.
    let compiler = std::env::current_exe().expect("this test binary");
    let mark = nativecache::Mark::of(&compiler).expect("its mark");
    nativecache::trust(&[0x4D; 32], mark, &compiler).expect("trusts");
    nativecache::install_from(&hash, &section, &tables, &made_by, &profile, &[0x4D; 32])
        .expect("installs");
}

impl Sandbox {
    /// Install an entry for the module of `s.cig`, with a stopping body
    /// for each function of `funcs`, as built from the profile whose
    /// hash is `profile`: the helper, as a child.
    fn install_from(&self, funcs: &[u32], profile: &[u8; 32]) {
        let funcs: Vec<String> = funcs.iter().map(u32::to_string).collect();
        let hex: String = profile.iter().map(|b| format!("{b:02x}")).collect();
        let helper = self
            .command(&std::env::current_exe().expect("this test binary"))
            .args(["--ignored", "--exact", "helper_install_from"])
            .env(SCRIPT_VAR, self.path().join("s.cig"))
            .env(FUNCS_VAR, funcs.join(","))
            .env(PROFILE_VAR, hex)
            .output()
            .expect("run the helper");
        let said = text(&helper.stdout);
        assert!(
            helper.status.success() && said.contains("1 passed"),
            "the helper did not install:\n{said}\n{}",
            text(&helper.stderr)
        );
        assert_eq!(self.entries().len(), 1, "one entry in the native cache");
    }

    /// The native key of this sandbox: the first 32 bytes of a file of
    /// the keys directory, made by the first install. What follows them
    /// there is the compiler the sandbox trusts.
    fn native_key(&self) -> [u8; 32] {
        fs::read(self.path().join("keys").join(nativecache::KEY_FILE))
            .expect("the native key")
            .first_chunk::<32>()
            .copied()
            .expect("32 bytes")
    }
}

/// An entry's header says which profile its code was compiled from, and
/// what is read of it is written back the same: the header from the
/// file's first bytes alone, and the entry whole. A run loads such an
/// entry as it loads one built from no profile and gives what the run
/// with no entry gives; the field is under the header's MAC, so an entry
/// whose field was changed is a miss.
#[test]
fn an_entry_built_from_a_profile_says_which_and_a_run_loads_it() {
    if skipped() {
        return;
    }
    use native::cache::{Entry, Header, HEADER_LEN, HEAD_LEN, NO_PROFILE, PROFILE_LEN};
    let funcs = [0, 1, 2, 3, 4];
    let plain = Sandbox::with(CALLS);
    plain.keep();
    let want = plain.seen(&["run", "s.cig"], &[]);
    assert_eq!(want.code, Some(0), "{}", want.stderr);

    let profile = *blake3::hash(b"the bytes of a profile").as_bytes();
    let warm = Sandbox::with(CALLS);
    warm.keep();
    warm.install_from(&funcs, &profile);
    let entry = warm.entries().pop().expect("the entry");
    let file = fs::read(&entry).expect("read the entry");

    // The header round-trips, alone and in its entry, and the field is
    // the 32 bytes before the maker's, which end the header before its
    // MAC.
    let (header, mac) = Header::parse(&file).expect("a header");
    assert_eq!(header.profile, profile);
    let field =
        HEAD_LEN - native::cache::MAKER_LEN - PROFILE_LEN..HEAD_LEN - native::cache::MAKER_LEN;
    assert_eq!(file[field.clone()], profile);
    assert_eq!(header.to_bytes().expect("writes")[..], file[..HEAD_LEN]);
    assert_eq!(mac[..], file[HEAD_LEN..HEADER_LEN]);
    let (whole, _) = Entry::parse(&file).expect("an entry");
    assert_eq!((&whole.header, whole.mac), (&header, mac));
    assert_eq!(whole.to_bytes().expect("writes"), file);

    // An entry built from none says so, and says everything else the
    // same. (Another sandbox has another key, so its MACs are its own.)
    let none = Sandbox::warmed(CALLS, &funcs);
    let none_file = fs::read(none.entries().pop().expect("the entry")).expect("read the entry");
    let (none_header, _) = Header::parse(&none_file).expect("a header");
    assert_eq!(none_header.profile, NO_PROFILE);
    assert_eq!(
        Header {
            profile,
            ..none_header
        },
        header,
        "the profile is all that differs"
    );
    assert_eq!(none_file.len(), file.len());

    // The run: what the run with no entry gives, with every body loaded
    // and entered, as for the entry built from none.
    for (what, sandbox) in [("from a profile", &warm), ("from none", &none)] {
        let got = sandbox.seen(&["run", "s.cig"], &[]);
        assert_eq!(got, want, "{what}: the run");
        let lines = sandbox.take_lines();
        assert_eq!(lines.len(), 1, "{what}: {lines:?}");
        assert_eq!(
            fields(&lines[0]),
            (5, true, 5, 0, 0),
            "{what}: {}",
            lines[0]
        );
    }

    // The field is under the header's MAC: one bit of it changed, or all
    // of it cleared, and the entry is a miss.
    let mut flipped = file.clone();
    flipped[field.end - 1] ^= 0x01;
    let mut cleared = file.clone();
    cleared[field].copy_from_slice(&NO_PROFILE);
    for (what, bytes) in [
        ("a bit of the field", flipped),
        ("the field cleared", cleared),
    ] {
        fs::write(&entry, &bytes).expect("write the entry");
        let got = warm.seen(&["run", "s.cig"], &[]);
        assert_eq!(got, want, "{what}: the run");
        assert_eq!(warm.take_lines(), [MISS], "{what}: the line");
    }
}

/// An entry as format 2 laid it out, made of the entry in `file` (this
/// format's) and signed under `key` as format 2 was signed: the same
/// fields to byte 240, the number 2, no `maker`, the header's MAC at
/// byte 240 over those 240 bytes, the rows and the tables part, and the
/// rows and the section as they are.
fn in_format_two(file: &[u8], key: &[u8; 32]) -> Vec<u8> {
    use native::cache::{Entry, HEADER_LEN, ROW_LEN};
    let (entry, tables) = Entry::parse(file).expect("an entry");
    let rows_end = HEADER_LEN + entry.rows.len() * ROW_LEN;
    let mut old = file[..240].to_vec();
    old[8..12].copy_from_slice(&2u32.to_le_bytes());
    let mut mac = blake3::Hasher::new_keyed(key);
    mac.update(&old);
    mac.update(&file[HEADER_LEN..rows_end]);
    mac.update(native::cache::tables_part(&entry.section, &tables));
    old.extend_from_slice(mac.finalize().as_bytes());
    assert_eq!(old.len(), 272, "format 2's header");
    old.extend_from_slice(&file[HEADER_LEN..]);
    old
}

/// An entry of the format before, whole and signed with this machine's
/// own key, is not used: it is refused by its format number before
/// anything else of it is read, the run is the run with no entry (it
/// writes no line, as for an entry of another cig), and the entry is
/// left as it was. `cig tin gc` removes it while its module is kept, and
/// an install puts an entry of this format in its place, which the next
/// run loads.
#[test]
fn an_entry_of_the_format_before_is_not_used_and_is_replaced() {
    if skipped() {
        return;
    }
    use native::cache::{CacheError, Entry, Header, FORMAT};
    let plain = Sandbox::with(LOOP);
    plain.keep();
    let want = plain.seen(&["run", "s.cig"], &[]);
    assert_eq!(want.code, Some(0), "{}", want.stderr);

    let s = Sandbox::warmed(LOOP, &[0]);
    let entry = s.entries().pop().expect("the entry");
    let new = fs::read(&entry).expect("read the entry");
    assert_eq!(new[8..12], FORMAT.to_le_bytes());
    // This format's entry, signed the same way over its own header, is
    // what the cache wrote: so the old one below is signed as the cache
    // signed format 2, and is refused for its format alone.
    let key = s.native_key();
    let (parsed, tables) = Entry::parse(&new).expect("an entry");
    let rows_end = native::cache::HEADER_LEN + parsed.rows.len() * native::cache::ROW_LEN;
    let mut mac = blake3::Hasher::new_keyed(&key);
    mac.update(&new[..native::cache::HEAD_LEN]);
    mac.update(&new[native::cache::HEADER_LEN..rows_end]);
    mac.update(native::cache::tables_part(&parsed.section, &tables));
    assert_eq!(mac.finalize().as_bytes(), &parsed.mac, "the header's MAC");

    let old = in_format_two(&new, &key);
    assert_eq!(old.len() + 32, new.len());
    assert_eq!(
        Header::parse(&old).map(|_| ()),
        Err(CacheError::BadFormat(2)),
        "what a reader says of it"
    );
    assert_eq!(
        Entry::parse(&old).map(|_| ()),
        Err(CacheError::BadFormat(2))
    );
    fs::write(&entry, &old).expect("write the entry");
    let _ = s.take_lines();

    // The run goes on cold, and says nothing of an entry.
    let got = s.seen(&["run", "s.cig"], &[]);
    assert_eq!(got, want, "the run");
    assert_eq!(s.lines(), NO_LINE, "an entry of format 2 was found");
    assert_eq!(
        fs::read(&entry).expect("read the entry"),
        old,
        "the run changed it"
    );
    // Under `CIG_VALIDATE=1` too, which takes an entry whole or not at
    // all.
    let got = s.cig_env(&["run", "s.cig"], &[(program::VALIDATE_ENV, "1")]);
    assert_eq!(text(&got.stdout), "39800\n", "{}", text(&got.stderr));
    assert_eq!(s.lines(), NO_LINE);

    // The sweep takes it, though its module is kept and it is new.
    let out = s.cig(&["tin", "gc"]);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(!entry.exists(), "the sweep left an entry of format 1");
    assert_eq!(
        files_under(&s.path().join("home/tin/modules")).len(),
        1,
        "its module is kept"
    );

    // An install over one replaces it, and the next run loads the entry.
    fs::create_dir_all(entry.parent().expect("its folder")).expect("the folder");
    fs::write(&entry, &old).expect("write the entry");
    s.install(&[0]);
    let now = fs::read(&entry).expect("read the entry");
    assert_eq!(now[8..12], FORMAT.to_le_bytes(), "replaced");
    let got = s.seen(&["run", "s.cig"], &[]);
    assert_eq!(got, want, "the run after the install");
    let lines = s.lines();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(fields(&lines[0]), (1, true, 1, 0, 0), "{}", lines[0]);
}
