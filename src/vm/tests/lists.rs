// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! The list forms (`callm.l`, `callb.l`, `interp.l`, `listof`, `mapof`)
//! on the VM, by modules written by hand: each form with a register and
//! a constant in each place, on the fast path's second tier, on the
//! general path, through a body's host, under a recording and in a
//! function with cells. A test that says which path ran an instruction
//! asks the path ([`quickly`]'s answer), and does not infer it.

use super::*;
use cig_bytecode::Operand::{self, Const, Reg};

/// The pieces of a top level that runs one list form.
struct Form {
    consts: Vec<Constant>,
    lists: Vec<Vec<Operand>>,
    /// What sets the registers up, before the loop.
    before: Vec<Instr>,
    form: Instr,
    /// The register returned.
    out: u8,
}

fn s(text: &str) -> Constant {
    Constant::Str(text.to_string())
}

fn loadk(r: u8, k: u16) -> Instr {
    Instr::abx(Op::LOADK, r, k)
}

fn loadint(r: u8, n: i16) -> Instr {
    Instr::asbx(Op::LOADINT, r, n)
}

/// A top level of 24 registers that runs `form` twice, in a loop of two
/// turns (`R20..=R23` are the loop's), and returns `R(out)`; and the
/// form's pc. Twice, so that a `callm.l`, whose site learns its method
/// from the general path at its first call, is the second tier's at its
/// second: the answer [`quickly`] gives is the last turn's.
fn twice(f: Form) -> (Module, u32) {
    let mut code = f.before;
    let at = code.len() as u32 + 5;
    code.extend([
        loadint(20, 0),
        loadint(21, 2),
        loadint(22, 1),
        Instr::asbx(Op::FORPREP, 20, 3),
        steps(1, 1),
        f.form,
        Instr::asbx(Op::FORLOOP, 20, -3),
        steps(0, 0),
        ret(f.out),
    ]);
    let mut main = main_fn(24, code);
    main.constants = f.consts;
    main.lists = f.lists;
    (module(main), at)
}

/// `m`, a module of [`twice`], returning its registers `R0..=R4` in a map
/// (`r0`, ..) in place of its answer.
fn kept(m: &Module) -> Module {
    let mut m = m.clone();
    let f = &mut m.main;
    let end = f.instrs.len() - 1;
    let first = f.constants.len() as u16;
    let mut tail = vec![abc(Op::NEWMAP, 10, 5, 0)];
    for r in 0..5u8 {
        f.constants.push(s(&format!("r{r}")));
        tail.push(loadk(11, first + u16::from(r)));
        tail.push(abc(Op::INSERTMAP, 10, 11, r));
    }
    tail.push(ret(10));
    f.instrs.splice(end.., tail);
    f.lines = main_fn(24, f.instrs.clone()).lines;
    m
}

/// What `m` returns on every machine and in every style, and what the
/// host answered the last time a body asked it to run the instruction at
/// `at` the quick way: 1 it ran in the second tier, 0 the general path
/// ran it, 2 it raised in the tier.
fn ran(m: &Module, at: u32) -> (String, Option<u32>) {
    let want = ok(m);
    let (got, answer) = quickly(m, at, at + 1);
    assert_eq!(got.expect("ran").repr(), want);
    (want, answer)
}

fn callm(a: u8, k: u8, l: u8) -> Instr {
    abc(Op::CALLM_L, a, k, l)
}

fn callb(a: u8, name: &str, l: u8) -> Instr {
    abc(Op::CALLB_L, a, catalogue_index(name) as u8, l)
}

