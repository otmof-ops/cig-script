// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Which loops walk their list itself (decision 0039).
//!
//! `for x in xs` sees each item as it was when the loop began. So `iterprep` copies the list:
//! the loop may write to `xs`, and so may whatever it calls. Where nobody writes to that list
//! before the loop is over, it stays as it is for as long, and is its own copy: the loop holds
//! it, and nothing is copied.
//!
//! [`of_a_loop`] reads from the bytecode what a loop may do to lists, itself and by the
//! functions that it calls by name:
//!
//! - **It writes to none.** It walks the list itself.
//! - **It writes to what certain registers hold.** No instruction puts another list or a map
//!   into one of these while the loop runs, but for lists that were made since, and those are
//!   nobody's yet. So whoever begins the loop looks once whether one of them is the list that it
//!   walks ([`Through`]). `for x in xs { ys.push(x) }` is such a loop, and so is one that calls
//!   `push(heap, x)`, if that function writes to its first parameter alone.
//! - **It writes to a list that nobody can name before it does,** or it runs something that
//!   nobody can look into: a method of a map, a function that is a value, a builtin that calls
//!   back. Such a loop has its copy.
//!
//! **A function that is a value can be known to whoever asks.** `for x in xs { f(x) }` has a copy,
//! since `f` may be anything. A compiler that has the call of that function in place, with the
//! function that it's handed, knows what `f` is there ([`of_a_loop_with`]).
//!
//! And the loop is entered at its beginning and nowhere else. The lowering writes no other, and
//! a module may: whoever came in from the side could have written to the list out there, or have
//! put another one into a register.
//!
//! **The answer is about the bytecode,** so it holds for whoever runs the rest of a loop. The VM
//! may begin one and machine code go on with it, or the other way around: no instruction of it
//! writes to the list that lies in the loop's register. The VM and CigCompile ask here both.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use cig_bytecode::instr::DecodedInstr;
use cig_bytecode::module::{HandlerEntry, RESERVED_U32};
use cig_bytecode::opcode::Op;
use cig_bytecode::{registers_written, Operand};

/// What a loop may do to lists that were there when it began.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Writes {
    /// Nothing.
    Nothing,
    /// It writes to what these registers hold, or calls methods on it, and nothing else. Each is
    /// named once, in their order.
    Only(Vec<Through>),
    /// Nobody can say.
    Anything,
}

/// A register that a loop writes through, or calls a method on. What it held when the loop
/// began it holds as long, or something that was made since: a list that nobody walks, a text or
/// a number.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Through {
    pub register: u32,
    /// The list there is written to. So it may not be the one that is walked.
    pub writes: bool,
    /// A method is called on what lies there. So it may not be a map, which may have a function of
    /// its own under that name.
    pub calls: bool,
}

/// A function's code, as whoever asks has it.
#[derive(Clone, Copy)]
pub struct Code<'a> {
    /// The instruction at each pc, none at the second word of a wide one.
    pub instrs: &'a [Option<DecodedInstr>],
    pub handlers: &'a [HandlerEntry],
}

/// What a program has, as whoever asks has it. A function goes by a number of theirs.
pub trait Program {
    /// The code of a function, if it can be looked into.
    fn code(&self, func: u32) -> Option<Code<'_>>;
    /// The function that the `callf` `d` of `func` calls.
    fn callee(&self, func: u32, d: &DecodedInstr) -> Option<u32>;
    /// The text among `func`'s constants that the method call `d` names.
    fn method(&self, func: u32, d: &DecodedInstr) -> Option<&str>;
    /// The operands of `func` that the list form `d` goes by.
    fn operands(&self, func: u32, d: &DecodedInstr) -> &[Operand];
}

/// So many functions are looked through for one loop. What calls more than these gets its
/// copy.
const MOST: usize = 32;

