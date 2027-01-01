// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2
//! Stage B's lowering (cig-compile#31): a verified CIR module to the register
//! bytecode the cig runtime's VM runs (`docs/BYTECODE.md` in cig-script is
//! the contract), for the language the VM runs today: constants, slots
//! and moves; arithmetic, comparison and logic; `if`, `while`, `for`,
//! `break`, `continue`; pulls and lambdas, closures that capture (cells),
//! calls by name, by value, to builtins and to methods, `snuff`; lists,
//! maps, members, indexes and their stores; interpolation and `exhale`;
//! `try`/`ashtray`/`finally` and `cough`; a prelude name used as a value
//! (`loadg`); burns, their ops and compensations; `pack`; chains; step
//! marks.
//!
//! A program lowers completely or is refused: the one construct the
//! bytecode cannot carry, a `pack` root that runs a pull or a function,
//! stops the lowering with [`Error::Refused`], which names it and its
//! span. Every module that leaves is verified by the format crate's
//! verifier; one that does not verify is [`Error::Internal`], a bug here.
//!
//! How each piece reads:
//! - a slot (`roll`, `stick`, a parameter) is one register for the whole
//!   function; a CIR value is a register from its definition to its last
//!   use, then the register is free again. A value defined before a loop
//!   and read inside it lives to the loop's end. A read of a slot no
//!   closure captures is the slot's register, with no copy, and a value
//!   stored into such a slot right after it is made is made in the
//!   slot's register, also when it has other readers that read the slot
//!   as stored, where that is exact (`plan`);
//! - a builtin called with one argument, a method called with none, an
//!   interpolation, a list literal and a map literal of keys the script
//!   wrote read their operands where they lie (`callb.l`, `callm.l`,
//!   `interp.l`, `listof`, `mapof`): each
//!   operand is the register its value is in already, or its constant of
//!   the pool, named by an entry of the function's table of operand
//!   lists (equal lists are one entry), and the answer is made in the
//!   register of the slot it is stored into when there is one (`plan`).
//!   No window and no move. What a list cannot hold stays a window form:
//!   a builtin called with no argument, more than 64 operands, a map
//!   with a computed key or one key twice. So does a call of two or more
//!   operands (a method with arguments, a builtin of two), where a window
//!   costs the VM less ([`listed`] has the count);
//! - a call that makes a frame has its callee and arguments in a window
//!   of consecutive registers (`call A, B, 0`, `callf A, n, K`; `burn.op`
//!   and the window forms above likewise): a callee or
//!   argument only the call reads, made in its block, is made in its
//!   place there (the window taken before it is made), the rest are
//!   moved in; a pull called by name has its closure read straight into
//!   the window, unless it needs no closure
//!   ([`crate::lower::cir::free`]) and is given its own number of
//!   arguments: then the call is `callf A, n, K`, which names the pull in
//!   the function's table of callees and reads no register for it. The
//!   table holds each callee's index in the module, which is known only
//!   when every function is lowered, so it is filled in then
//!   (`fill_callees`), with no instruction changed;
//! - a constant operand is the instruction's `K` (`addk` ... `lek`); a
//!   constant inside a loop that is read from a register is loaded once,
//!   before the outermost loop around it, into a register held until the
//!   loop is done (`plan`);
//! - a value block (`and`, `or`, `??`, `?.`) makes its subject and the
//!   value its right side yields in its result register, where only it
//!   reads them; an `and` or an `or` that only a branch reads makes no
//!   value, and its parts jump (`short_jumps`);
//! - `a > b` is `le a, b` then `not`, `a >= b` is `lt a, b` then `not`,
//!   `a != b` is `eq` then `not`: the operands keep their order, so the
//!   interpreter's error wording does too. A comparison only a branch
//!   reads is the branch's fused jump, with the same operator on the
//!   same operands (`compare_jump`);
//! - a step mark is `steps k, 1` (k the loop nesting where it sits), a
//!   loop starts with `steps k, 0` before its condition and ends with
//!   `steps k-1, 0`, where `break` lands, folded into the next
//!   statement's mark when that follows at once. The iteration's tick is
//!   the body's own first mark, after the condition's test;
//! - a captured slot that something can write after a closure took it
//!   ([`crate::lower::cir::shared`]) has a register that carries a cell,
//!   fresh each time its block runs, in a register nothing else uses. Any
//!   other captured slot has a register like any slot's, and `closure`
//!   copies it;
//! - a `try` is `try.enter`, the body (the handler's range), the catch
//!   and the finally, each ending with `try.leave 0`; `break`, `continue`
//!   and `snuff` leave each `try` they cross first (`try.leave 1` for one
//!   whose finally they leave), a snuffed value waiting in a register no
//!   finally writes. No tail call is emitted, so none sits in a try;
//! - a burn is the state map, `burn.enter`, `comp.enter` (with an
//!   `unburn`), the body, `comp.leave`, `burn.leave`, with its region and
//!   the region's row. A string literal label is the region's constant;
//!   any other is the region's register, the label's value, evaluated
//!   before the state map, with a `nop` after `burn.enter` at the label's
//!   position. `break` and `continue` leave every try and burn they cross,
//!   innermost first, then jump, with nothing after the jump; `snuff`
//!   leaves only the tries (its `ret` closes the burns, and a `try.leave`
//!   the burns inside its try). A body that ends in one of those (or in
//!   `cough`) ends the row there, with no closing pair no run reaches. A
//!   `burn.op` outside every burn of its function marks the function
//!   `requires_burn`;
//! - the top level's `chain` statements are `chain.make` with `C = 1`, and
//!   its one normal end returns a map of every name its statements
//!   declare, so a run can answer `--light` as the tree-walker does;
//! - each `pack` root and chain step but the last is checked where the
//!   tree-walker checks it, right after it is evaluated: one that fails
//!   goes straight to `pack` or `chain.make`, which raises its error;
//! - an index read is `getindex` and a plain index store `setindex`, at
//!   the expression's or the statement's position, each followed by the
//!   `nop`s that carry the index's position (and a store's, the
//!   object's): the VM raises each error at the position the tree-walker
//!   gives it, and never dispatches the `nop`s. A compound index store
//!   and a compound member store read before they store, and their errors
//!   are the store's: a `nop` more after the read says so, and one after
//!   an `o?.name` that what is not there is null;
//! - every instruction gets the span of the CIR instruction it came from,
//!   and the line table keeps a row wherever the span changes from the
//!   instruction before it.
//!
//! Where what the writer asks lies:
//! - what an instruction is asked by its id (the instruction, its block
//!   and its place there, its positions, what it is nested in, the
//!   outermost loop around it) lies in one table for the whole module,
//!   filled by one walk before the first function is written
//!   ([`table::Places`]). The same walk leaves, for each function, who
//!   reads each of its values;
//! - what a value is asked by its number lies in lists of its function's
//!   length ([`values`]): what `plan` decided for it, the register it has,
//!   the position after which that register is free;
//! - the free registers are a set of bits ([`regs::RegSet`]);
//! - the constants of the pool stay behind the standard keyed hash: their
//!   text is the script's own.

use crate::lower::cir::ir::{
    self, Block, BurnNode, Const, Func, FuncId, Instr, Kind, Piece, ShortOp, TryId, Ty, ValueId,
    VarId,
};
use crate::lower::ids::{IdMap as HashMap, IdSet as HashSet, List, New as _};
use crate::syntax::ast::{AssignOp, BinOp, BurnClass, UnOp};
use crate::syntax::span::Span;
use cig_bytecode::opcode::note;
use cig_bytecode::{
    self as bc, verify_module, wide_prefix, BurnRegion, Constant, HandlerEntry, Instr as Word,
    LineEntry, Op, Operand, RegionLabel, RegionRow, SpanBase, UpvalDesc, UpvalKind, LIST_MOST,
    MAX_FUNCTION_DEPTH, MAX_REG_COUNT, RESERVED_U32,
};
use std::collections::hash_map::Entry;
use std::collections::HashMap as TextMap;
use std::fmt;

mod regs;
mod table;
mod values;
use regs::RegSet;
use table::{Around, BlockAt, ForAt, FuncAt, Place, Places};
use values::{Deaths, Home, Made};

/// Why a module was not lowered.
#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// The program uses a construct this part of the lowering does not
    /// cover yet.
    Refused { construct: String, span: Span },
    /// A function past a limit of the format: its frame, an operand's
    /// widest form, the nesting of functions.
    Limit { what: String, span: Span },
    /// The lowering made a module the verifier refuses: a bug here.
    Internal(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Refused { construct, span } => write!(
                f,
                "{}:{}: {construct} is not lowered to bytecode yet",
                span.line, span.col
            ),
            Error::Limit { what, span } => write!(f, "{}:{}: {what}", span.line, span.col),
            Error::Internal(e) => write!(f, "the bytecode lowering made a bad module: {e}"),
        }
    }
}

/// The construct a CIR instruction kind is, when this part refuses the
/// kind whatever its operands: `None` for a kind it lowers, which is
/// every kind. One is still refused for what it names: a `pack` whose
/// roots run a pull or a function.
pub fn refused_kind(kind: &Kind) -> Option<&'static str> {
    match kind {
        Kind::Step(_)
        | Kind::Const(_)
        | Kind::Load(_)
        | Kind::Decl(..)
        | Kind::Store(..)
        | Kind::Unary(..)
        | Kind::Binary(..)
        | Kind::Short { .. }
        | Kind::MakeList(_)
        | Kind::MakeMap(_)
        | Kind::Key(_)
        | Kind::Interp(_)
        | Kind::Member { .. }
        | Kind::Index { .. }
        | Kind::SetIndex { .. }
        | Kind::SetMember { .. }
        | Kind::Closure(_)
        | Kind::CallBuiltin { .. }
        | Kind::CallUser { .. }
        | Kind::CallValue { .. }
        | Kind::CallMethod { .. }
        | Kind::Exhale(_)
        | Kind::If { .. }
        | Kind::Loop { .. }
        | Kind::ForEach { .. }
        | Kind::Yield(_)
        | Kind::Ret(_)
        | Kind::Break
        | Kind::Continue
        | Kind::Prelude(_)
        | Kind::Try { .. }
        | Kind::LeaveTry { .. }
        | Kind::Throw(_)
        | Kind::BurnOp { .. }
        | Kind::MakeChain { .. }
        | Kind::PackDecl(_)
        | Kind::Burn(_) => None,
    }
}

/// Lower a verified CIR module to bytecode, and verify what came out.
pub fn lower(m: &ir::Module) -> Result<bc::Module, Error> {
    lower_indexed(m).map(|(module, _)| module)
}

/// [`lower`], with the CIR function behind each function of the module:
/// element `i` is the function the module's function `i` was lowered
/// from, in the module's own numbering (pre-order, 0 the top level: the
/// verifier's, the VM's and the disassembly's). A CIR function no
/// `closure` makes is in no module and is not listed.
pub fn lower_indexed(m: &ir::Module) -> Result<(bc::Module, Vec<FuncId>), Error> {
    let (module, order) = lower_unverified(m)?;
    match verify_module(&module) {
        Ok(_) => Ok((module, order)),
        Err(e) => Err(broken(&e)),
    }
}

/// The lowering wrote a module its own verifier refuses.
pub(super) fn broken(e: &bc::VerifyError) -> Error {
    Error::Internal(format!("it does not verify: {e} (rule `{}`)", e.rule()))
}

/// [`lower_indexed`] for a caller that verifies the module itself, and
/// goes on with the proof.
pub(super) fn lower_unverified(m: &ir::Module) -> Result<(bc::Module, Vec<FuncId>), Error> {
    // The slot each pull's closure is declared into, module-wide: a
    // function calls a pull of an enclosing one through that slot's cell,
    // unless the pull needs no closure and is called by its index.
    let pull_slot = crate::lower::cir::free::pull_slots(m);
    let shared = crate::lower::cir::shared::shared(m);
    let mut celled: HashMap<FuncId, Vec<VarId>> = HashMap::new();
    for (v, info) in m.vars.iter().enumerate() {
        if shared.get(v).copied().unwrap_or(false) {
            celled.entry(info.owner).or_default().push(VarId(v as u32));
        }
    }
    let cx = Cx {
        m,
        places: Places::of(m)?,
        pull_slot,
        shared,
        celled,
    };
    let main = m
        .funcs
        .first()
        .ok_or_else(|| Error::Internal("the module has no top level".into()))?;
    let (mut main, ids) = cx.function(0, main, 1)?;
    let mut order = Vec::new();
    ids.preorder(&mut order);
    // The module's numbering exists now: each table of callees takes the
    // index of the function it names. A function made by two `closure`s
    // is in the module twice, and its first index serves: a function
    // called by index has no upvalues, so its copies are the same.
    let mut index_of: HashMap<FuncId, u32> = HashMap::new();
    for (i, id) in order.iter().enumerate() {
        index_of.entry(*id).or_insert(i as u32);
    }
    fill_callees(&mut main, &ids, &index_of)?;
    let module = bc::Module {
        source_name: m.file.clone(),
        main,
    };
    Ok((module, order))
}

/// The CIR function a lowered function came from, and its children's, in
/// the order the function's `children` holds them: a tree shaped as the
/// module is. Beside each, the functions it calls by index, in the order
/// of its table of callees.
struct Ids {
    id: FuncId,
    children: Vec<Ids>,
    callees: Vec<FuncId>,
}

/// Write each function's table of callees: the module's index of each
/// function `ids` lists for it. A function called by index that no
/// `closure` makes is in no module: a bug of the lowering, which makes a
/// closure of every pull.
fn fill_callees(
    f: &mut bc::Function,
    ids: &Ids,
    index_of: &HashMap<FuncId, u32>,
) -> Result<(), Error> {
    f.callees = ids
        .callees
        .iter()
        .map(|id| {
            index_of.get(id).copied().ok_or_else(|| {
                Error::Internal(format!(
                    "function {} is called by index and is not in the module",
                    id.0
                ))
            })
        })
        .collect::<Result<_, _>>()?;
    for (child, ids) in f.children.iter_mut().zip(&ids.children) {
        fill_callees(child, ids, index_of)?;
    }
    Ok(())
}

impl Ids {
    /// The ids as the module numbers its functions.
    fn preorder(&self, out: &mut Vec<FuncId>) {
        out.push(self.id);
        for c in &self.children {
            c.preorder(out);
        }
    }
}

/// Parse, check, lower to CIR, run `passes`, lower to bytecode.
pub fn compile(
    source: &str,
    file: &str,
    passes: &[&dyn crate::lower::cir::pass::Pass],
) -> Result<bc::Module, CompileError> {
    let m = crate::lower::cir::lower_source(source, file).map_err(CompileError::Lower)?;
    finish(m, passes)
}

/// [`compile`] for a script that has already been parsed and checked:
/// lower to CIR, run `passes`, lower to bytecode.
pub fn compile_program(
    program: &crate::syntax::ast::Program,
    file: &str,
    passes: &[&dyn crate::lower::cir::pass::Pass],
) -> Result<bc::Module, CompileError> {
    let m = crate::lower::cir::lower_program(program, file).map_err(CompileError::Lower)?;
    finish(m, passes)
}

fn finish(
    mut m: ir::Module,
    passes: &[&dyn crate::lower::cir::pass::Pass],
) -> Result<bc::Module, CompileError> {
    crate::lower::cir::pass::run_passes(&mut m, passes).map_err(CompileError::Verify)?;
    lower(&m).map_err(CompileError::Bytecode)
}

#[derive(Debug)]
pub enum CompileError {
    Lower(crate::lower::cir::LowerError),
    Verify(crate::lower::cir::pass::PassError),
    Bytecode(Error),
}

/// `--emit bc`: the format crate's disassembly, then each function's line
/// table (pre-order, as the disassembly numbers functions): `pc line:col`.
pub fn disassemble(m: &bc::Module) -> String {
    let mut out = bc::disasm::disassemble_module(m);
    let mut fns = Vec::new();
    preorder(&m.main, &mut fns);
    out.push('\n');
    for (i, f) in fns.iter().enumerate() {
        out.push_str(&format!("; fn {i} lines:"));
        for row in &f.lines {
            out.push_str(&format!(
                " {}@{}:{}",
                row.pc,
                f.span_base.line.saturating_add(row.line_off),
                row.col
            ));
        }
        out.push('\n');
    }
    out
}

fn preorder<'f>(f: &'f bc::Function, out: &mut Vec<&'f bc::Function>) {
    out.push(f);
    for c in &f.children {
        preorder(c, out);
    }
}

/// The number a module calls the builtin `name` by, for a call the
/// lowering itself writes.
fn builtin(name: &str) -> Result<u32, Error> {
    crate::stdlib::builtin_index(name)
        .ok_or_else(|| Error::Internal(format!("no `{name}` in the catalogue")))
}

struct Cx<'m> {
    m: &'m ir::Module,
    /// Every instruction's place, by its id.
    places: Places<'m>,
    pull_slot: HashMap<FuncId, VarId>,
    /// By `VarId`: the slot is captured and needs a cell
    /// ([`crate::lower::cir::shared`]).
    shared: Vec<bool>,
    /// The slots whose register carries a cell, by the function that owns
    /// them, ascending.
    celled: HashMap<FuncId, Vec<VarId>>,
}

impl<'m> Cx<'m> {
    /// Lower one function, narrow jumps first; if a jump's offset does not
    /// fit 16 bits, again with every jump wide. A fused compare-and-jump
    /// whose offset does not fit its signed 8-bit field is lowered again
    /// as a compare into a register and a `test`, which reaches as far as
    /// any jump. `at` is the function's index in the module.
    fn function(&self, at: usize, f: &'m Func, depth: u32) -> Result<(bc::Function, Ids), Error> {
        if depth > MAX_FUNCTION_DEPTH {
            return Err(Error::Limit {
                what: format!(
                    "functions nest more than {MAX_FUNCTION_DEPTH} deep, the bytecode's limit"
                ),
                span: f.span,
            });
        }
        let (mut wide, mut far) = (false, HashSet::new());
        loop {
            match FnLower::new(self, at, f, depth, wide, far.clone()).run() {
                Ok((x, children, callees)) => {
                    let ids = Ids {
                        id: f.id,
                        children,
                        callees,
                    };
                    return Ok((x, ids));
                }
                Err(Retry::Error(e)) => return Err(e),
                Err(Retry::Wide) if !wide => wide = true,
                Err(Retry::Wide) => {
                    return Err(Error::Internal("a wide jump that does not fit".into()))
                }
                // Each retry takes at least one more site to the long form,
                // so this ends.
                Err(Retry::Far(sites)) => {
                    let before = far.len();
                    far.extend(sites);
                    if far.len() == before {
                        return Err(Error::Internal("a fused jump that does not fit".into()));
                    }
                }
            }
        }
    }
}

enum Retry {
    Wide,
    /// These fused compare-and-jump sites (numbered in the order they are
    /// lowered) are too far from their targets.
    Far(Vec<usize>),
    Error(Error),
}

