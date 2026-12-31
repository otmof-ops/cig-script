// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Builtins that call a function for one item after another ([`super::super::again`]). What
//! comes of it is held to the tree-walker's, which makes each call by itself. Which way the
//! calls went is asked of a counter: an output can't say it.

use super::super::again::{ANOTHER, WALKED_ON, WAYS};
use super::super::native::PLACED;
use super::super::native::REFUSES;
use super::*;

/// The functions, each named `f`, by what is special about them. `xs` is the list that is
/// walked, and `n` how long it was at first.
const FUNCTIONS: &[&str] = &[
    // On the fast loop from the first instruction to the last.
    "pull f(x) { }",
    "pull f(x) { snuff x }",
    "stick f = pack(x) => x * 2 + 1",
    "pull f(x) { snuff x > 5 }",
    "pull f(x) { snuff [x, \"t${x}\"] }",
    "pull f(x) { x = x * 2; x += 1; snuff x }",
    "pull f(x) { roll s = 0; for i in 0..x { s += i }; snuff s }",
    // Returns out of two loops, and from the end of one.
    "pull f(x) { for i in 0..9 { for j in 0..3 { if i * j > x { snuff i } } }; snuff -1 }",
    // What it captured, and a variable that it shares with whoever made it.
    "pull make(k) { snuff pack(x) => x + k }\nstick f = make(3)",
    "pull make() { roll c = 0; snuff pack(x) { c += 1; snuff x + c } }\nstick f = make()",
    "pull f(x) { told += x; snuff told }",
    // A cell of its own, and a function that it gives.
    "pull f(x) { roll y = x; stick add = pack(k) { y += k }; add(2); add(3); snuff y }",
    "pull f(x) { stick g = pack() => x; snuff g() }",
    // It calls others: one, one behind another, in the place of its own return.
    "pull g(x) { snuff x * x }\npull f(x) { snuff g(x) + g(x + 1) }",
    "pull g(x, d) { if d == 0 { snuff x }; snuff g(x + 1, d - 1) }\npull f(x) { snuff g(x, 5) + 1 }",
    "pull g(x) { snuff x + 100 }\npull f(x) { snuff g(x) }",
    "pull f(x) { if x > 90 { snuff x }; snuff f(x + 30) }",
    // Another that is called back: a builtin, a map's function, the same builtin on the same
    // list, and one inside another, deeper than windows are kept for.
    "stick f = str",
    "stick m = {of: pack(x) => x + 10}\nstick f = m.of",
    "pull f(x) { snuff xs.filter(pack(y) => y > x).len() }",
    "pull f(x) { if told > 1 { snuff x }; told += 1; stick l = xs.map(f).len(); told -= 1; snuff l + x }",
    "pull f(x) { snuff [[[[[[x]]]]]].map(pack(a) => a.map(pack(b) => b.map(pack(c) => c.map(pack(d) => \
     d.map(pack(e) => e.map(pack(y) => y + 1)))))) }",
    // It writes to the list that is walked, before and behind where the walk is.
    "pull f(x) { if xs.len() < 60 { xs.push(x + 100) }; snuff x }",
    "pull f(x) { xs.pop(); snuff x }",
    "pull f(x) { if xs.len() > 1 { xs[1] = 77; xs[xs.len() - 1] = \"last\" }; snuff x }",
    "pull f(x) { if xs.len() > 0 { xs.remove(0) }; snuff x }",
    "pull f(x) { xs.insert(0, 5); snuff xs.len() }",
    // An error at the first item, in the middle and at the last, of its own and of one that
    // it calls; one that it takes itself, and one on the way out.
    "pull f(x) { told += 1; if told == 1 { cough \"first ${x}\" }; snuff x }",
    "pull f(x) { told += 1; if told == 4 { cough \"fourth ${x}\" }; snuff x }",
    "pull f(x) { told += 1; if told == n { cough \"last ${x}\" }; snuff x }",
    "pull f(x) { snuff 10 / (x - 3) }",
    "pull f(x) { snuff x + null }",
    "pull g(x) { if x == 6 { cough \"six\" }; snuff x }\npull f(x) { snuff g(x) + 0 }",
    "pull f(x) { try { if x > 5 { cough \"over\" }; snuff x } ashtray e { snuff 0 - x } }",
    "pull f(x) { try { snuff 10 / (x - 3) } ashtray e { snuff 0 - x } }",
    // The loop raises what a builtin says itself, and leaves the other errors to a machine.
    "pull f(x) { try { snuff int(\"${x}a\") } ashtray e { snuff 0 - x } }",
    "pull f(x) { roll y = x; try { y += len(x) } ashtray e { y = \"n${y}\" } finally { told += 1 }; snuff y }",
    "pull f(x) { if x == 6 { snuff len(x) }; snuff x }",
    "pull f(x) { roll y = 1; try { y = 10 / (x - 3) } ashtray e { y = x }; snuff y / (x - 6) }",
    "pull f(x) { try { if x == 6 { cough \"six\" }; snuff x } finally { told += 1 } }",
    "pull f(x) { for i in 0..3 { try { if i == 1 { cough x }; told += 1 } ashtray e { continue } }; snuff told }",
    // Too few arguments and too many, no function at all, a burn, and an end in the middle.
    "pull f(x, y) { snuff x }",
    "pull f() { snuff 1 }",
    "stick f = null",
    "pull f(x) { burn unlit { told += x }; snuff x }",
    "pull f(x) { burn unlit { if x > 5 { snuff x }; told += 1 }; snuff 0 - x }",
    "pull f(x) { told += 1; if told == 4 { exit(3) }; snuff x }",
    // Each item is kept, and a list is made for each.
    "pull f(x) { seen.push(x); snuff seen.len() }",
];

