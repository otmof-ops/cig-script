// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! `cig cherry warm`: a script's typed entries and planned loops
//! compiled to native code once, kept in the tin, and loaded by every
//! later `cig run`.
//!
//! `cig` links no code generator. The compiler is another executable,
//! `cig-cherry`, and what crosses between the two is small: its answer to
//! `--versions`; the script's text going in on standard input and a
//! stage `c` section coming back on standard output, with the script's
//! typed entries, their sites and its bodies (`entries`); and, where
//! that question gives nothing to keep, the script's bytecode module
//! going in and a section of bodies coming back (`bodies`). Where the
//! compiler is handed a profile (the one kept for the script's module, or
//! a file the user names), its bytes go in after the text or the module,
//! with their count on the command line. `cig` keeps the tin to itself:
//! it finds the module, checks what comes back, has the cache sign and
//! install it, and loads the entry once, as a run would, before it says
//! the script is warmed.
//!
//! [`warm`] is all of it and prints nothing. In order:
//!
//! 1. The script is read and checked, and its module kept as `cig
//!    __lower` keeps it, so the next `cig run` starts on the VM. A script
//!    pinned to a cig this one does not satisfy is left alone: that cig
//!    runs it, and would find an entry made here built for another.
//!    A profile the user names (`--profile`) is read between the two:
//!    after the script checks and before its module is kept, the file is
//!    read whole and has to read as a profile ([`named`]); once the
//!    module is kept, the profile has to be of that module
//!    ([`Named::held_to`]). One that is not stops `warm` there, before
//!    any compiler is looked for. Where the user names none, the profile
//!    kept for that module is read (`burn::profiles::read`), unless the
//!    user said `--no-profile` or the `profile` setting is off: what
//!    ordinary runs of the script found. Where none is kept, `warm` is
//!    what it was before there was one.
//! 2. The compiler is found where `ciginstaller` is looked for.
//! 3. It is asked what it was built for, first. One built for another
//!    cig is refused before anything is compiled. One that is this cig's
//!    becomes the compiler this cig trusts ([`maker_of`],
//!    `nativecache::trust`), before anything is compiled: from then on a
//!    run uses only the entries that compiler made, also where this
//!    `warm` goes on to find nothing to compile.
//! 4. It is handed the script's text and asked for the typed entries
//!    ([`Ask::Entries`]): the section a compiled program of the script
//!    would carry. That section is taken only whole, and only when its
//!    footer names the module that is kept ([`accept`]): the compiler
//!    lowered the text itself, and nothing but that hash holds its
//!    lowering to this cig's.
//! 5. Where the first question gives nothing to keep, the compiler is
//!    handed the kept module and asked for its bodies ([`Ask::Bodies`]),
//!    as it was before there were typed entries, and the script keeps
//!    its loops alone. That is so for a compiler that does not know the
//!    first command (exit status 2), one that does not take the text
//!    (exit status 3), one whose section names another module, and one
//!    that answers nothing. None of the four is a failure, and nothing
//!    is said of it unless it is asked for. Anything else the first
//!    question comes to (the generator failing, a crash, no answer in
//!    time, a section refused for any other reason) is a failure of
//!    `warm`, and the bodies are not asked for: a defect is not hidden
//!    by what would have been kept without it. The answer to this second
//!    question is held to what was asked: bodies, and no typed entry and
//!    no site. One that holds either is a failure of `warm` too, and not
//!    a second fallback.
//! 6. Nothing from either: any earlier entry is removed. A section: it
//!    is installed, and proved ([`prove`]). The entry's header records
//!    the hash of the profile's bytes the compiler was handed, and zeros
//!    where it was handed none.
//!
//! **What the compiler is handed of a profile** is the profile with no
//! judging and no maker's name (`Profile::for_compiler`), so the hash
//! an entry records is of what a compiler reads and of nothing else. Of
//! a profile, the kept one or a file the user names, it is handed the
//! marks its own code left and no other compiler's
//! (`burn::profiles::handed`): which compiler this is, is known once it
//! has answered for its versions, so a profile is read before the
//! compiler is looked for and cut to it after.
//!
//! **A profile goes with both questions,** framed the same way: the
//! command line gains `--profile <N>`, and the last N bytes of standard
//! input are the profile, after the text or the module that was all of
//! it before. With no profile the command line and the input are, byte
//! for byte, what they were. The two answers `entries` has that are no
//! failure (exit status 2 and 3) fall back to `bodies` with the profile
//! as they do without it. A compiler from before the option answers any
//! command line that holds it with exit status 2, and for `entries` that
//! is also what a compiler from before that command answers; `bodies` is
//! as old as the compiler, so exit status 2 from `bodies --profile` says
//! one thing, and that is where `warm` says the compiler takes no
//! profile ([`Unanswered::NoProfile`]).
//!
//! **A compiler may have more than one back end** to make machine code
//! with. Its answer to `--versions` then has a line `backend <name>
//! <generator>` for each ([`back_ends`]), and the command line of either
//! question ends with `--backend <name>` where one was chosen: by
//! `cig cherry warm --backend`, or by the `backend` setting ([`by_name`]).
//! The entry's header names that one's generator. The maker stays the
//! file's own, whichever of its back ends made an entry: what is wrong
//! with one of them is put right with other bytes.
//!
//! **A compiler may make functions side by side.** Then its answer to
//! `--versions` has the line `threads 1`, and the command line ends with
//! `--threads <N>` where there is more than one processor for it
//! ([`side_by_side`]). It can't look for itself, since it opens no file. What
//! it answers is the same with any number.
//!
//! **Which compiler made an entry** is in the entry's header: its
//! maker, a BLAKE3 over the bytes of the compiler's executable and the
//! bytes of its answer to `--versions` ([`maker_of`]). The text a
//! compiler gives for itself does not identify it: a compiler built
//! again from changed sources under the same version says the same. Its
//! bytes do. What was hashed has to be what ran, so the file's mark (its
//! length, its modified time and its changed time) is taken before the file is read and
//! again when the compiler's last answer is in; where the two differ the
//! compiler was replaced while it ran, and `warm` stops with nothing
//! installed ([`replaced`]).
//!
//! `warm` never runs the script. `cig run` never waits for a compiler:
//! what it may start, once, when the profile it keeps has settled, is
//! `cig cherry __warm` ([`warm_unasked`]), a process of its own that does what
//! is above with the compiler [`unasked`] names, asks with `--auto`, and
//! says nothing but, to a run that goes on, that its entry is kept.
//!
//! The compiler is given nothing but the text or the module, and the
//! profile after it: it is started with an empty environment, so no path
//! into the tin and no key's name reaches it. It is never left running:
//! past its time limit it is killed and reaped, and so it is when `warm`
//! stops for any other reason. Both questions are put the same way and
//! held to the same limits ([`ask`]).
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
use crate::room::{room, Room};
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
const HERE: bool = crate::native::KEEPS;

/// How long the compiler has to say what it was built for.
const VERSIONS_LIMIT: Duration = Duration::from_secs(10);

/// How long the compiler has to answer `entries`, and as long again to
/// answer `bodies` where it is asked that too.
const BODIES_LIMIT: Duration = Duration::from_secs(60);

/// The most that is kept of the answer to `--versions`.
const MOST_VERSIONS: u64 = 64 * 1024;

/// The most that is kept of what the compiler writes on standard error.
const MOST_REPORT: u64 = 1024 * 1024;

/// How long the compiler's output may take to end once the compiler has:
/// it has ended by then unless something the compiler started still
/// holds a pipe, and `warm` does not wait on that.
const STREAMS_END: Duration = Duration::from_secs(2);

/// What a reader hands over at its end, waited for as long as [`STREAMS_END`].
///
/// That time is taken in steps. A machine that has no processor to give for some seconds, or whose
/// processes are held for a moment, takes one of them away. By the clock alone the reader would
/// have had its time, without having run at all, and a good answer was lost.
fn comes<T>(from: &mpsc::Receiver<T>) -> Option<T> {
    const STEPS: u32 = 40;
    (0..STEPS).find_map(|_| from.recv_timeout(STREAMS_END / STEPS).ok())
}

/// How long `warm` waits for a lowering of the same script that another
/// process has claimed.
const CLAIM_WAIT: Duration = Duration::from_secs(3);

/// How a hint ends for a `warm` that kept nothing and changed nothing a
/// run sees.
const AS_BEFORE: &str = "runs as it did before";

/// What stands in its place where that `warm` had moved the trust to
/// another compiler before it stopped: the entry the script had, if it
/// had one, was made by the compiler trusted before, and is not used.
const UNTIL_WARMED: &str = "runs on the VM until it is warmed";

/// What a maker is hashed under, before the executable's hash.
const MAKER_PREFIX: &[u8] = b"cig native maker 1\0";

/// A test's way to shorten the two time limits, in milliseconds. It can
/// only shorten them.
const LIMIT_HOOK: &str = "CIG_INTERNAL_CHERRY_LIMIT_MS";

/// The most `warm` reads of a profile the user names: 64 MiB, the bound
/// it already puts on the script's text and on the section the compiler
/// answers with. The format sets no length of its own (a function is 10
/// bytes, an operand site 9, and a field site as long as its shapes'
/// keys), and the file is read whole into memory, hashed, and written
/// to the compiler's standard input after the text or the module, so
/// what is read has to have a bound, and this one adds no larger read
/// than `warm` makes without a profile. A whole-run profile of a script
/// is of the order of its module: a few bytes for each instruction that
/// saw something.
const MAX_PROFILE_BYTES: u64 = 64 * 1024 * 1024;

/// Which profile `cig cherry warm` is asked to compile from.
#[derive(Clone, Copy, Debug)]
pub enum Asked<'a> {
    /// The one kept for the script's module, where the `profile` setting
    /// is on and one is kept, and none otherwise: what `warm` does when
    /// nothing is said.
    Kept,
    /// The file `--profile` names.
    File(&'a Path),
    /// None, whatever is kept: `--no-profile`.
    None,
}

/// Which profile the compiler was handed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BuiltFrom {
    /// The profile kept for the script's module.
    Kept {
        /// How many bytes of it the compiler was handed.
        bytes: usize,
    },
    /// The file the user named.
    File(PathBuf),
    /// None, and why.
    None(NoProfile),
}

/// Why the compiler was handed no profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoProfile {
    /// None is kept for the script's module, and none was named.
    NotKept,
    /// The `profile` setting is off, so none was looked for.
    Off,
    /// The user said `--no-profile`.
    Refused,
    /// `warm` came to its end before it looked for one.
    NotReached,
}

impl BuiltFrom {
    /// The one line `cig cherry warm --verbose` says of the profile for
    /// `script`; `None` where no profile is kept and none was asked for
    /// or refused, which is said as it always was: with nothing.
    pub fn line(&self, script: &str) -> Option<String> {
        match self {
            BuiltFrom::Kept { bytes } => Some(format!(
                "the compiler was handed the kept profile of {script} ({bytes} bytes)"
            )),
            BuiltFrom::File(file) => Some(format!(
                "the compiler was handed the profile {}",
                file.display()
            )),
            BuiltFrom::None(NoProfile::Refused) => {
                Some("the compiler was handed no profile: --no-profile".to_string())
            }
            BuiltFrom::None(NoProfile::Off) => Some(
                "the compiler was handed no profile: profile is off (cig config profile on reads the kept one)"
                    .to_string(),
            ),
            BuiltFrom::None(NoProfile::NotKept | NoProfile::NotReached) => None,
        }
    }
}

/// What `cig cherry warm` came to when it did not fail.
#[derive(Debug)]
pub enum Warmed {
    /// An entry is installed and has been loaded once as a run would
    /// load it.
    Installed {
        /// The bodies the proof loaded: the bodies of the entry's tables
        /// (`Head::bodies`), not its rows, which count the entries' unit
        /// as well.
        bodies: usize,
        /// The typed entries the installed tables hold, one for each row
        /// of argument types (`Head::entries`), not one a function. The
        /// proof loaded the unit that holds them all. 0 for an entry of
        /// bodies alone.
        entries: usize,
        /// The functions that have a body or a typed entry, each counted
        /// once.
        functions: usize,
        /// The length of the native code.
        bytes: u64,
        /// What the compiler reported for the section that was kept: a
        /// line a function, then a total.
        report: String,
        /// Why the typed entries were not kept, when the compiler was
        /// asked for them and its bodies alone were installed: one line,
        /// for `--verbose`. `None` when the typed entries were kept, and
        /// when the compiler had none to give.
        loops_alone: Option<String>,
        /// How many other scripts' entries are no longer used, because
        /// this `warm` moved the trust to another compiler than the one
        /// that made them ([`unused_by`]). 0 where the trust did not
        /// move.
        others: u64,
        /// Which profile the compiler was handed.
        from: BuiltFrom,
        /// What the script's runs were timed at with this very code, where
        /// they were: it was compiled before.
        timing: Option<crate::pace::Standing>,
    },
    /// Nothing was installed, and any earlier entry is gone: why.
    Nothing {
        /// The rest of the line `nothing to warm in <script>:`.
        why: String,
        /// What the compiler reported, when it was asked.
        report: String,
        /// Why the typed entries were not kept, when the compiler was
        /// asked for them, gave none to keep, and then had no loop to
        /// give either: one line, for `--verbose`, as for an install.
        loops_alone: Option<String>,
        /// As for an install: the compiler is trusted before it is asked
        /// to compile, so the trust moves here too. 0 where `warm`
        /// stopped before it reached a compiler.
        others: u64,
        /// Which profile the compiler was handed, where it was asked.
        from: BuiltFrom,
    },
}

/// Why `cig cherry warm` stopped with nothing installed. Each is printed,
/// and exits, in a way of its own: `cig` does that, not this module.
#[derive(Debug)]
pub enum Stopped {
    /// The script cannot be read, or its pin cannot: what `cig run` says
    /// of it, and a usage error's exit status. So is a profile the user
    /// named that cannot be read, does not read as a profile, or is of
    /// another module than the script's (`E800`).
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
    /// Any of the above, from a `warm` that had moved the trust to
    /// another compiler before it stopped: how many other scripts'
    /// entries the compiler trusted before made, which are no longer
    /// used, and what stopped it. The trust stays moved: the compiler
    /// was accepted before it was asked to compile.
    Moved {
        /// As [`Warmed`]'s `others`.
        others: u64,
        /// What stopped it.
        stopped: Box<Stopped>,
    },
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
    /// Asked for the typed entries, it did not take its command line
    /// (exit status 2): a compiler from before the command, which
    /// answers any command it does not know that way. Only
    /// [`Ask::Entries`] comes to this.
    Unknown,
    /// Asked for the typed entries, it did not accept the script's text
    /// (exit status 3): the last line it wrote on standard error, as a
    /// terminal can be shown it, and empty when it wrote none. Only
    /// [`Ask::Entries`] comes to this.
    NotTaken(String),
    /// Asked for the bodies with a profile, it did not take its command
    /// line (exit status 2): a compiler from before `--profile`, since
    /// `bodies` and the rest of that command line are as old as the
    /// compiler. What it wrote on standard error. Only [`Ask::Bodies`]
    /// with a profile comes to this: the same status from `entries` is
    /// [`Unanswered::Unknown`], with a profile or without.
    NoProfile(String),
}

/// What the compiler is asked to compile, and so what it is handed on
/// standard input ([`ask`]), before a profile where there is one, and
/// what its answer may hold ([`accept`]).
#[derive(Clone, Copy, Debug)]
pub(crate) enum Ask<'a> {
    /// `cig-cherry entries`: the script's text, the bytes `cig` read and
    /// checked. The answer is the section a compiled program of the
    /// script would carry: its typed entries, their sites, and its
    /// bodies. Its sites are held to this text.
    Entries(&'a str),
    /// `cig-cherry bodies`: the module kept for the script. The answer
    /// is a section of bodies alone, and one with a typed entry or a
    /// site is refused.
    Bodies(&'a [u8]),
}

/// How a failure of the first question starts, so the message says
/// which of the two the compiler was asked.
const ENTRIES_ASKED: &str = "asked for the typed entries, ";

/// The machine's name on the compiler's command line.
fn machine(arch: Arch) -> &'static str {
    match arch {
        Arch::X86_64 => "x86-64",
        Arch::Aarch64 => "aarch64",
    }
}

/// The folders a compiler is looked for in when a person asks for one:
/// `PATH`'s, and after them cig's own places, the folder of the running
/// `cig` (where a run finds one by itself: [`own_places`]),
/// `$CIGSCRIPT_HOME/bin` and `~/.cigscript/bin`.
///
/// An empty entry of `PATH` (one that starts or ends with its separator,
/// or holds two in a row) names no folder: it is skipped, and never read
/// as the folder `cig` is run in, as a shell would read it.
fn asked_places() -> (Vec<PathBuf>, Vec<PathBuf>) {
    let on_path = std::env::var_os("PATH").map_or(0, |p| std::env::split_paths(&p).count());
    let mut path = crate::installer::search_dirs();
    let mut own = path.split_off(on_path);
    own.splice(0..0, beside_cig());
    path.retain(|d| !d.as_os_str().is_empty());
    (path, own)
}

/// Where the compiler is: `cig-cherry` in the first of [`asked_places`]
/// that has one. No variable names it.
pub(crate) fn compiler() -> Option<PathBuf> {
    let (path, own) = asked_places();
    path.into_iter()
        .chain(own)
        .map(|d| d.join(EXE))
        .find(|c| crate::installer::is_program(c))
}

/// The folder of the running `cig` executable.
fn beside_cig() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    exe.parent().map(Path::to_path_buf)
}

/// A compiler that may be started with nobody asking for it
/// ([`unasked`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Unasked {
    /// Where its file lies, by the name it is known under (the trust
    /// record's path, or the place it was found in): an absolute path.
    /// The record, a judging's word and the doctor's lines name it so.
    pub(crate) path: PathBuf,
    /// The path it is started by, and read by: `path`, or, where that
    /// names a link, the file the link ended at when it was checked
    /// ([`nativecache::unasked_mark`]).
    pub(crate) start: PathBuf,
    /// The file's mark as it lies there now.
    pub(crate) mark: nativecache::Mark,
    /// Its maker, where it is the compiler this cig trusts as it was
    /// accepted (the same path and the same mark); `None` for a file no
    /// `warm` has accepted, whose maker is known only once it is hashed.
    pub(crate) maker: Option<[u8; cache::MAKER_LEN]>,
}

impl Unasked {
    /// Whose judging a word about this compiler is: its maker's where it
    /// is known, and otherwise this file's, by its mark.
    pub(crate) fn by(&self) -> crate::burn::profiles::By<'_> {
        match &self.maker {
            Some(maker) => crate::burn::profiles::By::Maker(maker),
            None => crate::burn::profiles::By::Mark(&self.mark),
        }
    }
}

/// The compiler a process nobody asked for may start, and the one a run
/// looks at to learn whether there is one (decision 0009). One function
/// answers both, so the run and the process it starts cannot disagree.
///
/// 1. **The compiler this cig trusts,** where a program lies at its
///    path: a person warmed with it, or this rule found it before. Its
///    maker is known where the file has a mark the trust record has
///    seen of it. A file there with another mark is the one to ask
///    about all the same, by its mark: a run cannot hash it, and the
///    process tells the same bytes under another mark (the same
///    compiler), a compiler updated in one of cig's own places (taken),
///    and a changed file anywhere else (not started) apart
///    ([`known_unasked`]).
/// 2. **Where none is trusted, or nothing lies at its path any more,**
///    `cig-cherry` in the folder of the running `cig` executable, then in
///    `$CIGSCRIPT_HOME/bin`, then in `~/.cigscript/bin`: cig's own
///    places, where the installer puts it. Somebody who puts cig into
///    another folder takes its compiler along, and a home that never
///    trusted any would start that one.
/// 3. **Never one that only `PATH` names.** `cig cherry warm` looks
///    there ([`compiler`]): a person typed it. What a folder on `PATH`
///    holds starts nothing by itself.
///
/// In every case the file and the folder it lies in are this user's or
/// root's, and nobody else can write either
/// ([`nativecache::unasked_mark`]): a compiler another user could
/// replace is left to `cig cherry warm`. A link is followed first: what
/// is checked, and started, is the file it ends at.
///
/// No process is started to learn any of this. The cost is one read of
/// the native key's file and at most four `stat`s where no name is a
/// link, and one read of the settings.
///
/// A back end that is asked for by the name it had before is made by no
/// compiler, so there is none to ask, and no script loses its tries over a
/// setting: `cig doctor` says it.
pub(crate) fn unasked() -> Option<Unasked> {
    let compiler = unasked_from(nativecache::trusted(), own_places()).ok()?;
    let config = crate::config::Config::load();
    match config.back_end_by_its_old_name(None) {
        Some(_) => None,
        None => Some(compiler),
    }
}

/// What `cig doctor` says where a compiler is there and no process
/// nobody asked for starts it, because another user could put another in
/// its place: the path and what says so, and then what to do about it.
/// `None` where a compiler is taken, and where none is there at all.
///
/// What to do is not to open or close a folder that is not the
/// person's: where the folder is what says so (a system's shared `bin`
/// that a group may write, say), the compiler is installed where cig
/// looks first and the folder is the person's own. Only where the file
/// itself is the person's and open to others is the answer to close it.
pub(crate) fn passed_over() -> Option<(String, String)> {
    let (path, why) = unasked_from(nativecache::trusted(), own_places()).err()??;
    let found = format!(
        "{} {why}, so no run starts it: cig cherry warm <script> still does, since a person types that",
        crate::crash::tilde(&path)
    );
    let install = "install cig-cherry with ciginstaller (ciginstaller install carton), which puts it in a folder of your own where cig looks for it";
    let fix = match why {
        "can be written by anyone" | "can be written by a group that is not yours" => {
            format!("chmod go-w {}, or {install}", crate::crash::tilde(&path))
        }
        _ => format!("{install}; a folder that is not yours is left as it is"),
    };
    Some((found, fix))
}

/// cig's own places for a compiler, in the order they are looked in: the
/// folder of the running executable, `$CIGSCRIPT_HOME/bin`, and
/// `~/.cigscript/bin`. A place counts only where its path is absolute as
/// it is given: an empty or relative `CIGSCRIPT_HOME` or `HOME` would
/// name a folder under the one the run was started in, and that is not
/// cig's own.
///
/// Each place is worked out when it is come to and not before: where a
/// compiler is trusted none of them is, and where one lies beside the
/// executable the environment is not asked. (A look at the environment
/// was counted at 1,500 to 2,000 instructions in a run that asks.)
fn own_places() -> impl Iterator<Item = PathBuf> {
    fn home() -> Option<PathBuf> {
        std::env::var_os("CIGSCRIPT_HOME").map(|home| PathBuf::from(home).join("bin"))
    }
    fn user() -> Option<PathBuf> {
        std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(|home| PathBuf::from(home).join(".cigscript").join("bin"))
    }
    let places: [fn() -> Option<PathBuf>; 3] = [beside_cig, home, user];
    places
        .into_iter()
        .filter_map(|place| place())
        .filter(|place| place.is_absolute())
}

