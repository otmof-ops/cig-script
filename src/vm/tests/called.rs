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
    // nobody; and with the budget that ends the run wherever it does.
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

/// A `try` that the VM keeps no record of ([`Proto::quiet`]) is nothing that a call has to
/// make: a body calls such a function like any other. An error goes to its catch by where it
/// was raised, and the bytecode runs that. The body that called goes on behind its call.
#[test]
fn a_function_whose_try_needs_no_record_is_a_bodys_to_call() {
    let half = "pull half(x) {\n  if x % 2 == 1 {\n    cough \"odd ${x}\"\n  }\n  snuff x / 2\n}\n";
    let tried = "pull tried(x) {\n  try {\n    snuff half(x)\n  } ashtray e {\n    x = len(e.message)\n  }\n  snuff 0 - x\n}\n";
    let turns = "roll t = 0\nfor i in 0..12 {\n  t = t * 2 + tried(i)\n}\nexhale t\n";
    let src = format!("{half}{tried}{turns}");
    script_agrees_under_bodies(&src, 0);
    for budget in (1..200).step_by(7) {
        script_agrees_under_bodies(&src, budget);
    }
    let (said, (calls, _)) = called(&src, PLAIN);
    // Twelve calls of each function, and the VM makes the first. `half` comes back with an
    // error in six turns, and so does `tried`, whose catch is the bytecode's. What `tried`
    // calls in the first turn, which is the VM's own, its body calls.
    assert_eq!(calls, [10, 12, 0], "{said}");
    // So it is with a `finally`, but not where that has a function in it. Then there is one
    // for all who come into it, the VM keeps records, and a body calls `half` alone.
    for (last, by_bodies) in [("0", [10, 12, 0]), ("[0].map(pack(v) => v)[0]", [5, 6, 0])] {
        let finally = format!("  }} finally {{\n    x += {last}\n  }}\n  snuff 0 - x");
        let tried = tried.replace("  }\n  snuff 0 - x", &finally);
        let src = format!("{half}{tried}{turns}");
        assert_eq!(script_agrees_under_bodies(&src, 0), said);
        for budget in (1..240).step_by(17) {
            script_agrees_under_bodies(&src, budget);
        }
        let (_, (calls, _)) = called(&src, PLAIN);
        assert_eq!(calls, by_bodies, "{src}");
    }
    // Nor does it matter whether its errors come out. With none each of the 22 calls ends well.
    let through = tried.replace(
        "ashtray e {\n    x = len(e.message)",
        "finally {\n    x += 0",
    );
    let src = format!("{half}{through}{turns}").replace("tried(i)", "tried(i * 2)");
    let caught = src.replace(
        "  t = t * 2 + tried(i * 2)\n",
        "  try {\n    t += tried(i)\n  } ashtray e {\n    t += len(e.message)\n  }\n",
    );
    for (src, ended) in [(src, [22, 0, 0]), (caught, [10, 12, 0])] {
        script_agrees_under_bodies(&src, 0);
        let (said, (calls, _)) = called(&src, PLAIN);
        assert_eq!(calls, ended, "{said}");
    }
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

/// The same of a caller that asks the host for nothing before it calls: it counts
/// its step, says that it is in a loop, and calls. So does one after it in the
/// same record, which has no loop and says nothing.
#[test]
fn a_callers_loops_are_what_it_wrote_and_nothing_older() {
    let steps = |nest: u8| Instr::abx(Op::STEPS, nest, 1);
    let calls_the_last = |name: &str, code: Vec<Instr>| {
        let mut f = child_fn(name, 0, 1, code);
        f.callees = vec![3];
        with_rows(f)
    };
    let call = abc(Op::CALLF, 0, 0, 0);
    let turns = calls_the_last("turns", vec![steps(1), call, ret(0)]);
    let straight = calls_the_last("straight", vec![steps(0), call, ret(0)]);
    let last = child_fn(
        "last",
        0,
        1,
        vec![steps(0), abc(Op::LOADNULL, 0, 0, 0), ret(0)],
    );
    let each = [0, 1, 0, 1, 0, 1].map(|callee| abc(Op::CALLF, 0, 0, callee));
    let mut f = main_fn(1, each.into_iter().chain([ret(0)]).collect());
    f.callees = vec![1, 2];
    f.children = vec![turns, straight, with_rows(last)];
    let m = module(f);
    // Two steps a call. The odd budgets end in `last`: after 5 and 9 steps for
    // `turns`, and after 7 and 11 for `straight`.
    for (budget, never_ends) in [(5, true), (7, false), (9, true), (11, false)] {
        let p = program_with_test_bodies(&m);
        let before = native::TAKEN_IN.get().1;
        let said = in_style(PLAIN, || left_by(&mut interp(), &p, budget)).0;
        assert_eq!(said.contains("never ends"), never_ends, "{budget}: {said}");
        assert!(native::TAKEN_IN.get().1 - before >= 2, "both at once");
    }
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
                let (got, did) = counted(|| in_style(style, || deepest(&mut interp(), &p)));
                (got, (did, native::BY_THE_LOOP.get()))
            });
            run.expect("a thread").join().expect("it ends")
        });
        assert_eq!(got, want, "{}", style.0);
        // The functions count no steps, so nothing else tells whether machine
        // code went deeper than calls may nest before the VM was asked. A body that
        // stops at its call has the VM's loop make it, and that has a body run it.
        let (([made, back, _], _), [returned, stopped, _]) = did;
        let calls = made + back + returned + stopped;
        assert!((1..4_000).contains(&calls), "{}: {did:?}", style.0);
    }
}

