// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! A stand-in for `cig-cherry`, for the tests that need a compiler to start
//! (`tests/cherry.rs`): a program of this workspace, so that the same tests
//! run on every system cig keeps native code on. It is a crate of its own
//! that depends on nothing, and `tests/cherry.rs` has cargo build it when
//! it is not there: no release ships it, and no `cargo install` of cig
//! installs it.
//!
//! What it does is written behind its own bytes, as a test put it there
//! ([`TRAILER`]): a copy of this program with a recipe after it is one
//! compiler, and a copy with another recipe is another file with another
//! hash, as two builds of a compiler are. A copy with no recipe exits 2.
//!
//! A recipe is lines. `log FILE` names the file each start appends its
//! arguments to. `[NAME]` begins the steps for a first argument `NAME`
//! (`--versions`, `entries`, `bodies`); a first argument with no steps
//! exits 2. A step is a word and the rest of its line:
//!
//! | step | does |
//! |---|---|
//! | `print TEXT` | `TEXT` and a newline on standard output |
//! | `say TEXT` | the same on standard error; `{1}` is the first argument |
//! | `swallow` | reads standard input to its end |
//! | `keep FILE` | writes standard input to `FILE` |
//! | `give FILE` | writes `FILE` to standard output |
//! | `image FILE` | prints `image ` and the text of `FILE` |
//! | `zeros out N`, `zeros err N` | writes `N` zero bytes |
//! | `exit N` | ends with status `N` |
//! | `vars FILE` | writes its environment to `FILE`, a `NAME=VALUE` a line |
//! | `pid FILE` | writes its process id to `FILE` |
//! | `sleep SECONDS` | waits |
//! | `die` | ends as a process that was killed does |
//! | `with-profile` … `end` | the steps between, where an argument is `--profile` |
//! | `frame ALL⇥BEFORE⇥PROFILE⇥EXPECTED` | splits standard input at the profile the arguments give the length of |
//! | `rewrite-self` | puts another build where its own file is |
//! | `env NAME=VALUE` | a variable for the next `run` |
//! | `run FOLDER⇥OUTPUT⇥PROGRAM⇥ARGUMENT…` | starts a program with those variables alone and waits |
//!
//! In `TEXT`, `\n`, `\t`, `\\` and `\xHH` are the bytes they name. A line
//! that is empty, `:`, `true` or begins with `#` does nothing. Arguments of
//! one step are apart by a tab (⇥). The status is the last step's.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// What ends a file that holds a recipe: the recipe's length as eight
/// bytes, least first, and then these.
const TRAILER: &[u8; 8] = b"cig\0cook";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(own) = own_file() else {
        std::process::exit(2);
    };
    let Some((program, recipe)) = split(&own.1) else {
        std::process::exit(2);
    };
    let recipe = String::from_utf8_lossy(recipe).to_string();
    let mut run = Run {
        args,
        own: own.0,
        program: program.to_vec(),
        recipe: recipe.clone(),
        vars: Vec::new(),
    };
    let mut steps = None;
    for line in recipe.lines() {
        if let Some(file) = line.strip_prefix("log ") {
            run.log(Path::new(file));
        } else if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            // The first section of the name is the one that answers.
            match (&steps, run.args.first()) {
                (None, Some(first)) if first == name => steps = Some(Vec::new()),
                (Some(_), _) => break,
                _ => {}
            }
        } else if let Some(steps) = &mut steps {
            steps.push(line);
        }
    }
    let Some(steps) = steps else {
        std::process::exit(2);
    };
    let status = run.steps(&steps);
    let _ = std::io::stdout().flush();
    std::process::exit(status);
}

/// This program's own file and its bytes, read before anything else is
/// done, a step that replaces the file included.
fn own_file() -> Option<(PathBuf, Vec<u8>)> {
    let path = std::env::current_exe().ok()?;
    let bytes = fs::read(&path).ok()?;
    Some((path, bytes))
}

/// A file's bytes as the program before the recipe, and the recipe.
fn split(file: &[u8]) -> Option<(&[u8], &[u8])> {
    let end = file.len().checked_sub(TRAILER.len() + 8)?;
    if &file[end + 8..] != TRAILER {
        return None;
    }
    let len = u64::from_le_bytes(file[end..end + 8].try_into().ok()?);
    let start = end.checked_sub(usize::try_from(len).ok()?)?;
    Some((&file[..start], &file[start..end]))
}

/// A program's bytes with `recipe` behind them.
fn joined(program: &[u8], recipe: &str) -> Vec<u8> {
    let mut file = program.to_vec();
    file.extend_from_slice(recipe.as_bytes());
    file.extend_from_slice(&(recipe.len() as u64).to_le_bytes());
    file.extend_from_slice(TRAILER);
    file
}

