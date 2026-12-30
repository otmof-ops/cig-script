// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Functions whose tries need no record ([`cig_bytecode::quiet`]): where an error
//! was raised says which `try` takes it, and a `try` in which nothing is raised is
//! nothing to the VM. Every comparison of these tests runs so, in each style of
//! body. Here it is said that it does, and the same run with a record kept of
//! every `try`, as of any other function, is set beside it.

use super::super::{CAUGHT, EVERY_TRY_KEPT, QUICK_TRIES, WAITED};
use super::*;
use cig_bytecode::{decode_table, parse_module, Quiet};

/// `f` with a record kept of every `try` of the functions it loads.
pub(super) fn kept<T>(f: impl FnOnce() -> T) -> T {
    EVERY_TRY_KEPT.with(|c| c.set(true));
    let out = f();
    EVERY_TRY_KEPT.with(|c| c.set(false));
    out
}

/// What `f` gives, and how many errors a catch took in it: by where they were
/// raised, and by a record.
fn caught<T>(f: impl FnOnce() -> T) -> (T, [u64; 2]) {
    let before = CAUGHT.with(std::cell::Cell::get);
    let out = f();
    let after = CAUGHT.with(std::cell::Cell::get);
    (out, [after[0] - before[0], after[1] - before[1]])
}

/// The functions of `f` and of those in it that have a `try`, the ones that are
/// quiet first.
fn with_tries(f: &BcFunction) -> (Vec<&BcFunction>, Vec<&BcFunction>) {
    let (mut quiet, mut others) = (Vec::new(), Vec::new());
    let mut all = vec![f];
    while let Some(f) = all.pop() {
        all.extend(&f.children);
        if f.handlers.is_empty() {
            continue;
        }
        let (_, code) = decode_table(&f.instrs).expect("it decodes");
        match Quiet::of(f, &code) {
            Some(_) => quiet.push(f),
            None => others.push(f),
        }
    }
    (quiet, others)
}

fn lowered(src: &str) -> Module {
    let ast = crate::syntax::parse(src).expect("parses");
    let bytes = crate::lower::module_bytes(&ast, "t.cig").expect("lowers");
    parse_module(&bytes).expect("a module")
}

/// `p` with a body for each of its functions, or for the top level alone: then the
/// VM's own loop runs the others, above it.
fn with_bodies(p: Rc<Program>, alone: bool) -> Rc<Program> {
    super::super::stack_starts_here(2 << 20);
    match alone {
        true => p.attach_test_bodies_to(&[0]),
        false => p.attach_test_bodies_for_every_pc(),
    }
    p
}

/// An error at each place there is around a `try`. All of the functions are quiet,
/// but where it says so.
const PLACES: [(&str, &str); 9] = [
    // In the first statement and in the last one, right behind the `try`, and in
    // its catch.
    (
        "pull at(xs, i) {\n  try {\n    exhale xs[i]\n    exhale xs[i + 1]\n  } ashtray e {\n    exhale \"in\", e.line\n    exhale xs[i - 5]\n  }\n  exhale xs[i + 3]\n}\nfor i in 2..8 {\n  try {\n    at([10, 20, 30, 40, 50, 60], i)\n  } ashtray e {\n    exhale \"out\", e.line\n  }\n}\n",
        "30\n40\n60\n40\n50\nout 9\n50\n60\nout 9\n60\nin 4\n10\nout 9\nin 3\n20\nout 9\nin 3\n30\nout 9\n",
    ),
    // In a catch inside a catch inside a catch.
    (
        "pull deep(n) {\n  try {\n    cough \"a${n}\"\n  } ashtray a {\n    try {\n      if n > 0 {\n        cough \"b\"\n      }\n      exhale \"no b\"\n    } ashtray b {\n      try {\n        if n > 1 {\n          cough \"c\"\n        }\n        exhale \"no c\"\n      } ashtray c {\n        exhale a.message, b.message, c.message\n        if n > 2 {\n          cough \"d\"\n        }\n      }\n      exhale \"behind c\"\n    }\n    exhale \"behind b\"\n  }\n  exhale \"behind a\"\n}\nfor n in 0..4 {\n  try {\n    deep(n)\n  } ashtray e {\n    exhale \"out\", e.message, e.line\n  }\n}\n",
        "no b\nbehind b\nbehind a\nno c\nbehind c\nbehind b\nbehind a\na2 b c\nbehind c\nbehind b\nbehind a\na3 b c\nout d 19\n",
    ),
    // In a call, in one three deep, and in a function that a builtin calls, two
    // deep as well.
    (
        "pull c(x) {\n  snuff 10 / x\n}\npull b(x) {\n  snuff c(x) + 1\n}\npull a(x) {\n  snuff b(x) + 1\n}\nfor x in [2, 0] {\n  try {\n    try {\n      exhale c(x)\n    } ashtray e {\n      exhale \"in\", e.line\n      exhale a(x)\n    }\n    exhale a(x)\n  } ashtray e {\n    exhale \"out\", e.line, e.message\n  }\n  try {\n    exhale [5, x].map(c)\n  } ashtray e {\n    exhale \"map\", e.line\n  }\n  try {\n    exhale [1, x].map(pack(y) => [y].map(b))\n  } ashtray e {\n    exhale \"maps\", e.line\n  }\n}\n",
        "5\n7\n[2, 5]\n[[11], [6]]\nin 2\nout 2 division by zero\nmap 2\nmaps 2\n",
    ),
    // `break`, `continue` and `snuff` out of nested tries, and the loops go on
    // behind them.
    (
        "pull f(n) {\n  stick log = []\n  for i in 0..n {\n    try {\n      for k in 0..5 {\n        try {\n          if k == i {\n            break\n          }\n          if k == 1 {\n            continue\n          }\n          if i == 4 {\n            snuff log\n          }\n          if k == 2 {\n            cough \"two\"\n          }\n          log.push(i * 10 + k)\n        } ashtray e {\n          log.push(e.message)\n          if i == 3 {\n            continue\n          }\n          break\n        }\n      }\n      log.push(6 / (i - 2))\n    } ashtray e {\n      log.push(e.line)\n      continue\n    }\n    log.push(\"on\")\n  }\n  snuff log\n}\nexhale f(3)\nexhale f(9)\n",
        "[-3, \"on\", 10, -6, \"on\", 20, 28]\n[-3, \"on\", 10, -6, \"on\", 20, 28, 30, \"two\", 6, \"on\"]\n",
    ),
    // A loop whose `try` ends it by its error, begun again by the one around it.
    (
        "roll n = 0\nwhile n < 7 {\n  try {\n    while true {\n      n += 1\n      if n % 3 == 0 {\n        cough {code: n, message: \"three\"}\n      }\n      if n % 5 == 0 {\n        break\n      }\n    }\n    exhale \"five\", n\n  } ashtray e {\n    exhale e.code, e.message, e.kind\n  }\n}\n",
        "3 three cough\nfive 5\n6 three cough\n9 three cough\n",
    ),
    // `exit` in the body, in a catch, in a call and in a builtin's call back. No
    // catch takes it.
    (
        "pull done(n) {\n  try {\n    if n == 2 {\n      exit(3)\n    }\n    snuff n\n  } ashtray e {\n    exhale \"never\"\n  }\n}\nfor i in 0..4 {\n  try {\n    exhale done(i)\n  } ashtray e {\n    exhale \"nor here\"\n  }\n}\n",
        "0\n1\n",
    ),
    (
        "try {\n  cough \"x\"\n} ashtray e {\n  try {\n    exhale [1, 2].map(pack(x) => exit(x + 3))\n  } ashtray f {\n    exhale \"never\"\n  }\n}\n",
        "",
    ),
    // A function that is quiet and one that isn't call each other, and errors
    // go through both.
    (
        "stick log = []\npull end(n) {\n  if n % 4 == 1 {\n    cough \"end ${n}\"\n  }\n  snuff n\n}\npull quiet(n, f) {\n  try {\n    snuff [f(n)]\n  } ashtray e {\n    if n > 4 {\n      cough \"q \" + e.message\n    }\n    snuff e.message\n  }\n}\npull loud(n, f) {\n  try {\n    snuff [quiet(n, f)]\n  } ashtray e {\n    if n > 8 {\n      cough \"l \" + e.message\n    }\n    snuff \"l\"\n  } finally {\n    log.push(n)\n  }\n}\nfor n in [1, 2, 5, 9] {\n  try {\n    exhale loud(n, end)\n    exhale quiet(n, pack(x) => loud(x, end))\n    exhale loud(n, pack(x) => loud(x, end))\n  } ashtray e {\n    exhale \"out\", e.message, log\n  }\n}\n",
        "[\"end 1\"]\n[[\"end 1\"]]\n[[[\"end 1\"]]]\n[[2]]\n[[[2]]]\n[[[[2]]]]\nl\n[\"l\"]\n[[\"l\"]]\nout l q end 9 [1, 1, 1, 1, 2, 2, 2, 2, 5, 5, 5, 5, 9]\n",
    ),
    // Variables that closures share, in a function that is quiet: its loop
    // leaves the instructions that name them to the general path.
    (
        "pull f(n) {\n  roll t = 0\n  stick add = pack(x) => t + x\n  for i in 0..n {\n    try {\n      t += 6 / (i - 1)\n      try {\n        t = add([1, 2][i])\n      } ashtray e {\n        t += 100\n      }\n    } ashtray e {\n      t = add(1000)\n    }\n  }\n  snuff [t, add(1)]\n}\nexhale f(1), f(2), f(4)\n",
        "[-5, -4] [995, 996] [1204, 1205]\n",
    ),
];

