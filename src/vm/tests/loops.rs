// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Loops on the VM's fast path: a list's next item in the first tier,
//! what starts a loop in the second (`iterprep` over a list, a map or a
//! string, with the room of the loop's last run used again, and
//! `forprep`), and what a walk sees of a list, a map or a string that
//! changes under it. A test that says a tier ran an instruction asks the
//! tier ([`first_tier`], [`second_tier`], [`LIST_ITEMS`]), and does not
//! infer it.

use super::*;

/// `iternext R0, -> 3` over the window `R0..=R3`, with the loop's `steps`
/// and jump back and a `ret` after it: the program and the instruction.
fn next_item() -> (Rc<Program>, DecodedInstr) {
    fast_instr(
        5,
        Instr::asbx(Op::ITERNEXT, 0, 2),
        vec![steps(0, 1), Instr::asbx(Op::LOOP, 0, -3), ret(0)],
    )
}

/// The first tier alone on `d`: where it goes on, or `None` when the
/// instruction is not its to run.
pub(super) fn first_tier<R: FrameRegs + ?Sized>(
    regs: &mut R,
    proto: &Proto,
    d: &DecodedInstr,
) -> Option<usize> {
    let mut i = interp();
    let mut f = Frame::new(0, 0, 0, NO_UPVALUES, 0, 0);
    match fast(regs, &mut i, &mut f, proto, d.pc as usize, Word::of(d), &[]) {
        Some(First::Next(next)) => Some(next),
        Some(First::Leave | First::NoWord) | None => None,
    }
}

/// The second tier alone on `d`, as [`first_tier`].
pub(super) fn second_tier<R: FrameRegs + ?Sized>(
    regs: &mut R,
    proto: &Proto,
    d: &DecodedInstr,
) -> Option<usize> {
    match fast_call(regs, &mut interp(), proto, d) {
        Some(Ok(next)) => Some(next),
        Some(Err(e)) => panic!("raised: {}", e.message),
        None => None,
    }
}

/// A list of every kind of item a script can put in one.
pub(super) fn mixed_items() -> Vec<Value> {
    let mut m = IndexMap::new();
    m.insert("k".to_string(), Value::Int(1));
    vec![
        Value::Int(7),
        Value::str("a"),
        Value::list(vec![Value::Int(1)]),
        Value::map(m),
        Value::Null,
        Value::bool(true),
        Value::float(2.5),
    ]
}

/// What a window's four registers hold, as text.
pub(super) fn shown(regs: &[Value]) -> Vec<String> {
    regs.iter().take(4).map(Value::repr).collect()
}

/// `iternext R0, -> 5` on the window a run is handed (`R1` the list,
/// `R2` the index, `R3` the variable), returning `[R2, R3]` where it
/// went on into the body and `[R3, R2]` where it left the loop.
fn next_item_module() -> Module {
    let mut f = main_fn(
        5,
        vec![
            Instr::asbx(Op::ITERNEXT, 0, 4), // pc 0 -> 5
            abc(Op::NEWLIST, 4, 2, 0),
            abc(Op::APPENDLIST, 4, 2, 0),
            abc(Op::APPENDLIST, 4, 3, 0),
            ret(4),
            abc(Op::NEWLIST, 4, 2, 0), // pc 5
            abc(Op::APPENDLIST, 4, 3, 0),
            abc(Op::APPENDLIST, 4, 2, 0),
            ret(4),
        ],
    );
    f.arity = 4;
    module(f)
}

#[test]
fn the_first_tier_gives_a_lists_next_item_as_the_general_path_gives_it() {
    let (prog, d) = next_item();
    let proto = prog.funcs.get(0).expect("loaded");
    let whole = next_item_module();
    let lists = [Vec::new(), vec![Value::Int(1)], mixed_items()];
    let olds = [Value::Null, Value::str("old"), Value::list(Vec::new())];
    let mut taken = 0;
    let mut ended = 0;
    for items in &lists {
        let n = items.len() as i64;
        for at in [i64::MIN, -1, 0, 1, n - 1, n, n + 1, i64::MAX] {
            for old in &olds {
                let fill = |regs: &mut [Value]| {
                    regs[1] = Value::list(items.clone());
                    regs[2] = Value::Int(at);
                    regs[3] = fresh(old);
                };
                let mut w: Box<Window> = Box::new(std::array::from_fn(|_| Value::Null));
                let mut s = vec![Value::Null; 5];
                fill(&mut w[..]);
                fill(&mut s[..]);
                let first = first_tier(&mut *w, proto, &d);
                let checked = first_tier(&mut s[..], proto, &d);
                let what = format!("{} items at {at}", items.len());
                // A list and an int: the first tier's, whatever the index.
                assert!(first.is_some(), "{what}: the first tier ran it");
                assert_eq!(first, checked, "{what}: on checked registers");
                assert_eq!(shown(&w[..]), shown(&s), "{what}: on checked registers");
                let item = usize::try_from(at).ok().and_then(|i| items.get(i));
                match item {
                    Some(item) => {
                        assert_eq!(first, Some(1), "{what}: on into the body");
                        assert_eq!(w[3].repr(), item.repr(), "{what}: the item");
                        assert_eq!(w[2].repr(), (at + 1).to_string(), "{what}: the index");
                        taken += 1;
                    }
                    None => {
                        assert_eq!(first, Some(3), "{what}: out of the loop");
                        assert_eq!(w[2].repr(), at.to_string(), "{what}: the index stays");
                        assert_eq!(w[3].repr(), old.repr(), "{what}: the variable stays");
                        ended += 1;
                    }
                }
                // The list is free to be changed again, taken or ended.
                let Value::List(list) = &w[1] else {
                    panic!("{what}: R1 {}", w[1].repr());
                };
                assert!(
                    list.try_borrow_mut().is_ok(),
                    "{what}: the borrow is given back"
                );
                // The general path, on a run of the whole instruction with
                // every instruction recorded, and the fast loop on the same
                // run, which counts the item where the first tier gave it.
                let args = || {
                    vec![
                        Value::Null,
                        Value::list(items.clone()),
                        Value::Int(at),
                        fresh(old),
                    ]
                };
                let general = recorded(TestPlan::WHOLE, || {
                    run_function(&mut interp(), &program(&whole), 0, args())
                });
                let before = LIST_ITEMS.with(std::cell::Cell::get);
                let fast = run_function(&mut interp(), &program(&whole), 0, args());
                let given = LIST_ITEMS.with(std::cell::Cell::get) - before;
                let (general, fast) = (general.expect("ran").repr(), fast.expect("ran").repr());
                assert_eq!(fast, general, "{what}: the whole instruction");
                let want = match item {
                    Some(_) => format!("[{}, {}]", w[2].repr(), w[3].repr()),
                    None => format!("[{}, {}]", w[3].repr(), w[2].repr()),
                };
                assert_eq!(fast, want, "{what}: what the tier alone left");
                assert_eq!(
                    given,
                    u64::from(item.is_some()),
                    "{what}: by the first tier"
                );
            }
        }
    }
    assert_eq!((taken, ended), (15, 57));
}

