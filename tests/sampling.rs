// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! An ordinary `cig run` on the VM samples itself and keeps what it found
//! (decision 0004): what lands under the tin, when it stops being
//! written, and which runs leave nothing.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

mod corpus_run;
use corpus_run::{sandboxed, Tin};

/// About 120,000 steps in the top level's loop: seven samples.
const LOOP: &str = "roll t = 0\nfor i in 0..60000 {\n  t = t + 1\n}\nexhale t\n";

/// A tin and a folder with `loop.cig` in it.
struct Place {
    tin: Tin,
    cwd: tempfile::TempDir,
}

impl Place {
    fn new() -> Place {
        let cwd = tempfile::tempdir().expect("tempdir");
        fs::write(cwd.path().join("loop.cig"), LOOP).expect("the script");
        Place {
            tin: Tin::new(),
            cwd,
        }
    }

    fn cig(&self, args: &[&str], vars: &[(&str, &str)]) -> Command {
        let mut command = sandboxed(
            Path::new(env!("CARGO_BIN_EXE_cig")),
            self.cwd.path(),
            &self.tin,
        );
        command.args(args).env_remove("CIG_PROFILE");
        for (name, value) in vars {
            command.env(name, value);
        }
        command
    }

    /// The exit status, standard output and standard error of `cig ARGS`.
    fn run(&self, args: &[&str], vars: &[(&str, &str)]) -> (i32, String, String) {
        let out = self.cig(args, vars).output().expect("cig runs");
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    /// Every file under the tin's profiles' folder, by path.
    fn kept(&self) -> Vec<PathBuf> {
        fn walk(dir: &Path, under: bool, out: &mut Vec<PathBuf>) {
            let Ok(entries) = fs::read_dir(dir) else {
                return;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let profiles = under || entry.file_name() == "profiles";
                if path.is_dir() {
                    walk(&path, profiles, out);
                } else if under {
                    out.push(path);
                }
            }
        }
        let mut out = Vec::new();
        walk(self.tin.dir.path(), false, &mut out);
        out.sort();
        out
    }

    /// What `cig __feedback --kept loop.cig` prints.
    fn printed(&self) -> String {
        let (code, stdout, stderr) = self.run(&["__feedback", "--kept", "loop.cig"], &[]);
        assert_eq!(code, 0, "{stderr}");
        stdout
    }
}

/// A file's bytes, and what tells a write of the same bytes from none.
fn state(path: &Path) -> (Vec<u8>, std::time::SystemTime, u64) {
    let meta = fs::metadata(path).expect("the profile");
    #[cfg(unix)]
    let inode = std::os::unix::fs::MetadataExt::ino(&meta);
    #[cfg(not(unix))]
    let inode = 0;
    (
        fs::read(path).expect("reads"),
        meta.modified().expect("a time"),
        inode,
    )
}

const RUN: [&str; 4] = ["run", "--engine", "vm", "loop.cig"];

#[test]
fn an_ordinary_run_keeps_what_it_found_and_a_script_run_again_settles_and_writes_no_more() {
    let place = Place::new();
    assert_eq!(place.printed(), "kept: none\n");
    // The first run lowers the script, keeps its module, and keeps a profile.
    let (code, stdout, stderr) = place.run(&RUN, &[]);
    assert_eq!((code, stdout.as_str()), (0, "60000\n"), "{stderr}");
    let kept = place.kept();
    assert_eq!(kept.len(), 1, "{kept:?}");
    let first = place.printed();
    assert!(
        first.contains(" quantum=2039 window=256 warm=4 "),
        "{first}"
    );
    assert!(first.contains(" judged=- maker=- "), "{first}");
    let top = first
        .lines()
        .find(|l| l.starts_with("fn0 "))
        .expect("the top level");
    assert!(top.contains("samples=2^2"), "seven samples: {first}");
    assert!(
        !top.contains("settled"),
        "a first record is not settled: {first}"
    );
    assert!(first.lines().any(|l| l.ends_with("loop 2^2")), "{first}");
    assert!(first.lines().any(|l| l.contains(" operands ")), "{first}");
    // The second records once more, which adds nothing, and settles it.
    let (code, stdout, _) = place.run(&RUN, &[]);
    assert_eq!((code, stdout.as_str()), (0, "60000\n"));
    let second = place.printed();
    let top = second
        .lines()
        .find(|l| l.starts_with("fn0 "))
        .expect("the top level");
    assert!(top.contains("settled"), "{second}");
    let sites = |text: &str| -> Vec<String> {
        text.lines()
            .filter(|l| l.starts_with("  "))
            .map(str::to_string)
            .collect()
    };
    assert_eq!(
        sites(&second),
        sites(&first),
        "no site the first run lacked"
    );
    // From the third on nothing is written: the same file, untouched.
    let settled = state(&kept[0]);
    for run in 3..=5 {
        let (code, stdout, _) = place.run(&RUN, &[]);
        assert_eq!((code, stdout.as_str()), (0, "60000\n"));
        assert_eq!(state(&kept[0]), settled, "run {run} wrote");
        assert_eq!(place.kept(), kept, "run {run}");
    }
    // In another tin the same script takes the same samples and keeps the
    // same profile (the file's MAC is under that tin's own key).
    let other = Place::new();
    other.run(&RUN, &[]);
    assert_eq!(other.printed(), first);
    other.run(&RUN, &[]);
    assert_eq!(other.printed(), second);
}

#[test]
fn a_script_cannot_tell_a_sampled_run_from_one_that_is_not() {
    // No budget, some that end while the script runs, and one a step short of
    // its end; then the first sample's own step, 16,381, the step on each side
    // of it, one inside the recording it asks for, and the last ones of that;
    // and the same at the sample that asks for the next one, eight times 2,039
    // steps on.
    let place = Place::new();
    for budget in [
        "0", "40000", "100000", "120003", "16380", "16381", "16382", "16500", "16637", "16638",
        "32692", "32693", "32694", "32800", "32949", "32950",
    ] {
        let args = ["run", "--engine", "vm", "--max-steps", budget, "loop.cig"];
        let off = place.run(&args, &[("CIG_PROFILE", "off")]);
        assert!(place.kept().is_empty(), "the setting is off");
        let on = other_runs(&args);
        assert_eq!(strip(&on), strip(&off), "budget {budget}");
    }
}

/// `cig ARGS` twice in a tin of its own with the setting on: the first run
/// keeps the module and a profile, the second reads both.
fn other_runs(args: &[&str]) -> (i32, String, String) {
    let place = Place::new();
    let first = place.run(args, &[]);
    let second = place.run(args, &[]);
    assert_eq!(strip(&first), strip(&second));
    second
}

/// A run's status, output and errors without the run's id, which no two
/// runs share.
fn strip(ran: &(i32, String, String)) -> (i32, String, String) {
    let words = |text: &str| {
        let keep = |w: &&str| {
            !corpus_run::is_run_id(w.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-'))
        };
        text.lines()
            .map(|l| l.split(' ').filter(keep).collect::<Vec<_>>().join(" "))
            .collect::<Vec<_>>()
            .join("\n")
    };
    (ran.0, ran.1.clone(), words(&ran.2))
}

#[test]
fn nothing_is_kept_with_the_setting_off_for_a_script_on_standard_input_on_the_tree_walker_or_by_feedback(
) {
    let place = Place::new();
    let none = |what: &str| assert!(place.kept().is_empty(), "{what}: {:?}", place.kept());
    // The setting off, by the variable and by the config: the module is
    // kept by the first run, so the others would sample.
    for _ in 0..3 {
        let (code, stdout, _) = place.run(&RUN, &[("CIG_PROFILE", "off")]);
        assert_eq!((code, stdout.as_str()), (0, "60000\n"));
    }
    none("CIG_PROFILE=off");
    let (code, _, stderr) = place.run(&["config", "profile", "off"], &[]);
    assert_eq!(code, 0, "{stderr}");
    for _ in 0..2 {
        place.run(&RUN, &[]);
    }
    none("cig config profile off");
    let (code, _, stderr) = place.run(&["config", "profile", "on"], &[]);
    assert_eq!(code, 0, "{stderr}");
    // The tree-walker takes no sample.
    place.run(&["run", "--engine", "tree", "loop.cig"], &[]);
    none("the tree-walker");
    // `cig __feedback` records the run itself and keeps nothing.
    let (code, _, stderr) = place.run(&["__feedback", "loop.cig"], &[]);
    assert_eq!(code, 0, "{stderr}");
    none("cig __feedback");
    // A script read from standard input, here from a file the shell would
    // have opened for it: its module is kept under `--engine vm` like any
    // other, so its runs are sampled, and no profile is kept for them.
    #[cfg(unix)]
    for run in 0..3 {
        let text = fs::File::open(place.cwd.path().join("loop.cig")).expect("opens");
        let out = place
            .cig(&["run", "--engine", "vm", "/dev/stdin"], &[])
            .stdin(Stdio::from(text))
            .output()
            .expect("cig runs");
        let said = String::from_utf8_lossy(&out.stdout);
        assert_eq!(
            said,
            "60000\n",
            "run {run}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        none("a script on standard input");
    }
    // A dry run: what its burns return only stands in for an answer.
    for _ in 0..3 {
        let dry = ["run", "--dry-run", "--engine", "vm", "loop.cig"];
        let (code, stdout, stderr) = place.run(&dry, &[]);
        assert_eq!(code, 0, "{stderr}");
        assert!(stdout.starts_with("60000\n"), "{stdout}");
    }
    none("a dry run");
    // The control: the same text from its file, with the setting on.
    let (code, stdout, _) = place.run(&RUN, &[]);
    assert_eq!((code, stdout.as_str()), (0, "60000\n"));
    assert_eq!(place.kept().len(), 1, "{:?}", place.kept());
}

/// A home that was filled and is then read and never written, as one baked
/// into an image is: its modules open and nothing can be kept. A run finds
/// that out once, at the first warm function, and records nothing for a
/// file it could not write.
#[cfg(unix)]
#[test]
fn a_tin_that_can_only_be_read_is_not_recorded_for() {
    use std::os::unix::fs::PermissionsExt;
    let place = Place::new();
    let (code, _, stderr) = place.run(&RUN, &[("CIG_PROFILE", "off")]);
    assert_eq!(code, 0, "{stderr}");
    // The folder the profiles lie in is there, and closed.
    let modules = |dir: &Path| fs::read_dir(dir.join("modules")).is_ok();
    let tin = std::iter::once(place.tin.dir.path().to_path_buf())
        .chain(["tin", "home/tin", ".cigscript/tin"].map(|p| place.tin.dir.path().join(p)))
        .find(|dir| modules(dir))
        .expect("the tin holds the module");
    let profiles = tin.join("profiles");
    fs::create_dir_all(&profiles).expect("the folder");
    let to = |mode| fs::set_permissions(&profiles, fs::Permissions::from_mode(mode)).expect("mode");
    to(0o500);
    if fs::write(profiles.join("probe"), "").is_ok() {
        // Root writes where it likes, and there is nothing to see.
        to(0o700);
        return;
    }
    for _ in 0..3 {
        let (code, stdout, stderr) = place.run(&RUN, &[]);
        assert_eq!((code, stdout.as_str()), (0, "60000\n"), "{stderr}");
        assert_eq!(stderr, "", "it fails no run and says nothing");
    }
    to(0o700);
    assert!(place.kept().is_empty());
    // Written again, the next runs keep what they find.
    place.run(&RUN, &[]);
    assert_eq!(place.kept().len(), 1);
}

#[test]
fn runs_at_once_leave_a_whole_profile() {
    let place = Place::new();
    for round in 0..3 {
        let children: Vec<_> = (0..6)
            .map(|_| {
                place
                    .cig(&RUN, &[])
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .expect("cig starts")
            })
            .collect();
        for child in children {
            let out = child.wait_with_output().expect("cig ends");
            assert_eq!(
                String::from_utf8_lossy(&out.stdout),
                "60000\n",
                "round {round}"
            );
        }
        // One file, no leftover of a write, and it reads back whole.
        let kept = place.kept();
        assert_eq!(kept.len(), 1, "round {round}: {kept:?}");
        let printed = place.printed();
        let top = printed.lines().find(|l| l.starts_with("fn0 "));
        assert!(
            top.is_some_and(|l| l.contains("samples=2^2")),
            "round {round}: {printed}"
        );
    }
    // And the script settles as one run after another settles it.
    place.run(&RUN, &[]);
    let kept = place.kept();
    let settled = state(&kept[0]);
    assert!(place.printed().contains("settled"));
    place.run(&RUN, &[]);
    assert_eq!(state(&kept[0]), settled);
}