/// The builtins, as they are called.
const BUILTINS: &[&str] = &[
    "xs.map(f)",
    "xs.filter(f)",
    "xs.each(f)",
    "xs.any(f)",
    "xs.all(f)",
    "xs.find(f)",
    "xs.sort_by(f)",
];

/// A script that calls `f` by `call` for a list of `n` items, twice, once where an error is
/// caught, and then says all there is to see.
fn asked(f: &str, call: &str, n: usize) -> String {
    format!(
        "stick n = {n}\nstick xs = (0..n).map(pack(i) => (i * 7 + 3) % 11)\nroll seen = []\n\
         roll told = 0\n{f}\npull all() {{ try {{ snuff str({call}) }} ashtray e {{ snuff \
         \"caught ${{e.message}}\" }} finally {{ exhale told }} }}\nexhale all()\nexhale told, \
         seen, xs\nexhale str({call})\nexhale told, seen, xs\n"
    )
}

/// Of each four one in a build that isn't optimized, which is some twenty times slower.
fn some<T>(all: impl Iterator<Item = T>) -> impl Iterator<Item = T> {
    all.step_by(if cfg!(debug_assertions) { 4 } else { 1 })
}

#[test]
fn what_a_builtin_makes_of_its_calls_is_what_single_calls_make() {
    super::super::stack_starts_here(2 << 20);
    // Each function by `map` and by one of the others in turn, and by all of them where it says
    // something of its own to each: what's true, an error, a list that changes, an end.
    let others = BUILTINS.iter().skip(1);
    for (f, other) in some(FUNCTIONS.iter().zip(others.cycle())) {
        script_agrees_under_bodies(&asked(f, BUILTINS[0], 5), 0);
        script_agrees_under_bodies(&asked(f, other, 5), 0);
    }
    let all = ["x > 5", "10 / (x - 3)", "xs.pop()", "exit(3)"];
    let of_all = |f: &&&str| all.iter().any(|own| f.contains(own));
    for f in some(FUNCTIONS.iter().filter(of_all)) {
        for call in BUILTINS {
            script_agrees_under_bodies(&asked(f, call, 5), 0);
        }
    }
    // The lengths at which something changes: none, one, and a list with memory of its own. (One
    // that walks the list again for each item would make 64,000 calls of the last.)
    let walks_again = |f: &&&str| f.contains("xs.map(f)");
    let others = FUNCTIONS.iter().filter(|f| !walks_again(f));
    for f in some(others.step_by(5)) {
        for n in [0, 1, 40] {
            script_agrees_under_bodies(&asked(f, BUILTINS[0], n), 0);
        }
    }
}

