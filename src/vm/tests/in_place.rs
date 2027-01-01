// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Calls a body has in place ([`cig_native::Placed`]): the frame its host
//! makes for one where somebody has to see it, and what is left when the frame
//! is gone. Every comparison of these tests runs so too ([`PLACED`]); here it
//! is said which calls were in place and where a body stopped inside one, and
//! that the tables say which can be.

use super::super::native;
use super::*;
use cig_native::Placed;

/// What `src` prints with the tests' bodies in `style`, how many calls they
/// had in place, and in how many of those they stopped inside.
fn placed(src: &str, style: Style) -> (String, (u64, u64)) {
    placed_by(&script_program(src), style)
}

fn placed_by(p: &Rc<Program>, style: Style) -> (String, (u64, u64)) {
    super::super::stack_starts_here(2 << 20);
    p.attach_test_bodies_for_every_pc();
    let buf = Buf::default();
    let mut i = interp();
    i.out = Box::new(buf.clone());
    let before = native::PLACED.get();
    let end = in_style(style, || run_script(&mut i, p));
    assert!(end.is_ok(), "{:?}", end.err().map(|e| e.message));
    let after = native::PLACED.get();
    (buf.text(), (after.0 - before.0, after.1 - before.1))
}

/// Two calls a turn, one of a function that makes a call itself: three in
/// place.
const TWICE: &str = "pull add(x, y) {\n  snuff x + y\n}\npull twice(x) {\n  snuff add(x, x)\n}\nroll t = 0\nfor i in 0..5 {\n  t = twice(t) + add(i, 1)\n}\nexhale t\n";

#[test]
fn a_body_has_its_calls_in_place_and_stops_inside_them_where_it_does() {
    let printed = script_agrees_under_bodies(TWICE, 0);
    assert_eq!(printed, "57\n");
    for style in STYLES {
        assert_eq!(
            placed(TWICE, style),
            (printed.clone(), (0, 0)),
            "{}",
            style.0
        );
    }
    for style in PLACED {
        let (said, (placed, stopped)) = placed(TWICE, style);
        assert_eq!(said, printed, "{}", style.0);
        if style.3.is_some() {
            // A recording is carried on the bytecode while it is open.
            assert!(placed > 0, "{}", style.0);
            continue;
        }
        // Three calls a turn, whoever has the frame around one: where a body
        // stops inside `twice`, the function's own body has `add` in place.
        // What `run` runs as a whole carries the calls that are in it, and a
        // call a body stops at is the bytecode's.
        let calls = match (style.1, style.4) {
            (Turn::Whole, Place::Every) | (_, Place::Stops(3)) => 10,
            _ => 15,
        };
        assert_eq!(placed, calls, "{}", style.0);
        // `add` is a step, the sum and a return, and `twice` a step, two
        // copies, the call and a return.
        let stops = match style.4 {
            Place::Stops(0 | 2) => 15,
            Place::Stops(3) => 5,
            _ => 0,
        };
        assert_eq!(stopped, stops, "{}", style.0);
    }
}

#[test]
fn an_error_inside_a_call_in_place_is_the_frames_it_was_raised_in() {
    // Two calls deep, caught by the function around them, further out, and by
    // nobody; with the budget that ends the run wherever it does.
    let functions = "pull at(xs, i) {\n  snuff xs[i]\n}\npull pair(xs, i) {\n  snuff at(xs, i) + at(xs, i + 1)\n}\npull sum(xs, n) {\n  roll t = 0\n  for i in 0..n {\n    t += pair(xs, i)\n  }\n  snuff t\n}\npull tried(xs, n) {\n  try {\n    snuff pair(xs, n) + sum(xs, n)\n  } ashtray e {\n    exhale e.message\n    snuff -1\n  }\n}\n";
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
    let every = PLACED[0];
    assert_eq!(every.4, Place::Every);
    // `pair` and its two calls of `at` are three, and `sum` is one. `tried` is a call: it
    // has a try. Three, one and three under the first `tried`; three that end in the error
    // under the second; and in the loop one, one and three, and one and twice three that
    // end in it.
    let (_, counts) = placed(&caught, every);
    assert_eq!(counts, (22, 2));
}

