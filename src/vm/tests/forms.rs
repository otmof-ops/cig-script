// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Everyday forms on the fast loop: `mov` in the first tier, written
//! where the value's kind is matched; in the second tier `xs + ys` of
//! two lists, and a method of a map called by a window (`m.has("k")`),
//! which asks the map for a function under the method's name only where
//! the site does not know the map's shape. A test that says a tier ran
//! an instruction asks the tier ([`first_tier`], [`second_tier`],
//! [`quickly`]).

use super::loops::{first_tier, mixed_items, second_tier, shown};
use super::*;
use crate::stdlib::{parts_behind_another, parts_by_their_number, Alone, Parts};
use std::panic::{catch_unwind, AssertUnwindSafe};

/// `add R2, R0, R1` and a `ret`: the program and the instruction.
fn sum() -> (Rc<Program>, DecodedInstr) {
    fast_instr(3, abc(Op::ADD, 2, 0, 1), vec![ret(2)])
}

fn items_of(v: &Value) -> List {
    match v {
        Value::List(l) => List::clone(l),
        other => panic!("no list: {}", other.repr()),
    }
}

#[test]
fn the_second_tier_joins_two_lists_as_the_operator_does() {
    let (prog, d) = sum();
    let proto = prog.funcs.get(0).expect("loaded");
    let lists = [
        Vec::new(),
        vec![Value::Int(1)],
        vec![Value::str("a"), Value::Int(2)],
        mixed_items(),
    ];
    for left in &lists {
        for right in &lists {
            let (l, r) = (Value::list(left.clone()), Value::list(right.clone()));
            let want =
                crate::interp::ops::binary(BinOp::Add, l.clone(), r.clone(), Span::default())
                    .expect("joined");
            let what = format!("{} + {}", l.repr(), r.repr());
            let mut w: Box<Window> = Box::new(std::array::from_fn(|_| Value::Null));
            let mut s = vec![Value::Null; 3];
            for regs in [&mut w[..], &mut s[..]] {
                regs[0] = l.clone();
                regs[1] = r.clone();
                regs[2] = Value::str("old");
            }
            assert_eq!(second_tier(&mut *w, proto, &d), Some(1), "{what}");
            assert_eq!(second_tier(&mut s[..], proto, &d), Some(1), "{what}");
            for regs in [&w[..], &s[..]] {
                assert_eq!(regs[2].repr(), want.repr(), "{what}");
                // A list of its own, with room for exactly its items, and
                // the two it was made of as they were.
                let made = items_of(&regs[2]);
                assert!(!List::ptr_eq(&made, &items_of(&l)) && !List::ptr_eq(&made, &items_of(&r)));
                assert_eq!(made.borrow().capacity(), left.len() + right.len(), "{what}");
                assert_eq!(
                    (regs[0].repr(), regs[1].repr()),
                    (l.repr(), r.repr()),
                    "{what}"
                );
            }
        }
    }
    // One list with itself, and an item that is a list: the item is
    // shared with the new list, not copied.
    let inner = Value::list(vec![Value::Int(7)]);
    let xs = Value::list(vec![inner.clone()]);
    let mut w: Box<Window> = Box::new(std::array::from_fn(|_| Value::Null));
    (w[0], w[1]) = (xs.clone(), xs.clone());
    assert_eq!(second_tier(&mut *w, proto, &d), Some(1));
    assert_eq!(w[2].repr(), "[[7], [7]]");
    items_of(&inner).borrow_mut().push(Value::Int(8));
    assert_eq!(w[2].repr(), "[[7, 8], [7, 8]]");
    assert_eq!(
        List::strong_count(&items_of(&inner)),
        5,
        "xs, twice the sum, and two here"
    );
    // The answer may go to an operand's own register.
    let (prog_same, d_same) = fast_instr(3, abc(Op::ADD, 0, 0, 1), vec![ret(0)]);
    let proto_same = prog_same.funcs.get(0).expect("loaded");
    let mut w: Box<Window> = Box::new(std::array::from_fn(|_| Value::Null));
    w[0] = Value::list(vec![Value::Int(1)]);
    w[1] = Value::list(vec![Value::Int(2)]);
    assert_eq!(second_tier(&mut *w, proto_same, &d_same), Some(1));
    assert_eq!(shown(&w[..]), ["[1, 2]", "[2]", "null", "null"]);
}

