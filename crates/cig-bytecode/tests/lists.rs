// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! A function's table of operand lists and the five instructions that
//! name an entry of it (`callm.l`, `callb.l`, `interp.l`, `listof`,
//! `mapof`): the table in the module's bytes, each rule of the verifier
//! refused by its name, what the instructions read and write, and how
//! they disassemble.

use cig_bytecode::{
    decode_table, disasm::disassemble_module, names_register, parse_module, registers_read,
    registers_written, serialize_module, verify_function, verify_module, wide_prefix, Constant,
    FuncKind, Function, Instr, Module, Op, Operand, ParseError, Reader, VerifyError, LIST_MOST,
};
use Operand::{Const, Reg};

fn ret(r: u8) -> Instr {
    Instr::abc(Op::RET, r, 0, 0)
}

/// A top level of eight registers with one of each list form, and a pull
/// beside it with a table of its own.
///
/// Constants: K0 `"len"`, K1 `"k"`, K2 int 7, K3 `"w"`, K4 `"k"` again.
/// Lists: L0 `[R1]`, L1 `[R1, K2]`, L2 `[K1, R2, K3, K2]`, L3 `[K0, R1,
/// R2]`.
fn module() -> Module {
    let mut m = Module::empty("lists.cig");
    let f = &mut m.main;
    f.reg_count = 8;
    f.constants = vec![
        Constant::Str("len".to_string()),
        Constant::Str("k".to_string()),
        Constant::Int(7),
        Constant::Str("w".to_string()),
        Constant::Str("k".to_string()),
    ];
    f.lists = vec![
        vec![Reg(1)],
        vec![Reg(1), Const(2)],
        vec![Const(1), Reg(2), Const(3), Const(2)],
        vec![Const(0), Reg(1), Reg(2)],
    ];
    f.instrs = vec![
        Instr::abc(Op::LOADNULL, 1, 0, 0),
        Instr::abc(Op::LOADNULL, 2, 0, 0),
        Instr::abc(Op::CALLM_L, 3, 0, 0),  // pc 2: R3 = R1.len()
        Instr::abc(Op::CALLB_L, 4, 0, 1),  // pc 3: R4 = builtin 0 (R1, 7)
        Instr::abc(Op::INTERP_L, 5, 3, 0), // pc 4: R5 = "len{R1}{R2}"
        Instr::abc(Op::LISTOF, 6, 1, 0),   // pc 5: R6 = [R1, 7]
        Instr::abc(Op::MAPOF, 7, 2, 0),    // pc 6: R7 = {k: R2, w: 7}
        ret(7),
    ];
    let mut p = Function::empty_main();
    p.kind = FuncKind::Pull;
    p.name = "p".to_string();
    p.reg_count = 2;
    p.arity = 1;
    p.lists = vec![vec![Reg(0), Reg(0)]];
    p.instrs = vec![Instr::abc(Op::LISTOF, 1, 0, 0), ret(1)];
    f.children = vec![p];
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

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

fn set_u32(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

fn rehash(b: &mut [u8]) {
    let h = blake3::hash(&b[40..]);
    b[8..40].copy_from_slice(h.as_bytes());
}

/// Where directory entry `i` starts: 92 bytes an entry.
fn entry(i: usize) -> usize {
    72 + 92 * i
}

/// Where the top level's `list ends` table starts: after its code,
/// constant values, handlers, region rows, children and callees.
fn list_ends_of_main(b: &[u8]) -> usize {
    let e = entry(0);
    let n = |at: usize| u32_at(b, e + at) as usize;
    n(20) + 4 * n(28) + 8 * n(32) + 20 * n(36) + 12 * n(40) + 4 * n(52) + 4 * n(80)
}

/// `edit` applied to the module's bytes: refused by the hash as it is,
/// then, with the hash made again, what the parser says.
fn damaged(edit: impl Fn(&mut Vec<u8>)) -> Result<Module, ParseError> {
    let good = serialize_module(&module());
    let mut b = good.clone();
    edit(&mut b);
    assert_ne!(b, good, "the edit changed nothing");
    assert_eq!(parse_module(&b).unwrap_err(), ParseError::BadIntegrity);
    rehash(&mut b);
    parse_module(&b)
}

#[test]
fn the_list_forms_verify_and_round_trip() {
    let m = module();
    verify_module(&m).expect("verifies");
    let b = serialize_module(&m);
    assert_eq!(parse_module(&b).expect("parses"), m);
    // One function at a time: each has its own table.
    let r = Reader::open(b).expect("opens");
    for i in 0..r.len() as u32 {
        let f = r.function(i).expect("reads");
        let want = [&m.main.lists, &m.main.children[0].lists][i as usize];
        assert_eq!(&f.lists, want, "fn{i}");
        verify_function(&f, r.place(i).expect("a place"), &|k| r.callee_head(k))
            .expect("verifies alone");
    }
}

#[test]
fn the_table_lies_after_the_callees_as_two_tables() {
    let b = serialize_module(&module());
    let e = entry(0);
    // The counts are the entry's last two fields: lists, then operands.
    assert_eq!(u32_at(&b, e + 84), 4, "lists");
    assert_eq!(u32_at(&b, e + 88), 10, "operands");
    assert_eq!(u32_at(&b, entry(1) + 84), 1);
    assert_eq!(u32_at(&b, entry(1) + 88), 2);
    // Each list's end among the operands, then every operand: the index,
    // and the top bit for a constant.
    let ends = list_ends_of_main(&b);
    let got: Vec<u32> = (0..4).map(|k| u32_at(&b, ends + 4 * k)).collect();
    assert_eq!(got, [1, 3, 7, 10]);
    let operands = ends + 4 * 4;
    let got: Vec<u32> = (0..10).map(|k| u32_at(&b, operands + 4 * k)).collect();
    let k = |i: u32| i | 1 << 31;
    assert_eq!(got, [1, 1, k(2), k(1), 2, k(3), k(2), k(0), 1, 2]);
    // The body's length counts both tables: 4 bytes an end, 4 an operand.
    let with = u32_at(&b, e + 24);
    let mut m = module();
    m.main.lists.pop();
    m.main.instrs[4] = Instr::abc(Op::INTERP_L, 5, 0, 0);
    let without = u32_at(&serialize_module(&m), e + 24);
    assert_eq!(with - without, 4 + 4 * 3);
}

#[test]
fn an_operand_has_one_encoding() {
    assert_eq!(Reg(7).to_wire(), 7);
    assert_eq!(Const(7).to_wire(), 7 | 1 << 31);
    assert_eq!(Operand::from_wire(0xFFFF), Some(Reg(0xFFFF)));
    assert_eq!(Operand::from_wire(0x8000_FFFF), Some(Const(0xFFFF)));
    for bit in 16..31 {
        assert_eq!(Operand::from_wire(1 << bit), None, "bit {bit}");
        assert_eq!(Operand::from_wire(1 << bit | 1 << 31), None, "bit {bit}");
    }
    assert_eq!(Reg(3).reg(), Some(3));
    assert_eq!(Const(3).reg(), None);
}

#[test]
fn damaged_tables_are_refused_by_the_parser() {
    let good = serialize_module(&module());
    let e = entry(0);
    let ends = list_ends_of_main(&good);
    let operands = ends + 4 * 4;
    // An operand's word with a bit that names nothing.
    let err = damaged(|b| b[operands + 2] = 1).unwrap_err();
    assert_eq!(
        err,
        ParseError::BadTag {
            at: "list operand",
            value: 1 | 1 << 16
        }
    );
    // A list that ends before the one before it does.
    let err = damaged(|b| set_u32(b, ends + 4, 0)).unwrap_err();
    assert_eq!(
        err,
        ParseError::BadIndex {
            at: "list end",
            index: 0,
            len: 10
        }
    );
    // A list that ends past the operands.
    let err = damaged(|b| set_u32(b, ends + 12, 11)).unwrap_err();
    assert_eq!(
        err,
        ParseError::BadIndex {
            at: "list end",
            index: 11,
            len: 10
        }
    );
    // Operands after the last list's end.
    let err = damaged(|b| set_u32(b, ends + 12, 9)).unwrap_err();
    assert_eq!(
        err,
        ParseError::BadOffset {
            at: "list operand count",
            function: 0,
            found: 10,
            expected: 9
        }
    );
    // Either count is one of those the body's length is made of.
    for at in [84, 88] {
        let more = u32_at(&good, e + at) + 1;
        let err = damaged(|b| set_u32(b, e + at, more)).unwrap_err();
        assert!(
            matches!(
                err,
                ParseError::BadOffset {
                    at: "body length",
                    function: 0,
                    ..
                }
            ),
            "the count at {at}: {err:?}"
        );
        let err = damaged(|b| set_u32(b, e + at, u32::MAX)).unwrap_err();
        assert!(
            matches!(err, ParseError::BadOffset { .. }),
            "the count at {at}: {err:?}"
        );
    }
    // An end moved inside the operands reads: two other lists, which the
    // verifier takes as it finds them.
    let m = damaged(|b| set_u32(b, ends, 2)).expect("reads");
    assert_eq!(m.main.lists[0], [Reg(1), Reg(1)]);
    assert_eq!(m.main.lists[1], [Const(2)]);
}

/// One row of the refusals: what is done to the module, the rule's name,
/// and the refusal as it is worded.
type Row = (&'static str, fn(&mut Module), &'static str, &'static str);

#[test]
fn each_rule_is_refused_by_its_name() {
    let rows: [Row; 19] = [
        (
            "callm.l names a list past the table",
            |m| m.main.instrs[2] = Instr::abc(Op::CALLM_L, 3, 0, 4),
            "list-out-of-range",
            "list-out-of-range at fn0+2",
        ),
        (
            "callb.l names a list past the table",
            |m| m.main.instrs[3] = Instr::abc(Op::CALLB_L, 4, 0, 9),
            "list-out-of-range",
            "list-out-of-range at fn0+3",
        ),
        (
            "interp.l names a list past the table",
            |m| m.main.instrs[4] = Instr::abc(Op::INTERP_L, 5, 4, 0),
            "list-out-of-range",
            "list-out-of-range at fn0+4",
        ),
        (
            "listof names a list past the table",
            |m| m.main.instrs[5] = Instr::abc(Op::LISTOF, 6, 200, 0),
            "list-out-of-range",
            "list-out-of-range at fn0+5",
        ),
        (
            "mapof names a list past the table",
            |m| m.main.instrs[6] = Instr::abc(Op::MAPOF, 7, 4, 0),
            "list-out-of-range",
            "list-out-of-range at fn0+6",
        ),
        (
            "a function with no table has no list 0",
            |m| m.main.children[0].lists.clear(),
            "list-out-of-range",
            "list-out-of-range at fn1+0",
        ),
        (
            "a list of no operand",
            |m| m.main.lists[0].clear(),
            "list-bad-length",
            "list-bad-length in fn0",
        ),
        (
            "a list of one operand more than the most",
            |m| m.main.lists[1] = vec![Reg(1); LIST_MOST + 1],
            "list-bad-length",
            "list-bad-length in fn0",
        ),
        (
            "an empty list no instruction names",
            |m| m.main.children[0].lists.push(Vec::new()),
            "list-bad-length",
            "list-bad-length in fn1",
        ),
        (
            "a register past the frame",
            |m| m.main.lists[3][2] = Reg(8),
            "list-register-out-of-range",
            "list-register-out-of-range in fn0",
        ),
        (
            "a register past the frame in a list no instruction names",
            |m| m.main.children[0].lists.push(vec![Reg(0), Reg(2)]),
            "list-register-out-of-range",
            "list-register-out-of-range in fn1",
        ),
        (
            "a constant past the pool",
            |m| m.main.lists[1][1] = Const(5),
            "list-const-out-of-range",
            "list-const-out-of-range in fn0",
        ),
        (
            "a constant in a function with no pool",
            |m| m.main.children[0].lists[0][1] = Const(0),
            "list-const-out-of-range",
            "list-const-out-of-range in fn1",
        ),
        (
            "mapof of a key with no value",
            |m| m.main.instrs[6] = Instr::abc(Op::MAPOF, 7, 3, 0),
            "mapof-keys",
            "mapof-keys at fn0+6",
        ),
        (
            "mapof of a key in a register",
            |m| m.main.lists[2][0] = Reg(1),
            "mapof-keys",
            "mapof-keys at fn0+6",
        ),
        (
            "mapof of a key that is no string",
            |m| m.main.lists[2][2] = Const(2),
            "mapof-keys",
            "mapof-keys at fn0+6",
        ),
        (
            "mapof of one key twice, by two constants of one text",
            |m| m.main.lists[2][2] = Const(4),
            "mapof-keys",
            "mapof-keys at fn0+6",
        ),
        (
            "callm.l of a name that is no string",
            |m| m.main.instrs[2] = Instr::abc(Op::CALLM_L, 3, 2, 0),
            "const-not-string",
            "const-not-string at fn0+2",
        ),
        (
            "a result register past the frame",
            |m| m.main.instrs[5] = Instr::abc(Op::LISTOF, 8, 1, 0),
            "register-out-of-range",
            "register-out-of-range at fn0+5",
        ),
    ];
    verify_module(&module()).expect("the control: nothing done, nothing refused");
    for (what, edit, rule, text) in rows {
        let mut m = module();
        edit(&mut m);
        let err = refused(&m);
        assert_eq!(err.rule(), rule, "{what}: {err:?}");
        assert_eq!(err.to_string(), text, "{what}");
    }
}

#[test]
fn a_refusal_carries_what_it_found() {
    let mut m = module();
    m.main.instrs[4] = Instr::abc(Op::INTERP_L, 5, 4, 0);
    assert_eq!(
        refused(&m),
        VerifyError::ListOutOfRange {
            func: 0,
            pc: 4,
            index: 4,
            max: 4
        }
    );
    let mut m = module();
    m.main.lists[1] = vec![Reg(1); LIST_MOST + 1];
    assert_eq!(
        refused(&m),
        VerifyError::ListBadLength {
            func: 0,
            list: 1,
            len: 65,
            max: 64
        }
    );
    let mut m = module();
    m.main.lists[3][2] = Reg(8);
    assert_eq!(
        refused(&m),
        VerifyError::ListRegisterOutOfRange {
            func: 0,
            list: 3,
            operand: 2,
            reg: 8,
            max: 8
        }
    );
    let mut m = module();
    m.main.lists[1][1] = Const(5);
    assert_eq!(
        refused(&m),
        VerifyError::ListConstOutOfRange {
            func: 0,
            list: 1,
            operand: 1,
            index: 5,
            max: 5
        }
    );
    let why = |edit: fn(&mut Module)| {
        let mut m = module();
        edit(&mut m);
        match refused(&m) {
            VerifyError::MapofKeys {
                func: 0,
                pc: 6,
                why,
                ..
            } => why,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(
        why(|m| m.main.instrs[6] = Instr::abc(Op::MAPOF, 7, 3, 0)),
        "odd-length"
    );
    assert_eq!(why(|m| m.main.lists[2][0] = Reg(1)), "key-not-a-constant");
    assert_eq!(why(|m| m.main.lists[2][2] = Const(2)), "key-not-a-string");
    assert_eq!(why(|m| m.main.lists[2][2] = Const(1)), "key-twice");
    assert_eq!(why(|m| m.main.lists[2][2] = Const(4)), "key-twice");
}

#[test]
fn a_list_holds_sixty_four_operands_and_no_more() {
    let mut m = module();
    m.main.lists[1] = (0..LIST_MOST)
        .map(|i| if i % 2 == 0 { Reg(1) } else { Const(2) })
        .collect();
    verify_module(&m).expect("sixty-four");
    assert_eq!(parse_module(&serialize_module(&m)).expect("parses"), m);
    m.main.lists[1].push(Reg(1));
    assert_eq!(refused(&m).rule(), "list-bad-length");
    // A map of thirty-two keys is a list of sixty-four.
    let mut m = module();
    m.main.constants = (0..32).map(|i| Constant::Str(format!("k{i}"))).collect();
    m.main.lists = vec![(0..32).flat_map(|i| [Const(i), Reg(1)]).collect()];
    m.main.instrs = vec![
        Instr::abc(Op::LOADNULL, 1, 0, 0),
        Instr::abc(Op::MAPOF, 7, 0, 0),
        ret(7),
    ];
    verify_module(&m).expect("thirty-two keys");
}

#[test]
fn a_register_of_a_list_is_read_and_the_result_only_written() {
    // After the `call`, `R1` and up hold nothing a run may read. A list
    // form that names `R2` in its list reads it, and is refused; one that
    // writes `R2` and reads only `R0` is not.
    let after_a_call = |list: Vec<Operand>, form: Instr| {
        let mut m = Module::empty("reads.cig");
        m.main.reg_count = 4;
        m.main.constants = vec![Constant::Str("k".to_string())];
        m.main.lists = vec![list];
        m.main.instrs = vec![
            Instr::abc(Op::LOADNULL, 0, 0, 0),
            Instr::abc(Op::CALL, 0, 0, 0), // pc 1: R0 the result, R1 and up undefined
            form,                          // pc 2
            ret(0),
        ];
        m
    };
    let forms = [
        (Op::CALLM_L, 0u8, 0u8, vec![Reg(0), Reg(2)]),
        (Op::CALLB_L, 0, 0, vec![Reg(0), Reg(2)]),
        (Op::INTERP_L, 0, 0, vec![Reg(0), Reg(2)]),
        (Op::LISTOF, 0, 0, vec![Reg(0), Reg(2)]),
        (Op::MAPOF, 0, 0, vec![Const(0), Reg(2)]),
    ];
    for (op, b, c, list) in forms {
        let err = verify_module(&after_a_call(list, Instr::abc(op, 3, b, c))).unwrap_err();
        assert_eq!(
            err,
            VerifyError::ReadBeforeWrite {
                func: 0,
                pc: 2,
                reg: 2,
                why: "after-call",
                at: 1
            },
            "{op}"
        );
        assert_eq!(
            err.to_string(),
            "read-before-write at fn0+2: R2 is undefined (after-call at fn0+1)"
        );
        let good = match op {
            Op::MAPOF => vec![Const(0), Reg(0)],
            _ => vec![Reg(0)],
        };
        // `R2` is where the result goes: written, never read.
        verify_module(&after_a_call(good, Instr::abc(op, 2, b, c)))
            .unwrap_or_else(|e| panic!("{op}: {e}"));
    }
    // The result may go to an operand's own register.
    let mut m = module();
    m.main.instrs[5] = Instr::abc(Op::LISTOF, 1, 1, 0);
    verify_module(&m).expect("R1 = [R1, 7]");
    // What a list form writes is defined after it.
    let mut m = after_a_call(vec![Reg(0)], Instr::abc(Op::LISTOF, 2, 0, 0));
    m.main.instrs[3] = ret(2);
    verify_module(&m).expect("R2 was written");
}

#[test]
fn the_registers_a_list_form_names_reads_and_writes() {
    let m = module();
    let f = &m.main;
    let (_, table) = decode_table(&f.instrs).expect("decodes");
    let (mut read, mut written) = (Vec::new(), Vec::new());
    // pc, the registers read in the list's order, the register written.
    let rows: [(usize, &[u32], u32); 5] = [
        (2, &[1], 3),
        (3, &[1], 4),
        (4, &[1, 2], 5),
        (5, &[1], 6),
        (6, &[2], 7),
    ];
    for (pc, reads, a) in rows {
        let d = table[pc].expect("an instruction");
        assert!(d.op.is_list_form(), "{}", d.op);
        registers_read(&d, f, &mut read);
        assert_eq!(read, reads, "{} reads", d.op);
        registers_written(&d, &mut written);
        assert_eq!(written, [a], "{} writes", d.op);
        for r in 0..16 {
            assert_eq!(
                names_register(&d, &f.lists, |x| x == r),
                r == a || reads.contains(&r),
                "{} and R{r}",
                d.op
            );
            // Without the function's table only `R(A)` is seen.
            assert_eq!(names_register(&d, &[], |x| x == r), r == a);
        }
    }
    // Every other instruction names what it named, whatever the table.
    let d = table[0].expect("an instruction");
    assert!(!d.op.is_list_form());
    assert_eq!(d.list(), None);
    assert!(names_register(&d, &f.lists, |x| x == 1));
    assert!(!names_register(&d, &f.lists, |x| x == 2));
    registers_written(&d, &mut written);
    assert_eq!(written, [1]);
    // A `call` writes its row, a loop what it steps.
    let code = [
        Instr::abc(Op::CALL, 2, 1, 1),
        Instr::asbx(Op::FORLOOP, 4, -1),
        Instr::asbx(Op::ITERNEXT, 4, 0),
        Instr::abc(Op::CALLF, 3, 2, 0),
        ret(0),
    ];
    let (_, table) = decode_table(&code).expect("decodes");
    let wrote = |pc: usize| {
        let mut out = Vec::new();
        registers_written(&table[pc].expect("an instruction"), &mut out);
        out
    };
    assert_eq!(wrote(0), [2, 3]);
    assert_eq!(wrote(1), [4, 7]);
    assert_eq!(wrote(2), [6, 7]);
    assert_eq!(wrote(3), [3]);
    assert_eq!(wrote(4), [] as [u32; 0]);
}

#[test]
fn a_wide_list_form_names_a_list_past_a_byte() {
    let mut m = module();
    m.main.lists = vec![vec![Reg(2)]; 300];
    m.main.lists.push(vec![Reg(1), Const(2)]);
    m.main.instrs = vec![
        Instr::abc(Op::LOADNULL, 1, 0, 0),
        Instr::abc(Op::LOADNULL, 2, 0, 0),
        // L = 300 in `B`: its high byte is the low byte of the prefix's Bx.
        wide_prefix(0, 1),
        Instr::abc(Op::LISTOF, 6, (300u32 & 0xFF) as u8, 0),
        // L = 300 in `C`: its high byte is the high byte of the prefix's Bx.
        wide_prefix(0, 1 << 8),
        Instr::abc(Op::CALLB_L, 4, 0, (300u32 & 0xFF) as u8),
        ret(6),
    ];
    verify_module(&m).expect("list 300");
    assert_eq!(parse_module(&serialize_module(&m)).expect("parses"), m);
    let text = disassemble_module(&m);
    assert!(
        text.contains("0002 w listof    R6, L300 [R1, K2 (int 7)]"),
        "{text}"
    );
    assert!(
        text.contains("0004 w callb.l   R4, B0, L300 [R1, K2 (int 7)]"),
        "{text}"
    );
    let (_, table) = decode_table(&m.main.instrs).expect("decodes");
    let d = table[2].expect("an instruction");
    assert_eq!(d.list(), Some(300));
    assert!(names_register(&d, &m.main.lists, |x| x == 1));
    assert!(!names_register(&d, &m.main.lists, |x| x == 2));
    m.main.lists.pop();
    assert_eq!(refused(&m).rule(), "list-out-of-range");
}

#[test]
fn the_disassembly_shows_each_operand_where_it_lies() {
    let m = module();
    let text = disassemble_module(&m);
    for line in [
        "fn 0 <anonymous> (0 args, 8 regs, main, 5 consts, 0 callees, 4 lists, 1 children,",
        "0002   callm.l   R3, K0 (\"len\"), L0 [R1]",
        "0003   callb.l   R4, B0, L1 [R1, K2 (int 7)]",
        "0004   interp.l  R5, L3 [K0 (\"len\"), R1, R2]",
        "0005   listof    R6, L1 [R1, K2 (int 7)]",
        "0006   mapof     R7, L2 [K1 (\"k\"), R2, K3 (\"w\"), K2 (int 7)]",
        "fn 1 p (1 args, 2 regs, pull, 0 consts, 0 callees, 1 lists, 0 children,",
        "0000   listof    R1, L0 [R0, R0]",
    ] {
        assert!(text.contains(line), "{line}\n{text}");
    }
    // What does not verify still prints.
    let mut m = module();
    m.main.lists.truncate(1);
    m.main.lists[0] = vec![Const(9)];
    let text = disassemble_module(&m);
    assert!(text.contains("L0 [K9 <out of range>]"), "{text}");
    assert!(text.contains("listof    R6, L1 <out of range>"), "{text}");
}
