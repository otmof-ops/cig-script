// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! `cig cherry warm`, as a user meets it: what it prints, what it exits
//! with, and what it leaves in the tin.
//!
//! Every test starts a child `cig` in a scratch home with `CIG_SEAL_KEY=file`
//! and a `PATH` that holds no `cig-cherry`. The compiler is a stand-in: a
//! shell script at `$CIGSCRIPT_HOME/bin/cig-cherry`, the second place `cig`
//! looks, which answers `--versions` with this build's own constants and,
//! for `bodies`, swallows the module and prints a file the test wrote. So
//! no test needs the real compiler, and none of them changes this
//! process's environment.
//!
//! The section a stand-in gives back for a script that warms is
//! `cig_native::fixture::stopping_section`: bodies that each stop where
//! they are entered, which is a correct body for any function, for the
//! hash of the module the test lowered itself as `cig run` lowers it.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct Sandbox {
    dir: tempfile::TempDir,
}

impl Sandbox {
    fn new() -> Sandbox {
        let dir = tempfile::tempdir().expect("tempdir");
        fs::create_dir_all(dir.path().join("path")).expect("an empty PATH folder");
        Sandbox { dir }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    /// The scratch `CIGSCRIPT_HOME`.
    fn home(&self) -> PathBuf {
        self.path().join("home")
    }

    fn write(&self, name: &str, text: &str) -> PathBuf {
        let path = self.path().join(name);
        fs::write(&path, text).expect("writes");
        path
    }

    /// `cig` in the scratch home, in the sandbox's folder, with a `PATH`
    /// that holds nothing, and `env` on top.
    fn cig_with(&self, args: &[&str], env: &[(&str, &str)]) -> Output {
        let mut c = Command::new(env!("CARGO_BIN_EXE_cig"));
        c.args(args)
            .current_dir(self.path())
            .env("HOME", self.path())
            .env("CIGSCRIPT_HOME", self.home())
            .env("XDG_CONFIG_HOME", self.path().join("xdg/config"))
            .env("XDG_DATA_HOME", self.path().join("xdg/data"))
            .env("XDG_CACHE_HOME", self.path().join("xdg/cache"))
            .env("XDG_STATE_HOME", self.path().join("xdg/state"))
            .env("PATH", self.path().join("path"))
            .env("NO_COLOR", "1")
            .env("CIG_SEAL_KEY", "file")
            .env("CIG_AUTO_LOWER", "off")
            .env("CIG_INTERNAL_NO_NS_PROBE", "1")
            .env("CIG_INTERNAL_TRACKER_DIR", self.path().join("tracker"))
            .env("CIG_UPDATE_MANIFEST", self.path().join("no-releases.json"))
            .env_remove("CI")
            .env_remove("CIG_ENGINE")
            .env_remove("CIG_NATIVE")
            .env_remove("CIG_KEYS_DIR")
            .env_remove("CIG_VALIDATE")
            .env_remove("CIG_INTERNAL_CHERRY_LIMIT_MS")
            .env_remove("CIG_INTERNAL_NATIVE_STATS");
        for (name, value) in env {
            c.env(name, value);
        }
        c.output().expect("run cig")
    }

    fn cig(&self, args: &[&str]) -> Output {
        self.cig_with(args, &[])
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).to_string()
}

#[test]
fn the_command_tree_holds_cherry() {
    let sb = Sandbox::new();
    let top = sb.cig(&["--help"]);
    assert!(top.status.success());
    assert!(
        text(&top.stdout)
            .lines()
            .any(|l| l.trim_start().starts_with("cherry ")
                && l.contains("a script's planned loops as native code")),
        "`cig --help` lists cherry:\n{}",
        text(&top.stdout)
    );
    let cherry = sb.cig(&["cherry", "--help"]);
    assert!(cherry.status.success(), "{}", text(&cherry.stderr));
    assert!(
        text(&cherry.stdout)
            .lines()
            .any(|l| l.trim_start().starts_with("warm ")
                && l.contains("Compile a script's planned loops to native code once")),
        "`cig cherry --help` lists warm:\n{}",
        text(&cherry.stdout)
    );
    let warm = sb.cig(&["cherry", "warm", "--help"]);
    assert!(warm.status.success(), "{}", text(&warm.stderr));
    let help = text(&warm.stdout);
    for word in ["<FILE>", "--verbose", "The script to warm"] {
        assert!(help.contains(word), "{word} is not in:\n{help}");
    }
    // With no command, and with no script: a usage error, as everywhere.
    for args in [&["cherry"][..], &["cherry", "warm"][..]] {
        let out = sb.cig(args);
        assert_eq!(out.status.code(), Some(3), "{args:?}");
        assert_eq!(text(&out.stdout), "", "{args:?}");
    }
}

#[test]
fn the_three_codes_explain_themselves() {
    let sb = Sandbox::new();
    for (code, title) in [
        ("E2381", "the system does not let cig run generated code"),
        ("E2382", "the compiler failed on this script"),
        ("E2384", "the compiler was built for another cig"),
    ] {
        let page = sb.cig(&["explain", code]);
        assert!(page.status.success(), "{code}: {}", text(&page.stderr));
        let page = text(&page.stdout);
        assert!(
            page.starts_with(&format!("{code} {title}  (runtime, cherry family, ")),
            "{code}:\n{page}"
        );
        assert!(page.contains("what to type next: "), "{code}:\n{page}");
        assert!(page.contains("cig cherry warm"), "{code}:\n{page}");
        let node = sb.cig(&["--json", "explain", code]);
        let node: serde_json::Value =
            serde_json::from_str(&text(&node.stdout)).expect("the page as JSON");
        assert_eq!(node["family"], "cherry", "{code}");
        assert_eq!(node["arises"], serde_json::json!(["compile"]), "{code}");
    }
    // The two of the range that nothing raises have no page.
    for code in ["E2380", "E2383"] {
        let page = sb.cig(&["explain", code]);
        assert_eq!(page.status.code(), Some(3), "{code}");
    }
}

/// Where this cig has no loader, no run would load an entry, so none is
/// made: the command says so and does nothing.
#[cfg(not(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
)))]
#[test]
fn warm_says_cherry_is_not_on_this_system() {
    let sb = Sandbox::new();
    sb.write("s.cig", "exhale 1\n");
    let out = sb.cig(&["cherry", "warm", "s.cig"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let line = text(&out.stdout);
    assert!(
        line.starts_with("nothing to warm in s.cig: cherry is not on this system"),
        "{line}"
    );
    assert!(!sb.home().join("tin").join("native").exists());
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod with_a_stand_in {
    use super::*;
    use cigscript::cig_native::{self, Arch, Body, Rule, Section};
    use std::os::unix::fs::PermissionsExt;

    /// The top level, and `sum` with a loop in it.
    const SCRIPT: &str =
        "pull sum(n) {\n  roll t = 0\n  for i in 0..n {\n    t += i\n  }\n  snuff t\n}\nexhale sum(10)\n";

    /// A script that says something and burns a file, besides.
    const BURNING: &str = "exhale \"RAN\"\nburn {\n  fs.write_text(\"made.txt\", \"x\")\n}\npull sum(n) {\n  roll t = 0\n  for i in 0..n {\n    t += i\n  }\n  snuff t\n}\nexhale sum(10)\n";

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

    /// The section a compiler would give for `source`: a body that stops
    /// at once for each of its functions.
    fn stopping(source: &str) -> Vec<u8> {
        stopping_section(source).to_bytes().expect("a section")
    }

    /// [`stopping`], before it is written out.
    fn stopping_section(source: &str) -> Section {
        let (bytes, hash) = module_of(source);
        let functions = cigscript::cig_bytecode::Reader::open(bytes)
            .expect("reads")
            .len() as u32;
        let funcs: Vec<u32> = (0..functions).collect();
        cig_native::fixture::stopping_section(host(), hash, &funcs).expect("a loader here")
    }

    /// Where the stand-in is: the path a message names.
    fn exe(sb: &Sandbox) -> String {
        sb.home()
            .join("bin")
            .join("cig-cherry")
            .display()
            .to_string()
    }

    /// A section of two bodies over bytes that are never run, for `module`:
    /// what `warm` refuses is refused before any of it is loaded.
    fn unrun(module: [u8; 32]) -> Vec<u8> {
        Section {
            arch: host(),
            module,
            code: vec![0u8; 16],
            entries: Vec::new(),
            sites: Vec::new(),
            bodies: vec![
                Body {
                    func: 0,
                    offset: 0,
                    resumes: vec![0],
                },
                Body {
                    func: 1,
                    offset: 8,
                    resumes: vec![0],
                },
            ],
            rule: Rule::Loops,
        }
        .to_bytes()
        .expect("a section")
    }

    /// What `cig-cherry --versions` prints for a compiler built against
    /// this cig, with `lowering` as given.
    fn versions(lowering: u32) -> String {
        format!(
            "cig-cherry 0.0.0\ncigscript {}\nlowering {lowering}\nlevel {}\nbytecode {}\nsection {}\ninterface {}\ngenerator stand-in-1\narch x86-64 aarch64",
            cigscript::VERSION,
            cigscript::lower::DEFAULT_LEVEL,
            cigscript::cig_bytecode::FORMAT_VERSION,
            cig_native::VERSION,
            cig_native::INTERFACE,
        )
    }

    fn ours() -> String {
        versions(cigscript::lower::VERSION)
    }

    /// The log a stand-in keeps: a line for each time it was started,
    /// with its arguments.
    fn started(sb: &Sandbox) -> Vec<String> {
        fs::read_to_string(sb.path().join("started"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    /// Put a stand-in compiler where `cig` looks second: it logs each
    /// start, runs `versions` (shell) for `--versions` and `bodies`
    /// (shell) for `bodies`.
    fn stand_in(sb: &Sandbox, versions: &str, bodies: &str) {
        let bin = sb.home().join("bin");
        fs::create_dir_all(&bin).expect("the home's bin folder");
        let exe = bin.join("cig-cherry");
        let script = format!(
            "#!/bin/sh\necho \"$*\" >> '{log}'\ncase \"$1\" in\n--versions)\n{versions}\n;;\nbodies)\n{bodies}\n;;\n*) exit 2 ;;\nesac\n",
            log = sb.path().join("started").display(),
        );
        // Written beside and renamed in, so the file `cig` starts is never
        // one this process still holds open for writing.
        let tmp = bin.join("cig-cherry.new");
        fs::write(&tmp, script).expect("writes");
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755)).expect("chmod");
        fs::rename(&tmp, &exe).expect("renames");
    }

    /// The shell that prints `text`.
    fn print(text: &str) -> String {
        format!("cat <<'VERSIONS'\n{text}\nVERSIONS")
    }

    /// The shell of a compiler that swallows the module, prints `section`
    /// (a file the test wrote) and reports on standard error.
    fn answer(sb: &Sandbox, section: &[u8]) -> String {
        let file = sb.path().join("section.bin");
        fs::write(&file, section).expect("writes");
        format!(
            "cat > /dev/null\ncat '{}'\necho 'fn1 sum: 1 loop' >&2\necho 'total: 1 function' >&2",
            file.display()
        )
    }

    /// The entries in the tin's native cache.
    fn entries(sb: &Sandbox) -> Vec<PathBuf> {
        fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
            for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
                let path = entry.path();
                match path.is_dir() {
                    true => walk(&path, out),
                    false => out.push(path),
                }
            }
        }
        let mut out = Vec::new();
        walk(&sb.home().join("tin").join("native"), &mut out);
        out
    }

    /// The run folders in the scratch home.
    fn runs(sb: &Sandbox) -> Vec<PathBuf> {
        fs::read_dir(sb.home().join("runs"))
            .map(|d| d.filter_map(|e| e.ok().map(|e| e.path())).collect())
            .unwrap_or_default()
    }

    /// A failure of `warm` with a code of the family: exit status 1, the
    /// code and `phrase` on standard error, nothing on standard output,
    /// and nothing in the tin's native cache.
    fn assert_failed(sb: &Sandbox, out: &Output, code: &str, phrase: &str, what: &str) {
        let err = text(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{what}: {err}");
        // Nothing another program wrote reaches the terminal raw, and no
        // message runs to the length of what it quotes.
        assert!(
            !err.chars().any(|c| c.is_control() && c != '\n'),
            "{what}: a control character in:\n{err:?}"
        );
        assert!(err.len() < 2000, "{what}: {} bytes of message", err.len());
        assert!(
            err.contains(&format!("error[{code} runtime]: ")),
            "{what}: {err}"
        );
        assert!(err.contains(phrase), "{what}: `{phrase}` is not in:\n{err}");
        assert!(
            err.contains(&format!("  = explain: cig explain {code}")),
            "{what}: {err}"
        );
        assert_eq!(text(&out.stdout), "", "{what}");
        assert_eq!(entries(sb), Vec::<PathBuf>::new(), "{what}");
    }

    #[test]
    fn warm_installs_what_the_compiler_gives_and_the_next_run_is_on_the_vm_with_it() {
        let sb = Sandbox::new();
        sb.write("s.cig", SCRIPT);
        let section = stopping(SCRIPT);
        let code_len = cig_native::Tables::parse(&section)
            .expect("parses")
            .code_len;
        stand_in(&sb, &print(&ours()), &answer(&sb, &section));
        let out = sb.cig(&["cherry", "warm", "s.cig"]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert_eq!(
            text(&out.stdout),
            format!("warmed s.cig: 2 functions, {code_len} bytes of native code\n")
        );
        assert_eq!(text(&out.stderr), "", "the report is for --verbose");
        // The compiler was asked what it was built for, then for the
        // bodies, by the command line the two repositories share.
        assert_eq!(
            started(&sb),
            [
                "--versions".to_string(),
                format!("bodies --arch {} --report", machine())
            ]
        );
        assert_eq!(entries(&sb).len(), 1, "one entry a module");
        // Nothing of the script ran to get there.
        assert_eq!(runs(&sb), Vec::<PathBuf>::new());
        // The next run on the default engine: on the VM, from the module
        // `warm` kept, saying what the tree-walker says, with the entry
        // loaded.
        let stats = sb.path().join("native-stats");
        let run = sb.cig_with(
            &["run", "s.cig"],
            &[("CIG_INTERNAL_NATIVE_STATS", stats.to_str().expect("utf-8"))],
        );
        let tree = sb.cig(&["run", "--engine", "tree", "s.cig"]);
        assert_eq!(run.status.code(), Some(0), "{}", text(&run.stderr));
        assert_eq!(text(&run.stdout), "45\n");
        assert_eq!(text(&run.stdout), text(&tree.stdout));
        assert_eq!(text(&run.stderr), text(&tree.stderr));
        let engines: Vec<serde_json::Value> = {
            let mut records: Vec<serde_json::Value> = runs(&sb)
                .iter()
                .filter_map(|r| fs::read_to_string(r.join("run.json")).ok())
                .filter_map(|t| serde_json::from_str(&t).ok())
                .collect();
            records.sort_by_key(|r: &serde_json::Value| {
                r["started"].as_str().unwrap_or_default().to_string()
            });
            records.into_iter().map(|r| r["engine"].clone()).collect()
        };
        assert_eq!(
            engines,
            [
                serde_json::json!({"engine": "vm", "module": "cached"}),
                serde_json::json!({"engine": "tree"}),
            ],
            "the first run after `warm` starts on the VM from the kept module"
        );
        // What the run says of the entry, where this tree's `cig run`
        // attaches one: the line is there only when a run looked the entry
        // up and found it, and then it has to say the entry was loaded.
        if let Ok(line) = fs::read_to_string(&stats) {
            assert!(
                line.starts_with("attached=2 loaded=yes "),
                "the run did not load the entry: {line}"
            );
        }
        // With --verbose, what the compiler reported, on standard error;
        // the line on standard output is the same, and the entry is
        // replaced whole.
        let again = sb.cig(&["cherry", "warm", "s.cig", "--verbose"]);
        assert_eq!(again.status.code(), Some(0), "{}", text(&again.stderr));
        assert_eq!(text(&again.stdout), text(&out.stdout));
        assert_eq!(text(&again.stderr), "fn1 sum: 1 loop\ntotal: 1 function\n");
        assert_eq!(entries(&sb).len(), 1);
    }

    #[test]
    fn warm_with_an_empty_answer_installs_nothing_and_removes_what_was_there() {
        let sb = Sandbox::new();
        sb.write("s.cig", SCRIPT);
        stand_in(&sb, &print(&ours()), &answer(&sb, &stopping(SCRIPT)));
        let out = sb.cig(&["cherry", "warm", "s.cig"]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert_eq!(entries(&sb).len(), 1, "an entry from the first warm");
        // The same module, and a compiler whose plan now compiles none of
        // it: it answers nothing.
        stand_in(&sb, &print(&ours()), "cat > /dev/null");
        let out = sb.cig(&["cherry", "warm", "s.cig"]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert_eq!(
            text(&out.stdout),
            "nothing to warm in s.cig: the plan gives none of its loops native code\n"
        );
        assert_eq!(text(&out.stderr), "");
        assert_eq!(
            entries(&sb),
            Vec::<PathBuf>::new(),
            "the earlier entry is gone"
        );
    }

    #[test]
    fn warm_refuses_a_compiler_built_for_another_cig_and_names_the_field() {
        let sb = Sandbox::new();
        sb.write("s.cig", SCRIPT);
        let ours = cigscript::lower::VERSION;
        let theirs = if ours == 9 { 10 } else { 9 };
        stand_in(
            &sb,
            &print(&versions(theirs)),
            &answer(&sb, &unrun(module_of(SCRIPT).1)),
        );
        let out = sb.cig(&["cherry", "warm", "s.cig"]);
        let exe = sb.home().join("bin").join("cig-cherry");
        assert_failed(
            &sb,
            &out,
            "E2384",
            &format!(
                "{} was built for another cig: its `lowering` is {theirs} and this cig's is {ours}",
                exe.display()
            ),
            "lowering",
        );
        assert!(
            text(&out.stderr).contains(&format!(
                "put the cig-cherry built for cig {} in its place",
                cigscript::VERSION
            )),
            "{}",
            text(&out.stderr)
        );
        // Asked what it was built for, and never asked to compile.
        assert_eq!(started(&sb), ["--versions"]);
    }

    #[test]
    fn warm_refuses_a_compiler_that_does_not_say_what_it_was_built_for() {
        let sb = Sandbox::new();
        sb.write("s.cig", SCRIPT);
        let good = answer(&sb, &unrun(module_of(SCRIPT).1));
        let pid = sb.path().join("pid");
        let without_level: String = ours()
            .lines()
            .filter(|l| !l.starts_with("level "))
            .collect::<Vec<_>>()
            .join("\n");
        let lowering = format!("lowering {}", cigscript::lower::VERSION);
        let cases: [(&str, String, &str); 8] = [
            (
                "a terminal's escape in a value",
                print(&ours().replace(&lowering, "lowering \x1b[2J\x1b]0;title\x07x")),
                "does not say which cig it was built for: its answer to `--versions` holds a control character",
            ),
            (
                "a two-byte control character in a value",
                print(&ours().replace("arch x86-64 aarch64", "arch riscv\u{9b} other")),
                "does not say which cig it was built for: its answer to `--versions` holds a control character",
            ),
            (
                "a value of sixty thousand bytes",
                print(&ours().replace(&lowering, &format!("lowering {}", "7".repeat(60_000)))),
                "does not say which cig it was built for: its `lowering` is `7777",
            ),
            (
                "a line missing",
                print(&without_level),
                "does not say which cig it was built for: it does not say its `level`",
            ),
            (
                "another machine's",
                print(&ours().replace("arch x86-64 aarch64", "arch riscv64")),
                "was built for another cig: its `arch` is riscv64 and this machine is ",
            ),
            (
                "it fails",
                "echo 'unknown option --versions' >&2\nexit 2".to_string(),
                "asked with `--versions`, it did not take its command line (exit status 2): unknown option --versions",
            ),
            (
                "it says nothing",
                "true".to_string(),
                "does not say which cig it was built for: it does not say its `cigscript`",
            ),
            (
                "it never answers",
                format!("echo $$ > '{}'\nexec sleep 600", pid.display()),
                "asked with `--versions`, it did not answer in 400 milliseconds and was stopped",
            ),
        ];
        for (what, versions, phrase) in &cases {
            let _ = fs::remove_file(sb.path().join("started"));
            stand_in(&sb, versions, &good);
            let out = sb.cig_with(
                &["cherry", "warm", "s.cig"],
                &[("CIG_INTERNAL_CHERRY_LIMIT_MS", "400")],
            );
            assert_failed(&sb, &out, "E2384", phrase, what);
            assert_eq!(started(&sb), ["--versions"], "{what}");
        }
        let pid = fs::read_to_string(&pid).expect("the last one started");
        assert!(
            !Path::new("/proc").join(pid.trim()).exists(),
            "the compiler was left running"
        );
    }

    #[test]
    fn warm_reports_a_compiler_that_fails_or_never_answers() {
        let sb = Sandbox::new();
        sb.write("s.cig", SCRIPT);
        let (_, hash) = module_of(SCRIPT);
        let whole = unrun(hash);
        let half = sb.path().join("half.bin");
        fs::write(&half, &whole[..whole.len() / 2]).expect("writes");
        let other = sb.path().join("other.bin");
        fs::write(&other, unrun([7; 32])).expect("writes");
        let pid = sb.path().join("pid");
        // A section that reads and whose bodies cannot be entered: `sum`'s
        // second resume point starts no instruction of it.
        let mut unentered = stopping_section(SCRIPT);
        unentered.bodies[1].resumes = vec![0, 1_000_000];
        let unentered_file = sb.path().join("unentered.bin");
        fs::write(&unentered_file, unentered.to_bytes().expect("a section")).expect("writes");
        let cases: [(&str, String, &str); 8] = [
            (
                "its section is taken and does not load",
                format!("cat > /dev/null\ncat '{}'", unentered_file.display()),
                "its section does not load in this cig: the body of fn1 has a resume point that starts no instruction of it",
            ),
            (
                "its generator fails",
                "cat > /dev/null\necho 'fn1 sum: 1 loop' >&2\necho 'cranelift: no such block' >&2\nexit 4".to_string(),
                "its generator failed on the module (exit status 4): cranelift: no such block",
            ),
            (
                "it does not accept the module, and reads none of it",
                "exit 3".to_string(),
                "it did not accept the module (exit status 3)",
            ),
            (
                "it is ended by a signal",
                "kill -9 $$".to_string(),
                "it was ended by signal 9",
            ),
            (
                "it prints half a section",
                format!("cat > /dev/null\ncat '{}'", half.display()),
                "what it answered is no section: ",
            ),
            (
                "it answers for another module",
                format!("cat > /dev/null\ncat '{}'", other.display()),
                "its section was compiled from another module",
            ),
            (
                "it writes more than a pipe holds and never reads",
                "head -c 300000 /dev/zero >&2\nhead -c 300000 /dev/zero\nexit 5".to_string(),
                "it ended with exit status 5",
            ),
            (
                "it never answers",
                format!("echo $$ > '{}'\nexec sleep 600", pid.display()),
                "it did not answer in 400 milliseconds and was stopped",
            ),
        ];
        for (what, bodies, rest) in &cases {
            // The message names the executable that was started.
            let phrase = &format!("{} failed on s.cig: {rest}", exe(&sb));
            let _ = fs::remove_file(sb.path().join("started"));
            stand_in(&sb, &print(&ours()), bodies);
            let started_at = std::time::Instant::now();
            let out = sb.cig_with(
                &["cherry", "warm", "s.cig"],
                &[("CIG_INTERNAL_CHERRY_LIMIT_MS", "400")],
            );
            assert_failed(&sb, &out, "E2382", phrase, what);
            assert!(
                !text(&out.stderr).contains('\0'),
                "{what}: what the compiler wrote reached the message raw"
            );
            assert!(
                text(&out.stderr)
                    .contains("nothing of its answer is kept, and s.cig runs as it did before"),
                "{what}: {}",
                text(&out.stderr)
            );
            assert!(
                started_at.elapsed() < std::time::Duration::from_secs(30),
                "{what}: warm waited on it"
            );
            assert_eq!(started(&sb).len(), 2, "{what}: asked once for each");
        }
        // The one that never answered was killed and reaped: the system
        // has no such process.
        let pid = fs::read_to_string(&pid).expect("the last one started");
        assert!(
            !Path::new("/proc").join(pid.trim()).exists(),
            "the compiler was left running"
        );
        // What the compiler wrote is shown whole with --verbose.
        stand_in(&sb, &print(&ours()), &cases[1].1);
        let out = sb.cig(&["cherry", "warm", "--verbose", "s.cig"]);
        assert!(
            text(&out.stderr).starts_with("fn1 sum: 1 loop\ncranelift: no such block\n"),
            "{}",
            text(&out.stderr)
        );
        let phrase = format!("{} failed on s.cig: {}", exe(&sb), cases[1].2);
        assert_failed(&sb, &out, "E2382", &phrase, "verbose");
    }

    #[test]
    fn warm_without_the_compiler_says_where_it_looked() {
        let sb = Sandbox::new();
        sb.write("s.cig", BURNING);
        let out = sb.cig(&["cherry", "warm", "s.cig"]);
        assert_eq!(out.status.code(), Some(127), "{}", text(&out.stderr));
        assert_eq!(text(&out.stdout), "");
        let err = text(&out.stderr);
        let lines: Vec<&str> = err.lines().collect();
        assert_eq!(lines.len(), 2, "{err}");
        assert_eq!(
            lines[0],
            "cig cherry warm needs cig-cherry, which is not installed"
        );
        assert_eq!(
            lines[1],
            format!(
                "looked for it on PATH, then in {}, then in {}",
                sb.home().join("bin").display(),
                sb.path().join(".cigscript").join("bin").display()
            )
        );
        assert_eq!(entries(&sb), Vec::<PathBuf>::new());
        // A file of that name that cannot be run is not the compiler.
        let bin = sb.home().join("bin");
        fs::create_dir_all(&bin).expect("the home's bin folder");
        fs::write(bin.join("cig-cherry"), "#!/bin/sh\n").expect("writes");
        fs::set_permissions(bin.join("cig-cherry"), fs::Permissions::from_mode(0o644))
            .expect("chmod");
        let out = sb.cig(&["cherry", "warm", "s.cig"]);
        assert_eq!(out.status.code(), Some(127), "{}", text(&out.stderr));
        assert_eq!(text(&out.stderr), err);
        // Nothing of the script ran on the way to finding that out.
        assert!(!sb.path().join("made.txt").exists());
        assert_eq!(runs(&sb), Vec::<PathBuf>::new());
    }

    #[test]
    fn an_empty_entry_of_path_is_not_the_folder_cig_is_run_in() {
        let sb = Sandbox::new();
        sb.write("s.cig", SCRIPT);
        // A program of the compiler's name in the folder `cig` is run in,
        // and nowhere `cig` looks: it leaves a mark if it is started.
        let here = sb.path().join("cig-cherry");
        fs::write(
            &here,
            format!(
                "#!/bin/sh\necho \"$*\" >> '{}'\nexit 2\n",
                sb.path().join("started").display()
            ),
        )
        .expect("writes");
        fs::set_permissions(&here, fs::Permissions::from_mode(0o755)).expect("chmod");
        let empty = sb.path().join("path");
        for path in [
            format!(":{}", empty.display()),
            format!("{}:", empty.display()),
            format!("{0}::{0}", empty.display()),
        ] {
            let out = sb.cig_with(&["cherry", "warm", "s.cig"], &[("PATH", &path)]);
            assert_eq!(
                out.status.code(),
                Some(127),
                "PATH={path}: {}",
                text(&out.stderr)
            );
            assert!(
                text(&out.stderr)
                    .starts_with("cig cherry warm needs cig-cherry, which is not installed\n"),
                "PATH={path}: {}",
                text(&out.stderr)
            );
            assert_eq!(started(&sb), Vec::<String>::new(), "PATH={path}");
        }
    }

    #[test]
    fn warm_runs_nothing_of_the_script() {
        let sb = Sandbox::new();
        sb.write("s.cig", BURNING);
        stand_in(&sb, &print(&ours()), &answer(&sb, &stopping(BURNING)));
        let out = sb.cig(&["cherry", "warm", "s.cig"]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert!(text(&out.stdout).starts_with("warmed s.cig: "));
        // No file, none of its output, no run.
        assert!(!sb.path().join("made.txt").exists(), "the script burned");
        assert!(!text(&out.stdout).contains("RAN"), "the script spoke");
        assert!(!text(&out.stderr).contains("RAN"), "the script spoke");
        assert_eq!(runs(&sb), Vec::<PathBuf>::new(), "a run was recorded");
        let listed = sb.cig(&["--json", "runs"]);
        assert!(
            !text(&listed.stdout).contains("s.cig"),
            "`cig runs` lists one: {}",
            text(&listed.stdout)
        );
    }

    #[test]
    fn warm_of_a_script_pinned_elsewhere_installs_nothing() {
        let sb = Sandbox::new();
        // Any 0.3.x: no cig that has `cherry` is one.
        sb.write("s.cig", &format!("# cig 0.3\n{SCRIPT}"));
        stand_in(&sb, &print(&ours()), &answer(&sb, &unrun([0; 32])));
        let out = sb.cig(&["cherry", "warm", "s.cig"]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert_eq!(
            text(&out.stdout),
            "nothing to warm in s.cig: it is pinned to cig 0.3; warm it with that cig\n"
        );
        assert_eq!(text(&out.stderr), "");
        assert_eq!(started(&sb), Vec::<String>::new(), "nothing is started");
        assert_eq!(entries(&sb), Vec::<PathBuf>::new());
        assert!(
            !sb.home().join("tin").join("modules").exists(),
            "no module is kept for a script another cig runs"
        );
        // A pin this cig satisfies warms as any script: it gets as far as
        // the compiler, which here is one built for another cig.
        sb.write("s.cig", &format!("# cig >=1.0.0\n{SCRIPT}"));
        let theirs = cigscript::lower::VERSION + 8;
        stand_in(&sb, &print(&versions(theirs)), "exit 2");
        let out = sb.cig(&["cherry", "warm", "s.cig"]);
        assert_failed(&sb, &out, "E2384", "its `lowering` is ", "a pin that holds");
        assert_eq!(started(&sb), ["--versions"]);
    }

    #[test]
    fn warm_of_a_script_that_does_not_check_fails_as_run_does() {
        let sb = Sandbox::new();
        stand_in(&sb, &print(&ours()), &answer(&sb, &unrun([0; 32])));
        for (what, source) in [
            (
                "a name that is not there",
                "pull f() {\n  snuff missing + 1\n}\nexhale f()\n",
            ),
            ("two errors", "stick fixed = 1\nfixed = 2\nexhale missing\n"),
            ("a script that does not parse", "exhale (1 +\n"),
        ] {
            sb.write("bad.cig", source);
            let check = sb.cig(&["check", "bad.cig"]);
            let run = sb.cig(&["run", "bad.cig"]);
            let warm = sb.cig(&["cherry", "warm", "bad.cig"]);
            assert_eq!(check.status.code(), Some(2), "{what}");
            assert_eq!(warm.status.code(), check.status.code(), "{what}");
            assert_eq!(warm.status.code(), run.status.code(), "{what}");
            assert!(text(&check.stderr).contains("error[E"), "{what}");
            assert_eq!(text(&warm.stderr), text(&check.stderr), "{what}");
            assert_eq!(text(&warm.stderr), text(&run.stderr), "{what}");
            assert_eq!(text(&warm.stdout), "", "{what}");
        }
        // A script that is not there: what `cig run` says, and its status.
        let run = sb.cig(&["run", "nope.cig"]);
        let warm = sb.cig(&["cherry", "warm", "nope.cig"]);
        assert_eq!(warm.status.code(), Some(3));
        assert_eq!(warm.status.code(), run.status.code());
        assert_eq!(text(&warm.stderr), text(&run.stderr));
        assert!(text(&warm.stderr).contains("error[E801 usage]: cannot read nope.cig"));
        // A pin that cannot be read: what `cig run` says, and its status.
        sb.write("bad.cig", "# cig 1.x\nexhale 1\n");
        let run = sb.cig(&["run", "bad.cig"]);
        let warm = sb.cig(&["cherry", "warm", "bad.cig"]);
        assert_eq!(warm.status.code(), Some(3));
        assert_eq!(warm.status.code(), run.status.code());
        assert_eq!(text(&warm.stderr), text(&run.stderr));
        assert!(text(&warm.stderr).contains("error[E807 usage]: bad.cig: the pin cannot be read"));
        // The compiler was never started, and nothing is kept: no module
        // of a script that does not check, and no entry.
        assert_eq!(started(&sb), Vec::<String>::new());
        assert_eq!(entries(&sb), Vec::<PathBuf>::new());
        assert!(!sb.home().join("tin").join("modules").exists());
    }

    #[test]
    fn warm_of_what_is_no_script_file_installs_nothing() {
        let sb = Sandbox::new();
        stand_in(&sb, &print(&ours()), "exit 2");
        fs::create_dir_all(sb.path().join("folder")).expect("a folder");
        for path in ["/dev/null", "folder"] {
            let out = sb.cig(&["cherry", "warm", path]);
            assert_eq!(out.status.code(), Some(0), "{path}: {}", text(&out.stderr));
            assert_eq!(
                text(&out.stdout),
                format!(
                    "nothing to warm in {path}: it is not a regular file, and no module is kept for one\n"
                )
            );
        }
        assert_eq!(started(&sb), Vec::<String>::new());
    }
}