#[test]
fn an_instruction_of_a_call_in_place_runs_without_its_frame_or_raises_with_it() {
    // `float` of a text is a builtin's, which `quick` runs, and raises.
    let functions = "pull num(s) {\n  snuff float(s)\n}\npull half(s) {\n  snuff num(s) / 2\n}\n";
    let src = format!(
        "{functions}for s in [\"1\", \"x\", \"3\"] {{\n  try {{\n    exhale half(s)\n  }} ashtray e {{\n    exhale \"${{e.message}} at ${{e.line}}\"\n  }}\n}}\nexhale half(\"4\")\nexhale half(\"y\")\n"
    );
    let printed = script_agrees_under_bodies(&src, 0);
    assert_eq!(printed.lines().count(), 4, "{printed}");
    let of = |style: Style| {
        let (ran, placed) = (native::QUICK_RAN.get(), native::PLACED.get());
        let p = script_program(&src);
        super::super::stack_starts_here(2 << 20);
        p.attach_test_bodies_for_every_pc();
        let end = in_style(style, || run_script(&mut interp(), &p));
        assert!(end.is_err(), "the last line raises");
        let after = native::PLACED.get();
        let placed = (after.0 - placed.0, after.1 - placed.1);
        (native::QUICK_RAN.get() - ran, placed)
    };
    // `half` and `num` five times each. Two of them raise.
    let quick = PLACED[3];
    assert_eq!((quick.1, quick.4), (Turn::Quick, Place::Every));
    let (ran, placed) = of(quick);
    assert_eq!(placed, (10, 2));
    assert!(ran >= 3, "{ran} instructions with no frame");
    assert_eq!(of(PLACED[0]), (0, (10, 2)));
}

/// How many function values a run of `src` made that no frame was made for, and
/// what it printed, with every call in place that can be.
fn made_by_quick(src: &str) -> (String, u64) {
    let quick = PLACED[3];
    assert_eq!((quick.1, quick.4), (Turn::Quick, Place::Every));
    let before = quick_closures();
    let (said, (in_place, _)) = placed(src, quick);
    assert!(in_place >= 5, "{in_place} calls in place");
    (said, quick_closures() - before)
}

#[test]
fn a_function_value_is_made_in_a_call_in_place_from_the_calls_registers() {
    // What it captures is an argument and a value made just before it.
    let makes = "pull adds(by) {\n  stick twice = by * 2\n  snuff pack(x) => x + twice + by\n}\nroll t = 0\nfor i in 0..5 {\n  stick f = adds(i)\n  t = t * 3 + f(1)\n}\nexhale t\n";
    let printed = script_agrees_under_bodies(makes, 0);
    assert_eq!(printed, "295\n");
    // `adds` itself, and one a turn.
    assert_eq!(made_by_quick(makes), (printed, 6));
    for budget in (1..80).step_by(7) {
        script_agrees_under_bodies(makes, budget);
    }
    // What the maker captured itself is its own closure's. The frame on top is
    // the body's, which captured something else at the same number: the frame
    // is made, and the value with it.
    let hands_on = "pull within(z) {\n  pull around(a) {\n    pull more(b) {\n      snuff pack(c) => [a, b, c]\n    }\n    roll all = []\n    for i in 0..5 {\n      stick f = more(i)\n      all.push([z, f(1)])\n    }\n    snuff all\n  }\n  snuff around(7)\n}\nexhale within(9)\n";
    let printed = script_agrees_under_bodies(hands_on, 0);
    assert!(
        printed.starts_with("[[9, [7, 0, 1]], [9, [7, 1, 1]]"),
        "{printed}"
    );
    // `within`, `around` and `more`, and none of `more`'s.
    assert_eq!(made_by_quick(hands_on), (printed, 3));
}

#[test]
fn calls_in_place_nest_as_deep_as_calls_do_and_no_deeper() {
    // `down` has itself in place three deep, and what is below them is
    // carried: every frame is counted, in place or not.
    let every = PLACED[0];
    let m = down_module(30);
    let before = native::PLACED.get().0;
    let p = program(&m);
    super::super::stack_starts_here(2 << 20);
    p.attach_test_bodies_for_every_pc();
    let r = in_style(every, || run(&mut interp(), &p));
    assert_eq!(r.expect("ran").repr(), "30");
    let in_place = native::PLACED.get().0 - before;
    assert_eq!(in_place, 24, "three of every four of the 31 calls");
    // One too many: the error is the one a call raises, where it raises it.
    let m = down_module(5000);
    let deepest = |i: &mut Interp, p: &Rc<Program>| left_by(i, p, 0);
    let want = deepest(&mut interp(), &program(&m));
    assert!(want.0.starts_with("E506"), "{want:?}");
    for style in PLACED {
        let got = std::thread::scope(|s| {
            let deep = std::thread::Builder::new().stack_size(256 << 20);
            let run = deep.spawn_scoped(s, || {
                super::super::stack_starts_here(256 << 20);
                let p = program(&m);
                p.attach_test_bodies_for_every_pc();
                in_style(style, || deepest(&mut interp(), &p))
            });
            run.expect("a thread").join().expect("it ends")
        });
        assert_eq!(got, want, "{}", style.0);
    }
}

