// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! A value that gets too large is an error that a script can catch (E514), and the process
//! never ends for it (otmof-ops/cig-script#443). Whoever makes a text or a list asks first
//! (decision 0052).
//!
//! Each builtin stands in one of the tables here: what grows with it is an error under a ceiling
//! that is soon there, or it can't make anything longer than what it's given. A new builtin that
//! stands in none is a red test. Without a ceiling the scripts would take all the memory of the
//! machine, and most of them did.

use std::collections::BTreeSet;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// What makes `t`, a text, or `l`, a list, longer in each turn, by the builtin that does it. `m` is
/// a map.
const GROWS: &[(&str, &str)] = &[
    ("+", "t = t + t"),
    ("+", "t += t"),
    ("+", "l = l + l"),
    ("+", "l += l"),
    ("*", "t = t * 2"),
    ("${}", "t = \"${t}${t}\""),
    ("${}", "t = \"${t}${1.5}${t}\""),
    ("${}", "t = \"${t}${[t]}\""),
    ("for", "t += t\n    for c in t { break }"),
    ("str", "l += l\n    str(l)"),
    ("repr", "t = repr(t)"),
    ("repr", "m = {}\n    m[t] = t\n    t = repr(m)"),
    ("path.join", "t = path.join(t, t)"),
    ("path.with_ext", "t = path.with_ext(t, t)"),
    ("json.stringify", "t = json.stringify(t)"),
    ("json.stringify", "t = json.stringify([t, t])"),
    (
        "json.stringify",
        "m = {}\n    m[t] = t\n    t = json.stringify(m)",
    ),
    ("json.stringify", "t = json.stringify({a: t, b: [t]}, true)"),
    ("csv.stringify", "t = csv.stringify([[t, t]])"),
    ("text.replace", "t = text.replace(t, \"a\", \"aa\")"),
    ("text.replace", "t = text.replace(t, \"(a)\", \"$1$1\")"),
    ("text.find_all", "t += t\n    text.find_all(t, \"a\")"),
    ("text.split", "t += t\n    text.split(t, \"\")"),
    (
        "text.captures",
        "t += t\n    text.captures(t, \"((((((((a*))))))))\")",
    ),
    ("text.template", "t = text.template(\"{{a}}{{a}}\", {a: t})"),
    ("string.split", "t += t\n    t.split(\"\")"),
    ("string.split", "t += t\n    t.split(\"a\")"),
    ("string.lines", "t += \"\\n\" + t\n    t.lines()"),
    ("string.chars", "t += t\n    t.chars()"),
    ("string.replace", "t = t.replace(\"a\", \"aa\")"),
    (
        "string.replace",
        "t = t.replace(\"a\", \"ab\").replace(\"b\", \"ab\")",
    ),
    ("string.replace", "t = t.replace(\"\", \"a\")"),
    ("string.repeat", "t = t.repeat(2)"),
    ("string.pad_left", "t = t.pad_left(t.len() * 2)"),
    ("string.pad_right", "t = t.pad_right(t.len() * 2)"),
    ("list.join", "t = [t, t].join()"),
    ("list.join", "t = [t, 1.5, t].join(\"-\")"),
    ("list.flatten", "l = [l, l].flatten()"),
    ("list.extend", "l.extend(l)"),
    ("list.repeat", "l = l.repeat(2)"),
    // Long by its many parts, and none of them is.
    ("str", "str(range(200000))"),
    ("json.stringify", "json.stringify(range(200000))"),
    ("json.stringify", "json.stringify(range(200000), true)"),
    ("csv.stringify", "csv.stringify([range(200000)])"),
    ("list.join", "range(200000).join()"),
];

