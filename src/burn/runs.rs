// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Run records: one directory per `cig run`, under `$CIGSCRIPT_HOME/runs`.

use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Where CigScript keeps its state. `CIGSCRIPT_HOME` overrides the default
/// of `~/.cigscript`.
pub fn home_dir() -> PathBuf {
    // A unit test that never named a home gets one of its own, so what the
    // kernel keeps in the tin (native snapshots live there now) never lands
    // in the developer's real one.
    #[cfg(test)]
    {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            if std::env::var_os("CIGSCRIPT_HOME").is_none() {
                let dir =
                    std::env::temp_dir().join(format!("cig-unit-home-{}", std::process::id()));
                let _ = fs::create_dir_all(&dir);
                std::env::set_var("CIGSCRIPT_HOME", dir);
            }
        });
    }
    if let Some(p) = std::env::var_os("CIGSCRIPT_HOME") {
        return PathBuf::from(p);
    }
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join(".cigscript")
}

pub fn runs_dir() -> PathBuf {
    home_dir().join("runs")
}

/// The marker a pinned run's folder holds (#149): retention and `--prune`
/// keep the run whatever they say. A file, not a field, so the run's
/// record keeps its format and an older cig reads the folder as before.
pub const PIN_FILE: &str = "pinned";

/// The shape of `run.json` this cig writes. A newer cig reads every older
/// shape; an older cig refuses a newer one by its number instead of
/// guessing (E808).
pub const RECORD_FORMAT: u32 = 1;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RunRecord {
    pub id: String,
    /// The record's format: 0 for records from before 1.2.0, which carried none.
    #[serde(default)]
    pub format: u32,
    pub version: String,
    pub script: String,
    pub script_sha256: String,
    pub args: Vec<String>,
    pub cwd: String,
    pub mode: String,
    pub started: String,
    #[serde(default)]
    pub finished: Option<String>,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub error: Option<String>,
    /// The failing diagnostic in its `--json` form, so `cig doctor <run>`
    /// can diagnose it again later, elsewhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnostic: Option<serde_json::Value>,
    #[serde(default)]
    pub burns: usize,
    /// The run was asked to leave its burns in place on failure
    /// (`--no-rollback`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_rollback: bool,
    #[serde(default)]
    pub irreversible: usize,
    #[serde(default)]
    pub rolled_back: bool,
    /// What the automatic rollback could not restore, one line each; the
    /// status is `rollback_incomplete` when this is not empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rollback_failed: Vec<String>,
    /// How many files the rollback moved into the tin instead of
    /// destroying (`cig unburn <id> --give-back` puts them back).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rollback_took: usize,
    /// The pack the run declared, so `cig unburn` can take its lock.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pack: Vec<PathBuf>,
    /// The head of the journal's hash chain when this record was last
    /// saved: the hash of its last line. `cig runs <id> --verify` compares
    /// it with the journal on disk, so lines added or removed since show.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub journal_head: Option<String>,
    /// Set when the run came here in a parcel: where from, when, and how
    /// its paths map to this machine (the journal reads through the map).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imported: Option<serde_json::Value>,
    /// Set when this run was a cig inside another run's hop: that run's id.
    /// Its changes reached the pack through the hop's layer and are in the
    /// parent's journal; a child is unburned through its parent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// Process id of the run, to tell an interrupted run from a live one.
    #[serde(default)]
    pub pid: Option<u32>,
    /// When that process started, as the platform reports it, so a reused
    /// pid never passes for the run that died: Linux's `/proc` start ticks,
    /// `ps -o lstart` on macOS and the BSDs, the creation time on Windows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid_started: Option<String>,
    /// What the trial found before this run: the versions compared, whether
    /// their plans agreed, and what was done about it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trial: Option<serde_json::Value>,
    /// Set when a compiled program made the run (see `crate::program`): its
    /// name, the script it was compiled from, sha256, the compiler, the cig
    /// it runs on, and the binary. `script` is then the program's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<serde_json::Value>,
    /// Which engine ran the script (#254): `engine` is `vm` or `tree`;
    /// `module` says where the VM's module came from (`cached` from the
    /// tin, or `lowered` by this run); `asked` and `why` are there when the
    /// run asked for the VM and the tree-walker ran the script instead.
    /// `native` is what made the native code the run was given, by the
    /// generator's name in the kept entry; without it the run had none.
    /// Absent in records from before 1.25.0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<serde_json::Value>,
    /// The directory this record was read from, which is where its journal
    /// is even when the directory no longer matches the id.
    #[serde(skip)]
    pub loaded_from: Option<PathBuf>,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

impl RunRecord {
    /// A fresh record with a unique, sortable id: `YYYYMMDDTHHMMSS-<hash>`.
    /// A dry run writes no record, so it does not ask the platform for its
    /// own start time (a process to spawn on some of them).
    pub fn begin(script: &Path, source: &str, args: &[String], mode: &str) -> Self {
        use sha2::{Digest, Sha256};
        let sha = hex::encode(Sha256::digest(source.as_bytes()));
        Self::begin_hashed(script, sha, args, mode)
    }

    /// [`RunRecord::begin`] for a caller that has the script's SHA-256
    /// already (a run on the VM hashes the script to find its module).
    pub fn begin_hashed(script: &Path, sha: String, args: &[String], mode: &str) -> Self {
        use sha2::{Digest, Sha256};
        let now = chrono::Utc::now();
        let mut salt = Sha256::new();
        salt.update(now.timestamp_nanos_opt().unwrap_or(0).to_le_bytes());
        salt.update(std::process::id().to_le_bytes());
        salt.update(script.to_string_lossy().as_bytes());
        let salt = hex::encode(salt.finalize());
        // Joined, as `Config::get` joins its names: every run begins here.
        let day = now.format("%Y%m%dT%H%M%S").to_string();
        Self {
            id: [&day, "-", &salt[..6]].concat(),
            format: RECORD_FORMAT,
            version: crate::VERSION.to_string(),
            script: script.to_string_lossy().to_string(),
            script_sha256: sha,
            args: args.to_vec(),
            cwd: std::env::current_dir()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default(),
            mode: mode.to_string(),
            started: now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            finished: None,
            status: "running".to_string(),
            error: None,
            burns: 0,
            irreversible: 0,
            diagnostic: None,
            rolled_back: false,
            rollback_failed: Vec::new(),
            rollback_took: 0,
            pack: Vec::new(),
            journal_head: None,
            imported: None,
            parent: None,
            pid: Some(std::process::id()),
            pid_started: if mode == "dry-run" {
                None
            } else {
                process_started(std::process::id())
            },
            trial: None,
            program: None,
            engine: None,
            no_rollback: false,
            loaded_from: None,
        }
    }

    /// A record for a run directory whose `run.json` cannot be read. The
    /// journal beside it is what matters; nothing about the run is claimed
    /// beyond its id, and `cig unburn` can still reach it.
    pub fn damaged(id: &str, e: &io::Error) -> Self {
        // The id carries the start time, so the run still sorts in order.
        let started =
            chrono::NaiveDateTime::parse_from_str(id.get(..15).unwrap_or(id), "%Y%m%dT%H%M%S")
                .map(|t| {
                    t.and_utc()
                        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
                })
                .unwrap_or_else(|_| id.to_string());
        Self {
            id: id.to_string(),
            format: 0,
            version: String::new(),
            script: String::new(),
            script_sha256: String::new(),
            args: Vec::new(),
            cwd: String::new(),
            mode: "run".to_string(),
            started,
            finished: None,
            status: "damaged".to_string(),
            error: Some(format!("run.json is damaged: {e}")),
            burns: 0,
            irreversible: 0,
            diagnostic: None,
            rolled_back: false,
            rollback_failed: Vec::new(),
            rollback_took: 0,
            pack: Vec::new(),
            journal_head: None,
            imported: None,
            parent: None,
            pid: None,
            pid_started: None,
            trial: None,
            program: None,
            engine: None,
            no_rollback: false,
            loaded_from: None,
        }
    }

    /// Count burns from the journal, which is authoritative even when the
    /// run never got to write its totals, and recognise a run whose process
    /// died mid-burn.
    pub fn refresh_from_journal(&mut self) {
        self.count_burns_from_journal();
        if self.status == "running"
            && !self
                .pid
                .map(|pid| pid_alive(pid, self.pid_started.as_deref()))
                .unwrap_or(false)
        {
            self.status = "interrupted".to_string();
        }
    }

    /// `refresh_from_journal` for a record whose process the caller has
    /// already found dead: the process is not asked about a second time.
    pub(crate) fn refresh_from_journal_known_dead(&mut self) {
        self.count_burns_from_journal();
        if self.status == "running" {
            self.status = "interrupted".to_string();
        }
    }

    fn count_burns_from_journal(&mut self) {
        if let Ok(j) = super::journal::Journal::load(&self.dir()) {
            let burns = j.len();
            let irreversible = j.entries().iter().filter(|e| !e.reversible).count();
            if burns > self.burns {
                self.burns = burns;
                self.irreversible = irreversible;
            }
        }
    }

    pub fn is_interrupted(&self) -> bool {
        self.status == "interrupted"
    }

    pub fn dir(&self) -> PathBuf {
        self.loaded_from
            .clone()
            .unwrap_or_else(|| runs_dir().join(&self.id))
    }

    pub fn save(&self) -> io::Result<()> {
        // A record is never written ahead of the snapshots it stands for.
        super::tin::sync_deferred()?;
        self.save_as(true)
    }

    /// Write the record and its line in the run index. `durable` flushes
    /// the record (`save`); without it nothing is flushed
    /// (`save_unsynced`). The line is flushed only on a system where one
    /// that a power cut took would not be found again.
    fn save_as(&self, durable: bool) -> io::Result<()> {
        let flush_line = durable && !super::runs_good::finds_lost_lines();
        let dir = self.dir();
        let there = dir.is_dir();
        let write = || -> io::Result<()> {
            if !there {
                fs::create_dir_all(&dir)?;
            }
            let json = serde_json::to_string_pretty(self)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            // Written whole and renamed into place, so a process that dies
            // never leaves a torn record. A durable save syncs the file
            // before the rename and the directory after it, so a power cut
            // never loses a finished one.
            let tmp = dir.join("run.json.tmp");
            fs::write(&tmp, json)?;
            if durable {
                super::journal::sync_file(&tmp)?;
            }
            fs::rename(tmp, dir.join("run.json"))?;
            if durable {
                super::journal::sync_dir_pub(&dir)?;
            }
            Ok(())
        };
        if there {
            write()?;
            // Keep the run index in step (#149). A failure here is noted but
            // does not fail the save: the folder is the source of truth, and
            // the index is rebuilt from it when it is missing or damaged.
            if flush_line {
                super::runs_index::upsert(self);
            } else {
                super::runs_index::upsert_unsynced(self);
            }
            Ok(())
        } else {
            // The run's first save makes its folder, and makes it under
            // the index lock with the run's line: a start never finds a
            // run folder the index is about to name (#299).
            super::runs_index::upsert_new(self, flush_line, write)
        }
    }

    /// `save` without a flush: for the record of a run that has burned
    /// nothing. Written whole and renamed into place, as `save` does, so a
    /// process that dies never leaves a torn record; but not flushed, and
    /// its line in the run index not flushed either. `cig runs` lists the
    /// run as soon as this returns. The run's first burn flushes the record
    /// and its folder (`Journal::open_new_run`), before anything of the burn
    /// happens. A
    /// power cut before that can lose the record, keep an older one (the
    /// run then reads as `interrupted`), or leave it empty or torn: the run
    /// burned nothing, and `cig runs` says so (`RunRecord::unreadable`).
    pub fn save_unsynced(&self) -> io::Result<()> {
        self.save_as(false)
    }

    /// The record for a run folder whose `run.json` is there but cannot be
    /// read. A folder whose journal holds no line is a run that never
    /// burned: its record was not flushed yet when the system stopped (a
    /// power cut, a crash of the system), since a run's first burn flushes
    /// the record before its journal's first line. It is listed as
    /// `interrupted`, with nothing burned, not as damage. A folder with
    /// journal lines is `damaged`, as before: its record was durable, so
    /// something changed it.
    pub fn unreadable(id: &str, dir: &Path, e: &io::Error) -> Self {
        let mut rec = Self::damaged(id, e);
        rec.loaded_from = Some(dir.to_path_buf());
        // Only a record that is there and does not parse is one the system
        // may not have finished writing; a record that cannot be read for
        // another reason (permissions, a folder in its place) is damage.
        let unfinished = matches!(
            e.kind(),
            io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof
        );
        if unfinished && changed_nothing_on_disk(dir) {
            rec.status = "interrupted".to_string();
            rec.error = Some(format!(
                "the run burned nothing, and its record was not written to the disk before the system stopped (run.json: {e})"
            ));
        }
        rec
    }

    pub fn finish(&mut self, status: &str, error: Option<String>) {
        self.finished =
            Some(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
        self.status = status.to_string();
        self.error = error;
    }

    pub fn load(run_dir: &Path) -> io::Result<Self> {
        let text = fs::read_to_string(run_dir.join("run.json"))?;
        #[cfg(test)]
        LOADS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // One parse, into the record. The format is judged on what came
        // out of it: a newer cig may have added fields this one does not
        // know, and that is a newer record, not a damaged one. Only a
        // record that does not read as ours is parsed again, loosely, to
        // tell a newer one from a damaged one.
        match serde_json::from_str::<Self>(&text) {
            Ok(mut rec) if rec.format <= RECORD_FORMAT => {
                rec.loaded_from = Some(run_dir.to_path_buf());
                Ok(rec)
            }
            Ok(rec) => Err(newer_format(
                "run.json",
                (rec.format, RECORD_FORMAT),
                &rec.version,
            )),
            Err(e) => {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                    let format = v["format"].as_u64().unwrap_or(0) as u32;
                    if format > RECORD_FORMAT {
                        return Err(newer_format(
                            "run.json",
                            (format, RECORD_FORMAT),
                            v["version"].as_str().unwrap_or(""),
                        ));
                    }
                }
                Err(io::Error::new(io::ErrorKind::InvalidData, e))
            }
        }
    }

    /// The version that wrote this record, for handing the run back to it.
    pub fn written_by(&self) -> Option<crate::update::Version> {
        crate::update::Version::parse(&self.version)
    }
}

/// What a run folder can show of a run that changed nothing: no journal
/// line, and no hop started (`hops/`, made and flushed before a hop that is
/// journaled only after it runs, `reads: true`). A run that burned or
/// started such a hop has one or the other on the disk before its effect.
pub(crate) fn changed_nothing_on_disk(dir: &Path) -> bool {
    journal_has_no_line(dir) && !dir.join("hops").exists()
}

/// The run's folder holds no journal line: no `journal.jsonl` and no
/// compressed one, or a plain one with nothing but blank space in it.
pub(crate) fn journal_has_no_line(dir: &Path) -> bool {
    if dir.join(super::pack::JOURNAL_ZST).exists() {
        return false;
    }
    match fs::read(dir.join(super::pack::JOURNAL)) {
        Ok(bytes) => bytes.iter().all(|b| b.is_ascii_whitespace()),
        Err(e) => e.kind() == io::ErrorKind::NotFound,
    }
}

/// The error for a record a newer cig wrote: `io::ErrorKind::Unsupported`,
/// so a caller can tell it from damage and hand the run to that version.
/// `run.json` files read, counted for the tests that pin how many a start
/// may read.
#[cfg(test)]
pub static LOADS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub fn newer_format(what: &str, (format, most): (u32, u32), version: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        format!(
            "{what} is format {format}, written by cig {}; this cig ({}) reads up to format {}{}",
            if version.is_empty() { "?" } else { version },
            crate::VERSION,
            most,
            if what == "journal.jsonl" {
                " (E711)"
            } else {
                ""
            }
        ),
    )
}

