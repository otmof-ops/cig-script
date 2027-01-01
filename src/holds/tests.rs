// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! What is held by nothing but itself goes, and nothing else does
//! (cig-script#408). Every guarded kind of storage is counted in a build for
//! tests ([`crate::drops::alive`]), so a script that left something behind when
//! its interpreter is gone is found by the count, and a script that lost
//! something it still had by what it prints.

use super::*;
use crate::burn::{Kernel, Mode};
use crate::interp::Interp;
use std::cell::Cell as Flag;
use std::io::Write;

thread_local! {
    /// The search finds nothing: what every script ran on before.
    pub(super) static OFF: Flag<bool> = const { Flag::new(false) };
    /// What was held from somewhere else is looked at again at once.
    pub(super) static EAGER: Flag<bool> = const { Flag::new(false) };
    /// How many things were emptied.
    pub(super) static EMPTIED: Flag<u64> = const { Flag::new(0) };
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum On {
    Tree,
    Vm,
    /// Without the VM's quick way through an instruction.
    VmPlainly,
}

/// How the search goes about it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum How {
    AsEver,
    Eager,
    Off,
}

#[derive(Clone, Default)]
struct Printed(Rc<RefCell<Vec<u8>>>);

impl Write for Printed {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// What a run printed, with the code of the error it ended in; how many things
/// it left alive with its interpreter gone; how many there were when the
/// script had run and the interpreter was still there; and the most at once.
struct Ran {
    printed: String,
    left: i64,
    at_its_end: i64,
    most: i64,
}

/// A test on a thread with the stack a run has: a script's call takes some
/// tens of kilobytes of it in a build that optimizes nothing.
fn deep(test: impl FnOnce() + Send + 'static) {
    let thread = std::thread::Builder::new().stack_size(256 << 20);
    let done = thread.spawn(test).expect("a thread").join();
    if let Err(why) = done {
        std::panic::resume_unwind(why);
    }
}

fn run(src: &str, on: On, how: How) -> Ran {
    run_for(src, on, how, 300_000)
}

/// [`run`] with so many steps at the most.
fn run_for(src: &str, on: On, how: How, steps: u64) -> Ran {
    let tree = crate::syntax::parse(src).unwrap_or_else(|e| panic!("{}\n{src}", e.message));
    let report = crate::check::check(&tree, &[]);
    assert!(report.ok(), "{:?}\n{src}", report.errors);
    // What an earlier run left to look at again is not this one's.
    look_at_all_of_it();
    OFF.set(how == How::Off);
    EAGER.set(how == How::Eager);
    let before = crate::drops::alive();
    let printed = Printed::default();
    let (at_its_end, most);
    crate::drops::most_alive();
    let ended = {
        let mut interp = Interp::new(Kernel::ephemeral(Mode::Run));
        interp.out = Box::new(printed.clone());
        interp.set_max_steps(steps);
        let ran = match on {
            On::Tree => interp.run_program(&tree),
            On::Vm | On::VmPlainly => {
                let Ok(bytes) = crate::lower::module_bytes(&tree, "t.cig") else {
                    panic!("does not lower:\n{src}");
                };
                let program = crate::vm::open(bytes).unwrap_or_else(|e| panic!("{}", e.message));
                match on {
                    On::VmPlainly => {
                        crate::vm::tests::no_quick(|| crate::vm::run_script(&mut interp, &program))
                    }
                    _ => crate::vm::run_script(&mut interp, &program),
                }
            }
        };
        at_its_end = crate::drops::alive() - before;
        most = crate::drops::most_alive() - before;
        ran.err().map(|e| e.code.to_string())
    };
    look_at_all_of_it();
    let left = crate::drops::alive() - before;
    OFF.set(false);
    EAGER.set(false);
    // What a run without the search left was remembered, and goes now.
    look_at_all_of_it();
    assert_eq!(crate::drops::alive() - before, 0, "{on:?}, {how:?}\n{src}");
    let mut out = String::from_utf8(printed.0.borrow().clone()).expect("utf-8");
    out.extend(ended);
    Ran {
        printed: out,
        left,
        at_its_end,
        most,
    }
}

/// Look at everything there is to look at again, until no more goes.
fn look_at_all_of_it() {
    while look_at_all() || crate::held::rings::look_at_all() > 0 {}
    crate::interp::env::drop_the_free_scopes();
}

/// Twenty-one ways a function comes to hold what holds it, `N` times each.
const SHAPES: [(&str, &str); 21] = [
    (
        "a function that does not call itself",
        "pull f(n) { pull g(x) { snuff x + n }; snuff g(1) }
for i in 0..N { t += f(i) }",
    ),
    (
        "one that does",
        "pull f(n) { pull g(k) { if k == 0 { snuff n }; snuff g(k - 1) }; snuff g(2) }
for i in 0..N { t += f(i) }",
    ),
    (
        "two that call each other",
        "pull f(n) {
  pull one(k) { if k == 0 { snuff n }; snuff two(k - 1) }
  pull two(k) { if k == 0 { snuff n + 1 }; snuff one(k - 1) }
  snuff one(3)
}
for i in 0..N { t += f(i) }",
    ),
    (
        "made anew each turn of a loop",
        "for i in 0..N { pull g(k) { if k == 0 { snuff i }; snuff g(k - 1) }; t += g(2) }",
    ),
    (
        "and given to a builtin there",
        "stick xs = [1, 2]
for i in 0..N { pull g(k) { if k == 0 { snuff i }; snuff g(k - 1) }; t += xs.map(g)[1] }",
    ),
    (
        "kept outside of its block by the call that made it",
        "pull f(n) {
  roll out = null
  if n >= 0 { pull g(k) { if k == 0 { snuff n }; snuff g(k - 1) }; out = g }
  snuff out(2)
}
for i in 0..N { t += f(i) }",
    ),
    (
        "in a list of the call that made it",
        "pull f(n) {
  roll fs = []
  for i in 0..2 { pull say(k) { if k == 0 { snuff n + i }; snuff say(k - 1) }; fs.push(say) }
  snuff fs[1](1)
}
for i in 0..N { t += f(i) }",
    ),
    (
        "in the variable of a loop",
        "for i in 0..N {
  for g in [0] { g = pack(k) { if k == 0 { snuff i }; snuff g(k - 1) }; t += g(2) }
}",
    ),
    (
        "in a burn",
        "for i in 0..N { burn unlit { pull g(k) { if k == 0 { snuff i }; snuff g(k - 1) }; t += g(2) } }",
    ),
    (
        "handed out, and dropped later",
        "pull make(n) { pull g(k) { if k == 0 { snuff n }; snuff g(k - 1) }; snuff g }
for i in 0..N { stick g = make(i); t += g(2) }",
    ),
    (
        "an object and its methods",
        "pull make(n) {
  stick self = {n: n}
  self.get = pack() => self.n
  self.up = pack(k) => self.get() + k
  snuff self
}
for i in 0..N { t += make(i).up(1) }",
    ),
    (
        "an object a call made for itself",
        "pull use(n) {
  stick self = {n: n}
  self.get = pack() => self.n
  self.twice = pack() => self.get() * 2
  snuff self.twice()
}
for i in 0..N { t += use(i) }",
    ),
    (
        "given to an empty variable whose call is long over",
        "pull make(n) {
  roll last = null
  snuff pack(k) { last = pack(j) { if j == 0 { snuff n + k }; snuff last(j - 1) }; snuff last(2) }
}
for i in 0..N { stick f = make(i); t += f(1) + f(2) }",
    ),
    (
        "in the place of somebody else's function there",
        "pull top(k) { snuff k }
pull make(n) {
  roll last = top
  snuff pack(k) { last = pack(j) { if j == 0 { snuff n + k }; snuff last(j - 1) }; snuff last(2) }
}
for i in 0..N { stick f = make(i); t += f(1) + f(2) }",
    ),
    (
        "an object of more values than a first look takes",
        "pull make(n) {
  stick self = {n: n}
  for i in 0..150 { self[\"k${i}\"] = [i] }
  self.get = pack() => self.n
  snuff self
}
for i in 0..N { t += make(i).get() }",
    ),
    (
        "an object whose methods lie in a map of their own",
        "pull make(n) {
  stick self = {n: n, does: {}}
  for i in 0..150 { self.does[\"m${i}\"] = pack() => self.n + i }
  snuff self
}
for i in 0..N { stick o = make(i); t += o.does.m7() }",
    ),
    (
        "objects in a list of the call that made them",
        "pull use(n) {
  roll all = []
  pull make(k) { stick self = {k: k}; self.get = pack() => self.k + n; snuff self }
  for i in 0..20 { all.push(make(i)) }
  snuff all[3].get()
}
for i in 0..N { t += use(i) }",
    ),
    (
        "given to an object that calls it back",
        "pull make(n) {
  roll told = null
  snuff {n: n, on: pack(f) { told = f }, tell: pack() => (told ?? pack() => 0)()}
}
pull use(i) { stick o = make(i); o.on(pack() => o.n + 1); snuff o.tell() }
for i in 0..N { t += use(i) }",
    ),
    (
        "left by an error",
        "pull f(n) { pull g(k) { if k == 0 { cough \"no\" }; snuff g(k - 1) }; snuff g(2) }
for i in 0..N { try { f(i) } ashtray e { t += 1 } }",
    ),
    (
        "made in a function a builtin calls",
        "stick xs = [1, 2]
pull f(n) { snuff xs.map(pack(x) { pull g(k) { if k == 0 { snuff n }; snuff g(k - 1) }; snuff g(x) })[0] }
for i in 0..N { t += f(i) }",
    ),
    (
        "given to a tail call",
        "pull last(f, n) { snuff f(n) }
pull f(n) { pull g(k) { if k == 0 { snuff n }; snuff g(k - 1) }; snuff last(g, 2) }
for i in 0..N { t += f(i) }",
    ),
];

