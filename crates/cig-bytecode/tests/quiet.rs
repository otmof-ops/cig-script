// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Which functions are quiet ([`cig_bytecode::quiet`]), and the table that says
//! which `try` takes an error: for each rule the shape a lowering writes, and one
//! that breaks it.

use cig_bytecode::quiet::{Row, Takes};
use cig_bytecode::{
    decode_table, verify_module, wide_prefix, BurnRegion, Constant, Function, HandlerEntry, Instr,
    Module, Op, Quiet, RegionLabel, RegionRow, RESERVED_U32,
};

fn steps(nest: u8) -> Instr {
    Instr::abx(Op::STEPS, nest, 1)
}
fn enter(handler: u16) -> Instr {
    Instr::abx(Op::TRY_ENTER, 0, handler)
}
fn leave() -> Instr {
    Instr::abc(Op::TRY_LEAVE, 0, 0, 0)
}
/// The `try` is closed, and its `finally` isn't gone into.
fn close() -> Instr {
    Instr::abc(Op::TRY_LEAVE, 1, 0, 0)
}
fn jump(by: i16) -> Instr {
    Instr::asbx(Op::JMP, 0, by)
}
/// To the next instruction, or `by` further where `R0` is true.
fn test(by: i16) -> Instr {
    Instr::asbx(Op::TEST, 0, by)
}
fn work() -> Instr {
    Instr::abc(Op::ADD, 0, 0, 0)
}
fn ret() -> Instr {
    Instr::abc(Op::RET, 0, 0, 0)
}

/// A handler for `from..to` with its catch at `catch`.
fn takes(from: u32, to: u32, catch: u32) -> HandlerEntry {
    HandlerEntry {
        pc_start: from,
        pc_end: to,
        handler_pc: catch,
        catch_reg: 1,
        finally_pc: RESERVED_U32,
    }
}

fn function(code: Vec<Instr>, handlers: Vec<HandlerEntry>) -> Function {
    let mut f = Function::empty_main();
    f.reg_count = 4;
    f.constants = vec![Constant::Str("x".to_string())];
    f.instrs = code;
    f.handlers = handlers;
    f
}

/// What is asked of `f`, which the verifier has to take whatever comes of it.
fn quiet(f: &Function) -> Option<Quiet> {
    let m = Module {
        source_name: "t.cig".to_string(),
        main: f.clone(),
    };
    if let Err(e) = verify_module(&m) {
        panic!("the verifier refuses it: {e}");
    }
    let (_, code) = decode_table(&f.instrs).expect("it decodes");
    Quiet::of(f, &code)
}

/// The table of `f`. What it answers at each pc is what its rows say, and nothing past
/// the function.
fn table(f: &Function) -> Option<Quiet> {
    let table = quiet(f)?;
    for pc in 0..f.instrs.len() + 3 {
        let row = (table.rows().iter()).find(|r| (r.from..r.to).contains(&(pc as u32)));
        let (error, exit) = row.map_or((None, None), |r| (r.error.as_ref(), r.exit.as_ref()));
        assert_eq!(
            (table.at(pc), table.after_exit(pc)),
            (error, exit),
            "at pc {pc}"
        );
    }
    Some(table)
}

/// The rows of a table of catches alone: from, to, handler, loops.
fn rows(f: &Function) -> Option<Vec<(u32, u32, u32, u32)>> {
    let table = table(f)?;
    let one = |r: &Row| {
        let of = r.error.expect("an error lands somewhere");
        assert!(!of.waits && of.others == 0 && r.exit.is_none(), "{r:?}");
        (r.from, r.to, of.handler, of.nest)
    };
    let none_ends = |pc| !table.ends_a_finally(pc);
    assert!((0..f.instrs.len() as u32).all(none_ends));
    Some(table.rows().iter().map(one).collect())
}

