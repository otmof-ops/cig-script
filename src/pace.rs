// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Which of a script's two paths is the faster, by the time its own runs
//! took (`docs/decisions/0012-a-scripts-runs-decide-its-path.md`; the
//! study behind it is `docs/research/learning.md`).
//!
//! A script with native code in the tin can run in two ways: with that
//! code, or on its bytecode alone. The code is there because a model said
//! it would pay (decision 0009), and the model counts instructions. Time
//! does not always agree. So the runs are timed, the two paths are held to
//! each other, and a script whose native code turns out the slower goes
//! back to its bytecode until something about it changes.
//!
//! A **sample** is one run: the steps it took, the CPU time of its
//! process, and the core it ended on. Its **pace** is the one over the
//! other, CPU time a step. Steps are the same on both paths, so a run with
//! twice the work has the same pace, near enough.
//!
//! This module is the record a script's samples are kept in and the rule
//! that decides from it. It opens no file, reads no clock and draws no
//! number: `crate::burn::paces` keeps the record and `cig run` takes the
//! samples. So the rule can be played over recorded runs, and is
//! (`tests::recorded`).
//!
//! **From one stage to the next.**
//!
//! 1. *Before a build* the script runs on its bytecode. A run that writes
//!    its profile anyway leaves a sample, the last eight of which stay. A
//!    first run that lasts gets its native code while it runs. What a step
//!    took until then, times its steps, stays in the place of a sample.
//! 2. *Landed.* The first run of a new build is no sample: it finds files
//!    no run has read yet.
//! 3. *Checking.* The next three run on the native code. Where each of
//!    them took less than nine tenths of the bytecode's least, the native
//!    code is **plainly faster**, and no run on the bytecode was spent to
//!    find out. Where no whole run was on the bytecode before the build,
//!    they are held to themselves: each has all of its native code off now
//!    and then ([`crate::vm::trying`]), a fiftieth of its time at the most,
//!    and what it would have taken without is reckoned from that. Where these
//!    don't agree there are up to twelve such runs.
//! 4. *Trial.* Otherwise each run draws its path. When both paths have 5
//!    runs, and again at 8, 12, 18, 27 and 40, the two are compared. After
//!    checks by parts it comes to that only where the bytecode takes no more
//!    than a sixth longer: a whole run on it costs little then.
//! 5. *Decided.* **Faster** or **the same**: the native code stays.
//!    **Slower:** the bytecode has the script back. Either way nothing is
//!    timed or written any more, for thirty days or until there is
//!    another build.
//!
//! **The bytes** ([`Record::to_bytes`]), every integer little-endian:
//!
//! ```text
//! offset  length  field
//!      0       8  "cigpace\0"
//!      8       2  the format, 1
//!     10       1  stage      0 before a build, 1 landed, 2 checking, 3 trial,
//!                            4 faster, 5 the same, 6 slower
//!     11       1  looks      0 to 6
//!     12       1  before     0 to 8: runs on the bytecode from before
//!     13       1  native     0 to 43: runs of the checks or the trial
//!     14       1  bytecode   0 to 43
//!     15       1  held       of the verdict, what the native code was held to:
//!                            0 whole runs, 1 parts of its own, 2 how a run began
//!     16       8  decided    seconds since 1970
//!     24       4  ratio      of the verdict, in ten thousandths
//!     28       2  the runs on the native code it was read from
//!     30       2  and on the bytecode
//!     32      32  module     the module's own hash
//!     64      32  build
//!     96  16 x n  the samples: before, native, bytecode
//!                 each: steps u64, nanoseconds in 48 bits, core u16
//!                 (the highest bit of the steps: nobody ran it, it is reckoned)
//!      .      32  the BLAKE3 of everything before it
//! ```
//!
//! The last field is no MAC. What the record decides is which of two paths
//! a run takes that print the same, count the same and fail the same, so
//! somebody who can write it can make a script slower and nothing else,
//! and could as well remove the script's native code. It is there for a
//! file that was cut short or damaged: that is no record, and the timing
//! starts over.
//!
//! **Like is held to like.** Two samples are compared where their steps
//! are within a sixteenth of each other, and their cores of one kind. A
//! script with several commands is several kinds of work. And on a machine
//! with fast and slow cores the core decides more than the path does: the
//! same program took 27 ms on one and 58 ms on another.
//!
//! **What a sample's core is, is its system's:** the core's number on
//! Linux and Windows, and on macOS the kind of the core, its performance
//! level ([`Kinds`]). Nothing here asks which.
//!
//! **So is the unit of its time.** Linux and macOS count nanoseconds of
//! processor time. Windows counts the cycles its kernel charges a process
//! and a thread, because its processor times move once in 15.6 ms. A time
//! is only ever divided by its run's steps and held to another of the same
//! record, and no figure in this file is a time, so the field that is
//! called `nanos` holds cycles there and nothing else changes.
//!
//! What keeps two units, and two meanings of a core, out of one record is
//! the record's name ([`crate::burn::paces`]), which has its system in it
//! on Windows and on macOS.

use crate::ranks::{self, Group};

/// Samples of the bytecode from before a build that stay.
const MOST_BEFORE: usize = 8;

/// Runs on the native code after which it may be plainly faster.
pub(crate) const CHECKS: usize = 3;

/// The runs on the native code that are held to parts of themselves, at the most.
const MOST_CHECKS: usize = 12;

/// Plainly faster: under this share of the least the bytecode took.
const PLAINLY: f64 = 0.90;

/// The same, by how a run began: what a script does first may take longer a step than what it
/// does later, so it has to show more.
const PLAINLY_AT_FIRST: f64 = 0.50;

/// By parts of its runs the native code takes at least this share of what the bytecode would:
/// near enough for whole runs on the bytecode, which only they can tell apart. Parts make the
/// bytecode a tenth dearer than it is at the most, so what is 5% apart by whole runs is near.
const NEAR: f64 = 0.85;

/// The trial is looked at when each path has this many runs, and ends at
/// the last look.
const LOOKS: [usize; 6] = [5, 8, 12, 18, 27, MOST];

/// The runs each path has at the last look.
pub(crate) const MOST: usize = 40;

/// The path with fewer runs is taken without a draw where it is this many
/// behind.
const BEHIND: usize = 3;

/// The most runs a path has in a trial: forty, and as many as one path can
/// be ahead of the other.
const MOST_DRAWN: usize = MOST + BEHIND;

/// The native code is slower where it is slower than the bytecode would be
/// with every run this much longer.
const MARGIN: f64 = 1.01;

/// How seldom two paths that are the same may look as far apart: for the
/// verdict that takes the native code away, at each look, and for the one
/// that keeps it. The second changes nothing about the script's runs, so
/// it needs less.
const SLOWER_AT: f64 = 0.005;
const FASTER_AT: f64 = 0.05;

/// How long a verdict holds, in seconds: thirty days.
pub(crate) const HOLDS: u64 = 30 * 24 * 60 * 60;

const HEADER_LEN: usize = 96;
const SAMPLE_LEN: usize = 16;
const SEAL_LEN: usize = 32;

/// What a record starts with: its name and its format's number, 1.
pub(crate) const START: [u8; 10] = *b"cigpace\0\x01\0";

/// The most bytes a record is.
pub(crate) const MOST_BYTES: usize =
    HEADER_LEN + SAMPLE_LEN * (MOST_BEFORE + 2 * MOST_DRAWN) + SEAL_LEN;

/// The most steps a sample holds.
const MOST_STEPS: u64 = (1 << 63) - 1;

/// The most nanoseconds a sample holds: three days and six hours. Of
/// Windows' cycles it is a day at 3 GHz.
const MOST_NANOS: u64 = (1 << 48) - 1;

/// What the capacities a record is told say of two cores that differ.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kinds {
    /// Which of them is the stronger: Linux's `cpu_capacity`, and the
    /// efficiency class Windows gives each core. A run on a weaker core
    /// that took less time is the faster whatever the cores are.
    Ordered,
    /// That they are two kinds, and no more: the performance levels of a
    /// Mac, where the level of a core is told by its number and no machine
    /// with two levels has been asked yet. Samples of two kinds are never
    /// held to each other, in either direction.
    Apart,
}

/// One run of a script, as far as its time goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Sample {
    /// The steps the script took.
    pub(crate) steps: u64,
    /// The CPU time of the process, from its start to the end of the
    /// script's own work, in nanoseconds; on Windows, in cycles.
    pub(crate) nanos: u64,
    /// The core it ended on.
    pub(crate) core: u16,
    /// Nobody ran all of it like that: what it would have taken on the bytecode is reckoned
    /// from a part.
    pub(crate) reckoned: bool,
}

impl Sample {
    /// Nanoseconds a step.
    fn pace(&self) -> f64 {
        self.nanos as f64 / self.steps.max(1) as f64
    }

