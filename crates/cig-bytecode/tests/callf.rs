// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! `callf A, B, K`: a call of the function `callees[K]` names, with no
//! function value. The verifier's rules for it, each refused by its name;
//! what it reads and leaves undefined; its table in the module's bytes;
//! and how it disassembles.

use cig_bytecode::{
    disasm::disassemble_module, names_register, parse_module, serialize_module, verify_function,
    verify_module, wide_prefix, FuncKind, Function, Instr, Module, Op, Reader, UpvalDesc,
    UpvalKind, VerifyError,
};

fn ret(r: u8) -> Instr {
    Instr::abc(Op::RET, r, 0, 0)
}

/// A pull named `name` that takes `arity` arguments and returns its
/// first register.
fn pull(name: &str, arity: u16) -> Function {
    let mut f = Function::empty_main();
    f.kind = FuncKind::Pull;
    f.name = name.to_string();
    f.arity = arity;
    f.reg_count = u32::from(arity).max(1);
    f.instrs = vec![ret(0)];
    f
}

/// A top level of six registers that makes `one(R2)` by index and
/// returns what it gives: fn0 the top level, fn1 `one`, fn2 `none`.
fn module() -> Module {
    let mut m = Module::empty("callf.cig");
    m.main.reg_count = 6;
    m.main.children = vec![pull("one", 1), pull("none", 0)];
    m.main.callees = vec![1, 2];
    m.main.instrs = vec![
        Instr::abc(Op::LOADNULL, 2, 0, 0),
        Instr::abc(Op::CALLF, 1, 1, 0), // pc 1: R1 = one(R2)
        ret(1),
    ];
    m
}

/// The refusal of `m`, and that a function read and verified alone, at
/// its first entry, is refused the same way.
fn refused(m: &Module) -> VerifyError {
    let err = verify_module(m).expect_err("the module is refused");
    let r = Reader::open(serialize_module(m)).expect("the bytes read");
    let mut lazily = None;
    for i in 0..r.len() as u32 {
        let f = r.function(i).expect("the function reads");
        let place = r.place(i).expect("a place");
        if let Err(e) = verify_function(&f, place, &|k| r.callee_head(k)) {
            lazily = Some(e);
            break;
        }
    }
    assert_eq!(lazily.as_ref(), Some(&err), "one function at a time");
    err
}

#[test]
fn a_call_by_index_verifies_and_round_trips() {
    let m = module();
    verify_module(&m).expect("verifies");
    let b = serialize_module(&m);
    assert_eq!(parse_module(&b).expect("parses"), m);
    // One function at a time, with the callees' heads from the directory.
    let r = Reader::open(b).expect("opens");
    for i in 0..r.len() as u32 {
        let f = r.function(i).expect("reads");
        assert_eq!(f.callees, [vec![1, 2], vec![], vec![]][i as usize]);
        verify_function(&f, r.place(i).expect("a place"), &|k| r.callee_head(k))
            .expect("verifies alone");
    }
    assert_eq!(r.callee_head(3), None, "past the last function");
}

#[test]
fn an_index_past_the_table_of_callees_is_refused() {
    let mut m = module();
    m.main.instrs[1] = Instr::abc(Op::CALLF, 1, 1, 2);
    let err = refused(&m);
    assert_eq!(
        err,
        VerifyError::CalleeOutOfRange {
            func: 0,
            pc: 1,
            index: 2,
            max: 2
        }
    );
    assert_eq!(err.rule(), "callee-out-of-range");
    assert_eq!(err.to_string(), "callee-out-of-range at fn0+1");
    // A function with no table has no entry 0.
    let mut m = module();
    m.main.callees.clear();
    assert_eq!(refused(&m).rule(), "callee-out-of-range");
}

#[test]
fn a_callee_the_module_does_not_have_is_refused() {
    let mut m = module();
    m.main.callees[0] = 3;
    let err = refused(&m);
    assert_eq!(
        err,
        VerifyError::CalleeNotInModule {
            func: 0,
            entry: 0,
            callee: 3,
            max: 3
        }
    );
    assert_eq!(err.rule(), "callee-not-in-module");
    assert_eq!(err.to_string(), "callee-not-in-module in fn0");
    // An entry no `callf` names is held to it too, in a function with no
    // `callf` at all as well: whoever reads the table finds functions.
    let mut m = module();
    m.main.callees[1] = u32::MAX;
    assert_eq!(
        refused(&m),
        VerifyError::CalleeNotInModule {
            func: 0,
            entry: 1,
            callee: u32::MAX,
            max: 3
        }
    );
    let mut m = module();
    m.main.children[1].callees = vec![2, 0, 3];
    assert_eq!(
        refused(&m),
        VerifyError::CalleeNotInModule {
            func: 2,
            entry: 2,
            callee: 3,
            max: 3
        }
    );
    m.main.children[1].callees = vec![2, 0, 1];
    verify_module(&m).expect("functions of the module, though none is called");
}

