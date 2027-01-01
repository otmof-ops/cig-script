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
    p.attach_test_body_with_calls((0, &[0]), &rows);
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

/// A function that is handed to a call in place needs no value there, and then rows say which registers
/// have it, and from where to where: from behind the instruction that puts it there up to the call.
#[test]
fn a_register_has_a_function_that_nobody_made_up_to_the_call() {
    let src = "pull twice(x, f) {\n  snuff f(f(x))\n}\npull work(n) {\n  snuff twice(n, pack(x) => x + 1)\n}\nexhale work(3)\n";
    let p = script_program(src);
    assert!(run_script(&mut interp(), &p).is_ok());
    let (twice, work) = (func_named(&p, "twice"), func_named(&p, "work"));
    let all = |func: usize, op: Op| -> Vec<DecodedInstr> {
        let code = &p.funcs.get(func).expect("it ran").code;
        let its = code.iter().flatten().filter(|d| d.op == op);
        its.copied().collect()
    };
    let (closure, call) = (all(work, Op::CLOSURE)[0], all(work, Op::CALLF)[0]);
    let adds = p.funcs.get(work).expect("it ran").children[closure.b_u as usize];
    let calls = all(twice, Op::CALL);
    let (first, second) = (calls[0], calls[1]);
    // What puts the function into the register of each call.
    let puts = |to: &DecodedInstr| {
        let its = all(twice, Op::MOV).into_iter();
        let mut its = its.filter(|d| (d.a, d.b_u) == (to.a, 1) && d.pc < to.pc);
        its.next_back().expect("a `mov` of the function")
    };
    let (for_first, for_second) = (puts(&first), puts(&second));
    let row = |within: u32, at: &DecodedInstr, func: usize| {
        let (pc, func) = (at.pc, func as u32);
        Placed { within, pc, func }
    };
    let placed = [
        row(0, &call, twice),
        row(1, &first, adds),
        row(1, &second, adds),
    ];
    let late = |of: u32, at: &DecodedInstr| row(Placed::LATE | of, at, adds);
    let with = |late: &[Placed]| p.calls_in_place(work, &[&placed[..], late].concat());
    let whole = with(&[late(1, &closure), late(2, &for_first), late(3, &for_second)]);
    let whole = whole.expect("they can be in place");
    let has = |within: u32, pc: u32| -> Vec<usize> {
        whole.late(within, pc).map(|it| it.register).collect()
    };
    // Where `work` stands at the `closure` nobody has put it there. At the call it's an argument.
    let (argument, none) = (call.a as usize + 2, Vec::<usize>::new());
    assert_eq!(has(0, closure.pc), none);
    assert_eq!(has(0, call.pc), [argument]);
    // `R(0)` of `twice` is the register behind the one that gets its result.
    for (puts, to) in [(for_first, first), (for_second, second)] {
        let register = call.a as usize + 1 + to.a as usize;
        assert_eq!(has(1, puts.pc), none);
        for pc in puts.pc + 1..=to.pc {
            assert_eq!(has(1, pc), [register], "pc {pc}");
        }
        assert_eq!(has(1, to.pc + 1), none);
        assert_eq!(has(2, to.pc), none, "nor does the function that it calls");
    }
    // A row is held to the bytecode: no such instruction there, a `closure` of another function, one
    // behind its call, and a call that there is none of.
    let another = Placed {
        func: twice as u32,
        ..late(1, &closure)
    };
    for wrong in [
        late(1, &call),
        late(2, &first),
        another,
        late(2, &for_second),
        late(4, &closure),
    ] {
        assert!(with(&[wrong]).is_none(), "{wrong:?}");
    }
}

