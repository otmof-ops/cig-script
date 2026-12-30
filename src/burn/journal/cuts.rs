// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! A rollback is cut short at every one of its steps, as a kill does it,
//! and is done again. Whatever was reached, the second one ends with every
//! file as it was before the run. (What a power cut leaves behind that a
//! kill does not is `scripts/power-cut.py`'s to try.)

use super::*;
use std::cell::Cell;
use std::collections::BTreeMap;

thread_local! {
    /// How many more steps the rollback on this thread may take.
    static LEFT: Cell<Option<u32>> = const { Cell::new(None) };
}

/// What the process is gone with.
struct Cut;

/// One step of a rollback. The process ends here where the test says so.
pub(super) fn step() {
    LEFT.with(|left| match left.get() {
        Some(0) => {
            left.set(None);
            std::panic::resume_unwind(Box::new(Cut));
        }
        Some(n) => left.set(Some(n - 1)),
        None => {}
    });
}

#[derive(Clone, Debug)]
enum Do {
    Write(String, String),
    Append(String),
    Rm(String),
    Mkdir(String),
    Cp(String, String),
    Mv(String, String),
}

/// A folder to work in, a run's folder and a cig home, all scratch.
struct World {
    dir: tempfile::TempDir,
    old: Option<std::ffi::OsString>,
    _lock: std::sync::MutexGuard<'static, ()>,
}

impl Drop for World {
    fn drop(&mut self) {
        match self.old.take() {
            Some(v) => std::env::set_var("CIGSCRIPT_HOME", v),
            None => std::env::remove_var("CIGSCRIPT_HOME"),
        }
    }
}

const FILES: [(&str, &str); 7] = [
    ("old.txt", "as it was\n"),
    ("more.txt", "line one\n"),
    ("gone.txt", "to be removed\n"),
    ("big.bin", "0123456789abcdef"),
    ("folder/a.txt", "a\n"),
    ("folder/deep/b.txt", "b\n"),
    ("folder/deep/c.txt", "c\n"),
];

impl World {
    fn new() -> World {
        let lock = crate::burn::test_env_lock();
        let dir = tempfile::tempdir().unwrap();
        let old = std::env::var_os("CIGSCRIPT_HOME");
        std::env::set_var("CIGSCRIPT_HOME", dir.path().join("home"));
        World {
            dir,
            old,
            _lock: lock,
        }
    }

    fn work(&self) -> PathBuf {
        self.dir.path().join("work")
    }

    fn run_dir(&self) -> PathBuf {
        self.dir.path().join("20260101T000000-abcdef")
    }

