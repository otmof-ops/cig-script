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
//! | V12 | a `leave` leaves the innermost `try` around it, the next one in the same place the one around that, and so on; then comes the `ret`, `break` or `continue` that goes out of them, or, behind a single one, the end of the `try`'s body or catch |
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

use super::edit::Changes;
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
    /// The rule: `V1`..`V12`, `T1`..`T4`.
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
///
/// The first three are what the rules read. The rest is what each function
/// gave to them, kept so that a function whose body a pass changed is the
/// only one read again (`Facts::again`): the three are then made from what
/// every function gave, as they are the first time.
struct Facts {
    /// Which functions require a burn (V5).
    flags: Vec<bool>,
    /// How many `closure` instructions make each function (V10).
    made: Vec<u32>,
    /// How many `pack`s there are, in whichever block (V8).
    packs: usize,
    /// Which functions have a `burn.op` outside their own burns.
    effects: Vec<bool>,
    /// Which function calls which outside its own burns.
    calls: Vec<(u32, u32)>,
    /// Which function makes which, once for each `closure`.
    makes: Vec<(u32, u32)>,
    /// The function of each `pack`.
    packed: Vec<u32>,
}

impl Facts {
    fn of(m: &Module) -> Facts {
        let n = m.funcs.len();
        let mut facts = Facts {
            flags: Vec::new(),
            made: Vec::new(),
            packs: 0,
            effects: vec![false; n],
            calls: Vec::new(),
            makes: Vec::new(),
            packed: Vec::new(),
        };
        for f in &m.funcs {
            facts.read(f.id.0, f);
        }
        (facts.flags, facts.made) = facts.derived();
        facts.packs = facts.packed.len();
        facts
    }

    /// Take in what the function `f`, the one numbered `from`, gives.
    fn read(&mut self, from: u32, f: &Func) {
        scan(&f.body, 0, &mut |i, depth| match &i.kind {
            Kind::BurnOp { .. } if depth == 0 => self.effects[from as usize] = true,
            Kind::CallUser { func, .. } if depth == 0 => self.calls.push((from, func.0)),
            Kind::Closure(g) => self.makes.push((from, g.0)),
            Kind::PackDecl(_) => self.packed.push(from),
            _ => {}
        });
    }

    /// Take in what the function numbered `from` gave to its walk
    /// (`Gave`), in place of a second walk for it.
    fn take(&mut self, from: u32, gave: &mut Gave) {
        self.effects[from as usize] = gave.effects;
        self.calls.extend(gave.calls.drain(..).map(|g| (from, g)));
        self.makes.extend(gave.makes.drain(..).map(|g| (from, g)));
        self.packed.extend((0..gave.packs).map(|_| from));
    }

    /// `flags` and `made`, from what every function gave.
    fn derived(&self) -> (Vec<bool>, Vec<u32>) {
        let mut flags = self.effects.clone();
        let mut made = vec![0u32; flags.len()];
        for (_, g) in &self.makes {
            if let Some(n) = made.get_mut(*g as usize) {
                *n += 1;
            }
        }
        let mut changed = flags.contains(&true);
        while changed {
            changed = false;
            for (from, to) in &self.calls {
                let effects = flags.get(*to as usize).copied().unwrap_or(false);
                if !flags[*from as usize] && effects {
                    flags[*from as usize] = true;
                    changed = true;
                }
            }
        }
        (flags, made)
    }

    /// Let go of what the functions `dirty` names gave: their bodies are
    /// not what they were, and each is taken in again as it is walked
    /// (`take`).
    fn forget(&mut self, dirty: &[bool]) {
        let is_dirty = |k: &u32| dirty[*k as usize];
        self.calls.retain(|(from, _)| !is_dirty(from));
        self.makes.retain(|(from, _)| !is_dirty(from));
        self.packed.retain(|from| !is_dirty(from));
    }

    /// Are `flags`, `made` and `packs` what every function gives now?
    /// Where they are not, a rule may hold or not in a function nothing
    /// changed, and the whole module is verified to say.
    fn stand(&self) -> bool {
        let (flags, made) = self.derived();
        flags == self.flags && made == self.made && self.packed.len() == self.packs
    }
}

/// What one function gives to the facts, met as it is walked: what
/// `Facts::read` finds in a walk of its own.
#[derive(Default)]
struct Gave {
    effects: bool,
    calls: Vec<u32>,
    makes: Vec<u32>,
    packs: u32,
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
    /// The place of `f` in the module's list, which is its number.
    at: u32,
    errors: &'m mut Vec<VerifyError>,
    facts: &'m Facts,
    seen: &'m mut Seen,
    /// The tries around the instruction, the innermost last, each with how many loops are
    /// around it.
    tries: Vec<(TryId, usize)>,
}

/// A set of instruction numbers, one flag for each there is room for, that
/// a number is taken out of again: what `Ids` is, kept from one check to
/// the next with a changed function's numbers taken out before it is
/// walked.
#[derive(Default)]
struct Numbers {
    has: Vec<bool>,
    /// The numbers past the room.
    far: IdSet<u32>,
}

impl Numbers {
    /// An empty set with room for the numbers `0..n`.
    fn with_room(n: usize) -> Numbers {
        Numbers {
            has: vec![false; n],
            far: IdSet::new(),
        }
    }

