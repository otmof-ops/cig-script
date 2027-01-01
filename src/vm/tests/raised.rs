// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! An error where a body's guess failed (decision 0008, section 4). A function that is handed
//! something it can do nothing with raises an error, and its caller may catch that, a thousand
//! times over: a program that looks through rows and finds bad ones. The body had guessed that a list
//! comes, and no list came. But the bytecode doesn't get any further than the body did: it raises
//! at the very instruction where the body stopped. So that is no guess that failed, and the function
//! keeps its way into machine code for the rows that are good.

use super::super::native::{ONE_AT_A_TIME, PLACING, THROUGH_AGAIN, THROUGH_QUICK};
use super::*;

/// How the body of a test gets by the instruction that it is entered at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum By {
    /// It leaves there on a guess, and the bytecode runs the instruction.
    Leaving,
    /// The runtime runs it for a guess that failed (`again`).
    Again,
    /// The runtime runs it as machine code has it run what it has no code for (`quick`).
    Quick,
}

const EACH: [By; 3] = [By::Leaving, By::Again, By::Quick];

/// `src` with a body for `pull work`, which is entered at its first instruction that `is` the one
/// alone and gets by it like this. What the script prints, how many ways into the body were closed, and
/// how many leaves on a guess it had there at the end.
fn run_by(src: &str, by: By, is: impl Fn(&DecodedInstr) -> bool) -> (String, usize, Vec<u64>) {
    let p = script_program(src);
    let work = func_named(&p, "work");
    p.ready(work, Span::default()).expect("loads");
    let f = p.funcs.get(work).expect("loaded");
    let pc = f
        .code
        .iter()
        .flatten()
        .find(|d| is(d))
        .expect("in there")
        .pc;
    super::super::stack_starts_here(2 << 20);
    p.attach_test_body_resuming_at(work, &[pc]);
    THROUGH_AGAIN.set(by == By::Again);
    THROUGH_QUICK.set(by == By::Quick);
    let before = entered();
    let leaves = (by == By::Leaving).then_some((pc, true));
    let (out, end) = leaving(leaves, None, true, || vm_run_bare(&p, Vec::new()));
    THROUGH_AGAIN.set(false);
    THROUGH_QUICK.set(false);
    assert!(end.is_ok(), "{src}: {:?}", end.err().map(|e| e.message));
    assert!(entered() - before >= 64, "{src}: the body ran");
    let closed = p.native_worked().map_or(0, |worked| worked.closed);
    let left = marks(&p).into_iter().flat_map(|(_, _, left)| left);
    (out, closed, left.map(|(_, n)| n).collect())
}

/// A script that calls `work` a thousand times with each of these and catches what it raises.
fn a_thousand(work: &str, bad: &str) -> String {
    format!("{work}roll caught = 0\nfor n in 0..1000 {{\n  try {{ work({bad}) }} ashtray e {{ caught = caught + 1 }}\n}}\nexhale caught\n")
}

/// The two forms of a method's call.
fn is_a_method(d: &DecodedInstr) -> bool {
    matches!(d.op, Op::CALLM | Op::CALLM_L)
}

/// A null, a number and a text where a list is wanted, for each kind of instruction that wants one. (A
/// text has characters to loop over.)
#[test]
fn a_guess_that_fails_where_the_bytecode_raises_is_none() {
    type Is = fn(&DecodedInstr) -> bool;
    let work: [(&str, &str, Is, &[&str]); 4] = [
        (
            "a method",
            "pull work(xs) {\n  xs.push(1)\n  snuff 0\n}\n",
            is_a_method,
            &["null", "7", "\"abc\""],
        ),
        (
            "a method that is given nothing",
            "pull work(xs) {\n  stick n = xs.sum()\n  snuff n\n}\n",
            is_a_method,
            &["null", "7", "\"abc\""],
        ),
        (
            "an item",
            "pull work(xs) {\n  xs[0] = 1\n  snuff 0\n}\n",
            |d| d.op == Op::SETINDEX,
            &["null", "7", "\"abc\""],
        ),
        (
            "a loop",
            "pull work(xs) {\n  roll t = 0\n  for x in xs { t = t + 1 }\n  snuff t\n}\n",
            |d| d.op == Op::ITERPREP,
            &["null", "7"],
        ),
    ];
    for (what, work, is, all) in work {
        for bad in all {
            for by in EACH {
                let got = run_by(&a_thousand(work, bad), by, is);
                assert_eq!(
                    got,
                    ("1000\n".to_string(), 0, vec![]),
                    "{what} of {bad}, {by:?}"
                );
            }
        }
    }
}