/// [`unasked`], for the compiler the native key's file names (`trusted`)
/// and cig's own `places`. `Err` where none is taken: with the first
/// compiler that is there and was passed over because another user could
/// replace it, and what says so, where there is one.
fn unasked_from(
    trusted: Option<nativecache::Trusted>,
    places: impl IntoIterator<Item = PathBuf>,
) -> Result<Unasked, Option<(PathBuf, &'static str)>> {
    use nativecache::Unstarted;
    if let Some(trusted) = trusted {
        // The trusted compiler's own path and no other, whatever cig's
        // own places hold, for as long as one is there.
        match nativecache::unasked_mark(&trusted.path) {
            Ok((mark, start)) => {
                return Ok(Unasked {
                    maker: trusted.knows(&mark).then_some(trusted.maker),
                    path: trusted.path,
                    start,
                    mark,
                })
            }
            Err(Unstarted::Others(why)) => return Err(Some((trusted.path, why))),
            Err(Unstarted::NotThere) => {}
        }
    }
    let mut passed = None;
    for place in places {
        let path = place.join(EXE);
        match nativecache::unasked_mark(&path) {
            Ok((mark, start)) => {
                return Ok(Unasked {
                    path,
                    start,
                    mark,
                    maker: None,
                })
            }
            Err(Unstarted::Others(why)) if passed.is_none() => passed = Some((path, why)),
            Err(_) => {}
        }
    }
    Err(passed)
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
    let (_, own) = asked_places();
    let own: Vec<String> = own.iter().map(|d| d.display().to_string()).collect();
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

/// [`read_most`] of a compiler's answer, for whoever waits for that: as soon
/// as what has come is whole ([`cig_native::is_whole`]) it goes to `whole`,
/// and the pipe is read on to its end. An answer that is cut short never is.
fn read_answer(
    pipe: Option<impl Read>,
    most: u64,
    whole: mpsc::Sender<Vec<u8>>,
) -> (Vec<u8>, bool, bool) {
    let Some(mut pipe) = pipe else {
        return (Vec::new(), false, false);
    };
    let mut whole = Some(whole);
    let (mut buf, mut broken) = (Vec::new(), false);
    let mut more = vec![0; 1 << 16];
    while buf.len() as u64 <= most {
        match pipe.read(&mut more) {
            Ok(0) => break,
            Ok(n) => buf.extend_from_slice(&more[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => {
                broken = true;
                break;
            }
        }
        if whole.is_some() && cig_native::is_whole(&buf) {
            let _ = whole.take().map(|whole| whole.send(buf.clone()));
        }
    }
    let over = buf.len() as u64 > most;
    if over {
        buf.truncate(most as usize);
    }
    (buf, over, broken)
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
#[cfg(all(test, unix))]
fn talk(
    compiler: &Path,
    args: &[&str],
    input: &[u8],
    limit: Duration,
    most: u64,
) -> std::io::Result<Answer> {
    let within = Within {
        wall: limit,
        cpu: None,
    };
    talk_within(compiler, args, input, within, most, None)
}

/// How long a compiler is given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Within {
    /// By the clock: past it `cig` stops the compiler itself.
    wall: Duration,
    /// By the kernel's count of the compiler's own CPU time, in seconds,
    /// where it is held to one: the limit is set on the child as soon as
    /// it is started (`RLIMIT_CPU`), so it holds whoever is still there
    /// to wait, and a compiler that is given no CPU does not run out of
    /// it.
    cpu: Option<u64>,
}

/// How long a compiler started with nobody waiting may take by the
/// clock. Once no run waits for it, it runs in the idle class: on a machine that gives an idle
/// process nothing, a minute of its own work can take far longer than a
/// minute, and that is no failure of the compiler. What bounds it is its
/// CPU time ([`Within::cpu`]); the clock only ends a compiler that does
/// nothing at all.
const UNASKED_WALL: Duration = Duration::from_secs(60 * 60);

/// The limits for one start of the compiler that `most` bounds today:
/// for `cig cherry warm`, which a person waits for, `most` by the clock
/// and no other. For a process nobody waits for (`unasked`), `most`
/// seconds of the compiler's own CPU time, and [`UNASKED_WALL`] by the
/// clock. A test's hook shortens each ([`limit`]).
fn within(most: Duration, unasked: bool) -> Within {
    match unasked {
        false => Within {
            wall: limit(most),
            cpu: None,
        },
        true => Within {
            wall: limit(UNASKED_WALL),
            cpu: Some(limit(most).as_millis().div_ceil(1000).max(1) as u64),
        },
    }
}

/// Who takes a compiler's answer as soon as it is whole.
type Soon<'a> = &'a dyn Fn(&[u8]);

/// [`talk`]'s work, within both limits. With `soon` an answer that is a
/// section goes there as soon as it is whole, while the compiler comes to
/// its end.
fn talk_within(
    compiler: &Path,
    args: &[&str],
    input: &[u8],
    within: Within,
    most: u64,
    soon: Option<Soon>,
) -> std::io::Result<Answer> {
    use wait_timeout::ChildExt;
    let (limit, begun) = (within.wall, std::time::Instant::now());
    let mut cmd = Command::new(compiler);
    cmd.args(args)
        .env_clear()
        // EXPERIMENT
        .envs(std::env::var_os("HEAP_RULE").map(|rule| ("HEAP_RULE", rule)))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let passes = |e: std::io::Error| {
        if may_pass(&e) {
            PASSES.with(|passes| passes.set(true));
        }
        e
    };
    // A compiler nobody waits for is started by a process with no console
    // on Windows, and the system would give it one of its own, with a
    // window: it is told to have none.
    #[cfg(windows)]
    if within.cpu.is_some() {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    // The kernel's limit on its CPU time: where it cannot be set on a
    // process by its id, the compiler is started within it.
    let mut start = || spawn_retry(&mut cmd);
    #[cfg(target_os = "macos")]
    let started = match within.cpu {
        Some(seconds) => crate::cli::start_within(seconds, start),
        None => start(),
    };
    // On Windows the limit is a job's. The job is made before the start,
    // so that no job means no compiler, and the compiler is put into it
    // as soon as it is there. A job that cannot be made, or be put on the
    // compiler, which is then ended, may pass.
    #[cfg(windows)]
    let started = match within.cpu {
        Some(seconds) => crate::cli::start_in_job(seconds, start).map_err(|why| match why {
            crate::cli::NotInJob::Start(why) => why,
            crate::cli::NotInJob::Job(why) => {
                PASSES.with(|passes| passes.set(true));
                why
            }
        }),
        None => start(),
    };
    #[cfg(not(any(target_os = "macos", windows)))]
    let started = start();
    let mut child = Started(started.map_err(passes)?);
    // And where it can, on the compiler as soon as it is there.
    if let Some(seconds) = within.cpu {
        crate::cli::limit_cpu(child.0.id(), seconds);
    }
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
    thread("cherry-in")
        .spawn(move || {
            if let Some(mut pipe) = stdin {
                let _ = pipe.write_all(&input);
            }
        })
        .map_err(passes)?;
    let (out_to, out_from) = mpsc::channel();
    let (whole_to, whole_from) = mpsc::channel();
    let whole_to = soon.map(|_| whole_to);
    thread("cherry-out")
        .spawn(move || {
            let _ = out_to.send(match whole_to {
                Some(whole) => read_answer(stdout, most, whole),
                None => read_most(stdout, most, false),
            });
        })
        .map_err(passes)?;
    let (err_to, err_from) = mpsc::channel();
    thread("cherry-err")
        .spawn(move || {
            let _ = err_to.send(read_most(stderr, MOST_REPORT, true));
        })
        .map_err(passes)?;
    // Where there is no whole answer the reader's end goes with the pipe's,
    // and nothing comes.
    if let (Some(soon), Ok(answer)) = (soon, whole_from.recv_timeout(limit)) {
        soon(&answer);
    }
    // Dropping `child` on any way out of here kills and reaps it.
    let status = child
        .0
        .wait_timeout(limit.saturating_sub(begun.elapsed()))?;
    if status.is_none() {
        let _ = child.0.kill();
        let _ = child.0.wait();
    }
    // Out of time, by this clock or by the kernel's count of its CPU
    // time: that may pass, where a wrong answer does not.
    if status.is_none_or(out_of_time) {
        PASSES.with(|passes| passes.set(true));
    }
    // The compiler is gone, so its pipes have ended, unless something it
    // started holds one: the readers are waited for only so long.
    let (out, err) = (comes(&out_from), comes(&err_from));
    let open = out.is_none() || err.is_none();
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
/// sentence about it. `handed` is what it was given to compile: `the
/// module`, or `the script`.
fn ended(status: ExitStatus, handed: &str) -> String {
    match status.code() {
        Some(2) => "it did not take its command line (exit status 2)".to_string(),
        Some(3) => format!("it did not accept {handed} (exit status 3)"),
        Some(4) => format!("its generator failed on {handed} (exit status 4)"),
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
    unusable_of(answer, limit, most, "the module")
}

/// [`unusable`], for a compiler that was handed `handed` to compile.
fn unusable_of(answer: &Answer, limit: Duration, most: &str, handed: &str) -> Option<String> {
    let what = match answer.status {
        _ if answer.over => format!("it answered with more than {most}"),
        None => format!("it did not answer in {} and was stopped", said_of(limit)),
        Some(status) if !status.success() => match last_line(&answer.err) {
            Some(line) => format!("{}: {line}", ended(status, handed)),
            None => ended(status, handed),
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

/// The BLAKE3 of the bytes of the file `compiler` leads to, read through
/// any link as starting it follows one. (In the small pieces that
/// `std::io::copy` takes, half of the time was the system's.)
fn hashed(compiler: &Path) -> std::io::Result<blake3::Hash> {
    let mut hasher = blake3::Hasher::new();
    hasher.update_reader(std::fs::File::open(compiler)?)?;
    Ok(hasher.finalize())
}

/// A compiler's maker: `blake3("cig native maker 1\0" ‖ executable ‖
/// said)`, with `executable` the BLAKE3 of its executable's bytes and
/// `said` the bytes of its answer to `--versions`, as it wrote them.
///
/// The executable's bytes are what a compiler is: a defect fixed in one
/// is fixed by other bytes, whatever version it then gives. Its answer is
/// in the hash because the file `cig` starts may be a launcher that never
/// changes while what it starts does: such a compiler is told apart only
/// by what it says.
pub(crate) fn maker_of(executable: &blake3::Hash, said: &[u8]) -> [u8; cache::MAKER_LEN] {
    let mut h = blake3::Hasher::new();
    h.update(MAKER_PREFIX);
    h.update(executable.as_bytes());
    h.update(said);
    *h.finalize().as_bytes()
}

/// `cig-cherry --versions`, at most 10 seconds: what it says, the
/// machines it compiles for, and the bytes of its answer as it wrote
/// them, which are part of what identifies it ([`maker_of`]).
///
/// It is told which file was started, by its mark. A compiler that is that very file says so.
/// Else it is behind a launcher, and hashes its own file for its answer, which takes ten
/// milliseconds that a run is waiting for. One from before `--file` refuses the command line, and
/// is asked without.
///
/// For a process nobody waits for (`unasked`) the ten seconds are the
/// compiler's own CPU time ([`within`]).
pub(crate) fn versions(
    compiler: &Path,
    unasked: bool,
) -> Result<(Versions, Vec<String>, Vec<u8>), Unanswered> {
    let within = within(VERSIONS_LIMIT, unasked);
    let limit = within.wall;
    let ask = |args: &[&str]| {
        talk_within(compiler, args, &[], within, MOST_VERSIONS, None)
            .map_err(Unanswered::NotStarted)
    };
    let refused = |answer: &Answer| {
        let code = answer.status.and_then(|status| status.code());
        !answer.over && code == Some(2)
    };
    let mark = nativecache::Mark::of(compiler).map(|mark| mark.written());
    let told = match &mark {
        Ok(mark) => Some(ask(&["--versions", "--file", mark])?).filter(|told| !refused(told)),
        Err(_) => None,
    };
    let answer = match told {
        Some(told) => told,
        None => ask(&["--versions"])?,
    };
    let failed = |what: String| Unanswered::Failed {
        what,
        said: answer.err.clone(),
    };
    if let Some(what) = unusable(&answer, limit, "64 KiB") {
        return Err(failed(format!("asked with `--versions`, {what}")));
    }
    let text = std::str::from_utf8(&answer.out)
        .map_err(|_| failed("its answer to `--versions` is not text".to_string()))?;
    let (versions, machines) = versions_from(text).map_err(failed)?;
    Ok((versions, machines, answer.out))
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

/// `cig-cherry entries` or `cig-cherry bodies`: write what the command
/// takes (the script's text, or the kept module), read the section (at
/// most `MAX_SECTION` bytes) and the report from standard error, wait at
/// most 60 seconds, then kill it. The section is empty when nothing was
/// compiled. The report is always asked for.
///
/// Both commands are started the same way ([`talk`]) and held to the
/// same limits: the time, the length of the answer and of the report,
/// the empty environment, and standard error kept to what a terminal
/// can be shown.
///
/// `entries` has two answers that `bodies` has not, each an exit status
/// of its own and neither a failure: [`Unanswered::Unknown`] and
/// [`Unanswered::NotTaken`]. An answer that was cut for its length is
/// said first, as everywhere: the pipe was closed on the compiler, and
/// the status it ended with after that is not its answer. Every other
/// failure of `entries` is [`Unanswered::Failed`], and says which
/// question it was.
///
/// **With `profile`,** the bytes of a profile of the module, both
/// commands gain `--profile <N>` after `--report`, N the profile's
/// length in bytes, and standard input is what it was with those bytes
/// after it: the compiler takes its last N bytes as the profile
/// (`otmof-ops/cig-compile`'s decision 0009). With `None` the command
/// line and the input are what they always were. `bodies` then has one
/// answer more, [`Unanswered::NoProfile`]: exit status 2, which from
/// that command can only be the option.
#[cfg(all(test, unix))]
pub(crate) fn ask(compiler: &Path, what: Ask<'_>, profile: Option<&[u8]>) -> Said {
    ask_as(compiler, what, profile, How::default())
}

/// Functions by their index, as a command line has them.
pub(crate) fn listed(functions: &[u32]) -> String {
    let each: Vec<String> = functions.iter().map(u32::to_string).collect();
    each.join(",")
}

/// How many functions a compiler may make at a time: as many as there are processors for this
/// process, less the one of a run that goes on meanwhile. The compiler has no way to see it, since
/// it opens no file. On one processor that's one, and so it is where there's little memory left:
/// each function that's being made takes some. Then nothing is said.
fn side_by_side(a_run_goes_on: bool, room: Room) -> usize {
    if room != Room::Many {
        return 1;
    }
    let all = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    all.saturating_sub(usize::from(a_run_goes_on)).max(1)
}

/// How a question is put, beside what it asks.
#[derive(Clone, Copy, Default)]
struct How<'a> {
    /// The command line has `--auto`: the compiler answers with a section
    /// of what pays by the profile's volumes, or with an empty one
    /// (`otmof-ops/cig-compile`'s part of decision 0009). Only a compiler
    /// whose `--versions` has the line `auto 1` is asked so ([`says`]),
    /// and only with a profile.
    auto: bool,
    /// The functions a run has a frame of while it asks, by their index in the
    /// module: each needs a way into its loops, even where its calls all go to
    /// typed entries, since that frame makes none any more. Named with `auto`
    /// alone, and only to a compiler whose `--versions` has the line
    /// `running 1`.
    running: &'a [u32],
    /// The function whose body is to be in the answer whatever pays, for a
    /// run to time it against its bytecode (decision 0023). Named with
    /// `auto` alone, and only to a compiler whose `--versions` has the line
    /// `try 1`.
    tries: Option<u32>,
    /// How many functions it may make at a time, each on a processor ([`side_by_side`]): 0 and 1
    /// are not said. Named only to a compiler whose `--versions` has the line `threads 1`. Its
    /// answer is the same with any number.
    threads: usize,
    /// Nobody waits for the answer: the compiler is held to its own CPU
    /// time ([`within`]). `cig cherry why` asks with `--auto` while a person
    /// waits, and is held to the clock as `cig cherry warm` is.
    unasked: bool,
    /// The back end that was chosen: the command line ends with its name.
    by: Option<&'a str>,
    /// Who takes the answer as soon as it is whole, where somebody waits for
    /// that ([`talk_within`]). The answer is given at the end all the same.
    soon: Option<Soon<'a>>,
}

/// [`ask`], put some way. With none said the command line is, byte for
/// byte, [`ask`]'s.
fn ask_as(compiler: &Path, what: Ask<'_>, profile: Option<&[u8]>, how: How<'_>) -> Said {
    let How {
        auto,
        running,
        tries,
        threads,
        unasked,
        by,
        soon,
    } = how;
    let running = (auto && !running.is_empty()).then(|| listed(running));
    let tries = tries.filter(|_| auto).map(|func| func.to_string());
    let threads = (threads > 1).then(|| threads.to_string());
    let Some(host) = Arch::host() else {
        return Err(Unanswered::Failed {
            what: "it has no machine to compile for here".to_string(),
            said: String::new(),
        });
    };
    let within = within(BODIES_LIMIT, unasked);
    let limit = within.wall;
    let (command, input, handed, lead) = match what {
        Ask::Entries(text) => ("entries", text.as_bytes(), "the script", ENTRIES_ASKED),
        Ask::Bodies(module) => ("bodies", module, "the module", ""),
    };
    let mut args = vec![command, "--arch", machine(host), "--report"];
    // The profile follows what the command reads, and its count on the
    // command line is all that says where it starts.
    let framed = profile.map(|profile| {
        (
            [input, profile].concat(),
            profile.len().to_string(),
            format!("{handed} with the profile"),
        )
    });
    let (input, handed) = match &framed {
        Some((joined, count, handed)) => {
            args.extend(["--profile", count.as_str()]);
            (joined.as_slice(), handed.as_str())
        }
        None => (input, handed),
    };
    if auto {
        args.push("--auto");
    }
    if let Some(running) = &running {
        args.extend(["--running", running]);
    }
    if let Some(func) = &tries {
        args.extend(["--try", func]);
    }
    if let Some(threads) = &threads {
        args.extend(["--threads", threads]);
    }
    if let Some(by) = by {
        args.extend(["--backend", by]);
    }
    let answer = talk_within(compiler, &args, input, within, cache::MAX_SECTION, soon)
        .map_err(Unanswered::NotStarted)?;
    if let (false, Some(status)) = (answer.over, answer.status) {
        match (what, status.code()) {
            (Ask::Entries(_), Some(2)) => return Err(Unanswered::Unknown),
            (Ask::Entries(_), Some(3)) => {
                return Err(Unanswered::NotTaken(
                    last_line(&answer.err).unwrap_or_default(),
                ))
            }
            (Ask::Bodies(_), Some(2)) if profile.is_some() => {
                return Err(Unanswered::NoProfile(answer.err))
            }
            _ => {}
        }
    }
    match unusable_of(&answer, limit, "64 MiB, which no entry holds", handed) {
        Some(what) => Err(Unanswered::Failed {
            what: format!("{lead}{what}"),
            said: answer.err,
        }),
        None => Ok((answer.out, answer.err)),
    }
}

/// Why a section is not taken ([`weigh`]).
#[derive(Debug, PartialEq, Eq)]
enum Refused {
    /// It reads as a section, it is for this machine, and its footer
    /// names another module than the one it is held to. Nothing more of
    /// it was looked at: what its tables say is about a module `cig`
    /// does not have.
    AnotherModule,
    /// Anything else: the sentence that says what.
    Other(String),
}

impl Refused {
    /// The sentence that says what was wrong with the section.
    fn sentence(self) -> String {
        match self {
            Refused::AnotherModule => "its section was compiled from another module".to_string(),
            Refused::Other(what) => what,
        }
    }
}

/// What is wrong with the first of `sites` that is no place in `text`,
/// the script's text the section was compiled from; `None` when every
/// site is one. A site is where native code leaves, and its span is
/// where the error raised there is shown: the line it names is printed,
/// with as many spaces before the mark as its column says.
///
/// A site is a place in the text when:
///
/// - it does not start after it ends, and it ends at or before the
///   text's last byte;
/// - its line is one the text has, counted as the lexer counts: from 1,
///   one more after each `\n`, so a text that ends with a line's end has
///   an empty line after it, where its end is;
/// - its column is on that line or one past the line's last character,
///   counted from 1 in characters, as the lexer counts.
///
/// The line and column are **not** held to be those of the span's first
/// byte, because in this language they are not always that: an
/// expression inside a string's `${...}` is lexed from the fragment's
/// first byte, so its spans count their bytes from there, while their
/// line and column are the file's. A recount would refuse a correct
/// section for a script that has one.
///
/// A span with no place (line 0, which `Span`'s default is) is taken: an
/// error there is shown on the first line, so its column is held to the
/// first line's.
///
/// The text is walked once, and only the lines the sites name are
/// counted, whatever the number of sites.
fn misplaced(text: &str, sites: &[cig_native::Site]) -> Option<String> {
    if sites.is_empty() {
        return None;
    }
    // The line an error at the site is shown on.
    let shown = |site: &cig_native::Site| site.line.max(1) as usize;
    let mut named: Vec<usize> = sites.iter().map(shown).collect();
    named.sort_unstable();
    named.dedup();
    // Each named line the text has, with its count of characters, in
    // order of line; and how many lines the text has.
    let mut counts: Vec<(usize, usize)> = Vec::with_capacity(named.len());
    let mut wanted = named.into_iter().peekable();
    let mut lines = 0usize;
    for line in text.split('\n') {
        lines += 1;
        if wanted.next_if_eq(&lines).is_some() {
            counts.push((lines, line.chars().count()));
        }
    }
    sites.iter().enumerate().find_map(|(at, site)| {
        if site.start > site.end {
            return Some(format!(
                "site {at} starts at byte {}, after its end at byte {}",
                site.start, site.end
            ));
        }
        if site.end as usize > text.len() {
            return Some(format!(
                "site {at} ends at byte {}, and the script has {}",
                site.end,
                counted(text.len(), "byte")
            ));
        }
        let found = counts
            .binary_search_by_key(&shown(site), |&(line, _)| line)
            .ok()
            .and_then(|i| counts.get(i));
        let Some(&(_, characters)) = found else {
            return Some(format!(
                "site {at} is on line {}, and the script has {}",
                site.line,
                counted(lines, "line")
            ));
        };
        if site.col as usize > characters.saturating_add(1) {
            let has = counted(characters, "character");
            return Some(match site.line {
                0 => format!(
                    "site {at} is at column {} with no line, and the first line has {has}",
                    site.col
                ),
                line => format!(
                    "site {at} is at column {} of line {line}, which has {has}",
                    site.col
                ),
            });
        }
        None
    })
}

/// `n` of a thing, with its plural where there is not exactly one.
fn counted(n: usize, one: &str) -> String {
    match n {
        1 => format!("1 {one}"),
        _ => format!("{n} {one}s"),
    }
}

/// The functions `tables` give native code: those with a body or a
/// typed entry, each counted once however many rows of argument types
/// it has entries for. The top level is one of them when it has a body,
/// as it was when a section held bodies alone.
pub(crate) fn functions_of(tables: &Tables) -> usize {
    let bodies = tables.bodies.iter().map(|body| body.func);
    let entries = tables.entries.iter().map(|entry| entry.func);
    bodies
        .chain(entries)
        .collect::<std::collections::BTreeSet<u32>>()
        .len()
}

/// A section is taken only whole, and only as an answer to the question
/// it was the answer to: `to` is what the compiler was asked. In this
/// order, and the first thing wrong is what is said:
///
/// - `Tables::parse` reads it, which holds its `VERSION` and `INTERFACE`
///   to this cig's, its entries to their order (by function, then by
///   argument types, one argument count a function, at most `MAX_ARGS`
///   arguments), every offset to an instruction's start inside the code,
///   and its sites to their form;
/// - its machine is this one;
/// - its footer names the hash of `module`, the module kept for the
///   script;
/// - as an answer to [`Ask::Bodies`], it holds no typed entry and no
///   site: the compiler was handed the module and asked for its bodies,
///   and `cig` does not rest on a compiler giving only what it was asked
///   for;
/// - its rule is `Loops`;
/// - it has an entry or a body;
/// - `cache::extents` holds: the entries' unit, when there is an entry,
///   is the code before the first body and is not empty, every entry's
///   offset is inside it, and the bodies follow in function order, their
///   offsets strictly ascending to the code's end;
/// - it has no more rows than an entry of the tin holds, the unit's row
///   counted with the bodies' (they are the rows `install` writes);
/// - every entry is for a function of the module, not the top level,
///   and takes as many arguments as that function has parameters;
/// - every body is for a function of the module;
/// - as an answer to [`Ask::Entries`], every site is a place in the text
///   the compiler was handed ([`misplaced`]): it ends inside the text,
///   on a line the text has, at a column on that line.
///
/// What it cannot hold a section to is what no reader can: that an
/// entry's offset starts a function of the entry convention that reads
/// exactly its arguments, and that a site's place is the one its
/// instruction came from. Both are the generator's to keep, as they are
/// for a compiled program.
///
/// `Ok(None)` for an empty answer to either question; `Err` is the
/// sentence that says what was wrong with it.
pub(crate) fn accept(section: &[u8], module: &[u8], to: Ask<'_>) -> Result<Option<Tables>, String> {
    weigh(section, module, to).map_err(Refused::sentence)
}

/// [`accept`], with a section for another module told apart from every
/// other refusal: an answer to `entries` that names another module is
/// the compiler's lowering differing from this cig's, which `warm`
/// answers by asking for the bodies of its own module.
fn weigh(section: &[u8], module: &[u8], to: Ask<'_>) -> Result<Option<Tables>, Refused> {
    let other = |what: String| Err(Refused::Other(what));
    if section.is_empty() {
        return Ok(None);
    }
    if section.len() as u64 > cache::MAX_SECTION {
        return other("its section is longer than an entry holds".to_string());
    }
    let reader = match cig_bytecode::Reader::open(module.to_vec()) {
        Ok(reader) => reader,
        Err(e) => return other(format!("the module it was handed does not read: {e}")),
    };
    let tables = match Tables::parse(section) {
        Ok(tables) => tables,
        Err(e) => return other(format!("what it answered is no section: {e}")),
    };
    if Arch::host() != Some(tables.arch) {
        return other("its code is for another machine".to_string());
    }
    if tables.module != reader.hash() {
        return Err(Refused::AnotherModule);
    }
    // Asked for the bodies, the compiler gives bodies and nothing else:
    // typed entries are compiled from the script's text, which this
    // question did not hand it, and a site is a typed entry's.
    if let Ask::Bodies(_) = to {
        let alone = "and it was asked for the bodies alone";
        match tables.entries.len() {
            0 => {}
            1 => return other(format!("its section holds 1 typed entry, {alone}")),
            n => return other(format!("its section holds {n} typed entries, {alone}")),
        }
        if !tables.sites.is_empty() {
            return other(format!(
                "its section holds {}, {alone}",
                counted(tables.sites.len(), "site")
            ));
        }
    }
    if tables.rule != Rule::Loops {
        return other(format!(
            "its bodies are under the rule {:?}, and the tin holds the plan's (Loops)",
            tables.rule
        ));
    }
    if tables.entries.is_empty() && tables.bodies.is_empty() {
        return other(
            "its section holds no body: a compiler with nothing to give answers nothing"
                .to_string(),
        );
    }
    // The rows `install` would write: the count that is held to what an
    // entry holds is theirs, the unit's row with the bodies'.
    let rows = match cache::extents(&tables) {
        Ok(rows) => rows.len(),
        Err(e) => return other(format!("its section is not one an entry holds: {e}")),
    };
    if rows > cache::MAX_ROWS as usize {
        return other(match tables.entries.is_empty() {
            true => format!(
                "its section holds {} bodies, and an entry of the tin holds {} at the most",
                tables.bodies.len(),
                cache::MAX_ROWS
            ),
            false => format!(
                "its section holds the entries' unit and {} bodies, and an entry of the tin holds {} rows at the most",
                tables.bodies.len(),
                cache::MAX_ROWS
            ),
        });
    }
    let functions = reader.len();
    for (at, entry) in tables.entries.iter().enumerate() {
        if entry.func == 0 {
            return other(format!(
                "entry {at} is for the top level, which nothing calls"
            ));
        }
        if entry.func as usize >= functions {
            return other(format!(
                "entry {at} is for function {}, and the module has {functions}",
                entry.func
            ));
        }
        let parameters = match reader.head(entry.func) {
            Ok(head) => usize::from(head.arity),
            Err(e) => {
                return other(format!(
                    "entry {at} is for function {}, which does not read: {e}",
                    entry.func
                ))
            }
        };
        if entry.args.len() != parameters {
            return other(format!(
                "entry {at} takes {}, and function {} has {}",
                counted(entry.args.len(), "argument"),
                entry.func,
                counted(parameters, "parameter")
            ));
        }
    }
    if let Some((at, body)) = tables
        .bodies
        .iter()
        .enumerate()
        .find(|(_, b)| b.func as usize >= functions)
    {
        return other(format!(
            "body {at} is for function {}, and the module has {functions}",
            body.func
        ));
    }
    // Each site a place in the text the compiler was handed.
    if let Ask::Entries(text) = to {
        if let Some(what) = misplaced(text, &tables.sites) {
            return other(what);
        }
    }
    Ok(Some(tables))
}

/// What a run does with the entry of `module` (the kept module's bytes),
/// short of calling into it, and for all of its code where a run loads
/// only what it uses (a body its function enters, and the entries' unit
/// at the first call that could use a typed entry): the module opened as
/// `cig run` opens it, `find`, `Found::head`, the unit, where the entry
/// has one, and every body read back against the MAC of its row, then
/// the load, twice over: the loader's own answer ([`loads`]), which
/// loads the unit and every body and is the one place a refusal by the
/// system shows, and then the run's door (`offer_native`, `load_native`)
/// on a second `find` and head, which loads them again and holds each
/// body to its function's instructions. On any failure the entry is
/// removed, and where that fails too the error says so.
///
/// The bodies that were loaded: the entry's bodies (`Head::bodies`), not
/// its rows. An entry of typed entries alone proves with 0.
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
/// holds: its tables held to the module, and then the entries' unit,
/// where the tables hold an entry, and every body, each read, checked,
/// sealed, mapped and made callable by the function a run's load calls
/// ([`crate::native::Lazy::unit`], [`crate::native::Lazy::load`]), and
/// let go. The unit is first, as it is first in the code. The first of
/// them that does not load is the answer, with nothing of the VM between
/// the loader and the caller. `Program::load_native` gives the same
/// answer for an entry's code; this is asked first because it is the
/// loader's alone, and it is where a test puts a refusal in.
fn loads(
    head: nativecache::Head,
    hash: &[u8; 32],
    reader: &cig_bytecode::Reader,
) -> Result<(), Unused> {
    let arity = |i: u32| reader.head(i).ok().map(|h| h.arity as usize);
    match crate::native::Source::cached(head).load(hash, arity)? {
        crate::native::Loaded::Entry(lazy) => {
            if !lazy.tables().entries.is_empty() {
                lazy.unit().map(|_| ())?;
            }
            let mut bodies = lazy.tables().bodies.iter().enumerate();
            bodies.try_for_each(|(index, body)| lazy.load(index, body.func).map(|_| ()))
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
    // The head covers the header, the rows and the tables; the entries'
    // unit and each body are under the MAC of their own row. A unit or a
    // body that does not read back is the tin's or the disk's, and is
    // told here, before the loader is asked: what the loader then
    // refuses is the loader's to say.
    let unread = || gone("the entry does not read back with its MACs".into());
    let head = found()?.head().ok_or_else(unread)?;
    let bodies = head.bodies();
    if head.entries() != 0 && head.unit().is_none() {
        return Err(unread());
    }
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
    // instruction of it, and the entry's code loads again, each body
    // against its function.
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
///   the load can tell, or a unit the loader does not arm) is the
///   compiler's answer being one this cig does not run: `E2382`, with
///   what the load said;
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
            // For `--verbose`: which way in the system refused.
            match crate::native::loader(false) {
                Some(loader) => format!("this cig's loader on this system is {}", loader.said),
                None => String::new(),
            },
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
            format!("{kept}, and {name} {AS_BEFORE}; cig explain E2382 says how to report it"),
            script,
        ),
        said,
    )
}

/// `E2382`, for a compiler whose file was not, when its last answer was
/// in, the file `cig` read before it started it: its length or its
/// modified time changed, or it is gone. What answered may not be what
/// was hashed, so the answer is no known compiler's and nothing of it is
/// kept. The compiler `cig` read stays the one this cig trusts, and
/// where a file lies at its path now it has another mark, so no entry
/// is used until a `warm` accepts the compiler that is there.
fn replaced(compiler: &Path, script: &Path) -> Stopped {
    let name = script.display();
    Stopped::Failed(
        coded(
            "E2382",
            format!(
                "{} was replaced while it ran on {name}: its file is not the one cig read before it started it",
                compiler.display()
            ),
            format!(
                "cig cherry warm {name} again, once the compiler is in place; nothing of its answer is kept, and no native code is used while the file there is one no warm has accepted"
            ),
            compiler,
        ),
        String::new(),
    )
}

/// What a `warm` stopped with, told as it is for one that had already
/// accepted its compiler. Where that moved the trust away from another
/// compiler (`before`), the stop is a [`Stopped::Moved`]: it carries the
/// count of other scripts whose entries are no longer used, and a hint
/// that said the script [`AS_BEFORE`] says [`UNTIL_WARMED`], since an
/// entry the script had is one of those. Where the trust did not move,
/// the stop is as it came: nothing a run sees has changed.
fn after_the_move(
    stopped: Stopped,
    before: Option<[u8; cache::MAKER_LEN]>,
    others: u64,
) -> Stopped {
    if before.is_none() {
        return stopped;
    }
    let stopped = match stopped {
        Stopped::Failed(mut diagnostic, said) => {
            diagnostic.hint = diagnostic
                .hint
                .map(|hint| hint.replace(AS_BEFORE, UNTIL_WARMED));
            Stopped::Failed(diagnostic, said)
        }
        other => other,
    };
    Stopped::Moved {
        others,
        stopped: Box::new(stopped),
    }
}

/// The plain line for an entry that was installed and did not read back
/// because another `cig cherry warm` trusted another compiler while this
/// one ran: the record names that one now, so the entry this one made is
/// another maker's from its first moment. Its MACs are right; it is the
/// trust that moved under it.
fn overtaken(why: &Unproved, script: &Path) -> Stopped {
    let name = script.display();
    let gone = match &why.left {
        None => "it was removed".to_string(),
        Some(e) => format!("its entry could not be removed ({e}), and no run uses it"),
    };
    Stopped::Tin(format!(
        "another cig cherry warm trusted another compiler while this one ran, so the native code this one kept for {name} is not used, and {gone}; cig cherry warm {name} again"
    ))
}

/// How many other scripts' entries a `warm` of the module `hash` left
/// unused by moving the trust: those the compiler trusted before
/// (`before`) made, the entry of this module left out, which this `warm`
/// replaces or removes. 0 where the trust did not move (`None`): from no
/// compiler to one, or to the same maker again.
fn unused_by(before: Option<[u8; cache::MAKER_LEN]>, hash: &[u8; 32]) -> u64 {
    before.map_or(0, |before| nativecache::entries_of(&before, hash))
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

/// `E2382`, for a compiler that does not take `--profile`: asked for the
/// bodies of the kept module with a profile after it, it refused its
/// command line (exit status 2), and that command line holds nothing
/// else a compiler built for this cig does not know. The message says
/// that, and not that the compiler failed on the script: with no
/// profile the same compiler warms it. `said` is what it wrote on
/// standard error, whose last line the message carries.
fn takes_no_profile(compiler: &Path, said: String, script: &Path) -> Stopped {
    let name = script.display();
    let line = match last_line(&said) {
        Some(line) => format!(": {line}"),
        None => String::new(),
    };
    Stopped::Failed(
        coded(
            "E2382",
            format!(
                "{} takes no profile: asked for the bodies of {name} with `--profile`, it did not take its command line (exit status 2){line}",
                compiler.display()
            ),
            format!(
                "put the cig-cherry that takes `--profile` in its place, or warm {name} without `--profile`; nothing was compiled, and {name} {AS_BEFORE}"
            ),
            compiler,
        ),
        said,
    )
}

/// A profile the user named for `warm`: read whole, and read as a
/// profile.
struct Named<'a> {
    /// The file it was read from, as the user named it.
    file: &'a Path,
    /// The profile the file's bytes read as. What a compiler is handed
    /// of it is known once the compiler is ([`Named::handed`]).
    profile: cig_native::profile::Profile,
    /// The file's own bytes: what is handed over where nothing of the
    /// profile is cut, which is so for every file `cig __feedback
    /// --profile` wrote.
    bytes: Vec<u8>,
}

/// A refusal of the profile the user named: a usage error (`E800`),
/// about the file.
fn profile_refused(file: &Path, message: String, hint: String) -> Stopped {
    Stopped::Usage(
        crate::diagnostics::usage(message)
            .code("E800")
            .with_subject(file.display().to_string())
            .with_hint(hint),
    )
}

/// The profile in `file`, for a `warm` of `script`: the file read whole,
/// at most [`MAX_PROFILE_BYTES`] of it, and read by
/// [`Profile::from_bytes`], which takes nothing in it on trust and
/// refuses whatever is not a profile's one encoding. A file that cannot
/// be read, is longer than that, or does not read as a profile stops
/// `warm`, with the file's name and the reason.
///
/// Only a regular file is read. A FIFO with no writer would hold `open`
/// with nothing to say, and a device can be read without end, so on Unix
/// the file is opened without waiting for a writer and the kind of what
/// was opened is checked before a byte is read.
///
/// [`Profile::from_bytes`]: cig_native::profile::Profile::from_bytes
fn named<'a>(file: &'a Path, script: &Path) -> Result<Named<'a>, Stopped> {
    let name = file.display();
    let cannot = |reason: String, hint: &str| {
        profile_refused(
            file,
            format!("cannot read the profile {name}: {reason}"),
            hint.to_string(),
        )
    };
    let unread = |e: std::io::Error| {
        let hint = match e.kind() {
            std::io::ErrorKind::NotFound => {
                "check the path; `--profile` names a file, resolved against the current directory"
            }
            std::io::ErrorKind::PermissionDenied => "chmod +r the file, or run as its owner",
            _ => "the operating system's reason is in the message",
        };
        cannot(e.to_string(), hint)
    };
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let opened = options.open(file).map_err(unread)?;
    if !opened.metadata().map_err(unread)?.file_type().is_file() {
        return Err(cannot(
            "it is not a regular file, and a profile is read from one".to_string(),
            "write the profile to a file and name that: `cig __feedback --profile <FILE> <script>` writes one",
        ));
    }
    let mut bytes = Vec::new();
    opened
        .take(MAX_PROFILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(unread)?;
    if bytes.len() as u64 > MAX_PROFILE_BYTES {
        return Err(cannot(
            "it is larger than 64 MiB, which is the most `cig cherry warm` reads of one".to_string(),
            "a profile of one module is far smaller: check that the path names the profile `cig __feedback --profile` wrote",
        ));
    }
    let profile = cig_native::profile::Profile::from_bytes(&bytes).map_err(|refused| {
        profile_refused(
            file,
            format!("{name} is not a profile: {refused}"),
            format!(
                "`cig __feedback --profile <FILE> {0}` writes one from a run of the script; nothing was compiled, and {0} runs as it did before",
                script.display()
            ),
        )
    })?;
    Ok(Named {
        file,
        profile,
        bytes,
    })
}

impl Named<'_> {
    /// What the compiler whose maker is `maker` is handed of the named
    /// profile, as it is handed a kept one (`burn::profiles::handed`):
    /// with no judging and no maker's name, and with no mark but its
    /// own. A file `cig __feedback --profile` wrote holds none of the
    /// three, and is handed over byte for byte, with the hash of the
    /// file's bytes.
    fn handed(&self, maker: &[u8; cache::MAKER_LEN]) -> crate::burn::profiles::Handed {
        crate::burn::profiles::handed(&self.profile, maker).unwrap_or_else(|| {
            // Not reached: bytes that read as a profile are written
            // back, so the file's own are what it is.
            crate::burn::profiles::Handed {
                hash: *blake3::hash(&self.bytes).as_bytes(),
                bytes: self.bytes.clone(),
            }
        })
    }

    /// Hold the profile to the module `warm` compiles for `script`, the
    /// one whose hash is `module` and that the entry is keyed by: a
    /// function's index and a site's pc mean nothing for any other. A
    /// profile of another module stops `warm`, with both hashes.
    fn held_to(&self, module: &[u8; 32], script: &Path) -> Result<(), Stopped> {
        if self.profile.module == *module {
            return Ok(());
        }
        let name = script.display();
        Err(profile_refused(
            self.file,
            format!(
                "{} is a profile of another module: it names {}, and the module of {name} is {}",
                self.file.display(),
                hex::encode(self.profile.module),
                hex::encode(module)
            ),
            format!(
                "a profile is of one module, and any change to a script's text makes another: write it again from a run of {name} as it is now; nothing was compiled, and {name} runs as it did before"
            ),
        ))
    }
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
/// and clearing of the first-sighting mark, in this process, of the text
/// this process read), and read it back by the key `cig run` looks it up
/// by.
fn keep(script: &crate::script::ScriptText) -> Result<Kept, Stopped> {
    use sha2::{Digest, Sha256};
    let key = modcache::key_for(&hex::encode(Sha256::digest(script.text().as_bytes())));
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
    let name = script.path().display();
    Err(Stopped::Tin(match modcache::problem() {
        Some(problem) => format!("no module of {name} is kept in the tin: {problem}"),
        None => format!(
            "no module of {name} could be kept in the tin: another lowering of it holds its claim, or the tin cannot be written; nothing was warmed"
        ),
    }))
}

/// `cig cherry warm`: all of it, with nothing printed. `profile` says
/// which profile of the script's module the compiler is handed after the
/// text or the module, and whose hash the entry records: the one kept
/// for the module ([`Asked::Kept`]), a file the user named
/// ([`Asked::File`]), or none ([`Asked::None`]). Where none is handed,
/// for whichever reason, everything is as it was before there was a
/// profile, and the entry says it was built from none.
///
/// `by` names the back end of the compiler's that makes the machine code
/// (`--backend`). Without one the `backend` setting does, and without that
/// the compiler takes its own.
pub fn warm(script: &Path, profile: Asked<'_>, by: Option<&str>) -> Result<Warmed, Stopped> {
    let config = crate::config::Config::load();
    if let Some(renamed) = config.back_end_by_its_old_name(by) {
        return Err(Stopped::Usage(renamed));
    }
    let set = config.backend();
    let by = by.or(set.as_deref()).filter(|by| *by != "auto");
    warm_as(script, profile, by, crate::program::privileged())
}

/// A script as a warming reads it ([`checked`], [`read_once`]).
enum Checked {
    /// Its text, read once: what was read, and the text.
    Script {
        held: crate::script::ScriptText,
        source: String,
    },
    /// Nothing of it is warmed, and that is no failure: why.
    Nothing(String),
}

/// The one read of a script for a warming by hand, and its check: the text
/// that is checked is the text whose module is found. What [`read_once`]
/// refuses is refused, and a script that does not parse or check stops
/// with what `cig run` says of it.
fn checked(script: &Path) -> Result<Checked, Stopped> {
    let read = read_once(script)?;
    let Checked::Script { source, .. } = &read else {
        return Ok(read);
    };
    // Checked before anything is kept or started: the compiler is never
    // handed the module of a script `cig run` would refuse.
    let unchecked = |errors, parsed| Stopped::Unchecked {
        source: source.clone(),
        errors,
        parsed,
    };
    let program = crate::syntax::parse(source).map_err(|e| unchecked(vec![e], false))?;
    let checked = crate::check::check(&program, &[]);
    if !checked.ok() {
        return Err(unchecked(checked.errors, true));
    }
    Ok(read)
}

/// The one read of a script for a warming, by hand or unasked. A stream is
/// refused, and a folder and a script pinned to another cig have nothing
/// to warm.
fn read_once(script: &Path) -> Result<Checked, Stopped> {
    // A device, a pipe or a process substitution is read once: native
    // code kept for its text is found again only by a run that is given
    // the same text, and no later run can be told to read this one. It is
    // refused, and asked of the path before the open: a named pipe nobody
    // writes to would never open.
    let stream = || {
        Stopped::Usage(crate::script::stream_refusal(
            script,
            "cig cherry warm keeps native code for the later runs of a script",
            "no later run could read it again",
            "save the script to a file and warm that",
        ))
    };
    match std::fs::metadata(script) {
        Ok(meta) if meta.file_type().is_dir() => {
            return Ok(Checked::Nothing(
                "it is not a regular file, and no module is kept for one".to_string(),
            ))
        }
        Ok(meta) if !meta.file_type().is_file() => return Err(stream()),
        Ok(_) => {}
        Err(e) => return Err(unread(script, &e)),
    }
    // The one read of the script: the text that is checked is the text
    // whose module is kept.
    let held = crate::script::ScriptText::read(script).map_err(|e| unread(script, &e))?;
    if held.once() {
        return Err(stream());
    }
    let source = held.text().to_string();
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
            return Ok(Checked::Nothing(format!(
                "it is pinned to cig {}; warm it with that cig",
                pin.constraint
            )));
        }
    }
    Ok(Checked::Script { held, source })
}

/// Which compiler a file is, once it has said what it was built for
/// ([`known`]).
struct Known {
    /// The file's mark, taken before its bytes were read.
    seen: nativecache::Mark,
    /// What it says of itself.
    theirs: Versions,
    /// Its maker ([`maker_of`]).
    maker: [u8; cache::MAKER_LEN],
    /// Its answer to `--versions` has the line `auto 1`: it takes
    /// `--auto`, and answers with what pays by the profile's volumes.
    auto: bool,
    /// And the line `running 1`: it takes `--running`.
    running: bool,
    /// And the line `try 1`: it takes `--try`.
    tries: bool,
    /// And the line `threads 1`: it takes `--threads`.
    threads: bool,
    /// The back end that was chosen ([`by_name`]); `None` is the one the
    /// compiler takes by itself.
    by: Option<String>,
    /// What its file hashed to and what it answered, for the trust
    /// record to keep beside the maker.
    stored: nativecache::Stored,
}

/// The back ends a compiler lists in its answer to `--versions`, a line
/// `backend <name> <generator>` each: its name, and the generator an entry
/// made by it names. A line that is not one an entry's header can hold is
/// passed over, and a compiler from before there was a choice has none.
fn back_ends(said: &[u8]) -> Vec<(String, String)> {
    let text = String::from_utf8_lossy(said);
    let one = |line: &str| {
        let mut words = line.split_whitespace();
        match (words.next(), words.next(), words.next(), words.next()) {
            (Some("backend"), Some(name), Some(generator), None)
                if crate::config::is_name(name) && generator.len() <= cache::GENERATOR_LEN =>
            {
                Some((name.to_string(), generator.to_string()))
            }
            _ => None,
        }
    };
    text.lines().filter_map(one).collect()
}

/// The compiler with the back end of that name chosen: what it makes from
/// here on is made by that one, and names its generator. `Err` where it has
/// none of that name.
fn by_name(
    mut known: Known,
    name: Option<&str>,
    compiler: &Path,
    script: &Path,
) -> Result<Known, Stopped> {
    let Some(name) = name else {
        return Ok(known);
    };
    let all = back_ends(&known.stored.said);
    match all.iter().find(|(own, _)| own == name) {
        Some((_, generator)) => {
            known.theirs.generator.clone_from(generator);
            known.by = Some(name.to_string());
            Ok(known)
        }
        None => {
            let has = match &all[..] {
                [] => "it lists none, so it is from before there was a choice".to_string(),
                all => {
                    let names: Vec<&str> = all.iter().map(|(name, _)| name.as_str()).collect();
                    format!("it has {}", names.join(" and "))
                }
            };
            Err(Stopped::Tin(format!(
                "{} has no back end `{}`: {has}; nothing was compiled, and {} runs as it did before",
                compiler.display(),
                quoted(name),
                script.display()
            )))
        }
    }
}

/// The answer to `--versions` has the line `<option> 1`, whatever else it
/// has. A compiler says with it that `entries` and `bodies` take that option;
/// one that says another number there speaks of another than this cig asks
/// with.
fn says(said: &[u8], option: &str) -> bool {
    String::from_utf8_lossy(said).lines().any(|line| {
        let mut words = line.split_whitespace();
        (words.next(), words.next(), words.next()) == (Some(option), Some("1"), None)
    })
}

/// Which compiler the file at `compiler` is, for a warming of `script`
/// that a person typed: its file's mark first, then its bytes, then what
/// it was built for, before anything is compiled. One built for another
/// cig, or one that does not say, stops here (`E2384`). The mark is
/// taken again when the compiler's last answer is in ([`answered`]), and
/// what was hashed is what ran only where the two agree.
///
/// The compiler this cig trusts already is told by its mark alone, where
/// that says all there is to know ([`as_it_was`]): the hash and the question
/// were 100 of the 108 million cycles of warming `fib` again.
fn known(compiler: &Path, script: &Path) -> Result<Known, Stopped> {
    if let Some(known) = as_it_was(compiler, script) {
        return Ok(known);
    }
    let (seen, executable) = hashed_at(compiler, script)?;
    let (theirs, machines, said) = asked_what_it_is(compiler, script, false)?;
    known_as(
        compiler,
        script,
        seen,
        *executable.as_bytes(),
        said,
        theirs,
        &machines,
    )
}

/// The compiler this cig trusts, where its file is as the last `warm` found
/// it and is this cig's: which it is, with no byte read and nothing started.
///
/// Only for a file that is the compiler itself, which it says in its answer:
/// `image` there is `started`, or it is the hash of the file that answered, and
/// that is the hash of the file that was started. A launcher's bytes and mark stay
/// while what it starts is replaced, so what it starts names another file, and it is
/// asked every time.
fn as_it_was(compiler: &Path, script: &Path) -> Option<Known> {
    let at = std::path::absolute(compiler).ok()?;
    let trusted = nativecache::trusted().filter(|trusted| trusted.path == at)?;
    let mark = nativecache::Mark::of(compiler).ok()?;
    let stored = trusted.kept().filter(|_| trusted.knows(&mark))?;
    let own = blake3::Hash::from_bytes(stored.exe).to_hex();
    let said = std::str::from_utf8(&stored.said).ok()?;
    said.lines()
        .filter_map(|line| line.strip_prefix("image "))
        .any(|image| image == own.as_str() || image == "started")
        .then(|| known_from(compiler, script, mark, stored))??
        .ok()
}

/// The mark of the file at `compiler`, and then the hash of its bytes.
fn hashed_at(compiler: &Path, script: &Path) -> Result<(nativecache::Mark, blake3::Hash), Stopped> {
    let unread = |e: std::io::Error| {
        Stopped::Tin(format!(
            "cannot read {} to tell which compiler it is: {e}; nothing was compiled, and {} runs as it did before",
            compiler.display(),
            script.display()
        ))
    };
    let seen = nativecache::Mark::of(compiler).map_err(unread)?;
    let executable = hashed(compiler).map_err(unread)?;
    Ok((seen, executable))
}

/// The compiler's answer to `--versions`, as [`versions`] reads it, with
/// what it comes to for a warming where there is none to use.
fn asked_what_it_is(
    compiler: &Path,
    script: &Path,
    unasked: bool,
) -> Result<(Versions, Vec<String>, Vec<u8>), Stopped> {
    let not_started = |e: std::io::Error| Stopped::Missing(missing(Some((compiler, &e))));
    versions(compiler, unasked).map_err(|e| match e {
        Unanswered::NotStarted(e) => not_started(e),
        Unanswered::Failed { what, said } => {
            built_for_another(compiler, false, &what, said, script)
        }
        // The answers only a question with something to compile has:
        // `versions` gives none of them.
        Unanswered::Unknown | Unanswered::NotTaken(_) | Unanswered::NoProfile(_) => {
            built_for_another(
                compiler,
                false,
                "asked with `--versions`, it gave no answer to use",
                String::new(),
                script,
            )
        }
    })
}

/// A compiler whose file has the mark `seen`, hashed to `exe` and
/// answered `said` (read as `theirs`, for `machines`): which it is,
/// where it is this cig's.
fn known_as(
    compiler: &Path,
    script: &Path,
    seen: nativecache::Mark,
    exe: [u8; 32],
    said: Vec<u8>,
    theirs: Versions,
    machines: &[String],
) -> Result<Known, Stopped> {
    if let Some(what) = another_cigs(&theirs, machines) {
        return Err(built_for_another(
            compiler,
            true,
            &what,
            String::new(),
            script,
        ));
    }
    Ok(Known {
        seen,
        maker: maker_of(&blake3::Hash::from_bytes(exe), &said),
        auto: says(&said, "auto"),
        running: says(&said, "running"),
        tries: says(&said, "try"),
        threads: says(&said, "threads"),
        by: None,
        theirs,
        stored: nativecache::Stored { exe, said },
    })
}

/// [`known_as`], from what the trust record keeps of the compiler it
/// trusts: no byte of the file is read and nothing is started. `None`
/// where what is kept does not read as an answer.
fn known_from(
    compiler: &Path,
    script: &Path,
    seen: nativecache::Mark,
    stored: &nativecache::Stored,
) -> Option<Result<Known, Stopped>> {
    let text = std::str::from_utf8(&stored.said).ok()?;
    let (theirs, machines) = versions_from(text).ok()?;
    let (exe, said) = (stored.exe, stored.said.clone());
    Some(known_as(
        compiler, script, seen, exe, said, theirs, &machines,
    ))
}

/// `path` lies in one of cig's own places for a compiler
/// ([`own_places`]): the folder it is named in is one of them.
fn own_place(path: &Path) -> bool {
    path.parent()
        .is_some_and(|folder| own_places().any(|place| place == folder))
}

/// Which compiler the file is that a process nobody asked for may start
/// ([`unasked`]), with as little read and started as tells it:
///
/// - **The trusted compiler under a mark the record knows,** with what
///   it hashed to and answered kept beside the maker and hashing to it:
///   that is what it is. The file is not hashed and `--versions` is not
///   asked (a compiler of 19 MB was counted at 116 million instructions
///   for the two).
/// - **A mark the record does not know at the trusted path:** the file
///   is hashed, once. The same bytes are the same compiler under another
///   mark (a home two machines share, a backup that links the file), and
///   nothing is started to learn more. Other bytes are another compiler:
///   in one of cig's own places that is the compiler updated, and it is
///   asked what it is; anywhere else it is a file a person has not
///   warmed with, and it is not started at all.
/// - **No compiler trusted,** or nothing kept to tell by: hashed and
///   asked, as `cig cherry warm` does. Where none is trusted both at once.
///
/// **What the record keeps never refuses a compiler in one of cig's own
/// places.** The file there may be a launcher (the installer's
/// `bin/cig-cherry` is one): its bytes and its mark stay while `cig` and
/// the compiler behind it are updated, and the kept answer is then what
/// it said to the cig before this one. Such a compiler is asked again.
/// One that says the same has its verdict, once for a kept profile.
///
/// The mark is the one the run saw ([`Unasked::mark`]): a file put there
/// between the look and the hash is one nobody looked at, and stops the
/// look as a compiler replaced while it ran does.
///
/// **A compiler that has said that it is this cig's can be asked for code at once,** while its file
/// is still being hashed: `fits` is called with its answer then. What the hash adds is the name
/// that its code is kept under.
fn known_unasked(
    compiler: &Unasked,
    script: &Path,
    fits: impl FnOnce(&[u8]),
) -> Result<Known, Stopped> {
    // `at` is the compiler's name, which the record and every message
    // use; `start` is the file that name led to when it was checked,
    // which is what is read and started.
    let (at, start) = (compiler.path.as_path(), compiler.start.as_path());
    let trusted = nativecache::trusted().filter(|trusted| trusted.path == at);
    let remembered = |stored: &nativecache::Stored| {
        known_from(at, script, compiler.mark, stored)
            .filter(|known| known.is_ok() || !own_place(at))
    };
    if let Some(trusted) = trusted.as_ref().filter(|t| t.knows(&compiler.mark)) {
        if let Some(known) = trusted.kept().and_then(remembered) {
            return known;
        }
    }
    // With no compiler trusted yet, nothing that the hash can say decides whether this one is
    // asked. The hash takes ten milliseconds, and a run is waiting: so the two go side by side.
    // The file is looked at first.
    if trusted.is_none() && nativecache::Mark::of(start).is_ok_and(|now| now == compiler.mark) {
        let (hashed, asked) = std::thread::scope(|scope| {
            let hashed = scope.spawn(|| hashed_at(start, script));
            let asked = asked_what_it_is(start, script, true);
            if let Ok((theirs, machines, said)) = &asked {
                if another_cigs(theirs, machines).is_none() {
                    fits(said);
                }
            }
            (hashed.join(), asked)
        });
        let (seen, executable) = match hashed {
            Ok(hashed) => hashed?,
            Err(panic) => std::panic::resume_unwind(panic),
        };
        if seen != compiler.mark {
            return Err(replaced(at, script));
        }
        let (theirs, machines, said) = asked?;
        return known_as(
            at,
            script,
            seen,
            *executable.as_bytes(),
            said,
            theirs,
            &machines,
        );
    }
    let (seen, executable) = hashed_at(start, script)?;
    if seen != compiler.mark {
        return Err(replaced(at, script));
    }
    if let Some(trusted) = trusted.as_ref().filter(|t| !t.knows(&seen)) {
        match trusted.kept() {
            Some(stored) if stored.exe == *executable.as_bytes() => {
                if let Some(known) = remembered(stored) {
                    return known;
                }
            }
            _ if !own_place(at) => {
                return Err(Stopped::Tin(format!(
                    "{} changed since you warmed with it, and it lies in none of cig's own folders, so no run starts it: cig cherry warm {} takes it as it is now",
                    at.display(),
                    script.display()
                )))
            }
            _ => {}
        }
    }
    let (theirs, machines, said) = asked_what_it_is(start, script, true)?;
    known_as(
        at,
        script,
        seen,
        *executable.as_bytes(),
        said,
        theirs,
        &machines,
    )
}

/// What a compiler says to a question: a section of machine code and its report.
type Said = Result<(Vec<u8>, String), Unanswered>;

/// What an empty answer does to an entry that is there for the module.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Earlier {
    /// It is removed: the plan compiles none of the script, and a person
    /// asked.
    Goes,
    /// It stays, whoever made it.
    Stays,
}

/// What a compiler that has said which it is gets asked, and what is
/// done with its answer ([`answered`]).
struct Question<'a> {
    compiler: &'a Path,
    script: &'a Path,
    /// The script's text as it was read and checked.
    source: &'a str,
    /// The module kept for that text, and its hash.
    module: &'a [u8],
    hash: &'a [u8; 32],
    known: &'a Known,
    /// The profile's bytes the compiler is handed, where it is handed
    /// one, and their hash for the entry ([`cache::NO_PROFILE`] for
    /// none).
    handed: Option<&'a [u8]>,
    built_from: [u8; cache::PROFILE_LEN],
    /// Ask with `--auto`: the compiler answers with what pays by the
    /// profile's volumes, or with nothing.
    auto: bool,
    /// [`How::running`].
    running: &'a [u32],
    /// [`How::tries`]. Where the answer has that function's body, and no
    /// typed entry of it, the entry that is kept says that the body is
    /// there to be tried.
    tries: Option<u32>,
    earlier: Earlier,
    /// Told when the entry is kept, where a run waits for it. That is as soon
    /// as the answer is whole then: how the compiler ends is looked at
    /// behind it.
    tells: Option<&'a dyn Fn()>,
    /// The memory there was, by the one look at it before anything is asked.
    room: Room,
    /// The question about the typed entries, where it was put already.
    early: Option<&'a Early>,
}

/// What became of a compiler's answer.
enum Answered {
    /// An entry is installed and has been loaded once as a run would
    /// load it: the fields of [`Warmed::Installed`] of the same names.
    Installed {
        bodies: usize,
        entries: usize,
        functions: usize,
        bytes: u64,
        report: String,
        loops_alone: Option<String>,
    },
    /// The compiler answered with nothing to keep, and nothing was
    /// installed. An entry that was there is gone or stays, as the
    /// question said ([`Earlier`]).
    Empty {
        report: String,
        loops_alone: Option<String>,
    },
}

/// Ask a compiler for a script's native code and keep what it answers:
/// the one way an answer is checked, signed, kept and proved, for a
/// `warm` a person typed and for one a run started.
///
/// The typed entries first, from the script's text as it was read and
/// checked ([`typed`]); where that gives nothing to keep and is no
/// failure, the bodies of the kept module. The profile goes with each
/// question that is asked, and `--auto` where the question says so. When
/// the compiler's last answer is in, its file's mark is taken again: a
/// file that is not the one that was hashed is `E2382`, and nothing of
/// its answer is kept ([`replaced`]). A section is taken only whole
/// ([`accept`]), installed under the compiler's maker with the hash of
/// what it was handed, and proved ([`prove`]): an entry that could never
/// load is never reported as kept.
fn answered(question: &Question<'_>) -> Result<Answered, Stopped> {
    let Question {
        compiler,
        script,
        source,
        module,
        hash,
        known,
        handed,
        built_from,
        auto,
        running,
        tries,
        earlier,
        tells,
        room,
        early,
    } = *question;
    let not_started = |e: std::io::Error| Stopped::Missing(missing(Some((compiler, &e))));
    let still_it = || match nativecache::Mark::of(compiler) {
        Ok(now) if now == known.seen => Ok(()),
        _ => Err(replaced(compiler, script)),
    };
    // The entry says which profile the compiler was handed: the hash of
    // those bytes, and zeros for none. And which function's body is there
    // to be tried, where the answer has that body and no typed entry of
    // the function: a run can have a body off for a turn, and an entry it
    // cannot leave.
    let keep = |section: &[u8], tables: &Tables| {
        let tried = tries.filter(|func| {
            tables.bodies.iter().any(|body| body.func == *func)
                && !tables.entries.iter().any(|entry| entry.func == *func)
        });
        nativecache::install_trying(
            hash,
            section,
            tables,
            &known.theirs,
            &built_from,
            &known.maker,
            tried,
        )
    };
    // Where a run waits, an answer that is whole and right is kept while the
    // compiler comes to its end, and the run is told. A compiler that fails
    // behind such an answer has failed, and is reported as any that does:
    // the entry stays, since the run has it.
    let kept = std::cell::Cell::new(false);
    let soon = |section: &[u8]| {
        let accepted = accept(section, module, Ask::Entries(source));
        let (Ok(Some(tables)), Some(tells)) = (accepted, tells) else {
            return;
        };
        if still_it().is_ok() && keep(section, &tables).is_ok() {
            kept.set(true);
            tells();
        }
    };
    let how = How {
        auto,
        running,
        tries,
        threads: match known.threads {
            true => side_by_side(!running.is_empty(), room),
            false => 1,
        },
        unasked: auto,
        by: known.by.as_deref(),
        soon: tells.map(|_| &soon as Soon),
    };
    // Nothing is compiled. For a person who asked, an entry from an
    // earlier `warm` of the same module goes, so the script stays on the
    // plain machine; for a process nobody asked for it goes only where
    // the question says so.
    let empty = |report: String, loops_alone: Option<String>| {
        if earlier == Earlier::Goes {
            nativecache::remove(hash).map_err(|e| {
                Stopped::Tin(format!(
                    "cannot remove the earlier native code of {} from the tin: {e}",
                    script.display()
                ))
            })?;
        }
        Ok(Answered::Empty {
            report,
            loops_alone,
        })
    };
    let (section, tables, report, loops_alone) =
        match typed(compiler, script, source, module, handed, how, early)
            .map_err(|e| e.stopped(&not_started))?
        {
            Typed::Taken {
                section,
                tables,
                report,
            } => {
                // Its last answer is in.
                if !kept.get() {
                    still_it()?;
                }
                (section, tables, report, None)
            }
            // With `--auto`: nothing pays, said of the kept module. One
            // start of the compiler, and no second question.
            Typed::NothingPays(report) => {
                still_it()?;
                return empty(report, None);
            }
            // Nothing to keep from that question, and no failure: the
            // bodies of the kept module, as before there were typed
            // entries.
            Typed::LoopsAlone(why) => {
                let bodies = Ask::Bodies(module);
                let how = How { soon: None, ..how };
                // Whatever the first one left, this answer is the one to keep.
                kept.set(false);
                let (section, report) = ask_as(compiler, bodies, handed, how).map_err(|e| {
                    Unstarted::of(e, compiler, script, "it gave no answer to use")
                        .stopped(&not_started)
                })?;
                // Its last answer is in: before anything is made of it,
                // or removed for it.
                still_it()?;
                let accepted = accept(&section, module, bodies)
                    .map_err(|what| compiler_failed(compiler, &what, report.clone(), script))?;
                let Some(tables) = accepted else {
                    return empty(report, why);
                };
                (section, tables, report, why)
            }
        };
    if !kept.get() {
        keep(&section, &tables).map_err(|e| {
            Stopped::Tin(format!(
                "cannot keep the native code of {} in the tin: {e}",
                script.display()
            ))
        })?;
    }
    // An entry that could never load is never reported as warmed.
    let bodies = prove(module).map_err(|why| {
        // An entry that does not read back under a record that names
        // another compiler than this one was not damaged: another `warm`
        // moved the trust while this one compiled.
        match (&why.why, nativecache::trusted()) {
            (Why::Gone(_), Some(now)) if now.maker != known.maker => overtaken(&why, script),
            _ => unproved(&why, compiler, script),
        }
    })?;
    Ok(Answered::Installed {
        bodies,
        entries: tables.entries.len(),
        functions: functions_of(&tables),
        bytes: u64::from(tables.code_len),
        report,
        loops_alone,
    })
}

/// [`warm`], for a process that was (`raised`) or was not started with
/// more rights than its caller. With raised rights nothing is done at
/// all: the script is not read, nor the profile, no module is kept, no
/// compiler is looked for or started, and no key is made.
pub(crate) fn warm_as(
    script: &Path,
    asked: Asked<'_>,
    by: Option<&str>,
    raised: bool,
) -> Result<Warmed, Stopped> {
    let nothing = |why: String| {
        Ok(Warmed::Nothing {
            why,
            report: String::new(),
            loops_alone: None,
            others: 0,
            from: BuiltFrom::None(NoProfile::NotReached),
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
        return nothing(format!(
            "cherry is not on this system (this cig loads native code on {})",
            cig_native::loader::LOADS_ON
        ));
    }
    let (held, source) = match checked(script)? {
        Checked::Script { held, source } => (held, source),
        Checked::Nothing(why) => return nothing(why),
    };
    // The profile the user named, read before anything is kept: a file
    // that is missing or is no profile stops here, with the tin as it
    // was.
    let profile = match asked {
        Asked::File(file) => Some(named(file, script)?),
        Asked::Kept | Asked::None => None,
    };
    let module = match keep(&held)? {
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
    // The profile is of this module or is not used: before any compiler
    // is looked for, so the refusal is `cig`'s own and says both hashes
    // whatever compiler is installed.
    if let Some(profile) = &profile {
        profile.held_to(&hash, script)?;
    }
    // The profile kept for this module, where nothing else was said and
    // the setting is on: read as a run reads it, so a file that is no
    // profile, or of another module, is none. With the setting off no
    // file is looked for.
    let off = matches!(asked, Asked::Kept) && !crate::config::profile_on();
    let kept = match asked {
        Asked::Kept if !off => crate::burn::profiles::read(&hash),
        _ => None,
    };
    let Some(compiler) = compiler() else {
        return Err(Stopped::Missing(missing(None)));
    };
    // Which compiler it is, and what it was built for, before anything
    // is compiled.
    let known = by_name(known(&compiler, script)?, by, &compiler, script)?;
    // It is this cig's, so it is the compiler this cig trusts from here
    // on, whatever it then has to give for this script. The record names
    // its file by an absolute path: a run asks about it from the folder
    // it is started in.
    let lies_at = std::path::absolute(&compiler).unwrap_or_else(|_| compiler.clone());
    let stored = Some(&known.stored);
    let trusted = nativecache::trust_as(&known.maker, known.seen, &lies_at, stored, false);
    let before = trusted.map_err(|e| {
        Stopped::Tin(format!(
            "cannot record {} as the compiler this cig trusts: {e}; nothing was compiled, and {} runs as it did before",
            compiler.display(),
            script.display()
        ))
    })?;
    let others = unused_by(before, &hash);
    // What this compiler is handed of the profile, named or kept: its
    // own marks and no other compiler's, with no judging and no maker's
    // name.
    let named = profile.as_ref().map(|named| named.handed(&known.maker));
    // The profile kept for the module is judged by this `warm`, whatever
    // the compiler is handed: a person's word about the script stands
    // until what its runs find changes. Where the person named another
    // profile, or none, the kept one is read for that alone. With the
    // `profile` setting off none is looked for, and no run asks either.
    let judged = match asked {
        Asked::Kept => kept.clone(),
        Asked::File(_) | Asked::None if crate::config::profile_on() => {
            crate::burn::profiles::read(&hash)
        }
        Asked::File(_) | Asked::None => None,
    };
    let kept = kept.and_then(|kept| crate::burn::profiles::handed(&kept, &known.maker));
    // The bytes that go to the compiler, their hash for the entry, and
    // which profile they are.
    let (handed, built_from, from) = match (&profile, &named, &kept) {
        (Some(file), Some(named), _) => (
            Some(named.bytes.as_slice()),
            named.hash,
            BuiltFrom::File(file.file.to_path_buf()),
        ),
        (_, _, Some(handed)) => (
            Some(handed.bytes.as_slice()),
            handed.hash,
            BuiltFrom::Kept {
                bytes: handed.bytes.len(),
            },
        ),
        _ => (
            None,
            cache::NO_PROFILE,
            BuiltFrom::None(match asked {
                Asked::None => NoProfile::Refused,
                _ if off => NoProfile::Off,
                _ => NoProfile::NotKept,
            }),
        ),
    };
    // From here on the compiler is trusted, so whatever stops this `warm`
    // is told as a stop after that ([`after_the_move`]).
    let came = answered(&Question {
        compiler: &compiler,
        script,
        source: &source,
        module: &module,
        hash: &hash,
        known: &known,
        handed,
        built_from,
        auto: false,
        running: &[],
        tries: None,
        earlier: Earlier::Goes,
        tells: None,
        room: room(),
        early: None,
    });
    // A person had this compiler look at the script, whatever came of
    // it and whichever profile it was handed: the kept profile is judged
    // as it stands, so no run starts this compiler on it behind that
    // until the profile or the compiler changes.
    if let Some(kept) = &judged {
        use crate::burn::profiles::{self, By, Judging, Verdict};
        let by = By::Maker(&known.maker);
        if let Some(judging) = Judging::of(kept, &lies_at, by) {
            let _ = profiles::judge(&hash, &judging, &lies_at, by, Verdict::Final);
        }
    }
    // A person has warmed the script with this compiler: what a process
    // nobody asked for last failed on with it is no news any more.
    if came.is_ok() {
        nativecache::forget_failure(&lies_at);
    }
    came.map(|answered| match answered {
        Answered::Installed {
            bodies,
            entries,
            functions,
            bytes,
            report,
            loops_alone,
        } => Warmed::Installed {
            bodies,
            entries,
            functions,
            bytes,
            report,
            loops_alone,
            others,
            from: from.clone(),
            timing: timed_at(&hash),
        },
        Answered::Empty {
            report,
            loops_alone,
        } => Warmed::Nothing {
            why: "the plan gives none of its loops native code".to_string(),
            report,
            loops_alone,
            others,
            from: from.clone(),
        },
    })
    .map_err(|stopped| match &from {
        // The user named no profile: a failure says which one the
        // compiler had, and how to warm without it.
        BuiltFrom::Kept { .. } => with_the_kept_profile(stopped, script),
        _ => stopped,
    })
    .map_err(|stopped| after_the_move(stopped, before, others))
}

/// What one start of `cig cherry __warm` came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Looked {
    /// Nothing was asked of any compiler, and no try was counted: why,
    /// for a test to read.
    NotAsked(&'static str),
    /// A compiler was asked and an entry is kept for the script.
    Kept,
    /// A compiler was asked and nothing pays: no entry was made.
    Nothing,
    /// The look failed for good, and that is the verdict: the line kept
    /// for `cig doctor`.
    Failed(String),
    /// The look stopped on something that may pass (no answer in time,
    /// no room to start a process, a lock that cannot be taken): the try
    /// it was, 1 to 3, which stays in the profile's header with no
    /// verdict over it, and the line kept for `cig doctor`.
    Passed(u8, String),
}

/// `cig cherry __warm <script>`: what a run starts when the profile it keeps has
/// settled and no compiler has judged it (decision 0009). It prints
/// nothing, on any stream. What it came to is for a test to read: no
/// run and no person is told.
///
/// `running` is what the run that asked has a frame of, where it is not over
/// ([`How::running`]).
///
/// With `again` the run that starts it has ended and asked before, and the process of that
/// question may be at work still. This one waits for it to end, and then looks at the profile
/// as the run left it (decision 0015, section 5).
///
/// `tells` is called once the entry is kept, where a run waits for that ([`Question::tells`]).
pub(crate) fn warm_unasked(
    script: &Path,
    running: &[u32],
    again: bool,
    tells: Option<&dyn Fn()>,
) -> Looked {
    if again && !nativecache::wait_until_free() {
        return Looked::NotAsked("another is at work");
    }
    // What is left of the memory is looked at behind that: a compiler that ended gave its own
    // back.
    warm_unasked_as(script, crate::program::privileged(), room(), running, tells)
}

/// [`warm_unasked`], told whether the process runs with more than its
/// caller's rights. In order:
///
/// 1. With raised rights, on a system this cig loads no native code on,
///    with the `warm` or the `profile` setting off, with native code
///    turned off (`CIG_NATIVE=0`), or with next to no memory left
///    ([`crate::room`]): nothing. No try is counted: a later run may have
///    more.
/// 2. **One at a time in a home** ([`nativecache::warming`]): the lock is
///    tried and not waited for. Held, this ends at once with no try
///    counted, and a later run asks again. A lock that cannot be taken
///    is another matter: see 6.
/// 3. The script is read as `cig cherry warm` reads it ([`read_once`]). The
///    module kept for that text is looked up and never made here: none
///    kept, nothing to do. One that is there says that this cig has
///    checked the text. The profile kept for that module is read again:
///    none, nothing to do.
/// 4. **Which compiler:** [`unasked`], the one function the run asked
///    too. Where the profile's header holds a verdict of that compiler,
///    or says a process set out three times, there is nothing to do.
/// 5. **The try, before anything is started:** the header's word is
///    made to say "tried k+1" (`profiles::judge`). Where that cannot be
///    written, this goes no further: a process whose end would leave no
///    trace is not one a run may start again and again. With the third
///    try the note for `cig doctor` is left in advance: it stands if
///    this process is stopped like the two before it.
/// 6. A lock that could not be taken is a failure with the try counted,
///    and a line for `cig doctor`.
/// 7. The look ([`look`]). A verdict, good or bad, is written over the
///    try. Where the look stopped on something that may pass (the
///    compiler ran out of time, or there was no room to start it:
///    [`may_pass`]), the try stays and no verdict is written: a later
///    run starts the process again, three times at the most.
/// 8. A failure is kept as one line for `cig doctor`
///    ([`nativecache::note_failure`]); a look that did not fail removes
///    an earlier failure of the same compiler.
pub(crate) fn warm_unasked_as(
    script: &Path,
    raised: bool,
    room: Room,
    running: &[u32],
    tells: Option<&dyn Fn()>,
) -> Looked {
    use crate::burn::profiles::{self, Judging, Verdict, MOST_TRIES};
    if raised {
        return Looked::NotAsked("raised rights");
    }
    if !HERE {
        return Looked::NotAsked("no native code on this system");
    }
    let config = crate::config::Config::load();
    if !config.warm().asks() || !config.profile_on() {
        return Looked::NotAsked("the setting is off");
    }
    if !crate::program::native_by_env() {
        return Looked::NotAsked("native code is turned off");
    }
    if room == Room::None {
        return Looked::NotAsked("there is too little memory left");
    }
    let lock = nativecache::warming();
    if let Ok(None) = lock {
        return Looked::NotAsked("another is at work");
    }
    // Not checked once more: a module is kept only for a text that this very
    // cig has checked, and its key names both.
    let Ok(Checked::Script { held, source }) = read_once(script) else {
        return Looked::NotAsked("the script is not one to warm");
    };
    // The module a run of this text is on: the one the tin keeps under
    // the text's own key. None is lowered here.
    let key = {
        use sha2::{Digest, Sha256};
        modcache::key_for(&hex::encode(Sha256::digest(held.text().as_bytes())))
    };
    let Some(modcache::Hit::Module { module, .. }) = modcache::lookup(&key) else {
        return Looked::NotAsked("no module is kept");
    };
    let Ok(hash) = cig_bytecode::Reader::open(module.clone()).map(|reader| reader.hash()) else {
        return Looked::NotAsked("the kept module does not read");
    };
    let Some(kept) = profiles::read(&hash) else {
        return Looked::NotAsked("no profile is kept");
    };
    let Some(compiler) = unasked() else {
        return Looked::NotAsked("no compiler");
    };
    let Some(judging) = Judging::of(&kept, &compiler.path, compiler.by()) else {
        return Looked::NotAsked("the profile cannot be judged");
    };
    let tried = match judging.read(&kept.judged) {
        Some(Verdict::Final) => return Looked::NotAsked("the profile is judged"),
        Some(Verdict::Tried(k)) if k >= MOST_TRIES => {
            return Looked::NotAsked("it was tried three times")
        }
        Some(Verdict::Tried(k)) => k + 1,
        None => 1,
    };
    let lies_at = std::path::absolute(script).unwrap_or_else(|_| script.to_path_buf());
    let note = |what: &str| {
        let _ = nativecache::note_failure(&compiler.path, &lies_at, what);
    };
    // The try, before anything is started.
    let try_written = profiles::judge(
        &hash,
        &judging,
        &compiler.path,
        compiler.by(),
        Verdict::Tried(tried),
    );
    match try_written {
        Ok(profiles::Judged::Written) => {}
        // Another writer changed the profile since it was read: what it
        // holds now is for the run that finds it settled to ask about.
        Ok(_) => return Looked::NotAsked("the profile changed"),
        Err(e) => {
            note(&format!(
                "cannot write into the profile of {} that a compiler is about to be asked ({e}), so none was: a run would start one again at every run",
                script.display()
            ));
            return Looked::NotAsked("the try cannot be written");
        }
    }
    let noted_in_advance = tried == MOST_TRIES;
    if noted_in_advance {
        note(nativecache::STOPPED_THRICE);
    }
    if let Err(e) = lock {
        let what = format!(
            "cannot take the lock that lets one process warm at a time ({}): {e}",
            crate::crash::tilde(
                &crate::burn::tin::dir()
                    .join(nativecache::DIR)
                    .join(nativecache::WARMING_LOCK)
            )
        );
        note(&what);
        return Looked::Passed(tried, what);
    }
    PASSES.with(|passes| passes.set(false));
    let text = &source;
    let Looking { tried, came } = look(
        script, text, &module, &hash, &kept, &compiler, tried, running, tells, room,
    );
    let passed = PASSES.with(std::cell::Cell::get);
    // The word over the try: a verdict, whatever came of the look, by
    // the compiler as the trust knows it now; or, where the look only
    // stopped on something that may pass, the same try again under that
    // name, and no verdict.
    let known = nativecache::maker_at(&compiler.path, &compiler.mark);
    let by = match &known {
        Some(maker) => profiles::By::Maker(maker),
        None => profiles::By::Mark(&compiler.mark),
    };
    let judge = |verdict: Verdict| {
        if let Some(judging) = Judging::of(&kept, &compiler.path, by) {
            let _ = profiles::judge(&hash, &judging, &compiler.path, by, verdict);
        }
    };
    match came {
        Ok(Look::Answered(answered)) => {
            judge(Verdict::Final);
            nativecache::forget_failure(&compiler.path);
            match answered {
                Answered::Installed { .. } => Looked::Kept,
                Answered::Empty { .. } => Looked::Nothing,
            }
        }
        // The look put the header's own word back.
        Ok(Look::Judged) => {
            // The note this process left in advance, where it did, is of
            // no stop: the compiler's verdict stood all along.
            if noted_in_advance {
                nativecache::forget_failure(&compiler.path);
            }
            Looked::NotAsked("the profile is judged")
        }
        Ok(Look::TriedOut) => Looked::NotAsked("it was tried three times"),
        Err(stopped) => match (failure_of(&stopped), passed) {
            (Some(what), true) => {
                judge(Verdict::Tried(tried));
                note(&what);
                Looked::Passed(tried, what)
            }
            (Some(what), false) => {
                judge(Verdict::Final);
                note(&what);
                Looked::Failed(what)
            }
            (None, _) => Looked::NotAsked("the script is not one to warm"),
        },
    }
}

/// `cig cherry __warm --try <I> <script>`: what a run starts when the model
/// has said all it can of a script and one of its functions is hot on its
/// bytecode all the same (decision 0023). The compiler is asked for the
/// answer it gave, with that function's body beside it, and the entry that
/// is kept says that the body is there to be tried. It prints nothing.
pub(crate) fn try_unasked(script: &Path, running: &[u32], func: u32) -> Looked {
    try_unasked_as(script, crate::program::privileged(), room(), running, func)
}

/// [`try_unasked`], told whether the process runs with more than its
/// caller's rights. In order:
///
/// 1. What stops [`warm_unasked_as`] stops this: raised rights, a system
///    with no native code, the `warm` or the `profile` setting off, native
///    code turned off, too little memory left, another process at work, no
///    kept module, no kept profile, no compiler a run may start.
/// 2. **The model has said all it can.** The compiler is the one this cig
///    trusts, it takes `--try`, and the kept profile's header holds that
///    compiler's verdict on the profile as it stands. Anything less, and
///    nothing is asked: the ordinary question comes first.
/// 3. **One function at a time, each once.** The entry that is there holds
///    no body to be tried, and the kept profile has no answer for this
///    function.
/// 4. The question, with `--auto` and `--try`, and its answer kept by the
///    code that keeps any ([`answered`]). The profile's judging stays as it
///    is: nothing of the profile changed.
/// 5. **A function that cannot be built is not asked about again.** Where
///    the answer has no body for it, or the compiler fails on it for good,
///    its mark says no, as one says whose trial found it no faster.
pub(crate) fn try_unasked_as(
    script: &Path,
    raised: bool,
    room: Room,
    running: &[u32],
    func: u32,
) -> Looked {
    use crate::burn::profiles::{self, By, Judging, Verdict};
    use cig_native::profile::{Bucket, Function, Profile, Tried};
    if raised {
        return Looked::NotAsked("raised rights");
    }
    if !HERE {
        return Looked::NotAsked("no native code on this system");
    }
    let config = crate::config::Config::load();
    if !config.warm().asks() || !config.profile_on() {
        return Looked::NotAsked("the setting is off");
    }
    if !crate::program::native_by_env() {
        return Looked::NotAsked("native code is turned off");
    }
    if room == Room::None {
        return Looked::NotAsked("there is too little memory left");
    }
    // One at a time in a home. A lock that cannot be taken is no reason to
    // start a compiler for something nobody waits for.
    let Ok(Some(_lock)) = nativecache::warming() else {
        return Looked::NotAsked("another is at work");
    };
    // Not checked once more: a module is kept only for a text that this very
    // cig has checked, and its key names both.
    let Ok(Checked::Script { held, source }) = read_once(script) else {
        return Looked::NotAsked("the script is not one to warm");
    };
    let key = {
        use sha2::{Digest, Sha256};
        modcache::key_for(&hex::encode(Sha256::digest(held.text().as_bytes())))
    };
    let Some(modcache::Hit::Module { module, .. }) = modcache::lookup(&key) else {
        return Looked::NotAsked("no module is kept");
    };
    let Ok(hash) = cig_bytecode::Reader::open(module.clone()).map(|reader| reader.hash()) else {
        return Looked::NotAsked("the kept module does not read");
    };
    let Some(kept) = profiles::read(&hash) else {
        return Looked::NotAsked("no profile is kept");
    };
    let Some(compiler) = unasked() else {
        return Looked::NotAsked("no compiler");
    };
    let set = config.backend();
    let known = known_unasked(&compiler, script, |_| ())
        .and_then(|known| by_name(known, set.as_deref(), &compiler.path, script));
    let Ok(known) = known else {
        return Looked::NotAsked("the compiler is not one to ask");
    };
    if !known.auto || !known.tries {
        return Looked::NotAsked("the compiler takes no try");
    }
    if !nativecache::trusted().is_some_and(|trusted| trusted.maker == known.maker) {
        return Looked::NotAsked("the compiler is not the trusted one");
    }
    let judged = Judging::of(&kept, &compiler.path, By::Maker(&known.maker))
        .and_then(|judging| judging.read(&kept.judged));
    if judged != Some(Verdict::Final) {
        return Looked::NotAsked("the profile is not judged");
    }
    let was = match kept.maker == known.maker {
        true => kept.functions.iter().find(|f| f.index == func),
        false => None,
    };
    if was.is_some_and(|f| f.tried.answer().is_some()) {
        return Looked::NotAsked("it has its answer");
    }
    let trying = |hash: &[u8; 32]| {
        let head = nativecache::find(hash).and_then(nativecache::Found::head);
        head.and_then(|head| head.tries())
    };
    if trying(&hash).is_some() {
        return Looked::NotAsked("a function is being tried");
    }
    let Some(handed) = profiles::handed(&kept, &known.maker) else {
        return Looked::NotAsked("the profile cannot be handed over");
    };
    PASSES.with(|passes| passes.set(false));
    let came = answered(&Question {
        compiler: &compiler.start,
        script,
        source: &source,
        module: &module,
        hash: &hash,
        known: &known,
        handed: Some(&handed.bytes),
        built_from: handed.hash,
        auto: true,
        running: match known.running {
            true => running,
            false => &[],
        },
        tries: Some(func),
        earlier: Earlier::Stays,
        tells: None,
        room,
        early: None,
    });
    let passed = PASSES.with(std::cell::Cell::get);
    // Its mark says no: it is not asked about again.
    let cannot = || {
        let no = Function {
            tried: Tried::No,
            ..Function::new(func, Bucket::Reached)
        };
        let _ = profiles::keep(&Profile {
            maker: known.maker,
            functions: vec![no],
            ..Profile::new(kept.module, kept.quantum, kept.window, kept.warm)
        });
    };
    match came {
        Ok(_) if trying(&hash) == Some(func) => Looked::Kept,
        Ok(_) => {
            cannot();
            Looked::Nothing
        }
        Err(stopped) => match (failure_of(&stopped), passed) {
            (Some(what), true) => Looked::Passed(0, what),
            (Some(what), false) => {
                cannot();
                Looked::Failed(what)
            }
            (None, _) => Looked::NotAsked("the script is not one to warm"),
        },
    }
}

thread_local! {
    /// The last start of a compiler on this thread stopped on something
    /// that may pass ([`may_pass`], and a compiler that ran out of
    /// time). [`talk`] sets it; the process nobody asked for clears it
    /// before a look and reads it after: such a stop leaves a try and no
    /// verdict. `cig cherry warm` does not read it: a person sees what
    /// stopped it, and types the command again.
    static PASSES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A start that failed for want of something the system may have again:
/// no room for another process or thread (`EAGAIN`), no memory
/// (`ENOMEM`), no descriptor left for this process or for the system
/// (`EMFILE`, `ENFILE`), no room on the disk or in the quota (`ENOSPC`,
/// `EDQUOT`). On Windows: no memory, no room in the page file or in a
/// quota, no handle left, no room on the disk.
fn may_pass(e: &std::io::Error) -> bool {
    #[cfg(unix)]
    {
        matches!(
            e.raw_os_error(),
            Some(
                libc::EAGAIN
                    | libc::ENOMEM
                    | libc::EMFILE
                    | libc::ENFILE
                    | libc::ENOSPC
                    | libc::EDQUOT
            )
        )
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{
            ERROR_COMMITMENT_LIMIT, ERROR_DISK_FULL, ERROR_HANDLE_DISK_FULL,
            ERROR_NOT_ENOUGH_MEMORY, ERROR_NOT_ENOUGH_QUOTA, ERROR_NO_SYSTEM_RESOURCES,
            ERROR_OUTOFMEMORY, ERROR_PAGEFILE_QUOTA, ERROR_TOO_MANY_OPEN_FILES,
            ERROR_WORKING_SET_QUOTA,
        };
        const PASS: [u32; 10] = [
            ERROR_NOT_ENOUGH_MEMORY,
            ERROR_OUTOFMEMORY,
            ERROR_NO_SYSTEM_RESOURCES,
            ERROR_COMMITMENT_LIMIT,
            ERROR_PAGEFILE_QUOTA,
            ERROR_WORKING_SET_QUOTA,
            ERROR_NOT_ENOUGH_QUOTA,
            ERROR_TOO_MANY_OPEN_FILES,
            ERROR_DISK_FULL,
            ERROR_HANDLE_DISK_FULL,
        ];
        e.raw_os_error()
            .and_then(|code| u32::try_from(code).ok())
            .is_some_and(|code| PASS.contains(&code))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = e;
        false
    }
}

/// A compiler that ended this way ran out of the time it was given: the
/// kernel stopped it at its CPU limit (`SIGXCPU`, and `SIGKILL` where it
/// went on past that). On Windows the job it was put into ended it at its
/// limit, with one of the statuses of a quota that is used up
/// ([`OUT_OF_TIME`]).
fn out_of_time(status: ExitStatus) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        matches!(status.signal(), Some(libc::SIGXCPU | libc::SIGKILL))
    }
    #[cfg(windows)]
    {
        status
            .code()
            .is_some_and(|code| OUT_OF_TIME.contains(&u32::from_le_bytes(code.to_le_bytes())))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = status;
        false
    }
}

/// The status of a process that a job on Windows ended at a limit on
/// processor time. At a limit on each process's time, which is what a
/// compiler has, it is `STATUS_QUOTA_EXCEEDED` (seen on a Windows machine,
/// 2026-12-26); the system's documents give `ERROR_NOT_ENOUGH_QUOTA` for a
/// limit on the whole job's.
#[cfg(any(test, windows))]
const OUT_OF_TIME: [u32; 2] = [0xC000_0044, 1816];

/// What a look came to where it did not stop.
enum Look {
    /// The compiler was asked, and this became of its answer.
    Answered(Answered),
    /// Nothing was asked: once the compiler had a name, the profile's
    /// header held that compiler's verdict already (the same bytes under
    /// a mark the record did not know). The verdict is back in the
    /// header.
    Judged,
    /// Nothing was asked: the header said a process had set out for that
    /// compiler three times.
    TriedOut,
}

/// A look, and the try it was.
struct Looking {
    /// The try that stands in the header for this look: the one the
    /// process wrote before it, or, where the compiler turned out to be
    /// one the header had counted tries of, the next of those.
    tried: u8,
    /// What it came to.
    came: Result<Look, Stopped>,
}

/// The question about a script's typed entries, put to a compiler that has said what it is while
/// its file is still being hashed ([`known_unasked`]). Who has the hash keeps the answer, under
/// the name that it gives.
struct Early {
    /// What the compiler was handed of the kept profile.
    handed: Vec<u8>,
    /// Its section as soon as that is whole. Nothing comes where no run waits, or where there
    /// isn't one.
    whole: mpsc::Receiver<Vec<u8>>,
    /// What the question came to, and whether what stopped it may pass ([`PASSES`]).
    said: mpsc::Receiver<(Said, bool)>,
}

impl Early {
    /// Ask on a thread of `scope`, in the way that `says` has: what is asked is what
    /// [`answered`] would ask.
    fn asks<'scope>(
        scope: &'scope std::thread::Scope<'scope, '_>,
        compiler: &'scope Path,
        source: &'scope str,
        kept: &cig_native::profile::Profile,
        (running, threads): (&'scope [u32], usize),
        waits: bool,
    ) -> Option<Early> {
        let handed = crate::burn::profiles::handed_to_any(kept)?.bytes;
        let (whole_to, whole) = mpsc::channel();
        let (said_to, said) = mpsc::channel();
        let with = handed.clone();
        std::thread::Builder::new()
            .name("cherry-early".to_string())
            .spawn_scoped(scope, move || {
                let soon = |section: &[u8]| {
                    let _ = whole_to.send(section.to_vec());
                };
                let how = How {
                    auto: true,
                    running,
                    threads,
                    unasked: true,
                    soon: waits.then_some(&soon as Soon),
                    ..How::default()
                };
                let said = ask_as(compiler, Ask::Entries(source), Some(&with), how);
                let _ = said_to.send((said, PASSES.with(std::cell::Cell::get)));
            })
            .ok()?;
        Some(Early {
            handed,
            whole,
            said,
        })
    }

    /// What [`ask_as`] would say to the same question.
    fn answer(&self, soon: Option<Soon>) -> Said {
        if let (Some(soon), Ok(section)) = (soon, self.whole.recv()) {
            soon(&section);
        }
        let ended = |_| Unanswered::Failed {
            what: "the thread that asked it is gone".to_string(),
            said: String::new(),
        };
        let (said, passes) = self.said.recv().map_err(ended)?;
        if passes {
            PASSES.with(|all| all.set(true));
        }
        said
    }
}

/// One look of the process nobody asked for: the compiler is held to
/// what `cig cherry warm` holds one to, asked with `--auto` and the kept
/// profile, and its answer kept by the same code ([`answered`]).
///
/// - **Which compiler it is** ([`known_unasked`]): from what the trust
///   record keeps where the file's mark is one it knows; by one hash
///   where it is not; by asking the compiler only where that does not
///   tell. A compiler that changed outside cig's own places is not
///   started.
/// - **`auto 1`:** a compiler whose answer to `--versions` has no such
///   line is not asked and not trusted. It is from before `--auto`, and
///   would compile whatever its plan names.
/// - **The trust** is recorded where none is, and where the trusted
///   compiler lies at this path ([`nativecache::trust_as`]): never
///   moved from one path to another. For the same maker this adds the
///   file's mark to the ones the record knows.
/// - **The word, once the compiler has a name.** A word about a known
///   compiler is by its maker. What the header said of that maker
///   before this process wrote its try decides: a verdict is put back
///   and nothing is asked (a new mark of the same bytes costs this one
///   hash and no compile); three tries are put back and nothing is
///   asked; fewer are counted on; and with none, the try this process
///   wrote by the file's mark is written again by the maker.
/// - **An empty answer keeps nothing.** An entry that is there stays,
///   whoever made it: a person may have warmed the script by hand, and
///   `--auto` asks a rule of volume that a person did not ask. But for
///   one case: the profile holds marks of what this compiler's entry
///   lost, and the answer is empty. Then the entry goes, or its losses
///   would go on at every run.
/// - **An answer that is not empty** is the script's entry from here on,
///   as it is after `cig cherry warm`: one module has one entry.
#[allow(clippy::too_many_arguments)]
fn look(
    script: &Path,
    source: &str,
    module: &[u8],
    hash: &[u8; 32],
    kept: &cig_native::profile::Profile,
    compiler: &Unasked,
    tried: u8,
    running: &[u32],
    tells: Option<&dyn Fn()>,
    room: Room,
) -> Looking {
    // The back ends that a compiler has only its whole answer says, so one that is chosen is asked
    // for when all is known.
    let set = crate::config::Config::load().backend();
    std::thread::scope(|scope| {
        let mut early = None;
        let fits = |said: &[u8]| {
            if set.is_none() && says(said, "auto") {
                let how = told(says(said, "running"), says(said, "threads"), running, room);
                early = Early::asks(scope, &compiler.start, source, kept, how, tells.is_some());
            }
        };
        let known = known_unasked(compiler, script, fits)
            .and_then(|known| by_name(known, set.as_deref(), &compiler.path, script));
        look_with(
            script,
            source,
            module,
            hash,
            kept,
            compiler,
            tried,
            running,
            tells,
            room,
            (known, early),
        )
    })
}

/// What a compiler that takes `--running` (`runs`) or `--threads` (`threads`) is told of the
/// functions that a run is in and of the processors that are free.
fn told(runs: bool, threads: bool, running: &[u32], room: Room) -> (&[u32], usize) {
    let running = if runs { running } else { &[] };
    let free = side_by_side(!running.is_empty(), room);
    (running, if threads { free } else { 1 })
}

/// [`look`], with a compiler that is known, or why it isn't, and with the question that was put to
/// it already, if one was.
#[allow(clippy::too_many_arguments)]
fn look_with(
    script: &Path,
    source: &str,
    module: &[u8],
    hash: &[u8; 32],
    kept: &cig_native::profile::Profile,
    compiler: &Unasked,
    tried: u8,
    running: &[u32],
    tells: Option<&dyn Fn()>,
    room: Room,
    (known, early): (Result<Known, Stopped>, Option<Early>),
) -> Looking {
    use crate::burn::profiles::{self, By, Judging, Verdict, MOST_TRIES};
    let stop = |tried: u8, stopped: Stopped| Looking {
        tried,
        came: Err(stopped),
    };
    let known = match known {
        Ok(known) => known,
        Err(stopped) => return stop(tried, stopped),
    };
    if !known.auto {
        return stop(tried, Stopped::Tin(format!(
            "{} does not say `auto 1` in its answer to `--versions`, so no run starts it to warm {}: it is from before cig warms a script by itself, and cig cherry warm {} still uses it",
            compiler.path.display(),
            script.display(),
            script.display()
        )));
    }
    let trusted = nativecache::trust_as(
        &known.maker,
        known.seen,
        &compiler.path,
        Some(&known.stored),
        true,
    );
    if let Err(e) = trusted {
        return stop(tried, Stopped::Tin(format!(
            "cannot record {} as the compiler this cig trusts: {e}; nothing was compiled, and {} runs as it did before",
            compiler.path.display(),
            script.display()
        )));
    }
    // The compiler has a name now, and a word about it is by that name.
    let by = By::Maker(&known.maker);
    let judging = Judging::of(kept, &compiler.path, by);
    let write = |verdict: Verdict| {
        if let Some(judging) = &judging {
            let _ = profiles::judge(hash, judging, &compiler.path, by, verdict);
        }
    };
    let said = judging.as_ref().and_then(|j| j.read(&kept.judged));
    let tried = match said {
        Some(Verdict::Final) => {
            write(Verdict::Final);
            return Looking {
                tried,
                came: Ok(Look::Judged),
            };
        }
        Some(Verdict::Tried(k)) if k >= MOST_TRIES => {
            write(Verdict::Tried(MOST_TRIES));
            return Looking {
                tried: MOST_TRIES,
                came: Ok(Look::TriedOut),
            };
        }
        Some(Verdict::Tried(k)) => k + 1,
        None => tried,
    };
    write(Verdict::Tried(tried));
    let Some(handed) = profiles::handed(kept, &known.maker) else {
        return stop(
            tried,
            Stopped::Tin(format!(
                "the profile kept for {} cannot be handed to a compiler; nothing was compiled",
                script.display()
            )),
        );
    };
    // The profile may hold marks of this very compiler's: then it's another that it is handed.
    let early = early.filter(|early| early.handed == handed.bytes);
    // The marks a compiler is handed are its own code's. Where the
    // profile holds some and the entry that is there is this compiler's,
    // they are of what that entry lost.
    let lost = kept.maker == known.maker
        && kept.marked()
        && nativecache::find(hash).is_some_and(|found| found.built().1 == known.maker);
    let came = answered(&Question {
        // Started, and held to its mark, by the path that was checked.
        compiler: &compiler.start,
        script,
        source,
        module,
        hash,
        known: &known,
        handed: Some(&handed.bytes),
        built_from: handed.hash,
        auto: true,
        running: match known.running {
            true => running,
            false => &[],
        },
        tries: None,
        earlier: match lost {
            true => Earlier::Goes,
            false => Earlier::Stays,
        },
        tells,
        room,
        early: early.as_ref(),
    });
    Looking {
        tried,
        came: came.map(Look::Answered),
    }
}

/// The one line a look that stopped leaves for `cig doctor`: what the
/// same stop says under `cig cherry warm`, without its hint. `None` for
/// a stop that is the script's own (it cannot be read, or does not
/// check): its next run says that.
fn failure_of(stopped: &Stopped) -> Option<String> {
    match stopped {
        Stopped::Failed(diagnostic, _) => Some(diagnostic.message.clone()),
        Stopped::Tin(line) => Some(line.clone()),
        Stopped::Missing(lines) => lines.lines().next().map(str::to_string),
        Stopped::Moved { stopped, .. } => failure_of(stopped),
        Stopped::Usage(_) | Stopped::Unchecked { .. } => None,
    }
}

/// A failure of the compiler, for a `warm` that handed it the kept
/// profile: the hint says first that it had one, which the user did not
/// name, and how to warm the script without it. Where the hint speaks of
/// warming "without `--profile`" (a compiler that takes none), it is
/// `--no-profile` that does that here. Anything that is no failure of
/// the compiler is left as it is.
fn with_the_kept_profile(stopped: Stopped, script: &Path) -> Stopped {
    let Stopped::Failed(mut diagnostic, said) = stopped else {
        return stopped;
    };
    let name = script.display();
    let rest = diagnostic.hint.take().unwrap_or_default().replace(
        &format!("warm {name} without `--profile`"),
        &format!("warm {name} with `--no-profile`"),
    );
    diagnostic.hint = Some(format!(
        "the compiler was handed the profile kept for {name}, which its runs left in the tin: cig cherry warm --no-profile {name} compiles it from none; {rest}"
    ));
    Stopped::Failed(diagnostic, said)
}

/// A start of the compiler that stopped `warm`: one that could not be
/// started at all, which is said as a missing compiler is, or what it
/// came to otherwise.
enum Unstarted {
    /// The compiler could not be started.
    NotStarted(std::io::Error),
    /// Anything else, as `warm` says it.
    Stopped(Stopped),
}

impl Unstarted {
    /// What a question that was not answered stops `warm` with: `E2382`,
    /// but for a compiler that could not be started. `neither` is said
    /// for the two answers only `entries` has, where the question was
    /// another and neither can come. A compiler that refused `bodies`
    /// for its profile is said to take none ([`takes_no_profile`]).
    fn of(e: Unanswered, compiler: &Path, script: &Path, neither: &str) -> Unstarted {
        match e {
            Unanswered::NotStarted(e) => Unstarted::NotStarted(e),
            Unanswered::Failed { what, said } => {
                Unstarted::Stopped(compiler_failed(compiler, &what, said, script))
            }
            Unanswered::Unknown | Unanswered::NotTaken(_) => {
                Unstarted::Stopped(compiler_failed(compiler, neither, String::new(), script))
            }
            Unanswered::NoProfile(said) => {
                Unstarted::Stopped(takes_no_profile(compiler, said, script))
            }
        }
    }

    fn stopped(self, not_started: &impl Fn(std::io::Error) -> Stopped) -> Stopped {
        match self {
            Unstarted::NotStarted(e) => not_started(e),
            Unstarted::Stopped(stopped) => stopped,
        }
    }
}

/// What asking for the typed entries came to, where it did not stop
/// `warm`.
enum Typed {
    /// A section [`accept`] takes for the kept module: it, its tables,
    /// and what the compiler reported.
    Taken {
        section: Vec<u8>,
        tables: Tables,
        report: String,
    },
    /// Nothing to keep, and no failure: the bodies of the kept module
    /// are asked for. With why, in one line for `--verbose`, where there
    /// is something to say: nothing is said of a compiler that answered
    /// nothing, which had no typed entry and no body to give for the
    /// text and named no module that could be held to the kept one.
    LoopsAlone(Option<String>),
    /// Asked with `--auto`, the compiler answered for the kept module
    /// that nothing of the script pays ([`nothing_pays`]): the bodies
    /// are not asked for. With what it reported.
    NothingPays(String),
}

/// An answer to `entries --auto` that says nothing of the script pays to
/// compile: a section the format's reader takes, for this machine, whose
/// footer names the hash of `module` (the kept module), and that holds
/// no code, no typed entry and no body. The compiler lowered the text to
/// the module cig keeps and weighed it, so there is nothing `bodies`
/// could add, and the compiler is not started a second time.
///
/// An answer of no byte at all is not this: it names no module, so it
/// cannot be told from a compiler that had nothing to say of the text,
/// and the bodies of the kept module are asked for as `warm` asks.
fn nothing_pays(section: &[u8], module: &[u8]) -> bool {
    let Some(kept) = cig_bytecode::module_hash(module) else {
        return false;
    };
    Tables::parse(section).is_ok_and(|tables| {
        Arch::host() == Some(tables.arch)
            && tables.module == kept
            && tables.code_len == 0
            && tables.entries.is_empty()
            && tables.bodies.is_empty()
    })
}

/// Ask `compiler` for the typed entries of `script`, whose text is
/// `source` and whose kept module is `module`, with `profile` after the
/// text where one is handed over, and weigh the answer:
///
/// | the answer | what it comes to |
/// |---|---|
/// | a section [`accept`] takes | [`Typed::Taken`] |
/// | nothing | [`Typed::LoopsAlone`], with nothing to say |
/// | a section whose footer names another module | [`Typed::LoopsAlone`]: the compiler lowered the text to another module |
/// | exit status 2 | [`Typed::LoopsAlone`]: this compiler has no typed entries |
/// | exit status 3 | [`Typed::LoopsAlone`]: the compiler's last line |
/// | a section refused for any other reason; exit status 4; a crash; no answer in time; an answer past its length | `E2382` |
///
/// With a profile, exit status 2 is also what a compiler that has
/// `entries` and no `--profile` gives, and exit status 3 what one gives
/// that lowered the text to another module than the profile's. Both
/// still come to [`Typed::LoopsAlone`]: `bodies` is asked next with the
/// same profile, and says which it was.
///
/// With `auto` the question ends with `--auto` ([`ask_as`]), and the
/// table has one row more, read before the others: a section with no
/// code that names the kept module is [`Typed::NothingPays`].
///
/// With `early` the same question was put already, and this is about its answer.
fn typed(
    compiler: &Path,
    script: &Path,
    source: &str,
    module: &[u8],
    profile: Option<&[u8]>,
    how: How<'_>,
    early: Option<&Early>,
) -> Result<Typed, Unstarted> {
    let name = script.display();
    let entries = Ask::Entries(source);
    let said = match early {
        Some(early) => early.answer(how.soon),
        None => ask_as(compiler, entries, profile, how),
    };
    let (section, report) = match said {
        Ok(answer) => answer,
        Err(Unanswered::Unknown) => {
            return Ok(Typed::LoopsAlone(Some(
                "this cig-cherry has no typed entries: kept its loops alone".to_string(),
            )))
        }
        Err(Unanswered::NotTaken(line)) => {
            return Ok(Typed::LoopsAlone(Some(match line.is_empty() {
                true => {
                    format!("cig-cherry did not accept {name} for typed entries (exit status 3)")
                }
                false => line,
            })))
        }
        Err(e) => {
            return Err(Unstarted::of(
                e,
                compiler,
                script,
                "it gave no answer to use",
            ))
        }
    };
    // Only a compiler asked with `--auto` says that nothing pays. To a
    // `warm` a person typed, a section with nothing in it is no answer.
    if how.auto && nothing_pays(&section, module) {
        return Ok(Typed::NothingPays(report));
    }
    match weigh(&section, module, entries) {
        Ok(Some(tables)) => Ok(Typed::Taken {
            section,
            tables,
            report,
        }),
        Ok(None) => Ok(Typed::LoopsAlone(None)),
        // Never installed: its code is for a module this cig does not
        // keep for the script.
        Err(Refused::AnotherModule) => Ok(Typed::LoopsAlone(Some(format!(
            "cig-cherry lowered {name} to another module: kept its loops alone"
        )))),
        Err(Refused::Other(what)) => Err(Unstarted::Stopped(compiler_failed(
            compiler,
            &format!("{ENTRIES_ASKED}{what}"),
            report,
            script,
        ))),
    }
}

/// What `cig cherry why` came to where it did not stop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WhyCame {
    /// There is nothing to weigh, and that is no failure: the sentence
    /// that says why (a stream, a compiled program, a script another
    /// cig runs, a script the lowering does not take).
    Nothing(String),
    /// No profile is kept for the script as it is now. `off` where the
    /// `profile` setting is, so that its runs keep none.
    NoProfile { off: bool },
    /// The compiler weighed the kept profile.
    Weighed(Weighed),
}

/// What a compiler made of a script's kept profile ([`why`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Weighed {
    /// The compiler's own first line (`cig-cherry 0.6.0`).
    pub compiler: String,
    /// A line for each function the profile holds samples of or the
    /// compiler said something of, ascending by index.
    pub functions: Vec<WeighedFunction>,
    /// The script's sum: what it saves a run, what it carries a run,
    /// what a compile costs once, and whether that pays. `None` where
    /// the compiler gave no sum.
    pub script: Option<(i64, u64, u64, bool)>,
    /// What the compiler said in place of a weighing, where it weighed
    /// nothing (`auto: ...`).
    pub notes: Vec<String>,
    /// Where the script stands now.
    pub now: Now,
}

/// One function of [`Weighed`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WeighedFunction {
    /// Its index in the module: 0 is the top level.
    pub index: u32,
    /// Its name; `None` for the top level and a lambda.
    pub name: Option<String>,
    /// The line it starts at.
    pub line: Option<u32>,
    /// The most samples a run took in it, as the profile keeps them: at
    /// least two to this power. `None` for a function no run sampled
    /// warm.
    pub bucket: Option<u8>,
    /// What the runs counted of it that its samples don't say.
    pub counted: Option<Counted>,
    /// What the compiler made of it.
    pub weighed: Verdict,
    /// How a trial of its native code stands, where the compiler's rule
    /// gave it none and a run tried it all the same (decision 0023): the
    /// kept profile's mark, where it is this compiler's.
    pub tried: cig_native::profile::Tried,
    /// The native code that is kept holds its body to be tried.
    pub trying: bool,
    /// At so many places the compiler takes the runs at their word: they met one kind of
    /// thing there, and its native code goes back to the bytecode with any other.
    pub lean: u32,
    /// Native code of it has lost: the kept profile has a mark of this compiler's that says
    /// where. The next one takes whatever comes.
    pub lost: bool,
}

/// What a run counts of a function where its steps say nothing ([`cig_native::profile::Loop`]):
/// the most in one run, at least so often.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Counted {
    /// Builtins called it. It counts no step.
    Called(u64),
    /// Its bytecode made one of its calls, and went into machine code for it.
    IntoCode(u64),
}

/// What the compiler made of one function.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// It was weighed: what its native code saves a run, what it costs
    /// every run to carry, and whether it is compiled; where it is not,
    /// the compiler's reason.
    Weighed {
        saves: i64,
        carries: u64,
        left_out: Option<String>,
    },
    /// The plan gives it no native code, so it was not weighed: the
    /// compiler's reason.
    NotPlanned(String),
    /// The compiler said nothing of it.
    Unsaid,
}

/// Where a script stands now, for the last line of `cig cherry why`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Now {
    /// Native code made by this compiler is kept for it.
    pub kept: bool,
    /// The `warm` setting is on.
    pub warm: bool,
    /// A run would start this compiler by itself: it is not one that
    /// only `PATH` names.
    pub by_itself: bool,
    /// Every sampled function of the profile is settled.
    pub settled: bool,
    /// A function of the profile is hot enough for a script this long.
    pub hot: bool,
    /// What the profile's header says of this compiler: a verdict
    /// (`Some(0)`), so many tries (`Some(k)`), or nothing.
    pub judged: Option<u8>,
    /// What its runs were timed at with the native code that is kept
    /// (decision 0012), where any was.
    pub timing: Option<crate::pace::Standing>,
}

