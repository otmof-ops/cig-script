// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Stage `c` programs (src/native.rs, src/vm/native.rs, docs/PROGRAMS.md):
//! a stage `b` program with a `native` section, whose code the VM calls
//! where a call's arguments are of an entry's row.
//!
//! Each test builds its program the way cigcompile does, from the `cig`
//! this test run built, with a native section assembled here by hand: no
//! code generator is needed to hold the runtime to its side. On x86-64
//! the section's code runs where cig has a loader (Linux, Windows,
//! macOS); everywhere else the same programs run their bytecode, which is
//! what the tests then expect.

use cigscript::cig_bytecode as bc;
use cigscript::cig_native::{self as native, op, Arch, Entry, Exit, Site, Ty};
use cigscript::program::{self, Build, Encoding, Section, Stage, NATIVE_ALIGN, NATIVE_SECTION};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// This machine runs the tests' native code: it is x86-64, which the
/// code is for, and a system cig loads native code on.
const NATIVE: bool = cfg!(target_arch = "x86_64") && native::loader::LOADS;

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

    /// `bytes` as an executable named `name`: always a new file.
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

    fn command(&self, exe: &Path) -> Command {
        let mut c = Command::new(exe);
        c.current_dir(self.path())
            .env("CIGSCRIPT_HOME", self.path().join("home"))
            .env("NO_COLOR", "1")
            .env("CIG_SEAL_KEY", "file")
            .env("CIG_AUTO_LOWER", "off")
            .env("CIG_DOCTOR", "0")
            .env("CIG_REPORTS", "never")
            .env("CIG_INTERNAL_TRACKER_DIR", self.path().join("tracker"))
            .env("CIG_UPDATE_MANIFEST", self.path().join("no-releases.json"))
            .env_remove("CI")
            .env_remove("CIG_MAX_STEPS")
            .env_remove(program::VALIDATE_ENV)
            .env_remove(program::NATIVE_ENV)
            .env_remove(program::SELF_ENV);
        c
    }

    /// `cig run` of the script, on the tree-walker.
    fn walker(&self, script: &str, args: &[&str]) -> Output {
        self.command(Path::new(env!("CARGO_BIN_EXE_cig")))
            .arg("run")
            .arg(script)
            .args(args)
            .output()
            .expect("run cig")
    }

    fn prog(&self, exe: &Path, args: &[&str]) -> Output {
        output(self.command(exe).args(args)).expect("run the program")
    }

    /// The stage `c` program of `source`, with the native section `make`
    /// gives for its module (`None`: whatever `make` wrote as bytes).
    fn compile(&self, name: &str, source: &str, native: &[u8], module: &[u8]) -> PathBuf {
        let script = format!("{name}.cig");
        fs::write(self.path().join(&script), source).unwrap();
        let target = format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS);
        let mut b = Build::new(name, &script, source, "test-compiler 0", &target);
        b.stage = Stage::C;
        // A program's name says here what its record names as the back end.
        b.backend = name.strip_prefix("by-").map(str::to_string);
        b.sections.push(Section {
            id: "bytecode".to_string(),
            version: bc::FORMAT_VERSION,
            encoding: Encoding::Stored,
            required: true,
            bytes: module.to_vec(),
        });
        b.sections.push(Section {
            id: NATIVE_SECTION.to_string(),
            version: 1,
            encoding: Encoding::Stored,
            required: false,
            bytes: native.to_vec(),
        });
        let runtime = fs::read(env!("CARGO_BIN_EXE_cig")).unwrap();
        self.place(name, &program::append2(&runtime, &b).expect("a program"))
    }
}

/// Run a program just written. A multithreaded test process can hit
/// ETXTBSY: another test's fork still holds the file open for writing
/// between its fork and its exec. That passes in a moment; try again.
fn output(c: &mut Command) -> std::io::Result<Output> {
    for _ in 0..80 {
        match c.output() {
            Err(e) if cfg!(unix) && e.raw_os_error() == Some(26) => {
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            other => return other,
        }
    }
    c.output()
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).to_string()
}

/// Run ids differ between two runs; nothing else may.
fn normal(s: &str) -> String {
    let re = regex::Regex::new(r"\d{8}T\d{6}-[0-9a-f]{6}").unwrap();
    re.replace_all(s, "<run>").to_string()
}

fn same(a: &Output, b: &Output, what: &str) {
    assert_eq!(
        (
            a.status.code(),
            normal(&text(&a.stdout)),
            normal(&text(&a.stderr))
        ),
        (
            b.status.code(),
            normal(&text(&b.stdout)),
            normal(&text(&b.stderr))
        ),
        "{what}"
    );
}

/// A script lowered as cigcompile lowers it: the module's bytes, its
/// hash, and each named function's index in it.
struct Lowered {
    module: Vec<u8>,
    hash: [u8; 32],
    index: BTreeMap<String, u32>,
}

fn lower(source: &str) -> Lowered {
    let ast = cigscript::syntax::parse(source).expect("the script parses");
    let errors = cigscript::check::check(&ast, &[]).errors;
    assert!(
        errors.is_empty(),
        "the script checks: {:?}",
        errors.iter().map(|e| &e.message).collect::<Vec<_>>()
    );
    let l = cigscript::lower::lowered_with_cir(&ast, "t.cig", cigscript::lower::DEFAULT_LEVEL)
        .expect("the script lowers");
    let index = l
        .funcs
        .iter()
        .zip(0u32..)
        .filter_map(|(f, i)| Some((l.cir.funcs.get(f.0 as usize)?.name.clone()?, i)))
        .collect();
    Lowered {
        hash: bc::module_hash(&l.bytes).expect("a module has a header"),
        module: l.bytes,
        index,
    }
}

// ----- the native code -------------------------------------------------
//
// x86-64, System V: the context in rdi, the arguments in rsi, the result
// slot in rdx, the status in eax. `Context`: steps_left at 0, site at 16,
// flags at 20, left at 24, right at 32.

/// `add(a, b)` on two ints, as the code generator compiles it: its one
/// statement's step (an exit at site 9 when that spends the budget),
/// then the sum, or an exit at site 0 with both operands when it
/// overflows.
#[rustfmt::skip]
const ADD: &[u8] = &[
    0x48, 0x8B, 0x07,                         // mov rax, [rdi]
    0x48, 0x83, 0xE8, 0x01,                   // sub rax, 1
    0x48, 0x89, 0x07,                         // mov [rdi], rax
    0x78, 0x2A,                               // js  +42 (the budget)
    0x48, 0x8B, 0x06,                         // mov rax, [rsi]
    0x48, 0x8B, 0x4E, 0x08,                   // mov rcx, [rsi+8]
    0x49, 0x89, 0xC0,                         // mov r8, rax
    0x49, 0x01, 0xC8,                         // add r8, rcx
    0x70, 0x06,                               // jo  +6 (the overflow)
    0x4C, 0x89, 0x02,                         // mov [rdx], r8
    0x31, 0xC0,                               // xor eax, eax
    0xC3,                                     // ret
    0xC7, 0x47, 0x10, 0x00, 0x00, 0x00, 0x00, // mov dword [rdi+16], 0
    0x48, 0x89, 0x47, 0x18,                   // mov [rdi+24], rax
    0x48, 0x89, 0x4F, 0x20,                   // mov [rdi+32], rcx
    0xB8, 0x01, 0x00, 0x00, 0x00,             // mov eax, 1
    0xC3,                                     // ret
    0xC7, 0x47, 0x10, 0x09, 0x00, 0x00, 0x00, // mov dword [rdi+16], 9
    0xB8, 0x04, 0x00, 0x00, 0x00,             // mov eax, 4
    0xC3,                                     // ret
];

