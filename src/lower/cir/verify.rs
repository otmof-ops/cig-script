// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2
//! The verifier (cig-compile#3). `verify` is structural and runs after lowering and
//! after every pass; `verify_transition` compares a module with a snapshot
//! taken before a pass, because an output alone cannot show that something
//! was moved or reordered. Every error names its rule, its function and
//! its span.
//!
//! | rule | holds |
//! |---|---|
//! | V1 | ids are unique, and a value is used only where it is defined; a slot read as pure (a `stick` read in the function that owns it) is read only after its declaration |
//! | V2 | every instruction and function has a span; an index, an indexed store and a map's computed keys carry their operands' own spans, each inside the instruction's |
//! | V3 | a terminator ends its block; `yield` ends a value block, and only one; `break` and `continue` sit in loops; the top level does not `ret` |
//! | V4 | a `burn.op` sits in a burn, or in a function that requires one |
//! | V5 | `requires_burn` is what the call graph says |
//! | V6 | (a warning) an effectful pull is called outside every burn |
//! | V7 | a `burn.op`'s kind is its callee's |
//! | V8 | regions are unique; `pack` is declared once, in the top level's own block, before any burn (E753); a compensation names only its state, what it declares and what the functions made in it own, and calls only those functions (E754) |
//! | V9 | a variable is its function's or captured by it; only a mutable one is stored to; a closure's captures resolve where it is made; `captured` is set exactly when another function captures the variable |
//! | V10 | the top level is the first function and is never made; any other is made at one place at most; `call.user` calls a pull that is made |
//! | V11 | every loop body opens with exactly one `step.iter`, and no `step.iter` sits anywhere else; no step mark sits in a value block |
//! | T1 | no pinned instruction (an effect, an operation that may raise, a step mark: anything `Kind::class` does not call pure) changes its place: every block around it, so its burn region, its branch of an `if`, its loop, its `try` handler, and a burn's body or compensation |
//! | T2 | no pinned instruction is reordered |
//! | T3 | no effect (a `burn.op`, an `exhale`, a store, a call, ...) or step mark is lost or cloned; one goes only with its whole block, when that block is an `if` arm its constant condition never takes or its owner went too |
//! | T4 | an operation that may raise is removed only when the verifier proves it cannot (constant operands that `fold_binary` folds, and a fold left in its place is that constant), or with its whole block as T3 allows |
//!
//! Pure instructions are free: T1 to T4 let them move, merge or vanish,
//! and V1 keeps every use after its definition.
//!
//! Not seen by any rule: an effect reached dynamically (through `light`, a
//! method that takes a callback, a function kept in a map) is a call here,
//! not a `burn.op`. The runtime's E701 is its backstop, as it is the
//! interpreter's.

use super::effects::kind_of;
use super::ir::*;
use crate::lower::ids::{IdMap, IdSet, Ids, Marks, New as _};
use crate::syntax::span::Span;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warn,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifyError {
    /// The rule: `V1`..`V11`, `T1`..`T4`.
    pub code: &'static str,
    pub severity: Severity,
    pub func: String,
    pub span: Span,
    pub message: String,
}

impl std::fmt::Display for VerifyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} {} in {} at {}:{}: {}",
            if self.severity == Severity::Warn {
                "warning"
            } else {
                "error"
            },
            self.code,
            self.func,
            self.span.line,
            self.span.col,
            self.message
        )
    }
}

fn fname(f: &Func) -> String {
    match (&f.kind, &f.name) {
        (FuncKind::Main, _) => "main".to_string(),
        (_, Some(n)) => n.clone(),
        (_, None) => format!("lambda@{}", f.id.0),
    }
}

/// Which functions require a burn: the least fixpoint of "has an effect
/// outside its own burns, or calls (outside its burns) one that does".
/// A closure's body is its own function: making it is not calling it.
pub fn requires_burn(m: &Module) -> Vec<bool> {
    Facts::of(m).flags
}

/// What the rules ask of the whole module, found in one walk over it.
struct Facts {
    /// Which functions require a burn (V5).
    flags: Vec<bool>,
    /// How many `closure` instructions make each function (V10).
    made: Vec<u32>,
    /// How many `pack`s there are, in whichever block (V8).
    packs: usize,
}

impl Facts {
    fn of(m: &Module) -> Facts {
        let n = m.funcs.len();
        let (mut flags, mut made, mut packs) = (vec![false; n], vec![0u32; n], 0);
        // Which function calls which outside its own burns.
        let mut calls: Vec<(usize, usize)> = Vec::new();
        for f in &m.funcs {
            let from = f.id.0 as usize;
            scan(&f.body, 0, &mut |i, depth| match &i.kind {
                Kind::BurnOp { .. } if depth == 0 => flags[from] = true,
                Kind::CallUser { func, .. } if depth == 0 => {
                    calls.push((from, func.0 as usize));
                }
                Kind::Closure(g) => {
                    if let Some(n) = made.get_mut(g.0 as usize) {
                        *n += 1;
                    }
                }
                Kind::PackDecl(_) => packs += 1,
                _ => {}
            });
        }
        let mut changed = flags.contains(&true);
        while changed {
            changed = false;
            for (from, to) in &calls {
                if !flags[*from] && flags.get(*to).copied().unwrap_or(false) {
                    flags[*from] = true;
                    changed = true;
                }
            }
        }
        Facts { flags, made, packs }
    }
}

/// Visit every instruction with its burn depth.
fn scan<'a, F: FnMut(&'a Instr, usize)>(b: &'a Block, depth: usize, f: &mut F) {
    for i in &b.instrs {
        f(i, depth);
        let inner = depth + usize::from(matches!(i.kind, Kind::Burn(_)));
        for blk in i.kind.blocks() {
            scan(blk, inner, f);
        }
    }
}

/// Every instruction of a block, nested blocks included; not the bodies of
/// the functions it makes, which are their own.
fn each<'a, F: FnMut(&'a Instr)>(b: &'a Block, f: &mut F) {
    for i in &b.instrs {
        each_with(i, f);
    }
}

/// One instruction and everything nested in it.
fn each_with<'a, F: FnMut(&'a Instr)>(i: &'a Instr, f: &mut F) {
    f(i);
    for blk in i.kind.blocks() {
        each(blk, f);
    }
}