#[test]
fn a_sum_that_is_not_of_two_lists_or_two_strings_is_left_whole() {
    let (prog, d) = sum();
    let proto = prog.funcs.get(0).expect("loaded");
    let list = || Value::list(vec![Value::Int(1)]);
    for (l, r) in [
        (list(), Value::Int(1)),
        (Value::Int(1), list()),
        (list(), Value::str("a")),
        (Value::str("a"), list()),
        (list(), Value::Null),
        (Value::map(IndexMap::new()), list()),
    ] {
        let mut w: Box<Window> = Box::new(std::array::from_fn(|_| Value::Null));
        (w[0], w[1], w[2]) = (fresh(&l), fresh(&r), Value::str("old"));
        let before = shown(&w[..]);
        assert_eq!(
            second_tier(&mut *w, proto, &d),
            None,
            "{} + {}",
            l.repr(),
            r.repr()
        );
        assert_eq!(shown(&w[..]), before);
    }
    // A list that is being changed at this moment.
    let mut w: Box<Window> = Box::new(std::array::from_fn(|_| Value::Null));
    (w[0], w[1], w[2]) = (list(), list(), Value::str("old"));
    let held = items_of(&w[1]);
    let writing = held.borrow_mut();
    assert_eq!(second_tier(&mut *w, proto, &d), None);
    assert_eq!(w[2].repr(), "\"old\"");
    drop(writing);
    assert_eq!(second_tier(&mut *w, proto, &d), Some(1));
    assert_eq!(w[2].repr(), "[1, 1]");
}

#[test]
fn lists_joined_in_a_script_are_what_the_tree_walker_joins() {
    for (src, prints) in [
        ("stick xs = [1, 2]\nroll t = []\nfor i in 0..3 {\n  t = t + xs\n}\nexhale t, xs, xs + xs, [] + [], xs + [[xs]]\n", "[1, 2, 1, 2, 1, 2] [1, 2] [1, 2, 1, 2] [] [1, 2, [[1, 2]]]\n"),
        ("roll xs = [1]\nxs = xs + xs\nxs.push(xs + [\"a\"])\nexhale xs\n", "[1, 1, [1, 1, \"a\"]]\n"),
        ("exhale \"before\"\nstick xs = [1]\nexhale xs + 1\n", "before\n"),
        ("exhale \"before\"\nstick xs = [1]\nexhale \"a\" + xs\n", "before\n"),
    ] {
        assert_eq!(script_agrees_under_bodies(src, 0), prints, "{src}");
    }
}

/// `xs.push(x)` of one item is the second tier's own: it is counted there, the list is
/// the result, and what it leaves is what the builtin leaves.
#[test]
fn one_item_is_pushed_without_a_call_of_the_builtin() {
    let slot = crate::stdlib::method_slot(&Value::list(Vec::new()), "push");
    assert_eq!(slot, Some(crate::stdlib::LIST_PUSH));
    let pushed = || PUSHES.with(std::cell::Cell::get);
    let before = pushed();
    let src = "roll xs = []\nfor i in 0..50 {\n  xs.push(i)\n}\nroll ys = xs.push([xs.len()])\nys.push(ys)\nexhale xs.len(), ys.len(), xs.push(1, 2).len(), xs[50], xs[51].len()\nfor x in xs.slice(0, 3) {\n  exhale xs.push(x) == ys, len(xs)\n}\n";
    let prints = "52 52 54 [50] 54\ntrue 55\ntrue 56\ntrue 57\n";
    assert_eq!(script_agrees_under_bodies(src, 0), prints);
    assert!(pushed() - before >= 50, "{} pushes", pushed() - before);
    // One that is being read is left to the builtin, whose error it is.
    let mut f = main_fn(2, vec![abc(Op::CALLM, 0, 0, 1), ret(0)]);
    f.constants = vec![Constant::Str("push".to_string())];
    let prog = program(&module(f));
    prog.ready(0, Span::default()).expect("ready");
    let proto = prog.funcs.get(0).expect("loaded");
    let d = proto.code[0].expect("an instruction");
    proto.hints[0].set(crate::stdlib::LIST_PUSH);
    let mut w: Box<Window> = Box::new(std::array::from_fn(|_| Value::Null));
    (w[0], w[1]) = (Value::list(vec![Value::Int(1)]), Value::Int(2));
    let held = items_of(&w[0]);
    let reading = held.borrow();
    assert_eq!(second_tier(&mut *w, proto, &d), None);
    drop(reading);
    assert_eq!(second_tier(&mut *w, proto, &d), Some(1));
    assert_eq!(shown(&w[..2]), ["[1, 2]", "2"]);
    assert_eq!(List::strong_count(&held), 2, "the register and this test");
}