/// Whether a call of function `func` writes to no list that was there before it, whatever the
/// `takes` arguments are that it's given: itself, or by the functions that it calls by name.
///
/// So a builtin that hands it one item of a list after another can walk that list itself.
pub fn writes_to_none(program: &impl Program, func: u32, takes: usize) -> bool {
    let Some(code) = program.code(func) else {
        return false;
    };
    let all = 0..code.instrs.len() as u32;
    // Any argument may be the list that is walked, or have it somewhere.
    let given = vec![From::Unknown; takes];
    let looks = Looks {
        program,
        functions: None,
        open: vec![(Part::new(code, func, all), Some(given))],
        seen: BTreeSet::new(),
    };
    matches!(looks.at_all(), Some(found) if found.is_empty())
}

/// What the loop that the `iterprep` `d` of `func` begins may do to lists.
pub fn of_a_loop(program: &impl Program, func: u32, d: &DecodedInstr) -> Writes {
    of_a_loop_with(program, func, d, &BTreeMap::new())
}

/// The same where registers of `func` are known to hold these functions of the program when the
/// loop begins. (One that the loop puts something into meanwhile is asked for nothing.)
///
/// The answer is about this one run of `func` and no other. Whoever goes on with the loop calls
/// what the registers hold, the VM as well.
pub fn of_a_loop_with(
    program: &impl Program,
    func: u32,
    d: &DecodedInstr,
    functions: &BTreeMap<u32, u32>,
) -> Writes {
    let Some(code) = program.code(func) else {
        return Writes::Anything;
    };
    let Some(turns) = turns(code, d) else {
        return Writes::Anything;
    };
    if !is_entered_at_its_beginning(code, d, &turns) {
        return Writes::Anything;
    }
    let mut own = Part::new(code, func, turns);
    // These hold something else as soon as the loop has begun.
    own.written.extend([1, 2].map(|n| d.a.saturating_add(n)));
    let looks = Looks {
        program,
        functions: Some(functions),
        open: vec![(own, None)],
        seen: BTreeSet::new(),
    };
    let Some(found) = looks.at_all() else {
        return Writes::Anything;
    };
    let all = found
        .into_iter()
        .map(|(register, (writes, calls))| Through {
            register,
            writes,
            calls,
        });
    let all: Vec<Through> = all.collect();
    match all.is_empty() {
        true => Writes::Nothing,
        false => Writes::Only(all),
    }
}

/// The instructions of the loop that the `iterprep` `d` begins: from behind it up to where its
/// `iternext` goes when there are no more items. The lowering puts that one right behind it,
/// or behind a `steps`.
fn turns(code: Code<'_>, d: &DecodedInstr) -> Option<Range<u32>> {
    let from = d.pc.checked_add(d.width)?;
    let mut behind = code.instrs.get(from as usize..)?.iter().flatten();
    let next = behind.find(|next| !matches!(next.op, Op::STEPS | Op::NOP))?;
    let end = jumps_to(next).filter(|end| *end > next.pc)?;
    let is_its_own = next.op == Op::ITERNEXT && next.a == d.a;
    (is_its_own && end as usize <= code.instrs.len()).then_some(from..end)
}

/// Whether nobody comes into the instructions `turns` but from the `iterprep` `d`.
fn is_entered_at_its_beginning(code: Code<'_>, d: &DecodedInstr, turns: &Range<u32>) -> bool {
    let is_outside = |pc: u32| pc != d.pc && !turns.contains(&pc);
    let goes_in = |d: &DecodedInstr| jumps_to(d).is_some_and(|to| turns.contains(&to));
    let mut all = code.instrs.iter().flatten();
    !all.any(|d| is_outside(d.pc) && goes_in(d))
        && code.handlers.iter().all(|h| {
            // An error goes to these from anywhere in its `try`.
            let to = [h.handler_pc, h.finally_pc];
            let is_in = |pc: u32| pc != RESERVED_U32 && turns.contains(&pc);
            !to.into_iter().any(is_in) || turns.start <= h.pc_start && h.pc_end <= turns.end
        })
}