#[test]
fn a_window_that_is_not_a_list_and_an_int_is_not_the_first_tiers() {
    let (prog, d) = next_item();
    let proto = prog.funcs.get(0).expect("loaded");
    let list = || Value::list(vec![Value::Int(1)]);
    let mut m = IndexMap::new();
    m.insert("a".to_string(), Value::Int(1));
    let windows = [
        (Value::Int(5), Value::Int(0)),
        (Value::str("ab"), Value::Int(0)),
        (Value::map(m), Value::Int(0)),
        (Value::Null, Value::Int(0)),
        (list(), Value::Null),
        (list(), Value::float(0.0)),
        (list(), Value::str("0")),
        (list(), Value::bool(false)),
        (list(), list()),
    ];
    for (state, at) in windows {
        let mut w: Box<Window> = Box::new(std::array::from_fn(|_| Value::Null));
        (w[1], w[2], w[3]) = (fresh(&state), fresh(&at), Value::str("old"));
        let before = shown(&w[..]);
        let what = format!("{} {}", state.repr(), at.repr());
        assert_eq!(first_tier(&mut *w, proto, &d), None, "{what}");
        assert_eq!(shown(&w[..]), before, "{what}: nothing written");
        assert_eq!(
            second_tier(&mut *w, proto, &d),
            None,
            "{what}: nor the second's"
        );
        assert_eq!(shown(&w[..]), before, "{what}: nothing written");
    }
    // The second tier has nothing for a list and an int either: what the
    // first tier leaves of an `iternext` is the general path's.
    let mut w: Box<Window> = Box::new(std::array::from_fn(|_| Value::Null));
    (w[1], w[2]) = (list(), Value::Int(0));
    assert_eq!(second_tier(&mut *w, proto, &d), None);
    assert_eq!(shown(&w[..]), ["null", "[1]", "0", "null"]);
    // A window that runs past the registers there are.
    let mut short = vec![Value::Null, list(), Value::Int(0)];
    assert_eq!(first_tier(&mut short[..], proto, &d), None);
    assert_eq!(shown(&short), ["null", "[1]", "0"]);
    // A list the script is changing at this moment is left alone.
    let mut w: Box<Window> = Box::new(std::array::from_fn(|_| Value::Null));
    (w[1], w[2]) = (list(), Value::Int(0));
    let Value::List(held) = w[1].clone() else {
        unreachable!()
    };
    let writing = held.borrow_mut();
    assert_eq!(first_tier(&mut *w, proto, &d), None);
    drop(writing);
    assert_eq!(first_tier(&mut *w, proto, &d), Some(1));
}

#[test]
fn the_first_tier_copies_the_item_and_drops_what_the_variable_held() {
    let (prog, d) = next_item();
    let proto = prog.funcs.get(0).expect("loaded");
    let text = |t: &str| -> (Value, Text) {
        let v = Value::str(t);
        let Value::Str(rc) = &v else { unreachable!() };
        let rc = Text::clone(rc);
        (v, rc)
    };
    let (a, a_rc) = text("owns-a");
    let (b, b_rc) = text("owns-b");
    let (old, old_rc) = text("the variable's own");
    let list = Value::list(vec![a, b]);
    let Value::List(list_rc) = list.clone() else {
        unreachable!()
    };
    let mut w: Box<Window> = Box::new(std::array::from_fn(|_| Value::Null));
    (w[1], w[2], w[3]) = (list, Value::Int(0), old);
    let counts = || {
        (
            List::strong_count(&list_rc),
            Text::count(&a_rc),
            Text::count(&b_rc),
            Text::count(&old_rc),
        )
    };
    assert_eq!(counts(), (2, 2, 2, 2));
    // The first item: copied, the list keeps its own; what the variable
    // held is dropped, and this test's handle is its last.
    let before = LIST_ITEMS.with(std::cell::Cell::get);
    assert_eq!(first_tier(&mut *w, proto, &d), Some(1));
    assert_eq!(counts(), (2, 3, 2, 1));
    assert_eq!(
        list_rc.borrow().len(),
        2,
        "nothing is taken out of the list"
    );
    // The second: the first's copy is dropped.
    assert_eq!(first_tier(&mut *w, proto, &d), Some(1));
    assert_eq!(counts(), (2, 2, 3, 1));
    // The end: the variable keeps the last item.
    assert_eq!(first_tier(&mut *w, proto, &d), Some(3));
    assert_eq!(counts(), (2, 2, 3, 1));
    assert_eq!(w[3].repr(), "\"owns-b\"");
    assert_eq!(LIST_ITEMS.with(std::cell::Cell::get) - before, 2);
    // The list goes: the variable is the last holder of its item.
    w[1] = Value::Null;
    drop(list_rc);
    assert_eq!((Text::count(&a_rc), Text::count(&b_rc)), (1, 2));
    assert_eq!(w[3].repr(), "\"owns-b\"");
    drop(w);
    assert_eq!(Text::count(&b_rc), 1);
}

/// `src` as the lowering makes it, run bare on the VM: what it printed,
/// and how many items the first tier gave its loops.
fn first_tier_items(src: &str) -> (String, u64) {
    let ast = crate::syntax::parse(src).expect("parses");
    let bytes = match crate::lower::module_bytes(&ast, "t.cig") {
        Ok(b) => b,
        Err(_) => panic!("{src}: does not lower"),
    };
    let program = match super::super::open(bytes) {
        Ok(p) => p,
        Err(e) => panic!("{src}: does not open: {}", e.message),
    };
    let buf = Buf::default();
    let mut i = interp();
    i.set_max_steps(WALK_STEPS);
    i.out = Box::new(buf.clone());
    let before = LIST_ITEMS.with(std::cell::Cell::get);
    // An error is part of what some of these scripts do.
    let _ = run_script(&mut i, &program);
    (buf.text(), LIST_ITEMS.with(std::cell::Cell::get) - before)
}

