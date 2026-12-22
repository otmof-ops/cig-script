// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! #348: a script that ran on one release of cig runs the same on the
//! next (`docs/COMPATIBILITY.md`). With `CIG_CORPUS_AGAINST=<another cig>`
//! every script of the corpus runs on that cig and on this build, and the
//! two are held to the same in everything a run leaves, by the comparison
//! `tests/engines.rs` holds the engines to each other with
//! (`tests/corpus_run`). Without the variable there is nothing to compare
//! with: the test says so and passes. `release.yml` sets it to the release
//! before the one it builds, and publishes nothing when this fails.
//!
//! **How a script runs.** Three ways, on each cig: as a dry run; as a real
//! run in a fresh folder; and as a real run three times in one tin, which
//! is how this build's default engine reaches the VM (a first sighting, a
//! second that lowers the script, a third on the VM). No engine is named
//! on either side: what a user gets.
//!
//! **What is no difference.** The wording of a message: a diagnostic is
//! held by its code, its kind and its position
//! (`corpus_run::without_prose`, `corpus_run::LEFT_OUT`). And a script that
//! needs a newer cig than the other side: [`needs_newer`] says how one is
//! known. Of such a script, what it exhaled before the other cig stopped
//! is still held.
//!
//! **What is meant has a row** in `tests/release_corpus.toml`: the script,
//! the part of its run that differs, the change that made it and the
//! heading of the release notes it is under. A difference with no row
//! fails. A row that matched nothing is said, and fails once the release
//! it was written for is the cig compared with.
//!
//! **The corpus** is that of `tests/engines.rs` and every other `.cig` of
//! the repository ([`LEFT_ALONE`] names the ones left out).
//! `CIG_CORPUS_EXTRA=<folder>` adds every `.cig` under a folder.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;

mod corpus_run;
use corpus_run::{
    apart, corpus, diagnostic_head, root, sandboxed, start_on, Apart, Ran, Tin, PARTS,
};

/// The variable that names the other cig.
const AGAINST: &str = "CIG_CORPUS_AGAINST";
/// The variable that names a folder of more scripts.
const EXTRA: &str = "CIG_CORPUS_EXTRA";
/// The variable that says how many scripts run at once.
const JOBS: &str = "CIG_CORPUS_JOBS";

/// The scripts of the repository that are not in the corpus, each with the
/// reason. Every other `.cig` of the repository is in it.
const LEFT_ALONE: [(&str, &str); 0] = [];

/// What one run of cig may take. The longest script of the corpus takes
/// about six seconds in a debug build.
const LIMIT: Duration = Duration::from_secs(300);

/// A version of cig, as `cig --version` and a row's `release` write one.
type Version = (u64, u64, u64);

fn version(text: &str) -> Option<Version> {
    let mut parts = text.trim().trim_start_matches('v').splitn(3, '.');
    let mut next = || parts.next()?.parse::<u64>().ok();
    Some((next()?, next()?, next()?))
}

/// A script of the corpus: where it is, the name it is known by, and its
/// step budget (`""` is the budget of the cig that runs it).
#[derive(Clone, Debug)]
struct Script {
    path: PathBuf,
    name: String,
    budget: &'static str,
}

/// Every `.cig` under `dir`, in the order of their paths. Build folders
/// and hidden folders are not looked in.
fn scripts_under(dir: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let mut entries: Vec<PathBuf> = fs::read_dir(dir)
            .map(|d| d.filter_map(|e| e.ok().map(|e| e.path())).collect())
            .unwrap_or_default();
        entries.sort();
        for p in entries {
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            if p.is_dir() {
                if name != "target" && !name.starts_with('.') {
                    walk(&p, out);
                }
            } else if p.extension().is_some_and(|x| x == "cig") {
                out.push(p);
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, &mut out);
    out
}

/// The corpus: that of `tests/engines.rs`, with the budgets it gives;
/// every other `.cig` of the repository but those [`LEFT_ALONE`] names;
/// and every `.cig` under `extra`. A benchmark program runs with no step
/// budget, as `cig bench` runs it; any other script that is not of the
/// engines' corpus runs with the budget of the cig that runs it. The burn
/// programs are written out under the folder returned with the corpus.
fn whole_corpus(extra: Option<&Path>) -> (Vec<Script>, tempfile::TempDir) {
    let (engines, written) = corpus();
    let mut scripts: Vec<Script> = engines
        .into_iter()
        .map(|(path, name, budget)| Script { path, name, budget })
        .collect();
    let known: BTreeSet<PathBuf> = scripts.iter().map(|s| s.path.clone()).collect();
    for path in scripts_under(&root()) {
        let name = path
            .strip_prefix(root())
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        if known.contains(&path) || LEFT_ALONE.iter().any(|(left, _)| *left == name) {
            continue;
        }
        let budget = if name.starts_with("bench/") { "0" } else { "" };
        scripts.push(Script { path, name, budget });
    }
    if let Some(extra) = extra {
        for path in scripts_under(extra) {
            let name = path.strip_prefix(extra).unwrap_or(&path).to_string_lossy();
            let name = format!("{EXTRA}: {}", name.replace('\\', "/"));
            scripts.push(Script {
                path,
                name,
                budget: "",
            });
        }
    }
    (scripts, written)
}

/// The three ways a script is run on each cig.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    Dry,
    Real,
    Thrice,
}

const WAYS: [Way; 3] = [Way::Dry, Way::Real, Way::Thrice];

/// The runs of one script one way on one cig, with the tin they ran in.
struct Runs {
    rans: Vec<Ran>,
    tin: Tin,
}

/// `script` run `way` on the `cig` at `cig`, in a tin of its own. The
/// lowering this build's default engine leaves to a process of its own is
/// waited for (`CIG_AUTO_LOWER=wait`), so the third of three runs finds
/// the module; a cig that does not know the variable reads past it.
fn run(cig: &Path, script: &Script, way: Way, vars: &[(&str, &str)]) -> Runs {
    let tin = Tin::new();
    let mut all = vec![("CIG_AUTO_LOWER", "wait")];
    all.extend_from_slice(vars);
    let (args, times): (&[&str], usize) = match way {
        Way::Dry => (&["run", "--dry-run"], 1),
        Way::Real => (&["run"], 1),
        Way::Thrice => (&["run"], 3),
    };
    let rans = (0..times)
        .map(|_| start_on(cig, LIMIT, &script.path, script.budget, args, &all, &tin))
        .collect();
    Runs { rans, tin }
}

