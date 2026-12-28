// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! cig-script#351: a value nested deeper than the stack holds frames for
//! is dropped like any other. Each script here builds one, of one of the
//! kinds a script can nest, and lets go of it between two lines it
//! prints; it runs on the tree-walker and on the VM, and both print both
//! lines and end well. Before, the drop was a frame of the compiler's
//! glue a level, and the process aborted in it.
//!
//! Where the drop is. On the tree-walker `x = null` drops what `x` held.
//! On the VM a register that held a copy keeps it until it is written
//! again (`docs/BYTECODE.md`): the window a call's result came back in,
//! the register a list literal or a `chain` statement was built in. So
//! every script builds its value in a pull and calls that pull once
//! more, for one turn, after `x = null`: the callee goes into the same
//! window, and each new frame starts over the registers of the one that
//! ran there before, setting them null. That is where the VM drops the
//! value, between the same two lines. With the guard taken out, each
//! script on each engine prints `made` and aborts before `dropped`.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;
use wait_timeout::ChildExt;

/// How many times a script nests its value: `debug` in a build with
/// debug assertions, `release` in one without. Each test's two numbers
/// are past what the run's stack (256 MiB) holds a frame of glue each
/// for in that build; beside each is the depth an unguarded drop was
/// seen to abort at.
const fn levels(debug: usize, release: usize) -> usize {
    if cfg!(debug_assertions) {
        debug
    } else {
        release
    }
}

/// What `cig run --engine <engine>` of `source` printed, having ended
/// well and said nothing on standard error. No step budget: the deepest
/// of these takes more steps than the default allows.
fn printed(engine: &str, source: &str) -> String {
    let home = tempfile::tempdir().expect("tempdir");
    std::fs::write(home.path().join("deep.cig"), source).expect("write the script");
    let mut child = Command::new(Path::new(env!("CARGO_BIN_EXE_cig")))
        .args(["run", "--engine", engine, "deep.cig"])
        .current_dir(home.path())
        .env("HOME", home.path())
        .env("CIGSCRIPT_HOME", home.path().join("home"))
        .env("XDG_CONFIG_HOME", home.path().join("config"))
        .env("XDG_DATA_HOME", home.path().join("data"))
        .env("XDG_STATE_HOME", home.path().join("state"))
        .env("XDG_CACHE_HOME", home.path().join("cache"))
        .env("CIG_SEAL_KEY", "file")
        .env("CIG_AUTO_LOWER", "off")
        .env("CIG_DOCTOR", "0")
        .env("CIG_REPORTS", "never")
        .env("NO_COLOR", "1")
        .env("CIG_MAX_STEPS", "0")
        .env("CIG_INTERNAL_TRACKER_DIR", home.path().join("tracker"))
        .env("CIG_UPDATE_MANIFEST", home.path().join("no-releases.json"))
        .env_remove("CI")
        .env_remove("CIG_ENGINE")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run cig");
    let status = match child.wait_timeout(Duration::from_secs(300)).expect("wait") {
        Some(s) => s,
        None => {
            child.kill().ok();
            child.wait().ok();
            panic!("{engine}: cig did not finish in 300 s");
        }
    };
    let out = child.wait_with_output().expect("output");
    let (stdout, stderr) = (
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    );
    assert!(
        status.success() && stderr.is_empty(),
        "{engine}: {status}\n--- stdout\n{stdout}--- stderr\n{stderr}"
    );
    stdout
}

/// A script that builds a value with `build(n)` (`pulls` declares it),
/// lets go of it, and says so. The top of the file says what the second
/// call is for.
fn script(pulls: &str, levels: usize) -> String {
    format!(
        "{pulls}\
roll x = build({levels})
exhale \"made\"
x = null
stick again = build(1)
exhale \"dropped\"
"
    )
}

/// What the script prints on each engine, the two running side by side.
fn on_both(source: &str) -> [String; 2] {
    std::thread::scope(|s| {
        let vm = s.spawn(|| printed("vm", source));
        let tree = printed("tree", source);
        [tree, vm.join().expect("the VM's run")]
    })
}

/// The script's value is made and dropped on both engines.
fn is_dropped(pulls: &str, levels: usize) {
    let [tree, vm] = on_both(&script(pulls, levels));
    assert_eq!(tree, "made\ndropped\n", "the tree-walker");
    assert_eq!(vm, "made\ndropped\n", "the VM");
}

