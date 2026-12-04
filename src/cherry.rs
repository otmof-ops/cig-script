// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! `cig cherry warm`: a script's planned loops compiled to native code
//! once, kept in the tin, and loaded by every later `cig run`.
//!
//! `cig` links no code generator. The compiler is another executable,
//! `cig-cherry`, and what crosses between the two is small: its answer to
//! `--versions`, a bytecode module going in on standard input, and a
//! stage `c` section of bodies coming back on standard output. `cig`
//! keeps the tin to itself: it finds the module, checks what comes back,
//! has the cache sign and install it, and loads the entry once, as a run
//! would, before it says the script is warmed.
//!
//! [`warm`] is all of it and prints nothing. In order:
//!
//! 1. The script is read and checked, and its module kept as `cig
//!    __lower` keeps it, so the next `cig run` starts on the VM. A script
//!    pinned to a cig this one does not satisfy is left alone: that cig
//!    runs it, and would find an entry made here built for another.
//! 2. The compiler is found where `ciginstaller` is looked for.
//! 3. It is asked what it was built for, first. One built for another
//!    cig is refused before anything is compiled.
//! 4. It is handed the module and answers with a section, or with
//!    nothing when the plan gives no loop native code.
//! 5. Nothing: any earlier entry is removed. A section: it is taken only
//!    whole ([`accept`]), installed, and proved ([`prove`]).
//!
//! `warm` never runs the script, and `cig run` never starts the compiler.
//!
//! The compiler is given nothing but the module: it is started with an
//! empty environment, so no path into the tin and no key's name reaches
//! it. It is never left running: past its time limit it is killed and
//! reaped, and so it is when `warm` stops for any other reason.
//!
//! What the compiler writes is another program's output. None of it is
//! printed under `cig`'s name as it came: standard error loses its
//! control and invisible characters ([`shown`]), an answer to
//! `--versions` that holds a control character is refused, and a value a
//! message quotes is cut to a length ([`quoted`]).
//!
//! With more rights than its caller (a setuid or setgid `cig`, file
//! capabilities) `warm` starts no compiler and keeps nothing: a run with
//! raised rights looks for no entry either.

#![forbid(unsafe_code)]

use crate::burn::{modcache, nativecache};
use crate::diagnostics::{Diagnostic, Kind};
use crate::native::Unused;
use cig_native::cache::{self, Versions};
use cig_native::{Arch, Rule, Tables};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::time::Duration;

#[cfg(windows)]
const EXE: &str = "cig-cherry.exe";
#[cfg(not(windows))]
const EXE: &str = "cig-cherry";

/// Whether this cig has a loader for the machine it runs on: without
/// one no run would load an entry, so none is made.
const HERE: bool = crate::native::LOADS;

/// How long the compiler has to say what it was built for.
const VERSIONS_LIMIT: Duration = Duration::from_secs(10);

/// How long the compiler has to compile one module.
const BODIES_LIMIT: Duration = Duration::from_secs(60);

/// The most that is kept of the answer to `--versions`.
const MOST_VERSIONS: u64 = 64 * 1024;

/// The most that is kept of what the compiler writes on standard error.
const MOST_REPORT: u64 = 1024 * 1024;

/// How long the compiler's output may take to end once the compiler has:
/// it has ended by then unless something the compiler started still
/// holds a pipe, and `warm` does not wait on that.
const STREAMS_END: Duration = Duration::from_secs(2);

/// How long `warm` waits for a lowering of the same script that another
/// process has claimed.
const CLAIM_WAIT: Duration = Duration::from_secs(3);

/// A test's way to shorten the two time limits, in milliseconds. It can
/// only shorten them.
const LIMIT_HOOK: &str = "CIG_INTERNAL_CHERRY_LIMIT_MS";

/// Scripts larger than this are not scripts, as `cig run` has it.
const MAX_SCRIPT_BYTES: u64 = 64 * 1024 * 1024;

/// What `cig cherry warm` came to when it did not fail.
#[derive(Debug)]
pub enum Warmed {
    /// An entry is installed and has been loaded once as a run would
    /// load it.
    Installed {
        /// The bodies the proof loaded.
        bodies: usize,
        /// The functions that have a body.
        functions: usize,
        /// The length of the native code.
        bytes: u64,
        /// What the compiler reported: a line a function, then a total.
        report: String,
    },
    /// Nothing was installed, and any earlier entry is gone: why.
    Nothing {
        /// The rest of the line `nothing to warm in <script>:`.
        why: String,
        /// What the compiler reported, when it was asked.
        report: String,
    },
}

/// Why `cig cherry warm` stopped with nothing installed. Each is printed,
/// and exits, in a way of its own: `cig` does that, not this module.
#[derive(Debug)]
pub enum Stopped {
    /// The script cannot be read, or its pin cannot: what `cig run` says
    /// of it, and a usage error's exit status.
    Usage(Diagnostic),
    /// The script does not parse or does not check: its errors, and its
    /// text for the lines they quote. `parsed` is whether it parsed.
    Unchecked {
        /// The script's text.
        source: String,
        /// The parser's error, or the check's errors.
        errors: Vec<Diagnostic>,
        /// Whether the script parsed, so the errors are the check's.
        parsed: bool,
    },
    /// There is no compiler to start: the lines that say so, and where
    /// it was looked for. Exit status 127.
    Missing(String),
    /// One of the three codes of the `cherry` family, and what the
    /// compiler wrote on standard error, when it wrote any.
    Failed(Diagnostic, String),
    /// The tin or the disk: one plain line, and no code of this family.
    Tin(String),
}

/// An installed entry's proof that did not hold.
#[derive(Debug)]
pub(crate) struct Unproved {
    /// What it stopped on.
    pub(crate) why: Why,
    /// The entry is still there: removing it failed, and how.
    pub(crate) left: Option<String>,
}

/// What an installed entry's proof stopped on.
#[derive(Debug)]
pub(crate) enum Why {
    /// The module or the entry was not there to load, or did not read
    /// back: what was wrong.
    Gone(String),
    /// The entry read back and the load did not take it: the loader's
    /// reason.
    Unused(crate::native::Unused),
}

/// What a start of the compiler did not come to.
#[derive(Debug)]
pub(crate) enum Unanswered {
    /// It could not be started.
    NotStarted(std::io::Error),
    /// It was started and did not give an answer to use: what it did,
    /// and what it wrote on standard error.
    Failed {
        /// What it did, as the rest of a sentence about it.
        what: String,
        /// Its standard error.
        said: String,
    },
}

/// The machine's name on the compiler's command line.
fn machine(arch: Arch) -> &'static str {
    match arch {
        Arch::X86_64 => "x86-64",
        Arch::Aarch64 => "aarch64",
    }
}

/// Where the compiler is: `cig-cherry` where `ciginstaller` is looked
/// for, on `PATH`, then in `$CIGSCRIPT_HOME/bin`, then in
/// `~/.cigscript/bin`. No variable names it.
///
/// An empty entry of `PATH` (one that starts or ends with its separator,
/// or holds two in a row) names no folder: it is skipped, and never read
/// as the folder `cig` is run in, as a shell would read it.
pub(crate) fn compiler() -> Option<PathBuf> {
    crate::installer::search_dirs()
        .into_iter()
        .filter(|d| !d.as_os_str().is_empty())
        .map(|d| d.join(EXE))
        .find(|c| crate::installer::is_program(c))
}

/// The two lines for a compiler that is not there, or (`found`) is there
/// and cannot be started.
fn missing(found: Option<(&Path, &std::io::Error)>) -> String {
    let first = match found {
        None => "cig cherry warm needs cig-cherry, which is not installed".to_string(),
        Some((exe, e)) => format!(
            "cig cherry warm needs cig-cherry, and {} cannot be started: {e}",
            exe.display()
        ),
    };
    // `search_dirs` gives the folders of `PATH` first: what follows them
    // is the two folders of cig's own.
    let on_path = std::env::var_os("PATH").map_or(0, |p| std::env::split_paths(&p).count());
    let own: Vec<String> = crate::installer::search_dirs()
        .iter()
        .skip(on_path)
        .map(|d| d.display().to_string())
        .collect();
    let second = match own.is_empty() {
        true => "looked for it on PATH".to_string(),
        false => format!("looked for it on PATH, then in {}", own.join(", then in ")),
    };
    format!("{first}\n{second}")
}

/// How long the compiler is given: `most`, or less where a test says so.
fn limit(most: Duration) -> Duration {
    shortened(most, std::env::var(LIMIT_HOOK).ok().as_deref())
}

/// `most`, or the hook's milliseconds where they are fewer. A hook that
/// is no number, or that names more, changes nothing: a limit is never
/// made longer.
fn shortened(most: Duration, hook: Option<&str>) -> Duration {
    hook.and_then(|v| v.parse::<u64>().ok())
        .map(Duration::from_millis)
        .map_or(most, |s| s.min(most))
}

/// A time limit as a message says it.
fn said_of(limit: Duration) -> String {
    match (limit.as_secs(), limit.subsec_millis()) {
        (1, 0) => "1 second".to_string(),
        (secs, 0) => format!("{secs} seconds"),
        _ => format!("{} milliseconds", limit.as_millis()),
    }
}

/// A started compiler. It is never left running: when this is dropped,
/// however `warm` got there, the child is killed if it still runs, and
/// reaped.
struct Started(Child);

