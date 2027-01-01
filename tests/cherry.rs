// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! `cig cherry warm`, as a user meets it: what it prints, what it exits
//! with, and what it leaves in the tin.
//!
//! Every test starts a child `cig` in a scratch home with `CIG_SEAL_KEY=file`
//! and a `PATH` that holds no `cig-cherry`. The compiler is a stand-in: a
//! shell script at `$CIGSCRIPT_HOME/bin/cig-cherry`, the second place `cig`
//! looks, which answers `--versions` with this build's own constants and,
//! for `bodies`, swallows the module and prints a file the test wrote. For
//! `entries` it does what the test says: a stand-in that is not told
//! answers it with status 2, as a compiler from before the command does.
//! So no test needs the real compiler, and none of them changes this
//! process's environment.
//!
//! The section a stand-in gives back for a script that warms is
//! `cig_native::fixture::stopping_section`: bodies that each stop where
//! they are entered, which is a correct body for any function, for the
//! hash of the module the test lowered itself as `cig run` lowers it. For
//! `entries` it is `cig_native::fixture::entry_section`: typed entries
//! that return their one argument, in a unit before those bodies. No test
//! here runs a script whose entry in the tin holds a typed entry.
//!
//! The tests of `--profile` record a real profile (`cig __feedback
//! --profile`, in a sandbox of its own) and give the stand-in the
//! compiler's side of the hand-over: it takes the count from `--profile
//! <N>`, cuts standard input N bytes before its end, keeps the two parts,
//! and refuses with status 3 when the last N bytes are not the profile
//! the test recorded.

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
    // The option that names a profile, by the name of its value, which
    // is not the script's `<FILE>`: the line that lists it.
    assert!(
        help.lines().any(|l| {
            l.trim_start().starts_with("--profile <PROFILE> ")
                && l.contains("Hand the compiler this profile of the script")
        }),
        "`cig cherry warm --help` lists --profile:\n{help}"
    );
    // And the one that hands it none, whatever is kept.
    assert!(
        help.lines().any(|l| {
            l.trim_start().starts_with("--no-profile ")
                && l.contains("Hand the compiler no profile")
        }),
        "`cig cherry warm --help` lists --no-profile:\n{help}"
    );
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
    // Windows on x86-64 and macOS have cherry; what is left without is
    // every other system and machine.
    if cigscript::cig_native::loader::LOADS {
        return;
    }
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

// The stand-in compiler is a program of this workspace (`crates/stand-in`),
// so these run on every system cig keeps native code on.
#[cfg(any(
    all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ),
    all(windows, target_arch = "x86_64"),
    all(
        target_os = "macos",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )
))]
mod with_a_stand_in {
    use super::*;
    use cigscript::cig_native::{self, Arch, Body, Rule, Section};
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    /// The compiler's file name on this system.
    const EXE: &str = if cfg!(windows) {
        "cig-cherry.exe"
    } else {
        "cig-cherry"
    };

    /// What ends a stand-in's file, after its recipe and the recipe's
    /// length (`crates/stand-in/src/main.rs`).
    const TRAILER: &[u8; 8] = b"cig\0cook";

    /// A stand-in compiler's file: the workspace's stand-in program with
    /// `recipe` behind it. Another recipe is another file with another
    /// hash, as another build of a compiler is.
    fn stand_in_bytes(recipe: &str) -> Vec<u8> {
        let mut file = fs::read(stand_in_program()).expect("the stand-in program");
        file.extend_from_slice(recipe.as_bytes());
        file.extend_from_slice(&(recipe.len() as u64).to_le_bytes());
        file.extend_from_slice(TRAILER);
        file
    }