struct Run {
    args: Vec<String>,
    own: PathBuf,
    program: Vec<u8>,
    recipe: String,
    vars: Vec<(String, String)>,
}

impl Run {
    fn log(&self, file: &Path) {
        let line = format!("{}\n", self.args.join(" "));
        if let Ok(mut log) = fs::OpenOptions::new().create(true).append(true).open(file) {
            let _ = log.write_all(line.as_bytes());
        }
    }

    /// Run `steps`: the status of the last one, or of an `exit`.
    fn steps(&mut self, steps: &[&str]) -> i32 {
        let mut status = 0;
        let mut at = 0;
        while at < steps.len() {
            let line = steps[at].trim_start();
            at += 1;
            if line == "with-profile" {
                let end = steps[at..].iter().position(|l| l.trim() == "end");
                let end = end.map_or(steps.len(), |end| at + end);
                if self.args.iter().any(|a| a == "--profile") {
                    status = self.steps(&steps[at..end]);
                }
                at = (end + 1).min(steps.len());
                continue;
            }
            status = self.step(line);
        }
        status
    }

    fn step(&mut self, line: &str) -> i32 {
        let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
        let failed = |what: &str, e: std::io::Error| {
            eprintln!("stand-in: {what}: {e}");
            1
        };
        match word {
            "" | ":" | "true" => 0,
            _ if word.starts_with('#') => 0,
            "print" => {
                let mut out = std::io::stdout();
                let text = [&text(rest)[..], b"\n"].concat();
                out.write_all(&text).and_then(|()| out.flush()).is_err() as i32
            }
            "say" => {
                let first = self.args.first().map_or("", String::as_str);
                let text = [&text(&rest.replace("{1}", first))[..], b"\n"].concat();
                std::io::stderr().write_all(&text).is_err() as i32
            }
            "swallow" => {
                let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
                0
            }
            "keep" => match fs::File::create(rest) {
                Ok(mut file) => std::io::copy(&mut std::io::stdin(), &mut file).is_err() as i32,
                Err(e) => failed(rest, e),
            },
            "give" => match fs::read(rest) {
                Ok(bytes) => {
                    let mut out = std::io::stdout();
                    out.write_all(&bytes).and_then(|()| out.flush()).is_err() as i32
                }
                Err(e) => failed(rest, e),
            },
            "image" => match fs::read_to_string(rest) {
                Ok(said) => {
                    println!("image {}", said.trim_end_matches('\n'));
                    0
                }
                Err(e) => {
                    println!("image ");
                    failed(rest, e)
                }
            },
            "zeros" => {
                let (to, n) = rest.split_once(' ').unwrap_or((rest, "0"));
                let zeros = vec![0u8; n.trim().parse().unwrap_or(0)];
                let wrote = match to {
                    "err" => std::io::stderr().write_all(&zeros),
                    _ => {
                        let mut out = std::io::stdout();
                        out.write_all(&zeros).and_then(|()| out.flush())
                    }
                };
                wrote.is_err() as i32
            }
            "exit" => {
                let _ = std::io::stdout().flush();
                std::process::exit(rest.trim().parse().unwrap_or(2))
            }
            "vars" => {
                let line = |(name, value): (std::ffi::OsString, std::ffi::OsString)| {
                    format!("{}={}\n", name.to_string_lossy(), value.to_string_lossy())
                };
                let all: String = std::env::vars_os().map(line).collect();
                match fs::write(rest, all) {
                    Ok(()) => 0,
                    Err(e) => failed(rest, e),
                }
            }
            "pid" => match fs::write(rest, format!("{}\n", std::process::id())) {
                Ok(()) => 0,
                Err(e) => failed(rest, e),
            },
            "sleep" => {
                let seconds = rest.trim().parse().unwrap_or(0);
                std::thread::sleep(std::time::Duration::from_secs(seconds));
                0
            }
            "die" => die(),
            "frame" => self.frame(rest),
            "rewrite-self" => match self.rewrite() {
                Ok(()) => 0,
                Err(e) => failed("rewrite-self", e),
            },
            "env" => {
                let (name, value) = rest.split_once('=').unwrap_or((rest, ""));
                self.vars.push((name.to_string(), value.to_string()));
                0
            }
            "run" => self.run(rest),
            other => {
                eprintln!("stand-in: no step `{other}`");
                2
            }
        }
    }