/// The name and start time of a live process, as this platform tells them:
/// `(name, started)`, or None when there is no such process (or it cannot
/// be asked). Read-only: no signal is sent. The start time is an opaque
/// string compared for equality.
pub(crate) fn process_identity(pid: u32) -> Option<(String, String)> {
    #[cfg(target_os = "linux")]
    {
        // A file of `/proc` says no length: room for all of it, or it comes
        // in pieces of 32 bytes, 64, 128.
        use std::io::Read as _;
        let mut stat = String::with_capacity(1024);
        let file = fs::File::open(["/proc/", &pid.to_string(), "/stat"].concat()).ok()?;
        file.take(1 << 16).read_to_string(&mut stat).ok()?;
        // The name stands in parentheses, and may itself hold parentheses,
        // spaces and line ends; field 22 (starttime) comes after it.
        let (before, after) = stat.rsplit_once(')')?;
        let name = before.split_once('(')?.1.trim().to_string();
        let started = after.split_whitespace().nth(19)?;
        Some((name, ["ticks:", started].concat()))
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        // Two questions, two answers: the name and the start time each on
        // a line of their own, whatever ps's column layout on this BSD.
        let ask = |column: &str| -> Option<String> {
            // One locale and one zone, so the start time reads the same
            // whichever shell asks: `lstart` is printed through strftime.
            let out = std::process::Command::new("ps")
                .args(["-p", &pid.to_string(), "-o", column])
                .env("LC_ALL", "C")
                .env("TZ", "UTC")
                .output()
                .ok()?;
            if !out.status.success() {
                return None;
            }
            let text = String::from_utf8_lossy(&out.stdout);
            let line = text
                .lines()
                .find(|l| !l.trim().is_empty())?
                .trim()
                .to_string();
            if line.is_empty() {
                None
            } else {
                Some(line)
            }
        };
        let comm = ask("comm=")?;
        let name = std::path::Path::new(&comm)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or(comm.clone());
        let started = ask("lstart=").unwrap_or_default();
        Some((
            name,
            if started.is_empty() {
                String::new()
            } else {
                format!("lstart:{started}")
            },
        ))
    }
    #[cfg(windows)]
    {
        // The kernel is asked directly: no PowerShell to start for every
        // run. The creation time is the FILETIME .NET's `ToFileTimeUtc`
        // gives, so records 1.3.x wrote with PowerShell compare equal.
        {
            use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, FILETIME};
            use windows_sys::Win32::System::Threading::{
                GetProcessTimes, OpenProcess, QueryFullProcessImageNameW,
                PROCESS_QUERY_LIMITED_INFORMATION,
            };
            // SAFETY: plain Win32 calls; the handle is closed before returning.
            unsafe {
                let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                // No such process is the kernel's answer for a pid that has
                // exited: that is a dead run, and neither PowerShell nor
                // tasklist can say otherwise. Only a refusal (access denied
                // for another user's process) goes on to ask them.
                if h.is_null() && no_such_process(GetLastError()) {
                    return None;
                }
                if !h.is_null() {
                    let mut created: FILETIME = std::mem::zeroed();
                    let mut exited: FILETIME = std::mem::zeroed();
                    let mut kernel: FILETIME = std::mem::zeroed();
                    let mut user: FILETIME = std::mem::zeroed();
                    let times_ok =
                        GetProcessTimes(h, &mut created, &mut exited, &mut kernel, &mut user) != 0;
                    let mut buf = vec![0u16; 2048];
                    let mut len = buf.len() as u32;
                    let name_ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len) != 0;
                    CloseHandle(h);
                    // A process that has exited but whose handle someone still
                    // holds is dead for this purpose.
                    if times_ok && (exited.dwLowDateTime != 0 || exited.dwHighDateTime != 0) {
                        return None;
                    }
                    if name_ok {
                        let full = String::from_utf16_lossy(&buf[..len as usize]);
                        let name = std::path::Path::new(&full)
                            .file_stem()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or(full.clone());
                        let started = if times_ok {
                            let ft = (u64::from(created.dwHighDateTime) << 32)
                                | u64::from(created.dwLowDateTime);
                            format!("filetime:{ft}")
                        } else {
                            String::new()
                        };
                        return Some((name, started));
                    }
                }
            }
        }
        // PowerShell knows a process's name and start time; tasklist only
        // its name. Either is better than a bare pid.
        let script = format!(
            "$p = Get-Process -Id {pid} -ErrorAction SilentlyContinue; if ($p) {{ $p.ProcessName + '|' + $p.StartTime.ToFileTimeUtc() }}"
        );
        let out = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .output();
        if let Ok(o) = out {
            let text = String::from_utf8_lossy(&o.stdout);
            let line = text.trim();
            if let Some((name, started)) = line.split_once('|') {
                return Some((
                    name.trim().to_string(),
                    format!("filetime:{}", started.trim()),
                ));
            }
            if o.status.success() && line.is_empty() {
                return None;
            }
        }
        let out = std::process::Command::new("tasklist")
            .args(["/FO", "CSV", "/NH", "/FI", &format!("PID eq {pid}")])
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&out.stdout);
        let line = text.lines().find(|l| l.starts_with('"'))?;
        let name = line.split('"').nth(1)?.to_string();
        Some((name, String::new()))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = pid;
        None
    }
}