/// What each builtin makes of what the function gave. The tree-walker's builtins walk a list
/// as the VM's do, so a mistake in that is one that both of them make: here it is said outright.
#[test]
fn each_builtin_makes_its_own_of_what_the_function_gave() {
    for (call, want) in [
        ("map(pack(x) => x * 2)", "[6, 20, 12, 4, 18]"),
        ("filter(pack(x) => x > 5)", "[10, 6, 9]"),
        ("filter(pack(x) => null)", "[]"),
        ("each(pack(x) => seen.push(x))", "null"),
        ("any(pack(x) => x > 9)", "true"),
        ("any(pack(x) => x > 10)", "false"),
        ("all(pack(x) => x > 1)", "true"),
        ("all(pack(x) => x > 2)", "false"),
        ("find(pack(x) => x > 5)", "10"),
        ("find(pack(x) => x > 10)", "null"),
        ("sort_by(pack(x) => 0 - x)", "[10, 9, 6, 3, 2]"),
        ("reduce(pack(a, x) => a * 2 + x, 1)", "197"),
        ("reduce(pack(a, x) => \"${a}${x}\", \"\")", "310629"),
    ] {
        let src = format!(
            "roll seen = []\nstick xs = [3, 10, 6, 2, 9]\nexhale str(xs.{call})\nexhale seen, xs\n"
        );
        let seen = if call.starts_with("each") {
            "[3, 10, 6, 2, 9]"
        } else {
            "[]"
        };
        let want = format!("{want}\n{seen} [3, 10, 6, 2, 9]\n");
        assert_eq!(script_agrees_under_bodies(&src, 0), want, "{call}");
    }
}

#[test]
fn a_reduction_gives_what_the_last_call_gave_to_the_next() {
    super::super::stack_starts_here(2 << 20);
    for f in [
        "pull f(acc, x) { snuff acc + x }",
        "pull f(acc, x) { snuff acc + [x] }",
        "pull f(acc, x) { acc.push(x); snuff acc }",
        "pull f(acc, x) { snuff \"${acc}${x}\" }",
        "pull f(acc, x) { for i in 0..x { acc += i }; snuff acc }",
        "pull f(acc, x) { if x == 6 { cough \"six at ${acc}\" }; snuff acc + x }",
        "pull f(acc, x) { if x == 6 { snuff null }; snuff x }",
        "pull f(acc, x) { xs.pop(); snuff [acc, x] }",
        "pull g(a, b) { snuff a }\npull f(acc, x) { snuff [g(acc, x), g(x, acc)] }",
        "pull make(k) { snuff pack(acc, x) => acc + x * k }\nstick f = make(3)",
        "pull f(acc) { snuff acc }",
    ] {
        for from in ["0", "[]", "\"s\"", "null"] {
            for n in some([6, 0, 1, 40].into_iter()) {
                let call = format!("xs.reduce(f, {from})");
                script_agrees_under_bodies(&asked(f, &call, n), 0);
            }
        }
    }
}

/// Every step is counted where it was, call by call: a run with one step too few ends at the
/// same instruction, whichever call that is in.
#[test]
fn a_budget_ends_the_calls_at_the_step_it_ended_them_at() {
    super::super::stack_starts_here(2 << 20);
    for f in [
        "pull f(x) { snuff x + 1 }",
        "pull f(x) { roll s = 0; for i in 0..x { s += i }; snuff s }",
        "pull g(x) { snuff x * x }\npull f(x) { snuff g(x) + g(x + 1) }",
        "pull f(x) { snuff xs.filter(pack(y) => y > x).len() }",
        "pull f(x) { try { if x > 5 { cough \"over\" }; snuff x } ashtray e { snuff 0 - x } }",
    ] {
        let src = asked(f, "xs.map(f)", 4);
        let ends = |budget| walked(&src, budget);
        let whole = ends(0);
        let budget = (1..4000).find(|budget| ends(*budget) == whole);
        let budget = budget.expect("it ends within so many steps");
        let near_the_end = |at: &u64| at % 3 == 0 || budget - at < 12;
        for budget in some((1..=budget).filter(near_the_end)) {
            script_agrees_under_bodies(&src, budget);
        }
    }
}

/// How many calls went each way when `src` ran on a program whose functions `with` have
/// bodies: on the fast loop, in a body, on a machine.
fn ways(src: &str, bodies: bool) -> [u64; 3] {
    super::super::stack_starts_here(2 << 20);
    let p = script_program(src);
    if bodies {
        p.attach_test_bodies_for_every_pc();
    }
    let mut i = interp();
    i.out = Box::new(Buf::default());
    let before = WAYS.with(std::cell::Cell::get);
    drop(run_script(&mut i, &p));
    let after = WAYS.with(std::cell::Cell::get);
    assert!(i.vm_windows.are_back_and_null(), "{src}");
    [0, 1, 2].map(|way| after[way] - before[way])
}