/// The rows of a body of function `work` of `p`, which has run, with all of its calls by name in place,
/// from the outside in, and in there each call of a value: that's of the one function that `work`
/// makes. And behind them a row for each register that has that function: a call's last argument, or
/// the one that is called.
fn handed_to(p: &Program, work: usize) -> (Vec<Placed>, Vec<Placed>) {
    let proto = |func: usize| p.funcs.get(func).expect("it ran");
    let its = *proto(work).children.first().expect("it makes one");
    let (mut calls, mut late): (Vec<Placed>, Vec<Placed>) = (Vec::new(), Vec::new());
    let mut open = std::collections::VecDeque::from([(0, work)]);
    while let Some((within, caller)) = open.pop_front() {
        let code = &proto(caller).code;
        for d in code.iter().flatten() {
            let (func, reg) = match d.op {
                Op::CALLF => (d.c as usize, d.a + d.b_u),
                Op::CALL => (its, d.a),
                _ => continue,
            };
            let puts = |it: &&DecodedInstr| it.a == reg && matches!(it.op, Op::CLOSURE | Op::MOV);
            let mut before = code.iter().take(d.pc as usize).flatten().filter(puts);
            let puts = before.next_back().expect("somebody puts it there");
            calls.push(placed_at(within, d.pc, func));
            let call = calls.len() as u32;
            late.push(placed_at(Placed::LATE | call, puts.pc, its));
            if func != its {
                open.push_back((call, func));
            }
        }
    }
    (calls, late)
}

fn placed_at(within: u32, pc: u32, func: usize) -> Placed {
    let func = func as u32;
    Placed { within, pc, func }
}

/// A function that is made for a call in place alone isn't made: its register has null, and the tables
/// say which one it would be ([`Placed::LATE`]). Wherever the body stops in there, and in front of the
/// call, the VM makes it for each register that has it in the bytecode by then: where it's written,
/// where it's handed on, and where it's called.
#[test]
fn a_function_that_nobody_made_is_there_where_the_bytecode_goes_on() {
    let src = "pull each(xs, f) {\n  for x in xs { f(x) }\n}\npull both(xs, f) {\n  each(xs, f)\n  each(xs, f)\n}\npull text(x) {\n  if x == 3 { cough \"three\" }\n  snuff str(x)\n}\npull work(n) {\n  roll all = []\n  for i in 0..n {\n    roll said = \"\"\n    both([i, 2], pack(x) {\n      said += \"\"\n      said += text(x)\n    })\n    all.push(said)\n    exhale all\n  }\n}\ntry { work(4) } ashtray e { exhale e.message, e.line }\n";
    let run = |p: &Rc<Program>| {
        let buf = Buf::default();
        let mut i = interp();
        i.out = Box::new(buf.clone());
        run_script(&mut i, p).expect("runs");
        (buf.text(), i.steps())
    };
    let first = script_program(src);
    let whole = run(&first);
    assert!(
        whole
            .0
            .ends_with("[\"0202\", \"1212\", \"2222\"]\nthree 9\n"),
        "{whole:?}"
    );
    let work = func_named(&first, "work");
    let proto = |func: usize| first.funcs.get(func).expect("it ran");
    let (calls, late) = handed_to(&first, work);
    assert_eq!((calls.len(), late.len()), (5, 5));
    let rows: Vec<Placed> = calls.iter().chain(&late).copied().collect();
    // Nobody comes in between the `closure` and its call: whoever leaves there goes on at the `closure`.
    let [made, call] = [&late, &calls].map(|rows| rows.first().expect("there are some").pc);
    let all: Vec<u32> = proto(work).code.iter().flatten().map(|d| d.pc).collect();
    let between = |pc: &&u32| (made + 1..=call).contains(*pc);
    let pcs: Vec<u32> = all.iter().filter(|pc| !between(pc)).copied().collect();
    super::super::stack_starts_here(2 << 20);
    // The VM takes no way in there from a body that says it has one.
    let entered = |pcs: &[u32]| {
        let p = script_program(src);
        p.attach_test_body_with_calls((work, pcs), &rows);
        let before = native::ENTERED.get();
        let one = ("", Turn::One, false, None, Place::Never);
        assert_eq!(in_style(one, || run(&p)), whole);
        native::ENTERED.get() - before
    };
    assert!(all.len() > pcs.len() && entered(&pcs) > 20);
    assert_eq!(entered(&all), entered(&pcs));
    let (mut placed, mut stopped) = (0, 0);
    let stops = (0..40).map(Place::Stops).chain([Place::InFront]);
    let stops = stops
        .flat_map(|place| [Turn::One, Turn::Quick].map(|turn| ("stops", turn, false, None, place)));
    for style in PLACED.into_iter().chain(stops) {
        let p = script_program(src);
        p.attach_test_body_with_calls((work, &pcs), &rows);
        let before = native::PLACED.get();
        assert_eq!(
            in_style(style, || run(&p)),
            whole,
            "{} {:?}",
            style.0,
            style.4
        );
        let after = native::PLACED.get();
        // (How many depends on the style: one that has the VM run all it can is in few, and one whose
        // turns are all recorded in none.)
        placed += after.0 - before.0;
        stopped += after.1 - before.1;
    }
    assert!(placed > 150 && stopped > 80, "{placed}, {stopped}");
    // By two styles, in three of the four turns: the VM runs every other instruction, and in the first
    // turn that's the `closure`.
    assert_eq!(native::IN_FRONT.get(), 6);
    // The function shares `said`. With no cell for that either, the cell is made first where a body stops,
    // and the function over it. (These bodies stop before the function has run: it's machine code that
    // would find the variable in its register.)
    let mut code = proto(work).code.iter().flatten();
    let shared = code.find(|d| d.op == Op::CELLNEW);
    let shared = shared.expect("`said` has one").pc;
    let rows: Vec<Placed> = rows
        .into_iter()
        .chain([placed_at(Placed::LATE, shared, work)])
        .collect();
    let pcs: Vec<u32> = pcs.into_iter().filter(|pc| *pc != shared).collect();
    let stopped = || native::PLACED.get().1 + native::IN_FRONT.get();
    for place in (0..6).map(Place::Stops).chain([Place::InFront]) {
        let p = script_program(src);
        p.attach_test_body_with_calls((work, &pcs), &rows);
        let before = stopped();
        let style = ("stops", Turn::One, false, None, place);
        assert_eq!(in_style(style, || run(&p)), whole, "{place:?}");
        assert!(stopped() > before + 2, "{place:?}");
    }
}