impl From<Error> for Retry {
    fn from(e: Error) -> Retry {
        Retry::Error(e)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum ConstKey<'a> {
    Bool(bool),
    Int(i64),
    Float(u64),
    Str(&'a str),
}

/// A literal a register can be loaded with: the pool's kinds, and null.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Lit<'a> {
    Null,
    Bool(bool),
    Int(i64),
    Float(u64),
    Str(&'a str),
}

impl<'a> Lit<'a> {
    fn of(c: &'a Const) -> Lit<'a> {
        match c {
            Const::Null => Lit::Null,
            Const::Bool(b) => Lit::Bool(*b),
            Const::Int(x) => Lit::Int(*x),
            Const::Float(x) => Lit::Float(x.to_bits()),
            Const::Str(x) => Lit::Str(x),
        }
    }
}

/// One operand of a list form, before it has a place in the function's
/// table: the register its value is in, or a literal.
#[derive(Clone, Copy)]
enum Src<'a> {
    Reg(u32),
    Lit(Lit<'a>),
}

/// Which list form: what stands beside `A` and the list.
#[derive(Clone, Copy)]
enum Form {
    /// `callb.l A, B, L`: the builtin's index in the catalogue.
    Builtin(u32),
    /// `callm.l A, K, L`: the constant that holds the method's name.
    Method(u32),
    /// `interp.l A, L`.
    Interp,
    /// `listof A, L`.
    List,
    /// `mapof A, L`.
    Map,
}

/// The most lists a function's table holds: what a list form's widened
/// operand can name. A list past it is not made, and its instruction is
/// written as a window form.
const LISTS_MOST: usize = 1 << 16;

/// Whether `kind` is lowered as a list form: one instruction that reads
/// every operand where it lies, a register or a constant, and then writes
/// its result register and no other. Decided from the instruction alone,
/// before anything is lowered, since `plan` places values by it.
///
/// A call is one only with a single operand: a method on its receiver
/// alone, a builtin of one argument. Counted on the VM, a builtin takes
/// its arguments side by side, and a window has them so already: two
/// moves in the fast loop's first tier, about 40 instructions each. A
/// list form of two operands has to stand them side by side itself, at
/// no less, and pays the second tier a frame of its own on top
/// (`xs.contains(3)`: 286 instructions of the VM's own as a window, 318
/// as a list). One operand is handed over where it lies, with nothing
/// copied, and there the list form is the cheaper by 35 to 110.
fn listed(kind: &Kind) -> bool {
    fits_a_list(kind)
        && match kind {
            Kind::CallBuiltin { args, .. } => args.len() == 1,
            Kind::CallMethod { args, .. } => args.is_empty(),
            _ => true,
        }
}

/// Whether a list can hold the operands of `kind`.
fn fits_a_list(kind: &Kind) -> bool {
    match kind {
        Kind::CallBuiltin { args, .. } => (1..=LIST_MOST).contains(&args.len()),
        // The receiver is the list's first operand.
        Kind::CallMethod { args, .. } => args.len() < LIST_MOST,
        // No piece at all is the empty string, a list of one constant.
        Kind::Interp(pieces) => pieces.len() <= LIST_MOST,
        Kind::MakeList(vs) => (1..=LIST_MOST).contains(&vs.len()),
        // A key and a value in turn, every key one the script wrote, and
        // no key twice: a later one would take the earlier one's place.
        Kind::MakeMap(kv) => {
            !kv.is_empty()
                && kv.len() * 2 <= LIST_MOST
                && kv.iter().enumerate().all(|(n, (k, _))| match k {
                    ir::MapKey::Static(name) => !kv[..n]
                        .iter()
                        .any(|(other, _)| matches!(other, ir::MapKey::Static(o) if o == name)),
                    ir::MapKey::Dyn(..) => false,
                })
        }
        _ => false,
    }
}

/// Whether `kind` is lowered to one instruction that writes its result
/// register alone, once it has the result: a list form, or the window
/// form of a call or a literal with nothing in its window (a builtin
/// called with no argument, `[]`, `{}`). Such a value can be made in a
/// register held for another: a slot, a window, a value block's.
fn writes_only_its_result(kind: &Kind, listed: bool) -> bool {
    listed
        || match kind {
            Kind::CallBuiltin { args, .. } => args.is_empty(),
            Kind::MakeList(vs) => vs.is_empty(),
            Kind::MakeMap(kv) => kv.is_empty(),
            _ => false,
        }
}

/// Whether an instruction of this kind may change what a list or a map holds that was
/// evaluated before it. One that calls may, and one that has a block of its own. Reading,
/// computing and making a new value don't, and an error that one of those raises comes before
/// anybody sees the text that they stand in.
fn may_change_a_value(kind: &Kind) -> bool {
    !matches!(
        kind,
        Kind::Step(_)
            | Kind::Const(_)
            | Kind::Prelude(_)
            | Kind::Load(_)
            | Kind::Unary(..)
            | Kind::Binary(..)
            | Kind::Member { .. }
            | Kind::Index { .. }
            | Kind::Key(_)
            | Kind::Interp(_)
            | Kind::MakeList(_)
            | Kind::MakeMap(_)
            | Kind::Closure(_)
    )
}

#[derive(Clone, Copy)]
struct Label(usize);

/// Where a label is.
#[derive(Clone, Copy)]
enum Placed {
    Nowhere,
    At(usize),
    /// Where the other one is: a condition's own way out is the way out of
    /// the branch that reads it, which has its label later.
    With(Label),
}

/// A jump whose offset is written once its target is placed.
struct Patch {
    pc: usize,
    op: Op,
    a: u32,
    wide: bool,
    target: Label,
    /// A fused compare-and-jump (ABC, the offset in a signed 8-bit `C`):
    /// its `B` and its site number.
    fused: Option<(u32, usize)>,
}

/// A comparison whose only reader is the branch right after it: lowered
/// there, as a jump, with the comparison's own position.
#[derive(Clone, Copy)]
struct PendingCmp {
    op: BinOp,
    a: ValueId,
    b: ValueId,
    span: Span,
}

/// The comparison that holds where `op` does not. (A comparison that has no
/// answer raises, whichever of the two asks.)
fn opposite(op: BinOp) -> BinOp {
    match op {
        BinOp::Eq => BinOp::Ne,
        BinOp::Ne => BinOp::Eq,
        BinOp::Lt => BinOp::Ge,
        BinOp::Le => BinOp::Gt,
        BinOp::Gt => BinOp::Le,
        BinOp::Ge => BinOp::Lt,
        other => other,
    }
}

struct LoopCx {
    /// Where `continue` goes: back to the condition (`loop`), or on to
    /// the next item (`jmp`).
    cont: Label,
    cont_op: Op,
    exit: Label,
    /// How many tries and burns were open in this function when the loop
    /// started: `break` and `continue` leave every one opened since.
    open: usize,
}

/// A `try` or a burn the code being lowered sits in.
#[derive(Clone, Copy)]
enum OpenCx {
    Try {
        id: TryId,
        /// In its finally: a way out drops what the finally had pending
        /// (`try.leave 1`) instead of running it (`try.leave 0`).
        in_finally: bool,
        /// The way that is being lowered has left it already ([`Kind::LeaveTry`]).
        is_left: bool,
        /// It has a finally that such a way goes through.
        has_a_finally: bool,
        /// How many loops were open around it.
        loops: usize,
    },
    Burn {
        /// It has an `unburn { }` (and is not unlit): `comp.leave` first.
        comp: bool,
    },
}

/// What a `pack` root or a chain step is checked for as soon as it is
/// evaluated, as the tree-walker checks it.
#[derive(Clone, Copy)]
enum Part {
    /// A string that is not empty once trimmed.
    Root,
    /// A function or a chain.
    Step,
}

/// A check of one `pack` root or chain step: when it fails, the run goes
/// to `to`, the `pack` or `chain.make` (its window built), which raises
/// that part's own error before it looks at the parts not evaluated yet.
#[derive(Clone, Copy)]
struct PartCheck {
    v: ValueId,
    part: Part,
    to: Label,
}

/// Where a slot lives in the function that names it.
#[derive(Clone, Copy)]
enum Slot {
    /// Its own register (a cell when a closure captures it).
    Reg(u32),
    /// An enclosing function's: the upvalue at this index.
    Up(u32),
}

/// Where a `yield` sends its value.
enum YieldTo {
    /// A short-circuit's result register.
    Reg(u32),
    /// The branch it is a condition of: the jump leaves for `to` where the
    /// value is truthy, or falsy, as `when` says.
    Exit { when: bool, to: Label },
}

struct FnLower<'c, 'm> {
    cx: &'c Cx<'m>,
    /// The function's index in the module: the module's table answers
    /// for its instructions under it.
    at: usize,
    f: &'m Func,
    depth: u32,
    wide_jumps: bool,
    code: Vec<Word>,
    rows: Vec<(u32, Span)>,
    consts: Vec<Constant>,
    const_index: TextMap<ConstKey<'m>, u32>,
    children: Vec<bc::Function>,
    /// Beside `children`: the CIR function each one came from.
    child_ids: Vec<Ids>,
    /// The functions this one calls by index, each once: a `callf`'s `K`
    /// is its place here. The function's table of callees is made from
    /// it when the module's numbering exists.
    callees: Vec<FuncId>,
    /// The function's table of operand lists, each list once, and where
    /// each is.
    lists: Vec<Vec<Operand>>,
    list_index: HashMap<Vec<Operand>, u32>,
    labels: Vec<Placed>,
    patches: Vec<Patch>,
    /// The frame's length so far, and the registers below it that are
    /// free.
    frame: u32,
    free_regs: RegSet,
    var_reg: HashMap<VarId, u32>,
    /// The function's blocks, its body first, and the number the module's
    /// table gives the first: an instruction's block is counted from it.
    blocks: &'c [BlockAt<'m>],
    first_block: usize,
    /// What the module's walk left for the function: who reads each of
    /// its values, its `for`s, its last position.
    walked: &'c FuncAt,
    /// By value: what `plan` decided for it, the register it has while it
    /// is live, and the values that are dead after the instruction with
    /// each position finishes.
    made: List<Made>,
    homes: List<Home>,
    deaths: Deaths,
    /// `exhale` parts and interpolation pieces to turn to text before or
    /// after an instruction, where the tree-walker evaluates them (keyed
    /// by the instruction), and the register holding each text.
    show_before: HashMap<ir::InstrId, Vec<(Shown, ValueId)>>,
    show_after: HashMap<ir::InstrId, Vec<(Shown, ValueId)>>,
    text_of: HashMap<Shown, u32>,
    loops: Vec<LoopCx>,
    yields: Vec<YieldTo>,
    /// The function's handler table, and the tries and burns open where
    /// the lowering is, innermost last.
    handlers: Vec<HandlerEntry>,
    open: Vec<OpenCx>,
    /// The function's burn regions and their pc ranges.
    regions: Vec<BurnRegion>,
    region_rows: Vec<RegionRow>,
    /// A `burn.op` sits outside every burn of this function: it is marked
    /// `requires_burn`.
    bare_op: bool,
    /// `pack` roots and chain steps to check where they are evaluated, and
    /// the label each `pack` or `chain.make` takes for the checks' jumps.
    check_before: HashMap<ir::InstrId, Vec<PartCheck>>,
    check_after: HashMap<ir::InstrId, Vec<PartCheck>>,
    part_to: HashMap<ir::InstrId, Label>,
    /// `pack` statements whose roots run script code.
    pack_runs_code: HashSet<ir::InstrId>,
    /// Where a `snuff` inside a try puts its value before the finallys it
    /// crosses run: registers from `fresh`, which no other value is ever
    /// given, so no finally writes them. A `snuff` in one of those finallys
    /// has another ([`FnLower::ret_reg`]).
    ret_regs: Vec<u32>,
    /// The one that a `snuff` takes here, by its place among them.
    ret_reg: usize,
    /// So many of them the code around has taken, from that place on.
    ret_taken: usize,
    /// The register that has the value of the `ret` behind the tries that
    /// are being left.
    waits: Option<u32>,
    span: Span,
    /// The fused compare-and-jump sites lowered so far, and the ones to
    /// lower in the long form (too far for a signed 8-bit offset).
    fused_sites: usize,
    far: HashSet<usize>,
    /// Each value block's (`and`, `or`, `??`, `?.`) result register,
    /// taken when the first value made in it is made (or the block's own
    /// value is), and whether the block's value owns it (it was taken for
    /// the block alone).
    short_reg: HashMap<ir::InstrId, (u32, bool)>,
    /// Windows taken before their call, when its first such argument is
    /// made.
    windows: HashMap<ir::InstrId, u32>,
    /// Constants inside a loop, loaded once before the outermost loop
    /// around them (`plan` says when that is exact): each such loop's
    /// literals, in order, and the register each literal of the loop
    /// being lowered holds (none for one made where it is read).
    hoist_at: HashMap<ir::InstrId, Vec<Lit<'m>>>,
    hoisted: Vec<Option<u32>>,
    /// Comparisons and `not`s whose one reader is the branch right after
    /// them, waiting for it.
    pending: HashMap<ValueId, PendingCmp>,
    pending_not: HashMap<ValueId, ValueId>,
    /// The way out of each `and` and `or` written as jumps, until the branch
    /// that reads it says where that goes.
    exits: HashMap<ValueId, Label>,
    /// The last instruction is `steps k, 0` at this pc.
    steps0: Option<(usize, u32)>,
    /// The pc the last label was placed at.
    last_placed: Option<usize>,
}

impl<'c, 'm> FnLower<'c, 'm> {
    fn new(
        cx: &'c Cx<'m>,
        at: usize,
        f: &'m Func,
        depth: u32,
        wide_jumps: bool,
        far: HashSet<usize>,
    ) -> Self {
        let (first_block, blocks) = cx.places.blocks_of(at);
        FnLower {
            cx,
            at,
            f,
            depth,
            wide_jumps,
            // About a word an instruction, and a row a word.
            code: Vec::with_capacity(cx.places.func(at).positions as usize / 2),
            rows: Vec::with_capacity(cx.places.func(at).positions as usize / 2),
            consts: Vec::new(),
            const_index: TextMap::new(),
            children: Vec::new(),
            child_ids: Vec::new(),
            callees: Vec::new(),
            lists: Vec::new(),
            list_index: HashMap::new(),
            labels: Vec::new(),
            patches: Vec::new(),
            frame: 0,
            free_regs: RegSet::default(),
            var_reg: HashMap::new(),
            blocks,
            first_block,
            walked: cx.places.func(at),
            made: List::with_room(f.vals.len()),
            homes: List::with_room(f.vals.len()),
            deaths: Deaths::default(),
            show_before: HashMap::new(),
            show_after: HashMap::new(),
            text_of: HashMap::new(),
            loops: Vec::new(),
            yields: Vec::new(),
            handlers: Vec::new(),
            open: Vec::new(),
            regions: Vec::new(),
            region_rows: Vec::new(),
            bare_op: false,
            check_before: HashMap::new(),
            check_after: HashMap::new(),
            part_to: HashMap::new(),
            pack_runs_code: HashSet::new(),
            ret_regs: Vec::new(),
            ret_reg: 0,
            ret_taken: 0,
            waits: None,
            span: f.span,
            fused_sites: 0,
            far,
            short_reg: HashMap::new(),
            windows: HashMap::new(),
            hoist_at: HashMap::new(),
            hoisted: Vec::new(),
            pending: HashMap::new(),
            pending_not: HashMap::new(),
            exits: HashMap::new(),
            steps0: None,
            last_placed: None,
        }
    }

    fn run(mut self) -> Result<(bc::Function, Vec<Ids>, Vec<FuncId>), Retry> {
        let f = self.f;
        // Parameters are the frame's first registers.
        for p in &f.params {
            let r = self.alloc();
            self.var_reg.insert(*p, r);
        }
        // Then the slots with a cell, before any code: a register with one
        // sits below every call's window, so no callee's frame lies over it
        // (`alloc_top`), wherever in a loop its slot is first declared. A
        // `for` item is its loop window's (`for_each`).
        if let Some(celled) = self.cx.celled.get(&f.id) {
            let items: HashSet<VarId> = self.walked.fors.iter().map(|x| x.item).collect();
            for &v in celled {
                if !self.var_reg.contains_key(&v) && !items.contains(&v) {
                    let r = self.fresh(1);
                    self.var_reg.insert(v, r);
                }
            }
        }
        self.plan();
        self.liveness();
        // A shared parameter is a cell from the call's start.
        for p in &f.params {
            if self.celled(*p) {
                let r = self.var_reg[p];
                self.abc(Op::CELLNEW, r, 0, 0)?;
            }
        }
        self.block(&f.body)?;
        if !ends(&f.body) {
            self.top_level_end()?;
        }
        self.patch()?;
        let reg_count = self.frame.max(1);
        if reg_count > MAX_REG_COUNT {
            return Err(Error::Limit {
                what: format!(
                    "the function needs {reg_count} registers, past the frame limit of {MAX_REG_COUNT}"
                ),
                span: f.span,
            }
            .into());
        }
        let (span_base, lines) = self.line_table();
        let kind = match f.kind {
            ir::FuncKind::Main => bc::FuncKind::Main,
            ir::FuncKind::Pull => bc::FuncKind::Pull,
            ir::FuncKind::Lambda => bc::FuncKind::Lambda,
        };
        let arity = u16::try_from(f.params.len()).map_err(|_| Error::Limit {
            what: "a function with more than 65,535 parameters".into(),
            span: f.span,
        })?;
        let (child_ids, callees) = (self.child_ids, self.callees);
        let function = bc::Function {
            name: f.name.clone().unwrap_or_default(),
            kind,
            reg_count,
            arity,
            requires_burn: self.bare_op,
            // The parent fills these in at its `closure`.
            upvalues: Vec::new(),
            constants: self.consts,
            // Filled in when every function has its index (`fill_callees`).
            callees: Vec::new(),
            lists: self.lists,
            children: self.children,
            regions: self.regions,
            handlers: self.handlers,
            instrs: self.code,
            span_base,
            lines,
            region_rows: {
                // Outer regions first, as the source nests them.
                let mut rows = self.region_rows;
                rows.sort_by_key(|r| (r.pc_start, std::cmp::Reverse(r.pc_end)));
                rows
            },
        };
        Ok((function, child_ids, callees))
    }

    /// The top level's only normal end (it has no `snuff`): a map of every
    /// name a statement of its block declares, in the order the
    /// tree-walker declares them (the pulls, then the rest), each with its
    /// value now (one with a cell read through it, as every read of its
    /// register is), so a run can declare them in the interpreter's
    /// globals for `--light`. With no such name it returns null.
    fn top_level_end(&mut self) -> Result<(), Error> {
        let mut slots: Vec<VarId> = Vec::new();
        if self.f.kind == ir::FuncKind::Main {
            for i in &self.f.body.instrs {
                if let Kind::Decl(v, _) | Kind::MakeChain { name: v, .. } = &i.kind {
                    slots.push(*v);
                }
            }
            // The pulls first, as the script writes them, wherever among
            // the statements each is made: the tree-walker declares them
            // at the top level's start. A slot is numbered where its name
            // is met, so among the pulls the numbers are that order. (A
            // function literal bound to a name has a slot in the same map,
            // and is declared where its statement stands.)
            let pull = |f: &FuncId| {
                let f = self.cx.m.funcs.get(f.0 as usize);
                f.is_some_and(|f| f.kind == ir::FuncKind::Pull)
            };
            let pulls: HashSet<VarId> = self
                .cx
                .pull_slot
                .iter()
                .filter(|(f, _)| pull(f))
                .map(|(_, v)| *v)
                .collect();
            slots.sort_by_key(|v| match pulls.contains(v) {
                true => (0, v.0),
                false => (1, 0),
            });
        }
        let mut names: Vec<(&'m str, u32)> = Vec::new();
        for v in slots {
            let name = self
                .var_info(v)
                .map(|x| x.name.as_str())
                .ok_or_else(|| Error::Internal(format!("no slot {}", v.0)))?;
            let r = self.var(v)?;
            names.push((name, r));
        }
        let r = self.alloc();
        if names.is_empty() {
            self.abc(Op::LOADNULL, r, 0, 0)?;
        } else {
            self.abc(Op::NEWMAP, r, (names.len() as u32).min(0xFFFF), 0)?;
            let k = self.alloc();
            for (name, x) in names {
                let c = self.konst(ConstKey::Str(name));
                self.abx(Op::LOADK, k, c)?;
                self.abc(Op::INSERTMAP, r, k, x)?;
            }
        }
        self.abc(Op::RET, r, 0, 0)
    }

    // ----- registers -------------------------------------------------------------

    fn alloc(&mut self) -> u32 {
        match self.free_regs.pop_first() {
            Some(r) => r,
            None => {
                self.frame += 1;
                self.frame - 1
            }
        }
    }

    /// `n` consecutive free registers, the lowest run there is: a run of
    /// freed registers, or one that ends where the frame grows.
    fn alloc_window(&mut self, n: u32) -> u32 {
        let mut run: Option<(u32, u32)> = None;
        let mut first = None;
        for r in self.free_regs.iter() {
            run = match run {
                Some((s, len)) if s + len == r => Some((s, len + 1)),
                _ => Some((r, 1)),
            };
            if let Some((s, len)) = run {
                if len == n {
                    first = Some(s);
                    break;
                }
            }
        }
        let first = first.unwrap_or_else(|| match run {
            // A free run that reaches the frame's end continues past it.
            Some((s, len)) if s + len == self.frame => s,
            _ => self.frame,
        });
        for r in first..first + n {
            if !self.free_regs.remove(r) && r >= self.frame {
                self.frame = r + 1;
            }
        }
        first
    }

    /// A `call`'s window: `n` consecutive registers above every register
    /// in use. The callee's frame starts at the window's second register
    /// and runs over everything above it, so no register that holds a
    /// value across the call may sit there (docs/BYTECODE.md, `call`).
    fn alloc_top(&mut self, n: u32) -> u32 {
        let mut top = self.frame;
        while top > 0 && self.free_regs.contains(top - 1) {
            top -= 1;
        }
        for r in top..top + n {
            if !self.free_regs.remove(r) && r >= self.frame {
                self.frame = r + 1;
            }
        }
        top
    }

    /// What the module's table holds for an instruction of this function.
    #[inline]
    fn place_of(&self, id: ir::InstrId) -> Option<&'c Place<'m>> {
        self.cx.places.get(self.at, id)
    }

    /// The instruction of this function with this id.
    #[inline]
    fn instr_at(&self, id: ir::InstrId) -> Option<&'m Instr> {
        self.place_of(id).map(|p| p.instr)
    }

    /// The instruction that makes a value.
    #[inline]
    fn def_of(&self, v: ValueId) -> Option<&'m Instr> {
        let info = self.f.vals.get(v.0 as usize)?;
        self.instr_at(info.def)
    }

    /// Whether `call` is lowered to a `call`: its window is a frame's start.
    fn makes_frame(&self, call: ir::InstrId) -> bool {
        self.instr_at(call)
            .is_some_and(|i| matches!(i.kind, Kind::CallUser { .. } | Kind::CallValue { .. }))
    }

    /// `n` registers past every register used so far, never freed.
    fn fresh(&mut self, n: u32) -> u32 {
        let first = self.frame;
        self.frame += n;
        first
    }

    fn free(&mut self, r: u32) {
        if r < self.frame {
            self.free_regs.insert(r);
        }
    }

    /// Whether `i` is a statement directly in the top level's block (none
    /// in a pull or a lambda is).
    fn top_level(&self, i: &Instr) -> bool {
        self.f.kind == ir::FuncKind::Main && self.place_of(i.id).is_some_and(|p| p.parent.is_none())
    }

    fn var_info(&self, v: VarId) -> Option<&'m ir::VarInfo> {
        self.cx.m.vars.get(v.0 as usize)
    }