#[test]
fn each_form_reads_a_register_and_a_constant_in_each_place() {
    // K0..: the names and the values; R0 "abc", R1 "a", R2 7, R3 a map
    // {k: 1}, R4 a list [1, 2].
    let consts = || {
        vec![
            s("abc"),
            s("a"),
            Constant::Int(7),
            s("k"),
            s("len"),
            s("starts_with"),
            s("get"),
            s("contains"),
            Constant::Float(2.5),
            Constant::Bool(true),
        ]
    };
    let before = || {
        vec![
            loadk(0, 0),
            loadk(1, 1),
            loadint(2, 7),
            abc(Op::NEWMAP, 3, 1, 0),
            loadk(5, 3),
            loadint(6, 1),
            abc(Op::INSERTMAP, 3, 5, 6),
            abc(Op::NEWLIST, 4, 2, 0),
            abc(Op::APPENDLIST, 4, 6, 0),
            loadint(6, 2),
            abc(Op::APPENDLIST, 4, 6, 0),
            loadint(6, 0),
        ]
    };
    let max = catalogue_index("math.max") as u8;
    let rows: Vec<(&str, Instr, Vec<Operand>, &str)> = vec![
        // callm.l: the receiver, then the arguments.
        ("x.len()", callm(9, 4, 0), vec![Reg(0)], "3"),
        ("\"abc\".len()", callm(9, 4, 0), vec![Const(0)], "3"),
        ("xs.len()", callm(9, 4, 0), vec![Reg(4)], "2"),
        (
            "x.starts(\"a\")",
            callm(9, 5, 0),
            vec![Reg(0), Const(1)],
            "true",
        ),
        (
            "\"abc\".starts(y)",
            callm(9, 5, 0),
            vec![Const(0), Reg(1)],
            "true",
        ),
        ("x.starts(y)", callm(9, 5, 0), vec![Reg(0), Reg(1)], "true"),
        ("y.starts(x)", callm(9, 5, 0), vec![Reg(1), Reg(0)], "false"),
        (
            "m.get(\"k\", 0)",
            callm(9, 6, 0),
            vec![Reg(3), Const(3), Reg(6)],
            "1",
        ),
        (
            "m.get(y, 7)",
            callm(9, 6, 0),
            vec![Reg(3), Reg(1), Const(2)],
            "7",
        ),
        (
            "xs.contains(7)",
            callm(9, 7, 0),
            vec![Reg(4), Const(2)],
            "false",
        ),
        // callb.l: the arguments.
        ("len(x)", callb(9, "len", 0), vec![Reg(0)], "3"),
        ("len(\"abc\")", callb(9, "len", 0), vec![Const(0)], "3"),
        ("str(7)", callb(9, "str", 0), vec![Const(2)], "\"7\""),
        ("str(n)", callb(9, "str", 0), vec![Reg(2)], "\"7\""),
        (
            "math.max(n, 2.5)",
            abc(Op::CALLB_L, 9, max, 0),
            vec![Reg(2), Const(8)],
            "7",
        ),
        (
            "math.max(2.5, n)",
            abc(Op::CALLB_L, 9, max, 0),
            vec![Const(8), Reg(2)],
            "7",
        ),
        (
            "math.max(n, 0, n)",
            abc(Op::CALLB_L, 9, max, 0),
            vec![Reg(2), Reg(6), Reg(2)],
            "7",
        ),
        (
            "math.max(n, n)",
            abc(Op::CALLB_L, 9, max, 0),
            vec![Reg(2), Reg(2)],
            "7",
        ),
        ("x.starts(x)", callm(9, 5, 0), vec![Reg(0), Reg(0)], "true"),
        (
            "math.max(7, 7)",
            abc(Op::CALLB_L, 9, max, 0),
            vec![Const(2), Const(2)],
            "7",
        ),
        (
            "math.max of five",
            abc(Op::CALLB_L, 9, max, 0),
            vec![Reg(6), Const(8), Reg(2), Const(2), Reg(6)],
            "7",
        ),
        // interp.l: the parts.
        (
            "\"a={x}.{n}\"",
            abc(Op::INTERP_L, 9, 0, 0),
            vec![Const(1), Reg(0), Const(3), Reg(2)],
            "\"aabck7\"",
        ),
        (
            "\"{x}\"",
            abc(Op::INTERP_L, 9, 0, 0),
            vec![Reg(0)],
            "\"abc\"",
        ),
        (
            "\"{xs}{true}\"",
            abc(Op::INTERP_L, 9, 0, 0),
            vec![Reg(4), Const(9)],
            "\"[1, 2]true\"",
        ),
        (
            "a literal part alone",
            abc(Op::INTERP_L, 9, 0, 0),
            vec![Const(2)],
            "\"7\"",
        ),
        // listof: the items.
        (
            "[x, 7]",
            abc(Op::LISTOF, 9, 0, 0),
            vec![Reg(0), Const(2)],
            "[\"abc\", 7]",
        ),
        (
            "[7, x]",
            abc(Op::LISTOF, 9, 0, 0),
            vec![Const(2), Reg(0)],
            "[7, \"abc\"]",
        ),
        ("[xs]", abc(Op::LISTOF, 9, 0, 0), vec![Reg(4)], "[[1, 2]]"),
        ("[2.5]", abc(Op::LISTOF, 9, 0, 0), vec![Const(8)], "[2.5]"),
        // mapof: a key and a value in turn.
        (
            "{k: x, a: 7}",
            abc(Op::MAPOF, 9, 0, 0),
            vec![Const(3), Reg(0), Const(1), Const(2)],
            "{k: \"abc\", a: 7}",
        ),
        (
            "{a: 2.5}",
            abc(Op::MAPOF, 9, 0, 0),
            vec![Const(1), Const(8)],
            "{a: 2.5}",
        ),
        (
            "{k: xs}",
            abc(Op::MAPOF, 9, 0, 0),
            vec![Const(3), Reg(4)],
            "{k: [1, 2]}",
        ),
    ];
    let n = rows.len();
    for (what, form, list, want) in rows {
        let (m, at) = twice(Form {
            consts: consts(),
            lists: vec![list],
            before: before(),
            form,
            out: 9,
        });
        let (got, answer) = ran(&m, at);
        assert_eq!(got, want, "{what}");
        // (One row names a register twice in a call: copies, in the tier.)
        assert_eq!(answer, Some(1), "{what}: the second tier's to run");
        // The operands are where they were: a call moves a register's
        // value out for as long as the builtin runs, and puts it back.
        let Ok(Value::Map(names)) = exec(&kept(&m)) else {
            panic!("{what}: no registers");
        };
        let names = names.borrow();
        let held = |r: &str| names.get(r).map(Value::repr).unwrap_or_default();
        assert_eq!(
            (held("r0"), held("r1"), held("r2"), held("r3"), held("r4")),
            (
                "\"abc\"".to_string(),
                "\"a\"".to_string(),
                "7".to_string(),
                "{k: 1}".to_string(),
                "[1, 2]".to_string()
            ),
            "{what}"
        );
        // And with every call and return left to the general path.
        assert_eq!(no_quick(|| ok(&m)), want, "{what}");
    }
    assert_eq!(n, 32);
}

/// A form whose answer goes to a register its list names: what it is,
/// its constants, what sets the registers up, the form, its list, and
/// what two turns of it leave (empty: it raises).
type OwnRow = (
    &'static str,
    Vec<Constant>,
    Vec<Instr>,
    Instr,
    Vec<Operand>,
    &'static str,
);