#[test]
fn an_error_finds_its_try_by_where_it_was_raised() {
    for (src, want) in PLACES {
        let ((), [by_place, by_record]) = caught(|| {
            assert_eq!(script_agrees_under_bodies(src, 0), want, "{src}");
        });
        let m = lowered(src);
        let (quiet, others) = with_tries(&m.main);
        assert!(!quiet.is_empty(), "{src}");
        assert_eq!(others.is_empty(), by_record == 0, "{src}");
        // `exit` is raised in tries and taken by none.
        let only_exits = want == "0\n1\n";
        assert_eq!(by_place == 0, only_exits, "{src}");
        // And with a record of each: the same, by records alone.
        let ((), [by_place, by_record]) = caught(|| {
            kept(|| assert_eq!(script_agrees_under_bodies(src, 0), want, "{src}"));
        });
        assert_eq!((by_place, by_record == 0), (0, only_exits), "{src}");
    }
}

/// The step budget ends at every step there is, inside the tries, behind them and
/// in their catches. A catch takes that error like any other and then raises it
/// again; the words it has say whether that was in a loop.
#[test]
fn the_budgets_end_finds_its_try_at_every_step() {
    for (src, _) in PLACES {
        let p = script_program(src);
        let (_, steps, _) = left_by(&mut interp(), &p, 0);
        assert!(steps > 3, "{src}");
        for budget in 1..=steps {
            let quiet = left_by(&mut interp(), &p, budget);
            let kept = kept(|| left_by(&mut interp(), &script_program(src), budget));
            assert_eq!(quiet, kept, "{src} (budget {budget})");
            // The tree-walker's own, in every style of body.
            if budget % 7 == 1 || budget == steps {
                script_agrees_under_bodies(src, budget);
            }
        }
    }
}

/// A loop with a `try` in it opens and closes nothing, and its fast loop isn't left
/// for one.
#[test]
fn a_try_in_which_nothing_is_raised_is_nothing_to_the_vm() {
    let src = "roll t = 0\nfor i in 0..1000 {\n  try {\n    t += i\n  } ashtray e {\n    t = -1\n  }\n}\nexhale t\n";
    let runs = |src: &str| {
        let p = script_program(src);
        let before = (QUICK_TRIES.get(), super::super::DRIVEN.get());
        run_script(&mut interp(), &p).expect("runs");
        (
            QUICK_TRIES.get() - before.0,
            super::super::DRIVEN.get() - before.1,
        )
    };
    // Not even a stop of the loop.
    let of = |src: &str| {
        let ((tries, turns), waited) = (runs(src), WAITED.get());
        assert_eq!((tries, waited), (0, WAITED.get()));
        assert!(turns < 20, "{turns} turns of the driver's loop");
        assert_eq!(kept(|| runs(src)).0, 2000);
    };
    of(src);
    // Nor with a `finally`, whose block is just what comes next: behind the body, behind the
    // `ashtray`, and in front of a `continue`.
    let finally = "} finally {\n    t += 1\n  }";
    of(&src.replace("  }\n}\n", &format!("  {finally}\n}}\n")));
    of(&src.replace("} ashtray e {\n    t = -1\n  }", finally));
    of(&src.replace(
        "  } ashtray e {\n    t = -1\n  }",
        &format!("    continue\n  {finally}"),
    ));
    // A function that isn't quiet has its records whatever others are. One function is written
    // in this `finally`, so it can't be there more than once.
    let makes = "try {\n  t = 1\n} finally {\n  t = [2].map(pack(x) => x)[0]\n}\n";
    assert!(runs(&format!("{src}{makes}")).0 >= 2000);
}