/// What a run is called in a report.
fn way_name(way: Way, turn: usize) -> String {
    match way {
        Way::Dry => "a dry run".to_string(),
        Way::Real => "a real run".to_string(),
        Way::Thrice => format!("run {} of three in one tin", turn + 1),
    }
}

/// What `cig <args>` prints on the `cig` at `cig`, run in a folder and a
/// tin of its own.
fn says(cig: &Path, args: &[&str]) -> String {
    let tin = Tin::new();
    let cwd = tempfile::tempdir().expect("tempdir");
    let out = sandboxed(cig, cwd.path(), &tin)
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap_or_else(|e| panic!("{}: {e}", cig.display()));
    assert!(
        out.status.success(),
        "{} {args:?}: {}",
        cig.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).to_string()
}

/// One cig of the two: where it is, its version, and the names of its
/// library (`cig language --json`: `fs.read_text`, `list.repeat`, `len`).
struct Cig {
    path: PathBuf,
    version: Version,
    library: BTreeSet<String>,
}

impl Cig {
    fn at(path: &Path) -> Cig {
        let said = says(path, &["--version"]);
        let version = said
            .split_whitespace()
            .find_map(version)
            .unwrap_or_else(|| panic!("{}: `--version` printed {said:?}", path.display()));
        let language: serde_json::Value =
            serde_json::from_str(&says(path, &["language", "--json"]))
                .unwrap_or_else(|e| panic!("{}: `language --json`: {e}", path.display()));
        let library = language["library"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|group| group["functions"].as_array().into_iter().flatten())
            .filter_map(|f| f["name"].as_str().map(str::to_string))
            .collect();
        Cig {
            path: path.to_path_buf(),
            version,
            library,
        }
    }
}

/// The codes a cig stops with at a name it does not have: an unknown name
/// (`E301`), a module without that function (`E307`), a value without
/// that method (`E404`).
const NOT_KNOWN: [&str; 3] = ["E301", "E307", "E404"];

/// The diagnostic a run stopped on, as its standard error has it: the
/// code, and the line of the script the `-->` line under it names.
fn stopped_on(ran: &Ran) -> Option<(String, usize)> {
    let mut lines = ran.stderr.lines();
    let code = lines.find_map(|l| diagnostic_head(l).map(|(_, code)| code.to_string()))?;
    let at = lines.next()?.strip_prefix("  --> ")?;
    let mut back = at.rsplitn(3, ':');
    let (_col, line) = (back.next()?, back.next()?);
    Some((code, line.parse().ok()?))
}

/// Whether `line` of a script calls `name` of the library. A method
/// (`list.repeat`: the kind of a value, not a module) is called as
/// `.repeat(` on anything; a function as its whole name and `(`, with
/// nothing before it that makes it the end of another name.
fn calls(line: &str, name: &str) -> bool {
    const KINDS: [&str; 3] = ["string.", "list.", "map."];
    if let Some(method) = KINDS.iter().find_map(|kind| name.strip_prefix(kind)) {
        return line.contains(&format!(".{method}("));
    }
    let call = format!("{name}(");
    line.match_indices(&call).any(|(at, _)| {
        !line[..at]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.')
    })
}

/// Why `script` needs a newer cig than `old`, when it does. Such a script
/// is no difference: a release may add to the language and the library,
/// and a script that uses what it added never ran on the release before.
/// The test knows one in two ways, and by nothing a message says:
///
/// - this build says so: `needs`, the lowest version that has every
///   statement, option and function of the script that `cig check --json`
///   knows the release of (`src/since.rs`), is above the other cig's
///   version;
/// - or the other cig stopped, in `was`, with a code that says it does
///   not have a name ([`NOT_KNOWN`]), on a line of the script that calls
///   something this build's library has and the other's has not, and this
///   build, in `now`, did not stop there with that code.
fn needs_newer(
    script: &Path,
    needs: Option<Version>,
    old: &Cig,
    new: &Cig,
    was: &Ran,
    now: &Ran,
) -> Option<String> {
    if let Some(needs) = needs.filter(|needs| *needs > old.version) {
        return Some(format!(
            "this build says it needs cig {}.{}.{}",
            needs.0, needs.1, needs.2
        ));
    }
    let (code, line) = stopped_on(was)?;
    if !NOT_KNOWN.contains(&code.as_str()) || stopped_on(now) == Some((code.clone(), line)) {
        return None;
    }
    let source = fs::read_to_string(script).ok()?;
    let text = source.lines().nth(line.checked_sub(1)?)?;
    // A method is called on any value, so `.count(` may be a list's or a
    // string's: every name the line can mean is given.
    let names: Vec<&str> = new
        .library
        .difference(&old.library)
        .filter(|name| calls(text, name))
        .map(String::as_str)
        .collect();
    (!names.is_empty()).then(|| {
        format!(
            "line {line} calls `{}`, which the other cig does not have ({code} there)",
            names.join("` or `")
        )
    })
}

/// Of a script that needs a newer cig than the other: the difference in
/// what it exhaled, when this build's output does not begin with what the
/// other cig exhaled before it stopped. The rest of such a run is not
/// compared; this much of it is the same script doing the same thing.
fn began_otherwise(parts: Vec<Apart>, was: &Ran, now: &Ran) -> Option<Apart> {
    let output = |ran: &Ran| {
        let mut parts = ran.across().into_iter();
        parts
            .find(|(part, _)| *part == "output")
            .map(|(_, text)| text)
    };
    if output(now)?.starts_with(&output(was)?) {
        return None;
    }
    parts.into_iter().find(|a| a.part == "output")
}

/// The lowest version `cig check --json` on this build says `script`
/// needs, when it says one.
fn needs_of(this: &Path, script: &Script) -> Option<Version> {
    let tin = Tin::new();
    let args = ["check", "--json"];
    let ran = start_on(this, LIMIT, &script.path, script.budget, &args, &[], &tin);
    let said: serde_json::Value = serde_json::from_str(ran.stdout.trim()).ok()?;
    version(said["needs"].as_str()?)
}

/// A row of the allow list: a difference that is meant.
#[derive(Clone, Debug, PartialEq)]
struct Row {
    /// The script, by its name in the corpus, or `*` for any.
    script: String,
    /// The part of the run that differs ([`PARTS`]).
    differs: String,
    /// Text the first line that differs has on the other cig, and on this
    /// build; either may be left out, and `*` needs one.
    old: Option<String>,
    new: Option<String>,
    /// The change that made it: an issue (`#336`) or the heading of its
    /// CHANGELOG entry.
    because: String,
    /// The heading of the release notes it is under.
    heading: String,
    /// The release it is for.
    release: String,
}

