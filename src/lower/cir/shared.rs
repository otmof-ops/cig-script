// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2
//! Which captured slots need a cell.
//!
//! A function that reads or writes a slot of an enclosing one captures it
//! (`VarInfo::captured`). In the interpreter the two share the scope, so
//! what one writes the other reads. A back end can give them that with a
//! cell, a place of its own both hold; and it has to, where a write can
//! come after the capture. Where none can, the value a closure finds in
//! the slot when it is made is the value it would find there whenever it
//! runs, and a copy of it is the same thing: the same number, or the same
//! list, map or function under another count. A script has no way to ask
//! which of the two it has.
//!
//! **The rule.** A captured slot is shared when some write to it can run
//! after some closure has captured it, in the life of one instance of the
//! slot. Its declaration is a write: a pull hoisted above the names it
//! reads captures them before they have a value. A write by another
//! function than the slot's own is always one: it runs when that function
//! is called, which is after it was captured.
//!
//! **How it is read off the IR.** The slot's function is walked in the
//! order it runs. Its blocks nest and nothing jumps backward but a loop's
//! turn, so a write can follow a capture in two ways only: it stands after
//! it, or a loop holds both and is itself inside the slot's scope, and the
//! next turn's write follows this turn's capture. A loop around the slot's
//! declaration is no such loop: each of its turns has a slot of its own.
//! A write that stands after the capture on another branch counts too: the
//! rule may say shared where no run would show it, and never the reverse.

use super::ir::*;
use crate::lower::ids::{IdMap, New as _};
use std::collections::hash_map::Entry;

/// Where a write or a capture stands in the walk, and the loops around it,
/// outermost first.
struct At {
    pos: usize,
    loops: Vec<usize>,
}

/// One function's writes to its own slots and captures of them.
struct Walk<'m> {
    m: &'m Module,
    f: &'m Func,
    pos: usize,
    next_loop: usize,
    loops: Vec<usize>,
    writes: Vec<(VarId, At)>,
    /// By slot: where the first closure that captures it is made. The
    /// first says it all: a write before it that shares a loop with a
    /// later one shares that loop with the first, which stands between
    /// them.
    taken: IdMap<VarId, At>,
    /// By slot: how many loops are around its declaration. The loops
    /// around anything in its scope begin with those.
    around: IdMap<VarId, usize>,
}

impl<'m> Walk<'m> {
    fn new(m: &'m Module, f: &'m Func) -> Walk<'m> {
        Walk {
            m,
            f,
            pos: 0,
            next_loop: 0,
            loops: Vec::new(),
            writes: Vec::new(),
            taken: IdMap::new(),
            around: IdMap::new(),
        }
    }

    /// A slot of this function that some other one reads or writes.
    fn owned(&self, v: VarId) -> bool {
        self.m
            .vars
            .get(v.0 as usize)
            .is_some_and(|x| x.captured && x.owner == self.f.id)
    }

    fn write(&mut self, var: VarId) {
        let at = At {
            pos: self.pos,
            loops: self.loops.clone(),
        };
        self.writes.push((var, at));
    }

    fn capture(&mut self, var: VarId) {
        if let Entry::Vacant(first) = self.taken.entry(var) {
            first.insert(At {
                pos: self.pos,
                loops: self.loops.clone(),
            });
        }
    }

    /// `var` is declared here: the loops around it now give each of their
    /// turns a slot of its own.
    fn declared(&mut self, var: VarId) {
        self.around.insert(var, self.loops.len());
    }

    fn block(&mut self, b: &Block) {
        for i in &b.instrs {
            self.pos += 1;
            match &i.kind {
                Kind::Decl(v, _) | Kind::MakeChain { name: v, .. } if self.owned(*v) => {
                    self.declared(*v);
                    self.write(*v);
                }
                Kind::Store(v, _) if self.owned(*v) => self.write(*v),
                Kind::Closure(g) => {
                    let made = self.m.funcs.get(g.0 as usize);
                    for v in made.iter().flat_map(|g| &g.captures) {
                        if self.owned(*v) {
                            self.capture(*v);
                        }
                    }
                }
                _ => {}
            }
            let turns = matches!(i.kind, Kind::Loop { .. } | Kind::ForEach { .. });
            if turns {
                self.next_loop += 1;
                self.loops.push(self.next_loop);
            }
            // A loop's item, a catch's binding and a burn's state have
            // their value when their block starts: written before anything
            // in it, and so before any capture.
            match &i.kind {
                Kind::ForEach { var, .. } => self.declared(*var),
                Kind::Try {
                    catch: Some((Some(var), _)),
                    ..
                } => self.declared(*var),
                Kind::Burn(b) => {
                    if let Some(var) = b.state {
                        self.declared(var);
                    }
                }
                _ => {}
            }
            for inner in i.kind.blocks() {
                self.block(inner);
            }
            if turns {
                self.loops.pop();
            }
        }
    }

    /// Whether a write of `var` that stands `at` can run after a closure
    /// captured it: it stands after the first that does, or a loop inside
    /// the slot's scope holds both.
    fn follows(&self, var: VarId, at: &At) -> bool {
        let Some(taken) = self.taken.get(&var) else {
            return false;
        };
        let around = self.around.get(&var).copied().unwrap_or(0);
        at.pos > taken.pos
            || at
                .loops
                .iter()
                .skip(around)
                .any(|l| taken.loops.contains(l))
    }
}

/// For each slot of the module, by `VarId`, whether it is shared: captured,
/// and written where a closure that holds it could tell a copy from a
/// cell. A slot that is captured and not shared may be copied into every
/// closure that captures it, and lies in a register like any other.
pub fn shared(m: &Module) -> Vec<bool> {
    let mut out = vec![false; m.vars.len()];
    let mut mark = |v: VarId| {
        if let Some(s) = out.get_mut(v.0 as usize) {
            *s = true;
        }
    };
    for f in &m.funcs {
        let mut w = Walk::new(m, f);
        w.block(&f.body);
        w.writes
            .iter()
            .filter(|(var, at)| w.follows(*var, at))
            .for_each(|(var, _)| mark(*var));
        others(m, f.id, &f.body, &mut mark);
    }
    out
}

/// The slots of other functions that `f` stores to.
fn others(m: &Module, f: FuncId, b: &Block, mark: &mut impl FnMut(VarId)) {
    for i in &b.instrs {
        if let Kind::Store(v, _) = &i.kind {
            if m.vars.get(v.0 as usize).is_some_and(|x| x.owner != f) {
                mark(*v);
            }
        }
        for inner in i.kind.blocks() {
            others(m, f, inner, mark);
        }
    }
}