/// What the fast loop reads of a `try` in a function that is quiet: nothing, and what
/// stands behind it with it, where that is a `steps` or a jump.
#[test]
fn the_fast_loop_runs_what_stands_behind_a_try_in_one() {
    let leave = abc(Op::TRY_LEAVE, 0, 0, 0);
    let code = [
        Instr::abx(Op::TRY_ENTER, 0, 1), // pc 0: a `steps` behind it
        steps(2, 0x1234),
        leave, // pc 2: a jump behind it
        Instr::asbx(Op::JMP, 0, -3),
        leave, // pc 4: another one, and then a `steps` that counts nothing
        leave,
        steps(1, 0),
        leave, // pc 7: as long a jump as one word has
        Instr::asbx(Op::JMP, 0, i16::MAX),
        leave, // pc 9: neither
        abc(Op::MOV, 0, 1, 0),
        leave, // pc 11: the jump back of a loop
        Instr::asbx(Op::LOOP, 0, -9),
        ret(0),
    ];
    let (_, code) = cig_bytecode::decode_table(&code).expect("decodes");
    let was = Word::table(&code, &[], &[]);
    let left_out = |quiet: &Quiet| {
        let (mut words, mut paired) = (was.clone(), Word::paired(&code, &[], &[]));
        Word::leave_out_tries(&mut words, &mut paired, quiet);
        (words, paired)
    };
    // The table of some function whose `try` has a `finally` for its errors. The end of that
    // is at `pc 2`.
    let mut other = main_fn(
        1,
        vec![
            Instr::abx(Op::TRY_ENTER, 0, 0),
            Instr::asbx(Op::JMP, 0, 1),
            leave,
            abc(Op::TRY_LEAVE, 1, 0, 0),
            ret(0),
        ],
    );
    let of = |f: &BcFunction| {
        let (_, code) = cig_bytecode::decode_table(&f.instrs).expect("decodes");
        Quiet::of(f, &code).expect("quiet")
    };
    other.handlers = vec![HandlerEntry {
        finally_pc: 2,
        ..takes(1, 4, 2)
    }];
    let (words, paired) = left_out(&of(&other));
    for pc in 0..code.len() {
        let (same, both) = (words[pc] == was[pc], paired[pc] == was[pc]);
        let is_try = matches!(was[pc].opcode(), Op::TRY_ENTER | Op::TRY_LEAVE);
        assert_eq!(
            (same, both),
            (!is_try || pc == 2, !is_try || pc == 2),
            "pc {pc}"
        );
    }
    // And of one whose `try` has a catch alone.
    other.instrs = vec![
        Instr::abx(Op::TRY_ENTER, 0, 0),
        leave,
        ret(0),
        leave,
        ret(0),
    ];
    other.handlers = vec![takes(1, 2, 3)];
    let (words, paired) = left_out(&of(&other));
    let nothing = Word::new(Op::NOP, 0, 0, 0);
    let is_try = |pc: usize| matches!(was[pc].opcode(), Op::TRY_ENTER | Op::TRY_LEAVE);
    for pc in 0..code.len() {
        let want = if is_try(pc) { nothing } else { was[pc] };
        assert_eq!(words[pc], want, "pc {pc}");
        if !is_try(pc) {
            assert_eq!(paired[pc], was[pc], "what stands behind is still there");
        }
        // By itself each is what it is in the other table.
        let d = code[pc].as_ref().expect("an instruction");
        assert_eq!(paired[pc].alone(d), words[pc], "pc {pc}");
        assert_eq!(was[pc].alone(d), was[pc], "with a record, pc {pc}");
    }
    let [first, second, back] = [paired[0], paired[2], paired[11]];
    assert_eq!(first.opcode(), Op::NOP);
    assert_eq!((Operands::a(first), Operands::pair(first)), (2, 0x1234));
    assert_eq!((second.opcode(), Operands::sbx(second)), (Op::JMP, -2));
    assert_eq!((back.opcode(), Operands::sbx(back)), (Op::JMP, -8));
    assert_eq!([paired[4], paired[5], paired[7], paired[9]], [nothing; 4]);
}

/// A `nop` behind the read of a field says what the read is for, and so does a second one
/// behind the read of an element ([`note`](cig_bytecode::opcode::note)). A `try.leave`
/// there does nothing either, and says nothing.
#[test]
fn a_read_at_the_end_of_a_try_raises_an_error_of_its_own() {
    let src = "\
pull field(o) {\n  roll t = 0\n  try {\n    t = o.nope\n  } ashtray e {\n    t = e.message\n  }\n  snuff t\n}\n\
pull element(xs, k) {\n  roll t = 0\n  try {\n    t = xs[k]\n  } ashtray e {\n    t = e.message\n  }\n  snuff t\n}\n\
exhale field([1])\nexhale field({hope: 1})\nexhale element([1], 7)\nexhale element({a: 1}, 7)\nexhale element(null, 7)\n";
    let m = lowered(src);
    let has = |child: usize, ops: &[Op]| {
        let code = m.main.children[child].instrs.iter();
        let code: Vec<Option<Op>> = code.map(|i| i.op()).collect();
        let is = |some: &[Option<Op>]| some.iter().zip(ops).all(|(is, op)| *is == Some(*op));
        code.windows(ops.len()).any(is)
    };
    assert!(has(0, &[Op::GETFIELD, Op::TRY_LEAVE]));
    assert!(has(1, &[Op::GETINDEX, Op::NOP, Op::TRY_LEAVE]));
    assert_eq!(
        script_agrees_under_bodies(src, 0),
        "list has no member `nope`\nmap has no key `nope`\n\
         index 7 is out of range for a list of 1\nmap key must be a string, got int\n\
         cannot index into null\n"
    );
}

/// A `try.enter` and a `try.leave` of two words, which no lowering writes, are nothing
/// either: the general path or the loop across frames goes on behind both words.
#[test]
fn a_try_of_two_words_opens_nothing_either() {
    let wide = |i: Instr| vec![wide_prefix(0, 0), i];
    for (by, want) in [(0, "9"), (4, "2")] {
        let code = [
            vec![
                Instr::asbx(Op::LOADINT, 0, 8),
                Instr::asbx(Op::LOADINT, 2, by),
            ],
            wide(Instr::abx(Op::TRY_ENTER, 0, 0)),
            vec![abc(Op::DIV, 0, 0, 2)], // pc 4
            wide(abc(Op::TRY_LEAVE, 0, 0, 0)),
            vec![Instr::asbx(Op::JMP, 0, 3)],
            vec![Instr::asbx(Op::LOADINT, 0, 9)], // pc 8: the catch
            wide(abc(Op::TRY_LEAVE, 0, 0, 0)),
            vec![ret(0)],
        ];
        let mut f = main_fn(3, code.concat());
        f.handlers = vec![takes(4, 7, 8)];
        let m = module(f);
        assert!(with_tries(&m.main).1.is_empty(), "it is quiet");
        let (said, [by_place, by_record]) = caught(|| ok(&m));
        assert_eq!((said.as_str(), by_place > 0, by_record), (want, by == 0, 0));
        assert_eq!(kept(|| ok(&m)), want);
    }
}

