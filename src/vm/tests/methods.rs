// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! `m.f(x)` where `m` is a map with a function under that name: a call as any
//! other is, with a frame on the machine it is made on. Every script here runs
//! as every comparison of these tests does, on the tree-walker and on the VM,
//! bare and beside bodies in each style. What a run prints says nothing of how
//! the call was made, so that is counted.

use super::super::native;
use super::*;

/// What `src` prints on the VM with no body, and how many of its methods were
/// called with a frame.
fn methods(src: &str) -> (String, u64) {
    let before = QUICK_METHODS.get();
    let buf = Buf::default();
    let mut i = interp();
    i.out = Box::new(buf.clone());
    let end = run_script(&mut i, &script_program(src));
    assert!(end.is_ok(), "{src}: {:?}", end.err().map(|e| e.message));
    (buf.text(), QUICK_METHODS.get() - before)
}

/// The script agrees with the tree-walker, with no budget and with each that
/// ends it part of the way, and prints this.
fn prints(src: &str, what: &str) {
    assert_eq!(script_agrees_under_bodies(src, 0), what, "{src}");
    for budget in 1..60 {
        script_agrees_under_bodies(src, budget);
    }
}

/// With arguments, which lie in a row behind the receiver, and with none, where
/// the receiver is wherever it was. The first call of a function is one of them,
/// though it finds the function not loaded yet: what the outermost method of a
/// script calls would run on another machine otherwise, to the script's end.
#[test]
fn a_function_in_a_maps_field_is_called_with_a_frame() {
    let src = "pull add(self, x) {\n  self.n = self.n + x\n  snuff self.n\n}\npull get() { snuff 5 }\nstick o = {n: 0, add: add, get: get}\nroll t = 0\nfor i in 0..10 {\n  t = t + o.add(o, i) * o.get()\n}\nexhale t, o.n\n";
    prints(src, "825 45\n");
    assert_eq!(methods(src), ("825 45\n".to_string(), 20));
}

/// The call is in the middle of others' registers: what lies around it is what
/// it was, whichever register the result belongs in.
#[test]
fn a_methods_result_goes_to_its_own_register_and_no_other() {
    let src = "pull pair(a, b) { snuff [a, b] }\npull zero() { snuff 0 }\npull work(o, x) {\n  stick a = x + 1\n  stick b = o.zero()\n  stick c = o.pair(a, o.pair(b, o.zero()))\n  stick d = x + 2\n  snuff [a, b, c, d, o.zero(), x]\n}\nstick o = {pair: pair, zero: zero}\nfor i in 0..3 { exhale work(o, i) }\n";
    let each = |i: i64| format!("[{}, 0, [{}, [0, 0]], {}, 0, {i}]\n", i + 1, i + 1, i + 2);
    let want: String = (0..3).map(each).collect();
    prints(src, &want);
    assert_eq!(methods(src).1, 15);
}

/// A map keeps its function for as long as the call runs, whoever else lets go
/// of the map or puts another function there.
#[test]
fn a_method_may_outlive_its_map_and_its_place_in_it() {
    // The receiver is held by its register alone.
    let gone = "pull make(k) {\n  pull get(x) { snuff x + k }\n  snuff {get: get}\n}\nroll t = 0\nfor i in 0..5 { t = t + make(i).get(100) }\nexhale t\n";
    prints(gone, "510\n");
    // It takes its own place away.
    let other = "pull late(self) { snuff \"late\" }\npull once(self) {\n  self.f = late\n  snuff \"once\"\n}\nfor i in 0..3 {\n  stick o = {f: once}\n  exhale o.f(o), o.f(o)\n}\n";
    prints(other, "once late\nonce late\nonce late\n");
}