/// `try { work } ashtray { work }` as a lowering writes it.
fn a_try() -> Function {
    let code = vec![
        steps(0), // pc 0
        enter(0),
        work(), // 2: the first of the body
        work(),
        leave(), // 4: and the last
        jump(3),
        steps(0), // 6: the catch
        work(),
        leave(), // 8
        ret(),
    ];
    function(code, vec![takes(2, 5, 6)])
}

#[test]
fn an_error_in_the_body_of_a_try_is_its_catchs_from_the_first_instruction_to_the_last() {
    // Not the `try.enter` in front of it, not the jump behind it, and not what
    // the catch does itself.
    assert_eq!(rows(&a_try()), Some(vec![(2, 5, 0, 0)]));
}

#[test]
fn a_function_without_a_handler_has_no_table() {
    assert_eq!(quiet(&Function::empty_main()), None);
    assert_eq!(quiet(&function(vec![work(), ret()], vec![])), None);
}

#[test]
fn a_try_that_nothing_opens_takes_nothing() {
    let code = vec![jump(1), enter(0), work(), ret()];
    assert_eq!(rows(&function(code, vec![takes(2, 3, 3)])), Some(vec![]));
}

#[test]
fn the_innermost_try_takes_an_error_and_its_catch_leaves_one_to_the_next() {
    // `for { try { a; for { try { b } ashtray { c } }; d } ashtray { e } }`
    let code = vec![
        steps(1), // 0
        enter(0),
        work(),   // 2: a
        steps(2), // 3
        enter(1),
        work(), // 5: b
        leave(),
        jump(2),
        work(), // 8: c
        leave(),
        test(-8), // 10: back to 3
        steps(1),
        work(), // 12: d
        leave(),
        jump(2),
        work(), // 15: e
        leave(),
        ret(), // 17
    ];
    let f = function(code, vec![takes(2, 14, 15), takes(5, 7, 8)]);
    // The inner one's catch, and everything between, is the outer one's. How
    // many loops each was opened in is not how many an error is raised in.
    let want = vec![(2, 5, 0, 1), (5, 7, 1, 2), (7, 14, 0, 1)];
    assert_eq!(rows(&f), Some(want));
    // The handlers in the other order say the same.
    let mut other = f.clone();
    other.handlers.swap(0, 1);
    other.instrs[1] = enter(1);
    other.instrs[4] = enter(0);
    let want = vec![(2, 5, 1, 1), (5, 7, 0, 2), (7, 14, 1, 1)];
    assert_eq!(rows(&other), Some(want));
}

#[test]
fn a_try_in_a_catch_is_in_no_body_but_its_own() {
    // `try { a } ashtray { b; try { c } ashtray { d }; e }`
    let code = vec![
        enter(0),
        work(), // 1: a
        leave(),
        jump(8),
        work(), // 4: b
        enter(1),
        work(), // 6: c
        leave(),
        jump(2),
        work(), // 9: d
        leave(),
        leave(), // 11
        ret(),
    ];
    let f = function(code, vec![takes(1, 3, 4), takes(6, 8, 9)]);
    assert_eq!(rows(&f), Some(vec![(1, 3, 0, 0), (6, 8, 1, 0)]));
}

#[test]
fn what_stands_behind_a_way_out_of_a_try_is_in_none() {
    // `for { try { if x { break }; if y { snuff z }; work } ashtray { } }`: a
    // `break` and a `snuff` leave the `try` first, in the middle of its range.
    let code = vec![
        steps(1), // 0
        enter(0),
        test(2), // 2
        leave(),
        jump(9), // 4: `break`
        test(2),
        leave(),
        ret(), // 7: `snuff`
        work(),
        leave(), // 9
        jump(1),
        leave(),                       // 11: the catch
        Instr::asbx(Op::LOOP, 0, -13), // 12
        ret(),
        steps(0), // 14
        ret(),
    ];
    let f = function(code, vec![takes(2, 10, 11)]);
    let want = vec![(2, 4, 0, 1), (5, 7, 0, 1), (8, 10, 0, 1)];
    assert_eq!(rows(&f), Some(want));
}