/// The step budget of a walk here: far more than any of them takes, and
/// an end for one that would never end (a loop that walked a list as it
/// grows under it, where it should walk the list as it was).
const WALK_STEPS: u64 = 100_000;

/// A script, what it prints on every engine and path, and how many
/// items the first tier gives its loops on a bare run of the VM.
struct Walk {
    what: &'static str,
    src: &'static str,
    prints: &'static str,
    items: u64,
}

/// Walks of a list that changes, ends early or holds what nothing else
/// holds.
const LIST_WALKS: &[Walk] = &[
    Walk {
        what: "a list grown while it is walked",
        src: "roll xs = [1, 2, 3]\nroll seen = []\nfor x in xs {\n  seen.push(x)\n  xs.push(x * 10)\n}\nexhale seen, xs\n",
        prints: "[1, 2, 3] [1, 2, 3, 10, 20, 30]\n",
        items: 3,
    },
    Walk {
        what: "a list shrunk while it is walked",
        src: "roll xs = [1, 2, 3, 4]\nroll seen = []\nfor x in xs {\n  seen.push(x)\n  if xs.len() > 1 {\n    xs.pop()\n  }\n}\nexhale seen, xs\n",
        prints: "[1, 2, 3, 4] [1]\n",
        items: 4,
    },
    Walk {
        what: "a list emptied while it is walked",
        src: "roll xs = [\"a\", \"b\", \"c\"]\nroll seen = []\nfor x in xs {\n  while xs.len() > 0 {\n    xs.pop()\n  }\n  seen.push(x)\n}\nexhale seen, xs\n",
        prints: "[\"a\", \"b\", \"c\"] []\n",
        items: 3,
    },
    Walk {
        what: "a list replaced while it is walked",
        src: "roll xs = [1, 2, 3]\nroll seen = []\nfor x in xs {\n  xs = [x, 9]\n  seen.push(x)\n}\nexhale seen, xs\n",
        prints: "[1, 2, 3] [3, 9]\n",
        items: 3,
    },
    Walk {
        what: "an item stored over while the list is walked",
        src: "roll xs = [1, 2, 3]\nroll seen = []\nfor x in xs {\n  xs[2] = 99\n  xs[0] = x\n  seen.push(x)\n}\nexhale seen, xs\n",
        prints: "[1, 2, 3] [3, 2, 99]\n",
        items: 3,
    },
    Walk {
        what: "items the walk is the last holder of",
        src: "roll xs = []\nfor i in 0..3 {\n  xs.push([i, \"s${i}\"])\n}\nroll last = null\nfor x in xs {\n  while xs.len() > 0 {\n    xs.pop()\n  }\n  x.push(x.len())\n  last = x\n  exhale x\n}\nexhale last, xs\n",
        prints: "[0, \"s0\", 2]\n[1, \"s1\", 2]\n[2, \"s2\", 2]\n[2, \"s2\", 2] []\n",
        items: 3,
    },
    Walk {
        what: "a variable given a value of its own in the body",
        src: "roll out = []\nfor x in [\"a\", \"b\", \"c\"] {\n  x = [x, x]\n  out.push(x.len())\n}\nexhale out\n",
        prints: "[2, 2, 2]\n",
        items: 3,
    },
    Walk {
        what: "a loop left by break, and the next loop",
        src: "roll seen = []\nfor x in [1, 2, 3, 4] {\n  if x == 3 {\n    break\n  }\n  seen.push(x)\n}\nfor x in [5, 6] {\n  seen.push(x)\n}\nexhale seen\n",
        prints: "[1, 2, 5, 6]\n",
        items: 5,
    },
    Walk {
        what: "a loop left by an error that is caught, and the list walked again",
        src: "roll seen = []\nstick xs = [4, 2, 0, 1]\ntry {\n  for x in xs {\n    seen.push(8 / x)\n  }\n} ashtray e {\n  seen.push(\"caught\")\n}\nfor x in xs {\n  seen.push(x)\n}\nexhale seen\n",
        prints: "[2, 4, \"caught\", 4, 2, 0, 1]\n",
        items: 7,
    },
    Walk {
        what: "a loop left by an error nothing catches",
        src: "for x in [1, 2, 0, 4] {\n  exhale 4 / x\n}\nexhale \"not reached\"\n",
        prints: "4\n2\n",
        items: 3,
    },
    Walk {
        what: "an empty list, written and emptied",
        src: "roll turns = 0\nfor x in [] {\n  turns += 1\n}\nroll xs = [1]\nxs.pop()\nfor x in xs {\n  turns += 1\n}\nexhale turns\n",
        prints: "0\n",
        items: 0,
    },
    Walk {
        what: "a list that holds itself",
        src: "roll xs = [1, \"b\"]\nxs.push(xs)\nroll seen = []\nfor x in xs {\n  if type_of(x) == \"list\" {\n    seen.push(x.len())\n    x.push(0)\n  } else {\n    seen.push(x)\n  }\n}\nexhale seen, xs.len()\n",
        prints: "[1, \"b\", 3] 4\n",
        items: 3,
    },
    Walk {
        what: "one list walked inside its own walk",
        src: "roll pairs = []\nstick ab = [\"a\", \"b\"]\nfor p in ab {\n  for q in ab {\n    pairs.push(p + q)\n  }\n}\nexhale pairs\n",
        prints: "[\"aa\", \"ab\", \"ba\", \"bb\"]\n",
        items: 6,
    },
    Walk {
        what: "a walk in a function, of a list it is handed",
        src: "pull total(xs) {\n  roll t = 0\n  for x in xs {\n    t += x\n    if t > 5 {\n      xs.push(100)\n    }\n  }\n  snuff t\n}\nstick xs = [1, 2, 3, 4]\nexhale total(xs), xs\n",
        prints: "10 [1, 2, 3, 4, 100, 100]\n",
        items: 4,
    },
];

