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
//! **A function the compiler's rule refused is tried too** (decision 0023).
//! The rule that says what pays is a model's, and its "no" is never checked by
//! anything above: there is no native code to time. So an entry may hold one
//! body that no rule asked for ([`crate::burn::nativecache::Head::tries`]). A
//! run that has it keeps that function on its bytecode, tries it before any
//! other, and soon: after [`Rule::soon`] steps, where the others wait half a
//! billion. The answer goes the other way round. A function that has its code
//! keeps it unless the run is slower with it; a refused one gets it only where
//! the run is faster with it, and otherwise stays where the model put it. What
//! came of it is the run's to say at its end ([`refused`]), and the kept
//! profile's mark is made of that.
//!
//! **The native code as a whole is checked in parts of a run** ([`Check`]; decision 0012).
//! Whether a script is faster with its native code its own runs say, and somebody has to
//! have run on the bytecode for that. A whole run takes thirty times as long there where the
//! native code is good. So a run has all of it off for a moment now and then, a fiftieth of
//! its time at the most, and reckons what it would have taken without.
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
    /// The steps it goes on for before it tries a function the compiler's
    /// rule refused, whose body the entry holds to be tried.
    soon: u64,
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
    /// No function is tried: the whole of the native code is off and on again,
    /// one part right after the other to the run's end. For the suites.
    whole: bool,
}

impl Rule {
    /// The rule of a suite's runs, `<turn>:<first>`, `<turn>:<first>:give-up` or
    /// `<turn>:<first>:whole` ([`Rule`]'s fields of these names): every function
    /// that can be tried is, one right after the other, or all are at once.
    pub(crate) fn read(said: &str) -> Option<Rule> {
        let mut parts = said.split(':');
        let (turn, first) = (parts.next()?, parts.next()?);
        let (gives_up, whole) = match (parts.next(), parts.next()) {
            (None, _) => (false, false),
            (Some("give-up"), None) => (true, false),
            (Some("whole"), None) => (false, true),
            _ => return None,
        };
        let first = first.parse().ok()?;
        Some(Rule {
            turn: turn.parse().ok()?,
            first,
            soon: first,
            rests: 0,
            worth: u64::MAX,
            gives_up,
            whole,
        })
    }
}

/// A turn is a fraction of a millisecond to a few of them, by what a step does,
/// and a trial at most 28 turns. The first comes after half a billion steps, a
/// second or more, and after each the run has two hundred times as long for
/// itself. So trials are a two-hundredth of what a run does, and one frame of a
/// game in two hundred is in one: no 99th percentile can tell.
///
/// A function the rule refused is tried after eight turns' worth of steps, a
/// million: the start of a run is over by then (its modules read, its tables
/// built), and what follows is the work the function is hot in. It is not
/// later because a try is asked only of a run that holds a whole trial twice
/// ([`holds_a_trial_twice`]): a run that is as long as the one that asked has
/// its answer in its first half.
const RULE: Rule = Rule {
    turn: 1 << 17,
    first: 1 << 29,
    soon: 1 << 20,
    rests: 200,
    worth: 50,
    gives_up: false,
    whole: false,
};

/// The turns each side has when they are compared, and at the last of these the
/// trial is over.
const LOOKS: [usize; 4] = [4, 6, 9, LAST_LOOK];

/// The turns each side has at the last look.
const LAST_LOOK: usize = 14;

/// The steps a trial of a refused function takes at the most, from the run's
/// first: the wait, and the turns of the last look, each a turn's steps and two
/// stops more (the one that ends it comes up to a sample late, and one more
/// passes before the other side's code is all that runs).
pub(crate) const A_WHOLE_TRIAL: u64 =
    RULE.soon + 2 * (LAST_LOOK as u64) * (RULE.turn as u64 + 2 * super::feedback::APART);

/// A run of `steps` steps holds a whole trial twice: one as long has a trial's
/// answer by its middle, and is on the faster path for the rest. A try is asked
/// only of such a run (decision 0023).
pub(crate) const fn holds_a_trial_twice(steps: u64) -> bool {
    steps >= 2 * A_WHOLE_TRIAL
}

/// The native code is slower where the run is slower with it than without, every
/// turn made this much longer; and a refused function's is faster where the run
/// is faster with it, the turns with it made so much longer.
const MARGIN: f64 = 1.01;

/// The steps a body is given at a time where a run that is checked begins, and the most it's
/// given: as many as take half a millisecond, so that the run comes by often enough for a
/// stretch without native code to begin ([`goes_by_time`]). A step that has the runtime
/// do much takes a hundred times as long as one that adds two numbers.
pub(crate) const CHECKED: u32 = 1 << 14;
const MOST_CHECKED: u32 = 1 << 17;