#[test]
fn an_instruction_of_two_words_is_in_the_try_with_both() {
    let code = vec![
        enter(0),
        wide_prefix(0, 0),
        work(), // 1 and 2
        leave(),
        jump(1),
        leave(),
        ret(),
    ];
    let f = function(code, vec![takes(1, 4, 5)]);
    assert_eq!(rows(&f), Some(vec![(1, 4, 0, 0)]));
    // A `try.enter` and a `try.leave` of two words are what they are.
    let code = vec![
        wide_prefix(0, 0),
        enter(0),
        work(), // 2
        wide_prefix(0, 0),
        leave(), // 3 and 4
        jump(1),
        leave(),
        ret(),
    ];
    let f = function(code, vec![takes(2, 5, 6)]);
    assert_eq!(rows(&f), Some(vec![(2, 5, 0, 0)]));
}

#[test]
fn a_finally_that_a_way_out_leads_into_needs_a_record() {
    let mut f = a_try();
    f.handlers[0].finally_pc = 6;
    assert_eq!(quiet(&f), None);
    // One that nothing opens is nobody's.
    let mut f = a_try();
    f.handlers.push(HandlerEntry {
        finally_pc: 6,
        ..takes(7, 8, 6)
    });
    assert_eq!(rows(&f), Some(vec![(2, 5, 0, 0)]));
}

/// `code` with `region` 0's row at `row`.
fn burns(code: Vec<Instr>, row: (u32, u32), handlers: Vec<HandlerEntry>) -> Function {
    let mut f = function(code, handlers);
    f.regions = vec![BurnRegion {
        class: 0,
        label: RegionLabel::None,
    }];
    f.region_rows = vec![RegionRow {
        pc_start: row.0,
        pc_end: row.1,
        region: 0,
    }];
    f
}

#[test]
fn a_burn_in_a_try_needs_a_record_and_a_try_in_a_burn_does_not() {
    let burn = Instr::abx(Op::BURN_ENTER, 0, 0);
    let done = Instr::abc(Op::BURN_LEAVE, 0, 0, 0);
    let (open, shut, end) = (enter(0), leave(), ret());
    // In the body.
    let code = vec![open, burn, work(), done, shut, jump(1), shut, end];
    assert_eq!(quiet(&burns(code, (1, 4), vec![takes(1, 5, 6)])), None);
    // In the catch: its `try.leave` closes what was left open there, too.
    let code = vec![open, shut, jump(4), burn, work(), done, shut, end];
    assert_eq!(quiet(&burns(code, (3, 6), vec![takes(1, 2, 3)])), None);
    // Around it, before it and behind it.
    let code = vec![burn, open, work(), shut, jump(1), shut, done, end];
    let around = burns(code, (0, 7), vec![takes(2, 4, 5)]);
    assert_eq!(rows(&around), Some(vec![(2, 4, 0, 0)]));
    let code = vec![burn, done, open, work(), shut, jump(1), shut, end];
    let before = burns(code, (0, 2), vec![takes(3, 5, 6)]);
    assert_eq!(rows(&before), Some(vec![(3, 5, 0, 0)]));
    let code = vec![open, work(), shut, jump(1), shut, burn, done, end];
    let behind = burns(code, (5, 7), vec![takes(1, 3, 4)]);
    assert_eq!(rows(&behind), Some(vec![(1, 3, 0, 0)]));
}

#[test]
fn a_pack_in_a_try_needs_a_record() {
    let pack = Instr::abc(Op::PACK, 0, 1, 0);
    let code = |at: usize| {
        let mut f = a_try();
        f.instrs[at] = pack;
        f
    };
    assert_eq!(quiet(&code(3)), None, "in the body");
    assert_eq!(quiet(&code(7)), None, "in the catch");
    assert!(quiet(&code(0)).is_some(), "in front of it");
}