/// Every instruction of these scripts raises an error in its turn, in place of what
/// it did. The error goes to the catch that a record sends it to, or out of the
/// function, whatever the function has become by that.
#[test]
fn an_error_at_any_instruction_goes_where_a_record_sends_it() {
    let (mut ran, mut quiet_ones, mut taken) = (0, 0, 0);
    for (src, _) in PLACES {
        let m = lowered(src);
        let mut paths = vec![vec![]];
        while let Some(path) = paths.pop() {
            let of = |m: &Module| {
                let step = |f: &BcFunction, k: &usize| f.children[*k].clone();
                path.iter().fold(m.main.clone(), |f, k| step(&f, k))
            };
            let f = of(&m);
            paths.extend((0..f.children.len()).map(|k| [&path[..], &[k]].concat()));
            let pcs = cig_bytecode::first_word_pcs(&f.instrs).expect("decodes");
            for pc in pcs.iter() {
                let mut raises = m.clone();
                let mut at = &mut raises.main;
                for k in &path {
                    at = &mut at.children[*k];
                }
                at.instrs[pc as usize] = abc(Op::THROW, 0, 0, 0);
                // One that follows reads what a call left, or the like.
                if verify_module(&raises).is_err() {
                    continue;
                }
                ran += 1;
                quiet_ones += usize::from(!with_tries(&raises.main).0.is_empty());
                let run = || left_by(&mut interp(), &program(&raises), 5_000);
                let (quiet, [by_place, _]) = caught(run);
                taken += by_place;
                let recorded = kept(run);
                assert_eq!(quiet, recorded, "{src}: pc {pc} of {path:?}");
                // And with a body that runs one instruction at a time.
                let bodies = || {
                    let p = program_with_test_bodies(&raises);
                    left_by(&mut interp(), &p, 5_000)
                };
                assert_eq!(
                    in_style(STYLES[2], bodies),
                    recorded,
                    "{src}: {pc} {path:?}"
                );
            }
        }
    }
    assert!(
        ran > 500 && quiet_ones > 450 && taken > 500,
        "{ran} {quiet_ones} {taken}"
    );
}

/// Writes a function of tries inside each other, in loops, in catches and in `finally`s
/// that errors come into, with errors that are raised in some turns and not in others, and
/// now and then a thing that no lowering writes: a `try.leave` that is missing, a range that
/// is one instruction off, a jump into or out of the middle of something.
struct Weaver<'r> {
    rng: &'r mut Rng,
    code: Vec<Instr>,
    handlers: Vec<HandlerEntry>,
    /// The tests whose jump goes anywhere further on.
    anywhere: Vec<usize>,
    /// One in so many is written wrong.
    slips: u64,
}

impl Weaver<'_> {
    fn slip(&mut self) -> bool {
        self.rng.below(self.slips) == 0
    }

    /// `R2` counts one up, and `R3` says whether that is one of the numbers that
    /// leave so much when divided by four: every fourth, or none.
    fn now_and_then(&mut self) {
        let so_much = self.rng.below(4) as u8;
        self.code.push(abc(Op::ADDK, 2, 2, 0));
        self.code.push(abc(Op::MODK, 3, 2, 3));
        self.code.push(abc(Op::EQK, 3, 3, so_much));
    }

    fn block(&mut self, depth: u32, nest: u8) {
        for _ in 0..1 + self.rng.below(3) {
            match self.rng.below(if depth < 4 { 16 } else { 8 }) {
                0 => self.code.push(steps(nest, 1)),
                1 => self.code.push(abc(Op::EXHALE, 2, 1, 0)),
                2..=4 => {
                    self.now_and_then();
                    self.code.push(Instr::asbx(Op::TESTN, 3, 1));
                    self.code.push(abc(Op::THROW, 2, 0, 0));
                }
                5 | 6 => {
                    // A function that raises in some turns as well.
                    self.code.push(abc(Op::MOV, 6, 2, 0));
                    self.code.push(abc(Op::MOV, 5, 4, 0));
                    self.code.push(abc(Op::CALL, 5, 1, 0));
                }
                7 if self.slip() => {
                    self.now_and_then();
                    self.anywhere.push(self.code.len());
                    self.code.push(Instr::asbx(Op::TESTN, 3, 0));
                }
                7 => self.now_and_then(),
                8..=10 => {
                    let head = self.code.len() as i16;
                    self.code.push(steps(nest + 1, 1));
                    self.block(depth + 1, nest + 1);
                    self.now_and_then();
                    let back = head - self.code.len() as i16 - 1;
                    self.code.push(Instr::asbx(Op::TESTN, 3, back));
                    self.code.push(steps(nest, 0));
                }
                _ => self.a_try(depth, nest),
            }
        }
    }

    fn a_try(&mut self, depth: u32, nest: u8) {
        let h = self.handlers.len();
        self.handlers.push(takes(0, 0, 0));
        self.code.push(Instr::abx(Op::TRY_ENTER, 0, h as u16));
        // It has a catch, or a `finally` for errors alone, or both.
        let has = self.rng.below(4);
        let (has_a_catch, has_a_finally) = (has != 1, has % 3 != 0);
        // A way out closes one with a `finally`, or goes into that.
        let closes = u8::from(has_a_finally) ^ u8::from(self.slip());
        let mut from = self.code.len() as u32;
        self.block(depth + 1, nest);
        if !self.slip() {
            self.code.push(abc(Op::TRY_LEAVE, closes, 0, 0));
        }
        let mut to = self.code.len() as u32;
        let mut over = vec![self.code.len()];
        self.code.push(Instr::asbx(Op::JMP, 0, 0));
        let mut catch = self.code.len() as u32;
        if has_a_catch {
            self.code.push(abc(Op::EXHALE, 2, 1, 0));
            self.block(depth + 1, nest);
            if !self.slip() {
                self.code.push(abc(Op::TRY_LEAVE, closes, 0, 0));
            }
        }
        let mut finally = RESERVED_U32;
        if has_a_finally {
            if has_a_catch {
                over.push(self.code.len());
                self.code.push(Instr::asbx(Op::JMP, 0, 0));
            }
            finally = self.code.len() as u32;
            catch = if has_a_catch { catch } else { finally };
            self.code.push(abc(Op::EXHALE, 2, 1, 0));
            self.block(depth + 1, nest);
            // In some turns it drops the error, and goes on behind the `try`.
            if self.rng.below(2) == 0 {
                self.now_and_then();
                self.code.push(Instr::asbx(Op::TESTN, 3, 2));
                self.code.push(abc(Op::TRY_LEAVE, 1, 0, 0));
                over.push(self.code.len());
                self.code.push(Instr::asbx(Op::JMP, 0, 0));
            }
            if !self.slip() {
                self.code.push(abc(Op::TRY_LEAVE, 0, 0, 0));
            }
        }
        for at in over {
            let by = self.code.len() - at - 1;
            self.code[at] = Instr::asbx(Op::JMP, 0, by as i16);
        }
        if self.slip() {
            match self.rng.below(3) {
                0 => from += 1,
                1 => to -= 1,
                _ => to += 1,
            }
        }
        self.handlers[h] = HandlerEntry {
            finally_pc: finally,
            ..takes(from, to, catch)
        };
    }

    /// The module whose top level the function is, or whose top level calls it: then
    /// it's above a body.
    fn module(mut self) -> Module {
        self.code.extend([
            Instr::asbx(Op::LOADINT, 2, 0),
            Instr::abx(Op::CLOSURE, 4, 0),
        ]);
        self.block(0, 0);
        self.block(0, 0);
        self.code.push(ret(2));
        for at in &self.anywhere {
            let to = at + 1 + self.rng.below((self.code.len() - at - 1) as u64) as usize;
            self.code[*at] = Instr::asbx(Op::TESTN, 3, (to - at - 1) as i16);
        }
        let mut f = main_fn(7, self.code);
        f.handlers = self.handlers;
        f.constants = [1, 0, 2, 4, 3].map(Constant::Int).to_vec();
        // It raises for one number in five. When the budget ends in it, the error says
        // whether the caller is in a loop.
        let code = vec![
            steps(0, 1),
            abc(Op::MODK, 1, 0, 0),
            abc(Op::DIV, 1, 0, 1),
            ret(1),
        ];
        let mut child = child_fn("f", 1, 2, code);
        child.constants = vec![Constant::Int(5)];
        f.children = vec![child];
        if self.rng.below(2) == 0 {
            return module(f);
        }
        (f.name, f.kind) = ("w".to_string(), FuncKind::Pull);
        let call = vec![
            Instr::abx(Op::CLOSURE, 0, 0),
            abc(Op::CALL, 0, 0, 0),
            ret(0),
        ];
        let mut top = main_fn(1, call);
        top.children = vec![f];
        module(top)
    }
}

