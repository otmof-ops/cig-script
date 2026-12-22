// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2
//! Which pulls are called without their closure.
//!
//! A pull that any function names is a captured slot of the function
//! around it: the lowering makes a closure, declares it into the slot,
//! and a function that calls the pull captures the slot to read the
//! closure from it. So a pull that calls itself captures its own slot,
//! and each call of it reads a function value only to find the function
//! the IR named all along (`call.user @f`).
//!
//! **The free set** is the pulls that need no closure to be called: the
//! largest set of pulls such that each member's captures are only slots
//! of pulls in the set, and each use a member makes of such a slot is a
//! `call.user` with the pull's own number of arguments. A pull that calls
//! itself is in it; two pulls that only call each other both are. A pull
//! that reads a slot of data is not, nor is one that uses a pull as a
//! value, calls one with the wrong number of arguments (the call has to
//! raise `E401` from the function value when it is reached), or calls a
//! pull that is not in the set.
//!
//! **What it changes.** A call of a member with the right count uses no
//! slot: a back end calls the function by its index (`callf`). So the
//! captures are worked out again without those uses ([`drop_known`]): a
//! member captures nothing, and a function between a member and the pull
//! it calls, which captured the slot only to hand it down, no longer
//! does. After it, a pull is in the free set exactly when it captures
//! nothing, which is what a back end asks ([`is_free`]). Every pull keeps
//! its closure and its declaration: a member used as a value is read from
//! its slot as before. The slot always holds that closure once it is
//! declared: the checker refuses a store to a pull's name (`E302`), so a
//! call by index and a call through the slot enter the same function.
//!
//! **How it is worked out.** The set is the complement of a least fixed
//! point. A pull is out when something under it reads or writes a slot of
//! a function outside it other than by such a call (a hard use), and when
//! it calls so a pull that is out. Each use is charged to every function
//! from the one it stands in up to the slot's owner, as the lowering
//! charges a capture, and the second rule is followed from each pull that
//! is out to its callers: linear in the uses times the nesting.

use super::ir::*;
use super::lower::Fail;
use crate::lower::ids::{IdMap, New as _};

/// Whether calls of `f` with its own number of arguments need no closure:
/// a pull that captures nothing. True of exactly the free set once
/// [`drop_known`] has run on the module.
pub fn is_free(f: &Func) -> bool {
    f.kind == FuncKind::Pull && f.captures.is_empty()
}

/// Whether the call of `func` with `args` arguments names its callee
/// outright, with no slot read: `func` is free and the count is its own.
/// Any other call of a pull reads the pull's closure from its slot.
pub fn calls_free(m: &Module, func: FuncId, args: usize) -> bool {
    m.funcs
        .get(func.0 as usize)
        .is_some_and(|f| is_free(f) && f.params.len() == args)
}

/// The slot each hoisted pull's closure is declared into: the first
/// declaration of the closure's value, which the lowering emits right
/// after the closure, at the top of the pull's block.
///
/// Only the first. A pass may give the same value to a later declaration
/// (`roll g = f`, once the read of `f` is propagated away), and that
/// variable is not the pull's: it is declared after calls that are already
/// lowered, and it may be assigned again. A direct call that read its
/// function from there read an empty slot.
pub fn pull_slots(m: &Module) -> IdMap<FuncId, VarId> {
    fn block(b: &Block, closures: &mut IdMap<ValueId, FuncId>, out: &mut IdMap<FuncId, VarId>) {
        for i in &b.instrs {
            match (&i.kind, i.result) {
                (Kind::Closure(f), Some(v)) => {
                    closures.insert(v, *f);
                }
                (Kind::Decl(var, v), _) => {
                    if let Some(f) = closures.get(v) {
                        out.entry(*f).or_insert(*var);
                    }
                }
                _ => {}
            }
            for nested in i.kind.blocks() {
                block(nested, closures, out);
            }
        }
    }
    let mut out = IdMap::new();
    for f in &m.funcs {
        // A value's number is its function's own.
        block(&f.body, &mut IdMap::new(), &mut out);
    }
    out
}

/// What one function's own instructions do with slots and pulls.
#[derive(Default)]
struct Uses {
    /// Slots it reads or writes outright (`load`, `store`).
    slots: Vec<VarId>,
    /// Pulls it calls by name, each with the call's argument count.
    calls: Vec<(FuncId, usize)>,
    /// Functions it makes a closure of.
    made: Vec<FuncId>,
}

fn uses_of(b: &Block, out: &mut Uses) {
    for i in &b.instrs {
        match &i.kind {
            Kind::Load(v) | Kind::Store(v, _) => out.slots.push(*v),
            Kind::CallUser { func, args } => out.calls.push((*func, args.len())),
            Kind::Closure(f) => out.made.push(*f),
            _ => {}
        }
        for nested in i.kind.blocks() {
            uses_of(nested, out);
        }
    }
}

