// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2
//! What the writer asks of an instruction by its id, for the whole module:
//! one table, filled by one walk before the first function is written.
//!
//! An instruction belongs to one function and its id to one instruction, so
//! the table is never cleared between functions, and a function lowered a
//! second time (with wide jumps) reads the same places. A module that gives
//! one id to two instructions is refused here: the intermediate code's
//! verifier refuses it too, and this holds a caller that did not ask it.
//! Each place names its function: an id is answered only for the function
//! that asks about its own instruction, as a table made for that function
//! alone would.
//!
//! The same walk meets every read of a value and every `for`, so it also
//! leaves, for each function, who reads each of its values
//! ([`Readers`]) and its `for`s: what the writer's plan asks of a whole
//! function before it applies a rule.

use super::values::Readers;
use super::Error;
use crate::lower::cir::ir::{self, Block, Instr, InstrId, Kind, TryId, ValueId, VarId};
use crate::lower::ids::Table;

/// The outermost loop (`while` or `for`) around an instruction.
///
/// The copy of a `finally` on a way out of its `try` stands in the loops around that `try`, not
/// in those that the way leaves. A constant that is made in front of one of these would lie in a
/// register that nobody keeps on that way: another `finally` may run before the copy does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Around {
    /// The instruction is in a burn's compensation, which the writer does
    /// not lower: nothing is decided for it by the loops around it.
    Unlowered,
    /// Outside every loop.
    Open,
    /// Inside this loop, and in none around it.
    Loop(InstrId),
}

/// One instruction's place in its function.
#[derive(Clone, Copy)]
pub(super) struct Place<'m> {
    pub(super) instr: &'m Instr,
    /// The function it belongs to, as the module lists its functions.
    func: u32,
    /// The block it stands in, numbered through the module, and where it
    /// stands there.
    pub(super) block: u32,
    pub(super) index: u32,
    /// Its positions in the order its function is lowered, counted from
    /// one: `start` before its nested blocks, `end` after them.
    pub(super) start: u32,
    pub(super) end: u32,
    /// The instruction it is nested in: `None` in the function's body.
    pub(super) parent: Option<InstrId>,
    pub(super) around: Around,
    /// Whether it is lowered as a list form ([`super::listed`]).
    pub(super) listed: bool,
}

/// A block of the module, and whether it is a `while` loop's condition.
#[derive(Clone, Copy)]
pub(super) struct BlockAt<'m> {
    pub(super) block: &'m Block,
    pub(super) is_cond: bool,
}

/// A `for`: the instruction, what it runs over, its item.
#[derive(Clone, Copy)]
pub(super) struct ForAt {
    pub(super) id: InstrId,
    pub(super) iter: ValueId,
    pub(super) item: VarId,
}

/// What the walk leaves for one function.
#[derive(Default)]
pub(super) struct FuncAt {
    /// Its run of blocks: its first block's number and the number after
    /// its last.
    first: u32,
    end: u32,
    /// Its last position: its instructions' positions are `1..=` it.
    pub(super) positions: u32,
    /// Its constants with a loop around them, in the order they are
    /// lowered: the ones that may be loaded once, before that loop.
    pub(super) loop_consts: Vec<InstrId>,
    /// Who reads each of its values.
    pub(super) readers: Readers,
    /// Its `for`s, in the order they are lowered.
    pub(super) fors: Vec<ForAt>,
}

/// The table: every instruction's place by its id, every block in the
/// order the places number them, and what the walk left for each
/// function.
pub(super) struct Places<'m> {
    by_id: Table<Place<'m>>,
    blocks: Vec<BlockAt<'m>>,
    /// By the function's index in the module.
    funcs: Vec<FuncAt>,
    /// Asked for a function the module does not hold.
    no_func: FuncAt,
}

/// What the walk gathers for the function it is in, emptied for each.
#[derive(Default)]
struct Gathered {
    position: u32,
    loop_consts: Vec<InstrId>,
    /// Every read of a value, with the instruction that reads it, in the
    /// order the reads are met.
    reads: Vec<(ValueId, InstrId)>,
    fors: Vec<ForAt>,
    /// The tries around the block, each with what is around it.
    tries: Vec<(TryId, Around)>,
}

