// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Lists whose items lie as such: whole numbers, floats and bools (`crate::held`). A script can't
//! tell one from a list of values. So each thing that a script can do with a list is done here to
//! both: a list of numbers, and its twin, which has the same items as values because it held null
//! before it held them.

use super::super::native::MAKES_PLAIN;
use super::*;
use crate::held::MADE_PLAIN;

/// What `src` prints, or the error it ends with, and how many lists of numbers it made lists of
/// values.
fn runs(src: &str) -> (String, usize) {
    let ast = crate::syntax::parse(src).unwrap_or_else(|e| panic!("{src}: {}", e.message));
    let bytes = crate::lower::module_bytes(&ast, "t.cig").expect("lowers");
    let p = super::super::open(bytes).unwrap_or_else(|e| panic!("{src}: {}", e.message));
    let mut i = interp();
    let buf = Buf::default();
    i.out = Box::new(buf.clone());
    let before = MADE_PLAIN.with(std::cell::Cell::get);
    let ended = run_script(&mut i, &p);
    let made = MADE_PLAIN.with(std::cell::Cell::get) - before;
    let error = ended.err().map(|e| e.message).unwrap_or_default();
    (buf.text() + &error, made)
}

const KINDS: [&str; 6] = [
    "3, 1, 2, 1",
    "2.5, -0.0, 1.0",
    // (Two zeros are equal, and a sort leaves them as they come.)
    "0.0, -0.0, 1.5, 0.0, -0.0",
    "true, false",
    "7",
    "9223372036854775807",
];