    fn to_bytes(self) -> [u8; SAMPLE_LEN] {
        let rest = self.nanos.min(MOST_NANOS) | u64::from(self.core) << 48;
        let mut bytes = [0; SAMPLE_LEN];
        let (steps, after) = bytes.split_at_mut(8);
        let own = self.steps.min(MOST_STEPS) | u64::from(self.reckoned) << 63;
        steps.copy_from_slice(&own.to_le_bytes());
        after.copy_from_slice(&rest.to_le_bytes());
        bytes
    }

    fn from_bytes(bytes: &[u8]) -> Option<Sample> {
        let (steps, rest) = bytes.split_at_checked(8)?;
        let rest = u64::from_le_bytes(rest.try_into().ok()?);
        let own = u64::from_le_bytes(steps.try_into().ok()?);
        Some(Sample {
            steps: own & MOST_STEPS,
            nanos: rest & MOST_NANOS,
            core: u16::try_from(rest >> 48).ok()?,
            reckoned: own > MOST_STEPS,
        })
    }

    /// This run as it would have been on the bytecode, where it takes so much `longer`.
    pub(crate) fn without_native_code(&self, longer: f64) -> Sample {
        Sample {
            // A cast from a float ends at the type's ends.
            nanos: (self.nanos as f64 + longer) as u64,
            reckoned: true,
            ..*self
        }
    }

    /// This run as it would have been on the bytecode, where a step takes `pace` there.
    pub(crate) fn at_a_pace(&self, pace: f64) -> Sample {
        Sample {
            nanos: (self.steps as f64 * pace) as u64,
            reckoned: true,
            ..*self
        }
    }

    /// The two did as much work, to a sixteenth.
    fn as_much_as(&self, other: &Sample) -> bool {
        let (less, more) = (self.steps.min(other.steps), self.steps.max(other.steps));
        within_a_sixteenth(less, more)
    }
}

/// `more` is `less` and a sixteenth of it at the most.
fn within_a_sixteenth(less: u64, more: u64) -> bool {
    u128::from(more) * 16 <= u128::from(less) * 17
}

/// What a script runs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Path {
    /// The bytecode with the native code the tin has for it.
    Native,
    /// The bytecode alone.
    Bytecode,
}

/// What the timed runs came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The native code is the faster, and stays.
    Faster,
    /// No difference was found in forty runs of each: it stays.
    Same,
    /// It is the slower: the script runs on its bytecode.
    Slower,
}

/// How far a script's timing has come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// There was no native code yet.
    Before,
    /// A build landed, and no run on it has ended.
    Landed,
    /// Its first runs are held to those before it.
    Checking,
    /// Each run draws its path.
    Trial,
    /// The runs decided.
    Decided(Verdict),
}

impl Stage {
    const ALL: [Stage; 7] = [
        Stage::Before,
        Stage::Landed,
        Stage::Checking,
        Stage::Trial,
        Stage::Decided(Verdict::Faster),
        Stage::Decided(Verdict::Same),
        Stage::Decided(Verdict::Slower),
    ];
}

/// The native code a run found, by the MAC in its entry's header, which
/// covers every byte of the entry; zeros for none.
pub(crate) type Build = [u8; 32];

/// No build.
pub(crate) const NO_BUILD: Build = [0; 32];

/// What one run is to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Choice {
    /// The path it takes.
    pub(crate) path: Path,
    /// It is timed: when it has ended, [`Record::add`] has its sample.
    pub(crate) timed: bool,
    /// It has its native code off now and then, for the time it would have
    /// taken without.
    pub(crate) in_parts: bool,
    /// The build it was chosen for.
    pub(crate) build: Build,
    /// The build the record was of when it was chosen.
    pub(crate) was_of: Build,
}

/// What the native code's runs are held to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Held {
    /// Whole runs on the bytecode.
    #[default]
    Runs,
    /// Parts of the same runs, for which the native code was off.
    Parts,
    /// How a run began that got its native code while it ran.
    Beginning,
}

impl Held {
    const ALL: [Held; 3] = [Held::Runs, Held::Parts, Held::Beginning];
}

/// What the runs of a verdict came to, for whoever asks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Came {
    pub held: Held,
    /// The native code's time over the bytecode's, in ten thousandths.
    pub ratio: u32,
    /// The runs of each path it was read from.
    pub native: u16,
    pub bytecode: u16,
}

/// Where a script's timing stands, for whoever asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Standing {
    pub stage: Stage,
    /// The runs of the checks or of the trial so far.
    pub native: usize,
    pub bytecode: usize,
    /// What the runs of the checks are held to; `None` where there is nothing.
    pub held: Option<Held>,
    /// Of the last verdict, and when that was, in seconds since 1970.
    pub came: Came,
    pub decided: u64,
}

/// The timed runs of one script on one kind of machine under one cig.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Record {
    stage: Stage,
    /// The build the runs since [`Stage::Landed`] are of.
    build: Build,
    /// How many of the trial's looks are done.
    looks: usize,
    /// When it was decided, in seconds since 1970.
    decided: u64,
    came: Came,
    /// Runs on the bytecode from before the build, the newest last.
    before: Vec<Sample>,
    native: Vec<Sample>,
    bytecode: Vec<Sample>,
}

impl Record {
    /// A script no run of which was timed.
    pub(crate) fn new() -> Record {
        Record {
            stage: Stage::Before,
            build: NO_BUILD,
            looks: 0,
            decided: 0,
            came: Came::default(),
            before: Vec::new(),
            native: Vec::new(),
            bytecode: Vec::new(),
        }
    }

    /// The record of `module` as its file holds it.
    pub(crate) fn to_bytes(&self, module: &[u8; 32]) -> Vec<u8> {
        let count = |n: usize| u8::try_from(n).unwrap_or(u8::MAX);
        let stage = Stage::ALL.iter().position(|stage| *stage == self.stage);
        let mut bytes = Vec::with_capacity(MOST_BYTES);
        bytes.extend_from_slice(&START);
        bytes.extend([
            count(stage.unwrap_or(0)),
            count(self.looks),
            count(self.before.len()),
            count(self.native.len()),
            count(self.bytecode.len()),
            count(
                { Held::ALL.iter() }
                    .position(|held| *held == self.came.held)
                    .unwrap_or(0),
            ),
        ]);
        bytes.extend_from_slice(&self.decided.to_le_bytes());
        bytes.extend_from_slice(&self.came.ratio.to_le_bytes());
        bytes.extend_from_slice(&self.came.native.to_le_bytes());
        bytes.extend_from_slice(&self.came.bytecode.to_le_bytes());
        bytes.extend_from_slice(module);
        bytes.extend_from_slice(&self.build);
        for sample in [&self.before, &self.native, &self.bytecode]
            .into_iter()
            .flatten()
        {
            bytes.extend_from_slice(&sample.to_bytes());
        }
        let seal = blake3::hash(&bytes);
        bytes.extend_from_slice(seal.as_bytes());
        bytes
    }

    /// The record in `bytes`, where they are one of `module`: whole,
    /// undamaged, and every count within its bound.
    pub(crate) fn from_bytes(module: &[u8; 32], bytes: &[u8]) -> Option<Record> {
        let (said, seal) = bytes.split_at_checked(bytes.len().checked_sub(SEAL_LEN)?)?;
        let (head, samples) = said.split_at_checked(HEADER_LEN)?;
        let field = |at: usize, len: usize| head.get(at..at + len);
        let small = |at: usize| Some(u16::from_le_bytes(field(at, 2)?.try_into().ok()?));
        let one = |at: usize| Some(usize::from(*head.get(at)?));
        if !head.starts_with(&START) || field(32, 32)? != module {
            return None;
        }
        let (looks, before, native, bytecode) = (one(11)?, one(12)?, one(13)?, one(14)?);
        if looks > LOOKS.len()
            || before > MOST_BEFORE
            || native.max(bytecode) > MOST_DRAWN
            || samples.len() != SAMPLE_LEN * (before + native + bytecode)
            || blake3::hash(said).as_bytes().as_slice() != seal
        {
            return None;
        }
        let mut samples = samples.chunks_exact(SAMPLE_LEN).map(Sample::from_bytes);
        let mut next = |n: usize| samples.by_ref().take(n).collect::<Option<Vec<Sample>>>();
        Some(Record {
            stage: *Stage::ALL.get(one(10)?)?,
            looks,
            decided: u64::from_le_bytes(field(16, 8)?.try_into().ok()?),
            came: Came {
                held: *Held::ALL.get(one(15)?)?,
                ratio: u32::from_le_bytes(field(24, 4)?.try_into().ok()?),
                native: small(28)?,
                bytecode: small(30)?,
            },
            build: field(64, 32)?.try_into().ok()?,
            before: next(before)?,
            native: next(native)?,
            bytecode: next(bytecode)?,
        })
    }

    /// The runs of the trial, or of the checks before it, so far.
    fn timed(&self) -> (usize, usize) {
        (self.native.len(), self.bytecode.len())
    }