    /// Everything there is in the work folder; a folder has no bytes.
    fn tree(&self) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
        let work = self.work();
        walkdir::WalkDir::new(&work)
            .min_depth(1)
            .into_iter()
            .map(|e| {
                let e = e.unwrap();
                let rel = e.path().strip_prefix(&work).unwrap().to_path_buf();
                let bytes = (!e.file_type().is_dir()).then(|| fs::read(e.path()).unwrap());
                (rel, bytes)
            })
            .collect()
    }

    /// The work folder and the run anew: `steps`, each journaled and done.
    fn run(&self, steps: &[Do]) {
        for dir in [self.work(), self.run_dir()] {
            if dir.exists() {
                fs::remove_dir_all(dir).unwrap();
            }
        }
        for (name, text) in FILES {
            let p = self.work().join(name);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        }
        let at = |p: &String| self.work().join(p);
        let mut j = Journal::open(Some(self.run_dir())).unwrap();
        for (n, step) in steps.iter().enumerate() {
            let sensitive = false;
            let op = match step {
                Do::Write(p, _) => Op::Write {
                    path: at(p),
                    sensitive,
                },
                Do::Append(p) => Op::Append {
                    path: at(p),
                    sensitive,
                },
                Do::Rm(p) => Op::Delete { path: at(p) },
                Do::Mkdir(p) => Op::Mkdir { path: at(p) },
                Do::Cp(a, b) => Op::Copy {
                    from: at(a),
                    to: at(b),
                },
                Do::Mv(a, b) => Op::Move {
                    from: at(a),
                    to: at(b),
                },
            };
            j.record(n as u64 + 1, op).unwrap();
            let folder = |p: &String| fs::create_dir_all(at(p).parent().unwrap()).unwrap();
            match step {
                Do::Write(p, text) => {
                    folder(p);
                    fs::write(at(p), text).unwrap();
                }
                Do::Append(p) => {
                    let text = fs::read_to_string(at(p)).unwrap();
                    fs::write(at(p), text + "+").unwrap();
                }
                Do::Rm(p) => remove_any(&at(p)).unwrap(),
                Do::Mkdir(p) => fs::create_dir_all(at(p)).unwrap(),
                Do::Cp(a, b) if at(a).is_dir() => copy_tree(&at(a), &at(b)).unwrap(),
                Do::Cp(a, b) => {
                    folder(b);
                    fs::copy(at(a), at(b)).unwrap();
                }
                Do::Mv(a, b) => {
                    folder(b);
                    fs::rename(at(a), at(b)).unwrap();
                }
            }
        }
        super::super::tin::sync_deferred().unwrap();
        j.write_after_state().unwrap();
    }

    /// The rollback `cig unburn` makes. `None` where it was cut short after
    /// `steps` of its steps.
    fn undo(&self, steps: Option<u32>) -> Option<RollbackReport> {
        let mut j = Journal::load(&self.run_dir()).unwrap();
        LEFT.with(|left| left.set(steps));
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let report = j.rollback_with(&mut |_| Ok(()));
            j.sweep_staging();
            report
        }));
        LEFT.with(|left| left.set(None));
        match done {
            Ok(report) => Some(report),
            Err(e) if e.is::<Cut>() => None,
            Err(e) => std::panic::resume_unwind(e),
        }
    }

    /// What a pass left, for a test that fails: the journal's marks, by the
    /// number of their entry, and the files.
    fn seen(&self, when: &str) -> String {
        let text = fs::read_to_string(self.run_dir().join("journal.jsonl")).unwrap();
        let mut out = format!("\n{when}:");
        for line in text.lines() {
            let mut v: serde_json::Value = serde_json::from_str(line).unwrap();
            if v.get("op").is_none() && v.get("format").is_none() {
                v.as_object_mut().unwrap().shift_remove("prev");
                let work = format!("{}/", self.work().display());
                out += &format!(" {}", v.to_string().replace(&work, ""));
            }
        }
        let files: Vec<_> = self
            .tree()
            .into_iter()
            .filter(|(_, b)| b.is_some())
            .collect();
        let files: Vec<_> = files.iter().map(|(p, _)| p.display().to_string()).collect();
        format!("{out}\n    {}", files.join(" "))
    }

    /// `steps` are undone, cut short after each step there is, and undone
    /// again. With `asks_nothing` the second one finds nothing in its way:
    /// it would go through without `--force`.
    fn cut_everywhere(&self, steps: &[Do], asks_nothing: bool) {
        self.run(&[]);
        let before = self.tree();
        let mut n = 0;
        loop {
            self.run(steps);
            let first = self.undo(Some(n));
            let whole = first.is_some();
            let mut j = Journal::load(&self.run_dir()).unwrap();
            if !whole && asks_nothing {
                let problems = j.verify();
                assert!(
                    problems.is_empty(),
                    "cut after {n} of {steps:?}: {problems:?}"
                );
                let changed = j.changed_since_pending().changes;
                assert!(
                    changed.is_empty(),
                    "cut after {n} of {steps:?}: {changed:?}"
                );
            }
            assert!(j.chain().intact(), "cut after {n} of {steps:?}");
            j.entries.clear();
            drop(j);
            let mut seen = self.seen("the first");
            let last = match first {
                Some(report) => report,
                None => {
                    // The second one is cut short too, and a third ends it.
                    let second = self.undo(Some(n * 7 % 23));
                    seen += &self.seen("the second");
                    second.unwrap_or_else(|| self.undo(None).unwrap())
                }
            };
            seen += &self.seen("the last");
            assert!(
                last.clean(),
                "cut after {n} of {steps:?}: {:?}",
                last.failed
            );
            let left = |p: &Path| p.to_string_lossy().contains(".cig-restore-");
            let mut now = self.tree();
            if !asks_nothing {
                now.retain(|p, _| !left(p));
            }
            assert_eq!(now, before, "cut after {n} of {steps:?}{seen}");
            if whole {
                assert!(n > 2, "a rollback of {steps:?} took {n} steps");
                return;
            }
            n += 1;
        }
    }
}

fn s(p: &str) -> String {
    p.to_string()
}

fn w(p: &str, text: &str) -> Do {
    Do::Write(s(p), s(text))
}

fn mv(a: &str, b: &str) -> Do {
    Do::Mv(s(a), s(b))
}

fn rm(p: &str) -> Do {
    Do::Rm(s(p))
}