#[test]
fn a_function_that_is_not_loaded_is_for_its_first_call_in_place() {
    // A lazy start loads the top level alone.
    let p = opened(&down_module(3));
    assert!(p.funcs.get(1).is_none(), "not loaded yet");
    super::super::stack_starts_here(2 << 20);
    p.attach_test_bodies_for_every_pc();
    let before = native::PLACED.get().0;
    let r = in_style(PLACED[0], || run(&mut interp(), &p));
    assert_eq!(r.expect("ran").repr(), "3");
    assert_eq!(native::PLACED.get().0 - before, 3, "and the fourth a call");
}

#[test]
fn a_frame_that_holds_more_than_registers_is_never_in_place() {
    let loops = "roll t = 0\nfor i in 0..5 {\n  t = t + f(i)\n}\nexhale t\n";
    let of = |f: &str| format!("pull f(x) {{\n{f}}}\n{loops}");
    // The control: a call in each turn.
    let plain = of("  snuff x\n");
    assert_eq!(placed(&plain, PLACED[0]).1 .0, 5);
    // So is one with a try whose errors are found by where they were raised.
    let a_try = of("  try {\n    snuff x\n  } ashtray e {\n    snuff 0\n  }\n");
    let a_finally = of("  try {\n    snuff x\n  } finally {\n    x += 1\n  }\n");
    // A try that the VM keeps a record of, a register a closure shares, an open burn, and a
    // loop's nesting.
    let a_record =
        of("  try {\n    snuff x\n  } finally {\n    x += [1].reduce(pack(a, y) => y, 0)\n  }\n");
    let shared = of("  roll n = x\n  stick g = pack() => n\n  n = n + 1\n  snuff g()\n");
    let a_burn = of("  burn {\n    snuff x\n  }\n");
    for (what, src, others) in [
        ("a try", &a_try, 5),
        ("a try with a finally", &a_finally, 5),
        ("a try with a record", &a_record, 0),
        // `f` isn't, and its own call of `g` is.
        ("a shared register", &shared, 5),
        ("a burn", &a_burn, 0),
    ] {
        script_agrees_under_bodies(src, 0);
        let (_, (made, _)) = placed(src, PLACED[0]);
        assert_eq!(made, others, "{what}: {src}");
    }
    // In how many loops a frame is, its place in the code says.
    let a_loop = of("  roll s = 0\n  for k in 0..x {\n    s += k\n  }\n  snuff s\n");
    script_agrees_under_bodies(&a_loop, 0);
    assert_eq!(placed(&a_loop, PLACED[0]).1 .0, 5);
}

/// A call ends the cells of its caller that lie from its first argument on, and one in
/// place ends none: it is there where there is none to end.
#[test]
fn a_call_in_place_ends_no_cell_of_its_caller() {
    // `t` is shared, and lies below every call.
    let below = "pull f(x) {\n  snuff x + 1\n}\npull g(n) {\n  roll t = 0\n  stick see = pack() => t\n  for i in 0..n {\n    t = f(t) + f(i)\n  }\n  snuff see()\n}\nexhale g(5)\n";
    script_agrees_under_bodies(below, 0);
    let (_, (made, _)) = placed(below, PLACED[0]);
    assert_eq!(made, 11, "two calls a turn, and `g`'s own `see`");
    // `k` is another variable in each turn, with a cell of its own.
    let anew = "pull f(x) {\n  snuff x + 1\n}\npull g(n) {\n  roll t = f(n)\n  for i in 0..n {\n    roll k = i\n    stick see = pack() => k\n    k = k + 1\n    t = t + see()\n  }\n  snuff t\n}\nexhale g(5)\n";
    script_agrees_under_bodies(anew, 0);
}