/// The operand spans an instruction carries, by name: where the
/// tree-walker raises an error about that operand.
fn operand_spans(k: &Kind, each: &mut impl FnMut(&'static str, Span)) {
    match k {
        Kind::Index { idx_at, .. } => each("index", *idx_at),
        Kind::SetIndex { obj_at, idx_at, .. } => {
            each("object", *obj_at);
            each("index", *idx_at);
        }
        Kind::SetMember { obj_at, .. } => each("object", *obj_at),
        Kind::MakeMap(kv) => {
            for (k, _) in kv {
                if let MapKey::Dyn(_, at) = k {
                    each("key", *at);
                }
            }
        }
        _ => {}
    }
}

/// Does the instruction only take values and give one: no slot, no block,
/// no other function, no operand's span, nothing a rule of its own speaks
/// of? Most are, and are held to V1 and V2 alone.
fn is_plain(k: &Kind) -> bool {
    matches!(
        k,
        Kind::Step(_)
            | Kind::Const(_)
            | Kind::Prelude(_)
            | Kind::Unary(..)
            | Kind::Binary(..)
            | Kind::MakeList(_)
            | Kind::Key(_)
            | Kind::Interp(_)
            | Kind::Member { .. }
            | Kind::CallBuiltin { .. }
            | Kind::CallValue { .. }
            | Kind::CallMethod { .. }
            | Kind::Exhale(_)
    )
}

/// The variables an instruction declares.
fn declared(k: &Kind, each: &mut impl FnMut(VarId)) {
    match k {
        Kind::Decl(v, _) => each(*v),
        Kind::ForEach { var, .. } => each(*var),
        Kind::MakeChain { name, .. } => each(*name),
        Kind::Try {
            catch: Some((Some(v), _)),
            ..
        } => each(*v),
        Kind::Burn(b) => b.state.into_iter().for_each(each),
        _ => {}
    }
}

/// The variables an instruction names: what it reads, writes or declares.
fn named(k: &Kind, each: &mut impl FnMut(VarId)) {
    match k {
        Kind::Load(v) | Kind::Store(v, _) => each(*v),
        other => declared(other, each),
    }
}

struct Walk<'m> {
    m: &'m Module,
    f: &'m Func,
    errors: &'m mut Vec<VerifyError>,
    facts: &'m Facts,
    seen: &'m mut Seen,
}

/// What the walks have met. One for the whole module: the room is made
/// once, and what is one function's is emptied before the next.
#[derive(Default)]
struct Seen {
    instrs: Ids,
    regions: IdSet<RegionId>,
    /// The values the function has defined.
    defined: Ids,
    /// The values in scope here.
    visible: Marks,
    /// The slots declared on the way here: parameters, `decl`s and chains
    /// before this point, a loop variable, a catch variable, a state.
    slots: Marks,
}