impl Drop for Started {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// What one start of the compiler came to.
struct Answer {
    /// How it ended. `None` when it ran past its limit and was killed.
    status: Option<ExitStatus>,
    /// Its standard output, up to the most that was asked for.
    out: Vec<u8>,
    /// It wrote more than that.
    over: bool,
    /// Its standard error, up to [`MOST_REPORT`], as text a terminal
    /// can be shown ([`shown`]).
    err: String,
    /// It ended and its output did not: something still holds a pipe.
    open: bool,
    /// Its standard output could not be read to its end: what was read
    /// is not its answer.
    broken: bool,
}

/// A pipe's bytes, up to `most`; whether more came; and whether the read
/// failed before the pipe ended. The limit holds while it is read:
/// nothing past `most + 1` bytes is ever taken in. With `drain`, what
/// comes after is read and dropped until the pipe ends, so its writer
/// never waits on a full pipe. Without, the pipe is closed at once, which
/// ends a writer that goes on.
fn read_most(pipe: Option<impl Read>, most: u64, drain: bool) -> (Vec<u8>, bool, bool) {
    let Some(mut pipe) = pipe else {
        return (Vec::new(), false, false);
    };
    let mut buf = Vec::new();
    let read = (&mut pipe)
        .take(most.saturating_add(1))
        .read_to_end(&mut buf);
    let over = buf.len() as u64 > most;
    if over {
        buf.truncate(most as usize);
    }
    if drain && (over || read.is_err()) {
        let _ = std::io::copy(&mut pipe, &mut std::io::sink());
    }
    (buf, over, read.is_err())
}

/// A character `cig` does not pass on from another program: a control
/// character, and the invisible ones that change how a line reads (the
/// zero-width and direction marks, the embeddings, overrides and
/// isolates, the invisible operators, the byte-order mark).
fn unseen(c: char) -> bool {
    c.is_control()
        || matches!(
            c as u32,
            0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x2064 | 0x2066..=0x2069 | 0xFEFF
        )
}

/// What the compiler wrote on standard error, as text that can be put in
/// a message and on a terminal: its lines and tabs, and no other
/// character that is not seen ([`unseen`]). It is another program's
/// output, and `cig` prints it under its own name.
fn shown(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .chars()
        .filter(|c| matches!(c, '\n' | '\t') || !unseen(*c))
        .collect()
}

/// A value another program gave, as a message quotes it: on one line,
/// with nothing unseen in it, and 200 characters at the most.
fn quoted(value: &str) -> String {
    let seen: String = value.chars().filter(|c| !unseen(*c)).collect();
    crate::crash::truncate(&seen, 200)
}

/// `Command::spawn`, tried again for a moment while the program's file is
/// still held open by whoever just wrote it ("text file busy"), as the
/// seam to `ciginstaller` does.
fn spawn_retry(cmd: &mut Command) -> std::io::Result<Child> {
    let mut tries = 0;
    loop {
        match cmd.spawn() {
            Err(e) if cfg!(unix) && e.raw_os_error() == Some(26) && tries < 50 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(10));
            }
            r => return r,
        }
    }
}

/// Start the compiler with `args`, write `input` to its standard input,
/// and take its standard output (at most `most` bytes) and standard
/// error, each stream on a thread of its own so that neither side waits
/// on a full pipe. Past `limit` the compiler is killed and reaped.
///
/// The compiler gets an empty environment: it reads none, and the one
/// `cig` runs under names the tin and where its keys are.
fn talk(
    compiler: &Path,
    args: &[&str],
    input: &[u8],
    limit: Duration,
    most: u64,
) -> std::io::Result<Answer> {
    use wait_timeout::ChildExt;
    let mut cmd = Command::new(compiler);
    cmd.args(args)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = Started(spawn_retry(&mut cmd)?);
    let (stdin, stdout, stderr) = (
        child.0.stdin.take(),
        child.0.stdout.take(),
        child.0.stderr.take(),
    );
    let thread = |name: &str| std::thread::Builder::new().name(name.to_string());
    // The module goes in on a thread of its own: a compiler that writes
    // before it has read everything would otherwise stop both sides. The
    // pipe closes when the thread ends, which is the compiler's end of
    // input. A compiler that ends early breaks the pipe, and that is its
    // own exit status's to say.
    let input = input.to_vec();
    thread("cherry-in").spawn(move || {
        if let Some(mut pipe) = stdin {
            let _ = pipe.write_all(&input);
        }
    })?;
    let (out_to, out_from) = mpsc::channel();
    thread("cherry-out").spawn(move || {
        let _ = out_to.send(read_most(stdout, most, false));
    })?;
    let (err_to, err_from) = mpsc::channel();
    thread("cherry-err").spawn(move || {
        let _ = err_to.send(read_most(stderr, MOST_REPORT, true));
    })?;
    // Dropping `child` on any way out of here kills and reaps it.
    let status = child.0.wait_timeout(limit)?;
    if status.is_none() {
        let _ = child.0.kill();
        let _ = child.0.wait();
    }
    // The compiler is gone, so its pipes have ended, unless something it
    // started holds one: the readers are waited for only so long.
    let out = out_from.recv_timeout(STREAMS_END);
    let err = err_from.recv_timeout(STREAMS_END);
    let open = out.is_err() || err.is_err();
    let (out, over, broken) = out.unwrap_or_default();
    let (err, _, _) = err.unwrap_or_default();
    Ok(Answer {
        status,
        out,
        over,
        err: shown(&err),
        open,
        broken,
    })
}

/// How a compiler that did not exit with 0 ended, as the rest of a
/// sentence about it.
fn ended(status: ExitStatus) -> String {
    match status.code() {
        Some(2) => "it did not take its command line (exit status 2)".to_string(),
        Some(3) => "it did not accept the module (exit status 3)".to_string(),
        Some(4) => "its generator failed on the module (exit status 4)".to_string(),
        Some(code) => format!("it ended with exit status {code}"),
        None => {
            #[cfg(unix)]
            {
                use std::os::unix::process::ExitStatusExt;
                match status.signal() {
                    Some(signal) => format!("it was ended by signal {signal}"),
                    None => "it ended with no exit status".to_string(),
                }
            }
            #[cfg(not(unix))]
            {
                "it ended with no exit status".to_string()
            }
        }
    }
}

/// The last line the compiler wrote on standard error, cut to a length a
/// message can carry: on a failure that is what failed.
fn last_line(said: &str) -> Option<String> {
    let line = said.lines().rev().map(str::trim).find(|l| !l.is_empty())?;
    Some(crate::crash::truncate(line, 200))
}

/// What a start that was waited for came to, when it is not an answer to
/// use: a compiler that wrote more than was asked for (said first: the
/// pipe was closed on it, and how it ended after that is its own
/// affair), ran past `limit`, ended with another status than 0, or whose
/// output could not be read to its end or did not end.
fn unusable(answer: &Answer, limit: Duration, most: &str) -> Option<String> {
    let what = match answer.status {
        _ if answer.over => format!("it answered with more than {most}"),
        None => format!("it did not answer in {} and was stopped", said_of(limit)),
        Some(status) if !status.success() => match last_line(&answer.err) {
            Some(line) => format!("{}: {line}", ended(status)),
            None => ended(status),
        },
        Some(_) if answer.broken => "its output could not be read to its end".to_string(),
        Some(_) if answer.open => "it ended and its output did not".to_string(),
        Some(_) => return None,
    };
    Some(what)
}

/// The lines of `cig-cherry --versions` as [`Versions`], and the machines
/// it compiles for. `Err` says which line `warm` needs and did not get,
/// or could not read. A name it does not know is ignored, and no line's
/// place is assumed.
///
/// An answer that holds a control character other than a line's end and
/// a tab is no compiler's: it is refused whole, before any of it is
/// read, so nothing of it can reach a terminal through a message. What a
/// message does quote of an answer is cut ([`quoted`]).
pub(crate) fn versions_from(text: &str) -> Result<(Versions, Vec<String>), String> {
    let plain = |c: char| !c.is_control() || matches!(c, '\n' | '\r' | '\t');
    if !text.chars().all(plain) {
        return Err(
            "its answer to `--versions` holds a control character, which no line of it has"
                .to_string(),
        );
    }
    const NEEDED: [&str; 8] = [
        "cigscript",
        "lowering",
        "level",
        "bytecode",
        "section",
        "interface",
        "generator",
        "arch",
    ];
    let mut said: [Option<&str>; 8] = [None; 8];
    for line in text.lines() {
        let line = line.trim();
        let (name, value) = line
            .split_once(char::is_whitespace)
            .map_or((line, ""), |(name, value)| (name, value.trim()));
        let Some(at) = NEEDED.iter().position(|n| *n == name) else {
            continue;
        };
        let slot = said.get_mut(at).ok_or("it says more than it can")?;
        if slot.replace(value).is_some() {
            return Err(format!("it says its `{name}` twice"));
        }
    }
    let value = |name: &str| -> Result<&str, String> {
        NEEDED
            .iter()
            .position(|n| *n == name)
            .and_then(|at| said.get(at).copied().flatten())
            .filter(|v| !v.is_empty())
            .ok_or_else(|| format!("it does not say its `{name}`"))
    };
    let number = |name: &str| -> Result<u32, String> {
        let v = value(name)?;
        v.parse::<u32>()
            .map_err(|_| format!("its `{name}` is `{}`, which is not a number", quoted(v)))
    };
    // What an entry's header holds of the two: text of at least one byte,
    // no control character, no longer than its field. Neither is cut.
    let text = |name: &str, most: usize| -> Result<String, String> {
        let v = value(name)?;
        match v.len() <= most && !v.chars().any(char::is_control) {
            true => Ok(v.to_string()),
            false => Err(format!(
                "its `{name}` is not text of at most {most} bytes, which is what an entry holds"
            )),
        }
    };
    let versions = Versions {
        built_for: text("cigscript", cache::BUILT_FOR_LEN)?,
        lower_version: number("lowering")?,
        lower_level: number("level")?,
        bytecode: number("bytecode")?,
        section: number("section")?,
        interface: number("interface")?,
        generator: text("generator", cache::GENERATOR_LEN)?,
    };
    let machines = value("arch")?
        .split_whitespace()
        .map(str::to_string)
        .collect();
    Ok((versions, machines))
}

/// `cig-cherry --versions`, at most 10 seconds.
pub(crate) fn versions(compiler: &Path) -> Result<(Versions, Vec<String>), Unanswered> {
    let limit = limit(VERSIONS_LIMIT);
    let answer = talk(compiler, &["--versions"], &[], limit, MOST_VERSIONS)
        .map_err(Unanswered::NotStarted)?;
    let failed = |what: String| Unanswered::Failed {
        what,
        said: answer.err.clone(),
    };
    if let Some(what) = unusable(&answer, limit, "64 KiB") {
        return Err(failed(format!("asked with `--versions`, {what}")));
    }
    let text = std::str::from_utf8(&answer.out)
        .map_err(|_| failed("its answer to `--versions` is not text".to_string()))?;
    versions_from(text).map_err(failed)
}

/// One of `versions`' fields by the name the compiler's answer gives it.
fn field(of: &Versions, name: &str) -> String {
    match name {
        "cigscript" => of.built_for.clone(),
        "lowering" => of.lower_version.to_string(),
        "level" => of.lower_level.to_string(),
        "bytecode" => of.bytecode.to_string(),
        "section" => of.section.to_string(),
        _ => of.interface.to_string(),
    }
}