/// What wants all of a value's text, by the builtin. `l` is `[1]` in a list that has it twice, in
/// one that has that one twice, and so on: a few kilobytes, whose text no machine holds.
const SAYS: &[(&str, &str)] = &[
    ("exhale", "exhale l"),
    ("exhale", "exhale 1, l"),
    ("str", "str(l)"),
    ("repr", "repr(l)"),
    ("${}", "stick said = \"${l}\""),
    ("${}", "stick said = \"it's ${1} and ${l}\""),
    ("${}", "roll said = \"so \"\n  said = said + \"${l}\""),
    ("${}", "roll said = \"so \"\n  said = \"${said}${l}\""),
    ("cough", "cough l"),
    ("cough", "cough {message: l}"),
    ("cough", "cough {no: l}"),
    ("assert", "assert(false, l)"),
    ("light", "light(pack() => 1, {names: [l]})"),
    ("list.join", "[1, l].join(\" \")"),
    ("text.template", "text.template(\"{{a}}\", {a: l})"),
    ("json.stringify", "json.stringify(l)"),
    ("json.stringify", "json.stringify({a: [l]}, true)"),
    ("json.save", "burn { json.save(\"x.json\", l) }"),
    ("csv.stringify", "csv.stringify([[1, l]])"),
    ("csv.stringify", "csv.stringify([{a: l}])"),
    ("csv.write", "burn { csv.write(\"x.csv\", [[l]]) }"),
    ("log.info", "log.info(l)"),
    ("log.warn", "log.warn(1, l)"),
    ("log.error", "log.error(l)"),
    ("env.set", "burn { env.set(\"WHAT\", l) }"),
    ("pass.find", "pass.find(\"run\", l)"),
    ("pass.memo", "pass.memo(\"run\", l, pack() => 1)"),
    ("proc.run", "burn { proc.run(\"echo\", [l]) }"),
    (
        "proc.run",
        "burn { proc.run(\"echo\", [1], {env: {A: l}}) }",
    ),
    ("proc.text", "burn { proc.text(\"echo\", [l]) }"),
    ("proc.pipe", "burn { proc.pipe([[\"echo\", l]]) }"),
];

/// What reads from outside, with a file of a million bytes there and at the standard input.
const READS: &[(&str, &str)] = &[
    ("stdin", "stdin()"),
    ("fs.read_text", "fs.read_text(\"large\")"),
    ("fs.read_lines", "fs.read_lines(\"large\")"),
    ("json.load", "json.load(\"large\")"),
    ("csv.read", "csv.read(\"large\")"),
];

/// The same through a program.
const READS_WHAT_IS_SAID: &[(&str, &str)] = &[
    ("proc.run", "burn { proc.run(\"cat\", [\"large\"]) }"),
    ("proc.text", "burn { proc.text(\"cat\", [\"large\"]) }"),
    ("proc.lines", "burn { proc.lines(\"cat\", [\"large\"]) }"),
    ("proc.json", "burn { proc.json(\"cat\", [\"large\"]) }"),
    ("proc.csv", "burn { proc.csv(\"cat\", [\"large\"]) }"),
    ("proc.kv", "burn { proc.kv(\"cat\", [\"large\"]) }"),
    (
        "proc.pipe",
        "burn { proc.pipe([[\"cat\", \"large\"], [\"cat\"]]) }",
    ),
    ("proc.shell", "burn { proc.shell(\"cat large\") }"),
];

/// What gives a number, a yes or a no, a part of what it's given, or as many values as came: none
/// of these makes anything much longer than there was.
const NO_LONGER: &[&str] = &[
    // `range` has a limit of its own (E512), `log.debug` says nothing by itself.
    "len int float bool type_of range keys values entries exit log.debug",
    "fs.exists fs.is_file fs.is_dir fs.size fs.modified_ms fs.list fs.glob fs.cwd fs.home",
    "fs.write_text fs.append_text fs.mkdir fs.rm fs.cp fs.mv",
    "path.base path.dir path.ext path.stem path.normalize path.is_abs path.abs path.parts",
    "json.parse csv.parse text.matches text.find",
    "proc.which proc.apply_layer proc.discard_layer",
    // `time.format_ms` has a dozen bytes for two of its pattern's.
    "time.now_ms time.mono_ns time.now_iso time.stamp time.sleep_ms time.format_ms",
    "hash.sha256 hash.sha256_file hash.short cig.version cig.os cig.arch cig.run_id",
    "pass.issue pass.check pass.narrow pass.spend pass.show pass.recording",
    "math.abs math.min math.max math.floor math.ceil math.round math.sqrt math.pow math.clamp",
    "env.get env.has env.all env.unset",
];

