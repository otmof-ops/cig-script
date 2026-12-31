// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Native code for a run that is still running (decision 0015).
//!
//! A `cig run` that has run as much of its bytecode as a question to a
//! compiler costs hands over what it has seen so far, and goes on. When the
//! answer is there it takes it at its next sample ([`at_a_sample`]): the
//! program has another build of native code ([`Program::take_build`]), and the
//! frames that run are in it from the next call of a function with a body, or
//! from the next loop head a body can be entered at ([`super::Tier::over`]).
//! Nothing here waits for anything.
//!
//! Who is asked, by what process, and what may be taken is not decided here:
//! the command line gives a run the means ([`Asks`]), and a run that is given
//! none never asks. Only a run that takes samples can: it asks at one, and it
//! takes the answer at one.

use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, TryRecvError};

use cig_native::profile::Profile;

use super::feedback::{self, Built};
use super::{Frame, Program};
use crate::burn::nativecache::Head;
use crate::interp::Interp;

/// The builds of native code a run takes while it runs, at the most. A run
/// asks again when it has run as much of its bytecode again as it had when it
/// last did, so a run that takes this many has run 128 times what paid for the
/// first question, on bytecode alone.
pub(super) const MOST_BUILDS: usize = 8;

/// How many builds a run asks for as soon as it has the one before, where the compiler has a
/// processor of its own. What it asks about first is what was hot in its first milliseconds, and
/// much of the rest turns warm while that is compiled. The builds after these come as its
/// bytecode doubles, so that a run whose work changes much later still has some to take.
const AT_ONCE: usize = 3;

/// The stretches of a run's bytecode that are timed until it has native code: four million steps,
/// some fifty milliseconds. Each is as long as it is between two samples behind the first ones.
const MOST_TIMED: usize = 256;

/// As few of them say nothing.
const LEAST_TIMED: usize = 8;

/// The frames a question looks at, from the one on top: where a recursion is
/// deeper than this, its functions are among them.
const FRAMES: usize = 1_000;

/// What a run is given to ask with.
#[derive(Clone, Copy)]
pub(crate) struct Asks {
    /// What its samples have to count before it asks the first time.
    pub(crate) first: u64,
    /// What one of these takes by the run's clock: it has taken as much as the clock says, where
    /// that is more than its steps do. 0 where the steps alone say it.
    pub(crate) a_count: u64,
    /// The least it takes before a question where the two have one processor.
    pub(crate) alone: u64,
    /// The samples one function takes on its bytecode before the run asks
    /// for it to be tried, where the compiler's rule gave it no native code
    /// (decision 0023): a hundred times what a question costs. 0: never.
    pub(crate) a_try: u64,
    /// The native code it started with, as the entry's header has it.
    pub(crate) built: Option<Built>,
    pub(crate) whom: Whom,
    /// Whether the run and the compiler have one processor between them. Asked when a question
    /// is due, since it takes a look at the system, and most runs are over before.
    pub(crate) shares: fn(&Interp) -> bool,
}

/// Whom a run asks.
#[derive(Clone, Copy)]
pub(crate) enum Whom {
    /// A compiler, by this. `None` is a question that could not be asked.
    ACompiler(fn(&Interp, Question) -> Option<Asked>),
    /// Nobody: the tin has an entry, and the run takes it at the first sample
    /// it would ask at, and once more, as a build of its own, `again` samples
    /// later where that isn't 0. For the suites, which have a run go over to its
    /// native code at every place it can, and from one build to the next.
    TheTin {
        entry: fn(&[u8; 32]) -> Option<Entry>,
        again: u64,
    },
}

/// What a run asks about.
pub(crate) struct Question {
    /// What it found that the kept profile does not hold: to be kept before
    /// anybody is asked.
    pub(crate) news: Option<Profile>,
    /// The kept profile with that in it.
    pub(crate) stands: Profile,
    /// The functions it has a frame of now, by their index, ascending. One
    /// whose every call takes a typed entry has no body otherwise, and its
    /// frame, in the middle of a loop, makes no call any more: it needs a way
    /// into that loop.
    pub(crate) running: Vec<u32>,
    /// The function to be tried, where the run has nothing else to ask: the
    /// compiler's rule gave it no native code, and the run has spent a
    /// hundred times a question's cost on its bytecode (decision 0023).
    /// Asked for only where that compiler's verdict on the profile stands.
    pub(crate) tries: Option<u32>,
}

