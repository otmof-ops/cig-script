// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! What a run learns of what its count of steps says nothing of: how often builtins call a
//! function that counts no step, and how often the bytecode calls one that is machine code.

use super::super::again::WAYS;
use super::super::feedback::{Samples, TestSampling};
use super::*;

/// A run of `p` that takes a sample each `quantum` steps, with recordings of 16, and reads
/// `kept` as its kept profile: the run, and what it found.
fn sampled_run(
    p: &Rc<Program>,
    quantum: u64,
    kept: Option<Profile>,
) -> (Interp, Option<Profile>, u32) {
    super::super::stack_starts_here(2 << 20);
    let mut i = interp();
    let mut plan = TestSampling::every(quantum, 16);
    plan.kept = kept;
    let ((r, found), plan) = sampled(plan, || {
        let r = run(&mut i, p);
        (r, news(&mut i, p, None))
    });
    r.expect("ran");
    (i, found, plan.reads)
}

/// The function of `p` that counts no step. There is one in each script here.
fn uncounted(p: &Program) -> usize {
    let is_it = |func: &usize| {
        p.ready(*func, Span::default()).expect("it loads");
        p.funcs.get(*func).is_some_and(|proto| proto.uncounted)
    };
    let mut all = (0..p.heads.len()).filter(is_it);
    let func = all.next().expect("a function that counts no step");
    assert_eq!(all.next(), None, "and another");
    func
}

/// Three hundred calls of `f`, a function that counts no step.
fn three_hundred(f: &str) -> String {
    format!("stick xs = 0..300\nstick f = {f}\nexhale xs.map(f).len()\n")
}

/// Each call counts as a step would, whichever way it goes: on the fast loop, on a machine for
/// a function that calls others, and with an error in it that somebody takes. The profile has
/// the number of calls, at the function's first instruction, and what it does.
#[test]
fn a_function_that_counts_no_step_takes_a_sample_each_quantum_of_a_builtins_calls() {
    let others = "pull g(x) { snuff x * 2 }\n";
    let raises = "pull g(x) { try { snuff 10 / (x % 3) } ashtray e { snuff 0 } }\n";
    for (before, f) in [
        ("", "pack(x) => x * 2 + 1"),
        ("", "pack(x) => [x, x + 1]"),
        (others, "pack(x) => g(x) + g(x + 1)"),
        (raises, "pack(x) => g(x)"),
    ] {
        let src = format!("{before}{}", three_hundred(f));
        let p = script_program(&src);
        let func = uncounted(&p);
        let (i, found, reads) = sampled_run(&p, 61, None);
        let table = i.samples.as_deref().expect("the table");
        assert_eq!(table.of(func), 4, "{f}: 300 calls, one sample each 61");
        assert_eq!(table.at(func, 0), 4, "{f}");
        let proto = p.funcs.get(func).expect("it ran");
        let calls = (proto.called_back.get(), proto.since_sampled.get());
        assert_eq!(calls, (300, 300 - 4 * 61), "{f}");
        assert_eq!(reads, 1);
        let found = found.expect("it is warm");
        found.check().expect("a profile the writer takes");
        let index = u32::try_from(func).expect("an index");
        let its = found.functions.iter().find(|f| f.index == index);
        let its = its.expect("a record of it");
        assert_eq!(its.bucket, profile::Bucket::Samples(2), "{f}");
        let calls = profile::Loop { pc: 0, bucket: 8 };
        assert_eq!(its.loops, [calls], "{f}: 256 calls and more");
        assert!(!its.sites.is_empty(), "{f}: it was recorded");
        // The window that it was due may be the one of what it calls.
        assert!(its.settled || f.contains("g(x)"), "{f}");
    }
}

/// The runs of a script whose work is a sort key come to one profile, as those of a loop do:
/// the second settles the function, and the third records nothing and finds nothing new.
#[test]
fn what_a_builtin_calls_settles_as_a_loop_does() {
    let src =
        "stick people = []\nfor i in 0..300 {\n  people.push({city: i % 7, age: i % 31})\n}\n\
               exhale people.sort_by(pack(p) => [p.city, 0 - p.age]).len()\n";
    let again = |kept: Option<Profile>| sampled_run(&script_program(src), 61, kept);
    let (i, found, _) = again(None);
    let first = made(&i);
    assert!(first >= 2, "{first} recordings");
    let kept = kept_after(None, &found.expect("warm functions are new"));
    let (i, found, _) = again(Some(kept.clone()));
    assert_eq!(made(&i), first);
    let settled = kept_after(Some(&kept), &found.expect("newly settled functions"));
    let func = uncounted(&script_program(src)) as u32;
    let its = settled.functions.iter().find(|f| f.index == func);
    assert!(its.is_some_and(|f| f.settled && !f.sites.is_empty()));
    let (i, found, _) = again(Some(settled));
    assert_eq!((made(&i), found), (0, None));
}

