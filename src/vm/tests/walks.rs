// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Loops that walk a list itself ([`super::super::walks`]). What a loop sees is held to the
//! tree-walker, which copies every list. Which loop walks which way is asked of the loops
//! themselves: an output can't say it.

use super::super::walks;
use super::*;

/// What is known of each loop over a list of `src` when it has run, in the order the program
/// has them, and how many walks had no copy.
fn known(src: &str) -> (Vec<u32>, u64) {
    let ast = crate::syntax::parse(src).expect("parses");
    let bytes = crate::lower::module_bytes(&ast, "t.cig").expect("lowers");
    let p = super::super::open(bytes).unwrap_or_else(|e| panic!("{src}: {}", e.message));
    let mut i = interp();
    i.out = Box::new(Buf::default());
    let before = WALKED_ITSELF.with(std::cell::Cell::get);
    drop(run_script(&mut i, &p));
    let itself = WALKED_ITSELF.with(std::cell::Cell::get) - before;
    let mut all = Vec::new();
    for proto in p.funcs.0.iter().filter_map(OnceCell::get) {
        let loops = proto.code.iter().flatten();
        let loops = loops.filter(|d| d.op == Op::ITERPREP);
        all.extend(loops.map(|d| proto.hints[d.pc as usize].get()));
    }
    (all, itself)
}

const HOLDS: u32 = walks::HOLDS;
const COPIES: u32 = walks::COPIES;

#[test]
fn a_loop_in_which_nothing_writes_to_a_list_walks_the_list_itself() {
    let sum = "roll s = 0\nstick xs = [1, 2, 3]\n";
    for (body, walks) in [
        ("for x in xs { s += x * 2 }\nexhale s\n", 1),
        // Whoever walks it reads it too, and walks it once more inside.
        ("for x in xs { s += xs[0] + len(xs); for y in xs { s += x * y } }\nexhale s\n", 4),
        // The items are written to, and not the list.
        ("stick ps = [{n: 1}, {n: 2}]\nfor p in ps { p.n += 1; p.l = xs }\nexhale ps\n", 1),
        // Lists of its own, by any way that makes one. The sum of the list that is walked and
        // another is a new list too, whoever holds the old one.
        ("roll l = []\nfor x in xs { l = l + [x, [x]] }\nexhale l\n", 1),
        ("roll l = [1, 2]\nfor x in l { l = l + [x] }\nfor x in l { l += [x] }\nexhale l\n", 2),
        // The name gets another list, or nothing, and the loop has the one it began with.
        ("roll l = [4, 5]\nfor x in l { l = [x]; s += x }\nexhale l, s\n", 1),
        ("roll l = [[4], [5]]\nfor x in l { l = null; s += x[0] }\nexhale l, s\n", 1),
        // Nobody else has it by then: a field, a variable that a function shares, a list in
        // a list, and one that nobody ever had.
        ("stick o = {l: [[4], [5]]}\nfor x in o.l { o.l = null; s += x[0] }\nexhale o, s\n", 1),
        ("roll l = [[4], [5]]\nstick see = pack() => l\nfor x in l { l = 0; s += x[0] }\nexhale see(), s\n", 1),
        ("for x in [[4], [5]] { for y in [x, x] { s += y[0] } }\nexhale s\n", 3),
        // A loop inside that asks a list whether to go on.
        ("for x in xs { roll i = 0; while i < 3 and xs[i] != x { i += 1 }; s += i }\nexhale s\n", 1),
        // Every way out, and errors that are caught inside.
        ("for x in xs { if x == 1 { continue }; if x == 3 { break }; s += x }\nexhale s\n", 1),
        ("for x in xs { try { s += 6 % (x - 2) } ashtray e { s += 100 } finally { s += 1 } }\nexhale s\n", 1),
        ("pull f(l) { for x in l { if x > 1 { snuff x } } }\nexhale f(xs), f([0]), f(xs)\n", 3),
        // A `finally` around the loop writes to it when the loop is over, however it was left.
        ("roll l = [1, 2, 3]\nfor i in 0..3 { try { for x in l { if x == i { break }; s += x } } finally { l.push(i) } }\nexhale l, s\n", 3),
        ("roll l = [1, 0, 3]\ntry { for x in l { s += 6 % x } } ashtray e { l.push(9) } finally { l.pop() }\nexhale l, s\n", 1),
        // By name: functions that write to nothing, one behind another, and one that calls
        // itself.
        ("pull g(x) { snuff x + 1 }\npull f(x) { snuff g(x) * 2 }\nfor x in xs { s += f(x) }\nexhale s\n", 1),
        ("pull f(n) { if n < 2 { snuff 1 }; snuff n * f(n - 1) }\nfor x in xs { s += f(x) }\nexhale s\n", 1),
        // What reads any value: a text of it, and what it is.
        ("for x in xs { exhale \"${x} of ${xs}\", str(xs), type_of(x) }\n", 1),
    ] {
        let src = format!("{sum}{body}");
        script_agrees_under_bodies(&src, 0);
        let (all, itself) = known(&src);
        assert!(all.iter().all(|known| *known == HOLDS), "{all:?}: {body}");
        assert_eq!(itself, walks, "{body}");
    }
}

