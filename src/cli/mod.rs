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
mod compiled;
mod config;
mod crash;
mod doctor;
mod explain;
mod forward;
mod language;
mod parcel;
mod pass;
mod pin;
mod repl;
mod report;
mod run;
mod runs;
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
    /// Lower a script to a module and keep it in the tin, so the next `cig run --engine auto` on the same script starts on the VM (what `--engine auto` leaves behind after a first run; cig-script#259).
    #[command(hide = true, name = "__lower")]
    InternalLower {
        /// The script to lower.
        file: PathBuf,
    },
    /// Run a script on this cig's VM with a recording open from its first instruction, then print what each function's sites saw (decision 0003: what cig-cherry would read). Never trialed and never handed to another cig; `--engine` other than `vm` and `--trial` are refused. The text is not a public format.
    // Its entry here takes whatever follows and no more: every `cig` builds
    // this tree, and the command's own arguments (`FeedbackArgs`, all of
    // `cig run`'s among them) are built and read only when it is the command
    // being run (`read_feedback_line`), its `--help` included.
    #[command(
        hide = true,
        name = "__feedback",
        disable_help_flag = true,
        arg = clap::Arg::new("args")
            .num_args(0..)
            .trailing_var_arg(true)
            .allow_hyphen_values(true)
            .value_parser(clap::value_parser!(std::ffi::OsString))
    )]
    InternalFeedback {
        /// The command's line as `read_feedback_line` read it.
        #[arg(skip)]
        line: Option<Box<FeedbackArgs>>,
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
    /// Which engine runs the script: `auto` (the default: the VM when a module is kept for this script, else the tree-walker with the lowering left to a subprocess for the next run), `vm` (lowered now and kept, then on the VM), or `tree` (the tree-walker); also CIG_ENGINE, and `cig config engine` for a default.
    #[arg(long, value_enum, value_name = "ENGINE")]
    pub engine: Option<run::EngineArg>,
    /// Write where the time went (lower, check, run, burn) as JSON lines to descriptor FD, to CIG_TIMINGS_FD, or to stderr (`--timings`, `--timings=9`).
    #[arg(long, value_name = "FD", num_args = 0..=1, require_equals = true, default_missing_value = "")]
    pub timings: Option<String>,
    /// Write allocation counters as JSON lines the same way (needs a build with the `bench-stats` feature; says so when it has none).
    #[arg(long, value_name = "FD", num_args = 0..=1, require_equals = true, default_missing_value = "")]
    pub stats: Option<String>,
    /// Arguments passed to the script as `args`.
    #[arg(last = true)]
    pub args: Vec<String>,
    /// What `cig __feedback` asked of the run; no flag of `cig run` sets it.
    #[arg(skip)]
    pub feedback: Option<run::Feedback>,
}

/// `cig __feedback`'s own arguments. They are no part of the command tree
/// every `cig` builds: `read_feedback_line` puts them in a tree of its own.
#[derive(Args)]
#[group(skip)]
pub struct FeedbackArgs {
    /// Steps the recording lasts; 0, like no `--steps`, is the whole run.
    #[arg(long, value_name = "N")]
    pub steps: Option<u64>,
    /// Print this function's record alone (0 is the top level).
    #[arg(long, value_name = "I")]
    pub function: Option<usize>,
    #[command(flatten)]
    pub run: RunArgs,
}

/// The global flags, by the names their fields give them: what
/// `read_feedback_line` reads again from the command's whole line.
const GLOBAL_FLAGS: [&str; 4] = ["json", "no_color", "no_doctor", "plain"];
const GLOBAL_SEAL_KEY_FD: &str = "seal_key_fd";