/// When the first stretch may begin: so many milliseconds into the run, and up to twice as
/// many more, as is drawn.
const FIRST_STRETCH: f64 = 10.0;

/// A stretch times so many parts of so many steps, and the middle one of them counts. A step
/// that takes as long as thousands of others is work of the runtime's, a sort say, which takes
/// as long with the native code. The bytecode is not to look dearer for it.
///
/// Nor is the native code. So its steps are timed in the same way right in front, before
/// anything is off, and what counts is how far the two middle ones are apart. (What the run has
/// taken for all of its steps holds every sort there was, and the middle part none.)
///
/// The steps have to be the same count wherever a stretch begins: if it went by the clock, or by
/// what a step took just before, the dear steps would speak for more than there are of them.
/// There are fewer only where a step takes long with the native code too: as many in a stretch
/// as take so many milliseconds there, and never fewer in a part than the least.
const PARTS: u64 = 8;
const PART: u64 = 1 << 10;
const LONGEST: f64 = 0.3;
const FEWEST: u64 = 1 << 5;

/// In front of the bytecode's so many parts go by untimed. The native code had the caches for
/// itself, and the bytecode's own code and data have to come back: a step takes twice as long at
/// first, and still a fifth longer after 8,000 steps where a script does many different things.
const UNTIMED: u64 = 16;

/// Behind a stretch the run has so many times as long for itself as it cost, or an eighth of its
/// time so far where that is more; give or take half of it, as is drawn. What it cost is what it
/// took beyond what the native code takes, but no less than a fifth of it all.
const APART: f64 = 50.0;
const OF_ITS_TIME: f64 = 8.0;
const COSTS: f64 = 0.2;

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
    /// The entry the run started with holds a body to be tried: the first look
    /// comes soon.
    expects: bool,
    /// The native code as a whole is checked, in parts of the run.
    check: Option<Box<Check>>,
    state: Option<Box<State>>,
}

/// A run's check of its native code as a whole (decision 0012). At places that are drawn all
/// of it is off for a stretch, and what a step takes there is what each step since the last
/// stretch would have taken. What they took with the native code the run knows of itself.
///
/// The places are drawn by the count of steps and not by the clock, or the dear steps would
/// speak for the cheap ones. A script may do one thing first and another later, so the
/// stretches go on, further and further apart the longer the run goes on.
#[derive(Default)]
struct Check {
    /// The build that is checked.
    build: usize,
    /// The count at which the next stretch begins, or the clock where that comes first: the
    /// steps may have got much dearer. 0 before the run was looked at, and no count before
    /// [`FIRST_STRETCH`].
    due: (u64, u64),
    on: Option<Stretch>,
    /// What the next sample was owed when its functions went off.
    owed: u64,
    /// The count and the clock at the first look, and the count at the end of the last stretch.
    began: (u64, u64),
    until: u64,
    /// How much longer the steps between the two would have taken without native code, by the
    /// stretches in them, and how many these are.
    longer: f64,
    stretches: usize,
    /// The run goes on for so long that it tries its functions one by one from here on, or it
    /// can have no stretches.
    is_over: bool,
}

/// A stretch of a run: a moment as it is, and one without its native code.
struct Stretch {
    /// The functions that are off, once they are.
    funcs: Vec<usize>,
    /// The count and the clock when they went off, and what a step had taken in the middle one
    /// of the parts before that. `None` while these are timed.
    off: Option<((u64, u64), f64)>,
    /// The steps of a part.
    part: u64,
    /// The count and the clock where this part began. What ran before the first belongs to
    /// neither side.
    since: Option<(u64, u64)>,
    /// What a step took in each part that is over.
    paces: Vec<f64>,
    /// The count where the timing began, and what the functions' native code had counted
    /// there: a frame may have stayed in it.
    counted: (u64, u64),
}

#[derive(Default)]
struct State {
    /// The build whose functions are tried, and those that were.
    build: usize,
    tried: Vec<usize>,
    on: Option<Trial>,
    /// What each trial came to.
    told: Vec<Tried>,
    /// The function the compiler's rule refused, and how its trial stands.
    refused: Option<Refused>,
}

/// A function the compiler's rule refused native code, whose body an entry
/// holds to be tried, in one run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Refused {
    pub(crate) func: usize,
    pub(crate) stands: Stands,
}

