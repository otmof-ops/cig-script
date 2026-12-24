// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! A run that lasts tries its native code against its bytecode (decision 0017).
//!
//! What to compile is a model's guess. A script's runs check it, one whole run
//! at a time (decision 0012), and a guess that fails is counted where it fails
//! (decision 0008). Neither helps a server that runs for a month with a
//! function that is slower compiled than not. So a run that has gone on for
//! long tries its functions itself, one after the other.
//!
//! **A trial** is of one function. It is on its bytecode for a stretch of the
//! run and on its native code for the next, in turns, and the pace of the whole
//! run is taken over each: the time the processor worked on it, a step. The
//! rest of the program does what it does in both. Which of two turns comes
//! first is drawn, so a program with a rhythm of its own does not put the same
//! part of it into every turn of one kind.
//!
//! Where the run is slower with the function's native code, the function is
//! given up as one is whose guesses fail too often: it has its bytecode back
//! for good, and the kept profile's marks have the next build leave it out.
//!
//! **Nothing is held up and no frame is lost.** A function is only tried whose
//! frame meets a way back into its body in every turn of every loop
//! ([`super::native::BodyEntry::share`]), so whichever way it goes, it is there
//! within a turn. Those are the functions there can be a doubt about: a loop
//! that never leaves its machine code holds nothing that is slow.

use std::rc::Rc;

use super::{Program, SLICE};
use crate::interp::Interp;
use crate::ranks::{self, Group};

/// What a trial goes by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Rule {
    /// The steps of a turn, at the least.
    turn: u32,
    /// The steps a run goes on for with native code before it tries any.
    first: u64,
    /// How many times what a trial took the run goes on for before the next.
    rests: u64,
    /// A function is tried where one step in so many of the run's was its own:
    /// counted by its native code, or taken on its bytecode. A body that is
    /// entered all the time and leaves at once counts none, and is the one to
    /// find.
    worth: u64,
    /// Every trial ends with the function given up, at its first look and
    /// whatever the clock says. For the suites.
    gives_up: bool,
}

impl Rule {
    /// The rule of a suite's runs, `<turn>:<first>` or `<turn>:<first>:give-up`
    /// ([`Rule`]'s fields of these names): every function that can be tried is,
    /// one right after the other.
    pub(crate) fn read(said: &str) -> Option<Rule> {
        let mut parts = said.split(':');
        let (turn, first) = (parts.next()?, parts.next()?);
        let gives_up = match (parts.next(), parts.next()) {
            (None, _) => false,
            (Some("give-up"), None) => true,
            _ => return None,
        };
        Some(Rule {
            turn: turn.parse().ok()?,
            first: first.parse().ok()?,
            rests: 0,
            worth: u64::MAX,
            gives_up,
        })
    }
}

/// A turn is a fraction of a millisecond to a few of them, by what a step does,
/// and a trial at most 28 turns. The first comes after half a billion steps, a
/// second or more, and after each the run has two hundred times as long for
/// itself. So trials are a two-hundredth of what a run does, and one frame of a
/// game in two hundred is in one: no 99th percentile can tell.
const RULE: Rule = Rule {
    turn: 1 << 17,
    first: 1 << 29,
    rests: 200,
    worth: 50,
    gives_up: false,
};

/// The turns each side has when they are compared, and at the last of these the
/// trial is over.
const LOOKS: [usize; 4] = [4, 6, 9, 14];

/// The native code is slower where the run is slower with it than without, every
/// turn made this much longer.
const MARGIN: f64 = 1.01;

/// How seldom two sides that are the same may look as far apart: for giving the
/// native code up, and for keeping it.
const SLOWER_AT: f64 = 0.005;
const FASTER_AT: f64 = 0.05;

/// A run's trials.
pub(crate) struct Trying {
    rule: Rule,
    /// May this run try anything at all? Asked once, when it first would: most
    /// runs are over before.
    may: fn() -> bool,
    /// The count at which something is due.
    due: u64,
    state: Option<Box<State>>,
}

#[derive(Default)]
struct State {
    /// The build whose functions are tried, and those that were.
    build: usize,
    tried: Vec<usize>,
    on: Option<Trial>,
    /// What each trial came to.
    told: Vec<Tried>,
}