/// Modules with tries of any shape: which are quiet can't be told by what they do.
#[test]
fn any_module_runs_the_same_whether_its_tries_are_recorded_or_not() {
    let all: Vec<Style> = styles().collect();
    let mut rng = Rng(0x51AF_D7ED_558C_CD25);
    let (mut quiet_ones, mut others, mut refused) = (0u64, 0u64, 0);
    let (mut taken, mut by_others, mut waited) = (0, 0, 0);
    while quiet_ones + others < rounds(6_000) {
        let slips = [50, 300][rng.below(2) as usize];
        let m = Weaver {
            rng: &mut rng,
            code: Vec::new(),
            handlers: Vec::new(),
            anywhere: Vec::new(),
            slips,
        }
        .module();
        if verify_module(&m).is_err() {
            refused += 1;
            continue;
        }
        let is_quiet = !with_tries(&m.main).0.is_empty();
        if !is_quiet && with_tries(&m.main).1.is_empty() {
            continue;
        }
        let budget = 1 + rng.below(200);
        let by = |p: &Rc<Program>| left_by(&mut interp(), p, budget);
        let before = WAITED.get();
        let (quiet, [by_place, by_record]) = caught(|| by(&program(&m)));
        waited += WAITED.get() - before;
        let recorded = kept(|| by(&program(&m)));
        assert_eq!(quiet, recorded, "{m:?}");
        assert!(by_place == 0 || is_quiet && by_record == 0, "{m:?}");
        (taken, by_others) = (taken + by_place, by_others + by_record);
        match is_quiet {
            true => quiet_ones += 1,
            false => others += 1,
        }
        let style = all[rng.below(all.len() as u64) as usize];
        let alone = rng.below(2) == 0;
        let bodies = in_style(style, || by(&with_bodies(program(&m), alone)));
        assert_eq!(bodies, recorded, "{}, {alone}: {m:?}", style.0);
    }
    let said = format!("{quiet_ones} {others} {refused} {taken} {by_others} {waited}");
    assert!(quiet_ones > others && others > rounds(600), "{said}");
    assert!(taken > quiet_ones && by_others > others, "{said}");
    assert!(waited > rounds(1_000), "{said}");
}

/// The handler of `from..to`, with its catch at `catch` and what it reads in `R1`.
fn takes(from: u32, to: u32, catch: u32) -> HandlerEntry {
    HandlerEntry {
        pc_start: from,
        pc_end: to,
        handler_pc: catch,
        catch_reg: 1,
        finally_pc: RESERVED_U32,
    }
}

/// A catch is in as many loops as its `try`, whatever the error was raised in. What a
/// lowering writes says so itself with a `steps`, first of all. A catch that calls a
/// function before that shows it by the error that function raises at the budget's end.
#[test]
fn a_catch_is_in_as_many_loops_as_its_try_from_its_first_instruction_on() {
    for (its, raised) in [(0, 0), (0, 1), (1, 1), (1, 2), (2, 0)] {
        let code = vec![
            Instr::abx(Op::CLOSURE, 0, 0),
            steps(its, 1),
            Instr::abx(Op::TRY_ENTER, 0, 0),
            steps(raised, 1), // pc 3
            abc(Op::THROW, 0, 0, 0),
            abc(Op::CALL, 0, 0, 0), // pc 5: the catch
            abc(Op::TRY_LEAVE, 0, 0, 0),
            ret(0),
        ];
        let mut f = main_fn(2, code);
        f.handlers = vec![takes(3, 5, 5)];
        let called = vec![steps(0, 1), abc(Op::LOADNULL, 0, 0, 0), ret(0)];
        f.children = vec![child_fn("f", 0, 1, called)];
        let m = module(f);
        assert!(with_tries(&m.main).1.is_empty(), "it is quiet");
        let by = |p: Rc<Program>| left_by(&mut interp(), &p, 2).0;
        let said = by(program(&m));
        let in_a_loop = said.contains("your loop never ends");
        assert_eq!(in_a_loop, its > 0, "{its} {raised}: {said}");
        assert_eq!(kept(|| by(program(&m))), said);
        assert_eq!(by(program_with_test_bodies(&m)), said);
    }
}

/// An error in each turn of a loop, caught beside it. The body is left for it and entered
/// again in the next turn. That is no guess that failed, and costs more than one: so it is
/// counted as one, whoever raised it, and the way in is given up where the body has little to
/// do between two of them.
#[test]
fn a_way_in_behind_an_error_in_each_turn_is_given_up() {
    let entries = |raises: &str, last: &str, func: usize, steps: i64, impatient: bool| {
        let turn =
            format!("  try {{\n    t += {raises}\n  }} ashtray {{\n    t += 1\n  }}{last}\n");
        let before = "pull f(x, y) { snuff x / y }\nstick none = []\nroll t = 0\n";
        let src = format!("{before}for i in 0..500 {{\n{turn}  t += 1\n}}\nexhale t\n");
        let m = lowered(&src);
        // The body has the frame from the first instruction of the `try` on, and `f` whole.
        let at = [m.main.handlers[0].pc_start, 0][func];
        leaving(None, Some((at, steps, false)), impatient, || {
            let before = entered();
            let p = program_resuming_at(&m, func, &[at]);
            let (out, r) = vm_run_bare(&p, Vec::new());
            r.expect("ran");
            assert_eq!(out, "1000\n");
            let times = entered() - before;
            // With its one way in closed the function has no body any more.
            let proto = p.funcs.get(func).expect("it was loaded");
            assert_eq!(proto.native.get().body(), times == 500, "{raises}");
            times
        })
    };
    // Out of a function that it called, and of its own. With a `finally`, too: one that is
    // written out, and one in which a function is, so that the VM keeps a record of the `try`.
    let finally = " finally {\n    t += 0\n  }";
    let kept = " finally {\n    t += [0].map(pack(v) => v)[0]\n  }";
    let (called, own) = ("f(i, 0)", "none[i]");
    for (raises, last) in [(called, ""), (own, ""), (own, finally), (own, kept)] {
        let entries = |steps, impatient| entries(raises, last, 0, steps, impatient);
        // A body that is there to be tested is entered whatever it's left for.
        assert_eq!(entries(0, false), 500, "{raises}");
        // Two steps of its own for each error, and sixteen.
        assert_eq!(entries(2, true), 64, "{raises}");
        assert_eq!(entries(16, true), 500, "{raises}");
    }
    // An error that nobody takes in its own function ends the call, and is no turn of a loop.
    assert_eq!(entries("f(i, 0)", "", 1, 2, true), 500);
}