/// An error in a call in place is offered to that function's own tries first: its frame is
/// made then, its catch reads what the function had, and the caller goes on behind the call.
/// One that goes through its `finally` comes to the caller's.
#[test]
fn a_try_of_a_call_in_place_takes_what_is_raised_in_there() {
    let half = "pull half(x) {\n  if x % 2 == 1 {\n    cough \"odd ${x}\"\n  }\n  snuff x / 2\n}\n";
    let tried = "pull tried(x) {\n  roll y = x * 10\n  try {\n    y = half(x)\n    y += 1\n  } ashtray e {\n    snuff [x, y, e.message]\n  }\n  snuff y\n}\n";
    let through =
        "pull through(xs, i) {\n  try {\n    snuff xs[i]\n  } finally {\n    xs.push(i)\n  }\n}\n";
    let turns = "stick xs = [7]\nfor i in 0..6 {\n  try {\n    exhale tried(i), through(xs, i * 2)\n  } ashtray e {\n    exhale e.message, e.line, xs\n  }\n}\n";
    let src = format!("{half}{tried}{through}{turns}");
    let whole = script_agrees_under_bodies(&src, 0);
    assert_eq!(whole.lines().count(), 6, "{whole}");
    for budget in (1..200).step_by(9) {
        script_agrees_under_bodies(&src, budget);
    }
    let (out, (made, stopped)) = placed(&src, PLACED[0]);
    assert_eq!(out, whole);
    assert!(made >= 12 && stopped >= 6, "{made} {stopped}");
}

/// The pcs of the calls by index of function `f`.
fn callfs(p: &Rc<Program>, f: usize) -> Vec<u32> {
    p.ready(f, Span::default()).expect("loads");
    let code = &p.funcs.get(f).expect("loaded").code;
    let calls = code.iter().flatten().filter(|d| d.op == Op::CALLF);
    calls.map(|d| d.pc).collect()
}

/// Whether the top level of `p` gets a body whose tables say it has `rows` in
/// place: the call each is inside of, its pc, and its function.
fn has_body_with(p: &Rc<Program>, rows: &[(u32, u32, usize)]) -> bool {
    let row = |&(within, pc, func): &(u32, u32, usize)| Placed {
        within,
        pc,
        func: func as u32,
    };
    let rows: Vec<Placed> = rows.iter().map(row).collect();
    p.attach_test_body_with_calls(0, &rows);
    let top = p.funcs.get(0).expect("the top level");
    let place = |rows: &[Placed]| p.calls_in_place(0, rows);
    let native = p.native().expect("native code");
    native.body_of(0, top.lines(), place).is_some()
}

#[test]
fn the_rows_of_the_calls_in_place_say_where_their_registers_are() {
    let p = script_program(TWICE);
    let (add, twice) = (func_named(&p, "add"), func_named(&p, "twice"));
    let (of_top, of_twice) = (callfs(&p, 0), callfs(&p, twice));
    let (&[in_top, other], &[in_twice]) = (&of_top[..], &of_twice[..]) else {
        panic!("{of_top:?} {of_twice:?}");
    };
    // `twice(t)`, the `add` in it, and `add(i, 1)`.
    let rows = [(0, in_top, twice), (1, in_twice, add), (0, other, add)];
    assert!(has_body_with(&p, &rows));
    let top = p.funcs.get(0).expect("the top level");
    let native = p.native().expect("native code");
    let body = native.body_of(0, top.lines(), |_| None);
    let calls = body.and_then(|body| body.calls()).expect("calls in place");
    let function = |f: usize| p.funcs.get(f).expect("loaded");
    let a = |f: usize, pc: u32| function(f).code[pc as usize].expect("a call").a as usize;
    let twice_at = a(0, in_top) + 1;
    let nested_at = twice_at + a(twice, in_twice) + 1;
    let want = [
        (twice, twice_at, 0, in_top),
        (add, nested_at, 1, in_twice),
        (add, a(0, other) + 1, 0, other),
    ];
    let mut reach = 0;
    for (at, (func, first, within, pc)) in (1..).zip(want) {
        let call = calls.call(at).expect("the call");
        assert_eq!((call.func, call.first), (func, first), "call {at}");
        assert_eq!((call.within, call.pc), (within, pc), "call {at}");
        assert_eq!(call.after, pc as usize + 1, "call {at}");
        // What native code reads: where the cells of its function are.
        let cells = p.functions.sites(func);
        assert_eq!(cells, function(func).sites.as_ptr().cast(), "call {at}");
        reach = reach.max(first + function(func).reg_count);
    }
    assert!(calls.call(0).is_none() && calls.call(4).is_none());
    assert_eq!((calls.regs, calls.deep), (reach, 2));
}