/// Read the line of `cig __feedback` once the command tree has said that is
/// the command: `line` (the process's whole line) is parsed again against
/// that tree with the command's entry replaced by the whole one, and `cli`
/// gets the command's arguments and every global flag as that parse found
/// them, wherever on the line they stand. For any other command nothing is
/// read and nothing changes.
///
/// The entry in the tree is one argument that takes the rest of the line, so
/// no command pays for this one's arguments; this second tree is built on
/// this path alone. What the command accepts, refuses and prints for
/// `--help` is this tree's doing, as if the entry had been whole.
fn read_feedback_line(cli: &mut Cli, line: Vec<std::ffi::OsString>) -> Result<(), clap::Error> {
    use clap::{CommandFactory as _, FromArgMatches as _};
    let Command::InternalFeedback { line: read } = &mut cli.command else {
        return Ok(());
    };
    let tree = Cli::command().mut_subcommand("__feedback", |entry| {
        let whole = FeedbackArgs::augment_args(clap::Command::new("__feedback")).hide(true);
        match entry.get_about() {
            Some(about) => whole.about(about.clone()),
            None => whole,
        }
    });
    let matches = tree.try_get_matches_from(line)?;
    let Some(("__feedback", own)) = matches.subcommand() else {
        // The two trees differ in this entry alone, so they name one command.
        return Err(Cli::command().error(
            clap::error::ErrorKind::InvalidSubcommand,
            "this line is not `cig __feedback`'s",
        ));
    };
    let own = FeedbackArgs::from_arg_matches(own)?;
    // Every global flag is read before any is kept: one that cannot be read
    // ends the command here, with nothing of this line taken.
    let [json, no_color, no_doctor, plain] =
        GLOBAL_FLAGS.map(|name| global_of::<bool>(&matches, name));
    let (json, no_color, no_doctor, plain) = (json?, no_color?, no_doctor?, plain?);
    let seal_key_fd = global_of::<i32>(&matches, GLOBAL_SEAL_KEY_FD)?;
    *read = Some(Box::new(own));
    cli.json = json == Some(true);
    cli.no_color = no_color == Some(true);
    cli.no_doctor = no_doctor == Some(true);
    cli.plain = plain == Some(true);
    cli.seal_key_fd = seal_key_fd;
    Ok(())
}

/// The global flag `name` as a line's `matches` hold it: `None` when the
/// line did not give it. A type the flag does not have is an error in every
/// build and never "not given": a run does not go on without a flag it was
/// given, the key descriptor least of all.
///
/// A name the tree does not hold is an error only where clap checks names,
/// which it does in a build with debug assertions and in no other
/// (`verify_arg` in clap's `parser/matches/arg_matches.rs`); without them
/// such a name reads as not given. The names read are the constants above,
/// and `the_feedback_command_reads_every_global_flag_wherever_it_stands`
/// holds them in every build: it compares them with the tree's own global
/// flags, and reads each flag's value through them.
fn global_of<T: Clone + Send + Sync + 'static>(
    matches: &clap::ArgMatches,
    name: &str,
) -> Result<Option<T>, clap::Error> {
    use clap::CommandFactory as _;
    matches
        .try_get_one::<T>(name)
        .map(Option::<&T>::cloned)
        .map_err(|e| {
            Cli::command().error(
                clap::error::ErrorKind::UnknownArgument,
                format!(
                    "`cig __feedback` could not read the global flag `{name}` from its line: {e}"
                ),
            )
        })
}

/// What a line the parser did not take comes to. `--help` and `--version`
/// are answers, not errors. A malformed invocation is a usage problem and
/// exits like one (3), not with the parser's own 2, which here means a
/// script that failed to parse or check.
fn parse_ended(e: &clap::Error) -> i32 {
    let code = if e.use_stderr() {
        exit::USAGE
    } else {
        exit::OK
    };
    let _ = e.print();
    code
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

/// Every word the parser knows (subcommands, aliases, flags, the values of
/// an enumerated option), so a report's command line can keep them and
/// reduce everything else to its shape.
fn known_words(cmd: &clap::Command, out: &mut Vec<String>) {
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
        known_words(sub, out);
    }
}

/// What `cig` does when it starts: the program appended to this binary
/// runs, when one is there (see [`crate::program`]); anything else is a
/// command. `src/main.rs` is only this.
pub fn entry() -> i32 {
    crate::timings::mark_entry();
    // The mark itself, not its length (a constant LTO folds): its bytes
    // stay in the binary for cigcompile to read.
    std::hint::black_box(crate::program::RUNTIME_MARK);
    std::hint::black_box(crate::program::STAGES_MARK);
    crate::crash::install_hook();
    let program = crate::program::own();
    if program.is_none() {
        crate::update::cleanup_old();
    }
    // Scripts recurse; give the evaluator a generous stack.
    const STACK: usize = 256 * 1024 * 1024;
    let handle = std::thread::Builder::new()
        .name("cig".into())
        .stack_size(STACK)
        .spawn(move || {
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
            match program {
                None => main(),
                Some(Ok(p)) => compiled::main(p),
                Some(Err(why)) => compiled::refuse(&why),
            }
        })
        .expect("could not start the interpreter thread");
    match handle.join() {
        Ok(code) => code,
        Err(_) => {
            after_crash();
            70
        }
    }
}

