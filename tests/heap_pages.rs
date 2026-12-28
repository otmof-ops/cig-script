// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! The musl build's heap starts in small pages (cig-compile#30; carton 0.2.0
//! rows 9 and 10).
//!
//! mimalloc 3, left alone, reserves a 1 GiB arena and asks the kernel to back
//! all of it with 2 MiB pages; a short program's few hundred KB were spread
//! over four of them, which took a compiled hello from 5.2 MB to 13.9 MB at
//! its peak and added about 0.7 ms to its start. `crates/cig-heap` maps the first
//! arena itself before `main`, its first 4 MiB in 4 KiB pages and the rest in 2 MiB
//! pages, and turns transparent huge pages off only while mimalloc maps its
//! page map, never for what the program starts.
//!
//! Like `mmap_gate`, these run on a musl build (the Alpine CI job, or any
//! musl host), or on the binary `CIG_MMAP_BIN` names. `CIG_REQUIRE_MMAP_GATE=1`
//! turns a skip into a failure. The memory budget is held on an optimized
//! binary only: the Alpine job builds one first and names it.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;
use wait_timeout::ChildExt;

/// A hello's peak resident set, dry run, on a musl build: 5.2 MB on cig
/// 1.20.0 (musl's own allocator), 13.9 MB on 1.21.0 as released, 6.3 MB
/// with the heap in small pages (Linux 6.17, THP `madvise`). The budget
/// leaves room for a kernel or a machine that touches a little more.
#[cfg(target_os = "linux")]
const HELLO_PEAK_BUDGET: u64 = 9 << 20;

/// The head of the arena in 4 KiB pages, as `crates/cig-heap` sets it.
const SMALL_HEAD: u64 = 4 << 20;

const HELLO: (&str, &str) = ("hello.cig", "exhale \"hello\"\n");

fn binary() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("CIG_MMAP_BIN") {
        return Some(PathBuf::from(p));
    }
    if cfg!(all(target_env = "musl", target_pointer_width = "64")) {
        return Some(PathBuf::from(env!("CARGO_BIN_EXE_cig")));
    }
    None
}