#[test]
fn the_answer_may_go_to_an_operands_own_register() {
    // Each form twice over, its answer into a register its list names:
    // every operand is read before `R(A)` is written.
    let rows: Vec<OwnRow> = vec![
        (
            "s = s.trim()",
            vec![s(" ab "), s("trim")],
            vec![loadk(0, 0)],
            callm(0, 1, 0),
            vec![Reg(0)],
            "\"ab\"",
        ),
        (
            "s = s.repeat(2)",
            vec![s("ab"), s("repeat"), Constant::Int(2)],
            vec![loadk(0, 0)],
            callm(0, 1, 0),
            vec![Reg(0), Const(2)],
            "\"abababab\"",
        ),
        (
            "n = n.repeat(n) with the count its own register",
            vec![s("ab"), s("repeat")],
            vec![loadk(1, 0), loadint(0, 2)],
            callm(0, 1, 0),
            vec![Reg(1), Reg(0)],
            // The first turn makes "abab" of 2; the second has no count.
            "",
        ),
        (
            "s = str(s)",
            vec![],
            vec![loadint(0, 7)],
            callb(0, "str", 0),
            vec![Reg(0)],
            "\"7\"",
        ),
        (
            "s = \"{s}!{s}\"",
            vec![s("a"), s("!")],
            vec![loadk(0, 0)],
            abc(Op::INTERP_L, 0, 0, 0),
            vec![Reg(0), Const(1), Reg(0)],
            "\"a!a!a!a\"",
        ),
        (
            "xs = [xs, 1]",
            vec![Constant::Int(1)],
            vec![abc(Op::NEWLIST, 0, 0, 0)],
            abc(Op::LISTOF, 0, 0, 0),
            vec![Reg(0), Const(0)],
            "[[[], 1], 1]",
        ),
        (
            "t = {a: t, b: t}",
            vec![s("a"), s("b")],
            vec![loadint(0, 3)],
            abc(Op::MAPOF, 0, 0, 0),
            vec![Const(0), Reg(0), Const(1), Reg(0)],
            "{a: {a: 3, b: 3}, b: {a: 3, b: 3}}",
        ),
    ];
    for (what, consts, before, form, list, want) in rows {
        let (m, at) = twice(Form {
            consts,
            lists: vec![list],
            before,
            form,
            out: 0,
        });
        if want.is_empty() {
            // `"ab".repeat("abab")`: a type error at the form, on every
            // machine alike, with the first turn's answer in the register.
            let e = err(&m);
            assert_eq!(at_pc(&e), Some(at), "{what}");
            let general = no_quick(|| err(&m));
            assert_eq!((&e.code, &e.message), (&general.code, &general.message));
            continue;
        }
        assert_eq!(ran(&m, at).0, want, "{what}");
        assert_eq!(no_quick(|| ok(&m)), want, "{what}");
    }
}

/// The window form of a builtin or a method call on `values` (each a
/// constant loaded into the window), and the list form of the same call
/// on a list of those constants: each raises, and they raise alike.
fn raised_alike(method: Option<&str>, builtin: &str, values: Vec<Constant>) -> (Diagnostic, u32) {
    let n = values.len() as u8;
    let mut consts = values;
    let name = consts.len() as u8;
    consts.push(s(method.unwrap_or("-")));
    // The window: `R1..` for a builtin's arguments, `R0..` for a method's
    // receiver and arguments.
    let first = u8::from(method.is_none());
    let mut code: Vec<Instr> = (0..n).map(|i| loadk(first + i, u16::from(i))).collect();
    code.push(match method {
        Some(_) => abc(Op::CALLM, 0, name, n - 1),
        None => abc(Op::CALLB, 0, catalogue_index(builtin) as u8, n),
    });
    let window_at = code.len() as u32 - 1;
    code.push(ret(0));
    let mut window = main_fn(8, code);
    window.constants = consts.clone();
    let window = err(&module(window));
    assert_eq!(at_pc(&window), Some(window_at));
    let list: Vec<Operand> = (0..u16::from(n)).map(Const).collect();
    let (m, at) = twice(Form {
        consts,
        lists: vec![list],
        before: Vec::new(),
        form: match method {
            Some(_) => callm(0, name, 0),
            None => callb(0, builtin, 0),
        },
        out: 0,
    });
    let listed = err(&m);
    assert_eq!(
        (&listed.code, listed.kind, &listed.message, &listed.hint),
        (&window.code, window.kind, &window.message, &window.hint)
    );
    assert_eq!(at_pc(&listed), Some(at), "raised at the form");
    let general = no_quick(|| err(&m));
    assert_eq!(
        (&general.code, &general.message),
        (&listed.code, &listed.message)
    );
    let (got, answer) = quickly(&m, at, at + 1);
    let e = got.err().expect("raised");
    assert_eq!(
        (&e.code, &e.message, e.line),
        (&listed.code, &listed.message, listed.line)
    );
    (listed, answer.expect("the body asked"))
}

#[test]
fn a_form_raises_what_its_window_form_raises_where_it_stands() {
    // A builtin that raises, in the tier: the host says so (2).
    let (e, answer) = raised_alike(None, "len", vec![Constant::Int(3)]);
    assert!(e.message.contains("len"), "{}", e.message);
    assert_eq!(answer, 2);
    // A wrong count of arguments to a builtin: its own arity error, which
    // the tier leaves to the general path.
    let (e, answer) = raised_alike(None, "len", vec![s("a"), s("b")]);
    assert_eq!(e.message, "len expects 1 argument, got 2");
    assert_eq!(answer, 0);
    // A method the receiver's type has not: `E404`, the general path's.
    let (e, answer) = raised_alike(Some("nope"), "", vec![s("a")]);
    assert_eq!(e.code, "E404");
    assert_eq!(answer, 0);
    let (e, answer) = raised_alike(Some("len"), "", vec![Constant::Int(7)]);
    assert_eq!(e.code, "E404");
    assert_eq!(answer, 0);
    // A wrong count of arguments to a method: worded without its receiver.
    let (e, answer) = raised_alike(Some("len"), "", vec![s("a"), s("b")]);
    assert_eq!(e.message, ".len() expects 1 argument, got 2");
    assert_eq!(answer, 0);
    // A method that raises on what it is given. The first call is the
    // general path's (the site knows no method yet), and it raises.
    let (e, answer) = raised_alike(Some("repeat"), "", vec![s("a"), s("b")]);
    assert!(e.message.contains("repeat"), "{}", e.message);
    assert_eq!(answer, 0);
}