impl Row {
    fn takes(&self, script: &str, a: &Apart) -> bool {
        let has =
            |want: &Option<String>, line: &str| want.as_ref().is_none_or(|w| line.contains(w));
        (self.script == "*" || self.script == script)
            && self.differs == a.part
            && has(&self.old, &a.old)
            && has(&self.new, &a.new)
    }
}

/// The headings of the release notes a row may be under: the ones for
/// what a script that ran can see of a release (`docs/COMPATIBILITY.md`).
const ROW_HEADINGS: [&str; 4] = [
    "Fixes that change what a script did",
    "Now refused",
    "Deprecated",
    "Messages",
];

/// The rows of an allow list, or what is wrong with it: a key that is not
/// one of a row's, a row without one it needs, a part or a heading that
/// is not one of the list, a release that is no version, `*` with no line
/// to know the difference by.
fn rows_of(text: &str) -> Result<Vec<Row>, String> {
    let doc: toml::Table = text.parse().map_err(|e| format!("not TOML: {e}"))?;
    if let Some(key) = doc.keys().find(|k| *k != "meant") {
        return Err(format!(
            "`{key}` is not a key of the allow list: rows are `[[meant]]`"
        ));
    }
    let listed = match doc.get("meant") {
        None => return Ok(Vec::new()),
        Some(toml::Value::Array(rows)) => rows,
        Some(_) => return Err("`meant` is not a list of rows: write `[[meant]]`".to_string()),
    };
    let mut rows = Vec::new();
    for (i, row) in listed.iter().enumerate() {
        let n = i + 1;
        let table = row
            .as_table()
            .ok_or_else(|| format!("row {n} is not a table"))?;
        const KEYS: [&str; 7] = [
            "script", "differs", "old", "new", "because", "heading", "release",
        ];
        if let Some(key) = table.keys().find(|k| !KEYS.contains(&k.as_str())) {
            return Err(format!("row {n}: `{key}` is not a key of a row ({KEYS:?})"));
        }
        let text_of = |key: &str| match table.get(key) {
            None => Ok(None),
            Some(toml::Value::String(s)) if !s.trim().is_empty() => Ok(Some(s.clone())),
            Some(_) => Err(format!(
                "row {n}: `{key}` is not a text with something in it"
            )),
        };
        let needed = |key: &str| text_of(key)?.ok_or_else(|| format!("row {n}: no `{key}`"));
        let row = Row {
            script: needed("script")?,
            differs: needed("differs")?,
            old: text_of("old")?,
            new: text_of("new")?,
            because: needed("because")?,
            heading: needed("heading")?,
            release: needed("release")?,
        };
        if !PARTS.iter().any(|(part, _)| *part == row.differs) {
            let parts: Vec<&str> = PARTS.iter().map(|(part, _)| *part).collect();
            return Err(format!(
                "row {n}: `differs = {:?}` is not a part of a run ({parts:?})",
                row.differs
            ));
        }
        if !ROW_HEADINGS.contains(&row.heading.as_str()) {
            return Err(format!(
                "row {n}: `heading = {:?}` is not a heading a script's difference goes under ({ROW_HEADINGS:?})",
                row.heading
            ));
        }
        if version(&row.release).is_none() {
            return Err(format!(
                "row {n}: `release = {:?}` is not a version (write 1.26.0)",
                row.release
            ));
        }
        if row.script == "*" && row.old.is_none() && row.new.is_none() {
            return Err(format!(
                "row {n}: `script = \"*\"` needs `old` or `new`, the line the difference is known by"
            ));
        }
        rows.push(row);
    }
    Ok(rows)
}

/// One difference found: the script, the way it ran, and the part.
#[derive(Clone, Debug, PartialEq)]
struct Found {
    script: String,
    way: String,
    apart: Apart,
}

impl Found {
    fn said(&self) -> String {
        let what = PARTS
            .iter()
            .find(|(part, _)| *part == self.apart.part)
            .map(|(_, what)| *what)
            .unwrap_or_default();
        // One side with no such line is the side that stopped sooner.
        let line = |text: &str| match text {
            "" => "(nothing: it ends before this line)".to_string(),
            text => text.to_string(),
        };
        format!(
            "{} ({}): `{}` differs ({what}), line {}:\n    the other cig: {}\n    this build:    {}",
            self.script,
            self.way,
            self.apart.part,
            self.apart.line,
            line(&self.apart.old),
            line(&self.apart.new)
        )
    }
}

/// What the differences found and the rows of the allow list come to.
#[derive(Debug, Default, PartialEq)]
struct Verdict {
    /// Differences no row takes: each fails the comparison.
    unlisted: Vec<String>,
    /// Rows that took nothing, for a release still to come: said.
    idle: Vec<String>,
    /// Rows that took nothing and whose release is the cig compared with,
    /// or older: the change they name can no longer show, and each fails.
    stale: Vec<String>,
    /// How many differences a row took.
    meant: usize,
}

/// The verdict on `found` under `rows`, compared with a cig of version
/// `other`.
fn verdict(found: &[Found], rows: &[Row], other: Version) -> Verdict {
    let mut v = Verdict::default();
    let mut used = vec![false; rows.len()];
    for f in found {
        match rows.iter().position(|row| row.takes(&f.script, &f.apart)) {
            Some(i) => {
                used[i] = true;
                v.meant += 1;
            }
            None => v.unlisted.push(f.said()),
        }
    }
    for (row, _) in rows.iter().zip(&used).filter(|(_, used)| !**used) {
        let said = format!(
            "`{}` of {} (because: {}; for {}) matched nothing",
            row.differs, row.script, row.because, row.release
        );
        if version(&row.release).is_some_and(|release| release <= other) {
            v.stale.push(said);
        } else {
            v.idle.push(said);
        }
    }
    v
}

/// What comparing the corpus on two cigs came to.
#[derive(Default)]
struct Compared {
    found: Vec<Found>,
    /// Scripts that need a newer cig than the other, each with how it is
    /// known: held in what they exhaled before the other cig stopped, and
    /// in nothing after.
    newer: Vec<(String, String)>,
    /// Runs compared, and scripts whose third run in one tin this build's
    /// VM ran.
    runs: usize,
    on_the_vm: usize,
}