    pub(crate) fn standing(&self) -> Standing {
        let (native, _) = self.timed();
        Standing {
            stage: self.stage,
            native,
            bytecode: { self.bytecode.iter() }.filter(|run| !run.reckoned).count(),
            held: {
                let (held, runs) = self.held_to();
                (!runs.is_empty()).then_some(held)
            },
            came: self.came,
            decided: self.decided,
        }
    }

    /// The build the runs are of.
    pub(crate) fn build(&self) -> &Build {
        &self.build
    }

    /// The verdict is as old as a verdict gets, or from a time still to
    /// come: a clock that was set back would keep it for good.
    fn is_due(&self, now: u64) -> bool {
        matches!(self.stage, Stage::Decided(_))
            && (now < self.decided || now - self.decided > HOLDS)
    }

    /// What a run that found `build` is to do. What the runs decided
    /// stands. Where they have not decided, `times` is asked whether this
    /// run may be timed, and `draw` for its path where it draws one. A run
    /// that is not timed uses the native code, which a model picked.
    pub(crate) fn choose(
        &self,
        build: &Build,
        now: u64,
        times: impl FnOnce() -> bool,
        draw: impl FnOnce() -> bool,
    ) -> Choice {
        let same = self.build == *build;
        let (path, timed) = match self.stage {
            Stage::Decided(verdict) if same && !self.is_due(now) => match verdict {
                Verdict::Slower => (Path::Bytecode, false),
                Verdict::Faster | Verdict::Same => (Path::Native, false),
            },
            _ if !times() => (Path::Native, false),
            Stage::Trial if same => {
                let (native, bytecode) = self.timed();
                let path = match () {
                    () if native >= bytecode + BEHIND => Path::Bytecode,
                    () if bytecode >= native + BEHIND => Path::Native,
                    () if draw() => Path::Native,
                    () => Path::Bytecode,
                };
                (path, true)
            }
            // The checks are done, and nothing says enough. They were too short to have a part
            // without native code, or it can't be off. This one is on the bytecode.
            Stage::Checking if same && self.native.len() >= CHECKS && self.wants_a_whole_run() => {
                (Path::Bytecode, true)
            }
            // Another build, or a verdict that is due: from the start.
            _ => (Path::Native, true),
        };
        Choice {
            path,
            timed,
            in_parts: timed && path == Path::Native && same && self.stage == Stage::Checking,
            build: *build,
            was_of: self.build,
        }
    }

    /// A run on the bytecode of a script with no native code has ended,
    /// and wrote its profile.
    pub(crate) fn add_before(&mut self, sample: Sample) {
        self.before.push(sample);
        self.keep_the_last_before();
    }

    fn keep_the_last_before(&mut self) {
        let more = self.before.len().saturating_sub(MOST_BEFORE);
        self.before.drain(..more);
    }

    /// [`Record::add_among`] on a machine whose capacities say which core
    /// is the stronger, as the tests' machine does.
    #[cfg(test)]
    pub(crate) fn add(
        &mut self,
        choice: &Choice,
        sample: Sample,
        now: u64,
        capacity: &dyn Fn(u16) -> u32,
    ) -> bool {
        self.add_among(choice, (sample, None), now, capacity, Kinds::Ordered)
    }

    /// A run that was timed has ended. `capacity` is how much a core gets
    /// done beside the machine's strongest, which has 1024, and `kinds`
    /// what two capacities that differ tell of their cores. Beside its sample
    /// is what the run would have been on the bytecode, by parts of it that
    /// were. `false` where the run changes nothing: what it was chosen for is no
    /// longer what the record is about.
    pub(crate) fn add_among(
        &mut self,
        choice: &Choice,
        (sample, by_parts): (Sample, Option<Sample>),
        now: u64,
        capacity: &dyn Fn(u16) -> u32,
        kinds: Kinds,
    ) -> bool {
        if self.build != choice.build {
            // The first run of another build starts over. Where the record
            // moved on while this run was going, to a build that landed
            // since, this run's build is the older.
            if self.build != choice.was_of {
                return false;
            }
            self.land(choice.build);
        } else if self.is_due(now) {
            self.land(choice.build);
        }
        match (self.stage, choice.path) {
            (Stage::Landed, Path::Native) => self.stage = Stage::Checking,
            (Stage::Checking, Path::Native) => {
                // As many as fit, where several runs at once were told to.
                if self.native.len() < MOST_DRAWN {
                    self.native.push(sample);
                    self.bytecode.extend(by_parts);
                }
                self.look_at_the_checks(now, capacity, kinds);
            }
            (Stage::Checking, Path::Bytecode) => {
                self.add_before(sample);
                self.end_the_checks(now, capacity, kinds);
            }
            (Stage::Trial, path) => {
                let side = match path {
                    Path::Native => &mut self.native,
                    Path::Bytecode => &mut self.bytecode,
                };
                // Full only where two runs at once drew the same path.
                if side.len() < MOST_DRAWN {
                    side.push(sample);
                }
                self.look(now, capacity, kinds);
            }
            _ => return false,
        }
        true
    }

    /// What there is to hold the checks to, and what kind it is: whole runs on the bytecode
    /// where some did as much work. Else what the checks would have taken there, by parts of
    /// them (decision 0017), and else what a run before them would have, by how it began. In
    /// the trial it is whole runs alone.
    fn held_to(&self) -> (Held, Vec<&Sample>) {
        let last = self.native.last();
        let is_alike = |runs: &Vec<&Sample>| {
            let as_much = |run: &&Sample| last.is_none_or(|last| run.as_much_as(last));
            runs.iter().any(as_much)
        };
        let all = self.before.iter().chain(&self.bytecode);
        let whole: Vec<&Sample> = all.filter(|run| !run.reckoned).collect();
        if self.stage != Stage::Checking || is_alike(&whole) {
            return (Held::Runs, whole);
        }
        let parts: Vec<&Sample> = self.bytecode.iter().collect();
        if is_alike(&parts) {
            return (Held::Parts, parts);
        }
        let begun = self.before.iter().filter(|run| run.reckoned).collect();
        match is_alike(&begun) {
            true => (Held::Beginning, begun),
            false => (Held::Runs, Vec::new()),
        }
    }

    /// The checks had no parts without native code. There is nothing to hold them to, or how a
    /// run began doesn't say it: by that the bytecode takes twice as long at the most.
    fn wants_a_whole_run(&self) -> bool {
        let (held, to) = self.held_to();
        to.is_empty() || held == Held::Beginning
    }

    /// Another check has ended: are they over?
    fn look_at_the_checks(&mut self, now: u64, capacity: &dyn Fn(u16) -> u32, kinds: Kinds) {
        let checks = self.native.len();
        let (held, to) = self.held_to();
        if checks < CHECKS || to.is_empty() {
            return;
        }
        if held == Held::Runs {
            return self.end_the_checks(now, capacity, kinds);
        }
        // A run may have been over before a part of it was due.
        if held == Held::Parts && to.len() < CHECKS && checks < MOST_CHECKS {
            return;
        }
        if let Some(came) = self.plainly_faster(capacity, kinds) {
            return self.decide(Verdict::Faster, came, now);
        }
        // What was reckoned says which of the two costs more, and not by how much to a
        // hundredth. Where they are near each other whole runs say it, and cost little. Where
        // the bytecode takes longer than that it is asked in parts again, or in one whole run
        // ([`Record::wants_a_whole_run`]).
        let paces = |runs: &mut dyn Iterator<Item = &Sample>| {
            ranks::median(&runs.map(Sample::pace).collect::<Vec<f64>>())
        };
        let ratio = paces(&mut self.native.iter()) / paces(&mut to.into_iter());
        if ratio.is_nan() || ratio >= NEAR {
            self.begin_the_trial();
        } else if held == Held::Parts && checks >= MOST_CHECKS {
            let came = Came {
                held,
                ratio: in_ten_thousandths(ratio),
                native: counted(checks),
                bytecode: 0,
            };
            self.decide(Verdict::Faster, came, now);
        }
    }

    /// The checks came one after another and nobody drew them, so they say nothing in a trial.
    fn begin_the_trial(&mut self) {
        self.stage = Stage::Trial;
        self.native.clear();
        self.before.append(&mut self.bytecode);
        self.keep_the_last_before();
    }

    /// The checks are over: plainly faster, or a trial says.
    fn end_the_checks(&mut self, now: u64, capacity: &dyn Fn(u16) -> u32, kinds: Kinds) {
        match self.plainly_faster(capacity, kinds) {
            Some(came) => self.decide(Verdict::Faster, came, now),
            None => self.begin_the_trial(),
        }
    }

    /// A build has landed: what was found of another is over, and its runs
    /// on the bytecode are runs from before this one.
    fn land(&mut self, build: Build) {
        self.stage = Stage::Landed;
        self.build = build;
        self.looks = 0;
        self.native.clear();
        self.before.append(&mut self.bytecode);
        self.keep_the_last_before();
    }