/// `ms = [{a: 1}, {a: 2}, last]`, then `out.push(ms[i].has("a"))` for
/// the first `turns` of them, and `out`; and the pc of the `callm`.
fn has_of_maps(last: Instr, turns: i16) -> (Module, u32) {
    use cig_bytecode::Operand::{Const, Reg};
    let loadint = |r: u8, n: i16| Instr::asbx(Op::LOADINT, r, n);
    let code = vec![
        Instr::abx(Op::CLOSURE, 9, 0),
        loadint(1, 1),
        abc(Op::MAPOF, 6, 0, 0),
        loadint(1, 2),
        abc(Op::MAPOF, 7, 0, 0),
        last, // pc 5: R8
        abc(Op::LISTOF, 0, 2, 0),
        abc(Op::NEWLIST, 5, 0, 0),
        loadint(20, 0),
        loadint(21, turns),
        loadint(22, 1),
        Instr::asbx(Op::FORPREP, 20, 7),
        steps(1, 1),
        abc(Op::GETINDEX, 2, 0, 23),
        abc(Op::NOP, 0, 0, 0),
        Instr::abx(Op::LOADK, 3, 0), // R3 = "a"
        abc(Op::CALLM, 2, 1, 1),     // pc 16: R2 = R2.has(R3)
        abc(Op::APPENDLIST, 5, 2, 0),
        Instr::asbx(Op::FORLOOP, 20, -7),
        steps(0, 0),
        ret(5),
    ];
    let mut main = main_fn(24, code);
    main.constants = vec![
        Constant::Str("a".to_string()),
        Constant::Str("has".to_string()),
    ];
    main.lists = vec![
        vec![Const(0), Reg(1)],
        vec![Const(1), Reg(9)],
        vec![Reg(6), Reg(7), Reg(8)],
    ];
    main.children = vec![child_fn(
        "f",
        1,
        2,
        vec![Instr::asbx(Op::LOADINT, 1, 42), ret(1)],
    )];
    (module(main), 16)
}

#[test]
fn a_window_call_of_a_maps_method_asks_the_map_only_where_the_site_does_not_know_its_shape() {
    // Two maps of one shape with no `has`, then `{has: f}`: the site
    // keeps the first shape, calls the second map's own `has` without
    // looking through it, and still finds the function the third holds.
    let (m, at) = has_of_maps(abc(Op::MAPOF, 8, 1, 0), 3);
    assert_eq!(ok(&m), "[true, true, 42]");
    assert_eq!(no_quick(|| ok(&m)), "[true, true, 42]");
    let (got, answer) = quickly(&m, at, at + 1);
    assert_eq!(got.expect("ran").repr(), "[true, true, 42]");
    assert_eq!(answer, Some(0), "the function's call is the general path's");
    // The first two alone: the second is the tier's, and the site holds
    // the shape of the maps with no `has`.
    let (m, at) = has_of_maps(abc(Op::MAPOF, 8, 1, 0), 2);
    let (got, answer) = quickly(&m, at, at + 1);
    assert_eq!(got.expect("ran").repr(), "[true, true]");
    assert_eq!(answer, Some(1));
    let p = program(&m);
    run(&mut interp(), &p).expect("ran");
    let proto = p.funcs.get(0).expect("loaded");
    let kept = proto.sites[at as usize].get() as u32;
    let said: Vec<String> = crate::shape::keys(kept)
        .iter()
        .map(|k| k.to_string())
        .collect();
    assert_eq!(said, ["a"], "the shape of the maps with no `has`");
    // A third map of that very shape is a map with no `has` too.
    let (m, at) = has_of_maps(abc(Op::MAPOF, 8, 0, 0), 3);
    let (got, answer) = quickly(&m, at, at + 1);
    assert_eq!(got.expect("ran").repr(), "[true, true, true]");
    assert_eq!(answer, Some(1));
}

#[test]
fn a_functions_place_in_a_large_map_is_no_method_of_a_text() {
    // One place in the code calls `len`: of a map that has a function of that
    // name behind 65,536 others, at the very place that once read as a text's
    // `upper`, and then of a text, a list and that map again.
    let row = crate::stdlib::method_slot(&Value::str(""), "upper").map(|slot| slot & 0xffff);
    let many = 0x1_0000 + row.expect("a text has `upper`");
    let src = format!(
        "pull size(x) {{\n  snuff x.len()\n}}\nroll m = {{}}\nfor i in 0..{many} {{\n  m[\"k${{i}}\"] = i\n}}\nm.len = pack() => \"mine\"\nexhale size(m), size(\"abc\"), size([1, 2]), size(m), size(\"\")\n"
    );
    let want = walked(&src, 0);
    assert_eq!(want.0, "mine 3 2 mine 0\n");
    let ast = crate::syntax::parse(&src).expect("parses");
    let bytes = crate::lower::module_bytes(&ast, "t.cig").unwrap_or_else(|_| panic!("lowers"));
    let program = super::super::open(bytes).unwrap_or_else(|e| panic!("{}", e.message));
    let buf = Buf::default();
    let mut i = interp();
    i.set_max_steps(0);
    i.out = Box::new(buf.clone());
    let end = run_script(&mut i, &program).err();
    assert_eq!((buf.text(), ending(end, i.exit_requested)), want);
}