/// `ERROR_INVALID_PARAMETER`, what `OpenProcess` sets for a process id that
/// names no process (it exited, or never was one).
const ERROR_INVALID_PARAMETER: u32 = 87;

/// Is this `OpenProcess` error the kernel saying the process is gone?
#[cfg_attr(not(windows), allow(dead_code))]
fn no_such_process(last_error: u32) -> bool {
    last_error == ERROR_INVALID_PARAMETER
}

/// How many times `pid_alive` was asked, for the tests that pin how often a
/// listing asks it.
#[cfg(test)]
pub static PID_CHECKS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The start time of a process, for the run record (see `pid_alive`).
pub fn process_started(pid: u32) -> Option<String> {
    process_identity(pid)
        .map(|(_, started)| started)
        .filter(|s| !s.is_empty())
}

/// Is the run that recorded `pid` still running? The pid alone is not
/// enough on any platform: it is reused, quickly on Windows. The live
/// process has to be a cig, and when the record kept the start time, the
/// same start time; otherwise the run died and the record is interrupted.
pub fn pid_alive(pid: u32, started: Option<&str>) -> bool {
    #[cfg(test)]
    PID_CHECKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let Some((name, live_started)) = process_identity(pid) else {
        // The asking process is alive whatever the platform says about it.
        return pid == std::process::id();
    };
    if pid == std::process::id() {
        // Our own pid, but a record from another boot or another container
        // may have had it too: the start time decides when both are known.
        return match started {
            Some(recorded) if !recorded.is_empty() && !live_started.is_empty() => {
                recorded == live_started
            }
            _ => true,
        };
    }
    let is_cig = name.to_ascii_lowercase().starts_with("cig");
    match started {
        Some(recorded) if !recorded.is_empty() && !live_started.is_empty() => {
            is_cig && recorded == live_started
        }
        _ => is_cig,
    }
}