/// [`NO_LONGER`] for methods, by the kind of their value.
const METHODS_NO_LONGER: &[(&str, &str)] = &[
    (
        "string",
        "len upper lower trim trim_start trim_end contains starts_with ends_with find slice reverse \
         is_empty to_int to_float count",
    ),
    (
        "list",
        "len is_empty push pop insert remove first last get slice contains index_of map filter reduce \
         each any all find sort sort_by reverse unique sum min max zip enumerate chunks copy counts \
         count",
    ),
    (
        "map",
        "len is_empty keys values entries has get set remove merge copy inc",
    ),
];

const TWICE_IN_EACH: &str = "roll l = [1]\nfor i in 0..60 { l = [l, l] }\n";

const TOO_LONG: &str = "the text of this would be too long, more than ";

fn bin() -> PathBuf {
    let named = std::env::var_os("CIG_TEST_BIN").map(PathBuf::from);
    named.unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_cig")))
}

fn cig(home: &Path, script: &str, engine: &str, ceiling: Option<&str>) -> Output {
    let file = home.join("s.cig");
    std::fs::write(&file, script).expect("the script");
    let mut c = Command::new(bin());
    c.args(["run", "--engine", engine]).arg(&file);
    c.env("CIGSCRIPT_HOME", home.join("home"))
        .env("CIG_SEAL_KEY", "file")
        .env("CIG_WARM", "off")
        .env_remove("CIG_MAX_ALLOC")
        .current_dir(home);
    if let Some(ceiling) = ceiling {
        c.env("CIG_MAX_ALLOC", ceiling);
    }
    match std::fs::File::open(home.join("large")) {
        Ok(large) => c.stdin(large),
        Err(_) => c.stdin(Stdio::null()),
    };
    c.output().expect("cig runs")
}

/// `script` with what may go wrong in it caught, run by both engines under a ceiling of 300,000
/// bytes: what it printed, and all of it for a message.
fn caught(home: &Path, before: &str, wrong: &str) -> Vec<(String, String)> {
    let script = format!(
        "{before}try {{\n  {wrong}\n  exhale \"it got as large as that\"\n}} ashtray e {{\n  \
         exhale e.kind, e.message\n}}\nexhale \"on it goes\"\n"
    );
    let run = |engine: &&str| {
        let ran = cig(home, &script, engine, Some("300000"));
        let said = String::from_utf8_lossy(&ran.stdout).into_owned();
        let errors = String::from_utf8_lossy(&ran.stderr);
        let what = format!("{engine}: {wrong}\n{said:.300}{errors:.300}");
        assert!(ran.status.success(), "{what}");
        (said, what)
    };
    ["vm", "tree"].iter().map(run).collect()
}

#[test]
fn each_builtin_stands_in_a_table() {
    let home = tempfile::tempdir().expect("a folder");
    let mut c = Command::new(bin());
    c.args(["--json", "language"])
        .env("CIGSCRIPT_HOME", home.path());
    let said = c.output().expect("cig runs").stdout;
    let said: serde_json::Value = serde_json::from_slice(&said).expect("JSON");
    let of = |v: &serde_json::Value, key: &str| v[key].as_array().cloned().unwrap_or_default();
    let mut all = BTreeSet::new();
    for group in of(&said, "library") {
        for function in of(&group, "functions") {
            all.insert(function["name"].as_str().expect("a name").to_string());
        }
    }
    assert!(all.len() > 170, "{} builtins", all.len());
    let grows = [GROWS, SAYS, READS, READS_WHAT_IS_SAID].concat();
    let grows: BTreeSet<String> = grows.iter().map(|(name, _)| name.to_string()).collect();
    let mut no_longer: BTreeSet<String> = NO_LONGER
        .iter()
        .flat_map(|names| names.split_whitespace().map(String::from))
        .collect();
    for (kind, names) in METHODS_NO_LONGER {
        no_longer.extend(
            names
                .split_whitespace()
                .map(|name| format!("{kind}.{name}")),
        );
    }
    let twice: Vec<_> = grows.intersection(&no_longer).collect();
    assert!(twice.is_empty(), "in two tables: {twice:?}");
    let stands: BTreeSet<String> = grows.union(&no_longer).cloned().collect();
    let nowhere: Vec<_> = all.difference(&stands).collect();
    assert!(
        nowhere.is_empty(),
        "in no table, and can any of them make a text or a list as long as it likes? {nowhere:?}"
    );
    // What the language does by itself is none of the library's.
    let by_itself = ["+", "*", "${}", "for", "exhale", "cough"];
    let gone: Vec<_> = stands.difference(&all).collect();
    let gone: Vec<_> = gone
        .into_iter()
        .filter(|name| !by_itself.contains(&name.as_str()))
        .collect();
    assert!(gone.is_empty(), "in a table, and no builtin: {gone:?}");
}