/// `stub(site, left, right, flags, steps, status)`: code that does what
/// its arguments say, to drive every way native code can come back. It
/// writes the site, the operands and the flags to the context, takes
/// `steps` from the steps left, puts `left` in the result slot, and
/// returns `status`.
#[rustfmt::skip]
const STUB: &[u8] = &[
    0x48, 0x8B, 0x06,                         // mov rax, [rsi]
    0x89, 0x47, 0x10,                         // mov [rdi+16], eax
    0x48, 0x8B, 0x46, 0x08,                   // mov rax, [rsi+8]
    0x48, 0x89, 0x47, 0x18,                   // mov [rdi+24], rax
    0x48, 0x89, 0x02,                         // mov [rdx], rax
    0x48, 0x8B, 0x46, 0x10,                   // mov rax, [rsi+16]
    0x48, 0x89, 0x47, 0x20,                   // mov [rdi+32], rax
    0x48, 0x8B, 0x46, 0x18,                   // mov rax, [rsi+24]
    0x89, 0x47, 0x14,                         // mov [rdi+20], eax
    0x48, 0x8B, 0x46, 0x20,                   // mov rax, [rsi+32]
    0x48, 0x29, 0x07,                         // sub [rdi], rax
    0x48, 0x8B, 0x46, 0x28,                   // mov rax, [rsi+40]
    0xC3,                                     // ret
];

/// Where `needle` is in `source`: a site's position.
fn at(source: &str, needle: &str) -> (u32, u32, u32, u32) {
    let start = source
        .find(needle)
        .unwrap_or_else(|| panic!("no `{needle}`"));
    let line = source[..start].matches('\n').count() + 1;
    let col = start - source[..start].rfind('\n').map_or(0, |n| n + 1) + 1;
    (
        start as u32,
        (start + needle.len()) as u32,
        line as u32,
        col as u32,
    )
}

fn site(source: &str, needle: &str, kind: Exit, op: u8, left: Ty, right: Ty) -> Site {
    let (start, end, line, col) = at(source, needle);
    Site {
        start,
        end,
        line,
        col,
        kind,
        op,
        left,
        right,
        in_loop: false,
    }
}

/// The tests' script: `add`, compiled for real, and the stubs, whose
/// bytecode returns -1 so a result says which of the two ran. The marks
/// in the comments are where the sites point.
const SCRIPT: &str = "\
pull add(a, b) { snuff a + b }
pull stub(site, left, right, flags, steps, status) { snuff -1 }
pull stubf(site, left, right, flags, steps, status) { snuff -1 }
pull stubb(site, left, right, flags, steps, status) { snuff -1 }
pull stubn(site, left, right, flags, steps, status) { snuff -1 }
# mark-budget
# mark-loop
# mark-depth
# mark-negate
# mark-range
# mark-divide
# mark-order
# mark-modulo
";

/// The sites the stub can leave from, by index.
fn sites(source: &str) -> Vec<Site> {
    use Ty::{Float, Int, Null};
    vec![
        site(source, "a + b", Exit::Operator, op::ADD, Int, Int),
        site(source, "mark-budget", Exit::Budget, 0, Null, Null),
        Site {
            in_loop: true,
            ..site(source, "mark-loop", Exit::Budget, 0, Null, Null)
        },
        site(source, "mark-depth", Exit::Depth, 0, Null, Null),
        site(source, "mark-negate", Exit::Negate, 0, Int, Null),
        site(source, "mark-range", Exit::Range, 0, Int, Int),
        site(source, "mark-divide", Exit::Operator, op::DIV, Float, Float),
        site(source, "mark-order", Exit::Operator, op::LT, Float, Float),
        site(source, "mark-modulo", Exit::Operator, op::REM, Int, Int),
        // `add`'s one statement: its step mark.
        site(source, "snuff a + b", Exit::Budget, 0, Null, Null),
    ]
}

/// The section for `source` (which starts with [`SCRIPT`]): `add` for
/// two ints; `stub` for six ints, and for a float in `left` (its result
/// then a float); `stubf`, `stubb` and `stubn` with a float, a bool and
/// null in `left` and as their result.
fn section(source: &str, l: &Lowered) -> native::Section {
    use Ty::{Bool, Float, Int, Null};
    let stub = ADD.len() as u32;
    let row = |left: Ty| vec![Int, left, Int, Int, Int, Int];
    let entry = |name: &str, offset: u32, args: Vec<Ty>, ret: Ty| Entry {
        func: l.index[name],
        offset,
        args,
        ret,
    };
    let mut entries = vec![
        entry("add", 0, vec![Int, Int], Int),
        entry("stub", stub, row(Int), Int),
        entry("stub", stub, row(Float), Float),
        entry("stubf", stub, row(Float), Float),
        entry("stubb", stub, row(Bool), Bool),
        entry("stubn", stub, row(Null), Null),
    ];
    entries.sort_by(|a, b| (a.func, &a.args).cmp(&(b.func, &b.args)));
    native::Section {
        arch: Arch::X86_64,
        module: l.hash,
        code: [ADD, STUB].concat(),
        entries,
        sites: sites(source),
        bodies: Vec::new(),
        rule: native::Rule::None,
    }
}

/// The program of [`SCRIPT`] and `rest`, with the tests' native code.
fn program(s: &Sandbox, name: &str, rest: &str) -> PathBuf {
    let source = format!("{SCRIPT}{rest}");
    let l = lower(&source);
    let body = section(&source, &l).to_bytes().expect("a section");
    s.compile(name, &source, &body, &l.module)
}

