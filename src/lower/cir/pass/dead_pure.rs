// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2
//! `dead-pure`: what nothing uses and nothing needs goes.

use super::{snapshot, walk, Edit, Pass, Remark};
use crate::lower::cir::ir::*;
use crate::lower::ids::{IdMap, IdSet, Ids};
use crate::syntax::span::Span;

/// Removes pure instructions whose value nothing uses: those `Kind::class`
/// calls `Class::Pure` (constants, prelude names, closures, fresh lists,
/// interpolations, reads of a slot that never changes, and operators whose
/// operand types cannot make them fail).
///
/// Must not: remove an operation that may raise (an unused `a / b` still
/// raises E5xx at its span; T4 catches its removal), an effect (T3) or a
/// step mark (T3).
pub struct DeadPure;

impl Pass for DeadPure {
    fn name(&self) -> &'static str {
        "dead-pure"
    }

    fn run(&self, m: &mut Edit<'_>) {
        let mut used = Ids::default();
        for k in 0..m.funcs.len() {
            let f = &m.funcs[k];
            used.empty(f.vals.len());
            let mut dead = IdSet::default();
            find_dead(f, &f.body, &m.vars, &mut used, &mut dead);
            if !dead.is_empty() {
                prune(m.body_mut(k).block, &dead);
            }
        }
    }

    fn run_remarking(&self, m: &mut Edit<'_>, remarks: &mut Vec<Remark>) {
        let before = snapshot(m);
        self.run(m);
        let after: IdMap<InstrId, ()> = walk(m).into_iter().map(|(_, s)| (s.id, ())).collect();
        let mut pruned = 0usize;
        let mut details: Vec<Remark> = Vec::new();
        for (id, b) in &before {
            if !after.contains_key(id) {
                pruned += 1;
                details.push(Remark {
                    pass: self.name(),
                    message: format!("dead-pure: pruned a {} in {}", b.kind_tag, b.func),
                    span: b.span,
                });
            }
        }
        // The snapshot is a map: the lines go in source order, the shorter
        // piece first where two begin at one place, so the same build says
        // the same thing.
        details.sort_by_key(|r| (r.span.line, r.span.col, r.span.end, r.message.clone()));
        remarks.push(Remark {
            pass: self.name(),
            message: match pruned {
                0 => "dead-pure: nothing to prune".to_string(),
                1 => "dead-pure: pruned 1 pure value".to_string(),
                n => format!("dead-pure: pruned {n} pure values"),
            },
            span: Span::default(),
        });
        remarks.extend(details);
    }
}

/// The pure instructions of `b` (nested blocks included) whose value
/// nothing uses, or only what is dead itself. From the last to the first:
/// a value is used after it is made, so what uses one has been met, and
/// judged, by the time the walk comes to it.
fn find_dead(f: &Func, b: &Block, vars: &[VarInfo], used: &mut Ids, dead: &mut IdSet<InstrId>) {
    for i in b.instrs.iter().rev() {
        if i.result.is_some_and(|r| !used.contains(r.0)) && i.kind.class(f, vars) == Class::Pure {
            dead.insert(i.id);
            continue;
        }
        i.kind.each_use(&mut |v| {
            used.add(v.0);
        });
        if !i.kind.is_flat() {
            let nested: Vec<&Block> = i.kind.blocks().collect();
            for blk in nested.into_iter().rev() {
                find_dead(f, blk, vars, used, dead);
            }
        }
    }
}

fn prune(b: &mut Block, dead: &IdSet<InstrId>) {
    b.instrs.retain(|i| !dead.contains(&i.id));
    for i in &mut b.instrs {
        for blk in i.kind.blocks_mut() {
            prune(blk, dead);
        }
    }
}