/// Walks of a map's keys and of a string's characters.
const KEY_AND_CHARACTER_WALKS: &[Walk] = &[
    Walk {
        what: "a map changed while its keys are walked",
        src: "stick m = {one: 1, two: 2, three: 3}\nroll seen = []\nfor k in m {\n  seen.push(k)\n  m[\"four\"] = 4\n  m.remove(\"two\")\n  m[k + \"!\"] = 0\n}\nexhale seen, m.keys()\n",
        prints: "[\"one\", \"two\", \"three\"] [\"one\", \"three\", \"four\", \"one!\", \"two!\", \"three!\"]\n",
        items: 3,
    },
    Walk {
        what: "a key walked is the map's own text, and no handle on the map",
        src: "roll m = {a: 1, b: 2}\nroll keys = []\nfor k in m {\n  keys.push(k)\n}\nm = {}\nkeys[0] = keys[0] + \"!\"\nexhale keys, m\n",
        prints: "[\"a!\", \"b\"] {}\n",
        items: 2,
    },
    Walk {
        what: "characters past one byte",
        src: "stick s = \"a\u{e9}\u{1f600}z\"\nroll out = []\nfor c in s {\n  out.push(c)\n}\nexhale out, s[1], s[2], s[-1]\nexhale s.chars(), s.split(\"\")\nexhale s.slice(1, 2), s.slice(2, 3), s.slice(3), s.slice(1, 3)\n",
        prints: "[\"a\", \"\u{e9}\", \"\u{1f600}\", \"z\"] \u{e9} \u{1f600} z\n[\"a\", \"\u{e9}\", \"\u{1f600}\", \"z\"] [\"a\", \"\u{e9}\", \"\u{1f600}\", \"z\"]\n\u{e9} \u{1f600} z \u{e9}\u{1f600}\n",
        items: 4,
    },
    Walk {
        what: "a one-character string that two hold, changed by neither",
        src: "stick s = \"abca\"\nroll a = s[0]\nstick b = s[3]\na += \"x\"\nroll cs = s.chars()\ncs[0] = cs[0].upper()\nroll t = s.slice(0, 1)\nt = t + t\nroll seen = []\nfor c in s {\n  c += \"!\"\n  seen.push(c)\n}\nexhale a, b, cs, s.chars(), t, s.slice(0, 1), seen, s.split(\"\"), s\n",
        prints: "ax a [\"A\", \"b\", \"c\", \"a\"] [\"a\", \"b\", \"c\", \"a\"] aa a [\"a!\", \"b!\", \"c!\", \"a!\"] [\"a\", \"b\", \"c\", \"a\"] abca\n",
        items: 4,
    },
    Walk {
        what: "an empty string and an empty map",
        src: "roll turns = 0\nfor c in \"\" {\n  turns += 1\n}\nfor k in {} {\n  turns += 1\n}\nexhale turns, \"\".chars(), \"\".split(\"\")\n",
        prints: "0 [] []\n",
        items: 0,
    },
];

/// Every walk prints what it should on the tree-walker and on every path
/// of the VM, and on a bare run the first tier gives the loops' items.
fn walks_agree(walks: &[Walk]) {
    for w in walks {
        assert_eq!(
            script_agrees_under_bodies(w.src, WALK_STEPS),
            w.prints,
            "{}",
            w.what
        );
        let (printed, items) = first_tier_items(w.src);
        assert_eq!(printed, w.prints, "{}: a bare run", w.what);
        assert_eq!(items, w.items, "{}: items from the first tier", w.what);
    }
}

#[test]
fn a_walk_of_a_list_sees_the_list_as_it_was_when_the_walk_began() {
    walks_agree(LIST_WALKS);
}

#[test]
fn a_walk_of_keys_or_characters_sees_them_as_they_were_and_shares_what_it_can() {
    walks_agree(KEY_AND_CHARACTER_WALKS);
}

#[test]
fn a_loop_whose_variable_has_a_cell_is_the_general_paths() {
    // A closure captures `word` and the body never writes it: the
    // closure takes the value, the variable is a plain register, and
    // the first tier gives the loop its items.
    let kept = "roll keep = []\nfor word in [\"x\", \"y\"] {\n  keep.push(pack() => word + \"!\")\n}\nexhale keep[0](), keep[1]()\n";
    assert_eq!(script_agrees_under_bodies(kept, WALK_STEPS), "x! y!\n");
    assert_eq!(first_tier_items(kept), ("x! y!\n".to_string(), 2));
    // Written after it is captured, the variable has a cell: the fast
    // loop stops at the `iternext`, whose window names that register,
    // and the general path writes the item as a plain register for the
    // `cellnew` after it.
    let celled = "roll keep = []\nfor word in [\"x\", \"y\"] {\n  keep.push(pack() => word + \"!\")\n  word = word + \"?\"\n}\nexhale keep[0](), keep[1]()\n";
    assert_eq!(script_agrees_under_bodies(celled, WALK_STEPS), "x?! y?!\n");
    assert_eq!(first_tier_items(celled), ("x?! y?!\n".to_string(), 0));
}

#[test]
fn a_step_budget_ends_a_walk_at_the_step_the_tree_walker_ends_it() {
    let src = "roll t = 0\nfor x in [1, 2, 3, 4, 5, 6, 7, 8] {\n  t += x\n}\nexhale t\n";
    for budget in 1..40 {
        script_agrees_under_bodies(src, budget);
    }
}

// ----- what starts a loop: `iterprep` and `forprep` in the second tier ---------------

/// `iterprep R0` with the loop it starts after it: the program and the
/// instruction. The loop has a copy of its list, as one that may write to it
/// has.
fn start_walk() -> (Rc<Program>, DecodedInstr) {
    let (prog, d) = fast_instr(
        5,
        abc(Op::ITERPREP, 0, 0, 0),
        vec![
            Instr::asbx(Op::ITERNEXT, 0, 2),
            steps(0, 1),
            Instr::asbx(Op::LOOP, 0, -3),
            ret(0),
        ],
    );
    let hints = &prog.funcs.get(0).expect("loaded").hints;
    hints[0].set(super::super::walks::COPIES);
    (prog, d)
}

/// The list `v` is, as the handle that holds it.
fn list_of_value(v: &Value) -> List {
    match v {
        Value::List(l) => List::clone(l),
        other => panic!("no list: {}", other.repr()),
    }
}