/// What the program of `rest` prints, and that it ended well.
fn prints(rest: &str) -> String {
    let s = Sandbox::new();
    let exe = program(&s, "p", rest);
    let out = s.prog(&exe, &[]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    text(&out.stdout)
}

// ----- the section in the program --------------------------------------

/// The `cig` these programs are built on says, in its bytes, that it
/// runs stage `c` programs and reads the bytecode this cig writes: what a
/// compiler reads before it builds one.
#[test]
fn the_cig_binary_says_it_runs_stage_c_programs_and_which_bytecode_it_reads() {
    let bytes = fs::read(env!("CARGO_BIN_EXE_cig")).unwrap();
    assert_eq!(program::runtime_stages(&bytes), "abc");
    assert_eq!(
        program::runtime_bytecode(&bytes),
        u32::from(cigscript::cig_bytecode::FORMAT_VERSION)
    );
    assert_eq!(program::stages_made_for(&bytes), "abc");
    assert!(program::runtime_runs(&bytes, Stage::C));
}

#[test]
fn a_programs_native_section_lies_on_a_64_kib_boundary_behind_zeros() {
    let s = Sandbox::new();
    let exe = program(&s, "p", "exhale add(40, 2)\n");
    let bytes = fs::read(&exe).unwrap();
    let mut f = fs::File::open(&exe).unwrap();
    let l = program::read(&mut f).unwrap().unwrap();
    assert_eq!(l.stage(), Stage::C);
    let e = l.entry(NATIVE_SECTION).expect("a native section");
    let start = (l.start + e.offset) as usize;
    assert_eq!(start as u64 % NATIVE_ALIGN, 0);
    assert!(!e.required());
    assert_eq!(e.encoding(), Some(Encoding::Stored));
    // The section before it ends less than 64 KiB earlier, and what lies
    // between is zeros.
    let b = l.entry("bytecode").unwrap();
    let before = (l.start + b.offset + b.length) as usize;
    assert!(start - before < NATIVE_ALIGN as usize);
    assert!(bytes[before..start].iter().all(|b| *b == 0));
    // Every other body keeps its own alignment.
    for id in ["source", "bytecode"] {
        assert_eq!((l.start + l.entry(id).unwrap().offset) % program::ALIGN, 0);
    }
    // The body is the section, and reads back.
    let body = &bytes[start..start + e.length as usize];
    let t = native::Tables::parse(body).expect("the section reads");
    assert_eq!(
        (t.arch, t.entries.len(), t.sites.len()),
        (Arch::X86_64, 6, 10)
    );
}

#[test]
fn the_program_says_what_its_native_section_holds() {
    let s = Sandbox::new();
    // The record of a program from before there was a choice names nothing
    // that made its machine code.
    for (name, by) in [("p", ""), ("by-hand", " by the back end `hand`")] {
        let exe = program(&s, name, "exhale add(40, 2)\n");
        let out = s.prog(&exe, &["--cig-program"]);
        let said = text(&out.stdout);
        assert!(said.contains("format         2, stage c"), "{said}");
        let line = said
            .lines()
            .find(|l| l.contains("native code"))
            .unwrap_or_else(|| panic!("no native line:\n{said}"));
        let want = if NATIVE {
            format!("6 entries for x86-64{by}, this machine's")
        } else if native::loader::LOADS {
            format!("6 entries for x86-64{by}, not this machine's: the bytecode runs")
        } else {
            "not loaded on this system: the bytecode runs".to_string()
        };
        assert_eq!(line.trim(), format!("native code    {want}"));
        let said = text(&s.prog(&exe, &["--cig-program", "--json"]).stdout);
        let json: serde_json::Value = serde_json::from_str(&said).expect("json");
        assert_eq!(json["backend"].as_str(), name.strip_prefix("by-"), "{said}");
    }
}

// ----- bodies ----------------------------------------------------------

/// A body that stops at once: `xor eax, eax; ret` is `At(0)`, "the
/// bytecode goes on at pc 0".
const AT_ZERO: &[u8] = &[0x31, 0xC0, 0xC3];

/// How the body of a function that takes no call begins. Called, by the
/// runtime or by another body, it is lent the arguments, which lie in none of its
/// registers. This one answers `REFUSED` with nothing done, and the runtime puts them
/// there and enters it at pc 0. A call has the highest bit of `esi` (`CALLED`):
/// `cmp esi, 0; jge +8; mov rax, REFUSED; ret`.
const REFUSES_CALLS: &[u8] = &[
    0x83, 0xFE, 0x00, 0x7D, 0x08, 0x48, 0xC7, 0xC0, 0xEF, 0xFF, 0xFF, 0xFF, 0xC3,
];

/// A body that reports a defect at pc 3: `movabs rax, (2 << 32) | 3; ret`.
const DEFECT_AT_3: &[u8] = &[0x48, 0xB8, 0x03, 0, 0, 0, 0x02, 0, 0, 0, 0xC3];

/// The program of `rest` whose native section also holds a body for
/// function `func`, made of `code`, with the resume points `resumes`,
/// built with a body for every function: the body is entered whatever
/// its guesses do.
fn program_with_body(s: &Sandbox, rest: &str, func: u32, code: &[u8], resumes: &[u32]) -> PathBuf {
    program_with_body_under(s, rest, func, code, resumes, native::Rule::Every)
}

/// [`program_with_body`] with the section's rule `rule`. Under
/// [`native::Rule::Loops`], the plan's, a body's failed guesses and
/// leaves are counted against it, and the give-up rule can close its
/// resume points.
fn program_with_body_under(
    s: &Sandbox,
    rest: &str,
    func: u32,
    code: &[u8],
    resumes: &[u32],
    rule: native::Rule,
) -> PathBuf {
    let source = format!("{SCRIPT}{rest}");
    let l = lower(&source);
    let mut section = section(&source, &l);
    let offset = section.code.len() as u32;
    section.code.extend_from_slice(code);
    section.bodies.push(native::Body {
        func,
        offset,
        resumes: resumes.to_vec(),
        calls: vec![],
    });
    section.rule = rule;
    s.compile(
        "p",
        &source,
        &section.to_bytes().expect("a section"),
        &l.module,
    )
}

/// A body that leaves on a guess wherever it is entered: it sets the
/// mark of a guess's leave (bit 1 of `flags`, at 20) and stops at pc 0
/// with nothing run: `or dword [rdi + 20], 2; xor eax, eax; ret`.
const LEAVES_AT_ZERO: &[u8] = &[0x83, 0x4F, 0x14, 0x02, 0x31, 0xC0, 0xC3];

#[test]
fn a_compiled_program_says_what_its_native_code_did_and_the_points_it_closed() {
    if !NATIVE {
        return;
    }
    assert_eq!(native::layout::CONTEXT_FLAGS, 20, "where the body writes");
    assert_eq!(native::Context::LEFT_ON_A_GUESS, 1 << 1, "the bit it sets");
    assert_eq!(
        native::layout::CALLED,
        1 << 31,
        "the bit that a call enters it with"
    );
    assert_eq!(
        native::layout::REFUSED,
        -17_i64 as u64,
        "what it answers to one"
    );
    let s = Sandbox::new();
    let rest = "\
pull bump(n) { snuff n + 1 }
roll i = 0
roll t = 0
while i < 200 {
  t = bump(t)
  i += 1
}
exhale t
";
    let bump = lower(&format!("{SCRIPT}{rest}")).index["bump"];
    let guesses = [REFUSES_CALLS, LEAVES_AT_ZERO].concat();
    let no_guess = [REFUSES_CALLS, AT_ZERO].concat();
    let stats = s.path().join("native-stats");
    // What a run of `exe` wrote to the stats file, with the variable
    // set when `asked`, and native code off when not `native_on`.
    let run = |exe: &Path, asked: bool, native_on: bool| -> String {
        let _ = fs::remove_file(&stats);
        let mut c = s.command(exe);
        if asked {
            c.env("CIG_INTERNAL_NATIVE_STATS", &stats);
        }
        if !native_on {
            c.env("CIG_NATIVE", "0");
        }
        let out = output(&mut c).unwrap();
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert_eq!(text(&out.stdout), "200\n", "the same run");
        fs::read_to_string(&stats).unwrap_or_default()
    };
    // `bump`'s body leaves at every call and counts nothing of its own:
    // the 64th leave closes its one resume point, and the other 136
    // calls run the bytecode alone.
    let leaves = program_with_body_under(&s, rest, bump, &guesses, &[0], native::Rule::Loops);
    assert_eq!(
        run(&leaves, true, true),
        "attached=1 loaded=yes entered=1 steps=0 refused=0 entries=6 unit=no closed=1\n"
    );
    // Nothing is written where none asked, nor by a run that loaded no
    // native code.
    assert_eq!(run(&leaves, false, true), "");
    assert_eq!(run(&leaves, true, false), "");
    // A body entered whatever its guesses do closes nothing, and nor
    // does one that stops without the mark.
    let patient = program_with_body_under(&s, rest, bump, &guesses, &[0], native::Rule::Every);
    let stops = program_with_body_under(&s, rest, bump, &no_guess, &[0], native::Rule::Loops);
    for exe in [&patient, &stops] {
        assert_eq!(
            run(exe, true, true),
            "attached=1 loaded=yes entered=1 steps=0 refused=0 entries=6 unit=no closed=0\n"
        );
    }
}

/// `--explain-tiers` of a compiled program (#339): the engine its stage
/// gives it, and one sentence for the native code it was compiled with
/// and what that did, a body that lost its guesses included. And `cig
/// cherry why` of a program: a sentence, and no error.
#[test]
fn a_program_asked_to_explain_its_tiers_says_them_in_a_sentence() {
    if !NATIVE {
        return;
    }
    let s = Sandbox::new();
    let rest = "\
pull bump(n) { snuff n + 1 }
roll i = 0
roll t = 0
while i < 200 {
  t = bump(t)
  i += 1
}
exhale t
";
    let bump = lower(&format!("{SCRIPT}{rest}")).index["bump"];
    // `bump`'s body leaves on a guess at every call: its one way in is
    // given back to the bytecode at the 64th.
    let leaves = [REFUSES_CALLS, LEAVES_AT_ZERO].concat();
    let leaves = program_with_body_under(&s, rest, bump, &leaves, &[0], native::Rule::Loops);
    let said = |args: &[&str], vars: &[(&str, &str)]| -> Vec<String> {
        let mut c = s.command(&leaves);
        c.args(args);
        for (name, value) in vars {
            c.env(name, value);
        }
        let out = output(&mut c).unwrap();
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert_eq!(text(&out.stdout), "200\n", "the same run");
        text(&out.stderr).lines().map(str::to_string).collect()
    };
    assert_eq!(
        said(&[], &[]),
        Vec::<String>::new(),
        "nothing without the flag"
    );
    let explained = said(&["--explain-tiers"], &[]);
    assert_eq!(explained.len(), 3, "{explained:?}");
    assert!(
        explained[0].starts_with("tiers of ") && explained[0].ends_with(", this run:"),
        "{explained:?}"
    );
    assert_eq!(
        explained[1..],
        [
            "  engine: the bytecode VM: a compiled program runs the bytecode it carries.",
            "  native code: what the program was compiled with (1 loop body, 6 typed entries): in this run the native code of 1 function was loaded and counted no steps. It gave 1 way in back to the bytecode, where its guesses failed too often. A compiled program takes no samples, and its runs do not warm it.",
        ]
    );
    // With its native code off, and on the tree-walker.
    assert_eq!(
        said(&["--explain-tiers"], &[("CIG_NATIVE", "0")])[2],
        "  native code: none loaded: the program carries none, or none for this machine, or CIG_NATIVE=0 turned it off. A compiled program takes no samples, and its runs do not warm it."
    );
    assert_eq!(
        said(&["--interp", "--explain-tiers"], &[])[1],
        "  engine: the tree-walker: this compiled program carries no bytecode (stage a), or `--interp` was said."
    );
    // The program's own help names the flag, and its own arguments
    // still follow the run's.
    let help = output(s.command(&leaves).arg("--help")).unwrap();
    assert!(text(&help.stdout).contains("  --explain-tiers    after the run, say which engine ran it and what native code it had\n"), "{}", text(&help.stdout));
    assert_eq!(
        said(&["--explain-tiers", "--", "--explain-tiers"], &[]).len(),
        3
    );
    // `cig cherry why` of a program weighs nothing and says why.
    let why = output(
        s.command(Path::new(env!("CARGO_BIN_EXE_cig")))
            .args(["cherry", "why"])
            .arg(&leaves),
    )
    .unwrap();
    assert_eq!(why.status.code(), Some(0), "{}", text(&why.stderr));
    assert_eq!(text(&why.stderr), "");
    assert_eq!(
        text(&why.stdout),
        format!(
            "nothing to weigh in {}: it is a compiled program and not a script: what native code it has was made when it was compiled, it takes no samples and keeps no profile, so its runs do not change it and there is nothing to weigh\n",
            leaves.display()
        )
    );
}

#[test]
fn a_body_is_entered_and_the_bytecode_goes_on_where_it_stops() {
    if !NATIVE {
        return;
    }
    let s = Sandbox::new();
    let rest = "exhale add(40, 2)\n";
    // The top level's body says "go on at pc 0": the bytecode runs it.
    let exe = program_with_body(&s, rest, 0, AT_ZERO, &[0]);
    for validate in [false, true] {
        let mut c = s.command(&exe);
        if validate {
            c.env(program::VALIDATE_ENV, "1");
        }
        let out = output(&mut c).unwrap();
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        assert_eq!(text(&out.stdout), "42\n");
    }
    let said = text(&s.prog(&exe, &["--cig-program"]).stdout);
    assert!(
        said.contains("native code    1 body and 6 entries for x86-64, this machine's"),
        "{said}"
    );
    // That the body is entered, not passed over: one that reports a
    // defect stops the run before anything is printed.
    let exe = program_with_body(&s, rest, 0, DEFECT_AT_3, &[0]);
    let out = s.prog(&exe, &[]);
    assert_ne!(out.status.code(), Some(0));
    assert_eq!(text(&out.stdout), "");
    let err = text(&out.stderr);
    assert!(
        err.contains("the native body of fn0") && err.contains("at pc 3"),
        "{err}"
    );
    // Without its native code the same program runs its bytecode.
    let out = output(s.command(&exe).env("CIG_NATIVE", "0")).unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(text(&out.stdout), "42\n");
}

#[test]
fn a_body_that_cannot_be_entered_is_not_used_and_is_damage_when_checked() {
    if !NATIVE {
        return;
    }
    let s = Sandbox::new();
    let rest = "exhale add(40, 2)\n";
    for (what, func, resumes, said) in [
        (
            "a resume point past the function",
            0u32,
            vec![0u32, 9_999],
            "the body of fn0 has a resume point that starts no instruction of it",
        ),
        (
            "a function the module does not have",
            900,
            vec![0],
            "body 0 is for function 900, which the module does not have",
        ),
    ] {
        // The body would report a defect if it were entered.
        let exe = program_with_body(&s, rest, func, DEFECT_AT_3, &resumes);
        let plain = s.prog(&exe, &[]);
        assert_eq!(
            plain.status.code(),
            Some(0),
            "{what}: {}",
            text(&plain.stderr)
        );
        assert_eq!(text(&plain.stdout), "42\n", "{what}");
        let checked = output(s.command(&exe).env(program::VALIDATE_ENV, "1")).unwrap();
        assert_eq!(checked.status.code(), Some(3), "{what}");
        let err = text(&checked.stderr);
        assert!(err.contains("E1050") && err.contains(said), "{what}: {err}");
    }
}

/// On Linux a program's machine code comes a piece at a time, each checked when the first
/// function in it is wanted (section `pieces`). So damage in one piece takes the machine code
/// from the functions that lie in it, and from no others. Each body here reports a defect:
/// that's how a run shows which one it entered.
#[cfg(target_os = "linux")]
#[test]
fn damage_in_a_piece_of_the_code_is_damage_to_the_functions_in_it() {
    if !NATIVE {
        return;
    }
    let s = Sandbox::new();
    let rest = "pull first() { snuff 1 }\npull second() { snuff 2 }\n\
                exhale add(40, 2)\nexhale first()\nexhale second()\n";
    let source = format!("{SCRIPT}{rest}");
    let l = lower(&source);
    let mut section = section(&source, &l);
    let piece = cigscript::pieces::PIECE as usize;
    // The typed entries lie in the first piece, `first`'s body in the second and the third,
    // and `second`'s in the fourth.
    for (name, at) in [("first", piece), ("second", 3 * piece)] {
        section.code.resize(at, 0xCC);
        section.code.extend([REFUSES_CALLS, DEFECT_AT_3].concat());
        section.bodies.push(native::Body {
            func: l.index[name],
            offset: at as u32,
            resumes: vec![0],
            calls: vec![],
        });
    }
    section.rule = native::Rule::Every;
    let code = section.code.len();
    let native = section.to_bytes().expect("a section");
    let whole = s.compile("p", &source, &native, &l.module);
    let bytes = fs::read(&whole).unwrap();
    let read = program::read(&mut fs::File::open(&whole).unwrap());
    let read = read.unwrap().expect("a program");
    let of = |id: &str| (read.start + read.entry(id).expect(id).offset) as usize;
    let (at, pieces) = (of(NATIVE_SECTION), of(cigscript::pieces::SECTION));
    let defect = |name: &str| format!("the native body of fn{}", l.index[name]);
    let (first, second) = (defect("first"), defect("second"));
    // Which bytes are others, what is printed, and whose body the run ends in.
    for (others, prints, ends_in) in [
        (&[][..], "42\n", Some(&first)),
        // Between the functions, or in the last bytes of a piece: it's a piece all the same.
        (&[at + 2 * piece - 1], "42\n1\n", Some(&second)),
        (&[at + 2 * piece + 5], "42\n1\n", Some(&second)),
        (&[at + 3 * piece], "42\n", Some(&first)),
        (&[at + piece, at + code - 1], "42\n1\n2\n", None),
        // The entries: one may call any other, and without them there is no machine code.
        (&[at + piece - 1], "42\n1\n2\n", None),
        // The tables behind the code, and what the pieces are checked by.
        (&[at + code + 8], "42\n1\n2\n", None),
        (&[pieces + 41], "42\n1\n2\n", None),
    ] {
        let mut bytes = bytes.clone();
        others.iter().for_each(|at| bytes[*at] ^= 0x10);
        let exe = s.place("damaged", &bytes);
        let out = s.prog(&exe, &[]);
        assert_eq!(text(&out.stdout), prints, "{others:?}");
        let err = text(&out.stderr);
        assert_eq!(out.status.success(), ends_in.is_none(), "{others:?}: {err}");
        assert!(
            ends_in.is_none_or(|who| err.contains(who)),
            "{others:?}: {err}"
        );
        // Whoever has a program checked is told, and nothing of it runs.
        let checked = output(s.command(&exe).env(program::VALIDATE_ENV, "1")).unwrap();
        let err = text(&checked.stderr);
        assert_eq!(
            err.contains("E1050"),
            !others.is_empty(),
            "{others:?}: {err}"
        );
    }
    // Whoever changes a piece and its hash with it has changed section `pieces`, and the
    // table has the hash of that.
    let (mut bytes, second_piece) = (bytes, at + piece..at + 2 * piece);
    bytes[second_piece.end - 1] ^= 0x10;
    let hash = blake3::hash(&bytes[second_piece]);
    bytes[pieces + 40 + 32..][..32].copy_from_slice(hash.as_bytes());
    let exe = s.place("damaged", &bytes);
    assert_eq!(text(&s.prog(&exe, &[]).stdout), "42\n1\n2\n");
    let said = text(&s.prog(&exe, &["--explain-tiers"]).stderr);
    let why = "section `pieces`' bytes do not match the sha256 in the section table";
    assert!(said.contains(why), "{said}");
}

/// The code of a function that's first called late comes late, and still from the program that
/// was started: whatever has its name by then. (Its file can't be written to while it runs, or
/// where that's possible, `src/native.rs` has the test.)
#[cfg(target_os = "linux")]
#[test]
fn code_that_comes_late_is_of_the_program_that_was_started() {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;
    if !NATIVE {
        return;
    }
    let s = Sandbox::new();
    let rest = "pull first() { snuff 1 }\npull second() { snuff 2 }\nexhale 0\n\
                while not fs.exists(\"go\") { time.sleep_ms(5) }\n\
                exhale first()\nexhale second()\n";
    let source = format!("{SCRIPT}{rest}");
    let l = lower(&source);
    let made = |second: &[u8]| {
        let mut section = section(&source, &l);
        for (name, code) in [("first", AT_ZERO), ("second", second)] {
            let at = section.code.len().next_multiple_of(65_536);
            section.code.resize(at, 0xCC);
            section.code.extend([REFUSES_CALLS, code].concat());
            section.bodies.push(native::Body {
                func: l.index[name],
                offset: at as u32,
                resumes: vec![0],
                calls: vec![],
            });
        }
        section.rule = native::Rule::Every;
        section.to_bytes().expect("a section")
    };
    // The program that's started reports a defect in `second`, and the other one doesn't.
    let other = s.compile("other", &source, &made(AT_ZERO), &l.module);
    let started = s.compile("p", &source, &made(DEFECT_AT_3), &l.module);
    let mut run = s.command(&started);
    run.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut run = loop {
        // As `output` has it.
        match run.spawn() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            run => break run.expect("it starts"),
        }
    };
    let mut lines = BufReader::new(run.stdout.take().expect("its output")).lines();
    let mut line = || lines.next().map(|line| line.expect("text"));
    assert_eq!(line().as_deref(), Some("0"));
    fs::rename(&other, &started).expect("another program has its name");
    fs::write(s.path().join("go"), "").expect("lets it go on");
    assert_eq!((line().as_deref(), line()), (Some("1"), None));
    let out = run.wait_with_output().expect("it ends");
    let err = text(&out.stderr);
    let whose = format!("the native body of fn{}", l.index["second"]);
    assert!(!out.status.success() && err.contains(&whose), "{err}");
    // And the one that has the name now is another.
    assert_eq!(text(&s.prog(&started, &[]).stdout), "0\n1\n2\n");
}