    /// Add `id`: `false` where it was there.
    #[inline]
    fn add(&mut self, id: u32) -> bool {
        match self.has.get_mut(id as usize) {
            Some(has) => !std::mem::replace(has, true),
            None => self.far.insert(id),
        }
    }

    #[inline]
    fn contains(&self, id: u32) -> bool {
        match self.has.get(id as usize) {
            Some(has) => *has,
            None => self.far.contains(&id),
        }
    }

    fn remove(&mut self, id: u32) {
        match self.has.get_mut(id as usize) {
            Some(has) => *has = false,
            None => {
                self.far.remove(&id);
            }
        }
    }
}

/// What the walks have met. One for the whole module: the room is made
/// once, and what is one function's is emptied before the next.
///
/// `instrs`, `regions` and `inner` are the module's, and are kept from one
/// check to the next (`Kept::again`); the rest is one function's.
#[derive(Default)]
struct Seen {
    /// Every instruction of the module (V1).
    instrs: Numbers,
    /// Every region, with the function its burn is in (V8).
    regions: IdMap<RegionId, u32>,
    /// A function with a compensation, and a function made in it or in one
    /// made in it: whose body that compensation was judged by (V8).
    inner: Vec<(u32, u32)>,
    /// The values the function has defined.
    defined: Ids,
    /// The values in scope here.
    visible: Marks,
    /// The slots declared on the way here: parameters, `decl`s and chains
    /// before this point, a loop variable, a catch variable, a state.
    slots: Marks,
    /// What the function gives to the facts.
    gave: Gave,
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
        let host = self.at;
        let judged_by = made_inside.iter().map(|g| (host, g.0));
        self.seen.inner.extend(judged_by);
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
        // What the function gives to the facts, as `Facts::read` finds it.
        match &i.kind {
            Kind::BurnOp { .. } if burn_depth == 0 => self.seen.gave.effects = true,
            Kind::CallUser { func, .. } if burn_depth == 0 => self.seen.gave.calls.push(func.0),
            Kind::Closure(g) => self.seen.gave.makes.push(g.0),
            Kind::PackDecl(_) => self.seen.gave.packs += 1,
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
                let met = b.region != RegionId::ROOT
                    && self.seen.regions.insert(b.region, self.at).is_some();
                if b.region == RegionId::ROOT || met {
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
            Kind::Try { id, .. } => {
                self.tries.push((*id, loop_depth));
                for blk in i.kind.blocks() {
                    self.block(blk, inner_burn, loop_depth, false, false);
                }
                self.tries.pop();
            }
            // Its block stands where the `try` ends.
            Kind::LeaveTry { of, run: Some(run) } => {
                let at = self.tries.iter().rposition(|(id, _)| id == of);
                let inside = self.tries.split_off(at.unwrap_or(self.tries.len()));
                let loops = inside.first().map_or(loop_depth, |(_, loops)| *loops);
                self.block(run, inner_burn, loops, false, false);
                self.tries.extend(inside);
            }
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

    /// V12: the `k`-th instruction of `b` leaves the `try` `of`.
    fn leaves(&mut self, b: &Block, k: usize, of: TryId) {
        let is_one = |i: &&Instr| matches!(i.kind, Kind::LeaveTry { .. });
        let before = b.instrs[..k].iter().rev().take_while(is_one).count();
        let around = self.tries.iter().rev().nth(before);
        let goes_on = match b.instrs.get(k + 1).map(|i| &i.kind) {
            None => before == 0,
            Some(Kind::LeaveTry { .. } | Kind::Ret(_) | Kind::Break | Kind::Continue) => true,
            Some(_) => false,
        };
        let span = b.instrs[k].span;
        if around.is_none_or(|(id, _)| *id != of) {
            let message = format!("t{} is left, and is not the innermost try there", of.0);
            self.err("V12", span, message);
        }
        if !goes_on {
            let message = format!("t{} is left, and the way does not go out of it", of.0);
            self.err("V12", span, message);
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
            if let Kind::LeaveTry { of, .. } = &i.kind {
                self.leaves(b, k, *of);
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
    Kept::of(m).0
}

/// What the rules that look past one function read of the others, kept
/// from a check of the whole module for the check after the next pass
/// (cig-script#339). A pass is lent a function's body and nothing else of
/// it (`Edit::body_mut`), so everything here is still true of a function
/// that was not lent:
///
/// | rule | reads past the function | kept in |
/// |---|---|---|
/// | V1 | every instruction's number, unique in the module | `seen.instrs` |
/// | V5, V4, V6 | which functions require a burn: each one's own effects and whom it calls outside its burns | `facts.effects`, `facts.calls`, and from them `facts.flags` |
/// | V8 | every region, unique in the module | `seen.regions` |
/// | V8 | the bodies of the functions made in a compensation | `seen.inner` |
/// | V8 | how many `pack`s there are | `facts.packed`, `facts.packs` |
/// | V10 | how many places make each function | `facts.makes`, `facts.made` |
///
/// V9's `captured`, V10's "is a pull" and the captures a `closure`
/// resolves read a function's number, kind and captures and the module's
/// variables: none of them is in a body, and a pass that asks for them
/// (`Edit::module_mut`) has the whole module verified again.
struct Kept {
    facts: Facts,
    seen: Seen,
}

impl Kept {
    /// Verify all of `m`. What comes back with the findings is kept only
    /// where every function was walked, and beside it where each
    /// function's findings begin.
    fn of(m: &Module) -> (Vec<VerifyError>, Option<(Kept, Vec<usize>)>) {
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
            return (errors, None);
        }
        if let Some((k, f)) = m
            .funcs
            .iter()
            .enumerate()
            .find(|(k, f)| f.id.0 as usize != *k)
        {
            errors.push(v10(format!("function {k} carries the id @{}", f.id.0)));
            return (errors, None);
        }
        let facts = Facts::of(m);
        let mut seen = Seen {
            instrs: Numbers::with_room(m.next_instr as usize + 1),
            ..Seen::default()
        };
        let mut from = Vec::with_capacity(m.funcs.len());
        for f in &m.funcs {
            from.push(errors.len());
            function(m, f, &facts, &mut seen, &mut errors);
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
        (errors, Some((Kept { facts, seen }, from)))
    }

    /// Do the rules hold over `m`, which is the module this was kept of
    /// but for the bodies of the functions `changed` names, in the order
    /// of their numbers (`dirty` says the same by number)? `ids` gives the
    /// instructions a changed function held before.
    ///
    /// `Some`: they hold, and these are the changed functions' warnings,
    /// each with its function. `None`: a rule is broken, or one holds or
    /// not by something that is not kept, and the whole module is verified
    /// to say which and in what words. What is kept is then no longer
    /// true, and is made again by that.
    ///
    /// A function that was not changed is not walked. Its walk reads its
    /// own body and record, the module's variables, and of the other
    /// functions what the table above lists: where all of that is what it
    /// was, so is what the walk finds, which was no error.
    fn again<'t>(
        &mut self,
        m: &Module,
        changed: &[u32],
        dirty: &[bool],
        ids: impl Fn(u32) -> &'t [InstrId],
    ) -> Option<Vec<(u32, VerifyError)>> {
        let is_dirty = |k: u32| dirty[k as usize];
        // V8: a compensation in a function that stays was judged by the
        // bodies of the functions made in it.
        self.seen.inner.retain(|(host, _)| !is_dirty(*host));
        if self.seen.inner.iter().any(|(_, g)| is_dirty(*g)) {
            return None;
        }
        // V1, V8: what the changed functions held is taken out, all of it
        // before any is walked, since an instruction may have gone from
        // one of them to another.
        self.seen.regions.retain(|_, host| !is_dirty(*host));
        for k in changed {
            for id in ids(*k) {
                self.seen.instrs.remove(id.0);
            }
        }
        // Each changed function is walked by the facts as they were kept,
        // and gives its own anew as it goes. Where the facts made of what
        // every function gives now are not the kept ones (V5, V10, V8's
        // count), the walks were by facts that are no longer true, and the
        // whole module is verified.
        self.facts.forget(dirty);
        let mut found = Vec::new();
        let mut warned = Vec::new();
        for k in changed {
            function(
                m,
                &m.funcs[*k as usize],
                &self.facts,
                &mut self.seen,
                &mut found,
            );
            self.facts.take(*k, &mut self.seen.gave);
            warned.extend(found.drain(..).map(|e| (*k, e)));
        }
        if !self.facts.stand() {
            return None;
        }
        // V8: the top level's `pack` stands where it stood unless the top
        // level changed; how many there are is as it was.
        if dirty[0] {
            pack(m, self.facts.packs, &mut found);
        }
        let clean = found.is_empty() && warned.iter().all(|(_, e)| e.severity == Severity::Warn);
        clean.then_some(warned)
    }
}

/// The rules of one function: `f`, which is at its own number in `m`.
fn function(m: &Module, f: &Func, facts: &Facts, seen: &mut Seen, errors: &mut Vec<VerifyError>) {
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
    seen.gave = Gave {
        calls: std::mem::take(&mut seen.gave.calls),
        makes: std::mem::take(&mut seen.gave.makes),
        ..Gave::default()
    };
    seen.gave.calls.clear();
    seen.gave.makes.clear();
    for v in &f.params {
        seen.slots.add(v.0);
    }
    let mut w = Walk {
        m,
        f,
        at: f.id.0,
        errors,
        facts,
        seen,
        tries: Vec::new(),
    };
    if f.span.line < 1 {
        w.err("V2", f.span, "a function without a span".to_string());
    }
    w.block(&f.body, 0, 0, false, false);
}

/// Each finding with its function, where `from` says where each function's
/// begin. Asked only of what a module that verifies gave: its warnings,
/// which are all found in a function's walk.
fn placed(found: Vec<VerifyError>, from: &[usize]) -> Vec<(u32, VerifyError)> {
    let mut k = 0;
    let place = |(j, e)| {
        while from.get(k + 1).is_some_and(|next| *next <= j) {
            k += 1;
        }
        (k as u32, e)
    };
    found.into_iter().enumerate().map(place).collect()
}

/// A module that verifies, as the driver of the passes holds it between
/// two of them (cig-script#339): what is kept of the check, the warnings,
/// and the trace the next pass is judged against.
///
/// After a pass, `after` is told what the pass was lent (`Changes`). That
/// is not the pass's word: a pass has the module only through `Edit`, which
/// notes every body it lends and lends nothing else unnoted.
///
/// - Nothing lent: the module is the one that verified. Nothing runs.
/// - Bodies lent: those functions are walked and traced again and judged
///   against their parts of the trace, and what the rules read of the
///   others is what was kept (`Kept`).
/// - The module lent whole: everything runs over all of it, as it does
///   the first time.
///
/// What comes back when a rule is broken is always what the whole check
/// says of the whole module, every error in the order the rules give them:
/// the walk of the changed functions only decides whether there is
/// anything to say.
pub struct Checked {
    kept: Kept,
    /// The warnings (V6), each with its function, in the functions' order.
    warned: Vec<(u32, VerifyError)>,
    /// The trace of the module as it verified, of the functions lent since.
    trace: Trace,
    /// Room for the trace of a module that was lent whole.
    spare: Trace,
    /// Room for `judge`: which instructions a function holds.
    here: Option<Numbers>,
}

impl Checked {
    /// Verify all of `m`: `Err` with everything found where a rule is
    /// broken.
    pub fn of(m: &Module) -> Result<Checked, Vec<VerifyError>> {
        match Kept::of(m) {
            (found, Some((kept, from))) if errors(&found).is_empty() => {
                let mut trace = Trace::default();
                trace.unread(m.funcs.len());
                Ok(Checked {
                    kept,
                    warned: placed(found, &from),
                    trace,
                    spare: Trace::default(),
                    here: None,
                })
            }
            (found, _) => Err(found),
        }
    }

    /// Lend `m`, the module this is the check of, to a pass.
    pub fn lend<'m>(&'m mut self, m: &'m mut Module) -> super::edit::Edit<'m> {
        super::edit::Edit::new(m, &mut self.trace)
    }

    /// The warnings (V6) of the module as it stands.
    pub fn into_warnings(self) -> Vec<VerifyError> {
        self.warned.into_iter().map(|(_, e)| e).collect()
    }

    /// Check `m` as a pass left it, having been lent `changes`: V1 to V11
    /// over it, and T1 to T4 against the trace of what it was. `Err` with
    /// everything found where a rule is broken.
    pub fn after(&mut self, m: &Module, changes: &Changes) -> Result<(), Vec<VerifyError>> {
        self.after_by(m, changes).map(|_| ())
    }

    /// `after`, and by which of its ways the module was found to verify.
    fn after_by(&mut self, m: &Module, changes: &Changes) -> Result<By, Vec<VerifyError>> {
        if changes.is_none() {
            return Ok(By::Nothing);
        }
        if changes.is_whole() {
            return self.whole(m).map(|()| By::Whole);
        }
        let mut changed = changes.bodies().to_vec();
        changed.sort_unstable();
        changed.dedup();
        let mut dirty = vec![false; m.funcs.len()];
        for k in &changed {
            dirty[*k as usize] = true;
        }
        // T1 to T4: each changed function against its part of the trace.
        // A function that was not lent is the one it was, and no rule has
        // anything to say of it.
        let mut known = Known::default();
        let mut parts = Vec::with_capacity(changed.len());
        let mut moved = Vec::new();
        for k in &changed {
            let f = &m.funcs[*k as usize];
            let Some(Some(before)) = self.trace.funcs.get(*k as usize) else {
                // `Edit` takes the part before it lends the body.
                moved.push(VerifyError {
                    code: "T1",
                    severity: Severity::Error,
                    func: fname(f),
                    span: f.span,
                    message: "the function was changed, and no trace of it was taken".to_string(),
                });
                continue;
            };
            // Its pinned instructions are where they were: no rule has
            // anything to say. What else the part holds (every
            // instruction of each block, T4's proofs) is the old
            // function's, so the part goes.
            if Trace::same(m, f, self.trace.part_of(before)) {
                parts.push((*k as usize, None));
                continue;
            }
            let taken = self.trace.take_func(m, f, &mut known);
            let Some(Some(before)) = self.trace.funcs.get(*k as usize) else {
                continue;
            };
            let (was, is) = (self.trace.part_of(before), self.trace.part_of(&taken));
            let room = m.next_instr as usize + 1;
            let here = self.here.get_or_insert_with(|| Numbers::with_room(room));
            judge(f, was, is, here, &mut moved);
            parts.push((*k as usize, Some(taken)));
        }
        // V1 to V11: the changed functions, by what is kept of the rest.
        let Checked { kept, trace, .. } = &mut *self;
        let again = match moved.is_empty() {
            true => kept.again(m, &changed, &dirty, |k| trace.held(k)),
            false => None,
        };
        let by = match again {
            Some(_) => By::Bodies,
            None => By::Whole,
        };
        match again {
            Some(warned) => {
                self.warned.retain(|(k, _)| !dirty[*k as usize]);
                self.warned.extend(warned);
                self.warned.sort_by_key(|(k, _)| *k);
            }
            None => {
                let (mut found, kept) = Kept::of(m);
                found.extend(moved);
                match kept {
                    Some((kept, from)) if errors(&found).is_empty() => {
                        self.kept = kept;
                        self.warned = placed(found, &from);
                    }
                    _ => return Err(found),
                }
            }
        }
        for (k, taken) in parts {
            self.trace.put(k, taken);
        }
        self.trace.trim();
        Ok(by)
    }

    /// Check all of `m`, as the first time, and against the whole trace.
    fn whole(&mut self, m: &Module) -> Result<(), Vec<VerifyError>> {
        let (mut found, kept) = Kept::of(m);
        self.spare.take(m);
        found.extend(verify_transition(&self.trace, &self.spare, m));
        match kept {
            Some((kept, from)) if errors(&found).is_empty() => {
                self.kept = kept;
                self.warned = placed(found, &from);
                std::mem::swap(&mut self.trace, &mut self.spare);
                Ok(())
            }
            _ => Err(found),
        }
    }
}

/// How `Checked::after` found a module to verify.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum By {
    /// The pass was lent nothing.
    Nothing,
    /// By the functions whose bodies the pass was lent.
    Bodies,
    /// By the whole module.
    Whole,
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

/// Where one function's part of a trace lies in the trace's lists.
struct Taken {
    id: FuncId,
    seq: std::ops::Range<usize>,
    blocks: std::ops::Range<usize>,
    ids: std::ops::Range<usize>,
    proofs: std::ops::Range<usize>,
}

/// What a pass is judged by: a module's pinned instructions in order, each
/// with its place, taken before the pass and again after it. One list of
/// each kind for the whole module, so that a trace is taken again into the
/// room of an old one.
///
/// A function's part is taken when its body is first lent to a pass
/// (`Edit::body_mut`), before the pass has written to it, and again once
/// the pass has run; a function no pass asks for is never traced, and the
/// part of one a pass changed stands until it is lent again. The new part
/// goes to the end of the lists, and the one it replaces stays in them
/// unread.
#[derive(Default)]
pub struct Trace {
    /// By a function's place in the module, where its part lies; `None`
    /// for one whose part is not taken.
    funcs: Vec<Option<Taken>>,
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
    /// How much of `ids` is of parts that were replaced.
    replaced: usize,
}

/// One function's part of a trace.
#[derive(Clone, Copy)]
struct Part<'t> {
    trace: &'t Trace,
    /// Where `seq` begins in the trace's.
    first: usize,
    seq: &'t [Spot],
    blocks: &'t [Held],
    proofs: &'t [(usize, Const)],
    /// Every instruction the function held, pinned or not.
    all: &'t [InstrId],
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
        let at = self.proofs.binary_search_by_key(&(self.first + k), |p| p.0);
        at.ok().map(|at| &self.proofs[at].1)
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
        self.unread(0);
        let mut known = Known::default();
        for f in &m.funcs {
            let taken = self.take_func(m, f, &mut known);
            self.funcs.push(Some(taken));
        }
    }

    /// Hold nothing, of a module of `n` functions: each one's part is
    /// taken when it is asked for (`have`).
    fn unread(&mut self, n: usize) {
        self.funcs.clear();
        self.funcs.resize_with(n, || None);
        self.seq.clear();
        self.blocks.clear();
        self.ids.clear();
        self.proofs.clear();
        self.replaced = 0;
    }

    /// Have the part of the function at `at` of `m`: taken now, where it
    /// is not there. Asked before the function is lent for writing, so
    /// the part is of the function as the last check left it.
    pub(super) fn have(&mut self, m: &Module, at: usize) {
        if let (Some(None), Some(f)) = (self.funcs.get(at), m.funcs.get(at)) {
            let taken = self.take_func(m, f, &mut Known::default());
            self.funcs[at] = Some(taken);
        }
    }

    /// Have the part of every function of `m`: asked before the module is
    /// lent whole.
    pub(super) fn have_all(&mut self, m: &Module) {
        for at in 0..m.funcs.len() {
            self.have(m, at);
        }
    }

    /// Take the part of `f` to the end of the lists. It is no function's
    /// part until it is put at one's place (`put`).
    fn take_func<'m>(&mut self, m: &Module, f: &'m Func, known: &mut Known<'m>) -> Taken {
        known.empty(f);
        let (seq, first) = (self.seq.len(), self.blocks.len());
        let (ids, proofs) = (self.ids.len(), self.proofs.len());
        self.blocks.push(Held {
            owner: None,
            outer: 0,
            ids: 0..0,
        });
        self.walk(m, f, &f.body, first, 0, known);
        Taken {
            id: f.id,
            seq: seq..self.seq.len(),
            blocks: first..self.blocks.len(),
            ids: ids..self.ids.len(),
            proofs: proofs..self.proofs.len(),
        }
    }

    /// Make `taken` the part of the function at `at`, in place of the one
    /// there. `None` where no part was taken of the function as it is
    /// now: one is taken when it is next lent.
    fn put(&mut self, at: usize, taken: Option<Taken>) {
        if let Some(old) = std::mem::replace(&mut self.funcs[at], taken) {
            self.replaced += old.ids.len();
        }
    }

    /// Let go of everything where seven eighths of it is parts that were
    /// replaced, so that what a long run of passes holds is bounded by the
    /// module and not by the run.
    fn trim(&mut self) {
        if self.replaced > 4096 && self.replaced / 7 > (self.ids.len() - self.replaced) {
            self.unread(self.funcs.len());
        }
    }

    /// The instructions the function at `at` held when its part was taken.
    fn held(&self, at: u32) -> &[InstrId] {
        match self.funcs.get(at as usize) {
            Some(Some(taken)) => &self.ids[taken.ids.clone()],
            _ => &[],
        }
    }

    /// The part that lies where `taken` says.
    fn part_of(&self, taken: &Taken) -> Part<'_> {
        Part {
            trace: self,
            first: taken.seq.start,
            seq: &self.seq[taken.seq.clone()],
            blocks: &self.blocks[taken.blocks.clone()],
            proofs: &self.proofs[taken.proofs.clone()],
            all: &self.ids[taken.ids.clone()],
        }
    }