#[test]
fn what_grows_without_end_is_an_error_that_can_be_caught() {
    let home = tempfile::tempdir().expect("a folder");
    let before = "roll t = \"a\"\nroll l = [\"a\"]\nroll m = {}\n";
    for (_, grows) in GROWS {
        let turns = format!("for i in 0..60 {{\n    {grows}\n  }}");
        for (said, what) in caught(home.path(), before, &turns) {
            assert!(said.starts_with("runtime "), "{what}");
            assert!(said.contains("ceiling of 300000"), "{what}");
            assert!(said.ends_with("on it goes\n"), "{what}");
        }
    }
}

/// A text or a list that gets a little longer each time lies where it is as long as there is room
/// behind it. It stops at the ceiling all the same, and as long on one engine as on the other.
#[test]
fn what_grows_by_a_little_stops_as_long_as_it_may_be() {
    let home = tempfile::tempdir().expect("a folder");
    let before = "roll t = \"\"\nroll l = []\nroll o = {t: \"\", l: []}\n";
    // Sixteen bytes a value, and `extend` counts twenty-four.
    let (text, list, extended) = (300_000 / 7 * 7, 300_000 / 16 / 3 * 3, 300_000 / 24 / 3 * 3);
    for (grows, by, most) in [
        ("t += \"abcdefg\"", "t", text),
        ("t = t + \"abcdefg\"", "t", text),
        ("t += \"abc${1}efg\"", "t", text),
        ("t = \"${t}abc${1.5}g\"", "t", text),
        ("o.t += \"abcdefg\"", "o.t", text),
        ("o.t = \"${o.t}ab${12}efg\"", "o.t", text),
        ("l += [1, 2, 3]", "l", list),
        ("l = l + [1, \"a\", 3]", "l", list),
        ("o.l += [1, 2.5, 3]", "o.l", list),
        ("l.extend([1, 2, 3])", "l", extended),
    ] {
        let turns = format!("while true {{ {grows} }}");
        let script = format!(
            "{before}try {{\n  {turns}\n}} ashtray e {{\n  exhale e.message\n}}\nexhale {by}.len()\n"
        );
        for engine in ["vm", "tree"] {
            let ran = cig(home.path(), &script, engine, Some("300000"));
            let said = String::from_utf8_lossy(&ran.stdout);
            let errors = String::from_utf8_lossy(&ran.stderr);
            let what = format!("{engine}: {grows}\n{said:.300}{errors:.300}");
            assert!(said.contains("ceiling of 300000"), "{what}");
            assert!(said.ends_with(&format!("\n{most}\n")), "{most}, {what}");
        }
    }
}

#[test]
fn a_list_whose_text_no_machine_holds_is_an_error_where_somebody_wants_it() {
    let home = tempfile::tempdir().expect("a folder");
    for (_, says) in SAYS {
        for (said, what) in caught(home.path(), TWICE_IN_EACH, says) {
            let want = format!("runtime {TOO_LONG}the ceiling of 300000 bytes\non it goes\n");
            assert!(said.ends_with(&want), "{what}");
        }
    }
}