    /// A slot this function owns whose register carries a cell: some
    /// closure holds it, and something can write it after the closure
    /// took it. A slot closures only copy is a register like any other.
    fn celled(&self, v: VarId) -> bool {
        self.shared(v) && self.var_info(v).is_some_and(|x| x.owner == self.f.id)
    }

    /// Whether the slot, whichever function owns it, is one a write can
    /// change behind the back of whoever read it.
    fn shared(&self, v: VarId) -> bool {
        self.cx.shared.get(v.0 as usize).copied().unwrap_or(false)
    }

    /// The register of a slot this function owns.
    fn var(&mut self, v: VarId) -> Result<u32, Error> {
        match self.slot(v)? {
            Slot::Reg(r) => Ok(r),
            Slot::Up(_) => Err(Error::Internal(format!(
                "slot {} is declared by a function that does not own it",
                v.0
            ))),
        }
    }

    /// `setup u, x`: a write to the slot `v` of an enclosing function. A
    /// closure has a cell of a slot that is shared, and of any other a
    /// copy, which is not a variable to write: a slot a closure writes is
    /// always shared ([`crate::lower::cir::shared`]).
    fn write_captured(&mut self, v: VarId, u: u32, x: u32) -> Result<(), Error> {
        if !self.shared(v) {
            return Err(Error::Internal(format!(
                "captured slot {} is written and has no cell",
                v.0
            )));
        }
        self.abc(Op::SETUP, u, x, 0)
    }

    fn slot(&mut self, v: VarId) -> Result<Slot, Error> {
        let owner = self.var_info(v).map(|x| x.owner);
        if owner != Some(self.f.id) {
            return match self.f.captures.iter().position(|c| *c == v) {
                Some(u) => Ok(Slot::Up(u as u32)),
                None => Err(Error::Internal(format!(
                    "slot {} of another function is not among this one's captures",
                    v.0
                ))),
            };
        }
        if let Some(r) = self.var_reg.get(&v) {
            return Ok(Slot::Reg(*r));
        }
        // A shared slot's register carries a cell until the frame ends:
        // a register no other value has used or will use, or a write to
        // that value would land in the cell the closures read.
        let r = if self.celled(v) {
            self.fresh(1)
        } else {
            self.alloc()
        };
        self.var_reg.insert(v, r);
        Ok(Slot::Reg(r))
    }

    /// `R(r) = slot`.
    fn read_slot(&mut self, r: u32, v: VarId) -> Result<(), Error> {
        match self.slot(v)? {
            Slot::Reg(s) => self.abc(Op::MOV, r, s, 0),
            Slot::Up(u) => self.abc(Op::GETUP, r, u, 0),
        }
    }

    fn val(&self, v: ValueId) -> Result<u32, Error> {
        self.homes
            .get(v.0)
            .reg()
            .ok_or_else(|| Error::Internal(format!("%{} is read before it is defined", v.0)))
    }

    /// The value has this register from here on.
    #[inline]
    fn settle(&mut self, v: ValueId, home: Home) {
        self.homes.put(v.0, home);
    }

    /// What `plan` decided for a value.
    #[inline]
    fn made_of(&self, v: ValueId) -> Made {
        self.made.get(v.0)
    }

    /// Whether the value is a comparison or a `not` lowered at its branch.
    #[inline]
    fn fused(&self, v: ValueId) -> bool {
        matches!(self.made_of(v), Made::Fused { .. })
    }

    /// Whether the value block `i` is written as jumps, with no value.
    fn jumps(&self, i: &Instr) -> bool {
        let made = i.result.map(|r| self.made_of(r));
        matches!(made, Some(Made::Jumps { .. }))
    }

    /// Whether `i` is lowered as a list form ([`listed`]).
    #[inline]
    fn listed(&self, i: &Instr) -> bool {
        self.place_of(i.id).is_some_and(|p| p.listed)
    }

    fn define(&mut self, i: &Instr) -> Result<u32, Error> {
        let v = i
            .result
            .ok_or_else(|| Error::Internal(format!("instruction {} has no result", i.id.0)))?;
        // A value block's register: taken already when its subject was
        // made in it, or now. Its value owns it when it was taken for the
        // block alone.
        if matches!(i.kind, Kind::Short { .. }) {
            let r = self.short_home(i.id)?;
            let owned = self.short_reg.get(&i.id).is_none_or(|x| x.1);
            self.settle(v, if owned { Home::Own(r) } else { Home::Held(r) });
            return Ok(r);
        }
        if let Some(r) = self.placed(v)? {
            self.settle(v, Home::Held(r));
            return Ok(r);
        }
        let r = self.alloc();
        self.settle(v, Home::Own(r));
        Ok(r)
    }

    /// [`Self::define`] for a sum, or a text in quotes, whose first operand is `left`:
    /// where nobody reads that again, and it has a register of its own, the result is made
    /// in there. The VM makes a text or a list longer where it lies then, if nobody else
    /// holds it (decision 0033): `a + ":" + b` makes one text and not two, and
    /// `m.out = m.out + x` lets go of what it read.
    ///
    /// Not for what is known to be a number: that has nothing to let go of.
    fn define_over(&mut self, i: &Instr, left: ValueId) -> Result<u32, Error> {
        let grows = !matches!(self.ty(left), Ty::Int | Ty::Float | Ty::Bool | Ty::Null);
        let made = i.result.map(|v| self.made_of(v));
        let home = self.homes.get(left.0);
        let (Some(v), Some(Made::Own), Home::Own(r)) = (i.result, made, home) else {
            return self.define(i);
        };
        if !grows || !self.dies_at(left, i) {
            return self.define(i);
        }
        self.settle(left, Home::Held(r));
        self.settle(v, Home::Own(r));
        Ok(r)
    }

    /// Whether `v` is dead after the instruction `i`.
    fn dies_at(&self, v: ValueId, i: &Instr) -> bool {
        let Some(place) = self.place_of(i.id) else {
            return false;
        };
        [place.start, place.end].into_iter().any(|at| {
            let dead = std::iter::successors(self.deaths.first_at(at), |v| self.deaths.after(*v));
            dead.into_iter().any(|dead| dead == v)
        })
    }

    /// The register `plan` made a value's place, when it gave it one:
    /// the slot its `decl` or store writes, its place in a call's window,
    /// or the register of the value block that reads it. A register held
    /// for another value (the slot, the window, the block): the value
    /// never frees it.
    fn placed(&mut self, v: ValueId) -> Result<Option<u32>, Error> {
        match self.made_of(v) {
            Made::Dest(var) => match self.slot(var)? {
                Slot::Reg(r) => Ok(Some(r)),
                Slot::Up(_) => Ok(None),
            },
            Made::Direct { call, at, n } => {
                // The call's window is taken now, before the value is
                // made: no register in it is free again until the call.
                let w = match self.windows.get(&call) {
                    Some(w) => *w,
                    None => {
                        let w = if self.makes_frame(call) {
                            self.alloc_top(n)
                        } else {
                            self.alloc_window(n)
                        };
                        self.windows.insert(call, w);
                        w
                    }
                };
                Ok(Some(w + at))
            }
            Made::Into(block) => self.short_home(block).map(Some),
            _ => Ok(None),
        }
    }

    /// A value block's result register, taken the first time it is
    /// needed: its own value's place when that has one (a window, an
    /// outer block's register), else a register of its own. It is not
    /// free again until the block's value is dead.
    fn short_home(&mut self, block: ir::InstrId) -> Result<u32, Error> {
        if let Some((r, _)) = self.short_reg.get(&block) {
            return Ok(*r);
        }
        let own = self.instr_at(block).and_then(|i| i.result);
        let (r, owned) = match own {
            Some(v) => match self.placed(v)? {
                Some(r) => (r, false),
                None => (self.alloc(), true),
            },
            None => (self.alloc(), true),
        };
        self.short_reg.insert(block, (r, owned));
        Ok(r)
    }

    /// Where the lowering writes tighter code than one register per value
    /// and a copy per slot read, decided before it starts: for a value, its
    /// [`Made`] (the rules name each by its variant: `fused` is
    /// [`Made::Fused`], and so on), for a binary operation, its `kform`
    /// ([`FnLower::k_form`]). First of all, an `a..b` only a `for` reads
    /// is that loop's bounds ([`Made::Bounds`]): `forprep` checks them as
    /// the range does. Each rule says why the code it saves could not be
    /// observed:
    /// - a comparison (or a `not`) whose one reader is the `if` or the
    ///   loop condition's `yield` right after it is that branch's jump
    ///   (`fused`): nothing runs between them, and the jump runs the same
    ///   operator on the same operands, in the same order, at the
    ///   comparison's position;
    /// - an `and` or an `or` such a branch reads makes no value (`jumps`):
    ///   it stands where it stood, its subject and its right side run when
    ///   they ran, and each of them jumps where the branch would have gone
    ///   for it. By the same rule a subject, what a right side yields and
    ///   the operand of a `not` are jumps where the one that reads them is;
    /// - a binary operation with a constant right operand takes it as `K`
    ///   (`kform`); one with a constant left operand does too when the
    ///   operation gives the same value and the same error either way
    ///   round (`==` and `!=`, which never fail; `+` and `*` of two
    ///   numbers, whose only error, `E503`, names the operator alone). A
    ///   constant every reader takes as `K` is never loaded (`unloaded`);
    /// - a list form takes each operand where it lies, and a constant of
    ///   the pool (a bool, an int, a float, a string) lies in the pool: the
    ///   list names it there, with no register, and such a read counts
    ///   among those that keep a constant `unloaded`. Any other operand is
    ///   the register its value has, by the rules below: a slot read with
    ///   no copy is the slot's own register where that is exact (`alias`),
    ///   and where it is not (something between the read and the form
    ///   writes the slot, or the slot has a cell) the read is the `mov` it
    ///   always was, into a register of its own, at the place of the read:
    ///   an operand that has to be read before a later one runs is copied
    ///   there, and the list names the copy. The form reads its list in
    ///   order when it runs, after every operand was evaluated, exactly
    ///   where the window form read its window;
    /// - a read of a slot this function owns and no function captures is
    ///   the slot's register itself (`alias`) when every reader is in the
    ///   same block, after it, and nothing from the read to the last
    ///   reader writes the slot. Only an instruction of this function can
    ///   write such a slot (a `decl` or a store, a `for` item, a catch
    ///   binding, a burn's state, a chain's name): a call cannot, nor can a
    ///   closure. The last reader may write it after reading it (a store,
    ///   an `if`'s branches, a value block's right side, a `for`'s body);
    /// - a value whose one reader is the `decl` or store right after it,
    ///   into such a slot, is made in the slot's register (`dest`). The
    ///   operations that make it write their result only once they have
    ///   it: one that fails leaves the slot as it was, as the tree-walker
    ///   does. So is a value with other readers too (a `stick` -O1
    ///   forwards) when each of them reads the slot as it was stored: it
    ///   sits after the store in the same block, or in a block nested in
    ///   a later instruction of it that writes the slot nowhere, and
    ///   nothing from the store to the last of them writes the slot (the
    ///   last may write it after reading it, as for a read with no copy).
    ///   They read the slot's register. A list form's answer is such a
    ///   value (`writes_only_its_result`): the form reads every operand
    ///   and writes `R(A)` last, so the slot may be one of its operands
    ///   (`s = s.trim()`), and a form that raises leaves the slot as it
    ///   was. A builtin's callback cannot write the slot either: a slot
    ///   with a `dest` is one no function captures;
    /// - a value whose one reader is a call it is an argument of, made in
    ///   the call's block, is made in its place in the call's window
    ///   (`direct`), where the call has a window: a list form has none,
    ///   and its operands stay where they are made. The window is taken
    ///   when the first such argument is
    ///   made, so it exists before the argument is evaluated, and none of
    ///   its registers is free until the call, so nothing between the
    ///   argument's making and the call writes them (no other value, no
    ///   other call's window; a slot's register is never in a window, one
    ///   with a cell least of all). The callee or receiver goes into
    ///   the window's first register at the call, as before; a value read
    ///   with no copy (a slot's own register) is moved, as before. A window
    ///   register is a scratch register no one reads but the call, so one
    ///   made there by an operation that fails is never seen. A callee
    ///   (a call by value) or a receiver read only by its call is made in
    ///   the window's first register by the same rule;
    /// - a value block's subject, and the value its right side yields,
    ///   each read only by the block and made in the block before it, is
    ///   made in the block's result register (`into`): the register is
    ///   taken when the first of them is made and is not free until the
    ///   block's value is dead, and nothing but the block reads it before
    ///   the block ends. A right side that fails leaves it half-written
    ///   and unread. A block is never made in a slot (a store there would
    ///   be seen), only in a window or another block's register;
    /// - a constant inside a loop that some reader takes from a register,
    ///   not made in a slot or a window already, with every reader inside
    ///   the outermost loop around it, is loaded once before that loop
    ///   (`hoist`), one register per literal, taken with `alloc` (as a
    ///   slot is: live, never past the frame's top) and freed after the
    ///   loop's last instruction. A literal is the same value every turn
    ///   and loading it cannot fail, charge a step or be seen; no value,
    ///   window or instruction is given or writes that register while
    ///   the loop runs, and a window placed above the live registers is
    ///   placed above it. A loop run no times still loads it, unseen. A
    ///   register past 255 is given back and the constant made where it
    ///   is read: an operand there would be wide, a fused jump long.
    fn plan(&mut self) {
        let f = self.f;
        let blocks = self.blocks;
        // The `a..b` values only a `for` reads.
        for &ForAt { id: by, iter, .. } in &self.walked.fors {
            if self.walked.readers.count(iter) != 1 {
                continue;
            }
            let Some(def) = self.def_of(iter).filter(|d| d.result == Some(iter)) else {
                continue;
            };
            if let Kind::Binary(BinOp::Range, lo, hi) = def.kind {
                self.made.put(iter.0, Made::Bounds { by, lo, hi });
            }
        }

        // First pass over the blocks. Comparisons and `not`s read only by
        // the branch right after them; then, of an instruction whose own
        // comparison is decided, the constant operands: how many of each
        // constant's reads take it from the pool. One all of whose reads
        // do is never loaded.
        let mut k_reads: List<u32> = List::with_room(f.vals.len());
        for b in blocks {
            // From the last back: what a value's reader is made of is decided
            // before the value.
            let instrs = &b.block.instrs;
            for (j, i) in instrs.iter().enumerate().rev() {
                if let Some(next) = instrs.get(j + 1) {
                    self.plan_fused(b.is_cond, i, next);
                }
                self.count_k_reads(i, &mut k_reads);
            }
        }
        if !k_reads.is_untouched() {
            for v in 0..f.vals.len() as u32 {
                let n = k_reads.get(v) as usize;
                if n > 0 && self.walked.readers.count(ValueId(v)) == n {
                    self.made.put(v, Made::Unloaded);
                }
            }
        }

        // Second pass over the blocks, each instruction in its order.
        // What a rule reads of another is decided by then: a rule for a
        // reader asks about a value made earlier in the reader's block,
        // and every rule for a value is applied where the value is made.
        for (n, b) in blocks.iter().enumerate() {
            let instrs = &b.block.instrs;
            for (j, i) in instrs.iter().enumerate() {
                // Slot reads with no copy.
                self.plan_alias(n, j, i);
                // Values made in the slot the `decl` or store right after
                // them writes: their one reader, or the first of several
                // whose others all read the slot after it, as a read of
                // the slot with no copy would.
                if let Some(next) = instrs.get(j + 1) {
                    self.plan_dest(n, j, i, next);
                }
                // Arguments, callees and receivers made in their call's
                // window.
                self.plan_direct(i);
                // A value block's subject, and the value its right side
                // yields, made in the block's result register.
                self.plan_into(i);
            }
        }

        // Constants made once, before the outermost loop around them. The
        // module's walk left the constants that have a loop around them,
        // in the order they are lowered: a loop's literals take their
        // registers in that order. One register a literal of a loop:
        // equal constants share it.
        let walked = self.walked;
        let mut nth_of: TextMap<(ir::InstrId, Lit<'m>), u32> = TextMap::new();
        for &id in &walked.loop_consts {
            let Some(place) = self.place_of(id) else {
                continue;
            };
            let (Kind::Const(c), Some(v), Around::Loop(l)) =
                (&place.instr.kind, place.instr.result, place.around)
            else {
                continue;
            };
            if matches!(
                self.made_of(v),
                Made::Unloaded | Made::Dest(_) | Made::Direct { .. } | Made::Into(_)
            ) {
                continue;
            }
            let inside = walked.readers.of_value(v).iter().all(|r| {
                self.place_of(*r)
                    .is_some_and(|p| p.around == Around::Loop(l))
            });
            if !inside {
                continue;
            }
            let lit = Lit::of(c);
            let lits = self.hoist_at.entry(l).or_default();
            let nth = *nth_of.entry((l, lit)).or_insert_with(|| {
                lits.push(lit);
                lits.len() as u32 - 1
            });
            self.made.put(v.0, Made::Hoist(nth));
        }
    }

    /// Where an instruction of this function stands: its block, counted
    /// from the function's body, and its place there.
    #[inline]
    fn spot(&self, id: ir::InstrId) -> Option<(usize, usize)> {
        self.place_of(id)
            .map(|p| (p.block as usize - self.first_block, p.index as usize))
    }

    fn ty(&self, v: ValueId) -> Ty {
        self.f.vals.get(v.0 as usize).map_or(Ty::Dynamic, |x| x.ty)
    }

    /// A slot this function owns and no function captures.
    fn own(&self, v: VarId) -> bool {
        self.var_info(v)
            .is_some_and(|x| x.owner == self.f.id && !self.shared(v))
    }

    /// Whether the value is a constant the pool holds.
    fn pool_const(&self, v: ValueId) -> bool {
        matches!(
            self.def_of(v).map(|d| &d.kind),
            Some(Kind::Const(
                Const::Bool(_) | Const::Int(_) | Const::Float(_) | Const::Str(_)
            ))
        )
    }

    /// `plan`'s first rule for `i` and the instruction after it: `i` is a
    /// comparison, a `not`, an `and` or an `or` read only by that branch, or
    /// only by one of the last three that is read so itself.
    fn plan_fused(&mut self, is_cond: bool, i: &Instr, next: &Instr) {
        let Some(r) = i.result else { return };
        let short = match i.kind {
            Kind::Binary(
                BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge,
                ..,
            )
            | Kind::Unary(UnOp::Not, _) => false,
            Kind::Short {
                op: ShortOp::And | ShortOp::Or,
                ..
            } => true,
            _ => return,
        };
        if self.walked.readers.count(r) != 1 {
            return;
        }
        // Where it is read, and whether the branch leaves where it is truthy.
        let read = match &next.kind {
            Kind::If { cond, .. } if *cond == r => Some((next.id, false)),
            Kind::Yield(v) if *v == r && is_cond => Some((next.id, false)),
            Kind::Yield(v) if *v == r => {
                self.value_block_of(next)
                    .and_then(|block| match self.made_of(block.result?) {
                        Made::Jumps { when } => Some((next.id, when)),
                        _ => None,
                    })
            }
            Kind::Short { op, subject, .. } if *subject == r => {
                match next.result.map(|x| self.made_of(x)) {
                    Some(Made::Jumps { .. }) => Some((next.id, *op == ShortOp::Or)),
                    _ => None,
                }
            }
            Kind::Unary(UnOp::Not, x) if *x == r => match next.result.map(|x| self.made_of(x)) {
                Some(Made::Fused { at, when }) => Some((at, !when)),
                _ => None,
            },
            _ => None,
        };
        if let Some((at, when)) = read {
            let made = match short {
                true => Made::Jumps { when },
                false => Made::Fused { at, when },
            };
            self.made.put(r.0, made);
        }
    }

    /// The value block whose right side ends with the `yield` `i`.
    fn value_block_of(&self, i: &Instr) -> Option<&'m Instr> {
        self.place_of(i.id)
            .and_then(|p| p.parent)
            .and_then(|b| self.instr_at(b))
            .filter(|b| matches!(b.kind, Kind::Short { .. }))
    }