/// `f(x)`: where `x` is true the `try` is opened, and either way the code goes on to
/// its body. The run's own way says whether its error is caught, so no table can.
#[test]
fn an_instruction_reached_in_and_out_of_a_try_goes_by_the_record() {
    let mut f = child_fn(
        "f",
        1,
        2,
        vec![
            Instr::asbx(Op::TESTN, 0, 1),
            Instr::abx(Op::TRY_ENTER, 0, 0),
            abc(Op::THROW, 0, 0, 0), // pc 2: in the `try`, and in none
            Instr::asbx(Op::LOADINT, 1, 7),
            ret(1),
        ],
    );
    f.handlers = vec![takes(2, 3, 3)];
    assert!(with_tries(&f).0.is_empty());
    let calls = |x: u8| {
        let mut m = main_fn(
            2,
            vec![
                Instr::abx(Op::CLOSURE, 0, 0),
                abc(Op::LOADBOOL, 1, x, 0),
                abc(Op::CALL, 0, 1, 0),
                ret(0),
            ],
        );
        m.children = vec![f.clone()];
        module(m)
    };
    let (seven, by) = caught(|| ok(&calls(1)));
    assert_eq!((seven.as_str(), by[0], by[1] > 0), ("7", 0, true));
    let (e, by) = caught(|| err(&calls(0)));
    assert_eq!((e.message.as_str(), by), ("false", [0, 0]));
}

/// A tail call that can't be made is an error of the function that makes it, whatever
/// the one it calls would have at the same pc: here a `try`.
#[test]
fn a_tail_call_that_fails_is_offered_to_the_function_that_makes_it() {
    // `g` catches what is raised in its first instructions. `f` calls it, and then with
    // an argument too many.
    let mut g = child_fn(
        "g",
        1,
        3,
        vec![
            Instr::abx(Op::TRY_ENTER, 0, 0),
            abc(Op::THROW, 0, 0, 0), // pc 1
            abc(Op::THROW, 0, 0, 0), // pc 2: where `f` has its tail call
            Instr::asbx(Op::LOADINT, 2, 9),
            ret(2),
        ],
    );
    g.handlers = vec![takes(1, 3, 3)];
    let calls = |n: u8, with_a_try: bool| {
        let mut f = child_fn(
            "f",
            1,
            4,
            vec![
                match with_a_try {
                    true => Instr::abx(Op::TRY_ENTER, 0, 0),
                    false => abc(Op::NOP, 0, 0, 0),
                },
                Instr::abx(Op::CLOSURE, 1, 0),
                abc(Op::TAILCALL, 1, n, 0), // pc 2
                Instr::asbx(Op::LOADINT, 3, 8),
                ret(3),
            ],
        );
        if with_a_try {
            f.handlers = vec![takes(1, 3, 3)];
        }
        f.children = vec![g.clone()];
        let mut m = main_fn(
            2,
            vec![
                Instr::abx(Op::CLOSURE, 0, 0),
                Instr::asbx(Op::LOADINT, 1, 5),
                abc(Op::CALL, 0, 1, 0),
                ret(0),
            ],
        );
        m.children = vec![f];
        module(m)
    };
    assert_eq!(ok(&calls(1, false)), "9");
    assert_eq!(ok(&calls(1, true)), "9");
    assert_eq!(err(&calls(2, false)).code, "E401");
    assert_eq!(ok(&calls(2, true)), "8");
}

/// The same where the stack has no room for the frame of the one that is called.
#[test]
#[ignore = "sets the process's allocation ceiling: run alone, by exact name"]
fn a_tail_call_with_no_room_for_its_frame_is_offered_to_the_function_that_makes_it() {
    let size = crate::value::COUNTED as usize;
    std::env::set_var("CIG_MAX_ALLOC", (1000 * size).to_string());
    assert_eq!(
        crate::value::max_alloc(),
        1000 * size,
        "set before first use"
    );
    let mut g = child_fn(
        "g",
        0,
        5000,
        vec![
            Instr::abx(Op::TRY_ENTER, 0, 0),
            abc(Op::LOADNULL, 0, 0, 0),
            abc(Op::LOADNULL, 0, 0, 0), // pc 2: where `f` has its tail call
            Instr::asbx(Op::LOADINT, 2, 9),
            ret(2),
        ],
    );
    g.handlers = vec![takes(1, 3, 3)];
    for with_a_try in [false, true] {
        let mut f = child_fn(
            "f",
            0,
            4,
            vec![
                match with_a_try {
                    true => Instr::abx(Op::TRY_ENTER, 0, 0),
                    false => abc(Op::NOP, 0, 0, 0),
                },
                Instr::abx(Op::CLOSURE, 1, 0),
                abc(Op::TAILCALL, 1, 0, 0), // pc 2
                Instr::asbx(Op::LOADINT, 3, 8),
                ret(3),
            ],
        );
        if with_a_try {
            f.handlers = vec![takes(1, 3, 3)];
        }
        f.children = vec![g.clone()];
        let mut m = main_fn(
            1,
            vec![
                Instr::abx(Op::CLOSURE, 0, 0),
                abc(Op::CALL, 0, 0, 0),
                ret(0),
            ],
        );
        m.children = vec![f];
        for mode in [false, true] {
            let run = || {
                let mut i = interp();
                let r = run(&mut i, &program(&module(m.clone())));
                assert_eq!((i.call_depth_for_tests(), i.loop_depth), (0, 0));
                r.map_or_else(|e| e.code.to_string(), |v| v.repr())
            };
            let got = if mode { kept(run) } else { run() };
            assert_eq!(got, if with_a_try { "8" } else { "E514" });
        }
    }
}

// ----- random scripts --------------------------------------------------------------

/// Writes a script whose functions call the ones above them, with a `try` in each
/// other place and an error where nobody looks for one: a place past a list's end, a
/// division by zero, a `cough`, a call of what is no function, on whatever way
/// through loops and out of them the numbers take.
struct Writer<'r> {
    rng: &'r mut Rng,
    out: String,
    /// How many functions are there to be called.
    functions: u64,
    /// Numbers for names, so that none is there twice.
    names: u32,
    /// How many statements it is still to have, about.
    left: u32,
    /// So many of eight tries have a `finally`.
    finallys: u64,
    /// None of those has a function or a burn in it, so it can be written out.
    are_plain: bool,
    /// In so many of those is what is being written.
    in_plain: u32,
    /// Some of its burns are in tries.
    loud: bool,
}