/// Unguarded: aborts at 700,000 and at 4,300,000.
#[test]
fn a_list_in_a_list() {
    is_dropped(
        "\
pull build(n) {
  roll xs = []
  for i in 0..n {
    xs = [xs]
  }
  snuff xs
}
",
        levels(1_000_000, 6_000_000),
    );
}

/// Unguarded: aborts at 550,000 and at 4,000,000.
#[test]
fn a_map_in_a_map() {
    is_dropped(
        "\
pull build(n) {
  roll m = {}
  for i in 0..n {
    m = {a: m}
  }
  snuff m
}
",
        levels(800_000, 4_000_000),
    );
}

/// Three levels a turn. Unguarded: aborts at 250,000 turns and at
/// 1,200,000.
#[test]
fn a_list_in_a_map_in_a_list() {
    is_dropped(
        "\
pull build(n) {
  roll x = []
  for i in 0..n {
    x = [{a: [x]}]
  }
  snuff x
}
",
        levels(400_000, 2_000_000),
    );
}

/// A closure that holds a closure: on the tree-walker each holds the
/// scope of the call that made it, where the one before it is a name;
/// on the VM each holds a cell, where the one before it is the value.
/// Unguarded: aborts at 350,000 on the tree-walker and 450,000 on the
/// VM, and at 2,500,000 on both.
#[test]
fn a_closure_that_holds_a_closure() {
    is_dropped(
        "\
pull wrap(f) {
  snuff pack() => f
}
pull build(n) {
  roll f = 1
  for i in 0..n {
    f = wrap(f)
  }
  snuff f
}
",
        levels(600_000, 4_000_000),
    );
}

/// A chain's step can be a chain, and a pull that declares one around
/// its argument, called on its own result, nests them as deep as it is
/// called. Unguarded: aborts at 700,000 and at 6,000,000.
#[test]
fn a_chain_of_chains() {
    is_dropped(
        "\
pull first() {
  snuff 1
}
pull wrap(c) {
  chain k { c }
  snuff k
}
pull build(n) {
  roll c = first
  for i in 0..n {
    c = wrap(c)
  }
  snuff c
}
",
        levels(1_000_000, 6_000_000),
    );
}

/// A value dropped where the least stack is left: 3,990 calls down, ten
/// short of `E506`. The tree-walker's calls are frames on the stack the
/// drop runs on, so an unguarded drop the top level has room for has
/// none here: 500,000 levels of a list pass at the top level and abort
/// here in a build that optimizes nothing, and 4,000,000 do in a
/// release build. (The VM's calls are not frames on that stack: there
/// the depth of the call changes nothing.)
#[test]
fn a_deep_value_is_dropped_at_the_call_depths_limit() {
    let levels = levels(500_000, 6_000_000);
    let source = format!(
        "\
pull build(n) {{
  roll xs = []
  for i in 0..n {{
    xs = [xs]
  }}
  snuff xs
}}
pull down(d) {{
  if d > 0 {{
    snuff down(d - 1)
  }}
  roll x = build({levels})
  exhale \"made\"
  x = null
  stick again = build(1)
  exhale \"dropped\"
  snuff 0
}}
exhale down(3990)
"
    );
    let [tree, vm] = on_both(&source);
    assert_eq!(tree, "made\ndropped\n0\n", "the tree-walker");
    assert_eq!(vm, "made\ndropped\n0\n", "the VM");
}

/// Two values that nest deep are compared, and two that hold one part in
/// many places. The first took time by the square of the depth, and the
/// second twice as long with each level: more than a day for these 40.
#[test]
fn deep_values_and_shared_ones_are_compared() {
    let deep = levels(100_000, 400_000);
    let source = format!(
        "\
pull deep(n, end) {{
  roll x = [end]
  for i in 0..n {{
    x = [x]
  }}
  snuff x
}}
pull shared(n, end) {{
  roll x = [end]
  for i in 0..n {{
    x = [x, x]
  }}
  snuff x
}}
exhale deep({deep}, 1) == deep({deep}, 1), deep({deep}, 1) == deep({deep}, 2)
exhale shared(40, 1) == shared(40, 1), shared(40, 1) == shared(40, 2)
"
    );
    for (engine, said) in ["tree", "vm"].iter().zip(on_both(&source)) {
        assert_eq!(said, "true false\ntrue false\n", "{engine}");
    }
}
