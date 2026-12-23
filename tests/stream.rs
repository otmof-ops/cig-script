// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! A script that comes from a stream (#362), held with the real binary: a
//! pipe on `/dev/stdin`, an inherited descriptor (`/dev/fd/3`, as a process
//! substitution gives one) and a named pipe whose one writer writes once.
//! Each gives its text to one read. A command runs, checks or lists that
//! text as it does a file's, or refuses with what to do (E810) where the
//! script would have to be read again; none works on nothing.
//!
//! A command that opened its script a second time would read nothing from
//! the first two and wait for ever on the third, so every command here is
//! given a time limit. The count of opens of a regular file needs Linux and
//! `strace`. Where there is none that test says so and holds nothing;
//! `CIG_REQUIRE_STREAM_TRACE=1` turns that into a failure.

#![cfg(unix)]

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::OnceLock;
use std::time::Duration;
use wait_timeout::ChildExt;

/// How long a command may take before it is taken to be waiting for a
/// second read of its script.
const LIMIT: Duration = Duration::from_secs(90);

/// Does this cig load native code, so that `cig cherry warm` has work to do?
const LOADS_NATIVE_CODE: bool = cfg!(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
));

/// A run that prints, burns and ends with a status of its own.
const SCRIPT: &str =
    "exhale \"hello from the script\"\nburn { fs.write_text(\"out.txt\", \"made\") }\nexit(7)\n";

/// How a script reaches `cig`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum By {
    /// By its file's name.
    File,
    /// A pipe that is standard input, named `/dev/stdin`.
    Stdin,
    /// A pipe on descriptor 3, named `/dev/fd/3`.
    Descriptor,
    /// A named pipe: one writer, which writes the text once and closes.
    NamedPipe,
}

/// The streams a script can come by on this system. A descriptor past the
/// three standard ones has a name wherever a shell would hand one out: on
/// Linux, on macOS, and on FreeBSD once `fdescfs` is mounted on `/dev/fd`.
/// A FreeBSD without it says so here and is held to the other two.
fn streams() -> impl Iterator<Item = By> {
    static SERVED: OnceLock<bool> = OnceLock::new();
    let served = *SERVED.get_or_init(|| {
        let served = Command::new("sh")
            .args(["-c", "exec 3</dev/null && : </dev/fd/3"])
            .stderr(Stdio::null())
            .status()
            .expect("start sh")
            .success();
        assert!(
            served || cfg!(target_os = "freebsd"),
            "descriptor 3 has no name here, and only a FreeBSD without fdescfs is known for that"
        );
        if !served {
            eprintln!("no fdescfs on /dev/fd: a script by a descriptor's name is not held here");
        }
        served
    });
    [By::Stdin, By::Descriptor, By::NamedPipe]
        .into_iter()
        .filter(move |by| served || *by != By::Descriptor)
}

impl By {
    /// The name `cig` is given, for a script whose file is `file`.
    fn name(self, file: &str) -> String {
        match self {
            By::File => file.to_string(),
            By::Stdin => "/dev/stdin".to_string(),
            By::Descriptor => "/dev/fd/3".to_string(),
            By::NamedPipe => "script.pipe".to_string(),
        }
    }
}

struct Sandbox {
    dir: tempfile::TempDir,
}