#[test]
fn a_method_that_raises_in_the_tier_raises_at_the_form() {
    // `x.repeat(n)` with `n` 1 on the first turn and "b" on the second:
    // the site has learned `repeat` by then, so the tier calls it, and
    // the method's own error comes back as the general path raises it.
    let (m, at) = twice(Form {
        consts: vec![s("a"), s("repeat"), s("b")],
        lists: vec![vec![Const(0), Reg(1)]],
        before: vec![loadint(1, 1), abc(Op::MOV, 2, 1, 0)],
        form: callm(1, 1, 0),
        out: 1,
    });
    let e = err(&m);
    assert_eq!(at_pc(&e), Some(at));
    let general = no_quick(|| err(&m));
    assert_eq!(
        (&e.code, &e.message, e.span),
        (&general.code, &general.message, general.span)
    );
    let (got, answer) = quickly(&m, at, at + 1);
    assert_eq!(got.err().expect("raised").message, e.message);
    assert_eq!(answer, Some(2), "raised in the tier");
}

#[test]
fn a_function_a_map_holds_under_the_methods_name_is_called_instead() {
    // `m = {len: pull() => 42}; m.len()`, twice: the map's own `len`
    // would say 1. The site learns the map's method at the first call,
    // and the tier still leaves the call to the general path.
    let (mut m, at) = twice(Form {
        consts: vec![s("len")],
        lists: vec![vec![Const(0), Reg(1)], vec![Reg(0)]],
        before: vec![Instr::abx(Op::CLOSURE, 1, 0), abc(Op::MAPOF, 0, 0, 0)],
        form: callm(2, 0, 1),
        out: 2,
    });
    m.main.children = vec![child_fn("f", 0, 1, vec![loadint(0, 42), ret(0)])];
    let (got, answer) = ran(&m, at);
    assert_eq!(got, "42");
    assert_eq!(
        answer,
        Some(0),
        "the general path's, whatever the site holds"
    );
    // The map without the function: its own method, the tier's.
    let (m, at) = twice(Form {
        consts: vec![s("len")],
        lists: vec![vec![Const(0), Reg(1)], vec![Reg(0)]],
        before: vec![loadint(1, 5), abc(Op::MAPOF, 0, 0, 0)],
        form: callm(2, 0, 1),
        out: 2,
    });
    assert_eq!(ran(&m, at), ("1".to_string(), Some(1)));
}

/// `ms = [{a: 1}, {a: 2}, last]`, then `out.push(ms[i].len())` for the
/// first `turns` of them, and `out`; and the pc of the `callm.l`.
fn lens_of_maps(last: Instr, turns: i16) -> (Module, u32) {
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
        Instr::asbx(Op::FORPREP, 20, 6),
        steps(1, 1),
        abc(Op::GETINDEX, 2, 0, 23),
        abc(Op::NOP, 0, 0, 0),
        callm(3, 1, 3), // pc 15
        abc(Op::APPENDLIST, 5, 3, 0),
        Instr::asbx(Op::FORLOOP, 20, -6),
        steps(0, 0),
        ret(5),
    ];
    let mut main = main_fn(24, code);
    main.constants = vec![s("a"), s("len")];
    main.lists = vec![
        vec![Const(0), Reg(1)],
        vec![Const(1), Reg(9)],
        vec![Reg(6), Reg(7), Reg(8)],
        vec![Reg(2)],
    ];
    main.children = vec![child_fn("f", 0, 1, vec![loadint(0, 42), ret(0)])];
    (module(main), 15)
}

#[test]
fn a_site_that_knows_a_shape_has_no_such_key_looks_through_a_map_of_another() {
    // Two maps of one shape with no `len`, then `{len: f}`: the site
    // keeps the first shape, calls the second map's own `len` without
    // looking through it, and still finds the function the third holds.
    let (m, at) = lens_of_maps(abc(Op::MAPOF, 8, 1, 0), 3);
    assert_eq!(ok(&m), "[1, 1, 42]");
    assert_eq!(no_quick(|| ok(&m)), "[1, 1, 42]");
    let (got, answer) = quickly(&m, at, at + 1);
    assert_eq!(got.expect("ran").repr(), "[1, 1, 42]");
    assert_eq!(answer, Some(0), "the function's call is the general path's");
    // The first two alone: the second is the tier's, by the shape kept.
    let (m, at) = lens_of_maps(abc(Op::MAPOF, 8, 1, 0), 2);
    let (got, answer) = quickly(&m, at, at + 1);
    assert_eq!(got.expect("ran").repr(), "[1, 1]");
    assert_eq!(answer, Some(1));
    let p = program(&m);
    let Value::List(lens) = run(&mut interp(), &p).expect("ran") else {
        panic!("no list");
    };
    assert_eq!(lens.borrow().len(), 2);
    let proto = p.funcs.get(0).expect("loaded");
    let kept = proto.sites[at as usize].get() as u32;
    let said: Vec<String> = crate::shape::keys(kept)
        .iter()
        .map(|k| k.to_string())
        .collect();
    assert_eq!(said, ["a"], "the shape of the maps with no `len`");
    // A third map of that very shape is a map with no `len` too.
    let (m, at) = lens_of_maps(abc(Op::MAPOF, 8, 0, 0), 3);
    let (got, answer) = quickly(&m, at, at + 1);
    assert_eq!(got.expect("ran").repr(), "[1, 1, 1]");
    assert_eq!(answer, Some(1));
}