/// A variable that only functions share which a body has in place lies in its register by itself as
/// long as the body runs. It's in a cell wherever the bytecode goes on, which makes its functions over
/// that one, and an older function may still have the one before.
#[test]
fn a_variable_that_nobody_shares_has_a_cell_where_the_bytecode_goes_on() {
    let src = "pull each(xs, f) {\n  for x in xs { f(x) }\n}\npull work(n) {\n  roll all = []\n  roll said = \"\"\n  for i in 0..n {\n    said += \"-\"\n    each([i, 2], pack(x) { said += str(x) })\n    all.push(said)\n  }\n  snuff all\n}\nexhale work(4)\n";
    let run = |p: &Rc<Program>| {
        let buf = Buf::default();
        let mut i = interp();
        i.out = Box::new(buf.clone());
        run_script(&mut i, p).expect("runs");
        buf.text()
    };
    let first = script_program(src);
    let whole = run(&first);
    assert_eq!(
        whole,
        "[\"-02\", \"-02-12\", \"-02-12-22\", \"-02-12-22-32\"]\n"
    );
    let (work, each) = (func_named(&first, "work"), func_named(&first, "each"));
    let code = &first.funcs.get(work).expect("it ran").code;
    let at = |op: Op| {
        let mut all = code.iter().flatten().filter(|d| d.op == op);
        all.next().expect("there is one").pc
    };
    let (shared, call) = (at(Op::CELLNEW), at(Op::CALLF));
    // The body is entered at every instruction but those that it leaves out, runs one, and stops.
    let left_out = [Op::CELLNEW, Op::CLOSURE, Op::CALLF];
    let own = code.iter().flatten().filter(|d| !left_out.contains(&d.op));
    let pcs: Vec<u32> = own.map(|d| d.pc).collect();
    let row = |within: u32, pc: u32, func: usize| Placed {
        within,
        pc,
        func: func as u32,
    };
    let (its, alone) = (row(0, call, each), row(Placed::LATE, shared, work));
    let p = script_program(src);
    super::super::stack_starts_here(2 << 20);
    p.attach_test_body_with_calls((work, &pcs), &[its, alone]);
    let before = native::ENTERED.get();
    let one = ("", Turn::One, false, None, Place::Never);
    assert_eq!(in_style(one, || run(&p)), whole);
    let entered = native::ENTERED.get() - before;
    assert!(entered > 4 * 5, "several times in every turn: {entered}");
    // Between a `closure` and its call the bytecode has made the function, over the cell. Nobody comes
    // in there, though the body says that it has a way in.
    let (made, own) = (at(Op::CLOSURE), code.iter().flatten().map(|d| d.pc));
    let more: Vec<u32> = own
        .filter(|pc| pcs.contains(pc) || *pc > made && *pc <= call)
        .collect();
    assert!(more.len() > pcs.len() && more.contains(&call));
    let p = script_program(src);
    p.attach_test_body_with_calls((work, &more), &[its, alone]);
    let before = native::ENTERED.get();
    assert_eq!(in_style(one, || run(&p)), whole);
    let is_half_way = |pc: &&u32| **pc > made && **pc <= call;
    let shut = pcs.iter().filter(is_half_way).count() as u64;
    assert!(native::ENTERED.get() - before >= entered - shut * 4);
    // The row is held to the bytecode: the instruction gives a register a cell, and the function is
    // the body's own.
    let placed = |last: Placed| p.calls_in_place(work, &[its, last]);
    assert_eq!(placed(alone).expect("it is one").alone.len(), 1);
    for wrong in [
        row(Placed::LATE, call, work),
        row(Placed::LATE, shared, each),
    ] {
        assert!(placed(wrong).is_none(), "{wrong:?}");
    }
}