/// How many calls the VM had to make for want of room in six turns of a loop, each of which does this
/// with calls nested three thousand deep. At a start there are places for the registers of a
/// thousand. The first call that goes deeper has as many more opened, and the first behind those
/// twice as many, and every body that stands below hears of it: so that's two calls for the whole
/// loop, and none in the turns behind the first.
fn refused_in(turn: &str, prints: &str) -> u64 {
    let down = "pull down(n) {\n  if n == 0 {\n    snuff 0\n  }\n  snuff 1 + down(n - 1)\n}\npull ends(n, xs) {\n  if n == 0 {\n    snuff xs[5]\n  }\n  snuff 1 + ends(n - 1, xs)\n}\npull tried(n) {\n  try {\n    snuff ends(n, [1])\n  } ashtray e {\n    snuff down(n)\n  }\n}\n";
    let src = format!(
        "{down}pull many(n) {{\n  roll t = 0\n  for i in 0..n {{\n    t += {turn}\n  }}\n  snuff t\n}}\nexhale many(6)\n"
    );
    let (said, [made, back, refused]) = std::thread::scope(|s| {
        let deep = std::thread::Builder::new().stack_size(256 << 20);
        let run = deep.spawn_scoped(s, || {
            super::super::stack_starts_here(256 << 20);
            let p = script_program(&src);
            p.attach_test_bodies_for_every_pc();
            let buf = Buf::default();
            let mut i = interp();
            i.out = Box::new(buf.clone());
            let (end, did) = counted(|| in_style(PLAIN, || run_script(&mut i, &p)));
            assert!(end.is_ok(), "{:?}", end.err().map(|e| e.message));
            (buf.text(), did.0)
        });
        run.expect("a thread").join().expect("it ends")
    });
    println!("{turn}: {made} made, {back} came back, {refused} refused");
    assert_eq!(said.trim_end(), prints, "{turn}");
    assert!(made + back > 17_000, "{turn}: {made} {back}");
    refused
}

#[test]
fn a_loop_hears_of_the_room_that_a_recursion_in_it_has_opened() {
    assert_eq!(refused_in("down(3000)", "18000"), 2);
}

/// The function that `map` calls runs in a body that a host of its own stands at, and the loop's is
/// the one below. Its machine begins with places for eight calls, and is kept from turn to turn.
#[test]
fn a_loop_hears_of_the_room_that_was_opened_in_what_a_builtin_called() {
    let turn = "[3000].map(pack(x) => down(x))[0] + down(3000)";
    assert!(refused_in(turn, "36000") <= 9 + 2);
}