/// What the loops below begin with: a list to walk, another one, and a third under two names.
const LISTS: &str =
    "stick xs = [1, 2, 3]\nstick ys = []\nstick zs = [4]\nstick also = xs\nroll s = 0\n";

/// Whoever writes to one list has the other one stay as it is. Which one it is a loop looks up
/// when it begins, by the registers that it writes through.
#[test]
fn a_loop_that_writes_to_another_list_walks_its_own_itself() {
    for (body, walks) in [
        ("for x in xs { ys.push(x) }\nexhale ys\n", 1),
        ("for x in xs { ys.push(x); ys[0] = s; s += ys.len() }\nexhale ys, s\n", 1),
        ("for x in xs { while ys.len() < x { ys.push(x) } }\nexhale ys\n", 1),
        // A map, by an index: whatever it holds, it's not the list.
        ("stick m = {}\nfor x in xs { m[x] = x }\nexhale m\n", 1),
        // Its own list is read by a method that writes to nothing, and texts have some too.
        ("for x in xs { s += xs.len(); if xs.contains(9) { s = 0 } }\nexhale s\n", 1),
        ("stick t = \"a,b\"\nfor x in xs { ys.push(t.split(\",\")) }\nexhale ys\n", 1),
        // Lists that a turn makes, under a name of its own or under none.
        ("for x in xs { stick row = [x]; row.push(s); row[0] += 1; ys.push(row) }\nexhale ys\n", 1),
        ("for x in xs { roll row = []; for y in xs { row.push(x * y) }; ys.push(row) }\nexhale ys\n", 4),
        ("for x in xs { s += [x, x].sum() + \"${x}\".len() }\nexhale s\n", 1),
        // By name: what a function does to its first parameter, itself or by another function,
        // and what it does to lists of its own.
        ("pull put(l, x) { l.push(x); l[0] = x }\nfor x in xs { put(ys, x) }\nexhale ys\n", 1),
        ("pull put(l, x) { l.push(x) }\npull twice(x, l) { put(l, x); put(l, -x) }\nfor x in xs { twice(x, ys) }\nexhale ys\n", 1),
        ("pull upto(n) { stick l = []; for i in 0..n { l.push(i) }; snuff l }\nfor x in xs { ys.push(upto(x)) }\nexhale ys\n", 1),
        ("pull down(l, n) { if n > 0 { l.push(n); down(l, n - 1) } }\nfor x in xs { down(ys, x) }\nexhale ys\n", 1),
        // On its way out, and where an error is caught.
        ("for x in xs { try { s += 6 % (x - 2) } ashtray e { ys.push(x) } finally { zs.pop() } }\nexhale ys, zs, s\n", 1),
        // Nobody else has the list by then.
        ("stick o = {l: [[4], [5]]}\nfor x in o.l { o.l = null; ys.push(x) }\nexhale o, ys\n", 1),
        ("stick all = [[[4], [5]], [[6]]]\nfor l in [0, 1] { for x in all[l] { all[l] = null; ys.push(x) } }\nexhale all, ys\n", 3),
        // The first time it's another list, and the second time it isn't.
        ("pull into(from, to) { for x in from { if to.len() < 9 { to.push(x) } }; snuff to }\nexhale into(xs, ys), into(xs, xs), into(ys, zs), into(also, xs)\n", 2),
    ] {
        let src = format!("{LISTS}{body}");
        script_agrees_under_bodies(&src, 0);
        let (all, itself) = known(&src);
        assert_eq!(itself, walks, "{all:?}: {body}");
    }
}