/// The process that is gone is this one, and its staging files are its own:
/// they are taken for left over ones here.
#[test]
fn a_rollback_that_is_cut_short_anywhere_is_finished_by_the_next() {
    let world = World::new();
    let scenes: [Vec<Do>; 8] = [
        vec![w("new.txt", "1"), w("old.txt", "changed")],
        vec![
            w("old.txt", "one"),
            w("old.txt", "two"),
            Do::Append(s("old.txt")),
        ],
        vec![
            rm("folder"),
            w("folder", "a file now"),
            rm("folder"),
            w("folder/a.txt", "another"),
        ],
        // One that replaces a file by a new one, with the old one kept aside.
        vec![
            mv("old.txt", "old.txt.bak"),
            w("old.txt.new", "new"),
            mv("old.txt.new", "old.txt"),
        ],
        // The same with folders, and the old one goes.
        vec![
            w("next/a.txt", "a new a"),
            w("next/c.txt", "c"),
            mv("folder", "folder.old"),
            mv("next", "folder"),
            rm("folder.old"),
        ],
        // Where a folder has been moved to, another was: undone twice from
        // its beginning, that one would take the place of the first.
        vec![
            rm("folder/deep"),
            mv("folder", "x"),
            mv("more.txt", "folder"),
        ],
        vec![
            w("folder/a.txt", "v1"),
            mv("folder", "x"),
            w("x/a.txt", "v2"),
            mv("x", "y/z"),
        ],
        // Moved into a folder that is moved on.
        vec![
            mv("gone.txt", "folder/x"),
            mv("folder", "elsewhere"),
            Do::Mkdir(s("folder/b")),
        ],
    ];
    for steps in scenes {
        world.cut_everywhere(&steps, true);
    }
}

/// A move back that fails has not come home, and the next rollback makes it.
/// (Somebody has put a file where the folder was that it belongs to.)
#[test]
fn a_move_back_that_failed_is_made_by_the_next_rollback() {
    let world = World::new();
    let steps = [
        mv("folder/a.txt", "a.txt"),
        w("a.txt", "changed"),
        mv("more.txt", "less.txt"),
    ];
    world.run(&[]);
    let before = world.tree();
    world.run(&steps);
    let folder = world.work().join("folder");
    let aside = world.work().join("aside");
    fs::rename(&folder, &aside).unwrap();
    fs::write(&folder, "in the way").unwrap();
    let report = world.undo(None).unwrap();
    assert!(!report.clean());
    let at_home = |p: &str| fs::read_to_string(world.work().join(p)).ok();
    assert_eq!(
        at_home("a.txt").as_deref(),
        Some("a\n"),
        "it stays where it is"
    );
    assert_eq!(at_home("more.txt").as_deref(), Some("line one\n"));
    fs::remove_file(&folder).unwrap();
    fs::rename(&aside, &folder).unwrap();
    let report = world.undo(None).unwrap();
    assert!(report.clean(), "{:?}", report.failed);
    assert_eq!(world.tree(), before);
}

/// Runs that some earlier way of undoing got wrong.
#[test]
fn what_went_wrong_once_is_undone_whole() {
    let world = World::new();
    let cp = |a: &str, b: &str| Do::Cp(s(a), s(b));
    let more = |p: &str| Do::Append(s(p));
    for steps in [
        vec![
            cp("folder", "n/a.txt"),
            mv("n/a.txt", "y"),
            w("y/deep/c.txt", "2"),
            more("y/a.txt"),
            mv("y/deep", "x"),
            mv("folder", "n/folder"),
            rm("old.txt"),
            more("n/folder/deep/c.txt"),
            w("n/folder/deep/b.txt", "8"),
            cp("n/folder", "old.txt"),
            mv("old.txt/deep/c.txt", "n/x"),
            rm("x/b.txt"),
        ],
        vec![
            w("folder/deep/b.txt", "0"),
            cp("folder", "y"),
            w("n/folder", "2"),
            mv("n/folder", "y/deep/z"),
            w("y/deep/y", "5"),
            more("y/deep/c.txt"),
            mv("y", "n/folder"),
            mv("n/folder/a.txt", "n/folder/z"),
        ],
        vec![
            w("n/folder", "1"),
            mv("more.txt", "n/old.txt"),
            mv("n", "folder/x"),
            w("n/z", "11"),
        ],
        vec![
            mv("folder", "n/folder"),
            more("n/folder/deep/b.txt"),
            more("gone.txt"),
            rm("n/folder"),
            w("z", "4"),
            w("n/old.txt", "5"),
            w("big.bin", "over 6"),
            mv("z", "n/z"),
            rm("more.txt"),
            w("n/old.txt", "over 9"),
            rm("n/z"),
            mv("n", "z"),
            w("n/y", "12"),
        ],
    ] {
        world.cut_everywhere(&steps, false);
    }
}

