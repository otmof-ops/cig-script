// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! A program that was lowered from another file shows a run-time error
//! where that file was written (section `written`, src/written.rs,
//! decision 0021). Each test builds its programs from the `cig` this test
//! run built, as a compiler does: the lowered text as the script, and the
//! file as written with its map beside it.

use cigscript::program::{self, Build, Section, Stage};
use cigscript::written::{self, Kind, Row};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// The file as a person wrote it, in a language of its own: `over`
/// divides, and `as int` converts.
const WRITTEN: &str = "stick d = 0\n\
    stick word = \"seven\"\n\
    if args.len() == 0 { exhale    10 over d }\n\
    if args[0] == \"made\" { exhale   word as int }\n\
    if args[0] == \"appended\" { exhale helper(d) } else if args[0] == \"in a text\" { exhale \"${d}: ${[d][7]}\" }\n";

/// What it was lowered to: `/` for `over`, a call of `int` around the
/// value, and a function appended after the file.
const LOWERED: &str = "stick d = 0\n\
    stick word = \"seven\"\n\
    if args.len() == 0 { exhale    10 / d }\n\
    if args[0] == \"made\" { exhale   int(word) }\n\
    if args[0] == \"appended\" { exhale helper(d) } else if args[0] == \"in a text\" { exhale \"${d}: ${[d][7]}\" }\n\
    pull helper(n) { snuff 10 / n }\n";

fn row(lowered: usize, written: usize, kind: Kind) -> Row {
    Row {
        lowered: lowered as u32,
        written: written as u32,
        kind,
    }
}

/// The map between the two texts, stretch by stretch.
fn rows() -> Vec<Row> {
    let (w, l) = (WRITTEN, LOWERED);
    let (w_over, l_slash) = (w.find("over").unwrap(), l.find("/ d").unwrap());
    let (w_word, l_int) = (w.find("word as int").unwrap(), l.find("int(word)").unwrap());
    let w_as = w_word + "word".len();
    vec![
        row(0, 0, Kind::Copied),
        row(l_slash, w_over, Kind::Made),
        row(l_slash + 1, w_over + "over".len(), Kind::Copied),
        row(l_int, w_word, Kind::Made),
        row(l_int + "int(".len(), w_word, Kind::Copied),
        row(l_int + "int(word".len(), w_as, Kind::Made),
        row(
            l_int + "int(word)".len(),
            w_as + " as int".len(),
            Kind::Copied,
        ),
        row(l.find("pull helper").unwrap(), 0, Kind::Appended),
    ]
}

struct Sandbox {
    dir: tempfile::TempDir,
}

impl Sandbox {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().expect("tempdir"),
        }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    /// The program a compiler makes of the two texts at `stage`, with
    /// `sections` after its script (and its bytecode, at stage `b`).
    fn program(&self, name: &str, stage: Stage, sections: Vec<Section>) -> PathBuf {
        let target = format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS);
        let mut b = Build::new(name, "tool.cigar", LOWERED, "test-compiler 0", &target);
        if stage == Stage::B {
            let ast = cigscript::syntax::parse(LOWERED).expect("the lowered text parses");
            let code = cigscript::lower::module_bytes(&ast, "tool.cigar")
                .unwrap_or_else(|_| panic!("the lowered text lowers"));
            b.stage = Stage::B;
            b.sections.push(Section {
                id: "bytecode".to_string(),
                version: cigscript::cig_bytecode::FORMAT_VERSION,
                encoding: program::Encoding::Stored,
                required: true,
                bytes: code,
            });
        }
        b.sections.extend(sections);
        let runtime = fs::read(env!("CARGO_BIN_EXE_cig")).unwrap();
        self.place(name, &program::append2(&runtime, &b).unwrap())
    }

    fn place(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
        let out = self.path().join("bin").join(file);
        fs::create_dir_all(out.parent().unwrap()).unwrap();
        let _ = fs::remove_file(&out);
        fs::write(&out, bytes).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&out, fs::Permissions::from_mode(0o755)).unwrap();
        }
        out
    }

    fn run(&self, exe: &Path, flags: &[&str], args: &[&str]) -> Output {
        let mut c = Command::new(exe);
        c.current_dir(self.path())
            .env("CIGSCRIPT_HOME", self.path().join("home"))
            .env("NO_COLOR", "1")
            .env("CIG_PLAIN", "1")
            .env("CIG_SEAL_KEY", "file")
            .env("CIG_AUTO_LOWER", "off")
            .env("CIG_DOCTOR", "0")
            .env("CIG_REPORTS", "never")
            .env("CIG_INTERNAL_TRACKER_DIR", self.path().join("tracker"))
            .env("CIG_UPDATE_MANIFEST", self.path().join("no-releases.json"))
            .env_remove("CI")
            .env_remove("CIG_VALIDATE")
            .env_remove(program::SELF_ENV)
            .args(flags)
            .arg("--")
            .args(args);
        // ETXTBSY: another test's fork can still hold a program just
        // written. That passes in a moment.
        for _ in 0..80 {
            match c.output() {
                Err(e) if cfg!(unix) && e.raw_os_error() == Some(26) => {
                    std::thread::sleep(std::time::Duration::from_millis(25));
                }
                other => return other.expect("run the program"),
            }
        }
        c.output().expect("run the program")
    }
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).to_string()
}

