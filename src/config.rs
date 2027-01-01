// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! `~/.cigscript/config`: a few `key = value` lines. No dependency, no
//! surprises, comments with `#`.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::PathBuf;

use crate::diagnostics::{usage, Diagnostic};

/// Every key `cig config` accepts, with its default and meaning.
pub const KEYS: &[(&str, &str, &str)] = &[
    (
        "reports",
        "ask",
        "what to do when cig finds a bug in itself (a crash, an internal error, a tripwire): ask once and remember, always (file without asking), never (keep reports local only); under CI with nothing set, never",
    ),
    (
        "crash_reports",
        "ask",
        "the older name of `reports`; read when `reports` is not set",
    ),
    (
        "crash_rollback",
        "ask",
        "after a crash mid-run: ask before putting its reversible burns back, always, or never (print the unburn command)",
    ),
    (
        "trial",
        "auto",
        "before a run on a cig this script has not been proved on: auto (compare plans with its last good version when that is in the humidor), always (fetch it if needed), never",
    ),
    (
        "engine",
        "auto",
        "which engine `cig run` uses: auto (the VM; a script of up to 4 KiB is lowered by its own first run, and a longer one runs on the tree-walker until the `__lower` subprocess its second run leaves behind has lowered it), vm (lowered now and kept, then on the VM; a script the lowering does not take runs on the tree-walker and its record says so), or tree (the tree-walker, always); `--engine` and CIG_ENGINE choose for one run",
    ),
    (
        "profile",
        "on",
        "what ordinary runs find of a script, kept in the tin for the compiler: on (a `cig run` on the VM samples its functions and keeps what the warm ones saw, and `cig cherry warm` compiles from the kept profile where there is one), off (no run samples, and no profile is read or written; `cig cherry warm --profile` still takes a file you name); CIG_PROFILE chooses where this is not set, and 0, false and off turn it off there",
    ),
    (
        "auto_lower",
        "on",
        "under `--engine auto`, whether a script's module is made: on (a script of up to 4 KiB by its own first run; a longer one by a `cig __lower` child that its second run starts and does not wait for), wait (the same, with that child waited for and reaped, so a test is deterministic), off (nothing is lowered and no child is started; auto stays the tree-walker until something else keeps a module)",
    ),
    (
        "issues_repo",
        "otmof-ops/cig-script",
        "GitHub repository that receives crash reports (owner/name)",
    ),
    (
        "update_channel",
        "stable",
        "which releases `ciginstaller update` considers: stable, or prerelease",
    ),
    (
        "update_notice",
        "true",
        "mention a newer release on stderr after `ciginstaller doctor` or `ciginstaller update --check` found one",
    ),
    (
        "watch_cap",
        "5000000",
        "the memory guard on hop watching: how many entries of a pack it reads before it stops (about 60 bytes each); past it, what a hop creates is irreversible and the hop says so",
    ),
    (
        "hop_skip",
        "",
        "globs every watched hop leaves out of the tin, comma-separated and relative to a pack root (`**/.cache/**, *.log`), on top of each hop's own `skip`: their changes are not kept, so a hop cannot undo them (E310)",
    ),
    (
        "pass_allowed_signers",
        "",
        "the allowed-signers file (OpenSSH format) whose keys this machine trusts for shareable passes, each for the kinds its namespaces=\"cigpass-<kind>\" names; empty means allowed_signers in the keys folder. Read only when it is your own private file (cig-script#186)",
    ),
    (
        "pass_budget",
        "64MB",
        "how much the pass store may hold before its oldest passes go (approvals, human-yes and revocation lists have their own 4 MB and are never pushed out by others): a size such as 64MB or 1GB (cig-script#186)",
    ),
    (
        "hop_statcache",
        "off",
        "the stat cache (#148): off keeps every hop reading and hashing the tree anyway; on remembers each touched file's (dev, inode, size, mtime, ctime, mode) with the tin object it was stashed under, so a later hop whose files all match the cache reads none of them (restores still re-hash: E704 is unchanged). `cig tin verify --statcache` re-checks it",
    ),
    (
        "hop_watch",
        "off",
        "change notifications for hops (#148): on keeps an inotify (Linux), FSEvents (macOS) or ReadDirectoryChangesW (Windows) watch on the pack between the hops of one process, so a hop over a tree nobody touched skips the stat walk (and, with hop_statcache on, the per-file stat). Any overflow or doubt falls back to the walk. It cannot see a write through a writable mmap or through a hard link kept outside the pack, which is why it is off by default",
    ),
    (
        "seal",
        "secrets",
        "which files the tin keeps sealed (encrypted at rest): secrets (secret-shaped names, a pack root's .cigseal, a hop's touches_sealed), all, or never",
    ),
    (
        "seal_key",
        "keyring",
        "where the tin's key lives: keyring (the OS keyring, with a key file apart from the tin as the fallback where there is none) file (that key file, readable by you alone) or passphrase (no key is stored: it is derived from a passphrase with Argon2id, asked on the terminal or read from --seal-key-fd, for a machine with no keyring)",
    ),
    (
        "vault",
        "auto",
        "the vault (#105): auto hands the tin's objects to the vault when one is installed (the _cigtin account exists) and says once, E724, when it does not answer; on says so when none is installed; off never talks to it. The vault is a store under its own account that nothing running as you can delete from",
    ),
    (
        "vault_socket",
        "",
        "where the vault listens; empty means the platform's own (/run/cig-vault/vault.sock, /var/run/cig-vault/vault.sock on macOS). cig talks only to a socket the vault's account owns",
    ),
    (
        "rekey_wait",
        "30",
        "how many seconds a command waits for a running cig tin rekey before it stops with E720 (0 = do not wait)",
    ),
    (
        "tin_perms",
        "strict",
        "what a state directory other users can write does: strict (refuse on a terminal, warn when unattended), warn (always warn), off (do not look)",
    ),
    (
        "key_reminder",
        "on",
        "remind you once, in cig doctor, to back up the tin's key when sealed objects exist and the key was never exported",
    ),
    (
        "tin_guard",
        "auto",
        "the tin read-only to hops, the key folder hidden from them (Linux): auto (boxed hops, wherever the kernel allows; one note where it does not), on (every hop, and refuse to run one unguarded), off",
    ),
    (
        "box_hide_keyring",
        "off",
        "hide the session bus (the Secret Service) from every guarded or boxed hop even when the key is in a file: on unsets DBUS_SESSION_BUS_ADDRESS and covers the bus sockets for the hop; off leaves a hop the bus while seal_key is file, since some tasks need D-Bus. While the key may be in the OS keyring (seal_key is not file) the bus is always cut",
    ),
    (
        "keep_runs",
        "0",
        "after each run, keep only this many run records, the newest, and prune the rest as cig runs --prune does (recorded in the ledger); 0 keeps every run",
    ),
    (
        "keep_days",
        "0",
        "after each run, prune run records older than this many days, as cig runs --prune does; 0 keeps them however old",
    ),
    (
        "history_budget",
        "off",
        "the size the history (run records and the tin) may reach before the oldest runs are pruned and the tin collected, after each run and on cig runs --prune; pinned runs, runs with work left or a box layer waiting for approval, and runs younger than history_keep stay (cig runs --pruned lists each prune as budget): off, 0, or a size like 500MB, 2GB (base 1024); cig doctor suggests one",
    ),
    (
        "history_keep",
        "30d",
        "a floor under history_budget: runs younger than this (an age like 90s, 30m, 2h, 3d, 1w) are never pruned to meet the budget, which can be exceeded for them (cig doctor says so); off (0) protects nothing on age",
    ),
    (
        "verify_sample",
        "auto",
        "after a run that burned, how many tin objects, drawn at random from the whole tin, are checked against their names beside the run's own: auto (3), a number, or 0 for no check",
    ),
    (
        "journal_sign",
        "on",
        "sign each run's journal (format 3: a keyed chain under the tin's key, plus a ledger line per run) so a script cannot rewrite the record; off writes format 2 for anyone who needs older cigs to read new runs",
    ),
    (
        "backend",
        "auto",
        "which of cig-cherry's back ends makes the machine code of what is warmed: auto (the one cig-cherry takes by itself) or a name `cig-cherry --versions` lists, as flint (cig's own) or cranelift; `cig cherry warm --backend` and CIG_BACKEND choose for one run. What is kept already stays as it is until its script is warmed again",
    ),
    (
        "warm",
        "on",
        "whether a script's own runs have it compiled, and are timed to see whether it is faster for it: on (the run that finds the kept profile settled, with a function hot enough in one run to pay for the question (four samples of 16,381 steps for a script of up to 75 kB, more for a longer one), starts `cig cherry __warm` once in the background, which asks cig-cherry what pays and keeps that as `cig cherry warm` would; the run does not wait and says nothing; a process that is stopped before it is done is started again by a later run, three times at the most; the runs with that code are then timed against runs on the bytecode, until one is found faster), wait (the same, and the run waits for it: for tests and benchmarks), off (no run asks, nothing is started and nothing is timed; native code that is kept is still used, unless the script's runs were slower with it, and `cig cherry warm` still works); CIG_WARM counts where this is not set, and 0, false and off turn it off there; for one run, whatever this says, CIG_NATIVE=0 runs the bytecode and asks nothing. A run starts only the cig-cherry this cig trusts (the file you warmed with, or a newer one in cig's own folders) or, with none trusted, one in cig's own folders, never one that only PATH names",
    ),
];