/// Why a compiler that says `theirs` of itself, and compiles for
/// `machines`, is not this cig's: the first of `cigscript`, `lowering`,
/// `level`, `bytecode`, `section` and `interface` that is not this cig's
/// own, with both values; then a compiler that does not compile for this
/// machine. `None` for a compiler this cig can use.
fn another_cigs(theirs: &Versions, machines: &[String]) -> Option<String> {
    let ours = nativecache::this_cig();
    if let Some(name) = ours.differs(theirs) {
        return Some(format!(
            "its `{name}` is {} and this cig's is {}",
            quoted(&field(theirs, name)),
            field(&ours, name)
        ));
    }
    let host = Arch::host().map(machine);
    match host {
        Some(host) if machines.iter().any(|m| m == host) => None,
        _ => Some(format!(
            "its `arch` is {} and this machine is {}",
            quoted(&machines.join(" ")),
            host.unwrap_or(std::env::consts::ARCH)
        )),
    }
}

/// `cig-cherry bodies`: write the module, read the section (at most
/// `MAX_SECTION` bytes) and the report from standard error, wait at most
/// 60 seconds, then kill it. The section is empty when the plan compiled
/// nothing. The report is always asked for.
pub(crate) fn ask(compiler: &Path, module: &[u8]) -> Result<(Vec<u8>, String), Unanswered> {
    let Some(host) = Arch::host() else {
        return Err(Unanswered::Failed {
            what: "it has no machine to compile for here".to_string(),
            said: String::new(),
        });
    };
    let limit = limit(BODIES_LIMIT);
    let args = ["bodies", "--arch", machine(host), "--report"];
    let answer =
        talk(compiler, &args, module, limit, cache::MAX_SECTION).map_err(Unanswered::NotStarted)?;
    match unusable(&answer, limit, "64 MiB, which no entry holds") {
        Some(what) => Err(Unanswered::Failed {
            what,
            said: answer.err,
        }),
        None => Ok((answer.out, answer.err)),
    }
}

/// A section is taken only when `Tables::parse` reads it (which holds
/// its `VERSION` and `INTERFACE` to this cig's), its machine is this one,
/// its footer names the hash of the module that was sent, it has no entry
/// and no site, its rule is `Loops`, it has a body and no more bodies
/// than an entry holds, every body is for a function of the module, and `cache::extents` holds (the bodies in
/// function order, their offsets strictly ascending from the code's
/// start). `Ok(None)` for an empty answer; `Err` is the sentence that
/// says what was wrong with it.
pub(crate) fn accept(section: &[u8], module: &[u8]) -> Result<Option<Tables>, String> {
    if section.is_empty() {
        return Ok(None);
    }
    if section.len() as u64 > cache::MAX_SECTION {
        return Err("its section is longer than an entry holds".to_string());
    }
    let reader = cig_bytecode::Reader::open(module.to_vec())
        .map_err(|e| format!("the module it was handed does not read: {e}"))?;
    let tables =
        Tables::parse(section).map_err(|e| format!("what it answered is no section: {e}"))?;
    if Arch::host() != Some(tables.arch) {
        return Err("its code is for another machine".to_string());
    }
    if tables.module != reader.hash() {
        return Err("its section was compiled from another module".to_string());
    }
    if !tables.entries.is_empty() {
        return Err(format!(
            "its section holds {} typed entries, and an entry of the tin holds bodies alone",
            tables.entries.len()
        ));
    }
    if !tables.sites.is_empty() {
        return Err(format!(
            "its section holds {} sites, and an entry of the tin holds none",
            tables.sites.len()
        ));
    }
    if tables.rule != Rule::Loops {
        return Err(format!(
            "its bodies are under the rule {:?}, and the tin holds the plan's (Loops)",
            tables.rule
        ));
    }
    if tables.bodies.is_empty() {
        return Err(
            "its section holds no body: a compiler with nothing to give answers nothing"
                .to_string(),
        );
    }
    if tables.bodies.len() > cache::MAX_ROWS as usize {
        return Err(format!(
            "its section holds {} bodies, and an entry of the tin holds {} at the most",
            tables.bodies.len(),
            cache::MAX_ROWS
        ));
    }
    let functions = reader.len();
    if let Some((at, body)) = tables
        .bodies
        .iter()
        .enumerate()
        .find(|(_, b)| b.func as usize >= functions)
    {
        return Err(format!(
            "body {at} is for function {}, and the module has {functions}",
            body.func
        ));
    }
    cache::extents(&tables).map_err(|e| format!("its section is not one an entry holds: {e}"))?;
    Ok(Some(tables))
}

/// What a run does with the entry of `module` (the kept module's bytes),
/// short of calling into it, and for every body where a run loads only
/// the bodies it enters: the module opened as `cig run` opens it, `find`,
/// `Found::head`, every body read back against the MAC of its row, then
/// the load, twice over: the loader's own answer ([`loads`]), which
/// loads every body and is the one place a refusal by the system shows,
/// and then the run's door (`offer_native`, `load_native`) on a second
/// `find` and head, which loads every body again and holds each to its
/// function's instructions. On any failure the entry is removed, and
/// where that fails too the error says so. The bodies that were loaded.
pub(crate) fn prove(module: &[u8]) -> Result<usize, Unproved> {
    prove_with(module, loads)
}

/// [`prove`], with the loader's own answer asked of `direct`.
fn prove_with(
    module: &[u8],
    direct: impl Fn(nativecache::Head, &[u8; 32], &cig_bytecode::Reader) -> Result<(), Unused>,
) -> Result<usize, Unproved> {
    let Some(hash) = cig_bytecode::module_hash(module) else {
        return Err(Unproved {
            why: Why::Gone("the kept module has no header".to_string()),
            left: None,
        });
    };
    load_as_a_run(module, &hash, direct).map_err(|why| Unproved {
        why,
        left: nativecache::remove(&hash).err().map(|e| e.to_string()),
    })
}

/// The loader's own answer for an entry's head, of the module `reader`
/// holds: its tables held to the module, and then every body read,
/// checked, sealed, mapped and made callable by the function a run's
/// load calls ([`crate::native::Lazy::load`]), and let go. The first
/// body that does not load is the answer, with nothing of the VM between
/// the loader and the caller. `Program::load_native` gives the same
/// answer for an entry's bodies; this is asked first because it is the
/// loader's alone, and it is where a test puts a refusal in.
fn loads(
    head: nativecache::Head,
    hash: &[u8; 32],
    reader: &cig_bytecode::Reader,
) -> Result<(), Unused> {
    let arity = |i: u32| reader.head(i).ok().map(|h| h.arity as usize);
    match crate::native::Source::cached(head).load(hash, arity)? {
        crate::native::Loaded::Entry(lazy) => {
            (0..lazy.tables().bodies.len()).try_for_each(|body| lazy.load(body).map(|_| ()))
        }
        // An entry's head loads to an entry.
        crate::native::Loaded::Section(..) => Ok(()),
    }
}

fn load_as_a_run(
    module: &[u8],
    hash: &[u8; 32],
    direct: impl Fn(nativecache::Head, &[u8; 32], &cig_bytecode::Reader) -> Result<(), Unused>,
) -> Result<usize, Why> {
    let gone = |what: String| Why::Gone(what);
    let program = crate::vm::open(module.to_vec())
        .map_err(|d| gone(format!("the kept module does not open: {}", d.message)))?;
    let found = || {
        nativecache::find(hash)
            .ok_or_else(|| gone("the entry is not found by the module it was installed for".into()))
    };
    // Every byte under its MAC, or nothing: the proof a load asks for.
    // The head covers the header, the rows and the tables; each body is
    // under the MAC of its row. A body that does not read back is the
    // tin's or the disk's, and is told here, before the loader is asked:
    // what the loader then refuses is the loader's to say.
    let unread = || gone("the entry does not read back with its MACs".into());
    let head = found()?.head().ok_or_else(unread)?;
    let bodies = head.bodies();
    if (0..bodies).any(|body| head.body(body).is_none()) {
        return Err(unread());
    }
    // The loader's own answer first: the one thing `warm` has to tell
    // apart is a refusal by the system, and only this shows it.
    let reader = cig_bytecode::Reader::open(module.to_vec())
        .map_err(|e| gone(format!("the kept module does not read: {e}")))?;
    direct(head, hash, &reader).map_err(Why::Unused)?;
    // Then the run's own door, on a head of its own (the loader took the
    // first): every body's function loads, every resume point starts an
    // instruction of it, and every body's code loads again, against its
    // function.
    let head = found()?.head().ok_or_else(unread)?;
    program.offer_native(crate::native::Source::cached(head));
    program.load_native().map_err(Why::Unused)?;
    Ok(bodies)
}

/// A diagnostic of the `cherry` family, about `subject`: the script, or
/// the compiler's executable. The family renders as `runtime`: what it
/// names stops a command that was running, with its exit status 1.
fn coded(code: &'static str, message: String, hint: String, subject: &Path) -> Diagnostic {
    Diagnostic::new(Kind::Runtime, message)
        .code(code)
        .with_subject(subject.display().to_string())
        .with_hint(hint)
}

/// What a proof that failed comes to, for an entry made from what
/// `compiler` answered:
///
/// - the system refusing the memory file or its mapping is `E2381`;
/// - a section that was accepted and that the load finds damaged (a
///   resume point that starts no instruction of its function, which only
///   the load can tell) is the compiler's answer being one this cig does
///   not run: `E2382`, with what the load said;
/// - anything else is the tin's or the disk's: one plain line, and no
///   code of this family.
///
/// The entry is gone by now. Where removing it failed, each of the three
/// says that, and how, in place of saying it is gone.
pub(crate) fn unproved(why: &Unproved, compiler: &Path, script: &Path) -> Stopped {
    let name = script.display();
    let kept = |gone: String| match &why.left {
        None => gone,
        Some(e) => format!("its entry could not be removed ({e}), and no run uses it"),
    };
    match &why.why {
        Why::Unused(Unused::Refused(reason)) => Stopped::Failed(
            coded(
                "E2381",
                format!("the system does not let cig run the native code of {name}: {reason}"),
                format!(
                    "{}; {name} runs on the VM as before",
                    kept("nothing is kept for it".to_string())
                ),
                script,
            ),
            String::new(),
        ),
        Why::Unused(Unused::Damaged(what)) => failed_with(
            compiler,
            &format!("its section does not load in this cig: {what}"),
            kept("nothing of its answer is kept".to_string()),
            String::new(),
            script,
        ),
        Why::Unused(other) => Stopped::Tin(plain_line(why, "load", &other.to_string(), script)),
        Why::Gone(what) => Stopped::Tin(plain_line(why, "read back", what, script)),
    }
}