    /// The stand-in program, built: it lies beside this build's `cig`, and
    /// cargo is asked for it once a test process where it is not there or
    /// is older than its source. It is a crate of its own and no program
    /// of `cigscript`, so cargo does not build it for a test by itself.
    fn stand_in_program() -> &'static Path {
        static PROGRAM: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        PROGRAM.get_or_init(|| {
            let cig = Path::new(env!("CARGO_BIN_EXE_cig"));
            let folder = cig.parent().expect("cig's folder");
            let name = format!("cig-cherry-stand-in{}", std::env::consts::EXE_SUFFIX);
            let program = folder.join(name);
            let root = Path::new(env!("CARGO_MANIFEST_DIR"));
            let source = root.join("crates/stand-in/src/main.rs");
            let written = |path: &Path| fs::metadata(path).and_then(|meta| meta.modified()).ok();
            let fresh = match (written(&program), written(&source)) {
                (Some(built), Some(source)) => built >= source,
                _ => false,
            };
            if !fresh {
                build_stand_in(root, folder);
            }
            assert!(program.is_file(), "no stand-in at {}", program.display());
            program
        })
    }

    /// `cargo build -p cig-cherry-stand-in`, into the folder this build's
    /// `cig` lies in: the same profile, the same target and the same
    /// target folder, which that folder's own place says. A profile's
    /// folder lies in the target folder, or in a folder of the target's
    /// name where the build was for a named target. The target folder is
    /// the one cargo keeps `.rustc_info.json` in: where the folder above
    /// the profile's has none and the one above that has, the build was
    /// for a named target.
    fn build_stand_in(root: &Path, folder: &Path) {
        let profile = folder.file_name().expect("a profile's folder");
        let above = folder.parent().expect("the folder above the profile's");
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let mut build = Command::new(cargo);
        build
            .current_dir(root)
            .args(["build", "--offline", "-p", "cig-cherry-stand-in"]);
        match profile.to_str() {
            Some("debug") => {}
            Some("release") => {
                build.arg("--release");
            }
            _ => {
                build.arg("--profile").arg(profile);
            }
        }
        let kept = |folder: &Path| folder.join(".rustc_info.json").is_file();
        match above.parent().filter(|dir| !kept(above) && kept(dir)) {
            Some(dir) => {
                let target = above.file_name().expect("a target's folder");
                build.arg("--target").arg(target);
                build.arg("--target-dir").arg(dir);
            }
            None => {
                build.arg("--target-dir").arg(above);
            }
        }
        let built = build.output().expect("cargo builds the stand-in");
        assert!(
            built.status.success(),
            "cargo did not build the stand-in:\n{}",
            text(&built.stderr)
        );
    }

    /// `path` is a file the system starts: on Unix by its mode, and by
    /// its name elsewhere.
    fn runnable(path: &Path) {
        #[cfg(unix)]
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod");
        #[cfg(not(unix))]
        let _ = path;
    }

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
        sb.home().join("bin").join(EXE).display().to_string()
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
                    calls: vec![],
                },
                Body {
                    func: 1,
                    offset: 8,
                    resumes: vec![0],
                    calls: vec![],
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
        // Which file it's told that it was started from is another each time.
        let named = |line: &str| match line.starts_with("--versions --file ") {
            true => "--versions".to_string(),
            false => line.to_string(),
        };
        fs::read_to_string(sb.path().join("started"))
            .unwrap_or_default()
            .lines()
            .map(named)
            .collect()
    }

    /// Put a stand-in compiler where `cig` looks second: it logs each
    /// start, does the steps of `versions` for `--versions` and those of
    /// `bodies` for `bodies` (the steps are the stand-in program's,
    /// `tests/stand-in/compiler.rs`). It is a compiler from before
    /// `entries`: it answers that command, as any it does not know, with
    /// status 2.
    fn stand_in(sb: &Sandbox, versions: &str, bodies: &str) {
        stand_in_with(sb, versions, "exit 2", bodies);
    }

    /// [`stand_in`], for a compiler that has `entries`: it does the steps
    /// of `entries` for that command.
    fn stand_in_with(sb: &Sandbox, versions: &str, entries: &str, bodies: &str) {
        stand_in_in(sb, &sb.home().join("bin"), versions, entries, bodies);
    }

    /// [`stand_in_with`], in the folder `bin`: the home's own is where
    /// `cig` looks second, and the sandbox's `path` folder where it looks
    /// first.
    fn stand_in_in(sb: &Sandbox, bin: &Path, versions: &str, entries: &str, bodies: &str) {
        fs::create_dir_all(bin).expect("the compiler's folder");
        let exe = bin.join(EXE);
        let recipe = format!(
            "log {log}\n[--versions]\n{versions}\n[entries]\n{entries}\n[bodies]\n{bodies}\n",
            log = sb.path().join("started").display(),
        );
        // Written beside and renamed in, so the file `cig` starts is never
        // one this process still holds open for writing.
        let tmp = bin.join("cig-cherry.new");
        fs::write(&tmp, stand_in_bytes(&recipe)).expect("writes");
        runnable(&tmp);
        fs::rename(&tmp, &exe).expect("renames");
    }

    /// The limit `cig` is given for a compiler with these steps: one for
    /// the compiler that never answers, and none for any other. It is long
    /// enough that a compiler which has only to start does not reach it on
    /// a busy machine: a shorter one asks the machine and not cig.
    fn limit_for(steps: &str) -> Vec<(&'static str, &'static str)> {
        match steps.contains("sleep ") {
            true => vec![("CIG_INTERNAL_CHERRY_LIMIT_MS", "5000")],
            false => Vec::new(),
        }
    }

    /// The steps that print `text`, line by line.
    fn print(text: &str) -> String {
        let line = |line: &str| format!("print {}", line.replace('\\', "\\\\"));
        text.lines().map(line).collect::<Vec<_>>().join("\n")
    }

    /// The steps of a compiler that swallows the module, prints `section`
    /// (a file the test wrote) and reports on standard error.
    fn answer(sb: &Sandbox, section: &[u8]) -> String {
        let file = sb.path().join("section.bin");
        fs::write(&file, section).expect("writes");
        format!(
            "swallow\ngive {}\nsay fn1 sum: 1 loop\nsay total: 1 function",
            file.display()
        )
    }

    /// The id of the one run whose record names what made its native code.
    fn run_with_native(sb: &Sandbox) -> String {
        let named = runs(sb).into_iter().find(|run| {
            let record = fs::read_to_string(run.join("run.json")).unwrap_or_default();
            let record = serde_json::from_str::<serde_json::Value>(&record);
            record.is_ok_and(|record| record["engine"]["native"].is_string())
        });
        let named = named.expect("a run with native code");
        named.file_name().expect("a name").to_string_lossy().into()
    }

    /// The maker of the compiler the sandbox trusts, when it trusts
    /// one: the 32 bytes after the key in the native key's file.
    fn trusted_maker(sb: &Sandbox) -> Option<Vec<u8>> {
        fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
            for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() && !path.is_symlink() {
                    walk(&path, out);
                } else if path.file_name().is_some_and(|n| n == "native.key") {
                    out.push(path);
                }
            }
        }
        let mut found = Vec::new();
        walk(sb.path(), &mut found);
        let record = fs::read(found.first()?).ok()?;
        record.get(32..64).map(<[u8]>::to_vec)
    }

    /// How the hint of a `warm` that failed says the script runs from
    /// there, given the maker the sandbox trusted before it (`before`):
    /// as it did before, where that `warm` trusted the compiler the
    /// sandbox trusted already, or the first it ever trusted; on the VM
    /// until it is warmed, where it moved the trust from another
    /// compiler, as each case of a loop that puts another stand-in in
    /// place does after the first.
    fn runs_after(before: &Option<Vec<u8>>, sb: &Sandbox) -> &'static str {
        match before {
            Some(before) if Some(before) != trusted_maker(sb).as_ref() => {
                "runs on the VM until it is warmed"
            }
            _ => "runs as it did before",
        }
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
        // typed entries, which this one does not have, then for the
        // bodies, by the command line the two repositories share.
        assert_eq!(
            started(&sb),
            [
                "--versions".to_string(),
                format!("entries --arch {} --report", machine()),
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
        let mut engines: Vec<serde_json::Value> = {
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
        // The record names what made the run's native code, where this
        // tree's `cig run` attaches an entry.
        let made_by = engines[0]
            .as_object_mut()
            .and_then(|engine| engine.remove("native"));
        let attached = stats.exists();
        assert_eq!(made_by, attached.then(|| serde_json::json!("stand-in-1")));
        // And the loader its native code went through, by this system's
        // word for it.
        let loader = engines[0]
            .as_object_mut()
            .and_then(|engine| engine.remove("loader"));
        let way = cig_native::loader::WAY;
        assert_eq!(loader, attached.then(|| serde_json::json!(way)));
        if attached {
            let shown = text(&sb.cig(&["runs", &run_with_native(&sb)]).stdout);
            let line = "  native    kept native code, made by stand-in-1\n";
            assert!(shown.contains(line), "{shown}");
            let line = format!("  loader    {way}\n");
            assert!(shown.contains(&line), "{shown}");
        }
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
        assert_eq!(
            text(&again.stderr),
            "this cig-cherry has no typed entries: kept its loops alone\nfn1 sum: 1 loop\ntotal: 1 function\n"
        );
        assert_eq!(entries(&sb).len(), 1);
    }

    /// A compiler that says its own file's hash is asked what it is once: a
    /// second `warm` finds the file as it was, and starts it for the script
    /// alone. A launcher says the hash of what it starts, which can change
    /// behind it, and is asked every time.
    #[test]
    fn warm_asks_a_compiler_it_knows_nothing_and_a_launcher_every_time() {
        let sb = Sandbox::new();
        sb.write("s.cig", SCRIPT);
        let image = sb.path().join("image");
        let says = format!("{}\nimage {}", print(&ours()), image.display());
        let exe = sb.home().join("bin").join(EXE);
        let hash = |path: &Path| blake3::hash(&fs::read(path).expect("reads")).to_hex();
        stand_in(&sb, &says, &answer(&sb, &stopping(SCRIPT)));
        // What the compiler was started for by one `warm`.
        let warmed = || {
            let before = started(&sb).len();
            let out = sb.cig(&["cherry", "warm", "s.cig"]);
            assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
            assert!(text(&out.stdout).starts_with("warmed s.cig: 2 functions, "));
            let words = started(&sb).split_off(before);
            let first = |line: &String| line.split(' ').next().map(str::to_string);
            words.iter().filter_map(first).collect::<Vec<_>>()
        };
        let asked = ["--versions", "entries", "bodies"];
        fs::write(&image, hash(&exe).as_str()).expect("writes");
        assert_eq!(warmed(), asked, "a compiler never seen");
        assert_eq!(warmed(), asked[1..], "the same file");
        // The same bytes in a new file: another mark.
        stand_in(&sb, &says, &answer(&sb, &stopping(SCRIPT)));
        assert_eq!(warmed(), asked, "a file put there since");
        assert_eq!(warmed(), asked[1..], "and known again");
        // Other bytes, which it names.
        stand_in(&sb, &format!("{says}\n:"), &answer(&sb, &stopping(SCRIPT)));
        fs::write(&image, hash(&exe).as_str()).expect("writes");
        assert_eq!(warmed(), asked, "another compiler");
        assert_eq!(warmed(), asked[1..], "and known in its turn");
        // A launcher: what it starts is another file.
        fs::write(&image, "0".repeat(64)).expect("writes");
        stand_in(&sb, &says, &answer(&sb, &stopping(SCRIPT)));
        assert_eq!(warmed(), asked, "a launcher");
        assert_eq!(warmed(), asked, "a launcher, its own file as it was");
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
        stand_in(&sb, &print(&ours()), "swallow");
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
        let exe = sb.home().join("bin").join(EXE);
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
                "say unknown option --versions\nexit 2".to_string(),
                "asked with `--versions`, it did not take its command line (exit status 2): unknown option --versions",
            ),
            (
                "it says nothing",
                "true".to_string(),
                "does not say which cig it was built for: it does not say its `cigscript`",
            ),
            (
                "it never answers",
                format!("pid {}\nsleep 600", pid.display()),
                "asked with `--versions`, it did not answer in 5 seconds and was stopped",
            ),
        ];
        for (what, versions, phrase) in &cases {
            let _ = fs::remove_file(sb.path().join("started"));
            stand_in(&sb, versions, &good);
            let out = sb.cig_with(&["cherry", "warm", "s.cig"], &limit_for(versions));
            assert_failed(&sb, &out, "E2384", phrase, what);
            // One that refuses the command line may only not take `--file`.
            let asked = if *what == "it fails" { 2 } else { 1 };
            assert_eq!(started(&sb), vec!["--versions"; asked], "{what}");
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
                format!("swallow\ngive {}", unentered_file.display()),
                "its section does not load in this cig: the body of fn1 has a resume point that starts no instruction of it",
            ),
            (
                "its generator fails",
                "swallow\nsay fn1 sum: 1 loop\nsay cranelift: no such block\nexit 4".to_string(),
                "its generator failed on the module (exit status 4): cranelift: no such block",
            ),
            (
                "it does not accept the module, and reads none of it",
                "exit 3".to_string(),
                "it did not accept the module (exit status 3)",
            ),
            (
                "it is ended by a signal",
                "die".to_string(),
                if cfg!(unix) {
                    "it was ended by signal 9"
                } else {
                    "it ended with exit status 9"
                },
            ),
            (
                "it prints half a section",
                format!("swallow\ngive {}", half.display()),
                "what it answered is no section: ",
            ),
            (
                "it answers for another module",
                format!("swallow\ngive {}", other.display()),
                "its section was compiled from another module",
            ),
            (
                "it writes more than a pipe holds and never reads",
                "zeros err 300000\nzeros out 300000\nexit 5".to_string(),
                "it ended with exit status 5",
            ),
            (
                "it never answers",
                format!("pid {}\nsleep 600", pid.display()),
                "it did not answer in 5 seconds and was stopped",
            ),
        ];
        for (what, bodies, rest) in &cases {
            // The message names the executable that was started.
            let phrase = &format!("{} failed on s.cig: {rest}", exe(&sb));
            let _ = fs::remove_file(sb.path().join("started"));
            stand_in(&sb, &print(&ours()), bodies);
            let started_at = std::time::Instant::now();
            let trusted = trusted_maker(&sb);
            let out = sb.cig_with(&["cherry", "warm", "s.cig"], &limit_for(bodies));
            assert_failed(&sb, &out, "E2382", phrase, what);
            assert!(
                !text(&out.stderr).contains('\0'),
                "{what}: what the compiler wrote reached the message raw"
            );
            assert!(
                text(&out.stderr).contains(&format!(
                    "nothing of its answer is kept, and s.cig {}",
                    runs_after(&trusted, &sb)
                )),
                "{what}: {}",
                text(&out.stderr)
            );
            assert!(
                started_at.elapsed() < std::time::Duration::from_secs(30),
                "{what}: warm waited on it"
            );
            assert_eq!(started(&sb).len(), 3, "{what}: asked once for each");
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
        // `PATH`, then cig's own places: the folder of the `cig` that
        // runs, and the two homes' `bin`.
        let cig = Path::new(env!("CARGO_BIN_EXE_cig"));
        assert_eq!(
            lines[1],
            format!(
                "looked for it on PATH, then in {}, then in {}, then in {}",
                cig.parent().expect("cig's folder").display(),
                sb.home().join("bin").display(),
                sb.path().join(".cigscript").join("bin").display()
            )
        );
        assert_eq!(entries(&sb), Vec::<PathBuf>::new());
        // A file of that name that cannot be run is not the compiler: a
        // file's mode says so on Unix, and nothing says it elsewhere.
        #[cfg(unix)]
        {
            let bin = sb.home().join("bin");
            fs::create_dir_all(&bin).expect("the home's bin folder");
            fs::write(bin.join(EXE), "#!/bin/sh\n").expect("writes");
            fs::set_permissions(bin.join(EXE), fs::Permissions::from_mode(0o644)).expect("chmod");
            let out = sb.cig(&["cherry", "warm", "s.cig"]);
            assert_eq!(out.status.code(), Some(127), "{}", text(&out.stderr));
            assert_eq!(text(&out.stderr), err);
        }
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
        let here = sb.path().join(EXE);
        // A stand-in with no steps: it logs its start and ends with 2.
        let recipe = format!("log {}\n", sb.path().join("started").display());
        fs::write(&here, stand_in_bytes(&recipe)).expect("writes");
        runnable(&here);
        let empty = sb.path().join("path");
        // What stands between two entries of `PATH` on this system.
        let sep = if cfg!(windows) { ';' } else { ':' };
        for path in [
            format!("{sep}{}", empty.display()),
            format!("{}{sep}", empty.display()),
            format!("{0}{sep}{sep}{0}", empty.display()),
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
        let out = sb.cig(&["cherry", "warm", "folder"]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert_eq!(
            text(&out.stdout),
            "nothing to warm in folder: it is not a regular file, and no module is kept for one\n"
        );
        // A device is a stream: what it gives is read once, so no later
        // run could find what was kept for it (E810; `tests/stream.rs`
        // holds the pipes).
        #[cfg(unix)]
        {
            let out = sb.cig(&["cherry", "warm", "/dev/null"]);
            assert_eq!(out.status.code(), Some(3), "{}", text(&out.stderr));
            assert_eq!(text(&out.stdout), "");
            assert!(
                text(&out.stderr).contains(
                    "error[E810 usage]: cig cherry warm keeps native code for the later runs of a script, but /dev/null is a stream and no later run could read it again"
                ),
                "{}",
                text(&out.stderr)
            );
        }
        assert_eq!(started(&sb), Vec::<String>::new());
    }

    /// The top level, `same`, which a typed entry can stand for, and
    /// `sum` with a loop in it. Its text is not ASCII alone, and its last
    /// line has no end.
    const TYPED: &str = "# naïve ☕\npull same(x) {\n  snuff x\n}\npull sum(n) {\n  roll t = 0\n  for i in 0..n {\n    t += i\n  }\n  snuff t\n}\nexhale same(41) + sum(10)";

    /// What a compiler with `entries` would give for the module `hash`
    /// names: a typed entry for each function of `typed` and a stopping
    /// body for each function of `bodies`.
    fn entry_section(hash: [u8; 32], typed: &[u32], bodies: &[u32]) -> Vec<u8> {
        cig_native::fixture::entry_section(host(), hash, typed, 0, bodies)
            .expect("a loader here")
            .to_bytes()
            .expect("a section")
    }

    /// The shell of a compiler that keeps what it was handed on standard
    /// input in the file `<name>.in`, prints `section`, and reports one
    /// line on standard error, `<name> report`.
    fn answer_keeping(sb: &Sandbox, name: &str, section: &[u8]) -> String {
        let file = sb.path().join(format!("{name}.bin"));
        fs::write(&file, section).expect("writes");
        format!(
            "keep {}\ngive {}\nsay {name} report",
            handed(sb, name).display(),
            file.display()
        )
    }

    /// Where [`answer_keeping`]'s compiler keeps what it was handed.
    fn handed(sb: &Sandbox, name: &str) -> PathBuf {
        sb.path().join(format!("{name}.in"))
    }

    /// The one entry in the tin, read as its format has it: the entry
    /// and its section's tables.
    fn kept(sb: &Sandbox) -> (cig_native::cache::Entry, cig_native::Tables) {
        let files = entries(sb);
        assert_eq!(files.len(), 1, "one entry a module: {files:?}");
        let bytes = fs::read(&files[0]).expect("the entry");
        cig_native::cache::Entry::parse(&bytes).expect("an entry")
    }

    /// Whether the entry's first row is the entries' unit.
    fn has_a_unit(entry: &cig_native::cache::Entry) -> bool {
        entry
            .rows
            .first()
            .is_some_and(|row| row.func == cig_native::cache::UNIT)
    }

    /// The two commands a compiler is asked after `--versions`, as its
    /// log has them.
    fn asked(command: &str) -> String {
        format!("{command} --arch {} --report", machine())
    }

    #[test]
    fn warm_asks_for_entries_first_and_installs_them() {
        let sb = Sandbox::new();
        sb.write("s.cig", TYPED);
        let (_, hash) = module_of(TYPED);
        let section = entry_section(hash, &[1], &[2]);
        let code_len = cig_native::Tables::parse(&section)
            .expect("parses")
            .code_len;
        // The compiler also keeps the environment it was started with.
        let seen = sb.path().join("env");
        stand_in_with(
            &sb,
            &print(&ours()),
            &format!(
                "vars {}\n{}",
                seen.display(),
                answer_keeping(&sb, "entries", &section)
            ),
            &answer_keeping(&sb, "bodies", &stopping(TYPED)),
        );
        let out = sb.cig(&["cherry", "warm", "s.cig"]);
        // What it was asked, first: what it was built for, then the
        // typed entries, with the script's text on standard input, byte
        // for byte. It was not asked for the bodies, and never handed
        // the module.
        assert_eq!(
            started(&sb),
            ["--versions".to_string(), asked("entries")],
            "{}",
            text(&out.stderr)
        );
        assert_eq!(
            fs::read(handed(&sb, "entries")).expect("it was handed something"),
            TYPED.as_bytes(),
            "the script's text, as it is in its file"
        );
        assert!(!handed(&sb, "bodies").exists(), "the module was sent");
        for line in fs::read_to_string(&seen).expect("it ran").lines() {
            assert!(
                !line.starts_with("HOME=") && !line.starts_with("CIG"),
                "the compiler was handed {line}"
            );
        }
        // And what came of it: the section is installed, unit and body.
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert_eq!(
            text(&out.stdout),
            format!("warmed s.cig: 2 functions, {code_len} bytes of native code\n")
        );
        assert_eq!(text(&out.stderr), "", "the report is for --verbose");
        let (entry, tables) = kept(&sb);
        assert!(has_a_unit(&entry), "the entry in the tin has a unit");
        assert_eq!(entry.header.module, hash);
        assert_eq!(entry.rows.len(), 2, "the unit's row and one body's");
        assert_eq!(
            entry.section, section,
            "the section as the compiler gave it"
        );
        assert_eq!((tables.entries.len(), tables.bodies.len()), (1, 1));
        // Nothing of the script ran to get there.
        assert_eq!(runs(&sb), Vec::<PathBuf>::new());
        // With --verbose: what the compiler reported for `entries`, and
        // no line about a fallback, because there was none.
        let again = sb.cig(&["cherry", "warm", "--verbose", "s.cig"]);
        assert_eq!(again.status.code(), Some(0), "{}", text(&again.stderr));
        assert_eq!(text(&again.stdout), text(&out.stdout));
        assert_eq!(text(&again.stderr), "entries report\n");
        assert!(!handed(&sb, "bodies").exists(), "the module was sent");
    }

    #[test]
    fn warm_falls_back_to_bodies_when_the_compiler_has_no_entries() {
        let sb = Sandbox::new();
        sb.write("s.cig", TYPED);
        let (module, hash) = module_of(TYPED);
        let section = stopping(TYPED);
        let code_len = cig_native::Tables::parse(&section)
            .expect("parses")
            .code_len;
        // A compiler from before: it does not know the command, says so,
        // and reads nothing of what it is handed.
        stand_in_with(
            &sb,
            &print(&ours()),
            "say cig-cherry: unknown command `entries`\nexit 2",
            &answer_keeping(&sb, "bodies", &section),
        );
        let out = sb.cig(&["cherry", "warm", "s.cig"]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert_eq!(
            text(&out.stdout),
            format!("warmed s.cig: 3 functions, {code_len} bytes of native code\n")
        );
        assert_eq!(text(&out.stderr), "", "a fallback is not an error");
        // Asked for the entries, then for the bodies, with the module
        // that is kept for the script.
        assert_eq!(
            started(&sb),
            ["--versions".to_string(), asked("entries"), asked("bodies")]
        );
        assert_eq!(
            fs::read(handed(&sb, "bodies")).expect("it was handed something"),
            module,
            "the kept module"
        );
        let (entry, tables) = kept(&sb);
        assert!(!has_a_unit(&entry), "bodies alone");
        assert_eq!(entry.header.module, hash);
        assert_eq!((tables.entries.len(), tables.bodies.len()), (0, 3));
        // With --verbose it is said, before what the compiler reported
        // for the bodies; the line on standard output is the same.
        let again = sb.cig(&["cherry", "warm", "--verbose", "s.cig"]);
        assert_eq!(again.status.code(), Some(0), "{}", text(&again.stderr));
        assert_eq!(text(&again.stdout), text(&out.stdout));
        assert_eq!(
            text(&again.stderr),
            "this cig-cherry has no typed entries: kept its loops alone\nbodies report\n"
        );
        // The same compiler with no loop to give either: nothing to warm,
        // and with --verbose the fallback is said all the same. Without
        // it a script whose typed entries were not kept, and that has no
        // planned loop, could not be told from one with nothing at all.
        let _ = fs::remove_file(sb.path().join("started"));
        stand_in_with(
            &sb,
            &print(&ours()),
            "say cig-cherry: unknown command `entries`\nexit 2",
            "swallow",
        );
        let none = sb.cig(&["cherry", "warm", "--verbose", "s.cig"]);
        assert_eq!(none.status.code(), Some(0), "{}", text(&none.stderr));
        assert_eq!(
            text(&none.stdout),
            "nothing to warm in s.cig: the plan gives none of its loops native code\n"
        );
        assert_eq!(
            text(&none.stderr),
            "this cig-cherry has no typed entries: kept its loops alone\n"
        );
        let quiet = sb.cig(&["cherry", "warm", "s.cig"]);
        assert_eq!(text(&quiet.stderr), "", "a fallback is not an error");
    }

    #[test]
    fn warm_falls_back_when_the_compiler_lowered_another_module() {
        let sb = Sandbox::new();
        sb.write("s.cig", TYPED);
        let (module, hash) = module_of(TYPED);
        // A whole section, with nothing wrong with it but the module its
        // footer names.
        let another = entry_section([7; 32], &[1], &[2]);
        let section = stopping(TYPED);
        let code_len = cig_native::Tables::parse(&section)
            .expect("parses")
            .code_len;
        stand_in_with(
            &sb,
            &print(&ours()),
            &answer_keeping(&sb, "entries", &another),
            &answer_keeping(&sb, "bodies", &section),
        );
        let out = sb.cig(&["cherry", "warm", "s.cig"]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert_eq!(
            text(&out.stdout),
            format!("warmed s.cig: 3 functions, {code_len} bytes of native code\n")
        );
        assert_eq!(text(&out.stderr), "", "a fallback is not an error");
        assert_eq!(
            started(&sb),
            ["--versions".to_string(), asked("entries"), asked("bodies")]
        );
        assert_eq!(
            fs::read(handed(&sb, "bodies")).expect("it was handed something"),
            module,
            "the kept module"
        );
        // What is in the tin is the answer to `bodies`, for the kept
        // module: no unit, no typed entry, and no byte of the other
        // module's section.
        let (entry, tables) = kept(&sb);
        assert!(!has_a_unit(&entry), "the other module's code is installed");
        assert_eq!(entry.header.module, hash);
        assert_eq!(tables.module, hash);
        assert_eq!(entry.section, section);
        assert_eq!((tables.entries.len(), tables.bodies.len()), (0, 3));
        let again = sb.cig(&["cherry", "warm", "--verbose", "s.cig"]);
        assert_eq!(again.status.code(), Some(0), "{}", text(&again.stderr));
        assert_eq!(text(&again.stdout), text(&out.stdout));
        assert_eq!(
            text(&again.stderr),
            "cig-cherry lowered s.cig to another module: kept its loops alone\nbodies report\n"
        );
    }

    #[test]
    fn warm_falls_back_when_the_compiler_does_not_take_the_script() {
        let sb = Sandbox::new();
        sb.write("s.cig", TYPED);
        let section = stopping(TYPED);
        // Status 3: the compiler did not accept the text. What it wrote
        // last says why, and holds a terminal's escape.
        stand_in_with(
            &sb,
            &print(&ours()),
            "say cig-cherry: reading\nsay cig-cherry: the lowering \\x1b[2Jdeclines it\nexit 3",
            &answer_keeping(&sb, "bodies", &section),
        );
        let out = sb.cig(&["cherry", "warm", "s.cig"]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert!(
            text(&out.stdout).starts_with("warmed s.cig: 3 functions, "),
            "{}",
            text(&out.stdout)
        );
        assert_eq!(text(&out.stderr), "", "a fallback is not an error");
        assert_eq!(
            started(&sb),
            ["--versions".to_string(), asked("entries"), asked("bodies")]
        );
        assert!(!has_a_unit(&kept(&sb).0), "bodies alone");
        // With --verbose: the compiler's last line, with nothing of it
        // that a terminal would obey, then the report for the bodies.
        let again = sb.cig(&["cherry", "warm", "--verbose", "s.cig"]);
        assert_eq!(again.status.code(), Some(0), "{}", text(&again.stderr));
        assert_eq!(
            text(&again.stderr),
            "cig-cherry: the lowering [2Jdeclines it\nbodies report\n"
        );
        // A compiler that says nothing: the line says what happened.
        stand_in_with(
            &sb,
            &print(&ours()),
            "exit 3",
            &answer_keeping(&sb, "bodies", &section),
        );
        let quiet = sb.cig(&["cherry", "warm", "--verbose", "s.cig"]);
        assert_eq!(quiet.status.code(), Some(0), "{}", text(&quiet.stderr));
        assert_eq!(
            text(&quiet.stderr),
            "cig-cherry did not accept s.cig for typed entries (exit status 3)\nbodies report\n"
        );
    }

    #[test]
    fn warm_asks_bodies_when_entries_gives_nothing() {
        let sb = Sandbox::new();
        sb.write("s.cig", TYPED);
        let (module, _) = module_of(TYPED);
        let section = stopping(TYPED);
        // No typed entry and no body from `entries`, and bodies from
        // `bodies`: installed.
        stand_in_with(
            &sb,
            &print(&ours()),
            "swallow\nsay entries report",
            &answer_keeping(&sb, "bodies", &section),
        );
        let out = sb.cig(&["cherry", "warm", "--verbose", "s.cig"]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert!(
            text(&out.stdout).starts_with("warmed s.cig: 3 functions, "),
            "{}",
            text(&out.stdout)
        );
        // Nothing is said of it, with --verbose either: the report is the
        // one for what was kept.
        assert_eq!(text(&out.stderr), "bodies report\n");
        assert_eq!(
            started(&sb),
            ["--versions".to_string(), asked("entries"), asked("bodies")]
        );
        assert_eq!(
            fs::read(handed(&sb, "bodies")).expect("it was handed something"),
            module,
            "the kept module"
        );
        assert!(!has_a_unit(&kept(&sb).0), "bodies alone");
        // Nothing from either: nothing to warm, and the earlier entry
        // goes.
        let _ = fs::remove_file(sb.path().join("started"));
        stand_in_with(&sb, &print(&ours()), "swallow", "swallow");
        let out = sb.cig(&["cherry", "warm", "s.cig"]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert_eq!(
            text(&out.stdout),
            "nothing to warm in s.cig: the plan gives none of its loops native code\n"
        );
        assert_eq!(text(&out.stderr), "");
        assert_eq!(
            started(&sb),
            ["--versions".to_string(), asked("entries"), asked("bodies")]
        );
        assert_eq!(
            entries(&sb),
            Vec::<PathBuf>::new(),
            "the earlier entry is gone"
        );
    }

    #[test]
    fn warm_fails_when_the_generator_fails_on_entries() {
        let sb = Sandbox::new();
        sb.write("s.cig", TYPED);
        let (_, hash) = module_of(TYPED);
        let whole = entry_section(hash, &[1], &[2]);
        let half = sb.path().join("half.bin");
        fs::write(&half, &whole[..whole.len() / 2]).expect("writes");
        let top = sb.path().join("top.bin");
        fs::write(&top, entry_section(hash, &[0], &[2])).expect("writes");
        let pid = sb.path().join("pid");
        // A compiler whose `bodies` would give a section that warms: it
        // is never asked.
        let bodies = answer_keeping(&sb, "bodies", &stopping(TYPED));
        let cases: [(&str, String, &str); 8] = [
            (
                "its generator fails",
                "swallow\nsay fn1 entry int\nsay cranelift: no such block\nexit 4".to_string(),
                "its generator failed on the script (exit status 4): cranelift: no such block",
            ),
            (
                "it is ended by a signal",
                "die".to_string(),
                if cfg!(unix) {
                    "it was ended by signal 9"
                } else {
                    "it ended with exit status 9"
                },
            ),
            (
                "it ends with a status that is none of its own",
                "swallow\nexit 5".to_string(),
                "it ended with exit status 5",
            ),
            (
                "it prints half a section",
                format!("swallow\ngive {}", half.display()),
                "what it answered is no section: ",
            ),
            (
                "it gives the top level a typed entry",
                format!("swallow\ngive {}", top.display()),
                "entry 0 is for the top level, which nothing calls",
            ),
            (
                "it writes more than an entry holds",
                "swallow\nzeros out 70000000".to_string(),
                "it answered with more than 64 MiB, which no entry holds",
            ),
            (
                "it says it does not know the command, after it wrote more than an entry holds",
                "zeros out 70000000\nexit 2".to_string(),
                "it answered with more than 64 MiB, which no entry holds",
            ),
            (
                "it never answers",
                format!("pid {}\nsleep 600", pid.display()),
                "it did not answer in 5 seconds and was stopped",
            ),
        ];
        for (what, entries, rest) in &cases {
            let phrase = &format!(
                "{} failed on s.cig: asked for the typed entries, {rest}",
                exe(&sb)
            );
            let _ = fs::remove_file(sb.path().join("started"));
            stand_in_with(&sb, &print(&ours()), entries, &bodies);
            let started_at = std::time::Instant::now();
            let trusted = trusted_maker(&sb);
            let out = sb.cig_with(&["cherry", "warm", "s.cig"], &limit_for(entries));
            assert_failed(&sb, &out, "E2382", phrase, what);
            assert!(
                text(&out.stderr).contains(&format!(
                    "nothing of its answer is kept, and s.cig {}",
                    runs_after(&trusted, &sb)
                )),
                "{what}: {}",
                text(&out.stderr)
            );
            assert!(
                started_at.elapsed() < std::time::Duration::from_secs(30),
                "{what}: warm waited on it"
            );
            // A defect is not hidden by the fallback: the bodies were
            // never asked for.
            assert_eq!(
                started(&sb),
                ["--versions".to_string(), asked("entries")],
                "{what}"
            );
            assert!(!handed(&sb, "bodies").exists(), "{what}");
        }
        let pid = fs::read_to_string(&pid).expect("the last one started");
        assert!(
            !Path::new("/proc").join(pid.trim()).exists(),
            "the compiler was left running"
        );
        // What the compiler wrote is shown whole with --verbose.
        stand_in_with(&sb, &print(&ours()), &cases[0].1, &bodies);
        let out = sb.cig(&["cherry", "warm", "--verbose", "s.cig"]);
        assert!(
            text(&out.stderr).starts_with("fn1 entry int\ncranelift: no such block\n"),
            "{}",
            text(&out.stderr)
        );
        let phrase = format!(
            "{} failed on s.cig: asked for the typed entries, {}",
            exe(&sb),
            cases[0].2
        );
        assert_failed(&sb, &out, "E2382", &phrase, "verbose");
    }

    #[test]
    fn warms_line_counts_functions_with_a_body_or_an_entry() {
        let sb = Sandbox::new();
        sb.write("s.cig", TYPED);
        let (_, hash) = module_of(TYPED);
        let bodies = answer_keeping(&sb, "bodies", &stopping(TYPED));
        // (typed entries, bodies, the functions that have either)
        for (typed, with_body, functions) in [
            // A typed entry for `same` and a body for `sum`.
            (&[1][..], &[2][..], "2 functions"),
            // `sum` has both: it is one function.
            (&[1, 2][..], &[2][..], "2 functions"),
            (&[2][..], &[2][..], "1 function"),
            // Typed entries and no body.
            (&[1, 2][..], &[][..], "2 functions"),
        ] {
            let section = entry_section(hash, typed, with_body);
            let code_len = cig_native::Tables::parse(&section)
                .expect("parses")
                .code_len;
            stand_in_with(
                &sb,
                &print(&ours()),
                &answer_keeping(&sb, "entries", &section),
                &bodies,
            );
            let out = sb.cig(&["cherry", "warm", "s.cig"]);
            assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
            assert_eq!(
                text(&out.stdout),
                format!("warmed s.cig: {functions}, {code_len} bytes of native code\n"),
                "typed entries for {typed:?}, bodies for {with_body:?}"
            );
            assert!(has_a_unit(&kept(&sb).0));
        }
    }

    /// A site's place: `(start, end, line, column)`.
    type Place = (u32, u32, u32, u32);

    /// [`entry_section`] with `sites` for its sites: places native code
    /// could leave from, each shown as where a step budget ran out.
    fn sited_section(hash: [u8; 32], typed: &[u32], bodies: &[u32], sites: &[Place]) -> Vec<u8> {
        let mut section = cig_native::fixture::entry_section(host(), hash, typed, 0, bodies)
            .expect("a loader here");
        section.sites = sites
            .iter()
            .map(|&(start, end, line, col)| cig_native::Site {
                start,
                end,
                line,
                col,
                kind: cig_native::Exit::Budget,
                op: 0,
                left: cig_native::Ty::Null,
                right: cig_native::Ty::Null,
                in_loop: false,
            })
            .collect();
        section.to_bytes().expect("a section")
    }

    /// The fallback asks for the bodies of the kept module, and takes
    /// bodies and nothing else: an answer to `bodies` that holds a typed
    /// entry or a site is the compiler's defect, whichever way `warm`
    /// came to ask, and not a second fallback.
    #[test]
    fn warm_fails_when_the_answer_to_bodies_holds_a_typed_entry_or_a_site() {
        let sb = Sandbox::new();
        sb.write("s.cig", TYPED);
        let (_, hash) = module_of(TYPED);
        // Whole sections for the kept module, each of which `entries`
        // could have answered with.
        let one = entry_section(hash, &[1], &[2]);
        let two = entry_section(hash, &[1, 2], &[0, 2]);
        let site = sited_section(hash, &[], &[0, 1, 2], &[(30, 37, 3, 3)]);
        let another = entry_section([7; 32], &[1], &[2]);
        // Each way `warm` comes to ask for the bodies.
        let fallbacks: [(&str, String); 4] = [
            ("a compiler with no `entries`", "exit 2".to_string()),
            (
                "a compiler that does not take the text",
                "say cig-cherry: declined\nexit 3".to_string(),
            ),
            (
                "a compiler with nothing to give for the text",
                "swallow".to_string(),
            ),
            (
                "a compiler that lowered another module",
                answer_keeping(&sb, "entries", &another),
            ),
        ];
        let answers: [(&str, &[u8], &str); 3] = [
            (
                "a typed entry",
                &one,
                "its section holds 1 typed entry, and it was asked for the bodies alone",
            ),
            (
                "two typed entries",
                &two,
                "its section holds 2 typed entries, and it was asked for the bodies alone",
            ),
            (
                "a site and no typed entry",
                &site,
                "its section holds 1 site, and it was asked for the bodies alone",
            ),
        ];
        for (how, entries) in &fallbacks {
            for (held, section, rest) in &answers {
                let what = &format!("{how}, and an answer to `bodies` with {held}");
                let _ = fs::remove_file(sb.path().join("started"));
                stand_in_with(
                    &sb,
                    &print(&ours()),
                    entries,
                    &answer_keeping(&sb, "bodies", section),
                );
                let trusted = trusted_maker(&sb);
                let out = sb.cig(&["cherry", "warm", "--verbose", "s.cig"]);
                let phrase = &format!("{} failed on s.cig: {rest}", exe(&sb));
                assert_failed(&sb, &out, "E2382", phrase, what);
                assert!(
                    text(&out.stderr).contains(&format!(
                        "nothing of its answer is kept, and s.cig {}",
                        runs_after(&trusted, &sb)
                    )),
                    "{what}: {}",
                    text(&out.stderr)
                );
                // Nothing was kept, so nothing says its loops were.
                assert!(
                    !text(&out.stderr).contains("kept its loops alone"),
                    "{what}: {}",
                    text(&out.stderr)
                );
                // Asked once for each, and not again.
                assert_eq!(
                    started(&sb),
                    ["--versions".to_string(), asked("entries"), asked("bodies")],
                    "{what}"
                );
            }
        }
    }

    /// A site is where native code leaves, and its span is where an
    /// error is shown. An answer to `entries` has each site held to the
    /// text the compiler was handed: it ends inside the text, on a line
    /// the text has, at a column on that line or one past its end.
    #[test]
    fn warm_fails_when_a_site_is_no_place_in_the_script() {
        let sb = Sandbox::new();
        sb.write("s.cig", TYPED);
        let (_, hash) = module_of(TYPED);
        let len = TYPED.len() as u32;
        let lines = TYPED.split('\n').count() as u32;
        assert_eq!(lines, 12);
        // The first line is 9 characters in 12 bytes; the third is
        // `  snuff x`, and its `snuff x` is bytes 30 to 37; the last is
        // 25 characters and ends the text.
        assert_eq!(TYPED.lines().next().map(str::len), Some(12));
        assert_eq!(TYPED.get(30..37), Some("snuff x"));
        let bodies = answer_keeping(&sb, "bodies", &stopping(TYPED));
        // (start, end, line, column), then what is said of it.
        let cases: [(&str, Place, String); 6] = [
            (
                "a site moved past the text's end",
                (len, len + 1, lines, 26),
                format!(
                    "site 1 ends at byte {}, and the script has {len} bytes",
                    len + 1
                ),
            ),
            (
                "a site far past the text's end",
                (4_000_000_000, 4_000_000_000, 3, 3),
                format!("site 1 ends at byte 4000000000, and the script has {len} bytes"),
            ),
            (
                "a column of four thousand million",
                (30, 37, 3, 4_000_000_000),
                "site 1 is at column 4000000000 of line 3, which has 9 characters".to_string(),
            ),
            (
                "a column two past its line's end",
                (30, 37, 3, 11),
                "site 1 is at column 11 of line 3, which has 9 characters".to_string(),
            ),
            (
                "a column counted in bytes on a line of longer characters",
                (0, 1, 1, 13),
                "site 1 is at column 13 of line 1, which has 9 characters".to_string(),
            ),
            (
                "a line after the last",
                (30, 37, lines + 1, 1),
                format!(
                    "site 1 is on line {}, and the script has {lines} lines",
                    lines + 1
                ),
            ),
        ];
        for (what, wild, rest) in &cases {
            // A site at a real place first: the one refused is named.
            let section = sited_section(hash, &[1], &[2], &[(30, 37, 3, 3), *wild]);
            let _ = fs::remove_file(sb.path().join("started"));
            stand_in_with(
                &sb,
                &print(&ours()),
                &answer_keeping(&sb, "entries", &section),
                &bodies,
            );
            let out = sb.cig(&["cherry", "warm", "s.cig"]);
            let phrase = &format!(
                "{} failed on s.cig: asked for the typed entries, {rest}",
                exe(&sb)
            );
            assert_failed(&sb, &out, "E2382", phrase, what);
            // A defect, not a fallback: the bodies were never asked for.
            assert_eq!(
                started(&sb),
                ["--versions".to_string(), asked("entries")],
                "{what}"
            );
        }
        // Places in the text are taken: the start of `snuff`; the place
        // one past a line's last character, counted in characters; the
        // last line's end, which is the text's; a place with no line and
        // no column; and a span that counts its bytes from the start of
        // a `${...}` it lies in while its line and column are the
        // file's, so that they are not those of its first byte.
        let places = [
            (30, 37, 3, 3),
            (11, 12, 1, 10),
            (len, len, lines, 26),
            (0, 0, 0, 0),
            (2, 7, lines, 8),
        ];
        let section = sited_section(hash, &[1], &[2], &places);
        stand_in_with(
            &sb,
            &print(&ours()),
            &answer_keeping(&sb, "entries", &section),
            &bodies,
        );
        let out = sb.cig(&["cherry", "warm", "s.cig"]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert!(
            text(&out.stdout).starts_with("warmed s.cig: 2 functions, "),
            "{}",
            text(&out.stdout)
        );
        let (entry, tables) = kept(&sb);
        assert!(has_a_unit(&entry));
        assert_eq!(tables.sites.len(), places.len());
    }

    // ----- `--profile`: a profile the user names --------------------------

    /// What `cig __feedback --profile` writes for a run of `source`: the
    /// profile of its module, in its canonical bytes. Recorded in a
    /// sandbox of its own, so the one a test warms in holds no run.
    fn recorded(source: &str) -> Vec<u8> {
        let sb = Sandbox::new();
        sb.write("s.cig", source);
        let out = sb.cig(&["__feedback", "--profile", "s.cigprof", "s.cig"]);
        assert!(out.status.success(), "{}", text(&out.stderr));
        let bytes = fs::read(sb.path().join("s.cigprof")).expect("the profile");
        let profile = cig_native::profile::Profile::from_bytes(&bytes).expect("a profile");
        assert_eq!(
            profile.module,
            module_of(source).1,
            "of the script's module"
        );
        assert!(!profile.functions.is_empty(), "the run recorded something");
        bytes
    }

    /// The shell of a compiler that takes a profile as `cig-cherry` does:
    /// it keeps standard input whole in `<name>.in`, and where its command
    /// line holds `--profile <N>` keeps the last N bytes in
    /// `<name>.profile` and what is before them in `<name>.before`.
    /// Without the option all of it is `<name>.before` and there is no
    /// `<name>.profile`. The last N bytes have to be the file
    /// `expected.cigprof` the test wrote, or it refuses as the compiler
    /// refuses a profile (status 3). Then it prints `section` and reports
    /// one line, `<name> report`.
    fn framed(sb: &Sandbox, name: &str, section: &[u8]) -> String {
        let at = |end: &str| {
            sb.path()
                .join(format!("{name}.{end}"))
                .display()
                .to_string()
        };
        let file = at("bin");
        fs::write(&file, section).expect("writes");
        format!(
            "frame {all}\t{before}\t{profile}\t{expected}\ngive {file}\nsay {name} report",
            all = at("in"),
            before = at("before"),
            profile = at("profile"),
            expected = sb.path().join("expected.cigprof").display(),
        )
    }

    /// What [`framed`]'s compiler took for `name`: what came before the
    /// profile, and the profile, when it was handed one.
    fn taken(sb: &Sandbox, name: &str) -> (Vec<u8>, Option<Vec<u8>>) {
        let at = |end: &str| sb.path().join(format!("{name}.{end}"));
        (
            fs::read(at("before")).expect("it was handed something"),
            fs::read(at("profile")).ok(),
        )
    }

    /// [`asked`], with a profile of `len` bytes handed over.
    fn asked_with(command: &str, len: usize) -> String {
        format!("{} --profile {len}", asked(command))
    }

    /// The bytes of the one entry in the tin.
    fn kept_bytes(sb: &Sandbox) -> Vec<u8> {
        let files = entries(sb);
        assert_eq!(files.len(), 1, "one entry a module: {files:?}");
        fs::read(&files[0]).expect("the entry")
    }

    /// `cig cherry warm --profile`: the profile goes to the compiler
    /// after the module, with its count on the command line; the entry's
    /// header names the hash of those bytes; and a run of the warmed
    /// script loads the entry and gives what the run with no entry gives.
    #[test]
    fn warm_with_a_profile_hands_it_over_and_the_entry_names_its_hash() {
        let sb = Sandbox::new();
        sb.write("s.cig", SCRIPT);
        let (module, hash) = module_of(SCRIPT);
        let profile = recorded(SCRIPT);
        fs::write(sb.path().join("s.cigprof"), &profile).expect("writes");
        fs::write(sb.path().join("expected.cigprof"), &profile).expect("writes");
        let section = stopping(SCRIPT);
        let code_len = cig_native::Tables::parse(&section)
            .expect("parses")
            .code_len;
        // A compiler with no `entries`: it answers that with status 2,
        // and is asked for the bodies with the same profile.
        stand_in(&sb, &print(&ours()), &framed(&sb, "bodies", &section));
        let out = sb.cig(&["cherry", "warm", "--profile", "s.cigprof", "s.cig"]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert_eq!(
            text(&out.stdout),
            format!("warmed s.cig: 2 functions, {code_len} bytes of native code\n")
        );
        assert_eq!(text(&out.stderr), "", "the report is for --verbose");
        assert_eq!(
            started(&sb),
            [
                "--versions".to_string(),
                asked_with("entries", profile.len()),
                asked_with("bodies", profile.len()),
            ]
        );
        // What it was handed: the kept module, as before, and then the
        // profile's file, byte for byte.
        let (before, last) = taken(&sb, "bodies");
        assert_eq!(before, module, "the module, and nothing of the profile");
        assert_eq!(last.as_deref(), Some(&profile[..]), "the profile");
        // The entry says which profile: the BLAKE3 of the bytes handed
        // over. The rest of it is what the compiler gave.
        let (entry, _) = kept(&sb);
        assert_eq!(entry.header.profile, *blake3::hash(&profile).as_bytes());
        assert_ne!(entry.header.profile, cig_native::cache::NO_PROFILE);
        assert_eq!(entry.header.module, hash);
        assert_eq!(entry.section, section);
        // Nothing of the script ran to get there.
        assert_eq!(runs(&sb), Vec::<PathBuf>::new());
        // A run of the warmed script loads the entry, and gives what the
        // run with no entry gives: the same script in a tin that was
        // never warmed, from its kept module, and on the tree-walker.
        let stats = sb.path().join("native-stats");
        let stats_var = [("CIG_INTERNAL_NATIVE_STATS", stats.to_str().expect("utf-8"))];
        let warmed = sb.cig_with(&["run", "s.cig"], &stats_var);
        let cold = Sandbox::new();
        cold.write("s.cig", SCRIPT);
        let lowered = cold.cig(&["__lower", "s.cig"]);
        assert!(lowered.status.success(), "{}", text(&lowered.stderr));
        let cold_stats = cold.path().join("native-stats");
        let cold_run = cold.cig_with(
            &["run", "s.cig"],
            &[(
                "CIG_INTERNAL_NATIVE_STATS",
                cold_stats.to_str().expect("utf-8"),
            )],
        );
        let tree = sb.cig(&["run", "--engine", "tree", "s.cig"]);
        assert_eq!(warmed.status.code(), Some(0), "{}", text(&warmed.stderr));
        assert_eq!(text(&warmed.stdout), "45\n");
        for (what, other) in [("cold", &cold_run), ("the tree-walker", &tree)] {
            assert_eq!(warmed.status.code(), other.status.code(), "{what}");
            assert_eq!(text(&warmed.stdout), text(&other.stdout), "{what}");
            assert_eq!(text(&warmed.stderr), text(&other.stderr), "{what}");
        }
        let line = fs::read_to_string(&stats).expect("the warmed run found its entry");
        assert!(
            line.starts_with("attached=2 loaded=yes "),
            "the run did not load the entry: {line}"
        );
        assert!(!cold_stats.exists(), "the cold run found an entry");
        // With --verbose the report is the compiler's, as without a
        // profile, and the entry is the same entry again.
        let first = kept_bytes(&sb);
        let again = sb.cig(&[
            "cherry",
            "warm",
            "--verbose",
            "--profile",
            "s.cigprof",
            "s.cig",
        ]);
        assert_eq!(again.status.code(), Some(0), "{}", text(&again.stderr));
        assert_eq!(text(&again.stdout), text(&out.stdout));
        assert_eq!(
            text(&again.stderr),
            "the compiler was handed the profile s.cigprof\nthis cig-cherry has no typed entries: kept its loops alone\nbodies report\n"
        );
        assert_eq!(kept_bytes(&sb), first, "one profile, one entry");
    }

    /// A compiler with `entries` is handed the profile after the script's
    /// text, and is not asked for the bodies. One that does not take the
    /// text with that profile (status 3) is asked for the bodies, with
    /// the profile after the module.
    #[test]
    fn warm_hands_the_profile_to_entries_after_the_text() {
        let sb = Sandbox::new();
        sb.write("s.cig", TYPED);
        let (module, hash) = module_of(TYPED);
        let profile = recorded(TYPED);
        fs::write(sb.path().join("s.cigprof"), &profile).expect("writes");
        fs::write(sb.path().join("expected.cigprof"), &profile).expect("writes");
        let section = entry_section(hash, &[1], &[2]);
        stand_in_with(
            &sb,
            &print(&ours()),
            &framed(&sb, "entries", &section),
            &framed(&sb, "bodies", &stopping(TYPED)),
        );
        let out = sb.cig(&["cherry", "warm", "--profile", "s.cigprof", "s.cig"]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert_eq!(text(&out.stderr), "");
        assert_eq!(
            started(&sb),
            [
                "--versions".to_string(),
                asked_with("entries", profile.len())
            ]
        );
        let (before, last) = taken(&sb, "entries");
        assert_eq!(before, TYPED.as_bytes(), "the script's text, as it is");
        assert_eq!(last.as_deref(), Some(&profile[..]), "the profile");
        let (entry, tables) = kept(&sb);
        assert!(has_a_unit(&entry), "the typed entries were kept");
        assert_eq!(entry.header.profile, *blake3::hash(&profile).as_bytes());
        assert_eq!(entry.section, section);
        assert_eq!((tables.entries.len(), tables.bodies.len()), (1, 1));

        // The same compiler, refusing the text with the profile: the
        // bodies, with the profile after the module, and the entry still
        // names the profile.
        let _ = fs::remove_file(sb.path().join("started"));
        stand_in_with(
            &sb,
            &print(&ours()),
            "swallow\nsay the profile is of another module: it names aa, and the module the script lowers to is bb\nexit 3",
            &framed(&sb, "bodies", &stopping(TYPED)),
        );
        let out = sb.cig(&[
            "cherry",
            "warm",
            "--verbose",
            "--profile",
            "s.cigprof",
            "s.cig",
        ]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert_eq!(
            text(&out.stderr),
            "the compiler was handed the profile s.cigprof\nthe profile is of another module: it names aa, and the module the script lowers to is bb\nbodies report\n"
        );
        assert_eq!(
            started(&sb),
            [
                "--versions".to_string(),
                asked_with("entries", profile.len()),
                asked_with("bodies", profile.len()),
            ]
        );
        let (before, last) = taken(&sb, "bodies");
        assert_eq!(before, module, "the kept module");
        assert_eq!(last.as_deref(), Some(&profile[..]), "the profile");
        let (entry, _) = kept(&sb);
        assert!(!has_a_unit(&entry), "bodies alone");
        assert_eq!(entry.header.profile, *blake3::hash(&profile).as_bytes());
    }

    /// A compiler that lists its back ends is asked with the one that is
    /// chosen, by the flag before the environment before the setting, and the
    /// entry names that one's generator. Its maker is its file's, whichever
    /// made the code. A name it does not list compiles nothing.
    #[test]
    fn a_back_end_is_chosen_and_the_entry_names_it() {
        let sb = Sandbox::new();
        sb.write("s.cig", SCRIPT);
        let section = stopping(SCRIPT);
        let lists = format!(
            "{}\nbackend first stand-in-1\nbackend second stand-in-2",
            ours()
        );
        stand_in(&sb, &print(&lists), &answer(&sb, &section));
        let warm = |args: &[&str], envs: &[(&str, &str)]| {
            let _ = fs::remove_file(sb.path().join("started"));
            let all = [&["cherry", "warm", "s.cig"], args].concat();
            let out = sb.cig_with(&all, envs);
            let asked = started(&sb)
                .into_iter()
                .filter(|line| line.starts_with("bodies"));
            let asked: Vec<String> = asked.collect();
            (out.status.code(), text(&out.stderr), asked)
        };
        let made_by = || {
            let (entry, _) = kept(&sb);
            (entry.header.versions.generator.clone(), entry.header.maker)
        };
        let plain = format!("bodies --arch {} --report", machine());
        let second = format!("{plain} --backend second");
        let (code, _, asked) = warm(&[], &[]);
        assert_eq!((code, asked), (Some(0), vec![plain.clone()]));
        let (generator, maker) = made_by();
        assert_eq!(generator, "stand-in-1");

        let (code, _, asked) = warm(&["--backend", "second"], &[]);
        assert_eq!((code, asked), (Some(0), vec![second.clone()]));
        assert_eq!(made_by(), ("stand-in-2".to_string(), maker));

        // From the environment, and the flag over it.
        let env = [("CIG_BACKEND", "second")];
        let (code, _, asked) = warm(&[], &env);
        assert_eq!((code, asked), (Some(0), vec![second.clone()]));
        let (code, _, asked) = warm(&["--backend", "auto"], &env);
        assert_eq!((code, asked), (Some(0), vec![plain.clone()]));
        assert_eq!(made_by().0, "stand-in-1");

        // From the setting, and one run's choice over it.
        let out = sb.cig(&["config", "backend", "second"]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        let first = format!("{plain} --backend first");
        let (code, _, asked) = warm(&[], &[("CIG_BACKEND", "first")]);
        assert_eq!((code, asked), (Some(0), vec![first]));
        assert_eq!(made_by().0, "stand-in-1");
        let (code, _, asked) = warm(&[], &[]);
        assert_eq!((code, asked), (Some(0), vec![second]));
        let out = sb.cig(&["config", "backend", "../x"]);
        assert_eq!(out.status.code(), Some(3), "{}", text(&out.stderr));

        // One it does not have: nothing is compiled, and what is kept stays.
        let (code, said, asked) = warm(&["--backend", "third"], &[]);
        assert_eq!((code, asked), (Some(1), Vec::new()));
        assert!(
            said.contains("has no back end `third`: it has first and second; nothing was compiled"),
            "{said}"
        );
        assert_eq!(made_by(), ("stand-in-2".to_string(), maker));
    }

    /// cig's own back end was `own` before it had a name, and is `flint`.
    /// The old name is an error wherever it is given, with the new one and
    /// what to type, and no compiler is started; also where the compiler
    /// there still lists it. The flag counts before the environment, and
    /// that before the setting, as for any other name.
    #[test]
    fn a_back_end_asked_for_by_its_old_name_is_refused_with_the_new_one() {
        let sb = Sandbox::new();
        sb.write("s.cig", SCRIPT);
        let section = stopping(SCRIPT);
        let lists = format!(
            "{}\nbackend own stand-in-1\nbackend flint stand-in-2",
            ours()
        );
        stand_in(&sb, &print(&lists), &answer(&sb, &section));
        let asks = |args: &[&str], envs: &[(&str, &str)]| {
            let _ = fs::remove_file(sb.path().join("started"));
            let out = sb.cig_with(args, envs);
            (out.status.code(), text(&out.stderr), started(&sb).len())
        };
        let refused = |args: &[&str], envs: &[(&str, &str)], instead: &str| {
            let (code, said, started) = asks(args, envs);
            assert_eq!((code, started), (Some(3), 0), "{args:?}: {said}");
            assert!(
                said.contains("error[E800 usage]: the back end `own` is called `flint` now")
                    && said.contains(instead),
                "{args:?}: {said}"
            );
        };
        let warm = ["cherry", "warm", "s.cig"];
        let by_flag = ["cherry", "warm", "s.cig", "--backend", "own"];
        refused(&by_flag, &[], "type --backend flint");
        refused(&warm, &[("CIG_BACKEND", "own")], "set CIG_BACKEND=flint");
        refused(
            &["config", "backend", "own"],
            &[],
            "cig config backend flint",
        );
        // A setting written before the name was.
        fs::create_dir_all(sb.home()).expect("a home");
        fs::write(sb.home().join("config"), "backend = \"own\"\n").expect("the setting");
        refused(&warm, &[], "cig config backend flint");
        refused(&["cherry", "why", "s.cig"], &[], "cig config backend flint");
        // A run goes on, asks nobody, and leaves it to `cig doctor` to say.
        let (code, said, started) = asks(&["run", "s.cig"], &[]);
        assert_eq!((code, started), (Some(0), 0), "{said}");
        let doctor = sb.cig(&["__doctor"]);
        let said = text(&doctor.stdout) + &text(&doctor.stderr);
        assert!(
            said.contains("no run has its script compiled")
                && said.contains("cig config backend flint"),
            "{said}"
        );
        // What is said beside it counts first, and the new name is one.
        let env = [("CIG_BACKEND", "flint")];
        assert_eq!(asks(&warm, &env).0, Some(0));
        assert_eq!(
            asks(&["cherry", "warm", "s.cig", "--backend", "flint"], &[]).0,
            Some(0)
        );
        let out = sb.cig(&["config", "backend", "flint"]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert_eq!(asks(&warm, &[]).0, Some(0));
        assert_eq!(kept(&sb).0.header.versions.generator, "stand-in-2");
    }

    /// With no `--profile`, `warm` asks what it asked before there was
    /// one and hands over what it handed over, and the entry's header
    /// says it was built from no profile: 32 zeros. The section is the
    /// one the compiler gave, and the entry differs from the same
    /// script's entry from a profile in the header's field and MAC alone.
    #[test]
    fn warm_without_a_profile_asks_as_before_and_the_entry_says_none() {
        let sb = Sandbox::new();
        sb.write("s.cig", SCRIPT);
        let (module, hash) = module_of(SCRIPT);
        let section = stopping(SCRIPT);
        stand_in(&sb, &print(&ours()), &framed(&sb, "bodies", &section));
        let out = sb.cig(&["cherry", "warm", "s.cig"]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        // The command lines of before, with nothing after `--report`.
        assert_eq!(
            started(&sb),
            [
                "--versions".to_string(),
                format!("entries --arch {} --report", machine()),
                format!("bodies --arch {} --report", machine()),
            ]
        );
        // Standard input is the module and nothing else.
        assert_eq!(
            fs::read(sb.path().join("bodies.in")).expect("it was handed something"),
            module
        );
        assert_eq!(taken(&sb, "bodies"), (module.clone(), None));
        let none = kept_bytes(&sb);
        let (entry, _) = cig_native::cache::Entry::parse(&none).expect("an entry");
        assert_eq!(entry.header.profile, cig_native::cache::NO_PROFILE);
        assert_eq!(entry.header.profile, [0u8; 32]);
        assert_eq!(entry.header.module, hash);
        assert_eq!(
            entry.section, section,
            "the section as the compiler gave it"
        );
        assert_eq!(
            none[8..12],
            cig_native::cache::FORMAT.to_le_bytes(),
            "this cig's format"
        );

        // The same script warmed from a profile, by the same compiler
        // giving the same section: the same entry but for the 32 bytes
        // that say which profile, and the header's MAC, which covers them.
        let profile = recorded(SCRIPT);
        fs::write(sb.path().join("s.cigprof"), &profile).expect("writes");
        fs::write(sb.path().join("expected.cigprof"), &profile).expect("writes");
        let out = sb.cig(&["cherry", "warm", "--profile", "s.cigprof", "s.cig"]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        let with = kept_bytes(&sb);
        assert_eq!(with.len(), none.len());
        let head = cig_native::cache::HEAD_LEN;
        // The profile's field, before the maker's, which is the same in
        // both: one compiler made them.
        let field = head - cig_native::cache::MAKER_LEN - cig_native::cache::PROFILE_LEN;
        let maker = head - cig_native::cache::MAKER_LEN;
        let differ: Vec<usize> = (0..with.len())
            .filter(|at| with[*at] != none[*at])
            .collect();
        assert!(
            differ.iter().all(|at| (field..maker).contains(at)
                || (head..cig_native::cache::HEADER_LEN).contains(at)),
            "{differ:?}"
        );
        assert!(differ.iter().any(|at| *at < maker), "the field");
        assert!(differ.iter().any(|at| *at >= head), "the header's MAC");
        // And warmed again with none, it is the first entry again, byte
        // for byte: an entry holds nothing of the profile it replaced.
        let out = sb.cig(&["cherry", "warm", "s.cig"]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert_eq!(kept_bytes(&sb), none);
    }

    /// A refusal of the profile: a usage error with the file's name and
    /// the reason, nothing on standard output, and no compiler started.
    fn assert_profile_refused(sb: &Sandbox, out: &Output, phrase: &str, what: &str) {
        let err = text(&out.stderr);
        assert_eq!(out.status.code(), Some(3), "{what}: {err}");
        assert!(err.contains("error[E800 usage]: "), "{what}: {err}");
        assert!(err.contains(phrase), "{what}: `{phrase}` is not in:\n{err}");
        assert!(
            err.contains("  = explain: cig explain E800"),
            "{what}: {err}"
        );
        assert!(err.len() < 2000, "{what}: {} bytes of message", err.len());
        assert_eq!(text(&out.stdout), "", "{what}");
        assert_eq!(started(sb), Vec::<String>::new(), "{what}: the compiler");
    }

    /// A profile of another module, a file that is no profile, one cut
    /// short, a missing file, a folder and a file past the bound each stop
    /// `warm` before any compiler is started, with nothing kept: the
    /// native cache holds no entry after, and an entry from an earlier
    /// `warm` is, byte for byte, what it was.
    #[test]
    fn warm_stops_on_a_profile_that_is_not_the_scripts_and_keeps_nothing() {
        let sb = Sandbox::new();
        sb.write("s.cig", SCRIPT);
        let (_, hash) = module_of(SCRIPT);
        let section = stopping(SCRIPT);
        let own = recorded(SCRIPT);
        // A real profile, of another script's module.
        let other = recorded(BURNING);
        let other_module = cig_native::profile::Profile::from_bytes(&other)
            .expect("a profile")
            .module;
        assert_ne!(other_module, hash);
        fs::write(sb.path().join("other.cigprof"), &other).expect("writes");
        fs::write(sb.path().join("text.cigprof"), "not a profile\n").expect("writes");
        fs::write(sb.path().join("empty.cigprof"), "").expect("writes");
        fs::write(sb.path().join("cut.cigprof"), &own[..own.len() - 1]).expect("writes");
        let mut longer = own.clone();
        longer.push(0);
        fs::write(sb.path().join("longer.cigprof"), &longer).expect("writes");
        fs::create_dir(sb.path().join("folder.cigprof")).expect("a folder");
        // One byte past the most `warm` reads of a profile, none of them
        // on the disk.
        let most = 64 * 1024 * 1024;
        fs::File::create(sb.path().join("large.cigprof"))
            .and_then(|f| f.set_len(most + 1))
            .expect("a sparse file");
        let another = format!(
            "other.cigprof is a profile of another module: it names {}, and the module of s.cig is {}",
            hex(&other_module),
            hex(&hash)
        );
        // The reason is the system's, in its own words.
        let missing = format!(
            "cannot read the profile nope.cigprof: {}",
            std::io::Error::from_raw_os_error(2)
        );
        let cases: [(&str, &str, &str); 7] = [
            ("another module's", "other.cigprof", &another),
            (
                "no profile",
                "text.cigprof",
                "text.cigprof is not a profile: it does not start as a profile does, at byte 0",
            ),
            ("empty", "empty.cigprof", "empty.cigprof is not a profile: "),
            ("cut short", "cut.cigprof", "cut.cigprof is not a profile: "),
            (
                "a byte too long",
                "longer.cigprof",
                "longer.cigprof is not a profile: ",
            ),
            ("missing", "nope.cigprof", &missing),
            (
                "past the bound",
                "large.cigprof",
                "cannot read the profile large.cigprof: it is larger than 64 MiB",
            ),
        ];
        stand_in(&sb, &print(&ours()), &answer(&sb, &section));
        // In a tin with nothing in it: nothing is kept.
        for (what, file, phrase) in &cases {
            let out = sb.cig(&["cherry", "warm", "--profile", file, "s.cig"]);
            assert_profile_refused(&sb, &out, phrase, what);
            assert_eq!(entries(&sb), Vec::<PathBuf>::new(), "{what}");
        }
        let folder = sb.cig(&["cherry", "warm", "--profile", "folder.cigprof", "s.cig"]);
        assert_profile_refused(
            &sb,
            &folder,
            "cannot read the profile folder.cigprof: ",
            "a folder",
        );
        // A FIFO with no writer, and a device: each is refused at once as
        // no regular file, before a byte is read. A cig that waited in
        // `open` would hold this test, so a writer comes after ten seconds
        // to let it go on; the refusal it then gives is not this one.
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            use std::sync::atomic::{AtomicBool, Ordering};
            use std::sync::Arc;
            let fifo = sb.path().join("fifo.cigprof");
            let made = Command::new("mkfifo")
                .arg(&fifo)
                .status()
                .expect("mkfifo runs");
            assert!(made.success(), "mkfifo");
            let done = Arc::new(AtomicBool::new(false));
            let watch = {
                let (done, fifo) = (Arc::clone(&done), fifo.clone());
                std::thread::spawn(move || {
                    let started = std::time::Instant::now();
                    while !done.load(Ordering::SeqCst) {
                        if started.elapsed() > std::time::Duration::from_secs(10) {
                            let _ = fs::OpenOptions::new()
                                .write(true)
                                .custom_flags(libc::O_NONBLOCK)
                                .open(&fifo);
                        }
                        std::thread::sleep(std::time::Duration::from_millis(50));
                    }
                })
            };
            let out = sb.cig(&["cherry", "warm", "--profile", "fifo.cigprof", "s.cig"]);
            done.store(true, Ordering::SeqCst);
            watch.join().expect("the watch ends");
            assert_profile_refused(
                &sb,
                &out,
                "cannot read the profile fifo.cigprof: it is not a regular file",
                "a FIFO with no writer",
            );
            let device = sb.cig(&["cherry", "warm", "--profile", "/dev/zero", "s.cig"]);
            assert_profile_refused(
                &sb,
                &device,
                "cannot read the profile /dev/zero: it is not a regular file",
                "a device",
            );
        }
        // A file that could not be read, or is no profile, stops `warm`
        // before the script's module is kept: the tin is not so much as
        // made. (A profile of another module is known only once the
        // module is.)
        let fresh = Sandbox::new();
        fresh.write("s.cig", SCRIPT);
        fs::write(fresh.path().join("text.cigprof"), "not a profile\n").expect("writes");
        for file in ["text.cigprof", "nope.cigprof"] {
            let out = fresh.cig(&["cherry", "warm", "--profile", file, "s.cig"]);
            assert_eq!(out.status.code(), Some(3), "{file}");
            assert!(
                !fresh.home().join("tin").exists(),
                "{file}: the tin was made"
            );
        }
        // In a tin that holds an entry from an earlier `warm`: it stays,
        // as it was, and a run still loads it.
        let out = sb.cig(&["cherry", "warm", "s.cig"]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        let earlier = kept_bytes(&sb);
        let _ = fs::remove_file(sb.path().join("started"));
        for (what, file, phrase) in &cases {
            let out = sb.cig(&["cherry", "warm", "--profile", file, "s.cig"]);
            assert_profile_refused(&sb, &out, phrase, what);
            assert_eq!(kept_bytes(&sb), earlier, "{what}: the earlier entry");
        }
        // The script's own profile is taken by the same command.
        fs::write(sb.path().join("s.cigprof"), &own).expect("writes");
        let out = sb.cig(&["cherry", "warm", "--profile", "s.cigprof", "s.cig"]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        let (entry, _) = kept(&sb);
        assert_eq!(entry.header.profile, *blake3::hash(&own).as_bytes());
        // A script that does not check is said first, as without a
        // profile: its errors, and nothing about the file.
        sb.write("bad.cig", "exhale nope\n");
        let out = sb.cig(&["cherry", "warm", "--profile", "nope.cigprof", "bad.cig"]);
        assert_eq!(out.status.code(), Some(2), "{}", text(&out.stderr));
        assert!(!text(&out.stderr).contains("nope.cigprof"));
    }

    /// Lowercase hex, as a message writes a hash.
    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// A compiler from before `--profile` refuses any command line that
    /// holds it (status 2, usage). `warm` says that the compiler takes no
    /// profile, by name, and not that it failed on the script; nothing is
    /// kept; and the same compiler warms the script without the option.
    #[test]
    fn warm_says_a_compiler_that_refuses_the_option_takes_no_profile() {
        let sb = Sandbox::new();
        sb.write("s.cig", SCRIPT);
        let profile = recorded(SCRIPT);
        fs::write(sb.path().join("s.cigprof"), &profile).expect("writes");
        let section = stopping(SCRIPT);
        // What such a compiler does with a command line: any argument it
        // does not know is a usage error, said on standard error.
        let old = |then: &str| {
            format!(
                "with-profile\nsay cig-cherry: reading\nsay cig-cherry: `{{1}}` takes no `--profile` (see `cig-cherry --help`)\nexit 2\nend\n{then}"
            )
        };
        let phrase = format!(
            "{} takes no profile: asked for the bodies of s.cig with `--profile`, it did not take its command line (exit status 2): cig-cherry: `bodies` takes no `--profile` (see `cig-cherry --help`)",
            exe(&sb)
        );
        // One from before `entries` too, and one that has `entries`.
        for (what, entries) in [
            ("no entries", "exit 2".to_string()),
            ("entries", old(&answer(&sb, &section))),
        ] {
            let _ = fs::remove_file(sb.path().join("started"));
            stand_in_with(&sb, &print(&ours()), &entries, &old(&answer(&sb, &section)));
            let trusted = trusted_maker(&sb);
            let out = sb.cig(&["cherry", "warm", "--profile", "s.cigprof", "s.cig"]);
            assert_failed(&sb, &out, "E2382", &phrase, what);
            let err = text(&out.stderr);
            assert!(
                !err.contains("failed on s.cig"),
                "{what}: said as a failure on the script:\n{err}"
            );
            assert!(
                err.contains(&format!(
                    "or warm s.cig without `--profile`; nothing was compiled, and s.cig {}",
                    runs_after(&trusted, &sb)
                )),
                "{what}: {err}"
            );
            // Both questions were put with the profile; the answer to the
            // second is what says the option is not taken.
            assert_eq!(
                started(&sb),
                [
                    "--versions".to_string(),
                    asked_with("entries", profile.len()),
                    asked_with("bodies", profile.len()),
                ],
                "{what}"
            );
        }
        // With --verbose, all the compiler wrote, before the message.
        let out = sb.cig(&[
            "cherry",
            "warm",
            "--verbose",
            "--profile",
            "s.cigprof",
            "s.cig",
        ]);
        assert!(
            text(&out.stderr).starts_with(
                "cig-cherry: reading\ncig-cherry: `bodies` takes no `--profile` (see `cig-cherry --help`)\n"
            ),
            "{}",
            text(&out.stderr)
        );
        assert_failed(&sb, &out, "E2382", &phrase, "verbose");
        // The same compiler, asked without the option: the script is
        // warmed, from no profile.
        let out = sb.cig(&["cherry", "warm", "s.cig"]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        let (entry, _) = kept(&sb);
        assert_eq!(entry.header.profile, cig_native::cache::NO_PROFILE);
        // And with it again: the message, and the entry that was there
        // stays as it was.
        let earlier = kept_bytes(&sb);
        let out = sb.cig(&["cherry", "warm", "--profile", "s.cigprof", "s.cig"]);
        assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
        assert!(text(&out.stderr).contains(&phrase), "{}", text(&out.stderr));
        assert_eq!(kept_bytes(&sb), earlier);
        // A compiler that takes the option and refuses the profile
        // (status 3) is another thing, and is said as what it is.
        stand_in(
            &sb,
            &print(&ours()),
            "swallow\nsay the profile is of another module: it names aa, and the module on standard input is bb\nexit 3",
        );
        let out = sb.cig(&["cherry", "warm", "--profile", "s.cigprof", "s.cig"]);
        assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
        let err = text(&out.stderr);
        assert!(
            err.contains(&format!(
                "{} failed on s.cig: it did not accept the module with the profile (exit status 3): the profile is of another module: it names aa, and the module on standard input is bb",
                exe(&sb)
            )),
            "{err}"
        );
        assert!(!err.contains("takes no profile"), "{err}");
        assert_eq!(kept_bytes(&sb), earlier);
    }

    // ----- which compiler made an entry, and the one this cig trusts --------

    /// [`SCRIPT`] with another start: another module, and what it prints.
    const SECOND: &str =
        "pull sum(n) {\n  roll t = 1\n  for i in 0..n {\n    t += i\n  }\n  snuff t\n}\nexhale sum(10)\n";

    /// And a third.
    const THIRD: &str =
        "pull sum(n) {\n  roll t = 2\n  for i in 0..n {\n    t += i\n  }\n  snuff t\n}\nexhale sum(10)\n";

    /// What a run writes of an entry it found and did not use.
    const NOT_USED: &str =
        "attached=0 loaded=no entered=0 steps=0 refused=0 entries=0 unit=no closed=0\n";

    /// `cig run <script>` on the default engine: what it printed, and
    /// the line it wrote of the entry it found (`None` where it found
    /// none).
    fn run_of(sb: &Sandbox, script: &str) -> (String, Option<String>) {
        let stats = sb.path().join("native-stats");
        let _ = fs::remove_file(&stats);
        let run = sb.cig_with(
            &["run", script],
            &[("CIG_INTERNAL_NATIVE_STATS", stats.to_str().expect("utf-8"))],
        );
        assert_eq!(run.status.code(), Some(0), "{}", text(&run.stderr));
        assert_eq!(text(&run.stderr), "");
        (text(&run.stdout), fs::read_to_string(&stats).ok())
    }

    /// Whether a run's line says it loaded its entry: a body for each of
    /// the two functions these scripts have.
    fn loaded(line: &Option<String>) -> bool {
        line.as_deref()
            .is_some_and(|line| line.starts_with("attached=2 loaded=yes "))
    }

    /// `cig cherry warm <script>`, which has to install: what it wrote on
    /// standard error.
    fn warm(sb: &Sandbox, script: &str) -> String {
        let out = sb.cig(&["cherry", "warm", script]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert!(
            text(&out.stdout).starts_with(&format!("warmed {script}: 2 functions, ")),
            "{}",
            text(&out.stdout)
        );
        text(&out.stderr)
    }

    /// The shell of [`answer`], for a compiler built again: the same
    /// answer to every question, and other bytes in its file.
    fn built_again(sb: &Sandbox, section: &[u8], build: &str) -> String {
        format!("{}\n# {build}", answer(sb, section))
    }

    /// The native key's file in the sandbox's keys directory.
    fn native_key_file(sb: &Sandbox) -> PathBuf {
        fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
            for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() && !path.is_symlink() {
                    walk(&path, out);
                } else if path.file_name().is_some_and(|n| n == "native.key") {
                    out.push(path);
                }
            }
        }
        let mut found = Vec::new();
        walk(sb.path(), &mut found);
        assert_eq!(found.len(), 1, "one native key: {found:?}");
        found.remove(0)
    }

    /// Two compilers that give the same text for themselves, byte for
    /// byte, and are not the same file: what the first made is not run
    /// once the second has warmed another script. The script then prints
    /// what it prints with no native code, its entry still in the tin,
    /// and `warm` said so when the trust moved.
    #[test]
    fn an_entry_of_another_compiler_that_says_the_same_of_itself_is_not_run() {
        let sb = Sandbox::new();
        sb.write("a.cig", SCRIPT);
        sb.write("b.cig", SECOND);
        stand_in(&sb, &print(&ours()), &answer(&sb, &stopping(SCRIPT)));
        assert_eq!(warm(&sb, "a.cig"), "", "from no compiler to one");
        let (said, line) = run_of(&sb, "a.cig");
        assert_eq!(said, "45\n");
        assert!(loaded(&line), "the first compiler's entry: {line:?}");

        stand_in(
            &sb,
            &print(&ours()),
            &built_again(&sb, &stopping(SECOND), "from changed sources"),
        );
        assert_eq!(
            warm(&sb, "b.cig"),
            "note: cig-cherry has changed, so the native code of 1 other script is not used until each is warmed again\n"
        );
        assert_eq!(entries(&sb).len(), 2, "both entries are in the tin");
        let (said, line) = run_of(&sb, "a.cig");
        assert_eq!(
            line.as_deref(),
            Some(NOT_USED),
            "the first compiler's entry ran"
        );
        let cold = sb.cig(&["run", "--engine", "tree", "a.cig"]);
        assert_eq!(said, text(&cold.stdout));
        assert_eq!(said, "45\n");
        let (said, line) = run_of(&sb, "b.cig");
        assert_eq!(said, "46\n");
        assert!(loaded(&line), "the second compiler's entry: {line:?}");
        // Both said the same of themselves.
        assert_eq!(
            started(&sb).iter().filter(|l| *l == "--versions").count(),
            2
        );
    }

    /// A compiler replaced in place and not yet used: the entries the one
    /// before it made are not run, and a `warm` with the new one makes
    /// the script run warmed again.
    #[test]
    fn a_compiler_replaced_and_not_yet_used_holds_its_entries_back_until_a_warm() {
        let sb = Sandbox::new();
        sb.write("a.cig", SCRIPT);
        stand_in(&sb, &print(&ours()), &answer(&sb, &stopping(SCRIPT)));
        assert_eq!(warm(&sb, "a.cig"), "");
        assert!(loaded(&run_of(&sb, "a.cig").1));

        stand_in(
            &sb,
            &print(&ours()),
            &built_again(&sb, &stopping(SCRIPT), "with a defect fixed"),
        );
        let (said, line) = run_of(&sb, "a.cig");
        assert_eq!(said, "45\n");
        assert_eq!(line.as_deref(), Some(NOT_USED), "before any warm with it");
        // The one entry the compiler before made is this script's own:
        // no other script is left without its native code.
        assert_eq!(warm(&sb, "a.cig"), "");
        let (said, line) = run_of(&sb, "a.cig");
        assert_eq!(said, "45\n");
        assert!(loaded(&line), "after a warm with it: {line:?}");
    }

    /// A compiler taken away after it warmed a script: the entry still
    /// loads.
    #[test]
    fn a_compiler_that_is_gone_leaves_its_entries_in_use() {
        let sb = Sandbox::new();
        sb.write("a.cig", SCRIPT);
        stand_in(&sb, &print(&ours()), &answer(&sb, &stopping(SCRIPT)));
        assert_eq!(warm(&sb, "a.cig"), "");
        fs::remove_file(exe(&sb)).expect("removes the compiler");
        let (said, line) = run_of(&sb, "a.cig");
        assert_eq!(said, "45\n");
        assert!(loaded(&line), "the entry went with its compiler: {line:?}");
        // So does its whole folder, and a file put in the folder's place:
        // nothing lies where the compiler was, and none is found where
        // `warm` looks.
        fs::remove_dir_all(sb.home().join("bin")).expect("removes its folder");
        assert!(loaded(&run_of(&sb, "a.cig").1));
        fs::write(sb.home().join("bin"), "no folder").expect("writes");
        assert!(loaded(&run_of(&sb, "a.cig").1), "a path through a file");
    }

    /// The same compiler put back under another time: its entries are
    /// not run until one `warm`, of any script, has trusted it again;
    /// then they run as they lie, with no `warm` of their own.
    #[test]
    fn the_same_compiler_under_another_time_is_trusted_again_by_one_warm_of_any_script() {
        let sb = Sandbox::new();
        sb.write("a.cig", SCRIPT);
        sb.write("b.cig", SECOND);
        stand_in(&sb, &print(&ours()), &answer(&sb, &stopping(SCRIPT)));
        assert_eq!(warm(&sb, "a.cig"), "");
        assert!(loaded(&run_of(&sb, "a.cig").1));
        let entry = fs::read(&entries(&sb)[0]).expect("the entry");

        // The same bytes, written anew, an hour on.
        let exe = PathBuf::from(exe(&sb));
        let bytes = fs::read(&exe).expect("the compiler");
        let next = exe.with_extension("next");
        fs::write(&next, &bytes).expect("writes");
        runnable(&next);
        fs::OpenOptions::new()
            .write(true)
            .open(&next)
            .and_then(|f| {
                f.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(3600))
            })
            .expect("another time");
        fs::rename(&next, &exe).expect("renames");
        assert_eq!(fs::read(&exe).expect("the compiler"), bytes);
        let (said, line) = run_of(&sb, "a.cig");
        assert_eq!(said, "45\n");
        assert_eq!(
            line.as_deref(),
            Some(NOT_USED),
            "another time, not yet trusted"
        );

        // A warm of another script, by the compiler as it lies: only
        // what it answers with changes, which is not in its file.
        answer(&sb, &stopping(SECOND));
        assert_eq!(fs::read(&exe).expect("the compiler"), bytes);
        assert_eq!(
            warm(&sb, "b.cig"),
            "",
            "the same compiler: the trust did not move"
        );
        let (said, line) = run_of(&sb, "a.cig");
        assert_eq!(said, "45\n");
        assert!(loaded(&line), "with no warm of its own: {line:?}");
        let mut kept = entries(&sb);
        kept.retain(|path| fs::read(path).is_ok_and(|bytes| bytes == entry));
        assert_eq!(kept.len(), 1, "the first script's entry is the file it was");
        assert!(loaded(&run_of(&sb, "b.cig").1));
    }

    /// A native key's file cut back to its 32 bytes trusts no compiler:
    /// the entry signed under it is not run. `warm` keeps those 32 bytes
    /// and adds the compiler after them. So it does for a record cut
    /// short: the key is still its first 32 bytes. A file shorter than
    /// a key is none: `warm` stops, names the file and says what to do,
    /// and leaves it as it is.
    #[test]
    fn a_native_key_that_names_no_compiler_loads_nothing_until_warm_adds_one() {
        let sb = Sandbox::new();
        sb.write("a.cig", SCRIPT);
        stand_in(&sb, &print(&ours()), &answer(&sb, &stopping(SCRIPT)));
        assert_eq!(warm(&sb, "a.cig"), "");
        let key_file = native_key_file(&sb);
        let record = fs::read(&key_file).expect("the native key");
        let compiler = exe(&sb);
        // The key; the compiler's maker, mark and path; and then what
        // `warm` keeps of it beside those: no older mark, the hash of
        // its file, and its answer to `--versions` (the stand-in's text
        // and the line's end the shell adds).
        let whole = 32 + 68 + compiler.len() + (4 + 4 + 32 + 4) + ours().len() + 1;
        assert_eq!(record.len(), whole, "the key, then the compiler");
        assert_eq!(&record[100..100 + compiler.len()], compiler.as_bytes());
        assert!(record.ends_with(format!("{}\n", ours()).as_bytes()));
        let put = |bytes: &[u8]| {
            use std::io::Write;
            fs::OpenOptions::new()
                .write(true)
                .truncate(true)
                .open(&key_file)
                .and_then(|mut f| f.write_all(bytes))
                .expect("rewrites the key's file");
        };

        put(&record[..32]);
        let (said, line) = run_of(&sb, "a.cig");
        assert_eq!(said, "45\n");
        assert_eq!(
            line.as_deref(),
            Some(NOT_USED),
            "a key alone trusted a compiler"
        );
        assert_eq!(warm(&sb, "a.cig"), "", "from no compiler to one");
        assert_eq!(
            fs::read(&key_file).expect("the native key"),
            record,
            "the same key, and the same compiler after it"
        );
        assert!(loaded(&run_of(&sb, "a.cig").1));

        // Another key that names no compiler, one no `warm` has written
        // after: it is kept byte for byte, the compiler is added after
        // it, and the entry is signed again under it.
        let other: Vec<u8> = record[..32].iter().rev().copied().collect();
        assert_ne!(other[..], record[..32]);
        put(&other);
        assert_eq!(run_of(&sb, "a.cig").1.as_deref(), Some(NOT_USED));
        assert_eq!(warm(&sb, "a.cig"), "");
        let record = fs::read(&key_file).expect("the native key");
        assert_eq!(record[..32], other[..], "the key's bytes were replaced");
        assert_eq!(&record[100..100 + compiler.len()], compiler.as_bytes());
        assert_eq!(record.len(), whole);
        assert!(loaded(&run_of(&sb, "a.cig").1));

        // A record cut short, as a write that never finished leaves one:
        // a key that trusts no compiler, which the next `warm` writes
        // anew after the same key.
        for cut in [&record[..record.len() - 1], &record[..40]] {
            put(cut);
            assert_eq!(run_of(&sb, "a.cig").1.as_deref(), Some(NOT_USED));
            assert_eq!(warm(&sb, "a.cig"), "");
            assert_eq!(
                fs::read(&key_file).expect("the file"),
                record,
                "written anew"
            );
            assert!(loaded(&run_of(&sb, "a.cig").1));
        }
        // Shorter than a key: no key, and nothing `warm` replaces.
        put(&record[..31]);
        assert_eq!(run_of(&sb, "a.cig").1.as_deref(), Some(NOT_USED));
        let out = sb.cig(&["cherry", "warm", "a.cig"]);
        assert_eq!(out.status.code(), Some(1), "{}", text(&out.stdout));
        let err = text(&out.stderr);
        assert!(
            err.contains("native.key is not a native key cig uses (it is shorter than the 32 bytes of a key)")
                && err.contains("remove it and warm again"),
            "{err}"
        );
        assert_eq!(text(&out.stdout), "");
        assert_eq!(
            fs::read(&key_file).expect("the file"),
            record[..31],
            "it was replaced"
        );
        // Removed, as the message says: a new key, and the entry made
        // again under it.
        fs::remove_file(&key_file).expect("removes the key");
        assert_eq!(warm(&sb, "a.cig"), "");
        assert_ne!(fs::read(&key_file).expect("a new key")[..32], record[..32]);
        assert!(loaded(&run_of(&sb, "a.cig").1));
    }

    /// A compiler whose file is replaced while it runs: what answered is
    /// not known to be what `cig` read, so `warm` stops and installs
    /// nothing.
    #[test]
    fn a_compiler_replaced_while_it_ran_stops_warm_and_installs_nothing() {
        let sb = Sandbox::new();
        sb.write("a.cig", SCRIPT);
        // It answers as a compiler does, and writes another file over
        // its own before it ends.
        let rewrites = format!("{}\nrewrite-self", answer(&sb, &stopping(SCRIPT)));
        stand_in(&sb, &print(&ours()), &rewrites);
        let before = fs::read(exe(&sb)).expect("the compiler");
        let out = sb.cig(&["cherry", "warm", "a.cig"]);
        assert_ne!(
            fs::read(exe(&sb)).expect("the compiler"),
            before,
            "it rewrote itself"
        );
        assert_failed(
            &sb,
            &out,
            "E2382",
            &format!("{} was replaced while it ran on a.cig", exe(&sb)),
            "replaced while it ran",
        );
        assert!(text(&out.stderr).contains("cig cherry warm a.cig again"));
        assert_eq!(
            started(&sb),
            ["--versions".to_string(), asked("entries"), asked("bodies")]
        );
        // The run after it finds no entry, and says what it says cold.
        let (said, line) = run_of(&sb, "a.cig");
        assert_eq!((said.as_str(), line), ("45\n", None));
    }

    /// Where `warm` moves the trust to another compiler it says, once, on
    /// standard error, how many other scripts' entries the compiler
    /// before made: whether this script was warmed or had nothing to
    /// warm. The script's own entry is not counted, and a `warm` that
    /// moves nothing says nothing.
    #[test]
    fn warm_says_how_many_other_scripts_a_changed_compiler_left_unused() {
        let sb = Sandbox::new();
        for (name, source) in [("a.cig", SCRIPT), ("b.cig", SECOND), ("c.cig", THIRD)] {
            sb.write(name, source);
        }
        let note = |n: &str| {
            format!("note: cig-cherry has changed, so the native code of {n} is not used until each is warmed again\n")
        };
        // One compiler warms two scripts.
        stand_in(&sb, &print(&ours()), &answer(&sb, &stopping(SCRIPT)));
        assert_eq!(warm(&sb, "a.cig"), "");
        answer(&sb, &stopping(SECOND));
        assert_eq!(warm(&sb, "b.cig"), "");
        // Another warms a third: the two are counted.
        stand_in(
            &sb,
            &print(&ours()),
            &built_again(&sb, &stopping(THIRD), "a second build"),
        );
        assert_eq!(warm(&sb, "c.cig"), note("2 other scripts"));
        // The same compiler again moves nothing.
        answer(&sb, &stopping(SCRIPT));
        assert_eq!(warm(&sb, "a.cig"), "");
        assert!(loaded(&run_of(&sb, "a.cig").1) && loaded(&run_of(&sb, "c.cig").1));
        assert_eq!(run_of(&sb, "b.cig").1.as_deref(), Some(NOT_USED));
        // A third compiler, with nothing to give for the script it is
        // asked about: the trust moves all the same, and the two entries
        // the second made are counted; the script's own entry, which the
        // first made, is removed and is not.
        stand_in(&sb, &print(&ours()), "swallow\n# a third build");
        let out = sb.cig(&["cherry", "warm", "b.cig", "--verbose"]);
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert_eq!(
            text(&out.stdout),
            "nothing to warm in b.cig: the plan gives none of its loops native code\n"
        );
        assert_eq!(
            text(&out.stderr),
            format!(
                "{}this cig-cherry has no typed entries: kept its loops alone\n",
                note("2 other scripts")
            )
        );
        assert_eq!(entries(&sb).len(), 2);
        assert_eq!(run_of(&sb, "a.cig").1.as_deref(), Some(NOT_USED));
        // Warming one of the two with it leaves one other.
        stand_in(
            &sb,
            &print(&ours()),
            &built_again(&sb, &stopping(SCRIPT), "a fourth build"),
        );
        assert_eq!(warm(&sb, "a.cig"), "", "the third compiler made no entry");
    }

    // ----- after the review: the mark, gone and found, what is said ----------

    /// A compiler put in the trusted one's place with the same length
    /// and the same modified time, as a copy that keeps times makes it:
    /// its changed time is another, and the entries the one before made
    /// are not run.
    #[test]
    fn a_compiler_of_the_same_length_under_the_same_modified_time_is_another_file() {
        let sb = Sandbox::new();
        sb.write("a.cig", SCRIPT);
        let section = stopping(SCRIPT);
        stand_in(
            &sb,
            &print(&ours()),
            &built_again(&sb, &section, "build one"),
        );
        assert_eq!(warm(&sb, "a.cig"), "");
        assert!(loaded(&run_of(&sb, "a.cig").1));
        let exe = PathBuf::from(exe(&sb));
        let before = fs::metadata(&exe).expect("the compiler");
        let bytes = fs::read(&exe).expect("the compiler");

        stand_in(
            &sb,
            &print(&ours()),
            &built_again(&sb, &section, "build two"),
        );
        fs::OpenOptions::new()
            .write(true)
            .open(&exe)
            .and_then(|f| f.set_modified(before.modified().expect("a time")))
            .expect("the old time");
        let after = fs::metadata(&exe).expect("the compiler");
        assert_ne!(fs::read(&exe).expect("the compiler"), bytes, "other bytes");
        assert_eq!(after.len(), before.len(), "of the same length");
        assert_eq!(
            after.modified().expect("a time"),
            before.modified().expect("a time"),
            "under the same modified time"
        );
        let (said, line) = run_of(&sb, "a.cig");
        assert_eq!(said, "45\n");
        assert_eq!(line.as_deref(), Some(NOT_USED), "the old entry ran");
    }

    /// A compiler that cannot be asked about is not a compiler that is
    /// gone: with its folder closed to this user, nothing says what lies
    /// there, and the entry is not run. With the folder open again it is.
    /// A folder is closed by its mode, which is Unix's.
    #[cfg(unix)]
    #[test]
    fn a_compiler_that_cannot_be_asked_about_is_a_miss() {
        let sb = Sandbox::new();
        sb.write("a.cig", SCRIPT);
        stand_in(&sb, &print(&ours()), &answer(&sb, &stopping(SCRIPT)));
        assert_eq!(warm(&sb, "a.cig"), "");
        assert!(loaded(&run_of(&sb, "a.cig").1));
        let bin = sb.home().join("bin");
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o000)).expect("closes the folder");
        // A user who searches every folder (root) is refused nothing.
        let closed = fs::metadata(exe(&sb)).is_err();
        let line = run_of(&sb, "a.cig").1;
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).expect("opens the folder");
        match closed {
            true => assert_eq!(
                line.as_deref(),
                Some(NOT_USED),
                "it could not be asked about"
            ),
            false => eprintln!("skipped: this user searches every folder"),
        }
        assert!(loaded(&run_of(&sb, "a.cig").1), "the folder open again");
    }

    /// A compiler gone from its place and found where `warm` looks first:
    /// it is one no `warm` has accepted, and the entries the one before
    /// made are not run. A file there that is no program is no compiler,
    /// and with none to find the entries are in use.
    #[test]
    fn a_compiler_gone_from_its_place_and_found_where_warm_looks_is_a_miss() {
        let sb = Sandbox::new();
        sb.write("a.cig", SCRIPT);
        let section = stopping(SCRIPT);
        stand_in(&sb, &print(&ours()), &answer(&sb, &section));
        assert_eq!(warm(&sb, "a.cig"), "");
        assert!(loaded(&run_of(&sb, "a.cig").1));

        // Taken from the home's folder, and another put on `PATH`.
        fs::remove_file(exe(&sb)).expect("removes the compiler");
        let first = sb.path().join("path");
        stand_in_in(
            &sb,
            &first,
            &print(&ours()),
            "exit 2",
            &built_again(&sb, &section, "installed in another place"),
        );
        let (said, line) = run_of(&sb, "a.cig");
        assert_eq!(said, "45\n");
        assert_eq!(
            line.as_deref(),
            Some(NOT_USED),
            "a compiler no warm has seen"
        );
        // What `warm` would not start is no compiler: by its mode, on Unix.
        #[cfg(unix)]
        {
            let moved = first.join(EXE);
            fs::set_permissions(&moved, fs::Permissions::from_mode(0o644)).expect("chmod");
            assert!(loaded(&run_of(&sb, "a.cig").1), "a file that is no program");
            fs::set_permissions(&moved, fs::Permissions::from_mode(0o755)).expect("chmod");
        }
        assert_eq!(run_of(&sb, "a.cig").1.as_deref(), Some(NOT_USED));
        // A `warm` accepts it, and the script runs warmed again.
        assert_eq!(warm(&sb, "a.cig"), "");
        assert!(loaded(&run_of(&sb, "a.cig").1));
    }

    /// A `warm` that accepted another compiler and then failed: the trust
    /// has moved, so it says the note about the other scripts as a `warm`
    /// that succeeded does, and its hint says the script runs on the VM
    /// until it is warmed, which is so. The same failure again moves
    /// nothing, and says the script runs as it did before, which is so
    /// then.
    #[test]
    fn a_warm_that_moved_the_trust_and_then_failed_says_what_it_left() {
        let sb = Sandbox::new();
        sb.write("a.cig", SCRIPT);
        sb.write("b.cig", SECOND);
        stand_in(&sb, &print(&ours()), &answer(&sb, &stopping(SCRIPT)));
        assert_eq!(warm(&sb, "a.cig"), "");
        answer(&sb, &stopping(SECOND));
        assert_eq!(warm(&sb, "b.cig"), "");
        assert!(loaded(&run_of(&sb, "a.cig").1) && loaded(&run_of(&sb, "b.cig").1));

        // Another compiler, found first, whose generator fails.
        stand_in_in(
            &sb,
            &sb.path().join("path"),
            &print(&ours()),
            "exit 2",
            "swallow\nsay the generator fell over\nexit 4",
        );
        let out = sb.cig(&["cherry", "warm", "a.cig"]);
        let err = text(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{err}");
        assert_eq!(text(&out.stdout), "");
        assert!(
            err.starts_with("note: cig-cherry has changed, so the native code of 1 other script is not used until each is warmed again\n"),
            "{err}"
        );
        assert_eq!(
            err.matches("note: cig-cherry has changed").count(),
            1,
            "{err}"
        );
        assert!(err.contains("error[E2382 runtime]: "), "{err}");
        assert!(
            err.contains("a.cig runs on the VM until it is warmed"),
            "{err}"
        );
        assert!(!err.contains("runs as it did before"), "{err}");
        assert_eq!(run_of(&sb, "a.cig").1.as_deref(), Some(NOT_USED));
        assert_eq!(run_of(&sb, "b.cig").1.as_deref(), Some(NOT_USED));

        // Again: the same compiler is trusted already, nothing moves.
        let out = sb.cig(&["cherry", "warm", "a.cig"]);
        let err = text(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{err}");
        assert!(!err.contains("note: "), "{err}");
        assert!(err.contains("error[E2382 runtime]: "), "{err}");
        assert!(err.contains("a.cig runs as it did before"), "{err}");
    }

    /// Two `warm`s at once, each with another compiler: the one that
    /// ends last finds the trust moved under the entry it installed. It
    /// says that, and not that the entry's MACs do not hold.
    #[test]
    fn a_warm_overtaken_by_another_with_another_compiler_says_the_trust_moved() {
        let sb = Sandbox::new();
        sb.write("a.cig", SCRIPT);
        sb.write("b.cig", SECOND);
        let root = sb.path().display().to_string();
        let (a_bin, b_bin) = (sb.path().join("a.bin"), sb.path().join("b.bin"));
        fs::write(&a_bin, stopping(SCRIPT)).expect("writes");
        fs::write(&b_bin, stopping(SECOND)).expect("writes");
        // The second compiler, where the second `warm` looks first.
        let second = sb.path().join("second");
        stand_in_in(
            &sb,
            &second,
            &print(&ours()),
            "exit 2",
            &format!("swallow\ngive {}", b_bin.display()),
        );
        // The first compiler starts that second `warm` while it is asked
        // for the first script's bodies, and answers when it has ended.
        let meanwhile = [
            format!("env HOME={root}"),
            format!("env CIGSCRIPT_HOME={}", sb.home().display()),
            format!("env XDG_CONFIG_HOME={root}/xdg/config"),
            format!("env XDG_DATA_HOME={root}/xdg/data"),
            format!("env XDG_CACHE_HOME={root}/xdg/cache"),
            format!("env XDG_STATE_HOME={root}/xdg/state"),
            format!("env PATH={}", second.display()),
            "env NO_COLOR=1".to_string(),
            "env CIG_SEAL_KEY=file".to_string(),
            "env CIG_AUTO_LOWER=off".to_string(),
            "env CIG_INTERNAL_NO_NS_PROBE=1".to_string(),
            format!("env CIG_INTERNAL_TRACKER_DIR={root}/tracker"),
            format!("env CIG_UPDATE_MANIFEST={root}/no-releases.json"),
            format!(
                "run {root}\t{root}/second.out\t{}\tcherry\twarm\tb.cig",
                env!("CARGO_BIN_EXE_cig")
            ),
        ]
        .join("\n");
        stand_in(
            &sb,
            &print(&ours()),
            &format!("swallow\n{meanwhile}\ngive {}", a_bin.display()),
        );
        let out = sb.cig(&["cherry", "warm", "a.cig"]);
        let err = text(&out.stderr);
        let second_said = fs::read_to_string(sb.path().join("second.out")).unwrap_or_default();
        assert!(
            second_said.starts_with("warmed b.cig: 2 functions, "),
            "the second warm: {second_said}\nthe first: {err}"
        );
        assert_eq!(out.status.code(), Some(1), "{err}");
        assert_eq!(text(&out.stdout), "");
        assert!(
            err.contains("another cig cherry warm trusted another compiler while this one ran")
                && err.contains("cig cherry warm a.cig again"),
            "{err}"
        );
        assert!(!err.contains("MAC"), "{err}");
        // The second's entry is the one in the tin, and it runs.
        assert_eq!(entries(&sb).len(), 1);
        assert!(loaded(&run_of(&sb, "b.cig").1));
        assert_eq!(run_of(&sb, "a.cig"), ("45\n".to_string(), None));
    }

    /// One compiler file that answers `--versions` two ways is two
    /// makers: what it says is part of which compiler it is, so a
    /// launcher whose own bytes never change is told apart by a line of
    /// its answer that changes with what it starts. A line `cig` does not
    /// know by name is let through, and is in the maker as it was
    /// written.
    #[test]
    fn one_compiler_file_that_answers_two_ways_is_two_makers() {
        let sb = Sandbox::new();
        sb.write("a.cig", SCRIPT);
        sb.write("b.cig", SECOND);
        let image = sb.write("image", "image 1f0e\n");
        let versions = format!("{}\ngive {}", print(&ours()), image.display());
        stand_in(&sb, &versions, &answer(&sb, &stopping(SCRIPT)));
        let exe = PathBuf::from(exe(&sb));
        let file = fs::read(&exe).expect("the compiler");
        let modified = fs::metadata(&exe)
            .expect("the compiler")
            .modified()
            .expect("a time");
        assert_eq!(
            warm(&sb, "a.cig"),
            "",
            "a line cig does not know is let through"
        );
        assert!(loaded(&run_of(&sb, "a.cig").1));

        // What it starts was built again: its file is the same in every
        // byte and in its time, and it says another thing of itself.
        fs::write(&image, "image 77aa\n").expect("writes");
        answer(&sb, &stopping(SECOND));
        assert_eq!(fs::read(&exe).expect("the compiler"), file);
        assert_eq!(
            fs::metadata(&exe)
                .expect("the compiler")
                .modified()
                .expect("a time"),
            modified
        );
        assert_eq!(
            warm(&sb, "b.cig"),
            "note: cig-cherry has changed, so the native code of 1 other script is not used until each is warmed again\n"
        );
        assert_eq!(run_of(&sb, "a.cig").1.as_deref(), Some(NOT_USED));
        assert!(loaded(&run_of(&sb, "b.cig").1));
    }

    // ----- the kept profile: what ordinary runs left in the tin -----------

    /// What the helper below reads and writes: the exported profile it
    /// keeps, the maker its marks are of (hexadecimal, or empty for no
    /// mark), and the three files it leaves for the test.
    const KEEP_VAR: &str = "CIG_TEST_CHERRY_KEEP";
    const KEEP_MAKER_VAR: &str = "CIG_TEST_CHERRY_KEEP_MAKER";
    const KEEP_OUT_VAR: &str = "CIG_TEST_CHERRY_KEEP_OUT";

    /// Not a test of its own: [`keep_profile`] runs it as a child, in a
    /// sandbox's tin. It keeps the exported profile as a run that found a
    /// warm function keeps one (a bucket, a settling) and, under a maker,
    /// as a warmed run does (a lost build and a closed point). Then it
    /// reads the kept profile back and writes, with no line of `warm` in
    /// between, what a compiler is to be handed of it: with its marks,
    /// and without them, each with no judging and no maker's name.
    #[test]
    #[ignore = "a helper the tests beside it run as a child, in a sandbox's tin"]
    fn helper_keep_profile() {
        use cig_native::profile::{Bucket, Profile};
        use cigscript::burn::profiles;
        let (Some(file), Some(out)) = (std::env::var_os(KEEP_VAR), std::env::var_os(KEEP_OUT_VAR))
        else {
            return;
        };
        let out = PathBuf::from(out);
        let mut found = Profile::from_bytes(&fs::read(file).expect("reads")).expect("a profile");
        found.functions[0].bucket = Bucket::Samples(4);
        found.functions[0].settled = true;
        let maker = std::env::var(KEEP_MAKER_VAR).unwrap_or_default();
        if !maker.is_empty() {
            let bytes: Vec<u8> = (0..maker.len() / 2)
                .map(|i| u8::from_str_radix(&maker[2 * i..2 * i + 2], 16).expect("hex"))
                .collect();
            found.maker = bytes.try_into().expect("32 bytes");
            found.functions[0].lost = 1;
            found.functions[0].closed = vec![7];
        }
        profiles::keep(&found).expect("kept");
        // A function is settled by the keep that adds no site to the
        // file: the second of the same.
        profiles::keep(&found).expect("kept");
        let kept = profiles::read(&found.module).expect("the kept profile");
        assert!(kept.functions[0].settled);
        assert_eq!(
            kept.marked(),
            !maker.is_empty(),
            "the marks, as they were kept"
        );
        fs::write(
            out.join("kept.own"),
            kept.for_compiler().to_bytes().expect("bytes"),
        )
        .expect("writes");
        let mut dropped = kept.clone();
        dropped.drop_marks();
        fs::write(
            out.join("kept.dropped"),
            dropped.for_compiler().to_bytes().expect("bytes"),
        )
        .expect("writes");
    }

    /// What is to be handed of a kept profile.
    struct KeptProfile {
        /// To the compiler its marks are of: the marks with it.
        own: Vec<u8>,
        /// To any other compiler: without them.
        dropped: Vec<u8>,
    }

    /// Keep `export` in the sandbox's tin as the profile of its module,
    /// with marks of `maker` where one is given.
    fn keep_profile(sb: &Sandbox, export: &[u8], maker: Option<&[u8]>) -> KeptProfile {
        let file = sb.path().join("export.cigprof");
        fs::write(&file, export).expect("writes");
        let helper = Command::new(std::env::current_exe().expect("this test binary"))
            .args([
                "--ignored",
                "--exact",
                "with_a_stand_in::helper_keep_profile",
            ])
            .env("CIGSCRIPT_HOME", sb.home())
            .env("CIG_SEAL_KEY", "file")
            .env_remove("CIG_KEYS_DIR")
            .env(KEEP_VAR, &file)
            .env(KEEP_MAKER_VAR, maker.map(hex).unwrap_or_default())
            .env(KEEP_OUT_VAR, sb.path())
            .output()
            .expect("run the helper");
        let said = text(&helper.stdout);
        assert!(
            helper.status.success() && said.contains("1 passed"),
            "the helper did not keep a profile:\n{said}\n{}",
            text(&helper.stderr)
        );
        let read = |name: &str| fs::read(sb.path().join(name)).expect("the helper wrote it");
        KeptProfile {
            own: read("kept.own"),
            dropped: read("kept.dropped"),
        }
    }

    /// The profiles kept in the sandbox's tin.
    fn kept_profiles(sb: &Sandbox) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let root = sb.home().join("tin").join("profiles");
        for shard in fs::read_dir(root).into_iter().flatten().flatten() {
            for file in fs::read_dir(shard.path()).into_iter().flatten().flatten() {
                out.push(file.path());
            }
        }
        out
    }

    /// What `--verbose` says after the line about the profile, for the
    /// stand-in these tests use: no typed entries, and its one report.
    const LOOPS_REPORT: &str =
        "this cig-cherry has no typed entries: kept its loops alone\nbodies report\n";

    /// `cig cherry warm` with no `--profile`: from the kept profile where
    /// there is one, from none where there is none, where `--no-profile`
    /// says so and where the setting is off, and from the file where one
    /// is named. Which it was is held three ways each time: the command
    /// lines the compiler was started with, the bytes it took, and the
    /// hash in the entry's header.
    #[test]
    fn warm_compiles_from_the_kept_profile_where_there_is_one() {
        let sb = Sandbox::new();
        sb.write("s.cig", SCRIPT);
        let (module, _) = module_of(SCRIPT);
        let section = stopping(SCRIPT);
        stand_in(&sb, &print(&ours()), &framed(&sb, "bodies", &section));
        let none_asked = ["--versions".to_string(), asked("entries"), asked("bodies")];
        // How one `warm` went: its standard error, the command lines the
        // compiler saw, the profile it took, and the entry's hash.
        let warm = |args: &[&str], env: &[(&str, &str)]| {
            let _ = fs::remove_file(sb.path().join("started"));
            let out = sb.cig_with(&[&["cherry", "warm"], args, &["s.cig"]].concat(), env);
            assert_eq!(
                out.status.code(),
                Some(0),
                "{args:?}: {}",
                text(&out.stderr)
            );
            let (before, profile) = taken(&sb, "bodies");
            assert_eq!(
                before, module,
                "{args:?}: the module, and nothing else before"
            );
            (
                text(&out.stderr),
                started(&sb),
                profile,
                kept(&sb).0.header.profile,
            )
        };
        let with = |len: usize| {
            [
                "--versions".to_string(),
                asked_with("entries", len),
                asked_with("bodies", len),
            ]
        };

        // None is kept: what `warm` did before there was a kept profile,
        // to the byte of what it says and of what it keeps.
        let (said, lines, profile, hash) = warm(&["--verbose"], &[]);
        assert_eq!(said, LOOPS_REPORT);
        assert_eq!(lines, none_asked);
        assert_eq!(profile, None);
        assert_eq!(hash, cig_native::cache::NO_PROFILE);
        let from_none = kept_bytes(&sb);
        assert_eq!(kept_profiles(&sb), Vec::<PathBuf>::new());

        // A profile is kept for the module, with marks of the compiler
        // this tin trusts.
        let maker = trusted_maker(&sb).expect("warm trusted the stand-in");
        let kept_profile = keep_profile(&sb, &recorded(SCRIPT), Some(&maker));
        let KeptProfile { own, dropped } = &kept_profile;
        assert_eq!(kept_profiles(&sb).len(), 1);
        assert_ne!(own, dropped, "the marks are part of what is handed");
        let handed = cig_native::profile::Profile::from_bytes(own).expect("a profile");
        assert!(handed.marked() && handed.functions[0].settled);
        assert_eq!(
            (handed.judged, handed.maker),
            (
                cig_native::profile::NOT_JUDGED,
                cig_native::profile::NO_MAKER
            )
        );
        let own_hash = *blake3::hash(own).as_bytes();
        fs::write(sb.path().join("expected.cigprof"), own).expect("writes");

        // Nothing said: the kept profile goes over, after the module, as
        // a named one does, and the entry names the hash of those bytes.
        let (said, lines, profile, hash) = warm(&[], &[]);
        assert_eq!(said, "", "which profile is for --verbose");
        assert_eq!(lines, with(own.len()));
        assert_eq!(profile.as_deref(), Some(&own[..]));
        assert_eq!(hash, own_hash);
        assert_ne!(hash, cig_native::cache::NO_PROFILE);
        let from_kept = kept_bytes(&sb);
        assert_ne!(from_kept, from_none);
        // With --verbose, one line says which it was, before the rest.
        let (said, _, _, hash) = warm(&["--verbose"], &[]);
        assert_eq!(
            said,
            format!(
                "the compiler was handed the kept profile of s.cig ({} bytes)\n{LOOPS_REPORT}",
                own.len()
            )
        );
        assert_eq!(hash, own_hash);
        assert_eq!(kept_bytes(&sb), from_kept, "one profile, one entry");
        // `warm` reads the kept profile and writes nothing to it.
        assert_eq!(kept_profiles(&sb).len(), 1);

        // --no-profile: none, whatever is kept. The entry is the one a
        // tin with no kept profile gets.
        let (said, lines, profile, hash) = warm(&["--verbose", "--no-profile"], &[]);
        assert_eq!(
            said,
            format!("the compiler was handed no profile: --no-profile\n{LOOPS_REPORT}")
        );
        assert_eq!(lines, none_asked);
        assert_eq!(profile, None);
        assert_eq!(hash, cig_native::cache::NO_PROFILE);
        assert_eq!(kept_bytes(&sb), from_none);

        // --profile: the file that is named, and not the kept one.
        let named = recorded(SCRIPT);
        assert_ne!(&named, own);
        fs::write(sb.path().join("s.cigprof"), &named).expect("writes");
        fs::write(sb.path().join("expected.cigprof"), &named).expect("writes");
        let (said, lines, profile, hash) = warm(&["--verbose", "--profile", "s.cigprof"], &[]);
        assert_eq!(
            said,
            format!("the compiler was handed the profile s.cigprof\n{LOOPS_REPORT}")
        );
        assert_eq!(lines, with(named.len()));
        assert_eq!(profile.as_deref(), Some(&named[..]));
        assert_eq!(hash, *blake3::hash(&named).as_bytes());
        assert_ne!(hash, own_hash);
        // A named file that names a judging, as no file `cig __feedback
        // --profile` writes does: the compiler is handed the profile
        // without it, and the entry names that.
        let export = cig_native::profile::Profile::from_bytes(&named).expect("a profile");
        let judged = cig_native::profile::Profile {
            judged: [5; 32],
            ..export.clone()
        };
        let judged = judged.to_bytes().expect("bytes");
        assert_ne!(judged, named);
        fs::write(sb.path().join("judged.cigprof"), &judged).expect("writes");
        let (_, lines, profile, hash) = warm(&["--profile", "judged.cigprof"], &[]);
        assert_eq!(lines, with(named.len()));
        assert_eq!(profile.as_deref(), Some(&named[..]));
        assert_eq!(hash, *blake3::hash(&named).as_bytes());
        // A named file with marks, as a copy of a kept file's profile
        // has: of the compiler that is asked, they are handed over
        // (under no name); of any other, or of none that is named, the
        // profile goes over without them, as a kept one does.
        let marked = |maker: [u8; 32]| {
            let mut marked = cig_native::profile::Profile {
                maker,
                ..export.clone()
            };
            marked.functions[0].closed = vec![3];
            marked.functions[0].lost = 1;
            marked
        };
        let trusted: [u8; 32] = maker.clone().try_into().expect("32 bytes");
        let with_marks = marked(trusted).for_compiler().to_bytes().expect("bytes");
        assert_ne!(with_marks, named);
        for (what, file, handed_over) in [
            ("its own", marked(trusted), &with_marks),
            ("another's", marked([0x77; 32]), &named),
            ("nobody's", marked(cig_native::profile::NO_MAKER), &named),
        ] {
            fs::write(
                sb.path().join("marked.cigprof"),
                file.to_bytes().expect("bytes"),
            )
            .expect("writes");
            fs::write(sb.path().join("expected.cigprof"), handed_over).expect("writes");
            let (_, _, profile, hash) = warm(&["--profile", "marked.cigprof"], &[]);
            assert_eq!(profile.as_deref(), Some(&handed_over[..]), "{what}");
            assert_eq!(hash, *blake3::hash(handed_over).as_bytes(), "{what}");
        }
        fs::write(sb.path().join("expected.cigprof"), &named).expect("writes");

        // Both options together are a usage error: nothing is started.
        let _ = fs::remove_file(sb.path().join("started"));
        let both = sb.cig(&[
            "cherry",
            "warm",
            "--profile",
            "s.cigprof",
            "--no-profile",
            "s.cig",
        ]);
        assert_eq!(both.status.code(), Some(3), "{}", text(&both.stderr));
        assert_eq!(text(&both.stdout), "");
        assert!(text(&both.stderr).contains("--no-profile"));
        assert_eq!(started(&sb), Vec::<String>::new());

        // The setting. Off by the variable: no profile is read, and
        // --verbose says why. The entry is again the one from none.
        fs::write(sb.path().join("expected.cigprof"), own).expect("writes");
        let off = "the compiler was handed no profile: profile is off (cig config profile on reads the kept one)\n";
        let (said, lines, profile, hash) = warm(&["--verbose"], &[("CIG_PROFILE", "off")]);
        assert_eq!(said, format!("{off}{LOOPS_REPORT}"));
        assert_eq!(lines, none_asked);
        assert_eq!(profile, None);
        assert_eq!(hash, cig_native::cache::NO_PROFILE);
        assert_eq!(kept_bytes(&sb), from_none);
        // Each word the environment's other switches take for off is
        // off here, in either case.
        for word in ["0", "false", "OFF", "False"] {
            let (said, lines, _, hash) = warm(&["--verbose"], &[("CIG_PROFILE", word)]);
            assert_eq!(said, format!("{off}{LOOPS_REPORT}"), "{word}");
            assert_eq!(lines, none_asked, "{word}");
            assert_eq!(hash, cig_native::cache::NO_PROFILE, "{word}");
        }
        // On by the variable, and by any word that is none of those, is
        // what it is with nothing set.
        for word in ["on", "1", "true"] {
            let (_, lines, _, hash) = warm(&[], &[("CIG_PROFILE", word)]);
            assert_eq!(
                (lines, hash),
                (with(own.len()).to_vec(), own_hash),
                "{word}"
            );
        }
        // Off by `cig config`, which says what it is set to.
        let set = sb.cig(&["config", "profile", "off"]);
        assert_eq!(set.status.code(), Some(0), "{}", text(&set.stderr));
        assert_eq!(text(&sb.cig(&["config", "profile"]).stdout), "off\n");
        let (said, lines, _, hash) = warm(&["--verbose"], &[]);
        assert_eq!(said, format!("{off}{LOOPS_REPORT}"));
        assert_eq!(
            (lines, hash),
            (none_asked.to_vec(), cig_native::cache::NO_PROFILE)
        );
        // Off, a profile that is named is still taken: the setting is
        // about what is kept.
        fs::write(sb.path().join("expected.cigprof"), &named).expect("writes");
        let (_, _, _, hash) = warm(&["--profile", "s.cigprof"], &[]);
        assert_eq!(hash, *blake3::hash(&named).as_bytes());
        fs::write(sb.path().join("expected.cigprof"), own).expect("writes");
        // A word that is neither is refused, and changes nothing.
        let bad = sb.cig(&["config", "profile", "sometimes"]);
        assert_eq!(bad.status.code(), Some(3));
        assert!(text(&bad.stderr).contains("profile must be on or off, not `sometimes`"));
        assert_eq!(text(&sb.cig(&["config", "profile"]).stdout), "off\n");
        // On again by `cig config`: the kept profile is read again, and
        // what the file says stands over the variable, as for every key.
        let set = sb.cig(&["config", "profile", "on"]);
        assert_eq!(set.status.code(), Some(0), "{}", text(&set.stderr));
        let (_, lines, profile, hash) = warm(&[], &[("CIG_PROFILE", "off")]);
        assert_eq!(lines, with(own.len()));
        assert_eq!(profile.as_deref(), Some(&own[..]));
        assert_eq!(hash, own_hash);
        // Cleared, the default is on.
        let unset = sb.cig(&["config", "profile", "--unset"]);
        assert_eq!(unset.status.code(), Some(0));
        assert_eq!(text(&sb.cig(&["config", "profile"]).stdout), "on\n");
        let (_, _, _, hash) = warm(&[], &[]);
        assert_eq!(hash, own_hash);
        // None of it ran a line of the script.
        assert_eq!(runs(&sb), Vec::<PathBuf>::new());
    }

    /// The marks in a kept profile are one compiler's. The compiler that
    /// made them is handed them; another, which `warm` trusts in its
    /// place, is handed the profile without them.
    #[test]
    fn a_compiler_is_handed_its_own_marks_of_the_kept_profile_and_no_others() {
        let sb = Sandbox::new();
        sb.write("s.cig", SCRIPT);
        let section = stopping(SCRIPT);
        let bodies = framed(&sb, "bodies", &section);
        stand_in(&sb, &print(&ours()), &bodies);
        let first = sb.cig(&["cherry", "warm", "s.cig"]);
        assert_eq!(first.status.code(), Some(0), "{}", text(&first.stderr));
        let maker = trusted_maker(&sb).expect("warm trusted the stand-in");
        let KeptProfile { own, dropped, .. } = keep_profile(&sb, &recorded(SCRIPT), Some(&maker));
        assert_ne!(own, dropped);
        // The control: the compiler the marks are of takes them. (The
        // stand-in refuses, with status 3, bytes that are not the file
        // the test expects it to be handed.)
        fs::write(sb.path().join("expected.cigprof"), &own).expect("writes");
        let same = sb.cig(&["cherry", "warm", "s.cig"]);
        assert_eq!(same.status.code(), Some(0), "{}", text(&same.stderr));
        assert_eq!(taken(&sb, "bodies").1.as_deref(), Some(&own[..]));
        assert_eq!(kept(&sb).0.header.profile, *blake3::hash(&own).as_bytes());
        // Another compiler: other bytes, so another maker.
        stand_in(&sb, &print(&ours()), &format!("{bodies}\n# built again"));
        fs::write(sb.path().join("expected.cigprof"), &dropped).expect("writes");
        let other = sb.cig(&["cherry", "warm", "s.cig"]);
        assert_eq!(other.status.code(), Some(0), "{}", text(&other.stderr));
        assert_ne!(trusted_maker(&sb), Some(maker), "the trust moved");
        assert_eq!(taken(&sb, "bodies").1.as_deref(), Some(&dropped[..]));
        assert_eq!(
            kept(&sb).0.header.profile,
            *blake3::hash(&dropped).as_bytes()
        );
        // The kept file is as it was: `warm` is a reader, and the marks
        // go from the file when the next run writes it.
        assert_eq!(kept_profiles(&sb).len(), 1);
    }

    /// A compiler that does not read the kept profile fails `warm`, and
    /// the hint says which profile it was handed, since the user named
    /// none, and how to warm without it: one built for the profile's
    /// format before this one (it refuses the bytes, status 3), and one
    /// from before `--profile` (it refuses its command line, status 2).
    #[test]
    fn warm_says_when_the_compiler_does_not_read_the_kept_profile() {
        let refusing = |status: u32, says: &str, then: &str| {
            format!("with-profile\nswallow\nsay {says}\nexit {status}\nend\n{then}")
        };
        let format_1 = "the last 215 bytes of standard input do not read as a profile: its format is not the one this reads, at byte 8";
        let no_option = "cig-cherry: `bodies` takes no `--profile`";
        for (what, status, says) in [("format 1", 3, format_1), ("no --profile", 2, no_option)] {
            let sb = Sandbox::new();
            sb.write("s.cig", SCRIPT);
            let section = stopping(SCRIPT);
            stand_in(
                &sb,
                &print(&ours()),
                &refusing(status, says, &answer(&sb, &section)),
            );
            keep_profile(&sb, &recorded(SCRIPT), None);
            let out = sb.cig(&["cherry", "warm", "s.cig"]);
            let phrase = match status {
                3 => format!(
                    "{} failed on s.cig: it did not accept the module with the profile (exit status 3): {format_1}",
                    exe(&sb)
                ),
                _ => format!(
                    "{} takes no profile: asked for the bodies of s.cig with `--profile`, it did not take its command line (exit status 2): {no_option}",
                    exe(&sb)
                ),
            };
            assert_failed(&sb, &out, "E2382", &phrase, what);
            let err = text(&out.stderr);
            assert!(
                err.contains("  = hint: the compiler was handed the profile kept for s.cig, which its runs left in the tin: cig cherry warm --no-profile s.cig compiles it from none; "),
                "{what}: {err}"
            );
            assert!(!err.contains("without `--profile`"), "{what}: {err}");
            if status == 2 {
                assert!(
                    err.contains("or warm s.cig with `--no-profile`; "),
                    "{what}: {err}"
                );
            }
            // And so it does: the same compiler, handed no profile.
            let out = sb.cig(&["cherry", "warm", "--no-profile", "s.cig"]);
            assert_eq!(out.status.code(), Some(0), "{what}: {}", text(&out.stderr));
            assert!(text(&out.stdout).starts_with("warmed s.cig: "), "{what}");
            assert_eq!(
                kept(&sb).0.header.profile,
                cig_native::cache::NO_PROFILE,
                "{what}"
            );
            // A profile the user names is said as it was before: the
            // hint speaks of no kept one.
            fs::write(sb.path().join("s.cigprof"), recorded(SCRIPT)).expect("writes");
            let named = sb.cig(&["cherry", "warm", "--profile", "s.cigprof", "s.cig"]);
            assert_eq!(named.status.code(), Some(1), "{what}");
            assert!(
                !text(&named.stderr).contains("kept for s.cig"),
                "{what}: {}",
                text(&named.stderr)
            );
        }
    }

    // A script is warmed by its own runs (decision 0009) on every system
    // this module runs on. `tests/warm.rs` holds that decision line by
    // line with compilers that are shell scripts, which Windows does not
    // start; what follows is the whole way once, and the two things a run
    // owes whoever started it, with the stand-in program.

    /// `sum` turns its loop 100,000 times: 200,000 steps in one run, which is
    /// hot enough for a compiler to be asked (`tests/warm.rs` has it too).
    const HOT: &str =
        "pull sum(n) {\n  roll t = 0\n  for i in 0..n {\n    t += i\n  }\n  snuff t\n}\nexhale sum(100000)\n";

    /// What a compiler that takes `--auto` says of itself.
    fn auto() -> String {
        print(&(ours() + "\nauto 1"))
    }

    /// The steps of a compiler that answers a question nobody typed with
    /// `section`, after `first` (steps of its own).
    fn auto_answer(sb: &Sandbox, first: &str, section: &[u8]) -> String {
        let file = sb.path().join("auto-section.bin");
        fs::write(&file, section).expect("writes");
        format!(
            "{first}swallow\ngive {}\nsay fn1 auto saves 12,300,000 carries 8,620: compiled",
            file.display()
        )
    }

    /// One run of `s.cig`, which is [`HOT`], on the VM with its module
    /// kept, under `warm` (`wait`, `on` or `0`), and how long it took.
    /// Each `cig cherry __warm` it starts writes a line to `warm-log`
    /// when it starts and one when it ends.
    fn hot_run(sb: &Sandbox, warm: &str, stats: Option<&Path>) -> std::time::Duration {
        let log = sb.path().join("warm-log");
        let mut vars = vec![
            ("CIG_AUTO_LOWER", "on"),
            ("CIG_WARM", warm),
            ("CIG_INTERNAL_WARM_LOG", log.to_str().expect("a path")),
        ];
        if let Some(stats) = stats {
            vars.push(("CIG_INTERNAL_NATIVE_STATS", stats.to_str().expect("a path")));
        }
        let began = std::time::Instant::now();
        let out = sb.cig_with(&["run", "--engine", "vm", "s.cig"], &vars);
        let took = began.elapsed();
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert_eq!(text(&out.stdout), "4999950000\n");
        took
    }

    /// The lines `cig cherry __warm` wrote: how many started, and what
    /// each that ended came to.
    fn warm_log(sb: &Sandbox) -> (usize, Vec<String>) {
        let log = fs::read_to_string(sb.path().join("warm-log")).unwrap_or_default();
        let started = log.lines().filter(|line| *line == "started").count();
        let ended = log.lines().filter_map(|line| line.strip_prefix("ended "));
        (started, ended.map(str::to_string).collect())
    }

    /// The entries of native code in the sandbox's tin.
    fn kept_entries(sb: &Sandbox) -> usize {
        let shards = fs::read_dir(sb.home().join("tin").join("native"));
        let files = shards.into_iter().flatten().flatten().flat_map(|shard| {
            let files = fs::read_dir(shard.path()).into_iter().flatten().flatten();
            files.collect::<Vec<_>>()
        });
        files
            .filter(|file| file.file_name().to_string_lossy().len() == 64)
            .count()
    }

    /// Wait until `done` says so, for `most` at the longest.
    fn within(most: std::time::Duration, mut done: impl FnMut() -> bool) -> bool {
        let began = std::time::Instant::now();
        while !done() {
            if began.elapsed() > most {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        true
    }

    #[test]
    fn a_script_that_settles_is_warmed_by_its_own_run() {
        let sb = Sandbox::new();
        sb.write("s.cig", HOT);
        stand_in(&sb, &auto(), &auto_answer(&sb, "", &stopping(HOT)));
        // The first run keeps a profile and asks nothing.
        hot_run(&sb, "wait", None);
        assert_eq!((warm_log(&sb), started(&sb).len()), ((0, vec![]), 0));
        // The second agrees with it and starts the process, once: the
        // compiler in cig's own folder is asked what it is, then with
        // `entries`, which it does not have, then with `bodies`; and
        // what it answers is kept.
        hot_run(&sb, "wait", None);
        assert_eq!(warm_log(&sb), (1, vec!["Kept".to_string()]));
        let asked = started(&sb);
        assert_eq!(asked.len(), 3, "{asked:?}");
        assert_eq!(asked[0], "--versions");
        for (line, command) in asked[1..].iter().zip(["entries", "bodies"]) {
            let words: Vec<&str> = line.split(' ').collect();
            assert_eq!(words[0], command, "{asked:?}");
            assert!(words.contains(&"--auto"), "{asked:?}");
            assert!(words.contains(&"--profile"), "{asked:?}");
        }
        assert_eq!(kept_entries(&sb), 1);
        // The third and later start nothing, and run what was kept.
        let stats = sb.path().join("native-stats");
        for _ in 0..2 {
            let _ = fs::remove_file(&stats);
            hot_run(&sb, "wait", Some(&stats));
            let line = fs::read_to_string(&stats).expect("the run found the entry");
            assert!(line.starts_with("attached=2 loaded=yes "), "{line}");
        }
        assert_eq!(warm_log(&sb).0, 1);
        assert_eq!(started(&sb).len(), 3);
    }

    #[test]
    fn a_run_does_not_wait_for_the_compiler_and_whoever_reads_it_does_not_either() {
        let sb = Sandbox::new();
        sb.write("s.cig", HOT);
        // A compiler that says where it is, takes six seconds, and then
        // answers.
        let reached = sb.path().join("reached");
        let slow = format!("pid {}\nsleep 6\n", reached.display());
        stand_in(&sb, &auto(), &auto_answer(&sb, &slow, &stopping(HOT)));
        hot_run(&sb, "0", None);
        hot_run(&sb, "0", None);
        assert_eq!(warm_log(&sb).0, 0, "nothing is asked with the setting off");
        // The run that asks ends as soon as its script has, and so does
        // its output: `hot_run` reads both of the run's streams to their
        // ends, which it could not while a process the run left behind
        // held either of them.
        let took = hot_run(&sb, "on", None);
        let most = std::time::Duration::from_secs(60);
        assert!(
            within(most, || reached.exists()),
            "the compiler was started"
        );
        assert_eq!(warm_log(&sb), (1, vec![]), "and has not answered");
        assert!(
            took < std::time::Duration::from_secs(5),
            "the run took {took:?}, and its compiler six seconds"
        );
        // When the compiler has answered, the next run has the code.
        assert!(
            within(most, || warm_log(&sb).1 == ["Kept"]),
            "{:?}",
            warm_log(&sb)
        );
        assert_eq!(kept_entries(&sb), 1);
        let stats = sb.path().join("native-stats");
        hot_run(&sb, "on", Some(&stats));
        let line = fs::read_to_string(&stats).expect("the run found the entry");
        assert!(line.starts_with("attached=2 loaded=yes "), "{line}");
        assert_eq!(warm_log(&sb).0, 1);
    }

    #[test]
    fn two_runs_at_once_start_one_compiler_between_them() {
        let sb = Sandbox::new();
        sb.write("s.cig", HOT);
        // A compiler that stays for four seconds when it is asked what it
        // is: long enough for the other run's process to find it at work.
        let slow = format!("sleep 4\n{}", auto());
        stand_in(&sb, &slow, &auto_answer(&sb, "", &stopping(HOT)));
        hot_run(&sb, "0", None);
        hot_run(&sb, "0", None);
        std::thread::scope(|runs| {
            for _ in 0..2 {
                runs.spawn(|| hot_run(&sb, "wait", None));
            }
        });
        // Each run started its process, on a machine that is not slowed.
        // One held the lock and asked the compiler; the other found it at
        // work and asked nothing.
        let (processes, ended) = warm_log(&sb);
        assert!((1..=2).contains(&processes), "{processes}: {ended:?}");
        assert_eq!(ended.len(), processes, "{ended:?}");
        let kept = ended.iter().filter(|came| *came == "Kept").count();
        assert_eq!(kept, 1, "{ended:?}");
        let others = ended.iter().filter(|came| *came != "Kept");
        assert!(
            others.clone().all(|came| came.starts_with("NotAsked(")),
            "{ended:?}"
        );
        let asked = started(&sb);
        let questions = asked.iter().filter(|line| *line == "--versions").count();
        assert_eq!(questions, 1, "{asked:?}");
        assert_eq!(kept_entries(&sb), 1);
    }
}
