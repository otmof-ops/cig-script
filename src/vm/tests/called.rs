// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Calls that a body makes by itself ([`cig_native::frames`]): the one word it
//! leaves behind, what the host makes of it when it is asked for something, and
//! how a call goes on whose function did not get to its return. Every
//! comparison of these tests runs so too ([`CALLED`]). Here it is said which
//! calls were made so and what the host saw of them, since a run that made none
//! would agree just as well.

use super::super::native;
use super::*;

/// What a run did: the calls its bodies made by themselves (those that
/// returned, those that came back before, and those there was no room for), how
/// many times a host moved to another record, and the calls it took in then.
type Did = ([u64; 3], (u64, u64));

fn counted<T>(f: impl FnOnce() -> T) -> (T, Did) {
    let before = (native::CALLED.get(), native::TAKEN_IN.get());
    let out = f();
    let after = (native::CALLED.get(), native::TAKEN_IN.get());
    let calls = std::array::from_fn(|n| after.0[n] - before.0[n]);
    let stood = (after.1 .0 - before.1 .0, after.1 .1 - before.1 .1);
    (out, (calls, stood))
}

/// What `src` prints with the tests' bodies in `style`, and what they did.
fn called(src: &str, style: Style) -> (String, Did) {
    let p = script_program(src);
    super::super::stack_starts_here(2 << 20);
    p.attach_test_bodies_for_every_pc();
    let buf = Buf::default();
    let mut i = interp();
    i.out = Box::new(buf.clone());
    let (end, did) = counted(|| in_style(style, || run_script(&mut i, &p)));
    assert!(end.is_ok(), "{:?}", end.err().map(|e| e.message));
    (buf.text(), did)
}

/// The plain style of them: an instruction at a time, to the return.
const PLAIN: Style = CALLED[0];

/// Two calls a turn, one of a function that makes a call itself.
const TWICE: &str = "pull add(x, y) {\n  snuff x + y\n}\npull twice(x) {\n  snuff add(x, x)\n}\nroll t = 0\nfor i in 0..5 {\n  t = twice(t) + add(i, 1)\n}\nexhale t\n";

#[test]
fn a_body_makes_every_call_but_a_functions_first() {
    let printed = script_agrees_under_bodies(TWICE, 0);
    assert_eq!(printed, "57\n");
    // Fifteen calls. The VM makes a function's first, and with it knows that
    // its body can be entered.
    let (said, (calls, stood)) = called(TWICE, PLAIN);
    assert_eq!((said, calls), (printed.clone(), [13, 0, 0]));
    // The host is asked for `add`'s sum and for the arguments, so it takes in
    // every call, one at a time.
    assert_eq!(stood.1, 13);
    // One that stops at once is the bytecode's from there on, and what it calls
    // is the VM's then.
    let entered = native::ENTERED.get();
    let (said, (calls, _)) = called(TWICE, CALLED[2]);
    assert_eq!((said, calls), (printed.clone(), [0, 13, 0]));
    // The instruction it stopped at is the bytecode's to run. It is entered
    // again after that one, and not at it: thirteen times less.
    assert_eq!(native::ENTERED.get() - entered, 55, "and not 68");
    // `add` is a step, the sum and a return; `twice` is a step, two copies, the
    // call and a return.
    let (said, (calls, _)) = called(TWICE, CALLED[3]);
    assert_eq!((said, calls[2]), (printed, 0));
    assert!(calls[0] > 0 && calls[1] > 0, "{calls:?}");
}

#[test]
fn the_host_hears_of_a_call_when_it_is_asked_for_something_and_not_before() {
    // Functions that give back what they were given: nothing is asked for.
    let given =
        "pull same(x) {\n  snuff x\n}\nroll t = 0\nfor i in 0..9 {\n  t = same(i)\n}\nexhale t\n";
    assert_eq!(script_agrees_under_bodies(given, 0), "8\n");
    let (said, (calls, stood)) = called(given, PLAIN);
    assert_eq!((said.as_str(), calls, stood.1), ("8\n", [8, 0, 0], 0));
    // Four that do nothing but call the next, and the last asks for a number:
    // it is heard of all of them at once then.
    let chain = "pull d() {\n  snuff 7\n}\npull c() {\n  snuff d()\n}\npull b() {\n  snuff c()\n}\npull a() {\n  snuff b()\n}\nroll t = 0\nfor i in 0..6 {\n  t = t + a()\n}\nexhale t\n";
    assert_eq!(script_agrees_under_bodies(chain, 0), "42\n");
    let (said, (calls, stood)) = called(chain, PLAIN);
    assert_eq!((said.as_str(), calls), ("42\n", [20, 0, 0]));
    // Once down and once back for each of the five turns, and what it takes to
    // have the first four calls made by the VM.
    assert_eq!(stood.1, 20);
    assert!(stood.0 < 14, "{stood:?}");
}