    /// Would a part of `f` taken now be as `part` is (`Part::is_as`): the
    /// same pinned instructions in the same order and at the same places?
    /// Asked of a function a pass was lent, before a new part is taken:
    /// most passes leave most functions' pinned instructions alone, and
    /// then no rule has anything to say and no part is needed.
    fn same(m: &Module, f: &Func, part: Part) -> bool {
        // How many of the part's pinned instructions and blocks are met.
        let mut met = (0, 1);
        Trace::same_block(m, f, &f.body, part, 0, &mut met)
            && met == (part.seq.len(), part.blocks.len())
    }

    /// `same` for `b`, block `at` of `f`: `walk`, comparing where that
    /// takes.
    fn same_block(
        m: &Module,
        f: &Func,
        b: &Block,
        part: Part,
        at: u32,
        met: &mut (usize, usize),
    ) -> bool {
        for i in &b.instrs {
            if i.kind.class(f, &m.vars).is_pinned() {
                match part.seq.get(met.0) {
                    Some(s) if s.id == i.id && s.block == at => met.0 += 1,
                    _ => return false,
                }
            }
            if i.kind.is_flat() {
                continue;
            }
            for (slot, blk) in i.kind.slots() {
                let inner = met.1;
                match part.blocks.get(inner) {
                    Some(h) if h.outer == at && h.owner == Some((i.id, slot)) => met.1 += 1,
                    _ => return false,
                }
                if !Trace::same_block(m, f, blk, part, inner as u32, met) {
                    return false;
                }
            }
        }
        true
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
            if i.kind.is_flat() {
                continue;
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
        let is = |t: &Option<Taken>| t.as_ref().is_some_and(|t| t.id == id);
        // A module that verifies has each function at its own number.
        let k = match self.funcs.get(id.0 as usize) {
            Some(at) if is(at) => id.0 as usize,
            _ => self.funcs.iter().rposition(is)?,
        };
        self.funcs[k].as_ref().map(|taken| self.part_of(taken))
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

/// What a function that a pass changed holds now, as far as the rules ask.
struct Now<'a, 'm> {
    f: &'m Func,
    /// Which instructions there are.
    here: &'a Numbers,
    /// Of the instructions `judge` asks it of, what each is now: the
    /// constant it is when it is one.
    asked: IdMap<InstrId, Option<&'m Const>>,
    /// The arms of an `if` that never run: the condition is a constant
    /// that picks the other one. Found when first asked for.
    dead_arms: Option<IdSet<(InstrId, &'static str)>>,
}

impl<'a, 'm> Now<'a, 'm> {
    /// `f`, of which `here` holds every instruction, and `wanted` the
    /// ones whose kind will be asked for.
    fn of(f: &'m Func, here: &'a Numbers, wanted: &IdSet<InstrId>) -> Now<'a, 'm> {
        let mut asked = IdMap::new();
        if !wanted.is_empty() {
            each(&f.body, &mut |i| {
                if wanted.contains(&i.id) {
                    let c = match &i.kind {
                        Kind::Const(c) => Some(c),
                        _ => None,
                    };
                    asked.insert(i.id, c);
                }
            });
        }
        Now {
            f,
            here,
            asked,
            dead_arms: None,
        }
    }

    fn has(&self, id: InstrId) -> bool {
        self.here.contains(id.0)
    }

    fn is_dead_arm(&mut self, arm: &(InstrId, &'static str)) -> bool {
        let f = self.f;
        let arms = self.dead_arms.get_or_insert_with(|| {
            let mut known = Known::default();
            known.empty(f);
            each(&f.body, &mut |i| {
                known.see(i);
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
            dead_arms
        });
        arms.contains(arm)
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
        Kind::LeaveTry { .. } => "leave",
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
fn block_went(at: u32, before: Part, now: &mut Now) -> bool {
    let Some(owner) = &before.blocks[at as usize].owner else {
        return false;
    };
    let emptied = before.ids(at).iter().all(|id| !now.has(*id));
    emptied && (!now.has(owner.0) || now.is_dead_arm(owner))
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
    let mut here: Option<Numbers> = None;
    for f in &m.funcs {
        if let (Some(was), Some(is)) = (before.part(f.id), after.part(f.id)) {
            // Most passes leave most functions' pinned instructions alone,
            // and then no rule has anything to say.
            if !is.is_as(was) {
                let room = m.next_instr as usize + 1;
                let here = here.get_or_insert_with(|| Numbers::with_room(room));
                judge(f, was, is, here, &mut errors);
            }
        }
    }
    errors
}

/// T1 to T4 for the function `f`: `bt` is its part of the trace before the
/// pass, `at` its part after it. `here` is room for the instructions `f`
/// holds: it comes empty and goes back empty.
fn judge(f: &Func, bt: Part, at: Part, here: &mut Numbers, errors: &mut Vec<VerifyError>) {
    for id in at.all {
        here.add(id.0);
    }
    judge_by(f, bt, at, here, errors);
    for id in at.all {
        here.remove(id.0);
    }
}

/// `judge`, with `here` holding every instruction of `f`.
fn judge_by(f: &Func, bt: Part, at: Part, here: &Numbers, errors: &mut Vec<VerifyError>) {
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
    // What may raise and is no longer pinned: T4 asks what each is now.
    let gone = b.iter().filter(|s| !after_ids.contains_key(&s.id));
    let wanted: IdSet<InstrId> = gone
        .filter(|s| s.class == Class::MayRaise)
        .map(|s| s.id)
        .collect();
    let mut now = Now::of(f, here, &wanted);
    // T3, T4: what is no longer pinned where it was.
    for (k, s) in b.iter().enumerate() {
        if after_ids.contains_key(&s.id) {
            continue;
        }
        match s.class {
            Class::MayRaise => {
                let is_now = match now.has(s.id) {
                    true => now.asked.get(&s.id).copied(),
                    false => None,
                };
                let fine = match (is_now, bt.proof(k)) {
                    // Still there, and its types now say it cannot raise.
                    (Some(None), _) => true,
                    // Asked once for each, and only where the answer is read.
                    _ if block_went(s.block, bt, &mut now) => true,
                    (None, Some(_)) => true,
                    (Some(Some(c)), Some(p)) if c == p => true,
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
            _ if block_went(s.block, bt, &mut now) => {}
            Class::Step => {
                let held = bt.ids(s.block).iter();
                let kept = held.copied().find(|id| now.has(*id));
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

    /// Change the block `body` of a function in one place, as `r` says.
    fn change(body: &mut Block, r: &mut impl FnMut(usize) -> usize) {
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
                        id: TryId(0),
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
            let f = r(m.funcs.len());
            change(&mut m.funcs[f].body, &mut r);
            let after = Trace::of(&m);
            for f in &m.funcs {
                let (was, is) = (before.part(f.id), after.part(f.id));
                let (was, is) = (was.expect("a part"), is.expect("a part"));
                let mut found = Vec::new();
                let mut here = Numbers::with_room(m.next_instr as usize + 1);
                judge(f, was, is, &mut here, &mut found);
                assert!(here.has.iter().all(|has| !has) && here.far.is_empty());
                // The comparison that takes no part says what the one of
                // two parts says.
                assert_eq!(Trace::same(&m, f, was), is.is_as(was), "{}", fname(f));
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
                        at: f.id.0,
                        errors: &mut errors,
                        facts: &facts,
                        seen: &mut seen,
                        tries: Vec::new(),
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

    /// More than one function has something the others' rules read: a
    /// pull that effects and is called, a pull made and called by others,
    /// lambdas, a compensation that makes functions, two burns.
    const WIDE: &str = "\
pull eff(p) { fs.rm(p) }
pull calm(n) {
  stick f = pack(x) => x + 1
  snuff f(n) + 2 * 3
}
pull outer(n) {
  if n > 0 { snuff calm(n) }
  snuff 0
}
roll total = 0
for i in 0..3 { total += outer(i) }
burn (s) { s.n = 1
  eff(\"a\") } unburn {
  stick g = pack(q) => q + s.n
  exhale g(1)
}
burn { fs.write_text(\"x\", \"y\") }
eff(\"b\")
if total > 1 { stick s2 = total
  exhale s2 }
exhale total, 1 + 2
";

    /// Change the module `lent` in one place of one function, as `r`
    /// says: in a body, among them the changes that only the facts kept
    /// of another function show; now and then in what is not a body.
    fn change_lent(lent: &mut super::super::edit::Edit<'_>, r: &mut impl FnMut(usize) -> usize) {
        let (funcs, next) = (lent.funcs.len(), lent.next_instr);
        let k = r(funcs);
        let other = &lent.funcs[r(funcs)];
        let (taken, span) = match other.body.instrs.first() {
            Some(i) => (i.id, i.span),
            None => return,
        };
        let fresh = InstrId(next + 1 + r(2) as u32);
        let place = r(1 << 12);
        let put = |lent: &mut super::super::edit::Edit<'_>, id: InstrId, kind: Kind| {
            let body = lent.body_mut(k).block;
            let at = place % (body.instrs.len() + 1);
            let result = None;
            body.instrs.insert(
                at,
                Instr {
                    id,
                    span,
                    result,
                    kind,
                },
            );
        };
        let callee = FuncId(r(funcs) as u32);
        match r(16) {
            0 => put(
                lent,
                fresh,
                Kind::CallUser {
                    func: callee,
                    args: vec![],
                },
            ),
            1 => put(lent, fresh, Kind::Closure(callee)),
            2 => put(lent, taken, Kind::Const(Const::Null)),
            3 => put(lent, fresh, Kind::PackDecl(vec![])),
            4 => {
                let to = RegionId(r(4) as u32);
                each_mut(lent.body_mut(k).block, &mut |i| {
                    if let Kind::Burn(b) = &mut i.kind {
                        b.region = to;
                    }
                });
            }
            5 => {
                lent.body_mut(k);
            }
            6 if r(4) == 0 => {
                let f = &mut lent.module_mut().funcs[k];
                f.requires_burn = !f.requires_burn;
            }
            7 if r(4) == 0 => {
                let vars = &mut lent.module_mut().vars;
                let v = r(vars.len());
                vars[v].captured = !vars[v].captured;
            }
            8 if r(4) == 0 => {
                lent.module_mut();
            }
            9 => put(lent, fresh, Kind::Const(Const::Int(3))),
            10 => {
                // A pure instruction goes: nothing the rules speak of.
                let body = lent.body_mut(k).block;
                let pure = |i: &Instr| matches!(i.kind, Kind::Const(_)) && i.result.is_none();
                body.instrs.retain(|i| !pure(i));
            }
            _ => {
                let mut one = |below: usize| r(below);
                change(lent.body_mut(k).block, &mut one);
            }
        }
    }

    /// Every instruction of a block, nested blocks included, to write.
    fn each_mut(b: &mut Block, f: &mut impl FnMut(&mut Instr)) {
        for i in &mut b.instrs {
            f(i);
            for blk in i.kind.blocks_mut() {
                each_mut(blk, f);
            }
        }
    }

    /// The checks of what a pass was lent say what the whole checks say:
    /// the same verdict, the same errors in the same order, the same
    /// warnings, over modules changed at random and pass after pass. And
    /// most of what verifies is found to by the changed functions alone:
    /// were it all by the whole module, this would compare the whole
    /// checks with themselves.
    #[test]
    fn the_checks_of_what_was_lent_say_what_the_whole_checks_say() {
        let mut n = 7u32;
        let mut r = |below: usize| {
            n = n.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (n >> 16) as usize % below
        };
        let mut by = [0usize; 3];
        let mut refused = std::collections::BTreeMap::<&str, usize>::new();
        for _ in 0..2_500 {
            let mut m = lower_source(WIDE, "t.cig").expect("it lowers");
            let mut checked = Checked::of(&m).expect("it verifies");
            assert_eq!(
                checked.warned.len(),
                1,
                "one call that effects outside a burn"
            );
            for _ in 0..4 {
                let before = Trace::of(&m);
                let mut lent = checked.lend(&mut m);
                for _ in 0..r(3) {
                    change_lent(&mut lent, &mut r);
                }
                let changes = lent.into_changes();
                let mut want = verify(&m);
                want.extend(verify_transition(&before, &Trace::of(&m), &m));
                match checked.after_by(&m, &changes) {
                    Ok(how) => {
                        let warned: Vec<VerifyError> =
                            checked.warned.iter().map(|(_, e)| e.clone()).collect();
                        assert_eq!(warned, want, "{how:?}");
                        by[how as usize] += 1;
                    }
                    Err(found) => {
                        assert!(!errors(&want).is_empty());
                        assert_eq!(found, want);
                        for e in errors(&found) {
                            *refused.entry(e.code).or_default() += 1;
                        }
                        break;
                    }
                }
            }
        }
        let [nothing, bodies, whole] = by;
        assert!(nothing > 500 && bodies > 300 && whole > 50, "{by:?}");
        // Each rule that reads past one function refused something.
        for code in ["V1", "V5", "V8", "V10", "T3"] {
            assert!(
                refused.get(code).is_some_and(|n| *n > 20),
                "{code}: {refused:?}"
            );
        }
    }

    /// A long run of passes holds a trace no longer than the module's own
    /// a few times over: the parts that were replaced are let go, and a
    /// function is traced again when it is next lent, so a pass after
    /// that is judged as the first one is.
    #[test]
    fn a_long_run_of_passes_holds_a_bounded_trace() {
        let mut m = lower_source(SCRIPT, "t.cig").expect("it lowers");
        let whole = Trace::of(&m).ids.len();
        let mut checked = Checked::of(&m).expect("it verifies");
        let (mut most, mut let_go) = (0, 0);
        for _ in 0..4_000 {
            let mut lent = checked.lend(&mut m);
            for k in 0..lent.funcs.len() {
                lent.body_mut(k);
            }
            let changes = lent.into_changes();
            let held = checked.trace.ids.len();
            assert_eq!(checked.after_by(&m, &changes), Ok(By::Bodies));
            most = most.max(checked.trace.ids.len());
            let_go += usize::from(checked.trace.ids.len() < held);
        }
        assert!(
            let_go > 10 && most < 4096 + 9 * whole,
            "{let_go} {most} {whole}"
        );
        // The first step mark of the top level goes: T3, after all that.
        let mut lent = checked.lend(&mut m);
        let body = lent.body_mut(0).block;
        let mark = body
            .instrs
            .iter()
            .position(|i| matches!(i.kind, Kind::Step(_)));
        body.instrs.remove(mark.expect("a step mark"));
        let changes = lent.into_changes();
        let found = checked.after_by(&m, &changes).expect_err("a mark went");
        assert!(found.iter().any(|e| e.code == "T3"), "{found:#?}");
    }
}
