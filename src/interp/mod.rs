// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! The tree-walking evaluator.

pub mod env;
mod eval;
/// The operators on two values, and negation: what `a + b` gives for any
/// pair, or the error it raises. Public so the compiler can hold its
/// native code to them in its own tests.
pub mod ops;
mod over;
pub(crate) mod record;

pub(crate) use eval::{
    arity_mismatch, burn_label, chain_step, char_at, depth_exceeded, exhale_part, keys_into,
    make_chain, map_key, pack_root, set_field, set_index, stored_at, stored_field,
};
pub use eval::{closest, error_value, normalize_index};

use crate::burn::{Decision, Kernel, Op};
use crate::diagnostics::{burn as burn_error, Diagnostic, Kind};
use crate::syntax::ast::Program;
use crate::syntax::span::Span;
use crate::value::Value;
use env::{Env, Scope};
use std::io::Write;
use std::path::Path;

/// Deepest nesting of script calls before the interpreter refuses.
pub const MAX_CALL_DEPTH: usize = 4000;

/// How far apart a run's samples lie, in its own steps, and what each counts (decision 0004,
/// section 1). The first lies `far` off, so many as `nears` then lie `near` to each other, and
/// from there on they are `far` apart.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Apart {
    pub(crate) far: (u64, u32),
    pub(crate) near: (u64, u32),
    pub(crate) nears: u32,
}

impl Apart {
    /// Every sample the same number of steps apart, and each counts one: for the suites.
    pub(crate) fn always(steps: u64) -> Apart {
        Apart {
            far: (steps, 1),
            ..Apart::default()
        }
    }

    /// The steps to a sample that is to come now, and what it counts.
    #[inline(always)]
    fn now(&self) -> (u64, u32) {
        match self.nears {
            0 => self.far,
            _ => self.near,
        }
    }

    /// The same, and it is one of them.
    fn next(&mut self) -> (u64, u32) {
        let now = self.now();
        self.nears = self.nears.saturating_sub(1);
        now
    }
}