/// What a statement stands in.
#[derive(Clone, Copy)]
struct Inside {
    depth: usize,
    function: bool,
    a_loop: bool,
    burn: bool,
}

impl Writer<'_> {
    fn line(&mut self, inside: Inside, s: &str) {
        self.out.push_str(&"  ".repeat(inside.depth));
        self.out.push_str(s);
        self.out.push('\n');
    }

    fn name(&mut self, of: &str) -> String {
        self.names += 1;
        format!("{of}{}", self.names)
    }

    /// Mostly a number. `deep` is how many more it can be made of.
    fn number(&mut self, deep: u32) -> String {
        let k = self.rng.below(5);
        let all = if deep == 0 { 5 } else { 13 };
        match self.rng.below(all) {
            0 => "t".to_string(),
            1 => "a".to_string(),
            2 => "b".to_string(),
            3 => k.to_string(),
            4 => "len(xs)".to_string(),
            5 => format!("({} + {})", self.number(deep - 1), self.number(deep - 1)),
            6 => format!("({} - {k})", self.number(deep - 1)),
            7 => format!("xs[{} % 4]", self.number(deep - 1)),
            8 => format!("12 / ({} % 3)", self.number(deep - 1)),
            9 => format!("({} % 7)", self.number(deep - 1)),
            10 => format!("m.k{}", k % 2),
            _ if self.functions > 0 => {
                let f = self.rng.below(self.functions);
                let (x, y) = (self.number(deep - 1), self.number(deep - 1));
                match self.rng.below(3) {
                    0 if self.in_plain == 0 => {
                        format!("[{x}, {k}].map(pack(v) => f{f}(v, {k}))[{}]", k % 3)
                    }
                    1 => format!("m.f({x}, {y})"),
                    _ => format!("f{f}({x}, {y})"),
                }
            }
            _ => format!("({k} * {})", self.number(deep - 1)),
        }
    }

    fn block(&mut self, inside: Inside) {
        for _ in 0..1 + self.rng.below(4) {
            // Behind a way out nothing is written: nothing leads there.
            if self.statement(inside) {
                return;
            }
        }
    }

    /// In a `finally`: a loop with a `try` in it, whose own `finally` drops what comes to
    /// it in some turns. What came to the one around goes on behind all that.
    fn another_in_a_loop(&mut self, inside: Inside) {
        let in_the_loop = Inside {
            depth: inside.depth + 1,
            a_loop: true,
            ..inside
        };
        let in_the_try = Inside {
            depth: inside.depth + 2,
            ..in_the_loop
        };
        let i = self.name("i");
        self.line(inside, &format!("for {i} in 0..3 {{"));
        self.line(in_the_loop, "try {");
        self.block(in_the_try);
        if inside.function {
            let n = self.number(1);
            self.line(
                in_the_try,
                &format!("if {n} % 2 == 0 {{ snuff [{i}, {n}] }}"),
            );
        }
        if self.rng.below(2) == 0 {
            let e = self.name("e");
            self.line(in_the_loop, &format!("}} ashtray {e} {{"));
            self.block(in_the_try);
        }
        self.line(in_the_loop, "} finally {");
        let (out, which) = (self.rng.below(2) as usize, self.rng.below(3));
        let out = ["break", "continue"][out];
        self.line(in_the_try, &format!("if {i} >= {which} {{ {out} }}"));
        self.block(in_the_try);
        self.line(in_the_loop, "}");
        self.line(inside, "}");
    }

    /// One statement. Whether it leaves its block whatever happens.
    fn statement(&mut self, inside: Inside) -> bool {
        let within = Inside {
            depth: inside.depth + 1,
            ..inside
        };
        self.left = self.left.saturating_sub(1);
        let ends = inside.depth >= 6 || self.left == 0;
        let n = self.number(2);
        match self.rng.below(if ends { 9 } else { 24 }) {
            0..=2 => self.line(inside, &format!("t = ({n}) % 100")),
            3 => self.line(inside, &format!("xs.push({n})")),
            4 | 5 => {
                let at = self.name("at ");
                self.line(inside, &format!("exhale \"{at}\", {n}"));
            }
            6 if self.rng.below(3) == 0 => {
                match self.rng.below(5) {
                    0 => self.line(inside, "cough {code: t, message: \"m${a}\"}"),
                    _ => self.line(inside, &format!("cough \"c${{t}} ${{{n}}}\"")),
                }
                return true;
            }
            7 if inside.a_loop && self.rng.below(2) == 0 => {
                let out = ["break", "continue"][self.rng.below(2) as usize];
                self.line(inside, out);
                return true;
            }
            8 if inside.function && self.rng.below(2) == 0 => {
                self.line(inside, &format!("snuff {n}"));
                return true;
            }
            6..=8 => {
                // It goes through each `finally` around it, and past every catch.
                let seldom = if self.finallys == 0 { 60 } else { 20 };
                if self.rng.below(seldom) == 0 {
                    self.line(inside, "exit(4)");
                } else {
                    self.line(inside, &format!("m.k{} = {n}", self.names % 2));
                }
            }
            9..=16 => {
                self.line(inside, "try {");
                self.block(within);
                let has_a_finally = self.rng.below(8) < self.finallys;
                if !has_a_finally || self.rng.below(2) == 0 {
                    let e = self.name("e");
                    self.line(inside, &format!("}} ashtray {e} {{"));
                    if self.rng.below(3) > 0 {
                        self.line(within, &format!("exhale {e}.message, {e}.line, {e}.code"));
                    }
                    self.block(within);
                }
                if has_a_finally {
                    self.line(inside, "} finally {");
                    let at = self.name("finally ");
                    self.line(within, &format!("exhale \"{at}\", t"));
                    self.in_plain += u32::from(self.are_plain);
                    if !ends && self.rng.below(3) == 0 {
                        self.another_in_a_loop(within);
                    }
                    if self.rng.below(4) > 0 {
                        self.block(within);
                    }
                    self.in_plain -= u32::from(self.are_plain);
                }
                self.line(inside, "}");
            }
            17 | 18 => {
                self.line(inside, &format!("if {n} % 2 == {} {{", self.names % 2));
                self.block(within);
                if self.rng.below(2) == 0 {
                    self.line(inside, "} else {");
                    self.block(within);
                }
                self.line(inside, "}");
            }
            19 | 20 => {
                let (i, to) = (self.name("i"), 1 + self.rng.below(4));
                self.line(inside, &format!("for {i} in 0..{to} {{"));
                self.line(within, &format!("t += {i}"));
                self.block(Inside {
                    a_loop: true,
                    ..within
                });
                self.line(inside, "}");
            }
            21 => {
                let (w, to) = (self.name("w"), 1 + self.rng.below(4));
                self.line(inside, &format!("roll {w} = 0"));
                self.line(inside, &format!("while {w} < {to} {{"));
                self.line(within, &format!("{w} += 1"));
                self.block(Inside {
                    a_loop: true,
                    ..within
                });
                self.line(inside, "}");
            }
            22 | 23 if self.in_plain > 0 => self.line(inside, &format!("t += {n} % 5")),
            22 if self.loud || !inside.burn => {
                self.line(inside, "burn {");
                self.block(Inside {
                    burn: true,
                    ..within
                });
                self.line(inside, "}");
            }
            _ => {
                // A variable that closures share.
                let g = self.name("g");
                self.line(inside, &format!("stick {g} = pack(x) => t + x + {n}"));
                self.line(inside, &format!("t = {g}(a) % 100"));
            }
        }
        false
    }

    fn script(mut self) -> String {
        let nothing = Inside {
            depth: 0,
            function: false,
            a_loop: false,
            burn: false,
        };
        let first =
            "stick xs = [a, b, 5]\nstick m = {k0: a, k1: 7, f: pack(x, y) => x - y}\nroll t = b\n";
        for k in 0..1 + self.rng.below(3) {
            self.out.push_str(&format!("pull f{k}(a, b) {{\n"));
            for l in first.lines() {
                self.out.push_str(&format!("  {l}\n"));
            }
            let inside = Inside {
                depth: 1,
                function: true,
                ..nothing
            };
            self.block(inside);
            self.block(inside);
            self.out.push_str("  exhale \"end\", t\n  snuff t\n}\n");
            self.functions = k + 1;
        }
        self.out.push_str("stick a = 3\nstick b = 1\n");
        self.out.push_str(first);
        for (k, args) in ["1, 2", "0, 0", "a, 5"].iter().enumerate() {
            let f = k as u64 % self.functions;
            self.out.push_str(&format!(
                "try {{\n  exhale f{f}({args})\n}} ashtray e {{\n  exhale e.message, e.line\n}}\n"
            ));
        }
        self.block(nothing);
        self.out
    }
}

