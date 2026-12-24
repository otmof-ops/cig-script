// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! `cig tin` and the native cache, against the built `cig`: `du` counts the
//! entries and `gc` sweeps them after the modules. The same of the kept
//! profiles, which lie beside them.
//!
//! The entry is installed by this test binary run again as a child
//! (`helper_install`), with the scratch home in the child's environment, so
//! no test changes its own. A profile is kept the same way
//! (`helper_keep_profile`).

use cigscript::burn::nativecache;
use cigscript::cig_native::{Arch, Body, Rule, Section, Tables};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// The script whose module the entry is for, as the helper reads it.
const SCRIPT_VAR: &str = "CIG_TEST_TIN_NATIVE_SCRIPT";

const SCRIPT: &str = "\
roll total = 0
for n in [1, 2, 3] { total = total + n }
exhale total
";

/// The scratch home, for a child `cig` and for the helper alike.
fn in_sandbox(mut cmd: Command, sandbox: &Path) -> Command {
    cmd.current_dir(sandbox)
        .env("HOME", sandbox)
        .env("CIGSCRIPT_HOME", sandbox.join("home"))
        .env("XDG_CONFIG_HOME", sandbox.join("config"))
        .env("XDG_DATA_HOME", sandbox.join("data"))
        .env("XDG_STATE_HOME", sandbox.join("state"))
        .env("XDG_CACHE_HOME", sandbox.join("cache"))
        .env("NO_COLOR", "1")
        .env("CIG_SEAL_KEY", "file")
        .env("CIG_AUTO_LOWER", "off")
        .env("CIG_BUDGET_SYNC", "1")
        .env("CIG_INTERNAL_TRACKER_DIR", sandbox.join("tracker"))
        .env("CIG_UPDATE_MANIFEST", sandbox.join("no-releases.json"))
        .env_remove("CIG_KEYS_DIR")
        .env_remove("CI");
    cmd
}

