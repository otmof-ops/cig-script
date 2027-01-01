// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2
//! Lowering a checked program to CIR, statement by statement as the
//! interpreter evaluates it (eval.rs in CigScript): the right-hand side of
//! an assignment before its target, a call's callee before its arguments,
//! every `pull` of a block hoisted to the block's head, `?.` evaluating
//! nothing after a null subject, a `burn`'s label before its region.
//! A step mark opens every statement but a `pull`, and every loop body,
//! where the interpreter's `tick` counts.

use super::effects::kind_of;
use super::finally::Written;
use super::ir::*;
use crate::lower::ids::{IdMap, New as _};
use crate::stdlib::{self, Member, Named};
use crate::syntax::ast::{self, AssignTarget, BinOp, Expr, ExprKind, LambdaBody, Stmt, StrPiece};
use crate::syntax::span::Span;
use std::collections::HashMap;

pub type Error = String;

/// A name in a scope. A name is allocated when its block is entered and
/// declared when its statement runs. Until then it is invisible to the
/// block's own straight-line code, and visible to a function body, which
/// runs later (the interpreter's closures resolve names when they run).
#[derive(Clone, Copy)]
struct Entry {
    var: VarId,
    pull: Option<FuncId>,
    wait: Wait,
}

/// Where an allocated name stands. The interpreter looks a name up as the
/// script runs: a function that reads a name before the name's declaration
/// has run finds the next one out, or none (E501). A slot has no such
/// answer, so a function may capture a name that is not declared yet only
/// where it cannot run before the declaration; anything else is refused
/// ([`Fail::Refused`]) and the script runs on the tree-walker.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wait {
    /// Declared.
    No,
    /// Its block's pulls are being lowered. A pull runs when something
    /// calls it; whether that can be before this declaration is judged
    /// once all of them are lowered (`Lowerer::early_use`).
    Hoist,
    /// Not declared yet, and its block's statements are being lowered: a
    /// function made now could run before the declaration does.
    Later,
    /// Its own declaration is being lowered and the value is a function
    /// literal: that function cannot run before the declaration is done.
    Binding,
}

/// Why a script has no module.
#[derive(Debug)]
pub enum Fail {
    /// The checker let through something the lowering cannot place: a bug.
    Bug(String),
    /// The script is one the lowering does not take: what, and where.
    Refused(String, Span),
}

/// Where one of a block's pulls is made.
struct Made {
    /// The pull, by its place among the block's.
    pull: usize,
    /// The statement of the block its closure goes after; `None` for the
    /// block's head.
    after: Option<usize>,
}

/// The order a block's pulls are made in: a pull after those it names, but
/// for a ring of pulls that name each other, which are made as they are
/// met. `names` is the pulls each names, `need` the last declaration of
/// the block each waits for, those of the pulls it names among them, so a
/// pull never goes before one it names.
fn making_order(names: &[Vec<usize>], need: &[Option<(usize, VarId)>]) -> Vec<Made> {
    let mut order = Vec::with_capacity(names.len());
    let mut met = vec![false; names.len()];
    // Depth first, a pull after what it names; the stack holds a pull and
    // how many of its names are done.
    let mut stack: Vec<(usize, usize)> = Vec::new();
    for first in 0..names.len() {
        if met.get(first).copied().unwrap_or(true) {
            continue;
        }
        stack.push((first, 0));
        met[first] = true;
        while let Some((pull, done)) = stack.last_mut() {
            let next = names.get(*pull).and_then(|n| n.get(*done)).copied();
            *done += 1;
            match next {
                Some(q) if !met.get(q).copied().unwrap_or(true) => {
                    met[q] = true;
                    stack.push((q, 0));
                }
                Some(_) => {}
                None => {
                    let pull = *pull;
                    stack.pop();
                    order.push(Made {
                        pull,
                        after: need.get(pull).copied().flatten().map(|(at, _)| at),
                    });
                }
            }
        }
    }
    order
}

struct Builder {
    id: FuncId,
    scopes: Vec<HashMap<String, Entry>>,
    vals: Vec<ValueInfo>,
    captures: Vec<VarId>,
    /// The tries around the statement, the innermost last.
    tries: Vec<OpenTry>,
    /// For each loop around it, how many of them are around the loop.
    loops: Vec<usize>,
    /// How many burns are around it.
    burns: usize,
}

/// A `try` whose body, `ashtray` or errors' `finally` is being lowered.
struct OpenTry {
    id: TryId,
    /// Each way that leaves it gets a copy of its `finally` ([`super::finally`]).
    is_written: bool,
}

impl Builder {
    fn of(id: FuncId, scopes: Vec<HashMap<String, Entry>>) -> Builder {
        Builder {
            id,
            scopes,
            vals: Vec::new(),
            captures: Vec::new(),
            tries: Vec::new(),
            loops: Vec::new(),
            burns: 0,
        }
    }
}

struct Lowerer {
    file: String,
    funcs: Vec<Option<Func>>,
    vars: Vec<VarInfo>,
    next_instr: u32,
    next_region: u32,
    next_try: u32,
    /// Which `finally`s have a copy for each way out of their `try`.
    written: Written,
    stack: Vec<Builder>,
    /// Set when the lowering stops because it does not take the script
    /// (not because it found its own bug): what, and where.
    refused: Option<(String, Span)>,
}

enum Name {
    Var(VarId, Option<FuncId>),
    Prelude,
}

