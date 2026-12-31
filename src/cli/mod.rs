// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! The `cig` command line.

/// `println!` that never panics when stdout is a closed pipe.
macro_rules! outln {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stdout(), $($arg)*);
    }};
}

mod bench;
mod boxcmd;
mod chains;
mod cherry;
mod compiled;
mod config;
mod crash;
mod doctor;
mod explain;
mod forward;
mod kept;
mod language;
mod line;
mod parcel;
mod pass;
mod pin;
mod repl;
mod report;
mod run;
mod runs;
mod tiers;
mod tin;
mod update;
mod vault_admin;
mod versions;

/// Diagnostics as `cig` prints them (the banner, the render, doctor's
/// diagnosis, `--json`), for tools built on the library such as cigcompile.
pub use run::{report, report_all};

use clap::{Args, Parser, Subcommand};
use std::path::PathBuf;

/// Exit codes, stable for automation.
pub mod exit {
    pub const OK: i32 = 0;
    pub const SCRIPT_ERROR: i32 = 1;
    pub const SYNTAX_ERROR: i32 = 2;
    pub const USAGE: i32 = 3;
}

#[derive(Parser)]
#[command(
    name = "cig",
    version,
    about = "CigScript: nothing real happens unless you burn",
    long_about = None,
    disable_help_subcommand = true
)]
pub struct Cli {
    /// Machine-readable output on stdout where a command supports it.
    #[arg(long, global = true)]
    pub json: bool,
    /// Never use colour (also honoured: NO_COLOR).
    #[arg(long, global = true)]
    pub no_color: bool,
    /// Do not run doctor's automatic diagnosis on errors (also: CIG_DOCTOR=0).
    #[arg(long, global = true)]
    pub no_doctor: bool,
    /// Same codes, spans, hints and facts, without the catchphrases (also: CIG_PLAIN=1).
    #[arg(long, global = true)]
    pub plain: bool,
    /// Read the tin's key from this open descriptor, the 64 hex characters a key file holds (Unix; for CI: the key in no file and no environment variable).
    #[arg(long, global = true, value_name = "N")]
    pub seal_key_fd: Option<i32>,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand)]