/// The layers a boxed hop left when its run died in the hop: overlayfs
/// leaves a directory nobody can read under them, in the way of anything
/// that walks the home (an outer run's snapshot of a tree holding it, a
/// backup). They were never the pack's. Swept when a run starts, for every
/// run that is not alive; a live run's layers are its own.
pub fn sweep_dead_layers() {
    history().sweep_dead_layers();
}

/// One look at the run history for the two things a start asks of it: a
/// script's last good run and the runs that may hold box layers. Taken
/// once at a start and asked twice, it is one read of the mark beside the
/// run index (#299).
pub struct History(super::runs_index::Start);

/// Look at the run history now. Where the index is not level with the
/// run folders it is brought level first, under its lock.
pub fn history() -> History {
    History(super::runs_index::start())
}

impl History {
    /// [`sweep_dead_layers`], from this look.
    pub fn sweep_dead_layers(&self) {
        sweep_from(&self.0);
    }

    /// [`last_good`], from this look.
    pub fn last_good(&self, script_sha256: &str) -> Option<(crate::update::Version, String)> {
        last_good_from(&self.0, script_sha256)
    }
}

fn sweep_from(start: &super::runs_index::Start) {
    // Only the runs the index flags (written before a run's layers are
    // made), so a start costs the same at ten runs as at ten thousand. An
    // index that cannot stand in for the folders sends the sweep through
    // every folder, as it always did.
    let flagged = start.boxed();
    let from_the_index = flagged.is_some();
    let dirs: Vec<std::path::PathBuf> = match flagged {
        Some(ids) => ids.into_iter().map(|id| runs_dir().join(id)).collect(),
        None => match fs::read_dir(runs_dir()) {
            Ok(entries) => entries.flatten().map(|e| e.path()).collect(),
            Err(_) => return,
        },
    };
    for dir in dirs {
        let layers = dir.join("box");
        if !layers.is_dir() {
            // Flagged, and nothing is left: the flag comes off. Only a
            // flag the index gave has a line to take back: a folder met
            // on the walk was never flagged, and a line for each of them
            // at every start would be the walk's cost over again.
            if !from_the_index {
                continue;
            }
            if let Some(id) = dir.file_name().and_then(|n| n.to_str()) {
                if dir.is_dir() {
                    super::runs_index::mark_boxed(id, false);
                }
            }
            continue;
        }
        let alive = RunRecord::load(&dir)
            .map(|mut rec| {
                rec.refresh_from_journal();
                rec.status == "running"
            })
            .unwrap_or(false);
        if !alive {
            // Only what the run never got to apply: a layer kept on purpose
            // (`apply: "never"`, an `ask` declined) waits for `cig box apply`.
            super::overlay::drop_unapplied(&dir);
        }
    }
}