/// What a report of `cig-cherry entries|bodies --auto --report` says,
/// read line by line: `fn<i> auto saves <n> carries <n>: compiled` or
/// `: left out, <why>` for each function weighed; `fn<i> none: <why>`
/// for one the plan gives no code; `auto saves <n> carries <n> costs
/// <n>: pays` or `: does not pay` for the script; `auto: <what>` where
/// nothing was weighed. Any other line is not this report's.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Report {
    /// Function, saves, carries, and the reason it is left out.
    pub(crate) weighed: Vec<(u32, i64, u64, Option<String>)>,
    pub(crate) unplanned: Vec<(u32, String)>,
    /// Function, and at how many places its body is lean.
    pub(crate) lean: Vec<(u32, u32)>,
    pub(crate) script: Option<(i64, u64, u64, bool)>,
    pub(crate) notes: Vec<String>,
}

/// A count as the compiler writes one: digits with commas, and a minus
/// sign before a loss.
fn count_of(word: &str) -> Option<i64> {
    let digits: String = word.chars().filter(|c| *c != ',').collect();
    digits.parse().ok()
}

/// The report the compiler wrote, read ([`Report`]).
pub(crate) fn report_of(text: &str) -> Report {
    let mut report = Report::default();
    // `saves <n> carries <n>[ costs <n>]`, and what follows the colon.
    let sums = |rest: &str| -> Option<(i64, u64, Option<u64>, String)> {
        let (counts, came) = rest.split_once(": ")?;
        let mut words = counts.split_whitespace();
        let mut named = |name: &str| match words.next() {
            Some(word) if word == name => words.next().and_then(count_of),
            _ => None,
        };
        let saves = named("saves")?;
        let carries = u64::try_from(named("carries")?).ok()?;
        let costs = named("costs").and_then(|costs| u64::try_from(costs).ok());
        Some((saves, carries, costs, came.trim().to_string()))
    };
    for line in text.lines().map(str::trim) {
        if let Some(note) = line.strip_prefix("auto: ") {
            report.notes.push(note.to_string());
        } else if let Some(rest) = line.strip_prefix("auto ") {
            if let Some((saves, carries, Some(costs), came)) = sums(rest) {
                report.script = Some((saves, carries, costs, came == "pays"));
            }
        } else if let Some((func, rest)) = line
            .strip_prefix("fn")
            .and_then(|rest| rest.split_once(' '))
            .and_then(|(index, rest)| Some((index.parse::<u32>().ok()?, rest)))
        {
            if let Some(rest) = rest.strip_prefix("auto ") {
                if let Some((saves, carries, _, came)) = sums(rest) {
                    let left_out = match came.strip_prefix("left out, ") {
                        Some(why) => Some(why.to_string()),
                        None if came == "compiled" => None,
                        None => Some(came),
                    };
                    report.weighed.push((func, saves, carries, left_out));
                }
            } else if let Some(why) = rest.strip_prefix("none: ") {
                report.unplanned.push((func, why.to_string()));
            } else if rest.starts_with("body ") {
                let clause =
                    |of: &str| of.strip_prefix("lean at ")?.split(' ').next()?.parse().ok();
                let lean = rest.split("; ").find_map(clause);
                report.lean.extend(lean.map(|sites| (func, sites)));
            }
        }
    }
    report
}