/// The pc an instruction goes on at when it jumps.
fn jumps_to(d: &DecodedInstr) -> Option<u32> {
    let by = match d.op {
        Op::JMP | Op::LOOP | Op::TEST | Op::TESTN | Op::FORPREP | Op::FORLOOP | Op::ITERNEXT => {
            d.b_s
        }
        Op::TESTSET | Op::EQJ | Op::NEJ | Op::LTJ | Op::LEJ => d.c_s,
        _ => return None,
    };
    d.pc.checked_add_signed(by)?.checked_add(1)
}

/// What an instruction does to lists that were there before.
enum Does {
    Nothing,
    /// It writes to what this register holds, or calls a method on it.
    To {
        register: u32,
        writes: bool,
        calls: bool,
    },
    /// It calls this function.
    Calls(u32),
    /// It calls the function that this register holds.
    CallsWhat(u32),
    Anything,
}

/// Where what a register holds comes from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum From {
    /// This register had it when the part of the code began that is looked at.
    Before(u32),
    /// It was made since: a list, a text or a number.
    Made,
    Unknown,
}

/// A part of a function's code: the turns of a loop, or all of it.
struct Part<'a> {
    code: Code<'a>,
    func: u32,
    pcs: Range<u32>,
    /// Where somebody else may come from than the instruction before.
    targets: BTreeSet<u32>,
    /// The registers that carry a cell: what they hold others may change.
    cells: BTreeSet<u32>,
    /// The registers into which something is put that wasn't made here, and the lowest one from
    /// which on a call leaves them undefined.
    written: BTreeSet<u32>,
    above: u32,
}

impl<'a> Part<'a> {
    fn new(code: Code<'a>, func: u32, pcs: Range<u32>) -> Part<'a> {
        let mut part = Part {
            code,
            func,
            pcs,
            targets: BTreeSet::new(),
            cells: BTreeSet::new(),
            written: BTreeSet::new(),
            above: u32::MAX,
        };
        let all = code.instrs.iter().flatten();
        part.targets = all.clone().filter_map(jumps_to).collect();
        part.cells = all.filter(|d| d.op == Op::CELLNEW).map(|d| d.a).collect();
        for h in code.handlers {
            part.targets.extend([h.handler_pc, h.finally_pc]);
            part.written.insert(h.catch_reg);
        }
        let mut writes = Vec::new();
        for d in part.instrs() {
            if matches!(d.op, Op::CALL | Op::CALLF) {
                part.above = part.above.min(d.a);
            }
            if !makes(d.op) {
                registers_written(d, &mut writes);
                part.written.extend(&writes);
            }
        }
        part
    }

    fn instrs(&self) -> impl Iterator<Item = &'a DecodedInstr> {
        let own = self.pcs.start as usize..self.pcs.end as usize;
        self.code.instrs.get(own).unwrap_or(&[]).iter().flatten()
    }

    /// Whether register `r` holds, wherever anybody is in these instructions, what it held when
    /// they began or something that they have made.
    fn is_kept(&self, r: u32) -> bool {
        r < self.above && !self.written.contains(&r) && !self.cells.contains(&r)
    }

    /// Where that comes from which register `r` holds in front of the instruction at `pc`: as far
    /// back as there's one way there.
    fn comes_from(&self, mut r: u32, mut pc: u32) -> From {
        let mut writes = Vec::new();
        while !self.is_kept(r) {
            // What a cell holds may be another thing by now, whoever wrote it last.
            if self.cells.contains(&r) {
                return From::Unknown;
            }
            let own = self.pcs.start as usize..pc as usize;
            let before = self.code.instrs.get(own).unwrap_or(&[]);
            let Some(d) = before.iter().rev().flatten().next() else {
                return From::Unknown;
            };
            let goes_on = !matches!(d.op, Op::JMP | Op::LOOP | Op::RET | Op::THROW);
            if self.targets.contains(&pc) || !goes_on {
                return From::Unknown;
            }
            registers_written(d, &mut writes);
            let is_lost = matches!(d.op, Op::CALL | Op::CALLF) && r >= d.a;
            match writes.contains(&r) || is_lost {
                false => {}
                true if d.op == Op::MOV => r = d.b_u,
                true if makes(d.op) => return From::Made,
                true => return From::Unknown,
            }
            pc = d.pc;
        }
        From::Before(r)
    }
}