/// Ways in which lists and maps come to hold one another, `N` times each, with functions in between
/// or without any.
const DATA: [(&str, &str); 23] = [
    (
        "two records that name each other",
        "for i in 0..N { stick a = {n: i, to: null}; stick b = {n: 1, to: a}; a.to = b; t += a.to.n }",
    ),
    (
        "a list that has itself",
        "for i in 0..N { stick a = [i]; a.push(a); t += a[1][1][0] }",
    ),
    (
        "one that got itself by `insert`, and one by an index",
        "for i in 0..N { stick a = [i]; a.insert(0, a); stick b = [i, 0]; b[1] = b; t += a[0][1] + b[1][0] }",
    ),
    (
        "maps that have each other under a key, by `set` and by an index",
        "for i in 0..N { stick a = {n: i}; stick b = {a: a}; a[\"k${i}\"] = b; stick c = {n: i}; c.set(\"c\", [c]); t += a[\"k${i}\"].a.n + c.c[0].n }",
    ),
    (
        "a list that was made longer by one that has it",
        "for i in 0..N { stick a = [i]; stick b = [[a], 2]; a.extend(b); t += a[1][0][0] }",
    ),
    (
        "a list in two directions",
        "pull made(n) {
  stick first = {n: n, next: null, back: null}
  roll last = first
  for k in 0..6 { stick one = {n: n + k, next: null, back: last}; last.next = one; last = one }
  snuff first
}
for i in 0..N { t += made(i).next.next.back.n }",
    ),
    (
        "a tree whose nodes name their parent",
        "pull grown(up, deep) {
  stick node = {deep: deep, up: up, children: []}
  if deep > 0 { for k in 0..2 { node.children.push(grown(node, deep - 1)) } }
  snuff node
}
for i in 0..N { t += grown(null, 2).children[1].up.deep }",
    ),
    (
        "a graph in a table by their number",
        "pull graph(n) {
  roll all = []
  for i in 0..5 { all.push({n: n + i, out: [], into: []}) }
  for i in 0..5 { stick to = all[(i * 2 + 1) % 5]; all[i].out.push(to); to.into.push(all[i]) }
  snuff all
}
for i in 0..N { t += graph(i)[3].out[0].n }",
    ),
    (
        // (More of them than a row has.)
        "a graph in a map by their names, which each of them has",
        "pull graph(n) {
  stick all = {}
  for i in 0..40 { all[\"k${i}\"] = {n: n + i, of: all, next: null} }
  for i in 0..40 { all[\"k${i}\"].next = all[\"k${(i + 7) % 40}\"] }
  for i in 0..8 { all.remove(\"k${i * 5 + 1}\") }
  snuff all
}
for i in 0..N { t += graph(i)[\"k3\"].next.of[\"k4\"].n }",
    ),
    (
        // (The table has many names before, and says nothing of where it leads.)
        "a thing that is in a large table, and then hears of it",
        "for i in 0..N {
  stick all = {}
  for k in 0..40 { all[\"k${k}\"] = k }
  stick a = {n: i, of: null}
  all.a = a
  a.of = all
  t += a.of.a.n + all.k7
}",
    ),
    (
        "a node that is its own parent, and gets another",
        "pull node(n) { stick it = {n: n, up: null}; it.up = it; snuff it }
for i in 0..N { stick a = node(i); stick b = node(1); a.up = b; t += a.up.up.n }",
    ),
    (
        "a ring that is opened and closed again",
        "for i in 0..N { stick a = {n: i}; stick b = {a: a}; a.b = b; a.b = null; t += b.a.n; a.b = [b] }",
    ),
    (
        "a ring that goes when a table forgets it",
        "stick table = {}
for i in 0..N { stick a = {n: i, all: [table]}; a.me = a; table[\"k${i % 3}\"] = a; t += table[\"k${i % 3}\"].me.n }
for k in 0..3 { table.remove(\"k${k}\") }",
    ),
    (
        "objects with functions of their own that name each other",
        "pull made(n, up) {
  stick self = {n: n, up: up, below: []}
  self.get = pack() => self.n
  self.add = pack(k) { self.below.push(made(k, self)); snuff self }
  snuff self
}
for i in 0..N { stick o = made(i, null).add(2).add(3); t += o.below[1].up.get() }",
    ),
    (
        "a tree in a function that a node of it has",
        "for i in 0..N { stick a = {n: i, up: null}; stick b = {n: 1, up: a, on: pack() => a.n}; a.below = [b]; t += b.on() }",
    ),
    (
        "a ring through a variable that two functions share",
        "for i in 0..N { roll all = [{n: i, up: null}]; stick add = pack(x) { all.push({n: x, up: all}) }; stick len = pack() => all.len(); add(2); all[0].up = {all: all, add: add, len: len}; t += len() }",
    ),
    (
        "rings that hold a table which stays",
        "stick table = [[1], [2, [3]]]
for i in 0..N { stick a = {n: i, of: table}; a.me = [a]; t += a.me[0].of[1][1][0] }",
    ),
    (
        "one that a loop goes through while it goes",
        "pull made(n) { stick a = [n, 1, 2]; a[1] = {a: a}; snuff a }
for i in 0..N { for x in made(i) { if x == 2 { t += 1 } } }",
    ),
    (
        "kept by a function that somebody has",
        "stick have = []
pull made(n) {
  stick x = {n: n, l: [n], get: null, me: null}
  x.get = pack() => x.n + x.l[0]
  x.me = x
  snuff x.get
}
for i in 0..N {
  have.push(made(i))
  if have.len() > 3 { have.remove(0) }
  for get in have { t += get() }
}",
    ),
    (
        "kept by a variable that a function shares which somebody has",
        "stick have = []
pull made(n) {
  roll x = null
  stick get = pack() => x.n + x.l[0]
  x = {n: n, l: [n], put: null, me: null}
  x.put = pack(l) { x.l = l }
  x.me = x
  snuff get
}
for i in 0..N {
  have.push(made(i))
  if have.len() > 3 { have.remove(0) }
  for get in have { t += get() }
}",
    ),
    (
        "through a list that two have, one of them just made",
        "for i in 0..N {
  stick l = []
  stick a = {n: i, l: l}
  stick b = {l: l}
  a.l.push({n: 1, up: b})
  t += a.l[0].up.l[0].n
}",
    ),
    (
        "through a list that got longer in its place",
        "for i in 0..N { stick a = {n: i, all: null}; roll l = [1]; l = l + [a]; a.all = l; t += a.all[1].n }",
    ),
    (
        "left by an error in the middle",
        "for i in 0..N { try { stick a = {n: i}; a.b = {a: [a]}; cough \"no\" } ashtray e { t += 1 } }",
    ),
];

/// All of it goes with the look over everything, on both machines and by the slow ways too. What the
/// script printed is what it prints where nothing is ever looked for, and that leaves something.
#[test]
fn data_that_holds_itself_goes() {
    deep(|| {
        for (what, src) in DATA {
            let of = |turns: usize| {
                let src = src.replace('N', &turns.to_string());
                format!("roll t = 0\n{src}\nexhale t\n")
            };
            let turns = if cfg!(debug_assertions) { 60 } else { 600 };
            for on in [On::Tree, On::Vm, On::VmPlainly] {
                let off = run(&of(turns), on, How::Off);
                assert!(off.left >= turns as i64, "{what}, {on:?}: {}", off.left);
                for how in [How::AsEver, How::Eager] {
                    let ran = run(&of(turns), on, how);
                    assert_eq!(ran.printed, off.printed, "{what}, {on:?}, {how:?}");
                    assert_eq!(ran.left, 0, "{what}, {on:?}, {how:?}");
                }
                // While it runs there's no more than what a few looks are apart.
                for lengths in [(8, 30), (3, 1000), (5, 12)] {
                    crate::held::rings::has_lengths(Some(lengths));
                    let ran = run(&of(turns), on, How::AsEver);
                    let long = run(&of(4 * turns), on, How::AsEver);
                    crate::held::rings::has_lengths(None);
                    assert_eq!(ran.printed, off.printed, "{what}, {on:?}, {lengths:?}");
                    assert_eq!((ran.left, long.left), (0, 0), "{what}, {on:?}, {lengths:?}");
                    if lengths.1 < 1000 {
                        assert!(
                            long.most < ran.most + 300,
                            "{what}, {on:?}, {lengths:?}: {} at once, and {} in four times as many turns",
                            ran.most,
                            long.most
                        );
                    }
                }
            }
        }
    });
}

/// Objects that name their class, a map of functions that captured nothing: none of them leads
/// anywhere, and so no list that gets a few of them is written down. A class with a function that
/// captured something may lead back to that list. (All functions of the tree-walker have the scope
/// they were made in.)
#[test]
fn a_class_whose_functions_captured_nothing_leads_nowhere() {
    let src = "stick seen = [[1]]
stick KIND = {is_text: pack(self) => true, name: pack(self) => WHOSE}
pull text(s) { snuff {cls: KIND, s: s} }
pull text_by_name(s) {
  stick made = {}
  made.cls = KIND
  made.s = s
  snuff made
}
stick box = {all: []}
stick by = {n: 0}
for k in 0..4 {
  box.all.push(text(k))
  box.all.push([text(k), text_by_name(k)])
  by[\"k${k}\"] = text_by_name(k)
}
exhale len(box.all), box.all[7][1].cls.is_text(1), len(by)
";
    deep(move || {
        let of = |whose: &str, on: On| {
            crate::held::rings::written_by(|| {
                let ran = run(&src.replace("WHOSE", whose), on, How::AsEver);
                assert_eq!(ran.printed.trim(), "8 true 5", "{on:?}");
                assert_eq!(ran.left, 0, "{on:?}");
            })
        };
        for on in [On::Vm, On::VmPlainly] {
            assert_eq!(of("self.s", on), 0, "{on:?}");
            assert_eq!(of("seen", on), 1, "{on:?}");
        }
        assert!(of("self.s", On::Tree) > 0);
    });
}

/// A script that lets go of a ring and never puts a list or a map anywhere again: the count of its
/// steps asks for it, on both machines. By then the ring is gone, long before the run ends. And what
/// somebody has stays, however often it's asked for.
#[test]
fn the_last_ring_goes_while_the_script_computes() {
    deep(|| {
        let made = "pull made(n) {
  stick first = {n: n, next: null}
  roll last = first
  for k in 0..50 { stick one = {n: k, next: null, back: last}; last.next = one; last = one }
  first.back = last
  snuff first
}
";
        let turns = if cfg!(debug_assertions) {
            1_100_000
        } else {
            3_000_000
        };
        let computes = format!("for i in 0..{turns} {{ t += i % 7 }}\nexhale t");
        for on in [On::Tree, On::Vm] {
            let gone = format!("{made}roll t = made(3).next.n\n{computes}, made(1).back.n\n");
            let kept = format!("{made}stick it = made(3)\nroll t = 0\n{computes}, it.back.next\n");
            let gone = run_for(&gone, on, How::AsEver, 0);
            assert!(gone.at_its_end < 80, "{on:?}: {} left", gone.at_its_end);
            assert!(gone.printed.ends_with(" 49\n"), "{on:?}: {}", gone.printed);
            let kept = run_for(&kept, on, How::AsEver, 0);
            assert!(kept.at_its_end > 50, "{on:?}: {} left", kept.at_its_end);
            assert!(
                kept.printed.ends_with(" null\n"),
                "{on:?}: {}",
                kept.printed
            );
            assert_eq!((gone.left, kept.left), (0, 0), "{on:?}");
        }
    });
}

/// What nobody can ask for is never much more than what somebody can: as many wait to
/// be let go of in a long run as in a short one, on both machines.
#[test]
fn what_waits_does_not_pile_up() {
    deep(|| {
        for (what, src) in SHAPES {
            for on in [On::Tree, On::Vm] {
                let most = |n: &str| {
                    let src = format!("roll t = 0\n{}\nexhale t\n", src.replace('N', n));
                    run(&src, on, How::AsEver).most
                };
                let (short, long) = (most("300"), most("3000"));
                assert!(long <= short + 8, "{what}, {on:?}: {short}, then {long}");
            }
        }
    });
}

#[test]
fn no_shape_leaves_anything_a_call_behind() {
    deep(|| {
        for (what, src) in SHAPES {
            let of = |turns: usize| {
                let src = src.replace('N', &turns.to_string());
                format!("roll t = 0\n{src}\nexhale t\n")
            };
            // As many turns as it takes for a little left at each to show.
            let (few, many) = match (src.contains("0..150"), cfg!(debug_assertions)) {
                (true, true) => (10, 50),
                (true, false) => (20, 120),
                (false, true) => (200, 1_000),
                (false, false) => (1_000, 10_000),
            };
            for on in [On::Tree, On::Vm, On::VmPlainly] {
                let (less, more) = (
                    run(&of(few), on, How::AsEver),
                    run(&of(many), on, How::AsEver),
                );
                let off = run(&of(many), on, How::Off);
                assert_eq!(more.printed, off.printed, "{what}, {on:?}");
                assert_eq!((less.left, more.left), (0, 0), "{what}, {on:?}");
                // While it runs there's no more than is let go of at once.
                assert!(
                    more.at_its_end < less.at_its_end + 16,
                    "{what}, {on:?}: {} and {}",
                    less.at_its_end,
                    more.at_its_end
                );
                let (eager, off) = (run(&of(30), on, How::Eager), run(&of(30), on, How::Off));
                assert_eq!(
                    (eager.printed, eager.left),
                    (off.printed, 0),
                    "{what}, {on:?}"
                );
            }
            // And each did leave something, on the tree-walker at least.
            assert!(
                run(&of(few), On::Tree, How::Off).left >= few as i64,
                "{what}"
            );
        }
    });
}

/// An object made field by field, with two functions that share it.
const MADE: &str = "pull made(n) {
  roll self = {}
  self.n = n
  self.get = pack() => self.n
  pull add(k) { self.n += k; snuff self }
  self.add = add
  snuff self
}
roll t = 0
";

/// `body` in two hundred turns, on `on`.
fn with_objects(body: &str, on: On, how: How) -> Ran {
    let src = format!("{MADE}for i in 0..200 {{\n  {body}\n}}\nexhale t\n");
    run(&src, on, how)
}

/// An object goes as soon as nobody but its own functions holds it. The search is switched off
/// here, so nothing else can have found it.
///
/// The last turn's can still be in a register when the run ends, with one of its functions in
/// another. Those go in the order in which they lie, and the object may come first. So there is
/// what one turn makes at the most, after two hundred.
#[test]
fn an_object_goes_with_its_last_holder_and_its_functions_with_it() {
    deep(|| {
        for body in [
            "stick o = made(i); t += o.get()",
            "t += made(i).add(1).get()",
            "stick all = [made(i), made(i + 1)]; t += all[0].get() + all[1].add(2).n",
            "roll o = made(i); o = o.add(2); t += o.get(); o = null",
            "stick o = {inside: made(i)}; t += o.inside.get()",
            // One of its functions goes before it, and it gets another one.
            "stick o = made(i); o.get = pack() => 7; t += o.get()",
            "stick o = made(i); stick had = o.remove(\"get\"); t += o.n",
            // As many fields as a map has that is a row.
            "stick o = made(i); for k in 0..29 { o[\"k${k}\"] = k }; t += o.get() + o.len()",
        ] {
            let want = with_objects(body, On::Tree, How::AsEver).printed;
            let ran = with_objects(body, On::Vm, How::Off);
            assert_eq!(ran.printed, want, "{body}");
            assert!(ran.left < 10, "{body}: {} left", ran.left);
            assert!(ran.most < 64, "{body}: {} at once", ran.most);
            // Without the quick ways a call's registers may have the function longer than the
            // object is there, and then a look finds it.
            let ran = with_objects(body, On::VmPlainly, How::AsEver);
            assert_eq!((ran.printed, ran.left), (want, 0), "{body}");
        }
    });
}

/// Somebody has a function that leads to the object, whoever that is: it's all there as long as
/// that is, and a look finds it when that is gone.
#[test]
fn an_object_stays_for_whoever_has_one_of_its_functions() {
    // (What the program does, and whether it's certain that only a look can find it.)
    const BODIES: [(&str, bool); 14] = [
        ("stick f = made(i).get; t += f() + f()", false),
        // A function that isn't in it, and that calls one which is. (The second object has the
        // registers that the first one's functions were made in, so nobody but it has those.)
        (
            "pull keeps(n) { stick o = made(n); made(0); snuff pack() => o.add(1).get() }; stick f = keeps(i); t += f() + f()",
            false,
        ),
        // One of its own functions is over another map: it has as many as captured it, and they
        // aren't the same ones.
        (
            "pull linked(n) { stick a = made(n); stick b = {n: n}; a.f = pack() => b.n; snuff a }; pull keeps(n) { stick o = linked(n); linked(0); snuff pack() => o.f() + o.get() }; stick f = keeps(i); t += f() + f()",
            false,
        ),
        // The register that it was made in has it still, and so has the call that it was given to.
        (
            "stick o = made(i); o.more = pack() => o.n + 1; t += o.more()",
            false,
        ),
        (
            "stick o = made(i); t += [1, 2].map(pack(x) => x + o.n)[1]",
            false,
        ),
        (
            "stick add = made(i).add; add(1); add(2); t += add(3).get()",
            false,
        ),
        // One function of it has captured another one.
        (
            "stick o = made(i); stick f = pack() => o.n; o.f = f; o.g = pack() => f(); t += o.g()",
            true,
        ),
        (
            "stick o = made(i); pull f() { snuff o.n }; o.f = f; t += f()",
            false,
        ),
        // It's asked once, and then it's held as anything is.
        (
            "roll f = made(i).get; for k in 0..5 { stick g = f; t += g(); f = g }",
            false,
        ),
        // Two that know each other, by functions of each.
        (
            "stick a = made(i); stick b = made(1); a.f = pack() => b.n; b.f = pack() => a.n; t += a.f() + b.f()",
            true,
        ),
        // The function lies in something that lies in the object.
        (
            "stick o = made(i); o.inside = {f: pack() => o.n}; t += o.inside.f()",
            true,
        ),
        (
            "stick o = made(i); o.all = [pack() => o.n]; t += o.all[0]()",
            true,
        ),
        // One field more than a row has: it's a table, and nobody goes through that for this.
        (
            "stick o = made(i); for k in 0..30 { o[\"k${k}\"] = k }; t += o.get() + o.len()",
            true,
        ),
        (
            "stick o = made(i); stick kept = [o.get]; t += kept[0]()",
            false,
        ),
    ];
    deep(|| {
        for (body, takes_a_look) in BODIES {
            let want = with_objects(body, On::Tree, How::AsEver).printed;
            for on in [On::Vm, On::VmPlainly] {
                for how in [How::AsEver, How::Eager] {
                    let ran = with_objects(body, on, how);
                    assert_eq!(ran.printed, want, "{body}, {on:?}, {how:?}");
                    assert_eq!(ran.left, 0, "{body}, {on:?}, {how:?}");
                }
                let off = with_objects(body, on, How::Off);
                assert_eq!(off.printed, want, "{body}, {on:?}");
                let stays = off.left >= 200;
                assert!(stays || !takes_a_look, "{body}, {on:?}: {} left", off.left);
            }
        }
    });
}

/// Eighty functions, each of which calls the next: more than is looked at when a
/// call ends, and all of it goes with the interpreter.
#[test]
fn a_whole_programs_functions_go_with_its_interpreter() {
    deep(|| {
        let mut src = String::new();
        for i in 0..80 {
            let next = (i + 1) % 80;
            src += &format!("roll n{i} = [{i}]\npull f{i}(k) {{ n{i} = [k]; if k == 0 {{ snuff {i} }}; snuff f{next}(k - 1) }}\n");
        }
        src += "exhale f0(100)\n";
        for on in [On::Tree, On::Vm] {
            let ran = run(&src, on, How::AsEver);
            assert_eq!((ran.printed.as_str(), ran.left), ("20\n", 0), "{on:?}");
            assert!(run(&src, on, How::Off).left > 80, "{on:?}");
        }
    });
}

#[test]
fn a_function_that_gets_out_finds_the_names_it_was_made_beside() {
    deep(|| {
        let src = include_str!("../../tests/walker/functions-that-get-out.cig");
        let want = include_str!("../../tests/walker/functions-that-get-out.out");
        for on in [On::Tree, On::Vm] {
            for how in [How::AsEver, How::Eager, How::Off] {
                let ran = run(src, on, how);
                assert_eq!(ran.printed, want, "{on:?}, {how:?}");
                assert!(
                    ran.left == 0 || how == How::Off,
                    "{on:?}, {how:?}: {}",
                    ran.left
                );
            }
        }
    });
}

/// A function made in `scope`: it holds it.
fn made_in(scope: &Env) -> Value {
    let body = crate::syntax::parse_expr_src("n", Default::default()).expect("parses");
    let code = crate::value::FnCode::Expr(Rc::new(body));
    let params: Rc<[String]> = Rc::from(Vec::new());
    Value::Func(Rc::new(Function::walked(None, &params, code, scope)))
}

#[derive(Debug, PartialEq)]
enum Goes {
    AtOnce,
    WhenLookedAtAgain,
    Never,
}

/// When the scope `fill` puts names in goes, once it is released, with what
/// `fill` hands out still there. As long as it is held it has its names.
fn goes(fill: impl FnOnce(&Env) -> Value) -> Goes {
    look_at_all_of_it();
    let scope = Scope::child(&Scope::root());
    scope.declare("n", Value::Int(7), false);
    let out = fill(&scope);
    let held = Rc::downgrade(&scope);
    Scope::release(scope);
    let there = || {
        let scope = held.upgrade();
        if let Some(scope) = &scope {
            assert!(matches!(scope.get("n"), Some(Value::Int(7))));
        }
        scope.is_some()
    };
    let when = match (there(), look_at_all_of_it(), there()) {
        (false, (), _) => Goes::AtOnce,
        (true, (), false) => Goes::WhenLookedAtAgain,
        (true, (), true) => Goes::Never,
    };
    drop(out);
    when
}

#[test]
fn a_scope_only_its_own_functions_hold_goes_when_it_ends() {
    assert_eq!(goes(|_| Value::Null), Goes::AtOnce);
    // One by its name, and one in a list in a list.
    assert_eq!(
        goes(|s| {
            s.declare("f", made_in(s), false);
            Value::Null
        }),
        Goes::AtOnce
    );
    assert_eq!(
        goes(|s| {
            let deep = Value::list(vec![Value::list(vec![made_in(s), made_in(s)])]);
            s.declare("deep", deep, false);
            Value::Null
        }),
        Goes::AtOnce
    );
    // Made in a block inside it and kept in a name of its own.
    assert_eq!(
        goes(|s| {
            let block = Scope::child(s);
            block.declare("near", Value::Int(1), false);
            block.declare("f", made_in(&block), false);
            s.declare("out", block.get("f").expect("f"), true);
            Scope::release(block);
            Value::Null
        }),
        Goes::AtOnce
    );
    // Beside a list longer than any search is, which need not be walked.
    assert_eq!(
        goes(|s| {
            s.declare("rows", Value::list(vec![Value::Int(0); 100_000]), false);
            s.declare("in_a_list", Value::list(vec![made_in(s)]), false);
            s.declare("f", made_in(s), false);
            Value::Null
        }),
        Goes::AtOnce
    );
    // Under two names of it, which a glance takes for somebody else's.
    assert_eq!(
        goes(|s| {
            let f = made_in(s);
            s.declare("f", f.clone(), false);
            s.declare("g", f, false);
            Value::Null
        }),
        Goes::WhenLookedAtAgain
    );
    assert_eq!(
        goes(|s| {
            let both = Value::list(vec![made_in(s), made_in(s)]);
            s.declare("both", both.clone(), false);
            s.declare("again", both, false);
            Value::Null
        }),
        Goes::WhenLookedAtAgain
    );
}

#[test]
fn a_scope_something_else_holds_stays_with_its_names() {
    // A function handed out, alone and with its name still in the scope.
    assert_eq!(goes(made_in), Goes::Never);
    assert_eq!(
        goes(|s| {
            let f = made_in(s);
            s.declare("f", f.clone(), false);
            f
        }),
        Goes::Never
    );
    // One of two; a list that has it; one that a function outside holds.
    assert_eq!(
        goes(|s| {
            s.declare("f", made_in(s), false);
            made_in(s)
        }),
        Goes::Never
    );
    assert_eq!(
        goes(|s| {
            let kept = Value::list(vec![made_in(s)]);
            s.declare("kept", kept.clone(), false);
            kept
        }),
        Goes::Never
    );
    assert_eq!(
        goes(|s| {
            let f = made_in(s);
            s.declare("f", f.clone(), false);
            let outside = Scope::child(&Scope::root());
            outside.declare("f", f, false);
            made_in(&outside)
        }),
        Goes::Never
    );
    // A block inside it that is still held.
    assert_eq!(
        goes(|s| {
            let block = Scope::child(s);
            s.declare("out", made_in(&block), true);
            made_in(&block)
        }),
        Goes::Never
    );
    // Further inside than the search goes: left as it is, and right.
    let behind = |others: usize| {
        goes(|s| {
            let mut many = vec![Value::Int(0); others];
            many.push(made_in(s));
            s.declare("many", Value::list(many), false);
            Value::Null
        })
    };
    assert_eq!(behind(AT_A_CALL * 2), Goes::WhenLookedAtAgain);
    assert_eq!(behind(MUCH_LATER * 2), Goes::Never);
}

/// A value held by one other and looked at again is not let go of.
#[test]
fn what_one_other_still_holds_is_kept_however_often_it_is_looked_at() {
    look_at_all_of_it();
    let scope = Scope::child(&Scope::root());
    let map = Value::map([("n".to_string(), Value::Int(7))].into_iter().collect());
    scope.declare("m", map, false);
    remember(Thing::Scope(Env::clone(&scope)), 0);
    for _ in 0..3 {
        look_at_all_of_it();
        assert!(matches!(scope.get("m"), Some(Value::Map(m)) if m.borrow().len() == 1));
        assert_eq!(
            LATER.with_borrow(|l| l.rows.iter().map(VecDeque::len).sum::<usize>()),
            1
        );
    }
    drop(scope);
    look_at_all_of_it();
    assert_eq!(
        LATER.with_borrow(|l| l.rows.iter().map(VecDeque::len).sum::<usize>()),
        0
    );
}

/// Things that live long are looked at a few times each, not once for every
/// one that comes.
#[test]
fn what_lives_long_is_looked_at_a_few_times() {
    deep(|| {
        let src = "roll all = []
pull make(n) { pull g(k) { if k == 0 { snuff n }; snuff g(k - 1) }; snuff g }
for i in 0..4000 { all.push(make(i)) }
exhale all.map(pack(g) => g(1)).sum()\n";
        for on in [On::Tree, On::Vm] {
            LOOKED.set(0);
            let ran = run(src, on, How::AsEver);
            assert_eq!((ran.printed.as_str(), ran.left), ("7998000\n", 0), "{on:?}");
            let looked = LOOKED.get();
            // Two or a few more for each that came, one for each when the run was
            // over (the VM's own frame ends before the interpreter does), and one
            // of this test's own.
            let each = match on {
                On::Tree => 4,
                _ => 5,
            };
            assert!(
                (4_000 * each..4_000 * (each + 3)).contains(&looked),
                "{on:?}: {looked}"
            );
        }
    });
}

/// A closure over a map that lives for the whole run is looked at a handful of
/// times, however many others come and go beside it: what those earn is not
/// spent on it.
#[test]
fn one_that_stays_is_left_alone_while_many_come_and_go() {
    deep(|| {
        let of = |many: usize| {
            format!(
                "pull once(g) {{ snuff g(1) }}
pull all(f) {{
  roll t = 0
  for i in 0..{many} {{ stick p = {{n: i}}; t += once(pack(x) => x + p.n) }}
  snuff t + f(1)
}}
stick o = {{n: 1, more: [1, 2, 3, 4, 5, 6, 7, 8, 9]}}
exhale all(pack(x) => x + o.n)\n"
            )
        };
        for on in [On::Tree, On::Vm] {
            let looks = |many: usize| {
                LOOKED.set(0);
                let ran = run(&of(many), on, How::AsEver);
                assert_eq!(ran.printed, format!("{}\n", many * (many + 1) / 2 + 2));
                assert_eq!(ran.left, 0, "{on:?}");
                LOOKED.get()
            };
            let (few, many) = (looks(500), looks(8_000));
            assert!(few < 20 && many < few + 10, "{on:?}: {few}, {many}");
        }
    });
}

/// A closure over a record is made in a moment and mostly gone in the next, and
/// buys no look at whatever else is alive: each turn of the loop here hands on a
/// closure that hands on twelve others, as `havlak` does. The one that made them is
/// still there when its first while is over. A glance says that a call has it, and it
/// is gone before it could be looked at.
#[test]
fn a_moments_closure_buys_no_look() {
    deep(|| {
        let src = "pull each(n, f) {
  roll t = 0
  for i in 0..n { t += f(i) }
  snuff t
}
pull all() {
  stick o = {a: 1, b: 2, c: 3, d: 4, e: 5, f: 6, g: 7, h: 8, i: 9, j: 10, k: 11, l: 12}
  roll t = 0
  for i in 0..300 { t += each(12, pack(k) => each(2, pack(j) => o.a + i + k + j)) }
  snuff t
}
exhale all()\n";
        for on in [On::Tree, On::Vm] {
            WALKED.set(0);
            let ran = run(src, on, How::AsEver);
            assert_eq!((ran.printed.as_str(), ran.left), ("1126800\n", 0), "{on:?}");
            let walked = WALKED.get();
            // The tree-walker's go by their scopes: fourteen values for each.
            let most = match on {
                On::Tree => 14 * 300 + 100,
                On::Vm | On::VmPlainly => 100,
            };
            assert!(walked < most, "{on:?}: {walked} values for 3,900 closures");
        }
    });
}

/// What nobody but a call has goes when the call ends, without another look; and
/// what is held a moment longer goes at the first look after that. On the VM
/// that is so for a call in the tail's place, for the function of a turn before
/// the next one's is made, and for a closure over a map.
#[test]
fn what_ends_is_looked_at_no_more_than_it_takes() {
    deep(|| {
        for (what, on_the_tree, on_the_vm) in [
            ("one that does", 0, 0),
            ("left by an error", 0, 0),
            ("two that call each other", 0, 1),
            ("made anew each turn of a loop", 0, 1),
            ("an object a call made for itself", 0, 2),
            ("handed out, and dropped later", 1, 2),
            ("in a list of the call that made it", 1, 3),
        ] {
            let (_, src) = SHAPES.iter().find(|(is, _)| *is == what).expect("a shape");
            let src = format!("roll t = 0\n{}\nexhale t\n", src.replace('N', "1000"));
            for (on, looks) in [(On::Tree, on_the_tree), (On::Vm, on_the_vm)] {
                LOOKED.set(0);
                assert_eq!(run(&src, on, How::AsEver).left, 0, "{what}, {on:?}");
                let looked = LOOKED.get();
                assert!(looked < 1_000 * looks + 10, "{what}, {on:?}: {looked}");
            }
        }
    });
}

/// What leads back to a scope is in an object sooner than in a table, so the
/// shortest is gone into first: with the table first, the look at the call's end
/// would stop in it.
#[test]
fn an_object_is_gone_into_before_a_table_beside_it() {
    deep(|| {
        let src = "pull f(n) {
  stick table = [n].repeat(200)
  stick self = {n: n}
  self.get = pack() => self.n + table.len()
  snuff self.get()
}
roll t = 0
for i in 0..1000 { t += f(i) }
exhale t\n";
        LOOKED.set(0);
        let ran = run(src, On::Tree, How::AsEver);
        assert_eq!((ran.printed.as_str(), ran.left), ("699500\n", 0));
        let looked = LOOKED.get();
        assert!(looked < 10, "{looked}");
    });
}

/// While some live on, what is gone is never much more than those.
#[test]
fn what_is_gone_is_never_much_more_than_what_lives() {
    deep(|| {
        let of = |gone: usize| {
            format!(
                "roll all = []
pull make(n) {{ pull g(k) {{ if k == 0 {{ snuff n }}; snuff g(k - 1) }}; snuff g }}
for i in 0..300 {{ all.push(make(i)) }}
roll t = 0
for i in 0..{gone} {{ stick g = make(i); t += g(1) }}
exhale t\n"
            )
        };
        // And while some live on that hold much, each of which a look goes
        // through.
        let large = |gone: usize| {
            format!(
                "roll all = []
pull make(n) {{
  stick self = {{n: n}}
  for i in 0..100 {{ self[\"k${{i}}\"] = [i] }}
  self.get = pack() => self.n
  snuff self
}}
for i in 0..40 {{ all.push(make(i)) }}
roll t = 0
for i in 0..{gone} {{ stick o = make(i); t += o.get() }}
exhale t\n"
            )
        };
        for on in [On::Tree, On::Vm] {
            for (of, gone) in [(&of as &dyn Fn(usize) -> String, 6000), (&large, 600)] {
                let none = run(&of(0), on, How::AsEver).at_its_end;
                let many = run(&of(gone), on, How::AsEver).at_its_end;
                assert!(
                    none > 300 && many < none * 23 / 10,
                    "{on:?}: {none}, {many}"
                );
            }
        }
    });
}

thread_local! {
    /// How many things were looked at again.
    pub(super) static LOOKED: Flag<u64> = const { Flag::new(0) };
    /// How many values were looked at, for whatever reason.
    pub(super) static WALKED: Flag<u64> = const { Flag::new(0) };
}

/// Programs of functions made inside functions, given to each other, kept in
/// lists, objects and variables, called, handed out and left by errors.
struct Program {
    seed: u64,
    src: String,
    indent: usize,
    /// The next name's number, and how many statements may still come.
    next: usize,
    left: usize,
}

/// The names a statement can use.
#[derive(Clone, Default)]
struct Names {
    ints: Vec<String>,
    /// Those of them that can be assigned to.
    counts: Vec<String>,
    funcs: Vec<String>,
    /// Variables that hold a function, and those that may hold one.
    holes: Vec<String>,
    maybe: Vec<String>,
    lists: Vec<String>,
    objects: Vec<String>,
    makers: Vec<String>,
    /// Inside a function: its argument, which its calls count down.
    k: Option<String>,
}

impl Program {
    fn new(seed: u64) -> Program {
        let mut p = Program {
            seed: seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1,
            src: String::new(),
            indent: 0,
            next: 0,
            left: 45,
        };
        let mut names = Names::default();
        p.statements(&mut names, 9);
        for _ in 0..3 {
            let v = p.int(&names, 2);
            p.line(&format!("exhale {v}"));
        }
        p
    }

    fn pick(&mut self, n: usize) -> usize {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        (self.seed >> 11) as usize % n
    }

    fn one(&mut self, of: &[String]) -> Option<String> {
        (!of.is_empty()).then(|| of[self.pick(of.len())].clone())
    }

    fn name(&mut self, of: &str) -> String {
        self.next += 1;
        format!("{of}{}", self.next)
    }

    fn line(&mut self, text: &str) {
        self.src.push_str(&"  ".repeat(self.indent));
        self.src.push_str(text);
        self.src.push('\n');
    }

    /// The argument of a call here.
    fn less(&mut self, names: &Names) -> String {
        match &names.k {
            Some(k) => format!("{k} - 1"),
            None => format!("{}", 1 + self.pick(2)),
        }
    }

    fn int(&mut self, names: &Names, deep: usize) -> String {
        if deep > 0 {
            match self.pick(7) {
                0 => {
                    let (a, b) = (self.int(names, deep - 1), self.int(names, deep - 1));
                    return format!("({a} + {b})");
                }
                1 | 2 => {
                    let (f, k) = (self.func(names, deep - 1), self.less(names));
                    // A function written where it is called is not called here.
                    if !f.starts_with("pack") {
                        return format!("{f}({k})");
                    }
                }
                3 => {
                    if let Some(o) = self.one(&names.objects) {
                        return format!("{o}.n");
                    }
                }
                _ => {}
            }
        }
        match self.one(&names.ints) {
            Some(v) if self.pick(4) > 0 => v,
            _ => format!("{}", self.pick(9)),
        }
    }

    /// A function of one number that gives one.
    fn func(&mut self, names: &Names, deep: usize) -> String {
        for _ in 0..3 {
            let found = match self.pick(7) {
                0 => self.one(&names.holes),
                6 => (self.one(&names.maybe)).map(|m| format!("({m} ?? {})", self.a_pack())),
                1 => self.one(&names.lists).map(|l| format!("{l}[0]")),
                2 => self.one(&names.objects).map(|o| format!("{o}.f")),
                3 if deep > 0 => match self.one(&names.makers) {
                    Some(m) => {
                        let k = self.less(names);
                        Some(format!("{m}({k})"))
                    }
                    None => None,
                },
                _ => self.one(&names.funcs),
            };
            if let Some(f) = found {
                return f;
            }
        }
        let v = self.int(names, 0);
        let k = self.name("k");
        format!("pack({k}) => {k} + {v}")
    }

    /// A function of nothing around it.
    fn a_pack(&mut self) -> String {
        let k = self.name("k");
        format!("pack({k}) => {k}")
    }

    fn block(&mut self, names: &Names, most: usize) {
        self.indent += 1;
        self.statements(&mut names.clone(), most);
        self.indent -= 1;
    }

    /// A function's body: `gives` says what it gives back.
    fn body(&mut self, names: &Names, itself: Option<&str>, gives_a_function: bool) -> String {
        let k = self.name("k");
        let mut own = names.clone();
        own.k = Some(k.clone());
        self.indent += 1;
        let rest = self.src.len();
        let at_nothing = match gives_a_function {
            true => {
                let j = self.name("k");
                format!("pack({j}) => {j}")
            }
            false => self.int(names, 0),
        };
        self.line(&format!("if {k} <= 0 {{ snuff {at_nothing} }}"));
        own.ints.push(k.clone());
        if let Some(f) = itself {
            own.funcs.push(f.to_string());
        }
        let most = 1 + self.pick(4);
        self.statements(&mut own, most);
        let last = match gives_a_function {
            true => self.func(&own, 1),
            false => self.int(&own, 2),
        };
        self.line(&format!("snuff {last}"));
        self.indent -= 1;
        // The parameter's name goes before it.
        self.src.insert_str(rest, &format!("\u{1}{k}\u{1}"));
        k
    }

    fn function(&mut self, head: &str, names: &Names, itself: Option<&str>, gives: bool) {
        let at = self.src.len();
        let k = self.body(names, itself, gives);
        let body = self
            .src
            .split_off(at)
            .replace(&format!("\u{1}{k}\u{1}"), "");
        self.line(&head.replace('@', &k));
        self.src.push_str(&body);
        self.line("}");
    }

    fn statements(&mut self, names: &mut Names, most: usize) {
        for _ in 0..most {
            let Some(left) = self.left.checked_sub(1) else {
                return;
            };
            self.left = left;
            self.statement(names);
        }
    }

    fn statement(&mut self, names: &mut Names) {
        // Nothing with a body of its own where the program is deep already.
        const KINDS: [usize; 23] = [
            0, 2, 7, 8, 9, 12, 1, 12, 17, 18, 18, 19, // and with one
            3, 4, 5, 6, 10, 11, 13, 14, 15, 16, 16,
        ];
        let kinds = match self.indent {
            0..=3 => KINDS.len(),
            _ => 12,
        };
        match KINDS[self.pick(kinds)] {
            0 | 1 => {
                let (v, name) = (self.int(names, 2), self.name("v"));
                self.line(&format!("roll {name} = {v}"));
                names.ints.push(name.clone());
                names.counts.push(name);
            }
            2 => {
                if let Some(name) = self.one(&names.counts) {
                    let v = self.int(names, 1);
                    self.line(&format!("{name} += {v}"));
                }
            }
            3..=5 => {
                let name = self.name("f");
                self.function(&format!("pull {name}(@) {{"), names, Some(&name), false);
                names.funcs.push(name);
            }
            6 => {
                let name = self.name("p");
                self.function(&format!("stick {name} = pack(@) {{"), names, None, false);
                names.funcs.push(name);
            }
            7 => {
                let (a, b) = (self.func(names, 1), self.func(names, 1));
                let name = self.name("l");
                self.line(&format!("stick {name} = [{a}, {b}]"));
                names.lists.push(name);
            }
            8 => {
                if let Some(l) = self.one(&names.lists) {
                    let f = self.func(names, 1);
                    let how = [".push(", "[0] = ("][self.pick(2)];
                    self.line(&format!("{l}{how}{f})"));
                }
            }
            9 => {
                let (f, v, name) = (self.func(names, 1), self.int(names, 1), self.name("o"));
                self.line(&format!("stick {name} = {{f: {f}, n: {v}}}"));
                names.objects.push(name);
            }
            10 | 11 => {
                if let Some(o) = self.one(&names.objects) {
                    self.function(&format!("{o}.f = pack(@) {{"), names, None, false);
                }
            }
            12 => {
                let f = self.func(names, 1);
                match self.one(&names.holes) {
                    Some(h) if self.pick(2) == 0 => self.line(&format!("{h} = {f}")),
                    _ => {
                        let name = self.name("h");
                        self.line(&format!("roll {name} = {f}"));
                        names.holes.push(name);
                    }
                }
            }
            13 => {
                let v = self.int(names, 1);
                self.line(&format!("if {v} > 4 {{"));
                self.block(names, 3);
                self.line("} else {");
                self.block(names, 2);
                self.line("}");
            }
            14 => {
                let i = self.name("i");
                self.line(&format!("for {i} in 0..2 {{"));
                let mut own = names.clone();
                own.ints.push(i);
                self.block(&own, 3);
                self.line("}");
            }
            15 => {
                let e = self.name("e");
                self.line("try {");
                self.block(names, 3);
                if self.pick(2) == 0 {
                    let f = self.func(names, 1);
                    self.line(&format!("  cough {{message: \"no\", f: {f}}}"));
                }
                self.line(&format!("}} ashtray {e} {{"));
                let mut own = names.clone();
                if self.pick(2) == 0 {
                    self.line(&format!("  stick c{e} = {e}.code ?? \"none\""));
                }
                own.k = names.k.clone();
                self.block(&own, 2);
                self.line("}");
            }
            // A variable that holds nothing yet, and one that is given a
            // function by whoever sees it: also long after its scope ended.
            17 => {
                let name = self.name("e");
                self.line(&format!("roll {name} = null"));
                names.maybe.push(name);
            }
            18 => {
                if let Some(m) = self.one(&names.maybe) {
                    let f = self.func(names, 1);
                    let what = match self.pick(4) {
                        0 => "null".to_string(),
                        _ => f,
                    };
                    self.line(&format!("{m} = {what}"));
                }
            }
            // Data beside them: more of it than is looked at.
            19 => {
                let (name, many) = (self.name("d"), [3, 40, 200, 900][self.pick(4)]);
                self.line(&format!("roll {name} = 0..{many}"));
                self.line(&format!("{name}[0] = {}", self.next));
                names.ints.push(format!("{name}[1]"));
            }
            _ => {
                let name = self.name("m");
                self.function(&format!("pull {name}(@) {{"), names, None, true);
                names.makers.push(name);
            }
        }
    }
}

/// `CIG_STRESS_RUNS` programs, from `CIG_STRESS_SEED` on.
fn asked(name: &str, or: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(or)
}

#[test]
fn random_programs_lose_nothing_they_have_and_leave_nothing_behind() {
    deep(|| {
        let (from, runs) = (asked("CIG_STRESS_SEED", 1), asked("CIG_STRESS_RUNS", 400));
        let (mut held_itself, mut stopped) = (0, 0);
        EMPTIED.set(0);
        for seed in from..from + runs {
            let src = Program::new(seed).src;
            if asked("CIG_STRESS_SHOW", 0) == seed {
                println!("{src}");
            }
            let want = run(&src, On::Tree, How::Off);
            held_itself += u64::from(want.left > 0);
            stopped += u64::from(want.printed.contains("E5"));
            for on in [On::Tree, On::Vm] {
                for how in [How::Eager, How::AsEver] {
                    let ran = run(&src, on, how);
                    assert_eq!(
                        ran.printed, want.printed,
                        "seed {seed}, {on:?}, {how:?}\n{src}"
                    );
                    assert_eq!(ran.left, 0, "seed {seed}, {on:?}, {how:?}\n{src}");
                }
            }
        }
        // The programs do hold themselves, and most of them run to their end.
        assert!(held_itself * 2 > runs, "{held_itself} of {runs}");
        assert!(stopped * 4 < runs, "{stopped} of {runs} stopped");
        assert!(EMPTIED.get() > 10 * runs, "{} emptied", EMPTIED.get());
    });
}