// ----- which code runs -------------------------------------------------

/// A body that runs its function's bytecode up to the return, has the
/// runtime clear the frame's first 32 registers (its own and those of
/// the frames that ran above it), and stops at the return:
/// `run(ctx, 0, 0x7fffffff)`, then `clear(ctx, r)` for `r` in `0..32`.
/// x86-64, System V: `ctx` in rdi, the stop in rax; three pushes leave
/// the stack 16-aligned at each call.
#[rustfmt::skip]
const RUNS_THEN_CLEARS: &[u8] = &[
    0x53,                         //  0: push rbx
    0x41, 0x54,                   //  1: push r12
    0x41, 0x55,                   //  3: push r13
    0x48, 0x89, 0xFB,             //  5: mov rbx, rdi
    0x31, 0xF6,                   //  8: xor esi, esi
    0xBA, 0xFF, 0xFF, 0xFF, 0x7F, // 10: mov edx, 0x7fffffff
    0x48, 0x8B, 0x43, 0x30,       // 15: mov rax, [rbx + 48] (the helpers)
    0xFF, 0x10,                   // 19: call [rax] (run)
    0x49, 0x89, 0xC5,             // 21: mov r13, rax
    0x45, 0x31, 0xE4,             // 24: xor r12d, r12d
    0x48, 0x89, 0xDF,             // 27: mov rdi, rbx
    0x44, 0x89, 0xE6,             // 30: mov esi, r12d
    0x48, 0x8B, 0x43, 0x30,       // 33: mov rax, [rbx + 48]
    0xFF, 0x50, 0x28,             // 37: call [rax + 40] (clear)
    0x41, 0xFF, 0xC4,             // 40: inc r12d
    0x41, 0x83, 0xFC, 0x20,       // 43: cmp r12d, 32
    0x72, 0xEA,                   // 47: jb 27
    0x4C, 0x89, 0xE8,             // 49: mov rax, r13
    0x41, 0x5D,                   // 52: pop r13
    0x41, 0x5C,                   // 54: pop r12
    0x5B,                         // 56: pop rbx
    0xC3,                         // 57: ret
];