/// A recording lasts so many of these calls as it lasts steps, and the rest of a long list is
/// walked the short way.
#[test]
fn a_recording_is_over_after_so_many_calls() {
    let p = script_program("exhale (0..3000).map(pack(x) => x * 2 + 1).len()\n");
    let before = WAYS.with(std::cell::Cell::get);
    let (i, _, _) = sampled_run(&p, 61, None);
    let after = WAYS.with(std::cell::Cell::get);
    let recordings = made(&i);
    assert_eq!(recordings, 1 + (3000u32 / 61 / 4).ilog2());
    let [on_the_loop, _, on_machines] = [0, 1, 2].map(|way| after[way] - before[way]);
    assert_eq!(on_the_loop + on_machines, 3000);
    // The one behind a recording finds it over, on the machine still.
    let recorded = u64::from(recordings) * 16;
    assert!((recorded..=recorded + u64::from(recordings)).contains(&on_machines));
    assert!(!super::super::feedback::live(&i), "none is open");
}

/// What a body does is no sample: the bytecode didn't make the call. Nor is any taken in a run
/// that takes none.
#[test]
fn calls_in_machine_code_and_in_a_run_without_samples_bring_none() {
    let src = three_hundred("pack(x) => ((((x + 1) * 2 - 3) * 2 + 4) * 3 - 5) * 2");
    let p = script_program(&src);
    let func = uncounted(&p);
    p.attach_test_bodies_to(&[func]);
    let (i, found, _) = sampled_run(&p, 61, None);
    assert_eq!(i.samples.as_deref().map_or(0, |t: &Samples| t.of(func)), 0);
    assert_eq!(found, None);
    let p = script_program(&src);
    let mut i = interp();
    run(&mut i, &p).expect("ran");
    assert!(i.samples.is_none());
    let proto = p.funcs.get(uncounted(&p)).expect("it ran");
    assert_eq!(proto.called_back.get(), 0);
}

/// A loop that only calls what is machine code has hardly a sample. How often it did that the
/// profile has at the call, if it's often: of two calls in one function the one.
#[test]
fn a_call_that_goes_into_machine_code_has_its_count_in_the_profile() {
    let src = "pull step(xs, i) {\n  snuff xs[0] + i\n}\n\
               pull twice(xs, i) {\n  stick t = step(xs, i)\n  snuff t + step(xs, t)\n}\n\
               stick xs = [1]\nroll t = 0\n\
               for i in 0..5000 {\n  t += step(xs, i)\n}\n\
               for i in 0..9 {\n  t += step(xs, i)\n}\n\
               for i in 0..5000 {\n  t += twice(xs, i)\n}\nexhale t\n";
    let p = script_program(src);
    let (step, twice) = (func_named(&p, "step"), func_named(&p, "twice"));
    let calls_of = |func: usize| -> Vec<u32> {
        p.ready(func, Span::default()).expect("it loads");
        let code = &p.funcs.get(func).expect("a function").code;
        let calls = code.iter().flatten().filter(|d| d.op == Op::CALLF);
        calls.map(|d| d.pc).collect()
    };
    let (at_the_top, in_twice) = (calls_of(0), calls_of(twice));
    assert_eq!((at_the_top.len(), in_twice.len()), (3, 2));
    p.attach_test_bodies_resuming(&[(step, &[0])]);
    // No sample falls in so few steps.
    let into_bodies = CALLED[0];
    let sampled_run =
        |p: &Rc<Program>, kept| in_style(into_bodies, || sampled_run(p, 1 << 30, kept));
    let (i, found, reads) = sampled_run(&p, None);
    assert!(i.samples.as_deref().is_none_or(|t: &Samples| t.of(0) == 0));
    assert_eq!(reads, 1);
    let found = found.expect("the calls are new");
    found.check().expect("a profile the writer takes");
    let of = |func: usize| {
        let its = found.functions.iter().find(|f| f.index as usize == func);
        its.map(|f| (f.bucket, f.loops.clone()))
    };
    let often = |pc: u32| profile::Loop { pc, bucket: 12 };
    let reached = profile::Bucket::Reached;
    assert_eq!(of(0), Some((reached, vec![often(at_the_top[0])])));
    let both = in_twice.iter().map(|pc| often(*pc)).collect();
    assert_eq!(of(twice), Some((reached, both)));
    assert_eq!(of(step), None, "it has its code");
    // The next run finds the same, and nothing new.
    let kept = kept_after(None, &found);
    let again = script_program(src);
    again.attach_test_bodies_resuming(&[(step, &[0])]);
    assert_eq!(sampled_run(&again, Some(kept)).1, None);
    // And a run without samples counts none of them.
    let p = script_program(src);
    p.attach_test_bodies_resuming(&[(step, &[0])]);
    in_style(into_bodies, || run(&mut interp(), &p)).expect("ran");
    assert!(p.funcs.get(0).expect("it ran").into_code.get().is_none());
    assert!(p.native_worked().is_some_and(|worked| worked.entered == 1));
}