    /// Whether the binary operation `i` is lowered with a constant
    /// operand (`addk`, `eqk`, ...), `plan`'s `kform`: `Some(true)` when
    /// the constant is the left operand of an operation whose operands
    /// may swap. Asked once the fused comparisons are known, by `plan`
    /// (which counts the constant's read) and by the lowering.
    fn k_form(&self, i: &Instr) -> Option<bool> {
        let Kind::Binary(op, a, b) = &i.kind else {
            return None;
        };
        if i.result.is_some_and(|r| self.fused(r)) || k_op(*op).is_none() {
            return None;
        }
        if self.pool_const(*b) {
            return Some(false);
        }
        let numeric = |v: ValueId| {
            matches!(
                self.def_of(v).map(|d| &d.kind),
                Some(Kind::Const(Const::Int(_) | Const::Float(_)))
            )
        };
        let swaps = self.pool_const(*a)
            && match op {
                BinOp::Eq | BinOp::Ne => true,
                BinOp::Add | BinOp::Mul => {
                    numeric(*a) && matches!(self.ty(*b), Ty::Int | Ty::Float)
                }
                _ => false,
            };
        swaps.then_some(true)
    }

    /// Whether what a store computes (`xs[i] += 1`) is lowered with a
    /// constant operand: `k_form` for the operation inside a store.
    fn stored_k(&self, op: BinOp, val: ValueId) -> bool {
        k_op(op).is_some() && self.pool_const(val)
    }

    /// Count the reads of constants `i` takes from the pool: a binary
    /// operation's `K`, a compound store's, and a list form's operands (a
    /// list form reads a constant of the pool from the pool).
    fn count_k_reads(&self, i: &Instr, k_reads: &mut List<u32>) {
        let mut read = |v: ValueId| {
            k_reads.put(v.0, k_reads.get(v.0) + 1);
        };
        if let (Some(swap), Kind::Binary(_, a, b)) = (self.k_form(i), &i.kind) {
            read(if swap { *a } else { *b });
        }
        if let Kind::SetIndex { op, val, .. } | Kind::SetMember { op, val, .. } = &i.kind {
            if op.computes().is_some_and(|op| self.stored_k(op, *val)) {
                read(*val);
            }
        }
        if self.listed(i) {
            i.kind.each_use(&mut |v| {
                if self.pool_const(v) {
                    read(v);
                }
            });
        }
    }

    /// Where every reader of `v` reads it, when that is in block `n`
    /// after its `j`-th instruction: the last of those places. A fused
    /// comparison reads at its branch, a `for`'s range at the `for`; a
    /// burn reads a register label again each time it enters, so it
    /// keeps its copy.
    fn last_reader(&self, v: ValueId, n: usize, j: usize) -> Option<usize> {
        let mut last = j;
        for r in self.walked.readers.of_value(v) {
            let reader = self.instr_at(*r)?;
            if matches!(reader.kind, Kind::Burn(_)) {
                return None;
            }
            let eff = match reader.result.map(|x| self.made_of(x)) {
                Some(Made::Fused { at, .. }) => at,
                Some(Made::Bounds { by, .. })
                    if matches!(reader.kind, Kind::Binary(BinOp::Range, ..)) =>
                {
                    by
                }
                _ => reader.id,
            };
            match self.spot(eff) {
                Some((m, k)) if m == n && k > j => last = last.max(k),
                _ => return None,
            }
        }
        Some(last)
    }

    /// The same for a value made in a slot: a reader may also sit in a
    /// block nested in a later instruction of block `n`, which then
    /// must not write the slot anywhere (a loop runs it again). The
    /// last place, and the places whose nested readers need that.
    fn slot_readers(&self, v: ValueId, n: usize, j: usize) -> Option<(usize, Vec<usize>)> {
        let mut last = j;
        let mut nested = Vec::new();
        for r in self.walked.readers.of_value(v) {
            let reader = self.instr_at(*r)?;
            if matches!(reader.kind, Kind::Burn(_)) {
                return None;
            }
            let made = reader.result.map(|x| self.made_of(x));
            let mut eff = match made {
                Some(Made::Fused { at, .. }) => at,
                _ => reader.id,
            };
            // A `for`'s range: read at the `for`, in the range's block.
            if let (Kind::Binary(BinOp::Range, ..), Some(Made::Bounds { by, .. })) =
                (&reader.kind, made)
            {
                let (m, _) = self.spot(reader.id)?;
                if self.spot(by)?.0 != m {
                    return None;
                }
                eff = by;
            }
            let mut deep = false;
            while self.spot(eff).is_some_and(|(m, _)| m != n) {
                eff = self.place_of(eff)?.parent?;
                deep = true;
            }
            match self.spot(eff) {
                Some((m, k)) if m == n && k > j => {
                    last = last.max(k);
                    if deep {
                        nested.push(k);
                    }
                }
                _ => return None,
            }
        }
        Some((last, nested))
    }

    /// Nothing after the `from`-th instruction of block `n` and before
    /// its `last`-th writes `var`, and the `last`-th reads before it
    /// writes it.
    fn unwritten(&self, var: VarId, n: usize, from: usize, last: usize) -> bool {
        let b = self.blocks[n].block;
        !b.instrs[from + 1..last]
            .iter()
            .any(|x| writes(x, var, true))
            && !writes(&b.instrs[last], var, false)
    }

    /// `plan`'s rule for a slot read with no copy: `i`, the `j`-th
    /// instruction of block `n`.
    fn plan_alias(&mut self, n: usize, j: usize, i: &Instr) {
        let (Kind::Load(var), Some(v)) = (&i.kind, i.result) else {
            return;
        };
        if !self.own(*var) {
            return;
        }
        match self.last_reader(v, n, j) {
            Some(last) if last > j && self.unwritten(*var, n, j, last) => {
                self.made.put(v.0, Made::Alias);
            }
            _ => {}
        }
    }

    /// `plan`'s rule for a value made in the slot the `decl` or store
    /// right after it writes: `i`, the `j`-th instruction of block `n`,
    /// and `next`, the one after it.
    fn plan_dest(&mut self, n: usize, j: usize, i: &Instr, next: &Instr) {
        let Some(v) = i.result else { return };
        let (Kind::Decl(var, x) | Kind::Store(var, x)) = &next.kind else {
            return;
        };
        if *x != v || !self.own(*var) {
            return;
        }
        let makes = match &i.kind {
            Kind::Const(_) => self.made_of(v) != Made::Unloaded,
            Kind::Load(_) => self.made_of(v) != Made::Alias,
            Kind::Unary(..) => !self.fused(v),
            Kind::Binary(op, ..) => {
                !matches!(op, BinOp::Range | BinOp::And | BinOp::Or | BinOp::Coalesce)
                    && !self.fused(v)
            }
            // `getindex` and `getfield` read their operands, then
            // write their result only once they have it.
            Kind::Index { .. } | Kind::Member { safe: false, .. } => true,
            // So does a list form, and a call or a literal with
            // nothing to read.
            k => writes_only_its_result(k, self.listed(i)),
        };
        if !makes {
            return;
        }
        let b = self.blocks[n].block;
        let one = self.walked.readers.count(v) == 1;
        let many = || match self.slot_readers(v, n, j) {
            Some((last, nested)) if last > j + 1 => {
                self.unwritten(*var, n, j + 1, last)
                    && nested.iter().all(|k| !writes(&b.instrs[*k], *var, true))
            }
            _ => false,
        };
        if one || many() {
            self.made.put(v.0, Made::Dest(*var));
        }
    }

    /// An instruction that writes only its result register, and only
    /// that one value into it (a value block writes its subject, then
    /// maybe its right side's value: never seen before the block ends),
    /// so the value can be made in a register held for another.
    fn makes_alone(&self, def: &Instr, a: ValueId) -> bool {
        match &def.kind {
            Kind::Const(_) => self.made_of(a) != Made::Unloaded,
            Kind::Load(var) => self.made_of(a) != Made::Alias && !self.shared(*var),
            Kind::Unary(..) => !self.fused(a),
            Kind::Binary(op, ..) => {
                !matches!(op, BinOp::Range | BinOp::And | BinOp::Or | BinOp::Coalesce)
                    && !self.fused(a)
            }
            Kind::Index { .. }
            | Kind::Member { .. }
            | Kind::Closure(_)
            | Kind::Prelude(_)
            | Kind::MakeList(_)
            | Kind::MakeMap(_)
            | Kind::Interp(_)
            | Kind::Short { .. } => true,
            k => writes_only_its_result(k, self.listed(def)),
        }
    }

    /// A value's one reader is `reader`, and the value is made earlier
    /// in the same block, by an instruction that can make it in
    /// another's register.
    fn made_before(&self, reader: ir::InstrId, a: ValueId) -> bool {
        let earlier = |def: &Instr| match (self.spot(def.id), self.spot(reader)) {
            (Some((m, i)), Some((n, j))) => m == n && i < j,
            _ => false,
        };
        self.walked.readers.count(a) == 1
            && !matches!(self.made_of(a), Made::Dest(_))
            && self
                .def_of(a)
                .is_some_and(|def| earlier(def) && self.makes_alone(def, a))
    }

    /// `plan`'s rule for the arguments, the callee and the receiver of
    /// `call`, made in its window.
    fn plan_direct(&mut self, call: &Instr) {
        let (callee, args) = match &call.kind {
            Kind::CallBuiltin { args, .. }
            | Kind::CallUser { args, .. }
            | Kind::BurnOp { args, .. } => (None, args),
            Kind::CallValue { f, args } => (Some(*f), args),
            Kind::CallMethod { recv, args, .. } => (Some(*recv), args),
            _ => return,
        };
        // A list form has no window: its operands stay where they lie.
        if self.listed(call) {
            return;
        }
        let n = args.len() as u32 + 1;
        let places = callee
            .into_iter()
            .map(|c| (c, 0))
            .chain(args.iter().enumerate().map(|(k, a)| (*a, 1 + k as u32)));
        for (a, at) in places {
            if self.made_before(call.id, a) {
                let call = call.id;
                self.made.put(a.0, Made::Direct { call, at, n });
            }
        }
    }

    /// `plan`'s rule for a value block's subject, asked at the block,
    /// and for the value its right side yields, asked at the `yield`:
    /// the block's own instructions are decided before the ones nested
    /// in it, and a rule for a reader asks about its own block.
    fn plan_into(&mut self, i: &Instr) {
        match &i.kind {
            Kind::Short { subject, .. } => {
                if !self.jumps(i) && self.made_before(i.id, *subject) {
                    self.made.put(subject.0, Made::Into(i.id));
                }
            }
            Kind::Yield(v) => {
                // A value block holds one block, its right side.
                if let Some(block) = self.value_block_of(i) {
                    if !self.jumps(block) && self.made_before(i.id, *v) {
                        self.made.put(v.0, Made::Into(block.id));
                    }
                }
            }
            _ => {}
        }
    }

    /// Every value's last use, as the position after which its register
    /// is free. A use inside a loop of a value defined before the loop
    /// keeps it to the loop's end: the next turn reads it again.
    fn liveness(&mut self) {
        let f = self.f;
        let mut last = vec![NO_USE; f.vals.len()];
        self.last_uses(&f.body, &mut Vec::new(), &mut last);
        let positions = self.walked.positions as usize + 1;
        let mut deaths = Deaths::new(positions, f.vals.len());
        // From the last value down: each position's values in order.
        for (v, info) in f.vals.iter().enumerate().rev() {
            let at = match last[v] {
                // Read by no one: dead once it is made.
                NO_USE => match self.place_of(info.def) {
                    Some(p) => p.start,
                    None => continue,
                },
                at => at,
            };
            deaths.add(at, v as u32);
        }
        self.deaths = deaths;
    }

    /// The position of the instruction that makes a value.
    fn def_pos(&self, v: ValueId) -> u32 {
        let info = self.f.vals.get(v.0 as usize);
        info.and_then(|x| self.place_of(x.def))
            .map_or(0, |p| p.start)
    }

    /// The last position each value of `b` is read at, into `last`:
    /// every use of a value, with the loops (start, end) around it,
    /// outermost first.
    fn last_uses(&self, b: &Block, loops: &mut Vec<LoopRange>, last: &mut [u32]) {
        for i in &b.instrs {
            let place = self.place_of(i.id);
            let own = place.map(|p| p.start);
            // A fused comparison reads its operands at its branch.
            let s = match i.result.map(|r| self.made_of(r)) {
                Some(Made::Fused { at, .. }) => self.place_of(at).map(|p| p.start).or(own),
                _ => own,
            }
            .unwrap_or(0);
            let mut read = |v: ValueId| {
                let Some(at) = last.get_mut(v.0 as usize) else {
                    return;
                };
                let mut pos = s;
                // The outermost enclosing loop that started after the
                // definition.
                if !loops.is_empty() {
                    let d = self.def_pos(v);
                    if let Some(&(_, e)) = loops.iter().find(|(start, _)| *start > d) {
                        pos = pos.max(e);
                    }
                }
                if *at == NO_USE || *at < pos {
                    *at = pos;
                }
            };
            i.kind.each_use(&mut |v| {
                read(v);
                // A `for` over `a..b` reads the bounds itself.
                if let Made::Bounds { lo, hi, .. } = self.made_of(v) {
                    read(lo);
                    read(hi);
                }
            });
            let is_loop = matches!(i.kind, Kind::Loop { .. } | Kind::ForEach { .. });
            if is_loop {
                loops.push((s, place.map_or(s, |p| p.end)));
            }
            for nested in i.kind.blocks() {
                self.last_uses(nested, loops, last);
            }
            if is_loop {
                loops.pop();
            }
        }
    }

    /// `i` is written: the values dead after its positions give their
    /// registers back, but one whose register is held for another.
    fn release(&mut self, i: &Instr) {
        let Some(place) = self.place_of(i.id) else {
            return;
        };
        for pos in [place.start, place.end] {
            let mut next = self.deaths.take(pos);
            while let Some(v) = next {
                next = self.deaths.after(v);
                if let Home::Own(r) = self.homes.take(v.0) {
                    self.free(r);
                }
            }
        }
    }

    // ----- emitting ----------------------------------------------------------------

    fn row(&mut self) {
        self.rows.push((self.code.len() as u32, self.span));
    }

    fn abc(&mut self, op: Op, a: u32, b: u32, c: u32) -> Result<(), Error> {
        if a > 0xFFFF || b > 0xFFFF || c > 0xFFFF {
            return Err(self.too_wide(op));
        }
        self.row();
        if a > 0xFF || b > 0xFF || c > 0xFF {
            self.code.push(wide_prefix(
                (a >> 8) as u8,
                (((c >> 8) << 8) | (b >> 8)) as u16,
            ));
        }
        self.code.push(Word::abc(op, a as u8, b as u8, c as u8));
        Ok(())
    }

    fn abx(&mut self, op: Op, a: u32, bx: u32) -> Result<(), Error> {
        if a > 0xFFFF {
            return Err(self.too_wide(op));
        }
        self.row();
        if a > 0xFF || bx > 0xFFFF {
            self.code
                .push(wide_prefix((a >> 8) as u8, (bx >> 16) as u16));
        }
        self.code.push(Word::abx(op, a as u8, bx as u16));
        Ok(())
    }

    fn too_wide(&self, op: Op) -> Error {
        let what = if self.frame > MAX_REG_COUNT {
            format!("the function needs more than {MAX_REG_COUNT} registers, the frame limit")
        } else {
            format!("`{op}` needs an operand wider than 16 bits")
        };
        Error::Limit {
            what,
            span: self.span,
        }
    }

    fn label(&mut self) -> Label {
        self.labels.push(Placed::Nowhere);
        Label(self.labels.len() - 1)
    }

    fn place(&mut self, l: Label) {
        self.labels[l.0] = Placed::At(self.code.len());
        self.last_placed = Some(self.code.len());
    }

    /// The pc of a label, or of the one it goes with.
    fn placed_at(&self, mut l: Label) -> Option<usize> {
        loop {
            match self.labels[l.0] {
                Placed::Nowhere => return None,
                Placed::At(pc) => return Some(pc),
                Placed::With(other) => l = other,
            }
        }
    }

    /// `steps k, n`. A `steps k, 1` right after a `steps k, 0` (a loop's
    /// end, then the next statement's mark) is that one instruction,
    /// `steps k, 1` at the mark's position: the first only sets the
    /// nesting the second sets again, charges nothing and raises nothing,
    /// so nothing can be observed between them, and no run reaches the
    /// second but through the first (no label sits on it).
    fn steps(&mut self, k: u32, n: u32) -> Result<(), Error> {
        let pc = self.code.len();
        if n == 1 && self.last_placed != Some(pc) {
            if let Some((p, j)) = self.steps0 {
                if p + 1 == pc && j == k {
                    self.code[p] = Word::abx(Op::STEPS, k as u8, 1);
                    if let Some(last) = self.rows.last_mut() {
                        if last.0 as usize == p {
                            last.1 = self.span;
                        }
                    }
                    self.steps0 = None;
                    return Ok(());
                }
            }
        }
        self.abx(Op::STEPS, k, n)?;
        self.steps0 = (n == 0 && k <= 0xFF).then_some((pc, k));
        Ok(())
    }

    /// An AsBx jump (`jmp`, `loop`, `test`, `testn`) to `target`.
    fn jump(&mut self, op: Op, a: u32, target: Label) -> Result<(), Error> {
        if a > 0xFFFF {
            return Err(self.too_wide(op));
        }
        self.row();
        let wide = self.wide_jumps || a > 0xFF;
        let pc = self.code.len();
        if wide {
            self.code.push(wide_prefix(0, 0));
        }
        self.code.push(Word::asbx(op, 0, 0));
        self.patches.push(Patch {
            pc,
            op,
            a,
            wide,
            target,
            fused: None,
        });
        Ok(())
    }

    /// A fused compare-and-jump (`eqj`, `nej`, `ltj`, `lej`) to `target`,
    /// its signed 8-bit offset written once the target is placed.
    fn fused_jump(&mut self, op: Op, a: u32, b: u32, target: Label, site: usize) {
        self.row();
        let pc = self.code.len();
        self.code.push(Word::abc(op, a as u8, b as u8, 0));
        self.patches.push(Patch {
            pc,
            op,
            a,
            wide: false,
            target,
            fused: Some((b, site)),
        });
    }