/// A question that was asked.
pub(crate) enum Asked {
    /// Somebody is at work on it. The answer comes here, once; where the other
    /// end is gone without one, nothing came of it.
    AtWork(Receiver<Came>),
    /// The run waited for the answer, as it was told to for a test or a
    /// benchmark that wants the same run every time.
    Answered(Came),
}

/// What came of a question.
pub(crate) enum Came {
    /// An entry of the native cache, its head read and checked by whoever
    /// waited for it.
    Entry(Box<Entry>),
    /// No native code: nothing pays, or something went wrong. The run may ask
    /// again.
    Nothing,
    /// There is nobody to ask, and there will not be in this run.
    Never,
}

/// An entry of the native cache a run can take.
pub(crate) struct Entry {
    pub(crate) head: Head,
    pub(crate) built: Built,
    /// The generator its header names.
    pub(crate) made_by: String,
}

/// How a run's questions stand: a part of its samples.
#[derive(Default)]
pub(super) struct Asking {
    /// What the run has to have taken when it asks next: 0 before it first did.
    next: u64,
    /// What it had taken at the last sample: what its samples counted, and before it had any
    /// native code what its clock says as such a count, where that's more.
    taken: u64,
    /// The answer it is to look for.
    awaited: Option<Receiver<Came>>,
    /// The profile it last asked about: what the native code that comes was
    /// made from. The tin may hold less, since not every question is one that
    /// keeps what the run saw.
    pub(super) about: Option<Profile>,
    /// Where the last sample was, by the count and by the clock, and what a step took from
    /// each to the next, for as long as the run has no native code.
    timed: Option<(u64, u64)>,
    /// The count at the last sample, whichever it was.
    last: u64,
    paces: Vec<f64>,
    /// What became of each question, for whoever asks what the run did.
    told: Vec<During>,
    /// The last build it took.
    took: Option<Took>,
}

/// One question a run asked while it ran.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct During {
    /// The steps the run had counted when it asked.
    pub(crate) asked_at: u64,
    /// The steps it had counted when it took native code for an answer.
    pub(crate) took_at: Option<u64>,
}

/// The native code a run took while it ran.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Took {
    pub(crate) built: Built,
    pub(crate) made_by: String,
    /// The bodies and the typed entries' rows in its tables.
    pub(crate) bodies: usize,
    pub(crate) entries: usize,
}