    fn decide(&mut self, verdict: Verdict, came: Came, now: u64) {
        self.stage = Stage::Decided(verdict);
        self.decided = now;
        self.came = came;
        // The bytecode's runs stay for the next build to be held to.
        self.native.clear();
        self.before.append(&mut self.bytecode);
        self.keep_the_last_before();
    }

    /// The last three runs on the native code each took less than nine
    /// tenths of the least any run on the bytecode took for as much work,
    /// on a core at least as strong: with a weaker core and less time, the
    /// native code is the faster whatever the cores are. Where the
    /// capacities only tell kinds apart ([`Kinds::Apart`]) nobody knows
    /// which core is the weaker, and the two are of one kind or not held
    /// to each other.
    fn plainly_faster(&self, capacity: &dyn Fn(u16) -> u32, kinds: Kinds) -> Option<Came> {
        let last = self.native.get(self.native.len().checked_sub(CHECKS)?..)?;
        let (held, to) = self.held_to();
        let bytecode = || to.iter().copied();
        let mut shares = Vec::with_capacity(CHECKS);
        for run in last {
            let own = u64::from(capacity(run.core));
            let strong = own * 7;
            let least = bytecode()
                .filter(|other| other.as_much_as(run))
                .filter(|other| {
                    let theirs = u64::from(capacity(other.core));
                    theirs * 8 >= strong && (kinds == Kinds::Ordered || own * 8 >= theirs * 7)
                })
                .map(Sample::pace)
                .min_by(f64::total_cmp)?;
            let share = run.pace() / least;
            let plainly = match held {
                Held::Beginning => PLAINLY_AT_FIRST,
                Held::Runs | Held::Parts => PLAINLY,
            };
            if share.is_nan() || share >= plainly {
                return None;
            }
            shares.push(share);
        }
        let whole = bytecode().filter(|run| !run.reckoned);
        Some(Came {
            held,
            ratio: in_ten_thousandths(ranks::median(&shares)),
            native: counted(last.len()),
            bytecode: counted(whole.count()),
        })
    }

    /// Compare the two paths, where the trial has come to its next look.
    fn look(&mut self, now: u64, capacity: &dyn Fn(u16) -> u32, kinds: Kinds) {
        if let Some(came) = self.plainly_faster(capacity, kinds) {
            return self.decide(Verdict::Faster, came, now);
        }
        let (native, bytecode) = self.timed();
        let Some(due) = LOOKS.get(self.looks) else {
            return;
        };
        if native.min(bytecode) < *due {
            return;
        }
        self.looks += 1;
        let compared = Compared::of(&self.bytecode, &self.native, capacity);
        let came = Came {
            held: Held::Runs,
            ratio: in_ten_thousandths(compared.ratio()),
            native: counted(native),
            bytecode: counted(bytecode),
        };
        if compared.slower() {
            self.decide(Verdict::Slower, came, now);
        } else if compared.faster() {
            self.decide(Verdict::Faster, came, now);
        } else if self.looks == LOOKS.len() {
            self.decide(Verdict::Same, came, now);
        }
    }
}

fn counted(n: usize) -> u16 {
    u16::try_from(n).unwrap_or(u16::MAX)
}

fn in_ten_thousandths(ratio: f64) -> u32 {
    // A cast from a float ends at the type's ends, and has 0 for no number.
    (ratio * 10_000.0).round() as u32
}

/// The two paths' runs, like held to like.
struct Compared {
    /// The paces of the bytecode's runs first, the native code's second,
    /// and the steps of the group's smallest run.
    groups: Vec<(Group, u64)>,
}

impl Compared {
    fn of(bytecode: &[Sample], native: &[Sample], capacity: &dyn Fn(u16) -> u32) -> Compared {
        let mut runs: Vec<(u32, u64, Path, f64)> = bytecode
            .iter()
            .map(|run| (Path::Bytecode, run))
            .chain(native.iter().map(|run| (Path::Native, run)))
            .map(|(path, run)| (capacity(run.core), run.steps, path, run.pace()))
            .collect();
        // The strongest cores first. Cores are of one kind where the
        // weakest has seven eighths of what the strongest has.
        runs.sort_by_key(|run| std::cmp::Reverse(run.0));
        let mut groups = Vec::new();
        let mut rest = runs.as_mut_slice();
        while let Some(strongest) = rest.first().map(|run| u64::from(run.0)) {
            let alike = rest
                .iter()
                .take_while(|run| u64::from(run.0) * 8 >= strongest * 7)
                .count();
            // At least the strongest itself, so that this ends.
            let (kind, others) = rest.split_at_mut(alike.max(1));
            kind.sort_by_key(|run| run.1);
            let mut kind = &*kind;
            while let Some(least) = kind.first().map(|run| run.1) {
                let alike = kind
                    .iter()
                    .take_while(|run| within_a_sixteenth(least, run.1))
                    .count();
                let (group, more) = kind.split_at(alike.max(1));
                let paces = |of: Path| {
                    let of = group.iter().filter(|run| run.2 == of);
                    of.map(|run| run.3).collect::<Vec<f64>>()
                };
                let group = Group {
                    first: paces(Path::Bytecode),
                    second: paces(Path::Native),
                };
                if !group.first.is_empty() && !group.second.is_empty() {
                    groups.push((group, least));
                }
                kind = more;
            }
            rest = others;
        }
        Compared { groups }
    }

    /// The time of as many runs of each group as it has, on the native
    /// code and on the bytecode, each run at its path's median pace.
    fn time(&self) -> (f64, f64) {
        self.groups.iter().fold((0.0, 0.0), |sum, (group, steps)| {
            let runs = (group.first.len() + group.second.len()) as f64 * *steps as f64;
            (
                sum.0 + ranks::median(&group.second) * runs,
                sum.1 + ranks::median(&group.first) * runs,
            )
        })
    }

    /// The native code's time over the bytecode's; 1 where no run of one
    /// is like a run of the other.
    fn ratio(&self) -> f64 {
        match self.time() {
            (native, bytecode) if bytecode > 0.0 => native / bytecode,
            _ => 1.0,
        }
    }

    /// The native code is slower than the bytecode and the margin, run by
    /// run; and in all, so that a script whose many short runs lose a
    /// little keeps the code its few long ones gain much by.
    fn slower(&self) -> bool {
        let (native, bytecode) = self.time();
        let longer = |paces: &[f64]| paces.iter().map(|pace| pace * MARGIN).collect();
        native > bytecode
            && self.chance(|group| Group {
                first: longer(&group.first),
                second: group.second.clone(),
            }) < SLOWER_AT
    }

    fn faster(&self) -> bool {
        self.chance(|group| Group {
            first: group.second.clone(),
            second: group.first.clone(),
        }) < FASTER_AT
    }