    /// Go to `to` where the value `v` is truthy, or falsy, as `when` says. A
    /// comparison read only here is a fused compare-and-jump, a `not` read
    /// only here leaves on its operand's other side, an `and` or an `or` read
    /// only here has jumped already, and anything else is `test` or `testn`.
    fn leave(&mut self, v: ValueId, when: bool, to: Label) -> Result<(), Error> {
        if let Some(exit) = self.exits.remove(&v) {
            self.labels[exit.0] = Placed::With(to);
            return Ok(());
        }
        if let Some(mut c) = self.pending.remove(&v) {
            if when {
                c.op = opposite(c.op);
            }
            return self.compare_jump(c, to);
        }
        if let Some(x) = self.pending_not.remove(&v) {
            return self.leave(x, !when, to);
        }
        let c = self.val(v)?;
        self.jump(if when { Op::TEST } else { Op::TESTN }, c, to)
    }

    /// An `and` or an `or` only a branch reads ([`Made::Jumps`]): no value,
    /// and jumps out where it is what `when` says. Its subject settles it
    /// where an `and` finds it falsy and an `or` truthy; else its right side
    /// does, whose `yield` is a jump as well.
    fn short_jumps(
        &mut self,
        i: &'m Instr,
        when: bool,
        settles: bool,
        subject: ValueId,
        rhs: &'m Block,
    ) -> Result<(), Error> {
        let (exit, on) = (self.label(), self.label());
        self.leave(subject, settles, if settles == when { exit } else { on })?;
        self.yields.push(YieldTo::Exit { when, to: exit });
        self.block(rhs)?;
        self.yields.pop();
        if settles != when {
            self.place(on);
        }
        if let Some(r) = i.result {
            self.exits.insert(r, exit);
        }
        Ok(())
    }

    /// Go to `to` unless the comparison holds. The operator runs on the
    /// operands in their order, at the comparison's position, as `eq`,
    /// `lt` and `le` run it; there is no `gt`/`ge`, so `a > b` leaves when
    /// `a <= b` holds (`lej`) and `a >= b` when `a < b` does (`ltj`): the
    /// same operator on the same operands, and a NaN raises either way.
    /// `a < b` and `a <= b` jump over a `jmp` to `to` when they hold. A
    /// register past 255, or a target too far for the 8-bit offset, takes
    /// the long form: the comparison into a register, then `test` or
    /// `testn`.
    fn compare_jump(&mut self, c: PendingCmp, to: Label) -> Result<(), Error> {
        let (a, b) = (self.val(c.a)?, self.val(c.b)?);
        let keep = self.span;
        let narrow = a <= 0xFF && b <= 0xFF;
        let (base, leave_if) = match c.op {
            BinOp::Eq => (Op::EQ, false),
            BinOp::Ne => (Op::EQ, true),
            BinOp::Lt => (Op::LT, false),
            BinOp::Le => (Op::LE, false),
            BinOp::Gt => (Op::LE, true),
            BinOp::Ge => (Op::LT, true),
            op => {
                return Err(Error::Internal(format!(
                    "`{}` as a branch's comparison",
                    op.symbol()
                )))
            }
        };
        self.span = c.span;
        let r = if narrow && matches!(c.op, BinOp::Lt | BinOp::Le) {
            // Over the `jmp`: one word, or two with a `WIDE` prefix.
            let over = if self.wide_jumps { 2 } else { 1 };
            let op = if c.op == BinOp::Lt { Op::LTJ } else { Op::LEJ };
            self.abc(op, a, b, over).and_then(|()| {
                self.span = keep;
                self.jump(Op::JMP, 0, to)
            })
        } else {
            let site = self.fused_sites;
            if narrow {
                self.fused_sites += 1;
            }
            if narrow && !self.far.contains(&site) {
                let op = match (base, leave_if) {
                    (Op::EQ, false) => Op::NEJ,
                    (Op::EQ, true) => Op::EQJ,
                    (Op::LT, _) => Op::LTJ,
                    _ => Op::LEJ,
                };
                self.fused_jump(op, a, b, to, site);
                Ok(())
            } else {
                let t = self.alloc();
                self.abc(base, t, a, b).and_then(|()| {
                    self.span = keep;
                    self.jump(if leave_if { Op::TEST } else { Op::TESTN }, t, to)
                })?;
                self.free(t);
                Ok(())
            }
        };
        self.span = keep;
        r
    }

    /// `a op K` with a constant operand.
    fn binary_k(&mut self, i: &'m Instr, op: BinOp, x: ValueId, k: ValueId) -> Result<(), Error> {
        let xr = self.val(x)?;
        let k_first = matches!(i.kind, Kind::Binary(_, a, _) if a == k);
        let r = match op {
            BinOp::Add if !k_first => self.define_over(i, x)?,
            _ => self.define(i)?,
        };
        self.with_k(op, r, xr, k, k_first)
    }

    /// `R(r) = R(x) op K`, `k` the constant's value. A constant index past
    /// 16 bits (a pool that large) takes the register form, the constant
    /// loaded and the operands in the source's order (`k_first`).
    fn with_k(
        &mut self,
        op: BinOp,
        r: u32,
        x: u32,
        k: ValueId,
        k_first: bool,
    ) -> Result<(), Error> {
        let key = match self.def_of(k).map(|d| &d.kind) {
            Some(Kind::Const(Const::Bool(b))) => ConstKey::Bool(*b),
            Some(Kind::Const(Const::Int(n))) => ConstKey::Int(*n),
            Some(Kind::Const(Const::Float(f))) => ConstKey::Float(f.to_bits()),
            Some(Kind::Const(Const::Str(s))) => ConstKey::Str(s),
            _ => return Err(Error::Internal(format!("%{} is not a constant", k.0))),
        };
        let c = self.konst(key);
        let negate = if c <= 0xFFFF {
            let (code, negate) = k_op(op).ok_or_else(|| not_plain(op))?;
            self.abc(code, r, x, c)?;
            negate
        } else {
            let (code, negate) = r_op(op).ok_or_else(|| not_plain(op))?;
            let (kr, loaded) = match self.homes.get(k.0).reg() {
                Some(kr) => (kr, false),
                None => {
                    let t = self.alloc();
                    self.abx(Op::LOADK, t, c)?;
                    (t, true)
                }
            };
            let (a, b) = if k_first { (kr, x) } else { (x, kr) };
            self.abc(code, r, a, b)?;
            if loaded {
                self.free(kr);
            }
            negate
        };
        if negate {
            self.abc(Op::NOT, r, r, 0)?;
        }
        Ok(())
    }

    fn patch(&mut self) -> Result<(), Retry> {
        let mut far = Vec::new();
        for p in &self.patches {
            let target = self
                .placed_at(p.target)
                .ok_or_else(|| Error::Internal("a jump to a label never placed".into()))?;
            let off = target as i64 - p.pc as i64 - 1;
            if let Some((b, site)) = p.fused {
                match i8::try_from(off) {
                    Ok(o) => self.code[p.pc] = Word::abc(p.op, p.a as u8, b as u8, o as u8),
                    Err(_) => far.push(site),
                }
            } else if p.wide {
                let off = i32::try_from(off).map_err(|_| Error::Limit {
                    what: "a jump past 32 bits".into(),
                    span: self.f.span,
                })?;
                let bits = off as u32;
                self.code[p.pc] = wide_prefix((p.a >> 8) as u8, (bits >> 16) as u16);
                self.code[p.pc + 1] = Word::asbx(p.op, p.a as u8, (bits & 0xFFFF) as u16 as i16);
            } else {
                let Ok(off) = i16::try_from(off) else {
                    return Err(Retry::Wide);
                };
                self.code[p.pc] = Word::asbx(p.op, p.a as u8, off);
            }
        }
        if !far.is_empty() {
            return Err(Retry::Far(far));
        }
        Ok(())
    }

    fn konst(&mut self, k: ConstKey<'m>) -> u32 {
        // One hash a constant, found or new.
        let entry = match self.const_index.entry(k) {
            Entry::Occupied(found) => return *found.get(),
            Entry::Vacant(entry) => entry,
        };
        let i = self.consts.len() as u32;
        self.consts.push(match k {
            ConstKey::Bool(x) => Constant::Bool(x),
            ConstKey::Int(x) => Constant::Int(x),
            ConstKey::Float(b) => Constant::Float(f64::from_bits(b)),
            ConstKey::Str(s) => Constant::Str(s.to_string()),
        });
        *entry.insert(i)
    }

    /// The line table: a row wherever the position changes from the
    /// instruction before, relative to the function's first position.
    fn line_table(&self) -> (SpanBase, Vec<LineEntry>) {
        let first = self
            .rows
            .iter()
            .map(|r| r.1)
            .chain(std::iter::once(self.f.span))
            // By line and column: an interpolated piece's byte offsets
            // count from its string, not from the file.
            .min_by_key(|s| (s.line, s.col))
            .unwrap_or(self.f.span);
        let base = SpanBase {
            byte_offset: first.start as u32,
            line: first.line,
            col: first.col,
        };
        let mut lines: Vec<LineEntry> = Vec::new();
        let mut prev: Option<Span> = None;
        for (pc, s) in &self.rows {
            if prev == Some(*s) || lines.last().is_some_and(|l| l.pc == *pc) {
                continue;
            }
            prev = Some(*s);
            lines.push(LineEntry {
                pc: *pc,
                span_off: (s.start as u32).saturating_sub(base.byte_offset),
                span_len: (s.end.saturating_sub(s.start)) as u32,
                line_off: s.line.saturating_sub(base.line),
                col: s.col,
            });
        }
        (base, lines)
    }

    fn nest(&self) -> u32 {
        self.loops.len() as u32
    }

    // ----- lowering -----------------------------------------------------------------

    fn block(&mut self, b: &'m Block) -> Result<(), Error> {
        // A shared slot declared here gets a fresh cell each time the
        // block runs (each turn of a loop), before anything, a hoisted
        // pull included, can capture it.
        let mut fresh = HashSet::new();
        for i in &b.instrs {
            if let Kind::Decl(v, _) | Kind::MakeChain { name: v, .. } = &i.kind {
                if self.celled(*v) && fresh.insert(*v) {
                    self.span = i.span;
                    // The new cell first: a null written to the
                    // register before it would land in the last turn's
                    // cell, which that turn's closures still read.
                    let r = self.var(*v)?;
                    self.abc(Op::CELLNEW, r, 0, 0)?;
                    self.abc(Op::LOADNULL, r, 0, 0)?;
                }
            }
        }
        for j in 0..b.instrs.len() {
            self.schedule_shows(b, j);
            self.schedule_checks(b, j);
        }
        for (k, i) in b.instrs.iter().enumerate() {
            let is_left = |i: &Instr| matches!(i.kind, Kind::LeaveTry { .. });
            if is_left(i) && !(k > 0 && is_left(&b.instrs[k - 1])) {
                self.value_waits(&b.instrs[k..])?;
            }
            self.instr(i)?;
            self.release(i);
        }
        Ok(())
    }

    fn refuse(&self, construct: impl Into<String>, span: Span) -> Error {
        Error::Refused {
            construct: construct.into(),
            span,
        }
    }

    fn instr(&mut self, i: &'m Instr) -> Result<(), Error> {
        // The constants of a loop nest, made once before it, each in a
        // register held until the loop is done.
        let lits = match i.kind {
            Kind::Loop { .. } | Kind::ForEach { .. } if !self.hoist_at.is_empty() => {
                self.hoist_at.remove(&i.id).unwrap_or_default()
            }
            _ => Vec::new(),
        };
        if !lits.is_empty() {
            // Only a loop with none around it has constants to hoist, so
            // no two loops' registers are ever in the list at once.
            debug_assert!(self.hoisted.iter().all(Option::is_none));
            self.hoisted.clear();
            self.hoisted.resize(lits.len(), None);
        }
        for (nth, lit) in lits.iter().enumerate() {
            let r = self.alloc();
            if r > 0xFF {
                // An operand past 255 is a wider instruction, and a
                // fused jump the long form: made where it is read.
                self.free(r);
                break;
            }
            self.span = i.span;
            self.load_lit(r, *lit)?;
            self.hoisted[nth] = Some(r);
        }
        self.instr_inner(i)?;
        for nth in 0..lits.len() {
            if let Some(r) = self.hoisted.get_mut(nth).and_then(Option::take) {
                self.free(r);
            }
        }
        Ok(())
    }

    fn instr_inner(&mut self, i: &'m Instr) -> Result<(), Error> {
        // Few instructions have a part to show or to check around them:
        // a table nothing waits in is not asked.
        if let Some(vs) = waiting(&mut self.show_before, i.id) {
            self.span = i.span;
            self.show_as_text(&vs)?;
        }
        if let Some(cs) = waiting(&mut self.check_before, i.id) {
            self.span = i.span;
            self.check_parts(&cs)?;
        }
        self.instr_kind(i)?;
        if let Some(vs) = waiting(&mut self.show_after, i.id) {
            self.span = i.span;
            self.show_as_text(&vs)?;
        }
        if let Some(cs) = waiting(&mut self.check_after, i.id) {
            self.span = i.span;
            self.check_parts(&cs)?;
        }
        Ok(())
    }

    /// The tree-walker checks each `pack` root and chain step as soon as it
    /// is evaluated; `pack` and `chain.make` check them all once all are
    /// evaluated. So every part but the last is checked where the
    /// tree-walker checks it (after its own code, before the next part's),
    /// and a part that fails goes straight to the instruction, which raises
    /// that part's error, the first it finds, at the part's position. A
    /// root that is a non-empty string constant needs no check. For a
    /// `pack` whose roots run script code (a pull, a function value), the
    /// statement is marked: such a root can burn, and the VM refuses a
    /// `pack` after anything was journaled where the tree-walker does not.
    fn schedule_checks(&mut self, b: &'m Block, j: usize) {
        let i = &b.instrs[j];
        let (parts, part): (Vec<ValueId>, Part) = match &i.kind {
            Kind::PackDecl(vs) => (vs.clone(), Part::Root),
            Kind::MakeChain { steps, .. } => (steps.iter().map(|s| s.1).collect(), Part::Step),
            _ => return,
        };
        // The parts' own code: from the statement's step mark on.
        let k = (0..j)
            .rev()
            .find(|&k| matches!(b.instrs[k].kind, Kind::Step(_)))
            .map_or(0, |k| k + 1);
        let code = &b.instrs[k..j];
        if matches!(part, Part::Root) {
            let mut runs = false;
            for c in code {
                walk_one(c, &mut |x| {
                    runs |= matches!(
                        x.kind,
                        Kind::CallUser { .. }
                            | Kind::CallValue { .. }
                            | Kind::Closure(_)
                            | Kind::Load(_)
                    );
                });
            }
            if runs {
                self.pack_runs_code.insert(i.id);
                return;
            }
        }
        if parts.len() < 2 {
            return;
        }
        let to = self.label();
        self.part_to.insert(i.id, to);
        let def_of = |v: &ValueId| self.f.vals.get(v.0 as usize).map(|x| x.def);
        let mut anchor: Option<ir::InstrId> = None;
        for (n, v) in parts.iter().enumerate() {
            let def = def_of(v).filter(|d| code.iter().any(|c| c.id == *d));
            if n + 1 < parts.len() && !self.known_good(*v, part) {
                let at = PartCheck { v: *v, part, to };
                match (def, anchor, code.first()) {
                    (Some(d), _, _) => self.check_after.entry(d).or_default().push(at),
                    (None, Some(a), _) => self.check_after.entry(a).or_default().push(at),
                    (None, None, Some(c)) => self.check_before.entry(c.id).or_default().push(at),
                    // Nothing is evaluated between the parts.
                    (None, None, None) => {}
                }
            }
            if def.is_some() {
                anchor = def;
            }
        }
    }

    /// A part whose check cannot fail: a root that is a non-empty string
    /// constant, a step that is a function.
    fn known_good(&self, v: ValueId, part: Part) -> bool {
        let Some(info) = self.f.vals.get(v.0 as usize) else {
            return false;
        };
        match part {
            Part::Root => matches!(
                self.instr_at(info.def).map(|i| &i.kind),
                Some(Kind::Const(Const::Str(s))) if !s.trim().is_empty()
            ),
            Part::Step => info.ty == Ty::Func,
        }
    }

    /// Check parts as the tree-walker does (`pack_root`, `chain_step`),
    /// going to the instruction when one fails.
    fn check_parts(&mut self, cs: &[PartCheck]) -> Result<(), Error> {
        for c in cs {
            let x = self.val(c.v)?;
            let t = self.type_name_of(x)?;
            match c.part {
                Part::Root => {
                    self.jump_if_is(t, "string", c.to, false)?;
                    let w = self.alloc();
                    let trim = self.konst(ConstKey::Str("trim"));
                    self.list_form(w, Form::Method(trim), &[Src::Reg(x)])?;
                    self.jump_if_is(w, "", c.to, true)?;
                    self.free(w);
                }
                Part::Step => {
                    let ok = self.label();
                    self.jump_if_is(t, "function", ok, true)?;
                    self.jump_if_is(t, "chain", c.to, false)?;
                    self.place(ok);
                }
            }
            self.free(t);
        }
        Ok(())
    }

    fn show_as_text(&mut self, vs: &[(Shown, ValueId)]) -> Result<(), Error> {
        for (shown, v) in vs {
            let x = self.val(*v)?;
            let t = self.alloc();
            // Where it's too long, the error is at what it's shown in, as the instruction has it.
            let at = self.instr_at(shown.0).map_or(self.span, |i| i.span);
            self.at(at, |s| s.abc(Op::INTERP, t, x, 0))?;
            self.text_of.insert(*shown, t);
        }
        Ok(())
    }

    /// The tree-walker shows each `exhale` part and interpolation piece as
    /// soon as it is evaluated; the instruction shows them all at the end.
    /// A part that is not a scalar, and that the code of a later part may
    /// change ([`may_change_a_value`]), is turned to text where the
    /// tree-walker would have shown it: after the code that makes it, or, for
    /// a value made elsewhere (a pass replaced the read), after the previous
    /// part's code, or before the first part's.
    fn schedule_shows(&mut self, b: &Block, j: usize) {
        let i = &b.instrs[j];
        let parts: Vec<ValueId> = match &i.kind {
            Kind::Interp(ps) => ps
                .iter()
                .filter_map(|p| match p {
                    Piece::Val(v) => Some(*v),
                    Piece::Lit(_) => None,
                })
                .collect(),
            Kind::Exhale(vs) => vs.clone(),
            _ => return,
        };
        // The parts' own code: the instructions just before it that start
        // at or after its own start, up to the statement's step mark.
        // Lines and columns, not bytes: an interpolated piece's byte span
        // counts from its string.
        let mut k = j;
        while k > 0 && {
            let p = &b.instrs[k - 1];
            !matches!(p.kind, Kind::Step(_))
                && (p.span.line, p.span.col) >= (i.span.line, i.span.col)
        } {
            k -= 1;
        }
        let code = &b.instrs[k..j];
        let def_of = |v: &ValueId| self.f.vals.get(v.0 as usize).map(|x| x.def);
        let mut anchor: Option<ir::InstrId> = None;
        for (n, v) in parts.iter().enumerate() {
            let def = def_of(v).filter(|d| code.iter().any(|c| c.id == *d));
            let scalar = self.f.vals.get(v.0 as usize).is_some_and(|x| {
                matches!(x.ty, Ty::Str | Ty::Int | Ty::Float | Ty::Bool | Ty::Null)
            });
            // What runs between the moment the tree-walker shows it and the instruction.
            let from = def.or(anchor);
            let behind = from.and_then(|d| code.iter().position(|c| c.id == d));
            let later = code.get(behind.map_or(0, |at| at + 1)..);
            let changes = later.is_some_and(|c| c.iter().any(|c| may_change_a_value(&c.kind)));
            if n + 1 < parts.len() && !scalar && changes {
                let at = ((i.id, n), *v);
                match (from, code.first()) {
                    (Some(d), _) => self.show_after.entry(d).or_default().push(at),
                    (None, Some(c)) => self.show_before.entry(c.id).or_default().push(at),
                    // No code runs before the instruction: it shows it.
                    (None, None) => {}
                }
            }
            if def.is_some() {
                anchor = def;
            }
        }
    }