#[test]
fn counting_up_a_map_that_holds_itself_is_an_error_like_any_other() {
    // The error shows the entry, which is the map that is being written.
    let src = "roll m = {n: 1}\nm.me = m\ntry {\n  m.inc(\"me\")\n} ashtray e {\n  exhale e.kind, e.message\n}\nm.me = [m]\ntry {\n  m.inc(\"me\", 2)\n} ashtray e {\n  exhale e.kind, e.message\n}\nm.inc(\"n\")\nexhale m.n\n";
    assert_eq!(
        script_agrees_under_bodies(src, 0),
        "type inc: the entry at \"me\" is map, not a number ({n: 1, me: {n: 1, me: {n: 1, me: {n: 1,…)\ntype inc: the entry at \"me\" is list, not a number ([{n: 1, me: [{n: 1, me: [{n: 1, me: [{n…)\n2\n"
    );
}

#[test]
fn a_value_that_is_shown_twice_is_shown_as_it_was_each_time() {
    // One list or map in several parts of an `exhale` or of a text, with calls that
    // change it in between and another part behind. A `stick` is one value however
    // often it is read.
    let src = "pull f() {\n  stick b = {k: 1, m: 2}\n  exhale b, b.remove(\"k\"), b, b.m\n  stick l = [3, 1, 2]\n  exhale l, l.pop(), l, l.pop(), l, len(l)\n  stick t = [1]\n  snuff \"${t} ${t.push(2)} and ${t}, ${t.push(3).len()}: ${t} ${len(t)}\"\n}\nexhale f()\npull grown(x) {\n  x.push(0)\n  snuff len(x)\n}\nfor i in 0..2 {\n  stick a = [i]\n  exhale a, grown(a), a, grown(a), a, i\n}\n";
    assert_eq!(
        script_agrees_under_bodies(src, 0),
        "{k: 1, m: 2} 1 {m: 2} 2\n[3, 1, 2] 2 [3, 1] 1 [3] 1\n[1] [1, 2] and [1, 2], 3: [1, 2, 3] 3\n[0] 2 [0, 0] 3 [0, 0, 0] 0\n[1] 2 [1, 0] 3 [1, 0, 0] 1\n"
    );
}

#[test]
fn a_function_a_map_holds_under_a_methods_name_is_called_whatever_the_site_has_seen() {
    // Maps with and without a function under `has`, of shapes the site
    // has and has not met, one too large for a shape, and one that is
    // given the function after the site learned its shape.
    let src = "roll out = []\nstick plain = {k: 1, w: 2}\nstick other = {k: 1, w: 3}\nstick own = {k: 1, has: pack(key) => \"mine\"}\nstick big = {}\nfor i in 0..40 {\n  big[\"n${i}\"] = i\n}\nfor m in [plain, other, own, plain, big, own, other] {\n  out.push(m.has(\"k\"))\n}\nfor turn in 0..3 {\n  if turn == 1 {\n    plain[\"has\"] = pack(key) => \"added\"\n  }\n  out.push(plain.has(\"k\"))\n  out.push(other.get(\"w\", 0))\n  out.push(other.get(\"none\", turn))\n}\nexhale out\n";
    assert_eq!(
        script_agrees_under_bodies(src, 0),
        "[true, true, \"mine\", true, false, \"mine\", true, true, 3, 0, \"added\", 3, 1, \"added\", 3, 2]\n"
    );
}