/// Every run, newest first (#149).
///
/// Reads the run index (`$CIGSCRIPT_HOME/runs-index.jsonl`) — one
/// compact file updated as runs start, finish, are pruned, forgotten or
/// unburned — instead of opening every run folder. A hand-edited or
/// hand-deleted record is caught on a cheap stat; the journal of
/// another run is never opened by the fast path.
pub fn list() -> io::Result<Vec<RunRecord>> {
    super::runs_index::list()
}

/// The last good version of a script: the cig that lit the newest run of
/// this exact source (by hash) that went through, with that run's id.
/// Asked before every run, so it reads each run's record alone and never a
/// journal: everything it needs (the script's hash, the status, the mode,
/// the version) is in the record, and a history of a thousand runs must not
/// make every start slower.
pub fn last_good(script_sha256: &str) -> Option<(crate::update::Version, String)> {
    history().last_good(script_sha256)
}

fn last_good_from(
    start: &super::runs_index::Start,
    script_sha256: &str,
) -> Option<(crate::update::Version, String)> {
    // From the script's own file beside the run index (#299): it names
    // the candidate, and only that run's `run.json` is read, to confirm
    // it. No other run's record or journal is opened, and nothing of the
    // index is read but its length. When the index cannot stand in for
    // the folders and cannot be brought level with them (a home that
    // cannot be written), the folder scan below answers, one parse per
    // record. It writes nothing: a start never rewrites the index.
    let confirm = |id: &str| -> Option<(crate::update::Version, String)> {
        let rec = RunRecord::load(&runs_dir().join(id)).ok()?;
        if rec.script_sha256 != script_sha256 || rec.status != "ok" || rec.mode != "run" {
            return None;
        }
        rec.written_by().map(|v| (v, rec.id.clone()))
    };
    if let Some(answer) = start.last_good(script_sha256, confirm) {
        return answer;
    }
    let all: Vec<RunRecord> = fs::read_dir(runs_dir())
        .ok()?
        .filter_map(|e| e.ok())
        .filter_map(|e| RunRecord::load(&e.path()).ok())
        .collect();
    let mut records: Vec<&RunRecord> = all
        .iter()
        .filter(|r| r.script_sha256 == script_sha256 && r.status == "ok" && r.mode == "run")
        .collect();
    records.sort_by(|a, b| b.started.cmp(&a.started).then_with(|| b.id.cmp(&a.id)));
    records
        .into_iter()
        .find_map(|r| r.written_by().map(|v| (v, r.id.clone())))
}