/// `twin(xs)` has the items of `xs` as values. So has `refilled(xs)`, a list that had a text in it
/// and ran empty before it got them. `emptied(xs)` is `xs` itself, with nothing in it any more.
const TWIN: &str = "pull twin(xs) {
  roll ys = [null].repeat(xs.len())
  roll at = 0
  for x in xs { ys[at] = x; at += 1 }
  snuff ys
}
pull refilled(xs) {
  roll ys = [\"text\"]
  ys.pop()
  for x in xs { ys.push(x) }
  snuff ys
}
pull emptied(xs) {
  while xs.len() > 0 { xs.pop() }
  snuff xs
}
";

/// What only reads a list: each is written with `xs` for the list and `ys` for another that has
/// the same items.
const READS: &[&str] = &[
    "exhale xs",
    "exhale \"${xs} and ${xs[0]}\"",
    "exhale str(xs), repr(xs), len(xs), type_of(xs)",
    "exhale xs == ys, ys == xs, xs != ys, xs == [xs[0]], xs == [], xs == [[1]]",
    "exhale xs < ys",
    "exhale xs + ys, ys + xs, xs + [], [] + xs, xs + [\"a\"], [null] + xs",
    "exhale xs[0], xs[-1], xs[xs.len() - 1]",
    "exhale xs[9]",
    "exhale xs[-9]",
    "exhale xs[\"a\"]",
    "if xs { exhale 1 } else { exhale 2 }",
    "exhale not xs, xs and 1, xs or 1",
    "for x in xs { exhale x }",
    "for x in xs { for y in xs { exhale x, y, xs[0] } }",
    "for x in xs { if xs.contains(x) { exhale xs.index_of(x), xs.count(x) } }",
    // A number of the other kind is found as well, and nothing else is.
    "for x in [1, 1.0, 0, 0.0, 2, 2.0, 2.5, true, false, null, \"1\", [1]] { exhale xs.contains(x), xs.index_of(x), xs.count(x) }",
    "exhale xs.map(pack(x) => x), xs.filter(pack(x) => x == xs[0]), xs.reduce(pack(a, x) => [a, x], 0)",
    "exhale xs.any(pack(x) => x == xs[0]), xs.all(pack(x) => x == xs[0]), xs.find(pack(x) => x == xs[-1])",
    "exhale xs.sort(), xs.reverse(), xs.unique(), xs.sort_by(pack(x) => str(x))",
    "exhale xs.first(), xs.last(), xs.get(0), xs.get(9), xs.get(9, \"none\"), xs.get(-1)",
    "exhale xs.slice(1), xs.slice(0, 1), xs.slice(-1), xs.copy(), xs.repeat(3), xs.repeat(0)",
    "exhale xs.join(\"-\"), xs.zip(ys), xs.enumerate(), xs.chunks(2), [xs, xs].flatten()",
    "exhale xs.min(), xs.max(), xs.is_empty(), xs.len(), xs.counts()",
    "exhale xs.sum()",
    "exhale json.stringify(xs), json.stringify({a: xs}), json.parse(json.stringify(xs)) == xs",
    "stick m = {a: xs, b: [xs]}\nexhale m, m.a[0], m.b[0][0], m == {a: ys, b: [ys]}",
    "try { cough xs } ashtray e { exhale e.message }",
    "stick f = pack() => xs[0]\nexhale f(), f()",
    "exhale math.max(xs), math.min(xs)",
    "exhale csv.stringify([xs, ys])",
];

#[test]
fn whatever_only_reads_a_list_of_numbers_says_what_it_says_of_values_and_leaves_it() {
    for items in KINDS {
        for read in READS {
            let of = |list: &str| {
                format!(
                    "{TWIN}pull f(xs, ys) {{\n{read}\n}}\nstick one = [{items}]\nstick same = [{items}]\n{list}\n"
                )
            };
            let (said, made) = runs(&of("f(one, same)"));
            assert_eq!(made, 0, "[{items}] {read}\n{said}");
            for list in [
                "f(twin(one), same)",
                "f(one, twin(same))",
                "f(twin(one), twin(same))",
                "f(refilled(one), same)",
                "f(one, refilled(same))",
            ] {
                assert_eq!(runs(&of(list)).0, said, "[{items}] {read} {list}");
            }
            // One that ran empty still has memory for its numbers, and is read as one with nothing in it.
            let (said, made) = runs(&of("f(emptied(one), same)"));
            assert_eq!(made, 0, "emptied, [{items}] {read}\n{said}");
            let list = "f(emptied(twin(one)), same)";
            assert_eq!(runs(&of(list)).0, said, "[{items}] {read} {list}");
        }
    }
}

/// What changes a list, as often as is written here, with an item of each kind in turn.
const CHANGES: &[&str] = &[
    "xs.push(v)",
    "xs.push(v)\nxs.push(v, v)\nxs.push(xs[0])",
    "xs[0] = v",
    "xs[-1] = v\nxs[0] = xs[-1]",
    "xs[9] = v",
    "xs.insert(0, v)\nxs.insert(xs.len(), v)\nxs.insert(1, v)",
    "exhale xs.remove(0)\nxs.push(v)",
    "exhale xs.remove(-1), xs.pop(), xs.pop(), xs.pop(), xs.pop()\nxs.push(v)",
    "while xs.len() > 0 { exhale xs.remove(0) }\nxs.push(v)\nexhale xs[0]",
    "xs.extend([v, v])",
    "xs.extend(xs)",
    "xs.extend(ys)\nxs.push(v)",
    "xs = xs + [v]",
    "xs = xs + ys",
    "xs = [v] + xs",
    "for x in xs { xs.push(v); if xs.len() > 12 { break } }",
    "for x in xs { xs[0] = v; exhale x }",
    "for i in 0..40 { xs.push(xs[0]) }\nxs.push(v)\nexhale xs.len()",
    "for i in 0..40 { xs.push(xs[0]) }\nfor i in 0..20 { xs.remove(0) }\nxs.push(v)\nxs[1] = v",
    "roll all = [xs]\nall[0].push(v)\nexhale all",
    "stick f = pack() => xs.push(v)\nf()\nf()\nexhale xs.len()",
    "stick f = pack() => xs.len() + 1\nxs.push(v)\nexhale f()\nxs[0] = v\nexhale f(), xs",
    "xs[0] += 1",
    "xs[0] = xs[0] + 1\nexhale xs[0]",
];

#[test]
fn whatever_changes_a_list_of_numbers_does_to_it_what_it_does_to_values() {
    for items in KINDS {
        for change in CHANGES {
            for item in ["5", "0.5", "false", "\"text\"", "null", "[1]", "-0.0"] {
                let of = |list: &str| {
                    format!(
                        "{TWIN}pull f(a, ys, v) {{\n  roll xs = a\n  {}\n  exhale xs, a, ys\n}}\n\
                         stick one = [{items}]\nstick same = [{items}]\ntry {{ f({list}, same, {item}) }} \
                         ashtray e {{ exhale e.message }}\nexhale one.len()\n",
                        change.replace('\n', "\n  ")
                    )
                };
                let (of_numbers, of_values) = (runs(&of("one")).0, runs(&of("twin(one)")).0);
                let but_the_last = |said: &str| {
                    let end = said.trim_end().rfind('\n').unwrap_or(0);
                    said[..end].to_string()
                };
                let (of_numbers, of_values) = (but_the_last(&of_numbers), but_the_last(&of_values));
                assert_eq!(of_numbers, of_values, "[{items}] {change} {item}");
            }
        }
    }
}

/// A literal that begins with a number and has something else in it is a list of values, wherever
/// that one stands, and all its items are there.
#[test]
fn a_literal_with_something_else_among_its_numbers_has_all_its_items() {
    for first in ["1", "0.5", "true"] {
        for other in ["\"a\"", "null", "[1]", "2", "1.5", "false"] {
            for (many, odd) in (2..6).flat_map(|many| (1..many).map(move |odd| (many, odd))) {
                let of = |first: &str, other: &str| {
                    let items = (0..many).map(|n| if n == odd { other } else { first });
                    format!("[{}]", items.collect::<Vec<_>>().join(", "))
                };
                let (says, made) = (of(first, other), of("a", "b"));
                let src = format!(
                    "pull f(a, b) {{ snuff {made} }}\nexhale {says}\nexhale f({first}, {other})\n"
                );
                assert_eq!(runs(&src).0, format!("{says}\n{says}\n"), "{src}");
            }
        }
    }
}

/// A list of numbers that has run empty takes whatever comes: from the interpreter, and from
/// machine code, whose push is the runtime's there ([`cig_native::Helpers::push`]).
#[test]
fn a_list_of_numbers_that_ran_empty_takes_whatever_comes() {
    use super::super::native::Ask;
    use cig_native::layout::{PUSH_NOWHERE, PUSH_SHARED};
    for (what, want, is_of_numbers) in [
        (Constant::Str("text".to_string()), "[\"text\"]", false),
        (Constant::Float(0.5), "[0.5]", true),
        (Constant::Int(1 << 40), "[1099511627776]", true),
    ] {
        // `xs = [5]; xs.pop(); <xs.push(what)>; return xs`, where the host makes that push in the
        // place of a `nop`, and the interpreter by the call that stands there otherwise.
        let run_by = |is_the_hosts: bool| {
            let call = match is_the_hosts {
                true => [abc(Op::NOP, 0, 0, 0); 3],
                false => [
                    abc(Op::MOV, 4, 0, 0),
                    abc(Op::MOV, 5, 1, 0),
                    abc(Op::CALLM, 4, 1, 1),
                ],
            };
            let mut code = vec![
                abc(Op::NEWLIST, 0, 0, 0),
                Instr::asbx(Op::LOADINT, 2, 5),
                abc(Op::APPENDLIST, 0, 2, 0),
                abc(Op::MOV, 4, 0, 0),
                abc(Op::CALLM, 4, 0, 0),
                Instr::abx(Op::LOADK, 1, 2),
            ];
            let at = code.len() as u32;
            code.extend(call);
            code.push(ret(0));
            let mut f = main_fn(6, code);
            let names = ["pop", "push"].map(|name| Constant::Str(name.to_string()));
            f.constants = names.into_iter().chain([what.clone()]).collect();
            let m = module(f);
            match is_the_hosts {
                true => asked(&m, at, Ask::Push(0, 1 | PUSH_SHARED, PUSH_NOWHERE), at + 1),
                // (`exec` compares the lists of several runs, and borrows them for that.)
                false => run(&mut interp(), &program(&m)),
            }
        };
        for is_the_hosts in [false, true] {
            let got = run_by(is_the_hosts).unwrap_or_else(|e| panic!("{}", e.message));
            assert_eq!(got.repr(), want, "{is_the_hosts}");
            let Value::List(list) = &got else {
                panic!("a list")
            };
            assert_eq!(
                list.is_of_numbers(),
                is_of_numbers,
                "{want}: {is_the_hosts}"
            );
        }
    }
}

/// An item of the list's own kind leaves it as it is, and any other makes it a list of values,
/// once.
#[test]
fn a_list_of_numbers_is_made_one_of_values_once_and_by_nothing_of_its_kind() {
    for (src, made) in [
        (
            "roll xs = []\nfor i in 0..100 { xs.push(i) }\nexhale xs.sum()\n",
            0,
        ),
        (
            "roll xs = [1, 2]\nxs[0] = 7\nxs.push(3)\nxs.pop()\nxs.remove(0)\nexhale xs\n",
            0,
        ),
        (
            "roll xs = [1, 2]\nxs[0] = 7.5\nxs[1] = 1\nxs.push(\"a\")\nexhale xs\n",
            1,
        ),
        ("roll xs = [1.5]\nxs.push(1)\nxs.push(1)\nexhale xs\n", 1),
        // An empty one has nothing in it that could be made anything.
        (
            "roll xs = [1]\nxs.pop()\nxs.push(\"a\")\nxs.pop()\nxs.push(2)\nexhale xs\n",
            0,
        ),
        (
            "roll q = [1]\nfor i in 0..200 { q.push(i); q.push(i); q.remove(0) }\nexhale q.len()\n",
            0,
        ),
        (
            "exhale [0].repeat(500).len(), range(0, 90).slice(3).sum()\n",
            0,
        ),
    ] {
        assert_eq!(runs(src).1, made, "{src}");
    }
}

/// What walks `xs`, in every way that a loop or a builtin has to.
const WALKS: &[&str] = &[
    "roll t = 0\n  for x in xs { t += 1; if x == xs[t - 1] { t += 0 } }\n  exhale t",
    "roll all = []\n  for x in xs { for y in xs { if x == y { all.push(y) } } }\n  exhale all",
    // The walk has a copy, since the list is written to.
    "roll t = 0\n  for x in xs { t += 1; if t < 3 { xs.push(x) }; if t == 4 { xs.push(\"a\") } }\n  exhale t, xs",
    "roll t = 0\n  for x in xs { if x == xs[-1] { t += 1 }; xs[0] = xs[-1] }\n  exhale t, xs",
    "exhale xs.map(pack(x) => [x, xs[0], xs.len()]), xs.filter(pack(x) => x == xs[-1])",
    "exhale xs.sort_by(pack(x) => [str(x), xs.len()]), xs.reduce(pack(a, x) => a + [x, xs[1]], [])",
    "exhale xs.any(pack(x) => x == xs[-1]), xs.all(pack(x) => x != xs), xs.find(pack(x) => x == xs[-1])",
    "exhale xs.map(pack(x) { xs.push(x); snuff xs.len() }), xs",
];

/// Machine code that can't tell how a list lies makes it one of values before it reads it. It does that
/// with any list that it comes to, and a loop or a builtin may be in the middle of that one: it goes on
/// with the same items. So the lists are made that in front of each instruction in turn.
#[test]
fn a_list_may_become_one_of_values_while_somebody_walks_it() {
    let one = ("", Turn::One, false, None, Place::Never);
    let (mut lists, mut in_all) = (0, 0);
    for items in ["3, 1, 2", "2.5, -0.0, 1.0", "true, false, true"] {
        // One that lies in its block, and one that has memory of its own.
        for times in [1, 14] {
            for walk in WALKS {
                let xs = format!("[{items}].repeat({times})");
                let src = format!("pull work(xs) {{\n  {walk}\n}}\nwork({xs})\n");
                let (want, _) = runs(&src);
                let whole = walked(&src, 0);
                assert_eq!(want, whole.0, "{src}");
                let bytes = crate::syntax::parse(&src).expect("parses");
                let bytes = crate::lower::module_bytes(&bytes, "t.cig").expect("lowers");
                for at in (1..).step_by(if times == 1 { 1 } else { 23 }) {
                    super::super::stack_starts_here(2 << 20);
                    let p = super::super::open(bytes.clone()).expect("opens");
                    p.attach_test_bodies_for_every_pc();
                    let (buf, mut i) = (Buf::default(), interp());
                    i.out = Box::new(buf.clone());
                    let before = MADE_PLAIN.with(std::cell::Cell::get);
                    let (ended, left) = in_style(one, || {
                        MAKES_PLAIN.set((at, 0));
                        (run_script(&mut i, &p), MAKES_PLAIN.get().0)
                    });
                    assert!(ended.is_ok(), "{src}, at {at}");
                    assert_eq!(buf.text(), want, "{src}, at {at}");
                    // That many instructions it doesn't have.
                    if left > 0 {
                        assert!(at > 8, "{src}: {at}");
                        break;
                    }
                    let made = MADE_PLAIN.with(std::cell::Cell::get) - before;
                    (lists, in_all) = (lists + made.min(1), in_all + 1);
                }
            }
        }
    }
    // Mostly there was such a list just then.
    assert!(lists * 4 > in_all * 3, "{lists} of {in_all}");
}