/// The registers of a method are none of its caller's, whatever lies above the
/// call there: the runtime's own methods have no registers, and the lowering puts
/// the operands of a method below others that are read later.
#[test]
fn a_method_writes_no_register_of_its_caller() {
    let src = "pull go(k) {\n  stick o = {puts: pack(x) {\n    stick a = [x]\n    stick b = a\n    stick c = b\n    snuff c.len()\n  }, looks: pack(n) => n + 1}\n  o.puts(k)\n  stick p = o.looks(1)\n  o.puts([k, o.puts(k)])\n  snuff [p, o.looks(k), k]\n}\nfor i in 0..4 { exhale go(i) }\n";
    let each = |i: i64| format!("[2, {}, {i}]\n", i + 1);
    let want: String = (0..4).map(each).collect();
    prints(src, &want);
    // Every call, and `puts` is called again in every turn.
    assert_eq!(methods(src).1, 4 * 5);
}

/// Under a body that hands the interpreter what follows a method is made with a
/// frame as well, on the machine of that body.
#[test]
fn a_method_under_a_body_is_no_run_of_its_own() {
    let src = "pull add(x) { snuff x + 1 }\npull work(o, n) {\n  roll t = n\n  for i in 0..5 { t = o.add(t) }\n  snuff t\n}\nstick o = {add: add}\nexhale work(o, 1), work(o, 2)\n";
    let style = styles().next().expect("the whole function");
    let p = script_program(src);
    super::super::stack_starts_here(2 << 20);
    p.attach_test_bodies_for_every_pc();
    let buf = Buf::default();
    let mut i = interp();
    i.out = Box::new(buf.clone());
    let before = (QUICK_METHODS.get(), native::ENTERED.get());
    let end = in_style(style, || run_script(&mut i, &p));
    assert!(end.is_ok(), "{:?}", end.err().map(|e| e.message));
    assert_eq!(buf.text(), "6 7\n");
    assert!(native::ENTERED.get() > before.1);
    assert_eq!(QUICK_METHODS.get() - before.0, 10);
}

/// The operands of a method are where they were after it, as beside one of the
/// runtime's own. The verifier lets the bytecode read them again.
#[test]
fn a_methods_arguments_stay_where_they_are() {
    let int = |r: u8, n: i16| Instr::asbx(Op::LOADINT, r, n);
    let mut f = main_fn(
        4,
        vec![
            abc(Op::NEWMAP, 0, 1, 0),
            Instr::abx(Op::LOADK, 2, 0),
            Instr::abx(Op::CLOSURE, 3, 0),
            abc(Op::INSERTMAP, 0, 2, 3),
            abc(Op::MOV, 1, 0, 0),
            int(2, 5),
            abc(Op::CALLM, 1, 0, 1),
            abc(Op::MOV, 1, 0, 0),
            int(2, 7),
            abc(Op::CALLM, 1, 0, 1),
            abc(Op::NEWLIST, 0, 2, 0),
            abc(Op::APPENDLIST, 0, 1, 0),
            abc(Op::APPENDLIST, 0, 2, 0),
            ret(0),
        ],
    );
    f.constants = vec![Constant::Str("f".into())];
    let mut plus = child_fn("plus", 1, 2, vec![abc(Op::ADDK, 1, 0, 0), ret(1)]);
    plus.constants = vec![Constant::Int(1)];
    f.children = vec![with_rows(plus)];
    let before = QUICK_METHODS.get();
    assert_eq!(ok(&module(f)), "[8, 7]");
    assert!(QUICK_METHODS.get() > before);
}

/// Maps of several shapes at one place, one with another function where the last
/// one had this, one with more names than a shape has,
/// and names that are the runtime's methods of a map as well.
#[test]
fn a_place_that_meets_many_maps_finds_each_ones_function() {
    let src = "pull a(x) { snuff x + 1 }\npull b(x) { snuff x * 2 }\npull ks() { snuff \"mine\" }\nroll many = {}\nfor i in 0..60 { many[\"k${i}\"] = i }\nmany.f = b\nstick all = [{f: a}, {g: a, f: b}, {z: 0, f: b}, {f: b, y: 1}, many, {f: a}]\nfor round in 0..2 {\n  for o in all { exhale o.f(10) }\n}\nfor o in [{keys: ks}, {k: 1}, {keys: ks, k: 1}] { exhale o.keys() }\n";
    let round = "11\n20\n20\n20\n20\n11\n";
    prints(src, &format!("{round}{round}mine\n[\"k\"]\nmine\n"));
}