impl Walk<'_> {
    fn err(&mut self, code: &'static str, span: Span, message: String) {
        self.errors.push(VerifyError {
            code,
            severity: Severity::Error,
            func: fname(self.f),
            span,
            message,
        });
    }

    fn warn(&mut self, code: &'static str, span: Span, message: String) {
        self.errors.push(VerifyError {
            code,
            severity: Severity::Warn,
            func: fname(self.f),
            span,
            message,
        });
    }

    /// The variable is this function's, or captured by it.
    fn reaches(&self, v: VarId) -> bool {
        self.m
            .vars
            .get(v.0 as usize)
            .is_some_and(|x| x.owner == self.f.id)
            || self.f.captures.contains(&v)
    }

    fn var_ok(&mut self, v: VarId, span: Span) {
        let Some(info) = self.m.vars.get(v.0 as usize) else {
            self.err("V9", span, format!("${} is not a variable", v.0));
            return;
        };
        if !self.reaches(v) {
            self.err(
                "V9",
                span,
                format!(
                    "${}:{} is neither this function's nor captured by it",
                    v.0, info.name
                ),
            );
        }
    }

    /// V8: a compensation runs later, in another process, from the journal
    /// alone (E754). It may name its burn's state, what it declares itself
    /// and what the functions made inside it own, and call only those
    /// functions.
    fn compensation(&mut self, state: Option<VarId>, comp: &Block) {
        let m = self.m;
        // The functions made inside it, and inside those.
        let mut inner: IdSet<FuncId> = IdSet::new();
        let mut todo: Vec<&Block> = vec![comp];
        while let Some(b) = todo.pop() {
            each(b, &mut |i| {
                if let Kind::Closure(g) = i.kind {
                    if inner.insert(g) {
                        if let Some(func) = m.funcs.get(g.0 as usize) {
                            todo.push(&func.body);
                        }
                    }
                }
            });
        }
        let mut allowed: IdSet<VarId> = state.into_iter().collect();
        each(comp, &mut |i| {
            declared(&i.kind, &mut |v| {
                allowed.insert(v);
            })
        });
        let allowed = |v: &VarId| {
            let info = m.vars.get(v.0 as usize);
            allowed.contains(v) || info.is_some_and(|x| inner.contains(&x.owner))
        };
        let name = |v: VarId| m.vars.get(v.0 as usize).map_or("?", |x| x.name.as_str());
        let mut found: Vec<(Span, String)> = Vec::new();
        each(comp, &mut |i| {
            named(&i.kind, &mut |v| {
                if !allowed(&v) {
                    found.push((
                        i.span,
                        format!(
                            "the compensation names ${}:{}, which is neither its state nor its own",
                            v.0,
                            name(v)
                        ),
                    ));
                }
            });
            if let Kind::CallUser { func, .. } = i.kind {
                if !inner.contains(&func) {
                    found.push((
                        i.span,
                        format!("the compensation calls @{}, which it does not make", func.0),
                    ));
                }
            }
        });
        let mut made_inside: Vec<FuncId> = inner.iter().copied().collect();
        made_inside.sort();
        for g in made_inside {
            let Some(func) = m.funcs.get(g.0 as usize) else {
                continue;
            };
            for v in &func.captures {
                if !allowed(v) {
                    found.push((
                        func.span,
                        format!(
                            "@{} in the compensation captures ${}:{}, which is neither its state nor its own",
                            g.0,
                            v.0,
                            name(*v)
                        ),
                    ));
                }
            }
            each(&func.body, &mut |i| {
                if let Kind::CallUser { func: c, .. } = i.kind {
                    if !inner.contains(&c) {
                        found.push((
                            i.span,
                            format!(
                                "@{} in the compensation calls @{}, which it does not make",
                                g.0, c.0
                            ),
                        ));
                    }
                }
            });
        }
        for (span, message) in found {
            self.err("V8", span, message);
        }
    }

    /// V11: a loop body opens with its one `step.iter`; nothing else has
    /// one; a value block (a condition, a short-circuit's right side) has
    /// no step mark at all, since it holds no statement.
    fn steps(&mut self, b: &Block, loop_body: bool, yields: bool) {
        let mut iters = 0usize;
        let mut ordered_before = false;
        for i in &b.instrs {
            match i.kind {
                Kind::Step(_) if yields => {
                    self.err("V11", i.span, "a step mark in a value block".to_string())
                }
                Kind::Step(StepSite::Iter) if !loop_body => self.err(
                    "V11",
                    i.span,
                    "a step.iter outside a loop body's head".to_string(),
                ),
                Kind::Step(StepSite::Iter) => {
                    iters += 1;
                    if iters > 1 {
                        self.err(
                            "V11",
                            i.span,
                            "a second step.iter in one loop body".to_string(),
                        );
                    } else if ordered_before {
                        self.err(
                            "V11",
                            i.span,
                            "the loop body's step.iter is not its first pinned instruction"
                                .to_string(),
                        );
                    }
                }
                _ => {}
            }
            // Asked only for a `step.iter`, up to the first pinned one.
            if loop_body && !ordered_before {
                ordered_before = i.kind.class(self.f, &self.m.vars).is_pinned();
            }
        }
        if loop_body && iters == 0 {
            let span = b.instrs.first().map(|i| i.span).unwrap_or(self.f.span);
            self.err(
                "V11",
                span,
                "a loop body without its step.iter: every iteration counts a step".to_string(),
            );
        }
    }

    /// The rules an instruction that is not plain is held to, and the
    /// blocks inside it.
    fn rules(&mut self, i: &Instr, last: bool, burn_depth: usize, loop_depth: usize, yields: bool) {
        let m = self.m;
        operand_spans(&i.kind, &mut |name, at| {
            let inside = at.start >= i.span.start && at.end <= i.span.end;
            if at.line < 1 || at.start > at.end || !inside {
                self.err(
                    "V2",
                    i.span,
                    format!(
                        "the {name} span {}:{} is not a span inside the instruction's",
                        at.line, at.col
                    ),
                );
            }
        });
        // V3: terminators.
        if i.kind.is_terminator() && !last {
            self.err(
                "V3",
                i.span,
                "a terminator before the end of its block".to_string(),
            );
        }
        match &i.kind {
            Kind::Yield(_) if !yields || !last => {
                self.err("V3", i.span, "a yield outside a value block".to_string())
            }
            Kind::Break | Kind::Continue if loop_depth == 0 => {
                self.err("V3", i.span, "break or continue outside a loop".to_string())
            }
            Kind::Ret(_) if self.f.kind == FuncKind::Main => {
                self.err("V3", i.span, "a return in the top level".to_string())
            }
            _ => {}
        }
        // V4, V7: effects only in regions, and as the table says.
        if let Kind::BurnOp {
            kind,
            callee,
            effect,
            ..
        } = &i.kind
        {
            // Outside the top level, an effect outside every burn is
            // what makes its function require one (V5 derives the flag
            // from it), so this cannot fail there: a pass that moves an
            // effect out of a burn inside a pull is T1's to catch.
            let allowed = burn_depth > 0
                || (self.f.kind != FuncKind::Main && self.facts.flags[self.f.id.0 as usize]);
            if !allowed {
                self.err(
                    "V4",
                    i.span,
                    format!("burn.op {} ({callee}) outside every burn", kind.name()),
                );
            }
            if kind_of(callee) != Some(*kind) || !effect.needs_burn() {
                self.err(
                    "V7",
                    i.span,
                    format!("burn.op {} does not match {callee}", kind.name()),
                );
            }
        }
        // V6: a lint, never an error: an effectful pull called outside
        // any burn reaches E701 at run time, as the interpreter's does.
        if let Kind::CallUser { func, .. } = &i.kind {
            if burn_depth == 0
                && self.f.kind == FuncKind::Main
                && self
                    .facts
                    .flags
                    .get(func.0 as usize)
                    .copied()
                    .unwrap_or(false)
            {
                self.warn(
                    "V6",
                    i.span,
                    format!("calls @{} (which effects) outside any burn", func.0),
                );
            }
            // V10: what it calls is a pull, made somewhere.
            match m.funcs.get(func.0 as usize) {
                None => self.err("V10", i.span, format!("@{} is not a function", func.0)),
                Some(g) if g.kind != FuncKind::Pull => self.err(
                    "V10",
                    i.span,
                    format!("call.user of @{}, which is not a pull", func.0),
                ),
                Some(_) if self.facts.made[func.0 as usize] == 0 => self.err(
                    "V10",
                    i.span,
                    format!("calls @{}, which nothing makes", func.0),
                ),
                Some(_) => {}
            }
        }
        // V9: every variable it names.
        named(&i.kind, &mut |v| self.var_ok(v, i.span));
        if let Kind::Store(v, _) = &i.kind {
            if !m.vars.get(v.0 as usize).is_some_and(|x| x.mutable) {
                self.err("V9", i.span, format!("a store to the immutable ${}", v.0));
            }
        }
        // V8, V9, V10.
        match &i.kind {
            Kind::Burn(b) => {
                if b.region == RegionId::ROOT || !self.seen.regions.insert(b.region) {
                    self.err(
                        "V8",
                        i.span,
                        format!("region r{} is not unique", b.region.0),
                    );
                }
                if let Some(c) = &b.compensate {
                    self.compensation(b.state, c);
                }
            }
            Kind::Closure(g) => match m.funcs.get(g.0 as usize) {
                None => self.err(
                    "V10",
                    i.span,
                    format!("closure of @{}, which is not a function", g.0),
                ),
                Some(func) if func.kind == FuncKind::Main => {
                    self.err("V10", i.span, "a closure of the top level".to_string())
                }
                Some(func) => {
                    for v in &func.captures {
                        if !self.reaches(*v) {
                            self.err(
                                "V9",
                                i.span,
                                format!(
                                    "closure of @{} captures ${}, which this function neither owns nor captures",
                                    g.0, v.0
                                ),
                            );
                        }
                    }
                }
            },
            _ => {}
        }
        // Nested blocks.
        let inner_burn = if matches!(i.kind, Kind::Burn(_)) {
            burn_depth + 1
        } else {
            burn_depth
        };
        let outer = self.seen.slots.mark();
        let for_the_rest = matches!(i.kind, Kind::Decl(..) | Kind::MakeChain { .. });
        let held = &mut self.seen.slots;
        if !for_the_rest {
            declared(&i.kind, &mut |v| {
                held.add(v.0);
            });
        }
        match &i.kind {
            Kind::Short { rhs, .. } => self.block(rhs, inner_burn, loop_depth, true, false),
            Kind::Loop { cond, body } => {
                self.block(cond, inner_burn, loop_depth, true, false);
                self.block(body, inner_burn, loop_depth + 1, false, true);
            }
            Kind::ForEach { body, .. } => self.block(body, inner_burn, loop_depth + 1, false, true),
            other => {
                for blk in other.blocks() {
                    self.block(blk, inner_burn, loop_depth, false, false);
                }
            }
        }
        self.seen.slots.back_to(outer);
        let held = &mut self.seen.slots;
        if for_the_rest {
            declared(&i.kind, &mut |v| {
                held.add(v.0);
            });
        }
    }

    /// `yields`: this block must end in `yield` (and only such a block
    /// may). `loop_body`: the body of a `loop` or `foreach`, which opens
    /// with its `step.iter`.
    ///
    /// What the block defines and declares is in scope to its end, and is
    /// taken out of the two sets there: a set is never copied, so a walk
    /// costs what the module is long.
    fn block(
        &mut self,
        b: &Block,
        burn_depth: usize,
        loop_depth: usize,
        yields: bool,
        loop_body: bool,
    ) {
        let m = self.m;
        let (values, slots) = (self.seen.visible.mark(), self.seen.slots.mark());
        let n = b.instrs.len();
        self.steps(b, loop_body, yields);
        for (k, i) in b.instrs.iter().enumerate() {
            let last = k + 1 == n;
            // V1: ids.
            if !self.seen.instrs.add(i.id.0) {
                self.err(
                    "V1",
                    i.span,
                    format!("instruction #{} appears twice", i.id.0),
                );
            }
            i.kind.each_use(&mut |u| {
                if !self.seen.visible.contains(u.0) {
                    self.err(
                        "V1",
                        i.span,
                        format!("%{} is used where it is not defined", u.0),
                    );
                }
            });
            // V1: a pure read of a slot follows its declaration, since a
            // pass may move it anywhere its value is in scope.
            if let Kind::Load(v) = &i.kind {
                if !self.seen.slots.contains(v.0) && i.kind.class(self.f, &m.vars) == Class::Pure {
                    self.err(
                        "V1",
                        i.span,
                        format!("${} is read before its declaration", v.0),
                    );
                }
            }
            // V2: spans.
            if i.span.line < 1 || i.span.start > i.span.end {
                self.err("V2", i.span, "an instruction without a span".to_string());
            }
            if !is_plain(&i.kind) {
                self.rules(i, last, burn_depth, loop_depth, yields);
            }
            if let Some(r) = i.result {
                if !self.seen.defined.add(r.0) {
                    self.err("V1", i.span, format!("%{} is defined twice", r.0));
                }
                if self.f.vals.get(r.0 as usize).is_none_or(|v| v.def != i.id) {
                    self.err(
                        "V1",
                        i.span,
                        format!("%{}'s record does not name this instruction", r.0),
                    );
                }
                self.seen.visible.add(r.0);
            }
        }
        self.seen.visible.back_to(values);
        self.seen.slots.back_to(slots);
        if yields
            && !b
                .instrs
                .last()
                .is_some_and(|i| matches!(i.kind, Kind::Yield(_)))
        {
            let span = b.instrs.last().map(|i| i.span).unwrap_or(self.f.span);
            self.err(
                "V3",
                span,
                "a value block that does not end in yield".to_string(),
            );
        }
    }
}