#[test]
fn an_error_in_a_called_function_is_offered_where_it_is_and_at_the_call() {
    // Two calls deep, caught by the function around them, further out, and by
    // nobody; and with the budget that ends the run wherever it does. The
    // function that catches holds an open try: it is called by the VM.
    let functions = "pull at(xs, i) {\n  snuff xs[i]\n}\npull pair(xs, i) {\n  snuff at(xs, i) + at(xs, i + 1)\n}\npull sum(xs, n) {\n  roll t = 0\n  for i in 0..n {\n    t += pair(xs, i)\n  }\n  snuff t\n}\npull tried(xs, n) {\n  try {\n    snuff pair(xs, n) + sum(xs, n)\n  } ashtray e {\n    exhale \"${e.message} at ${e.line}\"\n    snuff -1\n  }\n}\n";
    let caught = format!(
        "{functions}exhale tried([1, 2, 3], 1)\nexhale tried([1, 2, 3], 2)\nfor k in 0..3 {{\n  try {{\n    exhale sum([4, 5], k)\n  }} ashtray e {{\n    exhale \"at ${{k}}: ${{e.message}}\"\n  }}\n}}\n"
    );
    let whole = script_agrees_under_bodies(&caught, 0);
    assert_eq!(whole.lines().count(), 6, "{whole}");
    let uncaught = format!("{functions}exhale sum([1, 2], 1)\nexhale sum([1, 2], 2)\n");
    script_agrees_under_bodies(&uncaught, 0);
    for budget in (1..64).step_by(3) {
        script_agrees_under_bodies(&caught, budget);
    }
    // Two of the errors come up through a call that a body made: the one in
    // `at` through `pair` is two calls of theirs.
    let (_, (calls, _)) = called(&caught, PLAIN);
    assert!(calls[0] >= 6 && calls[1] >= 4, "{calls:?}");
}

/// The budget ends inside a call whose caller is in a loop, and nothing was asked
/// of the host since that one was called itself: how many loops it is in is what
/// its machine code wrote. What the error says goes by them. And a function with
/// no loop writes nothing there, where another call's loops may stand.
#[test]
fn a_caller_the_host_has_not_seen_is_in_the_loops_it_says() {
    let src = "pull one(n) {\n  snuff n\n}\npull run(n) {\n  while true {\n    snuff one(n)\n  }\n}\npull none(n) {\n  snuff one(n)\n}\nexhale run(1), none(2), run(3), none(4), run(5), none(6)\n";
    assert_eq!(script_agrees_under_bodies(src, 0), "1 2 3 4 5 6\n");
    for budget in 1..36 {
        script_agrees_under_bodies(src, budget);
    }
    // Both kinds are among them: the step in `one` that `run` waits for the third
    // time, and the one that `none` does.
    let said = |budget: u64| left_by(&mut interp(), &script_program(src), budget).0;
    let never_ends = [16, 18].map(|budget| said(budget).contains("never ends"));
    assert_eq!(never_ends, [true, false]);
}