// A command's arguments are built when it is the command being run
// (`defer`): a start builds every command's name and description, no more.
#[command(defer = true)]
pub enum Command {
    /// Run a script for real: every burn journaled, rolled back if it fails (execute).
    Run(RunArgs),
    /// Measure cases from `bench/bench.toml`: samples in batches, median, p10 to p90, CV, peak RSS (benchmark).
    Bench(Box<BenchArgs>),
    /// Typos, sticks, effects: refuse before anything runs (static analysis).
    Check {
        /// Script to check.
        file: PathBuf,
        /// Exit non-zero when there are warnings (for CI).
        #[arg(long)]
        deny_warnings: bool,
    },
    /// Light a chain: each stick lit from the last, timed, stopping at the first failure (task runner).
    Light(LightArgs),
    /// What can I light? The chains a script declares, without running it.
    Chains {
        /// Script to inspect.
        file: PathBuf,
    },
    /// Evaluate a snippet and print its value.
    Eval {
        /// CigScript source, e.g. `[1,2,3].map(pack(x) => x * 2)`.
        code: String,
    },
    /// Interactive session (read, eval, print, loop).
    Repl,
    /// The lab notebook: every run, its status, its burns; or one run with its journal (run history).
    Runs {
        /// A run id (or unique prefix) to show in detail; or `pin` / `unpin`, then the run (`cig runs pin <id>`); or `adopt`, then an installer transaction folder (`cig runs adopt <home>/installer/txn/<id>`).
        id: Option<String>,
        /// The run, after `pin` or `unpin`; the installer's transaction folder, after `adopt`.
        #[arg(value_name = "RUN", hide = true)]
        target: Option<String>,
        /// Delete run records older than the newest N.
        #[arg(long, value_name = "N")]
        prune: Option<usize>,
        /// With an id: walk the journal's hash chain, compare its head with the record, and check every snapshot and tin object it needs. Without one (#149): compare each run's chain head with the ledger (the whole history).
        #[arg(long)]
        verify: bool,
        /// With --verify and no id: walk each run's full journal chain (slower; `--verify` alone just checks the heads).
        #[arg(long, requires = "verify")]
        deep: bool,
        /// Stop noting that this run (listed in the ledger) is missing from runs/: it was removed on purpose.
        #[arg(long, value_name = "ID")]
        forget: Option<String>,
        /// Keep this run whatever keep_runs, keep_days and --prune say (the run before a migration or a release).
        #[arg(long, value_name = "ID")]
        pin: Option<String>,
        /// List every run, not the newest 50 (the default for a table; --json lists all).
        #[arg(long)]
        all: bool,
        /// Let a pinned run go again.
        #[arg(long, value_name = "ID")]
        unpin: Option<String>,
        /// The runs pruned or forgotten, from the ledger: when, how, and what each was.
        #[arg(long, conflicts_with_all = ["id", "prune", "pin", "unpin", "forget"])]
        pruned: bool,
        /// Rebuild the run index from the run folders (#178): fixes a torn or oversized runs-index.jsonl by hand.
        #[arg(long, conflicts_with_all = ["id", "prune", "pin", "unpin", "forget", "pruned", "verify", "deep"])]
        reindex: bool,
    },
    /// Put the world back the way it was, newest op first (rollback).
    Unburn {
        /// Run id or unique prefix.
        #[arg(required_unless_present_any = ["last", "since", "to", "resume"])]
        id: Option<String>,
        /// Show what would be restored without touching anything.
        #[arg(long)]
        dry_run: bool,
        /// Restore even if this run was rolled back already or a snapshot is missing.
        #[arg(long)]
        force: bool,
        /// Put back what this run's rollback moved into the tin: files saved while a hop ran, or the hop's own output (--dry-run previews it, --force writes over a path changed since).
        #[arg(long)]
        give_back: bool,
        /// Restore from a journal signed by another key (another machine's, or one since replaced); its objects are still checked by hash.
        #[arg(long)]
        accept_unsigned: bool,
        /// Undo the newest N runs that changed something, newest first: one plan, then run by run.
        #[arg(long, value_name = "N", conflicts_with_all = ["id", "since", "to", "resume", "give_back"])]
        last: Option<usize>,
        /// Undo every run started within this long (90s, 30m, 2h, 3d, 1w), newest first.
        #[arg(long, value_name = "AGE", conflicts_with_all = ["id", "to", "resume", "give_back"])]
        since: Option<String>,
        /// Undo every run after this one, newest first; this one stays.
        #[arg(long, value_name = "ID", conflicts_with_all = ["id", "resume", "give_back"])]
        to: Option<String>,
        /// With --last, --since or --to: only the runs whose pack is this folder, or inside it, or holds it.
        #[arg(long, value_name = "DIR")]
        pack: Option<std::path::PathBuf>,
        /// Carry on with the stretch that stopped, once what stopped it is resolved.
        #[arg(long = "continue", conflicts_with_all = ["id", "give_back"])]
        resume: bool,
        /// Do not ask before a stretch, even at a terminal.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Diagnose a past run again (a run id), or look the tools over (`ciginstaller doctor --tools`).
    Doctor {
        /// Accepted, and the same stub: the installer's doctor names each fix (cig's own state fix is `cig __doctor --fix`).
        #[arg(long)]
        fix: bool,
        /// A run id (or prefix): diagnose that run's recorded error again, read-only.
        run: Option<String>,
    },
    /// The checks only cig can make, in the installer doctor's JSON shape (run by `ciginstaller doctor --tools`).
    #[command(hide = true, name = "__doctor")]
    InternalDoctor {
        /// Offer to roll back interrupted runs, asking before each.
        #[arg(long)]
        fix: bool,
    },
    /// Remove cig: a stub for `ciginstaller uninstall cig`.
    Uninstall {
        /// Handed to `ciginstaller uninstall cig` as they are.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// The whole language and library on one screen (reference).
    Language,
    /// The long version of an error code: which kind of no, what to type next (error documentation).
    Explain {
        /// A code such as E502.
        code: Option<String>,
        /// Print the JSON Schema for a diagnostic (generated from the registry).
        #[arg(long)]
        schema: bool,
        /// The layers at a place in a `.cigar` file, peeled by cigar.
        #[arg(long, value_name = "FILE:LINE:COL", conflicts_with_all = ["code", "schema"])]
        layers: Option<String>,
    },
    /// Show or change the few settings there are, in ~/.cigscript/config.
    Config {
        /// Key to read or set.
        key: Option<String>,
        /// New value.
        value: Option<String>,
        /// Remove the key so the default applies.
        #[arg(long)]
        unset: bool,
    },
    /// Crash reports: `list`, `show`, `send` and `delete` are `ciginstaller crash ...`; `flush` and `submit` stay cig's.
    Crash {
        #[command(subcommand)]
        command: Option<crash::CrashCommand>,
    },
    /// The ashtray as cig keeps it, with no installer: the same subcommands as `crash`, run here (what the installer calls, and what the tests drive).
    #[command(hide = true, name = "__crash")]
    InternalCrash {
        #[command(subcommand)]
        command: Option<crash::CrashCommand>,
    },
    /// One pass of the history budget (what a run starts in the background after it ends).
    #[command(hide = true, name = "__budget")]
    InternalBudget,
    /// Lower a script to a module and keep it in the tin, so the next `cig run --engine auto` on the same script starts on the VM (what `--engine auto` leaves behind after the second run of a script longer than 4 KiB; cig-script#259).
    #[command(hide = true, name = "__lower")]
    InternalLower {
        /// The script to lower.
        file: PathBuf,
        /// Nobody waits for this process (what a run says that leaves it behind and ends): it takes the lowest priority there is first. Without this it keeps its priority, as a command somebody typed or waits for does.
        #[arg(long)]
        background: bool,
    },
    /// Run a script on this cig's VM with a recording open from its first instruction, then print what each function's sites saw (decision 0003: what cig-cherry would read). Never trialed and never handed to another cig; `--engine` other than `vm` and `--trial` are refused. The text is not a public format.
    #[command(hide = true, name = "__feedback")]
    InternalFeedback {
        /// Steps the recording lasts; 0, like no `--steps`, is the whole run.
        #[arg(long, value_name = "N")]
        steps: Option<u64>,
        /// Print this function's record alone (0 is the top level).
        #[arg(long, value_name = "I")]
        function: Option<usize>,
        /// Write the run's records to FILE as well, as a profile (`cig_native::profile`'s bytes: what cig-cherry reads): every function's, whatever `--function` prints.
        #[arg(long, value_name = "FILE")]
        profile: Option<PathBuf>,
        /// Run nothing: print the profile kept in the tin for the script's module, which ordinary runs of it left there, in the form a record is printed in. `--function` prints one function of it.
        #[arg(long, conflicts_with_all = ["steps", "profile"])]
        kept: bool,
        #[command(flatten)]
        run: RunArgs,
    },
    /// Report a bug: a stub for `ciginstaller bug cig` (no run) or `ciginstaller bug --run <run> --part cig`; `--out FILE` is `ciginstaller report <run> --cig --out FILE`.
    Report {
        /// The run id, or a unique prefix of it; none starts the bug report with no run.
        id: Option<String>,
        /// Write the bundle alone to this file (`ciginstaller report`) for you to read; `-` prints it to stdout.
        #[arg(long)]
        out: Option<PathBuf>,
        /// File the report through the installer's issues route, under your `reports` consent.
        #[arg(long, conflicts_with = "out")]
        send: bool,
    },
    /// A run's bundle as JSON on stdout, for `ciginstaller report` and `bug`; nothing is written or sent.
    #[command(hide = true, name = "report-bundle")]
    ReportBundle {
        /// The run id, or a unique prefix of it.
        id: String,
        /// Write the bundle to this file instead (the old `cig report <run>`).
        #[arg(long, conflicts_with = "queue")]
        out: Option<PathBuf>,
        /// Queue the bundle in the ashtray as a report of kind `report` and settle it under the consent (the old `cig report <run> --send`).
        #[arg(long)]
        queue: bool,
    },
    /// The humidor: every version of cig kept for pinned scripts and old journals; list, add, remove, prune.
    Versions {
        #[command(subcommand)]
        command: Option<versions::VersionsCommand>,
    },
    /// Write the version a script was written for into its header (`# cig 1.2`), so a newer cig hands it to that version.
    Pin {
        /// The script to pin.
        file: PathBuf,
        /// The constraint to write: 1.2 (any 1.2.x), 1.2.0 (exactly), >=1.2.0; default the installed major.minor.
        #[arg(long, value_name = "CONSTRAINT")]
        to: Option<String>,
    },
    /// Pack a run's record, the tin objects it needs and its compensations into one file, for `cig unburn` on another machine.
    Parcel {
        /// The run id, or a unique prefix of it.
        id: String,
        /// Write here instead of ./<run>.cigparcel.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Carry the tin's seal key inside the parcel too, so a sealed run restores on a machine with no key of its own. The parcel is then a secret: anyone with the file can read its sealed objects.
        #[arg(long)]
        with_key: bool,
    },
    /// Import a parcel: every file checked against its manifest, the pack's roots mapped to where they are here.
    Unparcel {
        /// The .cigparcel file.
        file: PathBuf,
        /// Where a root of the pack lives here: name=path (the name is the root's last component; --show lists them).
        #[arg(long, value_name = "NAME=PATH")]
        root: Vec<String>,
        /// The run's working directory here, when it cannot be told from the roots.
        #[arg(long)]
        cwd: Option<PathBuf>,
        /// Import even the sealed objects this machine's key cannot open.
        #[arg(long)]
        allow_sealed_missing: bool,
        /// A parcel written with --with-key carries its own sealing key: accept it and re-seal under this machine's key on the way in. Without this flag, such a parcel is refused.
        #[arg(long)]
        accept_key: bool,
        /// Only list what the parcel holds and the roots to map.
        #[arg(long)]
        show: bool,
        /// Refuse a parcel without a pass beside it that holds here (its maker trusted for parcels).
        #[arg(long)]
        require_pass: bool,
    },
    /// The layers hops kept rather than applied: list, apply (as a new run), discard.
    Box {
        #[command(subcommand)]
        command: Option<boxcmd::BoxCommand>,
    },
    /// The forwarder inside a boxed hop's network namespace (started by cig itself).
    #[command(hide = true, name = "internal-forward")]
    InternalForward { sock: std::path::PathBuf, port: u16 },
    /// Passes: what was already checked, for exactly which inputs; list, show, verify, narrow, revoke, export, import.
    Pass {
        #[command(subcommand)]
        command: Option<pass::PassCommand>,
    },
    /// cig-cherry: a script's planned loops as native code, compiled once and kept in the tin for every later run; warm.
    Cherry {
        #[command(subcommand)]
        command: cherry::CherryCommand,
    },
    /// The tin: the before-bytes of files hops may change; du, verify, gc.
    Tin {
        #[command(subcommand)]
        command: Option<tin::TinCommand>,
    },
    /// Update cig: a stub for `ciginstaller update` (updates come by carton).
    Update {
        /// Only report whether a newer release exists.
        #[arg(long)]
        check: bool,
        /// Explained: a downgrade is `ciginstaller update --to <older carton>`.
        #[arg(long)]
        allow_downgrade: bool,
        /// Explained: updates come by carton, `ciginstaller carton list` then `ciginstaller update --to <carton>`.
        #[arg(long, value_name = "VERSION")]
        to: Option<String>,
    },
}

#[derive(Args)]
pub struct BenchArgs {
    /// The manifest to read, as `cig bench bench/bench.toml`; default `bench/bench.toml`. `cig bench history [CASE]` reads a case's nightly history instead.
    #[arg(value_name = "MANIFEST", conflicts_with = "manifest", num_args = 0..=2)]
    pub path: Vec<PathBuf>,
    /// The manifest to read (the same as the argument).
    #[arg(long, value_name = "FILE")]
    pub manifest: Option<PathBuf>,
    /// Only cases whose name contains this substring.
    #[arg(long, value_name = "NAME")]
    pub only: Option<String>,
    /// Only cases in this group.
    #[arg(long, value_name = "GROUP")]
    pub group: Option<String>,
    /// Override `[defaults].samples`.
    #[arg(long, value_name = "N")]
    pub samples: Option<usize>,
    /// Override `[defaults].per`.
    #[arg(long, value_name = "N")]
    pub per: Option<usize>,
    /// Override `[defaults].warmup`.
    #[arg(long, value_name = "N")]
    pub warmup: Option<usize>,
    /// A Markdown table instead of the plain one.
    #[arg(long)]
    pub markdown: bool,
    /// Keep this run as the baseline of that name (`.cig-bench/baselines/NAME.json`).
    #[arg(long, value_name = "NAME")]
    pub save: Option<String>,
    /// Compare, interleaved, against a saved baseline, a git ref (built with `[bench].build`), a release version (sha256 checked first) or a binary.
    #[arg(long, value_name = "WHAT")]
    pub against: Option<String>,
    /// Rerun the cases when a file in `[bench].watch` changes: a live table on a terminal, one line per case without one, JSON lines with `--json`. Keys: q, r, space.
    #[arg(long)]
    pub watch: bool,
    /// Show where each case's time went by phase, from the product's own lines on the descriptor CIG_TIMINGS_FD names (an extra, untimed run).
    #[arg(long)]
    pub timings: bool,
    /// Show each case's counters (allocations and bytes, from a cig built with the `bench-stats` feature; says so when it has none).
    #[arg(long)]
    pub stats: bool,
    /// Count each case's syscalls with strace (Linux), the top ten by time, and flag an mmap/munmap thrash.
    #[arg(long)]
    pub syscalls: bool,
    /// A sampling profile of each case as a flamegraph SVG in `.cig-bench/profiles/` (perf; one extra, untimed run). Says `not measured: perf is not available here` where perf is not.
    #[arg(long)]
    pub profile: bool,
    /// Set this run's phases, counters and syscalls against a saved baseline's, most changed first. Save the baseline with `--save NAME --timings --stats --syscalls`.
    #[arg(long, value_name = "BASELINE")]
    pub diff: Option<String>,
    /// Keep the isolated homes and the work folders after the run, and print where they are and how to rerun a case in one.
    #[arg(long)]
    pub keep: bool,
    /// Rerun each case, one invocation at a time under perf (or with its phases), until a run is over p90 x 1.5, and keep that run's profile.
    #[arg(long)]
    pub repeat_until_slow: bool,
    /// Gates that fail the run: correctness, regression (needs --against), disk, start-up, or all. The gates not named are printed and never fail it.
    #[arg(long, value_name = "GATES", value_delimiter = ',')]
    pub gate: Vec<String>,
    /// Run every product's suite (cig, cigo, cigcompile, cigar, ciginstaller) found through the installer's layout, `~/.config/cigscript/bench-family.toml` or `--product`.
    #[arg(long)]
    pub family: bool,
    /// With `--family`: swap one product's binary for an A/B, as `cig@1.16.0` (cig releases are fetched and sha256-checked) or `cigo@./old/cigo`; repeatable.
    #[arg(long, value_name = "PRODUCT@VERSION|PATH")]
    pub with: Vec<String>,
    /// With `--family`: run every suite once per value and print one column each, as `cig=1.16.0,1.18.0` or `cigo=./a,./b`.
    #[arg(long, value_name = "PRODUCT=V1,V2")]
    pub matrix: Option<String>,
    /// With `history`: read this file (`history/<product>.jsonl`) instead of the history branch.
    #[arg(long, value_name = "FILE")]
    pub file: Option<PathBuf>,
    /// With `history`: the branch the nightly workflow appends to (default `bench-history`).
    #[arg(long, value_name = "BRANCH")]
    pub branch: Option<String>,
    /// With `history`: one series of the nightly matrix, a filesystem (`ext4`, `btrfs`, `xfs`, `apfs`, `ntfs`): reads `history/<product>.<series>.jsonl`.
    #[arg(long, value_name = "SERIES")]
    pub series: Option<String>,
    /// With `--family`: where a product's checkout (or bench folder, or manifest) is, as `cigo=~/cig-orchestrator`; repeatable.
    #[arg(long = "product", value_name = "NAME=PATH")]
    pub products: Vec<String>,
}

#[derive(Args)]
pub struct RunArgs {
    /// Script to run.
    pub file: PathBuf,
    /// Simulate every burn and print the plan instead of executing it.
    #[arg(long)]
    pub dry_run: bool,
    /// Leave burns in place if the script fails.
    #[arg(long)]
    pub no_rollback: bool,
    /// Skip the static check before running.
    #[arg(long)]
    pub no_check: bool,
    /// Step budget before "your loop never ends" (E515); 0 disables it (also: CIG_MAX_STEPS).
    #[arg(long, value_name = "N")]
    pub max_steps: Option<u64>,
    /// Compare this cig's plan with the script's last good version before running, fetching that version if needed.
    #[arg(long, conflicts_with = "no_trial")]
    pub trial: bool,
    /// Run here without comparing plans with the last good version.
    #[arg(long)]
    pub no_trial: bool,
    /// Pin this run when it ends, so keep_runs, keep_days and the history budget keep it (the run before a migration or a release).
    #[arg(long)]
    pub pin: bool,
    /// Which engine runs the script: `auto` (the default: the VM; a script of up to 4 KiB is lowered by its own first run, and a longer one starts on the tree-walker and is on the VM by its third), `vm` (lowered now and kept, then on the VM), or `tree` (the tree-walker); also CIG_ENGINE, and `cig config engine` for a default.
    #[arg(long, value_enum, value_name = "ENGINE")]
    pub engine: Option<run::EngineArg>,
    /// Write where the time went (lower, check, run, burn) as JSON lines to descriptor FD, to CIG_TIMINGS_FD, or to stderr (`--timings`, `--timings=9`).
    #[arg(long, value_name = "FD", num_args = 0..=1, require_equals = true, default_missing_value = "")]
    pub timings: Option<String>,
    /// Write allocation counters as JSON lines the same way (needs a build with the `bench-stats` feature; says so when it has none).
    #[arg(long, value_name = "FD", num_args = 0..=1, require_equals = true, default_missing_value = "")]
    pub stats: Option<String>,
    /// `--explain-tiers`: say after the run which engine ran the script, what native code it had and where its warm functions ran. Not an argument clap is told of: [`read_line`] takes it from a command line that names it.
    #[arg(skip)]
    pub explain_tiers: bool,
    /// Arguments passed to the script as `args`.
    #[arg(last = true)]
    pub args: Vec<String>,
    /// What `cig __feedback` asked of the run; no flag of `cig run` sets it.
    #[arg(skip)]
    pub feedback: Option<run::Feedback>,
}

#[derive(Args)]
pub struct LightArgs {
    /// Script that declares the chain.
    pub file: PathBuf,
    /// Name of the chain to light.
    pub chain: String,
    /// Simulate every burn and print the plan instead of executing it.
    #[arg(long)]
    pub dry_run: bool,
    /// Leave burns in place if the chain fails.
    #[arg(long)]
    pub no_rollback: bool,
    /// Skip the static check before running.
    #[arg(long)]
    pub no_check: bool,
    /// Step budget before "your loop never ends" (E515); 0 disables it (also: CIG_MAX_STEPS).
    #[arg(long, value_name = "N")]
    pub max_steps: Option<u64>,
    /// Compare this cig's plan with the script's last good version before running, fetching that version if needed.
    #[arg(long, conflicts_with = "no_trial")]
    pub trial: bool,
    /// Run here without comparing plans with the last good version.
    #[arg(long)]
    pub no_trial: bool,
    /// Which engine runs the script: `auto`, `vm` or `tree` (see `cig run --help`).
    #[arg(long, value_enum, value_name = "ENGINE")]
    pub engine: Option<run::EngineArg>,
    /// Arguments passed to the script as `args`.
    #[arg(last = true)]
    pub args: Vec<String>,
}

/// Every word of the built command tree: the names of the commands, their
/// flags, long and short, and the values of their enumerated options, a
/// word a line, in byte order with no word twice. The crash reporter keeps
/// exactly these words of a command line as they are, with its own built-in
/// words and the configuration's keys (`crate::crash`), and reduces every
/// other word to its shape.
///
/// It is one string and not a list of strings: a list is a table of
/// pointers, and each pointer is one more address for the loader to settle
/// at every start of a position-independent binary. A string costs a start
/// nothing, and a report reads its lines.
///
/// `the_words_a_crash_report_keeps_are_the_built_trees` holds it to the
/// tree: add a flag, a value or a command and it fails, printing the lines
/// to add here and the lines to take out.
///
/// A flag's `true` and `false` are not among them: a built flag offers no
/// values. A report keeps both all the same, as built-in words of the crash
/// reporter's.
pub(crate) const WORDS: &str = "\
--accept-key
--accept-unsigned
--again
--against
--agent
--all
--allow-downgrade
--allow-sealed-missing
--allowed-signers
--apply
--arg
--backend
--background
--binary
--boxed
--branch
--check
--continue
--cwd
--deep
--deny-warnings
--diff
--dry-run
--engine
--explain-tiers
--family
--file
--fix
--for
--force
--forget
--function
--gate
--git
--give-back
--group
--head
--help
--json
--keep
--kept
--kind
--kinds
--label
--last
--layers
--manifest
--markdown
--matrix
--max-steps
--name
--network
--no-check
--no-color
--no-doctor
--no-profile
--no-rollback
--no-trial
--now
--only
--origin
--out
--pack
--per
--pin
--plain
--product
--profile
--prune
--pruned
--purge
--queue
--quick
--quiet
--reindex
--repeat-until-slow
--repo
--require-pass
--root
--running
--samples
--save
--schema
--seal-key-fd
--sealed-orphans
--send
--series
--show
--since
--statcache
--stats
--steps
--syscalls
--timings
--to
--trial
--try
--unpin
--unsealed
--unset
--verbose
--verify
--version
--warmup
--watch
--with
--with-key
--yes
-V
-h
-o
-y
__budget
__crash
__doctor
__feedback
__lower
__warm
add
announce-fixed
apply
auto
bench
box
chains
check
cherry
cig
config
crash
delete
discard
doctor
du
eval
explain
export
flush
gc
give
head
import
install
internal-forward
keep
key
language
light
list
log
mac
narrow
parcel
pass
pin
prune
rekey
remove
repl
report
report-bundle
reset
revoke
run
runs
send
show
stats
submit
tin
tree
unburn
uninstall
unparcel
update
vault
verify
versions
vm
warm
why";

/// `cig __lower`'s work, in this process: the script's module (or the
/// reason the lowering keeps none) put in the tin under the key `cig run`
/// looks it up by, with the same claim and the same clearing of the
/// first-sighting mark. `cig cherry warm` keeps a script's module with it,
/// so there is one way a module is kept and not two.
pub(crate) fn keep_module(script: &crate::script::ScriptText) {
    let _ = run::lower_read(script);
}

/// Hold the process `child` to `seconds` of its own CPU time
/// ([`run::limit_cpu`]): for the compiler a process starts with nobody
/// waiting.
pub(crate) fn limit_cpu(child: u32, seconds: u64) {
    run::limit_cpu(child, seconds);
}

/// Start a compiler by `start` with `seconds` of its own CPU time
/// ([`run::start_within`]), where a limit cannot be set on a process by its
/// id.
#[cfg(target_os = "macos")]
pub(crate) fn start_within<T>(seconds: u64, start: impl FnOnce() -> T) -> T {
    run::start_within(seconds, start)
}

/// Start a compiler by `start` in a job that holds it to `seconds` of its
/// own processor time ([`run::start_in_job`]), on Windows.
#[cfg(windows)]
pub(crate) fn start_in_job(
    seconds: u64,
    start: impl FnOnce() -> std::io::Result<std::process::Child>,
) -> Result<std::process::Child, NotInJob> {
    run::start_in_job(seconds, start)
}

#[cfg(windows)]
pub(crate) use run::NotInJob;

/// What a process nobody waits for does first ([`run::give_way`]), and how
/// a run starts one ([`run::prepare_detached`]): for the test of a
/// compiler's start on Windows, which is `crate::cherry`'s.
#[cfg(all(test, windows))]
pub(crate) fn give_way() {
    run::give_way();
}

#[cfg(all(test, windows))]
pub(crate) fn prepare_detached(cmd: &mut std::process::Command) {
    run::prepare_detached(cmd);
}

/// What this process was started as on Windows ([`run::started_as`]),
/// the job it is in ([`run::own_job`]), and the wait for it to be in one
/// ([`run::in_its_job_within`]).
#[cfg(all(test, windows))]
pub(crate) fn started_as() -> run::StartedAs {
    run::started_as()
}

#[cfg(all(test, windows))]
pub(crate) fn own_job() -> Result<(u32, u32, i64), String> {
    run::own_job()
}

#[cfg(all(test, windows))]
pub(crate) fn in_its_job_within(most: std::time::Duration) -> bool {
    run::in_its_job_within(most)
}

/// `cig`, from its start to its end: `src/main.rs` is only this.
///
/// The process ends where the work does, on the interpreter's stack
/// ([`leave`]). Where that is a thread's ([`crate::stack`]), an end by the
/// main thread takes that thread's own end and a wait for the main one to be
/// woken, some 30 us of a start.
pub fn process() -> ! {
    leave(enter(|code| leave(code)))
}

/// [`process`] for a binary with something to do when the work is done:
/// the exit code is given back, and ending the process is the caller's.
pub fn entry() -> i32 {
    enter(|code| code)
}

/// How many lists, maps and scopes nobody took apart, into the file that
/// `CIG_INTERNAL_LIVE` names: for a test that holds native code to the VM, whose
/// counts are the same unless one of them loses a value. And how many there were at the
/// most, into the one that `CIG_INTERNAL_MOST` names: native code that lets go of a
/// value too late prints what it should and leaves nothing behind.
#[cfg(feature = "bench-stats")]
pub fn write_what_is_alive() {
    if let Some(path) = std::env::var_os("CIG_INTERNAL_LIVE") {
        let _ = std::fs::write(path, format!("{}\n", crate::drops::alive()));
    }
    if let Some(path) = std::env::var_os("CIG_INTERNAL_MOST") {
        let _ = std::fs::write(path, format!("{}\n", crate::drops::most_alive()));
    }
}

/// End the process with `code`.
///
/// Where cig has its own allocator (its musl builds) the process ends at
/// once. `std::process::exit` runs what C libraries leave for the end, and
/// there the allocator gives back every page it holds, some twenty calls
/// of the system that takes the whole process back a moment later. All
/// that is ever left in this process is what standard output holds. A
/// thread that still shows a child's output may be in a write that never
/// ends, so then the standard library's way is taken, which waits for no
/// thread.
fn leave(code: i32) -> ! {
    #[cfg(cig_counts_itself)]
    write_counts();
    #[cfg(feature = "bench-stats")]
    write_what_is_alive();
    let own_allocator = cfg!(all(target_os = "linux", target_env = "musl"));
    if own_allocator && !crate::stdlib::proc::a_child_is_shown() {
        use std::io::Write as _;
        let _ = std::io::stdout().flush();
        // SAFETY: `_exit` takes a number and does not come back. Nothing
        // in the process counts on being run at its end: cig registers
        // nothing for it, and its files are written when they are written.
        #[cfg(unix)]
        unsafe {
            libc::_exit(code)
        }
    }
    std::process::exit(code)
}

/// A cig that is built to count what it runs (`scripts/build-release.py`)
/// writes its counts here. The runtime that counts would write them from
/// what a C library runs at the end of a process. cig's musl builds and every
/// Rust program on Windows end without that.
#[cfg(cig_counts_itself)]
fn write_counts() {
    unsafe extern "C" {
        fn __llvm_profile_initialize_file();
        fn __llvm_profile_write_file() -> core::ffi::c_int;
        fn __llvm_profile_reset_counters();
    }
    // SAFETY: three functions of the counting runtime, which rustc links into
    // a build that counts and into no other. The first takes the file's name
    // from `LLVM_PROFILE_FILE`, the second adds the counts to that file, and
    // the third sets them to zero, so that a system that does run what a C
    // library kept for the end adds nothing twice.
    unsafe {
        __llvm_profile_initialize_file();
        __llvm_profile_write_file();
        __llvm_profile_reset_counters();
    }
}

/// What `cig` does when it starts: the program appended to this binary
/// runs, when one is there (see [`crate::program`]); anything else is a
/// command. `then` has the exit code first, on the interpreter's stack.
fn enter(then: fn(i32) -> i32) -> i32 {
    crate::timings::mark_entry();
    // The mark itself, not its length (a constant LTO folds): its bytes
    // stay in the binary for cigcompile to read.
    std::hint::black_box(crate::program::RUNTIME_MARK);
    std::hint::black_box(crate::program::STAGES_MARK);
    crate::crash::install_hook();
    let program = crate::program::own();
    if cfg!(windows) && program.is_none() {
        crate::update::cleanup_old();
    }
    // Scripts recurse; give the evaluator a generous stack.
    const STACK: usize = 256 * 1024 * 1024;
    let said = crate::stack::with_room(STACK, move || {
        // Native code is entered only where this stack has room for
        // the calls it may nest.
        crate::vm::stack_starts_here(STACK);
        // Test hook for the crash reporter: `1` panics here, `eval` inside
        // the tree-walker (the VM allows itself no panic, this one
        // included), `after-burn` in the kernel after the first burn,
        // `lower` in the lowering.
        if let Ok(v) = std::env::var("CIG_INTERNAL_PANIC") {
            if !matches!(v.as_str(), "eval" | "after-burn" | "lower") {
                panic!("deliberate test panic (CIG_INTERNAL_PANIC is set)");
            }
        }
        then(match program {
            None => main(),
            Some(Ok(p)) => compiled::main(p),
            Some(Err(why)) => compiled::refuse(&why),
        })
    });
    said.unwrap_or_else(|| {
        after_crash();
        70
    })
}

/// The one flag of `cig run` that clap is not told of ([`read_line`]).
const EXPLAIN_TIERS: &str = "--explain-tiers";

/// What `cig run --help` says of [`EXPLAIN_TIERS`], after clap's own
/// lines ([`help_more`]).
const EXPLAIN_TIERS_HELP: &str = "      --explain-tiers
          After the run, say on standard error which engine ran the script and why, what native code it had (or why it had none), where each warm function ran, and what comes next; with `--json`, as one object, `{\"tiers\": ...}`, on standard output. `cig cherry why` asks the compiler what it makes of the script";

/// A command line read by the declarations: the one place clap is
/// called from, so that the command tree is built and taken apart in
/// one place, as it was before there was [`read_line`]. (Out of line on
/// purpose: a second place that takes a tree apart moved what the
/// compiler made of the first, counted at 590 instructions a start.)
#[inline(never)]
fn by_the_declarations(args: Vec<std::ffi::OsString>) -> Result<Cli, clap::Error> {
    Cli::try_parse_from(args)
}

/// A command line, read: `first` is the line, and `again` gives it once
/// more. A plain `cig run` is read by hand ([`line::plain_run`]), a run's
/// question too ([`line::a_question`]), and any other line by the
/// declarations.
///
/// `cig run --explain-tiers` is not an argument clap is told of. An
/// argument costs every `cig run` its building, its default and its
/// place in what was matched, whether or not it is given (some
/// thousands of instructions, where a start of `hello` is a million),
/// and this one is for the rare run somebody asks about. So a line is
/// read by the declarations alone, as before there was the flag, and
/// one clap takes that way has paid nothing for it. Only where clap
/// refuses the line is it looked through for the flag, up to a `--`
/// (after which a word is the script's own): where the flag is there,
/// the line is read once more without it, and the run it names is told.
/// The flag is `run`'s: with any other command it is refused. A line
/// without the flag is refused as clap refused it.
fn read_line(
    first: Vec<std::ffi::OsString>,
    again: impl Fn() -> Vec<std::ffi::OsString>,
) -> Result<Cli, clap::Error> {
    if let Some(cli) = line::plain_run(&first).or_else(|| line::a_question(&first)) {
        return Ok(cli);
    }
    let refused = match by_the_declarations(first) {
        Ok(cli) => return Ok(cli),
        Err(refused) => refused,
    };
    let line = again();
    let own = line.iter().take_while(|word| *word != "--");
    let Some(at) = own.into_iter().position(|word| word == EXPLAIN_TIERS) else {
        return Err(refused);
    };
    let without = line.into_iter().enumerate();
    let without = without.filter(|(i, _)| *i != at).map(|(_, word)| word);
    let mut cli = by_the_declarations(without.collect())?;
    match &mut cli.command {
        Command::Run(run) => {
            run.explain_tiers = true;
            Ok(cli)
        }
        _ => Err(clap::Error::raw(
            clap::error::ErrorKind::UnknownArgument,
            "`--explain-tiers` is a flag of `cig run`, which says after a run which engine ran the script and what native code it had\n",
        )),
    }
}

/// What is said after clap's own help where the help is `cig run`'s:
/// the flag clap is not told of.
fn help_more(answer: &clap::Error) -> Option<&'static str> {
    let helps = matches!(
        answer.kind(),
        clap::error::ErrorKind::DisplayHelp
            | clap::error::ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
    );
    (helps && answer.to_string().contains("Usage: cig run ")).then_some(EXPLAIN_TIERS_HELP)
}

pub fn main() -> i32 {
    // The words a crash report may keep: a constant, nothing is made.
    crate::crash::know_listed_words(WORDS);
    let line = || std::env::args_os().collect();
    let cli = match read_line(line(), line) {
        Ok(cli) => cli,
        Err(e) => {
            // --help and --version are answers, not errors. A malformed
            // invocation is a usage problem and exits like one (3), not
            // with the parser's own 2, which here means a script that
            // failed to parse or check.
            let code = if e.use_stderr() {
                exit::USAGE
            } else {
                exit::OK
            };
            let _ = e.print();
            if let Some(more) = help_more(&e) {
                outln!("{more}");
            }
            return code;
        }
    };
    let color = !cli.no_color && std::env::var_os("NO_COLOR").is_none() && stderr_is_tty();
    let ctx = Ctx {
        json: cli.json,
        color,
        doctor: !cli.no_doctor && crate::doctor::enabled_by_env(),
        plain: cli.plain || plain_by_env(),
    };
    // A pinned script is lit by the cig it asks for, whatever is installed.
    // The script of a command a pin governs is read here, once: the text
    // its pin is read from is the text the command then works on.
    let pinned_file = match &cli.command {
        Command::Run(a) => Some((
            a.file.clone(),
            if a.dry_run { "dry run" } else { "run" },
            a.engine,
        )),
        Command::Light(a) => Some((a.file.clone(), "light", a.engine)),
        Command::Check { file, .. } => Some((file.clone(), "check", None)),
        Command::Chains { file } => Some((file.clone(), "chains", None)),
        _ => None,
    };
    let mut script = None;
    if let Some((file, verb, engine)) = pinned_file {
        let read = match run::read_script(&ctx, &file) {
            Ok(read) => read,
            Err(code) => return code,
        };
        let engine = engine.map(run::EngineArg::as_str);
        if let Some(code) = pin::dispatch_if_pinned(&ctx, &read, verb, engine) {
            return code;
        }
        script = Some(read);
    }
    // After a pinned script went to its own cig, which reads the
    // descriptor itself; before anything asks for the key.
    if let Some(fd) = cli.seal_key_fd {
        if let Some(code) = take_key_fd(&ctx, fd) {
            return code;
        }
    }
    // Not after the commands that just tried a send themselves: a second
    // try in the same breath would only spend a retry.
    let flush_after = !matches!(
        cli.command,
        Command::Crash { .. }
            | Command::InternalCrash { .. }
            | Command::InternalBudget
            | Command::InternalLower { .. }
            | Command::Cherry {
                command: cherry::CherryCommand::InternalWarm { .. }
            }
            | Command::ReportBundle { queue: true, .. }
    );
    let code = dispatch(ctx, cli.command, script);
    // What the ashtray holds goes in the background, after the work: a run
    // never waits on the network.
    if flush_after {
        crate::ashtray::spawn_flush(&crate::config::Config::load());
    }
    code
}

/// `--seal-key-fd N`: the key read from the descriptor, or a usage error.
fn take_key_fd(ctx: &Ctx, fd: i32) -> Option<i32> {
    let e = crate::burn::seal::take_key_from_fd(fd).err()?;
    let d = crate::diagnostics::usage(format!("--seal-key-fd {fd}: {e}"))
        .with_hint("hand the key over as cig --seal-key-fd 3 run s.cig 3<key.hex, or name a key file with CIG_SEAL_KEY_FILE");
    run::report(ctx, &d, None, None);
    Some(exit::USAGE)
}

/// Run `command`. `script` is what [`main`] read for a command a pin
/// governs (`run`, `light`, `check`, `chains`), and `None` for any other.
fn dispatch(ctx: Ctx, command: Command, script: Option<crate::script::ScriptText>) -> i32 {
    // The command's script, taken from `main`: it can be asked for once,
    // and it reads only where `main` did not.
    let script_of = |file: &std::path::Path| match script {
        Some(read) => Ok(read),
        None => run::read_script(&ctx, file),
    };
    match command {
        Command::Run(args) => match script_of(&args.file) {
            Ok(script) => run::run(&ctx, args, None, script),
            Err(code) => code,
        },
        Command::Bench(a) if a.path.first().is_some_and(|p| p.as_os_str() == "history") => {
            if a.path.len() > 2 {
                eprintln!(
                    "{} `cig bench history` takes one case name",
                    ctx.red("error[E800 usage]:")
                );
                return exit::USAGE;
            }
            bench::history(
                &ctx,
                a.path.get(1).and_then(|p| p.to_str()),
                a.manifest,
                a.file,
                a.branch,
                a.series,
            )
        }
        Command::Bench(a) if a.path.len() > 1 => {
            eprintln!(
                "{} `cig bench` takes one manifest",
                ctx.red("error[E800 usage]:")
            );
            exit::USAGE
        }
        Command::Bench(a) => bench::bench(
            &ctx,
            bench::Opts {
                manifest: a.path.into_iter().next().or(a.manifest),
                only: a.only,
                group: a.group,
                samples: a.samples,
                per: a.per,
                warmup: a.warmup,
                markdown: a.markdown,
                save: a.save,
                against: a.against,
                watch: a.watch,
                timings: a.timings,
                stats: a.stats,
                syscalls: a.syscalls,
                profile: a.profile,
                diff: a.diff,
                keep: a.keep,
                repeat_until_slow: a.repeat_until_slow,
                gate: a.gate,
                family: a.family,
                with: a.with,
                matrix: a.matrix,
                products: a.products,
            },
        ),
        Command::Light(a) => match script_of(&a.file) {
            Ok(script) => run::run(
                &ctx,
                RunArgs {
                    file: a.file,
                    dry_run: a.dry_run,
                    no_rollback: a.no_rollback,
                    no_check: a.no_check,
                    max_steps: a.max_steps,
                    trial: a.trial,
                    no_trial: a.no_trial,
                    pin: false,
                    engine: a.engine,
                    timings: None,
                    stats: None,
                    explain_tiers: false,
                    args: a.args,
                    feedback: None,
                },
                Some(a.chain),
                script,
            ),
            Err(code) => code,
        },
        Command::Chains { file } => match script_of(&file) {
            Ok(script) => chains::chains(&ctx, &script),
            Err(code) => code,
        },
        Command::Check {
            file,
            deny_warnings,
        } => match script_of(&file) {
            Ok(script) => run::check(&ctx, &script, deny_warnings),
            Err(code) => code,
        },
        Command::Eval { code } => run::eval(&ctx, &code),
        Command::Repl => repl::repl(&ctx),
        Command::Runs {
            id,
            target,
            prune,
            verify,
            deep,
            forget,
            pin,
            all,
            unpin,
            pruned,
            reindex,
        } => match (pin, unpin) {
            _ if pruned => runs::pruned(&ctx),
            _ if reindex => runs::reindex(&ctx),
            _ if id.as_deref() == Some("adopt") => runs::adopt(&ctx, target.as_deref()),
            _ if matches!(id.as_deref(), Some("pin" | "unpin")) && target.is_some() => runs::pin(
                &ctx,
                &target.unwrap_or_default(),
                id.as_deref() == Some("pin"),
            ),
            (Some(id), _) => runs::pin(&ctx, &id, true),
            (None, Some(id)) => runs::pin(&ctx, &id, false),
            _ => runs::runs(&ctx, id, prune, verify, deep, forget, all),
        },
        Command::Unburn {
            id,
            dry_run,
            force,
            give_back,
            accept_unsigned,
            last,
            since,
            to,
            pack,
            resume,
            yes,
        } => {
            let how = match (id, last, since, to, resume) {
                (Some(id), ..) if give_back => return runs::give_back(&ctx, &id, dry_run, force),
                (Some(id), ..) => return runs::unburn(&ctx, &id, dry_run, force, accept_unsigned),
                (None, Some(n), ..) => runs::Stretch::Last(n),
                (None, None, Some(age), ..) => match runs::parse_age(&age) {
                    Some(d) => runs::Stretch::Since(d),
                    None => {
                        let d = crate::diagnostics::usage(format!("`--since {age}` is not an age"))
                            .code("E800")
                            .with_hint("a number and a unit: 90s, 30m, 2h, 3d or 1w");
                        run::report(&ctx, &d, None, None);
                        return exit::USAGE;
                    }
                },
                (None, None, None, Some(to), _) => runs::Stretch::To(to),
                _ => runs::Stretch::Continue,
            };
            runs::unburn_stretch(
                &ctx,
                how,
                pack.as_deref(),
                runs::StretchOpts {
                    dry_run,
                    force,
                    accept_unsigned,
                    yes,
                    only_program: None,
                },
            )
        }
        Command::Doctor { fix, run } => match run {
            Some(id) => doctor::rediagnose(&ctx, &id),
            None => update::doctor_stub(&ctx, fix),
        },
        Command::InternalDoctor { fix } => doctor::product_doctor(&ctx, fix),
        Command::Uninstall { args } => update::uninstall_stub(&ctx, &args),
        Command::Language => language::language(&ctx),
        Command::Explain {
            code,
            schema,
            layers,
        } => match layers {
            Some(place) => explain::layers(&ctx, &place),
            None => explain::explain(&ctx, code, schema),
        },
        Command::Config { key, value, unset } => config::config(&ctx, key, value, unset),
        Command::Crash { command } => crash::crash_stub(&ctx, command),
        Command::InternalCrash { command } => crash::crash(&ctx, command),
        Command::InternalBudget => {
            runs::budget_pass();
            exit::OK
        }
        Command::InternalLower { file, background } => run::internal_lower(&file, background),
        Command::InternalFeedback {
            function,
            kept: true,
            run: args,
            ..
        } => kept::kept(&ctx, &args.file, function),
        Command::InternalFeedback {
            steps,
            function,
            profile,
            kept: false,
            run: args,
        } => run::internal_feedback(&ctx, args, steps, function, profile),
        Command::Report { id, out, send } => report::report(&ctx, id.as_deref(), out, send),
        Command::ReportBundle { id, out, queue } => report::bundle_cmd(&ctx, &id, out, queue),
        Command::Update {
            check,
            allow_downgrade,
            to,
        } => update::update(&ctx, check, allow_downgrade, to),
        Command::Versions { command } => versions::versions(&ctx, command),
        Command::Pin { file, to } => pin::pin_cmd(&ctx, &file, to),
        Command::Box { command } => boxcmd::box_cmd(&ctx, command),
        Command::InternalForward { sock, port } => forward::forward(&sock, port),
        Command::Pass { command } => pass::pass_cmd(&ctx, command),
        Command::Cherry { command } => cherry::cherry_cmd(&ctx, command),
        Command::Tin { command } => tin::tin_cmd(&ctx, command),
        Command::Parcel { id, out, with_key } => parcel::parcel(&ctx, &id, out, with_key),
        Command::Unparcel {
            file,
            root,
            cwd,
            allow_sealed_missing,
            accept_key,
            show,
            require_pass,
        } => parcel::unparcel(
            &ctx,
            &file,
            root,
            cwd,
            allow_sealed_missing,
            accept_key,
            show,
            require_pass,
        ),
    }
}

/// Runs after the interpreter panicked.
pub fn after_crash() {
    let ctx = Ctx {
        json: false,
        color: std::env::var_os("NO_COLOR").is_none() && stderr_is_tty(),
        doctor: false,
        plain: plain_by_env(),
    };
    crash::after_crash(&ctx);
}

/// `CIG_PLAIN=1` (or anything but 0/false/off) selects plain mode.
pub fn plain_by_env() -> bool {
    match std::env::var("CIG_PLAIN") {
        Ok(v) => !matches!(v.as_str(), "" | "0" | "false" | "off"),
        Err(_) => false,
    }
}

#[derive(Clone, Copy)]
pub struct Ctx {
    pub json: bool,
    pub color: bool,
    /// Run doctor's automatic diagnosis when a diagnostic is reported.
    pub doctor: bool,
    /// Plain mode: the same information without the catchphrases.
    pub plain: bool,
}

impl Ctx {
    pub fn red(&self, s: &str) -> String {
        self.paint("31", s)
    }
    pub fn green(&self, s: &str) -> String {
        self.paint("32", s)
    }
    pub fn yellow(&self, s: &str) -> String {
        self.paint("33", s)
    }
    pub fn dim(&self, s: &str) -> String {
        self.paint("2", s)
    }
    pub fn bold(&self, s: &str) -> String {
        self.paint("1", s)
    }
    fn paint(&self, code: &str, s: &str) -> String {
        if self.color {
            format!("\x1b[{code}m{s}\x1b[0m")
        } else {
            s.to_string()
        }
    }
}

fn stderr_is_tty() -> bool {
    use std::io::IsTerminal;
    std::io::stderr().is_terminal()
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    /// An argument a command declares: not a global flag handed down to
    /// it, and not the help or version flag a built command is given.
    fn declared(a: &clap::Arg) -> bool {
        !a.is_global_set() && !matches!(a.get_id().as_str(), "help" | "version")
    }

    /// The whole command tree, every command built.
    fn built() -> clap::Command {
        let mut tree = Cli::command();
        tree.build();
        tree
    }

    /// Every command under `cmd`, by its path.
    fn paths<'a>(cmd: &'a clap::Command, at: &str, out: &mut Vec<(String, &'a clap::Command)>) {
        for sub in cmd.get_subcommands() {
            let path = format!("{at} {}", sub.get_name());
            out.push((path.trim_start().to_string(), sub));
            paths(sub, &path, out);
        }
    }

    /// Every word `cmd` and the commands under it say: names, aliases,
    /// flags and the values of enumerated options.
    fn words_of(cmd: &clap::Command, out: &mut Vec<String>) {
        out.push(cmd.get_name().to_string());
        out.extend(cmd.get_all_aliases().map(str::to_string));
        for a in cmd.get_arguments() {
            if let Some(l) = a.get_long() {
                out.push(format!("--{l}"));
            }
            if let Some(s) = a.get_short() {
                out.push(format!("-{s}"));
            }
            for pv in a.get_possible_values() {
                out.push(pv.get_name().to_string());
            }
        }
        for sub in cmd.get_subcommands() {
            words_of(sub, out);
        }
    }

    #[test]
    fn the_words_a_crash_report_keeps_are_the_built_trees() {
        // The tree is built first: an unbuilt one holds the top level's
        // names alone.
        let mut tree = Vec::new();
        words_of(&built(), &mut tree);
        // And the one flag clap is not told of (`read_line`).
        tree.push(EXPLAIN_TIERS.to_string());
        tree.sort_unstable();
        tree.dedup();
        let listed: Vec<&str> = WORDS.lines().collect();
        let add: Vec<&str> = tree
            .iter()
            .map(String::as_str)
            .filter(|w| !listed.contains(w))
            .collect();
        let remove: Vec<&str> = listed
            .iter()
            .copied()
            .filter(|w| !tree.iter().any(|t| t == w))
            .collect();
        assert!(
            add.is_empty() && remove.is_empty(),
            "`WORDS` (src/cli/mod.rs) is not the built command tree's words.\nAdd these lines, each where byte order puts it:\n{}\nTake these lines out:\n{}\n",
            add.join("\n"),
            remove.join("\n")
        );
        // A word a line, in byte order, none twice, nothing else.
        assert_eq!(
            listed, tree,
            "`WORDS` holds the tree's words out of order, or one twice"
        );
        assert_eq!(WORDS, tree.join("\n"), "`WORDS` is not one word a line");
        // A flag of `cig run`, flags of commands one and two levels down,
        // the names of commands two levels down, an enumerated value, a
        // hidden command and its own three flags, a global flag. (No
        // command has an alias.)
        for word in [
            "run",
            "--max-steps",
            "--allowed-signers",
            "--sealed-orphans",
            "--purge",
            "key",
            "export",
            "announce-fixed",
            "vm",
            "tree",
            "__lower",
            "__warm",
            "--background",
            "--running",
            "--again",
            "--try",
            "__feedback",
            "--steps",
            "--function",
            "--profile",
            "--kept",
            "--seal-key-fd",
            "cherry",
            "warm",
            "--verbose",
            "--no-profile",
            "--explain-tiers",
            "why",
        ] {
            assert!(listed.contains(&word), "{word} is not found");
        }
        for word in ["true", "false", "AcmeCorp", "--max-step", ""] {
            assert!(!listed.contains(&word), "{word:?} is found");
        }
    }

    #[test]
    fn a_start_builds_no_commands_arguments_but_its_own() {
        // As a start has it: every command is there by name, with its
        // description, and none has an argument or a subcommand yet. So a
        // command costs a start its name, however many arguments it takes.
        let tree = Cli::command();
        let mut names = Vec::new();
        for sub in tree.get_subcommands() {
            let arguments = sub.get_arguments().count();
            assert_eq!(arguments, 0, "{} has arguments at start", sub.get_name());
            assert_eq!(sub.get_subcommands().count(), 0, "{}", sub.get_name());
            assert!(sub.get_about().is_some(), "{}", sub.get_name());
            names.push(sub.get_name().to_string());
        }
        assert!(names.len() > 30, "{names:?}");
        // What a command says of itself is the same before it is built and
        // after: clap applies an `Args` struct's own description when the
        // command is built, over the variant's, so a doc comment on such a
        // struct would change that command's `--help` and nothing else.
        let said = |cmd: &clap::Command| {
            let text = |s: Option<&clap::builder::StyledStr>| s.map(ToString::to_string);
            (text(cmd.get_about()), text(cmd.get_long_about()))
        };
        let after = built();
        for sub in tree.get_subcommands() {
            let name = sub.get_name();
            let then = after.find_subcommand(name).expect(name);
            assert_eq!(
                said(sub),
                said(then),
                "{name} says another thing once built"
            );
        }
        // The same of every other enum of commands: one that lost its
        // `defer` would build its commands' arguments when its parent is.
        fn deferred<S: clap::Subcommand>(of: &str) {
            let held = S::augment_subcommands(clap::Command::new("held"));
            assert!(held.get_subcommands().count() > 0, "{of}");
            for sub in held.get_subcommands() {
                let arguments = sub.get_arguments().count();
                assert_eq!(arguments, 0, "{of} {} has arguments", sub.get_name());
                assert_eq!(sub.get_subcommands().count(), 0, "{of} {}", sub.get_name());
            }
        }
        deferred::<crash::CrashCommand>("crash");
        deferred::<versions::VersionsCommand>("versions");
        deferred::<boxcmd::BoxCommand>("box");
        deferred::<cherry::CherryCommand>("cherry");
        deferred::<pass::PassCommand>("pass");
        deferred::<tin::TinCommand>("tin");
        deferred::<tin::KeyCommand>("tin key");
        deferred::<vault_admin::VaultCommand>("tin vault");
        // Built, every command has what it declares.
        let tree = built();
        let mut all = Vec::new();
        paths(&tree, "", &mut all);
        let own = |path: &str| -> Vec<String> {
            let (_, cmd) = all.iter().find(|(p, _)| p == path).expect(path);
            let declared = cmd.get_arguments().filter(|a| declared(a));
            declared.map(|a| a.get_id().to_string()).collect()
        };
        // (`--explain-tiers` is not among them: clap is not told of it.)
        assert_eq!(own("run").len(), 12, "{:?}", own("run"));
        assert!(own("run").contains(&"max_steps".to_string()));
        assert_eq!(own("check"), ["file", "deny_warnings"]);
        assert_eq!(own("__lower"), ["file", "background"]);
        assert_eq!(
            own("cherry __warm"),
            ["file", "background", "running", "again", "tries"]
        );
        let feedback = own("__feedback");
        assert_eq!(feedback.len(), 4 + own("run").len(), "{feedback:?}");
        assert_eq!(
            feedback[..5],
            ["steps", "function", "profile", "kept", "file"],
            "{feedback:?}"
        );
        assert_eq!(own("crash delete"), ["id", "all"]);
        assert_eq!(own("tin key export"), ["out"]);
        assert_eq!(own("tin vault uninstall"), ["purge", "yes", "dry_run"]);
        assert_eq!(own("box apply"), ["run", "seq"]);
        assert_eq!(
            own("cherry warm"),
            ["file", "verbose", "profile", "no_profile", "backend"]
        );
        assert_eq!(own("cherry why"), ["file"]);
        // Every name a start has is a built command, and the built tree
        // has the commands under them besides.
        for name in &names {
            assert!(all.iter().any(|(path, _)| path == name), "{name}");
        }
        assert!(all.len() > names.len() + 25, "{} commands", all.len());
    }

    #[test]
    fn the_whole_command_tree_is_well_formed() {
        // With arguments deferred, clap looks at a command's declaration
        // when that command is first built: here, for all of them.
        Cli::command().debug_assert();
    }

    /// What `read_line` makes of `cig` and `words`.
    fn parsed(words: &[&str]) -> Result<Cli, clap::Error> {
        let line = || -> Vec<std::ffi::OsString> {
            let line = std::iter::once("cig").chain(words.iter().copied());
            line.map(std::ffi::OsString::from).collect()
        };
        read_line(line(), line)
    }

    /// The run a command line asks for.
    fn run_of(words: &[&str]) -> RunArgs {
        match parsed(words).map(|cli| cli.command) {
            Ok(Command::Run(run)) => run,
            Ok(_) => panic!("{words:?} is another command"),
            Err(e) => panic!("{words:?}: {e}"),
        }
    }

    #[test]
    fn explain_tiers_is_runs_flag_and_costs_a_line_without_it_no_argument() {
        // Without it: what clap reads from the declarations alone.
        let plain = run_of(&["run", "s.cig"]);
        assert!(!plain.explain_tiers);
        assert_eq!(plain.file, PathBuf::from("s.cig"));
        // With it, wherever `run` takes a flag, and with the global
        // flags and `run`'s own around it.
        for words in [
            &["run", "--explain-tiers", "s.cig"][..],
            &["run", "s.cig", "--explain-tiers"],
            &[
                "--json",
                "run",
                "--explain-tiers",
                "--engine",
                "vm",
                "s.cig",
            ],
            &[
                "run",
                "--dry-run",
                "s.cig",
                "--explain-tiers",
                "--",
                "a",
                "b",
            ],
        ] {
            let run = run_of(words);
            assert!(run.explain_tiers, "{words:?}");
            assert_eq!(run.file, PathBuf::from("s.cig"), "{words:?}");
        }
        let all = run_of(&[
            "run",
            "--dry-run",
            "s.cig",
            "--explain-tiers",
            "--",
            "a",
            "b",
        ]);
        assert!(all.dry_run);
        assert_eq!(all.args, ["a", "b"]);
        let engine = run_of(&[
            "--json",
            "run",
            "--explain-tiers",
            "--engine",
            "vm",
            "s.cig",
        ]);
        assert_eq!(engine.engine, Some(run::EngineArg::Vm));
        // After `--` it is the script's own word.
        let own = run_of(&["run", "s.cig", "--", "--explain-tiers", "-h"]);
        assert!(!own.explain_tiers);
        assert_eq!(own.args, ["--explain-tiers", "-h"]);
        // It is no other command's.
        for words in [
            &["check", "--explain-tiers", "s.cig"][..],
            &["light", "--explain-tiers", "s.cig", "build"],
            &["__feedback", "--explain-tiers", "s.cig"],
        ] {
            let refused = parsed(words)
                .err()
                .unwrap_or_else(|| panic!("{words:?} is taken"));
            assert!(refused.use_stderr(), "{words:?}");
            assert_eq!(
                refused.kind(),
                clap::error::ErrorKind::UnknownArgument,
                "{words:?}"
            );
        }
        // It takes no value, and a line that names it twice, or that is
        // wrong without it, is refused as clap refuses it.
        for words in [
            &["run", "--explain-tiers=yes", "s.cig"][..],
            &["run", "--explain-tier", "s.cig"],
            &["run", "--explain-tiers", "--explain-tiers", "s.cig"],
            &["run", "--explain-tiers", "--no-such-flag", "s.cig"],
        ] {
            let refused = parsed(words)
                .err()
                .unwrap_or_else(|| panic!("{words:?} is taken"));
            assert_eq!(
                refused.kind(),
                clap::error::ErrorKind::UnknownArgument,
                "{words:?}"
            );
            assert!(
                !refused.to_string().contains("is a flag of `cig run`"),
                "{words:?}"
            );
        }
        // After `--` it is never looked for: a line that is wrong
        // otherwise is refused as clap refuses it, whatever follows.
        let after = parsed(&["eval", "1", "--", "--explain-tiers"]);
        let after = after.err().expect("eval takes one word");
        assert!(
            !after.to_string().contains("is a flag of `cig run`"),
            "{after}"
        );
        // With another command it is said whose it is.
        let others = parsed(&["check", "--explain-tiers", "s.cig"])
            .err()
            .expect("refused");
        assert!(
            others
                .to_string()
                .contains("`--explain-tiers` is a flag of `cig run`"),
            "{others}"
        );
        // `run`'s help has it after clap's own lines, and no other help.
        for words in [&["run", "--help"][..], &["run", "-h"]] {
            let help = parsed(words).err().expect("help is an answer");
            assert!(!help.use_stderr());
            let more = help_more(&help).expect("run's help says the flag");
            assert!(more.starts_with("      --explain-tiers\n          After the run, say on standard error which engine ran the script"), "{more}");
        }
        for words in [
            &["--help"][..],
            &["check", "--help"],
            &["cherry", "why", "--help"],
            &["run"],
        ] {
            let answer = parsed(words).err().expect("an answer or a refusal");
            assert_eq!(help_more(&answer), None, "{words:?}");
        }
        // The help of `cherry why` is clap's own.
        let why = parsed(&["cherry", "why", "--help"]).err().expect("help");
        assert!(
            why.to_string()
                .contains("Ask cig-cherry what it makes of the profile a script's runs kept"),
            "{why}"
        );
    }
}