/// V8: `pack` is declared once, in the top level's own block, before any
/// burn (E753): the scope is declared before anything can burn.
fn pack(m: &Module, all: usize, errors: &mut Vec<VerifyError>) {
    if all == 0 {
        return;
    }
    let main = &m.funcs[0];
    let top: Vec<usize> = main
        .body
        .instrs
        .iter()
        .enumerate()
        .filter(|(_, i)| matches!(i.kind, Kind::PackDecl(_)))
        .map(|(k, _)| k)
        .collect();
    let mk = |span: Span, message: &str| VerifyError {
        code: "V8",
        severity: Severity::Error,
        func: "main".to_string(),
        span,
        message: message.to_string(),
    };
    if all > top.len() {
        errors.push(mk(main.span, "pack declared inside a block or a function"));
    }
    if let Some(k) = top.get(1) {
        errors.push(mk(main.body.instrs[*k].span, "a second pack"));
    }
    if let Some(k) = top.first() {
        let mut burned = None;
        for i in &main.body.instrs[..*k] {
            each_with(i, &mut |x| {
                if burned.is_none() && matches!(x.kind, Kind::Burn(_) | Kind::BurnOp { .. }) {
                    burned = Some(x.span);
                }
            });
        }
        if let Some(span) = burned {
            errors.push(mk(span, "a burn before the pack is declared"));
        }
    }
}

/// Every structural rule, every error (never only the first).
pub fn verify(m: &Module) -> Vec<VerifyError> {
    let mut errors = Vec::new();
    let v10 = |message: String| VerifyError {
        code: "V10",
        severity: Severity::Error,
        func: "main".to_string(),
        span: Span::new(0, 0, 1, 1),
        message,
    };
    if m.funcs.first().is_none_or(|f| f.kind != FuncKind::Main) {
        errors.push(v10("the first function is not the top level".to_string()));
        return errors;
    }
    if let Some((k, f)) = m
        .funcs
        .iter()
        .enumerate()
        .find(|(k, f)| f.id.0 as usize != *k)
    {
        errors.push(v10(format!("function {k} carries the id @{}", f.id.0)));
        return errors;
    }
    let facts = Facts::of(m);
    let mut seen = Seen {
        instrs: Ids::with_room(m.next_instr as usize + 1),
        ..Seen::default()
    };
    for f in &m.funcs {
        // V5: the stored flag is the derived one; the top level never.
        let want = facts.flags[f.id.0 as usize] && f.kind != FuncKind::Main;
        if f.requires_burn != want {
            errors.push(VerifyError {
                code: "V5",
                severity: Severity::Error,
                func: fname(f),
                span: f.span,
                message: format!(
                    "requires_burn is {}, the call graph says {want}",
                    f.requires_burn
                ),
            });
        }
        // V10: one function, one place that makes it.
        let made = facts.made[f.id.0 as usize];
        if made > 1 {
            errors.push(VerifyError {
                code: "V10",
                severity: Severity::Error,
                func: fname(f),
                span: f.span,
                message: format!("@{} is made at {made} places", f.id.0),
            });
        }
        seen.defined.empty(f.vals.len());
        seen.visible.empty(f.vals.len());
        seen.slots.empty(m.vars.len());
        for v in &f.params {
            seen.slots.add(v.0);
        }
        let mut w = Walk {
            m,
            f,
            errors: &mut errors,
            facts: &facts,
            seen: &mut seen,
        };
        if f.span.line < 1 {
            w.err("V2", f.span, "a function without a span".to_string());
        }
        w.block(&f.body, 0, 0, false, false);
    }
    // V9: `captured` is set exactly when another function captures it.
    let mut captured = Ids::with_room(m.vars.len());
    for f in &m.funcs {
        for v in &f.captures {
            if m.vars.get(v.0 as usize).is_some_and(|x| x.owner != f.id) {
                captured.add(v.0);
            }
        }
    }
    for (k, v) in m.vars.iter().enumerate() {
        let want = captured.contains(k as u32);
        if v.captured != want {
            errors.push(VerifyError {
                code: "V9",
                severity: Severity::Error,
                func: m
                    .funcs
                    .get(v.owner.0 as usize)
                    .map(fname)
                    .unwrap_or_default(),
                span: v.span,
                message: format!(
                    "${k}:{} is marked captured: {}, and the functions say {want}",
                    v.name, v.captured
                ),
            });
        }
    }
    pack(m, facts.packs, &mut errors);
    errors
}