/// A trial that is on.
struct Trial {
    func: usize,
    /// The function has its native code in this turn.
    open: bool,
    /// The turns still to come of the pair this one is of: this one's other.
    second: bool,
    /// Where this turn began: the count and the clock. `None` right after the
    /// function's code changed: what runs on until the next stop is still the
    /// other side's.
    since: Option<(u64, u64)>,
    /// What the function's native code had counted when this turn began.
    counted: u64,
    /// The count and the clock when the trial began.
    began: (u64, u64),
    /// The pace of each turn, in nanoseconds a step.
    with: Vec<f64>,
    without: Vec<f64>,
}

/// What a trial came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Tried {
    pub(crate) func: usize,
    /// The function was given up: it is on its bytecode from here on.
    pub(crate) given_up: bool,
    /// The run's time a step with the function's native code over its time
    /// without, in thousandths.
    pub(crate) ratio: u32,
    /// The steps the run had counted when that was known.
    pub(crate) at: u64,
}

impl Trying {
    /// For a run that may try its native code where `may` says so, by the rule
    /// a user's run goes by or a suite's.
    pub(crate) fn new(may: fn() -> bool, rule: Option<Rule>) -> Trying {
        Trying {
            rule: rule.unwrap_or(RULE),
            may,
            due: 0,
            state: None,
        }
    }
}

/// The run is at a stop, some 16,000 steps after the last or later: is
/// something of a trial due? `true` where what a function has is not what it
/// had: whoever runs a frame looks again.
#[inline]
pub(super) fn at_a_stop(interp: &mut Interp, program: &Rc<Program>) -> bool {
    match &interp.trying {
        Some(trying) if interp.steps() >= trying.due => {}
        _ => return false,
    }
    // Whatever asks for more puts it back.
    let Some(mut trying) = interp.trying.take() else {
        return false;
    };
    let sampled = |func: usize| super::feedback::steps_on_bytecode(interp, func);
    let (goes_on, changed) = trying.look(interp.steps(), program, &sampled);
    if goes_on {
        interp.trying = Some(trying);
    }
    changed
}

impl Trying {
    /// What is due at the count `steps`: whether the run may still try
    /// something later, and whether a function has other code than before.
    /// `sampled` is what a function did on its bytecode.
    #[cold]
    #[inline(never)]
    fn look(
        &mut self,
        steps: u64,
        program: &Program,
        sampled: &dyn Fn(usize) -> u64,
    ) -> (bool, bool) {
        let rule = self.rule;
        let build = program.builds.get();
        let state = match &mut self.state {
            Some(state) if state.build == build => state,
            Some(state) => {
                // Another build came: from the start, with all of its functions.
                state.build = build;
                state.tried.clear();
                state.on = None;
                self.due = steps.saturating_add(rule.first);
                return (true, false);
            }
            None if self.due == 0 || !program.native_loaded() => {
                self.due = steps.saturating_add(rule.first);
                return (true, false);
            }
            None => {
                if !(self.may)() {
                    return (false, false);
                }
                let state = State {
                    build,
                    ..State::default()
                };
                self.state.insert(Box::new(state))
            }
        };
        let Some(now) = clock(steps, state.on.as_ref().is_none_or(|on| on.open)) else {
            return (false, false);
        };
        let Some(trial) = &mut state.on else {
            let worth = steps / rule.worth;
            let next = program
                .to_try()
                .into_iter()
                .map(|(func, counted)| (func, counted.saturating_add(sampled(func))))
                .filter(|(func, own)| *own >= worth && !state.tried.contains(func))
                .max_by_key(|(_, own)| *own);
            let Some((func, _)) = next else {
                self.due = steps.saturating_add(rule.first);
                return (true, false);
            };
            state.tried.push(func);
            let trial = state.on.insert(Trial {
                func,
                open: draw(),
                second: false,
                since: None,
                counted: 0,
                began: (steps, now),
                with: Vec::new(),
                without: Vec::new(),
            });
            program.runs_native(func, trial.open.then_some(rule.turn));
            self.due = steps;
            return (true, true);
        };
        let func = trial.func;
        let Some((from, then)) = trial.since else {
            trial.since = Some((steps, now));
            trial.counted = program.counted_by(func);
            self.due = steps.saturating_add(u64::from(rule.turn));
            return (true, false);
        };
        let ran = steps.saturating_sub(from).max(1);
        let pace = now.saturating_sub(then) as f64 / ran as f64;
        match trial.open {
            true => trial.with.push(pace),
            false => trial.without.push(pace),
        }
        // Code that is off and counts steps all the same is in a frame that did
        // not leave it: this trial can say nothing.
        let counted = program.counted_by(func).saturating_sub(trial.counted);
        let void = !trial.open && counted > ran / 10;
        let known = match void {
            true => Some(false),
            false if rule.gives_up => {
                (!trial.with.is_empty() && !trial.without.is_empty()).then_some(true)
            }
            false => trial.look(),
        };
        let Some(slower) = known else {
            // The other of the pair, or the first of the next.
            trial.second = !trial.second;
            trial.open = match trial.second {
                true => !trial.open,
                false => draw(),
            };
            trial.since = None;
            program.runs_native(func, trial.open.then_some(rule.turn));
            self.due = steps;
            return (true, true);
        };
        match slower {
            true => program.gives_up(func),
            false => program.runs_native(func, Some(SLICE)),
        }
        let (with, without) = (ranks::median(&trial.with), ranks::median(&trial.without));
        if !void {
            state.told.push(Tried {
                func,
                given_up: slower,
                ratio: (with / without * 1000.0).round() as u32,
                at: steps,
            });
        }
        // As long as it took, `rests` times over, at the pace it goes on at.
        let took = now.saturating_sub(trial.began.1) as f64;
        let pace = if slower { without } else { with }.max(f64::MIN_POSITIVE);
        let alone = (took * rule.rests as f64 / pace) as u64;
        self.due = steps.saturating_add(alone.max(steps.saturating_sub(trial.began.0)));
        state.on = None;
        (true, true)
    }
}