/// What the `warm` setting says ([`Config::warm`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Warm {
    /// A run whose kept profile has settled starts `cig cherry __warm` and does
    /// not wait for it, and the runs with what that keeps are timed (decision
    /// 0012).
    On,
    /// No run asks, nothing is started and nothing is timed. What the
    /// timed runs decided before stands.
    Off,
    /// As `On`, and the run waits for the process: for tests, and for a
    /// benchmark whose settling waits for it.
    Wait,
}

impl Warm {
    /// A run may start the process, and may be timed.
    pub fn asks(self) -> bool {
        self != Warm::Off
    }
}

/// What cig Flint was called before it had a name (otmof-ops/cig-script#339,
/// step 4d). As a back end's name it names none any more: whoever asks for it
/// is told the name it has.
const FLINT_BEFORE: &str = "own";

/// What is said of a back end that is asked for by that name.
const IS_FLINT: &str = "the back end `own` is called `flint` now";

/// Whether a word may name a back end of cig-cherry's.
pub(crate) fn is_name(word: &str) -> bool {
    let letters = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    (1..=32).contains(&word.len()) && word.chars().all(letters)
}

#[derive(Clone, Debug, Default)]
pub struct Config {
    values: BTreeMap<String, String>,
}

pub fn path() -> PathBuf {
    crate::burn::runs::home_dir().join("config")
}