/// The errors only (not the V6 warnings).
pub fn errors(found: &[VerifyError]) -> Vec<&VerifyError> {
    found
        .iter()
        .filter(|e| e.severity == Severity::Error)
        .collect()
}

/// A pinned instruction of a trace.
struct Spot {
    id: InstrId,
    /// Which of the function's blocks it sits in.
    block: u32,
    class: Class,
    burn_op: bool,
    tag: &'static str,
}

/// One block of a function: what it holds, and where it sits. An
/// instruction's place is its block's: every structured instruction around
/// it and which of its blocks.
struct Held {
    /// The instruction the block belongs to, and which of its blocks it
    /// is; `None` for the function's own.
    owner: Option<(InstrId, &'static str)>,
    /// Which of the function's blocks its owner sits in.
    outer: u32,
    /// What it holds: a piece of the trace's `ids`.
    ids: std::ops::Range<usize>,
}

/// What a pass is judged by: a module's pinned instructions in order, each
/// with its place, taken before the pass and again after it. One list of
/// each kind for the whole module, so that a trace is taken again into the
/// room of an old one.
#[derive(Default)]
pub struct Trace {
    /// Where each function's part of `seq` and of `blocks` begins; it ends
    /// where the next one's does.
    funcs: Vec<(FuncId, usize, usize)>,
    /// The pinned instructions of each function in order.
    seq: Vec<Spot>,
    /// The blocks of each function, an outer one before the ones inside
    /// it, its own first.
    blocks: Vec<Held>,
    ids: Vec<InstrId>,
    /// T4's proofs. For an operation that may raise, by its place in
    /// `seq`: what the interpreter computes from its constant operands,
    /// where it cannot fail.
    proofs: Vec<(usize, Const)>,
}

/// One function's part of a trace.
#[derive(Clone, Copy)]
struct Part<'t> {
    trace: &'t Trace,
    /// Where `seq` begins in the trace's.
    first: usize,
    seq: &'t [Spot],
    blocks: &'t [Held],
}

impl<'t> Part<'t> {
    /// The owners of block `at` and of the blocks around it, the innermost
    /// first.
    fn owners(self, at: u32) -> impl Iterator<Item = (InstrId, &'static str)> + 't {
        let mut at = at;
        std::iter::from_fn(move || {
            let held = self.blocks.get(at as usize)?;
            at = held.outer;
            held.owner
        })
    }

    /// Every instruction block `at` holds, pinned or not.
    fn ids(self, at: u32) -> &'t [InstrId] {
        &self.trace.ids[self.blocks[at as usize].ids.clone()]
    }

    /// What the interpreter computes for the `k`th of `seq`, where it is
    /// an operation that may raise and here cannot.
    fn proof(self, k: usize) -> Option<&'t Const> {
        let proofs = &self.trace.proofs;
        let at = proofs.binary_search_by_key(&(self.first + k), |p| p.0);
        at.ok().map(|at| &proofs[at].1)
    }

    /// The same pinned instructions in the same order and at the same
    /// places. What was a trace of a module that verifies holds no
    /// instruction twice, so nothing in it was cloned either.
    fn is_as(self, other: Part) -> bool {
        let same_block = |(a, b): (&Held, &Held)| a.outer == b.outer && a.owner == b.owner;
        let same_spot = |(a, b): (&Spot, &Spot)| a.id == b.id && a.block == b.block;
        self.seq.len() == other.seq.len()
            && self.blocks.len() == other.blocks.len()
            && self.blocks.iter().zip(other.blocks).all(same_block)
            && self.seq.iter().zip(other.seq).all(same_spot)
    }
}

impl Trace {
    /// The trace of `m`.
    pub fn of(m: &Module) -> Trace {
        let mut trace = Trace::default();
        trace.take(m);
        trace
    }

    /// Take the trace of `m` in place of what this one holds.
    pub fn take(&mut self, m: &Module) {
        self.funcs.clear();
        self.seq.clear();
        self.blocks.clear();
        self.ids.clear();
        self.proofs.clear();
        let mut known = Known::default();
        for f in &m.funcs {
            known.empty(f);
            let first = self.blocks.len();
            self.funcs.push((f.id, self.seq.len(), first));
            self.blocks.push(Held {
                owner: None,
                outer: 0,
                ids: 0..0,
            });
            self.walk(m, f, &f.body, first, 0, &mut known);
        }
    }

    /// Take in `b`, block `at` of `f`, whose own block is the trace's
    /// `first`.
    fn walk<'m>(
        &mut self,
        m: &Module,
        f: &Func,
        b: &'m Block,
        first: usize,
        at: u32,
        known: &mut Known<'m>,
    ) {
        let from = self.ids.len();
        self.ids.extend(b.instrs.iter().map(|i| i.id));
        self.blocks[first + at as usize].ids = from..self.ids.len();
        for i in &b.instrs {
            let computed = known.see(i);
            let class = i.kind.class(f, &m.vars);
            if class.is_pinned() {
                if class == Class::MayRaise {
                    if let Some(c) = computed {
                        self.proofs.push((self.seq.len(), c.clone()));
                    }
                }
                self.seq.push(Spot {
                    id: i.id,
                    block: at,
                    class,
                    burn_op: matches!(i.kind, Kind::BurnOp { .. }),
                    tag: tag(&i.kind),
                });
            }
            for (slot, blk) in i.kind.slots() {
                let inner = (self.blocks.len() - first) as u32;
                self.blocks.push(Held {
                    owner: Some((i.id, slot)),
                    outer: at,
                    ids: 0..0,
                });
                self.walk(m, f, blk, first, inner, known);
            }
        }
    }

    /// The part of the function `id`.
    fn part(&self, id: FuncId) -> Option<Part<'_>> {
        // A module that verifies has each function at its own number.
        let k = match self.funcs.get(id.0 as usize) {
            Some((at, ..)) if *at == id => id.0 as usize,
            _ => self.funcs.iter().rposition(|f| f.0 == id)?,
        };
        let (_, seq, blocks) = self.funcs[k];
        let (seq_end, blocks_end) = match self.funcs.get(k + 1) {
            Some((_, seq, blocks)) => (*seq, *blocks),
            None => (self.seq.len(), self.blocks.len()),
        };
        Some(Part {
            trace: self,
            first: seq,
            seq: &self.seq[seq..seq_end],
            blocks: &self.blocks[blocks..blocks_end],
        })
    }
}