/// cig-script#351: a value nested deeper than the stack holds frames
/// for, freed by a helper that native code calls. `work` builds it and
/// returns it; its body runs that far and clears every register that
/// can hold it (`work`'s own, `x` among them, and those of `build`'s
/// old frame above, where the last literal's register still does), so
/// the last `clear` frees it, on the stack native code runs on, and
/// `work` returns null. With native code off the same program returns
/// the list, and drops it when the run ends.
#[test]
fn a_helper_native_code_calls_frees_a_deep_value() {
    if !NATIVE {
        return;
    }
    assert_eq!(native::layout::CONTEXT_HELPERS, 48, "where the body reads");
    assert_eq!(native::layout::HELPERS_RUN, 0, "the first it calls");
    assert_eq!(native::layout::HELPERS_CLEAR, 40, "the second it calls");
    // An unguarded drop aborts at 700,000 levels in a build that
    // optimizes nothing and at 4,300,000 in a release build.
    let levels = if cfg!(debug_assertions) {
        1_000_000
    } else {
        6_000_000
    };
    let rest = format!(
        "\
pull build(n) {{
  roll xs = []
  for i in 0..n {{
    xs = [xs]
  }}
  snuff xs
}}
pull work(n) {{
  roll x = build(n)
  exhale \"made\"
  snuff x
}}
exhale work({levels}) == null
"
    );
    let s = Sandbox::new();
    let work = lower(&format!("{SCRIPT}{rest}")).index["work"];
    let clears = [REFUSES_CALLS, RUNS_THEN_CLEARS].concat();
    let exe = program_with_body(&s, &rest, work, &clears, &[0]);
    let run = |native_on: bool| {
        let mut c = s.command(&exe);
        c.args(["--max-steps", "0"]);
        if !native_on {
            c.env(program::NATIVE_ENV, "0");
        }
        let out = output(&mut c).unwrap();
        assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
        text(&out.stdout)
    };
    assert_eq!(run(true), "made\ntrue\n", "the body cleared it");
    assert_eq!(run(false), "made\nfalse\n", "the bytecode returns it");
}