/// Where section `id`'s body starts in the program at `exe`.
fn body_at(exe: &Path, id: &str) -> usize {
    let mut f = fs::File::open(exe).unwrap();
    let l = program::read(&mut f).unwrap().unwrap();
    let e = l.entry(id).unwrap();
    (l.start + e.offset) as usize
}

fn with_map() -> Vec<Section> {
    vec![written::section(&rows(), WRITTEN).unwrap()]
}

const COPIED: &str = "error[E502 runtime]: division by zero\n  --> tool.cigar:3:32\n  |\n3 | if args.len() == 0 { exhale    10 over d }\n  |                                ^^^^^^^^^\n  = explain: cig explain E502\n";
const COPIED_LOWERED: &str = "error[E502 runtime]: division by zero\n  --> tool.cigar:3:32\n  |\n3 | if args.len() == 0 { exhale    10 / d }\n  |                                ^^^^^^\n  = explain: cig explain E502\n";

/// At either stage, each kind of place: copied text is shown as written, an
/// expression inside a text among it, made text as the whole line it was made
/// for, appended text as lowered.
#[test]
fn a_program_with_its_map_shows_each_kind_of_place() {
    let s = Sandbox::new();
    for stage in [Stage::A, Stage::B] {
        let exe = s.program(&format!("tool-{}", stage.as_str()), stage, with_map());
        let out = s.run(&exe, &[], &[]);
        assert_eq!(out.status.code(), Some(1), "{stage:?}");
        assert_eq!(text(&out.stderr), COPIED, "{stage:?}");
        let out = s.run(&exe, &[], &["made"]);
        let said = text(&out.stderr);
        // The whole line, from its first character to its last.
        let line = WRITTEN.lines().nth(3).unwrap();
        let want = format!(
            "  --> tool.cigar:4:1\n  |\n4 | {line}\n  | {}\n",
            "^".repeat(line.chars().count())
        );
        assert!(said.contains(&want), "{stage:?}: {said}");
        let out = s.run(&exe, &[], &["appended"]);
        let said = text(&out.stderr);
        assert!(
            said.contains("  --> tool.cigar:6:24\n  |\n6 | pull helper(n) { snuff 10 / n }\n"),
            "{stage:?}: {said}"
        );
        let out = s.run(&exe, &[], &["in a text"]);
        let said = text(&out.stderr);
        let line = WRITTEN.lines().nth(4).unwrap();
        let before = line.find("[d][7]").unwrap();
        let want = format!(
            "  --> tool.cigar:5:{}\n  |\n5 | {line}\n  | {}^^^^^^\n",
            before + 1,
            " ".repeat(before)
        );
        assert!(said.contains(&want), "{stage:?}: {said}");
    }
}