#[test]
fn a_body_with_a_call_in_place_that_cannot_be_is_not_used() {
    let p = || script_program(TWICE);
    let (add, twice) = (func_named(&p(), "add"), func_named(&p(), "twice"));
    let (of_top, of_twice) = (callfs(&p(), 0), callfs(&p(), twice));
    let good = [(0, of_top[0], twice), (1, of_twice[0], add)];
    assert!(has_body_with(&p(), &good), "the control");
    let end = p().funcs.get(0).expect("the top level").code.len() as u32;
    let wrong: [&[(u32, u32, usize)]; 7] = [
        // No call is there, and no instruction.
        &[(0, of_top[0] - 1, twice)],
        &[(0, end, twice)],
        // The pc is one of another function.
        &[(0, of_top[0], twice), (1, end + 1, add)],
        // Inside of itself, and of none: the format has neither.
        &[(1, of_top[0], twice)],
        &[(0, of_top[0], twice), (7, of_twice[0], add)],
        // Another function than the instruction names, and none at all.
        &[(0, of_top[0], add)],
        &[(0, of_top[0], 99)],
    ];
    for rows in wrong {
        let p = p();
        assert!(!has_body_with(&p, rows), "{rows:?}");
        let native = p.native().expect("native code");
        let why = p.check_bodies(native).expect_err("the body is not used");
        let why = why.to_string();
        assert!(why.contains("a call it has in place"), "{rows:?}: {why}");
        // The run is the bytecode's.
        let buf = Buf::default();
        let mut i = interp();
        i.out = Box::new(buf.clone());
        assert!(run_script(&mut i, &p).is_ok(), "{rows:?}");
        assert_eq!(buf.text(), "57\n");
    }
    // Another function than the instruction names, which would take the same
    // arguments.
    let src = "pull f(x) {\n  snuff x\n}\npull g(x) {\n  snuff -x\n}\nexhale f(3), g(3)\n";
    for (name, is_used) in [("f", true), ("g", false)] {
        let p = script_program(src);
        let row = (0, callfs(&p, 0)[0], func_named(&p, name));
        assert_eq!(has_body_with(&p, &[row]), is_used, "{name}");
    }
    // An instruction whose operand happens to be the number of a function
    // that can be in place.
    let mut f = main_fn(3, vec![abc(Op::ADD, 2, 0, 1), ret(2)]);
    f.children = vec![child_fn("f", 1, 2, vec![ret(0)])];
    let p = program(&module(f));
    assert!(p.can_be_in_place(1));
    assert!(!has_body_with(&p, &[(0, 0, 1)]));
    // A call that ends a cell of the caller's, and one that ends none.
    for (celled, is_used) in [(1, true), (2, true), (3, false), (4, false)] {
        let call = abc(Op::CALLF, 2, 1, 0);
        let mut f = main_fn(5, vec![abc(Op::CELLNEW, celled, 0, 0), call, ret(2)]);
        f.children = vec![child_fn("f", 1, 2, vec![ret(0)])];
        f.callees = vec![1];
        let p = program(&module(f));
        assert_eq!(has_body_with(&p, &[(0, 1, 1)]), is_used, "R{celled}");
    }
    // And a call of a function whose frame holds more than registers.
    for body in [
        "  try {\n    snuff x\n  } finally {\n    x += [1].map(pack(y) => y)[0]\n  }\n",
        "  roll n = x\n  stick g = pack() => n\n  n = n + 1\n  snuff g()\n",
        "  burn {\n    snuff x\n  }\n",
    ] {
        let p = script_program(&format!("pull f(x) {{\n{body}}}\nexhale f(3)\n"));
        let call = callfs(&p, 0)[0];
        assert!(
            !has_body_with(&p, &[(0, call, func_named(&p, "f"))]),
            "{body}"
        );
    }
}

/// Four functions called in turn at one place: one that captured nothing, one
/// with a value it captured, and two that share a variable.
const IN_TURN: &str = "pull made(k) {\n  roll n = 0\n  snuff [pack(x) => x + 1, pack(x) => x * k, pack(x) {\n    n = n + x\n    snuff n\n  }, pack(x) => n - x]\n}\nstick fs = made(3)\nroll t = 1\nfor i in 0..12 {\n  t = fs[i % 4](t) % 1000\n}\nexhale t, fs[3](0)\n";