#[test]
fn an_instruction_that_is_reached_with_different_tries_open_needs_records() {
    // Round the `try.enter` into the body.
    let code = vec![test(1), enter(0), work(), leave(), jump(1), leave(), ret()];
    assert_eq!(quiet(&function(code, vec![takes(2, 4, 5)])), None);
    // Out of the body past its `try.leave`, to where nothing is open else.
    let code = vec![enter(0), test(1), leave(), work(), ret(), leave(), ret()];
    assert_eq!(quiet(&function(code, vec![takes(1, 4, 5)])), None);
    // From the body into the catch: the same `try`, and not the same.
    let code = vec![enter(0), test(1), leave(), work(), leave(), ret()];
    assert_eq!(quiet(&function(code, vec![takes(1, 3, 3)])), None);
}

#[test]
fn a_try_that_is_opened_in_different_loops_needs_a_record() {
    let body = |first: Instr| {
        let code = vec![
            test(1),
            first, // 1: or not
            enter(0),
            work(), // 3
            leave(),
            jump(1),
            leave(),
            ret(),
        ];
        function(code, vec![takes(3, 5, 6)])
    };
    assert_eq!(quiet(&body(steps(1))), None);
    // The number of the function's beginning is none.
    assert_eq!(rows(&body(steps(0))), Some(vec![(3, 5, 0, 0)]));
    // Two ways that say it anew before the `try` are the same way there.
    let mut f = body(steps(1));
    f.instrs.insert(2, steps(3));
    f.handlers = vec![takes(4, 6, 7)];
    assert_eq!(rows(&f), Some(vec![(4, 6, 0, 3)]));
    // Found out late: the way back is in one loop more than the way in, and by
    // then the `try` was followed already.
    let code = vec![
        steps(0),
        work(), // 1
        enter(0),
        work(), // 3
        leave(),
        jump(1),
        leave(),
        steps(1), // 7
        test(-8), // 8: back to 1
        ret(),
    ];
    assert_eq!(quiet(&function(code, vec![takes(3, 5, 6)])), None);
}

#[test]
fn a_catch_is_in_as_many_loops_as_its_try() {
    // The `try` in the catch is opened where the outer one's body was in two
    // loops, and the catch is in one.
    let code = vec![
        steps(1),
        enter(0),
        steps(2), // 2
        work(),
        leave(),
        jump(5),
        enter(1), // 6
        work(),   // 7
        leave(),
        jump(0),
        leave(), // 10
        ret(),
    ];
    let mut f = function(code, vec![takes(2, 5, 6), takes(7, 9, 10)]);
    // The inner catch is one instruction, and then the outer one's end.
    f.instrs.insert(10, leave());
    f.instrs[5] = jump(6);
    f.instrs[9] = jump(1);
    assert_eq!(rows(&f), Some(vec![(2, 5, 0, 1), (7, 9, 1, 1)]));
}

#[test]
fn a_handler_that_is_opened_at_two_places_needs_a_record() {
    let code = vec![
        test(2),
        enter(0),
        jump(1),
        enter(0), // 3
        work(),   // 4
        leave(),
        jump(1),
        leave(),
        ret(),
    ];
    assert_eq!(quiet(&function(code, vec![takes(4, 6, 7)])), None);
    // And so does one whose catch is that of two bodies apart.
    let code = vec![
        test(4),
        enter(0),
        work(),
        leave(),
        jump(5),
        enter(0), // 5
        work(),
        leave(),
        jump(1),
        leave(), // 9
        ret(),
    ];
    assert_eq!(quiet(&function(code, vec![takes(2, 8, 9)])), None);
    // And one that is opened again while it is open.
    let code = vec![
        enter(0),
        steps(0),
        test(-3),
        leave(),
        jump(1),
        leave(),
        ret(),
    ];
    assert_eq!(quiet(&function(code, vec![takes(1, 4, 5)])), None);
}