    fn instr_kind(&mut self, i: &'m Instr) -> Result<(), Error> {
        self.span = i.span;
        if let Some(c) = refused_kind(&i.kind) {
            return Err(self.refuse(c, i.span));
        }
        match &i.kind {
            Kind::Step(_) => {
                let k = self.nest();
                self.steps(k, 1)?;
            }
            Kind::Const(_) if i.result.is_some_and(|v| self.made_of(v) == Made::Unloaded) => {}
            Kind::Const(c) => {
                let made = match i.result.map(|v| self.made_of(v)) {
                    Some(Made::Hoist(nth)) => self.hoisted.get(nth as usize).copied().flatten(),
                    _ => None,
                };
                match (made, i.result) {
                    // Made before its loop: that register, never freed
                    // with the value.
                    (Some(r), Some(v)) => self.settle(v, Home::Held(r)),
                    _ => {
                        let r = self.define(i)?;
                        self.load_lit(r, Lit::of(c))?;
                    }
                }
            }
            Kind::Load(v) => match i.result.filter(|r| self.made_of(*r) == Made::Alias) {
                Some(r) => {
                    let s = self.var(*v)?;
                    self.settle(r, Home::Held(s));
                }
                None => {
                    let r = self.define(i)?;
                    self.read_slot(r, *v)?;
                }
            },
            Kind::Decl(v, x) | Kind::Store(v, x) => {
                let x = self.val(*x)?;
                match self.slot(*v)? {
                    // Made in place.
                    Slot::Reg(s) if s == x => {}
                    Slot::Reg(s) => self.abc(Op::MOV, s, x, 0)?,
                    Slot::Up(u) => self.write_captured(*v, u, x)?,
                }
            }
            // A computed map key, checked where the tree-walker checks it
            // (after the key, before the entry's value): `insertmap` into a
            // scratch map raises the tree-walker's own error for anything
            // but a string or an int, at the key's row; then the key is
            // its text (a string stays, an int becomes its digits).
            Kind::Key(k) => {
                let k = self.val(*k)?;
                let r = self.define(i)?;
                let t = self.alloc();
                self.abc(Op::NEWMAP, t, 1, 0)?;
                self.abc(Op::INSERTMAP, t, k, k)?;
                self.free(t);
                self.abc(Op::INTERP, r, k, 0)?;
            }
            Kind::Unary(UnOp::Not, x) if i.result.is_some_and(|r| self.fused(r)) => {
                if let Some(r) = i.result {
                    self.pending_not.insert(r, *x);
                }
            }
            Kind::Unary(op, x) => {
                let x = self.val(*x)?;
                let r = self.define(i)?;
                let op = match op {
                    UnOp::Neg => Op::NEG,
                    UnOp::Not => Op::NOT,
                };
                self.abc(op, r, x, 0)?;
            }
            Kind::Binary(op, a, b) if i.result.is_some_and(|r| self.fused(r)) => {
                if let Some(r) = i.result {
                    self.pending.insert(
                        r,
                        PendingCmp {
                            op: *op,
                            a: *a,
                            b: *b,
                            span: i.span,
                        },
                    );
                }
            }
            Kind::Binary(op, a, b) => {
                if let Some(swap) = self.k_form(i) {
                    let (x, k) = if swap { (*b, *a) } else { (*a, *b) };
                    return self.binary_k(i, *op, x, k);
                }
                let left = *a;
                let (a, b) = (self.val(*a)?, self.val(*b)?);
                if *op == BinOp::Range {
                    let bounds = |v| matches!(self.made_of(v), Made::Bounds { .. });
                    if i.result.is_some_and(bounds) {
                        // Read by a `for` as its bounds: nothing to make here.
                        return Ok(());
                    }
                    let r = self.define(i)?;
                    return self.range_value(r, a, b);
                }
                let (code, negate) = r_op(*op).ok_or_else(|| not_plain(*op))?;
                let r = match op {
                    BinOp::Add => self.define_over(i, left)?,
                    _ => self.define(i)?,
                };
                self.abc(code, r, a, b)?;
                if negate {
                    self.abc(Op::NOT, r, r, 0)?;
                }
            }
            Kind::Short { op, subject, rhs } => {
                if let Some(Made::Jumps { when }) = i.result.map(|r| self.made_of(r)) {
                    let settles = *op == ShortOp::Or;
                    return self.short_jumps(i, when, settles, *subject, rhs);
                }
                let s = self.val(*subject)?;
                let r = self.define(i)?;
                let end = self.label();
                // A subject made in the block's register needs no move.
                if s != r {
                    self.abc(Op::MOV, r, s, 0)?;
                }
                match op {
                    // `and`: a falsy subject is the result.
                    ShortOp::And => self.jump(Op::TESTN, r, end)?,
                    // `or`: a truthy subject is the result.
                    ShortOp::Or => self.jump(Op::TEST, r, end)?,
                    // `??`: a subject that is not null is the result;
                    // `?.`: a null subject is the result.
                    ShortOp::Coalesce | ShortOp::Safe => {
                        let t = self.alloc();
                        self.abc(Op::LOADNULL, t, 0, 0)?;
                        self.abc(Op::EQ, t, r, t)?;
                        let op = if *op == ShortOp::Coalesce {
                            Op::TESTN
                        } else {
                            Op::TEST
                        };
                        self.jump(op, t, end)?;
                        self.free(t);
                    }
                }
                self.yields.push(YieldTo::Reg(r));
                self.block(rhs)?;
                self.yields.pop();
                self.place(end);
            }
            Kind::Closure(fid) => {
                let target = self
                    .cx
                    .m
                    .funcs
                    .get(fid.0 as usize)
                    .ok_or_else(|| Error::Internal(format!("no function {}", fid.0)))?;
                let (mut child, ids) = self.cx.function(fid.0 as usize, target, self.depth + 1)?;
                self.span = i.span;
                // One upvalue per captured slot, in the child's capture
                // order: this function's register (its cell), or this
                // function's own upvalue.
                for c in &target.captures {
                    child.upvalues.push(match self.slot(*c)? {
                        Slot::Reg(r) => UpvalDesc {
                            kind: UpvalKind::ParentLocal,
                            index: u16::try_from(r).map_err(|_| self.too_wide(Op::CLOSURE))?,
                        },
                        Slot::Up(u) => UpvalDesc {
                            kind: UpvalKind::ParentUpvalue,
                            index: u16::try_from(u).map_err(|_| self.too_wide(Op::CLOSURE))?,
                        },
                    });
                }
                let index = self.children.len() as u32;
                self.children.push(child);
                self.child_ids.push(ids);
                let r = self.define(i)?;
                self.abx(Op::CLOSURE, r, index)?;
            }
            Kind::CallBuiltin { callee, args } => {
                let index = crate::stdlib::builtin_index(callee).ok_or_else(|| {
                    self.refuse(
                        format!("`{callee}`, a builtin this cig does not carry"),
                        i.span,
                    )
                })?;
                if self.listed(i) {
                    let srcs = self.srcs(args)?;
                    self.list_form_of(i, Form::Builtin(index), &srcs)?;
                } else if args.is_empty() {
                    // Nothing to read: the result is made where it is
                    // wanted.
                    let (r, scratch) = self.result_reg(i)?;
                    self.abc(Op::CALLB, r, index, 0)?;
                    if scratch {
                        self.free(r);
                    }
                } else {
                    let w = self.window(i.id, None, args)?;
                    self.abc(Op::CALLB, w, index, args.len() as u32)?;
                    self.call_result(i, w, args.len());
                }
            }
            // A pull that needs no closure, given its own number of
            // arguments: the call names it in the table of callees, and
            // the window's first register is only where the result goes.
            Kind::CallUser { func, args }
                if crate::lower::cir::free::calls_free(self.cx.m, *func, args.len()) =>
            {
                let k = match self.callees.iter().position(|c| c == func) {
                    Some(k) => k,
                    None => {
                        self.callees.push(*func);
                        self.callees.len() - 1
                    }
                };
                let w = self.window(i.id, None, args)?;
                self.abc(Op::CALLF, w, args.len() as u32, k as u32)?;
                self.call_result(i, w, args.len());
            }
            // Any other call of a pull by name: one that captures, and a
            // call with the wrong count, which raises `E401` from the
            // function value when it is reached.
            Kind::CallUser { func, args } => {
                let slot = *self.cx.pull_slot.get(func).ok_or_else(|| {
                    Error::Internal(format!("no slot holds the closure of function {}", func.0))
                })?;
                // The closure is read straight into the window.
                let w = self.window(i.id, None, args)?;
                self.read_slot(w, slot)?;
                self.abc(Op::CALL, w, args.len() as u32, 0)?;
                self.call_result(i, w, args.len());
            }
            Kind::CallValue { f, args } => {
                let callee = self.val(*f)?;
                let w = self.window(i.id, Some(callee), args)?;
                self.abc(Op::CALL, w, args.len() as u32, 0)?;
                self.call_result(i, w, args.len());
            }
            Kind::If {
                cond,
                then,
                otherwise,
            } => {
                let other = self.label();
                self.leave(*cond, false, other)?;
                self.block(then)?;
                match otherwise {
                    Some(o) => {
                        let end = self.label();
                        if !ends(then) {
                            self.span = i.span;
                            self.jump(Op::JMP, 0, end)?;
                        }
                        self.place(other);
                        self.block(o)?;
                        self.place(end);
                    }
                    None => self.place(other),
                }
            }
            Kind::Loop { cond, body } => {
                let outer = self.nest();
                let (head, exit) = (self.label(), self.label());
                self.steps(outer + 1, 0)?;
                self.loops.push(LoopCx {
                    cont: head,
                    cont_op: Op::LOOP,
                    exit,
                    open: self.open.len(),
                });
                self.place(head);
                // Falsy leaves the loop.
                self.yields.push(YieldTo::Exit {
                    when: false,
                    to: exit,
                });
                self.block(cond)?;
                self.yields.pop();
                self.block(body)?;
                if !ends(body) {
                    self.span = i.span;
                    self.jump(Op::LOOP, 0, head)?;
                }
                self.loops.pop();
                self.place(exit);
                self.span = i.span;
                self.steps(outer, 0)?;
            }
            Kind::Yield(v) => match self.yields.last() {
                Some(YieldTo::Reg(r)) => {
                    let r = *r;
                    let x = self.val(*v)?;
                    // Made in the block's register already, or moved.
                    if x != r {
                        self.abc(Op::MOV, r, x, 0)?;
                    }
                }
                Some(YieldTo::Exit { when, to }) => {
                    let (when, to) = (*when, *to);
                    self.leave(*v, when, to)?;
                }
                None => return Err(Error::Internal("a `yield` outside a value block".into())),
            },
            Kind::Ret(v) => {
                let mut x = match self.waits.take() {
                    Some(r) => r,
                    None => self.val(*v)?,
                };
                // `ret` closes every burn of the frame, and `try.leave` the
                // ones opened inside its try: only the tries are left here.
                let is_in = |open: &OpenCx| matches!(open, OpenCx::Try { is_left: false, .. });
                if self.open.iter().any(is_in) {
                    // The finallys the `snuff` crosses run before the
                    // `ret`: the value waits where none of them writes.
                    let r = self.ret_reg();
                    self.abc(Op::MOV, r, x, 0)?;
                    for k in (0..self.open.len()).rev() {
                        if let OpenCx::Try {
                            in_finally,
                            is_left: false,
                            ..
                        } = self.open[k]
                        {
                            self.abc(Op::TRY_LEAVE, u32::from(in_finally), 0, 0)?;
                        }
                    }
                    x = r;
                }
                self.abc(Op::RET, x, 0, 0)?;
                self.is_over();
            }
            Kind::Break | Kind::Continue => {
                let Some(l) = self.loops.last() else {
                    return Err(Error::Internal(
                        "`break` or `continue` outside a loop".into(),
                    ));
                };
                let (op, to) = match i.kind {
                    Kind::Break => (Op::JMP, l.exit),
                    _ => (l.cont_op, l.cont),
                };
                let opened = l.open;
                self.leave_open(opened)?;
                self.jump(op, 0, to)?;
                self.is_over();
            }
            Kind::Throw(v) => {
                let x = self.val(*v)?;
                self.abc(Op::THROW, x, 0, 0)?;
            }
            Kind::Prelude(name) => {
                let r = self.define(i)?;
                let k = self.konst(ConstKey::Str(name));
                self.abx(Op::LOADG, r, k)?;
            }
            Kind::Try {
                id,
                body,
                catch,
                finally,
            } => self.try_stmt(i, *id, body, catch.as_ref(), finally.as_ref())?,
            Kind::LeaveTry { of, run } => self.leave_try(i, *of, run.as_ref())?,
            Kind::ForEach { iter, var, body } => self.for_each(i, *iter, *var, body)?,
            Kind::MakeList(vs) if self.listed(i) => {
                let srcs = self.srcs(vs)?;
                self.list_form_of(i, Form::List, &srcs)?;
            }
            Kind::MakeList(vs) => {
                let regs = self.vals(vs)?;
                let r = self.define(i)?;
                self.abc(Op::NEWLIST, r, (vs.len() as u32).min(0xFFFF), 0)?;
                for x in regs {
                    self.abc(Op::APPENDLIST, r, x, 0)?;
                }
            }
            Kind::MakeMap(kv) if self.listed(i) => {
                // A key and a value in turn; every key is a constant.
                let mut srcs = Vec::with_capacity(kv.len() * 2);
                for (k, x) in kv {
                    if let ir::MapKey::Static(name) = k {
                        srcs.push(Src::Lit(Lit::Str(name)));
                    }
                    srcs.push(self.src(*x)?);
                }
                self.list_form_of(i, Form::Map, &srcs)?;
            }
            Kind::MakeMap(kv) => {
                let r = self.define(i)?;
                self.abc(Op::NEWMAP, r, (kv.len() as u32).min(0xFFFF), 0)?;
                for (k, x) in kv {
                    let x = self.val(*x)?;
                    match k {
                        ir::MapKey::Static(name) => {
                            let t = self.alloc();
                            let c = self.konst(ConstKey::Str(name));
                            self.abx(Op::LOADK, t, c)?;
                            self.abc(Op::INSERTMAP, r, t, x)?;
                            self.free(t);
                        }
                        // A `key`'s value: a string, so this cannot fail.
                        ir::MapKey::Dyn(key, _) => {
                            let key = self.val(*key)?;
                            self.abc(Op::INSERTMAP, r, key, x)?;
                        }
                    }
                }
            }
            Kind::Interp(pieces) if self.listed(i) => {
                // Each piece where it lies: a literal in the pool, a
                // value in its register, or the text it was turned to
                // where it was made (`schedule_shows`).
                let mut srcs = Vec::with_capacity(pieces.len().max(1));
                let mut texts = Vec::new();
                let mut values = 0;
                for p in pieces {
                    srcs.push(match p {
                        Piece::Lit(l) => Src::Lit(Lit::Str(l)),
                        Piece::Val(v) => {
                            values += 1;
                            match self.text_of.remove(&(i.id, values - 1)) {
                                Some(t) => {
                                    texts.push(t);
                                    Src::Reg(t)
                                }
                                None => self.src(*v)?,
                            }
                        }
                    });
                }
                if srcs.is_empty() {
                    srcs.push(Src::Lit(Lit::Str("")));
                }
                // The first part where it lies, and not a text it was turned to.
                let first = match (pieces.first(), srcs.first()) {
                    (Some(Piece::Val(v)), Some(Src::Reg(r)))
                        if i.result.is_some() && self.homes.get(v.0).reg() == Some(*r) =>
                    {
                        Some(*v)
                    }
                    _ => None,
                };
                match first {
                    Some(v) => {
                        let r = self.define_over(i, v)?;
                        self.list_form(r, Form::Interp, &srcs)?;
                    }
                    None => self.list_form_of(i, Form::Interp, &srcs)?,
                }
                for t in texts {
                    self.free(t);
                }
            }
            Kind::Interp(pieces) => {
                let mut regs = Vec::new();
                let mut values = 0;
                for p in pieces {
                    regs.push(match p {
                        Piece::Lit(l) => Err(l.as_str()),
                        Piece::Val(v) => {
                            values += 1;
                            Ok(self.shown((i.id, values - 1), *v)?)
                        }
                    });
                }
                let r = self.define(i)?;
                let n = regs.len().max(1) as u32;
                let w = self.alloc_window(n);
                if regs.is_empty() {
                    let c = self.konst(ConstKey::Str(""));
                    self.abx(Op::LOADK, w, c)?;
                }
                let mut texts = Vec::new();
                for (k, x) in regs.into_iter().enumerate() {
                    match x {
                        Ok((x, text)) => {
                            self.abc(Op::MOV, w + k as u32, x, 0)?;
                            if text {
                                texts.push(x);
                            }
                        }
                        Err(l) => {
                            let c = self.konst(ConstKey::Str(l));
                            self.abx(Op::LOADK, w + k as u32, c)?;
                        }
                    }
                }
                self.abc(Op::INTERP, r, w, n - 1)?;
                for k in 0..n {
                    self.free(w + k);
                }
                for t in texts {
                    self.free(t);
                }
            }
            Kind::Exhale(vs) => {
                let mut regs = Vec::new();
                for (n, v) in vs.iter().enumerate() {
                    regs.push(self.shown((i.id, n), *v)?);
                }
                let w = self.alloc_window((regs.len() as u32).max(1));
                for (k, (x, _)) in regs.iter().enumerate() {
                    self.abc(Op::MOV, w + k as u32, *x, 0)?;
                }
                self.abc(Op::EXHALE, w, regs.len() as u32, 0)?;
                for k in 0..(regs.len() as u32).max(1) {
                    self.free(w + k);
                }
                for (x, text) in regs {
                    if text {
                        self.free(x);
                    }
                }
            }
            Kind::Member { obj, name, safe } => {
                let o = self.val(*obj)?;
                let r = self.define(i)?;
                let k = self.konst(ConstKey::Str(name));
                if *safe {
                    self.safe_member(r, o, k)?;
                } else {
                    self.abc(Op::GETFIELD, r, o, k)?;
                }
            }
            Kind::Index { obj, idx, idx_at } => {
                let (o, x) = (self.val(*obj)?, self.val(*idx)?);
                let r = self.define(i)?;
                self.index_read(r, o, x, *idx_at)?;
            }
            Kind::SetIndex {
                obj,
                idx,
                op,
                val,
                obj_at,
                idx_at,
            } => {
                let (o, x) = (self.val(*obj)?, self.val(*idx)?);
                self.index_store(o, x, *val, *op, *idx_at, *obj_at)?;
            }
            Kind::SetMember {
                obj,
                name,
                op,
                val,
                obj_at,
            } => {
                let o = self.val(*obj)?;
                let k = self.konst(ConstKey::Str(name));
                self.member_store(o, k, *val, *op, *obj_at)?;
            }
            Kind::CallMethod { recv, name, args } if self.listed(i) => {
                // The receiver, then the arguments.
                let mut srcs = Vec::with_capacity(args.len() + 1);
                srcs.push(self.src(*recv)?);
                srcs.extend(self.srcs(args)?);
                let k = self.konst(ConstKey::Str(name));
                self.list_form_of(i, Form::Method(k), &srcs)?;
            }
            Kind::CallMethod { recv, name, args } => {
                let recv = self.val(*recv)?;
                let k = self.konst(ConstKey::Str(name));
                let w = self.window(i.id, Some(recv), args)?;
                self.abc(Op::CALLM, w, k, args.len() as u32)?;
                self.call_result(i, w, args.len());
            }
            Kind::Burn(b) => self.burn_stmt(i, b)?,
            Kind::BurnOp { callee, args, .. } => {
                let kind = crate::vm::burn_op_kind(callee).ok_or_else(|| {
                    self.refuse(
                        format!("`{callee}`, an effect this cig's VM has no burn-op kind for"),
                        i.span,
                    )
                })?;
                if !self.open.iter().any(|o| matches!(o, OpenCx::Burn { .. })) {
                    self.bare_op = true;
                }
                let w = self.window(i.id, None, args)?;
                let k = self.konst(ConstKey::Str(callee));
                self.burn_op(w, k, args.len() as u32, kind as u32)?;
                self.call_result(i, w, args.len());
            }
            Kind::PackDecl(vs) => {
                if self.pack_runs_code.contains(&i.id) {
                    return Err(self.refuse("a `pack` root that runs a pull or a function", i.span));
                }
                let regs = self.vals(vs)?;
                let n = regs.len() as u32;
                let w = self.alloc_window(n.max(1));
                if let Some(l) = self.part_to.remove(&i.id) {
                    self.place(l);
                }
                for (k, x) in regs.iter().enumerate() {
                    self.abc(Op::MOV, w + k as u32, *x, 0)?;
                }
                self.abc(Op::PACK, w, n, 0)?;
                // Each root's error at the root: its value's own position.
                for v in vs {
                    let at = self.def_of(*v).map_or(i.span, |d| d.span);
                    self.at(at, |s| s.abc(Op::NOP, 0, 0, 0))?;
                }
                for k in 0..n.max(1) {
                    self.free(w + k);
                }
            }
            Kind::MakeChain { name, steps } => {
                let regs: Vec<u32> = steps
                    .iter()
                    .map(|s| self.val(s.1))
                    .collect::<Result<_, _>>()?;
                let n = steps.len() as u32;
                let w = self.alloc_window(2 + 2 * n);
                if let Some(l) = self.part_to.remove(&i.id) {
                    self.place(l);
                }
                let chain = self
                    .var_info(*name)
                    .map(|x| x.name.as_str())
                    .ok_or_else(|| Error::Internal(format!("no slot {}", name.0)))?;
                let c = self.konst(ConstKey::Str(chain));
                self.abx(Op::LOADK, w + 1, c)?;
                for (k, ((label, _, _), x)) in steps.iter().zip(regs).enumerate() {
                    let at = w + 2 + 2 * k as u32;
                    match label {
                        Some(l) => {
                            let c = self.konst(ConstKey::Str(l));
                            self.abx(Op::LOADK, at, c)?;
                        }
                        None => self.abc(Op::LOADNULL, at, 0, 0)?,
                    }
                    self.abc(Op::MOV, at + 1, x, 0)?;
                }
                // A chain of the script's top level is also declared as a
                // top-level name, for `--light`.
                let top = u32::from(self.top_level(i));
                self.abc(Op::CHAIN_MAKE, w, 1 + 2 * n, top)?;
                for (_, _, at) in steps {
                    self.at(*at, |s| s.abc(Op::NOP, 0, 0, 0))?;
                }
                match self.slot(*name)? {
                    Slot::Reg(r) => self.abc(Op::MOV, r, w, 0)?,
                    Slot::Up(u) => self.write_captured(*name, u, w)?,
                }
                for k in 0..2 + 2 * n {
                    self.free(w + k);
                }
            }
        }
        Ok(())
    }