/// Where the function goes on after the instruction that the body left at, the guess has failed,
/// whatever becomes of the function later.
#[test]
fn an_error_of_a_later_instruction_doesnt_excuse_a_guess() {
    let work = "pull work(xs) {\n  stick n = xs == 3\n  xs.push(n)\n  snuff 0\n}\n";
    let got = run_by(&a_thousand(work, "null"), By::Leaving, |d| {
        d.op != Op::CALLM
    });
    assert_eq!(got, ("1000\n".to_string(), 1, vec![64]));
}

/// A `try` of the function's own takes the error, in each turn of a loop: the body is left and entered
/// again for it each time. That costs what a guess costs that fails, and is counted like one.
#[test]
fn an_error_that_the_function_takes_itself_is_counted() {
    let src = "pull work(xs) {\n  roll t = 0\n  for i in 0..200 { try { xs.push(1) } ashtray e { t = t + 1 } }\n  snuff t\n}\nexhale work(null)\n";
    for by in EACH {
        let left = if by == By::Leaving { vec![64] } else { vec![] };
        let got = run_by(src, by, is_a_method);
        assert_eq!(got, ("200\n".to_string(), 1, left), "{by:?}");
    }
}

/// So is one that a function lets out which the body called: both are left for it, and what that costs
/// was measured (decision 0008, section 4).
#[test]
fn an_error_that_a_called_function_lets_out_is_counted() {
    let work = "pull inner(xs) {\n  xs.push(1)\n  snuff 0\n}\npull work(xs) {\n  stick n = inner(xs)\n  snuff n\n}\n";
    for by in EACH {
        let left = if by == By::Leaving { vec![64] } else { vec![] };
        let got = run_by(&a_thousand(work, "null"), by, |d| {
            matches!(d.op, Op::CALL | Op::CALLF)
        });
        assert_eq!(got, ("1000\n".to_string(), 1, left), "{by:?}");
    }
}

/// Bad rows between good ones: only what is no error counts.
#[test]
fn a_guess_that_fails_for_good_is_counted_among_errors() {
    // Every third row is a text, which has a length as a list does, and every third a null.
    let src = "pull work(xs) {\n  stick n = xs.len()\n  snuff n\n}\nstick rows = [\"abc\", null, null]\nroll caught = 0\nroll all = 0\nfor n in 0..300 {\n  try { all = all + work(rows[n % 3]) } ashtray e { caught = caught + 1 }\n}\nexhale all, caught\n";
    // Of the nulls between 63 texts none is in the count. The one behind them fills the window: that
    // it raises is known when the way in is closed.
    let got = run_by(src, By::Leaving, is_a_method);
    assert_eq!(got, ("300 200\n".to_string(), 1, vec![63]));
}

/// The instruction may be one of a function that the body has a call of in place. The error ends both,
/// and the guess was none, if neither takes it. If the function around the call does, in each turn of a
/// loop, it's counted.
#[test]
fn a_guess_in_a_call_in_place_is_none_either_where_that_raises() {
    let first = "pull first(xs) {\n  snuff xs[0]\n}\n";
    let lets_out = format!("{first}pull work(xs) {{\n  snuff first(xs) + 1\n}}\n");
    let takes = format!("{first}pull work(xs) {{\n  roll t = 0\n  for i in 0..200 {{ try {{ t = t + first(xs) }} ashtray e {{ t = t + 1 }} }}\n  snuff t\n}}\nexhale work(null)\n");
    for (src, says, closes) in [
        (a_thousand(&lets_out, "null"), "1000\n", false),
        (takes, "200\n", true),
    ] {
        let p = script_program(&src);
        let (work, first) = (func_named(&p, "work"), func_named(&p, "first"));
        p.ready(first, Span::default()).expect("loads");
        let code = &p.funcs.get(first).expect("loaded").code;
        let raises = |d: &DecodedInstr| d.op == Op::GETINDEX;
        let raises = code.iter().flatten().position(raises);
        super::super::stack_starts_here(2 << 20);
        p.attach_test_bodies_to(&[work]);
        ONE_AT_A_TIME.set(true);
        PLACING.set(Some(Placing {
            calling: None,
            stops_after: raises.map(|at| at as u32),
            in_front: false,
            on_a_guess: true,
            program: None,
        }));
        let (out, end) = leaving(None, None, true, || vm_run_bare(&p, Vec::new()));
        PLACING.set(None);
        ONE_AT_A_TIME.set(false);
        assert!(end.is_ok());
        assert_eq!(out, says);
        let ways = p.native_worked().map_or(0, |worked| worked.closed);
        let left = marks(&p).into_iter().flat_map(|(_, _, left)| left);
        let left: u64 = left.map(|(_, n)| n).sum();
        assert_eq!((ways > 0, left), (closes, 64 * ways as u64), "{src}");
    }
}