#[test]
fn a_move_copies_a_value_of_any_kind_and_lets_go_of_what_the_register_held() {
    let builtin = interp()
        .prelude_value("len", Span::default())
        .expect("a builtin");
    let mut kinds = mixed_items();
    kinds.push(builtin);
    let olds = [
        Value::Null,
        Value::Int(3),
        Value::str("old"),
        Value::list(Vec::new()),
    ];
    for (a, b) in [(1u8, 0u8), (0, 1), (0, 2), (2, 0)] {
        let (prog, d) = fast_instr(3, abc(Op::MOV, a, b, 0), vec![ret(a)]);
        let proto = prog.funcs.get(0).expect("loaded");
        let (a, b) = (usize::from(a), usize::from(b));
        for v in &kinds {
            for old in &olds {
                let what = format!("R{a} = R{b}: {} over {}", v.repr(), old.repr());
                let mut w: Box<Window> = Box::new(std::array::from_fn(|_| Value::Null));
                let mut s = vec![Value::Null; 3];
                for regs in [&mut w[..], &mut s[..]] {
                    regs[b] = v.clone();
                    regs[a] = old.clone();
                }
                assert_eq!(first_tier(&mut *w, proto, &d), Some(1), "{what}");
                assert_eq!(first_tier(&mut s[..], proto, &d), Some(1), "{what}");
                for regs in [&w[..], &s[..]] {
                    assert_eq!(regs[a].repr(), v.repr(), "{what}");
                    assert_eq!(regs[b].repr(), v.repr(), "{what}: the source stays");
                    // The very value, not a copy of what it holds.
                    assert!(same(&regs[a], v, &mut Vec::new()), "{what}");
                    if let (Value::List(x), Value::List(y)) = (&regs[a], v) {
                        assert!(List::ptr_eq(x, y), "{what}");
                    }
                }
                // What the registers held is held by `olds` alone again,
                // and the value by its source, its two copies in each
                // set of registers, and `kinds`.
                if let Value::Str(old) = old {
                    assert_eq!(Text::count(old), 1, "{what}");
                }
                if let Value::Str(text) = v {
                    assert_eq!(Text::count(text), 5, "{what}");
                }
            }
        }
    }
}

#[test]
fn a_register_moved_to_itself_is_as_it_was_and_one_that_is_not_there_is_refused() {
    let (prog, d) = fast_instr(3, abc(Op::MOV, 1, 1, 0), vec![ret(1)]);
    let proto = prog.funcs.get(0).expect("loaded");
    let text = Value::str("kept");
    let Value::Str(held) = &text else {
        unreachable!()
    };
    let mut w: Box<Window> = Box::new(std::array::from_fn(|_| Value::Null));
    let mut s = vec![Value::Null; 3];
    (w[1], s[1]) = (text.clone(), text.clone());
    assert_eq!(first_tier(&mut *w, proto, &d), Some(1));
    assert_eq!(first_tier(&mut s[..], proto, &d), Some(1));
    assert_eq!(
        (w[1].repr(), s[1].repr()),
        ("\"kept\"".to_string(), "\"kept\"".to_string())
    );
    assert_eq!(Text::count(held), 3, "counted once a register, as before");
    // Checked registers that end before the move's: nothing is written,
    // and the general path refuses the instruction.
    let mut short = [Value::str("only")];
    assert_eq!(
        first_tier(&mut short[..], proto, &d),
        None,
        "R1 = R1 with one register"
    );
    for (a, b) in [(1u8, 0u8), (0, 1)] {
        let (prog, d) = fast_instr(3, abc(Op::MOV, a, b, 0), vec![ret(a)]);
        let proto = prog.funcs.get(0).expect("loaded");
        assert_eq!(first_tier(&mut short[..], proto, &d), None, "R{a} = R{b}");
        assert_eq!(short[0].repr(), "\"only\"");
    }
}

/// A text whose parts machine code has in registers is the one that the interpreter puts
/// together from the frame, whatever the parts are, and nobody is counted for it.
#[test]
fn a_text_made_with_no_frame_is_the_one_the_frame_gives() {
    let wide = "\u{e9}t\u{e9} ".repeat(700);
    let long = "x".repeat(3000);
    let each = [
        Value::Null,
        Value::bool(true),
        Value::Int(i64::MIN),
        Value::Int(40),
        Value::float(-0.0),
        Value::float(1e300),
        Value::str(""),
        Value::str("text"),
        Value::str(&wide),
        Value::str(&long),
        Value::list(vec![Value::Int(1), Value::str("two")]),
        Value::map(Default::default()),
    ];
    let mut main = main_fn(4, vec![abc(Op::INTERP_L, 0, 0, 0), ret(0)]);
    main.constants = vec![Constant::Str("a \u{fc}".into()), Constant::Int(-7)];
    let list = [
        Operand::Const(0),
        Operand::Reg(1),
        Operand::Const(1),
        Operand::Reg(2),
        Operand::Reg(3),
    ];
    main.lists = vec![list.to_vec()];
    let program = program(&module(main));
    let consts = &program.funcs.get(0).expect("a function").consts;
    let parts = Alone::text(0, 0).expect("a number").number();
    let parts = parts_by_their_number(parts).expect("a list");
    for x in &each {
        for y in &each {
            // Three values, none of them like another: their order is in the text.
            let z = Value::str("the last one");
            let regs = [Value::Null, x.copy(), y.copy(), z.copy()];
            let want = interpolate_list(&regs[..], consts, &list).expect("a text");
            let args = [x.copy(), y.copy(), z];
            let made = made_text(&program, parts, &args).expect("a text");
            assert_eq!(made.repr(), want.repr());
            let want = text_of(args.iter().map(Some)).expect("a text");
            let all = made_text(&program, Parts::All, &args).expect("a text");
            assert_eq!(all.repr(), want.repr());
            // One that has to be there and isn't, and none that nobody asks for.
            assert!(made_text(&program, parts, &args[..2]).is_none());
        }
    }
    for none in [(0, 1), (1, 0)] {
        let parts = Alone::text(none.0, none.1).expect("a number").number();
        let parts = parts_by_their_number(parts).expect("a list");
        assert!(made_text(&program, parts, &[]).is_none(), "{none:?}");
    }
}