#[test]
fn native_code_runs_where_the_arguments_are_of_a_row_and_the_bytecode_elsewhere() {
    let said = prints(
        "exhale stub(0, 41, 0, 0, 0, 0)
exhale stub(0, \"text\", 0, 0, 0, 0)
exhale stub(0, 41, 0, 0, 0, null)
exhale stub(0, [41], 0, 0, 0, 0)
",
    );
    // The first call is of a row; no other is.
    let native = if NATIVE { "41" } else { "-1" };
    assert_eq!(said, format!("{native}\n-1\n-1\n-1\n"));
}

#[test]
fn a_function_through_another_name_and_from_a_closure_is_still_native() {
    let said = prints(
        "stick other = stub
exhale other(0, 7, 0, 0, 0, 0)
pull outer() {
  roll x = 40
  pull bump() { x = x + 1 }
  bump()
  snuff stub(0, x, 0, 0, 0, 0)
}
exhale outer()
",
    );
    assert_eq!(said, if NATIVE { "7\n41\n" } else { "-1\n-1\n" });
}

#[test]
fn a_result_is_of_its_entrys_type() {
    let said = prints(
        "exhale stub(0, 7, 0, 0, 0, 0), stub(0, 2.5, 0, 0, 0, 0)
exhale stubf(0, -0.25, 0, 0, 0, 0), stubb(0, true, 0, 0, 0, 0), stubb(0, false, 0, 0, 0, 0)
exhale stubn(0, null, 0, 0, 0, 0)
exhale type_of(stub(0, 7, 0, 0, 0, 0)), type_of(stubf(0, 1.0, 0, 0, 0, 0)), type_of(stubb(0, true, 0, 0, 0, 0)), type_of(stubn(0, null, 0, 0, 0, 0))
",
    );
    let want = if NATIVE {
        "7 2.5\n-0.25 true false\nnull\nint float bool null\n"
    } else {
        "-1 -1\n-1 -1 -1\n-1\nint int int int\n"
    };
    assert_eq!(said, want);
}

/// What the tree-walker does is what a stage `c` program does: the same
/// script on both, output, errors and exit code. `add` is real code.
#[test]
fn add_says_what_the_tree_walker_says_caught_uncaught_and_as_json() {
    let s = Sandbox::new();
    let rest = "exhale add(40, 2), add(-5, 5)
exhale add(9223372036854775806, 1), add(-9223372036854775807, -1)
exhale add(1, 2.5), add(\"a\", \"b\")
try {
  exhale add(9223372036854775807, 1)
} ashtray e {
  exhale e.kind, e.message, e.line
}
pull deep(n) {
  if n <= 0 { snuff add(n, 1) }
  snuff deep(n - 1) + 1
}
exhale deep(50)
exhale add(-9223372036854775807, -2)
exhale \"not reached\"
";
    let exe = program(&s, "sum", rest);
    for args in [&[][..], &["--plain"][..]] {
        same(
            &s.walker("sum.cig", args),
            &s.prog(&exe, args),
            &format!("{args:?}"),
        );
    }
    // As JSON: everything but the run's own record, which names what ran
    // (a script there, a program here).
    let lines = |o: &Output| -> Vec<String> {
        text(&o.stdout)
            .lines()
            .filter(|l| !l.starts_with("{\"run\":"))
            .map(str::to_string)
            .collect()
    };
    let (walker, prog) = (s.walker("sum.cig", &["--json"]), s.prog(&exe, &["--json"]));
    assert_eq!(
        (walker.status.code(), lines(&walker)),
        (prog.status.code(), lines(&prog))
    );
    assert!(lines(&prog).iter().any(|l| l.contains("\"code\":\"E503\"")));
    let out = s.prog(&exe, &[]);
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out.stderr).contains("integer overflow in `+`"));
}

/// A native call where a call can stand: in a `try` with a `finally`,
/// in a burn that its error rolls back, as a callback and in tail
/// position (which reach the function as bytecode), with its arguments
/// and its result in variables a closure shares, and in a loop under a
/// step budget.
#[test]
fn a_native_call_is_a_call_wherever_one_stands() {
    let s = Sandbox::new();
    let rest = "pull guarded(a, b) {
  try {
    snuff add(a, b)
  } ashtray e {
    snuff -1
  } finally {
    exhale \"finally\", a
  }
}
exhale guarded(1, 2), guarded(9223372036854775807, 1)
pull passes(a, b) {
  try {
    snuff add(a, b)
  } finally {
    exhale \"leaving\", a
  }
}
try {
  exhale passes(9223372036854775807, 1)
} ashtray e {
  exhale \"caught outside\", e.message, e.line
}
exhale [1, 2, 3].map(pack(x) => add(x, 10))
pull tail(a) { snuff add(a, 1) }
exhale tail(41)
pull shared() {
  roll total = 0
  pull bump(n) { total = add(total, n) }
  bump(5)
  bump(6)
  snuff total
}
exhale shared()
pull owner() {
  roll t = 1
  pull peek() { snuff t }
  t = add(t, 5)
  snuff add(peek(), t)
}
exhale owner()
roll i = 0
roll sum = 0
while i < 50 {
  sum = add(sum, i)
  i += 1
}
exhale sum
try {
  burn {
    fs.write_text(\"kept.txt\", str(add(40, 2)))
  }
  burn {
    fs.write_text(\"gone.txt\", \"written\")
    exhale add(9223372036854775807, 1)
  }
} ashtray e {
  exhale \"the burn failed\", e.message
}
exhale fs.exists(\"kept.txt\"), fs.exists(\"gone.txt\")
";
    let exe = program(&s, "calls", rest);
    let walker = s.walker("calls.cig", &[]);
    assert_eq!(walker.status.code(), Some(0), "{}", text(&walker.stderr));
    let _ = fs::remove_file(s.path().join("kept.txt"));
    same(&walker, &s.prog(&exe, &[]), "a native call in each place");
    // The step budget stops both on the same statement, wherever it
    // falls: before, inside and after the loop of native calls.
    for budget in (1..=40).chain([60, 100, 150, 190, 200, 230, 260, 400]) {
        let b = budget.to_string();
        for f in ["kept.txt", "gone.txt"] {
            let _ = fs::remove_file(s.path().join(f));
        }
        let walker = s.walker("calls.cig", &["--max-steps", &b]);
        for f in ["kept.txt", "gone.txt"] {
            let _ = fs::remove_file(s.path().join(f));
        }
        let prog = s.prog(&exe, &["--max-steps", &b]);
        same(&walker, &prog, &format!("a budget of {budget}"));
    }
}

#[test]
fn the_call_depth_is_the_tree_walkers_at_a_native_call() {
    let s = Sandbox::new();
    // `down(3998)` is 3,999 calls deep where it calls `add`, the 4,000th:
    // the deepest that fits. One more is E506, at the call of `add`.
    let rest = "pull down(n) {
  if n <= 0 { snuff add(1, 2) }
  snuff down(n - 1) + 1
}
exhale down(3998)
try {
  exhale down(3999)
} ashtray e {
  exhale e.kind, e.message, e.line
}
exhale down(3999)
";
    let exe = program(&s, "deep", rest);
    let (walker, prog) = (s.walker("deep.cig", &[]), s.prog(&exe, &[]));
    same(&walker, &prog, "the depth limit");
    assert!(
        text(&prog.stdout).starts_with("4001\n"),
        "{}",
        text(&prog.stdout)
    );
    assert!(
        text(&prog.stderr).contains("E506"),
        "{}",
        text(&prog.stderr)
    );
}

// ----- every way native code comes back --------------------------------

#[cfg(all(
    target_arch = "x86_64",
    any(target_os = "linux", windows, target_os = "macos")
))]
mod exits {
    use super::*;