#[test]
fn a_builtin_that_calls_back_is_the_general_paths() {
    // `xs.map(f)` with `f` a pull that adds one: the tier calls no
    // builtin that can run the VM again.
    let (mut m, at) = twice(Form {
        consts: vec![s("map"), Constant::Int(1), Constant::Int(2)],
        lists: vec![vec![Const(1), Const(2)], vec![Reg(0), Reg(1)]],
        before: vec![abc(Op::LISTOF, 0, 0, 0), Instr::abx(Op::CLOSURE, 1, 0)],
        form: callm(0, 0, 1),
        out: 0,
    });
    let mut inc = child_fn("inc", 1, 2, vec![abc(Op::ADDK, 1, 0, 0), ret(1)]);
    inc.constants = vec![Constant::Int(1)];
    m.main.children = vec![inc];
    let (got, answer) = ran(&m, at);
    assert_eq!(got, "[3, 4]");
    assert_eq!(answer, Some(0), "never the tier's");
    // A callback that raises: at the form, and the list is as it was.
    let (mut m, at) = twice(Form {
        consts: vec![s("map"), Constant::Int(1), s("x")],
        lists: vec![vec![Const(1), Const(2)], vec![Reg(0), Reg(1)]],
        before: vec![abc(Op::LISTOF, 0, 0, 0), Instr::abx(Op::CLOSURE, 1, 0)],
        form: callm(2, 0, 1),
        out: 0,
    });
    let mut inc = child_fn("inc", 1, 2, vec![abc(Op::ADDK, 1, 0, 0), ret(1)]);
    inc.constants = vec![Constant::Int(1)];
    m.main.children = vec![inc];
    let e = err(&m);
    assert_eq!(e.code, "E403");
    let general = no_quick(|| err(&m));
    assert_eq!((&e.code, &e.message), (&general.code, &general.message));
    let _ = at;
}

/// A top level whose `R1` carries a cell holding 9 over a register that
/// still holds 5, then `form` on `lists`, and `R(out)` returned.
fn with_a_cell(consts: Vec<Constant>, lists: Vec<Vec<Operand>>, form: Instr, out: u8) -> Module {
    let mut main = main_fn(
        6,
        vec![
            loadint(1, 5),
            abc(Op::CELLNEW, 1, 0, 0),
            loadint(1, 9),
            loadint(2, 4),
            form,
            ret(out),
        ],
    );
    main.constants = consts;
    main.lists = lists;
    module(main)
}

#[test]
fn a_register_with_a_cell_is_read_and_written_through_it() {
    let consts = || vec![s("k"), s("len"), s("abc")];
    let rows: Vec<(&str, Instr, Vec<Operand>, &str)> = vec![
        (
            "[c, 4]",
            abc(Op::LISTOF, 3, 0, 0),
            vec![Reg(1), Reg(2)],
            "[9, 4]",
        ),
        (
            "{k: c}",
            abc(Op::MAPOF, 3, 0, 0),
            vec![Const(0), Reg(1)],
            "{k: 9}",
        ),
        (
            "\"{c}{k}\"",
            abc(Op::INTERP_L, 3, 0, 0),
            vec![Reg(1), Const(0)],
            "\"9k\"",
        ),
        ("str(c)", callb(3, "str", 0), vec![Reg(1)], "\"9\""),
        (
            "math.max(4, c)",
            callb(3, "math.max", 0),
            vec![Reg(2), Reg(1)],
            "9",
        ),
        (
            "\"abc\".repeat(c)",
            callm(3, 1, 0),
            vec![Const(2), Reg(1)],
            "",
        ),
    ];
    for (what, form, list, want) in rows {
        let m = with_a_cell(consts(), vec![list], form, 3);
        let p = program(&m);
        let proto = p.funcs.get(0).expect("loaded");
        assert!(proto.lines().stop(4), "{what}: left to the general path");
        let (got, answer) = quickly(&m, 4, 5);
        assert_eq!(answer, Some(0), "{what}: not the host's");
        if want.is_empty() {
            // `repeat` is no method's name here (K1 is `len`): what matters
            // is that the count is read through the cell, as `len`'s
            // arity error shows two operands either way.
            let e = got.err().expect("raised");
            assert_eq!(e.message, ".len() expects 1 argument, got 2");
            assert_eq!(err(&m).message, e.message);
            continue;
        }
        assert_eq!(got.expect("ran").repr(), want, "{what}");
        assert_eq!(ok(&m), want, "{what}");
        // And where a function with cells runs wholly on the general path.
        super::super::CELLS_GENERAL.with(|c| c.set(true));
        let general = run(&mut interp(), &program(&m));
        super::super::CELLS_GENERAL.with(|c| c.set(false));
        assert_eq!(general.expect("ran").repr(), want, "{what}");
    }
    // The answer into the register with the cell: the cell takes it, and
    // a read of the register finds it there.
    let m = with_a_cell(
        vec![],
        vec![vec![Reg(1), Reg(2)]],
        abc(Op::LISTOF, 1, 0, 0),
        1,
    );
    assert_eq!(ok(&m), "[9, 4]");
    let (got, answer) = quickly(&m, 4, 5);
    assert_eq!(
        (got.expect("ran").repr().as_str(), answer),
        ("[9, 4]", Some(0))
    );
    // The text that a part is put behind lies in a field, too, and goes back there. Only
    // the field and the register hold it, so it's made longer where it is, and by what's in
    // the cell.
    let field = |more: Operand| {
        let mut main = main_fn(
            7,
            vec![
                Instr::asbx(Op::LOADINT, 2, 12345),
                callb(3, "str", 0),
                abc(Op::MAPOF, 0, 1, 0),
                abc(Op::LOADNULL, 3, 0, 0),
                loadint(1, 5),
                abc(Op::CELLNEW, 1, 0, 0),
                loadint(1, 9),
                abc(Op::GETFIELD, 3, 0, 0),
                abc(Op::INTERP_L, 3, 2, 0),
                abc(Op::SETFIELD, 0, 0, 3),
                abc(Op::GETFIELD, 4, 0, 0),
                ret(4),
            ],
        );
        main.constants = vec![s("k"), Constant::Int(7)];
        main.lists = vec![vec![Reg(2)], vec![Const(0), Reg(3)], vec![Reg(3), more]];
        module(main)
    };
    for (more, want) in [(Reg(1), "\"123459\""), (Const(1), "\"123457\"")] {
        let m = field(more);
        let (got, _) = quickly(&m, 8, 5);
        assert_eq!(got.expect("ran").repr(), want);
        assert_eq!(ok(&m), want);
        assert_eq!(no_quick(|| ok(&m)), want);
    }
    // A form of the same function that names no register with a cell
    // keeps its word: the fast loop runs it.
    let m = with_a_cell(
        vec![],
        vec![vec![Reg(2), Reg(2)]],
        abc(Op::LISTOF, 3, 0, 0),
        3,
    );
    let p = program(&m);
    assert!(!p.funcs.get(0).expect("loaded").lines().stop(4));
    let (got, answer) = quickly(&m, 4, 5);
    assert_eq!(
        (got.expect("ran").repr().as_str(), answer),
        ("[4, 4]", Some(1))
    );
}