#[test]
fn a_call_through_a_value_is_in_place_for_the_function_it_finds() {
    let printed = script_agrees_under_bodies(IN_TURN, 0);
    for style in PLACED {
        let (said, (placed, stopped)) = placed(IN_TURN, style);
        assert_eq!(said, printed, "{}", style.0);
        if style.4 == Place::Every && style.3.is_none() {
            // Three of the four have a row at each call, and thirteen calls
            // are made.
            assert!(placed >= 9, "{}: {placed}", style.0);
        }
        assert!(stopped <= placed, "{}", style.0);
    }
}

#[test]
fn a_row_of_a_call_through_a_value_is_of_a_function_that_takes_its_arguments() {
    let src = "pull one(x) {\n  snuff x + 1\n}\npull two(x, y) {\n  snuff x + y\n}\npull turns(x) {\n  roll t = 0\n  for i in 0..x {\n    t += i\n  }\n  snuff t\n}\nroll f = one\nexhale f(1)\nf = two\n";
    let p = || script_program(src);
    let call = {
        let p = p();
        let code = &p.funcs.get(0).expect("the top level").code;
        let call = code.iter().flatten().find(|d| d.op == Op::CALL);
        call.expect("a call through a value").pc
    };
    let named = |name: &str| func_named(&p(), name);
    assert!(has_body_with(&p(), &[(0, call, named("one"))]));
    // One place can have a row for each of several.
    assert!(has_body_with(
        &p(),
        &[(0, call, named("one")), (0, call, named("one"))]
    ));
    assert!(
        !has_body_with(&p(), &[(0, call, named("two"))]),
        "two arguments"
    );
    assert!(has_body_with(&p(), &[(0, call, named("turns"))]), "a loop");
    assert!(!has_body_with(&p(), &[(0, call, 0)]), "the top level");
    // A call that gives more registers back than the one. The lowering writes
    // none, and a module may have it.
    for (more, is_used) in [(0, true), (1, false)] {
        let code = vec![
            Instr::abx(Op::CLOSURE, 0, 0),
            Instr::asbx(Op::LOADINT, 1, 5),
            abc(Op::CALL, 0, 1, more),
            ret(0),
        ];
        let mut f = main_fn(3, code);
        f.children = vec![child_fn("f", 1, 1, vec![ret(0)])];
        let p = program(&module(f));
        assert_eq!(has_body_with(&p, &[(0, 2, 1)]), is_used, "{more} more");
    }
}