/// `--json` gives the place as written, and the run's record keeps it.
#[test]
fn json_and_the_runs_record_say_the_place_as_written() {
    let s = Sandbox::new();
    let exe = s.program("tool", Stage::B, with_map());
    let out = s.run(&exe, &["--json"], &["made"]);
    let said = text(&out.stdout);
    let d: serde_json::Value = said
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .find(|v| v.get("code").is_some())
        .unwrap_or_else(|| panic!("no diagnostic in {said}"));
    assert_eq!(
        (d["line"].as_u64(), d["col"].as_u64()),
        (Some(4), Some(1)),
        "{d}"
    );
    assert_eq!(d["file"], "tool.cigar");
    assert!(d.get("note").is_none(), "{d}");
    // The record of that run, as `cig runs` reads it.
    let runs = s.path().join("home").join("runs");
    let record = fs::read_dir(&runs)
        .unwrap()
        .flatten()
        .map(|e| e.path().join("run.json"))
        .find(|p| p.is_file())
        .unwrap_or_else(|| panic!("no run under {}", runs.display()));
    let record: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(record).unwrap()).unwrap();
    let kept = &record["diagnostic"];
    assert_eq!(
        (kept["line"].as_u64(), kept["col"].as_u64()),
        (Some(4), Some(1)),
        "{record}"
    );
}

/// A program without the section says what it always said, and one with
/// the section says the same wherever it has no error to show.
#[test]
fn a_program_without_the_section_is_as_it_was() {
    let s = Sandbox::new();
    for stage in [Stage::A, Stage::B] {
        let bare = s.program(&format!("bare-{}", stage.as_str()), stage, Vec::new());
        let out = s.run(&bare, &[], &[]);
        assert_eq!(out.status.code(), Some(1), "{stage:?}");
        assert_eq!(text(&out.stderr), COPIED_LOWERED, "{stage:?}");
        // The section is one more row of the table and nothing else.
        let with = s.program(&format!("with-{}", stage.as_str()), stage, with_map());
        let listed = text(&s.run(&with, &["--cig-program"], &[]).stdout);
        assert!(listed.contains("written"), "{listed}");
        let listed = text(&s.run(&bare, &["--cig-program"], &[]).stdout);
        assert!(!listed.contains("written"), "{listed}");
    }
}