impl Trial {
    /// Where the turns have come to a look: `Some` with whether the run is
    /// slower with the native code, when that is decided.
    fn look(&self) -> Option<bool> {
        let turns = self.with.len();
        if turns != self.without.len() || !LOOKS.contains(&turns) {
            return None;
        }
        let chance = |first: &[f64], second: &[f64], longer: f64| {
            let first = first.iter().map(|pace| pace * longer).collect();
            let second = second.to_vec();
            ranks::second_is_larger(&[Group { first, second }])
        };
        if chance(&self.without, &self.with, MARGIN) < SLOWER_AT {
            return Some(true);
        }
        let faster = chance(&self.with, &self.without, 1.0) < FASTER_AT;
        (faster || Some(&turns) == LOOKS.last()).then_some(false)
    }
}

/// What the run's trials came to, in their order.
pub(crate) fn told(interp: &Interp) -> &[Tried] {
    let state = interp.trying.as_ref().and_then(|t| t.state.as_deref());
    state.map_or(&[], |state| &state.told)
}

/// One draw out of two.
fn draw() -> bool {
    let mut byte = [0u8];
    getrandom::getrandom(&mut byte).is_err() || byte[0] & 1 == 1
}

/// The nanoseconds a processor has worked on this thread
/// ([`crate::burn::paces::worked`]). A test's clock goes by the steps, `steps` of
/// them so far, and by whether the function that is tried is `open`.
fn clock(steps: u64, open: bool) -> Option<u64> {
    #[cfg(test)]
    if let Some(now) = tests::clock_now(steps, open) {
        return Some(now);
    }
    let _ = (steps, open);
    crate::burn::paces::worked()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::cell::Cell;

    /// A test's clock: what a step takes with the function's native code and
    /// without it, and the count and the time it was last asked at.
    #[derive(Clone, Copy)]
    struct Clock {
        open: u64,
        closed: u64,
        at: (u64, u64),
        asked: u64,
    }

    thread_local! {
        static CLOCK: Cell<Option<Clock>> = const { Cell::new(None) };
        static RULE_NOW: Cell<Option<Rule>> = const { Cell::new(None) };
    }

    /// The trials of a run a test starts: by [`trying`]'s rule inside it.
    pub(crate) fn a_runs(may: fn() -> bool) -> Trying {
        Trying::new(may, RULE_NOW.with(Cell::get))
    }

    pub(super) fn clock_now(steps: u64, open: bool) -> Option<u64> {
        let mut clock = CLOCK.with(Cell::get)?;
        let pace = if open { clock.open } else { clock.closed };
        clock.asked += 1;
        // Now and then the machine does something else for a while, and no two
        // turns are quite the same.
        let slow = if clock.asked % 14 == 0 { 2 } else { 1 };
        let took = (steps - clock.at.0) * pace * slow + clock.asked % 3;
        clock.at = (steps, clock.at.1 + took);
        CLOCK.with(|c| c.set(Some(clock)));
        Some(clock.at.1)
    }

    /// `f` with trials in turns of `turn` steps, the first after ten of them
    /// and each other as soon again, of every function that could be tried, by
    /// a clock on which a step takes `open` with its native code and `closed`
    /// without.
    pub(crate) fn trying<T>(turn: u32, paces: (u64, u64), f: impl FnOnce() -> T) -> T {
        trying_what_is_worth(u64::MAX, turn, paces, f)
    }

    /// [`trying`], of the functions that did one step in `worth` of the run's.
    pub(crate) fn trying_what_is_worth<T>(
        worth: u64,
        turn: u32,
        (open, closed): (u64, u64),
        f: impl FnOnce() -> T,
    ) -> T {
        let rule = Rule {
            turn,
            first: u64::from(turn) * 10,
            rests: 0,
            worth,
            gives_up: false,
        };
        RULE_NOW.with(|r| r.set(Some(rule)));
        let clock = Clock {
            open,
            closed,
            at: (0, 0),
            asked: 0,
        };
        CLOCK.with(|c| c.set(Some(clock)));
        let out = f();
        RULE_NOW.with(|r| r.set(None));
        CLOCK.with(|c| c.set(None));
        out
    }

    fn trial(with: &[f64], without: &[f64]) -> Trial {
        Trial {
            func: 0,
            open: true,
            second: false,
            since: None,
            counted: 0,
            began: (0, 0),
            with: with.to_vec(),
            without: without.to_vec(),
        }
    }

    #[test]
    fn native_code_is_given_up_when_it_is_slower_and_not_when_it_is_the_same() {
        let fast = [10.0, 10.2, 9.9, 10.1, 10.3, 10.0];
        let slow = [12.0, 12.4, 11.9, 12.1, 12.2, 12.0];
        assert_eq!(trial(&slow, &fast).look(), Some(true));
        assert_eq!(trial(&fast, &slow).look(), Some(false));
        // Four turns each are enough to keep it, and not to give it up.
        assert_eq!(trial(&fast[..4], &slow[..4]).look(), Some(false));
        assert_eq!(trial(&slow[..4], &fast[..4]).look(), None);
        // Nobody can tell yet, and at the last look that is enough to keep it.
        assert_eq!(trial(&fast, &fast).look(), None);
        assert_eq!(trial(&[10.0; 14], &[10.0; 14]).look(), Some(false));
        // Half a hundredth is no loss, whatever the ranks say.
        let bit = fast.map(|pace| pace * 1.005);
        assert_eq!(trial(&bit, &[9.9; 6]).look(), None);
        // Between two looks nobody looks, nor with one side a turn ahead.
        assert_eq!(trial(&slow[..5], &fast[..5]).look(), None);
        assert_eq!(trial(&slow, &fast[..5]).look(), None);
    }

    #[test]
    fn a_suite_says_its_rule() {
        let read = |said: &str| Rule::read(said).map(|r| (r.turn, r.first, r.gives_up));
        assert_eq!(read("5:10"), Some((5, 10, false)));
        assert_eq!(read("1:0:give-up"), Some((1, 0, true)));
        for wrong in [
            "",
            "5",
            "5:",
            ":5",
            "5:x",
            "5:1:",
            "5:1:keep",
            "5:1:give-up:1",
            "-1:2",
        ] {
            assert_eq!(read(wrong), None, "{wrong:?}");
        }
    }

    #[test]
    fn a_draw_goes_both_ways() {
        let drawn: Vec<bool> = (0..64).map(|_| draw()).collect();
        assert!(drawn.contains(&true) && drawn.contains(&false), "{drawn:?}");
    }
}