#[test]
fn a_list_of_sixty_four_operands_and_a_map_of_thirty_two_keys() {
    // Sixty-four parts: a register and a constant in turn.
    let list: Vec<Operand> = (0..LIST_MOST)
        .map(|i| if i % 2 == 0 { Reg(0) } else { Const(0) })
        .collect();
    for (form, want) in [
        (
            abc(Op::LISTOF, 9, 0, 0),
            format!("[{}]", vec!["1, 7"; 32].join(", ")),
        ),
        (
            abc(Op::INTERP_L, 9, 0, 0),
            format!("\"{}\"", "17".repeat(32)),
        ),
    ] {
        let (m, at) = twice(Form {
            consts: vec![Constant::Int(7)],
            lists: vec![list.clone()],
            before: vec![loadint(0, 1)],
            form,
            out: 9,
        });
        assert_eq!(ran(&m, at), (want, Some(1)));
    }
    // A builtin handed more than the array on the stack holds.
    let (m, at) = twice(Form {
        consts: vec![Constant::Int(7)],
        lists: vec![list.clone()],
        before: vec![loadint(0, 1)],
        form: callb(9, "math.max", 0),
        out: 9,
    });
    assert_eq!(ran(&m, at), ("7".to_string(), Some(1)));
    // Thirty-two keys: the most a shape has.
    let consts: Vec<Constant> = (0..32).map(|i| s(&format!("k{i}"))).collect();
    let (m, at) = twice(Form {
        consts,
        lists: vec![(0..32).flat_map(|i| [Const(i), Reg(0)]).collect()],
        before: vec![loadint(0, 1)],
        form: abc(Op::MAPOF, 9, 0, 0),
        out: 9,
    });
    let want: Vec<String> = (0..32).map(|i| format!("k{i}: 1")).collect();
    assert_eq!(ran(&m, at), (format!("{{{}}}", want.join(", ")), Some(1)));
}

/// The maps a top level makes: `make` is its code, which leaves each map
/// it makes in a list in `R0`.
fn maps_of(m: &Module) -> Vec<(Vec<String>, u32)> {
    let Value::List(maps) = exec(m).expect("ran") else {
        panic!("no list");
    };
    let maps = maps.borrow();
    maps.iter()
        .map(|v| match v {
            Value::Map(map) => {
                let map = map.borrow();
                (map.keys().map(|k| k.to_string()).collect(), map.shape())
            }
            other => panic!("{}", other.type_name()),
        })
        .collect()
}

/// A map's shape says the keys it has, in their order.
fn shape_says(keys: &[String], shape: u32) {
    assert_ne!(shape, crate::shape::NONE, "{keys:?} has a shape");
    let said: Vec<String> = crate::shape::keys(shape)
        .iter()
        .map(|k| k.to_string())
        .collect();
    assert_eq!(said, keys);
}

#[test]
fn a_literal_that_gives_up_halfway_leaves_nothing_whatever_its_site_knows() {
    // The verifier refuses an operand that is not there. Were there one, the
    // literal is not made, and what it had by then is dropped: where its site
    // knows no shape yet, and where it does and the values are put side by side.
    let consts = [Value::str("gives-up-x"), Value::str("gives-up-y")];
    let Value::Str(held) = Value::str("a value of the literal") else {
        unreachable!()
    };
    let regs = [Value::Str(Text::clone(&held))];
    let whole = [Const(0), Reg(0), Const(1), Reg(0)];
    let broken = [Const(0), Reg(0), Const(1), Reg(9)];
    let site = std::cell::Cell::new(0);
    let make = |list: &[Operand]| super::super::map_of(&site, list, &regs[..], &consts);
    let mut shape = 0;
    for turn in 0..3 {
        let knew = site.get();
        assert!(make(&broken).is_none(), "turn {turn}");
        assert_eq!(site.get(), knew, "turn {turn}: the site learned of no map");
        assert_eq!(Text::count(&held), 2, "turn {turn}: what it had is dropped");
        let Some(Value::Map(made)) = make(&whole) else {
            panic!("turn {turn}: a map");
        };
        let made = made.borrow();
        assert_eq!(Text::count(&held), 4);
        shape_says(
            &["gives-up-x", "gives-up-y"].map(String::from),
            made.shape(),
        );
        assert!(turn == 0 || made.shape() == shape, "turn {turn}");
        shape = made.shape();
        assert_eq!(site.get(), u64::from(shape));
    }
}