/// Where nobody catches it the report says where it was, and both engines say the same. What a part of
/// an `exhale` or of a text with something put into it can change behind it is made a text early, so
/// some of these have code in them that does.
#[test]
fn both_engines_say_the_same_of_where_it_was() {
    let home = tempfile::tempdir().expect("a folder");
    std::fs::write(home.path().join("large"), "a=1\n".repeat(250_000)).expect("a file");
    let turns = |grows: &str| format!("for i in 0..60 {{\n  {grows}\n}}");
    let grown = "roll t = \"a\"\nroll l = [\"a\"]\nroll m = {}\n";
    let mut all: Vec<(&str, String)> = GROWS.iter().map(|(_, g)| (grown, turns(g))).collect();
    all.extend(SAYS.iter().map(|(_, s)| (TWICE_IN_EACH, s.to_string())));
    all.extend(READS.iter().map(|(_, r)| ("", r.to_string())));
    let changed = "[2].map(pack(x) => l.push(x))";
    for parts in [
        "exhale 1, l, CHANGED",
        "exhale l, 2, CHANGED, l",
        "exhale \"a ${l} ${CHANGED}\"",
        "exhale 1, \"a ${l} ${CHANGED}\"",
        "stick said = \"a ${l} ${CHANGED}\"",
        "exhale [1, l].len(),\n  l",
        "exhale 1 + 1, 2, l, 4",
        "l >> str >> len",
        "stick said = \"a\" + (l >> str)",
    ] {
        all.push((TWICE_IN_EACH, parts.replace("CHANGED", changed)));
    }
    for (before, wrong) in &all {
        let script = format!("{before}{wrong}\n");
        let place = |engine: &str| {
            let ran = cig(home.path(), &script, engine, Some("300000"));
            let errors = String::from_utf8_lossy(&ran.stderr).into_owned();
            let at = errors
                .lines()
                .find_map(|line| line.trim().strip_prefix("--> "));
            let at = at.unwrap_or_else(|| panic!("{engine}: {wrong}\n{errors:.300}"));
            at.to_string()
        };
        assert_eq!(place("vm"), place("tree"), "{wrong}");
    }
}

/// Without a ceiling it's the machine's memory that ends it. And where nobody catches the error,
/// the run ends with it, at its line.
#[test]
fn a_list_whose_text_no_machine_holds_ends_the_run_with_an_error_and_not_the_process() {
    let home = tempfile::tempdir().expect("a folder");
    for says in [
        "exhale l",
        "stick said = \"${l}\"",
        "[1, l].join(\" \")",
        "json.stringify(l)",
        "csv.stringify([[l]])",
        "cough l",
        "pass.find(\"run\", l)",
    ] {
        for engine in ["vm", "tree"] {
            let ran = cig(
                home.path(),
                &format!("{TWICE_IN_EACH}{says}\n"),
                engine,
                None,
            );
            let errors = String::from_utf8_lossy(&ran.stderr);
            let what = format!("{engine}: {says}\n{errors:.300}");
            assert_eq!(ran.status.code(), Some(1), "{what}");
            assert!(errors.contains("error[E514 runtime]"), "{what}");
            assert!(
                errors.contains(&format!("{TOO_LONG}there is memory for")),
                "{what}"
            );
            assert!(errors.contains("s.cig:3:"), "{what}");
        }
    }
}

#[test]
fn what_comes_from_outside_is_read_up_to_the_ceiling() {
    let home = tempfile::tempdir().expect("a folder");
    let mut large = std::fs::File::create(home.path().join("large")).expect("a file");
    large
        .write_all("a=1\n".repeat(250_000).as_bytes())
        .expect("a file");
    drop(large);
    let through_a_program = match cfg!(unix) {
        true => READS_WHAT_IS_SAID,
        false => &[],
    };
    for (_, reads) in READS.iter().chain(through_a_program) {
        for (said, what) in caught(home.path(), "", reads) {
            assert!(said.starts_with("runtime "), "{what}");
            assert!(said.contains("ceiling of 300000"), "{what}");
            assert!(said.ends_with("on it goes\n"), "{what}");
        }
    }
}