/// Lower a program that has passed the checker.
pub fn lower(program: &ast::Program, file: &str) -> Result<Module, Fail> {
    let mut l = Lowerer {
        file: file.to_string(),
        funcs: vec![None],
        vars: Vec::new(),
        next_instr: 0,
        next_region: 0,
        next_try: 0,
        written: Written::default(),
        stack: Vec::new(),
        refused: None,
    };
    let span = program
        .body
        .first()
        .map(|s| s.span())
        .unwrap_or(Span::new(0, 0, 1, 1));
    let span = Span::new(span.start, span.end, span.line.max(1), span.col.max(1));
    l.stack.push(Builder::of(FuncId(0), Vec::new()));
    let mut body = Block::default();
    if let Err(e) = l.block(&program.body, &mut body, None) {
        return Err(match l.refused.take() {
            Some((what, at)) => Fail::Refused(what, at),
            None => Fail::Bug(e),
        });
    }
    let b = l.stack.pop().expect("main");
    l.funcs[0] = Some(Func {
        id: FuncId(0),
        kind: FuncKind::Main,
        name: None,
        params: Vec::new(),
        captures: Vec::new(),
        requires_burn: false,
        vals: b.vals,
        body,
        span,
    });
    let mut m = Module {
        file: l.file,
        funcs: l
            .funcs
            .into_iter()
            .map(|f| f.expect("every func is finished"))
            .collect(),
        vars: l.vars,
        next_instr: l.next_instr,
        next_region: l.next_region,
    };
    // A function that reads a constant's slot has the constant, and does not
    // capture the slot for it ([`super::constants`]).
    super::constants::put_where_read(&mut m);
    // A pull that needs no closure is called by its index: the captures
    // that only handed such a pull's slot down are gone before anything
    // reads them ([`super::free`]).
    super::free::drop_known(&mut m)?;
    let flags = super::verify::requires_burn(&m);
    for (f, flag) in m.funcs.iter_mut().zip(flags) {
        f.requires_burn = flag && f.kind != FuncKind::Main;
    }
    Ok(m)
}

impl Lowerer {
    fn cur(&mut self) -> &mut Builder {
        self.stack.last_mut().expect("a function is being built")
    }

    fn new_var(&mut self, name: &str, mutable: bool, span: Span) -> VarId {
        let id = VarId(self.vars.len() as u32);
        let owner = self.stack.last().expect("a function").id;
        self.vars.push(VarInfo {
            name: name.to_string(),
            mutable,
            owner,
            captured: false,
            span: fix(span),
        });
        id
    }

    fn emit(&mut self, out: &mut Block, span: Span, kind: Kind, ty: Option<Ty>) -> Option<ValueId> {
        self.next_instr += 1;
        let id = InstrId(self.next_instr);
        let result = ty.map(|ty| {
            let b = self.cur();
            let v = ValueId(b.vals.len() as u32);
            b.vals.push(ValueInfo { ty, def: id });
            v
        });
        out.instrs.push(Instr {
            id,
            span: fix(span),
            result,
            kind,
        });
        result
    }

    fn value(&mut self, out: &mut Block, span: Span, kind: Kind, ty: Ty) -> ValueId {
        self.emit(out, span, kind, Some(ty)).expect("a result")
    }

    fn konst(&mut self, out: &mut Block, span: Span, c: Const) -> ValueId {
        let ty = match &c {
            Const::Null => Ty::Null,
            Const::Bool(_) => Ty::Bool,
            Const::Int(_) => Ty::Int,
            Const::Float(_) => Ty::Float,
            Const::Str(_) => Ty::Str,
        };
        self.value(out, span, Kind::Const(c), ty)
    }

    /// The body of a loop.
    fn turns(
        &mut self,
        stmts: &[Stmt],
        out: &mut Block,
        pre: Option<(&str, VarId)>,
    ) -> Result<(), Error> {
        let around = self.cur().tries.len();
        self.cur().loops.push(around);
        self.block(stmts, out, pre)?;
        self.cur().loops.pop();
        Ok(())
    }

    /// A `break` or a `continue` leaves the tries in its loop.
    fn leaves_the_turn(&mut self, out: &mut Block, span: Span) {
        let around = self.cur().loops.last().copied().unwrap_or(0);
        self.leaves_tries(out, span, around);
    }

    /// The way that goes on behind this leaves all tries but the first ones, `around` of
    /// them. If one of them has its `finally` written out, it says so of each.
    fn leaves_tries(&mut self, out: &mut Block, span: Span, around: usize) {
        let left = self.cur().tries.get(around..).unwrap_or_default();
        if left.iter().any(|open| open.is_written) {
            let ids: Vec<TryId> = left.iter().rev().map(|open| open.id).collect();
            for of in ids {
                self.emit(out, span, Kind::LeaveTry { of, run: None }, None);
            }
        }
    }

    /// The body or the `ashtray` of the `try` `id`, in `out`: it's left at the end, if the
    /// run comes there.
    fn comes_to_its_end(&mut self, out: &mut Block, id: TryId, is_written: bool, span: Span) {
        let ends = out.instrs.last().is_some_and(|i| i.kind.is_terminator());
        if is_written && !ends {
            self.emit(out, span, Kind::LeaveTry { of: id, run: None }, None);
        }
    }