/// A body goes by it that nobody shares such a variable. If somebody does, it isn't entered, and the
/// bytecode goes on: here each turn makes a function over the variable and keeps it.
#[test]
fn a_body_isnt_entered_while_somebody_has_the_cell_of_a_variable_that_it_takes_for_its_own() {
    let src = "pull each(xs, f) {\n  for x in xs { f(x) }\n}\npull work(n) {\n  roll said = \"\"\n  roll kept = []\n  for i in 0..n {\n    said = said + \"${i}\"\n    if i >= 2 {\n      kept.push(pack(x) {\n        said = said + x\n        snuff said\n      })\n    }\n    each([1], pack(x) { said = said + \"-\" })\n  }\n  snuff [said, kept[0](\"a\"), kept[1](\"b\"), said]\n}\nexhale work(4)\n";
    let run = |p: &Rc<Program>| {
        let buf = Buf::default();
        let mut i = interp();
        i.out = Box::new(buf.clone());
        run_script(&mut i, p).expect("runs");
        buf.text()
    };
    let first = script_program(src);
    let whole = run(&first);
    assert_eq!(
        whole,
        "[\"0-1-2-3-\", \"0-1-2-3-a\", \"0-1-2-3-ab\", \"0-1-2-3-ab\"]\n"
    );
    let (work, each) = (func_named(&first, "work"), func_named(&first, "each"));
    let code = &first.funcs.get(work).expect("it ran").code;
    let at = |op: Op| {
        let mut all = code.iter().flatten().filter(|d| d.op == op);
        all.next().expect("there is one").pc
    };
    let row = |within: u32, pc: u32, func: usize| Placed {
        within,
        pc,
        func: func as u32,
    };
    let rows = [
        row(0, at(Op::CALLF), each),
        row(Placed::LATE, at(Op::CELLNEW), work),
    ];
    // The loop's head, where the VM comes by in every turn.
    let head = at(Op::FORPREP) + 1;
    let one = ("", Turn::One, false, None, Place::Never);
    super::super::stack_starts_here(2 << 20);
    let p = script_program(src);
    p.attach_test_body_with_calls((work, &[head]), &rows);
    let before = native::ENTERED.get();
    assert_eq!(in_style(one, || run(&p)), whole);
    // In the first three turns nobody has it: what `each` was given lies in a register still, and
    // that call is over.
    assert_eq!(native::ENTERED.get() - before, 3);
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
        in_front: false,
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
