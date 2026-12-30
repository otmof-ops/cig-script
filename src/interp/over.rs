// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! A run on the tree-walker that starts over on the VM (decision 0016).
//!
//! The first runs of a long script are the tree-walker's, because making its
//! bytecode takes longer than most runs do. One that goes on all the same
//! would be on the VM better. It cannot go over in the middle: the two engines
//! hold a script's variables and its place in it in ways of their own. But a
//! script changes nothing outside itself except in a `burn` block, so a run
//! that opened none can be thrown away and begun again, and nobody can tell.
//!
//! What it printed is out already. The second run prints it again, as the same
//! script with the same input does, and as much of it as is out is left out
//! ([`Interp::write_exhaled`]). That holds only for a script that has read
//! nothing which may be another the second time: a file, a clock.
//!
//! So while such a run is on, the interpreter notes three things: whether it
//! did something that is done once ([`Done::Once`]), whether it read something
//! ([`Done::Read`]), and what it printed. When its count comes to the place
//! the caller named ([`Interp::looks_at`]), it leaves the script, or goes on
//! for good.

use super::Interp;
use crate::diagnostics::{Diagnostic, Kind};
use crate::syntax::span::Span;
use crate::value::{Builtin, Effect};

/// What a run has done, as far as doing it again goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Done {
    /// Worked things out, and printed: a second run does the same.
    #[default]
    Again,
    /// Read something that may be another the next time.
    Read,
    /// Something that is done once: a change to the world, a wait, a line of
    /// standard input.
    Once,
}

/// A run's part in starting over.
#[derive(Default)]
pub(crate) struct Over {
    /// It may: notes are taken.
    looks: bool,
    /// The count at which it looks whether it does.
    at: u64,
    done: Done,
    /// It is to start over: the script is being left.
    starts: bool,
    /// What it printed so far, and a hash of it.
    printed: Printed,
    /// What the run before this one printed, which this one leaves out.
    out_already: Option<Printed>,
}

/// So many bytes of output, and which.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Printed {
    bytes: u64,
    /// FNV-1a: it tells two outputs apart that a defect made, and holds
    /// against nobody who wants them alike.
    hash: u64,
}

impl Default for Printed {
    fn default() -> Printed {
        Printed {
            bytes: 0,
            hash: 0xcbf2_9ce4_8422_2325,
        }
    }
}