#[test]
fn a_call_goes_the_shortest_way_there_is_for_it() {
    let calls = |f: &str| format!("stick xs = [1, 2, 3, 4, 5]\n{f}\nexhale xs.map(f)\n");
    for (f, want) in [
        // No body: the loop alone, as long as nothing else is asked for.
        ("pull f(x) { snuff x + 1 }", [5, 0, 0]),
        (
            "pull f(x) { roll s = 0; for i in 0..x { s += i }; snuff s }",
            [5, 0, 0],
        ),
        (
            "pull make(k) { snuff pack(x) => x + k }\nstick f = make(3)",
            [5, 0, 0],
        ),
        (
            "stick t = \"abc\"\npull f(x) { snuff t.len() + len(t) + x }",
            [5, 0, 0],
        ),
        // The first call of a method finds out which one it is, and the next is the loop's.
        ("pull f(x) { snuff \"abc\".len() + x }", [5, 0, 0]),
        // The third call off the loop is the last that it is tried for.
        (
            "pull g(x) { snuff x }\npull f(x) { snuff g(x) + 1 }",
            [3, 0, 2],
        ),
        ("pull f(x) { stick g = pack() => x; snuff g() }", [3, 0, 2]),
        // A variable that a function shares is in a cell, which the loop doesn't look after.
        (
            "pull f(x) { roll y = x; stick add = pack() { y += 1 }; add(); snuff y }",
            [0, 0, 5],
        ),
        // A builtin that calls back isn't the loop's, and what it calls inside is.
        (
            "stick g = pack(y) => y + 1\npull f(x) { snuff [x].map(g) }",
            [8, 0, 2],
        ),
        ("pull f(x) { snuff [x].map(pack(y) => y + 1) }", [8, 0, 2]),
        // An error that the function takes itself.
        (
            "pull f(x) { try { if x == 3 { cough x }; snuff x } ashtray e { snuff 0 } }",
            [5, 0, 0],
        ),
    ] {
        assert_eq!(ways(&calls(f), false), want, "{f}");
    }
    // Three that leave the loop in a row are too many, and one now and then isn't.
    let now_and_then = "pull g(x) { snuff x }\n\
                        pull f(x) { if x % 20 == 3 { snuff g(x) }; snuff x }\n\
                        exhale (0..400).map(f).len()\n";
    assert_eq!(ways(now_and_then, false), [400, 0, 0]);
    // With bodies, those that can be called are, if there is enough for them to do. (The
    // tests' body does one instruction or the rest of the function, so each call may stop on
    // its way, and then the next begins anew.)
    let many = |n: usize, f: &str| format!("{f}\nexhale (0..{n}).map(f).len()\n");
    let long = "pull f(x) { snuff ((((x + 1) * 2 - 3) * 2 + 4) * 3 - 5) * 2 }";
    let looping = "pull f(x) { roll s = 0; for i in 0..x { s += i }; snuff s }";
    for (n, f, want) in [
        (50, long, [0, 50, 0]),
        (2, long, [2, 0, 0]),
        (2, looping, [0, 2, 0]),
    ] {
        assert_eq!(ways(&many(n, f), true), want, "{n} calls of {f}");
    }
}

/// Machine code is made for the kinds it expects, and gives a call with any other back with
/// nothing done: the bytecode makes that one, with the steps of those before it counted, and
/// the next is the body's again.
#[test]
fn a_call_that_a_body_gives_back_is_the_bytecodes() {
    super::super::stack_starts_here(2 << 20);
    REFUSES.set(Some(cig_native::value::STR));
    for f in [
        "pull f(x) { roll y = [x, 1]; y.push(x); y.push(2); y[1] = x; y += [y.len()]; snuff y }",
        "pull f(x) { roll t = 0; for i in 0..3 { t += i }; snuff [t, x, t * 2 + 1] }",
    ] {
        let src = format!("{f}\nexhale [1, 2, \"a\", 3, \"b\", \"c\", 4, 5].map(f)\n");
        let before = WAYS.with(std::cell::Cell::get);
        for budget in some((0..60).chain([1000])) {
            script_agrees_under_bodies(&src, budget);
        }
        let after = WAYS.with(std::cell::Cell::get);
        assert!(after[1] > before[1], "{f}: no call in a body");
    }
    REFUSES.set(None);
}