#[test]
fn calls_of_a_bodys_own_nest_as_deep_as_calls_do_and_no_deeper() {
    // As many as the machine's stack is known to have room for at a time: the
    // VM makes the next, and it goes on from there.
    let p = program(&down_module(200));
    super::super::stack_starts_here(2 << 20);
    p.attach_test_bodies_for_every_pc();
    let (r, (calls, _)) = counted(|| in_style(PLAIN, || run(&mut interp(), &p)));
    assert_eq!(r.expect("ran").repr(), "200");
    let fit = native::bodies_that_fit() as u64;
    assert!(
        (8..=16).contains(&fit),
        "{fit} in a thread of two mebibytes"
    );
    let [made, back, refused] = calls;
    assert_eq!((made + refused, back), (200, 0), "all but the first");
    assert!(
        refused >= 200 / fit && refused <= 200 / (fit / 2),
        "{refused}"
    );
    // One too many: the error is the one a call raises, where it raises it.
    let m = down_module(5000);
    let deepest = |i: &mut Interp, p: &Rc<Program>| left_by(i, p, 0);
    let want = deepest(&mut interp(), &program(&m));
    assert!(want.0.starts_with("E506"), "{want:?}");
    for style in CALLED {
        let (got, did) = std::thread::scope(|s| {
            let deep = std::thread::Builder::new().stack_size(256 << 20);
            let run = deep.spawn_scoped(s, || {
                super::super::stack_starts_here(256 << 20);
                let p = program(&m);
                p.attach_test_bodies_for_every_pc();
                counted(|| in_style(style, || deepest(&mut interp(), &p)))
            });
            run.expect("a thread").join().expect("it ends")
        });
        assert_eq!(got, want, "{}", style.0);
        // The functions count no steps, so nothing else tells whether machine
        // code went deeper than calls may nest before the VM was asked.
        let [made, back, _] = did.0;
        let calls = made + back;
        assert!((1..4_000).contains(&calls), "{}: {did:?}", style.0);
    }
}

#[test]
fn every_body_is_credited_with_the_steps_it_counted_itself() {
    // The caller counts eight a turn, and the function one: it does nothing
    // that its caller's work could pay for when its guesses fail.
    let src = "pull inc(n) {\n  snuff n + 1\n}\npull many(n) {\n  roll t = 0\n  roll s = 0\n  for i in 0..n {\n    s = s + 1\n    s = s + 2\n    s = s + 3\n    s = s + 4\n    s = s + 5\n    s = s + 6\n    t = inc(t)\n  }\n  snuff t + s\n}\nroll u = 0\nfor k in 0..10 {\n  u = many(10)\n}\nexhale u\n";
    let p = script_program(src);
    super::super::stack_starts_here(2 << 20);
    p.attach_test_bodies_for_every_pc();
    let (end, (calls, stood)) = counted(|| in_style(PLAIN, || run_script(&mut interp(), &p)));
    assert!(end.is_ok());
    // The VM makes the first call of each.
    assert_eq!((calls, stood.1), ([9 + 99, 0, 0], 9 + 99));
    let native = p.held().expect("native code");
    let own = |name: &str| {
        let body = native.held_body(func_named(&p, name));
        body.expect("a body").own_steps()
    };
    // What the VM entered counts its steps through it. The others count their
    // own: one a call, and four and eight a turn.
    assert_eq!((own("inc"), own("many")), (99, 9 * 84));
    // A call that comes right after a step of the caller's, which nobody has
    // asked the runtime about: `one` takes nothing.
    let src = "pull one() {\n  snuff 1\n}\npull many(n) {\n  roll t = 0\n  for i in 0..n {\n    t = one()\n  }\n  snuff t\n}\nroll u = 0\nfor k in 0..10 {\n  u = many(10)\n}\nexhale u\n";
    let p = script_program(src);
    p.attach_test_bodies_for_every_pc();
    assert!(in_style(PLAIN, || run_script(&mut interp(), &p)).is_ok());
    let native = p.held().expect("native code");
    let own = |name: &str| {
        native
            .held_body(func_named(&p, name))
            .map(|b| b.own_steps())
    };
    assert_eq!((own("one"), own("many")), (Some(99), Some(9 * 22)));
}

#[test]
fn a_row_is_of_the_build_there_is_now() {
    // A frame goes on in the body it was in when a build came. Where that is
    // entered at the function's first instruction once more, the row is not its
    // to open: it would say where the code lies that this build has under the
    // same number.
    let p = incs(3);
    let inc = func_named(&p, "inc");
    let ran = || in_style(PLAIN, || run(&mut interp(), &p));
    assert!(ran().is_ok() && is_open(&p, inc));
    let first = p.held().expect("native code");
    let before = first.held_body(inc).expect("a body");
    p.come_for_tests(&[], None);
    assert!(!is_open(&p, inc), "every row is shut when a build comes");
    let now = p.held().expect("the build that came");
    assert!(ran().is_ok() && is_open(&p, inc), "the VM opened it again");
    p.functions.shut(inc);
    let opened = |body| {
        in_style(PLAIN, || now.opens(&p.functions, inc, body));
        is_open(&p, inc)
    };
    assert!(!opened(before));
    assert!(opened(now.held_body(inc).expect("a body")), "the control");
}