    /// `burn.op A, K, packed`: `(n << 4) | kind` unwidened, `(n << 8) |
    /// kind` behind a `WIDE` when an operand needs it.
    fn burn_op(&mut self, a: u32, k: u32, n: u32, kind: u32) -> Result<(), Error> {
        if a <= 0xFF && k <= 0xFF && n <= 0xF && kind <= 0xF {
            return self.abc(Op::BURN_OP, a, k, (n << 4) | kind);
        }
        if a > 0xFFFF || k > 0xFFFF || n > 0xFF || kind > 0xFF {
            return Err(self.too_wide(Op::BURN_OP));
        }
        let c = (n << 8) | kind;
        self.row();
        self.code.push(wide_prefix(
            (a >> 8) as u8,
            (((c >> 8) << 8) | (k >> 8)) as u16,
        ));
        self.code
            .push(Word::abc(Op::BURN_OP, a as u8, k as u8, c as u8));
        Ok(())
    }

    /// `burn (s, "label") { body } unburn { comp }` as `docs/BYTECODE.md`
    /// lays it out: the state map made fresh, `burn.enter class, Rg` at
    /// the burn's position, `comp.enter s, K[source], K["s"]` at the
    /// `unburn` block's, the body, `comp.leave`, `burn.leave`. A burn
    /// without `unburn { }`, or an unlit one, has no `comp.*`. A body that
    /// ends in a terminator (or in a burn whose body does) ends the burn's
    /// row there: its way out closed the burn, and nothing follows that no
    /// run reaches. A string literal
    /// label is the region's constant; any other label is the region's
    /// register, the label's value, evaluated before the state map and
    /// kept unwritten to the `burn.enter`, which reads it each time it
    /// runs; a `nop` right after it carries the label's position, where a
    /// label that is not a string is the tree-walker's error.
    fn burn_stmt(&mut self, i: &'m Instr, b: &'m BurnNode) -> Result<(), Error> {
        let (label, label_at) = match b.label {
            None => (RegionLabel::None, None),
            Some(v) => {
                let def = self.def_of(v);
                match def.map(|d| &d.kind) {
                    Some(Kind::Const(Const::Str(t))) => {
                        (RegionLabel::Const(self.konst(ConstKey::Str(t))), None)
                    }
                    _ => {
                        let at = b.label_at.or(def.map(|d| d.span)).unwrap_or(i.span);
                        (RegionLabel::Reg(self.val(v)?), Some(at))
                    }
                }
            }
        };
        let class = u8::from(b.class == BurnClass::Unlit);
        let comp = b.compensate.is_some() && class == 0;
        let region = self.regions.len() as u32;
        self.regions.push(BurnRegion { class, label });
        self.span = i.span;
        let state = match b.state {
            Some(s) => {
                let r = self.var(s)?;
                if self.celled(s) {
                    self.abc(Op::CELLNEW, r, 0, 0)?;
                }
                self.abc(Op::NEWMAP, r, 0, 0)?;
                Some((r, s))
            }
            None => None,
        };
        let pc_start = self.code.len() as u32;
        self.abx(Op::BURN_ENTER, u32::from(class), region)?;
        if let Some(at) = label_at {
            self.at(at, |s| s.abc(Op::NOP, 0, 0, 0))?;
        }
        if comp {
            let source = self.konst(ConstKey::Str(b.unburn_src.as_deref().unwrap_or("")));
            let (reg, name) = match state {
                Some((r, s)) => (
                    r,
                    self.var_info(s)
                        .map(|x| x.name.as_str())
                        .unwrap_or_default(),
                ),
                None => (0, ""),
            };
            let name = self.konst(ConstKey::Str(name));
            self.at(b.unburn_at.unwrap_or(i.span), |s| {
                s.abc(Op::COMP_ENTER, reg, source, name)
            })?;
        }
        self.open.push(OpenCx::Burn { comp });
        self.block(&b.body)?;
        self.open.pop();
        self.span = i.span;
        if !diverges(&b.body) {
            if comp {
                self.abc(Op::COMP_LEAVE, 0, 0, 0)?;
            }
            self.abc(Op::BURN_LEAVE, 0, 0, 0)?;
        }
        self.region_rows.push(RegionRow {
            pc_start,
            pc_end: self.code.len() as u32,
            region,
        });
        Ok(())
    }

    /// `R(r) = lit`.
    fn load_lit(&mut self, r: u32, lit: Lit<'m>) -> Result<(), Error> {
        match lit {
            Lit::Null => self.abc(Op::LOADNULL, r, 0, 0),
            Lit::Bool(b) => self.abc(Op::LOADBOOL, r, u32::from(b), 0),
            Lit::Int(x) => self.load_int(r, x),
            Lit::Float(x) => {
                let k = self.konst(ConstKey::Float(x));
                self.abx(Op::LOADK, r, k)
            }
            Lit::Str(x) => {
                let k = self.konst(ConstKey::Str(x));
                self.abx(Op::LOADK, r, k)
            }
        }
    }

    /// `R(r) = x`: `loadint` where it fits sixteen bits, else a constant.
    fn load_int(&mut self, r: u32, x: i64) -> Result<(), Error> {
        let Ok(small) = i16::try_from(x) else {
            let k = self.konst(ConstKey::Int(x));
            return self.abx(Op::LOADK, r, k);
        };
        if r > 0xFFFF {
            return Err(self.too_wide(Op::LOADINT));
        }
        self.row();
        if r > 0xFF {
            self.code.push(wide_prefix(
                (r >> 8) as u8,
                if small < 0 { 0xFFFF } else { 0 },
            ));
        }
        self.code.push(Word::asbx(Op::LOADINT, r as u8, small));
        Ok(())
    }

    fn vals(&self, vs: &[ValueId]) -> Result<Vec<u32>, Error> {
        vs.iter().map(|v| self.val(*v)).collect()
    }