/// Each function of `module` in its pre-order, which is the order of
/// its indexes: its name (`None` for the top level and a lambda) and
/// the line it starts at.
fn functions_in(module: &cig_bytecode::Module) -> Vec<(Option<String>, u32)> {
    let all = every_function(module).into_iter().enumerate();
    all.map(|(index, f)| {
        let is_named = index != 0 && f.kind != cig_bytecode::FuncKind::Lambda;
        let named = is_named && !f.name.is_empty();
        (named.then(|| f.name.clone()), f.span_base.line)
    })
    .collect()
}

/// The functions of `module`, each at its index.
fn every_function(module: &cig_bytecode::Module) -> Vec<&cig_bytecode::Function> {
    fn walk<'m>(f: &'m cig_bytecode::Function, out: &mut Vec<&'m cig_bytecode::Function>) {
        out.push(f);
        f.children.iter().for_each(|child| walk(child, out));
    }
    let mut out = Vec::new();
    walk(&module.main, &mut out);
    out
}

/// What the runs counted of `function` where its steps say nothing: its places that are no
/// `steps` in its code `instrs`.
fn counted_in(
    function: &cig_native::profile::Function,
    instrs: &[cig_bytecode::Instr],
) -> Option<Counted> {
    let is_steps = |pc: u32| {
        let d = cig_bytecode::decode(instrs, pc);
        d.is_ok_and(|d| d.op == cig_bytecode::Op::STEPS)
    };
    let others = function.loops.iter().filter(|at| !is_steps(at.pc));
    let others = others.map(|at| (at.pc, 1u64 << at.bucket.min(63)));
    let first = others.clone().find(|(pc, _)| *pc == 0);
    let most = others.map(|(_, times)| times).max();
    first.map_or(most.map(Counted::IntoCode), |(_, times)| {
        Some(Counted::Called(times))
    })
}