impl Sandbox {
    fn new() -> Sandbox {
        Sandbox {
            dir: tempfile::tempdir().expect("a scratch folder"),
        }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn home(&self) -> PathBuf {
        self.path().join("home")
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.path().join(name), text).expect("write a file");
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.path().join(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
    }

    /// `exe` in the sandbox: its own home and keys, nothing of the caller's
    /// that chooses an engine, a trial or a budget, and no child of its own
    /// unless a test asks for one.
    fn command(&self, exe: &Path) -> Command {
        let mut c = Command::new(exe);
        c.current_dir(self.path())
            .env("HOME", self.path())
            .env("CIGSCRIPT_HOME", self.home())
            .env("CIG_KEYS_DIR", self.path().join("keys"))
            .env("XDG_CONFIG_HOME", self.path().join("config"))
            .env("XDG_DATA_HOME", self.path().join("data"))
            .env("XDG_STATE_HOME", self.path().join("state"))
            .env("XDG_CACHE_HOME", self.path().join("cache"))
            .env("NO_COLOR", "1")
            .env("CIG_SEAL_KEY", "file")
            .env("CIG_AUTO_LOWER", "off")
            .env("CIG_JOURNAL_ZST", "off")
            .env("CIG_DOCTOR", "0")
            .env("CIG_REPORTS", "never")
            .env("CIG_BUDGET_SYNC", "1")
            .env("CIG_INTERNAL_TRACKER_DIR", self.path().join("tracker"))
            .env("CIG_UPDATE_MANIFEST", self.path().join("no-releases.json"))
            .env_remove("CI")
            .env_remove("CIG_ENGINE")
            .env_remove("CIG_MAX_STEPS")
            .env_remove("CIG_DISPATCHED");
        c
    }

    /// `cig <before> <the script> <after>`, the script `file` given `by`
    /// that way, with `envs` besides the sandbox's own.
    fn cig_env(
        &self,
        by: By,
        before: &[&str],
        file: &str,
        after: &[&str],
        envs: &[(&str, &str)],
    ) -> Output {
        let text = self.read(file);
        let name = by.name(file);
        let cig = Path::new(env!("CARGO_BIN_EXE_cig"));
        let mut command = match by {
            // A shell puts the pipe it was given as standard input on
            // descriptor 3 and becomes `cig`, whose standard input is then
            // the null device.
            By::Descriptor => {
                let mut c = self.command(Path::new("sh"));
                c.args(["-c", "exec \"$0\" \"$@\" 3<&0 </dev/null"])
                    .arg(cig);
                c
            }
            _ => self.command(cig),
        };
        command
            .args(before)
            .arg(&name)
            .args(after)
            .envs(envs.iter().copied());
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        match by {
            By::File | By::NamedPipe => command.stdin(Stdio::null()),
            By::Stdin | By::Descriptor => command.stdin(Stdio::piped()),
        };
        let pipe = self.path().join(&name);
        let mut writer = None;
        if by == By::NamedPipe {
            let _ = fs::remove_file(&pipe);
            let made = Command::new("mkfifo").arg(&pipe).status().expect("mkfifo");
            assert!(made.success(), "mkfifo {}", pipe.display());
            let (pipe, text) = (pipe.clone(), text.clone());
            // The one writer: its open waits for a reader, it writes the
            // text once, and it closes.
            writer = Some(std::thread::spawn(move || {
                if let Ok(mut f) = fs::OpenOptions::new().write(true).open(&pipe) {
                    let _ = f.write_all(text.as_bytes());
                }
            }));
        }
        let mut child = command.spawn().expect("start cig");
        if let Some(mut stdin) = child.stdin.take() {
            // The text is far smaller than a pipe holds: written once,
            // then the pipe is closed.
            let _ = stdin.write_all(text.as_bytes());
        }
        let ended = child.wait_timeout(LIMIT).expect("wait for cig");
        if ended.is_none() {
            child.kill().ok();
            child.wait().ok();
        }
        if let Some(writer) = writer {
            // A writer nobody read from is still in its open: a reader
            // that does not wait lets it go.
            use std::os::unix::fs::OpenOptionsExt;
            let _reader = fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&pipe);
            writer.join().expect("the writer");
            let _ = fs::remove_file(&pipe);
        }
        assert!(
            ended.is_some(),
            "cig {before:?} {name} {after:?} did not end in {LIMIT:?}: it waits for a second read of its script"
        );
        child.wait_with_output().expect("what cig printed")
    }

    fn cig_by(&self, by: By, before: &[&str], file: &str, after: &[&str]) -> Output {
        self.cig_env(by, before, file, after, &[])
    }

    /// `cig <args>`, with nothing on standard input.
    fn cig(&self, args: &[&str]) -> Output {
        let mut child = self
            .command(Path::new(env!("CARGO_BIN_EXE_cig")))
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start cig");
        if child.wait_timeout(LIMIT).expect("wait for cig").is_none() {
            child.kill().ok();
            child.wait().ok();
            panic!("cig {args:?} did not end in {LIMIT:?}");
        }
        child.wait_with_output().expect("what cig printed")
    }

    /// The runs of the home, newest first, as `cig --json runs` lists them.
    fn runs(&self) -> Vec<serde_json::Value> {
        let out = self.cig(&["--json", "runs"]);
        serde_json::from_slice(&out.stdout).expect("what runs --json prints")
    }

    /// The newest run's journal: each line without what differs from run
    /// to run (the run's id, the time, the chain's hashes).
    fn newest_journal(&self) -> Vec<serde_json::Value> {
        let runs = self.runs();
        let id = runs[0]["id"].as_str().expect("the newest run's id");
        let journal = self.home().join("runs").join(id).join("journal.jsonl");
        fs::read_to_string(&journal)
            .unwrap_or_else(|e| panic!("{}: {e}", journal.display()))
            .lines()
            .map(|line| {
                let mut v: serde_json::Value = serde_json::from_str(line).expect("a journal line");
                for key in ["run", "at", "prev"] {
                    v.as_object_mut().expect("an object").remove(key);
                }
                v
            })
            .collect()
    }

    /// Every file under the tin's modules: a kept module, a refusal, a
    /// first-sighting mark.
    fn kept_beside_the_modules(&self) -> Vec<String> {
        let mut out: Vec<String> = walkdir::WalkDir::new(self.home().join("tin").join("modules"))
            .into_iter()
            .flatten()
            .filter(|e| e.file_type().is_file())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        out.sort();
        out
    }