fn have_strace() -> bool {
    Command::new("strace")
        .arg("-V")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// `cig run --dry-run <name>` of `source` in a scratch home, as `program`
/// then `args` (strace and its flags, or nothing).
fn dry_run(dir: &Path, program: &Path, args: &[&std::ffi::OsStr], script: (&str, &str)) -> Command {
    run(dir, program, args, script, true)
}

/// `cig run [--dry-run] <name>` of `source` in a scratch home.
fn run(
    dir: &Path,
    program: &Path,
    args: &[&std::ffi::OsStr],
    (name, source): (&str, &str),
    dry: bool,
) -> Command {
    let script = dir.join(name);
    std::fs::write(&script, source).expect("write script");
    let mut c = Command::new(program);
    c.args(args).arg("run");
    if dry {
        c.arg("--dry-run");
    }
    c.arg(&script)
        .current_dir(dir)
        .env("HOME", dir)
        .env("CIGSCRIPT_HOME", dir.join("home"))
        .env("XDG_CONFIG_HOME", dir.join("config"))
        .env("XDG_DATA_HOME", dir.join("data"))
        .env("XDG_STATE_HOME", dir.join("state"))
        .env("XDG_CACHE_HOME", dir.join("cache"))
        .env("CIG_SEAL_KEY", "file")
        .env("CIG_AUTO_LOWER", "off")
        .env("CIG_DOCTOR", "0")
        .env("CIG_REPORTS", "never")
        .env("NO_COLOR", "1")
        .env("CIG_INTERNAL_TRACKER_DIR", dir.join("tracker"))
        .env("CIG_UPDATE_MANIFEST", dir.join("no-releases.json"))
        .env_remove("CI")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    c
}

fn finish(child: &mut std::process::Child) {
    match child.wait_timeout(Duration::from_secs(60)).expect("wait") {
        Some(status) => assert!(status.success(), "hello failed"),
        None => {
            child.kill().ok();
            child.wait().ok();
            panic!("hello did not finish in 60 s");
        }
    }
}

#[test]
fn the_heaps_head_is_in_small_pages() {
    let required = std::env::var_os("CIG_REQUIRE_MMAP_GATE").is_some();
    let Some(cig) = binary() else {
        assert!(!required, "no musl binary to check (set CIG_MMAP_BIN)");
        eprintln!("heap pages check skipped: not a musl build and CIG_MMAP_BIN is not set");
        return;
    };
    if !have_strace() {
        assert!(!required, "strace is not installed");
        eprintln!("heap pages check skipped: strace is not installed");
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let trace = dir.path().join("strace.txt");
    let args = [
        "-f".as_ref(),
        "-e".as_ref(),
        "trace=mmap,madvise,prctl".as_ref(),
        "-o".as_ref(),
        trace.as_os_str(),
        cig.as_os_str(),
    ];
    let mut child = dry_run(dir.path(), Path::new("strace"), &args, HELLO)
        .spawn()
        .expect("start strace");
    finish(&mut child);
    let text = std::fs::read_to_string(&trace).expect("strace output");
    let at = |needle: &str| text.lines().position(|l| l.contains(needle));
    let head = at(&format!(", {SMALL_HEAD}, MADV_NOHUGEPAGE)"));
    let tail = at(", MADV_HUGEPAGE)");
    assert!(
        head.is_some(),
        "the arena's first 4 MiB were not marked MADV_NOHUGEPAGE:\n{text}"
    );
    assert!(
        tail.is_none_or(|t| Some(t) > head),
        "a huge-page range was asked for before the head was marked:\n{text}"
    );
    assert!(
        !text.lines().any(|l| l.contains(", 1073741824, ")),
        "mimalloc reserved its own 1 GiB arena at start:\n{text}"
    );
    let off = at("PR_SET_THP_DISABLE, 1");
    let on = at("PR_SET_THP_DISABLE, 0");
    assert!(
        off.is_some() && on > off,
        "transparent huge pages were turned off and not back on before main:\n{text}"
    );
}

/// The pages of a program's file that a start writes to: its writable
/// segment's, from the ELF headers of a 64-bit little-endian file.
fn written_pages(cig: &Path) -> u64 {
    let bytes = std::fs::read(cig).expect("read cig");
    let number = |at: usize, len: usize| {
        let field = bytes.get(at..at + len).expect("inside the file");
        field
            .iter()
            .rev()
            .fold(0u64, |n, b| (n << 8) | u64::from(*b))
    };
    let (table, size, count) = (number(32, 8), number(54, 2), number(56, 2));
    let writable = (0..count)
        .map(|i| (table + i * size) as usize)
        .find(|h| number(*h, 4) == 1 && number(h + 4, 4) & 2 != 0)
        .expect("a writable segment");
    let (start, len) = (number(writable + 16, 8), number(writable + 32, 8));
    (start + len).div_ceil(4096) - start / 4096
}

/// What a start is about to write to it asks for beforehand, with one call
/// for the program's own data, before anything else runs, and one for what
/// mimalloc keeps of the arena: a page fault for each page otherwise, 113 of
/// a hello's 301. A kernel before 5.14 does not know the request, and cig
/// starts as it did.
#[test]
fn a_start_asks_for_its_pages_at_once() {
    let required = std::env::var_os("CIG_REQUIRE_MMAP_GATE").is_some();
    let Some(cig) = binary() else {
        assert!(!required, "no musl binary to check (set CIG_MMAP_BIN)");
        eprintln!("start pages check skipped: not a musl build and CIG_MMAP_BIN is not set");
        return;
    };
    if !have_strace() {
        assert!(!required, "strace is not installed");
        eprintln!("start pages check skipped: strace is not installed");
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let trace = dir.path().join("strace.txt");
    let args = ["-o".as_ref(), trace.as_os_str(), cig.as_os_str()];
    let mut child = dry_run(dir.path(), Path::new("strace"), &args, HELLO)
        .spawn()
        .expect("start strace");
    finish(&mut child);
    let text = std::fs::read_to_string(&trace).expect("strace output");
    // `madvise(0x7f..., 284320, MADV_POPULATE_WRITE) = 0`
    let asked = |line: &str| {
        let (_, rest) = line.split_once("madvise(")?;
        let (range, _) = rest.split_once(", MADV_POPULATE_WRITE)")?;
        range.split_once(", ")?.1.parse::<u64>().ok()
    };
    let mut calls = text.lines().filter(|l| !l.contains("execve("));
    // The other machines' static programs are linked for one address, and
    // their start writes to no page it does not use.
    if cfg!(target_arch = "x86_64") {
        let first = calls.next().and_then(asked);
        let data = first.unwrap_or_else(|| panic!("a start does something else first:\n{text}"));
        let pages = written_pages(&cig);
        assert!(
            (pages - 1..=pages).contains(&data.div_ceil(4096)),
            "{data} bytes asked for of a segment of {pages} pages"
        );
    }
    let books = calls.find_map(asked);
    assert_eq!(books, Some(6 << 12), "the arena's books:\n{text}");
}

/// The switch that keeps mimalloc's page map out of huge pages is put back
/// before `main`: a hop's process has transparent huge pages as it would
/// under any other parent.
#[cfg(target_os = "linux")]
#[test]
fn a_hop_keeps_transparent_huge_pages() {
    let required = std::env::var_os("CIG_REQUIRE_MMAP_GATE").is_some();
    let Some(cig) = binary() else {
        assert!(!required, "no musl binary to check (set CIG_MMAP_BIN)");
        eprintln!("hop THP check skipped: not a musl build and CIG_MMAP_BIN is not set");
        return;
    };
    let dir = tempfile::tempdir().expect("tempdir");
    let script = "burn {\n  exhale proc.text(\"grep\", [\"THP_enabled\", \"/proc/self/status\"], {reads: true})\n}\n";
    let out = run(dir.path(), &cig, &[], ("hop.cig", script), false)
        .stdout(Stdio::piped())
        .output()
        .expect("run cig");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "the hop script failed: {text}");
    assert!(
        text.contains("THP_enabled:\t1"),
        "a hop's process lost transparent huge pages: {text}"
    );
}

/// The peak resident set of the address space `cig` got at its `exec`, in
/// bytes: `VmHWM` of its `/proc/<pid>/status`, read at the stop its exit
/// makes, while that address space is still there.
///
/// `wait4`'s peak is not this. A forked child has its parent's pages
/// resident until it `exec`s, and the kernel keeps the old address
/// space's high-water mark across the `exec`, so that figure is at least
/// what this test process held at the fork; the tests beside this one
/// run in the same process and hold memory of their own while they run.
/// Writing `5` to `/proc/self/clear_refs` before the `exec` removes only
/// an earlier peak, not what the parent still holds. So the child asks to
/// be traced by this process, which sets one option (stop at exit) at the
/// stop its `exec` makes, reads its `status` at its exit stop, and lets it
/// go; signals on the way are passed on. `None` where the system does not
/// let a process be traced by its parent.
#[cfg(target_os = "linux")]
fn peak_of(cig: &Path, script: (&str, &str)) -> Option<u64> {
    use std::os::unix::process::CommandExt;
    let dir = tempfile::tempdir().expect("tempdir");
    let mut c = dry_run(dir.path(), cig, &[], script);
    // SAFETY: runs in the forked child before exec and makes one
    // async-signal-safe system call, with no pointers.
    unsafe {
        c.pre_exec(|| {
            let none: libc::c_long = 0;
            if libc::ptrace(libc::PTRACE_TRACEME, none, none, none) == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let child = match c.spawn() {
        Ok(child) => child,
        Err(e) if e.raw_os_error() == Some(libc::EPERM) => return None,
        Err(e) => panic!("start cig: {e}"),
    };
    Some(peak_at_exit(child.id() as libc::pid_t))
}

/// Run the traced `pid` to its end and return `VmHWM` from its `status`
/// at its exit stop, in bytes; fails the test if it did not exit 0.
#[cfg(target_os = "linux")]
fn peak_at_exit(pid: libc::pid_t) -> u64 {
    let exit_stop = libc::SIGTRAP | (libc::PTRACE_EVENT_EXIT << 8);
    let none: libc::c_long = 0;
    let mut peak = None;
    let mut traced = false;
    loop {
        let mut status = 0;
        // SAFETY: waitpid writes only the status; the child is ours and
        // is reaped here and nowhere else.
        assert_eq!(
            unsafe { libc::waitpid(pid, &mut status, 0) },
            pid,
            "waitpid"
        );
        if !libc::WIFSTOPPED(status) {
            assert!(
                libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0,
                "hello failed"
            );
            return peak.expect("its status was read at its exit stop");
        }
        let mut deliver = none;
        if !traced {
            // The stop its `exec` makes: from here its exit stops it once
            // more, and it does not outlive this process.
            let options = libc::c_long::from(libc::PTRACE_O_TRACEEXIT | libc::PTRACE_O_EXITKILL);
            // SAFETY: a request on our own stopped child, no pointers.
            unsafe { libc::ptrace(libc::PTRACE_SETOPTIONS, pid, none, options) };
            traced = true;
        } else if status >> 8 == exit_stop {
            let text = std::fs::read_to_string(format!("/proc/{pid}/status")).expect("status");
            peak = text.lines().find_map(|l| {
                let kb = l.strip_prefix("VmHWM:")?.trim().strip_suffix("kB")?.trim();
                kb.parse::<u64>().ok().map(|k| k * 1024)
            });
        } else if libc::WSTOPSIG(status) != libc::SIGTRAP {
            deliver = libc::c_long::from(libc::WSTOPSIG(status));
        }
        // SAFETY: as above; the last argument is the signal to pass on.
        unsafe { libc::ptrace(libc::PTRACE_CONT, pid, none, deliver) };
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_hello_peaks_within_its_memory_budget() {
    let required = std::env::var_os("CIG_REQUIRE_MMAP_GATE").is_some();
    let Some(cig) = binary() else {
        assert!(!required, "no musl binary to check (set CIG_MMAP_BIN)");
        eprintln!("hello memory budget skipped: not a musl build and CIG_MMAP_BIN is not set");
        return;
    };
    // The budget is for the optimized binary, the one that ships. An
    // unoptimized build's own code is several times larger, and a hello
    // peaks near 20 MB on it whatever the heap does.
    if std::env::var_os("CIG_MMAP_BIN").is_none() && cfg!(debug_assertions) {
        assert!(
            !required,
            "the memory budget needs an optimized binary: build one and name it in CIG_MMAP_BIN"
        );
        eprintln!("hello memory budget skipped: an unoptimized build (set CIG_MMAP_BIN)");
        return;
    }
    let Some(peak) = peak_of(&cig, HELLO) else {
        assert!(
            !required,
            "this system does not let a process be traced by its parent, which is how the peak of cig's own address space is read"
        );
        eprintln!("hello memory budget skipped: a process cannot be traced by its parent here");
        return;
    };
    assert!(
        peak <= HELLO_PEAK_BUDGET,
        "hello peaked at {:.1} MB, over its budget of {:.1} MB",
        peak as f64 / 1e6,
        HELLO_PEAK_BUDGET as f64 / 1e6
    );
}