/// An error from far down ends three thousand calls at once, and the function that catches it goes
/// down once more.
#[test]
fn a_loop_hears_of_the_room_that_an_error_came_up_through() {
    assert!(refused_in("tried(3000)", "18000") <= 2);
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
    // Each counts its own steps, whoever called it: one a call, and four and eight a
    // turn.
    assert_eq!((own("inc"), own("many")), (100, 10 * 84));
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
    // The first call of `many` is the VM's, which counts all of it. The last step of any
    // other is the caller's: nobody asks the runtime about it before that one goes on.
    assert_eq!((own("one"), own("many")), (Some(100), Some(23 + 9 * 22)));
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
    // So is a frame with a try whose errors are found by where they were raised.
    let a_try = of("  try {\n    snuff x\n  } ashtray e {\n    snuff 0\n  }\n");
    let a_finally = of("  try {\n    snuff x\n  } finally {\n    x += 1\n  }\n");
    // A try that the VM has a record of, a register a closure shares, and an open burn.
    let a_record =
        of("  try {\n    snuff x\n  } finally {\n    x += [1].map(pack(y) => y)[0]\n  }\n");
    let shared = of("  roll n = x\n  stick g = pack() => n\n  n = n + 1\n  snuff g()\n");
    let a_burn = of("  burn {\n    snuff x\n  }\n");
    // And a caller with a shared register, whose calls take cells away.
    let caller = "pull f(x) {\n  snuff x\n}\npull g(n) {\n  roll t = 0\n  stick see = pack() => t\n  for i in 0..n {\n    t = t + f(i)\n  }\n  snuff see()\n}\nexhale g(5)\n".to_string();
    for (what, src, calls) in [
        ("registers alone", &plain, 4),
        ("a loop", &a_loop, 4),
        ("a try", &a_try, 4),
        ("a try with a finally", &a_finally, 4),
        ("a try with a record", &a_record, 0),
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
    // `sum` has a loop, and stays a call here. `twice` and `more` have none: the top
    // level has those in place, one in the other, and calls `sum` from inside the
    // inner one.
    let _apart = native::LoopsApart::from_here();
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

/// What a body calls from inside of a call in place may stop, and the bytecode may go so deep
/// from there that the machine's records lie elsewhere when that is over. The call in place has
/// ended with it, and the body returns to the bytecode with nobody asked in between.
#[test]
fn a_call_in_place_ends_with_what_it_called_however_deep_that_went() {
    let src = "pull deep(n) {\n  if n == 0 {\n    snuff 0\n  }\n  stick under = deep(n - 1)\n  snuff under + 1\n}\npull sum(n) {\n  roll t = 0\n  for i in 0..3 {\n    t = t + i\n  }\n  snuff t + deep(n)\n}\npull between(n) {\n  snuff sum(n)\n}\nfor i in 0..5 {\n  exhale between(60 * i)\n}\n";
    // The tree-walker needs a deep stack for 240 calls inside one another.
    let deep = std::thread::Builder::new().stack_size(256 << 20);
    let run = deep.spawn(move || {
        // Its loop would have `sum` in place as well.
        let _apart = native::LoopsApart::from_here();
        let want = walked(src, 0).0;
        assert_eq!(want, "3\n63\n123\n183\n243\n");
        let first = script_program(src);
        let _ = run_script(&mut interp(), &first);
        let sum = func_named(&first, "sum");
        // The top level is entered at each instruction up to its call, and `sum` at its first one
        // alone: the bytecode has what is behind that.
        let code = first.funcs.get(0).expect("it ran").code.iter().flatten();
        let call = code.clone().find(|d| d.op == Op::CALLF).expect("a call").pc;
        let up_to: Vec<u32> = code.map(|d| d.pc).filter(|pc| *pc <= call).collect();
        for place in [Place::Inside(None), Place::Inside(Some(3))] {
            let p = script_program(src);
            super::super::stack_starts_here(256 << 20);
            p.attach_test_bodies_resuming(&[(0, &up_to), (sum, &[0])]);
            let (buf, mut i) = (Buf::default(), interp());
            i.out = Box::new(buf.clone());
            let style: Style = ("inside, and left", Turn::One, false, None, place);
            let (end, (calls, _)) = counted(|| in_style(style, || run_script(&mut i, &p)));
            assert!(end.is_ok(), "{:?}", end.err().map(|e| e.message));
            assert_eq!(buf.text(), want, "{place:?}: {calls:?}");
            // The VM makes the first call of `sum`.
            let left = usize::from(matches!(place, Place::Inside(Some(_))));
            assert_eq!(calls[left], 4, "{place:?}: {calls:?}");
        }
    });
    run.expect("a thread").join().expect("it ends");
}

/// A body calls `g` from inside of a call in place, and `g` stops: the bytecode ends it. For that
/// each call in place got a frame, with the closure it runs, and both go when `g` is over. So
/// there are no more of them after a thousand calls than after two. What a closure captured
/// would be kept with it. (A function that comes as a value has one there as well. The tests'
/// bodies call nothing from inside of those, and cig-compile's corpus has a script that does.)
#[test]
fn a_call_in_place_leaves_no_closure_behind() {
    // `g` has a loop, and stays a call here.
    let _apart = native::LoopsApart::from_here();
    let g = "pull g(x) {\n  roll t = 0\n  for i in 0..3 {\n    t += i\n  }\n  snuff t + x\n}\n";
    let walk = "pull work(xs, k) {\n  snuff xs.map(pack(x) => g(x) + k).len()\n}\nexhale work((0..N).map(pack(i) => i), 2)\n";
    let raises = "pull work(xs, k) {\n  roll t = 0\n  for x in xs {\n    try {\n      t += [x].map(pack(x) => g(null) + k).len()\n    } ashtray e {\n      t += 1\n    }\n  }\n  snuff t\n}\nexhale work((0..N).map(pack(i) => i), 2)\n";
    let left: Style = (
        "inside, and left",
        Turn::One,
        false,
        None,
        Place::Inside(Some(3)),
    );
    for (what, src) in [("a walk", walk), ("an error", raises)] {
        let heights = |n: u64| {
            let src = format!("{g}{}", src.replace('N', &n.to_string()));
            native::CLOSURES.set(0);
            native::HIGHEST.set(0);
            let (_, (calls, _)) = called(&src, left);
            // The VM makes the first call of `g`.
            assert!(calls[1] >= n - 1, "{what}, {n}: {calls:?}");
            (native::CLOSURES.get(), native::HIGHEST.get())
        };
        assert_eq!(heights(1000), heights(2), "{what}");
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

/// Machine code runs on registers and records that stay where they are. A machine that the
/// system has no such memory for runs the bytecode, and comes to the same.
#[test]
fn a_machine_whose_registers_can_not_stay_runs_the_bytecode() {
    let ran = |has_no_room: bool| {
        let (p, mut i) = (incs(50), interp());
        super::super::ROOM_FOR.set(if has_no_room { 0 } else { usize::MAX });
        let (end, (calls, _)) = counted(|| in_style(PLAIN, || run(&mut i, &p)));
        super::super::ROOM_FOR.set(usize::MAX);
        let stayed = i.vm_regs.iter().any(|kept| kept.stack.stay());
        let why = p.native_unloaded().map(|why| why.to_string());
        (end.expect("ran").repr(), i.steps(), calls, stayed, why)
    };
    let (with, without) = (ran(false), ran(true));
    assert_eq!((&with.0, with.1), (&without.0, without.1));
    assert!(with.2[0] >= 48 && with.3 && with.4.is_none(), "{with:?}");
    assert_eq!((without.2, without.3), ([0; 3], false));
    let why = "the system has no 171 MiB of addresses for the registers that native code runs on";
    assert_eq!(without.4.as_deref(), Some(why));
}

/// A machine that runs a function for a builtin opens little at first, since there may be
/// thousands of those, one in the other. What isn't enough doubles, with the records, until
/// there's a place for each call that can nest.
#[test]
fn a_machine_inside_another_opens_little_and_then_twice_as_much() {
    let (p, mut i) = (incs(1), interp());
    let place = layout::REGISTERS as usize;
    let most_of_all = crate::interp::MAX_CALL_DEPTH;
    // There's a stack for as many bodies. (None runs.)
    super::super::stack_starts_here(256 << 20);
    for (outside, first) in [
        (0, super::super::AT_FIRST),
        (7, super::super::AT_FIRST_INSIDE),
    ] {
        i.set_depth(outside, 0);
        i.vm_regs.clear();
        let mut m = super::super::Machine::<super::super::Bodied>::start(&mut i, false);
        let calls = |m: &mut super::super::Machine<'_, super::super::Bodied>| {
            let most = m.room_for_calls(&p, 0).expect("there is room");
            let (_, end) = m.frames.room(0, most.records);
            (
                m.stack.capacity() / place,
                (end as usize - m.frames.as_slice().as_ptr() as usize) / layout::FRAME_SIZE,
            )
        };
        let (mut open, records) = calls(&mut m);
        assert_eq!((open, records), (first, first - 1), "{outside} outside");
        // As many calls are nested as there are places for, each with few registers.
        let mut steps = 0;
        while m.frames.as_slice().len() < most_of_all {
            m.frames.push(Frame::new(0, 0, 0, 0, 0, 0));
            let (now, records) = calls(&mut m);
            let there = m.frames.as_slice().len();
            assert!(now == open || now >= 2 * open, "{open} and then {now}");
            assert!(
                records > there || there == most_of_all,
                "{records} at {there}"
            );
            steps += usize::from(now != open);
            open = now;
        }
        assert!((most_of_all..3 * most_of_all).contains(&open), "{open}");
        assert!(steps <= 9, "{steps} steps to {open} places");
        m.frames.clear();
    }
    i.set_depth(0, 0);
    super::super::stack_starts_here(2 << 20);
}

/// Where the room is smaller than what a script may have, machine code makes as many calls as
/// it has places for, and the VM the others. Where there's no room for those either it's an
/// error like that of any value for which there's no memory, and a script can catch it.
#[test]
fn a_room_that_is_full_is_an_error_that_a_script_can_catch() {
    let src = "pull deep(n) {\n  if n == 0 { snuff 0 }\n  snuff 1 + deep(n - 1)\n}\n\
               try { exhale deep(2000) } ashtray e { exhale e.message }\n";
    let ran = |places: usize| {
        super::super::ROOM_FOR.set(places * layout::REGISTERS as usize);
        let (said, (calls, _)) = called(src, PLAIN);
        super::super::ROOM_FOR.set(usize::MAX);
        (said, calls[0])
    };
    // Fewer places than calls, and room enough for the registers that they have.
    for places in [3000, 80] {
        let (said, calls) = ran(places);
        assert_eq!(said, "2000\n", "{places} places");
        assert!(calls > 0, "{places} places");
    }
    // And no room for those.
    let (said, _) = ran(2);
    let why = "the VM's registers would need more than there is memory for\n";
    assert_eq!(said, why);
}

/// What a call is made with is written to its place before the call can be refused. So behind the
/// last call that machine code may make there is a place for one more. And the first register
/// behind the ones that a body takes is the VM's too: a function that's called by its value lies
/// there.
#[test]
fn behind_the_last_call_there_is_room_for_what_the_next_is_made_with() {
    // Fewer than bodies fit on the machine's own stack.
    const PLACES: usize = 8;
    let (p, mut i) = (incs(1), interp());
    let place = layout::REGISTERS as usize;
    super::super::ROOM_FOR.set(PLACES * place);
    let mut m = super::super::Machine::<super::super::Bodied>::start(&mut i, false);
    let mut calls_from = |end: usize| {
        let most = m.room_for_calls(&p, end)?;
        assert!(m.stack.len() > end, "{end}");
        Some(most.records - m.frames.len())
    };
    for (end, calls) in [
        (0, Some(PLACES - 1)),
        (1, Some(PLACES - 2)),
        (place, Some(PLACES - 2)),
        ((PLACES - 2) * place, Some(1)),
        ((PLACES - 1) * place, Some(0)),
        ((PLACES - 1) * place + 1, None),
    ] {
        assert_eq!(calls_from(end), calls, "{end}");
    }
    super::super::ROOM_FOR.set(usize::MAX);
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

/// What `src` prints on the VM where the functions `with` names have a body and
/// no other has: how many calls the VM's loop had a body run (that returned,
/// that stopped before, that there was no room for), and how many times it
/// entered one on a frame.
fn by_the_loop(src: &str, with: &[&str], style: Style) -> (String, [u64; 3], u64) {
    let first = script_program(src);
    let _ = run_script(&mut interp(), &first);
    let with: Vec<usize> = with.iter().map(|name| func_named(&first, name)).collect();
    let p = script_program(src);
    super::super::stack_starts_here(2 << 20);
    p.attach_test_bodies_to(&with);
    let buf = Buf::default();
    let mut i = interp();
    i.out = Box::new(buf.clone());
    let before = (native::BY_THE_LOOP.get(), native::ENTERED.get());
    let end = in_style(style, || run_script(&mut i, &p));
    assert!(end.is_ok(), "{:?}", end.err().map(|e| e.message));
    assert_eq!((i.loop_depth, i.call_depth_for_tests()), (0, 0));
    let after = native::BY_THE_LOOP.get();
    let calls = std::array::from_fn(|n| after[n] - before.0[n]);
    (buf.text(), calls, native::ENTERED.get() - before.1)
}

/// Each way a function of this program is called: by index, through a value, a
/// closure's too, from a map with arguments and without, and from a caller whose
/// variables closures share.
const EVERY_CALL: &str = "pull leaf(x) {\n  snuff x + 1\n}\npull one() { snuff 1 }\npull make(by) {\n  pull adds(x) { snuff x + by }\n  snuff adds\n}\nstick o = {leaf: leaf, one: one}\npull work(n) {\n  stick f = leaf\n  stick g = make(10)\n  roll t = n\n  for i in 0..10 {\n    t = leaf(t)\n    t = f(t) + g(t)\n    t = o.leaf(t) + o.one()\n  }\n  snuff t\n}\npull shares(n) {\n  roll t = n\n  pull see() { snuff t }\n  for i in 0..10 {\n    t = leaf(t)\n  }\n  snuff see()\n}\nexhale work(1), work(2), shares(1)\n";

/// The VM's loop has a body run a call as machine code has one: there is no
/// frame for it, the result is where the call wants it, and what a call does
/// that didn't come to its return goes on from there.
#[test]
fn the_loop_calls_a_body_with_no_frame() {
    let want = walked(EVERY_CALL, 0).0;
    script_agrees_under_bodies(EVERY_CALL, 0);
    let with = ["leaf", "one", "adds"];
    let calls = 2 * 50 + 10;
    for (style, stops) in [
        (CALLED[0], false),
        (CALLED[1], false),
        (CALLED[2], true),
        (CALLED[3], true),
    ] {
        let (printed, [returned, stopped, refused], entered) =
            by_the_loop(EVERY_CALL, &with, style);
        assert_eq!(printed, want, "{}", style.0);
        assert_eq!(refused, 0, "{}", style.0);
        // The first call of each is made with a frame, on which its body is
        // entered, and that opens its row.
        assert!(
            returned + stopped >= calls - 6,
            "{}: {returned} {stopped}",
            style.0
        );
        if !stops {
            assert_eq!(stopped, 0, "{}", style.0);
            assert!((3..=9).contains(&entered), "{}: {entered}", style.0);
        }
        // Every one of them that stops does so at once. The instruction it stopped
        // at is the bytecode's to run, and the body is entered behind it: once,
        // and twice for `adds`, which has an instruction more. The first call of
        // each is entered at its start as well.
        if style.0 == CALLED[2].0 {
            assert_eq!(returned, 0, "{}", style.0);
            assert_eq!((stopped, entered), (110 - 3, 110 + 20 + 3));
        }
    }
    // With bodies that make no call so, no row is open.
    let one = ("", Turn::One, false, None, Place::Never);
    assert_eq!(by_the_loop(EVERY_CALL, &with, one).1, [0; 3]);
}

/// A body begins on registers that have nothing, whatever the VM ran there before. Of the
/// functions that have no body, `full` has more registers than the one that calls it, and
/// leaves a list in each. `wide` calls first, down to a body that runs below its registers,
/// and fills them after that. `deep` lies where both of them lay: a body of these tests
/// looks at each of its registers.
#[test]
fn a_body_finds_nothing_of_what_the_vm_ran_before() {
    let names = ["a", "b", "c", "d", "e", "f", "g", "h", "k", "l", "m", "o"];
    let each = |of: &dyn Fn(&str) -> String| names.map(of).concat();
    let lists = each(&|name| format!("  roll {name} = [i]\n"));
    let numbers = each(&|name| format!("  roll {name} = i\n"));
    let src = format!(
        "pull deep(i) {{\n{numbers}  snuff i + o\n}}\n\
         pull full(i) {{\n{lists}  snuff len(a) + len(o)\n}}\n\
         pull behind_full(i) {{\n  roll t = full(i)\n  t = t + deep(i)\n  snuff t\n}}\n\
         pull low(i) {{\n  snuff deep(i)\n}}\n\
         pull wide(i) {{\n  roll t = low(i)\n{lists}  snuff t + len(a) + len(o)\n}}\n\
         pull behind_wide(i) {{\n  roll t = wide(i)\n  t = t + deep(i)\n  snuff t\n}}\n\
         roll s = 0\n\
         for i in 0..5 {{\n  s = s + behind_full(i)\n  s = s + behind_wide(i)\n}}\n\
         exhale s\n"
    );
    let want = walked(&src, 0).0;
    for style in CALLED {
        let (printed, calls, _) = by_the_loop(&src, &["deep"], style);
        assert_eq!(printed, want, "{}", style.0);
        assert!(calls[0] + calls[1] > 10, "{}: {calls:?}", style.0);
    }
}

/// What a function leaves that a body has in place lies above the registers of the function
/// that called it. The runtime lets go of it before it carries out a call for that body:
/// whoever is called may be a body, or call one, whose registers lie there. A body of these
/// tests looks at each of its registers when another one calls it.
#[test]
fn a_call_that_the_runtime_carries_finds_nothing_of_one_in_place() {
    let each = |value: &str| {
        (0..20)
            .map(|n| format!("  roll v{n} = {value}\n"))
            .collect()
    };
    let (lists, numbers): (String, String) = (each("[i]"), each("i"));
    // The top level has `outer` in place, and `keeps` in that. `shares` is the runtime's to
    // call: a function inside it writes its variable. The body of `goes_on` has `between` in
    // place, and calls `deep` from there by itself, since that has a loop and stays a call.
    let _apart = native::LoopsApart::from_here();
    let src = format!(
        "pull keeps(i) {{\n{lists}  snuff len(v0) + len(v19)\n}}\n\
         pull deep(i) {{\n{numbers}  for j in 0..2 {{ v19 = v19 + j }}\n  snuff i + v19\n}}\n\
         pull between(i) {{\n  snuff deep(i)\n}}\n\
         pull goes_on(i) {{\n  snuff between(i)\n}}\n\
         pull shares(i) {{\n  roll n = i\n  pull more() {{ n = n + 1 }}\n  more()\n  snuff goes_on(n)\n}}\n\
         pull outer(i) {{\n  stick a = keeps(i)\n  snuff a + shares(i)\n}}\n\
         roll s = 0\n\
         for i in 0..5 {{\n  s = s + outer(i)\n}}\n\
         exhale s\n"
    );
    for style in [CALLED[6], CALLED[7]] {
        let before = native::PLACED.get().0;
        let (printed, (calls, _)) = called(&src, style);
        assert_eq!(printed, "45\n", "{}", style.0);
        let placed = native::PLACED.get().0 - before;
        assert!(
            placed >= 10 && calls[0] >= 3,
            "{}: {placed}, {calls:?}",
            style.0
        );
    }
    assert_eq!(script_agrees_under_bodies(&src, 0), "45\n");
}

/// A builtin that is called through a value copies what it is given and leaves it in its
/// registers. The runtime lets go of that before a body goes on, as of whatever a function
/// of the script left there: the bodies of these tests look at each register behind a call.
#[test]
fn a_builtin_that_is_called_as_a_value_leaves_nothing_behind() {
    let src = "pull by(f, x) {\n  snuff f(x)\n}\npull work(n) {\n  stick size = len\n  stick all = [len, str]\n  roll t = 0\n  for i in 0..n {\n    t = t + size([i, i])\n    t = t + by(len, [i, i, i])\n    t = t + len(all[1]([i]))\n    t = t + size(\"ab\")\n    t = t + by(size, {a: i})\n  }\n  snuff t\n}\nexhale work(4)\n";
    assert_eq!(script_agrees_under_bodies(src, 0), "44\n");
    for budget in 1..60 {
        script_agrees_under_bodies(src, budget);
    }
}

/// What `m` gives where its function 1 has a body and no other has, and how
/// many calls the VM's loop had that body run to its return.
fn module_by_the_loop(m: &Module) -> (String, u64) {
    let p = program(m);
    super::super::stack_starts_here(2 << 20);
    p.attach_test_bodies_to(&[1]);
    let before = native::BY_THE_LOOP.get()[0];
    let gave = in_style(PLAIN, || run(&mut interp(), &p));
    let gave = gave.unwrap_or_else(|e| panic!("{} {}", e.code, e.message));
    (gave.repr(), native::BY_THE_LOOP.get()[0] - before)
}

/// `plus(x)`, which gives `x + 1`.
fn plus() -> BcFunction {
    let mut f = child_fn("plus", 1, 2, vec![abc(Op::ADDK, 1, 0, 0), ret(1)]);
    f.constants = vec![Constant::Int(1)];
    with_rows(f)
}

/// The registers of a call may carry cells that an earlier block left there. The
/// arguments are what is in the cells, and what lies in the registers under them
/// is something older. A result that belongs into a cell is the VM's to put there.
#[test]
fn a_call_by_the_loop_takes_its_arguments_out_of_their_cells() {
    let int = |r: u8, n: i16| Instr::asbx(Op::LOADINT, r, n);
    let mut f = main_fn(
        3,
        vec![
            int(2, 1),
            abc(Op::CALLF, 1, 1, 0), // the VM makes the first, and opens the row
            int(2, 2),
            abc(Op::CALLF, 1, 1, 0), // the loop: 3
            abc(Op::MOV, 0, 1, 0),
            int(2, 6),
            abc(Op::CELLNEW, 2, 0, 0),
            int(2, 7),               // into the cell: the register has 6 under it
            abc(Op::CALLF, 1, 1, 0), // the loop: 8, and not 7
            abc(Op::ADD, 0, 0, 1),
            abc(Op::CELLNEW, 1, 0, 0),
            int(2, 9),
            abc(Op::CALLF, 1, 1, 0), // the VM, into a cell: 10
            abc(Op::ADD, 0, 0, 1),
            ret(0),
        ],
    );
    f.callees = vec![1];
    f.children = vec![plus()];
    let m = module(f);
    assert_eq!(ok(&m), "21");
    assert_eq!(module_by_the_loop(&m), ("21".to_string(), 2));
}

/// A call that gives more registers than one leaves nothing in the others. The
/// lowering writes no such call, and the verifier takes one.
#[test]
fn a_call_that_gives_more_than_its_result_is_the_vms() {
    let mut f = main_fn(
        3,
        vec![
            Instr::abx(Op::CLOSURE, 1, 0),
            Instr::asbx(Op::LOADINT, 2, 1),
            abc(Op::CALL, 1, 1, 0),
            Instr::abx(Op::CLOSURE, 1, 0),
            Instr::asbx(Op::LOADINT, 2, 3),
            abc(Op::CALL, 1, 1, 0),
            Instr::abx(Op::CLOSURE, 1, 0),
            Instr::asbx(Op::LOADINT, 2, 5),
            abc(Op::CALL, 1, 1, 1),
            abc(Op::NEWLIST, 0, 2, 0),
            abc(Op::APPENDLIST, 0, 1, 0),
            abc(Op::APPENDLIST, 0, 2, 0),
            ret(0),
        ],
    );
    f.children = vec![plus()];
    let m = module(f);
    assert_eq!(ok(&m), "[6, null]");
    assert_eq!(module_by_the_loop(&m), ("[6, null]".to_string(), 1));
}

/// Behind a call that it had a body run the loop goes on, but where the caller's
/// own body opens: that is entered there, and not at its next way in.
#[test]
fn the_loop_gives_way_to_the_callers_body_behind_a_call() {
    let src = "pull leaf(x) { snuff x + 1 }\npull work(n) {\n  roll t = n\n  for i in 0..10 {\n    t = leaf(t)\n  }\n  snuff t\n}\nexhale work(1), work(2)\n";
    let first = script_program(src);
    let _ = run_script(&mut interp(), &first);
    let (leaf, work) = (func_named(&first, "leaf"), func_named(&first, "work"));
    let code = &first.funcs.get(work).expect("it ran").code;
    let mut calls = code.iter().flatten().filter(|d| d.op == Op::CALLF);
    let behind = calls.next().expect("the call").pc + 1;
    let p = script_program(src);
    super::super::stack_starts_here(2 << 20);
    p.attach_test_bodies_resuming(&[(leaf, &[0]), (work, &[behind])]);
    let buf = Buf::default();
    let mut i = interp();
    i.out = Box::new(buf.clone());
    let before = (native::BY_THE_LOOP.get()[0], native::ENTERED.get());
    let end = in_style(PLAIN, || run_script(&mut i, &p));
    assert!(end.is_ok(), "{:?}", end.err().map(|e| e.message));
    assert_eq!(buf.text(), "11 12\n");
    let calls = native::BY_THE_LOOP.get()[0] - before.0;
    let entered = native::ENTERED.get() - before.1;
    // The VM makes the first call with a frame, on which the body of `leaf` is
    // entered. That of `work` is behind each of the twenty.
    assert_eq!((calls, entered), (19, 1 + 20));
}

/// A function begins in no loop, whoever calls it and wherever it stops. One with
/// no `steps` of its own says nothing of that itself.
#[test]
fn a_function_that_the_loop_calls_begins_in_no_loop() {
    let mut goes = child_fn("goes", 0, 2, vec![abc(Op::CALLF, 1, 0, 0), ret(1)]);
    goes.callees = vec![2];
    let counts = vec![
        Instr::abx(Op::STEPS, 0, 1),
        abc(Op::LOADNULL, 0, 0, 0),
        ret(0),
    ];
    let mut f = main_fn(
        2,
        vec![
            abc(Op::CALLF, 0, 0, 0),
            abc(Op::CALLF, 0, 0, 0),
            abc(Op::CALLF, 0, 0, 0),
            ret(0),
        ],
    );
    f.callees = vec![1];
    f.children = vec![with_rows(goes), with_rows(child_fn("counts", 0, 1, counts))];
    let m = module(f);
    for (budget, style) in [(1, CALLED[2]), (2, CALLED[2]), (2, CALLED[0])] {
        let p = program(&m);
        super::super::stack_starts_here(2 << 20);
        p.attach_test_bodies_to(&[1]);
        let said = in_style(style, || left_by(&mut interp(), &p, budget)).0;
        let want = format!("the script needs more than {budget} steps");
        assert!(said.contains(&want), "{budget}, {}: {said}", style.0);
    }
}

/// A value is called with as many arguments as its function takes, or the VM says
/// what is wrong.
#[test]
fn the_loop_calls_no_body_with_another_number_of_arguments() {
    let src = "pull leaf(x) { snuff x + 1 }\npull right(n) {\n  stick f = leaf\n  snuff f(n) + f(n)\n}\npull more(n) {\n  stick f = leaf\n  snuff f(n, n)\n}\npull none() {\n  stick f = leaf\n  snuff f()\n}\nexhale right(1), right(2)\nfor i in 0..2 {\n  try { exhale more(i) } ashtray e { exhale e.message, e.line }\n  try { exhale none() } ashtray e { exhale e.message, e.line }\n}\n";
    let want = script_agrees_under_bodies(src, 0);
    assert!(
        want.contains("expects 1 argument, got 2") && want.contains("got 0"),
        "{want}"
    );
    let (printed, [returned, ..], _) = by_the_loop(src, &["leaf"], PLAIN);
    assert_eq!((printed, returned), (want, 3));
}

/// A call the depth has no room for is the VM's to refuse, with its own error at
/// its own place, and one the registers have no room for is made once there is.
#[test]
fn the_loop_makes_the_call_a_body_has_no_room_for() {
    let src = "pull leaf(x) { snuff x + 1 }\npull down(n) {\n  stick m = leaf(n)\n  if n == 0 { snuff m }\n  snuff down(n - 1) + m\n}\nexhale leaf(1), down(180)\ntry { down(5000) } ashtray e { exhale e.message, e.line }\nexhale leaf(2)\n";
    // The tree-walker needs a deep stack for as many calls as may nest.
    let deep = std::thread::Builder::new().stack_size(256 << 20);
    let run = deep.spawn(move || {
        let want = walked(src, 0).0;
        let (printed, [returned, _, refused], _) = by_the_loop(src, &["leaf"], CALLED[0]);
        assert_eq!(printed, want);
        assert!(returned > 180 && refused > 0, "{returned} {refused}");
    });
    run.expect("a thread").join().expect("it ends");
}

/// An error in such a call is offered to the tries around it and says where it
/// was raised, and a budget ends where it does with no body.
#[test]
fn a_call_by_the_loop_ends_as_any_other_does() {
    let src = "pull half(x) {\n  snuff 10 / x\n}\npull work(n) {\n  roll t = 0\n  for i in 0..n {\n    try { t = t + half(i % 3) } ashtray e { t = t + e.line * 100 }\n  }\n  snuff t\n}\nexhale work(9)\nexhale half(0)\n";
    let want = walked(src, 0);
    assert!(want.1.contains("division by zero"), "{}", want.1);
    for budget in 0..90 {
        let want = walked(src, budget);
        for style in styles() {
            let p = script_program(src);
            super::super::stack_starts_here(2 << 20);
            p.attach_test_bodies_to(&[1]);
            let buf = Buf::default();
            let mut i = interp();
            i.set_max_steps(budget);
            i.out = Box::new(buf.clone());
            let end = in_style(style, || run_script(&mut i, &p)).err();
            let got = (buf.text(), ending(end, i.exit_requested));
            assert_eq!(got, want, "{} steps, {}", budget, style.0);
            assert_eq!((i.loop_depth, i.call_depth_for_tests()), (0, 0));
        }
    }
}