    /// The program of `rest` run with `args`: its output and its errors.
    fn run(rest: &str, args: &[&str]) -> (String, String, Option<i32>) {
        let s = Sandbox::new();
        let exe = program(&s, "p", rest);
        let out = s.prog(&exe, args);
        (text(&out.stdout), text(&out.stderr), out.status.code())
    }

    /// What a `try` around `call` catches: its kind, message and line.
    fn caught(call: &str) -> String {
        let (out, err, code) = run(
            &format!("try {{\n  exhale {call}\n}} ashtray e {{\n  exhale e.kind, e.message, e.line\n}}\n"),
            &[],
        );
        assert_eq!(code, Some(0), "{err}");
        out.trim_end().to_string()
    }

    fn line_of(mark: &str) -> u32 {
        at(SCRIPT, mark).2
    }

    #[test]
    fn an_operator_that_cannot_give_a_result_is_the_interpreters_error() {
        // An exit names its site; the operands are the stub's `left` and
        // `right`. Floats go as their bits: 1.0, 0.0 and a NaN.
        let one = 1.0f64.to_bits();
        let nan = f64::NAN.to_bits();
        for (call, message, mark) in [
            (
                "stub(0, 9223372036854775807, 1, 0, 0, 1)".to_string(),
                "integer overflow in `+`",
                "a + b",
            ),
            (
                format!("stub(6, {one}, 0, 0, 0, 1)"),
                "division by zero",
                "mark-divide",
            ),
            (
                format!("stub(7, {nan}, 0, 0, 0, 1)"),
                "cannot order a NaN",
                "mark-order",
            ),
            (
                "stub(8, 5, 0, 0, 0, 1)".to_string(),
                "modulo by zero",
                "mark-modulo",
            ),
        ] {
            assert_eq!(
                caught(&call),
                format!("runtime {message} {}", line_of(mark)),
                "{call}"
            );
        }
    }

    #[test]
    fn a_negation_a_range_and_the_depth_are_the_interpreters_errors() {
        assert_eq!(
            caught("stub(4, -9223372036854775807 - 1, 0, 0, 0, 2)"),
            format!(
                "runtime integer overflow in negation {}",
                line_of("mark-negate")
            )
        );
        assert_eq!(
            caught("stub(5, 0, 10000001, 0, 0, 3)"),
            format!(
                "runtime range is too large (limit 10,000,000) {}",
                line_of("mark-range")
            )
        );
        assert_eq!(
            caught("stub(5, -9223372036854775807, 9223372036854775807, 0, 0, 3)"),
            format!(
                "runtime range is too large (limit 10,000,000) {}",
                line_of("mark-range")
            )
        );
        assert_eq!(
            caught("stub(3, 0, 0, 0, 0, 5)"),
            format!(
                "runtime call depth exceeded 4000; is there unbounded recursion? {}",
                line_of("mark-depth")
            )
        );
    }

    #[test]
    fn an_uncaught_exit_points_at_its_site_with_its_code() {
        let (out, err, code) = run(
            "exhale \"before\"\nexhale stub(8, 5, 0, 0, 0, 1)\nexhale \"after\"\n",
            &[],
        );
        assert_eq!((out.as_str(), code), ("before\n", Some(1)));
        let (_, _, line, col) = at(SCRIPT, "mark-modulo");
        assert!(err.contains("error[E502 runtime]: modulo by zero"), "{err}");
        assert!(err.contains(&format!("--> p.cig:{line}:{col}")), "{err}");
    }

    #[test]
    fn the_steps_native_code_takes_are_the_runs() {
        // The call is the first statement: one step. The stub takes
        // five. Each `exhale` after it is one more.
        let rest = "stick a = stub(0, 1, 0, 0, 5, 0)
exhale \"seventh\"
exhale \"eighth\"
exhale \"ninth\"
";
        for (budget, printed) in [
            (6, ""),
            (7, "seventh\n"),
            (8, "seventh\neighth\n"),
            (9, "seventh\neighth\nninth\n"),
        ] {
            let (out, err, code) = run(rest, &["--max-steps", &budget.to_string()]);
            assert_eq!(out, printed, "a budget of {budget}");
            if budget == 9 {
                assert_eq!(code, Some(0), "{err}");
                continue;
            }
            assert_eq!(code, Some(1));
            let want = format!("error[E515 runtime]: the script needs more than {budget} steps");
            assert!(err.contains(&want), "{err}");
        }
    }

    #[test]
    fn a_budget_spent_in_native_code_stops_at_the_mark_worded_by_the_loops_around_it() {
        let script = "the script needs more than 10 steps";
        let looped = "your loop never ends: 10 steps and still going";
        // With a budget of ten and the call in the first statement, nine
        // steps are left: the stub takes ten, as code does that passes
        // its tenth mark, and leaves at a `Budget` site.
        for (rest, message, mark) in [
            // Nothing is looping.
            ("stick a = stub(1, 0, 0, 0, 10, 4)\n", script, "mark-budget"),
            // A native caller on the way out was in a loop: the flag.
            ("stick a = stub(1, 0, 0, 1, 10, 4)\n", looped, "mark-budget"),
            // The mark is in a loop of its own function.
            ("stick a = stub(2, 0, 0, 0, 10, 4)\n", looped, "mark-loop"),
            // The VM's frame that called is in a loop: the `while`, its
            // turn and the statement are three steps, so seven are left.
            (
                "while true {\n  stick a = stub(1, 0, 0, 0, 8, 4)\n}\n",
                looped,
                "mark-budget",
            ),
        ] {
            let (out, err, code) = run(rest, &["--max-steps", "10"]);
            assert_eq!((out.as_str(), code), ("", Some(1)), "{rest}{err}");
            let (_, _, line, col) = at(SCRIPT, mark);
            assert!(
                err.contains(&format!("error[E515 runtime]: {message}")),
                "{rest}{err}"
            );
            assert!(
                err.contains(&format!("--> p.cig:{line}:{col}")),
                "{rest}{err}"
            );
        }
        // One step fewer and the budget is not spent: the run goes on,
        // with exactly one step left.
        let (out, _, code) = run(
            "stick a = stub(1, 0, 0, 0, 8, 0)\nexhale \"tenth\"\nexhale \"eleventh\"\n",
            &["--max-steps", "10"],
        );
        assert_eq!((out.as_str(), code), ("tenth\n", Some(1)));
    }