impl Config {
    /// Load the config file, tolerating its absence.
    pub fn load() -> Config {
        match fs::read_to_string(path()) {
            Ok(text) => Config::parse(&text),
            Err(_) => Config::default(),
        }
    }

    pub fn parse(text: &str) -> Config {
        let mut values = BTreeMap::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                let k = k.trim();
                let v = v.trim().trim_matches('"').trim_matches('\'');
                if !k.is_empty() {
                    values.insert(k.to_string(), v.to_string());
                }
            }
        }
        Config { values }
    }

    /// The effective value: the file, else the environment variable
    /// `CIG_<KEY>`, else the default.
    pub fn get(&self, key: &str) -> String {
        if let Some(v) = self.values.get(key) {
            return v.clone();
        }
        // Joined, and no `format!`: every start asks for some, and would read
        // a page of the texts that all of cig's `format!`s are written from.
        let env_key = ["CIG_", &key.to_ascii_uppercase()].concat();
        if let Ok(v) = std::env::var(&env_key) {
            return v;
        }
        KEYS.iter()
            .find(|(k, _, _)| *k == key)
            .map(|(_, d, _)| d.to_string())
            .unwrap_or_default()
    }

    pub fn is_set(&self, key: &str) -> bool {
        self.values.contains_key(key)
    }

    /// Whether the kept profile is on (`profile`): a run samples and
    /// keeps what it finds, and `cig cherry warm` reads what is kept. On
    /// unless the setting says `off`, or, where the file does not set
    /// it, `CIG_PROFILE` is one of the words the environment's other
    /// switches take for off: `0`, `false` or `off`, in either case.
    /// Any other word leaves it on.
    pub fn profile_on(&self) -> bool {
        !matches!(
            self.get("profile").to_ascii_lowercase().as_str(),
            "off" | "0" | "false"
        )
    }

    /// What the `warm` setting says: `on` unless the setting says `off`
    /// or `wait`, or, where the file does not set it, `CIG_WARM` does.
    /// There the words the environment's other switches take for off
    /// (`0`, `false` and `off`, in either case) turn it off, `wait`
    /// waits, and any other word leaves it on.
    pub fn warm(&self) -> Warm {
        match self.get("warm").to_ascii_lowercase().as_str() {
            "off" | "0" | "false" => Warm::Off,
            "wait" => Warm::Wait,
            _ => Warm::On,
        }
    }

    /// The back end that is asked for: `CIG_BACKEND`, for one run, else the
    /// `backend` setting. `None` for `auto`, and for nothing.
    pub fn backend(&self) -> Option<String> {
        let one_run = std::env::var("CIG_BACKEND").ok();
        let one_run = one_run.filter(|name| !name.is_empty());
        let name = one_run.unwrap_or_else(|| self.get("backend"));
        Some(name).filter(|name| name != "auto")
    }

    /// The error for a back end that is asked for by the name it had before
    /// ([`FLINT_BEFORE`]), with what to type instead. `flag` is what
    /// `--backend` says. The first of it, `CIG_BACKEND` and the setting that
    /// says anything is the one that counts, as in [`Self::backend`], and the
    /// one the hint puts right.
    pub fn back_end_by_its_old_name(&self, flag: Option<&str>) -> Option<Diagnostic> {
        let one_run = std::env::var("CIG_BACKEND").ok();
        let one_run = one_run.filter(|name| !name.is_empty());
        let (name, instead) = match (flag, one_run) {
            (Some(flag), _) => (flag.to_string(), "type --backend flint"),
            (None, Some(one_run)) => (one_run, "set CIG_BACKEND=flint"),
            (None, None) => (self.get("backend"), "cig config backend flint"),
        };
        (name == FLINT_BEFORE).then(|| usage(IS_FLINT).with_hint(instead))
    }

    pub fn set(&mut self, key: &str, value: &str) -> Result<(), String> {
        let Some((_, _, _)) = KEYS.iter().find(|(k, _, _)| *k == key) else {
            let known: Vec<&str> = KEYS.iter().map(|(k, _, _)| *k).collect();
            return Err(format!(
                "unknown key `{key}`; known keys: {}",
                known.join(", ")
            ));
        };
        match (key, value) {
            ("reports", "ask" | "always" | "never") => {}
            ("reports", other) => {
                return Err(format!(
                    "reports must be ask, always or never, not `{other}`"
                ))
            }
            ("crash_reports", "ask" | "always" | "never") => {}
            ("crash_reports", other) => {
                return Err(format!(
                    "crash_reports must be ask, always or never, not `{other}`"
                ))
            }
            ("crash_rollback", "ask" | "always" | "never") => {}
            ("crash_rollback", other) => {
                return Err(format!(
                    "crash_rollback must be ask, always or never, not `{other}`"
                ))
            }
            ("engine", "tree" | "vm" | "auto") => {}
            ("engine", other) => {
                return Err(format!(
                    "engine must be auto, tree or vm, not `{other}`"
                ))
            }
            ("profile", "on" | "off") => {}
            ("profile", other) => return Err(format!("profile must be on or off, not `{other}`")),
            ("backend", FLINT_BEFORE) => {
                return Err(format!("{IS_FLINT}: cig config backend flint"))
            }
            // Which ones there are is cig-cherry's to say.
            ("backend", name) if is_name(name) => {}
            ("backend", other) => {
                return Err(format!(
                    "backend must be auto or a back end's name, in small letters, digits and `-`, not `{other}`"
                ))
            }
            ("warm", "on" | "off" | "wait") => {}
            ("warm", other) => return Err(format!("warm must be on, off or wait, not `{other}`")),
            ("auto_lower", "on" | "off" | "wait") => {}
            ("auto_lower", other) => {
                return Err(format!(
                    "auto_lower must be on, off or wait, not `{other}`"
                ))
            }
            ("trial", "auto" | "always" | "never") => {}
            ("trial", other) => {
                return Err(format!(
                    "trial must be auto, always or never, not `{other}`"
                ))
            }
            ("update_channel", "stable" | "prerelease") => {}
            ("update_channel", other) => {
                return Err(format!(
                    "update_channel must be stable or prerelease, not `{other}`"
                ))
            }
            ("update_notice", "true" | "false") => {}
            ("update_notice", other) => {
                return Err(format!(
                    "update_notice must be true or false, not `{other}`"
                ))
            }
            ("seal", "secrets" | "all" | "never") => {}
            ("seal", other) => {
                return Err(format!("seal must be secrets, all or never, not `{other}`"))
            }
            ("rekey_wait", v) if v.parse::<u64>().is_ok_and(|n| n <= 3600) => {}
            ("rekey_wait", other) => {
                return Err(format!(
                    "rekey_wait is a number of seconds up to 3600, not `{other}`"
                ))
            }
            ("vault", "auto" | "on" | "off") => {}
            ("vault", other) => {
                return Err(format!("vault must be auto, on or off, not `{other}`"))
            }
            ("vault_socket", v) if v.is_empty() || v.starts_with('/') => {}
            ("vault_socket", other) => {
                return Err(format!(
                    "vault_socket is an absolute path (or empty for the default), not `{other}`"
                ))
            }
            ("box_hide_keyring", "on" | "off") => {}
            ("box_hide_keyring", other) => {
                return Err(format!(
                    "box_hide_keyring must be on or off, not `{other}`"
                ))
            }
            ("seal_key", "keyring" | "file" | "passphrase") => {}
            ("seal_key", other) => {
                return Err(format!("seal_key must be keyring, file or passphrase, not `{other}`"))
            }
            ("hop_skip", v) => {
                for g in crate::burn::tin::skip_setting_globs(v) {
                    if let Err(e) = globset::Glob::new(g.trim_start_matches("./")) {
                        return Err(format!("hop_skip: `{g}` is not a glob: {e}"));
                    }
                }
            }
            ("pass_allowed_signers", _) => {}
            ("pass_budget", v) if crate::pass::parse_size(v).is_some() => {}
            ("pass_budget", other) => {
                return Err(format!(
                    "pass_budget is a size such as 64MB or 1GB, not `{other}`"
                ))
            }
            ("hop_watch", "on" | "off") => {}
            ("hop_watch", other) => {
                return Err(format!("hop_watch must be on or off, not `{other}`"))
            }
            ("hop_statcache", "on" | "off") => {}
            ("hop_statcache", other) => {
                return Err(format!("hop_statcache must be on or off, not `{other}`"))
            }
            ("watch_cap", v) if v.parse::<usize>().is_ok_and(|n| n > 0) => {}
            ("watch_cap", other) => {
                return Err(format!(
                    "watch_cap must be a whole number of entries above zero, not `{other}`"
                ))
            }
            ("issues_repo", v) if v.split('/').count() == 2 && !v.contains(char::is_whitespace) => {
            }
            ("issues_repo", other) => {
                return Err(format!(
                    "issues_repo must look like owner/name, not `{other}`"
                ))
            }
            ("history_budget", v) if parse_bytes(v).is_some() => {}
            ("history_budget", other) => {
                return Err(format!(
                    "history_budget must be off, 0, or a size like 500MB or 2GB (base 1024), not `{other}`"
                ))
            }
            ("history_keep", v) if parse_history_keep(v).is_some() => {}
            ("history_keep", other) => {
                return Err(format!(
                    "history_keep must be off, 0, or an age like 90s, 30m, 2h, 3d, 1w, not `{other}`"
                ))
            }
            _ => {}
        }
        self.values.insert(key.to_string(), value.to_string());
        Ok(())
    }

    pub fn unset(&mut self, key: &str) -> bool {
        self.values.remove(key).is_some()
    }

    pub fn save(&self) -> io::Result<()> {
        let p = path();
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut text =
            String::from("# CigScript configuration. `cig config` explains every key.\n");
        for (k, v) in &self.values {
            text.push_str(&format!("{k} = {v}\n"));
        }
        let tmp = p.with_extension("tmp");
        fs::write(&tmp, text)?;
        fs::rename(tmp, p)
    }

    pub fn entries(&self) -> impl Iterator<Item = (&str, String, bool)> {
        KEYS.iter()
            .map(|(k, _, _)| (*k, self.get(k), self.is_set(k)))
    }
}