/// Where that is the list that it walks, or where nobody can say.
#[test]
fn a_loop_that_may_write_to_its_own_list_has_a_copy() {
    for body in [
        "for x in xs { if len(xs) < 9 { xs.push(x) } }\nexhale xs\n",
        "for x in xs { xs[0] = x + 1; s += x }\nexhale xs, s\n",
        "for x in xs { if xs.pop() == null { break } }\nexhale xs\n",
        "for x in xs { xs.insert(0, x); xs.remove(1); xs.extend([]) }\nexhale xs\n",
        // By its other name, from the start or since a turn.
        "for x in xs { also.push(x) }\nexhale xs\n",
        "for x in also { if xs.len() < 9 { ys.push(x); xs.push(x) } }\nexhale xs, ys\n",
        "roll l = ys\nfor x in xs { l.push(x); l = xs }\nexhale xs, ys\n",
        "for x in xs { stick l = xs; l.push(x) }\nexhale xs\n",
        "roll l = ys\nfor x in xs { if x > 1 { l = xs } else { l = ys }; l.push(x) }\nexhale xs, ys\n",
        // What is in a list may be that list, and so may what lies in a field, in a variable that
        // a function shares, or what a function gives.
        "stick all = [[1], [2]]\nfor row in all { row.push(0) }\nexhale all\n",
        "stick all = [xs, ys]\nfor x in xs { all[0].push(x) }\nexhale xs\n",
        "stick o = {l: xs}\nfor x in xs { o.l.push(x) }\nexhale xs\n",
        "pull it() { snuff xs }\nfor x in xs { it().push(x) }\nexhale xs\n",
        "pull same(l) { snuff l }\nfor x in xs { if xs.len() < 9 { same(xs).push(x) } }\nexhale xs\n",
        "roll l = ys\npull turn() { l = xs }\nfor x in xs { l.push(x); turn() }\nexhale xs, ys\n",
        // A method, which may be a map's own function, and a function that is a value.
        "stick m = {go: pack(x) { xs.push(x); snuff x }}\nfor x in xs { if len(xs) < 9 { s += m.go(x) } }\nexhale xs, s\n",
        "stick m = {len: pack() { xs.push(0); snuff 1 }}\nfor x in xs { if len(xs) < 9 { s += m.len() } }\nexhale xs, s\n",
        "stick f = pack(x) { xs.push(x); snuff x }\nfor x in xs { if len(xs) < 9 { s += f(x) } }\nexhale xs, s\n",
        "for x in xs { [1].each(pack(y) { xs.push(y) }) }\nexhale xs\n",
        // By name, at one remove and at two.
        "pull f(l, x) { if len(l) < 9 { l.push(x) }; snuff x }\nfor x in xs { s += f(xs, x) }\nexhale xs, s\n",
        "pull g(l, x) { l[0] = x }\npull f(l, x) { g(l, x); snuff x }\nfor x in xs { s += f(xs, x) }\nexhale xs, s\n",
        "pull f(a, b, x) { a.push(x); b.push(x) }\nfor x in xs { f(ys, also, x) }\nexhale xs, ys\n",
        "pull f(l, x) { l = xs; l.push(x) }\nfor x in xs { f(ys, x) }\nexhale xs, ys\n",
        // Where an error is caught, and on the way out.
        "for x in xs { try { s += 1 % (x - 2) } ashtray e { xs.push(9) } }\nexhale xs, s\n",
        "for x in xs { try { s += x } finally { xs.pop() } }\nexhale xs, s\n",
        "for x in xs { try { if x == 2 { break } } finally { xs.push(9) } }\nexhale xs, s\n",
        "for x in xs { try { cough xs } ashtray e { e.push(x) } }\nexhale xs\n",
        // A chain, which a builtin runs, a method that asks one of the script's functions, and
        // one that a function captured.
        "for x in xs { if len(xs) < 9 { light([pack() { xs.push(x) }]) } }\nexhale xs\n",
        "for x in xs { [3, 1].sort_by(pack(y) { xs.push(y); snuff y }) }\nexhale xs\n",
        "pull made(l) { snuff pack(y) { l.push(y) } }\nstick f = made(xs)\nfor x in xs { if len(xs) < 9 { f(x) } }\nexhale xs\n",
        "pull made(l) { pull f(y) { l.push(y) }\n snuff pack() { for x in l { if len(l) < 9 { f(x) } } } }\nstick go = made(xs)\ngo()\nexhale xs\n",
        // More names than one word has room for.
        "stick a = []; stick b = []; stick c = []\nfor x in xs { a.push(x); b.push(x); c.push(x); ys.push(x) }\nexhale a, b, c, ys\n",
    ] {
        let src = format!("{LISTS}{body}");
        script_agrees_under_bodies(&src, 0);
        let (all, itself) = known(&src);
        assert_eq!(itself, 0, "{all:?}: {body}");
    }
}