    /// A stand-in for cig `version` on the shelf: it says that it was
    /// started, in a file, and what it was handed.
    fn shelve(&self, version: &str) {
        use std::os::unix::fs::PermissionsExt;
        let shelf = self.home().join("humidor").join(version);
        fs::create_dir_all(&shelf).expect("the shelf");
        let fake = shelf.join("cig");
        fs::write(
            &fake,
            format!(
                "#!/bin/sh\necho \"$*\" >> \"{}\"\necho \"cig {version} was handed: $*\"\n",
                self.path().join("handed.txt").display()
            ),
        )
        .expect("the stand-in");
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).expect("its mode");
    }

    /// What the stand-ins on the shelf were handed, one line a start.
    fn handed(&self) -> Vec<String> {
        fs::read_to_string(self.path().join("handed.txt"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    /// A record that says the text of `file` went through on cig `version`.
    fn prove_on(&self, file: &str, version: &str) {
        let sha = sha256_of(&self.read(file));
        let id = format!("20990101T000000-{}", &sha[..6]);
        let dir = self.home().join("runs").join(&id);
        fs::create_dir_all(dir.join("snapshots")).expect("the run's folder");
        let record = serde_json::json!({
            "id": id, "format": 1, "version": version, "script": file, "script_sha256": sha,
            "args": [], "cwd": "", "mode": "run", "started": "2099-01-01T00:00:00.000Z",
            "finished": "2099-01-01T00:00:01.000Z", "status": "ok", "burns": 1, "irreversible": 0,
        });
        fs::write(dir.join("run.json"), record.to_string()).expect("the record");
        fs::write(dir.join("journal.jsonl"), "{\"format\":1}\n").expect("the journal");
    }
}

fn sha256_of(text: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(text.as_bytes()))
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).to_string()
}