    #[test]
    fn code_that_leaves_wrongly_is_an_internal_error_not_a_wrong_answer() {
        for (call, said) in [
            // An operator that does give a result.
            (
                "stub(0, 1, 2, 0, 0, 1)",
                "native code left at site 0 with status 1 where the interpreter raises nothing",
            ),
            // A budget exit that did not overspend the budget by the
            // one step the mark took.
            (
                "stub(1, 0, 0, 0, 0, 4)",
                "native code left at site 1 with status 4 and not with the budget one step overspent",
            ),
            // A status that is not the site's kind, and one that is none.
            (
                "stub(0, 0, 0, 0, 0, 4)",
                "native code left at site 0 with status 4 that is not the site's kind",
            ),
            (
                "stub(0, 0, 0, 0, 0, 77)",
                "native code left at site 0 with status 77 that is not the site's kind",
            ),
            // A site the program does not have.
            (
                "stub(99, 0, 0, 0, 0, 1)",
                "native code left with status 1 at site 99, which the program does not have",
            ),
            // A result, with steps given back, and with more taken than
            // there were.
            ("stub(0, 1, 0, 0, -3, 0)", "steps left of"),
            (
                "stub(0, 1, 0, 0, 9223372036854775807, 0)",
                "steps left of",
            ),
        ] {
            let (out, err, code) = run(&format!("exhale {call}\nexhale \"after\"\n"), &[]);
            assert_eq!(out, "", "{call}");
            assert_ne!(code, Some(0), "{call}");
            assert!(err.contains(said), "{call}: {err}");
        }
    }

    // ----- a section that is not this program's ------------------------

    /// The program of `rest` with the section `change` made of the
    /// tests', run plainly and with `CIG_VALIDATE=1`.
    fn with_section(
        rest: &str,
        change: impl FnOnce(&mut native::Section),
    ) -> ((String, Option<i32>), String) {
        let s = Sandbox::new();
        let source = format!("{SCRIPT}{rest}");
        let l = lower(&source);
        let mut section = section(&source, &l);
        change(&mut section);
        let exe = s.compile(
            "p",
            &source,
            &section.to_bytes().expect("a section"),
            &l.module,
        );
        let plain = s.prog(&exe, &[]);
        let checked = output(s.command(&exe).env(program::VALIDATE_ENV, "1")).unwrap();
        assert_eq!(checked.status.code(), Some(3), "{}", text(&checked.stderr));
        (
            (text(&plain.stdout), plain.status.code()),
            text(&checked.stderr),
        )
    }

    #[test]
    fn a_section_for_another_module_or_machine_is_not_run_and_is_damage_when_checked() {
        let rest = "exhale stub(0, 41, 0, 0, 0, 0)\n";
        let bytecode = ("-1\n".to_string(), Some(0));
        for (what, said) in [
            ("module", "it was compiled from another bytecode module"),
            ("machine", "its code is for another machine"),
            (
                "function",
                "is for function 900, which the module does not have",
            ),
            ("top level", "entry 0 is for the top level"),
            ("arguments", "takes 5 arguments, and function"),
        ] {
            let (plain, checked) = with_section(rest, |s| match what {
                "module" => s.module[0] ^= 1,
                "machine" => {
                    s.arch = Arch::Aarch64;
                    s.code.resize(s.code.len().next_multiple_of(4), 0x90);
                    for e in &mut s.entries {
                        e.offset = 0;
                    }
                }
                "function" => s.entries.last_mut().unwrap().func = 900,
                "top level" => s.entries[0].func = 0,
                _ => {
                    for e in s.entries.iter_mut().filter(|e| e.args.len() == 6) {
                        e.args.pop();
                    }
                }
            });
            // Unchecked, the program runs its bytecode and says nothing.
            assert_eq!(plain, bytecode, "{what}");
            assert!(checked.contains("E1050"), "{what}: {checked}");
            assert!(checked.contains(said), "{what}: {checked}");
        }
    }

    #[test]
    fn a_changed_byte_of_the_section_is_not_run_and_is_damage_when_checked() {
        let s = Sandbox::new();
        let exe = program(&s, "p", "exhale stub(0, 41, 0, 0, 0, 0)\n");
        let good = fs::read(&exe).unwrap();
        let mut f = fs::File::open(&exe).unwrap();
        let l = program::read(&mut f).unwrap().unwrap();
        let e = l.entry(NATIVE_SECTION).unwrap();
        let (start, len) = ((l.start + e.offset) as usize, e.length as usize);
        // A byte of the code, of the tables and of the footer.
        for (n, at) in [0, ADD.len() + 3, len - 100, len - 1]
            .into_iter()
            .enumerate()
        {
            let mut bytes = good.clone();
            bytes[start + at] ^= 0x20;
            let exe = s.place(&format!("changed{n}"), &bytes);
            let plain = s.prog(&exe, &[]);
            assert_eq!(
                (text(&plain.stdout).as_str(), plain.status.code()),
                ("-1\n", Some(0)),
                "byte {at}: {}",
                text(&plain.stderr)
            );
            let checked = output(s.command(&exe).env(program::VALIDATE_ENV, "1")).unwrap();
            let said = text(&checked.stderr);
            assert_eq!(checked.status.code(), Some(3), "byte {at}: {said}");
            assert!(
                said.contains("section `native`'s bytes do not match the sha256"),
                "byte {at}: {said}"
            );
            // A run that is asked says why it ran its bytecode alone: the
            // loader's own reason, and the same answer on standard output.
            let asked = s.prog(&exe, &["--explain-tiers"]);
            let said = text(&asked.stderr);
            assert_eq!(
                (text(&asked.stdout).as_str(), asked.status.code()),
                ("-1\n", Some(0)),
                "byte {at}: {said}"
            );
            let native = said
                .lines()
                .find(|line| line.starts_with("  native code: "));
            let native = native.unwrap_or_else(|| panic!("byte {at}: {said}"));
            // On Linux the code is held to section `pieces`, and the tables too.
            let why = match (cfg!(target_os = "linux"), at < ADD.len() + STUB.len()) {
                (true, true) => "a piece of the code is not as it was made",
                (true, false) => "its tables do not match their hash in section `pieces`",
                (false, _) => "do not match the sha256",
            };
            assert!(
                native.starts_with("  native code: none loaded, and the program ran on its bytecode: section `native` is damaged: ")
                    && native.contains(why)
                    && native.ends_with(". A compiled program takes no samples, and its runs do not warm it."),
                "byte {at}: {native}"
            );
        }
        // And the program as built is not damaged.
        let checked = output(s.command(&exe).env(program::VALIDATE_ENV, "1")).unwrap();
        assert_eq!(
            (text(&checked.stdout).as_str(), checked.status.code()),
            ("41\n", Some(0))
        );
    }

    #[test]
    fn the_tree_walker_runs_the_script_when_asked_and_the_bytecode_alone_when_told() {
        let s = Sandbox::new();
        let exe = program(&s, "p", "exhale stub(0, 41, 0, 0, 0, 0)\n");
        assert_eq!(text(&s.prog(&exe, &[]).stdout), "41\n");
        assert_eq!(text(&s.prog(&exe, &["--interp"]).stdout), "-1\n");
        // `CIG_NATIVE=0`: the VM, without the native code.
        let off = |args: &[&str]| {
            let out = output(s.command(&exe).env(program::NATIVE_ENV, "0").args(args)).unwrap();
            assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
            text(&out.stdout)
        };
        assert_eq!(off(&[]), "-1\n");
        assert!(off(&["--cig-program"])
            .contains("native code    not loaded, CIG_NATIVE=0 says: the bytecode runs"));
        // Any other value leaves it on.
        let on = output(s.command(&exe).env(program::NATIVE_ENV, "1")).unwrap();
        assert_eq!(text(&on.stdout), "41\n");
    }
}