/// Every script of `scripts` on `old` and on `new`, each of the three
/// ways, `jobs` scripts at a time.
fn compare(scripts: &[Script], old: &Cig, new: &Cig, jobs: usize) -> Compared {
    let next = AtomicUsize::new(0);
    let all = Mutex::new(Compared::default());
    std::thread::scope(|scope| {
        for _ in 0..jobs.max(1) {
            scope.spawn(|| {
                while let Some(script) = scripts.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let one = compare_one(script, old, new);
                    let mut all = all.lock().expect("no job panicked");
                    all.found.extend(one.found);
                    all.newer.extend(one.newer);
                    all.runs += one.runs;
                    all.on_the_vm += one.on_the_vm;
                }
            });
        }
    });
    let mut all = all.into_inner().expect("no job panicked");
    all.found
        .sort_by(|a, b| (&a.script, &a.way, a.apart.part).cmp(&(&b.script, &b.way, b.apart.part)));
    all.newer.sort();
    all
}

fn compare_one(script: &Script, old: &Cig, new: &Cig) -> Compared {
    let mut one = Compared::default();
    let needs = needs_of(&new.path, script);
    for way in WAYS {
        let was = run(&old.path, script, way, &[]);
        let now = run(&new.path, script, way, &[]);
        if way == Way::Thrice {
            let third = now.tin.engines().into_iter().nth(2);
            one.on_the_vm += usize::from(third.is_some_and(|e| e["engine"] == "vm"));
        }
        for (turn, (a, b)) in was.rans.iter().zip(&now.rans).enumerate() {
            one.runs += 1;
            let parts = apart(a, b);
            if parts.is_empty() {
                continue;
            }
            if let Some(why) = needs_newer(&script.path, needs, old, new, a, b) {
                if !one.newer.iter().any(|(name, _)| *name == script.name) {
                    one.newer.push((script.name.clone(), why));
                }
                // What it exhaled before the other cig stopped is still held.
                one.found
                    .extend(began_otherwise(parts, a, b).map(|apart| Found {
                        script: script.name.clone(),
                        way: way_name(way, turn),
                        apart,
                    }));
                continue;
            }
            one.found.extend(parts.into_iter().map(|apart| Found {
                script: script.name.clone(),
                way: way_name(way, turn),
                apart,
            }));
        }
    }
    one
}

/// How many scripts run at once: `CIG_CORPUS_JOBS`, or half the
/// processors this process may use, eight at most.
fn jobs() -> usize {
    std::env::var(JOBS)
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or_else(|| {
            let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
            (cores / 2).clamp(1, 8)
        })
}

fn allow_list() -> Vec<Row> {
    let path = root().join("tests/release_corpus.toml");
    let text = fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    rows_of(&text).unwrap_or_else(|e| panic!("tests/release_corpus.toml: {e}"))
}

#[test]
fn the_corpus_runs_on_this_build_as_it_ran_on_the_other_cig() {
    let Some(against) = std::env::var_os(AGAINST) else {
        println!(
            "nothing to compare with: {AGAINST} is not set, so no script was run (release.yml sets it to the release before)"
        );
        return;
    };
    // Set and empty is a caller that lost the path: it does not pass by
    // comparing nothing.
    assert!(
        !against.is_empty(),
        "{AGAINST} is set and names no cig: give it the path of another cig, or unset it"
    );
    // The runs change folder, so the cig is named from the root.
    let against = fs::canonicalize(&against)
        .unwrap_or_else(|e| panic!("{AGAINST}={}: {e}", Path::new(&against).display()));
    let extra = std::env::var_os(EXTRA)
        .filter(|v| !v.is_empty())
        .map(|dir| {
            fs::canonicalize(&dir)
                .unwrap_or_else(|e| panic!("{EXTRA}={}: {e}", Path::new(&dir).display()))
        });
    let old = Cig::at(&against);
    let new = Cig::at(Path::new(env!("CARGO_BIN_EXE_cig")));
    let (scripts, _written) = whole_corpus(extra.as_deref());
    let rows = allow_list();
    let compared = compare(&scripts, &old, &new, jobs());
    let v = verdict(&compared.found, &rows, old.version);
    println!(
        "{} scripts, {} runs compared with cig {}.{}.{} ({}); this build's VM ran the third of three runs of {} scripts",
        scripts.len(),
        compared.runs,
        old.version.0,
        old.version.1,
        old.version.2,
        against.display(),
        compared.on_the_vm
    );
    for (name, why) in &compared.newer {
        println!(
            "not compared past where the other cig stopped, it needs a newer cig: {name}: {why}"
        );
    }
    println!(
        "{} differences, {} of them meant (a row of tests/release_corpus.toml)",
        compared.found.len(),
        v.meant
    );
    for row in &v.idle {
        println!("a row that matched nothing: {row}");
    }
    assert!(
        v.unlisted.is_empty(),
        "{} differences between the other cig and this build have no row in tests/release_corpus.toml. Each is a script that ran one way and now runs another: fix it, or write the row that names the change and the heading of the release notes it is under (docs/COMPATIBILITY.md).\n{}",
        v.unlisted.len(),
        v.unlisted.join("\n")
    );
    assert!(
        v.stale.is_empty(),
        "rows of tests/release_corpus.toml matched nothing, and their release is the cig compared with or an older one: take them out.\n{}",
        v.stale.join("\n")
    );
    // The third of three runs is what this build's default engine does
    // with a script it has seen twice. Were none of them on the VM, the
    // comparison would have held the tree-walker alone.
    let own = scripts
        .iter()
        .filter(|s| !s.name.starts_with(EXTRA))
        .count();
    assert!(
        compared.on_the_vm * 2 >= own,
        "this build's VM ran the third run of {} of {own} scripts: the default engine no longer reaches it here",
        compared.on_the_vm
    );
}

/// One script that runs seven ways, by what `CORPUS_CASE` holds: two runs
/// of it stand for the same script on two cigs that differ in one thing.
const ONE_THING: &str = r#"stick which = env.get("CORPUS_CASE", "same")
roll word = "said"
if which == "output" {
  word = "said otherwise"
}
exhale word
burn {
  if which == "order" {
    fs.write_text("b.txt", "b")
    fs.write_text("a.txt", "a")
  } else {
    fs.write_text("a.txt", "a")
    fs.write_text("b.txt", "b")
  }
  if which != "file" {
    fs.write_text("c.txt", "c")
  }
  if which == "journal" {
    fs.append_text("d.txt", "d")
  } else {
    fs.write_text("d.txt", "d")
  }
}
roll by = 0
roll held = [1]
if which == "code" {
  by = "nothing"
}
if which == "wording" {
  held = {one: 1}
}
if which == "method" or which == "wording" {
  exhale held.nope()
}
if which == "cough" or which == "cough otherwise" {
  cough "the script said ${which}"
}
if which == "line" {
  exhale 1 / by
}
if which == "stop" or which == "code" {
  exhale 1 / by
}
exhale "done"
"#;