    /// How likely the second side of the groups, as `turned`, comes out as
    /// much the larger when the two paths are the same.
    fn chance(&self, turned: impl Fn(&Group) -> Group) -> f64 {
        let groups: Vec<Group> = self.groups.iter().map(|(group, _)| turned(group)).collect();
        ranks::second_is_larger(&groups)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// The cores of the machine the runs were recorded on.
    fn capacity(core: u16) -> u32 {
        match core {
            0..=5 => 1024,
            6..=13 => 774,
            _ => 312,
        }
    }

    const BUILD: Build = [7; 32];
    const ANOTHER: Build = [9; 32];

    /// xorshift: the same draws in every run of a test.
    struct Draws(u64);

    impl Draws {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn below(&mut self, n: usize) -> usize {
            (self.next() >> 11) as usize % n
        }

        /// 1, and up to `spread` more or less, most often near it.
        fn about_one(&mut self, spread: f64) -> f64 {
            let sum: f64 = (0..4)
                .map(|_| (self.next() >> 11) as f64 / (1u64 << 53) as f64)
                .sum();
            1.0 + (sum - 2.0) / 2.0 * spread
        }
    }

    fn run(steps: u64, micros: f64) -> Sample {
        Sample {
            steps,
            nanos: (micros * 1000.0) as u64,
            core: 6,
            reckoned: false,
        }
    }

    /// One run of a script from its start to its end: what it is told to
    /// do, and what it leaves.
    fn one(
        record: &mut Record,
        build: &Build,
        now: u64,
        draws: &mut Draws,
        took: impl FnOnce(&mut Draws, Path) -> Sample,
    ) -> Choice {
        let choice = record.choose(build, now, || true, || draws.next() >> 40 & 1 == 1);
        let sample = took(draws, choice.path);
        if choice.timed {
            record.add(&choice, sample, now, &capacity);
        }
        choice
    }

    /// Runs until the record is decided, 100 at the most: the verdict and
    /// how many it took.
    fn until_decided(
        record: &mut Record,
        draws: &mut Draws,
        mut took: impl FnMut(&mut Draws, Path) -> Sample,
    ) -> (Option<Verdict>, usize) {
        for n in 1..=100 {
            one(record, &BUILD, 1000, draws, &mut took);
            if let Stage::Decided(verdict) = record.stage {
                return (Some(verdict), n);
            }
        }
        (None, 100)
    }

    #[test]
    fn a_plain_winner_is_found_by_its_fourth_run_and_costs_none_on_the_bytecode() {
        let mut draws = Draws(1);
        let mut record = Record::new();
        record.add_before(run(500_000, 8000.0));
        record.add_before(run(500_000, 7600.0));
        // The first run of the build finds nothing in memory: no sample.
        let mut n = 0;
        let (verdict, at) = until_decided(&mut record, &mut draws, |_, path| {
            assert_eq!(path, Path::Native);
            n += 1;
            run(500_000, if n == 1 { 90_000.0 } else { 1500.0 })
        });
        assert_eq!((verdict, at), (Some(Verdict::Faster), 4));
        assert_eq!((record.came.native, record.came.bytecode), (3, 2));
        assert_eq!(record.came.ratio, 1974, "1.5 of the least, 7.6 ms");
        // From here on nothing is timed.
        let choice = record.choose(&BUILD, 2000, || true, || panic!("nothing is drawn"));
        assert_eq!((choice.path, choice.timed), (Path::Native, false));
    }

    /// One slow check on a busy machine sends a plain winner to the trial.
    /// The trial ends as soon as its last three runs on the native code are
    /// plainly faster, long before both paths have the five of a look.
    #[test]
    fn a_plain_winner_with_one_slow_check_is_found_by_three_more_of_its_runs() {
        for seed in 1..=20 {
            let mut draws = Draws(seed);
            let mut record = Record::new();
            record.add_before(run(500_000, 8000.0));
            record.add_before(run(500_000, 7600.0));
            let (mut native, mut bytecode) = (0, 0);
            let (verdict, _) = until_decided(&mut record, &mut draws, |_, path| {
                if path == Path::Bytecode {
                    bytecode += 1;
                    return run(500_000, 7800.0);
                }
                native += 1;
                // The first finds nothing in memory, the fourth is the slow check.
                run(
                    500_000,
                    if native == 1 || native == 4 {
                        9000.0
                    } else {
                        1500.0
                    },
                )
            });
            assert_eq!(verdict, Some(Verdict::Faster));
            assert_eq!(native, 7, "four before the trial and three in it");
            assert_eq!(
                (record.came.native, record.came.bytecode),
                (3, 2 + bytecode),
                "the last three, held to every run on the bytecode"
            );
        }
    }

    #[test]
    fn nine_tenths_of_the_least_is_not_plain() {
        for (micros, plain) in [(899.0, true), (901.0, false)] {
            let mut record = Record::new();
            record.add_before(run(100_000, 1000.0));
            record.add_before(run(100_000, 5000.0));
            for _ in 0..4 {
                let choice = record.choose(&BUILD, 1000, || true, || true);
                assert!(record.add(&choice, run(100_000, micros), 1000, &capacity));
            }
            let says = match plain {
                true => Stage::Decided(Verdict::Faster),
                false => Stage::Trial,
            };
            assert_eq!(record.stage, says, "{micros}");
            // The checks are no draws of the trial.
            assert_eq!(record.timed(), (0, 0));
        }
    }

    #[test]
    fn a_build_with_no_run_on_the_bytecode_to_be_held_to_gets_one() {
        // The first run of the script took its native code while it ran, and
        // was no sample. The fifth of the runs after it is on the bytecode.
        let mut record = Record::new();
        let mut draws = Draws(3);
        let mut paths = Vec::new();
        let (verdict, at) = until_decided(&mut record, &mut draws, |_, path| {
            paths.push(path);
            run(100_000, if path == Path::Native { 500.0 } else { 1000.0 })
        });
        assert_eq!((verdict, at), (Some(Verdict::Faster), 5));
        let native = Path::Native;
        assert_eq!(paths, [native, native, native, native, Path::Bytecode]);
        assert_eq!((record.came.native, record.came.bytecode), (3, 1));
        // It is one run, whatever it says: where the native code is not
        // plainly the faster, or did other work, the trial begins.
        for (steps, micros) in [(100_000, 550.0), (300_000, 9000.0)] {
            let mut record = Record::new();
            for n in 1..=5 {
                assert_ne!(record.stage, Stage::Trial, "run {n}");
                one(
                    &mut record,
                    &BUILD,
                    1000,
                    &mut draws,
                    |_, path| match path {
                        Path::Native => run(100_000, 500.0),
                        Path::Bytecode => run(steps, micros),
                    },
                );
            }
            assert_eq!(record.stage, Stage::Trial, "{steps} steps in {micros}");
            assert_eq!(record.timed(), (0, 0));
        }
        // Two runs at once that were both told to use the native code.
        let mut record = Record::new();
        for _ in 0..3 {
            one(&mut record, &BUILD, 1000, &mut draws, |_, _| {
                run(100_000, 500.0)
            });
        }
        let both = [(); 2].map(|()| record.choose(&BUILD, 1000, || true, || true));
        for choice in both {
            assert_eq!(choice.path, Path::Native);
            assert!(record.add(&choice, run(100_000, 500.0), 1000, &capacity));
        }
        assert_eq!((record.stage, record.timed()), (Stage::Checking, (4, 0)));
        let next = record.choose(&BUILD, 1000, || true, || panic!("nothing is drawn"));
        assert_eq!((next.path, next.timed), (Path::Bytecode, true));
    }

    /// Runs of a script whose first run got its native code while it ran, until the record is
    /// decided: each takes `took` microseconds by its path, and a run that is to have its
    /// native code off now and then would have taken `parts` without, where it was long enough
    /// to know. The runs by their paths.
    fn by_parts(
        record: &mut Record,
        draws: &mut Draws,
        mut took: impl FnMut(&mut Draws, Path) -> f64,
        mut parts: impl FnMut(usize) -> Option<f64>,
    ) -> Vec<Path> {
        let mut paths = Vec::new();
        while !matches!(record.stage, Stage::Decided(_)) && paths.len() < 100 {
            let choice = record.choose(&BUILD, 1000, || true, || draws.next() >> 40 & 1 == 1);
            let checks = record.stage == Stage::Checking && choice.path == Path::Native;
            assert_eq!(choice.in_parts, checks, "in parts where it's checked");
            let sample = run(100_000, took(draws, choice.path));
            let without = { choice.in_parts.then(|| parts(paths.len())) }.flatten();
            let without = without.map(|micros| Sample {
                reckoned: true,
                ..run(100_000, micros)
            });
            paths.push(choice.path);
            record.add_among(&choice, (sample, without), 1000, &capacity, Kinds::Ordered);
        }
        paths
    }

    #[test]
    fn a_build_is_held_to_parts_of_its_own_runs_and_no_run_is_on_the_bytecode() {
        let mut draws = Draws(5);
        let mut record = Record::new();
        let paths = by_parts(&mut record, &mut draws, |_, _| 500.0, |_| Some(15_000.0));
        assert_eq!(record.stage, Stage::Decided(Verdict::Faster));
        // The first run of a build is no sample.
        assert_eq!(paths, [Path::Native; 4]);
        let came = |native, held| Came {
            held,
            ratio: 333,
            native,
            bytecode: 0,
        };
        assert_eq!(record.came, came(3, Held::Parts));
        // Most of its runs are over before a part of them is due.
        let mut record = Record::new();
        let some = |n: usize| (n % 3 == 0).then_some(15_000.0);
        let paths = by_parts(&mut record, &mut draws, |_, _| 500.0, some);
        assert_eq!(paths, [Path::Native; 10]);
        assert_eq!(record.came, came(3, Held::Parts));
        // Where parts of one run say that the two are near, it takes more runs, and not one of
        // them is on the bytecode.
        let mut record = Record::new();
        let one = |n: usize| Some(if n == 2 { 510.0 } else { 15_000.0 });
        let paths = by_parts(&mut record, &mut draws, |_, _| 500.0, one);
        assert_eq!(paths, [Path::Native; 1 + MOST_CHECKS]);
        assert_eq!(record.came, came(12, Held::Parts));
    }

    #[test]
    fn a_loser_that_was_checked_in_parts_is_found_and_costs_little_until_then() {
        for seed in 1..=100 {
            let mut draws = Draws(seed);
            let mut record = Record::new();
            // The parts are a tenth off in either direction.
            let mut parts = Draws(seed * 31);
            let paths = by_parts(
                &mut record,
                &mut draws,
                |draws, path| {
                    let own = if path == Path::Native { 1150.0 } else { 1000.0 };
                    own * draws.about_one(0.05)
                },
                |_| Some(1000.0 * parts.about_one(0.1)),
            );
            assert_eq!(record.stage, Stage::Decided(Verdict::Slower), "{seed}");
            assert_eq!(record.came.held, Held::Runs);
            assert!(paths.len() <= 50, "{seed}: {} runs", paths.len());
        }
        // No whole run is on the bytecode where that takes a fifth longer or more.
        for seed in 1..=100 {
            let mut draws = Draws(seed);
            let mut record = Record::new();
            let mut parts = Draws(seed * 31);
            let paths = by_parts(
                &mut record,
                &mut draws,
                |draws, _| 1000.0 * draws.about_one(0.03),
                |_| Some(1200.0 * parts.about_one(0.05)),
            );
            assert_eq!(record.stage, Stage::Decided(Verdict::Faster), "{seed}");
            assert!(!paths.contains(&Path::Bytecode), "{seed}: {paths:?}");
        }
    }

    #[test]
    fn a_short_run_is_held_to_how_the_first_one_began() {
        let mut draws = Draws(9);
        let none = |_: usize| None;
        for (pace, says) in [
            (150.0, Stage::Decided(Verdict::Faster)),
            (10.1, Stage::Decided(Verdict::Faster)),
            // It isn't twice as fast by that. One run on the bytecode says it.
            (9.9, Stage::Checking),
            (6.0, Stage::Checking),
            (5.7, Stage::Trial),
            (4.0, Stage::Trial),
        ] {
            // Its first run took its native code while it ran, and each step until then `pace`
            // nanoseconds. The later ones take 5.
            let mut record = Record::new();
            record.add_before(run(100_000, 2_000.0).at_a_pace(pace));
            for n in 1..=4 {
                assert!(
                    !matches!(record.stage, Stage::Trial | Stage::Decided(_)),
                    "run {n}"
                );
                let choice = record.choose(&BUILD, 1000, || true, || panic!("nothing is drawn"));
                assert_eq!(choice.path, Path::Native);
                record.add(&choice, run(100_000, 500.0), 1000, &capacity);
            }
            assert_eq!(record.stage, says, "{pace}");
            if says == Stage::Decided(Verdict::Faster) {
                assert_eq!(record.came.held, Held::Beginning);
                assert_eq!((record.came.native, record.came.bytecode), (3, 0));
            }
            if says == Stage::Checking {
                let choice = record.choose(&BUILD, 1000, || true, || panic!("nothing is drawn"));
                assert_eq!((choice.path, choice.timed), (Path::Bytecode, true));
                record.add(&choice, run(100_000, 700.0), 1000, &capacity);
                assert_eq!(record.stage, Stage::Decided(Verdict::Faster));
                let came = (record.came.held, record.came.native, record.came.bytecode);
                assert_eq!(came, (Held::Runs, 3, 1));
            }
            // It did other work: nothing is there to hold the checks to but a whole run.
            let mut record = Record::new();
            record.add_before(run(900_000, 2_000.0).at_a_pace(pace));
            let paths = by_parts(&mut record, &mut draws, |_, _| 500.0, none);
            assert_eq!(paths[4], Path::Bytecode, "{pace}");
        }
    }

    #[test]
    fn a_run_on_the_bytecode_is_reckoned_from_a_pace_or_from_how_much_longer_it_takes() {
        let took = run(1_000_000, 4_000.0);
        let without = took.without_native_code(12_000_000.0);
        assert_eq!((without.steps, without.nanos), (1_000_000, 16_000_000));
        let began = took.at_a_pace(12.5);
        assert_eq!((began.steps, began.nanos), (1_000_000, 12_500_000));
        assert!(without.reckoned && began.reckoned && !took.reckoned);
        // Native code that is far slower: no time is less than none.
        assert_eq!(took.without_native_code(-5_000_000.0).nanos, 0);
    }

    #[test]
    fn a_loser_goes_back_to_its_bytecode_and_stays_there() {
        for seed in 1..=200 {
            let mut draws = Draws(seed);
            let mut record = Record::new();
            record.add_before(run(180_000, 3000.0));
            let (verdict, at) = until_decided(&mut record, &mut draws, |draws, path| {
                let own = if path == Path::Native { 1.10 } else { 1.0 };
                run(180_000, 3000.0 * own * draws.about_one(0.08))
            });
            assert_eq!(verdict, Some(Verdict::Slower), "seed {seed}, {at} runs");
            assert!(
                (10_300..11_800).contains(&record.came.ratio),
                "{:?}",
                record.came
            );
            let choice = record.choose(&BUILD, 5000, || true, || panic!("nothing is drawn"));
            assert_eq!((choice.path, choice.timed), (Path::Bytecode, false));
            // It stands where nothing is timed as well. Another build, and
            // a verdict that is old, are not that: the native code is used.
            let untimed = |build: &Build, now| {
                record.choose(build, now, || false, || panic!("nothing is drawn"))
            };
            assert_eq!(untimed(&BUILD, 5000), choice);
            for (build, now) in [(ANOTHER, 5000), (BUILD, 5000 + HOLDS)] {
                let choice = untimed(&build, now);
                assert_eq!((choice.path, choice.timed), (Path::Native, false));
            }
        }
    }

    #[test]
    fn paths_that_are_the_same_keep_the_native_code() {
        let mut slower = 0;
        for seed in 1..=2000 {
            let mut draws = Draws(seed);
            let mut record = Record::new();
            record.add_before(run(180_000, 3000.0));
            let (verdict, _) = until_decided(&mut record, &mut draws, |draws, _| {
                run(180_000, 3000.0 * draws.about_one(0.15))
            });
            slower += usize::from(verdict == Some(Verdict::Slower));
        }
        // One in two hundred at the most, a chance at each of six looks
        // with a margin before it.
        assert!(slower <= 10, "{slower} of 2000 trials");
    }

    #[test]
    fn the_draws_never_leave_one_path_far_behind() {
        for luck in [false, true] {
            let mut record = Record::new();
            for n in 0..200 {
                let choice = record.choose(&BUILD, 1000, || true, || luck);
                // Two paces no look can tell apart.
                let sample = run(100_000, 1000.0 + f64::from(n % 7));
                record.add(&choice, sample, 1000, &capacity);
                let (native, bytecode) = record.timed();
                assert!(
                    native.abs_diff(bytecode) <= BEHIND.max(CHECKS),
                    "{native}, {bytecode}"
                );
                if matches!(record.stage, Stage::Decided(_)) {
                    break;
                }
            }
            assert_eq!(record.stage, Stage::Decided(Verdict::Same));
            assert_eq!(record.came.native.min(record.came.bytecode), 40);
        }
    }

    #[test]
    fn another_build_starts_over_and_a_late_run_of_the_old_one_changes_nothing() {
        let mut draws = Draws(5);
        let mut record = Record::new();
        record.add_before(run(180_000, 3000.0));
        let slow =
            |_: &mut Draws, path| run(180_000, if path == Path::Native { 4000.0 } else { 3000.0 });
        assert_eq!(
            until_decided(&mut record, &mut draws, slow).0,
            Some(Verdict::Slower)
        );
        // A run of the old build is still going when the first run of the
        // next one ends.
        let mut late = record.choose(&BUILD, 1000, || true, || true);
        late.timed = true;
        let first = record.choose(&ANOTHER, 1000, || true, || panic!("nothing is drawn"));
        assert_eq!((first.path, first.timed), (Path::Native, true));
        assert!(record.add(&first, run(180_000, 9000.0), 1000, &capacity));
        assert_eq!((record.stage, record.build), (Stage::Checking, ANOTHER));
        assert_eq!(record.looks, 0, "its trial has every look before it");
        let as_it_was = record.clone();
        assert!(!record.add(&late, run(180_000, 1.0), 1000, &capacity));
        assert_eq!(record, as_it_was);
        // The bytecode's runs of the trial are what the next build is held
        // to: it needs none of its own to be plainly faster.
        for _ in 0..3 {
            let choice = record.choose(&ANOTHER, 1000, || true, || panic!("nothing is drawn"));
            record.add(&choice, run(180_000, 1000.0), 1000, &capacity);
        }
        assert_eq!(record.stage, Stage::Decided(Verdict::Faster));
        // Two runs at once were both the first of a build: one of them is.
        let mut record = Record::new();
        let two = [0, 1].map(|_| record.choose(&BUILD, 1000, || true, || true));
        for (choice, stage) in two.iter().zip([Stage::Checking, Stage::Checking]) {
            assert!(record.add(choice, run(180_000, 1000.0), 1000, &capacity));
            assert_eq!(record.stage, stage);
        }
        assert_eq!(record.timed(), (1, 0));
    }

    #[test]
    fn a_verdict_holds_thirty_days_and_not_into_the_past() {
        let mut draws = Draws(8);
        let mut record = Record::new();
        record.add_before(run(180_000, 3000.0));
        let (verdict, _) = until_decided(&mut record, &mut draws, |_, path| {
            run(180_000, if path == Path::Native { 4000.0 } else { 3000.0 })
        });
        assert_eq!((verdict, record.decided), (Some(Verdict::Slower), 1000));
        let at = |now| {
            let choice = record.choose(&BUILD, now, || true, || panic!("nothing is drawn"));
            (choice.path, choice.timed)
        };
        assert_eq!(at(1000 + HOLDS), (Path::Bytecode, false));
        assert_eq!(
            at(1001 + HOLDS),
            (Path::Native, true),
            "it is looked at again"
        );
        assert_eq!(at(999), (Path::Native, true), "the clock was set back");
        let choice = record.choose(&BUILD, 1001 + HOLDS, || true, || true);
        assert!(record.add(&choice, run(180_000, 4000.0), 1001 + HOLDS, &capacity));
        assert_eq!(record.stage, Stage::Checking);
        assert_eq!(
            record.before.len(),
            6,
            "with the bytecode's runs of the trial"
        );
    }

    #[test]
    fn only_as_much_work_is_compared() {
        // Two commands of one script, one of a thousand steps and one of a
        // million. The native code costs both 4%, and neither says so of
        // the other: their paces are two hundred times apart.
        let mut draws = Draws(11);
        let mut record = Record::new();
        let took = |draws: &mut Draws, path| {
            let own = if path == Path::Native { 1.06 } else { 1.0 } * draws.about_one(0.04);
            match draws.below(2) {
                0 => run(1_000, 5000.0 * own),
                _ => run(1_000_000, 25_000.0 * own),
            }
        };
        assert_eq!(
            until_decided(&mut record, &mut draws, took).0,
            Some(Verdict::Slower)
        );
        // Work that is never the same twice is never compared: it stays.
        let mut steps = 1000;
        let mut record = Record::new();
        let (verdict, _) = until_decided(&mut record, &mut draws, |_, path| {
            steps += steps / 10;
            run(steps, if path == Path::Native { 900.0 } else { 300.0 })
        });
        assert_eq!(verdict, Some(Verdict::Same));
        assert_eq!(record.came.ratio, 10_000);
    }

    #[test]
    fn many_short_runs_that_lose_a_little_do_not_outvote_a_long_one_that_gains() {
        let mut draws = Draws(21);
        let mut record = Record::new();
        let (verdict, _) = until_decided(&mut record, &mut draws, |draws, path| {
            let native = path == Path::Native;
            match draws.below(5) {
                0 => run(9_000_000, if native { 20_000.0 } else { 90_000.0 }),
                _ => run(
                    1_000,
                    if native { 1100.0 } else { 1000.0 } * draws.about_one(0.02),
                ),
            }
        });
        assert_ne!(verdict, Some(Verdict::Slower));
    }

    #[test]
    fn cores_are_compared_with_their_own_kind() {
        // On a weak core everything takes three times as long. The native
        // code is 8% slower on both.
        let on = |core: u16, micros: f64| Sample {
            core,
            ..run(180_000, micros * if core < 6 { 1.0 } else { 3.0 })
        };
        let mut draws = Draws(4);
        let mut record = Record::new();
        let (verdict, at) = until_decided(&mut record, &mut draws, |draws, path| {
            let own = if path == Path::Native { 1.08 } else { 1.0 };
            let core = if draws.below(2) == 0 { 2 } else { 15 };
            on(core, 1000.0 * own * draws.about_one(0.04))
        });
        assert_eq!(verdict, Some(Verdict::Slower), "after {at}");
        // The native code on weak cores against the bytecode on strong
        // ones: with less time all the same it is plainly faster, and with
        // more nothing is said.
        for (native, verdict) in [(200.0, Verdict::Faster), (900.0, Verdict::Same)] {
            let mut record = Record::new();
            record.add_before(on(2, 1000.0));
            let (came, _) = until_decided(&mut record, &mut draws, |_, path| match path {
                Path::Native => on(15, native),
                Path::Bytecode => on(2, 1000.0),
            });
            assert_eq!(came, Some(verdict), "{native}");
        }
        // The other way round the core may be all of it.
        let mut record = Record::new();
        record.add_before(on(15, 1000.0));
        let (came, _) = until_decided(&mut record, &mut draws, |_, path| match path {
            Path::Native => on(2, 1000.0),
            Path::Bytecode => on(15, 1000.0),
        });
        assert_eq!(came, Some(Verdict::Same));
    }

    #[test]
    fn kinds_that_are_only_told_apart_are_held_to_their_own_alone() {
        // Two kinds of core of which nobody says which does more: 1024 and
        // 512 stand for them. The native code on the one took a fifth of
        // what the bytecode took on the other.
        let stands_for = |kind: u16| 1024 >> kind;
        let on = |kind: u16, micros: f64| Sample {
            core: kind,
            ..run(180_000, micros)
        };
        let came = |bytecode: u16, native: u16, kinds: Kinds| {
            let mut draws = Draws(11);
            let mut record = Record::new();
            record.add_before(on(bytecode, 1000.0));
            for _ in 0..200 {
                let draw = draws.next() >> 40 & 1 == 1;
                let choice = record.choose(&BUILD, 1000, || true, || draw);
                if !choice.timed {
                    break;
                }
                let sample = match choice.path {
                    Path::Native => on(native, 200.0),
                    Path::Bytecode => on(bytecode, 1000.0),
                };
                record.add_among(&choice, (sample, None), 1000, &stands_for, kinds);
            }
            (record.stage, record.came)
        };
        // With an order, the code on the weaker core is plainly faster
        // after its checks, and the other way round nothing is said.
        let plain = Stage::Decided(Verdict::Faster);
        let (stage, read) = came(0, 1, Kinds::Ordered);
        assert_eq!((stage, read.native), (plain, CHECKS as u16));
        assert_eq!(came(1, 0, Kinds::Ordered).0, Stage::Decided(Verdict::Same));
        // Without one neither way round says anything: every run of the
        // trial is on a kind of its own path alone, no two are compared,
        // and after the last look the native code stays as a model's pick.
        for (bytecode, native) in [(0, 1), (1, 0)] {
            let (stage, read) = came(bytecode, native, Kinds::Apart);
            assert_eq!(stage, Stage::Decided(Verdict::Same), "{native}");
            assert_eq!(read.ratio, 10_000, "nothing was compared");
            assert!(usize::from(read.native) >= MOST, "to the last look");
        }
        // Runs of one kind are held to each other whichever kind it is.
        for kind in [0, 1] {
            let (stage, read) = came(kind, kind, Kinds::Apart);
            assert_eq!((stage, read.native), (plain, CHECKS as u16), "{kind}");
            assert_eq!(read.ratio, 2000);
        }
    }

    /// Records at every stage.
    fn every_stage() -> Vec<Record> {
        let mut draws = Draws(17);
        let mut all = vec![Record::new()];
        for native in [2900.0, 3000.0, 3400.0, 400.0] {
            let mut record = Record::new();
            record.add_before(run(180_000, 3000.0));
            for _ in 0..100 {
                one(
                    &mut record,
                    &BUILD,
                    1_800_000_000,
                    &mut draws,
                    |draws, path| {
                        let own = if path == Path::Native { native } else { 3000.0 };
                        run(180_000, own * draws.about_one(0.03))
                    },
                );
                all.push(record.clone());
            }
        }
        for parts in [15_000.0, 1_000.0] {
            let mut record = Record::new();
            record.add_before(run(100_000, 1.0).at_a_pace(parts / 100.0));
            let mut now = record.clone();
            by_parts(
                &mut now,
                &mut draws,
                |_, _| 990.0,
                |n| (n % 2 == 0).then_some(parts),
            );
            all.extend([record, now]);
        }
        for stage in Stage::ALL {
            let landed = Record {
                stage: Stage::Landed,
                ..Record::new()
            };
            assert!(
                stage == Stage::Landed || all.iter().any(|r| r.stage == stage),
                "{stage:?}"
            );
            all.push(landed);
        }
        all
    }

    #[test]
    fn a_records_bytes_give_it_back_and_no_others_do() {
        let module = [3; 32];
        for record in every_stage() {
            let bytes = record.to_bytes(&module);
            assert!(bytes.len() <= MOST_BYTES);
            assert_eq!(Record::from_bytes(&module, &bytes), Some(record));
        }
        let record = every_stage().pop().expect("some");
        let bytes = record.to_bytes(&module);
        assert_eq!(
            Record::from_bytes(&[4; 32], &bytes),
            None,
            "another module's"
        );
        for at in 0..bytes.len() {
            let mut other = bytes.clone();
            other[at] ^= 1;
            assert_eq!(Record::from_bytes(&module, &other), None, "byte {at}");
            assert_eq!(
                Record::from_bytes(&module, &bytes[..at]),
                None,
                "cut at {at}"
            );
        }
        assert_eq!(
            Record::from_bytes(&module, &[bytes, vec![0]].concat()),
            None
        );
        // Under a seal that holds: what no record says is refused too.
        let sealed = |change: &dyn Fn(&mut Vec<u8>)| {
            let mut said = record.to_bytes(&module);
            said.truncate(said.len() - SEAL_LEN);
            change(&mut said);
            let seal = blake3::hash(&said);
            said.extend_from_slice(seal.as_bytes());
            Record::from_bytes(&module, &said)
        };
        assert!(sealed(&|_| ()).is_some());
        for (at, byte) in [
            (0, 0),
            (8, 2),
            (10, 7),
            (11, 7),
            (12, 9),
            (13, 44),
            (14, 44),
            (15, 3),
        ] {
            assert_eq!(sealed(&|said| said[at] = byte), None, "{byte} at {at}");
        }
        for count in [12, 13, 14] {
            assert_eq!(sealed(&|said| said[count] += 1), None, "a sample short");
        }
        // Counts one past their bounds, with as many samples as they say.
        for (at, most) in [(12, MOST_BEFORE), (13, MOST_DRAWN), (14, MOST_DRAWN)] {
            for (n, reads) in [(most, true), (most + 1, false)] {
                let read = sealed(&|said| {
                    said.truncate(HEADER_LEN);
                    said[12..15].fill(0);
                    said[at] = n as u8;
                    said.resize(HEADER_LEN + n * SAMPLE_LEN, 1);
                });
                assert_eq!(read.is_some(), reads, "{n} at {at}");
            }
        }
    }

    #[test]
    fn a_sample_holds_the_longest_run_and_the_last_core() {
        for sample in [
            Sample {
                steps: 0,
                nanos: 0,
                core: 0,
                reckoned: false,
            },
            Sample {
                steps: MOST_STEPS,
                nanos: MOST_NANOS,
                core: u16::MAX,
                reckoned: true,
            },
            Sample {
                steps: 1,
                nanos: 2,
                core: 3,
                reckoned: false,
            },
        ] {
            assert_eq!(Sample::from_bytes(&sample.to_bytes()), Some(sample));
        }
        let longer = Sample {
            steps: u64::MAX,
            nanos: u64::MAX,
            core: 1,
            reckoned: false,
        };
        let held = Sample::from_bytes(&longer.to_bytes()).expect("reads");
        assert_eq!((held.steps, held.nanos), (MOST_STEPS, MOST_NANOS));
        assert_eq!((held.core, held.reckoned), (1, false));
        assert_eq!(
            Sample {
                steps: 0,
                nanos: 5,
                core: 0,
                reckoned: false,
            }
            .pace(),
            5.0
        );
    }

    /// The runs recorded for the study, by set and case, in the order they
    /// were made (`docs/research/data/learning/README.md`).
    fn recordings() -> BTreeMap<(&'static str, &'static str), Vec<(Path, Sample)>> {
        let mut all: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for line in include_str!("../docs/research/data/learning/runs.tsv")
            .lines()
            .skip(1)
        {
            let row: Vec<&str> = line.split('\t').collect();
            let [set, case, path, steps, micros, core] = row[..] else {
                panic!("{line}");
            };
            let path = match path {
                "native" => Path::Native,
                _ => Path::Bytecode,
            };
            let number = |s: &str| s.parse::<u64>().expect("a number");
            let sample = Sample {
                steps: number(steps),
                nanos: number(micros) * 1000,
                core: number(core) as u16,
                reckoned: false,
            };
            // The commands of one script are one script.
            let case = if set == "cigo" { "its commands" } else { case };
            all.entry((set, case)).or_default().push((path, sample));
        }
        all
    }

    /// What 100 runs of a script came to after a build, many times over.
    struct Played {
        /// How many trials of a hundred came to each verdict: faster, the
        /// same, slower, none yet.
        came: [f64; 4],
        /// The runs it took, the median.
        at: usize,
        /// The native code's time over the bytecode's.
        ratio: f64,
        /// What the runs took beyond as many on the faster path, in
        /// percent, writes and all.
        beyond: f64,
    }

    /// The rule played over recorded runs from `trials` places in them. A
    /// run on the path it asks for is the next of that path in the
    /// recording, so what one run shares with the next stays shared.
    /// `itself` is a path that is both.
    fn play(runs: &[(Path, Sample)], itself: Option<Path>, trials: usize) -> Played {
        let mean = |path: Path| {
            let of: Vec<f64> = runs
                .iter()
                .filter(|run| run.0 == itself.unwrap_or(path))
                .map(|run| run.1.nanos as f64)
                .collect();
            of.iter().sum::<f64>() / of.len() as f64
        };
        let (native, bytecode) = (mean(Path::Native), mean(Path::Bytecode));
        /// A record's write, as measured: a file made, written and renamed.
        const WRITE: f64 = 22_000.0;
        let mut draws = Draws(0x2023_1223);
        let share = 100.0 / trials as f64;
        let (mut came, mut ats, mut beyond) = ([0.0; 4], Vec::new(), 0.0);
        for _ in 0..trials {
            let mut at = draws.below(runs.len());
            let mut next = |path: Path| {
                let path = itself.unwrap_or(path);
                loop {
                    let run = &runs[at % runs.len()];
                    at += 1;
                    if run.0 == path {
                        return run.1;
                    }
                }
            };
            let mut record = Record::new();
            record.add_before(next(Path::Bytecode));
            record.add_before(next(Path::Bytecode));
            let (mut decided, mut cost) = (100, 0.0);
            for n in 1..=100 {
                let choice = one(&mut record, &BUILD, 1000, &mut draws, |_, path| next(path));
                cost += if choice.path == Path::Native {
                    native
                } else {
                    bytecode
                };
                cost += if choice.timed { WRITE } else { 0.0 };
                if matches!(record.stage, Stage::Decided(_)) {
                    decided = decided.min(n);
                }
            }
            beyond += cost / (100.0 * native.min(bytecode)) - 1.0;
            ats.push(decided);
            came[match record.stage {
                Stage::Decided(Verdict::Faster) => 0,
                Stage::Decided(Verdict::Same) => 1,
                Stage::Decided(Verdict::Slower) => 2,
                _ => 3,
            }] += share;
        }
        ats.sort_unstable();
        Played {
            came,
            at: ats[ats.len() / 2],
            ratio: native / bytecode,
            beyond: beyond * share,
        }
    }

    /// The rule against the runs it was made for: 4,976 of them, timed on
    /// a machine with three kinds of core, idle and busy, pinned and free.
    /// What it does with each case is a line of its output.
    fn against_the_recordings(trials: usize) {
        let (mut all, mut losers) = (Vec::new(), 0);
        for ((set, case), runs) in recordings() {
            let played = play(&runs, None, trials);
            println!(
                "{set:4} {case:13} native {:.3}: faster {:5.1}%, the same {:5.1}%, slower {:5.1}%, none {:4.1}%, after {:3} runs; {:.2}% beyond the best path, native alone {:.2}%",
                played.ratio,
                played.came[0],
                played.came[1],
                played.came[2],
                played.came[3],
                played.at,
                played.beyond,
                (played.ratio.max(1.0) - 1.0) * 100.0
            );
            match played.ratio {
                // The two that lose: `richards`, and cigo warmed by hand.
                ratio if ratio > 1.03 => {
                    losers += 1;
                    assert!(played.came[2] >= 95.0, "{set} {case}: {:?}", played.came);
                    assert!(played.beyond < (ratio - 1.0) * 50.0, "{set} {case}");
                }
                ratio => {
                    assert!(played.came[2] <= 5.0, "{set} {case}: {:?}", played.came);
                    if ratio < 0.8 {
                        assert!(played.came[0] > 99.9 && played.at == 4, "{set} {case}");
                    }
                }
            }
            assert!(played.beyond < 2.0, "{set} {case}: {:.2}%", played.beyond);
            all.push(played.beyond);
        }
        assert_eq!((all.len(), losers), (40, 4));
        let mean = all.iter().sum::<f64>() / all.len() as f64;
        println!("in the mean {mean:.2}% beyond the best path");
        assert!(mean < 0.7, "{mean}");
        // A path held to itself: whatever is found is noise.
        let mut slower = Vec::new();
        for ((set, case), runs) in recordings() {
            if set == "free" || set == "busy" {
                for path in [Path::Native, Path::Bytecode] {
                    let played = play(&runs, Some(path), trials);
                    assert!(
                        played.came[2] <= 5.0,
                        "{set} {case} {path:?}: {:?}",
                        played.came
                    );
                    slower.push(played.came[2]);
                }
            }
        }
        let share = slower.iter().sum::<f64>() / slower.len() as f64;
        println!(
            "a path held to itself is found slower in {share:.2}% of {} trials of 100 runs",
            slower.len() * trials
        );
        assert!(share <= 1.0, "{share}");
    }

    #[test]
    fn the_rule_finds_the_losers_among_recorded_runs_and_leaves_the_winners() {
        against_the_recordings(25);
    }

    /// The table of `docs/research/learning.md`.
    #[test]
    #[ignore = "three minutes in a debug build: cargo test --release --lib -- --ignored --nocapture a_thousand"]
    fn a_thousand_trials_of_each_recorded_case() {
        against_the_recordings(1000);
    }
}