/// What a run says on standard error, without the id it ends with.
fn without_run_id(stderr: &[u8]) -> String {
    text(stderr)
        .lines()
        .map(|line| match line.split_once(", run ") {
            Some((said, _)) => said.to_string(),
            None => line.to_string(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

// ----- a run -----------------------------------------------------------------

/// The done-when of #362: by a pipe on `/dev/stdin`, by a descriptor and by
/// a named pipe the script runs, on both engines, with the output, the
/// exit status, the plan and the journal its file has.
#[test]
fn a_script_from_a_stream_runs_as_its_file_does() {
    let sb = Sandbox::new();
    sb.write("s.cig", SCRIPT);
    for engine in ["tree", "vm"] {
        // One real run and one dry run of the script given `by`: what it
        // printed, how it ended, what it burned, the plan, the journal.
        let ran = |by: By| {
            let _ = fs::remove_file(sb.path().join("out.txt"));
            let run = sb.cig_by(by, &["run", "--engine", engine], "s.cig", &[]);
            let what = format!("{by:?} on {engine}: {}", text(&run.stderr));
            let made = fs::read_to_string(sb.path().join("out.txt")).ok();
            let record = sb.runs().remove(0);
            assert_eq!(record["script"], by.name("s.cig"), "{what}");
            assert_eq!(record["script_sha256"], sha256_of(SCRIPT), "{what}");
            assert_eq!(record["engine"]["engine"], engine, "{what}");
            let journal = sb.newest_journal();
            let _ = fs::remove_file(sb.path().join("out.txt"));
            let dry = sb.cig_by(
                by,
                &["--json", "run", "--dry-run", "--engine", engine],
                "s.cig",
                &[],
            );
            assert!(
                !sb.path().join("out.txt").exists(),
                "{what}: a dry run burned"
            );
            let plain = sb.cig_by(by, &["run", "--dry-run", "--engine", engine], "s.cig", &[]);
            (
                (
                    text(&run.stdout),
                    run.status.code(),
                    without_run_id(&run.stderr),
                ),
                made,
                journal,
                (text(&dry.stdout), dry.status.code()),
                (
                    text(&plain.stdout),
                    text(&plain.stderr),
                    plain.status.code(),
                ),
            )
        };
        let file = ran(By::File);
        // The file's own run is what the script says it is.
        assert_eq!(file.0 .0, "hello from the script\n", "{engine}");
        assert_eq!(file.0 .1, Some(7), "{engine}");
        assert_eq!(file.1.as_deref(), Some("made"), "{engine}");
        assert_eq!(
            file.2.len(),
            2,
            "{engine}: a head and one burn: {:?}",
            file.2
        );
        assert_eq!(file.2[1]["op"]["kind"], "write", "{engine}");
        assert!(
            file.3 .0.contains("\"summary\":\"write out.txt\""),
            "{}",
            file.3 .0
        );
        assert!(file.4 .1.contains("dry-run plan: 1 op"), "{}", file.4 .1);
        for by in streams() {
            assert_eq!(ran(by), file, "{by:?} on {engine}");
        }
    }
}

/// A script's arguments reach it, and its record names the stream it was
/// given by, with the text's own hash.
#[test]
fn a_stream_takes_arguments_and_its_record_says_what_was_given() {
    let sb = Sandbox::new();
    sb.write("args.cig", "exhale args.join(\",\")\n");
    for by in streams() {
        let out = sb.cig_by(by, &["run"], "args.cig", &["--", "one", "two"]);
        assert_eq!(out.status.code(), Some(0), "{by:?}: {}", text(&out.stderr));
        assert_eq!(text(&out.stdout), "one,two\n", "{by:?}");
        let record = sb.runs().remove(0);
        assert_eq!(record["script"], by.name("args.cig"), "{by:?}");
        assert_eq!(
            record["script_sha256"],
            sha256_of(&sb.read("args.cig")),
            "{by:?}"
        );
        let shown = sb.cig(&["runs"]);
        assert!(
            text(&shown.stdout).contains(&by.name("args.cig")),
            "{by:?}: {}",
            text(&shown.stdout)
        );
    }
}

// ----- check, chains, light ----------------------------------------------------

/// `cig check` checks the text a stream gave: an error in it is found, and
/// a script without one is counted by its statements.
#[test]
fn check_by_a_stream_checks_the_script() {
    let sb = Sandbox::new();
    sb.write("bad.cig", "exhale \"x\"\nexhale y_undefined\n");
    sb.write("good.cig", "stick a = 1\nexhale a\n");
    let file = sb.cig_by(By::File, &["check"], "bad.cig", &[]);
    assert_eq!(file.status.code(), Some(2), "{}", text(&file.stderr));
    for by in streams() {
        let bad = sb.cig_by(by, &["check"], "bad.cig", &[]);
        let said = text(&bad.stderr);
        assert_eq!(bad.status.code(), Some(2), "{by:?}: {said}");
        assert!(
            said.contains("error[E301 check]: unknown name `y_undefined`"),
            "{by:?}: {said}"
        );
        assert_eq!(
            said,
            text(&file.stderr).replace("bad.cig", &by.name("bad.cig")),
            "{by:?}"
        );
        let good = sb.cig_by(by, &["check"], "good.cig", &[]);
        assert_eq!(good.status.code(), Some(0), "{by:?}");
        assert_eq!(
            text(&good.stderr),
            format!("ok: {} (2 statements, 0 warnings)\n", by.name("good.cig")),
            "{by:?}"
        );
        // The JSON form names the stream, and the script's own needs.
        let json = sb.cig_by(by, &["--json", "check"], "good.cig", &[]);
        let v: serde_json::Value = serde_json::from_slice(&json.stdout).expect("check --json");
        assert_eq!(v["file"], by.name("good.cig"), "{by:?}");
        assert_eq!(v["ok"], true, "{by:?}");
    }
}

/// `cig chains` lists the chains of the text a stream gave, and `cig light`
/// lights one of them.
#[test]
fn chains_and_light_by_a_stream_work_on_the_script() {
    let sb = Sandbox::new();
    sb.write(
        "tasks.cig",
        "stick a = pack() { exhale \"step a\" }\nchain build { a }\n",
    );
    let listed = sb.cig_by(By::File, &["chains"], "tasks.cig", &[]);
    assert!(
        text(&listed.stdout).starts_with("build  (line 2)\n"),
        "{}",
        text(&listed.stdout)
    );
    let lit = sb.cig_by(By::File, &["light"], "tasks.cig", &["build"]);
    assert_eq!(text(&lit.stdout), "step a\n", "{}", text(&lit.stderr));
    for by in streams() {
        let name = by.name("tasks.cig");
        let chains = sb.cig_by(by, &["chains"], "tasks.cig", &[]);
        assert_eq!(chains.status.code(), Some(0), "{by:?}");
        assert_eq!(
            text(&chains.stdout),
            text(&listed.stdout).replace("tasks.cig", &name),
            "{by:?}: {}",
            text(&chains.stderr)
        );
        let light = sb.cig_by(by, &["light"], "tasks.cig", &["build"]);
        assert_eq!(
            light.status.code(),
            Some(0),
            "{by:?}: {}",
            text(&light.stderr)
        );
        assert_eq!(text(&light.stdout), "step a\n", "{by:?}");
        assert_eq!(
            without_times(&text(&light.stderr)),
            without_times(&text(&lit.stderr)),
            "{by:?}"
        );
    }
}

/// What a chain says of its steps, without how long each took: no two runs
/// need agree on that.
fn without_times(said: &str) -> String {
    said.lines()
        .map(|line| match line.rsplit_once(" (") {
            Some((step, time)) if time.ends_with(" ms)") => format!("{step} (timed)\n"),
            _ => format!("{line}\n"),
        })
        .collect()
}

// ----- one open ----------------------------------------------------------------

fn have_strace() -> bool {
    Command::new("strace")
        .arg("-V")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// A script's file is opened once by each command that takes one: the text
/// its pin is read from is the text the command works on, so a file that
/// is replaced while `cig` starts cannot run under the pin of another.
#[test]
fn a_script_file_is_opened_once() {
    if !(cfg!(target_os = "linux") && have_strace()) {
        assert!(
            std::env::var_os("CIG_REQUIRE_STREAM_TRACE").is_none(),
            "strace is not installed"
        );
        eprintln!("skipped: strace is not installed");
        return;
    }
    let sb = Sandbox::new();
    sb.write("counted.cig", "# cig >=1.0.0\nexhale \"counted\"\n");
    let commands: [&[&str]; 9] = [
        &["run"],
        &["run", "--engine", "vm"],
        &["run", "--dry-run"],
        &["check"],
        &["chains"],
        &["light"],
        &["__feedback"],
        &["__feedback", "--kept"],
        &["__lower"],
    ];
    for before in commands {
        let trace = sb.path().join("strace.txt");
        let mut command = sb.command(Path::new("strace"));
        command
            .args(["-f", "-e", "trace=open,openat", "-o"])
            .arg(&trace)
            .arg(env!("CARGO_BIN_EXE_cig"))
            .args(before)
            .arg("counted.cig");
        if before == ["light"] {
            command.arg("none");
        }
        let mut child = command
            .env("CIG_ALLOW_DEBUG", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("start strace");
        if child.wait_timeout(LIMIT).expect("wait").is_none() {
            child.kill().ok();
            child.wait().ok();
            panic!("cig {before:?} did not end under strace");
        }
        let traced = fs::read_to_string(&trace).expect("strace output");
        let opens = traced
            .lines()
            .filter(|line| line.contains("\"counted.cig\"") && !line.contains("ENOENT"))
            .count();
        assert_eq!(opens, 1, "cig {before:?} counted.cig:\n{traced}");
    }
}

// ----- where another process would have to read it again -------------------------

/// A pin that names another cig hands the invocation to that cig, which
/// opens the script itself. A stream is not handed over: the command is
/// refused with what to do, and nothing runs, here or there.
#[test]
fn a_pinned_stream_is_refused_and_nothing_runs() {
    let sb = Sandbox::new();
    sb.write(
        "pinned.cig",
        "# cig 1.0.0\nburn { fs.write_text(\"out.txt\", \"made\") }\nstick a = pack() { exhale \"a\" }\nchain build { a }\n",
    );
    sb.shelve("1.0.0");
    // Its file is handed to the cig it asks for, as it always was.
    let file = sb.cig_by(By::File, &["run"], "pinned.cig", &[]);
    assert_eq!(file.status.code(), Some(0), "{}", text(&file.stderr));
    assert_eq!(sb.handed(), ["run pinned.cig"]);
    let commands: [(&[&str], &[&str]); 5] = [
        (&["run"], &[]),
        (&["run", "--dry-run"], &[]),
        (&["check"], &[]),
        (&["chains"], &[]),
        (&["light"], &["build"]),
    ];
    for by in streams() {
        let name = by.name("pinned.cig");
        let base = Path::new(&name)
            .file_name()
            .expect("a name")
            .to_string_lossy()
            .to_string();
        for (before, after) in commands {
            let out = sb.cig_by(by, before, "pinned.cig", after);
            let said = text(&out.stderr);
            assert_eq!(out.status.code(), Some(3), "{by:?} {before:?}: {said}");
            assert_eq!(
                said,
                format!(
                    "Don't see any cigarettes.\nerror[E810 usage]: pinned in {base} (line 1) asks for cig 1.0.0 and this is {}, but {name} is a stream and the cig it asks for could not read it again\n  = hint: save the script to a file and give cig that file\n  = explain: cig explain E810\n",
                    env!("CARGO_PKG_VERSION")
                ),
                "{by:?} {before:?}"
            );
            assert_eq!(text(&out.stdout), "", "{by:?} {before:?}");
        }
    }
    // No other cig was started, nothing was burned and no run was recorded.
    assert_eq!(sb.handed(), ["run pinned.cig"]);
    assert!(!sb.path().join("out.txt").exists());
    assert_eq!(sb.runs().len(), 0);
    // A pin this cig satisfies is no hand-over: the stream runs here.
    sb.write(
        "here.cig",
        &format!("# cig {}\nexhale \"ran here\"\n", env!("CARGO_PKG_VERSION")),
    );
    for by in streams() {
        let out = sb.cig_by(by, &["run"], "here.cig", &[]);
        assert_eq!(out.status.code(), Some(0), "{by:?}: {}", text(&out.stderr));
        assert_eq!(text(&out.stdout), "ran here\n", "{by:?}");
    }
    // In JSON the refusal is a diagnostic like any other.
    let json = sb.cig_by(By::Stdin, &["--json", "run"], "pinned.cig", &[]);
    let v: serde_json::Value = serde_json::from_slice(&json.stdout).expect("a diagnostic");
    assert_eq!(v["code"], "E810", "{v}");
    assert_eq!(v["subject"], "/dev/stdin", "{v}");
}

/// The trial hands the script to the cig it last went through on, for the
/// comparison of plans and for the run when they differ. A stream is
/// refused before either, `--no-trial` runs it here, and without that cig
/// on the shelf there is no trial to refuse.
#[test]
fn a_stream_is_not_trialed_against_its_last_good_version() {
    let sb = Sandbox::new();
    sb.write(
        "t.cig",
        "burn { fs.write_text(\"out.txt\", \"made\") }\nexhale \"done here\"\n",
    );
    sb.prove_on("t.cig", "1.0.0");
    // Not on the shelf: the trial is skipped and the stream runs here, as
    // its file does.
    for by in [By::File, By::Stdin] {
        let out = sb.cig_by(by, &["run"], "t.cig", &[]);
        let said = text(&out.stderr);
        assert_eq!(out.status.code(), Some(0), "{by:?}: {said}");
        assert_eq!(text(&out.stdout), "done here\n", "{by:?}");
        assert!(said.contains("trial skipped: "), "{by:?}: {said}");
        fs::remove_file(sb.path().join("out.txt")).expect("it burned");
    }
    sb.shelve("1.0.0");
    let ran_before = sb.runs().len();
    for by in streams() {
        let name = by.name("t.cig");
        for flags in [&["run"][..], &["run", "--trial"]] {
            let out = sb.cig_by(by, flags, "t.cig", &[]);
            let said = text(&out.stderr);
            assert_eq!(out.status.code(), Some(3), "{by:?} {flags:?}: {said}");
            assert!(
                said.contains(&format!(
                    "error[E810 usage]: this script last went through on cig 1.0.0 (run 20990101T000000-{}), and the trial has that cig read it for the comparison, but {name} is a stream and that cig could not read it again\n  = hint: save the script to a file and run that, or give --no-trial to run it on this cig alone\n",
                    &sha256_of(&sb.read("t.cig"))[..6]
                )),
                "{by:?} {flags:?}: {said}"
            );
            assert_eq!(text(&out.stdout), "", "{by:?} {flags:?}");
        }
    }
    assert_eq!(sb.handed(), Vec::<String>::new(), "another cig was started");
    assert!(!sb.path().join("out.txt").exists(), "something ran");
    assert_eq!(sb.runs().len(), ran_before, "a run was recorded");
    for by in streams() {
        let out = sb.cig_by(by, &["run", "--no-trial"], "t.cig", &[]);
        assert_eq!(out.status.code(), Some(0), "{by:?}: {}", text(&out.stderr));
        assert_eq!(text(&out.stdout), "done here\n", "{by:?}");
        assert_eq!(sb.read("out.txt"), "made", "{by:?}");
        fs::remove_file(sb.path().join("out.txt")).expect("it burned");
    }
    // A dry run is never trialed, for a stream as for a file.
    let dry = sb.cig_by(By::Stdin, &["run", "--dry-run"], "t.cig", &[]);
    assert_eq!(dry.status.code(), Some(0), "{}", text(&dry.stderr));
    assert_eq!(sb.handed(), Vec::<String>::new());
}

/// `cig pin` writes into the script's file and `cig cherry warm` keeps
/// native code for later runs of it: a stream is refused by both, and
/// nothing is written or kept.
#[test]
fn pin_and_cherry_warm_refuse_a_stream() {
    let sb = Sandbox::new();
    sb.write("s.cig", "exhale 1\n");
    for by in streams() {
        let name = by.name("s.cig");
        let pin = sb.cig_by(by, &["pin"], "s.cig", &[]);
        assert_eq!(pin.status.code(), Some(3), "{by:?}: {}", text(&pin.stderr));
        assert_eq!(
            text(&pin.stderr),
            format!(
                "Don't see any cigarettes.\nerror[E810 usage]: cig pin writes the pin into the script's file, but {name} is a stream and has no file to write it into\n  = hint: save the script to a file and pin that\n  = explain: cig explain E810\n"
            ),
            "{by:?}"
        );
        let warm = sb.cig_by(by, &["cherry", "warm"], "s.cig", &[]);
        if !LOADS_NATIVE_CODE {
            // Said first, before the script is looked at.
            assert_eq!(warm.status.code(), Some(0), "{by:?}");
            let said = text(&warm.stdout);
            assert!(
                said.starts_with(&format!(
                    "nothing to warm in {name}: cherry is not on this system"
                )),
                "{by:?}: {said}"
            );
            continue;
        }
        assert_eq!(
            warm.status.code(),
            Some(3),
            "{by:?}: {}",
            text(&warm.stderr)
        );
        assert_eq!(
            text(&warm.stderr),
            format!(
                "Don't see any cigarettes.\nerror[E810 usage]: cig cherry warm keeps native code for the later runs of a script, but {name} is a stream and no later run could read it again\n  = hint: save the script to a file and warm that\n  = explain: cig explain E810\n"
            ),
            "{by:?}"
        );
        assert_eq!(text(&warm.stdout), "", "{by:?}");
    }
    assert_eq!(sb.read("s.cig"), "exhale 1\n", "the script was written to");
    assert_eq!(sb.kept_beside_the_modules(), Vec::<String>::new());
    // Its file is pinned as it always was.
    let pin = sb.cig_by(By::File, &["pin", "--to", "1.2"], "s.cig", &[]);
    assert_eq!(pin.status.code(), Some(0), "{}", text(&pin.stderr));
    assert_eq!(sb.read("s.cig"), "# cig 1.2\nexhale 1\n");
}

// ----- what is kept ---------------------------------------------------------------

/// Under `--engine auto` a short script's first run keeps its module; a
/// long one's leaves a first-sighting mark, and its second has a child keep
/// the module. A stream leaves neither and starts no child, however often it
/// runs: no later run could be told to read it. A short one is lowered by
/// each run for itself. `cig __lower` of a stream keeps nothing either.
#[test]
fn a_stream_leaves_no_mark_and_starts_no_lowering() {
    let short = "exhale \"again\"\n".to_string();
    // Longer than what a first run lowers for itself.
    let long = format!("{short}# {}\n", "x".repeat(4096));
    for (by, script) in streams().flat_map(|by| [(by, &short), (by, &long)]) {
        let engine = if script.len() <= 4096 { "vm" } else { "tree" };
        let sb = Sandbox::new();
        sb.write("s.cig", script);
        for run in 1..=3 {
            let out = sb.cig_env(by, &["run"], "s.cig", &[], &[("CIG_AUTO_LOWER", "wait")]);
            assert_eq!(out.status.code(), Some(0), "{by:?}: {}", text(&out.stderr));
            assert_eq!(text(&out.stdout), "again\n", "{by:?}");
            assert_eq!(
                sb.kept_beside_the_modules(),
                Vec::<String>::new(),
                "{by:?}, run {run}"
            );
            assert_eq!(
                sb.runs()[0]["engine"]["engine"],
                engine,
                "{by:?}, run {run}"
            );
        }
        let lower = sb.cig_by(by, &["__lower"], "s.cig", &[]);
        assert_eq!(lower.status.code(), Some(0), "{by:?}");
        assert_eq!(sb.kept_beside_the_modules(), Vec::<String>::new(), "{by:?}");
    }
    // The file, for what the stream is held against: a mark, then a module.
    let sb = Sandbox::new();
    sb.write("s.cig", &long);
    let wait = [("CIG_AUTO_LOWER", "wait")];
    sb.cig_env(By::File, &["run"], "s.cig", &[], &wait);
    let marks = sb.kept_beside_the_modules();
    assert_eq!(marks.len(), 1, "{marks:?}");
    assert!(marks[0].ends_with(".seen"), "{marks:?}");
    sb.cig_env(By::File, &["run"], "s.cig", &[], &wait);
    let kept = sb.kept_beside_the_modules();
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert!(!kept[0].ends_with(".seen"), "{kept:?}");
    // The module is found by the script's text: the same text by a stream
    // runs on it.
    for by in streams() {
        let out = sb.cig_env(by, &["run"], "s.cig", &[], &wait);
        assert_eq!(text(&out.stdout), "again\n", "{by:?}");
        let record = sb.runs().remove(0);
        assert_eq!(record["engine"]["engine"], "vm", "{by:?}: {record}");
        assert_eq!(record["engine"]["module"], "cached", "{by:?}: {record}");
    }
}

/// `cig __feedback` runs a stream as it runs a file, and `cig __feedback
/// --kept` reads the kept profile of the module its text has.
#[test]
fn feedback_takes_a_stream() {
    let sb = Sandbox::new();
    sb.write("s.cig", "exhale \"recorded\"\n");
    let file = sb.cig_by(By::File, &["__feedback"], "s.cig", &[]);
    assert_eq!(file.status.code(), Some(0), "{}", text(&file.stderr));
    assert!(
        text(&file.stdout).starts_with("recorded\nfeedback: "),
        "{}",
        text(&file.stdout)
    );
    for by in streams() {
        let out = sb.cig_by(by, &["__feedback"], "s.cig", &[]);
        assert_eq!(out.status.code(), Some(0), "{by:?}: {}", text(&out.stderr));
        assert_eq!(text(&out.stdout), text(&file.stdout), "{by:?}");
        let kept = sb.cig_by(by, &["__feedback", "--kept"], "s.cig", &[]);
        assert_eq!(
            kept.status.code(),
            Some(0),
            "{by:?}: {}",
            text(&kept.stderr)
        );
        assert_eq!(text(&kept.stdout), "kept: none\n", "{by:?}");
    }
}

/// A pass that vouches for the script's code records the script's file. A
/// stream has none: the work runs, no pass is issued, and the reason is
/// said. Nothing opens the stream a second time to look.
#[test]
fn a_pass_in_a_stream_has_no_script_file_to_record() {
    let sb = Sandbox::new();
    sb.write(
        "memo.cig",
        "stick p = pass.memo(\"check\", \"s\", pack(s) => \"v\")\nexhale p.hit, p.result, p?.why\n",
    );
    let file = sb.cig_by(By::File, &["run"], "memo.cig", &[]);
    assert_eq!(
        text(&file.stdout),
        "false v null\n",
        "{}",
        text(&file.stderr)
    );
    let again = sb.cig_by(By::File, &["run"], "memo.cig", &[]);
    assert_eq!(
        text(&again.stdout),
        "true v null\n",
        "{}",
        text(&again.stderr)
    );
    for by in streams() {
        for _ in 0..2 {
            let out = sb.cig_by(by, &["run"], "memo.cig", &[]);
            assert_eq!(out.status.code(), Some(0), "{by:?}: {}", text(&out.stderr));
            assert_eq!(
                text(&out.stdout),
                "false v the script has no file a pass could record (code: false vouches without it)\n",
                "{by:?}"
            );
        }
    }
}

// ----- a script that reads standard input ---------------------------------------

/// `stdin()` in a script that was itself standard input has nothing to
/// read: it says so, in place of an empty answer or the script's own text.
/// A script given by its file, or by another stream, reads standard input
/// as it always did.
#[test]
fn stdin_in_a_script_that_came_from_standard_input_is_an_error() {
    let sb = Sandbox::new();
    let script = "stick t = stdin()\nexhale \"read ${len(t)}\"\n";
    sb.write("in.cig", script);
    let refused = "error[E500 runtime]: stdin: the script itself came from standard input, so there is no input left to read\n  --> /dev/stdin:1:11\n";
    let hint = "  = hint: save the script to a file and run that; standard input is then the script's to read\n";
    // By a pipe that is standard input.
    for engine in ["tree", "vm"] {
        let out = sb.cig_by(By::Stdin, &["run", "--engine", engine], "in.cig", &[]);
        let said = text(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{engine}: {said}");
        assert!(
            said.contains(refused) && said.contains(hint),
            "{engine}: {said}"
        );
        assert_eq!(text(&out.stdout), "", "{engine}");
    }
    // By its file, redirected to standard input and named as that.
    let redirected = |name: &str, input: &str| {
        let mut child = sb
            .command(Path::new(env!("CARGO_BIN_EXE_cig")))
            .args(["run", name])
            .stdin(fs::File::open(sb.path().join(input)).expect("the input"))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start cig");
        if child.wait_timeout(LIMIT).expect("wait").is_none() {
            child.kill().ok();
            child.wait().ok();
            panic!("cig run {name} < {input} did not end");
        }
        child.wait_with_output().expect("what cig printed")
    };
    for name in ["/dev/stdin", "/dev/fd/0"] {
        let out = redirected(name, "in.cig");
        let said = text(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{name}: {said}");
        assert!(
            said.contains(&refused.replace("/dev/stdin", name)) && said.contains(hint),
            "{name}: {said}"
        );
    }
    // The script by its file: standard input is its own to read, whatever
    // is there, its own file included.
    sb.write("data.txt", "four");
    let out = redirected("in.cig", "data.txt");
    assert_eq!(text(&out.stdout), "read 4\n", "{}", text(&out.stderr));
    let out = redirected("in.cig", "in.cig");
    assert_eq!(
        text(&out.stdout),
        format!("read {}\n", script.len()),
        "{}",
        text(&out.stderr)
    );
    // By another stream than standard input: standard input is still its
    // own (the null device here), and reads as empty.
    for by in streams().filter(|by| *by != By::Stdin) {
        let out = sb.cig_by(by, &["run"], "in.cig", &[]);
        assert_eq!(out.status.code(), Some(0), "{by:?}: {}", text(&out.stderr));
        assert_eq!(text(&out.stdout), "read 0\n", "{by:?}");
    }
    // A script that does not ask is not told anything.
    sb.write("quiet.cig", "exhale \"quiet\"\n");
    let out = sb.cig_by(By::Stdin, &["run"], "quiet.cig", &[]);
    assert_eq!(text(&out.stdout), "quiet\n", "{}", text(&out.stderr));
    assert_eq!(text(&out.stderr), "");
}

/// Standard input under a name that is none of its usual ones
/// (`/proc/<pid>/fd/0`): a stream is known for standard input by what it
/// is, not only by what it is called.
#[cfg(target_os = "linux")]
#[test]
fn standard_input_is_known_under_another_name() {
    let sb = Sandbox::new();
    // The shell becomes `cig`, so `$$` names the process `cig` is.
    let mut child = sb
        .command(Path::new("sh"))
        .args(["-c", "exec \"$0\" run /proc/$$/fd/0"])
        .arg(env!("CARGO_BIN_EXE_cig"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start cig");
    child
        .stdin
        .take()
        .expect("its standard input")
        .write_all(b"exhale \"ran\"\nstick t = stdin()\n")
        .expect("written");
    assert!(child.wait_timeout(LIMIT).expect("wait").is_some());
    let out = child.wait_with_output().expect("what cig printed");
    let said = text(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{said}");
    assert_eq!(text(&out.stdout), "ran\n", "{said}");
    assert!(
        said.contains(
            "stdin: the script itself came from standard input, so there is no input left to read"
        ),
        "{said}"
    );
}

// ----- what is no script, by a stream ---------------------------------------------

/// What a stream gives that is no script is refused in the words a file's
/// is: text that is not UTF-8, and an empty stream is the empty script.
#[test]
fn a_stream_that_is_no_script_is_refused_as_a_file_is() {
    let sb = Sandbox::new();
    fs::write(sb.path().join("latin1.cig"), b"exhale \"caf\xe9\"\n").expect("a file");
    let mut child = sb
        .command(Path::new(env!("CARGO_BIN_EXE_cig")))
        .args(["run", "/dev/stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start cig");
    child
        .stdin
        .take()
        .expect("its standard input")
        .write_all(b"exhale \"caf\xe9\"\n")
        .expect("written");
    assert!(child.wait_timeout(LIMIT).expect("wait").is_some());
    let piped = child.wait_with_output().expect("what cig printed");
    let file = sb.cig(&["run", "latin1.cig"]);
    assert_eq!(piped.status.code(), Some(3));
    assert_eq!(file.status.code(), Some(3));
    assert_eq!(
        text(&piped.stderr),
        text(&file.stderr).replace("latin1.cig", "/dev/stdin")
    );
    assert!(
        text(&piped.stderr).contains(
            "error[E801 usage]: cannot read /dev/stdin: stream did not contain valid UTF-8"
        ),
        "{}",
        text(&piped.stderr)
    );
    // A stream nothing was written to is the empty script, as an empty
    // file is: checked as one, with no statement.
    sb.write("empty.cig", "");
    let out = sb.cig_by(By::Stdin, &["check"], "empty.cig", &[]);
    assert_eq!(
        text(&out.stderr),
        "ok: /dev/stdin (0 statements, 0 warnings)\n"
    );
}