/// Does the file at `path` end as a compiled program ends? Only its
/// last bytes are read.
fn is_program(path: &Path) -> bool {
    use std::io::{Seek, SeekFrom};
    let tail = || -> std::io::Result<Vec<u8>> {
        let mut file = std::fs::File::open(path)?;
        let len = file.metadata()?.len();
        file.seek(SeekFrom::Start(len.saturating_sub(64)))?;
        let mut tail = Vec::new();
        file.take(64).read_to_end(&mut tail)?;
        Ok(tail)
    };
    tail().is_ok_and(|tail| crate::program::carries_program(&tail))
}

/// The module the checked script `source` lowers to here, which is the one
/// a run keeps for it; or why there is none. It is made in memory: the
/// tin's own is not read, which would move its time.
fn module_a_run_keeps(source: &str) -> Result<Vec<u8>, String> {
    let lowered = crate::syntax::parse(source)
        .ok()
        .map(|program| crate::lower::module_bytes(&program, ""));
    match lowered {
        Some(Ok(module)) => Ok(module),
        Some(Err(crate::lower::Failure::Refused(what))) => Err(format!(
            "the lowering does not take it yet ({what}), so it runs on the tree-walker, which enters no native code"
        )),
        _ => Err(
            "the lowering failed on it, so it runs on the tree-walker, which enters no native code"
                .to_string(),
        ),
    }
}

/// What the runs of `module` were timed at with the native code the tin
/// has for it now; `None` where it has none, or no run with it was timed.
fn timed_at(module: &[u8; 32]) -> Option<crate::pace::Standing> {
    let build = nativecache::find(module)?.build();
    let record = crate::burn::paces::peek(module)?;
    (*record.build() == build).then(|| record.standing())
}

/// `cig cherry reset <script>`: forget what the script's runs were timed
/// at, so that the next ones are timed from the start. `false` where there
/// was nothing to forget.
pub(crate) fn reset(script: &Path) -> Result<bool, Stopped> {
    let hash = match checked(script)? {
        Checked::Script { source, .. } => module_a_run_keeps(&source)
            .ok()
            .and_then(|module| cig_bytecode::module_hash(&module)),
        Checked::Nothing(_) => None,
    };
    let Some(hash) = hash else {
        return Ok(false);
    };
    crate::burn::paces::forget(&hash).map_err(|e| {
        Stopped::Tin(format!(
            "what the runs of {} were timed at cannot be removed from the tin: {e}",
            script.display()
        ))
    })
}