pub fn main() -> i32 {
    {
        use clap::CommandFactory;
        let mut words = Vec::new();
        known_words(&Cli::command(), &mut words);
        crate::crash::know_words(words);
    }
    let mut cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(e) => return parse_ended(&e),
    };
    // `cig __feedback` keeps its arguments out of the tree above: its line
    // is read now, before anything looks at a global flag.
    if matches!(cli.command, Command::InternalFeedback { .. }) {
        if let Err(e) = read_feedback_line(&mut cli, std::env::args_os().collect()) {
            return parse_ended(&e);
        }
    }
    let color = !cli.no_color && std::env::var_os("NO_COLOR").is_none() && stderr_is_tty();
    let ctx = Ctx {
        json: cli.json,
        color,
        doctor: !cli.no_doctor && crate::doctor::enabled_by_env(),
        plain: cli.plain || plain_by_env(),
    };
    // A pinned script is lit by the cig it asks for, whatever is installed.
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
    if let Some((file, verb, engine)) = pinned_file {
        let engine = engine.map(run::EngineArg::as_str);
        if let Some(code) = pin::dispatch_if_pinned(&ctx, &file, verb, engine) {
            return code;
        }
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
            | Command::ReportBundle { queue: true, .. }
    );
    let code = dispatch(ctx, cli.command);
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