/// The values of one function that are constants, or that the
/// interpreter's arithmetic computes from constants without failing: T4's
/// proof follows a fold through a chain (`2 + 3 * 4`).
#[derive(Default)]
struct Known<'m> {
    /// By a value's id, the constant it is.
    consts: Vec<Option<&'m Const>>,
    /// The values computed from those.
    computed: IdMap<ValueId, Const>,
}

impl<'m> Known<'m> {
    /// Know nothing, with room for the values of `f`.
    fn empty(&mut self, f: &Func) {
        self.consts.clear();
        self.consts.resize(f.vals.len(), None);
        self.computed.clear();
    }

    fn get(&self, v: ValueId) -> Option<&Const> {
        match self.consts.get(v.0 as usize) {
            Some(Some(c)) => Some(c),
            _ if self.computed.is_empty() => None,
            _ => self.computed.get(&v),
        }
    }

    /// Take in what `i` gives. The answer is what the interpreter computes
    /// for it, where it is an operator over known values that cannot fail.
    fn see(&mut self, i: &'m Instr) -> Option<&Const> {
        let c = match &i.kind {
            Kind::Const(c) => {
                match i.result.map(|r| (r, self.consts.get_mut(r.0 as usize))) {
                    Some((_, Some(known))) => *known = Some(c),
                    Some((r, None)) => {
                        self.computed.insert(r, c.clone());
                    }
                    None => {}
                }
                return None;
            }
            Kind::Binary(op, a, b) => fold_binary(*op, self.get(*a)?, self.get(*b)?)?,
            Kind::Unary(op, x) => fold_unary(*op, self.get(*x)?)?,
            _ => return None,
        };
        let r = i.result?;
        self.computed.insert(r, c);
        self.computed.get(&r)
    }
}

/// What a function that a pass changed holds now.
struct Now<'m> {
    /// Every instruction there is, with the constant it is when it is one.
    all: IdMap<InstrId, Option<&'m Const>>,
    /// The arms of an `if` that never run: the condition is a constant
    /// that picks the other one.
    dead_arms: IdSet<(InstrId, &'static str)>,
}

impl<'m> Now<'m> {
    fn of(f: &'m Func) -> Now<'m> {
        let mut known = Known::default();
        known.empty(f);
        let mut all = IdMap::new();
        each(&f.body, &mut |i| {
            known.see(i);
            let c = match &i.kind {
                Kind::Const(c) => Some(c),
                _ => None,
            };
            all.insert(i.id, c);
        });
        let mut dead_arms = IdSet::new();
        each(&f.body, &mut |i| {
            if let Kind::If { cond, .. } = &i.kind {
                match known.get(*cond) {
                    Some(Const::Bool(true)) => {
                        dead_arms.insert((i.id, "if.else"));
                    }
                    Some(Const::Bool(false)) => {
                        dead_arms.insert((i.id, "if.then"));
                    }
                    _ => {}
                }
            }
        });
        Now { all, dead_arms }
    }
}

/// The mnemonic an error names an instruction by.
fn tag(k: &Kind) -> &'static str {
    match k {
        Kind::Step(StepSite::Stmt) => "step",
        Kind::Step(StepSite::Iter) => "step.iter",
        Kind::Load(_) => "load",
        Kind::Decl(..) => "decl",
        Kind::Store(..) => "store",
        Kind::Unary(..) => "un",
        Kind::Binary(..) => "bin",
        Kind::Short { .. } => "short",
        Kind::MakeMap(_) => "map",
        Kind::Member { .. } => "member",
        Kind::Index { .. } => "index",
        Kind::Key(_) => "key",
        Kind::SetIndex { .. } => "set.index",
        Kind::SetMember { .. } => "set.member",
        Kind::BurnOp { .. } => "burn.op",
        Kind::CallBuiltin { .. } => "call.builtin",
        Kind::CallUser { .. } => "call.user",
        Kind::CallValue { .. } => "call.value",
        Kind::CallMethod { .. } => "call.method",
        Kind::MakeChain { .. } => "chain",
        Kind::PackDecl(_) => "pack",
        Kind::Exhale(_) => "exhale",
        Kind::Burn(_) => "burn",
        Kind::Try { .. } => "try",
        Kind::If { .. } => "if",
        Kind::Loop { .. } => "loop",
        Kind::ForEach { .. } => "foreach",
        Kind::Yield(_) => "yield",
        Kind::Ret(_) => "ret",
        Kind::Break => "break",
        Kind::Continue => "continue",
        Kind::Throw(_) => "throw",
        Kind::Const(_) => "const",
        Kind::Prelude(_) => "prelude",
        Kind::MakeList(_) => "list",
        Kind::Interp(_) => "interp",
        Kind::Closure(_) => "closure",
    }
}

/// The place of block `at` in words, the outermost first.
fn show(part: Part, at: u32) -> String {
    let mut owners: Vec<String> = part
        .owners(at)
        .map(|(id, slot)| format!("#{} {slot}", id.0))
        .collect();
    if owners.is_empty() {
        return "the function's own block".to_string();
    }
    owners.reverse();
    owners.join(" > ")
}

/// Did block `at` of `before` go as a whole, legitimately? Every
/// instruction it held is gone, and either it is an `if` arm its constant
/// condition never takes, or the instruction that owned it went too (whose
/// own removal the same rules judge, one block out). A function's own
/// block never goes.
fn block_went(at: u32, before: Part, now: &Now) -> bool {
    let Some(owner) = &before.blocks[at as usize].owner else {
        return false;
    };
    let emptied = before.ids(at).iter().all(|id| !now.all.contains_key(id));
    emptied && (now.dead_arms.contains(owner) || !now.all.contains_key(&owner.0))
}