/// Resolve a full id or a unique prefix to a run directory.
pub fn find(id_or_prefix: &str) -> io::Result<Option<RunRecord>> {
    let all = list()?;
    if let Some(exact) = all.iter().find(|r| r.id == id_or_prefix) {
        return Ok(Some(exact.clone()));
    }
    let matches: Vec<&RunRecord> = all
        .iter()
        .filter(|r| r.id.starts_with(id_or_prefix))
        .collect();
    match matches.len() {
        0 => Ok(None),
        1 => Ok(Some(matches[0].clone())),
        n => Err(io::Error::other(format!(
            "`{id_or_prefix}` matches {n} runs; give more of the id"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A script, by the hash its records carry.
    const ABC: &str = "abcabcabcabcabcabcabcabcabcabcabcabcabcabcabcabcabcabcabcabcabca";
    use std::sync::atomic::Ordering;

    /// A process is known by its name and its start, whatever its name
    /// holds: the characters `/proc/PID/stat` sets around a name are ones
    /// a name may have.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_process_is_named_as_the_system_names_it() {
        let tmp = tempfile::tempdir().unwrap();
        let sleep = ["/bin/sleep", "/usr/bin/sleep"];
        let sleep = sleep.iter().find(|p| Path::new(p).exists()).unwrap();
        for name in ["plain", "a) b (c", "back\\slash", "two\nlines", " spaced "] {
            // Where one program is all of the system's tools, it goes by
            // the name it is started with: then a link would do nothing.
            let own = tmp.path().join(name);
            fs::copy(sleep, &own).unwrap();
            let mut started = std::process::Command::new(&own);
            std::os::unix::process::CommandExt::arg0(&mut started, "sleep");
            started.arg("60");
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
            // The system starts no program somebody has open to write, and a
            // child that another test starts has this copy open, as this test
            // had it, until it has started its own.
            let mut child = loop {
                match started.spawn() {
                    Err(e)
                        if e.raw_os_error() == Some(libc::ETXTBSY)
                            && std::time::Instant::now() < deadline =>
                    {
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    started => break started.unwrap(),
                }
            };
            // A child is the test's own image until it has started the
            // program it is for.
            let seen = loop {
                let seen = process_identity(child.id());
                if seen.as_ref().is_some_and(|(n, _)| n == name.trim())
                    || std::time::Instant::now() > deadline
                {
                    break seen;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            };
            let again = process_identity(child.id());
            child.kill().unwrap();
            child.wait().unwrap();
            let (seen_name, started) = seen.expect("it runs");
            assert_eq!(seen_name, name.trim());
            assert!(started.starts_with("ticks:") && started.len() > 6);
            assert_eq!(again, Some((seen_name, started)));
        }
        assert_eq!(process_identity(u32::MAX), None);
    }

    #[test]
    fn an_unreadable_record_with_no_journal_line_is_interrupted_not_damaged() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("20260101T000000-abcdef");
        fs::create_dir_all(&dir).unwrap();
        let e = io::Error::new(io::ErrorKind::InvalidData, "EOF while parsing");
        // No journal at all, then an empty one: a run that never burned.
        let r = RunRecord::unreadable("20260101T000000-abcdef", &dir, &e);
        assert_eq!(r.status, "interrupted");
        assert_eq!(r.burns, 0);
        assert!(r.error.as_deref().unwrap().contains("burned nothing"));
        fs::write(dir.join("journal.jsonl"), "").unwrap();
        let r = RunRecord::unreadable("20260101T000000-abcdef", &dir, &e);
        assert_eq!(r.status, "interrupted");
        // A journal with a line: the record was durable, so it is damage.
        fs::write(dir.join("journal.jsonl"), "{\"format\":2}\n").unwrap();
        let r = RunRecord::unreadable("20260101T000000-abcdef", &dir, &e);
        assert_eq!(r.status, "damaged");
        fs::remove_file(dir.join("journal.jsonl")).unwrap();
        fs::write(dir.join("journal.jsonl.zst"), b"x").unwrap();
        let r = RunRecord::unreadable("20260101T000000-abcdef", &dir, &e);
        assert_eq!(r.status, "damaged");
        assert_eq!(r.loaded_from.as_deref(), Some(dir.as_path()));
        // No journal line, but a hop started: not a run that changed nothing.
        fs::remove_file(dir.join("journal.jsonl.zst")).unwrap();
        fs::create_dir_all(dir.join("hops")).unwrap();
        let r = RunRecord::unreadable("20260101T000000-abcdef", &dir, &e);
        assert_eq!(r.status, "damaged");
        fs::remove_dir(dir.join("hops")).unwrap();
        // A record that cannot be read for another reason is damage too.
        let denied = io::Error::new(io::ErrorKind::PermissionDenied, "denied");
        let r = RunRecord::unreadable("20260101T000000-abcdef", &dir, &denied);
        assert_eq!(r.status, "damaged");
        let r = RunRecord::unreadable("20260101T000000-abcdef", &dir, &e);
        assert_eq!(r.status, "interrupted");
    }

    /// A run's index lines are written unflushed, but any flush of the
    /// index file (a compaction, `--pin`, another system's write-back)
    /// makes them durable. A power cut that then keeps
    /// the record written at the start leaves an index line its record did
    /// not keep: the default table does not show it, and the full listing
    /// reads the record.
    #[test]
    fn the_fast_table_does_not_believe_an_index_line_its_record_did_not_keep() {
        let tmp = tempfile::tempdir().unwrap();
        let _g = crate::burn::test_env_lock();
        let old = std::env::var_os("CIGSCRIPT_HOME");
        std::env::set_var("CIGSCRIPT_HOME", tmp.path().join("home"));
        let mut r = RunRecord::begin(Path::new("q.cig"), "exhale 1", &[], "run");
        r.pid = Some(2_147_483_647);
        r.pid_started = None;
        r.save_unsynced().unwrap();
        let start_bytes = fs::read(r.dir().join("run.json")).unwrap();
        // The table believes a line its record matches.
        let table = super::super::runs_index::list_recent(50).expect("index trusted");
        assert_eq!(table[0].id, r.id);
        r.finish("ok", None);
        r.save_unsynced().unwrap();
        // The power cut keeps the index's line (another process flushed the
        // file) and the start's record (the rename was lost).
        fs::write(r.dir().join("run.json"), &start_bytes).unwrap();
        assert!(
            super::super::runs_index::list_recent(50).is_none(),
            "the default table falls back to the full listing"
        );
        let full = super::super::runs_index::list().unwrap();
        assert_eq!(
            full[0].status, "interrupted",
            "the record says it never finished"
        );
        match old {
            Some(v) => std::env::set_var("CIGSCRIPT_HOME", v),
            None => std::env::remove_var("CIGSCRIPT_HOME"),
        }
    }

    fn rec(n: usize, sha: &str, status: &str) -> RunRecord {
        let id = format!("20260101T{:06}-{:06x}", n, n);
        let mut r = RunRecord::damaged(&id, &io::Error::other("stub"));
        r.format = RECORD_FORMAT;
        r.version = "1.20.0".to_string();
        r.script_sha256 = sha.to_string();
        r.status = status.to_string();
        r.started = format!("2026-01-01T00:{:02}:{:02}.000Z", n / 60 % 60, n % 60);
        r.error = None;
        r
    }

    /// Only `ERROR_INVALID_PARAMETER` is "no such process": a refusal
    /// (access denied, 5) means the process is there and the fallbacks are
    /// asked, as before.
    #[test]
    fn only_invalid_parameter_means_the_process_is_gone() {
        assert!(no_such_process(87));
        assert!(!no_such_process(5));
        assert!(!no_such_process(0));
    }

    /// Starting a run reads the same number of run records whatever the
    /// history holds: the index names the candidate and one `run.json` is
    /// read to confirm it. The old scan read every record (#184).
    #[test]
    fn run_start_is_constant_in_history() {
        let tmp = tempfile::tempdir().unwrap();
        let _g = crate::burn::test_env_lock();
        let old = std::env::var_os("CIGSCRIPT_HOME");
        std::env::set_var("CIGSCRIPT_HOME", tmp.path().join("home"));
        let mut reads = Vec::new();
        let mut next = 0;
        for size in [5usize, 60, 240] {
            while next < size {
                // Every record is one of this script's good runs: the worst
                // case for a scan that parses what it matches.
                rec(next, ABC, "ok").save().unwrap();
                next += 1;
            }
            let before = LOADS.load(Ordering::Relaxed);
            let (_, id) = last_good(ABC).expect("a good run");
            reads.push(LOADS.load(Ordering::Relaxed) - before);
            assert_eq!(id, format!("20260101T{:06}-{:06x}", size - 1, size - 1));
        }
        assert_eq!(reads, vec![1, 1, 1], "run.json reads by history size");
        // A record an older cig wrote into the folder, never told to the
        // index, still wins: the folder's stamp no longer fits, so its
        // names are listed and the one the index does not name is read.
        let mut later = rec(999, ABC, "ok");
        later.version = "1.19.0".to_string();
        let dir = runs_dir().join(&later.id);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("run.json"), serde_json::to_string(&later).unwrap()).unwrap();
        let (v, id) = last_good(ABC).unwrap();
        assert_eq!(
            (v.to_string(), id),
            ("1.19.0".to_string(), later.id.clone())
        );
        // That brought the index level: the next start takes the short way.
        let before = LOADS.load(Ordering::Relaxed);
        assert_eq!(last_good(ABC).unwrap().1, later.id);
        assert_eq!(LOADS.load(Ordering::Relaxed) - before, 1);
        match old {
            Some(v) => std::env::set_var("CIGSCRIPT_HOME", v),
            None => std::env::remove_var("CIGSCRIPT_HOME"),
        }
    }

    /// A home whose index lock cannot be had is a home that cannot be
    /// written. Where everything is level a start needs no lock; lines
    /// past the mark are folded in without one; and where the mark does
    /// not fit the index, the folders are read, as before, and nothing
    /// is written.
    #[test]
    fn a_home_that_cannot_be_written_is_still_answered() {
        let tmp = tempfile::tempdir().unwrap();
        let _g = crate::burn::test_env_lock();
        let old = std::env::var_os("CIGSCRIPT_HOME");
        std::env::set_var("CIGSCRIPT_HOME", tmp.path().join("home"));
        for n in 0..6 {
            rec(n, ABC, "ok").save().unwrap();
        }
        let lock = home_dir().join("runs-index.lock");
        fs::remove_file(&lock).unwrap();
        fs::create_dir(&lock).unwrap();
        let newest = |n: usize| format!("20260101T{:06}-{:06x}", n, n);
        let before = LOADS.load(Ordering::Relaxed);
        assert_eq!(last_good(ABC).unwrap().1, newest(5));
        assert_eq!(LOADS.load(Ordering::Relaxed) - before, 1);
        // A line past the mark, as an older cig appends one.
        let mut later = rec(7, ABC, "ok");
        later.started = "2026-01-01T00:59:59.000Z".to_string();
        let dir = runs_dir().join(&later.id);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("run.json"), serde_json::to_string(&later).unwrap()).unwrap();
        let meta = fs::metadata(runs_dir()).unwrap();
        let stamp = meta
            .modified()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        #[cfg(unix)]
        let count = {
            use std::os::unix::fs::MetadataExt;
            meta.nlink()
        };
        #[cfg(not(unix))]
        let count = fs::read_dir(runs_dir()).unwrap().count() as u64;
        let line = format!(
            "{{\"op\":\"set\",\"mtime_ns\":1,\"size\":1,\"dir_mtime_ns\":{stamp},\"dir_nlink\":{count},{}\n",
            &serde_json::to_string(&later).unwrap()[1..]
        );
        let index = home_dir().join("runs-index.jsonl");
        let mark = fs::read(home_dir().join("runs-good").join("mark")).unwrap();
        fs::OpenOptions::new()
            .append(true)
            .open(&index)
            .and_then(|mut f| std::io::Write::write_all(&mut f, line.as_bytes()))
            .unwrap();
        let before = LOADS.load(Ordering::Relaxed);
        assert_eq!(last_good(ABC).unwrap().1, later.id);
        assert_eq!(LOADS.load(Ordering::Relaxed) - before, 1);
        assert_eq!(
            fs::read(home_dir().join("runs-good").join("mark")).unwrap(),
            mark
        );
        // The mark gone: it cannot be made again here, so the index's
        // text answers, and one record is read to confirm it.
        fs::remove_file(home_dir().join("runs-good").join("mark")).unwrap();
        let before = LOADS.load(Ordering::Relaxed);
        assert_eq!(last_good(ABC).unwrap().1, later.id);
        assert_eq!(LOADS.load(Ordering::Relaxed) - before, 1);
        assert!(!home_dir().join("runs-good").join("mark").exists());
        assert_eq!(fs::read_to_string(&index).unwrap().lines().count(), 7);
        // And a run folder the index does not name: the index cannot
        // stand in for the folders, so every record is read, as before.
        let mut behind = rec(8, ABC, "ok");
        behind.started = "2026-01-01T01:00:00.000Z".to_string();
        let dir = runs_dir().join(&behind.id);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("run.json"),
            serde_json::to_string(&behind).unwrap(),
        )
        .unwrap();
        let before = LOADS.load(Ordering::Relaxed);
        assert_eq!(last_good(ABC).unwrap().1, behind.id);
        assert_eq!(LOADS.load(Ordering::Relaxed) - before, 8);
        assert_eq!(fs::read_to_string(&index).unwrap().lines().count(), 7);
        match old {
            Some(v) => std::env::set_var("CIGSCRIPT_HOME", v),
            None => std::env::remove_var("CIGSCRIPT_HOME"),
        }
    }

    /// The flag that says a run may hold box layers is in the index before
    /// the layers are made, so a run that dies in the hop is still found.
    /// Here the layers cannot be made at all (`box` is a file): the flag is
    /// there anyway, and the sweep visits only that run.
    #[test]
    fn box_flag_before_layers() {
        let tmp = tempfile::tempdir().unwrap();
        let _g = crate::burn::test_env_lock();
        let old = std::env::var_os("CIGSCRIPT_HOME");
        std::env::set_var("CIGSCRIPT_HOME", tmp.path().join("home"));
        for n in 0..4 {
            rec(n, ABC, "ok").save().unwrap();
        }
        assert_eq!(super::super::runs_index::boxed_runs(), Some(vec![]));
        let flagged = rec(2, ABC, "ok");
        let dir = flagged.dir();
        fs::write(dir.join("box"), "not a folder").unwrap();
        let made = super::super::overlay::prepare(&dir, 1, &[tmp.path().to_path_buf()]);
        assert!(made.is_err(), "the layers could not be made");
        assert_eq!(
            super::super::runs_index::boxed_runs(),
            Some(vec![flagged.id.clone()])
        );
        // A real layer under a run that is not running is swept, and the
        // flag comes off with it.
        fs::remove_file(dir.join("box")).unwrap();
        let layers = dir.join("box/1/0/work");
        fs::create_dir_all(&layers).unwrap();
        sweep_dead_layers();
        assert!(!dir.join("box").exists());
        sweep_dead_layers();
        assert_eq!(super::super::runs_index::boxed_runs(), Some(vec![]));
        match old {
            Some(v) => std::env::set_var("CIGSCRIPT_HOME", v),
            None => std::env::remove_var("CIGSCRIPT_HOME"),
        }
    }
}