/// How the trial of a refused function stands in a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stands {
    /// The kept profile had its answer, and the run went by it: on its native
    /// code (`true`) or on its bytecode. Nothing was tried.
    Held(bool),
    /// It cannot be tried: its body did not load, or a frame that left it
    /// would not get back within a turn. It stays on its bytecode.
    CannotBe,
    /// The trial is on.
    Began,
    /// The run ended, or the trial could say nothing, before there was an
    /// answer. It stays on its bytecode.
    Unanswered,
    /// The answer: the run was faster with its native code, or not. `ratio`
    /// is the run's time a step with it over its time without, in
    /// thousandths, and `at` the steps the run had counted.
    Came { faster: bool, ratio: u32, at: u64 },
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
    /// The pace of each turn, in nanoseconds a step (on Windows, cycles).
    with: Vec<f64>,
    without: Vec<f64>,
    /// The function is one the compiler's rule refused: it has its native code
    /// from here on only where the run is faster with it.
    refused: bool,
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
            expects: false,
            check: rule.filter(|rule| rule.whole).map(|_| Box::default()),
            state: None,
        }
    }

    /// The whole of the run's native code is being checked.
    pub(crate) fn is_checked(&self) -> bool {
        self.check.as_ref().is_some_and(|check| !check.is_over)
    }

    /// [`Trying::new`], for a run whose native code as a whole is to be `checked`.
    pub(crate) fn checking(mut self, checked: bool) -> Trying {
        if checked {
            self.check.get_or_insert_with(Default::default);
        }
        self
    }

    /// [`Trying::new`], for a run whose entry holds a body to be tried
    /// (`expects`): it looks soon.
    pub(crate) fn expecting(mut self, expects: bool) -> Trying {
        self.expects = expects;
        self
    }

    /// The function this look would begin the trial of, where it is the one
    /// the entry holds to be tried: whoever looks reads the kept profile's
    /// word on it first. `None` before the run's trials have begun, so that a
    /// run that ends early reads nothing.
    fn would_try(&self, program: &Program) -> Option<usize> {
        let state = self.state.as_deref()?;
        if state.build != program.builds.get() || state.on.is_some() {
            return None;
        }
        let func = program.to_be_tried()?;
        (!state.tried.contains(&func)).then_some(func)
    }
}

/// The run is at a stop, some 16,000 steps after the last or later: is
/// something of a trial due? `true` where what a function has is not what it
/// had: whoever runs a frame looks again.
#[inline]
pub(super) fn at_a_stop(interp: &mut Interp, program: &Rc<Program>) -> bool {
    match &interp.trying {
        Some(trying) if trying.is_checked() || interp.steps() >= trying.due => {}
        _ => return false,
    }
    // Whatever asks for more puts it back.
    let Some(mut trying) = interp.trying.take() else {
        return false;
    };
    // One thing at a time: no function is tried while the whole is checked.
    if let Some(check) = trying.check.as_mut().filter(|check| !check.is_over) {
        let was_off = check.is_off();
        let changed = check.look(interp.steps(), program, &trying.rule);
        if check.is_over && !trying.rule.whole {
            program.in_slices(SLICE);
        }
        // Without its native code the run takes no samples, and comes by after a stretch.
        // Nothing else moves the stop on that it stands at. What the next sample was owed in
        // front of that it's owed behind it, so a stretch costs them its own steps and no more.
        match (check.stops_after(&trying.rule), was_off) {
            (Some(steps), true) => interp.comes_by_after(steps),
            (Some(steps), false) => {
                check.owed = interp.sample_owed();
                interp.comes_by_after(steps);
            }
            (None, true) => interp.comes_by_after(check.owed),
            (None, false) => {}
        }
        if let Some(at) = check.has_to_come_by(interp.steps(), &trying.rule) {
            interp.comes_by_at(at);
        }
        interp.trying = Some(trying);
        return changed;
    }
    // How the kept profile says the trial of a refused function stands: read
    // once, when its trial is due.
    let kept = trying
        .would_try(program)
        .map(|func| super::feedback::kept_tried(interp, func));
    let sampled = |func: usize| super::feedback::steps_on_bytecode(interp, func);
    let (goes_on, changed) = trying.look(interp.steps(), program, &sampled, kept);
    if goes_on {
        interp.trying = Some(trying);
    }
    changed
}