impl<'m> Places<'m> {
    /// Walk every function of `m` once.
    pub(super) fn of(m: &'m ir::Module) -> Result<Places<'m>, Error> {
        let mut places = Places {
            by_id: Table::with_room(m.next_instr as usize + 1),
            blocks: Vec::new(),
            funcs: Vec::with_capacity(m.funcs.len()),
            no_func: FuncAt::default(),
        };
        let mut got = Gathered::default();
        for (func, f) in m.funcs.iter().enumerate() {
            // A function's values are numbered from zero: nothing of the
            // function before it may be left.
            got.position = 0;
            got.loop_consts.clear();
            got.reads.clear();
            got.fors.clear();
            let first = places.blocks.len() as u32;
            places.fill(func as u32, &f.body, false, None, Around::Open, &mut got)?;
            places.funcs.push(FuncAt {
                first,
                end: places.blocks.len() as u32,
                positions: got.position,
                loop_consts: got.loop_consts.clone(),
                readers: Readers::of(f.vals.len(), &got.reads),
                fors: got.fors.clone(),
            });
        }
        Ok(places)
    }

    /// A block and every block nested in it, the block before the ones its
    /// instructions hold, each instruction's place written when its nested
    /// blocks are numbered.
    fn fill(
        &mut self,
        func: u32,
        b: &'m Block,
        is_cond: bool,
        parent: Option<InstrId>,
        around: Around,
        got: &mut Gathered,
    ) -> Result<(), Error> {
        let block = self.blocks.len() as u32;
        self.blocks.push(BlockAt { block: b, is_cond });
        for (index, i) in b.instrs.iter().enumerate() {
            got.position += 1;
            let start = got.position;
            i.kind.each_use(&mut |v| got.reads.push((v, i.id)));
            if !i.kind.is_flat() {
                if let Kind::ForEach { iter, var, .. } = &i.kind {
                    got.fors.push(ForAt {
                        id: i.id,
                        iter: *iter,
                        item: *var,
                    });
                }
                let inner = match (&i.kind, around) {
                    (Kind::Loop { .. } | Kind::ForEach { .. }, Around::Open) => Around::Loop(i.id),
                    (Kind::LeaveTry { of, .. }, _) => {
                        let open = got.tries.iter().rfind(|(id, _)| id == of);
                        open.map_or(around, |(_, around)| *around)
                    }
                    _ => around,
                };
                if let Kind::Try { id, .. } = &i.kind {
                    got.tries.push((*id, around));
                }
                // The blocks themselves say which is a loop's condition
                // and which a burn's compensation.
                let (cond, compensation) = match &i.kind {
                    Kind::Loop { cond, .. } => (Some(cond), None),
                    Kind::Burn(b) => (None, b.compensate.as_ref()),
                    _ => (None, None),
                };
                for nested in i.kind.blocks() {
                    let is_cond = cond.is_some_and(|c| std::ptr::eq(c, nested));
                    let inner = match compensation {
                        Some(c) if std::ptr::eq(c, nested) => Around::Unlowered,
                        _ => inner,
                    };
                    self.fill(func, nested, is_cond, Some(i.id), inner, got)?;
                }
                if let Kind::Try { .. } = &i.kind {
                    got.tries.pop();
                }
            } else if matches!((&i.kind, around), (Kind::Const(_), Around::Loop(_))) {
                got.loop_consts.push(i.id);
            }
            got.position += 1;
            if self.by_id.get(i.id.0).is_some() {
                return Err(Error::Internal(format!(
                    "instruction {} stands in two places",
                    i.id.0
                )));
            }
            self.by_id.put(
                i.id.0,
                Place {
                    instr: i,
                    func,
                    block,
                    index: index as u32,
                    start,
                    end: got.position,
                    parent,
                    around,
                    listed: super::listed(&i.kind),
                },
            );
        }
        Ok(())
    }

    /// The place of an instruction of function `func`: `None` for an id
    /// the function does not hold, another function's included.
    #[inline]
    pub(super) fn get(&self, func: usize, id: InstrId) -> Option<&Place<'m>> {
        self.by_id.get(id.0).filter(|p| p.func as usize == func)
    }

    /// What the walk left for function `func`.
    pub(super) fn func(&self, func: usize) -> &FuncAt {
        self.funcs.get(func).unwrap_or(&self.no_func)
    }

    /// The number of function `func`'s first block, and its blocks: its
    /// body first, then each instruction's nested blocks before the next
    /// instruction's.
    pub(super) fn blocks_of(&self, func: usize) -> (usize, &[BlockAt<'m>]) {
        let f = self.func(func);
        (
            f.first as usize,
            &self.blocks[f.first as usize..f.end as usize],
        )
    }
}