/// A text that is handed over gets longer by what the same call would have made of the parts:
/// where it lies if nobody else holds it, and whoever does keeps what it was. So it is where a
/// part is that very text.
#[test]
fn a_text_that_is_handed_over_gets_longer_by_its_parts() {
    let mut main = main_fn(4, vec![abc(Op::INTERP_L, 0, 0, 0), ret(0)]);
    main.constants = vec![Constant::Str("<\u{fc}".into()), Constant::Str(">".into())];
    main.lists = vec![vec![
        Operand::Const(0),
        Operand::Reg(1),
        Operand::Const(1),
        Operand::Reg(2),
    ]];
    let program = program(&module(main));
    let number = |its: Alone| parts_behind_another(its.number()).expect("parts");
    let list = Alone::text(0, 0).and_then(Alone::behind_another);
    let list = number(list.expect("a number"));
    let all = number(Alone::TEXT_OF_ALL.behind_another().expect("a number"));
    let each = [
        Value::Null,
        Value::Int(-40),
        Value::float(0.1),
        Value::str(""),
        Value::str("a piece"),
        Value::str("\u{e9}t\u{e9}".repeat(400)),
        Value::list(vec![Value::Int(1), Value::str("two")]),
    ];
    let texts = [
        "",
        "a",
        "fifteen of them",
        "\u{e9}",
        &"sixteen or more ".repeat(300),
    ];
    for text in texts {
        for x in &each {
            for y in &each {
                let args = [x.copy(), y.copy()];
                for parts in [list, all] {
                    let more = made_text(&program, parts, &args).expect("a text").display();
                    let want = format!("{text}{more}");
                    let mut alone = Text::new(text);
                    assert!(made_longer(&program, parts, &mut alone, &args));
                    assert_eq!((&*alone, Text::count(&alone)), (want.as_str(), 1));
                    assert_eq!(Text::is_one_byte(&alone), want.is_ascii());
                    // Somebody else holds it.
                    let kept = Text::new(text);
                    let mut held = Text::clone(&kept);
                    assert!(made_longer(&program, parts, &mut held, &args));
                    assert_eq!((&*held, &*kept), (want.as_str(), text));
                    assert_eq!((Text::count(&held), Text::count(&kept)), (1, 1));
                }
            }
        }
        // One of the parts is the text itself.
        let mut own = Text::new(text);
        let args = [Value::Int(7), Value::Str(Text::clone(&own))];
        assert!(made_longer(&program, all, &mut own, &args));
        assert_eq!(&*own, format!("{text}7{text}").as_str());
    }
    let mut text = Text::new("as it was");
    let none = number(
        Alone::text(1, 0)
            .and_then(Alone::behind_another)
            .expect("a number"),
    );
    assert!(!made_longer(&program, none, &mut text, &[]));
    assert!(!made_longer(&program, list, &mut text, &[Value::Null]));
    assert_eq!((&*text, Text::count(&text)), ("as it was", 1));
}