/// A number after another, the same ones each time.
struct Dice(u64);

impl Dice {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) as usize) % n
    }
}

/// Six to fourteen steps over a few names, each of which can be done.
fn by_lot(seed: u64) -> Vec<Do> {
    let mut dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let mut files: std::collections::BTreeSet<String> = FILES.iter().map(|(p, _)| s(p)).collect();
    let mut folders: std::collections::BTreeSet<String> = [s("folder"), s("folder/deep")].into();
    let mut steps = Vec::new();
    let most = 6 + dice.below(9);
    let under = |set: &std::collections::BTreeSet<String>, d: &str| -> Vec<String> {
        let below = format!("{d}/");
        set.iter()
            .filter(|p| *p == d || p.starts_with(&below))
            .cloned()
            .collect()
    };
    while steps.len() < most {
        let name = ["x", "y", "z", "old.txt", "folder", "a.txt"][dice.below(6)];
        let base = match dice.below(3) {
            0 => String::new(),
            1 => s("n/"),
            _ if folders.is_empty() => String::new(),
            _ => format!(
                "{}/",
                folders.iter().nth(dice.below(folders.len())).unwrap()
            ),
        };
        let to = format!("{base}{name}");
        let mut above = Path::new(&to)
            .ancestors()
            .skip(1)
            .filter_map(|p| p.to_str());
        let free =
            !files.contains(&to) && !folders.contains(&to) && !above.any(|p| files.contains(p));
        let file = files.iter().nth(dice.below(files.len().max(1))).cloned();
        let folder = folders
            .iter()
            .nth(dice.below(folders.len().max(1)))
            .cloned();
        let grow = |folders: &mut std::collections::BTreeSet<String>, p: &str| {
            for a in Path::new(p).ancestors().skip(1).filter_map(|p| p.to_str()) {
                if !a.is_empty() {
                    folders.insert(s(a));
                }
            }
        };
        match (dice.below(10), file, folder) {
            (0 | 1, _, _) if free => {
                grow(&mut folders, &to);
                files.insert(to.clone());
                steps.push(Do::Write(to, format!("{}", steps.len())));
            }
            (2, Some(f), _) => steps.push(Do::Write(f, format!("over {}", steps.len()))),
            (3, Some(f), _) => steps.push(Do::Append(f)),
            (4, Some(f), _) => {
                files.remove(&f);
                steps.push(Do::Rm(f));
            }
            (5 | 6, Some(f), _) if free => {
                grow(&mut folders, &to);
                files.remove(&f);
                files.insert(to.clone());
                steps.push(Do::Mv(f, to));
            }
            (n @ (7..=9), _, Some(d)) if n == 7 || free && !to.starts_with(&format!("{d}/")) => {
                let (fs, ds) = (under(&files, &d), under(&folders, &d));
                if n != 7 {
                    grow(&mut folders, &to);
                    let there = |p: &String| format!("{to}{}", &p[d.len()..]);
                    files.extend(fs.iter().map(there));
                    folders.extend(ds.iter().map(there));
                }
                if n != 9 {
                    files.retain(|p| !fs.contains(p));
                    folders.retain(|p| !ds.contains(p));
                }
                steps.push(match n {
                    7 => Do::Rm(d),
                    8 => Do::Mv(d, to),
                    _ => Do::Cp(d, to),
                });
            }
            _ => {}
        }
    }
    steps
}

/// Runs by lot, with files and folders that are moved into each other. A
/// second rollback may ask for `--force` here, and with it every file is as
/// it was.
#[test]
fn a_run_by_lot_is_undone_whole_wherever_its_rollback_was_cut_short() {
    let world = World::new();
    // Others than these: `CIG_CUT_RUNS=FROM:COUNT`.
    let asked = std::env::var("CIG_CUT_RUNS").unwrap_or("1:24".to_string());
    let (from, count) = asked.split_once(':').expect("FROM:COUNT");
    let (from, count): (u64, u64) = (from.parse().unwrap(), count.parse().unwrap());
    for seed in from..from + count {
        world.cut_everywhere(&by_lot(seed), false);
    }
}
