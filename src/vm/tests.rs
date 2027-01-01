// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! The VM core against hand-built modules, and against the tree-walker.

use super::feedback::{Recordings, Seen, TestPlan};
use super::native::{Calling, Placing};
use super::*;
use crate::burn::{Kernel, Mode};
use crate::diagnostics::Kind;
use crate::interp::Apart;
use crate::syntax::ast::Stmt;
use crate::value::Map;
use cig_bytecode::{
    verify_module, wide_prefix, BurnRegion, HandlerEntry, Instr, Module, RegionLabel, RegionRow,
    UpvalDesc, UpvalKind, RESERVED_U32,
};
use cig_native::tagset::{Lists, TagSet};
use indexmap::IndexMap;

/// Calls that a builtin makes.
mod again;
/// Calls a body makes by itself.
mod called;
/// Lists of numbers, which lie as such, and what is done with them held to lists of values.
mod flat;
/// Everyday forms in the second tier: two lists joined, and a method
/// of a map by the shape its site keeps.
mod forms;
/// Calls a body has in place.
mod in_place;
/// The list forms, by modules written by hand.
mod lists;
/// `for x in v`: a list's next item in the first tier, and what a walk
/// sees of a list, a map or a string that changes under it.
mod loops;
mod methods;
/// Functions whose tries need no record.
mod quiet;
/// Errors where the guess of a body failed.
mod raised;
mod uncounted;
mod walks;

// ----- builders --------------------------------------------------------------------

fn interp() -> Interp {
    interp_in(Mode::Run)
}

fn interp_in(mode: Mode) -> Interp {
    let mut i = Interp::new(Kernel::ephemeral(mode));
    i.out = Box::new(std::io::sink());
    i.err = Box::new(std::io::sink());
    // It tries nothing before half a billion steps, but in `in_turns`.
    i.trying = Some(super::trying::tests::a_runs(|| true));
    i.set_max_steps(0);
    i
}

/// A top-level function with `regs` registers and `code`, and a line row
/// at every pc: line `pc + 1`, column `pc + 2`, so a position names its pc.
fn main_fn(regs: u32, code: Vec<Instr>) -> BcFunction {
    let mut f = BcFunction::empty_main();
    f.reg_count = regs;
    f.span_base = SpanBase {
        byte_offset: 0,
        line: 1,
        col: 1,
    };
    f.lines = cig_bytecode::first_word_pcs(&code)
        .map(|pcs| {
            pcs.iter()
                .map(|pc| LineEntry {
                    pc,
                    span_off: pc * 10,
                    span_len: 3,
                    line_off: pc,
                    col: pc + 2,
                })
                .collect()
        })
        .unwrap_or_default();
    f.instrs = code;
    f
}

/// A child function (a pull named `name`), with no line rows.
fn child_fn(name: &str, arity: u16, regs: u32, code: Vec<Instr>) -> BcFunction {
    let mut f = BcFunction::empty_main();
    f.name = name.to_string();
    f.kind = FuncKind::Pull;
    f.arity = arity;
    f.reg_count = regs;
    f.instrs = code;
    f
}

fn module(main: BcFunction) -> Module {
    Module {
        source_name: "t.cig".to_string(),
        main,
    }
}

fn program(m: &Module) -> Rc<Program> {
    let v = verify_module(m).unwrap_or_else(|e| panic!("does not verify: {e}"));
    load(v).unwrap_or_else(|e| panic!("does not load: {}", e.message))
}

/// A program whose every function has a plain-Rust body for the test
/// driver (every first-word pc is a resume point).
fn program_with_test_bodies(m: &Module) -> Rc<Program> {
    // A body is entered only where the stack is known to have room
    // (`native::has_body_room`): a test's thread says where its stack
    // is, as a run's thread does. Two mebibytes is a test thread's.
    super::stack_starts_here(2 << 20);
    let p = program(m);
    p.attach_test_bodies_for_every_pc();
    p
}

/// `f` on `m` through the driver, in each of the tests' styles of body:
/// one that hands the interpreter the rest of the function at once,
/// which carries every call of a compiled function through to its
/// return under the body; the same with every such call left to the
/// VM's own loop, as where the stack has no room; one that hands it one
/// instruction and comes back, so the body and the bytecode take turns
/// at every instruction; one that hands it one instruction as a guess
/// that failed (`Host::again`); and one that asks for one as machine code
/// does (`Host::quick`).
fn driven<T>(m: &Module, mut f: impl FnMut(&Rc<Program>) -> T) -> Vec<T> {
    styles()
        .map(|style| in_style(style, || f(&program_with_test_bodies(m))))
        .collect()
}

/// What a tests' body does each time it is entered: it hands the
/// interpreter the rest of the function, or one instruction; it hands it
/// one as a guess that failed; or it asks the host's `quick` for one. In front of every fifth that it
/// hands over it may make the lists that it can see lists of values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Turn {
    Whole,
    One,
    Plain,
    Again,
    Quick,
}

/// The tests' styles of body, each by its name: what the body does at a
/// turn, whether calls are left to the VM's own loop, and the recordings.
/// The four of them that leave a record are there again with recordings
/// of two steps started wherever a driver can start one (decision 0003).
type Style = (&'static str, Turn, bool, Option<TestPlan>, Place);
const STYLES: [Style; 10] = [
    (
        "the whole function, calls carried",
        Turn::Whole,
        false,
        None,
        Place::Never,
    ),
    (
        "the whole function, calls left to the VM",
        Turn::Whole,
        true,
        None,
        Place::Never,
    ),
    (
        "one instruction at a time",
        Turn::One,
        false,
        None,
        Place::Never,
    ),
    (
        "one instruction at a time, and lists made lists of values",
        Turn::Plain,
        false,
        None,
        Place::Never,
    ),
    (
        "one instruction as a failed guess",
        Turn::Again,
        false,
        None,
        Place::Never,
    ),
    (
        "one instruction through `quick`",
        Turn::Quick,
        false,
        None,
        Place::Never,
    ),
    (
        "the whole function, calls carried, with recordings",
        Turn::Whole,
        false,
        Some(TestPlan::SHORT),
        Place::Never,
    ),
    (
        "the whole function, calls left to the VM, with recordings",
        Turn::Whole,
        true,
        Some(TestPlan::SHORT),
        Place::Never,
    ),
    (
        "one instruction at a time, with recordings",
        Turn::One,
        false,
        Some(TestPlan::SHORT),
        Place::Never,
    ),
    (
        "one instruction as a failed guess, with recordings",
        Turn::Again,
        false,
        Some(TestPlan::SHORT),
        Place::Never,
    ),
];

/// What a tests' body does at a `callf` it can have in place
/// ([`cig_native::Helpers::ready`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    /// The call is an instruction like any other.
    Never,
    /// It has the call in place, and opens its frame for each of the callee's
    /// instructions, which it runs as its turn says.
    Every,
    /// The same, and it stops inside after so many of them, with the frame
    /// open: the bytecode goes on there.
    Stops(u32),
    /// The same, and it stops in front of the call each time.
    InFront,
    /// It makes the call by itself, and runs the callee's instructions as its
    /// turn says ([`Calling`]).
    Called,
    /// The same, and the callee's body stops after so many of them: the
    /// bytecode has its frame from there on.
    CalledStops(u32),
    /// It has the calls in place that it can, as with [`Place::Every`], and
    /// makes the others by itself, inside those too. What it calls runs to its
    /// return, or stops after so many instructions.
    Inside(Option<u32>),
}

/// The styles that have calls in place.
const PLACED: [Style; 8] = [
    (
        "calls in place, an instruction at a time",
        Turn::One,
        false,
        None,
        Place::Every,
    ),
    (
        "calls in place, as much as `run` runs",
        Turn::Whole,
        false,
        None,
        Place::Every,
    ),
    (
        "calls in place, each instruction a failed guess",
        Turn::Again,
        false,
        None,
        Place::Every,
    ),
    (
        "calls in place, through `quick`",
        Turn::Quick,
        false,
        None,
        Place::Every,
    ),
    (
        "calls in place, left at once",
        Turn::One,
        false,
        None,
        Place::Stops(0),
    ),
    (
        "calls in place, left after three instructions",
        Turn::Quick,
        true,
        None,
        Place::Stops(3),
    ),
    (
        "calls in place, an instruction at a time, with recordings",
        Turn::One,
        false,
        Some(TestPlan::SHORT),
        Place::Every,
    ),
    (
        "calls in place, left after two failed guesses, with recordings",
        Turn::Again,
        false,
        Some(TestPlan::SHORT),
        Place::Stops(2),
    ),
];

/// The styles whose bodies make calls by themselves.
const CALLED: [Style; 9] = [
    (
        "calls of its own, an instruction at a time",
        Turn::One,
        false,
        None,
        Place::Called,
    ),
    (
        "calls of its own, through `quick`",
        Turn::Quick,
        false,
        None,
        Place::Called,
    ),
    (
        "calls of its own, left at once",
        Turn::One,
        false,
        None,
        Place::CalledStops(0),
    ),
    (
        "calls of its own, left after three instructions",
        Turn::Quick,
        true,
        None,
        Place::CalledStops(3),
    ),
    (
        "calls of its own, each instruction a failed guess, with recordings",
        Turn::Again,
        false,
        Some(TestPlan::SHORT),
        Place::Called,
    ),
    (
        "calls of its own, left after two failed guesses, with recordings",
        Turn::Again,
        false,
        Some(TestPlan::SHORT),
        Place::CalledStops(2),
    ),
    (
        "calls of its own inside calls in place, an instruction at a time",
        Turn::One,
        false,
        None,
        Place::Inside(None),
    ),
    (
        "calls of its own inside calls in place, through `quick`",
        Turn::Quick,
        false,
        None,
        Place::Inside(None),
    ),
    (
        "calls of its own inside calls in place, left after three instructions, with recordings",
        Turn::One,
        false,
        Some(TestPlan::SHORT),
        Place::Inside(Some(3)),
    ),
];

/// Every style: what a run must be the same in.
fn styles() -> impl Iterator<Item = Style> + Clone {
    STYLES.into_iter().chain(PLACED).chain(CALLED)
}

/// `f` with the tests' bodies in `style`.
fn in_style<T>(style: Style, f: impl FnOnce() -> T) -> T {
    let (_, turn, leave, plan, place) = style;
    super::native::ONE_AT_A_TIME.with(|c| c.set(matches!(turn, Turn::One | Turn::Plain)));
    let plain = if turn == Turn::Plain { 5 } else { 0 };
    super::native::MAKES_PLAIN.set((plain, plain));
    super::native::THROUGH_AGAIN.with(|c| c.set(turn == Turn::Again));
    super::native::THROUGH_QUICK.with(|c| c.set(turn == Turn::Quick));
    super::native::LEAVE_AT_CALLS.with(|c| c.set(leave));
    feedback::TEST.with(|c| c.set(plan));
    let placing = |stops_after| Placing {
        stops_after,
        in_front: place == Place::InFront,
        on_a_guess: false,
        program: None,
        calling: None,
    };
    let calling = |stops_after| Calling {
        stops_after,
        on_a_guess: false,
        program: None,
    };
    let (placing, calling) = match place {
        Place::Never => (None, None),
        Place::Every => (Some(placing(None)), None),
        Place::Stops(after) => (Some(placing(Some(after))), None),
        Place::InFront => (Some(placing(None)), None),
        Place::Called => (None, Some(calling(None))),
        Place::CalledStops(after) => (None, Some(calling(Some(after)))),
        Place::Inside(after) => (Some(placing(None)), Some(calling(after))),
    };
    super::native::PLACING.set(placing);
    super::native::CALLING.set(calling);
    let out = f();
    super::native::PLACING.set(None);
    super::native::CALLING.set(None);
    super::native::MAKES_PLAIN.set((0, 0));
    super::native::ONE_AT_A_TIME.with(|c| c.set(false));
    super::native::THROUGH_AGAIN.with(|c| c.set(false));
    super::native::THROUGH_QUICK.with(|c| c.set(false));
    super::native::LEAVE_AT_CALLS.with(|c| c.set(false));
    feedback::TEST.with(|c| c.set(None));
    out
}

/// Run `m`'s top level as today and through the driver, and make sure
/// they agree. Returns the bare run's result.
fn exec(m: &Module) -> Result<Value, Diagnostic> {
    let bare = run(&mut interp(), &program(m));
    for d in driven(m, |p| run(&mut interp(), p)) {
        assert_results_agree(&bare, &d);
    }
    // And with every call and return made by the general path.
    let general = no_quick(|| run(&mut interp(), &program(m)));
    assert_results_agree(&bare, &general);
    // And bare with a recording open: one of the whole run, which the
    // run's own starter carries, and short ones wherever the driver
    // can start one.
    for plan in [TestPlan::WHOLE, TestPlan::SHORT] {
        let with = recorded(plan, || run(&mut interp(), &program(m)));
        assert_results_agree(&bare, &with);
    }
    bare
}

/// `f` with this thread's runs recording as `plan` says (decision 0003).
fn recorded<T>(plan: TestPlan, f: impl FnOnce() -> T) -> T {
    feedback::TEST.with(|c| c.set(Some(plan)));
    let out = f();
    feedback::TEST.with(|c| c.set(None));
    out
}

/// `f` with every call and return left to the general path: none is
/// made between two runs of the fast loop.
pub(crate) fn no_quick<T>(f: impl FnOnce() -> T) -> T {
    super::QUICK_OFF.with(|c| c.set(true));
    let out = f();
    super::QUICK_OFF.with(|c| c.set(false));
    out
}

/// How many calls (by `call` and by `callf`) and returns this thread's
/// machines made between two runs of the fast loop so far.
fn quick() -> (u64, u64) {
    (
        super::QUICK_CALLS.with(std::cell::Cell::get) + quick_callfs(),
        super::QUICK_RETURNS.with(std::cell::Cell::get),
    )
}

/// How many function values this thread's machines made between two runs
/// of the fast loop ([`super::quick_closure`]).
fn quick_closures() -> u64 {
    super::QUICK_CLOSURES.with(std::cell::Cell::get)
}

/// How many of those calls were a `callf`'s ([`super::quick_callf`]).
fn quick_callfs() -> u64 {
    super::QUICK_CALLFS.with(std::cell::Cell::get)
}

fn exec_with(m: &Module, args: Vec<Value>) -> Result<Value, Diagnostic> {
    // A driven run gets values of its own: a run that changes a list or
    // a map it was given must not hand another run the result.
    let theirs = driven(m, |p| {
        run_function(&mut interp(), p, 0, args.iter().map(fresh).collect())
    });
    let general = no_quick(|| {
        run_function(
            &mut interp(),
            &program(m),
            0,
            args.iter().map(fresh).collect(),
        )
    });
    let with: Vec<_> = [TestPlan::WHOLE, TestPlan::SHORT]
        .into_iter()
        .map(|plan| {
            recorded(plan, || {
                run_function(
                    &mut interp(),
                    &program(m),
                    0,
                    args.iter().map(fresh).collect(),
                )
            })
        })
        .collect();
    let bare = run_function(&mut interp(), &program(m), 0, args);
    for d in theirs.iter().chain(&with) {
        assert_results_agree(&bare, d);
    }
    assert_results_agree(&bare, &general);
    bare
}

// ----- the driver: a function's body under the VM (cig-compile's decision 0008) -----

/// How many bodies this thread has entered so far.
fn entered() -> u64 {
    super::native::ENTERED.with(std::cell::Cell::get)
}

/// The machine this thread's last run started on as its own.
fn ran_on() -> Option<Ran> {
    super::OWN_MACHINE.with(std::cell::Cell::get)
}

/// A program that was offered no entry of the native cache starts its
/// run on the machine it always did: the plain one with no body, the
/// one with bodies with a body for some function. A run that records
/// is on the same machine (`a_recorded_run_starts_on_its_programs_own_machine`).
/// What a run says of its machine is its own: a run that ends before it
/// has one says none.
#[test]
fn a_run_starts_on_the_machine_its_program_asks_for() {
    let m = for_module(1);
    let args = || vec![Value::Int(0), Value::Int(4)];
    let (out, r) = vm_run_bare(&program(&m), args());
    r.expect("ran");
    assert_eq!(out, "0\n1\n2\n3\n");
    assert_eq!(ran_on(), Some(Ran::Plain), "a program with no body");

    let (out, r) = vm_run_bare(&program_with_test_bodies(&m), args());
    r.expect("ran");
    assert_eq!(out, "0\n1\n2\n3\n");
    assert_eq!(ran_on(), Some(Ran::Bodied), "a program with bodies");

    // The next run of a program with none is on the plain one again:
    // what was said is the last run's.
    vm_run_bare(&program(&m), args()).1.expect("ran");
    assert_eq!(ran_on(), Some(Ran::Plain), "said anew by every run");

    let (out, r) = recorded(TestPlan::WHOLE, || vm_run_bare(&program(&m), args()));
    r.expect("ran");
    assert_eq!(out, "0\n1\n2\n3\n");
    assert_eq!(ran_on(), Some(Ran::Plain), "a run that records");

    // A run that ends before it has a machine says none, and leaves no
    // other run's: the function takes two arguments.
    let (_, r) = vm_run_bare(&program(&m), Vec::new());
    assert!(r.is_err(), "a run with too few arguments");
    assert_eq!(ran_on(), None, "a run that never had a machine");
}

#[test]
fn a_driven_run_enters_a_body_at_every_instruction_it_goes_on_from() {
    // A counted loop of four turns that prints its number: three
    // instructions a turn.
    let m = for_module(1);
    let run_it = |p: &Rc<Program>| vm_run_bare(p, vec![Value::Int(0), Value::Int(4)]);
    // Handed the whole function, the interpreter runs to the return:
    // one entry, and the return is the bytecode's.
    let before = entered();
    let (out, r) = run_it(&program_with_test_bodies(&m));
    r.expect("ran");
    assert_eq!(out, "0\n1\n2\n3\n");
    assert_eq!(entered() - before, 1);
    // Handed one instruction at a time, the body and the bytecode take
    // turns: an entry at every other instruction the run executes.
    super::native::ONE_AT_A_TIME.with(|c| c.set(true));
    let before = entered();
    let (out, r) = run_it(&program_with_test_bodies(&m));
    super::native::ONE_AT_A_TIME.with(|c| c.set(false));
    r.expect("ran");
    assert_eq!(out, "0\n1\n2\n3\n");
    assert!(
        entered() - before >= 8,
        "entered {} bodies",
        entered() - before
    );
}

#[test]
fn a_body_whose_guesses_keep_failing_is_given_up_and_the_bytecode_runs_the_rest() {
    // A counted loop of 500 turns, three instructions a turn, every
    // other one entered as a guess that failed (the VM runs the one a
    // body comes back to): three failures in two steps.
    let m = for_module(1);
    let run_it = |p: &Rc<Program>| vm_run_bare(p, vec![Value::Int(0), Value::Int(500)]);
    let want: String = (0..500).map(|n| format!("{n}\n")).collect();
    super::native::THROUGH_AGAIN.with(|c| c.set(true));
    // A build for tests is entered whatever its guesses do.
    let before = entered();
    let (out, r) = run_it(&program_with_test_bodies(&m));
    r.expect("ran");
    assert_eq!(out, want);
    let patient = entered() - before;
    assert!(patient >= 700, "entered {patient} bodies");
    // A program's bodies are given up: each of the loop's three resume
    // points after a window of failures, and the bytecode runs the
    // rest of the turns on its own.
    super::native::IMPATIENT.with(|c| c.set(true));
    let before = entered();
    let (out, r) = run_it(&program_with_test_bodies(&m));
    super::native::IMPATIENT.with(|c| c.set(false));
    super::native::THROUGH_AGAIN.with(|c| c.set(false));
    r.expect("ran");
    assert_eq!(out, want, "the same run");
    let impatient = entered() - before;
    assert!(
        (64..=64 * 3 + 16).contains(&impatient),
        "entered {impatient} bodies"
    );
}

#[test]
fn a_body_is_given_up_on_its_own_steps_whatever_the_rest_of_the_run_counts() {
    // The same loop, each turn counting 64 steps of the run: three
    // failed guesses a turn, and none of those steps the body's own
    // (the interpreter runs the instruction that counts them). Against
    // the run's steps that is a failure in 21 and looks worth keeping;
    // against its own the body does nothing but fail, and each resume
    // point is given up after one window.
    let mut f = main_fn(
        7,
        vec![
            abc(Op::MOV, 2, 0, 0),
            abc(Op::MOV, 3, 1, 0),
            Instr::abx(Op::LOADK, 4, 0),
            steps(1, 0),
            Instr::asbx(Op::FORPREP, 2, 3),  // pc 4 -> 8
            steps(1, 64),                    // pc 5: one item
            abc(Op::EXHALE, 5, 1, 0),        // pc 6
            Instr::asbx(Op::FORLOOP, 2, -3), // pc 7 -> 5
            steps(0, 0),                     // pc 8
            ret(5),
        ],
    );
    f.arity = 2;
    f.constants = vec![Constant::Int(1)];
    let m = module(f);
    let want: String = (0..500).map(|n| format!("{n}\n")).collect();
    super::native::THROUGH_AGAIN.with(|c| c.set(true));
    super::native::IMPATIENT.with(|c| c.set(true));
    let before = entered();
    let (out, r) = vm_run_bare(
        &program_with_test_bodies(&m),
        vec![Value::Int(0), Value::Int(500)],
    );
    super::native::IMPATIENT.with(|c| c.set(false));
    super::native::THROUGH_AGAIN.with(|c| c.set(false));
    r.expect("ran");
    assert_eq!(out, want);
    let impatient = entered() - before;
    assert!(
        (64..=64 * 3 + 16).contains(&impatient),
        "entered {impatient} bodies"
    );
}

/// `m` with a plain-Rust body for function `func` alone, whose resume
/// points are `pcs` and no other pc: the VM enters it there, as it
/// enters a build's body at its landings.
fn program_resuming_at(m: &Module, func: usize, pcs: &[u32]) -> Rc<Program> {
    super::stack_starts_here(2 << 20);
    let p = program(m);
    p.attach_test_body_resuming_at(func, pcs);
    p
}

/// `f` with the tests' body leaving where `leave` says (a pc, and
/// whether the leave carries the mark of a guess's), taking the steps
/// `own` says as its own (a pc, how many, and whether at its next
/// entry there alone), and given up as a program's bodies are when
/// `impatient`.
fn leaving<T>(
    leave: Option<(u32, bool)>,
    own: Option<(u32, i64, bool)>,
    impatient: bool,
    f: impl FnOnce() -> T,
) -> T {
    super::native::LEAVE_AT.with(|c| c.set(leave));
    super::native::OWN_AT.with(|c| c.set(own));
    super::native::IMPATIENT.with(|c| c.set(impatient));
    let out = f();
    super::native::LEAVE_AT.with(|c| c.set(None));
    super::native::OWN_AT.with(|c| c.set(None));
    super::native::IMPATIENT.with(|c| c.set(false));
    out
}

#[test]
fn a_landing_whose_guard_always_fails_is_closed_after_one_window_of_leaves_or_two() {
    // A counted loop of 500 turns. The loop's first pc is the body's one
    // resume point, and the body leaves there at every entry with the
    // mark of a guess's leave and nothing run: a landing whose guard
    // always fails (decision 0008, section 4). The steps a turn counts
    // are the interpreter's, and none of them the body's own.
    let m = for_module(1);
    let want: String = (0..500).map(|n| format!("{n}\n")).collect();
    // How many times the body was entered, and how many resume points
    // the run says it closed when it has ended.
    let entries = |own: Option<(u32, i64, bool)>| {
        let p = program_resuming_at(&m, 0, &[5]);
        let before = entered();
        let (out, r) = leaving(Some((5, true)), own, true, || {
            vm_run_bare(&p, vec![Value::Int(0), Value::Int(500)])
        });
        r.expect("ran");
        assert_eq!(out, want, "the same run");
        let closed = p.native_worked().map(|worked| worked.closed);
        (entered() - before, closed)
    };
    // The body counts nothing else: the first look, at the 64th leave,
    // closes the point, and the other 436 turns do not enter it.
    assert_eq!(entries(None), (64, Some(1)));
    // The body had counted 1,024 steps of its own before the first
    // look, which keeps the point; the second look, 64 leaves on, has
    // none to set them against.
    assert_eq!(entries(Some((5, 1024, true))), (128, Some(1)));
    // One step fewer and the first look closes it.
    assert_eq!(entries(Some((5, 1023, true))), (64, Some(1)));
    // A guard that fails once a turn where the body counted 16 steps of
    // its own before the leave is kept for the whole run: the steps of
    // the 64th entry are counted before its leave is, as `again` counts
    // its own first, and the look has 1,024. At 15 steps it is closed.
    assert_eq!(entries(Some((5, 16, false))), (500, Some(0)));
    assert_eq!(entries(Some((5, 15, false))), (64, Some(1)));
}

/// With its last way in closed a function is bytecode like any that never had a body: the
/// driver looks for none in its frames, and runs the loop that such functions have. While a
/// way in is open it does look, and another build brings the body back.
#[test]
fn a_function_whose_last_way_in_is_closed_has_no_body() {
    let m = for_module(1);
    let has_a_body = |p: &Program| {
        let proto = p.funcs.get(0).expect("it was loaded");
        proto.native.get().body()
    };
    // Entered at the loop's first pc the body leaves there, or it asks the runtime for the
    // instruction, as one does whose guess failed.
    for again in [false, true] {
        for (pcs, closed) in [(&[5][..], true), (&[5, 8], false)] {
            let p = program_resuming_at(&m, 0, pcs);
            super::native::THROUGH_AGAIN.with(|c| c.set(again));
            let leave = (!again).then_some((5, true));
            let (out, r) = leaving(leave, None, true, || {
                vm_run_bare(&p, vec![Value::Int(0), Value::Int(100)])
            });
            super::native::THROUGH_AGAIN.with(|c| c.set(false));
            r.expect("ran");
            assert_eq!(out.lines().count(), 100);
            let worked = p.native_worked().expect("it has code");
            assert_eq!(worked.closed, 1);
            assert_eq!(has_a_body(&p), !closed, "{again} {pcs:?}");
            p.stamp();
            assert!(has_a_body(&p), "{again} {pcs:?}");
        }
    }
}

/// `pull f(n) { snuff n + n }` called `calls` times from a loop of the
/// top level, which returns the sum. `f` is function 1: pc 0 is where a
/// call enters it, pc 1 its `add`, pc 2 its return.
fn calls_module(calls: i16) -> Module {
    let mut f = main_fn(
        8,
        vec![
            Instr::abx(Op::CLOSURE, 0, 0),
            Instr::asbx(Op::LOADINT, 1, 0),
            Instr::asbx(Op::LOADINT, 2, 0),
            Instr::asbx(Op::LOADINT, 3, calls),
            Instr::asbx(Op::LOADINT, 4, 1),
            steps(1, 0),
            Instr::asbx(Op::FORPREP, 2, 6),  // pc 6 -> 13
            steps(1, 1),                     // pc 7: one call
            abc(Op::MOV, 6, 0, 0),           // pc 8
            abc(Op::MOV, 7, 5, 0),           // pc 9
            abc(Op::CALL, 6, 1, 0),          // pc 10
            abc(Op::ADD, 1, 1, 6),           // pc 11
            Instr::asbx(Op::FORLOOP, 2, -6), // pc 12 -> 7
            steps(0, 0),                     // pc 13
            ret(1),
        ],
    );
    f.children = vec![child_fn(
        "f",
        1,
        3,
        vec![abc(Op::MOV, 1, 0, 0), abc(Op::ADD, 2, 0, 1), ret(2)],
    )];
    module(f)
}

/// What one held body leaves for the kept profile: its function, the
/// pcs of the points the give-up rule closed, and its leaves a pc.
type Kept = (usize, Vec<u32>, Vec<(u32, u64)>);

/// What the held bodies of `p` leave for the kept profile, with the
/// run ended.
fn marks(p: &Rc<Program>) -> Vec<Kept> {
    let marks = p.native_marks().into_iter();
    marks.map(|m| (m.func, m.closed, m.left)).collect()
}

#[test]
fn a_healthy_loop_and_a_failing_landing_of_one_body_are_judged_each_on_its_own() {
    // Decision 0008, section 4: the give-up rule keeps a pair of counts
    // for each resume point. `f` is called 300 times. Its body has two
    // resume points: pc 0, an entry landing whose guard fails at every
    // call (a marked leave, nothing run), and pc 1, which stands for
    // its loop: there the body counts steps of its own and hands the
    // interpreter the rest of the call.
    const CALLS: i16 = 300;
    let m = calls_module(CALLS);
    let sum = i64::from(CALLS) * i64::from(CALLS - 1);
    // How many times the body was entered, and what the run keeps of it.
    let entries = |pcs: &[u32], leave, own, again: bool| {
        let p = program_resuming_at(&m, 1, pcs);
        super::native::THROUGH_AGAIN.with(|c| c.set(again));
        let before = entered();
        let (_, r) = leaving(leave, own, true, || vm_run_bare(&p, Vec::new()));
        super::native::THROUGH_AGAIN.with(|c| c.set(false));
        assert_eq!(r.expect("ran").repr(), sum.to_string(), "the same run");
        (entered() - before, marks(&p))
    };
    let landing = Some((0, true));
    // The landing closed at its 64th leave, and nothing else.
    let landing_closed = vec![(1, vec![0], vec![(0, 64)])];

    // The landing is closed at its 64th leave, whatever the loop counts:
    // the loop's steps are the loop's point's, and the landing has none
    // to set its leaves against. The loop's point is entered at every
    // one of the 300 calls, before the landing closes and after: 64
    // entries and 300.
    for steps in [1, 16, 17, 1000] {
        let got = entries(&[0, 1], landing, Some((1, steps, false)), false);
        assert_eq!(got, (364, landing_closed.clone()), "{steps} steps a call");
    }

    // The loop is judged on its own steps and its own misses. It counts
    // 20 steps a call and misses one operand guess a call (`again`): one
    // miss in 20 steps, which is kept for the whole run where it is the
    // body's only resume point.
    let alone = entries(&[1], None, Some((1, 20, false)), true);
    assert_eq!(alone, (300, vec![(1, vec![], vec![])]));
    // And kept the same with the failing landing in the same body: the
    // landing's 64 leaves are no miss of the loop's, so the loop's 64th
    // miss is at the 64th call with 1,280 steps, where one pair for the
    // body had it at the 32nd with 640 and closed the loop's point.
    let beside = entries(&[0, 1], landing, Some((1, 20, false)), true);
    assert_eq!(beside, (364, landing_closed.clone()));
    // A loop that misses once in 15 steps of its own is closed by its
    // own counts, at its 64th miss: 64 entries at each point.
    let both = entries(&[0, 1], landing, Some((1, 15, false)), true);
    assert_eq!(both, (128, vec![(1, vec![0, 1], vec![(0, 64)])]));
}

#[test]
fn a_failing_point_is_closed_alone_when_it_is_the_second_of_its_bodys_table() {
    // The other order: the point that pays is resume index 0 and the
    // one that fails is index 1. `f` again, called 300 times, the body
    // handing the interpreter one instruction at a time. At pc 0 the
    // body counts 17 steps of its own and runs the instruction; pc 1 is
    // the bytecode's; at pc 2, its return, the body leaves on a guess
    // with nothing run, at every call.
    const CALLS: i16 = 300;
    let m = calls_module(CALLS);
    let sum = i64::from(CALLS) * i64::from(CALLS - 1);
    let p = program_resuming_at(&m, 1, &[0, 2]);
    super::native::ONE_AT_A_TIME.with(|c| c.set(true));
    let before = entered();
    let (_, r) = leaving(Some((2, true)), Some((0, 17, false)), true, || {
        vm_run_bare(&p, Vec::new())
    });
    super::native::ONE_AT_A_TIME.with(|c| c.set(false));
    assert_eq!(r.expect("ran").repr(), sum.to_string(), "the same run");
    // 300 entries at pc 0, and 64 at pc 2 before its look closes it.
    assert_eq!(entered() - before, 364);
    assert_eq!(marks(&p), [(1, vec![2], vec![(2, 64)])]);
    let f = p.funcs.get(1).expect("f");
    let body = p
        .native()
        .and_then(|native| native.body_of(1, f.lines(), |_| None));
    let body = body.expect("the body of f");
    assert_eq!((body.at(0), body.at(2)), (Some(0), None));
    // What the point that pays counted is still its own: the steps of
    // all 300 calls, which no look of the other point's cleared.
    let worked = p.native_worked().expect("native code");
    assert_eq!((worked.steps, worked.closed), (300 * 17, 1));
}

#[test]
fn the_steps_of_an_entry_are_counted_at_the_point_entered_not_the_one_the_body_stops_at() {
    // The loop of 500 turns in a body with two resume points: pc 5, the
    // loop's first, and pc 6. Entered at pc 5 the body has the
    // interpreter run that instruction, counts 16 steps of its own, and
    // leaves on a guess at pc 6, which the bytecode then runs: the body
    // is never entered at pc 6. One leave in 16 steps of the point
    // entered at is kept for the whole run. Counted at the point the
    // body stopped at, those steps would leave pc 5 with none, and its
    // first look would close it.
    let m = for_module(1);
    let want: String = (0..500).map(|n| format!("{n}\n")).collect();
    let entries = |steps: i64| {
        let p = program_resuming_at(&m, 0, &[5, 6]);
        super::native::RUN_AND_LEAVE.with(|c| c.set(Some((5, 6, steps))));
        let before = entered();
        let (out, r) = leaving(None, None, true, || {
            vm_run_bare(&p, vec![Value::Int(0), Value::Int(500)])
        });
        super::native::RUN_AND_LEAVE.with(|c| c.set(None));
        r.expect("ran");
        assert_eq!(out, want, "the same run");
        let steps = p.native_worked().map(|worked| worked.steps);
        (entered() - before, marks(&p), steps)
    };
    // Kept: 500 entries, every one a leave at pc 6, that counted 16 each.
    let kept = vec![(0, vec![], vec![(6, 500)])];
    assert_eq!(entries(16), (500, kept, Some(500 * 16)));
    // At 15 steps an entry the point entered at, pc 5, is the one
    // closed, at its 64th leave, and pc 6 stands. The bytecode then
    // runs pc 5, and the body is entered at pc 6 in each of the 436
    // turns left, where it hands the interpreter the rest of the turn
    // and counts nothing more.
    let closed = vec![(0, vec![5], vec![(6, 64)])];
    assert_eq!(entries(15), (500, closed, Some(64 * 15)));
}

#[test]
fn a_bodys_run_ends_where_it_was_told_to_right_behind_a_two_word_instruction() {
    // R(256) = 40; R(257) = 2; R(300) = their sum; return it: every one of
    // them two words long, so the fast loop runs them beside its window. The
    // body is entered at pc 2 and has the interpreter run up to pc 4, where
    // it leaves on a guess. Run on from there, the sum would be made under
    // the body, and it would leave nowhere.
    let m = module(main_fn(
        301,
        vec![
            wide_prefix(1, 0),
            Instr::asbx(Op::LOADINT, 0, 40),
            wide_prefix(1, 0),
            Instr::asbx(Op::LOADINT, 1, 2),
            wide_prefix(1, (1 << 8) | 1),
            abc(Op::ADD, 44, 0, 1),
            wide_prefix(1, 0),
            ret(44),
        ],
    ));
    let p = program_resuming_at(&m, 0, &[2]);
    super::native::RUN_AND_LEAVE.with(|c| c.set(Some((2, 4, 16))));
    let before = super::BESIDE_THE_WINDOW.with(std::cell::Cell::get);
    let (_, r) = leaving(None, None, true, || vm_run_bare(&p, vec![]));
    super::native::RUN_AND_LEAVE.with(|c| c.set(None));
    assert_eq!(r.expect("ran").repr(), "42");
    assert_eq!(marks(&p), vec![(0, vec![], vec![(4, 1)])]);
    let ran = super::BESIDE_THE_WINDOW.with(std::cell::Cell::get) - before;
    assert_eq!(ran, 3, "each of the three once");
}

#[test]
fn a_stop_without_the_mark_is_no_miss_and_a_build_for_tests_is_entered_whatever_its_leaves_do() {
    // The loop of 500 turns again, its first pc the one resume point,
    // the body leaving there at every entry with nothing run.
    let m = for_module(1);
    let want: String = (0..500).map(|n| format!("{n}\n")).collect();
    let entries = |mark: bool, impatient: bool| {
        let p = program_resuming_at(&m, 0, &[5]);
        let before = entered();
        let (out, r) = leaving(Some((5, mark)), None, impatient, || {
            vm_run_bare(&p, vec![Value::Int(0), Value::Int(500)])
        });
        r.expect("ran");
        assert_eq!(out, want, "the same run");
        entered() - before
    };
    // Without the mark it is a stop as at a call or a return: nothing
    // is counted, and a program's body is entered at every turn.
    assert_eq!(entries(false, true), 500);
    // With the mark, in a build that has a body for every function
    // (`Rule::Every`): entered whatever its leaves do.
    assert_eq!(entries(true, false), 500);
    // With the mark, in a program's body: closed.
    assert_eq!(entries(true, true), 64);
}

#[test]
fn a_leave_closes_the_resume_point_the_body_was_entered_at_and_no_other() {
    // The loop of 500 turns in a body with two resume points. At pc 3,
    // before the loop, the body runs one instruction and comes back:
    // resume index 0, entered once. Pc 5, the loop's first, is resume
    // index 1, and the body leaves there on a guess at every entry.
    let m = for_module(1);
    let want: String = (0..500).map(|n| format!("{n}\n")).collect();
    let p = program_resuming_at(&m, 0, &[3, 5]);
    super::native::ONE_AT_A_TIME.with(|c| c.set(true));
    let before = entered();
    let (out, r) = leaving(Some((5, true)), None, true, || {
        vm_run_bare(&p, vec![Value::Int(0), Value::Int(500)])
    });
    super::native::ONE_AT_A_TIME.with(|c| c.set(false));
    r.expect("ran");
    assert_eq!(out, want, "the same run");
    // One entry at pc 3, and 64 at pc 5 before the look closes it.
    assert_eq!(entered() - before, 65);
    // The point the leaves were counted at is the one closed: the
    // landing, by its index, and not the first of the body's table.
    let top = p.funcs.get(0).expect("the top level");
    let body = p
        .native()
        .and_then(|native| native.body_of(0, top.lines(), |_| None));
    let body = body.expect("the top level's body");
    assert_eq!(body.at(3), Some(0), "the point before the loop stands");
    assert_eq!(body.at(5), None, "the landing is closed");
}

#[test]
fn the_miss_that_gives_a_resume_point_up_is_reported_as_any_other() {
    // `a + b` at pc 0, the one resume point of a program's body, run
    // through `Host::again` with a recording open. The body counts no
    // step of its own, so its 64th miss gives the point up: `again`
    // runs nothing there, and the bytecode adds.
    let mut f = main_fn(3, vec![abc(Op::ADD, 2, 0, 1), ret(2)]);
    f.arity = 2;
    let m = module(f);
    let p = program_resuming_at(&m, 0, &[0]);
    let top = p.funcs.get(0).expect("the top level");
    let mut i = interp();
    feedback::record_from_start(&mut i, feedback::WHOLE);
    assert!(feedback::open(&mut i, top, 0).is_some());
    // The sum, and how many times the body was entered for it. The
    // body's counts are the program's, and go on from one call to the
    // next.
    let mut add = |a: Value| {
        super::native::THROUGH_AGAIN.with(|c| c.set(true));
        let before = entered();
        let r = leaving(None, None, true, || {
            let args = vec![a, Value::Int(2)];
            super::run_frame(&mut i, &p, 0, None, args, true)
        });
        super::native::THROUGH_AGAIN.with(|c| c.set(false));
        (r.expect("ran").repr(), entered() - before)
    };
    let seen = || top.recorded().map(|record| record.at(0));
    for _ in 0..63 {
        assert_eq!(add(Value::Int(1)), ("3".to_string(), 1));
    }
    let ints = Seen::Operands {
        left: TagSet::INT,
        right: TagSet::INT,
        lists: Lists::NONE,
    };
    assert_eq!(seen(), Some(ints), "63 misses, every one on ints");
    // The 64th meets a float. Its count closes the point, and the
    // site's set has the float all the same: the driver that runs the
    // instruction in `again`'s place observes nothing.
    assert_eq!(add(Value::float(0.5)), ("2.5".to_string(), 1));
    let widened = Seen::Operands {
        left: TagSet::INT.join(TagSet::FLOAT),
        right: TagSet::INT,
        lists: Lists::NONE,
    };
    assert_eq!(seen(), Some(widened), "the closing miss is reported");
    // It was the closing one: the body is not entered again.
    assert_eq!(add(Value::Int(1)), ("3".to_string(), 0));
}

#[test]
fn again_reports_its_miss_to_the_observer_where_a_recording_is_open() {
    // `a + b` at pc 0, which is the body's one resume point; the body
    // runs it through `Host::again`, as a guess that failed.
    let mut f = main_fn(3, vec![abc(Op::ADD, 2, 0, 1), ret(2)]);
    f.arity = 2;
    let m = module(f);
    // The driver's own loop, as a call from a builtin starts it: a run
    // that is recording from its first instruction is carried by the
    // recording's loop, which enters no body.
    let add = |i: &mut Interp, p: &Rc<Program>, a: Value, b: Value| {
        super::native::THROUGH_AGAIN.with(|c| c.set(true));
        let before = entered();
        let r = super::run_frame(i, p, 0, None, vec![a, b], true);
        super::native::THROUGH_AGAIN.with(|c| c.set(false));
        assert_eq!(entered() - before, 1, "the body was entered");
        r.expect("ran").repr()
    };
    fn top(p: &Rc<Program>) -> &Proto {
        p.funcs.get(0).expect("the top level")
    }
    let seen = |p: &Rc<Program>| top(p).recorded().map(|record| record.at(0));

    // A run that records nothing: no record is made.
    let p = program_resuming_at(&m, 0, &[0]);
    let mut i = interp();
    assert_eq!(add(&mut i, &p, Value::Int(1), Value::Int(2)), "3");
    assert_eq!(seen(&p), None);

    // A run with a recording asked for and none open: nothing either.
    feedback::record_from_start(&mut i, feedback::WHOLE);
    assert_eq!(add(&mut i, &p, Value::Int(1), Value::Int(2)), "3");
    assert_eq!(seen(&p), None);

    // The recording is open: the site's sets are the operands the miss
    // met, and a second miss on other operands widens them.
    assert!(feedback::open(&mut i, top(&p), 0).is_some());
    assert_eq!(seen(&p), Some(Seen::Nothing), "started, nothing seen");
    assert_eq!(add(&mut i, &p, Value::Int(1), Value::Int(2)), "3");
    let ints = Seen::Operands {
        left: TagSet::INT,
        right: TagSet::INT,
        lists: Lists::NONE,
    };
    assert_eq!(seen(&p), Some(ints));
    assert_eq!(add(&mut i, &p, Value::float(0.5), Value::Int(2)), "2.5");
    let widened = Seen::Operands {
        left: TagSet::INT.join(TagSet::FLOAT),
        right: TagSet::INT,
        lists: Lists::NONE,
    };
    assert_eq!(seen(&p), Some(widened));

    // A recording of one step is open until the run has counted one. A
    // step the body's machine code counted before the miss is one the
    // run has not taken yet, and it ends the recording all the same:
    // the miss is not written.
    let ended = |own: Option<(u32, i64, bool)>| {
        let p = program_resuming_at(&m, 0, &[0]);
        let mut i = interp();
        feedback::record_from_start(&mut i, 1);
        assert!(feedback::open(&mut i, top(&p), 0).is_some());
        let sum = leaving(None, own, false, || {
            add(&mut i, &p, Value::Int(1), Value::Int(2))
        });
        assert_eq!(sum, "3");
        seen(&p)
    };
    assert_eq!(ended(None), Some(ints), "open: no step counted yet");
    assert_eq!(ended(Some((0, 1, false))), Some(Seen::Nothing));
}

#[test]
fn a_body_is_not_entered_where_the_stack_has_no_room_and_the_bytecode_runs() {
    let m = for_module(1);
    let run_it = |p: &Rc<Program>| vm_run_bare(p, vec![Value::Int(0), Value::Int(3)]);
    let driven = program_with_test_bodies(&m);
    // A stack said to have no room at all.
    super::stack_starts_here(0);
    let before = entered();
    let (out, r) = run_it(&driven);
    r.expect("ran");
    assert_eq!(out, "0\n1\n2\n");
    assert_eq!(entered(), before, "a body was entered with no room");
    // With room, the same program goes through its bodies.
    super::stack_starts_here(2 << 20);
    let (out, r) = run_it(&program_with_test_bodies(&m));
    r.expect("ran");
    assert_eq!(out, "0\n1\n2\n");
    assert!(entered() > before);
}

// ----- a call carried through under a body (cig-compile's decision 0008, section 7) -----

/// How many calls this thread's bodies carried through so far.
fn carried() -> u64 {
    super::native::CARRIED.with(std::cell::Cell::get)
}

#[test]
fn a_call_is_carried_through_under_the_body_that_makes_it() {
    // Three calls of `f` in a row, each with its own argument; the last
    // result is the run's.
    let mut f = main_fn(
        3,
        vec![
            Instr::abx(Op::CLOSURE, 0, 0),
            abc(Op::MOV, 1, 0, 0),
            Instr::asbx(Op::LOADINT, 2, 5),
            abc(Op::CALL, 1, 1, 0),
            abc(Op::MOV, 1, 0, 0),
            Instr::asbx(Op::LOADINT, 2, 6),
            abc(Op::CALL, 1, 1, 0),
            abc(Op::MOV, 1, 0, 0),
            Instr::asbx(Op::LOADINT, 2, 7),
            abc(Op::CALL, 1, 1, 0),
            ret(1),
        ],
    );
    f.children = vec![child_fn("f", 1, 1, vec![ret(0)])];
    let m = module(f);
    // Handed the whole function, the body's `run` makes each call and
    // the callee runs under it: the top level's body is entered once
    // and each callee's once.
    let (e, c) = (entered(), carried());
    let p = program_with_test_bodies(&m);
    let r = run(&mut interp(), &p).expect("ran");
    assert_eq!(r.repr(), "7");
    assert_eq!((entered() - e, carried() - c), (4, 3));
    assert_eq!(p.native_worked().map(|did| did.carried), Some(3));
    // Where the stack has no room to carry a call, `run` stops at it:
    // the VM's own loop makes the call, and the body is entered again
    // after each one.
    super::native::LEAVE_AT_CALLS.with(|c| c.set(true));
    let (e, c) = (entered(), carried());
    let r = run(&mut interp(), &program_with_test_bodies(&m));
    super::native::LEAVE_AT_CALLS.with(|c| c.set(false));
    assert_eq!(r.expect("ran").repr(), "7");
    assert_eq!((entered() - e, carried() - c), (7, 0));
}

// ----- what machine code has the runtime do for it: elem, upval, fields -----

/// `m`'s top level with the tests' body asking its host to run the
/// instruction at `pc` the quick way and going on at `next` when it
/// did: the run's result, and what the host answered.
fn quickly(m: &Module, pc: u32, next: u32) -> (Result<Value, Diagnostic>, Option<u32>) {
    super::native::QUICK.with(|q| q.set(None));
    let r = asked(m, pc, super::native::Ask::Quick, next);
    (r, super::native::QUICK.with(std::cell::Cell::take))
}

#[test]
fn the_hosts_quick_runs_an_element_read_whatever_the_element_is() {
    // `xs = [7, "a", [1]]; i = ..; return xs[i]`: the host runs the
    // `getindex` in place of the interpreter's loop, whatever the
    // element holds.
    let listed = |i: i16, object_is_list: bool| {
        let mut f = main_fn(
            4,
            vec![
                abc(Op::NEWLIST, 0, 3, 0),
                Instr::asbx(Op::LOADINT, 1, 7),
                abc(Op::APPENDLIST, 0, 1, 0),
                Instr::abx(Op::LOADK, 1, 0),
                abc(Op::APPENDLIST, 0, 1, 0),
                abc(Op::NEWLIST, 1, 1, 0),
                Instr::asbx(Op::LOADINT, 2, 1),
                abc(Op::APPENDLIST, 1, 2, 0),
                abc(Op::APPENDLIST, 0, 1, 0),
                Instr::asbx(Op::LOADINT, 1, i),
                abc(Op::GETINDEX, 2, if object_is_list { 0 } else { 1 }, 1),
                abc(Op::NOP, 0, 0, 0),
                ret(2),
            ],
        );
        f.constants = vec![Constant::Str("a".to_string())];
        module(f)
    };
    for (i, want) in [(0, "7"), (1, "\"a\""), (2, "[1]")] {
        let m = listed(i, true);
        assert_eq!(exec(&m).expect("ran").repr(), want);
        let (got, answer) = quickly(&m, 10, 12);
        assert_eq!((got.expect("ran").repr().as_str(), answer), (want, Some(1)));
    }
    // An index from the end is counted in the fast path's second tier,
    // which the host runs too.
    let m = listed(-1, true);
    assert_eq!(exec(&m).expect("ran").repr(), "[1]");
    let (got, answer) = quickly(&m, 10, 12);
    assert_eq!(
        (got.expect("ran").repr().as_str(), answer),
        ("[1]", Some(1))
    );
    // No such element, and no list: not the host's either. The
    // interpreter runs the instruction and raises what it raises.
    for m in [listed(3, true), listed(0, false)] {
        let want = err(&m);
        let (got, answer) = quickly(&m, 10, 12);
        let e = got.err().expect("raised");
        assert_eq!((e.code, e.line, answer), (want.code, want.line, Some(0)));
    }
}

#[test]
fn the_fast_paths_second_tier_runs_the_everyday_forms_or_leaves_them_whole() {
    // `R2 = R0 op R1` for each form the second tier has besides calls: what
    // the interpreter's own code gives, and 1 from the host where the tier
    // ran it. A case it declines answers 0, has changed nothing, and ends as
    // the general path ends it.
    let with = |values: &[Constant], op: Instr| {
        let mut code: Vec<Instr> = (0..values.len())
            .map(|i| Instr::abx(Op::LOADK, i as u8, i as u16))
            .collect();
        let at = code.len() as u32;
        code.extend([op, abc(Op::NOP, 0, 0, 0), ret(2)]);
        let mut f = main_fn(3, code);
        f.constants = values.to_vec();
        (module(f), at)
    };
    let s = |t: &str| Constant::Str(t.to_string());
    let (int, float) = (Constant::Int, Constant::Float);
    let neg = abc(Op::NEG, 2, 0, 0);
    let index = abc(Op::GETINDEX, 2, 0, 1);
    let addk = abc(Op::ADDK, 2, 0, 1);
    let mut ran = 0;
    for (values, op, want) in [
        (vec![int(7)], neg, Some("-7")),
        (vec![int(-7)], neg, Some("7")),
        (vec![float(2.5)], neg, Some("-2.5")),
        (vec![float(0.0)], neg, Some("-0.0")),
        (vec![int(i64::MAX)], neg, Some("-9223372036854775807")),
        (vec![int(i64::MIN)], neg, None),
        (vec![s("a")], neg, None),
        (vec![s("h\u{e9}llo"), int(0)], index, Some("\"h\"")),
        (vec![s("h\u{e9}llo"), int(1)], index, Some("\"\u{e9}\"")),
        (vec![s("h\u{e9}llo"), int(4)], index, Some("\"o\"")),
        (vec![s("h\u{e9}llo"), int(-1)], index, Some("\"o\"")),
        (vec![s("h\u{e9}llo"), int(-4)], index, Some("\"\u{e9}\"")),
        (vec![s("h\u{e9}llo"), int(-5)], index, Some("\"h\"")),
        (vec![s("h\u{e9}llo"), int(5)], index, None),
        (vec![s("h\u{e9}llo"), int(-6)], index, None),
        (vec![s("h\u{e9}llo"), int(i64::MIN)], index, None),
        (vec![s("h\u{e9}llo"), int(i64::MAX)], index, None),
        (vec![s(""), int(0)], index, None),
        (vec![s("ab"), s("cd")], addk, Some("\"abcd\"")),
        (vec![s(""), s("")], addk, Some("\"\"")),
        (vec![s("ab"), int(1)], addk, None),
        (vec![int(1), s("ab")], addk, None),
    ] {
        let (m, at) = with(&values, op);
        let (got, answer) = quickly(&m, at, at + 1);
        let plain = no_quick(|| exec(&m));
        match want {
            Some(want) => {
                assert_eq!(got.expect("ran").repr(), want, "{values:?}");
                assert_eq!(plain.expect("ran").repr(), want, "{values:?}");
                assert_eq!(answer, Some(1), "{values:?}: the tier's to run");
                ran += 1;
            }
            None => {
                let (e, plain) = (got.err().expect("raised"), plain.err().expect("raised"));
                assert_eq!((e.code, &e.message), (plain.code, &plain.message));
                assert_eq!(answer, Some(0), "{values:?}: the general path's");
            }
        }
    }
    assert_eq!(ran, 13);
}

#[test]
fn a_store_from_the_end_of_a_list_is_the_general_paths_store() {
    // `xs = [1, 2, 3]; xs[i] = 9; return xs`.
    let at = |i: i16| {
        let mut code = vec![abc(Op::NEWLIST, 0, 3, 0)];
        for n in 1..=3 {
            code.extend([Instr::asbx(Op::LOADINT, 1, n), abc(Op::APPENDLIST, 0, 1, 0)]);
        }
        code.extend([
            Instr::asbx(Op::LOADINT, 1, i),
            Instr::asbx(Op::LOADINT, 2, 9),
            abc(Op::SETINDEX, 0, 1, 2),
            abc(Op::NOP, 0, 0, 0),
            abc(Op::NOP, 0, 0, 0),
            ret(0),
        ]);
        module(main_fn(3, code))
    };
    for (i, want) in [(0, "[9, 2, 3]"), (-1, "[1, 2, 9]"), (-3, "[9, 2, 3]")] {
        let (got, answer) = quickly(&at(i), 9, 12);
        assert_eq!((got.expect("ran").repr().as_str(), answer), (want, Some(1)));
        assert_eq!(no_quick(|| exec(&at(i))).expect("ran").repr(), want);
    }
    for i in [3, -4] {
        let (got, answer) = quickly(&at(i), 9, 12);
        assert_eq!((got.err().expect("raised").code, answer), ("E504", Some(0)));
    }
}

/// [`asked`], with `value` where the body has an address to hand on.
fn handed(
    m: &Module,
    pc: u32,
    ask: super::native::Ask,
    next: u32,
    value: &Value,
) -> Result<Value, Diagnostic> {
    super::native::HANDED.with(|h| *h.borrow_mut() = Some(value.clone()));
    let r = asked(m, pc, ask, next);
    super::native::HANDED.with(|h| *h.borrow_mut() = None);
    r
}

#[test]
fn the_hosts_take_puts_a_value_in_a_register_and_frees_what_was_there() {
    use super::native::Ask;
    // `x = "a"; x = null; return x`, with the host handed a value for `x`
    // where the `loadnull` stands: what machine code needs of a value that
    // owns memory and lies in a list or a map.
    let mut f = main_fn(
        1,
        vec![
            Instr::abx(Op::LOADK, 0, 0),
            abc(Op::LOADNULL, 0, 0, 0),
            ret(0),
        ],
    );
    f.constants = vec![Constant::Str("a".to_string())];
    let m = module(f);
    let row = Value::list(vec![Value::Int(7)]);
    let Value::List(held) = &row else {
        panic!("a list");
    };
    for (value, want) in [
        (Value::Int(7), "7"),
        (Value::Str("b".into()), "\"b\""),
        (row.clone(), "[7]"),
    ] {
        let got = handed(&m, 1, Ask::Take(0), 2, &value).expect("ran");
        assert_eq!(got.repr(), want);
    }
    assert_eq!(List::strong_count(held), 1, "shared, and let go of again");
    // A register that carries a cell is written through it: not the
    // host's, and the bytecode's own instruction runs.
    let mut getter = child_fn("get", 0, 1, vec![abc(Op::GETUP, 0, 0, 0), ret(0)]);
    getter.upvalues = vec![captures(UpvalKind::ParentLocal, 0)];
    let mut f = main_fn(
        2,
        vec![
            Instr::asbx(Op::LOADINT, 0, 3),
            abc(Op::CELLNEW, 0, 0, 0),
            Instr::abx(Op::CLOSURE, 1, 0),
            abc(Op::LOADNULL, 0, 0, 0),
            abc(Op::CALL, 1, 0, 0),
            ret(1),
        ],
    );
    f.children = vec![getter];
    let got = handed(&module(f), 3, Ask::Take(0), 4, &row).expect("ran");
    assert_eq!(got.repr(), "null");
}

#[test]
fn the_hosts_quick_reads_an_upvalue_and_calls_a_builtin() {
    // `keep(x)` makes a getter of `x` and calls it: the getter's body
    // has the host run its `getup`.
    let mut getter = child_fn("get", 0, 1, vec![abc(Op::GETUP, 0, 0, 0), ret(0)]);
    getter.upvalues = vec![captures(UpvalKind::ParentLocal, 0)];
    let mut keep = child_fn(
        "keep",
        1,
        3,
        vec![
            abc(Op::CELLNEW, 0, 0, 0),
            Instr::abx(Op::CLOSURE, 1, 0),
            abc(Op::CALL, 1, 0, 0),
            ret(1),
        ],
    );
    keep.children = vec![getter];
    let mut f = main_fn(
        3,
        vec![
            Instr::abx(Op::CLOSURE, 0, 0),
            Instr::asbx(Op::LOADINT, 1, 41),
            abc(Op::CALL, 0, 1, 0),
            ret(0),
        ],
    );
    f.children = vec![keep];
    let m = module(f);
    assert_eq!(exec(&m).expect("ran").repr(), "41");
    // In the getter alone (function 2): at its pc 0, going on at 1.
    super::native::ASK_IN.with(|c| c.set(Some(2)));
    let (got, answer) = quickly(&m, 0, 1);
    super::native::ASK_IN.with(|c| c.set(None));
    assert_eq!((got.expect("ran").repr().as_str(), answer), ("41", Some(1)));
    // `len(xs)`, a builtin that calls no script function.
    let len = catalogue_index("len") as u8;
    let called = |with_a_list: bool| {
        let mut code = vec![abc(Op::NEWLIST, 1, 0, 0)];
        if !with_a_list {
            code[0] = Instr::asbx(Op::LOADINT, 1, 3);
        }
        code.extend([abc(Op::CALLB, 0, len, 1), ret(0)]);
        module(main_fn(2, code))
    };
    let m = called(true);
    assert_eq!(exec(&m).expect("ran").repr(), "0");
    let (got, answer) = quickly(&m, 1, 2);
    assert_eq!((got.expect("ran").repr().as_str(), answer), ("0", Some(1)));
    // The builtin's own error is raised at the call, as the fast loop
    // raises it: the host says so, and the body returns it.
    let m = called(false);
    let want = err(&m);
    let (got, answer) = quickly(&m, 1, 2);
    let e = got.err().expect("raised");
    assert_eq!(
        (e.code, &e.message, e.line, answer),
        (want.code, &want.message, want.line, Some(2))
    );
}

/// A builtin that looks at nothing but its arguments is called where no frame stands for it. Its
/// error comes to the VM without a place, and gets the one of the instruction that the body
/// returns with: in the function that called it, also where that isn't the one the VM entered.
#[test]
fn a_builtins_error_gets_its_place_when_the_body_has_returned() {
    use super::native::{Ask, ASK_IN, ASK_STEPS};
    // `pull f(x) { snuff len(x) }`, called by the top level with an int.
    let len = catalogue_index("len");
    let mut f = child_fn(
        "f",
        1,
        3,
        vec![
            abc(Op::MOV, 2, 0, 0),
            abc(Op::CALLB, 1, len as u8, 1),
            ret(1),
        ],
    );
    f.span_base = SpanBase {
        byte_offset: 100,
        line: 20,
        col: 1,
    };
    f.lines = vec![LineEntry {
        pc: 1,
        span_off: 4,
        span_len: 5,
        line_off: 1,
        col: 9,
    }];
    let mut main = main_fn(
        3,
        vec![
            Instr::abx(Op::CLOSURE, 0, 0),
            Instr::asbx(Op::LOADINT, 1, 3),
            abc(Op::CALL, 0, 1, 0),
            ret(0),
        ],
    );
    main.children = vec![f];
    let m = module(main);
    let which = crate::stdlib::Alone::function(len as u32, 1).expect("it is alone");
    let ask = Ask::Builtin(which.number(), 1);
    let given = |v: Value| Value::list(vec![v]);
    ASK_IN.with(|c| c.set(Some(1)));
    let want = err(&m);
    let e = handed(&m, 1, ask, 2, &given(Value::Int(3)))
        .err()
        .expect("raised");
    assert_eq!(
        (e.code, &e.message, e.span, e.line, e.col),
        (want.code, &want.message, want.span, want.line, want.col)
    );
    assert_eq!(want.span, Some(Span::new(104, 109, 21, 9)));
    // Where it gives something the body goes on with that.
    let got = handed(&m, 1, ask, 2, &given(Value::str("four")));
    assert_eq!(got.expect("ran").repr(), "4");
    // And where there is no such builtin nothing was done: the bytecode makes the call.
    let none = Ask::Builtin(
        crate::stdlib::Alone::method("get", 2)
            .expect("two")
            .number(),
        1,
    );
    let e = handed(&m, 1, none, 2, &given(Value::Int(3)))
        .err()
        .expect("raised");
    assert_eq!(
        (e.code, &e.message, e.span),
        (want.code, &want.message, want.span)
    );
    ASK_IN.with(|c| c.set(None));
    // The steps that the body took up to the call are the run's.
    let steps = |taken: i64| {
        ASK_STEPS.with(|c| c.set(taken));
        super::native::ASK_AT.with(|c| c.set(Some((1, ask, 2))));
        super::native::ASK_IN.with(|c| c.set(Some(1)));
        super::native::HANDED.with(|h| *h.borrow_mut() = Some(given(Value::Int(3))));
        let mut i = interp();
        let before = i.steps();
        let r = run(&mut i, &program_with_test_bodies(&m));
        super::native::HANDED.with(|h| *h.borrow_mut() = None);
        super::native::ASK_IN.with(|c| c.set(None));
        super::native::ASK_AT.with(|c| c.set(None));
        ASK_STEPS.with(|c| c.set(0));
        assert!(r.is_err(), "the call raises");
        i.steps() - before
    };
    assert_eq!(steps(5) - steps(0), 5);
}

#[test]
fn the_hosts_quick_writes_a_captured_variable() {
    // `v = "b"` in a closure over `v = 1`: a value that owns memory is the
    // host's to write. Answered 0, it would count against the body.
    let mut put = child_fn(
        "put",
        0,
        1,
        vec![Instr::abx(Op::LOADK, 0, 0), abc(Op::SETUP, 0, 0, 0), ret(0)],
    );
    put.constants = vec![Constant::Str("b".to_string())];
    put.upvalues = vec![captures(UpvalKind::ParentLocal, 0)];
    let mut f = main_fn(
        2,
        vec![
            Instr::asbx(Op::LOADINT, 0, 1),
            abc(Op::CELLNEW, 0, 0, 0),
            Instr::abx(Op::CLOSURE, 1, 0),
            abc(Op::CALL, 1, 0, 0),
            ret(0),
        ],
    );
    f.children = vec![put];
    let m = module(f);
    assert_eq!(exec(&m).expect("ran").repr(), "\"b\"");
    super::native::ASK_IN.with(|c| c.set(Some(1)));
    let (got, answer) = quickly(&m, 1, 2);
    super::native::ASK_IN.with(|c| c.set(None));
    let got = got.expect("ran").repr();
    assert_eq!((got.as_str(), answer), ("\"b\"", Some(1)));
}

#[test]
fn steps_a_body_counted_before_quick_raised_are_the_runs() {
    // `len(3)` raises. A body that had counted five steps of its own
    // when it asked the runtime to run the call leaves them in the
    // context, and the run has them: a step budget ends where it ends
    // without a body.
    let len = catalogue_index("len") as u8;
    let m = module(main_fn(
        2,
        vec![
            Instr::asbx(Op::LOADINT, 1, 3),
            abc(Op::CALLB, 0, len, 1),
            ret(0),
        ],
    ));
    let steps_after = |taken: i64| {
        super::native::ASK_STEPS.with(|c| c.set(taken));
        super::native::ASK_AT.with(|c| c.set(Some((1, super::native::Ask::Quick, 2))));
        let mut i = interp();
        let before = i.steps();
        let r = run(&mut i, &program_with_test_bodies(&m));
        super::native::ASK_AT.with(|c| c.set(None));
        super::native::ASK_STEPS.with(|c| c.set(0));
        assert!(r.is_err(), "the call raises");
        i.steps() - before
    };
    assert_eq!(steps_after(0), 0);
    assert_eq!(steps_after(5), 5);
}

/// `iterprep` leaves a list and a zero, and goes on. The first time a loop walks a list
/// somebody has to look what it does with it, which is the interpreter's.
#[test]
fn the_hosts_quick_begins_a_walk() {
    let walks = |what: &str, turn: &str, turns: u32| {
        let source = format!("stick xs = {what}\nroll s = []\nfor i in 0..{turns} {{\n  for x in xs {{\n    {turn}\n    s = [x, len(s)]\n  }}\n}}\nexhale s\n");
        let program = crate::syntax::parse(&source).expect("parses");
        let bytes = crate::lower::module_bytes(&program, "").expect("lowers");
        let m = cig_bytecode::parse_module(&bytes).expect("reads");
        let p = program_with_test_bodies(&m);
        let main = p.funcs.get(0).expect("loaded");
        let mut code = main.code.iter().flatten();
        let d = code.find(|d| d.op == Op::ITERPREP).expect("a walk");
        let (pc, next) = (d.pc, d.pc + d.width);
        super::native::QUICK.with(|q| q.set(None));
        super::native::ASK_AT.with(|c| c.set(Some((pc, super::native::Ask::Quick, next))));
        let got = vm_run_bare(&p, Vec::new());
        super::native::ASK_AT.with(|c| c.set(None));
        got.1.expect("ran");
        (got.0, super::native::QUICK.with(std::cell::Cell::take))
    };
    for (what, turn, said) in [
        ("\"abc\"", "", "[\"c\", 2]\n"),
        ("{a: 1, b: 2}", "", "[\"b\", 2]\n"),
        ("[5, 6]", "", "[6, 2]\n"),
        ("[5, 6]", "xs.push(x)", "[6, 2]\n"),
    ] {
        let is_a_list = what.starts_with('[');
        for turns in [1, 2] {
            let answer = u32::from(!is_a_list || turns > 1);
            let got = walks(what, turn, turns);
            let want = (said.to_string(), Some(answer));
            assert_eq!(got, want, "{what} {turn} {turns}");
        }
    }
}

#[test]
fn the_hosts_quick_runs_nothing_that_jumps_counts_a_step_or_ends_a_frame() {
    // A counted loop: its `steps`, its `forprep`, its `forloop`, its
    // jump back and its `ret` are the body's or the interpreter's.
    let m = for_module(1);
    let p = program(&m);
    let main = p.funcs.get(0).expect("loaded");
    let mut asked_at = 0;
    for d in main.code.iter().flatten() {
        if super::quick_runs(d.op) {
            continue;
        }
        asked_at += 1;
        super::native::QUICK.with(|q| q.set(None));
        super::native::ASK_AT.with(|c| c.set(Some((d.pc, super::native::Ask::Quick, d.pc))));
        let got = vm_run_bare(
            &program_with_test_bodies(&m),
            vec![Value::Int(0), Value::Int(3)],
        );
        super::native::ASK_AT.with(|c| c.set(None));
        got.1.expect("ran");
        assert_eq!(got.0, "0\n1\n2\n", "asked at pc {}", d.pc);
        assert_eq!(
            super::native::QUICK.with(std::cell::Cell::take),
            Some(0),
            "{:?} at pc {}",
            d.op,
            d.pc
        );
    }
    assert!(asked_at >= 2, "{asked_at}");
}

#[test]
fn the_hosts_fields_gives_a_view_of_a_map_that_has_a_shape() {
    use super::native::Ask;
    use crate::shape::NONE;
    // `m = {x: 1, y: 2}` as a literal is lowered, then `return m.y`.
    let record = |keys: &[&str]| {
        let mut code = vec![abc(Op::NEWMAP, 0, keys.len() as u8, 0)];
        for (k, _) in keys.iter().enumerate() {
            code.push(Instr::asbx(Op::LOADINT, 2, k as i16 + 1));
            code.push(Instr::abx(Op::LOADK, 1, k as u16));
            code.push(abc(Op::INSERTMAP, 0, 1, 2));
        }
        code.push(abc(Op::GETFIELD, 1, 0, keys.len() as u8 - 1));
        code.push(ret(1));
        let mut f = main_fn(3, code);
        f.constants = keys.iter().map(|k| Constant::Str(k.to_string())).collect();
        module(f)
    };
    let view_at = |m: &Module, pc: u32, reg: u32| {
        super::native::VIEW.with(|v| v.set(None));
        let r = asked(m, pc, Ask::Fields(reg), pc).expect("ran");
        (
            r.repr(),
            super::native::VIEW
                .with(std::cell::Cell::take)
                .expect("asked"),
        )
    };
    // Two values: the address of the first, and the shape.
    let m = record(&["x", "y"]);
    let (out, view) = view_at(&m, 7, 0);
    assert_eq!(out, "2");
    let (left, right, _) = view.expect("a view");
    assert_ne!(left, 0);
    let shape = u32::try_from(right).expect("the shape alone");
    assert_ne!(shape, NONE);
    // The same literal again: the same shape. Another: another.
    let (_, again) = view_at(&m, 7, 0);
    assert_eq!(again.expect("a view").1 as u32, shape);
    let (_, other) = view_at(&record(&["y", "x"]), 7, 0);
    assert_ne!(other.expect("a view").1 as u32, shape);
    // One value is a view as two are.
    let (out, one) = view_at(&record(&["x"]), 4, 0);
    assert_eq!(out, "1");
    assert_ne!(one.expect("a view").1 as u32, NONE);
    // No view of what is no map, of a map with no value yet, and of a
    // map that has no shape (its key was not one the script wrote).
    assert_eq!(view_at(&m, 7, 2).1, None, "an int");
    assert_eq!(view_at(&m, 1, 0).1, None, "an empty map");
    let mut f = main_fn(
        3,
        vec![
            abc(Op::NEWMAP, 0, 1, 0),
            Instr::asbx(Op::LOADINT, 2, 1),
            Instr::abx(Op::LOADK, 1, 0),
            abc(Op::MOV, 1, 1, 0),
            abc(Op::INSERTMAP, 0, 1, 2),
            abc(Op::GETFIELD, 1, 0, 0),
            ret(1),
        ],
    );
    // A key no literal of this run wrote, so the tree leads nowhere
    // under it.
    f.constants = vec![Constant::Str("q".to_string())];
    let unshaped = module(f);
    let (out, none) = view_at(&unshaped, 5, 0);
    assert_eq!((out.as_str(), none), ("1", None));
    // The site cells native code reads are the function's own.
    let p = program_with_test_bodies(&m);
    super::native::VIEW.with(|v| v.set(None));
    super::native::ASK_AT.with(|c| c.set(Some((7, Ask::Fields(0), 7))));
    let r = run(&mut interp(), &p);
    super::native::ASK_AT.with(|c| c.set(None));
    assert_eq!(r.expect("ran").repr(), "2");
    let (_, right, sites) = super::native::VIEW
        .with(std::cell::Cell::take)
        .expect("asked")
        .expect("a view");
    let main = p.funcs.get(0).expect("the top level ran");
    assert_eq!(sites, main.sites.as_ptr() as usize);
    // And after the run the `getfield`'s cell holds this shape and the
    // field's place, 1, one entry from the first.
    assert_eq!(main.sites[7].get(), second_field(right as u32));
}

#[test]
fn the_hosts_look_is_a_view_of_a_record_or_a_list_where_it_lies() {
    use super::native::Ask;
    use cig_native::Item;
    let m = module(main_fn(1, vec![abc(Op::LOADNULL, 0, 0, 0), ret(0)]));
    let at = |value: &Value| {
        super::native::VIEW.with(|v| v.set(None));
        handed(&m, 0, Ask::Look, 0, value).expect("ran");
        let view = super::native::VIEW.with(std::cell::Cell::take);
        view.expect("asked")
    };
    // A record: its first value where it lies, its shape, and nobody holds
    // it more than before.
    let record = |keys: &[&str]| {
        let mut entries = crate::shape::Entries::new();
        for (i, key) in keys.iter().enumerate() {
            entries.add_field(key, Value::Int(i as i64));
        }
        entries
    };
    let map = Map::from(record(&["x", "y"]));
    let (left, right, found) = at(&Value::Map(Map::clone(&map))).expect("a view");
    {
        let mut entries = map.borrow_mut();
        let (shape, first) = entries.record_mut().expect("a record");
        assert_eq!(
            (left, right),
            (first as *mut Value as u64, u64::from(shape))
        );
        assert_eq!((found, first.repr().as_str()), (Item::Map as usize, "0"));
    }
    assert_eq!(Map::strong_count(&map), 1);
    // A list: its first element, and how many.
    let Value::List(row) = Value::list(vec![Value::Int(5), Value::Null]) else {
        panic!("a list");
    };
    let (left, right, found) = at(&Value::List(List::clone(&row))).expect("a view");
    assert_eq!((found, right), (Item::List as usize, 2));
    assert_eq!(left, row.borrow().as_ptr() as u64);
    assert_eq!(List::strong_count(&row), 1);
    // A map with no value, one with no shape, what is neither, and either
    // while something else holds it.
    let mut shapeless = record(&["x", "y"]);
    shapeless.shift_remove("x");
    assert!(shapeless.record_mut().is_none());
    for value in [
        Value::record(record(&[])),
        Value::record(shapeless),
        Value::Int(5),
        Value::Str("a".into()),
        Value::Null,
    ] {
        assert_eq!(at(&value), None, "{}", value.repr());
    }
    let (_a, _b) = (map.borrow(), row.borrow());
    assert_eq!(
        at(&Value::Map(Map::clone(&map))),
        None,
        "a map that is read"
    );
    assert_eq!(
        at(&Value::List(List::clone(&row))),
        None,
        "a list that is read"
    );
}

/// Native code reads what a function captured where it lies: in the closure,
/// or in the variable's cell where the variable is written after.
#[test]
fn the_host_says_where_what_a_closure_captured_lies() {
    use super::native::Ask;
    // What `captured(up)` answers inside `f`, whose body is the program's
    // second, or `captured_in` of the register `f` is called in, ahead of the
    // script's last call; and the script's names after the run.
    let ask_where = |src: &str, up: u32, inside: bool| {
        let program = crate::syntax::parse(src).expect("parses");
        let level = crate::lower::DEFAULT_LEVEL;
        let lowered = crate::lower::lowered_with_cir(&program, "", level).expect("lowers");
        let m = cig_bytecode::parse_module(&lowered.bytes).expect("a module");
        super::native::CAPTURED.with(|c| c.set(None));
        let names = match inside {
            true => {
                super::native::ASK_IN.with(|c| c.set(Some(1)));
                let names = asked(&m, 0, Ask::Captured(up), 0);
                super::native::ASK_IN.with(|c| c.set(None));
                names
            }
            false => {
                let (_, code) = decode_table(&m.main.instrs).expect("decodes");
                let mut calls = code.iter().flatten().filter(|d| d.op == Op::CALL);
                let last = calls.next_back().expect("a call of a value");
                let ask = match up & cig_native::layout::OWN_CELL {
                    0 => Ask::CapturedIn(last.a, up),
                    _ => Ask::Captured(up),
                };
                asked(&m, last.pc, ask, 0)
            }
        };
        let at = super::native::CAPTURED.with(std::cell::Cell::take);
        (at.expect("asked"), names.expect("ran"))
    };
    let ask = |src: &str, up: u32| ask_where(src, up, true);
    let closure = |names: &Value| {
        let Value::Map(names) = names else {
            panic!("the names");
        };
        match names.borrow().get("f") {
            Some(Value::Func(f)) => Rc::clone(f),
            _ => panic!("f"),
        }
    };
    // Never written after: the closure has the value itself.
    let two = "roll xs = [7]\nroll n = 3\npull f() {\n  snuff xs.len() + n\n}\nexhale f()\n";
    for (up, want, inside) in [
        (0, "[7]", true),
        (1, "3", true),
        (0, "[7]", false),
        (1, "3", false),
    ] {
        let (at, names) = ask_where(two, up, inside);
        let f = closure(&names);
        match &captures_of(&f)[up as usize] {
            Capture::Value(v) => {
                assert_eq!((at, &*v.repr()), (std::ptr::from_ref(v) as usize, want));
            }
            Capture::Cell(_) => panic!("nobody writes it"),
        }
    }
    // Written by the function: what its cell holds, there and after. The function that has
    // the variable finds the same cell in its register, and none in one that has the
    // value itself or that there isn't.
    let own = |r: u32| cig_native::layout::OWN_CELL | r;
    for (up, inside) in [(0, true), (0, false), (own(0), false)] {
        let source = "roll n = 3\npull f() {\n  n += 1\n}\nf()\nf()\nexhale n\n";
        let none = [own(1), own(9_999)].map(|r| ask_where(source, r, false).0);
        assert_eq!(none, [0, 0]);
        let (at, names) = ask_where(source, up, inside);
        match &captures_of(&closure(&names))[0] {
            Capture::Cell(cell) => {
                assert_eq!(at, cell.as_ptr() as usize);
                assert_eq!(cell.borrow().repr(), "5");
            }
            Capture::Value(_) => panic!("f writes it"),
        }
    }
    // No such capture: one past the last, and a function with none.
    assert_eq!(ask(two, 2).0, 0);
    assert_eq!(ask_where(two, 2, false).0, 0);
    assert_eq!(ask("pull f() {\n  snuff 1\n}\nexhale f()\n", 0).0, 0);
}

/// How far apart two fields of a record lie: a value.
const ENTRY: u16 = crate::shape::STEP as u16;

/// What a site holds that found its field second in a map of `shape`: a
/// value from the first.
fn second_field(shape: u32) -> u64 {
    cig_native::layout::field_cell(shape, ENTRY, 0)
}

/// cig-script#243: what `fields` hands native code and what a site knows
/// place every value of a record: the first value's address, and at each
/// field's site how far the field lies from it. Every value is read where
/// the two say it is, and the slot the runtime writes for a field is that
/// one. A table is handed no view.
#[test]
fn the_hosts_view_places_every_value_of_a_record() {
    use super::native::Ask;
    // A literal of `keys` as it is lowered, a read of its last field,
    // then `return m`: the map itself, so its entries can be looked at.
    let record = |keys: &[String]| {
        let mut code = vec![abc(Op::NEWMAP, 0, keys.len() as u8, 0)];
        for (k, _) in keys.iter().enumerate() {
            code.push(Instr::asbx(Op::LOADINT, 2, k as i16 + 1));
            code.push(Instr::abx(Op::LOADK, 1, k as u16));
            code.push(abc(Op::INSERTMAP, 0, 1, 2));
        }
        code.push(abc(Op::GETFIELD, 1, 0, keys.len() as u8 - 1));
        code.push(ret(0));
        let mut f = main_fn(3, code);
        f.constants = keys.iter().map(|k| Constant::Str(k.clone())).collect();
        module(f)
    };
    let names = |n: usize| -> Vec<String> { (0..n).map(|i| format!("field{i}")).collect() };
    let view_of = |n: usize| {
        let pc = 3 * n as u32 + 1;
        super::native::VIEW.with(|v| v.set(None));
        let made = asked(&record(&names(n)), pc, Ask::Fields(0), pc).expect("ran");
        let view = super::native::VIEW
            .with(std::cell::Cell::take)
            .expect("asked");
        (made, view)
    };
    // What a site keeps of a field at `place` of `map`, read as native
    // code reads it: the shape's four bytes, the two of the distance, and the
    // two of the shape before that.
    let learned = |map: &crate::shape::Entries, place: usize| -> u64 {
        use cig_native::layout::{FIELD_FROM, FIELD_OFFSET, FIELD_SHAPE};
        let site = std::cell::Cell::new(0);
        super::learn(map, &site, place, 0x4321);
        let cell = site.get().to_le_bytes();
        let two = |at: usize| u16::from_le_bytes([cell[at], cell[at + 1]]);
        let shape = u32::from(two(FIELD_SHAPE)) | u32::from(two(FIELD_SHAPE + 2)) << 16;
        assert_eq!(shape, map.shape());
        assert_eq!(two(FIELD_FROM), 0x4321);
        assert_eq!(super::shaped(map, &site), Some(place));
        u64::from(two(FIELD_OFFSET))
    };
    use crate::shape::{MAX_KEYS, NONE};
    for n in [1, 2, 3, 8, 9, 16, 17, 24, 25, MAX_KEYS] {
        let (made, view) = view_of(n);
        let (first, right, _) = view.unwrap_or_else(|| panic!("no view of {n} fields"));
        let Value::Map(map) = &made else {
            panic!("the top level gave {}", made.repr());
        };
        let mut map = map.borrow_mut();
        assert_ne!(map.shape(), NONE, "{n} fields");
        assert_eq!(map.shape(), right as u32, "{n} fields: the view's shape");
        for place in 0..n {
            let there = first + learned(&map, place);
            let (key, read) = map.get_index(place).expect("an entry");
            assert_eq!(&**key, format!("field{place}"));
            assert_eq!(read.repr(), (place + 1).to_string());
            assert_eq!(
                read as *const Value as u64, there,
                "{n}: value {place} is read"
            );
            let (_, written) = map.get_index_mut(place).expect("an entry");
            assert_eq!(
                written as *mut Value as u64, there,
                "{n}: value {place} is written"
            );
        }
        let places: Vec<u64> = map.values_mut().map(|v| v as *mut Value as u64).collect();
        assert_eq!(places.len(), n);
        let at = |(i, p): (usize, &u64)| *p == first + learned(&map, i);
        assert!(places.iter().enumerate().all(at));
    }
    // One field more than a shape has: no shape, and no view.
    let (made, view) = view_of(MAX_KEYS + 1);
    assert_eq!(view, None, "a view of a map past a record's keys");
    let Value::Map(map) = &made else {
        panic!("the top level gave {}", made.repr());
    };
    assert_eq!(map.borrow().shape(), NONE);
    assert_eq!(map.borrow().len(), MAX_KEYS + 1);
    let last = map.borrow().get("field32").map(Value::repr);
    assert_eq!(last, Some("33".to_string()));
    // A literal of 33 entries with one key twice holds 32 keys, as many
    // as a shape has, but was made with room for 33: a table, which has
    // no shape, so native code is handed no view of it.
    let mut twice = names(MAX_KEYS);
    twice.push("field0".to_string());
    let pc = 3 * twice.len() as u32 + 1;
    super::native::VIEW.with(|v| v.set(None));
    let made = asked(&record(&twice), pc, Ask::Fields(0), pc).expect("ran");
    let view = super::native::VIEW
        .with(std::cell::Cell::take)
        .expect("asked");
    assert_eq!(view, None, "a view of a table");
    let Value::Map(map) = &made else {
        panic!("the top level gave {}", made.repr());
    };
    let map = map.borrow();
    assert_eq!((map.shape(), map.len()), (NONE, MAX_KEYS));
    assert_eq!(map.get("field0").map(Value::repr), Some("33".to_string()));
    assert_eq!(map.get_index_of("field0"), Some(0), "the first place");
    assert_eq!(map.get("field31").map(Value::repr), Some("32".to_string()));
}

/// cig-script#243: the same literal, 33 entries with one key twice,
/// read and written by name in a function a loop calls: it runs as the
/// tree-walker runs it under every body style, beside a record of the
/// same 32 keys written once, which has their shape.
#[test]
fn a_literal_with_a_key_twice_past_a_row_is_a_table_read_alike_on_both_engines() {
    use crate::shape::{MAX_KEYS, NONE};
    let fields: Vec<String> = (0..MAX_KEYS).map(|i| format!("k{i}: {i}")).collect();
    let once = fields.join(", ");
    let last = MAX_KEYS - 1;
    let src = format!(
        "pull get(m) {{\n  snuff m.k{last} + m.k0\n}}\npull put(m, v) {{\n  m.k{last} = v\n}}\nroll a = {{{once}, k0: 100}}\nroll b = {{{once}}}\nroll t = 0\nfor i in 0..6 {{\n  for m in [a, b] {{\n    put(m, get(m) + i)\n    t = (t * 31 + get(m)) % 1000003\n  }}\n}}\nexhale t, a.k0, b.k0, a.k{last}, b.k{last}, a.len(), b.len(), a == b, a.keys() == b.keys()\n"
    );
    let printed = script_agrees_under_bodies(&src, 0);
    assert!(printed.ends_with(" 32 32 false true\n"), "{printed}");
    let globals = globals_of(&src);
    assert_eq!(shape_of(&globals, "a"), NONE, "a table has no shape");
    assert_ne!(shape_of(&globals, "b"), NONE, "a row of 32 has one");
}

// ----- shapes -----

/// The names `src` leaves at its top level, run on the VM.
fn globals_of(src: &str) -> IndexMap<String, Value> {
    let ast = crate::syntax::parse(src).expect("parses");
    let bytes = match crate::lower::module_bytes(&ast, "t.cig") {
        Ok(b) => b,
        Err(_) => panic!("{src}: does not lower"),
    };
    let p = match super::open(bytes) {
        Ok(p) => p,
        Err(e) => panic!("{src}: does not open: {}", e.message),
    };
    let mut i = interp();
    i.out = Box::new(Buf::default());
    match run(&mut i, &p) {
        Ok(Value::Map(names)) => names.borrow().copied().into_inner(),
        Ok(v) => panic!("{src}: the top level gave {}", v.repr()),
        Err(e) => panic!("{src}: {} {}", e.code, e.message),
    }
}

/// The shape of the map `name` holds among `globals`.
fn shape_of(globals: &IndexMap<String, Value>, name: &str) -> u32 {
    match globals.get(name) {
        Some(Value::Map(m)) => m.borrow().shape(),
        _ => panic!("{name} holds no map"),
    }
}

#[test]
fn maps_a_script_writes_with_the_same_keys_share_a_shape() {
    use crate::shape::{EMPTY, NONE};
    let g = globals_of(
        "roll a = {x: 1, y: 2}\nroll b = {x: 3, y: 4}\nroll c = {y: 5, x: 6}\nroll d = {}\nroll e = {}\ne.x = 7\ne.y = 8\nroll f = {x: 1}\nf[\"y\"] = 2\nroll g = {}\ng[\"q\" + \"1\"] = 1\nroll h = {x: 1, y: 2}\nh.remove(\"x\")\nroll k = {x: 1, y: 2}\nk.x = 10\nk.y = k.x + 1\n",
    );
    let (a, b, c) = (shape_of(&g, "a"), shape_of(&g, "b"), shape_of(&g, "c"));
    assert_ne!(a, NONE);
    assert_eq!(a, b, "two literals with the same keys");
    assert_ne!(c, NONE);
    assert_ne!(a, c, "the same keys in another order");
    assert_eq!(shape_of(&g, "d"), EMPTY);
    // Fields added by name, one at a time, reach the literal's shape.
    assert_eq!(shape_of(&g, "e"), a);
    // A key the script computes follows where a literal went before...
    assert_eq!(shape_of(&g, "f"), a);
    // ...and makes no shape where none did.
    assert_eq!(shape_of(&g, "g"), NONE);
    // A key taken out: no shape.
    assert_eq!(shape_of(&g, "h"), NONE);
    // Values put where the keys are: the shape stays.
    assert_eq!(shape_of(&g, "k"), a);
}

#[test]
fn a_field_is_read_right_whatever_shape_its_map_has() {
    // One site reads `.x` and `.y` of maps with the keys in two orders,
    // of a map that lost a key, of one with a key more, of one built by
    // computed keys and of one a builtin made: what a shape remembers of
    // one must never be used for another.
    let src = "pull sum(m) {\n  snuff m.x * 10 + m.y\n}\nroll a = {x: 1, y: 2}\nroll b = {y: 4, x: 3}\nroll c = {z: 0, x: 5, y: 6}\nc.remove(\"z\")\nroll d = {x: 7, y: 8, w: 0}\nroll e = {}\ne[\"y\"] = 10\ne[\"x\"] = 9\nroll f = json.parse(\"{\\\"y\\\": 12, \\\"x\\\": 11}\")\nroll t = 0\nfor round in 0..3 {\n  for m in [a, b, c, d, e, f, a, a, b] {\n    t = t * 7 % 1000003 + sum(m)\n  }\n}\nexhale t\nexhale sum(a), sum(b), sum(c), sum(d), sum(e), sum(f)\n";
    let printed = script_agrees_under_bodies(src, 0);
    assert!(printed.ends_with("12 34 56 78 100 122\n"), "{printed}");
}

#[test]
fn a_field_is_written_right_whatever_shape_its_map_has() {
    // One site writes `.y` of maps of two shapes and of none, and adds
    // `.n` to maps that have it and maps that do not.
    let src = "pull bump(m) {\n  m.y = m.y + 1\n  m.n = m.x\n}\nroll a = {x: 1, y: 2}\nroll b = {y: 4, x: 3}\nroll c = {x: 5, y: 6, n: 0}\nroll d = json.parse(\"{\\\"y\\\": 8, \\\"x\\\": 7}\")\nfor round in 0..3 {\n  for m in [a, b, c, d, a] {\n    bump(m)\n  }\n}\nexhale a\nexhale b\nexhale c\nexhale d\n";
    let printed = script_agrees_under_bodies(src, 0);
    assert_eq!(
        printed,
        "{x: 1, y: 8, n: 1}\n{y: 7, x: 3, n: 3}\n{x: 5, y: 9, n: 5}\n{y: 11, x: 7, n: 7}\n"
    );
}

#[test]
fn a_field_is_looked_for_by_its_name_once_for_each_shape() {
    // A loop reads `.x` and writes `.y` of records of three shapes, by turns.
    let src = "pull turns(all, n) {\n  roll t = 0\n  for i in 0..n {\n    stick m = all[i % 3]\n    t = t * 3 % 1000003 + m.x\n    m.y = t\n  }\n  snuff t\n}\nstick all = [{x: 1, y: 0}, {z: 0, x: 2, y: 0}, {y: 0, x: 3}]\nexhale turns(all, 90), all\n";
    script_agrees_under_bodies(src, 0);
    let looked = || super::BY_NAME.with(std::cell::Cell::get);
    let p = script_program(src);
    let before = looked();
    assert!(run_script(&mut interp(), &p).is_ok());
    assert_eq!(looked() - before, 6, "three shapes at two places");
    // One shape is a site's own business: no table is made for it.
    assert_ne!(p.ways.start(), script_program(src).ways.start());
    let one = script_program(&src.replace("i % 3", "0"));
    assert!(run_script(&mut interp(), &one).is_ok());
    assert_eq!(one.ways.start(), script_program(src).ways.start());
}

#[test]
fn a_key_is_added_without_a_look_at_the_keys_that_are_there() {
    // What one constructor makes, field by field. Each place looks for its name in
    // the first map and never again: it knows which shape comes of which.
    let make = "pull make(i) {\n  roll o = {}\n  o.x = i\n  o.y = o.x + 1\n  o.z = [i]\n  o.x = o.y\n  snuff o\n}\n";
    let src =
        format!("{make}roll all = []\nfor i in 0..50 {{\n  all.push(make(i))\n}}\nexhale all\n");
    script_agrees_under_bodies(&src, 0);
    let looked = || super::BY_NAME.with(std::cell::Cell::get);
    let (p, before) = (script_program(&src), looked());
    assert!(run_script(&mut interp(), &p).is_ok());
    // Three that add, `o.x` read, and `o.x` and `o.y` in the last line.
    assert_eq!(looked() - before, 6, "once at each place");
    // Several kinds by turns at one place. Its cell has what it knows of the last one, and the
    // table what it knew before.
    let kinds = ["{a: i}", "{b: i, c: i}", "{}", "{c: i}", "{b: i}"];
    for many in 2..=kinds.len() {
        let kinds = kinds[..many].join(", ");
        let src = format!("pull tag(o, n) {{\n  o.tag = n\n  snuff o\n}}\nroll all = []\nfor i in 0..40 {{\n  all.push(tag([{kinds}][i % {many}], i))\n}}\nexhale all\n");
        script_agrees_under_bodies(&src, 0);
        let (p, before) = (script_program(&src), looked());
        assert!(run_script(&mut interp(), &p).is_ok());
        assert_eq!(looked() - before, many as u64, "once for each kind");
    }
}

#[test]
fn a_script_makes_and_reads_records_with_no_list_of_a_shapes_keys() {
    // Literals, fields added and read and written by their names, maps in maps, and
    // what a function leaves behind when it ends. Nobody asks a map which keys it has.
    // For a key that isn't there somebody does: a field that may be missing, and the
    // name of a method, which might be a function of the map's own.
    let make = |more: &str| {
        let one = "pull one(i) {\n  stick o = {x: i, y: i * 2}\n  o.z = o.x + o.y\n  o.x = 1\n  roll p = {}\n  p.at = o\n  p.n = i\n  p.f = pack() => p\n  p.n += 1\n  snuff p.at.z + p.n";
        let turns = "\n}\nroll t = 0\nfor i in 0..60 {\n  t += one(i)\n}\nexhale t\n";
        format!("{one}{more}{turns}")
    };
    let asks = make(" + p.at.len() + p.copy().at.x + (p?.none ?? 0)");
    for (src, printed, asked) in [(make(""), "7140\n", 0), (asks, "7380\n", 2)] {
        assert_eq!(script_agrees_under_bodies(&src, 0), printed);
        for walks in [true, false] {
            let src = src.clone();
            let run_one = move || {
                let lists = crate::shape::lists_made;
                if walks {
                    assert_eq!(walked(&src, 0).0, printed);
                    return assert_eq!(lists(), asked, "on the tree-walker");
                }
                let ran = run(&mut interp(), &script_program(&src));
                assert_eq!(lists(), asked, "on the VM");
                // Whoever walks a map asks for the list: here the names it leaves.
                let Ok(Value::Map(names)) = ran else {
                    panic!("the top level's names");
                };
                assert!(names.borrow().keys().any(|name| &**name == "t"));
                assert_eq!(lists(), asked + 1);
            };
            let ended = std::thread::spawn(run_one).join();
            ended.expect("a list for each shape that was asked, and one only");
        }
    }
}

#[test]
fn a_key_is_added_right_whatever_the_place_met_before() {
    // One place writes `.a`. What it keeps of the last map must not be taken for the
    // next: that has the key already, elsewhere or in the same shape; it has the kept
    // shape's keys but for one that is not `a`; it has as many keys, and others; it is
    // of data, a dictionary, one that lost a key, or full.
    let kinds = [
        "{}",
        "{a: 1}",
        "{a: 1, b: 2}",
        "{b: 2}",
        "{b: 2, a: 1}",
        "{c: 3}",
        "{c: 3, b: 2}",
        "json.parse(\"{\\\"b\\\": 2}\")",
        "json.parse(\"{\\\"b\\\": 2, \\\"a\\\": 1}\")",
        "less({b: 2, c: 3})",
        "wide(7)",
        "wide(31)",
        "wide(32)",
        "wide(40)",
    ];
    let helpers = "pull less(m) {\n  m.remove(\"c\")\n  snuff m\n}\npull wide(n) {\n  roll m = {}\n  for i in 0..n {\n    m[\"k${i}\"] = i\n  }\n  snuff m\n}\npull put(m, v) {\n  m.a = v\n  snuff m.a == v and m.keys().filter(pack(k) => k == \"a\").len() == 1\n}\n";
    let made = kinds.join(", ");
    // Every kind after every other, each made anew.
    let src = format!(
        "{helpers}pull all() {{\n  snuff [{made}]\n}}\nroll right = 0\nroll last = null\nfor i in 0..{n} {{\n  for j in 0..{n} {{\n    stick one = all()[i]\n    stick two = all()[j]\n    if put(one, i) and put(two, [j]) {{\n      right += 1\n    }}\n    last = [one, two]\n  }}\n}}\nexhale right, last\n",
        n = kinds.len()
    );
    let printed = script_agrees_under_bodies(&src, 0);
    let all = format!("{} ", kinds.len() * kinds.len());
    assert!(printed.starts_with(&all), "{printed}");
}

#[test]
fn a_place_that_met_the_key_in_front_adds_none_to_a_map_that_ends_in_it() {
    // The place knows `{a, b}` with `a` in front. `{a}` comes before that one, and
    // has the key: as many keys as lie in front of the field is what tells them apart.
    for (first, then, want) in [
        ("{a: 1, b: 2}", "{a: 1}", "{a: 5, b: 2} {a: 5} 1"),
        (
            "{c: 0, a: 1, b: 2}",
            "{c: 0, a: 1}",
            "{c: 0, a: 5, b: 2} {c: 0, a: 5} 2",
        ),
    ] {
        let src = format!(
            "pull put(m) {{\n  m.a = 5\n}}\nstick one = {first}\nstick two = {then}\nput(one)\nput(two)\nexhale one, two, len(two)\n"
        );
        let printed = script_agrees_under_bodies(&src, 0);
        assert_eq!(printed.trim_end(), want);
    }
}

/// Maps of any history, written to at sites of any history, beside a model: every
/// key is there once, in its order, with its value, and a map's shape is the one its
/// keys make.
fn writes_at_any_place(seed: u64, rounds: u64) -> (u64, u64, u64) {
    let long = "a_name_of_more_than_twenty_four_bytes";
    let names = ["a", "b", "c", "d", "e", "f", "g", "h", "k", "l", long];
    let mut src = String::new();
    // Two functions write each name, so a name has more than one site.
    for turn in 0..2 {
        for name in names {
            src += &format!("pull put_{name}_{turn}(m, v) {{\n  m.{name} = v\n}}\n");
        }
    }
    let p = script_program(&src);
    let sites = 2 * names.len();
    for f in 0..=sites {
        assert!(p.ready(f, Span::default()).is_ok(), "function {f} loads");
    }
    let place = |f: usize| {
        let proto = p.funcs.get(f + 1).expect("a function");
        let d = (proto.code.iter().flatten()).find(|d| d.op == Op::SETFIELD);
        let d = d.expect("it writes a field");
        (proto, d.pc as usize, d.b_u)
    };
    let mut rng = Rng(seed);
    let (mut known, mut over, mut added) = (0, 0, 0);
    type Model = Vec<(String, i64)>;
    let mut maps: Vec<(shape::NewEntries, Model)> = Vec::new();
    for n in 0..rounds {
        if maps.len() < 8 || rng.below(12) == 0 {
            let mut m = match rng.below(3) {
                0 => Entries::unshaped(3),
                1 => Entries::with_capacity(rng.below(40) as usize),
                _ => Entries::new(),
            };
            let mut model = Model::new();
            // Some are past a row, or about to be.
            let wide = [0, 0, 0, 3, 7, 8, 30, 31, 32, 33][rng.below(10) as usize];
            for i in 0..wide {
                m.insert(format!("w{i}").as_str().into(), Value::Int(i));
                model.push((format!("w{i}"), i));
            }
            if maps.len() >= 8 {
                maps.swap_remove(rng.below(8) as usize);
            }
            maps.push((m, model));
        }
        let at = rng.below(maps.len() as u64) as usize;
        let v = n as i64;
        let put = |model: &mut Model, name: &str| match model.iter_mut().find(|(k, _)| k == name) {
            Some((_, slot)) => *slot = v,
            None => model.push((name.to_string(), v)),
        };
        match rng.below(16) {
            0 => {
                let copy = (maps[at].0.clone(), maps[at].1.clone());
                maps.push(copy);
            }
            1 => {
                let (m, model) = &mut maps[at];
                let name = names[rng.below(names.len() as u64) as usize];
                m.shift_remove(name);
                model.retain(|(k, _)| k != name);
            }
            2 => {
                let (m, model) = &mut maps[at];
                m.clear();
                model.clear();
            }
            3 => maps[at].0.read_by_name(),
            4 => {
                let (m, model) = &mut maps[at];
                let name = names[rng.below(names.len() as u64) as usize];
                m.insert(name.into(), Value::Int(v));
                put(model, name);
            }
            5 => {
                let like = maps[at].0.like(|i| Value::Int(i as i64));
                let keys = like.keys().enumerate();
                let model = keys.map(|(i, k)| (k.to_string(), i as i64)).collect();
                maps.push((like, model));
            }
            _ => {
                let (m, model) = &mut maps[at];
                let f = rng.below(sites as u64) as usize;
                let (proto, pc, name) = place(f);
                let text = names[f % names.len()];
                let had = model.iter().find(|(k, _)| k == text).map(|(_, v)| *v);
                let site = proto.sites[pc].get();
                match super::shaped(m, &proto.sites[pc]) {
                    Some(i) => {
                        *m.field_mut(i).expect("the field") = Value::Int(v);
                        assert!(
                            had.is_some(),
                            "round {n}: a site knew a key that is not there"
                        );
                        put(model, text);
                    }
                    None => match super::write_elsewhere(proto, pc, m, name, &Value::Int(v)) {
                        Some(super::Written::Over(old)) => {
                            assert_eq!(old.repr(), had.expect("it was there").to_string());
                            over += 1;
                            put(model, text);
                        }
                        Some(super::Written::AtTheEnd) => {
                            assert_eq!(had, None, "round {n}: `{text}` is there twice");
                            let kept =
                                site == proto.sites[pc].get() && m.shape() != crate::shape::NONE;
                            known += u64::from(kept);
                            added += 1;
                            put(model, text);
                        }
                        None => assert!(m.is_unasked(), "round {n}: not done"),
                    },
                }
            }
        }
        if maps.len() > 24 {
            maps.swap_remove(at);
        }
        for (m, model) in &maps {
            let have: Vec<(String, String)> =
                m.iter().map(|(k, v)| (k.to_string(), v.repr())).collect();
            let want: Vec<(String, String)> = model
                .iter()
                .map(|(k, v)| (k.clone(), v.to_string()))
                .collect();
            assert_eq!(have, want, "round {n}");
            if m.shape() != crate::shape::NONE {
                let keys = crate::shape::keys(m.shape());
                assert!(keys.iter().eq(m.keys()), "round {n}: another map's shape");
            }
        }
    }
    (known, over, added)
}

/// So many rounds in a build that's optimized, and a tenth in one that isn't: that is
/// some twenty times slower.
fn rounds(all: u64) -> u64 {
    match cfg!(debug_assertions) {
        true => all / 10,
        false => all,
    }
}

/// Maps of any history, read at sites of any history, beside a model: a site gives the
/// value the map has under its name, wherever the site last found that, and none where
/// the map has no such key. How many reads found their field in a map with no shape at
/// the place the site had kept, and how many didn't.
fn reads_at_any_place(seed: u64, rounds: u64) -> (u64, u64) {
    let names = [
        "a",
        "b",
        "k3",
        "k17",
        "k30",
        "a_name_of_more_than_twenty_four_bytes",
    ];
    let gets = [0, 1].map(|turn| {
        names.map(|name| format!("pull get_{name}_{turn}(m) {{\n  snuff m.{name}\n}}\n"))
    });
    let p = script_program(&gets.concat().concat());
    let sites = 2 * names.len();
    for f in 0..=sites {
        assert!(p.ready(f, Span::default()).is_ok(), "function {f} loads");
    }
    let mut rng = Rng(seed);
    let (mut there, mut elsewhere) = (0, 0);
    type Model = Vec<(String, i64)>;
    let mut maps: Vec<(shape::NewEntries, Model)> = Vec::new();
    for n in 0..rounds {
        let v = n as i64;
        while maps.len() < 6 || rng.below(40) == 0 {
            // A row, a full one, and tables, from a script or from data. They begin
            // with one of a few keys, so that a place is often right in the next map
            // too: one from data must be asked for its shape all the same.
            let wide = [2, 9, 31, 32, 33, 40, 60][rng.below(7) as usize];
            let mut m = match rng.below(2) {
                0 => Entries::unshaped(wide),
                _ => Entries::new(),
            };
            let from = [0, 3, 17, 30][rng.below(4) as usize];
            let keys = (0..wide).map(|i| format!("k{}", (from + i as u64) % 64));
            let model: Model = keys.zip(v..).collect();
            for (k, v) in &model {
                m.insert(k.as_str().into(), Value::Int(*v));
            }
            if maps.len() >= 6 {
                maps.swap_remove(rng.below(6) as usize);
            }
            maps.push((m, model));
        }
        let (m, model) = &mut maps[rng.below(6) as usize];
        let any = rng.below(names.len() as u64) as usize;
        match rng.below(8) {
            0 => {
                m.shift_remove(names[any]);
                model.retain(|(k, _)| k != names[any]);
            }
            1 => {
                m.insert(names[any].into(), Value::Int(v));
                match model.iter_mut().find(|(k, _)| k == names[any]) {
                    Some((_, slot)) => *slot = v,
                    None => model.push((names[any].to_string(), v)),
                }
            }
            2 if !model.is_empty() => {
                // Another key goes, and what lies behind it moves, in a row.
                let (k, _) = model.remove(rng.below(model.len() as u64) as usize);
                assert!(m.shift_remove(&k).is_some());
            }
            3 => m.read_by_name(),
            _ => {
                let f = rng.below(sites as u64) as usize;
                let proto = p.funcs.get(f + 1).expect("a function");
                let d = (proto.code.iter().flatten()).find(|d| d.op == Op::GETFIELD);
                let d = d.expect("it reads a field");
                let (at, name) = (d.pc as usize, names[f % names.len()]);
                let want = model.iter().find(|(k, _)| k == name).map(|(_, v)| *v);
                let kept = proto.hints[at].get() as usize;
                let found = match super::shaped(m, &proto.sites[at]) {
                    Some(i) => m.field(i),
                    None => super::field_elsewhere(proto, at, m, d.c),
                };
                if m.is_unasked() {
                    assert!(found.is_none(), "round {n}: nobody asked it for its shape");
                    continue;
                }
                let found = found.map(Value::repr);
                assert_eq!(found, want.map(|v| v.to_string()), "round {n}: `{name}`");
                if found.is_some() && m.shape() == crate::shape::NONE {
                    let place = m.get_index_of(name).expect("it was found");
                    assert_eq!(proto.hints[at].get() as usize, place, "round {n}");
                    there += u64::from(kept == place);
                    elsewhere += u64::from(kept != place);
                }
            }
        }
    }
    (there, elsewhere)
}

#[test]
fn a_read_at_any_place_gives_what_the_map_has_under_the_name() {
    let all = rounds(60_000);
    let (there, elsewhere) = reads_at_any_place(0x54, all);
    assert!(
        there > all / 40 && elsewhere > all / 40,
        "{there}, {elsewhere}"
    );
}

#[test]
fn a_write_at_any_place_leaves_every_key_once_and_the_shape_its_own() {
    let all = rounds(40_000);
    let (known, over, added) = writes_at_any_place(0x51, all);
    assert!(known > all / 400 && over > all / 40 && added > all / 40);
}

#[test]
fn a_write_is_right_where_the_tree_has_no_shape_left() {
    std::thread::spawn(|| {
        // Half of the sites' shapes are made before the tree is full.
        writes_at_any_place(0x52, 500);
        for i in 0..70 {
            for j in 0..1_000 {
                let mut m = Entries::new();
                m.add_field(format!("p{i}").as_str(), Value::Null);
                m.add_field(format!("q{j}").as_str(), Value::Null);
            }
        }
        let mut one = Entries::new();
        one.add_field("p0", Value::Null);
        one.add_field("no shape is left for this", Value::Null);
        assert_eq!(one.shape(), crate::shape::NONE, "the tree is full");
        let all = rounds(10_000);
        let (_, over, added) = writes_at_any_place(0x53, all);
        assert!(over > all / 100 && added > all / 100);
    })
    .join()
    .expect("a full tree");
}

#[test]
fn a_map_that_is_given_itself_and_one_freed_by_a_write() {
    // The value is the map itself, added and then written over; and the value
    // that is written over holds the last of a deep chain.
    let src = "pull put(o, v) {\n  o.me = v\n}\nroll n = 0\nfor i in 0..40 {\n  stick o = {a: i}\n  put(o, o)\n  if o.me.me.a == i {\n    n += 1\n  }\n  put(o, [i])\n  roll deep = null\n  for j in 0..30 {\n    deep = {me: deep}\n  }\n  put(o, deep)\n  deep = null\n  put(o, i)\n  n += o.me - i\n}\nexhale n\n";
    assert!(script_agrees_under_bodies(src, 0).starts_with("40"));
}

#[test]
fn a_field_of_data_is_looked_for_by_its_name_once() {
    // Rows of one kind are records from the start, and one by itself from the
    // first time it is read. (`by` is read, and `n` read and written.)
    let rows = "[{\\\"by\\\": 2, \\\"n\\\": 1}, {\\\"by\\\": 3, \\\"n\\\": 2}, {\\\"by\\\": 4, \\\"n\\\": 3}]";
    let src = format!("pull turns(all, n) {{\n  roll t = 0\n  for i in 0..n {{\n    stick m = all[i % len(all)]\n    t = t * 3 % 1000003 + m.by\n    m.n = m.n + 1\n  }}\n  snuff t\n}}\nstick all = json.parse(\"{rows}\")\nexhale turns(all, 90), all\n");
    let looked = |src: &str| {
        script_agrees_under_bodies(src, 0);
        let (p, before) = (
            script_program(src),
            super::BY_NAME.with(std::cell::Cell::get),
        );
        assert!(run_script(&mut interp(), &p).is_ok());
        super::BY_NAME.with(std::cell::Cell::get) - before
    };
    assert_eq!(looked(&src), 3, "once at each place");
    let one = "[{\\\"by\\\": 2, \\\"n\\\": 1}]";
    assert_eq!(looked(&src.replace(rows, one)), 3, "one by itself");
    // One that never was the same twice has no shape to go by.
    let csv = "csv.parse(\"by,n\\n2,1\\n3,2\\n\", {header: true})";
    let src = src.replace(&format!("json.parse(\"{rows}\")"), csv);
    let src = src
        .replace("m.by", "int(m.by)")
        .replace("m.n + 1", "int(m.n) + 1");
    assert_eq!(looked(&src), 3, "the rows under a header");
}

/// A program's table is made when a field is looked for in a second shape.
/// Machine code that asked for that field was entered before there was one, and
/// reads the program's own from there on: after a read, and after a write.
#[test]
fn native_code_has_the_table_from_the_field_on_that_made_it() {
    use super::native::{Ask, ASK_AT, ASK_IN, NEW_WAYS};
    for (line, op) in [("snuff m.x", Op::GETFIELD), ("m.x = 5", Op::SETFIELD)] {
        let src = format!(
            "pull at(m) {{\n  {line}\n}}\nat({{x: 1}})\nat({{y: 0, x: 2}})\nat({{x: 3}})\n"
        );
        let bare = script_program(&src);
        assert!(run_script(&mut interp(), &bare).is_ok(), "{line}");
        let at = func_named(&bare, "at");
        let field = (bare.funcs.get(at).expect("it ran").code.iter().flatten())
            .find(|d| d.op == op)
            .map(|d| d.pc)
            .expect("the field's instruction");
        let p = script_program(&src);
        p.attach_test_bodies_for_every_pc();
        super::stack_starts_here(2 << 20);
        let (none, before) = (p.ways.start(), NEW_WAYS.with(std::cell::Cell::get));
        ASK_AT.with(|c| c.set(Some((field, Ask::Quick, field + 1))));
        ASK_IN.with(|c| c.set(Some(at)));
        let ran = run_script(&mut interp(), &p);
        ASK_AT.with(|c| c.set(None));
        ASK_IN.with(|c| c.set(None));
        assert!(ran.is_ok(), "{line}");
        assert_ne!(p.ways.start(), none, "{line}: two shapes make a table");
        let came = NEW_WAYS.with(std::cell::Cell::get) - before;
        assert_eq!(came, 1, "{line}: once, with the second shape");
    }
}

/// A map from data gets its shape from whoever asks for one of its fields first. The bytecode's
/// fast path leaves that to the general one. Where machine code asks, "somebody else does it"
/// is an answer that costs: the body leaves, once for each such map, as if a guess had failed,
/// and after 64 of them its loop is the bytecode's.
#[test]
fn native_code_asks_a_map_from_data_for_its_shape_and_goes_on() {
    use super::native::{Ask, ASK_AT, ASK_IN, QUICK};
    for (lines, op, gives) in [
        ("snuff m.x", Op::GETFIELD, "1\n"),
        ("m.x = 5\n  snuff m.x", Op::SETFIELD, "5\n"),
        ("m.z = 7\n  snuff m.z", Op::SETFIELD, "7\n"),
    ] {
        let src = format!(
            "pull at(m) {{\n  {lines}\n}}\nexhale at(json.parse(\"{{\\\"y\\\": 0, \\\"x\\\": 1}}\"))\n"
        );
        let bare = script_program(&src);
        assert!(run_script(&mut interp(), &bare).is_ok(), "{lines}");
        let at = func_named(&bare, "at");
        let field = (bare.funcs.get(at).expect("it ran").code.iter().flatten())
            .find(|d| d.op == op)
            .map(|d| d.pc)
            .expect("the field's instruction");
        let p = script_program(&src);
        p.attach_test_bodies_for_every_pc();
        super::stack_starts_here(2 << 20);
        QUICK.with(|c| c.set(None));
        ASK_AT.with(|c| c.set(Some((field, Ask::Quick, field + 1))));
        ASK_IN.with(|c| c.set(Some(at)));
        let mut i = interp();
        let out = Buf::default();
        i.out = Box::new(out.clone());
        let ran = run_script(&mut i, &p);
        ASK_AT.with(|c| c.set(None));
        ASK_IN.with(|c| c.set(None));
        assert!(ran.is_ok(), "{lines}");
        assert_eq!(out.text(), gives, "{lines}");
        let answer = QUICK.with(std::cell::Cell::take);
        assert_eq!(
            answer,
            Some(1),
            "{lines}: it is done where it was asked for"
        );
    }
}

#[test]
fn a_site_learns_the_place_of_its_field_in_a_shape() {
    use crate::shape::NONE;
    // `getfield` in `get` runs on maps of one shape: after the run the
    // site holds that shape and the field's place.
    let src = "pull get(m) {\n  snuff m.y\n}\nroll a = {x: 1, y: 2}\nroll t = 0\nfor i in 0..4 {\n  t += get({x: i, y: i * 2})\n}\n";
    let ast = crate::syntax::parse(src).expect("parses");
    let bytes = match crate::lower::module_bytes(&ast, "t.cig") {
        Ok(b) => b,
        Err(_) => panic!("does not lower"),
    };
    let p = match super::open(bytes) {
        Ok(p) => p,
        Err(e) => panic!("does not open: {}", e.message),
    };
    let shape = match run(&mut interp(), &p) {
        Ok(Value::Map(names)) => shape_of(&names.borrow().copied().into_inner(), "a"),
        _ => panic!("did not run"),
    };
    assert_ne!(shape, NONE);
    let get = p.funcs.get(1).expect("the function ran");
    let learned: Vec<u64> = get
        .code
        .iter()
        .flatten()
        .filter(|d| d.op == Op::GETFIELD)
        .map(|d| get.sites[d.pc as usize].get())
        .collect();
    assert_eq!(learned, vec![second_field(shape)]);
}

/// cig-script#243: a record of more fields than a row of entries holds
/// keeps its shape, and a site reads and writes its fields by their
/// place, up to the most keys a shape has; one field more and the map
/// is read by the field's name. Each made by a literal, by fields added
/// by name and by keys the script computes after a literal went first.
#[test]
fn a_record_past_a_row_keeps_its_shape_and_its_sites_learn() {
    use crate::shape::{MAX_KEYS, NONE};
    for n in [16, 17, 24, 25, MAX_KEYS, MAX_KEYS + 1] {
        let fields: Vec<String> = (0..n).map(|i| format!("f{i}: {i}")).collect();
        let last = n - 1;
        let by_name: Vec<String> = (0..n).map(|i| format!("b.f{i} = {i}")).collect();
        let src = format!(
            "pull get(m) {{\n  snuff m.f{last}\n}}\npull put(m, v) {{\n  m.f{last} = v\n}}\nroll a = {{{}}}\nroll b = {{}}\n{}\nroll c = {{}}\nfor i in 0..{n} {{\n  c[\"f${{i}}\"] = i\n}}\nroll t = 0\nfor i in 0..4 {{\n  for m in [a, b, c] {{\n    put(m, get(m) + 1)\n    t += get(m)\n  }}\n}}\nexhale t, a.f{last}, b.f{last}, c.f{last}, a == b, b == c, a.len()\n",
            fields.join(", "),
            by_name.join("\n"),
        );
        let printed = script_agrees_under_bodies(&src, 0);
        let want = last as i64 + 4;
        let total: i64 = (1..=4).map(|i| 3 * (last as i64 + i)).sum();
        assert_eq!(
            printed,
            format!("{total} {want} {want} {want} true true {n}\n")
        );
        let ast = crate::syntax::parse(&src).expect("parses");
        let bytes = match crate::lower::module_bytes(&ast, "t.cig") {
            Ok(b) => b,
            Err(_) => panic!("does not lower"),
        };
        let p = super::open(bytes).unwrap_or_else(|e| panic!("does not open: {}", e.message));
        let mut i = interp();
        i.out = Box::new(Buf::default());
        let globals = match run(&mut i, &p) {
            Ok(Value::Map(names)) => names.borrow().copied().into_inner(),
            _ => panic!("did not run"),
        };
        let shape = shape_of(&globals, "a");
        assert_eq!(shape != NONE, n <= MAX_KEYS, "{n} fields");
        assert_eq!(shape_of(&globals, "b"), shape, "{n} fields, by name");
        assert_eq!(
            shape_of(&globals, "c"),
            shape,
            "{n} fields, by computed keys"
        );
        // What the two sites hold after the run: the shape and the last
        // field's place, or nothing where the map has no shape.
        for (func, op) in [(1, Op::GETFIELD), (2, Op::SETFIELD)] {
            let f = p.funcs.get(func).expect("the function ran");
            let learned: Vec<u64> = f
                .code
                .iter()
                .flatten()
                .filter(|d| d.op == op)
                .map(|d| f.sites[d.pc as usize].get())
                .collect();
            // The field is the last one, so who writes it knows what to do with a map that
            // doesn't have it yet.
            let from = match op {
                Op::SETFIELD => crate::shape::before(shape) as u16,
                _ => 0,
            };
            let want = match shape {
                NONE => 0,
                shape => cig_native::layout::field_cell(shape, ENTRY * last as u16, from),
            };
            assert_eq!(learned, vec![want], "{n} fields");
        }
    }
}

/// cig-script#243: a field of a map past a row's size, which has no
/// shape and whose entries are a table, is read and written by its name
/// on every path as a row's is. One site meets such maps made three
/// ways and rows beside them.
#[test]
fn a_field_of_a_map_past_a_row_is_read_and_written_on_every_path() {
    let n = crate::shape::RECORD + 8;
    let fields: Vec<String> = (0..n).map(|i| format!("f{i}: {i}")).collect();
    let pairs: Vec<String> = (0..n).map(|i| format!("\\\"f{i}\\\": {i}")).collect();
    let src = format!(
        "pull get(m) {{\n  snuff m.f3 + m.f{last}\n}}\npull put(m, v) {{\n  m.f{last} = v\n  m.f3 = m.f3 + 1\n}}\nroll a = {{{lit}}}\nroll b = {{}}\nfor i in 0..{n} {{\n  b[\"f${{i}}\"] = i\n}}\nroll c = json.parse(\"{{{json}}}\")\nroll small = {{f3: 3, f{last}: {last}}}\nroll t = 0\nfor i in 0..4 {{\n  for m in [a, small, b, c] {{\n    put(m, get(m))\n    t = (t * 31 + get(m)) % 1000003\n  }}\n}}\nexhale t, a.f3, a.f{last}, b.f3, c.f{last}, small, a == b, b == c, a.len(), m_missing(a)\npull m_missing(m) {{\n  snuff m?.nope\n}}\n",
        last = n - 1,
        lit = fields.join(", "),
        json = pairs.join(", "),
    );
    let printed = script_agrees_under_bodies(&src, 0);
    assert!(
        printed.ends_with(&format!("true true {n} null\n")),
        "{printed}"
    );
    // None of the three has a shape, and each is a table.
    for name in ["a", "b", "c"] {
        let globals = globals_of(&src);
        assert_eq!(shape_of(&globals, name), crate::shape::NONE, "{name}");
    }
}

#[test]
fn a_record_written_after_many_other_literals_has_a_shape_and_its_site_learns() {
    use crate::shape::NONE;
    // More different first keys than a shape's children are walked for,
    // and more than the 64 the root once took, stand before the rules;
    // `id` is not among them. The rules still share a shape, the last of
    // the earlier literals has its own, and `getfield` in `weight`, which
    // reads each rule in a loop, holds the rules' shape and the place of
    // `w` after the run.
    let mut src = String::new();
    for n in 0..70 {
        src.push_str(&format!("stick m{n} = {{k{n}: {n}, tail: 0}}\n"));
    }
    src.push_str(
        "pull weight(rule) {\n  snuff rule.w\n}\nroll first = {id: \"a\", w: 1, re: \"x\"}\nstick rules = [first, {id: \"b\", w: 2, re: \"y\"}, {id: \"c\", w: 4, re: \"z\"}]\nroll t = 0\nfor turn in 0..5 {\n  for rule in rules {\n    t += weight(rule)\n  }\n}\nroll second = rules[1]\n",
    );
    let p = script_program(&src);
    let names = names_of(run(&mut interp(), &p));
    assert_eq!(names.get("t").map(Value::repr), Some("35".to_string()));
    let shape = shape_of(&names, "first");
    assert_ne!(shape, NONE);
    assert_eq!(shape_of(&names, "second"), shape);
    let last = shape_of(&names, "m69");
    assert_ne!(last, NONE);
    assert_ne!(last, shape);
    assert_ne!(last, shape_of(&names, "m68"));
    let keys = |shape: u32| -> Vec<String> {
        let keys = crate::shape::keys(shape);
        keys.iter().map(|k| k.to_string()).collect()
    };
    assert_eq!(keys(shape), ["id", "w", "re"]);
    assert_eq!(keys(last), ["k69", "tail"]);
    let weight = p.funcs.get(func_named(&p, "weight")).expect("weight ran");
    let learned: Vec<u64> = weight
        .code
        .iter()
        .flatten()
        .filter(|d| d.op == Op::GETFIELD)
        .map(|d| weight.sites[d.pc as usize].get())
        .collect();
    assert_eq!(learned, vec![second_field(shape)]);
}

#[test]
fn a_literal_keeps_its_shape_where_its_key_is_loaded_by_two_words() {
    use crate::shape::NONE;
    // 300 names at the top level: the registers a literal written after
    // them uses are past 255, so the `loadk` of each of its keys and the
    // `insertmap` after it are two words each. Its keys are still the
    // script's own: the rules share a shape, and a rule built field by
    // field from an empty map has it too. Three ways, each with a first
    // key of its own so that none follows a shape another made: a top
    // level the fast path runs, where the site that reads the rules
    // learns its cell; the same under a recording, which records the
    // rules' shape at that site; and a top level with a captured name,
    // whose `insertmap`s are the general path's.
    let mut names = String::new();
    for n in 0..300 {
        names.push_str(&format!("stick v{n} = {n}\n"));
    }
    let captures = "roll held = 0\npull bump() {\n  held += 1\n}\nbump()\n";
    let rules = "pull weight(rule) {\n  snuff rule.w\n}\nroll first = {ID: \"a\", w: 1, re: \"x\"}\nstick rules = [first, {ID: \"b\", w: 2, re: \"y\"}]\nroll t = 0\nfor turn in 0..5 {\n  for rule in rules {\n    t += weight(rule)\n  }\n}\nroll named = {}\nnamed.ID = \"c\"\nnamed.w = 3\nnamed.re = \"z\"\nroll computed = {}\ncomputed[\"I\" + \"D\"] = \"d\"\ncomputed[\"never\" + \"written\"] = 0\n";
    let ways = [(false, false), (false, true), (true, false)];
    for (way, (captured, recording)) in ways.into_iter().enumerate() {
        let id = format!("id{way}");
        let rules = rules
            .replace("ID", &id)
            .replace("\"I\" + \"D\"", &format!("\"id\" + \"{way}\""));
        let src = format!("{names}{}{rules}", if captured { captures } else { "" });
        let p = script_program(&src);
        // The keys' registers are past a byte: the literal's `loadk`s
        // are two words.
        let top = p.funcs.get(0).expect("the top level");
        assert_eq!(top.plain, !captured);
        let wide_loads = top.code.iter().flatten();
        assert!(wide_loads.filter(|d| d.op == Op::LOADK && d.wide).count() >= 6);
        let names = names_of(if recording {
            recorded(TestPlan::WHOLE, || run(&mut interp(), &p))
        } else {
            run(&mut interp(), &p)
        });
        assert_eq!(names.get("t").map(Value::repr), Some("15".to_string()));
        let shape = shape_of(&names, "first");
        assert_ne!(shape, NONE, "captured {captured}, recording {recording}");
        let keys = crate::shape::keys(shape);
        let keys: Vec<&str> = keys.iter().map(|k| &**k).collect();
        assert_eq!(keys, [id.as_str(), "w", "re"]);
        assert_eq!(shape_of(&names, "named"), shape);
        // A key the script computes makes no shape there either: it
        // follows the literal's as far as that leads.
        assert_eq!(shape_of(&names, "computed"), NONE);
        let weight = p.funcs.get(func_named(&p, "weight")).expect("weight ran");
        if recording {
            assert_eq!(
                seen_at(weight, &[Op::GETFIELD]),
                vec![Seen::Field {
                    shapes: [shape, NONE],
                    more: false
                }]
            );
        } else {
            let learned: Vec<u64> = weight
                .code
                .iter()
                .flatten()
                .filter(|d| d.op == Op::GETFIELD)
                .map(|d| weight.sites[d.pc as usize].get())
                .collect();
            assert_eq!(learned, vec![second_field(shape)]);
        }
    }
}

#[test]
fn a_literal_key_is_known_where_one_of_the_two_instructions_is_two_words() {
    use crate::shape::NONE;
    // The lowering writes a literal's key as `loadk` then `insertmap`,
    // and either may be two words without the other: the `insertmap`
    // where only its value's register is past 255, the `loadk` where
    // only its constant's number is past 65,535. Assembled by hand,
    // each with a key of its own so that none follows a shape another
    // made, run on the fast path and under a recording (the general
    // path): the map has the shape of that one key.
    let int = |a: u8, v: i16| Instr::asbx(Op::LOADINT, a, v);
    // R(300) = 7, R(1) = "key", `insertmap` R(0)[R(1)] = R(300).
    let wide_insert = |key: &str| {
        let mut f = main_fn(
            302,
            vec![
                abc(Op::NEWMAP, 0, 1, 0),
                wide_prefix(1, 0),
                int(44, 7),
                Instr::abx(Op::LOADK, 1, 0),
                wide_prefix(0, 1 << 8),
                abc(Op::INSERTMAP, 0, 1, 44),
                ret(0),
            ],
        );
        f.constants = vec![Constant::Str(key.to_string())];
        module(f)
    };
    // 65,537 constants, the key the last: its `loadk` is two words.
    let many = |key: &str| {
        let mut constants: Vec<Constant> = (0..1 << 16).map(Constant::Int).collect();
        constants.push(Constant::Str(key.to_string()));
        constants
    };
    let wide_load = |key: &str| {
        let mut f = main_fn(
            3,
            vec![
                abc(Op::NEWMAP, 0, 1, 0),
                int(2, 7),
                wide_prefix(0, 1),
                Instr::abx(Op::LOADK, 1, 0),
                abc(Op::INSERTMAP, 0, 1, 2),
                ret(0),
            ],
        );
        f.constants = many(key);
        module(f)
    };
    // The two-word `loadk` just before the `insertmap` writes another
    // register than the one the `insertmap` reads, which holds the same
    // constant from an earlier `loadk`: the key is not that `loadk`'s.
    let other_register = |key: &str| {
        let mut f = main_fn(
            4,
            vec![
                abc(Op::NEWMAP, 0, 1, 0),
                int(2, 7),
                wide_prefix(0, 1),
                Instr::abx(Op::LOADK, 1, 0),
                wide_prefix(0, 1),
                Instr::abx(Op::LOADK, 3, 0),
                abc(Op::INSERTMAP, 0, 1, 2),
                ret(0),
            ],
        );
        f.constants = many(key);
        module(f)
    };
    let made = |m: &Module, recording: bool| {
        let p = program(m);
        let r = if recording {
            recorded(TestPlan::WHOLE, || run(&mut interp(), &p))
        } else {
            run(&mut interp(), &p)
        };
        match r {
            Ok(Value::Map(map)) => {
                let map = map.borrow();
                assert_eq!(map.len(), 1);
                assert_eq!(
                    map.get_index(0).map(|(_, v)| v.repr()),
                    Some("7".to_string())
                );
                map.shape()
            }
            _ => panic!("no map came back"),
        }
    };
    for recording in [false, true] {
        let way = usize::from(recording);
        for (form, build) in [
            ("insert", &wide_insert as &dyn Fn(&str) -> Module),
            ("load", &wide_load),
        ] {
            let key = format!("two-words-{form}-{way}");
            let shape = made(&build(&key), recording);
            assert_ne!(shape, NONE, "{form}, recording {recording}");
            let keys = crate::shape::keys(shape);
            assert_eq!(
                keys.iter().map(|k| &**k).collect::<Vec<_>>(),
                [key.as_str()]
            );
        }
        let key = format!("two-words-other-{way}");
        assert_eq!(
            made(&other_register(&key), recording),
            NONE,
            "recording {recording}"
        );
    }
}

// ----- the fast loop's words -----

#[test]
fn a_word_gives_the_fast_loop_the_operands_the_decoded_instruction_has() {
    use super::{Operands, Word};
    use cig_bytecode::opcode::Fmt;
    // Every opcode, with operand bytes whose high bits and signs differ:
    // what an arm reads of the word is what it would read of the decoded
    // instruction, for the fields the opcode's format has.
    let mut seen = 0;
    for byte in 0..=255u8 {
        let Some(op) = Op::from_byte(byte) else {
            continue;
        };
        if op == Op::WIDE {
            continue;
        }
        seen += 1;
        for operands in [
            0x00_0000u32,
            0x01_0203,
            0x7f_80ff,
            0xff_7f80,
            0xff_ffff,
            0x80_ff7f,
        ] {
            let word = Instr {
                raw: u32::from(byte) | (operands << 8),
            };
            let d = cig_bytecode::decode(&[word], 0).expect("decodes");
            let w = Word::of(&d);
            // The loop would stop at what switches frames, and at nothing
            // else of a function with no cell: it reads none of those
            // four's operands, and one word stands for them.
            let switches = matches!(op, Op::CALL | Op::CALLF | Op::RET | Op::TAILCALL);
            let lines = super::Lines {
                words: &[w],
                code: &[Some(d)],
            };
            assert_eq!(lines.stop(0), switches, "{op:?}");
            if switches {
                assert_eq!(w, Word::LEFT, "{op:?}");
                continue;
            }
            assert_eq!(w.opcode(), op);
            if op == Op::NOP {
                // A `nop` reads nothing and its word holds nothing: a
                // count in a `nop` is the fast loop's own pair of
                // `steps`, never what a module wrote there.
                assert_eq!((Operands::a(w), Operands::pair(w)), (0, 0));
                assert_eq!(Operands::pair(&d), 0);
                continue;
            }
            assert_eq!(Operands::a(w), Operands::a(&d), "{op:?} A");
            assert_eq!(Operands::width(w), Operands::width(&d), "{op:?} width");
            match d.fmt {
                Fmt::ABC => {
                    assert_eq!(Operands::b(w), Operands::b(&d), "{op:?} B");
                    assert_eq!(Operands::c(w), Operands::c(&d), "{op:?} C");
                    assert_eq!(Operands::sc(w), Operands::sc(&d), "{op:?} signed C");
                }
                Fmt::ABx => assert_eq!(Operands::bx(w), Operands::bx(&d), "{op:?} Bx"),
                Fmt::AsBx => {
                    assert_eq!(Operands::bx(w), Operands::bx(&d), "{op:?} Bx");
                    assert_eq!(Operands::sbx(w), Operands::sbx(&d), "{op:?} sBx");
                }
            }
        }
    }
    assert!(seen > 50, "{seen} opcodes");
    // A two-word instruction has no word, at either of its pcs: the
    // loop is handed its decoded form.
    let pair = [wide_prefix(1, 0), abc(Op::MOV, 0, 1, 0), ret(0)];
    let (_, code) = cig_bytecode::decode_table(&pair).expect("decodes");
    let words = Word::table(&code, &[], &[]);
    assert_eq!(words, vec![Word::NONE, Word::NONE, Word::LEFT]);
}

#[test]
fn two_steps_in_a_row_are_counted_in_one_in_the_fast_loops_own_words() {
    // What each word counts and how many words the loop goes on by:
    // a `steps` its own, one word; a `nop` with a count a pair's, two.
    fn read(words: &[Word]) -> Vec<Option<(u64, usize)>> {
        words
            .iter()
            .map(|w| match w.opcode() {
                Op::STEPS => Some((u64::from(Operands::bx(*w)), 1)),
                Op::NOP if Operands::pair(*w) != 0 => Some((Operands::pair(*w), 2)),
                _ => None,
            })
            .collect()
    }
    let code = [
        steps(1, 1),
        steps(1, 1),
        abc(Op::MOV, 0, 1, 0),
        steps(0, 1),
        steps(1, 1),
        steps(2, 3),
        steps(2, 4),
        steps(2, 5),
        steps(3, 0),
        steps(3, 0),
        // A `nop` a module wrote with something in its operands: it
        // counts nothing, here or anywhere.
        abc(Op::NOP, 7, 9, 1),
        ret(0),
    ];
    let (_, code) = cig_bytecode::decode_table(&code).expect("decodes");
    // The function's words: every `steps` counts its own.
    assert_eq!(
        read(&Word::table(&code, &[], &[])),
        [
            Some((1, 1)),
            Some((1, 1)),
            None,
            Some((1, 1)),
            Some((1, 1)),
            Some((3, 1)),
            Some((4, 1)),
            Some((5, 1)),
            Some((0, 1)),
            Some((0, 1)),
            None,
            None
        ]
    );
    // The fast loop's own: a `steps` followed by one of the same
    // nesting is a pair, counted in one and two words long; the second
    // keeps its word for a jump that lands on it. Two of different
    // nestings are two instructions, and so are the last of a row and
    // two that count nothing.
    let paired = Word::paired(&code, &[], &[]);
    assert_eq!(
        read(&paired),
        [
            Some((2, 2)),
            Some((1, 1)),
            None,
            Some((1, 1)),
            Some((1, 1)),
            Some((7, 2)),
            Some((9, 2)),
            Some((5, 1)),
            Some((0, 1)),
            Some((0, 1)),
            None,
            None
        ]
    );
    // The pair has its `steps`' nesting; the module's `nop` has no
    // operand left in either table.
    assert_eq!(
        (Operands::a(paired[0]), Operands::a(paired[5])),
        (1, 2),
        "the nesting of a pair"
    );
    for words in [&paired, &Word::table(&code, &[], &[])] {
        assert_eq!(words[10].opcode(), Op::NOP);
        assert_eq!((Operands::a(words[10]), Operands::pair(words[10])), (0, 0));
    }
    // The decoded instruction is the function's own: a `nop` of it is
    // never a pair, whatever its word holds.
    let nop = code[10].as_ref().expect("an instruction");
    assert_eq!(Operands::pair(nop), 0);

    // A pair whose steps do not fit a count stays two instructions.
    let code = [steps(0, 0xffff), steps(0, 1), steps(0, 0xfffe), ret(0)];
    let (_, code) = cig_bytecode::decode_table(&code).expect("decodes");
    assert_eq!(
        read(&Word::paired(&code, &[], &[])),
        [
            Some((0xffff, 1)),
            Some((0xffff, 2)),
            Some((0xfffe, 1)),
            None
        ]
    );
}

#[test]
fn a_pair_of_steps_ends_a_budget_where_two_steps_end_it() {
    // A loop in a function: its first statement's `steps` follows the
    // loop's own at every turn, and the fast loop counts the two at
    // once. Under every budget from one step to past the run's end the
    // run stops where the tree-walker stops, having printed what it
    // printed: a pair that would pass the budget is left to the
    // general path, which runs its two instructions one at a time.
    let src = "pull sum(n) {\n  roll s = 0\n  for i in 0..n {\n    s = s + i\n    if s > 4 {\n      s = s - 1\n    }\n  }\n  roll k = 0\n  while k < 3 {\n    k = k + 1\n  }\n  snuff s + k\n}\nexhale sum(6)\nexhale sum(2)\n";
    // The lowering does write the pairs this is about.
    let ast = crate::syntax::parse(src).expect("parses");
    let Ok(bytes) = crate::lower::module_bytes(&ast, "t.cig") else {
        panic!("{src}: does not lower");
    };
    let Ok(p) = super::open(bytes) else {
        panic!("{src}: does not open");
    };
    let mut i = interp();
    i.out = Box::new(Buf::default());
    run_script(&mut i, &p).expect("runs");
    let pairs: usize = (0..p.heads.len())
        .filter_map(|f| p.funcs.get(f))
        .map(|proto| {
            proto
                .paired
                .iter()
                .filter(|w| w.opcode() == Op::NOP && Operands::pair(**w) != 0)
                .count()
        })
        .sum();
    assert!(
        pairs >= 2,
        "{pairs} pairs of `steps` in the loaded functions"
    );

    let unbounded = walked(src, 0);
    assert_eq!(unbounded.0, "15\n4\n");
    let mut budget = 1;
    loop {
        script_agrees_under_bodies(src, budget);
        if walked(src, budget) == unbounded {
            break;
        }
        budget += 1;
        assert!(budget < 2000, "the run does not end");
    }
    assert!(budget > 40, "the run ended under {budget} steps");
}

// ----- a call and a return between two runs of the fast loop -----

#[test]
fn a_call_and_a_return_between_functions_without_cells_stay_out_of_the_general_path() {
    // Three calls of `f` from a top level that makes no cell: each call
    // and each return switches frames beside the fast loop. The return
    // of the top level itself leaves the VM, which is the general
    // path's.
    let mut f = main_fn(
        3,
        vec![
            Instr::abx(Op::CLOSURE, 0, 0),
            abc(Op::MOV, 1, 0, 0),
            Instr::asbx(Op::LOADINT, 2, 5),
            abc(Op::CALL, 1, 1, 0),
            abc(Op::MOV, 1, 0, 0),
            Instr::asbx(Op::LOADINT, 2, 6),
            abc(Op::CALL, 1, 1, 0),
            abc(Op::MOV, 1, 0, 0),
            Instr::asbx(Op::LOADINT, 2, 7),
            abc(Op::CALL, 1, 1, 0),
            ret(1),
        ],
    );
    f.children = vec![child_fn("f", 1, 1, vec![ret(0)])];
    let m = module(f);
    let before = quick();
    assert_eq!(run(&mut interp(), &program(&m)).expect("ran").repr(), "7");
    let after = quick();
    assert_eq!((after.0 - before.0, after.1 - before.1), (3, 3));
    // Left to the general path, the run is the same and none is counted.
    let before = quick();
    let r = no_quick(|| run(&mut interp(), &program(&m)));
    assert_eq!(r.expect("ran").repr(), "7");
    assert_eq!(quick(), before);
}

#[test]
fn a_recursion_makes_its_calls_beside_the_fast_loop_up_to_the_depth_the_general_path_refuses() {
    // Thirty levels down and back: every call and every return but the
    // top level's own.
    let before = quick();
    assert_eq!(
        run(&mut interp(), &program(&recursion_module(false, 30)))
            .expect("ran")
            .repr(),
        "30"
    );
    let after = quick();
    assert_eq!((after.0 - before.0, after.1 - before.1), (31, 31));
    // Past the depth: the call the limit refuses is the general path's,
    // which raises what it always raised, where it raised it, and every
    // call counted is given back.
    let m = recursion_module(false, 5000);
    let before = quick();
    let mut i = interp();
    let e = run(&mut i, &program(&m)).err().expect("E506");
    assert_eq!(i.call_depth_for_tests(), 0);
    assert!(quick().0 - before.0 >= 3999, "{:?}", quick());
    let mut i = interp();
    let general = no_quick(|| run(&mut i, &program(&m))).err().expect("E506");
    assert_eq!(i.call_depth_for_tests(), 0);
    assert_eq!(
        (e.code, &e.message, e.line, e.col),
        (general.code, &general.message, general.line, general.col)
    );
    assert_eq!(e.code, "E506");
}

#[test]
fn a_function_without_a_body_is_called_beside_the_fast_loop_in_a_program_that_has_bodies() {
    // The top level alone has a body. Its one call is carried under
    // it, and the thirty levels of the recursion below are calls from a
    // function that is bytecode alone to itself: each of them, and each
    // return, switches frames beside the fast loop, as in a program
    // with no body at all, and no body is entered for any.
    let m = recursion_module(false, 30);
    super::stack_starts_here(2 << 20);
    let p = program(&m);
    p.attach_test_bodies_to(&[0]);
    let (q, e, c) = (quick(), entered(), carried());
    assert_eq!(run(&mut interp(), &p).expect("ran").repr(), "30");
    let after = quick();
    assert_eq!((entered() - e, carried() - c), (1, 1));
    assert_eq!((after.0 - q.0, after.1 - q.1), (31, 31));
    // The recursion's function alone has a body: the section says so
    // of every frame of it that comes on top, and the driver enters
    // the body, once a frame. The top level's call is made beside the
    // fast loop and the thirty below it are carried under a body, each
    // made the same way. The tests' body has `run` take its frame up to
    // the `ret`, which the fast loop makes beside a body as well.
    let p = program(&m);
    p.attach_test_bodies_to(&[1]);
    let (q, e, c) = (quick(), entered(), carried());
    assert_eq!(run(&mut interp(), &p).expect("ran").repr(), "30");
    let after = quick();
    assert_eq!((entered() - e, carried() - c), (31, 30));
    assert_eq!((after.0 - q.0, after.1 - q.1), (31, 31));
}

#[test]
fn a_recursion_deeper_than_the_register_window_runs_the_same() {
    // Sixty frames of twelve registers each: past the registers the
    // fast loop holds from a frame's base, so the stack grows on the
    // way down, and a callee's registers are not always there yet when
    // its call is reached (the general path grows the stack and makes
    // that call).
    let src = "pull deep(n) {\n  if n == 0 {\n    snuff 0\n  }\n  stick a = n + 1\n  stick b = a + n\n  stick c = b + a\n  stick d = c - n\n  stick e = d + 2\n  stick f = e + a\n  stick g = f - b\n  stick h = g + c\n  snuff deep(n - 1) + (a + b + c + d + e + f + g + h) % 7\n}\nexhale deep(60)\npull wide(a, b, c, d) {\n  if a == 0 {\n    snuff b + c + d\n  }\n  snuff wide(a - 1, b + 1, c + 2, d + 3)\n}\nexhale wide(50, 0, 0, 0)\n";
    // The tree-walker the runs are held to nests a good many of its own
    // frames a call, more than a test's thread has stack for at this
    // depth in a build that optimises nothing.
    let printed = std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || script_agrees_under_bodies(src, 0))
        .expect("a thread")
        .join()
        .expect("the runs agree");
    assert_eq!(printed, "182\n300\n");
}

#[test]
fn a_call_is_not_carried_where_the_stack_has_no_room() {
    let m = recursion_module(false, 30);
    let p = program_with_test_bodies(&m);
    // Room for bodies when the run starts, and none said to be left
    // from the first call on: the top level's body is entered, and
    // nothing under it.
    let c = carried();
    assert_eq!(run(&mut interp(), &p).expect("ran").repr(), "30");
    assert!(carried() - c >= 30, "carried {}", carried() - c);
    super::stack_starts_here(0);
    let c = carried();
    let r = run(&mut interp(), &p);
    super::stack_starts_here(2 << 20);
    assert_eq!(r.expect("ran").repr(), "30");
    assert_eq!(carried(), c, "a call was carried with no room");
}

/// What `src` prints and how it ends on the tree-walker, with `budget`
/// steps (0 for no budget).
fn walked(src: &str, budget: u64) -> (String, String) {
    let ast = crate::syntax::parse(src).expect("parses");
    let report = crate::check::check(&ast, &[]);
    assert!(report.ok(), "{src}: {:?}", report.errors);
    let buf = Buf::default();
    let mut w = interp();
    w.set_max_steps(budget);
    w.out = Box::new(buf.clone());
    let r = w.run_program(&ast).err();
    (buf.text(), ending(r, w.exit_requested))
}

/// `src` as the lowering makes it, run on the VM bare and through the
/// driver in each of the tests' styles: every run prints what the
/// tree-walker prints and ends as it ends, and gives back the depth and
/// the loop nesting it took. What was printed.
fn script_agrees_under_bodies(src: &str, budget: u64) -> String {
    let want = walked(src, budget);
    let ast = crate::syntax::parse(src).expect("parses");
    let bytes = match crate::lower::module_bytes(&ast, "t.cig") {
        Ok(b) => b,
        Err(_) => panic!("{src}: does not lower"),
    };
    let run_one = |p: &Rc<Program>| {
        let buf = Buf::default();
        let mut i = interp();
        i.set_max_steps(budget);
        i.out = Box::new(buf.clone());
        let r = run_script(&mut i, p).err();
        assert_eq!(i.loop_depth, 0, "{src}: the loop depth is given back");
        assert_eq!(
            i.call_depth_for_tests(),
            0,
            "{src}: the depth is given back"
        );
        (buf.text(), ending(r, i.exit_requested))
    };
    let open = |bytes: &[u8]| match super::open(bytes.to_vec()) {
        Ok(p) => p,
        Err(e) => panic!("{src}: does not open: {}", e.message),
    };
    assert_eq!(run_one(&open(&bytes)), want, "{src}: with no body");
    assert_eq!(
        no_quick(|| run_one(&open(&bytes))),
        want,
        "{src}: with no body, every call and return on the general path"
    );
    for (plan, name) in [
        (TestPlan::WHOLE, "a recording of the whole run"),
        (TestPlan::SHORT, "short recordings"),
    ] {
        assert_eq!(
            recorded(plan, || run_one(&open(&bytes))),
            want,
            "{src}: with no body, {name}"
        );
    }
    for style in styles() {
        let got = in_style(style, || {
            super::stack_starts_here(2 << 20);
            let p = open(&bytes);
            p.attach_test_bodies_for_every_pc();
            run_one(&p)
        });
        assert_eq!(got, want, "{src}: {} (budget {budget})", style.0);
    }
    // A run that begins on the tree-walker and starts over here (decision
    // 0016), wherever that finds it, or goes on there where it may not.
    for at in [1, 2, 7, 40] {
        let got = walked_until(src, budget, at).0;
        assert_eq!(got, want, "{src}: looking at step {at} (budget {budget})");
    }
    // Native code that comes while the script runs (decision 0015): at that
    // stop the frames go over to the machine that enters it, wherever that
    // is: in a callee, a loop, a `try`, a builtin's callback. And another
    // build after it.
    for (at, every) in [(&[1][..], 1), (&[2], 1), (&[5, 6], 1), (&[1, 3], 3)] {
        for style in styles().filter(|style| style.3.is_none()) {
            let got = coming(at, every, || {
                in_style(style, || {
                    super::stack_starts_here(2 << 20);
                    run_one(&open(&bytes))
                })
            });
            assert_eq!(
                got, want,
                "{src}: {} from sample {at:?} on, one each {every} steps (budget {budget})",
                style.0
            );
        }
    }
    // A run that tries its functions (decision 0017): one after the other has
    // its native code, its bytecode and its native code again, in turns of so
    // many steps, from wherever the run is.
    // Or all of it is off and on again (decision 0012).
    for (turn, every, whole) in [(1, 1, false), (3, 2, false), (1, 1, true), (3, 2, true)] {
        let in_turns = |turn, paces, every, f: &mut dyn FnMut() -> (String, String)| match whole {
            true => all_in_turns(turn, paces, every, f),
            false => in_turns(turn, paces, every, f),
        };
        for style in styles().filter(|style| style.3.is_none()) {
            let got = in_turns(turn, (10, 10), every, &mut || {
                in_style(style, || {
                    super::stack_starts_here(2 << 20);
                    let p = open(&bytes);
                    p.attach_test_bodies_for_every_pc();
                    run_one(&p)
                })
            });
            assert_eq!(
                got, want,
                "{src}: {} in turns of {turn} steps (all: {whole}), a stop each {every} (budget {budget})",
                style.0
            );
        }
    }
    want.0
}

/// `f` with every run this thread starts trying its functions in turns of
/// `turn` steps, a stop each `every` steps, by a clock on which a step takes
/// `paces.0` with a function's native code and `paces.1` without it.
fn in_turns<T>(turn: u32, paces: (u64, u64), every: u64, f: impl FnOnce() -> T) -> T {
    super::trying::tests::trying(turn, paces, || sampled(TestSampling::every(every, 3), f).0)
}

/// [`in_turns`], with all of the native code off and on again in each run.
fn all_in_turns<T>(turn: u32, paces: (u64, u64), every: u64, f: impl FnOnce() -> T) -> T {
    super::trying::tests::trying_the_whole(turn, paces, || {
        sampled(TestSampling::every(every, 3), f).0
    })
}

/// `src` begun on the tree-walker, which looks at its step `at` whether to
/// start over on the VM, as `cig run` has a long script's first run do: what
/// it prints and how it ends, and whether it started over.
fn walked_until(src: &str, budget: u64, at: u64) -> ((String, String), bool) {
    let ast = crate::syntax::parse(src).expect("parses");
    assert!(crate::check::check(&ast, &[]).ok(), "{src}");
    let buf = Buf::default();
    let mut i = interp();
    i.set_max_steps(budget);
    i.out = Box::new(buf.clone());
    i.looks_at(at);
    let mut r = i.run_program(&ast);
    let over = i.starts_over();
    if over {
        i.start_over();
        let bytes = crate::lower::module_bytes(&ast, "t.cig")
            .unwrap_or_else(|_| panic!("{src}: does not lower"));
        let p = super::open(bytes).unwrap_or_else(|e| panic!("{src}: {}", e.message));
        r = run_script(&mut i, &p);
    }
    let all = i.printed_it_all();
    assert!(all.is_ok(), "{src}: it printed less than it had");
    assert_eq!((i.loop_depth, i.call_depth_for_tests()), (0, 0), "{src}");
    ((buf.text(), ending(r.err(), i.exit_requested)), over)
}

/// `f` with every run this thread starts given a build of native code at each
/// of the samples `at`, one sample each `every` steps: a body for every
/// function.
fn coming<T>(at: &[u64], every: u64, f: impl FnOnce() -> T) -> T {
    coming_with(&[], at, every, f)
}

/// [`coming`], with a body for the functions `with` names alone.
fn coming_with<T>(with: &[usize], at: &[u64], every: u64, f: impl FnOnce() -> T) -> T {
    use super::asking::{Comes, COMES};
    let comes = Comes {
        at: at.to_vec(),
        with: with.to_vec(),
        tries: None,
    };
    COMES.with(|c| *c.borrow_mut() = comes);
    let (out, _) = sampled(TestSampling::every(every, 3), f);
    COMES.with(|c| *c.borrow_mut() = Comes::default());
    out
}

/// Scripts whose calls matter: in loops, nested, recursive, through
/// closures and builtins' callbacks, and raising where a caller, the
/// callee itself or nobody catches.
const CALL_SCRIPTS: [(&str, &str); 9] = [
    (
        "pull f(x) {\n  snuff x + 1\n}\nroll t = 0\nfor i in 0..5 {\n  t += f(i)\n}\nexhale t\n",
        "15\n",
    ),
    (
        "pull fib(n) {\n  if n < 2 {\n    snuff n\n  }\n  snuff fib(n - 1) + fib(n - 2)\n}\nexhale fib(12)\n",
        "144\n",
    ),
    (
        "pull f(x) {\n  snuff 10 / x\n}\nroll got = 0\ntry {\n  got = f(0)\n} ashtray e {\n  exhale \"caught\"\n}\nexhale got\nexhale f(5)\n",
        "caught\n0\n2\n",
    ),
    (
        "pull f(x) {\n  try {\n    snuff 10 / x\n  } ashtray e {\n    snuff -1\n  }\n}\nexhale f(0), f(2)\n",
        "-1 5\n",
    ),
    (
        "pull g(x) {\n  snuff 10 / x\n}\npull f(x) {\n  try {\n    snuff g(x)\n  } finally {\n    exhale \"f done\"\n  }\n}\ntry {\n  exhale f(2)\n  exhale f(0)\n} ashtray e {\n  exhale \"top\"\n}\n",
        "f done\n5\nf done\ntop\n",
    ),
    (
        "pull g(x) {\n  snuff 10 / x\n}\npull f(x) {\n  snuff g(x) + 1\n}\nexhale f(5)\nexhale f(0)\nexhale \"not reached\"\n",
        "3\n",
    ),
    (
        "pull counter(start) {\n  roll n = start\n  snuff pack() => n + 1\n}\nroll total = 0\nfor i in 0..6 {\n  stick f = counter(i)\n  total += f()\n}\nexhale total\n",
        "21\n",
    ),
    (
        "pull dbl(x) {\n  snuff x * 2\n}\nexhale [1, 2, 3].map(dbl)\nexhale [1, 2, 3].map(pack(x) => dbl(x) + 1)\n",
        "[2, 4, 6]\n[3, 5, 7]\n",
    ),
    (
        "pull even(n) {\n  if n == 0 {\n    snuff true\n  }\n  snuff odd(n - 1)\n}\npull odd(n) {\n  if n == 0 {\n    snuff false\n  }\n  snuff even(n - 1)\n}\nroll hits = 0\nfor i in 0..7 {\n  if even(i) {\n    hits += 1\n  }\n}\nexhale hits\n",
        "4\n",
    ),
];

#[test]
fn scripts_that_call_run_the_same_with_their_calls_carried_under_bodies() {
    for (src, printed) in CALL_SCRIPTS {
        assert_eq!(script_agrees_under_bodies(src, 0), printed, "{src}");
    }
}

#[test]
fn the_step_budget_ends_a_carried_call_at_the_same_step() {
    // Every budget from one step to past the run's end: wherever the
    // budget ends (in a caller, in a callee two calls down, in a catch),
    // each run stops with what the tree-walker printed and its error.
    for (src, _) in CALL_SCRIPTS {
        // A smaller recursion: every budget of it is a run.
        let src = src.replace("fib(12)", "fib(6)");
        let unbounded = walked(&src, 0);
        let mut whole = false;
        for budget in 1..400 {
            script_agrees_under_bodies(&src, budget);
            if walked(&src, budget) == unbounded {
                whole = true;
                break;
            }
        }
        assert!(whole, "{src}: 400 steps were not enough to finish");
    }
}

// ----- what machine code has the runtime do for it: push, copy, clear -----

/// `m`'s top level with the tests' body asking its host for `ask` at
/// `pc` and going on at `next` when the host did it.
fn asked(m: &Module, pc: u32, ask: super::native::Ask, next: u32) -> Result<Value, Diagnostic> {
    super::native::ASK_AT.with(|c| c.set(Some((pc, ask, next))));
    let r = run(&mut interp(), &program_with_test_bodies(m));
    super::native::ASK_AT.with(|c| c.set(None));
    r
}

#[test]
fn the_hosts_push_is_the_lists_own_push() {
    use super::native::Ask;
    // `xs = []; v = 7; t = xs; t.push(v); return [xs, t]`, the receiver
    // moved to the call's register first, as the lowering has it.
    let mut f = main_fn(
        5,
        vec![
            abc(Op::NEWLIST, 0, 0, 0),
            Instr::asbx(Op::LOADINT, 2, 7),
            abc(Op::MOV, 1, 0, 0),
            abc(Op::CALLM, 1, 0, 1),
            abc(Op::NEWLIST, 3, 0, 0),
            abc(Op::APPENDLIST, 3, 0, 0),
            abc(Op::APPENDLIST, 3, 1, 0),
            ret(3),
        ],
    );
    f.constants = vec![Constant::Str("push".to_string())];
    let m = module(f);
    let want = exec(&m).expect("ran").repr();
    assert_eq!(want, "[[7], [7]]");
    // The host makes the push in place of the `callm`: the same list
    // in both registers, with the value at its end.
    let got = asked(&m, 3, Ask::Push(1, 2, 1), 4).expect("ran");
    assert_eq!(got.repr(), want);
    // And in place of the `mov` and the `callm` together, reading the
    // list from where it was moved from.
    let got = asked(&m, 2, Ask::Push(0, 2, 1), 4).expect("ran");
    assert_eq!(got.repr(), want);
    // A register that holds no list is not the host's: the interpreter
    // runs the call, and raises what it raises.
    let mut f = main_fn(
        3,
        vec![
            Instr::asbx(Op::LOADINT, 1, 3),
            Instr::asbx(Op::LOADINT, 2, 7),
            abc(Op::CALLM, 1, 0, 1),
            ret(1),
        ],
    );
    f.constants = vec![Constant::Str("push".to_string())];
    let m = module(f);
    let bare = run(&mut interp(), &program(&m))
        .err()
        .expect("an int has no push");
    let e = asked(&m, 2, Ask::Push(1, 2, 1), 3)
        .err()
        .expect("the interpreter's error");
    assert_eq!(said(&e), said(&bare));
    assert_eq!(e.code, "E404");
}

/// What the host adds to a list is moved out of its register, shared with it, or
/// a constant; and the list stays where it is when nobody reads what the call
/// gives. Where it cannot, nothing is changed.
#[test]
fn the_host_pushes_from_where_the_value_is() {
    use super::native::Ask;
    use cig_native::layout::{PUSH_CONSTANT, PUSH_NOWHERE, PUSH_SHARED};
    // `xs = []; s = "a"; n = 5; <the host>; return [xs, s, n]`.
    let mut f = main_fn(
        4,
        vec![
            abc(Op::NEWLIST, 0, 0, 0),
            Instr::abx(Op::LOADK, 1, 0),
            Instr::asbx(Op::LOADINT, 2, 5),
            abc(Op::NOP, 0, 0, 0),
            abc(Op::NEWLIST, 3, 0, 0),
            abc(Op::APPENDLIST, 3, 0, 0),
            abc(Op::APPENDLIST, 3, 1, 0),
            abc(Op::APPENDLIST, 3, 2, 0),
            ret(3),
        ],
    );
    f.constants = ["a", "b"].map(|s| Constant::Str(s.to_string())).to_vec();
    let m = module(f);
    let (shared, constant) = (1 | PUSH_SHARED, 1 | PUSH_CONSTANT);
    // Past every frame there is room for.
    const FAR: u32 = 1 << 24;
    for (list, value, dst, want) in [
        (0, 1, 2, r#"[["a"], null, ["a"]]"#),
        (0, 1, 0, r#"[["a"], null, 5]"#),
        (0, 1, PUSH_NOWHERE, r#"[["a"], null, 5]"#),
        (0, shared, PUSH_NOWHERE, r#"[["a"], "a", 5]"#),
        (0, constant, PUSH_NOWHERE, r#"[["b"], "a", 5]"#),
        (0, constant, 1, r#"[["b"], ["b"], 5]"#),
        // No list, no such register, no such constant.
        (2, 1, PUSH_NOWHERE, r#"[[], "a", 5]"#),
        (0, 1, FAR, r#"[[], "a", 5]"#),
        (0, FAR, PUSH_NOWHERE, r#"[[], "a", 5]"#),
        (0, FAR | PUSH_SHARED, PUSH_NOWHERE, r#"[[], "a", 5]"#),
        (0, 2 | PUSH_CONSTANT, PUSH_NOWHERE, r#"[[], "a", 5]"#),
        // A list into itself: its register is not there to move from.
        (0, 0, PUSH_NOWHERE, r#"[[], "a", 5]"#),
    ] {
        let got = asked(&m, 3, Ask::Push(list, value, dst), 4).expect("ran");
        assert_eq!(got.repr(), want, "{list} {value:#x} {dst}");
    }
}

/// A register that carries a cell is read and written through it, so a push
/// that names one is the interpreter's: the list's, the value's, or the one the
/// list goes to. A constant's number names no register.
#[test]
fn the_host_makes_no_push_through_a_cell() {
    use super::native::Ask;
    use cig_native::layout::{PUSH_CONSTANT, PUSH_NOWHERE, PUSH_SHARED};
    let refused = r#"[[], "a", 5]"#;
    for (boxed, value, dst, want) in [
        (0, 1, PUSH_NOWHERE, refused),
        (0, 1 | PUSH_CONSTANT, PUSH_NOWHERE, refused),
        (1, 1, PUSH_NOWHERE, refused),
        (1, 1 | PUSH_SHARED, PUSH_NOWHERE, refused),
        (1, 1 | PUSH_CONSTANT, PUSH_NOWHERE, r#"[["b"], "a", 5]"#),
        (2, 1, 2, refused),
        (2, 1, PUSH_NOWHERE, r#"[["a"], null, 5]"#),
    ] {
        // `xs = []; s = "a"; n = 5`, one of them in a cell; <the host>;
        // `return [xs, s, n]`.
        let mut f = main_fn(
            4,
            vec![
                abc(Op::NEWLIST, 0, 0, 0),
                Instr::abx(Op::LOADK, 1, 0),
                Instr::asbx(Op::LOADINT, 2, 5),
                abc(Op::CELLNEW, boxed, 0, 0),
                abc(Op::NOP, 0, 0, 0),
                abc(Op::NEWLIST, 3, 0, 0),
                abc(Op::APPENDLIST, 3, 0, 0),
                abc(Op::APPENDLIST, 3, 1, 0),
                abc(Op::APPENDLIST, 3, 2, 0),
                ret(3),
            ],
        );
        f.constants = ["a", "b"].map(|s| Constant::Str(s.to_string())).to_vec();
        let m = module(f);
        assert_eq!(exec(&m).expect("ran").repr(), refused, "{boxed}");
        let got = asked(&m, 4, Ask::Push(0, value, dst), 5).expect("ran");
        assert_eq!(got.repr(), want, "{boxed} {value:#x} {dst}");
    }
}

#[test]
fn the_hosts_copy_and_clear_share_and_free_what_machine_code_may_not() {
    use super::native::Ask;
    // `xs = [1]; ys = xs; return ys`: the host makes the move.
    let f = main_fn(
        3,
        vec![
            abc(Op::NEWLIST, 0, 0, 0),
            Instr::asbx(Op::LOADINT, 2, 1),
            abc(Op::APPENDLIST, 0, 2, 0),
            abc(Op::MOV, 1, 0, 0),
            ret(1),
        ],
    );
    let m = module(f);
    let want = exec(&m).expect("ran").repr();
    assert_eq!(want, "[1]");
    assert_eq!(asked(&m, 3, Ask::Copy(1, 0), 4).expect("ran").repr(), want);
    // Over a register that holds a list, too: what it held is freed.
    assert_eq!(
        asked(&m, 3, Ask::Copy(0, 2), 4).expect("ran").repr(),
        "null"
    );
    // `clear`: the register holds null after it, whatever it held.
    assert_eq!(asked(&m, 4, Ask::Clear(1), 4).expect("ran").repr(), "null");
    assert_eq!(asked(&m, 3, Ask::Clear(0), 3).expect("ran").repr(), "null");
    // A register that carries a cell is the interpreter's: the host
    // does nothing, and the run is the bytecode's.
    let f = main_fn(
        2,
        vec![
            Instr::asbx(Op::LOADINT, 0, 4),
            abc(Op::CELLNEW, 0, 0, 0),
            Instr::asbx(Op::LOADINT, 0, 6),
            abc(Op::MOV, 1, 0, 0),
            ret(1),
        ],
    );
    let m = module(f);
    assert_eq!(exec(&m).expect("ran").repr(), "6");
    assert_eq!(asked(&m, 3, Ask::Copy(1, 0), 4).expect("ran").repr(), "6");
    assert_eq!(asked(&m, 4, Ask::Clear(0), 4).expect("ran").repr(), "6");
    assert_eq!(
        asked(&m, 3, Ask::Push(0, 1, 1), 4).expect("ran").repr(),
        "6"
    );
}

#[test]
fn a_defect_a_body_reports_stops_the_run_with_an_internal_error() {
    let m = for_module(1);
    let p = program_with_test_bodies(&m);
    super::native::DEFECT.with(|d| d.set(Some(2)));
    let (out, r) = vm_run_bare(&p, vec![Value::Int(0), Value::Int(3)]);
    let Err(e) = r else {
        panic!("a defect is an error of the run");
    };
    assert_eq!(out, "", "nothing ran");
    assert!(
        e.message.contains("fn0") && e.message.contains("pc 2"),
        "{}",
        e.message
    );
    assert_eq!(e.kind, crate::diagnostics::Kind::Internal, "{:?}", e.kind);
}

/// A copy of `v` that shares no list and no map with it, all the way
/// down. A list or a map met again (a value that holds itself, or one
/// held twice) is the copy made the first time, so the copy has the
/// shape of the original.
fn fresh(v: &Value) -> Value {
    fn copy(v: &Value, made: &mut Vec<(usize, Value)>) -> Value {
        let known = |made: &Vec<(usize, Value)>, at: usize| {
            made.iter().find(|(p, _)| *p == at).map(|(_, c)| c.clone())
        };
        match v {
            Value::List(l) => {
                let at = List::address(l);
                if let Some(c) = known(made, at) {
                    return c;
                }
                let out = Value::list(Vec::new());
                made.push((at, out.clone()));
                let parts: Vec<Value> = l.borrow().iter().map(|x| copy(x, made)).collect();
                if let Value::List(o) = &out {
                    o.borrow_mut().put(parts);
                }
                out
            }
            Value::Map(m) => {
                let at = Map::address(m);
                if let Some(c) = known(made, at) {
                    return c;
                }
                let out = Value::map(Default::default());
                made.push((at, out.clone()));
                let parts: Vec<(Text, Value)> = m
                    .borrow()
                    .iter()
                    .map(|(k, x)| (k.clone(), copy(x, made)))
                    .collect();
                if let Value::Map(o) = &out {
                    o.borrow_mut().extend(parts);
                }
                out
            }
            other => other.clone(),
        }
    }
    copy(v, &mut Vec::new())
}

/// Two runs of one program give the same result: either both `Err` with
/// the same code, message, kind, hint and position, or both `Ok` with
/// equal values.
fn assert_results_agree(a: &Result<Value, Diagnostic>, b: &Result<Value, Diagnostic>) {
    match (a, b) {
        (Ok(av), Ok(bv)) => assert!(
            same(av, bv, &mut Vec::new()),
            "bare and driven runs gave different values ({} and {})",
            av.type_name(),
            bv.type_name()
        ),
        (Err(ae), Err(be)) => assert_eq!(
            (&ae.code, ae.kind, &ae.message, &ae.hint, ae.span),
            (&be.code, be.kind, &be.message, &be.hint, be.span),
            "bare and driven runs raised different errors"
        ),
        (Ok(v), Err(e)) => panic!(
            "bare ran to {} and driven raised {} {}",
            v.type_name(),
            e.code,
            e.message
        ),
        (Err(e), Ok(v)) => panic!(
            "bare raised {} {} and driven ran to {}",
            e.code,
            e.message,
            v.type_name()
        ),
    }
}

/// Two values of two runs are the same value: a float by its bits (a
/// NaN is itself here), a list or a map part by part, and a function,
/// which is only ever equal to itself, by what it prints as. A pair of
/// lists or maps already being compared further up counts as the same,
/// so a value that holds itself (`r.push(r)`) ends the walk.
fn same(x: &Value, y: &Value, seen: &mut Vec<(usize, usize)>) -> bool {
    let mut again = |a: usize, b: usize| {
        let hit = seen.contains(&(a, b));
        if !hit {
            seen.push((a, b));
        }
        hit
    };
    match (x, y) {
        (Value::Float(p), Value::Float(q)) => p.get().to_bits() == q.get().to_bits(),
        (Value::List(p), Value::List(q)) => {
            if again(List::address(p), List::address(q)) {
                return true;
            }
            let (p, q) = (p.borrow(), q.borrow());
            p.len() == q.len() && p.iter().zip(q.iter()).all(|(a, b)| same(a, b, seen))
        }
        (Value::Map(p), Value::Map(q)) => {
            if again(Map::address(p), Map::address(q)) {
                return true;
            }
            let (p, q) = (p.borrow(), q.borrow());
            p.len() == q.len()
                && p.iter()
                    .zip(q.iter())
                    .all(|((k, a), (l, b))| k == l && same(a, b, seen))
        }
        (
            Value::Func(_) | Value::Builtin(_) | Value::Module(_) | Value::Chain(_),
            Value::Func(_) | Value::Builtin(_) | Value::Module(_) | Value::Chain(_),
        ) => x.repr() == y.repr(),
        _ => x.equals(y),
    }
}

fn ok(m: &Module) -> String {
    match exec(m) {
        Ok(v) => v.repr(),
        Err(e) => panic!("{} {}", e.code, e.message),
    }
}

fn err(m: &Module) -> Diagnostic {
    match exec(m) {
        Ok(v) => panic!("ran to {}", v.repr()),
        Err(e) => e,
    }
}

/// Where an error was raised, as `main_fn`'s line rows name a pc.
fn at_pc(d: &Diagnostic) -> Option<u32> {
    d.line.map(|l| l - 1)
}

fn abc(op: Op, a: u8, b: u8, c: u8) -> Instr {
    Instr::abc(op, a, b, c)
}

fn ret(r: u8) -> Instr {
    abc(Op::RET, r, 0, 0)
}

fn catalogue_index(name: &str) -> usize {
    crate::stdlib::builtin_catalogue()
        .iter()
        .position(|b| b.name == name)
        .unwrap_or_else(|| panic!("no builtin {name}"))
}

// ----- moves and constants ---------------------------------------------------------

#[test]
fn moves_and_constants_load_what_they_say() {
    let mut f = main_fn(
        4,
        vec![
            Instr::abx(Op::LOADK, 0, 1),
            abc(Op::MOV, 1, 0, 0),
            abc(Op::NOP, 0, 0, 0),
            ret(1),
        ],
    );
    f.constants = vec![Constant::Int(5), Constant::Str("é漢".into())];
    assert_eq!(ok(&module(f)), "\"é漢\"");

    let f = main_fn(2, vec![abc(Op::LOADNULL, 0, 0, 0), ret(0)]);
    assert_eq!(ok(&module(f)), "null");
    for (b, want) in [(0u8, "false"), (1, "true"), (7, "true")] {
        let f = main_fn(2, vec![abc(Op::LOADBOOL, 0, b, 0), ret(0)]);
        assert_eq!(ok(&module(f)), want);
    }
    for n in [-5i16, 0, i16::MAX, i16::MIN] {
        let f = main_fn(2, vec![Instr::asbx(Op::LOADINT, 0, n), ret(0)]);
        assert_eq!(ok(&module(f)), n.to_string());
    }
    let mut f = main_fn(2, vec![Instr::abx(Op::LOADK, 0, 0), ret(0)]);
    f.constants = vec![Constant::Float(2.0)];
    assert_eq!(ok(&module(f.clone())), "2.0");
    f.constants = vec![Constant::Bool(true)];
    assert_eq!(ok(&module(f)), "true");
}

#[test]
fn wide_moves_and_constants_reach_past_eight_and_sixteen_bits() {
    // mov R(300), R(0) then ret R(300): A is 16 bits through WIDE.
    let f = main_fn(
        301,
        vec![
            Instr::asbx(Op::LOADINT, 0, 9),
            wide_prefix(1, 0),
            abc(Op::MOV, 44, 0, 0), // A = 1 << 8 | 44 = 300
            wide_prefix(1, 0),
            ret(44),
        ],
    );
    assert_eq!(ok(&module(f)), "9");
    // mov R(0), R(258): B is 16 bits.
    let f = main_fn(
        260,
        vec![
            wide_prefix(1, 0),
            Instr::asbx(Op::LOADINT, 2, 4), // R(258) = 4
            wide_prefix(0, 0x0001),
            abc(Op::MOV, 0, 2, 0), // B = 1 << 8 | 2 = 258
            ret(0),
        ],
    );
    assert_eq!(ok(&module(f)), "4");
    // loadk with a 32-bit Bx: constant 65_541.
    let mut f = main_fn(
        1,
        vec![wide_prefix(0, 1), Instr::abx(Op::LOADK, 0, 5), ret(0)],
    );
    f.constants = (0..65_542).map(Constant::Int).collect();
    assert_eq!(ok(&module(f)), "65541");
    // loadint with a 32-bit sBx: -100_000.
    let v: i32 = -100_000;
    let raw = v as u32;
    let f = main_fn(
        1,
        vec![
            wide_prefix(0, (raw >> 16) as u16),
            Instr::abx(Op::LOADINT, 0, (raw & 0xFFFF) as u16),
            ret(0),
        ],
    );
    assert_eq!(ok(&module(f)), "-100000");
}

// ----- arithmetic, comparison, logic -----------------------------------------------

/// `op R2, R0, R1; ret R2`, with the operands as the entry's arguments.
fn binop_module(op: Op) -> Module {
    let mut f = main_fn(3, vec![abc(op, 2, 0, 1), ret(2)]);
    f.arity = 2;
    module(f)
}

/// `opk R1, R0, K0; ret R1`.
fn binopk_module(op: Op, k: Constant) -> Module {
    let mut f = main_fn(2, vec![abc(op, 1, 0, 0), ret(1)]);
    f.arity = 1;
    f.constants = vec![k];
    module(f)
}

#[test]
fn arithmetic_gives_the_interpreters_values_and_errors() {
    let run2 = |op, a, b| exec_with(&binop_module(op), vec![a, b]);
    assert_eq!(
        run2(Op::ADD, Value::Int(2), Value::Int(3)).unwrap().repr(),
        "5"
    );
    assert_eq!(
        run2(Op::SUB, Value::float(2.5), Value::Int(3))
            .unwrap()
            .repr(),
        "-0.5"
    );
    assert_eq!(
        run2(Op::MUL, Value::str("ab"), Value::Int(3))
            .unwrap()
            .repr(),
        "\"ababab\""
    );
    assert_eq!(
        run2(Op::DIV, Value::Int(7), Value::Int(2)).unwrap().repr(),
        "3.5"
    );
    assert_eq!(
        run2(Op::MOD, Value::Int(-7), Value::Int(3)).unwrap().repr(),
        "-1"
    );
    let e = run2(Op::ADD, Value::Int(i64::MAX), Value::Int(1))
        .err()
        .expect("an error");
    assert_eq!(
        (e.code, e.message.as_str()),
        ("E503", "integer overflow in `+`")
    );
    assert_eq!(at_pc(&e), Some(0));
    assert_eq!(e.col, Some(2));
    let e = run2(Op::DIV, Value::Int(1), Value::Int(0))
        .err()
        .expect("an error");
    assert_eq!((e.code, e.message.as_str()), ("E502", "division by zero"));
    let e = run2(Op::MOD, Value::float(1.0), Value::float(0.0))
        .err()
        .expect("an error");
    assert_eq!((e.code, e.message.as_str()), ("E502", "modulo by zero"));
    let e = run2(Op::SUB, Value::str("a"), Value::Int(1))
        .err()
        .expect("an error");
    assert_eq!(
        (e.code, e.message.as_str()),
        ("E403", "cannot subtract string and int")
    );
    // The span is the line row's: offset 0, three bytes, line 1, column 2.
    assert_eq!(e.span, Some(Span::new(0, 3, 1, 2)));

    let e = exec_with(
        &binopk_module(Op::DIVK, Constant::Int(-1)),
        vec![Value::Int(i64::MIN)],
    )
    .err()
    .expect("an error");
    assert_eq!(
        (e.code, e.message.as_str()),
        ("E503", "integer overflow in `/`")
    );
    for (op, k, want) in [
        (Op::ADDK, Constant::Int(1), "11"),
        (Op::SUBK, Constant::Float(0.5), "9.5"),
        (Op::MULK, Constant::Int(-2), "-20"),
        (Op::DIVK, Constant::Int(5), "2"),
        (Op::MODK, Constant::Int(3), "1"),
        (Op::POWK, Constant::Int(2), "100"),
        (Op::EQK, Constant::Float(10.0), "true"),
        (Op::LTK, Constant::Int(10), "false"),
        (Op::LEK, Constant::Int(10), "true"),
    ] {
        let got = exec_with(&binopk_module(op, k), vec![Value::Int(10)]).unwrap();
        assert_eq!(got.repr(), want, "{op}");
    }
}

#[test]
fn pow_is_math_pow() {
    let run2 = |a, b| exec_with(&binop_module(Op::POW), vec![a, b]);
    assert_eq!(run2(Value::Int(2), Value::Int(10)).unwrap().repr(), "1024");
    assert_eq!(run2(Value::Int(2), Value::Int(-1)).unwrap().repr(), "0.5");
    let e = run2(Value::Int(10), Value::Int(40))
        .err()
        .expect("an error");
    assert_eq!(e.message, "math.pow: integer overflow");
    assert_eq!(at_pc(&e), Some(0));
    let e = run2(Value::str("x"), Value::Int(1))
        .err()
        .expect("an error");
    assert_eq!(e.code, "E402");
}

#[test]
fn negation_and_not() {
    let mut f = main_fn(2, vec![abc(Op::NEG, 1, 0, 0), ret(1)]);
    f.arity = 1;
    let m = module(f);
    assert_eq!(exec_with(&m, vec![Value::Int(4)]).unwrap().repr(), "-4");
    assert_eq!(
        exec_with(&m, vec![Value::float(0.0)]).unwrap().repr(),
        "-0.0"
    );
    let e = exec_with(&m, vec![Value::Int(i64::MIN)])
        .err()
        .expect("an error");
    assert_eq!(
        (e.code, e.message.as_str()),
        ("E503", "integer overflow in negation")
    );
    let e = exec_with(&m, vec![Value::str("a")])
        .err()
        .expect("an error");
    assert_eq!(
        (e.code, e.message.as_str()),
        ("E403", "cannot negate string")
    );
    assert_eq!(at_pc(&e), Some(0));

    let mut f = main_fn(2, vec![abc(Op::NOT, 1, 0, 0), ret(1)]);
    f.arity = 1;
    let m = module(f);
    for (v, want) in [
        (Value::Null, "true"),
        (Value::Int(0), "true"),
        (Value::str(""), "true"),
        (Value::str("x"), "false"),
        (Value::list(vec![]), "true"),
    ] {
        assert_eq!(exec_with(&m, vec![v]).unwrap().repr(), want);
    }
}

#[test]
fn comparisons_and_their_errors() {
    let run2 = |op, a, b| exec_with(&binop_module(op), vec![a, b]);
    assert_eq!(
        run2(Op::EQ, Value::Int(1), Value::float(1.0))
            .unwrap()
            .repr(),
        "true"
    );
    assert_eq!(
        run2(Op::LT, Value::str("a"), Value::str("b"))
            .unwrap()
            .repr(),
        "true"
    );
    assert_eq!(
        run2(Op::LE, Value::Int(2), Value::Int(1)).unwrap().repr(),
        "false"
    );
    let e = run2(Op::LT, Value::float(f64::NAN), Value::Int(1))
        .err()
        .expect("an error");
    assert_eq!((e.code, e.message.as_str()), ("E500", "cannot order a NaN"));
    let e = run2(Op::LE, Value::Int(1), Value::str("1"))
        .err()
        .expect("an error");
    assert_eq!(
        (e.code, e.message.as_str()),
        ("E403", "cannot compare int and string")
    );
    assert_eq!(at_pc(&e), Some(0));
}

#[test]
fn wide_arithmetic_names_registers_past_255() {
    // add R(300), R(256), R(257)
    let f = main_fn(
        301,
        vec![
            wide_prefix(1, 0),
            Instr::asbx(Op::LOADINT, 0, 40), // R(256)
            wide_prefix(1, 0),
            Instr::asbx(Op::LOADINT, 1, 2), // R(257)
            wide_prefix(1, (1 << 8) | 1),
            abc(Op::ADD, 44, 0, 1),
            wide_prefix(1, 0),
            ret(44),
        ],
    );
    let m = module(f);
    assert_eq!(ok(&m), "42");
    // The fast loop ran all but the return, and not the general path.
    let before = super::BESIDE_THE_WINDOW.with(std::cell::Cell::get);
    let (_, r) = vm_run_bare(&program(&m), vec![]);
    assert_eq!(r.expect("ran").repr(), "42");
    let ran = super::BESIDE_THE_WINDOW.with(std::cell::Cell::get) - before;
    assert_eq!(ran, 3);
}

// ----- control flow ----------------------------------------------------------------

/// `<jump op> ...; loadint R2, 0; ret R2; loadint R2, 1; ret R2`: 1 when
/// the jump is taken.
fn jump_module(first: Instr) -> Module {
    let mut f = main_fn(
        3,
        vec![
            first,
            Instr::asbx(Op::LOADINT, 2, 0),
            ret(2),
            Instr::asbx(Op::LOADINT, 2, 1),
            ret(2),
        ],
    );
    f.arity = 2;
    module(f)
}

#[test]
fn fused_compare_and_jump() {
    // offset 2: target = 0 + 1 + 2 = 3.
    for (op, a, b, taken) in [
        (Op::EQJ, Value::Int(1), Value::float(1.0), true),
        (Op::EQJ, Value::Int(1), Value::Int(2), false),
        (Op::NEJ, Value::Int(1), Value::Int(2), true),
        (Op::NEJ, Value::str("a"), Value::str("a"), false),
        (Op::LTJ, Value::Int(1), Value::Int(2), true),
        (Op::LTJ, Value::Int(2), Value::Int(2), false),
        (Op::LEJ, Value::Int(2), Value::Int(2), true),
        (Op::LEJ, Value::float(3.0), Value::Int(2), false),
    ] {
        let m = jump_module(abc(op, 0, 1, 2));
        let got = exec_with(&m, vec![a, b]).unwrap().repr();
        assert_eq!(got, if taken { "1" } else { "0" }, "{op}");
    }
    let m = jump_module(abc(Op::LTJ, 0, 1, 2));
    let e = exec_with(&m, vec![Value::Null, Value::Int(1)])
        .err()
        .expect("an error");
    assert_eq!(
        (e.code, e.message.as_str()),
        ("E403", "cannot compare null and int")
    );
    assert_eq!(at_pc(&e), Some(0));
}

#[test]
fn jumps_test_testn_testset() {
    let m = jump_module(Instr::asbx(Op::JMP, 0, 2));
    assert_eq!(
        exec_with(&m, vec![Value::Null, Value::Null])
            .unwrap()
            .repr(),
        "1"
    );
    let m = jump_module(Instr::asbx(Op::TEST, 0, 2));
    assert_eq!(
        exec_with(&m, vec![Value::Int(3), Value::Null])
            .unwrap()
            .repr(),
        "1"
    );
    assert_eq!(
        exec_with(&m, vec![Value::Int(0), Value::Null])
            .unwrap()
            .repr(),
        "0"
    );
    let m = jump_module(Instr::asbx(Op::TESTN, 0, 2));
    assert_eq!(
        exec_with(&m, vec![Value::Int(3), Value::Null])
            .unwrap()
            .repr(),
        "0"
    );
    assert_eq!(
        exec_with(&m, vec![Value::str(""), Value::Null])
            .unwrap()
            .repr(),
        "1"
    );

    // testset R2, R0, +1: R2 = R0 when truthy, else jump past `ret R2`.
    let mut f = main_fn(
        3,
        vec![
            abc(Op::TESTSET, 2, 0, 1),
            ret(2),
            Instr::asbx(Op::LOADINT, 2, -1),
            ret(2),
        ],
    );
    f.arity = 2;
    let m = module(f);
    assert_eq!(
        exec_with(&m, vec![Value::str("x"), Value::Null])
            .unwrap()
            .repr(),
        "\"x\""
    );
    assert_eq!(
        exec_with(&m, vec![Value::Null, Value::Null])
            .unwrap()
            .repr(),
        "-1"
    );
}

#[test]
fn a_backward_loop_counts_down() {
    // R0 = 5; R1 = 0; top: testn R0 -> out; steps; R1 += 2; R0 -= 1;
    // loop top; out: ret R1
    let mut f = main_fn(
        2,
        vec![
            Instr::asbx(Op::LOADINT, 0, 5),
            Instr::asbx(Op::LOADINT, 1, 0),
            Instr::asbx(Op::TESTN, 0, 4), // pc 2 -> 7
            steps(1, 1),
            abc(Op::ADDK, 1, 1, 0),
            abc(Op::SUBK, 0, 0, 1),
            Instr::asbx(Op::LOOP, 0, -5), // pc 6 -> 2
            ret(1),
        ],
    );
    f.constants = vec![Constant::Int(2), Constant::Int(1)];
    assert_eq!(ok(&module(f)), "10");
}

#[test]
fn wide_jumps_measure_from_the_first_word() {
    // wide jmp at pc 0 with offset 3: target 0 + 1 + 3 = 4.
    let f = main_fn(
        1,
        vec![
            wide_prefix(0, 0),
            Instr::asbx(Op::JMP, 0, 3),
            Instr::asbx(Op::LOADINT, 0, 0),
            ret(0),
            Instr::asbx(Op::LOADINT, 0, 7),
            ret(0),
        ],
    );
    assert_eq!(ok(&module(f)), "7");
    // A wide fused jump: C is 16 bits signed.
    let mut f = main_fn(
        2,
        vec![
            wide_prefix(0, 0),
            abc(Op::EQJ, 0, 1, 3), // pc 0 -> 4
            Instr::asbx(Op::LOADINT, 0, 0),
            ret(0),
            Instr::asbx(Op::LOADINT, 0, 7),
            ret(0),
        ],
    );
    f.arity = 2;
    let got = exec_with(&module(f), vec![Value::Int(1), Value::Int(1)]).unwrap();
    assert_eq!(got.repr(), "7");
}

// ----- calls -------------------------------------------------------------------------

/// `pull add(a, b) { snuff a + b }`.
fn add_fn() -> BcFunction {
    child_fn("add", 2, 3, vec![abc(Op::ADD, 2, 0, 1), ret(2)])
}

#[test]
fn call_and_ret_pass_arguments_and_the_result() {
    // R0 = closure add; R1 = 2; R2 = 40; call R0, 2, 0; ret R0
    let mut f = main_fn(
        3,
        vec![
            Instr::abx(Op::CLOSURE, 0, 0),
            Instr::asbx(Op::LOADINT, 1, 2),
            Instr::asbx(Op::LOADINT, 2, 40),
            abc(Op::CALL, 0, 2, 0),
            ret(0),
        ],
    );
    f.children = vec![add_fn()];
    assert_eq!(ok(&module(f)), "42");
}

#[test]
fn a_call_row_with_more_results_nulls_the_rest() {
    // call R0, 2, 2 writes R0 and nulls R1 and R2.
    let mut f = main_fn(
        3,
        vec![
            Instr::abx(Op::CLOSURE, 0, 0),
            Instr::asbx(Op::LOADINT, 1, 2),
            Instr::asbx(Op::LOADINT, 2, 40),
            abc(Op::CALL, 0, 2, 2),
            ret(2),
        ],
    );
    f.children = vec![add_fn()];
    assert_eq!(ok(&module(f)), "null");
}

#[test]
fn a_closure_is_a_pull_value() {
    let mut f = main_fn(1, vec![Instr::abx(Op::CLOSURE, 0, 0), ret(0)]);
    f.children = vec![add_fn()];
    let v = exec(&module(f)).unwrap();
    assert_eq!(v.repr(), "<pull add>");
    assert_eq!(v.type_name(), "function");
    let mut lambda = add_fn();
    lambda.kind = FuncKind::Lambda;
    lambda.name = String::new();
    let mut f = main_fn(1, vec![Instr::abx(Op::CLOSURE, 0, 0), ret(0)]);
    f.children = vec![lambda];
    assert_eq!(ok(&module(f)), "<pack>");
}

#[test]
fn call_errors_are_the_interpreters() {
    // Wrong arity: E401 with the pull's name.
    let mut f = main_fn(
        3,
        vec![
            Instr::abx(Op::CLOSURE, 0, 0),
            Instr::asbx(Op::LOADINT, 1, 2),
            abc(Op::CALL, 0, 1, 0),
            ret(0),
        ],
    );
    f.children = vec![add_fn()];
    let e = err(&module(f));
    assert_eq!(
        (e.code, e.message.as_str()),
        ("E401", "add expects 2 arguments, got 1")
    );
    assert_eq!(at_pc(&e), Some(2));

    // Calling an int: E404.
    let f = main_fn(
        2,
        vec![
            Instr::asbx(Op::LOADINT, 0, 3),
            abc(Op::CALL, 0, 0, 0),
            ret(0),
        ],
    );
    let e = err(&module(f));
    assert_eq!((e.code, e.message.as_str()), ("E404", "cannot call int"));
    assert_eq!(at_pc(&e), Some(1));

    // An error inside the callee carries the callee's position.
    let mut child = add_fn();
    child.span_base = SpanBase {
        byte_offset: 100,
        line: 20,
        col: 1,
    };
    child.lines = vec![LineEntry {
        pc: 0,
        span_off: 4,
        span_len: 5,
        line_off: 1,
        col: 12,
    }];
    let mut f = main_fn(
        3,
        vec![
            Instr::abx(Op::CLOSURE, 0, 0),
            Instr::asbx(Op::LOADINT, 1, 2),
            abc(Op::LOADNULL, 2, 0, 0),
            abc(Op::CALL, 0, 2, 0),
            ret(0),
        ],
    );
    f.children = vec![child];
    let e = err(&module(f));
    assert_eq!(e.code, "E403");
    assert_eq!(e.span, Some(Span::new(104, 109, 21, 12)));
}

#[test]
fn a_builtin_value_is_called_through_the_interpreter() {
    // call R0 (the builtin passed in), 1 arg.
    let mut f = main_fn(2, vec![abc(Op::CALL, 0, 1, 0), ret(0)]);
    f.arity = 2;
    let len = crate::stdlib::builtin_catalogue()[catalogue_index("len")];
    let got = exec_with(
        &module(f),
        vec![Value::Builtin(Rc::new(*len)), Value::str("abcd")],
    )
    .unwrap();
    assert_eq!(got.repr(), "4");
}

/// `pull f(g, n) { if n == 0 { snuff 0 }; snuff g(g, n - 1) + 1 }`, as a
/// plain call, or a tail call of `g(g, n - 1)` when `tail` (then it
/// returns 0 at the bottom).
fn recursive_fn(tail: bool) -> BcFunction {
    let mut code = vec![
        Instr::asbx(Op::TESTN, 1, 4), // n == 0 -> pc 5
        abc(Op::MOV, 2, 0, 0),        // callee g
        abc(Op::MOV, 3, 0, 0),        // arg g
        abc(Op::SUBK, 4, 1, 0),       // arg n - 1
    ];
    if tail {
        code.push(abc(Op::TAILCALL, 2, 2, 0));
    } else {
        code.push(Instr::asbx(Op::JMP, 0, 1)); // -> pc 6
    }
    code.push(ret(1)); // pc 5: n is 0
    if !tail {
        code.push(abc(Op::CALL, 2, 2, 0)); // pc 6
        code.push(abc(Op::ADDK, 2, 2, 1));
        code.push(ret(2));
    }
    let mut f = child_fn("f", 2, 5, code);
    f.constants = vec![Constant::Int(1), Constant::Int(1)];
    f
}

fn recursion_module(tail: bool, n: i16) -> Module {
    let mut f = main_fn(
        3,
        vec![
            Instr::abx(Op::CLOSURE, 0, 0),
            abc(Op::MOV, 1, 0, 0),
            Instr::asbx(Op::LOADINT, 2, n),
            abc(Op::CALL, 0, 2, 0),
            ret(0),
        ],
    );
    f.children = vec![recursive_fn(tail)];
    module(f)
}

#[test]
fn recursion_runs_and_stops_at_the_interpreters_depth() {
    assert_eq!(ok(&recursion_module(false, 100)), "100");
    let e = err(&recursion_module(false, 5000));
    assert_eq!(e.code, "E506");
    assert_eq!(
        e.message,
        "call depth exceeded 4000; is there unbounded recursion?"
    );
}

#[test]
fn a_tail_call_returns_and_counts_depth_as_a_call() {
    assert_eq!(ok(&recursion_module(true, 100)), "0");
    // The tree-walker nests every one of these calls, so the VM's tail
    // calls count toward the same limit.
    let e = err(&recursion_module(true, 5000));
    assert_eq!(e.code, "E506");
    // And the depth is given back when the run ends.
    let mut i = interp();
    let _ = run(&mut i, &program(&recursion_module(true, 5000)));
    assert_eq!(i.call_depth_for_tests(), 0);
    assert_eq!(i.loop_depth, 0);
}

// ----- a call's frame starts at its arguments (cig-script#230 step 3) ----------------------

#[test]
fn a_callees_registers_past_its_parameters_start_null() {
    // The callee's frame starts at the caller's R1: its R1 is the caller's
    // R2, which held 99; the callee reads it as null.
    let mut f = main_fn(
        3,
        vec![
            Instr::abx(Op::CLOSURE, 0, 0),
            Instr::asbx(Op::LOADINT, 1, 5),
            Instr::asbx(Op::LOADINT, 2, 99),
            abc(Op::CALL, 0, 1, 0),
            ret(0),
        ],
    );
    f.children = vec![child_fn("f", 1, 2, vec![ret(1)])];
    assert_eq!(ok(&module(f.clone())), "null");
    // Its parameter is the argument in place.
    f.children = vec![child_fn("f", 1, 2, vec![ret(0)])];
    assert_eq!(ok(&module(f)), "5");
}

#[test]
fn an_argument_is_read_out_of_the_callers_cell() {
    // R1 carries a cell written after it was made: the stack slot under
    // it still holds 4, the cell 6. The callee's parameter is 6.
    let mut f = main_fn(
        2,
        vec![
            Instr::abx(Op::CLOSURE, 0, 0),
            Instr::asbx(Op::LOADINT, 1, 4),
            abc(Op::CELLNEW, 1, 0, 0),
            Instr::asbx(Op::LOADINT, 1, 6),
            abc(Op::CALL, 0, 1, 0),
            ret(0),
        ],
    );
    f.children = vec![child_fn("id", 1, 1, vec![ret(0)])];
    assert_eq!(ok(&module(f)), "6");
}

#[test]
fn a_captured_parameter_gets_its_cell_and_gives_it_up() {
    // keep(x): cellnew R0, a getter of it, then R0 = 5 through the cell.
    let mut getter = child_fn("get", 0, 1, vec![abc(Op::GETUP, 0, 0, 0), ret(0)]);
    getter.upvalues = vec![captures(UpvalKind::ParentLocal, 0)];
    let mut keep = child_fn(
        "keep",
        1,
        3,
        vec![
            abc(Op::CELLNEW, 0, 0, 0),
            Instr::abx(Op::CLOSURE, 1, 0),
            Instr::asbx(Op::LOADINT, 0, 5),
            abc(Op::CALL, 1, 0, 0),
            ret(1),
        ],
    );
    keep.children = vec![getter];
    // Called twice from the same window: the second call's frame starts
    // where the first one's cell was, and makes its own.
    let mut f = main_fn(
        4,
        vec![
            Instr::abx(Op::CLOSURE, 1, 0),
            Instr::asbx(Op::LOADINT, 2, 3),
            abc(Op::CALL, 1, 1, 0),
            abc(Op::MOV, 0, 1, 0),
            Instr::abx(Op::CLOSURE, 1, 0),
            Instr::asbx(Op::LOADINT, 2, 3),
            abc(Op::CALL, 1, 1, 0),
            abc(Op::ADD, 0, 0, 1),
            ret(0),
        ],
    );
    f.children = vec![keep];
    assert_eq!(ok(&module(f)), "10");
}

#[test]
fn a_cell_above_a_calls_window_is_gone_after_the_call() {
    // R4 carries a cell a getter shares; it is above the window R2..R3,
    // so after the call a write to R4 is a plain write and the getter
    // still reads 7 (docs/BYTECODE.md, what a call leaves undefined).
    let mut getter = child_fn("get", 0, 1, vec![abc(Op::GETUP, 0, 0, 0), ret(0)]);
    getter.upvalues = vec![captures(UpvalKind::ParentLocal, 4)];
    let mut f = main_fn(
        5,
        vec![
            Instr::asbx(Op::LOADINT, 4, 7),
            abc(Op::CELLNEW, 4, 0, 0),
            Instr::abx(Op::CLOSURE, 0, 0),
            Instr::abx(Op::CLOSURE, 2, 1),
            Instr::asbx(Op::LOADINT, 3, 1),
            abc(Op::CALL, 2, 1, 0),
            Instr::asbx(Op::LOADINT, 4, 9),
            abc(Op::MOV, 1, 0, 0),
            abc(Op::CALL, 1, 0, 0),
            ret(1),
        ],
    );
    f.children = vec![getter, child_fn("id", 1, 3, vec![ret(0)])];
    assert_eq!(ok(&module(f)), "7");
}

#[test]
fn a_tail_calls_frame_moves_its_arguments_down_and_starts_null() {
    // f(x): R3 = 77, then tailcall g(x); g's frame is f's, so g's R3 is
    // where 77 was.
    let tail_module = |g_ret: u8| {
        let mut f = child_fn(
            "f",
            1,
            4,
            vec![
                Instr::abx(Op::CLOSURE, 1, 0),
                Instr::asbx(Op::LOADINT, 3, 77),
                abc(Op::MOV, 2, 0, 0),
                abc(Op::TAILCALL, 1, 1, 0),
            ],
        );
        f.children = vec![child_fn("g", 1, 5, vec![ret(g_ret)])];
        let mut m = main_fn(
            2,
            vec![
                Instr::abx(Op::CLOSURE, 0, 0),
                Instr::asbx(Op::LOADINT, 1, 5),
                abc(Op::CALL, 0, 1, 0),
                ret(0),
            ],
        );
        m.children = vec![f];
        module(m)
    };
    assert_eq!(ok(&tail_module(0)), "5");
    assert_eq!(ok(&tail_module(3)), "null");
    assert_eq!(ok(&tail_module(4)), "null");
}

// ----- a call and a return at Lua's price (cig-script#230 step 3, #235) -------------------

#[test]
fn a_frame_record_is_small_and_owns_nothing() {
    assert!(
        std::mem::size_of::<Frame>() <= 64,
        "{} bytes",
        std::mem::size_of::<Frame>()
    );
    assert!(!std::mem::needs_drop::<Frame>());
}

#[test]
fn a_tail_call_switches_the_frames_upvalues() {
    // a(g): reads its upvalue (10), then tail-calls g(). b(): its upvalue
    // (20). p(g): captures nothing, tail-calls g(). q(): 5.
    let mut a = child_fn(
        "a",
        1,
        3,
        vec![
            abc(Op::GETUP, 1, 0, 0),
            abc(Op::MOV, 2, 0, 0),
            abc(Op::TAILCALL, 2, 0, 0),
        ],
    );
    a.upvalues = vec![captures(UpvalKind::ParentLocal, 0)];
    let mut b = child_fn("b", 0, 1, vec![abc(Op::GETUP, 0, 0, 0), ret(0)]);
    b.upvalues = vec![captures(UpvalKind::ParentLocal, 1)];
    let p = child_fn(
        "p",
        1,
        2,
        vec![abc(Op::MOV, 1, 0, 0), abc(Op::TAILCALL, 1, 0, 0)],
    );
    let q = child_fn("q", 0, 1, vec![Instr::asbx(Op::LOADINT, 0, 5), ret(0)]);
    let run_with = |code: Vec<Instr>| {
        let mut head = vec![
            Instr::asbx(Op::LOADINT, 0, 10),
            Instr::asbx(Op::LOADINT, 1, 20),
        ];
        head.extend(code);
        let mut f = main_fn(7, head);
        f.children = vec![a.clone(), b.clone(), p.clone(), q.clone()];
        ok(&module(f))
    };
    // A closure with upvalues tail-calls another: the callee reads its own.
    let call = |callee: u16, arg: u16| {
        vec![
            Instr::abx(Op::CLOSURE, 4, callee),
            Instr::abx(Op::CLOSURE, 5, arg),
            abc(Op::CALL, 4, 1, 0),
        ]
    };
    let mut code = call(0, 1);
    code.push(ret(4));
    assert_eq!(run_with(code), "20");
    // A function without upvalues tail-calls one with them.
    let mut code = call(2, 1);
    code.push(ret(4));
    assert_eq!(run_with(code), "20");
    // One with upvalues tail-calls one without; a later call still reads
    // its own.
    let mut code = call(0, 3);
    code.extend([
        Instr::abx(Op::CLOSURE, 5, 1),
        abc(Op::CALL, 5, 0, 0),
        abc(Op::ADD, 4, 4, 5),
        ret(4),
    ]);
    assert_eq!(run_with(code), "25");
}

#[test]
fn a_compiled_closure_carries_its_arity_and_label_without_parameter_names() {
    // Two closures of one function share its label.
    let mut f2 = main_fn(
        3,
        vec![
            Instr::abx(Op::CLOSURE, 1, 0),
            Instr::abx(Op::CLOSURE, 2, 0),
            abc(Op::NEWLIST, 0, 2, 0),
            abc(Op::APPENDLIST, 0, 1, 0),
            abc(Op::APPENDLIST, 0, 2, 0),
            ret(0),
        ],
    );
    f2.children = vec![add_fn()];
    let Value::List(xs) = exec(&module(f2)).unwrap() else {
        panic!("not a list")
    };
    let xs = xs.borrow();
    let (Value::Func(g), Value::Func(h)) = (&xs[0], &xs[1]) else {
        panic!("not functions")
    };
    assert!(g.as_walked().is_none());
    assert_eq!(g.arity(), 2);
    assert_eq!(xs[0].repr(), "<pull add>");
    let (Some(gn), Some(hn)) = (&g.name, &h.name) else {
        panic!("no names")
    };
    assert!(Text::ptr_eq(gn, hn));
    // Called from outside the VM with the wrong count: the interpreter's
    // E401, worded from the arity.
    let mut i = interp();
    let Err(e) = i.call(&xs[0], vec![Value::Int(1)], Span::new(0, 1, 3, 4)) else {
        panic!("called with one argument")
    };
    assert_eq!(
        (e.code, e.message.as_str()),
        ("E401", "add expects 2 arguments, got 1")
    );
    assert_eq!(
        i.call(&xs[0], vec![Value::Int(1), Value::Int(2)], Span::default())
            .unwrap()
            .repr(),
        "3"
    );
}

/// `[1, 2, 3].map(pack(x) { y = <R1 as it starts>; R1 = x; [cellnew R1]; snuff y })`.
fn map_reads_a_fresh_register(cell: bool) -> Module {
    let mut code = vec![abc(Op::MOV, 2, 1, 0), abc(Op::MOV, 1, 0, 0)];
    if cell {
        code.push(abc(Op::CELLNEW, 1, 0, 0));
    }
    code.push(ret(2));
    let mut lambda = child_fn("", 1, 3, code);
    lambda.kind = FuncKind::Lambda;
    let mut c = Asm::default();
    let map = c.s("map") as u8;
    c.op(Op::NEWLIST, 0, 3, 0);
    for n in 1..=3 {
        c.i(Instr::asbx(Op::LOADINT, 1, n))
            .op(Op::APPENDLIST, 0, 1, 0);
    }
    c.i(Instr::abx(Op::CLOSURE, 1, 0))
        .op(Op::CALLM, 0, map, 1)
        .i(ret(0));
    let mut main = c.finish("", 0, 2);
    main.children = vec![lambda];
    module(main)
}

#[test]
fn callbacks_reuse_one_set_of_registers_and_carry_nothing_over() {
    for cell in [false, true] {
        let m = map_reads_a_fresh_register(cell);
        let mut i = interp();
        let got = run(&mut i, &program(&m)).unwrap();
        // Each callback's R1 starts null, never the last callback's value
        // or its cell.
        assert_eq!(got.repr(), "[null, null, null]", "cell: {cell}");
        // The sets that were given back hold no value, cell, frame or try. There is one for the
        // run and one for its callbacks, and a second run takes what there is.
        let sets_are_empty = |i: &Interp| {
            assert!((1..=2).contains(&i.vm_regs.len()), "{}", i.vm_regs.len());
            for kept in &i.vm_regs {
                assert!(kept.stack.is_empty() && kept.cells.is_empty());
                assert!(kept.frames.is_empty() && kept.tries.is_empty());
                assert!(kept.burns.is_empty() && kept.closures.is_empty());
            }
            assert!(i.vm_regs.iter().any(|kept| kept.stack.capacity() > 0));
        };
        sets_are_empty(&i);
        for _ in 0..2 {
            assert_eq!(
                run(&mut i, &program(&m)).unwrap().repr(),
                "[null, null, null]"
            );
            sets_are_empty(&i);
        }
    }
}

#[test]
fn a_builtin_makes_all_its_calls_on_one_machine() {
    // Counted: a call for each element on the builtin's own machine, none
    // for an empty list, for a builtin called back, or for what calls once.
    // And the interpreter has its registers back when the builtin is done,
    // whether it ended, stopped early or raised.
    let count = |src: &str| {
        let p = script_program(src);
        let mut i = interp();
        let before = super::AGAIN.with(std::cell::Cell::get);
        let ended = run(&mut i, &p).map(|_| ()).map_err(|e| e.message);
        assert!(!i.vm_regs.is_empty(), "the registers came back: {src}");
        assert_eq!(i.calls_left(), interp().calls_left(), "{src}");
        (super::AGAIN.with(std::cell::Cell::get) - before, ended)
    };
    let f = "pull f(x) {\n  snuff x > 1\n}\n";
    for (tail, calls) in [
        ("[].map(f)", 0),
        ("[1, 2, 3].map(f)", 3),
        ("[1, 2, 3].filter(f)", 3),
        ("[1, 2, 3].each(f)", 3),
        ("[1, 2, 3].sort_by(f)", 3),
        ("[1, 2, 3].any(f)", 2),
        ("[1, 2, 3].all(f)", 1),
        ("[1, 2, 3].find(f)", 2),
        ("[1, 2, 3].reduce(pack(a, x) => a + x, 0)", 3),
        ("[1, 2, 3].map(str)", 0),
        ("[[1, 2], [3]].map(pack(ys) => ys.map(f))", 5),
    ] {
        let src = format!("{f}exhale {tail}\n");
        assert_eq!(count(&src), (calls, Ok(())), "{tail}");
    }
    let (calls, ended) = count("exhale [1, 0, 2].map(pack(x) => 10 / x)\n");
    assert_eq!(calls, 2, "the second raised");
    assert!(ended.is_err());
}

#[test]
fn a_tail_call_of_a_builtin_returns_its_value() {
    let mut f = main_fn(2, vec![abc(Op::TAILCALL, 0, 1, 0)]);
    f.arity = 2;
    let len = crate::stdlib::builtin_catalogue()[catalogue_index("len")];
    let got = exec_with(
        &module(f),
        vec![Value::Builtin(Rc::new(*len)), Value::str("ab")],
    )
    .unwrap();
    assert_eq!(got.repr(), "2");
}

#[test]
fn callb_calls_the_catalogue() {
    let len = catalogue_index("len") as u8;
    let mut f = main_fn(
        2,
        vec![
            Instr::abx(Op::LOADK, 1, 0),
            abc(Op::CALLB, 0, len, 1),
            ret(0),
        ],
    );
    f.constants = vec![Constant::Str("é漢x".into())];
    assert_eq!(ok(&module(f.clone())), "3");
    // Its arity error is the builtin's own.
    f.instrs[1] = abc(Op::CALLB, 0, len, 0);
    let e = err(&module(f));
    assert_eq!(
        (e.code, e.message.as_str()),
        ("E401", "len expects 1 argument, got 0")
    );
    assert_eq!(at_pc(&e), Some(1));
    // A wide index reaches the end of the catalogue.
    let last = crate::stdlib::builtin_catalogue().len() - 1;
    let f = main_fn(
        2,
        vec![
            wide_prefix(0, (last >> 8) as u16),
            abc(Op::CALLB, 0, (last & 0xFF) as u8, 0),
            ret(0),
        ],
    );
    let _ = exec(&module(f));
    // A world-changing builtin outside a burn: E701, as in the tree-walker.
    let write = catalogue_index("fs.write_text");
    let mut f = main_fn(
        3,
        vec![
            Instr::abx(Op::LOADK, 1, 0),
            Instr::abx(Op::LOADK, 2, 0),
            wide_prefix(0, (write >> 8) as u16),
            abc(Op::CALLB, 0, (write & 0xFF) as u8, 2),
            ret(0),
        ],
    );
    f.constants = vec![Constant::Str("x".into())];
    let e = err(&module(f));
    assert_eq!(e.code, "E701");
    assert_eq!(at_pc(&e), Some(2));
}

// ----- the shared operators -----------------------------------------------------------

fn operand_table() -> Vec<Value> {
    let mut m = IndexMap::new();
    m.insert("a".to_string(), Value::Int(1));
    vec![
        Value::Null,
        Value::bool(true),
        Value::bool(false),
        Value::Int(0),
        Value::Int(1),
        Value::Int(-1),
        Value::Int(7),
        Value::Int(i64::MAX),
        Value::Int(i64::MIN),
        Value::float(0.0),
        Value::float(-0.0),
        Value::float(2.5),
        Value::float(f64::NAN),
        Value::float(f64::INFINITY),
        Value::float(f64::NEG_INFINITY),
        Value::str(""),
        Value::str("abc"),
        Value::str("é漢🚬"),
        Value::list(vec![]),
        Value::list(vec![Value::Int(1), Value::str("x")]),
        Value::map(m),
        Value::map(IndexMap::new()),
    ]
}

fn outcome(r: Result<Value, Diagnostic>) -> String {
    match r {
        Ok(v) => format!("{} {}", v.type_name(), v.repr()),
        Err(e) => format!("{} {:?} {} {:?}", e.code, e.kind, e.message, e.span),
    }
}

#[test]
fn the_vm_and_the_interpreter_agree_on_every_operator() {
    let span = Span::new(0, 3, 1, 2); // the line row of pc 0
    let table = operand_table();
    let binops = [
        (Op::ADD, BinOp::Add),
        (Op::SUB, BinOp::Sub),
        (Op::MUL, BinOp::Mul),
        (Op::DIV, BinOp::Div),
        (Op::MOD, BinOp::Rem),
        (Op::EQ, BinOp::Eq),
        (Op::LT, BinOp::Lt),
        (Op::LE, BinOp::Le),
    ];
    let mut compared = 0;
    for (op, bin) in binops {
        let m = binop_module(op);
        for l in &table {
            for r in &table {
                let vm = outcome(exec_with(&m, vec![l.clone(), r.clone()]));
                let shared = outcome(binary(bin, l.clone(), r.clone(), span));
                assert_eq!(vm, shared, "{op} {} {}", l.repr(), r.repr());
                compared += 1;
            }
        }
    }
    // The fused jumps: taken exactly when the shared operator says true,
    // and its error when it errs.
    for (op, bin) in [
        (Op::EQJ, BinOp::Eq),
        (Op::NEJ, BinOp::Ne),
        (Op::LTJ, BinOp::Lt),
        (Op::LEJ, BinOp::Le),
    ] {
        let m = jump_module(abc(op, 0, 1, 2));
        for l in &table {
            for r in &table {
                let vm = outcome(exec_with(&m, vec![l.clone(), r.clone()]));
                let shared = outcome(
                    binary(bin, l.clone(), r.clone(), span)
                        .map(|v| Value::Int(i64::from(v.truthy()))),
                );
                assert_eq!(vm, shared, "{op} {} {}", l.repr(), r.repr());
                compared += 1;
            }
        }
    }
    // Unary: neg is the shared negate, not is truthiness.
    let mut neg = main_fn(2, vec![abc(Op::NEG, 1, 0, 0), ret(1)]);
    neg.arity = 1;
    let mut not = main_fn(2, vec![abc(Op::NOT, 1, 0, 0), ret(1)]);
    not.arity = 1;
    let (neg, not) = (module(neg), module(not));
    for v in &table {
        let vm = outcome(exec_with(&neg, vec![v.clone()]));
        assert_eq!(vm, outcome(negate(v.clone(), span)), "neg {}", v.repr());
        let vm = outcome(exec_with(&not, vec![v.clone()]));
        assert_eq!(
            vm,
            outcome(Ok(Value::bool(!v.truthy()))),
            "not {}",
            v.repr()
        );
        compared += 2;
    }
    // pow is math.pow, called as the tree-walker calls it.
    let pow = crate::stdlib::builtin_catalogue()[catalogue_index("math.pow")];
    let m = binop_module(Op::POW);
    for l in &table {
        for r in &table {
            let vm = outcome(exec_with(&m, vec![l.clone(), r.clone()]));
            let shared = outcome(interp().call_builtin(pow, &[l.clone(), r.clone()], span));
            assert_eq!(vm, shared, "pow {} {}", l.repr(), r.repr());
            compared += 1;
        }
    }
    // The constant forms, over every operand a constant can hold.
    let consts = [
        Constant::Bool(true),
        Constant::Int(0),
        Constant::Int(-1),
        Constant::Int(i64::MAX),
        Constant::Int(i64::MIN),
        Constant::Float(-0.0),
        Constant::Float(f64::NAN),
        Constant::Float(f64::INFINITY),
        Constant::Str(String::new()),
        Constant::Str("é漢".into()),
    ];
    let kops = [
        (Op::ADDK, BinOp::Add),
        (Op::SUBK, BinOp::Sub),
        (Op::MULK, BinOp::Mul),
        (Op::DIVK, BinOp::Div),
        (Op::MODK, BinOp::Rem),
        (Op::EQK, BinOp::Eq),
        (Op::LTK, BinOp::Lt),
        (Op::LEK, BinOp::Le),
    ];
    for (op, bin) in kops {
        for k in &consts {
            let m = binopk_module(op, k.clone());
            for l in &table {
                let vm = outcome(exec_with(&m, vec![l.clone()]));
                let shared = outcome(binary(bin, l.clone(), constant(k), span));
                assert_eq!(vm, shared, "{op} {} {k:?}", l.repr());
                compared += 1;
            }
        }
    }
    assert!(compared >= 8_000, "{compared}");
}

// ----- the step budget ------------------------------------------------------------------

fn row(pc: u32, s: Span) -> LineEntry {
    LineEntry {
        pc,
        span_off: s.start as u32,
        span_len: (s.end - s.start) as u32,
        line_off: s.line - 1,
        col: s.col,
    }
}

fn steps(nest: u8, n: u16) -> Instr {
    Instr::abx(Op::STEPS, nest, n)
}

/// Run `src` on the tree-walker under `budget`: where it stopped (or
/// `None` when it finished) and the steps it counted.
fn walker_stop(src: &str, budget: u64) -> (Option<Diagnostic>, u64) {
    let program = crate::syntax::parse(src).expect("parses");
    let report = crate::check::check(&program, &[]);
    assert!(report.ok(), "{:?}", report.errors);
    let mut i = interp();
    i.set_max_steps(budget);
    let r = i.run_program(&program);
    (r.err(), i.steps())
}

fn vm_stop(m: &Module, budget: u64) -> (Option<Diagnostic>, u64) {
    let stop = |program: &Rc<Program>| {
        let mut i = interp();
        i.set_max_steps(budget);
        let r = run(&mut i, program);
        assert_eq!(i.loop_depth, 0, "the loop depth is given back");
        assert_eq!(i.call_depth_for_tests(), 0, "the call depth is given back");
        (r, i.steps())
    };
    // As today, and through the driver: the same end, the same error
    // at the same place, and the same count of steps.
    let (bare, steps) = stop(&program(m));
    for (d, d_steps) in driven(m, stop) {
        assert_results_agree(&bare, &d);
        assert_eq!(steps, d_steps, "the driven run counted other steps");
    }
    for plan in [TestPlan::WHOLE, TestPlan::SHORT] {
        let (r, r_steps) = recorded(plan, || stop(&program(m)));
        assert_results_agree(&bare, &r);
        assert_eq!(steps, r_steps, "the recorded run counted other steps");
    }
    // And sampled (decision 0004), at two small quanta so that a sample
    // falls at every kind of statement, with recordings asked for by the
    // samples: bare, and through the driver in every style.
    for (quantum, w) in [(7, 3), (61, 16)] {
        let plan = || TestSampling::every(quantum, w);
        let ((r, r_steps), _) = sampled(plan(), || stop(&program(m)));
        assert_results_agree(&bare, &r);
        assert_eq!(steps, r_steps, "the sampled run counted other steps");
        for (d, d_steps) in sampled(plan(), || driven(m, stop)).0 {
            assert_results_agree(&bare, &d);
            assert_eq!(
                steps, d_steps,
                "the sampled, driven run counted other steps"
            );
        }
    }
    (bare.err(), steps)
}

fn same_stop(src: &str, m: &Module) -> u64 {
    let (done, total) = walker_stop(src, 0);
    assert!(done.is_none());
    let (vm_done, vm_total) = vm_stop(m, 0);
    assert!(vm_done.is_none(), "{:?}", vm_done.map(|d| d.message));
    assert_eq!(vm_total, total, "total steps");
    for budget in 1..=total + 1 {
        let (w, ws) = walker_stop(src, budget);
        let (v, vs) = vm_stop(m, budget);
        let key = |d: Option<Diagnostic>| {
            d.map(|d| (d.code, d.kind, d.message, d.hint, d.line, d.col, d.span))
        };
        assert_eq!(key(v), key(w), "budget {budget}");
        assert_eq!(vs, ws, "steps at budget {budget}");
    }
    total
}

#[test]
fn the_step_budget_stops_at_the_same_step() {
    let src = "roll i = 0\nwhile i < 3 {\n  i = i + 1\n}\n";
    let ast = crate::syntax::parse(src).expect("parses");
    let roll = ast.body[0].span();
    let (wh, assign) = match &ast.body[1] {
        Stmt::While { span, body, .. } => (*span, body.stmts[0].span()),
        _ => panic!("a while"),
    };
    let mut f = BcFunction::empty_main();
    f.reg_count = 3;
    f.span_base = SpanBase {
        byte_offset: 0,
        line: 1,
        col: 1,
    };
    f.constants = vec![Constant::Int(1)];
    f.instrs = vec![
        steps(0, 1), // 0: `roll i = 0`
        Instr::asbx(Op::LOADINT, 0, 0),
        steps(0, 1), // 2: the `while` statement
        steps(1, 0), // 3: in the loop from here
        Instr::asbx(Op::LOADINT, 1, 3),
        abc(Op::LT, 2, 0, 1),
        Instr::asbx(Op::TESTN, 2, 4), // 6 -> 11
        steps(1, 1),                  // 7: one turn of the loop
        steps(1, 1),                  // 8: `i = i + 1`
        abc(Op::ADDK, 0, 0, 0),
        Instr::asbx(Op::LOOP, 0, -7), // 10 -> 4
        steps(0, 0),                  // 11: out of the loop
        ret(0),
    ];
    f.lines = vec![row(0, roll), row(2, wh), row(7, wh), row(8, assign)];
    let total = same_stop(src, &module(f));
    assert_eq!(total, 8);
}

#[test]
fn the_step_budget_inside_a_call_from_a_loop_says_loop() {
    let src = "pull f(x) {\n  snuff x + 1\n}\nroll i = 0\nwhile i < 2 {\n  i = f(i)\n}\n";
    let ast = crate::syntax::parse(src).expect("parses");
    let snuff = match &ast.body[0] {
        Stmt::Pull(decl) => decl.body.stmts[0].span(),
        _ => panic!("a pull"),
    };
    let roll = ast.body[1].span();
    let (wh, assign) = match &ast.body[2] {
        Stmt::While { span, body, .. } => (*span, body.stmts[0].span()),
        _ => panic!("a while"),
    };
    let base = SpanBase {
        byte_offset: 0,
        line: 1,
        col: 1,
    };
    let mut child = child_fn("f", 1, 2, vec![steps(0, 1), abc(Op::ADDK, 1, 0, 0), ret(1)]);
    child.constants = vec![Constant::Int(1)];
    child.span_base = base;
    child.lines = vec![row(0, snuff)];
    let mut f = BcFunction::empty_main();
    f.reg_count = 6;
    f.span_base = base;
    f.instrs = vec![
        Instr::abx(Op::CLOSURE, 3, 0), // 0: the hoisted pull
        steps(0, 1),                   // 1: `roll i = 0`
        Instr::asbx(Op::LOADINT, 0, 0),
        steps(0, 1), // 3: the `while`
        steps(1, 0), // 4
        Instr::asbx(Op::LOADINT, 1, 2),
        abc(Op::LT, 2, 0, 1),
        Instr::asbx(Op::TESTN, 2, 7), // 7 -> 15
        steps(1, 1),                  // 8: one turn
        steps(1, 1),                  // 9: `i = f(i)`
        abc(Op::MOV, 4, 3, 0),
        abc(Op::MOV, 5, 0, 0),
        abc(Op::CALL, 4, 1, 0),
        abc(Op::MOV, 0, 4, 0),
        Instr::asbx(Op::LOOP, 0, -10), // 14 -> 5
        steps(0, 0),                   // 15
        ret(0),
    ];
    f.lines = vec![row(1, roll), row(3, wh), row(8, wh), row(9, assign)];
    f.children = vec![child];
    let m = module(f);
    let total = same_stop(src, &m);
    assert_eq!(total, 8);
    // Budget 4 stops on the fifth step: in `f`, on its `snuff`, and the run
    // was in a loop.
    let (d, _) = vm_stop(&m, 4);
    let d = d.expect("stopped");
    assert_eq!(d.code, "E515");
    assert_eq!(d.span, Some(snuff));
    assert!(
        d.message.starts_with("your loop never ends"),
        "{}",
        d.message
    );
}

#[test]
fn a_steps_charge_stops_on_its_own_line() {
    let f = main_fn(1, vec![steps(0, 3), abc(Op::LOADNULL, 0, 0, 0), ret(0)]);
    let m = module(f);
    let mut i = interp();
    i.set_max_steps(2);
    let e = run(&mut i, &program(&m)).err().expect("an error");
    assert_eq!(e.code, "E515");
    assert_eq!(e.message, "the script needs more than 2 steps");
    assert_eq!(at_pc(&e), Some(0));
    assert_eq!(i.steps(), 3);
}

#[test]
fn the_countdown_tracks_the_budget_through_every_writer() {
    // The invariant `left == stop_from_max(max_steps).saturating_sub(steps())`
    // is kept by every writer in the crate but the two fast arms, which
    // write `left` only; the count is derived (`steps() == base - left`).
    let check = |i: &Interp, want_left: u64, want_steps: u64, label: &str| {
        assert_eq!(i.left, want_left, "{label}: left");
        assert_eq!(i.steps(), want_steps, "{label}: steps()");
        i.debug_check_left();
    };
    let mut i = Interp::new(Kernel::ephemeral(Mode::Run));
    // Construction: default budget; the count is zero whether or not a
    // budget is set.
    assert!(i.max_steps() > 0, "default budget is set");
    check(&i, i.max_steps(), 0, "after new (default budget)");
    // No budget: `left` is `u64::MAX` and the count is still zero.
    i.set_max_steps(0);
    check(&i, u64::MAX, 0, "no budget, steps 0");
    // Budget M with the count at zero: `left == M`.
    i.set_max_steps(100);
    check(&i, 100, 0, "budget 100, steps 0");
    // tick advances the count by one and takes one from the countdown.
    i.tick(Span::default()).expect("tick 1");
    check(&i, 99, 1, "after one tick");
    // add_steps(n): bulk count, bulk take.
    i.add_steps(10);
    check(&i, 89, 11, "after add_steps(10)");
    // set_steps(s): absolute set, `left` and `base` recomputed.
    i.set_steps(50);
    check(&i, 50, 50, "after set_steps(50)");
    // set_max_steps mid-run: `left` follows, the count is kept.
    i.set_max_steps(200);
    check(&i, 150, 50, "after raising the budget to 200");
    i.set_max_steps(30);
    check(&i, 0, 50, "after lowering the budget below the count");
    i.set_max_steps(0);
    check(&i, u64::MAX - 50, 50, "after disabling the budget");

    // ----- the boundary at a budget of M --------------------------------
    // M + 1 ticks: the first M succeed, the next raises E515 with M + 1
    // steps counted (the step that overspends is counted). The invariant
    // holds at every state.
    const M: u64 = 7;
    i = Interp::new(Kernel::ephemeral(Mode::Run));
    i.set_max_steps(M);
    for step in 1..=M {
        i.tick(Span::default()).expect("inside the budget");
        check(&i, M - step, step, &format!("after tick {step}"));
    }
    let past = i.tick(Span::default()).expect_err("E515 at M+1");
    assert_eq!(past.code, "E515", "tick at M+1 raises E515");
    check(&i, 0, M + 1, "after tick M+1 (caught E515 state)");
    // Every later tick raises again, each counting its step.
    let again = i.tick(Span::default()).expect_err("still raising");
    assert_eq!(again.code, "E515");
    check(&i, 0, M + 2, "two overspent, still at `left == 0`");

    // Fast arm of Bx = 1 (one STEPS per step), M steps.
    i = Interp::new(Kernel::ephemeral(Mode::Run));
    i.set_max_steps(M);
    for step in 1..=M {
        assert!(i.left >= 1, "the fast arm would take this one");
        i.left -= 1; // what the fast arm writes
        check(&i, M - step, step, &format!("after fast-arm 1 step {step}"));
    }
    assert_eq!(i.left, 0, "the fast arm hands to the general path at M+1");

    // Fast arm of Bx = M (one STEPS that covers the whole budget).
    i = Interp::new(Kernel::ephemeral(Mode::Run));
    i.set_max_steps(M);
    assert!(i.left >= M, "the fast arm would take this one");
    i.left -= M;
    check(&i, 0, M, "after fast-arm Bx=M");

    // A paired-steps NOP of 3 (Bx=1 + Bx=2), budget M=3.
    i = Interp::new(Kernel::ephemeral(Mode::Run));
    i.set_max_steps(3);
    assert!(i.left >= 3, "a pair of 3 fits in a budget of 3");
    i.left -= 3;
    check(&i, 0, 3, "after a paired steps of 3");

    // The no-budget starting state after `set_max_steps(0)` on a fresh
    // interp: `left == u64::MAX`, `steps() == 0`.
    i = Interp::new(Kernel::ephemeral(Mode::Run));
    i.set_max_steps(0);
    check(&i, u64::MAX, 0, "no budget, fresh");
}

#[test]
fn the_general_steps_arm_counts_down_as_the_fast_arms_do() {
    // A function whose registers carry a cell runs every `steps` on the
    // general arm. One made of `steps` of 1, 3 and 200 is held to the
    // tree-walker under every budget: the count after each of its
    // instructions (the function is run up to and with each `steps` in
    // turn), the countdown, and where E515 is raised.
    const CHARGES: [u16; 3] = [1, 3, 200];
    let upto = |k: usize| {
        let mut code = vec![abc(Op::CELLNEW, 0, 0, 0)];
        code.extend(CHARGES.iter().take(k).map(|n| steps(0, *n)));
        code.extend([abc(Op::LOADNULL, 0, 0, 0), ret(0)]);
        module(main_fn(1, code))
    };
    // A script of `n` statements: the tree-walker counts a step for each.
    let script = |n: u64| {
        let mut src = String::from("roll x = 0\n");
        for _ in 1..n {
            src.push_str("x = x + 1\n");
        }
        src
    };
    let total: u64 = CHARGES.iter().map(|n| u64::from(*n)).sum();
    for k in 1..=CHARGES.len() {
        let m = upto(k);
        let p = program(&m);
        let after: u64 = CHARGES.iter().take(k).map(|n| u64::from(*n)).sum();
        let src = script(after);
        let (done, counted) = walker_stop(&src, 0);
        assert!(done.is_none());
        assert_eq!(counted, after, "the script's steps");
        // Budget 0 is none.
        for budget in 0..=total + 1 {
            let label = format!("{k} `steps`, budget {budget}");
            let (w, w_steps) = walker_stop(&src, budget);
            let mut i = interp();
            i.set_max_steps(budget);
            let r = run(&mut i, &p);
            assert!(
                p.funcs.get(0).is_some_and(|f| !f.plain),
                "the function's registers carry a cell"
            );
            assert_eq!(i.steps(), w_steps, "{label}: the count");
            let stop = if budget == 0 { u64::MAX } else { budget };
            assert_eq!(i.left, stop.saturating_sub(w_steps), "{label}: left");
            i.debug_check_left();
            let code = |e: Option<&Diagnostic>| e.map(|e| e.code);
            assert_eq!(code(r.as_ref().err()), code(w.as_ref()), "{label}");
            if let Err(e) = &r {
                assert_eq!(e.code, "E515", "{label}");
                assert_eq!(w_steps, budget + 1, "{label}: the step past the budget");
                // Raised at the `steps` that holds the step past the budget.
                let mut held = 0;
                let at = CHARGES.iter().position(|n| {
                    held += u64::from(*n);
                    held > budget
                });
                assert_eq!(at_pc(e), at.map(|at| at as u32 + 1), "{label}");
            }
            // And with each style of body and each plan of recordings.
            let (v, v_steps) = vm_stop(&m, budget);
            assert_eq!(v_steps, w_steps, "{label}: the count in every style");
            assert_eq!(code(v.as_ref()), code(w.as_ref()), "{label}: every style");
        }
    }
}

#[test]
fn the_general_steps_arm_goes_on_at_the_next_instruction_where_the_count_ends() {
    // With no budget the countdown still comes to zero, 2^64 steps in. A
    // count three short of that: the `steps` of 3 is held, and the `steps`
    // of 1 and of 200 are not (`left < n`). With no budget those two
    // count what the count can still hold and the run goes on at the
    // instruction after each: the `loadint` between them runs, and the
    // `ret` after the second returns what it loaded.
    let code = vec![
        abc(Op::CELLNEW, 0, 0, 0),
        steps(0, 3),
        steps(0, 1),
        Instr::asbx(Op::LOADINT, 0, 7),
        steps(0, 200),
        ret(0),
    ];
    let m = module(main_fn(1, code));
    let p = program(&m);
    let mut i = interp();
    i.set_max_steps(0);
    i.set_steps(u64::MAX - 3);
    assert_eq!(i.left, 3);
    let r = run(&mut i, &p);
    assert!(
        p.funcs.get(0).is_some_and(|f| !f.plain),
        "the function's registers carry a cell"
    );
    match r {
        Ok(Value::Int(7)) => {}
        Ok(v) => panic!("returned {}", v.repr()),
        Err(e) => panic!("raised {} {}", e.code, e.message),
    }
    assert_eq!(i.steps(), u64::MAX);
    assert_eq!(i.left, 0);
    i.debug_check_left();
}

#[test]
fn a_fast_steps_with_left_at_zero_goes_to_the_general_path() {
    // The countdown says "the general path takes the next one" by the
    // simple expedient of `left == 0`. This happens after a budget is
    // lowered under the count, or after a caught `E515` where `tick`
    // saturated `left`. The fast arm returns `None`, the general arm
    // raises `E515` with the tree-walker's position.
    let f = main_fn(1, vec![steps(0, 1), ret(0)]);
    let m = module(f);
    let prog = program(&m);
    prog.ready(0, Span::default()).expect("ready");
    let proto = prog.funcs.get(0).expect("the main function");
    let d = proto.code[0].expect("a decoded instruction");

    let mut regs: Box<Window> = Box::new(std::array::from_fn(|_| Value::Null));
    let mut i = interp();
    i.set_max_steps(5);
    i.set_steps(10);
    assert_eq!(i.left, 0, "the budget was lowered below the count");
    assert_eq!(i.steps(), 10, "the count is 10");
    let mut f = Frame::new(0, 0, 0, NO_UPVALUES, 0, 0);
    let out = fast_one(&mut *regs, &mut i, &mut f, proto, &d, &[]);
    assert!(
        out.is_none(),
        "the fast arm should hand to the general path"
    );
    assert_eq!(
        (i.steps(), i.left),
        (10, 0),
        "neither moves on the hand-off"
    );
}

// ----- loading -------------------------------------------------------------------------

#[test]
fn an_unknown_builtin_index_is_refused_at_load() {
    let n = crate::stdlib::builtin_catalogue().len();
    let f = main_fn(
        1,
        vec![
            abc(Op::LOADNULL, 0, 0, 0),
            wide_prefix(0, (n >> 8) as u16),
            abc(Op::CALLB, 0, (n & 0xFF) as u8, 0),
            ret(0),
        ],
    );
    let m = module(f);
    let v = verify_module(&m).expect("the verifier accepts any index");
    let e = load(v).err().expect("refused");
    assert_eq!(e.code, "E1050");
    assert_eq!(
        e.message,
        "the program's bytecode does not verify: unknown-builtin at fn0+1"
    );
    // In a child function, the error names the child.
    let mut f = main_fn(1, vec![abc(Op::LOADNULL, 0, 0, 0), ret(0)]);
    let mut child = child_fn("c", 0, 1, vec![abc(Op::CALLB, 0, 0, 0), ret(0)]);
    child.instrs[0] = abc(Op::NOP, 0, 0, 0);
    f.children = vec![child.clone(), {
        let mut c = child;
        c.instrs = vec![wide_prefix(0, 0xFF), abc(Op::CALLB, 0, 0xFF, 0), ret(0)];
        c
    }];
    let m = module(f);
    let e = load(verify_module(&m).expect("verifies"))
        .err()
        .expect("refused");
    assert_eq!(
        e.message,
        "the program's bytecode does not verify: unknown-builtin at fn2+0"
    );
}

#[test]
fn an_unknown_burn_op_kind_is_refused_at_load() {
    let mut f = main_fn(4, vec![abc(Op::BURN_OP, 0, 0, 0x1F), ret(0)]);
    f.requires_burn = true;
    f.constants = vec![Constant::Str("fs.write_text".into())];
    let m = module(f);
    let e = load(verify_module(&m).expect("verifies"))
        .err()
        .expect("refused");
    assert_eq!(e.code, "E1050");
    assert_eq!(
        e.message,
        "the program's bytecode does not verify: unknown-burn-op at fn0+0"
    );
}

#[test]
fn an_unverified_module_cannot_be_run() {
    // The VM's only entries take a `Verified` (for `load`) or a `Program`
    // made by `load`; `Verified` has no constructor but the verifier (its
    // compile-fail doc test in cig-bytecode shows the field is private).
    let _entry: fn(Verified<'_>) -> Result<Rc<Program>, Diagnostic> = load;
    let mut m = module(main_fn(1, vec![ret(0)]));
    m.main.instrs.clear();
    let e = verify_module(&m).expect_err("an empty function does not verify");
    let d = refusal(&e);
    assert_eq!(d.code, "E1050");
    assert!(
        d.message
            .starts_with("the program's bytecode does not verify: empty-function"),
        "{}",
        d.message
    );
}

// ----- what is left ---------------------------------------------------------------------

/// The instructions the VM runs.
const BUILT: [Op; 76] = [
    Op::NOP,
    Op::MOV,
    Op::LOADK,
    Op::LOADNULL,
    Op::LOADBOOL,
    Op::LOADINT,
    Op::ADD,
    Op::SUB,
    Op::MUL,
    Op::DIV,
    Op::MOD,
    Op::POW,
    Op::NEG,
    Op::ADDK,
    Op::SUBK,
    Op::MULK,
    Op::DIVK,
    Op::MODK,
    Op::POWK,
    Op::EQ,
    Op::LT,
    Op::LE,
    Op::NOT,
    Op::EQK,
    Op::LTK,
    Op::LEK,
    Op::EQJ,
    Op::LTJ,
    Op::LEJ,
    Op::NEJ,
    Op::JMP,
    Op::TEST,
    Op::TESTN,
    Op::TESTSET,
    Op::LOOP,
    Op::CALL,
    Op::CALLF,
    Op::CALLB,
    Op::RET,
    Op::TAILCALL,
    Op::FORPREP,
    Op::FORLOOP,
    Op::ITERPREP,
    Op::ITERNEXT,
    Op::NEWLIST,
    Op::NEWMAP,
    Op::GETFIELD,
    Op::SETFIELD,
    Op::GETINDEX,
    Op::SETINDEX,
    Op::APPENDLIST,
    Op::INSERTMAP,
    Op::INTERP,
    Op::CALLM,
    Op::CALLB_L,
    Op::CALLM_L,
    Op::INTERP_L,
    Op::LISTOF,
    Op::MAPOF,
    Op::GETUP,
    Op::SETUP,
    Op::CELLNEW,
    Op::CELLGET,
    Op::CELLSET,
    Op::EXHALE,
    Op::LOADG,
    Op::TRY_ENTER,
    Op::TRY_LEAVE,
    Op::THROW,
    Op::BURN_ENTER,
    Op::BURN_OP,
    Op::BURN_LEAVE,
    Op::COMP_ENTER,
    Op::COMP_LEAVE,
    Op::PACK,
    Op::CHAIN_MAKE,
];

#[test]
fn every_instruction_is_built() {
    // NOT_BUILT stays, empty: it is a public entry point, and an opcode a
    // later format adds goes on it until the VM runs it.
    assert!(NOT_BUILT.is_empty());
    for byte in 0..=255u8 {
        let Some(op) = Op::from_byte(byte) else {
            continue;
        };
        let built = BUILT.contains(&op) || matches!(op, Op::CLOSURE | Op::STEPS | Op::WIDE);
        assert!(built, "{op} is not built");
    }
}

// ----- safety ----------------------------------------------------------------------------

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: u64) -> u64 {
        if n == 0 {
            0
        } else {
            self.next() % n
        }
    }
}

const SAFE_BUILTINS: [&str; 16] = [
    "len",
    "str",
    "repr",
    "int",
    "float",
    "bool",
    "type_of",
    "math.abs",
    "math.min",
    "math.max",
    "math.floor",
    "math.ceil",
    "math.round",
    "math.sqrt",
    "math.pow",
    "math.clamp",
];

/// The catalogue indexes of [`SAFE_BUILTINS`] a one-word `callb` can name:
/// looked up once, since each look builds the catalogue.
fn safe_builtins() -> &'static [u8] {
    static SAFE: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    SAFE.get_or_init(|| {
        SAFE_BUILTINS
            .iter()
            .filter_map(|n| u8::try_from(catalogue_index(n)).ok())
            .collect()
    })
}

/// Give every function of a random module its table of callees, and most
/// of its `callf`s an entry, a count and a window the verifier takes. An
/// entry is mostly a function after this one in the module that can be
/// called by index (a pull with no upvalues), else any function but one
/// before it that can, and once in 64 the index past the last, which
/// refuses its function whatever names it. A `callf` is mostly given an
/// entry it can call where the table has one, with the callee's count and
/// its window at the frame's top (so the call leaves no register undefined
/// but its own arguments); the rest stay as they were made, and are
/// refused by each rule in turn. None calls its own function or one before
/// it: a random module has no recursion, where no `steps` need stand on
/// the way round and a handler that caught the depth's limit could go
/// round again. Half the modules are given a last function that can always
/// be called so, and half the functions that can call one a `callf` that
/// verifies.
fn wire_callfs(rng: &mut Rng, main: &mut BcFunction) {
    fn heads(f: &BcFunction, out: &mut Vec<(bool, u16)>) {
        out.push((f.kind == FuncKind::Pull && f.upvalues.is_empty(), f.arity));
        for c in &f.children {
            heads(c, out);
        }
    }
    fn wire(rng: &mut Rng, f: &mut BcFunction, at: &mut usize, heads: &[(bool, u16)]) {
        let me = *at;
        *at += 1;
        let later: Vec<u32> = (me + 1..heads.len())
            .filter(|i| heads[*i].0)
            .map(|i| i as u32)
            .collect();
        // The top level is always among these: no `callf` can name it.
        let other: Vec<u32> = (0..heads.len())
            .filter(|i| *i > me || !heads[*i].0)
            .map(|i| i as u32)
            .collect();
        for _ in 0..rng.below(4) {
            f.callees.push(match rng.below(64) {
                0 => heads.len() as u32,
                n if n % 8 != 0 && !later.is_empty() => {
                    later[rng.below(later.len() as u64) as usize]
                }
                _ => other[rng.below(other.len() as u64) as usize],
            });
        }
        // A `wide` is followed by a `mov` here: every other word is an
        // instruction's first.
        let good: Vec<(u8, u16)> = f
            .callees
            .iter()
            .enumerate()
            .filter_map(|(k, c)| {
                let (can, arity) = *heads.get(*c as usize)?;
                can.then_some((k as u8, arity))
            })
            .collect();
        for i in f.instrs.iter_mut() {
            if i.op() != Some(Op::CALLF) || good.is_empty() || rng.below(8) == 0 {
                continue;
            }
            let (k, arity) = good[rng.below(good.len() as u64) as usize];
            let top = f.reg_count.checked_sub(1 + u32::from(arity));
            let a = match top {
                Some(top) if rng.below(4) != 0 => top as u8,
                _ => i.a(),
            };
            *i = abc(Op::CALLF, a, arity as u8, k);
        }
        // A module verifies only when every instruction of every function
        // does, which few with a `callf` made by chance do. So in half the
        // functions that can call one by index, an instruction that only
        // writes its register becomes such a call, its window at the
        // frame's top.
        if !good.is_empty() && rng.below(2) == 0 {
            let plain: Vec<usize> = cig_bytecode::instr::walk(&f.instrs)
                .map_while(Result::ok)
                .filter(|d| {
                    use Op::*;
                    let writes = [
                        NOP, MOV, LOADK, LOADNULL, LOADBOOL, LOADINT, NOT, NEG, EQ, LT, LE, ADD,
                        SUB, MUL,
                    ];
                    !d.wide && writes.contains(&d.op)
                })
                .map(|d| d.pc as usize)
                .collect();
            let (k, arity) = good[rng.below(good.len() as u64) as usize];
            let top = f.reg_count.checked_sub(1 + u32::from(arity));
            if let (Some(top), false) = (top, plain.is_empty()) {
                let pc = plain[rng.below(plain.len() as u64) as usize];
                f.instrs[pc] = abc(Op::CALLF, top as u8, arity as u8, k);
            }
        }
        for c in &mut f.children {
            wire(rng, c, at, heads);
        }
    }
    // Few random modules with a child verify, so half the modules get one
    // that always does, last in the module: a pull of up to two arguments
    // that returns its first, or 7.
    if rng.below(2) == 0 {
        let arity = rng.below(3) as u16;
        let regs = u32::from(arity) + 1;
        let code = vec![Instr::asbx(Op::LOADINT, arity as u8, 7), ret(0)];
        main.children.push(child_fn("leaf", arity, regs, code));
    }
    let mut all = Vec::new();
    heads(main, &mut all);
    wire(rng, main, &mut 0, &all);
}

/// A random function: registers, constants, children (`depth` levels)
/// that capture from it, a handler table, and code whose jumps go forward,
/// except a `loop` back to a `steps` that charges, so every cycle spends
/// budget. `parent` is the enclosing function's register and upvalue
/// counts. The top level's (`depth` 0) comes with every function's table
/// of callees ([`wire_callfs`]).
fn random_fn(rng: &mut Rng, depth: u32, arity: u16, parent: Option<(u32, usize)>) -> BcFunction {
    let ops: Vec<Op> = (0..=255u8).filter_map(Op::from_byte).collect();
    let regs = 1 + rng.below(8) as u32;
    let mut f = BcFunction::empty_main();
    f.kind = if depth == 0 {
        FuncKind::Main
    } else {
        FuncKind::Pull
    };
    f.name = format!("f{depth}");
    f.reg_count = regs.max(u32::from(arity));
    f.arity = arity;
    if let Some((regs, ups)) = parent {
        for _ in 0..rng.below(3) {
            let local = ups == 0 || rng.below(2) == 0;
            f.upvalues.push(if local {
                UpvalDesc {
                    kind: UpvalKind::ParentLocal,
                    index: rng.below(u64::from(regs)) as u16,
                }
            } else {
                UpvalDesc {
                    kind: UpvalKind::ParentUpvalue,
                    index: rng.below(ups as u64) as u16,
                }
            });
        }
    }
    // Names for getfield, setfield and callm; `loadg` names K0 to K3 (a
    // builtin, a name the prelude does not have, a module, `args`).
    f.constants.push(Constant::Str("len".into()));
    f.constants.push(Constant::Str("a".into()));
    f.constants.push(Constant::Str("math".into()));
    f.constants.push(Constant::Str("args".into()));
    // `burn.op` callees, K4 and K5.
    f.constants.push(Constant::Str("fs.write_text".into()));
    f.constants.push(Constant::Str("fs.mkdir".into()));
    f.requires_burn = rng.below(4) == 0;
    for _ in 0..rng.below(4) {
        f.regions.push(BurnRegion {
            class: rng.below(2) as u8,
            // No label, `K1` ("a"), or a register (sometimes past the frame).
            label: match rng.below(3) {
                0 => RegionLabel::None,
                1 => RegionLabel::Const(1),
                _ => RegionLabel::Reg(rng.below(u64::from(f.reg_count) + 1) as u32),
            },
        });
    }
    for _ in 0..rng.below(5) {
        f.constants.push(match rng.below(4) {
            0 => Constant::Bool(rng.below(2) == 0),
            1 => Constant::Int((rng.next() as i64) >> (40 + rng.below(24))),
            2 => Constant::Float(f64::from_bits(rng.next())),
            _ => Constant::Str("s".repeat(rng.below(4) as usize)),
        });
    }
    if depth < 2 {
        for _ in 0..rng.below(3) {
            let a = rng.below(3) as u16;
            let here = (f.reg_count, f.upvalues.len());
            f.children.push(random_fn(rng, depth + 1, a, Some(here)));
        }
    }
    // Operand lists for the list forms. List 0 is a map's: `K1` ("a")
    // and a register. The rest are registers of the frame and constants
    // of the pool, and once in 64 a list that refuses its function
    // whatever names it: an operand past the frame or the pool, or none.
    f.lists.push(vec![
        cig_bytecode::Operand::Const(1),
        cig_bytecode::Operand::Reg(0),
    ]);
    for _ in 0..rng.below(4) {
        let past = u64::from(rng.below(64) == 0);
        let len = match past {
            1 if rng.below(3) == 0 => 0,
            _ => 1 + rng.below(5),
        };
        let list = (0..len)
            .map(|_| match rng.below(3) {
                0 => {
                    let k = rng.below(f.constants.len() as u64 + past);
                    cig_bytecode::Operand::Const(k as u16)
                }
                _ => {
                    let r = rng.below(u64::from(f.reg_count) + past);
                    cig_bytecode::Operand::Reg(r as u16)
                }
            })
            .collect();
        f.lists.push(list);
    }
    let n = 1 + rng.below(24) as usize;
    let n_handlers = rng.below(4);
    let reg = |rng: &mut Rng| rng.below(u64::from(f.reg_count) + 1) as u8;
    let safe = safe_builtins();
    let mut code: Vec<Instr> = Vec::new();
    let mut loop_heads: Vec<usize> = Vec::new();
    let mut burn_rows: Vec<RegionRow> = Vec::new();
    if !f.upvalues.is_empty() && rng.below(3) == 0 {
        // Every upvalue instruction once, on operands that verify.
        let u = rng.below(f.upvalues.len() as u64) as u8;
        code = vec![
            abc(Op::GETUP, 0, u, 0),
            abc(Op::CELLNEW, 0, 0, 0),
            abc(Op::CELLSET, u, 0, 0),
            abc(Op::CELLGET, 0, u, 0),
            abc(Op::SETUP, u, 0, 0),
        ];
    }
    while code.len() < n {
        let pc = code.len();
        let left = (n - pc) as u64;
        let op = ops[rng.below(ops.len() as u64) as usize];
        let fwd = |rng: &mut Rng| rng.below(left) as i16;
        match op {
            Op::WIDE => {
                code.push(wide_prefix(0, 0));
                code.push(abc(Op::MOV, reg(rng), reg(rng), 0));
            }
            Op::STEPS => {
                loop_heads.push(pc);
                code.push(steps(rng.below(2) as u8, 1 + rng.below(2) as u16));
            }
            Op::LOOP | Op::JMP if !loop_heads.is_empty() && rng.below(2) == 0 => {
                let head = loop_heads[rng.below(loop_heads.len() as u64) as usize];
                code.push(Instr::asbx(op, 0, head as i16 - pc as i16 - 1));
            }
            Op::LOOP | Op::JMP => code.push(Instr::asbx(op, 0, fwd(rng))),
            Op::TEST | Op::TESTN | Op::FORPREP | Op::FORLOOP | Op::ITERNEXT => {
                code.push(Instr::asbx(op, reg(rng), fwd(rng)))
            }
            Op::EQJ | Op::LTJ | Op::LEJ | Op::NEJ | Op::TESTSET => {
                code.push(abc(op, reg(rng), reg(rng), fwd(rng) as u8))
            }
            Op::LOADINT => code.push(Instr::asbx(op, reg(rng), rng.next() as i16)),
            Op::LOADK | Op::CLOSURE => code.push(Instr::abx(op, reg(rng), rng.below(4) as u16)),
            Op::BURN_ENTER => {
                // A burn as a lowering writes it, with its row: mostly a
                // region that is there, with its own class; sometimes a `nop`
                // that positions the label, an op, and a way out by a jump
                // (`burn.leave` then `jmp` past the burn's end).
                let r = rng.below(f.regions.len() as u64 + 1) as usize;
                let class = f.regions.get(r).map_or(0, |g| g.class);
                let start = code.len() as u32;
                code.push(Instr::abx(op, class, r as u16));
                if rng.below(2) == 0 {
                    code.push(abc(Op::NOP, 0, 0, 0));
                }
                if rng.below(2) == 0 {
                    code.push(abc(Op::BURN_OP, reg(rng), 4, 1 << 4));
                }
                if rng.below(2) == 0 {
                    code.push(Instr::asbx(Op::TEST, reg(rng), 2));
                    code.push(abc(Op::BURN_LEAVE, 0, 0, 0));
                    code.push(Instr::asbx(Op::JMP, 0, 1));
                }
                code.push(abc(Op::BURN_LEAVE, 0, 0, 0));
                burn_rows.push(RegionRow {
                    pc_start: start,
                    pc_end: code.len() as u32,
                    region: r as u32,
                });
            }
            Op::BURN_OP => {
                let callee = 4 + rng.below(2) as u8;
                let kind = if callee == 4 { 0 } else { 5 };
                let n = rng.below(3) as u8;
                code.push(abc(op, reg(rng), callee, n << 4 | kind));
            }
            Op::COMP_ENTER => code.push(abc(op, reg(rng), rng.below(4) as u8, rng.below(4) as u8)),
            Op::TRY_ENTER => code.push(Instr::abx(op, 0, rng.below(n_handlers + 1) as u16)),
            Op::TRY_LEAVE => code.push(abc(op, rng.below(2) as u8, 0, 0)),
            Op::LOADG => code.push(Instr::abx(op, reg(rng), rng.below(5) as u16)),
            Op::CALLB => {
                let b = safe[rng.below(safe.len() as u64) as usize];
                code.push(abc(op, reg(rng), b, rng.below(3) as u8));
            }
            // `K` in a table of up to three entries, filled in when the
            // whole module is made.
            Op::CALLF => code.push(abc(op, reg(rng), rng.below(3) as u8, rng.below(3) as u8)),
            // A list form: a list of the function's, or once in a while
            // the index past its table. `mapof` mostly names list 0, the
            // one list made for a map.
            Op::CALLB_L => {
                let b = safe[rng.below(safe.len() as u64) as usize];
                let past = u64::from(rng.below(8) == 0);
                let l = rng.below(f.lists.len() as u64 + past);
                code.push(abc(op, reg(rng), b, l as u8));
            }
            Op::CALLM_L => {
                let past = u64::from(rng.below(8) == 0);
                let l = rng.below(f.lists.len() as u64 + past);
                code.push(abc(op, reg(rng), rng.below(2) as u8, l as u8));
            }
            Op::INTERP_L | Op::LISTOF => {
                let past = u64::from(rng.below(8) == 0);
                let l = rng.below(f.lists.len() as u64 + past);
                code.push(abc(op, reg(rng), l as u8, 0));
            }
            Op::MAPOF => {
                let l = match rng.below(4) {
                    0 => rng.below(f.lists.len() as u64 + 1),
                    _ => 0,
                };
                code.push(abc(op, reg(rng), l as u8, 0));
            }
            Op::GETFIELD | Op::CALLM => {
                let k = rng.below(2) as u8;
                let (b, c) = if op == Op::GETFIELD {
                    (reg(rng), k)
                } else {
                    (k, rng.below(3) as u8)
                };
                code.push(abc(op, reg(rng), b, c));
            }
            Op::SETFIELD => code.push(abc(op, reg(rng), rng.below(2) as u8, reg(rng))),
            Op::GETUP | Op::CELLGET => {
                let u = rng.below(f.upvalues.len() as u64 + 1) as u8;
                code.push(abc(op, reg(rng), u, 0));
            }
            Op::SETUP | Op::CELLSET => {
                let u = rng.below(f.upvalues.len() as u64 + 1) as u8;
                code.push(abc(op, u, reg(rng), 0));
            }
            _ => code.push(abc(
                op,
                reg(rng),
                rng.below(u64::from(f.reg_count) + 2) as u8,
                rng.below(u64::from(f.reg_count) + 2) as u8,
            )),
        }
    }
    code.push(ret(0));
    // Handlers: a range, then a catch and a finally after it (sometimes
    // the same pc: a try with no catch), on first-word pcs.
    let starts: Vec<u32> = cig_bytecode::first_word_pcs(&code)
        .map(|p| p.iter().collect())
        .unwrap_or_default();
    let pick = |rng: &mut Rng, from: u32| -> u32 {
        let later: Vec<u32> = starts.iter().copied().filter(|p| *p >= from).collect();
        later
            .get(rng.below(later.len() as u64) as usize)
            .copied()
            .unwrap_or(from)
    };
    for _ in 0..n_handlers {
        let start = pick(rng, 0);
        let end = pick(rng, start + 1).max(start + 1);
        let handler_pc = pick(rng, end);
        let finally_pc = match rng.below(3) {
            0 => RESERVED_U32,
            1 => handler_pc,
            _ => pick(rng, end),
        };
        f.handlers.push(HandlerEntry {
            pc_start: start,
            pc_end: end,
            handler_pc,
            catch_reg: if rng.below(3) == 0 {
                RESERVED_U32
            } else {
                rng.below(u64::from(f.reg_count)) as u32
            },
            finally_pc,
        });
    }
    if !f.regions.is_empty() {
        for _ in 0..rng.below(3) {
            let start = pick(rng, 0);
            let end = pick(rng, start + 1).max(start + 1);
            // A random row that names a region rarely fits the burn rules;
            // most are the sentinel, outside every burn.
            let region = if rng.below(8) == 0 {
                rng.below(f.regions.len() as u64) as u32
            } else {
                RESERVED_U32
            };
            f.region_rows.push(RegionRow {
                pc_start: start,
                pc_end: end,
                region,
            });
        }
    }
    f.region_rows.extend(burn_rows);
    f.lines = (0..code.len() as u32)
        .map(|pc| LineEntry {
            pc,
            span_off: pc,
            span_len: 1,
            line_off: pc,
            col: 1,
        })
        .collect();
    f.instrs = code;
    if depth == 0 {
        wire_callfs(rng, &mut f);
    }
    f
}

fn has_handlers(f: &BcFunction) -> bool {
    !f.handlers.is_empty() || f.children.iter().any(has_handlers)
}

/// Every opcode in `f` and its children.
fn ops_in(f: &BcFunction, out: &mut std::collections::HashSet<Op>) {
    out.extend(
        cig_bytecode::instr::walk(&f.instrs)
            .filter_map(|d| d.ok())
            .map(|d| d.op),
    );
    for c in &f.children {
        ops_in(c, out);
    }
}

#[test]
fn a_verified_module_never_panics() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut ran = 0;
    let mut tried = 0;
    let mut seen = std::collections::HashSet::new();
    let mut shapes = [0u32; 2];
    // At least 2,000 modules, and on until every built instruction has been
    // in one that verified.
    while (ran < 2_000 || !BUILT.iter().all(|op| seen.contains(op))) && tried < 400_000 {
        tried += 1;
        let m = module(random_fn(&mut rng, 0, 0, None));
        let Ok(v) = verify_module(&m) else {
            continue;
        };
        ops_in(&m.main, &mut seen);
        burn_shapes(&m.main, &mut shapes);
        let budget = 1 + rng.below(60);
        let handlers = has_handlers(&m.main);
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let Ok(p) = load(v) else {
                return (0, 0);
            };
            // A dry run: a `burn.op` changes nothing on this machine.
            let mut i = interp_in(Mode::DryRun);
            i.set_max_steps(budget);
            let _ = run(&mut i, &p);
            let burning = u32::from(i.in_burn()) + u32::from(i.in_unlit());
            (
                i.steps(),
                i.loop_depth + i.call_depth_for_tests() as u32 + burning,
            )
        }));
        let (steps, held) = outcome.unwrap_or_else(|_| panic!("panicked on {m:?}"));
        // A handler can catch E515; the next charge raises it again, so a
        // run with handlers counts a few more steps on its way out.
        let slack = if handlers {
            4 * crate::interp::MAX_CALL_DEPTH as u64
        } else {
            1
        };
        assert!(
            steps <= budget + slack,
            "ran past its budget: {steps} > {budget}"
        );
        assert_eq!(held, 0, "depth held after the run");
        ran += 1;
    }
    assert!(ran >= 2_000, "only {ran} of {tried} verified");
    for op in BUILT {
        assert!(seen.contains(&op), "no verified module ran `{op}`");
    }
    let [labels, jumps] = shapes;
    assert!(
        labels > 0,
        "no verified module entered a burn with a register label"
    );
    assert!(jumps > 0, "no verified module left a burn by a jump");
}

#[test]
fn the_top_levels_names_come_in_the_order_the_tree_walker_declares_them() {
    // The tree-walker declares a block's pulls first, as they are written,
    // and every other name where its statement stands. The VM's closures
    // are made elsewhere (`late` after `k`, `b` before the `a` that names
    // it), and its names come in the tree-walker's order all the same: a
    // run declares them for `--light`. A function literal is no pull.
    let src = "stick k = 1\npull late() {\n  snuff k\n}\npull a() {\n  snuff b()\n}\npull b() {\n  snuff 2\n}\nstick z = late() + a()\nstick lit = pack() => z\nchain c { a }\n";
    let names = names_of(run(&mut interp(), &script_program(src)));
    let order: Vec<&str> = names.keys().map(String::as_str).collect();
    assert_eq!(order, ["late", "a", "b", "k", "z", "lit", "c"]);

    let ast = crate::syntax::parse(src).expect("parses");
    let mut walked = interp();
    walked.run_program(&ast).expect("runs");
    let theirs = walked.globals.visible_names();
    let theirs: Vec<&str> = theirs
        .iter()
        .map(String::as_str)
        .filter(|n| order.contains(n))
        .collect();
    assert_eq!(theirs, order, "the tree-walker's own");
}

/// `f` with every function whose registers carry cells run on the general
/// path whole.
fn cells_general<T>(f: impl FnOnce() -> T) -> T {
    super::CELLS_GENERAL.with(|c| c.set(true));
    let out = f();
    super::CELLS_GENERAL.with(|c| c.set(false));
    out
}

/// Everything a run of `p` on `i` under `budget` leaves that a script
/// could show: its value or its error and where that is, the steps, and
/// what it printed.
fn left_by(i: &mut Interp, p: &Rc<Program>, budget: u64) -> (String, u64, String) {
    let out = Buf::default();
    i.set_steps(0);
    i.set_max_steps(budget);
    i.out = Box::new(out.clone());
    let end = match run(i, p) {
        Ok(v) => format!("ok {}", v.repr()),
        Err(e) => format!("{} {} at {:?}:{:?}", e.code, e.message, e.line, e.col),
    };
    assert_eq!((i.loop_depth, i.call_depth_for_tests()), (0, 0), "{end}");
    let printed = String::from_utf8_lossy(&out.0.borrow()).into_owned();
    (end, i.steps(), printed)
}

/// Random code over eight registers that hold a value of each kind, of
/// which the ones `celled` has a bit for carry a cell. Under each cell the
/// stack keeps another value than the register has, of the same kind, so
/// an instruction that read or wrote the stack there would do its work on
/// the wrong value and show. Ends with a list of what the
/// eight hold. With `cells` false the same code with a `nop` for every
/// `cellnew`: no closure holds a cell here, so it is the same program.
/// `named` is told each instruction that certainly runs when the run ends
/// well.
fn over_cells(rng: &mut Rng, celled: u8, cells: bool, mut named: impl FnMut(&Instr)) -> Module {
    let safe = safe_builtins();
    const KEYS: [&str; 5] = ["a", "b", "len", "push", "upper"];
    let mut code = Vec::new();
    for r in (0..8).filter(|r| celled >> r & 1 == 1) {
        match r {
            3 => code.push(Instr::abx(Op::LOADK, r, 2)),
            4 => {
                code.push(abc(Op::NEWLIST, r, 4, 0));
                code.push(Instr::asbx(Op::LOADINT, 8, 70));
                code.extend([abc(Op::APPENDLIST, r, 8, 0); 4]);
            }
            5 => {
                code.push(abc(Op::NEWMAP, r, 2, 0));
                code.push(Instr::asbx(Op::LOADINT, 8, 71));
                code.push(abc(Op::SETFIELD, r, 1, 8));
                code.push(abc(Op::SETFIELD, r, 2, 8));
            }
            6 => code.push(abc(Op::LOADBOOL, r, 0, 0)),
            _ => code.push(Instr::asbx(Op::LOADINT, r, 99)),
        }
        code.push(match cells {
            true => abc(Op::CELLNEW, r, 0, 0),
            false => abc(Op::NOP, 0, 0, 0),
        });
    }
    code.extend([
        Instr::asbx(Op::LOADINT, 0, 2),
        Instr::asbx(Op::LOADINT, 1, -3),
        Instr::abx(Op::LOADK, 2, 0),
        Instr::abx(Op::LOADK, 3, 1),
        // `[2, -3, 2, -3]`: `R0` is a place in it.
        abc(Op::NEWLIST, 4, 4, 0),
        abc(Op::APPENDLIST, 4, 0, 0),
        abc(Op::APPENDLIST, 4, 1, 0),
        abc(Op::APPENDLIST, 4, 0, 0),
        abc(Op::APPENDLIST, 4, 1, 0),
        abc(Op::NEWMAP, 5, 2, 0),
        abc(Op::INSERTMAP, 5, 3, 0),
        abc(Op::SETFIELD, 5, 2, 1),
        abc(Op::LOADBOOL, 6, 1, 0),
        abc(Op::LOADNULL, 7, 0, 0),
    ]);
    // One instruction that goes on at the next, on any of the eight. A
    // type it cannot take is an error like any other: every way of running
    // it has to raise it. `R0..R2` only ever hold numbers, and only a
    // number goes into the list or the map: nothing comes to hold itself.
    let one = |rng: &mut Rng| -> Vec<Instr> {
        use Op::*;
        let any = |rng: &mut Rng| rng.below(8) as u8;
        let number = |rng: &mut Rng| rng.below(3) as u8;
        let other = |rng: &mut Rng| 3 + rng.below(5) as u8;
        let (a, b, c, o) = (any(rng), any(rng), any(rng), other(rng));
        let (x, y) = (number(rng), number(rng));
        let key = 1 + rng.below(2) as u8;
        vec![match rng.below(36) {
            0 if a < 3 => abc(MOV, a, x, 0),
            0 => abc(MOV, a, b, 0),
            1 => abc(LOADNULL, o, 0, 0),
            2 => abc(LOADBOOL, o, 1, 0),
            3 => Instr::asbx(LOADINT, a, rng.below(9) as i16 - 4),
            4 => Instr::abx(LOADK, o, rng.below(3) as u16),
            5 => abc(ADD, a, x, y),
            6 => abc(SUB, a, x, y),
            7 => abc(MUL, a, x, y),
            8 => abc(DIV, a, x, y),
            9 => abc(MOD, a, x, y),
            10 => abc(POW, a, x, y),
            11 => abc(NEG, a, x, 0),
            12 => abc(ADDK, a, x, 0),
            13 => abc(SUBK, a, x, 0),
            14 => abc(MULK, a, x, 0),
            15 => abc(DIVK, a, x, 0),
            16 => abc(MODK, a, x, 0),
            17 => abc(POWK, a, x, 0),
            18 => abc(EQ, o, b, c),
            19 => abc(LT, o, x, y),
            20 => abc(LE, o, x, y),
            21 => abc(NOT, o, b, 0),
            22 => abc(EQK, o, b, key),
            23 => abc(LTK, o, x, 0),
            24 => abc(LEK, o, x, 0),
            25 => abc(NEWLIST, o, 1, 0),
            26 => abc(NEWMAP, o, 1, 0),
            27 => abc(GETFIELD, a, 5, key),
            28 => abc(SETFIELD, 5, key, x),
            29 => abc(GETINDEX, a, 4, x),
            30 => abc(SETINDEX, 4, x, y),
            31 => abc(APPENDLIST, 4, x, 0),
            32 => abc(INSERTMAP, 5, 3, x),
            33 => abc(INTERP, o, b.min(5), rng.below(3) as u8),
            // Two strings.
            34 => abc(ADD, o, 3, 3),
            // A call in a window of its own: what it takes is put there.
            _ => {
                return match rng.below(3) {
                    0 => vec![
                        abc(MOV, o, 4, 0),
                        Instr::asbx(LOADINT, o + 1, 7),
                        abc(CALLM, o, 4, 1),
                    ],
                    1 => vec![abc(MOV, o, 3 + rng.below(3) as u8, 0), abc(CALLM, o, 3, 0)],
                    _ => {
                        let of = safe.get(rng.below(safe.len() as u64) as usize);
                        vec![
                            abc(MOV, o + 1, x, 0),
                            abc(CALLB, o, of.copied().unwrap_or(0), 1),
                        ]
                    }
                }
            }
        }]
    };
    for _ in 0..1 + rng.below(4) {
        let next = one(rng);
        let n = next.len() as i16;
        match rng.below(8) {
            // A jump over it, or into it.
            0 => {
                let (a, b) = (rng.below(3) as u8, rng.below(3) as u8);
                let jump = match rng.below(7) {
                    0 => abc(Op::EQJ, a, b, n as u8),
                    1 => abc(Op::LTJ, a, b, n as u8),
                    2 => abc(Op::LEJ, a, b, n as u8),
                    3 => abc(Op::NEJ, a, b, n as u8),
                    4 => Instr::asbx(Op::TEST, a, n),
                    5 => Instr::asbx(Op::TESTN, a, n),
                    _ => abc(Op::TESTSET, a, b, n as u8),
                };
                named(&jump);
                code.push(jump);
                code.extend(next);
            }
            // A counted loop of three turns, its four registers anywhere.
            1 => {
                let a = rng.below(9) as u8;
                let (enter, back) = (
                    Instr::asbx(Op::FORPREP, a, n + 2),
                    Instr::asbx(Op::FORLOOP, a, -n - 2),
                );
                code.push(Instr::asbx(Op::LOADINT, a, 0));
                code.push(Instr::asbx(Op::LOADINT, a + 1, 3));
                code.push(Instr::asbx(Op::LOADINT, a + 2, 1));
                code.push(enter);
                code.push(steps(0, 1));
                named(&enter);
                named(&back);
                next.iter().for_each(&mut named);
                code.extend(next);
                code.push(back);
            }
            // A loop over the list, its four registers anywhere past the
            // numbers.
            2 => {
                let a = 3 + rng.below(6) as u8;
                let (enter, turn) = (
                    abc(Op::ITERPREP, a, 0, 0),
                    Instr::asbx(Op::ITERNEXT, a, n + 2),
                );
                code.push(abc(Op::MOV, a, 4, 0));
                code.push(enter);
                code.push(turn);
                code.push(steps(0, 1));
                named(&enter);
                named(&turn);
                code.extend(next);
                code.push(Instr::asbx(Op::LOOP, 0, -n - 3));
            }
            // In two words each, as where a register or a constant is past
            // a byte.
            3 => {
                for i in next {
                    named(&i);
                    code.extend([wide_prefix(0, 0), i]);
                }
            }
            _ => {
                next.iter().for_each(&mut named);
                code.extend(next);
            }
        }
    }
    code.push(abc(Op::NEWLIST, 12, 8, 0));
    code.extend((0..8).map(|r| abc(Op::APPENDLIST, 12, r, 0)));
    code.push(ret(12));
    let mut f = main_fn(16, code);
    f.constants = vec![Constant::Float(2.5)];
    f.constants
        .extend(KEYS.map(|k| Constant::Str(k.to_string())));
    module(f)
}

#[test]
fn a_function_runs_the_same_whichever_of_its_registers_carry_cells() {
    // The fast loop reads and writes the stack alone and has to stop at
    // every instruction that names a register with a cell, whichever of
    // its operands names it and wherever its window lies. So does what
    // runs beside a body: the loop between two of its resume points, the
    // loop in its `run`, and its `quick`. Five ways to run each program:
    // the loop with no body, the general path alone, the same program with
    // no cell in it, a body with a few resume points, and, for some, a
    // body in each of the tests' styles.
    let mut rng = Rng(0x51_7CC1_B727_2220);
    let mut seen = std::collections::HashSet::new();
    let (mut well, mut raised) = (0, 0);
    let mut i = interp();
    for n in 0..3_000 {
        let celled = rng.next() as u8;
        let mut ran = Vec::new();
        let from = rng.0;
        let m = over_cells(&mut rng, celled, true, |i| ran.push(*i));
        let without = over_cells(&mut Rng(from), celled, false, |_| {});
        if verify_module(&m).is_err() {
            continue;
        }
        let budget = 60;
        let p = program(&m);
        let got = left_by(&mut i, &p, budget);
        // On the machine whose loop this is about, with no body and no
        // recording: a run that records takes the general path throughout.
        assert_eq!(ran_on(), Some(Ran::Plain), "program {n}");
        assert_eq!(p.funcs.get(0).map(|f| f.plain), Some(celled == 0));
        let general = cells_general(|| left_by(&mut i, &program(&m), budget));
        assert_eq!(got, general, "program {n}, the general path: {m:?}");
        let plain = left_by(&mut i, &program(&without), budget);
        assert_eq!(got, plain, "program {n}, with no cells: {m:?}");
        // A body that hands back after one instruction: the loop runs on
        // from there to the next resume point.
        let at: Vec<u32> = cig_bytecode::instr::walk(&m.main.instrs)
            .map(|d| d.expect("it verified").pc)
            .filter(|_| rng.below(4) == 0)
            .collect();
        for (turn, place) in [
            (Turn::One, Place::Never),
            (Turn::Whole, Place::Never),
            (Turn::Quick, Place::Never),
            (Turn::One, Place::Every),
            (Turn::Whole, Place::Stops(2)),
        ] {
            super::stack_starts_here(2 << 20);
            let p = program(&m);
            p.attach_test_body_resuming_at(0, &at);
            let style = ("", turn, false, None, place);
            let beside = in_style(style, || left_by(&mut i, &p, budget));
            assert_eq!(
                got, beside,
                "program {n}, {turn:?} at {at:?}, calls in place {place:?}: {m:?}"
            );
        }
        if n % 24 == 0 {
            for (style, d) in styles().zip(driven(&m, |p| left_by(&mut interp(), p, budget))) {
                assert_eq!(got, d, "program {n}, {}: {m:?}", style.0);
            }
        }
        if !got.0.starts_with("ok") {
            raised += 1;
            continue;
        }
        well += 1;
        for i in &ran {
            let d = &cig_bytecode::decode_table(&[*i])
                .expect("one instruction decodes")
                .1[0]
                .expect("an instruction");
            for r in (0..8).filter(|r| celled >> r & 1 == 1) {
                let info = d.op.info();
                for (place, kind, at) in [(0, info.a, d.a), (1, info.b, d.b_u), (2, info.c, d.c)] {
                    if kind == cig_bytecode::OperandKind::Reg && at == r {
                        seen.insert((d.op, place));
                    }
                }
                if cig_bytecode::names_register(d, &[], |x| x == r)
                    && ![d.a, d.b_u, d.c].contains(&r)
                {
                    // In its window, and no operand.
                    seen.insert((d.op, 3));
                }
            }
        }
    }
    assert!(well > 1_000 && raised > 200, "{well} well, {raised} raised");
    let [between, inside] = super::CELLS_BESIDE.with(std::cell::Cell::get);
    let quick = super::native::QUICK_RAN.with(std::cell::Cell::get);
    assert!(
        between > 1_000 && inside > 1_000 && quick > 1_000,
        "beside a body: {between} between, {inside} in `run`, {quick} by `quick`"
    );
    // Each operand of each instruction the loop runs has named a register
    // with a cell in a run that ended well, and so has each window.
    use Op::*;
    for op in [
        MOV, LOADNULL, LOADBOOL, LOADINT, LOADK, ADD, SUB, MUL, DIV, MOD, POW, NEG, ADDK, SUBK,
        MULK, DIVK, MODK, POWK, EQ, LT, LE, NOT, EQK, LTK, LEK, EQJ, LTJ, LEJ, NEJ, TEST, TESTN,
        TESTSET, NEWLIST, NEWMAP, GETFIELD, SETFIELD, GETINDEX, SETINDEX, APPENDLIST, INSERTMAP,
        INTERP, CALLB, CALLM, FORPREP, FORLOOP, ITERPREP, ITERNEXT,
    ] {
        let info = op.info();
        for (place, kind) in [(0, info.a), (1, info.b), (2, info.c)] {
            if kind == cig_bytecode::OperandKind::Reg {
                assert!(seen.contains(&(op, place)), "{op}, operand {place}");
            }
        }
    }
    for op in [INTERP, CALLB, CALLM, FORPREP, FORLOOP, ITERPREP, ITERNEXT] {
        assert!(seen.contains(&(op, 3)), "{op}'s window");
    }
}

/// `f` and its children with some of the instructions that write one
/// register, or nothing, made a `cellnew` of any register.
fn give_cells(rng: &mut Rng, f: &mut BcFunction) {
    let plain: Vec<usize> = cig_bytecode::instr::walk(&f.instrs)
        .filter_map(|d| d.ok())
        .filter(|d| {
            !d.wide
                && matches!(
                    d.op,
                    Op::NOP | Op::MOV | Op::LOADNULL | Op::LOADBOOL | Op::LOADINT | Op::NOT
                )
        })
        .map(|d| d.pc as usize)
        .collect();
    for pc in plain {
        if rng.below(2) == 0 {
            f.instrs[pc] = abc(Op::CELLNEW, rng.below(u64::from(f.reg_count)) as u8, 0, 0);
        }
    }
    for c in &mut f.children {
        give_cells(rng, c);
    }
}

#[test]
fn a_random_module_with_cells_runs_the_same_on_the_general_path() {
    // The modules of `a_verified_module_never_panics` with cells: closures
    // that hold one, calls whose windows lie over one, handlers that write
    // one, burns. What the fast loop runs between the instructions that
    // name one is what the general path would have run.
    let mut rng = Rng(0x2545_F491_4F6C_DD1D);
    let (mut held, mut called, mut tried) = (0, 0, 0);
    while held < 400 && tried < 1_000_000 {
        tried += 1;
        let mut m = module(random_fn(&mut rng, 0, 0, None));
        if verify_module(&m).is_err() {
            continue;
        }
        give_cells(&mut rng, &mut m.main);
        let mut ops = std::collections::HashSet::new();
        ops_in(&m.main, &mut ops);
        // One that names what the prelude has not does not load.
        let open = || verify_module(&m).ok().and_then(|v| load(v).ok());
        let (Some(p), Some(again)) = (open(), open()) else {
            continue;
        };
        if !ops.contains(&Op::CELLNEW) {
            continue;
        }
        let budget = 1 + rng.below(60);
        let dry = || interp_in(Mode::DryRun);
        let got = left_by(&mut dry(), &p, budget);
        let general = cells_general(|| left_by(&mut dry(), &again, budget));
        assert_eq!(got, general, "{m:?}");
        held += 1;
        called += usize::from(!m.main.children.is_empty());
    }
    assert!(held >= 400, "only {held} of {tried} made a cell");
    assert!(called >= 20, "only {called} have a function to call");
}

/// Count, in `f` and its children, each `burn.enter` of a region labeled by
/// a register (`shapes[0]`) and each `burn.leave` then `jmp` inside a burn
/// row (`shapes[1]`).
fn burn_shapes(f: &BcFunction, shapes: &mut [u32; 2]) {
    let code: Vec<_> = cig_bytecode::instr::walk(&f.instrs)
        .filter_map(|d| d.ok())
        .collect();
    for (i, d) in code.iter().enumerate() {
        let labeled = f
            .regions
            .get(d.b_u as usize)
            .is_some_and(|r| matches!(r.label, RegionLabel::Reg(_)));
        if d.op == Op::BURN_ENTER && labeled {
            shapes[0] += 1;
        }
        let in_row = f
            .region_rows
            .iter()
            .any(|r| r.region != RESERVED_U32 && r.pc_start <= d.pc && d.pc < r.pc_end);
        let then_jmp = code.get(i + 1).is_some_and(|n| n.op == Op::JMP);
        if d.op == Op::BURN_LEAVE && then_jmp && in_row {
            shapes[1] += 1;
        }
    }
    for c in &f.children {
        burn_shapes(c, shapes);
    }
}

// ----- output and text -------------------------------------------------------------------

#[derive(Clone, Default)]
struct Buf(Rc<std::cell::RefCell<Vec<u8>>>);

impl std::io::Write for Buf {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Buf {
    fn text(&self) -> String {
        String::from_utf8(self.0.borrow().clone()).expect("utf-8")
    }
}

/// Run `src` on the tree-walker with `vars` declared as globals: what it
/// printed, and how it ended.
fn walker_run(src: &str, vars: &[(&str, Value)]) -> (String, Option<Diagnostic>) {
    let program = crate::syntax::parse(src).expect("parses");
    let buf = Buf::default();
    let mut i = interp();
    i.out = Box::new(buf.clone());
    for (name, v) in vars {
        i.globals.declare(name, v.clone(), true);
    }
    let r = i.run_program(&program);
    (buf.text(), r.err())
}

/// Run `m`'s top level with `args` twice, once as today and once
/// through the driver with a test body for every function, and make
/// sure the two agree on their output and result. Returns the bare
/// run's pair.
fn vm_run(m: &Module, args: Vec<Value>) -> (String, Result<Value, Diagnostic>) {
    let theirs = driven(m, |p| vm_run_bare(p, args.iter().map(fresh).collect()));
    let with: Vec<_> = [TestPlan::WHOLE, TestPlan::SHORT]
        .into_iter()
        .map(|plan| {
            recorded(plan, || {
                vm_run_bare(&program(m), args.iter().map(fresh).collect())
            })
        })
        .collect();
    let (bare_out, bare_res) = vm_run_bare(&program(m), args);
    for (out, res) in &theirs {
        assert_eq!(
            &bare_out, out,
            "bare and driven runs printed different text"
        );
        assert_results_agree(&bare_res, res);
    }
    for (out, res) in &with {
        assert_eq!(
            &bare_out, out,
            "bare and recorded runs printed different text"
        );
        assert_results_agree(&bare_res, res);
    }
    (bare_out, bare_res)
}

fn vm_run_bare(program: &Rc<Program>, args: Vec<Value>) -> (String, Result<Value, Diagnostic>) {
    let buf = Buf::default();
    let mut i = interp();
    i.out = Box::new(buf.clone());
    let r = run_function(&mut i, program, 0, args);
    assert_eq!(i.loop_depth, 0, "the loop depth is given back");
    assert_eq!(i.call_depth_for_tests(), 0, "the call depth is given back");
    (buf.text(), r)
}

/// An error as the two engines are compared on it: code, kind, message
/// and hint (positions are the lowering's: each test checks its pc).
fn said(d: &Diagnostic) -> String {
    format!("{} {:?} {} {:?}", d.code, d.kind, d.message, d.hint)
}

/// Every kind of value `exhale` can be handed.
fn printable_values() -> Vec<Value> {
    let mut v = operand_table();
    let mut nested = IndexMap::new();
    nested.insert("b c".to_string(), Value::str("q\"$\n\t\u{7}"));
    nested.insert(
        "n".to_string(),
        Value::list(vec![Value::Null, Value::float(1e20)]),
    );
    v.push(Value::map(nested));
    let looped = Value::list(vec![Value::Int(1)]);
    if let Value::List(l) = &looped {
        l.borrow_mut().push(looped.clone());
    }
    v.push(looped);
    let len = crate::stdlib::builtin_catalogue()[catalogue_index("len")];
    v.push(Value::Builtin(Rc::new(*len)));
    let math = crate::stdlib::prelude()
        .into_iter()
        .find(|(n, _)| *n == "math")
        .map(|(_, m)| m)
        .expect("math");
    v.push(math);
    let mut f = main_fn(1, vec![Instr::abx(Op::CLOSURE, 0, 0), ret(0)]);
    f.children = vec![add_fn()];
    v.push(exec(&module(f)).expect("a closure"));
    v
}

#[test]
fn exhale_writes_the_interpreters_bytes() {
    // `exhale v` and `exhale v, v`, then interpolation: `"<${v}|${v}>"`.
    // `--json` and `--plain` shape diagnostics and cig's own reports, not
    // the script's output, so one writer serves all three.
    let mut f = main_fn(
        8,
        vec![
            abc(Op::EXHALE, 0, 1, 0),
            abc(Op::MOV, 1, 0, 0),
            abc(Op::EXHALE, 0, 2, 0),
            Instr::abx(Op::LOADK, 2, 0),
            abc(Op::MOV, 3, 0, 0),
            Instr::abx(Op::LOADK, 4, 1),
            abc(Op::MOV, 5, 0, 0),
            Instr::abx(Op::LOADK, 6, 2),
            abc(Op::INTERP, 7, 2, 4),
            abc(Op::EXHALE, 7, 1, 0),
            ret(7),
        ],
    );
    f.arity = 1;
    f.constants = vec![
        Constant::Str("<".into()),
        Constant::Str("|".into()),
        Constant::Str(">".into()),
    ];
    let m = module(f);
    let src = "exhale v\nexhale v, v\nexhale \"<${v}|${v}>\"\n";
    for v in printable_values() {
        let (want, e) = walker_run(src, &[("v", v.clone())]);
        assert!(e.is_none(), "{}", v.repr());
        let (got, r) = vm_run(&m, vec![v.clone()]);
        assert_eq!(got, want, "{}", v.repr());
        r.expect("ran");
    }
}

/// A writer whose reader went away.
struct Closed;

impl std::io::Write for Closed {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        Err(std::io::ErrorKind::BrokenPipe.into())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn exhale_to_a_closed_pipe_stops_as_the_interpreter_does() {
    let ast = crate::syntax::parse("exhale 1\n").expect("parses");
    let mut w = interp();
    w.out = Box::new(Closed);
    let walker = w.run_program(&ast);
    assert!(walker.is_ok(), "the tree-walker stops quietly");
    assert_eq!(w.exit_requested, Some(0));

    let m = module(main_fn(
        1,
        vec![
            Instr::asbx(Op::LOADINT, 0, 1),
            abc(Op::EXHALE, 0, 1, 0),
            ret(0),
        ],
    ));
    let mut i = interp();
    i.out = Box::new(Closed);
    let e = run(&mut i, &program(&m)).err().expect("stops");
    assert_eq!(e.code, "E513");
    assert_eq!(e.message, "output pipe closed");
    assert_eq!(i.exit_requested, Some(0));
}

#[test]
fn interp_shows_each_part_as_interpolation_does() {
    // "n=${n} f=${f} s=${s} l=${l}" over every operand.
    let mut f = main_fn(
        12,
        vec![
            Instr::abx(Op::LOADK, 2, 0),
            abc(Op::MOV, 3, 0, 0),
            Instr::abx(Op::LOADK, 4, 1),
            abc(Op::MOV, 5, 1, 0),
            abc(Op::INTERP, 0, 2, 3),
            ret(0),
        ],
    );
    f.arity = 2;
    f.constants = vec![Constant::Str("a=".into()), Constant::Str(" b=".into())];
    let m = module(f);
    for a in operand_table() {
        for b in [Value::str("é"), Value::float(1.0), Value::Null] {
            let vars = [("a", a.clone()), ("b", b.clone())];
            let (want, e) = walker_run("exhale \"a=${a} b=${b}\"\n", &vars);
            assert!(e.is_none());
            let got = exec_with(&m, vec![a.clone(), b.clone()]).expect("ran");
            assert_eq!(format!("{}\n", got.display()), want);
        }
    }
    // An interp of no parts but one gives that part as text.
    let f = main_fn(
        2,
        vec![
            Instr::asbx(Op::LOADINT, 1, 42),
            abc(Op::INTERP, 0, 1, 0),
            ret(0),
        ],
    );
    assert_eq!(ok(&module(f)), "\"42\"");
}

// ----- loops ---------------------------------------------------------------------------

/// `for i in R0..R1 step K[0] { exhale i }`, the window at R2..R6:
/// forprep jumps past the loop when it makes no turn.
fn for_module(step: i64) -> Module {
    let mut f = main_fn(
        7,
        vec![
            abc(Op::MOV, 2, 0, 0),
            abc(Op::MOV, 3, 1, 0),
            Instr::abx(Op::LOADK, 4, 0),
            steps(1, 0),
            Instr::asbx(Op::FORPREP, 2, 3),  // pc 4 -> 8
            steps(1, 1),                     // pc 5: one item
            abc(Op::EXHALE, 5, 1, 0),        // pc 6
            Instr::asbx(Op::FORLOOP, 2, -3), // pc 7 -> 5
            steps(0, 0),                     // pc 8
            ret(5),
        ],
    );
    f.arity = 2;
    f.constants = vec![Constant::Int(step)];
    module(f)
}

#[test]
fn forprep_and_forloop_run_a_range() {
    let m = for_module(1);
    for (a, b) in [(0, 0), (0, 1), (3, 1), (-2, 3), (i64::MAX - 2, i64::MAX)] {
        let (want, e) = walker_run(
            "for i in a..b {\n  exhale i\n}\n",
            &[("a", Value::Int(a)), ("b", Value::Int(b))],
        );
        assert!(e.is_none());
        let (got, r) = vm_run(&m, vec![Value::Int(a), Value::Int(b)]);
        assert!(r.is_ok(), "{a}..{b}");
        assert_eq!(got, want, "{a}..{b}");
    }
    // Other steps, as `range(a, b, step)` lists them.
    for (step, a, b) in [
        (-1, 5, 0),
        (-2, 5, 0),
        (3, 0, 10),
        (-1, 0, 5),
        (i64::MAX, 0, i64::MAX),
        (-1, i64::MIN + 2, i64::MIN),
    ] {
        let (want, e) = walker_run(
            "for i in range(a, b, s) {\n  exhale i\n}\n",
            &[
                ("a", Value::Int(a)),
                ("b", Value::Int(b)),
                ("s", Value::Int(step)),
            ],
        );
        assert!(e.is_none());
        let (got, r) = vm_run(&for_module(step), vec![Value::Int(a), Value::Int(b)]);
        assert!(r.is_ok(), "{a}..{b} by {step}");
        assert_eq!(got, want, "{a}..{b} by {step}");
    }
    // The induction variable is a copy: writing it does not move the loop.
    let f = main_fn(
        6,
        vec![
            Instr::asbx(Op::LOADINT, 5, 0),
            Instr::asbx(Op::LOADINT, 0, 0),
            Instr::asbx(Op::LOADINT, 1, 3),
            Instr::asbx(Op::LOADINT, 2, 1),
            Instr::asbx(Op::FORPREP, 0, 4),   // pc 4 -> 9
            steps(1, 1),                      // pc 5
            abc(Op::ADD, 5, 5, 3),            // pc 6: R5 += i
            Instr::asbx(Op::LOADINT, 3, 100), // pc 7
            Instr::asbx(Op::FORLOOP, 0, -4),  // pc 8 -> 5
            ret(5),
        ],
    );
    assert_eq!(ok(&module(f)), "3");
    // The errors of `a..b`: bounds that are not ints (E403), more than
    // 10,000,000 numbers (E512), each at the forprep.
    let m = for_module(1);
    for (a, b) in [
        (Value::float(1.0), Value::Int(3)),
        (Value::Int(0), Value::str("x")),
        (Value::Int(0), Value::Int(10_000_001)),
        (Value::Int(i64::MIN), Value::Int(i64::MAX)),
    ] {
        let (_, w) = walker_run(
            "for i in a..b {\n  exhale i\n}\n",
            &[("a", a.clone()), ("b", b.clone())],
        );
        let w = w.expect("the tree-walker stops");
        let (_, r) = vm_run(&m, vec![a.clone(), b.clone()]);
        let v = r.err().expect("the VM stops");
        assert_eq!(said(&v), said(&w), "{}..{}", a.repr(), b.repr());
        assert_eq!(at_pc(&v), Some(4));
    }
    // A wide forprep/forloop names its window past 255 and jumps from its
    // first word.
    let code = vec![
        wide_prefix(1, 0),
        Instr::asbx(Op::LOADINT, 0, 0), // pc 0: R256 = 0
        wide_prefix(1, 0),
        Instr::asbx(Op::LOADINT, 1, 4), // pc 2: R257 = 4
        wide_prefix(1, 0),
        Instr::asbx(Op::LOADINT, 2, 1), // pc 4: R258 = 1
        Instr::asbx(Op::LOADINT, 0, 0), // pc 6: R0 = 0
        wide_prefix(1, 0),
        Instr::asbx(Op::FORPREP, 0, 6), // pc 7 -> 14
        steps(1, 1),                    // pc 9
        wide_prefix(0, 0x0100),
        abc(Op::ADD, 0, 0, 3), // pc 10: R0 += R259
        wide_prefix(1, 0xFFFF),
        Instr::asbx(Op::FORLOOP, 0, -4), // pc 12 -> 9
        ret(0),
    ];
    let f = main_fn(260, code);
    assert_eq!(ok(&module(f)), "6");
}

/// `for x in R0 { exhale x; <body> }` then `exhale R0`, the window at
/// R1..R5; `body` may use R5.. and the constants `"push"` (K0) and `"!"`
/// (K1).
fn iter_module(body: Vec<Instr>) -> Module {
    let n = body.len() as i16;
    let mut code = vec![
        abc(Op::MOV, 1, 0, 0),
        steps(1, 0),
        abc(Op::ITERPREP, 1, 0, 0),          // pc 2
        Instr::asbx(Op::ITERNEXT, 1, n + 3), // pc 3 -> exit
        steps(1, 1),                         // pc 4
        abc(Op::EXHALE, 4, 1, 0),            // pc 5
    ];
    code.extend(body);
    code.push(Instr::asbx(Op::LOOP, 0, -(n + 4))); // -> pc 3
    code.extend([steps(0, 0), abc(Op::EXHALE, 0, 1, 0), ret(0)]);
    let mut f = main_fn(10, code);
    f.arity = 1;
    f.constants = vec![Constant::Str("push".into()), Constant::Str("!".into())];
    module(f)
}

#[test]
fn iterprep_and_iternext_walk_the_interpreters_snapshot() {
    let m = iter_module(Vec::new());
    let (out, r) = vm_run(&m, vec![Value::str("aé😀")]);
    assert!(r.is_ok());
    assert_eq!(out, "a\né\n😀\naé😀\n");
    let (out, _) = vm_run(&m, vec![Value::list(Vec::new())]);
    assert_eq!(out, "[]\n");
    for v in [Value::Int(3), Value::Null, Value::float(1.5)] {
        let (_, w) = walker_run("for x in v {\n  exhale x\n}\n", &[("v", v.clone())]);
        let w = w.expect("the tree-walker stops");
        let (out, r) = vm_run(&m, vec![v.clone()]);
        let e = r.err().expect("the VM stops");
        assert_eq!(out, "");
        assert_eq!(said(&e), said(&w));
        assert_eq!(e.code, "E405");
        assert_eq!(at_pc(&e), Some(2));
    }
}

#[test]
fn a_loop_over_data_visits_what_the_interpreter_visits() {
    let list = || Value::list(vec![Value::Int(1), Value::str("é"), Value::Int(3)]);
    let map = || {
        let mut m = IndexMap::new();
        m.insert("a".to_string(), Value::Int(1));
        m.insert("b".to_string(), Value::Int(2));
        Value::map(m)
    };
    let plain = iter_module(Vec::new());
    // v.push(x) after each item: the loop still visits the three it began with.
    let pushes = iter_module(vec![
        abc(Op::MOV, 5, 0, 0),
        abc(Op::MOV, 6, 4, 0),
        abc(Op::CALLM, 5, 0, 1),
    ]);
    // v[x + "!"] = 1 after each key: new keys are not visited.
    let stores = iter_module(vec![
        Instr::abx(Op::LOADK, 7, 1),
        abc(Op::ADD, 6, 4, 7),
        Instr::asbx(Op::LOADINT, 8, 1),
        abc(Op::SETINDEX, 0, 6, 8),
    ]);
    let text = || Value::str("aé😀\u{301}");
    let empty = || Value::str("");
    let no_map = || Value::map(IndexMap::new());
    let cases: Vec<(&str, &Module, &dyn Fn() -> Value)> = vec![
        ("", &plain, &list),
        ("", &plain, &map),
        ("", &plain, &text),
        ("", &plain, &empty),
        ("", &plain, &no_map),
        ("  v.push(x)\n", &pushes, &list),
        ("  v[x + \"!\"] = 1\n", &stores, &map),
    ];
    // Each engine gets its own copy: the loops change what they walk.
    for (body, m, v) in cases {
        let src = format!("for x in v {{\n  exhale x\n{body}}}\nexhale v\n");
        let (want, e) = walker_run(&src, &[("v", v())]);
        assert!(e.is_none(), "{src}");
        let (got, r) = vm_run(m, vec![v()]);
        assert!(r.is_ok(), "{src}: {:?}", r.err().map(|e| e.message));
        assert_eq!(got, want, "{src}");
    }
    // Ranges, including the empty one and a negative step, are in
    // `forprep_and_forloop_run_a_range`.
}

// ----- lists and maps --------------------------------------------------------------------

#[test]
fn lists_and_maps_build_and_store() {
    // [7, "x"]
    let mut f = main_fn(
        2,
        vec![
            abc(Op::NEWLIST, 0, 2, 0),
            Instr::asbx(Op::LOADINT, 1, 7),
            abc(Op::APPENDLIST, 0, 1, 0),
            Instr::abx(Op::LOADK, 1, 0),
            abc(Op::APPENDLIST, 0, 1, 0),
            ret(0),
        ],
    );
    f.constants = vec![Constant::Str("x".into())];
    assert_eq!(ok(&module(f)), "[7, \"x\"]");
    // {a: 9, "5": 2}: an int key is its digits; a key set again keeps its place.
    let mut f = main_fn(
        3,
        vec![
            abc(Op::NEWMAP, 0, 0, 0),
            Instr::abx(Op::LOADK, 1, 0),
            Instr::asbx(Op::LOADINT, 2, 1),
            abc(Op::INSERTMAP, 0, 1, 2),
            Instr::asbx(Op::LOADINT, 1, 5),
            Instr::asbx(Op::LOADINT, 2, 2),
            abc(Op::INSERTMAP, 0, 1, 2),
            Instr::abx(Op::LOADK, 1, 0),
            Instr::asbx(Op::LOADINT, 2, 9),
            abc(Op::INSERTMAP, 0, 1, 2),
            ret(0),
        ],
    );
    f.constants = vec![Constant::Str("a".into())];
    assert_eq!(ok(&module(f)), "{a: 9, \"5\": 2}");
    // A map literal's key that is neither a string nor an int.
    let (_, w) = walker_run("roll m = {[k]: 1}\n", &[("k", Value::float(1.5))]);
    let f = main_fn(
        3,
        vec![
            abc(Op::NEWMAP, 0, 0, 0),
            Instr::asbx(Op::LOADNULL, 1, 0),
            abc(Op::INSERTMAP, 0, 1, 2),
            ret(0),
        ],
    );
    let e = err(&module(f));
    if let Some(w) = w {
        assert_eq!(e.message, w.message.replace("float", "null"));
    }
    assert_eq!(e.message, "map keys must be strings, got null");
    assert_eq!(at_pc(&e), Some(2));
    // appendlist and insertmap on what is not a list or a map: a lowering
    // that wrote them wrong, an internal error at the instruction.
    for (op, what) in [(Op::APPENDLIST, "no list"), (Op::INSERTMAP, "no map")] {
        let f = main_fn(3, vec![abc(op, 0, 1, 2), ret(0)]);
        let e = err(&module(f));
        assert_eq!(e.kind, Kind::Internal);
        assert!(e.message.contains(what), "{}", e.message);
        assert_eq!(at_pc(&e), Some(0));
    }
}

#[test]
fn wide_data_instructions_name_registers_past_255() {
    let mut f = main_fn(
        300,
        vec![
            Instr::asbx(Op::LOADINT, 0, 0), // pc 0: R0 = 0
            wide_prefix(1, 0),
            abc(Op::NEWMAP, 0, 0, 0), // pc 1: R256 = {}
            wide_prefix(1, 0),
            abc(Op::NEWLIST, 1, 0, 0), // pc 3: R257 = []
            wide_prefix(1, 0),
            Instr::asbx(Op::LOADINT, 2, 5), // pc 5: R258 = 5
            wide_prefix(1, 0x0001),
            abc(Op::APPENDLIST, 1, 2, 0), // pc 7: R257.push(R258)
            wide_prefix(1, 0x0100),
            abc(Op::SETFIELD, 0, 0, 2), // pc 9: R256.k = R258
            wide_prefix(1, 0x0001),
            abc(Op::GETFIELD, 3, 0, 0), // pc 11: R259 = R256.k
            wide_prefix(1, 0x0001),
            abc(Op::GETINDEX, 4, 1, 0), // pc 13: R260 = R257[R0]
            wide_prefix(1, 0x0100),
            abc(Op::SETINDEX, 1, 0, 3), // pc 15: R257[R0] = R259
            wide_prefix(1, 0),
            Instr::abx(Op::LOADK, 5, 1), // pc 17: R261 = "z"
            wide_prefix(1, 0x0101),
            abc(Op::INSERTMAP, 0, 5, 4), // pc 19: R256[R261] = R260
            wide_prefix(1, 0x0001),
            abc(Op::INTERP, 6, 0, 1), // pc 21: R262 = "${R256}${R257}"
            wide_prefix(1, 0),
            abc(Op::EXHALE, 6, 1, 0), // pc 23
            wide_prefix(1, 0x0001),
            abc(Op::MOV, 7, 1, 0), // pc 25: R263 = R257
            wide_prefix(1, 0),
            abc(Op::CALLM, 7, 2, 0), // pc 27: R263 = R263.len()
            wide_prefix(1, 0),
            ret(7),
        ],
    );
    f.constants = vec![
        Constant::Str("k".into()),
        Constant::Str("z".into()),
        Constant::Str("len".into()),
    ];
    let (out, r) = vm_run(&module(f), Vec::new());
    assert_eq!(out, "{k: 5, z: 5}[5]\n");
    assert_eq!(r.ok().map(|v| v.repr()), Some("1".to_string()));
}

/// Objects for the data table, made fresh for each engine in every case
/// (stores change them).
fn data_objects() -> Vec<Value> {
    let mut m = IndexMap::new();
    m.insert("a".to_string(), Value::Int(1));
    m.insert("b c".to_string(), Value::list(vec![Value::Int(2)]));
    let math = crate::stdlib::prelude()
        .into_iter()
        .find(|(n, _)| *n == "math")
        .map(|(_, m)| m)
        .expect("math");
    vec![
        Value::list(vec![Value::Int(1), Value::str("x"), Value::list(vec![])]),
        Value::list(vec![]),
        Value::map(m),
        Value::map(IndexMap::new()),
        Value::str("héllo😀"),
        Value::str(""),
        Value::Null,
        Value::bool(true),
        Value::Int(7),
        Value::float(2.5),
        math,
        Value::Builtin(Rc::new(
            *crate::stdlib::builtin_catalogue()[catalogue_index("len")],
        )),
    ]
}

#[test]
fn the_vm_and_the_interpreter_agree_on_every_data_operation() {
    let keys = [
        Value::Int(0),
        Value::Int(1),
        Value::Int(-1),
        Value::Int(5),
        Value::Int(-9),
        Value::Int(i64::MIN),
        Value::str("a"),
        Value::str("zz"),
        Value::str("b c"),
        Value::float(1.0),
        Value::Null,
        Value::bool(true),
    ];
    let getindex = {
        let mut f = main_fn(3, vec![abc(Op::GETINDEX, 2, 0, 1), ret(2)]);
        f.arity = 2;
        module(f)
    };
    let setindex = {
        let mut f = main_fn(
            3,
            vec![
                Instr::asbx(Op::LOADINT, 2, 9),
                abc(Op::SETINDEX, 0, 1, 2),
                ret(0),
            ],
        );
        f.arity = 2;
        module(f)
    };
    let n_objects = data_objects().len();
    let mut compared = 0;
    let show = |r: Result<Value, Diagnostic>| match r {
        Ok(v) => v.repr(),
        Err(e) => said(&e),
    };
    let walked = |src: &str, vars: &[(&str, Value)]| match walker_run(src, vars) {
        (out, None) => out.trim_end_matches('\n').to_string(),
        (_, Some(e)) => said(&e),
    };
    for i in 0..n_objects {
        for k in &keys {
            let o = || data_objects().swap_remove(i);
            let want = walked("exhale repr(o[k])\n", &[("o", o()), ("k", k.clone())]);
            let got = show(vm_run(&getindex, vec![o(), k.clone()]).1);
            assert_eq!(
                got,
                want,
                "getindex {} {}",
                data_objects()[i].repr(),
                k.repr()
            );

            let want = walked(
                "o[k] = 9\nexhale repr(o)\n",
                &[("o", o()), ("k", k.clone())],
            );
            let got = show(vm_run(&setindex, vec![o(), k.clone()]).1);
            assert_eq!(
                got,
                want,
                "setindex {} {}",
                data_objects()[i].repr(),
                k.repr()
            );
            compared += 2;
        }
        for name in ["a", "zz", "len", "abs", "name"] {
            let mut f = main_fn(2, vec![abc(Op::GETFIELD, 1, 0, 0), ret(1)]);
            f.arity = 1;
            f.constants = vec![Constant::Str(name.into())];
            let o = || data_objects().swap_remove(i);
            let want = walked(&format!("exhale repr(o.{name})\n"), &[("o", o())]);
            let got = show(vm_run(&module(f), vec![o()]).1);
            assert_eq!(got, want, "getfield {} .{name}", data_objects()[i].repr());

            let mut f = main_fn(
                2,
                vec![
                    Instr::asbx(Op::LOADINT, 1, 9),
                    abc(Op::SETFIELD, 0, 0, 1),
                    ret(0),
                ],
            );
            f.arity = 1;
            f.constants = vec![Constant::Str(name.into())];
            let want = walked(&format!("o.{name} = 9\nexhale repr(o)\n"), &[("o", o())]);
            let got = show(vm_run(&module(f), vec![o()]).1);
            assert_eq!(got, want, "setfield {} .{name}", data_objects()[i].repr());
            compared += 2;
        }
    }
    assert_eq!(compared, n_objects * (keys.len() + 5) * 2);
    // Each error is at the instruction.
    let e = vm_run(&getindex, vec![Value::list(vec![]), Value::Int(0)])
        .1
        .err()
        .expect("E504");
    assert_eq!((e.code, at_pc(&e)), ("E504", Some(0)));
    let e = vm_run(&setindex, vec![Value::Int(1), Value::Int(0)])
        .1
        .err()
        .expect("E405");
    assert_eq!((e.code, at_pc(&e)), ("E405", Some(1)));
}

// ----- method calls ------------------------------------------------------------------------

#[test]
fn callm_calls_the_interpreters_methods() {
    let mut fm = IndexMap::new();
    fm.insert(
        "f".to_string(),
        Value::Builtin(Rc::new(
            *crate::stdlib::builtin_catalogue()[catalogue_index("len")],
        )),
    );
    let math = crate::stdlib::prelude()
        .into_iter()
        .find(|(n, _)| *n == "math")
        .map(|(_, m)| m)
        .expect("math");
    let list = |xs: &[i64]| Value::list(xs.iter().map(|x| Value::Int(*x)).collect());
    // Each engine gets its own copy of the receiver: `push` changes it.
    let copy = |v: &Value| match v {
        Value::List(l) => Value::list(l.borrow().to_vec()),
        other => other.clone(),
    };
    let cases: Vec<(Value, &str, Vec<Value>)> = vec![
        (list(&[3, 1, 2]), "sort", vec![]),
        (Value::str("abc"), "upper", vec![]),
        (list(&[1, 2]), "push", vec![Value::Int(3)]),
        (list(&[1, 2]), "push", vec![]),
        (Value::map(fm), "f", vec![Value::str("abcd")]),
        (math.clone(), "abs", vec![Value::Int(-3)]),
        (math, "nope", vec![]),
        (Value::str("abc"), "uper", vec![]),
        (Value::Null, "upper", vec![]),
        (list(&[1, 2]), "slice", vec![Value::Int(1), Value::Int(2)]),
    ];
    for (recv, name, args) in cases {
        let n = args.len();
        let mut f = main_fn(1 + n as u32, vec![abc(Op::CALLM, 0, 0, n as u8), ret(0)]);
        f.arity = 1 + n as u16;
        f.constants = vec![Constant::Str(name.into())];
        let names: Vec<String> = (0..n).map(|i| format!("a{i}")).collect();
        let mut vars = vec![("r", copy(&recv))];
        for (i, a) in args.iter().enumerate() {
            vars.push((names[i].as_str(), a.clone()));
        }
        let src = format!("exhale repr(r.{name}({}))\n", names.join(", "));
        let want = match walker_run(&src, &vars) {
            (out, None) => out.trim_end_matches('\n').to_string(),
            (_, Some(e)) => said(&e),
        };
        let mut argv = vec![recv];
        argv.extend(args);
        let got = match vm_run(&module(f), argv).1 {
            Ok(v) => v.repr(),
            Err(e) => {
                assert_eq!(at_pc(&e), Some(0), "{}", e.message);
                said(&e)
            }
        };
        assert_eq!(got, want, "{src}");
    }
}

// ----- closures and cells -----------------------------------------------------------------

fn captures(kind: UpvalKind, index: u16) -> UpvalDesc {
    UpvalDesc { kind, index }
}

/// `pack() => <upvalue 0>`.
fn reads_upvalue(kind: UpvalKind, index: u16) -> BcFunction {
    let mut c = child_fn("", 0, 1, vec![abc(Op::CELLGET, 0, 0, 0), ret(0)]);
    c.kind = FuncKind::Lambda;
    c.upvalues = vec![captures(kind, index)];
    c
}

/// `for i in 0..3 { <per-turn> fs.push(pack() => <i or k>) }` then
/// `for f in fs { exhale f() }`. `fresh` gives each turn its own cell for
/// `i` (the tree-walker's scope per turn); otherwise the body writes `i`
/// into `k` (R12), one variable declared before the loop.
fn closures_in_a_loop(fresh: bool) -> Module {
    let body = if fresh {
        vec![abc(Op::CELLNEW, 4, 0, 0), abc(Op::NOP, 0, 0, 0)]
    } else {
        vec![abc(Op::NOP, 0, 0, 0), abc(Op::MOV, 12, 4, 0)]
    };
    let mut code = vec![
        abc(Op::NEWLIST, 0, 0, 0),      // pc 0: fs
        abc(Op::CELLNEW, 12, 0, 0),     // pc 1: roll k (a captured variable)
        Instr::asbx(Op::LOADINT, 1, 0), // pc 2
        Instr::asbx(Op::LOADINT, 2, 3), // pc 3
        Instr::asbx(Op::LOADINT, 3, 1), // pc 4
        steps(1, 0),                    // pc 5
        Instr::asbx(Op::FORPREP, 1, 7), // pc 6 -> 14
        steps(1, 1),                    // pc 7
    ];
    code.extend(body); // pc 8, 9
    code.extend([
        Instr::abx(Op::CLOSURE, 6, 0),   // pc 10
        abc(Op::MOV, 5, 0, 0),           // pc 11
        abc(Op::CALLM, 5, 0, 1),         // pc 12: fs.push(R6)
        Instr::asbx(Op::FORLOOP, 1, -7), // pc 13 -> 7
        steps(0, 0),                     // pc 14
        abc(Op::MOV, 7, 0, 0),           // pc 15
        steps(1, 0),                     // pc 16
        abc(Op::ITERPREP, 7, 0, 0),      // pc 17
        Instr::asbx(Op::ITERNEXT, 7, 5), // pc 18 -> 24
        steps(1, 1),                     // pc 19
        abc(Op::MOV, 11, 10, 0),         // pc 20
        abc(Op::CALL, 11, 0, 0),         // pc 21
        abc(Op::EXHALE, 11, 1, 0),       // pc 22
        Instr::asbx(Op::LOOP, 0, -6),    // pc 23 -> 18
        steps(0, 0),                     // pc 24
        ret(0),
    ]);
    let mut f = main_fn(13, code);
    f.constants = vec![Constant::Str("push".into())];
    f.children = vec![reads_upvalue(
        UpvalKind::ParentLocal,
        if fresh { 4 } else { 12 },
    )];
    module(f)
}

#[test]
fn closures_capture_per_iteration() {
    let (want, e) = walker_run(
        "roll fs = []\nfor i in 0..3 {\n  fs.push(pack() => i)\n}\nfor f in fs {\n  exhale f()\n}\n",
        &[],
    );
    assert!(e.is_none());
    assert_eq!(want, "0\n1\n2\n");
    let (got, r) = vm_run(&closures_in_a_loop(true), Vec::new());
    assert!(r.is_ok(), "{:?}", r.err().map(|e| e.message));
    assert_eq!(got, want);
    // One variable from before the loop: every closure sees its last value.
    let (want, e) = walker_run(
        "roll fs = []\nroll k = 0\nfor i in 0..3 {\n  k = i\n  fs.push(pack() => k)\n}\nfor f in fs {\n  exhale f()\n}\n",
        &[],
    );
    assert!(e.is_none());
    assert_eq!(want, "2\n2\n2\n");
    let (got, r) = vm_run(&closures_in_a_loop(false), Vec::new());
    assert!(r.is_ok());
    assert_eq!(got, want);
}

/// What a closure sees is the variable, whichever of the two forms it has
/// it in: scripts of every kind of capture give what the tree-walker gives,
/// on every machine. With each, how many of its closures the VM makes
/// between two runs of its loop at the least.
#[test]
fn what_a_closure_sees_is_the_tree_walkers() {
    let scripts: &[(&str, u64, &str)] = &[
        // Nothing, one variable, several, a parameter and a loop's own.
        ("roll fs = []\nfor i in 0..3 {\n  fs.push(pack(x) => x + 1)\n}\nexhale fs.map(pack(f) => f(1))\n", 3, "[2, 2, 2]\n"),
        ("roll fs = []\nfor i in 0..3 {\n  fs.push(pack(x) => x + i)\n}\nexhale fs.map(pack(f) => f(10))\n", 3, "[10, 11, 12]\n"),
        ("pull five(a, b) {\n  roll fs = []\n  for i in 0..3 {\n    stick c = \"c${i}\"\n    stick d = [i]\n    fs.push(pack(x) => [a, b, c, d, i, x])\n  }\n  snuff fs\n}\nfor f in five(1, \"b\") {\n  exhale f(null)\n}\n", 3,
         "[1, \"b\", \"c0\", [0], 0, null]\n[1, \"b\", \"c1\", [1], 1, null]\n[1, \"b\", \"c2\", [2], 2, null]\n"),
        // Written after it was captured, by the function that declares it.
        ("roll n = 1\nstick f = pack() => n\nn = 2\nexhale f()\nn = 3\nexhale f()\n", 0, "2\n3\n"),
        // Written by the closure, and by a second one that shares it.
        ("pull pair() {\n  roll n = 0\n  pull up() {\n    n = n + 1\n    snuff n\n  }\n  snuff {up: up, now: pack() => n}\n}\nstick a = pair()\nstick b = pair()\na.up()\na.up()\nb.up()\nexhale a.now(), b.now()\n", 0, "2 1\n"),
        // One captured variable shared and one copied, in one closure.
        ("roll fs = []\nfor i in 0..3 {\n  roll n = i\n  pull add(by) {\n    n = n + by + i\n    snuff n\n  }\n  fs.push(add)\n}\nfor f in fs {\n  f(10)\n  exhale f(100)\n}\n", 0, "110\n113\n116\n"),
        // A captured list is the same list; a captured map the same map.
        ("roll xs = [1]\nstick m = {k: 1}\nstick push = pack(x) => xs.push(x)\nstick look = pack() => [xs, m.k]\nxs.push(2)\npush(3)\nm.k = 9\nexhale look(), xs\n", 0, "[[1, 2, 3], 9] [1, 2, 3]\n"),
        // A closure that captures a closure, three deep, and hands on what
        // it captured itself.
        ("pull wrap(f, by) {\n  snuff pack(x) => f(x) + by\n}\nroll f = pack(x) => x\nfor i in 0..4 {\n  f = wrap(f, i)\n}\nexhale f(100)\nstick three = pack(a) => pack(b) => pack(c) => [a, b, c]\nexhale three(1)(2)(3)\n", 1, "106\n[1, 2, 3]\n"),
        // Two variables handed on through a closure to one inside it, the
        // second first; and one of the two a shared one.
        (
            "stick deep = pack(a, b) => pack() => [a, pack() => [b, a]]\nstick r = deep(1, 2)()\nexhale r[0], r[1]()\n",
            0,
            "1 [2, 1]\n",
        ),
        (
            "pull outer(a) {\n  roll n = 0\n  snuff pack() => [a, {up: pack() => step(), now: pack() => [n, a]}]\n  pull step() {\n    n = n + 1\n    snuff n\n  }\n}\nstick o = outer(\"a\")()[1]\no.up()\no.up()\nexhale o.now()\n",
            0,
            "[2, \"a\"]\n",
        ),
        // Pulls that name themselves and each other.
        ("pull outer(n) {\n  pull even(k) {\n    if k == 0 {\n      snuff n\n    }\n    snuff odd(k - 1)\n  }\n  pull odd(k) {\n    if k == 0 {\n      snuff -n\n    }\n    snuff even(k - 1)\n  }\n  snuff even\n}\nexhale outer(7)(10), outer(8)(3)\n", 0, "7 -8\n"),
        // Kept in a map and called as its method, handed to a builtin, and
        // alive after everything it was made beside is gone.
        ("pull make(name) {\n  roll calls = 0\n  snuff {\n    hello: pack(who) => \"${name} to ${who}\",\n    each: pack(xs) => xs.map(pack(x) => name + str(x))\n  }\n}\nstick o = make(\"cig\")\nexhale o.hello(\"jay\"), o.each([1, 2])\n", 0, "cig to jay [\"cig1\", \"cig2\"]\n"),
        // Made on an error's way, and by a function that is run again.
        ("roll fs = []\nfor i in 0..4 {\n  try {\n    if i % 2 == 0 {\n      cough \"no ${i}\"\n    }\n    fs.push(pack() => \"yes ${i}\")\n  } ashtray err {\n    fs.push(pack() => err.message)\n  }\n}\nexhale fs.map(pack(f) => f())\n", 0, "[\"no 0\", \"yes 1\", \"no 2\", \"yes 3\"]\n"),
    ];
    for (src, at_least, want) in scripts {
        let before = quick_closures();
        assert_eq!(script_agrees_under_bodies(src, 0), *want, "{src}");
        let made = quick_closures() - before;
        assert!(made >= *at_least, "{src}: {made} closures by the short way");
    }
}

/// A `try` that has a record is opened and closed between two runs of the fast loop, and
/// whatever is raised, left or run last finds the tries that are open.
#[test]
fn a_try_is_opened_and_closed_beside_the_fast_loop() {
    let tries = || super::QUICK_TRIES.with(std::cell::Cell::get);
    for (src, want, at_least) in [
        // Nothing is raised: in and out of it each turn.
        (
            "roll t = 0\nfor i in 0..10 {\n  try {\n    t += i\n  } ashtray e {\n    t = -1\n  }\n}\nexhale t\n",
            "45\n",
            20,
        ),
        // An error in every other turn. The catch closes the try as well.
        (
            "stick xs = [1, 2, 3]\nroll t = 0\nfor i in 0..6 {\n  try {\n    t += xs[i]\n  } ashtray e {\n    t += 100 + len(e.kind)\n  }\n}\nexhale t\n",
            "327\n",
            12,
        ),
        // One inside another: the inner one's error is not the outer one's, and
        // what the inner catch raises is.
        (
            "roll got = []\nfor i in 0..3 {\n  try {\n    try {\n      cough \"in ${i}\"\n    } ashtray e {\n      if i == 1 {\n        cough \"again\"\n      }\n      got.push(e.message)\n    }\n    got.push(i)\n  } ashtray e {\n    got.push(\"out: ${e.message}\")\n  }\n}\nexhale got\n",
            "[\"in 0\", 0, \"out: again\", \"in 2\", 2]\n",
            10,
        ),
        // Left by `break`, `continue` and `snuff`, and entered again.
        (
            "pull first(xs) {\n  for x in xs {\n    try {\n      if x == null {\n        continue\n      }\n      snuff x\n    } ashtray e {\n      snuff \"no\"\n    }\n  }\n  snuff null\n}\nroll n = 0\nwhile true {\n  try {\n    n += 1\n    if n > 3 {\n      break\n    }\n  } ashtray e {\n    n = -1\n  }\n}\nexhale first([null, null, 7]), first([]), n\n",
            "7 null 4\n",
            7,
        ),
        // With a `finally` only the way in is short: what it goes on to is kept.
        (
            "roll log = []\npull f(i) {\n  try {\n    if i == 1 {\n      cough {code: i}\n    }\n    snuff i\n  } ashtray e {\n    snuff [e.code, e.line]\n  } finally {\n    log.push(i)\n  }\n}\nexhale f(0), f(1), f(2), log\n",
            "0 [1, 5] 2 [0, 1, 2]\n",
            3,
        ),
        // An error that no catch takes goes on out of the function, by the tries
        // that are still open in its callers.
        (
            "pull deep(n) {\n  if n == 0 {\n    snuff 1 % 0\n  }\n  try {\n    deep(n - 1)\n  } finally {\n    n = 0\n  }\n}\ntry {\n  deep(3)\n} ashtray e {\n  exhale e.kind, e.line\n}\n",
            "runtime 3\n",
            4,
        ),
    ] {
        let before = tries();
        let printed = quiet::kept(|| script_agrees_under_bodies(src, 0));
        assert_eq!(printed, want, "{src}");
        let quick = tries() - before;
        assert!(quick >= at_least, "{src}: {quick} by the short way");
    }
}

/// Behind what the loop across frames runs itself, with no frame switched, a body is
/// entered as it is anywhere else. A loop that has its only way in there would run as
/// bytecode to its end otherwise.
#[test]
fn a_body_is_entered_behind_a_try_and_behind_a_closure() {
    let tries = "roll t = 0\nfor i in 0..100 {\n  try {\n    t += i\n  } ashtray e {\n    t = -1\n  }\n}\nexhale t\n";
    let makes = "roll t = 0\nfor i in 0..100 {\n  stick f = pack() => i\n  t += f()\n}\nexhale t\n";
    for (src, op) in [
        (tries, Op::TRY_ENTER),
        (tries, Op::TRY_LEAVE),
        (makes, Op::CLOSURE),
    ] {
        let ast = crate::syntax::parse(src).expect("parses");
        let bytes = crate::lower::module_bytes(&ast, "t.cig").expect("lowers");
        let open = || super::open(bytes.clone()).expect("opens");
        let looked_at = open();
        looked_at.ready(0, Span::default()).expect("a function");
        let code = &looked_at.funcs.get(0).expect("the top level").code;
        let at = code.iter().flatten().find(|d| d.op == op);
        let behind = at.map(|d| d.pc + d.width).expect("the instruction");
        super::stack_starts_here(2 << 20);
        let turns = || {
            let p = open();
            p.attach_test_body_resuming_at(0, &[behind]);
            let (before, buf, mut i) = (entered(), Buf::default(), interp());
            i.out = Box::new(buf.clone());
            super::native::ONE_AT_A_TIME.with(|c| c.set(true));
            let ran = run_script(&mut i, &p);
            super::native::ONE_AT_A_TIME.with(|c| c.set(false));
            ran.expect("ran");
            assert_eq!(buf.text(), "4950\n");
            entered() - before
        };
        // A `try` with no record, and one with.
        for turns in [turns(), quiet::kept(turns)] {
            assert!(
                turns >= 100,
                "behind {op:?}: entered in {turns} of 100 turns"
            );
        }
    }
}

/// A captured variable is written in the fast loop, whatever it holds and
/// whatever it is given, and everyone who has the variable sees it.
#[test]
fn a_captured_variable_is_written_in_the_fast_loop() {
    let writes = || super::CAPTURED_WRITES.with(std::cell::Cell::get);
    for (src, want, at_least) in [
        // A number over a number, read by the function that declares it and
        // by another closure.
        (
            "roll n = 0\npull add(by) {\n  n += by\n}\npull now() {\n  snuff n\n}\n\
             for i in 0..4 {\n  add(i)\n}\nadd(0.5)\nexhale n, now()\n",
            "6.5 6.5\n",
            5,
        ),
        // What owns memory over what does, and back to nothing.
        (
            "roll v = \"a\"\npull put(x) {\n  roll was = v\n  v = x\n  snuff was\n}\n\
             exhale put([1, 2]), put({k: 1}), put(\"b\"), put(null), v\n",
            "a [1, 2] {k: 1} b null\n",
            4,
        ),
        // The variable was the last to hold what the new value lay in.
        (
            "roll xs = [[[7]]]\npull down() {\n  xs = xs[0]\n}\ndown()\ndown()\nexhale xs\n",
            "[7]\n",
            2,
        ),
        // The function that has the variable is what the variable holds.
        (
            "roll me = 1\npull put() {\n  me = put\n}\nput()\nput()\nexhale me == put\n",
            "true\n",
            2,
        ),
    ] {
        let before = writes();
        assert_eq!(script_agrees_under_bodies(src, 0), want, "{src}");
        let made = writes() - before;
        assert!(made >= at_least, "{src}: {made} writes in the fast loop");
    }
}

/// A closure has a copy of what it captured from a register without a
/// cell, and a copy is not a variable to write: the lowering never asks
/// for it (a slot a closure writes has a cell), and a module by hand that
/// does stops there, wherever the write stands and whoever hands the copy
/// on.
#[test]
fn a_copy_a_closure_has_is_not_written() {
    for op in [Op::SETUP, Op::CELLSET] {
        for through in [false, true] {
            let mut writes = child_fn("", 0, 1, vec![abc(op, 0, 0, 0), ret(0)]);
            writes.kind = FuncKind::Lambda;
            let of = match through {
                true => UpvalKind::ParentUpvalue,
                false => UpvalKind::ParentLocal,
            };
            writes.upvalues = vec![captures(of, 0)];
            let child = if through {
                let mut middle = child_fn("", 0, 1, vec![Instr::abx(Op::CLOSURE, 0, 0), ret(0)]);
                middle.kind = FuncKind::Lambda;
                middle.upvalues = vec![captures(UpvalKind::ParentLocal, 0)];
                middle.children = vec![writes];
                middle
            } else {
                writes
            };
            let mut code = vec![Instr::abx(Op::CLOSURE, 1, 0), abc(Op::CALL, 1, 0, 0)];
            if through {
                code.push(abc(Op::CALL, 1, 0, 0));
            }
            code.push(ret(1));
            let mut f = main_fn(2, code);
            f.children = vec![child];
            let e = match exec(&module(f)) {
                Err(e) => e,
                Ok(v) => panic!("{op} wrote a copy and gave {}", v.repr()),
            };
            assert_eq!(e.code, "E900", "{e:?}");
            let said = format!("`{op}` writes a variable its closure has a copy of");
            assert!(e.message.contains(&said), "{e:?}");
        }
    }
}

#[test]
fn cells_share_a_variable_between_a_function_and_its_closures() {
    // roll n = 0; pull inc() { n = n + 1 }; inc(); inc(); exhale n
    let (want, _) = walker_run(
        "roll n = 0\npull inc() {\n  n = n + 1\n}\ninc()\ninc()\nexhale n\n",
        &[],
    );
    let mut inc = child_fn(
        "inc",
        0,
        2,
        vec![
            abc(Op::CELLGET, 0, 0, 0),
            abc(Op::ADDK, 0, 0, 0),
            abc(Op::CELLSET, 0, 0, 0),
            abc(Op::LOADNULL, 1, 0, 0),
            ret(1),
        ],
    );
    inc.constants = vec![Constant::Int(1)];
    inc.upvalues = vec![captures(UpvalKind::ParentLocal, 0)];
    let mut f = main_fn(
        3,
        vec![
            Instr::asbx(Op::LOADINT, 0, 0),
            abc(Op::CELLNEW, 0, 0, 0),
            Instr::abx(Op::CLOSURE, 1, 0),
            abc(Op::MOV, 2, 1, 0),
            abc(Op::CALL, 2, 0, 0),
            abc(Op::MOV, 2, 1, 0),
            abc(Op::CALL, 2, 0, 0),
            abc(Op::EXHALE, 0, 1, 0),
            ret(0),
        ],
    );
    f.children = vec![inc];
    let (got, r) = vm_run(&module(f), Vec::new());
    assert_eq!(got, want);
    assert_eq!(r.ok().map(|v| v.repr()), Some("2".to_string()));

    // The parent's writes reach the closure too, and a closure of a closure
    // shares through its parent's upvalue (getup/setup, kind 1).
    let mut grand = child_fn(
        "",
        0,
        1,
        vec![
            Instr::asbx(Op::LOADINT, 0, 40),
            abc(Op::SETUP, 0, 0, 0),
            abc(Op::GETUP, 0, 0, 0),
            ret(0),
        ],
    );
    grand.kind = FuncKind::Lambda;
    grand.upvalues = vec![captures(UpvalKind::ParentUpvalue, 0)];
    let mut middle = child_fn("", 0, 1, vec![Instr::abx(Op::CLOSURE, 0, 0), ret(0)]);
    middle.kind = FuncKind::Lambda;
    middle.upvalues = vec![captures(UpvalKind::ParentLocal, 0)];
    middle.children = vec![grand];
    let mut f = main_fn(
        3,
        vec![
            abc(Op::CELLNEW, 0, 0, 0),
            Instr::abx(Op::CLOSURE, 1, 0),  // middle, over R0's cell
            Instr::asbx(Op::LOADINT, 0, 2), // the parent writes the cell
            abc(Op::CALL, 1, 0, 0),         // R1 = grand
            abc(Op::CALL, 1, 0, 0),         // grand sets the cell to 40
            abc(Op::ADD, 2, 0, 1),          // 40 + 40
            ret(2),
        ],
    );
    f.children = vec![middle];
    assert_eq!(ok(&module(f)), "80");

    // A register with no cell is captured as a copy: later writes of the
    // parent do not reach it, however often it is read.
    let mut own = child_fn(
        "",
        0,
        1,
        vec![abc(Op::GETUP, 0, 0, 0), abc(Op::ADDK, 0, 0, 0), ret(0)],
    );
    own.kind = FuncKind::Lambda;
    own.constants = vec![Constant::Int(1)];
    own.upvalues = vec![captures(UpvalKind::ParentLocal, 0)];
    let mut f = main_fn(
        4,
        vec![
            Instr::asbx(Op::LOADINT, 0, 10),
            Instr::abx(Op::CLOSURE, 1, 0),
            Instr::asbx(Op::LOADINT, 0, 100),
            abc(Op::MOV, 2, 1, 0),
            abc(Op::CALL, 2, 0, 0), // 11
            abc(Op::MOV, 3, 1, 0),
            abc(Op::CALL, 3, 0, 0), // 11
            abc(Op::ADD, 2, 2, 3),
            abc(Op::ADD, 2, 2, 0), // 11 + 11 + 100
            ret(2),
        ],
    );
    f.children = vec![own];
    assert_eq!(ok(&module(f)), "122");

    // A pull that calls itself: its closure captures its own cell.
    let mut fact = child_fn(
        "fact",
        1,
        4,
        vec![
            Instr::asbx(Op::LOADINT, 1, 1),
            abc(Op::LEJ, 0, 1, 4), // n <= 1 -> ret 1
            abc(Op::CELLGET, 2, 0, 0),
            abc(Op::SUBK, 3, 0, 0),
            abc(Op::CALL, 2, 1, 0),
            abc(Op::MUL, 1, 0, 2),
            ret(1),
        ],
    );
    fact.constants = vec![Constant::Int(1)];
    fact.upvalues = vec![captures(UpvalKind::ParentLocal, 0)];
    let mut f = main_fn(
        3,
        vec![
            abc(Op::CELLNEW, 0, 0, 0),
            Instr::abx(Op::CLOSURE, 0, 0),
            abc(Op::MOV, 1, 0, 0),
            Instr::asbx(Op::LOADINT, 2, 10),
            abc(Op::CALL, 1, 1, 0),
            ret(1),
        ],
    );
    f.children = vec![fact];
    assert_eq!(ok(&module(f)), "3628800");
}

// ----- re-entry ------------------------------------------------------------------------------

/// `pack(x) => x * 10 + k`, `k` captured from the parent's R(k_reg).
fn times_ten_plus(k_reg: u16) -> BcFunction {
    let mut c = child_fn(
        "",
        1,
        3,
        vec![
            abc(Op::MULK, 1, 0, 0),
            abc(Op::CELLGET, 2, 0, 0),
            abc(Op::ADD, 1, 1, 2),
            ret(1),
        ],
    );
    c.kind = FuncKind::Lambda;
    c.constants = vec![Constant::Int(10)];
    c.upvalues = vec![captures(UpvalKind::ParentLocal, k_reg)];
    c
}

#[test]
fn a_builtin_calls_back_a_compiled_function() {
    // R0 = xs (argument); R1 = k = 5; R3 = xs.map(f) with f over k.
    let mut f = main_fn(
        5,
        vec![
            Instr::asbx(Op::LOADINT, 1, 5),
            Instr::abx(Op::CLOSURE, 4, 0),
            abc(Op::MOV, 3, 0, 0),
            abc(Op::CALLM, 3, 0, 1),
            ret(3),
        ],
    );
    f.arity = 1;
    f.constants = vec![Constant::Str("map".into())];
    f.children = vec![times_ten_plus(1)];
    let xs = Value::list(vec![Value::Int(1), Value::Int(2), Value::Int(3)]);
    let (_, r) = vm_run(&module(f.clone()), vec![xs]);
    assert_eq!(r.ok().map(|v| v.repr()), Some("[15, 25, 35]".to_string()));
    // sort_by with a compiled key.
    f.constants = vec![Constant::Str("sort_by".into())];
    let xs = Value::list(vec![Value::Int(-3), Value::Int(1), Value::Int(-2)]);
    let (_, r) = vm_run(&module(f.clone()), vec![xs]);
    assert_eq!(r.ok().map(|v| v.repr()), Some("[-3, -2, 1]".to_string()));
    // An error inside the callback comes out with its own code.
    f.constants = vec![Constant::Str("map".into())];
    let xs = Value::list(vec![Value::Int(1), Value::str("x")]);
    let (_, r) = vm_run(&module(f), vec![xs]);
    let e = r.err().expect("an error");
    assert_eq!(e.code, "E403");
}

#[test]
fn compiled_and_interpreted_functions_are_interchangeable() {
    // A compiled `add` and a compiled closure, as values.
    let mut f = main_fn(1, vec![Instr::abx(Op::CLOSURE, 0, 0), ret(0)]);
    f.children = vec![add_fn()];
    let add = exec(&module(f)).expect("add");
    let mut f = main_fn(
        3,
        vec![
            Instr::asbx(Op::LOADINT, 1, 7),
            Instr::abx(Op::CLOSURE, 0, 0),
            ret(0),
        ],
    );
    f.children = vec![times_ten_plus(1)];
    let scaled = exec(&module(f)).expect("a closure");

    // The tree-walker calls them as it calls its own.
    let src = "exhale add(2, 40)\nexhale [1, 2].map(scaled)\nexhale [[1, 2], [3, 4]].map(pack(p) => add(p[0], p[1]))\nexhale repr(add), type_of(scaled)\n";
    let (out, e) = walker_run(src, &[("add", add.clone()), ("scaled", scaled)]);
    assert!(e.is_none(), "{:?}", e.map(|e| e.message));
    assert_eq!(out, "42\n[17, 27]\n[3, 7]\n<pull add> function\n");
    // ... with the same errors: arity (E401) at the call.
    let (_, compiled) = walker_run("add(1)\n", &[("add", add.clone())]);
    let (_, walked) = walker_run("pull add(a, b) {\n  snuff a + b\n}\nadd(1)\n", &[]);
    let (c, w) = (compiled.expect("E401"), walked.expect("E401"));
    assert_eq!(said(&c), said(&w));
    assert_eq!(c.line, Some(1));
    // A compiled function's error inside a callback comes out of the
    // tree-walker with its code.
    let (_, e) = walker_run(
        "[\"x\"].map(pack(s) => add(s, 1))\n",
        &[("add", add.clone())],
    );
    assert_eq!(e.expect("E403").code, "E403");

    // The VM calls an interpreted function handed to it, and a compiled
    // function of another program, through the interpreter.
    let (_, e) = walker_run("roll g = pack(x) => x * 3\n", &[]);
    assert!(e.is_none());
    let program = crate::syntax::parse("roll g = pack(x) => x * 3\nexhale g\n").expect("parses");
    let mut i = interp();
    i.run_program(&program).expect("runs");
    let g = i.globals.get("g").expect("g");
    let mut f = main_fn(
        3,
        vec![
            Instr::asbx(Op::LOADINT, 2, 14),
            abc(Op::MOV, 1, 0, 0),
            abc(Op::CALL, 1, 1, 0),
            ret(1),
        ],
    );
    f.arity = 1;
    let m = module(f);
    assert_eq!(
        exec_with(&m, vec![g]).ok().map(|v| v.repr()),
        Some("42".to_string())
    );
    let mut f = main_fn(
        4,
        vec![
            Instr::asbx(Op::LOADINT, 2, 14),
            Instr::asbx(Op::LOADINT, 3, 28),
            abc(Op::MOV, 1, 0, 0),
            abc(Op::CALL, 1, 2, 0),
            ret(1),
        ],
    );
    f.arity = 1;
    assert_eq!(
        exec_with(&module(f), vec![add]).ok().map(|v| v.repr()),
        Some("42".to_string())
    );
}

/// The same through a call that names its receiver in a list of operands,
/// which goes to its instruction by another way than `callm` does.
#[test]
fn a_reentered_call_through_a_list_counts_depth_as_a_call() {
    let src = "roll o = {}\no.go = pack() => o.go()\no.go()\n";
    let ast = crate::syntax::parse(src).expect("parses");
    let bytes = crate::lower::module_bytes(&ast, "t.cig").expect("lowers");
    let main = cig_bytecode::parse_module(&bytes).expect("a module").main;
    for f in std::iter::once(&main).chain(&main.children) {
        let mut ops = cig_bytecode::instr::walk(&f.instrs).filter_map(|d| Some(d.ok()?.op));
        assert!(ops.any(|op| op == Op::CALLM_L), "{}", f.name);
    }
    let e = std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(move || {
            let p = script_program(src);
            let mut i = interp();
            let r = run(&mut i, &p);
            assert_eq!(i.call_depth_for_tests(), 0, "the depth is given back");
            r.err().map(|e| (e.code, e.message))
        })
        .expect("thread")
        .join()
        .expect("joined")
        .expect("E506");
    assert_eq!(e.0, "E506");
}

#[test]
fn a_reentered_call_counts_depth_as_a_call() {
    // pull f(n) { snuff [n].map(f) } recurses through a builtin until E506.
    let mut rec = child_fn(
        "f",
        1,
        4,
        vec![
            abc(Op::NEWLIST, 1, 1, 0),
            abc(Op::APPENDLIST, 1, 0, 0),
            abc(Op::CELLGET, 2, 0, 0),
            abc(Op::CALLM, 1, 0, 1),
            ret(1),
        ],
    );
    rec.constants = vec![Constant::Str("map".into())];
    rec.upvalues = vec![captures(UpvalKind::ParentLocal, 0)];
    let mut f = main_fn(
        3,
        vec![
            abc(Op::CELLNEW, 0, 0, 0),
            Instr::abx(Op::CLOSURE, 0, 0),
            abc(Op::MOV, 1, 0, 0),
            Instr::asbx(Op::LOADINT, 2, 0),
            abc(Op::CALL, 1, 1, 0),
            ret(1),
        ],
    );
    f.children = vec![rec];
    let m = module(f);
    // Each level is a builtin and a VM again on the Rust stack: 4000 of
    // them fit in the stack `cig` gives its evaluator (256 MiB), even
    // unoptimized.
    let e = std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(move || {
            let mut i = interp();
            let r = run(&mut i, &program(&m));
            assert_eq!(i.call_depth_for_tests(), 0, "the depth is given back");
            r.err().map(|e| (e.code, e.message))
        })
        .expect("thread")
        .join()
        .expect("joined")
        .expect("E506");
    assert_eq!(e.0, "E506");
    assert_eq!(
        e.1,
        "call depth exceeded 4000; is there unbounded recursion?"
    );
}

// ----- try, catch, finally ------------------------------------------------------------------

/// A function written with labels: jumps and handler pcs name a label,
/// resolved by [`Asm::finish`]. Positions are given as source spans, each
/// a line row at the next instruction.
#[derive(Default)]
struct Asm {
    code: Vec<Instr>,
    fixups: Vec<(usize, &'static str)>,
    labels: std::collections::HashMap<&'static str, u32>,
    lines: Vec<LineEntry>,
    consts: Vec<Constant>,
    /// (start, end, catch, catch register, finally).
    handlers: Vec<(
        &'static str,
        &'static str,
        &'static str,
        u32,
        Option<&'static str>,
    )>,
    children: Vec<BcFunction>,
}

impl Asm {
    fn k(&mut self, c: Constant) -> u16 {
        let i = self.consts.iter().position(|x| *x == c).unwrap_or_else(|| {
            self.consts.push(c);
            self.consts.len() - 1
        });
        i as u16
    }
    fn s(&mut self, s: &str) -> u16 {
        self.k(Constant::Str(s.to_string()))
    }
    fn i(&mut self, i: Instr) -> &mut Self {
        self.code.push(i);
        self
    }
    fn op(&mut self, op: Op, a: u8, b: u8, c: u8) -> &mut Self {
        self.i(abc(op, a, b, c))
    }
    fn label(&mut self, l: &'static str) -> &mut Self {
        self.labels.insert(l, self.code.len() as u32);
        self
    }
    /// An AsBx jump (`jmp`, `loop`, `test`, `testn`) to `l`.
    fn jump(&mut self, op: Op, a: u8, l: &'static str) -> &mut Self {
        self.fixups.push((self.code.len(), l));
        self.i(Instr::asbx(op, a, 0))
    }
    /// A line row for the next instruction.
    fn at(&mut self, s: Span) -> &mut Self {
        let pc = self.code.len() as u32;
        self.lines.retain(|r| r.pc != pc);
        self.lines.push(row(pc, s));
        self
    }
    fn loadk(&mut self, r: u8, c: Constant) -> &mut Self {
        let k = self.k(c);
        self.i(Instr::abx(Op::LOADK, r, k))
    }
    fn exhale_str(&mut self, r: u8, s: &str) -> &mut Self {
        self.loadk(r, Constant::Str(s.to_string()))
            .op(Op::EXHALE, r, 1, 0)
    }
    fn getfield(&mut self, a: u8, b: u8, name: &str) -> &mut Self {
        let k = self.s(name) as u8;
        self.op(Op::GETFIELD, a, b, k)
    }
    fn addk(&mut self, a: u8, b: u8, n: i64) -> &mut Self {
        let k = self.k(Constant::Int(n)) as u8;
        self.op(Op::ADDK, a, b, k)
    }
    fn eqk(&mut self, a: u8, b: u8, n: i64) -> &mut Self {
        let k = self.k(Constant::Int(n)) as u8;
        self.op(Op::EQK, a, b, k)
    }
    fn try_enter(&mut self, h: u16) -> &mut Self {
        self.i(Instr::abx(Op::TRY_ENTER, 0, h))
    }
    fn try_leave(&mut self) -> &mut Self {
        self.op(Op::TRY_LEAVE, 0, 0, 0)
    }
    fn handler(
        &mut self,
        start: &'static str,
        end: &'static str,
        catch: &'static str,
        catch_reg: u32,
        finally: Option<&'static str>,
    ) -> &mut Self {
        self.handlers.push((start, end, catch, catch_reg, finally));
        self
    }
    fn finish(&mut self, name: &str, arity: u16, regs: u32) -> BcFunction {
        let at = |l: &str| *self.labels.get(l).unwrap_or_else(|| panic!("no label {l}"));
        let mut code = self.code.clone();
        for &(pc, l) in &self.fixups {
            let off = at(l) as i64 - pc as i64 - 1;
            let i = code[pc];
            code[pc] = Instr::asbx(i.op().expect("op"), i.a(), off as i16);
        }
        let mut f = if name.is_empty() {
            main_fn(regs, vec![])
        } else {
            child_fn(name, arity, regs, vec![])
        };
        f.span_base = SpanBase {
            byte_offset: 0,
            line: 1,
            col: 1,
        };
        f.region_rows = lexical_rows(&code);
        f.instrs = code;
        let mut lines = self.lines.clone();
        lines.sort_by_key(|r| r.pc);
        f.lines = lines;
        f.constants = self.consts.clone();
        f.children = std::mem::take(&mut self.children);
        f.handlers = self
            .handlers
            .iter()
            .map(|&(s, e, c, r, fin)| HandlerEntry {
                pc_start: at(s),
                pc_end: at(e),
                handler_pc: at(c),
                catch_reg: r,
                finally_pc: fin.map(at).unwrap_or(RESERVED_U32),
            })
            .collect();
        f
    }
}

/// The burn rows of `code` whose burns are written in order: each
/// `burn.enter` to the `burn.leave` that closes it, by nesting.
fn lexical_rows(code: &[Instr]) -> Vec<RegionRow> {
    let mut open = Vec::new();
    let mut rows = Vec::new();
    for d in cig_bytecode::instr::walk(code).filter_map(|d| d.ok()) {
        match d.op {
            Op::BURN_ENTER => open.push((d.pc, d.b_u)),
            Op::BURN_LEAVE => {
                if let Some((start, region)) = open.pop() {
                    rows.push(RegionRow {
                        pc_start: start,
                        pc_end: d.pc + d.width,
                        region,
                    });
                }
            }
            _ => {}
        }
    }
    rows
}

/// The span of the first `needle` in `src` (the n-th with `nth`), as the
/// parser gives it to the expression or statement that is that text (a
/// statement's span takes in the newline that ends it).
fn span_of(src: &str, needle: &str) -> Span {
    span_nth(src, needle, 0)
}

fn span_nth(src: &str, needle: &str, nth: usize) -> Span {
    let start = src
        .match_indices(needle)
        .nth(nth)
        .unwrap_or_else(|| panic!("no {needle:?} in the source"))
        .0;
    let line = src[..start].matches('\n').count() as u32 + 1;
    let col = src[..start].rfind('\n').map_or(start, |nl| start - nl - 1) as u32 + 1;
    Span::new(start, start + needle.len(), line, col)
}

/// How a run ended, as the two engines are compared on it: an `exit()`
/// by its code; an error by code, kind, message, hint and position.
fn ending(r: Option<Diagnostic>, exit: Option<i32>) -> String {
    match (exit, r) {
        (Some(code), _) => format!("exit {code}"),
        (None, None) => "ok".to_string(),
        (None, Some(d)) => format!(
            "{} {:?} {} {:?} {:?}:{:?} {:?}",
            d.code, d.kind, d.message, d.hint, d.line, d.col, d.span
        ),
    }
}

/// Run `src` on the tree-walker and `m` on the VM; both must print the
/// same bytes and end the same way. Returns what was printed.
fn agree(src: &str, m: &Module) -> String {
    let ast = crate::syntax::parse(src).expect("parses");
    let report = crate::check::check(&ast, &[]);
    assert!(report.ok(), "{src}: {:?}", report.errors);
    let wbuf = Buf::default();
    let mut w = interp();
    w.out = Box::new(wbuf.clone());
    let wr = w.run_program(&ast).err();
    let vbuf = Buf::default();
    let mut v = interp();
    v.out = Box::new(vbuf.clone());
    let vr = run(&mut v, &program(m)).err();
    assert_eq!(v.loop_depth, 0, "{src}: the loop depth is given back");
    assert_eq!(
        v.call_depth_for_tests(),
        0,
        "{src}: the depth is given back"
    );
    assert_eq!(vbuf.text(), wbuf.text(), "{src}: printed");
    let walked = ending(wr, w.exit_requested);
    assert_eq!(ending(vr, v.exit_requested), walked, "{src}: ending");
    // And sampled (decision 0004): the same bytes, the same end, the same
    // count of steps, with recordings asked for by the samples.
    for (quantum, steps) in [(7, 3), (61, 16)] {
        let sbuf = Buf::default();
        let mut s = interp();
        s.out = Box::new(sbuf.clone());
        let plan = TestSampling::every(quantum, steps);
        let (sr, _) = sampled(plan, || run(&mut s, &program(m)).err());
        assert_eq!(
            sbuf.text(),
            vbuf.text(),
            "{src}: printed, sampled every {quantum}"
        );
        assert_eq!(
            ending(sr, s.exit_requested),
            walked,
            "{src}: ending, sampled every {quantum}"
        );
        assert_eq!(
            s.steps(),
            v.steps(),
            "{src}: steps, sampled every {quantum}"
        );
        assert_eq!((s.loop_depth, s.call_depth_for_tests()), (0, 0), "{src}");
    }
    wbuf.text()
}

/// The `try` programs: CigScript, and the same by hand in bytecode.
fn try_programs() -> Vec<(&'static str, Module, &'static str)> {
    let mut out = Vec::new();
    let r = RESERVED_U32;

    // Fall-through: the finally runs, then the code after the try.
    let src = "try {\n  exhale \"a\"\n} finally {\n  exhale \"f\"\n}\nexhale \"end\"\n";
    let mut a = Asm::default();
    a.try_enter(0)
        .label("s")
        .exhale_str(0, "a")
        .try_leave()
        .label("e");
    a.jump(Op::JMP, 0, "end");
    a.label("fin").exhale_str(0, "f").try_leave();
    a.label("end")
        .exhale_str(0, "end")
        .op(Op::LOADNULL, 0, 0, 0)
        .i(ret(0));
    a.handler("s", "e", "fin", r, Some("fin"));
    out.push((src, module(a.finish("", 0, 2)), "a\nf\nend\n"));

    // An error: the catch reads it, then the finally runs.
    let src = "try {\n  exhale \"a\"\n  cough \"boom\"\n  exhale \"no\"\n} ashtray e {\n  exhale e.message\n} finally {\n  exhale \"f\"\n}\n";
    let mut a = Asm::default();
    a.try_enter(0).label("s").exhale_str(0, "a");
    a.loadk(0, Constant::Str("boom".into()))
        .at(span_of(src, "cough \"boom\"\n"))
        .op(Op::THROW, 0, 0, 0);
    a.exhale_str(0, "no")
        .try_leave()
        .label("e")
        .jump(Op::JMP, 0, "end");
    a.label("catch")
        .getfield(0, 1, "message")
        .op(Op::EXHALE, 0, 1, 0);
    a.try_leave().jump(Op::JMP, 0, "end");
    a.label("fin").exhale_str(0, "f").try_leave();
    a.label("end").op(Op::LOADNULL, 0, 0, 0).i(ret(0));
    a.handler("s", "e", "catch", 1, Some("fin"));
    out.push((src, module(a.finish("", 0, 2)), "a\nboom\nf\n"));

    // An error no catch takes: the finally runs and the error goes on,
    // from where it was raised.
    let src = "try {\n  exhale 1 / 0\n} finally {\n  exhale \"f\"\n}\nexhale \"no\"\n";
    let mut a = Asm::default();
    a.try_enter(0).label("s");
    a.i(Instr::asbx(Op::LOADINT, 1, 1))
        .i(Instr::asbx(Op::LOADINT, 2, 0));
    a.at(span_of(src, "1 / 0")).op(Op::DIV, 0, 1, 2);
    a.op(Op::EXHALE, 0, 1, 0)
        .try_leave()
        .label("e")
        .jump(Op::JMP, 0, "end");
    a.label("fin").exhale_str(0, "f").try_leave();
    a.label("end")
        .exhale_str(0, "no")
        .op(Op::LOADNULL, 0, 0, 0)
        .i(ret(0));
    a.handler("s", "e", "fin", r, Some("fin"));
    out.push((src, module(a.finish("", 0, 3)), "f\n"));

    // `break` and `continue` out of a try in a loop: the finally runs on
    // the way out of the turn.
    for (word, want) in [
        ("break", "1\nf\nf\nend\n"),
        ("continue", "1\nf\nf\n3\nf\nend\n"),
    ] {
        let src: &'static str = Box::leak(
            format!(
                "roll i = 0\nwhile i < 3 {{\n  i = i + 1\n  try {{\n    if i == 2 {{\n      {word}\n    }}\n    exhale i\n  }} finally {{\n    exhale \"f\"\n  }}\n}}\nexhale \"end\"\n"
            )
            .into_boxed_str(),
        );
        let mut a = Asm::default();
        a.i(Instr::asbx(Op::LOADINT, 0, 0)).i(steps(1, 0));
        a.label("top")
            .i(Instr::asbx(Op::LOADINT, 1, 3))
            .op(Op::LT, 2, 0, 1);
        a.jump(Op::TESTN, 2, "out").i(steps(1, 1)).addk(0, 0, 1);
        a.try_enter(0)
            .label("s")
            .eqk(2, 0, 2)
            .jump(Op::TESTN, 2, "skip");
        a.try_leave()
            .jump(Op::JMP, 0, if word == "break" { "out" } else { "cont" });
        a.label("skip").op(Op::EXHALE, 0, 1, 0).try_leave();
        a.label("e").jump(Op::JMP, 0, "cont");
        a.label("fin").exhale_str(1, "f").try_leave();
        a.label("cont").jump(Op::LOOP, 0, "top");
        a.label("out").i(steps(0, 0)).exhale_str(1, "end");
        a.op(Op::LOADNULL, 1, 0, 0).i(ret(1));
        a.handler("s", "e", "fin", r, Some("fin"));
        out.push((src, module(a.finish("", 0, 3)), want));
    }

    // `snuff` out of a try in a loop in a pull: the finally runs, and the
    // value snuffed is the one before it ran.
    let src = "pull f() {\n  roll i = 0\n  while true {\n    i = i + 1\n    try {\n      if i == 3 {\n        snuff i\n      }\n    } finally {\n      exhale \"f\", i\n      i = i + 10\n    }\n    i = i - 10\n  }\n}\nexhale f()\n";
    let mut c = Asm::default();
    c.i(Instr::asbx(Op::LOADINT, 0, 0)).i(steps(1, 0));
    c.label("top").i(steps(1, 1)).addk(0, 0, 1);
    c.try_enter(0)
        .label("s")
        .eqk(1, 0, 3)
        .jump(Op::TESTN, 1, "skip");
    c.op(Op::MOV, 3, 0, 0).try_leave().i(ret(3));
    c.label("skip")
        .try_leave()
        .label("e")
        .jump(Op::JMP, 0, "cont");
    c.label("fin")
        .loadk(1, Constant::Str("f".into()))
        .op(Op::MOV, 2, 0, 0);
    c.op(Op::EXHALE, 1, 2, 0).addk(0, 0, 10).try_leave();
    c.label("cont").addk(0, 0, -10).jump(Op::LOOP, 0, "top");
    c.op(Op::LOADNULL, 1, 0, 0).i(ret(1));
    c.handler("s", "e", "fin", r, Some("fin"));
    let mut a = Asm::default();
    a.children.push(c.finish("f", 0, 4));
    a.i(Instr::abx(Op::CLOSURE, 0, 0)).op(Op::CALL, 0, 0, 0);
    a.op(Op::EXHALE, 0, 1, 0).i(ret(0));
    out.push((src, module(a.finish("", 0, 1)), "f 1\nf 2\nf 3\n3\n"));

    // Nested: the inner catch raises, the inner finally runs, the outer
    // catch takes the new error.
    let src = "try {\n  try {\n    cough \"in\"\n  } ashtray e {\n    cough \"re \" + e.message\n  } finally {\n    exhale \"inner f\"\n  }\n} ashtray e {\n  exhale e.message, e.line\n}\nexhale \"end\"\n";
    let mut a = Asm::default();
    a.try_enter(0).label("os").try_enter(1).label("is");
    a.loadk(0, Constant::Str("in".into()))
        .at(span_of(src, "cough \"in\"\n"))
        .op(Op::THROW, 0, 0, 0);
    a.try_leave().label("ie").jump(Op::JMP, 0, "iend");
    a.label("icatch").loadk(0, Constant::Str("re ".into()));
    a.getfield(1, 2, "message")
        .at(span_of(src, "\"re \" + e.message"));
    a.op(Op::ADD, 0, 0, 1);
    a.at(span_of(src, "cough \"re \" + e.message\n"))
        .op(Op::THROW, 0, 0, 0);
    a.try_leave().jump(Op::JMP, 0, "iend");
    a.label("ifin").exhale_str(0, "inner f").try_leave();
    a.label("iend")
        .try_leave()
        .label("oe")
        .jump(Op::JMP, 0, "end");
    a.label("ocatch")
        .getfield(0, 3, "message")
        .getfield(1, 3, "line");
    a.op(Op::EXHALE, 0, 2, 0)
        .try_leave()
        .jump(Op::JMP, 0, "end");
    a.label("end")
        .exhale_str(0, "end")
        .op(Op::LOADNULL, 0, 0, 0)
        .i(ret(0));
    a.handler("os", "oe", "ocatch", 3, None);
    a.handler("is", "ie", "icatch", 2, Some("ifin"));
    out.push((src, module(a.finish("", 0, 4)), "inner f\nre in 5\nend\n"));

    // A finally that raises replaces the pending error: caught, and not.
    let src = "try {\n  try {\n    cough \"first\"\n  } finally {\n    cough \"second\"\n  }\n} ashtray e {\n  exhale e.message, e.line\n}\n";
    let mut a = Asm::default();
    a.try_enter(0).label("os").try_enter(1).label("is");
    a.loadk(0, Constant::Str("first".into()))
        .at(span_of(src, "cough \"first\"\n"))
        .op(Op::THROW, 0, 0, 0);
    a.try_leave().label("ie").jump(Op::JMP, 0, "iend");
    a.label("ifin").loadk(0, Constant::Str("second".into()));
    a.at(span_of(src, "cough \"second\"\n"))
        .op(Op::THROW, 0, 0, 0)
        .try_leave();
    a.label("iend")
        .try_leave()
        .label("oe")
        .jump(Op::JMP, 0, "end");
    a.label("ocatch")
        .getfield(0, 2, "message")
        .getfield(1, 2, "line");
    a.op(Op::EXHALE, 0, 2, 0).try_leave();
    a.label("end").op(Op::LOADNULL, 0, 0, 0).i(ret(0));
    a.handler("os", "oe", "ocatch", 2, None);
    a.handler("is", "ie", "ifin", r, Some("ifin"));
    out.push((src, module(a.finish("", 0, 3)), "second 5\n"));

    let src = "try {\n  cough \"first\"\n} finally {\n  exhale \"f\"\n  cough \"second\"\n}\n";
    let mut a = Asm::default();
    a.try_enter(0)
        .label("s")
        .loadk(0, Constant::Str("first".into()));
    a.at(span_of(src, "cough \"first\"\n"))
        .op(Op::THROW, 0, 0, 0);
    a.try_leave().label("e").jump(Op::JMP, 0, "end");
    a.label("fin")
        .exhale_str(0, "f")
        .loadk(0, Constant::Str("second".into()));
    a.at(span_of(src, "cough \"second\"\n"))
        .op(Op::THROW, 0, 0, 0)
        .try_leave();
    a.label("end").op(Op::LOADNULL, 0, 0, 0).i(ret(0));
    a.handler("s", "e", "fin", r, Some("fin"));
    out.push((src, module(a.finish("", 0, 1)), "f\n"));

    // An error raised in a callee, and in a builtin's callback, is caught
    // by the caller's try, with the position it was raised at.
    let bad_src = "pull bad(x) {\n  snuff 10 / x\n}\n";
    let bad = |src: &str| {
        let mut b = Asm::default();
        b.i(Instr::asbx(Op::LOADINT, 1, 10));
        b.at(span_of(src, "10 / x")).op(Op::DIV, 2, 1, 0).i(ret(2));
        b.finish("bad", 1, 3)
    };
    let src: &'static str = Box::leak(
        format!(
            "{bad_src}try {{\n  exhale bad(0)\n}} ashtray e {{\n  exhale e.message, e.line\n}}\n"
        )
        .into_boxed_str(),
    );
    let mut a = Asm::default();
    a.children.push(bad(src));
    a.i(Instr::abx(Op::CLOSURE, 0, 0)).try_enter(0).label("s");
    a.op(Op::MOV, 1, 0, 0).i(Instr::asbx(Op::LOADINT, 2, 0));
    a.at(span_of(src, "bad(0)")).op(Op::CALL, 1, 1, 0);
    a.op(Op::EXHALE, 1, 1, 0)
        .try_leave()
        .label("e")
        .jump(Op::JMP, 0, "end");
    a.label("catch")
        .getfield(1, 5, "message")
        .getfield(2, 5, "line");
    a.op(Op::EXHALE, 1, 2, 0).try_leave();
    a.label("end").op(Op::LOADNULL, 0, 0, 0).i(ret(0));
    a.handler("s", "e", "catch", 5, None);
    out.push((src, module(a.finish("", 0, 6)), "division by zero 2\n"));

    let src: &'static str =
        Box::leak(format!("{bad_src}try {{\n  exhale [1, 0].map(bad)\n}} ashtray e {{\n  exhale e.message, e.line\n}}\n").into_boxed_str());
    let mut a = Asm::default();
    a.children.push(bad(src));
    a.i(Instr::abx(Op::CLOSURE, 0, 0)).try_enter(0).label("s");
    a.op(Op::NEWLIST, 1, 2, 0).i(Instr::asbx(Op::LOADINT, 2, 1));
    a.op(Op::APPENDLIST, 1, 2, 0)
        .i(Instr::asbx(Op::LOADINT, 2, 0));
    a.op(Op::APPENDLIST, 1, 2, 0).op(Op::MOV, 2, 0, 0);
    let map = a.s("map") as u8;
    a.at(span_of(src, "[1, 0].map(bad)"))
        .op(Op::CALLM, 1, map, 1);
    a.op(Op::EXHALE, 1, 1, 0)
        .try_leave()
        .label("e")
        .jump(Op::JMP, 0, "end");
    a.label("catch")
        .getfield(1, 5, "message")
        .getfield(2, 5, "line");
    a.op(Op::EXHALE, 1, 2, 0).try_leave();
    a.label("end").op(Op::LOADNULL, 0, 0, 0).i(ret(0));
    a.handler("s", "e", "catch", 5, None);
    out.push((src, module(a.finish("", 0, 6)), "division by zero 2\n"));

    // A map's fields reach the catch, through a finally between them.
    let src = "try {\n  try {\n    cough {\"message\": \"m\", \"code\": 7}\n  } finally {\n    exhale \"f\"\n  }\n} ashtray e {\n  exhale e.code, e.message, e.kind\n}\n";
    let mut a = Asm::default();
    a.try_enter(0).label("os").try_enter(1).label("is");
    a.op(Op::NEWMAP, 0, 2, 0)
        .loadk(1, Constant::Str("message".into()));
    a.loadk(2, Constant::Str("m".into()))
        .op(Op::INSERTMAP, 0, 1, 2);
    a.loadk(1, Constant::Str("code".into()))
        .i(Instr::asbx(Op::LOADINT, 2, 7));
    a.op(Op::INSERTMAP, 0, 1, 2);
    a.at(span_of(src, "cough {\"message\": \"m\", \"code\": 7}\n"))
        .op(Op::THROW, 0, 0, 0);
    a.try_leave().label("ie").jump(Op::JMP, 0, "iend");
    a.label("ifin").exhale_str(0, "f").try_leave();
    a.label("iend")
        .try_leave()
        .label("oe")
        .jump(Op::JMP, 0, "end");
    a.label("ocatch")
        .getfield(0, 3, "code")
        .getfield(1, 3, "message");
    a.getfield(2, 3, "kind").op(Op::EXHALE, 0, 3, 0).try_leave();
    a.label("end").op(Op::LOADNULL, 0, 0, 0).i(ret(0));
    a.handler("os", "oe", "ocatch", 3, None);
    a.handler("is", "ie", "ifin", r, Some("ifin"));
    out.push((src, module(a.finish("", 0, 4)), "f\n7 m cough\n"));

    // exit() is not caught; the finally still runs.
    let src = "try {\n  exit(3)\n} ashtray {\n  exhale \"caught\"\n} finally {\n  exhale \"f\"\n}\nexhale \"after\"\n";
    let mut a = Asm::default();
    let exit = catalogue_index("exit") as u8;
    a.try_enter(0).label("s").i(Instr::asbx(Op::LOADINT, 1, 3));
    a.at(span_of(src, "exit(3)")).op(Op::CALLB, 0, exit, 1);
    a.try_leave().label("e").jump(Op::JMP, 0, "end");
    a.label("catch")
        .exhale_str(0, "caught")
        .try_leave()
        .jump(Op::JMP, 0, "end");
    a.label("fin").exhale_str(0, "f").try_leave();
    a.label("end")
        .exhale_str(0, "after")
        .op(Op::LOADNULL, 0, 0, 0)
        .i(ret(0));
    a.handler("s", "e", "catch", r, Some("fin"));
    out.push((src, module(a.finish("", 0, 2)), "f\n"));

    // A finally's own `break` drops the pending error.
    let src = "roll i = 0\nwhile i < 2 {\n  i = i + 1\n  try {\n    cough \"lost\"\n  } finally {\n    break\n  }\n}\nexhale \"end\", i\n";
    let mut a = Asm::default();
    a.i(Instr::asbx(Op::LOADINT, 0, 0)).i(steps(1, 0));
    a.label("top")
        .i(Instr::asbx(Op::LOADINT, 1, 2))
        .op(Op::LT, 2, 0, 1);
    a.jump(Op::TESTN, 2, "out").i(steps(1, 1)).addk(0, 0, 1);
    a.try_enter(0)
        .label("s")
        .loadk(1, Constant::Str("lost".into()));
    a.at(span_of(src, "cough \"lost\"\n"))
        .op(Op::THROW, 1, 0, 0);
    a.try_leave().label("e").jump(Op::JMP, 0, "cont");
    a.label("fin")
        .op(Op::TRY_LEAVE, 1, 0, 0)
        .jump(Op::JMP, 0, "out");
    a.label("cont").jump(Op::LOOP, 0, "top");
    a.label("out")
        .i(steps(0, 0))
        .loadk(1, Constant::Str("end".into()));
    a.op(Op::MOV, 2, 0, 0).op(Op::EXHALE, 1, 2, 0);
    a.op(Op::LOADNULL, 1, 0, 0).i(ret(1));
    a.handler("s", "e", "fin", r, Some("fin"));
    out.push((src, module(a.finish("", 0, 3)), "end 1\n"));

    out
}

#[test]
fn try_catch_finally_agree_with_the_interpreter() {
    let programs = try_programs();
    assert_eq!(programs.len(), 14);
    for (src, m, want) in &programs {
        assert_eq!(agree(src, m), *want, "{src}");
    }
}

#[test]
fn the_step_budget_can_be_caught_and_comes_back() {
    // E515 inside a loop inside a try: the catch takes it, its first
    // statement's step raises it again (now outside the loop: the other
    // wording), and the finally's once more, which is the run's error.
    let src = "roll n = 0\ntry {\n  while n < 2 {\n    n = n + 1\n  }\n} ashtray e {\n  n = n + 100\n} finally {\n  n = n + 10\n}\nexhale n\n";
    let ast = crate::syntax::parse(src).expect("parses");
    let roll = ast.body[0].span();
    let Stmt::Try {
        body,
        handler: Some(handler),
        finally: Some(finally),
        span: try_span,
        ..
    } = &ast.body[1]
    else {
        panic!("a try");
    };
    let Stmt::While {
        span: wh,
        body: wbody,
        ..
    } = &body.stmts[0]
    else {
        panic!("a while");
    };
    let (inc, caught, fin, ex) = (
        wbody.stmts[0].span(),
        handler.stmts[0].span(),
        finally.stmts[0].span(),
        ast.body[2].span(),
    );
    let mut a = Asm::default();
    a.at(roll).i(steps(0, 1)).i(Instr::asbx(Op::LOADINT, 0, 0));
    a.at(*try_span).i(steps(0, 1)).try_enter(0).label("s");
    a.at(*wh).i(steps(0, 1)).i(steps(1, 0));
    a.label("top")
        .i(Instr::asbx(Op::LOADINT, 1, 2))
        .op(Op::LT, 2, 0, 1);
    a.jump(Op::TESTN, 2, "wout");
    a.at(*wh)
        .i(steps(1, 1))
        .at(inc)
        .i(steps(1, 1))
        .addk(0, 0, 1);
    a.jump(Op::LOOP, 0, "top");
    a.label("wout").i(steps(0, 0)).try_leave().label("e");
    a.jump(Op::JMP, 0, "end");
    a.label("catch").at(caught).i(steps(0, 1)).addk(0, 0, 100);
    a.try_leave().jump(Op::JMP, 0, "end");
    a.label("fin")
        .at(fin)
        .i(steps(0, 1))
        .addk(0, 0, 10)
        .try_leave();
    a.label("end").at(ex).i(steps(0, 1)).op(Op::EXHALE, 0, 1, 0);
    a.op(Op::LOADNULL, 0, 0, 0).i(ret(0));
    a.handler("s", "e", "catch", 3, Some("fin"));
    let m = module(a.finish("", 0, 4));
    let total = same_stop(src, &m);
    assert_eq!(total, 9);

    // Budget 5 runs out on the loop's second turn: caught, raised again
    // by the catch's statement and again by the finally's, whose position
    // and wording (no loop running) are the run's.
    let (d, steps_taken) = vm_stop(&m, 5);
    let d = d.expect("stopped");
    assert_eq!(d.code, "E515");
    assert_eq!(d.span, Some(fin));
    assert_eq!(d.message, "the script needs more than 5 steps");
    assert_eq!(steps_taken, 8);
}

// ----- positions and backtraces ---------------------------------------------------------------

/// `pull <name>(x) { snuff 10 / x }` at the top of `src`, compiled.
fn divides_ten(src: &str, name: &str) -> BcFunction {
    let mut b = Asm::default();
    b.i(Instr::asbx(Op::LOADINT, 1, 10));
    b.at(span_of(src, "10 / x")).op(Op::DIV, 2, 1, 0).i(ret(2));
    b.finish(name, 1, 3)
}

#[test]
fn backtraces_match_the_interpreters() {
    // The tree-walker's error names one place, where it was raised, through
    // every call, closure and callback; the VM's must be the same error.
    let deep = std::thread::Builder::new()
        .stack_size(1 << 30)
        .spawn(|| {
            // Deep recursion, raised at the bottom.
            let src = "pull down(n) {\n  if n == 0 {\n    snuff 1 / n\n  }\n  snuff down(n - 1)\n}\nexhale down(1000)\n";
            let mut c = Asm::default();
            c.eqk(1, 0, 0).jump(Op::TESTN, 1, "rec");
            c.i(Instr::asbx(Op::LOADINT, 1, 1));
            c.at(span_of(src, "1 / n")).op(Op::DIV, 2, 1, 0).i(ret(2));
            c.label("rec").op(Op::CELLGET, 3, 0, 0).addk(4, 0, -1);
            c.at(span_of(src, "down(n - 1)")).op(Op::CALL, 3, 1, 0).i(ret(3));
            let mut down = c.finish("down", 1, 5);
            down.upvalues = vec![captures(UpvalKind::ParentLocal, 0)];
            let mut a = Asm::default();
            a.children.push(down);
            a.op(Op::CELLNEW, 0, 0, 0).i(Instr::abx(Op::CLOSURE, 0, 0));
            a.op(Op::MOV, 1, 0, 0).i(Instr::asbx(Op::LOADINT, 2, 1000));
            a.at(span_of(src, "down(1000)")).op(Op::CALL, 1, 1, 0);
            a.op(Op::EXHALE, 1, 1, 0).i(ret(1));
            agree(src, &module(a.finish("", 0, 3)));
        })
        .expect("thread")
        .join();
    assert!(deep.is_ok(), "deep recursion");

    // An error in a closure.
    let src = "roll k = 0\nroll f = pack(x) => x / k\nexhale f(1)\n";
    let mut c = Asm::default();
    c.op(Op::GETUP, 1, 0, 0);
    c.at(span_of(src, "x / k")).op(Op::DIV, 2, 0, 1).i(ret(2));
    let mut lambda = c.finish("lambda", 1, 3);
    lambda.name = String::new();
    lambda.kind = FuncKind::Lambda;
    lambda.upvalues = vec![captures(UpvalKind::ParentLocal, 0)];
    let mut a = Asm::default();
    a.children.push(lambda);
    a.i(Instr::asbx(Op::LOADINT, 0, 0))
        .i(Instr::abx(Op::CLOSURE, 1, 0));
    a.op(Op::MOV, 2, 1, 0).i(Instr::asbx(Op::LOADINT, 3, 1));
    a.at(span_of(src, "f(1)")).op(Op::CALL, 2, 1, 0);
    a.op(Op::EXHALE, 2, 1, 0).i(ret(2));
    agree(src, &module(a.finish("", 0, 4)));

    // An error in a builtin's callback.
    let src = "exhale [1, 2].map(pack(x) => x / 0)\n";
    let mut c = Asm::default();
    c.i(Instr::asbx(Op::LOADINT, 1, 0));
    c.at(span_of(src, "x / 0")).op(Op::DIV, 2, 0, 1).i(ret(2));
    let mut lambda = c.finish("lambda", 1, 3);
    lambda.name = String::new();
    lambda.kind = FuncKind::Lambda;
    let mut a = Asm::default();
    a.children.push(lambda);
    a.op(Op::NEWLIST, 0, 2, 0).i(Instr::asbx(Op::LOADINT, 1, 1));
    a.op(Op::APPENDLIST, 0, 1, 0)
        .i(Instr::asbx(Op::LOADINT, 1, 2));
    a.op(Op::APPENDLIST, 0, 1, 0)
        .i(Instr::abx(Op::CLOSURE, 1, 0));
    let map = a.s("map") as u8;
    a.at(span_of(src, "[1, 2].map(pack(x) => x / 0)"));
    a.op(Op::CALLM, 0, map, 1).op(Op::EXHALE, 0, 1, 0).i(ret(0));
    agree(src, &module(a.finish("", 0, 2)));

    // Compiled code calls an interpreted pull, which raises.
    let src = "pull g(x) {\n  snuff 10 / x\n}\nexhale g(0)\n";
    let (_, walked) = walker_run(src, &[]);
    let walked = walked.expect("E502");
    let defined = crate::syntax::parse("pull g(x) {\n  snuff 10 / x\n}\n").expect("parses");
    let mut i = interp();
    i.run_program(&defined).expect("runs");
    let g = i.globals.get("g").expect("g");
    let mut a = Asm::default();
    a.op(Op::MOV, 1, 0, 0).i(Instr::asbx(Op::LOADINT, 2, 0));
    a.at(span_of(src, "g(0)")).op(Op::CALL, 1, 1, 0);
    a.op(Op::EXHALE, 1, 1, 0).i(ret(1));
    let mut f = a.finish("", 0, 3);
    f.arity = 1;
    let (_, vm) = vm_run(&module(f), vec![g]);
    let vm = vm.err().expect("E502");
    assert_eq!(ending(Some(vm), None), ending(Some(walked.clone()), None));

    // The tree-walker calls a compiled pull, which raises.
    let mut a = Asm::default();
    a.children.push(divides_ten(src, "g"));
    a.i(Instr::abx(Op::CLOSURE, 0, 0)).i(ret(0));
    let compiled = exec(&module(a.finish("", 0, 1))).expect("a pull");
    let (_, e) = walker_run("exhale g(0)\n", &[("g", compiled)]);
    assert_eq!(ending(e, None), ending(Some(walked), None));
}

// ----- prelude values --------------------------------------------------------------------------

#[test]
fn a_prelude_value_loads_by_name() {
    // `roll f = len`, `stick p = path`, `args`: the tree-walker's own values.
    let src = "roll f = len\nstick p = path\nexhale f(\"abc\"), p.join(\"a\", \"b\"), args, repr(f), repr(p)\n";
    let walker = {
        let ast = crate::syntax::parse(src).expect("parses");
        let buf = Buf::default();
        let mut w = interp();
        w.set_args(&["x".to_string(), "y z".to_string()]);
        w.out = Box::new(buf.clone());
        w.run_program(&ast).expect("runs");
        buf.text()
    };
    let mut a = Asm::default();
    let (len, path, args) = (a.s("len"), a.s("path"), a.s("args"));
    let join = a.s("join") as u8;
    a.i(Instr::abx(Op::LOADG, 0, len))
        .i(Instr::abx(Op::LOADG, 1, path));
    a.op(Op::MOV, 2, 0, 0).loadk(3, Constant::Str("abc".into()));
    a.op(Op::CALL, 2, 1, 0);
    a.op(Op::MOV, 3, 1, 0).loadk(4, Constant::Str("a".into()));
    a.loadk(5, Constant::Str("b".into()))
        .op(Op::CALLM, 3, join, 2);
    a.i(Instr::abx(Op::LOADG, 4, args));
    let repr = catalogue_index("repr") as u8;
    a.op(Op::MOV, 6, 0, 0).op(Op::CALLB, 5, repr, 1);
    a.op(Op::MOV, 7, 1, 0).op(Op::CALLB, 6, repr, 1);
    a.op(Op::EXHALE, 2, 5, 0)
        .op(Op::LOADNULL, 0, 0, 0)
        .i(ret(0));
    let m = module(a.finish("", 0, 8));
    let buf = Buf::default();
    let mut v = interp();
    v.set_args(&["x".to_string(), "y z".to_string()]);
    v.out = Box::new(buf.clone());
    run(&mut v, &program(&m)).expect("runs");
    assert_eq!(buf.text(), walker);
    // `path.join` writes the system's own separator.
    let joined = std::path::Path::new("a").join("b");
    assert_eq!(
        walker,
        format!(
            "3 {} [\"x\", \"y z\"] <builtin len> <module path>\n",
            joined.display()
        )
    );

    // The very values the interpreter's prelude holds: the same builtin,
    // the same module, the same `args` list.
    let mut a = Asm::default();
    let (len, math, args) = (a.s("len"), a.s("math"), a.s("args"));
    a.i(Instr::abx(Op::LOADG, 0, len))
        .i(Instr::abx(Op::LOADG, 1, math));
    a.i(Instr::abx(Op::LOADG, 2, args)).op(Op::NEWLIST, 3, 3, 0);
    for r in 0..3 {
        a.op(Op::APPENDLIST, 3, r, 0);
    }
    a.i(ret(3));
    let m = module(a.finish("", 0, 4));
    let mut v = interp();
    v.set_args(&["q".to_string()]);
    let got = run(&mut v, &program(&m)).expect("runs");
    let Value::List(got) = got else {
        panic!("a list")
    };
    let got = got.borrow();
    let same = |name: &str, x: &Value| {
        let want = v.prelude_value(name, Span::default()).expect(name);
        match (x, &want) {
            (Value::Builtin(a), Value::Builtin(b)) => Rc::ptr_eq(a, b),
            (Value::Module(a), Value::Module(b)) => Rc::ptr_eq(a, b),
            (Value::List(a), Value::List(b)) => List::ptr_eq(a, b),
            _ => false,
        }
    };
    assert!(same("len", &got[0]), "len");
    assert!(same("math", &got[1]), "math");
    assert!(same("args", &got[2]), "args");

    // `args` before the script's arguments are set: the tree-walker's E501.
    let mut a = Asm::default();
    let args = a.s("args");
    a.at(span_of("exhale args\n", "args"));
    a.i(Instr::abx(Op::LOADG, 0, args))
        .op(Op::EXHALE, 0, 1, 0)
        .i(ret(0));
    let e = err(&module(a.finish("", 0, 1)));
    let (_, w) = walker_run("exhale args\n", &[]);
    let w = w.expect("E501");
    assert_eq!((e.code, e.line, e.col), ("E501", Some(1), Some(8)));
    assert_eq!((e.code, &e.message), (w.code, &w.message));
}

/// The loader takes a `loadg` name from the standard library's tables and
/// builds no value; the interpreter builds the values. The two hold the
/// same names in the same order, and every name loads the very value the
/// interpreter holds under it.
#[test]
fn every_prelude_name_loads_the_value_the_interpreter_holds_under_it() {
    let built = crate::stdlib::prelude();
    let names = prelude_names();
    let declared: Vec<&str> = built
        .iter()
        .map(|(name, _)| *name)
        .chain(["args"])
        .collect();
    assert_eq!(names, declared);
    let known = Known::new();
    for name in &names {
        assert!(known.prelude(name), "{name}");
    }
    for name in ["", "Len", "lenn", "fs.read_text", "pi", "argv"] {
        assert!(!known.prelude(name), "{name:?}");
    }

    // One program that loads every name, each into its own register.
    let n = names.len() as u8;
    let mut a = Asm::default();
    for (r, name) in names.iter().enumerate() {
        let k = a.s(name);
        a.i(Instr::abx(Op::LOADG, r as u8, k));
    }
    a.op(Op::NEWLIST, n, n, 0);
    for r in 0..n {
        a.op(Op::APPENDLIST, n, r, 0);
    }
    a.i(ret(n));
    let m = module(a.finish("", 0, u32::from(n) + 1));
    let mut v = interp();
    v.set_args(&["q".to_string()]);
    let got = run(&mut v, &program(&m)).expect("runs");
    let Value::List(got) = got else {
        panic!("a list")
    };
    let got = got.borrow();
    assert_eq!(got.len(), names.len());
    for (i, name) in names.iter().enumerate() {
        let held = v.prelude_value(name, Span::default()).expect(name);
        let same = match (&got[i], &held) {
            (Value::Builtin(x), Value::Builtin(y)) => Rc::ptr_eq(x, y),
            (Value::Module(x), Value::Module(y)) => Rc::ptr_eq(x, y),
            (Value::List(x), Value::List(y)) => List::ptr_eq(x, y),
            _ => false,
        };
        assert!(same, "{name}");
        // And of the kind the prelude builds it as, under its own name.
        match (built.get(i).map(|(_, value)| value), &held) {
            (Some(Value::Builtin(x)), Value::Builtin(y)) => {
                assert_eq!((x.name, y.name), (*name, *name));
            }
            (Some(Value::Module(x)), Value::Module(y)) => {
                assert_eq!((x.name, y.name), (*name, *name));
                let items = |m: &crate::value::Module| -> Vec<String> {
                    m.items
                        .iter()
                        .map(|(key, item)| format!("{key}={}", item.repr()))
                        .collect()
                };
                assert_eq!(items(x), items(y), "{name}");
            }
            (None, Value::List(_)) => assert_eq!(*name, "args"),
            _ => panic!("{name} is a {}", held.type_name()),
        }
    }
}

/// The catalogue under its names is made when a `burn.op` first asks, and
/// answers the first builtin of a name, as a search from the start does.
#[test]
fn a_builtin_is_found_by_its_name_as_a_search_of_the_catalogue_finds_it() {
    let known = Known::new();
    assert!(
        known.by_name.get().is_none(),
        "nothing is built for a start"
    );
    let catalogue = crate::stdlib::builtin_catalogue();
    assert_eq!(known.builtins, catalogue.len());
    let pow = known.pow().expect("math.pow");
    assert!(std::ptr::eq(pow, catalogue[catalogue_index("math.pow")]));
    assert!(known.by_name.get().is_none(), "`pow` is a search");
    for b in catalogue {
        let found = known.builtin(b.name).expect(b.name);
        assert!(
            std::ptr::eq(found, catalogue[catalogue_index(b.name)]),
            "{}",
            b.name
        );
    }
    assert!(known.builtin("math.nope").is_none());
    assert!(known.builtin("").is_none());
}

#[test]
fn an_unknown_prelude_name_is_refused_at_load() {
    for (name, ok) in [
        ("len", true),
        ("fs", true),
        ("args", true),
        ("lenn", false),
        ("fs.read", false),
        ("", false),
    ] {
        let mut f = main_fn(2, vec![]);
        f.constants = vec![Constant::Int(1), Constant::Str(name.into())];
        f.instrs = vec![abc(Op::NOP, 0, 0, 0), Instr::abx(Op::LOADG, 1, 1), ret(0)];
        let m = module(f);
        let v = verify_module(&m).expect("verifies");
        match load(v) {
            Ok(_) => assert!(ok, "{name:?} loaded"),
            Err(e) => {
                assert!(!ok, "{name:?}: {}", e.message);
                assert_eq!(e.code, "E1050");
                assert_eq!(
                    e.message,
                    "the program's bytecode does not verify: unknown-prelude-name at fn0+1"
                );
            }
        }
    }
    // In a child function too, named by its own index.
    let mut child = child_fn("c", 0, 1, vec![Instr::abx(Op::LOADG, 0, 0), ret(0)]);
    child.constants = vec![Constant::Str("nope".into())];
    let mut f = main_fn(1, vec![abc(Op::LOADNULL, 0, 0, 0), ret(0)]);
    f.children = vec![child];
    let e = load(verify_module(&module(f)).expect("verifies"))
        .err()
        .expect("refused");
    assert!(
        e.message.ends_with("unknown-prelude-name at fn1+0"),
        "{}",
        e.message
    );
}

// ----- the Rust stack a level of re-entry costs -------------------------------------------------

thread_local! {
    /// Where on the Rust stack each `mark()` ran.
    static MARKS: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn mark(_: &mut Interp, _: &[Value], _: Span) -> Result<Value, Diagnostic> {
    let here = 0u8;
    let at = std::hint::black_box(std::ptr::addr_of!(here)) as usize;
    MARKS.with(|m| m.borrow_mut().push(at));
    Ok(Value::Null)
}

fn mark_value() -> Value {
    Value::Builtin(Rc::new(crate::value::Builtin {
        name: "mark",
        effect: crate::value::Effect::Pure,
        min_args: 0,
        max_args: Some(0),
        func: crate::value::BuiltinFn::With(mark),
        calls_back: false,
        repeats: true,
        changes: false,
    }))
}

/// The Rust stack, in bytes, between one `mark()` and the next, averaged
/// over the levels of a recursion that marks once per level.
fn stack_per_level(run: impl FnOnce()) -> usize {
    MARKS.with(|m| m.borrow_mut().clear());
    run();
    let marks = MARKS.with(|m| m.borrow().clone());
    assert!(marks.len() > 2, "{} marks", marks.len());
    let (first, last) = (marks[1], marks[marks.len() - 1]);
    first.abs_diff(last) / (marks.len() - 2)
}

/// `pull f(n) { mark(); if n == 0 { snuff 0 }; snuff [n - 1].map(f) }`,
/// called with `levels`: each level is a builtin calling back into a
/// compiled function.
fn vm_reentry(levels: i16) -> usize {
    stack_per_level(|| {
        let mut c = Asm::default();
        let map = c.s("map") as u8;
        c.op(Op::GETUP, 1, 1, 0).op(Op::CALL, 1, 0, 0);
        c.eqk(1, 0, 0).jump(Op::TESTN, 1, "rec");
        c.i(Instr::asbx(Op::LOADINT, 1, 0)).i(ret(1));
        c.label("rec").op(Op::NEWLIST, 1, 1, 0).addk(2, 0, -1);
        c.op(Op::APPENDLIST, 1, 2, 0).op(Op::CELLGET, 2, 0, 0);
        c.op(Op::CALLM, 1, map, 1).i(ret(1));
        let mut f = c.finish("f", 1, 3);
        f.upvalues = vec![
            captures(UpvalKind::ParentLocal, 1),
            captures(UpvalKind::ParentLocal, 0),
        ];
        let mut a = Asm::default();
        a.children.push(f);
        a.op(Op::CELLNEW, 1, 0, 0).i(Instr::abx(Op::CLOSURE, 1, 0));
        a.op(Op::MOV, 2, 1, 0)
            .i(Instr::asbx(Op::LOADINT, 3, levels));
        a.op(Op::CALL, 2, 1, 0).i(ret(2));
        let mut main = a.finish("", 0, 4);
        main.arity = 1;
        exec_with(&module(main), vec![mark_value()]).expect("runs");
    })
}

/// The same recursion on the tree-walker.
fn walker_reentry(levels: i16) -> usize {
    stack_per_level(|| {
        let src = format!(
            "pull f(n) {{\n  mark()\n  if n == 0 {{\n    snuff 0\n  }}\n  snuff [n - 1].map(f)\n}}\nf({levels})\n"
        );
        let (_, e) = walker_run(&src, &[("mark", mark_value())]);
        assert!(e.is_none(), "{:?}", e.map(|e| e.message));
    })
}

#[test]
fn a_reentered_call_costs_no_more_stack_than_the_interpreters() {
    let (vm, walker) = std::thread::Builder::new()
        .stack_size(1 << 30)
        .spawn(|| (vm_reentry(200), walker_reentry(200)))
        .expect("thread")
        .join()
        .expect("joined");
    eprintln!(
        "a level of builtin re-entry: VM {vm} bytes, tree-walker {walker} bytes; \
         4000 levels: VM {} MiB, tree-walker {} MiB",
        (vm * 4000) >> 20,
        (walker * 4000) >> 20
    );
    assert!(vm <= walker, "VM {vm} bytes a level, tree-walker {walker}");
}

// ----- burns, compensations, pack and chains -----------------------------------------------
//
// Every program here burns only through the kernel's file ops (`fs.*`), in a
// fresh temporary directory: no process, no box. None of them hops.

impl Asm {
    fn burn_enter(&mut self, class: u8, region: u16) -> &mut Self {
        self.i(Instr::abx(Op::BURN_ENTER, class, region))
    }
    fn burn_leave(&mut self) -> &mut Self {
        self.op(Op::BURN_LEAVE, 0, 0, 0)
    }
    /// `R(a) = callee(R(a+1..a+1+n))` as a `burn.op` of the callee's kind.
    fn burn_op(&mut self, a: u8, callee: &str, n: u8) -> &mut Self {
        let k = self.s(callee) as u8;
        let kind = burn_op_kind(callee).unwrap_or_else(|| panic!("{callee} is no burn op")) as u8;
        self.op(Op::BURN_OP, a, k, n << 4 | kind)
    }
    fn comp_enter(&mut self, state: u8, source: &str, name: &str) -> &mut Self {
        let b = self.s(source) as u8;
        let c = self.s(name) as u8;
        self.op(Op::COMP_ENTER, state, b, c)
    }
    fn comp_leave(&mut self) -> &mut Self {
        self.op(Op::COMP_LEAVE, 0, 0, 0)
    }
    /// `R(a) = path(R(b))`-free write: `fs.write_text(R(p), text)` into
    /// `R(a)`, its arguments in `R(a+1)`, `R(a+2)`.
    fn write(&mut self, a: u8, p: u8, callee: &str, text: &str) -> &mut Self {
        self.op(Op::MOV, a + 1, p, 0)
            .loadk(a + 2, Constant::Str(text.to_string()))
            .burn_op(a, callee, 2)
    }
}

/// Finish `a` as the top level taking the `paths` as `R(0..)`, with
/// `regions` (class, label).
fn burn_main(a: &mut Asm, paths: u16, regs: u32, regions: &[(u8, Option<&str>)]) -> Module {
    let labels: Vec<RegionLabel> = regions
        .iter()
        .map(|(_, l)| l.map_or(RegionLabel::None, |l| RegionLabel::Const(u32::from(a.s(l)))))
        .collect();
    let mut f = a.finish("", 0, regs);
    f.arity = paths;
    f.regions = regions
        .iter()
        .zip(labels)
        .map(|((class, _), label)| BurnRegion {
            class: *class,
            label,
        })
        .collect();
    module(f)
}

/// Every burn statement of `stmts`, in source order: its span, and its
/// `unburn` block's line and source when it has one.
fn burns_in(stmts: &[Stmt], out: &mut Vec<(Span, Option<(u32, String)>)>) {
    for s in stmts {
        match s {
            Stmt::Burn {
                body,
                unburn,
                unburn_src,
                span,
                ..
            } => {
                let comp = unburn
                    .as_ref()
                    .map(|b| (b.span.line, unburn_src.clone().unwrap_or_default()));
                out.push((*span, comp));
                burns_in(&body.stmts, out);
            }
            Stmt::While { body, .. } | Stmt::For { body, .. } => burns_in(&body.stmts, out),
            Stmt::Pull(f) => burns_in(&f.body.stmts, out),
            Stmt::If {
                branches,
                otherwise,
                ..
            } => {
                for (_, b) in branches {
                    burns_in(&b.stmts, out);
                }
                if let Some(b) = otherwise {
                    burns_in(&b.stmts, out);
                }
            }
            Stmt::Try {
                body,
                handler,
                finally,
                ..
            } => {
                burns_in(&body.stmts, out);
                for b in handler.iter().chain(finally.iter()) {
                    burns_in(&b.stmts, out);
                }
            }
            _ => {}
        }
    }
}

/// The burns of `src`: (statement span, `unburn` line, `unburn` source).
fn burns_of(src: &str) -> Vec<(Span, u32, String)> {
    let ast = crate::syntax::parse(src).expect("parses");
    let mut out = Vec::new();
    burns_in(&ast.body, &mut out);
    out.into_iter()
        .map(|(s, c)| {
            let (line, text) = c.unwrap_or((s.line, String::new()));
            (s, line, text)
        })
        .collect()
}

/// A position on `line` alone: `comp.enter`'s row, whose line the journal
/// records for the compensation.
fn on_line(line: u32) -> Span {
    Span::new(0, 0, line, 1)
}

/// What a run left, as the two engines are compared on it.
#[derive(Debug, PartialEq)]
struct Left {
    out: String,
    err: String,
    ending: String,
    files: Vec<Option<String>>,
    /// The journal's entries, each without its time.
    journal: Vec<serde_json::Value>,
    plan: Vec<String>,
    /// The run's rollback, as the run does it on a failure: what it did,
    /// and the files after it.
    rollback: Vec<(String, String)>,
    rolled_back: Vec<Option<String>>,
    still_burning: bool,
}

fn files_now(paths: &[String]) -> Vec<Option<String>> {
    paths
        .iter()
        .map(|p| {
            let p = std::path::Path::new(p);
            if p.is_dir() {
                Some("<dir>".to_string())
            } else {
                std::fs::read_to_string(p).ok()
            }
        })
        .collect()
}

fn burn_run(
    paths: &[String],
    mode: Mode,
    go: impl FnOnce(&mut Interp) -> Option<Diagnostic>,
) -> Left {
    for p in paths {
        let p = std::path::Path::new(p);
        let _ = std::fs::remove_dir_all(p);
        let _ = std::fs::remove_file(p);
    }
    let (out, err) = (Buf::default(), Buf::default());
    let mut i = interp_in(mode);
    i.out = Box::new(out.clone());
    i.err = Box::new(err.clone());
    let r = go(&mut i);
    let ending = ending(r, i.exit_requested);
    let journal = i
        .kernel
        .journal()
        .entries()
        .iter()
        .map(|e| {
            let mut v = serde_json::to_value(e).expect("an entry is json");
            if let Some(o) = v.as_object_mut() {
                o.remove("at");
            }
            v
        })
        .collect();
    let plan = i
        .kernel
        .planned
        .iter()
        .map(|p| serde_json::to_string(p).expect("a planned op is json"))
        .collect();
    let files = files_now(paths);
    let report = i.kernel.rollback();
    Left {
        out: out.text(),
        err: untimed(&err.text()),
        ending,
        files,
        journal,
        plan,
        rollback: report.actions,
        rolled_back: files_now(paths),
        still_burning: i.in_burn() || i.in_unlit(),
    }
}

/// Run `src` on the tree-walker and `m` on the VM, each with the files
/// `names` in a fresh directory as `p0, p1, ..` (globals for the source,
/// `R(0..)` for the module), once for real and once as a dry run; both
/// must leave the same: output, ending, files, journal, plan, rollback.
/// Returns the real run's.
fn burn_agree(src: &str, m: &Module, names: &[&str]) -> Left {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let paths: Vec<String> = names
        .iter()
        .map(|n| dir.path().join(n).to_string_lossy().into_owned())
        .collect();
    let globals: Vec<String> = (0..paths.len()).map(|i| format!("p{i}")).collect();
    let ast = crate::syntax::parse(src).expect("parses");
    let report = crate::check::check(&ast, &globals);
    assert!(report.ok(), "{src}: {:?}", report.errors);
    let p = program(m);
    let mut real = None;
    for mode in [Mode::Run, Mode::DryRun] {
        let w = burn_run(&paths, mode, |i| {
            for (g, p) in globals.iter().zip(&paths) {
                i.globals.declare(g, Value::str(p), true);
            }
            i.run_program(&ast).err()
        });
        let v = burn_run(&paths, mode, |i| {
            let args = paths.iter().map(Value::str).collect();
            let r = run_function(i, &p, 0, args).err();
            assert_eq!(i.loop_depth, 0, "{src}: the loop depth is given back");
            assert_eq!(
                i.call_depth_for_tests(),
                0,
                "{src}: the depth is given back"
            );
            r
        });
        assert_eq!(v, w, "{src}: {mode:?}");
        assert!(!w.still_burning, "{src}: the tree-walker left a burn open");
        if mode == Mode::Run {
            real = Some(w);
        }
    }
    real.expect("a real run")
}

/// The burn programs: CigScript, the same by hand in bytecode, the files
/// they name, and what the real run prints.
/// The span of the `n` in `.., n }`: the last root or step of `src`.
fn last_n(src: &str) -> Span {
    let s = span_of(src, ", n }");
    Span::new(s.start + 2, s.start + 3, s.line, s.col + 2)
}

/// `text` without the times the chain runner prints, `(14 ms)`.
fn untimed(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(" (") {
        let (head, tail) = rest.split_at(at);
        out.push_str(head);
        let inner = &tail[2..];
        match inner.find(" ms)") {
            Some(end) if inner[..end].chars().all(|c| c.is_ascii_digit()) => {
                rest = &inner[end + 4..];
            }
            _ => {
                out.push_str(" (");
                rest = inner;
            }
        }
    }
    out.push_str(rest);
    out
}

fn burn_programs() -> Vec<(&'static str, Module, Vec<&'static str>, &'static str)> {
    let mut out = Vec::new();
    let r = RESERVED_U32;

    // A plain burn.
    let src = "burn {\n  fs.write_text(p0, \"a\")\n}\nexhale \"done\"\n";
    let b = burns_of(src);
    let mut a = Asm::default();
    a.at(b[0].0)
        .burn_enter(0, 0)
        .write(1, 0, "fs.write_text", "a");
    a.burn_leave().exhale_str(1, "done");
    a.op(Op::LOADNULL, 1, 0, 0).i(ret(1));
    out.push((
        src,
        burn_main(&mut a, 1, 4, &[(0, None)]),
        vec!["a.txt"],
        "done\n",
    ));

    // Nested burns, each class: an unlit burn inside a burn.
    let src = "burn {\n  fs.write_text(p0, \"a\")\n  burn unlit {\n    fs.write_text(p1, \"b\")\n  }\n  fs.append_text(p0, \"c\")\n}\n";
    let b = burns_of(src);
    let mut a = Asm::default();
    a.at(b[0].0)
        .burn_enter(0, 0)
        .write(2, 0, "fs.write_text", "a");
    a.at(b[1].0)
        .burn_enter(1, 1)
        .write(2, 1, "fs.write_text", "b");
    a.burn_leave()
        .write(2, 0, "fs.append_text", "c")
        .burn_leave();
    a.op(Op::LOADNULL, 2, 0, 0).i(ret(2));
    out.push((
        src,
        burn_main(&mut a, 2, 5, &[(0, None), (1, None)]),
        vec!["a.txt", "b.txt"],
        "",
    ));

    // A compensation that is recorded: the block completes.
    let src = "burn (s, \"deploy\") {\n  s.path = p0\n  fs.write_text(p0, \"a\")\n} unburn {\n  fs.rm(s.path)\n}\nexhale \"done\"\n";
    let b = burns_of(src);
    let mut a = Asm::default();
    a.op(Op::NEWMAP, 1, 0, 0).at(b[0].0).burn_enter(0, 0);
    a.at(on_line(b[0].1)).comp_enter(1, &b[0].2, "s");
    let k = a.s("path") as u8;
    a.op(Op::SETFIELD, 1, k, 0)
        .write(2, 0, "fs.write_text", "a");
    a.comp_leave().burn_leave().exhale_str(2, "done");
    a.op(Op::LOADNULL, 2, 0, 0).i(ret(2));
    out.push((
        src,
        burn_main(&mut a, 1, 5, &[(0, Some("deploy"))]),
        vec!["a.txt"],
        "done\n",
    ));

    // A compensation that is not: an error leaves the block, and the run.
    let src = "burn (s) {\n  s.path = p0\n  fs.write_text(p0, \"a\")\n  cough \"boom\"\n} unburn {\n  fs.rm(s.path)\n}\nexhale \"no\"\n";
    let b = burns_of(src);
    let mut a = Asm::default();
    a.op(Op::NEWMAP, 1, 0, 0).at(b[0].0).burn_enter(0, 0);
    a.at(on_line(b[0].1)).comp_enter(1, &b[0].2, "s");
    let k = a.s("path") as u8;
    a.op(Op::SETFIELD, 1, k, 0)
        .write(2, 0, "fs.write_text", "a");
    a.loadk(2, Constant::Str("boom".into()))
        .at(span_of(src, "cough \"boom\"\n"))
        .op(Op::THROW, 2, 0, 0);
    a.comp_leave().burn_leave().exhale_str(2, "no");
    a.op(Op::LOADNULL, 2, 0, 0).i(ret(2));
    out.push((
        src,
        burn_main(&mut a, 1, 5, &[(0, None)]),
        vec!["a.txt"],
        "",
    ));

    // An error in a burn inside a try: the burn is closed (nothing
    // recorded), then the catch runs, then a burn after it.
    let src = "try {\n  burn (s) {\n    s.path = p0\n    fs.write_text(p0, \"a\")\n    cough \"boom\"\n  } unburn {\n    fs.rm(s.path)\n  }\n} ashtray e {\n  exhale e.message\n}\nburn {\n  fs.write_text(p1, \"b\")\n}\n";
    let b = burns_of(src);
    let mut a = Asm::default();
    a.try_enter(0).label("s").op(Op::NEWMAP, 2, 0, 0);
    a.at(b[0].0).burn_enter(0, 0);
    a.at(on_line(b[0].1)).comp_enter(2, &b[0].2, "s");
    let k = a.s("path") as u8;
    a.op(Op::SETFIELD, 2, k, 0)
        .write(3, 0, "fs.write_text", "a");
    a.loadk(3, Constant::Str("boom".into()))
        .at(span_of(src, "cough \"boom\"\n"))
        .op(Op::THROW, 3, 0, 0);
    a.comp_leave().burn_leave().try_leave().label("e");
    a.jump(Op::JMP, 0, "end");
    a.label("catch")
        .getfield(3, 6, "message")
        .op(Op::EXHALE, 3, 1, 0);
    a.try_leave().jump(Op::JMP, 0, "end");
    a.label("end").at(b[1].0).burn_enter(0, 1);
    a.write(3, 1, "fs.write_text", "b").burn_leave();
    a.op(Op::LOADNULL, 3, 0, 0).i(ret(3));
    a.handler("s", "e", "catch", 6, None);
    out.push((
        src,
        burn_main(&mut a, 2, 7, &[(0, None), (0, None)]),
        vec!["a.txt", "b.txt"],
        "boom\n",
    ));

    // `snuff` out of a burn in a loop, in a pull: `ret` leaves the burn as
    // completed, so its compensation is recorded.
    let src = "pull f(p) {\n  roll i = 0\n  while true {\n    i = i + 1\n    burn (s) {\n      s.path = p\n      fs.append_text(p, \"x\")\n      if i == 2 {\n        snuff i\n      }\n    } unburn {\n      fs.rm(s.path)\n    }\n  }\n}\nexhale f(p0)\n";
    let b = burns_of(src);
    let mut c = Asm::default();
    c.i(Instr::asbx(Op::LOADINT, 1, 0));
    c.label("top")
        .i(steps(1, 1))
        .addk(1, 1, 1)
        .op(Op::NEWMAP, 2, 0, 0);
    c.at(b[0].0).burn_enter(0, 0);
    c.at(on_line(b[0].1)).comp_enter(2, &b[0].2, "s");
    let k = c.s("path") as u8;
    c.op(Op::SETFIELD, 2, k, 0)
        .write(3, 0, "fs.append_text", "x");
    c.eqk(3, 1, 2).jump(Op::TESTN, 3, "skip").i(ret(1));
    c.label("skip")
        .comp_leave()
        .burn_leave()
        .jump(Op::LOOP, 0, "top");
    c.op(Op::LOADNULL, 1, 0, 0).i(ret(1));
    let mut child = c.finish("f", 1, 6);
    child.regions = vec![BurnRegion {
        class: 0,
        label: RegionLabel::None,
    }];
    let mut a = Asm::default();
    a.children.push(child);
    a.i(Instr::abx(Op::CLOSURE, 1, 0)).op(Op::MOV, 2, 0, 0);
    a.op(Op::CALL, 1, 1, 0).op(Op::EXHALE, 1, 1, 0);
    a.op(Op::LOADNULL, 1, 0, 0).i(ret(1));
    out.push((src, burn_main(&mut a, 1, 3, &[]), vec!["a.txt"], "2\n"));

    // `exit()` in a burn: the block is left as completed, its compensation
    // recorded, and the run ends with the code.
    let src = "burn (s) {\n  s.path = p0\n  fs.write_text(p0, \"a\")\n  exit(3)\n  exhale \"no\"\n} unburn {\n  fs.rm(s.path)\n}\n";
    let b = burns_of(src);
    let exit = catalogue_index("exit") as u8;
    let mut a = Asm::default();
    a.op(Op::NEWMAP, 1, 0, 0).at(b[0].0).burn_enter(0, 0);
    a.at(on_line(b[0].1)).comp_enter(1, &b[0].2, "s");
    let k = a.s("path") as u8;
    a.op(Op::SETFIELD, 1, k, 0)
        .write(2, 0, "fs.write_text", "a");
    a.i(Instr::asbx(Op::LOADINT, 3, 3))
        .at(span_of(src, "exit(3)"))
        .op(Op::CALLB, 2, exit, 1);
    a.exhale_str(2, "no").comp_leave().burn_leave();
    a.op(Op::LOADNULL, 2, 0, 0).i(ret(2));
    out.push((
        src,
        burn_main(&mut a, 1, 5, &[(0, None)]),
        vec!["a.txt"],
        "",
    ));

    // `break` out of a burn inside a try with a finally, in a loop: the
    // `try.leave` crosses the burn and closes it as completed first.
    let src = "roll i = 0\nwhile i < 3 {\n  i = i + 1\n  try {\n    burn (s) {\n      s.path = p0\n      fs.append_text(p0, \"x\")\n      if i == 2 {\n        break\n      }\n    } unburn {\n      fs.rm(s.path)\n    }\n  } finally {\n    exhale \"f\"\n  }\n}\nexhale \"end\"\n";
    let b = burns_of(src);
    let mut a = Asm::default();
    a.i(Instr::asbx(Op::LOADINT, 1, 0)).i(steps(1, 0));
    a.label("top")
        .i(Instr::asbx(Op::LOADINT, 2, 3))
        .op(Op::LT, 3, 1, 2);
    a.jump(Op::TESTN, 3, "out").i(steps(1, 1)).addk(1, 1, 1);
    a.try_enter(0).label("s").op(Op::NEWMAP, 2, 0, 0);
    a.at(b[0].0).burn_enter(0, 0);
    a.at(on_line(b[0].1)).comp_enter(2, &b[0].2, "s");
    let k = a.s("path") as u8;
    a.op(Op::SETFIELD, 2, k, 0)
        .write(3, 0, "fs.append_text", "x");
    a.eqk(3, 1, 2).jump(Op::TESTN, 3, "skip");
    a.try_leave().jump(Op::JMP, 0, "out");
    a.label("skip").comp_leave().burn_leave().try_leave();
    a.label("e").jump(Op::JMP, 0, "cont");
    a.label("fin").exhale_str(3, "f").try_leave();
    a.label("cont").jump(Op::LOOP, 0, "top");
    a.label("out").i(steps(0, 0)).exhale_str(3, "end");
    a.op(Op::LOADNULL, 3, 0, 0).i(ret(3));
    a.handler("s", "e", "fin", r, Some("fin"));
    out.push((
        src,
        burn_main(&mut a, 1, 6, &[(0, None)]),
        vec!["a.txt"],
        "f\nf\nend\n",
    ));
    out
}

#[test]
fn burns_agree_with_the_interpreter() {
    for (src, m, names, want) in burn_programs() {
        let left = burn_agree(src, &m, &names);
        assert_eq!(left.out, want, "{src}");
    }
}

#[test]
fn a_compensation_is_journaled_as_the_interpreter_journals_it() {
    let programs = burn_programs();
    let (src, m, names, _) = &programs[2];
    let left = burn_agree(src, m, names);
    let comp = left
        .journal
        .iter()
        .find_map(|e| e.get("compensation"))
        .expect("a compensation was journaled");
    assert_eq!(comp["label"], "deploy");
    assert_eq!(comp["state_name"], "s");
    assert_eq!(comp["line"], 4);
    // The one that failed recorded none.
    let (src, m, names, _) = &programs[3];
    let left = burn_agree(src, m, names);
    assert!(left.journal.iter().all(|e| e.get("compensation").is_none()));
    assert!(left.ending.starts_with("E"), "{}", left.ending);
}

#[test]
fn burns_go_through_one_kernel_entry() {
    let vm = include_str!("mod.rs");
    let interp_mod = include_str!("../interp/mod.rs");
    let eval = include_str!("../interp/eval.rs");
    // Whitespace aside: a call may break across lines.
    let squash = |s: &str| s.split_whitespace().collect::<String>();
    let (vm, eval) = (squash(vm), squash(eval));
    let interp = format!("{}{eval}", squash(interp_mod));
    // The kernel's entry points for a burn, pack and an op: each is called
    // once, in the interpreter's one entry, and never by the VM.
    for entry in [
        "kernel.enter_compensating(",
        "kernel.leave_compensating(",
        "kernel.record_compensation(",
        "kernel.set_pack(",
        "kernel.decide(",
        "burn_depth+=1",
        "unlit_depth+=1",
    ] {
        assert_eq!(
            interp.matches(entry).count(),
            1,
            "{entry} in the interpreter"
        );
        assert_eq!(vm.matches(entry).count(), 0, "{entry} in the VM");
    }
    // Both engines open and close a burn through that entry.
    for (caller, text) in [("the tree-walker", &eval), ("the VM", &vm)] {
        for entry in [
            ".burn_open(",
            ".burn_close(",
            ".compensate_open(",
            ".compensate_close(",
            ".record_compensation(",
            ".declare_pack(",
            "pack_root(",
            "chain_step(",
            "make_chain(",
        ] {
            assert!(text.contains(entry), "{caller} does not call {entry}");
        }
    }
    // A `burn.op` is its builtin, called as any builtin call is.
    assert!(vm.contains("self.interp.call_builtin(b,&args,span)"));
}

#[test]
fn every_effect_in_the_stdlib_has_a_burn_op_kind() {
    let mut missing = Vec::new();
    for b in crate::stdlib::builtin_catalogue() {
        let kind = burn_op_kind(b.name);
        if b.effect.needs_burn() != kind.is_some() {
            missing.push(b.name);
        }
    }
    assert!(
        missing.is_empty(),
        "effects without a kind, or kinds without an effect: {missing:?}"
    );
    for (i, k) in BURN_OP_KINDS.iter().enumerate() {
        let used = crate::stdlib::builtin_catalogue()
            .iter()
            .any(|b| burn_op_kind(b.name) == Some(i));
        assert!(used, "no builtin is a {k}");
    }
}

#[test]
fn a_burn_op_outside_a_burn_is_the_interpreters_error() {
    let src = "fs.write_text(p0, \"a\")\n";
    let dir = tempfile::tempdir().expect("a temporary directory");
    let p0 = dir.path().join("a.txt").to_string_lossy().into_owned();
    let (_, w) = walker_run(src, &[("p0", Value::str(&p0))]);
    let w = w.expect("the tree-walker refuses it");
    // A jump around the `burn.enter` into its burn: the verifier refuses it.
    let mut a = Asm::default();
    a.jump(Op::JMP, 0, "op").burn_enter(0, 0);
    a.label("op").write(1, 0, "fs.write_text", "a").burn_leave();
    a.op(Op::LOADNULL, 1, 0, 0).i(ret(1));
    let m = burn_main(&mut a, 1, 4, &[(0, None)]);
    let e = verify_module(&m).expect_err("refused");
    assert_eq!(e.to_string(), "burn-unbalanced at fn0+0");
    // Inside the burn's row, after its `burn.leave`: the rows allow it, the
    // VM refuses the op at run time with the tree-walker's error.
    let mut a = Asm::default();
    a.burn_enter(0, 0).burn_leave();
    a.write(1, 0, "fs.write_text", "a").i(ret(1));
    let mut m = burn_main(&mut a, 1, 4, &[(0, None)]);
    m.main.region_rows = vec![RegionRow {
        pc_start: 0,
        pc_end: m.main.instrs.len() as u32,
        region: 0,
    }];
    let (_, v) = vm_run(&m, vec![Value::str(&p0)]);
    let v = v.err().expect("refused");
    assert_eq!(said(&v), said(&w));
    assert_eq!(v.code, "E701");
    assert!(!std::path::Path::new(&p0).exists());

    // `burn.leave` with no burn open, and `comp.leave` with no
    // compensation: a module the lowering wrote wrong.
    let mut a = Asm::default();
    a.burn_enter(0, 0).burn_leave().op(Op::LOADNULL, 0, 0, 0);
    a.burn_leave().i(ret(0));
    let mut m = burn_main(&mut a, 0, 1, &[(0, None)]);
    m.main.region_rows = vec![RegionRow {
        pc_start: 0,
        pc_end: 5,
        region: 0,
    }];
    let (_, v) = vm_run(&m, vec![]);
    let v = v.err().expect("refused");
    assert_eq!(v.kind, Kind::Internal);
    assert_eq!(v.message, "`burn.leave` found no open burn in its frame");
    let mut a = Asm::default();
    a.burn_enter(0, 0).comp_leave().burn_leave();
    a.op(Op::LOADNULL, 0, 0, 0).i(ret(0));
    let (_, v) = vm_run(&burn_main(&mut a, 0, 1, &[(0, None)]), vec![]);
    assert_eq!(
        v.err().expect("refused").message,
        "`comp.leave` found no compensation entered in its burn"
    );
}

/// `pull w(p, go) { exhale "in"; if go { fs.write_text(p, "a") }; snuff 1 }`
/// marked `requires_burn`, as the lowering marks a pull with an effect.
fn requires_burn_pull(src: &str) -> BcFunction {
    let mut c = Asm::default();
    c.exhale_str(2, "in").jump(Op::TESTN, 1, "skip");
    c.at(span_of(src, "fs.write_text(p, \"a\")"))
        .write(2, 0, "fs.write_text", "a");
    c.label("skip").i(Instr::asbx(Op::LOADINT, 2, 1)).i(ret(2));
    let mut f = c.finish("w", 2, 5);
    f.requires_burn = true;
    f
}

#[test]
fn a_requires_burn_function_called_outside_a_burn_is_refused() {
    // Refused as the tree-walker refuses it: E701 at the op, after what the
    // pull did before it. A call whose effect is not taken runs, as it does
    // in the tree-walker.
    for go in [true, false] {
        let src: &'static str = Box::leak(
            format!(
                "pull w(p, go) {{\n  exhale \"in\"\n  if go {{\n    fs.write_text(p, \"a\")\n  }}\n  snuff 1\n}}\nexhale w(p0, {go})\nburn {{\n  exhale w(p0, {go})\n}}\n"
            )
            .into_boxed_str(),
        );
        let b = burns_of(src);
        let mut a = Asm::default();
        a.children.push(requires_burn_pull(src));
        a.i(Instr::abx(Op::CLOSURE, 1, 0)).op(Op::MOV, 2, 0, 0);
        a.op(Op::LOADBOOL, 3, u8::from(go), 0);
        a.at(span_of(src, "w(p0"));
        a.op(Op::CALL, 1, 2, 0).op(Op::EXHALE, 1, 1, 0);
        a.at(b[0].0)
            .burn_enter(0, 0)
            .i(Instr::abx(Op::CLOSURE, 1, 0));
        a.op(Op::MOV, 2, 0, 0).op(Op::LOADBOOL, 3, u8::from(go), 0);
        a.op(Op::CALL, 1, 2, 0).op(Op::EXHALE, 1, 1, 0).burn_leave();
        a.op(Op::LOADNULL, 1, 0, 0).i(ret(1));
        let m = burn_main(&mut a, 1, 4, &[(0, None)]);
        let left = burn_agree(src, &m, &["a.txt"]);
        if go {
            assert_eq!(left.out, "in\n");
            assert!(left.ending.starts_with("E701"), "{}", left.ending);
        } else {
            assert_eq!(left.out, "in\n1\nin\n1\n");
            assert_eq!(left.ending, "ok");
        }
    }
}

#[test]
fn pack_is_once_and_before_any_burn() {
    // A pack, then a write outside it: E751, as in the tree-walker.
    let src = "pack { p0 }\nburn {\n  fs.write_text(p1, \"a\")\n}\n";
    let b = burns_of(src);
    let mut a = Asm::default();
    a.at(span_of(src, "pack { p0 }\n"))
        .op(Op::PACK, 0, 1, 0)
        .at(span_of(src, "p0"))
        .op(Op::NOP, 0, 0, 0);
    a.at(b[0].0).burn_enter(0, 0);
    a.at(span_of(src, "fs.write_text(p1, \"a\")"))
        .write(2, 1, "fs.write_text", "a")
        .burn_leave();
    a.op(Op::LOADNULL, 2, 0, 0).i(ret(2));
    let left = burn_agree(
        src,
        &burn_main(&mut a, 2, 5, &[(0, None)]),
        &["in", "out.txt"],
    );
    assert!(left.ending.starts_with("E751"), "{}", left.ending);

    // A root that is not a string: the error is at that root, from the
    // `nop` row after `pack` that names it.
    let src = "stick n = 5\npack { p0, n }\n";
    let mut a = Asm::default();
    a.i(Instr::asbx(Op::LOADINT, 2, 5)).op(Op::MOV, 1, 0, 0);
    a.at(span_of(src, "pack { p0, n }\n")).op(Op::PACK, 1, 2, 0);
    a.at(span_of(src, "p0")).op(Op::NOP, 0, 0, 0);
    a.at(last_n(src)).op(Op::NOP, 0, 0, 0);
    a.op(Op::LOADNULL, 1, 0, 0).i(ret(1));
    let m = burn_main(&mut a, 1, 3, &[]);
    // The checker refuses this script (pack is not first), so the two
    // engines are compared on the error alone.
    let dir = tempfile::tempdir().expect("a temporary directory");
    let p0 = dir.path().join("in").to_string_lossy().into_owned();
    let (_, w) = walker_run(src, &[("p0", Value::str(&p0))]);
    let (_, v) = vm_run(&m, vec![Value::str(&p0)]);
    let (w, v) = (w.expect("refused"), v.err().expect("refused"));
    assert_eq!(ending(Some(v), None), ending(Some(w), None));

    // An empty root: E755 at it.
    let src = "pack { \"\" }\n";
    let mut a = Asm::default();
    a.loadk(1, Constant::Str(String::new()))
        .at(span_of(src, "pack { \"\" }\n"))
        .op(Op::PACK, 1, 1, 0);
    a.at(span_of(src, "\"\"")).op(Op::NOP, 0, 0, 0);
    a.op(Op::LOADNULL, 1, 0, 0).i(ret(1));
    let (_, w) = walker_run(src, &[]);
    let (_, v) = vm_run(&burn_main(&mut a, 0, 2, &[]), vec![]);
    let (w, v) = (w.expect("refused"), v.err().expect("refused"));
    assert_eq!(v.code, "E755");
    assert_eq!(ending(Some(v), None), ending(Some(w), None));

    // Once, and first: the checker's E753s, raised by the VM where the
    // module runs a `pack` the checker would refuse.
    let check = |src: &str| -> Diagnostic {
        let ast = crate::syntax::parse(src).expect("parses");
        let report = crate::check::check(&ast, &["p0".to_string()]);
        report
            .errors
            .into_iter()
            .next()
            .expect("the checker refuses it")
    };
    let pack_at = |a: &mut Asm, src: &str, nth: usize| {
        a.at(span_nth(src, "pack { p0 }", nth))
            .op(Op::PACK, 0, 1, 0);
    };
    // A second pack.
    let src = "pack { p0 }\npack { p0 }\n";
    let mut a = Asm::default();
    pack_at(&mut a, src, 0);
    pack_at(&mut a, src, 1);
    a.op(Op::LOADNULL, 1, 0, 0).i(ret(1));
    let (_, v) = vm_run(&burn_main(&mut a, 1, 2, &[]), vec![Value::str(&p0)]);
    let v = v.err().expect("refused");
    assert_eq!(
        said(&v),
        said(&crate::check::pack_misplaced(
            crate::check::PackPlace::Second,
            Span::default()
        ))
    );
    assert_eq!(v.code, check(src).code);
    // A pack after a burn.
    let src = "burn {\n  fs.mkdir(p0)\n}\npack { p0 }\n";
    let mut a = Asm::default();
    a.burn_enter(0, 0)
        .op(Op::MOV, 2, 0, 0)
        .burn_op(1, "fs.mkdir", 1)
        .burn_leave();
    pack_at(&mut a, src, 0);
    a.op(Op::LOADNULL, 1, 0, 0).i(ret(1));
    let mut i = interp_in(Mode::DryRun);
    let v = run_function(
        &mut i,
        &program(&burn_main(&mut a, 1, 3, &[(0, None)])),
        0,
        vec![Value::str(&p0)],
    )
    .err()
    .expect("refused");
    assert_eq!(said(&v), said(&check(src)));
    // A pack inside a burn, and inside a pull: inside a block.
    let src = "burn {\n  pack { p0 }\n}\n";
    let mut a = Asm::default();
    a.burn_enter(0, 0);
    pack_at(&mut a, src, 0);
    a.burn_leave().op(Op::LOADNULL, 1, 0, 0).i(ret(1));
    let (_, v) = vm_run(
        &burn_main(&mut a, 1, 2, &[(0, None)]),
        vec![Value::str(&p0)],
    );
    assert_eq!(said(&v.err().expect("refused")), said(&check(src)));
    let src = "pull f(p0) {\n  pack { p0 }\n}\nf(p0)\n";
    let mut c = Asm::default();
    pack_at(&mut c, src, 0);
    c.op(Op::LOADNULL, 1, 0, 0).i(ret(1));
    let mut a = Asm::default();
    a.children.push(c.finish("f", 1, 2));
    a.i(Instr::abx(Op::CLOSURE, 1, 0))
        .op(Op::MOV, 2, 0, 0)
        .op(Op::CALL, 1, 1, 0);
    a.op(Op::LOADNULL, 1, 0, 0).i(ret(1));
    let (_, v) = vm_run(&burn_main(&mut a, 1, 3, &[]), vec![Value::str(&p0)]);
    assert_eq!(said(&v.err().expect("refused")), said(&check(src)));
}

#[test]
fn chains_run_through_the_kernels_runner() {
    let src = "pull one() {\n  burn {\n    fs.write_text(p0, \"1\")\n  }\n  snuff \"one\"\n}\npull two(x) {\n  exhale x\n}\nchain go { one, two }\nlight(go)\nexhale \"done\"\n";
    let b = burns_of(src);
    // one: captures p0 from the top level's R(0).
    let mut c1 = Asm::default();
    c1.op(Op::GETUP, 0, 0, 0).at(b[0].0).burn_enter(0, 0);
    c1.write(1, 0, "fs.write_text", "1").burn_leave();
    c1.loadk(1, Constant::Str("one".into())).i(ret(1));
    let mut one = c1.finish("one", 0, 4);
    one.upvalues = vec![captures(UpvalKind::ParentLocal, 0)];
    one.regions = vec![BurnRegion {
        class: 0,
        label: RegionLabel::None,
    }];
    let mut c2 = Asm::default();
    c2.op(Op::EXHALE, 0, 1, 0)
        .op(Op::LOADNULL, 1, 0, 0)
        .i(ret(1));
    let two = c2.finish("two", 1, 2);
    let light = catalogue_index("light") as u8;
    let mut a = Asm::default();
    a.children.push(one);
    a.children.push(two);
    // R(1) = chain(name, "one", one, "two", two)
    a.loadk(2, Constant::Str("go".into()));
    a.loadk(3, Constant::Str("one".into()))
        .i(Instr::abx(Op::CLOSURE, 4, 0));
    a.loadk(5, Constant::Str("two".into()))
        .i(Instr::abx(Op::CLOSURE, 6, 1));
    a.op(Op::CHAIN_MAKE, 1, 5, 0);
    a.op(Op::MOV, 8, 1, 0).at(span_of(src, "light(go)"));
    a.op(Op::CALLB, 7, light, 1).exhale_str(7, "done");
    a.op(Op::LOADNULL, 7, 0, 0).i(ret(7));
    let left = burn_agree(src, &burn_main(&mut a, 1, 9, &[]), &["a.txt"]);
    assert_eq!(left.out, "one\ndone\n");
    assert_eq!(left.files, vec![Some("1".to_string())]);

    // A step that is not a function: the tree-walker's error, at the step,
    // from the `nop` row after `chain.make` that names it.
    let src = "stick n = 5\nchain bad { light, n }\n";
    let mut a2 = Asm::default();
    let kl = a2.s("light");
    a2.loadk(2, Constant::Str("bad".into()))
        .op(Op::LOADNULL, 3, 0, 0);
    a2.i(Instr::abx(Op::LOADG, 4, kl)).op(Op::LOADNULL, 5, 0, 0);
    a2.i(Instr::asbx(Op::LOADINT, 6, 5));
    a2.at(span_of(src, "chain bad")).op(Op::CHAIN_MAKE, 1, 5, 0);
    a2.at(span_of(src, "light")).op(Op::NOP, 0, 0, 0);
    a2.at(last_n(src)).op(Op::NOP, 0, 0, 0);
    a2.op(Op::LOADNULL, 1, 0, 0).i(ret(1));
    let m = burn_main(&mut a2, 0, 7, &[]);
    let (_, w) = walker_run(src, &[]);
    let (_, v) = vm_run(&m, vec![]);
    let (w, v) = (w.expect("refused"), v.err().expect("refused"));
    assert_eq!(ending(Some(v), None), ending(Some(w), None));
}

#[test]
fn the_step_budget_stops_on_the_same_line_across_a_burn() {
    // A dry run: every budget runs the program again, and nothing is
    // written on any of them.
    let src = "roll i = 0\nwhile i < 2 {\n  i = i + 1\n  burn {\n    fs.write_text(\"a.txt\", \"a\")\n    exhale i\n  }\n}\nexhale \"y\"\n";
    let ast = crate::syntax::parse(src).expect("parses");
    let wh = ast.body[1].span();
    let Stmt::While { body, .. } = &ast.body[1] else {
        panic!("a while")
    };
    let assign = body.stmts[0].span();
    let burn = body.stmts[1].span();
    let Stmt::Burn { body: bb, .. } = &body.stmts[1] else {
        panic!("a burn")
    };
    let (write, show) = (bb.stmts[0].span(), bb.stmts[1].span());
    let tail = ast.body[2].span();
    let mut a = Asm::default();
    a.at(ast.body[0].span())
        .i(steps(0, 1))
        .i(Instr::asbx(Op::LOADINT, 0, 0));
    a.at(wh).i(steps(0, 1)).i(steps(1, 0));
    a.label("top")
        .i(Instr::asbx(Op::LOADINT, 1, 2))
        .op(Op::LT, 2, 0, 1);
    a.jump(Op::TESTN, 2, "out").i(steps(1, 1));
    a.at(assign).i(steps(1, 1)).addk(0, 0, 1);
    a.at(burn).i(steps(1, 1)).burn_enter(0, 0);
    a.at(write)
        .i(steps(1, 1))
        .loadk(2, Constant::Str("a.txt".into()));
    a.loadk(3, Constant::Str("a".into()))
        .burn_op(1, "fs.write_text", 2);
    a.at(show)
        .i(steps(1, 1))
        .op(Op::EXHALE, 0, 1, 0)
        .burn_leave();
    a.jump(Op::LOOP, 0, "top");
    a.label("out").i(steps(0, 0));
    a.at(tail).i(steps(0, 1)).exhale_str(1, "y");
    a.op(Op::LOADNULL, 1, 0, 0).i(ret(1));
    let m = burn_main(&mut a, 0, 4, &[(0, None)]);
    let stop = |budget: u64, vm: bool| {
        let mut i = interp_in(Mode::DryRun);
        i.set_max_steps(budget);
        let r = if vm {
            let r = run(&mut i, &program(&m)).err();
            assert_eq!(i.loop_depth, 0);
            r
        } else {
            i.run_program(&ast).err()
        };
        assert!(!i.in_burn(), "a burn left open at budget {budget}");
        let plan: Vec<String> = i.kernel.planned.iter().map(|p| p.summary.clone()).collect();
        (ending(r, None), i.steps(), plan)
    };
    let (done, total, _) = stop(0, false);
    assert_eq!(done, "ok");
    assert_eq!(stop(0, true).1, total);
    assert_eq!(total, 13);
    for budget in 1..=total + 1 {
        assert_eq!(stop(budget, true), stop(budget, false), "budget {budget}");
        // Sampled, the run plans the same ops and stops at the same step.
        for (quantum, w) in [(7, 3), (61, 16)] {
            let plan = TestSampling::every(quantum, w);
            let (got, _) = sampled(plan, || stop(budget, true));
            assert_eq!(
                got,
                stop(budget, false),
                "budget {budget}, sampled every {quantum}"
            );
        }
    }
}

#[test]
fn burn_operands_the_verifier_leaves_are_checked_at_load() {
    let refused_with = |f: BcFunction| -> String {
        let m = module(f);
        let v = verify_module(&m).expect("verifies");
        load(v).err().expect("refused").message
    };
    // A burn.op whose callee is not a builtin of its kind.
    let mut f = main_fn(4, vec![abc(Op::BURN_OP, 0, 0, 0x10), ret(0)]);
    f.requires_burn = true;
    f.constants = vec![Constant::Str("fs.mkdir".into())];
    assert!(refused_with(f).ends_with("unknown-burn-op at fn0+0"));
    let mut f = main_fn(4, vec![abc(Op::BURN_OP, 0, 0, 0x10), ret(0)]);
    f.requires_burn = true;
    f.constants = vec![Constant::Str("len".into())];
    assert!(refused_with(f).ends_with("unknown-burn-op at fn0+0"));
    // A burn.enter whose class is not its region's, and a comp.enter whose
    // source is not a string or whose state register is past the frame:
    // the verifier's now, in the same words.
    let mut f = main_fn(
        2,
        vec![
            Instr::abx(Op::BURN_ENTER, 1, 0),
            abc(Op::BURN_LEAVE, 0, 0, 0),
            ret(0),
        ],
    );
    f.regions = vec![BurnRegion {
        class: 0,
        label: RegionLabel::None,
    }];
    f.region_rows = lexical_rows(&f.instrs);
    let e = verify_module(&module(f)).expect_err("refused");
    assert!(refusal(&e)
        .message
        .ends_with("burn-class-mismatch at fn0+0"));
    for code in [abc(Op::COMP_ENTER, 0, 1, 0), abc(Op::COMP_ENTER, 9, 0, 0)] {
        let mut f = main_fn(2, vec![code, ret(0)]);
        f.constants = vec![Constant::Str("s".into()), Constant::Int(1)];
        assert!(verify_module(&module(f)).is_err());
    }
    // A region label that is not a string constant.
    let mut f = main_fn(1, vec![ret(0)]);
    f.constants = vec![Constant::Int(1)];
    f.regions = vec![BurnRegion {
        class: 0,
        label: RegionLabel::Const(0),
    }];
    assert!(refused_with(f).ends_with("region-label at fn0+0"));
}

#[test]
fn the_top_level_declares_its_names_in_the_globals() {
    // `chain go { f }` at the top level (C = 1), one in a block (C = 0),
    // and the top level's names returned as a map.
    let f = child_fn("f", 0, 1, vec![ret(0)]);
    let mut a = Asm::default();
    a.children.push(f);
    a.i(Instr::abx(Op::CLOSURE, 0, 0));
    a.loadk(2, Constant::Str("go".into()))
        .loadk(3, Constant::Str("f".into()))
        .op(Op::MOV, 4, 0, 0)
        .op(Op::CHAIN_MAKE, 1, 3, 1);
    a.loadk(6, Constant::Str("inner".into()))
        .loadk(7, Constant::Str("f".into()))
        .op(Op::MOV, 8, 0, 0)
        .op(Op::CHAIN_MAKE, 5, 3, 0);
    a.i(Instr::asbx(Op::LOADINT, 9, 5));
    a.op(Op::NEWMAP, 10, 2, 0);
    a.loadk(11, Constant::Str("n".into()))
        .op(Op::INSERTMAP, 10, 11, 9);
    a.loadk(11, Constant::Str("go".into()))
        .op(Op::INSERTMAP, 10, 11, 1);
    a.i(ret(10));
    let m = module(a.finish("", 0, 12));
    let mut i = interp();
    run_script(&mut i, &program(&m)).expect("runs");
    assert!(matches!(i.globals.get("go"), Some(Value::Chain(_))));
    assert!(matches!(i.globals.get("n"), Some(Value::Int(5))));
    assert!(i.globals.get("inner").is_none(), "a chain in a block");

    // A top-level chain whose name is taken: the tree-walker's E306.
    let mut a = Asm::default();
    a.loadk(2, Constant::Str("len".into()))
        .op(Op::CHAIN_MAKE, 1, 1, 1)
        .op(Op::CHAIN_MAKE, 1, 1, 1)
        .op(Op::LOADNULL, 1, 0, 0)
        .i(ret(1));
    let e = run_script(&mut interp(), &program(&module(a.finish("", 0, 3))))
        .expect_err("declared twice");
    assert_eq!(e.code, "E306");

    // C = 1 outside the top level, or C > 1: a lowering's mistake.
    for (c, inside) in [(1, true), (2, false)] {
        let mut body = Asm::default();
        body.loadk(2, Constant::Str("x".into()))
            .op(Op::CHAIN_MAKE, 1, 1, c)
            .op(Op::LOADNULL, 1, 0, 0)
            .i(ret(1));
        let m = if inside {
            let mut a = Asm::default();
            a.children.push(body.finish("g", 0, 3));
            a.i(Instr::abx(Op::CLOSURE, 0, 0))
                .op(Op::CALL, 0, 0, 0)
                .op(Op::LOADNULL, 0, 0, 0)
                .i(ret(0));
            module(a.finish("", 0, 2))
        } else {
            module(body.finish("", 0, 3))
        };
        let e = run_script(&mut interp(), &program(&m)).expect_err("refused");
        assert_eq!(e.kind, Kind::Internal, "{}", e.message);
    }

    // A top level that returns no map declares nothing; exit() is an end.
    let exit = catalogue_index("exit") as u8;
    let mut a = Asm::default();
    a.i(Instr::asbx(Op::LOADINT, 1, 4))
        .op(Op::CALLB, 0, exit, 1)
        .op(Op::LOADNULL, 0, 0, 0)
        .i(ret(0));
    let mut i = interp();
    run_script(&mut i, &program(&module(a.finish("", 0, 2)))).expect("an exit");
    assert_eq!(i.exit_requested, Some(4));
}

// ----- computed labels and burns left by jumps -----------------------------------------------

/// The `nth` `needle` in `src`, `len` bytes of it from `skip`.
fn span_in(src: &str, needle: &str, nth: usize, skip: usize, len: usize) -> Span {
    let s = span_nth(src, needle, nth);
    Span::new(
        s.start + skip,
        s.start + skip + len,
        s.line,
        s.col + skip as u32,
    )
}

/// `burn_main`, with region `g`'s label the register `r`.
fn with_label_reg(mut m: Module, g: usize, r: u32) -> Module {
    m.main.regions[g].label = RegionLabel::Reg(r);
    m
}

/// The compensations `left` journaled: their labels.
fn compensation_labels(left: &Left) -> Vec<serde_json::Value> {
    left.journal
        .iter()
        .filter_map(|e| e.get("compensation"))
        .map(|c| c["label"].clone())
        .collect()
}

/// The plan's compensations, from a dry run of `m` on the VM.
fn planned_compensations(m: &Module, names: &[&str]) -> Vec<String> {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let paths: Vec<String> = names
        .iter()
        .map(|n| dir.path().join(n).to_string_lossy().into_owned())
        .collect();
    let p = program(m);
    let left = burn_run(&paths, Mode::DryRun, |i| {
        let args = paths.iter().map(Value::str).collect();
        run_function(i, &p, 0, args).err()
    });
    left.plan
        .into_iter()
        .filter(|p| p.contains("compensate"))
        .collect()
}

#[test]
fn a_computed_label_agrees_with_the_interpreter() {
    let src = "stick name = \"deploy\"\nburn (s, name) {\n  s.path = p0\n  fs.write_text(p0, \"a\")\n} unburn {\n  fs.rm(s.path)\n}\nexhale \"done\"\n";
    let b = burns_of(src);
    let mut a = Asm::default();
    a.loadk(1, Constant::Str("deploy".into()))
        .op(Op::NEWMAP, 2, 0, 0);
    a.at(b[0].0).burn_enter(0, 0);
    a.at(span_in(src, "name)", 0, 0, 4)).op(Op::NOP, 0, 0, 0);
    a.at(on_line(b[0].1)).comp_enter(2, &b[0].2, "s");
    let k = a.s("path") as u8;
    a.op(Op::SETFIELD, 2, k, 0)
        .write(3, 0, "fs.write_text", "a");
    a.comp_leave().burn_leave().exhale_str(3, "done");
    a.op(Op::LOADNULL, 3, 0, 0).i(ret(3));
    let m = with_label_reg(burn_main(&mut a, 1, 6, &[(0, None)]), 0, 1);
    let left = burn_agree(src, &m, &["a.txt"]);
    assert_eq!(left.out, "done\n");
    assert_eq!(compensation_labels(&left), vec!["deploy"]);
    let plan = planned_compensations(&m, &["a.txt"]);
    assert_eq!(plan.len(), 1, "{plan:?}");
    assert!(plan[0].contains("deploy"), "{plan:?}");
}

#[test]
fn a_label_that_is_not_a_string_is_the_interpreters_error() {
    let src = "stick n = 5\nburn (s, n) {\n  fs.write_text(p0, \"a\")\n}\n";
    let b = burns_of(src);
    let build = |nop: bool| {
        let mut a = Asm::default();
        a.i(Instr::asbx(Op::LOADINT, 1, 5)).op(Op::NEWMAP, 2, 0, 0);
        a.at(b[0].0).burn_enter(0, 0);
        if nop {
            a.at(span_in(src, "n)", 0, 0, 1)).op(Op::NOP, 0, 0, 0);
        }
        a.write(3, 0, "fs.write_text", "a").burn_leave();
        a.op(Op::LOADNULL, 3, 0, 0).i(ret(3));
        with_label_reg(burn_main(&mut a, 1, 6, &[(0, None)]), 0, 1)
    };
    // With the `nop`: code, message, hint and position are the tree-walker's.
    let left = burn_agree(src, &build(true), &["a.txt"]);
    assert!(
        left.ending.contains("a burn's label is a string, got int"),
        "{}",
        left.ending
    );
    assert_eq!(left.files, vec![None]);
    assert!(left.journal.is_empty() && left.plan.is_empty());
    // Without it: the same error, at `burn.enter`'s own row.
    let (_, v) = vm_run(&build(false), vec![Value::str("unused")]);
    let v = v.err().expect("refused");
    let (_, w) = walker_run(src, &[("p0", Value::str("unused"))]);
    assert_eq!(said(&v), said(&w.expect("refused")));
    assert_eq!(v.span, Some(b[0].0));
}

#[test]
fn a_label_is_read_before_the_state_map_is_made() {
    // The label `s` is the `s` outside the burn, not its state map.
    let src = "stick s = \"outer\"\nburn (s, s) {\n  s.path = p0\n  fs.write_text(p0, \"a\")\n} unburn {\n  fs.rm(s.path)\n}\n";
    let b = burns_of(src);
    let mut a = Asm::default();
    a.loadk(1, Constant::Str("outer".into()))
        .op(Op::NEWMAP, 2, 0, 0);
    a.at(b[0].0).burn_enter(0, 0);
    a.at(span_in(src, "s)", 0, 0, 1)).op(Op::NOP, 0, 0, 0);
    a.at(on_line(b[0].1)).comp_enter(2, &b[0].2, "s");
    let k = a.s("path") as u8;
    a.op(Op::SETFIELD, 2, k, 0)
        .write(3, 0, "fs.write_text", "a");
    a.comp_leave().burn_leave();
    a.op(Op::LOADNULL, 3, 0, 0).i(ret(3));
    let m = with_label_reg(burn_main(&mut a, 1, 6, &[(0, None)]), 0, 1);
    let left = burn_agree(src, &m, &["a.txt"]);
    assert_eq!(compensation_labels(&left), vec!["outer"]);
}

#[test]
fn one_burn_entered_twice_takes_each_turns_label() {
    let src = "stick names = [\"a\", \"b\"]\nroll i = 0\nwhile i < 2 {\n  burn (s, names[i]) {\n    s.path = p0\n    fs.append_text(p0, names[i])\n  } unburn {\n    fs.rm(s.path)\n  }\n  i = i + 1\n}\n";
    let b = burns_of(src);
    let mut a = Asm::default();
    a.op(Op::NEWLIST, 1, 2, 0)
        .loadk(8, Constant::Str("a".into()))
        .op(Op::APPENDLIST, 1, 8, 0);
    a.loadk(8, Constant::Str("b".into()))
        .op(Op::APPENDLIST, 1, 8, 0);
    a.i(Instr::asbx(Op::LOADINT, 2, 0)).i(steps(1, 0));
    a.label("top")
        .i(Instr::asbx(Op::LOADINT, 8, 2))
        .op(Op::LT, 8, 2, 8);
    a.jump(Op::TESTN, 8, "out").i(steps(1, 1));
    a.op(Op::GETINDEX, 3, 1, 2).op(Op::NEWMAP, 4, 0, 0);
    a.at(b[0].0).burn_enter(0, 0);
    a.at(span_in(src, "names[i])", 0, 0, 8))
        .op(Op::NOP, 0, 0, 0);
    a.at(on_line(b[0].1)).comp_enter(4, &b[0].2, "s");
    let k = a.s("path") as u8;
    a.op(Op::SETFIELD, 4, k, 0)
        .op(Op::MOV, 6, 0, 0)
        .op(Op::GETINDEX, 7, 1, 2)
        .burn_op(5, "fs.append_text", 2);
    a.comp_leave().burn_leave().addk(2, 2, 1);
    a.jump(Op::LOOP, 0, "top");
    a.label("out").i(steps(0, 0));
    a.op(Op::LOADNULL, 8, 0, 0).i(ret(8));
    let m = with_label_reg(burn_main(&mut a, 1, 9, &[(0, None)]), 0, 3);
    let left = burn_agree(src, &m, &["a.txt"]);
    assert_eq!(left.files, vec![Some("ab".to_string())]);
    assert_eq!(compensation_labels(&left), vec!["a", "b"]);
    let plan = planned_compensations(&m, &["a.txt"]);
    assert_eq!(plan.len(), 2, "{plan:?}");
    assert!(
        plan[0].contains("\"a\"") && plan[1].contains("\"b\""),
        "{plan:?}"
    );
}

#[test]
fn a_burn_left_by_a_jump_runs_with_nothing_after_the_jump() {
    // `break` mid-body: comp.leave, burn.leave, the jump; no burn.enter after.
    let src = "roll i = 0\nwhile i < 3 {\n  i = i + 1\n  burn (s) {\n    s.path = p0\n    fs.append_text(p0, \"x\")\n    if i == 2 {\n      break\n    }\n  } unburn {\n    fs.rm(s.path)\n  }\n}\nexhale \"end\"\n";
    let b = burns_of(src);
    let mut a = Asm::default();
    a.i(Instr::asbx(Op::LOADINT, 1, 0)).i(steps(1, 0));
    a.label("top")
        .i(Instr::asbx(Op::LOADINT, 2, 3))
        .op(Op::LT, 3, 1, 2);
    a.jump(Op::TESTN, 3, "out").i(steps(1, 1)).addk(1, 1, 1);
    a.op(Op::NEWMAP, 2, 0, 0).at(b[0].0).burn_enter(0, 0);
    a.at(on_line(b[0].1)).comp_enter(2, &b[0].2, "s");
    let k = a.s("path") as u8;
    a.op(Op::SETFIELD, 2, k, 0)
        .write(3, 0, "fs.append_text", "x");
    a.eqk(3, 1, 2).jump(Op::TESTN, 3, "skip");
    a.comp_leave().burn_leave().jump(Op::JMP, 0, "out");
    a.label("skip").comp_leave().burn_leave();
    a.jump(Op::LOOP, 0, "top");
    a.label("out").i(steps(0, 0)).exhale_str(3, "end");
    a.op(Op::LOADNULL, 3, 0, 0).i(ret(3));
    let mut m = burn_main(&mut a, 1, 6, &[(0, None)]);
    // One row, from burn.enter to the body's own burn.leave.
    let enter = m
        .main
        .instrs
        .iter()
        .position(|i| i.op() == Some(Op::BURN_ENTER))
        .expect("a burn.enter") as u32;
    let end = m
        .main
        .instrs
        .iter()
        .rposition(|i| i.op() == Some(Op::BURN_LEAVE))
        .expect("a burn.leave") as u32;
    m.main.region_rows = vec![RegionRow {
        pc_start: enter,
        pc_end: end + 1,
        region: 0,
    }];
    let left = burn_agree(src, &m, &["a.txt"]);
    assert_eq!(left.out, "end\n");
    assert_eq!(left.files, vec![Some("xx".to_string())]);
    assert_eq!(compensation_labels(&left).len(), 2);

    // A body that ends in `break`: its row ends at the jump, no burn.leave
    // after it.
    let src = "while true {\n  burn (s) {\n    s.path = p0\n    fs.append_text(p0, \"x\")\n    break\n  } unburn {\n    fs.rm(s.path)\n  }\n}\nexhale \"end\"\n";
    let b = burns_of(src);
    let mut a = Asm::default();
    a.i(steps(1, 0)).i(steps(1, 1));
    a.op(Op::NEWMAP, 2, 0, 0).at(b[0].0).burn_enter(0, 0);
    a.at(on_line(b[0].1)).comp_enter(2, &b[0].2, "s");
    let k = a.s("path") as u8;
    a.op(Op::SETFIELD, 2, k, 0)
        .write(3, 0, "fs.append_text", "x");
    a.comp_leave().burn_leave().jump(Op::JMP, 0, "out");
    a.label("out").i(steps(0, 0)).exhale_str(3, "end");
    a.op(Op::LOADNULL, 3, 0, 0).i(ret(3));
    let mut m = burn_main(&mut a, 1, 6, &[(0, None)]);
    let rows = &mut m.main.region_rows;
    assert_eq!(rows.len(), 1);
    rows[0].pc_end += 1; // take in the jump
    let left = burn_agree(src, &m, &["a.txt"]);
    assert_eq!(left.out, "end\n");
    assert_eq!(compensation_labels(&left).len(), 1);
}

#[test]
fn an_unlit_burn_runs_in_a_one_register_frame() {
    let mut f = main_fn(
        1,
        vec![
            Instr::abx(Op::BURN_ENTER, 1, 0),
            abc(Op::BURN_LEAVE, 0, 0, 0),
            abc(Op::LOADNULL, 0, 0, 0),
            ret(0),
        ],
    );
    f.regions = vec![BurnRegion {
        class: 1,
        label: RegionLabel::None,
    }];
    f.region_rows = lexical_rows(&f.instrs);
    assert_eq!(ok(&module(f)), "null");
}

/// `CIG_VM_STATS` is read only by a `bench-stats` build: a default build
/// writes nothing for it.
#[cfg(not(feature = "bench-stats"))]
#[test]
fn vm_stats_need_the_bench_stats_build() {
    #[derive(Clone, Default)]
    struct Kept(Rc<RefCell<Vec<u8>>>);
    impl std::io::Write for Kept {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.borrow_mut().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    std::env::set_var("CIG_VM_STATS", "1");
    let err = Kept::default();
    let mut i = interp();
    i.err = Box::new(err.clone());
    let m = module(main_fn(1, vec![Instr::asbx(Op::LOADINT, 0, 7), ret(0)]));
    run_script(&mut i, &program(&m)).expect("runs");
    assert!(
        err.0.borrow().is_empty(),
        "a default build ignores CIG_VM_STATS"
    );
}

// ----- the positions of an index's parts ---------------------------------------------

/// `R0` the object and `R1` the index, made by `obj` and `idx`, then `op`
/// (`getindex R2, R0, R1` or `setindex R0, R1, R3`) and `nops` trailing
/// `nop`s. The error, and the pc of `op`.
fn index_error(obj: &str, idx: &str, store: bool, nops: usize) -> (Diagnostic, u32) {
    let mut code = vec![Instr::asbx(Op::LOADINT, 3, 5)];
    code.extend(match obj {
        "list" => vec![abc(Op::NEWLIST, 0, 1, 0), abc(Op::APPENDLIST, 0, 3, 0)],
        "string" => vec![Instr::abx(Op::LOADK, 0, 0)],
        "map" => vec![
            abc(Op::NEWMAP, 0, 1, 0),
            Instr::abx(Op::LOADK, 4, 1),
            abc(Op::INSERTMAP, 0, 4, 3),
        ],
        _ => vec![abc(Op::LOADNULL, 0, 0, 0)],
    });
    code.push(match idx {
        "int" => Instr::asbx(Op::LOADINT, 1, 0),
        "far" => Instr::asbx(Op::LOADINT, 1, 9),
        "key" => Instr::abx(Op::LOADK, 1, 1),
        "missing" => Instr::abx(Op::LOADK, 1, 2),
        _ => abc(Op::LOADBOOL, 1, 1, 0),
    });
    let at = code.len() as u32;
    code.push(if store {
        abc(Op::SETINDEX, 0, 1, 3)
    } else {
        abc(Op::GETINDEX, 2, 0, 1)
    });
    code.extend((0..nops).map(|_| abc(Op::NOP, 0, 0, 0)));
    code.push(ret(3));
    let mut f = main_fn(5, code);
    f.constants = vec![
        Constant::Str("abc".into()),
        Constant::Str("k".into()),
        Constant::Str("zz".into()),
    ];
    (err(&module(f)), at)
}

#[test]
fn a_wrong_index_type_is_raised_at_the_index() {
    // (object, index, raised at the trailing `nop`)
    let reads = [
        ("list", "bool", true),
        ("string", "bool", true),
        ("map", "int", true),
        ("null", "int", false),
        ("list", "far", false),
        ("string", "far", false),
        ("map", "missing", false),
    ];
    for (obj, idx, at_nop) in reads {
        let (bare, at) = index_error(obj, idx, false, 0);
        assert_eq!(at_pc(&bare), Some(at), "{obj}[{idx}] with no nop");
        let (e, at) = index_error(obj, idx, false, 1);
        let want = if at_nop { at + 1 } else { at };
        assert_eq!(at_pc(&e), Some(want), "{obj}[{idx}]");
        assert_eq!(
            (e.code, &e.message),
            (bare.code, &bare.message),
            "{obj}[{idx}]"
        );
    }
}

#[test]
fn a_store_raises_at_the_index_the_object_or_itself() {
    // (object, index, the trailing `nop` it is raised at: 0 for the
    // instruction's own position)
    let stores = [
        ("list", "bool", 1),
        ("map", "int", 1),
        ("null", "int", 2),
        ("string", "int", 2),
        ("list", "far", 0),
    ];
    for (obj, idx, nop) in stores {
        let (bare, at) = index_error(obj, idx, true, 0);
        assert_eq!(at_pc(&bare), Some(at), "{obj}[{idx}] = with no nop");
        let (e, at) = index_error(obj, idx, true, 2);
        assert_eq!(at_pc(&e), Some(at + nop), "{obj}[{idx}] =");
        assert_eq!(
            (e.code, &e.message),
            (bare.code, &bare.message),
            "{obj}[{idx}] ="
        );
    }
    // The run goes on past the `nop`s.
    let mut f = main_fn(
        4,
        vec![
            Instr::asbx(Op::LOADINT, 3, 5),
            abc(Op::NEWLIST, 0, 1, 0),
            abc(Op::APPENDLIST, 0, 3, 0),
            Instr::asbx(Op::LOADINT, 1, 0),
            Instr::asbx(Op::LOADINT, 2, 7),
            abc(Op::SETINDEX, 0, 1, 2),
            abc(Op::NOP, 0, 0, 0),
            abc(Op::NOP, 0, 0, 0),
            abc(Op::GETINDEX, 3, 0, 1),
            abc(Op::NOP, 0, 0, 0),
            ret(3),
        ],
    );
    f.constants = vec![];
    assert_eq!(ok(&module(f)), "7");
}

/// Two `nop`s after a `getindex` make it the read of a compound store: what
/// it raises is what the store raises, word for word and place for place.
#[test]
fn an_index_read_to_be_stored_fails_as_the_store_would() {
    for (obj, idx) in [
        ("list", "bool"),
        ("map", "int"),
        ("null", "int"),
        ("string", "int"),
        ("string", "far"),
        ("string", "bool"),
        ("list", "far"),
    ] {
        let (store, _) = index_error(obj, idx, true, 2);
        let (read, _) = index_error(obj, idx, false, 2);
        assert_eq!(
            (read.code, &read.message, &read.hint, at_pc(&read)),
            (store.code, &store.message, &store.hint, at_pc(&store)),
            "{obj}[{idx}] +="
        );
    }
    // A key that is missing is no error of a store: it is the read's own.
    let (read, at) = index_error("map", "missing", false, 2);
    assert_eq!((read.code, at_pc(&read)), ("E505", Some(at)));
    assert_eq!(read.hint, None);
}

/// `R1 = R0.k`, a `nop` with `note` in its `A` when there is one: what the
/// read gives, or raises, and the pc of the `getfield`.
fn field_read(obj: &str, note: Option<u8>) -> (Result<String, Diagnostic>, u32) {
    let mut code = vec![Instr::asbx(Op::LOADINT, 3, 5)];
    code.extend(match obj {
        "with" | "without" => vec![
            abc(Op::NEWMAP, 0, 1, 0),
            Instr::abx(Op::LOADK, 4, u16::from(obj == "without")),
            abc(Op::INSERTMAP, 0, 4, 3),
        ],
        "int" => vec![abc(Op::MOV, 0, 3, 0)],
        _ => vec![abc(Op::LOADNULL, 0, 0, 0)],
    });
    let at = code.len() as u32;
    code.push(abc(Op::GETFIELD, 1, 0, 0));
    code.extend(note.map(|a| abc(Op::NOP, a, 0, 0)));
    code.push(ret(1));
    let mut f = main_fn(5, code);
    f.constants = vec![Constant::Str("k".into()), Constant::Str("other".into())];
    (exec(&module(f)).map(|v| v.repr()), at)
}

/// The `nop` after a `getfield` says what the read is for, and so what it
/// does when there is no such field.
#[test]
fn a_nop_after_a_field_read_says_what_the_read_is_for() {
    use cig_bytecode::opcode::note;
    let (stored, safe) = (Some(note::TO_STORE as u8), Some(note::SAFE as u8));
    for said in [None, stored, safe] {
        assert_eq!(field_read("with", said).0.unwrap(), "5", "{said:?}");
    }
    let raised = |obj, said| {
        let (e, at) = field_read(obj, said);
        let e = e.expect_err("raises");
        (e.code, e.message.clone(), e.hint.clone(), at_pc(&e), at)
    };
    // A plain read: at the instruction, with the way out in a hint.
    let (code, message, hint, pc, at) = raised("without", None);
    assert_eq!(
        (code, &*message, pc),
        ("E505", "map has no key `k`", Some(at))
    );
    assert!(hint.is_some_and(|h| h.contains("?.k")));
    for obj in ["int", "null"] {
        let (.., pc, at) = raised(obj, None);
        assert_eq!(pc, Some(at), "{obj}.k");
    }
    // To be stored: the missing key is the read's, with no hint, and what is
    // no map is the store's, at the `nop`.
    let (code, message, hint, pc, at) = raised("without", stored);
    assert_eq!(
        (code, &*message, pc),
        ("E505", "map has no key `k`", Some(at))
    );
    assert_eq!(hint, None);
    for obj in ["int", "null"] {
        let (code, message, _, pc, at) = raised(obj, stored);
        let want = format!("cannot set `.k` on {obj}");
        assert_eq!((code, message, pc), ("E400", want, Some(at + 1)));
    }
    // Safe: null for null and for a map without the key, and no more.
    assert_eq!(field_read("null", safe).0.unwrap(), "null");
    assert_eq!(field_read("without", safe).0.unwrap(), "null");
    let (plain, asked) = (raised("int", None), raised("int", safe));
    assert_eq!(asked, plain);
    // Anything else is no word of this format.
    let (_, message, _, pc, at) = raised("null", Some(2));
    assert!(message.contains("`nop` says"), "{message}");
    assert_eq!(pc, Some(at + 1));
}

// ----- the lazy start: a function verified and loaded at its first entry ---------

/// The module through a compiled program's start: serialized, then
/// [`open`], which loads only the top level.
fn opened(m: &Module) -> Rc<Program> {
    open(cig_bytecode::serialize_module(m))
        .unwrap_or_else(|e| panic!("does not open: {}", e.message))
}

/// `bad(x)`: moves a register past its frame, the verifier's
/// register-out-of-range at fn1+0.
fn bad_fn() -> BcFunction {
    child_fn("bad", 1, 2, vec![abc(Op::MOV, 9, 0, 0), ret(0)])
}

const BAD: &str = "the program's bytecode does not verify: register-out-of-range at fn1+0";

#[test]
fn a_lazy_start_runs_what_a_loaded_program_runs() {
    for tail in [false, true] {
        let m = recursion_module(tail, 100);
        let p = opened(&m);
        assert!(p.funcs.get(1).is_none(), "loaded before it was entered");
        let got = run(&mut interp(), &p).map(|v| v.repr());
        assert_eq!(got.ok(), Some(ok(&m)), "tail {tail}");
        assert!(p.funcs.get(1).is_some(), "entered, and loaded");
    }
    // Entered first by a builtin's callback.
    let mut f = main_fn(
        5,
        vec![
            Instr::asbx(Op::LOADINT, 1, 5),
            Instr::abx(Op::CLOSURE, 4, 0),
            abc(Op::MOV, 3, 0, 0),
            abc(Op::CALLM, 3, 0, 1),
            ret(3),
        ],
    );
    f.arity = 1;
    f.constants = vec![Constant::Str("map".into())];
    f.children = vec![times_ten_plus(1)];
    let xs = Value::list(vec![Value::Int(1), Value::Int(2), Value::Int(3)]);
    let got = run_function(&mut interp(), &opened(&module(f)), 0, vec![xs]);
    assert_eq!(got.map(|v| v.repr()).ok(), Some("[15, 25, 35]".to_string()));
}

#[test]
fn a_function_that_does_not_verify_is_refused_at_its_first_entry() {
    // Made but never entered: the run never verifies it.
    let mut f = main_fn(2, vec![Instr::abx(Op::CLOSURE, 0, 0), ret(0)]);
    f.children = vec![bad_fn()];
    assert_eq!(
        verify_module(&module(f.clone()))
            .map(|_| ())
            .map_err(|e| refusal(&e).message),
        Err(BAD.to_string())
    );
    let p = opened(&module(f));
    assert!(run(&mut interp(), &p).is_ok());
    assert!(p.funcs.get(1).is_none());

    // Entered: E1050 at the call (main_fn's rows name the pc), by a call,
    // a tail call, a builtin's callback and a run of the function itself.
    let call = [
        Instr::abx(Op::CLOSURE, 0, 0),
        abc(Op::MOV, 1, 0, 0),
        abc(Op::CALL, 0, 1, 0),
        ret(0),
    ];
    let tail = [
        Instr::abx(Op::CLOSURE, 0, 0),
        abc(Op::MOV, 1, 0, 0),
        abc(Op::TAILCALL, 0, 1, 0),
    ];
    // R0 = xs (the argument); R0 = xs.map(bad).
    let callback = [
        Instr::abx(Op::CLOSURE, 1, 0),
        abc(Op::CALLM, 0, 0, 1),
        ret(0),
    ];
    let cases = [
        ("call", &call[..], 2),
        ("tail call", &tail[..], 2),
        ("callback", &callback[..], 1),
    ];
    for (what, code, pc) in cases {
        let mut f = main_fn(3, code.to_vec());
        f.arity = 1;
        f.constants = vec![Constant::Str("map".into())];
        f.children = vec![bad_fn()];
        let p = opened(&module(f));
        for _ in 0..2 {
            let xs = Value::list(vec![Value::Int(1)]);
            let Err(e) = run_function(&mut interp(), &p, 0, vec![xs]) else {
                panic!("{what}: ran");
            };
            assert_eq!((e.code, e.message.as_str()), ("E1050", BAD), "{what}");
            assert_eq!(at_pc(&e), Some(pc), "{what}: the call's position");
            // It stays unloaded: a second entry refuses again.
            assert!(p.funcs.get(1).is_none(), "{what}");
        }
    }
    let mut f = main_fn(1, vec![abc(Op::LOADNULL, 0, 0, 0), ret(0)]);
    f.children = vec![bad_fn()];
    let Err(e) = run_function(&mut interp(), &opened(&module(f)), 1, vec![Value::Null]) else {
        panic!("run_frame: ran");
    };
    assert_eq!((e.code, e.message.as_str()), ("E1050", BAD));
}

#[test]
fn the_start_checks_every_functions_upvalues_and_the_top_level() {
    // fn1 is never entered; its upvalue names a register past main's.
    let mut c = child_fn("c", 0, 1, vec![ret(0)]);
    c.upvalues = vec![captures(UpvalKind::ParentLocal, 7)];
    let mut f = main_fn(2, vec![abc(Op::LOADNULL, 0, 0, 0), ret(0)]);
    f.children = vec![c];
    let e = open(cig_bytecode::serialize_module(&module(f)))
        .err()
        .expect("refused at the start");
    assert_eq!(e.code, "E1050");
    assert!(
        e.message.ends_with("upvalue-capture-out-of-range in fn1"),
        "{}",
        e.message
    );
    // The top level is verified and loaded at the start.
    let f = main_fn(2, vec![abc(Op::MOV, 9, 0, 0), ret(0)]);
    let e = open(cig_bytecode::serialize_module(&module(f)))
        .err()
        .expect("refused at the start");
    assert_eq!(
        e.message,
        "the program's bytecode does not verify: register-out-of-range at fn0+0"
    );
    // A changed byte is refused by the hash before anything is read.
    let mut b = cig_bytecode::serialize_module(&recursion_module(false, 3));
    let last = b.len() - 1;
    b[last] ^= 1;
    let e = open(b).err().expect("refused");
    assert_eq!(
        e.message,
        "the program's bytecode does not read: bytecode integrity hash does not match"
    );
}

// ----- the fast loop's calls, and the method cache ------------------------------------------

/// `for r in rs { try { exhale <call on r> } ashtray e { exhale e.kind, e.message } }`,
/// with the call at one site, so its second turn runs from the site's
/// cache (`callm`) or the fast loop (`callb`). The try covers the call
/// alone: an error raised in the fast loop is caught only when the frame's
/// pc is the call's.
fn calls_in_a_loop(call: impl FnOnce(&mut Asm)) -> Module {
    let mut a = Asm::default();
    a.i(steps(1, 0))
        .op(Op::MOV, 1, 0, 0)
        .op(Op::ITERPREP, 1, 0, 0);
    a.label("next").jump(Op::ITERNEXT, 1, "done");
    // The move runs in the fast loop between `try.enter` (the general
    // path, which leaves the frame's pc at the move) and the try's range.
    a.i(steps(1, 1))
        .try_enter(0)
        .op(Op::MOV, 5, 4, 0)
        .op(Op::MOV, 6, 4, 0)
        .label("s");
    call(&mut a);
    a.op(Op::EXHALE, 5, 1, 0).try_leave().label("e");
    a.jump(Op::JMP, 0, "after");
    a.label("catch")
        .getfield(7, 6, "kind")
        .getfield(8, 6, "message")
        .op(Op::EXHALE, 7, 2, 0)
        .try_leave();
    a.label("after").jump(Op::LOOP, 0, "next");
    a.label("done")
        .i(steps(0, 0))
        .op(Op::LOADNULL, 0, 0, 0)
        .i(ret(0));
    a.handler("s", "e", "catch", 6, None);
    let mut f = a.finish("", 0, 12);
    f.arity = 1;
    module(f)
}

fn same_calls_in_a_loop(call_src: &str, rs: Value, call: impl FnOnce(&mut Asm)) {
    let src = format!(
        "for r in rs {{\n  try {{\n    exhale {call_src}\n  }} ashtray e {{\n    exhale e.kind, e.message\n  }}\n}}\n"
    );
    let copy = |v: &Value| match v {
        Value::List(l) => Value::list(
            l.borrow()
                .iter()
                .map(|x| match x {
                    Value::List(i) => Value::list(i.borrow().to_vec()),
                    Value::Map(m) => Value::record(m.borrow().copied()),
                    other => other.clone(),
                })
                .collect(),
        ),
        other => other.clone(),
    };
    let (want, e) = walker_run(&src, &[("rs", copy(&rs))]);
    assert!(e.is_none(), "{src}: {:?}", e.map(|e| e.message));
    let (got, r) = vm_run(&calls_in_a_loop(call), vec![rs]);
    assert!(r.is_ok(), "{src}: {:?}", r.err().map(|e| e.message));
    assert_eq!(got, want, "{src}");
}

fn builtin_value(name: &str) -> Value {
    Value::Builtin(Rc::new(
        *crate::stdlib::builtin_catalogue()[catalogue_index(name)],
    ))
}

#[test]
fn callm_from_the_site_cache_is_the_interpreters_call() {
    let s = Value::str;
    let list = |xs: Vec<Value>| Value::list(xs);
    let map = |kv: Vec<(&str, Value)>| {
        Value::map(kv.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
    };
    // (receivers, the method and its constant arguments)
    let cases: Vec<(Value, &str, Vec<Constant>)> = vec![
        // The receiver's type changes under one site: each turn its own method.
        (
            list(vec![
                s("ab"),
                list(vec![Value::Int(1)]),
                map(vec![("a", Value::Int(1))]),
                s("abc"),
            ]),
            "len",
            vec![],
        ),
        // A method that changes its receiver, twice from the cache.
        (
            list(vec![
                list(vec![]),
                list(vec![Value::Int(1)]),
                list(vec![Value::Int(2)]),
            ]),
            "push",
            vec![Constant::Int(9)],
        ),
        // The method's own error, raised from the cache: caught at the call.
        (list(vec![s("12"), s("x"), s("7")]), "to_int", vec![]),
        // An arity error on every turn, the second from a filled cache.
        (
            list(vec![list(vec![]), list(vec![])]),
            "push",
            vec![Constant::Int(1), Constant::Int(2)],
        ),
        (list(vec![s("a"), s("b")]), "upper", vec![Constant::Int(1)]),
        // A map holding a function under the method's name, after the
        // site cached the map method `has`: the function is called.
        (
            list(vec![
                map(vec![("a", Value::Int(1))]),
                map(vec![("has", builtin_value("len"))]),
                map(vec![("b", Value::Int(1))]),
            ]),
            "has",
            vec![Constant::Str("abc".into())],
        ),
        // A type with no methods after one that has them; a module.
        (
            list(vec![s("x"), Value::Int(1), Value::Null, s("y")]),
            "upper",
            vec![],
        ),
        (
            list(vec![s("x"), crate::stdlib::prelude()[0].1.clone()]),
            "len",
            vec![],
        ),
        // A method that calls back: never from the fast loop.
        (
            list(vec![
                list(vec![Value::Int(1), Value::Int(2)]),
                list(vec![Value::Int(3)]),
            ]),
            "map",
            vec![],
        ),
    ];
    for (rs, name, args) in cases {
        let shown: Vec<String> = args
            .iter()
            .map(|c| match c {
                Constant::Int(i) => i.to_string(),
                Constant::Str(s) => format!("\"{s}\""),
                _ => unreachable!(),
            })
            .collect();
        let (call_src, fn_arg) = if name == "map" {
            ("r.map(str)".to_string(), true)
        } else {
            (format!("r.{name}({})", shown.join(", ")), false)
        };
        same_calls_in_a_loop(&call_src, rs, |a| {
            for (i, c) in args.iter().enumerate() {
                a.loadk(6 + i as u8, c.clone());
            }
            let mut n = args.len() as u8;
            if fn_arg {
                // `str` as a value: a name of the prelude.
                let g = a.s("str");
                a.i(Instr::abx(Op::LOADG, 6, g));
                n = 1;
            }
            let k = a.s(name) as u8;
            a.op(Op::CALLM, 5, k, n);
        });
    }
}

#[test]
fn callb_in_the_fast_loop_raises_where_the_general_path_does() {
    let int = catalogue_index("int") as u8;
    let rs = Value::list(vec![Value::str("12"), Value::str("x"), Value::float(2.5)]);
    same_calls_in_a_loop("int(r)", rs, |a| {
        a.op(Op::CALLB, 5, int, 1);
    });
}

#[test]
fn interp_writes_every_part_as_display_does() {
    let parts = printable_values();
    let n = parts.len();
    let mut code = vec![abc(Op::INTERP, n as u8, 0, (n - 1) as u8), ret(n as u8)];
    // Twice: the scratch buffer is reused, and a nested build gets its own.
    code.insert(1, abc(Op::INTERP, n as u8, 0, (n - 1) as u8));
    let mut f = main_fn(n as u32 + 1, code);
    f.arity = n as u16;
    let want: String = parts.iter().map(Value::display).collect();
    let (_, r) = vm_run(&module(f), parts);
    match r {
        Ok(Value::Str(s)) => assert_eq!(&*s, want),
        other => panic!("{:?}", other.map(|v| v.repr()).map_err(|e| e.message)),
    }
}

#[test]
fn map_stores_and_literals_in_the_fast_loop_keep_the_maps_order() {
    let src = "roll m = {b: 1, a: 2}\nm[\"a\"] = 3\nm[\"c\"] = 4\nm[\"b\"] = 5\nexhale m\n";
    let (want, e) = walker_run(src, &[]);
    assert!(e.is_none());
    let mut a = Asm::default();
    a.op(Op::NEWMAP, 0, 2, 0)
        .loadk(1, Constant::Str("b".into()))
        .i(Instr::asbx(Op::LOADINT, 2, 1))
        .op(Op::INSERTMAP, 0, 1, 2)
        .loadk(1, Constant::Str("a".into()))
        .i(Instr::asbx(Op::LOADINT, 2, 2))
        .op(Op::INSERTMAP, 0, 1, 2);
    for (k, v) in [("a", 3), ("c", 4), ("b", 5)] {
        a.loadk(1, Constant::Str(k.into()))
            .i(Instr::asbx(Op::LOADINT, 2, v))
            .op(Op::SETINDEX, 0, 1, 2)
            .op(Op::NOP, 0, 0, 0)
            .op(Op::NOP, 0, 0, 0);
    }
    a.op(Op::EXHALE, 0, 1, 0).i(ret(0));
    let (got, r) = vm_run(&module(a.finish("", 0, 3)), vec![]);
    assert!(r.is_ok(), "{:?}", r.err().map(|e| e.message));
    assert_eq!(got, want);
    assert_eq!(got, "{b: 5, a: 3, c: 4}\n");
}

#[test]
fn the_tree_walkers_interpolation_nests_and_stops_on_an_error() {
    let src = "try {\n  exhale \"a${1 / 0}\"\n} ashtray e {\n  exhale \"caught\"\n}\nexhale \"a${\"b${1 + 1}c\"}d${[1, \"x\"]}e${-9223372036854775807 - 1}\"\n";
    let (out, e) = walker_run(src, &[]);
    assert!(e.is_none(), "{:?}", e.map(|e| e.message));
    assert_eq!(out, "caught\nab2cd[1, \"x\"]e-9223372036854775808\n");
}

// ----- the fast tier and the method cache, against the tree-walker on changing receivers -----

#[test]
fn the_fast_tier_matches_the_walker_on_changing_receivers() {
    let s = Value::str;
    let list = |xs: Vec<Value>| Value::list(xs);
    let map = |kv: Vec<(&str, Value)>| {
        Value::map(kv.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
    };
    // A method whose argument is its receiver, twice from the cache.
    same_calls_in_a_loop(
        "r.push(r)",
        list(vec![list(vec![Value::Int(1)]), list(vec![Value::Int(2)])]),
        |a| {
            let k = a.s("push") as u8;
            a.op(Op::CALLM, 5, k, 1);
        },
    );
    // The same name on two types at different rows, and types without it.
    same_calls_in_a_loop(
        "r.contains(\"a\")",
        list(vec![
            list(vec![Value::Int(1), s("a")]),
            s("abc"),
            list(vec![s("b")]),
            s("xa"),
            Value::Int(3),
            map(vec![("a", Value::Int(1))]),
            s("zz"),
        ]),
        |a| {
            a.loadk(6, Constant::Str("a".into()));
            let k = a.s("contains") as u8;
            a.op(Op::CALLM, 5, k, 1);
        },
    );
    // A map holding a non-function under the method's name.
    same_calls_in_a_loop(
        "r.len()",
        list(vec![
            map(vec![("len", Value::Int(5))]),
            map(vec![("len", Value::Int(6))]),
            s("ab"),
        ]),
        |a| {
            let k = a.s("len") as u8;
            a.op(Op::CALLM, 5, k, 0);
        },
    );
    // The method's own type error after a hit.
    same_calls_in_a_loop(
        "r.get(\"a\")",
        list(vec![
            map(vec![("a", Value::Int(1))]),
            list(vec![s("x")]),
            map(vec![("a", Value::Int(2))]),
        ]),
        |a| {
            a.loadk(6, Constant::Str("a".into()));
            let k = a.s("get") as u8;
            a.op(Op::CALLM, 5, k, 1);
        },
    );
    // String `+` from the second tier, and its fall-backs.
    same_calls_in_a_loop(
        "r + r",
        list(vec![
            s("a"),
            s("bc"),
            Value::Int(1),
            Value::float(2.5),
            s(""),
            Value::Null,
        ]),
        |a| {
            a.op(Op::ADD, 5, 5, 6);
        },
    );
    // `interp` of a cyclic list and of strings inside containers.
    same_calls_in_a_loop(
        "\"${r}|${r}\"",
        list(vec![
            list(vec![s("q\"x"), Value::Int(i64::MIN), Value::float(-0.0)]),
            map(vec![("a b", s("é")), ("n", Value::Null)]),
            Value::Int(i64::MAX),
        ]),
        |a| {
            a.loadk(7, Constant::Str("|".into()));
            a.op(Op::MOV, 8, 6, 0);
            a.op(Op::INTERP, 5, 6, 2);
        },
    );
}

#[test]
fn the_walkers_interpolation_is_reentered_through_calls() {
    let src = "pull f(x) {\n  snuff \"<${x}>\"\n}\npull g(x) {\n  try {\n    snuff \"${x}${1 / 0}\"\n  } ashtray e {\n    snuff \"E${x}\"\n  }\n}\nexhale \"a${f(\"b${f(1)}\")}c${g(2)}d${f(g(3))}e${[f(4), g(5)].join(\"${f(6)}\")}\"\nexhale \"after\"\n";
    let (out, e) = walker_run(src, &[]);
    assert!(e.is_none(), "{:?}", e.map(|e| e.message));
    assert_eq!(out, "a<b<1>>cE2d<E3>e<4><6>E5\nafter\n");
}

// ----- tries, a finally and callbacks across frames -----------------------------------------

/// `pull g(n) { try { cough "boom" } finally { exhale "gf" } }`.
fn raises_through_its_own_finally() -> BcFunction {
    let r = RESERVED_U32;
    let mut g = Asm::default();
    g.try_enter(0)
        .label("s")
        .loadk(1, Constant::Str("boom".into()))
        .op(Op::THROW, 1, 0, 0);
    g.try_leave().label("e").jump(Op::JMP, 0, "end");
    g.label("fin").exhale_str(1, "gf").try_leave();
    g.label("end").op(Op::LOADNULL, 1, 0, 0).i(ret(1));
    g.handler("s", "e", "fin", r, Some("fin"));
    g.finish("g", 1, 2)
}

#[test]
fn a_callees_try_passes_its_error_to_the_callers_catch_each_turn() {
    let src = "pull g(n) {\n  try {\n    cough \"boom\"\n  } finally {\n    exhale \"gf\"\n  }\n}\nroll i = 0\nwhile i < 2 {\n  i = i + 1\n  try {\n    g(i)\n  } ashtray e {\n    exhale e.message\n  }\n}\nexhale \"end\"\n";
    let mut a = Asm::default();
    a.children.push(raises_through_its_own_finally());
    a.i(Instr::abx(Op::CLOSURE, 0, 0))
        .i(Instr::asbx(Op::LOADINT, 1, 0))
        .i(steps(1, 0));
    a.label("top")
        .i(Instr::asbx(Op::LOADINT, 2, 2))
        .op(Op::LT, 3, 1, 2);
    a.jump(Op::TESTN, 3, "out").i(steps(1, 1)).addk(1, 1, 1);
    a.try_enter(0).label("s");
    a.op(Op::MOV, 3, 0, 0)
        .op(Op::MOV, 4, 1, 0)
        .op(Op::CALL, 3, 1, 0);
    a.try_leave().label("e").jump(Op::JMP, 0, "cont");
    a.label("catch").getfield(3, 2, "message");
    a.op(Op::EXHALE, 3, 1, 0)
        .try_leave()
        .jump(Op::JMP, 0, "cont");
    a.label("cont").jump(Op::LOOP, 0, "top");
    a.label("out").i(steps(0, 0)).exhale_str(2, "end");
    a.op(Op::LOADNULL, 2, 0, 0).i(ret(2));
    a.handler("s", "e", "catch", 2, None);
    assert_eq!(
        agree(src, &module(a.finish("", 0, 5))),
        "gf\nboom\ngf\nboom\nend\n"
    );
}

#[test]
fn a_call_in_a_finally_leaves_the_pending_error_to_the_caller() {
    let src = "pull h() {\n  snuff 7\n}\npull g(f) {\n  try {\n    cough \"x\"\n  } finally {\n    exhale f()\n  }\n}\ntry {\n  g(h)\n} ashtray e {\n  exhale e.message\n}\nexhale \"end\"\n";
    let r = RESERVED_U32;
    let h = child_fn("h", 0, 1, vec![Instr::asbx(Op::LOADINT, 0, 7), ret(0)]);
    let mut g = Asm::default();
    g.try_enter(0)
        .label("s")
        .loadk(1, Constant::Str("x".into()))
        .op(Op::THROW, 1, 0, 0);
    g.try_leave().label("e").jump(Op::JMP, 0, "end");
    g.label("fin")
        .op(Op::MOV, 1, 0, 0)
        .op(Op::CALL, 1, 0, 0)
        .op(Op::EXHALE, 1, 1, 0)
        .try_leave();
    g.label("end").op(Op::LOADNULL, 1, 0, 0).i(ret(1));
    g.handler("s", "e", "fin", r, Some("fin"));
    let g = g.finish("g", 1, 3);
    let mut a = Asm {
        children: vec![h, g],
        ..Default::default()
    };
    a.i(Instr::abx(Op::CLOSURE, 0, 0))
        .i(Instr::abx(Op::CLOSURE, 1, 1));
    a.try_enter(0).label("s");
    a.op(Op::MOV, 2, 1, 0)
        .op(Op::MOV, 3, 0, 0)
        .op(Op::CALL, 2, 1, 0);
    a.try_leave().label("e").jump(Op::JMP, 0, "after");
    a.label("catch").getfield(3, 2, "message");
    a.op(Op::EXHALE, 3, 1, 0).try_leave();
    a.label("after").exhale_str(2, "end");
    a.op(Op::LOADNULL, 2, 0, 0).i(ret(2));
    a.handler("s", "e", "catch", 2, None);
    assert_eq!(agree(src, &module(a.finish("", 0, 4))), "7\nx\nend\n");
}

/// `pack(x) => 10 / x`.
fn ten_over() -> BcFunction {
    let mut l = child_fn(
        "",
        1,
        2,
        vec![
            Instr::asbx(Op::LOADINT, 1, 10),
            abc(Op::DIV, 1, 1, 0),
            ret(1),
        ],
    );
    l.kind = FuncKind::Lambda;
    l
}

/// `R(at) = [[xs[0]], [xs[1]], ..]` (nested) or `[xs[0], xs[1], ..]`.
fn list_of(a: &mut Asm, at: u8, xs: &[i16], nested: bool) {
    a.op(Op::NEWLIST, at, xs.len() as u8, 0);
    for &x in xs {
        if nested {
            a.op(Op::NEWLIST, at + 1, 1, 0)
                .i(Instr::asbx(Op::LOADINT, at + 2, x))
                .op(Op::APPENDLIST, at + 1, at + 2, 0);
        } else {
            a.i(Instr::asbx(Op::LOADINT, at + 1, x));
        }
        a.op(Op::APPENDLIST, at, at + 1, 0);
    }
}

#[test]
fn a_callback_that_raises_leaves_the_next_callbacks_clean() {
    // Flat: the callback raises, the caller catches, the next map reuses
    // the kept registers.
    let src = "roll g = pack(x) => 10 / x\ntry {\n  exhale [1, 0].map(g)\n} ashtray e {\n  exhale e.message\n}\nexhale [1, 2].map(g)\n";
    let mut a = Asm::default();
    let map = a.s("map") as u8;
    a.children.push(ten_over());
    a.i(Instr::abx(Op::CLOSURE, 0, 0));
    a.try_enter(0).label("s");
    list_of(&mut a, 1, &[1, 0], false);
    a.op(Op::MOV, 2, 0, 0)
        .op(Op::CALLM, 1, map, 1)
        .op(Op::EXHALE, 1, 1, 0);
    a.try_leave().label("e").jump(Op::JMP, 0, "after");
    a.label("catch").getfield(2, 1, "message");
    a.op(Op::EXHALE, 2, 1, 0).try_leave();
    a.label("after");
    list_of(&mut a, 1, &[1, 2], false);
    a.op(Op::MOV, 2, 0, 0)
        .op(Op::CALLM, 1, map, 1)
        .op(Op::EXHALE, 1, 1, 0);
    a.op(Op::LOADNULL, 1, 0, 0).i(ret(1));
    a.handler("s", "e", "catch", 1, None);
    let out = agree(src, &module(a.finish("", 0, 4)));
    assert_eq!(out.lines().count(), 2, "{out}");

    // Nested: a callback maps with a callback of its own, which raises.
    let src = "roll g = pack(x) => 10 / x\ntry {\n  exhale [[1], [0]].map(pack(xs) => xs.map(g))\n} ashtray e {\n  exhale e.message\n}\nexhale [[1], [2]].map(pack(xs) => xs.map(g))\n";
    let mut outer = Asm::default();
    let omap = outer.s("map") as u8;
    outer
        .op(Op::MOV, 1, 0, 0)
        .op(Op::GETUP, 2, 0, 0)
        .op(Op::CALLM, 1, omap, 1)
        .i(ret(1));
    let mut outer = outer.finish("o", 1, 3);
    outer.kind = FuncKind::Lambda;
    outer.name = String::new();
    outer.upvalues = vec![captures(UpvalKind::ParentLocal, 0)];
    let mut a = Asm::default();
    let map = a.s("map") as u8;
    a.children = vec![ten_over(), outer];
    a.i(Instr::abx(Op::CLOSURE, 0, 0))
        .i(Instr::abx(Op::CLOSURE, 1, 1));
    a.try_enter(0).label("s");
    list_of(&mut a, 2, &[1, 0], true);
    a.op(Op::MOV, 3, 1, 0)
        .op(Op::CALLM, 2, map, 1)
        .op(Op::EXHALE, 2, 1, 0);
    a.try_leave().label("e").jump(Op::JMP, 0, "after");
    a.label("catch").getfield(3, 2, "message");
    a.op(Op::EXHALE, 3, 1, 0).try_leave();
    a.label("after");
    list_of(&mut a, 2, &[1, 2], true);
    a.op(Op::MOV, 3, 1, 0)
        .op(Op::CALLM, 2, map, 1)
        .op(Op::EXHALE, 2, 1, 0);
    a.op(Op::LOADNULL, 2, 0, 0).i(ret(2));
    a.handler("s", "e", "catch", 2, None);
    let out = agree(src, &module(a.finish("", 0, 5)));
    assert_eq!(out.lines().count(), 2, "{out}");
}

#[test]
fn the_depth_limit_is_caught_by_the_try_of_the_frame_that_calls() {
    // Each level opens a try around its call: E506 is raised at the call
    // in the deepest frame and caught there, with every outer frame's try
    // still open on the machine's stack.
    let src = "pull f(g, n) {\n  try {\n    snuff g(g, n + 1)\n  } ashtray e {\n    snuff n\n  }\n}\nexhale f(f, 0)\n";
    let mut f = Asm::default();
    f.try_enter(0).label("s");
    f.op(Op::MOV, 2, 0, 0).op(Op::MOV, 3, 0, 0).addk(4, 1, 1);
    f.at(span_of(src, "g(g, n + 1)"))
        .op(Op::CALL, 2, 2, 0)
        .try_leave();
    f.label("e").i(ret(2));
    f.label("catch").try_leave().i(ret(1));
    f.handler("s", "e", "catch", 5, None);
    let f = f.finish("f", 2, 6);
    let mut a = Asm::default();
    a.children.push(f);
    a.i(Instr::abx(Op::CLOSURE, 0, 0))
        .op(Op::MOV, 1, 0, 0)
        .op(Op::MOV, 2, 0, 0)
        .i(Instr::asbx(Op::LOADINT, 3, 0));
    a.op(Op::CALL, 1, 2, 0).op(Op::EXHALE, 1, 1, 0);
    a.op(Op::LOADNULL, 1, 0, 0).i(ret(1));
    let m = module(a.finish("", 0, 4));
    let out = std::thread::Builder::new()
        .stack_size(1 << 30)
        .spawn(move || agree(src, &m))
        .expect("thread")
        .join()
        .expect("joined");
    eprintln!("caught at {out}");
    assert!(out.trim().parse::<u32>().is_ok_and(|n| n > 3000), "{out}");
}

// ----- the fast loop's own operators, writes and registers --------------------------

/// The same value: the same kind and, for a float, the same bits (so a
/// NaN equals itself and `-0.0` is not `0.0`).
fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(x), Value::Bool(y)) => x.get() == y.get(),
        (Value::Int(x), Value::Int(y)) => x == y,
        (Value::Float(x), Value::Float(y)) => x.get().to_bits() == y.get().to_bits(),
        (Value::Str(x), Value::Str(y)) => x == y,
        _ => false,
    }
}

/// The value a register holds after the fast path stores `n` there.
fn number(n: super::Num) -> Value {
    match n {
        super::Num::Int(i) => Value::Int(i),
        super::Num::Float(x) => Value::float(x),
    }
}

#[test]
fn the_fast_operators_give_binarys_value_or_leave_it_to_binary() {
    let values = [
        Value::Int(0),
        Value::Int(1),
        Value::Int(-1),
        Value::Int(7),
        Value::Int(-7),
        Value::Int(3),
        Value::Int(i64::MAX),
        Value::Int(i64::MIN),
        Value::Int(1 << 53),
        Value::float(0.0),
        Value::float(-0.0),
        Value::float(2.5),
        Value::float(-3.0),
        Value::float(f64::NAN),
        Value::float(f64::INFINITY),
        Value::float(1e300),
        Value::str("a"),
        Value::str("b"),
        Value::bool(true),
        Value::Null,
        Value::list(vec![Value::Int(1)]),
    ];
    let span = Span::default();
    let mut fast_ints = 0;
    for l in &values {
        for r in &values {
            let numbers = l.as_f64().is_some() && r.as_f64().is_some();
            for (op, fast) in [
                (BinOp::Add, num_add(l, r).map(number)),
                (BinOp::Sub, num_sub(l, r).map(number)),
                (BinOp::Mul, num_mul(l, r).map(number)),
                (BinOp::Div, num_div(l, r).map(number)),
                (BinOp::Rem, num_mod(l, r).map(number)),
                (BinOp::Eq, Some(Value::bool(cmp_eq(l, r)))),
                (BinOp::Ne, Some(Value::bool(!cmp_eq(l, r)))),
                (BinOp::Lt, cmp_lt(l, r).map(Value::bool)),
                (BinOp::Le, cmp_le(l, r).map(Value::bool)),
            ] {
                let general = binary(op, l.clone(), r.clone(), span);
                match (&fast, &general) {
                    // Here: exactly `binary`'s value.
                    (Some(v), Ok(g)) => assert!(
                        same_value(v, g),
                        "{} {op:?} {}: fast {} binary {}",
                        l.repr(),
                        r.repr(),
                        v.repr(),
                        g.repr()
                    ),
                    (Some(v), Err(e)) => panic!(
                        "{} {op:?} {}: fast {} where binary raises {}",
                        l.repr(),
                        r.repr(),
                        v.repr(),
                        e.code
                    ),
                    // Left to the general path: never a value two numbers
                    // have, other than a string `+` or `*`, which the
                    // second tier and `binary` make.
                    (None, Ok(g)) => assert!(
                        !numbers || matches!(g, Value::Str(_)),
                        "{} {op:?} {}: two numbers left to the general path ({})",
                        l.repr(),
                        r.repr(),
                        g.repr()
                    ),
                    (None, Err(_)) => {}
                }
                if fast.is_some() && matches!((l, r), (Value::Int(_), Value::Int(_))) {
                    fast_ints += 1;
                }
            }
        }
    }
    assert!(fast_ints > 500, "the int pairs run here: {fast_ints}");
}

#[test]
fn int_division_and_mixed_numbers_run_on_the_fast_path_with_binarys_values() {
    let run2 = |op, a, b| exec_with(&binop_module(op), vec![a, b]).unwrap().repr();
    assert_eq!(run2(Op::DIV, Value::Int(12), Value::Int(4)), "3");
    assert_eq!(run2(Op::DIV, Value::Int(7), Value::Int(2)), "3.5");
    assert_eq!(run2(Op::DIV, Value::float(1.0), Value::Int(4)), "0.25");
    assert_eq!(run2(Op::ADD, Value::Int(1), Value::float(0.5)), "1.5");
    assert_eq!(run2(Op::MUL, Value::float(0.5), Value::Int(3)), "1.5");
    assert_eq!(run2(Op::MOD, Value::float(7.5), Value::Int(2)), "1.5");
    assert_eq!(run2(Op::LT, Value::Int(1), Value::float(1.5)), "true");
    assert_eq!(run2(Op::LE, Value::float(2.0), Value::Int(2)), "true");
    assert_eq!(run2(Op::EQ, Value::Int(2), Value::float(2.0)), "true");
    let e = exec_with(
        &binop_module(Op::DIV),
        vec![Value::float(1.0), Value::Int(0)],
    )
    .err()
    .expect("an error");
    assert_eq!((e.code, e.message.as_str()), ("E502", "division by zero"));
    assert_eq!(at_pc(&e), Some(0));
    let e = exec_with(
        &binop_module(Op::LT),
        vec![Value::float(f64::NAN), Value::Int(1)],
    )
    .err()
    .expect("an error");
    assert_eq!(e.message, "cannot order a NaN");
}

#[test]
fn a_register_write_drops_the_old_value_only_when_it_owns_something() {
    let Value::List(list) = Value::list(vec![Value::Int(1)]) else {
        panic!("a list");
    };
    let mut slot = Value::List(List::clone(&list));
    assert_eq!(List::strong_count(&list), 2);
    overwrite(&mut slot, Value::Int(5));
    assert_eq!(List::strong_count(&list), 1, "the list held was dropped");
    assert!(matches!(slot, Value::Int(5)));
    overwrite(&mut slot, Value::List(List::clone(&list)));
    assert_eq!(List::strong_count(&list), 2);
    for old in [
        Value::Null,
        Value::bool(true),
        Value::Int(1),
        Value::float(1.0),
    ] {
        let mut slot = old;
        overwrite(&mut slot, Value::str("new"));
        assert_eq!(slot.repr(), "\"new\"");
    }
}

/// `forloop` over `0..n` adding the running value to `R(5)`, inside one
/// function of `regs` registers, the window at `R(a)`.
fn sum_loop(regs: u32, a: u8, n: i16) -> Module {
    let f = main_fn(
        regs,
        vec![
            Instr::asbx(Op::LOADINT, a, 0),
            Instr::asbx(Op::LOADINT, a + 1, n),
            Instr::asbx(Op::LOADINT, a + 2, 1),
            Instr::asbx(Op::LOADINT, 5, 0),
            Instr::asbx(Op::FORPREP, a, 3),
            Instr::abx(Op::STEPS, 1, 1),
            abc(Op::ADD, 5, 5, a),
            Instr::asbx(Op::FORLOOP, a, -3),
            ret(5),
        ],
    );
    module(f)
}

#[test]
fn the_fast_loop_reaches_the_last_registers_a_byte_names() {
    // `forloop`'s `R(A+3)` is register 256, past what a byte names.
    assert_eq!(ok(&sum_loop(257, 253, 10)), "45");
    assert_eq!(ok(&sum_loop(12, 8, 10)), "45");
    let mut i = interp();
    i.set_max_steps(7);
    let e = run(&mut i, &program(&sum_loop(257, 253, 10)))
        .err()
        .expect("an error");
    assert_eq!(e.code, "E515");
    assert_eq!(i.steps(), 8, "the step that went over is counted");
    assert_eq!(i.loop_depth, 0, "the loop depth is given back");
}

// ----- review: the fast operators over a grid of edge values -----------------------

/// A value or an error, floats by their bits: two outcomes are the same
/// only when the kind, the bits, or the code, message and span are.
fn exact_outcome(r: &Result<Value, Diagnostic>) -> String {
    match r {
        Ok(Value::Float(f)) => format!("float {:#x}", f.get().to_bits()),
        Ok(v) => format!("{} {}", v.type_name(), v.repr()),
        Err(e) => format!("{} {:?} {} {:?}", e.code, e.kind, e.message, e.span),
    }
}

fn edge_grid() -> Vec<Value> {
    let mut v: Vec<Value> = [
        0i64,
        1,
        -1,
        2,
        -2,
        3,
        -3,
        7,
        -7,
        i64::MAX,
        i64::MIN,
        i64::MIN + 1,
        i64::MAX - 1,
        1 << 53,
        (1 << 53) + 1,
        -(1 << 53) - 1,
        1 << 62,
        -(1 << 62),
        4_611_686_018_427_387_904 + 1,
    ]
    .into_iter()
    .map(Value::Int)
    .collect();
    v.extend(
        [
            0.0f64,
            -0.0,
            1.0,
            -1.0,
            0.5,
            2.5,
            -3.0,
            7.0,
            f64::NAN,
            -f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            1e300,
            -1e300,
            f64::MIN_POSITIVE,
            5e-324,
            9_007_199_254_740_992.0,
            9_007_199_254_740_994.0,
            9_223_372_036_854_775_808.0,
            -9_223_372_036_854_775_808.0,
        ]
        .into_iter()
        .map(Value::float),
    );
    v.extend([
        Value::Null,
        Value::bool(true),
        Value::bool(false),
        Value::str(""),
        Value::str("a"),
        Value::str("b"),
        Value::list(vec![Value::Int(1)]),
        Value::map(IndexMap::new()),
    ]);
    v
}

fn as_constant(v: &Value) -> Option<Constant> {
    match v {
        Value::Bool(b) => Some(Constant::Bool(b.get())),
        Value::Int(i) => Some(Constant::Int(*i)),
        Value::Float(f) => Some(Constant::Float(f.get())),
        Value::Str(s) => Some(Constant::Str(s.to_string())),
        _ => None,
    }
}

#[test]
fn every_fast_operator_form_equals_binary_bit_for_bit_over_an_edge_grid() {
    let span = Span::new(0, 3, 1, 2); // the line row of pc 0
    let grid = edge_grid();
    let mut compared = 0u32;
    let mut failures = Vec::new();
    let binops = [
        (Op::ADD, Op::ADDK, BinOp::Add),
        (Op::SUB, Op::SUBK, BinOp::Sub),
        (Op::MUL, Op::MULK, BinOp::Mul),
        (Op::DIV, Op::DIVK, BinOp::Div),
        (Op::MOD, Op::MODK, BinOp::Rem),
        (Op::EQ, Op::EQK, BinOp::Eq),
        (Op::LT, Op::LTK, BinOp::Lt),
        (Op::LE, Op::LEK, BinOp::Le),
    ];
    for (op, kop, bin) in binops {
        let m = binop_module(op);
        for l in &grid {
            for r in &grid {
                let vm = exact_outcome(&exec_with(&m, vec![l.clone(), r.clone()]));
                let shared = exact_outcome(&binary(bin, l.clone(), r.clone(), span));
                if vm != shared {
                    failures.push(format!(
                        "{op} {} {}: vm {vm} binary {shared}",
                        l.repr(),
                        r.repr()
                    ));
                }
                compared += 1;
                if let Some(k) = as_constant(r) {
                    let mk = binopk_module(kop, k);
                    let vm = exact_outcome(&exec_with(&mk, vec![l.clone()]));
                    if vm != shared {
                        failures.push(format!(
                            "{kop} {} {}: vm {vm} binary {shared}",
                            l.repr(),
                            r.repr()
                        ));
                    }
                    compared += 1;
                }
            }
        }
    }
    for (op, bin) in [
        (Op::EQJ, BinOp::Eq),
        (Op::NEJ, BinOp::Ne),
        (Op::LTJ, BinOp::Lt),
        (Op::LEJ, BinOp::Le),
    ] {
        let m = jump_module(abc(op, 0, 1, 2));
        for l in &grid {
            for r in &grid {
                let vm = exact_outcome(&exec_with(&m, vec![l.clone(), r.clone()]));
                let shared = exact_outcome(
                    &binary(bin, l.clone(), r.clone(), span)
                        .map(|v| Value::Int(i64::from(v.truthy()))),
                );
                if vm != shared {
                    failures.push(format!(
                        "{op} {} {}: vm {vm} binary {shared}",
                        l.repr(),
                        r.repr()
                    ));
                }
                compared += 1;
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {compared}:\n{}",
        failures.len(),
        failures.join("\n")
    );
    assert!(compared > 30_000, "{compared}");
}

/// One instruction on the fast path, on a `Window` and on the checked
/// slice: the same answer and the same registers after it.
#[test]
fn the_window_and_the_checked_slice_run_every_fast_operator_alike() {
    let grid = edge_grid();
    let ops = [
        Op::ADD,
        Op::SUB,
        Op::MUL,
        Op::DIV,
        Op::MOD,
        Op::EQ,
        Op::LT,
        Op::LE,
        Op::MOV,
        Op::NOT,
        Op::GETINDEX,
    ];
    let mut compared = 0u32;
    for op in ops {
        let prog = program(&binop_module(op));
        prog.ready(0, Span::default()).expect("ready");
        let proto = prog.funcs.get(0).expect("loaded");
        let d = proto.code[0].expect("an instruction");
        for l in &grid {
            for r in &grid {
                let mut w: Box<Window> = Box::new(std::array::from_fn(|_| Value::Null));
                let mut s = vec![Value::Null; 3];
                for regs in [&mut w[..3], &mut s[..]] {
                    regs[0] = l.clone();
                    regs[1] = r.clone();
                }
                let mut i1 = interp();
                let mut i2 = interp();
                let mut f1 = Frame::new(0, 0, 0, NO_UPVALUES, 0, 0);
                let mut f2 = Frame::new(0, 0, 0, NO_UPVALUES, 0, 0);
                let a = fast_one(&mut *w, &mut i1, &mut f1, proto, &d, &[]);
                let b = fast_one(&mut s[..], &mut i2, &mut f2, proto, &d, &[]);
                let show = |x: &Option<Result<usize, Fault>>| match x {
                    None => "none".to_string(),
                    Some(Ok(n)) => format!("next {n}"),
                    Some(Err(e)) => format!("err {}", e.message),
                };
                assert_eq!(show(&a), show(&b), "{op} {} {}", l.repr(), r.repr());
                assert_eq!(
                    exact_outcome(&Ok(w[2].clone())),
                    exact_outcome(&Ok(s[2].clone())),
                    "{op} {} {}",
                    l.repr(),
                    r.repr()
                );
                compared += 1;
            }
        }
    }
    assert!(compared > 5_000, "{compared}");
}

// ----- `iterprep`/`iternext` on the fast path ---------------------------------------

/// A one-instruction harness: builds a module whose function 0 has `first`
/// at pc 0 and a trailing `ret` (plus whatever else `rest` names for
/// verification), returns the program and the `DecodedInstr` at pc 0.
fn fast_instr(regs: u32, first: Instr, rest: Vec<Instr>) -> (Rc<Program>, DecodedInstr) {
    let mut code = vec![first];
    code.extend(rest);
    let mut f = main_fn(regs, code);
    f.arity = 0;
    let prog = program(&module(f));
    prog.ready(0, Span::default()).expect("ready");
    let proto = prog.funcs.get(0).expect("loaded");
    let d = proto.code[0].expect("an instruction");
    (prog, d)
}

/// The fast `ITERPREP` arm on a list source, in a loop that has a copy: `R(A+1)`
/// carries the snapshot (a fresh list, not the source's `Rc`) and `R(A+2)` is
/// `Value::Int(0)`. Window and checked slice give the same answer.
#[test]
fn fast_iterprep_on_a_list_writes_the_snapshot_and_the_index() {
    let items = vec![Value::Int(1), Value::str("é"), Value::Int(3)];
    let src = Value::list(items.clone());
    let src_rc = match &src {
        Value::List(l) => List::clone(l),
        _ => unreachable!(),
    };
    let (prog, d) = fast_instr(
        5,
        abc(Op::ITERPREP, 0, 0, 0),
        vec![
            Instr::asbx(Op::ITERNEXT, 0, 2), // pc 1 -> pc 4
            steps(0, 1),                     // pc 2 (charges the loop's cycle)
            Instr::asbx(Op::LOOP, 0, -3),    // pc 3 -> pc 1
            ret(0),                          // pc 4
        ],
    );
    let proto = prog.funcs.get(0).expect("loaded");
    proto.hints[0].set(super::walks::COPIES);
    let want_items: Vec<String> = items.iter().map(|v| v.repr()).collect();
    let check = |r1: &Value, r2: &Value, where_: &str, is_fresh: bool| {
        let Value::List(snapshot) = r1 else {
            panic!("{where_}: R(1) {}", r1.repr());
        };
        let got: Vec<String> = snapshot.borrow().iter().map(|v| v.repr()).collect();
        assert_eq!(got, want_items, "{where_}");
        if is_fresh {
            assert!(!List::ptr_eq(snapshot, &src_rc), "{where_}: a fresh list");
        }
        assert_eq!(r2.repr(), "0", "{where_}: R(2)");
    };
    // Window.
    let mut w: Box<Window> = Box::new(std::array::from_fn(|_| Value::Null));
    w[0] = src.clone();
    let mut i = interp();
    let mut f = Frame::new(0, 0, 0, NO_UPVALUES, 0, 0);
    let out = fast_one(&mut *w, &mut i, &mut f, proto, &d, &[]);
    assert!(matches!(out, Some(Ok(1))), "went on: {out:?}");
    check(&w[1], &w[2], "window", true);
    // Checked slice.
    let mut s = vec![Value::Null; 5];
    s[0] = src.clone();
    let mut i = interp();
    let mut f = Frame::new(0, 0, 0, NO_UPVALUES, 0, 0);
    let out = fast_one(&mut s[..], &mut i, &mut f, proto, &d, &[]);
    assert!(matches!(out, Some(Ok(1))), "went on: {out:?}");
    check(&s[1], &s[2], "slice", true);
}

/// The fast `ITERPREP` arm falls through for anything a loop cannot
/// walk. (A map's keys and a string's characters are the tier's:
/// `tests/loops.rs`.)
#[test]
fn fast_iterprep_leaves_other_kinds_alone() {
    let (prog, d) = fast_instr(
        5,
        abc(Op::ITERPREP, 0, 0, 0),
        vec![
            Instr::asbx(Op::ITERNEXT, 0, 2),
            steps(0, 1),
            Instr::asbx(Op::LOOP, 0, -3),
            ret(0),
        ],
    );
    let proto = prog.funcs.get(0).expect("loaded");
    let left_alone = [
        Value::Int(3),
        Value::Null,
        Value::bool(true),
        Value::float(1.5),
    ];
    for src in left_alone {
        let mut w: Box<Window> = Box::new(std::array::from_fn(|_| Value::Null));
        w[0] = src.clone();
        let (r1_before, r2_before) = (w[1].repr(), w[2].repr());
        let mut i = interp();
        let mut f = Frame::new(0, 0, 0, NO_UPVALUES, 0, 0);
        // The fast arm falls through (`fast_one`'s second tier has
        // nothing for `iterprep` either, so it returns `None`).
        let out = fast_one(&mut *w, &mut i, &mut f, proto, &d, &[]);
        assert!(out.is_none(), "{}", src.repr());
        assert_eq!(w[1].repr(), r1_before, "R(1) unchanged for {}", src.repr());
        assert_eq!(w[2].repr(), r2_before, "R(2) unchanged for {}", src.repr());
    }
}

/// The fast `ITERNEXT` arm with a window `iterprep` left: the item in
/// `R(A+3)`, the index in `R(A+2)` moved on, the list's `Rc` not cloned.
#[test]
fn fast_iternext_steps_through_and_ends() {
    // `iternext A=0, sBx=2`: jump target = pc 0 + 1 + 2 = pc 3.
    // The cycle pc 0 -> pc 1 -> pc 2 -> pc 0 is charged by `steps` at pc 1.
    let (prog, d) = fast_instr(
        5,
        Instr::asbx(Op::ITERNEXT, 0, 2),
        vec![
            steps(0, 1),                  // pc 1
            Instr::asbx(Op::LOOP, 0, -3), // pc 2 -> pc 0
            ret(0),                       // pc 3 (the jump target)
        ],
    );
    let proto = prog.funcs.get(0).expect("loaded");
    let items = vec![Value::str("a"), Value::str("b")];
    let list = Value::list(items.clone());
    let list_rc = match &list {
        Value::List(l) => l.clone(),
        _ => unreachable!(),
    };
    let mut w: Box<Window> = Box::new(std::array::from_fn(|_| Value::Null));
    w[1] = list; // moves the one handle in (avoids an extra Rc bump here).
    w[2] = Value::Int(0);
    w[3] = Value::str("stale"); // owns memory: must be dropped on a write.
                                // Two references at this point: `list_rc` and `R(1)`. If the arm
                                // cloned the list's `Rc` even for a moment, this would read as 3
                                // during one `fast_one` call; after it, the test still catches a
                                // leak (the final count is checked at the end too).
    let starting_count = List::strong_count(&list_rc);
    assert_eq!(starting_count, 2, "sanity: two handles at the start");
    let mut i = interp();
    let mut f = Frame::new(0, 0, 0, NO_UPVALUES, 0, 0);
    // Turn 1: item `"a"` lands in R(3), R(2) = 1.
    let out = fast_one(&mut *w, &mut i, &mut f, proto, &d, &[]);
    assert!(matches!(out, Some(Ok(1))), "went on to pc 1");
    assert_eq!(w[2].repr(), "1");
    assert_eq!(w[3].repr(), "\"a\"");
    // The list's `Rc` was not cloned in the arm.
    assert_eq!(
        List::strong_count(&list_rc),
        starting_count,
        "R(1) still holds the only extra reference"
    );
    // Turn 2.
    let out = fast_one(&mut *w, &mut i, &mut f, proto, &d, &[]);
    assert!(matches!(out, Some(Ok(1))));
    assert_eq!(w[2].repr(), "2");
    assert_eq!(w[3].repr(), "\"b\"");
    // Turn 3: end of list, jumps to pc 3, R(2) and R(3) are left as they were.
    let out = fast_one(&mut *w, &mut i, &mut f, proto, &d, &[]);
    assert!(matches!(out, Some(Ok(3))), "jumped: got {out:?}");
    assert_eq!(w[2].repr(), "2");
    assert_eq!(w[3].repr(), "\"b\"");
}

/// The fast `ITERNEXT` arm falls through when the window does not hold
/// `iterprep`'s state (a map in `R(A+1)`, a non-int in `R(A+2)`, a
/// negative int). A negative index becomes an end-of-loop jump.
#[test]
fn fast_iternext_bad_window_falls_through_or_jumps() {
    let (prog, d) = fast_instr(
        5,
        Instr::asbx(Op::ITERNEXT, 0, 2),
        vec![steps(0, 1), Instr::asbx(Op::LOOP, 0, -3), ret(0)],
    );
    let proto = prog.funcs.get(0).expect("loaded");
    // R(1) is not a list.
    let mut w: Box<Window> = Box::new(std::array::from_fn(|_| Value::Null));
    w[1] = Value::Int(5);
    w[2] = Value::Int(0);
    let mut i = interp();
    let mut f = Frame::new(0, 0, 0, NO_UPVALUES, 0, 0);
    let out = fast_one(&mut *w, &mut i, &mut f, proto, &d, &[]);
    assert!(out.is_none(), "not a list: {out:?}");
    // R(2) is not an int.
    let mut w: Box<Window> = Box::new(std::array::from_fn(|_| Value::Null));
    w[1] = Value::list(vec![Value::Int(1)]);
    w[2] = Value::str("nope");
    let out = fast_one(&mut *w, &mut i, &mut f, proto, &d, &[]);
    assert!(out.is_none(), "not an int: {out:?}");
    // R(2) < 0: the fast arm jumps as the general path does.
    let mut w: Box<Window> = Box::new(std::array::from_fn(|_| Value::Null));
    w[1] = Value::list(vec![Value::Int(1)]);
    w[2] = Value::Int(-1);
    let out = fast_one(&mut *w, &mut i, &mut f, proto, &d, &[]);
    assert!(matches!(out, Some(Ok(3))), "jumped: {out:?}");
}

/// A list of values that own memory: the old loop variable (a string in
/// `R(A+3)`) is dropped when the next item is written to it, with no
/// extra reference to either value kept anywhere.
#[test]
fn fast_iternext_drops_the_old_loop_variable() {
    let (prog, d) = fast_instr(
        5,
        Instr::asbx(Op::ITERNEXT, 0, 2),
        vec![steps(0, 1), Instr::asbx(Op::LOOP, 0, -3), ret(0)],
    );
    let proto = prog.funcs.get(0).expect("loaded");
    // Two items that own memory; each will be in R(3) in turn. The
    // list is built by moving the values in, so after setup only
    // `a_rc`/`b_rc` and the list itself hold their `Rc`s (count 2).
    let a = Value::str("owns-memory-a");
    let b = Value::str("owns-memory-b");
    let a_rc = match &a {
        Value::Str(s) => Text::clone(s),
        _ => unreachable!(),
    };
    let b_rc = match &b {
        Value::Str(s) => Text::clone(s),
        _ => unreachable!(),
    };
    let list = Value::list(vec![a, b]);
    let mut w: Box<Window> = Box::new(std::array::from_fn(|_| Value::Null));
    w[1] = list;
    w[2] = Value::Int(0);
    w[3] = Value::Null;
    let start_a = Text::count(&a_rc);
    let start_b = Text::count(&b_rc);
    assert_eq!((start_a, start_b), (2, 2), "sanity: list + rc handle");
    let mut i = interp();
    let mut f = Frame::new(0, 0, 0, NO_UPVALUES, 0, 0);
    // Turn 1: R(3) = a. `a_rc` has one more ref (the window's R(3)).
    let out = fast_one(&mut *w, &mut i, &mut f, proto, &d, &[]);
    assert!(matches!(out, Some(Ok(1))));
    assert_eq!(Text::count(&a_rc), start_a + 1);
    assert_eq!(Text::count(&b_rc), start_b);
    // Turn 2: R(3) = b. `a`'s extra ref is dropped, `b` gains one.
    let out = fast_one(&mut *w, &mut i, &mut f, proto, &d, &[]);
    assert!(matches!(out, Some(Ok(1))));
    assert_eq!(
        Text::count(&a_rc),
        start_a,
        "`a` dropped from R(3) on the new write"
    );
    assert_eq!(Text::count(&b_rc), start_b + 1);
    drop(w);
    // After dropping the window, R(1)'s list and the item in R(3) are
    // gone, so both are back to the handle this test still holds.
    assert_eq!(Text::count(&a_rc), 1);
    assert_eq!(Text::count(&b_rc), 1);
}

/// `CIG_VM_STATS` counts each instruction a run executes once: two wide
/// instructions the fast loop runs, one it leaves to the general path,
/// and the return.
#[cfg(feature = "bench-stats")]
#[test]
#[ignore = "the switch is read once for the process: run alone, by exact name"]
fn vm_stats_count_each_executed_instruction_once() {
    std::env::set_var("CIG_VM_STATS", "1");
    let err = Buf::default();
    let mut i = interp();
    i.err = Box::new(err.clone());
    let f = main_fn(
        260,
        vec![
            wide_prefix(1, 0),
            Instr::asbx(Op::LOADINT, 2, 4), // R(258) = 4
            wide_prefix(0, 0x0001),
            abc(Op::MOV, 0, 2, 0), // R(0) = R(258)
            abc(Op::NEG, 1, 0, 0),
            ret(1),
        ],
    );
    run_script(&mut i, &program(&module(f))).expect("runs");
    let text = err.text();
    let count = |name: &str| {
        text.lines()
            .find_map(|l| {
                let mut w = l.split_whitespace();
                (w.next() == Some(name)).then(|| w.next().and_then(|c| c.parse::<u64>().ok()))
            })
            .flatten()
            .unwrap_or(0)
    };
    let got = ["loadint", "mov", "neg", "ret"].map(|n| (n, count(n)));
    assert_eq!(
        got,
        [("loadint", 1), ("mov", 1), ("neg", 1), ("ret", 1)],
        "{text}"
    );
}

/// Under an allocation ceiling too low for the window, the fast loop runs
/// on the checked registers and the run ends as it does with the window;
/// a frame over the ceiling is still refused at its entry with `E514`.
#[test]
#[ignore = "sets the process's allocation ceiling: run alone, by exact name"]
fn a_ceiling_below_the_window_runs_the_checked_registers_alike() {
    let size = crate::value::COUNTED as usize;
    std::env::set_var("CIG_MAX_ALLOC", (100 * size).to_string());
    assert_eq!(
        crate::value::max_alloc(),
        100 * size,
        "set before first use"
    );
    assert_eq!(ok(&sum_loop(12, 8, 10)), "45");
    let mut i = interp();
    i.set_max_steps(7);
    let e = run(&mut i, &program(&sum_loop(12, 8, 10)))
        .err()
        .expect("an error");
    assert_eq!((e.code, i.steps(), i.loop_depth), ("E515", 8, 0));
    let e = err(&sum_loop(257, 253, 10));
    assert_eq!(e.code, "E514", "{}", e.message);
}

// ----- feedback: what a recording writes (decision 0003) -----

/// `src` as the lowering makes it, opened.
fn script_program(src: &str) -> Rc<Program> {
    let ast = crate::syntax::parse(src).expect("parses");
    let bytes = match crate::lower::module_bytes(&ast, "t.cig") {
        Ok(b) => b,
        Err(_) => panic!("{src}: does not lower"),
    };
    match super::open(bytes) {
        Ok(p) => p,
        Err(e) => panic!("{src}: does not open: {}", e.message),
    }
}

/// An error of an expression inside a text says where that expression is in the
/// file, by its byte offsets too, on either engine: a program that was lowered
/// from another file looks its places up by them (`crate::written`).
#[test]
fn an_error_inside_a_text_has_its_place_in_the_file() {
    let src = "stick a = [1]\npull f(xs) {\n  stick n = 7\n  snuff \"é ${n} \" + \"${\"in ${xs[n]}\"}\"\n}\nexhale f(a)\n";
    let walked = walker_run(src, &[]).1.expect("E504");
    let run = run(&mut interp(), &script_program(src));
    let run = run.err().expect("E504");
    for (engine, error) in [("walked", walked), ("run", run)] {
        assert_eq!(error.code, "E504", "{engine}");
        let place = error.span.expect("a place");
        assert_eq!(&src[place.start..place.end], "xs[n]", "{engine}");
        assert_eq!(place.line, 4, "{engine}");
    }
}

/// The index of the function `name` names, found by its label.
fn func_named(p: &Program, name: &str) -> usize {
    let pull = format!("<pull {name}>");
    p.heads
        .iter()
        .position(|h| h.label.as_deref().is_some_and(|l| l == name || l == pull))
        .unwrap_or_else(|| panic!("no function is named {name}"))
}

/// What a recording saw at each instruction of `proto` whose opcode is one
/// of `ops`, by ascending pc.
fn seen_at(proto: &Proto, ops: &[Op]) -> Vec<Seen> {
    let record = proto.recorded().expect("the function has a record");
    proto
        .code
        .iter()
        .flatten()
        .filter(|d| ops.contains(&d.op))
        .map(|d| record.at(d.pc as usize))
        .collect()
}

/// An operand site that saw a float on either side.
fn saw_float(seen: &Seen) -> bool {
    match seen {
        Seen::Operands { left, right, .. } => {
            TagSet::FLOAT.within(*left) || TagSet::FLOAT.within(*right)
        }
        _ => false,
    }
}

/// Every site of `proto`'s record.
fn sites_of(proto: &Proto) -> Vec<Seen> {
    let record = proto.recorded().expect("the function has a record");
    record.sites().map(|(_, seen)| seen).collect()
}

/// The names a script's top level returned.
fn names_of(r: Result<Value, Diagnostic>) -> IndexMap<String, Value> {
    match r {
        Ok(Value::Map(names)) => names.borrow().copied().into_inner(),
        Ok(v) => panic!("the top level returned {}", v.type_name()),
        Err(e) => panic!("did not run: {} {}", e.code, e.message),
    }
}

/// How many recordings the run on `i` started.
fn made(i: &Interp) -> u32 {
    i.recordings.as_deref().map_or(0, Recordings::made)
}

const S1: &str = "pull get(m) {\n  snuff m.y\n}\npull add(a, b) {\n  snuff a + b\n}\nroll a = {x: 0, y: 0}\nroll xs = [1, 2, 3]\nroll t = 0\nfor i in 0..4 {\n  t += get({x: i, y: i * 2})\n}\nroll u = add(1, 2)\nroll v = add(1.5, 2.5)\nroll w = xs[1]\nxs.push(4)\n";
const S2: &str = "pull mixed(a, b) {\n  snuff a + b\n}\npull alike(a, b) {\n  snuff a + b\n}\nroll p = mixed(1, 2.5)\nroll q = alike(1, 2)\nroll r = alike(1.5, 2.5)\n";
const S3: &str = "pull get(m) {\n  snuff m.x\n}\nroll a = {x: 1, y: 2}\nroll b = {y: 3, x: 4}\nroll c = {z: 0, x: 5, y: 6}\nroll d = json.parse(\"{\\\"q\\\": 0, \\\"x\\\": 7}\")\nroll t = ";
const S4: &str = "pull never(a) {\n  snuff a + 1\n}\npull once(a) {\n  if a > 100 {\n    snuff a * 2\n  }\n  snuff a + 1\n}\nroll r = once(1)\n";
const S5: &str = "pull inc(n) {\n  snuff n + 1\n}\nroll t = 0\nfor i in 0..200 {\n  t = inc(t)\n}\nroll z = t + 0.5\n";

const S7: &str = "roll xs = [1, 2, 3]\nstick ys = xs.map(pack(x) => x + 1)\n";
const S8: &str = "roll n = 0\nfor i in 0..5 {\n  try {\n    cough \"x\"\n  } ashtray {\n    n += 1\n  }\n}\nroll z = n + 0.5\n";
/// `n` is written after the closure has it: it lies in a cell, and `n + 1`
/// reads it there.
const S9: &str = "pull counter(start) {\n  roll n = start\n  stick now = pack() => n\n  n = n + 1\n  snuff now\n}\nroll f = counter(1)\nroll g = counter(2.5)\n";
const S10: &str = "pull deep(n) {\n  if n == 0 {\n    cough \"down\"\n  }\n  snuff deep(n - 1)\n}\nroll r = deep(5)\n";

const INT_FLOAT: TagSet = TagSet::INT.join(TagSet::FLOAT);

/// The recordings one run of `m`'s top level with `args` started, and
/// whether function 0 has a record after it.
fn made_by(p: &Rc<Program>, args: Vec<Value>) -> (u32, bool) {
    let mut i = interp();
    let r = run_function(&mut i, p, 0, args);
    assert!(r.is_ok());
    let has = p.funcs.get(0).is_some_and(|f| f.recorded().is_some());
    (made(&i), has)
}

#[test]
fn a_driven_run_in_a_recording_style_leaves_a_record() {
    // What keeps the recording styles from passing with nothing recorded:
    // what each style made of a counted loop of four turns.
    let m = for_module(1);
    let args = || vec![Value::Int(0), Value::Int(4)];
    let got = driven(&m, |p| {
        let plan = feedback::TEST.with(std::cell::Cell::get);
        (plan.is_some(), made_by(p, args()))
    });
    assert_eq!(got.len(), styles().count());
    for (style, (planned, (made, has))) in styles().zip(got) {
        let (name, turn, _, plan, _) = style;
        assert_eq!(planned, plan.is_some(), "{name}");
        if plan.is_none() {
            // No plan: no recording and no record.
            assert_eq!((made, has), (0, false), "{name}");
        } else if turn != Turn::Whole {
            // The body hands back after every instruction, so the driver
            // reaches its general path, and the hook, at each one the fast
            // loop does not take.
            assert!(made >= 1 && has, "{name}: made {made}");
        } else {
            // The body carries the whole function: the driver reaches its
            // general path at floor 0 only where the body hands an
            // instruction back, which here is the function's return. These
            // two styles record little, and for many scripts nothing; what
            // they hold is that a recording started where a body handed
            // back changes nothing a script can see.
            assert_eq!((made, has), (1, true), "{name}");
        }
    }
    // Bare: short recordings on the plain machine, and one of the whole
    // run on the run's own starter.
    let (short, has) = recorded(TestPlan::SHORT, || made_by(&program(&m), args()));
    assert!(short >= 1 && has, "short recordings: made {short}");
    let whole = recorded(TestPlan::WHOLE, || made_by(&program(&m), args()));
    assert_eq!(whole, (1, true), "a recording of the whole run");
}

/// What `src` prints and the recordings its run started: bare under `plan`,
/// or with the tests' bodies in `style`.
fn made_in(src: &str, style: Option<Style>, plan: Option<TestPlan>) -> (String, u32) {
    let go = || {
        let p = script_program(src);
        if style.is_some() {
            super::stack_starts_here(2 << 20);
            p.attach_test_bodies_for_every_pc();
        }
        let buf = Buf::default();
        let mut i = interp();
        i.out = Box::new(buf.clone());
        let e = run_script(&mut i, &p).err();
        assert!(e.is_none(), "{src}: {:?}", e.map(|d| d.message));
        (buf.text(), made(&i))
    };
    match (style, plan) {
        (Some(style), _) => in_style(style, go),
        (None, Some(plan)) => recorded(plan, go),
        (None, None) => go(),
    }
}

#[test]
fn a_recording_that_outlives_its_machine_does_not_stop_the_next() {
    // One recording a function, two steps each, asked wherever a driver
    // can. The lambda's is started in the machine `map` runs it on, which
    // ends before two steps of the run have passed: whoever looks next
    // closes it, and `g`, called after, still gets its own.
    let src = "pull g() {\n  exhale \"g\"\n  snuff 1\n}\nexhale \"a\"\nroll p = 1\nroll q = 2\nroll u = 3\nroll xs = [1, 2, 3]\nstick ys = xs.map(pack(x) => x + 1)\nroll t = 0\nfor i in 0..10 {\n  t = t + i\n}\nexhale t\nroll r = g()\nexhale r\n";
    let plan = TestPlan {
        w: 2,
        most: u32::MAX,
        every: true,
        again: false,
    };
    let p = script_program(src);
    let mut i = interp();
    let r = recorded(plan, || run(&mut i, &p));
    assert!(r.is_ok());
    let started = |f: usize| {
        p.funcs
            .get(f)
            .and_then(Proto::recorded)
            .is_some_and(feedback::Record::started)
    };
    assert!(started(0), "the top level");
    assert!(started(func_named(&p, "g")), "g, called after the callback");
    // The top level, the lambda and `g`.
    assert_eq!(made(&i), 3);
    assert!(!i.recordings.as_deref().is_some_and(Recordings::live));
}

#[test]
fn a_callback_does_not_quiet_the_recordings_after_it() {
    // Fifty statements the fast loop does not take, each a place a driver
    // can start a recording, after a builtin called a lambda back.
    let tail = "roll t = 0\nfor i in 0..50 {\n  t = t + i\n  exhale t\n}\n";
    let with = format!("roll xs = [1, 2, 3]\nstick ys = xs.map(pack(x) => x + 1)\n{tail}");
    // The same instructions, and a lambda nothing calls.
    let without = format!("roll xs = []\nstick ys = xs.map(pack(x) => x + 1)\n{tail}");
    let (want, none) = made_in(&with, None, None);
    assert_eq!(none, 0);
    let mut ways: Vec<(&str, Option<Style>, Option<TestPlan>)> =
        vec![("bare, short recordings", None, Some(TestPlan::SHORT))];
    for style in STYLES {
        let (name, turn, _, plan, _) = style;
        if plan.is_some() && turn != Turn::Whole {
            ways.push((name, Some(style), None));
        }
    }
    assert_eq!(ways.len(), 3);
    for (name, style, plan) in ways {
        let (out, after_none) = made_in(&without, style, plan);
        assert_eq!(out, want, "{name}");
        let (out, after_one) = made_in(&with, style, plan);
        assert_eq!(out, want, "{name}");
        assert!(after_none >= 50, "{name}: made {after_none}");
        assert!(
            after_one >= after_none,
            "{name}: {after_one} with a callback, {after_none} without"
        );
    }
}

#[test]
fn a_recording_writes_what_each_kind_of_site_saw() {
    let p = script_program(S1);
    let mut i = interp();
    let names = names_of(recorded(TestPlan::WHOLE, || run(&mut i, &p)));
    let shape = shape_of(&names, "a");
    assert_ne!(shape, crate::shape::NONE);
    let (get_i, add_i) = (func_named(&p, "get"), func_named(&p, "add"));
    let add = p.funcs.get(add_i).expect("add ran");
    assert_eq!(
        seen_at(add, &[Op::ADD]),
        vec![Seen::Operands {
            left: INT_FLOAT,
            right: INT_FLOAT,
            lists: Lists::NONE,
        }]
    );
    let get = p.funcs.get(get_i).expect("get ran");
    assert_eq!(
        seen_at(get, &[Op::GETFIELD]),
        vec![Seen::Field {
            shapes: [shape, 0],
            more: false
        }]
    );
    let top = p.funcs.get(0).expect("the top level ran");
    // Both pulls need no closure: the top level calls them by index, and
    // a `callf`'s site holds its callee as a `call`'s does.
    assert!(seen_at(top, &[Op::CALL]).is_empty());
    let calls = seen_at(top, &[Op::CALLF]);
    let callees: Vec<u32> = calls
        .iter()
        .map(|seen| match seen {
            Seen::Call {
                callees: [callee, feedback::NO_CALLEE, ..],
                more: false,
            } => u32::from(*callee),
            other => panic!("a call site holds {other:?}"),
        })
        .collect();
    let (get_u, add_u) = (get_i as u32, add_i as u32);
    assert!(
        callees.iter().all(|c| *c == get_u || *c == add_u),
        "{callees:?}"
    );
    assert!(callees.contains(&get_u) && callees.contains(&add_u));
    assert_eq!(
        seen_at(top, &[Op::GETINDEX]),
        vec![Seen::Operands {
            left: TagSet::LIST,
            right: TagSet::INT,
            lists: Lists::INTS,
        }]
    );
    let push =
        crate::stdlib::method_slot(&Value::list(Vec::new()), "push").expect("a list has push");
    assert_eq!(
        seen_at(top, &[Op::CALLM]),
        vec![Seen::Method {
            receiver: TagSet::LIST,
            slot: push,
            lists: Lists::INTS,
        }]
    );
}

#[test]
fn a_site_that_saw_int_plus_float_is_told_from_one_that_saw_each_alone() {
    let p = script_program(S2);
    let r = recorded(TestPlan::WHOLE, || run(&mut interp(), &p));
    assert!(r.is_ok());
    let mixed = p.funcs.get(func_named(&p, "mixed")).expect("mixed ran");
    assert_eq!(
        seen_at(mixed, &[Op::ADD]),
        vec![Seen::Operands {
            left: TagSet::INT,
            right: TagSet::FLOAT,
            lists: Lists::NONE,
        }]
    );
    let alike = p.funcs.get(func_named(&p, "alike")).expect("alike ran");
    assert_eq!(
        seen_at(alike, &[Op::ADD]),
        vec![Seen::Operands {
            left: INT_FLOAT,
            right: INT_FLOAT,
            lists: Lists::NONE,
        }]
    );
}

#[test]
fn a_field_site_keeps_both_shapes_it_saw_and_marks_what_has_none() {
    let field_under = |ending: &str| {
        let p = script_program(&format!("{S3}{ending}\n"));
        let names = names_of(recorded(TestPlan::WHOLE, || run(&mut interp(), &p)));
        let get = p.funcs.get(func_named(&p, "get")).expect("get ran");
        let seen = seen_at(get, &[Op::GETFIELD]);
        assert_eq!(seen.len(), 1, "{ending}");
        (seen[0], shape_of(&names, "a"), shape_of(&names, "b"), names)
    };
    let (seen, a, b, names) = field_under("get(a) + get(b) + get(a)");
    assert_ne!(a, crate::shape::NONE);
    assert_ne!(b, crate::shape::NONE);
    assert_ne!(a, b);
    assert_ne!(shape_of(&names, "c"), crate::shape::NONE);
    assert_eq!(shape_of(&names, "d"), crate::shape::NONE);
    assert_eq!(
        seen,
        Seen::Field {
            shapes: [a, b],
            more: false
        }
    );
    let (seen, a, b, _) = field_under("get(a) + get(b) + get(c)");
    assert_eq!(
        seen,
        Seen::Field {
            shapes: [a, b],
            more: true
        }
    );
    let (seen, a, _, _) = field_under("get(a) + get(d)");
    assert_eq!(
        seen,
        Seen::Field {
            shapes: [a, 0],
            more: true
        }
    );
}

#[test]
fn a_site_no_recording_reached_has_no_record() {
    let p = script_program(S4);
    let r = recorded(TestPlan::WHOLE, || run(&mut interp(), &p));
    assert!(r.is_ok());
    let never = p.funcs.get(func_named(&p, "never"));
    assert!(never.is_none_or(|f| f.recorded().is_none()));
    let once = p.funcs.get(func_named(&p, "once")).expect("once ran");
    assert_eq!(seen_at(once, &[Op::MUL, Op::MULK]), vec![Seen::Nothing]);
    let adds = seen_at(once, &[Op::ADD, Op::ADDK]);
    assert_eq!(adds.len(), 1);
    assert!(matches!(adds[0], Seen::Operands { .. }), "{adds:?}");
    // With no plan the run has no recordings and no function a record.
    let p = script_program(S4);
    let mut i = interp();
    assert!(run(&mut i, &p).is_ok());
    assert!(i.recordings.is_none());
    for f in 0..p.heads.len() {
        assert!(p.funcs.get(f).is_none_or(|f| f.recorded().is_none()));
    }
}

#[test]
fn a_recording_ends_after_its_steps_and_the_fast_loop_has_the_frame_again() {
    // Eight steps of the run, then the driver has the frames.
    let short = TestPlan {
        w: 8,
        most: 1,
        every: false,
        again: false,
    };
    let p = script_program(S5);
    let mut i = interp();
    let before = quick();
    let ended = recorded(short, || run(&mut i, &p));
    assert_eq!(made(&i), 1);
    assert!(quick().0 > before.0, "the fast loop made no call");
    let top = p.funcs.get(0).expect("the top level ran");
    assert!(!sites_of(top).iter().any(saw_float), "{:?}", sites_of(top));
    let inc = p.funcs.get(func_named(&p, "inc")).expect("inc ran");
    assert!(
        sites_of(inc).iter().any(|seen| matches!(
            seen,
            Seen::Operands { left, .. } if *left == TagSet::INT
        )),
        "{:?}",
        sites_of(inc)
    );
    let ended_steps = i.steps();

    // The whole run in the recording: the fast loop never runs.
    let p = script_program(S5);
    let mut i = interp();
    let before = quick();
    let whole = recorded(TestPlan::WHOLE, || run(&mut i, &p));
    assert_eq!(quick(), before, "the fast loop ran in a recording");
    let top = p.funcs.get(0).expect("the top level ran");
    assert!(sites_of(top).iter().any(saw_float), "{:?}", sites_of(top));
    let whole_steps = i.steps();

    let p = script_program(S5);
    let mut i = interp();
    let bare = run(&mut i, &p);
    assert!(bare.is_ok());
    assert!(i.recordings.is_none());
    assert_results_agree(&bare, &ended);
    assert_results_agree(&bare, &whole);
    assert_eq!(ended_steps, i.steps());
    assert_eq!(whole_steps, i.steps());
}

#[test]
fn a_callee_a_recording_passes_through_writes_its_own_record() {
    let p = script_program(S5);
    let r = recorded(TestPlan::WHOLE, || run(&mut interp(), &p));
    assert!(r.is_ok());
    let top = p.funcs.get(0).and_then(Proto::recorded);
    assert!(top.is_some_and(feedback::Record::started));
    let inc = p.funcs.get(func_named(&p, "inc")).expect("inc ran");
    let record = inc.recorded().expect("inc has a record");
    assert!(!record.started());
    assert!(sites_of(inc)
        .iter()
        .any(|seen| matches!(seen, Seen::Operands { .. })));
}

#[test]
fn a_callback_that_counts_no_step_is_recorded_by_its_calls() {
    // A lambda that is one expression counts no step (it is `addk; ret`,
    // as the tree-walker counts none for it), so its machine never comes
    // to a `steps`. The builtin that calls it carries its calls through the
    // recording that is open (decision 0004, section 2).
    for plan in [false, true] {
        let p = script_program(S7);
        let mut i = interp();
        let whole = match plan {
            true => recorded(TestPlan::WHOLE, || run(&mut i, &p)),
            false => {
                feedback::record_from_start(&mut i, feedback::WHOLE);
                run(&mut i, &p)
            }
        };
        assert_eq!(made(&i), 1);
        let top = p.funcs.get(0).expect("the top level ran");
        let callm = seen_at(top, &[Op::CALLM]);
        assert_eq!(callm.len(), 1);
        assert!(
            matches!(callm[0], Seen::Method { receiver, .. } if receiver == TagSet::LIST),
            "{callm:?}"
        );
        let others: Vec<&Proto> = (1..p.heads.len()).filter_map(|f| p.funcs.get(f)).collect();
        assert_eq!(others.len(), 1, "the lambda ran");
        assert!(!others[0].code.iter().flatten().any(|d| d.op == Op::STEPS));
        let sum = seen_at(others[0], &[Op::ADDK]);
        assert!(
            matches!(sum[..], [Seen::Operands { left, .. }] if left == TagSet::INT),
            "{sum:?}"
        );
        let p = script_program(S7);
        let mut bare_i = interp();
        let bare = run(&mut bare_i, &p);
        assert!(bare.is_ok());
        assert_results_agree(&bare, &whole);
        assert_eq!(i.steps(), bare_i.steps());
    }
}

#[test]
fn a_recorded_run_gives_back_what_a_run_gives_back() {
    let given_back = |src: &str, plan: Option<TestPlan>| {
        let p = script_program(src);
        let mut i = interp();
        let r = match plan {
            Some(plan) => recorded(plan, || run(&mut i, &p)),
            None => run(&mut i, &p),
        };
        assert_eq!(i.loop_depth, 0, "{src}: the loop depth is given back");
        assert_eq!(
            i.call_depth_for_tests(),
            0,
            "{src}: the depth is given back"
        );
        assert!(!i.vm_regs.is_empty(), "{src}: the registers are given back");
        assert_eq!(made(&i), u32::from(plan.is_some()));
        r.err().map(|d| (d.code, d.message, d.line, d.col))
    };
    assert_eq!(given_back(S5, Some(TestPlan::WHOLE)), None);
    let bare = given_back(S10, None);
    assert!(bare.is_some(), "the script raises");
    assert_eq!(given_back(S10, Some(TestPlan::WHOLE)), bare);
}

#[test]
fn an_error_a_try_takes_does_not_end_the_recording() {
    let p = script_program(S8);
    let mut i = interp();
    let r = recorded(TestPlan::WHOLE, || run(&mut i, &p));
    assert!(r.is_ok());
    assert_eq!(made(&i), 1);
    // The recording was open after five errors: it saw `n + 0.5`.
    let top = p.funcs.get(0).expect("the top level ran");
    assert!(sites_of(top).iter().any(saw_float), "{:?}", sites_of(top));
    let out = script_agrees_under_bodies(&format!("{S8}exhale n, z\n"), 0);
    assert_eq!(out, "5 5.5\n");
}

#[test]
fn the_step_budget_stops_a_recorded_run_at_the_same_step() {
    let src = S5.replace("0..200", "0..20");
    let (done, total) = walker_stop(&src, 0);
    assert!(done.is_none());
    let stop = |budget: u64, plan: Option<TestPlan>| {
        let p = script_program(&src);
        let mut i = interp();
        i.set_max_steps(budget);
        let r = match plan {
            Some(plan) => recorded(plan, || run(&mut i, &p)),
            None => run(&mut i, &p),
        };
        // A recording was made, not only asked for.
        assert_eq!(made(&i) >= 1, plan.is_some());
        assert_eq!(i.recordings.is_some(), plan.is_some());
        (r.err(), i.steps())
    };
    let key = |d: Option<Diagnostic>| d.map(|d| (d.code, d.message, d.line, d.col));
    let mut stopped = 0;
    for budget in 1..=total + 1 {
        let (w, w_steps) = walker_stop(&src, budget);
        stopped += u64::from(w.is_some());
        let want = (key(w), w_steps);
        for (name, plan) in [
            ("bare", None),
            ("a recording of the whole run", Some(TestPlan::WHOLE)),
            ("short recordings", Some(TestPlan::SHORT)),
        ] {
            let (d, steps) = stop(budget, plan);
            assert_eq!((key(d), steps), want, "{name}, budget {budget}");
        }
    }
    assert!(stopped > 0, "no budget stopped the run");
}

#[test]
fn the_observer_leaves_hints_and_sites_as_the_run_left_them() {
    let p = script_program(S1);
    let r = recorded(TestPlan::WHOLE, || run(&mut interp(), &p));
    assert!(r.is_ok());
    let at = |proto: &Proto, op: Op| -> usize {
        let pcs: Vec<usize> = proto
            .code
            .iter()
            .flatten()
            .filter(|d| d.op == op)
            .map(|d| d.pc as usize)
            .collect();
        assert_eq!(pcs.len(), 1, "{op:?}");
        pcs[0]
    };
    let get = p.funcs.get(func_named(&p, "get")).expect("get ran");
    let field = at(get, Op::GETFIELD);
    // The general path keeps the place of `y`, and at the site the shape
    // it found it there by, as the fast path does.
    assert_eq!(get.hints[field].get(), 1);
    let site = get.sites[field].get();
    assert_ne!((site >> 32) as u32, crate::shape::NONE);
    assert_eq!(site, second_field((site >> 32) as u32));
    let top = p.funcs.get(0).expect("the top level ran");
    let push =
        crate::stdlib::method_slot(&Value::list(Vec::new()), "push").expect("a list has push");
    assert_eq!(top.hints[at(top, Op::CALLM)].get(), push);
}

#[test]
fn a_field_met_on_the_general_path_leaves_its_shape_at_the_site() {
    // `p` is written by a closure, so it lies in a cell and its fields are
    // read on the general path; a run that records takes that path
    // throughout, stores included. Both keep where a field was found, as
    // the fast path does.
    let src = "pull f(p) {\n  stick drop = pack() {\n    p = null\n  }\n  p.x = p.x + 1\n  p.y = p.x\n  snuff p.y\n}\nroll r = f({x: 1, y: 2})\n";
    for recording in [false, true] {
        let p = script_program(src);
        let ran = match recording {
            true => recorded(TestPlan::WHOLE, || run(&mut interp(), &p)),
            false => run(&mut interp(), &p),
        };
        let r = names_of(ran).get("r").map(Value::repr);
        assert_eq!(r, Some("2".to_string()));
        let f = p.funcs.get(func_named(&p, "f")).expect("f ran");
        assert!(!f.plain);
        for op in [Op::GETFIELD, Op::SETFIELD] {
            let sites: Vec<u64> = f
                .code
                .iter()
                .flatten()
                .filter(|d| d.op == op)
                .map(|d| f.sites[d.pc as usize].get())
                .collect();
            assert!(sites.len() >= 2, "{op}: {sites:?}");
            for site in sites {
                let shape = (site >> 32) as u32;
                assert_ne!(shape, crate::shape::NONE, "{op}, recording {recording}");
            }
        }
    }
}

#[test]
fn a_recording_reads_a_register_through_its_cell() {
    let p = script_program(S9);
    let r = recorded(TestPlan::WHOLE, || run(&mut interp(), &p));
    assert!(r.is_ok());
    let counter = p.funcs.get(func_named(&p, "counter")).expect("counter ran");
    assert!(!counter.plain);
    let adds = seen_at(counter, &[Op::ADD, Op::ADDK]);
    assert_eq!(adds.len(), 1);
    assert!(
        matches!(adds[0], Seen::Operands { left, .. } if left == INT_FLOAT),
        "{adds:?}"
    );
}

/// What `cig __feedback` would print after the run on `i`, by line.
fn printed_record(i: &Interp, p: &Program, only: Option<usize>) -> Vec<String> {
    let mut buf = Vec::new();
    feedback::print(i.recordings.as_deref(), p, only, &mut buf).expect("a Vec takes every write");
    let text = String::from_utf8(buf).expect("utf-8");
    assert!(text.ends_with('\n') && !text.contains("\n\n"), "{text:?}");
    text.lines().map(str::to_string).collect()
}

/// The printed lines of function `f` alone, checked against its record:
/// one line a site, each the site's pc and its instruction's mnemonic, in
/// the record's order. Returns the lines without their pc.
fn printed_sites(i: &Interp, p: &Program, f: usize) -> Vec<String> {
    let lines = printed_record(i, p, Some(f));
    let proto = p.funcs.get(f).expect("the function ran");
    let record = proto.recorded().expect("the function has a record");
    let sites: Vec<(usize, Seen)> = record.sites().collect();
    assert!(!sites.is_empty(), "fn{f} saw nothing");
    assert_eq!(lines.len(), sites.len() + 2, "{lines:#?}");
    let mut out = Vec::new();
    for (line, (pc, seen)) in lines[2..].iter().zip(sites) {
        let op = proto.code[pc].as_ref().expect("an instruction").op;
        let rest = line
            .strip_prefix(&format!("  {pc} "))
            .unwrap_or_else(|| panic!("{line:?} is not of pc {pc}"));
        assert!(rest.starts_with(&format!("{} ", op.mnemonic())), "{line:?}");
        assert_ne!(seen, Seen::Nothing);
        out.push(rest.to_string());
    }
    out
}

#[test]
fn a_run_prints_what_each_site_saw_with_shapes_by_their_keys() {
    let p = script_program(S1);
    let mut i = interp();
    let r = recorded(TestPlan::WHOLE, || run(&mut i, &p));
    assert!(r.is_ok());
    let (get, add) = (func_named(&p, "get"), func_named(&p, "add"));
    let lines = printed_record(&i, &p, None);
    assert_eq!(lines[0], "feedback: recordings=1 steps=all");
    // The functions by ascending index, each with its sites under it.
    let heads: Vec<&str> = lines[1..]
        .iter()
        .filter(|l| !l.starts_with(' '))
        .map(String::as_str)
        .collect();
    assert_eq!(
        heads,
        [
            "fn0 - started",
            format!("fn{get} get reached").as_str(),
            format!("fn{add} add reached").as_str()
        ]
    );
    let mut whole = vec![lines[0].clone()];
    for f in [0, get, add] {
        let alone = printed_record(&i, &p, Some(f));
        assert_eq!(alone[0], lines[0]);
        whole.extend_from_slice(&alone[1..]);
    }
    assert_eq!(lines, whole);
    // Every other line is a site: two spaces, its pc, its mnemonic.
    let sites: Vec<String> = [0, get, add]
        .into_iter()
        .flat_map(|f| printed_sites(&i, &p, f))
        .collect();
    assert_eq!(sites.len(), lines.len() - 4);
    let ending = |end: &str| sites.iter().filter(|l| l.as_str() == end).count();
    assert_eq!(ending("getfield field {\"x\", \"y\"}"), 1, "{sites:#?}");
    assert_eq!(
        ending("add operands {int, float} {int, float}"),
        1,
        "{sites:#?}"
    );
    assert_eq!(
        ending("getindex operands {list} {int} lists [ints]"),
        1,
        "{sites:#?}"
    );
    assert_eq!(ending(&format!("callf call fn{get}")), 1, "{sites:#?}");
    assert_eq!(ending(&format!("callf call fn{add}")), 2, "{sites:#?}");
    let push =
        crate::stdlib::method_slot(&Value::list(Vec::new()), "push").expect("a list has push");
    assert_eq!((push >> 16) & 0xff, 2);
    let method = format!("callm method {{list}} 2:{} lists [ints]", push & 0xffff);
    assert_eq!(ending(&method), 1, "{sites:#?}");
    assert!(!lines.iter().any(|l| l.contains("more")), "{lines:#?}");
}

#[test]
fn one_functions_record_prints_alone_and_a_function_without_one_says_so() {
    let p = script_program(S4);
    let mut i = interp();
    let r = recorded(TestPlan::WHOLE, || run(&mut i, &p));
    assert!(r.is_ok());
    let header = "feedback: recordings=1 steps=all";
    let (once, never) = (func_named(&p, "once"), func_named(&p, "never"));
    let lines = printed_record(&i, &p, Some(once));
    assert_eq!(lines[0], header);
    assert_eq!(lines[1], format!("fn{once} once reached"));
    // Its sites and nothing of function 0: the comparison and the addition
    // that ran, and no line for the multiplication that did not.
    let sites = printed_sites(&i, &p, once);
    assert!(sites.iter().all(|l| !l.starts_with("mul")), "{sites:#?}");
    let adds: Vec<&String> = sites.iter().filter(|l| l.starts_with("add")).collect();
    assert_eq!(adds.len(), 1, "{sites:#?}");
    assert!(adds[0].ends_with(" operands {int} {int}"), "{sites:#?}");
    assert!(!lines.iter().any(|l| l.starts_with("fn0 ")), "{lines:#?}");
    assert_eq!(
        printed_record(&i, &p, Some(never)),
        [header.to_string(), format!("fn{never} never no record")]
    );
    assert_eq!(
        printed_record(&i, &p, Some(99)),
        [header, "fn99 no such function"]
    );
    // A run nothing asked to record: no recording, no steps, no function.
    let p = script_program(S4);
    let mut i = interp();
    assert!(run(&mut i, &p).is_ok());
    assert_eq!(
        printed_record(&i, &p, None),
        ["feedback: recordings=0 steps=-"]
    );
    assert_eq!(
        printed_record(&i, &p, Some(0)),
        ["feedback: recordings=0 steps=-", "fn0 - no record"]
    );
}

/// What a script holds at its top level goes when its interpreter does,
/// pulls among it or not: a compiled pull held the scope that holds the
/// pull, and so kept everything beside it. (One the tree-walker made holds
/// its scope still: that is what it reads its names from.) A run its
/// process ends with keeps all of it, on purpose, in the VM's registers and
/// in the interpreter's scopes: nothing is taken apart that the system
/// takes back whole.
#[test]
fn a_scripts_top_level_is_freed_with_its_interpreter_unless_the_process_ends() {
    // How many hold the script's one argument at the end, this test among
    // them.
    let holders = |src: &str, last: bool, on_the_vm: bool| {
        let ast = crate::syntax::parse(src).expect("parses");
        let mut i = interp();
        i.out = Box::new(Buf::default());
        if last {
            i.ends_with_the_process();
        }
        i.set_args(&["held by the script, and once here".to_string()]);
        let kept = match i.globals.get("args") {
            Some(Value::List(args)) => args.borrow()[0].clone(),
            _ => panic!("no args"),
        };
        let done = if on_the_vm {
            let Ok(bytes) = crate::lower::module_bytes(&ast, "t.cig") else {
                panic!("does not lower");
            };
            let p = super::open(bytes).expect("opens");
            run_script(&mut i, &p)
        } else {
            i.run_program(&ast)
        };
        done.expect("runs");
        drop(i);
        match &kept {
            Value::Str(s) => Text::count(s),
            _ => panic!("not a string"),
        }
    };
    let pulls = "stick all = [args, {k: args[0]}]\npull f(x) {\n  snuff [x, all]\n}\nstick g = pack() => f(all)\nexhale g().len()\n";
    let name = "stick mine = args[0]\nexhale mine.len()\n";
    // A block's own name is in a register and in no scope that stays.
    let block = "for x in [args[0]] {\n  stick own = x\n  exhale own.len()\n}\n";
    assert_eq!(holders(pulls, false, true), 1, "pulls, on the VM");
    for on_the_vm in [false, true] {
        for src in [name, block] {
            assert_eq!(holders(src, false, on_the_vm), 1, "{src} VM {on_the_vm}");
        }
        // The list of the arguments, which the prelude has, and the name.
        assert!(holders(name, true, on_the_vm) >= 3, "VM {on_the_vm}");
    }
    assert!(holders(block, true, true) >= 3, "the registers");
}

/// A value of `p`'s first function that captured `what`.
fn closure_over(p: &Rc<Program>, what: Vec<Capture>) -> Value {
    let mut what = what;
    let held = match what.len() {
        0 => Held::None,
        1 => Held::One(what.remove(0)),
        _ => Held::More(what.into()),
    };
    Value::Func(Rc::new(Function {
        row: p.functions.row(0),
        name: None,
        body: FnBody::Compiled(CompiledFn {
            program: Rc::clone(p),
            index: 0,
            arity: 0,
            place: std::cell::Cell::new(0),
            captures: Captures(held, crate::drops::Leave::new()),
        }),
    }))
}

/// cig-script#351. What `pull wrap(f) { snuff pack() => f }` makes on
/// the VM, called on its own result: a closure that holds the closure made
/// before it, by its value or, where the variable is shared, in a cell;
/// and the same with something beside it. 200,000 of them are dropped on a
/// stack that holds a frame of glue each for a few thousand.
#[test]
fn closures_that_hold_one_another_are_dropped_on_a_small_stack() {
    type Take = fn(Value) -> Vec<Capture>;
    let ways: [Take; 4] = [
        |inside| vec![Capture::Value(inside)],
        |inside| vec![Capture::Cell(cell(inside))],
        |inside| vec![Capture::Value(Value::Int(1)), Capture::Value(inside)],
        |inside| vec![Capture::Cell(cell(inside)), Capture::Value(Value::Null)],
    ];
    for take in ways {
        hold_one_another(take);
    }
}

fn hold_one_another(take: fn(Value) -> Vec<Capture>) {
    std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(move || {
            let p = program(&module(main_fn(
                1,
                vec![Instr::asbx(Op::LOADINT, 0, 1), ret(0)],
            )));
            let kept = Value::str("the innermost");
            let outermost =
                (0..200_000).fold(kept.clone(), |inside, _| closure_over(&p, take(inside)));
            drop(outermost);
            let Value::Str(s) = &kept else { unreachable!() };
            assert_eq!(Text::count(s), 1, "every closure was dropped");
        })
        .expect("a thread")
        .join()
        .expect("the thread ends well");
}

// ----- calls by index: `callf` (cig-script#339, research R1 step A) ------------------

/// `f` with a line row at every pc, as [`main_fn`] gives the top level:
/// line `pc + 1`, so an error's position names its pc ([`at_pc`]).
fn with_rows(mut f: BcFunction) -> BcFunction {
    f.span_base = SpanBase {
        byte_offset: 0,
        line: 1,
        col: 1,
    };
    f.lines = cig_bytecode::first_word_pcs(&f.instrs)
        .map(|pcs| {
            pcs.iter()
                .map(|pc| LineEntry {
                    pc,
                    span_off: pc * 10,
                    span_len: 3,
                    line_off: pc,
                    col: pc + 2,
                })
                .collect()
        })
        .unwrap_or_default();
    f
}

/// `down(n)`: 0 for 0, else `down(n - 1) + 1`, and it calls itself by
/// index: `index` is its own place in the module. It has no upvalue, and
/// no register of it ever holds a function.
fn down_fn(index: u32) -> BcFunction {
    let code = vec![
        Instr::asbx(Op::TESTN, 0, 4), // pc 0: n is 0 -> pc 5
        abc(Op::SUBK, 2, 0, 0),       // pc 1: n - 1, the argument
        abc(Op::CALLF, 1, 1, 0),      // pc 2: R1 = down(R2)
        abc(Op::ADDK, 1, 1, 0),       // pc 3
        ret(1),                       // pc 4
        ret(0),                       // pc 5
    ];
    let mut f = child_fn("down", 1, 3, code);
    f.constants = vec![Constant::Int(1)];
    f.callees = vec![index];
    with_rows(f)
}

/// `down(n)` from a top level whose result register holds an int, not a
/// function, when the call is made.
fn down_module(n: i16) -> Module {
    let mut f = main_fn(
        3,
        vec![
            Instr::asbx(Op::LOADINT, 0, -1),
            Instr::asbx(Op::LOADINT, 1, n),
            abc(Op::CALLF, 0, 1, 0), // pc 2
            ret(0),
        ],
    );
    f.callees = vec![1];
    f.children = vec![down_fn(1)];
    module(f)
}

/// What [`quick`] and [`quick_callfs`] count, since `before`: calls by
/// either instruction, calls by `callf`, returns.
fn quick_since(before: ((u64, u64), u64)) -> (u64, u64, u64) {
    let (now, by_index) = (quick(), quick_callfs());
    (
        now.0 - before.0 .0,
        by_index - before.1,
        now.1 - before.0 .1,
    )
}

#[test]
fn a_call_by_index_is_made_beside_the_fast_loop_and_reads_no_function() {
    // Thirty levels down and back, in every style of body, on the general
    // path and with recordings: all agree (`exec`).
    assert_eq!(ok(&down_module(30)), "30");
    // On the machine with no body, every call is a `callf` made between
    // two runs of the fast loop, and every return but the top level's.
    let before = (quick(), quick_callfs());
    assert_eq!(
        run(&mut interp(), &program(&down_module(30)))
            .expect("ran")
            .repr(),
        "30"
    );
    assert_eq!(ran_on(), Some(Ran::Plain));
    assert_eq!(quick_since(before), (31, 31, 31));
    // Left to the general path the run is the same, and none is counted:
    // the two paths are two.
    let before = (quick(), quick_callfs());
    let general = no_quick(|| run(&mut interp(), &program(&down_module(30))));
    assert_eq!(general.expect("ran").repr(), "30");
    assert_eq!(quick_since(before), (0, 0, 0));
    // The loaded instruction names the callee, not its place in the table:
    // a table whose first two entries are the top level, which no `callf`
    // names, and whose entry 2 is `down`, function 1.
    let mut m = down_module(7);
    m.main.callees = vec![0, 0, 1];
    m.main.instrs[2] = abc(Op::CALLF, 0, 1, 2);
    let p = program(&m);
    let d = p.funcs.get(0).and_then(|f| f.code[2]).expect("the callf");
    assert_eq!((d.op, d.c), (Op::CALLF, 1), "the function's index");
    assert_eq!(ok(&m), "7");
}

#[test]
fn a_recursion_by_index_stops_at_the_depth_with_calls_own_error() {
    let m = down_module(5000);
    let before = (quick(), quick_callfs());
    let mut i = interp();
    let e = run(&mut i, &program(&m)).err().expect("E506");
    assert_eq!(i.call_depth_for_tests(), 0, "the depth is given back");
    let (calls, by_index, _) = quick_since(before);
    assert!(calls >= 3999 && calls == by_index, "{calls} {by_index}");
    // The call the limit refuses is the general path's, at the `callf`.
    let mut i = interp();
    let general = no_quick(|| run(&mut i, &program(&m))).err().expect("E506");
    assert_eq!(i.call_depth_for_tests(), 0);
    assert_eq!(
        (e.code, &e.message, e.line, e.col),
        (general.code, &general.message, general.line, general.col)
    );
    assert_eq!((e.code, at_pc(&e)), ("E506", Some(2)));
    // And it is the error a `call` raises there.
    let by_call = err(&recursion_module(false, 5000));
    assert_eq!((e.code, &e.message), (by_call.code, &by_call.message));
    // In every style of body too.
    let styled = err(&m);
    assert_eq!((styled.code, at_pc(&styled)), ("E506", Some(2)));
}

#[test]
fn a_call_by_index_is_carried_under_a_body_and_made_beside_the_loop_without_one() {
    // The twin of the same test for `call`. The top level alone has a
    // body: its one `callf` is carried under it, and the thirty below are
    // made beside the fast loop.
    let m = down_module(30);
    super::stack_starts_here(2 << 20);
    let p = program(&m);
    p.attach_test_bodies_to(&[0]);
    let (q, e, c) = ((quick(), quick_callfs()), entered(), carried());
    assert_eq!(run(&mut interp(), &p).expect("ran").repr(), "30");
    assert_eq!((entered() - e, carried() - c), (1, 1));
    assert_eq!(quick_since(q), (31, 31, 31));
    // `down` alone has a body: the top level's call is made beside the
    // loop, and each of the thirty below is carried under a body, which
    // takes its frame up to the `ret`: that is made beside the loop too.
    let p = program(&m);
    p.attach_test_bodies_to(&[1]);
    let (q, e, c) = ((quick(), quick_callfs()), entered(), carried());
    assert_eq!(run(&mut interp(), &p).expect("ran").repr(), "30");
    assert_eq!((entered() - e, carried() - c), (31, 30));
    assert_eq!(quick_since(q), (31, 31, 31));
    // With every call left to the VM's own loop (no room on the stack to
    // carry one), none is carried and the run is the same.
    let p = program(&m);
    p.attach_test_bodies_for_every_pc();
    let c = carried();
    let style = ("", Turn::Whole, true, None, Place::Never);
    let left = in_style(style, || run(&mut interp(), &p));
    assert_eq!(left.expect("ran").repr(), "30");
    assert_eq!(carried() - c, 0);
}

#[test]
fn a_function_called_by_index_is_loaded_at_its_first_entry() {
    // A lazy start loads the top level alone. The first `callf` of `down`
    // is the general path's, which reads, verifies and loads it; the ten
    // after it are made beside the loop.
    let p = opened(&down_module(10));
    assert!(p.funcs.get(1).is_none(), "loaded before it was entered");
    let before = (quick(), quick_callfs());
    assert_eq!(run(&mut interp(), &p).expect("ran").repr(), "10");
    assert!(p.funcs.get(1).is_some(), "entered, and loaded");
    assert_eq!(quick_since(before), (10, 10, 11));

    // A callee that does not verify: E1050 at the `callf`, each time, and
    // it stays unloaded.
    let mut f = main_fn(
        3,
        vec![
            Instr::asbx(Op::LOADINT, 1, 5),
            abc(Op::CALLF, 0, 1, 0), // pc 1
            ret(0),
        ],
    );
    f.callees = vec![1];
    f.children = vec![bad_fn()];
    let p = opened(&module(f));
    for _ in 0..2 {
        let e = run(&mut interp(), &p).err().expect("refused");
        assert_eq!((e.code, e.message.as_str()), ("E1050", BAD));
        assert_eq!(at_pc(&e), Some(1), "at the call");
        assert!(p.funcs.get(1).is_none());
    }

    // A function whose own `callf` breaks a rule is refused when it is
    // first entered, with the rule's name, at the call that entered it:
    // `two` gives `one` two arguments.
    let mut two = child_fn(
        "two",
        0,
        3,
        vec![
            Instr::asbx(Op::LOADINT, 1, 1),
            Instr::asbx(Op::LOADINT, 2, 2),
            abc(Op::CALLF, 0, 2, 0), // fn1+2
            ret(0),
        ],
    );
    two.callees = vec![2];
    let mut f = main_fn(2, vec![abc(Op::CALLF, 0, 0, 0), ret(0)]);
    f.callees = vec![1];
    f.children = vec![two, child_fn("one", 1, 1, vec![ret(0)])];
    let m = module(f);
    let rule = "the program's bytecode does not verify: callee-arity-mismatch at fn1+2";
    assert_eq!(
        verify_module(&m)
            .map(|_| ())
            .map_err(|e| refusal(&e).message),
        Err(rule.to_string())
    );
    let p = opened(&m);
    let e = run(&mut interp(), &p).err().expect("refused");
    assert_eq!(
        (e.code, e.message.as_str(), at_pc(&e)),
        ("E1050", rule, Some(0))
    );
    assert!(p.funcs.get(1).is_none() && p.funcs.get(2).is_none());
}

#[test]
fn a_call_by_index_whose_callee_needs_more_stack_is_the_general_paths() {
    // `big` has three thousand registers, more than a run's machine holds
    // from a frame's base: the first call has to grow the stack, which
    // the general path does; the second, a register lower, finds the
    // registers there.
    let mut f = main_fn(
        4,
        vec![
            Instr::asbx(Op::LOADINT, 3, 20),
            abc(Op::CALLF, 2, 1, 0),
            abc(Op::MOV, 0, 2, 0),
            Instr::asbx(Op::LOADINT, 2, 22),
            abc(Op::CALLF, 1, 1, 0),
            abc(Op::ADD, 0, 0, 1),
            ret(0),
        ],
    );
    f.callees = vec![1];
    f.children = vec![child_fn("big", 1, 3000, vec![ret(0)])];
    let m = module(f);
    let before = (quick(), quick_callfs());
    assert_eq!(run(&mut interp(), &program(&m)).expect("ran").repr(), "42");
    assert_eq!(quick_since(before), (1, 1, 2));
    assert_eq!(ok(&m), "42");
}

#[test]
fn a_call_by_index_from_a_frame_with_cells_reads_its_argument_out_of_the_cell() {
    // R2 carries a cell: the 1 it was made with lies in the stack under
    // it, and the 41 written after is in the cell. The callee's frame
    // starts on that register and reads 41; the caller has cells, so the
    // call is the general path's.
    let mut f = main_fn(
        3,
        vec![
            Instr::asbx(Op::LOADINT, 2, 1),
            abc(Op::CELLNEW, 2, 0, 0),
            Instr::asbx(Op::LOADINT, 2, 41),
            abc(Op::CALLF, 1, 1, 0), // pc 3
            ret(1),
        ],
    );
    f.callees = vec![1];
    let mut inc = child_fn("inc", 1, 2, vec![abc(Op::ADDK, 0, 0, 0), ret(0)]);
    inc.constants = vec![Constant::Int(1)];
    f.children = vec![inc];
    let m = module(f);
    let p = program(&m);
    assert_eq!(p.funcs.get(0).map(|f| f.plain), Some(false));
    let before = (quick(), quick_callfs());
    assert_eq!(run(&mut interp(), &p).expect("ran").repr(), "42");
    assert_eq!(quick_since(before).1, 0, "no call beside the loop");
    assert_eq!(ok(&m), "42");
    // The callee has the cell instead: a function that makes one is
    // called by index like any other, and gives it up when it returns.
    let mut f = main_fn(
        3,
        vec![
            Instr::asbx(Op::LOADINT, 1, 5),
            abc(Op::CALLF, 0, 1, 0),
            Instr::asbx(Op::LOADINT, 2, 6),
            abc(Op::CALLF, 1, 1, 0),
            abc(Op::ADD, 0, 0, 1),
            ret(0),
        ],
    );
    f.callees = vec![1];
    let mut celled = child_fn(
        "celled",
        1,
        2,
        vec![
            abc(Op::CELLNEW, 0, 0, 0),
            abc(Op::ADDK, 1, 0, 0),
            abc(Op::MOV, 0, 1, 0),
            ret(0),
        ],
    );
    celled.constants = vec![Constant::Int(10)];
    f.children = vec![celled];
    assert_eq!(ok(&module(f)), "31");
}

#[test]
fn an_error_from_a_callee_called_by_index_is_offered_to_the_callers_tries_at_the_call() {
    // `try { R1 = half(R2) } ashtray e { R0 = e.line }`: `half` divides
    // by its argument. The error is raised in the callee and caught by
    // the caller's try, whose range holds the `callf`.
    let mut f = main_fn(
        4,
        vec![
            Instr::abx(Op::TRY_ENTER, 0, 0), // pc 0
            Instr::asbx(Op::LOADINT, 2, 0),  // pc 1
            abc(Op::CALLF, 1, 1, 0),         // pc 2
            abc(Op::TRY_LEAVE, 0, 0, 0),     // pc 3
            ret(1),                          // pc 4
            abc(Op::GETFIELD, 0, 3, 0),      // pc 5: the catch
            abc(Op::TRY_LEAVE, 0, 0, 0),     // pc 6
            ret(0),                          // pc 7
        ],
    );
    f.constants = vec![Constant::Str("line".into())];
    f.handlers = vec![HandlerEntry {
        pc_start: 1,
        pc_end: 4,
        handler_pc: 5,
        catch_reg: 3,
        finally_pc: RESERVED_U32,
    }];
    f.callees = vec![1];
    let mut half = child_fn(
        "half",
        1,
        2,
        vec![
            Instr::asbx(Op::LOADINT, 1, 10),
            abc(Op::DIV, 1, 1, 0), // fn1+1: 10 / n
            ret(1),
        ],
    );
    half = with_rows(half);
    f.children = vec![half];
    let m = module(f);
    let caught = ok(&m);
    // The same module with the try's range ending before the call: the
    // error leaves the run, at the callee's instruction.
    let mut open = m.clone();
    open.main.handlers[0].pc_end = 2;
    let e = err(&open);
    assert_eq!(at_pc(&e), Some(1), "raised at the callee's `div`");
    assert_eq!(Some(caught), e.line.map(|l| l.to_string()));
}

#[test]
fn scripts_that_call_by_index_run_the_same_in_every_style_of_body() {
    // As the lowering writes them: a pull that calls itself, a ring, a
    // call from a lambda and a loop's closure, a callee that makes a cell,
    // an error caught in the caller with a finally between, and the
    // depth's limit. Each run bare, in every style of body, on the
    // general path and with recordings (`exec`), which have to agree.
    let scripts = [
        "pull fib(n) {\n  if n < 2 {\n    snuff n\n  }\n  snuff fib(n - 1) + fib(n - 2)\n}\nstick r = fib(10)\n",
        "pull even(n) {\n  if n == 0 {\n    snuff true\n  }\n  snuff odd(n - 1)\n}\npull odd(n) {\n  if n == 0 {\n    snuff false\n  }\n  snuff even(n - 1)\n}\nstick r = [even(10), odd(7)]\n",
        "pull f(a) {\n  snuff a * 2\n}\nroll fs = []\nfor i in 0..3 {\n  fs.push(pack() => f(i) + i)\n}\nroll out = [1, 2].map(pack(x) => f(x))\nfor g in fs {\n  out.push(g())\n}\n",
        "pull counter(n) {\n  roll c = n\n  stick inc = pack() {\n    c += 1\n    snuff c\n  }\n  snuff inc() + inc()\n}\nroll held = 5\nstick bump = pack() {\n  held += 1\n  snuff held\n}\nstick r = [counter(held), bump(), counter(bump())]\n",
        "pull bad(n) {\n  cough {message: \"no ${n}\", n: n}\n}\npull mid(n) {\n  try {\n    snuff bad(n)\n  } finally {\n    n += 1\n  }\n}\npull top(n) {\n  try {\n    snuff mid(n) + 1\n  } ashtray e {\n    snuff [e.message, e.n, e.line]\n  }\n}\nstick r = top(3)\n",
        "pull down(n) {\n  snuff down(n + 1)\n}\nstick r = down(0)\n",
        "pull half(a, b) {\n  snuff a / b\n}\nstick r = half(1, 0)\n",
    ];
    for src in scripts {
        let m = match crate::lower::bc::compile(src, "t.cig", &[]) {
            Ok(m) => m,
            Err(e) => panic!("{src}: {e:?}"),
        };
        let mut ops = std::collections::HashSet::new();
        ops_in(&m.main, &mut ops);
        assert!(ops.contains(&Op::CALLF), "{src}: no call by index");
        // The top level's names, or the error with its place.
        let _ = exec(&m);
    }
}

#[test]
fn a_recording_holds_the_callee_of_a_call_by_index_as_it_holds_a_calls() {
    // `f` is called by index, and through a value that holds it: the two
    // sites hold the same callee, the function's index in the module, so
    // a profile names it the same way whichever instruction called it.
    let src = "pull f(a) {\n  snuff a + 1\n}\nstick g = f\nroll t = f(1)\nroll u = g(2)\n";
    let p = script_program(src);
    let mut i = interp();
    recorded(TestPlan::WHOLE, || run(&mut i, &p)).expect("ran");
    let f = func_named(&p, "f") as u32;
    let top = p.funcs.get(0).expect("the top level ran");
    let want = vec![Seen::Nothing.call(Some(f))];
    assert_eq!(seen_at(top, &[Op::CALLF]), want, "by index");
    assert_eq!(seen_at(top, &[Op::CALL]), want, "through the value");
    // A `callf`'s site never holds two: its callee is one function.
    let src = "pull f(a) {\n  snuff a + 1\n}\npull h(a) {\n  snuff a\n}\nroll t = 0\nfor i in 0..6 {\n  t = f(t) + h(i)\n}\n";
    let p = script_program(src);
    let mut i = interp();
    recorded(TestPlan::WHOLE, || run(&mut i, &p)).expect("ran");
    let (f, h) = (func_named(&p, "f") as u32, func_named(&p, "h") as u32);
    let top = p.funcs.get(0).expect("the top level ran");
    let sites = seen_at(top, &[Op::CALLF]);
    assert_eq!(sites.len(), 2);
    for (site, callee) in sites.into_iter().zip([f, h]) {
        assert_eq!(site, Seen::Nothing.call(Some(callee)));
    }
}

#[test]
fn a_callee_called_by_index_starts_with_its_registers_past_the_arguments_null() {
    // The callee's frame starts at the caller's R1: its R1 is the caller's
    // R2, which held 99; the callee reads it as null, beside the loop and
    // on the general path. Its R0 is its argument, where it lay.
    let mut f = main_fn(
        4,
        vec![
            Instr::asbx(Op::LOADINT, 1, 7),
            Instr::asbx(Op::LOADINT, 2, 99),
            Instr::asbx(Op::LOADINT, 3, 98),
            abc(Op::CALLF, 0, 1, 0),
            ret(0),
        ],
    );
    f.callees = vec![1];
    let pair = child_fn(
        "pair",
        1,
        4,
        vec![
            abc(Op::NEWLIST, 3, 3, 0),
            abc(Op::APPENDLIST, 3, 0, 0),
            abc(Op::APPENDLIST, 3, 1, 0),
            abc(Op::APPENDLIST, 3, 2, 0),
            ret(3),
        ],
    );
    f.children = vec![pair];
    let m = module(f);
    let before = (quick(), quick_callfs());
    let beside = run(&mut interp(), &program(&m)).expect("ran").repr();
    assert_eq!(quick_since(before).1, 1, "made beside the loop");
    let before = (quick(), quick_callfs());
    let general = no_quick(|| run(&mut interp(), &program(&m)));
    assert_eq!(quick_since(before).1, 0, "made by the general path");
    assert_eq!(beside, "[7, null, null]");
    assert_eq!(general.expect("ran").repr(), beside);
    assert_eq!(ok(&m), beside);
}

#[test]
fn a_two_word_callf_names_an_entry_past_a_byte_and_goes_on_after_both_words() {
    // Entry 300 of the table is `inc`; every entry before it is the top
    // level, which no `callf` names.
    let mut f = main_fn(
        3,
        vec![
            Instr::asbx(Op::LOADINT, 1, 41),
            wide_prefix(0, 1 << 8),
            abc(Op::CALLF, 0, 1, (300u32 & 0xFF) as u8), // pcs 1 and 2
            ret(0),                                      // pc 3
        ],
    );
    f.callees = vec![0; 300];
    f.callees.push(1);
    let mut inc = child_fn("inc", 1, 1, vec![abc(Op::ADDK, 0, 0, 0), ret(0)]);
    inc.constants = vec![Constant::Int(1)];
    f.children = vec![inc];
    let m = module(f);
    let p = program(&m);
    let d = p.funcs.get(0).and_then(|f| f.code[1]).expect("the callf");
    assert_eq!((d.op, d.c, d.width), (Op::CALLF, 1, 2));
    let before = (quick(), quick_callfs());
    assert_eq!(run(&mut interp(), &p).expect("ran").repr(), "42");
    assert_eq!(quick_since(before), (1, 1, 1));
    assert_eq!(ok(&m), "42");
}

#[test]
fn a_calls_result_row_is_its_c_and_a_callfs_is_one_register() {
    // The row past `R(A)` a call's result sets null. A loaded `callf`
    // holds the callee's index where a `call` holds the row's length: read
    // as one, a call of the module's 901st function would set 900
    // registers, past the stack's end in a small frame.
    let d = |op, c| DecodedInstr {
        c,
        ..cig_bytecode::instr::decode(&[abc(op, 0, 1, 0)], 0).expect("one word")
    };
    assert_eq!(super::extra_results(&d(Op::CALL, 0)), 0);
    assert_eq!(super::extra_results(&d(Op::CALL, 3)), 3);
    assert_eq!(super::extra_results(&d(Op::CALLF, 0)), 0);
    assert_eq!(super::extra_results(&d(Op::CALLF, 900)), 0);
}

#[test]
fn a_random_module_that_calls_by_index_runs_the_same_on_each_machine_and_in_every_style() {
    // The modules of `a_verified_module_never_panics` that hold a `callf`
    // and load: on the machine with no body, with every call and return
    // left to the general path, and on the machine with bodies in each of
    // the tests' styles (calls carried, calls left to the VM's loop, one
    // instruction at a time, as a failed guess, through `quick`, and the
    // four with recordings). What a script could see of each run is one
    // thing: its value or its error and where, its steps, what it printed.
    let mut rng = Rng(0xC0FF_EE00_5EED_F00D);
    let (mut held, mut tried) = (0, 0);
    let start = (quick_callfs(), carried());
    let mut general_made = 0;
    while held < 120 && tried < 1_000_000 {
        tried += 1;
        let m = module(random_fn(&mut rng, 0, 0, None));
        let mut ops = std::collections::HashSet::new();
        ops_in(&m.main, &mut ops);
        if !ops.contains(&Op::CALLF) {
            continue;
        }
        // One that names what the prelude has not does not load.
        let open = || verify_module(&m).ok().and_then(|v| load(v).ok());
        let (Some(p), Some(again)) = (open(), open()) else {
            continue;
        };
        let budget = 1 + rng.below(60);
        let dry = || interp_in(Mode::DryRun);
        let got = left_by(&mut dry(), &p, budget);
        assert_eq!(ran_on(), Some(Ran::Plain), "{m:?}");
        let before = quick_callfs();
        let general = no_quick(|| left_by(&mut dry(), &again, budget));
        assert_eq!(quick_callfs(), before, "the general path made them");
        assert_eq!(got, general, "the general path: {m:?}");
        general_made += 1;
        for (style, d) in styles().zip(driven(&m, |p| left_by(&mut dry(), p, budget))) {
            assert_eq!(got, d, "{}: {m:?}", style.0);
        }
        held += 1;
    }
    assert!(
        held >= 120,
        "only {held} of {tried} hold a `callf` and load"
    );
    assert_eq!(general_made, held);
    // And the calls were made: beside the loop, and carried under a body.
    let (beside, under) = (quick_callfs() - start.0, carried() - start.1);
    assert!(
        beside >= 50 && under >= 100,
        "{beside} beside the loop, {under} carried"
    );
}

// ----- the hand-over: a recording in the middle of a run (decision 0003, section 2) -----

/// How often a `steps` of this thread's machines was one the countdown
/// did not hold.
fn at_the_stop() -> u64 {
    super::AT_THE_STOP.with(std::cell::Cell::get)
}

#[test]
fn the_countdown_tracks_the_budget_and_the_point_through_every_writer() {
    // The countdown runs to the budget's end or to the point, whichever
    // comes first: `left == min(the budget's end, the point) - steps()`,
    // saturating, after every writer. A held point is 0, so nothing is
    // left while it is held, and the count goes on being counted.
    let check = |i: &Interp, steps: u64, label: &str| {
        let end = match i.max_steps() {
            0 => u64::MAX,
            max => max,
        };
        let point = match i.point_held() {
            true => 0,
            false => u64::MAX,
        };
        assert_eq!(i.steps(), steps, "{label}: steps()");
        assert_eq!(
            i.left,
            end.min(point).saturating_sub(steps),
            "{label}: left"
        );
        i.debug_check_left();
    };
    let span = Span::default();
    for budget in [0, 100] {
        for held in [false, true] {
            let label = |what: &str| format!("budget {budget}, held {held}: {what}");
            let mut i = Interp::new(Kernel::ephemeral(Mode::Run));
            i.set_max_steps(budget);
            if held {
                i.hold_point();
            }
            assert_eq!(i.point_held(), held, "{}", label("the point"));
            check(&i, 0, &label("at the start"));
            i.tick(span).expect("inside the budget");
            check(&i, 1, &label("after tick"));
            i.add_steps(10);
            check(&i, 11, &label("after add_steps(10)"));
            i.set_steps(50);
            check(&i, 50, &label("after set_steps(50)"));
            i.set_max_steps(200);
            check(&i, 50, &label("after set_max_steps(200)"));
            i.set_max_steps(30);
            check(&i, 50, &label("after a budget under the count"));
            i.set_max_steps(budget);
            check(&i, 50, &label("after the first budget again"));
            // Held and let go: the count is kept, and the countdown
            // follows the point.
            i.hold_point();
            assert!(i.point_held());
            assert_eq!(i.left, 0, "{}", label("held"));
            check(&i, 50, &label("after hold_point"));
            i.tick(span).expect("a held point is not the budget's end");
            check(&i, 51, &label("after a tick with the point held"));
            // A charge the countdown does not hold, with the point held:
            // the count rises by all of it and nothing is left.
            i.add_steps(4);
            check(&i, 55, &label("after add_steps(4) with the point held"));
            i.release_point();
            assert!(!i.point_held());
            check(&i, 55, &label("after release_point"));
            assert!(i.left > 0, "{}", label("let go"));
            // And one the countdown does not hold with no point: past
            // the budget's end where there is one.
            let left = i.left;
            i.add_steps(left.saturating_add(1).min(u64::MAX - 55));
            assert_eq!(i.left, 0, "{}", label("past the stop"));
            i.debug_check_left();
        }
    }
    // Held, with a budget of M: nothing is left after any step, each tick
    // counts one, and E515 is raised at the M + 1th and at no other.
    const M: u64 = 7;
    let mut i = Interp::new(Kernel::ephemeral(Mode::Run));
    i.set_max_steps(M);
    i.hold_point();
    for step in 1..=M {
        i.tick(span).expect("inside the budget");
        check(&i, step, &format!("held, after tick {step}"));
        assert_eq!(i.left, 0);
    }
    let past = i.tick(span).expect_err("E515 at M + 1");
    assert_eq!(past.code, "E515");
    check(&i, M + 1, "held, after tick M + 1");
    let again = i.tick(span).expect_err("still raising");
    assert_eq!(again.code, "E515");
    check(&i, M + 2, "held, two past the budget");
    // Let go three steps in: the budget's end is where it was.
    let mut i = Interp::new(Kernel::ephemeral(Mode::Run));
    i.set_max_steps(M);
    i.hold_point();
    for _ in 0..3 {
        i.tick(span).expect("inside the budget");
    }
    i.release_point();
    check(&i, 3, "let go at 3");
    assert_eq!(i.left, M - 3);
    for step in 4..=M {
        i.tick(span).expect("inside the budget");
        check(&i, step, &format!("let go, after tick {step}"));
    }
    assert_eq!(i.tick(span).expect_err("E515 at M + 1").code, "E515");
    check(&i, M + 1, "let go, after tick M + 1");
    // Held at the budget's end itself: the next step is the one past it.
    let mut i = Interp::new(Kernel::ephemeral(Mode::Run));
    i.set_max_steps(M);
    i.set_steps(M);
    i.hold_point();
    check(&i, M, "held at the budget's end");
    assert_eq!(i.tick(span).expect_err("E515 at M + 1").code, "E515");
    check(&i, M + 1, "held at the end, after tick M + 1");
    // With no budget a held point never raises.
    let mut i = Interp::new(Kernel::ephemeral(Mode::Run));
    i.set_max_steps(0);
    i.hold_point();
    for step in 1..=3 * M {
        i.tick(span).expect("no budget");
        check(&i, step, &format!("no budget, held, after tick {step}"));
    }
}

#[test]
fn a_recording_asked_for_before_the_run_is_found_at_the_first_steps() {
    // No plan of the tests': the recording is asked for as the command
    // asks, and the run's own machine finds it at the first `steps` it
    // counts.
    let p = script_program(S5);
    let mut i = interp();
    feedback::record_from_start(&mut i, 8);
    assert!(i.point_held());
    assert_eq!(i.left, 0);
    let r = run(&mut i, &p);
    assert!(r.is_ok());
    assert_eq!(made(&i), 1);
    let top = p.funcs.get(0).and_then(Proto::recorded);
    assert!(top.is_some_and(feedback::Record::started));
    let inc = p.funcs.get(func_named(&p, "inc")).expect("inc ran");
    assert!(
        sites_of(inc)
            .iter()
            .any(|seen| matches!(seen, Seen::Operands { .. })),
        "{:?}",
        sites_of(inc)
    );
    // Eight steps: the float the top level adds at its end is not seen.
    let top = p.funcs.get(0).expect("the top level ran");
    assert!(!sites_of(top).iter().any(saw_float), "{:?}", sites_of(top));
    // The count is the unrecorded run's, and the countdown runs to the
    // budget's end again.
    let mut bare = interp();
    assert!(run(&mut bare, &script_program(S5)).is_ok());
    assert_eq!(i.steps(), bare.steps());
    assert!(!i.point_held());
    assert_eq!(i.left, bare.left);
    assert!(!i.recordings.as_deref().is_some_and(Recordings::live));
}

#[test]
fn a_recording_is_carried_on_the_plain_machine_and_the_frames_come_back() {
    // A program without bodies runs on the plain machine, which lends its
    // frames to the recording loop and has them back.
    let ran = |src: &str, steps: Option<u64>| {
        let p = script_program(src);
        assert!(!p.has_bodies.get());
        let buf = Buf::default();
        let mut i = interp();
        i.out = Box::new(buf.clone());
        if let Some(steps) = steps {
            feedback::record_from_start(&mut i, steps);
        }
        let before = quick().0;
        let r = run(&mut i, &p);
        assert_eq!(made(&i), u32::from(steps.is_some()), "{src}");
        // The point is held exactly while a recording is open.
        let live = i.recordings.as_deref().is_some_and(Recordings::live);
        assert_eq!(i.point_held(), live, "{src}");
        let end = r
            .as_ref()
            .err()
            .map(|d| (d.code, d.message.clone(), d.line, d.col));
        let kept = (i.steps(), i.loop_depth, i.call_depth_for_tests());
        assert!(!i.vm_regs.is_empty(), "{src}: the registers are given back");
        (r.ok(), buf.text(), end, kept, (quick().0 - before, i.left))
    };
    let (want, want_out, want_end, want_kept, (_, want_left)) = ran(S5, None);
    let (got, out, end, kept, (quick_calls, left)) = ran(S5, Some(8));
    assert!(same(
        got.as_ref().expect("ran"),
        want.as_ref().expect("ran"),
        &mut Vec::new()
    ));
    assert_eq!((out, end, kept), (want_out, want_end, want_kept));
    // The recording ended after eight steps: the countdown runs to the
    // budget's end again, and the plain machine's fast loop made the calls
    // after it.
    assert_eq!(left, want_left);
    assert!(quick_calls > 100, "{quick_calls} calls by the fast loop");
    // An error nothing catches, raised inside the recording.
    let (_, want_out, want_end, want_kept, _) = ran(S10, None);
    assert!(want_end.is_some(), "the script raises");
    let (_, out, end, kept, _) = ran(S10, Some(feedback::WHOLE));
    assert_eq!((out, end, kept), (want_out, want_end, want_kept));
}

#[test]
fn a_recording_follows_a_builtins_callback_into_its_machine() {
    // `map` runs its callback on a machine of its own for each element.
    // The first `steps` that machine counts finds the recording open, and
    // it joins: the function's own record holds what its sites saw.
    let src = "pull bump(x) {\n  snuff x + 1\n}\nroll xs = [1, 2, 3]\nstick ys = xs.map(bump)\n";
    let p = script_program(src);
    let mut i = interp();
    feedback::record_from_start(&mut i, feedback::WHOLE);
    let whole = run(&mut i, &p);
    assert_eq!(made(&i), 1);
    let top = p.funcs.get(0).expect("the top level ran");
    let callm = seen_at(top, &[Op::CALLM]);
    assert_eq!(callm.len(), 1);
    assert!(
        matches!(callm[0], Seen::Method { receiver, .. } if receiver == TagSet::LIST),
        "{callm:?}"
    );
    let bump = p.funcs.get(func_named(&p, "bump")).expect("bump ran");
    let record = bump.recorded().expect("the callback has a record");
    assert!(
        !record.started(),
        "the recording was started on the top level"
    );
    let adds = seen_at(bump, &[Op::ADD, Op::ADDK]);
    assert_eq!(adds.len(), 1);
    assert!(
        matches!(adds[0], Seen::Operands { left, .. } if left == TagSet::INT),
        "{adds:?}"
    );
    let mut bare_i = interp();
    let bare = run(&mut bare_i, &script_program(src));
    assert!(bare.is_ok());
    assert_results_agree(&bare, &whole);
    assert_eq!(i.steps(), bare_i.steps());
}

/// A script that maps a lambda over a list and then goes on at the top
/// level, and a program of it whose top level a recording was started on
/// already (a run recorded for one step, which sees nothing): the tests'
/// hook, which asks once a function, then asks in the lambda and not
/// before it.
fn started_at_the_top(tail: &str) -> Rc<Program> {
    let src =
        format!("roll xs = [1, 2, 3]\nroll n = 1\nstick ys = xs.map(pack(x) => x + 1)\n{tail}");
    let p = script_program(&src);
    let mut first = interp();
    feedback::record_from_start(&mut first, 1);
    assert!(run(&mut first, &p).is_ok());
    assert_eq!(made(&first), 1);
    let top = p.funcs.get(0).expect("the top level ran");
    assert!(top.recorded().is_some_and(feedback::Record::started));
    assert!(sites_of(top).is_empty(), "{:?}", sites_of(top));
    assert!((1..p.heads.len()).all(|f| p.funcs.get(f).is_none_or(|f| f.recorded().is_none())));
    p
}

#[test]
fn the_machine_that_called_back_joins_when_the_callback_returns() {
    // The recording is opened inside the lambda, on the machine `map`
    // started for it, and lasts longer than the run. That machine ends;
    // the machine that called `map` finds the recording at its next
    // `steps` and carries it: it sees the float the top level adds.
    let p = started_at_the_top("roll z = n + 0.5\n");
    let plan = TestPlan {
        w: 1 << 40,
        most: 1,
        every: true,
        again: false,
    };
    let mut i = interp();
    let r = recorded(plan, || run(&mut i, &p));
    assert!(r.is_ok());
    assert_eq!(made(&i), 1);
    let lambda = (1..p.heads.len())
        .filter_map(|f| p.funcs.get(f))
        .find(|f| f.recorded().is_some())
        .expect("the lambda has a record");
    assert!(lambda.recorded().is_some_and(feedback::Record::started));
    let top = p.funcs.get(0).expect("the top level ran");
    assert!(sites_of(top).iter().any(saw_float), "{:?}", sites_of(top));
    // The run ended with the recording open.
    assert!(i.point_held());
}

#[test]
fn a_recording_whose_steps_have_passed_lets_the_point_go() {
    // A recording of eight steps opened in a callback's machine, which
    // ends before they have passed. Whoever counts a `steps` next carries
    // it to its end, the point is let go, and the fast loop has the run
    // again: it makes the calls of the loop that follows.
    let p = started_at_the_top(
        "pull inc(n) {\n  snuff n + 1\n}\nroll t = 0\nfor i in 0..200 {\n  t = inc(t)\n}\n",
    );
    let plan = TestPlan {
        w: 8,
        most: 1,
        every: true,
        again: false,
    };
    let mut i = interp();
    let before = quick().0;
    let r = recorded(plan, || run(&mut i, &p));
    assert!(r.is_ok());
    assert_eq!(made(&i), 1);
    assert!(!i.point_held());
    assert!(!i.recordings.as_deref().is_some_and(Recordings::live));
    assert_eq!(i.left, u64::MAX - i.steps());
    let quick_calls = quick().0 - before;
    assert!(quick_calls > 100, "{quick_calls} calls by the fast loop");
}

thread_local! {
    /// What `Interp::left` was at each call of `probe()`.
    static LEFTS: std::cell::RefCell<Vec<u64>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn probe(i: &mut Interp, _: &[Value], _: Span) -> Result<Value, Diagnostic> {
    LEFTS.with(|l| l.borrow_mut().push(i.left));
    Ok(Value::Null)
}

#[test]
fn no_fast_arm_counts_a_step_while_a_recording_is_open() {
    // The whole run in a recording: every call is the general path's.
    let p = script_program(S5);
    let mut i = interp();
    feedback::record_from_start(&mut i, feedback::WHOLE);
    let before = quick();
    assert!(run(&mut i, &p).is_ok());
    assert_eq!(made(&i), 1);
    assert_eq!(quick(), before, "the fast loop ran in a recording");
    // And the countdown has nothing left at every statement of it: five
    // statements that each call a built-in of the tests', which is handed
    // the interpreter.
    let mut code = Vec::new();
    for _ in 0..5 {
        code.extend([steps(0, 1), abc(Op::MOV, 1, 0, 0), abc(Op::CALL, 1, 0, 0)]);
    }
    code.extend([abc(Op::LOADNULL, 1, 0, 0), ret(1)]);
    let mut f = main_fn(2, code);
    f.arity = 1;
    let m = module(f);
    let probe_value = || {
        Value::Builtin(Rc::new(crate::value::Builtin {
            name: "probe",
            effect: crate::value::Effect::Pure,
            min_args: 0,
            max_args: Some(0),
            func: crate::value::BuiltinFn::With(probe),
            calls_back: false,
            repeats: true,
            changes: false,
        }))
    };
    let lefts = |record: bool| {
        LEFTS.with(|l| l.borrow_mut().clear());
        let mut i = interp();
        if record {
            feedback::record_from_start(&mut i, feedback::WHOLE);
        }
        let r = run_function(&mut i, &program(&m), 0, vec![probe_value()]);
        assert!(r.is_ok(), "{:?}", r.err().map(|e| e.message));
        assert_eq!(i.steps(), 5);
        LEFTS.with(|l| l.borrow().clone())
    };
    assert_eq!(lefts(true), vec![0; 5]);
    let bare: Vec<u64> = (1..=5).map(|k| u64::MAX - k).collect();
    assert_eq!(lefts(false), bare);
}

#[test]
fn a_bodys_run_goes_on_when_a_steps_finds_a_recording() {
    // A body that carries its whole function runs every `steps` of it in
    // its own `run`, which is no driver: a `steps` that finds a recording
    // asked for goes on to the next instruction there, and the recording
    // waits for a driver.
    let m = for_module(1);
    let args = || vec![Value::Int(0), Value::Int(4)];
    let (want_out, want) = vm_run_bare(&program(&m), args());
    assert!(want.is_ok());
    let mut styles = 0;
    for style in STYLES {
        let (name, turn, _, plan, _) = style;
        if turn != Turn::Whole || plan.is_some() {
            continue;
        }
        styles += 1;
        let (out, r, made, held) = in_style(style, || {
            let p = program_with_test_bodies(&m);
            let buf = Buf::default();
            let mut i = interp();
            i.out = Box::new(buf.clone());
            feedback::record_from_start(&mut i, feedback::WHOLE);
            let r = run_function(&mut i, &p, 0, args());
            (buf.text(), r, made(&i), i.point_held())
        });
        assert!(r.is_ok(), "{name}: {:?}", r.err().map(|e| e.message));
        assert_results_agree(&want, &r);
        assert_eq!(out, want_out, "{name}");
        // No driver counted a `steps`: the recording is still asked for.
        assert_eq!((made, held), (0, true), "{name}");
    }
    assert_eq!(styles, 2);
}

#[test]
fn a_recorded_run_starts_on_its_programs_own_machine() {
    // No run starts on the machine with bodies for a recording's sake:
    // the machine a program runs on carries its recordings, or lends its
    // frames for them.
    let m = for_module(1);
    let args = || vec![Value::Int(0), Value::Int(4)];
    let (out, r) = recorded(TestPlan::WHOLE, || vm_run_bare(&program(&m), args()));
    r.expect("ran");
    assert_eq!(out, "0\n1\n2\n3\n");
    assert_eq!(ran_on(), Some(Ran::Plain), "the tests' plan, no body");
    let (out, r) = recorded(TestPlan::WHOLE, || {
        vm_run_bare(&program_with_test_bodies(&m), args())
    });
    r.expect("ran");
    assert_eq!(out, "0\n1\n2\n3\n");
    assert_eq!(ran_on(), Some(Ran::Bodied), "the tests' plan, bodies");
    // Asked for as the command asks.
    let p = program(&m);
    let mut i = interp();
    feedback::record_from_start(&mut i, feedback::WHOLE);
    run_function(&mut i, &p, 0, args()).expect("ran");
    assert_eq!(ran_on(), Some(Ran::Plain), "asked for before the run");
    assert_eq!(made(&i), 1);
    let top = p.funcs.get(0).and_then(Proto::recorded);
    assert!(top.is_some_and(feedback::Record::started));
}

#[test]
fn a_recording_counts_its_steps_without_the_cold_function() {
    // The recording loop counts a `steps` by the budget's own logic. The
    // one `steps` that finds the recording is the cold function's, and no
    // other while the recording is open; the count and E515's place are
    // the unrecorded run's under every budget.
    let src = S5.replace("0..200", "0..20");
    let (done, total) = walker_stop(&src, 0);
    assert!(done.is_none());
    let stop = |budget: u64, record: bool| {
        let p = script_program(&src);
        let mut i = interp();
        i.set_max_steps(budget);
        if record {
            feedback::record_from_start(&mut i, feedback::WHOLE);
        }
        let before = at_the_stop();
        let e = run(&mut i, &p).err();
        let e = e.map(|d| (d.code, d.message, d.line, d.col));
        (e, i.steps(), at_the_stop() - before)
    };
    assert_eq!(stop(0, false), (None, total, 0));
    assert_eq!(stop(0, true), (None, total, 1));
    for budget in 1..=total + 1 {
        let (want, want_steps, _) = stop(budget, false);
        let (got, got_steps, cold) = stop(budget, true);
        assert_eq!((got, got_steps), (want, want_steps), "budget {budget}");
        assert_eq!(cold, 1, "budget {budget}");
    }
}

#[test]
fn a_recording_leaves_the_entry_frames_return_to_the_driver() {
    // A recording open when the top level returns: the recording loop
    // stops in front of the entry frame's `ret`, the driver runs it, and
    // the run's value is the unrecorded run's.
    let p = script_program(S5);
    let mut i = interp();
    feedback::record_from_start(&mut i, feedback::WHOLE);
    let whole = run(&mut i, &p);
    assert!(whole.is_ok(), "{:?}", whole.err().map(|e| e.message));
    assert_eq!(made(&i), 1);
    assert!(i.point_held(), "the recording is open when the run ends");
    // It saw the last statement in front of the return.
    let top = p.funcs.get(0).expect("the top level ran");
    assert!(sites_of(top).iter().any(saw_float), "{:?}", sites_of(top));
    let mut bare_i = interp();
    let bare = run(&mut bare_i, &script_program(S5));
    assert_results_agree(&bare, &whole);
    assert_eq!(i.steps(), bare_i.steps());
}

#[test]
fn an_error_in_a_recording_is_offered_to_the_tries_once() {
    // An error raised inside a recording comes out of the recording loop
    // and is offered to the tries by the driver's caller, once: the
    // handler and the `finally` run once each, and the recording goes on
    // in the handler.
    let src = "roll n = 0\nroll f = 0\nroll z = 0\ntry {\n  cough \"x\"\n} ashtray {\n  n += 1\n  z = n + 0.5\n} finally {\n  f += 1\n}\nexhale n, f, z\n";
    let ran = |record: bool| {
        let p = script_program(src);
        let buf = Buf::default();
        let mut i = interp();
        i.out = Box::new(buf.clone());
        if record {
            feedback::record_from_start(&mut i, feedback::WHOLE);
        }
        let r = run(&mut i, &p);
        assert!(r.is_ok(), "{:?}", r.err().map(|e| e.message));
        assert_eq!(made(&i), u32::from(record));
        (buf.text(), i.steps(), p)
    };
    let (want, want_steps, _) = ran(false);
    assert_eq!(want, "1 1 1.5\n");
    let (got, steps, p) = ran(true);
    assert_eq!((got, steps), (want, want_steps));
    let top = p.funcs.get(0).expect("the top level ran");
    assert!(sites_of(top).iter().any(saw_float), "{:?}", sites_of(top));
}

#[test]
fn a_recording_through_nested_callbacks_ends_in_e506() {
    // pull f(n) { <a step>; snuff [n].map(f) } recurses through a builtin
    // until E506. Under a recording of the whole run every level is a
    // machine that joins at its `steps` and lends its frames: the Rust
    // stack `cig` gives its evaluator holds that too, and the run ends
    // where the unrecorded run ends.
    let module_of = || {
        let mut rec = child_fn(
            "f",
            1,
            4,
            vec![
                steps(0, 1),
                abc(Op::NEWLIST, 1, 1, 0),
                abc(Op::APPENDLIST, 1, 0, 0),
                abc(Op::CELLGET, 2, 0, 0),
                abc(Op::CALLM, 1, 0, 1),
                ret(1),
            ],
        );
        rec.constants = vec![Constant::Str("map".into())];
        rec.upvalues = vec![captures(UpvalKind::ParentLocal, 0)];
        let mut f = main_fn(
            3,
            vec![
                abc(Op::CELLNEW, 0, 0, 0),
                Instr::abx(Op::CLOSURE, 0, 0),
                abc(Op::MOV, 1, 0, 0),
                Instr::asbx(Op::LOADINT, 2, 0),
                abc(Op::CALL, 1, 1, 0),
                ret(1),
            ],
        );
        f.children = vec![rec];
        module(f)
    };
    let end = |record: bool| {
        let m = module_of();
        std::thread::Builder::new()
            .stack_size(256 << 20)
            .spawn(move || {
                let p = program(&m);
                let mut i = interp();
                if record {
                    feedback::record_from_start(&mut i, feedback::WHOLE);
                }
                let r = run(&mut i, &p);
                assert_eq!(i.call_depth_for_tests(), 0, "the depth is given back");
                let joined = p.funcs.get(1).is_some_and(|f| f.recorded().is_some());
                (r.err().map(|e| (e.code, e.message)), i.steps(), joined)
            })
            .expect("thread")
            .join()
            .expect("joined")
    };
    let (bare, bare_steps, joined) = end(false);
    assert_eq!(bare.as_ref().map(|e| e.0), Some("E506"));
    assert!(!joined);
    let (got, steps, joined) = end(true);
    assert_eq!((got, steps), (bare, bare_steps));
    assert!(joined, "the callbacks' machines joined the recording");
}

#[test]
fn a_function_asked_for_again_is_recorded_again() {
    let p = script_program(S5);
    let mut i = interp();
    feedback::record_from_start(&mut i, 300);
    assert!(run(&mut i, &p).is_ok());
    assert_eq!(made(&i), 1);
    assert!(!i.point_held());
    // Whether it is asked for again is the samples' to say: what the last
    // recording saw refuses nothing.
    for times in 2..=3 {
        assert!(feedback::ask(&mut i));
        assert!(i.point_held());
        assert!(run(&mut i, &p).is_ok());
        assert_eq!(made(&i), times);
        assert!(!i.point_held());
    }
}

fn ask(i: &mut Interp, _: &[Value], _: Span) -> Result<Value, Diagnostic> {
    Ok(Value::bool(feedback::ask(i)))
}

/// A builtin of the tests that asks for a recording when it is called.
fn ask_value() -> Value {
    Value::Builtin(Rc::new(crate::value::Builtin {
        name: "ask",
        effect: crate::value::Effect::Pure,
        min_args: 0,
        max_args: Some(0),
        func: crate::value::BuiltinFn::With(ask),
        calls_back: false,
        repeats: true,
        changes: false,
    }))
}

#[test]
fn a_recording_asked_for_under_a_body_waits_for_the_driver() {
    // The top level has a body that carries the whole function. Its `run`
    // calls the tests' builtin, which asks; it then counts a `steps`
    // itself, and carries a call of `f`, whose `steps` the driver counts
    // under the body's floor. Neither starts the recording: native code
    // is on the stack under both.
    let mut f = main_fn(
        6,
        vec![
            steps(0, 1),
            abc(Op::MOV, 1, 0, 0),
            abc(Op::CALL, 1, 0, 0), // pc 2: ask()
            steps(0, 1),            // pc 3: the body's `run` counts it
            Instr::abx(Op::CLOSURE, 2, 0),
            abc(Op::MOV, 3, 2, 0),
            Instr::asbx(Op::LOADINT, 4, 5),
            abc(Op::CALL, 3, 1, 0), // pc 7: f(5), carried
            steps(0, 1),
            abc(Op::ADD, 5, 3, 3),
            ret(5),
        ],
    );
    f.arity = 1;
    f.children = vec![child_fn(
        "f",
        1,
        2,
        vec![steps(0, 1), abc(Op::ADD, 1, 0, 0), ret(1)],
    )];
    let m = module(f);
    let bare = run_function(&mut interp(), &program(&m), 0, vec![ask_value()]);
    assert_eq!(bare.as_ref().map(Value::repr).ok(), Some("20".to_string()));

    let p = program_resuming_at(&m, 0, &[0]);
    let mut i = interp();
    i.recordings = Some(Box::new(Recordings::lasting(1 << 40)));
    let (e, c) = (entered(), carried());
    let r = run_function(&mut i, &p, 0, vec![ask_value()]);
    // Which path it took: one body entered, and the call carried under it.
    assert_eq!((entered() - e, carried() - c), (1, 1));
    assert_eq!(ran_on(), Some(Ran::Bodied));
    assert!(r.is_ok(), "{:?}", r.err().map(|e| e.message));
    assert_results_agree(&bare, &r);
    assert_eq!(made(&i), 0, "nothing was started under the body");
    assert!((0..2).all(|f| p.funcs.get(f).is_none_or(|f| f.recorded().is_none())));
    assert!(i.point_held(), "the recording is still asked for");

    // The next `steps` a driver counts with nothing under it starts the
    // recording: a run of a program with bodies whose top level has none
    // to enter, on the same interpreter.
    let loops = for_module(1);
    let p = program_resuming_at(&loops, 0, &[]);
    let buf = Buf::default();
    i.out = Box::new(buf.clone());
    let e = entered();
    let r = run_function(&mut i, &p, 0, vec![Value::Int(0), Value::Int(4)]);
    assert!(r.is_ok(), "{:?}", r.err().map(|e| e.message));
    assert_eq!(buf.text(), "0\n1\n2\n3\n");
    assert_eq!((ran_on(), entered() - e), (Some(Ran::Bodied), 0));
    assert_eq!(made(&i), 1);
    let top = p.funcs.get(0).and_then(Proto::recorded);
    assert!(top.is_some_and(feedback::Record::started));
}

#[test]
fn an_ask_no_driver_takes_is_spent_after_its_steps() {
    // A loop wholly under a body, which asks before it: every `steps` of
    // it is the body's `run`'s, so no driver can take the recording. When
    // its eight steps have passed the ask is spent: it counts as one the
    // run made, nothing is started, and the point is let go, so the rest
    // of the loop is counted by the fast arms again.
    let mut f = main_fn(
        8,
        vec![
            steps(0, 1),
            abc(Op::MOV, 6, 2, 0),
            abc(Op::CALL, 6, 0, 0), // pc 2: ask()
            abc(Op::MOV, 2, 0, 0),
            abc(Op::MOV, 3, 1, 0),
            Instr::abx(Op::LOADK, 4, 0),
            steps(1, 0),
            Instr::asbx(Op::FORPREP, 2, 2),  // pc 7 -> 10
            steps(1, 1),                     // pc 8: one item
            Instr::asbx(Op::FORLOOP, 2, -2), // pc 9 -> 8
            steps(0, 0),                     // pc 10
            ret(4),
        ],
    );
    f.arity = 3;
    f.constants = vec![Constant::Int(1)];
    let m = module(f);
    let args = || vec![Value::Int(0), Value::Int(40), ask_value()];
    let mut bare_i = interp();
    let bare = run_function(&mut bare_i, &program(&m), 0, args());
    assert!(bare.is_ok(), "{:?}", bare.err().map(|e| e.message));
    assert_eq!(bare_i.steps(), 41);

    let p = program_resuming_at(&m, 0, &[0]);
    let mut i = interp();
    i.recordings = Some(Box::new(Recordings::lasting(8)));
    let (e, cold) = (entered(), at_the_stop());
    let r = run_function(&mut i, &p, 0, args());
    assert_eq!(entered() - e, 1, "the whole function under one body");
    assert_results_agree(&bare, &r);
    assert_eq!(i.steps(), bare_i.steps());
    assert_eq!(made(&i), 1, "the ask counts as a recording the run made");
    assert!(p.funcs.get(0).is_some_and(|f| f.recorded().is_none()));
    assert!(!i.point_held(), "the point is let go");
    assert!(!i.recordings.as_deref().is_some_and(Recordings::live));
    assert_eq!(i.left, bare_i.left);
    // Asked for at a count of 1: the `steps` that make the count 2 to 10
    // ask, and no later one.
    assert_eq!(at_the_stop() - cold, 9);
}

// ----- samples: an ordinary run finds its warm functions (decision 0004) -----

use super::feedback::{TestSampling, SAMPLING};
use cig_native::profile::{self, Profile};

/// `f` with every run this thread starts sampled as `plan` says: what `f`
/// gives, and the plan as the runs left it (the samples taken, the reads
/// of the kept profile).
fn sampled<T>(plan: TestSampling, f: impl FnOnce() -> T) -> (T, TestSampling) {
    SAMPLING.with(|s| *s.borrow_mut() = Some(plan));
    let out = f();
    let plan = SAMPLING.with(|s| s.borrow_mut().take());
    (out, plan.expect("the plan"))
}

/// A loop that calls a function: three steps a turn, two of the top level
/// and one of `inc`.
const SAMPLED: &str =
    "pull inc(n) {\n  snuff n + 1\n}\nroll t = 0\nfor i in 0..400 {\n  t = inc(t)\n}\n";

/// The pcs of the `steps` instructions of function `func`, ascending.
fn steps_of(p: &Program, func: usize) -> Vec<u32> {
    p.ready(func, Span::default()).expect("the function loads");
    let code = &p.funcs.get(func).expect("a function").code;
    code.iter()
        .flatten()
        .filter(|d| d.op == Op::STEPS)
        .map(|d| d.pc)
        .collect()
}

/// A kept profile of `p` as a run sampled every `quantum` steps with
/// recordings of `w` steps reads it, with each of `settled` settled by runs
/// longer than any here, which had samples at every `steps` of it.
fn kept_of(p: &Program, quantum: u32, w: u64, settled: &[usize]) -> Profile {
    let module = p.hash.expect("opened from its bytes");
    let mut kept = Profile::new(module, quantum, w, feedback::WARM);
    for func in settled {
        let index = u32::try_from(*func).expect("an index");
        let mut f = profile::Function::new(index, profile::Bucket::Samples(20));
        f.settled = true;
        let at = |pc: u32| profile::Loop { pc, bucket: 20 };
        f.loops = steps_of(p, *func).into_iter().map(at).collect();
        kept.functions.push(f);
    }
    kept.functions.sort_by_key(|f| f.index);
    kept
}

#[test]
fn a_sample_falls_each_quantum_of_steps_in_the_function_on_top_at_its_steps() {
    let bare = {
        let mut i = interp();
        run(&mut i, &script_program(SAMPLED)).expect("ran");
        i.steps()
    };
    let p = script_program(SAMPLED);
    let inc = func_named(&p, "inc");
    let mut i = interp();
    // Everything settled: no recording is asked for, and every sample is
    // the cold function's own.
    let mut plan = TestSampling::every(7, 3);
    plan.kept = Some(kept_of(&p, 7, 3, &[0, inc]));
    let (r, plan) = sampled(plan, || run(&mut i, &p));
    r.expect("ran");
    assert_eq!(i.steps(), bare, "a sample counts no step");
    assert_eq!(made(&i), 0);
    // Each a quantum on from the one before, at the first `steps` there.
    let mut due = 7;
    for (count, func, pc) in &plan.at {
        // A `steps` of this script counts one step or two.
        assert!(
            (due..=due + 1).contains(count),
            "a sample at {count}, due at {due}"
        );
        due = count + 7;
        let func = func.expect("a frame is on top");
        let d = p.funcs.get(func).and_then(|f| f.code.get(*pc as usize));
        let op = d.and_then(Option::as_ref).map(|d| d.op);
        assert_eq!(op, Some(Op::STEPS), "fn{func} at {pc}");
    }
    assert!(bare < due, "no sample point was passed: {bare} steps");
    assert!((bare / 8..=bare / 7).contains(&(plan.at.len() as u64)));
    let table = i.samples.as_deref().expect("the table");
    assert_eq!(table.all(), plan.at.len() as u64);
    assert_eq!(table.none(), 0);
    // The function on top is credited: a third of the steps are `inc`'s.
    let of = |func: usize| plan.at.iter().filter(|s| s.1 == Some(func)).count() as u32;
    assert_eq!((table.of(inc), table.of(0)), (of(inc), of(0)));
    let third = plan.at.len() as u32 / 3;
    assert!(
        of(inc).abs_diff(third) <= 2,
        "{} of {}",
        of(inc),
        plan.at.len()
    );
    // The quantum is the samples' distance: a sample due at a `steps`
    // that counts one falls at that count, not a step after it.
    let exact = plan.at.windows(2).filter(|w| w[1].0 - w[0].0 == 7).count();
    assert!(exact * 2 > plan.at.len(), "{exact} of {}", plan.at.len());
    // And each `steps` instruction a sample fell at has its count.
    for (_, func, pc) in &plan.at {
        let same = |s: &&(u64, Option<usize>, u32)| (s.1, s.2) == (*func, *pc);
        let n = plan.at.iter().filter(same).count() as u32;
        assert_eq!(table.at(func.unwrap_or(0), *pc), n);
    }
}

/// What a run would keep of what it found.
fn news(
    i: &mut Interp,
    p: &Rc<Program>,
    built: Option<&feedback::Built>,
) -> Option<cig_native::profile::Profile> {
    feedback::found(i, p, built, 2).and_then(|found| found.news)
}

/// Steps machine code counted are nobody's sample: the point it carried the
/// count past moves on until a quantum of the VM's own steps has gone by.
#[test]
fn the_steps_machine_code_counts_bring_no_sample() {
    // What a `steps` at the point does: is it a sample, and then the next.
    let sampled = |i: &mut Interp| {
        let taken = i.sample_due() && i.sample_is_the_vms();
        if taken {
            i.sample_from_here();
        }
        i.debug_check_left();
        taken
    };
    let mut i = interp();
    i.arm_samples((100, Apart::always(100)), 1, [0; 32]);
    i.add_steps(40);
    i.add_steps_of_code(500);
    assert!(
        i.sample_due() && !sampled(&mut i),
        "40 of 100 were the VM's"
    );
    assert_eq!(i.sample_at_for_tests(), 540 + 60);
    // A loop whose every turn is one step here and a thousand in code.
    for turn in 1..=60 {
        i.add_steps_of_code(1_000);
        i.add_steps(1);
        assert_eq!(sampled(&mut i), turn == 60, "turn {turn}");
    }
    // From a sample a whole quantum on, and one the VM reaches alone.
    assert_eq!(i.sample_at_for_tests(), i.steps() + 100);
    i.add_steps(99);
    assert!(!sampled(&mut i));
    i.add_steps(1);
    assert!(sampled(&mut i));
    // A point more than a quantum past is one sample, as it always was.
    i.add_steps(1_000);
    assert!(sampled(&mut i));
    assert_eq!(i.sample_at_for_tests(), i.steps() + 100);
}

#[test]
fn a_run_that_was_not_armed_takes_no_sample() {
    // `Interp::new` arms nothing: a run on the VM that nothing armed, and
    // one on the tree-walker, make no table.
    let p = script_program(SAMPLED);
    let mut i = interp();
    run(&mut i, &p).expect("ran");
    assert!(i.samples.is_none() && i.sampling().is_none());
    assert_eq!(i.sample_at_for_tests(), u64::MAX);
    assert!(feedback::found(&mut i, &p, None, 2).is_none());
    let ast = crate::syntax::parse(SAMPLED).expect("parses");
    let mut w = interp();
    w.run_program(&ast).expect("ran");
    assert!(w.samples.is_none() && w.sampling().is_none());
}

#[test]
fn the_sample_point_is_armed_once_and_a_recording_neither_loses_nor_moves_it() {
    let mut i = interp();
    i.arm_samples((61, Apart::always(61)), 1, [0; 32]);
    // The countdown stops a step short of the point: the `steps` that
    // brings the count to it is the one that reaches the cold function.
    assert_eq!((i.sample_at_for_tests(), i.left), (61, 60));
    i.add_steps(5);
    // Armed again: the point stays where it was.
    i.arm_samples((7, Apart::always(7)), 2, [1; 32]);
    assert_eq!((i.sample_at_for_tests(), i.left), (61, 55));
    assert_eq!(i.sampling(), Some((61, 1, [0; 32])));
    i.debug_check_left();
    // A recording holds the point, and lets it go to the sample point.
    i.hold_point();
    assert!(i.point_held() && i.left == 0);
    i.release_point();
    assert!(!i.point_held());
    assert_eq!((i.sample_at_for_tests(), i.left), (61, 55));
    // A sample taken while the point is held leaves it held.
    i.hold_point();
    i.sample_from_here();
    assert!(i.point_held() && i.left == 0);
    i.release_point();
    assert_eq!((i.sample_at_for_tests(), i.left), (66, 60));
    i.debug_check_left();
    // A budget that ends first is the stop, and the sample point comes back.
    i.set_max_steps(20);
    assert_eq!(i.left, 15);
    i.set_max_steps(0);
    assert_eq!(i.left, 60);
    i.stop_sampling();
    assert_eq!((i.sample_at_for_tests(), i.left), (u64::MAX, u64::MAX - 5));
    assert_eq!(
        i.sampling(),
        Some((61, 1, [0; 32])),
        "what it was armed with stays"
    );

    // In a run: the samples fall where they fall with nothing recorded.
    let taken = |settled: bool| {
        let p = script_program(SAMPLED);
        let inc = func_named(&p, "inc");
        let mut i = interp();
        let mut plan = TestSampling::every(61, 16);
        if settled {
            plan.kept = Some(kept_of(&p, 61, 16, &[0, inc]));
        }
        let (r, plan) = sampled(plan, || run(&mut i, &p));
        r.expect("ran");
        let live = i.recordings.as_deref().is_some_and(Recordings::live);
        assert_eq!(i.point_held(), live);
        (plan.at, made(&i))
    };
    let (quiet, none) = taken(true);
    let (recorded, some) = taken(false);
    assert_eq!(none, 0);
    assert!(some >= 2, "{some} recordings");
    assert!(quiet.len() >= 15, "{} samples", quiet.len());
    assert_eq!(recorded, quiet);
}

#[test]
fn a_functions_fourth_sample_asks_for_a_recording_of_it_and_the_profile_is_read_once() {
    let looped = |turns: u32| format!("roll t = 0\nfor i in 0..{turns} {{\n  t = t + 1\n}}\n");
    let ran = |src: &str| {
        let p = script_program(src);
        let mut i = interp();
        let ((r, found), plan) = sampled(TestSampling::every(61, 16), || {
            let r = run(&mut i, &p);
            (r, news(&mut i, &p, None))
        });
        r.expect("ran");
        (p, i, found, plan)
    };
    // Three samples: nothing is read, nothing recorded, nothing found.
    let (_, i, found, plan) = ran(&looped(110));
    assert_eq!(plan.at.len(), 3, "{} steps", i.steps());
    assert_eq!(plan.reads, 0);
    assert!(i.recordings.is_none() && found.is_none());
    // Four and more: read once, and recorded from the fourth.
    let (p, i, found, plan) = ran(&looped(400));
    assert!(plan.at.len() >= 12, "{} samples", plan.at.len());
    assert_eq!(
        plan.reads, 1,
        "at the first warm function, and not again at the end"
    );
    let recordings = i.recordings.as_deref().expect("asked for");
    assert_eq!(recordings.w(), 16);
    let due = 1 + (plan.at.len() / 4).ilog2();
    assert_eq!(recordings.times(0), due, "at the fourth, the eighth, …");
    let top = p.funcs.get(0).and_then(Proto::recorded).expect("a record");
    assert!(top.started());
    // What the run found: the function, its bucket, its loop, its sites.
    let found = found.expect("a warm function is new");
    let n = i.samples.as_deref().map_or(0, |t| t.of(0));
    assert_eq!(n as usize, plan.at.len());
    assert_eq!(
        (found.module, found.quantum, found.window, found.warm),
        (p.hash.expect("its hash"), 61, 16, feedback::WARM)
    );
    assert_eq!(found.judged, profile::NOT_JUDGED);
    assert_eq!(found.maker, profile::NO_MAKER, "no mark, so no maker");
    assert_eq!(found.functions.len(), 1);
    let f = &found.functions[0];
    assert_eq!(f.index, 0);
    assert_eq!(
        f.bucket,
        profile::Bucket::Samples(31 - n.leading_zeros() as u8)
    );
    assert!(f.settled, "every recording it was due was asked for");
    assert!(!f.sites.is_empty());
    assert!(!f.loops.is_empty());
    let table = i.samples.as_deref().expect("the table");
    for l in &f.loops {
        let at = table.at(0, l.pc);
        assert!(
            at >= 1 && l.bucket == 31 - at.leading_zeros() as u8,
            "{l:?}"
        );
    }
    assert!(f.left.is_empty() && f.closed.is_empty() && f.lost == 0);
    found.check().expect("a profile the writer takes");
}

/// One run of `p`, sampled every 61 steps with recordings of 16, that
/// reads `kept` as its kept profile: what it found, how many recordings it
/// made, and where its samples fell.
fn one_run(p: &Rc<Program>, kept: Option<Profile>) -> (Option<Profile>, u32, Vec<u64>) {
    let mut i = interp();
    let mut plan = TestSampling::every(61, 16);
    plan.kept = kept;
    let ((r, found), plan) = sampled(plan, || {
        let r = run(&mut i, p);
        (r, news(&mut i, p, None))
    });
    r.expect("ran");
    assert!(plan.reads <= 1, "the kept profile is read once a run");
    (found, made(&i), plan.at.iter().map(|s| s.0).collect())
}

/// What `profiles::keep` makes of `kept` and `found`, with no tin.
fn kept_after(kept: Option<&Profile>, found: &Profile) -> Profile {
    crate::burn::profiles::after(kept, found).expect("of one module and one measure")
}

#[test]
fn a_script_run_again_settles_and_then_finds_nothing_new() {
    let p = || script_program(SAMPLED);
    let (found, first_made, at) = one_run(&p(), None);
    let found = found.expect("warm functions are new");
    assert!(first_made >= 2, "{first_made}");
    // Two runs of one script take the same samples and find the same.
    let (again, again_made, again_at) = one_run(&p(), None);
    assert_eq!(
        (again.as_ref(), again_made, &again_at),
        (Some(&found), first_made, &at)
    );
    // What the first write keeps: the records, none of them settled.
    let kept = kept_after(None, &found);
    assert!(!kept.functions.is_empty() && kept.functions.iter().all(|f| !f.settled));
    // The second run records what the first one did, sees nothing the
    // profile has not, and settles every warm function.
    let (found, second_made, second_at) = one_run(&p(), Some(kept.clone()));
    let found = found.expect("newly settled functions");
    assert_eq!((second_made, &second_at), (first_made, &at));
    let settled = kept_after(Some(&kept), &found);
    let sites = |p: &Profile| -> Vec<_> { p.functions.iter().map(|f| f.sites.clone()).collect() };
    assert_eq!(sites(&settled), sites(&kept));
    let warm = |f: &&profile::Function| f.bucket != profile::Bucket::Reached;
    assert!(settled.functions.iter().filter(warm).count() >= 2);
    assert!(settled.functions.iter().filter(warm).all(|f| f.settled));
    // The third: nothing is recorded, and nothing is new.
    assert_eq!(one_run(&p(), Some(settled)), (None, 0, at));
}

/// A top level in three phases, each a loop of its own over values of its
/// own kind.
const PHASES: &str = "roll a = 0
roll b = 0.5
roll c = \"\"\nfor i in 0..700 {\n  a = a + i\n}\nfor i in 0..700 {\n  b = b * 1.5\n}\nfor i in 0..700 {\n  c = c + \"x\"\n}\n";

#[test]
fn every_phase_of_a_long_function_is_recorded() {
    // Settled by the first of its windows again, as it was, the function
    // kept what its first loop saw and nothing of the others, for good.
    let p = script_program(PHASES);
    let (found, _, _) = one_run(&p, None);
    let found = found.expect("a warm function is new");
    let seen_at = |ops: &[Op]| -> Vec<profile::Seen> {
        let code = &p.funcs.get(0).expect("the top level").code;
        let f = found.functions.first().expect("the top level's record");
        let pcs = code.iter().flatten().filter(|d| ops.contains(&d.op));
        pcs.filter_map(|d| f.sites.iter().find(|s| s.pc == d.pc))
            .map(|s| s.seen.clone())
            .collect()
    };
    assert!(!seen_at(&[Op::ADD]).is_empty(), "the ints");
    assert!(!seen_at(&[Op::MULK]).is_empty(), "the floats");
    assert!(!seen_at(&[Op::ADDK]).is_empty(), "the strings");
}

#[test]
fn a_path_no_run_took_before_opens_a_settled_function_again() {
    // `work` takes the branch its argument says. Two runs of the first
    // settle it; a run that spends its time in the second is recorded.
    let script = |arg: u32| {
        format!(
            "pull work(k) {{
  roll t = 0
  if k == 0 {{
    for i in 0..900 {{
      t = t + 1
    }}
  }} else {{
    for i in 0..900 {{
      t = t * 1
    }}
  }}
  snuff t
}}
roll r = work({arg})
"
        )
    };
    let (first, second) = (script_program(&script(0)), script_program(&script(1)));
    let work = func_named(&first, "work") as u32;
    assert_eq!(
        steps_of(&first, work as usize),
        steps_of(&second, work as usize)
    );
    let (found, _, _) = one_run(&first, None);
    let kept = kept_after(None, &found.expect("new"));
    let (found, _, _) = one_run(&first, Some(kept.clone()));
    let kept = kept_after(Some(&kept), &found.expect("settled"));
    let of = |p: &Profile| p.functions.iter().find(|f| f.index == work).cloned();
    assert!(of(&kept).is_some_and(|f| f.settled));
    assert_eq!(one_run(&first, Some(kept.clone())).1, 0, "nothing is asked");
    // The other branch: recorded, its site is new, and not settled by it.
    let kept = under_the_name_of(&second, &kept);
    let (found, recorded, _) = one_run(&second, Some(kept.clone()));
    assert!(recorded >= 1, "a place that is new turned warm");
    let opened = kept_after(Some(&kept), &found.expect("a site that is new"));
    let (was, now) = (of(&kept).expect("kept"), of(&opened).expect("kept"));
    assert!(now.sites.len() > was.sites.len() && !now.settled);
    // A run of it after that agrees, and it is settled for both.
    let (found, _, _) = one_run(&second, Some(opened.clone()));
    let settled = kept_after(Some(&opened), &found.expect("settled again"));
    assert!(of(&settled).is_some_and(|f| f.settled));
    assert_eq!(one_run(&second, Some(settled.clone())).1, 0);
    let given = under_the_name_of(&first, &settled);
    assert_eq!(one_run(&first, Some(given)).1, 0);
}

#[test]
fn a_profile_with_no_room_is_asked_for_nothing_it_would_drop() {
    // A kept profile past three quarters of its bound, with no record of
    // this script's functions: they are not recorded, and nothing is new.
    let p = script_program(SAMPLED);
    let mut full = kept_of(&p, 61, 16, &[]);
    let mut index = 1_000;
    while !crate::burn::profiles::full(&full) {
        let mut f = profile::Function::new(index, profile::Bucket::Samples(9));
        let at = |pc: u32| profile::Loop { pc, bucket: 9 };
        f.loops = (0..200).map(at).collect();
        full.functions.push(f);
        index += 1;
    }
    let (_, recorded, _) = one_run(&p, Some(full));
    assert_eq!(recorded, 0);
}

#[test]
fn a_function_the_kept_profile_says_is_settled_is_not_recorded() {
    let p = script_program(SAMPLED);
    let inc = func_named(&p, "inc");
    let recorded_with = |settled: &[usize]| {
        let p = script_program(SAMPLED);
        let mut i = interp();
        let mut plan = TestSampling::every(61, 16);
        plan.kept = Some(kept_of(&p, 61, 16, settled));
        let (r, _) = sampled(plan, || run(&mut i, &p));
        r.expect("ran");
        let started = |f: usize| i.recordings.as_deref().map_or(0, |r| r.times(f));
        (started(0), started(inc))
    };
    assert_eq!(recorded_with(&[0, inc]), (0, 0));
    let (top, callee) = recorded_with(&[inc]);
    assert!(top >= 1 && callee == 0, "{top} {callee}");
    let (top, callee) = recorded_with(&[0]);
    assert!(top == 0 && callee >= 1, "{top} {callee}");
    // One measured with other values says nothing of this run's functions.
    let mut i = interp();
    let mut plan = TestSampling::every(61, 16);
    plan.kept = Some(kept_of(&p, 4096, 16, &[0, inc]));
    let (r, _) = sampled(plan, || run(&mut i, &p));
    r.expect("ran");
    assert!(made(&i) >= 1);
}

/// `functions` pulls with a loop each, called one after the other with
/// `turns` turns.
fn loops_in_turn(functions: usize, turns: usize) -> Rc<Program> {
    let pulls = (1..=functions).map(|k| {
        format!(
            "pull w{k}(n) {{\n  roll t = 0\n  for i in 0..n {{\n    t = t + {k}\n  }}\n  snuff t\n}}\n"
        )
    });
    let calls = (1..=functions).map(|k| format!("roll r{k} = w{k}({turns})\n"));
    script_program(&pulls.chain(calls).collect::<String>())
}

#[test]
fn every_warm_function_of_a_run_gets_every_window_it_is_due() {
    // Five functions, each of more samples than the one before could leave
    // room for under a fixed number of recordings a run.
    let p = loops_in_turn(5, 2400);
    let mut i = interp();
    let (r, plan) = sampled(TestSampling::every(61, 16), || run(&mut i, &p));
    r.expect("ran");
    let (table, recordings) = (i.samples.as_deref(), i.recordings.as_deref());
    let (table, recordings) = (table.expect("sampled"), recordings.expect("asked for"));
    for k in 1..=5 {
        let f = func_named(&p, &format!("w{k}"));
        assert!(table.of(f) >= 64, "{} samples", table.of(f));
        let due = 1 + (table.of(f) / feedback::WARM).ilog2();
        assert_eq!(recordings.times(f), due, "w{k}");
    }
    assert!(made(&i) >= 25, "{} recordings", made(&i));
    assert!(made(&i) <= plan.at.len() as u32 / feedback::WARM);
}

/// A frame of function `func`, for a sample no machine takes.
fn frame_of(func: usize) -> Frame {
    Frame::new(func, 0, 0, NO_UPVALUES, 0, 0)
}

#[test]
fn a_window_due_while_another_is_asked_for_is_asked_for_at_a_later_sample() {
    // No driver takes the recording the fourth sample asks for, as when
    // native code lies under the machine: the eighth finds it asked for
    // still. Once its steps have passed it is spent, and the ninth asks for
    // the window the eighth was due.
    let p = loops_in_turn(1, 1);
    let w1 = func_named(&p, "w1");
    let mut i = interp();
    let asked = |i: &Interp| i.recordings.as_deref().is_some_and(Recordings::live);
    sampled(TestSampling::every(61, 16), || {
        feedback::sample_in_tests(&mut i, &p);
        for n in 1..=8 {
            feedback::sample(&mut i, &p, &[frame_of(w1)], 0);
            assert_eq!(asked(&i), n >= 4, "after {n}");
        }
        let now = i.steps();
        i.set_steps(now + 17);
        assert!(!feedback::at_the_stop(&mut i));
        assert!(!asked(&i));
        assert_eq!(made(&i), 1, "spent, and counted");
        feedback::sample(&mut i, &p, &[frame_of(w1)], 0);
        assert!(asked(&i));
        // Two windows it was due and did not get: the run saw nothing of
        // it, and does not say that there is nothing.
        let found = news(&mut i, &p, None).expect("a warm function");
        let f = found.functions.iter().find(|f| f.index as usize == w1);
        assert!(f.is_some_and(|f| !f.settled && f.sites.is_empty()));
    });
}

#[test]
fn functions_that_share_a_long_run_all_settle_in_its_second() {
    // Two hot functions that would each be due more than half of a fixed
    // number of recordings never got all of theirs: no run settled either,
    // and every run recorded again.
    let p = loops_in_turn(2, 6000);
    let (found, first, _) = one_run(&p, None);
    let kept = kept_after(None, &found.expect("new"));
    let (found, second, _) = one_run(&p, Some(kept.clone()));
    assert_eq!(first, second);
    let settled = kept_after(Some(&kept), &found.expect("settled"));
    let warm = |f: &&profile::Function| f.bucket != profile::Bucket::Reached;
    assert!(settled.functions.iter().filter(warm).count() >= 2);
    assert!(settled.functions.iter().filter(warm).all(|f| f.settled));
    let (found, third, _) = one_run(&p, Some(settled));
    assert_eq!((found, third), (None, 0));
}

#[test]
fn a_run_that_ends_in_a_recording_saw_all_it_did_and_nothing_goes_on_in_it() {
    // The window that opens at the fourth sample is longer than the run.
    // What it saw is all there was to see, and the script's next run ends
    // in the same place: waiting for a run that does not would wait for
    // good.
    let p = loops_in_turn(1, 300);
    let settled = |w: u64| {
        let mut i = interp();
        let ((r, found), _) = sampled(TestSampling::every(61, w), || {
            let r = run(&mut i, &p);
            let open = i.point_held();
            assert_eq!(open, w > 1_000, "the run ended in it");
            // The script has ended: what follows is not recorded.
            feedback::end(&mut i);
            assert!(!i.point_held());
            assert!(!i.recordings.as_deref().is_some_and(Recordings::live));
            (r, news(&mut i, &p, None))
        });
        r.expect("ran");
        let index = func_named(&p, "w1") as u32;
        let found = found.expect("new");
        let f = found.functions.iter().find(|f| f.index == index);
        f.expect("w1 is warm").settled
    };
    assert!(settled(16));
    assert!(settled(1 << 20));
}

/// `work` with its argument set to `arg`, called once at the top: a run of
/// one script on an input of its own. Every such program has the same
/// `work`, so a profile of one stands for all under its own module's name.
fn working_on(work: &str, arg: u32) -> Rc<Program> {
    script_program(&format!("{work}roll r = work({arg})\n"))
}

/// `kept`, as if `p` were the module it was kept for.
fn under_the_name_of(p: &Program, kept: &Profile) -> Profile {
    Profile {
        module: p.hash.expect("its hash"),
        ..kept.clone()
    }
}

/// What two runs of `p` alike leave behind, given `kept`: the second finds
/// nothing the first did not, and settles.
fn settled_by_two(p: &Rc<Program>, kept: Option<Profile>) -> Profile {
    let (found, _, _) = one_run(p, kept.clone());
    let once = match found {
        Some(found) => kept_after(kept.as_ref(), &found),
        None => return kept.expect("nothing new, so something was kept"),
    };
    let (found, _, _) = one_run(p, Some(once.clone()));
    let twice = found.map_or(once.clone(), |found| kept_after(Some(&once), &found));
    assert_eq!(one_run(p, Some(twice.clone())).0, None, "a third is quiet");
    twice
}

/// What `kept` says of what `work` of `p` adds: the left operand's set at
/// its one `addk` of `k`.
fn adds_to(p: &Program, kept: &Profile, k: i64) -> Option<TagSet> {
    let work = func_named(p, "work");
    p.ready(work, Span::default()).expect("loads");
    let proto = p.funcs.get(work).expect("work");
    let is = |d: &&DecodedInstr| {
        d.op == Op::ADDK && matches!(proto.consts.get(d.c as usize), Some(Value::Int(n)) if *n == k)
    };
    let pc = proto.code.iter().flatten().find(is).expect("adds it").pc;
    let f = kept.functions.iter().find(|f| f.index as usize == work)?;
    match f.sites.iter().find(|s| s.pc == pc)?.seen {
        profile::Seen::Operands { left, .. } => Some(left),
        _ => None,
    }
}

#[test]
fn a_run_longer_than_any_before_it_is_recorded_where_it_goes_further() {
    // One loop, one place. It adds to an integer for 1,500 turns, and to a
    // float after them. Short runs settle the integer.
    let work = "pull work(n) {\n  roll t = 0\n  for i in 0..n {\n    if i == 1500 {\n      t = 0.5\n    }\n    t = t + 7\n  }\n  snuff t\n}\n";
    let (short, long) = (working_on(work, 1_000), working_on(work, 12_000));
    let kept = settled_by_two(&short, None);
    assert_eq!(adds_to(&short, &kept, 7), Some(TagSet::INT));
    assert_eq!(one_run(&short, Some(kept.clone())).1, 0, "nothing is asked");
    let given = under_the_name_of(&long, &kept);
    let (found, recorded, _) = one_run(&long, Some(given.clone()));
    assert!(
        (1..=4).contains(&recorded),
        "{recorded}: only past the kept bucket"
    );
    let more = kept_after(Some(&given), &found.expect("a float is new"));
    let both = TagSet::INT.join(TagSet::FLOAT);
    assert_eq!(adds_to(&long, &more, 7), Some(both));
    // And it settles again, for runs of either length.
    let kept = settled_by_two(&long, Some(more));
    assert_eq!(one_run(&long, Some(kept.clone())).1, 0);
    let given = under_the_name_of(&short, &kept);
    assert_eq!(one_run(&short, Some(given)).1, 0);
}

#[test]
fn a_place_with_a_few_samples_is_not_one_the_profile_saw_warm() {
    // The second loop of a short run takes a sample or two, after the last
    // window the function was due: its place is in the file and nothing it
    // does is. A run that spends its time there is recorded there.
    let work = "pull work(n) {\n  roll t = 0\n  for i in 0..2000 {\n    t = t + 1\n  }\n  roll u = 0.5\n  for i in 0..n {\n    u = u + 7\n  }\n  snuff u\n}\n";
    let (short, long) = (working_on(work, 60), working_on(work, 1_500));
    let kept = settled_by_two(&short, None);
    assert_eq!(adds_to(&short, &kept, 7), None, "no window fell there");
    let given = under_the_name_of(&long, &kept);
    let (found, recorded, _) = one_run(&long, Some(given.clone()));
    assert!(recorded >= 1);
    let more = kept_after(Some(&given), &found.expect("sites that are new"));
    assert_eq!(adds_to(&long, &more, 7), Some(TagSet::FLOAT));
}

#[test]
fn every_place_that_turns_warm_is_recorded_wherever_the_windows_fall() {
    // The windows of a function lie at its doublings, and the second loop
    // is over long before the next: it is recorded at its own fourth
    // sample. The places of one loop share a window.
    let work = "pull work(n) {\n  roll t = 0\n  for i in 0..n {\n    t = t + 1\n    t = t + 2\n    t = t + 3\n  }\n  roll u = 0.5\n  for i in 0..300 {\n    u = u + 7\n  }\n  snuff u\n}\n";
    let p = working_on(work, 4_000);
    let (found, recorded, at) = one_run(&p, None);
    let kept = kept_after(None, &found.expect("new"));
    assert_eq!(adds_to(&p, &kept, 7), Some(TagSet::FLOAT));
    assert_eq!(adds_to(&p, &kept, 3), Some(TagSet::INT));
    let due = 1 + (at.len() as u32 / feedback::WARM).ilog2();
    assert!(
        (due + 1..=due + 2).contains(&recorded),
        "{recorded} for {due}"
    );
}

#[test]
fn a_builtins_callback_is_sampled_and_recorded_on_the_machine_that_calls_it() {
    // `map` calls `bump` for every element on one machine of its own: the
    // samples, the ask and the recording are that machine's.
    let src = "pull bump(x) {\n  snuff x + 1\n}\nroll xs = []\nfor i in 0..300 {\n  xs.push(i)\n}\nstick ys = xs.map(bump)\nroll n = ys.len()\n";
    let ran = |quantum: Option<u64>| {
        let p = script_program(src);
        let mut i = interp();
        let r = match quantum {
            Some(q) => sampled(TestSampling::every(q, 5), || run(&mut i, &p)).0,
            None => run(&mut i, &p),
        };
        (p, r.expect("ran"), i)
    };
    let (_, want, bare) = ran(None);
    for quantum in [7, 61] {
        let (p, got, i) = ran(Some(quantum));
        assert!(same(&got, &want, &mut Vec::new()), "quantum {quantum}");
        assert_eq!(i.steps(), bare.steps(), "quantum {quantum}");
        let bump = func_named(&p, "bump");
        let table = i.samples.as_deref().expect("the table");
        assert!(
            table.of(bump) >= feedback::WARM,
            "quantum {quantum}: {}",
            table.of(bump)
        );
        assert_eq!(table.none(), 0);
        let recordings = i.recordings.as_deref().expect("asked for");
        assert!(recordings.times(bump) >= 1, "quantum {quantum}");
        let record = p
            .funcs
            .get(bump)
            .and_then(Proto::recorded)
            .expect("a record");
        assert!(
            record.started(),
            "quantum {quantum}: started on the callback"
        );
        let proto = p.funcs.get(bump).expect("bump");
        assert!(
            !seen_at(proto, &[Op::ADD, Op::ADDK]).is_empty(),
            "quantum {quantum}"
        );
        assert_eq!(i.point_held(), recordings.live());
    }
}

#[test]
fn the_marks_of_a_body_are_kept_only_of_an_entry_built_from_the_kept_profile_as_it_stands() {
    use cig_native::Context;
    let p = script_program(SAMPLED);
    let inc = func_named(&p, "inc");
    let index = u32::try_from(inc).expect("an index");
    let native = super::native::Native::for_tests_resuming_at(p.heads.len(), inc, &[0]);
    assert!(p.native.set(Some(native)).is_ok());
    p.ready(inc, Span::default()).expect("loads");
    let proto = p.funcs.get(inc).expect("inc");
    let native = p.native().expect("native code");
    let body = native
        .body_of(inc, proto.lines(), |_| None)
        .expect("a body that is held");
    // 64 leaves on a guess at pc 2, and one fewer at pc 1.
    let mut ctx = Context::new(0, 0);
    for n in 0..126 {
        native.left(
            &p.functions,
            (inc, body, 0),
            (inc, 1 + n % 2),
            (1, 0),
            &mut ctx,
        );
    }
    native.left(&p.functions, (inc, body, 0), (inc, 2), (1, 0), &mut ctx);
    // The give-up rule closes the body's one resume point.
    let closed = || p.native_marks().iter().any(|m| !m.closed.is_empty());
    for _ in 0..1000 {
        if closed() {
            break;
        }
        body.missed(0, || 0);
    }
    assert_eq!(
        p.native_marks(),
        [super::native::Marks {
            func: inc,
            closed: vec![0],
            left: vec![(1, 63), (2, 64)]
        }]
    );
    // The kept profile the entry was built from holds one lost build.
    let maker = [7; 32];
    let mut kept = kept_of(&p, 61, 16, &[inc]);
    kept.functions[0].lost = 1;
    kept.maker = maker;
    let handed = crate::burn::profiles::handed(&kept, &maker).expect("handed");
    let found_after = |steps: u64, built: Option<feedback::Built>, kept: Option<Profile>| {
        let mut i = interp();
        let mut plan = TestSampling::every(61, 16);
        plan.kept = kept;
        let (found, plan) = sampled(plan, || {
            feedback::sample_in_tests(&mut i, &p);
            i.set_steps(steps);
            news(&mut i, &p, built.as_ref())
        });
        (found, plan.reads)
    };
    let found_for = |built, kept| found_after(0, built, kept);
    let built = |profile: [u8; 32]| Some(feedback::Built { profile, maker });
    // Built from the kept profile as it stands: its marks, under its maker.
    let (found, reads) = found_for(built(handed.hash), Some(kept.clone()));
    let found = found.expect("the marks are new");
    assert_eq!(reads, 1, "read at the end, where no function turned warm");
    assert_eq!(found.maker, maker);
    assert_eq!(found.functions.len(), 1);
    let f = &found.functions[0];
    assert_eq!((f.index, f.lost, &f.closed), (index, 2, &vec![0]));
    assert_eq!(
        f.left,
        [profile::Left { pc: 2, count: 1 }],
        "63 leaves are no window"
    );
    // In a run of 650,000 steps 64 leaves cost nothing. A way in that was closed is a mark in
    // any run.
    let (long, _) = found_after(650_000, built(handed.hash), Some(kept.clone()));
    let long = &long.expect("a way in was closed").functions[0];
    assert_eq!((long.left.len(), &long.closed, long.lost), (0, &vec![0], 2));
    assert_eq!(f.bucket, profile::Bucket::Reached);
    found.check().expect("a profile the writer takes");
    let mut merged = kept.clone();
    merged.merge(&found).expect("merges");
    // Kept, the profile no longer hands over what the entry was built from.
    let after = crate::burn::profiles::handed(&merged, &maker).expect("handed");
    assert_ne!(after.hash, handed.hash);
    assert_eq!(
        found_for(built(handed.hash), Some(merged)).0,
        None,
        "so no mark twice"
    );
    // Built from another profile, from none, with no kept profile, and a
    // run with no entry: no mark, no lost build, no maker, nothing new.
    assert_eq!(found_for(built([9; 32]), Some(kept.clone())).0, None);
    let none = cig_native::cache::NO_PROFILE;
    assert_eq!(found_for(built(none), Some(kept.clone())).0, None);
    assert_eq!(found_for(built(handed.hash), None).0, None);
    assert_eq!(
        found_for(None, Some(kept)),
        (None, 0),
        "and nothing is read"
    );
}

#[test]
fn a_sample_of_another_programs_function_or_with_no_frame_is_credited_to_none() {
    let p = script_program(SAMPLED);
    let other = script_program(SAMPLED);
    let mut i = interp();
    let (table, _) = sampled(TestSampling::every(61, 16), || {
        feedback::sample_in_tests(&mut i, &p);
        feedback::sample(&mut i, &other, &[frame_of(0)], 3);
        feedback::sample(&mut i, &p, &[], 3);
        feedback::sample(&mut i, &p, &[frame_of(0), frame_of(1)], 3);
        let table = i.samples.as_deref().expect("the table");
        (
            table.none(),
            table.of(0),
            table.of(1),
            table.at(1, 3),
            table.all(),
        )
    });
    assert_eq!(
        table,
        (2, 0, 1, 1, 3),
        "counted, and credited to no function"
    );
    // Each moved the sample point a quantum on from the count.
    assert_eq!(i.sample_at_for_tests(), 61);
}

// ----- native code that comes while the script runs (decision 0015) -----

use super::asking::{Asked, Asks, Came, Question, Whom};

/// How often a machine of this thread went over to a build that came.
fn went_over() -> u64 {
    super::WENT_OVER.with(std::cell::Cell::get)
}

#[test]
fn a_loop_that_is_running_goes_on_in_the_native_code_that_comes() {
    super::stack_starts_here(2 << 20);
    let run_it = || run(&mut interp(), &script_program(SAMPLED)).expect("ran");
    let before = (entered(), went_over());
    run_it();
    assert_eq!((entered(), went_over()), before, "none came");
    // Two builds: the machine goes over once, and is in the second as it is.
    coming(&[5, 9], 7, run_it);
    assert_eq!(went_over() - before.1, 1);
    assert!(entered() > before.0, "no body was entered");
}

#[test]
fn a_call_finds_the_native_code_that_came_for_its_function() {
    // The caller has no body, so its loop runs on the bytecode, which makes
    // each call by itself where the function has no native code. 400 turns of
    // three steps call `inc` once each, and it has a body from turn 12 on.
    super::stack_starts_here(2 << 20);
    let p = script_program(SAMPLED);
    let inc = func_named(&p, "inc");
    let e = entered();
    coming_with(&[inc], &[5], 7, || run(&mut interp(), &p)).expect("ran");
    let bodies = entered() - e;
    assert!(
        (380..=400).contains(&bodies),
        "{bodies} bodies were entered"
    );
}

#[test]
fn a_builtins_callbacks_go_on_in_the_native_code_that_comes() {
    // A hundred calls on one machine ([`Again`]): the code comes in one of
    // the first, and the ones after that one enter a body each.
    let src = "stick xs = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]\nroll ys = xs + xs + xs + xs + xs + xs + xs + xs + xs + xs\npull twice(x) {\n  roll y = x\n  y += x\n  snuff y\n}\nstick zs = ys.map(twice)\n";
    super::stack_starts_here(2 << 20);
    let e = entered();
    coming(&[4], 7, || {
        run(&mut interp(), &script_program(src)).expect("ran")
    });
    assert!(entered() - e > 80, "{} entered", entered() - e);
}

#[test]
fn a_build_that_comes_under_a_frame_is_the_one_its_body_is_looked_for_in() {
    // The builds come at any sample: between two instructions of the loop, in a function
    // that a builtin calls back, and in one that the loop's own body calls. The loop has
    // its body in hand all the while. (That no build is asked for a body of another one
    // is asserted where a body is entered.)
    let scripts = [
        "pull twice(x) {\n  roll y = x\n  y += x\n  snuff y\n}\nstick xs = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]\nroll t = 0\nfor i in 0..40 {\n  stick ys = xs.map(twice)\n  t += ys[i % 10]\n}\nexhale t\n",
        "pull sum(n) {\n  roll s = 0\n  for k in 0..n {\n    s += k\n  }\n  snuff s\n}\nroll t = 0\nfor i in 0..40 {\n  t += sum(10)\n  t -= i\n}\nexhale t\n",
    ];
    super::stack_starts_here(2 << 20);
    for (src, says) in scripts.into_iter().zip(["360\n", "1020\n"]) {
        let found_again = || super::FOUND_AGAIN.with(std::cell::Cell::get);
        let before = found_again();
        for first in 1..8 {
            for second in first + 1..first + 16 {
                let buf = Buf::default();
                let mut i = interp();
                i.out = Box::new(buf.clone());
                let (at, so_far) = ([first, second, second + 5], found_again());
                coming(&at, 7, || run_script(&mut i, &script_program(src))).expect("ran");
                assert_eq!(buf.text(), says, "builds at {at:?}");
                // It's found once by the frame, and by one under a call that a body made:
                // from then on the new one is in hand.
                let found = found_again() - so_far;
                assert!(found <= 6, "looked for {found} times, builds at {at:?}");
            }
        }
        assert!(found_again() > before, "no build came under a frame: {src}");
    }
}

#[test]
fn an_error_after_going_over_is_offered_to_each_try_once() {
    // The error is raised once the frames are on the other machine, passes
    // a `finally`, and is caught two frames up: each says so once.
    let src = "pull f(n) {\n  roll t = 0\n  for i in 0..n {\n    t += i\n  }\n  snuff 1 / (n - n)\n}\npull g(n) {\n  try {\n    snuff f(n)\n  } finally {\n    exhale \"finally\"\n  }\n}\nfor k in 0..2 {\n  try {\n    g(200)\n  } ashtray e {\n    exhale \"caught\", k\n  }\n}\ng(200)\n";
    let ends = |at: &[u64]| {
        let buf = Buf::default();
        let mut i = interp();
        i.out = Box::new(buf.clone());
        let r = coming(at, 7, || run_script(&mut i, &script_program(src)));
        assert_eq!((i.loop_depth, i.call_depth_for_tests()), (0, 0));
        let d = r.expect_err("the last one is caught by nobody");
        (buf.text(), d.code, d.message, d.line)
    };
    let want = ends(&[]);
    assert_eq!(want.0, "finally\ncaught 0\nfinally\ncaught 1\nfinally\n");
    for at in [3, 11, 40, 90, 130] {
        let o = went_over();
        assert_eq!(ends(&[at]), want, "at {at}");
        assert_eq!(went_over() - o, 1, "at {at}");
    }
}

thread_local! {
    /// What a test's asker was asked, and what it does with the other end of
    /// each answer.
    static ASKED: std::cell::RefCell<Vec<(bool, usize, Vec<u32>)>> =
        const { std::cell::RefCell::new(Vec::new()) };
    static OPEN: std::cell::RefCell<Vec<std::sync::mpsc::SyncSender<Came>>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

fn note(question: &Question) {
    let entry = (
        question.news.is_some(),
        question.stands.functions.len(),
        question.running.clone(),
    );
    ASKED.with(|a| a.borrow_mut().push(entry));
}

/// `SAMPLED` with ten times the turns, asking `start` from its 4th sample on:
/// the steps it asked at, and whether an answer is still awaited at its end.
fn asking(start: fn(&Interp, Question) -> Option<Asked>) -> (Vec<u64>, bool) {
    asking_beside(start, |_| false)
}

/// [`asking`], for a run whose compiler shares its one processor where `shares` says so.
fn asking_beside(
    start: fn(&Interp, Question) -> Option<Asked>,
    shares: fn(&Interp) -> bool,
) -> (Vec<u64>, bool) {
    ASKED.with(|a| a.borrow_mut().clear());
    let mut i = interp();
    i.asks = Some(Asks {
        first: 4,
        alone: 0,
        a_try: 0,
        built: None,
        whom: Whom::ACompiler(start),
        shares,
    });
    let src = SAMPLED.replace("0..400", "0..4000");
    let (r, _) = sampled(TestSampling::every(7, 3), || {
        run(&mut i, &script_program(&src))
    });
    r.expect("ran");
    let at = super::asking::told(&i).iter().map(|d| d.asked_at).collect();
    // Before whoever is at work lets go of its end.
    let awaited = super::asking::is_awaited(&i);
    OPEN.with(|o| o.borrow_mut().clear());
    (at, awaited)
}

#[test]
fn a_run_asks_when_it_has_run_enough_and_again_when_it_has_run_as_much_again() {
    // Nothing comes of it: the thread that asked is gone.
    let (at, awaited) = asking(|_, question| {
        note(&question);
        let (_, answer) = std::sync::mpsc::sync_channel(1);
        Some(Asked::AtWork(answer))
    });
    // 12,000 steps are 1,700 samples: at 4, 8, 16 and so on. The first look
    // after a question finds nobody at the other end and sets the next.
    assert!((6..=9).contains(&at.len()), "{at:?}");
    for pair in at.windows(2) {
        let grew = pair[1] as f64 / pair[0] as f64;
        assert!((1.9..=2.7).contains(&grew), "{at:?}");
    }
    assert!((28..=60).contains(&at[0]), "{at:?}");
    assert!(!awaited);
    // The first had something to keep. From then on the run holds what it
    // finds against what it asked about.
    let asked = ASKED.with(|a| a.borrow().clone());
    assert_eq!((asked[0].0, asked[0].1), (true, 2));
    assert_eq!(asked.len(), at.len());
}

#[test]
fn a_run_that_shares_its_processor_asks_when_it_has_taken_as_long_as_the_compile_will() {
    let ask: fn(&Interp, Question) -> Option<Asked> = |_, question| {
        note(&question);
        let (_, answer) = std::sync::mpsc::sync_channel(1);
        Some(Asked::AtWork(answer))
    };
    let (beside, _) = asking(ask);
    let (alone, _) = asking_beside(ask, |_| true);
    // A sample is seven steps here. With one processor the run waits for as many as go with the
    // instructions of its two functions, or of the one that is warm by then.
    let p = script_program(&SAMPLED.replace("0..400", "0..4000"));
    let long = |f: usize| {
        p.ready(f, Span::default()).expect("the function loads");
        p.funcs.get(f).expect("a function").code.len() as u64
    };
    let all = long(0) + long(1);
    let least = 7 * crate::burn::profiles::asks_alone_after(1);
    let most = 7 * (crate::burn::profiles::asks_alone_after(all) + 2);
    assert!(beside[0] < alone[0], "{beside:?} {alone:?}");
    assert!(
        (least..=most).contains(&alone[0]),
        "{least} {most} {alone:?}"
    );
    // From there on it asks as any other does. (Its first question comes when a good part of
    // these 1,700 samples is over.)
    assert!(alone.len() > 1 && alone.len() <= beside.len(), "{alone:?}");
    for pair in alone.windows(2) {
        let grew = pair[1] as f64 / pair[0] as f64;
        assert!((1.9..=2.7).contains(&grew), "{alone:?}");
    }
}

#[test]
fn a_run_says_which_functions_it_has_a_frame_of_when_it_asks() {
    // `outer` is called once and calls `inner` in its loop, which calls
    // itself: each question is asked in one of them, and says who is on the
    // stack, once each and in the module's order.
    let src = "pull rest(n) { snuff n }\npull inner(n) {\n  roll t = 0\n  for i in 0..20 {\n    t += i\n  }\n  if n > 0 { t += inner(n - 1) }\n  snuff t\n}\npull outer(n) {\n  roll t = 0\n  for i in 0..n {\n    t += inner(2)\n  }\n  snuff t\n}\nexhale outer(60) + rest(1)\n";
    let p = script_program(src);
    let [inner, outer] = ["inner", "outer"].map(|name| func_named(&p, name) as u32);
    ASKED.with(|a| a.borrow_mut().clear());
    let mut i = interp();
    i.asks = Some(Asks {
        first: 1,
        alone: 0,
        a_try: 0,
        built: None,
        whom: Whom::ACompiler(|_, question| {
            note(&question);
            None
        }),
        shares: |_| false,
    });
    let (r, _) = sampled(TestSampling::every(7, 3), || run(&mut i, &p));
    r.expect("ran");
    let asked = ASKED.with(|a| a.borrow().clone());
    assert!(asked.len() > 5, "{asked:?}");
    for (_, _, running) in &asked {
        let within = running.contains(&inner);
        let want = match within {
            true => vec![0, inner, outer],
            false => vec![0, outer],
        };
        assert_eq!(running, &want);
    }
    assert!(asked.iter().any(|(_, _, running)| running.contains(&inner)));
}

#[test]
fn a_run_that_waits_for_an_answer_asks_nothing_else_and_one_with_nobody_to_ask_stops() {
    // Somebody is at work on it to the end of the run.
    let (at, awaited) = asking(|_, question| {
        note(&question);
        let (tell, answer) = std::sync::mpsc::sync_channel(1);
        OPEN.with(|o| o.borrow_mut().push(tell));
        Some(Asked::AtWork(answer))
    });
    assert_eq!((at.len(), awaited), (1, true));
    // There is no compiler here.
    let (at, awaited) = asking(|_, question| {
        note(&question);
        Some(Asked::Answered(Came::Never))
    });
    assert_eq!((at.len(), awaited), (1, false));
    // It could not ask at all: nothing is told, and it tries again later.
    let (at, awaited) = asking(|_, question| {
        note(&question);
        None
    });
    assert_eq!((at.len(), awaited), (0, false));
    assert!(ASKED.with(|a| a.borrow().len()) > 5);
}

// ----- a run on the tree-walker that starts over on the VM (decision 0016) -----

/// A loop of 100 turns, as `cig run` would leave it on the tree-walker, with
/// `first` before it and `each` in it: what it prints, and whether it started
/// over at step 150.
fn looks_with(first: &str, each: &str) -> (String, bool) {
    let src =
        format!("{first}\nroll t = 0\nfor i in 0..100 {{\n  t += i\n  {each}\n}}\nexhale t\n");
    let ((said, ended), over) = walked_until(&src, 0, 150);
    assert_eq!((said.clone(), ended.clone()), walked(&src, 0), "{src}");
    assert!(ended.starts_with("ok"), "{src}: {ended}");
    (said, over)
}

#[test]
fn a_run_that_only_worked_things_out_starts_over_and_prints_nothing_twice() {
    assert_eq!(looks_with("", ""), ("4950\n".to_string(), true));
    // Its first 50 turns are printed when it starts over.
    let (said, over) = looks_with("exhale \"begins\"", "exhale i, \"a line\"");
    assert!(over);
    assert_eq!(said.lines().count(), 102);
    // Through a function, a builtin's callback, a `try` and what follows it.
    let (said, over) = looks_with(
        "pull f(x) {\n  try {\n    snuff [1, 2, 3].map(pack(y) => x / y).sum()\n  } finally {\n    exhale \"finally\"\n  }\n}",
        "t += f(i)",
    );
    assert!(over);
    assert_eq!(said.matches("finally").count(), 100, "{said}");
    // It has read something, and printed nothing of it yet.
    assert!(looks_with("stick here = fs.cwd()", "").1);
}

#[test]
fn a_run_that_did_what_is_done_once_goes_on_where_it_is() {
    for once in [
        "log.debug(\"a line of the log\")",
        "time.sleep_ms(0)",
        "burn { }",
        "chain c {\n  pack() => 1\n}\nlight(c)",
        // The builtin itself is what another one calls.
        "[0].map(time.sleep_ms)",
        "[\"a line of the log\"].map(log.debug)",
    ] {
        let parses = crate::syntax::parse(once).is_ok();
        assert!(parses, "{once}");
        assert!(!looks_with(once, "").1, "{once}");
    }
    // What it read may be another the next time, and it has printed since,
    // or before: the lines might not be the same.
    assert!(!looks_with("stick here = fs.cwd()\nexhale \"read\"", "").1);
    assert!(!looks_with("exhale \"reads\"\nstick here = fs.cwd()", "").1);
}

#[test]
fn a_run_looks_once_and_a_short_one_never() {
    let src = "roll t = 0\nfor i in 0..100 {\n  t += i\n}\nexhale t\n";
    assert!(!walked_until(src, 0, 10_000).1);
    // The budget is the script's, not the runs': the second counts from
    // nothing, and ends where the only one would have.
    for budget in [120, 150, 201, 202, 203] {
        let (got, over) = walked_until(src, budget, 100);
        assert!(over, "{budget}");
        assert_eq!(got, walked(src, budget), "{budget}");
    }
    // The budget ends before it looks.
    assert_eq!(walked_until(src, 50, 100), (walked(src, 50), false));
}

#[test]
fn only_these_builtins_are_not_called_a_second_time() {
    let mut once: Vec<&str> = crate::stdlib::builtin_catalogue()
        .iter()
        .filter(|b| !b.repeats)
        .map(|b| b.name)
        .collect();
    once.sort_unstable();
    assert_eq!(
        once,
        [
            "light",
            "log.debug",
            "log.error",
            "log.info",
            "log.warn",
            "pass.check",
            "pass.find",
            "pass.issue",
            "pass.memo",
            "pass.narrow",
            "pass.recording",
            "pass.show",
            "pass.spend",
            "stdin",
            "time.sleep_ms",
        ]
    );
}

// ----- a run that lasts tries its functions (decision 0017) -----

/// A body has so many steps at a time, and what it has the VM run in between gives it none
/// back. Machine code that asks the VM for something in every turn of a loop would go on to
/// the loop's end otherwise, and the run would never look whether anything is due.
#[test]
fn a_body_is_left_after_its_share_of_steps_whatever_it_has_the_vm_run() {
    super::stack_starts_here(2 << 20);
    let src = "roll t = 0\nfor i in 0..2000 {\n  t += i % 7\n}\nexhale t\n";
    let entered_by = |share: Option<u32>| {
        let p = script_program(src);
        p.attach_test_bodies_for_every_pc();
        if let Some(steps) = share {
            p.in_slices(steps);
        }
        let buf = Buf::default();
        let mut i = interp();
        i.out = Box::new(buf.clone());
        let before = super::native::ENTERED.get();
        super::native::GOES_ON.set(true);
        let ran = run_script(&mut i, &p);
        super::native::GOES_ON.set(false);
        ran.expect("runs");
        assert_eq!(buf.text(), "5995\n");
        (super::native::ENTERED.get() - before, i.steps())
    };
    let (entered, steps) = entered_by(None);
    assert_eq!(entered, 1, "nothing ends it");
    assert!((4_000..4_010).contains(&steps), "{steps}");
    for share in [100, 250] {
        let (entered, counted) = entered_by(Some(share));
        assert_eq!(counted, steps, "each step counts once");
        // The step that it had no more for is the VM's, and then it's entered again.
        let turns = steps / (u64::from(share) + 1);
        assert!(
            entered.abs_diff(turns) <= 1 + turns / 50,
            "{entered}, {turns}"
        );
    }
}

/// A function called 4,000 times with a loop of its own, and another beside it.
const TRIED: &str = "pull work(n) {\n  roll t = 0\n  for i in 0..n {\n    t += i\n  }\n  snuff t\n}\npull rest(n) { snuff n }\nroll all = 0\nfor k in 0..4000 {\n  all += work(9) + rest(k)\n}\nexhale all\n";

/// [`TRIED`] with a body for `work` alone, tried in turns of 50 steps by a clock
/// with these `paces`: what came of it, the marks its body leaves, and how many
/// bodies were entered.
fn tried(paces: (u64, u64)) -> (Vec<super::trying::Tried>, Vec<u32>, u64) {
    super::stack_starts_here(2 << 20);
    let p = script_program(TRIED);
    let work = func_named(&p, "work");
    p.attach_test_bodies_to(&[work]);
    let before = entered();
    let i = in_turns(50, paces, 7, || {
        let mut i = interp();
        run_script(&mut i, &p).expect("ran");
        i
    });
    let marks = p.native_marks();
    let closed = marks.iter().flat_map(|m| m.closed.clone()).collect();
    let told = super::trying::told(&i).to_vec();
    assert!(told.iter().all(|t| t.func == work), "{told:?}");
    (told, closed, entered() - before)
}

#[test]
fn a_function_that_is_slower_with_its_native_code_is_given_up() {
    let (told, closed, slower) = tried((12, 10));
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].given_up, "{told:?}");
    assert!((1_150..=1_250).contains(&told[0].ratio), "{told:?}");
    // Every way in is closed, as the give-up rule closes one, and the kept
    // profile says so to the next build.
    assert!(closed.contains(&0) && closed.len() > 5, "{closed:?}");
    // One that is faster stays, with every way in.
    let (told, closed, faster) = tried((10, 12));
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(
        !told[0].given_up && closed.is_empty(),
        "{told:?} {closed:?}"
    );
    assert!(faster > 4 * slower, "{slower} and {faster} entered");
    // So does one that is neither, after the last look.
    let (told, closed, same) = tried((10, 10));
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(
        !told[0].given_up && closed.is_empty(),
        "{told:?} {closed:?}"
    );
    assert!((950..=1_050).contains(&told[0].ratio), "{told:?}");
    assert!(same > 4 * slower, "{slower} and {same} entered");
}

#[test]
fn a_function_is_tried_for_what_it_did_on_either_path() {
    // The tests' bodies have the interpreter run everything: machine code that
    // is entered all the time and counts no step. `work` does nine tenths of
    // the run so, and `rest` one step in 25 or so.
    super::stack_starts_here(2 << 20);
    let tried = |worth: u64| {
        let p = script_program(TRIED);
        let both = [func_named(&p, "work"), func_named(&p, "rest")];
        p.attach_test_bodies_to(&both);
        let run_it = || {
            let mut i = interp();
            run_script(&mut i, &p).expect("ran");
            i
        };
        let i = super::trying::tests::trying_what_is_worth(worth, 50, (10, 10), || {
            sampled(TestSampling::every(7, 3), run_it).0
        });
        let told = super::trying::told(&i).iter();
        told.map(|t| t.func == both[0]).collect::<Vec<_>>()
    };
    assert_eq!(tried(2), [true], "half of the run or more");
    assert_eq!(tried(100), [true, false], "the one that did the most first");
    assert!(tried(1).is_empty(), "nobody did all of it");
}

/// A run whose native code as a whole is checked has it off now and then, for a stretch of
/// steps and what is left of the one it begins in. How much longer it would have taken without
/// it says at its end.
#[test]
fn a_run_reckons_what_it_would_have_taken_without_its_native_code() {
    super::stack_starts_here(2 << 20);
    let p = script_program(
        "pull work(n) {\n  roll t = 0\n  for i in 0..n {\n    t = (t * 3 + i) % 1009\n  }\n  snuff t\n}\n\
         roll all = 0\nfor k in 0..40 {\n  all += work(10000)\n}\nexhale all\n",
    );
    for (open, closed) in [(1_000u64, 3_000u64), (2_000, 1_500)] {
        p.attach_test_bodies_for_every_pc();
        p.in_slices(5_000);
        let stretches = || super::trying::tests::STRETCHES.with(std::cell::RefCell::take);
        stretches();
        let run_it = || {
            let mut i = interp();
            i.trying = Some(super::trying::Trying::new(|| true, None).checking(true));
            run_script(&mut i, &p).expect("ran");
            let longer = super::trying::tests::nanoseconds_longer(&i);
            (i, longer.expect("it had parts without"))
        };
        let (i, longer) = super::trying::tests::by_the_clock((open, closed), || {
            sampled(TestSampling::every(1_000, 3), run_it).0
        });
        let run = (i.steps() * open) as f64;
        let share = 1.0 + longer / run;
        let really = closed as f64 / open as f64;
        assert!(
            (share / really - 1.0).abs() < 0.3,
            "{share}, really {really}"
        );
        // A stop that comes at every step would time the stop, and not the bytecode. A step
        // takes a microsecond or two there, so that a part is as short as one can be.
        let stretches = stretches();
        assert!(stretches.len() >= 5, "{stretches:?}");
        let is_one = |ran: &u64| (256..=1_000).contains(ran);
        assert!(stretches.iter().all(is_one), "{stretches:?}");
        // As much goes by twice before each. All of it together is little.
        let off = (3 * stretches.iter().sum::<u64>() * closed) as f64;
        assert!(off < run / 20.0, "{off} of {run}");
        // And no function was given up or tried.
        assert!(super::trying::told(&i).is_empty());
    }
}

/// A script that sorts takes most of its time in few of its steps, and as much for them with
/// native code as without. The run knows how long all of it took, and a part of a stretch has no
/// sort in it: the two aren't to be held to each other, or the bytecode looks as if it were
/// quicker than the native code.
#[test]
fn what_a_sort_takes_is_on_both_sides_when_a_run_reckons() {
    super::stack_starts_here(2 << 20);
    let p = script_program(
        "pull work(n) {\n  roll t = 0\n  for i in 0..n {\n    t = (t * 3 + i) % 1009\n  }\n  snuff t\n}\n\
         roll all = 0\nfor k in 0..40 {\n  all += work(10000)\n}\nexhale all\n",
    );
    p.attach_test_bodies_for_every_pc();
    p.in_slices(5_000);
    // One step in 5,000 takes as long as 40,000 with native code.
    super::trying::tests::DEAR.with(|dear| dear.set((5_000, 40_000_000)));
    let (steps, longer) = super::trying::tests::by_the_clock((1_000, 3_000), || {
        sampled(TestSampling::every(1_000, 3), || {
            let mut i = interp();
            i.trying = Some(super::trying::Trying::new(|| true, None).checking(true));
            run_script(&mut i, &p).expect("ran");
            let longer = super::trying::tests::nanoseconds_longer(&i);
            (i.steps(), longer.expect("it had parts without"))
        })
        .0
    });
    super::trying::tests::DEAR.with(|dear| dear.set((u64::MAX, 0)));
    // Each step takes 2,000 longer without, and the sorts what they take.
    let a_step = longer / steps as f64;
    assert!((1_200.0..2_800.0).contains(&a_step), "{a_step}");
}

/// A function that runs for fewer steps than its machine code is given comes to no stop by
/// itself. A stretch without native code begins in the middle of it all the same, at the count
/// that was drawn: or each would begin behind such a function, and time what comes there.
#[test]
fn a_stretch_begins_at_the_count_that_was_drawn() {
    super::stack_starts_here(2 << 20);
    let p = script_program(
        "pull work(n) {\n  roll t = 0\n  for i in 0..n {\n    t = (t * 3 + i) % 1009\n  }\n  snuff t\n}\n\
         roll all = 0\nfor k in 0..400 {\n  all += work(1000)\n}\nexhale all\n",
    );
    p.attach_test_bodies_to(&[func_named(&p, "work")]);
    let late = || super::trying::tests::LATE.with(std::cell::RefCell::take);
    late();
    super::trying::tests::by_the_clock((1_000, 3_000), || {
        sampled(TestSampling::every(1_000, 3), || {
            let mut i = interp();
            i.trying = Some(super::trying::Trying::new(|| true, None).checking(true));
            run_script(&mut i, &p).expect("ran");
        })
    });
    let late = late();
    assert!(late.len() >= 5, "{late:?}");
    assert!(late.iter().all(|steps| *steps < 10), "{late:?}");
}

/// The first stretch was due before any function had been in its machine code. The one that
/// gets there later runs in it all the same, and has its stretch then.
#[test]
fn a_stretch_that_could_not_begin_holds_no_machine_code_back() {
    super::stack_starts_here(2 << 20);
    let turns = "  roll t = 0\n  for i in 0..n {\n    t = (t * 3 + i) % 1009\n  }\n  snuff t\n";
    let p = script_program(&format!(
        "pull early(n) {{\n{turns}}}\npull late(n) {{\n{turns}}}\nroll all = 0\n\
         for k in 0..20 {{\n  all += early(10000)\n}}\n\
         for k in 0..200 {{\n  all += late(1000)\n}}\nexhale all\n"
    ));
    p.attach_test_bodies_to(&[func_named(&p, "late")]);
    let longer = super::trying::tests::by_the_clock((1_000, 3_000), || {
        sampled(TestSampling::every(1_000, 3), || {
            let mut i = interp();
            i.trying = Some(super::trying::Trying::new(|| true, None).checking(true));
            run_script(&mut i, &p).expect("ran");
            super::trying::longer_without(&i)
        })
        .0
    });
    assert!(longer.is_some(), "no stretch in a run of machine code");
}

/// A stretch without native code takes no sample. It takes nothing else from them: what the
/// run did in front of it since the last one counts for the next.
#[test]
fn a_stretch_costs_the_samples_its_own_steps_and_no_more() {
    super::stack_starts_here(2 << 20);
    let turns = "  roll t = 0\n  for i in 0..n {\n    t = (t * 3 + i) % 1009\n  }\n  snuff t\n";
    let p = script_program(&format!(
        "pull once(n) {{\n{turns}}}\npull work(n) {{\n{turns}}}\nroll all = once(1000)\n\
         for k in 0..200 {{\n  all += work(1000)\n}}\nexhale all\n"
    ));
    // One function has been in its machine code, so that there is something to check. The other
    // one has none, and the run's steps are the VM's own.
    p.attach_test_bodies_to(&[func_named(&p, "once")]);
    let stretches = || super::trying::tests::STRETCHES.with(std::cell::RefCell::take);
    stretches();
    let (steps, plan) = super::trying::tests::by_the_clock((1_000, 1_000), || {
        sampled(TestSampling::every(1_000, 3), || {
            let mut i = interp();
            i.trying = Some(super::trying::Trying::new(|| true, None).checking(true));
            run_script(&mut i, &p).expect("ran");
            i.steps()
        })
    });
    let stretches = stretches();
    assert!(stretches.len() >= 10, "{stretches:?}");
    // Twice as many go by untimed in front of those that are timed.
    let off = 3 * stretches.iter().sum::<u64>();
    let (taken, due) = (plan.at.len() as u64, (steps - off) / 1_000);
    // The steps of `once` are machine code's, and the last stretch may be cut short.
    assert!((due - 6..=due + 1).contains(&taken), "{taken} of {due}");
}

#[test]
fn a_function_that_is_off_its_native_code_is_on_its_bytecode() {
    super::stack_starts_here(2 << 20);
    let p = script_program(TRIED);
    let [work, rest] = ["work", "rest"].map(|name| func_named(&p, name));
    p.attach_test_bodies_to(&[work, rest]);
    let entries = || {
        let before = entered();
        run_script(&mut interp(), &p).expect("ran");
        entered() - before
    };
    let both = entries();
    assert!(both >= 8_000, "{both} entered: 4,000 calls of each");
    p.runs_native(work, None);
    let one = entries();
    assert!((4_000..=both / 2).contains(&one), "{one} of {both} entered");
    p.runs_native(rest, None);
    assert_eq!(entries(), 0);
    p.runs_native(work, Some(100));
    p.runs_native(rest, Some(100));
    assert_eq!(entries(), both, "each has it again");
    p.gives_up(work);
    assert_eq!(entries(), one);
}

#[test]
fn a_run_that_may_not_tries_nothing_and_neither_does_one_that_is_short() {
    let p = script_program(TRIED);
    p.attach_test_bodies_to(&[func_named(&p, "work")]);
    let i = in_turns(50, (12, 10), 7, || {
        let mut i = interp();
        i.trying = Some(super::trying::tests::a_runs(|| false));
        run_script(&mut i, &p).expect("ran");
        i
    });
    assert!(i.trying.is_none(), "it asked once, and that was no");
    // With the rule a run goes by, 4,000 calls are no time at all.
    let mut i = interp();
    sampled(TestSampling::every(7, 3), || run_script(&mut i, &p))
        .0
        .expect("ran");
    assert!(i.trying.is_some() && super::trying::told(&i).is_empty());
}

#[test]
fn a_function_is_tried_once_a_build() {
    // Two functions that are the same either way, and another build after
    // both were tried: each is tried once more.
    let src = TRIED.replace("4000", "12000");
    let p = script_program(&src);
    let both = [func_named(&p, "work"), func_named(&p, "rest")];
    let i = super::trying::tests::trying(50, (10, 10), || {
        let mut i = interp();
        coming_with(&both, &[2, 9_000], 7, || run_script(&mut i, &p)).expect("ran");
        i
    });
    let mut told: Vec<usize> = super::trying::told(&i).iter().map(|t| t.func).collect();
    told.sort_unstable();
    let [work, rest] = both;
    let mut want = [work, work, rest, rest];
    want.sort_unstable();
    assert_eq!(told, want);
}

// ----- a function the compiler's rule refused is tried (decision 0023) -----

/// What a run of `src` with native code that holds `work`'s body to be tried
/// came to.
struct Refusal {
    /// How the trial stands at the run's end.
    stands: Option<super::trying::Stands>,
    /// The mark the run leaves for `work`, where it leaves one.
    mark: Option<profile::Tried>,
    /// The maker the news names.
    maker: [u8; 32],
    /// The marks its bodies left beside that.
    closed: usize,
    /// How many bodies were entered.
    entered: u64,
    /// How often the kept profile was read before the run's end.
    reads: u32,
    /// What the ordinary trials came to.
    told: Vec<super::trying::Tried>,
}

/// The compiler the tests' entries are of.
const TRY_MAKER: [u8; 32] = [7; 32];

/// `src` run with native code `attach` gives the program, by a clock with
/// these `paces`, in turns of 50 steps with the try after 100: `kept` is said
/// of `work` in the profile the entry was built from.
fn refused_in(
    src: &str,
    paces: (u64, u64),
    kept: profile::Tried,
    attach: impl FnOnce(&Program, usize),
) -> Refusal {
    refused_marked_by(TRY_MAKER, src, paces, kept, attach)
}

/// [`refused_in`], with the kept profile's marks those of the compiler
/// `marks_of`.
fn refused_marked_by(
    marks_of: [u8; 32],
    src: &str,
    paces: (u64, u64),
    kept: profile::Tried,
    attach: impl FnOnce(&Program, usize),
) -> Refusal {
    super::stack_starts_here(2 << 20);
    let p = script_program(src);
    let work = func_named(&p, "work");
    attach(&p, work);
    // The entry was built from the profile as it was before any trial.
    let mut was = kept_of(&p, 7, 3, &[work]);
    let handed = crate::burn::profiles::handed(&was, &TRY_MAKER).expect("handed");
    if kept != profile::Tried::Never {
        was.functions[0].tried = kept;
        was.maker = marks_of;
    }
    let built = feedback::Built {
        profile: handed.hash,
        maker: TRY_MAKER,
    };
    let before = entered();
    let mut plan = TestSampling::every(7, 3);
    plan.kept = Some(was);
    let index = u32::try_from(work).expect("an index");
    let (refusal, _) = super::trying::tests::trying(50, paces, || {
        sampled(plan, || {
            let mut i = interp();
            i.asks = Some(Asks {
                first: u64::MAX,
                alone: 0,
                a_try: 0,
                built: Some(built),
                whom: Whom::TheTin {
                    entry: |_| None,
                    again: 0,
                },
                shares: |_| false,
            });
            run_script(&mut i, &p).expect("ran");
            let reads = SAMPLING.with(|s| s.borrow().as_ref().map_or(0, |plan| plan.reads));
            let told = super::trying::told(&i).to_vec();
            super::trying::ends(&mut i);
            let stands = super::trying::refused(&i).map(|refused| {
                assert_eq!(refused.func, work);
                refused.stands
            });
            let closed = p.native_marks().iter().map(|m| m.closed.len()).sum();
            let entered = entered() - before;
            let news = news(&mut i, &p, Some(&built));
            let mark = news
                .as_ref()
                .and_then(|news| news.functions.iter().find(|f| f.index == index))
                .map(|f| f.tried)
                .filter(|tried| *tried != profile::Tried::Never);
            Refusal {
                stands,
                mark,
                maker: news.map_or(profile::NO_MAKER, |news| news.maker),
                closed,
                entered,
                reads,
                told,
            }
        })
    });
    refusal
}

/// [`refused_in`] for [`TRIED`], with a body for `work` alone.
fn refused(paces: (u64, u64), kept: profile::Tried) -> Refusal {
    refused_in(TRIED, paces, kept, |p, work| {
        p.attach_test_bodies_trying(&[work], work)
    })
}

#[test]
fn a_refused_function_that_is_faster_with_its_native_code_has_it_from_then_on() {
    use super::trying::Stands;
    use profile::Tried;
    let faster = refused((10, 12), Tried::Never);
    let Some(Stands::Came {
        faster: true,
        ratio,
        at,
    }) = faster.stands
    else {
        panic!("{:?}", faster.stands);
    };
    assert!((800..=870).contains(&ratio), "{ratio}");
    // It was tried soon: after 100 steps, and not after the 500 the others
    // wait. Four turns each way are 500 steps and some.
    assert!(at < 900, "known at step {at}");
    // The mark says yes, under the compiler that made the body, and nothing
    // of the body's ways in is closed.
    assert_eq!((faster.mark, faster.maker), (Some(Tried::Yes), TRY_MAKER));
    assert_eq!(faster.closed, 0);
    // From then on it runs natively: most of the run's calls enter its body.
    assert!(faster.entered > 3_000, "{} entered", faster.entered);
    // It is not tried a second time by the trials every function is under.
    assert!(faster.told.is_empty(), "{:?}", faster.told);
}

#[test]
fn a_refused_function_that_is_no_faster_stays_on_its_bytecode() {
    use super::trying::Stands;
    use profile::Tried;
    // Slower: no, as soon as that shows.
    let slower = refused((12, 10), Tried::Never);
    let Some(Stands::Came {
        faster: false,
        ratio,
        ..
    }) = slower.stands
    else {
        panic!("{:?}", slower.stands);
    };
    assert!((1_150..=1_250).contains(&ratio), "{ratio}");
    assert_eq!((slower.mark, slower.maker), (Some(Tried::No), TRY_MAKER));
    // Its body's ways in are not closed: no guess of it failed, and the
    // profile gets no mark that says one did.
    assert_eq!(slower.closed, 0);
    // The same: no gain that shows, so no, after the last look. A function
    // that had its code would have kept it there.
    let same = refused((10, 10), Tried::Never);
    let Some(Stands::Came {
        faster: false,
        ratio,
        ..
    }) = same.stands
    else {
        panic!("{:?}", same.stands);
    };
    assert!((950..=1_050).contains(&ratio), "{ratio}");
    assert_eq!(same.mark, Some(Tried::No));
    // Either way it is on its bytecode for the rest of the run: its body is
    // entered in the trial's turns and never after.
    let faster = refused((10, 12), Tried::Never);
    assert!(
        slower.entered * 4 < faster.entered,
        "{} and {}",
        slower.entered,
        faster.entered
    );
    assert!(
        same.entered * 2 < faster.entered,
        "{} and {}",
        same.entered,
        faster.entered
    );
}

#[test]
fn a_refused_function_is_on_its_bytecode_until_it_is_tried() {
    // A run that ends before the try is due never enters the body and
    // leaves no mark: it ran as the model said.
    let short = TRIED.replace("0..4000", "0..3");
    let run = refused_in(&short, (10, 12), profile::Tried::Never, |p, work| {
        p.attach_test_bodies_trying(&[work], work)
    });
    assert_eq!((run.stands, run.mark), (None, None));
    assert_eq!(run.entered, 0);
    // The one read of the kept profile is the one a warm function has
    // any run make.
    assert!(run.reads <= 1, "{} reads", run.reads);
    // The same run with the body there for good enters it at every call.
    super::stack_starts_here(2 << 20);
    let p = script_program(&short);
    p.attach_test_bodies_to(&[func_named(&p, "work")]);
    let before = entered();
    run_script(&mut interp(), &p).expect("ran");
    assert!(entered() - before >= 3);
}

#[test]
fn a_run_goes_by_the_answer_the_kept_profile_has() {
    use super::trying::Stands;
    use profile::Tried;
    // Yes: it has its native code from the moment the trial would have
    // begun, nothing is tried, and the run has nothing to add.
    let yes = refused((12, 10), Tried::Yes);
    assert_eq!((yes.stands, yes.mark), (Some(Stands::Held(true)), None));
    assert!(yes.entered > 3_000, "{} entered", yes.entered);
    // No, and three runs that had no answer: it stays where it is.
    for no in [Tried::No, Tried::Unanswered(3)] {
        let run = refused((10, 12), no);
        assert_eq!(
            (run.stands, run.mark),
            (Some(Stands::Held(false)), None),
            "{no:?}"
        );
        assert_eq!(run.entered, 0, "{no:?}");
    }
}

#[test]
fn the_mark_of_another_compiler_is_not_believed() {
    use super::trying::Stands;
    use profile::Tried;
    // The kept profile says no, and yes, under another compiler than the
    // one that made the entry. That compiler's code is not this one's: the
    // function is tried as one never tried, and the answer is this run's.
    let other = [9; 32];
    let run = |paces: (u64, u64), said: Tried| {
        refused_marked_by(other, TRIED, paces, said, |p, work| {
            p.attach_test_bodies_trying(&[work], work)
        })
    };
    let faster = run((10, 12), Tried::No);
    assert!(
        matches!(faster.stands, Some(Stands::Came { faster: true, .. })),
        "{:?}",
        faster.stands
    );
    assert_eq!((faster.mark, faster.maker), (Some(Tried::Yes), TRY_MAKER));
    let slower = run((12, 10), Tried::Yes);
    assert!(
        matches!(slower.stands, Some(Stands::Came { faster: false, .. })),
        "{:?}",
        slower.stands
    );
    assert_eq!((slower.mark, slower.maker), (Some(Tried::No), TRY_MAKER));
}

#[test]
fn a_run_that_ends_in_its_trial_counts_one_try_without_an_answer() {
    use super::trying::Stands;
    use profile::Tried;
    // Long enough to begin (the try is due after 100 steps) and too short to
    // end: four turns each side are 400 steps and more.
    let short = TRIED.replace("0..4000", "0..12");
    let run = |kept: Tried| {
        refused_in(&short, (10, 12), kept, |p, work| {
            p.attach_test_bodies_trying(&[work], work)
        })
    };
    let first = run(Tried::Never);
    assert_eq!(first.stands, Some(Stands::Unanswered));
    assert_eq!(
        (first.mark, first.maker),
        (Some(Tried::Unanswered(1)), TRY_MAKER)
    );
    assert_eq!(run(Tried::Unanswered(1)).mark, Some(Tried::Unanswered(2)));
    // The third is the answer, and it is no.
    let third = run(Tried::Unanswered(2));
    assert_eq!(third.mark, Some(Tried::Unanswered(3)));
    assert_eq!(third.mark.and_then(Tried::answer), Some(false));
    // And a count is no change to what a compiler is handed, until it is.
    let p = script_program(&short);
    let hash = |tried: Tried| {
        let mut kept = kept_of(&p, 7, 3, &[func_named(&p, "work")]);
        kept.functions[0].tried = tried;
        kept.maker = TRY_MAKER;
        crate::burn::profiles::handed(&kept, &TRY_MAKER)
            .expect("handed")
            .hash
    };
    assert_eq!(hash(Tried::Unanswered(1)), hash(Tried::Unanswered(2)));
    assert_ne!(hash(Tried::Unanswered(2)), hash(Tried::Unanswered(3)));
}

#[test]
fn a_function_that_cannot_be_tried_is_marked_no_and_never_entered() {
    use super::trying::Stands;
    // A body whose way in is none of the function's instructions doesn't fit it.
    let run = refused_in(TRIED, (10, 12), profile::Tried::Never, |p, work| {
        p.attach_test_body_to_try_resuming_at(work, &[10_000])
    });
    assert_eq!(run.stands, Some(Stands::CannotBe));
    assert_eq!(run.mark, Some(profile::Tried::No));
    assert_eq!(run.entered, 0);
}

#[test]
fn the_refused_function_is_tried_before_any_other() {
    use super::trying::Stands;
    let run = refused_in(TRIED, (10, 12), profile::Tried::Never, |p, work| {
        let rest = func_named(p, "rest");
        p.attach_test_bodies_trying(&[work, rest], work)
    });
    let Some(Stands::Came {
        faster: true, at, ..
    }) = run.stands
    else {
        panic!("{:?}", run.stands);
    };
    // `rest` is tried after it, by the trials every function is under, and
    // `work` is not tried by those again.
    assert!(!run.told.is_empty(), "nothing else was tried");
    assert!(
        run.told.iter().all(|t| t.at > at),
        "{:?} before {at}",
        run.told
    );
    let p = script_program(TRIED);
    let work = func_named(&p, "work");
    assert!(run.told.iter().all(|t| t.func != work), "{:?}", run.told);
}

#[test]
fn a_build_that_comes_while_the_script_runs_has_its_function_tried() {
    use super::asking::{Comes, COMES};
    use super::trying::Stands;
    use profile::Tried;
    // The run starts with no native code. At its 40th sample a build comes
    // that holds `work`'s body to be tried: the function stays on its
    // bytecode, is tried soon after, and has its code from the answer on.
    let run = |paces: (u64, u64)| {
        refused_in(TRIED, paces, Tried::Never, |p, work| {
            let comes = Comes {
                at: vec![40],
                with: vec![work],
                tries: Some(work),
            };
            COMES.with(|c| *c.borrow_mut() = comes);
            let _ = p;
        })
    };
    let faster = run((10, 12));
    let slower = run((12, 10));
    COMES.with(|c| *c.borrow_mut() = Comes::default());
    let Some(Stands::Came {
        faster: true, at, ..
    }) = faster.stands
    else {
        panic!("{:?}", faster.stands);
    };
    assert!(at > 40 * 7, "known at step {at}, before the build came");
    assert_eq!(faster.mark, Some(Tried::Yes));
    assert!(faster.entered > 2_000, "{} entered", faster.entered);
    assert!(matches!(
        slower.stands,
        Some(Stands::Came { faster: false, .. })
    ));
    assert_eq!(slower.mark, Some(Tried::No));
    assert!(slower.entered * 4 < faster.entered);
}

#[test]
fn the_function_a_try_is_asked_for_is_the_hottest_one_the_rule_refused() {
    use profile::Tried;
    super::stack_starts_here(2 << 20);
    thread_local! {
        /// The compiler whose marks the next question believes.
        static BELIEVED: std::cell::Cell<Option<[u8; 32]>> =
            const { std::cell::Cell::new(Some(TRY_MAKER)) };
    }
    let hot = |attach: &dyn Fn(&Program, usize, usize), said: &dyn Fn(&mut Profile, usize)| {
        let p = script_program(TRIED);
        let (work, rest) = (func_named(&p, "work"), func_named(&p, "rest"));
        attach(&p, work, rest);
        let mut stands = kept_of(&p, 7, 3, &[work, rest]);
        said(&mut stands, work);
        let (found, _) = sampled(TestSampling::every(7, 3), || {
            let mut i = interp();
            run_script(&mut i, &p).expect("ran");
            let believed = BELIEVED.with(std::cell::Cell::get);
            feedback::refused_and_hot(&i, &p, &stands, believed)
                .map(|(func, on)| (func as usize, on))
        });
        (found, work)
    };
    // With no native code at all, it is `work`, which does most of the run.
    let (found, work) = hot(&|_, _, _| {}, &|_, _| {});
    let (func, on) = found.expect("a function is hot");
    assert_eq!(func, work);
    assert!(on > 50_000, "{on} steps on its bytecode");
    // Not one that has native code, and not one whose mark has an answer:
    // then nothing else here did a fiftieth of the run but the top level.
    let (found, work) = hot(&|p, work, _| p.attach_test_bodies_to(&[work]), &|_, _| {});
    assert!(found.is_some_and(|(func, _)| func != work), "{found:?}");
    for answer in [Tried::No, Tried::Yes, Tried::Unanswered(3)] {
        let (found, work) = hot(&|_, _, _| {}, &|stands, work| {
            let index = u32::try_from(work).expect("an index");
            let record = stands.functions.iter_mut().find(|f| f.index == index);
            record.expect("its record").tried = answer;
            stands.maker = TRY_MAKER;
        });
        assert!(
            found.is_some_and(|(func, _)| func != work),
            "{answer:?}: {found:?}"
        );
    }
    // One or two runs without an answer are no answer.
    let (found, work) = hot(&|_, _, _| {}, &|stands, work| {
        let index = u32::try_from(work).expect("an index");
        let record = stands.functions.iter_mut().find(|f| f.index == index);
        record.expect("its record").tried = Tried::Unanswered(2);
        stands.maker = TRY_MAKER;
    });
    assert_eq!(found.map(|(func, _)| func), Some(work));
    // An answer under another compiler than the one that would be asked,
    // or with nobody known to ask, is no answer: that compiler's code is
    // not this one's, and the function is asked about as one never tried.
    // (A compiler that an update replaced leaves its yes in a settled
    // profile, where no run has anything to write over it.)
    for believed in [Some([9; 32]), None] {
        BELIEVED.with(|b| b.set(believed));
        for answer in [Tried::No, Tried::Yes] {
            let (found, work) = hot(&|_, _, _| {}, &|stands, work| {
                let index = u32::try_from(work).expect("an index");
                let record = stands.functions.iter_mut().find(|f| f.index == index);
                record.expect("its record").tried = answer;
                stands.maker = TRY_MAKER;
            });
            let asked = found.map(|(func, _)| func);
            assert_eq!(asked, Some(work), "{believed:?} {answer:?}");
        }
    }
    BELIEVED.with(|b| b.set(Some(TRY_MAKER)));
    // A run that took no sample names none.
    let p = script_program(TRIED);
    let mut i = interp();
    run_script(&mut i, &p).expect("ran");
    let none = kept_of(&p, 7, 3, &[]);
    assert_eq!(feedback::refused_and_hot(&i, &p, &none, None), None);
}