    /// Each place in `into` where the `try` `id` is left gets its own copy of the `finally`:
    /// lowered again, as if it stood where the `try` ends. The names in it are the ones that
    /// can be seen there, and its ways out leave what is around the `try`.
    fn write_out(&mut self, finally: &[Stmt], id: TryId, into: &mut Block) -> Result<(), Error> {
        for i in &mut into.instrs {
            match &mut i.kind {
                Kind::LeaveTry { of, run } if *of == id => {
                    let mut copy = Block::default();
                    self.block(finally, &mut copy, None)?;
                    *run = Some(copy);
                }
                kind => {
                    for inner in kind.blocks_mut() {
                        self.write_out(finally, id, inner)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Stop the lowering because it does not take this script. The error
    /// the caller sees is [`Fail::Refused`].
    fn refuse(&mut self, what: String, at: Span) -> Error {
        self.refused.get_or_insert((what, fix(at)));
        String::new()
    }

    /// Resolve a name: this function's declared scopes, then enclosing
    /// functions' (declared, or not yet declared where the function being
    /// lowered cannot run before the declaration: a capture), then the
    /// prelude.
    fn resolve(&mut self, name: &str) -> Result<Name, Error> {
        let depth = self.stack.len();
        for level in (0..depth).rev() {
            let own = level == depth - 1;
            let found = self.stack[level].scopes.iter().rev().find_map(|s| {
                s.get(name)
                    .copied()
                    .filter(|e| !(own && e.wait != Wait::No))
            });
            if let Some(e) = found {
                if !own && e.wait == Wait::Later {
                    // The function being lowered was made by a statement
                    // that runs before this name's declaration: it could
                    // run before it too, and the interpreter would then
                    // look the name up further out.
                    let at = self.vars[e.var.0 as usize].span;
                    return Err(self.refuse(
                        format!(
                            "`{name}` is declared at line {}, after a function that reads it is made; a name read before its declaration is looked up as the script runs, which only the tree-walker does",
                            at.line
                        ),
                        at,
                    ));
                }
                if !own {
                    // A capture: every function between owner and user carries it.
                    self.vars[e.var.0 as usize].captured = true;
                    for b in &mut self.stack[level + 1..] {
                        if !b.captures.contains(&e.var) {
                            b.captures.push(e.var);
                        }
                    }
                }
                return Ok(Name::Var(e.var, e.pull));
            }
        }
        // `args` is every script's, and is no name of the prelude's own.
        if name == "args" || stdlib::is_prelude_name(name) {
            return Ok(Name::Prelude);
        }
        Err(format!(
            "`{name}` does not resolve (the checker let it through)"
        ))
    }

    /// A block: its declarations allocated (pending), its pulls hoisted,
    /// then each statement in order. `pre` declares names first (a loop
    /// variable, a catch variable, a burn's state).
    fn block(
        &mut self,
        stmts: &[Stmt],
        out: &mut Block,
        pre: Option<(&str, VarId)>,
    ) -> Result<(), Error> {
        self.cur().scopes.push(HashMap::new());
        if let Some((name, var)) = pre {
            self.cur().scopes.last_mut().expect("pushed").insert(
                name.to_string(),
                Entry {
                    var,
                    pull: None,
                    wait: Wait::No,
                },
            );
        }
        // Allocate what this block declares, so a hoisted pull's body can
        // name it.
        for s in stmts {
            let (name, mutable, span) = match s {
                Stmt::Declare {
                    name,
                    mutable,
                    span,
                    ..
                } => (name, *mutable, *span),
                Stmt::Chain(c) => (&c.name, false, c.span),
                Stmt::Pull(f) => (&f.name, false, f.span),
                _ => continue,
            };
            if self.cur().scopes.last().expect("pushed").contains_key(name) {
                // E306 in the interpreter; the checker refuses it first.
                return Err(format!("`{name}` is declared twice in one scope"));
            }
            let var = self.new_var(name, mutable, span);
            self.cur().scopes.last_mut().expect("pushed").insert(
                name.clone(),
                Entry {
                    var,
                    pull: None,
                    wait: Wait::Hoist,
                },
            );
        }
        // Hoist: every pull is a closure declared at the block's head.
        let pulls: Vec<&ast::FnDecl> = stmts
            .iter()
            .filter_map(|s| match s {
                Stmt::Pull(f) => Some(f),
                _ => None,
            })
            .collect();
        // The pulls' entries are declared before their bodies are lowered,
        // so pulls can call each other (and themselves).
        let mut planned = Vec::new();
        for f in &pulls {
            let fid = FuncId(self.funcs.len() as u32);
            self.funcs.push(None);
            let e = self
                .cur()
                .scopes
                .last_mut()
                .expect("pushed")
                .get_mut(&f.name)
                .expect("allocated");
            e.pull = Some(fid);
            e.wait = Wait::No;
            planned.push((f, fid, e.var));
        }
        let hoisted: Vec<(&ast::FnDecl, FuncId, VarId)> = planned
            .iter()
            .map(|(f, fid, var)| (**f, *fid, *var))
            .collect();
        for (f, fid, _) in planned {
            self.func(
                fid,
                FuncKind::Pull,
                Some(f.name.clone()),
                &f.params,
                FnBody::Block(&f.body.stmts),
                f.span,
            )?;
        }
        // The pulls are lowered: can one of them run before a declaration
        // it reads? Then the statements, during which a function made
        // before a declaration may no longer capture it. A pull is made
        // where the last declaration it reads has run: nothing names it
        // before that, so nothing can tell, and what it captures has its
        // value by then ([`super::shared`]).
        let made = self.early_use(stmts, &hoisted)?;
        for e in self.cur().scopes.last_mut().expect("pushed").values_mut() {
            if e.wait == Wait::Hoist {
                e.wait = Wait::Later;
            }
        }
        self.make_pulls(&hoisted, &made, |after| after.is_none(), out);
        let head = out.instrs.len();
        for (at, s) in stmts.iter().enumerate() {
            self.stmt(s, out)?;
            if out.instrs.last().is_some_and(|i| i.kind.is_terminator()) {
                // What stands after this never runs and is not lowered,
                // the declarations some pulls wait for among it. Nothing
                // that runs names such a pull, but its body and the
                // bodies that name it are lowered, and a function has to
                // be made somewhere: at the head.
                let rest = out.instrs.split_off(head);
                self.make_pulls(&hoisted, &made, |after| after >= Some(at), out);
                out.instrs.extend(rest);
                break;
            }
            self.make_pulls(&hoisted, &made, |after| after == Some(at), out);
        }
        self.cur().scopes.pop();
        Ok(())
    }

    fn func(
        &mut self,
        fid: FuncId,
        kind: FuncKind,
        name: Option<String>,
        params: &[String],
        body: FnBody,
        span: Span,
    ) -> Result<(), Error> {
        self.stack.push(Builder::of(fid, vec![HashMap::new()]));
        let mut ps = Vec::new();
        for p in params {
            let v = self.new_var(p, true, span);
            self.cur().scopes[0].insert(
                p.clone(),
                Entry {
                    var: v,
                    pull: None,
                    wait: Wait::No,
                },
            );
            ps.push(v);
        }
        let mut block = Block::default();
        match body {
            FnBody::Block(stmts) => self.block(stmts, &mut block, None)?,
            FnBody::Expr(e) => {
                let v = self.expr(e, &mut block)?;
                self.emit(&mut block, e.span, Kind::Ret(v), None);
            }
        }
        if !block.instrs.last().is_some_and(|i| i.kind.is_terminator()) {
            let n = self.konst(&mut block, span, Const::Null);
            self.emit(&mut block, span, Kind::Ret(n), None);
        }
        let b = self.stack.pop().expect("pushed");
        self.funcs[fid.0 as usize] = Some(Func {
            id: fid,
            kind,
            name,
            params: ps,
            captures: b.captures,
            requires_burn: false,
            vals: b.vals,
            body: block,
            span: fix(span),
        });
        Ok(())
    }

    /// Mark an allocated name of the current function declared.
    fn declare(&mut self, name: &str) -> Result<VarId, Error> {
        for s in self.cur().scopes.iter_mut().rev() {
            if let Some(e) = s.get_mut(name) {
                e.wait = Wait::No;
                return Ok(e.var);
            }
        }
        Err(format!("`{name}` was declared without being allocated"))
    }

    /// Can a pull of this block run before a declaration it reads? A pull
    /// is hoisted, so it may capture any name its block declares; that is
    /// right as long as nothing calls it before the name's statement has
    /// run. So: for each pull, the last of the block's declarations it
    /// reads, itself or through the block's other pulls it names; and no
    /// statement up to and including that declaration may name the pull.
    /// Naming is enough to refuse (the pull may be called, passed on or
    /// kept there): what is refused runs on the tree-walker, as written.
    ///
    /// Comes back with the order the pulls are to be made in: each with
    /// the statement its closure goes after, the block's head for one
    /// that reads no declaration of the block. A pull another names comes
    /// before it, wherever the two do not name each other in a ring, so
    /// that the other captures it made.
    fn early_use(
        &mut self,
        stmts: &[Stmt],
        pulls: &[(&ast::FnDecl, FuncId, VarId)],
    ) -> Result<Vec<Made>, Error> {
        if pulls.is_empty() {
            return Ok(Vec::new());
        }
        // Where each name this block declares is declared.
        let mut declared_at: IdMap<VarId, usize> = IdMap::new();
        {
            let scope = self.cur().scopes.last().expect("pushed");
            for (i, s) in stmts.iter().enumerate() {
                let name = match s {
                    Stmt::Declare { name, .. } => name,
                    Stmt::Chain(c) => &c.name,
                    _ => continue,
                };
                if let Some(e) = scope.get(name) {
                    declared_at.insert(e.var, i);
                }
            }
        }
        let index: IdMap<VarId, usize> = pulls
            .iter()
            .enumerate()
            .map(|(i, (_, _, var))| (*var, i))
            .collect();
        // What each pull reads of this block: the last declaration it
        // needs, and the block's pulls it names.
        let mut need: Vec<Option<(usize, VarId)>> = Vec::with_capacity(pulls.len());
        let mut names: Vec<Vec<usize>> = Vec::with_capacity(pulls.len());
        for (_, fid, _) in pulls {
            let captures = &self.funcs[fid.0 as usize]
                .as_ref()
                .expect("the pull is lowered")
                .captures;
            need.push(
                captures
                    .iter()
                    .filter_map(|v| declared_at.get(v).map(|i| (*i, *v)))
                    .max(),
            );
            names.push(
                captures
                    .iter()
                    .filter_map(|v| index.get(v).copied())
                    .collect(),
            );
        }
        // A pull needs what the pulls it names need.
        loop {
            let mut changed = false;
            for p in 0..pulls.len() {
                for &q in &names[p] {
                    if need[q] > need[p] {
                        need[p] = need[q];
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
        let made = making_order(&names, &need);
        let Some(last) = need.iter().flatten().map(|(i, _)| *i).max() else {
            return Ok(made);
        };
        for (k, s) in stmts.iter().enumerate().take(last + 1) {
            if matches!(s, Stmt::Pull(_)) {
                continue;
            }
            let mut named = std::collections::HashSet::new();
            super::names::in_stmt(s, &mut named);
            for (p, (f, _, _)) in pulls.iter().enumerate() {
                let Some((d, var)) = need[p] else { continue };
                if k <= d && named.contains(f.name.as_str()) {
                    let info = &self.vars[var.0 as usize];
                    let (name, at) = (info.name.clone(), info.span);
                    return Err(self.refuse(
                        format!(
                            "`{name}` is declared at line {}, after `{}` can first run (line {}); a name read before its declaration is looked up as the script runs, which only the tree-walker does",
                            at.line,
                            f.name,
                            s.span().line
                        ),
                        at,
                    ));
                }
            }
        }
        Ok(made)
    }

    /// Make the pulls whose place ([`Made::after`]) is one `here` takes,
    /// in the order [`Lowerer::early_use`] gave.
    fn make_pulls(
        &mut self,
        pulls: &[(&ast::FnDecl, FuncId, VarId)],
        made: &[Made],
        here: impl Fn(Option<usize>) -> bool,
        out: &mut Block,
    ) {
        for m in made.iter().filter(|m| here(m.after)) {
            if let Some((f, fid, var)) = pulls.get(m.pull) {
                let c = self.value(out, f.span, Kind::Closure(*fid), Ty::Func);
                self.emit(out, f.span, Kind::Decl(*var, c), None);
            }
        }
    }

    fn stmt(&mut self, s: &Stmt, out: &mut Block) -> Result<(), Error> {
        // The interpreter counts a step as each statement starts, before
        // it evaluates anything (eval.rs `exec`); a `pull` is hoisted and
        // never runs as a statement, so it counts nothing.
        if !matches!(s, Stmt::Pull(_)) {
            self.emit(out, s.span(), Kind::Step(StepSite::Stmt), None);
        }
        match s {
            Stmt::Declare {
                name, value, span, ..
            } => {
                // A function literal bound to a name may read that name: it
                // cannot run before this declaration is done.
                if matches!(value.kind, ExprKind::Lambda { .. }) {
                    for s in self.cur().scopes.iter_mut().rev() {
                        if let Some(e) = s.get_mut(name) {
                            if e.wait == Wait::Later {
                                e.wait = Wait::Binding;
                            }
                            break;
                        }
                    }
                }
                let v = self.expr(value, out)?;
                let var = self.declare(name)?;
                self.emit(out, *span, Kind::Decl(var, v), None);
            }
            Stmt::Assign {
                target,
                op,
                value,
                span,
            } => {
                // The value first, then the target (eval.rs).
                let v = self.expr(value, out)?;
                match target {
                    AssignTarget::Var(name, _) => {
                        let Name::Var(var, _) = self.resolve(name)? else {
                            return Err(format!("assignment to the prelude name `{name}`"));
                        };
                        let stored = match op.computes() {
                            None => v,
                            Some(bop) => {
                                let old = self.value(out, *span, Kind::Load(var), Ty::Dynamic);
                                self.value(out, *span, Kind::Binary(bop, old, v), Ty::Dynamic)
                            }
                        };
                        self.emit(out, *span, Kind::Store(var, stored), None);
                    }
                    AssignTarget::Index { object, index } => {
                        let obj = self.expr(object, out)?;
                        let idx = self.expr(index, out)?;
                        self.emit(
                            out,
                            *span,
                            Kind::SetIndex {
                                obj,
                                idx,
                                op: *op,
                                val: v,
                                obj_at: fix(object.span),
                                idx_at: fix(index.span),
                            },
                            None,
                        );
                    }
                    AssignTarget::Member { object, name, .. } => {
                        let obj = self.expr(object, out)?;
                        self.emit(
                            out,
                            *span,
                            Kind::SetMember {
                                obj,
                                name: name.clone(),
                                op: *op,
                                val: v,
                                obj_at: fix(object.span),
                            },
                            None,
                        );
                    }
                }
            }
            Stmt::Pull(_) => {}
            Stmt::Chain(c) => {
                let mut steps = Vec::new();
                for e in &c.steps {
                    let hint = match &e.kind {
                        ExprKind::Ident(n) => Some(n.clone()),
                        ExprKind::Member { name, .. } => Some(name.clone()),
                        _ => None,
                    };
                    let v = self.expr(e, out)?;
                    steps.push((hint, v, fix(e.span)));
                }
                let var = self.declare(&c.name)?;
                self.emit(out, c.span, Kind::MakeChain { name: var, steps }, None);
            }
            Stmt::Pack(p) => {
                let mut vs = Vec::new();
                for r in &p.roots {
                    vs.push(self.expr(r, out)?);
                }
                self.emit(out, p.span, Kind::PackDecl(vs), None);
            }
            Stmt::Snuff { value, span } => {
                let v = match value {
                    Some(e) => self.expr(e, out)?,
                    None => self.konst(out, *span, Const::Null),
                };
                self.leaves_tries(out, *span, 0);
                self.emit(out, *span, Kind::Ret(v), None);
            }
            Stmt::Exhale { values, span } => {
                let mut vs = Vec::new();
                for e in values {
                    vs.push(self.expr(e, out)?);
                }
                self.emit(out, *span, Kind::Exhale(vs), None);
            }
            Stmt::Cough { value, span } => {
                let v = self.expr(value, out)?;
                self.emit(out, *span, Kind::Throw(v), None);
            }
            Stmt::If {
                branches,
                otherwise,
                span,
            } => self.if_chain(branches, otherwise.as_ref(), *span, out)?,
            Stmt::While { cond, body, span } => {
                let mut c = Block::default();
                let cv = self.expr(cond, &mut c)?;
                self.emit(&mut c, cond.span, Kind::Yield(cv), None);
                // One step per iteration, once the condition held.
                let mut b = Block::default();
                self.emit(&mut b, *span, Kind::Step(StepSite::Iter), None);
                self.turns(&body.stmts, &mut b, None)?;
                self.emit(out, *span, Kind::Loop { cond: c, body: b }, None);
            }
            Stmt::For {
                var,
                iter,
                body,
                span,
            } => {
                let it = self.expr(iter, out)?;
                let v = self.new_var(var, true, *span);
                // One step per item, before the body.
                let mut b = Block::default();
                self.emit(&mut b, *span, Kind::Step(StepSite::Iter), None);
                self.turns(&body.stmts, &mut b, Some((var, v)))?;
                self.emit(
                    out,
                    *span,
                    Kind::ForEach {
                        iter: it,
                        var: v,
                        body: b,
                    },
                    None,
                );
            }
            Stmt::Break(span) => {
                self.leaves_the_turn(out, *span);
                self.emit(out, *span, Kind::Break, None);
            }
            Stmt::Continue(span) => {
                self.leaves_the_turn(out, *span);
                self.emit(out, *span, Kind::Continue, None);
            }
            Stmt::Try {
                body,
                catch_var,
                handler,
                finally,
                span,
            } => {
                self.next_try += 1;
                let id = TryId(self.next_try);
                // A burn around it is closed by whoever leaves the function or a loop.
                let its = finally.as_ref().filter(|_| self.cur().burns == 0);
                let written = its.filter(|f| self.written.is(body, handler.as_ref(), f));
                let is_written = written.is_some();
                self.cur().tries.push(OpenTry { id, is_written });
                let mut b = Block::default();
                self.block(&body.stmts, &mut b, None)?;
                self.comes_to_its_end(&mut b, id, is_written, *span);
                let mut catch = match handler {
                    Some(h) => {
                        let var = catch_var
                            .as_ref()
                            .map(|n| (n.as_str(), self.new_var(n, false, *span)));
                        let mut hb = Block::default();
                        self.block(&h.stmts, &mut hb, var)?;
                        self.comes_to_its_end(&mut hb, id, is_written, *span);
                        Some((var.map(|v| v.1), hb))
                    }
                    None => None,
                };
                let finally = match finally {
                    Some(f) => {
                        let mut fb = Block::default();
                        self.block(&f.stmts, &mut fb, None)?;
                        Some(fb)
                    }
                    None => None,
                };
                self.cur().tries.pop();
                if let Some(written) = written {
                    self.write_out(&written.stmts, id, &mut b)?;
                    if let Some((_, hb)) = &mut catch {
                        self.write_out(&written.stmts, id, hb)?;
                    }
                }
                self.emit(
                    out,
                    *span,
                    Kind::Try {
                        id,
                        body: b,
                        catch,
                        finally,
                    },
                    None,
                );
            }
            Stmt::Burn {
                class,
                state,
                label,
                body,
                unburn,
                unburn_src,
                span,
            } => {
                // The label is evaluated before the region, outside it.
                let label_at = label.as_ref().map(|e| e.span);
                let label = match label {
                    Some(e) => Some(self.expr(e, out)?),
                    None => None,
                };
                self.next_region += 1;
                let region = RegionId(self.next_region);
                let state_var = state
                    .as_ref()
                    .map(|n| (n.as_str(), self.new_var(n, false, *span)));
                self.cur().burns += 1;
                let mut b = Block::default();
                self.block(&body.stmts, &mut b, state_var)?;
                let compensate = match unburn {
                    Some(u) => {
                        let mut ub = Block::default();
                        self.block(&u.stmts, &mut ub, state_var)?;
                        Some(ub)
                    }
                    None => None,
                };
                self.cur().burns -= 1;
                let node = BurnNode {
                    region,
                    class: *class,
                    state: state_var.map(|s| s.1),
                    label,
                    body: b,
                    compensate,
                    unburn_src: unburn_src.clone(),
                    unburn_at: unburn.as_ref().map(|u| u.span),
                    label_at,
                };
                self.emit(out, *span, Kind::Burn(Box::new(node)), None);
            }
            Stmt::Expr(e) => {
                self.expr(e, out)?;
            }
        }
        Ok(())
    }

    fn if_chain(
        &mut self,
        branches: &[(Expr, ast::Block)],
        otherwise: Option<&ast::Block>,
        span: Span,
        out: &mut Block,
    ) -> Result<(), Error> {
        let Some(((cond, then), rest)) = branches.split_first() else {
            if let Some(o) = otherwise {
                // Only reached through a recursion with no branches left.
                self.block(&o.stmts, out, None)?;
            }
            return Ok(());
        };
        let c = self.expr(cond, out)?;
        let mut t = Block::default();
        self.block(&then.stmts, &mut t, None)?;
        let other = if !rest.is_empty() {
            let mut o = Block::default();
            self.if_chain(rest, otherwise, span, &mut o)?;
            Some(o)
        } else {
            match otherwise {
                Some(o) => {
                    let mut ob = Block::default();
                    self.block(&o.stmts, &mut ob, None)?;
                    Some(ob)
                }
                None => None,
            }
        };
        self.emit(
            out,
            span,
            Kind::If {
                cond: c,
                then: t,
                otherwise: other,
            },
            None,
        );
        Ok(())
    }

    /// Is this expression a name for a prelude module (not shadowed)?
    fn module_ident(&mut self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Ident(m) => {
                matches!(self.resolve(m), Ok(Name::Prelude))
                    && matches!(stdlib::named(m), Some(Named::Module))
            }
            _ => false,
        }
    }

    fn args(
        &mut self,
        args: &[Expr],
        out: &mut Block,
        prefix: Option<ValueId>,
    ) -> Result<Vec<ValueId>, Error> {
        let mut v: Vec<ValueId> = prefix.into_iter().collect();
        for a in args {
            v.push(self.expr(a, out)?);
        }
        Ok(v)
    }

    /// A call of a builtin: an effect becomes a `burn.op`.
    fn builtin(
        &mut self,
        out: &mut Block,
        span: Span,
        name: &str,
        effect: crate::value::Effect,
        args: Vec<ValueId>,
    ) -> Result<ValueId, Error> {
        if effect.needs_burn() {
            let kind =
                kind_of(name).ok_or_else(|| format!("the effect `{name}` has no op kind"))?;
            Ok(self.value(
                out,
                span,
                Kind::BurnOp {
                    kind,
                    callee: name.to_string(),
                    effect,
                    args,
                },
                Ty::Dynamic,
            ))
        } else {
            Ok(self.value(
                out,
                span,
                Kind::CallBuiltin {
                    callee: name.to_string(),
                    args,
                },
                Ty::Dynamic,
            ))
        }
    }

    fn call(
        &mut self,
        callee: &Expr,
        args: &[Expr],
        span: Span,
        out: &mut Block,
        prefix: Option<ValueId>,
    ) -> Result<ValueId, Error> {
        if let ExprKind::Ident(name) = &callee.kind {
            match self.resolve(name)? {
                Name::Var(_, Some(fid)) => {
                    let a = self.args(args, out, prefix)?;
                    return Ok(self.value(
                        out,
                        span,
                        Kind::CallUser { func: fid, args: a },
                        Ty::Dynamic,
                    ));
                }
                Name::Prelude => {
                    if let Some(Named::Function(b)) = stdlib::named(name) {
                        let a = self.args(args, out, prefix)?;
                        return self.builtin(out, span, b.name, b.effect, a);
                    }
                }
                Name::Var(..) => {}
            }
        }
        let f = self.expr(callee, out)?;
        let a = self.args(args, out, prefix)?;
        Ok(self.value(out, span, Kind::CallValue { f, args: a }, Ty::Dynamic))
    }

    #[allow(clippy::too_many_arguments)]
    fn method(
        &mut self,
        receiver: &Expr,
        name: &str,
        args: &[Expr],
        safe: bool,
        span: Span,
        out: &mut Block,
        prefix: Option<ValueId>,
    ) -> Result<ValueId, Error> {
        // `fs.rm(x)`: a module's member, resolved statically.
        if let ExprKind::Ident(m) = &receiver.kind {
            if let Name::Prelude = self.resolve(m)? {
                if let Some(Named::Module) = stdlib::named(m) {
                    match stdlib::member(m, name) {
                        Some(Member::Function(b)) => {
                            let a = self.args(args, out, prefix)?;
                            return self.builtin(out, span, b.name, b.effect, a);
                        }
                        Some(Member::Constant) => {}
                        None => {
                            return Err(format!(
                                "module `{m}` has no `{name}` (the checker let it through)"
                            ))
                        }
                    }
                }
            }
        }
        // `[null].repeat(n)`: the list is made when it's known how long it's to be, so whoever makes
        // it can have the room for all of it at once. What it has is a constant, and nobody sees
        // that the count came first.
        if !safe
            && name == "repeat"
            && args.len() == 1
            && prefix.is_none()
            && of_one_constant(receiver)
        {
            let a = self.args(args, out, prefix)?;
            let recv = self.expr(receiver, out)?;
            let kind = Kind::CallMethod {
                recv,
                name: name.to_string(),
                args: a,
            };
            return Ok(self.value(out, span, kind, Ty::Dynamic));
        }
        let recv = self.expr(receiver, out)?;
        if safe {
            let mut rhs = Block::default();
            let a = self.args(args, &mut rhs, prefix)?;
            let m = self.value(
                &mut rhs,
                span,
                Kind::CallMethod {
                    recv,
                    name: name.to_string(),
                    args: a,
                },
                Ty::Dynamic,
            );
            self.emit(&mut rhs, span, Kind::Yield(m), None);
            return Ok(self.value(
                out,
                span,
                Kind::Short {
                    op: ShortOp::Safe,
                    subject: recv,
                    rhs,
                },
                Ty::Dynamic,
            ));
        }
        let a = self.args(args, out, prefix)?;
        Ok(self.value(
            out,
            span,
            Kind::CallMethod {
                recv,
                name: name.to_string(),
                args: a,
            },
            Ty::Dynamic,
        ))
    }

    fn expr(&mut self, e: &Expr, out: &mut Block) -> Result<ValueId, Error> {
        let span = e.span;
        Ok(match &e.kind {
            ExprKind::Null => self.konst(out, span, Const::Null),
            ExprKind::Bool(b) => self.konst(out, span, Const::Bool(*b)),
            ExprKind::Int(i) => self.konst(out, span, Const::Int(*i)),
            ExprKind::Float(f) => self.konst(out, span, Const::Float(*f)),
            ExprKind::Str(pieces) => {
                if pieces.iter().all(|p| matches!(p, StrPiece::Lit(_))) {
                    let s: String = pieces
                        .iter()
                        .map(|p| match p {
                            StrPiece::Lit(s) => s.as_str(),
                            StrPiece::Expr(_) => "",
                        })
                        .collect();
                    self.konst(out, span, Const::Str(s))
                } else {
                    let mut ps = Vec::new();
                    for p in pieces {
                        ps.push(match p {
                            StrPiece::Lit(s) => Piece::Lit(s.clone()),
                            StrPiece::Expr(x) => Piece::Val(self.expr(x, out)?),
                        });
                    }
                    self.value(out, span, Kind::Interp(ps), Ty::Str)
                }
            }
            ExprKind::Ident(name) => match self.resolve(name)? {
                Name::Var(v, pull) => self.value(
                    out,
                    span,
                    Kind::Load(v),
                    if pull.is_some() {
                        Ty::Func
                    } else {
                        Ty::Dynamic
                    },
                ),
                Name::Prelude => self.value(out, span, Kind::Prelude(name.clone()), Ty::Dynamic),
            },
            ExprKind::List(items) => {
                let mut vs = Vec::new();
                for x in items {
                    vs.push(self.expr(x, out)?);
                }
                self.value(out, span, Kind::MakeList(vs), Ty::List)
            }
            ExprKind::Map(entries) => {
                let mut kv = Vec::new();
                for (k, x) in entries {
                    // The tree-walker's order: a computed key, its check,
                    // then the entry's value (eval.rs, the map literal).
                    let key = match k {
                        ast::MapKey::Static(s) => MapKey::Static(s.clone()),
                        ast::MapKey::Dynamic(d) => {
                            let raw = self.expr(d, out)?;
                            let checked = self.value(out, d.span, Kind::Key(raw), Ty::Str);
                            MapKey::Dyn(checked, fix(d.span))
                        }
                    };
                    kv.push((key, self.expr(x, out)?));
                }
                self.value(out, span, Kind::MakeMap(kv), Ty::Map)
            }
            ExprKind::Unary { op, expr } => {
                let v = self.expr(expr, out)?;
                self.value(out, span, Kind::Unary(*op, v), Ty::Dynamic)
            }
            ExprKind::Binary { op, lhs, rhs } => match op {
                BinOp::And | BinOp::Or | BinOp::Coalesce => {
                    let subject = self.expr(lhs, out)?;
                    let mut r = Block::default();
                    let rv = self.expr(rhs, &mut r)?;
                    self.emit(&mut r, rhs.span, Kind::Yield(rv), None);
                    let sop = match op {
                        BinOp::And => ShortOp::And,
                        BinOp::Or => ShortOp::Or,
                        _ => ShortOp::Coalesce,
                    };
                    self.value(
                        out,
                        span,
                        Kind::Short {
                            op: sop,
                            subject,
                            rhs: r,
                        },
                        Ty::Dynamic,
                    )
                }
                _ => {
                    let a = self.expr(lhs, out)?;
                    let b = self.expr(rhs, out)?;
                    self.value(out, span, Kind::Binary(*op, a, b), Ty::Dynamic)
                }
            },
            ExprKind::Call { callee, args } => self.call(callee, args, span, out, None)?,
            ExprKind::Method {
                receiver,
                name,
                args,
                safe,
            } => self.method(receiver, name, args, *safe, span, out, None)?,
            ExprKind::Member {
                object, name, safe, ..
            } => {
                // `a?.k` evaluates nothing after `a`, and is null for a null
                // `a` and for a map without `k` (eval.rs member()): one
                // instruction carries both rules.
                let obj = self.expr(object, out)?;
                self.value(
                    out,
                    span,
                    Kind::Member {
                        obj,
                        name: name.clone(),
                        safe: *safe,
                    },
                    Ty::Dynamic,
                )
            }
            ExprKind::Index { object, index } => {
                let obj = self.expr(object, out)?;
                let idx = self.expr(index, out)?;
                let idx_at = fix(index.span);
                self.value(out, span, Kind::Index { obj, idx, idx_at }, Ty::Dynamic)
            }
            ExprKind::Lambda { params, body } => {
                let fid = FuncId(self.funcs.len() as u32);
                self.funcs.push(None);
                let b = match body {
                    LambdaBody::Expr(x) => FnBody::Expr(x),
                    LambdaBody::Block(b) => FnBody::Block(&b.stmts),
                };
                self.func(fid, FuncKind::Lambda, None, params, b, span)?;
                self.value(out, span, Kind::Closure(fid), Ty::Func)
            }
            ExprKind::Pipe { lhs, rhs } => {
                // The left side first, then the call with it prepended.
                let l = self.expr(lhs, out)?;
                match &rhs.kind {
                    ExprKind::Call { callee, args } => {
                        self.call(callee, args, rhs.span, out, Some(l))?
                    }
                    ExprKind::Method {
                        receiver,
                        name,
                        args,
                        safe,
                    } => self.method(receiver, name, args, *safe, rhs.span, out, Some(l))?,
                    // `x >> fs.rm` and `x >> f`: the bare name resolves as a
                    // call of it would, so an effect stays a burn.op and a
                    // pull a call.user.
                    ExprKind::Ident(_) => self.call(rhs, &[], rhs.span, out, Some(l))?,
                    ExprKind::Member {
                        object,
                        name,
                        safe: false,
                        ..
                    } if self.module_ident(object) => {
                        self.method(object, name, &[], false, rhs.span, out, Some(l))?
                    }
                    _ => {
                        let f = self.expr(rhs, out)?;
                        self.value(out, span, Kind::CallValue { f, args: vec![l] }, Ty::Dynamic)
                    }
                }
            }
        })
    }
}

/// Whether `e` is a list with one item, which is the same whenever it's looked at.
fn of_one_constant(e: &Expr) -> bool {
    let ExprKind::List(items) = &e.kind else {
        return false;
    };
    matches!(&items[..], [one] if is_constant(one))
}

/// Whether `e` is written as null, a number, a bool, or a text with nothing put into it.
fn is_constant(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Null | ExprKind::Bool(_) | ExprKind::Int(_) | ExprKind::Float(_) => true,
        ExprKind::Str(pieces) => pieces.iter().all(|p| matches!(p, StrPiece::Lit(_))),
        _ => false,
    }
}

enum FnBody<'a> {
    Block(&'a [Stmt]),
    Expr(&'a Expr),
}

/// A span with no line (synthesised in the parser) still points somewhere.
fn fix(s: Span) -> Span {
    Span::new(s.start, s.end.max(s.start), s.line.max(1), s.col.max(1))
}