fn cig(sandbox: &Path, args: &[&str]) -> Output {
    let out = in_sandbox(Command::new(env!("CARGO_BIN_EXE_cig")), sandbox)
        .args(args)
        .output()
        .expect("run cig");
    assert!(
        out.status.success(),
        "cig {args:?} failed with {:?}\nstdout:\n{}\nstderr:\n{}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

fn json(sandbox: &Path, args: &[&str]) -> serde_json::Value {
    let out = cig(sandbox, args);
    serde_json::from_slice(&out.stdout).expect("json")
}

/// Not a test of its own: `cig_tin_gc_and_du_count_the_native_cache` runs
/// it as a child. It lowers the script as `cig run` does and installs an
/// entry for that module, of one body that is never run.
#[test]
#[ignore = "a helper the test beside it runs as a child, in its scratch home"]
fn helper_install() {
    let (Some(script), Some(arch)) = (std::env::var_os(SCRIPT_VAR), Arch::host()) else {
        return;
    };
    let source = fs::read_to_string(script).expect("the script");
    let program = cigscript::syntax::parse(&source).expect("it parses");
    let module = cigscript::lower::module_bytes(&program, "").expect("it lowers");
    let hash = cigscript::cig_bytecode::module_hash(&module).expect("a module's header");
    let section = Section {
        arch,
        module: hash,
        code: vec![0; 16],
        entries: Vec::new(),
        sites: Vec::new(),
        bodies: vec![Body {
            func: 0,
            offset: 0,
            resumes: vec![0],
            calls: vec![],
        }],
        rule: Rule::Loops,
    }
    .to_bytes()
    .expect("a section");
    let tables = Tables::parse(&section).expect("its tables");
    let made_by = cigscript::cig_native::cache::Versions {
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
    assert!((0..head.bodies()).all(|index| head.body(index).is_some()));
}

/// Keep the script's module (a run on the VM lowers it and keeps it), then
/// install an entry for it.
fn keep_and_install(sandbox: &Path, script: &Path) {
    cig(sandbox, &["run", "--engine", "vm", "s.cig"]);
    let helper = in_sandbox(
        Command::new(std::env::current_exe().expect("this test binary")),
        sandbox,
    )
    .args(["--ignored", "--exact", "helper_install"])
    .env(SCRIPT_VAR, script)
    .output()
    .expect("run the helper");
    let said = String::from_utf8_lossy(&helper.stdout);
    assert!(
        helper.status.success() && said.contains("1 passed"),
        "the helper did not install:\n{said}\n{}",
        String::from_utf8_lossy(&helper.stderr)
    );
}

fn entries(dir: PathBuf) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for shard in fs::read_dir(dir).into_iter().flatten().flatten() {
        for file in fs::read_dir(shard.path()).into_iter().flatten().flatten() {
            out.push(file.path());
        }
    }
    out
}

#[test]
fn cig_tin_gc_and_du_count_the_native_cache() {
    if Arch::host().is_none() {
        eprintln!("skipped: no native code is made for this machine");
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let sandbox = dir.path();
    let script = sandbox.join("s.cig");
    fs::write(&script, SCRIPT).expect("write the script");
    let tin = sandbox.join("home").join("tin");

    keep_and_install(sandbox, &script);
    let native = entries(tin.join("native"));
    assert_eq!(native.len(), 1, "one entry in the tin: {native:?}");
    let len = fs::metadata(&native[0]).expect("the entry").len();

    // `du` counts it, in words and in JSON.
    let said = String::from_utf8_lossy(&cig(sandbox, &["tin", "du"]).stdout).to_string();
    assert!(
        said.contains(&format!("1 native cache entry ({len} bytes)")),
        "{said}"
    );
    let du = json(sandbox, &["--json", "tin", "du"]);
    assert_eq!(
        (du["native"].as_u64(), du["native_bytes"].as_u64()),
        (Some(1), Some(len))
    );

    // While its module is kept, `gc` leaves it and says nothing of it.
    let out = cig(sandbox, &["tin", "gc"]);
    let said = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(!said.contains("native cache"), "{said}");
    assert!(native[0].exists(), "the entry of a kept module was swept");

    // The module goes: `gc` reports one more removed.
    fs::remove_dir_all(tin.join("modules")).expect("remove the kept module");
    let gc = json(sandbox, &["--json", "tin", "gc"]);
    assert_eq!(
        (gc["native_removed"].as_u64(), gc["native_bytes"].as_u64()),
        (Some(1), Some(len)),
        "{gc}"
    );
    assert!(!native[0].exists());
    let du = json(sandbox, &["--json", "tin", "du"]);
    assert_eq!(
        (du["native"].as_u64(), du["native_bytes"].as_u64()),
        (Some(0), Some(0))
    );
    let said = String::from_utf8_lossy(&cig(sandbox, &["tin", "du"]).stdout).to_string();
    assert!(!said.contains("native cache"), "{said}");

    // And the same in words.
    keep_and_install(sandbox, &script);
    fs::remove_dir_all(tin.join("modules")).expect("remove the kept module");
    let out = cig(sandbox, &["tin", "gc"]);
    let said = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(
        said.contains(&format!("removed 1 native cache entry ({len} bytes)")),
        "{said}"
    );
    let gc = json(sandbox, &["--json", "tin", "gc"]);
    assert_eq!(
        gc["native_removed"].as_u64(),
        Some(0),
        "nothing left to take"
    );
}

/// Not a test of its own: `cig_tin_gc_and_du_count_the_kept_profiles` runs
/// it as a child. It lowers the script as `cig run` does and keeps a
/// profile for that module, as a run that found a warm function keeps one.
#[test]
#[ignore = "a helper the test beside it runs as a child, in its scratch home"]
fn helper_keep_profile() {
    use cigscript::burn::profiles::{self, Kept};
    use cigscript::cig_native::profile::{Bucket, Function, Loop, Profile};
    let Some(script) = std::env::var_os(SCRIPT_VAR) else {
        return;
    };
    let source = fs::read_to_string(script).expect("the script");
    let program = cigscript::syntax::parse(&source).expect("it parses");
    let module = cigscript::lower::module_bytes(&program, "").expect("it lowers");
    let hash = cigscript::cig_bytecode::module_hash(&module).expect("a module's header");
    let mut found = Profile::new(hash, 16_381, 256, 4);
    found.functions = vec![Function {
        loops: vec![Loop { pc: 3, bucket: 2 }],
        ..Function::new(0, Bucket::Samples(2))
    }];
    assert_eq!(profiles::keep(&found).expect("kept"), Kept::Written);
    // It reads back as a run reads it, and a second keep writes nothing.
    let kept = profiles::read(&hash).expect("the kept profile");
    assert_eq!(kept.functions, found.functions);
    assert_eq!(profiles::keep(&found).expect("kept"), Kept::Same);
}

/// Keep the script's module (a run on the VM lowers it and keeps it), then
/// keep a profile for it.
fn keep_and_profile(sandbox: &Path, script: &Path) {
    cig(sandbox, &["run", "--engine", "vm", "s.cig"]);
    let helper = in_sandbox(
        Command::new(std::env::current_exe().expect("this test binary")),
        sandbox,
    )
    .args(["--ignored", "--exact", "helper_keep_profile"])
    .env(SCRIPT_VAR, script)
    .output()
    .expect("run the helper");
    let said = String::from_utf8_lossy(&helper.stdout);
    assert!(
        helper.status.success() && said.contains("1 passed"),
        "the helper did not keep a profile:\n{said}\n{}",
        String::from_utf8_lossy(&helper.stderr)
    );
}

#[test]
fn cig_tin_gc_and_du_count_the_kept_profiles() {
    let dir = tempfile::tempdir().expect("tempdir");
    let sandbox = dir.path();
    let script = sandbox.join("s.cig");
    fs::write(&script, SCRIPT).expect("write the script");
    let tin = sandbox.join("home").join("tin");

    // With none kept, `du` says nothing of profiles and counts none.
    cig(sandbox, &["run", "--engine", "vm", "s.cig"]);
    let said = String::from_utf8_lossy(&cig(sandbox, &["tin", "du"]).stdout).to_string();
    assert!(!said.contains("kept profile"), "{said}");
    let du = json(sandbox, &["--json", "tin", "du"]);
    assert_eq!(
        (du["profiles"].as_u64(), du["profiles_bytes"].as_u64()),
        (Some(0), Some(0))
    );

    keep_and_profile(sandbox, &script);
    let profiles = entries(tin.join("profiles"));
    assert_eq!(profiles.len(), 1, "one profile in the tin: {profiles:?}");
    let len = fs::metadata(&profiles[0]).expect("the profile").len();
    // A header, one function, one loop and the MAC.
    assert_eq!(len, 128 + 10 + 6 + 32);

    // `du` counts it, in words and in JSON, beside the module.
    let said = String::from_utf8_lossy(&cig(sandbox, &["tin", "du"]).stdout).to_string();
    assert!(
        said.contains(&format!("1 kept profile ({len} bytes)")),
        "{said}"
    );
    let du = json(sandbox, &["--json", "tin", "du"]);
    assert_eq!(
        (du["profiles"].as_u64(), du["profiles_bytes"].as_u64()),
        (Some(1), Some(len))
    );
    assert_eq!(du["modules"].as_u64(), Some(1));

    // While its module is kept, `gc` leaves it and says nothing of it.
    let out = cig(sandbox, &["tin", "gc"]);
    let said = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(!said.contains("kept profile"), "{said}");
    assert!(
        profiles[0].exists(),
        "the profile of a kept module was swept"
    );
    let gc = json(sandbox, &["--json", "tin", "gc"]);
    assert_eq!(
        (
            gc["profiles_removed"].as_u64(),
            gc["profiles_bytes"].as_u64()
        ),
        (Some(0), Some(0)),
        "{gc}"
    );
    assert!(profiles[0].exists());

    // The module goes. The profile stays: it was written a moment ago,
    // and a script's next run under a cig built again finds it.
    fs::remove_dir_all(tin.join("modules")).expect("remove the kept module");
    let gc = json(sandbox, &["--json", "tin", "gc"]);
    assert_eq!(gc["profiles_removed"].as_u64(), Some(0), "{gc}");
    assert!(profiles[0].exists(), "it went with its module");
    // Not read or written for longer than a module is kept unloaded,
    // with its module gone: `gc` reports it removed.
    age(&profiles[0], 31);
    let gc = json(sandbox, &["--json", "tin", "gc"]);
    assert_eq!(
        (
            gc["profiles_removed"].as_u64(),
            gc["profiles_bytes"].as_u64()
        ),
        (Some(1), Some(len)),
        "{gc}"
    );
    assert!(!profiles[0].exists());
    let du = json(sandbox, &["--json", "tin", "du"]);
    assert_eq!(
        (du["profiles"].as_u64(), du["profiles_bytes"].as_u64()),
        (Some(0), Some(0))
    );

    // And the same in words.
    keep_and_profile(sandbox, &script);
    fs::remove_dir_all(tin.join("modules")).expect("remove the kept module");
    age(&entries(tin.join("profiles"))[0], 31);
    let out = cig(sandbox, &["tin", "gc"]);
    let said = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(
        said.contains(&format!("removed 1 kept profile ({len} bytes)")),
        "{said}"
    );
    let gc = json(sandbox, &["--json", "tin", "gc"]);
    assert_eq!(
        gc["profiles_removed"].as_u64(),
        Some(0),
        "nothing left to take"
    );
}

/// Make `file` look last written `days` ago.
fn age(file: &Path, days: u64) {
    let then = std::time::SystemTime::now() - std::time::Duration::from_secs(days * 24 * 3600);
    let handle = fs::OpenOptions::new()
        .write(true)
        .open(file)
        .expect("opens");
    handle.set_modified(then).expect("sets its time");
}

/// The module cache's entries are keyed by cig's own build: its version,
/// and its executable's size and time. So the first `cig tin gc` after
/// cig is built or installed again removes every kept module. A profile
/// is named by the module's own hash so that the new build finds it,
/// and it has to be there to be found: that `gc` leaves it.
#[test]
fn cig_tin_gc_after_cig_is_built_again_leaves_the_kept_profiles() {
    let dir = tempfile::tempdir().expect("tempdir");
    let sandbox = dir.path();
    let script = sandbox.join("s.cig");
    fs::write(&script, SCRIPT).expect("write the script");
    let tin = sandbox.join("home").join("tin");
    keep_and_profile(sandbox, &script);
    let profiles = entries(tin.join("profiles"));
    assert_eq!(profiles.len(), 1, "{profiles:?}");
    let before = fs::read(&profiles[0]).expect("the profile");
    // The module's entry as another build of cig would have kept it:
    // the 16 bytes of its header that say which build, changed.
    let modules = entries(tin.join("modules"));
    let entry: Vec<&PathBuf> = modules
        .iter()
        .filter(|path| path.extension().is_none())
        .collect();
    assert_eq!(entry.len(), 1, "one kept module: {modules:?}");
    let mut bytes = fs::read(entry[0]).expect("the module's entry");
    for byte in &mut bytes[16..32] {
        *byte ^= 0x5A;
    }
    fs::write(entry[0], &bytes).expect("writes");
    // `gc` takes the module, which this build will never load, and
    // leaves the profile.
    let gc = json(sandbox, &["--json", "tin", "gc"]);
    assert_eq!(gc["modules_removed"].as_u64(), Some(1), "{gc}");
    assert_eq!(gc["profiles_removed"].as_u64(), Some(0), "{gc}");
    assert!(!entry[0].exists(), "the control: the module went");
    assert_eq!(fs::read(&profiles[0]).expect("the profile"), before);
    // It reads: the command that prints a script's kept profile lowers
    // the script, as the next run does, and finds it.
    let out = cig(sandbox, &["__feedback", "--kept", "s.cig"]);
    let said = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(said.starts_with("kept: module="), "{said}");
    assert!(said.contains("\nfn0 - samples=2^2\n"), "{said}");
    // A month on with no run of the script, it goes.
    age(&profiles[0], 31);
    let gc = json(sandbox, &["--json", "tin", "gc"]);
    assert_eq!(gc["profiles_removed"].as_u64(), Some(1), "{gc}");
    assert!(!profiles[0].exists());
}