/// Where the value under a key lies, for machine code to read it and to write another one: in
/// a row, in a table and in one that lost keys. For a write a key that isn't there is made.
#[test]
fn the_value_under_a_key_lies_where_the_map_has_it() {
    use cig_native::{ByKey, Lies};
    // (`Lies` compares and prints as what lies there does, and a value does neither.)
    let at_key = |how: ByKey, on: &Value, key: &Value| {
        let lies = <BodyHost<'_, '_, '_> as Host>::at_key(how, on, key);
        match lies {
            Lies::At(value) => Ok(value),
            Lies::Nowhere => Err("nowhere"),
            Lies::AnotherWay => Err("another way"),
        }
    };
    for n in [0, 3, 9, 40, 1000] {
        let mut entries = crate::shape::Entries::new();
        for i in 0..n {
            entries.insert(Text::from(format!("k{i}").as_str()), Value::Int(i));
        }
        for i in (0..n).filter(|i| i % 5 == 3) {
            entries.shift_remove(&format!("k{i}"));
        }
        let on = Value::record(entries);
        let Value::Map(map) = &on else { unreachable!() };
        let len = map.borrow().len();
        for i in 0..n + 1 {
            let key = Value::str(format!("k{i}"));
            let there = map.borrow().get(&format!("k{i}")).map(std::ptr::from_ref);
            let want = there.ok_or("nowhere");
            for how in [ByKey::Item, ByKey::Has, ByKey::Get] {
                assert_eq!(at_key(how, &on, &key), want, "k{i} of {n}");
            }
        }
        assert_eq!(map.borrow().len(), len, "nobody made one");
        for (how, name, first) in [(ByKey::Set, "x", "null"), (ByKey::Inc, "y", "0")] {
            let made = at_key(how, &on, &Value::str(name));
            let there = map.borrow().get(name).map(std::ptr::from_ref);
            assert_eq!(made, there.ok_or("nowhere"), "{name} of {n}");
            let is = map.borrow().get(name).map(Value::repr);
            assert_eq!(is.as_deref(), Some(first), "{name} of {n}");
            // It's there now, and isn't made again.
            assert_eq!(at_key(how, &on, &Value::str(name)), made);
        }
        assert_eq!(map.borrow().len(), len + 2);
    }
    // A function of its own under a method's name is called in its place.
    let mut entries = crate::shape::Entries::new();
    let builtin = Value::Builtin(Rc::new(*crate::stdlib::builtin_catalogue()[0]));
    entries.insert(Text::from("has"), builtin);
    let on = Value::record(entries);
    let key = Value::str("has");
    assert_eq!(at_key(ByKey::Has, &on, &key), Err("another way"));
    assert!(at_key(ByKey::Get, &on, &key).is_ok());
    assert!(at_key(ByKey::Item, &on, &key).is_ok());
    // What is no map, and what is no text.
    assert_eq!(at_key(ByKey::Item, &key, &key), Err("another way"));
    assert_eq!(at_key(ByKey::Item, &on, &Value::Int(1)), Err("another way"));
}

/// An item is lent by the index that a script writes, from the end as well, however the list's items lie.
/// Where the script gets an error there is none.
#[test]
fn an_item_is_lent_by_the_index_that_a_script_writes() {
    let kinds = [
        [Value::Int(4), Value::Int(-5), Value::Int(6)],
        [Value::float(0.5), Value::float(-0.0), Value::float(2.25)],
        [Value::bool(true), Value::bool(false), Value::bool(true)],
        [Value::str("a text"), Value::Null, Value::Int(1)],
    ];
    for items in kinds {
        let list = Value::list(items.to_vec());
        let end = items.len() as i64;
        for index in (-end - 1..=end).chain([i64::MIN, i64::MAX]) {
            let is_there = (-end..end).contains(&index);
            let item = is_there.then(|| &items[index.rem_euclid(end) as usize]);
            let lent = <BodyHost<'_, '_, '_> as Host>::item_of(&list, index);
            let item = item.map(cig_native::value::taken_apart);
            assert_eq!(lent, item, "{} at {index}", list.repr());
        }
    }
}

/// A list that machine code takes for one of values is one from then on, with the room that it asks
/// for, and has what it had.
#[test]
fn a_list_is_made_one_of_values_where_machine_code_asks_for_it() {
    let before = crate::drops::alive();
    let texts = vec![Value::str("a"), Value::Null];
    let ints = (0..40).map(Value::Int).collect();
    let floats = vec![Value::float(0.5), Value::float(-0.0)];
    let bools = vec![Value::bool(true); 100];
    for items in [Vec::new(), texts, ints, floats, bools] {
        for more in [0, 1, 7, 200] {
            let list = Value::list(items.clone());
            let other = list.clone();
            let (Value::List(held), said) = (&list, list.repr()) else {
                unreachable!()
            };
            for _ in 0..2 {
                let at = <BodyHost<'_, '_, '_> as Host>::made_plain(&list, more);
                assert!(!held.is_of_numbers() && held.room() >= items.len() + more as usize);
                assert_eq!(at, held.items().as_ptr() as u64);
            }
            assert_eq!((list.repr(), other.repr()), (said.clone(), said));
        }
    }
    assert_eq!(crate::drops::alive(), before);
}