/// A row at a `callm` says that the body has a builtin's walk with a function in it. The builtin
/// is `map` or `filter`, it's given one thing and nothing else, and it calls a function with one
/// argument. Where the function is written in the call it's that one, and else it's one that the
/// argument's register may have.
#[test]
fn a_row_of_a_builtins_call_is_of_a_function_that_it_may_be_given() {
    let rows = |src: &str| {
        let p = script_program(src);
        let top = p.funcs.get(0).expect("the top level");
        let is_a_methods = |d: &&DecodedInstr| matches!(d.op, Op::CALLM | Op::CALLM_L);
        let calls = top.code.iter().flatten().filter(is_a_methods);
        let calls: Vec<u32> = calls.map(|d| d.pc).collect();
        let [call] = calls[..] else {
            panic!("{src}: {calls:?}");
        };
        let count = p.heads.len();
        let of = move |func: usize| (0, call, func);
        let used = (1..count).filter(|func| has_body_with(&script_program(src), &[of(*func)]));
        used.collect::<Vec<usize>>()
    };
    let functions =
        "pull one(x) {\n  snuff x + 1\n}\npull two(x, y) {\n  snuff x\n}\nstick xs = [1, 2]\n";
    let is = |call: &str| rows(&format!("{functions}exhale {call}\n"));
    // The functions are numbered as they are written: `one` is the first. One that is written
    // in the call is the only one that is called there.
    assert_eq!(is("xs.map(pack(x) => x * 2)"), [3]);
    assert_eq!(is("xs.filter(pack(x) => x > 1)"), [3]);
    // With something it captures, which is a register of the function around.
    assert_eq!(
        rows("stick k = 3\nstick xs = [1]\nexhale xs.map(pack(x) => x * k)\n"),
        [1]
    );
    // One with a loop, and one with a `try`: a frame of either is its registers.
    assert_eq!(
        is("xs.map(pack(x) { for i in 0..3 { x += i }; snuff x })"),
        [3]
    );
    assert_eq!(
        is("xs.map(pack(x) { try { snuff 1 / x } ashtray e { snuff 0 } })"),
        [3]
    );
    // A register has any, if it takes one argument.
    assert_eq!(is("xs.map(one)"), [1]);
    assert_eq!(is("xs.filter(two)"), [1]);
    for call in [
        // Another method, and one that takes more.
        "xs.each(pack(x) => x)",
        "xs.any(one)",
        "xs.reduce(pack(a, x) => a + x, 0)",
        // One that takes two arguments, or none.
        "xs.map(pack(x, y) => x)",
        "xs.map(pack() => 1)",
        // Functions whose frames hold more than registers: a burn, and a cell.
        "xs.map(pack(x) { burn unlit { x += 1 }; snuff x })",
        "xs.map(pack(x) { roll y = x; stick add = pack() { y += 1 }; add(); snuff y })",
    ] {
        assert_eq!(is(call), Vec::<usize>::new(), "{call}");
    }
    // It's written there if between the two there are copies of other registers, and nothing
    // else: whatever else there is may bring another function.
    let code = |between: Instr| {
        vec![
            Instr::abc(Op::NEWLIST, 0, 0, 0),
            Instr::abx(Op::CLOSURE, 1, 0),
            between,
            abc(Op::CALLM, 0, 0, 1),
            ret(0),
        ]
    };
    for (between, may_be) in [
        (abc(Op::MOV, 2, 0, 0), &[1][..]),
        (abc(Op::MOV, 1, 0, 0), &[1, 2]),
        (Instr::abc(Op::LOADNULL, 1, 0, 0), &[1, 2]),
        (Instr::abc(Op::LOADNULL, 2, 0, 0), &[1, 2]),
        // The last one that is made is the one that is handed on.
        (Instr::abx(Op::CLOSURE, 1, 1), &[2]),
    ] {
        let mut f = main_fn(3, code(between));
        f.constants = vec![Constant::Str("map".into())];
        f.children = vec![
            child_fn("f", 1, 1, vec![ret(0)]),
            child_fn("g", 1, 1, vec![ret(0)]),
        ];
        let p = || program(&module(f.clone()));
        let used = [1, 2]
            .into_iter()
            .filter(|func| has_body_with(&p(), &[(0, 3, *func)]));
        assert_eq!(used.collect::<Vec<_>>(), may_be, "{between:?}");
    }
}

#[test]
fn a_body_is_entered_where_its_calls_in_place_may_nest_and_not_one_deeper() {
    // `down` has itself in place three deep, and the fourth is a call: so a
    // body is entered every four calls, and `around` calls in front of the
    // first have the last of them entered with one call left, two, three or
    // four. Where three more may not nest the bytecode has the function, and
    // the run ends at the limit as it does with no body.
    let limit = crate::interp::MAX_CALL_DEPTH;
    for around in 0..4 {
        for n in [limit - around - 1, limit - around] {
            let m = down_module(n as i16);
            let deepest = |p: &Rc<Program>| {
                let mut i = interp();
                for _ in 0..around {
                    assert!(i.try_enter_call());
                }
                let out = match run(&mut i, p) {
                    Ok(v) => format!("ok {}", v.repr()),
                    Err(e) => format!("{} at {:?}:{:?}", e.code, e.line, e.col),
                };
                (out, i.steps(), i.call_depth_for_tests())
            };
            let want = deepest(&program(&m));
            assert_eq!(want.0.starts_with("E506"), n == limit - around);
            assert_eq!(want.2, around);
            let (got, placed) = std::thread::scope(|s| {
                let deep = std::thread::Builder::new().stack_size(256 << 20);
                let run = deep.spawn_scoped(s, || {
                    super::super::stack_starts_here(256 << 20);
                    let p = program(&m);
                    p.attach_test_bodies_for_every_pc();
                    let before = native::PLACED.get().0;
                    let left = in_style(PLACED[0], || deepest(&p));
                    (left, native::PLACED.get().0 - before)
                });
                run.expect("a thread").join().expect("it ends")
            });
            assert_eq!(got, want, "{n} deep, {around} around it");
            assert!(placed > 2900, "{placed} calls in place");
        }
    }
}

