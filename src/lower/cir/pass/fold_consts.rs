// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2
//! `fold-consts`: `2 * 3` becomes `6`.

use super::{snapshot, walk, Edit, Pass, Remark};
use crate::lower::cir::ir::*;
use crate::syntax::span::Span;
use std::borrow::Cow;
use std::collections::VecDeque;

/// Folds a unary or binary operator over constants, only where the
/// interpreter cannot fail (`fold_binary`, `fold_unary`): integer `+ - *`
/// that do not overflow, comparisons of like constants, string `+`, `not`,
/// and `-` of a number.
/// The folded instruction keeps its id and its span.
///
/// Must not: fold an operation that raises (an overflow stays a runtime
/// E503 at its span; `/`, `%`, `..` and mixed numbers are never folded).
/// T4 checks every fold against `fold_binary` over the same operands.
pub struct FoldConsts;

impl Pass for FoldConsts {
    fn name(&self) -> &'static str {
        "fold-consts"
    }

    fn run(&self, m: &mut Edit<'_>) {
        for k in 0..m.funcs.len() {
            let f = &m.funcs[k];
            let mut known = vec![None; f.vals.len()];
            let mut folds = VecDeque::new();
            find(&f.body, &mut known, &mut folds);
            drop(known);
            if !folds.is_empty() {
                let body = m.body_mut(k);
                fold(body.block, &mut folds, body.vals);
            }
        }
    }

    fn run_remarking(&self, m: &mut Edit<'_>, remarks: &mut Vec<Remark>) {
        let before = snapshot(m);
        self.run(m);
        let mut folded = 0usize;
        let mut details: Vec<Remark> = Vec::new();
        for (f, after) in walk(m) {
            if let Some(b) = before.get(&after.id) {
                if b.kind_tag != "const" && after.kind_tag == "const" {
                    folded += 1;
                    let what = b.kind_tag;
                    let val = after
                        .const_text
                        .clone()
                        .unwrap_or_else(|| "a constant".to_string());
                    details.push(Remark {
                        pass: self.name(),
                        message: format!("fold-consts: folded {what} in {f} to const {val}"),
                        span: after.span,
                    });
                }
            }
        }
        remarks.push(Remark {
            pass: self.name(),
            message: match folded {
                0 => "fold-consts: nothing to fold".to_string(),
                1 => "fold-consts: folded 1 constant".to_string(),
                n => format!("fold-consts: folded {n} constants"),
            },
            span: Span::default(),
        });
        remarks.extend(details);
    }
}

/// What folds in `b` and in the blocks inside it, in the order it stands,
/// with what each becomes. `known` is, by a value's id, the constant it
/// is or folds to.
fn find<'a>(
    b: &'a Block,
    known: &mut [Option<Cow<'a, Const>>],
    folds: &mut VecDeque<(InstrId, Const)>,
) {
    for i in &b.instrs {
        for blk in i.kind.blocks() {
            find(blk, known, folds);
        }
        let of = |v: &ValueId| known.get(v.0 as usize)?.as_deref();
        let folded = match &i.kind {
            Kind::Const(c) => {
                if let Some(k) = i.result.and_then(|r| known.get_mut(r.0 as usize)) {
                    *k = Some(Cow::Borrowed(c));
                }
                continue;
            }
            Kind::Unary(op, x) => of(x).and_then(|x| fold_unary(*op, x)),
            Kind::Binary(op, a, b) => match (of(a), of(b)) {
                (Some(x), Some(y)) => fold_binary(*op, x, y),
                _ => None,
            },
            _ => continue,
        };
        if let (Some(c), Some(r)) = (folded, i.result) {
            if let Some(k) = known.get_mut(r.0 as usize) {
                *k = Some(Cow::Owned(c.clone()));
                folds.push_back((i.id, c));
            }
        }
    }
}

/// Make each of `folds` the constant it becomes. They are met in the order
/// they were found in.
fn fold(b: &mut Block, folds: &mut VecDeque<(InstrId, Const)>, vals: &mut [ValueInfo]) {
    for i in &mut b.instrs {
        for blk in i.kind.blocks_mut() {
            fold(blk, folds, vals);
        }
        if folds.front().is_some_and(|(id, _)| *id == i.id) {
            if let (Some((_, c)), Some(r)) = (folds.pop_front(), i.result) {
                vals[r.0 as usize].ty = c.ty();
                i.kind = Kind::Const(c);
            }
        }
    }
}