/// [`Config::profile_on`] of the config as it lies on the disk: for a
/// caller that has not loaded it.
pub fn profile_on() -> bool {
    Config::load().profile_on()
}

/// Parse a byte size for `history_budget`: `off` and `0` are off (None);
/// otherwise a whole number with an optional unit suffix K, M, G or T (a
/// trailing `B` is accepted and ignored), base 1024. Case-insensitive.
/// Returns `Some(None)` for off, `Some(Some(bytes))` for a size, `None`
/// when the string is not a valid value.
#[allow(clippy::option_option)]
pub fn parse_bytes(s: &str) -> Option<Option<u64>> {
    let t = s.trim();
    if t.eq_ignore_ascii_case("off") || t == "0" {
        return Some(None);
    }
    let bytes = t.as_bytes();
    // Split the digit prefix from the unit suffix (letters only, no spaces).
    // No non-digit character means bare bytes, so the whole string is the number.
    let i = bytes
        .iter()
        .position(|b| !b.is_ascii_digit())
        .unwrap_or(bytes.len());
    if i == 0 {
        return None;
    }
    let n: u64 = std::str::from_utf8(&bytes[..i]).ok()?.parse().ok()?;
    let unit = t[i..].trim();
    // An optional trailing B on K/M/G/T; a bare B is bytes.
    let unit_up = unit.to_ascii_uppercase();
    let mult: u64 = match unit_up.as_str() {
        "" | "B" => 1,
        "K" | "KB" | "KIB" => 1 << 10,
        "M" | "MB" | "MIB" => 1 << 20,
        "G" | "GB" | "GIB" => 1 << 30,
        "T" | "TB" | "TIB" => 1 << 40,
        _ => return None,
    };
    n.checked_mul(mult).map(Some)
}