pub struct Interp {
    /// Builtins and `args`: what a top-level `roll` may shadow.
    prelude: Env,
    pub globals: Env,
    pub kernel: Kernel,
    pub out: Box<dyn Write>,
    pub err: Box<dyn Write>,
    burn_depth: u32,
    unlit_depth: u32,
    call_depth: usize,
    /// Set by `cough`, consumed by the nearest `ashtray`.
    pub(crate) cough_payload: Option<Value>,
    /// Name of the script being run, for diagnostics.
    pub script_name: Option<String>,
    /// Exit code requested by `exit(n)`, if any.
    pub exit_requested: Option<i32>,
    /// The step budget; 0 means none. `--max-steps` and `CIG_MAX_STEPS`.
    /// Private to this module so [`set_max_steps`] is the one writer and
    /// the count cannot fall behind it. Readers go through [`max_steps`].
    max_steps: u64,
    /// The steps the fast paths may still count before they must stop and
    /// ask. Zero sends the next fast arm (and the next [`tick`]) to the
    /// general path. With no budget it starts at `u64::MAX` and a run
    /// would need 2^64 steps to bring it to zero; then `tick` resets it
    /// from the count. `pub(crate)` for the VM's three `steps` arms (the
    /// two fast arms, and the general arm where the countdown holds the
    /// charge), which are the only writers of `left` outside this module
    /// and write nothing else: the count is derived (see
    /// [`base`](Self::base)).
    pub(crate) left: u64,
    /// The count's seat: `steps() == base.wrapping_sub(left)`. `base` is
    /// chosen by every writer so a `left -= n` by a `steps` arm advances
    /// the count by `n`, so those arms write only `left`. Private to this
    /// module: outside readers go through [`steps()`](Self::steps);
    /// outside writers (the general `Op::STEPS` arm where the countdown
    /// does not hold the charge, native code, tests) go through
    /// [`tick`], [`add_steps`], [`set_steps`] or [`set_max_steps`]. The
    /// invariant
    /// `left == stop().saturating_sub(steps())` holds at every writer
    /// boundary ([`stop`](Self::stop): the budget's end or the point,
    /// whichever comes first).
    base: u64,
    /// The count the countdown stops at beside the budget's end: 0 while
    /// a recording is open or asked for, so that every `steps` of every
    /// machine reaches the general arm (a held point); otherwise one
    /// step short of the count at which the run's next sample is due
    /// ([`sample_stop`](Self::sample_stop)), which is `u64::MAX` in a
    /// run that takes none. Private: [`hold_point`](Self::hold_point),
    /// [`release_point`](Self::release_point) and the three functions
    /// that move the sample point are its writers.
    point: u64,
    /// The count at which the run's next sample is due (decision 0004,
    /// section 1): `u64::MAX` in a run that takes none. The point is
    /// made from this whenever it is not held, so a recording neither
    /// loses the sample point nor moves it.
    sample_at: u64,
    /// The steps that one count of a sample stands for: 0 in a run that was never armed.
    quantum: u64,
    /// How far apart the run's samples lie ([`Apart`]).
    apart: Apart,
    /// What the sample that is due next counts.
    sample_counts: u32,
    /// How many of the VM's own steps were to come when the sample point
    /// was last set, and how many machine code has counted since
    /// ([`sample_is_the_vms`](Self::sample_is_the_vms)).
    sample_owed: u64,
    sample_code: u64,
    /// Machine code leaves at this count, if it is in the middle of something then: the run
    /// has to come by ([`comes_by_at`](Self::comes_by_at)). `u64::MAX` for none.
    code_until: u64,
    /// The count at which the clock asks for lists and maps that nothing holds but
    /// themselves ([`crate::held::rings::by_the_clock`]), and the one at which that last
    /// looked at them. Machine code doesn't leave for it: a program that was built has no way back
    /// into the middle of a loop. So there it asks when the interpreter runs something next.
    rings_at: u64,
    rings_from: u64,
    /// The program the run samples, by the address its `Rc` points to:
    /// a sample that falls in another program is credited to no function.
    sampled: usize,
    /// That program's module, by its hash: what its kept profile is found by.
    sampled_module: [u8; 32],
    pub(crate) loop_depth: u32,
    /// Chains being lit right now, outermost first, to catch a chain that
    /// lights itself (E604) and to tag ops with their owner.
    pub(crate) chain_stack: Vec<String>,
    /// Passes being issued, innermost last (cig-script#186).
    pub(crate) recs: Vec<record::RecFrame>,
    /// The script's own file, recorded by a pass that depends on its code.
    pub script_path: Option<std::path::PathBuf>,
    /// The bytecode VM's register vectors, kept between two runs of it
    /// (each callback from a builtin into a compiled function is one).
    pub(crate) vm_regs: Vec<crate::vm::Regs>,
    /// Registers for the functions that builtins call back.
    pub(crate) vm_windows: crate::vm::Windows,
    /// The process ends when this interpreter's run is over
    /// ([`Interp::ends_with_the_process`]).
    pub(crate) last: bool,
    /// The run's recordings (decision 0003): `None` in a run that records nothing.
    pub(crate) recordings: Option<Box<crate::vm::feedback::Recordings>>,
    /// The run's samples (decision 0004): `None` until the first is taken.
    pub(crate) samples: Option<Box<crate::vm::feedback::Samples>>,
    /// What the run asks a compiler with while it runs (decision 0015):
    /// `None` in one that does not.
    pub(crate) asks: Option<crate::vm::asking::Asks>,
    /// Its trials of its own native code against its bytecode, where it lasts
    /// (decision 0017): `None` in a run that makes none.
    pub(crate) trying: Option<crate::vm::trying::Trying>,
    /// A run on the tree-walker that may start over on the VM (decision
    /// 0016), and one that did.
    over: over::Over,
}

/// E701: `name` changes the world outside every burn block. The
/// interpreter's effects and the VM's `burn.op` raise it.
pub(crate) fn outside_burn(name: &str, span: Span) -> Diagnostic {
    burn_error(format!(
        "{name} changes the world, so it must be inside a burn block"
    ))
    .code("E701")
    .at(span)
    .with_hint(format!("wrap it: burn {{ {name}(...) }}"))
}

