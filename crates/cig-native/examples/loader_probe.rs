// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! What a system lets a process do with machine code: the questions the
//! study of loaders left open, each asked of the system this runs on
//! (#349; `docs/research/loaders.md`, section 8).
//!
//! `cargo run --release -p cig-native --example loader_probe` prints a
//! line a question: what was asked, what happened (a value, a refusal
//! with the system's error and its number, or the signal or exit code
//! the process ended with), and what the study expected. It decides
//! nothing and its exit status is 0 whatever the answers are.
//!
//! **Every question is an experiment in a child process of its own,**
//! since an answer may be that the system ends the process. The parent
//! starts this same program with `--child ID`; the child does the one
//! thing, says each step before it takes it (`at: ...`) and what came
//! of the last (`answer: ...`); and the parent reads how far it came
//! and how it ended.
//!
//! **Each experiment runs real code:** the fixture's entry that adds 41
//! to its argument, its body that asks three helpers, or its body that
//! reads address 0 (`cig_native::fixture`), called in the convention
//! (`cig_native::loader::call_at`, `enter_at`), and what came back is
//! checked.
//!
//! It is no part of `cig` and no loader: the calls it makes to map code
//! on macOS and Windows are the ones the study proposes, written here to
//! be measured. The declarations of the systems' functions it needs are
//! its own.

#[cfg(all(
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64"),
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
fn main() {
    probe::main()
}

/// No native code is made for this target, so there is nothing to ask.
#[cfg(not(all(
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64"),
    any(target_os = "linux", target_os = "macos", target_os = "windows")
)))]
fn main() {
    println!("loader-probe: no native code is made for this target; nothing was asked");
}

#[cfg(all(
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64"),
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
mod probe {
    use cig_native::loader;
    use cig_native::{fixture, Arch, Context, Host, Item, Stop};
    use std::io::Write;
    use std::time::{Duration, Instant};

    /// One question to the system.
    pub(crate) struct Question {
        /// Its name: what `--child` takes.
        pub(crate) id: &'static str,
        /// What is asked.
        pub(crate) asked: &'static str,
        /// What the study expected, or that it expected nothing.
        pub(crate) expected: &'static str,
        /// The experiment, run in the child.
        pub(crate) run: fn(&Said),
    }

    /// How a child tells its parent what it does: on its standard
    /// output, a line at a time, each written out before the next thing
    /// is tried.
    pub(crate) struct Said;

    impl Said {
        /// The step that comes now. Whatever ends the process, the
        /// parent has read this.
        pub(crate) fn at(&self, step: &str) {
            println!("at: {step}");
            let _ = std::io::stdout().flush();
        }

        /// What came of the experiment.
        pub(crate) fn answer(&self, what: impl std::fmt::Display) {
            println!("answer: {what}");
            let _ = std::io::stdout().flush();
        }
    }

    /// The system's last error, with its number.
    #[cfg(not(target_os = "linux"))]
    pub(crate) fn refused() -> String {
        format!("refused: {}", std::io::Error::last_os_error())
    }

    /// The processor native code is made for here.
    pub(crate) fn arch() -> Arch {
        match Arch::host() {
            Some(arch) => arch,
            None => unreachable!("the probe is built for x86-64 and aarch64 only"),
        }
    }

    /// What the adding entry adds, and what it is called with: 42 comes
    /// back when the code ran as it was written.
    pub(crate) const ADD: i64 = 41;

    /// The fixture's adding entry for this processor.
    pub(crate) fn adding() -> Vec<u8> {
        fixture::adding_entry(arch(), ADD)
    }

    /// What a call of the adding entry gave, as an answer.
    pub(crate) fn sum(status: u32, value: u64) -> String {
        if (status, value) == (0, 42) {
            "called: it returned 42".to_string()
        } else {
            format!("called: it returned status {status} and {value}, not 0 and 42")
        }
    }

    /// Call the adding entry that lies at `at`, and say what it gave.
    /// Linux calls it through the loader instead.
    ///
    /// # Safety
    ///
    /// The fixture's adding entry lies at `at`, in memory the system
    /// said may be run.
    #[cfg(not(target_os = "linux"))]
    pub(crate) unsafe fn called(at: *const u8) -> String {
        let mut ctx = Context::new(100, 10);
        // SAFETY: the caller's word: the adding entry, a function of the
        // entry convention that reads one slot and writes the result.
        let (status, value) = unsafe { loader::call_at(at, &mut ctx, &[1]) };
        sum(status, value)
    }

    /// What the host of an asking body does when its `run` is asked.
    #[derive(Clone, Copy)]
    pub(crate) enum Does {
        /// It panics.
        Panics,
        /// It takes a backtrace, and answers.
        Traces,
    }

    /// The host behind the helpers of an asking body: `push` and `take`
    /// answer that they did it, and `run` does what it was made for.
    pub(crate) struct Asker {
        does: Does,
        /// How often `run` was asked.
        pub(crate) asked: u32,
        /// What the backtrace taken in `run` held.
        pub(crate) trace: Option<String>,
    }

    /// What `run` answers when it answers.
    const RUN_GAVE: Stop = Stop::Raised(0x89AB_CDEF);

    impl Host for Asker {
        type Value = u64;
        fn run(&mut self, _ctx: &mut Context, _from: u32, _to: u32) -> Stop {
            self.asked += 1;
            match self.does {
                Does::Panics => panic!("the helper gave way"),
                Does::Traces => {
                    self.trace = Some(sys::trace());
                    RUN_GAVE
                }
            }
        }
        fn list(&mut self, _ctx: &mut Context, _reg: u32) -> bool {
            false
        }
        fn again(&mut self, _ctx: &mut Context, pc: u32) -> Stop {
            Stop::At(pc)
        }
        fn push(&mut self, _ctx: &mut Context, _list: u32, _value: u32, _dst: u32) -> bool {
            true
        }
        fn copy(&mut self, _ctx: &mut Context, _dst: u32, _src: u32) -> bool {
            false
        }
        fn clear(&mut self, _ctx: &mut Context, _reg: u32) -> bool {
            false
        }
        fn fields(&mut self, _ctx: &mut Context, _reg: u32) -> bool {
            false
        }
        fn quick(&mut self, _ctx: &mut Context, _pc: u32) -> u32 {
            0
        }
        fn take(&mut self, _ctx: &mut Context, _dst: u32, _value: u64) -> bool {
            true
        }
        fn look(&mut self, _ctx: &mut Context, _value: &u64) -> Item {
            Item::Neither
        }
        fn captured(&mut self, _up: u32) -> *const u64 {
            core::ptr::null()
        }
        fn step_in(&mut self, _ctx: &mut Context, _pc: u32) -> bool {
            false
        }
        fn step_out(&mut self, _ctx: &mut Context) {}
        fn quick_in(&mut self, _ctx: &mut Context, _pc: u32) -> u32 {
            0
        }
        fn which(&mut self, _reg: u32) -> u32 {
            0
        }
        fn captured_in(&mut self, _reg: u32, _up: u32) -> *const u64 {
            core::ptr::null()
        }
    }