/// Native code that comes while a list is walked: the calls behind it are made in the body, and
/// those behind the next build in that one's.
#[test]
fn a_build_that_comes_while_a_list_is_walked_has_the_rest_of_the_calls() {
    let f = "pull f(x) { snuff ((((x + 1) * 2 - 3) * 2 + 4) * 3 - 5) * 2 }\n";
    let calls = "pull g(x) { snuff x + 1 }\npull f(x) { roll y = g(x) * 2; y += g(y); snuff y }\n";
    for f in [f, calls] {
        let src = format!("{f}exhale (0..100).map(f).len()\n");
        for at in [&[9][..], &[9, 40]] {
            let [on_the_loop, in_bodies, _] = coming(at, 1, || ways(&src, false));
            assert!(in_bodies >= 80, "{src}: {in_bodies} calls in bodies");
            assert!(on_the_loop <= 20, "{src}: {on_the_loop} calls on the loop");
        }
    }
    // The loop doesn't take a function that calls another, so a machine that knows of no bodies
    // has made some of its calls when this one comes.
    let src = format!("{calls}exhale (0..100).map(f).len()\n");
    let [_, in_bodies, on_machines] = coming(&[12], 7, || ways(&src, false));
    assert!(on_machines > 5, "{on_machines} calls on a machine");
    assert!(in_bodies >= 70, "{src}: {in_bodies} calls in bodies");
    // It comes in what the function has a builtin call, while the function's body runs: the
    // next call is not made in that one any more.
    let inside = "pull h(y) { roll z = y; z += 1; snuff z }\n\
                  stick f = pack(x) => [x, x, x, x].map(h).len() + x\n\
                  exhale str((0..60).map(f)).len()\n";
    let before = ANOTHER.with(std::cell::Cell::get);
    // The function itself takes no step, so no sample falls into it and its body has no
    // reason to stop. The one that it hands on has no body, since only bytecode is sampled.
    for style in CALLED.into_iter().filter(|style| style.3.is_none()) {
        for at in 2..6 {
            in_style(style, || {
                coming_with(&[2], &[1, at], 5, || ways(inside, false))
            });
        }
    }
    assert!(
        ANOTHER.with(std::cell::Cell::get) > before,
        "no build came in there"
    );
    script_agrees_under_bodies(inside, 0);
}

/// A walk inside another and another inside that: the first few have a window of registers
/// each, those further in are on machines, and all windows come back.
#[test]
fn walks_inside_one_another_have_registers_of_their_own() {
    super::super::stack_starts_here(2 << 20);
    let src =
        "pull f(n) { stick l = [n, n + 1]; if n == 0 { snuff l }; snuff [n - 1].map(f) + l }\n\
               exhale [9].map(f)\nexhale [9].map(f)\n";
    script_agrees_under_bodies(src, 0);
    let p = script_program(src);
    let mut i = interp();
    i.out = Box::new(Buf::default());
    run_script(&mut i, &p).expect("ran");
    assert!(i.vm_windows.are_back_and_null());
    // The recursion that has no end is stopped where any other is. (Four thousand calls want
    // more stack than a test's thread has, most of all in a build that optimizes nothing.)
    let endless = || {
        let src = "pull f(x) { snuff [x].map(f) }\nexhale [1].map(f)\n";
        let mut i = interp();
        let e = run_script(&mut i, &script_program(src)).expect_err("E506");
        assert_eq!(e.code, "E506");
        assert_eq!(i.calls_left(), interp().calls_left());
        assert!(i.vm_windows.are_back_and_null());
    };
    let thread = std::thread::Builder::new().stack_size(256 << 20);
    thread
        .spawn(endless)
        .expect("a thread")
        .join()
        .expect("it ends");
}