#[test]
fn a_count_that_is_not_the_callees_arity_is_refused() {
    for (b, k) in [(0u8, 0u8), (2, 0), (1, 1)] {
        let mut m = module();
        m.main.instrs = vec![
            Instr::abc(Op::LOADNULL, 2, 0, 0),
            Instr::abc(Op::LOADNULL, 3, 0, 0),
            Instr::abc(Op::CALLF, 1, b, k),
            ret(1),
        ];
        let err = refused(&m);
        let arity = [1u32, 0][k as usize];
        assert_eq!(
            err,
            VerifyError::CalleeArityMismatch {
                func: 0,
                pc: 2,
                callee: u32::from(k) + 1,
                given: u32::from(b),
                arity
            },
            "{b} arguments to entry {k}"
        );
        assert_eq!(err.rule(), "callee-arity-mismatch");
    }
}

#[test]
fn a_callee_with_an_upvalue_is_refused() {
    let mut m = module();
    m.main.children[0].upvalues.push(UpvalDesc {
        kind: UpvalKind::ParentLocal,
        index: 0,
    });
    let err = refused(&m);
    assert_eq!(
        err,
        VerifyError::CalleeHasUpvalues {
            func: 0,
            pc: 1,
            callee: 1,
            upvalues: 1
        }
    );
    assert_eq!(err.rule(), "callee-has-upvalues");
}

#[test]
fn a_callee_that_is_not_a_pull_is_refused() {
    // A lambda, and the top level itself.
    let mut m = module();
    m.main.children[0].kind = FuncKind::Lambda;
    let err = refused(&m);
    assert_eq!(
        err,
        VerifyError::CalleeNotAPull {
            func: 0,
            pc: 1,
            callee: 1
        }
    );
    assert_eq!(err.rule(), "callee-not-a-pull");
    let mut m = module();
    m.main.callees[0] = 0;
    m.main.instrs[1] = Instr::abc(Op::CALLF, 1, 0, 0);
    assert_eq!(
        refused(&m),
        VerifyError::CalleeNotAPull {
            func: 0,
            pc: 1,
            callee: 0
        }
    );
}

#[test]
fn a_window_past_the_frame_is_refused() {
    // Five registers: `R4 = one(R5)` names a register past them.
    let mut m = module();
    m.main.reg_count = 5;
    m.main.instrs = vec![Instr::abc(Op::CALLF, 4, 1, 0), ret(4)];
    let err = refused(&m);
    assert!(
        matches!(err, VerifyError::CallArityTooHigh { pc: 0, .. }),
        "{err:?}"
    );
    // And a result register past them.
    let mut m = module();
    m.main.instrs = vec![Instr::abc(Op::CALLF, 6, 0, 1), ret(0)];
    assert_eq!(refused(&m).rule(), "register-out-of-range");
}

#[test]
fn the_result_register_is_written_and_never_read() {
    // `R1` holds nothing a run may read when the `callf` runs: the call
    // before it left it undefined. A `call` there reads its callee from
    // `R1` and is refused; a `callf` writes `R1` and is not.
    let before = |second: Instr| {
        let mut m = module();
        m.main.instrs = vec![
            Instr::abc(Op::CALLF, 0, 0, 1), // pc 0: R0 = none(), R1 and up undefined
            Instr::abc(Op::LOADNULL, 2, 0, 0),
            second, // pc 2
            ret(1),
        ];
        m
    };
    verify_module(&before(Instr::abc(Op::CALLF, 1, 1, 0))).expect("R1 is only written");
    let err = verify_module(&before(Instr::abc(Op::CALL, 1, 1, 0))).unwrap_err();
    assert_eq!(
        err,
        VerifyError::ReadBeforeWrite {
            func: 0,
            pc: 2,
            reg: 1,
            why: "after-call",
            at: 0
        }
    );
    // An argument is read: one the call before left undefined is refused.
    let mut m = module();
    m.main.instrs = vec![
        Instr::abc(Op::CALLF, 0, 0, 1), // pc 0
        Instr::abc(Op::CALLF, 1, 1, 0), // pc 1: reads R2
        ret(1),
    ];
    assert_eq!(
        verify_module(&m).unwrap_err(),
        VerifyError::ReadBeforeWrite {
            func: 0,
            pc: 1,
            reg: 2,
            why: "after-call",
            at: 0
        }
    );
}