/// What is no such call is the general path's, with its own words for what is
/// wrong: a builtin in a field, a field that is no function, no field at all, a
/// wrong count of arguments, and a receiver of another kind.
#[test]
fn what_is_no_function_there_is_what_it_was() {
    let src = "pull f(x) { snuff x }\nstick o = {f: f, size: len, n: 3}\nexhale o.f(1), o.f(2)\nexhale o.size([1, 2])\nfor call in 0..5 {\n  try {\n    if call == 0 { o.n(1) }\n    if call == 1 { o.none(1) }\n    if call == 2 { o.f() }\n    if call == 3 { o.f(1, 2) }\n    if call == 4 { [1].f(2) }\n  } ashtray e { exhale e.message, e.line }\n}\n";
    script_agrees_under_bodies(src, 0);
    // The two that are right.
    assert_eq!(methods(src).1, 2);
}

/// An error in a method is offered to the tries in it, and then at the call. One
/// that nobody takes says where it was raised.
#[test]
fn an_error_in_a_method_is_offered_as_one_in_any_call_is() {
    let src = "pull bad(x) { snuff 1 / x }\npull own(self, x) {\n  try { snuff self.bad(x) } ashtray e { snuff e.message }\n}\nstick o = {bad: bad, own: own}\nfor x in [1, 0, 2, 0] {\n  exhale o.own(o, x)\n  try { exhale o.bad(x) } ashtray e { exhale \"at the call:\", e.message, e.line }\n}\n";
    prints(
        src,
        "1\n1\ndivision by zero\nat the call: division by zero 1\n0.5\n0.5\ndivision by zero\nat the call: division by zero 1\n",
    );
    script_agrees_under_bodies(
        "pull bad(x) { snuff 1 / x }\nstick o = {bad: bad}\no.bad(1)\no.bad(0)\n",
        0,
    );
}

/// A recursion through methods stops as deep as any other, with the same error,
/// and the machine's own stack is no part of it: a call that has a frame here
/// takes nothing of it.
#[test]
fn methods_recurse_as_deep_as_calls_do() {
    for (src, at) in [
        ("pull down(self, n) { snuff self.down(self, n + 1) + 1 }\nstick o = {down: down}\nexhale \"in\"\no.down(o, 0)\n", 1),
        ("stick o = {}\no.go = pack() => o.go()\nexhale \"in\"\no.go()\n", 2),
    ] {
        // On a stack that has room for a few nested runs of the VM alone.
        let done = std::thread::Builder::new()
            .stack_size(4 << 20)
            .spawn(move || {
                super::super::stack_starts_here(4 << 20);
                let buf = Buf::default();
                let mut i = interp();
                i.out = Box::new(buf.clone());
                let e = run_script(&mut i, &script_program(src)).err();
                assert_eq!(i.call_depth_for_tests(), 0, "the depth is given back");
                (buf.text(), e.map(|e| (e.code, e.line)))
            })
            .expect("a thread")
            .join()
            .expect("it ended");
        assert_eq!(done, ("in\n".to_string(), Some(("E506", Some(at)))), "{src}");
    }
}

/// Methods that are closures, of callers whose variables closures share: each
/// holds what it captured for as long as it runs.
#[test]
fn a_method_that_is_a_closure_has_its_variables() {
    let src = "pull counter(from) {\n  roll n = from\n  pull up(by) {\n    n = n + by\n    snuff n\n  }\n  pull see() { snuff n }\n  snuff {up: up, see: see}\n}\nstick a = counter(0)\nstick b = counter(100)\nroll t = 0\npull both(x) {\n  t = t + x\n  snuff a.up(x) + b.up(x) + t\n}\nfor i in 0..4 { exhale both(i), a.see(), b.see() }\n";
    prints(src, "100 0 100\n103 1 101\n109 3 103\n118 6 106\n");
}

/// What a script prints to: it looks at a list each time, at how many hold it.
struct Looks(Value, Rc<std::cell::RefCell<Vec<usize>>>);