/// A section that does not read never hides the program's own error: the
/// place is shown as lowered, with a note, and the exit code is the
/// error's. `CIG_VALIDATE=1` refuses such a program at its start.
#[test]
fn a_damaged_or_newer_section_shows_the_place_as_lowered_and_says_so() {
    let s = Sandbox::new();
    let good = s.program("good", Stage::B, with_map());
    let note = "  = note: the place is shown as lowered: this program's written section is damaged (E1050): ";
    // The program's own error, as a program without the section shows
    // it, and then the note.
    let shown_as = |out: &Output, why: &str| {
        let want = format!("{COPIED_LOWERED}{note}{why}\n");
        assert_eq!(text(&out.stderr), want);
        assert_eq!(out.status.code(), Some(1));
    };
    // A byte of the body changed: it no longer matches the table.
    let mut bytes = fs::read(&good).unwrap();
    let at = body_at(&good, written::SECTION);
    bytes[at + 5] ^= 0x40;
    let changed = s.place("changed", &bytes);
    let out = s.run(&changed, &[], &[]);
    shown_as(
        &out,
        "section `written`'s bytes do not match the sha256 in the section table",
    );
    // A run that ends well never reads the section: the same program
    // says nothing of it, and neither does a start that only lists it.
    let out = s.run(&changed, &[], &["fine"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert!(out.stderr.is_empty(), "{}", text(&out.stderr));
    let out = s.run(&changed, &["--cig-program"], &[]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    // A body of a later version: this cig reads version 1.
    let newer = Section {
        version: written::VERSION + 1,
        ..written::section(&rows(), WRITTEN).unwrap()
    };
    let exe = s.program("newer", Stage::B, vec![newer]);
    let out = s.run(&exe, &[], &[]);
    shown_as(
        &out,
        "section `written` is version 2; this cig reads version 1",
    );
    // A body that breaks a rule of its own (rows out of order) is refused
    // by the writer, as a reader would refuse it.
    let mut body = written::encode(&rows(), WRITTEN).unwrap();
    let (first, second) = (4 + 12, 4 + 24);
    let row: Vec<u8> = body[first..second].to_vec();
    body.copy_within(second..second + 12, first);
    body[second..second + 12].copy_from_slice(&row);
    let bad = Section {
        bytes: body,
        ..written::section(&rows(), WRITTEN).unwrap()
    };
    let target = format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS);
    let mut b = Build::new("bad", "tool.cigar", LOWERED, "test-compiler 0", &target);
    b.sections.push(bad);
    let e = program::append2(&fs::read(env!("CARGO_BIN_EXE_cig")).unwrap(), &b).unwrap_err();
    assert!(e.contains("is out of order"), "{e}");
    // `CIG_VALIDATE=1`: every section is read before anything runs.
    let out = Command::new(&changed)
        .current_dir(s.path())
        .env("CIGSCRIPT_HOME", s.path().join("home"))
        .env("NO_COLOR", "1")
        .env("CIG_SEAL_KEY", "file")
        .env("CIG_DOCTOR", "0")
        .env("CIG_REPORTS", "never")
        .env("CIG_VALIDATE", "1")
        .output()
        .unwrap();
    let said = text(&out.stderr);
    assert!(
        said.contains("E1050") && said.contains("section `written`"),
        "{said}"
    );
    assert!(text(&out.stdout).is_empty());
    // `--json` carries the note.
    let out = s.run(&changed, &["--json"], &[]);
    let said = text(&out.stdout);
    assert!(
        said.contains("\"note\":\"the place is shown as lowered"),
        "{said}"
    );
    assert!(said.contains("\"line\":3,\"col\":32"), "{said}");
}

/// Section `guesses` is the compiler's: what it guessed the native code
/// from. Nothing that runs a program reads it, so a program with it,
/// whole, damaged or of a version nobody wrote, says and does what the
/// program without it does.
#[test]
fn a_program_with_guesses_runs_as_without_them() {
    let s = Sandbox::new();
    let guesses = |version: u16, bytes: &[u8]| Section {
        id: program::GUESSES_SECTION.to_string(),
        version,
        encoding: program::Encoding::Stored,
        required: false,
        bytes: bytes.to_vec(),
    };
    let bare = s.program("bare", Stage::B, Vec::new());
    let whole = s.program("whole", Stage::B, vec![guesses(3, b"cigprof\0 and so on")]);
    let newer = s.program("newer", Stage::B, vec![guesses(99, b"something else")]);
    // Its body changed after the table was written.
    let mut bytes = fs::read(&whole).unwrap();
    let at = body_at(&whole, program::GUESSES_SECTION);
    bytes[at + 3] ^= 0x55;
    let damaged = s.place("damaged", &bytes);
    for args in [&[][..], &["made"], &["appended"], &["fine"]] {
        let want = s.run(&bare, &[], args);
        for exe in [&whole, &newer, &damaged] {
            let got = s.run(exe, &[], args);
            assert_eq!(got.status.code(), want.status.code(), "{args:?}");
            assert_eq!(text(&got.stdout), text(&want.stdout), "{args:?}");
            assert_eq!(text(&got.stderr), text(&want.stderr), "{args:?}");
        }
    }
    // It is listed, and it sorts before `native`, as an id a reader does
    // not know by name.
    let listed = text(&s.run(&whole, &["--cig-program"], &[]).stdout);
    assert!(listed.contains("guesses"), "{listed}");
    assert!(program::GUESSES_SECTION < program::NATIVE_SECTION);
    assert!(!program::KNOWN_SECTIONS.contains(&program::GUESSES_SECTION));
}

/// A program whose runtime does not know the section holds the table's
/// rules for it and skips it: its id sorts after the ids a reader knows by
/// name, as any id it does not know.
#[test]
fn the_section_sorts_where_an_unknown_id_does() {
    assert!(!program::KNOWN_SECTIONS.contains(&written::SECTION));
    assert!(written::SECTION > program::NATIVE_SECTION);
    let s = written::section(&rows(), WRITTEN).unwrap();
    assert!(!s.required);
}
