// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2
//! Which slots are constants, wherever they are read.
//!
//! `stick MOD = 1000003` stands at the top of a script, and its functions
//! read it. Each of them captured the slot for it: it was made as a closure
//! over a value the text says, read that through the closure at every use,
//! and could not be called by its index ([`super::free`]), only through the
//! value that holds the closure. So a function pays for a name what it
//! would pay for a variable.
//!
//! A `stick` never changes once it is declared. Where its declaration gives
//! it a constant, every read of it is that constant: one the text says, or
//! one that comes of such by an operator that cannot fail ([`fold_binary`],
//! [`fold_unary`]), other such slots among its operands. A function that
//! read nothing else from outside then captures nothing.
//!
//! **No read comes before the declaration.** The interpreter looks a name up
//! as it runs, and one that is not declared yet is an error or another
//! variable further out. The lowering refuses a script where that could
//! happen, by what each function captures (`Lowerer::early_use`,
//! `Lowerer::resolve`), and it has done so when this runs. So this comes
//! after the whole script is lowered, and not where a name is resolved.
//!
//! **A long text stays where it is.** Each function has its constants in a
//! table of its own, so a text would be in the module once for each function
//! that reads it. One of more than [`MOST_TEXT`] bytes is captured as before.

use std::borrow::Cow;

use super::ir::*;

/// The bytes of the longest text that is put where it is read.
const MOST_TEXT: usize = 64;

/// Put the constants of `m`'s slots where functions around which they are
/// declared read them. The captures are not looked at: what is captured is
/// worked out after this ([`super::free::drop_known`]).
pub(super) fn put_where_read(m: &mut Module) {
    // The functions that own a slot this can be about.
    let mut owns = vec![false; m.funcs.len()];
    let captured = m.vars.iter().filter(|v| v.captured && !v.mutable);
    for owner in captured.map(|v| v.owner.0 as usize) {
        if let Some(own) = owns.get_mut(owner) {
            *own = true;
        }
    }
    if !owns.contains(&true) {
        return;
    }
    let mut found = Found {
        vars: &m.vars,
        slots: vec![None; m.vars.len()],
        values: Vec::new(),
    };
    // A function has a higher number than the ones around it, so what it can
    // read is known when it is looked at.
    for (f, _) in m.funcs.iter().zip(owns).filter(|(_, owns)| *owns) {
        found.values.clear();
        found.values.resize(f.vals.len(), None);
        found.look(&f.body);
    }
    let short = |c: &Cow<Const>| !matches!(&**c, Const::Str(s) if s.len() > MOST_TEXT);
    let slots = found.slots.into_iter();
    let known: Vec<Option<Const>> = slots
        .map(|slot| slot.filter(short).map(Cow::into_owned))
        .collect();
    let is_known = |v: &VarId| known.get(v.0 as usize).is_some_and(Option::is_some);
    for f in &mut m.funcs {
        if f.captures.iter().any(is_known) {
            put(&mut f.body, &known, &mut f.vals);
        }
    }
}

struct Found<'m> {
    vars: &'m [VarInfo],
    /// The constant that the declaration of a slot gives it. A slot has one:
    /// a name that is declared twice in a scope is refused.
    slots: Vec<Option<Cow<'m, Const>>>,
    /// By a value's number in the function that is looked at: the constant it
    /// is.
    values: Vec<Option<Cow<'m, Const>>>,
}

impl<'m> Found<'m> {
    /// Take in what the instructions of `b` give and declare, in their order.
    fn look(&mut self, b: &'m Block) {
        for i in &b.instrs {
            let value = match &i.kind {
                Kind::Const(c) => Some(Cow::Borrowed(c)),
                Kind::Load(v) => self.slots.get(v.0 as usize).cloned().flatten(),
                Kind::Unary(op, x) => {
                    let folded = self.value(*x).and_then(|x| fold_unary(*op, x));
                    folded.map(Cow::Owned)
                }
                Kind::Binary(op, x, y) => {
                    let both = self.value(*x).zip(self.value(*y));
                    both.and_then(|(x, y)| fold_binary(*op, x, y))
                        .map(Cow::Owned)
                }
                Kind::Decl(v, x) => {
                    self.declare(*v, *x);
                    None
                }
                _ => None,
            };
            if let (Some(c), Some(r)) = (value, i.result) {
                if let Some(known) = self.values.get_mut(r.0 as usize) {
                    *known = Some(c);
                }
            }
            for inside in i.kind.blocks() {
                self.look(inside);
            }
        }
    }

    fn value(&self, v: ValueId) -> Option<&Const> {
        self.values.get(v.0 as usize)?.as_deref()
    }

    fn declare(&mut self, v: VarId, x: ValueId) {
        let n = v.0 as usize;
        let given = self.values.get(x.0 as usize).cloned().flatten();
        let mutable = self.vars.get(n).is_none_or(|v| v.mutable);
        if let Some(slot) = self.slots.get_mut(n).filter(|_| !mutable) {
            debug_assert!(slot.is_none(), "a slot is declared once");
            *slot = given;
        }
    }
}

/// Each read of a slot that is a constant becomes that constant.
fn put(b: &mut Block, known: &[Option<Const>], vals: &mut [ValueInfo]) {
    for i in &mut b.instrs {
        if let Kind::Load(v) = &i.kind {
            if let Some(Some(c)) = known.get(v.0 as usize) {
                if let Some(value) = i.result.and_then(|r| vals.get_mut(r.0 as usize)) {
                    value.ty = c.ty();
                }
                i.kind = Kind::Const(c.clone());
            }
        }
        for inside in i.kind.blocks_mut() {
            put(inside, known, vals);
        }
    }
}