/// The plain line for a proof the tin or the disk stopped.
fn plain_line(why: &Unproved, did_not: &str, what: &str, script: &Path) -> String {
    let name = script.display();
    match &why.left {
        None => format!(
            "the native code of {name} was installed and did not {did_not}, so it was removed: {what}"
        ),
        Some(e) => format!(
            "the native code of {name} was installed and did not {did_not}: {what}; its entry could not be removed either: {e}"
        ),
    }
}

/// `E2382`: the compiler failed on this module. The message names the
/// executable that was started, which may not be the first on `PATH`.
fn compiler_failed(compiler: &Path, what: &str, said: String, script: &Path) -> Stopped {
    failed_with(
        compiler,
        what,
        "nothing of its answer is kept".to_string(),
        said,
        script,
    )
}

/// [`compiler_failed`], with what became of its answer said by `kept`.
fn failed_with(compiler: &Path, what: &str, kept: String, said: String, script: &Path) -> Stopped {
    let name = script.display();
    Stopped::Failed(
        coded(
            "E2382",
            format!("{} failed on {name}: {what}", compiler.display()),
            format!(
                "{kept}, and {name} runs as it did before; cig explain E2382 says how to report it"
            ),
            script,
        ),
        said,
    )
}

/// `E2384`: the compiler was built for another cig (`says` is true: its
/// own answer shows it), or does not say which it was built for.
fn built_for_another(
    compiler: &Path,
    says: bool,
    what: &str,
    said: String,
    script: &Path,
) -> Stopped {
    let lead = match says {
        true => "was built for another cig",
        false => "does not say which cig it was built for",
    };
    Stopped::Failed(
        coded(
            "E2384",
            format!("{} {lead}: {what}", compiler.display()),
            format!(
                "put the cig-cherry built for cig {} in its place; nothing was compiled, and {} runs on the VM as before",
                crate::VERSION,
                script.display()
            ),
            compiler,
        ),
        said,
    )
}

/// The script's text, as `cig run` reads it: all of it, valid UTF-8, and
/// no more than a script is.
fn read_capped(file: &Path) -> std::io::Result<String> {
    let mut buf = Vec::new();
    std::fs::File::open(file)?
        .take(MAX_SCRIPT_BYTES + 1)
        .read_to_end(&mut buf)?;
    if buf.len() as u64 > MAX_SCRIPT_BYTES {
        return Err(std::io::Error::other(
            "larger than 64 MiB, which no script is",
        ));
    }
    String::from_utf8(buf).map_err(|_| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "stream did not contain valid UTF-8",
        )
    })
}

/// What `cig run` says of a script it cannot read.
fn unread(file: &Path, e: &std::io::Error) -> Stopped {
    let hint = match e.kind() {
        std::io::ErrorKind::NotFound => {
            "check the path; scripts resolve against the current directory"
        }
        std::io::ErrorKind::PermissionDenied => "chmod +r the file, or run as its owner",
        _ => "the operating system's reason is in the message",
    };
    Stopped::Usage(
        crate::diagnostics::usage(format!("cannot read {}: {e}", file.display()))
            .code("E801")
            .with_subject(file.display().to_string())
            .with_hint(hint),
    )
}

/// The script's module from the tin, or why the lowering keeps none.
enum Kept {
    Module(Vec<u8>),
    Declined(String),
}

/// Keep the script's module as `cig __lower` does (the same claim, keep
/// and clearing of the first-sighting mark, in this process), and read it
/// back by the key `cig run` looks it up by.
fn keep(script: &Path, source: &str) -> Result<Kept, Stopped> {
    use sha2::{Digest, Sha256};
    let key = modcache::key_for(&hex::encode(Sha256::digest(source.as_bytes())));
    let lookup = || match modcache::lookup(&key) {
        Some(modcache::Hit::Module { module, .. }) => Some(Kept::Module(module)),
        Some(modcache::Hit::Refused { reason }) => Some(Kept::Declined(reason)),
        None => None,
    };
    crate::cli::keep_module(script);
    if let Some(kept) = lookup() {
        return Ok(kept);
    }
    // Nothing is kept. A lowering another process claimed a moment ago
    // (a run's second sighting starts one) keeps its module shortly: it
    // is waited for, so long and no longer. Then the claim is tried once
    // more, for a holder that ended with nothing kept.
    let step = Duration::from_millis(25);
    let mut waited = Duration::ZERO;
    while waited < CLAIM_WAIT {
        std::thread::sleep(step);
        waited += step;
        if let Some(kept) = lookup() {
            return Ok(kept);
        }
    }
    crate::cli::keep_module(script);
    if let Some(kept) = lookup() {
        return Ok(kept);
    }
    let name = script.display();
    Err(Stopped::Tin(match modcache::problem() {
        Some(problem) => format!("no module of {name} is kept in the tin: {problem}"),
        None => format!(
            "no module of {name} could be kept in the tin: another lowering of it holds its claim, the script changed while it was read, or the tin cannot be written; nothing was warmed"
        ),
    }))
}

/// `cig cherry warm`: all of it, with nothing printed.
pub fn warm(script: &Path) -> Result<Warmed, Stopped> {
    warm_as(script, crate::program::privileged())
}