/// A register whose number needs more than a byte isn't in the word for the loop, which has its
/// copy.
#[test]
fn a_loop_that_writes_through_a_far_register_has_a_copy() {
    let many: String = (0..300).map(|n| format!("stick v{n} = {n}\n")).collect();
    let body = "for x in xs { ys.push(x) }\nexhale ys, v299\n";
    for (src, walks) in [
        (format!("{LISTS}{many}{body}"), 1),
        (format!("{many}{LISTS}{body}"), 0),
    ] {
        script_agrees_under_bodies(&src, 0);
        assert_eq!(known(&src).1, walks);
    }
}

/// So many functions are looked through and no more, and a program of many small ones is
/// right either way.
#[test]
fn a_loop_that_calls_very_many_functions_has_a_copy() {
    for (n, want) in [(8, HOLDS), (40, COPIES)] {
        let mut src = String::from("pull f0(x) { snuff x }\n");
        // Side by side, and each calls another: a chain of forty is too deep for a
        // tree-walker without optimization.
        for i in 1..n {
            src += &format!("pull f{i}(x) {{ snuff f{}(x) + 1 }}\n", i / 2);
        }
        let all: Vec<String> = (1..n).map(|i| format!("f{i}(x)")).collect();
        let all = all.join(" + ");
        src += &format!("roll s = 0\nfor x in [1, 2] {{ s += {all} }}\nexhale s\n");
        script_agrees_under_bodies(&src, 0);
        assert_eq!(known(&src).0, [want], "{n} functions");
    }
}

/// `for x in R0 { }` with something behind it, which may lead back into the loop:
/// `if R4 { return R0 }; R4 = true; …`.
fn a_loop_and(behind: Instr, handler: Option<(u32, u32, u32)>) -> Module {
    let mut f = main_fn(
        6,
        vec![
            abc(Op::ITERPREP, 0, 0, 0),
            Instr::asbx(Op::ITERNEXT, 0, 4), // pc 1 -> 6
            steps(0, 1),
            abc(Op::NOP, 0, 0, 0),
            steps(0, 1),
            Instr::asbx(Op::LOOP, 0, -5), // pc 5 -> 1
            Instr::asbx(Op::TEST, 4, 3),  // pc 6 -> 10
            abc(Op::LOADBOOL, 4, 1, 0),
            steps(0, 1),
            behind, // pc 9
            ret(0),
        ],
    );
    f.arity = 1;
    f.handlers = handler.map_or(Vec::new(), |(pc_start, pc_end, handler_pc)| {
        vec![HandlerEntry {
            pc_start,
            pc_end,
            handler_pc,
            catch_reg: 5,
            finally_pc: RESERVED_U32,
        }]
    });
    module(f)
}