    /// Standard input is what the compiler was handed: the module, and
    /// behind it the profile, whose length follows `--profile`. All of it
    /// goes to `ALL`, the bytes before the profile to `BEFORE` and the
    /// profile to `PROFILE`, which has to be `EXPECTED`'s bytes. With no
    /// `--profile` all of it is `BEFORE`, and there is no `PROFILE`.
    fn frame(&self, rest: &str) -> i32 {
        let files: Vec<&str> = rest.split('\t').collect();
        let [all, before, profile, expected] = files[..] else {
            eprintln!("stand-in: frame takes four files");
            return 2;
        };
        let at = self.args.iter().position(|a| a == "--profile");
        let n = at.and_then(|at| self.args.get(at + 1));
        let mut bytes = Vec::new();
        let _ = std::io::stdin().read_to_end(&mut bytes);
        let _ = fs::write(all, &bytes);
        let _ = fs::remove_file(profile);
        let Some(n) = n else {
            return fs::write(before, &bytes).is_err() as i32;
        };
        let cut = n
            .parse()
            .ok()
            .and_then(|n: usize| bytes.len().checked_sub(n));
        let cut = cut.unwrap_or(0);
        let _ = fs::write(before, &bytes[..cut]);
        let _ = fs::write(profile, &bytes[cut..]);
        if fs::read(expected).ok().as_deref() != Some(&bytes[cut..]) {
            eprintln!("the last {n} bytes of standard input are not the profile");
            std::process::exit(3);
        }
        0
    }

    /// Another build where this one's file is: the same program, with a
    /// line more in its recipe. Written beside and moved in. Where a
    /// running program's file cannot be written over, the old one is
    /// moved aside first.
    fn rewrite(&self) -> std::io::Result<()> {
        let recipe = format!("{}# another build\n", self.recipe);
        let next = with_end(&self.own, ".next");
        fs::write(&next, joined(&self.program, &recipe))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&next, fs::Permissions::from_mode(0o755))?;
        }
        if cfg!(windows) {
            fs::rename(&self.own, with_end(&self.own, ".old"))?;
        }
        fs::rename(&next, &self.own)
    }

    /// Start a program in a folder, with the variables `env` named and no
    /// others but those the system itself needs, both its outputs in one
    /// file, and wait for it.
    fn run(&mut self, rest: &str) -> i32 {
        let mut parts = rest.split('\t');
        let (Some(folder), Some(output), Some(program)) =
            (parts.next(), parts.next(), parts.next())
        else {
            eprintln!("stand-in: run takes a folder, a file and a program");
            return 2;
        };
        let Ok(out) = fs::File::create(output) else {
            return 1;
        };
        let Ok(err) = out.try_clone() else {
            return 1;
        };
        let mut command = Command::new(program);
        command
            .args(parts)
            .current_dir(folder)
            .env_clear()
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(err);
        for name in ["SystemRoot", "SystemDrive", "windir", "TEMP", "TMP"] {
            if let (true, Some(value)) = (cfg!(windows), std::env::var_os(name)) {
                command.env(name, value);
            }
        }
        command.envs(self.vars.drain(..));
        match command.status() {
            Ok(status) => status.code().unwrap_or(1),
            Err(e) => {
                eprintln!("stand-in: {program}: {e}");
                127
            }
        }
    }
}

/// `path` with `end` after its last part.
fn with_end(path: &Path, end: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(end);
    PathBuf::from(name)
}

/// The bytes a step's text names.
fn text(said: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(said.len());
    let bytes = said.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        let (byte, took) = match (bytes[at], bytes.get(at + 1)) {
            (b'\\', Some(b'n')) => (b'\n', 2),
            (b'\\', Some(b't')) => (b'\t', 2),
            (b'\\', Some(b'\\')) => (b'\\', 2),
            (b'\\', Some(b'x')) => {
                let hex = said.get(at + 2..at + 4);
                match hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
                    Some(byte) => (byte, 4),
                    None => (b'\\', 1),
                }
            }
            (byte, _) => (byte, 1),
        };
        out.push(byte);
        at += took;
    }
    out
}

/// End as a process that was killed does: by the signal nothing catches
/// where there are signals, and where there are none as the system ends a
/// process for another, at once and with status 9.
fn die() -> ! {
    // The system's own calls, declared here: the program depends on no
    // crate, and each of these is in what every Rust program links.
    #[cfg(unix)]
    {
        extern "C" {
            fn getpid() -> i32;
            fn kill(pid: i32, signal: i32) -> i32;
        }
        /// `SIGKILL`, which is 9 on every Unix.
        const KILL: i32 = 9;
        // SAFETY: a signal to this process itself, by its own id.
        unsafe {
            kill(getpid(), KILL);
        }
    }
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentProcess() -> *mut core::ffi::c_void;
            fn TerminateProcess(process: *mut core::ffi::c_void, status: u32) -> i32;
        }
        // SAFETY: ends this process itself, by the handle that always
        // names it.
        unsafe {
            TerminateProcess(GetCurrentProcess(), 9);
        }
    }
    std::process::abort()
}