/// Whether the instruction puts something into its register that is no map and no list that was
/// there before it: a constant, what comes of an operator, a list that it makes, a text.
fn makes(op: Op) -> bool {
    let is_a_constant = matches!(op, Op::LOADK | Op::LOADNULL | Op::LOADBOOL | Op::LOADINT);
    let is_reckoned = matches!(
        op,
        Op::ADD | Op::SUB | Op::MUL | Op::DIV | Op::MOD | Op::POW | Op::NEG
    );
    let is_reckoned_with_a_constant = matches!(
        op,
        Op::ADDK | Op::SUBK | Op::MULK | Op::DIVK | Op::MODK | Op::POWK
    );
    let is_an_answer = matches!(
        op,
        Op::EQ | Op::LT | Op::LE | Op::NOT | Op::EQK | Op::LTK | Op::LEK
    );
    let is_made = matches!(op, Op::NEWLIST | Op::LISTOF | Op::INTERP | Op::INTERP_L);
    is_a_constant || is_reckoned || is_reckoned_with_a_constant || is_an_answer || is_made
}

/// The functions that are still to be looked through, each with where its arguments come from.
struct Looks<'a, P> {
    program: &'a P,
    /// The functions that registers of the loop's hold, where somebody knows it.
    functions: Option<&'a BTreeMap<u32, u32>>,
    open: Vec<(Part<'a>, Option<Vec<From>>)>,
    seen: BTreeSet<(u32, Vec<Option<u32>>)>,
}

/// The registers that something is written through, or whose methods are called.
type Found = BTreeMap<u32, (bool, bool)>;

impl<'a, P: Program> Looks<'a, P> {
    /// What all of the functions do that are open, and those that they call. None where nobody
    /// can say.
    fn at_all(mut self) -> Option<Found> {
        let mut found = Found::new();
        let mut looked = 0;
        while let Some((part, given)) = self.open.pop() {
            looked += 1;
            if looked > MOST || !self.through(&part, given.as_deref(), &mut found) {
                return None;
            }
        }
        Some(found)
    }

    /// Puts into `found` what the instructions of `part` do to lists that were there when the loop
    /// began. Of a function that the loop calls, `given` says where its arguments come from: by
    /// the loop's registers. This is false where nobody can say.
    fn through(&mut self, part: &Part<'a>, given: Option<&[From]>, found: &mut Found) -> bool {
        // By the loop's registers. What a function didn't get as an argument is null when it begins.
        let whose = |from: From| match (from, given) {
            (From::Before(r), Some(given)) => given.get(r as usize).copied().unwrap_or(From::Made),
            (from, _) => from,
        };
        for d in part.instrs() {
            let does = match self.does(part.func, d) {
                Does::CallsWhat(register) => {
                    let known = match whose(part.comes_from(register, d.pc)) {
                        From::Before(r) => self.functions.and_then(|all| all.get(&r)),
                        From::Made | From::Unknown => None,
                    };
                    known.map_or(Does::Anything, |func| Does::Calls(*func))
                }
                does => does,
            };
            match does {
                Does::Nothing => {}
                Does::To {
                    register,
                    writes,
                    calls,
                } => match whose(part.comes_from(register, d.pc)) {
                    From::Before(r) => {
                        let its = found.entry(r).or_default();
                        *its = (its.0 | writes, its.1 | calls);
                    }
                    From::Made => {}
                    From::Unknown => return false,
                },
                Does::Calls(func) => {
                    let args = (1..=d.b_u).map(|n| whose(part.comes_from(d.a + n, d.pc)));
                    let args: Vec<From> = args.collect();
                    if !self.looks_into(func, args) {
                        return false;
                    }
                }
                Does::CallsWhat(_) | Does::Anything => return false,
            }
        }
        true
    }