#[test]
fn the_registers_of_a_call_in_place_are_there_however_many_they_are() {
    // `wide(x)` writes its last register, and gives what it finds there: past
    // the registers a machine keeps ready in front of a frame.
    let last = 900u32;
    let wide = |op: Op, a: u32, b: u32| {
        let high = |v: u32| (v >> 8) as u8;
        let low = |v: u32| v as u8;
        [
            wide_prefix(high(a), u16::from(high(b))),
            abc(op, low(a), low(b), 0),
        ]
    };
    let mut code = wide(Op::MOV, last, 0).to_vec();
    code.extend(wide(Op::MOV, 1, last));
    code.push(ret(1));
    let mut f = main_fn(
        3,
        vec![
            Instr::asbx(Op::LOADINT, 1, 7),
            abc(Op::CALLF, 0, 1, 0),
            ret(0),
        ],
    );
    f.callees = vec![1];
    f.children = vec![child_fn("wide", 1, last + 1, code)];
    let m = module(f);
    for style in PLACED
        .iter()
        .filter(|style| style.4 == Place::Every && style.3.is_none())
    {
        let p = program_with_test_bodies(&m);
        let before = native::PLACED.get().0;
        // A machine made for one call has no registers ready beside its own.
        let r = in_style(*style, || {
            super::super::run_frame(&mut interp(), &p, 0, None, vec![], false)
        });
        assert_eq!(r.expect("ran").repr(), "7", "{}", style.0);
        assert_eq!(native::PLACED.get().0 - before, 1, "{}", style.0);
    }
}

#[test]
fn a_leave_inside_a_call_in_place_is_kept_as_the_functions_it_was_in() {
    // The top level alone has a body, and leaves on a guess at the second
    // instruction of each call it has in place: `add`'s return.
    let src = "pull add(x, y) {\n  snuff x + y\n}\nroll t = 0\nfor i in 0..100 {\n  t = add(t, i)\n}\nexhale t\n";
    let p = script_program(src);
    super::super::stack_starts_here(2 << 20);
    p.attach_test_bodies_to(&[0]);
    native::ONE_AT_A_TIME.set(true);
    native::PLACING.set(Some(Placing {
        calling: None,
        stops_after: Some(1),
        on_a_guess: true,
        program: None,
    }));
    let end = run_script(&mut interp(), &p);
    native::PLACING.set(None);
    native::ONE_AT_A_TIME.set(false);
    assert!(end.is_ok());
    let add = func_named(&p, "add");
    assert_eq!(
        marks(&p),
        [(0, vec![], vec![]), (add, vec![], vec![(1, 100)])]
    );
}

#[test]
fn a_guess_missed_inside_a_call_in_place_is_in_the_functions_record() {
    // `add(a, b)` at pc 2 of the top level, which is its body's one resume
    // point: the body has the call in place and runs each instruction of
    // `add` as a guess that failed.
    let add = vec![abc(Op::ADD, 2, 0, 1), ret(2)];
    let mut f = main_fn(
        5,
        vec![
            abc(Op::MOV, 3, 0, 0),
            abc(Op::MOV, 4, 1, 0),
            abc(Op::CALLF, 2, 2, 0),
            ret(2),
        ],
    );
    f.arity = 2;
    f.callees = vec![1];
    f.children = vec![child_fn("add", 2, 3, add)];
    let p = program_resuming_at(&module(f), 0, &[2]);
    let again = PLACED[2];
    assert_eq!((again.1, again.4), (Turn::Again, Place::Every));
    let mut i = interp();
    let call = |i: &mut Interp, a: Value| {
        let before = native::PLACED.get();
        let args = vec![a, Value::Int(2)];
        let r = in_style(again, || {
            super::super::run_frame(i, &p, 0, None, args, true)
        });
        let after = native::PLACED.get();
        assert_eq!((after.0 - before.0, after.1 - before.1), (1, 0));
        r.expect("ran").repr()
    };
    let seen = |f: usize, pc: usize| {
        let of = p.funcs.get(f).expect("loaded");
        of.recorded().map(|record| record.at(pc))
    };
    feedback::record_from_start(&mut i, feedback::WHOLE);
    assert!(feedback::open(&mut i, p.funcs.get(0).expect("the top level"), 0).is_some());
    assert_eq!(call(&mut i, Value::Int(1)), "3");
    let operands = |left| Seen::Operands {
        left,
        right: TagSet::INT,
        lists: Lists::NONE,
    };
    assert_eq!(seen(1, 0), Some(operands(TagSet::INT)));
    assert_eq!(call(&mut i, Value::float(0.5)), "2.5");
    let both = TagSet::INT.join(TagSet::FLOAT);
    assert_eq!(seen(1, 0), Some(operands(both)));
    assert_eq!(
        seen(0, 2),
        Some(Seen::Nothing),
        "no guess at the call failed"
    );
}