/// The default step budget: `CIG_MAX_STEPS`, else ten million, which a
/// tree-walking interpreter spends in a few seconds. `0` disables it.
pub fn default_max_steps() -> u64 {
    std::env::var("CIG_MAX_STEPS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(10_000_000)
}

/// How many steps a run takes before the clock first asks for lists and maps that nothing holds
/// but themselves. Most scripts have ended by then.
const FIRST_RINGS: u64 = crate::held::rings::A_WHILE;

/// The stop for a given budget: `u64::MAX` with none, the budget otherwise.
/// The invariant [`Interp::left`] keeps is `left == stop.saturating_sub(steps)`
/// at every writer boundary.
#[inline(always)]
fn stop_from_max(max: u64) -> u64 {
    if max == 0 {
        u64::MAX
    } else {
        max
    }
}

/// What a script named at its top level goes with its interpreter, its own
/// functions' hold on it too ([`crate::holds`]). Not where a value the host took
/// out of the run still has it, and not where the process ends with the run.
impl Drop for Interp {
    fn drop(&mut self) {
        if !self.last {
            let globals = crate::holds::Thing::Scope(Env::clone(&self.globals));
            crate::holds::end_of_a_run(std::iter::once(globals));
        }
    }
}

impl Interp {
    pub fn new(kernel: Kernel) -> Self {
        crate::value::texts_are_judged();
        let prelude = Scope::root();
        for (name, value) in crate::stdlib::prelude() {
            prelude.force_declare(name, value, false);
        }
        let globals = Scope::child(&prelude);
        Self {
            prelude,
            globals,
            kernel,
            out: Box::new(crate::said::Said::new()),
            err: Box::new(crate::said::Behind::new()),
            burn_depth: 0,
            unlit_depth: 0,
            call_depth: 0,
            cough_payload: None,
            script_name: None,
            exit_requested: None,
            max_steps: default_max_steps(),
            left: stop_from_max(default_max_steps()).min(FIRST_RINGS),
            base: stop_from_max(default_max_steps()).min(FIRST_RINGS),
            point: u64::MAX,
            sample_at: u64::MAX,
            quantum: 0,
            apart: Apart::default(),
            sample_counts: 1,
            sample_owed: 0,
            sample_code: 0,
            code_until: u64::MAX,
            rings_at: FIRST_RINGS,
            rings_from: 0,
            sampled: 0,
            sampled_module: [0; 32],
            loop_depth: 0,
            chain_stack: Vec::new(),
            recs: Vec::new(),
            script_path: None,
            vm_regs: Vec::new(),
            vm_windows: Default::default(),
            last: false,
            recordings: None,
            samples: None,
            asks: None,
            trying: None,
            over: over::Over::default(),
        }
    }

    /// Every count as [`Interp::new`] makes it and the script's names gone,
    /// with the kernel, the output, the budget and the script's name as they
    /// are: for a run that starts over ([`Interp::start_over`]).
    fn begin_again(&mut self) {
        self.globals.let_go();
        self.burn_depth = 0;
        self.unlit_depth = 0;
        self.call_depth = 0;
        self.loop_depth = 0;
        self.cough_payload = None;
        self.exit_requested = None;
        self.chain_stack.clear();
        self.recs.clear();
        self.over = over::Over::default();
        self.point = u64::MAX;
        (self.rings_at, self.rings_from) = (FIRST_RINGS, 0);
        self.set_steps(0);
    }

    /// The count has come to where the clock asks for rings of data, or it hasn't yet. The
    /// countdown goes on to where it asks next.
    #[inline(always)]
    pub(crate) fn rings_by_the_clock(&mut self) {
        if self.steps() >= self.rings_at {
            self.looks_for_rings();
        }
    }

    /// The clock never asks for rings in this run: for tests that say how far the countdown is from the
    /// budget's end or from the point.
    #[cfg(test)]
    pub(crate) fn asks_for_no_rings(&mut self) {
        let s = self.steps();
        self.rings_at = u64::MAX;
        self.set_steps(s);
    }

    #[cold]
    #[inline(never)]
    fn looks_for_rings(&mut self) {
        let s = self.steps();
        let since = s.saturating_sub(self.rings_from);
        let (next, looked) = crate::held::rings::by_the_clock(s, since);
        if looked {
            self.rings_from = s;
        }
        self.rings_at = next.max(s.saturating_add(1));
        self.set_steps(s);
    }

    /// The countdown stops at the count `at` too, on the tree-walker, which
    /// takes no samples: `u64::MAX` for nowhere but the budget's end.
    fn stop_at(&mut self, at: u64) {
        let s = self.steps();
        self.point = at;
        self.set_steps(s);
    }

    /// The process ends when this run is over: what the script still holds
    /// then is left where it is, for the system to take back with the rest
    /// of the process, and is not taken apart value by value first. A
    /// table read from a file and alive at a script's end cost it a
    /// twentieth of its time. No value has a drop that does anything but
    /// free memory; what has (the journal, a lock, a key) is no value, and
    /// ends as it always did.
    ///
    /// Not in a build that counts what is alive at the end
    /// (`CIG_INTERNAL_LIVE`): there it all is taken apart, and what is left is
    /// what was lost.
    pub fn ends_with_the_process(&mut self) {
        if cfg!(feature = "bench-stats") {
            return;
        }
        self.last = true;
        // One count more, and the scopes are never without one.
        std::mem::forget(Env::clone(&self.globals));
        std::mem::forget(Env::clone(&self.prelude));
    }

    /// Run a journaled compensation: its `unburn { }` source with the state
    /// map it was recorded with, effects allowed, nothing journaled. Used
    /// by rollback in this process and by `cig unburn` in another.
    pub fn run_compensation(
        &mut self,
        comp: &crate::burn::journal::Compensation,
    ) -> Result<(), Diagnostic> {
        // A hop's own undo (the burn protocol) is a command, not source.
        if comp.command.is_some() {
            return crate::burn::protocol::run_command(comp)
                .map_err(|m| Diagnostic::new(Kind::Runtime, m));
        }
        let program = crate::syntax::parse(&comp.source)?;
        let scope = Scope::child(&self.globals);
        if let Some(name) = &comp.state_name {
            let state = crate::stdlib::json::kept(&comp.state, &comp.state_rows);
            let state = state.ok_or_else(|| {
                let what = "the state map of this burn can't be read from the journal";
                Diagnostic::new(Kind::Burn, what)
            })?;
            scope.declare(name, state, false);
        }
        self.burn_open(false);
        let result = self.exec_block_in(&program.body, &scope);
        self.burn_close(false);
        match self.has_ended(result) {
            Ok(()) | Err(eval::Signal::Return(_)) => Ok(()),
            Err(eval::Signal::Error(d)) => Err(d),
            Err(eval::Signal::Break(span)) | Err(eval::Signal::Continue(span)) => Err(
                Diagnostic::new(Kind::Runtime, "`break` or `continue` outside of a loop").at(span),
            ),
        }
    }

    /// How many script calls are on the stack now.
    #[cfg(test)]
    pub(crate) fn call_depth_for_tests(&self) -> usize {
        self.call_depth
    }

    /// Set the step budget (0 disables it). The one writer of `max_steps`,
    /// so the countdown cannot fall behind it. The current count is kept.
    pub fn set_max_steps(&mut self, n: u64) {
        let s = self.steps();
        self.max_steps = n;
        self.left = self.stop().saturating_sub(s);
        self.base = s.wrapping_add(self.left);
    }

    /// Where the countdown stops: the budget's end, the point or the clock of the rings,
    /// whichever comes first. The invariant is `left == stop().saturating_sub(steps())`.
    #[inline(always)]
    fn stop(&self) -> u64 {
        stop_from_max(self.max_steps)
            .min(self.point)
            .min(self.rings_at)
    }

    /// Hold the point at the count: nothing is left, so every `steps` of
    /// every machine reaches the general arm and asks from now on.
    pub(crate) fn hold_point(&mut self) {
        let s = self.steps();
        self.point = 0;
        self.set_steps(s);
    }

    /// Let the point go: the countdown runs to the next sample point
    /// again, where the run has one, and to the budget's end where it has
    /// none. The sample point is where it was: a recording does not move it.
    pub(crate) fn release_point(&mut self) {
        let s = self.steps();
        self.point = self.sample_stop();
        self.set_steps(s);
    }

    /// Where the countdown stops for the next sample: one step short of
    /// the count it is due at, so that the `steps` that brings the count
    /// to the sample point, or past it, is the one that finds nothing
    /// left and reaches the cold function. Stopping at the point itself
    /// would send the `steps` after that one there, and the samples would
    /// lie a quantum and a step apart. Never 0, which is a held point,
    /// and `u64::MAX` in a run that takes none.
    #[inline(always)]
    fn sample_stop(&self) -> u64 {
        match self.sample_at {
            u64::MAX => u64::MAX,
            at => at.saturating_sub(1).max(1),
        }
    }

    /// Arm the run's sample point (decision 0004, section 1), as far from
    /// the count as the first sample lies (`apart`), for `program` (the
    /// address its `Rc` points to), whose module's hash is `module`. One
    /// count of a sample stands for `quantum` steps. Once a run: a run that
    /// is armed keeps the point it has, and a quantum of 0 arms nothing.
    /// Where a `cig run` starts on the VM is the one caller outside tests;
    /// [`Interp::new`] arms nothing.
    pub(crate) fn arm_samples(
        &mut self,
        (quantum, apart): (u64, Apart),
        program: usize,
        module: [u8; 32],
    ) {
        if quantum == 0 || self.quantum != 0 {
            return;
        }
        self.quantum = quantum;
        self.apart = apart;
        self.sampled = program;
        self.sampled_module = module;
        // The first one lies as far off as any.
        let (steps, counts) = apart.far;
        self.sample_counts = counts;
        self.sample_after(steps);
    }

    /// A sample is taken: what it counts. The next one is due as far on
    /// from the count as they lie now. A held point stays held: the
    /// recording's point comes first, and
    /// [`release_point`](Self::release_point) finds the sample point.
    pub(crate) fn sample_from_here(&mut self) -> u32 {
        let taken = self.sample_counts;
        let (steps, counts) = self.apart.next();
        self.sample_counts = counts;
        self.sample_after(steps);
        taken
    }

    /// A sample is taken of calls that count no step ([`samples_of`](Self::samples_of)): what it
    /// counts. The next sample of steps stays where it is.
    pub(crate) fn sample_of_calls(&mut self) -> u32 {
        self.apart.next().1
    }

    /// The count has reached the sample point: have a quantum of the VM's
    /// own steps brought it there? Where they have not, the point moves on
    /// by what is missing.
    ///
    /// Samples are of the VM's own steps. What machine code counts is added
    /// in one piece when it returns, and a sample due in the middle of it
    /// would fall on whichever `steps` comes next: a loop that calls a
    /// compiled function would look as hot as that function is. Those steps
    /// are nobody's sample.
    pub(crate) fn sample_is_the_vms(&mut self) -> bool {
        if self.sample_code == 0 {
            return true;
        }
        let set_at = self.sample_at.saturating_sub(self.sample_owed);
        let since = self.steps().saturating_sub(set_at);
        let own = since.saturating_sub(self.sample_code);
        let left = self.sample_owed.saturating_sub(own);
        if left > 0 {
            self.sample_after(left);
        }
        left == 0
    }

    /// The run is at a stop again after `steps` more of the VM's own, where it takes no sample
    /// for now: the point has to move on all the same.
    pub(crate) fn comes_by_after(&mut self, steps: u64) {
        self.sample_after(steps.max(1));
    }

    /// How many of the VM's own steps are to come before the next sample, asked at a stop.
    pub(crate) fn sample_owed(&self) -> u64 {
        self.sample_owed
    }

    /// The run is at a stop at the count `at` or right behind it, wherever it is then, or before
    /// that where a sample is due sooner. A stop between two samples is none of them: what the
    /// next one is owed stays as it is.
    pub(crate) fn comes_by_at(&mut self, at: u64) {
        // Without samples there is no stop, and nobody would let the machine code go on.
        if self.sample_at == u64::MAX {
            return;
        }
        self.code_until = at;
        let s = self.steps();
        let set_at = self.sample_at.saturating_sub(self.sample_owed);
        let own = s.saturating_sub(set_at).saturating_sub(self.sample_code);
        let left = self.sample_owed.saturating_sub(own);
        let after = at.saturating_sub(s).max(1);
        if after < left {
            // What will be missing there counts as machine code's.
            self.sample_moves(after, left, left - after);
        }
    }

    /// The count at which machine code leaves, whatever it is given.
    #[inline(always)]
    pub(crate) fn code_until(&self) -> u64 {
        self.code_until
    }

    fn sample_after(&mut self, owed: u64) {
        self.code_until = u64::MAX;
        self.sample_moves(owed, owed, 0);
    }

    fn sample_moves(&mut self, after: u64, owed: u64, code: u64) {
        let s = self.steps();
        self.sample_at = s.saturating_add(after);
        self.sample_owed = owed;
        self.sample_code = code;
        if self.point != 0 {
            self.point = self.sample_stop();
            self.set_steps(s);
        }
    }

    /// The run takes no sample from here on: the countdown runs to the
    /// budget's end, or stays held for a recording that is open. What the
    /// run was armed with, and its samples, stay to be read.
    pub(crate) fn stop_sampling(&mut self) {
        self.code_until = u64::MAX;
        if self.sample_at == u64::MAX {
            return;
        }
        let s = self.steps();
        self.sample_at = u64::MAX;
        if self.point != 0 {
            self.point = u64::MAX;
            self.set_steps(s);
        }
    }

    /// The count has reached the sample point.
    #[inline(always)]
    pub(crate) fn sample_due(&self) -> bool {
        self.steps() >= self.sample_at
    }

    /// The program the run samples, by its address: 0 for a run that was
    /// never armed, which is no program's.
    #[inline(always)]
    pub(crate) fn sampled_program(&self) -> usize {
        self.sampled
    }

    /// The steps from one sample to the next as they lie now, while the run takes any of the
    /// program at `address`.
    #[inline(always)]
    pub(crate) fn samples_of(&self, address: usize) -> Option<u64> {
        (self.sampled == address && self.sample_at != u64::MAX).then(|| self.apart.now().0)
    }

    /// The steps between two samples, but for the first ones of a run.
    pub(crate) fn samples_apart(&self) -> u64 {
        self.apart.far.0
    }

    /// What the run was armed with: the steps that a sample's count stands for, the program's
    /// address and its module's hash. `None` for a run that was never armed.
    pub(crate) fn sampling(&self) -> Option<(u64, usize, [u8; 32])> {
        self.takes_samples()
            .then_some((self.quantum, self.sampled, self.sampled_module))
    }

    /// The run was armed with samples, so it keeps a profile.
    #[inline(always)]
    pub(crate) fn takes_samples(&self) -> bool {
        self.quantum != 0
    }

    /// The count at which the next sample is due: `u64::MAX` for none.
    #[cfg(test)]
    pub(crate) fn sample_at_for_tests(&self) -> u64 {
        self.sample_at
    }

    /// The point is held: a recording is open or asked for.
    pub(crate) fn point_held(&self) -> bool {
        self.point == 0
    }

    /// The current step budget (0 means none).
    #[inline(always)]
    pub fn max_steps(&self) -> u64 {
        self.max_steps
    }

    /// Statements and loop iterations executed so far. Derived from the
    /// countdown and its seat: a fast arm's `left -= n` advances it by
    /// `n` without reading or writing the count.
    #[inline(always)]
    pub fn steps(&self) -> u64 {
        self.base.wrapping_sub(self.left)
    }

    /// Count `n` steps as a bulk add from native code or the general
    /// `Op::STEPS` arm.
    ///
    /// Where the countdown holds the charge (`left >= n`) it is taken
    /// from `left` alone, as the VM's `steps` arms take theirs. `left`
    /// holds the distance from the count to the stop (the budget's end,
    /// or `u64::MAX` with no budget; nothing while the point is held),
    /// and zero once the count is at the stop or past it. So `left >= n` says the count can rise by `n`
    /// without passing the stop: `base` stands, `steps() == base - left`
    /// rises by exactly `n`, and the new `left` is the stop less the new
    /// count. That is the state [`set_steps`] writes for `steps() + n`,
    /// so this branch keeps what the other keeps: the invariant
    /// [`debug_check_left`] asserts, and the budget's end, where a
    /// charge that ends on it leaves `left == 0` and the next [`tick`]
    /// raises `E515`.
    ///
    /// Where it does not (`left < n`), the count saturates on overflow,
    /// which the general path then meets as "the budget is spent", and
    /// goes through [`set_steps`] so `base` and `left` are chosen
    /// together.
    #[inline(always)]
    pub(crate) fn add_steps(&mut self, n: u64) {
        if self.left >= n {
            self.left -= n;
            return;
        }
        let s = self.steps().saturating_add(n);
        self.set_steps(s);
    }

    /// Count `n` steps that machine code ran ([`add_steps`](Self::add_steps)).
    /// None of them brings a sample nearer
    /// ([`sample_is_the_vms`](Self::sample_is_the_vms)).
    #[inline(always)]
    pub(crate) fn add_steps_of_code(&mut self, n: u64) {
        self.sample_code = self.sample_code.wrapping_add(n);
        self.add_steps(n);
    }

    /// Set the step count to `s` (native code's `E515` entry hands the
    /// budget to `tick` this way; a test may need it for a state built
    /// directly). Picks `base` and `left` so `steps() == s` and the
    /// invariant holds.
    #[inline(always)]
    pub(crate) fn set_steps(&mut self, s: u64) {
        self.left = self.stop().saturating_sub(s);
        self.base = s.wrapping_add(self.left);
    }

    /// Assert the invariant the fast arms depend on: a writer that forgets
    /// it is caught by every debug test run. A no-op in release.
    #[inline(always)]
    pub(crate) fn debug_check_left(&self) {
        let s = self.steps();
        debug_assert_eq!(
            self.left,
            self.stop().saturating_sub(s),
            "left out of step: steps {}, max_steps {}, left {}",
            s,
            self.max_steps,
            self.left,
        );
    }

    /// Count one step; over the budget, the loop (or the script) is stopped
    /// with E515 at `span`.
    ///
    /// The countdown is the test: `left` is the distance to the stop, so
    /// the step that finds it at zero is the one that asks
    /// ([`at_the_stop`](Self::at_the_stop)): past the budget's end it
    /// overspends. `left -= 1` advances the count because
    /// `steps() == base - left`.
    #[inline(always)]
    pub(crate) fn tick(&mut self, span: Span) -> Result<(), Diagnostic> {
        if self.left == 0 {
            return self.at_the_stop(span);
        }
        self.left -= 1;
        Ok(())
    }

    /// A step counted with nothing left: past the budget it is `E515`.
    /// The budget's end is told by the count, since nothing is left
    /// while the point is held as well: there the step is counted and
    /// the countdown stays at nothing left. With no budget and no point
    /// held the countdown has come round (2^64 steps), and it is set
    /// again from the count. The step is counted in every case: with
    /// `left == 0`, `base += 1` is what the fast arm's `left -= 1` would
    /// have done.
    #[cold]
    #[inline(never)]
    fn at_the_stop(&mut self, span: Span) -> Result<(), Diagnostic> {
        self.base = self.base.wrapping_add(1);
        let s = self.steps();
        if self.max_steps != 0 && s > self.max_steps {
            return Err(self.over_budget(span));
        }
        self.left = self.stop().saturating_sub(s);
        self.base = s.wrapping_add(self.left);
        self.rings_by_the_clock();
        self.look_whether_to_start_over(s, span)
    }

    #[cold]
    #[inline(never)]
    fn over_budget(&self, span: Span) -> Diagnostic {
        let message = if self.loop_depth > 0 {
            format!(
                "your loop never ends: {} steps and still going",
                self.max_steps
            )
        } else {
            format!("the script needs more than {} steps", self.max_steps)
        };
        crate::diagnostics::runtime(message)
            .code("E515")
            .at(span)
            .with_hint(
                "check what changes the loop condition at this line; --max-steps N or CIG_MAX_STEPS=N raises the budget (0 disables it)",
            )
    }

    /// Expose the script's own arguments as `args`.
    pub fn set_args(&mut self, args: &[String]) {
        let list = Value::list(args.iter().map(Value::str).collect());
        // In the prelude, beside the builtins: a script may shadow it with
        // its own `args`, as the checker allows.
        self.prelude.force_declare("args", list, false);
    }

    // ----- the burn's kernel entry ---------------------------------------------
    //
    // A burn block, in the tree-walker (`Stmt::Burn`) and in the VM
    // (`burn.enter`, `comp.enter`, `comp.leave`, `burn.leave`), opens and
    // closes through these functions and no others, in this order: open,
    // [compensate_open], the body, [compensate_close], close, [record].

    /// A burn block starts: effects are allowed from here, simulated in an
    /// `unlit` one.
    pub(crate) fn burn_open(&mut self, unlit: bool) {
        self.over.note(over::Done::Once);
        self.burn_depth += 1;
        if unlit {
            self.unlit_depth += 1;
        }
    }

    /// A burn block ends, however it was left.
    pub(crate) fn burn_close(&mut self, unlit: bool) {
        self.burn_depth = self.burn_depth.saturating_sub(1);
        if unlit {
            self.unlit_depth = self.unlit_depth.saturating_sub(1);
        }
    }

    /// A `burn { } unburn { }` block's body starts: the kernel covers its
    /// irreversible ops from here.
    pub(crate) fn compensate_open(&mut self) {
        self.kernel.enter_compensating();
    }

    /// The body ended: the journal mark where it began, for
    /// [`Interp::record_compensation`].
    pub(crate) fn compensate_close(&mut self) -> usize {
        self.kernel.leave_compensating()
    }

    /// A compensated block completed (or was left by `snuff`, `break`,
    /// `continue` or `exit()`): journal its compensation with the state map
    /// as it is now. Errors are at the burn statement, `span`.
    pub(crate) fn record_compensation(
        &mut self,
        mut comp: crate::burn::journal::Compensation,
        state: Option<&Value>,
        mark: usize,
        span: Span,
    ) -> Result<(), Diagnostic> {
        if let Some(v) = state {
            (comp.state, comp.state_rows) = crate::stdlib::json::keep(v, span)?;
        }
        self.kernel
            .record_compensation(comp, mark)
            .map_err(|d| d.or_at(span))
    }

    /// Declare the pack, as `pack { }` does: the roots, each already
    /// checked by [`pack_root`], go to the kernel; its errors are at `span`.
    /// A pack with no root (`pack { own_flags: true }`) declares no scope:
    /// the kernel is not told, and writes go where they go without a pack.
    pub(crate) fn declare_pack(
        &mut self,
        roots: Vec<std::path::PathBuf>,
        span: Span,
    ) -> Result<(), Diagnostic> {
        if roots.is_empty() {
            return Ok(());
        }
        self.over.note(over::Done::Once);
        self.kernel.set_pack(roots).map_err(|d| d.or_at(span))
    }

    pub fn in_burn(&self) -> bool {
        self.burn_depth > 0
    }

    pub fn in_unlit(&self) -> bool {
        self.unlit_depth > 0
    }

    /// The ghost filesystem, when reads should consult it (dry-run).
    ///
    /// Every look at the disk begins here, and it may be one at the file that the script's
    /// own lines go to.
    pub fn ghost(&self) -> Option<&crate::burn::ghost::Ghost> {
        crate::said::write_it_out();
        self.kernel.ghost()
    }

    /// After a simulated write in a dry-run, give the ghost the bytes.
    /// Unlit burns never enter the ghost: rehearsal changes nothing, not
    /// even a pretend disk.
    pub fn ghost_put(&mut self, path: &Path, bytes: &[u8], append: bool) {
        if self.unlit_depth == 0 {
            self.kernel.ghost_put(path, bytes, append);
        }
    }

    /// Called by effectful builtins before they act.
    pub fn effect(&mut self, name: &str, op: Op, span: Span) -> Result<Decision, Diagnostic> {
        // Test hook for the reporter: an internal error (E900) at the first
        // effect, the state a bug in cig's own code would leave.
        if std::env::var("CIG_INTERNAL_FAULT").as_deref() == Ok("internal") {
            return Err(crate::diagnostics::internal(format!(
                "deliberate internal error at {name} (CIG_INTERNAL_FAULT=internal)"
            ))
            .at(span));
        }
        if self.burn_depth == 0 {
            return Err(outside_burn(name, span));
        }
        self.has_said_it_all()?;
        self.kernel
            .decide(op, self.unlit_depth > 0)
            .map_err(|e| e.or_at(span))
    }

    /// For a builtin that changes the world through the kernel without an
    /// op of its own (`proc.apply_layer`): the burn-block rule, and whether
    /// it runs for real (not in a dry run, not under `unlit`).
    pub(crate) fn burning(&mut self, name: &str, span: Span) -> Result<bool, Diagnostic> {
        if self.burn_depth == 0 {
            return Err(outside_burn(name, span));
        }
        self.has_said_it_all()?;
        Ok(self.unlit_depth == 0 && self.kernel.mode != crate::burn::Mode::DryRun)
    }

    pub fn run_program(&mut self, program: &Program) -> Result<(), Diagnostic> {
        if std::env::var("CIG_INTERNAL_PANIC").as_deref() == Ok("eval") {
            // Test hook for the crash reporter: a panic from inside the
            // evaluator, deeper than `main`, so a report's backtrace has
            // something to name.
            panic!("deliberate test panic in the evaluator (CIG_INTERNAL_PANIC=eval)");
        }
        let globals = self.globals.clone();
        let result = self.exec_block_in(&program.body, &globals);
        match self.has_ended(result) {
            Ok(()) => Ok(()),
            Err(eval::Signal::Error(_)) if self.exit_requested.is_some() => Ok(()),
            Err(eval::Signal::Error(d)) => Err(d),
            Err(eval::Signal::Return(_)) => Ok(()),
            Err(eval::Signal::Break(span)) => {
                Err(Diagnostic::new(Kind::Runtime, "`break` outside of a loop").at(span))
            }
            Err(eval::Signal::Continue(span)) => {
                Err(Diagnostic::new(Kind::Runtime, "`continue` outside of a loop").at(span))
            }
        }
    }

    /// Run statements in the global scope and return the value of the last
    /// expression statement, for `cig eval` and the REPL.
    pub fn eval_program(&mut self, program: &Program) -> Result<Option<Value>, Diagnostic> {
        let globals = self.globals.clone();
        let result = self.eval_block_last(&program.body, &globals);
        match self.has_ended(result) {
            Ok(v) => Ok(v),
            Err(eval::Signal::Error(_)) if self.exit_requested.is_some() => Ok(None),
            Err(eval::Signal::Error(d)) => Err(d),
            Err(eval::Signal::Return(v)) => Ok(Some(v)),
            Err(eval::Signal::Break(span)) => {
                Err(Diagnostic::new(Kind::Runtime, "`break` outside of a loop").at(span))
            }
            Err(eval::Signal::Continue(span)) => {
                Err(Diagnostic::new(Kind::Runtime, "`continue` outside of a loop").at(span))
            }
        }
    }
}

#[cfg(all(test, debug_assertions))]
mod resolve_tests;