/// A list that contains itself is written 512 levels deep. If it's in there once, that's a text like
/// any other, however long: 512 times what it has beside itself.
#[test]
fn a_list_that_contains_itself_once_has_a_text() {
    let home = tempfile::tempdir().expect("a folder");
    let script =
        "stick l = range(3000)\nl.push(l)\nexhale str(l).len(), repr(l).len(), \"${l}\".len()\n";
    // 10,890 digits, a comma and a blank behind each number, and two brackets.
    let long = 512 * (10_890 + 2 * 3000 + 2) + "…".len();
    for engine in ["vm", "tree"] {
        let ran = cig(home.path(), script, engine, None);
        let errors = String::from_utf8_lossy(&ran.stderr);
        assert!(ran.status.success(), "{engine}: {errors:.300}");
        let said = String::from_utf8_lossy(&ran.stdout);
        let characters = long - "…".len() + 1;
        let want = format!("{characters} {characters} {characters}\n");
        assert_eq!(said, want, "{engine}");
    }
}

/// An error about such a list says what it's about in a few characters.
#[test]
fn a_message_about_a_list_whose_text_no_machine_holds_is_short() {
    let home = tempfile::tempdir().expect("a folder");
    for wrong in [
        "\"x\".repeat(l)",
        "[1].slice(l)",
        "stick m = {n: l}\nm.inc(\"n\")",
    ] {
        for engine in ["vm", "tree"] {
            let ran = cig(
                home.path(),
                &format!("{TWICE_IN_EACH}{wrong}\n"),
                engine,
                None,
            );
            let errors = String::from_utf8_lossy(&ran.stderr);
            let what = format!("{engine}: {wrong}\n{errors:.300}");
            assert_eq!(ran.status.code(), Some(1), "{what}");
            assert!(errors.contains("E402") && errors.contains("[[["), "{what}");
            assert!(errors.len() < 2_000, "{} bytes, {what}", errors.len());
        }
    }
}

/// A script that got by with more than the ceiling still does, where nobody has set one: before
/// the last day of 2026 these didn't ask, and no release lowers a limit.
#[test]
fn a_text_above_the_ceiling_is_made_where_there_is_memory_for_it() {
    let home = tempfile::tempdir().expect("a folder");
    let script =
        "stick t = \"0123456789abcdef\".repeat(16777216)\nstick both = t + t.slice(0, 16)\n\
                  exhale both.len(), \"${both}!\".len()\n";
    let ran = cig(home.path(), script, "vm", None);
    let errors = String::from_utf8_lossy(&ran.stderr);
    assert!(ran.status.success(), "{errors:.300}");
    assert_eq!(
        String::from_utf8_lossy(&ran.stdout),
        "268435472 268435473\n"
    );
}

/// Two records that name each other hold each other, and so do a project and its files. They go all
/// the same when nobody can ask for them any more, while the script runs, and with them what only
/// they have (decision 0050). These here came to 390 MB and to 420.
#[test]
#[cfg(target_os = "linux")]
fn records_that_name_each_other_go_when_nobody_can_ask_for_them() {
    let home = tempfile::tempdir().expect("a folder");
    let pairs = "pull made(i) {
  stick a = {n: i, much: [i].repeat(100), other: null}
  stick b = {n: i, much: [i].repeat(100), other: a}
  a.other = b
  snuff b.other.n
}
stick many = 100000
";
    // Few of these hold as much.
    let projects = "pull made(i) {
  stick project = {files: [], n: i}
  for n in 0..50 { project.files.push({text: \"${i % 10}\".repeat(20000), of: project}) }
  snuff project.files[7].of.n
}
stick many = 400
";
    let and_then = "roll sum = 0
for i in 0..many { sum += made(i) }
exhale sum
for line in fs.read_text(\"/proc/self/status\").lines() {
  if line.starts_with(\"VmHWM\") { exhale line.split(\"\\t\")[1].trim() }
}
";
    for (made, sum) in [(pairs, "4999950000\n"), (projects, "79800\n")] {
        for engine in ["vm", "tree"] {
            let ran = cig(home.path(), &format!("{made}{and_then}"), engine, None);
            let said = String::from_utf8_lossy(&ran.stdout);
            let errors = String::from_utf8_lossy(&ran.stderr);
            let what = format!("{engine}: {said:.300}{errors:.300}");
            let peak = said.strip_prefix(sum).and_then(|peak| {
                let (kilobytes, _) = peak.split_once(" kB")?;
                kilobytes.parse::<u64>().ok()
            });
            assert!(peak.is_some_and(|peak| peak < 100_000), "{what}");
        }
    }
}