/// The captures of every function without the uses a call by index does
/// not make, and which slots are still captured; `None` when the module
/// is not shaped as the lowering shapes one (a use whose slot's owner is
/// not around it, a pull with no slot), which changes nothing.
fn worked_out(m: &Module) -> Option<(Vec<Vec<VarId>>, Vec<bool>)> {
    let n = m.funcs.len();
    let uses: Vec<Uses> = m
        .funcs
        .iter()
        .map(|f| {
            let mut u = Uses::default();
            uses_of(&f.body, &mut u);
            u
        })
        .collect();
    let mut parent: Vec<Option<usize>> = vec![None; n];
    for (f, u) in uses.iter().enumerate() {
        for g in &u.made {
            *parent.get_mut(g.0 as usize)? = Some(f);
        }
    }
    let slots = pull_slots(m);
    let owner = |v: VarId| m.vars.get(v.0 as usize).map(|x| x.owner.0 as usize);
    let arity = |g: FuncId| m.funcs.get(g.0 as usize).map(|f| f.params.len());
    // The functions a use in `from` of a slot `owned` elsewhere is
    // charged to: `from` and each function around it, up to the owner.
    let path = |from: usize, owned: usize| -> Option<Vec<usize>> {
        let mut out = Vec::new();
        let mut at = from;
        while at != owned {
            out.push(at);
            at = (*parent.get(at)?)?;
            if out.len() > n {
                return None;
            }
        }
        Some(out)
    };

    // By function: the slots it captures whatever the set is, and the
    // pulls it calls by name with the right count through a slot of a
    // function around it. By pull: the functions that call it so.
    let mut hard: Vec<Vec<VarId>> = vec![Vec::new(); n];
    let mut known: Vec<Vec<FuncId>> = vec![Vec::new(); n];
    let mut callers: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (f, u) in uses.iter().enumerate() {
        for v in &u.slots {
            for g in path(f, owner(*v)?)? {
                let list = hard.get_mut(g)?;
                if !list.contains(v) {
                    list.push(*v);
                }
            }
        }
        for (callee, args) in &u.calls {
            let slot = *slots.get(callee)?;
            let by_index = m
                .funcs
                .get(callee.0 as usize)
                .is_some_and(|c| c.kind == FuncKind::Pull)
                && arity(*callee) == Some(*args);
            for g in path(f, owner(slot)?)? {
                if by_index {
                    let list = known.get_mut(g)?;
                    if !list.contains(callee) {
                        list.push(*callee);
                        callers.get_mut(callee.0 as usize)?.push(g);
                    }
                } else {
                    let list = hard.get_mut(g)?;
                    if !list.contains(&slot) {
                        list.push(slot);
                    }
                }
            }
        }
    }
    // Out of the set: everything but a pull, a pull with a hard use, and
    // from each of those the functions that call it through its slot.
    let mut out = vec![false; n];
    let mut work: Vec<usize> = Vec::new();
    for (f, func) in m.funcs.iter().enumerate() {
        if func.kind != FuncKind::Pull || !hard.get(f)?.is_empty() {
            *out.get_mut(f)? = true;
            work.push(f);
        }
    }
    while let Some(g) = work.pop() {
        for &c in callers.get(g)? {
            let is_out = out.get_mut(c)?;
            if !*is_out {
                *is_out = true;
                work.push(c);
            }
        }
    }
    // What is left of each function's captures, in the order it had them.
    let mut captures = Vec::with_capacity(n);
    let mut captured = vec![false; m.vars.len()];
    for (f, func) in m.funcs.iter().enumerate() {
        let mut keeps: Vec<VarId> = hard.get(f)?.clone();
        for callee in known.get(f)? {
            if *out.get(callee.0 as usize)? {
                keeps.push(*slots.get(callee)?);
            }
        }
        // A capture the lowering did not record is none a back end has
        // an upvalue for.
        if keeps.iter().any(|v| !func.captures.contains(v)) {
            return None;
        }
        let left: Vec<VarId> = func
            .captures
            .iter()
            .copied()
            .filter(|v| keeps.contains(v))
            .collect();
        for v in &left {
            *captured.get_mut(v.0 as usize)? = true;
        }
        captures.push(left);
    }
    Some((captures, captured))
}

/// Take out of every function's captures the slots it holds only to call
/// a pull of the free set by name, and set each slot's `captured` to
/// whether a function still captures it. Run once, when a module has been
/// lowered and before anything reads its captures. A module the lowering
/// did not shape is a bug of the lowering, and is refused as one: left as
/// it was, its pulls would keep closures that calls no longer read.
pub fn drop_known(m: &mut Module) -> Result<(), Fail> {
    let Some((captures, captured)) = worked_out(m) else {
        return Err(Fail::Bug(
            "a pull's slot, its owner or a capture is missing where they are worked out"
                .to_string(),
        ));
    };
    for (f, left) in m.funcs.iter_mut().zip(captures) {
        f.captures = left;
    }
    for (v, still) in m.vars.iter_mut().zip(captured) {
        v.captured = still;
    }
    Ok(())
}