#[test]
fn a_loop_that_runs_again_writes_its_snapshot_over_its_last_one() {
    let (prog, d) = start_walk();
    let proto = prog.funcs.get(0).expect("loaded");
    let text = |t: &str| Value::str(t);
    // What the loop walked the last time, and what it walks now.
    let lasts: [Vec<Value>; 4] = [
        Vec::new(),
        vec![Value::Int(9)],
        vec![text("p"), text("q"), text("r")],
        mixed_items(),
    ];
    let sources: [Vec<Value>; 4] = [
        Vec::new(),
        vec![text("only")],
        vec![Value::Int(1), text("b"), Value::Int(3)],
        mixed_items(),
    ];
    for last in &lasts {
        for now in &sources {
            let what = format!("{} items over {}", now.len(), last.len());
            let want: Vec<String> = now.iter().map(Value::repr).collect();
            let source = Value::list(now.clone());
            let mut w: Box<Window> = Box::new(std::array::from_fn(|_| Value::Null));
            let mut s = vec![Value::Null; 5];
            for regs in [&mut w[..], &mut s[..]] {
                regs[0] = source.clone();
                regs[1] = Value::list(last.clone());
                regs[2] = Value::Int(77);
            }
            let (was_w, was_s) = (
                List::address(&list_of_value(&w[1])),
                List::address(&list_of_value(&s[1])),
            );
            assert_eq!(second_tier(&mut *w, proto, &d), Some(1), "{what}");
            assert_eq!(second_tier(&mut s[..], proto, &d), Some(1), "{what}");
            for (regs, was) in [(&w[..], was_w), (&s[..], was_s)] {
                let kept = list_of_value(&regs[1]);
                let got: Vec<String> = kept.borrow().iter().map(Value::repr).collect();
                assert_eq!(got, want, "{what}: the snapshot");
                assert_eq!(regs[2].repr(), "0", "{what}: the index");
                // The loop's own list, and not the source's.
                assert_eq!(
                    List::address(&kept),
                    was,
                    "{what}: the last run's list again"
                );
                assert!(!List::ptr_eq(&kept, &list_of_value(&source)), "{what}");
                assert_eq!(
                    List::strong_count(&kept),
                    2,
                    "{what}: the register and this test"
                );
            }
            // The source is as it was, and free to be changed.
            let held = list_of_value(&source);
            assert_eq!(held.borrow().len(), now.len(), "{what}");
            assert!(held.try_borrow_mut().is_ok(), "{what}");
        }
    }
}

/// Whoever compiles a loop goes by the list for how its items lie, and can't know whether the loop walks a
/// copy. So the copy of a list of numbers has them as such, whichever way the loop begins, and that of
/// a list of values has values. A walk writes over the numbers of the one before it.
#[test]
fn the_copy_that_a_loop_walks_lies_as_its_list_does() {
    let (prog, d) = start_walk();
    let proto = prog.funcs.get(0).expect("loaded");
    let numbers = |many: usize| Value::list(vec![Value::Int(4); many]);
    for (had, now, is_kept) in [
        (3, 2, true),
        (40, 1, true),
        (2, 40, false),
        (ROOM_KEPT * 8, ROOM_KEPT, true),
        (ROOM_KEPT * 100, 3, false),
    ] {
        let mut w: Box<Window> = Box::new(std::array::from_fn(|_| Value::Null));
        (w[0], w[1]) = (numbers(now), numbers(had));
        let was = List::address(&list_of_value(&w[1]));
        assert_eq!(second_tier(&mut *w, proto, &d), Some(1));
        let (copy, list) = (list_of_value(&w[1]), list_of_value(&w[0]));
        assert!(copy.has_numbers() && !List::ptr_eq(&copy, &list));
        assert_eq!((copy.len(), w[2].repr().as_str()), (now, "0"));
        assert_eq!(List::address(&copy) == was, is_kept, "{now} over {had}");
    }
    // The general way does the same.
    let src = "roll all = []\nfor list in [[1, 2], [0.5], [true], [\"a\", 1]] {\n  for x in list {\n    if all.len() < 9 { list.push(x) }\n    all.push(x)\n  }\n}\nexhale all\n";
    assert_eq!(
        script_agrees_under_bodies(src, 0),
        "[1, 2, 0.5, true, \"a\", 1]\n"
    );
}

#[test]
fn a_loops_list_gives_back_the_room_of_a_walk_far_longer_than_this_one() {
    let (prog, d) = start_walk();
    let proto = prog.funcs.get(0).expect("loaded");
    let texts = |n: usize| Value::list(vec![Value::str("t"); n]);
    // The room the list had, what is walked now, and the room it has
    // after: all it had where the walk fills an eighth of it or where it
    // is little, and no more than is kept otherwise.
    for (had, now, has) in [
        (ROOM_KEPT * 100, 3, ROOM_KEPT),
        (ROOM_KEPT * 100, 0, ROOM_KEPT),
        (ROOM_KEPT * 100, ROOM_KEPT * 2, ROOM_KEPT * 2),
        (ROOM_KEPT * 8, ROOM_KEPT, ROOM_KEPT * 8),
        (ROOM_KEPT * 8, ROOM_KEPT - 1, ROOM_KEPT),
        (ROOM_KEPT, 1, ROOM_KEPT),
        (40, 1, 40),
    ] {
        let mut w: Box<Window> = Box::new(std::array::from_fn(|_| Value::Null));
        (w[0], w[1]) = (texts(now), texts(had));
        let was = List::address(&list_of_value(&w[1]));
        assert_eq!(second_tier(&mut *w, proto, &d), Some(1));
        let kept = list_of_value(&w[1]);
        assert_eq!(List::address(&kept), was, "{had}, {now}: the same list");
        assert_eq!(kept.borrow().len(), now, "{had}, {now}");
        assert_eq!(kept.borrow().capacity(), has, "{had}, {now}");
    }
    // A text and a map leave it no more than a list does.
    let mut m = IndexMap::new();
    m.insert("k".to_string(), Value::Int(1));
    for source in [Value::str("ab"), Value::str("\u{e9}b"), Value::map(m)] {
        let mut w: Box<Window> = Box::new(std::array::from_fn(|_| Value::Null));
        (w[0], w[1]) = (source, texts(ROOM_KEPT * 100));
        assert_eq!(second_tier(&mut *w, proto, &d), Some(1));
        assert_eq!(list_of_value(&w[1]).borrow().capacity(), ROOM_KEPT);
    }
}