#[test]
fn a_literal_keeps_its_shape_at_its_site() {
    // One key, sixteen, seventeen and thirty-two: the same literal made
    // twice at one site, each map kept. The second is made from what the
    // site kept of the first, and has the first one's shape and keys.
    for n in [1u16, 16, 17, 32] {
        let consts: Vec<Constant> = (0..n).map(|i| s(&format!("w{n}k{i}"))).collect();
        let (m, at) = twice(Form {
            consts,
            lists: vec![(0..n).flat_map(|i| [Const(i), Reg(1)]).collect()],
            before: vec![abc(Op::NEWLIST, 0, 0, 0), loadint(1, 3)],
            form: abc(Op::MAPOF, 2, 0, 0),
            out: 0,
        });
        // Keep each map: `R0.push` after the form, inside the loop.
        let mut m = m;
        let code = &mut m.main.instrs;
        let form_at = at as usize;
        code.insert(form_at + 1, abc(Op::APPENDLIST, 0, 2, 0));
        code[form_at - 2] = Instr::asbx(Op::FORPREP, 20, 4);
        code[form_at + 2] = Instr::asbx(Op::FORLOOP, 20, -4);
        m.main.lines = main_fn(24, code.clone()).lines;
        let maps = maps_of(&m);
        assert_eq!(maps.len(), 2);
        let keys: Vec<String> = (0..n).map(|i| format!("w{n}k{i}")).collect();
        for (got, shape) in &maps {
            assert_eq!(got, &keys, "{n} keys");
            shape_says(got, *shape);
        }
        assert_eq!(maps[0].1, maps[1].1, "{n} keys: one shape");
        // The site holds that shape after a run.
        let p = program(&m);
        run(&mut interp(), &p).expect("ran");
        let site = p.funcs.get(0).expect("loaded").sites[at as usize].get();
        assert_eq!(site as u32, maps[0].1, "{n} keys: the site's");
        // And the second map came from it: in the tier.
        assert_eq!(quickly(&m, at, at + 1).1, Some(1));
    }
}

#[test]
fn two_literals_keep_their_own_shapes_and_one_literal_twice_keeps_one() {
    // `{a: 1, b: 2}` at two sites (one list), then `{b: 1, a: 2}` at a
    // third and `{a: 1}` at a fourth, the whole of it twice.
    let consts = vec![s("a"), s("b")];
    let lists = vec![
        vec![Const(0), Reg(1), Const(1), Reg(2)],
        vec![Const(1), Reg(1), Const(0), Reg(2)],
        vec![Const(0), Reg(1)],
    ];
    let mut code = vec![abc(Op::NEWLIST, 0, 0, 0), loadint(1, 1), loadint(2, 2)];
    code.extend([
        loadint(20, 0),
        loadint(21, 2),
        loadint(22, 1),
        Instr::asbx(Op::FORPREP, 20, 10),
        steps(1, 1),
    ]);
    let first = code.len();
    for l in [0u8, 0, 1, 2] {
        code.extend([abc(Op::MAPOF, 3, l, 0), abc(Op::APPENDLIST, 0, 3, 0)]);
    }
    code.extend([Instr::asbx(Op::FORLOOP, 20, -10), steps(0, 0), ret(0)]);
    let mut main = main_fn(24, code);
    main.constants = consts;
    main.lists = lists;
    let m = module(main);
    let maps = maps_of(&m);
    let want = [vec!["a", "b"], vec!["a", "b"], vec!["b", "a"], vec!["a"]];
    assert_eq!(maps.len(), 8);
    for (i, (keys, shape)) in maps.iter().enumerate() {
        assert_eq!(keys, &want[i % 4], "map {i}");
        shape_says(keys, *shape);
    }
    // One literal in two places: one shape. Other keys, or the same keys
    // in another order: another.
    assert_eq!(maps[0].1, maps[1].1);
    assert_ne!(maps[0].1, maps[2].1);
    assert_ne!(maps[0].1, maps[3].1);
    assert_ne!(maps[2].1, maps[3].1);
    // Each site kept its own literal's.
    let p = program(&m);
    run(&mut interp(), &p).expect("ran");
    let proto = p.funcs.get(0).expect("loaded");
    let sites: Vec<u32> = (0..4)
        .map(|i| proto.sites[first + 2 * i].get() as u32)
        .collect();
    assert_eq!(sites, [maps[0].1, maps[1].1, maps[2].1, maps[3].1]);
    // A field read of each map finds its own value: `.a` of the third
    // literal is its second entry.
    let mut code = m.main.instrs.clone();
    let end = code.len() - 1;
    code.splice(
        end..,
        [
            loadint(4, 2),
            abc(Op::GETINDEX, 5, 0, 4),
            abc(Op::NOP, 0, 0, 0),
            abc(Op::GETFIELD, 6, 5, 0),
            ret(6),
        ],
    );
    let mut main = main_fn(24, code);
    main.constants = m.main.constants.clone();
    main.lists = m.main.lists.clone();
    assert_eq!(ok(&module(main)), "2");
}

#[test]
fn a_list_names_a_register_past_the_fast_loops_window() {
    // A one-word `listof` whose list names `R550`: the fast loop's
    // window holds 512 registers, and `R38` is where 550 would land in
    // it. The form reads `R550`.
    let mut main = main_fn(
        600,
        vec![
            loadint(38, 1),
            wide_prefix(550u16.to_be_bytes()[0], 0),
            loadint(550u16.to_be_bytes()[1], 2),
            abc(Op::LISTOF, 0, 0, 0),
            ret(0),
        ],
    );
    main.lists = vec![vec![Reg(550), Reg(38)]];
    assert_eq!(ok(&module(main)), "[2, 1]");
}