#[test]
fn a_function_whose_frame_is_more_than_registers_is_the_vms_to_call() {
    let of = |f: &str| {
        format!("pull f(x) {{\n{f}}}\nroll t = 0\nfor i in 0..5 {{\n  t = t + f(i)\n}}\nexhale t\n")
    };
    // The control, and one with a loop: its frame has a nesting, which its body
    // keeps.
    let plain = of("  snuff x\n");
    let a_loop = of("  roll s = 0\n  for k in 0..x {\n    s += k\n  }\n  snuff s\n");
    // A try, a register a closure shares, and an open burn.
    let a_try = of("  try {\n    snuff x\n  } ashtray e {\n    snuff 0\n  }\n");
    let shared = of("  roll n = x\n  stick g = pack() => n\n  n = n + 1\n  snuff g()\n");
    let a_burn = of("  burn {\n    snuff x\n  }\n");
    // And a caller with a shared register, whose calls take cells away.
    let caller = "pull f(x) {\n  snuff x\n}\npull g(n) {\n  roll t = 0\n  stick see = pack() => t\n  for i in 0..n {\n    t = t + f(i)\n  }\n  snuff see()\n}\nexhale g(5)\n".to_string();
    for (what, src, calls) in [
        ("registers alone", &plain, 4),
        ("a loop", &a_loop, 4),
        ("a try", &a_try, 0),
        ("a shared register", &shared, 0),
        ("a burn", &a_burn, 0),
        ("a caller with a shared register", &caller, 0),
    ] {
        script_agrees_under_bodies(src, 0);
        let (_, (made, _)) = called(src, PLAIN);
        assert_eq!(made, [calls, 0, 0], "{what}");
    }
}

#[test]
fn a_function_says_of_itself_whether_machine_code_calls_it() {
    let of = |change: fn(&mut BcFunction)| {
        let mut m = down_module(3);
        change(&mut m.main.children[0]);
        let p = program(&m);
        p.ready(1, Span::default()).expect("it loads");
        p
    };
    let can = |p: &Program| p.funcs.get(1).expect("loaded").can_be_called();
    let plain = of(|_| {});
    assert!(can(&plain));
    // What is done in the caller's burn, the VM's own call makes ready.
    assert!(!can(&of(|f| f.requires_burn = true)));
}

#[test]
fn what_a_called_functions_registers_held_before_is_let_go_of() {
    // `keeps` leaves a list in a register of its own that `next` has after it.
    // The list is held by nobody then, and a map with it is gone.
    let src = "pull keeps(n) {\n  stick a = [n, n]\n  stick b = {of: a}\n  snuff b.of.len()\n}\npull next(n) {\n  stick a = n + 1\n  stick b = a + 1\n  snuff a + b\n}\nroll t = 0\nfor i in 0..20 {\n  t = t + keeps(i) + next(i)\n}\nexhale t\n";
    let printed = script_agrees_under_bodies(src, 0);
    assert_eq!(printed, "480\n");
    let (_, (calls, _)) = called(src, PLAIN);
    assert_eq!(calls, [38, 0, 0]);
    // What a call gives is moved to the caller, whatever that had there.
    let texts = "pull hold(s) {\n  stick t = s + \"!\"\n  snuff t\n}\nroll out = \"\"\nfor i in 0..5 {\n  out = hold(out)\n}\nexhale out\nexhale hold(hold(\"a\"))\n";
    assert_eq!(script_agrees_under_bodies(texts, 0), "!!!!!\na!!\n");
}