/// Parse `history_keep`: `off` and `0` are off (None); otherwise the same
/// shape as `parse_age` in runs.rs (90s, 30m, 2h, 3d, 1w).
#[allow(clippy::option_option)]
pub fn parse_history_keep(s: &str) -> Option<Option<chrono::Duration>> {
    let t = s.trim();
    if t.eq_ignore_ascii_case("off") || t == "0" {
        return Some(None);
    }
    let unit = t.chars().last()?;
    let n: i64 = t[..t.len() - unit.len_utf8()].trim().parse().ok()?;
    if n <= 0 {
        return None;
    }
    match unit {
        's' => chrono::Duration::try_seconds(n),
        'm' => chrono::Duration::try_minutes(n),
        'h' => chrono::Duration::try_hours(n),
        'd' => chrono::Duration::try_days(n),
        'w' => chrono::Duration::try_weeks(n),
        _ => None,
    }
    .map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_validates() {
        let c =
            Config::parse("# comment\ncrash_reports = never\n\nissues_repo=\"a/b\"\nbad line\n");
        assert_eq!(c.get("crash_reports"), "never");
        assert_eq!(c.get("issues_repo"), "a/b");
        assert_eq!(c.get("update_channel"), "stable");
        let mut c = Config::default();
        assert!(c.set("crash_reports", "sometimes").is_err());
        assert!(c.set("nope", "x").is_err());
        assert!(c.set("issues_repo", "just-a-name").is_err());
        assert!(c.set("crash_reports", "always").is_ok());
        assert!(c.unset("crash_reports"));
        assert!(!c.unset("crash_reports"));
    }

    #[test]
    fn the_kept_profile_is_on_unless_the_setting_says_off() {
        // The default, and each of the two words; nothing else is set.
        let key = KEYS.iter().find(|(k, _, _)| *k == "profile");
        assert_eq!(key.map(|(_, default, _)| *default), Some("on"));
        assert!(Config::parse("profile = on\n").profile_on());
        assert!(!Config::parse("profile = off\n").profile_on());
        let mut c = Config::default();
        assert!(c.set("profile", "off").is_ok());
        assert!(!c.profile_on());
        assert!(c.set("profile", "on").is_ok());
        assert!(c.profile_on());
        for word in ["", "0", "no", "false", "OFF", "never"] {
            assert_eq!(
                c.set("profile", word),
                Err(format!("profile must be on or off, not `{word}`"))
            );
        }
        assert!(c.profile_on(), "a refused word changed it");
        // What the environment's other switches take for off is off
        // here, in either case; any other word leaves it on.
        for off in ["off", "OFF", "Off", "0", "false", "FALSE"] {
            assert!(
                !Config::parse(&format!("profile = {off}\n")).profile_on(),
                "{off}"
            );
        }
        for on in ["on", "1", "true", "yes", "offf", "no"] {
            assert!(
                Config::parse(&format!("profile = {on}\n")).profile_on(),
                "{on}"
            );
        }
        // And so from `CIG_PROFILE`, where the file does not set it.
        let _lock = crate::burn::test_env_lock();
        let old = std::env::var_os("CIG_PROFILE");
        for (word, on) in [
            ("0", false),
            ("false", false),
            ("OFF", false),
            ("1", true),
            ("", true),
        ] {
            std::env::set_var("CIG_PROFILE", word);
            assert_eq!(Config::default().profile_on(), on, "{word:?}");
            // The file stands over the variable, as for every key.
            assert!(Config::parse("profile = on\n").profile_on());
            assert!(!Config::parse("profile = off\n").profile_on());
        }
        match old {
            Some(old) => std::env::set_var("CIG_PROFILE", old),
            None => std::env::remove_var("CIG_PROFILE"),
        }
    }

    #[test]
    fn history_budget_parses_sizes_and_history_keep_parses_ages() {
        assert_eq!(parse_bytes("off"), Some(None));
        assert_eq!(parse_bytes("OFF"), Some(None));
        assert_eq!(parse_bytes("0"), Some(None));
        assert_eq!(parse_bytes("2GB"), Some(Some(2u64 << 30)));
        assert_eq!(parse_bytes("500mb"), Some(Some(500u64 << 20)));
        assert_eq!(parse_bytes("1G"), Some(Some(1u64 << 30)));
        assert_eq!(parse_bytes(" 1024 "), Some(Some(1024)));
        assert_eq!(parse_bytes("1 KiB"), Some(Some(1024)));
        assert_eq!(parse_bytes("abc"), None);
        assert_eq!(parse_bytes("GB"), None);
        assert_eq!(parse_bytes("1X"), None);

        assert_eq!(parse_history_keep("off"), Some(None));
        assert_eq!(parse_history_keep("0"), Some(None));
        assert_eq!(
            parse_history_keep("30m"),
            Some(chrono::Duration::try_minutes(30))
        );
        assert_eq!(
            parse_history_keep("2h"),
            Some(chrono::Duration::try_hours(2))
        );
        assert_eq!(parse_history_keep("bad"), None);
        assert_eq!(parse_history_keep("-5h"), None);

        let mut c = Config::default();
        assert!(c.set("history_budget", "off").is_ok());
        assert!(c.set("history_budget", "2GB").is_ok());
        assert!(c.set("history_budget", "nope").is_err());
        assert!(c.set("history_keep", "off").is_ok());
        assert!(c.set("history_keep", "30m").is_ok());
        assert!(c.set("history_keep", "nope").is_err());
    }

    #[test]
    fn warm_is_on_unless_the_setting_says_off_or_wait() {
        // The default, and each of the three words; nothing else is set.
        let key = KEYS.iter().find(|(k, _, _)| *k == "warm");
        assert_eq!(key.map(|(_, default, _)| *default), Some("on"));
        // It is the last key: a look for any key before it passes it by.
        assert_eq!(KEYS.last().map(|(k, _, _)| *k), Some("warm"));
        assert_eq!(Config::parse("warm = on\n").warm(), Warm::On);
        assert_eq!(Config::parse("warm = off\n").warm(), Warm::Off);
        assert_eq!(Config::parse("warm = wait\n").warm(), Warm::Wait);
        assert!(Warm::On.asks() && Warm::Wait.asks() && !Warm::Off.asks());
        let mut c = Config::default();
        for (word, says) in [("off", Warm::Off), ("wait", Warm::Wait), ("on", Warm::On)] {
            assert!(c.set("warm", word).is_ok());
            assert_eq!(c.warm(), says);
        }
        for word in ["", "0", "no", "false", "OFF", "never", "waits"] {
            assert_eq!(
                c.set("warm", word),
                Err(format!("warm must be on, off or wait, not `{word}`"))
            );
        }
        assert_eq!(c.warm(), Warm::On, "a refused word changed it");
        // And from `CIG_WARM`, where the file does not set it: the words
        // the environment's other switches take for off, in either case.
        let _lock = crate::burn::test_env_lock();
        let old = std::env::var_os("CIG_WARM");
        for (word, says) in [
            ("0", Warm::Off),
            ("false", Warm::Off),
            ("OFF", Warm::Off),
            ("wait", Warm::Wait),
            ("WAIT", Warm::Wait),
            ("1", Warm::On),
            ("", Warm::On),
            ("offf", Warm::On),
        ] {
            std::env::set_var("CIG_WARM", word);
            assert_eq!(Config::default().warm(), says, "{word:?}");
            // The file stands over the variable, as for every key.
            assert_eq!(Config::parse("warm = on\n").warm(), Warm::On);
            assert_eq!(Config::parse("warm = off\n").warm(), Warm::Off);
        }
        match old {
            Some(old) => std::env::set_var("CIG_WARM", old),
            None => std::env::remove_var("CIG_WARM"),
        }
        assert_eq!(Config::default().warm(), Warm::On);
    }
}