impl std::io::Write for Looks {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let Value::List(list) = &self.0 else {
            unreachable!("a list");
        };
        self.1.borrow_mut().push(List::strong_count(list));
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// How many hold a list that `go` of `src` is called with, whenever that prints:
/// each of three calls, on the VM with no body, and where the functions `with`
/// have one; on the way a call mostly takes, and on the general one.
fn held_by(src: &str, with: &[usize], mut look: impl FnMut(&str, &[usize])) {
    for style in [None, Some(CALLED[0]), Some(CALLED[2])] {
        for general in [false, true] {
            let p = script_program(src);
            super::super::stack_starts_here(2 << 20);
            if style.is_some() {
                p.attach_test_bodies_to(with);
            }
            let list = Value::list(vec![Value::Int(1)]);
            let seen = Rc::default();
            let mut i = interp();
            i.out = Box::new(Looks(list.clone(), Rc::clone(&seen)));
            let mut runs = || {
                let names = run(&mut i, &p).unwrap_or_else(|e| panic!("{}", e.message));
                let Value::Map(names) = &names else {
                    unreachable!("the names of the top level");
                };
                let go = names.borrow().get("go").cloned().expect("a function");
                for _ in 0..3 {
                    let ran = i.call(&go, vec![list.clone()], Span::default());
                    let went_wrong = ran.err().map(|e| e.message);
                    let said = style.map_or("no body", |style| style.0);
                    assert_eq!(went_wrong, None, "{src}: {said}, general {general}");
                }
            };
            let mut each = || match general {
                true => no_quick(&mut runs),
                false => runs(),
            };
            match style {
                Some(style) => in_style(style, each),
                None => each(),
            }
            let said = style.map_or("no body", |style| style.0);
            let seen = seen.borrow().clone();
            assert!(seen.len() >= 3, "{src}: {said}");
            look(&format!("{src}: {said}, general {general}"), &seen);
        }
    }
}

/// The function's value lies in a register while the call lasts, and no longer:
/// a closure that nobody else has is gone with what it captured.
#[test]
fn a_method_is_let_go_of_when_its_call_is_over() {
    // Neither the map nor the result is there any more where the script prints,
    // and no function had `k` in a register of its own. One has a variable that a
    // closure shares: its return is the driver's.
    for call in ["none()", "one(1)", "shares()"] {
        let src = format!("pull go(k) {{\n  roll o = {{none: pack() {{\n    if false {{ snuff k }}\n    snuff 0\n  }}, shares: pack() {{\n    roll n = 1\n    stick see = pack() => n\n    n = 2\n    if see() > 5 {{ snuff k }}\n    snuff n\n  }}, one: pack(x) {{\n    if x > 5 {{ snuff k }}\n    snuff x\n  }}}}\n  roll r = o.{call}\n  r = null\n  o = null\n  exhale 0\n}}\n");
        // This test, the writer, and the argument of `go`.
        // `none`, `shares` and `one`.
        held_by(&src, &[2, 3, 5], |said, seen| {
            assert!(seen.iter().all(|held| *held == 3), "{said}: {seen:?}");
        });
    }
}

/// What another call left in the registers of a method is gone before the method
/// runs, also where it has not come to write them.
#[test]
fn a_methods_registers_hold_nothing_that_was_there() {
    let src = "pull go(k) {\n  stick o = {puts: pack(x) {\n    stick a = [x]\n    stick b = a\n    stick c = b\n    snuff c.len()\n  }, looks: pack(n) {\n    exhale 0\n    stick a = n + 1\n    stick b = a + 1\n    stick c = b + 1\n    snuff a + b + c\n  }}\n  o.puts(k)\n  o.looks(1)\n}\n";
    held_by(src, &[], |said, seen| {
        assert!(seen.iter().all(|held| *held == 3), "{said}: {seen:?}");
    });
}

/// What a function had is gone soon after it returned, and not only when another one is called
/// there: a sample lets go of it, on a machine with bodies and on one without. (The registers
/// it was in are used again behind that, and to the same depth.)
///
/// The first call leaves three hundred rows, and the loop behind it makes six hundred of its own.
/// Those were nine hundred at a time. (The rows have their last use in a loop. A list whose last
/// use lies behind one is handed over there, and the call would leave nothing.)
#[test]
fn a_sample_lets_go_of_what_a_call_has_left() {
    use super::super::feedback::TestSampling;
    let src = "pull rows(n) {\n  roll all = []\n  for i in 0..n { all.push([i]) }\n  snuff n\n}\npull deep(n, l) {\n  if n > 0 { snuff deep(n - 1, [n]) }\n  snuff rows(300)\n}\nroll sum = deep(40, [])\nroll here = []\nfor i in 0..600 { here.push([i]) }\nsum += here.len()\nhere = null\nsum += deep(40, [])\nexhale sum\n";
    for bodied in [false, true] {
        let p = script_program(src);
        p.has_bodies.set(bodied);
        let buf = Buf::default();
        let mut i = interp();
        i.out = Box::new(buf.clone());
        crate::drops::most_alive();
        let before = crate::drops::alive();
        // Each function is settled, so no sample asks for a recording. That would put the frames
        // on another machine, which takes nothing with it that no frame has.
        let mut plan = TestSampling::every(50, 16);
        let known = ["rows", "deep"].map(|name| func_named(&p, name));
        plan.kept = Some(kept_of(&p, 50, 16, &[0, known[0], known[1]]));
        let (end, plan) = sampled(plan, || run_script(&mut i, &p));
        let most = crate::drops::most_alive() - before;
        assert!(plan.at.len() > 20 && made(&i) == 0);
        assert!(end.is_ok(), "{:?}", end.err().map(|e| e.message));
        assert_eq!(buf.text(), "1200\n");
        assert!((601..660).contains(&most), "{most} with bodies: {bodied}");
    }
}

/// A call that a cell sends to the general path runs on a machine of its own. By then
/// nothing is left of the last call's registers, which lie above its caller's on this one: a
/// function that pushed to a list has it there once more, and nobody would write over that
/// for as long as the next call takes.
#[test]
fn the_last_call_leaves_nothing_while_the_next_runs_on_a_machine_of_its_own() {
    let src = "pull rows(n) {\n  roll all = []\n  for i in 0..n { all.push([i]) }\n  snuff all\n}\npull size(n) { snuff rows(n).len() }\npull twice(o) {\n  roll seen = 0\n  stick sees = pack() { seen += 1 }\n  roll sum = size(100)\n  sees()\n  sum += o.size(100)\n  snuff [sum, seen]\n}\nexhale twice({size: size})\n";
    let p = script_program(src);
    p.has_bodies.set(true);
    let buf = Buf::default();
    let mut i = interp();
    i.out = Box::new(buf.clone());
    crate::drops::most_alive();
    let before = crate::drops::alive();
    let end = cells_general(|| run_script(&mut i, &p));
    let most = crate::drops::most_alive() - before;
    assert!(end.is_ok(), "{:?}", end.err().map(|e| e.message));
    assert_eq!(buf.text(), "[200, 1]\n");
    assert!(
        (101..160).contains(&most),
        "{most}, and a list of a hundred rows is 101"
    );
}

/// A function that doesn't verify is the same error behind a map's field as anywhere: the call finds
/// out, and leaves it to the general path to say.
#[test]
fn a_method_that_does_not_verify_is_refused_at_its_first_call() {
    let mut f = main_fn(
        3,
        vec![
            abc(Op::NEWMAP, 0, 1, 0),
            Instr::abx(Op::LOADK, 1, 0),
            Instr::abx(Op::CLOSURE, 2, 0),
            abc(Op::INSERTMAP, 0, 1, 2),
            abc(Op::CALLM, 0, 0, 1),
            ret(0),
        ],
    );
    f.constants = vec![Constant::Str("f".into())];
    f.children = vec![bad_fn()];
    let before = QUICK_METHODS.get();
    let end = run(&mut interp(), &opened(&module(f)));
    assert_eq!(end.err().map(|e| e.code), Some("E1050"));
    assert_eq!(QUICK_METHODS.get(), before);
}

/// What `src` prints on the VM, from bytecode that is read function by function as each is called for
/// the first time, how many machines it took, and how often the fast loop had no window of registers.
fn machines(src: &str, bodies: bool) -> (String, u64, u64) {
    let p = script_program(src);
    let style = styles().next().expect("the whole function");
    if bodies {
        super::super::stack_starts_here(2 << 20);
        p.attach_test_bodies_for_every_pc();
    }
    let buf = Buf::default();
    let mut i = interp();
    i.out = Box::new(buf.clone());
    let before = (MACHINES.get(), CHECKED_RUNS.get());
    let end = in_style(style, || run_script(&mut i, &p));
    assert!(end.is_ok(), "{src}: {:?}", end.err().map(|e| e.message));
    (
        buf.text(),
        MACHINES.get() - before.0,
        CHECKED_RUNS.get() - before.1,
    )
}

/// **Whoever calls a function for the first time makes the call where any later one is made.** Bytecode
/// that was kept is read function by function. If the first call of one went another way, a script whose
/// last line is `app.run()` would run there from its first line to its last.
///
/// So each kind of call is the only one in its script, and each script takes one machine. (A builtin
/// that calls back may have one more, for all of its calls.)
#[test]
fn a_first_call_is_made_as_every_other() {
    let app = "pull run(self, n) {\n  roll t = 0\n  for i in 0..n { t = t + self.step(self, i) }\n  snuff t\n}\npull step(self, x) { snuff x + self.k }\npull handed(x) { snuff x + 1 }\nstick app = {k: 1, run: run, step: step, handed: handed}\n";
    let calls = [
        ("a method", "exhale app.run(app, 4)\n", "10\n"),
        (
            "a method where a receiver may be null",
            "exhale app?.run(app, 4)\n",
            "10\n",
        ),
        (
            "a method behind a try",
            "try { exhale app.run(app, 4) } ashtray e { exhale e.message }\n",
            "10\n",
        ),
        (
            "a method that a builtin calls",
            "exhale [1, 2, 3].map(app.handed)\n",
            "[2, 3, 4]\n",
        ),
        (
            "a method's method, in the frame of a function",
            "pull main() { snuff app.run(app, 4) }\nexhale main()\n",
            "10\n",
        ),
        ("a function", "exhale run(app, 4)\n", "10\n"),
        (
            "a function by its value",
            "stick f = app.run\nexhale f(app, 4)\n",
            "10\n",
        ),
    ];
    for (what, last, says) in calls {
        for bodies in [false, true] {
            let (said, machines, checked) = machines(&format!("{app}{last}"), bodies);
            let what = format!("{what}, bodies: {bodies}");
            assert_eq!((said.as_str(), checked), (says, 0), "{what}");
            let most = 1 + u64::from(last.contains(".map("));
            assert!(machines <= most, "{what}: {machines} machines");
        }
    }
}

/// A machine that was made for one call has no window of registers at first. If it's still there after
/// some starts of the fast loop, or when a sample is taken, it gets one: what is inside of such a call
/// may be the whole program, as it is where a script's last line is `files.map(work)`.
#[test]
fn a_machine_made_for_one_call_gets_a_window_when_it_stays() {
    let run = |calls: usize| {
        // The function that `map` is handed calls another, so its calls are on a machine, and for a
        // list of one item that machine is made for a single call.
        let src = format!("pull one(x) {{ snuff x + 1 }}\npull work(x) {{\n  roll t = x\n  for i in 0..{calls} {{ t = one(t) }}\n  snuff t\n}}\nexhale [0].map(work)\n");
        let (says, machines, checked) = machines(&src, false);
        assert_eq!(
            (says, machines),
            (format!("[{calls}]\n"), 2),
            "{calls} calls"
        );
        checked
    };
    let few = run(4);
    assert!(few > 4, "a machine for a short call has no window: {few}");
    let many = [run(100), run(10_000)];
    let most = u64::from(WITHOUT_A_WINDOW);
    assert_eq!(many, [most; 2], "and one that stays gets it");
}