fn dispatch(ctx: Ctx, command: Command) -> i32 {
    match command {
        Command::Run(args) => run::run(&ctx, args, None),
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
        Command::Light(a) => run::run(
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
                args: a.args,
                feedback: None,
            },
            Some(a.chain),
        ),
        Command::Chains { file } => chains::chains(&ctx, &file),
        Command::Check {
            file,
            deny_warnings,
        } => run::check(&ctx, &file, deny_warnings),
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
        Command::InternalLower { file } => run::internal_lower(&file),
        Command::InternalFeedback { line: Some(line) } => {
            let FeedbackArgs {
                steps,
                function,
                run: args,
            } = *line;
            run::internal_feedback(&ctx, args, steps, function)
        }
        // `main` reads the line before it dispatches.
        Command::InternalFeedback { line: None } => {
            let d = crate::diagnostics::internal(
                "`cig __feedback` was dispatched with its line unread",
            )
            .code("E900");
            run::report(&ctx, &d, None, None);
            exit::SCRIPT_ERROR
        }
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

/// Runs after the interpreter thread panicked.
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

    /// The most arguments the entry of a hidden command may carry, its
    /// subcommands' counted with its own. The largest today is `__crash`
    /// with nine across its subcommands and `cig run` takes twelve, so the
    /// bound sits between them: one more than the largest has.
    const MOST: usize = 10;

    /// The arguments an entry of the command tree carries: its own and
    /// those of every subcommand under it.
    fn carried(entry: &clap::Command) -> usize {
        entry.get_arguments().count() + entry.get_subcommands().map(carried).sum::<usize>()
    }

    #[test]
    fn a_hidden_commands_entry_in_the_command_tree_stays_small() {
        // Every `cig` builds the whole command tree before it reads its
        // line (twice: once for the words a crash report may keep), so what
        // a hidden command adds to it is paid by every run of every
        // command. A hidden command that takes `cig run`'s arguments reads
        // its own line when it is the command (`read_feedback_line`).
        let tree = Cli::command();
        let hidden: Vec<(&str, usize)> = tree
            .get_subcommands()
            .filter(|sub| sub.is_hide_set())
            .map(|sub| (sub.get_name(), carried(sub)))
            .collect();
        assert!(hidden.iter().any(|(name, _)| *name == "__feedback"));
        assert!(hidden.iter().any(|(name, _)| *name == "__lower"));
        for (name, arguments) in &hidden {
            assert!(
                *arguments <= MOST,
                "{name} carries {arguments} arguments, more than {MOST}: {hidden:?}"
            );
        }
        // The bound has room over the largest of them today, and it is one
        // that a hidden command taking `cig run`'s arguments does not fit
        // under, nor `cig __feedback`'s whole entry, which is what the tree
        // once carried.
        let largest = hidden.iter().map(|(_, n)| *n).max().unwrap_or(0);
        assert!(largest < MOST, "{hidden:?}");
        let takes_run = RunArgs::augment_args(clap::Command::new("__budget").hide(true));
        let whole = FeedbackArgs::augment_args(clap::Command::new("__feedback").hide(true));
        let run = tree.find_subcommand("run").expect("cig run");
        for (entry, arguments) in [
            ("an entry that takes RunArgs", carried(&takes_run)),
            ("the whole entry of __feedback", carried(&whole)),
            ("cig run", carried(run)),
        ] {
            assert!(arguments > MOST, "{entry} carries {arguments}");
        }
    }

    /// `line` as `main` reads it: by the command tree, then, for
    /// `cig __feedback`, again by `read_feedback_line`.
    fn read(line: &[&str]) -> Result<Cli, clap::Error> {
        let mut cli = Cli::try_parse_from(line)?;
        let line = line.iter().map(std::ffi::OsString::from).collect();
        read_feedback_line(&mut cli, line)?;
        Ok(cli)
    }

    fn feedback_of(cli: &Cli) -> &FeedbackArgs {
        match &cli.command {
            Command::InternalFeedback { line: Some(line) } => line,
            _ => panic!("not `cig __feedback` with its line read"),
        }
    }

    #[test]
    fn the_feedback_commands_line_is_read_when_it_is_the_command() {
        // Its own flags and `cig run`'s, before the script and after it.
        let before = [
            "cig",
            "__feedback",
            "--steps",
            "5",
            "--max-steps",
            "9",
            "s.cig",
        ];
        let after = [
            "cig",
            "__feedback",
            "s.cig",
            "--steps",
            "5",
            "--max-steps",
            "9",
        ];
        for line in [before, after] {
            let cli = read(&line).unwrap_or_else(|e| panic!("{line:?}: {e}"));
            let own = feedback_of(&cli);
            assert_eq!((own.steps, own.function), (Some(5), None), "{line:?}");
            assert_eq!(own.run.file, PathBuf::from("s.cig"), "{line:?}");
            assert_eq!(own.run.max_steps, Some(9), "{line:?}");
            assert!(own.run.args.is_empty() && !own.run.dry_run, "{line:?}");
            assert!(!cli.json && !cli.plain && cli.seal_key_fd.is_none());
        }
        // The script's own arguments stay the script's.
        let line = [
            "cig",
            "__feedback",
            "--function",
            "2",
            "s.cig",
            "--",
            "--json",
            "x",
        ];
        let cli = read(&line).expect("reads");
        let own = feedback_of(&cli);
        assert_eq!((own.steps, own.function), (None, Some(2)));
        assert_eq!(own.run.args, ["--json", "x"]);
        assert!(!cli.json);
        // What the command's own tree refuses is refused, as its error.
        let refused = [
            (
                vec!["cig", "__feedback"],
                clap::error::ErrorKind::MissingRequiredArgument,
            ),
            (
                vec!["cig", "__feedback", "--bogus", "s.cig"],
                clap::error::ErrorKind::UnknownArgument,
            ),
            (
                vec!["cig", "__feedback", "--steps", "x", "s.cig"],
                clap::error::ErrorKind::ValueValidation,
            ),
            (
                vec!["cig", "__feedback", "--trial", "--no-trial", "s.cig"],
                clap::error::ErrorKind::ArgumentConflict,
            ),
            (
                vec!["cig", "__feedback", "s.cig", "--help"],
                clap::error::ErrorKind::DisplayHelp,
            ),
            (
                vec!["cig", "__feedback", "-h"],
                clap::error::ErrorKind::DisplayHelp,
            ),
        ];
        for (line, kind) in refused {
            // The command tree itself takes the line: the error is the
            // second reading's.
            assert!(Cli::try_parse_from(&line).is_ok(), "{line:?}");
            let e = read(&line)
                .err()
                .unwrap_or_else(|| panic!("{line:?} was read"));
            assert_eq!(e.kind(), kind, "{line:?}");
            // An error that shows a usage shows this command's.
            let text = e.render().to_string();
            if text.contains("Usage:") {
                assert!(text.contains("Usage: cig __feedback"), "{line:?}: {text}");
            }
        }
        // Another command's line is not read again.
        let mut cli = Cli::try_parse_from(["cig", "run", "s.cig"]).expect("reads");
        assert!(read_feedback_line(&mut cli, vec!["cig".into(), "__feedback".into()]).is_ok());
        assert!(matches!(cli.command, Command::Run(_)));
    }

    #[test]
    fn the_feedback_command_reads_every_global_flag_wherever_it_stands() {
        // The names `read_feedback_line` reads are the tree's global flags.
        let tree = Cli::command();
        let globals: Vec<&str> = tree
            .get_arguments()
            .filter(|a| a.is_global_set())
            .map(|a| a.get_id().as_str())
            .collect();
        let read_again: Vec<&str> = GLOBAL_FLAGS
            .into_iter()
            .chain([GLOBAL_SEAL_KEY_FD])
            .collect();
        fn sorted(mut names: Vec<&str>) -> Vec<&str> {
            names.sort_unstable();
            names
        }
        assert_eq!(sorted(globals), sorted(read_again));
        let flags = [
            "--json",
            "--no-color",
            "--no-doctor",
            "--plain",
            "--seal-key-fd",
            "7",
        ];
        let places: [Vec<&str>; 3] = [
            [&["cig"][..], &flags, &["__feedback", "s.cig"]].concat(),
            [&["cig", "__feedback"][..], &flags, &["s.cig"]].concat(),
            [&["cig", "__feedback", "s.cig"][..], &flags].concat(),
        ];
        for line in places {
            let cli = read(&line).unwrap_or_else(|e| panic!("{line:?}: {e}"));
            assert!(
                cli.json && cli.no_color && cli.no_doctor && cli.plain,
                "{line:?}"
            );
            assert_eq!(cli.seal_key_fd, Some(7), "{line:?}");
            assert_eq!(feedback_of(&cli).run.file, PathBuf::from("s.cig"));
        }
        // One flag alone sets that flag alone.
        let cli = read(&["cig", "__feedback", "s.cig", "--plain"]).expect("reads");
        assert!(cli.plain && !cli.json && !cli.no_color && !cli.no_doctor);
        assert_eq!(cli.seal_key_fd, None);
    }

    #[test]
    fn a_global_flag_that_cannot_be_read_is_an_error_and_not_a_flag_not_given() {
        let line = ["cig", "--seal-key-fd", "7", "--json", "check", "s.cig"];
        let matches = Cli::command().try_get_matches_from(line).expect("reads");
        // Given, and not given.
        assert_eq!(
            global_of::<i32>(&matches, GLOBAL_SEAL_KEY_FD).ok(),
            Some(Some(7))
        );
        assert_eq!(global_of::<bool>(&matches, "json").ok(), Some(Some(true)));
        assert_eq!(global_of::<bool>(&matches, "plain").ok(), Some(Some(false)));
        let none = Cli::command()
            .try_get_matches_from(["cig", "check", "s.cig"])
            .expect("reads");
        assert_eq!(global_of::<i32>(&none, GLOBAL_SEAL_KEY_FD).ok(), Some(None));
        let refused = |read: Result<bool, clap::Error>, what: &str| {
            let e = read.expect_err("an unreadable flag is an error");
            assert!(e.use_stderr(), "{what}");
            assert_eq!(parse_ended_code(&e), exit::USAGE, "{what}");
            let text = e.render().to_string();
            assert!(
                text.contains("could not read the global flag"),
                "{what}: {text}"
            );
        };
        // A type the flag does not have is an error in every build: the
        // error comes back, where "not given" would let the run go on
        // without the key descriptor it was given.
        refused(
            global_of::<bool>(&matches, GLOBAL_SEAL_KEY_FD).map(|fd| fd.is_some()),
            "the descriptor as a flag",
        );
        refused(
            global_of::<i32>(&matches, "json").map(|flag| flag.is_some()),
            "a flag as a number",
        );
        // A name the tree does not hold is an error where clap checks
        // names. Its `verify_arg` does that under `#[cfg(debug_assertions)]`
        // alone, so a build without them (a release) reads such a name as
        // an argument not given. This crate's setting stands for clap's:
        // no profile here sets the two apart. The names `read_feedback_line`
        // reads are constants, which
        // `the_feedback_command_reads_every_global_flag_wherever_it_stands`
        // holds in every build.
        let unknown = [
            (
                "seal_key",
                global_of::<i32>(&matches, "seal_key").map(|fd| fd.is_some()),
            ),
            (
                "jsn",
                global_of::<bool>(&matches, "jsn").map(|flag| flag.is_some()),
            ),
        ];
        for (name, read) in unknown {
            if cfg!(debug_assertions) {
                refused(read, name);
            } else {
                assert_eq!(read.ok(), Some(false), "{name}");
            }
        }
    }

    /// The exit status `parse_ended` gives an error, without printing it.
    fn parse_ended_code(e: &clap::Error) -> i32 {
        if e.use_stderr() {
            exit::USAGE
        } else {
            exit::OK
        }
    }
}