/// Functions that are written in the call: a body may have those in place, with the whole
/// walk. `k` is the parameter of the function around, and `xs` is not its own.
const LITERALS: &[&str] = &[
    "pack(x) => x * 2 + 1",
    "pack(x) => x > 5",
    "pack(x) => x",
    "pack(x) => null",
    "pack(x) => [x, \"t${x}\"]",
    "pack(x) { x = x * 2; x += k; snuff x }",
    "pack(x) => x + k",
    "pack(x) { if x > 90 { snuff x }; if x % 2 == 0 { snuff x + 1 }; snuff null }",
    // It calls others, a builtin, and another that it is written in.
    "pack(x) => g(x) + g(x + k)",
    "pack(x) => str(x).len() + x",
    "pack(x) => xs.filter(pack(y) => y > x).len()",
    "pack(x) => xs.map(pack(y) => y * x + k).filter(pack(z) => z % 3 == 0).len()",
    // A call in the last place, of a function and of a builtin: the second gives back by itself.
    "pack(x) { stick h = g; snuff h(x) }",
    "pack(x) { stick h = str; snuff h(x) }",
    // What it does stays done, and is done once: also to the list that is walked.
    "pack(x) { seen.push(x); snuff seen.len() }",
    "pack(x) { if xs.len() < 12 { xs.push(x + 100) }; snuff x > 3 }",
    "pack(x) { if xs.len() > 0 { xs.remove(0) }; snuff x }",
    // An error in the first call, in one in the middle, in what it calls; and an end.
    "pack(x) => x + null",
    "pack(x) => 10 / (x - 6)",
    "pack(x) { if x == 6 { cough \"six ${seen.len()}\" }; seen.push(x); snuff x }",
    "pack(x) => g(x - 10)",
    "pack(x) { if x == 6 { exit(3) }; exhale x; snuff x }",
    // A loop of its own, and a `try` of its own that takes what is raised in there.
    "pack(x) { roll s = 0; for i in 0..x { s += i }; snuff s }",
    "pack(x) { try { snuff 10 / (x - 6) } ashtray e { snuff 0 } }",
    "pack(x) { roll y = x; try { y = g(x - 10) } ashtray e { y = k } finally { x = [y] }; snuff x }",
    // Not for a body: too many arguments, and a cell.
    "pack(x, y) => x",
    "pack(x) { roll y = x; stick add = pack() { y += 1 }; add(); snuff y }",
];

/// A script that hands `f` to `builtin` where it is written: in a function, in a loop, in a
/// `try` and in what a function gives back, for a list of `n` items.
fn written(f: &str, builtin: &str, n: usize) -> String {
    format!(
        "stick xs = (0..{n}).map(pack(i) => (i * 7 + 3) % 11)\nroll seen = []\n\
         pull g(x) {{ snuff 60 / (x + 4) }}\n\
         pull gives(k) {{ stick a = [xs.{builtin}({f}), k]; stick b = xs.{builtin}({f}); \
         snuff [b, a, xs.{builtin}({f}).len()] }}\n\
         pull turns(k) {{ roll all = []; for i in 0..3 {{ stick l = xs.{builtin}({f}); \
         all.push(l.len() + i) }}; snuff all }}\n\
         pull tries(k) {{ roll l = [k]; try {{ l = [xs.{builtin}({f}), k] }} ashtray e {{ \
         snuff [e.message, l, k] }}; snuff l }}\n\
         exhale tries(2)\nexhale str(gives(1)) + \"!\", seen, xs\nexhale turns(3), seen, xs\n"
    )
}

/// A body that has a builtin's walk in place may stop at any instruction of the function in
/// there. The function goes on from that very instruction, and the builtin behind it.
#[test]
fn a_walk_in_place_is_gone_on_with_where_the_body_stopped() {
    super::super::stack_starts_here(2 << 20);
    let before = (WALKED_ON.get(), PLACED.get());
    for f in some(LITERALS.iter()) {
        for builtin in ["map", "filter"] {
            script_agrees_under_bodies(&written(f, builtin, 5), 0);
        }
    }
    let (walks, placed) = (WALKED_ON.get() - before.0, PLACED.get());
    assert!(walks > 300, "{walks} walks went on");
    assert!(
        placed.0 > before.1 .0 && placed.1 > before.1 .1,
        "{placed:?}"
    );
    for f in some(LITERALS.iter().step_by(3)) {
        for n in [0, 1, 40] {
            script_agrees_under_bodies(&written(f, "map", n), 0);
        }
    }
}

/// The script of [`written`] where `f` has a name: each function around makes it, and hands
/// it on by that.
fn by_name(f: &str, builtin: &str, n: usize) -> String {
    let src = written("f", builtin, n);
    let named = src.replace("(k) { ", &format!("(k) {{ stick f = {f}; "));
    assert_eq!(named.matches("stick f = ").count(), 3, "{named}");
    named
}