impl Printed {
    fn add(&mut self, line: &[u8]) {
        self.bytes = self.bytes.saturating_add(line.len() as u64);
        for byte in line {
            self.hash = (self.hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
}

impl Over {
    /// The run called `b`.
    #[inline(always)]
    pub(super) fn called(&mut self, b: &Builtin) {
        if self.looks {
            self.note(match (b.repeats, b.effect) {
                (false, _) => Done::Once,
                (true, Effect::Pure) => Done::Again,
                (true, Effect::Read) => Done::Read,
                (true, _) => Done::Once,
            });
        }
    }

    /// The run did `what`.
    #[inline(always)]
    pub(super) fn note(&mut self, what: Done) {
        self.done = self.done.max(what);
    }

    /// The script is being left, and nothing of it runs any more.
    #[inline(always)]
    pub(super) fn leaves(&self) -> bool {
        self.starts
    }
}

/// Two runs of one script on one input that print two things: a defect, and
/// better said than left in the output.
fn another_output() -> Diagnostic {
    let what = "the script printed something else when it started over on the bytecode VM";
    Diagnostic::new(Kind::Internal, what)
        .code("E900")
        .with_hint("cig run --engine vm runs it on the VM from the start")
}

impl Interp {
    /// This run, on the tree-walker, looks at its `steps`th step whether it
    /// starts over.
    pub(crate) fn looks_at(&mut self, steps: u64) {
        self.over = Over {
            looks: true,
            at: steps.max(1),
            ..Over::default()
        };
        self.stop_at(steps.max(1));
    }

    /// The run is to start over: the script was left for that.
    pub(crate) fn starts_over(&self) -> bool {
        self.over.starts
    }

    /// The count has come to a stop at `s`: is it the one this run looks at?
    /// Then it goes on for good, or leaves the script here, past every
    /// `ashtray` and `finally`.
    #[cold]
    #[inline(never)]
    pub(super) fn look_whether_to_start_over(
        &mut self,
        s: u64,
        span: Span,
    ) -> Result<(), Diagnostic> {
        if !self.over.looks || s < self.over.at {
            return Ok(());
        }
        self.over.looks = false;
        self.stop_at(u64::MAX);
        let may = match self.over.done {
            Done::Again => true,
            Done::Read => self.over.printed.bytes == 0,
            Done::Once => false,
        };
        if !may || self.burn_depth != 0 {
            return Ok(());
        }
        self.over.starts = true;
        // What `exit()` sets: no `ashtray` takes this for an error.
        self.exit_requested = Some(0);
        Err(Diagnostic::new(Kind::Internal, "the run starts over on the VM").at(span))
    }

    /// From the beginning, as if this interpreter had run nothing, but for
    /// what is out already: that is left out. The script's arguments are for
    /// the caller to give again.
    pub(crate) fn start_over(&mut self) {
        let printed = self.over.printed;
        self.begin_again();
        self.over.out_already = (printed.bytes > 0).then_some(printed);
    }

    /// The run has ended: it printed all that the one before it did, or that is
    /// an error.
    pub(crate) fn printed_it_all(&self) -> Result<(), Diagnostic> {
        match self.over.out_already {
            None => Ok(()),
            Some(_) => Err(another_output()),
        }
    }

    /// `line` is about to be printed: is it one that is out already? An error
    /// where this run printed something else than the one before it.
    #[inline(always)]
    pub(super) fn is_out(&mut self, line: &[u8]) -> Result<bool, Diagnostic> {
        match self.over.looks || self.over.out_already.is_some() {
            false => Ok(false),
            true => self.is_out_already(line),
        }
    }

    #[cold]
    #[inline(never)]
    fn is_out_already(&mut self, line: &[u8]) -> Result<bool, Diagnostic> {
        self.over.printed.add(line);
        let Some(before) = self.over.out_already else {
            return Ok(false);
        };
        let now = self.over.printed;
        if now.bytes >= before.bytes {
            self.over.out_already = None;
            if now != before {
                return Err(another_output());
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::burn::{Kernel, Mode};
    use crate::value::Value;

    #[test]
    fn a_line_is_left_out_once_and_another_in_its_place_is_said() {
        let mut i = Interp::new(Kernel::new(Mode::Run, None).expect("a kernel"));
        let is_out = |i: &mut Interp, line: &str| i.is_out(line.as_bytes()).ok();
        i.looks_at(100);
        assert_eq!(is_out(&mut i, "one\n"), Some(false));
        assert_eq!(is_out(&mut i, "two\n"), Some(false));
        i.start_over();
        assert!(i.printed_it_all().is_err());
        assert_eq!(is_out(&mut i, "one\n"), Some(true));
        assert!(i.printed_it_all().is_err());
        assert_eq!(is_out(&mut i, "two\n"), Some(true));
        assert!(i.printed_it_all().is_ok());
        assert_eq!(is_out(&mut i, "two\n"), Some(false));
        // The same length, and not the same line.
        i.looks_at(100);
        assert_eq!(is_out(&mut i, "one\n"), Some(false));
        i.start_over();
        let other = i.is_out(b"two\n").expect_err("another line");
        assert_eq!(other.code, "E900");
    }

    #[test]
    fn a_run_that_starts_over_lets_go_of_what_it_had() {
        // A function holds the scope it is made in, and `cig run` has the
        // scopes end with the process.
        let src = "roll held = [1]\npull f() { snuff held }\nfor i in 0..1000 {\n  held.push(i)\n}";
        let program = crate::syntax::parse(src).expect("it parses");
        let mut i = Interp::new(Kernel::new(Mode::Run, None).expect("a kernel"));
        i.ends_with_the_process();
        i.looks_at(100);
        let _ = i.run_program(&program);
        assert!(i.starts_over());
        // Something of ours in the list says whether that is still there.
        let ours = crate::value::Text::new("ours");
        match i.globals.get("held") {
            Some(Value::List(list)) => list.borrow_mut().push(Value::Str(ours.clone())),
            _ => panic!("no list under that name"),
        }
        assert_eq!(crate::value::Text::count(&ours), 2);
        i.start_over();
        assert_eq!(crate::value::Text::count(&ours), 1);
        assert!(i.globals.get("held").is_none());
        assert!(i.globals.get("int").is_some(), "what every script has");
    }

    #[test]
    fn what_was_done_last_does_not_hide_what_was_done_before() {
        let mut over = Over {
            looks: true,
            ..Over::default()
        };
        over.note(Done::Read);
        over.note(Done::Again);
        assert_eq!(over.done, Done::Read);
        over.note(Done::Once);
        over.note(Done::Read);
        assert_eq!(over.done, Done::Once);
    }
}