impl Trying {
    /// What is due at the count `steps`: whether the run may still try
    /// something later, and whether a function has other code than before.
    /// `sampled` is what a function did on its bytecode. `kept` is the kept
    /// profile's word on the function the entry holds to be tried, where
    /// whoever looks has read it ([`Trying::would_try`]): `Some(None)` where no
    /// word can be had, and no answer could be kept.
    #[cold]
    #[inline(never)]
    fn look(
        &mut self,
        steps: u64,
        program: &Program,
        sampled: &dyn Fn(usize) -> u64,
        kept: Option<Option<cig_native::profile::Tried>>,
    ) -> (bool, bool) {
        let rule = self.rule;
        let build = program.builds.get();
        // A body that is there to be tried is tried soon.
        let pending = program.to_be_tried();
        let wait = match self.expects || pending.is_some() {
            true => rule.soon,
            false => rule.first,
        };
        let state = match &mut self.state {
            Some(state) if state.build == build => state,
            Some(state) => {
                // Another build came: from the start, with all of its functions.
                state.build = build;
                state.tried.clear();
                state.on = None;
                self.due = steps.saturating_add(wait);
                return (true, false);
            }
            None if self.due == 0 || !program.native_loaded() => {
                self.due = steps.saturating_add(wait);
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
        self.expects = false;
        if let (None, Some(func)) = (&state.on, pending) {
            if !state.tried.contains(&func) {
                let Some(kept) = kept else {
                    // The kept profile's word first: at the next stop.
                    self.due = steps;
                    return (true, false);
                };
                state.tried.push(func);
                let answer = kept.map(cig_native::profile::Tried::answer);
                let stands = match answer {
                    // No word can be had, so no answer could be kept: it
                    // stays where the model put it, and nothing is said.
                    None => None,
                    Some(Some(true)) => {
                        program.lets_go(func);
                        program.runs_native(func, Some(SLICE));
                        Some(Stands::Held(true))
                    }
                    Some(Some(false)) => Some(Stands::Held(false)),
                    Some(None) if !program.can_be_tried(func) => Some(Stands::CannotBe),
                    Some(None) => Some(Stands::Began),
                };
                state.refused = stands.map(|stands| Refused { func, stands });
                if stands != Some(Stands::Began) {
                    self.due = steps.saturating_add(rule.first);
                    return (true, stands == Some(Stands::Held(true)));
                }
                program.lets_go(func);
                let trial = state.on.insert(Trial {
                    func,
                    open: draw(),
                    second: false,
                    since: None,
                    counted: 0,
                    began: (steps, now),
                    with: Vec::new(),
                    without: Vec::new(),
                    refused: true,
                });
                program.runs_native(func, trial.open.then_some(rule.turn));
                self.due = steps;
                return (true, true);
            }
        }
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
                refused: false,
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
            // A function that has its code keeps it, and a refused one has
            // none: either is where it was.
            true => Some(trial.refused),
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
        match (slower, trial.refused) {
            // It is where the model put it, and its body's ways in are not
            // closed: nothing of its guesses failed, and the kept profile
            // is to hold no such mark of it.
            (true, true) => program.runs_native(func, None),
            (true, false) => program.gives_up(func),
            (false, _) => program.runs_native(func, Some(SLICE)),
        }
        let (with, without) = (ranks::median(&trial.with), ranks::median(&trial.without));
        let ratio = (with / without * 1000.0).round() as u32;
        match (trial.refused, void) {
            (true, true) => {
                let stands = Stands::Unanswered;
                state.refused = Some(Refused { func, stands });
            }
            (true, false) => {
                let (faster, at) = (!slower, steps);
                let stands = Stands::Came { faster, ratio, at };
                state.refused = Some(Refused { func, stands });
            }
            (false, true) => {}
            (false, false) => state.told.push(Tried {
                func,
                given_up: slower,
                ratio,
                at: steps,
            }),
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

impl Check {
    /// What is due at the count `steps`: whether the functions have other code than before.
    #[cold]
    #[inline(never)]
    fn look(&mut self, steps: u64, program: &Program, rule: &Rule) -> bool {
        let build = program.builds.get();
        let Some(now) = clock(steps, !self.is_off()) else {
            self.is_over = true;
            return false;
        };
        if self.due == (0, 0) || self.build != build {
            // Another build has all of its functions, and is checked from the start. The clock
            // is the thread's, and began with the run.
            let first = (FIRST_STRETCH * crate::burn::paces::A_MILLISECOND as f64) as u64;
            let from = if self.due == (0, 0) { 0 } else { now };
            *self = Check {
                build,
                due: match rule.whole {
                    true => (rule.first, u64::MAX),
                    false => (u64::MAX, from + first),
                },
                began: (steps, now),
                until: steps,
                ..Check::default()
            };
            return false;
        }
        let Some(stretch) = &mut self.on else {
            let a_step = self.takes((steps, now));
            if !rule.whole {
                goes_by_time(a_step, program);
                self.is_over = steps >= rule.first;
            }
            if self.due.0 == u64::MAX && now >= self.due.1 {
                let first = FIRST_STRETCH * crate::burn::paces::A_MILLISECOND as f64;
                self.due = in_a_while((steps, now), 2.0 * first * drawn_part(), a_step);
            }
            let waits = steps < self.due.0 && now < self.due.1;
            if waits || self.is_over || !program.native_loaded() {
                return false;
            }
            let Some(funcs) = program.to_check() else {
                self.is_over = true;
                return false;
            };
            if funcs.is_empty() {
                return false;
            }
            #[cfg(test)]
            tests::LATE.with(|all| all.borrow_mut().push(steps.saturating_sub(self.due.0)));
            let fits = LONGEST * crate::burn::paces::A_MILLISECOND as f64 / a_step;
            // A suite has them off at once: it's their turn, and it times nothing.
            if rule.whole {
                program.all_run_native(&funcs, None);
            }
            self.on = Some(Stretch {
                funcs,
                off: rule.whole.then_some(((steps, now), a_step)),
                part: PART.min(fits as u64 / PARTS).max(FEWEST),
                since: None,
                paces: Vec::new(),
                counted: (0, 0),
            });
            return rule.whole;
        };
        let Some((from, then)) = stretch.since else {
            stretch.counted = (steps, program.counted_by_all(&stretch.funcs));
            // The count itself takes a little, where there are many functions.
            let has_code = stretch.off.is_none();
            stretch.since = clock(steps, has_code).map(|now| (steps, now));
            return false;
        };
        // The run comes by behind a part ([`Check::stops_after`]), or later.
        let ran = steps.saturating_sub(from);
        if rule.whole && ran < u64::from(rule.turn) {
            return false;
        }
        let pace = now.saturating_sub(then) as f64 / ran.max(1) as f64;
        stretch.paces.push(pace);
        if !rule.whole && (stretch.paces.len() as u64) < PARTS {
            stretch.since = Some((steps, now));
            return false;
        }
        stretch.paces.sort_by(f64::total_cmp);
        let middle = (stretch.paces.len() - 1) / 2;
        let middle = stretch.paces.get(middle).copied().unwrap_or(pace);
        let Some((off, with)) = stretch.off else {
            // So much for the run as it is, and now without.
            program.all_run_native(&stretch.funcs, None);
            stretch.off = Some(((steps, now), middle));
            stretch.since = None;
            stretch.paces.clear();
            return true;
        };
        let without = middle;
        let (from, before) = stretch.counted;
        let ran = steps.saturating_sub(from);
        #[cfg(test)]
        tests::STRETCHES.with(|all| all.borrow_mut().push(ran));
        let counted = program.counted_by_all(&stretch.funcs);
        if counted.saturating_sub(before) <= ran / 10 {
            // Those that were on the bytecode have taken that long.
            self.longer += off.0.saturating_sub(self.until) as f64 * (without - with);
            self.until = steps;
            self.stretches += 1;
        }
        program.all_run_native(&stretch.funcs, Some(program.slice.get()));
        self.on = None;
        self.due = match rule.whole {
            true => (steps.saturating_add(u64::from(rule.turn)), u64::MAX),
            false => self.rests(off, (steps, now)),
        };
        true
    }

    /// What a step has taken in this run so far.
    fn takes(&self, (steps, now): (u64, u64)) -> f64 {
        let lived = now.saturating_sub(self.began.1).max(1) as f64;
        lived / steps.saturating_sub(self.began.0).max(1) as f64
    }

    /// When the stretch behind one that began at `off` is due.
    fn rests(&self, off: (u64, u64), (steps, now): (u64, u64)) -> (u64, u64) {
        let took = now.saturating_sub(off.1) as f64;
        let with = steps.saturating_sub(off.0) as f64 * self.takes(off);
        let cost = (took - with).max(took * COSTS);
        let lived = now.saturating_sub(self.began.1) as f64;
        let rests = (cost * APART).max(lived / OF_ITS_TIME) * (0.5 + drawn_part());
        in_a_while((steps, now), rests, self.takes((steps, now)))
    }

    /// The count behind `steps` at which the run has to come by, in the middle of whatever it
    /// does then. A stretch that was due and could not begin, since no function had been in its
    /// machine code, holds none of them back: the run looks again in a while.
    fn has_to_come_by(&self, steps: u64, rule: &Rule) -> Option<u64> {
        // The parts in front of a stretch are the machine code's.
        if let Some(stretch) = self.on.as_ref().filter(|stretch| stretch.off.is_none()) {
            return Some(steps.saturating_add(stretch.part));
        }
        let waits = !self.is_over && self.on.is_none() && self.due.0 != u64::MAX;
        let a_while = match rule.whole {
            true => rule.turn,
            false => CHECKED,
        };
        waits.then_some(match self.due.0 > steps {
            true => self.due.0,
            false => steps.saturating_add(u64::from(a_while)),
        })
    }

    /// All of the native code is off.
    fn is_off(&self) -> bool {
        self.on
            .as_ref()
            .is_some_and(|stretch| stretch.off.is_some())
    }

    /// How many steps the run goes on for before it comes by again while its native code is off.
    /// `None` while it's on.
    fn stops_after(&self, rule: &Rule) -> Option<u64> {
        let stretch = self.on.as_ref().filter(|stretch| stretch.off.is_some())?;
        Some(match (rule.whole, stretch.since) {
            (true, _) => u64::from(rule.turn),
            (false, None) => stretch.part * UNTIMED,
            (false, Some(_)) => stretch.part,
        })
    }
}

/// The count of steps that is reached in `a_while`, where one takes `a_step`, and the clock when
/// it takes far longer than that.
fn in_a_while((steps, now): (u64, u64), a_while: f64, a_step: f64) -> (u64, u64) {
    let after = (a_while / a_step) as u64;
    // One less than all there are: that says no count is known.
    let at = steps.saturating_add(after).min(u64::MAX - 1);
    (at, now.saturating_add((a_while * 4.0) as u64))
}

/// The machine code is given as many steps at a time as take half a millisecond, where one takes
/// `a_step`.
fn goes_by_time(a_step: f64, program: &Program) {
    let fits = crate::burn::paces::A_MILLISECOND as f64 / 2.0 / a_step;
    let fits = (fits as u32).clamp(CHECKED, MOST_CHECKED);
    let has = program.slice.get();
    // Each body is told, so not for a little.
    if fits / 2 >= has || fits <= has / 2 {
        program.in_slices(fits);
    }
}

/// All of the run's native code is off for a moment.
pub(super) fn has_all_off(interp: &Interp) -> bool {
    let check = interp
        .trying
        .as_ref()
        .and_then(|trying| trying.check.as_ref());
    check.is_some_and(|check| check.is_off())
}

/// How much longer this run would have taken without its native code, by the stretches it had
/// without: nanoseconds, or on Windows cycles. `None` where it had none.
pub(crate) fn longer_without(interp: &Interp) -> Option<f64> {
    let check = interp.trying.as_ref()?.check.as_ref()?;
    let known = check.until.saturating_sub(check.began.0) as f64;
    let all = interp.steps().saturating_sub(check.began.0) as f64;
    (check.stretches != 0 && known > 0.0).then(|| check.longer * all / known)
}

/// Evenly drawn between 0 and 1, and 0 where the system gives no random number.
fn drawn_part() -> f64 {
    let mut bytes = [0u8; 4];
    match getrandom::getrandom(&mut bytes) {
        Ok(()) => f64::from(u32::from_le_bytes(bytes)) / f64::from(u32::MAX),
        Err(_) => 0.0,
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
        // One the rule refused has to be faster by as much as one that has its
        // code may be slower: two sides that are the same differ by a little
        // in any four looks, and a gain that small is not worth a body.
        let margin = if self.refused { MARGIN } else { 1.0 };
        let faster = chance(&self.with, &self.without, margin) < FASTER_AT;
        let last = Some(&turns) == LOOKS.last();
        match (faster, last) {
            (true, _) => Some(false),
            // Nobody could tell. A function that has its native code keeps
            // it; one the rule refused gets it only for a gain that shows.
            (false, true) => Some(self.refused),
            (false, false) => None,
        }
    }
}

/// What the run's trials came to, in their order.
pub(crate) fn told(interp: &Interp) -> &[Tried] {
    let state = interp.trying.as_ref().and_then(|t| t.state.as_deref());
    state.map_or(&[], |state| &state.told)
}

/// How the trial of the function the compiler's rule refused stands in this
/// run, where its entry holds one to be tried and the run came to it.
pub(crate) fn refused(interp: &Interp) -> Option<Refused> {
    let state = interp.trying.as_ref().and_then(|t| t.state.as_deref());
    state.and_then(|state| state.refused)
}

/// The run has ended: a trial of a refused function that is still on has no
/// answer, and counts as one that had none.
pub(crate) fn ends(interp: &mut Interp) {
    let state = interp.trying.as_mut().and_then(|t| t.state.as_deref_mut());
    if let Some(refused) = state.and_then(|state| state.refused.as_mut()) {
        if refused.stands == Stands::Began {
            refused.stands = Stands::Unanswered;
        }
    }
}

/// A try costs a question, and the bytecode a script has run in the function
/// in doubt is what says a question is worth it. A try is asked once that is
/// this many times what a question costs, in the mean (decision 0023).
pub(crate) const BUDGET: u64 = 100;

/// Whether a try is asked of a run that did `on_bytecode` steps on the
/// bytecode of the function in doubt, where a question costs `costs` steps:
/// with the chance `on_bytecode / (BUDGET x costs)`, and always where that
/// is one or more.
///
/// So a script's runs spend [`BUDGET`] times a question's cost on that
/// bytecode, in the mean, before one asks, however that is spread over
/// short runs and long ones, and no run writes a count to know it.
pub(crate) fn draws(on_bytecode: u64, costs: u64) -> bool {
    let of = costs.saturating_mul(BUDGET).max(1);
    on_bytecode >= of || drawn_below(of) < on_bytecode
}

/// The variable [`drawn_below`] reads.
const DRAW_ENV: &str = "CIG_INTERNAL_TRY_DRAW";

/// A number drawn evenly from those below `of`: the one draw behind a try.
/// A test says what is drawn: its own thread's value, or for a process
/// `CIG_INTERNAL_TRY_DRAW=<thousandths>`, which is that part of `of`. Unset
/// outside tests. Where the system gives no random number nothing is drawn
/// that asks.
fn drawn_below(of: u64) -> u64 {
    #[cfg(test)]
    if let Some(drawn) = tests::DRAWN.with(std::cell::Cell::get) {
        return drawn;
    }
    let part =
        |thousandths: u64| (u128::from(of) * u128::from(thousandths.min(1000)) / 1000) as u64;
    if let Some(said) = std::env::var_os(DRAW_ENV) {
        return said.to_str().and_then(|s| s.parse().ok()).map_or(of, part);
    }
    let mut bytes = [0u8; 8];
    match getrandom::getrandom(&mut bytes) {
        Ok(()) => u64::from_le_bytes(bytes) % of.max(1),
        Err(_) => of,
    }
}

/// One draw out of two.
fn draw() -> bool {
    let mut byte = [0u8];
    getrandom::getrandom(&mut byte).is_err() || byte[0] & 1 == 1
}

/// What a processor has worked on this thread, in nanoseconds or on Windows in
/// cycles ([`crate::burn::paces::worked`]): a trial holds one turn's to
/// another's, whatever the unit. A test's clock goes by the steps, `steps` of
/// them so far, and by whether the function that is tried is `open`.
pub(super) fn clock(steps: u64, open: bool) -> Option<u64> {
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
        dear: (u64, u64),
    }

    thread_local! {
        /// The steps of each stretch that a check timed without native code.
        pub(crate) static STRETCHES: std::cell::RefCell<Vec<u64>> =
            const { std::cell::RefCell::new(Vec::new()) };
        /// How many steps behind its count each stretch began.
        pub(crate) static LATE: std::cell::RefCell<Vec<u64>> =
            const { std::cell::RefCell::new(Vec::new()) };
        /// What [`drawn_below`] draws on this thread, where a test says.
        pub(crate) static DRAWN: Cell<Option<u64>> = const { Cell::new(None) };
        /// One step of so many takes so much longer on a test's clock, with native code or not:
        /// a sort, say.
        pub(crate) static DEAR: Cell<(u64, u64)> = const { Cell::new((u64::MAX, 0)) };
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
        let (one_of, takes) = clock.dear;
        let dear = (steps / one_of - clock.at.0 / one_of) * takes;
        clock.at = (steps, clock.at.1 + took + dear);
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
            soon: u64::from(turn) * 2,
            rests: 0,
            worth,
            gives_up: false,
            whole: false,
        };
        by(rule, (open, closed), f)
    }

    /// `f` with all of the native code off and on again in turns of `turn` steps, one after the
    /// other from the first step to the last.
    pub(crate) fn trying_the_whole<T>(turn: u32, paces: (u64, u64), f: impl FnOnce() -> T) -> T {
        let rule = Rule {
            turn,
            first: 0,
            whole: true,
            ..RULE
        };
        by(rule, paces, f)
    }

    /// What a nanosecond is by the clocks here: on Windows they count cycles, and what waits for
    /// a number of milliseconds waits for as many of those.
    const A_NANOSECOND: u64 = crate::burn::paces::A_MILLISECOND / 1_000_000;

    /// `f` by the rule of a user's runs, with a clock on which a step takes `paces.0` nanoseconds
    /// with native code and `paces.1` without. What [`DEAR`] says is in nanoseconds too.
    pub(crate) fn by_the_clock<T>((open, closed): (u64, u64), f: impl FnOnce() -> T) -> T {
        let (one_of, takes) = DEAR.with(Cell::get);
        DEAR.with(|dear| dear.set((one_of, takes * A_NANOSECOND)));
        let out = by(RULE, (open * A_NANOSECOND, closed * A_NANOSECOND), f);
        DEAR.with(|dear| dear.set((one_of, takes)));
        out
    }

    /// [`longer_without`] in nanoseconds, of a run by that clock.
    pub(crate) fn nanoseconds_longer(interp: &Interp) -> Option<f64> {
        longer_without(interp).map(|longer| longer / A_NANOSECOND as f64)
    }

    /// `f` with trials by `rule`, and a clock on which a step takes `open` with native code and
    /// `closed` without.
    pub(crate) fn by<T>(rule: Rule, (open, closed): (u64, u64), f: impl FnOnce() -> T) -> T {
        RULE_NOW.with(|r| r.set(Some(rule)));
        let clock = Clock {
            open,
            closed,
            at: (0, 0),
            asked: 0,
            dear: DEAR.with(Cell::get),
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
            refused: false,
        }
    }

    #[test]
    fn a_refused_function_gets_its_native_code_only_for_a_gain_that_shows() {
        let fast = [10.0, 10.2, 9.9, 10.1, 10.3, 10.0];
        let slow = [12.0, 12.4, 11.9, 12.1, 12.2, 12.0];
        let refused = |with: &[f64], without: &[f64]| Trial {
            refused: true,
            ..trial(with, without)
        };
        // Faster is yes as soon as it shows, and slower is no as soon.
        assert_eq!(refused(&fast, &slow).look(), Some(false));
        assert_eq!(refused(&fast[..4], &slow[..4]).look(), Some(false));
        assert_eq!(refused(&slow, &fast).look(), Some(true));
        // Where nobody can tell, the last look says no: what was there
        // before the trial stays, and that was the bytecode.
        assert_eq!(refused(&fast, &fast).look(), None);
        assert_eq!(refused(&[10.0; 14], &[10.0; 14]).look(), Some(true));
        assert_eq!(trial(&[10.0; 14], &[10.0; 14]).look(), Some(false));
        // Half a hundredth is no gain, whatever the ranks say, and two are.
        assert_eq!(refused(&[9.95; 14], &[10.0; 14]).look(), Some(true));
        assert_eq!(refused(&[9.95; 4], &[10.0; 4]).look(), None);
        assert_eq!(refused(&[9.8; 14], &[10.0; 14]).look(), Some(false));
        // Between two looks nobody looks.
        assert_eq!(refused(&fast[..5], &slow[..5]).look(), None);
    }

    #[test]
    fn the_shortest_run_a_try_is_asked_of_holds_a_whole_trial_twice() {
        // The wait and 28 turns, with two stops' slack each.
        let turn = u64::from(RULE.turn) + 2 * crate::vm::feedback::APART;
        assert_eq!(A_WHOLE_TRIAL, RULE.soon + 28 * turn);
        assert_eq!(A_WHOLE_TRIAL, 5_635_928);
        let twice = |steps: u64| holds_a_trial_twice(steps);
        assert!(!twice(2 * A_WHOLE_TRIAL - 1) && twice(2 * A_WHOLE_TRIAL));
        // The trial begins in the first half of such a run, and soon enough
        // that all of it fits there.
        const { assert!(RULE.soon < A_WHOLE_TRIAL && RULE.soon < RULE.first) };
        assert_eq!(RULE.soon, 8 * u64::from(RULE.turn));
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
        assert_eq!(read("3:2:whole"), Some((3, 2, false)));
        let whole = |said: &str| Rule::read(said).map(|r| r.whole);
        assert_eq!(
            (whole("3:2:whole"), whole("3:2")),
            (Some(true), Some(false))
        );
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
    fn a_try_is_asked_with_the_chance_its_bytecode_is_of_a_hundred_questions() {
        let costs = 655_240;
        let of = costs * BUDGET;
        let with = |drawn: u64, on: u64| {
            DRAWN.with(|d| d.set(Some(drawn)));
            let asked = draws(on, costs);
            DRAWN.with(|d| d.set(None));
            asked
        };
        // It is asked where the draw falls below the steps on the bytecode
        // in doubt, and at no other draw.
        assert!(with(0, 1) && !with(1, 1) && !with(0, 0));
        assert!(with(of / 4 - 1, of / 4) && !with(of / 4, of / 4));
        // At a hundred questions' worth and beyond there is nothing to draw.
        assert!(with(of - 1, of) && with(u64::MAX, of) && with(u64::MAX, of + 1));
        // The machine's own draws: a quarter of the budget asks a quarter of
        // the time, give or take, and no bytecode never asks.
        let asked = (0..4000).filter(|_| draws(of / 4, costs)).count();
        assert!((800..1200).contains(&asked), "{asked}");
        assert!((0..200).all(|_| !draws(0, costs)));
        // Costs that would overflow are no chance at all but for a run as
        // long.
        assert!(!with(5, 4) || draws(4, u64::MAX / 2) == with(5, 4));
    }

    #[test]
    fn a_draw_goes_both_ways() {
        let drawn: Vec<bool> = (0..64).map(|_| draw()).collect();
        assert!(drawn.contains(&true) && drawn.contains(&false), "{drawn:?}");
    }
}