/// A function that has a name lies in a register. The body asks which one it is, and whoever
/// makes a frame of it takes it from there.
#[test]
fn a_walk_in_place_with_a_function_by_its_name_goes_on_the_same() {
    super::super::stack_starts_here(2 << 20);
    let before = WALKED_ON.get();
    for f in some(LITERALS.iter()) {
        for builtin in ["map", "filter"] {
            script_agrees_under_bodies(&by_name(f, builtin, 5), 0);
        }
    }
    let walks = WALKED_ON.get() - before;
    assert!(walks > 100, "{walks} walks went on");
    // One of the top level's, which the functions around captured; a builtin; one that a map
    // has; and a variable that gets another function on the way.
    for f in ["g", "str", "{f: g}.f", "[g, pack(x) => [x, k]][k % 2]"] {
        script_agrees_under_bodies(&written(f, "map", 5), 0);
    }
    let changes = "pull g(x) { snuff x + 1 }\npull all(xs, k) { roll f = g; roll out = []; \
                   for i in 0..4 { out.push(xs.map(f)); if i == k { f = pack(x) => [x, i] } }; \
                   snuff out }\nexhale all([1, 2, 3], 1), all([], 0), all([5], 9)\n";
    script_agrees_under_bodies(changes, 0);
}

/// A function may end in a tail call. That of a builtin returns by the general way, and what it
/// gives goes to the walk as well. (The lowering makes a call and a return of it, so the one in
/// here is put in by hand.)
#[test]
fn a_walk_in_place_gets_what_a_tail_call_gives() {
    super::super::stack_starts_here(2 << 20);
    let src = "pull all(xs, hs) { snuff xs.map(pack(x) { stick h = hs[x % 2]; snuff h(x) }) }\n\
               exhale all([1, 2, 3, 4], [str, pack(x) => [x]]), all([6, 5], [str, str])\n";
    let ast = crate::syntax::parse(src).expect("parses");
    let bytes = crate::lower::module_bytes(&ast, "t.cig").unwrap_or_else(|_| panic!("lowers"));
    let mut m = cig_bytecode::parse_module(&bytes).expect("a module");
    let f = &mut m.main.children[0].children[0];
    let (_, code) = cig_bytecode::instr::decode_table(&f.instrs).expect("it decodes");
    let call = code.iter().flatten().find(|d| d.op == Op::CALL);
    let call = *call.expect("a call");
    f.instrs[call.pc as usize] = abc(Op::TAILCALL, call.a as u8, call.b_u as u8, 0);
    let (want, before) = (walked(src, 0), WALKED_ON.get());
    for style in styles() {
        let got = in_style(style, || {
            super::super::stack_starts_here(2 << 20);
            let p = program(&m);
            p.attach_test_bodies_for_every_pc();
            let buf = Buf::default();
            let mut i = interp();
            i.out = Box::new(buf.clone());
            let r = run_script(&mut i, &p).err();
            (buf.text(), ending(r, i.exit_requested))
        });
        assert_eq!(got, want, "{}", style.0);
    }
    let walks = WALKED_ON.get() - before;
    assert!(walks > 5, "{walks} walks went on");
}

/// The steps are counted where they were, whoever makes the calls: in the body, in the frame
/// that goes on, or in the builtin behind it.
#[test]
fn a_walk_in_place_ends_at_the_step_the_builtin_ends_at() {
    super::super::stack_starts_here(2 << 20);
    for src in [
        written("pack(x) { x = x * 2; x += k; snuff x }", "map", 3),
        by_name(
            "pack(x) { if x % 2 == 0 { snuff g(x) }; snuff k }",
            "map",
            3,
        ),
    ] {
        let ends = |budget| walked(&src, budget);
        let whole = ends(0);
        let budget = (1..4000).find(|budget| ends(*budget) == whole);
        let budget = budget.expect("it ends within so many steps");
        let near_the_end = |at: &u64| at % 4 == 0 || budget - at < 9;
        for budget in some((1..=budget).filter(near_the_end)) {
            script_agrees_under_bodies(&src, budget);
        }
    }
}

/// Only a list has such a `map`. A map may have a function of its own under that name, and
/// anything else has none.
#[test]
fn a_call_that_is_no_builtins_is_not_a_walk() {
    for of in [
        "{map: pack(f) => f(20) + 1}",
        "\"text\"",
        "null",
        "[]",
        "{a: 1}",
        "7",
    ] {
        let src = format!(
            "pull all(of, k) {{ snuff of.map(pack(x) => x + k) }}\n\
             exhale all([1, 2], 3)\nexhale all({of}, 4)\nexhale \"behind\"\n"
        );
        script_agrees_under_bodies(&src, 0);
    }
}