/// What a pass may not do, judged against the trace taken before it:
///
/// - T1: move a pinned instruction (anything but a pure one) to another
///   place;
/// - T2: reorder pinned instructions;
/// - T3: lose or clone an effect or a step mark; one goes only with its
///   whole block, when that block never runs or its owner went;
/// - T4: remove an operation that may raise, unless the verifier proves it
///   cannot (its operands are constants and `fold_binary` agrees, and a
///   fold left in its place is that same constant) or its whole block went
///   as T3 allows.
///
/// Pure instructions are free: they may move, merge or vanish.
///
/// `after` is the trace of `m`, the module as the pass left it. It is the
/// one the next pass is judged against.
pub fn verify_transition(before: &Trace, after: &Trace, m: &Module) -> Vec<VerifyError> {
    let mut errors = Vec::new();
    for f in &m.funcs {
        if let (Some(was), Some(is)) = (before.part(f.id), after.part(f.id)) {
            // Most passes leave most functions' pinned instructions alone,
            // and then no rule has anything to say.
            if !is.is_as(was) {
                judge(f, was, is, &mut errors);
            }
        }
    }
    errors
}

/// T1 to T4 for the function `f`: `bt` is its part of the trace before the
/// pass, `at` its part after it.
fn judge(f: &Func, bt: Part, at: Part, errors: &mut Vec<VerifyError>) {
    let now = Now::of(f);
    let (b, a) = (bt.seq, at.seq);
    let mk = |code: &'static str, message: String| VerifyError {
        code,
        severity: Severity::Error,
        func: fname(f),
        span: f.span,
        message,
    };
    let before_ids: IdMap<InstrId, &Spot> = b.iter().map(|s| (s.id, s)).collect();
    let after_ids: IdMap<InstrId, &Spot> = a.iter().map(|s| (s.id, s)).collect();
    // T3, T4: what is no longer pinned where it was.
    for (k, s) in b.iter().enumerate() {
        if after_ids.contains_key(&s.id) {
            continue;
        }
        let went = block_went(s.block, bt, &now);
        match s.class {
            Class::MayRaise => {
                let fine = match (now.all.get(&s.id), bt.proof(k)) {
                    // Still there, and its types now say it cannot raise.
                    (Some(None), _) => true,
                    _ if went => true,
                    (None, Some(_)) => true,
                    (Some(Some(c)), Some(p)) if *c == p => true,
                    (Some(Some(c)), Some(p)) => {
                        errors.push(mk(
                            "T4",
                            format!(
                                "#{} ({}) became const {c:?}; the interpreter computes {p:?}",
                                s.id.0, s.tag
                            ),
                        ));
                        continue;
                    }
                    _ => false,
                };
                if !fine {
                    errors.push(mk(
                        "T4",
                        format!(
                            "#{} ({}) may raise and was removed without a proof that it cannot",
                            s.id.0, s.tag
                        ),
                    ));
                }
            }
            _ if went => {}
            Class::Step => {
                let held = bt.ids(s.block).iter();
                let kept = held.copied().find(|id| now.all.contains_key(id));
                errors.push(mk(
                    "T3",
                    match kept {
                        Some(k) => format!(
                            "step mark #{} was removed from {}, which keeps #{}",
                            s.id.0,
                            show(bt, s.block),
                            k.0
                        ),
                        None => format!(
                            "step mark #{} went with {}, a block that still runs",
                            s.id.0,
                            show(bt, s.block)
                        ),
                    },
                ));
            }
            _ if s.burn_op => {
                errors.push(mk("T3", format!("burn.op #{} was removed", s.id.0)));
            }
            _ => {
                errors.push(mk(
                    "T3",
                    format!(
                        "#{} ({}) was removed from {}",
                        s.id.0,
                        s.tag,
                        show(bt, s.block)
                    ),
                ));
            }
        }
    }
    let mut count: IdMap<InstrId, usize> = IdMap::new();
    for s in a {
        *count.entry(s.id).or_default() += 1;
    }
    let mut cloned: Vec<(InstrId, usize, &'static str)> = count
        .into_iter()
        .filter_map(|(id, n)| {
            let was = before_ids.get(&id)?;
            let what = match was.class {
                Class::Step => "step mark",
                _ if was.burn_op => "burn.op",
                _ => was.tag,
            };
            (n > 1).then_some((id, n, what))
        })
        .collect();
    cloned.sort();
    for (id, n, what) in cloned {
        errors.push(mk("T3", format!("{what} #{} appears {n} times", id.0)));
    }
    // T1.
    for s in a {
        if let Some(was) = before_ids.get(&s.id) {
            if !bt.owners(was.block).eq(at.owners(s.block)) {
                errors.push(mk(
                    "T1",
                    format!(
                        "#{} moved from {} to {}",
                        s.id.0,
                        show(bt, was.block),
                        show(at, s.block)
                    ),
                ));
            }
        }
    }
    // T2: the common instructions in the same order.
    let common_b: Vec<InstrId> = b
        .iter()
        .map(|s| s.id)
        .filter(|i| after_ids.contains_key(i))
        .collect();
    let common_a: Vec<InstrId> = a
        .iter()
        .map(|s| s.id)
        .filter(|i| before_ids.contains_key(i))
        .collect();
    if common_b != common_a {
        let at = common_b
            .iter()
            .zip(&common_a)
            .position(|(x, y)| x != y)
            .unwrap_or(0);
        errors.push(mk(
            "T2",
            format!(
                "pinned instructions were reordered (first at #{})",
                common_b.get(at).map(|i| i.0).unwrap_or(0)
            ),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::super::lower_source;
    use super::*;

    /// Something of every shape a trace holds: nested blocks, folds in a
    /// chain, an arm that never runs, burns, more than one function.
    const SCRIPT: &str = "\
pull twice(n) {
  roll sum = 2 + 3 * 4
  for i in 0..n {
    if i % 2 == 0 { sum += i } else { sum -= 1 }
  }
  try { sum = sum / n } ashtray e { exhale \"no\" } finally { sum += 1 }
  snuff sum
}
stick xs = [1, 2, 3]
if true { exhale \"on\" } else { exhale \"off\" }
roll k = 0
while k < 3 and xs.len() > 1 { k += 1 }
burn { fs.write_text(\"x\", \"y\") } unburn { exhale \"back\" }
exhale twice(4), -k, 1 + 2 == 3
";

    /// The `n`th block of `b`, itself first, and `n` less the blocks met.
    fn nth<'a>(b: &'a mut Block, n: &mut usize) -> Option<&'a mut Block> {
        if *n == 0 {
            return Some(b);
        }
        *n -= 1;
        let nested = b.instrs.iter_mut().flat_map(|i| i.kind.blocks_mut());
        nested.into_iter().find_map(|b| nth(b, n))
    }

    /// Change one function of `m` in one place, as `r` says.
    fn change(m: &mut Module, r: &mut impl FnMut(usize) -> usize) {
        let f = r(m.funcs.len());
        let body = &mut m.funcs[f].body;
        let mut blocks = 1;
        each(body, &mut |i| blocks += i.kind.blocks().count());
        let (mut from, mut to) = (r(blocks), r(blocks));
        let b = nth(body, &mut from).expect("a block");
        let len = b.instrs.len();
        if len == 0 {
            return;
        }
        let at = r(len);
        match r(6) {
            0 => {
                b.instrs.remove(at);
            }
            1 if b.instrs[at].kind.is_flat() => {
                b.instrs[at].kind = Kind::Const([Const::Int(14), Const::Bool(true)][r(2)].clone());
            }
            2 => b.instrs.swap(at, (at + 1) % len),
            3 if b.instrs[at].kind.is_flat() => {
                let moved = b.instrs.remove(at);
                nth(body, &mut to).expect("a block").instrs.push(moved);
            }
            4 => b.instrs.clear(),
            // An `if` that is a `try` now: its blocks hold what they held,
            // and run for another reason.
            5 => {
                if let Kind::If {
                    then, otherwise, ..
                } = &mut b.instrs[at].kind
                {
                    b.instrs[at].kind = Kind::Try {
                        body: std::mem::take(then),
                        catch: otherwise.take().map(|block| (None, block)),
                        finally: None,
                    };
                }
            }
            _ => {}
        }
    }

    /// A function the comparison place by place passes over is one the
    /// rules have nothing to say of, over modules changed at random.
    #[test]
    fn what_is_passed_over_has_nothing_to_report() {
        let (mut same, mut reported) = (0, 0);
        let mut n = 1u32;
        let mut r = |below: usize| {
            n = n.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (n >> 16) as usize % below
        };
        for _ in 0..1_500 {
            let mut m = lower_source(SCRIPT, "t.cig").expect("it lowers");
            let before = Trace::of(&m);
            change(&mut m, &mut r);
            let after = Trace::of(&m);
            for f in &m.funcs {
                let (was, is) = (before.part(f.id), after.part(f.id));
                let (was, is) = (was.expect("a part"), is.expect("a part"));
                let mut found = Vec::new();
                judge(f, was, is, &mut found);
                if is.is_as(was) {
                    same += 1;
                    assert_eq!(found, [], "{}", fname(f));
                } else {
                    reported += usize::from(!found.is_empty());
                }
            }
        }
        assert!(same > 1_500 && reported > 300, "{same} {reported}");
    }

    /// Whoever calls a function that effects, outside its own burns, requires
    /// a burn too: whichever of the two the script declares first, down a
    /// chain and round a ring. The lowering takes its flags from here, so no
    /// rule compares them with another answer.
    #[test]
    fn who_requires_a_burn_does_not_turn_on_the_order_of_the_script() {
        let source = "\
pull first() { second() }
pull second() { third() }
pull third() { fs.rm(\"x\") }
pull after() { first() }
pull ring(n) { if n > 0 { gnir(n - 1) } else { third() } }
pull gnir(n) { ring(n) }
pull inside() { burn { third() } }
pull makes() { stick f = pack() => third(); snuff 1 }
pull plain() { snuff 1 }
burn { first(); second(); after(); ring(2); inside(); makes(); plain() }
";
        let m = lower_source(source, "t.cig").expect("it lowers");
        let flags = requires_burn(&m);
        let named = |f: &Func| f.kind == FuncKind::Pull && flags[f.id.0 as usize];
        let require: Vec<String> = m.funcs.iter().filter(|f| named(f)).map(fname).collect();
        assert_eq!(
            require,
            ["first", "second", "third", "after", "ring", "gnir"]
        );
        assert!(!flags[0], "the top level calls them inside its burn");
    }

    /// A plain instruction is one no rule but V1 and V2 speaks of: the rest
    /// of the walk has nothing to say of any, at the worst place for it.
    #[test]
    fn a_plain_instruction_has_no_rule_of_its_own() {
        let m = lower_source(SCRIPT, "t.cig").expect("it lowers");
        let facts = Facts::of(&m);
        let (mut errors, mut seen, mut plain) = (Vec::new(), Seen::default(), 0);
        for f in &m.funcs {
            each(&f.body, &mut |i| {
                if !is_plain(&i.kind) {
                    return;
                }
                plain += 1;
                assert!(i.kind.is_flat() && !i.kind.is_terminator());
                named(&i.kind, &mut |v| {
                    panic!("${} is named by {:?}", v.0, tag(&i.kind))
                });
                operand_spans(&i.kind, &mut |of, _| panic!("{of} of {:?}", tag(&i.kind)));
                for (last, yields) in [(false, false), (false, true), (true, true)] {
                    let mut w = Walk {
                        m: &m,
                        f,
                        errors: &mut errors,
                        facts: &facts,
                        seen: &mut seen,
                    };
                    w.rules(i, last, 0, 0, yields);
                }
            });
        }
        assert_eq!(errors, []);
        assert_eq!(seen.slots.mark(), 0);
        assert!(plain > 40, "{plain}");
    }

    /// A value's number is its function's own: what is known of one
    /// function's constants proves nothing of the next one's.
    #[test]
    fn a_proof_is_not_carried_to_the_next_function() {
        let source = "\
pull a() { snuff 2 + 3 + 4 + 5 }
pull b(x, y) { snuff x + y + x + y }
pull c() { snuff [-2, -3] }
pull d(x, y) { snuff [x, -y] }
exhale a(), b(1, 2), c(), d(1, 2)
";
        let m = lower_source(source, "t.cig").expect("it lowers");
        let trace = Trace::of(&m);
        let proofs = |name: &str| {
            let f = m.funcs.iter().find(|f| f.name.as_deref() == Some(name));
            let part = trace.part(f.expect("the pull").id).expect("its part");
            let may_raise = |k: &usize| part.seq[*k].class == Class::MayRaise;
            let raising = (0..part.seq.len()).filter(may_raise);
            raising.map(|k| part.proof(k).cloned()).collect::<Vec<_>>()
        };
        let sums = [5, 9, 14].map(|n| Some(Const::Int(n)));
        assert_eq!(proofs("a"), sums);
        assert_eq!(proofs("b"), [None, None, None]);
        // The second value of each is an operator's result in `c`, and a
        // parameter's read in `d`.
        assert_eq!(proofs("c"), [-2, -3].map(|n| Some(Const::Int(n))));
        assert_eq!(proofs("d"), [None]);
    }
}