/// The parts two runs of [`ONE_THING`] differ in, the first standing for
/// the other cig and the second for this build, each run `way`.
fn one_thing(way: Way, was: &str, now: &str) -> Vec<Apart> {
    let dir = tempfile::tempdir().expect("tempdir");
    let script = Script {
        path: dir.path().join("one-thing.cig"),
        name: "one-thing.cig".to_string(),
        budget: "",
    };
    fs::write(&script.path, ONE_THING).expect("write the script");
    let this = Path::new(env!("CARGO_BIN_EXE_cig"));
    let was = run(this, &script, way, &[("CORPUS_CASE", was)]);
    let now = run(this, &script, way, &[("CORPUS_CASE", now)]);
    apart(&was.rans[0], &now.rans[0])
}

fn parts_of(apart: &[Apart]) -> Vec<&'static str> {
    apart.iter().map(|a| a.part).collect()
}

fn part<'a>(apart: &'a [Apart], name: &str) -> &'a Apart {
    apart
        .iter()
        .find(|a| a.part == name)
        .unwrap_or_else(|| panic!("`{name}` is not among {apart:#?}"))
}

/// What a release may not change is seen, each thing in the part it is a
/// part of and in no other: an error's code, its line, the output, a file,
/// the order of two burns, a journal line. What it may change, the wording
/// of cig's own message, is not; a message the script wrote is.
#[test]
fn a_changed_code_line_output_file_burn_order_and_journal_line_are_each_seen() {
    // The control: the same run twice differs in nothing, whichever way.
    for way in WAYS {
        for case in ["same", "stop"] {
            assert_eq!(one_thing(way, case, case), [], "{way:?}, {case}");
        }
    }

    // Another code at the same place: `E502 runtime` and `E403 type` both
    // end the run with 1, on the same line and column.
    let code = one_thing(Way::Real, "stop", "code");
    assert_eq!(parts_of(&code), ["said", "record"], "{code:#?}");
    assert_eq!(part(&code, "said").old, "error[E502 runtime]:");
    assert_eq!(part(&code, "said").new, "error[E403 type]:");
    assert!(part(&code, "record").old.contains(r#""code":"E502""#));
    assert!(part(&code, "record").new.contains(r#""code":"E403""#));
    let dry = one_thing(Way::Dry, "stop", "code");
    assert_eq!(parts_of(&dry), ["said"], "a dry run leaves no record");

    // The same code on another line: the script divides in two places.
    let divides: Vec<usize> = ONE_THING
        .lines()
        .enumerate()
        .filter(|(_, text)| *text == "  exhale 1 / by")
        .map(|(i, _)| i + 1)
        .collect();
    let [early, late] = divides[..] else {
        panic!("the script divides in {divides:?}");
    };
    let line = one_thing(Way::Real, "stop", "line");
    assert_eq!(parts_of(&line), ["said", "record"], "{line:#?}");
    assert_eq!(
        part(&line, "said").old,
        format!("  --> one-thing.cig:{late}:10")
    );
    assert_eq!(
        part(&line, "said").new,
        format!("  --> one-thing.cig:{early}:10")
    );
    assert!(part(&line, "record")
        .old
        .contains(&format!(r#""line":{late}"#)));
    assert!(part(&line, "record")
        .new
        .contains(&format!(r#""line":{early}"#)));

    // Another output, and nothing else.
    let output = one_thing(Way::Real, "same", "output");
    assert_eq!(parts_of(&output), ["output"], "{output:#?}");
    assert_eq!(part(&output, "output").old, "said");
    assert_eq!(part(&output, "output").new, "said otherwise");
    assert_eq!(parts_of(&one_thing(Way::Dry, "same", "output")), ["output"]);

    // A file that is not written: the count of burns cig says and
    // records, the folder, and the journal.
    let file = one_thing(Way::Real, "same", "file");
    assert_eq!(
        parts_of(&file),
        ["said", "files", "record", "journal"],
        "{file:#?}"
    );
    assert_eq!(
        part(&file, "said").new,
        "burned 3 ops (0 irreversible), run <run>"
    );
    assert!(part(&file, "files").old.starts_with("c.txt 1 "));
    assert!(part(&file, "files").new.starts_with("d.txt 1 "));
    assert_eq!(part(&file, "record").old, "record burns: 4");
    assert_eq!(part(&file, "record").new, "record burns: 3");
    // A dry run writes nothing: there the plan on standard error shows it.
    let planned = one_thing(Way::Dry, "same", "file");
    assert_eq!(parts_of(&planned), ["said"], "{planned:#?}");

    // The same burns in another order leave the same files, and the
    // journal has them in the order they ran.
    let order = one_thing(Way::Real, "same", "order");
    assert_eq!(parts_of(&order), ["journal"], "{order:#?}");
    assert!(part(&order, "journal").old.contains(r#""path":"a.txt""#));
    assert!(part(&order, "journal").new.contains(r#""path":"b.txt""#));
    assert_eq!(parts_of(&one_thing(Way::Dry, "same", "order")), ["said"]);

    // One journal line of another kind: the same files, the same count.
    let journal = one_thing(Way::Real, "same", "journal");
    assert_eq!(parts_of(&journal), ["journal"], "{journal:#?}");
    assert!(part(&journal, "journal").old.contains(r#""kind":"write""#));
    assert!(part(&journal, "journal").new.contains(r#""kind":"append""#));

    // The wording of cig's message, and nothing else of the diagnostic:
    // `list has no method` and `map has no method` are both `E404 type`
    // on one line and column. That is no difference.
    for way in WAYS {
        assert_eq!(one_thing(way, "method", "wording"), [], "{way:?}");
    }
    // A message the script wrote itself is output.
    let cough = one_thing(Way::Real, "cough", "cough otherwise");
    assert_eq!(parts_of(&cough), ["said", "record"], "{cough:#?}");
    assert_eq!(
        part(&cough, "said").new,
        "error[E600 cough]: the script said cough otherwise"
    );
}

/// What stays of a diagnostic and what goes, on the text cig prints.
#[test]
fn a_diagnostic_is_held_by_its_code_its_kind_and_its_position() {
    let printed = "Don't see any cigarettes.\n\
        error[E508 runtime]: cannot read notes.txt: No such file or directory\n\
        \x20 --> s.cig:3:12\n\
        \x20 |\n\
        3 |   roll x = fs.read_text(\"notes.txt\")\n\
        \x20 |            ^^^^^^^^^^^^^^^^^^^^^^^^\n\
        \x20 = hint: check the path\n\
        \x20 = explain: cig explain E508\n\
        \x20 = note: the line is as it was compiled\n\
        unburn: rolling back this run's burns\n\
        \x20 restored write a.txt (removed a.txt)\n";
    let held = "Don't see any cigarettes.\n\
        error[E508 runtime]:\n\
        \x20 --> s.cig:3:12\n\
        \x20 |\n\
        3 |   roll x = fs.read_text(\"notes.txt\")\n\
        \x20 |            ^^^^^^^^^^^^^^^^^^^^^^^^\n\
        \x20 = explain: cig explain E508\n\
        unburn: rolling back this run's burns\n\
        \x20 restored write a.txt (removed a.txt)\n";
    assert_eq!(corpus_run::without_prose(printed), held);

    // Other words, a hint the fewer, a message of two lines: the same.
    let reworded = printed
        .replace(
            "cannot read notes.txt: No such file or directory",
            "notes.txt is not there\nand nothing made it",
        )
        .replace("  = hint: check the path\n", "");
    assert_ne!(reworded, printed);
    assert_eq!(corpus_run::without_prose(&reworded), held);

    // Another code, another kind, another line, another column, another
    // quoted line, another rollback: each is another text.
    for (from, to) in [
        ("E508 runtime", "E509 runtime"),
        ("E508 runtime", "E508 burn"),
        ("s.cig:3:12", "s.cig:4:12"),
        ("s.cig:3:12", "s.cig:3:13"),
        ("^^^^^^^^^^^^^^^^^^^^^^^^", "^^^^^^^^^^^^^^^^^^^^^^^"),
        ("explain E508", "explain E509"),
        ("removed a.txt", "removed b.txt"),
        ("Don't see any cigarettes.\n", ""),
    ] {
        let other = printed.replace(from, to);
        assert_ne!(other, printed, "{from}");
        assert_ne!(corpus_run::without_prose(&other), held, "{from} -> {to}");
    }

    // A warning reads as an error does. A script's own cough keeps its
    // words, and so does a line that only looks like a diagnostic.
    assert_eq!(
        corpus_run::without_prose(
            "warning[E309 check]: `skip` arrived in 1.18.0\n  --> s.cig:1:1\n"
        ),
        "warning[E309 check]:\n  --> s.cig:1:1\n"
    );
    let cough = "error[E600 cough]: out of stock\n  = explain: cig explain E600\n";
    assert_eq!(corpus_run::without_prose(cough), cough);
    for plain in [
        "error: no code here\n",
        "error[E5x2 runtime]: not a code\n",
        "dry-run plan: 2 ops\n",
    ] {
        assert_eq!(corpus_run::without_prose(plain), plain);
    }
}

fn row(script: &str, differs: &str, release: &str) -> Row {
    Row {
        script: script.to_string(),
        differs: differs.to_string(),
        old: None,
        new: None,
        because: "#336".to_string(),
        heading: ROW_HEADINGS[0].to_string(),
        release: release.to_string(),
    }
}

fn found(script: &str, part: &'static str, old: &str, new: &str) -> Found {
    Found {
        script: script.to_string(),
        way: "a real run".to_string(),
        apart: Apart {
            part,
            line: 1,
            old: old.to_string(),
            new: new.to_string(),
        },
    }
}

/// A difference with no row fails; a row takes the difference it names and
/// no other; a row that took nothing is said until its release is the cig
/// compared with, and fails from then on.
#[test]
fn a_difference_needs_a_row_and_a_row_a_difference() {
    let before: Version = (1, 25, 0);
    let output = found("a.cig", "output", "1", "2");

    // No row: unlisted.
    let v = verdict(std::slice::from_ref(&output), &[], before);
    assert_eq!((v.unlisted.len(), v.meant), (1, 0), "{v:?}");
    assert!(
        v.unlisted[0].contains("a.cig (a real run): `output` differs"),
        "{v:?}"
    );
    assert!(
        v.unlisted[0].contains("the other cig: 1") && v.unlisted[0].contains("this build:    2")
    );
    // A run that stopped sooner has no such line, and that is said.
    let shorter = found("a.cig", "output", "one line more", "");
    let v = verdict(std::slice::from_ref(&shorter), &[], before);
    assert!(
        v.unlisted[0].ends_with("this build:    (nothing: it ends before this line)"),
        "{v:?}"
    );

    // Its row: meant, and nothing else is said.
    let rows = [row("a.cig", "output", "1.26.0")];
    let v = verdict(std::slice::from_ref(&output), &rows, before);
    assert_eq!(
        v,
        Verdict {
            meant: 1,
            ..Verdict::default()
        }
    );

    // A row for another script, or for another part of this one's run,
    // takes nothing: the difference is unlisted, and the row is idle.
    for rows in [
        [row("b.cig", "output", "1.26.0")],
        [row("a.cig", "journal", "1.26.0")],
    ] {
        let v = verdict(std::slice::from_ref(&output), &rows, before);
        assert_eq!(
            (v.unlisted.len(), v.idle.len(), v.stale.len(), v.meant),
            (1, 1, 0, 0),
            "{v:?}"
        );
    }

    // `*` takes any script, by the line it names: on either side, and both
    // when both are given.
    let mut any = row("*", "output", "1.26.0");
    any.new = Some("2".to_string());
    assert_eq!(
        verdict(
            std::slice::from_ref(&output),
            std::slice::from_ref(&any),
            before
        )
        .meant,
        1
    );
    any.old = Some("7".to_string());
    assert_eq!(
        verdict(
            std::slice::from_ref(&output),
            std::slice::from_ref(&any),
            before
        )
        .meant,
        0
    );

    // A row that took nothing: said while its release is still to come,
    // and a failure when the cig compared with is that release or a later.
    let idle = [row("a.cig", "output", "1.26.0")];
    let v = verdict(&[], &idle, before);
    assert_eq!((v.idle.len(), v.stale.len()), (1, 0), "{v:?}");
    assert!(
        v.idle[0].contains("`output` of a.cig (because: #336; for 1.26.0)"),
        "{v:?}"
    );
    for out in [(1, 26, 0), (1, 26, 1), (1, 27, 0), (2, 0, 0)] {
        let v = verdict(&[], &idle, out);
        assert_eq!((v.idle.len(), v.stale.len()), (0, 1), "{out:?}: {v:?}");
    }
    // One that still takes something is never stale.
    let v = verdict(std::slice::from_ref(&output), &idle, (1, 26, 0));
    assert_eq!((v.meant, v.stale.len()), (1, 0), "{v:?}");
}

/// The headings a released section of the CHANGELOG may use, as its
/// introduction lists them: the lines that start "- `### ".
fn changelog_headings(changelog: &str) -> Vec<String> {
    changelog
        .lines()
        .take_while(|l| !l.starts_with("## "))
        .filter_map(|l| l.strip_prefix("- `### "))
        .filter_map(|l| l.split_once('`').map(|(heading, _)| heading.to_string()))
        .collect()
}

/// The allow list in the repository reads, and each of its rows names a
/// change that is written down: an issue, or an entry of the CHANGELOG by
/// its heading. A list that does not read says what is wrong with it.
#[test]
fn the_allow_list_reads_and_names_changes_that_are_written_down() {
    let changelog = fs::read_to_string(root().join("CHANGELOG.md")).expect("CHANGELOG.md");
    let headings = changelog_headings(&changelog);
    for heading in ROW_HEADINGS {
        assert!(
            headings.iter().any(|h| h == heading),
            "a row may be under `{heading}`, which the CHANGELOG's introduction does not list: {headings:?}"
        );
    }
    for row in allow_list() {
        let issue = row
            .because
            .strip_prefix('#')
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        assert!(
            issue || changelog.contains(&format!("- **{}", row.because)),
            "`because = {:?}` is neither an issue (`#336`) nor the heading of a CHANGELOG entry",
            row.because
        );
    }

    let whole = r##"
        [[meant]]
        script = "tests/scripts/01-values.cig"
        differs = "output"
        new = "1.0"
        because = "#336"
        heading = "Fixes that change what a script did"
        release = "1.26.0"
    "##;
    let rows = rows_of(whole).expect("a whole row reads");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].new.as_deref(), Some("1.0"));
    assert_eq!(rows[0].old, None);
    assert_eq!(rows_of("# no rows\n"), Ok(Vec::new()));

    for (from, to, wrong) in [
        (
            "differs = \"output\"",
            "differs = \"stdout\"",
            "is not a part of a run",
        ),
        ("differs = \"output\"", "", "no `differs`"),
        ("because = \"#336\"", "", "no `because`"),
        (
            "because = \"#336\"",
            "because = \" \"",
            "`because` is not a text",
        ),
        (
            "heading = \"Fixes that change what a script did\"",
            "heading = \"Added\"",
            "is not a heading",
        ),
        (
            "heading = \"Fixes that change what a script did\"",
            "",
            "no `heading`",
        ),
        (
            "release = \"1.26.0\"",
            "release = \"next\"",
            "is not a version",
        ),
        ("release = \"1.26.0\"", "", "no `release`"),
        (
            "script = \"tests/scripts/01-values.cig\"",
            "",
            "no `script`",
        ),
        (
            "new = \"1.0\"",
            "why = \"x\"",
            "`why` is not a key of a row",
        ),
        (
            "[[meant]]",
            "[[allowed]]",
            "`allowed` is not a key of the allow list",
        ),
        ("[[meant]]", "[meant]", "`meant` is not a list of rows"),
        (
            "release = \"1.26.0\"",
            "release = 1.26",
            "`release` is not a text",
        ),
    ] {
        let text = whole.replace(from, to);
        assert_ne!(text, whole, "{from}");
        let err = rows_of(&text).expect_err(to);
        assert!(err.contains(wrong), "{to}: {err}");
    }
    let any = whole
        .replace("script = \"tests/scripts/01-values.cig\"", "script = \"*\"")
        .replace("new = \"1.0\"", "");
    let err = rows_of(&any).expect_err("`*` with no line");
    assert!(err.contains("needs `old` or `new`"), "{err}");
}

/// A run of `text` as a script named `s.cig` on this build, with the tin
/// it ran in.
fn ran(text: &str) -> (Ran, Tin) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("s.cig");
    fs::write(&path, text).expect("write the script");
    let tin = Tin::new();
    let this = Path::new(env!("CARGO_BIN_EXE_cig"));
    let ran = start_on(this, LIMIT, &path, "", &["run"], &[], &tin);
    (ran, tin)
}

fn cig_with(version: Version, library: &[&str]) -> Cig {
    Cig {
        path: PathBuf::from(env!("CARGO_BIN_EXE_cig")),
        version,
        library: library.iter().map(|name| name.to_string()).collect(),
    }
}

/// A script that needs a newer cig than the other side is known by the
/// code the other cig stopped with and the name on that line, or by what
/// this build says the script needs; and by nothing else.
#[test]
fn a_script_that_needs_a_newer_cig_is_known_by_code_and_name() {
    // This build stands for the other cig: it has no `nope`, as an older
    // cig has no method that was added after it.
    let text = "exhale \"first\"\nexhale [1].nope(2)\n";
    let dir = tempfile::tempdir().expect("tempdir");
    let script = dir.path().join("s.cig");
    fs::write(&script, text).expect("write");
    let (stopped, _tin) = ran(text);
    assert_eq!(
        stopped_on(&stopped),
        Some(("E404".to_string(), 2)),
        "{}",
        stopped.stderr
    );
    let (went_on, _tin2) = ran("exhale \"first\"\nexhale [1].len()\n");
    assert_eq!(stopped_on(&went_on), None);

    let old = cig_with((1, 25, 0), &["list.len", "fs.read_text"]);
    let new = cig_with((1, 26, 0), &["list.len", "fs.read_text", "list.nope"]);
    let why = needs_newer(&script, None, &old, &new, &stopped, &went_on);
    assert_eq!(
        why.as_deref(),
        Some("line 2 calls `list.nope`, which the other cig does not have (E404 there)")
    );
    // The name is in both libraries, or in neither: the other cig stopped
    // for a reason of its own, and that is a difference.
    let same = cig_with((1, 26, 0), &["list.len", "fs.read_text"]);
    assert_eq!(
        needs_newer(&script, None, &old, &same, &stopped, &went_on),
        None
    );
    let had = cig_with((1, 25, 0), &["list.len", "list.nope"]);
    assert_eq!(
        needs_newer(&script, None, &had, &new, &stopped, &went_on),
        None
    );
    // A new name the line does not call.
    // Two new methods of one name: the line can mean either.
    let both = cig_with((1, 26, 0), &["list.nope", "string.nope", "map.inc"]);
    assert_eq!(
        needs_newer(&script, None, &old, &both, &stopped, &went_on).as_deref(),
        Some("line 2 calls `list.nope` or `string.nope`, which the other cig does not have (E404 there)")
    );
    let other = cig_with((1, 26, 0), &["list.len", "list.repeat", "nope"]);
    assert_eq!(
        needs_newer(&script, None, &old, &other, &stopped, &went_on),
        None
    );
    // This build stopped there with that code as well: nothing was added.
    assert_eq!(
        needs_newer(&script, None, &old, &new, &stopped, &stopped),
        None
    );
    // The other cig did not stop at all, or stopped with a code that says
    // something else than "I do not have that name".
    assert_eq!(
        needs_newer(&script, None, &old, &new, &went_on, &stopped),
        None
    );
    let (divided, _tin3) = ran("exhale \"first\"\nexhale [1].nope(1 / 0)\n");
    assert_eq!(
        stopped_on(&divided).map(|(code, _)| code).as_deref(),
        Some("E502")
    );
    assert_eq!(
        needs_newer(&script, None, &old, &new, &divided, &went_on),
        None
    );

    // What such a script exhaled before the other cig stopped is held:
    // this build's output begins with it, or that is a difference.
    assert_eq!(
        began_otherwise(apart(&stopped, &went_on), &stopped, &went_on),
        None
    );
    let (other_start, _tin4) = ran("exhale \"second\"\nexhale [1].len()\n");
    let began = began_otherwise(apart(&stopped, &other_start), &stopped, &other_start);
    let began = began.expect("another first line is a difference");
    assert_eq!((began.part, began.line), ("output", 1));
    assert_eq!(
        (began.old.as_str(), began.new.as_str()),
        ("first", "second")
    );

    // How each kind of name is called.
    assert!(calls("exhale [1].repeat(2)", "list.repeat"));
    assert!(calls("roll n = text.count(\"a\")", "string.count"));
    assert!(!calls("exhale repeat(2)", "list.repeat"));
    assert!(calls("exhale time.parse_iso(s)", "time.parse_iso"));
    assert!(!calls("exhale datetime.parse_iso(s)", "time.parse_iso"));
    assert!(!calls("exhale time.parse_iso", "time.parse_iso"));
    assert!(calls("exhale len(xs), span(xs)", "span"));
    assert!(calls("span(xs)", "span"));
    assert!(!calls(
        "exhale lifespan(xs), xs.span(1), my_span(2)",
        "span"
    ));

    // What this build says a script needs: `skip` arrived in 1.18.0.
    let skips = dir.path().join("skips.cig");
    fs::write(
        &skips,
        "burn {\n  proc.run(\"true\", [], {skip: true})\n}\n",
    )
    .expect("write");
    let needs = needs_of(
        Path::new(env!("CARGO_BIN_EXE_cig")),
        &Script {
            path: skips.clone(),
            name: "skips.cig".to_string(),
            budget: "",
        },
    );
    assert_eq!(needs, Some((1, 18, 0)));
    let before = cig_with((1, 17, 3), &[]);
    let why = needs_newer(&skips, needs, &before, &new, &went_on, &went_on);
    assert_eq!(why.as_deref(), Some("this build says it needs cig 1.18.0"));
    for has_it in [(1, 18, 0), (1, 25, 0)] {
        let after = cig_with(has_it, &[]);
        assert_eq!(
            needs_newer(&skips, needs, &after, &new, &went_on, &went_on),
            None
        );
    }
}

/// Every `.cig` of the repository is in the corpus or is named, with a
/// reason, among the ones left out; a folder of more scripts is added
/// whole.
#[test]
fn the_corpus_is_every_script_of_the_repository_and_the_folder_named() {
    let (scripts, _written) = whole_corpus(None);
    let names: BTreeSet<&str> = scripts.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        names.len(),
        scripts.len(),
        "a script is in the corpus twice"
    );
    for (left, why) in LEFT_ALONE {
        assert!(
            root().join(left).is_file(),
            "{left} is left out and is not there"
        );
        assert!(!why.is_empty() && !names.contains(left), "{left}");
    }
    let mut on_disk = 0;
    for path in scripts_under(&root()) {
        let name = path.strip_prefix(root()).expect("under the root");
        let name = name.to_string_lossy().replace('\\', "/");
        on_disk += 1;
        assert!(
            names.contains(name.as_str()) || LEFT_ALONE.iter().any(|(left, _)| *left == name),
            "{name} is neither in the corpus nor among the scripts left out"
        );
    }
    let burns = names
        .iter()
        .filter(|n| n.starts_with("tests/lower/burns.rs: "))
        .count();
    println!(
        "{} scripts: {on_disk} files of the repository less {} left out, and {burns} burn programs",
        scripts.len(),
        LEFT_ALONE.len()
    );
    assert_eq!(scripts.len(), on_disk - LEFT_ALONE.len() + burns);
    assert!(
        on_disk >= 110 && burns >= 40,
        "{on_disk} files, {burns} burn programs"
    );
    // The engines' scripts keep the budgets the engines' suite gives them;
    // a benchmark runs without one; the rest have the cig's own.
    let budget_of = |name: &str| scripts.iter().find(|s| s.name == name).map(|s| s.budget);
    assert_eq!(budget_of("tests/steps/loops.cig"), Some("5000"));
    assert_eq!(budget_of("bench/compute/hello.cig"), Some("0"));
    assert_eq!(budget_of("bench/compute/nbody.cig"), Some("0"));
    assert_eq!(budget_of("tests/corpus/e515-loop.cig"), Some(""));

    let extra = tempfile::tempdir().expect("tempdir");
    fs::create_dir_all(extra.path().join("tasks/deep")).expect("mkdir");
    fs::write(extra.path().join("tasks/deep/one.cig"), "exhale 1\n").expect("write");
    fs::write(extra.path().join("two.cig"), "exhale 2\n").expect("write");
    fs::write(extra.path().join("notes.txt"), "no script\n").expect("write");
    let (with, _written) = whole_corpus(Some(extra.path()));
    let added: Vec<&str> = with[scripts.len()..]
        .iter()
        .map(|s| s.name.as_str())
        .collect();
    assert_eq!(
        added,
        [
            "CIG_CORPUS_EXTRA: tasks/deep/one.cig",
            "CIG_CORPUS_EXTRA: two.cig"
        ]
    );
}