    /// The function `func` is to be looked through with these arguments, unless it has been.
    fn looks_into(&mut self, func: u32, args: Vec<From>) -> bool {
        let row = args.iter().map(|from| match from {
            From::Before(r) => Some(*r),
            From::Made => None,
            From::Unknown => Some(u32::MAX),
        });
        if !self.seen.insert((func, row.collect())) {
            return true;
        }
        let Some(code) = self.program.code(func) else {
            return false;
        };
        let all = 0..code.instrs.len() as u32;
        self.open.push((Part::new(code, func, all), Some(args)));
        true
    }

    /// `newlist`, `listof` and an operator make a list of their own, which nobody walks. A field
    /// is a map's. `setindex` and `appendlist` write to whatever list they find in a register.
    fn does(&self, func: u32, d: &DecodedInstr) -> Does {
        let to = |register: u32, (writes, calls): (bool, bool)| Does::To {
            register,
            writes,
            calls,
        };
        match d.op {
            Op::NOP | Op::MOV | Op::LOADK | Op::LOADNULL | Op::LOADBOOL | Op::LOADINT => {
                Does::Nothing
            }
            Op::LOADG | Op::GETUP | Op::SETUP | Op::CELLNEW | Op::CELLGET | Op::CELLSET => {
                Does::Nothing
            }
            Op::ADD | Op::SUB | Op::MUL | Op::DIV | Op::MOD | Op::POW | Op::NEG => Does::Nothing,
            Op::ADDK | Op::SUBK | Op::MULK | Op::DIVK | Op::MODK | Op::POWK => Does::Nothing,
            Op::EQ | Op::LT | Op::LE | Op::NOT | Op::EQK | Op::LTK | Op::LEK => Does::Nothing,
            Op::EQJ | Op::NEJ | Op::LTJ | Op::LEJ => Does::Nothing,
            Op::JMP | Op::LOOP | Op::TEST | Op::TESTN | Op::TESTSET | Op::STEPS => Does::Nothing,
            Op::FORPREP | Op::FORLOOP | Op::ITERPREP | Op::ITERNEXT => Does::Nothing,
            Op::NEWLIST | Op::NEWMAP | Op::LISTOF | Op::MAPOF | Op::INSERTMAP => Does::Nothing,
            Op::GETFIELD | Op::SETFIELD | Op::GETINDEX => Does::Nothing,
            Op::INTERP | Op::INTERP_L | Op::EXHALE | Op::CLOSURE | Op::RET => Does::Nothing,
            Op::TRY_ENTER | Op::TRY_LEAVE | Op::THROW => Does::Nothing,
            Op::SETINDEX | Op::APPENDLIST => to(d.a, (true, false)),
            Op::CALLB | Op::CALLB_L => {
                let builtin = crate::stdlib::builtin_catalogue().get(d.b_u as usize);
                match builtin.is_some_and(|b| !b.calls_back) {
                    true => Does::Nothing,
                    false => Does::Anything,
                }
            }
            Op::CALLM | Op::CALLM_L => {
                let name = self.program.method(func, d);
                let Some(writes) = name.and_then(crate::stdlib::writes_by_a_method) else {
                    return Does::Anything;
                };
                if d.op == Op::CALLM {
                    return to(d.a, (writes, true));
                }
                match self.program.operands(func, d).first() {
                    Some(Operand::Reg(r)) => to(u32::from(*r), (writes, true)),
                    // A constant is a text or a number.
                    Some(Operand::Const(_)) => Does::Nothing,
                    None => Does::Anything,
                }
            }
            Op::CALLF => match self.program.callee(func, d) {
                Some(callee) => Does::Calls(callee),
                None => Does::Anything,
            },
            Op::CALL => Does::CallsWhat(d.a),
            _ => Does::Anything,
        }
    }
}

/// What scripts do is tested where a loop begins (`vm::tests::walks`). These are loops that the
/// lowering doesn't write and a module may have.
#[cfg(test)]
mod tests {
    use super::*;
    use cig_bytecode::instr::{decode_table, Instr};