#[test]
fn a_closure_is_held_for_as_long_as_a_call_of_it_lasts() {
    // Two counters, each with two functions that share its number. `both` calls
    // what it is given, one after the other, and the runtime writes and reads
    // what each captured: of the wrong closure it would be the other's number.
    let src = "pull counter(start) {\n  roll n = start\n  snuff {more: pack(by) {\n    n = n + by\n    snuff n\n  }, now: pack() => n}\n}\npull both(f, g, x) {\n  snuff f(x) - g(x)\n}\npull twice(f, x) {\n  snuff f(f(x))\n}\nstick a = counter(0)\nstick b = counter(1000)\nstick up = a.more\nstick down = b.more\nstick add = pack(x) => x + 7\nroll t = 0\nfor i in 0..50 {\n  t = t + both(up, down, i) + twice(add, i)\n}\nstick now = a.now\nexhale t\nexhale now()\nexhale b.now()\n";
    let printed = script_agrees_under_bodies(src, 0);
    let sum: i64 = (0..50).sum();
    // The two counters are a thousand apart in every turn.
    let t = 50 * -1000 + sum + 50 * 14;
    assert_eq!(printed, format!("{t}\n{sum}\n{}\n", 1000 + sum));
    native::CLOSURES.set(0);
    let (said, (calls, stood)) = called(src, PLAIN);
    assert_eq!(said, printed);
    // `both`, `twice` and what they call, in every turn but the first of each.
    assert!(calls[0] >= 49 * 6, "{calls:?}");
    assert!(stood.1 >= 49 * 4, "{stood:?}");
    // A call of a closure is over before the next one is made.
    assert_eq!(native::CLOSURES.get(), 1, "held at a time");
    // And called through one another there are as many as there are calls.
    let through = "pull through(f, g) {\n  snuff pack(x) => f(g(x))\n}\nstick one = pack(x) => x + 1\nroll all = one\nfor i in 0..5 {\n  all = through(all, one)\n}\nroll t = 0\nfor i in 0..20 {\n  t = t + all(i)\n}\nexhale t\n";
    assert_eq!(script_agrees_under_bodies(through, 0), "310\n");
    native::CLOSURES.set(0);
    let (_, (calls, _)) = called(through, PLAIN);
    assert!(calls[0] >= 19 * 11, "{calls:?}");
    assert_eq!(native::CLOSURES.get(), 5, "one inside the other");
}

#[test]
fn a_call_inside_a_call_in_place_leaves_a_word_for_each() {
    // `sum` has a loop, so nobody has it in place, and `twice` and `more` have
    // none: the top level has those in place, one in the other, and calls `sum`
    // from inside the inner one.
    let functions = "pull sum(xs) {\n  roll t = 0\n  for x in xs {\n    t += x\n  }\n  snuff t\n}\npull twice(xs) {\n  stick a = sum(xs)\n  snuff a + sum(xs)\n}\npull more(xs, n) {\n  stick a = twice(xs)\n  snuff a + n\n}\n";
    let src =
        format!("{functions}roll t = 0\nfor i in 0..9 {{\n  t += more([i, 1], i)\n}}\nexhale t\n");
    let printed = script_agrees_under_bodies(&src, 0);
    assert_eq!(printed, "126\n");
    let inside = |src: &str, style: Style| {
        let before = native::INSIDE.get();
        let (said, did) = called(src, style);
        (said, native::INSIDE.get() - before, did)
    };
    let whole = CALLED[6];
    let (said, made, (calls, stood)) = inside(&src, whole);
    // The VM makes the first call of `sum`.
    assert_eq!((said, made), (printed, 17), "{calls:?}");
    // The host is asked in every one of them, and finds three calls each time:
    // `more` and `twice`, which have no frame, and `sum`.
    assert_eq!(stood.1, 3 * 17, "{stood:?}");
    // An error in `sum` is raised in it, in `twice` and in `more`, and caught in
    // any of them or further out.
    let raised = format!("{functions}for i in 0..4 {{\n  try {{\n    exhale more([i, 1], i)\n    exhale more([i, \"a\"], i)\n  }} ashtray e {{\n    exhale \"${{e.message}} at ${{e.line}}\"\n  }}\n}}\nexhale more([[]], 1)\n");
    script_agrees_under_bodies(&raised, 0);
    for budget in (1..90).step_by(7) {
        script_agrees_under_bodies(&raised, budget);
    }
}

/// A program whose one function `inc` is called by the top level so many times,
/// with a body for each, and native code that gives up what does not pay.
fn incs(times: u32) -> Rc<Program> {
    incs_of(times, 1)
}