#[test]
fn a_try_that_is_left_where_none_is_open_or_never_left_needs_a_record() {
    let code = vec![leave(), enter(0), work(), leave(), jump(1), leave(), ret()];
    assert_eq!(quiet(&function(code, vec![takes(2, 4, 5)])), None);
    // The body goes on outside its range with the `try` open: whoever keeps a
    // record finds there that it takes nothing.
    let code = vec![enter(0), work(), work(), ret(), leave(), ret()];
    assert_eq!(quiet(&function(code, vec![takes(1, 2, 4)])), None);
    // A function may end in one.
    let code = vec![enter(0), work(), ret(), leave(), ret()];
    let f = function(code, vec![takes(1, 3, 3)]);
    assert_eq!(rows(&f), Some(vec![(1, 3, 0, 0)]));
}

#[test]
fn what_nothing_leads_to_is_not_asked_and_parts_no_row() {
    let burn = Instr::abx(Op::BURN_ENTER, 0, 0);
    let code = vec![
        enter(0),
        jump(3), // 1
        leave(),
        burn,
        jump(0),
        work(), // 5
        leave(),
        jump(1),
        leave(),
        ret(),
    ];
    let f = burns(code, (3, 5), vec![takes(1, 7, 8)]);
    assert_eq!(rows(&f), Some(vec![(1, 7, 0, 0)]));
}

#[test]
fn many_tries_take_time_as_their_number() {
    // Ten thousand in a row, and as many inside each other's catches: what an
    // error of the innermost catch finds is found once.
    const N: usize = 10_000;
    let (mut code, mut handlers) = (Vec::new(), Vec::new());
    let (first, after) = (wide_prefix(0, 0), |k: usize| k as u16);
    for k in 0..N {
        let at = code.len() as u32;
        code.extend([first, enter(after(k)), work(), leave(), jump(1), leave()]);
        handlers.push(takes(at + 2, at + 4, at + 5));
    }
    code.push(ret());
    let table = quiet_alone(&function(code, handlers)).expect("quiet");
    assert_eq!(table.rows().len(), N);
    assert!((0..N).all(|k| table.at(6 * k + 3).is_some_and(|t| t.handler == k as u32)));

    let (mut code, mut handlers) = (Vec::new(), Vec::new());
    for k in 0..N {
        // The body returns; the next `try` is what the catch does.
        let at = code.len() as u32;
        code.extend([enter(after(k)), ret()]);
        handlers.push(takes(at + 1, at + 2, at + 2));
    }
    code.push(work());
    code.extend(std::iter::repeat_n(leave(), N));
    code.push(ret());
    let table = quiet_alone(&function(code, handlers)).expect("quiet");
    assert_eq!(table.rows().len(), N);
    assert_eq!(table.at(2 * N), None);
}

/// The same handler with a `finally` at `finally`, which is its catch where it has none.
fn waits(from: u32, to: u32, catch: Option<u32>, finally: u32) -> HandlerEntry {
    HandlerEntry {
        finally_pc: finally,
        ..takes(from, to, catch.unwrap_or(finally))
    }
}

/// Where an error lands in `f`, by pc: the handler, whether it waits in its `finally`, and how
/// many others wait there. And the same after `exit()`.
fn lands(f: &Function) -> Vec<[Option<(u32, bool, u32)>; 2]> {
    let table = table(f).expect("quiet");
    let says = |takes: Option<&Takes>| takes.map(|t| (t.handler, t.waits, t.others));
    let at = |pc| [says(table.at(pc)), says(table.after_exit(pc))];
    (0..f.instrs.len()).map(at).collect()
}