/// The lowering writes no loop that is entered in its middle, and a module may have one.
/// Whoever comes in there comes from where a list may have been written to.
#[test]
fn a_loop_that_is_entered_from_the_side_has_a_copy() {
    let nothing = abc(Op::NOP, 0, 0, 0);
    let asks = |m: &Module| {
        let p = program(m);
        p.ready(0, Span::default()).expect("ready");
        let proto = p.funcs.get(0).expect("loaded");
        walks::asks(&p, proto, &proto.code[0].expect("an instruction"))
    };
    assert_eq!(asks(&a_loop_and(nothing, None)), HOLDS);
    // A jump to the `iternext`.
    let back = Instr::asbx(Op::JMP, 0, -9);
    assert_eq!(asks(&a_loop_and(back, None)), COPIES);
    // To the `iterprep`: that is the beginning.
    assert_eq!(asks(&a_loop_and(Instr::asbx(Op::JMP, 0, -10), None)), HOLDS);
    // An error behind the loop that is caught in it; one from inside it, and one of the
    // loop's that is caught behind it.
    for (handler, want) in [((7, 10, 4), COPIES), ((2, 4, 4), HOLDS), ((2, 4, 7), HOLDS)] {
        assert_eq!(
            asks(&a_loop_and(nothing, Some(handler))),
            want,
            "{handler:?}"
        );
    }
}

/// `for x in R0 { append x to R0 }; return R0`. The lowering appends to a list that it's just
/// making, and a module may to any.
#[test]
fn a_loop_that_appends_to_a_list_has_a_copy() {
    let mut f = main_fn(
        5,
        vec![
            abc(Op::ITERPREP, 0, 0, 0),
            Instr::asbx(Op::ITERNEXT, 0, 3), // pc 1 -> 5
            steps(0, 1),
            abc(Op::APPENDLIST, 0, 3, 0),
            Instr::asbx(Op::LOOP, 0, -4), // pc 4 -> 1
            ret(0),
        ],
    );
    f.arity = 1;
    let list = Value::list(vec![Value::Int(1), Value::Int(2)]);
    let mut i = interp();
    i.set_max_steps(100);
    let gives = run_function(&mut i, &program(&module(f)), 0, vec![list]);
    assert_eq!(gives.expect("it ends").repr(), "[1, 2, 1, 2]");
}

/// No builtin of the catalogue writes to a list that it is given, but by a function it calls.
#[test]
fn no_builtin_writes_to_a_list() {
    let mut asked = 0;
    for b in crate::stdlib::builtin_catalogue() {
        if b.calls_back || b.effect != crate::value::Effect::Pure || b.max_args == Some(0) {
            continue;
        }
        let list = || Value::list(vec![Value::Int(3), Value::Int(1), Value::Int(2)]);
        for others in [
            vec![],
            vec![Value::Int(1)],
            vec![list()],
            vec![Value::Int(0), Value::Int(1)],
        ] {
            let given = list();
            let mut args = vec![given.clone()];
            args.extend(others);
            if b.arity_ok(args.len()) {
                drop(interp().call_builtin(b, &args, Span::default()));
                assert_eq!(given.repr(), "[3, 1, 2]", "{}", b.name);
                asked += 1;
            }
        }
    }
    assert!(asked > 50, "only {asked}");
}

/// Of a list's methods those write to it that are said to, and no others.
#[test]
fn the_methods_that_write_to_a_list_are_known() {
    let list = || Value::list(vec![Value::Int(3), Value::Int(1), Value::Int(2)]);
    let mut writes = Vec::new();
    for name in crate::stdlib::method_names(&list()) {
        let method = crate::stdlib::method(&list(), name).expect("a list has it");
        let Some(said) = crate::stdlib::writes_by_a_method(name) else {
            assert!(method.calls_back, "{name}");
            continue;
        };
        let mut is_written = false;
        for others in [
            vec![],
            vec![Value::Int(1)],
            vec![list()],
            vec![Value::Int(0), Value::Int(1)],
        ] {
            let given = list();
            let mut args = vec![given.clone()];
            args.extend(others);
            if method.arity_ok(args.len()) {
                drop(interp().call_builtin(method, &args, Span::default()));
                is_written |= given.repr() != "[3, 1, 2]";
            }
        }
        assert_eq!(is_written, said, "{name}");
        writes.extend(said.then_some(name));
    }
    assert_eq!(writes, ["push", "pop", "insert", "remove", "extend"]);
}

/// Every way there is to change a list while it's walked, each in a function of its own.
#[test]
fn what_a_loop_sees_is_what_the_list_was_when_it_began() {
    let src = include_str!("../../../tests/scripts/13-walked-lists.cig");
    script_agrees_under_bodies(src, 0);
    for budget in [100, 1_000, 5_000] {
        script_agrees_under_bodies(src, budget);
    }
}