/// [`incs`], with an `inc` that counts so many steps a call.
fn incs_of(times: u32, steps: u16) -> Rc<Program> {
    let src = format!("pull inc(n) {{\n  snuff n + 1\n}}\nroll t = 0\nfor i in 0..{times} {{\n  t = inc(t)\n}}\nexhale t\n");
    let ast = crate::syntax::parse(&src).expect("parses");
    let bytes = crate::lower::module_bytes(&ast, "t.cig").expect("lowers");
    let mut m = cig_bytecode::parse_module(&bytes).expect("reads");
    let first = &mut m.main.children[0].instrs[0];
    assert_eq!(*first, Instr::abx(Op::STEPS, 0, 1));
    *first = Instr::abx(Op::STEPS, 0, steps);
    let p = program(&m);
    super::super::stack_starts_here(2 << 20);
    p.attach_test_bodies_for_every_pc();
    p
}

fn is_open(p: &Rc<Program>, func: usize) -> bool {
    p.functions.is_open(func)
}

#[test]
fn a_function_whose_guesses_keep_failing_is_the_vms_to_call_again() {
    // Every instruction of `inc`'s that is no step and no return is a guess that
    // failed: one a call, and a call pays for half of one.
    let again: Style = (
        "calls of its own, each instruction a failed guess",
        Turn::Again,
        false,
        None,
        Place::Called,
    );
    let ran_of = |times: u32, steps: u16| {
        let p = incs_of(times, steps);
        native::IMPATIENT.set(true);
        let (end, (calls, _)) = counted(|| in_style(again, || run_script(&mut interp(), &p)));
        native::IMPATIENT.set(false);
        assert!(end.is_ok());
        let inc = func_named(&p, "inc");
        (is_open(&p, inc), calls)
    };
    let ran = |times| ran_of(times, 1);
    // The look is at the 64th failure, the first of which was in the VM's call.
    // The runtime takes the frame back there, and makes every call from then on.
    assert_eq!(ran(63), (true, [62, 0, 0]));
    assert_eq!(ran(1000), (false, [62, 1, 0]));
    // A failure is paid for by sixteen steps of the body's own, and a call that
    // the VM need not make is worth eight.
    assert_eq!(ran_of(1000, 9), (true, [999, 0, 0]));
    assert_eq!(ran_of(1000, 7), (false, [62, 1, 0]));
}

#[test]
fn a_function_that_is_on_trial_or_off_is_the_vms_to_call() {
    let p = incs(3);
    let inc = func_named(&p, "inc");
    let calls = |p: &Rc<Program>| {
        let (end, (calls, _)) = counted(|| in_style(PLAIN, || run(&mut interp(), p)));
        assert!(end.is_ok());
        (calls[0], is_open(p, inc))
    };
    assert_eq!(calls(&p), (2, true));
    assert_eq!(
        calls(&p),
        (3, true),
        "it stays open from one run to the next"
    );
    // On its bytecode, and then on its native code for a turn of a trial.
    p.runs_native(inc, None);
    assert!(!is_open(&p, inc));
    assert_eq!(calls(&p), (0, false));
    p.in_slices(1 << 10);
    p.runs_native(inc, Some(1 << 5));
    assert_eq!(calls(&p), (0, false));
    // The trial is over, and it has its native code as every function has it.
    p.runs_native(inc, Some(1 << 10));
    assert_eq!(calls(&p), (2, true));
    // Given up for good.
    p.gives_up(inc);
    assert_eq!(calls(&p), (0, false));
}