#[test]
fn what_lies_above_the_result_is_undefined_after_it() {
    // The callee's frame starts at `R(A+1)`: a value kept there, or
    // above, and read after the call is refused; the result is not.
    let mut m = module();
    m.main.instrs = vec![
        Instr::abc(Op::LOADNULL, 2, 0, 0),
        Instr::asbx(Op::LOADINT, 4, 7),
        Instr::abc(Op::CALLF, 1, 1, 0), // pc 2
        Instr::abc(Op::MOV, 0, 4, 0),   // pc 3
        ret(0),
    ];
    assert_eq!(
        verify_module(&m).unwrap_err(),
        VerifyError::ReadBeforeWrite {
            func: 0,
            pc: 3,
            reg: 4,
            why: "after-call",
            at: 2
        }
    );
    m.main.instrs[3] = Instr::abc(Op::MOV, 0, 2, 0);
    assert_eq!(
        verify_module(&m).unwrap_err().to_string(),
        "read-before-write at fn0+3: R2 is undefined (after-call at fn0+2)"
    );
    m.main.instrs[3] = Instr::abc(Op::MOV, 0, 1, 0);
    verify_module(&m).expect("the result is defined");
    // Below the result nothing changes.
    m.main.instrs = vec![
        Instr::asbx(Op::LOADINT, 0, 7),
        Instr::abc(Op::LOADNULL, 2, 0, 0),
        Instr::abc(Op::CALLF, 1, 1, 0),
        ret(0),
    ];
    verify_module(&m).expect("R0 is below the window");
}

#[test]
fn the_registers_it_names_are_its_result_and_its_arguments() {
    for wide in [false, true] {
        let mut code = Vec::new();
        if wide {
            code.push(wide_prefix(0, 0));
        }
        code.push(Instr::abc(Op::CALLF, 3, 2, 9));
        let (_, table) = cig_bytecode::decode_table(&code).expect("decodes");
        let d = table[0].expect("an instruction");
        for r in 0..16 {
            assert_eq!(
                names_register(&d, &[], |x| x == r),
                (3..=5).contains(&r),
                "R{r}, wide {wide}"
            );
        }
    }
}

#[test]
fn a_wide_callf_names_an_entry_past_a_byte() {
    let mut m = module();
    m.main.callees = vec![2; 300];
    m.main.callees.push(1);
    m.main.instrs = vec![
        Instr::abc(Op::LOADNULL, 2, 0, 0),
        // K = 300: the high byte of `C` is the prefix's.
        wide_prefix(0, 1 << 8),
        Instr::abc(Op::CALLF, 1, 1, (300u32 & 0xFF) as u8),
        ret(1),
    ];
    verify_module(&m).expect("entry 300 is `one`");
    assert_eq!(parse_module(&serialize_module(&m)).expect("parses"), m);
    let text = disassemble_module(&m);
    assert!(
        text.contains("0001 w callf     R1, n=1, C300 (fn 1 one)"),
        "{text}"
    );
    m.main.callees.pop();
    assert_eq!(refused(&m).rule(), "callee-out-of-range");
}

#[test]
fn the_disassembly_names_the_callee_and_its_index() {
    let mut m = module();
    m.main.instrs = vec![
        Instr::abc(Op::LOADNULL, 2, 0, 0),
        Instr::abc(Op::CALLF, 1, 1, 0),
        Instr::abc(Op::CALLF, 3, 0, 1),
        ret(1),
    ];
    let text = disassemble_module(&m);
    assert!(
        text.contains("main, 0 consts, 2 callees, 0 lists, 2 children"),
        "{text}"
    );
    assert!(
        text.contains("0001   callf     R1, n=1, C0 (fn 1 one)"),
        "{text}"
    );
    assert!(
        text.contains("0002   callf     R3, n=0, C1 (fn 2 none)"),
        "{text}"
    );
    // What does not verify still prints.
    m.main.callees = vec![9];
    let text = disassemble_module(&m);
    assert!(text.contains("C0 (fn 9 <not in the module>)"), "{text}");
    assert!(text.contains("C1 <out of range>"), "{text}");
}