/// [`warm`], for a process that was (`raised`) or was not started with
/// more rights than its caller. With raised rights nothing is done at
/// all: the script is not read, no module is kept, no compiler is looked
/// for or started, and no key is made.
pub(crate) fn warm_as(script: &Path, raised: bool) -> Result<Warmed, Stopped> {
    let nothing = |why: String| {
        Ok(Warmed::Nothing {
            why,
            report: String::new(),
        })
    };
    // Before anything is read: a compiler found on the caller's `PATH`
    // would run with the rights this process was given, and what it
    // answered would be signed with them.
    if raised {
        return nothing(
            "cig is running with more rights than its caller, and with those it starts no compiler and keeps no native code"
                .to_string(),
        );
    }
    if !HERE {
        return nothing(
            "cherry is not on this system (this cig loads native code on Linux, on x86-64 and aarch64)"
                .to_string(),
        );
    }
    // A device, a pipe or a process substitution is read once: no module
    // is kept for one, so a run of it never looks for an entry.
    match std::fs::metadata(script) {
        Ok(meta) if !meta.file_type().is_file() => {
            return nothing("it is not a regular file, and no module is kept for one".to_string())
        }
        Ok(_) => {}
        Err(e) => return Err(unread(script, &e)),
    }
    let source = read_capped(script).map_err(|e| unread(script, &e))?;
    // A pinned script is run by the cig it asks for, which would find an
    // entry made here built for another cig and take a miss on every run.
    let pin = crate::pin::pin_for(script, &source).map_err(|e| {
        Stopped::Usage(
            crate::diagnostics::usage(format!(
                "{}: the pin cannot be read: {e}",
                script.display()
            ))
            .code("E807")
            .with_hint("write `# cig 1.1` (any 1.1.x), `# cig 1.1.2` (exactly) or `# cig >=1.1.2` under the shebang"),
        )
    })?;
    if let Some(pin) = pin {
        if !pin
            .constraint
            .satisfied_by(&crate::update::Version::current())
        {
            return nothing(format!(
                "it is pinned to cig {}; warm it with that cig",
                pin.constraint
            ));
        }
    }
    // Checked before anything is kept or started: the compiler is never
    // handed the module of a script `cig run` would refuse.
    let program = match crate::syntax::parse(&source) {
        Ok(program) => program,
        Err(error) => {
            return Err(Stopped::Unchecked {
                source,
                errors: vec![error],
                parsed: false,
            })
        }
    };
    let checked = crate::check::check(&program, &[]);
    if !checked.ok() {
        return Err(Stopped::Unchecked {
            source,
            errors: checked.errors,
            parsed: true,
        });
    }
    let module = match keep(script, &source)? {
        Kept::Module(module) => module,
        Kept::Declined(reason) => return nothing(reason),
    };
    // The kept module, read whole: its hash is the one its bytes have,
    // not only the one its header says.
    let hash = cig_bytecode::Reader::open(module.clone())
        .map(|reader| reader.hash())
        .map_err(|e| {
            Stopped::Tin(format!(
                "the module kept for {} does not read: {e}",
                script.display()
            ))
        })?;
    let Some(compiler) = compiler() else {
        return Err(Stopped::Missing(missing(None)));
    };
    let not_started = |e: std::io::Error| Stopped::Missing(missing(Some((&compiler, &e))));
    // What it was built for, before anything is compiled.
    let (theirs, machines) = versions(&compiler).map_err(|e| match e {
        Unanswered::NotStarted(e) => not_started(e),
        Unanswered::Failed { what, said } => {
            built_for_another(&compiler, false, &what, said, script)
        }
    })?;
    if let Some(what) = another_cigs(&theirs, &machines) {
        return Err(built_for_another(
            &compiler,
            true,
            &what,
            String::new(),
            script,
        ));
    }
    let (section, report) = ask(&compiler, &module).map_err(|e| match e {
        Unanswered::NotStarted(e) => not_started(e),
        Unanswered::Failed { what, said } => compiler_failed(&compiler, &what, said, script),
    })?;
    let accepted = accept(&section, &module)
        .map_err(|what| compiler_failed(&compiler, &what, report.clone(), script))?;
    let Some(tables) = accepted else {
        // The plan compiles none of it: an entry from an earlier `warm`
        // of the same module goes, so the script stays on the plain
        // machine.
        nativecache::remove(&hash).map_err(|e| {
            Stopped::Tin(format!(
                "cannot remove the earlier native code of {} from the tin: {e}",
                script.display()
            ))
        })?;
        return Ok(Warmed::Nothing {
            why: "the plan gives none of its loops native code".to_string(),
            report,
        });
    };
    nativecache::install(&hash, &section, &tables, &theirs).map_err(|e| {
        Stopped::Tin(format!(
            "cannot keep the native code of {} in the tin: {e}",
            script.display()
        ))
    })?;
    // An entry that could never load is never reported as warmed.
    let bodies = prove(&module).map_err(|why| unproved(&why, &compiler, script))?;
    Ok(Warmed::Installed {
        bodies,
        functions: tables.bodies.len(),
        bytes: u64::from(tables.code_len),
        report,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cig_native::{Body, Section};
    #[cfg(unix)]
    use std::fs;

    /// Two functions: the top level, and `sum` with a loop in it.
    const SCRIPT: &str =
        "pull sum(n) {\n  roll t = 0\n  for i in 0..n {\n    t += i\n  }\n  snuff t\n}\nexhale sum(10)\n";

    /// A script's module, lowered as `cig run` lowers it.
    fn lowered(source: &str) -> Vec<u8> {
        let program = crate::syntax::parse(source).expect("parses");
        assert!(crate::check::check(&program, &[]).ok(), "checks");
        crate::lower::module_bytes(&program, "").expect("lowers")
    }

    /// A section of bodies, each `(function, offset)`, over sixteen bytes
    /// that are never run: `accept` reads a section's tables and no code.
    fn section(arch: Arch, module: [u8; 32], bodies: &[(u32, u32)]) -> Section {
        Section {
            arch,
            module,
            code: vec![0u8; 16],
            entries: Vec::new(),
            sites: Vec::new(),
            bodies: bodies
                .iter()
                .map(|(func, offset)| Body {
                    func: *func,
                    offset: *offset,
                    resumes: vec![0],
                })
                .collect(),
            rule: Rule::Loops,
        }
    }

    #[test]
    fn the_versions_answer_is_read_by_name() {
        // Every number is another, so a value read from the wrong line
        // shows.
        let lines = [
            "cig-cherry 0.5.1",
            "cigscript 1.25.0",
            "lowering 7",
            "level 3",
            "bytecode 11",
            "section 2",
            "interface 5",
            "generator cig-codegen-0.5.1+cranelift-0.116",
            "arch x86-64 aarch64",
        ];
        let want = Versions {
            interface: 5,
            section: 2,
            bytecode: 11,
            lower_version: 7,
            lower_level: 3,
            built_for: "1.25.0".to_string(),
            generator: "cig-codegen-0.5.1+cranelift-0.116".to_string(),
        };
        let machines = vec!["x86-64".to_string(), "aarch64".to_string()];
        let text = |lines: &[&str]| format!("{}\n", lines.join("\n"));
        // The nine lines in every rotation, and backwards.
        for turn in 0..lines.len() {
            let mut turned = lines.to_vec();
            turned.rotate_left(turn);
            let read = versions_from(&text(&turned));
            assert_eq!(read, Ok((want.clone(), machines.clone())), "turned {turn}");
        }
        let mut backwards = lines.to_vec();
        backwards.reverse();
        assert_eq!(
            versions_from(&text(&backwards)),
            Ok((want.clone(), machines.clone()))
        );
        // A name this cig does not know is ignored, wherever it is, and
        // so is how a line is spaced or ended.
        let more = [
            "profile 4",
            lines[0],
            lines[1],
            "lowering\t7  ",
            "codename a b c",
            lines[3],
            lines[4],
            "",
            lines[5],
            lines[6],
            lines[7],
            "arch   x86-64    aarch64\r",
            "later",
        ];
        assert_eq!(
            versions_from(&text(&more)),
            Ok((want.clone(), machines.clone()))
        );
        // The compiler's own version is not needed.
        assert_eq!(versions_from(&text(&lines[1..])), Ok((want, machines)));
        // Each line that is needed, missing: refused by its name.
        for (at, line) in lines.iter().enumerate().skip(1) {
            let name = line.split(' ').next().unwrap_or_default();
            let mut without = lines.to_vec();
            without.remove(at);
            let why = versions_from(&text(&without)).expect_err(name);
            assert_eq!(why, format!("it does not say its `{name}`"));
            // A name with no value says nothing.
            let mut bare = lines.to_vec();
            bare[at] = name;
            assert_eq!(versions_from(&text(&bare)), Err(why));
        }
        // A number that is none, a name twice, and a text an entry's
        // header does not hold are refused, not guessed at or cut.
        let with = |at: usize, line: &'static str| {
            let mut changed = lines.to_vec();
            changed[at] = line;
            versions_from(&text(&changed)).expect_err(line)
        };
        assert_eq!(
            with(2, "lowering seven"),
            "its `lowering` is `seven`, which is not a number"
        );
        assert_eq!(
            with(5, "section -2"),
            "its `section` is `-2`, which is not a number"
        );
        assert_eq!(with(0, "level 3"), "it says its `level` twice");
        let long = Box::leak(format!("generator {}", "g".repeat(65)).into_boxed_str());
        assert!(with(7, long).starts_with("its `generator` is not text of at most 64 bytes"));
        let long = Box::leak(format!("cigscript 1.{}", "0".repeat(31)).into_boxed_str());
        assert!(with(1, long).starts_with("its `cigscript` is not text of at most 32 bytes"));
        // A control character, of one byte or of two, anywhere in the
        // answer, a line this cig ignores included: the answer is refused
        // whole, and nothing of it is quoted.
        let control =
            "its answer to `--versions` holds a control character, which no line of it has";
        for (at, line) in [
            (7, "generator a\x1bb"),
            (7, "generator a\u{9b}b"),
            (2, "lowering \x1b[2J\x1b]0;title\x07x"),
            (8, "arch riscv\x1b[31m\u{9b} other"),
            (0, "cig-cherry 0.5.1\x07"),
            (0, "later \0"),
        ] {
            assert_eq!(with(at, line), control, "{line:?}");
        }
        // A tab is a line's own; inside a text an entry holds it is not.
        assert!(with(7, "generator a\tb").starts_with("its `generator` is not text"));
        // What a message quotes of an answer is cut, and holds nothing
        // that is not seen.
        let long = Box::leak(format!("lowering {}", "7".repeat(60_000)).into_boxed_str());
        let said = with(2, long);
        assert_eq!(
            said.chars().count(),
            200 + "its `lowering` is ``, which is not a number".len()
        );
        assert!(
            said.ends_with("7…`, which is not a number"),
            "{}",
            &said[said.len() - 40..]
        );
        assert_eq!(
            with(3, "level 1\u{202e}2\u{200b}"),
            "its `level` is `12`, which is not a number"
        );
        assert_eq!(
            versions_from(""),
            Err("it does not say its `cigscript`".into())
        );
    }

    #[test]
    fn a_compiler_is_this_cigs_only_where_every_field_is() {
        let ours = nativecache::this_cig();
        let machines: Vec<String> = Arch::host()
            .map(machine)
            .iter()
            .map(|m| m.to_string())
            .collect();
        if machines.is_empty() {
            return;
        }
        let theirs = |change: fn(&mut Versions)| {
            let mut v = Versions {
                generator: "stand-in".to_string(),
                ..ours.clone()
            };
            change(&mut v);
            v
        };
        // The generator is the compiler's own: a cig has none.
        assert_eq!(another_cigs(&theirs(|_| ()), &machines), None);
        let said = another_cigs(&theirs(|v| v.lower_version += 8), &machines).expect("differs");
        assert_eq!(
            said,
            format!(
                "its `lowering` is {} and this cig's is {}",
                ours.lower_version + 8,
                ours.lower_version
            )
        );
        // The first that differs, in the order an entry's reader has them.
        let both = theirs(|v| {
            v.interface += 1;
            v.built_for = "0.0.1".to_string();
        });
        let said = another_cigs(&both, &machines).expect("differs");
        assert_eq!(
            said,
            format!(
                "its `cigscript` is 0.0.1 and this cig's is {}",
                crate::VERSION
            )
        );
        for (name, change) in [
            ("level", (|v| v.lower_level += 1) as fn(&mut Versions)),
            ("bytecode", |v| v.bytecode += 1),
            ("section", |v| v.section += 1),
            ("interface", |v| v.interface += 1),
        ] {
            let said = another_cigs(&theirs(change), &machines).expect(name);
            assert!(said.starts_with(&format!("its `{name}` is ")), "{said}");
        }
        // What a message quotes of the machines is cut.
        let many = vec!["m".repeat(60_000)];
        let said = another_cigs(&theirs(|_| ()), &many).expect("machine");
        assert!(
            said.chars().count() < 300,
            "{} characters",
            said.chars().count()
        );
        // A compiler for other machines alone.
        let said = another_cigs(&theirs(|_| ()), &["riscv64".to_string()]).expect("machine");
        assert_eq!(
            said,
            format!("its `arch` is riscv64 and this machine is {}", machines[0])
        );
    }

    #[test]
    fn a_section_is_accepted_only_whole() {
        let Some(host) = Arch::host() else {
            return;
        };
        let other = match host {
            Arch::X86_64 => Arch::Aarch64,
            Arch::Aarch64 => Arch::X86_64,
        };
        let module = lowered(SCRIPT);
        let hash = cig_bytecode::module_hash(&module).expect("a module's hash");
        let functions = cig_bytecode::Reader::open(module.clone())
            .expect("reads")
            .len() as u32;
        assert_eq!(functions, 2, "the top level and `sum`");
        let good = section(host, hash, &[(0, 0), (1, 8)]);
        let bytes = |s: &Section| s.to_bytes().expect("a section");
        // Taken: the section's own tables come back.
        let tables = accept(&bytes(&good), &module)
            .expect("taken")
            .expect("a section");
        assert_eq!(tables, Tables::parse(&bytes(&good)).expect("parses"));
        assert_eq!(tables.bodies.len(), 2);
        // No answer is no section, and no failure.
        assert_eq!(accept(&[], &module), Ok(None));
        // Refused, each with a sentence of its own.
        let changed = |change: fn(&mut Section)| {
            let mut s = section(host, hash, &[(0, 0), (1, 8)]);
            change(&mut s);
            s
        };
        let half = bytes(&good);
        let cases: Vec<(&str, Vec<u8>, &str)> = vec![
            (
                "another module's hash",
                bytes(&changed(|s| s.module = [9; 32])),
                "its section was compiled from another module",
            ),
            (
                "an entry added",
                bytes(&changed(|s| {
                    s.entries.push(cig_native::Entry {
                        func: 1,
                        offset: 8,
                        args: vec![cig_native::Ty::Int],
                        ret: cig_native::Ty::Int,
                    })
                })),
                "its section holds 1 typed entries, and an entry of the tin holds bodies alone",
            ),
            (
                "a site added",
                bytes(&changed(|s| {
                    s.sites.push(cig_native::Site {
                        start: 0,
                        end: 4,
                        line: 3,
                        col: 3,
                        kind: cig_native::Exit::Budget,
                        op: 0,
                        left: cig_native::Ty::Null,
                        right: cig_native::Ty::Null,
                        in_loop: true,
                    })
                })),
                "its section holds 1 sites, and an entry of the tin holds none",
            ),
            (
                "the rule for tests",
                bytes(&changed(|s| s.rule = Rule::Every)),
                "its bodies are under the rule Every, and the tin holds the plan's (Loops)",
            ),
            (
                "a body for a function the module has not",
                bytes(&section(host, hash, &[(0, 0), (functions, 8)])),
                "body 1 is for function 2, and the module has 2",
            ),
            (
                "offsets out of order",
                bytes(&section(host, hash, &[(0, 8), (1, 0)])),
                "its section is not one an entry holds: its rows: the first body does not start the code",
            ),
            (
                "two bodies at one offset",
                bytes(&section(host, hash, &[(0, 0), (1, 0)])),
                "its section is not one an entry holds: its rows: the bodies' offsets are not strictly ascending inside the code",
            ),
            (
                "another machine",
                bytes(&section(other, hash, &[(0, 0), (1, 8)])),
                "its code is for another machine",
            ),
            (
                "no body",
                bytes(&section(host, hash, &[])),
                "its section holds no body: a compiler with nothing to give answers nothing",
            ),
            (
                "half a section",
                half[..half.len() / 2].to_vec(),
                "what it answered is no section: ",
            ),
        ];
        // More bodies than an entry holds, over code as long as they need.
        let align = host.code_align();
        let many = cache::MAX_ROWS + 1;
        let mut crowded = section(host, hash, &[]);
        crowded.code = vec![0u8; (many * align) as usize];
        crowded.bodies = (0..many)
            .map(|i| Body {
                func: i,
                offset: i * align,
                resumes: vec![0],
            })
            .collect();
        let said = accept(&bytes(&crowded), &module).expect_err("too many bodies");
        assert_eq!(
            said,
            "its section holds 16385 bodies, and an entry of the tin holds 16384 at the most"
        );
        let mut sentences = std::collections::BTreeSet::new();
        for (what, section, sentence) in &cases {
            let said = accept(section, &module).expect_err(what);
            assert!(said.starts_with(sentence), "{what}: {said}");
            sentences.insert(*sentence);
        }
        assert_eq!(sentences.len(), cases.len(), "a sentence a refusal");
        // The module is the one that was sent: the same section against
        // another script's module is another module's.
        let another = lowered("exhale 1\n");
        assert_eq!(
            accept(&bytes(&good), &another),
            Err("its section was compiled from another module".to_string())
        );
    }

    #[test]
    fn a_refusal_of_the_system_is_e2381_and_no_other_failure_is() {
        let script = Path::new("dir/s.cig");
        let compiler = Path::new("/opt/cig/bin/cig-cherry");
        let stopped = |why: Why, left: Option<&str>| {
            let why = Unproved {
                why,
                left: left.map(str::to_string),
            };
            unproved(&why, compiler, script)
        };
        let refused = || {
            Why::Unused(Unused::Refused(
                "Operation not permitted (os error 1)".to_string(),
            ))
        };
        match stopped(refused(), None) {
            Stopped::Failed(d, said) => {
                assert_eq!(d.code, "E2381");
                assert_eq!(d.kind, Kind::Runtime);
                assert_eq!(
                    d.message,
                    "the system does not let cig run the native code of dir/s.cig: Operation not permitted (os error 1)"
                );
                assert_eq!(d.subject.as_deref(), Some("dir/s.cig"));
                assert_eq!(
                    d.hint.as_deref(),
                    Some("nothing is kept for it; dir/s.cig runs on the VM as before")
                );
                assert_eq!(said, "");
            }
            other => panic!("a refusal by the system is the code: {other:?}"),
        }
        // A section that was accepted and that the load finds damaged is
        // the compiler's answer, and its code: what the load said, and
        // the executable that gave the answer.
        let damaged = || {
            Why::Unused(Unused::Damaged(
                "the body of fn1 has a resume point that starts no instruction of it".to_string(),
            ))
        };
        match stopped(damaged(), None) {
            Stopped::Failed(d, _) => {
                assert_eq!(d.code, "E2382");
                assert_eq!(d.kind, Kind::Runtime);
                assert_eq!(
                    d.message,
                    "/opt/cig/bin/cig-cherry failed on dir/s.cig: its section does not load in this cig: the body of fn1 has a resume point that starts no instruction of it"
                );
                assert_eq!(
                    d.hint.as_deref(),
                    Some("nothing of its answer is kept, and dir/s.cig runs as it did before; cig explain E2382 says how to report it")
                );
            }
            other => panic!("a section that does not load is the compiler's: {other:?}"),
        }
        // Everything else a proof can stop on is the tin's or the disk's:
        // a plain line.
        for (why, did_not) in [
            (Why::Unused(Unused::Unsupported), "load"),
            (
                Why::Gone("the entry does not read back with its MACs".to_string()),
                "read back",
            ),
        ] {
            match stopped(why, None) {
                Stopped::Tin(line) => {
                    assert!(
                        line.starts_with(&format!(
                            "the native code of dir/s.cig was installed and did not {did_not}, so it was removed: "
                        )),
                        "{line}"
                    );
                    assert!(!line.contains("E23"), "{line}");
                }
                stopped => panic!("no code of the family: {stopped:?}"),
            }
        }
        // Where the entry could not be removed, none of them says it was.
        let left = Some("Permission denied (os error 13)");
        match stopped(Why::Gone("the entry does not read back".to_string()), left) {
            Stopped::Tin(line) => assert_eq!(
                line,
                "the native code of dir/s.cig was installed and did not read back: the entry does not read back; its entry could not be removed either: Permission denied (os error 13)"
            ),
            stopped => panic!("no code of the family: {stopped:?}"),
        }
        for why in [refused(), damaged()] {
            match stopped(why, left) {
                Stopped::Failed(d, _) => {
                    let hint = d.hint.unwrap_or_default();
                    assert!(
                        hint.starts_with(
                            "its entry could not be removed (Permission denied (os error 13)), and no run uses it"
                        ),
                        "{hint}"
                    );
                    assert!(!hint.contains("nothing"), "{hint}");
                }
                stopped => panic!("a code of the family: {stopped:?}"),
            }
        }
    }

    /// A scratch state directory and keys directory for one test.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    struct Home {
        tmp: tempfile::TempDir,
        _lock: std::sync::MutexGuard<'static, ()>,
        old: [Option<std::ffi::OsString>; 3],
    }

    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    const HOME_VARS: [&str; 3] = ["CIGSCRIPT_HOME", "CIG_KEYS_DIR", "CIG_SEAL_KEY"];

    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    impl Home {
        fn new() -> Home {
            let lock = crate::burn::test_env_lock();
            let tmp = tempfile::tempdir().expect("tempdir");
            let old = HOME_VARS.map(std::env::var_os);
            std::env::set_var("CIGSCRIPT_HOME", tmp.path().join("home"));
            std::env::set_var("CIG_KEYS_DIR", tmp.path().join("keys"));
            std::env::set_var("CIG_SEAL_KEY", "file");
            Home {
                tmp,
                _lock: lock,
                old,
            }
        }
    }

    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    impl Drop for Home {
        fn drop(&mut self) {
            for (name, old) in HOME_VARS.iter().zip(&self.old) {
                match old {
                    Some(v) => std::env::set_var(name, v),
                    None => std::env::remove_var(name),
                }
            }
        }
    }

    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn proving_a_damaged_entry_fails_and_removes_it() {
        use std::io::{Seek, SeekFrom};
        use std::os::unix::fs::PermissionsExt;
        let _home = Home::new();
        let host = Arch::host().expect("a loader here");
        let module = lowered(SCRIPT);
        let hash = cig_bytecode::module_hash(&module).expect("a module's hash");
        let section = cig_native::fixture::stopping_section(host, hash, &[0, 1])
            .expect("a loader here")
            .to_bytes()
            .expect("a section");
        let tables = accept(&section, &module)
            .expect("taken")
            .expect("a section");
        let made_by = Versions {
            generator: "fixture".to_string(),
            ..nativecache::this_cig()
        };
        let path = nativecache::path_of(&nativecache::name_of(&hash, host));
        // Whole, the entry proves, and stays.
        nativecache::install(&hash, &section, &tables, &made_by).expect("installs");
        assert!(
            matches!(prove(&module), Ok(2)),
            "the entry as installed loads"
        );
        assert!(path.is_file(), "a proof that holds leaves the entry");
        // One byte of the file flipped, in place: the first byte of the
        // last body's code, which is under its row's MAC and which no
        // read of the head or of an earlier body reaches.
        let last = tables.bodies.last().expect("a body").offset;
        let at =
            (cache::HEADER_LEN + tables.bodies.len() * cache::ROW_LEN) as u64 + u64::from(last);
        let mode = fs::metadata(&path).expect("the entry").permissions();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("writable");
        let mut file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .expect("opens");
        let mut byte = [0u8; 1];
        file.seek(SeekFrom::Start(at)).expect("seeks");
        file.read_exact(&mut byte).expect("reads");
        file.seek(SeekFrom::Start(at)).expect("seeks");
        file.write_all(&[byte[0] ^ 0x01]).expect("writes");
        drop(file);
        fs::set_permissions(&path, mode).expect("as it was");
        let why = prove(&module).expect_err("a damaged entry does not prove");
        assert!(matches!(why.why, Why::Gone(_)), "{why:?}");
        assert_eq!(why.left, None, "{why:?}");
        assert!(!path.exists(), "the entry is removed");
        assert!(matches!(
            unproved(&why, Path::new("cig-cherry"), Path::new("s.cig")),
            Stopped::Tin(_)
        ));
    }

    /// A proof loads every body of the entry, where a run loads the
    /// ones it enters: an entry of three bodies proves with three, and
    /// with its last body damaged in the tin's file neither the loader
    /// nor the proof takes it, and the entry is removed.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn proving_loads_every_body() {
        use std::os::unix::fs::{FileExt, PermissionsExt};
        let _home = Home::new();
        let host = Arch::host().expect("a loader here");
        let module = lowered(
            "pull sum(n) {\n  roll t = 0\n  for i in 0..n {\n    t += i\n  }\n  snuff t\n}\npull twice(n) {\n  roll t = 0\n  for i in 0..n {\n    t += i * 2\n  }\n  snuff t\n}\nexhale sum(10) + twice(10)\n",
        );
        let hash = cig_bytecode::module_hash(&module).expect("a module's hash");
        let reader = cig_bytecode::Reader::open(module.clone()).expect("reads");
        assert_eq!(reader.len(), 3, "the top level and two functions");
        let section = cig_native::fixture::stopping_section(host, hash, &[0, 1, 2])
            .expect("a loader here")
            .to_bytes()
            .expect("a section");
        let tables = accept(&section, &module)
            .expect("taken")
            .expect("a section");
        let made_by = Versions {
            generator: "fixture".to_string(),
            ..nativecache::this_cig()
        };
        let path = nativecache::path_of(&nativecache::name_of(&hash, host));
        nativecache::install(&hash, &section, &tables, &made_by).expect("installs");
        let head = || {
            nativecache::find(&hash)
                .expect("found")
                .head()
                .expect("the head's MAC holds")
        };
        // Whole: the loader takes every body, and the proof says three.
        assert_eq!(loads(head(), &hash, &reader), Ok(()));
        assert!(matches!(prove(&module), Ok(3)), "three bodies load");
        assert!(path.is_file(), "a proof that holds leaves the entry");

        // The last body's code overwritten in place. The head still
        // passes: no byte of code is under its MAC.
        let last = tables.bodies.last().expect("a body").offset;
        let at =
            (cache::HEADER_LEN + tables.bodies.len() * cache::ROW_LEN) as u64 + u64::from(last);
        let mode = fs::metadata(&path).expect("the entry").permissions();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("writable");
        let file = fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .expect("opens");
        file.write_all_at(&[0xCC], at).expect("writes");
        drop(file);
        fs::set_permissions(&path, mode).expect("as it was");
        assert_eq!(head().bodies(), 3, "the head reads no code");
        // The loader is asked for every body, and stops on the last.
        match loads(head(), &hash, &reader) {
            Err(Unused::Damaged(what)) => {
                assert_eq!(what, "body 2 did not read back with the MAC of its row")
            }
            other => panic!("the loader with the last body damaged: {other:?}"),
        }
        // The proof fails on it as the tin's, and removes the entry.
        let why = prove(&module).expect_err("a damaged last body does not prove");
        assert!(matches!(why.why, Why::Gone(_)), "{why:?}");
        assert_eq!(why.left, None, "{why:?}");
        assert!(!path.exists(), "the entry is removed");
    }

    /// The fixture's section for [`SCRIPT`]'s two functions, installed as
    /// `warm` installs one, after `change`: the module, its hash, and the
    /// entry's path.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    fn installed(change: fn(&mut Section)) -> (Vec<u8>, [u8; 32], PathBuf) {
        let host = Arch::host().expect("a loader here");
        let module = lowered(SCRIPT);
        let hash = cig_bytecode::module_hash(&module).expect("a module's hash");
        let mut section =
            cig_native::fixture::stopping_section(host, hash, &[0, 1]).expect("a loader here");
        change(&mut section);
        let section = section.to_bytes().expect("a section");
        let tables = accept(&section, &module)
            .expect("taken")
            .expect("a section");
        let made_by = Versions {
            generator: "fixture".to_string(),
            ..nativecache::this_cig()
        };
        nativecache::install(&hash, &section, &tables, &made_by).expect("installs");
        let path = nativecache::path_of(&nativecache::name_of(&hash, host));
        assert!(path.is_file());
        (module, hash, path)
    }

    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn proving_goes_through_the_runs_door_which_holds_a_body_to_its_function() {
        let _home = Home::new();
        // `sum`'s second resume point starts no instruction of it. The
        // section reads, is accepted, is signed and installed, and maps:
        // only the run's door, with the function in hand, refuses it.
        let (module, _, path) = installed(|s| s.bodies[1].resumes = vec![0, 1_000_000]);
        let why = prove(&module).expect_err("a body that cannot be entered does not prove");
        match &why.why {
            Why::Unused(Unused::Damaged(what)) => assert_eq!(
                what,
                "the body of fn1 has a resume point that starts no instruction of it"
            ),
            other => panic!("the load's own word: {other:?}"),
        }
        assert_eq!(why.left, None);
        assert!(!path.exists(), "the entry is removed");
        // And it is the compiler's answer that was wrong: its code.
        match unproved(&why, Path::new("/bin/cig-cherry"), Path::new("s.cig")) {
            Stopped::Failed(d, _) => assert_eq!(d.code, "E2382"),
            other => panic!("{other:?}"),
        }
    }

    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn proving_asks_the_loader_itself_and_takes_its_refusal() {
        let _home = Home::new();
        let (module, hash, path) = installed(|_| ());
        // The loader's answer, asked as `prove` asks it: this entry loads,
        // and held against another module it is refused. So the question
        // is really put to the loader.
        let reader = cig_bytecode::Reader::open(module.clone()).expect("reads");
        let head = || {
            nativecache::find(&hash)
                .expect("found")
                .head()
                .expect("the head's MAC holds")
        };
        assert_eq!(loads(head(), &hash, &reader), Ok(()));
        assert!(matches!(
            loads(head(), &[9; 32], &reader),
            Err(Unused::Damaged(_))
        ));
        // A refusal by the system: `prove` takes it from the loader,
        // fails, and removes the entry. It is put in here, above the
        // loader, because nothing in a test can make the system refuse.
        let asked = std::cell::Cell::new(0);
        let why = prove_with(&module, |head, hash, reader| {
            asked.set(asked.get() + 1);
            assert_eq!(head.bodies(), 2);
            loads(head, hash, reader)?;
            Err(Unused::Refused(
                "Operation not permitted (os error 1)".to_string(),
            ))
        })
        .expect_err("a refusal does not prove");
        assert_eq!(asked.get(), 1, "the loader is asked once");
        assert!(
            matches!(&why.why, Why::Unused(Unused::Refused(_))),
            "{why:?}"
        );
        assert!(!path.exists(), "the entry is removed");
        match unproved(&why, Path::new("/bin/cig-cherry"), Path::new("s.cig")) {
            Stopped::Failed(d, _) => assert_eq!(d.code, "E2381"),
            other => panic!("{other:?}"),
        }
    }

    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn warm_with_raised_rights_starts_nothing_and_keeps_nothing() {
        use std::os::unix::fs::PermissionsExt;
        let home = Home::new();
        let dir = tempfile::tempdir().expect("tempdir");
        let script = dir.path().join("s.cig");
        fs::write(&script, SCRIPT).expect("writes");
        // A compiler where `cig` looks, built for another cig, that
        // leaves a mark each time it is started.
        let state = home.tmp.path().join("home");
        let started = dir.path().join("started");
        let bin = state.join("bin");
        fs::create_dir_all(&bin).expect("the home's bin folder");
        let exe = bin.join(EXE);
        fs::write(
            &exe,
            format!(
                "#!/bin/sh\necho \"$*\" >> '{}'\necho 'cigscript 0.0.1'\n",
                started.display()
            ),
        )
        .expect("writes");
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).expect("chmod");
        // With raised rights: said, and nothing else happens. The script
        // is not so much as read: one that is not there says the same.
        for script in [script.clone(), dir.path().join("not-there.cig")] {
            match warm_as(&script, true) {
                Ok(Warmed::Nothing { why, report }) => {
                    assert_eq!(
                        why,
                        "cig is running with more rights than its caller, and with those it starts no compiler and keeps no native code"
                    );
                    assert_eq!(report, "");
                }
                other => panic!("nothing is warmed with raised rights: {other:?}"),
            }
        }
        assert!(!started.exists(), "the compiler was started");
        assert!(!state.join("tin").exists(), "something was kept in the tin");
        assert!(
            !crate::burn::seal::keys_dir()
                .join(nativecache::KEY_FILE)
                .exists(),
            "a key was made"
        );
        // The same call without them goes on to the compiler, where this
        // is the compiler `cig` finds: so it was the rights that stopped it.
        if compiler().as_deref() == Some(exe.as_path()) {
            match warm_as(&script, false) {
                Err(Stopped::Failed(d, _)) => assert_eq!(d.code, "E2384"),
                other => panic!("the stand-in is built for another cig: {other:?}"),
            }
            assert_eq!(
                fs::read_to_string(&started).expect("it was started"),
                "--versions\n"
            );
        }
    }

    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn a_script_the_lowering_declines_is_nothing_to_warm() {
        use sha2::{Digest, Sha256};
        let _home = Home::new();
        let dir = tempfile::tempdir().expect("tempdir");
        let script = dir.path().join("s.cig");
        fs::write(&script, SCRIPT).expect("writes");
        // What the lowering keeps for a script it does not take, under
        // the key a run looks the script up by.
        let key = modcache::key_for(&hex::encode(Sha256::digest(SCRIPT.as_bytes())));
        let reason = "the lowering does not take it yet: a construct";
        modcache::store_refusal(&key, reason).expect("keeps the refusal");
        // Said as it was kept, before any compiler is looked for.
        match warm(&script) {
            Ok(Warmed::Nothing { why, report }) => {
                assert_eq!(why, reason);
                assert_eq!(report, "");
            }
            other => panic!("a script with no module has nothing to warm: {other:?}"),
        }
    }

    /// A stand-in compiler: a shell script named `cig-cherry` in `dir`.
    #[cfg(unix)]
    fn stand_in(dir: &Path, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let exe = dir.join(EXE);
        fs::write(&exe, format!("#!/bin/sh\n{body}\n")).expect("writes");
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).expect("chmod");
        exe
    }

    #[cfg(unix)]
    #[test]
    fn neither_side_waits_on_a_full_pipe() {
        // More than a pipe holds, each way, in the order that stops a
        // reader with one thread: the compiler writes both its outputs
        // before it reads a byte, while cig has all of the module to
        // write.
        let dir = tempfile::tempdir().expect("tempdir");
        let exe = stand_in(
            dir.path(),
            "head -c 300000 /dev/zero\nhead -c 300000 /dev/zero | tr '\\0' e >&2\ncat > /dev/null\nprintf done",
        );
        let module = vec![7u8; 300_000];
        let answer =
            talk(&exe, &["bodies"], &module, Duration::from_secs(30), 1 << 20).expect("starts");
        assert!(answer.status.is_some_and(|s| s.success()), "it ended well");
        assert_eq!(answer.out.len(), 300_004);
        assert!(answer.out.ends_with(b"done"));
        assert_eq!(answer.err.len(), 300_000);
        assert!(!answer.over && !answer.open);
        assert_eq!(unusable(&answer, Duration::from_secs(30), "1 MiB"), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_compiler_past_its_limit_is_killed_and_reaped() {
        let dir = tempfile::tempdir().expect("tempdir");
        let pid_file = dir.path().join("pid");
        let exe = stand_in(
            dir.path(),
            &format!("echo $$ > '{}'\nexec sleep 600", pid_file.display()),
        );
        let limit = Duration::from_millis(400);
        let started = std::time::Instant::now();
        let answer = talk(&exe, &["bodies"], b"a module", limit, 1024).expect("starts");
        assert!(answer.status.is_none(), "it never ended by itself");
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "the limit held"
        );
        assert_eq!(
            unusable(&answer, limit, "1 KiB").as_deref(),
            Some("it did not answer in 400 milliseconds and was stopped")
        );
        let pid = fs::read_to_string(&pid_file).expect("it started");
        // Killed and reaped: the system has no such process any more.
        #[cfg(target_os = "linux")]
        assert!(
            !Path::new("/proc").join(pid.trim()).exists(),
            "the compiler is still there"
        );
        assert!(!pid.trim().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn an_answer_past_the_most_is_cut_and_a_failure_says_what_failed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let exe = stand_in(dir.path(), "head -c 5000 /dev/zero");
        let limit = Duration::from_secs(30);
        let answer = talk(&exe, &["bodies"], &[], limit, 1000).expect("starts");
        assert!(answer.over, "more came than was asked for");
        assert_eq!(answer.out.len(), 1000, "and no more was kept");
        assert_eq!(
            unusable(&answer, limit, "1000 bytes").as_deref(),
            Some("it answered with more than 1000 bytes")
        );
        // A compiler that reads nothing of a module longer than a pipe
        // holds, and fails: its status and its last line.
        let exe = stand_in(
            dir.path(),
            "echo 'fn1: 2 loops' >&2\necho 'cranelift: no such value' >&2\nexit 4",
        );
        let answer = talk(&exe, &["bodies"], &vec![1u8; 300_000], limit, 1000).expect("starts");
        assert_eq!(answer.status.and_then(|s| s.code()), Some(4));
        assert_eq!(
            unusable(&answer, limit, "1000 bytes").as_deref(),
            Some("its generator failed on the module (exit status 4): cranelift: no such value")
        );
        assert_eq!(answer.err, "fn1: 2 loops\ncranelift: no such value\n");
        // What it wrote is another program's: no control character of
        // it but a line's end and a tab reaches a message or a terminal.
        assert_eq!(shown(b"a\x1b[31mb\0c\td\r\n"), "a[31mbc\td\n");
        // Nor a character that is not seen and changes how a line reads.
        assert_eq!(
            shown("a\u{202e}b\u{200b}c\u{feff}d\u{2066}e\u{2069}f\u{2060}g\u{200f}h".as_bytes()),
            "abcdefgh"
        );
        assert_eq!(quoted("gpj\u{202e}.exe\x1b[0m\n"), "gpj.exe[0m");
        assert_eq!(quoted(&"x".repeat(500)).chars().count(), 200);
        let exe = stand_in(dir.path(), "printf 'bad \\033[2J module\\n' >&2\nexit 3");
        let answer = talk(&exe, &["bodies"], &[], limit, 1000).expect("starts");
        assert_eq!(
            unusable(&answer, limit, "1000 bytes").as_deref(),
            Some("it did not accept the module (exit status 3): bad [2J module")
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_compiler_is_started_with_no_environment() {
        if std::env::var_os("HOME").is_none() {
            return;
        }
        let dir = tempfile::tempdir().expect("tempdir");
        let seen = dir.path().join("env");
        let exe = stand_in(dir.path(), &format!("env > '{}'", seen.display()));
        let answer =
            talk(&exe, &["--versions"], &[], Duration::from_secs(30), 1000).expect("starts");
        assert!(answer.status.is_some_and(|s| s.success()));
        let seen = fs::read_to_string(&seen).expect("it ran");
        for line in seen.lines() {
            // A shell sets a few of its own; none is this process's.
            assert!(
                !line.starts_with("HOME=") && !line.starts_with("CIG"),
                "the compiler was handed {line}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn an_answer_without_end_is_cut_while_it_is_read() {
        // A compiler that never stops writing. The reader takes the most
        // it was asked for and one byte, and closes the pipe: the writer
        // ends on its next write, long before the limit, and nothing more
        // was ever held.
        let dir = tempfile::tempdir().expect("tempdir");
        let exe = stand_in(dir.path(), "while :; do echo xxxxxxxxxxxxxxxx; done");
        let limit = Duration::from_secs(8);
        let started = std::time::Instant::now();
        let answer = talk(&exe, &["bodies"], &[], limit, 1000).expect("starts");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "the writer went on to the limit"
        );
        assert!(
            answer.status.is_some(),
            "it ended by itself, on a closed pipe"
        );
        assert!(answer.over);
        assert_eq!(answer.out.len(), 1000);
        // Said as what it is, whatever the writer's own end was.
        assert_eq!(
            unusable(&answer, limit, "1000 bytes").as_deref(),
            Some("it answered with more than 1000 bytes")
        );
        // Standard error is kept to its own bound, and the rest dropped
        // without the writer waiting.
        let exe = stand_in(dir.path(), "head -c 2097152 /dev/zero | tr '\\0' e >&2");
        let answer = talk(&exe, &["bodies"], &[], Duration::from_secs(30), 1000).expect("starts");
        assert!(answer.status.is_some_and(|s| s.success()));
        assert_eq!(answer.err.len() as u64, MOST_REPORT);
    }

    #[cfg(unix)]
    #[test]
    fn a_pipe_held_by_what_the_compiler_started_does_not_hold_warm() {
        // The compiler ends at once and leaves a process of its own
        // holding both pipes for twenty seconds. The readers are waited
        // for so long and no longer, and the answer is none to use.
        let dir = tempfile::tempdir().expect("tempdir");
        let exe = stand_in(dir.path(), "sleep 20 &\nexit 0");
        let limit = Duration::from_secs(60);
        let started = std::time::Instant::now();
        let answer = talk(&exe, &["bodies"], &[], limit, 1000).expect("starts");
        assert!(
            started.elapsed() < Duration::from_secs(12),
            "warm waited on a pipe it does not own"
        );
        assert!(answer.status.is_some_and(|s| s.success()));
        assert!(answer.open);
        assert_eq!(
            unusable(&answer, limit, "1000 bytes").as_deref(),
            Some("it ended and its output did not")
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_started_compiler_is_killed_when_it_is_let_go() {
        let dir = tempfile::tempdir().expect("tempdir");
        let exe = stand_in(dir.path(), "exec sleep 30");
        let child = Started(spawn_retry(&mut Command::new(&exe)).expect("starts"));
        let pid = child.0.id();
        let let_go = std::time::Instant::now();
        drop(child);
        assert!(
            let_go.elapsed() < Duration::from_secs(10),
            "it was waited for, not killed"
        );
        #[cfg(target_os = "linux")]
        assert!(
            !Path::new("/proc").join(pid.to_string()).exists(),
            "the compiler is still there"
        );
        assert!(pid > 0);
    }

    #[cfg(unix)]
    #[test]
    fn an_answer_that_could_not_be_read_to_its_end_is_no_answer() {
        use std::os::unix::process::ExitStatusExt;
        /// Gives a few bytes, then fails.
        struct Breaks(bool);
        impl Read for Breaks {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                match std::mem::replace(&mut self.0, true) {
                    false => {
                        let part = b"half";
                        buf.get_mut(..part.len())
                            .map(|b| b.copy_from_slice(part))
                            .map(|()| part.len())
                            .ok_or_else(|| std::io::Error::other("no room"))
                    }
                    true => Err(std::io::Error::other("the pipe broke")),
                }
            }
        }
        assert_eq!(
            read_most(Some(Breaks(false)), 1000, false),
            (b"half".to_vec(), false, true)
        );
        assert_eq!(
            read_most(Some(&b"whole"[..]), 1000, false),
            (b"whole".to_vec(), false, false)
        );
        // An error before the first byte is not an empty answer, which
        // would read as "the plan compiles nothing".
        assert_eq!(
            read_most(Some(Breaks(true)), 1000, false),
            (Vec::new(), false, true)
        );
        let answer = Answer {
            status: Some(ExitStatus::from_raw(0)),
            out: Vec::new(),
            over: false,
            err: String::new(),
            open: false,
            broken: true,
        };
        assert_eq!(
            unusable(&answer, Duration::from_secs(60), "64 MiB").as_deref(),
            Some("its output could not be read to its end")
        );
    }

    #[test]
    fn the_hook_can_shorten_a_limit_and_never_lengthen_it() {
        let ten = Duration::from_secs(10);
        assert_eq!(shortened(ten, None), ten);
        assert_eq!(shortened(ten, Some("400")), Duration::from_millis(400));
        assert_eq!(shortened(ten, Some("10000")), ten);
        assert_eq!(shortened(ten, Some("600000")), ten);
        assert_eq!(shortened(ten, Some("soon")), ten);
        assert_eq!(shortened(ten, Some("-1")), ten);
        assert_eq!(shortened(ten, Some("")), ten);
    }

    #[test]
    fn a_compiler_that_is_not_there_says_where_it_was_looked_for() {
        let lines = missing(None);
        let mut lines = lines.lines();
        assert_eq!(
            lines.next(),
            Some("cig cherry warm needs cig-cherry, which is not installed")
        );
        let second = lines.next().expect("a second line");
        assert!(second.starts_with("looked for it on PATH"), "{second}");
        assert_eq!(lines.next(), None, "two lines");
        let e = std::io::Error::other("no such loader");
        let lines = missing(Some((Path::new("/opt/bin/cig-cherry"), &e)));
        assert!(lines.starts_with(
            "cig cherry warm needs cig-cherry, and /opt/bin/cig-cherry cannot be started: no such loader\nlooked for it on PATH"
        ));
    }
}