    /// How many frames a backtrace of the standard library holds here:
    /// the lines of it that start a frame.
    pub(crate) fn frames_of_std() -> usize {
        let trace = std::backtrace::Backtrace::force_capture().to_string();
        trace
            .lines()
            .filter(|line| {
                let line = line.trim_start();
                line.split_once(':')
                    .is_some_and(|(n, _)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            })
            .count()
    }

    /// Enter the fixture's asking body, made runnable by this system's
    /// own means, with a host whose `run` does `does`; say what came of
    /// it. `record` asks for the system to be told of the body's frame
    /// first, where a system has a way to be told.
    fn ask(said: &Said, does: Does, record: bool) {
        let made = match sys::made(said, &fixture::asking_body(arch()), 32, record) {
            Ok(made) => made,
            Err(why) => return said.answer(format!("the code could not be made runnable: {why}")),
        };
        let value: Box<u64> = Box::new(5);
        let mut host = Asker {
            does,
            asked: 0,
            trace: None,
        };
        let mut ctx = Context::new(100, 10);
        ctx.left = &*value as *const u64 as u64;
        said.at("the body entered; it asks push, take and run");
        let came = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            made.enter(1, &mut ctx, &mut host)
        }));
        match (does, came) {
            (Does::Panics, Err(payload)) => {
                let words = payload
                    .downcast_ref::<&'static str>()
                    .copied()
                    .unwrap_or("?");
                said.answer(format!(
                    "caught at the glue, and resumed once the body had returned (\"{words}\"; run was asked {} time)",
                    host.asked
                ));
            }
            (Does::Panics, Ok(stop)) => {
                said.answer(format!("no panic came back: the body returned {stop:?}"))
            }
            (Does::Traces, Ok(stop)) if stop == RUN_GAVE => said.answer(format!(
                "the trace taken in the helper: {}; the body then returned what run gave",
                host.trace.as_deref().unwrap_or("none")
            )),
            (Does::Traces, Ok(stop)) => said.answer(format!(
                "the trace taken in the helper: {}; the body returned {stop:?}, not what run gave",
                host.trace.as_deref().unwrap_or("none")
            )),
            (Does::Traces, Err(_)) => said.answer("a panic came back where none was raised"),
        }
    }

    /// The fixture's adding entry and its asking body after it, mapped by
    /// cig-native's own way for code that lies in no file
    /// (`Mapped::of_bytes`) and armed: what a run does with an entry of
    /// the tin's cache. A refusal is said with the loader's own words.
    #[cfg(any(
        all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        ),
        all(windows, target_arch = "x86_64"),
        all(
            target_os = "macos",
            any(target_arch = "x86_64", target_arch = "aarch64")
        )
    ))]
    pub(crate) fn by_the_loader(said: &Said) -> Result<cig_native::Code, String> {
        use cig_native::{Body, Entry, Mapped, Rule, Section, Tables, Ty};
        let (entry, asking) = (adding(), fixture::asking_body(arch()));
        let section = Section {
            arch: arch(),
            module: [7; 32],
            code: [&entry[..], &asking].concat(),
            entries: vec![Entry {
                func: 1,
                offset: 0,
                args: vec![Ty::Int],
                ret: Ty::Int,
            }],
            sites: Vec::new(),
            bodies: vec![Body {
                func: 1,
                offset: entry.len() as u32,
                resumes: vec![0, 1],
                calls: Vec::new(),
            }],
            rule: Rule::Loops,
        };
        let bytes = section.to_bytes().map_err(|e| format!("no section: {e}"))?;
        let tables = Tables::parse(&bytes).map_err(|e| format!("no tables: {e}"))?;
        let code = &bytes[..tables.code_len as usize];
        said.at("Mapped::of_bytes");
        let mapped = Mapped::of_bytes(code).map_err(|e| e.to_string())?;
        said.at("Mapped::arm");
        // SAFETY: the mapping is of memory nothing can write; the code
        // is the fixture's: an entry of the entry convention that reads
        // one slot, and a body of the body signature that has every
        // resume index.
        unsafe { mapped.arm(code, &tables) }.map_err(|e| format!("not armed: {e}"))
    }

    /// The loader's mapping, and its entry called.
    #[cfg(any(
        all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        ),
        all(windows, target_arch = "x86_64"),
        all(
            target_os = "macos",
            any(target_arch = "x86_64", target_arch = "aarch64")
        )
    ))]
    pub(crate) fn loader_called(said: &Said) {
        let code = match by_the_loader(said) {
            Ok(code) => code,
            Err(why) => return said.answer(why),
        };
        said.at("Code::call");
        let mut ctx = Context::new(100, 10);
        match code.call(0, &mut ctx, &[1]) {
            Some((status, value)) => said.answer(sum(status, value)),
            None => said.answer("nothing was run"),
        }
    }

    /// The loader's mapping, and its body entered with a host whose
    /// `run` does `does`.
    #[cfg(any(
        all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        ),
        all(windows, target_arch = "x86_64"),
        all(
            target_os = "macos",
            any(target_arch = "x86_64", target_arch = "aarch64")
        )
    ))]
    fn loader_asked(said: &Said, does: Does) {
        let code = match by_the_loader(said) {
            Ok(code) => code,
            Err(why) => return said.answer(why),
        };
        let value: Box<u64> = Box::new(5);
        let mut host = Asker {
            does,
            asked: 0,
            trace: None,
        };
        let mut ctx = Context::new(100, 10);
        ctx.left = &*value as *const u64 as u64;
        said.at("Code::enter; the body asks push, take and run");
        let came = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            code.enter(0, 1, &mut ctx, &mut host)
        }));
        match (does, came) {
            (Does::Panics, Err(_)) => said.answer(format!(
                "caught at the glue, and resumed once the body had returned (run was asked {} time)",
                host.asked
            )),
            (Does::Traces, Ok(Some(stop))) if stop == RUN_GAVE => said.answer(format!(
                "the trace taken in the helper: {}; the body then returned what run gave",
                host.trace.as_deref().unwrap_or("none")
            )),
            (_, Ok(stop)) => said.answer(format!("the body returned {stop:?}")),
            (Does::Traces, Err(_)) => said.answer("a panic came back where none was raised"),
        }
    }

    fn panic_without(said: &Said) {
        ask(said, Does::Panics, false)
    }

    fn trace_without(said: &Said) {
        said.at("a backtrace taken in this function, for comparison");
        println!(
            "at: frames here, with no native code on the stack: {}",
            frames_of_std()
        );
        ask(said, Does::Traces, false)
    }

    /// Enter the fixture's faulting body, which reads address 0.
    fn fault(said: &Said, record: bool) {
        let made = match sys::made(said, &fixture::faulting_body(arch()), 16, record) {
            Ok(made) => made,
            Err(why) => return said.answer(format!("the code could not be made runnable: {why}")),
        };
        sys::watch_faults(&made);
        let mut host = Asker {
            does: Does::Traces,
            asked: 0,
            trace: None,
        };
        let mut ctx = Context::new(100, 10);
        said.at("the body entered; it reads address 0");
        let stop = made.enter(0, &mut ctx, &mut host);
        said.answer(format!("the body returned {stop:?}: nothing faulted"));
    }

    fn fault_without(said: &Said) {
        fault(said, false)
    }

    /// The program's own file, opened for writing while it runs.
    fn own_file(said: &Said) {
        let path = match std::env::current_exe() {
            Ok(path) => path,
            Err(e) => return said.answer(format!("the program's path is not known: {e}")),
        };
        said.at("the running program's file opened for writing");
        match std::fs::OpenOptions::new().write(true).open(&path) {
            Ok(_) => said.answer("opened: the system lets a running program's file be written"),
            Err(e) => said.answer(format!("refused: {e}")),
        }
    }

    /// The questions about cig-native's own way for code that lies in no
    /// file, on the systems that have one.
    #[cfg(any(
        all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        ),
        all(windows, target_arch = "x86_64"),
        all(
            target_os = "macos",
            any(target_arch = "x86_64", target_arch = "aarch64")
        )
    ))]
    fn of_the_loader() -> Vec<Question> {
        const EXPECTED: &str = if cfg!(target_os = "linux") {
            "as `linux-sealed`: it is the same two calls"
        } else if cfg!(windows) {
            "as `win-closed-call` and `panic-record`: it is step 2 as corrected, with the record"
        } else {
            "as `mac-anon-region` and `mac-anon-call-after`, if those stand: it is step 4"
        };
        vec![
            Question {
                id: "loader-bytes-call",
                asked: "cig-native's own loader for code that lies in no file (Mapped::of_bytes), armed, and its entry called",
                expected: EXPECTED,
                run: loader_called,
            },
            Question {
                id: "loader-bytes-panic",
                asked: "the same mapping, a body of it entered, and a panic in a helper under its frame",
                expected: "caught at the glue and resumed once the body returned",
                run: |said| loader_asked(said, Does::Panics),
            },
            Question {
                id: "loader-bytes-trace",
                asked: "the same mapping, a body of it entered, and a backtrace taken in a helper under its frame",
                expected: if cfg!(windows) {
                    "whole: the loader tells the system of the code's frames"
                } else {
                    "cut at the body's frame, as `trace`"
                },
                run: |said| loader_asked(said, Does::Traces),
            },
        ]
    }

    /// The questions every system is asked.
    fn everywhere() -> Vec<Question> {
        vec![
            Question {
                id: "panic",
                asked: "a panic in a helper, a body's frame above it, the system not told of that frame",
                expected: "caught at the glue and resumed once the body returned (section 8, point 8: reasoned)",
                run: panic_without,
            },
            Question {
                id: "trace",
                asked: "a backtrace taken in a helper, a body's frame above it, the system not told of that frame",
                expected: "wrong or cut from the body's frame on, and the process lives (section 5; point 11)",
                run: trace_without,
            },
            Question {
                id: "fault",
                asked: "a fault inside a body (it reads address 0), the system not told of its frame",
                expected: if cfg!(windows) {
                    "the process ends with 0xC0000005, and the walk goes wrong at the faulting frame (section 5)"
                } else {
                    "the process ends by a signal for a bad address"
                },
                run: fault_without,
            },
        ]
    }

    /// The two questions asked last, since the first of them may change
    /// what the system does with every later start of this program: on
    /// macOS a program that has a signature was ended at its start, three
    /// times, after its file had been opened for writing.
    fn last() -> Vec<Question> {
        vec![
            Question {
                id: "own-file-write",
                asked: "the running program's own file, opened for writing",
                expected: if cfg!(target_os = "linux") {
                    "refused, text file busy (26): what `Mapped::arm` leans on today"
                } else if cfg!(windows) {
                    "refused (section 8, point 5: reasoned, not cited)"
                } else {
                    "opened (measured 2026-12-26 on macos-15-intel)"
                },
                run: own_file,
            },
            Question {
                id: "started-after",
                asked: "this program started once more, after its own file was opened for writing",
                expected: if cfg!(target_os = "macos") {
                    "started where the program has no signature; where it has one, ended at its start (what followed `own-file-write` on macos-15-intel, 2026-12-26)"
                } else {
                    "started: the open was refused"
                },
                run: |said| said.answer("started, and ran"),
            },
        ]
    }

    /// The name of a signal that ends a child here, for the few that an
    /// experiment can meet.
    #[cfg(unix)]
    fn signal_name(signal: i32) -> &'static str {
        match signal {
            4 => "SIGILL",
            5 => "SIGTRAP",
            6 => "SIGABRT",
            9 => "SIGKILL",
            11 => "SIGSEGV",
            7 if cfg!(target_os = "linux") => "SIGBUS",
            10 if cfg!(target_os = "macos") => "SIGBUS",
            31 if cfg!(target_os = "linux") => "SIGSYS",
            12 if cfg!(target_os = "macos") => "SIGSYS",
            _ => "a signal",
        }
    }

    /// How a child ended, when that says something: `None` for exit
    /// code 0.
    #[cfg(unix)]
    fn ended(status: std::process::ExitStatus) -> Option<String> {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return Some(format!(
                "ended by signal {signal} ({})",
                signal_name(signal)
            ));
        }
        match status.code() {
            Some(0) => None,
            Some(code) => Some(format!("exit code {code}")),
            None => Some("ended, and the system does not say how".to_string()),
        }
    }

    /// How a child ended, when that says something: `None` for exit
    /// code 0. Windows gives the status that ended a process as its exit
    /// code.
    #[cfg(windows)]
    fn ended(status: std::process::ExitStatus) -> Option<String> {
        let code = status.code()? as u32;
        let name = match code {
            0 => return None,
            0xC000_0005 => " (access violation)",
            0xC000_001D => " (illegal instruction)",
            0xC000_00FD => " (stack overflow)",
            0xC000_0409 => " (fail fast: the process ended itself)",
            0xC000_0604 => " (dynamic code blocked)",
            _ => "",
        };
        Some(format!("exit code {code:#010X}{name}"))
    }

    /// Run one question in a child and print its line.
    fn asked_of_a_child(program: &std::path::Path, question: &Question) {
        use std::io::Read;
        use std::process::{Command, Stdio};
        let spawned = Command::new(program)
            .arg("--child")
            .arg(question.id)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        let mut child = match spawned {
            Ok(child) => child,
            Err(e) => {
                println!(
                    "{} | asked: {} | happened: no child could be started: {e} | expected: {}",
                    question.id, question.asked, question.expected
                );
                return;
            }
        };
        // Both pipes are read while the child runs: one that fills
        // would hold it.
        let out = child.stdout.take().map(|mut pipe| {
            std::thread::spawn(move || {
                let mut text = Vec::new();
                let _ = pipe.read_to_end(&mut text);
                String::from_utf8_lossy(&text).into_owned()
            })
        });
        let err = child.stderr.take().map(|mut pipe| {
            std::thread::spawn(move || {
                let mut text = Vec::new();
                let _ = pipe.read_to_end(&mut text);
            })
        });
        let started = Instant::now();
        let mut late = false;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) if started.elapsed() > Duration::from_secs(60) => {
                    late = true;
                    let _ = child.kill();
                    break child.wait().ok();
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(20)),
                Err(_) => break None,
            }
        };
        let text = out
            .and_then(|reader| reader.join().ok())
            .unwrap_or_default();
        if let Some(reader) = err {
            let _ = reader.join();
        }
        let mut last_step = None;
        let mut answer = None;
        let mut notes = Vec::new();
        for line in text.lines() {
            if let Some(step) = line.strip_prefix("at: ") {
                if step.starts_with("frames here") {
                    notes.push(step.to_string());
                }
                last_step = Some(step.to_string());
            } else if let Some(said) = line.strip_prefix("answer: ") {
                answer = Some(said.to_string());
            }
        }
        let end = if late {
            Some("no end in 60 seconds, and it was stopped".to_string())
        } else {
            match status {
                Some(status) => ended(status),
                None => Some("its end could not be read".to_string()),
            }
        };
        let after = last_step.unwrap_or_else(|| "its start".to_string());
        let mut happened = match (answer, end) {
            (Some(answer), None) => answer,
            (Some(answer), Some(end)) => format!("{answer}; then the process: {end}"),
            (None, Some(end)) => format!("the process: {end}, after: {after}"),
            (None, None) => format!("no answer, and exit code 0, after: {after}"),
        };
        for note in notes {
            happened.push_str(&format!(" [{note}]"));
        }
        println!(
            "{} | asked: {} | happened: {happened} | expected: {}",
            question.id, question.asked, question.expected
        );
    }

    pub(crate) fn main() {
        let args: Vec<String> = std::env::args().collect();
        let mut questions = sys::questions();
        questions.extend(everywhere());
        #[cfg(any(
            all(
                target_os = "linux",
                any(target_arch = "x86_64", target_arch = "aarch64")
            ),
            all(windows, target_arch = "x86_64"),
            all(
                target_os = "macos",
                any(target_arch = "x86_64", target_arch = "aarch64")
            )
        ))]
        questions.extend(of_the_loader());
        questions.extend(last());
        if let [_, flag, id] = args.as_slice() {
            if flag == "--child" {
                sys::quiet();
                return match questions.iter().find(|q| q.id == id) {
                    Some(question) => (question.run)(&Said),
                    None => Said.answer(format!("there is no question `{id}`")),
                };
            }
        }
        let note = match args.as_slice() {
            [_, flag, note] if flag == "--note" => format!("; {note}"),
            _ => String::new(),
        };
        println!(
            "loader-probe: {} on {}; the convention is \"{}\"; {} questions, each in a process of its own{note}",
            std::env::consts::OS,
            std::env::consts::ARCH,
            loader::CONVENTION,
            questions.len()
        );
        let program = match std::env::current_exe() {
            Ok(program) => program,
            Err(e) => {
                println!(
                    "loader-probe: the program's own path is not known ({e}); nothing was asked"
                );
                return;
            }
        };
        for question in &questions {
            asked_of_a_child(&program, question);
        }
    }

    /// Linux: what cig does today, so that the probe is seen to work
    /// where every answer is known.
    #[cfg(target_os = "linux")]
    mod sys {
        use super::*;
        use cig_native::loader::{sealed, Mapped};
        use cig_native::{Body, Code, Rule, Section, Tables};

        /// Nothing to quieten: a child that ends by a signal ends.
        pub(crate) fn quiet() {}

        /// The system is told nothing of a fault here.
        pub(crate) fn watch_faults(_made: &Made) {}

        /// What a backtrace taken here holds.
        pub(crate) fn trace() -> String {
            format!("{} frames", frames_of_std())
        }

        /// A body made runnable: armed, as the loader has it.
        pub(crate) struct Made {
            code: Code,
        }

        impl Made {
            pub(crate) fn enter(&self, at: u32, ctx: &mut Context, host: &mut Asker) -> Stop {
                self.code
                    .enter(0, at, ctx, host)
                    .unwrap_or(Stop::Defect(u32::MAX))
            }
        }

        /// The bytes of a section that holds `code` as its one body,
        /// with two resume points, and its tables.
        fn one_body(code: &[u8]) -> Result<(Vec<u8>, Tables), String> {
            let section = Section {
                arch: arch(),
                module: [7; 32],
                code: code.to_vec(),
                entries: Vec::new(),
                sites: Vec::new(),
                bodies: vec![Body {
                    func: 1,
                    offset: 0,
                    resumes: vec![0, 1],
                    calls: Vec::new(),
                }],
                rule: Rule::Loops,
            };
            let bytes = section.to_bytes().map_err(|e| format!("no section: {e}"))?;
            let tables = Tables::parse(&bytes).map_err(|e| format!("no tables: {e}"))?;
            Ok((bytes, tables))
        }

        /// `code`, one body, in a sealed memory file, mapped and armed:
        /// the way an entry of the tin's cache is loaded. Linux has
        /// nothing to be told of a frame, so `record` changes nothing.
        pub(crate) fn made(
            said: &Said,
            code: &[u8],
            _frame: u32,
            _record: bool,
        ) -> Result<Made, String> {
            let (bytes, tables) = one_body(code)?;
            let code = &bytes[..tables.code_len as usize];
            said.at("a sealed memory file made of the code (loader::sealed)");
            let file = sealed(code).map_err(|e| e.to_string())?;
            said.at("the file mapped read and execute, private (Mapped::map)");
            let mapped = Mapped::map(&file, 0, code.len()).map_err(|e| e.to_string())?;
            said.at("the mapping armed (Mapped::arm)");
            // SAFETY: the file is a sealed memory file, which nothing
            // can change; the code is the fixture's, a function of the
            // body signature at offset 0 that has every resume index.
            let code = unsafe { mapped.arm(code, &tables) }.map_err(|e| e.to_string())?;
            Ok(Made { code })
        }

        /// The fixture's section with one adding entry, as bytes, with
        /// its tables.
        fn one_entry() -> Result<(Vec<u8>, Tables), String> {
            let section = fixture::entry_section(arch(), [7; 32], &[1], ADD, &[])
                .ok_or("the fixture has no section here")?;
            let bytes = section.to_bytes().map_err(|e| format!("no section: {e}"))?;
            let tables = Tables::parse(&bytes).map_err(|e| format!("no tables: {e}"))?;
            Ok((bytes, tables))
        }

        /// Arm `mapped` with the adding entry's code and call it.
        fn armed_and_called(said: &Said, mapped: Mapped, code: &[u8], tables: &Tables) {
            said.at("the mapping armed (Mapped::arm)");
            // SAFETY: the file under the mapping is this process's own
            // and is not written again; the code is the fixture's adding
            // entry, a function of the entry convention that reads one
            // slot.
            let code = match unsafe { mapped.arm(code, tables) } {
                Ok(code) => code,
                Err(e) => return said.answer(format!("not armed: {e}")),
            };
            said.at("the entry called (Code::call)");
            let mut ctx = Context::new(100, 10);
            match code.call(0, &mut ctx, &[1]) {
                Some((status, value)) => said.answer(sum(status, value)),
                None => said.answer("nothing was run"),
            }
        }

        fn file_page(said: &Said) {
            use std::io::Write;
            let (bytes, tables) = match one_entry() {
                Ok(made) => made,
                Err(why) => return said.answer(why),
            };
            let code = &bytes[..tables.code_len as usize];
            let mut keep = match tempfile::NamedTempFile::new() {
                Ok(keep) => keep,
                Err(e) => return said.answer(format!("no temporary file: {e}")),
            };
            let written = keep
                .write_all(&[0u8; 65_536])
                .and_then(|()| keep.write_all(&bytes))
                .and_then(|()| keep.flush());
            if let Err(e) = written {
                return said.answer(format!("the file was not written: {e}"));
            }
            let file = match std::fs::File::open(keep.path()) {
                Ok(file) => file,
                Err(e) => return said.answer(format!("the file was not opened: {e}")),
            };
            said.at("a page of the file mapped read and execute, private (Mapped::map)");
            match Mapped::map(&file, 65_536, code.len()) {
                Ok(mapped) => armed_and_called(said, mapped, code, &tables),
                Err(e) => said.answer(format!("refused: {e}")),
            }
        }

        fn sealed_file(said: &Said) {
            let (bytes, tables) = match one_entry() {
                Ok(made) => made,
                Err(why) => return said.answer(why),
            };
            let code = &bytes[..tables.code_len as usize];
            said.at("a sealed memory file made of the code (loader::sealed)");
            let file = match sealed(code) {
                Ok(file) => file,
                Err(e) => return said.answer(format!("refused: {e}")),
            };
            said.at("the file mapped read and execute, private (Mapped::map)");
            match Mapped::map(&file, 0, code.len()) {
                Ok(mapped) => armed_and_called(said, mapped, code, &tables),
                Err(e) => said.answer(format!("refused: {e}")),
            }
        }

        fn sealed_write(said: &Said) {
            use std::os::unix::fs::FileExt;
            said.at("a sealed memory file made (loader::sealed)");
            let file = match sealed(&adding()) {
                Ok(file) => file,
                Err(e) => return said.answer(format!("no sealed file: {e}")),
            };
            said.at("a byte written through its descriptor");
            match file.write_at(&[0x90], 0) {
                Ok(_) => said.answer("written: the seal did not hold"),
                Err(e) => said.answer(format!("refused: {e}")),
            }
        }

        /// What a process can do to its own private mapping of a file:
        /// make it writable, and write it. The file is to keep its
        /// bytes.
        fn private_mprotect(said: &Said) {
            use std::io::Write;
            use std::os::unix::io::AsRawFd;
            let code = adding();
            let mut keep = match tempfile::NamedTempFile::new() {
                Ok(keep) => keep,
                Err(e) => return said.answer(format!("no temporary file: {e}")),
            };
            let written = keep
                .write_all(&[0u8; 65_536])
                .and_then(|()| keep.write_all(&code))
                .and_then(|()| keep.flush());
            if let Err(e) = written {
                return said.answer(format!("the file was not written: {e}"));
            }
            let file = match std::fs::File::open(keep.path()) {
                Ok(file) => file,
                Err(e) => return said.answer(format!("the file was not opened: {e}")),
            };
            said.at("mmap(read+execute, private) of a page of the file");
            // SAFETY: a new mapping at an address the system picks, of an
            // open file from an offset inside it. Failure is
            // `MAP_FAILED`, tested before use.
            let at = unsafe {
                libc::mmap(
                    core::ptr::null_mut(),
                    code.len(),
                    libc::PROT_READ | libc::PROT_EXEC,
                    libc::MAP_PRIVATE,
                    file.as_raw_fd(),
                    65_536,
                )
            };
            if at == libc::MAP_FAILED {
                return said.answer(format!("mmap refused: {}", std::io::Error::last_os_error()));
            }
            said.at("mprotect(read+write)");
            // SAFETY: the mapping made above, from its first page.
            if unsafe { libc::mprotect(at, code.len(), libc::PROT_READ | libc::PROT_WRITE) } != 0 {
                return said.answer(format!("refused: {}", std::io::Error::last_os_error()));
            }
            said.at("a byte of the mapping written");
            let first = at.cast::<u8>();
            // SAFETY: the mapping's first byte, which the system just
            // said may be written.
            let (was, is) = unsafe {
                let was = first.read_volatile();
                first.write_volatile(was ^ 0xFF);
                (was, first.read_volatile())
            };
            said.at("the file read again");
            match std::fs::read(keep.path()) {
                Ok(bytes) if bytes.get(65_536) == Some(&was) => said.answer(format!(
                    "done: the mapping's byte was {was:#04x} and is {is:#04x}; the file's is {was:#04x} still: the copy is the process's own"
                )),
                Ok(bytes) => said.answer(format!(
                    "done: the mapping's byte was {was:#04x} and is {is:#04x}; the file's is {:?} now",
                    bytes.get(65_536)
                )),
                Err(e) => said.answer(format!("done; the file was not read again: {e}")),
            }
        }

        pub(crate) fn questions() -> Vec<Question> {
            vec![
                Question {
                    id: "linux-private-mprotect",
                    asked: "a private read+execute mapping of a file made read+write (mprotect), a byte of it written, and the file read again",
                    expected: "done, and the file keeps its byte: what the loader never asks for, and what no system here refuses a process",
                    run: private_mprotect,
                },
                Question {
                    id: "linux-file",
                    asked: "a page of a file mapped read and execute, private, armed, and its code called",
                    expected: "called: it returned 42 (the loader as it is)",
                    run: file_page,
                },
                Question {
                    id: "linux-sealed",
                    asked: "a sealed memory file of the code, mapped read and execute, armed, and called",
                    expected: "called: it returned 42 (the loader as it is)",
                    run: sealed_file,
                },
                Question {
                    id: "linux-sealed-write",
                    asked: "a byte written to a sealed memory file through its descriptor",
                    expected: "refused, operation not permitted (1)",
                    run: sealed_write,
                },
            ]
        }
    }

    /// macOS, on both processors: a page of a file that has no
    /// signature, and anonymous memory written once and then made
    /// executable, without `MAP_JIT` and with it.
    #[cfg(target_os = "macos")]
    mod sys {
        use super::*;
        use core::ffi::c_void;

        // The C library's and the kernel's own, as their headers have
        // them for a 64-bit process.
        unsafe extern "C" {
            fn mmap(
                addr: *mut c_void,
                len: usize,
                prot: i32,
                flags: i32,
                fd: i32,
                offset: i64,
            ) -> *mut c_void;
            fn mprotect(addr: *mut c_void, len: usize, prot: i32) -> i32;
            fn sys_icache_invalidate(start: *mut c_void, len: usize);
            fn vm_protect(
                task: u32,
                address: usize,
                size: usize,
                set_maximum: u32,
                new_protection: i32,
            ) -> i32;
            fn mach_vm_region(
                task: u32,
                address: *mut u64,
                size: *mut u64,
                flavor: i32,
                info: *mut i32,
                count: *mut u32,
                object_name: *mut u32,
            ) -> i32;
            fn getpagesize() -> i32;
            fn dlsym(handle: *mut c_void, symbol: *const core::ffi::c_char) -> *mut c_void;
            #[link_name = "mach_task_self_"]
            static MACH_TASK_SELF: u32;
        }

        const PROT_READ: i32 = 1;
        const PROT_WRITE: i32 = 2;
        const PROT_EXEC: i32 = 4;
        const MAP_PRIVATE: i32 = 0x0002;
        const MAP_JIT: i32 = 0x0800;
        const MAP_ANON: i32 = 0x1000;
        const MAP_FAILED: *mut c_void = usize::MAX as *mut c_void;
        /// `VM_REGION_BASIC_INFO_64`, and how many 32-bit words its
        /// answer has. The first two are the protection and the maximum
        /// protection.
        const VM_REGION_BASIC_INFO_64: i32 = 9;
        const VM_REGION_BASIC_INFO_COUNT_64: u32 = 9;

        /// Nothing to quieten: a child that ends by a signal ends.
        pub(crate) fn quiet() {}

        /// The system is told nothing of a fault here.
        pub(crate) fn watch_faults(_made: &Made) {}

        /// What a backtrace taken here holds.
        pub(crate) fn trace() -> String {
            format!("{} frames", frames_of_std())
        }

        /// A protection as three letters.
        fn letters(protection: i32) -> String {
            [(PROT_READ, 'r'), (PROT_WRITE, 'w'), (PROT_EXEC, 'x')]
                .iter()
                .map(|(bit, letter)| if protection & bit != 0 { *letter } else { '-' })
                .collect()
        }

        /// A `kern_return_t` with its number and, for the ones met
        /// here, its name.
        fn kern(answer: i32) -> String {
            let name = match answer {
                0 => "KERN_SUCCESS",
                1 => "KERN_INVALID_ADDRESS",
                2 => "KERN_PROTECTION_FAILURE",
                3 => "KERN_NO_SPACE",
                4 => "KERN_INVALID_ARGUMENT",
                5 => "KERN_FAILURE",
                _ => "a kern_return_t",
            };
            format!("{answer} ({name})")
        }

        /// The task this process is.
        fn task() -> u32 {
            // SAFETY: a word of the C library's, set before `main` and
            // never written again.
            unsafe { MACH_TASK_SELF }
        }

        /// As many bytes as whole pages hold `len`.
        fn pages(len: usize) -> usize {
            // SAFETY: a call that reads a constant of the system.
            let page = unsafe { getpagesize() } as usize;
            len.div_ceil(page) * page
        }

        /// Anonymous memory with `code` in it, written while it was
        /// read and write and then made read and execute, once: the
        /// study's route for the cache. Where it lies and how long the
        /// mapping is, or the step that failed.
        fn written_once(
            said: &Said,
            code: &[u8],
            jit: bool,
        ) -> Result<(*mut c_void, usize), String> {
            let len = pages(code.len());
            let flags = MAP_PRIVATE | MAP_ANON | if jit { MAP_JIT } else { 0 };
            said.at(if jit {
                "mmap(anonymous, private, MAP_JIT, read+write)"
            } else {
                "mmap(anonymous, private, read+write)"
            });
            // SAFETY: a new mapping at an address the system picks, of
            // no file. Failure is `MAP_FAILED`, tested before use.
            let at = unsafe {
                mmap(
                    core::ptr::null_mut(),
                    len,
                    PROT_READ | PROT_WRITE,
                    flags,
                    -1,
                    0,
                )
            };
            if at == MAP_FAILED {
                return Err(format!("mmap {}", refused()));
            }
            said.at("the code written into it");
            // SAFETY: `at` is `len` bytes this process just mapped read
            // and write, `code` is no longer than that, and the two do
            // not overlap.
            unsafe { core::ptr::copy_nonoverlapping(code.as_ptr(), at.cast::<u8>(), code.len()) };
            said.at("mprotect(read+execute)");
            // SAFETY: the whole mapping made above, and nothing points
            // into it.
            if unsafe { mprotect(at, len, PROT_READ | PROT_EXEC) } != 0 {
                return Err(format!("mprotect(read+execute) {}", refused()));
            }
            said.at("sys_icache_invalidate");
            // SAFETY: the mapping made above.
            unsafe { sys_icache_invalidate(at, len) };
            Ok((at, len))
        }

        /// A body made runnable by the anonymous route.
        pub(crate) struct Made {
            at: *const u8,
        }

        impl Made {
            pub(crate) fn enter(&self, at: u32, ctx: &mut Context, host: &mut Asker) -> Stop {
                // SAFETY: `made` put a body of the fixture's here, which
                // has every resume index, and made the memory read and
                // execute; nothing writes it after.
                unsafe { loader::enter_at(self.at, at, ctx, host) }
            }
        }

        /// `code` made runnable by the anonymous route, without
        /// `MAP_JIT`. macOS walks a stack by its frame chain and is told
        /// nothing of a frame, so `record` changes nothing.
        pub(crate) fn made(
            said: &Said,
            code: &[u8],
            _frame: u32,
            _record: bool,
        ) -> Result<Made, String> {
            let (at, _) = written_once(said, code, false)?;
            Ok(Made { at: at.cast() })
        }

        /// What is asked of the anonymous route, each a step further.
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum Then {
            /// The code is called.
            Called,
            /// The maximum protection is lowered to read and execute.
            Lowered,
            /// Both protections are read back.
            ReadBack,
            /// `mprotect` is asked for read and write again.
            MprotectWrite,
            /// `vm_protect` is asked for read and write again.
            VmProtectWrite,
            /// A byte is written.
            Written,
            /// The code is called again, after the lowering.
            CalledAfter,
        }

        fn anonymous(said: &Said, jit: bool, then: Then) {
            let (at, len) = match written_once(said, &adding(), jit) {
                Ok(made) => made,
                Err(why) => return said.answer(why),
            };
            said.at("the code called");
            // SAFETY: the adding entry lies at `at`, and `mprotect`
            // said the memory may be run.
            let first = unsafe { called(at.cast()) };
            if then == Then::Called || first != sum(0, 42) {
                return said.answer(first);
            }
            said.at("vm_protect(maximum, read+execute)");
            // SAFETY: the whole mapping made above; the call changes
            // what it may be made, and no byte of it.
            let lowered = unsafe { vm_protect(task(), at as usize, len, 1, PROT_READ | PROT_EXEC) };
            if then == Then::Lowered {
                return said.answer(kern(lowered));
            }
            if lowered != 0 {
                return said.answer(format!(
                    "vm_protect(maximum, read+execute) gave {}",
                    kern(lowered)
                ));
            }
            match then {
                Then::ReadBack => {
                    said.at("mach_vm_region");
                    let (mut address, mut size) = (at as u64, 0u64);
                    let mut info = [0i32; VM_REGION_BASIC_INFO_COUNT_64 as usize];
                    let mut count = VM_REGION_BASIC_INFO_COUNT_64;
                    let mut object = 0u32;
                    // SAFETY: every pointer is to a local of the size
                    // the call writes: `count` says how many words
                    // `info` has.
                    let read = unsafe {
                        mach_vm_region(
                            task(),
                            &mut address,
                            &mut size,
                            VM_REGION_BASIC_INFO_64,
                            info.as_mut_ptr(),
                            &mut count,
                            &mut object,
                        )
                    };
                    if read != 0 {
                        return said.answer(format!("mach_vm_region gave {}", kern(read)));
                    }
                    said.answer(format!(
                        "protection {}, maximum {}, of {size} bytes that start {} the mapping",
                        letters(info[0]),
                        letters(info[1]),
                        if address == at as u64 {
                            "with"
                        } else {
                            "apart from"
                        }
                    ));
                }
                Then::MprotectWrite => {
                    said.at("mprotect(read+write)");
                    // SAFETY: the whole mapping made above.
                    if unsafe { mprotect(at, len, PROT_READ | PROT_WRITE) } == 0 {
                        said.answer("done: the memory is read and write again");
                    } else {
                        said.answer(refused());
                    }
                }
                Then::VmProtectWrite => {
                    said.at("vm_protect(read+write)");
                    // SAFETY: the whole mapping made above.
                    let again =
                        unsafe { vm_protect(task(), at as usize, len, 0, PROT_READ | PROT_WRITE) };
                    if again == 0 {
                        said.answer("done: the memory is read and write again");
                    } else {
                        said.answer(format!("refused: {}", kern(again)));
                    }
                }
                Then::Written => {
                    said.at("a byte written to it");
                    // SAFETY: none: the memory is read and execute, and
                    // the question is what the system does with a write.
                    unsafe { at.cast::<u8>().write_volatile(0x90) };
                    said.answer("written: nothing stopped the write");
                }
                Then::CalledAfter => {
                    said.at("the code called again");
                    // SAFETY: as the first call.
                    said.answer(unsafe { called(at.cast()) });
                }
                Then::Called | Then::Lowered => {}
            }
        }

        /// What the kernel says of this process's code signature: the
        /// word `csops` gives for its status, and the names of the bits
        /// that say whether there is a signature and what is enforced.
        fn signature(said: &Said) {
            // `csops` is the kernel's call for it, and in no header an
            // application is given: it is looked up by its name, so that a
            // system without it is an answer and not a program that does
            // not link.
            /// `RTLD_DEFAULT`: every library the process has.
            const EVERY_LIBRARY: *mut c_void = -2isize as *mut c_void;
            said.at("dlsym(csops)");
            // SAFETY: a lookup by a name that is a C string.
            let found = unsafe { dlsym(EVERY_LIBRARY, c"csops".as_ptr()) };
            if found.is_null() {
                return said.answer("this system's libraries have no `csops` to ask");
            }
            // SAFETY: the address of the C library's `csops`, whose
            // arguments are a process, an operation, a buffer and its
            // length.
            let csops = unsafe {
                core::mem::transmute::<
                    *mut c_void,
                    unsafe extern "system" fn(i32, u32, *mut c_void, usize) -> i32,
                >(found)
            };
            said.at("csops(this process, CS_OPS_STATUS)");
            let mut flags = 0u32;
            // SAFETY: a pointer to a local of the four bytes given.
            let asked = unsafe {
                csops(
                    std::process::id() as i32,
                    0,
                    (&mut flags as *mut u32).cast(),
                    4,
                )
            };
            if asked != 0 {
                return said.answer(refused());
            }
            let names: Vec<&str> = [
                (0x0000_0001, "valid"),
                (0x0000_0002, "ad hoc"),
                (0x0000_0100, "hard"),
                (0x0000_0200, "kill"),
                (0x0000_1000, "enforcement"),
                (0x0001_0000, "runtime"),
                (0x0002_0000, "signed by the linker"),
                (0x2000_0000, "signed"),
            ]
            .iter()
            .filter(|(bit, _)| flags & bit != 0)
            .map(|(_, name)| *name)
            .collect();
            said.answer(format!(
                "status {flags:#010x}: {}",
                if names.is_empty() {
                    "none of the bits this names".to_string()
                } else {
                    names.join(", ")
                }
            ));
        }

        /// A file written through another descriptor while a page of it
        /// is mapped read and execute, private: does the mapping read the
        /// new byte?
        fn written_under(said: &Said) {
            use std::os::unix::fs::FileExt;
            use std::os::unix::io::AsRawFd;
            let code = adding();
            let dir = match tempfile::tempdir() {
                Ok(dir) => dir,
                Err(e) => return said.answer(format!("no temporary folder: {e}")),
            };
            let path = dir.path().join("code");
            let mut bytes = vec![0u8; 65_536];
            bytes.extend_from_slice(&code);
            if let Err(e) = std::fs::write(&path, &bytes) {
                return said.answer(format!("the file was not written: {e}"));
            }
            let file = match std::fs::File::open(&path) {
                Ok(file) => file,
                Err(e) => return said.answer(format!("the file was not opened: {e}")),
            };
            said.at("mmap(read+execute, private) of a page of the file");
            // SAFETY: a new mapping at an address the system picks, of an
            // open file from an offset inside it. Failure is
            // `MAP_FAILED`, tested before use.
            let at = unsafe {
                mmap(
                    core::ptr::null_mut(),
                    code.len(),
                    PROT_READ | PROT_EXEC,
                    MAP_PRIVATE,
                    file.as_raw_fd(),
                    65_536,
                )
            };
            if at == MAP_FAILED {
                return said.answer(format!("mmap {}", refused()));
            }
            // SAFETY: the mapping's first byte, which is readable.
            let was = unsafe { at.cast::<u8>().read_volatile() };
            said.at("the file's byte under the mapping written through another descriptor");
            let other = match std::fs::OpenOptions::new().write(true).open(&path) {
                Ok(other) => other,
                Err(e) => {
                    return said.answer(format!("refused: the file is not opened for writing: {e}"))
                }
            };
            if let Err(e) = other.write_at(&[was ^ 0xFF], 65_536) {
                return said.answer(format!("refused: the write: {e}"));
            }
            // SAFETY: as above.
            let is = unsafe { at.cast::<u8>().read_volatile() };
            if is == was {
                said.answer(format!(
                    "the file was written, and the mapping's byte is {was:#04x} still"
                ));
            } else {
                said.answer(format!(
                    "the file was written, and the mapping's byte was {was:#04x} and is {is:#04x}: a private mapping follows its file"
                ));
            }
        }

        fn file_page(said: &Said, call: bool) {
            use std::os::unix::io::AsRawFd;
            let code = adding();
            let dir = match tempfile::tempdir() {
                Ok(dir) => dir,
                Err(e) => return said.answer(format!("no temporary folder: {e}")),
            };
            let path = dir.path().join("code");
            let mut bytes = vec![0u8; 65_536];
            bytes.extend_from_slice(&code);
            if let Err(e) = std::fs::write(&path, &bytes) {
                return said.answer(format!("the file was not written: {e}"));
            }
            let file = match std::fs::File::open(&path) {
                Ok(file) => file,
                Err(e) => return said.answer(format!("the file was not opened: {e}")),
            };
            said.at("mmap(read+execute, private) of a page of a file that has no signature");
            // SAFETY: a new mapping at an address the system picks, of
            // an open file from an offset inside it that every page
            // size here divides. Failure is `MAP_FAILED`, tested before
            // use.
            let at = unsafe {
                mmap(
                    core::ptr::null_mut(),
                    code.len(),
                    PROT_READ | PROT_EXEC,
                    MAP_PRIVATE,
                    file.as_raw_fd(),
                    65_536,
                )
            };
            if at == MAP_FAILED {
                return said.answer(refused());
            }
            if !call {
                return said.answer("mapped");
            }
            said.at("the code called");
            // SAFETY: the adding entry lies at `at`, in a mapping the
            // system made read and execute.
            said.answer(unsafe { called(at.cast()) });
        }

        pub(crate) fn questions() -> Vec<Question> {
            let mut questions = vec![
                Question {
                    id: "mac-signature",
                    asked: "what the kernel says of this process's code signature (csops)",
                    expected: "no signature on Intel as cargo builds it, one by the linker on Apple silicon; ad hoc and runtime in the run the workflow signs",
                    run: signature,
                },
                Question {
                    id: "mac-file-written-under",
                    asked: "a file written through another descriptor while a page of it is mapped read+execute, private",
                    expected: "the study does not say; the mapping reading the new byte is why a file that can be written is no place to run code from",
                    run: written_under,
                },
                Question {
                    id: "mac-file-map",
                    asked: "a page of a file that has no signature, mapped read+execute, private",
                    expected: "Apple silicon: refused, or the process is ended when the page is run (point 1: no Apple document found); Intel: mapped (section 4)",
                    run: |said| file_page(said, false),
                },
                Question {
                    id: "mac-file-call",
                    asked: "that page's code called",
                    expected: "Apple silicon: the process is ended, or the mapping was refused (point 1); Intel: 42 (section 4: \"may work\")",
                    run: |said| file_page(said, true),
                },
            ];
            let step = |id, asked, then, expected| Question {
                id,
                asked,
                expected,
                run: route(false, then),
            };
            questions.extend([
                step(
                    "mac-anon-call",
                    "anonymous memory, written, then made read+execute once (mprotect), and called",
                    Then::Called,
                    "called: it returned 42 (Wasmtime's sequence, section 3)",
                ),
                step(
                    "mac-anon-max",
                    "after that: its maximum protection lowered to read+execute (vm_protect)",
                    Then::Lowered,
                    "0 (KERN_SUCCESS) (point 2: JavaScriptCore does it on a remapped region)",
                ),
                step(
                    "mac-anon-region",
                    "after that: both protections read back (mach_vm_region)",
                    Then::ReadBack,
                    "protection r-x, maximum r-x (point 2)",
                ),
                step(
                    "mac-anon-mprotect-write",
                    "after that: mprotect asked for read+write again",
                    Then::MprotectWrite,
                    "refused (section 7, step 4)",
                ),
                step(
                    "mac-anon-vm-protect-write",
                    "after that: vm_protect asked for read+write again",
                    Then::VmProtectWrite,
                    "refused (section 7, step 4)",
                ),
                step(
                    "mac-anon-write",
                    "after that: a byte written to it",
                    Then::Written,
                    "the process is ended by a signal",
                ),
                step(
                    "mac-anon-call-after",
                    "after the lowering: the code called again",
                    Then::CalledAfter,
                    "called: it returned 42",
                ),
            ]);
            // The same with `MAP_JIT`. The study chose the route without
            // it and says of this one only that SpiderMonkey found
            // `mprotect` unable to change such pages since macOS 11.2.
            const UNSAID: &str = "the study does not say (section 3: since macOS 11.2 mprotect cannot change MAP_JIT pages, by SpiderMonkey's note)";
            let step = |id, asked, then| Question {
                id,
                asked,
                expected: UNSAID,
                run: route(true, then),
            };
            questions.extend([
                step(
                    "mac-jit-call",
                    "the same with MAP_JIT: written, made read+execute once (mprotect), and called",
                    Then::Called,
                ),
                step(
                    "mac-jit-max",
                    "MAP_JIT, after that: its maximum protection lowered to read+execute (vm_protect)",
                    Then::Lowered,
                ),
                step(
                    "mac-jit-region",
                    "MAP_JIT, after that: both protections read back (mach_vm_region)",
                    Then::ReadBack,
                ),
                step(
                    "mac-jit-mprotect-write",
                    "MAP_JIT, after that: mprotect asked for read+write again",
                    Then::MprotectWrite,
                ),
                step(
                    "mac-jit-vm-protect-write",
                    "MAP_JIT, after that: vm_protect asked for read+write again",
                    Then::VmProtectWrite,
                ),
                step(
                    "mac-jit-write",
                    "MAP_JIT, after that: a byte written to it",
                    Then::Written,
                ),
                step(
                    "mac-jit-call-after",
                    "MAP_JIT, after the lowering: the code called again",
                    Then::CalledAfter,
                ),
            ]);
            questions
        }

        /// The experiment for a route and a step of it: a function of
        /// its own for each, since a question holds a plain function.
        fn route(jit: bool, then: Then) -> fn(&Said) {
            match (jit, then) {
                (false, Then::Called) => |said| anonymous(said, false, Then::Called),
                (false, Then::Lowered) => |said| anonymous(said, false, Then::Lowered),
                (false, Then::ReadBack) => |said| anonymous(said, false, Then::ReadBack),
                (false, Then::MprotectWrite) => |said| anonymous(said, false, Then::MprotectWrite),
                (false, Then::VmProtectWrite) => {
                    |said| anonymous(said, false, Then::VmProtectWrite)
                }
                (false, Then::Written) => |said| anonymous(said, false, Then::Written),
                (false, Then::CalledAfter) => |said| anonymous(said, false, Then::CalledAfter),
                (true, Then::Called) => |said| anonymous(said, true, Then::Called),
                (true, Then::Lowered) => |said| anonymous(said, true, Then::Lowered),
                (true, Then::ReadBack) => |said| anonymous(said, true, Then::ReadBack),
                (true, Then::MprotectWrite) => |said| anonymous(said, true, Then::MprotectWrite),
                (true, Then::VmProtectWrite) => |said| anonymous(said, true, Then::VmProtectWrite),
                (true, Then::Written) => |said| anonymous(said, true, Then::Written),
                (true, Then::CalledAfter) => |said| anonymous(said, true, Then::CalledAfter),
            }
        }
    }

    /// Windows, on both processors: the study's two mappings and what
    /// refuses a change of each, Arbitrary Code Guard, and what the
    /// system does with a frame of native code it was or was not told of.
    #[cfg(windows)]
    mod sys {
        use super::*;
        use core::ffi::c_void;
        use core::ptr::{null, null_mut};
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

        type Handle = *mut c_void;

        /// `MEMORY_BASIC_INFORMATION` of a 64-bit process. Every field is
        /// there for its place, read or not.
        #[allow(dead_code)]
        #[repr(C)]
        struct MemoryBasicInformation {
            base_address: *mut c_void,
            allocation_base: *mut c_void,
            allocation_protect: u32,
            partition_id: u16,
            region_size: usize,
            state: u32,
            protect: u32,
            kind: u32,
        }

        /// `EXCEPTION_RECORD`, each field there for its place.
        #[allow(dead_code)]
        #[repr(C)]
        struct ExceptionRecord {
            code: u32,
            flags: u32,
            record: *mut ExceptionRecord,
            address: *mut c_void,
            parameters: u32,
            information: [usize; 15],
        }

        /// `EXCEPTION_POINTERS`. The context is the processor's
        /// `CONTEXT`, read here by the offsets of the few words needed.
        #[repr(C)]
        struct ExceptionPointers {
            record: *mut ExceptionRecord,
            context: *mut c_void,
        }

        // kernel32's own, as the system's headers have them for a 64-bit
        // process.
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn CreateFileW(
                name: *const u16,
                access: u32,
                share: u32,
                security: *const c_void,
                disposition: u32,
                flags: u32,
                template: Handle,
            ) -> Handle;
            fn CreateFileMappingW(
                file: Handle,
                security: *const c_void,
                protect: u32,
                size_high: u32,
                size_low: u32,
                name: *const u16,
            ) -> Handle;
            fn MapViewOfFile(
                mapping: Handle,
                access: u32,
                offset_high: u32,
                offset_low: u32,
                bytes: usize,
            ) -> *mut c_void;
            fn UnmapViewOfFile(base: *const c_void) -> i32;
            fn VirtualQuery(
                address: *const c_void,
                info: *mut MemoryBasicInformation,
                len: usize,
            ) -> usize;
            fn VirtualProtect(
                address: *mut c_void,
                size: usize,
                protect: u32,
                old: *mut u32,
            ) -> i32;
            fn DuplicateHandle(
                source_process: Handle,
                source: Handle,
                target_process: Handle,
                target: *mut Handle,
                access: u32,
                inherit: i32,
                options: u32,
            ) -> i32;
            fn GetCurrentProcess() -> Handle;
            fn CloseHandle(handle: Handle) -> i32;
            fn FlushInstructionCache(process: Handle, base: *const c_void, size: usize) -> i32;
            fn SetProcessMitigationPolicy(policy: i32, buffer: *const c_void, len: usize) -> i32;
            fn GetProcessMitigationPolicy(
                process: Handle,
                policy: i32,
                buffer: *mut c_void,
                len: usize,
            ) -> i32;
            fn RtlAddFunctionTable(table: *const c_void, count: u32, base: u64) -> u8;
            fn RtlLookupFunctionEntry(
                pc: u64,
                image_base: *mut u64,
                history: *mut c_void,
            ) -> *mut c_void;
            fn RtlVirtualUnwind(
                handler_type: u32,
                image_base: u64,
                pc: u64,
                entry: *mut c_void,
                context: *mut c_void,
                handler_data: *mut *mut c_void,
                establisher: *mut u64,
                pointers: *mut c_void,
            ) -> *mut c_void;
            fn RtlCaptureStackBackTrace(
                skip: u32,
                capture: u32,
                trace: *mut *mut c_void,
                hash: *mut u32,
            ) -> u16;
            fn AddVectoredExceptionHandler(
                first: u32,
                handler: extern "system" fn(*mut ExceptionPointers) -> i32,
            ) -> *mut c_void;
            fn SetErrorMode(mode: u32) -> u32;
            fn GetModuleHandleW(name: *const u16) -> Handle;
        }

        const GENERIC_READ: u32 = 0x8000_0000;
        const GENERIC_WRITE: u32 = 0x4000_0000;
        const GENERIC_EXECUTE: u32 = 0x2000_0000;
        const FILE_SHARE_READ: u32 = 1;
        const FILE_SHARE_WRITE: u32 = 2;
        const FILE_SHARE_DELETE: u32 = 4;
        const OPEN_EXISTING: u32 = 3;
        const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;
        const INVALID_HANDLE_VALUE: Handle = usize::MAX as Handle;
        const PAGE_READWRITE: u32 = 0x04;
        const PAGE_WRITECOPY: u32 = 0x08;
        const PAGE_EXECUTE_READ: u32 = 0x20;
        const PAGE_EXECUTE_READWRITE: u32 = 0x40;
        const PAGE_EXECUTE_WRITECOPY: u32 = 0x80;
        const FILE_MAP_WRITE: u32 = 0x02;
        const FILE_MAP_READ: u32 = 0x04;
        const FILE_MAP_EXECUTE: u32 = 0x20;
        const SECTION_MAP_WRITE: u32 = 0x02;
        const SECTION_MAP_READ: u32 = 0x04;
        const SECTION_MAP_EXECUTE: u32 = 0x08;
        const DUPLICATE_CLOSE_SOURCE: u32 = 1;
        /// `SEC_NO_CHANGE`, as the kernel's headers have it for a section
        /// whose views keep their protection. The page of
        /// `CreateFileMappingW` does not list it: whether the call takes
        /// it is part of what is asked.
        const SEC_NO_CHANGE: u32 = 0x0040_0000;
        const MEM_MAPPED: u32 = 0x4_0000;
        const MEM_PRIVATE: u32 = 0x2_0000;
        const MEM_IMAGE: u32 = 0x100_0000;
        /// `ProcessDynamicCodePolicy`, and the bit of its one word that
        /// is `ProhibitDynamicCode`.
        const PROCESS_DYNAMIC_CODE_POLICY: i32 = 2;
        const PROHIBIT_DYNAMIC_CODE: u32 = 1;
        /// `SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX |
        /// SEM_NOOPENFILEERRORBOX`.
        const NO_ERROR_BOXES: u32 = 0x0001 | 0x0002 | 0x8000;

        /// A child that faults ends at once, with no window asking
        /// anybody what to do about it.
        pub(crate) fn quiet() {
            // SAFETY: a call that sets a word of this process.
            unsafe { SetErrorMode(NO_ERROR_BOXES) };
        }

        /// A protection's name.
        fn protection(protect: u32) -> &'static str {
            match protect {
                0x01 => "PAGE_NOACCESS",
                0x02 => "PAGE_READONLY",
                PAGE_READWRITE => "PAGE_READWRITE",
                PAGE_WRITECOPY => "PAGE_WRITECOPY",
                0x10 => "PAGE_EXECUTE",
                PAGE_EXECUTE_READ => "PAGE_EXECUTE_READ",
                PAGE_EXECUTE_READWRITE => "PAGE_EXECUTE_READWRITE",
                PAGE_EXECUTE_WRITECOPY => "PAGE_EXECUTE_WRITECOPY",
                _ => "another protection",
            }
        }

        /// A path as the system's wide string, with its end.
        fn wide(path: &std::path::Path) -> Vec<u16> {
            use std::os::windows::ffi::OsStrExt;
            path.as_os_str().encode_wide().chain(Some(0)).collect()
        }

        /// This process.
        fn this_process() -> Handle {
            // SAFETY: a call that gives a constant.
            unsafe { GetCurrentProcess() }
        }

        /// The study's step 1: a view of a file, read and execute from
        /// the start.
        struct FileView {
            file: Handle,
            mapping: Handle,
            at: *mut c_void,
            len: usize,
            path: std::path::PathBuf,
            _folder: tempfile::TempDir,
        }

        impl Drop for FileView {
            fn drop(&mut self) {
                // SAFETY: the view and the two handles are this value's
                // own, and nothing points into the view any more.
                unsafe {
                    UnmapViewOfFile(self.at);
                    CloseHandle(self.mapping);
                    CloseHandle(self.file);
                }
            }
        }

        /// `more` is added to the section's protection: 0, or a flag
        /// that is asked about.
        fn file_view(said: &Said, code: &[u8], more: u32) -> Result<FileView, String> {
            let folder = tempfile::tempdir().map_err(|e| format!("no temporary folder: {e}"))?;
            let path = folder.path().join("code.bin");
            // The code where a program keeps its section: at a multiple
            // of the allocation granularity.
            let mut bytes = vec![0u8; 65_536];
            bytes.extend_from_slice(code);
            std::fs::write(&path, &bytes).map_err(|e| format!("the file was not written: {e}"))?;
            let name = wide(&path);
            said.at("CreateFileW(GENERIC_READ | GENERIC_EXECUTE, FILE_SHARE_READ)");
            // SAFETY: `name` is a wide string with its end, alive for
            // the call; the other arguments are numbers and nulls.
            let file = unsafe {
                CreateFileW(
                    name.as_ptr(),
                    GENERIC_READ | GENERIC_EXECUTE,
                    FILE_SHARE_READ,
                    null(),
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    null_mut(),
                )
            };
            if file == INVALID_HANDLE_VALUE {
                return Err(format!("CreateFileW {}", refused()));
            }
            said.at(if more == 0 {
                "CreateFileMappingW(PAGE_EXECUTE_READ)"
            } else {
                "CreateFileMappingW(PAGE_EXECUTE_READ | SEC_NO_CHANGE)"
            });
            // SAFETY: a handle this process just opened; no name.
            let mapping =
                unsafe { CreateFileMappingW(file, null(), PAGE_EXECUTE_READ | more, 0, 0, null()) };
            if mapping.is_null() {
                let why = format!("CreateFileMappingW(PAGE_EXECUTE_READ) {}", refused());
                // SAFETY: the handle opened above.
                unsafe { CloseHandle(file) };
                return Err(why);
            }
            said.at("MapViewOfFile(FILE_MAP_READ | FILE_MAP_EXECUTE) at offset 65536");
            // SAFETY: a section this process just made, from an offset
            // inside its file.
            let at = unsafe {
                MapViewOfFile(
                    mapping,
                    FILE_MAP_READ | FILE_MAP_EXECUTE,
                    0,
                    65_536,
                    code.len(),
                )
            };
            if at.is_null() {
                let why = format!(
                    "MapViewOfFile(FILE_MAP_READ | FILE_MAP_EXECUTE) {}",
                    refused()
                );
                // SAFETY: the two handles opened above.
                unsafe {
                    CloseHandle(mapping);
                    CloseHandle(file);
                }
                return Err(why);
            }
            Ok(FileView {
                file,
                mapping,
                at,
                len: code.len(),
                path,
                _folder: folder,
            })
        }

        /// The study's step 2: a view, read and execute, of a page-file
        /// section that was written through another view before, and
        /// the one handle kept, which has no write access.
        struct SectionView {
            kept: Handle,
            at: *mut c_void,
            len: usize,
        }

        impl Drop for SectionView {
            fn drop(&mut self) {
                // SAFETY: the view and the handle are this value's own,
                // and nothing points into the view any more.
                unsafe {
                    UnmapViewOfFile(self.at);
                    CloseHandle(self.kept);
                }
            }
        }

        fn section_view(said: &Said, image: &[u8]) -> Result<SectionView, String> {
            let len = image.len();
            said.at("CreateFileMappingW(no file, PAGE_EXECUTE_READWRITE)");
            // SAFETY: no file, no name; numbers.
            let whole = unsafe {
                CreateFileMappingW(
                    INVALID_HANDLE_VALUE,
                    null(),
                    PAGE_EXECUTE_READWRITE,
                    0,
                    len as u32,
                    null(),
                )
            };
            if whole.is_null() {
                return Err(format!(
                    "CreateFileMappingW(no file, PAGE_EXECUTE_READWRITE) {}",
                    refused()
                ));
            }
            said.at("MapViewOfFile(FILE_MAP_WRITE), the code copied in, UnmapViewOfFile");
            // SAFETY: the section made above, whole.
            let writable = unsafe { MapViewOfFile(whole, FILE_MAP_WRITE, 0, 0, len) };
            if writable.is_null() {
                let why = format!("MapViewOfFile(FILE_MAP_WRITE) {}", refused());
                // SAFETY: the handle made above.
                unsafe { CloseHandle(whole) };
                return Err(why);
            }
            // SAFETY: `writable` is `len` bytes this process just mapped
            // read and write, as long as `image`, and the two do not
            // overlap; the view is unmapped before anything else is
            // mapped.
            unsafe {
                core::ptr::copy_nonoverlapping(image.as_ptr(), writable.cast::<u8>(), len);
                UnmapViewOfFile(writable);
            }
            said.at(
                "DuplicateHandle(SECTION_MAP_READ | SECTION_MAP_EXECUTE, DUPLICATE_CLOSE_SOURCE)",
            );
            let mut kept: Handle = null_mut();
            // SAFETY: the handle made above, which this call closes;
            // `kept` is a local the call writes.
            let reduced = unsafe {
                DuplicateHandle(
                    this_process(),
                    whole,
                    this_process(),
                    &mut kept,
                    SECTION_MAP_READ | SECTION_MAP_EXECUTE,
                    0,
                    DUPLICATE_CLOSE_SOURCE,
                )
            };
            if reduced == 0 {
                return Err(format!("DuplicateHandle {}", refused()));
            }
            said.at("MapViewOfFile(FILE_MAP_READ | FILE_MAP_EXECUTE) on the kept handle");
            // SAFETY: the section, by the handle kept.
            let at = unsafe { MapViewOfFile(kept, FILE_MAP_READ | FILE_MAP_EXECUTE, 0, 0, len) };
            if at.is_null() {
                let why = format!(
                    "MapViewOfFile(FILE_MAP_READ | FILE_MAP_EXECUTE) on the kept handle {}",
                    refused()
                );
                // SAFETY: the handle kept above.
                unsafe { CloseHandle(kept) };
                return Err(why);
            }
            said.at("FlushInstructionCache");
            // SAFETY: the view mapped above.
            unsafe { FlushInstructionCache(this_process(), at, len) };
            Ok(SectionView { kept, at, len })
        }

        /// Step 2 as the first answers corrected it: a view, read and
        /// execute, of a page-file section that was written through
        /// another view before, and no handle of the section left.
        struct ClosedView {
            at: *mut c_void,
            len: usize,
        }

        impl Drop for ClosedView {
            fn drop(&mut self) {
                // SAFETY: the view is this value's own, and nothing
                // points into it any more.
                unsafe { UnmapViewOfFile(self.at) };
            }
        }

        /// `more` is added to the section's protection: 0, or a flag
        /// that is asked about.
        fn closed_view(said: &Said, image: &[u8], more: u32) -> Result<ClosedView, String> {
            let len = image.len();
            said.at(if more == 0 {
                "CreateFileMappingW(no file, PAGE_EXECUTE_READWRITE)"
            } else {
                "CreateFileMappingW(no file, PAGE_EXECUTE_READWRITE | SEC_NO_CHANGE)"
            });
            // SAFETY: no file, no name; numbers.
            let section = unsafe {
                CreateFileMappingW(
                    INVALID_HANDLE_VALUE,
                    null(),
                    PAGE_EXECUTE_READWRITE | more,
                    0,
                    len as u32,
                    null(),
                )
            };
            if section.is_null() {
                return Err(format!("CreateFileMappingW {}", refused()));
            }
            said.at("MapViewOfFile(FILE_MAP_WRITE), the code copied in, UnmapViewOfFile");
            // SAFETY: the section made above, whole.
            let writable = unsafe { MapViewOfFile(section, FILE_MAP_WRITE, 0, 0, len) };
            if writable.is_null() {
                let why = format!("MapViewOfFile(FILE_MAP_WRITE) {}", refused());
                // SAFETY: the handle made above.
                unsafe { CloseHandle(section) };
                return Err(why);
            }
            // SAFETY: `writable` is `len` bytes this process just mapped
            // read and write, as long as `image`, and the two do not
            // overlap; the view is unmapped before another is mapped.
            unsafe {
                core::ptr::copy_nonoverlapping(image.as_ptr(), writable.cast::<u8>(), len);
                UnmapViewOfFile(writable);
            }
            said.at("MapViewOfFile(FILE_MAP_READ | FILE_MAP_EXECUTE)");
            // SAFETY: the same section, whole.
            let at = unsafe { MapViewOfFile(section, FILE_MAP_READ | FILE_MAP_EXECUTE, 0, 0, len) };
            if at.is_null() {
                let why = format!(
                    "MapViewOfFile(FILE_MAP_READ | FILE_MAP_EXECUTE) {}",
                    refused()
                );
                // SAFETY: the handle made above.
                unsafe { CloseHandle(section) };
                return Err(why);
            }
            let view = ClosedView { at, len };
            said.at("CloseHandle of the section's one handle");
            // SAFETY: the handle made above, which nothing else holds.
            if unsafe { CloseHandle(section) } == 0 {
                return Err(format!("CloseHandle {}", refused()));
            }
            said.at("FlushInstructionCache");
            // SAFETY: the view mapped above.
            unsafe { FlushInstructionCache(this_process(), at, len) };
            Ok(view)
        }

        fn on_a_closed(said: &Said, more: u32, then: Then) {
            match closed_view(said, &adding(), more) {
                Ok(view) => of_a_view(said, view.at, view.len, then),
                Err(why) => said.answer(why),
            }
        }

        /// What is asked of a view once it is there.
        #[derive(Clone, Copy)]
        enum Then {
            /// Its code is called.
            Called,
            /// `VirtualQuery` is asked about it.
            Queried,
            /// `VirtualProtect` is asked for this protection.
            Protected(u32),
            /// A view with write access is asked of the handle that is
            /// kept.
            MappedWritable,
            /// The file under it is opened for writing (a file's view
            /// only).
            OpenedForWriting,
            /// The kept handle is duplicated with write access asked for
            /// (the section's view only).
            GivenMoreAccess,
            /// The view is made write-copy, a byte of it is written, and
            /// the file is read again (a file's view only).
            CopiedAndWritten,
        }

        /// The first three, which are asked of either view alike.
        fn of_a_view(said: &Said, at: *mut c_void, len: usize, then: Then) {
            match then {
                Then::Called => {
                    said.at("the code called");
                    // SAFETY: the adding entry lies at `at`, in a view
                    // the system mapped read and execute.
                    said.answer(unsafe { called(at.cast()) });
                }
                Then::Queried => {
                    said.at("VirtualQuery");
                    // SAFETY: every bit pattern is a value of the
                    // structure.
                    let mut info: MemoryBasicInformation = unsafe { core::mem::zeroed() };
                    let size = core::mem::size_of::<MemoryBasicInformation>();
                    // SAFETY: `info` is a local of the size given.
                    if unsafe { VirtualQuery(at, &mut info, size) } == 0 {
                        return said.answer(refused());
                    }
                    let kind = match info.kind {
                        MEM_MAPPED => "MEM_MAPPED",
                        MEM_PRIVATE => "MEM_PRIVATE",
                        MEM_IMAGE => "MEM_IMAGE",
                        _ => "another type",
                    };
                    said.answer(format!(
                        "Protect {:#x} ({}), Type {:#x} ({kind}), AllocationProtect {:#x} ({})",
                        info.protect,
                        protection(info.protect),
                        info.kind,
                        info.allocation_protect,
                        protection(info.allocation_protect)
                    ));
                }
                Then::Protected(protect) => {
                    said.at("VirtualProtect");
                    let mut old = 0u32;
                    // SAFETY: the view, whole; `old` is a local the call
                    // writes. Where the system does change it, nothing
                    // writes through it.
                    if unsafe { VirtualProtect(at, len, protect, &mut old) } != 0 {
                        said.answer(format!(
                            "done: the view is {} now, and was {}",
                            protection(protect),
                            protection(old)
                        ));
                    } else {
                        said.answer(refused());
                    }
                }
                Then::MappedWritable
                | Then::OpenedForWriting
                | Then::GivenMoreAccess
                | Then::CopiedAndWritten => {}
            }
        }

        /// A view with write access asked of `handle`.
        fn mapped_writable(said: &Said, handle: Handle, len: usize) {
            said.at("MapViewOfFile(FILE_MAP_WRITE) on the handle that is kept");
            // SAFETY: a section's handle; where the system gives a view
            // it is unmapped at once and nothing is written through it.
            let view = unsafe { MapViewOfFile(handle, FILE_MAP_WRITE, 0, 0, len) };
            if view.is_null() {
                return said.answer(refused());
            }
            // SAFETY: the view just mapped.
            unsafe { UnmapViewOfFile(view) };
            said.answer("mapped: the handle gives a view that can be written");
        }

        fn on_a_file(said: &Said, more: u32, then: Then) {
            let view = match file_view(said, &adding(), more) {
                Ok(view) => view,
                Err(why) => return said.answer(why),
            };
            match then {
                Then::MappedWritable => mapped_writable(said, view.mapping, 0),
                Then::OpenedForWriting => {
                    said.at("CreateFileW(GENERIC_WRITE, every sharing) on the mapped file");
                    let name = wide(&view.path);
                    // SAFETY: `name` is a wide string with its end.
                    let again = unsafe {
                        CreateFileW(
                            name.as_ptr(),
                            GENERIC_WRITE,
                            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                            null(),
                            OPEN_EXISTING,
                            FILE_ATTRIBUTE_NORMAL,
                            null_mut(),
                        )
                    };
                    if again == INVALID_HANDLE_VALUE {
                        return said.answer(refused());
                    }
                    // SAFETY: the handle just opened.
                    unsafe { CloseHandle(again) };
                    said.answer("opened: the mapped file can be written");
                }
                Then::CopiedAndWritten => {
                    said.at("VirtualProtect to PAGE_EXECUTE_WRITECOPY");
                    let mut old = 0u32;
                    // SAFETY: the view, whole; `old` is a local the call
                    // writes.
                    let done = unsafe {
                        VirtualProtect(view.at, view.len, PAGE_EXECUTE_WRITECOPY, &mut old)
                    };
                    if done == 0 {
                        return said.answer(refused());
                    }
                    said.at("a byte of the view written");
                    let first = view.at.cast::<u8>();
                    // SAFETY: the view's first byte, which the system
                    // just said may be written, to a copy of this
                    // process's own.
                    let (was, is) = unsafe {
                        let was = first.read_volatile();
                        first.write_volatile(was ^ 0xFF);
                        (was, first.read_volatile())
                    };
                    said.at("the file read again");
                    match std::fs::read(&view.path) {
                        Ok(bytes) if bytes.get(65_536) == Some(&was) => said.answer(format!(
                            "the view's byte was {was:#04x} and is {is:#04x}; the file's is {was:#04x} still: the copy is the process's own"
                        )),
                        Ok(bytes) => said.answer(format!(
                            "the view's byte was {was:#04x} and is {is:#04x}; the file's is {:?} now",
                            bytes.get(65_536)
                        )),
                        Err(e) => said.answer(format!(
                            "the view's byte was {was:#04x} and is {is:#04x}; the file was not read again: {e}"
                        )),
                    }
                }
                other => of_a_view(said, view.at, view.len, other),
            }
        }

        fn on_a_section(said: &Said, then: Then) {
            let view = match section_view(said, &adding()) {
                Ok(view) => view,
                Err(why) => return said.answer(why),
            };
            match then {
                Then::MappedWritable => mapped_writable(said, view.kept, view.len),
                Then::GivenMoreAccess => {
                    said.at(
                        "DuplicateHandle(SECTION_MAP_READ | SECTION_MAP_WRITE) of the kept handle",
                    );
                    let mut more: Handle = null_mut();
                    // SAFETY: the kept handle, which stays open; `more`
                    // is a local the call writes.
                    let done = unsafe {
                        DuplicateHandle(
                            this_process(),
                            view.kept,
                            this_process(),
                            &mut more,
                            SECTION_MAP_READ | SECTION_MAP_WRITE,
                            0,
                            0,
                        )
                    };
                    if done == 0 {
                        return said.answer(refused());
                    }
                    said.at("MapViewOfFile(FILE_MAP_WRITE) on the handle it gave");
                    // SAFETY: a section's handle; a view the system
                    // gives is unmapped at once, unwritten.
                    let writable = unsafe { MapViewOfFile(more, FILE_MAP_WRITE, 0, 0, view.len) };
                    let came = if writable.is_null() {
                        format!(
                            "a handle was given, and a view with write access of it {}",
                            refused()
                        )
                    } else {
                        // SAFETY: the view just mapped.
                        unsafe { UnmapViewOfFile(writable) };
                        "a handle was given, and it gives a view that can be written".to_string()
                    };
                    // SAFETY: the handle the call gave.
                    unsafe { CloseHandle(more) };
                    said.answer(came);
                }
                other => of_a_view(said, view.at, view.len, other),
            }
        }

        /// Arbitrary Code Guard, set by this process on itself and read
        /// back.
        pub(crate) fn guarded(said: &Said) -> Result<(), String> {
            said.at("SetProcessMitigationPolicy(ProcessDynamicCodePolicy, ProhibitDynamicCode)");
            let policy: u32 = PROHIBIT_DYNAMIC_CODE;
            // SAFETY: a pointer to a local of the four bytes given.
            let set = unsafe {
                SetProcessMitigationPolicy(
                    PROCESS_DYNAMIC_CODE_POLICY,
                    (&policy as *const u32).cast(),
                    4,
                )
            };
            if set == 0 {
                return Err(format!("the policy was not set: {}", refused()));
            }
            said.at("GetProcessMitigationPolicy(ProcessDynamicCodePolicy)");
            let mut now = 0u32;
            // SAFETY: a pointer to a local of the four bytes given.
            let read = unsafe {
                GetProcessMitigationPolicy(
                    this_process(),
                    PROCESS_DYNAMIC_CODE_POLICY,
                    (&mut now as *mut u32).cast(),
                    4,
                )
            };
            if read == 0 {
                return Err(format!(
                    "the policy was set and not read back: {}",
                    refused()
                ));
            }
            if now & PROHIBIT_DYNAMIC_CODE == 0 {
                return Err(format!("the policy was set and reads back as {now:#x}"));
            }
            Ok(())
        }

        fn guarded_then(said: &Said, file: bool) {
            if let Err(why) = guarded(said) {
                return said.answer(why);
            }
            said.at("the policy is on, and reads back as on");
            if file {
                on_a_file(said, 0, Then::Called)
            } else {
                on_a_section(said, Then::Called)
            }
        }

        // ----- a frame of native code, told to the system or not -------

        /// Where the code that was made runnable lies, for the two
        /// functions that say where an address is.
        static MADE_AT: AtomicUsize = AtomicUsize::new(0);
        static MADE_LEN: AtomicUsize = AtomicUsize::new(0);

        /// A body made runnable by the study's step 2.
        pub(crate) struct Made {
            view: SectionView,
        }

        impl Made {
            pub(crate) fn enter(&self, at: u32, ctx: &mut Context, host: &mut Asker) -> Stop {
                // SAFETY: `made` put a body of the fixture's at the
                // view's start, which has every resume index, and the
                // system mapped the view read and execute.
                unsafe { loader::enter_at(self.view.at.cast(), at, ctx, host) }
            }
        }

        /// The table the system is told a body's frame by, for a body of
        /// `code_len` bytes at the start of the view, the table lying
        /// `table_at` bytes from it: one `RUNTIME_FUNCTION` and, after
        /// it, the one `UNWIND_INFO` that says the function begins
        /// `push rbp; mov rbp, rsp`. Every function of cig's does, so in
        /// a loader one such record covers all the code.
        #[cfg(target_arch = "x86_64")]
        fn table(code_len: u32, table_at: u32, _frame: u32) -> Vec<u8> {
            let mut table = Vec::new();
            // RUNTIME_FUNCTION: where the function begins and ends and
            // where its unwind information lies, each counted from the
            // base.
            table.extend(0u32.to_le_bytes());
            table.extend(code_len.to_le_bytes());
            table.extend((table_at + 12).to_le_bytes());
            // UNWIND_INFO: version 1, no flags; a prolog of 4 bytes; two
            // codes; the frame register is rbp (5), at offset 0.
            table.extend([0x01, 0x04, 0x02, 0x05]);
            // The codes, the later first: at offset 4, UWOP_SET_FPREG
            // (3); at offset 1, UWOP_PUSH_NONVOL (0) of rbp (5).
            table.extend([0x04, 0x03, 0x01, 0x50]);
            table
        }

        /// The same for aarch64: one `RUNTIME_FUNCTION` whose second
        /// word is the packed form, which says a function of
        /// `code_len / 4` instructions that begins `stp x29, x30, [sp,
        /// #-frame]!; mov x29, sp` and ends the other way round: flag 1,
        /// the length from bit 2, no register saved beside the pair
        /// (CR 3, from bit 21), and the frame in units of sixteen bytes
        /// from bit 23.
        #[cfg(target_arch = "aarch64")]
        fn table(code_len: u32, _table_at: u32, frame: u32) -> Vec<u8> {
            let packed = 1 | ((code_len / 4) << 2) | (3 << 21) | ((frame / 16) << 23);
            [0u32.to_le_bytes(), packed.to_le_bytes()].concat()
        }

        /// `code` made runnable by the study's step 2, at the start of
        /// its view. With `record`, the table of [`table`] lies after it
        /// in the same view, and the system is told of it
        /// (`RtlAddFunctionTable`). `frame` is how many bytes of stack
        /// the body's first instruction takes on aarch64.
        pub(crate) fn made(
            said: &Said,
            code: &[u8],
            frame: u32,
            record: bool,
        ) -> Result<Made, String> {
            let mut image = code.to_vec();
            let table_at = code.len().div_ceil(16) * 16;
            if record {
                image.resize(table_at, 0);
                image.extend(table(code.len() as u32, table_at as u32, frame));
            }
            let view = section_view(said, &image)?;
            MADE_AT.store(view.at as usize, Ordering::SeqCst);
            MADE_LEN.store(code.len(), Ordering::SeqCst);
            if record {
                said.at("RtlAddFunctionTable(one record, in the view)");
                // SAFETY: the table lies in the view, which stays mapped
                // for as long as the process runs the code, and says one
                // function inside the view.
                let told = unsafe {
                    RtlAddFunctionTable(
                        view.at.cast::<u8>().add(table_at).cast(),
                        1,
                        view.at as u64,
                    )
                };
                if told == 0 {
                    return Err("RtlAddFunctionTable refused the table".to_string());
                }
            }
            Ok(Made { view })
        }

        /// Where the program's own image lies: its base and its length,
        /// read from its header.
        fn program() -> (usize, usize) {
            // SAFETY: the handle of the program's own image is its base,
            // and its header is mapped for as long as it runs: the
            // offset of the new header at 0x3C, and in it the image's
            // size, 0x50 bytes on.
            unsafe {
                let base = GetModuleHandleW(null()) as usize;
                let header = (base + 0x3C) as *const u32;
                let size = (base + header.read_unaligned() as usize + 0x50) as *const u32;
                (base, size.read_unaligned() as usize)
            }
        }

        /// Where an address lies, of the three places a frame of these
        /// experiments can be in.
        fn place(address: usize) -> &'static str {
            let (at, len) = (
                MADE_AT.load(Ordering::SeqCst),
                MADE_LEN.load(Ordering::SeqCst),
            );
            let (base, size) = program();
            if address >= at && address < at + len {
                "the body"
            } else if address >= base && address < base + size {
                "the program"
            } else {
                "elsewhere"
            }
        }

        /// Places in a row, each with how often it came: `3 the
        /// program, 1 the body, ..`.
        fn runs(places: &[&'static str]) -> String {
            let mut said: Vec<(usize, &str)> = Vec::new();
            for place in places {
                match said.last_mut() {
                    Some((count, last)) if last == place => *count += 1,
                    _ => said.push((1, place)),
                }
            }
            let parts: Vec<String> = said
                .iter()
                .map(|(n, place)| format!("{n} {place}"))
                .collect();
            if parts.is_empty() {
                "none".to_string()
            } else {
                parts.join(", ")
            }
        }

        /// What a backtrace taken here holds: how many frames the
        /// standard library finds, and where the frames lie that the
        /// system itself finds, from this one outward.
        pub(crate) fn trace() -> String {
            let mut frames = [null_mut::<c_void>(); 62];
            // SAFETY: `frames` has room for as many as are asked for.
            let found = unsafe { RtlCaptureStackBackTrace(0, 62, frames.as_mut_ptr(), null_mut()) };
            let places: Vec<&'static str> = frames[..usize::from(found)]
                .iter()
                .map(|frame| place(*frame as usize))
                .collect();
            format!(
                "{} frames by the standard library; by RtlCaptureStackBackTrace: {}",
                frames_of_std(),
                runs(&places)
            )
        }

        /// The processor's `CONTEXT`, as bytes: how long it is and where
        /// the program counter and the stack pointer lie in it.
        #[cfg(target_arch = "x86_64")]
        mod layout {
            pub(super) const SIZE: usize = 1232;
            pub(super) const PC: usize = 0xF8;
            pub(super) const SP: usize = 0x98;
        }

        /// The same for aarch64, with the link register.
        #[cfg(target_arch = "aarch64")]
        mod layout {
            pub(super) const SIZE: usize = 912;
            pub(super) const PC: usize = 0x108;
            pub(super) const LR: usize = 0xF8;
        }

        /// A copy of a `CONTEXT`, aligned as the system wants one.
        #[repr(C, align(16))]
        struct ContextCopy([u8; layout::SIZE]);

        impl ContextCopy {
            fn word(&self, at: usize) -> u64 {
                let mut word = [0u8; 8];
                word.copy_from_slice(&self.0[at..at + 8]);
                u64::from_le_bytes(word)
            }

            fn set(&mut self, at: usize, word: u64) {
                self.0[at..at + 8].copy_from_slice(&word.to_le_bytes());
            }
        }

        /// Walk the stack from `context` as the system's own unwinder
        /// does: by the function entry of each frame's address, and,
        /// where there is none, by the rule for a function that has no
        /// frame. Says where each frame's address lies.
        fn walked(frame: &mut ContextCopy) -> String {
            let mut places: Vec<&'static str> = Vec::new();
            for _ in 0..24 {
                let pc = frame.word(layout::PC);
                if pc == 0 {
                    break;
                }
                places.push(place(pc as usize));
                // The walk so far, before the next step is taken: that
                // step reads memory a wrong walk may have led it to.
                Said.at(&format!("the walk so far: {}", runs(&places)));
                let mut image = 0u64;
                // SAFETY: a lookup by an address; `image` is a local the
                // call writes.
                let entry = unsafe { RtlLookupFunctionEntry(pc, &mut image, null_mut()) };
                if entry.is_null() {
                    // No entry: the system takes the function for one
                    // with no frame of its own.
                    #[cfg(target_arch = "x86_64")]
                    {
                        // Its return address is what the stack pointer
                        // points at.
                        let sp = frame.word(layout::SP);
                        if sp == 0 || sp % 8 != 0 {
                            break;
                        }
                        // SAFETY: the stack pointer of a frame of this
                        // thread, or eight bytes a step above one: on
                        // the thread's stack, below its start.
                        let back = unsafe { (sp as *const u64).read() };
                        frame.set(layout::PC, back);
                        frame.set(layout::SP, sp + 8);
                    }
                    #[cfg(target_arch = "aarch64")]
                    {
                        // Its return address is in the link register.
                        let back = frame.word(layout::LR);
                        if back == 0 || back == pc {
                            break;
                        }
                        frame.set(layout::PC, back);
                        frame.set(layout::LR, 0);
                    }
                } else {
                    let mut data = null_mut::<c_void>();
                    let mut established = 0u64;
                    // SAFETY: the entry the system gave for this address
                    // and its image; the context is a copy of the right
                    // size and alignment, which the call rewrites to the
                    // caller's.
                    unsafe {
                        RtlVirtualUnwind(
                            0,
                            image,
                            pc,
                            entry,
                            frame.0.as_mut_ptr().cast(),
                            &mut data,
                            &mut established,
                            null_mut(),
                        );
                    }
                }
            }
            runs(&places)
        }

        /// Whether a fault was seen already: a second one is the walk's
        /// own.
        static SEEN: AtomicBool = AtomicBool::new(false);

        /// What the system calls first when the processor faults: say
        /// what faulted where, whether the system knows a function
        /// there, and how far a walk from there gets. Then let the fault
        /// go on, which ends the process.
        extern "system" fn on_fault(info: *mut ExceptionPointers) -> i32 {
            /// `EXCEPTION_CONTINUE_SEARCH`.
            const GO_ON: i32 = 0;
            if SEEN.swap(true, Ordering::SeqCst) {
                return GO_ON;
            }
            // SAFETY: the system hands a handler a record and a context
            // that live for the length of the call.
            let (code, address, theirs) = unsafe {
                let record = (*info).record;
                ((*record).code, (*record).address as usize, (*info).context)
            };
            let mut copy = ContextCopy([0; layout::SIZE]);
            // SAFETY: the context the system handed over is that many
            // bytes, and the copy is a local of the same length.
            unsafe {
                core::ptr::copy_nonoverlapping(
                    theirs.cast::<u8>(),
                    copy.0.as_mut_ptr(),
                    layout::SIZE,
                )
            };
            let mut image = 0u64;
            // SAFETY: a lookup by an address.
            let known = !unsafe { RtlLookupFunctionEntry(address as u64, &mut image, null_mut()) }
                .is_null();
            let first = format!(
                "fault {code:#010X} in {}, where the system knows {}",
                place(address),
                if known { "a function" } else { "no function" }
            );
            Said.at(&first);
            let walk = walked(&mut copy);
            Said.answer(format!("{first}; a walk from there: {walk}"));
            GO_ON
        }

        /// Have the system call [`on_fault`] when the processor faults.
        pub(crate) fn watch_faults(_made: &Made) {
            // SAFETY: a handler that lives as long as the program.
            unsafe { AddVectoredExceptionHandler(1, on_fault) };
        }

        pub(crate) fn questions() -> Vec<Question> {
            vec![
                Question {
                    id: "win-file-call",
                    asked: "step 1: a file opened GENERIC_READ | GENERIC_EXECUTE and FILE_SHARE_READ, a PAGE_EXECUTE_READ section of it, a read+execute view at offset 65536, and its code called",
                    expected: "called: it returned 42 (section 7, step 1)",
                    run: |said| on_a_file(said, 0, Then::Called),
                },
                Question {
                    id: "win-file-query",
                    asked: "step 1's view: what VirtualQuery says of it",
                    expected: "PAGE_EXECUTE_READ and MEM_MAPPED (section 7, step 1)",
                    run: |said| on_a_file(said, 0, Then::Queried),
                },
                Question {
                    id: "win-file-protect-rw",
                    asked: "step 1's view: VirtualProtect to PAGE_READWRITE",
                    expected: "refused (point 4: reasoned, not measured)",
                    run: |said| on_a_file(said, 0, Then::Protected(PAGE_READWRITE)),
                },
                Question {
                    id: "win-file-protect-rwx",
                    asked: "step 1's view: VirtualProtect to PAGE_EXECUTE_READWRITE",
                    expected: "refused (point 4)",
                    run: |said| on_a_file(said, 0, Then::Protected(PAGE_EXECUTE_READWRITE)),
                },
                Question {
                    id: "win-file-protect-copy",
                    asked: "step 1's view: VirtualProtect to PAGE_EXECUTE_WRITECOPY",
                    expected: "done (measured 2026-12-26): a copy of the process's own, see `win-file-copy-write`",
                    run: |said| on_a_file(said, 0, Then::Protected(PAGE_EXECUTE_WRITECOPY)),
                },
                Question {
                    id: "win-file-open-write",
                    asked: "step 1's file, opened for writing while it is mapped (GENERIC_WRITE, every sharing)",
                    expected: "refused, sharing violation (32) (section 7, step 1)",
                    run: |said| on_a_file(said, 0, Then::OpenedForWriting),
                },
                Question {
                    id: "win-file-map-write",
                    asked: "step 1's section: a second view of it with FILE_MAP_WRITE",
                    expected: "refused: the section is PAGE_EXECUTE_READ (section 5)",
                    run: |said| on_a_file(said, 0, Then::MappedWritable),
                },
                Question {
                    id: "win-section-call",
                    asked: "step 2 as first written: a page-file section made PAGE_EXECUTE_READWRITE, written through a FILE_MAP_WRITE view that is unmapped again, its handle exchanged for one with SECTION_MAP_READ | SECTION_MAP_EXECUTE only, a read+execute view of that, and its code called",
                    expected: "called: it returned 42 (section 7, step 2)",
                    run: |said| on_a_section(said, Then::Called),
                },
                Question {
                    id: "win-section-query",
                    asked: "step 2's view: what VirtualQuery says of it",
                    expected: "PAGE_EXECUTE_READ and MEM_MAPPED",
                    run: |said| on_a_section(said, Then::Queried),
                },
                Question {
                    id: "win-section-map-write",
                    asked: "step 2's kept handle: a view of it with FILE_MAP_WRITE",
                    expected: "refused, access denied (5) (section 7, step 2)",
                    run: |said| on_a_section(said, Then::MappedWritable),
                },
                Question {
                    id: "win-section-more-access",
                    asked: "step 2's kept handle: duplicated with SECTION_MAP_WRITE asked for, and a view with FILE_MAP_WRITE of what that gives",
                    expected: "a handle is given, and its view can be written (measured 2026-12-26): why no handle is kept",
                    run: |said| on_a_section(said, Then::GivenMoreAccess),
                },
                Question {
                    id: "win-section-protect-rw",
                    asked: "step 2's view: VirtualProtect to PAGE_READWRITE",
                    expected: "refused (section 7, step 2; point 4)",
                    run: |said| on_a_section(said, Then::Protected(PAGE_READWRITE)),
                },
                Question {
                    id: "win-section-protect-rwx",
                    asked: "step 2's view: VirtualProtect to PAGE_EXECUTE_READWRITE",
                    expected: "refused (section 7, step 2; point 4)",
                    run: |said| on_a_section(said, Then::Protected(PAGE_EXECUTE_READWRITE)),
                },
                Question {
                    id: "win-closed-call",
                    asked: "step 2 as corrected: the same section, written the same way, a read+execute view of it, and then its one handle closed; its code called",
                    expected: "called: it returned 42: a view keeps its section without a handle",
                    run: |said| on_a_closed(said, 0, Then::Called),
                },
                Question {
                    id: "win-closed-query",
                    asked: "corrected step 2's view: what VirtualQuery says of it",
                    expected: "PAGE_EXECUTE_READ and MEM_MAPPED",
                    run: |said| on_a_closed(said, 0, Then::Queried),
                },
                Question {
                    id: "win-closed-protect-rw",
                    asked: "corrected step 2's view: VirtualProtect to PAGE_READWRITE",
                    expected: "refused (87), as `win-section-protect-rw` was",
                    run: |said| on_a_closed(said, 0, Then::Protected(PAGE_READWRITE)),
                },
                Question {
                    id: "win-closed-protect-rwx",
                    asked: "corrected step 2's view: VirtualProtect to PAGE_EXECUTE_READWRITE",
                    expected: "refused (87), as `win-section-protect-rwx` was",
                    run: |said| on_a_closed(said, 0, Then::Protected(PAGE_EXECUTE_READWRITE)),
                },
                Question {
                    id: "win-closed-protect-copy",
                    asked: "corrected step 2's view: VirtualProtect to PAGE_EXECUTE_WRITECOPY",
                    expected: "not known: it was done on step 1's view of a file (`win-file-protect-copy`)",
                    run: |said| on_a_closed(said, 0, Then::Protected(PAGE_EXECUTE_WRITECOPY)),
                },
                Question {
                    id: "win-closed-protect-wcopy",
                    asked: "corrected step 2's view: VirtualProtect to PAGE_WRITECOPY",
                    expected: "not known",
                    run: |said| on_a_closed(said, 0, Then::Protected(PAGE_WRITECOPY)),
                },
                Question {
                    id: "win-file-protect-wcopy",
                    asked: "step 1's view: VirtualProtect to PAGE_WRITECOPY",
                    expected: "not known: PAGE_EXECUTE_WRITECOPY was done",
                    run: |said| on_a_file(said, 0, Then::Protected(PAGE_WRITECOPY)),
                },
                Question {
                    id: "win-file-copy-write",
                    asked: "step 1's view made PAGE_EXECUTE_WRITECOPY, a byte of it written, and the file read again",
                    expected: "the view's byte changes and the file's does not: the copy is the process's own",
                    run: |said| on_a_file(said, 0, Then::CopiedAndWritten),
                },
                Question {
                    id: "win-file-nochange-call",
                    asked: "step 1 with SEC_NO_CHANGE (0x400000) added to the section's protection, and its code called",
                    expected: "not known: whether CreateFileMappingW takes the flag at all",
                    run: |said| on_a_file(said, SEC_NO_CHANGE, Then::Called),
                },
                Question {
                    id: "win-file-nochange-protect-copy",
                    asked: "step 1 with SEC_NO_CHANGE, and its view: VirtualProtect to PAGE_EXECUTE_WRITECOPY",
                    expected: "not known; refused is what would make the flag worth taking",
                    run: |said| {
                        on_a_file(said, SEC_NO_CHANGE, Then::Protected(PAGE_EXECUTE_WRITECOPY))
                    },
                },
                Question {
                    id: "win-closed-nochange-call",
                    asked: "corrected step 2 with SEC_NO_CHANGE (0x400000) added to the section's protection, and its code called",
                    expected: "not known: whether the call takes the flag, and whether a second view of another protection is given then",
                    run: |said| on_a_closed(said, SEC_NO_CHANGE, Then::Called),
                },
                Question {
                    id: "win-closed-nochange-protect-copy",
                    asked: "corrected step 2 with SEC_NO_CHANGE, and its view: VirtualProtect to PAGE_EXECUTE_WRITECOPY",
                    expected: "not known; refused is what would make the flag worth taking",
                    run: |said| {
                        on_a_closed(said, SEC_NO_CHANGE, Then::Protected(PAGE_EXECUTE_WRITECOPY))
                    },
                },
                #[cfg(target_arch = "x86_64")]
                Question {
                    id: "loader-bytes-acg",
                    asked: "Arbitrary Code Guard set by the process on itself, then cig-native's own loader for code that lies in no file",
                    expected: "refused before anything is tried, with the policy's name and error 1655",
                    run: |said| match guarded(said) {
                        Ok(()) => loader_called(said),
                        Err(why) => said.answer(why),
                    },
                },
                Question {
                    id: "win-acg-file-call",
                    asked: "Arbitrary Code Guard set by the process on itself, then step 1 and its code called",
                    expected: "refused at MapViewOfFile with error 1655, the process alive (measured 2026-12-26; Chromium's comment said 42)",
                    run: |said| guarded_then(said, true),
                },
                Question {
                    id: "win-acg-section-call",
                    asked: "Arbitrary Code Guard set by the process on itself, then step 2 and its code called",
                    expected: "refused at MapViewOfFile with error 1655, the process alive (measured 2026-12-26)",
                    run: |said| guarded_then(said, false),
                },
                Question {
                    id: "panic-record",
                    asked: "a panic in a helper, a body's frame above it, the system told of that frame (RtlAddFunctionTable)",
                    expected: "caught at the glue and resumed once the body returned",
                    run: |said| ask(said, Does::Panics, true),
                },
                Question {
                    id: "trace-record",
                    asked: "a backtrace taken in a helper, a body's frame above it, the system told of that frame",
                    expected: "whole: the body's frame, and the program's frames beyond it (section 5)",
                    run: |said| ask(said, Does::Traces, true),
                },
                Question {
                    id: "fault-record",
                    asked: "a fault inside a body (it reads address 0), the system told of its frame",
                    expected: "the process ends with 0xC0000005, and the walk reaches the program's frames (section 5)",
                    run: |said| fault(said, true),
                },
            ]
        }
    }
}