    /// Where a list form finds `v`: in the pool when it is a constant the
    /// pool holds (whether or not it is also loaded for another reader),
    /// else in the register the value has.
    fn src(&self, v: ValueId) -> Result<Src<'m>, Error> {
        match self.def_of(v).map(|d| &d.kind) {
            Some(Kind::Const(c)) if !matches!(c, Const::Null) => Ok(Src::Lit(Lit::of(c))),
            _ => self.val(v).map(Src::Reg),
        }
    }

    fn srcs(&self, vs: &[ValueId]) -> Result<Vec<Src<'m>>, Error> {
        vs.iter().map(|v| self.src(*v)).collect()
    }

    /// The pool's index of a literal: `None` for null, which the pool
    /// does not hold.
    fn pooled(&mut self, lit: Lit<'m>) -> Option<u32> {
        let key = match lit {
            Lit::Null => return None,
            Lit::Bool(b) => ConstKey::Bool(b),
            Lit::Int(x) => ConstKey::Int(x),
            Lit::Float(x) => ConstKey::Float(x),
            Lit::Str(s) => ConstKey::Str(s),
        };
        Some(self.konst(key))
    }

    /// The register an instruction that writes its result alone writes:
    /// the value's place (a slot, a window, a value block's register, or
    /// a register of its own), or, for a result nothing names, a register
    /// to give back once the instruction is written (`true`).
    fn result_reg(&mut self, i: &Instr) -> Result<(u32, bool), Error> {
        match i.result {
            Some(_) => Ok((self.define(i)?, false)),
            None => Ok((self.alloc(), true)),
        }
    }

    /// The list form `form` of instruction `i` on `srcs`, its answer in
    /// the instruction's result register.
    fn list_form_of(&mut self, i: &Instr, form: Form, srcs: &[Src<'m>]) -> Result<(), Error> {
        let (r, scratch) = self.result_reg(i)?;
        self.list_form(r, form, srcs)?;
        if scratch {
            self.free(r);
        }
        Ok(())
    }

    /// `R(r) = form(srcs)`: one list form, each operand named where it
    /// lies. `r` may be one of the operands' registers.
    ///
    /// A literal whose pool index does not fit a list's sixteen bits (or
    /// null, which the pool does not hold) is loaded into a register the
    /// list names. Where the list cannot be made at all (the function's
    /// table is full, or a map's key is such a literal: a `mapof` key is
    /// the constant itself), the window form is written instead, which
    /// reads the same operands.
    fn list_form(&mut self, r: u32, form: Form, srcs: &[Src<'m>]) -> Result<(), Error> {
        let op = match form {
            Form::Builtin(_) => Op::CALLB_L,
            Form::Method(_) => Op::CALLM_L,
            Form::Interp => Op::INTERP_L,
            Form::List => Op::LISTOF,
            Form::Map => Op::MAPOF,
        };
        // A call of two or more operands is the window form's
        // ([`listed`]); the lowering's own sequences come through here
        // too.
        if matches!(form, Form::Builtin(_) | Form::Method(_)) && srcs.len() != 1 {
            return self.windowed(r, form, srcs);
        }
        // Each operand's place, before anything is written; a literal to
        // load has its place filled in once it is loaded.
        let mut ops: Vec<Operand> = Vec::with_capacity(srcs.len());
        let mut loads: Vec<(usize, Lit<'m>)> = Vec::new();
        for (n, s) in srcs.iter().enumerate() {
            ops.push(match *s {
                Src::Reg(x) => Operand::Reg(u16::try_from(x).map_err(|_| self.too_wide(op))?),
                Src::Lit(lit) => match self.pooled(lit).map(u16::try_from) {
                    Some(Ok(k)) => Operand::Const(k),
                    _ => {
                        loads.push((n, lit));
                        Operand::Reg(0)
                    }
                },
            });
        }
        let full = self.lists.len() >= LISTS_MOST;
        let key_loaded = matches!(form, Form::Map) && loads.iter().any(|(n, _)| n % 2 == 0);
        if key_loaded || (full && (!loads.is_empty() || !self.list_index.contains_key(&ops))) {
            return self.windowed(r, form, srcs);
        }
        let mut temps = Vec::new();
        for (n, lit) in loads {
            let t = self.alloc();
            self.load_lit(t, lit)?;
            temps.push(t);
            ops[n] = Operand::Reg(u16::try_from(t).map_err(|_| self.too_wide(op))?);
        }
        let next = self.lists.len() as u32;
        let l = match self.list_index.entry(ops) {
            Entry::Occupied(found) => *found.get(),
            Entry::Vacant(entry) => {
                self.lists.push(entry.key().clone());
                *entry.insert(next)
            }
        };
        match form {
            Form::Builtin(b) => self.abc(op, r, b, l)?,
            Form::Method(k) => self.abc(op, r, k, l)?,
            Form::Interp | Form::List | Form::Map => self.abc(op, r, l, 0)?,
        }
        for t in temps {
            self.free(t);
        }
        Ok(())
    }

    /// `R(at) = s`.
    fn put(&mut self, at: u32, s: Src<'m>) -> Result<(), Error> {
        match s {
            Src::Reg(x) if x == at => Ok(()),
            Src::Reg(x) => self.abc(Op::MOV, at, x, 0),
            Src::Lit(lit) => self.load_lit(at, lit),
        }
    }

    /// A register that holds `s`: its own, or one loaded for it, to give
    /// back (`true`).
    fn held(&mut self, s: Src<'m>) -> Result<(u32, bool), Error> {
        match s {
            Src::Reg(x) => Ok((x, false)),
            Src::Lit(lit) => {
                let t = self.alloc();
                self.load_lit(t, lit)?;
                Ok((t, true))
            }
        }
    }

    /// `R(r) = form(srcs)` by the window form, for a list form whose list
    /// cannot be made ([`FnLower::list_form`]): the operands moved or
    /// loaded into a window, in their order, the instruction on the
    /// window, and its answer moved to `r` last. A list and a map are
    /// built in a register of their own first, since `r` may be one of
    /// the operands.
    fn windowed(&mut self, r: u32, form: Form, srcs: &[Src<'m>]) -> Result<(), Error> {
        let n = srcs.len() as u32;
        match form {
            Form::Builtin(_) | Form::Method(_) | Form::Interp => {
                // `callb` leaves the window's first register for its
                // result; a method's receiver and an interpolation's
                // first part are the window's first.
                let lead = u32::from(matches!(form, Form::Builtin(_)));
                let w = self.alloc_window(n + lead);
                for (k, s) in srcs.iter().enumerate() {
                    self.put(w + lead + k as u32, *s)?;
                }
                match form {
                    Form::Builtin(b) => {
                        self.abc(Op::CALLB, w, b, n)?;
                        self.abc(Op::MOV, r, w, 0)?;
                    }
                    Form::Method(k) => {
                        self.abc(Op::CALLM, w, k, n.saturating_sub(1))?;
                        self.abc(Op::MOV, r, w, 0)?;
                    }
                    _ => self.abc(Op::INTERP, r, w, n.saturating_sub(1))?,
                }
                for k in 0..n + lead {
                    self.free(w + k);
                }
            }
            Form::List => {
                let t = self.alloc();
                self.abc(Op::NEWLIST, t, n.min(0xFFFF), 0)?;
                for s in srcs {
                    let (x, loaded) = self.held(*s)?;
                    self.abc(Op::APPENDLIST, t, x, 0)?;
                    if loaded {
                        self.free(x);
                    }
                }
                self.abc(Op::MOV, r, t, 0)?;
                self.free(t);
            }
            Form::Map => {
                let t = self.alloc();
                self.abc(Op::NEWMAP, t, (n / 2).min(0xFFFF), 0)?;
                for pair in srcs.chunks(2) {
                    let [key, value] = pair else {
                        return Err(Error::Internal("a map literal's key with no value".into()));
                    };
                    // The value first: the key's `loadk` stands right
                    // before its `insertmap`, where the VM knows it for a
                    // key the script wrote.
                    let (x, loaded) = self.held(*value)?;
                    let k = self.alloc();
                    self.put(k, *key)?;
                    self.abc(Op::INSERTMAP, t, k, x)?;
                    self.free(k);
                    if loaded {
                        self.free(x);
                    }
                }
                self.abc(Op::MOV, r, t, 0)?;
                self.free(t);
            }
        }
        Ok(())
    }

    /// The register an `exhale` part or interpolation piece shows: its
    /// text, when it was turned to text where it was made.
    fn shown(&mut self, shown: Shown, v: ValueId) -> Result<(u32, bool), Error> {
        match self.text_of.remove(&shown) {
            Some(t) => Ok((t, true)),
            None => Ok((self.val(v)?, false)),
        }
    }

    /// `type_of(R(x))` in a fresh register.
    fn type_name_of(&mut self, x: u32) -> Result<u32, Error> {
        let f = builtin("type_of")?;
        let w = self.alloc();
        self.list_form(w, Form::Builtin(f), &[Src::Reg(x)])?;
        Ok(w)
    }

    /// Jump to `to` when the type name in `R(t)` is (or, with `is`
    /// false, is not) `name`.
    fn jump_if_is(&mut self, t: u32, name: &'static str, to: Label, is: bool) -> Result<(), Error> {
        let k = self.konst(ConstKey::Str(name));
        let c = self.alloc();
        self.abc(Op::EQK, c, t, k)?;
        self.jump(if is { Op::TEST } else { Op::TESTN }, c, to)?;
        self.free(c);
        Ok(())
    }

    /// An instruction at another position than the current one.
    fn at(
        &mut self,
        span: Span,
        f: impl FnOnce(&mut Self) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let keep = self.span;
        self.span = span;
        let r = f(self);
        self.span = keep;
        r
    }

    /// `R(r) = R(o)[R(x)]`: one `getindex` at the expression's position,
    /// then a `nop` at the index's (`at`). The VM raises a wrong index type
    /// for a list, a string or a map at the `nop`'s row and every other
    /// error at the instruction's, through the interpreter's own `index`,
    /// as the tree-walker places them. A run never dispatches the `nop`.
    fn index_read(&mut self, r: u32, o: u32, x: u32, at: Span) -> Result<(), Error> {
        self.abc(Op::GETINDEX, r, o, x)?;
        self.at(at, |s| s.abc(Op::NOP, 0, 0, 0))
    }

    /// `R(t) = R(t) op v`, what a compound store computes.
    fn compute(&mut self, op: BinOp, t: u32, v: ValueId) -> Result<(), Error> {
        if self.stored_k(op, v) {
            return self.with_k(op, t, t, v, false);
        }
        let (code, _) = r_op(op).ok_or_else(|| not_plain(op))?;
        let v = self.val(v)?;
        self.abc(code, t, t, v)
    }

    /// `R(o)[R(x)] op= v`. The tree-walker puts a wrong index type for
    /// a list or a map at the index (`at`), a value that cannot be
    /// indexed at the object (`obj_at`), and the rest (`E504`, a missing
    /// key in a compound, the operator's own error) at the statement. A
    /// compound reads before it stores, and its read fails as the store
    /// would: two `nop`s after the `getindex` say so, with the positions a
    /// store's two have. What was read that way can be stored.
    fn index_store(
        &mut self,
        o: u32,
        x: u32,
        v: ValueId,
        op: AssignOp,
        at: Span,
        obj_at: Span,
    ) -> Result<(), Error> {
        let Some(op) = op.computes() else {
            // One `setindex` at the statement's position, then a `nop` at
            // the index's and one at the object's: the VM raises a wrong
            // index type for a list or a map at the first, a store into
            // anything else at the second, and the rest at the
            // instruction's, through the interpreter's own `set_index`.
            let v = self.val(v)?;
            self.abc(Op::SETINDEX, o, x, v)?;
            self.at(at, |s| s.abc(Op::NOP, 0, 0, 0))?;
            return self.at(obj_at, |s| s.abc(Op::NOP, 0, 0, 0));
        };
        let t = self.alloc();
        self.index_read(t, o, x, at)?;
        self.at(obj_at, |s| s.abc(Op::NOP, 0, 0, 0))?;
        self.compute(op, t, v)?;
        self.abc(Op::SETINDEX, o, x, t)?;
        self.free(t);
        Ok(())
    }

    /// `R(o).name op= v`: `setfield`'s type error is at the object. A
    /// compound's read fails as the store would, with no hint for a missing
    /// key: a `nop` after the `getfield` says so, at the object's position.
    /// What was read that way can be stored.
    fn member_store(
        &mut self,
        o: u32,
        k: u32,
        v: ValueId,
        op: AssignOp,
        obj_at: Span,
    ) -> Result<(), Error> {
        let Some(op) = op.computes() else {
            let v = self.val(v)?;
            return self.at(obj_at, |s| s.abc(Op::SETFIELD, o, k, v));
        };
        let t = self.alloc();
        self.abc(Op::GETFIELD, t, o, k)?;
        self.at(obj_at, |s| s.abc(Op::NOP, note::TO_STORE, 0, 0))?;
        self.compute(op, t, v)?;
        self.abc(Op::SETFIELD, o, k, t)?;
        self.free(t);
        Ok(())
    }

    /// `R(r) = R(o)?.name`: null for null and for a map without the key, the
    /// plain member read otherwise. The `nop` after the `getfield` says so.
    fn safe_member(&mut self, r: u32, o: u32, k: u32) -> Result<(), Error> {
        self.abc(Op::GETFIELD, r, o, k)?;
        self.abc(Op::NOP, note::SAFE, 0, 0)
    }

    /// `R(r) = R(a)..R(b)`, the list. `forprep` checks the bounds as
    /// `a..b` does (`E403` for anything but two ints, `E512` past
    /// 10,000,000) and, either way, goes on to the next instruction: no
    /// loop, so no step to charge. Then two ints that fit are `range(a,
    /// b)`, which makes the same list, or an empty one when `b <= a`.
    fn range_value(&mut self, r: u32, a: u32, b: u32) -> Result<(), Error> {
        let range = builtin("range")?;
        let w = self.alloc_window(4);
        self.abc(Op::MOV, w, a, 0)?;
        self.abc(Op::MOV, w + 1, b, 0)?;
        self.load_int(w + 2, 1)?;
        let next = self.label();
        self.jump(Op::FORPREP, w, next)?;
        self.place(next);
        let (empty, end) = (self.label(), self.label());
        let c = self.alloc();
        self.abc(Op::LE, c, b, a)?;
        self.jump(Op::TEST, c, empty)?;
        self.free(c);
        self.list_form(r, Form::Builtin(range), &[Src::Reg(a), Src::Reg(b)])?;
        self.jump(Op::JMP, 0, end)?;
        self.place(empty);
        self.abc(Op::NEWLIST, r, 0, 0)?;
        self.place(end);
        for k in 0..4 {
            self.free(w + k);
        }
        Ok(())
    }

    /// `for x in v`: over `a..b` with `forprep`/`forloop`, anything else
    /// with `iterprep`/`iternext`. The item is `R(A+3)`; a shared one
    /// takes a fresh cell at the top of each turn. The body's first
    /// instruction is its `step.iter`, after the exit test, so every turn
    /// is charged.
    fn for_each(
        &mut self,
        i: &'m Instr,
        iter: ValueId,
        var: VarId,
        body: &'m Block,
    ) -> Result<(), Error> {
        let outer = self.nest();
        let (cont, exit) = (self.label(), self.label());
        let celled = self.celled(var);
        // The window of an item with a cell is the item's alone, as a
        // shared slot's register is.
        let a = if celled {
            self.fresh(4)
        } else {
            self.alloc_window(4)
        };
        self.var_reg.insert(var, a + 3);
        if let Made::Bounds { lo, hi, .. } = self.made_of(iter) {
            let range_span = self.def_of(iter).map_or(i.span, |d| d.span);
            let (lo, hi) = (self.val(lo)?, self.val(hi)?);
            self.abc(Op::MOV, a, lo, 0)?;
            self.abc(Op::MOV, a + 1, hi, 0)?;
            self.load_int(a + 2, 1)?;
            self.steps(outer + 1, 0)?;
            // `E403` and `E512` are the range's, at its position.
            self.span = range_span;
            self.jump(Op::FORPREP, a, exit)?;
            self.span = i.span;
            let top = self.label();
            self.place(top);
            self.loops.push(LoopCx {
                cont,
                cont_op: Op::JMP,
                exit,
                open: self.open.len(),
            });
            if celled {
                self.abc(Op::CELLNEW, a + 3, 0, 0)?;
            }
            self.block(body)?;
            self.loops.pop();
            self.place(cont);
            self.span = i.span;
            self.jump(Op::FORLOOP, a, top)?;
        } else {
            let it = self.val(iter)?;
            self.abc(Op::MOV, a, it, 0)?;
            // `E405` is at the `for`.
            self.abc(Op::ITERPREP, a, 0, 0)?;
            self.steps(outer + 1, 0)?;
            let head = self.label();
            self.place(head);
            self.jump(Op::ITERNEXT, a, exit)?;
            self.loops.push(LoopCx {
                cont,
                cont_op: Op::JMP,
                exit,
                open: self.open.len(),
            });
            if celled {
                self.abc(Op::CELLNEW, a + 3, 0, 0)?;
            }
            self.block(body)?;
            self.loops.pop();
            self.place(cont);
            self.span = i.span;
            self.jump(Op::LOOP, 0, head)?;
        }
        self.place(exit);
        self.span = i.span;
        self.steps(outer, 0)?;
        if !celled {
            self.var_reg.remove(&var);
            for k in 0..4 {
                self.free(a + k);
            }
        }
        Ok(())
    }

    /// Leave the tries and burns opened since `down_to`, innermost first:
    /// a try in its body or catch runs its finally (`try.leave 0`), one in
    /// its finally drops what it had pending (`try.leave 1`); a burn stops
    /// its compensation covering (`comp.leave`, when it has one) and closes
    /// (`burn.leave`). A `try.leave` closes the burns opened inside its try
    /// too, but they are closed already: innermost first.
    fn leave_open(&mut self, down_to: usize) -> Result<(), Error> {
        for k in (down_to..self.open.len()).rev() {
            match self.open[k] {
                OpenCx::Try { is_left: true, .. } => {}
                OpenCx::Try { in_finally, .. } => {
                    self.abc(Op::TRY_LEAVE, u32::from(in_finally), 0, 0)?;
                }
                OpenCx::Burn { comp, .. } => {
                    if comp {
                        self.abc(Op::COMP_LEAVE, 0, 0, 0)?;
                    }
                    self.abc(Op::BURN_LEAVE, 0, 0, 0)?;
                }
            }
        }
        Ok(())
    }

    /// The register in which a `snuff`'s value waits while the finallys that it
    /// crosses run.
    ///
    /// None of these may write there. A `snuff` in one of them may be dropped: a
    /// `break` in a finally further in does that, or an error that is caught in
    /// there, and then the first one goes on. So the ones in a finally take the
    /// registers behind all that were taken in its `try` and its catch
    /// ([`FnLower::try_stmt`]).
    fn ret_reg(&mut self) -> u32 {
        while self.ret_regs.len() <= self.ret_reg {
            let r = self.fresh(1);
            self.ret_regs.push(r);
        }
        self.ret_taken = self.ret_taken.max(self.ret_reg + 1);
        self.ret_regs[self.ret_reg]
    }

    /// The way that begins with `on` leaves some tries and then goes on. If it returns a value,
    /// and one of those tries has a finally that isn't written out, that runs in between and
    /// its registers are another place's: so the value waits.
    fn value_waits(&mut self, on: &'m [Instr]) -> Result<(), Error> {
        let mut runs_one = false;
        for i in on {
            match &i.kind {
                Kind::LeaveTry { run: Some(_), .. } => {}
                Kind::LeaveTry { of, run: None } => {
                    runs_one |= self.open.iter().any(|open| match open {
                        OpenCx::Try {
                            id,
                            in_finally: false,
                            has_a_finally,
                            ..
                        } => id == of && *has_a_finally,
                        _ => false,
                    });
                }
                Kind::Ret(v) if runs_one => {
                    self.span = i.span;
                    let (x, r) = (self.val(*v)?, self.ret_reg());
                    self.abc(Op::MOV, r, x, 0)?;
                    self.waits = Some(r);
                    return Ok(());
                }
                _ => return Ok(()),
            }
        }
        Ok(())
    }

    /// The run leaves the `try` `of` here ([`Kind::LeaveTry`]). With `run` that closes it and
    /// nothing else (`try.leave 1`), and the copy of its finally stands behind that: outside
    /// of the `try` and of every loop in it.
    fn leave_try(&mut self, i: &'m Instr, of: TryId, run: Option<&'m Block>) -> Result<(), Error> {
        let is_it = |open: &OpenCx| matches!(open, OpenCx::Try { id, .. } if *id == of);
        let Some(k) = self.open.iter().rposition(is_it) else {
            return Err(Error::Internal(format!("t{} is left, and not open", of.0)));
        };
        let OpenCx::Try {
            in_finally, loops, ..
        } = self.open[k]
        else {
            return Err(Error::Internal("a burn is no try".into()));
        };
        self.span = i.span;
        let closes = u32::from(in_finally || run.is_some());
        self.abc(Op::TRY_LEAVE, closes, 0, 0)?;
        if let Some(run) = run {
            let open = self.open.split_off(k);
            let inside = self.loops.split_off(loops);
            // The constants that lie in registers are the outermost loop's. If the way leaves
            // that one too, the copy has none of them, and a loop in it may have some of its own.
            let held = match loops {
                0 => std::mem::take(&mut self.hoisted),
                _ => Vec::new(),
            };
            // In a copy that runs while a value waits, a `snuff` has another place.
            let (waits, around) = (self.waits.take(), self.ret_reg);
            self.ret_reg += usize::from(waits.is_some());
            self.block(run)?;
            (self.waits, self.ret_reg) = (waits, around);
            if loops == 0 {
                self.hoisted = held;
            }
            self.loops.extend(inside);
            self.open.extend(open);
        }
        if let Some(OpenCx::Try { is_left, .. }) = self.open.get_mut(k) {
            *is_left = true;
        }
        Ok(())
    }

    /// The body or the catch of the innermost `try` comes to its end, and leaves it there if
    /// what stands last hasn't.
    fn leave_at_the_end(&mut self, i: &Instr) -> Result<(), Error> {
        if let Some(OpenCx::Try { is_left: true, .. }) = self.open.last() {
            self.is_over();
            return Ok(());
        }
        self.span = i.span;
        self.abc(Op::TRY_LEAVE, 0, 0, 0)
    }

    /// The way that left some tries has gone: what stands behind it is in all of them.
    fn is_over(&mut self) {
        for open in &mut self.open {
            if let OpenCx::Try { is_left, .. } = open {
                *is_left = false;
            }
        }
    }

    /// `try`/`ashtray`/`finally` as `docs/BYTECODE.md` lays it out:
    /// `try.enter H`; the body, which is the handler's range and ends with
    /// its `try.leave 0`; a jump past the rest; the catch, ending with
    /// `try.leave 0` (and a jump past the finally); the finally, ending
    /// with `try.leave 0`. The catch and the finally lie outside the range.
    /// The binding's register is the catch slot's, taken before the body;
    /// a shared binding takes its cell at the catch's first pc.
    fn try_stmt(
        &mut self,
        i: &'m Instr,
        id: TryId,
        body: &'m Block,
        catch: Option<&'m (Option<VarId>, Block)>,
        finally: Option<&'m Block>,
    ) -> Result<(), Error> {
        if catch.is_none() && finally.is_none() {
            // Nothing to catch or run after: the body as it is.
            return self.block(body);
        }
        let binding = catch.and_then(|c| c.0);
        let catch_reg = match binding {
            Some(v) => self.var(v)?,
            None => RESERVED_U32,
        };
        let h = self.handlers.len();
        self.handlers.push(HandlerEntry {
            pc_start: 0,
            pc_end: 0,
            handler_pc: 0,
            catch_reg,
            finally_pc: RESERVED_U32,
        });
        self.span = i.span;
        self.abx(Op::TRY_ENTER, 0, h as u32)?;
        let pc_start = self.code.len() as u32;
        let end = self.label();
        self.open.push(OpenCx::Try {
            id,
            in_finally: false,
            is_left: false,
            has_a_finally: finally.is_some(),
            loops: self.loops.len(),
        });
        let taken_before = std::mem::replace(&mut self.ret_taken, self.ret_reg);
        self.block(body)?;
        let open = !ends(body);
        if open {
            self.leave_at_the_end(i)?;
        }
        let pc_end = self.code.len() as u32;
        if open {
            self.jump(Op::JMP, 0, end)?;
        }
        let mut handler_pc = None;
        if let Some((_, cb)) = catch {
            handler_pc = Some(self.code.len() as u32);
            if binding.is_some_and(|v| self.celled(v)) {
                self.span = i.span;
                self.abc(Op::CELLNEW, catch_reg, 0, 0)?;
            }
            self.block(cb)?;
            if !ends(cb) {
                self.leave_at_the_end(i)?;
                if finally.is_some() {
                    self.jump(Op::JMP, 0, end)?;
                }
            }
        }
        let mut finally_pc = RESERVED_U32;
        if let Some(fb) = finally {
            finally_pc = self.code.len() as u32;
            if let Some(OpenCx::Try { in_finally, .. }) = self.open.last_mut() {
                *in_finally = true;
            }
            let around = std::mem::replace(&mut self.ret_reg, self.ret_taken);
            self.block(fb)?;
            self.ret_reg = around;
            if !ends(fb) {
                self.span = i.span;
                self.abc(Op::TRY_LEAVE, 0, 0, 0)?;
            }
        }
        self.ret_taken = self.ret_taken.max(taken_before);
        self.open.pop();
        self.place(end);
        self.handlers[h] = HandlerEntry {
            pc_start,
            pc_end,
            handler_pc: handler_pc.unwrap_or(finally_pc),
            catch_reg,
            finally_pc,
        };
        Ok(())
    }

    /// A call's window: the callee (when there is one) and the arguments
    /// moved into consecutive registers, but for those made in their place
    /// already (`direct`); `callb` leaves the first one for its result.
    fn window(
        &mut self,
        call: ir::InstrId,
        callee: Option<u32>,
        args: &[ValueId],
    ) -> Result<u32, Error> {
        // Every argument has its register before a window is taken; a
        // value keeps its register while the window is filled.
        for a in args {
            self.val(*a)?;
        }
        let n = args.len() as u32;
        let w = match waiting(&mut self.windows, call) {
            // A window taken before its arguments were made: a value made
            // since may sit above it and outlive the call. Then the call
            // takes a window at the top, and its arguments are moved there
            // (the registers of the first are free once they are).
            Some(w) if self.makes_frame(call) && self.held_above(call, w + n) => {
                let top = self.alloc_top(n + 1);
                if let Some(c) = callee {
                    self.abc(Op::MOV, top, c, 0)?;
                }
                for (k, a) in args.iter().enumerate() {
                    let r = self.val(*a)?;
                    self.abc(Op::MOV, top + 1 + k as u32, r, 0)?;
                }
                for r in w..=w + n {
                    self.free(r);
                }
                return Ok(top);
            }
            Some(w) => w,
            None if self.makes_frame(call) => self.alloc_top(n + 1),
            None => self.alloc_window(n + 1),
        };
        // A callee or receiver made in its place needs no move.
        if let Some(c) = callee.filter(|c| *c != w) {
            self.abc(Op::MOV, w, c, 0)?;
        }
        for (k, a) in args.iter().enumerate() {
            let (r, at) = (self.val(*a)?, w + 1 + k as u32);
            // An argument made in its place needs no move.
            if r != at {
                self.abc(Op::MOV, at, r, 0)?;
            }
        }
        Ok(w)
    }

    /// Whether a register above `last` holds a value that outlives `call`:
    /// one in use that is not freed when the call is done.
    fn held_above(&self, call: ir::InstrId, last: u32) -> bool {
        let mut dying = RegSet::default();
        if let Some(place) = self.place_of(call) {
            for pos in [place.start, place.end] {
                let mut next = self.deaths.first_at(pos);
                while let Some(v) = next {
                    next = self.deaths.after(v);
                    if let Home::Own(r) = self.homes.get(v.0) {
                        dying.insert(r);
                    }
                }
            }
        }
        (last + 1..self.frame).any(|r| !self.free_regs.contains(r) && !dying.contains(r))
    }

    /// The call's result is `R(w)`; the argument registers are free.
    fn call_result(&mut self, i: &Instr, w: u32, n: usize) {
        for k in 0..n {
            self.free(w + 1 + k as u32);
        }
        match i.result {
            Some(v) => self.settle(v, Home::Own(w)),
            None => self.free(w),
        }
    }
}

/// What waits in `table` for the instruction `id`, taken out. Most tables
/// of this kind are empty for a whole function.
#[inline]
fn waiting<T>(table: &mut HashMap<ir::InstrId, T>, id: ir::InstrId) -> Option<T> {
    if table.is_empty() {
        return None;
    }
    table.remove(&id)
}

/// A binary operator's form with its operands in registers, and whether a
/// `not` follows it. None for a range, and for what does not always read
/// its right operand.
fn r_op(op: BinOp) -> Option<(Op, bool)> {
    Some(match op {
        BinOp::Add => (Op::ADD, false),
        BinOp::Sub => (Op::SUB, false),
        BinOp::Mul => (Op::MUL, false),
        BinOp::Div => (Op::DIV, false),
        BinOp::Rem => (Op::MOD, false),
        BinOp::Eq => (Op::EQ, false),
        BinOp::Ne => (Op::EQ, true),
        BinOp::Lt => (Op::LT, false),
        BinOp::Le => (Op::LE, false),
        BinOp::Gt => (Op::LE, true),
        BinOp::Ge => (Op::LT, true),
        BinOp::Range | BinOp::And | BinOp::Or | BinOp::Coalesce => return None,
    })
}

fn not_plain(op: BinOp) -> Error {
    Error::Internal(format!("`{}` as a plain binary operator", op.symbol()))
}

/// A binary operator's form with a constant right operand, and whether a
/// `not` follows it.
fn k_op(op: BinOp) -> Option<(Op, bool)> {
    Some(match op {
        BinOp::Add => (Op::ADDK, false),
        BinOp::Sub => (Op::SUBK, false),
        BinOp::Mul => (Op::MULK, false),
        BinOp::Div => (Op::DIVK, false),
        BinOp::Rem => (Op::MODK, false),
        BinOp::Eq => (Op::EQK, false),
        BinOp::Ne => (Op::EQK, true),
        BinOp::Lt => (Op::LTK, false),
        BinOp::Le => (Op::LEK, false),
        BinOp::Gt => (Op::LEK, true),
        BinOp::Ge => (Op::LTK, true),
        _ => return None,
    })
}

/// Does `i` write the slot `v`: anywhere in it (`deep`), or before it has
/// read its operands (the last reader of a slot read with no copy reads
/// first: a store writes after, an `if`, a value block or a loop's body
/// runs after; only a burn makes its state map before its label is read).
fn writes(i: &Instr, v: VarId, deep: bool) -> bool {
    if !deep {
        return matches!(&i.kind, Kind::Burn(b) if b.state == Some(v));
    }
    let mut hit = false;
    walk_one(i, &mut |x| {
        hit |= match &x.kind {
            Kind::Decl(w, _) | Kind::Store(w, _) => *w == v,
            Kind::MakeChain { name, .. } => *name == v,
            Kind::ForEach { var, .. } => *var == v,
            Kind::Try { catch, .. } => catch.as_ref().is_some_and(|c| c.0 == Some(v)),
            Kind::Burn(b) => b.state == Some(v),
            _ => false,
        };
    });
    hit
}

/// Does a block end in a terminator (nothing falls out of it)?
fn ends(b: &Block) -> bool {
    b.instrs.last().is_some_and(|i| i.kind.is_terminator())
}

/// No run falls off the end of `b`: it ends in a terminator, or in a burn
/// whose own body does (that burn's way out is the block's).
fn diverges(b: &Block) -> bool {
    match b.instrs.last().map(|i| &i.kind) {
        Some(Kind::Burn(n)) => diverges(&n.body),
        Some(k) => k.is_terminator(),
        None => false,
    }
}

/// A loop's (start, end) positions.
type LoopRange = (u32, u32);

/// A value that is shown: the `exhale` or interpolation it is a part of, and which of
/// that one's values it is. The value alone doesn't say it. `exhale b, b.pop(), b, n` shows
/// `b` twice, as it is before the call and as it is after.
type Shown = (ir::InstrId, usize);

/// No use of a value was met.
const NO_USE: u32 = u32::MAX;

/// Every instruction, nested blocks included, in lowering order.
fn walk<'a>(b: &'a Block, f: &mut dyn FnMut(&'a Instr)) {
    for i in &b.instrs {
        walk_one(i, f);
    }
}

/// An instruction and every one nested in it.
fn walk_one<'a>(i: &'a Instr, f: &mut dyn FnMut(&'a Instr)) {
    f(i);
    for nested in i.kind.blocks() {
        walk(nested, f);
    }
}
