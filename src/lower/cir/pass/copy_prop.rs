// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2
//! `copy-prop`: `stick a = b; use a` becomes `use b`.

use super::{Edit, Pass};
use crate::lower::cir::ir::*;

/// Copy propagation: a use of a value that is a plain copy of another is
/// replaced by the original. `stick a = b` uses `b`: a later load of `a`
/// reads the same value the declaration stored, so the use becomes a use
/// of that value directly and the load is dead.
///
/// Must not: rewrite across a store to the same slot, or across the
/// boundary into a function that captures the slot. Both are side-stepped
/// by considering only slots that are neither `roll` (mutable) nor shared
/// with another function (`captured`): the declaration's source is the
/// slot's only value in this function's lifetime, and nowhere else is a
/// load of it visible.
pub struct CopyProp;

impl Pass for CopyProp {
    fn name(&self) -> &'static str {
        "copy-prop"
    }

    fn run(&self, m: &mut Edit<'_>) {
        let flag: Vec<bool> = m.vars.iter().map(|v| !v.mutable && !v.captured).collect();
        // By slot: the value it is declared with. A slot named here is one
        // function's alone, so one table serves them all.
        let mut src = vec![None; m.vars.len()];
        for k in 0..m.funcs.len() {
            if let Some(rename) = renames(&m.funcs[k], &flag, &mut src) {
                rewrite_block(m.body_mut(k).block, &rename);
            }
        }
    }
}

/// By value, what is used in its place in `f`; `None` where no load is a
/// copy, and the function stays as it is.
fn renames(f: &Func, flag: &[bool], src: &mut [Option<ValueId>]) -> Option<Vec<ValueId>> {
    if !collect_decl_sources(&f.body, flag, src) {
        return None;
    }
    // By value: what is used in its place. A value no copy made is its own.
    let mut rename: Vec<ValueId> = (0..f.vals.len() as u32).map(ValueId).collect();
    let links = collect_load_renames(&f.body, src, &mut rename);
    if links == 0 {
        return None;
    }
    // Resolve chains: a load of `a` replaced by a load of `b` which is
    // itself a copy of `c` (`stick a = b; stick c = a`) walks to `c`'s
    // source. Every chain is walked to its end: a walk that stops in
    // the middle leaves a use on a load this pass then removes. Every
    // value a walk passes is set to the end it reached, so a link is
    // walked once however long the chains are. A chain has at most
    // `links` links, and the bound is only there for a cycle, which the
    // lowering does not produce.
    let mut passed: Vec<ValueId> = Vec::new();
    for k in 0..rename.len() {
        passed.clear();
        let mut cur = ValueId(k as u32);
        loop {
            let next = instead(&rename, cur);
            if next == cur || passed.len() > links {
                break;
            }
            passed.push(cur);
            cur = next;
        }
        for p in &passed {
            rename[p.0 as usize] = cur;
        }
    }
    Some(rename)
}

/// What is used in the place of `v`.
fn instead(rename: &[ValueId], v: ValueId) -> ValueId {
    rename.get(v.0 as usize).copied().unwrap_or(v)
}

/// Is there a slot declared here that a load may be a copy of?
fn collect_decl_sources(b: &Block, flag: &[bool], src: &mut [Option<ValueId>]) -> bool {
    let mut any = false;
    for i in &b.instrs {
        if let Kind::Decl(v, x) = &i.kind {
            if flag.get(v.0 as usize).copied().unwrap_or(false) {
                src[v.0 as usize] = Some(*x);
                any = true;
            }
        }
        for blk in i.kind.blocks() {
            any |= collect_decl_sources(blk, flag, src);
        }
    }
    any
}

/// How many loads are copies.
fn collect_load_renames(b: &Block, src: &[Option<ValueId>], rename: &mut [ValueId]) -> usize {
    let mut links = 0;
    for i in &b.instrs {
        if let (Kind::Load(v), Some(r)) = (&i.kind, i.result) {
            if let (Some(Some(x)), Some(to)) = (src.get(v.0 as usize), rename.get_mut(r.0 as usize))
            {
                *to = *x;
                links += 1;
            }
        }
        for blk in i.kind.blocks() {
            links += collect_load_renames(blk, src, rename);
        }
    }
    links
}

/// The loads that are copies go, and every use that is left names what is
/// used in a copy's place.
fn rewrite_block(b: &mut Block, rename: &[ValueId]) {
    b.instrs.retain(|i| match (&i.kind, i.result) {
        (Kind::Load(_), Some(r)) => instead(rename, r) == r,
        _ => true,
    });
    for i in &mut b.instrs {
        rewrite_kind_uses(&mut i.kind, rename);
        for blk in i.kind.blocks_mut() {
            rewrite_block(blk, rename);
        }
    }
}

fn rewrite_kind_uses(k: &mut Kind, rename: &[ValueId]) {
    let rn = |v: ValueId| instead(rename, v);
    match k {
        Kind::Step(_)
        | Kind::Const(_)
        | Kind::Prelude(_)
        | Kind::Load(_)
        | Kind::Closure(_)
        | Kind::Break
        | Kind::Continue
        | Kind::Loop { .. }
        | Kind::LeaveTry { .. }
        | Kind::Try { .. } => {}
        Kind::Decl(_, v) | Kind::Store(_, v) | Kind::Unary(_, v) | Kind::Key(v) => {
            *v = rn(*v);
        }
        Kind::Binary(_, a, b) => {
            *a = rn(*a);
            *b = rn(*b);
        }
        Kind::Short { subject, .. } => {
            *subject = rn(*subject);
        }
        Kind::MakeList(vs) | Kind::PackDecl(vs) | Kind::Exhale(vs) => {
            for v in vs {
                *v = rn(*v);
            }
        }
        Kind::MakeMap(kvs) => {
            for (k, v) in kvs {
                if let MapKey::Dyn(d, _) = k {
                    *d = rn(*d);
                }
                *v = rn(*v);
            }
        }
        Kind::Interp(ps) => {
            for p in ps {
                if let Piece::Val(v) = p {
                    *v = rn(*v);
                }
            }
        }
        Kind::Member { obj, .. } => {
            *obj = rn(*obj);
        }
        Kind::Index { obj, idx, .. } => {
            *obj = rn(*obj);
            *idx = rn(*idx);
        }
        Kind::SetIndex { obj, idx, val, .. } => {
            *obj = rn(*obj);
            *idx = rn(*idx);
            *val = rn(*val);
        }
        Kind::SetMember { obj, val, .. } => {
            *obj = rn(*obj);
            *val = rn(*val);
        }
        Kind::BurnOp { args, .. }
        | Kind::CallBuiltin { args, .. }
        | Kind::CallUser { args, .. } => {
            for a in args {
                *a = rn(*a);
            }
        }
        Kind::CallValue { f, args } => {
            *f = rn(*f);
            for a in args {
                *a = rn(*a);
            }
        }
        Kind::CallMethod { recv, args, .. } => {
            *recv = rn(*recv);
            for a in args {
                *a = rn(*a);
            }
        }
        Kind::MakeChain { steps, .. } => {
            for s in steps {
                s.1 = rn(s.1);
            }
        }
        Kind::Burn(b) => {
            if let Some(l) = &mut b.label {
                *l = rn(*l);
            }
        }
        Kind::If { cond, .. } => {
            *cond = rn(*cond);
        }
        Kind::ForEach { iter, .. } => {
            *iter = rn(*iter);
        }
        Kind::Yield(v) | Kind::Ret(v) | Kind::Throw(v) => {
            *v = rn(*v);
        }
    }
}