/// Between two places where its body can be entered a function runs on the fast
/// loop, with the calls it makes and the returns to it, as one with no body
/// does. Where the body can be entered after a call, the driver enters it.
#[test]
fn the_fast_loop_runs_a_function_with_a_body_up_to_a_way_into_it() {
    let src = "pull leaf(x) {\n  snuff x + 1\n}\npull work(n) {\n  roll t = 0\n  for i in 0..n {\n    t = leaf(t)\n  }\n  snuff t\n}\nexhale work(50)\n";
    let first = script_program(src);
    run_script(&mut interp(), &first).expect("runs");
    let work = func_named(&first, "work");
    // The pc after the call in the loop: where the call's return goes on.
    let after = {
        let proto = first.funcs.get(work).expect("work ran");
        let call = proto.code.iter().flatten().find(|d| d.op == Op::CALLF);
        let call = call.expect("a call");
        call.pc + call.width
    };
    let run = |pcs: &[u32]| {
        let p = script_program(src);
        super::super::stack_starts_here(2 << 20);
        p.attach_test_body_resuming_at(work, pcs);
        let buf = Buf::default();
        let mut i = interp();
        i.out = Box::new(buf.clone());
        let before = (quick(), native::ENTERED.get(), DRIVEN.get());
        // The body runs one instruction and is left.
        let one = ("", Turn::One, false, None, Place::Never);
        in_style(one, || run_script(&mut i, &p)).expect("runs");
        assert_eq!(buf.text(), "50\n");
        let now = (quick(), native::ENTERED.get(), DRIVEN.get());
        let calls = (now.0 .0 - before.0 .0, now.0 .1 - before.0 .1);
        (calls, now.1 - before.1, now.2 - before.2)
    };
    // Entered at its first instruction alone. There are 51 calls, of which the
    // first of each function loads it and is the general path's. The fast loop
    // makes the others, and every return, and the driver sees none of them.
    let ((calls, returns), entered, driven) = run(&[0]);
    assert_eq!((calls, returns, entered), (49, 51, 1));
    assert!(driven < 10, "{driven}");
    // Entered after each call as well: the loop makes the calls all the same,
    // and comes back for the body fifty times.
    let ((calls, returns), entered, driven) = run(&[0, after]);
    assert_eq!((calls, returns, entered), (49, 51, 51));
    assert!((100..115).contains(&driven), "{driven}");
}

/// What a function does up to the place its body is entered at it does once: the
/// fast loop that ran it there says in the frame how far it came.
#[test]
fn what_a_function_does_before_its_body_opens_it_does_once() {
    let src = "pull fill(xs, n) {\n  xs.push(n)\n  for i in 0..n {\n    xs.push(i)\n  }\n  snuff xs.len()\n}\nroll xs = []\nfor k in 0..20 {\n  fill(xs, 3)\n}\nexhale xs.len()\n";
    let first = script_program(src);
    run_script(&mut interp(), &first).expect("runs");
    let fill = func_named(&first, "fill");
    // Where its loop's first turn begins.
    let turn = {
        let proto = first.funcs.get(fill).expect("fill ran");
        let into = proto.code.iter().flatten().find(|d| d.op == Op::FORPREP);
        let into = into.expect("a loop");
        into.pc + into.width
    };
    let p = script_program(src);
    super::super::stack_starts_here(2 << 20);
    p.attach_test_body_resuming_at(fill, &[turn]);
    let buf = Buf::default();
    let mut i = interp();
    i.out = Box::new(buf.clone());
    let before = native::ENTERED.get();
    let one = ("", Turn::One, false, None, Place::Never);
    in_style(one, || run_script(&mut i, &p)).expect("runs");
    assert_eq!(buf.text(), "80\n", "one and three for each call");
    assert_eq!(native::ENTERED.get() - before, 60, "in every turn");
}

/// Machine code says itself how many loops a function is in where it calls
/// another one. Whoever stops it later finds the function in as many as it is
/// in then, and the interpreter in no more: an error says whether the script is
/// in a loop.
#[test]
fn a_function_that_left_its_loop_and_called_is_in_no_loop() {
    // In the loop and after it is work that the runtime runs for a body, and a
    // call between the two.
    let src = "pull same(x) {\n  snuff x\n}\npull work(n) {\n  roll t = 1\n  for i in 0..n {\n    t = t + i\n    exhale t\n  }\n  t = same(t)\n  exhale t\n  snuff t\n}\nroll s = 0\ns = work(2)\ns = work(2)\nfor i in 0..2 {\n  s = work(3)\n}\ns = work(1)\nexhale s\n";
    script_agrees_under_bodies(src, 0);
    let (mut inside, mut outside) = (0, 0);
    for budget in 1..70 {
        script_agrees_under_bodies(src, budget);
        let end = walked(src, budget).1;
        match end.contains("your loop never ends") {
            _ if end == "ok" => break,
            true => inside += 1,
            false => outside += 1,
        }
    }
    assert!(
        inside > 10 && outside > 10,
        "{inside} in a loop, {outside} not"
    );
}