/// An item that machine code hands over goes behind the others, or in the place of one, as a script's
/// would, whatever the list has by then. Where there is no such place it's given back.
#[test]
fn an_item_that_machine_code_hands_over_goes_where_a_scripts_would() {
    let before = crate::drops::alive();
    let one_of_each = || {
        let list = Value::list(vec![Value::str("in a list")]);
        let numbers = [Value::Int(3), Value::float(0.5), Value::bool(true)];
        let others = [Value::str("a text"), Value::Null, list];
        numbers.into_iter().chain(others).collect::<Vec<Value>>()
    };
    for (first, other) in (0..36).map(|n| (n / 6, n % 6)) {
        let (list, mut twin) = (Value::list(Vec::new()), Vec::new());
        for n in 0..40i64 {
            let value = |every: i64| {
                let is_other = n % every == every - 1;
                one_of_each().swap_remove(if is_other { other } else { first })
            };
            <BodyHost<'_, '_, '_> as Host>::append(&list, value(7));
            twin.push(value(7));
            for index in [0, -1, n / 2, -n - 1, n + 1, -n - 2, i64::MIN] {
                let at = normalize_index(index, twin.len());
                let put = <BodyHost<'_, '_, '_> as Host>::put_over(&list, index, value(5));
                match at.and_then(|at| twin.get_mut(at)) {
                    Some(item) => {
                        assert!(put.is_ok(), "{index} of {}", n + 1);
                        *item = value(5);
                    }
                    None => assert!(put.is_err_and(|back| back.equals(&value(5)))),
                }
            }
            assert_eq!(list.repr(), Value::list(twin.clone()).repr());
        }
        // Numbers of one kind lie as such as long as nothing else came.
        let Value::List(held) = &list else {
            unreachable!()
        };
        assert_eq!(held.is_of_numbers(), first < 3 && first == other);
    }
    // Nobody has a list open while a body runs. If somebody reads it all the same, this is the error
    // that it is for everybody, and no item gets lost.
    for list in [Value::Int(1), Value::Null].map(|item| Value::list(vec![item])) {
        let Value::List(held) = &list else {
            unreachable!()
        };
        let (reading, was) = (held.look(), list.repr());
        let puts: [&dyn Fn(); 2] = [
            &|| <BodyHost<'_, '_, '_> as Host>::append(&list, Value::str("more")),
            &|| {
                drop(<BodyHost<'_, '_, '_> as Host>::put_over(
                    &list,
                    0,
                    Value::str("new"),
                ))
            },
        ];
        for puts in puts {
            assert!(catch_unwind(AssertUnwindSafe(puts)).is_err());
        }
        drop(reading);
        assert_eq!(list.repr(), was);
    }
    assert_eq!(crate::drops::alive(), before);
}

/// Machine code asks for room in a list and puts the item there itself. The items stay as they
/// were, a list that grows by one at a time asks seldom, and nothing is left behind.
#[test]
fn a_list_gets_room_for_an_item_that_machine_code_puts_there() {
    use cig_native::{by_hand, value as laid};
    let before = crate::drops::alive();
    for n in [0usize, 1, 3, 4, 5, 100] {
        // With no room behind them.
        let mut items = crate::value::new_list(n);
        for i in 0..n {
            let Some(items) = crate::value::List::get_mut(&mut items) else {
                panic!("nobody else holds it")
            };
            items.push(Value::list(vec![Value::Int(i as i64)]));
        }
        let list = Value::List(items);
        let was = list.repr();
        let Value::List(held) = &list else {
            unreachable!()
        };
        // The block's address has a holder of its own, as a register's has.
        let block = crate::value::List::given_up(held.clone());
        let mut asked = 0;
        for more in 0..200u64 {
            let room = || <BodyHost<'_, '_, '_> as Host>::make_room(&list);
            asked += u32::from(by_hand::pushes(block, (laid::INT, more), room));
            assert_eq!(held.borrow().len() as u64, n as u64 + more + 1);
        }
        assert!((2..=8).contains(&asked), "{asked} times for 200 items");
        let numbers: Vec<String> = (0..200).map(|i| i.to_string()).collect();
        let was = was.strip_prefix('[').and_then(|w| w.strip_suffix(']'));
        let was = was.expect("a list");
        let comma = if n == 0 { "" } else { ", " };
        assert_eq!(list.repr(), format!("[{was}{comma}{}]", numbers.join(", ")));
        let mut register = Value::Null;
        let at = std::ptr::from_mut(&mut register).cast();
        by_hand::puts(at, 0, (laid::LIST, block));
        assert!(matches!(&register, Value::List(it) if crate::value::List::ptr_eq(it, held)));
    }
    assert_eq!(crate::drops::alive(), before);
}