#[test]
fn a_snapshot_something_else_holds_is_left_as_it_is() {
    let (prog, d) = start_walk();
    let proto = prog.funcs.get(0).expect("loaded");
    // No script can hold the list in `R(A+1)`; a module written by hand
    // can copy that register. What it copied stays what it was.
    let last = Value::list(vec![Value::Int(7), Value::str("kept")]);
    let held = list_of_value(&last);
    let source = Value::list(vec![Value::Int(1)]);
    let mut w: Box<Window> = Box::new(std::array::from_fn(|_| Value::Null));
    (w[0], w[1]) = (source.clone(), last);
    assert_eq!(second_tier(&mut *w, proto, &d), Some(1));
    assert_eq!(Value::List(List::clone(&held)).repr(), "[7, \"kept\"]");
    assert_eq!(List::strong_count(&held), 1, "the register let go of it");
    let made = list_of_value(&w[1]);
    assert!(!List::ptr_eq(&made, &held) && !List::ptr_eq(&made, &list_of_value(&source)));
    assert_eq!(w[1].repr(), "[1]");
    // A loop over its own last snapshot (a module's doing, again): the
    // source is held twice, so it is read and a list of its own made.
    let mut w: Box<Window> = Box::new(std::array::from_fn(|_| Value::Null));
    w[1] = Value::list(vec![Value::Int(4), Value::Int(5)]);
    w[0] = w[1].clone();
    assert_eq!(second_tier(&mut *w, proto, &d), Some(1));
    assert_eq!(
        (w[0].repr(), w[1].repr()),
        ("[4, 5]".to_string(), "[4, 5]".to_string())
    );
    assert!(!List::ptr_eq(&list_of_value(&w[0]), &list_of_value(&w[1])));
}

#[test]
fn a_snapshot_written_over_keeps_every_count_right() {
    let (prog, d) = start_walk();
    let proto = prog.funcs.get(0).expect("loaded");
    let held = |t: &str| -> (Value, Text) {
        let v = Value::str(t);
        let Value::Str(rc) = &v else { unreachable!() };
        let rc = Text::clone(rc);
        (v, rc)
    };
    let (old_a, old_a_rc) = held("old-a");
    let (old_b, old_b_rc) = held("old-b");
    let (new_a, new_a_rc) = held("new-a");
    let mut w: Box<Window> = Box::new(std::array::from_fn(|_| Value::Null));
    w[0] = Value::list(vec![new_a, Value::Int(2), Value::Int(3)]);
    w[1] = Value::list(vec![old_a, old_b]);
    assert_eq!(second_tier(&mut *w, proto, &d), Some(1));
    // The last run's items are let go, and the source's are held once
    // more, by the snapshot.
    assert_eq!((Text::count(&old_a_rc), Text::count(&old_b_rc)), (1, 1));
    assert_eq!(
        Text::count(&new_a_rc),
        3,
        "the source, the snapshot, this test"
    );
    // A shorter source: what the snapshot held past it is let go too.
    w[0] = Value::list(Vec::new());
    assert_eq!(second_tier(&mut *w, proto, &d), Some(1));
    assert_eq!(Text::count(&new_a_rc), 1);
    assert_eq!(w[1].repr(), "[]");
}