/// What came of so many random scripts.
#[derive(Default, Debug)]
struct Came {
    scripts: u64,
    quiet: u64,
    others: u64,
    /// Of the quiet ones, those that have a `finally`, whose copies are written out.
    written: u64,
    /// By where they were raised, and by a record.
    caught: [u64; 2],
    /// Errors that waited in a `finally` of a quiet one.
    waited: u64,
}

/// So many random scripts from `seed` on, each run by the tree-walker, by the VM, by the
/// VM with a record of every `try`, and in one of the tests' styles of body: with a
/// budget that is enough for most, and with two that end somewhere in it.
fn random_scripts(seed: u64, rounds: u64) -> Came {
    let mut rng = Rng(seed);
    let mut came = Came::default();
    let all: Vec<Style> = styles().collect();
    while came.scripts < rounds {
        let loud = rng.below(4) == 0;
        let finallys = [0, 2, 5][rng.below(3) as usize];
        let are_plain = rng.below(4) > 0;
        let more = rng.below(60) as u32;
        let src = Writer {
            rng: &mut rng,
            out: String::new(),
            functions: 0,
            names: 0,
            left: 20 + more,
            finallys,
            are_plain,
            in_plain: 0,
            loud,
        }
        .script();
        let ast = crate::syntax::parse(&src).unwrap_or_else(|e| panic!("{src}\n{}", e.message));
        let report = crate::check::check(&ast, &[]);
        assert!(report.ok(), "{src}\n{:?}", report.errors);
        let lowered = crate::lower::module_bytes(&ast, "t.cig");
        let bytes = lowered.unwrap_or_else(|e| panic!("{src}\n{e:?}"));
        let (quiet, others) = {
            let m = parse_module(&bytes).expect("a module");
            let (quiet, others) = with_tries(&m.main);
            // Whatever a lowering writes without a `finally` and a burn is quiet.
            let has_one =
                |f: &&BcFunction| (f.handlers.iter()).any(|h| h.finally_pc != RESERVED_U32);
            for f in &others {
                assert!(has_one(f) || !f.regions.is_empty(), "{src}");
            }
            came.written += quiet.iter().filter(|f| has_one(f)).count() as u64;
            (quiet.len() as u64, others.len() as u64)
        };
        let run_one = |p: Rc<Program>, budget: u64| {
            let (buf, mut i) = (Buf::default(), interp());
            i.set_max_steps(budget);
            i.out = Box::new(buf.clone());
            let r = run_script(&mut i, &p).err();
            assert_eq!((i.loop_depth, i.call_depth_for_tests()), (0, 0), "{src}");
            let steps = i.steps();
            ((buf.text(), ending(r, i.exit_requested)), steps)
        };
        let open = || super::super::open(bytes.clone()).expect("opens");
        // Some go on for long: calls in loops in calls.
        const MOST: u64 = 600;
        let mut budget = MOST;
        for _ in 0..3 {
            let want = walked(&src, budget);
            let waited = WAITED.get();
            let ((got, steps), by) = caught(|| run_one(open(), budget));
            assert_eq!(got, want, "{src}(budget {budget})");
            came.waited += WAITED.get() - waited;
            came.caught = [came.caught[0] + by[0], came.caught[1] + by[1]];
            let recorded = kept(|| run_one(open(), budget));
            assert_eq!((got, steps), recorded, "{src}(budget {budget})");
            let style = all[rng.below(all.len() as u64) as usize];
            let alone = rng.below(2) == 0;
            let (bodied, _) = in_style(style, || run_one(with_bodies(open(), alone), budget));
            assert_eq!(bodied, want, "{src}{}, {alone} (budget {budget})", style.0);
            budget = 1 + rng.below(steps.min(MOST));
        }
        came.scripts += 1;
        came.quiet += quiet;
        came.others += others;
    }
    came
}

#[test]
fn random_scripts_with_tries_run_as_the_tree_walker_runs_them() {
    let came = random_scripts(0x7A3B_19E4_C0DE_5EED, rounds(500));
    let n = came.scripts;
    assert!(came.quiet > n && came.others > n / 4, "{came:?}");
    assert!(came.caught[0] > 3 * n && came.caught[1] > n, "{came:?}");
    assert!(came.written > n / 16 && came.waited > n / 16, "{came:?}");
}

/// So many of them as somebody has time for.
#[test]
#[ignore = "as many as asked for: CIG_RANDOM_TRIES=<seed>:<count> cargo test --release --lib -- --ignored --nocapture so_many_random"]
fn so_many_random_scripts_with_tries_run_as_the_tree_walker_runs_them() {
    let asked = std::env::var("CIG_RANDOM_TRIES").unwrap_or_default();
    let (seed, count) = asked.split_once(':').unwrap_or(("1", "2000"));
    let (seed, count) = (
        seed.parse().expect("a seed"),
        count.parse().expect("a count"),
    );
    println!("{:?}", random_scripts(seed, count));
}