/// `cig cherry why <script>`: what the compiler makes of the profile the
/// script's runs kept, as it stands now (decision 0009, section 8).
///
/// The compiler is asked what a process a run starts would ask it,
/// `entries --auto --report` with the kept profile (and `bodies` where
/// `entries` gives nothing to weigh), and its report is read. Nothing is
/// kept and nothing is written: no module, no entry, no trust, no
/// judging, no note for `cig doctor`, and no file's time is moved (the
/// script is lowered in memory, and the profile is read by
/// `profiles::peek`). The compiler is the one a run would start by
/// itself ([`unasked`]), or, where there is none, the one `cig cherry
/// warm` would find ([`compiler`]). It is held to what `warm` holds one
/// to before it is asked: it has to be this cig's, and it has to take
/// `--auto`. It is never refused from what the trust record remembers
/// of it: a compiler the record does not vouch for is asked what it is
/// now.
///
/// A script from a stream, a compiled program, a script pinned to
/// another cig and one the lowering does not take have nothing to
/// weigh, and that is said in a sentence and is no failure.
pub fn why(script: &Path) -> Result<WhyCame, Stopped> {
    let nothing = |why: String| Ok(WhyCame::Nothing(why));
    if crate::program::privileged() {
        return nothing(
            "cig is running with more rights than its caller, and with those it starts no compiler"
                .to_string(),
        );
    }
    let stream = "it comes from a stream (a pipe, a process substitution, standard input), and nothing is kept for a stream: no profile, so there is nothing to weigh, and no native code";
    // Asked of the path before any open, as `warm` asks: a named pipe
    // nobody writes to would never open.
    if crate::script::names_a_descriptor(script) {
        return nothing(stream.to_string());
    }
    match std::fs::metadata(script) {
        Ok(meta) if meta.file_type().is_dir() => {
            return nothing("it is not a regular file, and no profile is kept for one".to_string())
        }
        Ok(meta) if !meta.file_type().is_file() => return nothing(stream.to_string()),
        Ok(_) => {}
        Err(e) => return Err(unread(script, &e)),
    }
    if is_program(script) {
        return nothing(
            "it is a compiled program and not a script: what native code it has was made when it was compiled, it takes no samples and keeps no profile, so its runs do not change it and there is nothing to weigh"
                .to_string(),
        );
    }
    // What it is comes before where this cig keeps native code: a
    // compiled program has nothing to weigh on any system, and says so.
    if !HERE {
        return nothing(format!(
            "cherry is not on this system (this cig loads native code on {})",
            cig_native::loader::LOADS_ON
        ));
    }
    let source = match checked(script)? {
        Checked::Script { source, .. } => source,
        Checked::Nothing(why) => return nothing(why),
    };
    let module = match module_a_run_keeps(&source) {
        Ok(module) => module,
        Err(why) => return nothing(why),
    };
    let unreadable = |what: String| {
        Stopped::Tin(format!(
            "the module {} lowers to does not read: {what}",
            script.display()
        ))
    };
    let hash = cig_bytecode::module_hash(&module)
        .ok_or_else(|| unreadable("it has no header".to_string()))?;
    let config = crate::config::Config::load();
    if let Some(renamed) = config.back_end_by_its_old_name(None) {
        return Err(Stopped::Usage(renamed));
    }
    let Some(kept) = crate::burn::profiles::peek(&hash) else {
        return Ok(WhyCame::NoProfile {
            off: !config.profile_on(),
        });
    };
    // The compiler a run would start by itself, else the one a person's
    // `warm` finds. What the trust record remembers of a compiler is
    // what its file said when it was last asked: where that does not
    // tell which compiler it is, or refuses it (built for another cig),
    // the file itself is hashed and asked, as `warm` asks one. So
    // whatever `why` says of a compiler, the file said now. A run
    // starts such a file by itself only in one of cig's own places.
    let own = unasked();
    let (at, start, known, by_itself) = match &own {
        Some(own) => match known_unasked(own, script, |_| ()) {
            Ok(known) => (own.path.clone(), own.start.clone(), Ok(known), true),
            Err(_) => (
                own.path.clone(),
                own.start.clone(),
                known(&own.start, script),
                own_place(&own.path),
            ),
        },
        None => {
            let Some(found) = compiler() else {
                return Err(Stopped::Missing(missing(None).replacen(
                    "cig cherry warm needs",
                    "cig cherry why needs",
                    1,
                )));
            };
            let at = std::path::absolute(&found).unwrap_or_else(|_| found.clone());
            let known = known(&found, script);
            (at, found, known, false)
        }
    };
    let set = config.backend();
    let known = known.and_then(|known| by_name(known, set.as_deref(), &at, script));
    let known = known.map_err(|stopped| match stopped {
        Stopped::Missing(lines) => {
            Stopped::Missing(lines.replacen("cig cherry warm needs", "cig cherry why needs", 1))
        }
        stopped => stopped,
    })?;
    if !known.auto {
        return nothing(format!(
            "{} does not say `auto 1` in its answer to `--versions`: it is from before cig-cherry weighs what pays, so it cannot say, and no run starts it by itself",
            at.display()
        ));
    }
    let handed = crate::burn::profiles::handed(&kept, &known.maker).ok_or_else(|| {
        Stopped::Tin(format!(
            "the profile kept for {} cannot be handed to a compiler",
            script.display()
        ))
    })?;
    let not_started = |e: std::io::Error| {
        Stopped::Missing(missing(Some((start.as_path(), &e))).replacen(
            "cig cherry warm needs",
            "cig cherry why needs",
            1,
        ))
    };
    let profile = Some(handed.bytes.as_slice());
    let how = How {
        auto: true,
        running: &[],
        tries: None,
        threads: match known.threads {
            true => side_by_side(false, room()),
            false => 1,
        },
        unasked: false,
        by: known.by.as_deref(),
        soon: None,
    };
    let report = match typed(&start, script, &source, &module, profile, how, None)
        .map_err(|e| e.stopped(&not_started))?
    {
        Typed::Taken { report, .. } | Typed::NothingPays(report) => report,
        Typed::LoopsAlone(_) => {
            let bodies = Ask::Bodies(&module);
            let (_, report) = ask_as(&start, bodies, profile, how).map_err(|e| {
                Unstarted::of(e, &start, script, "it gave no answer to use").stopped(&not_started)
            })?;
            report
        }
    };
    let report = report_of(&report);
    let read = cig_bytecode::parse_module(&module).map_err(|e| unreadable(e.to_string()))?;
    let heads = functions_in(&read);
    use cig_native::profile::Bucket;
    let sampled = |index: u32| {
        let function = kept.functions.iter().find(|f| f.index == index)?;
        match function.bucket {
            Bucket::Samples(k) => Some(k),
            Bucket::Reached => None,
        }
    };
    let all = every_function(&read);
    let counted = |index: u32| {
        let function = kept.functions.iter().find(|f| f.index == index)?;
        counted_in(function, &all.get(index as usize)?.instrs)
    };
    // A trial's mark is one compiler's, and so is the body an entry holds
    // to be tried.
    let tried = |index: u32| {
        let function = kept.functions.iter().find(|f| f.index == index);
        let own = function.filter(|_| kept.maker == known.maker);
        own.map_or(cig_native::profile::Tried::Never, |f| f.tried)
    };
    // And so is a mark that says where native code of it lost.
    let lost = |index: u32| {
        let function = kept.functions.iter().find(|f| f.index == index);
        let own = function.filter(|_| kept.maker == known.maker);
        own.is_some_and(|f| f.lost != 0 || !f.left.is_empty() || !f.closed.is_empty())
    };
    let trying = nativecache::find(&hash)
        .and_then(nativecache::Found::looked_at)
        .and_then(|head| head.tries());
    let mut indexes: Vec<u32> = kept
        .functions
        .iter()
        .filter(|f| f.bucket != Bucket::Reached)
        .map(|f| f.index)
        .chain(report.weighed.iter().map(|w| w.0))
        .chain(trying)
        .collect();
    indexes.sort_unstable();
    indexes.dedup();
    let functions = indexes
        .into_iter()
        .map(|index| {
            let head = heads.get(index as usize);
            let weighed = report.weighed.iter().find(|w| w.0 == index);
            let unplanned = report.unplanned.iter().find(|u| u.0 == index);
            WeighedFunction {
                index,
                name: head.and_then(|head| head.0.clone()),
                line: head.map(|head| head.1),
                bucket: sampled(index),
                counted: counted(index),
                weighed: match (weighed, unplanned) {
                    (Some((_, saves, carries, left_out)), _) => Verdict::Weighed {
                        saves: *saves,
                        carries: *carries,
                        left_out: left_out.clone(),
                    },
                    (None, Some((_, why))) => Verdict::NotPlanned(why.clone()),
                    (None, None) => Verdict::Unsaid,
                },
                tried: tried(index),
                trying: trying == Some(index),
                lean: { report.lean.iter() }
                    .find(|(func, _)| *func == index)
                    .map_or(0, |(_, sites)| *sites),
                lost: lost(index),
            }
        })
        .collect();
    let said = String::from_utf8_lossy(&known.stored.said).to_string();
    let line: String = said
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(80)
        .collect();
    use crate::burn::profiles::{self, By, Judging};
    let judged = Judging::of(&kept, &at, By::Maker(&known.maker))
        .and_then(|judging| judging.read(&kept.judged))
        .map(|verdict| match verdict {
            profiles::Verdict::Final => 0,
            profiles::Verdict::Tried(tries) => tries,
        });
    let ask = profiles::ask_bucket(source.len());
    let warm_functions = || {
        kept.functions
            .iter()
            .filter(|f| f.bucket != Bucket::Reached)
    };
    Ok(WhyCame::Weighed(Weighed {
        compiler: match line.trim().is_empty() {
            true => format!("the generator {}", known.theirs.generator),
            false => line,
        },
        functions,
        script: report.script,
        notes: report.notes,
        now: Now {
            timing: timed_at(&hash),
            kept: nativecache::find(&hash).is_some_and(|found| found.built().1 == known.maker),
            warm: config.warm().asks(),
            by_itself,
            settled: warm_functions().all(|f| f.settled),
            hot: warm_functions().any(|f| f.bucket >= Bucket::Samples(ask)),
            judged,
        },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cig_native::{Body, Section};

    #[test]
    fn a_report_is_read_line_by_line_and_what_is_not_its_own_is_passed_over() {
        let text = "fn0 none: the top level has no loop\n\
                    fn3 entry (int) -> int\n\
                    fn3 body 412; 2 calls in place; lean at 7 sites\n\
                    fn5 body 90; lean at 1 site; R1 is held on no guess: a guess left at pc 0\n\
                    fn6 body 91; lean at some sites\n\
                    total entries 1 bodies 1 functions 4 bytes 412\n\
                    fn3 auto saves 12,300,000 carries 8,620: compiled\n\
                    fn5 auto saves -1,200 carries 0: left out, by the profile it would lose\n\
                    fn6 auto saves 10 carries 20: something a later compiler says\n\
                    fn7 auto saves many carries 20: compiled\n\
                    fnx auto saves 1 carries 2: compiled\n\
                    auto saves 12,300,000 carries 179,508 costs 24,976,088: pays\n";
        let report = report_of(text);
        assert_eq!(
            report.weighed,
            [
                (3, 12_300_000, 8_620, None),
                (
                    5,
                    -1_200,
                    0,
                    Some("by the profile it would lose".to_string())
                ),
                (
                    6,
                    10,
                    20,
                    Some("something a later compiler says".to_string())
                ),
            ]
        );
        assert_eq!(
            report.unplanned,
            [(0, "the top level has no loop".to_string())]
        );
        assert_eq!(report.lean, [(3, 7), (5, 1)]);
        assert_eq!(report.script, Some((12_300_000, 179_508, 24_976_088, true)));
        assert_eq!(report.notes, Vec::<String>::new());
        let not = report_of("auto saves 12 carries 179,508 costs 24,976,088: does not pay\n");
        assert_eq!(not.script, Some((12, 179_508, 24_976_088, false)));
        // A sum with no cost is no sum of the script, and a count that
        // cannot be carried is none.
        assert_eq!(report_of("auto saves 12 carries 5: pays\n").script, None);
        assert_eq!(
            report_of("auto saves 12 carries -5 costs 3: pays\n").script,
            None
        );
        let nothing = report_of(
            "auto: the plan names nothing to compile: nothing is weighed\n\
             auto: the profile was measured with a quantum of 0 and has no volume: nothing is compiled\n",
        );
        assert_eq!(
            nothing.notes,
            [
                "the plan names nothing to compile: nothing is weighed",
                "the profile was measured with a quantum of 0 and has no volume: nothing is compiled",
            ]
        );
        assert_eq!(nothing.script, None);
        assert_eq!(report_of(""), Report::default());
    }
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
                    calls: vec![],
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
        let tables = accept(&bytes(&good), &module, Ask::Bodies(&module))
            .expect("taken")
            .expect("a section");
        assert_eq!(tables, Tables::parse(&bytes(&good)).expect("parses"));
        assert_eq!(tables.bodies.len(), 2);
        // No answer is no section, and no failure.
        assert_eq!(accept(&[], &module, Ask::Bodies(&module)), Ok(None));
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
                "its section holds 1 typed entry, and it was asked for the bodies alone",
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
                "its section holds 1 site, and it was asked for the bodies alone",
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
                calls: vec![],
            })
            .collect();
        let said =
            accept(&bytes(&crowded), &module, Ask::Bodies(&module)).expect_err("too many bodies");
        assert_eq!(
            said,
            "its section holds 16385 bodies, and an entry of the tin holds 16384 at the most"
        );
        let mut sentences = std::collections::BTreeSet::new();
        for (what, section, sentence) in &cases {
            let said = accept(section, &module, Ask::Bodies(&module)).expect_err(what);
            assert!(said.starts_with(sentence), "{what}: {said}");
            sentences.insert(*sentence);
        }
        assert_eq!(sentences.len(), cases.len(), "a sentence a refusal");
        // The module is the one that was sent: the same section against
        // another script's module is another module's.
        let another = lowered("exhale 1\n");
        assert_eq!(
            accept(&bytes(&good), &another, Ask::Bodies(&another)),
            Err("its section was compiled from another module".to_string())
        );
    }

    /// The top level and three functions: `same` and `sum` take one
    /// argument, `both` takes two, and `sum` has a loop in it.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    const TYPED: &str = "pull same(x) {\n  snuff x\n}\npull sum(n) {\n  roll t = 0\n  for i in 0..n {\n    t += i\n  }\n  snuff t\n}\npull both(a, b) {\n  snuff a + b\n}\nexhale same(1) + sum(3) + both(1, 2)\n";

    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn a_section_with_entries_is_accepted_only_whole() {
        use cig_native::fixture::entry_section;
        let host = Arch::host().expect("a loader here");
        let module = lowered(TYPED);
        let hash = cig_bytecode::module_hash(&module).expect("a module's hash");
        let reader = cig_bytecode::Reader::open(module.clone()).expect("reads");
        let arity = |func: u32| reader.head(func).expect("a function").arity;
        assert_eq!(reader.len(), 4, "the top level, `same`, `sum` and `both`");
        assert_eq!((arity(1), arity(2), arity(3)), (1, 1, 2));
        let fixture = |module: [u8; 32], entries: &[u32], bodies: &[u32]| {
            entry_section(host, module, entries, 1, bodies).expect("a loader here")
        };
        let bytes = |s: &Section| s.to_bytes().expect("a section");
        // Taken, with what it holds: an entry for `same` and a body for
        // `sum`; entries alone; and a site beside them.
        let good = fixture(hash, &[1], &[2]);
        let tables = accept(&bytes(&good), &module, Ask::Entries(TYPED))
            .expect("taken")
            .expect("a section");
        assert_eq!(tables, Tables::parse(&bytes(&good)).expect("parses"));
        assert_eq!((tables.entries.len(), tables.bodies.len()), (1, 1));
        let alone = accept(
            &bytes(&fixture(hash, &[1, 2], &[])),
            &module,
            Ask::Entries(TYPED),
        )
        .expect("entries with no body are a section")
        .expect("a section");
        assert_eq!((alone.entries.len(), alone.bodies.len()), (2, 0));
        let mut sited = fixture(hash, &[1], &[2]);
        assert_eq!(TYPED.get(17..24), Some("snuff x"));
        sited.sites.push(cig_native::Site {
            start: 17,
            end: 24,
            line: 2,
            col: 3,
            kind: cig_native::Exit::Budget,
            op: 0,
            left: cig_native::Ty::Null,
            right: cig_native::Ty::Null,
            in_loop: true,
        });
        let with_site = accept(&bytes(&sited), &module, Ask::Entries(TYPED))
            .expect("a site is the entries' own")
            .expect("a section");
        assert_eq!(with_site.sites, sited.sites);
        // Refused, each with a sentence of its own, and each for the one
        // thing wrong with it.
        let mut in_a_body = fixture(hash, &[1], &[2]);
        in_a_body.entries[0].offset = in_a_body.bodies[0].offset;
        let mut no_unit = fixture(hash, &[], &[1, 2]);
        no_unit.entries.push(cig_native::Entry {
            func: 1,
            offset: 0,
            args: vec![cig_native::Ty::Int],
            ret: cig_native::Ty::Int,
        });
        let mut every = fixture(hash, &[1], &[2]);
        every.rule = Rule::Every;
        // A unit and as many bodies as an entry has rows: one row too
        // many, which a count of the bodies alone would let through to
        // the tin.
        let most: Vec<u32> = (0..cache::MAX_ROWS).collect();
        let crowded = fixture(hash, &[1], &most);
        assert_eq!(crowded.bodies.len(), cache::MAX_ROWS as usize);
        let cases: Vec<(&str, Section, &str)> = vec![
            (
                "an entry for the top level",
                fixture(hash, &[0], &[2]),
                "entry 0 is for the top level, which nothing calls",
            ),
            (
                "an entry for a function the module has not",
                fixture(hash, &[1, 4], &[2]),
                "entry 1 is for function 4, and the module has 4",
            ),
            (
                "an entry with another argument count than its function's",
                fixture(hash, &[1, 3], &[2]),
                "entry 1 takes 1 argument, and function 3 has 2 parameters",
            ),
            (
                "an entry with an offset in a body",
                in_a_body,
                "its section is not one an entry holds: its rows: an entry lies outside the entries' unit",
            ),
            (
                "an entry and no code before the first body",
                no_unit,
                "its section is not one an entry holds: its rows: the entries' unit is empty",
            ),
            (
                "a body for no function",
                fixture(hash, &[1], &[2, 4]),
                "body 1 is for function 4, and the module has 4",
            ),
            (
                "another module",
                fixture([9; 32], &[1], &[2]),
                "its section was compiled from another module",
            ),
            (
                "the rule for tests",
                every,
                "its bodies are under the rule Every, and the tin holds the plan's (Loops)",
            ),
            (
                "a unit and one body too many",
                crowded,
                "its section holds the entries' unit and 16384 bodies, and an entry of the tin holds 16384 rows at the most",
            ),
        ];
        let mut sentences = std::collections::BTreeSet::new();
        for (what, section, sentence) in &cases {
            let said = accept(&bytes(section), &module, Ask::Entries(TYPED)).expect_err(what);
            assert_eq!(&said, sentence, "{what}");
            sentences.insert(*sentence);
        }
        assert_eq!(sentences.len(), cases.len(), "a sentence a refusal");
        // One row fewer is an entry the tin holds: the unit and the
        // bodies are counted together, and nothing else was wrong with it
        // but the functions its bodies name.
        let fewer = fixture(hash, &[1], &most[..most.len() - 1]);
        assert_eq!(
            accept(&bytes(&fewer), &module, Ask::Entries(TYPED)),
            Err("body 4 is for function 4, and the module has 4".to_string())
        );
    }

    /// A site's place: `(start, end, line, column)`.
    type Place = (u32, u32, u32, u32);

    /// A place native code could leave from, shown as where a step
    /// budget ran out: `(start, end, line, column)`.
    fn site_at(place: Place) -> cig_native::Site {
        let (start, end, line, col) = place;
        cig_native::Site {
            start,
            end,
            line,
            col,
            kind: cig_native::Exit::Budget,
            op: 0,
            left: cig_native::Ty::Null,
            right: cig_native::Ty::Null,
            in_loop: false,
        }
    }

    /// The same bytes are an answer to one question and not to the
    /// other: a section with a typed entry or a site answers `entries`,
    /// and is refused as an answer to `bodies`, which is asked for the
    /// bodies of the kept module and nothing else.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn a_section_is_held_to_the_question_it_answers() {
        use cig_native::fixture::entry_section;
        let host = Arch::host().expect("a loader here");
        let module = lowered(TYPED);
        let hash = cig_bytecode::module_hash(&module).expect("a module's hash");
        let bytes = |entries: &[u32], bodies: &[u32], sites: &[Place]| {
            let mut section = entry_section(host, hash, entries, 1, bodies).expect("a loader here");
            section.sites = sites.iter().copied().map(site_at).collect();
            section.to_bytes().expect("a section")
        };
        let entries = Ask::Entries(TYPED);
        let bodies = Ask::Bodies(&module);
        // Bodies alone answer either question, and are the same tables.
        let alone = bytes(&[], &[1, 2], &[]);
        let taken = accept(&alone, &module, bodies).expect("bodies answer `bodies`");
        assert_eq!(Ok(taken.clone()), accept(&alone, &module, entries));
        assert_eq!(
            taken.map(|t| (t.entries.len(), t.bodies.len())),
            Some((0, 2))
        );
        // Nothing answers either.
        assert_eq!(accept(&[], &module, bodies), Ok(None));
        assert_eq!(accept(&[], &module, entries), Ok(None));
        // A typed entry, typed entries alone, and a site with no typed
        // entry: each answers `entries`, and none answers `bodies`.
        let snuff = (17, 24, 2, 3);
        let cases: [(&str, Vec<u8>, &str); 4] = [
            (
                "a typed entry and a body",
                bytes(&[1], &[2], &[]),
                "its section holds 1 typed entry, and it was asked for the bodies alone",
            ),
            (
                "typed entries alone",
                bytes(&[1, 2], &[], &[]),
                "its section holds 2 typed entries, and it was asked for the bodies alone",
            ),
            (
                "a site and no typed entry",
                bytes(&[], &[1, 2], &[snuff]),
                "its section holds 1 site, and it was asked for the bodies alone",
            ),
            (
                "two sites and no typed entry",
                bytes(&[], &[1, 2], &[snuff, snuff]),
                "its section holds 2 sites, and it was asked for the bodies alone",
            ),
        ];
        for (what, section, sentence) in &cases {
            let taken = accept(section, &module, entries).expect(what);
            assert_eq!(taken, Tables::parse(section).ok(), "{what}");
            assert_eq!(
                accept(section, &module, bodies),
                Err(sentence.to_string()),
                "{what}"
            );
        }
        // Typed entries and sites both: the typed entries are said.
        assert_eq!(
            accept(&bytes(&[1], &[2], &[snuff]), &module, bodies),
            Err("its section holds 1 typed entry, and it was asked for the bodies alone".into())
        );
        // An answer to `bodies` for another module is that first, as it
        // was: nothing more of it is looked at.
        let another = entry_section(host, [9; 32], &[1], 1, &[2])
            .expect("a loader here")
            .to_bytes()
            .expect("a section");
        assert_eq!(
            accept(&another, &module, bodies),
            Err("its section was compiled from another module".to_string())
        );
    }

    /// A site's span is held to the text it is a place in: it ends
    /// inside the text, its line is one the text has, and its column is
    /// on that line or one past the line's last character, counted as
    /// the lexer counts (lines from 1, split at `\n`; columns from 1, in
    /// characters). The line and column are not held to be those of
    /// `start`: a span inside a `${...}` counts its bytes from the
    /// fragment's start and its line and column in the file.
    #[test]
    fn a_sites_place_is_held_to_the_text() {
        // Four lines: `ab`, three characters in six bytes, an empty one,
        // and `xyz`, which ends the text.
        let text = "ab\nçd☕\n\nxyz";
        assert_eq!(text.len(), 14);
        let said = |text: &str, places: &[Place]| {
            let sites: Vec<cig_native::Site> = places.iter().copied().map(site_at).collect();
            misplaced(text, &sites)
        };
        // Places in the text, in no order of line.
        let places = [
            (11, 14, 4, 1),
            (0, 2, 1, 1),
            // One past a line's last character.
            (0, 2, 1, 3),
            (3, 9, 2, 4),
            // The empty line's one column.
            (10, 10, 3, 1),
            // The text's end.
            (14, 14, 4, 4),
            // A span with no place.
            (0, 0, 0, 0),
            // A line and column that are not those of the first byte.
            (5, 5, 4, 2),
            (0, 2, 1, 1),
        ];
        assert_eq!(said(text, &places), None);
        assert_eq!(said(text, &[]), None);
        let cases: [(Place, &str); 12] = [
            (
                (0, 15, 1, 1),
                "site 1 ends at byte 15, and the script has 14 bytes",
            ),
            (
                (14, 15, 4, 4),
                "site 1 ends at byte 15, and the script has 14 bytes",
            ),
            (
                (4_000_000_000, 4_000_000_000, 1, 1),
                "site 1 ends at byte 4000000000, and the script has 14 bytes",
            ),
            (
                (3, 2, 1, 1),
                "site 1 starts at byte 3, after its end at byte 2",
            ),
            (
                (0, 2, 1, 4),
                "site 1 is at column 4 of line 1, which has 2 characters",
            ),
            (
                (0, 2, 1, 4_000_000_000),
                "site 1 is at column 4000000000 of line 1, which has 2 characters",
            ),
            // Characters, not bytes: the line's six bytes would let a
            // column of seven through.
            (
                (3, 9, 2, 5),
                "site 1 is at column 5 of line 2, which has 3 characters",
            ),
            (
                (10, 10, 3, 2),
                "site 1 is at column 2 of line 3, which has 0 characters",
            ),
            (
                (11, 14, 4, 5),
                "site 1 is at column 5 of line 4, which has 3 characters",
            ),
            (
                (0, 0, 5, 1),
                "site 1 is on line 5, and the script has 4 lines",
            ),
            (
                (0, 0, u32::MAX, 1),
                "site 1 is on line 4294967295, and the script has 4 lines",
            ),
            // No line: shown on the first, and held to it.
            (
                (0, 0, 0, 4),
                "site 1 is at column 4 with no line, and the first line has 2 characters",
            ),
        ];
        for (place, sentence) in cases {
            // After a site that is a place: the one named is the wrong one.
            assert_eq!(
                said(text, &[(0, 2, 1, 1), place]).as_deref(),
                Some(sentence),
                "{place:?}"
            );
        }
        // The first that is wrong, in the order of the sites.
        assert_eq!(
            said(text, &[(0, 2, 1, 1), (0, 0, 9, 1), (0, 99, 1, 1)]).as_deref(),
            Some("site 1 is on line 9, and the script has 4 lines")
        );
        // A text that ends with a line's end has one more line, an empty
        // one, where only the text's end is.
        assert_eq!(said("ab\n", &[(3, 3, 2, 1)]), None);
        assert_eq!(
            said("ab\n", &[(3, 3, 2, 2)]).as_deref(),
            Some("site 0 is at column 2 of line 2, which has 0 characters")
        );
        assert_eq!(
            said("ab\n", &[(3, 3, 3, 1)]).as_deref(),
            Some("site 0 is on line 3, and the script has 2 lines")
        );
        // A text of nothing is one empty line.
        assert_eq!(said("", &[(0, 0, 1, 1)]), None);
        assert_eq!(
            said("", &[(0, 1, 1, 1)]).as_deref(),
            Some("site 0 ends at byte 1, and the script has 0 bytes")
        );
        assert_eq!(
            said("", &[(0, 0, 2, 1)]).as_deref(),
            Some("site 0 is on line 2, and the script has 1 line")
        );
        // A carriage return before a line's end is a character of the
        // line, as the lexer counts it.
        assert_eq!(said("ab\r\ncd", &[(0, 2, 1, 4)]), None);
        assert_eq!(
            said("ab\r\ncd", &[(0, 2, 1, 5)]).as_deref(),
            Some("site 0 is at column 5 of line 1, which has 3 characters")
        );
    }

    /// `accept` holds the sites of an answer to `entries` to the text
    /// that was handed over: one site moved past the text's end, and one
    /// with a column of four thousand million, are each refused.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn an_answer_to_entries_has_its_sites_held_to_the_scripts_text() {
        use cig_native::fixture::entry_section;
        let host = Arch::host().expect("a loader here");
        let module = lowered(TYPED);
        let hash = cig_bytecode::module_hash(&module).expect("a module's hash");
        let len = TYPED.len() as u32;
        let with = |sites: &[Place]| {
            let mut section = entry_section(host, hash, &[1], 1, &[2]).expect("a loader here");
            section.sites = sites.iter().copied().map(site_at).collect();
            accept(
                &section.to_bytes().expect("a section"),
                &module,
                Ask::Entries(TYPED),
            )
        };
        // `snuff x`, on the second line; and the text's end, which is the
        // one column of the empty line after the last line's end.
        let snuff = (17, 24, 2, 3);
        let lines = TYPED.split('\n').count() as u32;
        let taken = with(&[snuff, (len, len, lines, 1)]).expect("places in the text");
        assert_eq!(taken.map(|t| t.sites.len()), Some(2));
        assert_eq!(
            with(&[snuff, (len, len + 1, lines, 1)]),
            Err(format!(
                "site 1 ends at byte {}, and the script has {len} bytes",
                len + 1
            ))
        );
        assert_eq!(
            with(&[snuff, (17, 24, 2, 4_000_000_000)]),
            Err("site 1 is at column 4000000000 of line 2, which has 9 characters".to_string())
        );
        assert_eq!(
            with(&[snuff, (17, 24, lines + 1, 1)]),
            Err(format!(
                "site 1 is on line {}, and the script has {lines} lines",
                lines + 1
            ))
        );
        // The text is the one the answer is held to: the same section
        // against a shorter text has a site past its end.
        let mut section = entry_section(host, hash, &[1], 1, &[2]).expect("a loader here");
        section.sites = vec![site_at(snuff)];
        assert_eq!(
            accept(
                &section.to_bytes().expect("a section"),
                &module,
                Ask::Entries("exhale 1\n")
            ),
            Err("site 0 ends at byte 24, and the script has 9 bytes".to_string())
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
                // What `--verbose` adds: the loader that was refused.
                let loader = crate::native::loader(false).map(|loader| loader.said);
                assert_eq!(
                    said,
                    loader.map_or(String::new(), |said| format!(
                        "this cig's loader on this system is {said}"
                    ))
                );
                if cfg!(target_os = "linux") && crate::native::KEEPS {
                    assert_eq!(
                        said,
                        "this cig's loader on this system is a sealed memory file"
                    );
                }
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
        let tables = accept(&section, &module, Ask::Bodies(&module))
            .expect("taken")
            .expect("a section");
        let made_by = Versions {
            generator: "fixture".to_string(),
            ..nativecache::this_cig()
        };
        let path = nativecache::path_of(&nativecache::name_of(&hash, host));
        // Whole, the entry proves, and stays.
        // The compiler the entry names is the one this tin trusts: this
        // test binary, which lies where the record says, as it was.
        let compiler = std::env::current_exe().expect("this test binary");
        let mark = nativecache::Mark::of(&compiler).expect("its mark");
        nativecache::trust(&[0x4D; 32], mark, &compiler).expect("trusts");
        nativecache::install(&hash, &section, &tables, &made_by, &[0x4D; 32]).expect("installs");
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
        let tables = accept(&section, &module, Ask::Bodies(&module))
            .expect("taken")
            .expect("a section");
        let made_by = Versions {
            generator: "fixture".to_string(),
            ..nativecache::this_cig()
        };
        let path = nativecache::path_of(&nativecache::name_of(&hash, host));
        // The compiler the entry names is the one this tin trusts: this
        // test binary, which lies where the record says, as it was.
        let compiler = std::env::current_exe().expect("this test binary");
        let mark = nativecache::Mark::of(&compiler).expect("its mark");
        nativecache::trust(&[0x4D; 32], mark, &compiler).expect("trusts");
        nativecache::install(&hash, &section, &tables, &made_by, &[0x4D; 32]).expect("installs");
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
        let tables = accept(&section, &module, Ask::Bodies(&module))
            .expect("taken")
            .expect("a section");
        let made_by = Versions {
            generator: "fixture".to_string(),
            ..nativecache::this_cig()
        };
        // The compiler the entry names is the one this tin trusts: this
        // test binary, which lies where the record says, as it was.
        let compiler = std::env::current_exe().expect("this test binary");
        let mark = nativecache::Mark::of(&compiler).expect("its mark");
        nativecache::trust(&[0x4D; 32], mark, &compiler).expect("trusts");
        nativecache::install(&hash, &section, &tables, &made_by, &[0x4D; 32]).expect("installs");
        let path = nativecache::path_of(&nativecache::name_of(&hash, host));
        assert!(path.is_file());
        (module, hash, path)
    }

    /// The fixture's section for [`TYPED`], installed as `warm` installs
    /// one: a typed entry for each function of `typed` and a stopping
    /// body for each function of `bodies`. The module, its hash, the
    /// entry's path, and where the unit's first byte lies in that file.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    fn installed_typed(typed: &[u32], bodies: &[u32]) -> (Vec<u8>, [u8; 32], PathBuf, u64) {
        let host = Arch::host().expect("a loader here");
        let module = lowered(TYPED);
        let hash = cig_bytecode::module_hash(&module).expect("a module's hash");
        let section = cig_native::fixture::entry_section(host, hash, typed, 1, bodies)
            .expect("a loader here")
            .to_bytes()
            .expect("a section");
        let tables = accept(&section, &module, Ask::Entries(TYPED))
            .expect("taken")
            .expect("a section");
        let made_by = Versions {
            generator: "fixture".to_string(),
            ..nativecache::this_cig()
        };
        // The compiler the entry names is the one this tin trusts: this
        // test binary, which lies where the record says, as it was.
        let compiler = std::env::current_exe().expect("this test binary");
        let mark = nativecache::Mark::of(&compiler).expect("its mark");
        nativecache::trust(&[0x4D; 32], mark, &compiler).expect("trusts");
        nativecache::install(&hash, &section, &tables, &made_by, &[0x4D; 32]).expect("installs");
        let path = nativecache::path_of(&nativecache::name_of(&hash, host));
        assert!(path.is_file());
        // The unit starts the code, which follows the header and the
        // rows: the unit's row and a row a body.
        let rows = tables.bodies.len() + 1;
        let unit_at = (cache::HEADER_LEN + rows * cache::ROW_LEN) as u64;
        (module, hash, path, unit_at)
    }

    /// One bit of the byte at `at` of the tin's file `path` flipped, in
    /// place, and the file left with the mode it had.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    fn flip(path: &Path, at: u64) {
        use std::os::unix::fs::{FileExt, PermissionsExt};
        let mode = fs::metadata(path).expect("the entry").permissions();
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).expect("writable");
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .expect("opens");
        let mut byte = [0u8; 1];
        file.read_exact_at(&mut byte, at).expect("reads");
        file.write_all_at(&[byte[0] ^ 0x01], at).expect("writes");
        drop(file);
        fs::set_permissions(path, mode).expect("as it was");
    }

    /// A proof loads the entries' unit as well as every body, where a
    /// run loads the unit at the first call that could use a typed
    /// entry: an entry with a unit proves, and with one bit of the unit
    /// changed in the tin's file neither the loader nor the proof takes
    /// it, and the entry is removed. So for an entry of typed entries
    /// alone, which has no body for a proof to stop on.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn proving_loads_the_unit_and_every_body() {
        let _home = Home::new();
        // (typed entries, bodies): `same` typed with bodies for the top
        // level and `sum`; and `same` and `sum` typed with no body.
        for (typed, bodies) in [(&[1][..], &[0, 2][..]), (&[1, 2][..], &[][..])] {
            let (module, hash, path, unit_at) = installed_typed(typed, bodies);
            let reader = cig_bytecode::Reader::open(module.clone()).expect("reads");
            let head = || {
                nativecache::find(&hash)
                    .expect("found")
                    .head()
                    .expect("the head's MAC holds")
            };
            assert_eq!(head().entries(), typed.len());
            assert_eq!(head().bodies(), bodies.len());
            // Whole: the loader takes the unit and every body, and the
            // proof says how many bodies it loaded.
            assert_eq!(loads(head(), &hash, &reader), Ok(()));
            match prove(&module) {
                Ok(loaded) => assert_eq!(loaded, bodies.len()),
                Err(why) => panic!("the entry as installed loads: {why:?}"),
            }
            assert!(path.is_file(), "a proof that holds leaves the entry");
            // One bit of the unit's first byte changed in place. The head
            // still passes, and so does every body: no byte of code is
            // under the head's MAC, and each body is under its own row's.
            flip(&path, unit_at);
            assert_eq!(head().entries(), typed.len(), "the head reads no code");
            assert!((0..bodies.len()).all(|body| head().body(body).is_some()));
            // The loader is asked for the unit, and does not take it.
            assert!(
                matches!(loads(head(), &hash, &reader), Err(Unused::Damaged(_))),
                "the loader took a unit that is not the one signed"
            );
            // The proof fails on it as the tin's, and removes the entry.
            let why = prove(&module).expect_err("a damaged unit does not prove");
            assert!(matches!(why.why, Why::Gone(_)), "{why:?}");
            assert_eq!(why.left, None, "{why:?}");
            assert!(!path.exists(), "the entry is removed");
            assert!(matches!(
                unproved(&why, Path::new("cig-cherry"), Path::new("s.cig")),
                Stopped::Tin(_)
            ));
        }
    }

    /// What a proof stops on for the unit is told apart as it is for a
    /// body: a unit that does not read back is the tin's or the disk's
    /// (a plain line), and is found before the loader is asked; a
    /// refusal by the system is `E2381`; a unit the loader finds damaged
    /// is the compiler's answer, `E2382`. The loader's answers are put
    /// in here, above the loader: nothing in a test can make the system
    /// refuse, and a section that reads back and does not load is one
    /// `accept` does not take.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn a_unit_that_does_not_prove_is_told_by_what_stopped_it() {
        let _home = Home::new();
        let compiler = Path::new("/bin/cig-cherry");
        let script = Path::new("s.cig");
        // The system refuses.
        let (module, _, path, _) = installed_typed(&[1], &[2]);
        let why = prove_with(&module, |head, _, _| {
            assert_eq!((head.entries(), head.bodies()), (1, 1));
            Err(Unused::Refused(
                "Operation not permitted (os error 1)".to_string(),
            ))
        })
        .expect_err("a refusal does not prove");
        assert!(!path.exists(), "the entry is removed");
        match unproved(&why, compiler, script) {
            Stopped::Failed(d, _) => assert_eq!(d.code, "E2381"),
            other => panic!("{other:?}"),
        }
        // The loader finds the unit damaged: the compiler's answer.
        let (module, _, path, _) = installed_typed(&[1], &[2]);
        let why = prove_with(&module, |_, _, _| {
            Err(Unused::Damaged(
                "entry 0 starts no instruction of the unit".to_string(),
            ))
        })
        .expect_err("a unit that does not load does not prove");
        assert!(!path.exists(), "the entry is removed");
        match unproved(&why, compiler, script) {
            Stopped::Failed(d, _) => {
                assert_eq!(d.code, "E2382");
                assert_eq!(
                    d.message,
                    "/bin/cig-cherry failed on s.cig: its section does not load in this cig: entry 0 starts no instruction of the unit"
                );
            }
            other => panic!("{other:?}"),
        }
        // The unit does not read back: told before the loader is asked,
        // as the tin's, for an entry with a body and for one without.
        for (typed, bodies) in [(&[1][..], &[2][..]), (&[1, 2][..], &[][..])] {
            let (module, _, path, unit_at) = installed_typed(typed, bodies);
            flip(&path, unit_at);
            let asked = std::cell::Cell::new(0);
            let why = prove_with(&module, |_, _, _| {
                asked.set(asked.get() + 1);
                Ok(())
            })
            .expect_err("a unit that does not read back does not prove");
            assert_eq!(asked.get(), 0, "the loader was asked about a damaged unit");
            match &why.why {
                Why::Gone(what) => {
                    assert_eq!(what, "the entry does not read back with its MACs")
                }
                other => panic!("the tin's: {other:?}"),
            }
            assert_eq!(why.left, None, "{why:?}");
            assert!(!path.exists(), "the entry is removed");
            match unproved(&why, compiler, script) {
                Stopped::Tin(line) => assert_eq!(
                    line,
                    "the native code of s.cig was installed and did not read back, so it was removed: the entry does not read back with its MACs"
                ),
                other => panic!("no code of the family: {other:?}"),
            }
        }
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
        // Neither is a profile: one that is not there says the same too.
        let no_profile = dir.path().join("not-there.cigprof");
        for (script, profile) in [
            (script.clone(), Asked::Kept),
            (dir.path().join("not-there.cig"), Asked::Kept),
            (script.clone(), Asked::File(no_profile.as_path())),
            (script.clone(), Asked::None),
        ] {
            match warm_as(&script, profile, None, true) {
                Ok(Warmed::Nothing {
                    why, report, from, ..
                }) => {
                    assert_eq!(from, BuiltFrom::None(NoProfile::NotReached));
                    assert_eq!(from.line("s.cig"), None);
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
            match warm_as(&script, Asked::Kept, None, false) {
                Err(Stopped::Failed(d, _)) => assert_eq!(d.code, "E2384"),
                other => panic!("the stand-in is built for another cig: {other:?}"),
            }
            let line = fs::read_to_string(&started).expect("it was started");
            assert!(line.starts_with("--versions --file "), "{line}");
            assert_eq!(line.lines().count(), 1, "{line}");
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
        match warm(&script, Asked::Kept, None) {
            Ok(Warmed::Nothing { why, report, .. }) => {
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

    /// An answer that is whole is taken while its compiler is there: this one ends when it is
    /// told to, and only whoever takes the answer does that. One that is cut short is never
    /// taken, however the compiler ends behind it.
    #[cfg(unix)]
    #[test]
    fn an_answer_is_taken_as_soon_as_it_is_whole_and_never_before() {
        use cig_native::fixture;
        // A machine with no loader has none, and nobody asks a compiler there.
        let of = |arch| fixture::stopping_section(arch, [7; 32], &[0, 1]);
        let Some(section) = Arch::host().and_then(of) else {
            return;
        };
        let dir = tempfile::tempdir().expect("tempdir");
        let section = section.to_bytes().expect("a section");
        let (answer, go) = (dir.path().join("answer"), dir.path().join("go"));
        fs::write(&answer, &section).expect("writes");
        let asks_for = |seconds: u64, body: &str| {
            let within = Within {
                wall: Duration::from_secs(seconds),
                cpu: None,
            };
            let exe = stand_in(dir.path(), body);
            let taken = std::cell::RefCell::new(Vec::new());
            let takes = |section: &[u8]| {
                taken.borrow_mut().push(section.to_vec());
                fs::write(&go, "").expect("lets it go");
            };
            let came = talk_within(&exe, &["bodies"], &[], within, 1 << 20, Some(&takes));
            (came.expect("starts"), taken.into_inner())
        };
        let asks = |body: &str| asks_for(60, body);
        let waits = format!("while [ ! -e '{}' ]; do sleep 0.01; done", go.display());
        let whole = format!("cat '{}'", answer.display());
        // With how it ends behind that: its status is looked at all the same.
        for ends in [0, 4] {
            let _ = fs::remove_file(&go);
            let (came, taken) = asks(&format!("{whole}\n{waits}\necho said >&2\nexit {ends}"));
            assert_eq!(taken, std::slice::from_ref(&section));
            assert_eq!(came.status.and_then(|s| s.code()), Some(ends));
            assert_eq!(
                (came.out.as_slice(), came.err.as_str()),
                (&section[..], "said\n")
            );
        }
        // Cut at any place, and the compiler ended there or not.
        for cut in [
            0,
            1,
            section.len() / 2,
            section.len() - 80,
            section.len() - 1,
        ] {
            for ends in ["kill -9 $$", "exit 0"] {
                let some = format!("head -c {cut} '{}'\n{ends}", answer.display());
                let (came, taken) = asks(&some);
                assert!(taken.is_empty(), "{cut} of {} bytes, {ends}", section.len());
                assert_eq!(came.out, section[..cut]);
            }
        }
        // More behind it: whoever took it learns at the end that it was no answer.
        let _ = fs::remove_file(&go);
        let (came, _) = asks(&format!("{whole}\n{waits}\nprintf more"));
        assert_eq!(came.out, [&section[..], b"more"].concat());
        // One that stays behind it is stopped at its limit all the same. (A machine with much
        // else to do may need a longer one for the answer.)
        let stays = format!("{whole}\nexec sleep 600");
        let mut came = [1, 5, 25].into_iter().map(|limit| asks_for(limit, &stays));
        let came = came.find(|(_, taken)| !taken.is_empty());
        let (came, taken) = came.expect("it answers within 25 seconds");
        assert_eq!(taken, std::slice::from_ref(&section));
        assert!(came.status.is_none(), "it never ended by itself");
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
        // A machine with much else to do may not have come to the
        // compiler's first line within the limit: then with a longer one.
        for (limit, said) in [
            (400, "400 milliseconds"),
            (2_000, "2 seconds"),
            (10_000, "10 seconds"),
        ] {
            let limit = Duration::from_millis(limit);
            let started = std::time::Instant::now();
            let answer = talk(&exe, &["bodies"], b"a module", limit, 1024).expect("starts");
            assert!(answer.status.is_none(), "it never ended by itself");
            assert!(
                started.elapsed() < limit + Duration::from_secs(20),
                "the limit held"
            );
            let want = format!("it did not answer in {said} and was stopped");
            assert_eq!(unusable(&answer, limit, "1 KiB"), Some(want));
            if pid_file.exists() {
                break;
            }
        }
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

    /// `entries` and `bodies` are one command line but for its first
    /// word, and each is handed its own input. Exit status 2 and 3 are
    /// answers to `entries` and failures of `bodies`; status 4 is a
    /// failure of both, and says what the compiler was handed.
    #[cfg(unix)]
    #[test]
    fn exit_status_two_and_three_are_answers_to_entries_alone() {
        let Some(host) = Arch::host() else {
            return;
        };
        let dir = tempfile::tempdir().expect("tempdir");
        let args = dir.path().join("args");
        let exe = |body: &str| {
            stand_in(
                dir.path(),
                &format!("echo \"$*\" > '{}'\n{body}", args.display()),
            )
        };
        let asked = || fs::read_to_string(&args).expect("it was started");
        let failed = |answer: Said| match answer {
            Err(Unanswered::Failed { what, said }) => (what, said),
            other => panic!("a failure: {other:?}"),
        };
        // A compiler that answers with what it was handed, and reports.
        let echo = exe("cat\necho report >&2");
        assert_eq!(
            ask(&echo, Ask::Entries("the text"), None).ok(),
            Some((b"the text".to_vec(), "report\n".to_string()))
        );
        assert_eq!(
            asked(),
            format!("entries --arch {} --report\n", machine(host))
        );
        assert_eq!(
            ask(&echo, Ask::Bodies(b"the module"), None).ok(),
            Some((b"the module".to_vec(), "report\n".to_string()))
        );
        assert_eq!(
            asked(),
            format!("bodies --arch {} --report\n", machine(host))
        );
        // Status 2: a compiler from before `entries`.
        let two = exe("echo 'usage: cig-cherry bodies' >&2\nexit 2");
        assert!(matches!(
            ask(&two, Ask::Entries("the text"), None),
            Err(Unanswered::Unknown)
        ));
        assert_eq!(
            failed(ask(&two, Ask::Bodies(b"the module"), None)),
            (
                "it did not take its command line (exit status 2): usage: cig-cherry bodies"
                    .to_string(),
                "usage: cig-cherry bodies\n".to_string()
            )
        );
        // Status 3: its last line, with nothing a terminal obeys.
        let three = exe("printf 'reading\\nnot \\033[2Jtaken\\n' >&2\nexit 3");
        match ask(&three, Ask::Entries("the text"), None) {
            Err(Unanswered::NotTaken(line)) => assert_eq!(line, "not [2Jtaken"),
            other => panic!("status 3 from `entries`: {other:?}"),
        }
        assert_eq!(
            failed(ask(&three, Ask::Bodies(b"the module"), None)).0,
            "it did not accept the module (exit status 3): not [2Jtaken"
        );
        match ask(&exe("exit 3"), Ask::Entries("the text"), None) {
            Err(Unanswered::NotTaken(line)) => assert_eq!(line, ""),
            other => panic!("status 3 from `entries`: {other:?}"),
        }
        // Status 4, and any other: a failure of either.
        let four = exe("echo 'no such block' >&2\nexit 4");
        assert_eq!(
            failed(ask(&four, Ask::Entries("the text"), None)).0,
            "asked for the typed entries, its generator failed on the script (exit status 4): no such block"
        );
        assert_eq!(
            failed(ask(&four, Ask::Bodies(b"the module"), None)).0,
            "its generator failed on the module (exit status 4): no such block"
        );
        assert_eq!(
            failed(ask(&exe("exit 9"), Ask::Entries("the text"), None)).0,
            "asked for the typed entries, it ended with exit status 9"
        );
    }

    /// A profile goes to both commands the same way: `--profile <N>`
    /// after the command line that was, and the profile's N bytes after
    /// the input that was. Exit status 2 from `bodies` with a profile is
    /// a compiler that takes none; from `entries` it is still a compiler
    /// with no such command, and status 3 still its own answer. A
    /// failure says the compiler was handed a profile too.
    #[cfg(unix)]
    #[test]
    fn a_profile_follows_the_input_and_its_count_is_on_the_command_line() {
        let Some(host) = Arch::host() else {
            return;
        };
        let dir = tempfile::tempdir().expect("tempdir");
        let args = dir.path().join("args");
        let exe = |body: &str| {
            stand_in(
                dir.path(),
                &format!("echo \"$*\" > '{}'\n{body}", args.display()),
            )
        };
        let asked = || fs::read_to_string(&args).expect("it was started");
        let failed = |answer: Said| match answer {
            Err(Unanswered::Failed { what, said }) => (what, said),
            other => panic!("a failure: {other:?}"),
        };
        // Bytes no text holds, so the profile is handed as bytes: a zero,
        // a line's end, and one that is not UTF-8.
        let profile: &[u8] = b"a\0profile\n\xFF";
        // A compiler that answers with what it was handed.
        let echo = exe("cat");
        for (what, command, before) in [
            (Ask::Entries("the text"), "entries", &b"the text"[..]),
            (Ask::Bodies(b"the module"), "bodies", &b"the module"[..]),
        ] {
            let (answer, _) = ask(&echo, what, Some(profile)).expect("answers");
            assert_eq!(answer, [before, profile].concat(), "{command}");
            assert_eq!(
                asked(),
                format!(
                    "{command} --arch {} --report --profile {}\n",
                    machine(host),
                    profile.len()
                )
            );
            // Its last N bytes are the profile, and the rest is the input
            // that was, which is how the compiler takes them apart.
            let (input, last) = answer.split_at(answer.len() - profile.len());
            assert_eq!((input, last), (before, profile), "{command}");
            // With none, neither the command line nor the input gains
            // anything.
            let (answer, _) = ask(&echo, what, None).expect("answers");
            assert_eq!(answer, before, "{command}");
            assert_eq!(
                asked(),
                format!("{command} --arch {} --report\n", machine(host))
            );
        }
        // Status 2. From `bodies` with a profile: the option, and what
        // the compiler wrote is kept. From `bodies` with none, and from
        // `entries` either way, it is what it was.
        let two = exe("echo 'unknown argument `--profile`' >&2\nexit 2");
        match ask(&two, Ask::Bodies(b"the module"), Some(profile)) {
            Err(Unanswered::NoProfile(said)) => {
                assert_eq!(said, "unknown argument `--profile`\n")
            }
            other => panic!("status 2 from `bodies` with a profile: {other:?}"),
        }
        assert_eq!(
            failed(ask(&two, Ask::Bodies(b"the module"), None)).0,
            "it did not take its command line (exit status 2): unknown argument `--profile`"
        );
        for with in [Some(profile), None] {
            assert!(matches!(
                ask(&two, Ask::Entries("the text"), with),
                Err(Unanswered::Unknown)
            ));
        }
        // Status 3: `entries`' own answer with a profile as without, and
        // a failure of `bodies` that says a profile was handed over.
        let three = exe("echo 'the profile is of another module' >&2\nexit 3");
        match ask(&three, Ask::Entries("the text"), Some(profile)) {
            Err(Unanswered::NotTaken(line)) => {
                assert_eq!(line, "the profile is of another module")
            }
            other => panic!("status 3 from `entries`: {other:?}"),
        }
        assert_eq!(
            failed(ask(&three, Ask::Bodies(b"the module"), Some(profile))).0,
            "it did not accept the module with the profile (exit status 3): the profile is of another module"
        );
        // Status 4: a failure of both, on what was handed.
        let four = exe("exit 4");
        assert_eq!(
            failed(ask(&four, Ask::Entries("the text"), Some(profile))).0,
            "asked for the typed entries, its generator failed on the script with the profile (exit status 4)"
        );
        assert_eq!(
            failed(ask(&four, Ask::Bodies(b"the module"), Some(profile))).0,
            "its generator failed on the module with the profile (exit status 4)"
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

    #[test]
    fn a_reader_has_its_time_in_steps() {
        let (to, from) = mpsc::channel();
        std::thread::spawn(move || {
            std::thread::sleep(STREAMS_END / 4);
            let _ = to.send(7);
            // Held for as long as anybody waits: no answer comes, and no end of it.
            std::thread::sleep(3 * STREAMS_END);
        });
        assert_eq!(comes(&from), Some(7));
        let begun = std::time::Instant::now();
        assert_eq!(comes(&from), None);
        assert!(begun.elapsed() >= STREAMS_END * 9 / 10);
        // Whoever is gone isn't waited for.
        let (to, from) = mpsc::channel::<i32>();
        drop(to);
        let begun = std::time::Instant::now();
        assert_eq!(comes(&from), None);
        assert!(begun.elapsed() < STREAMS_END);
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
    fn a_compiler_lists_its_back_ends_a_line_each() {
        let two = |name: &str, generator: &str| (name.to_string(), generator.to_string());
        assert_eq!(
            back_ends(
                b"cig-cherry 0.7.0\nauto 1\nbackend cranelift g-1+cranelift-0.137.3\nbackend flint g-1+flint-1\nimage 00\n"
            ),
            [two("cranelift", "g-1+cranelift-0.137.3"), two("flint", "g-1+flint-1")]
        );
        // From before there was a choice.
        assert_eq!(back_ends(b"cig-cherry 0.6.0\ngenerator g\nauto 1\n"), []);
        // What no entry could name, and what is no such line.
        let long = format!("backend flint {}\n", "g".repeat(cache::GENERATOR_LEN + 1));
        for said in [
            "backend flint\n",
            "backend flint g more\n",
            "backend Flint g\n",
            "backend ../flint g\n",
            "backends flint g\n",
            long.as_str(),
        ] {
            assert_eq!(back_ends(said.as_bytes()), [], "{said:?}");
        }
    }

    #[test]
    fn a_run_that_goes_on_keeps_a_processor_to_itself() {
        let all = std::thread::available_parallelism().map_or(1, |n| n.get());
        assert_eq!(side_by_side(false, Room::Many), all);
        assert_eq!(side_by_side(true, Room::Many), (all - 1).max(1));
        assert_eq!(side_by_side(false, Room::One), 1);
    }

    #[test]
    fn a_back_end_is_chosen_by_a_name_the_compiler_lists() {
        let this = std::env::current_exe().expect("this program");
        let known = |said: &str| Known {
            seen: nativecache::Mark::of(&this).expect("a mark"),
            theirs: Versions {
                built_for: "1.0.0".to_string(),
                lower_version: 1,
                lower_level: 1,
                bytecode: 1,
                section: 1,
                interface: 1,
                generator: "g+cranelift".to_string(),
            },
            maker: [7; cache::MAKER_LEN],
            auto: true,
            running: false,
            tries: false,
            threads: false,
            by: None,
            stored: nativecache::Stored {
                exe: [0; 32],
                said: said.as_bytes().to_vec(),
            },
        };
        let (at, script) = (Path::new("/opt/cig-cherry"), Path::new("x.cig"));
        let lists = "backend cranelift g+cranelift\nbackend flint g+flint\n";
        let taken = |name: Option<&str>| {
            let known = by_name(known(lists), name, at, script).expect("taken");
            (known.by, known.theirs.generator, known.maker)
        };
        // Its own choice is none of ours, and its maker is its file's.
        let maker = [7; cache::MAKER_LEN];
        assert_eq!(taken(None), (None, "g+cranelift".to_string(), maker));
        let flint = (Some("flint".to_string()), "g+flint".to_string(), maker);
        assert_eq!(taken(Some("flint")), flint);
        let refused = |said: &str, name: &str| match by_name(known(said), Some(name), at, script) {
            Err(Stopped::Tin(line)) => line,
            _ => panic!("{name} was taken"),
        };
        assert_eq!(
            refused(lists, "llvm"),
            "/opt/cig-cherry has no back end `llvm`: it has cranelift and flint; nothing was compiled, and x.cig runs as it did before"
        );
        assert_eq!(
            refused("auto 1\n", "flint"),
            "/opt/cig-cherry has no back end `flint`: it lists none, so it is from before there was a choice; nothing was compiled, and x.cig runs as it did before"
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

    #[test]
    fn auto_is_said_by_a_line_of_its_own() {
        for said in [
            "auto 1",
            "cig-cherry 0.6.0\ncigscript 1.26.0\nauto 1\narch x86-64\n",
            "  auto \t 1  \r\ngenerator g",
        ] {
            assert!(says(said.as_bytes(), "auto"), "{said:?}");
        }
        for said in [
            "",
            "auto",
            "auto 2",
            "auto 10",
            "auto 1 2",
            "auto1",
            "automatic 1",
            "generator auto 1",
            "cigscript 1.26.0\narch x86-64\n",
        ] {
            assert!(!says(said.as_bytes(), "auto"), "{said:?}");
        }
        let both = "auto 1\nrunning 1\n";
        assert!(says(both.as_bytes(), "auto") && says(both.as_bytes(), "running"));
        assert!(!says(b"auto 1\n", "running"));
    }

    /// `--auto` ends the command line of a question asked with it, after
    /// the profile's count, and is on no other. What a run is in follows it.
    #[cfg(unix)]
    #[test]
    fn a_question_asked_with_auto_ends_with_it() {
        let Some(host) = Arch::host().map(machine) else {
            return;
        };
        let dir = tempfile::tempdir().expect("tempdir");
        let echo = stand_in(dir.path(), "cat > /dev/null\nprintf '%s' \"$*\"");
        let line_of = |what: Ask<'_>, profile: Option<&[u8]>, auto: bool, running: &[u32]| {
            let how = How {
                auto,
                running,
                tries: None,
                threads: 1,
                unasked: auto,
                by: None,
                soon: None,
            };
            let (answer, _) = ask_as(&echo, what, profile, how).expect("answers");
            String::from_utf8(answer).expect("text")
        };
        let line =
            |what: Ask<'_>, profile: Option<&[u8]>, auto: bool| line_of(what, profile, auto, &[]);
        assert_eq!(
            line_of(Ask::Entries("the text"), Some(b"prof"), true, &[0, 12]),
            format!("entries --arch {host} --report --profile 4 --auto --running 0,12")
        );
        assert_eq!(
            line_of(Ask::Entries("the text"), Some(b"prof"), false, &[0, 12]),
            format!("entries --arch {host} --report --profile 4")
        );
        assert_eq!(
            line(Ask::Entries("the text"), Some(b"prof"), true),
            format!("entries --arch {host} --report --profile 4 --auto")
        );
        assert_eq!(
            line(Ask::Bodies(b"the module"), Some(b"profile"), true),
            format!("bodies --arch {host} --report --profile 7 --auto")
        );
        // How many functions it may make at a time comes last, and where that's one it's not said.
        let made_by = |threads: usize| {
            let how = How {
                auto: true,
                running: &[3],
                tries: Some(5),
                threads,
                ..How::default()
            };
            let what = Ask::Entries("the text");
            let (answer, _) = ask_as(&echo, what, Some(b"prof"), how).expect("answers");
            String::from_utf8(answer).expect("text")
        };
        let least =
            format!("entries --arch {host} --report --profile 4 --auto --running 3 --try 5");
        assert_eq!([0, 1].map(made_by), [least.clone(), least.clone()]);
        assert_eq!(made_by(6), format!("{least} --threads 6"));
        // Without it, what `cig cherry warm` always asked.
        assert_eq!(
            line(Ask::Entries("the text"), Some(b"prof"), false),
            format!("entries --arch {host} --report --profile 4")
        );
        assert_eq!(
            line(Ask::Bodies(b"the module"), None, false),
            format!("bodies --arch {host} --report")
        );
    }

    /// The rule for a compiler nobody asked for, place by place: the
    /// trusted compiler's path and no other where one is there, cig's
    /// own places in their order where none is.
    #[cfg(unix)]
    #[test]
    fn a_compiler_is_started_unasked_from_the_trusted_path_or_cigs_own_places() {
        use nativecache::{Mark, Trusted};
        let dir = tempfile::tempdir().expect("tempdir");
        let place = |name: &str| {
            let folder = dir.path().join(name);
            fs::create_dir_all(&folder).expect("a folder");
            folder
        };
        let (beside, home, user, elsewhere) = (
            place("beside"),
            place("home-bin"),
            place("user-bin"),
            place("elsewhere"),
        );
        let places = [beside.clone(), home.clone(), user.clone()];
        // None anywhere, and none where the name is a folder or a file
        // nobody may execute.
        assert_eq!(unasked_from(None, places.clone()), Err(None));
        fs::create_dir_all(beside.join(EXE)).expect("a folder of that name");
        fs::write(home.join(EXE), "#!/bin/sh\n").expect("a file nobody may execute");
        assert_eq!(unasked_from(None, places.clone()), Err(None));
        fs::remove_dir(beside.join(EXE)).expect("removes");
        fs::remove_file(home.join(EXE)).expect("removes");
        // The third place alone, then the second before it, then the
        // folder of the executable before both. Its maker is not known:
        // no `warm` accepted it.
        let mut wanted = Vec::new();
        for folder in [&user, &home, &beside] {
            let exe = stand_in(folder, "exit 0");
            let got = unasked_from(None, places.clone()).expect("one is there");
            assert_eq!(got.path, exe);
            assert_eq!(got.mark, Mark::of(&exe).expect("its mark"));
            assert_eq!(got.maker, None);
            wanted.push(exe);
        }
        // A trusted compiler elsewhere: that one, whatever cig's own
        // places hold, with its maker while its file is as it was.
        let trusted_exe = stand_in(&elsewhere, "exit 0");
        let mark = Mark::of(&trusted_exe).expect("its mark");
        let trusted = Trusted::new([7; 32], mark, trusted_exe.clone());
        assert_eq!(
            unasked_from(Some(trusted.clone()), places.clone()),
            Ok(Unasked {
                path: trusted_exe.clone(),
                start: trusted_exe.clone(),
                mark,
                maker: Some([7; 32]),
            })
        );
        // A newer file at the trusted path is that compiler updated: it
        // is taken, and its maker is not known until it is hashed.
        stand_in(&elsewhere, "echo newer\nexit 0");
        let newer = Mark::of(&trusted_exe).expect("its mark");
        assert_ne!(newer, mark);
        assert_eq!(
            unasked_from(Some(trusted.clone()), places.clone()),
            Ok(Unasked {
                path: trusted_exe.clone(),
                start: trusted_exe.clone(),
                mark: newer,
                maker: None,
            })
        );
        // A mark the record has seen of that compiler before is that
        // compiler too: its maker is known, whichever of the four it is.
        let both = Trusted {
            older: vec![newer],
            ..trusted.clone()
        };
        let known = unasked_from(Some(both), places.clone()).expect("taken");
        assert_eq!((known.mark, known.maker), (newer, Some([7; 32])));
        // The trusted compiler is gone, as it is when somebody puts cig
        // into another folder: cig's own places are looked in as if none
        // were trusted, and what lies there is hashed before it's known.
        fs::remove_file(&trusted_exe).expect("removes");
        for exe in wanted.iter().rev() {
            let got = unasked_from(Some(trusted.clone()), places.clone());
            let got = got.expect("one of cig's own");
            assert_eq!((&got.path, got.maker), (exe, None));
            fs::remove_file(exe).expect("removes");
        }
        assert_eq!(unasked_from(Some(trusted), places.clone()), Err(None));
    }

    /// A compiler another user could replace is passed over, and said.
    #[cfg(unix)]
    #[test]
    fn a_compiler_another_user_could_replace_is_not_started_unasked() {
        use nativecache::{Mark, Trusted, Unstarted};
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &Path, mode: u32| {
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("chmod");
        };
        let dir = tempfile::tempdir().expect("tempdir");
        let (first, second) = (dir.path().join("first"), dir.path().join("second"));
        fs::create_dir_all(&first).expect("a folder");
        fs::create_dir_all(&second).expect("a folder");
        mode(&first, 0o755);
        mode(&second, 0o755);
        let exe = stand_in(&first, "exit 0");
        let places = [first.clone(), second.clone()];
        assert!(unasked_from(None, places.clone()).is_ok());
        // This process's own group may write both: a umask of 002 leaves
        // that on every file a user makes.
        mode(&exe, 0o775);
        mode(&first, 0o775);
        assert!(unasked_from(None, places.clone()).is_ok());
        // Anyone may write the file.
        mode(&exe, 0o757);
        let anyone = "can be written by anyone";
        assert_eq!(
            nativecache::unasked_mark(&exe),
            Err(Unstarted::Others(anyone))
        );
        assert_eq!(
            unasked_from(None, places.clone()),
            Err(Some((exe.clone(), anyone)))
        );
        // And a trusted compiler is held to the same.
        let trusted = Trusted::new([7; 32], Mark::of(&exe).expect("its mark"), exe.clone());
        assert_eq!(
            unasked_from(Some(trusted), places.clone()),
            Err(Some((exe.clone(), anyone)))
        );
        // Anyone may write the folder it lies in: another file can be
        // put in its place.
        mode(&exe, 0o755);
        mode(&first, 0o777);
        let folder = "lies in a folder anyone can write";
        assert_eq!(
            unasked_from(None, places.clone()),
            Err(Some((exe.clone(), folder)))
        );
        // Sticky, as `/tmp` is: still a folder anyone can make files in.
        mode(&first, 0o1777);
        assert_eq!(
            unasked_from(None, places.clone()),
            Err(Some((exe.clone(), folder)))
        );
        // One that is passed over does not hide one that is not: the
        // next place is looked at, and nothing is said of the first.
        let other = stand_in(&second, "exit 0");
        assert_eq!(
            unasked_from(None, places.clone()).map(|taken| taken.path),
            Ok(other)
        );
        mode(&first, 0o755);
        // Root's own, where this system has a shell there: a file and a
        // folder of root's that nobody else writes pass for every user.
        let shell = Path::new("/bin/sh");
        if shell.is_file() {
            assert!(nativecache::unasked_mark(shell).is_ok());
        }
    }

    /// An empty or relative `CIGSCRIPT_HOME` or `HOME` names no place of
    /// cig's own: it would be a folder under the one the run was started
    /// in.
    #[test]
    fn a_place_of_cigs_own_is_absolute_as_it_is_given() {
        let _lock = crate::burn::test_env_lock();
        let names = ["CIGSCRIPT_HOME", "HOME", "USERPROFILE"];
        let old = names.map(std::env::var_os);
        let beside = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf))
            .expect("this test's own folder");
        let absolute = std::env::temp_dir().join("a-home");
        std::env::set_var("CIGSCRIPT_HOME", &absolute);
        std::env::set_var("HOME", &absolute);
        assert_eq!(
            own_places().collect::<Vec<_>>(),
            [
                beside.clone(),
                absolute.join("bin"),
                absolute.join(".cigscript").join("bin")
            ]
        );
        for (home, user) in [("", ""), ("state", "."), ("./state", "home/me")] {
            std::env::set_var("CIGSCRIPT_HOME", home);
            std::env::set_var("HOME", user);
            assert_eq!(
                own_places().collect::<Vec<_>>(),
                std::slice::from_ref(&beside),
                "{home:?} {user:?}"
            );
        }
        std::env::remove_var("CIGSCRIPT_HOME");
        std::env::remove_var("HOME");
        std::env::remove_var("USERPROFILE");
        assert_eq!(own_places().collect::<Vec<_>>(), [beside]);
        for (name, old) in names.iter().zip(old) {
            match old {
                Some(old) => std::env::set_var(name, old),
                None => std::env::remove_var(name),
            }
        }
    }

    #[test]
    fn a_look_that_stopped_leaves_the_line_cherry_warm_would_say() {
        let script = Path::new("s.cig");
        let compiler = Path::new("/opt/bin/cig-cherry");
        let failed = compiler_failed(
            compiler,
            "it ended with exit status 9",
            String::new(),
            script,
        );
        assert_eq!(
            failure_of(&failed).as_deref(),
            Some("/opt/bin/cig-cherry failed on s.cig: it ended with exit status 9")
        );
        let moved = Stopped::Moved {
            others: 2,
            stopped: Box::new(Stopped::Tin("the disk is full".to_string())),
        };
        assert_eq!(failure_of(&moved).as_deref(), Some("the disk is full"));
        let e = std::io::Error::other("no such loader");
        let missing = Stopped::Missing(missing(Some((compiler, &e))));
        assert_eq!(
            failure_of(&missing).as_deref(),
            Some("cig cherry warm needs cig-cherry, and /opt/bin/cig-cherry cannot be started: no such loader")
        );
        // The script's own: its next run says it, and no line is kept.
        let usage = Stopped::Usage(crate::diagnostics::usage("cannot read s.cig"));
        assert_eq!(failure_of(&usage), None);
        let unchecked = Stopped::Unchecked {
            source: String::new(),
            errors: Vec::new(),
            parsed: true,
        };
        assert_eq!(failure_of(&unchecked), None);
    }

    /// With raised rights the process reads nothing, starts nothing and
    /// makes nothing, as `cig cherry warm` does.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn the_process_nobody_asked_for_does_nothing_with_raised_rights() {
        let home = Home::new();
        let script = home.tmp.path().join("s.cig");
        fs::write(&script, SCRIPT).expect("writes");
        assert_eq!(
            warm_unasked_as(&script, true, Room::Many, &[], None),
            Looked::NotAsked("raised rights")
        );
        assert!(!home.tmp.path().join("home").exists());
        assert!(!home.tmp.path().join("keys").exists());
        // With ordinary rights and nothing kept for the script: the lock
        // is taken and let go, and nothing else is made.
        assert_eq!(
            warm_unasked_as(&script, false, Room::One, &[], None),
            Looked::NotAsked("no module is kept")
        );
        // Without room for a compiler it goes no further than its settings.
        let full = Looked::NotAsked("there is too little memory left");
        assert_eq!(warm_unasked_as(&script, false, Room::None, &[], None), full);
        assert_eq!(try_unasked_as(&script, false, Room::None, &[], 0), full);
        // A process that a test beside this one starts has it too, until it is another program.
        let began = std::time::Instant::now();
        while !matches!(nativecache::warming(), Ok(Some(_))) {
            let waited = began.elapsed();
            assert!(waited < Duration::from_secs(10), "the lock was let go");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(nativecache::last_failure().is_none());
    }

    /// What a compiler asked with `--auto` answers where nothing pays: a
    /// section with no code that names the module cig keeps. The format
    /// writes one and reads it back, and nothing else is taken for it.
    #[test]
    fn nothing_pays_is_a_section_with_no_code_that_names_the_kept_module() {
        let Some(host) = Arch::host() else {
            return;
        };
        let module = lowered(SCRIPT);
        let hash = cig_bytecode::module_hash(&module).expect("a module's hash");
        let nothing = |module: [u8; 32]| {
            Section {
                arch: host,
                module,
                code: Vec::new(),
                entries: Vec::new(),
                sites: Vec::new(),
                bodies: Vec::new(),
                rule: Rule::Loops,
            }
            .to_bytes()
            .expect("the format writes a section with no code")
        };
        assert!(nothing_pays(&nothing(hash), &module));
        // Of another module: the compiler lowered the text otherwise, and
        // the bodies of the kept module are asked for.
        assert!(!nothing_pays(&nothing([9; 32]), &module));
        // No byte at all names no module.
        assert!(!nothing_pays(&[], &module));
        // A section with code is an answer to keep, or to refuse.
        let with_code = section(host, hash, &[(0, 0), (1, 8)])
            .to_bytes()
            .expect("a section");
        assert!(!nothing_pays(&with_code, &module));
        // Bytes that are no section, and a module that has no hash.
        assert!(!nothing_pays(b"nothing pays", &module));
        assert!(!nothing_pays(&nothing(hash), b"no module"));
        // To a `warm` a person typed it is what it always was: no answer.
        assert_eq!(
            accept(&nothing(hash), &module, Ask::Entries(SCRIPT)),
            Err(
                "its section holds no body: a compiler with nothing to give answers nothing"
                    .to_string()
            )
        );
    }

    /// What may pass leaves a try; everything else is a verdict.
    #[cfg(unix)]
    #[test]
    fn a_start_that_failed_for_want_of_room_may_pass_and_no_other_does() {
        use std::os::unix::process::ExitStatusExt;
        for errno in [
            libc::EAGAIN,
            libc::ENOMEM,
            libc::EMFILE,
            libc::ENFILE,
            libc::ENOSPC,
            libc::EDQUOT,
        ] {
            assert!(
                may_pass(&std::io::Error::from_raw_os_error(errno)),
                "{errno}"
            );
        }
        for errno in [
            libc::ENOENT,
            libc::EACCES,
            libc::ENOEXEC,
            libc::ELOOP,
            libc::EPERM,
        ] {
            assert!(
                !may_pass(&std::io::Error::from_raw_os_error(errno)),
                "{errno}"
            );
        }
        assert!(!may_pass(&std::io::Error::other("no such loader")));
        // Out of time is the kernel's stop at the CPU limit, and nothing
        // else a compiler can end by.
        assert!(out_of_time(ExitStatus::from_raw(libc::SIGXCPU)));
        assert!(out_of_time(ExitStatus::from_raw(libc::SIGKILL)));
        assert!(!out_of_time(ExitStatus::from_raw(libc::SIGSEGV)));
        assert!(!out_of_time(ExitStatus::from_raw(4 << 8)));
        assert!(!out_of_time(ExitStatus::from_raw(0)));
        // `talk` says which it was: a file that is no program is no want
        // of room, and a compiler that does not answer in time may pass.
        let dir = tempfile::tempdir().expect("tempdir");
        PASSES.with(|passes| passes.set(false));
        let none = talk(
            &dir.path().join("none"),
            &["--versions"],
            &[],
            Duration::from_secs(5),
            64,
        );
        assert!(none.is_err());
        assert!(!PASSES.with(std::cell::Cell::get));
        let slow = stand_in(dir.path(), "exec sleep 20");
        let answer = talk(&slow, &["--versions"], &[], Duration::from_millis(300), 64);
        assert!(answer.is_ok_and(|answer| answer.status.is_none()));
        assert!(PASSES.with(std::cell::Cell::get));
        PASSES.with(|passes| passes.set(false));
        let quick = stand_in(dir.path(), "exit 4");
        let answer = talk(&quick, &["--versions"], &[], Duration::from_secs(20), 64);
        assert!(answer.is_ok_and(|answer| answer.status.is_some()));
        assert!(!PASSES.with(std::cell::Cell::get));
    }

    /// The two limits, for a compiler a person waits for and for one
    /// nobody waits for.
    #[test]
    fn a_person_waits_by_the_clock_and_nobody_by_the_compilers_own_time() {
        let _lock = crate::burn::test_env_lock();
        let old = std::env::var_os(LIMIT_HOOK);
        std::env::remove_var(LIMIT_HOOK);
        let by_hand = |most| within(most, false);
        let unasked = |most| within(most, true);
        assert_eq!(
            by_hand(VERSIONS_LIMIT),
            Within {
                wall: Duration::from_secs(10),
                cpu: None
            }
        );
        assert_eq!(
            by_hand(BODIES_LIMIT),
            Within {
                wall: Duration::from_secs(60),
                cpu: None
            }
        );
        assert_eq!(
            unasked(VERSIONS_LIMIT),
            Within {
                wall: Duration::from_secs(3600),
                cpu: Some(10)
            }
        );
        assert_eq!(
            unasked(BODIES_LIMIT),
            Within {
                wall: Duration::from_secs(3600),
                cpu: Some(60)
            }
        );
        // A test's hook shortens both, and a CPU limit is a whole second
        // at the least.
        std::env::set_var(LIMIT_HOOK, "400");
        assert_eq!(
            unasked(BODIES_LIMIT),
            Within {
                wall: Duration::from_millis(400),
                cpu: Some(1)
            }
        );
        std::env::set_var(LIMIT_HOOK, "2500");
        assert_eq!(unasked(BODIES_LIMIT).cpu, Some(3));
        match old {
            Some(old) => std::env::set_var(LIMIT_HOOK, old),
            None => std::env::remove_var(LIMIT_HOOK),
        }
    }

    /// A link is followed before it is judged: the file and the folder
    /// that are checked are the ones the link ends at, the link's own
    /// folder is checked too, and what is started is the path the checks
    /// were made on.
    #[cfg(unix)]
    #[test]
    fn a_link_is_followed_before_it_is_judged() {
        use nativecache::Mark;
        use std::os::unix::fs::{symlink, PermissionsExt};
        let mode = |path: &Path, mode: u32| {
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("chmod");
        };
        let dir = tempfile::tempdir().expect("tempdir");
        let folder = |name: &str| {
            let folder = dir.path().join(name);
            fs::create_dir_all(&folder).expect("a folder");
            mode(&folder, 0o755);
            folder
        };
        let (own, real_at, loose) = (folder("own"), folder("real"), folder("loose"));
        let real = stand_in(&real_at, "exit 0");
        let named = own.join(EXE);
        let places = [own.clone()];
        let relink = |to: &Path| {
            let _ = fs::remove_file(&named);
            symlink(to, &named).expect("links");
        };
        // A link to a compiler of the user's own, in a folder of the
        // user's own: taken under its name, started by where it ends.
        relink(&real);
        let taken = unasked_from(None, places.clone()).expect("taken");
        assert_eq!(taken.path, named);
        assert_eq!(taken.start, fs::canonicalize(&real).expect("resolves"));
        assert_ne!(taken.start, taken.path);
        assert_eq!(taken.mark, Mark::of(&real).expect("its mark"));
        // Through a second link, the same.
        let hop = dir.path().join("hop");
        symlink(&real, &hop).expect("links");
        relink(&hop);
        let taken = unasked_from(None, places.clone()).expect("taken");
        assert_eq!(taken.start, fs::canonicalize(&real).expect("resolves"));
        // The link ends in a folder anyone can write: the folder that is
        // checked is that one, and not the link's.
        let other = stand_in(&loose, "exit 0");
        mode(&loose, 0o777);
        relink(&other);
        assert_eq!(
            unasked_from(None, places.clone()),
            Err(Some((named.clone(), "lies in a folder anyone can write")))
        );
        // It ends at a file anyone can write.
        mode(&loose, 0o755);
        mode(&other, 0o757);
        assert_eq!(
            unasked_from(None, places.clone()),
            Err(Some((named.clone(), "can be written by anyone")))
        );
        // The link's own folder is one anyone can write: another link
        // can be put in its place.
        mode(&other, 0o755);
        assert!(unasked_from(None, places.clone()).is_ok());
        mode(&own, 0o777);
        assert_eq!(
            unasked_from(None, places.clone()),
            Err(Some((named.clone(), "lies in a folder anyone can write")))
        );
        mode(&own, 0o755);
        // A link that leads nowhere, or to a folder, is no compiler.
        relink(&dir.path().join("nothing"));
        assert_eq!(unasked_from(None, places.clone()), Err(None));
        relink(&real_at);
        assert_eq!(unasked_from(None, places.clone()), Err(None));
        // A plain file is started by its own name.
        let _ = fs::remove_file(&named);
        let plain = stand_in(&own, "exit 0");
        let taken = unasked_from(None, places).expect("taken");
        assert_eq!((taken.path, taken.start), (plain.clone(), plain));
    }

    #[test]
    fn a_path_is_in_one_of_cigs_own_places_by_the_folder_it_names() {
        let beside = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf))
            .expect("this test's own folder");
        assert!(own_place(&beside.join(EXE)));
        assert!(!own_place(&beside.join("deeper").join(EXE)));
        assert!(!own_place(Path::new("/opt/checkout/bin/cig-cherry")));
        assert!(!own_place(Path::new("cig-cherry")));
    }

    #[test]
    fn the_status_of_a_compiler_out_of_time_on_windows_is_the_systems_word_for_it() {
        // As the system's headers have them.
        assert_eq!(OUT_OF_TIME, [0xC000_0044, 0x718]);
        #[cfg(windows)]
        {
            use std::os::windows::process::ExitStatusExt;
            use windows_sys::Win32::Foundation::ERROR_NOT_ENOUGH_QUOTA;
            assert_eq!(OUT_OF_TIME[1], ERROR_NOT_ENOUGH_QUOTA);
            for ended in OUT_OF_TIME {
                assert!(out_of_time(ExitStatus::from_raw(ended)), "{ended:#x}");
            }
            // A crash, a status of the compiler's own and a good end are
            // none of them out of time.
            for other in [0xC000_0005, 4, 1, 0] {
                assert!(!out_of_time(ExitStatus::from_raw(other)), "{other:#x}");
            }
            let pass = std::io::Error::from_raw_os_error(ERROR_NOT_ENOUGH_QUOTA as i32);
            assert!(may_pass(&pass));
            assert!(!may_pass(&std::io::Error::from_raw_os_error(2)));
        }
    }

    /// What says that a process is the starter of the test below.
    #[cfg(windows)]
    const UNASKED_VAR: &str = "CIG_TEST_UNASKED_START";

    /// What the starter writes to its compiler's standard input: a
    /// compiler is started with an empty environment, so nothing else
    /// tells the helper below that it is one.
    #[cfg(windows)]
    const ASKED: &[u8] = b"cig asks what you were started as\n";

    /// This test program, to run the one test `name` of this module that
    /// is a helper.
    #[cfg(windows)]
    fn helper_args(name: &str) -> [String; 4] {
        [
            "--ignored".to_string(),
            "--exact".to_string(),
            format!("cherry::tests::{name}"),
            "--nocapture".to_string(),
        ]
    }

    /// Not a test of its own: the process nobody waits for, as
    /// `cig cherry __warm --background` is one. It gives way and starts
    /// a compiler through the one function that starts compilers, held
    /// to sixty seconds of processor time.
    #[cfg(windows)]
    #[test]
    #[ignore = "a helper the test beside it runs as a child"]
    fn helper_starts_a_compiler_nobody_waits_for() {
        if std::env::var(UNASKED_VAR).as_deref() != Ok("starter") {
            return;
        }
        crate::cli::give_way();
        let before = crate::cli::own_job();
        let this = std::env::current_exe().expect("this");
        let args = helper_args("helper_is_a_compiler_nobody_waits_for");
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let within = Within {
            wall: Duration::from_secs(120),
            cpu: Some(60),
        };
        let answer = talk_within(&this, &args, ASKED, within, 1 << 20, None).expect("starts");
        // The one who asks is in no job for it: what it was in, it is in.
        assert_eq!(crate::cli::own_job(), before, "the starter's own job");
        let said = String::from_utf8_lossy(&answer.out).to_string();
        assert!(
            answer.status.is_some_and(|status| status.success()) && said.contains("1 passed"),
            "what was started: {:?}\n{said}\n{}",
            answer.status,
            answer.err
        );
    }

    /// Not a test of its own: the compiler of the helper above, which
    /// says what it was started as. Run in any other way it reads no such
    /// question and does nothing.
    #[cfg(windows)]
    #[test]
    #[ignore = "a helper the test beside it runs as a child"]
    fn helper_is_a_compiler_nobody_waits_for() {
        use std::io::{IsTerminal, Read};
        use windows_sys::Win32::System::JobObjects::{
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_PRIORITY_CLASS,
            JOB_OBJECT_LIMIT_PROCESS_TIME,
        };
        use windows_sys::Win32::System::Threading::IDLE_PRIORITY_CLASS;
        let stdin = std::io::stdin();
        if stdin.is_terminal() {
            return;
        }
        let mut asked = Vec::new();
        let _ = stdin
            .lock()
            .take(ASKED.len() as u64)
            .read_to_end(&mut asked);
        if asked != ASKED {
            return;
        }
        // A compiler is put into its job a moment after it is started.
        assert!(
            crate::cli::in_its_job_within(Duration::from_secs(30)),
            "in no job with a limit on its time: {:?}",
            crate::cli::own_job()
        );
        let was = crate::cli::started_as();
        // It gives way: the idle class, from its starter, and the job
        // holds it there when it asks for more.
        assert_eq!(was.class, IDLE_PRIORITY_CLASS, "{was:?}");
        let (flags, class, time) = was.job.clone().expect("it is in a job");
        let has = |flag: u32| flags & flag != 0;
        assert!(has(JOB_OBJECT_LIMIT_PRIORITY_CLASS), "{was:?}");
        assert_eq!(class, IDLE_PRIORITY_CLASS, "{was:?}");
        assert_eq!(was.raised, IDLE_PRIORITY_CLASS, "it cannot raise itself");
        // Its processor time has the kernel's limit: sixty seconds, and
        // nothing of its starter's.
        assert!(has(JOB_OBJECT_LIMIT_PROCESS_TIME), "{was:?}");
        assert_eq!(time, 600_000_000, "{was:?}");
        // And the job is not one that ends with its starter.
        assert!(!has(JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE), "{was:?}");
        // No window: its starter has no console, and it was given none
        // with a window of its own.
        assert!(!was.window, "a console window of its own");
    }

    /// What decision 0009 asks of a compiler nobody waits for, on
    /// Windows: read by the compiler itself, started as cig starts one.
    #[cfg(windows)]
    #[test]
    fn a_compiler_nobody_waits_for_is_idle_in_a_job_with_a_limit_and_has_no_window() {
        let this = std::env::current_exe().expect("this");
        let mut starter = Command::new(this);
        starter
            .args(helper_args("helper_starts_a_compiler_nobody_waits_for"))
            .env(UNASKED_VAR, "starter");
        // As a run starts the process: with no console.
        crate::cli::prepare_detached(&mut starter);
        starter.stdout(Stdio::piped()).stderr(Stdio::piped());
        let out = starter.output().expect("starts");
        let said = String::from_utf8_lossy(&out.stdout).to_string();
        assert!(
            out.status.success() && said.contains("1 passed"),
            "the starter: {:?}\n{said}\n{}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
    }
}