/// What is made of a list has its items as that list has them, and nobody looks what they are. A
/// literal, a range and `map` make items of their own and go by those. The small lists that others
/// make always have values: nobody can tell from a script's text what is in a pair of `enumerate`, so
/// whoever compiles its reader takes it for one of values. To a script it's all one: the same words,
/// and equal.
#[test]
fn what_is_made_of_a_list_lies_as_that_list_does() {
    // A list that had a text once is one of values from then on, though all of it is numbers.
    let source = "pull of(xs) {
  roll grown = xs.copy()
  grown.extend([5])
  roll longer = xs.copy()
  longer = longer + [6]
  snuff {
    slice: xs.slice(1, 3), copy: xs.copy(), reverse: xs.reverse(), sort: xs.sort(),
    sort_by: xs.sort_by(pack(x) => 0 - x), filter: xs.filter(pack(x) => x > 1),
    none: xs.filter(pack(x) => x > 9), unique: xs.unique(), repeat: xs.repeat(20),
    plus: xs + [7], plus_nothing: xs + [], grown: grown, longer: longer
  }
}
pull anew(xs) {
  snuff {
    map: xs.map(pack(x) => x * 2), literal: [xs[0], 9], range: (0..xs.len()),
    flatten: [xs, [9]].flatten(), values: {a: xs[0], b: 2}.values(),
    chunk: xs.chunks(2)[0], pair: xs.zip(xs)[1], place: xs.enumerate()[2], entry: {a: 1}.entries()[0]
  }
}
stick numbers = [3, 1, 2, 3]
stick values = [\"x\", 3, 1, 2, 3]
values.remove(0)
stick kept = [of(numbers), of(values)]
stick made = [anew(numbers), anew(values)]
stick alike = kept[0] == kept[1] and made[0] == made[1]
";
    let names = super::globals_of(source);
    let two = |name: &str| match names.get(name) {
        Some(Value::List(two)) => {
            let two = two.items();
            let of = |v: &Value| match v {
                Value::Map(m) => m.borrow().copied().into_inner(),
                other => panic!("{}", other.repr()),
            };
            [of(&two[0]), of(&two[1])]
        }
        _ => panic!("{name}"),
    };
    assert!(matches!(names.get("alike"), Some(Value::Bool(is)) if is.get()));
    let numbers = |v: &Value| match v {
        Value::List(list) => list.is_of_numbers(),
        other => panic!("{}", other.repr()),
    };
    let [of_numbers, of_values] = two("kept");
    assert_eq!(of_numbers.len(), 13);
    for ((name, one), (_, other)) in of_numbers.iter().zip(of_values.iter()) {
        // (One with nothing in it never had memory for anything.)
        let has_some = !matches!(one, Value::List(l) if l.is_empty());
        assert_eq!((numbers(one), numbers(other)), (has_some, false), "{name}");
        assert_eq!(one.repr(), other.repr(), "{name}");
    }
    let [of_numbers, of_values] = two("made");
    assert_eq!(of_numbers.len(), 9);
    for ((name, one), (_, other)) in of_numbers.iter().zip(of_values.iter()) {
        let goes_by_them = ["map", "literal", "range"].contains(&name.to_string().as_str());
        assert_eq!(
            (numbers(one), numbers(other)),
            (goes_by_them, goes_by_them),
            "{name}"
        );
        assert_eq!(one.repr(), other.repr(), "{name}");
    }
}

#[test]
fn a_recording_takes_the_receiver_of_a_callm_l() {
    // `xs.len()` and `"abc".len()` by list, and `xs.len()` by window: the
    // record holds the receiver's type and the method it found, the same
    // for the window form and the list form.
    let code = vec![
        abc(Op::NEWLIST, 0, 0, 0),
        callm(1, 0, 0), // pc 1: R1 = R0.len()
        callm(2, 0, 1), // pc 2: R2 = "abc".len()
        abc(Op::MOV, 3, 0, 0),
        abc(Op::CALLM, 3, 0, 0), // pc 4: R3 = R3.len()
        ret(2),
    ];
    let mut main = main_fn(4, code);
    main.constants = vec![s("len"), s("abc")];
    main.lists = vec![vec![Reg(0)], vec![Const(1)]];
    let m = module(main);
    let p = program(&m);
    let r = recorded(TestPlan::WHOLE, || run(&mut interp(), &p));
    assert_eq!(r.expect("ran").repr(), "3");
    let proto = p.funcs.get(0).expect("loaded");
    let listed = seen_at(proto, &[Op::CALLM_L]);
    let window = seen_at(proto, &[Op::CALLM]);
    let slot = |v: &Value| crate::stdlib::method_slot(v, "len");
    let list = Seen::Nothing.method((TagSet::LIST, Lists::NONE), slot(&Value::list(Vec::new())));
    let text = Seen::Nothing.method((TagSet::STR, Lists::NONE), slot(&Value::str("abc")));
    assert_ne!(list, Seen::Nothing);
    assert_eq!(listed, [list, text]);
    assert_eq!(window, [list], "as a `callm` of the same receiver");
}

#[test]
fn an_unknown_builtin_of_a_callb_l_is_refused_at_load() {
    let n = crate::stdlib::builtin_catalogue().len();
    let mut f = main_fn(
        2,
        vec![
            abc(Op::LOADNULL, 1, 0, 0),
            wide_prefix(0, (n >> 8) as u16),
            abc(Op::CALLB_L, 0, (n & 0xFF) as u8, 0),
            ret(0),
        ],
    );
    f.lists = vec![vec![Reg(1)]];
    let m = module(f);
    let v = verify_module(&m).expect("the verifier accepts any index");
    let e = load(v).err().expect("refused");
    assert_eq!(e.code, "E1050");
    assert_eq!(
        e.message,
        "the program's bytecode does not verify: unknown-builtin at fn0+1"
    );
}

#[test]
fn a_two_word_form_runs_as_a_one_word_one() {
    // `R300 = [R301, 7]` and `L` past a byte: a `WIDE` in front, operands
    // of sixteen bits, on the checked registers.
    let mut lists = vec![vec![Const(0)]; 300];
    lists.push(vec![Reg(301), Const(0)]);
    let hi = |x: u16| x.to_be_bytes()[0];
    let lo = |x: u16| x.to_be_bytes()[1];
    let mut main = main_fn(
        310,
        vec![
            wide_prefix(hi(301), 0),
            loadint(lo(301), 5),
            // A = 300, B = L = 300.
            wide_prefix(hi(300), u16::from(hi(300))),
            abc(Op::LISTOF, lo(300), lo(300), 0),
            wide_prefix(0, u16::from(hi(300))),
            abc(Op::MOV, 0, lo(300), 0),
            ret(0),
        ],
    );
    main.constants = vec![Constant::Int(7)];
    main.lists = lists;
    assert_eq!(ok(&module(main)), "[5, 7]");
}