#[test]
fn a_finally_that_only_errors_come_into_needs_no_record() {
    // `try { work } finally { work }`, with a copy of the block for who comes to the end.
    let code = vec![
        enter(0),
        work(), // pc 1
        close(),
        work(), // 3: the copy
        jump(2),
        work(), // 5: the errors' own
        leave(),
        ret(),
    ];
    let f = function(code.clone(), vec![waits(1, 3, None, 5)]);
    let its = Some((0, true, 0));
    let mut want = vec![[None; 2]; 8];
    (want[1], want[2]) = ([its; 2], [its; 2]);
    assert_eq!(lands(&f), want);
    let ends = table(&f).expect("quiet");
    let ends: Vec<u32> = (0..8).filter(|pc| ends.ends_a_finally(*pc)).collect();
    assert_eq!(ends, [6]);
    // One way out goes into the block that is there for the errors: that has to know who came.
    let mut into = code;
    into[2] = leave();
    assert_eq!(quiet(&function(into, vec![waits(1, 3, None, 5)])), None);
}

#[test]
fn a_body_that_the_range_around_it_does_not_take_in_needs_a_record() {
    // The inner `try` is opened at the end of the outer one's range, and its body lies behind
    // that. After `exit()` no catch takes what is raised there. By the record the outer one
    // doesn't either: its range hasn't got the pc.
    let code = |outer_end: u32| {
        let code = vec![
            enter(0),
            jump(2),
            leave(), // pc 2: the inner one's catch
            ret(),
            enter(1),
            work(), // 5: its body
            ret(),
            leave(), // 7: the outer one's finally
            ret(),
        ];
        let handlers = vec![waits(1, outer_end, None, 7), takes(5, 7, 2)];
        function(code, handlers)
    };
    assert_eq!(quiet(&code(5)), None);
    assert_eq!(
        lands(&code(7))[5],
        [Some((1, false, 0)), Some((0, true, 0))]
    );
}

#[test]
fn an_error_goes_past_the_finallys_that_others_wait_in() {
    // `try { work } ashtray { work } finally { try { work } ashtray { work } finally { work } }`
    // as the errors' own, with a `break` out of the last one.
    let code = vec![
        enter(0),
        work(), // pc 1
        close(),
        jump(18), // 3: to the end
        work(),   // 4: the catch
        close(),
        jump(15),
        enter(1), // 7: the finally, and a `try` in it
        work(),   // 8
        close(),
        jump(10),
        work(), // 11: its catch
        close(),
        jump(7),
        test(2), // 14: its finally
        close(), // 15: out of both, by a `break`
        jump(2),
        work(),
        leave(), // 18
        close(), // 19: the outer one, too
        jump(1),
        leave(), // 21: where the inner one is over
        ret(),
    ];
    let handlers = vec![waits(1, 3, Some(4), 7), waits(8, 10, Some(11), 14)];
    let f = function(code, handlers);
    let lands = lands(&f);
    let outer = |waits| Some((0, waits, 0));
    assert_eq!(
        lands[1],
        [outer(false), outer(true)],
        "its catch has an error"
    );
    assert_eq!(
        lands[4],
        [outer(true); 2],
        "and the finally one of the catch"
    );
    assert_eq!(lands[3], [None; 2], "behind the body");
    // In the finally one waits, and the `try` that stands in there has it around it.
    let inner = |waits| Some((1, waits, 1));
    assert_eq!(lands[8], [inner(false), inner(true)]);
    assert_eq!(lands[11], [inner(true); 2]);
    // From its finally an error leaves the function, past both that wait.
    assert_eq!(
        (lands[14], lands[17], lands[21]),
        ([None; 2], [None; 2], [None; 2])
    );
    let table = table(&f).expect("quiet");
    let ends: Vec<u32> = (0..23).filter(|pc| table.ends_a_finally(*pc)).collect();
    assert_eq!(ends, [15, 18, 19, 21]);
}

/// [`quiet`] without the verifier, whose rules about handlers look at each two.
fn quiet_alone(f: &Function) -> Option<Quiet> {
    let (_, code) = decode_table(&f.instrs).expect("it decodes");
    Quiet::of(f, &code)
}