    /// One function, whose method calls are all of `push`, and whose calls are of another one that
    /// does nothing.
    struct One {
        code: Vec<Option<DecodedInstr>>,
        handlers: Vec<HandlerEntry>,
    }

    impl Program for One {
        fn code(&self, func: u32) -> Option<Code<'_>> {
            let instrs: &[_] = if func == 0 { &self.code } else { &[] };
            Some(Code {
                instrs,
                handlers: &self.handlers,
            })
        }

        fn callee(&self, _: u32, _: &DecodedInstr) -> Option<u32> {
            Some(1)
        }

        fn method(&self, _: u32, _: &DecodedInstr) -> Option<&str> {
            Some("push")
        }

        fn operands(&self, _: u32, _: &DecodedInstr) -> &[Operand] {
            &[]
        }
    }

    /// What `for x in R0 { turn }` may do, with `first` in front of it. The loop's registers are the
    /// first four.
    fn does(first: &[Instr], turn: &[Instr]) -> Writes {
        does_with(first, turn, &[])
    }

    /// The same where registers are known to hold functions.
    fn does_with(first: &[Instr], turn: &[Instr], functions: &[(u32, u32)]) -> Writes {
        let far = turn.len() as i16;
        let begins = [
            Instr::abc(Op::ITERPREP, 0, 0, 0),
            Instr::asbx(Op::ITERNEXT, 0, far + 2),
            Instr::abc(Op::STEPS, 1, 1, 0),
        ];
        let ends = [
            Instr::asbx(Op::LOOP, 0, -far - 3),
            Instr::abc(Op::RET, 0, 0, 0),
        ];
        let all = [first, &begins, turn, &ends].concat();
        let (_, code) = decode_table(&all).expect("it decodes");
        let at = code[first.len()].expect("an instruction");
        let one = One {
            code,
            handlers: Vec::new(),
        };
        let functions = functions.iter().copied().collect();
        of_a_loop_with(&one, 0, &at, &functions)
    }

    fn only(register: u32, writes: bool, calls: bool) -> Writes {
        Writes::Only(vec![Through {
            register,
            writes,
            calls,
        }])
    }

    #[test]
    fn a_function_writes_to_lists_of_its_own_alone() {
        let spares = |all: &[Instr]| {
            let (_, code) = decode_table(all).expect("it decodes");
            let handlers = Vec::new();
            writes_to_none(&One { code, handlers }, 0, 1)
        };
        let puts = |r: u8| Instr::abc(Op::SETINDEX, r, 6, 3);
        let ends = Instr::abc(Op::RET, 0, 0, 0);
        assert!(spares(&[ends]));
        // Its argument, and what it got out of that. What it isn't given is null.
        assert!(!spares(&[puts(0), ends]));
        assert!(!spares(&[Instr::abc(Op::GETINDEX, 2, 0, 1), puts(2), ends]));
        assert!(spares(&[puts(1), ends]));
        // A list that it makes, by an instruction and by a method.
        let makes = Instr::abc(Op::NEWLIST, 2, 0, 0);
        assert!(spares(&[makes, puts(2), ends]));
        assert!(spares(&[makes, Instr::abc(Op::CALLM, 2, 0, 1), ends]));
        // A variable that it captured, and a function that is a value.
        assert!(!spares(&[Instr::abc(Op::GETUP, 2, 0, 0), puts(2), ends]));
        assert!(!spares(&[Instr::abc(Op::CALL, 2, 0, 0), ends]));
        // The one that it calls by name does nothing.
        assert!(spares(&[Instr::abc(Op::CALLF, 2, 1, 0), ends]));
    }

    /// A call through a value is one that can be looked into where the value is known, and stays so.
    #[test]
    fn a_function_that_a_register_holds_is_looked_into_where_it_is_known() {
        let mov = |a: u8, b: u8| Instr::abc(Op::MOV, a, b, 0);
        let call = Instr::abc(Op::CALL, 8, 1, 0);
        // `f(x)`, with `f` in R5 and the item in R3.
        let turn = [mov(8, 5), mov(9, 3), call];
        assert_eq!(does_with(&[], &turn, &[(5, 1)]), Writes::Nothing);
        // Nobody knows what it is, or it's another register that is known.
        assert_eq!(does(&[], &turn), Writes::Anything);
        assert_eq!(does_with(&[], &turn, &[(4, 1)]), Writes::Anything);
        // The loop puts another function there, or calls what a list has.
        let puts = [mov(8, 5), mov(9, 3), call, mov(5, 3)];
        assert_eq!(does_with(&[], &puts, &[(5, 1)]), Writes::Anything);
        let one_of = Instr::abc(Op::GETINDEX, 8, 5, 6);
        let turn = [one_of, mov(9, 3), call];
        assert_eq!(does_with(&[], &turn, &[(5, 1)]), Writes::Anything);
        // What a function of the program is handed goes by the loop's registers too. (Here that
        // calls nothing.)
        let hands = [mov(9, 5), Instr::abc(Op::CALLF, 8, 1, 0)];
        assert_eq!(does_with(&[], &hands, &[(5, 1)]), Writes::Nothing);
    }

    #[test]
    fn a_register_that_a_loop_leaves_alone_is_named() {
        let puts = |r: u8| Instr::abc(Op::SETINDEX, r, 6, 3);
        assert_eq!(does(&[], &[]), Writes::Nothing);
        assert_eq!(does(&[], &[puts(5)]), only(5, true, false));
        // The list that is walked, by the register that it came from.
        assert_eq!(does(&[], &[puts(0)]), only(0, true, false));
        // What a register got a moment ago, from another one that is left alone.
        let takes = Instr::abc(Op::MOV, 7, 5, 0);
        assert_eq!(does(&[], &[takes, puts(7)]), only(5, true, false));
        let calls = Instr::abc(Op::CALLM, 7, 0, 1);
        assert_eq!(does(&[], &[takes, calls]), only(5, true, true));
        // A list that the turn has made.
        let makes = Instr::abc(Op::NEWLIST, 7, 0, 0);
        assert_eq!(does(&[], &[makes, puts(7)]), only(7, true, false));
        assert_eq!(does(&[], &[makes, calls]), Writes::Nothing);
    }

    #[test]
    fn a_register_that_nobody_can_answer_for_is_none() {
        let puts = |r: u8| Instr::abc(Op::SETINDEX, r, 6, 3);
        // The loop's own: they get something else when it begins, and at every turn.
        for r in 1..4 {
            assert_eq!(does(&[], &[puts(r)]), Writes::Anything, "R{r}");
        }
        // One that carries a cell, which a closure may write to, by itself and through another.
        let cell = [Instr::abc(Op::CELLNEW, 5, 0, 0)];
        assert_eq!(does(&cell, &[puts(5)]), Writes::Anything);
        let takes = Instr::abc(Op::MOV, 7, 5, 0);
        assert_eq!(does(&cell, &[takes, puts(7)]), Writes::Anything);
        // One that got its value on one of two ways, or behind a call that leaves it undefined.
        let asks = Instr::asbx(Op::TEST, 6, 1);
        let other = Instr::abc(Op::MOV, 7, 8, 0);
        assert_eq!(does(&[], &[other, asks, takes, puts(7)]), Writes::Anything);
        assert_eq!(does(&[], &[puts(7), takes]), Writes::Anything);
        assert_eq!(
            does(&[], &[puts(7), Instr::abc(Op::GETINDEX, 7, 5, 6)]),
            Writes::Anything
        );
        // A call from register 6 on: the function's own are those above it.
        let call = |r: u8| Instr::abc(Op::CALLF, r, 0, 0);
        assert_eq!(does(&[], &[puts(7), call(6)]), Writes::Anything);
        assert_eq!(does(&[], &[puts(7), call(8)]), only(7, true, false));
    }
}