#[test]
fn the_second_tier_starts_a_walk_of_keys_and_of_characters_as_the_interpreter_does() {
    let (prog, d) = start_walk();
    let proto = prog.funcs.get(0).expect("loaded");
    let map = |keys: &[&str]| {
        let mut m = IndexMap::new();
        for (i, k) in keys.iter().enumerate() {
            m.insert(k.to_string(), Value::Int(i as i64));
        }
        Value::map(m)
    };
    let many: Vec<String> = (0..40).map(|i| format!("key{i}")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    let sources = [
        map(&[]),
        map(&["a"]),
        map(&["one", "two", "three"]),
        map(&many),
        Value::str(""),
        Value::str("abc"),
        Value::str("a\u{e9}\u{1f600}z"),
    ];
    let lasts = [
        Value::Null,
        Value::list(Vec::new()),
        Value::list(vec![
            Value::str("stale"),
            Value::Int(1),
            Value::Int(2),
            Value::Int(3),
            Value::Int(4),
        ]),
    ];
    for source in &sources {
        let want: Vec<String> = interp()
            .iterate(source.clone(), Span::default())
            .expect("walked")
            .iter()
            .map(Value::repr)
            .collect();
        for last in &lasts {
            let what = format!("{} over {}", source.repr(), last.repr());
            let mut w: Box<Window> = Box::new(std::array::from_fn(|_| Value::Null));
            let mut s = vec![Value::Null; 5];
            for regs in [&mut w[..], &mut s[..]] {
                regs[0] = source.clone();
                regs[1] = fresh(last);
            }
            assert_eq!(second_tier(&mut *w, proto, &d), Some(1), "{what}");
            assert_eq!(second_tier(&mut s[..], proto, &d), Some(1), "{what}");
            for regs in [&w[..], &s[..]] {
                let got: Vec<String> = list_of_value(&regs[1])
                    .borrow()
                    .iter()
                    .map(Value::repr)
                    .collect();
                assert_eq!(got, want, "{what}");
                assert_eq!(regs[2].repr(), "0", "{what}");
            }
        }
    }
    // A key walked is the map's own string, and a one-byte character the
    // thread's: neither is a copy.
    let m = map(&["shared"]);
    let Value::Map(entries) = &m else {
        unreachable!()
    };
    let key = Text::clone(entries.borrow().keys().next().expect("a key"));
    let mut w: Box<Window> = Box::new(std::array::from_fn(|_| Value::Null));
    w[0] = m.clone();
    assert_eq!(second_tier(&mut *w, proto, &d), Some(1));
    let Value::Str(walked) = list_of_value(&w[1]).borrow()[0].clone() else {
        panic!("no string")
    };
    assert!(Text::ptr_eq(&walked, &key));
    // A map or a list that is being changed at this moment is left to
    // the general path, with nothing written.
    for busy in [m, Value::list(vec![Value::Int(1)])] {
        let mut w: Box<Window> = Box::new(std::array::from_fn(|_| Value::Null));
        (w[0], w[1], w[2]) = (busy.clone(), Value::str("state"), Value::str("at"));
        let before = shown(&w[..]);
        let got = match &busy {
            Value::Map(map) => {
                let _writing = map.borrow_mut();
                second_tier(&mut *w, proto, &d)
            }
            Value::List(list) => {
                let _writing = list.borrow_mut();
                second_tier(&mut *w, proto, &d)
            }
            _ => unreachable!(),
        };
        assert_eq!(got, None);
        assert_eq!(shown(&w[..]), before);
    }
}

/// Loops that run again over something else: longer, shorter, empty, of
/// another kind.
const WALKS_AGAIN: &[Walk] = &[
    Walk {
        what: "a loop run again over lists of other lengths",
        src: "roll out = []\nfor n in [3, 1, 0, 2, 5] {\n  stick xs = range(n)\n  for x in xs {\n    out.push(x)\n  }\n  out.push(\"|\")\n}\nexhale out\n",
        prints: "[0, 1, 2, \"|\", 0, \"|\", \"|\", 0, 1, \"|\", 0, 1, 2, 3, 4, \"|\"]\n",
        items: 16,
    },
    Walk {
        what: "a loop run again over strings and maps of other lengths",
        src: "roll out = []\nfor w in [\"abc\", \"\", \"\u{e9}\", \"xy\"] {\n  for c in w {\n    out.push(c)\n  }\n}\nfor m in [{a: 1, b: 2}, {}, {c: 3}, {d: 4, e: 5, f: 6}] {\n  for k in m {\n    out.push(k)\n  }\n}\nexhale out\n",
        prints: "[\"a\", \"b\", \"c\", \"\u{e9}\", \"x\", \"y\", \"a\", \"b\", \"c\", \"d\", \"e\", \"f\"]\n",
        items: 20,
    },
    Walk {
        what: "one loop over a list, a string, a map and a list again",
        src: "roll out = []\nfor v in [[1, [2]], \"ab\", {k: 1}, [3], \"\", [4, 5, 6]] {\n  for x in v {\n    out.push(x)\n  }\n}\nexhale out\n",
        prints: "[1, [2], \"a\", \"b\", \"k\", 3, 4, 5, 6]\n",
        items: 15,
    },
    Walk {
        what: "a list walked again after it was changed in its own walk",
        src: "roll xs = [1, 2]\nroll out = []\nfor turn in 0..3 {\n  for x in xs {\n    out.push(x)\n    xs.push(x + 10)\n  }\n  xs.pop()\n}\nexhale out, xs.len()\n",
        prints: "[1, 2, 1, 2, 11, 1, 2, 11, 11, 12] 9\n",
        items: 10,
    },
    Walk {
        what: "an item of the last walk that only the snapshot held",
        src: "roll out = []\nfor turn in 0..3 {\n  roll xs = [[turn], [turn, turn]]\n  for x in xs {\n    xs = []\n    out.push(x.len())\n  }\n}\nexhale out\n",
        prints: "[1, 2, 1, 2, 1, 2]\n",
        items: 6,
    },
    Walk {
        what: "a value that cannot be walked, where a loop ran before",
        src: "for v in [[1], \"a\", 7, [2]] {\n  for x in v {\n    exhale x\n  }\n}\nexhale \"not reached\"\n",
        prints: "1\na\n",
        items: 5,
    },
];

#[test]
fn a_loop_that_runs_again_walks_what_it_is_given_then() {
    walks_agree(WALKS_AGAIN);
}

/// `forprep R0, -> 4` over the window `R0..=R3`, with the loop it starts.
fn start_range() -> (Rc<Program>, DecodedInstr) {
    fast_instr(
        5,
        Instr::asbx(Op::FORPREP, 0, 3), // pc 0 -> 4
        vec![
            steps(0, 1),
            abc(Op::NOP, 0, 0, 0),
            Instr::asbx(Op::FORLOOP, 0, -3),
            ret(0),
        ],
    )
}

#[test]
fn the_second_tier_starts_a_range_the_general_path_would_start_and_no_other() {
    let (prog, d) = start_range();
    let proto = prog.funcs.get(0).expect("loaded");
    let ends = [
        i64::MIN,
        i64::MIN + 1,
        -10_000_001,
        -10_000_000,
        -7,
        -1,
        0,
        1,
        2,
        7,
        10_000_000,
        10_000_001,
        i64::MAX - 1,
        i64::MAX,
    ];
    let steps_of = [
        i64::MIN,
        -10_000_000,
        -3,
        -1,
        0,
        1,
        2,
        3,
        10_000_000,
        i64::MAX,
    ];
    let (mut started, mut skipped, mut left) = (0, 0, 0);
    for start in ends {
        for limit in ends {
            for step in steps_of {
                let what = format!("{start}..{limit} by {step}");
                let mut w: Box<Window> = Box::new(std::array::from_fn(|_| Value::Null));
                let mut s = vec![Value::Null; 5];
                for regs in [&mut w[..], &mut s[..]] {
                    regs[0] = Value::Int(start);
                    regs[1] = Value::Int(limit);
                    regs[2] = Value::Int(step);
                    regs[3] = Value::str("item");
                }
                let got = second_tier(&mut *w, proto, &d);
                assert_eq!(got, second_tier(&mut s[..], proto, &d), "{what}");
                assert_eq!(shown(&w[..]), shown(&s), "{what}");
                // The turns, counted wide as the general path counts them.
                let width = match step.cmp(&0) {
                    std::cmp::Ordering::Greater => i128::from(limit) - i128::from(start),
                    _ => i128::from(start) - i128::from(limit),
                };
                let size = i128::from(step).abs();
                let turns = match (step, width > 0) {
                    (0, _) => None,
                    (_, false) => Some(0),
                    (_, true) => Some((width + size - 1) / size),
                };
                let fits = i64::try_from(width).is_ok();
                match turns {
                    Some(0) if fits => {
                        assert_eq!(got, Some(4), "{what}: no turn, past the loop");
                        assert_eq!(w[3].repr(), "\"item\"", "{what}: nothing written");
                        skipped += 1;
                    }
                    Some(n) if fits && n <= 10_000_000 => {
                        assert_eq!(got, Some(1), "{what}: into the loop");
                        assert_eq!(w[3].repr(), start.to_string(), "{what}: the start");
                        started += 1;
                    }
                    // A step of zero, more turns than a range may have,
                    // and bounds further apart than an int holds.
                    _ => {
                        assert_eq!(got, None, "{what}: the general path's");
                        assert_eq!(w[3].repr(), "\"item\"", "{what}: nothing written");
                        left += 1;
                    }
                }
                assert_eq!(
                    (w[0].repr(), w[1].repr(), w[2].repr()),
                    (start.to_string(), limit.to_string(), step.to_string()),
                    "{what}: the window stays"
                );
            }
        }
    }
    assert_eq!(started + skipped + left, 14 * 14 * 10);
    assert!(
        started > 300 && skipped > 300 && left > 300,
        "{started} {skipped} {left}"
    );
    // A bound or a step that is no int is the general path's, which raises.
    for (start, limit, step) in [
        (Value::float(0.0), Value::Int(3), Value::Int(1)),
        (Value::Int(0), Value::str("3"), Value::Int(1)),
        (Value::Int(0), Value::Int(3), Value::Null),
    ] {
        let mut w: Box<Window> = Box::new(std::array::from_fn(|_| Value::Null));
        (w[0], w[1], w[2]) = (start, limit, step);
        assert_eq!(second_tier(&mut *w, proto, &d), None);
        assert_eq!(w[3].repr(), "null");
    }
}

#[test]
fn a_range_runs_the_turns_the_tree_walker_runs_whatever_starts_it() {
    // Every path of the VM against the tree-walker: `a..b`, steps of
    // `range`, no turn, one turn, an error for bounds that are no ints
    // and for a range past its limit.
    for (src, prints) in [
        ("roll t = 0\nfor i in 0..5 {\n  t += i\n}\nexhale t\n", "10\n"),
        ("roll out = []\nfor i in 3..3 {\n  out.push(i)\n}\nfor i in 5..2 {\n  out.push(i)\n}\nfor i in -2..1 {\n  out.push(i)\n}\nexhale out\n", "[-2, -1, 0]\n"),
        ("roll out = []\nfor a in 0..4 {\n  for b in a..3 {\n    out.push(a * 10 + b)\n  }\n}\nexhale out\n", "[0, 1, 2, 11, 12, 22]\n"),
        ("roll out = []\nfor i in range(10, 0, -3) {\n  out.push(i)\n}\nfor i in range(0, 7, 3) {\n  out.push(i)\n}\nexhale out\n", "[10, 7, 4, 1, 0, 3, 6]\n"),
        // Bounds that are no ints and a range past its limit end the run:
        // the same error at the same place, after the same output.
        ("exhale \"before\"\nstick n = \"4\"\nfor i in 0..n {\n  exhale i\n}\nexhale \"after\"\n", "before\n"),
        ("exhale \"before\"\nfor i in 0..10000001 {\n  exhale i\n  break\n}\nexhale \"after\"\n", "before\n"),
        ("for i in 0..10000000 {\n  exhale i\n  break\n}\nexhale \"after\"\n", "0\nafter\n"),
        ("for i in 9223372036854775800..9223372036854775807 {\n  exhale i\n}\n", "9223372036854775800\n9223372036854775801\n9223372036854775802\n9223372036854775803\n9223372036854775804\n9223372036854775805\n9223372036854775806\n"),
    ] {
        assert_eq!(script_agrees_under_bodies(src, WALK_STEPS), prints, "{src}");
    }
    // The module of the range tests, on a grid of bounds and steps:
    // the fast loop, the driver and a recorded run (the general path)
    // print the same and end the same (`vm_run` compares them).
    for step in [1, 2, 3, -1, -4, i64::MAX, i64::MIN] {
        let m = for_module(step);
        for (a, b) in [
            (0, 0),
            (0, 1),
            (1, 0),
            (0, 7),
            (7, 0),
            (-3, 3),
            (3, -3),
            (i64::MIN, i64::MIN + 2),
            (i64::MAX, i64::MAX - 2),
            (i64::MIN, i64::MAX),
        ] {
            let (out, r) = vm_run(&m, vec![Value::Int(a), Value::Int(b)]);
            let width = if step > 0 {
                i128::from(b) - i128::from(a)
            } else {
                i128::from(a) - i128::from(b)
            };
            let turns = if width <= 0 {
                0
            } else {
                (width + i128::from(step).abs() - 1) / i128::from(step).abs()
            };
            match turns {
                0..=10 => {
                    assert!(r.is_ok(), "{a}..{b} by {step}");
                    assert_eq!(out.lines().count() as i128, turns, "{a}..{b} by {step}");
                }
                _ => assert_eq!(
                    r.err().expect("too many").code,
                    "E512",
                    "{a}..{b} by {step}"
                ),
            }
        }
    }
}

/// The program of `source`, with each of its functions loaded, where cig takes it.
fn with_all_loaded(source: &str) -> Option<Rc<Program>> {
    let ast = crate::syntax::parse(source).ok()?;
    let bytes = crate::lower::module_bytes(&ast, "t.cig").ok()?;
    let p = super::super::open(bytes).ok()?;
    let all = (0..p.funcs.0.len()).all(|func| p.ready(func, Span::default()).is_ok());
    all.then_some(p)
}

/// In how many loops a function is at an instruction the code says. Machine code doesn't, and
/// nobody knows which way a run took. So all ways to an instruction have to say the same:
/// [`Proto::nest_at`] holds each to the first one here.
#[test]
fn every_way_to_an_instruction_is_in_as_many_loops() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let folders = [
        "tests/corpus",
        "examples",
        "bench/compute",
        "bench/field/programs/awfy/cig",
    ];
    let files = folders.iter().flat_map(|folder| {
        let entries = std::fs::read_dir(root.join(folder)).expect("a folder of scripts");
        entries.map(|entry| entry.expect("an entry").path())
    });
    let scripts = files.filter(|file| file.extension().is_some_and(|x| x == "cig"));
    let mut sources: Vec<String> = scripts
        .map(|file| std::fs::read_to_string(file).expect("a script"))
        .collect();
    // A `finally` stands once on each way out, some of them in the middle of a loop.
    sources.push(
        "pull f(n) {
           roll s = 0
           for i in 0..n {
             for j in 0..n {
               try {
                 if j == 1 { continue }
                 if i == 2 { break }
                 if i == 3 { snuff s }
                 while s < i * j { try { s += 1 } finally { if s > 90 { break } } }
               } ashtray e {
                 for k in 0..j { s += k }
               } finally {
                 for k in 0..2 { if k == i { continue }; s += k }
               }
             }
           }
           snuff s
         }
         exhale f(5)"
            .to_string(),
    );
    let (mut programs, mut deepest) = (0, 0);
    for p in sources.iter().filter_map(|source| with_all_loaded(source)) {
        programs += 1;
        for proto in p.funcs.0.iter().filter_map(OnceCell::get) {
            let each = proto.count_loops_or(|pc| panic!("two ways to {pc}"));
            deepest = deepest.max(each.iter().copied().max().unwrap_or(0));
        }
    }
    assert!(programs > 40, "{programs} programs");
    assert!(deepest > 2, "{deepest} loops in one another");
}

/// A run ends with its steps wherever it is, and says whether that is in a loop. Here it ends
/// at each of its steps, in functions with loops that are called in loops.
#[test]
fn a_run_that_ends_in_a_function_says_whether_it_was_in_a_loop() {
    let source = "pull inner(n) { roll s = 0; for i in 0..n { s += i }; s += 1; snuff s }
         pull outer(n) {
           roll s = inner(n)
           for i in 0..n { s += inner(i); while s > 9 { s -= inner(2) } }
           snuff s
         }
         exhale outer(3)
         for i in 0..2 { exhale outer(i), inner(i) }";
    for budget in 1..160 {
        script_agrees_under_bodies(source, budget);
    }
}