thread_local! {
    /// What the clock said when the run began.
    pub(crate) static START: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// A number of the experiment's.
pub(crate) fn switch(name: &'static str, or: u64) -> u64 {
    thread_local! {
        static SAID: std::cell::RefCell<Vec<(&'static str, u64)>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    SAID.with(|said| {
        let mut said = said.borrow_mut();
        if let Some((_, n)) = said.iter().find(|(is, _)| *is == name) {
            return *n;
        }
        let n = std::env::var(name)
            .ok()
            .and_then(|n| n.parse().ok())
            .unwrap_or(or);
        said.push((name, n));
        n
    })
}

/// The run took a sample of its own bytecode: an answer that is there is
/// taken, and where none is awaited and the run has run enough of its bytecode
/// since the last one, it asks.
///
/// While an answer is awaited this is one look at a queue at each sample, so
/// each 16,381 steps, and nothing else. `frames` are the machine's that took
/// the sample.
pub(super) fn at_a_sample(interp: &mut Interp, program: &Rc<Program>, frames: &[Frame]) {
    let Some(asks) = interp.asks else {
        return;
    };
    let steps = interp.steps();
    let quantum = interp.sampling().map_or(0, |(quantum, _, _)| quantum);
    let apart = interp.samples_apart();
    let Some(table) = interp.samples.as_deref_mut() else {
        return;
    };
    let mut taken = table.taken;
    let by_steps = taken;
    if asks.built.is_none() && program.builds.get() == 0 {
        // In a script that puts texts together, or sorts, a step takes ten times as long as in
        // one that computes, and machine code saves as much of it: it makes a text where it
        // lies, and calls a builtin with no frame. So its first question goes by the clock too.
        let now = table.asking.times(steps, quantum, apart);
        let from = if switch("CIG_X_START", 0) != 0 {
            START.get()
        } else {
            0
        };
        let a_count = switch("CIG_X_COUNT", asks.a_count);
        let by_the_clock = now.and_then(|now| now.saturating_sub(from).checked_div(a_count));
        taken = taken.max(by_the_clock.unwrap_or(0));
    }
    table.asking.taken = taken;
    if let Some(answer) = &table.asking.awaited {
        let came = match answer.try_recv() {
            Err(TryRecvError::Empty) => return,
            Ok(came) => came,
            Err(TryRecvError::Disconnected) => Came::Nothing,
        };
        return go_on(interp, program, came);
    }
    let first = switch("CIG_X_FIRST", asks.first);
    let due = match table.asking.next {
        0 => first,
        next => next,
    };
    if taken < due || program.is_full_of_builds() {
        return;
    }
    // The experiment: at the first sample nothing is recorded yet.
    if table.taken < switch("CIG_X_LEAST", 12) {
        return;
    }
    // The experiment: the first question waits until nothing new has come for a while.
    let still = crate::vm::asking::switch("CIG_X_STILL", 0);
    if table.asking.next == 0 && still != 0 && by_steps < first {
        let calm = table.taken.saturating_sub(table.news);
        if calm * 100 < table.taken * still {
            return;
        }
    }
    // Where the run pays for the compile itself, it asks when it has taken as long as that will.
    let compiles = crate::burn::profiles::asks_alone_after(table.warm_code(program));
    let after = asks.alone.max(compiles);
    let shares = (asks.shares)(interp);
    if taken < after && shares {
        if let Some(table) = interp.samples.as_deref_mut() {
            table.asking.next = after;
        }
        return;
    }
    let Some(table) = interp.samples.as_deref_mut() else {
        return;
    };
    // Whatever comes of it, the next one is due when as much has been run
    // again: what questions cost a run is never more than what it does.
    table.asking.next = taken.saturating_mul(2);
    match asks.whom {
        Whom::ACompiler(start) => {
            let asked = ask(interp, program, frames, start);
            // There was nothing new to ask about. It costs little to look again soon.
            if !asked && !shares && program.builds.get() <= AT_ONCE {
                if let Some(table) = interp.samples.as_deref_mut() {
                    let more = (taken / 4).max(u64::from(feedback::WARM));
                    table.asking.next = taken.saturating_add(more);
                }
            }
        }
        Whom::TheTin { entry, again } => {
            interp.asks = (again != 0).then_some(Asks {
                whom: Whom::TheTin { entry, again: 0 },
                ..asks
            });
            if let Some(table) = interp.samples.as_deref_mut() {
                table.asking.next = taken.saturating_add(again);
            }
            let module = interp.sampling().map(|(_, _, module)| module);
            if let Some(entry) = module.and_then(|module| entry(&module)) {
                go_on_in(interp, program, entry);
            }
        }
    }
}

impl Asking {
    /// A sample of the bytecode at the count `steps`, `quantum` of them or more behind the
    /// last one: what the clock says, and what a step took since the stretch began that ends
    /// here, if it's as long as it is between two samples that lie `apart`.
    fn times(&mut self, steps: u64, quantum: u64, apart: u64) -> Option<u64> {
        let now = super::trying::clock(steps, false)?;
        let last = std::mem::replace(&mut self.last, steps);
        // Beside a sample of calls that count no step, the steps say nothing of the time.
        let is_of_steps = steps.saturating_sub(last) >= quantum.max(1);
        let Some((from, then)) = self.timed.filter(|_| is_of_steps) else {
            self.timed = Some((steps, now));
            return Some(now);
        };
        let ran = steps.saturating_sub(from);
        if ran.saturating_add(quantum) > apart {
            self.timed = Some((steps, now));
            if self.paces.len() < MOST_TIMED {
                self.paces
                    .push(now.saturating_sub(then) as f64 / ran.max(1) as f64);
            }
        }
        Some(now)
    }
}

/// What a step took on the bytecode in a run that got its native code while it ran, until then:
/// nanoseconds, or on Windows cycles. The later runs are held to that where the script has none
/// on the bytecode (decision 0012).
///
/// It is the middle one of the stretches between two samples. A run reads its input first, or
/// makes its tables, and a step that asks a builtin for all of that takes as long as thousands.
pub(crate) fn began_at(interp: &Interp) -> Option<f64> {
    let paces = &interp.samples.as_deref()?.asking.paces;
    (paces.len() >= LEAST_TIMED).then(|| crate::ranks::median(paces))
}

/// The answer is there.
fn go_on(interp: &mut Interp, program: &Rc<Program>, came: Came) {
    if let Some(table) = interp.samples.as_deref_mut() {
        table.asking.awaited = None;
        // The experiment: who had nothing for it is asked again when twice as much has run as
        // when it was asked, and not as when it answered.
        if switch("CIG_X_AGAIN", 1) == 0 || !matches!(came, Came::Nothing) {
            table.asking.next = table.asking.taken.saturating_mul(2);
        }
    }
    let took = match came {
        Came::Entry(entry) => take(interp, program, *entry),
        Came::Nothing => false,
        Came::Never => {
            interp.asks = None;
            false
        }
    };
    if !took {
        return;
    }
    // What turned warm meanwhile is asked about at the next sample. From here on the samples say
    // how much of its bytecode the run takes, and its clock says nothing of that.
    let shares = interp.asks.is_none_or(|asks| (asks.shares)(interp));
    let at_once = !shares && program.builds.get() <= AT_ONCE;
    if let Some(table) = interp.samples.as_deref_mut() {
        table.asking.next = match at_once {
            true => table.taken,
            false => table.taken.saturating_mul(2),
        };
    }
}

/// Hand over what the run has seen, where there is something to ask about: a
/// function is warm, the tin keeps a profile of this script, and the native
/// code the run has, if it has some, was made without knowing all of it.
/// `false` where nothing was asked.
fn ask(
    interp: &mut Interp,
    program: &Rc<Program>,
    frames: &[Frame],
    start: fn(&Interp, Question) -> Option<Asked>,
) -> bool {
    let built = built(interp);
    let Some(found) = feedback::found(interp, program, built.as_ref(), 0) else {
        return false;
    };
    let Some(stands) = feedback::stands(interp, found.news.as_ref()) else {
        return false;
    };
    // A function the compiler's rule refused, on whose bytecode this run
    // has spent a hundred times what a question costs: the one thing left
    // to ask for where the model has said all it can. One at a time.
    let asks = interp.asks.map_or(0, |asks| asks.a_try);
    let quantum = interp.sampling().map_or(0, |(quantum, _, _)| quantum);
    let spent = asks.saturating_mul(quantum);
    let tries = match asks != 0 && interp.trying.is_some() && program.tries().is_none() {
        true => feedback::refused_and_hot(interp, program, &stands, built.map(|b| b.maker))
            .filter(|(_, on_bytecode)| *on_bytecode >= spent)
            .map(|(func, _)| func),
        false => None,
    };
    let news = built.is_none() || feedback::is_worth_another_build(interp, program, &stands);
    if !news && tries.is_none() {
        return false;
    }
    let on_top = frames.iter().rev().take(FRAMES);
    let running: BTreeSet<u32> = on_top.map(|f| f.func).collect();
    let question = Question {
        news: found.news,
        stands: stands.clone(),
        running: running.into_iter().collect(),
        tries,
    };
    let Some(asked) = start(interp, question) else {
        return false;
    };
    let asked_at = interp.steps();
    let Some(table) = interp.samples.as_deref_mut() else {
        return false;
    };
    table.asking.about = Some(stands);
    table.asking.told.push(During {
        asked_at,
        took_at: None,
    });
    match asked {
        Asked::AtWork(answer) => table.asking.awaited = Some(answer),
        Asked::Answered(came) => go_on(interp, program, came),
    }
    true
}

/// The program goes on with the native code that came, where it is another
/// build than the one it has: then this is `true`.
fn take(interp: &mut Interp, program: &Rc<Program>, entry: Entry) -> bool {
    // The same build is not taken twice. One that holds a body to be tried
    // is another than the one without it, though both are of one profile.
    let to_try = entry
        .head
        .tries()
        .and_then(|func| usize::try_from(func).ok());
    if built(interp) == Some(entry.built) && to_try == program.tries() {
        return false;
    }
    go_on_in(interp, program, entry)
}

/// The program goes on with this native code, whatever it has.
fn go_on_in(interp: &mut Interp, program: &Rc<Program>, entry: Entry) -> bool {
    let Some((_, _, module)) = interp.sampling() else {
        return false;
    };
    let Entry {
        head,
        built,
        made_by,
    } = entry;
    let (bodies, entries) = (head.bodies(), head.entries());
    if !program.take_build(crate::native::Source::cached(head), module) {
        return false;
    }
    let took_at = interp.steps();
    let Some(table) = interp.samples.as_deref_mut() else {
        return true;
    };
    if let Some(last) = table.asking.told.last_mut() {
        last.took_at = Some(took_at);
    }
    table.asking.took = Some(Took {
        built,
        made_by,
        bodies,
        entries,
    });
    true
}

/// What the native code the run has now was built from and by.
pub(super) fn built(interp: &Interp) -> Option<Built> {
    let took = took(interp).map(|took| took.built);
    took.or_else(|| interp.asks.and_then(|asks| asks.built))
}

/// The native code the run took while it ran: the last, where it took more
/// than one.
pub(crate) fn took(interp: &Interp) -> Option<&Took> {
    interp.samples.as_deref()?.asking.took.as_ref()
}

/// The run is over. It asked, and no answer has come: the process it left behind goes on
/// without it, and what it keeps is the next run's. An answer that came since the run last
/// looked is one: nobody is at work then.
pub(crate) fn is_awaited(interp: &Interp) -> bool {
    let table = interp.samples.as_deref();
    let answer = table.and_then(|table| table.asking.awaited.as_ref());
    answer.is_some_and(|answer| matches!(answer.try_recv(), Err(TryRecvError::Empty)))
}

/// What the run asked about last, while it ran.
pub(crate) fn about(interp: &Interp) -> Option<&Profile> {
    interp.samples.as_deref()?.asking.about.as_ref()
}

/// The run's questions, in the order it asked them.
pub(crate) fn told(interp: &Interp) -> &[During] {
    interp
        .samples
        .as_deref()
        .map_or(&[], |table| &table.asking.told)
}

/// What native code comes to the runs of a thread while a test says so, in
/// plain Rust ([`Program::come_for_tests`]).
#[cfg(test)]
#[derive(Default)]
pub(crate) struct Comes {
    /// The samples at which a build comes.
    pub(crate) at: Vec<u64>,
    /// The functions it has a body for: every one where this is empty.
    pub(crate) with: Vec<usize>,
    /// The function whose body is there to be tried, where one is.
    pub(crate) tries: Option<usize>,
}

#[cfg(test)]
thread_local! {
    pub(crate) static COMES: std::cell::RefCell<Comes> = std::cell::RefCell::default();
}

/// [`COMES`]'s part in a sample, the run's `taken`th.
#[cfg(test)]
pub(super) fn comes_in_tests(program: &Program, taken: u64) {
    COMES.with(|comes| {
        let comes = comes.borrow();
        if comes.at.contains(&taken) {
            program.come_for_tests(&comes.with, comes.tries);
        }
    });
}
