// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! The bytecode VM's core (stage B, otmof-ops/cig-compile#31).
//!
//! The VM runs a module of the register bytecode `crates/cig-bytecode`
//! defines (`docs/BYTECODE.md` is the contract). It takes only a
//! [`Verified`] module, which only the verifier makes, and it runs every
//! operator, builtin, step and error through the interpreter's own code:
//!
//! - the operators are [`crate::interp::ops`], which the tree-walker calls
//!   too;
//! - a builtin is called through [`Interp::call_builtin`], the same entry
//!   as a call in the tree-walker;
//! - the step budget is [`Interp::tick`], its counter and its E515;
//! - the call depth is [`Interp::enter_call`], its limit and its E506;
//! - `exhale` builds its line with [`exhale_part`] and writes it with
//!   [`Interp::write_exhaled`]; field, index and method access are the
//!   interpreter's [`Interp::member`], [`Interp::index`],
//!   [`Interp::call_method`], [`set_field`] and [`set_index`]; a loop over
//!   data iterates what [`Interp::iterate`] gives.
//!
//! A compiled function is a [`Value::Func`] like any other: the VM calls an
//! interpreted one through the interpreter, and the interpreter (a builtin's
//! callback, the tree-walker) calls a compiled one through [`call_compiled`].
//!
//! A [`Program`] holds each function decoded once into a per-pc table
//! (the table the verifier's rules read, through the crate's one decoder),
//! with its constants made into values and its line rows made into
//! positions. [`load`] does that for every function of a parsed module;
//! [`open`], a compiled program's start, does it for the top level and
//! leaves every other function to its first entry (`Program::ready`), so
//! that no function runs before the verifier accepted it and no function
//! a run does not enter is read. Loading also checks what the verifier
//! cannot know: every `callb` index against the builtin catalogue, every
//! `loadg` name against the prelude and every `burn.op` kind against the
//! burn-op catalogue, each refused with E1050.
//!
//! Captured variables live in cells. A register can carry a cell (after
//! `cellnew`): every read of that register reads the cell and every write
//! writes it, so the function and the closures that captured the register
//! share one variable. Every upvalue is a cell: capturing a register that
//! carries one shares it, capturing a plain register gives the closure a
//! cell of its own holding a copy, and capturing an upvalue shares that.
//!
//! An error raised anywhere (an instruction, a builtin, a callee, a
//! callback) is offered to the tries open in the frame that raised it, then
//! in each caller at the pc of its call, innermost first, by the
//! tree-walker's rule: a catch takes any error unless `exit()` was asked
//! for, a finally runs on every way out, and a finally's own error, `break`,
//! `continue` or `snuff` replaces what was pending. The error keeps the
//! position it was raised at, as the tree-walker's does: there is no other
//! frame list to print. `throw` is the interpreter's `cough`, and `loadg`
//! reads a builtin, a module or `args` from the interpreter's own prelude.
//!
//! A burn opens and closes through the interpreter's one burn entry
//! ([`Interp::burn_open`], [`Interp::compensate_open`],
//! [`Interp::compensate_close`], [`Interp::burn_close`],
//! [`Interp::record_compensation`]), the functions the tree-walker's
//! `burn { }` calls; a `burn.op` calls its builtin through
//! [`Interp::call_builtin`], so the kernel gets the op the builtin builds,
//! through [`Interp::effect`], as in the tree-walker. Each frame keeps the
//! burns it opened, innermost last; an error leaving a burn closes it (as
//! the tree-walker's block does on its way out) before a try outside it
//! sees the error. `pack` and `chain.make` check and build through the
//! tree-walker's [`pack_root`], [`Interp::declare_pack`], [`chain_step`]
//! and [`make_chain`].

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::panic,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing
    )
)]

use crate::diagnostics::{internal, usage, Diagnostic};
use crate::held::{is_a_number, Flat, Row};
use crate::interp::ops::{binary, fast_binary, negate, range_fits};
use crate::interp::{
    arity_mismatch, burn_label, chain_step, char_at, error_value, exhale_part, make_chain, map_key,
    normalize_index, outside_burn, pack_root, set_field, set_index, stored_at, stored_field,
    Interp,
};
use crate::shape::{self, Entries};
use crate::syntax::ast::BinOp;
use crate::syntax::span::Span;
use crate::value::{takes_items, text_of};
use crate::value::{Builtin, FnBody, Function, List, Map, Text, Value};
use cig_bytecode::opcode::{note, Fmt};
use cig_bytecode::quiet::Takes;
use cig_bytecode::{
    decode_table, verify_function, verify_upvalues, CalleeHead, Constant, DecodedInstr, FuncKind,
    Function as BcFunction, HandlerEntry, LineEntry, Op, Operand, ParseError, Quiet, Reader,
    RegionLabel, SpanBase, UpvalDesc, UpvalKind, Verified, VerifyError, LIST_MOST, RESERVED_U32,
};
use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

mod again;
pub(crate) mod asking;
pub(crate) mod feedback;
mod native;
#[cfg(test)]
pub(crate) mod tests;
pub(crate) mod trying;
mod walks;
mod ways;

pub(crate) use again::{walk, Items, Made, Makes, Walk, Windows};
pub(crate) use native::SLICE;
use native::{has_body_room, BodyEntry, Has};
pub use native::{stack_starts_here, Native, Unit, Worked};

use cig_native::frames::{Frame, Frames, Functions, BUILD, HERE, IN_PLACE, NEW, NO_UPVALUES};
use cig_native::layout::{self, field_cell, PUSH_CONSTANT, PUSH_NOWHERE, PUSH_SHARED};
use cig_native::room::Pile;
use cig_native::{
    ByKey as NativeByKey, Came as NativeCame, Compare as NativeCompare, Context as NativeCtx, Host,
    Laid as NativeLaid, LaidDown as NativeLaidDown, Lies as NativeLies,
};
use cig_native::{Item as NativeItem, Record, Stop as NativeStop};

/// `CIG_VM_STATS=1`: instructions executed and time by opcode, written to
/// the run's error stream when a script ends. Built only with the
/// `bench-stats` feature, which a release never has: without it the VM does
/// not read the variable at all.
#[cfg(feature = "bench-stats")]
mod stats {
    use super::{Interp, Op};
    use std::cell::RefCell;
    use std::time::Instant;

    struct Table {
        count: Vec<u64>,
        nanos: Vec<u128>,
    }

    thread_local! {
        static TABLE: RefCell<Option<Table>> = const { RefCell::new(None) };
    }

    fn on() -> bool {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ON.get_or_init(|| std::env::var("CIG_VM_STATS").is_ok_and(|v| v == "1"))
    }

    /// The start of one instruction, when the counter is on.
    #[inline(always)]
    pub(super) fn start(op: Op) -> Option<(u8, Instant)> {
        on().then(|| (op.as_byte(), Instant::now()))
    }

    /// The end of the instruction `start` began.
    #[inline(always)]
    pub(super) fn stop(timer: Option<(u8, Instant)>) {
        let Some((op, t0)) = timer else { return };
        let ns = t0.elapsed().as_nanos();
        TABLE.with(|t| {
            let mut t = t.borrow_mut();
            let t = t.get_or_insert_with(|| Table {
                count: vec![0; 256],
                nanos: vec![0; 256],
            });
            if let (Some(c), Some(n)) = (t.count.get_mut(op as usize), t.nanos.get_mut(op as usize))
            {
                *c += 1;
                *n += ns;
            }
        });
    }

    /// Write the table to the run's error stream and start a new one.
    pub(super) fn report(interp: &mut Interp) {
        use std::io::Write as _;
        let Some(t) = TABLE.with(|t| t.borrow_mut().take()) else {
            return;
        };
        let total: u64 = t.count.iter().sum();
        let mut rows: Vec<(u8, u64, u128)> = (0..=255u8)
            .filter_map(|b| {
                let c = t.count.get(b as usize).copied().unwrap_or(0);
                (c > 0).then(|| (b, c, t.nanos.get(b as usize).copied().unwrap_or(0)))
            })
            .collect();
        rows.sort_by_key(|r| std::cmp::Reverse(r.2));
        let mut out = format!("vm stats: {total} instructions\n");
        out.push_str("  opcode       executed        share   total ms   ns/op\n");
        for (b, c, ns) in rows {
            let name = Op::from_byte(b).map_or("?", Op::mnemonic);
            out.push_str(&format!(
                "  {name:<10} {c:>12} {:>11.1}% {:>10.2} {:>7.1}\n",
                c as f64 * 100.0 / total.max(1) as f64,
                ns as f64 / 1e6,
                ns as f64 / c as f64
            ));
        }
        let _ = interp.err.write_all(out.as_bytes());
    }
}

/// The burn-op kinds a `burn.op` may name, by index. The VM refuses a
/// module whose `burn.op` names a kind past the end, or a callee that is
/// not a builtin of that kind ([`burn_op_kind`]), with E1050. Kinds are
/// only ever appended.
pub const BURN_OP_KINDS: [&str; 11] = [
    "write",
    "append",
    "delete",
    "move",
    "copy",
    "mkdir",
    "proc",
    "env_set",
    "env_unset",
    "layer_apply",
    "layer_discard",
];

/// The kind (an index into [`BURN_OP_KINDS`]) of the builtin `callee`
/// when it changes the world, the kind a `burn.op` calling it carries.
/// Every builtin whose effect needs a burn has one.
pub fn burn_op_kind(callee: &str) -> Option<usize> {
    let kind = match callee {
        "fs.write_text" | "json.save" | "csv.write" => "write",
        "fs.append_text" => "append",
        "fs.rm" => "delete",
        "fs.mv" => "move",
        "fs.cp" => "copy",
        "fs.mkdir" => "mkdir",
        "proc.run" | "proc.text" | "proc.lines" | "proc.json" | "proc.csv" | "proc.kv"
        | "proc.pipe" | "proc.shell" => "proc",
        "env.set" => "env_set",
        "env.unset" => "env_unset",
        "proc.apply_layer" => "layer_apply",
        "proc.discard_layer" => "layer_discard",
        _ => return None,
    };
    BURN_OP_KINDS.iter().position(|k| *k == kind)
}

/// The instructions this VM does not run yet. Empty: every instruction of
/// format version 1 runs. An opcode a later format adds stops with an
/// internal error that names it until the VM runs it, and goes here.
pub const NOT_BUILT: [Op; 0] = [];

const RECOMPILE_HINT: &str =
    "compile it again (cigcompile build), or fetch it again from where it came from";

/// A loaded module. Each function is verified and decoded once, the first
/// time a run enters it (`Program::ready`, from the four places a
/// function is entered), or every one at once by [`load`].
pub struct Program {
    /// The module's functions in the verifier's pre-order: 0 is the top
    /// level, so `fn<i>` in an error names `funcs[i]`. A slot is filled
    /// when its function has been verified and loaded.
    funcs: Funcs,
    /// Every function's name, kind, arity and upvalues: what `closure`
    /// reads of the function it makes, which it does not enter, and what
    /// a `callf` is verified against in the function it names, whose body
    /// may not be read yet.
    heads: Vec<Head>,
    /// The module a function is read from at its first entry; `None` when
    /// [`load`] filled every slot.
    reader: Option<Reader>,
    /// What a function's operands may name beyond what the verifier
    /// checks, looked up by name.
    known: Known,
    /// The builtin behind `pow`/`powk`: `math.pow`, the language's only
    /// power operation.
    pow: Option<&'static Builtin>,
    /// The module's integrity hash, when it was opened from its bytes
    /// ([`open`]): what native code compiled from it names.
    hash: Option<[u8; 32]>,
    /// A stage `c` program's native code, or a warmed script's, loaded
    /// the first time a call could use it: `Some(None)` once it is
    /// known there is none this run can use. A script's is its entry's
    /// tables, with each body's code loaded at its function's first
    /// frame and the typed entries' code at the first call that could
    /// use one ([`Native::lazy`]).
    native: OnceCell<Option<Native>>,
    /// Where that code lies, until it is loaded.
    native_source: std::cell::Cell<Option<crate::native::Source>>,
    /// The builds of native code it was given while it ran, in the order
    /// they came: the last is the one in use ([`Program::take_build`]). None
    /// is let go of before the program is, since a frame may be in its code.
    came: OnceCell<Box<[OnceCell<Native>; asking::MOST_BUILDS]>>,
    /// How many came.
    builds: std::cell::Cell<usize>,
    /// How often all of the native code was off for a while ([`Program::all_run_native`]).
    offs: std::cell::Cell<usize>,
    /// The native code has a body for some function: the VM looks for
    /// one when a frame comes on top. `false` keeps a program without
    /// bodies from loading its section before a call needs it.
    has_bodies: std::cell::Cell<bool>,
    /// The native code that was offered is an entry of the native
    /// cache: the run's own machine is [`Late`] for an entry with a
    /// body and [`LatePlain`] for one with none.
    late: std::cell::Cell<bool>,
    /// The steps a body is given at a time that can be left at any of them, in
    /// each build the run has ([`Program::in_slices`]).
    slice: std::cell::Cell<u32>,
    /// Where the fields of maps of several shapes lie, for every site of the
    /// program's functions.
    ways: Rc<ways::Ways>,
    /// Where the thread's texts of one character lie, for machine code
    /// ([`crate::value::letters`]): null until a body of the program has asked for
    /// one. Kept here because every entry into a body says it.
    letters: std::cell::Cell<*const u64>,
    /// What machine code finds of each function: where its site cells are, how
    /// many arguments it takes, and where its body is, for a body that calls it
    /// by itself.
    functions: Functions,
}

/// The loaded functions, by pre-order index.
struct Funcs(Vec<OnceCell<Proto>>);

impl Funcs {
    /// Function `i`, if it has been verified and loaded. A frame only ever
    /// runs a function `Program::ready` loaded.
    fn get(&self, i: usize) -> Option<&Proto> {
        self.0.get(i).and_then(OnceCell::get)
    }
}

/// What `closure` reads of a function: checked for every function when the
/// module is opened (its upvalues against its parent's counts, the one
/// verifier rule that looks across functions).
struct Head {
    /// The name a closure of it carries (`<pull name>`): `None` for a
    /// lambda or a function without a name. Made once, shared by every
    /// closure.
    label: Option<Text>,
    kind: FuncKind,
    arity: usize,
    /// What each upvalue captures from the function that makes the closure.
    upvalues: Vec<UpvalDesc>,
}

/// One function of a loaded module.
struct Proto {
    /// No register of a frame of it ever carries a cell: it has no
    /// `cellnew`, the only instruction that gives a register one. Its
    /// registers are read and written without looking at `cells`. In a
    /// function that has one, the registers that can carry a cell are
    /// the `cellnew`s' own, and every instruction that names none of them
    /// may still be run so ([`Word::table`]).
    plain: bool,
    /// The highest of those registers.
    last_cell: Option<u32>,
    /// How many loops it is in in front of each instruction, by its pc. Made when
    /// somebody asks ([`Proto::nest_at`]).
    nests: OnceCell<Box<[u32]>>,
    /// What the program's native code has for this function: an entry,
    /// a body, both or neither, and both while the program has native
    /// code it has not loaded ([`Has::UNKNOWN`]). Kept as the code is
    /// loaded ([`Program::stamp`]), so a call and a frame switch read
    /// it here and ask the native code only about a function it has
    /// something for.
    native: std::cell::Cell<Has>,
    /// Per pc, the field cache of a `getfield` or `setfield` there: the
    /// position its key last had, believed in a map that has no shape. At a `callm`,
    /// the method cache: the receiver's type and the builtin method it
    /// resolved to ([`crate::stdlib::method_slot`]; 0 before the first
    /// call). At an `iterprep`: whether its loop walks the list itself
    /// ([`walks`]).
    hints: Vec<std::cell::Cell<u32>>,
    /// How often the calls that builtins make of it weren't the fast loop's alone
    /// ([`again::STRAYS`]).
    strays: std::cell::Cell<u32>,
    /// It counts no step, as a function of one expression: the run's count of steps says
    /// nothing of how often it is called.
    uncounted: bool,
    /// Where it is so: how often builtins had the bytecode run it, and how many of these calls
    /// there were since its last sample ([`feedback::sample_of_calls`]).
    called_back: std::cell::Cell<u32>,
    since_sampled: std::cell::Cell<u32>,
    /// By pc: how often the bytecode made the call there and went into machine code for it.
    /// Made where the first one does ([`Proto::goes_into_code`]).
    into_code: OnceCell<Box<[std::cell::Cell<u32>]>>,
    /// Per pc, what a `getfield` or `setfield` there last found of a map
    /// that has a shape: the shape, how far the field's value lies from
    /// the map's first, and the field's place ([`learn`], [`shaped`]).
    /// True of every map of that shape for the whole run, so it is never
    /// taken back; zero (no shape) until then. Native code reads these
    /// cells where they lie, as `cig_native::layout` places what is in
    /// them.
    sites: Vec<std::cell::Cell<u64>>,
    /// What the sites of every function of the program held before.
    ways: Rc<ways::Ways>,
    /// What a recording saw at each pc (decision 0003, section 5): made when a
    /// recording first reaches the function, and never written into the bytecode.
    record: OnceCell<feedback::Record>,
    reg_count: usize,
    arity: usize,
    /// The first `ret` there is: its pc, and the register it gives back. A body that
    /// was called on a frame of the VM's comes back with the result, and the VM
    /// returns with it there.
    ret: Option<(u32, u32)>,
    /// The decoded instruction at each first-word pc; `None` at the second
    /// word of a `WIDE` pair, which nothing may jump to. A `callf`'s `c`
    /// is the index of the function it calls in [`Program::funcs`], not
    /// its `K` ([`build`]).
    code: Vec<Option<DecodedInstr>>,
    /// Each one-word instruction's word, by pc: what the fast loop
    /// reads ([`Word`]).
    words: Vec<Word>,
    /// The same words with two `steps` in a row counted in one
    /// ([`Word::paired`]): what the fast loop of a function without a
    /// body reads. A loop's first statement makes such a pair at every
    /// turn.
    paired: Vec<Word>,
    /// The source position of each pc, from the line table.
    spans: Spans,
    consts: Vec<Value>,
    /// The function's operand lists, as the module has them: what a list
    /// form (`callm.l`, `callb.l`, `interp.l`, `listof`, `mapof`) reads,
    /// each operand a register of the frame or an entry of `consts`. Made
    /// once here, so a run decodes no operand.
    lists: Vec<Box<[Operand]>>,
    /// Indices into [`Program::funcs`] of this function's children.
    children: Vec<usize>,
    /// The function's try/catch/finally regions, as the module has them.
    handlers: Vec<HandlerEntry>,
    /// Which of them takes an error, by the pc it was raised at: of a function whose
    /// tries need no record ([`Machine::tries`]). Its `try.enter`s and `try.leave`s do
    /// nothing, and the fast loop hardly reads them ([`Word::leave_out_tries`]): but for
    /// the `try.leave`s that end a `finally` in which an error waits.
    quiet: Option<Quiet>,
    /// A bare `burn.op` is allowed anywhere in it (the caller's burn).
    requires_burn: bool,
    /// The burn regions: unlit or not, and the label.
    regions: Vec<Region>,
    /// For each constant a `burn.op` names as its callee, the builtin.
    effects: Vec<Option<&'static Builtin>>,
}

impl Proto {
    /// Machine code can make the calls of it by itself, where it has a body: a
    /// frame of it is its registers alone, so nothing has to be made for one and
    /// nothing ended with it. It has no cell and no burn, and no try that the VM
    /// keeps a record of ([`Proto::quiet`]). And nobody asks whether there is room for its
    /// registers, so it has no more than one call may take. (Where it has a typed entry that a
    /// call fits, whoever knows of it calls that.)
    fn can_be_called(&self) -> bool {
        let has_records = !self.handlers.is_empty() && self.quiet.is_none();
        let is_small = self.reg_count < layout::REGISTERS as usize;
        self.plain && !has_records && self.regions.is_empty() && !self.requires_burn && is_small
    }

    /// Whether its call `d` ends a cell of its own: one that a register has from the
    /// call's first argument on ([`Machine::hand_over`]). A call in place ends none.
    fn ends_a_cell(&self, d: &DecodedInstr) -> bool {
        self.last_cell.is_some_and(|last| last > d.a)
    }

    /// How many variables a closure of it, function `func`, captures.
    #[cfg(test)]
    fn upvalues(&self, program: &Program, func: usize) -> usize {
        program
            .heads
            .get(func)
            .map_or(0, |head| head.upvalues.len())
    }

    /// The bytecode makes the call at `pc`, of a function that has machine code: some 850
    /// instructions for a body and 220 for a typed entry, where machine code makes the same
    /// call in thirty. The profile keeps how often ([`feedback::into_code`]), so that the
    /// caller is machine code in the next build. A run without samples keeps no profile, and
    /// doesn't come here: a compiled program's.
    fn goes_into_code(&self, pc: u32) {
        let made = || self.code.iter().map(|_| std::cell::Cell::new(0));
        let all = self.into_code.get_or_init(|| made().collect());
        if let Some(times) = all.get(pc as usize) {
            times.set(times.get().saturating_add(1));
        }
    }

    /// How many loops the function is in when it comes to the instruction at `pc`: what the
    /// last `steps` said that a run came by. Machine code says nothing of it.
    #[inline]
    fn nest_at(&self, pc: usize) -> u32 {
        let all = self.nests.get_or_init(|| self.count_loops());
        all.get(pc).copied().unwrap_or(0)
    }

    /// It is in a loop somewhere.
    fn has_a_loop(&self) -> bool {
        let all = self.nests.get_or_init(|| self.count_loops());
        all.iter().any(|nest| *nest != 0)
    }

    #[cold]
    #[inline(never)]
    fn count_loops(&self) -> Box<[u32]> {
        self.count_loops_or(|_| {})
    }

    /// That for each instruction, by the ways that lead there. The code doesn't go by its
    /// place: a `finally` that is written out stands in the loops that a way leaves, and isn't
    /// in them. A `catch` has what its `try` has.
    ///
    /// Every way to one says the same in what the lowering writes. A module written by hand may
    /// have two that `differ` at an instruction, and that has what one of them says.
    fn count_loops_or(&self, mut differ: impl FnMut(usize)) -> Box<[u32]> {
        const UNSEEN: u32 = u32::MAX;
        let mut all = vec![UNSEEN; self.code.len()];
        let mut open = vec![(0, 0)];
        while let Some((mut pc, mut nest)) = open.pop() {
            // Straight on, to where that ends or somebody has been.
            while let (Some(Some(d)), Some(seen)) = (self.code.get(pc), all.get_mut(pc)) {
                if *seen != UNSEEN {
                    if *seen != nest {
                        differ(pc);
                    }
                    break;
                }
                *seen = nest;
                if d.op == Op::STEPS {
                    // No loop nests as deep as the number that stands for none.
                    nest = d.a.min(UNSEEN - 1);
                }
                open.extend(jump_target(d).map(|to| (to, nest)));
                if d.op == Op::TRY_ENTER {
                    let handler = self.handlers.get(d.b_u as usize);
                    let its = handler.map(|h| [h.handler_pc, h.finally_pc]);
                    let its = its.into_iter().flatten().filter(|pc| *pc != RESERVED_U32);
                    open.extend(its.map(|pc| (pc as usize, nest)));
                }
                if matches!(
                    d.op,
                    Op::JMP | Op::LOOP | Op::RET | Op::THROW | Op::TAILCALL
                ) {
                    break;
                }
                pc += d.width as usize;
            }
        }
        for nest in all.iter_mut().filter(|nest| **nest == UNSEEN) {
            *nest = 0;
        }
        all.into_boxed_slice()
    }

    /// A frame of it holds its registers and nothing beside them: no cell, no
    /// record of a try and no burn. (In how many loops it is the place in its code
    /// says: [`Proto::nest_at`].) A body may have a call of it in place
    /// ([`cig_native::Placed`]). An error in there is offered to its own tries first,
    /// once its frame is made.
    fn is_bare(&self) -> bool {
        self.plain && (self.handlers.is_empty() || self.quiet.is_some()) && self.regions.is_empty()
    }

    /// The function's instructions as a fast loop reads them.
    #[inline(always)]
    fn lines(&self) -> Lines<'_> {
        Lines {
            words: &self.words,
            code: &self.code,
        }
    }

    /// The function's instructions as the fast loop of a function
    /// without a body reads them: [`Proto::lines`] with each pair of
    /// `steps` counted at its first. A loop that stops between two
    /// instructions it is told of (the end of a range a body's `run`
    /// names) reads [`Proto::lines`], where every instruction is one. A
    /// body's own table is made of these, with the pairs a resume point
    /// stands in taken apart ([`native::BodyEntry`]).
    #[inline(always)]
    fn paired_lines(&self) -> Lines<'_> {
        Lines {
            words: &self.paired,
            code: &self.code,
        }
    }

    /// The function's record, made now if no recording reached it before.
    fn record(&self) -> &feedback::Record {
        self.record
            .get_or_init(|| feedback::Record::new(self.code.len()))
    }

    /// The function's record, when a recording reached it.
    fn recorded(&self) -> Option<&feedback::Record> {
        self.record.get()
    }
}

/// A function's source positions: one span per line row (the function's
/// first token before them), and for each pc the row it falls under. A
/// span is built once per row, not once per instruction word.
struct Spans {
    rows: Vec<Span>,
    at: Vec<u32>,
}

impl Spans {
    /// The source position of every pc: its own line row, else the
    /// nearest row before it, else the function's first token. The rows
    /// are strictly ascending (verified).
    fn new(base: &SpanBase, lines: &[LineEntry], n: usize) -> Spans {
        let mut rows = Vec::with_capacity(lines.len() + 1);
        rows.push(Span::new(
            base.byte_offset as usize,
            base.byte_offset as usize,
            base.line,
            base.col,
        ));
        rows.extend(lines.iter().map(|row| row_span(base, row)));
        let mut at = Vec::with_capacity(n);
        let mut next = lines.iter().map(|row| row.pc as usize).peekable();
        let mut current = 0u32;
        for pc in 0..n {
            while next.next_if(|&p| p <= pc).is_some() {
                current += 1;
            }
            at.push(current);
        }
        Spans { rows, at }
    }

    /// The position of `pc`; `None` past the function.
    fn get(&self, pc: usize) -> Option<&Span> {
        self.at.get(pc).and_then(|&r| self.rows.get(r as usize))
    }

    /// The position of the function's first instruction.
    fn first(&self) -> Option<&Span> {
        self.get(0)
    }
}

/// One burn region of a function.
struct Region {
    unlit: bool,
    label: Label,
}

/// Where a burn region's label comes from.
enum Label {
    None,
    /// A string constant, read at load.
    Text(String),
    /// A register, read when `burn.enter` runs.
    Reg(u32),
}

/// An error on its way through the VM: boxed, so every handler's result
/// stays a word or two wide and the dispatch loop moves no 150-byte
/// [`Diagnostic`] through each instruction's return. It is unboxed where
/// it leaves the VM.
type Fault = Box<Diagnostic>;

/// A variable a closure shares with the function that made it.
pub(crate) type Cell = Rc<Shared>;

/// `cells` go from their registers, and closures hold some of them still.
#[cold]
#[inline(never)]
fn shared_cells_end(cells: &mut [Option<Cell>]) {
    crate::holds::cells_end(cells);
    cells.fill(None);
}

/// The inside of a [`Cell`]. It is borrowed as the `RefCell` it holds
/// (it derefs to it); what it adds is its drop: the value can be a
/// closure that holds a cell, and a chain of those is dropped no deeper
/// on the stack however long it is ([`crate::drops`]).
pub(crate) struct Shared(RefCell<Value>, crate::drops::Leave);

/// A new cell that holds `v`.
#[inline]
fn cell(v: Value) -> Cell {
    Rc::new(Shared(RefCell::new(v), crate::drops::Leave::new()))
}

impl std::ops::Deref for Shared {
    type Target = RefCell<Value>;

    #[inline(always)]
    fn deref(&self) -> &RefCell<Value> {
        &self.0
    }
}

impl Drop for Shared {
    #[inline(always)]
    fn drop(&mut self) {
        if !crate::drops::enter() {
            crate::drops::later(Box::new(self.0.replace(Value::Null)));
        }
    }
}

/// What a closure has of a variable it captured.
#[derive(Clone)]
pub(crate) enum Capture {
    /// What the variable held when the closure was made. Its register had
    /// no cell, so nobody writes the variable after that: there is nothing
    /// to share.
    Value(Value),
    /// The variable itself, which the function that declares it and every
    /// closure that took it read and write.
    Cell(Cell),
}

impl Capture {
    /// What the variable holds. `None` while its cell is being written.
    #[inline(always)]
    fn read(&self) -> Option<Value> {
        match self {
            Capture::Value(v) => Some(v.copy()),
            Capture::Cell(cell) => Some(cell.try_borrow().ok()?.copy()),
        }
    }

    /// The variable holds `v` from now on. `None`, with nothing written,
    /// while its cell is in use, and where the closure has a copy: no
    /// variable to write.
    #[inline(always)]
    fn write(&self, v: &Value) -> Option<()> {
        let Capture::Cell(cell) = self else {
            return None;
        };
        let old = std::mem::replace(&mut *cell.try_borrow_mut().ok()?, v.copy());
        if crate::holds::may_hold(v) && !crate::holds::may_hold(&old) {
            crate::holds::later(crate::holds::Thing::Cell(Rc::clone(cell)), 1);
        }
        release(old);
        Some(())
    }

    /// Where the value lies that the variable holds. It stays there for as
    /// long as the closure lives: a closure and a cell are blocks that
    /// nothing moves.
    fn at(&self) -> *const Value {
        match self {
            Capture::Value(v) => std::ptr::from_ref(v),
            Capture::Cell(cell) => cell.as_ptr().cast_const(),
        }
    }
}

/// What a closure captured, one for each upvalue of its function. A
/// closure that captured one variable, or none, is one block with it.
///
/// A value captured can be a closure that captured another: a chain of
/// those is dropped no deeper on the stack however long it is
/// ([`crate::drops`]).
#[repr(C)]
struct Captures(Held, crate::drops::Leave);

// A capture is as large as the value it may hold, and a function value is
// one block of ten words with its two counts, where it was three blocks of
// twenty-three. Native code finds in it which function it is of, and what it
// captured (`cig_native::block`): behind the counts the row, the name, which
// of the two kinds of function it is, the program, the index with the number of
// arguments, how many captures there are, and those.
#[cfg(target_pointer_width = "64")]
const _: () = {
    use std::mem::offset_of;
    assert!(size_of::<Capture>() == size_of::<Value>());
    assert!(size_of::<Captures>() == 24);
    assert!(size_of::<Function>() == 64);
    const WORD: usize = size_of::<u64>();
    const BLOCK: usize = 2 * WORD;
    assert!(BLOCK + offset_of!(Function, row) == cig_native::block::ROW);
    let compiled = BLOCK + offset_of!(Function, body) + WORD;
    let captures = compiled + offset_of!(CompiledFn, captures) + offset_of!(Captures, 0);
    assert!(captures + WORD == cig_native::block::CAPTURED);
};

/// Whether the blocks that Rust's library lays out lie as native code reads them, by the one
/// of a variable that a closure shares. It begins with the count of its holders, as native
/// code takes the block of a function, a builtin, a module and a chain to do as well: each of
/// them is a counted pointer of the library's. And of the variable: where the closure has its
/// block, and where that has the value.
pub(crate) fn captures_agree() -> bool {
    let shared = cell(Value::Int(1));
    let captured = Capture::Cell(Rc::clone(&shared));
    let counts = cig_native::block::counts(&shared);
    #[cfg(test)]
    let counts = counts && !COUNTS_ELSEWHERE.get();
    counts && cig_native::block::shares(&captured, &shared, shared.as_ptr())
}

#[cfg(test)]
thread_local! {
    /// As if this thread's library had the two counts of a counted pointer the other way round.
    pub(crate) static COUNTS_ELSEWHERE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The inside of [`Captures`].
#[derive(Default)]
#[repr(C, u64)]
enum Held {
    #[default]
    None,
    One(Capture),
    /// Two or more.
    More(Box<[Capture]>),
}

impl Captures {
    /// What `take` gives for each upvalue of `of`, in their order.
    #[inline(always)]
    fn of(of: &[UpvalDesc], mut take: impl FnMut(&UpvalDesc) -> Capture) -> Captures {
        let held = match of {
            [] => Held::None,
            [one] => Held::One(take(one)),
            more => Held::More(more.iter().map(take).collect()),
        };
        Captures(held, crate::drops::Leave::new())
    }

    #[inline(always)]
    fn all(&self) -> &[Capture] {
        match &self.0 {
            Held::None => &[],
            Held::One(one) => std::slice::from_ref(one),
            Held::More(more) => more,
        }
    }
}

impl Drop for Captures {
    #[inline(always)]
    fn drop(&mut self) {
        if !crate::drops::enter() {
            crate::drops::later_all(&mut self.0);
        }
    }
}

/// A function value of a loaded module: what `closure` makes and `call`
/// calls. It lives in a [`Value::Func`] as [`FnBody::Compiled`].
#[repr(C)]
pub struct CompiledFn {
    program: Rc<Program>,
    /// The function's place in the program.
    index: u32,
    /// How many arguments it takes. The value has no parameter names.
    arity: u16,
    /// Its place among the closures over a list or a map that were made last
    /// ([`crate::holds::is_made`]). Zero for one that captured neither by itself.
    place: std::cell::Cell<u16>,
    captures: Captures,
}

/// One that captured a list or a map by itself leaves its place among the young, and those maps
/// are told that a function that captured them is one of their other holders from now on.
impl Drop for CompiledFn {
    #[inline(always)]
    fn drop(&mut self) {
        let place = self.place.get();
        if place == 0 {
            return;
        }
        crate::holds::leaves(place);
        for captured in self.captures.all() {
            if let Capture::Value(Value::Map(map)) = captured {
                Map::captured_once_less(map);
            }
        }
    }
}

impl CompiledFn {
    /// How many arguments the function takes.
    #[inline(always)]
    pub(crate) fn arity(&self) -> usize {
        usize::from(self.arity)
    }

    #[inline(always)]
    fn index(&self) -> usize {
        self.index as usize
    }
}

/// Where the closure `f` keeps its place among the closures that were made last.
#[inline(always)]
pub(crate) fn place_of(f: &Function) -> Option<&std::cell::Cell<u16>> {
    match &f.body {
        FnBody::Compiled(cf) => Some(&cf.place),
        FnBody::Walked(_) => None,
    }
}

/// What a new function is given of a variable that it captures: the value, which it gets a copy
/// of, or the cell that it shares.
enum Caught<'a> {
    Value(&'a Value),
    Cell(&'a Cell),
}

/// A value of the program's function `child`, over what `take` gives for each variable that it
/// captures (null where that is nothing): one block, with the one variable in it that most
/// closures capture. The name is shared with the function's head.
///
/// Every function that a script makes while it runs is made here, whether the bytecode asks or
/// machine code does ([`Host::new_function`]). So each map knows of it, and so does the search.
#[inline(always)]
fn function_over<'a>(
    program: &Rc<Program>,
    child: usize,
    of: &Head,
    mut take: impl FnMut(&UpvalDesc) -> Option<Caught<'a>>,
) -> Value {
    // The block is there first, so that each part goes straight to its place in it.
    // A whole that is made on the stack is written there word by word and copied two
    // words at a time, and the processor waits for that.
    let room = crate::value::Room::new();
    // A list or a map can come to hold the closure that captured it. A
    // cell can too, and there its frame sees to it when it ends.
    let (mut may_be_held, mut values) = (false, of.upvalues.len());
    let captures = Captures::of(&of.upvalues, |u| {
        let v = match take(u) {
            Some(Caught::Cell(cell)) => return Capture::Cell(Rc::clone(cell)),
            Some(Caught::Value(v)) => v,
            None => &Value::Null,
        };
        if matches!(v, Value::Map(_) | Value::List(_)) {
            may_be_held = true;
            values += crate::holds::values_in(v);
        }
        Capture::Value(match v {
            Value::Map(map) => Value::Map(Map::captured(map)),
            v => v.copy(),
        })
    });
    // (Among the young it gets its place when it's there.)
    let place = if may_be_held {
        crate::holds::GROWN_UP
    } else {
        0
    };
    let f = Value::Func(room.with(Function {
        row: program.functions.row(child),
        name: of.label.clone(),
        body: FnBody::Compiled(CompiledFn {
            program: Rc::clone(program),
            index: child as u32,
            arity: of.arity as u16,
            place: std::cell::Cell::new(place),
            captures,
        }),
    }));
    if let (true, Value::Func(f)) = (may_be_held, &f) {
        crate::holds::is_made(f, values);
    }
    f
}

/// What the closure `f` captured.
#[inline(always)]
pub(crate) fn captures_of(f: &Function) -> &[Capture] {
    match &f.body {
        FnBody::Compiled(cf) => cf.captures.all(),
        FnBody::Walked(_) => &[],
    }
}

/// `f`, held once more for a frame that runs it, when it captured
/// something: a frame of a function that did not has no use for it.
#[inline(always)]
fn held_for_a_frame(f: &Rc<Function>, cf: &CompiledFn) -> Option<Rc<Function>> {
    match cf.captures.0 {
        Held::None => None,
        _ => Some(Rc::clone(f)),
    }
}

/// E1050 for a module the verifier refused, worded as `docs/BYTECODE.md`
/// says: `the program's bytecode does not verify: <rule> at fn<i>+<pc>`.
pub fn refusal(e: &VerifyError) -> Diagnostic {
    usage(format!("the program's bytecode does not verify: {e}"))
        .code("E1050")
        .with_hint(RECOMPILE_HINT)
}

/// E1050 for a rule the VM checks at load.
fn refused(rule: &str, func: usize, pc: u32) -> Diagnostic {
    usage(format!(
        "the program's bytecode does not verify: {rule} at fn{func}+{pc}"
    ))
    .code("E1050")
    .with_hint(RECOMPILE_HINT)
}

/// The internal error of an instruction a later package builds.
pub(crate) fn not_built(op: Op, span: Span) -> Diagnostic {
    internal(format!(
        "the VM cannot run `{op}` yet: the package that builds it has not landed (cig-compile#31)"
    ))
    .at(span)
}

/// The internal error of an instruction whose operands do not hold what
/// it works on (a lowering wrote it wrong): `appendlist` on a value that
/// is not a list, a loop window that does not hold its loop's state.
fn misuse(op: Op, what: &str, span: Span) -> Diagnostic {
    internal(format!("`{op}` {what}")).at(span)
}

/// An invariant the verifier guarantees did not hold. A verified module
/// never gets here; the VM stops with an internal error instead of
/// panicking if one ever does.
#[cold]
fn broken(what: &str, span: Span) -> Diagnostic {
    internal(format!("the VM found {what} in a verified module")).at(span)
}

/// E1050 for a module whose bytes do not read, worded as a start words it.
fn unreadable(e: &ParseError) -> Diagnostic {
    usage(format!("the program's bytecode does not read: {e}"))
        .code("E1050")
        .with_hint(RECOMPILE_HINT)
}

/// Load a verified module: decode every function once and check what the
/// verifier leaves to the VM (E1050 for an unknown builtin or burn-op
/// kind). Every function is loaded here, so the run enters none for the
/// first time.
pub fn load(v: Verified<'_>) -> Result<Rc<Program>, Diagnostic> {
    load_as(v, None)
}

/// [`load`], for a module parsed from bytes whose header carries `hash`
/// (`cig_bytecode::module_hash`, which `parse_module` checked): the
/// program can then take native code compiled from that module, as one
/// [`open`] made can.
pub fn load_hashed(v: Verified<'_>, hash: [u8; 32]) -> Result<Rc<Program>, Diagnostic> {
    load_as(v, Some(hash))
}

fn load_as(v: Verified<'_>, hash: Option<[u8; 32]>) -> Result<Rc<Program>, Diagnostic> {
    let known = Known::new();
    let ways = Rc::default();
    let mut funcs = Vec::new();
    let mut heads = Vec::new();
    flatten(&v.module().main, &mut funcs, &mut heads, &known, &ways)?;
    let program = Rc::new(Program {
        funcs: Funcs(funcs.into_iter().map(OnceCell::from).collect()),
        functions: rows_of(&heads),
        heads,
        reader: None,
        pow: known.pow(),
        known,
        hash,
        native: OnceCell::new(),
        native_source: std::cell::Cell::new(None),
        came: OnceCell::new(),
        builds: std::cell::Cell::new(0),
        offs: std::cell::Cell::new(0),
        has_bodies: std::cell::Cell::new(false),
        late: std::cell::Cell::new(false),
        slice: std::cell::Cell::new(native::WHOLE),
        ways,
        letters: std::cell::Cell::new(std::ptr::null()),
    });
    for (func, proto) in program.funcs.0.iter().enumerate() {
        if let Some(proto) = proto.get() {
            program.knows(func, proto);
        }
    }
    Ok(program)
}

/// A row for each function of a program, for native code.
fn rows_of(heads: &[Head]) -> Functions {
    let arity = |head: &Head| u32::try_from(head.arity).unwrap_or(u32::MAX);
    Functions::of(heads.iter().map(arity))
}

/// Open a module's bytes for a run (a stage `b` program's start). What is
/// checked here, before the first instruction: everything [`Reader::open`]
/// checks (the header, the BLAKE3 over every byte after it, the head, the
/// string pool, the directory's offsets and lengths, the tree and its
/// depth); every function's name, kind, flags and upvalue descriptors, and
/// the upvalues against the parent's registers and upvalues
/// ([`verify_upvalues`], the one rule that looks across functions); and the
/// top level, read, verified and loaded. Every other function is read,
/// verified and loaded by `Program::ready` the first time it is entered,
/// before its first instruction runs.
pub fn open(bytes: Vec<u8>) -> Result<Rc<Program>, Diagnostic> {
    let reader = Reader::open(bytes).map_err(|e| unreadable(&e))?;
    let n = reader.len();
    let mut heads = Vec::with_capacity(n);
    for i in 0..n as u32 {
        let h = reader.head(i).map_err(|e| unreadable(&e))?;
        let place = reader
            .place(i)
            .ok_or_else(|| broken("a function outside its directory", Span::default()))?;
        verify_upvalues(i, &h.upvalues, place.parent).map_err(|e| refusal(&e))?;
        heads.push(Head {
            label: label(&h.name, h.kind),
            kind: h.kind,
            arity: h.arity as usize,
            upvalues: h.upvalues,
        });
    }
    let known = Known::new();
    let program = Rc::new(Program {
        funcs: Funcs((0..n).map(|_| OnceCell::new()).collect()),
        functions: rows_of(&heads),
        heads,
        hash: Some(reader.hash()),
        reader: Some(reader),
        pow: known.pow(),
        known,
        native: OnceCell::new(),
        native_source: std::cell::Cell::new(None),
        came: OnceCell::new(),
        builds: std::cell::Cell::new(0),
        offs: std::cell::Cell::new(0),
        has_bodies: std::cell::Cell::new(false),
        late: std::cell::Cell::new(false),
        slice: std::cell::Cell::new(native::WHOLE),
        ways: Rc::default(),
        letters: std::cell::Cell::new(std::ptr::null()),
    });
    program.ready(0, Span::default())?;
    Ok(program)
}

impl Program {
    /// Give a module where its native code lies: a stage `c` program's
    /// section, or a script's entry of the native cache. The code is
    /// loaded the first time the run calls one of the script's
    /// functions; a run that calls none never reads it.
    ///
    /// An entry of the cache makes the run's own machine one of the two
    /// that call an entry's typed entries: [`Late`] when the entry holds
    /// a body, [`LatePlain`] when it holds none.
    ///
    /// **Who offers native code promises something:** from here on no function
    /// of the script's is called while the caller holds a borrow of a list or a
    /// map ([`Value::List`], [`Value::Map`]). The code reads and writes them
    /// without asking ([`cig_native::block`]). Rust's own guard sees such a
    /// borrow only where the runtime itself goes to the value.
    pub fn offer_native(&self, source: crate::native::Source) {
        // One read of the section's footer: a program with no body
        // loads its native code at its first call, as before, and one
        // with a body before its first frame runs. The same read says
        // which machine a script's entry runs on ([`run_function`]).
        self.has_bodies.set(source.bodies() > 0);
        self.late.set(source.is_cached());
        self.native_source.set(Some(source));
        self.stamp();
    }

    /// What the program's native code did, read when a run has ended
    /// ([`Native::worked`]): the functions whose body is held, the steps
    /// the bodies counted, the functions whose body was asked for and
    /// is not used, the typed entries' rows, and what came of the unit
    /// of an entry's. `None` with no native code loaded: none was
    /// offered, it was never asked for, or it could not be loaded. For
    /// an entry of the native cache, loaded says that the program holds
    /// the entry's tables, not that any code was mapped.
    ///
    /// Of a program that was given another build while it ran, what the last
    /// one did, with the steps all of them counted.
    pub fn native_worked(&self) -> Option<Worked> {
        let mut worked = self.held()?.worked();
        (worked.builds, worked.offs) = (self.builds.get(), self.offs.get());
        for earlier in self.earlier_builds() {
            worked.steps = worked.steps.saturating_add(earlier.worked().steps);
        }
        Some(worked)
    }

    /// The native code the program has, loaded: the last build that came,
    /// where one did. Nothing is loaded to answer.
    fn held(&self) -> Option<&Native> {
        match self.builds.get() {
            0 => self.native.get()?.as_ref(),
            _ => self.last_build(),
        }
    }

    /// The last build of native code that came while the program ran.
    #[inline]
    fn last_build(&self) -> Option<&Native> {
        let last = self.builds.get().checked_sub(1)?;
        self.came.get()?.get(last)?.get()
    }

    /// The builds the program had before the one it has.
    fn earlier_builds(&self) -> impl Iterator<Item = &Native> {
        let builds = self.builds.get();
        let first = match builds {
            0 => None,
            _ => self.native.get().and_then(Option::as_ref),
        };
        let came = self.came.get().into_iter().flat_map(|came| came.iter());
        let before_the_last = came.take(builds.saturating_sub(1));
        first
            .into_iter()
            .chain(before_the_last.filter_map(OnceCell::get))
    }

    /// The native code the program has holds some for function `index`.
    pub(crate) fn has_code_for(&self, index: usize) -> bool {
        self.held()
            .is_some_and(|native| native.has(index) != Has::NEITHER)
    }

    /// The program was given as many builds as it takes.
    fn is_full_of_builds(&self) -> bool {
        self.builds.get() >= asking::MOST_BUILDS
    }

    /// Native code came while the program ran: it has this build from here
    /// on. `module` is the hash of its module, which a program that this run
    /// lowered does not know. `false` where the code cannot be used, and
    /// nothing has changed then.
    ///
    /// What runs goes on where it is. A machine finds the build at its next
    /// stop ([`Machine::steps_at_the_stop`]), a call when it is made.
    fn take_build(&self, source: crate::native::Source, module: [u8; 32]) -> bool {
        let (bodies, late) = (source.bodies() > 0, source.is_cached());
        let Ok(native) = self.native_of(source, self.hash.unwrap_or(module)) else {
            return false;
        };
        self.go_on_with(native, bodies, late)
    }

    /// [`Program::take_build`], with the native code itself.
    fn go_on_with(&self, native: Native, bodies: bool, late: bool) -> bool {
        let builds = self.builds.get();
        let came = self.came.get_or_init(Default::default);
        let Some(slot) = came.get(builds) else {
            return false;
        };
        if slot.set(native).is_err() {
            return false;
        }
        self.has_bodies.set(bodies);
        self.late.set(late);
        self.builds.set(builds + 1);
        self.stamp();
        true
    }

    /// The run is to stay in hand: a body is given `steps` at a time
    /// ([`native::SLICE`]), where it can be left at any of them, in every build
    /// the program has or gets.
    pub(crate) fn in_slices(&self, steps: u32) {
        self.slice.set(steps);
        if let Some(native) = self.held() {
            native.in_slices(steps);
        }
    }

    /// The functions a trial can be of ([`Native::to_try`]), of the build the
    /// program has.
    fn to_try(&self) -> Vec<(usize, u64)> {
        self.held().map(Native::to_try).unwrap_or_default()
    }

    /// The functions that a check of the native code as a whole has off for a while, all of
    /// them at once: whichever the run has been in so far. `None` for native code with typed
    /// entries, which call one another and look at nothing.
    fn to_check(&self) -> Option<Vec<usize>> {
        let native = self.held()?;
        let entries = (0..self.funcs.0.len()).any(|func| native.has(func).entry());
        (!entries).then(|| native.all_to_try())
    }

    /// The function the native code holds a body of that no rule asked for,
    /// while it waits for its trial on its bytecode (decision 0023).
    fn to_be_tried(&self) -> Option<usize> {
        self.held().and_then(Native::held_back)
    }

    /// The function the native code holds a body of that no rule asked for,
    /// whatever came of it.
    pub(crate) fn tries(&self) -> Option<usize> {
        self.held().and_then(Native::tries)
    }

    /// The function that waited for its trial is given its native code as
    /// whoever calls says from here on ([`Program::runs_native`]).
    fn lets_go(&self, func: usize) {
        if let Some(native) = self.held().filter(|n| n.held_back() == Some(func)) {
            native.lets_go();
        }
    }

    /// Function `func` can be tried: it is loaded, and its body loads and fits
    /// it. The body is loaded here where no frame asked for it yet, which none did while
    /// the function waited.
    fn can_be_tried(&self, func: usize) -> bool {
        let Some(native) = self.held() else {
            return false;
        };
        let held = self.funcs.get(func).and_then(|proto| {
            let place = |rows: &[_]| self.calls_in_place(func, rows);
            native.body_of(func, proto.paired_lines(), place)
        });
        held.is_some()
    }

    /// The steps the machine code of function `func`'s body has counted.
    fn counted_by(&self, func: usize) -> u64 {
        let body = self.held().and_then(|native| native.held_body(func));
        body.map_or(0, native::BodyEntry::own_steps)
    }

    /// Function `func` has its native code, given `steps` at a time, or runs on
    /// its bytecode (`None`): from the next call of it, and from the next stop
    /// of a frame of it that is running. One whose machine code is under the
    /// frame that runs leaves at its next step, since it is given none.
    fn runs_native(&self, func: usize, steps: Option<u32>) {
        if let Some(native) = self.held() {
            native.give(func, steps.unwrap_or(0));
        }
        self.stamp_one(func, |has| match steps {
            Some(_) => has,
            None => Has::NEITHER,
        });
    }

    /// [`Program::runs_native`] of each of `funcs`.
    fn all_run_native(&self, funcs: &[usize], steps: Option<u32>) {
        if steps.is_none() {
            self.offs.set(self.offs.get().saturating_add(1));
        }
        funcs.iter().for_each(|func| self.runs_native(*func, steps));
    }

    /// The steps the machine code of all of `funcs` has counted.
    fn counted_by_all(&self, funcs: &[usize]) -> u64 {
        funcs.iter().map(|func| self.counted_by(*func)).sum()
    }

    /// The give-up rule closed a way into `body`, function `func`'s. With the last one the
    /// function is bytecode like any that never had a body, until another build comes. The
    /// driver looks for none in its frames then, and the loop that stops at ways in isn't
    /// theirs: it takes some more instructions for each of the bytecode's.
    #[cold]
    fn closed_a_way(&self, func: usize, body: &BodyEntry) {
        if body.is_given_up() {
            self.stamp_one(func, Has::with_no_body);
        }
    }

    /// Function `func` is on its bytecode for good, or until another build
    /// comes: its body's ways in are closed, as the give-up rule closes one.
    fn gives_up(&self, func: usize) {
        self.runs_native(func, None);
        if let Some(body) = self.held().and_then(|native| native.held_body(func)) {
            body.close();
        }
    }

    /// What the held bodies leave for the kept profile, read when a run
    /// has ended ([`Native::marks`]). Nothing with no native code loaded,
    /// and nothing is loaded to answer.
    pub(crate) fn native_marks(&self) -> Vec<native::Marks> {
        self.held().map(Native::marks).unwrap_or_default()
    }

    /// Whether function `index` is quiet (`cig_bytecode::quiet`), so that this VM keeps
    /// no record of its tries: what a compiler that leaves `try.enter` and `try.leave`
    /// out of the function's machine code is held to. The function is loaded for the
    /// answer. `None` where the program has no such function, or it doesn't load.
    pub fn is_quiet(&self, index: usize) -> Option<bool> {
        self.ready(index, Span::default()).ok()?;
        Some(self.funcs.get(index)?.quiet.is_some())
    }

    /// Whether the program holds native code: offered, asked for and
    /// loaded. One look at a cell, for a run that says what its native
    /// code did ([`Self::native_worked`]) only where it had some.
    pub fn native_loaded(&self) -> bool {
        self.held().is_some()
    }

    /// Why a part of the native code the program holds did not load, where
    /// a call came to one that did not: the first function's reason, or
    /// that of the entries' unit ([`Native::first_unloaded`]). Read when a
    /// run has ended; nothing is loaded to answer.
    pub fn native_unloaded(&self) -> Option<crate::native::Unused> {
        self.held()?.first_unloaded()
    }

    /// What the native code has for function `index`, as far as it is
    /// known now: the loaded code's answer; neither, with no code to
    /// load; not known, with code offered and not loaded yet.
    fn has_now(&self, index: usize) -> Has {
        if let Some(native) = self.last_build() {
            return native.has(index);
        }
        match self.native.get() {
            Some(Some(native)) => native.has(index),
            Some(None) => Has::NEITHER,
            None => {
                let source = self.native_source.take();
                let offered = source.is_some();
                self.native_source.set(source);
                match offered {
                    true => Has::UNKNOWN,
                    false => Has::NEITHER,
                }
            }
        }
    }

    /// Tell every loaded function what the native code has for it
    /// ([`Proto::native`]): when code is offered, and when it is
    /// loaded. A function loaded later is told as it is loaded
    /// ([`Program::ready`]).
    ///
    /// The function whose body is there to be tried is told that it has
    /// none while it waits ([`Program::to_be_tried`]): it is on its bytecode
    /// until a trial says otherwise.
    fn stamp(&self) {
        let waits = self.to_be_tried();
        (0..self.funcs.0.len()).for_each(|index| {
            self.stamp_one(index, |has| match waits == Some(index) {
                true => Has::NEITHER,
                false => has,
            })
        });
    }

    /// Tell function `index`, where it is loaded, what `of` makes of what the
    /// native code has for it.
    fn stamp_one(&self, index: usize, of: impl Fn(Has) -> Has) {
        if let Some(proto) = self.funcs.0.get(index).and_then(OnceCell::get) {
            let has = of(self.has_now(index)).with_cells(!proto.plain);
            proto.native.set(has);
        }
        // Whatever changed for the function, the VM makes its next call.
        self.functions.shut(index);
    }

    /// Load the offered native code now, as `CIG_VALIDATE=1` does before
    /// anything runs. For a compiled program's section: `Err` when the
    /// section is damaged; a section this machine cannot load is not an
    /// error, and the program runs its bytecode.
    ///
    /// For an entry of the native cache this loads the entries' unit and
    /// every body, which an ordinary run does at the first call that
    /// could use a typed entry and a function at a time, and takes the
    /// entry whole or not at all: a unit or a body that does not load is
    /// `Err` with the loader's reason and of the loader's kind, a
    /// refusal by the system included
    /// ([`crate::native::Unused::Refused`]), and the program then holds
    /// no native code.
    pub fn load_native(&self) -> Result<(), crate::native::Unused> {
        let loaded = self.native_from_source();
        let damaged = match &loaded {
            Err(e @ crate::native::Unused::Damaged(_)) => Err(e.clone()),
            Ok(Some(native)) => self.check_bodies(native),
            _ => Ok(()),
        };
        // A section with a body that cannot be entered is not used.
        let loaded = match &damaged {
            Ok(()) => loaded,
            Err(e) => Err(e.clone()),
        };
        if let Err(why) = &loaded {
            crate::native::unloaded(why);
        }
        // A second load finds it loaded, or finds no source.
        let _ = self.native.set(loaded.ok().flatten());
        self.stamp();
        damaged
    }

    /// The native code from the offered source: `None` with nothing
    /// offered, or for a module that was not opened from its bytes.
    fn native_from_source(&self) -> Result<Option<Native>, crate::native::Unused> {
        let (Some(source), Some(hash)) = (self.native_source.take(), self.hash) else {
            return Ok(None);
        };
        self.native_of(source, hash).map(Some)
    }

    /// The native code of `source` for this program, whose module's hash
    /// is `hash`.
    fn native_of(
        &self,
        source: crate::native::Source,
        hash: [u8; 32],
    ) -> Result<Native, crate::native::Unused> {
        let arity = |i: u32| self.heads.get(i as usize).map(|h| h.arity);
        let funcs = self.heads.len();
        let native = match source.load(&hash, arity)? {
            crate::native::Loaded::Section(code, tables) => Native::new(code, tables, funcs),
            // No code is read and nothing is mapped: a body's code is
            // loaded at its function's first frame.
            crate::native::Loaded::Entry(lazy) => Native::lazy(lazy, funcs),
        };
        native.in_slices(self.slice.get());
        Ok(native)
    }

    /// Every body of `native` can be entered: its function loads, each
    /// of its resume points starts an instruction of it, and, for an
    /// entry of the native cache, its code loads; and before the bodies,
    /// that entry's unit of typed entries loads. What a run finds out
    /// one function at a time (a body that cannot be entered is not
    /// used), `CIG_VALIDATE=1` finds out before anything runs.
    fn check_bodies(&self, native: &Native) -> Result<(), crate::native::Unused> {
        // The entries' unit first, as it is first in the code: an entry
        // of the cache whose unit does not load is not used.
        native.check_unit()?;
        for func in native.with_bodies() {
            let damaged = |what: String| crate::native::Unused::Damaged(what);
            self.ready(func, Span::default()).map_err(|d| {
                damaged(format!(
                    "the body of fn{func}: the function does not load: {}",
                    d.message
                ))
            })?;
            let entered = self.funcs.get(func).and_then(|proto| {
                let place = |rows: &[_]| self.calls_in_place(func, rows);
                native.body_of(func, proto.paired_lines(), place)
            });
            if entered.is_none() {
                // The loader's own reason, of its own kind: a refusal by
                // the system stays one.
                return Err(match native.unloaded(func) {
                    Some(crate::native::Unused::Damaged(why)) => {
                        damaged(format!("the body of fn{func} did not load: {why}"))
                    }
                    Some(other) => other,
                    None => damaged(format!(
                        "the body of fn{func} has a resume point that starts no instruction of it"
                    )),
                });
            }
        }
        Ok(())
    }

    /// The program's native code, loaded at the first call that asks, or
    /// the last build that came while it ran.
    #[inline(always)]
    fn native(&self) -> Option<&Native> {
        if self.builds.get() != 0 {
            return self.last_build();
        }
        match self.native.get() {
            Some(n) => n.as_ref(),
            None => self.first_native(),
        }
    }

    /// For tests only: native code comes while the program runs, a body
    /// for each function `with` names, or for every one where it names
    /// none, as [`Program::attach_test_bodies_to`] gives them.
    #[cfg(test)]
    pub(crate) fn come_for_tests(&self, with: &[usize], tries: Option<usize>) {
        let native = match with {
            [] => Native::for_tests_every_pc(self.heads.len()),
            with => Native::for_tests_every_pc_of(self.heads.len(), with),
        };
        let native = match tries {
            Some(func) => native.with_a_try_for_tests(func),
            None => native,
        };
        assert!(self.go_on_with(native, true, true), "room for a build");
    }

    /// For tests only: what function `func`'s row says of a typed entry
    /// ([`Functions::entry`]).
    #[cfg(all(
        test,
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    pub(crate) fn entry_in_its_row(&self, func: usize) -> Option<(*const u8, u32)> {
        self.functions.entry(func)
    }

    /// For tests only: a body for function `func` alone that is there to be
    /// tried, with `pcs` as its resume points and no other.
    #[cfg(test)]
    pub(crate) fn attach_test_body_to_try_resuming_at(&self, func: usize, pcs: &[u32]) {
        let native = Native::for_tests_resuming_at(self.heads.len(), func, pcs);
        let _ = self.native.set(Some(native.with_a_try_for_tests(func)));
        self.has_bodies.set(true);
        self.stamp();
    }

    /// For tests only: [`Program::attach_test_bodies_to`], with the body of
    /// `tries` there to be tried, as an entry's row says it.
    #[cfg(test)]
    pub(crate) fn attach_test_bodies_trying(&self, with: &[usize], tries: usize) {
        let native = Native::for_tests_every_pc_of(self.heads.len(), with);
        let _ = self.native.set(Some(native.with_a_try_for_tests(tries)));
        self.has_bodies.set(true);
        self.stamp();
    }

    /// For tests only: give every function a body in plain Rust that
    /// has the interpreter run everything, with every instruction a
    /// resume point ([`Native::for_tests_every_pc`]). A run of the
    /// program then goes through the driver at every instruction:
    /// entering, `run`, leaving, resuming, raising and unwinding.
    #[cfg(test)]
    pub(crate) fn attach_test_bodies_for_every_pc(&self) {
        let _ = self
            .native
            .set(Some(Native::for_tests_every_pc(self.heads.len())));
        self.has_bodies.set(true);
        self.stamp();
    }

    /// For tests only: [`Program::attach_test_bodies_for_every_pc`]
    /// for the functions `with` names alone. The others have no body:
    /// the VM's own loop runs them, in a program that has bodies.
    #[cfg(test)]
    pub(crate) fn attach_test_bodies_to(&self, with: &[usize]) {
        let _ = self
            .native
            .set(Some(Native::for_tests_every_pc_of(self.heads.len(), with)));
        self.has_bodies.set(true);
        self.stamp();
    }

    /// For tests only: a body in plain Rust for each function `with` names,
    /// entered at the resume points beside it ([`Native::for_tests_resuming`]).
    #[cfg(test)]
    pub(crate) fn attach_test_bodies_resuming(&self, with: &[(usize, &[u32])]) {
        let native = Native::for_tests_resuming(self.heads.len(), with);
        let _ = self.native.set(Some(native));
        self.has_bodies.set(true);
        self.stamp();
    }

    /// For tests only: a body in plain Rust for function `func` alone,
    /// with `pcs` as its resume points and no other
    /// ([`Native::for_tests_resuming_at`]): the VM enters it at those
    /// pcs, as it enters a build's body at its landings.
    #[cfg(test)]
    pub(crate) fn attach_test_body_resuming_at(&self, func: usize, pcs: &[u32]) {
        let _ = self.native.set(Some(Native::for_tests_resuming_at(
            self.heads.len(),
            func,
            pcs,
        )));
        self.has_bodies.set(true);
        self.stamp();
    }

    /// For tests only: a body in plain Rust for function `func` alone, that is entered at `pcs`
    /// and has `calls` in place ([`Native::for_tests_with_calls`]).
    #[cfg(test)]
    pub(crate) fn attach_test_body_with_calls(
        &self,
        (func, pcs): (usize, &[u32]),
        calls: &[cig_native::Placed],
    ) {
        let native = Native::for_tests_with_calls(self.heads.len(), (func, pcs), calls);
        let _ = self.native.set(Some(native));
        self.has_bodies.set(true);
        self.stamp();
    }

    #[cold]
    #[inline(never)]
    fn first_native(&self) -> Option<&Native> {
        // The program keeps that it holds none; why is kept beside the
        // loader for the run to say ([`crate::native::take_unloaded`]).
        let native = self.native.get_or_init(|| match self.native_from_source() {
            Ok(native) => native,
            Err(why) => {
                crate::native::unloaded(&why);
                None
            }
        });
        self.stamp();
        native.as_ref()
    }

    /// Adds the row `placed` to `calls`, which are those of a body of function `func`: a register of
    /// one of them has a function that nobody has made ([`cig_native::Placed::LATE`]), or one of the
    /// function's own has no cell. `None` where the bytecode has no such instruction there.
    fn has_a_late_one(
        &self,
        func: usize,
        placed: &cig_native::Placed,
        calls: &mut native::Calls,
    ) -> Option<()> {
        let of = placed.within & !cig_native::Placed::LATE;
        if of == 0 {
            // No call's register, but one of the function's own that has no cell here.
            let d = self
                .funcs
                .get(func)?
                .code
                .get(placed.pc as usize)?
                .as_ref()?;
            let is_one = d.op == Op::CELLNEW && placed.func as usize == func;
            return is_one.then(|| calls.alone.push(d.a as usize));
        }
        let around = match calls.call(of)?.within {
            0 => func,
            within => calls.call(within)?.func,
        };
        let around = self.funcs.get(around)?;
        let d = around.code.get(placed.pc as usize)?.as_ref()?;
        let is = match d.op {
            Op::CLOSURE => {
                let made = *around.children.get(d.b_u as usize)?;
                (made == placed.func as usize).then_some(native::Is::Made(made))?
            }
            Op::MOV => native::Is::From(d.b_u as usize),
            _ => return None,
        };
        calls.add_late(of, (placed.pc, d.a), is)
    }

    /// The calls the body of function `func` has in place, as its tables say
    /// it ([`native::Calls`]): each is a `callf` or a `call` of the function it
    /// says it is in, of one that can be in place, which is loaded here. `None`
    /// where one is not, and the body is not used.
    fn calls_in_place(&self, func: usize, rows: &[cig_native::Placed]) -> Option<native::Calls> {
        #[cfg(test)]
        let all = match rows {
            [] => native::Placing::rows(self, func),
            _ => rows.to_vec(),
        };
        #[cfg(test)]
        let rows = &all;
        let mut calls = native::Calls::default();
        for placed in rows {
            if placed.within & cig_native::Placed::LATE != 0 {
                self.has_a_late_one(func, placed, &mut calls)?;
                continue;
            }
            let caller = match placed.within {
                0 => func,
                within => calls.call(within)?.func,
            };
            let of = self.funcs.get(caller)?;
            let d = of.code.get(placed.pc as usize)?.as_ref()?;
            let callee = placed.func as usize;
            // A `callf` names its function. A `call` calls whatever `R(A)`
            // holds, and gives one register back here (`C` is how many more). A
            // builtin calls what is written in its call, or else what it's handed in a
            // register, on registers behind all of the function's: no cell of that one is in
            // the way.
            let (by, takes) = match d.op {
                Op::CALLF if d.c == placed.func => (native::By::Name, d.b_u),
                Op::CALL if d.c == 0 => (native::By::Value, d.b_u),
                Op::CALLM if again::is_a_walk(of, d) => match again::written_in(of, d) {
                    Some(func) if func == callee => (native::By::Builtin, 1),
                    Some(_) => return None,
                    None => (native::By::Handed, 1),
                },
                _ => return None,
            };
            let ends_a_cell = !by.is_a_builtin() && of.ends_a_cell(d);
            if ends_a_cell || !self.can_be_in_place(callee) {
                return None;
            }
            let target = self.funcs.get(callee)?;
            if target.arity != takes as usize {
                return None;
            }
            let regs = (of.reg_count, target.reg_count);
            calls.add(*placed, (d.a, d.width, by), regs)?;
        }
        self.finds_half_way(func, &mut calls)?;
        Some(calls)
    }

    /// Says in `calls`, which are those of a body of function `func`, where the bytecode has a
    /// function in a register that the body hasn't, or that shares a variable which has no cell in it
    /// ([`native::Calls::is_half_way`]). `None` where such a function is for nobody that can be seen.
    fn finds_half_way(&self, func: usize, calls: &mut native::Calls) -> Option<()> {
        let of = self.funcs.get(func)?;
        let has_none = of.children.is_empty();
        let reads = |d: &DecodedInstr, r: u32| {
            let list = d.list().and_then(|list| of.lists.get(list as usize));
            let mut named = list.into_iter().flat_map(|list| list.iter());
            cig_bytecode::names_register(d, &[], |x| x == r)
                || named.any(|operand| operand.reg() == Some(r))
        };
        let made = of.code.iter().flatten();
        for d in made.filter(|d| !has_none && d.op == Op::CLOSURE) {
            let child = self.heads.get(*of.children.get(d.b_u as usize)?)?;
            let is_alone = |up: &UpvalDesc| {
                up.kind == UpvalKind::ParentLocal && calls.alone.contains(&usize::from(up.index))
            };
            if !child.upvalues.iter().any(is_alone) && !calls.is_late_at(d.pc) {
                continue;
            }
            let mut behind = of.code.iter().skip(d.pc as usize + 1).flatten();
            let call = behind.find(|next| reads(next, d.a))?;
            let first = match call.op {
                Op::CALLF | Op::CALL | Op::CALLM => call.a + 1,
                _ => d.a,
            };
            calls.add_half_way((d.pc, call.pc), first as usize);
        }
        Some(())
    }

    /// Function `index` can be in place in a body: it loads, and a frame of
    /// it is [bare](Proto::is_bare).
    fn can_be_in_place(&self, index: usize) -> bool {
        self.ready(index, Span::default()).is_ok()
            && self.funcs.get(index).is_some_and(Proto::is_bare)
    }

    /// The program's build of native code number `n`: 0 for the one it was
    /// offered, and from 1 on those that came while it ran.
    fn build(&self, n: usize) -> Option<&Native> {
        match n.checked_sub(1) {
            None => self.native.get()?.as_ref(),
            Some(came) => self.came.get()?.get(came)?.get(),
        }
    }

    /// Function `func`, `proto`, is loaded. From here on native code knows where
    /// its site cells are, and its constants: its own body does, one that has a call
    /// of it in place, and one that asks which shape a literal in it makes. A
    /// `Cell<u64>` is laid out as its `u64`: the cells are read where they lie. Both
    /// stay where they are for the run.
    fn knows(&self, func: usize, proto: &Proto) {
        let sites = proto.sites.as_ptr().cast::<u64>();
        let consts = proto.consts.as_ptr().cast();
        self.functions.know(func, sites, consts);
    }

    /// Make function `index` ready to run: nothing when it is loaded; at
    /// its first entry, read its body, verify it ([`verify_function`]) and
    /// load it, before its first instruction runs. A function that does
    /// not read or does not verify is E1050, an error of the run raised at
    /// `span` (the call), and stays unloaded: none of its instructions
    /// ever run.
    #[inline]
    fn ready(&self, index: usize, span: Span) -> Result<(), Diagnostic> {
        match self.funcs.0.get(index) {
            Some(slot) if slot.get().is_some() => Ok(()),
            Some(slot) => {
                let proto = self.first_entry(index).map_err(|d| {
                    if span == Span::default() {
                        d
                    } else {
                        d.at(span)
                    }
                })?;
                // `first_entry` enters no function, so the slot is still
                // empty here.
                // A function that waits for its trial is on its bytecode.
                let has = match self.to_be_tried() == Some(index) {
                    true => Has::NEITHER,
                    false => self.has_now(index),
                };
                proto.native.set(has.with_cells(!proto.plain));
                let proto = slot.get_or_init(|| proto);
                self.knows(index, proto);
                Ok(())
            }
            None => Err(broken("no such function", span)),
        }
    }

    #[cold]
    #[inline(never)]
    fn first_entry(&self, index: usize) -> Result<Proto, Diagnostic> {
        let Some(reader) = &self.reader else {
            return Err(broken("a function that was not loaded", Span::default()));
        };
        let i = index as u32;
        let f = reader.function(i).map_err(|e| unreadable(&e))?;
        let place = reader
            .place(i)
            .ok_or_else(|| broken("a function outside its directory", Span::default()))?;
        // What a `callf` of this function names is held to here, from the
        // heads read when the module was opened: the callee's own body is
        // read at its own first entry.
        let head = |k: u32| {
            self.heads.get(k as usize).map(|h| CalleeHead {
                kind: h.kind,
                arity: u16::try_from(h.arity).unwrap_or(u16::MAX),
                upvalues: u32::try_from(h.upvalues.len()).unwrap_or(u32::MAX),
            })
        };
        let v = verify_function(&f, place, &head).map_err(|e| refusal(&e))?;
        let children = reader.children(i).iter().map(|&c| c as usize).collect();
        let f = v.function();
        build(f, index, v.into_code(), children, &self.known, &self.ways)
    }
}

/// Where a host stands that has stepped into a call in place ([`Host::step_in`]).
#[derive(Clone, Copy)]
struct Inside<'p> {
    /// The body's own function and registers.
    proto: &'p Proto,
    base: usize,
    /// The call, and the pc in its function at which the VM went on.
    within: u32,
    pc: u32,
    /// How many frames were made for that.
    made: usize,
}

/// A body's host: its state and its own methods, written once and made
/// for each machine that enters bodies: [`BodyHost`] on [`Bodied`], and
/// `LateHost` on [`Late`] (beside `Late`, near the end of this file).
///
/// A macro, and not a parameter of the host's type. With the host and
/// its machine's functions generic over the machine, the release build
/// of [`Bodied`]'s host came out as other machine code than it does
/// written for `Bodied` alone, and through what it shares with them
/// (a value's drop) so did the loop of the machine without bodies:
/// measured, function by function. Made twice from one text, `Bodied`'s
/// copy is the code it was, and the copy for `Late` is beside it.
///
/// The text stands where it stood and as it was formatted, so what it
/// expands to for `Bodied` is token for token what was written there
/// before: hence no reformatting inside.
#[rustfmt::skip]
macro_rules! body_host {
    ($Host:ident, $Tier:ident) => {
/// The runtime side of the helpers [`cig_native::Helpers`] (Interface
/// 2.3): the VM gives a body one of these, borrowing the machine, and
/// the body calls `run` and `list` through it.
///
/// `run(ctx, from, to)` runs the frame's bytecode from pc `from` while
/// the pc stays in `from..to`, with the VM's own code: its fast loop,
/// and the general path for what that does not run. A `call` of a
/// compiled function of this program is carried through to its return
/// ([`BodyHost::call_through`]): the VM's loop runs the callee on the
/// frames above this one, entering its body where it has one. `run`
/// stops `At` a `ret` and a `tailcall`, `At` such a `call` where the
/// stack has no room to carry it (the VM's own loop then makes it), and
/// `Raised(pc)` on an error.
/// `list(ctx, reg)` gives a view on a list register that carries no
/// cell and is not borrowed. `push(ctx, list, value, dst)` is
/// `list.push(value)` with the list in `dst` after it, for registers
/// that carry no cell and a list nothing is walking. `copy(ctx, dst,
/// src)` is `mov` and `clear(ctx, reg)` sets a register to null, both
/// for registers that carry no cell: where native code would have to
/// share or free a value that owns memory, which is the runtime's.
///
/// **Where it stands.** Machine code calls functions by itself, and the host
/// hears of it when a helper is asked for next ([`Host::stand`]): `proto`,
/// `base`, `body`, `at`, `pair` and `native`, the build of native code the body
/// is of, are those of the call at record `number` then, whichever that is. A
/// build may come while bodies of the one before run, and what those call from
/// then on is of the new one.
struct $Host<'a, 'i, 'p> {
    m: &'a mut Machine<'i, $Tier>,
    program: &'p Rc<Program>,
    native: &'p Native,
    /// The record of the call it stands at, among the machine's frames.
    number: usize,
    /// What the VM entered. Every body above it was entered by machine code, at
    /// the first resume point.
    entry: Entry<'p>,
    /// How many records there may be in all while that body runs.
    most: Most,
    proto: &'p Proto,
    base: usize,
    /// The body that is running, and the resume point it was entered
    /// at: where its failed guesses are counted.
    body: &'p BodyEntry,
    at: u32,
    /// The counts of that resume point, found once an entry: the steps
    /// the body counts are that point's own ([`native::Pair`]).
    pair: &'p native::Pair,
    /// The body is entered whatever its guesses do
    /// ([`Native::patient`]).
    patient: bool,
    /// What was last given to the body as `ctx.steps_left`: the host
    /// counts the difference since, so one mark is never counted twice.
    last_given: i64,
    /// The count at which the body's share of steps is used up
    /// ([`BodyEntry::given`](native::BodyEntry::given)): what it has the VM run takes
    /// from it as well.
    until: u64,
    /// An error the VM raised inside `run`; `Code::enter` carries only
    /// `Stop::Raised(pc)` back, so the error travels through the host.
    raised: Option<Fault>,
    /// The error was raised by `quick`, which takes nothing from the
    /// context: the steps the body counted up to the instruction are
    /// still in it when the body returns.
    quick_raised: bool,
    /// The error was raised by `again`, which has counted it.
    again_raised: bool,
    /// Where the host stands while that's in a call in place ([`Host::step_in`]).
    own: Option<Inside<'p>>,
    /// The record that the VM entered, as it made it, where the body took it for the
    /// one of a call of its own and may have written over it.
    made: Option<Frame>,
}

impl $Host<'_, '_, '_> {
    /// For tests only: the lists in the registers of the frame that the host stands at become lists of
    /// values, where a test wants that in front of this instruction ([`native::MAKES_PLAIN`]).
    #[cfg(test)]
    fn makes_lists_plain(&self) {
        let (left, between) = native::MAKES_PLAIN.get();
        native::MAKES_PLAIN.set(match left {
            0 => return,
            1 => (between, between),
            _ => (left - 1, between),
        });
        let end = self.base.saturating_add(self.proto.reg_count);
        let its = self.m.stack.get(self.base..end);
        for value in its.into_iter().flatten().filter(|_| left == 1) {
            if let Value::List(list) = value {
                list.made_plain(0);
            }
        }
    }

    /// Count what the body took from the budget since the host last
    /// gave it, and set the frame's loop nesting: the body is at `pc`. The
    /// "last given" mark is then moved to the current `ctx.steps_left`,
    /// so a later `run` return sees only the body's work since here.
    #[inline]
    fn absorb_ctx(&mut self, ctx: &NativeCtx, pc: u32) {
        debug_assert_eq!(
            self.m.frames.number_of(ctx.top),
            Some(self.number),
            "the context's record is the one the host stands at"
        );
        self.count_down_to(ctx.steps_left);
        self.is_at(pc);
    }

    /// The frame the host stands at is in as many loops as `pc` is, and the
    /// interpreter in those and the ones around the frame.
    ///
    /// That is not worked out from what the record said before
    /// ([`Machine::set_nest`]): a body goes into loops and out of them, and nobody
    /// hears of it.
    #[inline]
    fn is_at(&mut self, pc: u32) {
        let nest = self.proto.nest_at(pc as usize);
        if let Some(frame) = self.m.frames.last_mut() {
            frame.nest = nest;
            let (_, around) = frame.depth();
            self.m.interp.loop_depth = around.saturating_add(frame.loops());
        }
    }

    /// The bodies have this many steps left of what the host last gave them,
    /// or of what it last counted.
    #[inline]
    fn count_down_to(&mut self, left: i64) {
        let took = self.last_given.saturating_sub(left);
        if took > 0 {
            self.m.interp.add_steps_of_code(took.max(0) as u64);
            // The body's own work, entered at this resume point, which
            // the guesses that fail there are set against.
            self.pair.counted(took.max(0) as u64);
        }
        self.last_given = left;
    }

    /// The function whose body is running: that of the call the host stands at.
    fn function(&self) -> usize {
        self.m.frames.get(self.number).map_or(0, |f| f.func as usize)
    }

    /// The frame that the VM entered has its record again, if the body that runs on it
    /// wrote there what a body does that is called. How many loops it is in the host has
    /// said there meanwhile.
    fn has_its_record(&mut self) {
        let Some(made) = self.made.take() else {
            return;
        };
        if let Some(frame) = self.m.frames.get_mut(self.entry.number) {
            let nest = frame.nest;
            *frame = Frame { nest, ..made };
        }
    }

    /// The record of the call whose body runs the frame at record `number`: that
    /// one, or, of a call in place, the first below it that is none.
    fn body_at(&self, number: usize) -> usize {
        let frames = self.m.frames.get(..=number).unwrap_or_default();
        let is_own = |f: &Frame| f.marks & IN_PLACE == 0;
        frames.iter().rposition(is_own).unwrap_or(number)
    }

    /// Stand at record `number`, which is the innermost call's: its function,
    /// its registers and its body are the ones the helpers are for from here
    /// on, and the interpreter is as deep as that call is.
    fn stand_at(&mut self, number: usize) {
        if let Some(before) = self.m.frames.get_mut(self.number) {
            before.marks &= !HERE;
        }
        self.number = number;
        let Some(frame) = self.m.frames.get_mut(number) else {
            return;
        };
        frame.marks |= HERE;
        let frame = *frame;
        let (calls, loops) = frame.depth();
        self.m.interp.set_depth(calls, loops.saturating_add(frame.loops()));
        self.base = frame.base;
        if let Some(proto) = self.program.funcs.get(frame.func as usize) {
            self.proto = proto;
        }
        // Its body, or the one it is in place in.
        let (own, of) = match frame.marks & IN_PLACE {
            0 => (number, frame),
            _ => {
                let own = self.body_at(number);
                (own, self.m.frames.get(own).copied().unwrap_or(frame))
            }
        };
        if own == self.entry.number {
            // The VM may have found that body before the build came that the
            // program has now: it is not looked for again.
            (self.native, self.body, self.at) = self.entry.runs;
        } else {
            let native = self.program.build((of.marks & BUILD) as usize);
            self.native = native.unwrap_or(self.native);
            if let Some(body) = self.native.held_body(of.func as usize) {
                self.body = body;
            }
            self.at = 0;
        }
        if let Some(pair) = self.body.pair(self.at) {
            self.pair = pair;
        }
        // Machine code took registers for its calls with no word to anybody. There is room for
        // them ([`Machine::room_for_calls`]), and from here on the VM knows of them: of the
        // body's own, and of the next one, where a function lies that is called by its value.
        let own = self.program.funcs.get(of.func as usize).map_or(0, |f| f.reg_count);
        let regs = self.body.calls().map_or(0, |calls| calls.regs).max(own);
        let there = self.m.grow_to(of.base.saturating_add(regs + 1), Span::default());
        debug_assert!(there.is_ok(), "a body has registers that there is no room for");
    }

    /// Record `number` is of a call that machine code made, or has in place
    /// ([`IN_PLACE`]): it becomes what the VM's own calls make ([`quick_call`],
    /// [`quick_callf`]), and the caller's says where that one goes on. The host
    /// stands at the caller's. What the bodies did up to the call is the
    /// caller's work.
    fn take_in(&mut self, number: usize) {
        let made = self.m.frames.get(number).copied().unwrap_or_default();
        let Some(pc) = made.called_at() else {
            return;
        };
        self.count_down_to(made.steps_then());
        let Some(Some(d)) = self.proto.code.get(pc as usize) else {
            return;
        };
        // A method's call lies above the caller's registers, and so does one that a builtin
        // makes whose walk is in place ([`layout::WALK_FIRST`]).
        let (at, extra) = match d.op {
            Op::CALLM if made.marks & IN_PLACE != 0 => {
                let first = layout::WALK_FIRST as usize;
                (self.proto.reg_count + first - 1, again::TO_WALK)
            }
            Op::CALLM | Op::CALLM_L => (self.proto.reg_count, TO_REGISTER | d.a),
            _ => (d.a as usize, 0),
        };
        let at = self.base.saturating_add(at);
        // A `callf` names its function. A `call` calls what the register holds
        // below the function's own, which stays there until it returns: a
        // closure is held for as long as a frame runs it.
        let (func, up) = match d.op {
            Op::CALLF => (d.c as usize, NO_UPVALUES),
            _ => {
                let handed = match extra {
                    again::TO_WALK => self.handed_by(number.saturating_sub(1), d),
                    _ => None,
                };
                let held = handed.as_ref().or_else(|| self.m.stack.get(at));
                match held.and_then(|v| compiled_parts(v, self.program)) {
                    Some((func, closure)) => {
                        let up = closure.map_or(NO_UPVALUES, |f| {
                            self.m.closures.push(f);
                            (self.m.closures.len() - 1) as u32
                        });
                        (func, up)
                    }
                    // Nobody has made it ([`native::Late`]), and nobody has to: the frame is for
                    // saying where the call is, and goes when that is over. An instruction of the
                    // function that reads what it captured is machine code's.
                    None => match self.in_place_there(number, pc) {
                        Some(func) => (func, NO_UPVALUES),
                        None => return,
                    },
                }
            }
        };
        let (tries, burns) = (self.m.tries.len(), self.m.burns.len());
        let nest = self.proto.nest_at(pc as usize);
        let pair = number.checked_sub(1);
        let pair = pair.and_then(|caller| self.m.frames.get_mut(caller..=number));
        let Some([caller, frame]) = pair else {
            return;
        };
        caller.pc = pc as usize + d.width as usize;
        (caller.site, caller.nest) = (pc, nest);
        let (calls, loops) = caller.depth();
        let loops = loops.saturating_add(caller.loops());
        *frame = Frame::new(func, at.saturating_add(1), extra, up, tries, burns);
        frame.set_depth(calls.saturating_add(1), loops);
        // Machine code calls what the VM opened to it, which are bodies of the
        // build there is now: it opens no others, and shuts all where another
        // build comes. (One of a call in place has no body of its own.)
        frame.marks = match made.marks & IN_PLACE {
            0 => self.program.builds.get() as u32,
            in_place => in_place,
        };
        #[cfg(test)]
        {
            native::TAKEN_IN.with(|n| n.set((n.get().0, n.get().1 + 1)));
            native::CLOSURES.with(|n| n.set(n.get().max(self.m.closures.len())));
            native::HIGHEST.with(|n| n.set(n.get().max(self.m.high)));
        }
    }

    /// The function of the call in place at `pc` that record `number` is of, by the rows of the body
    /// that has it. The records in front of it are taken in.
    #[cold]
    #[inline(never)]
    fn in_place_there(&self, number: usize, pc: u32) -> Option<usize> {
        let calls = self.body.calls()?;
        let own = self.body_at(number);
        let around = self.m.frames.get(own..number)?;
        let within = around.windows(2).try_fold(0, |within, pair| {
            let [caller, called] = pair else {
                return None;
            };
            calls.at(within, caller.site, called.func as usize)
        });
        Some(calls.only_at(within?, pc)?.func)
    }

    /// The function that the builtin is given in the call `d` of record `number`, whose walk is
    /// in place ([`Machine::handed`]).
    ///
    /// Machine code runs in that record's function, and may have what this captures in registers
    /// of the processor. So the variables in here can be older ones. Nobody reads them: the frame
    /// it is for goes when the call that this one made is over ([`Host::carry`]), and machine
    /// code goes on. Where that stops itself its registers are home, and the frame is made anew.
    #[cold]
    #[inline(never)]
    fn handed_by(&mut self, number: usize, d: &DecodedInstr) -> Option<Value> {
        let innermost = self.m.frames.len().checked_sub(1)?;
        // It's asked of the frame on top.
        self.m.frames.set_innermost(number);
        let handed = self.m.handed(self.program, self.proto, d);
        self.m.frames.set_innermost(innermost);
        handed
    }

    /// Give the bodies the room there is for calls of their own, and that's more than
    /// it was if more registers have been opened since ([`Machine::room_for_calls`]).
    /// Otherwise a loop that the VM entered before would keep the old bound for as long
    /// as it runs. Each recursion in it that goes deeper would have the VM make a call
    /// there, and take in all the records up to that.
    #[inline(always)]
    fn show_room(&mut self, ctx: &mut NativeCtx) {
        let open = self.m.stack.capacity();
        if open != self.most.open {
            self.most.hears_of_more(open);
        }
        (ctx.top, ctx.top_end) = self.m.frames.room(self.number, self.most.records);
    }

    /// The body the host stands at came back with `stop`. Its steps and its
    /// nesting are counted, and the frame on top has the pc the bytecode goes
    /// on at: the body's own frame, or, where it stopped inside a call it has
    /// in place, that call's, which is made here. A [`Stop::Raised`] is the
    /// error the host kept, and a [`Stop::Defect`] an internal one.
    ///
    /// Not after a `Raised` by `run` or `again` are the steps counted: each
    /// took the context's count when it was called, and what the interpreter
    /// counted and set since is its own (the context is stale).
    /// After one by `quick` they are: `quick` runs one instruction that counts
    /// no step and takes nothing from the context, so what the body counted up
    /// to that instruction is in it, as at any other return.
    #[inline(always)]
    fn stopped(&mut self, ctx: &mut NativeCtx, stop: NativeStop) -> Result<BodyFlow, Fault> {
        // The VM has its registers now, with those of its calls in place.
        let regs = self.body.calls().map_or(0, |calls| calls.regs);
        let regs = regs.max(self.proto.reg_count);
        self.m.reaches(self.base.saturating_add(regs));
        // It stopped inside a call it has in place ([`NativeCtx::within`]).
        let inside = ctx.within != 0;
        if let Some(calls) = self.body.calls().filter(|calls| !calls.alone.is_empty()) {
            // (Where the function returns nobody reads them any more, but for what it gives.)
            let returns = |pc: u32| {
                let d = self.proto.code.get(pc as usize);
                matches!(d, Some(Some(d)) if d.op == Op::RET)
            };
            if inside || !matches!(stop, NativeStop::At(pc) if returns(pc)) {
                self.m.puts_into_cells(&calls.alone, self.base);
            }
        }
        let mut made = 0;
        let (NativeStop::At(pc) | NativeStop::Raised(pc) | NativeStop::Defect(pc)) = stop;
        // In front of a call of its own, too, it may have to let go of something and stop there. Where
        // the call is handed a function that nobody has made, the bytecode wants it then.
        let lacks_one = |calls: &native::Calls| calls.late(0, pc).next().is_some();
        if inside || self.body.calls().is_some_and(lacks_one) {
            // The frames of the calls it stopped in stay.
            made = self.go_inside(ctx, pc);
            ctx.within = 0;
        }
        let quick_raised = std::mem::take(&mut self.quick_raised);
        if !matches!(stop, NativeStop::Raised(_)) || quick_raised {
            self.absorb_ctx(ctx, pc);
        }
        let func = self.m.frames.last().map_or(0, |f| f.func as usize);
        match stop {
            NativeStop::At(pc) => {
                // The body left on a guess (decision 0008, sections 4
                // and 5): a failed guess of this body, counted at the
                // resume point it was entered at, after its steps were
                // counted above, as `again` counts one, and the mark
                // is cleared: out of line, so a stop without the
                // mark (a call, a return, a step the budget has not, a
                // frame the runtime took back) pays the read of the
                // bit, is no miss and counts nothing. A body that is
                // entered whatever its guesses do is not counted
                // against.
                if ctx.flags & NativeCtx::LEFT_ON_A_GUESS != 0 {
                    let (of, functions) = (self.function(), &self.program.functions);
                    let entered = (of, self.body, self.at);
                    let up_to_it = self.m.frames.len().saturating_sub(made);
                    let now = (up_to_it, self.m.interp.steps());
                    if self.native.left(functions, entered, (func, pc), now, ctx) {
                        self.program.closed_a_way(of, self.body);
                    }
                }
                if let Some(f) = self.m.frames.last_mut() {
                    f.pc = pc as usize;
                }
                Ok(match inside {
                    true => BodyFlow::Inside,
                    false => BodyFlow::At(pc as usize),
                })
            }
            NativeStop::Raised(pc) => {
                if let Some(f) = self.m.frames.last_mut() {
                    f.pc = pc as usize;
                }
                self.an_error_ended_it(pc, inside, quick_raised);
                if let Some(raised) = &mut self.raised {
                    // Of a builtin that machine code called: here is where.
                    if raised.span.is_none_or(|at| at == NOWHERE) {
                        raised.is_at(span_at(self.proto, pc));
                    }
                }
                Err(self.raised.take().unwrap_or_else(|| {
                    Box::new(
                        internal(format!(
                            "a native body returned Raised({pc}) with no error stored"
                        ))
                        .at(span_at(self.proto, pc)),
                    )
                }))
            }
            NativeStop::Defect(pc) => Err(Box::new(
                internal(format!(
                    "the native body of fn{func} found a register that is not of its proven type at pc {pc}: a defect in the compiler that built this program"
                ))
                .at(span_at(self.proto, pc)),
            )),
        }
    }

    /// An error ended the body at `pc`: of its own function or, where that's `inside`, of
    /// one that it has a call of in place. It's counted as a guess that failed
    /// ([`Native::missed`]) where it can come again in each turn of a loop: a `try` of the
    /// function takes it, or a function that the body called let it out. The body is left
    /// for it then and entered again behind the catch, which costs more than such a guess
    /// does.
    ///
    /// Any other error ends the call, and isn't counted. Where `again` ran the instruction
    /// it has counted a guess that failed, before anybody knew that this would raise: that
    /// is taken back.
    #[inline(never)]
    fn an_error_ended_it(&mut self, pc: u32, inside: bool, quick: bool) {
        let is_counted = std::mem::take(&mut self.again_raised);
        if self.patient {
            return;
        }
        // (`quick` calls no function.)
        let is_let_out = inside || (!quick && self.may_have_called(pc));
        let comes_again = is_let_out || self.m.catches(self.proto, pc as usize);
        let func = self.function();
        match (is_counted, comes_again) {
            (false, true) => {
                if self.native.missed(&self.program.functions, func, self.body, self.at) {
                    self.program.closed_a_way(func, self.body);
                }
            }
            (true, false) => self.native.takes_back_at(func, self.at),
            _ => {}
        }
    }

    /// Whether the instruction at `pc`, which raised, may have called a function of the
    /// script's: a `call` of one, or a method of what can have one or be handed one. The
    /// method of a null, a number or a text calls none, so there the error is the
    /// instruction's own: nothing was there to call.
    fn may_have_called(&self, pc: u32) -> bool {
        let Some(Some(d)) = self.proto.code.get(pc as usize) else {
            return false;
        };
        let regs = self.m.stack.get(self.base..).unwrap_or_default();
        let of = match d.op {
            Op::CALLF => return true,
            Op::CALL | Op::CALLM => regs.get(d.a as usize),
            Op::CALLM_L => {
                let first = self.proto.lists.get(d.c as usize).and_then(|list| list.first());
                first.and_then(|first| operand(regs, &self.proto.consts, *first))
            }
            _ => return false,
        };
        !matches!(
            of,
            Some(Value::Null | Value::Bool(_) | Value::Int(_) | Value::Float(_) | Value::Str(_))
        )
    }

    /// A guess missed at `d` in a run that has recordings: where one is
    /// open, the site's record is widened by the operands the
    /// instruction is about to be run on (decision 0008, section 7).
    /// The steps the body counted since the host last took its count
    /// are not the run's yet, and are handed over with it.
    ///
    /// Out of line, and marked cold: what `again` pays in a run that
    /// records nothing is the test for recordings.
    #[cold]
    #[inline(never)]
    fn report(&self, ctx: &NativeCtx, d: &DecodedInstr) {
        let uncounted = self.last_given.saturating_sub(ctx.steps_left).max(0) as u64;
        feedback::missed(
            self.m.interp,
            uncounted,
            self.program,
            self.proto,
            d,
            &self.m.stack,
            &self.m.cells,
            self.base,
        );
    }

    /// Make the frames of the calls in place the body is in
    /// ([`NativeCtx::within`]), the outermost first: what a call by index
    /// makes ([`quick_callf`]), with the registers as they lie. The innermost
    /// is on top then, and `proto` and `base` are its. How many it made.
    ///
    /// Each frame that has a call in place gets its nesting, from the pc of the call,
    /// and the innermost is in no loop as far as anybody knows
    /// ([`Self::is_at`]). The records may lie elsewhere than before, and the
    /// context says where.
    #[cold]
    #[inline(never)]
    fn go_inside(&mut self, ctx: &mut NativeCtx, pc: u32) -> usize {
        let mut made = 0;
        if let Some(calls) = self.body.calls() {
            let own = self.base;
            self.make_frames(calls, ctx.within, own, &mut made);
            self.make_functions(calls, (ctx.within, pc), own);
        }
        self.show_room(ctx);
        made
    }

    /// [`Self::go_inside`]'s frames, up to call `within`'s: `own` is where the
    /// body's registers start.
    fn make_frames(&mut self, calls: &native::Calls, within: u32, own: usize, made: &mut usize) {
        let Some(call) = calls.call(within) else {
            return;
        };
        self.make_frames(calls, call.within, own, made);
        self.make_functions(calls, (call.within, call.pc), own);
        let Some(target) = self.program.funcs.get(call.func) else {
            return;
        };
        // The body was entered with room for all of them
        // ([`Machine::has_room_in_place`]).
        let _ = self.m.interp.try_enter_call();
        let (tries, burns) = (self.m.tries.len(), self.m.burns.len());
        let mut depth = (0, 0);
        if let Some(caller) = self.m.frames.last_mut() {
            caller.pc = call.after;
            (caller.site, caller.nest) = (call.pc, self.proto.nest_at(call.pc as usize));
            let (calls, loops) = caller.depth();
            depth = (calls + 1, loops.saturating_add(caller.loops()));
            self.m.interp.loop_depth = depth.1;
        }
        let first = own.saturating_add(call.first);
        // A closure is held for as long as a frame runs it, as a call holds it
        // ([`quick_call`]): where the call finds it, below its registers. Of a function that
        // a builtin was to be given nobody has made one yet.
        let value = match call.by {
            native::By::Name => None,
            native::By::Value | native::By::Handed => {
                self.m.stack.get(own.saturating_add(call.holds)).cloned()
            }
            native::By::Builtin => self.m.written(self.program, call.func),
        };
        let closure = value
            .and_then(|value| Some(compiled_parts(&value, self.program)?.1))
            .flatten();
        let up = match closure {
            None => NO_UPVALUES,
            Some(f) => {
                self.m.closures.push(f);
                (self.m.closures.len() - 1) as u32
            }
        };
        // What the function gives a builtin goes to the walk.
        let extra = match call.by.is_a_builtin() {
            true => again::TO_WALK,
            false => 0,
        };
        let mut frame = Frame::new(call.func, first, extra, up, tries, burns);
        frame.set_depth(depth.0, depth.1);
        self.m.frames.push(frame);
        (self.proto, self.base) = (target, first);
        *made += 1;
    }

    /// The functions that nobody has made and that the frame on top has in registers, which is of
    /// call `within` and stands at `pc`: each is made there, or handed on, as the instructions
    /// in front of that pc would have. `own` is where the body's registers start.
    fn make_functions(&mut self, calls: &native::Calls, (within, pc): (u32, u32), own: usize) {
        for late in calls.late(within, pc) {
            let value = match late.is {
                native::Is::Made(func) => self.m.written(self.program, func),
                native::Is::From(from) => self.m.stack.get(own.saturating_add(from)).cloned(),
            };
            let slot = self.m.stack.get_mut(own.saturating_add(late.register));
            if let (Some(slot), Some(value)) = (slot, value) {
                overwrite(slot, value);
            }
        }
    }

    /// Give the body a fresh view of the context: `steps_left` set to
    /// what the interpreter has left, and `frame` to where the frame's
    /// `R(0)` is right now (the register stack may have grown).
    #[inline]
    fn refresh_ctx(&mut self, ctx: &mut NativeCtx) {
        let budget = self.body.given(native::budget_for(self.m.interp));
        // A share given anew at each such call would last a loop for ever that makes one
        // in every turn.
        let left = self.until.saturating_sub(self.m.interp.steps());
        let budget = budget.min(i64::try_from(left).unwrap_or(i64::MAX));
        ctx.steps_left = budget;
        self.last_given = budget;
        if let Some(ptr) = frame_r0(&mut self.m.stack, self.base) {
            ctx.frame = ptr;
        }
        self.show_room(ctx);
    }

    /// `R(A)` at `d.a` holds a compiled function of this program.
    #[inline]
    fn callee_is_this_program(&self, d: &DecodedInstr) -> bool {
        let at = self.base.saturating_add(d.a as usize);
        if !self.proto.plain {
            if let Some(Some(cell)) = self.m.cells.get(at) {
                return compiled_parts(&cell.borrow(), self.program).is_some();
            }
        }
        self.m
            .stack
            .get(at)
            .and_then(|v| compiled_parts(v, self.program))
            .is_some()
    }

    /// A call may be carried through to its return under this body: the
    /// stack has room for the VM's loop once more, and for the body it
    /// may enter.
    #[inline]
    fn may_carry(&self) -> bool {
        #[cfg(test)]
        if native::LEAVE_AT_CALLS.with(std::cell::Cell::get) {
            return false;
        }
        has_body_room()
    }

    /// Run the `call` `d` of this body's frame, whose callee is a
    /// compiled function of this program, to its return: what the VM's
    /// loop does at that instruction ([`Machine::call_here`]: the arity,
    /// the depth, the stack's ceiling, a typed entry or a new frame),
    /// and then that loop itself on the frames above this one until the
    /// callee has returned. A `callf` is carried the same way, by its
    /// own two ([`quick_callf`], [`Machine::callf_here`]). Its result is in the call's `R(A)` then, and
    /// this frame is on top again, at the instruction after the call.
    ///
    /// An error is the callee's to catch first, in any frame above this
    /// one, exactly as the VM's loop offers it. One that none of them
    /// takes leaves those frames and comes back here, raised at the
    /// call: the body returns it, and the frame it runs on is offered
    /// the error there, as it is at stage `b`.
    fn call_through(&mut self, d: &DecodedInstr) -> Result<(), Fault> {
        #[cfg(test)]
        native::CARRIED.with(|n| n.set(n.get() + 1));
        self.body.carries_a_call();
        let floor = self.m.frames.len();
        // Where an error the call itself raises is offered to the tries.
        if let Some(f) = self.m.frames.last_mut() {
            f.pc = d.pc as usize;
        }
        // The ordinary call is made as the fast loop makes it; any
        // other by the instruction's own code, with its errors.
        if d.op == Op::CALLF {
            let made = self.proto.plain
                && quick_callf(&mut *self.m, self.program, self.base, d).is_some();
            if !made {
                self.m.callf_here(self.program, self.proto, d, self.base)?;
            }
        } else {
        let made =
            self.proto.plain && quick_call(&mut *self.m, self.program, self.base, d).is_some();
        if !made && !self.m.call_here(self.program, self.proto, d, self.base)? {
            // `run` looked before it asked: the register holds a
            // compiled function of this program.
            return Err(Box::new(
                internal("a body's `run` carried a call of what is not a function".to_string())
                    .at(span_at(self.proto, d.pc)),
            ));
        }
        }
        // A typed entry has returned already, with no frame made.
        self.run_down_to(floor, None)
    }

    /// The function's instructions from `from`, for as long as the pc stays
    /// below `to` and not below `from`: what [`Host::run`] is, but for the
    /// context.
    fn run_range(&mut self, from: u32, to: u32) -> NativeStop {
        let (from, to) = (from as usize, to as usize);
        let mut pc = from;
        // The registers of the calls that the body has in place lie above those of its
        // function, and one may hold what nobody reads again. A function that is called from
        // here may lie over it, and be a body, which takes its registers for empty.
        if let Some(calls) = self.body.calls() {
            let own = self.own.map_or(self.base, |inside| inside.base);
            self.m.reaches(own.saturating_add(calls.regs));
        }
        loop {
            // The pc left the range, by its end or back past its start:
            // stop At the new pc. What lies outside the range is the
            // body's to run, or to hand over again.
            if pc < from || pc >= to {
                break;
            }
            let Some(Some(d)) = self.proto.code.get(pc) else {
                // Past the function, a wide's second word, or an invalid
                // pc: stop At the pc, the driver sees it.
                break;
            };
            // What a call is made with lies up to there.
            let lies = lies_from(d, self.proto);
            if let Some((_, end)) = lies {
                self.m.reaches(self.base.saturating_add(end));
            }
            let Some(ran) = self.run_one(d, pc, (from, to)) else {
                break;
            };
            // Machine code goes on behind it, or whoever called the body does.
            // Whichever way it ran, and whatever it called, nothing of that is left.
            if let Some((first, _)) = lies {
                self.m.leave_nothing_from(self.base.saturating_add(first));
            }
            match ran {
                Ok(next) => pc = next,
                Err((e, at)) => {
                    self.raised = Some(e);
                    return NativeStop::Raised(u32::try_from(at).unwrap_or(u32::MAX));
                }
            }
        }
        NativeStop::At(pc as u32)
    }

    /// The instruction `d` at `pc`, and those after it that the fast loop runs with
    /// it inside of `from..to`: the pc to go on at, or an error with the pc it was
    /// raised at. `None`, with nothing done, where it is not this frame's to run
    /// here.
    #[inline(always)]
    fn run_one(
        &mut self,
        d: &DecodedInstr,
        pc: usize,
        (from, to): (usize, usize),
    ) -> Option<Result<usize, (Fault, usize)>> {
        let next = pc.saturating_add(d.width as usize);
        match d.op {
            // What ends the frame is the VM's own loop's to run.
            Op::RET | Op::TAILCALL => return None,
            // A call of a compiled function of this program is
            // carried through to its return, on frames above this
            // one. Where the stack has no room for the VM's loop
            // once more, `run` stops At the call instead, and the
            // VM's own loop makes it: the body is told either way.
            // A `callf` is always such a call: its callee is in the
            // instruction, and `R(A)` is not looked at.
            Op::CALL | Op::CALLF if d.op == Op::CALLF || self.callee_is_this_program(d) => {
                if !self.may_carry() {
                    return None;
                }
                let carried = self.call_through(d);
                return Some(carried.map(|()| next).map_err(|e| (e, pc)));
            }
            _ => {}
        }
        // The VM's fast loop first, as in a function without a body:
        // it comes back at the first instruction it does not run, or
        // where the pc leaves the range.
        #[cfg(test)]
        let fast = self.proto.plain || !CELLS_GENERAL.with(std::cell::Cell::get);
        #[cfg(not(test))]
        let fast = true;
        if fast && !self.proto.lines().stop(pc) {
            match self.m.run_fast_inside(self.proto, pc, self.base, from, to) {
                // It went on: the range and the instruction it
                // stands at are looked at again.
                Ok(next) if next != pc => {
                    #[cfg(test)]
                    beside(self.proto, 1);
                    return Some(Ok(next));
                }
                // It does not run this one: the general path does.
                Ok(_) => {}
                Err(e) => {
                    // The loop left the frame's pc at the instruction.
                    let at = self.m.frames.last().map_or(pc, |f| f.pc);
                    return Some(Err((e, at)));
                }
            }
        }
        // The frame's pc is where an error raised by this
        // instruction is offered to the tries.
        if let Some(f) = self.m.frames.last_mut() {
            f.pc = pc;
        }
        // A method of a map is a call as well, on frames above this one.
        let is_method = matches!(d.op, Op::CALLM | Op::CALLM_L);
        if is_method && self.proto.plain && self.may_carry() {
            let floor = self.m.frames.len();
            let made = method_of_a_map(&mut *self.m, self.program, self.proto, self.base, d)
                .and_then(|of| quick_method(&mut *self.m, self.program, of, d));
            if made.is_some() {
                let carried = self.run_down_to(floor, None);
                return Some(carried.map(|()| next).map_err(|e| (e, pc)));
            }
        }
        let span = self.proto.spans.get(pc).copied().unwrap_or_default();
        let flow = self
            .m
            .step_for_body(self.program, self.proto, d, self.base, span);
        Some(match flow {
            Ok(Flow::Next(next)) => Ok(next),
            // A `steps` found a recording open or asked for, and left
            // the frame on top as it was: the range goes on. The
            // recording waits for the driver under this body.
            Ok(Flow::Switched) if d.op == Op::STEPS => Ok(next),
            Ok(Flow::Return(_)) | Ok(Flow::Switched) | Ok(Flow::Behind) => {
                // 2.3: `run` runs no instruction that can do this.
                // That it did is an internal error, kept and raised.
                let what = format!(
                    "`run` saw a flow out of an instruction it does not run (pc {pc})"
                );
                Err((Box::new(internal(what).at(span)), pc))
            }
            Err(e) => Err((e, pc)),
        })
    }

    /// Run the frames above the first `floor` ones until all of them have
    /// returned, or an error none of them takes has left them all. `just_at` as
    /// [`Machine::run_frame_code`] has it.
    fn run_down_to(&mut self, floor: usize, mut just_at: Option<usize>) -> Result<(), Fault> {
        while self.m.frames.len() > floor {
            match self.m.run_frame_code(self.program, floor, just_at.take()) {
                // A return brought the stack back down to this frame.
                Ok(None) => break,
                // Only a run's first frame returns out of the loop, and
                // that one is below every body.
                Ok(Some(_)) => {
                    let what = "a call under a body returned out of the run";
                    return Err(Box::new(internal(what.to_string())));
                }
                Err(e) => self.m.unwind_above(self.program, e, floor)?,
            }
        }
        Ok(())
    }
}

impl<'p> $Host<'_, '_, 'p> {
    /// Register `r` of the body's frame, to write.
    #[inline(always)]
    fn slot(&mut self, r: u32) -> Option<&mut Value> {
        self.m.stack.get_mut(self.base.checked_add(r as usize)?)
    }

    /// Registers `dst` and `src` of the body's frame, the first to
    /// write and the second to read. None when they are one register:
    /// that is the fast path's own function's to run.
    #[inline(always)]
    fn two(&mut self, dst: u32, src: u32) -> Option<(&mut Value, &Value)> {
        let d = self.base.checked_add(dst as usize)?;
        let s = self.base.checked_add(src as usize)?;
        match d.cmp(&s) {
            std::cmp::Ordering::Less => {
                let (low, high) = self.m.stack.split_at_mut_checked(s)?;
                Some((low.get_mut(d)?, high.first()?))
            }
            std::cmp::Ordering::Greater => {
                let (low, high) = self.m.stack.split_at_mut_checked(d)?;
                Some((high.first_mut()?, low.get(s)?))
            }
            std::cmp::Ordering::Equal => None,
        }
    }

    /// `getup A, B` and `cellget A, B`, as the fast path runs them. A call in
    /// place has no frame here to say what its closure is
    /// ([`Host::quick_in`]).
    #[inline(always)]
    fn quick_upvalue(&mut self, w: Word) -> Option<()> {
        let frame = self.m.frames.last()?;
        let up = frame.up;
        if up == NO_UPVALUES || frame.base != self.base {
            return None;
        }
        let slot = self
            .m
            .stack
            .get_mut(self.base.checked_add(w.a() as usize)?)?;
        let from = captures_of(self.m.closures.get(up as usize)?);
        overwrite(slot, from.get(w.b() as usize)?.read()?);
        Some(())
    }

    /// `getfield A, B, K`, as the fast path runs it. But a map from data that nobody asked for
    /// its shape yet gets it here, where the fast path leaves that to the general one. Native
    /// code would be left for each such map, as if a guess had failed.
    #[inline(always)]
    fn quick_getfield(&mut self, ctx: &mut NativeCtx, at: usize, w: Word) -> Option<()> {
        let proto = self.proto;
        let (slot, object) = self.two(w.a(), w.b())?;
        let Value::Map(object) = object else {
            return None;
        };
        let map = object.try_borrow().ok()?;
        let site = proto.sites.get(at)?;
        // A map of the site's shape is a row: its field by the place.
        if let Some(i) = shaped(&map, site) {
            copy_into(slot, map.field(i)?);
            return Some(());
        }
        let map = if map.shape() == shape::NONE && map.is_unasked() {
            drop(map);
            ask_for_shape(object);
            object.try_borrow().ok()?
        } else {
            map
        };
        let found = field_elsewhere(proto, at, &map, w.c())?;
        ctx.ways = proto.ways.start();
        copy_into(slot, found);
        Some(())
    }

    /// `setfield A, K, C` for a field the map has, as the fast path
    /// runs it.
    #[inline(always)]
    fn quick_setfield(&mut self, ctx: &mut NativeCtx, at: usize, w: Word) -> Option<()> {
        let proto = self.proto;
        let regs = self.m.stack.get(self.base..)?;
        let Value::Map(map) = regs.get(w.a() as usize)? else {
            return None;
        };
        let value = regs.get(w.c() as usize)?;
        let mut map = map.plain_mut()?;
        let site = proto.sites.get(at)?;
        let Some(i) = shaped(&map, site) else {
            // One from data gets its shape, as in `quick_getfield`.
            if map.shape() == shape::NONE {
                map.read_by_name();
            }
            let written = write_elsewhere(proto, at, &mut map, w.b(), value);
            ctx.ways = proto.ways.start();
            drop(map);
            drop(written?);
            return Some(());
        };
        copy_into(map.field_mut(i)?, value);
        Some(())
    }

    /// `getindex A, B, C` for a list and an int it has an element at, and
    /// for a map and a text it has, as the fast path runs it. And for a text and
    /// an int ([`Host::quick_letter`]).
    #[inline(always)]
    fn quick_getindex(&mut self, ctx: &mut NativeCtx, at: usize, w: Word) -> Option<()> {
        let by = self.m.stack.get(self.base.checked_add(w.c() as usize)?)?;
        if let Value::Str(key) = by {
            let Value::Map(map) = self.m.stack.get(self.base.checked_add(w.b() as usize)?)? else {
                return None;
            };
            let at = map.try_borrow().ok()?.get_index_of(key)?;
            // Copied from where it lies to the register, in one piece: by way
            // of a value of this function's own it was written in two and read
            // in one, and the processor waits for that.
            let (slot, Value::Map(map)) = self.two(w.a(), w.b())? else {
                return None;
            };
            copy_into(slot, map.try_borrow().ok()?.value_at(at)?);
            return Some(());
        }
        let Value::Int(i) = by else {
            return None;
        };
        let i = *i;
        let (slot, object) = self.two(w.a(), w.b())?;
        let Value::List(list) = object else {
            return self.quick_letter(ctx, at, w, i);
        };
        let at = usize::try_from(i).ok()?;
        overwrite(slot, list.item(at)?);
        Some(())
    }

    /// `getindex A, B, C` for a text and the character it has at `i`. Machine code
    /// reads that by itself once it knows where the characters lie
    /// ([`NativeCtx::letters`]), and that the text has one byte for each, which it
    /// is asked here.
    #[inline(never)]
    fn quick_letter(&mut self, ctx: &mut NativeCtx, at: usize, w: Word, i: i64) -> Option<()> {
        // What `s[i] += v` does with the character is an error that says so.
        if reads_to_store(self.proto, at + 1) {
            return None;
        }
        let of = self.m.stack.get(self.base.checked_add(w.b() as usize)?)?;
        let Value::Str(text) = of else {
            return None;
        };
        // A long text is read whole only for a character far in it. To read a
        // short one takes less than to come here once more.
        if text.len() <= SHORT {
            Text::is_one_byte(text);
        }
        let found = char_at(text, i)?;
        *self.m.stack.get_mut(self.base.checked_add(w.a() as usize)?)? = found;
        // From here on, for this body and for every one that is entered.
        ctx.letters = crate::value::letters();
        self.program.letters.set(ctx.letters);
        Some(())
    }

    /// `setindex A, B, C` for a map and a text, as the fast path's second
    /// tier runs it.
    #[inline(always)]
    fn quick_setindex(&mut self, w: Word) -> Option<()> {
        let regs = self.m.stack.get(self.base..)?;
        let (Value::Map(map), Value::Str(key)) = (regs.get(w.a() as usize)?, regs.get(w.b() as usize)?)
        else {
            return None;
        };
        let value = regs.get(w.c() as usize)?.copy();
        // The map is let go of before what it held is dropped.
        let old = map.plain_mut()?.set(key, value);
        drop(old);
        Some(())
    }

    /// `loadk A, Bx`, as the fast path runs it.
    #[inline(always)]
    fn quick_constant(&mut self, w: Word) -> Option<()> {
        let proto = self.proto;
        copy_into(self.slot(w.a())?, proto.consts.get(Operands::bx(w) as usize)?);
        Some(())
    }

    /// The function of call in place `within`, and where its registers start;
    /// `None` when the body has no such call.
    #[inline(always)]
    fn inside(&self, within: u32) -> Option<(&'p Proto, usize)> {
        let call = self.body.calls()?.call(within)?;
        let target = self.program.funcs.get(call.func)?;
        Some((target, self.base.checked_add(call.first)?))
    }

    /// [`Host::quick`] for the function the host stands in. Part of both of
    /// its callers, with the small parts it asks: it is what machine code asks
    /// for most, and one function each.
    #[inline(always)]
    fn quick_here(&mut self, ctx: &mut NativeCtx, pc: u32) -> u32 {
        let at = pc as usize;
        // The fast path's own code, on registers that carry no cell: an
        // instruction that names one that does is not run here.
        if self.proto.lines().stop(at) {
            return 0;
        }
        let Some(w) = self.proto.words.get(at).copied() else {
            return 0;
        };
        // What a body asks for most, each in a few instructions of its
        // own: the fast path's arm for it, without the loop's function
        // around it (whose frame is the price of every arm it holds).
        let done = match w.op() {
            byte::GETUP | byte::CELLGET => self.quick_upvalue(w),
            byte::GETFIELD => self.quick_getfield(ctx, at, w),
            byte::SETFIELD => self.quick_setfield(ctx, at, w),
            byte::GETINDEX => self.quick_getindex(ctx, at, w),
            byte::SETINDEX => self.quick_setindex(w),
            byte::LOADK => self.quick_constant(w),
            // What only the fast path's second tier runs goes straight
            // to it.
            byte::CALLB
            | byte::CALLM
            | byte::INTERP
            | byte::NEWLIST
            | byte::NEWMAP
            | byte::APPENDLIST
            | byte::INSERTMAP
            | byte::CALLB_L
            | byte::CALLM_L
            | byte::INTERP_L
            | byte::LISTOF
            | byte::MAPOF
            | byte::ITERPREP => return self.quick_second(at),
            _ => return self.quick_rest(at),
        };
        match done {
            Some(()) => 1,
            // The arm's uncommon case may still be the fast path's.
            None => self.quick_rest(at),
        }
    }

    /// [`Host::quick`] for an instruction of the fast path's second
    /// tier alone (a builtin or a method called, a string built, a list
    /// or a map made or added to): that tier's function, without the
    /// first tier's in front of it.
    ///
    /// On the registers the fast loop itself takes: its [`Window`] where
    /// the stack holds one and the instruction is of one word, so machine
    /// code and the loop run one instance of the tier, the one with no
    /// check at a register and its small parts made part of it. A list
    /// form reads its list's registers with a check there too.
    #[inline(always)]
    fn quick_second(&mut self, at: usize) -> u32 {
        let Some(Some(d)) = self.proto.code.get(at) else {
            return 0;
        };
        let (interp, proto) = (&mut *self.m.interp, self.proto);
        let Some(regs) = self.m.stack.get_mut(self.base..) else {
            return 0;
        };
        let done = match regs.first_chunk_mut() {
            Some(w) if !d.wide => second_tier::<Window>(w, interp, proto, at, d.op as u8),
            _ => fast_call(regs, interp, proto, d),
        };
        match done {
            Some(Ok(_)) => 1,
            Some(Err(e)) => {
                if let Some(frame) = self.m.frames.last_mut() {
                    frame.pc = at;
                }
                self.raised = Some(e);
                self.quick_raised = true;
                2
            }
            None => 0,
        }
    }

    /// [`Host::quick`] for `closure` ([`quick_closure`]). In a call in place
    /// the frame on top is the body's and not the function's that makes it
    /// ([`Host::quick_in`]): what that function captured cannot be handed on
    /// from there, and a closure that captures it is not made here.
    fn quick_function(&mut self, d: &DecodedInstr) -> Option<()> {
        let is_own = (self.m.frames.last()).is_some_and(|frame| frame.base == self.base);
        if !is_own {
            let child = *self.proto.children.get(d.b_u as usize)?;
            let ups = &self.program.heads.get(child)?.upvalues;
            if ups.iter().any(|up| up.kind != UpvalKind::ParentLocal) {
                return None;
            }
        }
        quick_closure(self.m, self.program, self.proto, self.base, d)
    }

    /// [`Host::quick`] for every other instruction, and for the
    /// uncommon cases of those above: the fast path's own function,
    /// both its tiers. Out of line: its frame is large, and the arms
    /// above must not pay for it.
    #[inline(never)]
    fn quick_rest(&mut self, at: usize) -> u32 {
        let Some(Some(d)) = self.proto.code.get(at) else {
            return 0;
        };
        if !quick_runs(d.op) {
            return 0;
        }
        if d.op == Op::CLOSURE {
            return u32::from(self.quick_function(d).is_some());
        }
        let Machine {
            interp,
            stack,
            frames,
            closures,
            ..
        } = &mut *self.m;
        let interp: &mut Interp = interp;
        // The frame on top is the body's: a call it carried has
        // returned by the time it asks for anything.
        let Some(frame) = frames.last_mut() else {
            return 0;
        };
        // In a call in place it is not its function's, which captured what
        // nobody can name here ([`Host::quick_in`]).
        let ups = match frame.base == self.base {
            true => captured(closures, frame),
            false => &[],
        };
        let Some(regs) = stack.get_mut(self.base..) else {
            return 0;
        };
        match fast_one(regs, interp, frame, self.proto, d, ups) {
            Some(Ok(_)) => 1,
            Some(Err(e)) => {
                // As the fast loop leaves it: the frame's pc is where
                // the error is offered to the tries.
                frame.pc = at;
                self.raised = Some(e);
                self.quick_raised = true;
                2
            }
            None => 0,
        }
    }
}
    };
}

body_host!(BodyHost, Bodied);

/// `*slot = value.clone()`, without the call that drops the old value when
/// it owns nothing ([`overwrite`]).
#[inline(always)]
fn copy_into(slot: &mut Value, value: &Value) {
    overwrite(slot, value.copy());
}

/// The body a host was made for: the record of its call, the build of native
/// code it is of, and the resume point the VM entered it at.
#[derive(Clone, Copy)]
struct Entry<'p> {
    number: usize,
    runs: (&'p Native, &'p BodyEntry, u32),
}

/// At a start there is a place each for the registers of so many calls. Some systems count
/// what a process could write to as if it had it.
const AT_FIRST: usize = 1024;
/// And for so many where a machine runs a function for a builtin that another machine has called.
/// A recursion that goes by `map` has such a machine for each of its levels, and there can be
/// two thousand: with as many places as the first one has they'd count for 32 GB.
const AT_FIRST_INSIDE: usize = 8;
/// With fewer places than this left a machine asks for more.
const FEW: usize = 4;

/// For how many calls there is a place, where so many registers are open and those of
/// whoever makes the calls go up to `end`.
#[inline(always)]
fn places(open: usize, end: usize) -> usize {
    open.saturating_sub(end) / layout::REGISTERS as usize
}

/// How many records there may be in all while a body runs that the VM entered
/// ([`Machine::room_for_calls`]).
#[derive(Clone, Copy)]
struct Most {
    /// So many.
    records: usize,
    /// How many there were when it was entered, and where its registers end.
    there: usize,
    end: usize,
    /// So many at the most, whatever room there is for registers: so many calls may
    /// nest, and so many bodies does the machine's own stack have room for.
    nest: usize,
    /// How many registers were open when this was found.
    open: usize,
}

impl Most {
    /// The same where so many registers are open.
    ///
    /// Each call is taken to need a whole place, from the registers of the body on that the
    /// VM entered. However few the calls took that came to the bound, the next ones may
    /// be of another function.
    #[inline(always)]
    fn with(self, open: usize) -> Most {
        let places = places(open, self.end).saturating_sub(1);
        Most {
            records: self.nest.min(self.there.saturating_add(places)),
            open,
            ..self
        }
    }

    #[cold]
    #[inline(never)]
    fn hears_of_more(&mut self, open: usize) {
        *self = self.with(open);
    }
}

/// A body's host as the loader calls it ([`Host`]): made for each
/// machine that enters bodies, as [`body_host`] is, and for its reason.
#[rustfmt::skip]
macro_rules! body_host_helpers {
    ($Host:ident) => {
impl Host for $Host<'_, '_, '_> {
    type Value = Value;

    #[inline(never)]
    fn stand(&mut self, ctx: &mut NativeCtx) {
        let Some(number) = self.m.frames.number_of(ctx.top) else {
            return;
        };
        if self.made.is_some() {
            self.has_its_record();
            if number == self.number {
                return;
            }
        }
        let known = self.m.frames.len();
        if !self.m.frames.set_innermost(number) {
            return;
        }
        #[cfg(test)]
        native::TAKEN_IN.with(|n| n.set((n.get().0 + 1, n.get().1)));
        let new = self.m.frames.iter().rev().take_while(|f| f.called_at().is_some());
        let first = number + 1 - new.count();
        // The calls that ended since let go of the closures they ran. (A call of
        // a function that captured nothing holds none. Nothing else is left of one:
        // machine code calls no function that has a burn or records of its tries,
        // and an error that waits in a `finally` is gone before the function ends.)
        let ended = self.m.frames.ever(first, known).iter();
        if let Some(ended) = { ended }.find(|f| f.up != NO_UPVALUES) {
            self.m.closures.truncate(ended.up as usize);
        }
        // The calls that were made since, the outermost first: each is a call
        // of the function of the one before.
        for made in first..=number {
            let is_there = |f: &Frame| f.marks & HERE != 0;
            if !self.m.frames.get(made - 1).is_some_and(is_there) {
                self.stand_at(made - 1);
            }
            self.take_in(made);
        }
        self.stand_at(number);
    }

    /// The call is carried as [`BodyHost::call_through`] carries one, but that
    /// its frame is made and its body has begun: the VM's loop goes on where
    /// that stopped. The host stands at the call's record, and when it is over
    /// at the one of the body that made it.
    #[cold]
    #[inline(never)]
    fn carry(&mut self, ctx: &mut NativeCtx, stop: NativeStop) -> NativeStop {
        let floor = self.number;
        // A method's value was put below its registers for this call alone. The VM's
        // return takes it away, and an error doesn't.
        let frame = self.m.frames.get(floor);
        let is_method = frame.is_some_and(|frame| frame.extra & TO_REGISTER != 0);
        let above = self.base.saturating_sub(usize::from(is_method));
        let ended = match self.stopped(ctx, stop) {
            // The instruction the body stopped at is the VM's to run before
            // the body is entered again.
            Ok(_) => {
                let at = self.m.frames.last().map(|f| f.pc);
                self.run_down_to(floor, at)
            }
            Err(e) => {
                let taken = self.m.unwind_above(self.program, e, floor);
                taken.and_then(|()| self.run_down_to(floor, None))
            }
        };
        let (pc, site) = self.m.frames.last().map_or((0, 0), |f| (f.pc, f.site));
        // The frames of the calls in place that this one was made in are gone
        // with it, and so are the closures they ran: nobody else would let go of
        // them ([`Host::stand`] looks at the frames there are). The host stands at
        // the body's own.
        let own = self.body_at(floor.saturating_sub(1));
        let in_place = self.m.frames.get(own.saturating_add(1)..);
        let ran = in_place.unwrap_or_default().iter().map(|frame| frame.up);
        if let Some(first) = { ran }.find(|up| *up != NO_UPVALUES) {
            self.m.closures.truncate(first as usize);
        }
        let is_there = self.m.frames.set_innermost(own);
        debug_assert!(is_there, "the body has its record");
        self.stand_at(own);
        self.m.leave_nothing_from(above);
        // After an error too: the body returns, and whoever called it looks for
        // its own record where the context says.
        self.refresh_ctx(ctx);
        match ended {
            Ok(()) => NativeStop::At(pc as u32),
            Err(e) => {
                self.raised = Some(e);
                NativeStop::Raised(site)
            }
        }
    }

    fn run(&mut self, ctx: &mut NativeCtx, from: u32, to: u32) -> NativeStop {
        // 2.3: count what the body took, and sync the frame's nesting.
        self.absorb_ctx(ctx, from);
        #[cfg(test)]
        self.makes_lists_plain();
        let stop = self.run_range(from, to);
        // 2.3: write steps_left and frame to the context again. After an
        // error too: the body returns, and whoever called it looks for its own
        // record where the context says.
        self.refresh_ctx(ctx);
        stop
    }

    fn again(&mut self, ctx: &mut NativeCtx, pc: u32) -> NativeStop {
        let at = pc as usize;
        let Some(Some(d)) = self.proto.code.get(at) else {
            return NativeStop::At(pc);
        };
        // `At(pc)` says "nothing ran", so an instruction that can go on
        // at its own pc is never run here: the VM's loop runs it.
        if jump_target(d) == Some(at) {
            self.absorb_ctx(ctx, pc);
            self.refresh_ctx(ctx);
            return NativeStop::At(pc);
        }
        // The miss is reported to the observer (decision 0008, section
        // 7): in a run that has recordings, and written where one is
        // open. The operands are in the frame, as the instruction is
        // about to find them, whoever runs it: this host, or the
        // bytecode where the count below gives the resume point up.
        if self.m.interp.recordings.is_some() {
            self.report(ctx, d);
        }
        if !self.patient {
            // The steps the body counted up to this instruction are its
            // own before the failure is set against them.
            self.absorb_ctx(ctx, pc);
            let func = self.function();
            if self.native.missed(&self.program.functions, func, self.body, self.at) {
                // The guesses of this body keep failing: the bytecode
                // has the frame back, and the body is not entered at
                // that resume point again.
                self.program.closed_a_way(func, self.body);
                self.refresh_ctx(ctx);
                return NativeStop::At(pc);
            }
        }
        let stop = self.run(ctx, pc, pc.saturating_add(d.width));
        self.again_raised = matches!(stop, NativeStop::Raised(_));
        stop
    }

    fn list(&mut self, ctx: &mut NativeCtx, reg: u32) -> bool {
        let i = self.base.saturating_add(reg as usize);
        // Must carry no cell.
        if let Some(Some(_)) = self.m.cells.get(i) {
            return false;
        }
        let Some(Value::List(list)) = self.m.stack.get(i) else {
            return false;
        };
        // try_borrow_mut: refuse a list that is already borrowed.
        let mut v = match list.try_borrow_mut() {
            Ok(v) => v,
            Err(_) => return false,
        };
        let ptr = v.as_mut_ptr() as u64;
        let len = v.len() as u64;
        drop(v);
        ctx.left = ptr;
        ctx.right = len;
        true
    }

    fn push(&mut self, _ctx: &mut NativeCtx, list: u32, value: u32, dst: u32) -> bool {
        let (list, to) = (list as usize, dst as usize);
        let is_constant = value & PUSH_CONSTANT != 0;
        let value_moves = value & (PUSH_CONSTANT | PUSH_SHARED) == 0;
        let from = (value & !(PUSH_CONSTANT | PUSH_SHARED)) as usize;
        // A register that carries a cell is read and written through
        // it: the interpreter's. A constant's number is none.
        if !self.proto.plain {
            let cell = |r: usize| matches!(self.m.cells.get(self.base + r), Some(Some(_)));
            let written = dst != PUSH_NOWHERE && cell(to);
            if cell(list) || written || (!is_constant && cell(from)) {
                return false;
            }
        }
        let proto = self.proto;
        let Some(regs) = self.m.stack.get_mut(self.base..) else {
            return false;
        };
        if dst != PUSH_NOWHERE && to >= regs.len() {
            return false;
        }
        let v = match value_moves {
            true => (regs.get_mut(from)).map(|slot| std::mem::replace(slot, Value::Null)),
            false if is_constant => proto.consts.get(from).cloned(),
            false => regs.get(from).cloned(),
        };
        let Some(v) = v else {
            return false;
        };
        // What the list's own `push` does with one value. A list
        // something is walking is the interpreter's to answer for.
        let list_of = |held: Option<&Value>, v: Value| match held {
            Some(Value::List(items)) => items.push_item(v),
            _ => Err(v),
        };
        if let Err(v) = list_of(regs.get(list), v) {
            // Nothing is changed: a value that moved is where it was.
            match regs.get_mut(from).filter(|_| value_moves) {
                Some(slot) => std::mem::forget(std::mem::replace(slot, v)),
                None => release(v),
            }
            return false;
        }
        // `list.push(v)` is the list: the call's register holds it.
        if dst != PUSH_NOWHERE && to != list {
            if let Some(held) = regs.get(list).cloned() {
                if let Some(slot) = regs.get_mut(to) {
                    overwrite(slot, held);
                }
            }
        }
        true
    }

    fn copy(&mut self, _ctx: &mut NativeCtx, dst: u32, src: u32) -> bool {
        let (dst, src) = (
            self.base.saturating_add(dst as usize),
            self.base.saturating_add(src as usize),
        );
        if !self.proto.plain
            && [dst, src]
                .iter()
                .any(|i| matches!(self.m.cells.get(*i), Some(Some(_))))
        {
            return false;
        }
        let Some(v) = self.m.stack.get(src).cloned() else {
            return false;
        };
        match self.m.stack.get_mut(dst) {
            Some(slot) => {
                *slot = v;
                true
            }
            None => false,
        }
    }

    fn clear(&mut self, _ctx: &mut NativeCtx, reg: u32) -> bool {
        let reg = self.base.saturating_add(reg as usize);
        if !self.proto.plain && matches!(self.m.cells.get(reg), Some(Some(_))) {
            return false;
        }
        match self.m.stack.get_mut(reg) {
            Some(slot) => {
                *slot = Value::Null;
                true
            }
            None => false,
        }
    }

    fn fields(&mut self, ctx: &mut NativeCtx, reg: u32) -> bool {
        let i = self.base.saturating_add(reg as usize);
        // Must carry no cell.
        if let Some(Some(_)) = self.m.cells.get(i) {
            return false;
        }
        let Some(Value::Map(map)) = self.m.stack.get(i) else {
            return false;
        };
        // try_borrow_mut: refuse a map that is already borrowed.
        let Ok(mut entries) = map.try_borrow_mut() else {
            return false;
        };
        // The values lie in one block, one after the other: the first one's
        // address and what a site knows of the shape ([`learn`]) place every
        // one of them.
        let Some((shape, first)) = entries.record_mut() else {
            return false;
        };
        ctx.left = first as *mut Value as u64;
        ctx.right = u64::from(shape);
        true
    }

    fn quick(&mut self, ctx: &mut NativeCtx, pc: u32) -> u32 {
        self.quick_here(ctx, pc)
    }

    #[cold]
    #[inline(never)]
    fn step_in(&mut self, ctx: &mut NativeCtx, pc: u32) -> bool {
        if self.inside(ctx.within).is_none() {
            return false;
        }
        let (proto, base, within) = (self.proto, self.base, ctx.within);
        let made = self.go_inside(ctx, pc);
        self.own = Some(Inside {
            proto,
            base,
            within,
            pc,
            made,
        });
        true
    }

    #[cold]
    #[inline(never)]
    fn step_out(&mut self, ctx: &mut NativeCtx) {
        let Some(inside) = self.own.take() else {
            return;
        };
        for _ in 0..inside.made {
            if let Some(ended) = self.m.frames.pop() {
                self.m.release(&ended);
            }
        }
        (self.proto, self.base) = (inside.proto, inside.base);
        // Machine code has null in the registers of functions that nobody has made, and lets go of
        // nothing there.
        if let Some(calls) = self.body.calls() {
            let mut at = Some((inside.within, inside.pc));
            while let Some((within, pc)) = at {
                for late in calls.late(within, pc) {
                    let slot = self.m.stack.get_mut(self.base.saturating_add(late.register));
                    slot.map(|slot| overwrite(slot, Value::Null));
                }
                at = calls.call(within).map(|call| (call.within, call.pc));
            }
        }
        self.refresh_ctx(ctx);
    }

    /// The function and its registers stand as if a frame of it were on top.
    /// None is made: what `quick` runs asks one for nothing but what its closure
    /// captured, and an error is placed when the body returns it. The frame on
    /// top is the body's own, so an instruction that names a captured variable
    /// is not run here.
    fn quick_in(&mut self, ctx: &mut NativeCtx, pc: u32) -> u32 {
        let Some((target, base)) = self.inside(ctx.within) else {
            return 0;
        };
        let own = (self.proto, self.base);
        (self.proto, self.base) = (target, base);
        let done = self.quick_here(ctx, pc);
        (self.proto, self.base) = own;
        done
    }

    fn take(&mut self, _ctx: &mut NativeCtx, dst: u32, value: Value) -> bool {
        let i = self.base.saturating_add(dst as usize);
        // A register that carries a cell is written through it.
        if !self.proto.plain && matches!(self.m.cells.get(i), Some(Some(_))) {
            return false;
        }
        match self.m.stack.get_mut(i) {
            Some(slot) => {
                overwrite(slot, value);
                true
            }
            None => false,
        }
    }

    fn look(&mut self, ctx: &mut NativeCtx, value: &Value) -> NativeItem {
        // What something else holds is refused, as `fields` and `list`
        // refuse it.
        match value {
            Value::Map(map) => {
                let Ok(mut entries) = map.try_borrow_mut() else {
                    return NativeItem::Neither;
                };
                let Some((shape, first)) = entries.record_mut() else {
                    return NativeItem::Neither;
                };
                ctx.left = first as *mut Value as u64;
                ctx.right = u64::from(shape);
                NativeItem::Map
            }
            Value::List(items) => {
                let Ok(mut items) = items.try_borrow_mut() else {
                    return NativeItem::Neither;
                };
                ctx.left = items.as_mut_ptr() as u64;
                ctx.right = items.len() as u64;
                NativeItem::List
            }
            _ => NativeItem::Neither,
        }
    }

    fn captured(&mut self, up: u32) -> *const Value {
        if up & cig_native::layout::OWN_CELL != 0 {
            let own = (up & !cig_native::layout::OWN_CELL) as usize;
            let cell = self.m.cells.get(self.base.saturating_add(own));
            let cell = cell.and_then(Option::as_ref);
            return cell.map_or(std::ptr::null(), |cell| cell.as_ptr().cast_const());
        }
        let closure = (self.m.frames.last())
            .filter(|frame| frame.up != NO_UPVALUES)
            .and_then(|frame| self.m.closures.get(frame.up as usize));
        closure
            .and_then(|closure| captures_of(closure).get(up as usize))
            .map_or(std::ptr::null(), Capture::at)
    }

    fn which(&mut self, reg: u32) -> u32 {
        let held = self.m.stack.get(self.base.saturating_add(reg as usize));
        held.and_then(|value| compiled(value, self.program))
            .map_or(0, |(_, cf)| cf.index.saturating_add(1))
    }

    fn captured_in(&mut self, reg: u32, up: u32) -> *const Value {
        let held = self.m.stack.get(self.base.saturating_add(reg as usize));
        held.and_then(|value| compiled(value, self.program))
            .and_then(|(f, _)| captures_of(f).get(up as usize))
            .map_or(std::ptr::null(), Capture::at)
    }

    fn new_map(room: u32) -> u64 {
        crate::value::Map::given_up(crate::value::new_map(room as usize))
    }

    fn new_list(room: u32) -> u64 {
        crate::value::List::given_up(crate::value::new_list(room as usize))
    }

    fn repeated(value: &mut Value, times: i64) -> bool {
        crate::value::repeated(value, times)
    }

    #[inline(always)]
    fn at_key(how: NativeByKey, map: &Value, key: &Value) -> NativeLies<Value> {
        let (Value::Map(map), Value::Str(key)) = (map, key) else {
            return NativeLies::AnotherWay;
        };
        // Whoever only reads is answered by the search itself, the last thing that is done here.
        match how {
            NativeByKey::Item => match map.lies_under(key, false) {
                Some(at) if at.is_null() => NativeLies::Nowhere,
                Some(at) => NativeLies::At(at),
                None => NativeLies::AnotherWay,
            },
            NativeByKey::Has | NativeByKey::Get => match map.lies_under(key, true) {
                Some(at) if at.is_null() => NativeLies::Nowhere,
                Some(at) => NativeLies::At(at),
                None => method_at_key(how, map, key),
            },
            NativeByKey::Inc | NativeByKey::Set => {
                let is_a_method = matches!(how, NativeByKey::Inc);
                match map.lies_at_once_under(key, is_a_method) {
                    Ok(at) => NativeLies::At(at),
                    Err(hash) => made_at_key(how, map, key, hash),
                }
            }
        }
    }

    fn make_room(list: &Value) -> u64 {
        let Value::List(list) = list else {
            panic!("machine code asked for room in what is no list");
        };
        // Nobody has a list open while a body runs (the machine's own rule, interface 13).
        list.makes_room()
    }

    fn item_of(list: &Value, index: i64) -> Option<(u8, u64)> {
        let Value::List(list) = list else {
            return None;
        };
        list.lends_item(normalize_index(index, list.len())?)
    }

    fn new_flat(kind: u16, room: u32) -> u64 {
        crate::value::List::given_up(crate::value::List::empty_of(kind, room as usize))
    }

    fn settles(list: &Value) {
        if let Value::List(list) = list {
            list.settles();
        }
    }

    fn append(list: &Value, value: Value) {
        if let Value::List(list) = list {
            if let Err(value) = list.push_item(value) {
                list.borrow_mut().push(value);
            }
        }
    }

    fn made_plain(list: &Value, more: u32) -> u64 {
        let Value::List(list) = list else {
            panic!("machine code asked for values in what is no list");
        };
        list.made_plain(more as usize)
    }

    fn put_over(list: &Value, index: i64, value: Value) -> Result<Value, Value> {
        let Value::List(list) = list else {
            return Err(value);
        };
        let Some(at) = normalize_index(index, list.len()) else {
            return Err(value);
        };
        if list.put_item(at, &value) {
            // A number in place of a number, neither of which holds anything.
            return Ok(value);
        }
        match list.borrow_mut().get_mut(at) {
            Some(item) => Ok(std::mem::replace(item, value)),
            None => Err(value),
        }
    }

    fn compares(how: NativeCompare, x: &Value, y: &Value) -> Option<bool> {
        match how {
            NativeCompare::Equal => Some(cmp_eq(x, y)),
            NativeCompare::Less => cmp_lt(x, y),
            NativeCompare::LessOrEqual => cmp_le(x, y),
        }
    }

    fn grows(&mut self, which: u32, text: &mut Value, args: &[Value]) -> bool {
        match (crate::stdlib::parts_behind_another(which), text) {
            (Some(parts), Value::Str(text)) => made_longer(self.program, parts, text, args),
            _ => false,
        }
    }

    fn new_function(&mut self, which: u32, laid: NativeLaidDown<'_, Value>) -> Option<Value> {
        let of = self.program.heads.get(which as usize)?;
        if laid.count() != of.upvalues.len() {
            return None;
        }
        // The cell that the register at this address carries.
        let stack = self.m.stack.as_ptr() as usize;
        let cell = |at: u64| {
            let r = (at as usize).wrapping_sub(stack) / std::mem::size_of::<Value>();
            self.m.cells.get(r)?.as_ref()
        };
        let (mut each, mut are_there) = (laid.each(), true);
        let take = |_: &UpvalDesc| {
            let it = match each.next() {
                Some(NativeLaid::Value(v)) => Some(Caught::Value(v)),
                Some(NativeLaid::Shared(at)) => cell(at).map(Caught::Cell),
                None => None,
            };
            // Where a register carries none it's the bytecode's to make, and what comes of this
            // goes again.
            are_there &= it.is_some();
            it
        };
        let made = function_over(self.program, which as usize, of, take);
        are_there.then_some(made)
    }

    fn builtin(&mut self, which: u32, args: &[Value]) -> NativeCame<Value> {
        if let Some(parts) = crate::stdlib::parts_by_their_number(which) {
            let made = made_text(self.program, parts, args);
            return made.map_or(NativeCame::AnotherWay, NativeCame::Back);
        }
        let Some(f) = crate::stdlib::alone_by_its_number(which, args) else {
            return NativeCame::AnotherWay;
        };
        match f(args, NOWHERE) {
            Ok(value) => NativeCame::Back(value),
            Err(error) => {
                self.raised = Some(Box::new(error));
                self.quick_raised = true;
                NativeCame::Raised
            }
        }
    }
}
    };
}

body_host_helpers!(BodyHost);

/// [`Host::at_key`] for a method that reads, of a map that may have a function of its own under
/// the method's name.
#[inline(never)]
fn method_at_key(how: NativeByKey, map: &crate::value::Map, key: &Text) -> NativeLies<Value> {
    match has_its_own(how, map) {
        Some(false) => match map.lies_under(key, false) {
            Some(at) if at.is_null() => NativeLies::Nowhere,
            Some(at) => NativeLies::At(at),
            None => NativeLies::AnotherWay,
        },
        _ => NativeLies::AnotherWay,
    }
}

/// [`Host::at_key`] for a write of a key that wasn't found at once. One that isn't there is made,
/// and what `how` says is under it. The look before this said that of its `hash`.
#[inline(never)]
fn made_at_key(
    how: NativeByKey,
    map: &crate::value::Map,
    key: &Text,
    hash: u64,
) -> NativeLies<Value> {
    let is_a_method = matches!(how, NativeByKey::Inc);
    if is_a_method && has_its_own(how, map) != Some(false) {
        return NativeLies::AnotherWay;
    }
    let Some(mut map) = map.plain_mut() else {
        return NativeLies::AnotherWay;
    };
    let first = if is_a_method {
        Value::Int(0)
    } else {
        Value::Null
    };
    let at = map.place_or_put(key, hash, first);
    let made = map.value_at(at).map(std::ptr::from_ref);
    made.map_or(NativeLies::AnotherWay, NativeLies::At)
}

/// Whether the map has a function of its own under the name of the method that `how` is. `None`
/// where somebody changes it just now.
fn has_its_own(how: NativeByKey, map: &crate::value::Map) -> Option<bool> {
    let map = map.try_borrow().ok()?;
    if !map.may_have_a_methods_name() {
        return Some(false);
    }
    let own = how.method().and_then(|name| map.under_a_methods_name(name));
    Some(matches!(own, Some(Value::Func(_) | Value::Builtin(_))))
}

/// Where what a call is made with lies, among the registers of the function `proto` that
/// has the call `d`: from the first of these up to the second. Behind the call none of
/// them owns anything, nor any above them. That is what a body goes on with, whoever made
/// the call and whatever was called: a function lets go of its registers, and a builtin
/// leaves what it was given where it lay.
///
/// A call has it above its result. A method's function and its arguments lie above all of
/// the caller's registers, where a body may have put them before it asked for this.
///
/// `None` for any other instruction: it puts nothing anywhere but into the registers that
/// it writes, and what it reads stays there, for the function to read again.
#[inline(always)]
fn lies_from(d: &DecodedInstr, proto: &Proto) -> Option<(usize, usize)> {
    let end = proto.reg_count;
    match d.op {
        Op::CALL | Op::CALLF => Some((d.a as usize + 1, end)),
        Op::CALLM => Some((end, end + 1 + d.c as usize)),
        Op::CALLM_L => {
            let takes = proto.lists.get(d.c as usize).map_or(0, |list| list.len());
            Some((end, end + 1 + takes))
        }
        _ => None,
    }
}

/// Whether [`Host::quick`] may run an instruction of this kind: one the
/// fast path runs that goes on at the next instruction and nowhere
/// else, counts no step and ends no frame. What jumps, `steps` and the
/// instructions that count a loop's turns change what the body itself
/// keeps (its place in the bytecode, the steps left, the loop's
/// registers), and are the body's or the interpreter's. `iterprep` is
/// none of them: it leaves a list and a zero, and goes on.
fn quick_runs(op: Op) -> bool {
    !matches!(
        op,
        Op::JMP
            | Op::LOOP
            | Op::EQJ
            | Op::NEJ
            | Op::LTJ
            | Op::LEJ
            | Op::TEST
            | Op::TESTN
            | Op::TESTSET
            | Op::STEPS
            | Op::FORPREP
            | Op::FORLOOP
            | Op::ITERNEXT
            | Op::CALL
            | Op::CALLF
            | Op::TAILCALL
            | Op::RET
            | Op::WIDE
    )
}

/// The names `loadg` may load: the interpreter's prelude (its global
/// builtins and its modules) and `args`.
pub fn prelude_names() -> Vec<&'static str> {
    let mut names = crate::stdlib::prelude_names();
    names.push("args");
    names
}

/// What a module's operands may name beyond what the verifier checks. A
/// program's start builds nothing for it: a `loadg` name is looked for in
/// the standard library's own tables, and the catalogue is put under its
/// names only when a `burn.op` first asks for one.
struct Known {
    builtins: usize,
    /// The builtin catalogue by name (the first of a name, as a search
    /// from the start finds it).
    by_name: OnceCell<HashMap<&'static str, &'static Builtin>>,
}

impl Known {
    fn new() -> Known {
        Known {
            builtins: crate::stdlib::builtin_catalogue().len(),
            by_name: OnceCell::new(),
        }
    }

    /// Is `name` one `loadg` may load ([`prelude_names`])?
    fn prelude(&self, name: &str) -> bool {
        name == "args" || crate::stdlib::is_prelude_name(name)
    }

    /// The builtin of the catalogue with this name.
    fn builtin(&self, name: &str) -> Option<&'static Builtin> {
        self.by_name
            .get_or_init(|| {
                let catalogue = crate::stdlib::builtin_catalogue();
                let mut by_name = HashMap::with_capacity(catalogue.len());
                for b in catalogue.iter().copied() {
                    by_name.entry(b.name).or_insert(b);
                }
                by_name
            })
            .get(name)
            .copied()
    }

    /// `math.pow`, which every program keeps: one search of the catalogue.
    fn pow(&self) -> Option<&'static Builtin> {
        crate::stdlib::builtin_catalogue()
            .iter()
            .copied()
            .find(|b| b.name == "math.pow")
    }
}

/// The name a closure of a function carries: none for a lambda or an
/// empty name.
fn label(name: &str, kind: FuncKind) -> Option<Text> {
    (kind != FuncKind::Lambda && !name.is_empty()).then(|| Text::new(name))
}

/// Append `f` and then its children, recursively, in the verifier's
/// pre-order. The verifier bounds the nesting at 64 levels.
fn flatten(
    f: &BcFunction,
    out: &mut Vec<Proto>,
    heads: &mut Vec<Head>,
    known: &Known,
    ways: &Rc<ways::Ways>,
) -> Result<usize, Diagnostic> {
    let index = out.len();
    let code = match decode_table(&f.instrs) {
        Ok((_, code)) => code,
        Err(e) => {
            return Err(internal(format!(
                "the VM could not decode a verified function (fn{index}): {e:?}"
            )))
        }
    };
    heads.push(Head {
        label: label(&f.name, f.kind),
        kind: f.kind,
        arity: f.arity as usize,
        upvalues: f.upvalues.clone(),
    });
    let proto = build(f, index, code, Vec::new(), known, ways)?;
    out.push(proto);
    let mut children = Vec::with_capacity(f.children.len());
    for c in &f.children {
        children.push(flatten(c, out, heads, known, ways)?);
    }
    if let Some(p) = out.get_mut(index) {
        p.children = children;
    }
    Ok(index)
}

/// Load one verified function from its decoded table: check what the
/// verifier leaves to the VM (every `callb` index against the builtin
/// catalogue, every `loadg` name against the prelude, every `burn.op`
/// kind against the burn-op catalogue, each refused with E1050) and build
/// its constants, regions and positions.
///
/// A `callf`'s decoded `c` becomes the index of the function it calls,
/// read here once from the function's table of callees: a run reads the
/// callee from the instruction and never the table. The words the fast
/// loop reads are made first and keep `K`; the loop runs no `callf`.
fn build(
    f: &BcFunction,
    index: usize,
    mut code: Vec<Option<DecodedInstr>>,
    children: Vec<usize>,
    known: &Known,
    ways: &Rc<ways::Ways>,
) -> Result<Proto, Diagnostic> {
    let mut effects: Vec<Option<&'static Builtin>> = vec![None; f.constants.len()];
    let mut regions = Vec::with_capacity(f.regions.len());
    for r in &f.regions {
        let label = match r.label {
            RegionLabel::None => Label::None,
            RegionLabel::Const(k) => match f.constants.get(k as usize) {
                Some(Constant::Str(s)) => Label::Text(s.clone()),
                _ => return Err(refused("region-label", index, 0)),
            },
            RegionLabel::Reg(r) => Label::Reg(r),
        };
        regions.push(Region {
            unlit: r.class == 1,
            label,
        });
    }
    let (mut celled, mut ret, mut uncounted) = (Vec::new(), None, true);
    for d in code.iter().flatten() {
        match d.op {
            Op::STEPS if d.b_u > 0 => uncounted = false,
            Op::CALLB | Op::CALLB_L if d.b_u as usize >= known.builtins => {
                return Err(refused("unknown-builtin", index, d.pc));
            }
            Op::LOADG => {
                let named = match f.constants.get(d.b_u as usize) {
                    Some(Constant::Str(s)) => known.prelude(s.as_str()),
                    _ => false,
                };
                if !named {
                    return Err(refused("unknown-prelude-name", index, d.pc));
                }
            }
            Op::BURN_OP => {
                let kind = if d.wide { d.c & 0xFF } else { d.c & 0x0F };
                let callee = match f.constants.get(d.b_u as usize) {
                    Some(Constant::Str(s)) => known
                        .builtin(s.as_str())
                        .filter(|b| burn_op_kind(b.name) == Some(kind as usize)),
                    _ => None,
                };
                let Some(callee) = callee else {
                    return Err(refused("unknown-burn-op", index, d.pc));
                };
                if let Some(slot) = effects.get_mut(d.b_u as usize) {
                    *slot = Some(callee);
                }
            }
            Op::CELLNEW => celled.push(d.a),
            Op::RET if ret.is_none() => ret = Some((d.pc, d.a)),
            _ => {}
        }
    }
    let quiet = Quiet::of(f, &code);
    #[cfg(test)]
    let quiet = quiet.filter(|_| !EVERY_TRY_KEPT.with(std::cell::Cell::get));
    let mut words = Word::table(&code, &celled, &f.lists);
    let mut paired = Word::paired(&code, &celled, &f.lists);
    if let Some(quiet) = &quiet {
        Word::leave_out_tries(&mut words, &mut paired, quiet);
    }
    for d in code.iter_mut().flatten() {
        if d.op == Op::CALLF {
            // The verifier put `K` inside the table.
            match f.callees.get(d.c as usize) {
                Some(callee) => d.c = *callee,
                None => return Err(refused("callee-out-of-range", index, d.pc)),
            }
        }
    }
    Ok(Proto {
        plain: celled.is_empty(),
        last_cell: celled.iter().copied().max(),
        nests: OnceCell::new(),
        native: std::cell::Cell::new(Has::NEITHER.with_cells(!celled.is_empty())),
        strays: std::cell::Cell::new(0),
        uncounted,
        called_back: std::cell::Cell::new(0),
        since_sampled: std::cell::Cell::new(0),
        into_code: OnceCell::new(),
        hints: (0..f.instrs.len())
            .map(|_| std::cell::Cell::new(0))
            .collect(),
        sites: (0..f.instrs.len())
            .map(|_| std::cell::Cell::new(0))
            .collect(),
        ways: Rc::clone(ways),
        record: OnceCell::new(),
        reg_count: f.reg_count as usize,
        arity: f.arity as usize,
        ret,
        spans: Spans::new(&f.span_base, &f.lines, f.instrs.len()),
        words,
        paired,
        code,
        consts: f.constants.iter().map(constant).collect(),
        lists: f.lists.iter().map(|l| l.as_slice().into()).collect(),
        children,
        handlers: f.handlers.clone(),
        quiet,
        requires_burn: f.requires_burn,
        regions,
        effects,
    })
}

fn constant(c: &Constant) -> Value {
    match c {
        Constant::Bool(b) => Value::bool(*b),
        Constant::Int(i) => Value::Int(*i),
        Constant::Float(f) => Value::float(*f),
        Constant::Str(s) => {
            let text = Text::new(s);
            // Asked here, once: a text that's put together from it knows it then, too.
            Text::is_one_byte(&text);
            Value::Str(text)
        }
    }
}

fn row_span(base: &SpanBase, row: &LineEntry) -> Span {
    let start = (base.byte_offset as usize).saturating_add(row.span_off as usize);
    Span::new(
        start,
        start.saturating_add(row.span_len as usize),
        base.line.saturating_add(row.line_off),
        row.col,
    )
}

/// Run a loaded module's top level and return what it returns.
pub fn run(interp: &mut Interp, program: &Rc<Program>) -> Result<Value, Diagnostic> {
    interp.debug_check_left();
    let out = run_function(interp, program, 0, Vec::new());
    interp.debug_check_left();
    out
}

/// Run a loaded module as a script, as [`Interp::run_program`] runs a
/// syntax tree: the run's output flushed, and an `exit()` a normal end.
///
/// The top level's names: a `chain` statement of the top level is declared
/// in the interpreter's globals when it runs (`chain.make` with C = 1), and
/// the top level ends by returning a map of every name it declares, which
/// is declared there too (names already there keep their value). After
/// the run the globals hold what the tree-walker's hold, so `--light`
/// answers the same at either stage. A top level that returns anything
/// else declares nothing.
pub fn run_script(interp: &mut Interp, program: &Rc<Program>) -> Result<(), Diagnostic> {
    let result = run(interp, program);
    #[cfg(feature = "bench-stats")]
    stats::report(interp);
    match interp.has_ended(result) {
        Ok(Value::Map(names)) => {
            for (name, value) in names.borrow().iter() {
                interp.globals.declare(name, value.clone(), false);
            }
            Ok(())
        }
        Ok(_) => Ok(()),
        Err(_) if interp.exit_requested.is_some() => Ok(()),
        Err(d) => Err(d),
    }
}

/// The machine this run is to be on, in a cig that is built to count what it
/// runs (decision 0014). Its training puts every script on each of the four:
/// a build from a profile takes what never ran for what never will.
#[cfg(cig_counts_itself)]
fn counted_on() -> Option<String> {
    std::env::var("CIG_COUNT_ON").ok()
}

/// Run one function of a loaded module with `args` as its parameters.
pub(crate) fn run_function(
    interp: &mut Interp,
    program: &Rc<Program>,
    index: usize,
    args: Vec<Value>,
) -> Result<Value, Diagnostic> {
    #[cfg(test)]
    feedback::arm_for_tests(interp);
    #[cfg(test)]
    feedback::sample_in_tests(interp, program);
    #[cfg(test)]
    OWN_MACHINE.with(|m| m.set(None));
    // A recording asked for from the first instruction is found by the
    // run's own machine at the first `steps` it counts, as one asked for
    // later is: nothing is asked here.
    // Once a run: a script whose native code is an entry of the native
    // cache runs on a machine that loads an entry's code. An entry with
    // no body has typed entries alone: its script runs on the one that
    // looks for no body, so its bytecode runs as a compiled program's
    // without bodies does. A call still asks for a typed entry there.
    #[cfg(cig_counts_itself)]
    match counted_on().as_deref() {
        Some("late") => return run_frame_on::<Late>(interp, program, index, None, args, true),
        Some("late-plain") => {
            return run_frame_on::<LatePlain>(interp, program, index, None, args, true)
        }
        _ => {}
    }
    if program.late.get() {
        return match program.has_bodies.get() {
            true => run_frame_on::<Late>(interp, program, index, None, args, true),
            false => run_frame_on::<LatePlain>(interp, program, index, None, args, true),
        };
    }
    run_frame(interp, program, index, None, args, true)
}

/// Call a compiled function once from outside the VM: the tree-walker, a
/// chain's step, another program's VM. The arity (E401) and the depth
/// (E506) are checked as for any call, and the function runs in a VM of its
/// own until it returns. A builtin that calls one function for each element
/// of a list does it on one machine ([`Again`]).
pub(crate) fn call_compiled(
    interp: &mut Interp,
    f: &Rc<Function>,
    cf: &CompiledFn,
    args: Vec<Value>,
    span: Span,
) -> Result<Value, Diagnostic> {
    cf.program.ready(cf.index(), span)?;
    let proto = cf
        .program
        .funcs
        .get(cf.index())
        .ok_or_else(|| broken("no such function", span))?;
    if args.len() != proto.arity {
        return Err(arity_mismatch(f, args.len(), span));
    }
    interp.enter_call(span)?;
    let result = run_frame(
        interp,
        &cf.program,
        cf.index(),
        held_for_a_frame(f, cf).as_ref(),
        args,
        false,
    );
    interp.leave_call();
    result
}

/// `closure` is the function value called, when it captured something.
fn run_frame(
    interp: &mut Interp,
    program: &Rc<Program>,
    index: usize,
    closure: Option<&Rc<Function>>,
    args: Vec<Value>,
    window: bool,
) -> Result<Value, Diagnostic> {
    #[cfg(cig_counts_itself)]
    if matches!(counted_on().as_deref(), Some("bodied" | "late")) {
        return run_frame_on::<Bodied>(interp, program, index, closure, args, window);
    }
    // The machine with bodies in it only for a program that has some.
    match program.has_bodies.get() {
        true => run_frame_on::<Bodied>(interp, program, index, closure, args, window),
        false => run_frame_on::<Plain>(interp, program, index, closure, args, window),
    }
}

/// [`run_frame`] on one of the machines. Never inlined: each
/// machine's loop is a function of its own, so nothing that changes on
/// the machine with bodies moves a line of the code a program without
/// them runs.
#[inline(never)]
fn run_frame_on<T: Tier>(
    interp: &mut Interp,
    program: &Rc<Program>,
    index: usize,
    closure: Option<&Rc<Function>>,
    args: Vec<Value>,
    window: bool,
) -> Result<Value, Diagnostic> {
    program.ready(index, Span::default())?;
    let proto = program
        .funcs
        .get(index)
        .ok_or_else(|| broken("no such function", Span::default()))?;
    if args.len() != proto.arity {
        return Err(internal(format!(
            "the VM was asked to run fn{index} with {} arguments; it takes {}",
            args.len(),
            proto.arity
        )));
    }
    #[cfg(test)]
    if window {
        OWN_MACHINE.with(|m| m.set(Some(Ran::on::<T>())));
    }
    let mut m: Machine<'_, T> = Machine::start(interp, window);
    let result = m.run_first(program, index, proto, closure, args);
    // The run's own machine, in a process that ends with the run: its
    // registers hold what the top level held.
    if window && m.interp.last {
        std::mem::forget(m);
    } else {
        if index == 0 {
            m.end_of_the_program();
        }
        m.give_back();
    }
    result.map_err(|e| *e)
}

/// A text of so many bytes is read whole when machine code asks for one of its
/// characters and doesn't know that each is a byte: that is read in a few
/// nanoseconds, and from then on machine code doesn't ask.
const SHORT: usize = 256;

/// A burn the frame has entered and not yet left.
struct OpenBurn {
    unlit: bool,
    label: Option<String>,
    /// `burn.enter`'s position: the burn statement's, where recording its
    /// compensation fails.
    span: Span,
    comp: Option<Comp>,
}

/// The compensation of an open burn, from `comp.enter`.
struct Comp {
    /// Between `comp.enter` and `comp.leave`: the kernel covers its ops.
    open: bool,
    /// The journal mark `comp.leave` took.
    mark: usize,
    source: String,
    state_name: Option<String>,
    state: Option<Value>,
    /// The `unburn` block's line: `comp.enter`'s position.
    line: u32,
}

/// A try the frame has entered and not yet left. In a function that is quiet
/// ([`Proto::quiet`]): one with an error that waits in its `finally`.
struct Open {
    /// Index into the function's handlers.
    handler: usize,
    /// The frame's loop nesting at `try.enter`: what the catch and the
    /// finally run at.
    nest: u32,
    stage: Stage,
    /// The frame's open burns at `try.enter`: an error the try takes, and
    /// a `try.leave`, close the burns opened since.
    burns: usize,
    /// What the finally goes on to when it ends.
    pending: Pending,
    /// The cough payload the finally set aside, given back when it ends.
    payload: Option<Value>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Body,
    Catch,
    Finally,
}

enum Pending {
    /// Go on at this pc.
    Next(usize),
    /// Raise this error again, as it was. In its box: every try has room for one,
    /// and hardly any gets one.
    Raise(Fault),
}

/// Which of the VM's four machines this is. The machine and every
/// function of it are compiled once for each, from one source: a
/// program without bodies runs the one that has no word of them in it,
/// which is the machine it always ran on; a compiled program with
/// bodies runs the second; and a script whose native code is an entry
/// of the native cache runs the third ([`Late`]) when the entry holds a
/// body and the fourth ([`LatePlain`]) when it holds none, so that what
/// loading an entry's code late takes is in no function the first two
/// run.
trait Tier: Sized {
    /// The machine's loop looks for a body when a frame comes on top.
    const BODIED: bool;
    /// A machine of a script whose native code is an entry of the
    /// native cache: it calls a typed entry in the entries' unit, loaded
    /// at the first call that could use one
    /// ([`Machine::call_native`]), and, where it is `BODIED` too, enters
    /// a body in the body's own code ([`Machine::enter_body_at`]). Where
    /// this is `false` neither is compiled in.
    const LATE: bool;
    /// The fast loop from `pc` in a function with a body: as
    /// [`Machine::run_fast`], and it stops before a resume point of the
    /// body as well. Only a bodied machine is ever asked.
    fn fast_to_resume(
        m: &mut Machine<'_, Self>,
        proto: &Proto,
        pc: usize,
        base: usize,
        body: &BodyEntry,
    ) -> Result<usize, Fault>;
    /// Enter `body` at its resume point `at`, on the frame on top at
    /// `pc`. Only a bodied machine is ever asked.
    fn enter(
        m: &mut Machine<'_, Self>,
        program: &Rc<Program>,
        proto: &Proto,
        base: usize,
        pc: usize,
        body: &BodyEntry,
        at: u32,
    ) -> Result<BodyFlow, Fault>;
    /// The call `d` of the frame on top, whose registers start at `base`, of
    /// function `func`, whose arguments lie behind register `at`: the function's
    /// body is entered as another body enters it, where that is open. Only a
    /// bodied machine is ever asked.
    fn call(
        m: &mut Machine<'_, Self>,
        program: &Rc<Program>,
        proto: &Proto,
        base: usize,
        d: &DecodedInstr,
        of: (usize, usize),
    ) -> Result<Called, Fault>;
    /// The calls that a builtin makes of a function are made by its body, one after
    /// another, where it has one that can be called: a bodied machine's to do
    /// ([`again`]).
    #[inline(always)]
    fn lends(_: &mut Machine<'_, Self>, _: again::Again<'_>, _: &mut Walk<'_>) -> again::Lends {
        again::Lends::Not
    }
    /// A `steps` of this machine found a recording open or asked for
    /// ([`Machine::steps_at_the_stop`]), and the frame on top carries the
    /// pc after it. A machine without bodies carries the recording here,
    /// to its end: it has no floor and no native code under it, so the
    /// `steps` is its driver's. A machine with bodies does nothing: a
    /// `steps` of it may be a body's `run`'s, or a driver's under a floor,
    /// with native code on the stack under it, so its driver carries, and
    /// only at floor 0 ([`Machine::run_frame_code`]).
    fn found(m: &mut Machine<'_, Self>, program: &Rc<Program>) -> Result<(), Fault>;
    /// The recording that is open or asked for, carried on this machine's
    /// frames by the one recording loop ([`Machine::record`]) until it
    /// ends, the entry frame is about to return, or an error is raised.
    /// The machine with bodies of a compiled program's shape runs the loop
    /// itself; every other lends it its frames ([`lend`]).
    fn carry(m: &mut Machine<'_, Self>, program: &Rc<Program>) -> Result<(), Fault>;
    /// Native code came while the program ran, and it takes another machine
    /// than this one to be in it: asked at a stop of this machine.
    fn is_behind(program: &Program) -> bool;
    /// Where that is so: run this machine's frames to their end on the one it
    /// takes ([`go_over`]).
    fn over(m: &mut Machine<'_, Self>, program: &Rc<Program>) -> Result<Value, Fault>;
}

/// A machine's frames lent to the recording loop, which is the machine
/// with bodies' ([`Machine::record`]), and taken back whatever it
/// answers: an error that leaves the run still finds every frame here,
/// for [`run_frame_on`] to release.
///
/// The two machines are one struct with another marker, so the loan is
/// six vectors moved each way, once a recording. The loop enters no body
/// and calls no typed entry of a cache entry (its machine is not
/// [`Tier::LATE`]), so what it records is the bytecode, callees included.
/// Lending keeps the recording loop one function: compiled for a machine
/// without bodies it would be a second caller of the eight groups that
/// machine's driver has in line.
#[cold]
#[inline(never)]
fn lend<T: Tier>(m: &mut Machine<'_, T>, program: &Rc<Program>) -> Result<(), Fault> {
    on_another(m, |on: &mut Machine<'_, Bodied>| on.record(program))
}

/// Native code came while the program ran, and `m` is a machine that is in
/// none, or in typed entries alone: its frames run to their end on `U`, which
/// is in what came.
///
/// Every frame of `m` stands at an instruction of the bytecode with its
/// registers in place, as at any stop, and a machine without bodies has no
/// native code on the stack under it. So this is what [`lend`] is, for longer:
/// `U` goes on at the frame on top, and what it answers is `m`'s answer. An
/// error it comes back with was offered to every try there was.
#[cold]
#[inline(never)]
fn go_over<T: Tier, U: Tier>(
    m: &mut Machine<'_, T>,
    program: &Rc<Program>,
) -> Result<Value, Fault> {
    #[cfg(test)]
    WENT_OVER.with(|n| n.set(n.get() + 1));
    on_another(m, |on: &mut Machine<'_, U>| on.exec(program, Ok(None)))
}

/// Have another machine do `work` on the frames of `m`, and take them back
/// whatever it answers.
#[inline(always)]
fn on_another<T: Tier, U: Tier, R>(
    m: &mut Machine<'_, T>,
    work: impl FnOnce(&mut Machine<'_, U>) -> R,
) -> R {
    let mut on: Machine<'_, U> = Machine {
        tier: std::marker::PhantomData,
        interp: &mut *m.interp,
        stack: std::mem::take(&mut m.stack),
        cells: std::mem::take(&mut m.cells),
        frames: std::mem::take(&mut m.frames),
        tries: std::mem::take(&mut m.tries),
        burns: std::mem::take(&mut m.burns),
        closures: std::mem::take(&mut m.closures),
        // One without bodies has not kept count.
        high: match T::BODIED {
            true => m.high,
            false => usize::MAX,
        },
        window: m.window,
    };
    let out = work(&mut on);
    let Machine {
        stack,
        cells,
        frames,
        tries,
        burns,
        closures,
        high,
        window,
        ..
    } = on;
    (
        m.stack, m.cells, m.frames, m.tries, m.burns, m.closures, m.high, m.window,
    ) = (stack, cells, frames, tries, burns, closures, high, window);
    out
}

/// The machine of a program without bodies.
struct Plain;

/// The machine of a program with a body for some function.
struct Bodied;

impl Tier for Plain {
    const BODIED: bool = false;
    const LATE: bool = false;

    fn fast_to_resume(
        _: &mut Machine<'_, Self>,
        _: &Proto,
        pc: usize,
        _: usize,
        _: &BodyEntry,
    ) -> Result<usize, Fault> {
        // Never asked: the general path runs the instruction.
        Ok(pc)
    }

    fn enter(
        _: &mut Machine<'_, Self>,
        _: &Rc<Program>,
        _: &Proto,
        _: usize,
        pc: usize,
        _: &BodyEntry,
        _: u32,
    ) -> Result<BodyFlow, Fault> {
        // Never asked: the bytecode goes on where it is.
        Ok(BodyFlow::At(pc))
    }

    fn call(
        _: &mut Machine<'_, Self>,
        _: &Rc<Program>,
        _: &Proto,
        _: usize,
        _: &DecodedInstr,
        _: (usize, usize),
    ) -> Result<Called, Fault> {
        // Never asked: the VM makes the call.
        Ok(Called::Not)
    }

    fn found(m: &mut Machine<'_, Self>, program: &Rc<Program>) -> Result<(), Fault> {
        lend(m, program)
    }

    fn carry(m: &mut Machine<'_, Self>, program: &Rc<Program>) -> Result<(), Fault> {
        // Asked by the tests' starts alone: `found` is this machine's door.
        lend(m, program)
    }

    fn is_behind(program: &Program) -> bool {
        program.builds.get() != 0
    }

    fn over(m: &mut Machine<'_, Self>, program: &Rc<Program>) -> Result<Value, Fault> {
        match program.has_bodies.get() {
            true => go_over::<Plain, Late>(m, program),
            false => go_over::<Plain, LatePlain>(m, program),
        }
    }
}

impl Tier for Bodied {
    const BODIED: bool = true;
    const LATE: bool = false;

    fn fast_to_resume(
        m: &mut Machine<'_, Self>,
        proto: &Proto,
        pc: usize,
        base: usize,
        body: &BodyEntry,
    ) -> Result<usize, Fault> {
        m.run_fast_between(proto, pc, base, body)
    }

    fn enter(
        m: &mut Machine<'_, Self>,
        program: &Rc<Program>,
        proto: &Proto,
        base: usize,
        pc: usize,
        body: &BodyEntry,
        at: u32,
    ) -> Result<BodyFlow, Fault> {
        m.enter_body_at(program, proto, base, pc, body, at)
    }

    fn call(
        m: &mut Machine<'_, Self>,
        program: &Rc<Program>,
        proto: &Proto,
        base: usize,
        d: &DecodedInstr,
        of: (usize, usize),
    ) -> Result<Called, Fault> {
        m.call_body(program, proto, base, d, of)
    }

    #[inline(always)]
    fn lends(m: &mut Machine<'_, Self>, of: again::Again<'_>, walk: &mut Walk<'_>) -> again::Lends {
        match of.has_a_body() {
            true => m.lends(of, walk),
            false => again::Lends::Not,
        }
    }

    fn found(_: &mut Machine<'_, Self>, _: &Rc<Program>) -> Result<(), Fault> {
        // The driver carries, at floor 0.
        Ok(())
    }

    fn carry(m: &mut Machine<'_, Self>, program: &Rc<Program>) -> Result<(), Fault> {
        m.record(program)
    }

    fn is_behind(_: &Program) -> bool {
        // It is in whatever build the program has.
        false
    }

    fn over(_: &mut Machine<'_, Self>, _: &Rc<Program>) -> Result<Value, Fault> {
        Err(broken(
            "a machine that is in every build of native code went over",
            Span::default(),
        )
        .into())
    }
}

/// In the order in which calls and returns ask for it: what lies in the first 128 bytes takes an
/// instruction one byte to name.
#[repr(C)]
struct Machine<'i, T: Tier> {
    /// Every frame's registers, frame after frame. They stay where they are once machine code
    /// runs on this machine, and so do the frames ([`Machine::settles`]).
    stack: Pile<Value>,
    /// One record for each call that has not returned, 64 bytes that own
    /// nothing: ending a frame drops nothing. The tries and burns a frame opens
    /// are on the machine's two stacks from `tries` and `burns` up, and the
    /// closure it runs, when that captured anything, is `closures[up]`. Its
    /// result goes to the caller's `R(A)`, the register just below `base` (the
    /// frame starts at the caller's `R(A+1)`); the machine's first frame returns
    /// out of the VM instead.
    ///
    /// While a body runs, the calls that machine code made by itself since its
    /// host last looked are missing here ([`Host::stand`]).
    frames: Frames,
    /// The burns open in every frame, frame after frame, innermost last.
    burns: Vec<OpenBurn>,
    /// The tries open in every frame, frame after frame, innermost last. Of a frame
    /// whose function is quiet ([`Proto::quiet`]) only those in whose `finally` an error
    /// waits: which one takes an error is found when there is one ([`Machine::offer`]).
    tries: Vec<Open>,
    interp: &'i mut Interp,
    /// The closure each frame runs whose function captured anything: what
    /// it captured is read where it lies.
    closures: Vec<Rc<Function>>,
    /// The cell each register carries, if any: beside `stack`, the same
    /// length. A register with a cell reads and writes the cell.
    cells: Vec<Option<Cell>>,
    /// Of a machine with bodies: no register from this one on owns anything, but
    /// for those of a body that runs, which knows of them. It is never below the end
    /// of the frame that the VM runs, whose registers may, and goes up to the end of a
    /// body's before anything is run for that one ([`BodyHost::run_range`]).
    ///
    /// A frame leaves in its registers what they held when it ended, for whoever is
    /// called there next. A body looks at none of its registers before it writes to
    /// them. So before one goes on, what was left above it is let go of
    /// ([`Machine::leave_nothing_from`]).
    high: usize,
    /// The fast loop keeps [`REG_WINDOW`] registers in the stack from the
    /// running frame's base, growing it once for each new depth: a run's
    /// own machine, and one a builtin makes [`WINDOW_CALLS`] calls or more
    /// on. That is what 0 says.
    ///
    /// A machine made for one call begins without (its stack starts empty
    /// each time, and the window would be filled at every call). This is how
    /// often its fast loop is still started so ([`WITHOUT_A_WINDOW`] at
    /// first). One that is still there then runs for long: `files.map(read)`
    /// over three files is three calls, and may be the whole program. A
    /// sample that is taken says the same.
    ///
    /// [`NO_WINDOW`]: there is no memory for one.
    window: u32,
    /// Which machine it is: nothing is kept for it.
    tier: std::marker::PhantomData<T>,
}

/// How often the fast loop is started without a window of registers on a machine that was made
/// for one call ([`Machine::window`]). To fill a window takes about as long as so many starts
/// lose without one.
const WITHOUT_A_WINDOW: u32 = 32;

/// [`Machine::window`] of a machine that can have none.
const NO_WINDOW: u32 = u32::MAX;

/// A machine's vectors between two runs. The interpreter keeps a few sets
/// ([`Interp::vm_regs`]): a run takes one when it starts and gives it back,
/// emptied, when it ends, so a builtin's callbacks (`xs.map(f)`) reuse
/// one set of allocations instead of making three per element. A run
/// inside a run (a callback inside a callback) takes another, and makes
/// its own where none is left: two live machines never share one. A builtin that calls back
/// for each element of a list holds one set for all of them ([`Again`]).
#[derive(Default)]
pub(crate) struct Regs {
    stack: Pile<Value>,
    cells: Vec<Option<Cell>>,
    frames: Frames,
    tries: Vec<Open>,
    burns: Vec<OpenBurn>,
    closures: Vec<Rc<Function>>,
}

/// The most registers a kept set holds room for: a run that grew its stack
/// past this gives its vectors back to the allocator instead.
///
/// Not one whose registers stay where they are ([`Pile::settle`]). Its room is all there can
/// ever be, and only what was used of it is memory.
const KEPT_REGISTERS: usize = 1 << 14;

/// The most sets that are kept: for calls back inside of calls back.
const KEPT_SETS: usize = 4;

/// What an instruction did to the flow.
enum Flow {
    Next(usize),
    Return(Value),
    /// A call pushed or replaced a frame, which carries its own pc.
    Switched,
    /// Native code came while the program ran, and it takes another machine
    /// to be in it. The frame on top carries its own pc.
    Behind,
}

/// What a body returned from `Machine::enter_body_at`: a stop that did
/// not raise. A [`Stop::Raised`] is returned as a `Fault` instead; a
/// [`Stop::Defect`] becomes an internal error.
enum BodyFlow {
    /// The body stopped `At` this pc: the bytecode goes on here, and
    /// the driver runs this one instruction before entering the body
    /// again (2.4).
    At(usize),
    /// It stopped inside a call it has in place ([`native::Calls`]): the frame
    /// of that call is made and on top, with the pc it stopped at.
    Inside,
    /// Nothing ran: the body is of an earlier build of native code than the program
    /// has now. The driver looks for the function's body again.
    Another,
}

/// A frame's `extra` says where its call's result goes: with this bit to the
/// register of its caller that the rest names, and else to the one below the
/// function's own, with so many after it that are null then.
///
/// The registers of a method lie above all of its caller's ([`method_of_a_map`]),
/// so its result does not belong where the function's value lay.
const TO_REGISTER: u32 = 1 << 31;

/// What came of a call that the VM's loop had a body make by itself
/// ([`Tier::call`]).
enum Called {
    /// It returned, and its result is in its register: the loop goes on behind
    /// the call, in the same frame.
    Returned,
    /// Its body stopped, or that of a call it had made. The frames of both are
    /// there now, and the one on top has the pc the bytecode goes on at.
    Stopped,
    /// Nothing was done: there is no open row, or no room. The VM makes the
    /// call.
    Not,
}

/// What [`Machine::run_fast_frames`] did about the frame on top.
#[derive(Clone, Copy, PartialEq, Eq)]
enum OnTop {
    /// It is the one the loop was started on.
    TheSame,
    /// It is another one, and carries the pc.
    Another,
    /// It is another one, and its body has just come back at the pc: the
    /// bytecode runs that instruction before the body is entered again.
    CameBack,
}

/// The body of the function on top, when the frame has one.
#[inline]
fn body_of_top<'p>(
    program: &'p Rc<Program>,
    frame: Option<&Frame>,
    proto: &Proto,
) -> Option<&'p BodyEntry> {
    if !proto.native.get().body() {
        return None;
    }
    let func = frame?.func as usize;
    let place = |rows: &[_]| program.calls_in_place(func, rows);
    program.native()?.body_of(func, proto.paired_lines(), place)
}

/// The address of `R(0)` in a frame at `base`: the first register of
/// the frame, as a byte pointer. Once machine code runs on the machine it stays there
/// ([`Machine::settles`]). No `unsafe`: a mutable reference to the slot is a safe,
/// bounds-checked operation, and a raw pointer from a reference is
/// safe as long as it is not dereferenced here. `None` when the stack
/// does not reach that register, which never happens in a well-pushed
/// frame.
#[inline]
fn frame_r0(stack: &mut [Value], base: usize) -> Option<*mut u8> {
    stack.get_mut(base).map(|v| (v as *mut Value).cast::<u8>())
}

/// So many registers from `first` on change places with the first of `others`.
#[inline(always)]
fn swap_registers(stack: &mut [Value], (first, takes): (usize, usize), others: &mut Lent) {
    let registers = stack.get_mut(first..).unwrap_or_default();
    for (reg, other) in registers.iter_mut().zip(others).take(takes) {
        std::mem::swap(reg, other);
    }
}

/// The first arguments of a function whose body is called: they are lent it, and lie in
/// none of its registers. Null where it takes fewer.
type Lent = [Value; layout::ARGUMENTS];
const NOTHING_LENT: Lent = [const { Value::Null }; layout::ARGUMENTS];

/// The call is over, and so is the loan, which was of so many values. Most own nothing: it
/// takes one look at each, where the array's own drop would call a function for all four.
#[inline(always)]
fn is_over(lent: Lent, takes: usize) {
    let mut lent = std::mem::ManuallyDrop::new(lent);
    for v in lent.iter_mut().take(takes) {
        release(std::mem::replace(v, Value::Null));
    }
}

impl Machine<'_, Bodied> {
    /// A recording, carried (decision 0003, section 2): this machine's frames
    /// run on the general path, with the observer in front of every
    /// instruction, until the run has counted the recording's steps. It is the
    /// one recording loop: a machine of another kind lends it its frames
    /// ([`lend`]). It enters no body.
    ///
    /// It never ends the machine. It returns when no recording is open and
    /// none could be started, when the one it carried has ended, and in front
    /// of a `ret` or a `tailcall` of the machine's entry frame, which the
    /// driver runs: the recording stays open then, and the point held, so
    /// whichever machine counts a `steps` next goes on with it. An error comes
    /// back as the driver's does, the frame's pc where the tries are offered
    /// it, and is offered once, by whoever offers the driver's.
    ///
    /// A `steps` is counted here, by the budget's own logic
    /// ([`Machine::charge`]), and not by the general arm: with the point held
    /// that arm would send every one to [`Machine::steps_at_the_stop`].
    ///
    /// From the observer down, each turn is otherwise the driver's general
    /// path (`run_frame_code`) in the driver's order. Keep the two the same.
    #[cold]
    #[inline(never)]
    fn record(&mut self, program: &Rc<Program>) -> Result<(), Fault> {
        let (mut pc, mut base, mut proto) = self.top(program)?;
        let func = self.frames.last().map_or(0, |f| f.func as usize);
        let Some(until) = feedback::open(self.interp, proto, func) else {
            return Ok(());
        };
        loop {
            if self.interp.steps() >= until {
                feedback::close(self.interp);
                return Ok(());
            }
            let Some(Some(d)) = proto.code.get(pc) else {
                let span = proto.spans.get(pc).copied().unwrap_or_default();
                return Err(broken("a pc that starts no instruction", span).into());
            };
            feedback::observe(program, proto, d, &self.stack, &self.cells, base);
            // The entry frame's return is the driver's: it ends the machine.
            if self.frames.len() == 1 && matches!(d.op, Op::RET | Op::TAILCALL) {
                if let Some(f) = self.frames.last_mut() {
                    f.pc = pc;
                }
                return Ok(());
            }
            #[cfg(feature = "bench-stats")]
            let timer = matches!(d.op, Op::CALL | Op::CALLF | Op::RET | Op::TAILCALL)
                .then(|| stats::start(d.op));
            let switched = match d.op {
                Op::CALL => self.call_here(program, proto, d, base),
                Op::CALLF => self.callf_here(program, proto, d, base).map(|()| true),
                Op::RET => self
                    .ret_here::<true>(program, proto, d, base)
                    .and_then(|v| above_the_entry(v, proto, pc)),
                Op::TAILCALL => self.tail_here(program, proto, d, base),
                _ => Ok(false),
            };
            // One left to the general path (`Ok(false)`) is counted there.
            #[cfg(feature = "bench-stats")]
            if let (Some(timer), false) = (timer, matches!(switched, Ok(false))) {
                stats::stop(timer);
            }
            match switched {
                Ok(false) => {}
                Ok(true) => {
                    (pc, base, proto) = self.top(program)?;
                    continue;
                }
                Err(e) => {
                    // `ret_here` places its own error.
                    if d.op != Op::RET {
                        if let Some(f) = self.frames.last_mut() {
                            f.pc = pc;
                        }
                    }
                    return Err(e);
                }
            }
            #[cfg(feature = "bench-stats")]
            let timer = stats::start(d.op);
            if let Some(f) = self.frames.last_mut() {
                f.pc = pc;
            }
            let span = proto.spans.get(pc).copied().unwrap_or_default();
            // The step budget, as the general arm keeps it, without the
            // countdown: nothing is left while the recording is open.
            if d.op == Op::STEPS {
                self.interp.debug_check_left();
                self.set_nest(d.a);
                let charged = self.charge(d, span);
                #[cfg(feature = "bench-stats")]
                stats::stop(timer);
                charged?;
                pc += d.width as usize;
                if let Some(f) = self.frames.last_mut() {
                    f.pc = pc;
                }
                continue;
            }
            let flow = self.step_for_body(program, proto, d, base, span);
            #[cfg(feature = "bench-stats")]
            stats::stop(timer);
            match flow? {
                Flow::Next(next) => {
                    pc = next;
                    if let Some(f) = self.frames.last_mut() {
                        f.pc = next;
                    }
                }
                Flow::Return(v) => {
                    let out = self.ret::<true>(program, v, span)?;
                    above_the_entry(out, proto, pc)?;
                    (pc, base, proto) = self.top(program)?;
                }
                // The machine with bodies is behind no build.
                Flow::Switched | Flow::Behind => (pc, base, proto) = self.top(program)?,
            }
        }
    }
}

/// A return the recording loop made left a frame above the machine's
/// entry frame, as every one it makes does: `true`, the frame on top is
/// another. The entry frame's own return is the driver's, so a value out
/// of the machine here is a defect of the loop.
fn above_the_entry(out: Option<Value>, proto: &Proto, pc: usize) -> Result<bool, Fault> {
    match out {
        None => Ok(true),
        Some(_) => {
            let span = proto.spans.get(pc).copied().unwrap_or_default();
            Err(broken("a recording returned out of its machine", span).into())
        }
    }
}

/// What a machine that enters bodies has and the two that enter none
/// have not: made for [`Bodied`] here and for [`Late`] beside it, from
/// one text, as [`body_host`] is and for its reason. `$enter` is how the
/// machine enters a body's code: [`Native::enter_body`] for a compiled
/// program's, [`Native::enter_late`] for a body of an entry of the
/// native cache.
#[rustfmt::skip]
macro_rules! bodied_machine {
    ($Tier:ident, $Host:ident, $enter:ident) => {
impl Machine<'_, $Tier> {
    /// [`Machine::run_fast`] for a function with a body: the instruction
    /// at `pc` always runs (when the fast path runs it), from the
    /// function's own code, and every one after it is read from
    /// `later`. The loop stops before the first of those that `later`
    /// has none for, or that `stops` names. A second copy of
    /// [`Machine::run_fast`], on this machine alone: the one a program
    /// without bodies runs on is the code it was before there were
    /// bodies, instruction for instruction. The tests hold the two to
    /// each other (every VM test runs on both).
    #[inline(always)]
    fn run_fast_to<S: StopAt>(
        &mut self,
        proto: &Proto,
        later: Lines<'_>,
        pc: usize,
        base: usize,
        stops: &S,
    ) -> Result<usize, Fault> {
        // The first instruction is the function's own, whatever `later`
        // has there.
        match self.run_window_to(proto, proto.lines(), later, pc, base, stops) {
            Left::Here(at) => Ok(at),
            Left::Wide(at) => self.run_fast_wide_to(proto, later, at, base, stops),
            Left::Raised(e) => Err(e),
        }
    }

    /// [`Machine::run_window`] for a function with a body: the
    /// instruction at `pc` is read from `first`.
    #[inline(always)]
    fn run_window_to<S: StopAt>(
        &mut self,
        proto: &Proto,
        first: Lines<'_>,
        later: Lines<'_>,
        pc: usize,
        base: usize,
        stops: &S,
    ) -> Left {
        self.make_window(base);
        let Machine {
            interp,
            stack,
            frames,
            closures,
            ..
        } = self;
        let interp: &mut Interp = interp;
        let Some(frame) = frames.last_mut() else {
            // A frame is running, so nobody runs the fill.
            never();
            cig_native::place::starts_on_a_line();
            return Left::Here(pc);
        };
        let captures = captured(closures, frame);
        let Some(regs) = stack.get_mut(base..) else {
            return Left::Here(pc);
        };
        match regs.first_chunk_mut() {
            Some(w) => fast_run_to::<Window, S>(
                w, interp, frame, proto, first, later, pc, captures, stops,
            ),
            None => fast_run_to_checked(
                regs, interp, frame, proto, first, later, pc, captures, stops,
            ),
        }
    }

    /// [`Machine::run_fast_wide`] for a function with a body: what
    /// follows the instruction at `at` is read from `later`, and nothing
    /// that `stops` names is run.
    #[inline(never)]
    fn run_fast_wide_to<S: StopAt>(
        &mut self,
        proto: &Proto,
        later: Lines<'_>,
        mut at: usize,
        base: usize,
        stops: &S,
    ) -> Result<usize, Fault> {
        loop {
            let Some(next) = self.run_wide(proto, at, base)? else {
                return Ok(at);
            };
            if stops.stops(next) {
                return Ok(next);
            }
            match self.run_window_to(proto, later, later, next, base, stops) {
                Left::Here(at) => return Ok(at),
                Left::Wide(wide) => at = wide,
                Left::Raised(e) => return Err(e),
            }
        }
    }

    /// The fast loop of a function with a body, between two resume
    /// points of it: it reads the body's own table of the function's
    /// instructions, which has none where a resume point is, so it
    /// stops there with no test an instruction. A function of its own,
    /// as [`Machine::run_fast`] is.
    #[inline(never)]
    fn run_fast_between(
        &mut self,
        proto: &Proto,
        pc: usize,
        base: usize,
        body: &BodyEntry,
    ) -> Result<usize, Fault> {
        match body.between() {
            Some(later) => {
                let later = Lines {
                    words: &later.words,
                    code: &later.code,
                };
                self.run_fast_to(proto, later, pc, base, &Nowhere)
            }
            // The table is held elsewhere: the general path runs the
            // instruction at `pc`, which is always right.
            None => Ok(pc),
        }
    }

    /// The fast loop inside `from..to`, for a body's `run`: it stops
    /// where the pc leaves the range, either way.
    #[inline(never)]
    fn run_fast_inside(
        &mut self,
        proto: &Proto,
        pc: usize,
        base: usize,
        from: usize,
        to: usize,
    ) -> Result<usize, Fault> {
        self.run_fast_to(proto, proto.lines(), pc, base, &Outside { from, to })
    }

    /// [`Machine::unwind`] for a call a body's `run` is carrying: the
    /// error is offered to the frames above `floor`, innermost first.
    /// `Ok` when a try of one of them took it (the loop goes on in that
    /// frame). `Err` when none did: every frame above `floor` is gone,
    /// as an error leaves a frame, and the error is the body's frame's
    /// to be offered, at its call.
    fn unwind_above(
        &mut self,
        program: &Program,
        mut e: Fault,
        floor: usize,
    ) -> Result<(), Fault> {
        let from = self.comes_from_a_leave(program);
        let mut at: Option<usize> = None;
        while self.frames.len() > floor {
            let Some(frame) = self.frames.last() else {
                break;
            };
            let pc = at.unwrap_or(frame.pc);
            let offered = match program.funcs.get(frame.func as usize) {
                Some(proto) => self.offer(proto, pc, e),
                None => Ok(Some(e)),
            };
            e = match offered {
                Ok(Some(e)) => self.unwind_burns(0, e),
                Ok(None) => return Ok(()),
                // The offer itself failed (a handler table that does not
                // hold together): that error is the run's, and no frame
                // above the floor outlives it.
                Err(broken) => {
                    self.drop_frames_above(program, floor);
                    return Err(broken);
                }
            };
            self.was_no_guess(program, from);
            if let Some(f) = self.frames.pop() {
                self.release(&f);
                self.end_cells(program, &f);
            }
            at = self.frames.last().map(|f| f.site as usize);
        }
        Err(e)
    }

    /// End every frame above `floor`, as a run that stops ends its
    /// frames.
    fn drop_frames_above(&mut self, program: &Program, floor: usize) {
        while self.frames.len() > floor {
            let Some(f) = self.frames.pop() else {
                break;
            };
            self.release(&f);
            self.end_cells(program, &f);
        }
    }

    /// A body is about to run that has these registers' variables in the registers by themselves
    /// ([`native::Calls::alone`]): each comes out of its cell. Nobody reads that one any more. The
    /// functions that share it in the bytecode were made for calls, which are over, and nobody has kept
    /// one: that's what the body goes by.
    ///
    /// `false`, with nothing taken out, if somebody has one all the same: the bytecode goes on then.
    /// (The frame has `regs` registers from `base` on. What the last such call was given may lie there
    /// still. That is over, and goes here.)
    #[inline(never)]
    fn takes_out_of_cells(&mut self, calls: &native::Calls, (base, regs): (usize, usize)) -> bool {
        if self.has_another(&calls.alone, base) {
            let from = base.saturating_add(calls.left_from);
            self.lets_go_of_who_shares(&calls.alone, base, from..base.saturating_add(regs));
            if self.has_another(&calls.alone, base) {
                return false;
            }
        }
        for r in &calls.alone {
            let i = base.saturating_add(*r);
            let Some(Some(cell)) = self.cells.get(i) else {
                continue;
            };
            let value = std::mem::replace(&mut *cell.borrow_mut(), Value::Null);
            if let Some(slot) = self.stack.get_mut(i) {
                overwrite(slot, value);
            }
            self.forget_cells(i, i.saturating_add(1));
        }
        true
    }

    /// Whether anybody but the frame at `base` has the cell of one of its registers `alone`.
    fn has_another(&self, alone: &[usize], base: usize) -> bool {
        alone.iter().any(|r| {
            let cell = self.cells.get(base.saturating_add(*r));
            cell.is_some_and(|cell| cell.as_ref().is_some_and(|cell| Rc::strong_count(cell) > 1))
        })
    }

    /// The functions in the registers `from` that share the cell of one of the registers `alone` of the
    /// frame at `base` go: they were given to a call that is over.
    #[cold]
    #[inline(never)]
    fn lets_go_of_who_shares(
        &mut self,
        alone: &[usize],
        base: usize,
        from: std::ops::Range<usize>,
    ) {
        let (cells, stack) = (&self.cells, &mut self.stack);
        let its = |r: &usize| cells.get(base.saturating_add(*r))?.as_ref();
        let is_one = |cell: &Cell| alone.iter().filter_map(its).any(|own| Rc::ptr_eq(own, cell));
        let end = from.end.min(stack.len());
        for slot in stack.get_mut(from.start.min(end)..end).into_iter().flatten() {
            let shares = match slot {
                Value::Func(f) => match &f.body {
                    FnBody::Compiled(f) => f.captures.all().iter().any(|captured| match captured {
                        Capture::Cell(cell) => is_one(cell),
                        Capture::Value(_) => false,
                    }),
                    FnBody::Walked(_) => false,
                },
                _ => false,
            };
            if shares {
                overwrite(slot, Value::Null);
            }
        }
    }

    /// The bytecode goes on where such a body stopped, and there functions may share these variables:
    /// each lies in a cell again. Where the bytecode would have none yet it makes one, with what the
    /// register has, and never asks which one it was before that.
    #[inline(never)]
    fn puts_into_cells(&mut self, alone: &[usize], base: usize) {
        for r in alone {
            let i = base.saturating_add(*r);
            if let (Some(slot), Some(carried)) = (self.stack.get_mut(i), self.cells.get_mut(i)) {
                *carried = Some(cell(std::mem::replace(slot, Value::Null)));
            }
        }
    }

    /// The frames of a body's calls in place can be made whenever somebody has
    /// to see one: so many calls may still nest, there is room for their records,
    /// and the register stack reaches as far as the functions' registers do; with a
    /// window for each, as a frame of it would have on this machine.
    #[inline(never)]
    fn has_room_in_place(&mut self, calls: &native::Calls, base: usize) -> bool {
        let end = base.saturating_add(calls.regs);
        if self.interp.calls_left() < calls.deep || self.grow_to(end, Span::default()).is_err() {
            return false;
        }
        self.make_window(base.saturating_add(calls.last));
        true
    }

    /// Enter the body `body` at resume index `at` on the frame on top,
    /// at pc `pc`, and come back with how it stopped (2.3, 2.4).
    /// It stops at `pc` with nothing run where there is no room for the calls
    /// it has in place.
    /// A body of an earlier build than the program has now isn't entered
    /// ([`BodyFlow::Another`]).
    ///
    /// Before: the context is set up with the steps left of the budget,
    /// the depth left, the frame's address (R(0)), the frame's loop
    /// nesting, and the room there is for calls that machine code makes by
    /// itself. After: what [`BodyHost::stopped`] does. On [`Stop::At`], the
    /// frame's pc is set to `pc` and the driver runs the instruction at
    /// `pc` itself; where the body set the mark of a guess's leave in
    /// the context's flags, the leave is first counted as a failed
    /// guess of the body ([`Native::left`]). On [`Stop::Raised`],
    /// the frame's pc is set to the raising instruction's and the error
    /// the host kept is returned.
    /// On [`Stop::Defect`], an internal error names the function and pc.
    #[inline(never)]
    fn enter_body_at(
        &mut self,
        program: &Rc<Program>,
        proto: &Proto,
        base: usize,
        pc: usize,
        body: &BodyEntry,
        at: u32,
    ) -> Result<BodyFlow, Fault> {
        // A build may have come since the driver found this body: while a builtin made
        // a callback, or while a body was in a call. The new build has the code of its
        // own bodies alone, and their resume points can be others.
        if program.builds.get() != 0 {
            let func = self.frames.last().map_or(0, |f| f.func as usize);
            if !program.native().is_some_and(|now| now.is_its(func, body)) {
                #[cfg(test)]
                FOUND_AGAIN.with(|n| n.set(n.get() + 1));
                return Ok(BodyFlow::Another);
            }
        }
        let calls = body.calls();
        let regs = calls.map_or(0, |calls| calls.regs).max(proto.reg_count);
        let has_room = calls.is_none_or(|calls| self.has_room_in_place(calls, base));
        let most = self.room_for_calls(program, base.saturating_add(regs));
        let Some(most) = most.filter(|_| has_room) else {
            // The bytecode goes on, which has each limit where it is.
            return Ok(BodyFlow::At(pc));
        };
        // Its own registers are the body's to look at, which knows what is read.
        self.leave_nothing_from(base.saturating_add(proto.reg_count));
        if let Some(calls) = calls.filter(|calls| !calls.alone.is_empty()) {
            if !self.takes_out_of_cells(calls, (base, proto.reg_count)) {
                return Ok(BodyFlow::At(pc));
            }
        }
        #[cfg(test)]
        native::ENTERED.with(|n| n.set(n.get() + 1));
        #[cfg(test)]
        native::PLACING.with(|p| {
            if let Some(placing) = &mut *p.borrow_mut() {
                placing.program = Some(Rc::clone(program));
            }
        });
        #[cfg(test)]
        native::CALLING.with(|c| {
            if let Some(calling) = &mut *c.borrow_mut() {
                calling.program = Some(Rc::clone(program));
            }
        });
        let (budget, until) = body.share_of(self.interp);
        let depth = i64::try_from(self.interp.calls_left()).unwrap_or(i64::MAX);
        let (calls_now, loops) = self.interp.depth();
        let Some(frame) = self.frames.last_mut() else {
            return Err(Box::new(broken("an empty call stack", Span::default())));
        };
        // The instruction's pc is where an error raised inside the body
        // is offered to the tries.
        frame.pc = pc;
        // The host stands here first, and machine code may leave it here.
        frame.marks = HERE;
        frame.set_depth(calls_now, loops.saturating_sub(frame.loops()));
        let func = frame.func as usize;
        let made = *frame;
        let number = self.frames.len() - 1;
        let Some(frame_ptr) = frame_r0(&mut self.stack, base) else {
            return Err(Box::new(broken(
                "a frame whose R(0) is past its stack",
                proto.spans.get(pc).copied().unwrap_or_default(),
            )));
        };
        let native = program.native().ok_or_else(|| {
            broken(
                "a body entered on a program without native code",
                proto.spans.get(pc).copied().unwrap_or_default(),
            )
        })?;
        // Machine code calls the function by itself from its first call on
        // that the VM made and could make so.
        if pc == 0 && !program.functions.is_open(func) && proto.can_be_called() {
            native.opens(&program.functions, func, body);
        }
        let mut ctx = NativeCtx::new(budget, depth);
        ctx.frame = frame_ptr;
        ctx.functions = program.functions.first();
        ctx.ways = program.ways.start();
        ctx.letters = program.letters.get();
        // The counts of the resume point the body is entered at, found
        // here once: every step the body counts in this entry is that
        // point's, wherever the body stops.
        let pair = body.pair(at).ok_or_else(|| {
            broken(
                "a body entered at a resume point it has no counts for",
                proto.spans.get(pc).copied().unwrap_or_default(),
            )
        })?;
        // The host borrows this machine exclusively for the body's run.
        let mut host = $Host {
            m: self,
            program,
            native,
            number,
            entry: Entry {
                number,
                runs: (native, body, at),
            },
            most,
            proto,
            base,
            body,
            at,
            pair,
            patient: native.patient(),
            last_given: budget,
            until,
            raised: None,
            quick_raised: false,
            again_raised: false,
            own: None,
            made: None,
        };
        host.show_room(&mut ctx);
        // The body of a function that machine code can call begins as one that is
        // called: it is lent the arguments, and comes back with the result.
        let mut gives = Value::Null;
        let bits = if pc == 0 && func != 0 && proto.can_be_called() {
            host.made = Some(made);
            let mut args = NOTHING_LENT;
            let own = (base, proto.arity);
            swap_registers(&mut host.m.stack, own, &mut args);
            let closure = host.m.closures.get(made.up as usize);
            let on = Record::Ours(closure.map(cig_native::block::address_of));
            let lends = (&args, &mut gives);
            let mut bits = native.call_body(body, on, lends, &mut ctx, &mut host);
            host.has_its_record();
            if bits == layout::REFUSED {
                swap_registers(&mut host.m.stack, own, &mut args);
                bits = native.$enter(body, at, &mut gives, &mut ctx, &mut host);
            }
            is_over(args, proto.arity);
            bits
        } else {
            native.$enter(body, at, &mut gives, &mut ctx, &mut host)
        };
        let stop = if layout::returned(bits).is_some() {
            // The function got to its return, wherever the body was entered. The VM returns
            // from the frame, with that.
            let (pc, r) = proto.ret.unwrap_or_default();
            if let Some(to) = host.m.stack.get_mut(base.saturating_add(r as usize)) {
                overwrite(to, gives);
            }
            NativeStop::At(pc)
        } else {
            NativeStop::from_bits(bits).unwrap_or(NativeStop::Defect(0))
        };
        host.stopped(&mut ctx, stop)
    }

    /// The call `d` of the frame on top, made as machine code makes one
    /// ([`cig_native::frames`]): where the function's row is open its body is
    /// entered and lent the arguments, and there is no frame for it until the
    /// runtime has to look, which is seldom.
    ///
    /// The host stands at the caller's frame, which has no body, or is not in
    /// it: it runs the bytecode. So what is counted there is the called body's.
    #[inline(never)]
    fn call_body(
        &mut self,
        program: &Rc<Program>,
        proto: &Proto,
        base: usize,
        d: &DecodedInstr,
        (func, reg): (usize, usize),
    ) -> Result<Called, Fault> {
        if !program.functions.is_open(func) {
            return Ok(Called::Not);
        }
        let native = program.native();
        let body = native.and_then(|native| Some((native, native.held_body(func)?)));
        let Some((native, body)) = body else {
            return Ok(Called::Not);
        };
        let Some(pair) = body.pair(0) else {
            return Ok(Called::Not);
        };
        let end = base.saturating_add(proto.reg_count);
        let Some(most) = self.room_for_calls(program, end) else {
            return Ok(Called::Not);
        };
        if self.interp.takes_samples() {
            proto.goes_into_code(d.pc);
        }
        if !proto.plain {
            // The result goes to a register, and to no cell one carries.
            if self.cells.get(reg).is_some_and(Option::is_some) {
                return Ok(Called::Not);
            }
            self.hand_over(reg.saturating_add(1), d.b_u as usize, end);
        }
        // The function's arguments are all it finds, whatever the caller had there.
        let takes = program.funcs.get(func).map_or(0, |f| f.arity);
        let first = reg.saturating_add(1);
        self.reaches(end);
        self.leave_nothing_from(first.saturating_add(takes));
        let (budget, until) = body.share_of(self.interp);
        let depth = i64::try_from(self.interp.calls_left()).unwrap_or(i64::MAX);
        let (calls_now, loops) = self.interp.depth();
        let Some(r0) = frame_r0(&mut self.stack, first) else {
            return Ok(Called::Not);
        };
        let Some(frame) = self.frames.last_mut() else {
            return Ok(Called::Not);
        };
        frame.marks = HERE;
        frame.set_depth(calls_now, loops.saturating_sub(frame.loops()));
        let number = self.frames.len() - 1;
        let mut ctx = NativeCtx::new(budget, depth);
        ctx.frame = r0;
        ctx.functions = program.functions.first();
        ctx.ways = program.ways.start();
        ctx.letters = program.letters.get();
        let (mut args, mut gives) = (NOTHING_LENT, Value::Null);
        swap_registers(&mut self.stack, (first, takes), &mut args);
        let mut host = $Host {
            m: self,
            program,
            native,
            number,
            entry: Entry {
                number,
                runs: (native, body, 0),
            },
            most,
            proto,
            base,
            body,
            at: 0,
            pair,
            patient: native.patient(),
            last_given: budget,
            until,
            raised: None,
            quick_raised: false,
            again_raised: false,
            own: None,
            made: None,
        };
        host.show_room(&mut ctx);
        let lends = (&args, &mut gives);
        let on = Record::Its(NEW | d.pc);
        let called = native.call_body(body, on, lends, &mut ctx, &mut host);
        // The VM goes on with the frame that made the call.
        host.m.reaches(base.saturating_add(proto.reg_count));
        match called {
            _ if layout::returned(called).is_some() => {
                host.count_down_to(ctx.steps_left);
                if matches!(d.op, Op::CALLM | Op::CALLM_L) {
                    // The function's value lies above the caller's registers.
                    if let Some(its) = self.stack.get_mut(reg) {
                        overwrite(its, Value::Null);
                    }
                }
                if let Some(to) = self.stack.get_mut(base.saturating_add(d.a as usize)) {
                    overwrite(to, gives);
                }
                is_over(args, takes);
                Ok(Called::Returned)
            }
            layout::REFUSED => {
                swap_registers(&mut self.stack, (first, takes), &mut args);
                Ok(Called::Not)
            }
            bits => {
                is_over(args, takes);
                let stop = NativeStop::from_bits(bits).unwrap_or(NativeStop::Defect(0));
                host.stopped(&mut ctx, stop)?;
                Ok(Called::Stopped)
            }
        }
    }
}
    };
}

bodied_machine!(Bodied, BodyHost, enter_body);

/// For how many registers a machine has room whose functions have machine code: for as many as
/// the VM lets a script have ([`Machine::grow_to`]), or as fit in what one room may take.
pub(crate) fn room_for_registers() -> usize {
    let most = crate::value::max_alloc() / crate::value::COUNTED as usize;
    most.min(cig_native::room::most() / size_of::<Value>())
}

impl<'i, T: Tier> Machine<'i, T> {
    /// A machine with nothing on it, on the vectors the last one gave back.
    #[inline(always)]
    fn start(interp: &'i mut Interp, window: bool) -> Machine<'i, T> {
        #[cfg(test)]
        MACHINES.with(|n| n.set(n.get() + 1));
        let regs = interp.vm_regs.pop().unwrap_or_default();
        Machine {
            tier: std::marker::PhantomData,
            interp,
            stack: regs.stack,
            cells: regs.cells,
            frames: regs.frames,
            tries: regs.tries,
            burns: regs.burns,
            closures: regs.closures,
            high: 0,
            window: match window {
                true => 0,
                false => WITHOUT_A_WINDOW,
            },
        }
    }
}

impl<T: Tier> Machine<'_, T> {
    /// Run function `index` of `program` from the machine's first register
    /// to its return or its error, on a machine whose frames are all gone:
    /// `args` in its first registers, the rest of its own null and without
    /// a cell, in a frame with nothing open. Its frames are gone after it.
    #[inline(always)]
    fn run_first(
        &mut self,
        program: &Rc<Program>,
        index: usize,
        proto: &Proto,
        closure: Option<&Rc<Function>>,
        args: impl IntoIterator<Item = Value>,
    ) -> Result<Value, Fault> {
        if self.stack.len() < proto.reg_count {
            let first = proto.spans.first().copied().unwrap_or_default();
            self.grow_to(proto.reg_count, first)?;
        }
        let mut own = self.stack.iter_mut().take(proto.reg_count);
        for (a, slot) in args.into_iter().zip(own.by_ref()) {
            overwrite(slot, a);
        }
        for slot in own {
            overwrite(slot, Value::Null);
        }
        if !proto.plain {
            self.forget_cells(0, proto.reg_count);
        }
        let up = match closure {
            None => NO_UPVALUES,
            Some(f) => {
                self.closures.push(Rc::clone(f));
                0
            }
        };
        let mut entry = Frame::new(index, 0, 0, up, 0, 0);
        entry.held_calls = 0;
        self.frames.push(entry);
        let result = self.exec(program, Ok(None));
        // Whatever stopped the run, the interpreter's depth and loop
        // counters go back to what they were, as the tree-walker's do on
        // its way out.
        while let Some(f) = self.frames.pop() {
            self.release(&f);
        }
        debug_assert!(
            self.closures.is_empty(),
            "a frame that ended still holds the closure it ran"
        );
        // A frame that returned took its cells with it; one an error left
        // did not, and the next call starts on the same registers.
        if result.is_err() && index != 0 {
            self.forget_cells(0, self.cells.len());
        }
        result
    }

    /// Make the register stack `len` long when it is shorter. It is shrunk
    /// nowhere but at a sample ([`Machine::leave_nothing_at_a_sample`]): a frame
    /// that returns leaves its registers to the next frame
    /// that starts there. Its length is at most the deepest chain of
    /// frames' registers (each frame starts inside its caller's), so the
    /// depth limit (`E506`) times the largest frame; `check_alloc`'s
    /// ceiling (`E514`) refuses it first.
    fn grow_to(&mut self, len: usize, span: Span) -> Result<(), Fault> {
        if len <= self.stack.len() {
            return Ok(());
        }
        crate::value::check_values(len as u128, "the VM's registers", span)?;
        // Where they stay where they are there is room for as many as that lets through, but
        // for a process with a limit on its addresses ([`room_for_registers`]).
        if !self.stack.grow_to(len) {
            return Err(crate::value::no_memory("the VM's registers", span).into());
        }
        self.cells.resize(len, None);
        Ok(())
    }

    /// How many frames there can be in all while machine code runs whose own registers end at
    /// `end`: as many calls as may nest, and as have a place for their registers. A body takes no
    /// more than [`layout::REGISTERS`] for each, and asks nobody. What a call is made with is
    /// written to the next place before the call is refused, so one stays free. The first register
    /// there is the VM's too from here on: a function lies in it that is called by its value.
    ///
    /// Machine code has the addresses of its registers and of its calls' records in registers of
    /// the processor's, over calls and whatever it has the VM do. So before any runs on this
    /// machine they are where they stay from then on. `None` where the system has no memory
    /// of that length, or there is no such place left: then the bytecode runs.
    ///
    /// Where there are few places left more are opened, and so it is where nearly as many calls are
    /// nested as there are places in all: most functions have a few registers and not a place full
    /// of them, and a body below has come to its bound all the same.
    #[inline(always)]
    fn room_for_calls(&mut self, program: &Program, end: usize) -> Option<Most> {
        if !self.stack.stay() && !self.moves_in(program) {
            return None;
        }
        let (there, open) = (self.frames.len(), self.stack.capacity());
        let soon = there.saturating_add(FEW).min(crate::interp::MAX_CALL_DEPTH);
        if places(open, end) < FEW || places(open, 0) < soon {
            self.opens_more(end);
        }
        self.grow_to(end.saturating_add(1), Span::default()).ok()?;
        let left = self.interp.calls_left().min(native::bodies_that_fit());
        let most = Most {
            records: there,
            there,
            nest: there.saturating_add(left),
            end,
            open: 0,
        };
        let open = self.stack.capacity();
        (places(open, end) > 0).then(|| most.with(open))
    }

    /// There are more places for calls behind `end` from here on, if there is room for more, and
    /// records for as many.
    #[cold]
    #[inline(never)]
    fn opens_more(&mut self, end: usize) {
        self.stack
            .opens(end.saturating_add(FEW * layout::REGISTERS as usize));
        let all = places(self.stack.capacity(), 0);
        self.frames
            .opens(all.min(crate::interp::MAX_CALL_DEPTH) + 2);
    }

    #[cold]
    #[inline(never)]
    fn moves_in(&mut self, program: &Program) -> bool {
        let moved = self.has_a_place_to_stay();
        if let Some(native) = program.native().filter(|_| !moved) {
            native.has_no_room();
        }
        moved
    }

    fn has_a_place_to_stay(&mut self) -> bool {
        /// What the system has refused it once, it will refuse again.
        static IS_REFUSED: std::sync::atomic::AtomicBool =
            std::sync::atomic::AtomicBool::new(false);
        use std::sync::atomic::Ordering::Relaxed;
        let most = room_for_registers();
        #[cfg(test)]
        let most = most.min(ROOM_FOR.with(std::cell::Cell::get));
        if most == 0 || IS_REFUSED.load(Relaxed) {
            return false;
        }
        // More calls are open than this machine has frames: the others are another's.
        let is_inside = self.interp.depth().0 as usize > self.frames.len();
        let first = match is_inside {
            true => AT_FIRST_INSIDE,
            false => AT_FIRST,
        };
        // A frame for each call that can nest ([`Interp::enter_call`]), one for what the machine
        // was made for, and one behind the last ([`Frames::room`]).
        let settled = self
            .frames
            .settle(crate::interp::MAX_CALL_DEPTH + 2, first + 2)
            && self.stack.settle(most, first * layout::REGISTERS as usize);
        IS_REFUSED.store(!settled, Relaxed);
        settled
    }

    /// The VM runs a frame whose registers end there, or put what a call is made with
    /// up to there: any of those may own something ([`Machine::high`]).
    #[inline(always)]
    fn reaches(&mut self, end: usize) {
        if T::BODIED && end > self.high {
            self.high = end;
        }
    }

    /// Machine code goes on, and whatever ran before it left what it had in its
    /// registers: from `from` on none owns anything after this. Each is let go of
    /// once, which is what the next frame there would have done.
    #[inline(always)]
    fn leave_nothing_from(&mut self, from: usize) {
        if self.high > from {
            self.let_go_from(from);
        }
        debug_assert!(
            (self.stack.iter().skip(from)).all(|v| !owns_memory(v)),
            "something is left in a register above a body's"
        );
    }

    /// A `call` or a method's call goes to a function that runs in registers of its own, or to
    /// a builtin. What the last frames above this one had is still there, and nobody would
    /// write over it for as long as the call takes. (Machine code that has the runtime make
    /// such a call knows that nothing is left there: [`lies_from`].)
    #[inline(always)]
    fn leave_nothing_above(&mut self, proto: &Proto, base: usize) {
        if T::BODIED {
            self.leave_nothing_from(base.saturating_add(proto.reg_count));
        }
    }

    /// The run takes a sample. Whatever frames that ended have left above the one that runs is
    /// let go of here (decision 0037, section 4). The next frame there would do that, but it can
    /// be long in coming: a script that reads all it has in one function and goes on with it in
    /// a loop had both at once, to its end.
    ///
    /// A machine without bodies doesn't know how far such registers go ([`Machine::high`]), so it
    /// looks at all there are. Then it gives them back, and doesn't look at them the next time.
    #[cold]
    #[inline(never)]
    fn leave_nothing_at_a_sample(&mut self, program: &Program) {
        let Some((base, func)) = self.frames.last().map(|frame| (frame.base, frame.func)) else {
            return;
        };
        let regs = program.funcs.get(func as usize).map(|f| f.reg_count);
        let from = base.saturating_add(regs.unwrap_or_default());
        if !T::BODIED {
            self.high = self.stack.len();
        }
        self.leave_nothing_from(from);
        if !T::BODIED {
            let keeps = from.max(base.saturating_add(REG_WINDOW));
            self.stack.truncate(keeps);
            self.cells.truncate(keeps);
        }
        if self.window != NO_WINDOW {
            // Whatever it was made for, it runs for long.
            self.window = 0;
        }
    }

    /// Most registers have nothing. So they are read four at a time, and only the ones that
    /// have something are written to.
    #[inline(never)]
    fn let_go_from(&mut self, from: usize) {
        let high = std::mem::replace(&mut self.high, from).min(self.stack.len());
        let left = self.stack.get_mut(from..high).unwrap_or_default();
        let owns = |tag: u8| tag >= cig_native::value::OWNS;
        let goes = |slot: &mut Value| {
            if owns(slot.tag()) {
                overwrite(slot, Value::Null);
            }
        };
        let mut fours = left.chunks_exact_mut(4);
        for four in &mut fours {
            if owns(four.iter().fold(0, |tags, v| tags | v.tag())) {
                four.iter_mut().for_each(goes);
            }
        }
        fours.into_remainder().iter_mut().for_each(goes);
    }

    /// The registers `from..to` carry no cell from now on. Only a frame
    /// whose function has a `cellnew` makes cells, and only in its own
    /// registers, so this runs for those frames alone: when one ends, and
    /// for a caller's registers above a call's result when it calls. A cell
    /// closures hold still may be held by nothing but them ([`crate::holds`]).
    fn forget_cells(&mut self, from: usize, to: usize) {
        let to = to.min(self.cells.len());
        if let Some(cells) = self.cells.get_mut(from.min(to)..to) {
            let mut shared = false;
            for slot in cells.iter_mut() {
                match slot {
                    Some(cell) if Rc::strong_count(cell) > 1 => shared = true,
                    _ => *slot = None,
                }
            }
            if shared {
                shared_cells_end(cells);
            }
        }
    }

    /// The run is over: every vector emptied (each register's value and
    /// cell dropped here, as a machine of its own dropped them) and given
    /// back to the interpreter for the next run, unless the stack grew
    /// past [`KEPT_REGISTERS`].
    fn give_back(self) {
        let Machine {
            interp,
            mut stack,
            mut cells,
            mut frames,
            mut tries,
            mut burns,
            mut closures,
            high: _,
            window: _,
            tier: _,
        } = self;
        stack.clear();
        cells.clear();
        frames.clear();
        tries.clear();
        burns.clear();
        closures.clear();
        let is_small = stack.capacity() <= KEPT_REGISTERS || stack.stay();
        if is_small && interp.vm_regs.len() < KEPT_SETS {
            interp.vm_regs.push(Regs {
                stack,
                cells,
                frames,
                tries,
                burns,
                closures,
            });
        }
    }

    /// A frame ends (it returned, an error left it, or the run stopped):
    /// what it opened and what it holds on the interpreter's counts go.
    #[inline]
    fn release(&mut self, f: &Frame) {
        if self.burns.len() > f.burns as usize {
            self.release_burns(f.burns as usize);
        }
        if self.tries.len() > f.tries as usize {
            self.tries.truncate(f.tries as usize);
        }
        if f.up != NO_UPVALUES {
            self.closures.truncate(f.up as usize);
        }
        let held = f.nest.saturating_add(f.held_nest);
        if held != 0 {
            self.interp.loop_depth = self.interp.loop_depth.saturating_sub(held);
        }
        for _ in 0..f.held_calls {
            self.interp.leave_call();
        }
    }

    /// Burns still open in a frame that ends were left by an internal
    /// error: given back as an error leaves them, with nothing recorded.
    #[cold]
    fn release_burns(&mut self, from: usize) {
        while self.burns.len() > from {
            let Some(b) = self.burns.pop() else { break };
            if b.comp.as_ref().is_some_and(|c| c.open) {
                self.interp.compensate_close();
            }
            self.interp.burn_close(b.unlit);
        }
    }

    /// The tries open in the current frame.
    fn frame_tries(&self) -> usize {
        let from = self.frames.last().map_or(0, |f| f.tries as usize);
        self.tries.len().saturating_sub(from)
    }

    /// Whether a `try` of the current frame's function, which is `proto`, takes what is
    /// raised at `pc`.
    fn catches(&self, proto: &Proto, pc: usize) -> bool {
        match &proto.quiet {
            Some(quiet) => self.lands(quiet, pc).is_some(),
            None => self.frame_tries() != 0,
        }
    }

    /// Where what is raised at `pc` lands in a function that is quiet. Once the script has
    /// asked for its end no catch takes it.
    fn lands<'q>(&self, quiet: &'q Quiet, pc: usize) -> Option<&'q Takes> {
        match self.interp.exit_requested {
            None => quiet.at(pc),
            Some(_) => quiet.after_exit(pc),
        }
    }

    /// The burns open in the current frame.
    fn frame_burns(&self) -> usize {
        let from = self.frames.last().map_or(0, |f| f.burns as usize);
        self.burns.len().saturating_sub(from)
    }

    /// What the current frame's closure captured, one for each upvalue
    /// (none when it captured nothing).
    #[inline(always)]
    fn frame_captures(&self) -> &[Capture] {
        match self.frames.last() {
            Some(f) => captured(&self.closures, f),
            None => &[],
        }
    }

    /// `R(r)`: the register's value, or its cell's when it carries one.
    fn get(&self, base: usize, r: u32, span: Span) -> Result<Value, Fault> {
        self.get_abs(base.saturating_add(r as usize), span)
    }

    fn get_abs(&self, i: usize, span: Span) -> Result<Value, Fault> {
        if let Some(Some(cell)) = self.cells.get(i) {
            return Ok(cell.borrow().clone());
        }
        self.stack
            .get(i)
            .cloned()
            .ok_or_else(|| broken("a register past its frame", span).into())
    }

    /// `R(r) = v`: into the register's cell when it carries one.
    fn set(&mut self, base: usize, r: u32, v: Value, span: Span) -> Result<(), Fault> {
        self.set_abs(base.saturating_add(r as usize), v, span)
    }

    fn set_abs(&mut self, i: usize, v: Value, span: Span) -> Result<(), Fault> {
        if let Some(Some(cell)) = self.cells.get(i) {
            *cell.borrow_mut() = v;
            return Ok(());
        }
        let slot = self
            .stack
            .get_mut(i)
            .ok_or_else(|| broken("a register past its frame", span))?;
        *slot = v;
        Ok(())
    }

    /// Whether `R(r)`, or the cell it carries, was a string or a list that nobody else
    /// holds and is longer by `more` now ([`Text::push`], [`takes_items`]). Nothing is
    /// changed where it wasn't.
    #[inline(never)]
    fn grows_by(&mut self, base: usize, r: u32, more: &Value) -> bool {
        let push = |place: &mut Value| match (place, more) {
            (Value::Str(text), Value::Str(more)) => Text::push_text(text, more),
            (Value::List(list), Value::List(more)) => takes_items(list, more),
            _ => false,
        };
        let i = base.saturating_add(r as usize);
        match (self.cells.get(i), self.stack.get_mut(i)) {
            (Some(Some(cell)), _) => push(&mut cell.borrow_mut()),
            (_, Some(place)) => push(place),
            _ => false,
        }
    }

    /// [`Machine::grows_by`] where `R(a)` has one more holder, and that's the field, the
    /// item or the shared variable into which the next instruction puts `R(a)`. That place
    /// is about to have the longer one anyway, and has it an instruction early: nobody looks
    /// in between. So `m.out = m.out + x` copies nothing.
    ///
    /// `d` is an `add`, an `addk` or an `interp.l` that writes the register of its first
    /// operand, and `more` what comes behind that one.
    #[inline(never)]
    fn grows_where_it_goes(
        &mut self,
        proto: &Proto,
        d: &DecodedInstr,
        base: usize,
        more: More<'_>,
    ) -> bool {
        let i = base.saturating_add(d.a as usize);
        if self.cells.get(i).is_some_and(Option::is_some) {
            // What it has lies in its cell, and in its place anything.
            return false;
        }
        let has_one_more = match self.stack.get(i) {
            Some(Value::Str(text)) => Text::holders(text) == 2,
            Some(Value::List(list)) => List::strong_count(list) == 2,
            _ => false,
        };
        if !has_one_more {
            return false;
        }
        // A part that says only when it's written how long it is may be a list or a map that
        // holds the place, and that's open below.
        let said = match &more {
            More::Parts(parts) => self.said_beforehand(proto, d, base, parts),
            More::One(_) => None,
        };
        let Some(own) = self.stack.get_mut(i) else {
            return false;
        };
        // Out of its register for that long, and back.
        let mut own = std::mem::replace(own, Value::Null);
        let regs = self.stack.get(base..).unwrap_or_default();
        let grown = self.where_it_goes(proto, base, d, |place| match (&mut own, &more) {
            (Value::Str(text), _) if is_this(place, text) => {
                // It may move when it grows. So the place lets go of it for that.
                *place = Value::Null;
                let grown = match (more, &said) {
                    (More::One(Value::Str(more)), _) => Text::push_text(text, more),
                    (More::One(_), _) => false,
                    (More::Parts(_), Some(said)) => Text::push(
                        text,
                        std::iter::once(Some(cig_native::text::Part::Written(said))),
                    ),
                    (More::Parts(parts), None) => {
                        let parts = parts.iter().map(|o| operand(regs, &proto.consts, *o));
                        Text::push(text, parts.map(crate::value::part_of))
                    }
                };
                *place = Value::Str(Text::clone(text));
                grown
            }
            (Value::List(list), More::One(Value::List(more))) => {
                let is_there = matches!(place, Value::List(is) if List::ptr_eq(is, list));
                is_there && list.takes(more)
            }
            _ => false,
        });
        if let Some(place) = self.stack.get_mut(i) {
            *place = own;
        }
        if let Some(said) = said {
            crate::value::no_longer_needed(said);
        }
        grown == Some(true)
    }

    /// What `parts` say, where one of them doesn't say beforehand how long that is, and the
    /// text in `R(a)` lies where it goes.
    fn said_beforehand(
        &self,
        proto: &Proto,
        d: &DecodedInstr,
        base: usize,
        parts: &[Operand],
    ) -> Option<String> {
        let regs = self.stack.get(base..)?;
        let Some(Value::Str(text)) = regs.get(d.a as usize) else {
            return None;
        };
        let parts = parts.iter().map(|o| operand(regs, &proto.consts, *o));
        let says_it = |part: Option<&Value>| crate::value::part_of(part).is_some();
        if parts.clone().all(says_it)
            || self.where_it_goes(proto, base, d, |place| is_this(place, text)) != Some(true)
        {
            return None;
        }
        crate::value::written(parts)
    }

    /// What `f` says of the place into which the instruction behind `d` puts what `d` makes:
    /// a field or an item that is there, or a variable that closures share. `None` where it
    /// does anything else.
    fn where_it_goes<A>(
        &self,
        proto: &Proto,
        base: usize,
        d: &DecodedInstr,
        f: impl FnOnce(&mut Value) -> A,
    ) -> Option<A> {
        let next = proto.code.get(d.pc as usize + d.width as usize)?.as_ref()?;
        if !puts_away(next, d.a) {
            return None;
        }
        let at = |r: u32| self.get(base, r, Span::default()).ok();
        match next.op {
            Op::SETFIELD => {
                let Value::Str(name) = proto.consts.get(next.b_u as usize)? else {
                    return None;
                };
                let Value::Map(map) = at(next.a)? else {
                    return None;
                };
                let mut map = map.try_borrow_mut().ok()?;
                map.get_mut(name).map(f)
            }
            Op::SETINDEX => match (at(next.a)?, at(next.b_u)?) {
                (Value::List(list), Value::Int(i)) => {
                    // (Where numbers lie as such there is no value, and no text or list to add to.)
                    let mut list = list.plain_mut()?;
                    let i = normalize_index(i, list.len())?;
                    list.get_mut(i).map(f)
                }
                (Value::Map(map), Value::Str(key)) => {
                    let mut map = map.try_borrow_mut().ok()?;
                    map.get_mut(&key).map(f)
                }
                _ => None,
            },
            Op::SETUP | Op::CELLSET => match self.frame_captures().get(next.a as usize)? {
                Capture::Cell(cell) => Some(f(&mut *cell.try_borrow_mut().ok()?)),
                Capture::Value(_) => None,
            },
            Op::MOV => {
                let cell = self.cells.get(base.checked_add(next.a as usize)?)?;
                let mut held = cell.as_ref()?.try_borrow_mut().ok()?;
                Some(f(&mut held))
            }
            _ => None,
        }
    }

    /// `R(r) = v` as a plain register: a cell it carried stays with the
    /// closures that captured it. The loop instructions write their item
    /// this way, so each turn starts free of the last turn's cell.
    fn put(&mut self, base: usize, r: u32, v: Value, span: Span) -> Result<(), Fault> {
        let i = base.saturating_add(r as usize);
        if self.cells.get(i).is_some_and(Option::is_some) {
            self.forget_cells(i, i.saturating_add(1));
        }
        let slot = self
            .stack
            .get_mut(i)
            .ok_or_else(|| broken("a register past its frame", span))?;
        *slot = v;
        Ok(())
    }

    /// `R(first..first+n)`, read: a call's arguments, an `exhale`'s values.
    fn window(&self, base: usize, first: u32, n: u32, span: Span) -> Result<Vec<Value>, Fault> {
        let start = base.saturating_add(first as usize);
        (start..start.saturating_add(n as usize))
            .map(|i| self.get_abs(i, span))
            .collect()
    }

    /// The current frame's upvalue `u`.
    fn upval(&self, u: u32, span: Span) -> Result<&Capture, Fault> {
        self.frame_captures()
            .get(u as usize)
            .ok_or_else(|| broken("an upvalue past the closure's", span).into())
    }

    /// Whether every upvalue in `ds` can be captured in the frame at
    /// `base`: its register is in the stack, or its upvalue in the
    /// closure's list.
    fn can_capture(&self, base: usize, ds: &[UpvalDesc]) -> bool {
        let ups = self.frame_captures().len();
        ds.iter().all(|d| match d.kind {
            UpvalKind::ParentLocal => base.saturating_add(usize::from(d.index)) < self.stack.len(),
            UpvalKind::ParentUpvalue => usize::from(d.index) < ups,
        })
    }

    /// What a new closure is given for its upvalue `d` in the frame at
    /// `base`, which [`Machine::can_capture`] said it can capture: a
    /// register's cell where it carries one and its value where not, and an
    /// upvalue as the frame's own closure has it.
    #[inline(always)]
    fn capture(&self, base: usize, d: &UpvalDesc) -> Option<Caught<'_>> {
        match d.kind {
            UpvalKind::ParentLocal => {
                let i = base.saturating_add(usize::from(d.index));
                if let Some(Some(cell)) = self.cells.get(i) {
                    return Some(Caught::Cell(cell));
                }
                self.stack.get(i).map(Caught::Value)
            }
            UpvalKind::ParentUpvalue => {
                let own = self.frame_captures().get(usize::from(d.index))?;
                Some(match own {
                    Capture::Value(v) => Caught::Value(v),
                    Capture::Cell(cell) => Caught::Cell(cell),
                })
            }
        }
    }

    /// The value `closure` makes of the program's function `child` in the
    /// frame at `base`. [`Machine::can_capture`] said it can take its
    /// upvalues there.
    #[inline(always)]
    fn closure(&self, program: &Rc<Program>, child: usize, of: &Head, base: usize) -> Value {
        function_over(program, child, of, |u| self.capture(base, u))
    }

    /// Run the frame on top, and those it goes back to, until the first one returns. `from`
    /// says how it got where it is, if that isn't an ordinary place: its body has just come
    /// back there ([`Machine::run_frame_code`]'s `just_at`), or an error was raised, which is
    /// offered to the tries first.
    fn exec(
        &mut self,
        program: &Rc<Program>,
        mut from: Result<Option<usize>, Fault>,
    ) -> Result<Value, Fault> {
        // The tests' plan of one recording asked for at once: it starts at
        // this machine's first instruction. In any other build a recording
        // is found at a `steps` ([`Machine::steps_at_the_stop`]).
        #[cfg(test)]
        if feedback::starts_in_tests(self.interp) {
            self.recorded(program)?;
        }
        loop {
            let ran = match std::mem::replace(&mut from, Ok(None)) {
                Ok(just_at) => self.run_frame_code(program, 0, just_at),
                Err(e) => Err(e),
            };
            match ran {
                Ok(Some(v)) => return Ok(v),
                // The driver left its loop with the run not over: the rest
                // is another machine's, or, by the tests' hook alone, a
                // recording is due. What the other machine answers is the
                // answer: an error among it has been offered to the tries.
                Ok(None) => {
                    if T::is_behind(program) {
                        return T::over(self, program);
                    }
                    #[cfg(test)]
                    self.recorded(program)?;
                }
                Err(e) => self.unwind::<false>(program, e)?,
            }
        }
    }

    /// The recording that is due, carried with every error on the way
    /// offered to the tries, until the driver has the frames again: the
    /// recording has ended, or the entry frame is about to return. A
    /// builtin's call of a function that counts no step comes here, and
    /// the tests' two starts: a plan that asked at once, and the driver's
    /// hook.
    fn recorded(&mut self, program: &Rc<Program>) -> Result<(), Fault> {
        loop {
            match T::carry(self, program) {
                Err(e) => self.unwind::<true>(program, e)?,
                Ok(()) => return Ok(()),
            }
        }
    }

    /// Run the current frame's instructions until it calls, returns or
    /// raises. `Some(v)` when the entry frame returned `v`. The frame and
    /// its function are looked up once, not per instruction; the frame's
    /// pc is kept current after each one, which is where an error raised
    /// by the next is offered to the tries.
    ///
    /// **Bodies.** When the frame on top has a body ([`Native::body_of`])
    /// and its pc is a resume point of it, the VM enters the body at that
    /// pc (2.1), except right after a body returned [`Stop::At`] at this
    /// pc (2.4): so one instruction runs between the body's stop and the
    /// next entry. Between two resume points a function with a body
    /// runs on the same fast loop as one without
    /// ([`Machine::run_fast_between`]), reading a table of its
    /// instructions that has none where a resume point is: the loop
    /// stops there with no test an instruction. The test for "has this
    /// function a body" is done when the frame on top changes, not per
    /// instruction.
    ///
    /// **A call under a body.** `floor` is how many frames are not this
    /// loop's to run: none for a run's own loop. A body's `run` that
    /// carries a call through to its return ([`BodyHost::call_through`])
    /// runs this loop again with the frames below the callee's as its
    /// floor, and the loop comes back with `None` when a return has
    /// brought the stack down to them. Only a machine with bodies is ever
    /// given a floor. Where the callee is one that machine code entered by
    /// itself, its body has come back `At` a pc already, `just_at`
    /// ([`BodyHost::carry`]).
    ///
    /// A function of its own, never part of a caller: a run and a builtin's
    /// calls both start it ([`Machine::exec`]), and folded into that one
    /// it was laid out again, at 5 to 12 instructions a turn of a loop on
    /// the general path.
    #[inline(never)]
    fn run_frame_code(
        &mut self,
        program: &Rc<Program>,
        floor: usize,
        just_at: Option<usize>,
    ) -> Result<Option<Value>, Fault> {
        let (mut pc, mut base, mut proto) = self.top(program)?;
        let mut body = match T::BODIED {
            true => body_of_top(program, self.frames.last(), proto),
            false => None,
        };
        // When the last thing that happened was a body coming back `At`
        // this pc, the VM runs that instruction before entering the body
        // again: it is cleared the moment any instruction runs or the
        // frame on top changes.
        let mut just_at = just_at;
        loop {
            #[cfg(test)]
            DRIVEN.with(|n| n.set(n.get() + 1));
            if T::BODIED {
                // Enter the body when the pc is a resume point of it.
                if let Some(b) = body {
                    if just_at != Some(pc) {
                        if let Some(at) = b.at(pc) {
                            if has_body_room() {
                                match T::enter(self, program, proto, base, pc, b, at)? {
                                    BodyFlow::At(new_pc) => pc = new_pc,
                                    BodyFlow::Inside => {
                                        (pc, base, proto) = self.top(program)?;
                                        let top = self.frames.last();
                                        body = body_of_top(program, top, proto);
                                    }
                                    BodyFlow::Another => {
                                        let top = self.frames.last();
                                        body = body_of_top(program, top, proto);
                                        continue;
                                    }
                                }
                                just_at = Some(pc);
                                continue;
                            }
                            // No room on the stack: the bytecode runs,
                            // which is always right.
                        }
                    }
                }
                just_at = None;
            }
            // A function whose registers carry cells runs on the loop as
            // any does: it stops at each instruction that names such a
            // register ([`Word::LEFT`]), and the general path, below,
            // reads and writes the cell.
            #[cfg(test)]
            let fast = proto.plain || !CELLS_GENERAL.with(std::cell::Cell::get);
            #[cfg(not(test))]
            let fast = true;
            match body {
                _ if proto.plain => {
                    let (from, on) = (pc, (proto, body));
                    let (at, top) = self.run_fast_frames(program, on, pc, base, floor)?;
                    pc = at;
                    let switched = top != OnTop::TheSame;
                    if switched {
                        // The callee a body's `run` was carrying has
                        // returned: the frame on top is that body's.
                        if T::BODIED && self.frames.len() <= floor {
                            return Ok(None);
                        }
                        // Calls and returns went by in the loop: the frame
                        // on top is another, and carries the pc.
                        (pc, base, proto) = self.top(program)?;
                        if T::BODIED {
                            body = body_of_top(program, self.frames.last(), proto);
                        }
                    }
                    if T::BODIED && top == OnTop::CameBack {
                        just_at = Some(pc);
                        continue;
                    }
                    // Where the body on top can be entered. (Not where it has
                    // just come back from, with nothing run since.)
                    let moved = switched || pc != from;
                    if T::BODIED && moved && body.is_some_and(|b| b.at(pc).is_some()) {
                        continue;
                    }
                }
                // With cells, its calls and returns are the general
                // path's as well.
                None => {
                    if fast && !proto.lines().stop(pc) {
                        pc = self.run_fast(proto, pc, base)?;
                    }
                }
                // And with a body as well.
                Some(b) => {
                    if fast {
                        let from = pc;
                        pc = self.run_beside(proto, b, pc, base)?;
                        if pc != from && b.at(pc).is_some() {
                            continue;
                        }
                    }
                }
            }
            #[cfg(test)]
            if floor == 0 && feedback::asks_in_tests(self.interp, proto) {
                if let Some(f) = self.frames.last_mut() {
                    f.pc = pc;
                }
                return Ok(None);
            }
            let Some(Some(d)) = proto.code.get(pc) else {
                let span = proto.spans.get(pc).copied().unwrap_or_default();
                return Err(broken("a pc that starts no instruction", span).into());
            };
            // A call of a function whose body machine code may enter is made as
            // machine code makes it, from a function with cells too.
            if let (true, Some(of)) = (T::BODIED, self.called(program, base, d)) {
                match T::call(self, program, proto, base, d, of)? {
                    Called::Returned => {
                        pc += d.width as usize;
                        continue;
                    }
                    Called::Stopped => {
                        (pc, base, proto) = self.top(program)?;
                        body = body_of_top(program, self.frames.last(), proto);
                        just_at = Some(pc);
                        continue;
                    }
                    Called::Not => {}
                }
            }
            // A call of a compiled function of this program, a return and
            // a tail call switch frames here, without `step`: the frame's
            // pc is written when it is left (at a call) or when an error
            // leaves the instruction, and the position is looked up only
            // for an error.
            #[cfg(feature = "bench-stats")]
            let timer = matches!(d.op, Op::CALL | Op::CALLF | Op::RET | Op::TAILCALL)
                .then(|| stats::start(d.op));
            let switched = match d.op {
                Op::CALL => self
                    .call_here(program, proto, d, base)
                    .map(|c| c.then_some(None)),
                Op::CALLF => self
                    .callf_here(program, proto, d, base)
                    .map(|()| Some(None)),
                Op::RET => self.ret_here::<false>(program, proto, d, base).map(Some),
                Op::TAILCALL => self
                    .tail_here(program, proto, d, base)
                    .map(|c| c.then_some(None)),
                _ => Ok(None),
            };
            // One left to the general path (`Ok(None)`) is counted there.
            #[cfg(feature = "bench-stats")]
            if let (Some(timer), false) = (timer, matches!(switched, Ok(None))) {
                stats::stop(timer);
            }
            match switched {
                Ok(None) => {}
                Ok(Some(Some(v))) => return Ok(Some(v)),
                Ok(Some(None)) => {
                    // The callee a body's `run` was carrying has
                    // returned: the frame on top is that body's.
                    if T::BODIED && self.frames.len() <= floor {
                        return Ok(None);
                    }
                    (pc, base, proto) = self.top(program)?;
                    if T::BODIED {
                        body = body_of_top(program, self.frames.last(), proto);
                    }
                    continue;
                }
                Err(e) => {
                    // `ret_here` places its own error (the frame may be
                    // gone by then).
                    if d.op != Op::RET {
                        if let Some(f) = self.frames.last_mut() {
                            f.pc = pc;
                        }
                    }
                    return Err(e);
                }
            }
            #[cfg(feature = "bench-stats")]
            let timer = stats::start(d.op);
            // The general path: the frame's pc is where an error from this
            // instruction is offered to the tries. `Machine::record` is this
            // path a second time, from the decode above to the end of the
            // loop, with the observer in front: keep the two the same.
            if let Some(f) = self.frames.last_mut() {
                f.pc = pc;
            }
            let span = proto.spans.get(pc).copied().unwrap_or_default();
            let flow = self.step(program, proto, d, base, span);
            #[cfg(feature = "bench-stats")]
            stats::stop(timer);
            match flow? {
                Flow::Next(next) => {
                    pc = next;
                    if let Some(f) = self.frames.last_mut() {
                        f.pc = next;
                    }
                }
                // A call or a return: the loop goes on in the frame on top
                // now, without going back through `exec`.
                Flow::Return(v) => {
                    if let Some(v) = self.ret::<false>(program, v, span)? {
                        return Ok(Some(v));
                    }
                    if T::BODIED && self.frames.len() <= floor {
                        return Ok(None);
                    }
                    (pc, base, proto) = self.top(program)?;
                    if T::BODIED {
                        body = body_of_top(program, self.frames.last(), proto);
                    }
                }
                Flow::Behind => return Ok(None),
                Flow::Switched => {
                    // A `steps` of a machine with bodies found a recording
                    // open or asked for, and this loop is the run's own or
                    // a callback's, with no native code under it: it
                    // carries. Under a floor the recording waits for the
                    // driver below. No call comes here (they are made
                    // above), so an ordinary run does not reach this arm.
                    if T::BODIED && floor == 0 && feedback::live(self.interp) {
                        T::carry(self, program)?;
                    }
                    (pc, base, proto) = self.top(program)?;
                    if T::BODIED {
                        body = body_of_top(program, self.frames.last(), proto);
                    }
                }
            }
        }
    }

    /// The frame's instructions from `pc` for as long as the fast path
    /// runs them: the pc of the first one it does not run (or of no
    /// instruction at all), or the error a builtin it called raised. A
    /// function of its own, never inlined: the fast path's frame holds
    /// every arm's locals, and it must not be on the stack while the
    /// general path runs a call. A builtin that calls back into the VM
    /// (`Builtin::calls_back`) is therefore never called here: it costs
    /// `run_frame_code`, `step` and the group, as it did before there was
    /// a fast path, which is what keeps a level of re-entry no deeper than
    /// the tree-walker's.
    ///
    /// The registers are taken once here, not at every instruction: the
    /// [`Window`] of [`REG_WINDOW`] registers from the frame's base when
    /// the stack holds that many, which a one-word instruction's register
    /// numbers index with no check, and otherwise the stack from the base
    /// on, read with a check. The interpreter and the frame are borrowed
    /// beside them, so nothing in the loop goes back through the machine.
    ///
    /// It ends where its loop ends, and holds nothing for afterwards: a
    /// two-word instruction, which names registers past a byte, is
    /// [`Machine::run_fast_wide`]'s to run. With a loop around the loop
    /// for them, the machine itself was held in a register of the
    /// processor through every instruction, for the one in thousands that
    /// needed it again.
    #[inline(always)]
    fn run_fast(&mut self, proto: &Proto, pc: usize, base: usize) -> Result<usize, Fault> {
        match self.run_window(proto, pc, base) {
            Left::Here(at) => Ok(at),
            Left::Wide(at) => self.run_fast_wide(proto, at, base),
            Left::Raised(e) => Err(e),
        }
    }

    /// [`Machine::run_fast`] up to a two-word instruction: the fast loop
    /// itself, in a function of its own.
    #[inline(never)]
    fn run_window(&mut self, proto: &Proto, pc: usize, base: usize) -> Left {
        self.make_window(base);
        let Machine {
            interp,
            stack,
            frames,
            closures,
            ..
        } = self;
        let interp: &mut Interp = interp;
        let Some(frame) = frames.last_mut() else {
            // A frame is running, so nobody runs the fill.
            never();
            cig_native::place::starts_on_a_line();
            return Left::Here(pc);
        };
        let captures = captured(closures, frame);
        let Some(regs) = stack.get_mut(base..) else {
            return Left::Here(pc);
        };
        match regs.first_chunk_mut() {
            Some(w) => fast_run::<Window>(w, interp, frame, proto, pc, captures),
            None => fast_run_checked(regs, interp, frame, proto, pc, captures),
        }
    }

    /// The two-word instruction at `at`, on the registers read with a
    /// check, and the window again after it: [`Machine::run_fast`] from
    /// there on.
    #[inline(never)]
    fn run_fast_wide(&mut self, proto: &Proto, mut at: usize, base: usize) -> Result<usize, Fault> {
        loop {
            let Some(next) = self.run_wide(proto, at, base)? else {
                return Ok(at);
            };
            match self.run_window(proto, next, base) {
                Left::Here(at) => return Ok(at),
                Left::Wide(wide) => at = wide,
                Left::Raised(e) => return Err(e),
            }
        }
    }

    /// The two-word instruction at `at`, on the registers read with a
    /// check: the pc after it, or `None` where the fast path does not run
    /// it either.
    fn run_wide(&mut self, proto: &Proto, at: usize, base: usize) -> Result<Option<usize>, Fault> {
        let Machine {
            interp,
            stack,
            frames,
            closures,
            ..
        } = self;
        let (Some(frame), Some(regs), Some(Some(d))) =
            (frames.last_mut(), stack.get_mut(base..), proto.code.get(at))
        else {
            return Ok(None);
        };
        let captures = captured(closures, frame);
        #[cfg(feature = "bench-stats")]
        let timer = stats::start(d.op);
        let done = fast_wide(regs, interp, frame, proto, d, captures);
        #[cfg(feature = "bench-stats")]
        if done.is_some() {
            stats::stop(timer);
        }
        match done {
            Some(Ok(next)) => {
                #[cfg(test)]
                BESIDE_THE_WINDOW.with(|n| n.set(n.get() + 1));
                Ok(Some(next))
            }
            Some(Err(e)) => {
                frame.pc = at;
                Err(e)
            }
            None => Ok(None),
        }
    }

    /// Have the stack hold the window of registers of a frame at `base`.
    #[inline(always)]
    fn make_window(&mut self, base: usize) {
        let end = base.saturating_add(REG_WINDOW);
        if self.stack.len() < end {
            self.grow_window(end);
        }
    }

    /// Grow the stack to `end`, for a window: once for each new depth a
    /// run reaches. A machine made for one call has none at first
    /// ([`Machine::window`]). Refused (the ceiling on the registers'
    /// memory), the checked registers serve, and the machine stops asking:
    /// every later entry would be refused the same way, at the price of an
    /// error built and dropped each time.
    #[cold]
    #[inline(never)]
    fn grow_window(&mut self, end: usize) {
        match self.window {
            0 => {
                if self.grow_to(end, Span::default()).is_err() {
                    self.window = NO_WINDOW;
                }
            }
            NO_WINDOW => {}
            _ => self.window -= 1,
        }
    }

    /// [`Machine::run_fast`] across calls and returns. A `call` of a
    /// function of this program and a `ret` to one are the two
    /// instructions a script runs most that the fast loop leaves, and
    /// each used to cost the loop, the driver's general path and the
    /// loop again. Here both switch frames with no more than that takes
    /// ([`quick_call`], [`quick_ret`]) and the fast loop is started
    /// again on the frame that is on top then, when it is this loop's
    /// to run: a function with no cell. One with a body is run up to where the
    /// body can be entered, which the driver does. (It was the driver's
    /// altogether, and each call that the VM made for such a function took the
    /// driver's way there and back: 390 machine instructions.)
    ///
    /// Anything else about a call or a return is left where it was,
    /// unchanged, for the general path, which does it or raises its
    /// error: a function not loaded yet, a wrong count of arguments, the
    /// depth or the stack at its limit, a native entry, a burn to close,
    /// a caller whose registers carry cells, the run's first frame, and
    /// a frame a body's `run` waits on (`floor` and the frames below it
    /// are not this loop's).
    ///
    /// The fast loop itself is not touched: it is the function it was,
    /// instruction for instruction, and this one stands around it. The
    /// second value says a frame was switched: the frame on top is not
    /// the one the loop was started on, and the pc is written in it.
    ///
    /// `closure` is made here too ([`quick_closure`]), and a `try` that needs a
    /// record is opened and closed ([`quick_try`]), and the loop goes on behind it: a
    /// function made each turn cost each turn the way out of the loop and in again.
    #[inline(never)]
    fn run_fast_frames<'p>(
        &mut self,
        program: &'p Rc<Program>,
        (mut proto, mut body): (&'p Proto, Option<&'p BodyEntry>),
        mut pc: usize,
        mut base: usize,
        floor: usize,
    ) -> Result<(usize, OnTop), Fault> {
        // Only a machine with bodies is ever given frames that are not
        // this loop's.
        let floor = if T::BODIED { floor } else { 0 };
        let mut switched = OnTop::TheSame;
        loop {
            let at = match body {
                Some(b) if T::BODIED => {
                    let at = self.run_beside(proto, b, pc, base)?;
                    if at != pc && b.at(at).is_some() {
                        if switched != OnTop::TheSame {
                            if let Some(f) = self.frames.last_mut() {
                                f.pc = at;
                            }
                        }
                        return Ok((at, switched));
                    }
                    at
                }
                _ => self.run_fast(proto, pc, base)?,
            };
            #[cfg(test)]
            if QUICK_OFF.with(std::cell::Cell::get) {
                return Ok((at, switched));
            }
            // What the fast loop left: a call or a return that switches
            // frames here, or an instruction of the general path.
            let mut returned = false;
            let on_top = match proto.code.get(at) {
                Some(Some(d)) if d.op == Op::RET => {
                    returned = true;
                    timed(d.op, || quick_ret(self, program, floor, d))
                }
                Some(Some(d)) if d.op == Op::CALLF && !T::BODIED => {
                    timed(d.op, || quick_callf(self, program, base, d))
                }
                Some(Some(d)) if d.op == Op::CALL && !T::BODIED => {
                    timed(d.op, || quick_call(self, program, base, d))
                }
                Some(Some(d)) if matches!(d.op, Op::CALL | Op::CALLF | Op::CALLM | Op::CALLM_L) => {
                    // A method of a map is called with its window laid out first.
                    let method = match d.op {
                        Op::CALLM | Op::CALLM_L => method_of_a_map(self, program, proto, base, d),
                        _ => None,
                    };
                    if T::BODIED {
                        if let Some(of) = method.or_else(|| self.called(program, base, d)) {
                            match T::call(self, program, proto, base, d, of)? {
                                Called::Returned => {
                                    pc = at + d.width as usize;
                                    if self.is_entered_at(body, pc) {
                                        return Ok((pc, switched));
                                    }
                                    continue;
                                }
                                Called::Stopped => {
                                    let pc = self.frames.last().map_or(at, |f| f.pc);
                                    return Ok((pc, OnTop::CameBack));
                                }
                                Called::Not => {}
                            }
                        }
                    }
                    match d.op {
                        Op::CALL => timed(d.op, || quick_call(self, program, base, d)),
                        Op::CALLF => timed(d.op, || quick_callf(self, program, base, d)),
                        _ => method.and_then(|of| quick_method(self, program, of, d)),
                    }
                }
                Some(Some(d)) if d.op == Op::CLOSURE => {
                    #[cfg(feature = "bench-stats")]
                    let timer = stats::start(d.op);
                    if quick_closure(self, program, proto, base, d).is_some() {
                        #[cfg(feature = "bench-stats")]
                        stats::stop(timer);
                        // No frame was switched: the loop goes on after it.
                        pc = at + d.width as usize;
                        if self.is_entered_at(body, pc) {
                            return Ok((pc, switched));
                        }
                        continue;
                    }
                    None
                }
                Some(Some(d)) if matches!(d.op, Op::TRY_ENTER | Op::TRY_LEAVE) => {
                    if timed(d.op, || quick_try(self, proto, d)).is_some() {
                        #[cfg(test)]
                        QUICK_TRIES.with(|n| n.set(n.get() + 1));
                        pc = at + d.width as usize;
                        if self.is_entered_at(body, pc) {
                            return Ok((pc, switched));
                        }
                        continue;
                    }
                    None
                }
                _ => None,
            };
            let Some(next) = on_top else {
                if switched != OnTop::TheSame {
                    if let Some(f) = self.frames.last_mut() {
                        f.pc = at;
                    }
                }
                return Ok((at, switched));
            };
            // The frame on top now: the callee's, at its first
            // instruction, or the caller's, after its call.
            switched = OnTop::Another;
            let Some(top) = self.frames.last() else {
                return Ok((at, switched));
            };
            (pc, base, proto) = (top.pc, top.base, next);
            self.reaches(base.saturating_add(proto.reg_count));
            // A return brought the stack down to the frame a body's
            // `run` waits on: that frame is not this loop's.
            if T::BODIED && returned && self.frames.len() <= floor {
                return Ok((pc, switched));
            }
            // A function whose registers carry cells is the general
            // path's, and a body is entered by the driver. On a
            // machine with bodies the function says itself, in one byte,
            // whether it may have either: most have neither, and nothing more
            // is asked of them.
            body = None;
            let drivers = match T::BODIED {
                true if proto.native.get().drivers() => {
                    if proto.plain {
                        body = body_of_top(program, self.frames.last(), proto);
                    }
                    !proto.plain || body.is_some_and(|b| b.at(pc).is_some())
                }
                true => false,
                false => !proto.plain,
            };
            if drivers {
                return Ok((pc, switched));
            }
        }
    }

    /// Whether the body on top can be entered at `pc`, to which the loop across
    /// frames has just come by an instruction it ran itself. That is the
    /// driver's to do, so the loop ends there, and the frame says where. A loop
    /// that went on would pass the way in by, and one with a `try` or a closure
    /// in it may have no other.
    #[inline(always)]
    fn is_entered_at(&mut self, body: Option<&BodyEntry>, pc: usize) -> bool {
        let is_entered = T::BODIED && body.is_some_and(|b| b.at(pc).is_some());
        if let (true, Some(f)) = (is_entered, self.frames.last_mut()) {
            f.pc = pc;
        }
        is_entered
    }

    /// The function of this program that the `call` or the `callf` `d` calls,
    /// and the register behind which its arguments lie, where machine code could
    /// make the call: with as many arguments as the function takes, and no
    /// result but one.
    ///
    /// What a `call` calls stays in its register until it returns: a closure is
    /// held for as long as its function runs.
    #[inline(always)]
    fn called(
        &self,
        program: &Rc<Program>,
        base: usize,
        d: &DecodedInstr,
    ) -> Option<(usize, usize)> {
        let at = base.saturating_add(d.a as usize);
        match d.op {
            Op::CALLF => Some((d.c as usize, at)),
            Op::CALL if d.c == 0 => {
                let (_, of) = compiled(self.stack.get(at)?, program)?;
                let func = of.index();
                let takes = program.funcs.get(func)?.arity;
                (takes == d.b_u as usize).then_some((func, at))
            }
            _ => None,
        }
    }

    /// The fast loop from `pc` of a function with the body `b`, up to where
    /// that can be entered. The instruction at `pc` runs first, whatever `pc`
    /// is: the body was not entered here (it has just come back to this pc, or
    /// the stack has no room). It most often comes back at one the loop never
    /// runs, and then the loop is not started.
    #[inline(always)]
    fn run_beside(
        &mut self,
        proto: &Proto,
        b: &BodyEntry,
        pc: usize,
        base: usize,
    ) -> Result<usize, Fault> {
        if proto.lines().stop(pc) {
            return Ok(pc);
        }
        let at = T::fast_to_resume(self, proto, pc, base, b)?;
        #[cfg(test)]
        if at != pc {
            beside(proto, 0);
        }
        Ok(at)
    }

    /// The frame on top, which runs from here on: its pc, its base and its function.
    /// An instruction that reads an upvalue takes it from the frame.
    #[inline]
    fn top<'p>(&mut self, program: &'p Program) -> Result<(usize, usize, &'p Proto), Fault> {
        let (fi, pc, base) = match self.frames.last() {
            Some(f) => (f.func as usize, f.pc, f.base),
            None => return Err(broken("an empty call stack", Span::default()).into()),
        };
        let proto = program
            .funcs
            .get(fi)
            .ok_or_else(|| broken("no such function", Span::default()))?;
        self.reaches(base.saturating_add(proto.reg_count));
        Ok((pc, base, proto))
    }

    /// Run one instruction. The groups are functions of their own, so the
    /// frame each re-entry (a builtin calling back into the VM) leaves on
    /// the Rust stack is a small one: `step` and the group it went to.
    ///
    /// Always part of the loop that calls it: a body's `run` reaches it
    /// through [`Machine::step_for_body`], so the loop keeps the one
    /// copy it had when it was the only caller.
    #[inline(always)]
    fn step(
        &mut self,
        program: &Rc<Program>,
        proto: &Proto,
        d: &DecodedInstr,
        base: usize,
        span: Span,
    ) -> Result<Flow, Fault> {
        match d.op {
            Op::CALL | Op::CALLF | Op::CALLB | Op::CALLM | Op::RET | Op::TAILCALL | Op::CLOSURE => {
                self.call_op(program, proto, d, base, span)
            }
            Op::GETUP | Op::CELLGET | Op::SETUP | Op::CELLSET | Op::CELLNEW => {
                self.cell_op(d, base, span)
            }
            Op::EXHALE | Op::INTERP => self.text_op(d, base, span),
            Op::ITERPREP => self.iterprep(program, proto, d, base, span),
            Op::FORPREP | Op::FORLOOP | Op::ITERNEXT => self.loop_op(d, base, span),
            Op::NEWLIST
            | Op::NEWMAP
            | Op::APPENDLIST
            | Op::INSERTMAP
            | Op::GETFIELD
            | Op::SETFIELD
            | Op::GETINDEX
            | Op::SETINDEX => self.data_op(proto, d, base, span),
            Op::TRY_ENTER | Op::TRY_LEAVE | Op::THROW => self.try_op(proto, d, base, span),
            Op::BURN_ENTER
            | Op::BURN_OP
            | Op::BURN_LEAVE
            | Op::COMP_ENTER
            | Op::COMP_LEAVE
            | Op::PACK
            | Op::CHAIN_MAKE => self.burn_op(proto, d, base, span),
            _ => self.basic_op(program, proto, d, base, span),
        }
    }

    /// [`Machine::step`] for a body's `run`: out of line, so the VM's own
    /// loop is the code it was before bodies.
    #[inline(never)]
    fn step_for_body(
        &mut self,
        program: &Rc<Program>,
        proto: &Proto,
        d: &DecodedInstr,
        base: usize,
        span: Span,
    ) -> Result<Flow, Fault> {
        self.step(program, proto, d, base, span)
    }

    /// Moves, constants, operators, jumps and the step budget.
    fn basic_op(
        &mut self,
        program: &Rc<Program>,
        proto: &Proto,
        d: &DecodedInstr,
        base: usize,
        span: Span,
    ) -> Result<Flow, Fault> {
        let pc = d.pc as usize;
        let next = pc + d.width as usize;
        match d.op {
            Op::NOP => {}
            // ----- moves and constants ---------------------------------------
            Op::MOV => {
                let v = self.get(base, d.b_u, span)?;
                self.set(base, d.a, v, span)?;
            }
            Op::LOADK => {
                let v = konst(proto, d.b_u, span)?;
                self.set(base, d.a, v, span)?;
            }
            Op::LOADNULL => self.set(base, d.a, Value::Null, span)?,
            Op::LOADBOOL => self.set(base, d.a, Value::bool(d.b_u != 0), span)?,
            Op::LOADINT => self.set(base, d.a, Value::Int(i64::from(d.b_s)), span)?,
            Op::LOADG => {
                let v = self
                    .interp
                    .prelude_value(&name(proto, d.b_u, span)?, span)?;
                self.set(base, d.a, v, span)?;
            }

            // ----- arithmetic, comparison, logic ------------------------------
            Op::ADD | Op::SUB | Op::MUL | Op::DIV | Op::MOD | Op::EQ | Op::LT | Op::LE => {
                let r = self.get(base, d.c, span)?;
                if d.op == Op::ADD
                    && d.a == d.b_u
                    && (self.grows_by(base, d.a, &r)
                        || self.grows_where_it_goes(proto, d, base, More::One(&r)))
                {
                    return Ok(Flow::Next(d.pc as usize + d.width as usize));
                }
                let l = self.get(base, d.b_u, span)?;
                let v = operate(op_of(d.op), l, r, span)?;
                self.set(base, d.a, v, span)?;
            }
            Op::ADDK | Op::SUBK | Op::MULK | Op::DIVK | Op::MODK | Op::EQK | Op::LTK | Op::LEK => {
                let r = konst(proto, d.c, span)?;
                if d.op == Op::ADDK
                    && d.a == d.b_u
                    && (self.grows_by(base, d.a, &r)
                        || self.grows_where_it_goes(proto, d, base, More::One(&r)))
                {
                    return Ok(Flow::Next(d.pc as usize + d.width as usize));
                }
                let l = self.get(base, d.b_u, span)?;
                let v = operate(op_of(d.op), l, r, span)?;
                self.set(base, d.a, v, span)?;
            }
            Op::POW | Op::POWK => {
                let l = self.get(base, d.b_u, span)?;
                let r = if d.op == Op::POW {
                    self.get(base, d.c, span)?
                } else {
                    konst(proto, d.c, span)?
                };
                let pow = program
                    .pow
                    .ok_or_else(|| broken("no math.pow in the catalogue", span))?;
                let v = self.interp.call_builtin(pow, &[l, r], span)?;
                self.set(base, d.a, v, span)?;
            }
            Op::NEG => {
                let v = negate(self.get(base, d.b_u, span)?, span)?;
                self.set(base, d.a, v, span)?;
            }
            Op::NOT => {
                let v = Value::bool(!self.get(base, d.b_u, span)?.truthy());
                self.set(base, d.a, v, span)?;
            }

            // ----- control ----------------------------------------------------
            Op::EQJ | Op::NEJ | Op::LTJ | Op::LEJ => {
                let l = self.get(base, d.a, span)?;
                let r = self.get(base, d.b_u, span)?;
                let op = match d.op {
                    Op::EQJ => BinOp::Eq,
                    Op::NEJ => BinOp::Ne,
                    Op::LTJ => BinOp::Lt,
                    _ => BinOp::Le,
                };
                if operate(op, l, r, span)?.truthy() {
                    return Ok(Flow::Next(jump(pc, d.c_s, span)?));
                }
            }
            Op::JMP | Op::LOOP => return Ok(Flow::Next(jump(pc, d.b_s, span)?)),
            Op::TEST | Op::TESTN => {
                let truthy = self.get(base, d.a, span)?.truthy();
                if truthy == (d.op == Op::TEST) {
                    return Ok(Flow::Next(jump(pc, d.b_s, span)?));
                }
            }
            Op::TESTSET => {
                let v = self.get(base, d.b_u, span)?;
                if v.truthy() {
                    self.set(base, d.a, v, span)?;
                } else {
                    return Ok(Flow::Next(jump(pc, d.c_s, span)?));
                }
            }

            // ----- the step budget ------------------------------------------------
            Op::STEPS => {
                self.interp.debug_check_left();
                self.set_nest(d.a);
                // The countdown, as the fast arms keep it: a compare and a
                // subtraction. A `steps` it does not hold is dealt with apart.
                let n = u64::from(d.b_u);
                if self.interp.left < n {
                    return self.steps_at_the_stop(program, d, span);
                }
                self.interp.left -= n;
            }

            Op::WIDE => return Err(broken("a bare `wide`", span).into()),

            // The list forms, a group of their own, reached from this
            // one: `step` is part of the driver's loop, and with five
            // more ways out of its `match` that loop was 450
            // instructions longer and a callback's call three slower.
            Op::CALLB_L | Op::CALLM_L | Op::INTERP_L | Op::LISTOF | Op::MAPOF => {
                return self.list_op(proto, d, base, span);
            }

            op => return Err(not_built(op, span).into()),
        }
        Ok(Flow::Next(next))
    }

    /// Calls, returns and `closure`.
    fn call_op(
        &mut self,
        program: &Rc<Program>,
        proto: &Proto,
        d: &DecodedInstr,
        base: usize,
        span: Span,
    ) -> Result<Flow, Fault> {
        let pc = d.pc as usize;
        let next = pc + d.width as usize;
        match d.op {
            Op::CALL => {
                // `run_frame_code` has made a frame for a compiled callee
                // of this program already; this is every other callee.
                if self.call_here(program, proto, d, base)? {
                    return Ok(Flow::Switched);
                }
                let callee = self.get(base, d.a, span)?;
                let args = self.window(base, d.a + 1, d.b_u, span)?;
                self.leave_nothing_above(proto, base);
                let v = self.interp.call(&callee, args, span)?;
                let reg = base.saturating_add(d.a as usize);
                if !self.write_result(reg, d.c, v) {
                    return Err(broken("a result register past its frame", span).into());
                }
            }
            // The driver makes a `callf` before it comes here; one that
            // reaches this group is made the same way.
            Op::CALLF => {
                self.callf_here(program, proto, d, base)?;
                return Ok(Flow::Switched);
            }
            Op::CALLB => {
                let b = crate::stdlib::builtin_catalogue()
                    .get(d.b_u as usize)
                    .copied()
                    .ok_or_else(|| broken("a builtin index past the catalogue", span))?;
                // The arguments are read in place when no register of the
                // window carries a cell; a callback runs in a VM of its own,
                // so nothing writes these registers during the call.
                let start = base.saturating_add(d.a as usize + 1);
                let end = start.saturating_add(d.c as usize);
                let plain = self
                    .cells
                    .get(start..end)
                    .is_some_and(|c| c.iter().all(Option::is_none));
                let v = match self.stack.get(start..end) {
                    Some(args) if plain => self.interp.call_builtin(b, args, span)?,
                    _ => {
                        let args = self.window(base, d.a + 1, d.c, span)?;
                        self.interp.call_builtin(b, &args, span)?
                    }
                };
                self.set(base, d.a, v, span)?;
            }
            Op::RET => {
                let v = self.get(base, d.a, span)?;
                return Ok(Flow::Return(v));
            }
            Op::TAILCALL => {
                if self.tail_here(program, proto, d, base)? {
                    return Ok(Flow::Switched);
                }
                let callee = self.get(base, d.a, span)?;
                let args = self.window(base, d.a + 1, d.b_u, span)?;
                let v = self.interp.call(&callee, args, span)?;
                return Ok(Flow::Return(v));
            }
            Op::CALLM => {
                self.leave_nothing_above(proto, base);
                let name = name(proto, d.b_u, span)?;
                // The receiver and its arguments, `R(A)` onwards: the
                // layout a method takes, read in place when no register
                // of it carries a cell (a callback runs in a VM of its
                // own, so nothing writes these registers during the call).
                let start = base.saturating_add(d.a as usize);
                let n = (d.c as usize).saturating_add(1);
                let v = match in_place(&self.stack, &self.cells, start, n) {
                    Some(argv) => {
                        if let (Some(recv), Some(hint)) = (argv.first(), proto.hints.get(pc)) {
                            // The site's cache, for the fast loop's next call.
                            if let Some(slot) = crate::stdlib::method_slot(recv, &name) {
                                hint.set(slot);
                            }
                        }
                        self.interp.call_method(argv, &name, span)?
                    }
                    None => {
                        let argv = self.window(base, d.a, d.c.saturating_add(1), span)?;
                        self.interp.call_method(&argv, &name, span)?
                    }
                };
                self.set(base, d.a, v, span)?;
            }
            Op::CLOSURE => {
                let child = proto
                    .children
                    .get(d.b_u as usize)
                    .copied()
                    .ok_or_else(|| broken("a child function past the table", span))?;
                let target = program
                    .heads
                    .get(child)
                    .ok_or_else(|| broken("no such function", span))?;
                if !self.can_capture(base, &target.upvalues) {
                    return Err(broken("a capture past its frame", span).into());
                }
                let f = self.closure(program, child, target, base);
                self.set(base, d.a, f, span)?;
            }

            _ => return Err(broken("an instruction sent to the wrong group", span).into()),
        }
        Ok(Flow::Next(next))
    }

    /// Upvalues and cells.
    fn cell_op(&mut self, d: &DecodedInstr, base: usize, span: Span) -> Result<Flow, Fault> {
        let next = d.pc as usize + d.width as usize;
        match d.op {
            Op::GETUP | Op::CELLGET => {
                let v = match self.upval(d.b_u, span)? {
                    Capture::Value(v) => v.clone(),
                    Capture::Cell(cell) => cell.borrow().clone(),
                };
                self.set(base, d.a, v, span)?;
            }
            Op::SETUP | Op::CELLSET => {
                let v = self.get(base, d.b_u, span)?;
                if self.upval(d.a, span)?.write(&v).is_none() {
                    let what = "writes a variable its closure has a copy of";
                    return Err(misuse(d.op, what, span).into());
                }
            }
            Op::CELLNEW => {
                let v = self.get(base, d.a, span)?;
                let i = base.saturating_add(d.a as usize);
                self.forget_cells(i, i.saturating_add(1));
                let slot = self
                    .cells
                    .get_mut(i)
                    .ok_or_else(|| broken("a register past its frame", span))?;
                *slot = Some(cell(v));
            }

            _ => return Err(broken("an instruction sent to the wrong group", span).into()),
        }
        Ok(Flow::Next(next))
    }

    /// `exhale` and `interp`.
    fn text_op(&mut self, d: &DecodedInstr, base: usize, span: Span) -> Result<Flow, Fault> {
        let next = d.pc as usize + d.width as usize;
        match d.op {
            Op::EXHALE => {
                let values = self.window(base, d.a, d.b_u, span)?;
                let mut line = String::new();
                for (i, v) in values.iter().enumerate() {
                    if !exhale_part(&mut line, i, v) {
                        return Err(crate::value::too_long(span).into());
                    }
                }
                self.interp.write_exhaled(line)?;
            }
            Op::INTERP => {
                let first = base.saturating_add(d.b_u as usize);
                let n = (d.c as usize).saturating_add(1);
                let made = match in_place(&self.stack, &self.cells, first, n) {
                    Some(parts) => text_of(parts.iter().map(Some)),
                    None => {
                        let parts = self.window(base, d.b_u, d.c.saturating_add(1), span)?;
                        text_of(parts.iter().map(Some))
                    }
                };
                // Every part is there, so what isn't is memory for the text.
                let made = made.ok_or_else(|| crate::value::too_long(span))?;
                self.set(base, d.a, made, span)?;
            }

            _ => return Err(broken("an instruction sent to the wrong group", span).into()),
        }
        Ok(Flow::Next(next))
    }

    /// The list forms (`callm.l`, `callb.l`, `interp.l`, `listof`,
    /// `mapof`): every operand of the list read, in the list's order, and
    /// then `R(A)` written, which may be one of them.
    ///
    /// The operands are read where they lie when no register the list
    /// names carries a cell (a callback runs in a VM of its own, so
    /// nothing writes these registers during a call). Where one does,
    /// each operand is read, through its cell, into a row of its own, and
    /// the instruction runs on that row: the same code either way
    /// ([`list_form`]).
    ///
    /// Never part of [`Machine::basic_op`], which hands the forms here:
    /// made part of it, every instruction of that group paid for this
    /// one's frame (7 instructions each, counted on `xs == xs`).
    #[inline(never)]
    fn list_op(
        &mut self,
        proto: &Proto,
        d: &DecodedInstr,
        base: usize,
        span: Span,
    ) -> Result<Flow, Fault> {
        let next = d.pc as usize + d.width as usize;
        let list = d
            .list()
            .and_then(|l| proto.lists.get(l as usize))
            .ok_or_else(|| broken("a list past the function's table", span))?;
        let carries = |o: &Operand| match o {
            Operand::Reg(r) => matches!(
                self.cells.get(base.saturating_add(usize::from(*r))),
                Some(Some(_))
            ),
            Operand::Const(_) => false,
        };
        // What such a register has lies in its cell, and in its place anything.
        let one_carries = !proto.plain && list.iter().any(carries);
        if d.op == Op::CALLM_L {
            self.leave_nothing_above(proto, base);
        }
        if d.op == Op::INTERP_L && !one_carries && is_its_own(d, list) {
            let rest = list.get(1..).unwrap_or_default();
            if self.grows_where_it_goes(proto, d, base, More::Parts(rest)) {
                return Ok(Flow::Next(next));
            }
        }
        let v = if one_carries {
            let row = list
                .iter()
                .map(|o| match *o {
                    Operand::Reg(r) => self.get(base, u32::from(r), span),
                    Operand::Const(k) => konst(proto, u32::from(k), span),
                })
                .collect::<Result<Vec<Value>, Fault>>()?;
            let in_a_row = IN_A_ROW
                .get(..row.len())
                .ok_or_else(|| broken("a list longer than a list may be", span))?;
            list_form(self.interp, proto, d, in_a_row, row.as_slice(), &[], span)?
        } else {
            let regs = self
                .stack
                .get(base..)
                .ok_or_else(|| broken("a frame past the stack", span))?;
            list_form(self.interp, proto, d, list, regs, &proto.consts, span)?
        };
        self.set(base, d.a, v, span)?;
        Ok(Flow::Next(next))
    }

    /// The loop instructions.
    fn loop_op(&mut self, d: &DecodedInstr, base: usize, span: Span) -> Result<Flow, Fault> {
        let pc = d.pc as usize;
        let next = pc + d.width as usize;
        match d.op {
            Op::FORPREP => {
                let (start, turns) = self.for_window(base, d.a, span)?;
                if turns == 0 {
                    return Ok(Flow::Next(jump(pc, d.b_s, span)?));
                }
                self.put(base, d.a + 3, Value::Int(start), span)?;
            }
            Op::FORLOOP => {
                let cur = self.int_at(base, d.a, Op::FORLOOP, span)?;
                let limit = self.int_at(base, d.a + 1, Op::FORLOOP, span)?;
                let step = self.int_at(base, d.a + 2, Op::FORLOOP, span)?;
                let more =
                    cur.checked_add(step)
                        .filter(|n| if step > 0 { *n < limit } else { *n > limit });
                if let Some(n) = more {
                    self.set(base, d.a, Value::Int(n), span)?;
                    self.put(base, d.a + 3, Value::Int(n), span)?;
                    return Ok(Flow::Next(jump(pc, d.b_s, span)?));
                }
            }
            Op::ITERNEXT => {
                let Value::List(items) = self.get(base, d.a + 1, span)? else {
                    return Err(
                        misuse(d.op, "found no `iterprep` state in its window", span).into(),
                    );
                };
                let Value::Int(at) = self.get(base, d.a + 2, span)? else {
                    return Err(
                        misuse(d.op, "found no `iterprep` state in its window", span).into(),
                    );
                };
                let item = usize::try_from(at).ok().and_then(|i| items.item(i));
                match item {
                    Some(item) => {
                        self.put(base, d.a + 3, item, span)?;
                        self.set(base, d.a + 2, Value::Int(at.saturating_add(1)), span)?;
                    }
                    None => return Ok(Flow::Next(jump(pc, d.b_s, span)?)),
                }
            }

            _ => return Err(broken("an instruction sent to the wrong group", span).into()),
        }
        Ok(Flow::Next(next))
    }

    /// `iterprep`. The first time its loop begins over a list, whether it may walk that
    /// list itself is asked here ([`walks`]).
    #[inline(never)]
    fn iterprep(
        &mut self,
        program: &Program,
        proto: &Proto,
        d: &DecodedInstr,
        base: usize,
        span: Span,
    ) -> Result<Flow, Fault> {
        let source = self.get(base, d.a, span)?;
        let known = proto.hints.get(d.pc as usize);
        let unasked = known.filter(|known| known.get() == walks::UNASKED);
        if let (Value::List(_), Some(unasked)) = (&source, unasked) {
            unasked.set(walks::asks(program, proto, d));
        }
        let known = known.map_or(walks::COPIES, std::cell::Cell::get);
        let held = |r: u32| self.get(base, r, span).ok();
        let state = match source {
            Value::List(ref list) if walks::holds(known, list, held) => {
                #[cfg(test)]
                WALKED_ITSELF.with(|n| n.set(n.get() + 1));
                source
            }
            // The copy of a list lies as that does.
            Value::List(ref list) if list.can_be_read() => Value::List(list.part(0..list.len())),
            _ => Value::list(self.interp.iterate(source, span)?),
        };
        self.put(base, d.a + 1, state, span)?;
        self.put(base, d.a + 2, Value::Int(0), span)?;
        Ok(Flow::Next(d.pc as usize + d.width as usize))
    }

    /// Lists and maps.
    fn data_op(
        &mut self,
        proto: &Proto,
        d: &DecodedInstr,
        base: usize,
        span: Span,
    ) -> Result<Flow, Fault> {
        let next = d.pc as usize + d.width as usize;
        match d.op {
            Op::NEWLIST => {
                self.set(base, d.a, Value::empty_list(d.b_u as usize), span)?;
            }
            Op::NEWMAP => {
                let m = Entries::of_literal(d.b_u as usize);
                self.set(base, d.a, Value::record(m), span)?;
            }
            Op::APPENDLIST => {
                let Value::List(list) = self.get(base, d.a, span)? else {
                    return Err(misuse(d.op, "names a register that holds no list", span).into());
                };
                let v = self.get(base, d.b_u, span)?;
                if let Err(v) = list.append_item(v) {
                    list.borrow_mut().push(v);
                }
            }
            Op::INSERTMAP => {
                let Value::Map(map) = self.get(base, d.a, span)? else {
                    return Err(misuse(d.op, "names a register that holds no map", span).into());
                };
                let key = self.get(base, d.b_u, span)?;
                let v = self.get(base, d.c, span)?;
                match &key {
                    Value::Str(k) if written_key(proto, d, k) => {
                        map.borrow_mut().add_field(k, v);
                    }
                    _ => {
                        let key = map_key(key, span)?;
                        map.borrow_mut().insert(key, v);
                    }
                }
            }
            Op::GETFIELD => {
                let obj = self.get(base, d.b_u, span)?;
                let name = name(proto, d.c, span)?;
                let hit = match &obj {
                    Value::Map(map) => {
                        ask_for_shape(map);
                        let map = map.borrow();
                        field_at(proto, d.pc as usize, &map, &name)
                            .and_then(|i| map.value_at(i))
                            .cloned()
                    }
                    _ => None,
                };
                let v = match hit {
                    Some(v) => v,
                    None => self.no_field(proto, next, obj, &name, span)?,
                };
                self.set(base, d.a, v, span)?;
            }
            Op::SETFIELD => {
                let obj = self.get(base, d.a, span)?;
                let name = name(proto, d.b_u, span)?;
                let v = self.get(base, d.c, span)?;
                let at = d.pc as usize;
                let has = match &obj {
                    Value::Map(map) => {
                        ask_for_shape(map);
                        field_at(proto, at, &map.borrow(), &name)
                    }
                    _ => None,
                };
                match (&obj, has) {
                    (Value::Map(map), Some(i)) => {
                        if let Some(slot) = map.borrow_mut().value_at_mut(i) {
                            *slot = v;
                        }
                    }
                    // No such field, or no map: there is no place to keep.
                    _ => set_field(&obj, &name, v, &std::cell::Cell::new(0), span)?,
                }
            }
            // A trailing `nop` gives the index its position, a second one
            // the object's (`setindex`): `index` and `set_index` raise a
            // wrong index type there, and a store into what is not a list
            // or a map at the object's, as the tree-walker does. The run
            // goes on past them. A read with both is a compound store's
            // (`xs[i] += v`): it fails as the store would.
            Op::GETINDEX => {
                let obj = self.get(base, d.b_u, span)?;
                let idx = self.get(base, d.c, span)?;
                let idx_span = part_span(proto, next, 0, span);
                let v = if reads_to_store(proto, next) {
                    let obj_span = part_span(proto, next, 1, span);
                    stored_at(&obj, &idx, span, idx_span, obj_span)?
                } else {
                    self.interp.index(obj, idx, span, idx_span)?
                };
                self.set(base, d.a, v, span)?;
                return Ok(Flow::Next(past_nops(proto, next, 1)));
            }
            Op::SETINDEX => {
                let obj = self.get(base, d.a, span)?;
                let idx = self.get(base, d.b_u, span)?;
                let v = self.get(base, d.c, span)?;
                let idx_span = part_span(proto, next, 0, span);
                let obj_span = part_span(proto, next, 1, span);
                set_index(&obj, &idx, v, span, idx_span, obj_span)?;
                return Ok(Flow::Next(past_nops(proto, next, 2)));
            }

            _ => return Err(broken("an instruction sent to the wrong group", span).into()),
        }
        Ok(Flow::Next(next))
    }

    /// `try.enter`, `try.leave` and `throw`.
    fn try_op(
        &mut self,
        proto: &Proto,
        d: &DecodedInstr,
        base: usize,
        span: Span,
    ) -> Result<Flow, Fault> {
        let next = d.pc as usize + d.width as usize;
        match d.op {
            Op::TRY_ENTER if proto.quiet.is_some() => {}
            Op::TRY_ENTER => self.open_try(d),
            Op::TRY_LEAVE => return self.leave(proto, d, next, span),
            Op::THROW => {
                let v = self.get(base, d.a, span)?;
                return Err(self.interp.cough(v, span).into());
            }

            _ => return Err(broken("an instruction sent to the wrong group", span).into()),
        }
        Ok(Flow::Next(next))
    }

    /// A `steps` the countdown did not hold (`left < n`): the budget's own
    /// logic first ([`Machine::charge`]), and then the one place a machine
    /// learns that a recording is open or asked for
    /// ([`feedback::at_the_stop`]): nothing is left while the point is held,
    /// so every `steps` of every machine comes here then, and none does in a
    /// run that records nothing but at its budget's end.
    ///
    /// Where there is one, the frame on top is given the pc after this
    /// `steps`, the machine is told ([`Tier::found`]: one without bodies
    /// carries the recording here and now), and the answer is
    /// [`Flow::Switched`]: the frame on top carries its own pc, whatever the
    /// recording did to the frame stack. An error out of the recording is
    /// returned as this instruction's, and offered to the tries once, by
    /// whoever offers the caller's.
    #[cold]
    #[inline(never)]
    fn steps_at_the_stop(
        &mut self,
        program: &Rc<Program>,
        d: &DecodedInstr,
        span: Span,
    ) -> Result<Flow, Fault> {
        #[cfg(test)]
        AT_THE_STOP.with(|n| n.set(n.get() + 1));
        self.charge(d, span)?;
        // The run's sample (decision 0004, section 1), after the budget's
        // own logic: the function on top, at this `steps`. A function it
        // makes warm may be asked for here, and is then found below.
        // Steps that machine code counted lead to none.
        let mut looks_again = program.builds.get() != 0;
        if self.interp.sample_due() {
            self.leave_nothing_at_a_sample(program);
            // One in a part of the run for which all native code is off says nothing: the
            // compiler has seen what is hot there, and would be asked again for it.
            if self.interp.sample_is_the_vms() && !trying::has_all_off(self.interp) {
                feedback::sample(self.interp, program, &self.frames, d.pc);
            }
            // A sample point is as good a place as any to have a function's
            // native code off for a while, or on again (decision 0017).
            looks_again |= trying::at_a_stop(self.interp, program) || program.builds.get() != 0;
        }
        let next = d.pc as usize + d.width as usize;
        if looks_again {
            // Native code came while the program ran, at this sample or
            // before it, or a function has it no more, or again. A machine
            // that cannot be in it hands its frames to
            // one that can; a recording that is due is found there. One that
            // can looks again what the function on top has now.
            if let Some(f) = self.frames.last_mut() {
                f.pc = next;
            }
            if T::is_behind(program) {
                return Ok(Flow::Behind);
            }
            if feedback::at_the_stop(self.interp) {
                T::found(self, program)?;
            }
            return Ok(Flow::Switched);
        }
        if !feedback::at_the_stop(self.interp) {
            return Ok(Flow::Next(next));
        }
        if let Some(f) = self.frames.last_mut() {
            f.pc = next;
        }
        T::found(self, program)?;
        Ok(Flow::Switched)
    }

    /// The steps of the `steps` instruction `d`, counted by the budget's own
    /// logic: in one add when the budget holds all of them; otherwise step
    /// by step, so E515 is `tick`'s own. For a `steps` the countdown does not
    /// hold ([`Machine::steps_at_the_stop`]) and for the recording loop's
    /// ([`Machine::record`]).
    #[inline]
    fn charge(&mut self, d: &DecodedInstr, span: Span) -> Result<(), Fault> {
        let n = u64::from(d.b_u);
        let i = &mut *self.interp;
        if i.max_steps() == 0 || i.steps().saturating_add(n) <= i.max_steps() {
            i.add_steps(n);
        } else {
            for _ in 0..d.b_u {
                self.interp.tick(span)?;
            }
        }
        Ok(())
    }

    /// Set the current frame's loop nesting, keeping the interpreter's loop
    /// depth (the sum over the frames) in step.
    fn set_nest(&mut self, nest: u32) {
        if let Some(f) = self.frames.last_mut() {
            nest_frame(&mut self.interp.loop_depth, f, nest);
        }
    }

    /// `try.enter`: the try is open from here on.
    fn open_try(&mut self, d: &DecodedInstr) {
        let handler = d.b_u as usize;
        let Some((from, nest)) = self.frames.last().map(|f| (f.tries as usize, f.nest)) else {
            return;
        };
        // Entering a try again (a loop around it) ends the earlier entry and
        // everything opened inside it.
        let own = self.tries.get(from..).unwrap_or_default();
        if let Some(at) = own.iter().position(|o| o.handler == handler) {
            self.tries.truncate(from + at);
        }
        let burns = self.frame_burns();
        self.tries.push(Open {
            handler,
            nest,
            burns,
            stage: Stage::Body,
            pending: Pending::Next(d.pc as usize + d.width as usize),
            payload: None,
        });
    }

    /// `try.leave A`. With `A = 0`: out of the body or the catch, the
    /// finally runs (then goes on after this instruction), or the try is
    /// closed when it has none; at the end of the finally, the try is
    /// closed and what was pending goes on: the next pc, or the error
    /// raised again. With `A != 0`: the try is closed and whatever it had
    /// pending is dropped (a finally's own `break`, `continue`, `snuff`).
    fn leave(
        &mut self,
        proto: &Proto,
        d: &DecodedInstr,
        next: usize,
        span: Span,
    ) -> Result<Flow, Fault> {
        // In a function that is quiet there is nothing to close but a `finally` that an
        // error came into.
        if proto
            .quiet
            .as_ref()
            .is_some_and(|q| !q.ends_a_finally(d.pc))
        {
            return Ok(Flow::Next(next));
        }
        let open = match self.frame_tries() {
            0 => None,
            _ => self.tries.pop(),
        };
        let Some(open) = open else {
            return Err(misuse(d.op, "found no open try in its frame", span).into());
        };
        // Out of the burns opened inside the try first, as `break`,
        // `continue` and `snuff` leave them in the tree-walker; their own
        // error is raised inside the try.
        if let Err(e) = self.close_burns(open.burns, true) {
            self.tries.push(open);
            return Err(e);
        }
        if d.a != 0 {
            return Ok(Flow::Next(next));
        }
        if open.stage == Stage::Finally {
            self.interp.cough_payload = open.payload;
            return match open.pending {
                Pending::Next(pc) => Ok(Flow::Next(pc)),
                Pending::Raise(e) => Err(e),
            };
        }
        let h = proto
            .handlers
            .get(open.handler)
            .ok_or_else(|| broken("a handler past the table", span))?;
        if h.finally_pc == RESERVED_U32 {
            return Ok(Flow::Next(next));
        }
        Ok(Flow::Next(self.enter_finally(open, h, Pending::Next(next))))
    }

    /// Put `open` back in the finally stage with `pending` to go on to, at
    /// the try's loop nesting: the pc to go to.
    fn enter_finally(&mut self, mut open: Open, h: &HandlerEntry, pending: Pending) -> usize {
        open.stage = Stage::Finally;
        open.pending = pending;
        open.payload = self.interp.cough_payload.take();
        let nest = open.nest;
        if !self.frames.is_empty() {
            self.tries.push(open);
        }
        self.set_nest(nest);
        h.finally_pc as usize
    }

    /// An error was raised: offer it to the open tries, innermost first,
    /// from the frame that raised it out through its callers (each at the
    /// pc of its call). A try that takes it moves the run to its catch or
    /// its finally; a frame with none that does is left. Past the VM's
    /// entry frame the error is the run's.
    ///
    /// `RECORDED` changes nothing here. It gives the recording loop
    /// ([`Machine::record`] and what starts it) a copy of this function
    /// of its own, so the driver's copy keeps the one caller it had.
    fn unwind<const RECORDED: bool>(
        &mut self,
        program: &Program,
        mut e: Fault,
    ) -> Result<(), Fault> {
        let from = self.comes_from_a_leave(program);
        let mut at: Option<usize> = None;
        loop {
            let Some(frame) = self.frames.last() else {
                return Err(e);
            };
            let pc = at.unwrap_or(frame.pc);
            let entry = self.frames.len() == 1;
            let Some(proto) = program.funcs.get(frame.func as usize) else {
                return Err(e);
            };
            e = match self.offer(proto, pc, e)? {
                Some(e) => self.unwind_burns(0, e),
                None => return Ok(()),
            };
            self.was_no_guess(program, from);
            if entry {
                // The caller of `run_frame` gives the frame back.
                return Err(e);
            }
            if let Some(f) = self.frames.pop() {
                self.release(&f);
                self.end_cells(program, &f);
            }
            at = self.frames.last().map(|f| f.site as usize);
        }
    }

    /// The leave on a guess that the error comes from which is about to go through the
    /// frames ([`Native::is_from_there`]).
    #[inline]
    fn comes_from_a_leave(&self, program: &Program) -> Option<native::Leave> {
        if !T::BODIED {
            return None;
        }
        let frame = self.frames.last()?;
        let place = (frame.func as usize, frame.pc as u32);
        program.held()?.is_from_there(place, self.interp.steps())
    }

    /// No `try` of the frame on top takes the error that came `from` there, and the frame
    /// goes. If it's the body's own, that had not failed in its guess
    /// ([`Native::takes_back`]).
    #[inline]
    fn was_no_guess(&self, program: &Program, from: Option<native::Leave>) {
        if let Some(leave) = from {
            if leave.frames == self.frames.len() {
                if let Some(native) = program.held() {
                    native.takes_back(leave);
                }
            }
        }
    }

    /// Offer `e`, raised at `pc` of the current frame, to the frame's open
    /// tries. `None` when one took it (the frame's pc is now its catch or
    /// its finally); `Some(e)` when none did, every try passed over closed.
    fn offer(&mut self, proto: &Proto, pc: usize, e: Fault) -> Result<Option<Fault>, Fault> {
        let span = e.span.unwrap_or_default();
        if let Some(quiet) = &proto.quiet {
            // What waits in the frame of an error that leaves it goes with the frame.
            let Some(takes) = self.lands(quiet, pc) else {
                return Ok(Some(e));
            };
            let Some(h) = proto.handlers.get(takes.handler as usize) else {
                return Err(broken("a handler past the table", span).into());
            };
            // It comes out of the `finally`s that others wait in, and is raised instead of
            // them.
            let from = self.frames.last().map_or(0, |f| f.tries as usize);
            let still = from.saturating_add(takes.others as usize);
            debug_assert!(still <= self.tries.len(), "fewer wait than the table says");
            self.tries.truncate(still);
            if takes.waits {
                #[cfg(test)]
                WAITED.with(|n| n.set(n.get() + 1));
                let open = Open {
                    handler: takes.handler as usize,
                    nest: takes.nest,
                    burns: self.frame_burns(),
                    stage: Stage::Finally,
                    pending: Pending::Next(pc),
                    payload: None,
                };
                let to = self.enter_finally(open, h, Pending::Raise(e));
                if let Some(f) = self.frames.last_mut() {
                    f.pc = to;
                }
                return Ok(None);
            }
            #[cfg(test)]
            CAUGHT.with(|n| n.set([n.get()[0] + 1, n.get()[1]]));
            self.caught(h, takes.nest, e, span)?;
            return Ok(None);
        }
        loop {
            let open = match self.frame_tries() {
                0 => None,
                _ => self.tries.pop(),
            };
            let Some(open) = open else {
                return Ok(Some(e));
            };
            let Some(h) = proto.handlers.get(open.handler) else {
                return Err(broken("a handler past the table", span).into());
            };
            let in_range = (h.pc_start as usize..h.pc_end as usize).contains(&pc);
            let catches = h.handler_pc != h.finally_pc;
            let finally = h.finally_pc != RESERVED_U32;
            match open.stage {
                // Raised in the body, outside the try's range: the body
                // was left without `try.leave`, and the try with it.
                Stage::Body if !in_range => continue,
                Stage::Body if catches && self.interp.exit_requested.is_none() => {
                    let e = self.unwind_burns(open.burns, e);
                    let nest = open.nest;
                    #[cfg(test)]
                    CAUGHT.with(|n| n.set([n.get()[0], n.get()[1] + 1]));
                    self.caught(h, nest, e, span)?;
                    self.tries.push(Open {
                        stage: Stage::Catch,
                        ..open
                    });
                    return Ok(None);
                }
                Stage::Body | Stage::Catch if finally => {
                    let e = self.unwind_burns(open.burns, e);
                    let to = self.enter_finally(open, h, Pending::Raise(e));
                    if let Some(f) = self.frames.last_mut() {
                        f.pc = to;
                    }
                    return Ok(None);
                }
                // No catch and no finally, or raised in the finally: its
                // own error replaces what was pending.
                _ => continue,
            }
        }
    }

    /// The catch of `h` takes `e`: its register has the value a script reads of the
    /// error, and the frame goes on at its first instruction, in as many loops as
    /// the try was opened in.
    fn caught(&mut self, h: &HandlerEntry, nest: u32, e: Fault, span: Span) -> Result<(), Fault> {
        let payload = self.interp.cough_payload.take();
        let base = self.frames.last().map_or(0, |f| f.base);
        if h.catch_reg != RESERVED_U32 {
            self.put(base, h.catch_reg, error_value(&e, payload), span)?;
        }
        if let Some(f) = self.frames.last_mut() {
            f.pc = h.handler_pc as usize;
        }
        self.set_nest(nest);
        Ok(())
    }

    /// `call A, B, C` when `R(A)` holds a compiled function of this
    /// program: arity, depth, then a new frame that starts at the caller's
    /// `R(A+1)` ([`Machine::push`]). The callee is tested where it lies;
    /// only a closure that captured something is counted once more.
    /// `false` when `R(A)` holds anything else, with nothing changed.
    #[inline]
    fn call_here(
        &mut self,
        program: &Rc<Program>,
        proto: &Proto,
        d: &DecodedInstr,
        base: usize,
    ) -> Result<bool, Fault> {
        let at = base.saturating_add(d.a as usize);
        let Some((index, closure)) = self.callee(program, proto, at) else {
            return Ok(false);
        };
        let n = d.b_u as usize;
        let target = self.target(program, index, at, n, proto, d.pc)?;
        if let Some(native) = program.native() {
            if let Some(done) = self.call_native(program, native, index, n, proto, d, base) {
                return done.map(|()| true);
            }
        }
        let caller = (!proto.plain).then(|| base.saturating_add(proto.reg_count));
        let first = at.saturating_add(1);
        self.push(target, index, closure, first, n, d.c, caller, proto, d.pc)?;
        // The caller goes on after the call; an error from the callee is
        // offered to its tries at the call.
        let k = self.frames.len().saturating_sub(2);
        if let Some(c) = self.frames.get_mut(k) {
            c.pc = d.pc as usize + d.width as usize;
            c.site = d.pc;
        }
        Ok(true)
    }

    /// `callf A, B, K`: the function the instruction names (`d.c`, its
    /// index in the program, written there when the caller was loaded) is
    /// made ready at its first entry, then called as [`Machine::call_here`]
    /// calls: a typed entry when the program has one for these arguments,
    /// else a new frame that starts at the caller's `R(A+1)`, with the
    /// depth (`E506`) and the stack's growth (`E514`) checked at the call
    /// and the caller's cells from there up gone ([`Machine::push`]).
    ///
    /// What a `call` finds out of `R(A)` is not looked for: `R(A)` is not
    /// read, the callee is a function of this program by the verifier's
    /// rule, `B` is its arity (so there is no `E401` here), and its frame
    /// has no upvalues. The result row is `R(A)` alone.
    #[inline]
    fn callf_here(
        &mut self,
        program: &Rc<Program>,
        proto: &Proto,
        d: &DecodedInstr,
        base: usize,
    ) -> Result<(), Fault> {
        let index = d.c as usize;
        let n = d.b_u as usize;
        let target = match program.funcs.get(index) {
            Some(t) => t,
            None => {
                let span = span_at(proto, d.pc);
                program.ready(index, span)?;
                program
                    .funcs
                    .get(index)
                    .ok_or_else(|| broken("no such function", span))?
            }
        };
        if let Some(native) = program.native() {
            if let Some(done) = self.call_native(program, native, index, n, proto, d, base) {
                return done;
            }
        }
        let caller = (!proto.plain).then(|| base.saturating_add(proto.reg_count));
        let first = base.saturating_add(d.a as usize).saturating_add(1);
        self.push(target, index, None, first, n, 0, caller, proto, d.pc)?;
        // The caller goes on after the call; an error from the callee is
        // offered to its tries at the call.
        let k = self.frames.len().saturating_sub(2);
        if let Some(c) = self.frames.get_mut(k) {
            c.pc = d.pc as usize + d.width as usize;
            c.site = d.pc;
        }
        Ok(())
    }

    /// The registers of a caller whose registers may carry cells, from its
    /// call's first argument (`first`) to its last register (below `end`), are
    /// the called function's now: each of the `n` arguments is the value its cell
    /// had, and none of them carries one.
    fn hand_over(&mut self, first: usize, n: usize, end: usize) {
        let params = first.saturating_add(n);
        for i in first..params {
            if let Some(cell) = self.cells.get_mut(i).and_then(Option::take) {
                if let Some(slot) = self.stack.get_mut(i) {
                    *slot = cell.borrow().clone();
                }
            }
        }
        self.forget_cells(params, end);
    }

    /// `call A, B, C` of function `func` as native code, when the program
    /// has an entry of it for these `n` arguments' types and the stack
    /// has room for the calls native code may nest (`native::has_room`).
    /// `None`, with nothing changed, when it does not: the call pushes a
    /// frame as any other.
    ///
    /// What a frame's call does, this does: the call's depth is counted
    /// at the call's position (`E506`) and given back; the cells of the
    /// caller's registers from the first argument up are gone
    /// ([`Machine::push`]); the result goes to `R(A)` with the rest of
    /// its row null; and an error is raised at the call, where the
    /// caller's tries are offered it. `d` is the `call` or the `callf`:
    /// a `callf`'s row is `R(A)` alone (its `c` names the callee).
    ///
    /// What a frame needs and this does not, it does not do. The callee
    /// gets no registers, so the register stack does not grow and its
    /// ceiling (`E514`, the VM's own limit, which the tree-walker has
    /// not) is not reached by this call. And the closure's upvalues are
    /// not read: an entry's code depends on its arguments alone (the
    /// compiler makes one only for a function that reads no variable of
    /// another), so every closure of the function is the same to it.
    ///
    /// Out of line: its frame holds the arguments' slots, and
    /// `run_frame_code`'s must stay small (a builtin's callback re-enters
    /// it).
    ///
    /// From the first such call on, machine code makes them by itself
    /// ([`Native::opens_entry`]).
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn call_native(
        &mut self,
        program: &Program,
        native: &Native,
        func: usize,
        n: usize,
        proto: &Proto,
        d: &DecodedInstr,
        base: usize,
    ) -> Option<Result<(), Fault>> {
        let native = match T::LATE {
            false => native,
            true => native.typed()?,
        };
        let at = base.saturating_add(d.a as usize);
        let first = at.saturating_add(1);
        let (entry, ret, slots) = native.entry(func, n, |k, ty| {
            let i = first.saturating_add(k);
            if !proto.plain {
                if let Some(Some(cell)) = self.cells.get(i) {
                    return native::slot(ty, &cell.borrow());
                }
            }
            native::slot(ty, self.stack.get(i)?)
        })?;
        let args = slots.get(..n)?;
        if !native::has_room(self.interp.calls_left()) {
            return None;
        }
        let coded = match T::LATE {
            false => native,
            true => native.late_unit()?,
        };
        native.opens_entry(coded, &program.functions, func, entry);
        if self.interp.takes_samples() {
            proto.goes_into_code(d.pc);
        }
        if let Err(e) = self.interp.enter_call(Span::default()) {
            return Some(Err(e.at(span_at(proto, d.pc)).into()));
        }
        if !proto.plain {
            self.hand_over(first, n, base.saturating_add(proto.reg_count));
        }
        let result = match T::LATE {
            false => native.run(self.interp, entry, ret, args),
            true => native.run_unit(self.interp, entry, ret, args),
        };
        self.interp.leave_call();
        let v = match result {
            Ok(v) => v,
            Err(e) => return Some(Err(e.into())),
        };
        if !self.write_result(at, extra_results(d), v) {
            let span = span_at(proto, d.pc);
            return Some(Err(broken("a result register past its frame", span).into()));
        }
        // The caller goes on after the call.
        if let Some(f) = self.frames.last_mut() {
            f.pc = d.pc as usize + d.width as usize;
        }
        Some(Ok(()))
    }

    /// What a call needs of `R(at)` when it holds a compiled function of
    /// this program: its index, and the value itself when it captured
    /// something. A register of a plain frame carries no cell.
    #[inline(always)]
    fn callee(
        &self,
        program: &Rc<Program>,
        proto: &Proto,
        at: usize,
    ) -> Option<(usize, Option<Rc<Function>>)> {
        if !proto.plain {
            if let Some(Some(cell)) = self.cells.get(at) {
                return compiled_parts(&cell.borrow(), program);
            }
        }
        compiled_parts(self.stack.get(at)?, program)
    }

    /// The function a call of `R(at)` enters, made ready at its first
    /// entry, with its arity checked against the call's `n` arguments
    /// (`E401`, worded from the function value).
    #[allow(clippy::too_many_arguments)]
    fn target<'p>(
        &self,
        program: &'p Program,
        index: usize,
        at: usize,
        n: usize,
        proto: &Proto,
        pc: u32,
    ) -> Result<&'p Proto, Fault> {
        let target = match program.funcs.get(index) {
            Some(t) => t,
            None => {
                let span = span_at(proto, pc);
                program.ready(index, span)?;
                program
                    .funcs
                    .get(index)
                    .ok_or_else(|| broken("no such function", span))?
            }
        };
        if n != target.arity {
            return Err(self.arity_error(at, n, span_at(proto, pc)));
        }
        Ok(target)
    }

    /// `E401` for the function in `R(at)` called with `n` arguments.
    #[cold]
    #[inline(never)]
    fn arity_error(&self, at: usize, n: usize, span: Span) -> Fault {
        match self.get_abs(at, span) {
            Ok(Value::Func(f)) => arity_mismatch(&f, n, span).into(),
            Ok(_) => broken("a callee that is not a function", span).into(),
            Err(e) => e,
        }
    }

    /// A new frame of `target` (function `index`; `closure`, the value
    /// called, when it captured something) that starts at `first`, the
    /// caller's `R(A+1)`: its first
    /// `n` registers are the arguments where they are, nothing is copied,
    /// and the rest of its registers are set to null. `caller` is the end
    /// of the caller's registers when its function makes cells: its cells
    /// from `first` up are gone (an argument's value is read out of its
    /// cell), as `docs/BYTECODE.md` says of what a call leaves undefined.
    /// The depth (`E506`) and the stack's growth (`E514`) are checked
    /// first, at the call's position (`pc` of `proto`).
    ///
    /// Part of each of its two callers: as a function of its own it made
    /// every call on the general path 20 instructions dearer.
    #[allow(clippy::too_many_arguments)]
    #[inline(always)]
    fn push(
        &mut self,
        target: &Proto,
        index: usize,
        closure: Option<Rc<Function>>,
        first: usize,
        n: usize,
        extra: u32,
        caller: Option<usize>,
        proto: &Proto,
        pc: u32,
    ) -> Result<(), Fault> {
        if let Err(e) = self.interp.enter_call(Span::default()) {
            return Err(e.at(span_at(proto, pc)).into());
        }
        let base = first;
        let params = base.saturating_add(n);
        let end = base.saturating_add(target.reg_count);
        if end > self.stack.len() {
            if let Err(e) = self.grow_to(end, span_at(proto, pc)) {
                self.interp.leave_call();
                return Err(e);
            }
        }
        if let Some(caller_end) = caller {
            for i in base..params {
                if let Some(cell) = self.cells.get_mut(i).and_then(Option::take) {
                    if let Some(slot) = self.stack.get_mut(i) {
                        *slot = cell.borrow().clone();
                    }
                }
            }
            self.forget_cells(params, caller_end);
        }
        if let Some(regs) = self.stack.get_mut(params..end) {
            // One test of its kind a register, and no call for one that
            // owns nothing: `fill` clones into each and drops what was
            // there through a call each.
            for slot in regs {
                overwrite(slot, Value::Null);
            }
        }
        let up = match closure {
            Some(f) => {
                self.closures.push(f);
                (self.closures.len() - 1) as u32
            }
            None => NO_UPVALUES,
        };
        let (tries, burns) = (self.tries.len(), self.burns.len());
        self.frames
            .push(Frame::new(index, base, extra, up, tries, burns));
        Ok(())
    }

    /// A frame that ends gives up the cells it made.
    fn end_cells(&mut self, program: &Program, f: &Frame) {
        if let Some(p) = program.funcs.get(f.func as usize).filter(|p| !p.plain) {
            self.end_frame(f, p);
        }
    }

    /// `f` has ended, a frame of `proto`, which makes cells. The run's own
    /// frame, function 0's, is its machine's last: what that held is the
    /// machine's to let go of ([`run_frame_on`]).
    fn end_frame(&mut self, f: &Frame, proto: &Proto) {
        if f.func != 0 {
            self.forget_cells(f.base, f.base.saturating_add(proto.reg_count));
        }
    }

    /// The run's own frame has ended in a process that goes on. The program's
    /// functions hold each other by its cells, every one of them it may be.
    fn end_of_the_program(&mut self) {
        self.stack.clear();
        let cells = self.cells.iter().flatten().cloned();
        crate::holds::end_of_a_run(cells.map(crate::holds::Thing::Cell));
        self.cells.clear();
    }

    /// `tailcall A, B` when `R(A)` holds a compiled function of this
    /// program: the frame is reused, and keeps holding the depth and loop
    /// nesting of the frame it replaces, so the interpreter's counts are
    /// the ones a plain call would leave. The arguments, `R(A+1..A+1+B)`,
    /// move down to the frame's `R(0..B)` (each register is read before
    /// one below it is written over), and the rest of the new function's
    /// registers are set to null. `false` when `R(A)` holds anything else,
    /// with nothing changed.
    fn tail_here(
        &mut self,
        program: &Rc<Program>,
        proto: &Proto,
        d: &DecodedInstr,
        base: usize,
    ) -> Result<bool, Fault> {
        let at = base.saturating_add(d.a as usize);
        let Some((index, closure)) = self.callee(program, proto, at) else {
            return Ok(false);
        };
        let n = d.b_u as usize;
        let target = self.target(program, index, at, n, proto, d.pc)?;
        // The replaced function ends: its burns close as a `snuff` leaves them.
        self.close_burns(0, true)?;
        if let Err(e) = self.interp.enter_call(Span::default()) {
            return Err(e.at(span_at(proto, d.pc)).into());
        }
        // Whatever is raised here is raised in the function that calls, whose
        // tries it's offered to: so its frame is still that one's.
        let end = base.saturating_add(target.reg_count);
        if end > self.stack.len() {
            if let Err(e) = self.grow_to(end, span_at(proto, d.pc)) {
                self.interp.leave_call();
                return Err(e);
            }
        }
        let Some(frame) = self.frames.last_mut() else {
            return Err(broken("an empty call stack", span_at(proto, d.pc)).into());
        };
        frame.held_calls += 1;
        frame.held_nest = frame.held_nest.saturating_add(frame.nest);
        frame.nest = 0;
        frame.func = index as u32;
        frame.pc = 0;
        let (tries, old) = (frame.tries as usize, frame.up);
        // The replaced function's tries end with it, and its closure.
        self.tries.truncate(tries);
        let up = match (old, closure) {
            (NO_UPVALUES, None) => NO_UPVALUES,
            (NO_UPVALUES, Some(f)) => {
                self.closures.push(f);
                (self.closures.len() - 1) as u32
            }
            (old, Some(f)) => {
                if let Some(slot) = self.closures.get_mut(old as usize) {
                    *slot = f;
                }
                old
            }
            (old, None) => {
                self.closures.truncate(old as usize);
                NO_UPVALUES
            }
        };
        if let Some(frame) = self.frames.last_mut() {
            frame.up = up;
        }
        let first = at.saturating_add(1);
        for k in 0..n {
            let from = first.saturating_add(k);
            let v = if proto.plain {
                // Read once and never again: the frame starts over it.
                match self.stack.get_mut(from) {
                    Some(slot) => std::mem::replace(slot, Value::Null),
                    None => {
                        return Err(broken("a register past its frame", span_at(proto, d.pc)).into())
                    }
                }
            } else {
                self.get_abs(from, span_at(proto, d.pc))?
            };
            if let Some(slot) = self.stack.get_mut(base.saturating_add(k)) {
                *slot = v;
            }
        }
        if !proto.plain {
            self.forget_cells(base, base.saturating_add(proto.reg_count));
        }
        let params = base.saturating_add(n);
        if let Some(regs) = self.stack.get_mut(params..end) {
            for slot in regs {
                overwrite(slot, Value::Null);
            }
        }
        Ok(true)
    }

    /// `ret A`: leave the current frame with `R(A)`. `Some(v)` when it was
    /// the machine's first frame: the run is over. An error closing the
    /// frame's burns is raised in the frame, at the `ret`.
    ///
    /// `RECORDED` changes nothing here. It gives the recording loop
    /// ([`Machine::record`] and what starts it) a copy of this function
    /// of its own, so the driver's copy keeps the one caller it had.
    #[inline]
    fn ret_here<const RECORDED: bool>(
        &mut self,
        program: &Rc<Program>,
        proto: &Proto,
        d: &DecodedInstr,
        base: usize,
    ) -> Result<Option<Value>, Fault> {
        // `snuff` out of a burn: each burn is left as completed first, and
        // an error recording one is raised here, in the frame.
        if self.frame_burns() != 0 {
            if let Err(e) = self.close_burns(0, true) {
                if let Some(f) = self.frames.last_mut() {
                    f.pc = d.pc as usize;
                }
                return Err(e);
            }
        }
        let i = base.saturating_add(d.a as usize);
        let carried = match proto.plain {
            true => None,
            false => self
                .cells
                .get(i)
                .and_then(|c| c.as_ref().map(|c| c.borrow().clone())),
        };
        let v = match carried {
            Some(v) => v,
            // The frame ends here, and no register of it is read again
            // before a write: the value is moved out, not copied.
            None => match self.stack.get_mut(i) {
                Some(slot) => std::mem::replace(slot, Value::Null),
                None => {
                    if let Some(f) = self.frames.last_mut() {
                        f.pc = d.pc as usize;
                    }
                    return Err(broken("a register past its frame", span_at(proto, d.pc)).into());
                }
            },
        };
        let Some(frame) = self.frames.pop() else {
            return Err(broken("an empty call stack", span_at(proto, d.pc)).into());
        };
        self.release(&frame);
        if !proto.plain {
            self.end_frame(&frame, proto);
        }
        if self.frames.is_empty() {
            return Ok(Some(v));
        }
        if frame.extra & again::TO_WALK != 0 {
            return self.walks_on(program, v).map(|()| None);
        }
        if !self.give_result(&frame, v) {
            return Err(broken("a result register past its frame", span_at(proto, d.pc)).into());
        }
        Ok(None)
    }

    /// Leave the current frame with `v` (a tail call of what is not a
    /// compiled function). `Some(v)` when it was the entry frame: the run
    /// is over.
    ///
    /// `RECORDED` changes nothing here. It gives the recording loop
    /// ([`Machine::record`] and what starts it) a copy of this function
    /// of its own, so the driver's copy keeps the one caller it had.
    fn ret<const RECORDED: bool>(
        &mut self,
        program: &Rc<Program>,
        v: Value,
        span: Span,
    ) -> Result<Option<Value>, Fault> {
        // `snuff` out of a burn: each burn is left as completed first, and
        // an error recording one is raised here, in the frame.
        self.close_burns(0, true)?;
        let frame = self
            .frames
            .pop()
            .ok_or_else(|| broken("an empty call stack", span))?;
        self.release(&frame);
        self.end_cells(program, &frame);
        if self.frames.is_empty() {
            return Ok(Some(v));
        }
        if frame.extra & again::TO_WALK != 0 {
            return self.walks_on(program, v).map(|()| None);
        }
        if !self.give_result(&frame, v) {
            return Err(broken("a result register past its frame", span).into());
        }
        Ok(None)
    }

    /// A call's result: `R(A)` (the absolute register `reg`) is the value;
    /// the rest of the row's result window, `R(A+1..A+C+1)`, is null (a
    /// CigScript call has one result). `false`, with nothing written, when
    /// the row is past the stack.
    #[inline]
    fn write_result(&mut self, reg: usize, extra: u32, v: Value) -> bool {
        let end = reg.saturating_add(extra as usize).saturating_add(1);
        if end > self.stack.len() {
            return false;
        }
        self.store(reg, v);
        for i in reg.saturating_add(1)..end {
            self.store(i, Value::Null);
        }
        true
    }

    /// The result `v` of the call whose frame `ended`, for the frame on top,
    /// which made it. `false`, with nothing written, when it goes past the
    /// stack.
    #[inline]
    fn give_result(&mut self, ended: &Frame, v: Value) -> bool {
        let below = ended.base.saturating_sub(1);
        if ended.extra & TO_REGISTER == 0 {
            return self.write_result(below, ended.extra, v);
        }
        // The function's value was put there for this call alone.
        if let Some(slot) = self.stack.get_mut(below) {
            overwrite(slot, Value::Null);
        }
        let base = self.frames.last().map_or(0, |caller| caller.base);
        self.write_result(base.saturating_add(to_register(ended.extra)), 0, v)
    }

    /// `R = v` at absolute register `i`, inside the stack: into its cell
    /// when it carries one.
    #[inline(always)]
    fn store(&mut self, i: usize, v: Value) {
        if let Some(Some(cell)) = self.cells.get(i) {
            *cell.borrow_mut() = v;
        } else if let Some(slot) = self.stack.get_mut(i) {
            *slot = v;
        }
    }
}

impl<T: Tier> Machine<'_, T> {
    /// What the `getfield` ending at `next` gives, or raises, for an object
    /// that has no such field: the `nop` after it says what the read is for
    /// ([`note`]).
    #[cold]
    #[inline(never)]
    fn no_field(
        &mut self,
        proto: &Proto,
        next: usize,
        obj: Value,
        name: &str,
        span: Span,
    ) -> Result<Value, Fault> {
        let at = span_of(proto, next);
        match said_after(proto, next) {
            None => Ok(self.interp.member(obj, name, false, span)?),
            Some(note::SAFE) => Ok(self.interp.member(obj, name, true, span)?),
            Some(note::TO_STORE) => {
                let hint = std::cell::Cell::new(0);
                Ok(stored_field(&obj, name, &hint, span, at)?)
            }
            Some(_) => Err(misuse(Op::NOP, "says what no field read knows", at).into()),
        }
    }

    /// The burn instructions, `pack` and `chain.make`.
    fn burn_op(
        &mut self,
        proto: &Proto,
        d: &DecodedInstr,
        base: usize,
        span: Span,
    ) -> Result<Flow, Fault> {
        let next = d.pc as usize + d.width as usize;
        match d.op {
            Op::BURN_ENTER => {
                let region = proto
                    .regions
                    .get(d.b_u as usize)
                    .ok_or_else(|| broken("a region past the table", span))?;
                let unlit = region.unlit;
                // A computed label is read when the burn is entered, before
                // it opens; its error takes the row of a `nop` right after.
                let label = match &region.label {
                    Label::None => None,
                    Label::Text(s) => Some(s.clone()),
                    Label::Reg(r) => {
                        let v = self.get(base, *r, span)?;
                        let at = part_spans(proto, next, 1, span);
                        Some(burn_label(&v, at.first().copied().unwrap_or(span))?)
                    }
                };
                if self.frames.is_empty() {
                    return Err(broken("an empty call stack", span).into());
                }
                self.burns.push(OpenBurn {
                    unlit,
                    label,
                    span,
                    comp: None,
                });
                self.interp.burn_open(unlit);
            }
            Op::COMP_ENTER => {
                let source = name(proto, d.b_u, span)?.to_string();
                let state_name =
                    Some(name(proto, d.c, span)?.to_string()).filter(|n| !n.is_empty());
                let state = match state_name {
                    Some(_) => Some(self.get(base, d.a, span)?),
                    None => None,
                };
                let open = self.frame_burns() != 0;
                let burn = open
                    .then(|| self.burns.last_mut())
                    .flatten()
                    .ok_or_else(|| misuse(d.op, "found no open burn in its frame", span))?;
                // An unlit burn changes nothing, so the tree-walker records
                // no compensation for one.
                if !burn.unlit {
                    if burn.comp.is_some() {
                        return Err(misuse(
                            d.op,
                            "found its burn's compensation entered already",
                            span,
                        )
                        .into());
                    }
                    burn.comp = Some(Comp {
                        open: true,
                        mark: 0,
                        source,
                        state_name,
                        state,
                        line: span.line,
                    });
                    self.interp.compensate_open();
                }
            }
            Op::COMP_LEAVE => {
                let open = self.frame_burns() != 0;
                let burn = open
                    .then(|| self.burns.last_mut())
                    .flatten()
                    .ok_or_else(|| misuse(d.op, "found no open burn in its frame", span))?;
                if !burn.unlit {
                    let comp = burn.comp.as_mut().filter(|c| c.open).ok_or_else(|| {
                        misuse(d.op, "found no compensation entered in its burn", span)
                    })?;
                    comp.open = false;
                    comp.mark = self.interp.compensate_close();
                }
            }
            Op::BURN_LEAVE => {
                let burn = match self.frame_burns() {
                    0 => None,
                    _ => self.burns.pop(),
                };
                let burn =
                    burn.ok_or_else(|| misuse(d.op, "found no open burn in its frame", span))?;
                self.close_burn(burn, true)?;
            }
            Op::BURN_OP => {
                let n = if d.wide { d.c >> 8 } else { d.c >> 4 };
                let b = proto
                    .effects
                    .get(d.b_u as usize)
                    .copied()
                    .flatten()
                    .ok_or_else(|| broken("a burn.op callee that did not load", span))?;
                let in_own_burn = self.frame_burns() != 0;
                if !in_own_burn && !proto.requires_burn {
                    return Err(outside_burn(b.name, span).into());
                }
                let args = self.window(base, d.a + 1, n, span)?;
                let v = self.interp.call_builtin(b, &args, span)?;
                self.set(base, d.a, v, span)?;
            }
            Op::PACK => {
                self.pack_place(span)?;
                let values = self.window(base, d.a, d.b_u, span)?;
                let at = part_spans(proto, next, values.len(), span);
                let mut roots = Vec::with_capacity(values.len());
                for (v, s) in values.iter().zip(at) {
                    roots.push(pack_root(v, s)?);
                }
                self.interp.declare_pack(roots, span)?;
            }
            Op::CHAIN_MAKE => {
                let window = self.window(base, d.a + 1, d.b_u, span)?;
                let Some((Value::Str(chain), pairs)) = window.split_first() else {
                    return Err(misuse(d.op, "found no chain name in its window", span).into());
                };
                if pairs.len() % 2 != 0 {
                    return Err(misuse(d.op, "found a step without its label", span).into());
                }
                let at = part_spans(proto, next, pairs.len() / 2, span);
                let mut steps = Vec::with_capacity(pairs.len() / 2);
                for (n, (pair, s)) in pairs.chunks_exact(2).zip(at).enumerate() {
                    let (label, value) = match pair {
                        [Value::Str(l), v] => (Some(l.to_string()), v.clone()),
                        [Value::Null, v] => (None, v.clone()),
                        _ => {
                            return Err(misuse(
                                d.op,
                                "found a step label that is not a string",
                                span,
                            )
                            .into())
                        }
                    };
                    steps.push(chain_step(chain, n, label, value, s)?);
                }
                let made = make_chain(chain, steps);
                // C = 1: a `chain` statement of the script's top level,
                // declared in the interpreter's globals as the
                // tree-walker declares it, so `--light` finds it there.
                match d.c {
                    0 => {}
                    1 if matches!(self.frames.as_slice(), [f] if f.func == 0) => {
                        if !self.interp.globals.declare(chain, made.clone(), false) {
                            return Err(crate::diagnostics::check(format!(
                                "`{chain}` is already declared in this scope"
                            ))
                            .code("E306")
                            .at(span)
                            .into());
                        }
                    }
                    _ => {
                        return Err(misuse(
                            d.op,
                            "marks a top-level chain outside the top level",
                            span,
                        )
                        .into())
                    }
                }
                self.set(base, d.a, made, span)?;
            }

            _ => return Err(broken("an instruction sent to the wrong group", span).into()),
        }
        Ok(Flow::Next(next))
    }

    /// `pack` where the checker allows `pack { }`: at the top level, outside
    /// every block, once, before anything burned. Otherwise the checker's
    /// own E753.
    fn pack_place(&self, span: Span) -> Result<(), Fault> {
        use crate::check::{pack_misplaced, PackPlace};
        let top = matches!(self.frames.as_slice(), [f] if f.func == 0) && self.tries.is_empty();
        let kernel = &self.interp.kernel;
        if !top || self.interp.in_burn() {
            return Err(pack_misplaced(PackPlace::InBlock, span).into());
        }
        if kernel.pack().is_some() {
            return Err(pack_misplaced(PackPlace::Second, span).into());
        }
        if !kernel.journal().is_empty() || !kernel.planned.is_empty() {
            return Err(pack_misplaced(PackPlace::NotFirst, span).into());
        }
        Ok(())
    }

    /// Close `b`, the current frame's innermost burn, as the tree-walker's
    /// `burn { }` ends: the compensation's mark, the depths, then (when the
    /// block `completed`) the compensation recorded.
    fn close_burn(&mut self, b: OpenBurn, completed: bool) -> Result<(), Fault> {
        let mark = match &b.comp {
            Some(c) if c.open => self.interp.compensate_close(),
            Some(c) => c.mark,
            None => 0,
        };
        self.interp.burn_close(b.unlit);
        match b.comp {
            Some(c) if completed => self
                .interp
                .record_compensation(
                    crate::burn::journal::Compensation {
                        source: c.source,
                        state_name: c.state_name,
                        state: serde_json::Value::Null,
                        state_rows: Vec::new(),
                        line: c.line,
                        label: b.label,
                        command: None,
                        cwd: None,
                    },
                    c.state.as_ref(),
                    mark,
                    b.span,
                )
                .map_err(Into::into),
            _ => Ok(()),
        }
    }

    /// Leave the current frame's burns down to `keep`, innermost first, as
    /// completed blocks (`snuff`, `break`, `continue`, `try.leave`). The
    /// first error stops it; the burns left open close as it unwinds.
    fn close_burns(&mut self, keep: usize, completed: bool) -> Result<(), Fault> {
        loop {
            let b = match self.frame_burns() > keep {
                true => self.burns.pop(),
                false => None,
            };
            match b {
                Some(b) => self.close_burn(b, completed)?,
                None => return Ok(()),
            }
        }
    }

    /// An error leaves the current frame's burns down to `keep`, innermost
    /// first: completed only when `exit()` was asked for. An error recording
    /// a compensation replaces `e`, as it does in the tree-walker.
    fn unwind_burns(&mut self, keep: usize, mut e: Fault) -> Fault {
        let completed = self.interp.exit_requested.is_some();
        while let Err(e2) = self.close_burns(keep, completed) {
            e = e2;
        }
        e
    }

    /// `R(r)` of a loop window, which holds an int when the lowering wrote
    /// the loop right.
    fn int_at(&self, base: usize, r: u32, op: Op, span: Span) -> Result<i64, Fault> {
        match self.get(base, r, span)? {
            Value::Int(i) => Ok(i),
            _ => Err(misuse(op, "found a loop window that holds no int", span).into()),
        }
    }

    /// `forprep`'s window `R(A..A+3)` (start, limit, step): the start, the
    /// step and how many turns the loop makes. With step 1 it is `a..b`
    /// exactly: the tree-walker's E403 for bounds that are not ints and its
    /// E512 for more than 10,000,000 numbers. Another step counts its turns
    /// the same way, under the same limit.
    fn for_window(&self, base: usize, a: u32, span: Span) -> Result<(i64, u64), Fault> {
        let start = self.get(base, a, span)?;
        let limit = self.get(base, a + 1, span)?;
        let (Value::Int(start), Value::Int(limit)) = (&start, &limit) else {
            return match binary(BinOp::Range, start, limit, span) {
                Err(e) => Err(e.into()),
                Ok(_) => Err(misuse(Op::FORPREP, "made a range it cannot run", span).into()),
            };
        };
        let step = match self.get(base, a + 2, span)? {
            Value::Int(s) if s != 0 => s,
            _ => {
                return Err(
                    misuse(Op::FORPREP, "found a step that is not a nonzero int", span).into(),
                )
            }
        };
        let (start, limit) = (*start, *limit);
        let width = if step > 0 {
            i128::from(limit) - i128::from(start)
        } else {
            i128::from(start) - i128::from(limit)
        };
        let turns = if width <= 0 {
            0
        } else {
            let s = i128::from(step).abs();
            (width + s - 1) / s
        };
        range_fits(0, i64::try_from(turns).unwrap_or(i64::MAX), span)?;
        Ok((start, u64::try_from(turns).unwrap_or(u64::MAX)))
    }
}

/// The position of part `i` of the instruction ending at `next` (an
/// index's, an object's): the line row of the `i`-th `nop` right after
/// the instruction when the run of `nop`s reaches it, else the
/// instruction's own. [`part_spans`]'s rule, for one part and with
/// nothing allocated.
fn part_span(proto: &Proto, next: usize, i: usize, span: Span) -> Span {
    let all_nops = (0..=i).all(
        |k| matches!(proto.code.get(next.saturating_add(k)), Some(Some(d)) if d.op == Op::NOP),
    );
    if !all_nops {
        return span;
    }
    proto
        .spans
        .get(next.saturating_add(i))
        .copied()
        .unwrap_or(span)
}

/// What a builtin is told of its call's position where nobody knows it yet: no text ends in
/// front of where it begins. The error it raises gets its position from whoever does
/// ([`Host::builtin`]).
const NOWHERE: Span = Span {
    start: usize::MAX,
    end: 0,
    line: 0,
    col: 0,
};

/// The position of the instruction at `pc` (the function's first token's
/// when the line table gives none), as the general path takes it.
#[inline]
fn span_of(proto: &Proto, pc: usize) -> Span {
    proto.spans.get(pc).copied().unwrap_or_default()
}

/// `R(start..start+n)` read in place: `None` when a register of it
/// carries a cell (or it runs past the stack), so the caller reads it
/// through the cells.
#[inline]
fn in_place<'s>(
    stack: &'s [Value],
    cells: &[Option<Cell>],
    start: usize,
    n: usize,
) -> Option<&'s [Value]> {
    let end = start.saturating_add(n);
    let plain = cells
        .get(start..end)
        .is_some_and(|c| c.iter().all(Option::is_none));
    if !plain {
        return None;
    }
    stack.get(start..end)
}

/// The positions of the `n` parts of the instruction ending at `next`
/// (`pack`'s roots, `chain.make`'s steps): part `i` takes the line row of
/// the `i`-th `nop` right after the instruction, when the run of `nop`s
/// reaches it; else the instruction's own position.
fn part_spans(proto: &Proto, next: usize, n: usize, span: Span) -> Vec<Span> {
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let pc = next.saturating_add(i);
        let nop = matches!(proto.code.get(pc), Some(Some(d)) if d.op == Op::NOP);
        if !nop {
            break;
        }
        out.push(proto.spans.get(pc).copied().unwrap_or(span));
    }
    out.resize(n, span);
    out
}

/// The string constant `K[i]`: a field or method name (verified a string).
fn name(proto: &Proto, i: u32, span: Span) -> Result<Text, Fault> {
    match proto.consts.get(i as usize) {
        Some(Value::Str(s)) => Ok(Text::clone(s)),
        _ => Err(broken("a name that is not a string constant", span).into()),
    }
}

/// How many registers past `R(A)` a call's result row has: a `call`'s `C`.
/// A `callf` has one result, and its `C` names the callee.
#[inline(always)]
fn extra_results(d: &DecodedInstr) -> u32 {
    match d.op {
        Op::CALLF => 0,
        _ => d.c,
    }
}

/// The source position of `pc` in `proto`, looked up when an error is
/// built.
#[cold]
#[inline(never)]
fn span_at(proto: &Proto, pc: u32) -> Span {
    proto.spans.get(pc as usize).copied().unwrap_or_default()
}

/// A compiled function of this program in `v`: its index, and the value
/// itself when it captured something.
#[inline(always)]
fn compiled_parts(v: &Value, program: &Rc<Program>) -> Option<(usize, Option<Rc<Function>>)> {
    let (f, cf) = compiled(v, program)?;
    Some((cf.index(), held_for_a_frame(f, cf)))
}

/// `call A, B, C` between two runs of the fast loop, from a frame whose
/// registers carry no cell: what [`Machine::call_here`] does when `R(A)`
/// holds a function of this program that is loaded, takes these `B`
/// arguments and has no native entry, the depth has room for one more
/// call and the stack already holds the callee's registers. The
/// callee's frame is on top then, at its first instruction, and the
/// caller's says where it goes on and where the call is; the callee's
/// function is returned. The callee says itself whether the native
/// code has an entry for it ([`Proto::native`]): one that has, or does
/// not know yet, is the general path's, which loads the code.
///
/// `None`, with nothing changed, for any other call: the general path
/// makes it, or raises its error at the call.
#[inline(always)]
fn quick_call<'p, T: Tier>(
    m: &mut Machine<'_, T>,
    program: &'p Rc<Program>,
    base: usize,
    d: &DecodedInstr,
) -> Option<&'p Proto> {
    let at = base.checked_add(d.a as usize)?;
    let n = d.b_u as usize;
    let (below, above) = m
        .stack
        .split_at_mut_checked(at.checked_add(1)?.checked_add(n)?)?;
    let Value::Func(f) = below.get(at)? else {
        return None;
    };
    let cf = match &f.body {
        FnBody::Compiled(cf) if Rc::ptr_eq(&cf.program, program) => cf,
        _ => return None,
    };
    let target = program.funcs.get(cf.index())?;
    if n != target.arity || target.native.get().entry() {
        return None;
    }
    let index = cf.index();
    // The callee's registers past its arguments.
    let rest = above.get_mut(..target.reg_count.checked_sub(n)?)?;
    let caller = m.frames.last_mut()?;
    if !m.interp.try_enter_call() {
        return None;
    }
    // The call is made from here on: nothing below fails.
    for slot in rest {
        overwrite(slot, Value::Null);
    }
    let up = match held_for_a_frame(f, cf) {
        None => NO_UPVALUES,
        Some(f) => {
            m.closures.push(f);
            (m.closures.len() - 1) as u32
        }
    };
    caller.pc = d.pc as usize + d.width as usize;
    caller.site = d.pc;
    let (tries, burns) = (m.tries.len(), m.burns.len());
    m.frames
        .push(Frame::new(index, at + 1, d.c, up, tries, burns));
    #[cfg(test)]
    QUICK_CALLS.with(|n| n.set(n.get() + 1));
    Some(target)
}

/// `callf A, B, K` between two runs of the fast loop, from a frame whose
/// registers carry no cell: what [`Machine::callf_here`] does when the
/// function the instruction names is loaded and has no native entry, the
/// depth has room for one more call and the stack already holds the
/// callee's registers. Those four are all it asks: the callee is in the
/// instruction (`d.c`, its index in the program), the verifier held `B`
/// to its arity and the function to having no upvalues, and `R(A)` is
/// not read. The callee's frame is on top then, at its first
/// instruction, with no upvalue list; the callee's function is returned.
///
/// `None`, with nothing changed, for any other: the general path loads
/// the function, calls its typed entry, grows the stack, or raises
/// `call`'s own error for the depth at the call.
///
/// A function of its own, never inlined, where [`quick_call`] and
/// [`quick_ret`] are part of [`Machine::run_fast_frames`]. Counted, in
/// instructions a call and its return: as part of that loop a `callf`
/// took 476 (of `call`'s 568 for no argument) and made every `call` and
/// `ret` of the same loop 8 dearer, 585 for 577 through a local, which
/// put a program that calls only values past where it was; on its own a
/// `callf` takes 490 and a `call` what it took.
#[inline(never)]
fn quick_callf<'p, T: Tier>(
    m: &mut Machine<'_, T>,
    program: &'p Rc<Program>,
    base: usize,
    d: &DecodedInstr,
) -> Option<&'p Proto> {
    let index = d.c as usize;
    let target = program.funcs.get(index)?;
    if target.native.get().entry() {
        return None;
    }
    let first = base.checked_add(d.a as usize)?.checked_add(1)?;
    // The callee's registers past its arguments.
    let params = first.checked_add(d.b_u as usize)?;
    let rest = m
        .stack
        .get_mut(params..first.checked_add(target.reg_count)?)?;
    let caller = m.frames.last_mut()?;
    if !m.interp.try_enter_call() {
        return None;
    }
    // The call is made from here on: nothing below fails.
    for slot in rest {
        overwrite(slot, Value::Null);
    }
    caller.pc = d.pc as usize + d.width as usize;
    caller.site = d.pc;
    let (tries, burns) = (m.tries.len(), m.burns.len());
    m.frames
        .push(Frame::new(index, first, 0, NO_UPVALUES, tries, burns));
    #[cfg(test)]
    QUICK_CALLFS.with(|n| n.set(n.get() + 1));
    Some(target)
}

/// What `make` gives, timed as an instruction `op` of the VM's where a build counts
/// them and there is something.
#[inline(always)]
fn timed<R>(op: Op, make: impl FnOnce() -> Option<R>) -> Option<R> {
    #[cfg(feature = "bench-stats")]
    let timer = stats::start(op);
    let made = make();
    #[cfg(feature = "bench-stats")]
    if made.is_some() {
        stats::stop(timer);
    }
    #[cfg(not(feature = "bench-stats"))]
    let _ = op;
    made
}

/// The register of its caller that a frame's result goes to, by its `extra`
/// ([`TO_REGISTER`]).
#[inline(always)]
fn to_register(extra: u32) -> usize {
    (extra & !TO_REGISTER) as usize
}

/// The function that `callm A, K, n` or `callm.l A, K, L` calls where its
/// receiver is a map that has one of this program under the name `K`: "a map
/// holding a function under that key is called as a plain function". Its index,
/// and the register from which on the call lies as a `call`'s does, the
/// function's value and then the arguments: the first above every register of
/// the caller, whose own carry no cell. The call is to be made then.
///
/// A `call`'s own registers have nothing above them that the caller still reads,
/// so its function's lie over them. A method's may: the runtime's own methods
/// have no registers, and the lowering puts their operands anywhere.
///
/// The site keeps the shape of the map and the field's place, as a `getfield`'s
/// does. (A site whose method is the runtime's keeps the shape alone, which is
/// no field's cell: [`fast_callm_l`].)
///
/// `None`, with nothing of the caller's changed, for any other: a receiver that
/// is no map, a name that is no function's there, one of another program or one
/// that does not verify, a wrong count of arguments, a typed entry, and where the
/// stack has no room for a call. (Whether the depth has any, whoever makes it asks.)
#[inline(always)]
fn method_of_a_map<T: Tier>(
    m: &mut Machine<'_, T>,
    program: &Rc<Program>,
    proto: &Proto,
    base: usize,
    d: &DecodedInstr,
) -> Option<(usize, usize)> {
    let pc = d.pc as usize;
    let list = match d.op {
        Op::CALLM_L => Some(proto.lists.get(d.c as usize)?.split_first()?),
        Op::CALLM => None,
        _ => return None,
    };
    let regs = m.stack.get(base..)?;
    let (receiver, takes) = match list {
        Some((receiver, args)) => (operand(regs, &proto.consts, *receiver)?, args.len()),
        None => (regs.get(d.a as usize)?, d.c as usize),
    };
    let Value::Map(map) = receiver else {
        return None;
    };
    let f = {
        let map = map.try_borrow().ok()?;
        let found = match shaped(&map, proto.sites.get(pc)?) {
            Some(i) => map.field(i)?,
            None => field_elsewhere(proto, pc, &map, d.b_u)?,
        };
        let Value::Func(f) = found else {
            return None;
        };
        Rc::clone(f)
    };
    let FnBody::Compiled(cf) = &f.body else {
        return None;
    };
    if !Rc::ptr_eq(&cf.program, program) {
        return None;
    }
    let func = cf.index();
    let target = match program.funcs.get(func) {
        Some(target) => target,
        None => first_call_of_a_method(program, func)?,
    };
    if takes != target.arity || target.native.get().entry() {
        return None;
    }
    let at = base.checked_add(proto.reg_count)?;
    let end = at.checked_add(1)?.checked_add(target.reg_count)?;
    if end > m.stack.len() {
        m.grow_to(end, Span::default()).ok()?;
    }
    // Whether or not the call is made then.
    m.reaches(at + 1 + takes);
    let (kept, above) = m.stack.split_at_mut_checked(at)?;
    let (own, params) = above.split_first_mut()?;
    let kept = kept.get(base..)?;
    match list {
        Some((_, args)) => {
            for (slot, from) in params.iter_mut().zip(args) {
                copy_into(slot, operand(kept, &proto.consts, *from)?);
            }
        }
        // They stay where they are as well, as beside a method of the runtime's.
        None => {
            let args = kept.get(d.a as usize + 1..)?.get(..takes)?;
            for (slot, from) in params.iter_mut().zip(args) {
                copy_into(slot, from);
            }
        }
    }
    overwrite(own, Value::Func(f));
    Some((func, at))
}

/// Function `func`, which a method's call is about to enter for the first time: loaded, and the
/// machine code that was offered with it, as [`Machine::call_here`] has them loaded.
///
/// The general path would do that as well. But it makes a method's call on a machine of its own,
/// which has no window of registers ([`Machine::window`]), and there everything runs that is called
/// from there: of a script whose last line is `app.run()` that's all of it.
///
/// `None` for a function that does not verify: the general path has the error.
#[cold]
#[inline(never)]
fn first_call_of_a_method(program: &Program, func: usize) -> Option<&Proto> {
    program.ready(func, Span::default()).ok()?;
    let _ = program.native();
    program.funcs.get(func)
}

/// The call of function `func` by the `callm` or the `callm.l` `d`, whose
/// function and arguments lie from register `at` on ([`method_of_a_map`], which
/// looked whether it can be made): its frame, as [`quick_call`] makes one.
#[inline(never)]
fn quick_method<'p, T: Tier>(
    m: &mut Machine<'_, T>,
    program: &'p Rc<Program>,
    (func, at): (usize, usize),
    d: &DecodedInstr,
) -> Option<&'p Proto> {
    let target = program.funcs.get(func)?;
    let (_, up) = compiled_parts(m.stack.get(at)?, program)?;
    let first = at.checked_add(1)?;
    let rest = m
        .stack
        .get_mut(first.checked_add(target.arity)?..first.checked_add(target.reg_count)?)?;
    let caller = m.frames.last_mut()?;
    if !m.interp.try_enter_call() {
        return None;
    }
    // The call is made from here on: nothing below fails.
    for slot in rest {
        overwrite(slot, Value::Null);
    }
    let up = match up {
        None => NO_UPVALUES,
        Some(f) => {
            m.closures.push(f);
            (m.closures.len() - 1) as u32
        }
    };
    caller.pc = d.pc as usize + d.width as usize;
    caller.site = d.pc;
    let (tries, burns) = (m.tries.len(), m.burns.len());
    let to = TO_REGISTER | d.a;
    m.frames.push(Frame::new(func, first, to, up, tries, burns));
    #[cfg(test)]
    QUICK_METHODS.with(|n| n.set(n.get() + 1));
    Some(target)
}

/// `closure A, B` between two runs of the fast loop, from a frame whose
/// registers carry no cell: the function value made, and put in `R(A)`.
/// `None`, with nothing changed, for a module that does not verify: the
/// general path has its errors.
///
/// Out of line for [`quick_callf`]'s reason.
#[inline(never)]
fn quick_closure<T: Tier>(
    m: &mut Machine<'_, T>,
    program: &Rc<Program>,
    proto: &Proto,
    base: usize,
    d: &DecodedInstr,
) -> Option<()> {
    let child = *proto.children.get(d.b_u as usize)?;
    let of = program.heads.get(child)?;
    let at = base.checked_add(d.a as usize)?;
    if at >= m.stack.len() || !m.can_capture(base, &of.upvalues) {
        return None;
    }
    let f = m.closure(program, child, of, base);
    overwrite(m.stack.get_mut(at)?, f);
    #[cfg(test)]
    QUICK_CLOSURES.with(|n| n.set(n.get() + 1));
    Some(())
}

/// `try.enter` and `try.leave` between two runs of the fast loop: a loop with a
/// `try` in it went the general way twice a turn, though mostly nothing is raised.
/// `None`, with nothing changed, for a `try.leave` with more to do than to close the
/// try: it goes into a `finally` or stands at the end of one, or a burn was opened inside
/// and not closed.
///
/// Of a function that is quiet there is nothing to do. The loop goes on over a `try`
/// by itself ([`Word::leave_out_tries`]) and comes here for one of two words, which
/// nothing writes, where the steps behind one would pass the budget, and at the end of a
/// `finally` that an error waits in, which has more to do.
fn quick_try<T: Tier>(m: &mut Machine<'_, T>, proto: &Proto, d: &DecodedInstr) -> Option<()> {
    if let Some(quiet) = &proto.quiet {
        return (!quiet.ends_a_finally(d.pc)).then_some(());
    }
    if d.op == Op::TRY_ENTER {
        m.open_try(d);
        return Some(());
    }
    let open = match m.frame_tries() {
        0 => return None,
        _ => m.tries.last()?,
    };
    let has_a_finally = proto.handlers.get(open.handler)?.finally_pc != RESERVED_U32;
    let goes_on_there = d.a == 0 && (has_a_finally || open.stage == Stage::Finally);
    if goes_on_there || m.frame_burns() != open.burns {
        return None;
    }
    m.tries.pop();
    Some(())
}

/// `ret A` between two runs of the fast loop, from a frame whose
/// registers carry no cell: what [`Machine::ret_here`] does when the
/// frame has no burn to close and returns to a frame of this loop whose
/// registers carry no cell either (the result is written to a register,
/// never to a cell). The caller's frame is on top then, with its call's
/// result row written; the caller's function is returned.
///
/// `None`, with nothing changed, for any other return: the run's first
/// frame (it returns out of the VM), an open burn, a caller with cells.
/// A return to the frame a body's `run` waits on (the last of the
/// `floor` frames that are not this loop's) is made here too; the loop
/// then stops, since that frame is the body's to go on in.
#[inline(always)]
fn quick_ret<'p, T: Tier>(
    m: &mut Machine<'_, T>,
    program: &'p Rc<Program>,
    floor: usize,
    d: &DecodedInstr,
) -> Option<&'p Proto> {
    let below = m.frames.len().checked_sub(2)?;
    // The frame returned to is this loop's, or the one a body's `run`
    // waits on (the last of the frames that are not): never one below
    // that.
    if below.saturating_add(1) < floor {
        return None;
    }
    let f = *m.frames.last()?;
    if m.burns.len() > f.burns as usize {
        return None;
    }
    let caller = program.funcs.get(m.frames.get(below)?.func as usize)?;
    if !caller.plain {
        return None;
    }
    // The call's result row, `R(A..=A+C)` of the caller: `R(A)` is the
    // register just below the frame that ends, but where the frame says which
    // it is.
    let row = f.base.checked_sub(1)?;
    let (kept, ended) = m.stack.split_at_mut_checked(f.base)?;
    let (mut to, mut nulls) = (row, 0);
    if f.extra & TO_REGISTER != 0 {
        overwrite(kept.get_mut(row)?, Value::Null);
        to = m.frames.get(below)?.base + to_register(f.extra);
    } else if f.extra != 0 {
        // What a builtin is given is not a register's.
        if f.extra & again::TO_WALK != 0 {
            return None;
        }
        nulls = f.extra as usize;
        ended.get(..nulls)?;
    }
    let result = kept.get_mut(to)?;
    // The frame ends here, and no register of it is read again before a
    // write: the value is moved out, not copied.
    let v = std::mem::replace(ended.get_mut(d.a as usize)?, Value::Null);
    // The return is made from here on: nothing below fails.
    m.frames.pop();
    if m.tries.len() > f.tries as usize {
        m.tries.truncate(f.tries as usize);
    }
    if f.up != NO_UPVALUES {
        m.closures.truncate(f.up as usize);
    }
    let held = f.nest.saturating_add(f.held_nest);
    if held != 0 {
        m.interp.loop_depth = m.interp.loop_depth.saturating_sub(held);
    }
    m.interp.leave_calls(f.held_calls);
    *result = v;
    for slot in ended.iter_mut().take(nulls) {
        overwrite(slot, Value::Null);
    }
    #[cfg(test)]
    QUICK_RETURNS.with(|n| n.set(n.get() + 1));
    Some(caller)
}

/// One of the VM's machines, by name: what the tests are told a run
/// started on.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ran {
    Plain,
    Bodied,
    Late,
    LatePlain,
}

#[cfg(test)]
impl Ran {
    /// The machine `T` is.
    fn on<T: Tier>() -> Ran {
        match (T::LATE, T::BODIED) {
            (false, false) => Ran::Plain,
            (false, true) => Ran::Bodied,
            (true, true) => Ran::Late,
            (true, false) => Ran::LatePlain,
        }
    }
}

#[cfg(test)]
thread_local! {
    /// The machine this thread's last run started on as its own: said
    /// where the machine is made ([`run_frame_on`]),
    /// and not where it is chosen. A builtin's callback says nothing.
    /// `None` again when a run starts ([`run_function`]): a run that
    /// ended before it had a machine leaves no other run's answer.
    pub(crate) static OWN_MACHINE: std::cell::Cell<Option<Ran>> =
        const { std::cell::Cell::new(None) };
    /// How many calls this thread's builtins made on a machine of theirs
    /// ([`Again`]).
    pub(crate) static AGAIN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// How often a `steps` of this thread's machines was one the countdown
    /// did not hold ([`Machine::steps_at_the_stop`]).
    pub(crate) static AT_THE_STOP: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// For how many registers of a machine of this thread there is memory in which they can
    /// stay where they are ([`Machine::moves_in`]).
    pub(crate) static ROOM_FOR: std::cell::Cell<usize> =
        const { std::cell::Cell::new(usize::MAX) };
    /// How often a machine of this thread handed its frames to the one that
    /// is in a build of native code that came ([`go_over`]).
    pub(crate) static WENT_OVER: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// How often the driver of this thread's machines had a body in hand that was of an
    /// earlier build than the program had by then ([`BodyFlow::Another`]).
    pub(crate) static FOUND_AGAIN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Items of a list the first tier of this thread's fast loops gave a
    /// `for` ([`fast`]'s `iternext`): a test that compares such a loop
    /// with the general path's reads it to know which of the two ran.
    pub(crate) static LIST_ITEMS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// The loops that walked a list itself, and no copy of it ([`walks`]).
    pub(crate) static WALKED_ITSELF: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Items that this thread's fast loops pushed to a list without a call of the
    /// builtin (the second tier's `callm`).
    pub(crate) static PUSHES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Writes of a captured variable this thread's fast loops made
    /// ([`fast_setup`]): the general path makes them as well, and leaves
    /// the same.
    pub(crate) static CAPTURED_WRITES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Two-word instructions this thread's machines ran beside the fast
    /// loop's window ([`Machine::run_wide`]): the general path runs them as
    /// well, and gives the same.
    pub(crate) static BESIDE_THE_WINDOW: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Calls this thread's machines made between two runs of the fast
    /// loop ([`quick_call`]).
    pub(crate) static QUICK_CALLS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Calls by index this thread's machines made between two runs of
    /// the fast loop ([`quick_callf`]).
    pub(crate) static QUICK_CALLFS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Returns this thread's machines made between two runs of the fast
    /// loop ([`quick_ret`]).
    pub(crate) static QUICK_RETURNS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Function values this thread's machines made between two runs of the
    /// fast loop ([`quick_closure`]).
    pub(crate) static QUICK_CLOSURES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Every `try` of a function loaded from here on is recorded, as if none were
    /// quiet ([`Proto::quiet`]).
    pub(crate) static EVERY_TRY_KEPT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// How many errors the catches of this thread's functions took: of quiet ones,
    /// by where each was raised, and of the others, by a record.
    pub(crate) static CAUGHT: std::cell::Cell<[u64; 2]> = const { std::cell::Cell::new([0; 2]) };
    /// How many errors came into a `finally` of a quiet one, and waited there.
    pub(crate) static WAITED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// How often this thread's machines opened or closed a `try` between two
    /// runs of the fast loop ([`quick_try`]).
    pub(crate) static QUICK_TRIES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Every call, return and `closure` is left to the general path, as all
    /// were before the fast loop had its own.
    pub(crate) static QUICK_OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// A function whose registers carry cells is left to the general path
    /// whole, as every one was before the fast loop stopped at the
    /// instructions that name them ([`Word::LEFT`]).
    pub(crate) static CELLS_GENERAL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// How often the fast path ran something of a function whose registers
    /// carry cells and that has a body: between two of its resume points,
    /// and in the body's `run`. A test that compares such runs with the
    /// general path's reads it to know that the two were two.
    pub(crate) static CELLS_BESIDE: std::cell::Cell<[u64; 2]> =
        const { std::cell::Cell::new([0; 2]) };
    /// How many turns the driver's own loop took ([`Machine::run_frame_code`]).
    pub(crate) static DRIVEN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// How many methods of maps were called with a frame ([`quick_method`]).
    pub(crate) static QUICK_METHODS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// How many machines this thread started ([`Machine::start`]).
    pub(crate) static MACHINES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// How often the fast loop was started on registers read with a check
    /// ([`fast_run_checked`]).
    pub(crate) static CHECKED_RUNS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Count one more in [`CELLS_BESIDE`], when `proto`'s registers carry cells.
#[cfg(test)]
fn beside(proto: &Proto, way: usize) {
    if !proto.plain {
        CELLS_BESIDE.with(|c| {
            let mut n = c.get();
            n[way] += 1;
            c.set(n);
        });
    }
}

/// The callee as a compiled function of this program, when it is one.
fn compiled<'v>(
    callee: &'v Value,
    program: &Rc<Program>,
) -> Option<(&'v Rc<Function>, &'v CompiledFn)> {
    match callee {
        Value::Func(f) => match &f.body {
            FnBody::Compiled(cf) if Rc::ptr_eq(&cf.program, program) => Some((f, cf)),
            _ => None,
        },
        _ => None,
    }
}

fn konst(proto: &Proto, i: u32, span: Span) -> Result<Value, Fault> {
    proto
        .consts
        .get(i as usize)
        .cloned()
        .ok_or_else(|| broken("a constant past the pool", span).into())
}

/// The jump rule of `docs/BYTECODE.md`: `target = pc + 1 + offset`, `pc`
/// the first-word pc.
fn jump(pc: usize, offset: i32, span: Span) -> Result<usize, Fault> {
    let target = (pc as i64) + 1 + i64::from(offset);
    usize::try_from(target).map_err(|_| broken("a jump before the first instruction", span).into())
}

/// The operator of an arithmetic or comparing opcode. In line wherever it
/// is asked: as a call it cost `strbuild` four instructions a turn, once
/// the driver around it had grown.
#[inline(always)]
fn op_of(op: Op) -> BinOp {
    match op {
        Op::ADD | Op::ADDK => BinOp::Add,
        Op::SUB | Op::SUBK => BinOp::Sub,
        Op::MUL | Op::MULK => BinOp::Mul,
        Op::DIV | Op::DIVK => BinOp::Div,
        Op::MOD | Op::MODK => BinOp::Rem,
        Op::EQ | Op::EQK => BinOp::Eq,
        Op::LT | Op::LTK => BinOp::Lt,
        _ => BinOp::Le,
    }
}

/// A binary operator exactly as the tree-walker evaluates one: the fast
/// path for two ints or two floats, then the general [`binary`].
#[inline]
fn operate(op: BinOp, l: Value, r: Value, span: Span) -> Result<Value, Fault> {
    match fast_binary(op, &l, &r) {
        Some(v) => Ok(v),
        None => binary(op, l, r, span).map_err(Into::into),
    }
}

/// How many registers from a frame's base the fast loop takes as one
/// [`Window`]: a one-word instruction names registers below 256 (each
/// number a byte) and `forloop` reaches `R(A+3)`, so every register such
/// an instruction names is in it, and the remainder by this power of two
/// is the register number itself, which the compiler sees is in range.
const REG_WINDOW: usize = 512;

/// The registers of the running frame from its base, when the stack holds
/// [`REG_WINDOW`] of them there.
type Window = [Value; REG_WINDOW];

/// One instruction as the fast loop reads it: the instruction's own
/// word, as the file has it: its opcode in the low byte, then `A`, `B` and
/// `C`. A decoded instruction is thirty-two bytes of fields widened for
/// the verifier and the general path; the loop needs a byte of each, so it
/// reads the word and widens what an arm uses. One number and not four
/// fields, so that it is read from memory once: with a field for the
/// opcode the compiler read that byte first and then the word again.
///
/// The opcode is [`Op::WIDE`] where the loop reads no instruction: both
/// words of a `WIDE` pair (its operands do not fit a byte; the loop is
/// handed the decoded instruction), and, in a body's table, a resume
/// point. `WIDE` is a prefix, never an instruction a frame runs, so the
/// loop has an arm for it that leaves, and it costs the loop no test of
/// its own.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
#[repr(transparent)]
struct Word(u32);

impl Word {
    /// No instruction for the fast loop here.
    const NONE: Word = Word::new(Op::WIDE, 0, 0, 0);

    /// An instruction the fast loop leaves to the general path whatever
    /// its registers hold: every `call`, `callf`, `ret` and `tailcall`,
    /// two-word ones included, whose operands the loop never looks at, and
    /// one that names a register with a cell ([`Word::table`]). One word
    /// for them all, with the op of one of them, stops the loop at no test
    /// of its own, and a caller asks whether it would stop with one compare
    /// ([`Lines::stop`]). [`Word::NONE`] would not do: the loop reads the
    /// decoded instruction there and runs it.
    const LEFT: Word = Word::new(Op::TAILCALL, 0, 0, 0);

    const fn new(op: Op, a: u8, b: u8, c: u8) -> Word {
        Word(u32::from_le_bytes([op as u8, a, b, c]))
    }

    /// Whether this is an instruction of `op`.
    #[inline(always)]
    fn is(self, op: Op) -> bool {
        Operands::op(self) == op as u8
    }

    /// Its opcode, for what counts instructions by theirs.
    #[cfg(any(test, feature = "bench-stats"))]
    fn opcode(self) -> Op {
        Op::from_byte(Operands::op(self)).unwrap_or(Op::WIDE)
    }

    /// The word of a decoded instruction: [`Word::LEFT`] for what
    /// switches frames, none for any other of two words. A `nop` has no
    /// operand here whatever its word holds: in these words a `nop` with
    /// a count is the loop's own ([`Word::paired`]), and never one a
    /// module wrote.
    fn of(d: &DecodedInstr) -> Word {
        if matches!(d.op, Op::CALL | Op::CALLF | Op::RET | Op::TAILCALL) {
            return Word::LEFT;
        }
        if d.wide {
            return Word::NONE;
        }
        if d.op == Op::NOP {
            return Word::new(Op::NOP, 0, 0, 0);
        }
        // `Bx` lies where `B` and `C` do: its low byte, then its high.
        let (b, c) = match d.fmt {
            Fmt::ABC => (d.b_u as u8, d.c as u8),
            Fmt::ABx | Fmt::AsBx => (d.b_u as u8, (d.b_u >> 8) as u8),
        };
        Word::new(d.op, d.a as u8, b, c)
    }

    /// Two `steps` counted in one ([`Word::paired`]), or one and a `try` in front of it
    /// ([`Word::leave_out_tries`]).
    fn is_pair(self) -> bool {
        self.is(Op::NOP) && Operands::pair(self) != 0
    }

    /// The words of a decoded function, one a pc.
    ///
    /// `celled` is the registers the function gives a cell. The loop
    /// reads and writes the stack alone, so an instruction that names
    /// one of them is none of the loop's: its word is [`Word::LEFT`],
    /// where the loop stops, and the general path runs it from its
    /// decoded form. Every other instruction of the function never meets
    /// a cell, and its word is the one it would have in any function.
    /// `lists` is the function's operand lists: a list form names the
    /// registers of its list as well.
    fn table(code: &[Option<DecodedInstr>], celled: &[u32], lists: &[Vec<Operand>]) -> Vec<Word> {
        let word = |d: &DecodedInstr| {
            let named = |r| celled.contains(&r);
            match !celled.is_empty() && cig_bytecode::names_register(d, lists, named) {
                true => Word::LEFT,
                false => Word::of(d),
            }
        };
        code.iter()
            .map(|d| d.as_ref().map_or(Word::NONE, word))
            .collect()
    }

    /// [`Word::table`] with two `steps` in a row counted in one: where
    /// a `steps` is followed by another of the same loop nesting, the
    /// first's place holds a `nop` with their nesting in `A` and the
    /// steps of both in `Bx`, which the fast loop counts and then goes
    /// on two words further. One instruction runs where there were
    /// two, and a `steps` that stands alone is the instruction it was.
    ///
    /// The second keeps its own word: a jump that lands on it counts
    /// what it counts. A pair whose steps would pass the run's budget
    /// is not run by the fast path at all, as a single `steps` is not:
    /// the general path runs the first from its decoded form, alone,
    /// and stops where the tree-walker does. Two `steps` that count
    /// nothing between them stay two (a count of none is a `nop`).
    fn paired(code: &[Option<DecodedInstr>], celled: &[u32], lists: &[Vec<Operand>]) -> Vec<Word> {
        let plain = Word::table(code, celled, lists);
        let mut words = plain.clone();
        for (pc, pair) in plain.windows(2).enumerate() {
            let [first, second] = pair else { continue };
            let nest = Operands::a(*first);
            if !first.is(Op::STEPS) || !second.is(Op::STEPS) || nest != Operands::a(*second) {
                continue;
            }
            let both = Operands::bx(*first) + Operands::bx(*second);
            let Ok(count @ 1..) = u16::try_from(both) else {
                continue;
            };
            let [b, c] = count.to_le_bytes();
            if let Some(word) = words.get_mut(pc) {
                *word = Word::new(Op::NOP, nest as u8, b, c);
            }
        }
        words
    }

    /// The two tables of a function whose tries need no record ([`Proto::quiet`]).
    /// Each `try.enter` and `try.leave` is a `nop` in `words`. In `paired` its word
    /// runs what stands behind it as well, where that is a `steps` or a jump, which it
    /// mostly is: so a `try` takes the fast loop no turn of its own.
    ///
    /// What stands behind keeps its own word, as the second of two `steps` does. Steps
    /// that would pass the budget are counted there, alone, as those of a pair are.
    /// (Nothing writes a `try.enter` of two words. The general path would run it, and
    /// do nothing.)
    ///
    /// The end of a `finally` that an error waits in stays what it is.
    ///
    /// Only here are they `nop`s. In the decoded code one of those says something of the
    /// instruction before it ([`said_after`], [`reads_to_store`]).
    fn leave_out_tries(words: &mut [Word], paired: &mut [Word], quiet: &Quiet) {
        const NOTHING: Word = Word::new(Op::NOP, 0, 0, 0);
        for pc in 0..words.len() {
            let behind = words.get(pc + 1).copied().unwrap_or(NOTHING);
            let (Some(word), Some(both)) = (words.get_mut(pc), paired.get_mut(pc)) else {
                continue;
            };
            let is_nothing = match word.is(Op::TRY_LEAVE) {
                true => !quiet.ends_a_finally(pc as u32),
                false => word.is(Op::TRY_ENTER),
            };
            if !is_nothing {
                continue;
            }
            *word = NOTHING;
            let [_, nest, b, c] = behind.0.to_le_bytes();
            let jumps = behind.is(Op::JMP) || behind.is(Op::LOOP);
            *both = match i16::from_le_bytes([b, c]).checked_add(1) {
                // One that counts nothing is an instruction of its own, as beside another.
                _ if behind.is(Op::STEPS) && [b, c] != [0, 0] => Word::new(Op::NOP, nest, b, c),
                // As far as from there, and the word between.
                Some(further) if jumps => {
                    let [b, c] = further.to_le_bytes();
                    Word::new(Op::JMP, 0, b, c)
                }
                _ => NOTHING,
            };
        }
    }

    /// This word without what it runs of the instruction behind it: `d`, which is at
    /// its place and of one word, by itself.
    fn alone(self, d: &DecodedInstr) -> Word {
        match d.op {
            // In a function that keeps records it is what it was.
            Op::TRY_ENTER | Op::TRY_LEAVE if !self.is(d.op) => Word::new(Op::NOP, 0, 0, 0),
            _ if self.is_pair() => Word::of(d),
            _ => self,
        }
    }
}

/// A function's instructions as a fast loop reads them: each one's
/// word, and beside it the decoded instruction, for what the word does
/// not hold.
#[derive(Clone, Copy)]
struct Lines<'a> {
    words: &'a [Word],
    code: &'a [Option<DecodedInstr>],
}

impl Lines<'_> {
    /// Whether the loop would stop at `pc` with nothing run: what
    /// switches frames and what names a register with a cell, each a
    /// [`Word::LEFT`].
    #[inline(always)]
    fn stop(self, pc: usize) -> bool {
        self.words.get(pc) == Some(&Word::LEFT)
    }
}

/// An instruction's operands as the fast path's arms read them, from
/// its word or from its decoded form: one source for both, so a
/// two-word instruction is run by the code a one-word one is.
trait Operands: Copy {
    /// The opcode's byte ([`byte`]).
    fn op(self) -> u8;
    /// `A`.
    fn a(self) -> u32;
    /// `B` of an `ABC` instruction.
    fn b(self) -> u32;
    /// `C` of an `ABC` instruction.
    fn c(self) -> u32;
    /// `Bx` of an `ABx` instruction.
    fn bx(self) -> u32;
    /// `sBx` of an `AsBx` instruction.
    fn sbx(self) -> i32;
    /// `C` as a signed jump.
    fn sc(self) -> i32;
    /// How many words the instruction is.
    fn width(self) -> usize;
    /// Of a `nop`: the steps of the pair of `steps` it stands for in
    /// the fast loop's own words ([`Word::paired`]), and none for a
    /// `nop` of the function.
    #[inline(always)]
    fn pair(self) -> u64 {
        0
    }
}

impl Operands for Word {
    #[inline(always)]
    fn op(self) -> u8 {
        self.0 as u8
    }
    #[inline(always)]
    fn a(self) -> u32 {
        (self.0 >> 8) & 0xff
    }
    #[inline(always)]
    fn b(self) -> u32 {
        (self.0 >> 16) & 0xff
    }
    #[inline(always)]
    fn c(self) -> u32 {
        self.0 >> 24
    }
    #[inline(always)]
    fn bx(self) -> u32 {
        self.0 >> 16
    }
    #[inline(always)]
    fn sbx(self) -> i32 {
        self.0 as i32 >> 16
    }
    #[inline(always)]
    fn sc(self) -> i32 {
        self.0 as i32 >> 24
    }
    #[inline(always)]
    fn width(self) -> usize {
        1
    }
    #[inline(always)]
    fn pair(self) -> u64 {
        u64::from(self.bx())
    }
}

impl Operands for &DecodedInstr {
    #[inline(always)]
    fn op(self) -> u8 {
        self.op as u8
    }
    #[inline(always)]
    fn a(self) -> u32 {
        self.a
    }
    #[inline(always)]
    fn b(self) -> u32 {
        self.b_u
    }
    #[inline(always)]
    fn c(self) -> u32 {
        self.c
    }
    #[inline(always)]
    fn bx(self) -> u32 {
        self.b_u
    }
    #[inline(always)]
    fn sbx(self) -> i32 {
        self.b_s
    }
    #[inline(always)]
    fn sc(self) -> i32 {
        self.c_s
    }
    #[inline(always)]
    fn width(self) -> usize {
        self.width as usize
    }
}

/// The registers of the running frame, `R(0)` on, as the fast loop reads
/// and writes them: a [`Window`], or the stack from the frame's base.
/// The verifier proved every register number of the function below its
/// register count, and the frame's registers are in the stack before it
/// runs; what is checked here is only what the form cannot show.
trait FrameRegs {
    /// Indexed with no check: runs one-word instructions only.
    const BYTE_INDEXED: bool;
    fn reg(&self, x: u32) -> Option<&Value>;
    fn reg_mut(&mut self, x: u32) -> Option<&mut Value>;
    /// `R(first..first+n)`.
    fn regs(&self, first: u32, n: usize) -> Option<&[Value]>;
    /// A loop's window `R(first..first+4)`, each register of it apart
    /// from the others: one can be read while another is written.
    fn loop_window(&mut self, first: u32) -> Option<&mut [Value; 4]>;
    /// `R(dst)` to write and `R(src)` to read, two registers: `None`
    /// when they are one, or when either is not there.
    fn pair(&mut self, dst: u32, src: u32) -> Option<(&mut Value, &Value)>;
}

impl FrameRegs for Window {
    const BYTE_INDEXED: bool = true;
    #[inline(always)]
    fn reg(&self, x: u32) -> Option<&Value> {
        debug_assert!((x as usize) < REG_WINDOW);
        self.get(x as usize % REG_WINDOW)
    }
    #[inline(always)]
    fn reg_mut(&mut self, x: u32) -> Option<&mut Value> {
        debug_assert!((x as usize) < REG_WINDOW);
        self.get_mut(x as usize % REG_WINDOW)
    }
    #[inline(always)]
    fn regs(&self, first: u32, n: usize) -> Option<&[Value]> {
        let first = first as usize;
        self.get(first..first.saturating_add(n))
    }
    #[inline(always)]
    fn loop_window(&mut self, first: u32) -> Option<&mut [Value; 4]> {
        self.get_mut(first as usize..)?.first_chunk_mut()
    }
    #[inline(always)]
    fn pair(&mut self, dst: u32, src: u32) -> Option<(&mut Value, &Value)> {
        debug_assert!((dst as usize) < REG_WINDOW && (src as usize) < REG_WINDOW);
        two_of(self, dst as usize % REG_WINDOW, src as usize % REG_WINDOW)
    }
}

impl FrameRegs for [Value] {
    const BYTE_INDEXED: bool = false;
    #[inline(always)]
    fn reg(&self, x: u32) -> Option<&Value> {
        self.get(x as usize)
    }
    #[inline(always)]
    fn reg_mut(&mut self, x: u32) -> Option<&mut Value> {
        self.get_mut(x as usize)
    }
    #[inline(always)]
    fn regs(&self, first: u32, n: usize) -> Option<&[Value]> {
        let first = first as usize;
        self.get(first..first.saturating_add(n))
    }
    #[inline(always)]
    fn loop_window(&mut self, first: u32) -> Option<&mut [Value; 4]> {
        self.get_mut(first as usize..)?.first_chunk_mut()
    }
    #[inline(always)]
    fn pair(&mut self, dst: u32, src: u32) -> Option<(&mut Value, &Value)> {
        two_of(self, dst as usize, src as usize)
    }
}

/// `regs[dst]` to write and `regs[src]` to read: the registers parted
/// at the higher of the two, so each lies in a part of its own. `None`
/// when the two are one register, or when either is past the end.
#[inline(always)]
fn two_of(regs: &mut [Value], dst: usize, src: usize) -> Option<(&mut Value, &Value)> {
    if dst < src {
        let (low, high) = regs.split_at_mut_checked(src)?;
        Some((low.get_mut(dst)?, high.first()?))
    } else if src < dst {
        let (low, high) = regs.split_at_mut_checked(dst)?;
        Some((high.first_mut()?, low.get(src)?))
    } else {
        None
    }
}

/// Where the fast loop of a function with a body stops beside the
/// instructions it does not run: asked of the pc each instruction it
/// ran goes on to.
trait StopAt {
    fn stops(&self, pc: usize) -> bool;
}

/// Nowhere: the table the loop reads says where it stops (it has no
/// instruction at a resume point of the function's body).
struct Nowhere;

impl StopAt for Nowhere {
    #[inline(always)]
    fn stops(&self, _: usize) -> bool {
        false
    }
}

/// Where the pc leaves a range of instructions, by its end or back past
/// its start: what a body's `run` runs.
struct Outside {
    from: usize,
    to: usize,
}

impl StopAt for Outside {
    #[inline(always)]
    fn stops(&self, pc: usize) -> bool {
        pc < self.from || pc >= self.to
    }
}

/// Where a run of the fast loop left the function's code. Two machine
/// words, whichever it is: a result inside a result is written to memory
/// and read back, once for each call and each return a script makes.
enum Left {
    /// At this pc: an instruction the fast path does not run here (the
    /// general path runs it from the start), or no instruction at all.
    Here(usize),
    /// At a two-word instruction, on registers indexed with no check.
    Wide(usize),
    /// A builtin raised. The frame's pc is the call's then, which is where
    /// the error is offered to the tries, as on the general path.
    Raised(Fault),
}

/// What one instruction of a fast loop came to.
enum Step {
    /// It ran: the next pc.
    Next(usize),
    /// As [`Left::Here`], at this instruction.
    Here,
    /// As [`Left::Wide`], at this instruction.
    Wide,
    /// As [`Left::Raised`].
    Raised(Fault),
}

/// What a frame's closure captured (none when it captured nothing), found
/// through the frame once for a run of the fast loop: a call, a return and
/// a tail call all leave it, so the frame is the same one until it does.
#[inline(always)]
fn captured<'m>(closures: &'m [Rc<Function>], frame: &Frame) -> &'m [Capture] {
    if frame.up == NO_UPVALUES {
        &[]
    } else {
        captured_by(closures, frame.up)
    }
}

/// [`captured`] of a frame whose closure captured something. Out of line:
/// it lay in the middle of every way into the loop, and a call of a
/// function that captured nothing jumped over it.
#[cold]
#[inline(never)]
fn captured_by(closures: &[Rc<Function>], up: u32) -> &[Capture] {
    closures.get(up as usize).map_or(&[], |f| captures_of(f))
}

/// Called on a path that is not taken, so that the compiler lays the path
/// out of the way of the ones that are.
#[cold]
#[inline(never)]
fn never() {}

/// The fast loop over `regs` from `pc`, until an instruction it does not
/// run here.
#[inline(always)]
fn fast_run<R: FrameRegs + ?Sized>(
    regs: &mut R,
    interp: &mut Interp,
    frame: &mut Frame,
    proto: &Proto,
    mut pc: usize,
    captures: &[Capture],
) -> Left {
    let lines = proto.paired_lines();
    loop {
        match fast_at(regs, interp, frame, proto, lines, pc, captures) {
            Step::Next(next) => pc = next,
            Step::Here => return Left::Here(pc),
            Step::Wide => return Left::Wide(pc),
            Step::Raised(e) => {
                frame.pc = pc;
                return Left::Raised(e);
            }
        }
    }
}

/// [`fast_run`] for a function with a body: the instruction at `pc` is
/// read from `first` and every one after it from `later`, and the loop
/// stops as well where `stops` says, before the first instruction after
/// the one at `pc` that it names. A second copy of the loop, so the one
/// a function without a body runs on is the code it was before there
/// were bodies.
#[allow(clippy::too_many_arguments)]
#[inline(always)]
fn fast_run_to<R: FrameRegs + ?Sized, S: StopAt>(
    regs: &mut R,
    interp: &mut Interp,
    frame: &mut Frame,
    proto: &Proto,
    first: Lines<'_>,
    later: Lines<'_>,
    mut pc: usize,
    captures: &[Capture],
    stops: &S,
) -> Left {
    let mut lines = first;
    loop {
        let step = fast_at(regs, interp, frame, proto, lines, pc, captures);
        lines = later;
        match step {
            Step::Next(next) => {
                pc = next;
                if stops.stops(pc) {
                    return Left::Here(pc);
                }
            }
            Step::Here => return Left::Here(pc),
            Step::Wide => return Left::Wide(pc),
            Step::Raised(e) => {
                frame.pc = pc;
                return Left::Raised(e);
            }
        }
    }
}

/// [`fast_run`] on registers read with a check: the loop of a run whose
/// registers are at the ceiling of their memory, so that no window of them
/// could be made, and of a machine that was made for one call
/// ([`Machine::window`]). Out of line, as [`fast_wide`] is, and for its reason.
#[cold]
#[inline(never)]
fn fast_run_checked(
    regs: &mut [Value],
    interp: &mut Interp,
    frame: &mut Frame,
    proto: &Proto,
    pc: usize,
    captures: &[Capture],
) -> Left {
    #[cfg(test)]
    CHECKED_RUNS.with(|n| n.set(n.get() + 1));
    fast_run(regs, interp, frame, proto, pc, captures)
}

/// [`fast_run_to`] on registers read with a check, as
/// [`fast_run_checked`] is [`fast_run`].
#[allow(clippy::too_many_arguments)]
#[cold]
#[inline(never)]
fn fast_run_to_checked<S: StopAt>(
    regs: &mut [Value],
    interp: &mut Interp,
    frame: &mut Frame,
    proto: &Proto,
    first: Lines<'_>,
    later: Lines<'_>,
    pc: usize,
    captures: &[Capture],
    stops: &S,
) -> Left {
    #[cfg(test)]
    CHECKED_RUNS.with(|n| n.set(n.get() + 1));
    fast_run_to(
        regs, interp, frame, proto, first, later, pc, captures, stops,
    )
}

/// `m[k] = v` in the first tier, where `k` is a text: what was there. A key that is there keeps its
/// place, as `insert` has it, and a new one is the text that the script holds, shared. `None`, with
/// nothing changed, for a map that is open.
///
/// (By itself, and called from the loop. The second tier had it, and the way there and through that
/// tier's own dispatch was as long as this is.)
#[inline(never)]
fn set_by_a_key(map: &Map, key: &Text, v: &Value) -> Option<Option<Value>> {
    Some(map.plain_mut()?.set(key, v.copy()))
}

/// A two-word instruction beside the fast loop, on registers read with a
/// check ([`Left::Wide`]).
///
/// Out of line: it is every instruction there is once more, and inlined
/// beside the loop it was allocated the processor's registers together
/// with it. What the loop holds from one instruction to the next (where
/// the frame's registers are, first of all) then lay on the stack, and
/// was read from there at every operand.
#[inline(never)]
fn fast_wide(
    regs: &mut [Value],
    interp: &mut Interp,
    frame: &mut Frame,
    proto: &Proto,
    d: &DecodedInstr,
    captures: &[Capture],
) -> Option<Result<usize, Fault>> {
    fast_one(regs, interp, frame, proto, d, captures)
}

/// One instruction on the fast path: the first tier here, the second
/// ([`fast_call`]) for what the first does not run. `None` when neither
/// ran it, having changed nothing.
#[inline(always)]
fn fast_one<R: FrameRegs + ?Sized>(
    regs: &mut R,
    interp: &mut Interp,
    frame: &mut Frame,
    proto: &Proto,
    d: &DecodedInstr,
    captures: &[Capture],
) -> Option<Result<usize, Fault>> {
    match fast(regs, interp, frame, proto, d.pc as usize, d, captures) {
        Some(First::Next(next)) => Some(Ok(next)),
        Some(First::Leave | First::NoWord) => None,
        None => fast_call(regs, interp, proto, d),
    }
}

/// One instruction of a fast loop, at `pc` of `lines`: read from its
/// word where it has one, and from its decoded form where it is two
/// words long and the registers are read with a check.
#[allow(clippy::too_many_arguments)]
#[inline(always)]
fn fast_at<R: FrameRegs + ?Sized>(
    regs: &mut R,
    interp: &mut Interp,
    frame: &mut Frame,
    proto: &Proto,
    lines: Lines<'_>,
    pc: usize,
    captures: &[Capture],
) -> Step {
    let Some(w) = lines.words.get(pc) else {
        return Step::Here;
    };
    #[cfg(feature = "bench-stats")]
    let timer = (!w.is(Op::WIDE)).then(|| stats::start(w.opcode()));
    let done = match fast(regs, interp, frame, proto, pc, *w, captures) {
        Some(First::Next(next)) => {
            #[cfg(feature = "bench-stats")]
            if let Some(timer) = timer {
                stats::stop(timer);
            }
            return Step::Next(next);
        }
        // What switches frames is the machine's loop's.
        Some(First::Leave) => return Step::Here,
        Some(First::NoWord) => match lines.code.get(pc) {
            Some(Some(_)) if R::BYTE_INDEXED => return Step::Wide,
            Some(Some(d)) => {
                #[cfg(feature = "bench-stats")]
                let timer = stats::start(d.op);
                let done = fast_one(regs, interp, frame, proto, d, captures);
                #[cfg(feature = "bench-stats")]
                if done.is_some() {
                    stats::stop(timer);
                }
                done
            }
            // A resume point of the function's body.
            _ => return Step::Here,
        },
        None => {
            let done = second_tier(regs, interp, proto, pc, Operands::op(*w));
            // An instruction left to the general path is counted there,
            // once.
            #[cfg(feature = "bench-stats")]
            if let (Some(timer), true) = (timer, done.is_some()) {
                stats::stop(timer);
            }
            done
        }
    };
    match done {
        Some(Ok(next)) => Step::Next(next),
        Some(Err(e)) => Step::Raised(e),
        None => Step::Here,
    }
}

/// What the first tier says of an instruction it does not hand on.
enum First {
    /// It ran, and this is the next pc.
    Next(usize),
    /// It switches frames, or names a register with a cell: the loop ends.
    Leave,
    /// There is no instruction of one word here ([`Word::NONE`]).
    NoWord,
}

/// The opcodes the fast path matches on, as the bytes they are: a word's
/// is matched as it was read, with no step between that makes an [`Op`]
/// of it.
mod byte {
    use super::Op;
    macro_rules! bytes {
        ($($op:ident)*) => { $(pub(super) const $op: u8 = Op::$op as u8;)* };
    }
    bytes! {
        NOP MOV LOADK LOADNULL LOADBOOL LOADINT
        ADD SUB MUL DIV MOD ADDK SUBK MULK DIVK MODK
        EQ LT LE EQK LTK LEK NOT EQJ NEJ LTJ LEJ
        JMP LOOP TEST TESTN STEPS FORLOOP ITERNEXT
        GETUP CELLGET SETUP CELLSET GETINDEX GETFIELD SETFIELD SETINDEX
        CALL CALLF RET TAILCALL WIDE
        CALLB CALLM INTERP NEWLIST NEWMAP APPENDLIST INSERTMAP
        CALLB_L CALLM_L INTERP_L LISTOF MAPOF ITERPREP
    }
}

/// The common cases of the hot instructions in a frame whose registers
/// carry no cell: the next pc when `d` ran here, `None` when it did not
/// and changed nothing, so the second tier or the general path runs it from
/// the start and raises its error, if any, with the tree-walker's code and
/// position.
#[allow(clippy::too_many_arguments)]
#[inline(always)]
fn fast<R: FrameRegs + ?Sized, I: Operands>(
    regs: &mut R,
    interp: &mut Interp,
    frame: &mut Frame,
    proto: &Proto,
    pc: usize,
    d: I,
    captures: &[Capture],
) -> Option<First> {
    let after = pc + d.width();
    let next = || Some(First::Next(after));
    let jump = |offset| Some(First::Next(loop_jump(pc, offset)));
    let v = match d.op() {
        byte::NOP => {
            // A `nop` of the function, or in the fast loop's own words
            // a pair of `steps` counted in one, two words long.
            let n = d.pair();
            if n == 0 {
                return next();
            }
            // The countdown: one compare, one branch, one subtraction.
            // The count is derived from `base - left`, so advancing by
            // `n` is `left -= n`. A count past the stop (`left < n`)
            // takes the general path; so does the no-budget case once
            // in 2^64 steps, where `tick` resets `left`.
            if interp.left < n {
                return None;
            }
            interp.left -= n;
            nest_frame(&mut interp.loop_depth, frame, d.a());
            return Some(First::Next(pc + 2));
        }
        byte::MOV => {
            match regs.pair(d.a(), d.b()) {
                Some((slot, value)) => copy_into(slot, value),
                // A register moved to itself is as it was; one that is
                // not there is the general path's to refuse.
                None if d.a() == d.b() => {
                    regs.reg(d.a())?;
                }
                None => return None,
            }
            return next();
        }
        byte::LOADK => proto.consts.get(d.bx() as usize)?.copy(),
        byte::LOADNULL => {
            put(regs, d.a(), Value::Null)?;
            return next();
        }
        byte::LOADBOOL => {
            put_bool(regs, d.a(), d.b() != 0)?;
            return next();
        }
        byte::LOADINT => {
            put_num(regs, d.a(), Num::Int(i64::from(d.sbx())))?;
            return next();
        }
        // Each operator where its opcode is matched, as `op_arith` does
        // in Lua: two ints, two floats, or an int and a float (which
        // `binary` computes as two floats), and `None` for the rest
        // (overflow, a zero divisor, a NaN in an ordering, any other
        // type), which the general path runs with `binary`.
        byte::ADD => {
            let n = num_add(regs.reg(d.b())?, regs.reg(d.c())?)?;
            put_num(regs, d.a(), n)?;
            return next();
        }
        byte::SUB => {
            let n = num_sub(regs.reg(d.b())?, regs.reg(d.c())?)?;
            put_num(regs, d.a(), n)?;
            return next();
        }
        byte::MUL => {
            let n = num_mul(regs.reg(d.b())?, regs.reg(d.c())?)?;
            put_num(regs, d.a(), n)?;
            return next();
        }
        byte::DIV => {
            let n = num_div(regs.reg(d.b())?, regs.reg(d.c())?)?;
            put_num(regs, d.a(), n)?;
            return next();
        }
        byte::MOD => {
            let n = num_mod(regs.reg(d.b())?, regs.reg(d.c())?)?;
            put_num(regs, d.a(), n)?;
            return next();
        }
        byte::EQ => {
            let t = cmp_eq(regs.reg(d.b())?, regs.reg(d.c())?);
            put_bool(regs, d.a(), t)?;
            return next();
        }
        byte::LT => {
            let t = cmp_lt(regs.reg(d.b())?, regs.reg(d.c())?)?;
            put_bool(regs, d.a(), t)?;
            return next();
        }
        byte::LE => {
            let t = cmp_le(regs.reg(d.b())?, regs.reg(d.c())?)?;
            put_bool(regs, d.a(), t)?;
            return next();
        }
        byte::ADDK => {
            let n = num_add(regs.reg(d.b())?, proto.consts.get(d.c() as usize)?)?;
            put_num(regs, d.a(), n)?;
            return next();
        }
        byte::SUBK => {
            let n = num_sub(regs.reg(d.b())?, proto.consts.get(d.c() as usize)?)?;
            put_num(regs, d.a(), n)?;
            return next();
        }
        byte::MULK => {
            let n = num_mul(regs.reg(d.b())?, proto.consts.get(d.c() as usize)?)?;
            put_num(regs, d.a(), n)?;
            return next();
        }
        byte::DIVK => {
            let n = num_div(regs.reg(d.b())?, proto.consts.get(d.c() as usize)?)?;
            put_num(regs, d.a(), n)?;
            return next();
        }
        byte::MODK => {
            let n = num_mod(regs.reg(d.b())?, proto.consts.get(d.c() as usize)?)?;
            put_num(regs, d.a(), n)?;
            return next();
        }
        byte::EQK => {
            let t = cmp_eq(regs.reg(d.b())?, proto.consts.get(d.c() as usize)?);
            put_bool(regs, d.a(), t)?;
            return next();
        }
        byte::LTK => {
            let t = cmp_lt(regs.reg(d.b())?, proto.consts.get(d.c() as usize)?)?;
            put_bool(regs, d.a(), t)?;
            return next();
        }
        byte::LEK => {
            let t = cmp_le(regs.reg(d.b())?, proto.consts.get(d.c() as usize)?)?;
            put_bool(regs, d.a(), t)?;
            return next();
        }
        byte::NOT => {
            let t = !is_true(regs.reg(d.b())?);
            put_bool(regs, d.a(), t)?;
            return next();
        }
        // An arm each, as the arithmetic has: one arm for the four asked
        // the opcode again behind its operands.
        byte::EQJ => {
            let t = cmp_eq(regs.reg(d.a())?, regs.reg(d.b())?);
            return if t { jump(d.sc()) } else { next() };
        }
        byte::NEJ => {
            let t = cmp_eq(regs.reg(d.a())?, regs.reg(d.b())?);
            return if t { next() } else { jump(d.sc()) };
        }
        byte::LTJ => {
            let t = cmp_lt(regs.reg(d.a())?, regs.reg(d.b())?)?;
            return if t { jump(d.sc()) } else { next() };
        }
        byte::LEJ => {
            let t = cmp_le(regs.reg(d.a())?, regs.reg(d.b())?)?;
            return if t { jump(d.sc()) } else { next() };
        }
        byte::JMP | byte::LOOP => return jump(d.sbx()),
        byte::TEST => {
            let t = is_true(regs.reg(d.a())?);
            return if t { jump(d.sbx()) } else { next() };
        }
        byte::TESTN => {
            let t = is_true(regs.reg(d.a())?);
            return if t { next() } else { jump(d.sbx()) };
        }
        byte::STEPS => {
            let n = u64::from(d.bx());
            if interp.left < n {
                return None;
            }
            interp.left -= n;
            nest_frame(&mut interp.loop_depth, frame, d.a());
            return next();
        }
        byte::FORLOOP => {
            let (Value::Int(cur), Value::Int(limit), Value::Int(step)) =
                (regs.reg(d.a())?, regs.reg(d.a() + 1)?, regs.reg(d.a() + 2)?)
            else {
                return None;
            };
            let (cur, limit, step) = (*cur, *limit, *step);
            regs.reg(d.a() + 3)?;
            let more = cur
                .checked_add(step)
                .filter(|n| if step > 0 { *n < limit } else { *n > limit });
            return match more {
                Some(n) => {
                    overwrite(regs.reg_mut(d.a())?, Value::Int(n));
                    overwrite(regs.reg_mut(d.a() + 3)?, Value::Int(n));
                    jump(d.sbx())
                }
                None => next(),
            };
        }
        byte::GETUP | byte::CELLGET => captures.get(d.b() as usize)?.read()?,
        byte::SETUP | byte::CELLSET => {
            fast_setup(captures, d.a(), regs.reg(d.b())?)?;
            return next();
        }
        byte::GETINDEX => {
            let obj = regs.reg(d.b())?;
            let idx = regs.reg(d.c())?;
            let v = match (obj, idx) {
                (Value::List(list), Value::Int(i)) => {
                    let at = usize::try_from(*i).ok()?;
                    list.item(at)?
                }
                (Value::Map(map), Value::Str(key)) => map.try_borrow().ok()?.get(key)?.copy(),
                _ => return None,
            };
            overwrite(regs.reg_mut(d.a())?, v);
            return Some(First::Next(past_nops(proto, pc + d.width(), 1)));
        }
        byte::GETFIELD => {
            let Value::Map(map) = regs.reg(d.b())? else {
                return None;
            };
            let map = map.try_borrow().ok()?;
            let site = proto.sites.get(pc)?;
            let v = match shaped(&map, site) {
                // A map of the site's shape is a row.
                Some(i) => map.field(i)?.copy(),
                None => field_elsewhere(proto, pc, &map, d.c())?.copy(),
            };
            v
        }
        byte::SETFIELD => {
            let Value::Map(map) = regs.reg(d.a())? else {
                return None;
            };
            let v = regs.reg(d.c())?;
            let mut map = map.plain_mut()?;
            let site = proto.sites.get(pc)?;
            let old = match shaped(&map, site) {
                Some(i) => std::mem::replace(map.field_mut(i)?, v.copy()),
                None => match write_elsewhere(proto, pc, &mut map, d.b(), v)? {
                    Written::Over(old) => old,
                    Written::AtTheEnd => return next(),
                },
            };
            drop(map);
            release(old);
            return next();
        }
        byte::SETINDEX => {
            let (list, i) = match (regs.reg(d.a())?, regs.reg(d.b())?) {
                (Value::List(list), Value::Int(i)) => (list, i),
                (Value::Map(map), Value::Str(key)) => {
                    if let Some(old) = set_by_a_key(map, key, regs.reg(d.c())?)? {
                        release(old);
                    }
                    return Some(First::Next(past_nops(proto, pc + d.width(), 2)));
                }
                _ => return None,
            };
            let at = usize::try_from(*i).ok()?;
            let v = regs.reg(d.c())?;
            let Some(mut list) = list.plain_mut() else {
                // Numbers that lie as such, or somebody has it open.
                if !list.put_item(at, v) {
                    return None;
                }
                return Some(First::Next(past_nops(proto, pc + d.width(), 2)));
            };
            let slot = list.get_mut(at)?;
            let old = std::mem::replace(slot, v.copy());
            drop(list);
            release(old);
            return Some(First::Next(past_nops(proto, pc + d.width(), 2)));
        }
        // `for x in xs`: the next item of the list `iterprep` left, copied
        // into the loop's variable where the item lies. A window that
        // holds anything else is the second tier's, which leaves it to
        // the general path.
        byte::ITERNEXT => {
            let [_, list, at, slot] = regs.loop_window(d.a())?;
            let (Value::List(list), Value::Int(at)) = (&*list, at) else {
                return None;
            };
            // An index below zero has no item, as on the general path.
            let i = usize::try_from(*at).unwrap_or(usize::MAX);
            if let Some(items) = list.plain() {
                let Some(item) = items.get(i) else {
                    return jump(d.sbx());
                };
                copy_into(slot, item);
            } else {
                // Numbers that lie as such. No more of them is the end, unless somebody changes the
                // list just now.
                let Some(item) = list.item(i) else {
                    list.can_be_read().then_some(())?;
                    return jump(d.sbx());
                };
                overwrite(slot, item);
            }
            // The index is below the list's length: one more is no overflow.
            *at = at.wrapping_add(1);
            #[cfg(test)]
            LIST_ITEMS.with(|n| n.set(n.get() + 1));
            return next();
        }
        byte::CALL | byte::CALLF | byte::RET | byte::TAILCALL => return Some(First::Leave),
        byte::WIDE => return Some(First::NoWord),
        // Every other byte there is, each by itself: so the match is whole,
        // and nothing asks whether an opcode is past its last arm before
        // the jump to its own. (A range here would be asked about first.)
        #[rustfmt::skip]
        0x06 | 0x07 | 0x08 | 0x09 | 0x0a | 0x0b | 0x0c | 0x0d | 0x0e | 0x0f
        | 0x15 | 0x16 | 0x1c | 0x1d | 0x1e | 0x1f
        | 0x2b | 0x2c | 0x2d | 0x2e | 0x2f
        | 0x32 | 0x33 | 0x36 | 0x39 | 0x3a | 0x3b | 0x3c | 0x3d | 0x3e | 0x3f
        | 0x40 | 0x41 | 0x46 | 0x47 | 0x48 | 0x49 | 0x4a | 0x4b | 0x4c | 0x4d | 0x4e | 0x4f
        | 0x51 | 0x52 | 0x56 | 0x57 | 0x58 | 0x59 | 0x5a | 0x5b | 0x5c | 0x5d | 0x5e | 0x5f
        | 0x60 | 0x63 | 0x66 | 0x67 | 0x68 | 0x69 | 0x6a | 0x6b | 0x6c | 0x6d | 0x6e | 0x6f
        | 0x70 | 0x71 | 0x72 | 0x73 | 0x74 | 0x75 | 0x76 | 0x77 | 0x78 | 0x79 | 0x7a | 0x7b | 0x7c | 0x7d | 0x7e | 0x7f
        | 0x80 | 0x81 | 0x82 | 0x83 | 0x84 | 0x85 | 0x86 | 0x87 | 0x88 | 0x89 | 0x8a | 0x8b | 0x8c | 0x8d | 0x8e | 0x8f
        | 0x90 | 0x91 | 0x92 | 0x93 | 0x94 | 0x95 | 0x96 | 0x97 | 0x98 | 0x99 | 0x9a | 0x9b | 0x9c | 0x9d | 0x9e | 0x9f
        | 0xa1 | 0xa2 | 0xa3 | 0xa4 | 0xa5 | 0xa6 | 0xa7 | 0xa8 | 0xa9 | 0xaa | 0xab | 0xac | 0xad | 0xae | 0xaf
        | 0xb0 | 0xb1 | 0xb2 | 0xb3 | 0xb4 | 0xb5 | 0xb6 | 0xb7 | 0xb8 | 0xb9 | 0xba | 0xbb | 0xbc | 0xbd | 0xbe | 0xbf
        | 0xc0 | 0xc1 | 0xc2 | 0xc3 | 0xc4 | 0xc5 | 0xc6 | 0xc7 | 0xc8 | 0xc9 | 0xca | 0xcb | 0xcc | 0xcd | 0xce | 0xcf
        | 0xd0 | 0xd1 | 0xd2 | 0xd3 | 0xd4 | 0xd5 | 0xd6 | 0xd7 | 0xd8 | 0xd9 | 0xda | 0xdb | 0xdc | 0xdd | 0xde | 0xdf
        | 0xe0 | 0xe1 | 0xe2 | 0xe3 | 0xe4 | 0xe5 | 0xe6 | 0xe7 | 0xe8 | 0xe9 | 0xea | 0xeb | 0xec | 0xed | 0xee | 0xef
        | 0xf1 | 0xf2 | 0xf3 | 0xf4 | 0xf5 | 0xf6 | 0xf7 | 0xf8 | 0xf9 | 0xfa | 0xfb | 0xfc | 0xfd | 0xfe | 0xff => return None,
    };
    overwrite(regs.reg_mut(d.a())?, v);
    next()
}

/// `setup` and `cellset` in the fast loop: the captured variable `up` holds
/// `v`. Never part of [`fast`]: what that function's other arms cost depends
/// on what it holds.
#[inline(never)]
fn fast_setup(captures: &[Capture], up: u32, v: &Value) -> Option<()> {
    captures.get(up as usize)?.write(v)?;
    #[cfg(test)]
    CAPTURED_WRITES.with(|n| n.set(n.get() + 1));
    Some(())
}

/// The fast loop's second tier, for a frame whose registers carry no
/// cell: `iterprep` on a list and `iternext`, the calls of builtins
/// that cannot call back into the VM (`callb`, and `callm` on a site
/// whose cache holds the receiver's type), `interp`, string `+`, `neg`,
/// an index from the end of a list or into a string, and the list and map
/// builders and stores. `None` when `d` is not one of them or not its
/// common case, having changed nothing, so the general path runs it from
/// the start; a
/// builtin's error comes back as the general path raises it. A builtin
/// that cannot call back runs no script code, so it neither reads nor
/// moves the step count or the loop depth.
#[inline(never)]
fn fast_call<R: FrameRegs + ?Sized>(
    regs: &mut R,
    interp: &mut Interp,
    proto: &Proto,
    d: &DecodedInstr,
) -> Option<Result<usize, Fault>> {
    run_second_tier(regs, interp, proto, d)
}

/// [`fast_call`] on the instruction at `pc`, for the fast loop. Marked
/// cold, which says nothing of how often a script calls a builtin: it says
/// that an arm of the first tier seldom gives up, so that the compiler lays
/// each out in one piece, with the way here to the side. With no word on
/// it the arms were laid out as chains of jumps, and a processor takes one
/// jump a cycle.
///
/// The two that make a list or a map go on from here at once, by the byte `op` that the
/// loop has at hand, before this has a frame: the way by the tables leads through two of
/// them, and each saves every register. (Asked for in the loop itself they cost it a jump
/// at the end of every instruction, or its registers.)
#[cold]
#[inline(never)]
fn second_tier<R: FrameRegs + ?Sized>(
    regs: &mut R,
    interp: &mut Interp,
    proto: &Proto,
    pc: usize,
    op: u8,
) -> Option<Result<usize, Fault>> {
    match op {
        byte::LISTOF => return fast_listof(regs, interp, proto, pc),
        byte::MAPOF => return fast_mapof(regs, interp, proto, pc),
        _ => {}
    }
    match proto.code.get(pc) {
        Some(Some(d)) => run_second_tier(regs, interp, proto, d),
        _ => None,
    }
}

/// What [`fast_call`] and [`second_tier`] do.
#[inline(always)]
fn run_second_tier<R: FrameRegs + ?Sized>(
    regs: &mut R,
    interp: &mut Interp,
    proto: &Proto,
    d: &DecodedInstr,
) -> Option<Result<usize, Fault>> {
    let pc = d.pc as usize;
    let next = pc + d.width as usize;
    match d.op {
        // What starts a loop, once a loop: `iterprep` over a list, a map
        // or a string, and `forprep`. In this tier and not the first,
        // whose dispatch every instruction passes through: counted, two
        // more cases there cost `mandel` and `loop` 4% of their machine
        // instructions. Their work is out of line so this function's own
        // frame stays what it was. A loop's next item is the first
        // tier's, and nothing here for what it leaves.
        Op::ITERPREP => fast_iterprep(regs, d.a, proto.hints.get(pc)?.get(), next).map(Ok),
        Op::FORPREP => fast_forprep(regs, d.a, fast_jump(pc, d.b_s)?, next).map(Ok),
        Op::CALLB => {
            let b = *crate::stdlib::builtin_catalogue().get(d.b_u as usize)?;
            if b.calls_back {
                return None;
            }
            // `R(A)`, where the result goes, then the arguments.
            let args = regs.regs(d.a, (d.c as usize).saturating_add(1))?.get(1..)?;
            let span = span_of(proto, pc);
            match interp.call_builtin(b, args, span) {
                Ok(v) => {
                    put_result(regs, d.a, v);
                    Some(Ok(next))
                }
                Err(e) => Some(Err(e.into())),
            }
        }
        Op::CALLM => {
            let argv = regs.regs(d.a, (d.c as usize).saturating_add(1))?;
            let recv = argv.first()?;
            let slot = proto.hints.get(pc)?.get();
            // One item pushed to a list, which is what most methods that a script calls
            // in a loop do. Its result is the list, and that lies in `R(A)`.
            if slot == crate::stdlib::LIST_PUSH {
                if let [Value::List(list), item] = argv {
                    list.push_item(item.copy()).ok()?;
                    #[cfg(test)]
                    PUSHES.with(|n| n.set(n.get() + 1));
                    return Some(Ok(next));
                }
            }
            let b = crate::stdlib::method_at(recv, slot)?;
            if b.calls_back || !b.arity_ok(argv.len()) {
                return None;
            }
            if let Value::Map(map) = recv {
                // A function the map holds under the name is called
                // instead: the general path's case. A map's shape says
                // which keys it has, so the site keeps the shape of the
                // last map it found with no key of the method's name, and
                // a map of that shape is not looked through again
                // ([`fast_callm_l`] keeps the same).
                let map = map.try_borrow().ok()?;
                let site = proto.sites.get(pc)?;
                let shape = map.shape();
                if shape == shape::NONE || site.get() != u64::from(shape) {
                    let Value::Str(name) = proto.consts.get(d.b_u as usize)? else {
                        return None;
                    };
                    match map.under_a_methods_name(name) {
                        Some(Value::Func(_) | Value::Builtin(_)) => return None,
                        Some(_) => {}
                        None if shape != shape::NONE => site.set(u64::from(shape)),
                        None => {}
                    }
                }
            }
            let span = span_of(proto, pc);
            match b.run(interp, argv, span) {
                Ok(v) => {
                    put_result(regs, d.a, v);
                    Some(Ok(next))
                }
                Err(e) => Some(Err(e.or_at(span).into())),
            }
        }
        Op::INTERP => {
            let made = interpolate(regs, d)?;
            put_result(regs, d.a, made);
            Some(Ok(next))
        }
        // String `+`, and two lists.
        Op::ADD | Op::ADDK => fast_add(regs, proto, d),
        // `-x`; the least integer is the general path's, which raises.
        Op::NEG => {
            let made = match regs.reg(d.b_u)? {
                Value::Int(n) => Value::Int(n.checked_neg()?),
                Value::Float(x) => Value::float(-x.get()),
                _ => return None,
            };
            put_result(regs, d.a, made);
            Some(Ok(next))
        }
        // What the first tier's `getindex` leaves: an index from the end
        // of a list, and one into a string. Past either end is the general
        // path's, which raises, and so is a string whose character is read
        // to be stored again.
        Op::GETINDEX => {
            let Value::Int(i) = regs.reg(d.c)? else {
                return None;
            };
            let made = match regs.reg(d.b_u)? {
                Value::List(list) => list.item(normalize_index(*i, list.len())?)?,
                Value::Str(s) if !reads_to_store(proto, next) => char_at(s, *i)?,
                _ => return None,
            };
            put_result(regs, d.a, made);
            Some(Ok(past_nops(proto, next, 1)))
        }
        Op::NEWLIST => {
            put_result(regs, d.a, Value::empty_list(d.b_u as usize));
            Some(Ok(next))
        }
        Op::NEWMAP => {
            let made = Value::record(Entries::of_literal(d.b_u as usize));
            put_result(regs, d.a, made);
            Some(Ok(next))
        }
        Op::APPENDLIST => {
            let v = regs.reg(d.b_u)?;
            let Value::List(list) = regs.reg(d.a)? else {
                return None;
            };
            list.append_item(v.copy()).ok()?;
            Some(Ok(next))
        }
        Op::INSERTMAP => {
            let Value::Str(key) = regs.reg(d.b_u)? else {
                return None;
            };
            let v = regs.reg(d.c)?;
            let Value::Map(map) = regs.reg(d.a)? else {
                return None;
            };
            let mut map = map.plain_mut()?;
            let old = if literal_key(proto, d, key) {
                // A literal's key: the site keeps the shape the map had
                // and the one this key made of it, and the next map of
                // that shape (the literal's next map) takes the second
                // without asking the tree. A map of the first shape
                // holds its keys and no other, so the key is new to it.
                let site = proto.sites.get(pc)?;
                let (found, from) = (site.get(), map.shape());
                if from != shape::NONE && (found >> 32) as u32 == from {
                    map.add_known(key, v.copy(), found as u32);
                    None
                } else {
                    let len = map.len();
                    let old = map.add_field(key, v.copy());
                    if from != shape::NONE && map.shape() != shape::NONE && map.len() > len {
                        site.set(u64::from(from) << 32 | u64::from(map.shape()));
                    }
                    old
                }
            } else {
                insert_other(proto, d, &mut map, key, v.copy())
            };
            drop(map);
            drop(old);
            Some(Ok(next))
        }
        Op::SETINDEX => {
            let v = regs.reg(d.c)?;
            let old = match (regs.reg(d.a)?, regs.reg(d.b_u)?) {
                // From the end of a list: the first tier has the rest, and all that goes
                // under a text ([`set_by_a_key`]).
                (Value::List(list), Value::Int(i)) => {
                    let at = normalize_index(*i, list.len())?;
                    if list.put_item(at, v) {
                        None
                    } else {
                        Some(std::mem::replace(list.plain_mut()?.get_mut(at)?, v.copy()))
                    }
                }
                _ => return None,
            };
            drop(old);
            Some(Ok(past_nops(proto, next, 2)))
        }
        // The list forms, and what the first tier's `getfield` leaves
        // (nothing to read, which is null where the script asked with
        // `?.`), in functions of their own behind one that is marked cold
        // ([`far_tier`]): this function's frame, and what the compiler
        // makes of the arms above, stay what they were.
        Op::CALLB_L | Op::CALLM_L | Op::INTERP_L | Op::LISTOF | Op::MAPOF | Op::GETFIELD => {
            far_tier(regs, interp, proto, d)
        }
        _ => None,
    }
}

/// One operand of a list, where it lies: a register of the frame or a
/// constant of the function's pool. `None` for one that is not there,
/// which the verifier has refused.
///
/// A register is read with a check whatever the registers are: a list
/// names a register by sixteen bits, in a one-word instruction too, and
/// the fast loop's window holds the first [`REG_WINDOW`].
#[inline(always)]
fn operand<'v, R: FrameRegs + ?Sized>(
    regs: &'v R,
    consts: &'v [Value],
    o: Operand,
) -> Option<&'v Value> {
    match o {
        Operand::Reg(r) => regs.regs(u32::from(r), 1)?.first(),
        Operand::Const(k) => consts.get(usize::from(k)),
    }
}

/// How many operands a builtin is handed in an array of the caller's
/// frame on the general path: a receiver and three arguments. More go
/// into a vector.
const SIDE_BY_SIDE: usize = 4;

/// On the general path: `call` with every operand of `list`, in its
/// order, side by side as a builtin takes its arguments. One operand is
/// handed over where it
/// lies. Two to [`SIDE_BY_SIDE`] are copied, each with its count taken,
/// into an array of this frame; more into a vector. `None`, with nothing
/// called, when an operand is not there.
///
/// The array's copies are given up one by one where they stand
/// ([`give_up`]), each by its own kind, and the array is then forgotten:
/// dropped as an array it is a call of the value's drop for every slot,
/// used or not. `call` stands once here, so it is part of this code and
/// not a function of its own; what it returns is the caller's to keep
/// small (a builtin's own result, an error of a hundred bytes and more,
/// is not to be moved through here).
#[inline(always)]
fn side_by_side<R: FrameRegs + ?Sized, T>(
    regs: &R,
    consts: &[Value],
    list: &[Operand],
    call: impl FnOnce(&[Value]) -> T,
) -> Option<T> {
    let n = list.len();
    let mut few = [Value::Null, Value::Null, Value::Null, Value::Null];
    let many: Vec<Value>;
    let copied = n > 1 && n <= SIDE_BY_SIDE;
    let args: &[Value] = if let [one] = list {
        std::slice::from_ref(operand(regs, consts, *one)?)
    } else if copied {
        for (slot, o) in few.iter_mut().zip(list) {
            copy_into(slot, operand(regs, consts, *o)?);
        }
        few.get(..n)?
    } else {
        many = many_side_by_side(regs, consts, list)?;
        &many
    };
    let out = call(args);
    if copied {
        for slot in few.iter_mut().take(n) {
            give_up(slot);
        }
    }
    std::mem::forget(few);
    Some(out)
}

/// Every operand of `list` copied into a vector, in its order: what
/// [`side_by_side`] hands a builtin past [`SIDE_BY_SIDE`], and what the
/// second tier hands one for any list of two or more.
#[inline(never)]
fn many_side_by_side<R: FrameRegs + ?Sized>(
    regs: &R,
    consts: &[Value],
    list: &[Operand],
) -> Option<Vec<Value>> {
    let mut many = Vec::with_capacity(list.len());
    for o in list {
        many.push(operand(regs, consts, *o)?.copy());
    }
    Some(many)
}

/// Drop the value in `slot` and leave null there, each kind by its own
/// drop: nothing for what owns nothing, a count taken down for the rest.
#[inline(always)]
fn give_up(slot: &mut Value) {
    match std::mem::replace(slot, Value::Null) {
        Value::Null | Value::Bool(_) | Value::Int(_) | Value::Float(_) => {}
        Value::Str(s) => drop(s),
        Value::List(l) => drop(l),
        Value::Map(m) => drop(m),
        other => drop(other),
    }
}

/// The second tier's way to the list forms and to a field read that found
/// nothing: which of the six, and on to its function, which takes what
/// this one was given, as it was given (those that call nothing take the
/// interpreter too, unused), so that going on is a jump.
///
/// Marked cold, which it is not. A compiler weighs every way out of
/// [`fast_call`]'s `match` alike unless told otherwise, and five more
/// ways made each of the others count for less: the string `+` arm's
/// call to build its string was then no longer made part of the arm in
/// the copy of `fast_call` the fast loop's window runs (8 instructions
/// more for every `a + b` of two strings, counted). A way that leads
/// only to a cold call is weighed as next to nothing, so the arms that
/// were there are weighed as they were.
#[cold]
#[inline(never)]
fn far_tier<R: FrameRegs + ?Sized>(
    regs: &mut R,
    interp: &mut Interp,
    proto: &Proto,
    d: &DecodedInstr,
) -> Option<Result<usize, Fault>> {
    match d.op {
        Op::CALLB_L => fast_callb_l(regs, interp, proto, d),
        Op::CALLM_L => fast_callm_l(regs, interp, proto, d),
        Op::INTERP_L => fast_interp_l(regs, interp, proto, d),
        Op::LISTOF => fast_listof(regs, interp, proto, d.pc as usize),
        Op::MAPOF => fast_mapof(regs, interp, proto, d.pc as usize),
        Op::GETFIELD => fast_no_field(regs, interp, proto, d),
        _ => None,
    }
}

/// `interp A, B, C`'s string, of the parts side by side in a window. A function
/// of its own, as [`fast_add`] is.
#[inline(never)]
fn interpolate<R: FrameRegs + ?Sized>(regs: &R, d: &DecodedInstr) -> Option<Value> {
    let parts = regs.regs(d.b_u, (d.c as usize).saturating_add(1))?;
    text_of(parts.iter().map(Some))
}

/// `R(A) = R(B) + R(C)` for two strings in the fast loop's second tier, or for one
/// and a constant: the operator's own result, made in one block. `t = t + x` makes
/// `t`'s text longer where it lies, if nobody else holds that ([`Text::push`]). Two
/// lists are [`fast_join`]'s.
///
/// A function of its own, so that the instructions beside it don't save the
/// registers it needs.
#[inline(never)]
fn fast_add<R: FrameRegs + ?Sized>(
    regs: &mut R,
    proto: &Proto,
    d: &DecodedInstr,
) -> Option<Result<usize, Fault>> {
    let next = d.pc as usize + d.width as usize;
    if d.a == d.b_u {
        let both = match d.op {
            Op::ADD => regs.pair(d.a, d.c),
            _ => regs.reg_mut(d.a).zip(proto.consts.get(d.c as usize)),
        };
        if let Some((Value::Str(text), Value::Str(more))) = both {
            if Text::push_text(text, more) {
                return Some(Ok(next));
            }
            if text.len() >= LONG_TEXT && goes_back(proto, next, d.a) {
                return None;
            }
        }
    }
    let right = match d.op {
        Op::ADD => regs.reg(d.c)?,
        _ => proto.consts.get(d.c as usize)?,
    };
    let (Value::Str(l), Value::Str(r)) = (regs.reg(d.b_u)?, right) else {
        return fast_join(regs, proto, d);
    };
    // The general way says why not.
    if !crate::value::has_room(l.len() as u128 + r.len() as u128) {
        return None;
    }
    let made = Value::Str(Text::joined(l, r));
    put_result(regs, d.a, made);
    Some(Ok(next))
}

/// `R(A) = R(B) + R(C)` for two lists in the fast loop's second tier:
/// a new list of the left one's items and then the right one's, as
/// `binary` makes it, in a buffer of exactly their number. Where the left
/// one is A's own and nobody else holds it, it takes the others in
/// ([`takes_items`]). `None`, with nothing written, for any other pair, and
/// for a list that is being changed at this moment.
///
/// Marked cold, which it is not, so that the way to it is behind that of two
/// strings ([`fast_add`]).
#[cold]
#[inline(never)]
fn fast_join<R: FrameRegs + ?Sized>(
    regs: &mut R,
    proto: &Proto,
    d: &DecodedInstr,
) -> Option<Result<usize, Fault>> {
    let next = d.pc as usize + d.width as usize;
    if d.a == d.b_u && d.op == Op::ADD {
        if let Some((Value::List(list), Value::List(more))) = regs.pair(d.a, d.c) {
            if takes_items(list, more) {
                return Some(Ok(next));
            }
            let is_long = list.len() >= LONG_LIST;
            if List::strong_count(list) == 2 && is_long && goes_back(proto, next, d.a) {
                return None;
            }
        }
    }
    let right = match d.op {
        Op::ADD => regs.reg(d.c)?,
        _ => proto.consts.get(d.c as usize)?,
    };
    let (Value::List(l), Value::List(r)) = (regs.reg(d.b_u)?, right) else {
        return None;
    };
    if !l.can_be_read() || !r.can_be_read() {
        return None;
    }
    // The general way says why not.
    if !crate::value::has_room_for(l.len().saturating_add(r.len())) {
        return None;
    }
    let made = Value::List(l.joined(r));
    put_result(regs, d.a, made);
    Some(Ok(next))
}

/// `callb.l A, B, L` in the fast loop's second tier: a builtin that
/// cannot call back, on its operands where they lie. The builtin is
/// called as [`Interp::call_builtin`] calls it, without that function
/// between: a count of arguments it does not take, and a call while a
/// pass records, are left whole to the general path, which goes through
/// it.
#[inline(never)]
fn fast_callb_l<R: FrameRegs + ?Sized>(
    regs: &mut R,
    interp: &mut Interp,
    proto: &Proto,
    d: &DecodedInstr,
) -> Option<Result<usize, Fault>> {
    let pc = d.pc as usize;
    let b = *crate::stdlib::builtin_catalogue().get(d.b_u as usize)?;
    let list: &[Operand] = proto.lists.get(d.c as usize)?;
    if b.calls_back || !b.arity_ok(list.len()) || interp.recording() {
        return None;
    }
    let span = span_of(proto, pc);
    // One operand is handed over where it lies: what the lowering
    // writes. More are copied side by side.
    let many;
    let args = match list {
        [one] => std::slice::from_ref(operand(&*regs, &proto.consts, *one)?),
        _ => {
            many = many_side_by_side(&*regs, &proto.consts, list)?;
            &many[..]
        }
    };
    match b.run(interp, args, span) {
        Ok(v) => {
            put_result(regs, d.a, v);
            Some(Ok(pc + d.width as usize))
        }
        Err(e) => Some(Err(e.or_at(span).into())),
    }
}

/// `callm.l A, K, L` in the fast loop's second tier, by `callm`'s rules:
/// the site's method fits the receiver's type, cannot call back and takes
/// this many arguments, and a map holds no function under its name.
///
/// That last is asked of a map on every call. A map's shape says which
/// keys it has, so the site keeps the shape of the last map it found
/// with no key of the method's name, and a map of that shape is not
/// looked through again: no map of it has one.
#[inline(never)]
fn fast_callm_l<R: FrameRegs + ?Sized>(
    regs: &mut R,
    interp: &mut Interp,
    proto: &Proto,
    d: &DecodedInstr,
) -> Option<Result<usize, Fault>> {
    let pc = d.pc as usize;
    let list: &[Operand] = proto.lists.get(d.c as usize)?;
    let recv = operand(&*regs, &proto.consts, *list.first()?)?;
    let b = crate::stdlib::method_at(recv, proto.hints.get(pc)?.get())?;
    if b.calls_back || !b.arity_ok(list.len()) {
        return None;
    }
    if let Value::Map(map) = recv {
        let map = map.try_borrow().ok()?;
        let site = proto.sites.get(pc)?;
        let shape = map.shape();
        if shape == shape::NONE || site.get() != u64::from(shape) {
            let Value::Str(name) = proto.consts.get(d.b_u as usize)? else {
                return None;
            };
            match map.under_a_methods_name(name) {
                // The function is called instead: the general path's
                // case.
                Some(Value::Func(_) | Value::Builtin(_)) => return None,
                Some(_) => {}
                None if shape != shape::NONE => site.set(u64::from(shape)),
                None => {}
            }
        }
    }
    let span = span_of(proto, pc);
    // The receiver alone is handed over where it lies: what the
    // lowering writes. With arguments, all are copied side by side.
    let many;
    let args = match list {
        [_] => std::slice::from_ref(recv),
        _ => {
            many = many_side_by_side(&*regs, &proto.consts, list)?;
            &many[..]
        }
    };
    match b.run(interp, args, span) {
        Ok(v) => {
            put_result(regs, d.a, v);
            Some(Ok(pc + d.width as usize))
        }
        Err(e) => Some(Err(e.or_at(span).into())),
    }
}

/// `interp.l A, L` in the fast loop's second tier.
#[inline(never)]
fn fast_interp_l<R: FrameRegs + ?Sized>(
    regs: &mut R,
    _: &mut Interp,
    proto: &Proto,
    d: &DecodedInstr,
) -> Option<Result<usize, Fault>> {
    let list = proto.lists.get(d.b_u as usize)?;
    let next = d.pc as usize + d.width as usize;
    // `t = "${t}..."` makes `t`'s text longer where it lies, if nobody else holds that.
    if is_its_own(d, list) {
        if takes_in(regs, &proto.consts, d.a, list.get(1..)?)? {
            return Some(Ok(next));
        }
        let is_long = matches!(regs.reg(d.a), Some(Value::Str(text)) if text.len() >= LONG_TEXT);
        if is_long && goes_back(proto, next, d.a) {
            return None;
        }
    }
    let made = interpolate_list(regs, &proto.consts, list)?;
    put_result(regs, d.a, made);
    Some(Ok(next))
}

/// Whether `place` has this very text.
fn is_this(place: &Value, text: &Text) -> bool {
    matches!(place, Value::Str(is) if Text::ptr_eq(is, text))
}

/// What a text or a list is made longer by ([`Machine::grows_where_it_goes`]).
enum More<'a> {
    One(&'a Value),
    Parts(&'a [Operand]),
}

/// Whether the parts of the `interp.l` `d` begin with the register that it writes, and it's
/// none of the others.
fn is_its_own(d: &DecodedInstr, parts: &[Operand]) -> bool {
    let is_own = |o: &Operand| matches!(o, Operand::Reg(r) if u32::from(*r) == d.a);
    parts
        .split_first()
        .is_some_and(|(first, rest)| is_own(first) && !rest.iter().any(is_own))
}

/// From so many bytes on, a text that grows is looked for where it goes
/// ([`Machine::grows_where_it_goes`]). A shorter one is copied in less time.
const LONG_TEXT: usize = 2048;
/// The same for a list, in items.
const LONG_LIST: usize = 32;

/// Whether the instruction at `next` puts `R(a)` where it may have come from.
#[inline]
fn goes_back(proto: &Proto, next: usize, a: u32) -> bool {
    matches!(proto.code.get(next), Some(Some(d)) if puts_away(d, a))
}

/// Whether the instruction `d` puts `R(a)` into a field, an item or a variable.
#[inline]
fn puts_away(d: &DecodedInstr, a: u32) -> bool {
    match d.op {
        Op::SETFIELD => d.c == a && d.a != a,
        Op::SETINDEX => d.c == a && d.a != a && d.b_u != a,
        Op::SETUP | Op::CELLSET => d.b_u == a,
        Op::MOV => d.b_u == a && d.a != a,
        _ => false,
    }
}

/// Whether the text in `R(a)` was made longer by `rest`, none of which is that register
/// ([`Text::push`]). Nothing is changed where it wasn't.
#[inline]
fn takes_in<R: FrameRegs + ?Sized>(
    regs: &mut R,
    consts: &[Value],
    a: u32,
    rest: &[Operand],
) -> Option<bool> {
    let place = regs.reg_mut(a)?;
    if !matches!(place, Value::Str(text) if Text::holders(text) == 1) {
        return Some(false);
    }
    // Taken out, so that the others can be read meanwhile.
    let mut taken = std::mem::replace(place, Value::Null);
    let parts = rest.iter().map(|o| operand(regs, consts, *o));
    let grown = match &mut taken {
        Value::Str(text) => crate::value::grows(text, parts),
        _ => false,
    };
    *regs.reg_mut(a)? = taken;
    Some(grown)
}

/// `listof A, L` at `pc`, in the fast loop's second tier.
#[inline(never)]
fn fast_listof<R: FrameRegs + ?Sized>(
    regs: &mut R,
    _: &mut Interp,
    proto: &Proto,
    pc: usize,
) -> Option<Result<usize, Fault>> {
    let d = proto.code.get(pc)?.as_ref()?;
    let list = proto.lists.get(d.b_u as usize)?;
    let made = list_of(regs, &proto.consts, list)?;
    put_result(regs, d.a, made);
    Some(Ok(pc + d.width as usize))
}

/// `mapof A, L` at `pc`, in the fast loop's second tier.
#[inline(never)]
fn fast_mapof<R: FrameRegs + ?Sized>(
    regs: &mut R,
    _: &mut Interp,
    proto: &Proto,
    pc: usize,
) -> Option<Result<usize, Fault>> {
    let d = proto.code.get(pc)?.as_ref()?;
    let list = proto.lists.get(d.b_u as usize)?;
    let made = map_of(proto.sites.get(pc)?, list, regs, &proto.consts)?;
    put_result(regs, d.a, made);
    Some(Ok(pc + d.width as usize))
}

/// The text that machine code asks for with no frame: `args` are the parts that it has in
/// registers. `None` where there is no such list, or it wants others.
#[inline(always)]
fn made_text(program: &Program, parts: crate::stdlib::Parts, args: &[Value]) -> Option<Value> {
    let (func, list) = match parts {
        crate::stdlib::Parts::All => return text_of(args.iter().map(Some)),
        crate::stdlib::Parts::List(func, list) => (func, list),
    };
    let proto = program.funcs.get(func)?;
    let mut given = args.iter();
    let part = move |o: &Operand| match o {
        Operand::Const(k) => proto.consts.get(*k as usize),
        Operand::Reg(_) => given.next(),
    };
    text_of(proto.lists.get(list)?.iter().map(part))
}

/// [`made_text`], put behind `text`: where that lies if nobody else holds it, and else in a new
/// one, which takes its place here. `false` with nothing done where there is no such list, or
/// it wants other arguments.
#[inline(always)]
fn made_longer(
    program: &Program,
    parts: crate::stdlib::Parts,
    text: &mut Text,
    args: &[Value],
) -> bool {
    let (func, list) = match parts {
        crate::stdlib::Parts::All => return longer(text, args.iter().map(Some)),
        crate::stdlib::Parts::List(func, list) => (func, list),
    };
    let proto = program.funcs.get(func);
    let Some((proto, list)) = proto.and_then(|p| Some((p, p.lists.get(list)?))) else {
        return false;
    };
    let mut given = args.iter();
    let part = move |o: &Operand| match o {
        Operand::Const(k) => proto.consts.get(*k as usize),
        Operand::Reg(_) => given.next(),
    };
    longer(text, list.iter().map(part))
}

/// `text` gets longer by `parts`, where it lies or in a new text. `false` with nothing done
/// where a part is none.
///
/// A part may be this very text: whoever lends it here has it from the place that the text was
/// taken out of, and there is no holder more. Nothing is written to that one.
#[inline(always)]
fn longer<'a>(text: &mut Text, parts: impl Iterator<Item = Option<&'a Value>> + Clone) -> bool {
    let is_lent = parts.clone().flatten().any(|part| is_this(part, text));
    if !is_lent && crate::value::grows(text, parts.clone()) {
        return true;
    }
    /// As long as this text is there, and no longer.
    fn beside<'b, 'a: 'b>(part: Option<&'a Value>) -> Option<&'b Value> {
        part
    }
    let had = Value::Str(Text::clone(text));
    let all = std::iter::once(Some(&had)).chain(parts.map(beside));
    match text_of(all) {
        Some(Value::Str(whole)) => {
            *text = whole;
            true
        }
        _ => false,
    }
}

/// `interp.l`'s string: every part read in place, and none written before
/// all are there.
#[inline(always)]
fn interpolate_list<R: FrameRegs + ?Sized>(
    regs: &R,
    consts: &[Value],
    list: &[Operand],
) -> Option<Value> {
    text_of(list.iter().map(|o| operand(regs, consts, *o)))
}

/// `listof`'s list: each operand copied into the list it makes.
#[inline(always)]
fn list_of<R: FrameRegs + ?Sized>(regs: &R, consts: &[Value], list: &[Operand]) -> Option<Value> {
    let first = list.first().and_then(|first| operand(regs, consts, *first));
    if first.is_some_and(is_a_number) {
        if let Some(numbers) = list_of_numbers(regs, consts, list) {
            return Some(numbers);
        }
    }
    let mut filled = None;
    let made = Value::list_of_values_with(list.len(), |items| {
        let part = |at: usize| Some(operand(regs, consts, *list.get(at)?)?.copy());
        filled = items.fill(list.len(), part);
    });
    filled.map(|()| made)
}

/// [`list_of`] where the first item is a number or a bool: the list, if all others are of its kind.
/// The last one is asked before a block is made, since most literals that begin with a number and
/// go on with something else end with that. (By itself, so that all other literals are made as if
/// there were none of these.)
#[inline(never)]
fn list_of_numbers<R: FrameRegs + ?Sized>(
    regs: &R,
    consts: &[Value],
    list: &[Operand],
) -> Option<Value> {
    fn of_all<T: Flat, R: FrameRegs + ?Sized>(
        regs: &R,
        consts: &[Value],
        list: &[Operand],
    ) -> Option<Value> {
        let item = |of: &Operand| operand(regs, consts, *of).and_then(T::of);
        list.last().and_then(item)?;
        List::of_so_many(list.len(), |at| list.get(at).and_then(item)).map(Value::List)
    }
    match operand(regs, consts, *list.first()?)? {
        Value::Int(_) => of_all::<i64, R>(regs, consts, list),
        Value::Float(_) => of_all::<f64, R>(regs, consts, list),
        _ => of_all::<u8, R>(regs, consts, list),
    }
}

/// `mapof`'s map: a key and a value in turn from `list`, every key a
/// string the script wrote and no two equal (verified), so each goes in
/// by name and the map has the shape those keys make in that order.
///
/// `site` is the instruction's own: the first map made there asks the
/// tree of shapes for each key ([`Entries::add_field`]), and the site
/// keeps the shape the map then has. Every later map of that literal
/// holds the same keys in the same order. So it is its values, put side by
/// side, and that shape: no tree is asked and no key looked at
/// ([`Entries::fill_known`]). A literal whose keys make no shape (the tree
/// is full) leaves the site empty and asks each time.
///
/// The one place a `mapof` touches a map's entries: both tiers and the
/// row of a function with cells come here.
#[inline(always)]
fn map_of<R: FrameRegs + ?Sized>(
    site: &std::cell::Cell<u64>,
    list: &[Operand],
    regs: &R,
    consts: &[Value],
) -> Option<Value> {
    let known = site.get() as u32;
    if known == shape::NONE {
        return first_map_of(site, list, regs, consts);
    }
    let mut map = Entries::with_capacity(list.len() / 2);
    map.fill_known(known, |map| {
        let value = |at: usize| Some(operand(regs, consts, *list.get(2 * at + 1)?)?.copy());
        map.fill_values(list.len() / 2, value)
    })?;
    Some(Value::record(map))
}

/// [`map_of`] at a site that knows no shape yet.
#[cold]
#[inline(never)]
fn first_map_of<R: FrameRegs + ?Sized>(
    site: &std::cell::Cell<u64>,
    list: &[Operand],
    regs: &R,
    consts: &[Value],
) -> Option<Value> {
    let mut map = Entries::with_capacity(list.len() / 2);
    for pair in list.chunks_exact(2) {
        let [key, value] = pair else {
            return None;
        };
        let Value::Str(key) = operand(regs, consts, *key)? else {
            return None;
        };
        map.add_field(key, operand(regs, consts, *value)?.copy());
    }
    if map.shape() != shape::NONE {
        site.set(u64::from(map.shape()));
    }
    Some(Value::record(map))
}

/// The registers `R(0)`, `R(1)`, and on: the list of a row of operands
/// read out of their cells ([`Machine::list_op`]).
///
/// Made when the VM is compiled, where an index past the array stops
/// the build and nothing can panic in a run; a constant has no `get`.
#[allow(clippy::indexing_slicing)]
const IN_A_ROW: [Operand; LIST_MOST] = {
    let mut row = [Operand::Reg(0); LIST_MOST];
    let mut i = 0;
    while i < LIST_MOST {
        row[i] = Operand::Reg(i as u16);
        i += 1;
    }
    row
};

/// A list form on the general path: what the window form of each does
/// there, with the interpreter's own call and its errors at `span`, on
/// operands read from `list` ([`operand`]). The answer is the caller's
/// to write.
fn list_form<R: FrameRegs + ?Sized>(
    interp: &mut Interp,
    proto: &Proto,
    d: &DecodedInstr,
    list: &[Operand],
    regs: &R,
    consts: &[Value],
    span: Span,
) -> Result<Value, Fault> {
    let lost = || -> Fault { broken("a list's operand past its frame or its pool", span).into() };
    match d.op {
        Op::CALLB_L => {
            let b = crate::stdlib::builtin_catalogue()
                .get(d.b_u as usize)
                .copied()
                .ok_or_else(|| broken("a builtin index past the catalogue", span))?;
            side_by_side(regs, consts, list, |args| {
                Ok(interp.call_builtin(b, args, span)?)
            })
            .ok_or_else(lost)?
        }
        Op::CALLM_L => {
            let name = name(proto, d.b_u, span)?;
            side_by_side(regs, consts, list, |argv| {
                if let (Some(recv), Some(hint)) = (argv.first(), proto.hints.get(d.pc as usize)) {
                    // The site's cache, for the fast loop's next call.
                    if let Some(slot) = crate::stdlib::method_slot(recv, &name) {
                        hint.set(slot);
                    }
                }
                Ok(interp.call_method(argv, &name, span)?)
            })
            .ok_or_else(lost)?
        }
        Op::INTERP_L => {
            let is_there = |o: &Operand| operand(regs, consts, *o).is_some();
            interpolate_list(regs, consts, list).ok_or_else(|| match list.iter().all(is_there) {
                true => crate::value::too_long(span).into(),
                false => lost(),
            })
        }
        Op::LISTOF => list_of(regs, consts, list).ok_or_else(lost),
        Op::MAPOF => {
            let site = proto
                .sites
                .get(d.pc as usize)
                .ok_or_else(|| broken("a pc past the function", span))?;
            map_of(site, list, regs, consts).ok_or_else(lost)
        }
        _ => Err(broken("an instruction sent to the wrong group", span).into()),
    }
}

/// `R(a) = v` for a value a function has just returned (a builtin's
/// result, a string built, a list made): nothing, where the frame has no
/// such register.
#[inline(always)]
fn put_result<R: FrameRegs + ?Sized>(regs: &mut R, a: u32, v: Value) {
    if let Some(slot) = regs.reg_mut(a) {
        overwrite(slot, v);
    }
}

/// `iterprep` for the fast loop: the loop walks a snapshot of its source,
/// which is what [`Interp::iterate`] gives (a list's items, a map's keys,
/// a string's characters, and nothing else: no check, no step, no
/// error). Anything else, and a list or a map that is being changed at
/// this moment, returns `None` before anything is written, and the
/// general path runs the instruction.
///
/// `known` is what is known of the loop. Where nothing in it writes to that list
/// ([`walks::holds`]), the list is its own snapshot, and `R(A+1)` holds the list
/// itself. Before anybody asked, a list is the general path's too, which asks.
///
/// Any other snapshot is a list of the loop's own in `R(A+1)`. A loop that
/// runs again finds the list of its last run there, and where nothing
/// else holds that list (nothing a script writes can), it serves again:
/// the items are written over the old ones in place, and no block is
/// taken or given back, but for the room of a walk far longer than this
/// one ([`ROOM_KEPT`]). The list is as long as the source when it has
/// been filled, whatever it held.
#[inline(never)]
fn fast_iterprep<R: FrameRegs + ?Sized>(
    regs: &mut R,
    a: u32,
    known: u32,
    next: usize,
) -> Option<usize> {
    let itself = match regs.reg(a) {
        Some(Value::List(list)) => walks::holds(known, list, |r| regs.reg(r)),
        _ => false,
    };
    let [source, state, at, _] = regs.loop_window(a)?;
    let source = &*source;
    // Whether the source can be read now, before anything is written.
    match source {
        Value::List(_) if known == walks::UNASKED => return None,
        // (Whoever has it open just now has it to change it, or reads it.)
        Value::List(list) => list.can_be_read().then_some(())?,
        Value::Map(map) => drop(map.try_borrow().ok()?),
        // The general way says why not.
        Value::Str(text) if !crate::value::has_room_for_characters(text) => return None,
        Value::Str(_) => {}
        _ => return None,
    }
    if let (Value::List(list), true) = (source, itself) {
        #[cfg(test)]
        WALKED_ITSELF.with(|n| n.set(n.get() + 1));
        overwrite(state, Value::List(List::clone(list)));
        overwrite(at, Value::Int(0));
        return Some(next);
    }
    // The copy of one that has its numbers as such has them so too: whoever reads the items goes by the
    // list, and can't know whether the loop has a copy.
    if let Value::List(list) = source {
        if list.has_numbers() {
            let is_there = matches!(state, Value::List(copy) if copy.has_those_of(list, ROOM_KEPT));
            if !is_there {
                overwrite(state, Value::List(list.part(0..list.len())));
            }
            overwrite(at, Value::Int(0));
            return Some(next);
        }
    }
    let kept = match state {
        Value::List(list) => List::get_mut(list),
        _ => None,
    };
    match kept {
        Some(items) => {
            snapshot_into(items, source);
            if items.capacity() > ROOM_KEPT && items.capacity() / 8 > items.len() {
                give_room_back(items);
            }
        }
        None => {
            let room = match source {
                Value::List(list) => list.len(),
                Value::Map(map) => map.try_borrow().map_or(0, |map| map.len()),
                _ => 0,
            };
            overwrite(
                state,
                Value::list_of_values_with(room, |items| snapshot_into(items, source)),
            );
        }
    }
    overwrite(at, Value::Int(0));
    Some(next)
}

/// The items a loop's list always keeps room for between two walks. One
/// with more room than this that a walk fills to less than an eighth
/// gives the rest back: a loop that once walked ten million items does
/// not hold their room through every short walk after it.
const ROOM_KEPT: usize = 1024;

/// The room of `items` past [`ROOM_KEPT`] and past what it holds, given
/// back.
#[cold]
#[inline(never)]
fn give_room_back(items: &mut Row<usize>) {
    items.shrink_to(ROOM_KEPT);
}

/// What a loop walks of `source`, in `items` in place of what it held:
/// a list's items as they are now, a map's keys, a string's characters.
/// The keys and the characters come from the functions the tree-walker
/// takes them from.
#[inline(always)]
fn snapshot_into(items: &mut Row<usize>, source: &Value) {
    match source {
        // (One of numbers has been copied as such by then.)
        Value::List(list) => copy_items(items, &list.items()),
        Value::Map(map) => {
            if let Ok(map) = map.try_borrow() {
                items.clear();
                crate::interp::keys_into(&map, items);
            }
        }
        Value::Str(text) => {
            items.clear();
            crate::value::char_strs_into(text, items);
        }
        _ => {}
    }
}

/// `*into = from.to_vec()` in the room `into` has: an item `into` holds
/// already is written over where it lies ([`copy_into`]), the rest are
/// added, and what `into` holds past `from`'s length is dropped. Nothing
/// is allocated while `into` has the room.
#[inline(always)]
fn copy_items(into: &mut Row<usize>, from: &[Value]) {
    // Each of the two calls is made only where it has something to do:
    // a loop over a list as long as the last one makes neither.
    if into.len() > from.len() {
        into.truncate(from.len());
    }
    let had = into.len();
    for (slot, item) in into.iter_mut().zip(from) {
        copy_into(slot, item);
    }
    if had < from.len() {
        if let Some(rest) = from.get(had..) {
            into.extend(rest.iter().map(|v| v.copy()));
        }
    }
}

/// `forprep` for the fast loop, on a window of three ints with a step
/// that is not zero: the turns counted as [`Machine::for_window`] counts
/// them, the jump to `target` when there is none, and otherwise the
/// start in `R(A+3)`. `None`, with nothing written, for what the general
/// path raises on (a bound that is no int, more turns than a range may
/// have), for a step of zero, and for bounds further apart than an int
/// holds, which it counts in wider numbers.
#[inline(never)]
fn fast_forprep<R: FrameRegs + ?Sized>(
    regs: &mut R,
    a: u32,
    target: usize,
    next: usize,
) -> Option<usize> {
    let [start, limit, step, item] = regs.loop_window(a)?;
    let (Value::Int(start), Value::Int(limit), Value::Int(step)) = (&*start, &*limit, &*step)
    else {
        return None;
    };
    let (start, limit, step) = (*start, *limit, *step);
    let width = match step.cmp(&0) {
        std::cmp::Ordering::Greater => limit.checked_sub(start)?,
        std::cmp::Ordering::Less => start.checked_sub(limit)?,
        std::cmp::Ordering::Equal => return None,
    };
    if width <= 0 {
        return Some(target);
    }
    // The last turn may be a short one: a width of 1 is one turn
    // whatever the step.
    let turns = (width.unsigned_abs() - 1) / step.unsigned_abs() + 1;
    range_fits(0, i64::try_from(turns).ok()?, Span::default()).ok()?;
    overwrite(item, Value::Int(start));
    Some(next)
}

/// `*slot = v`, without the call that drops the old value when it owns
/// nothing (null, a bool, an int, a float: one test of its kind).
///
/// An old value that owns memory is dropped after the new one is in its
/// place, and out of line. The new one is two machine registers: kept over
/// that call, as `*slot = v` keeps it, it would take two of the six a call
/// leaves alone, at every place a register is written, and the fast loop's
/// own state would live on the stack instead.
#[inline(always)]
fn overwrite(slot: &mut Value, v: Value) {
    if matches!(
        slot,
        Value::Null | Value::Bool(_) | Value::Int(_) | Value::Float(_)
    ) {
        std::mem::forget(std::mem::replace(slot, v));
    } else {
        release(std::mem::replace(slot, v));
    }
}

/// Whether the value is a holder of something.
fn owns_memory(v: &Value) -> bool {
    !matches!(
        v,
        Value::Null | Value::Bool(_) | Value::Int(_) | Value::Float(_)
    )
}

/// Drop a value taken out of its place: a call only when it owns memory.
#[inline(always)]
fn release(old: Value) {
    if matches!(
        old,
        Value::Null | Value::Bool(_) | Value::Int(_) | Value::Float(_)
    ) {
        std::mem::forget(old);
    } else {
        let_go(old);
    }
}

/// Drop what a register held.
#[cold]
#[inline(never)]
fn let_go(old: Value) {
    // Each kind by its own drop, out of the registers it comes in.
    match old {
        Value::Str(s) => drop(s),
        Value::List(l) => drop(l),
        Value::Map(m) => drop(m),
        Value::Func(f) => drop(f),
        other => drop(other),
    }
}

/// Set a frame's loop nesting to `nest`, keeping the interpreter's loop
/// depth (`depth`, the sum over the frames) in step.
#[inline(always)]
fn nest_frame(depth: &mut u32, f: &mut Frame, nest: u32) {
    if f.nest == nest && *depth >= nest {
        return;
    }
    *depth = depth.saturating_sub(f.nest).saturating_add(nest);
    f.nest = nest;
}

/// A jump's target in the fast path: `None` (the general path raises the
/// error) before the first instruction.
#[inline(always)]
fn fast_jump(pc: usize, offset: i32) -> Option<usize> {
    usize::try_from((pc as i64) + 1 + i64::from(offset)).ok()
}

/// [`fast_jump`] inside the fast loop: a target before the first
/// instruction is a pc past the last one here, and the loop stops at any
/// pc that has no word. So a jump has no way to fail, and nothing of it is
/// asked twice.
#[inline(always)]
fn loop_jump(pc: usize, offset: i32) -> usize {
    pc.wrapping_add_signed(offset as isize).wrapping_add(1)
}

/// The pc an instruction goes on at when it jumps: `None` for one that
/// never jumps, and for a target before the first instruction.
fn jump_target(d: &DecodedInstr) -> Option<usize> {
    let pc = d.pc as usize;
    match d.op {
        Op::JMP | Op::LOOP | Op::TEST | Op::TESTN | Op::FORPREP | Op::FORLOOP | Op::ITERNEXT => {
            fast_jump(pc, d.b_s)
        }
        Op::TESTSET | Op::EQJ | Op::NEJ | Op::LTJ | Op::LEJ => fast_jump(pc, d.c_s),
        _ => None,
    }
}

/// An int and a float, in either order, as the two floats `binary`
/// computes them as (`Value::as_f64`): `None` for any other pair.
#[inline(always)]
fn mixed(l: &Value, r: &Value) -> Option<(f64, f64)> {
    match (l, r) {
        (Value::Int(a), Value::Float(b)) => Some((*a as f64, b.get())),
        (Value::Float(a), Value::Int(b)) => Some((a.get(), *b as f64)),
        _ => None,
    }
}

/// A number an arithmetic instruction makes, on its way to a register: an
/// int or a float and nothing else, so that each is stored by the way that
/// made it, with its kind known there. As a [`Value`] of any kind it was
/// stored by one way for both (`mandel` and `spectral` took 15 and 10%
/// longer).
#[derive(Clone, Copy)]
enum Num {
    Int(i64),
    Float(f64),
}

/// `R(a) = n`, a number.
#[inline(always)]
fn put_num<R: FrameRegs + ?Sized>(regs: &mut R, a: u32, n: Num) -> Option<()> {
    let slot = regs.reg_mut(a)?;
    match n {
        Num::Int(i) => overwrite(slot, Value::Int(i)),
        Num::Float(x) => overwrite(slot, Value::float(x)),
    }
    Some(())
}

/// `R(a) = t`, a bool.
#[inline(always)]
fn put_bool<R: FrameRegs + ?Sized>(regs: &mut R, a: u32, t: bool) -> Option<()> {
    overwrite(regs.reg_mut(a)?, Value::bool(t));
    Some(())
}

/// `R(a) = v`.
#[inline(always)]
fn put<R: FrameRegs + ?Sized>(regs: &mut R, a: u32, v: Value) -> Option<()> {
    overwrite(regs.reg_mut(a)?, v);
    Some(())
}

/// `l + r` on numbers, as `binary` gives it: `None` on overflow and for
/// any operand that is not a number (strings and lists included).
#[inline(always)]
fn num_add(l: &Value, r: &Value) -> Option<Num> {
    match (l, r) {
        (Value::Int(a), Value::Int(b)) => a.checked_add(*b).map(Num::Int),
        (Value::Float(a), Value::Float(b)) => Some(Num::Float(a.get() + b.get())),
        _ => mixed(l, r).map(|(a, b)| Num::Float(a + b)),
    }
}

/// `l - r` on numbers, as `binary` gives it.
#[inline(always)]
fn num_sub(l: &Value, r: &Value) -> Option<Num> {
    match (l, r) {
        (Value::Int(a), Value::Int(b)) => a.checked_sub(*b).map(Num::Int),
        (Value::Float(a), Value::Float(b)) => Some(Num::Float(a.get() - b.get())),
        _ => mixed(l, r).map(|(a, b)| Num::Float(a - b)),
    }
}

/// `l * r` on numbers, as `binary` gives it.
#[inline(always)]
fn num_mul(l: &Value, r: &Value) -> Option<Num> {
    match (l, r) {
        (Value::Int(a), Value::Int(b)) => a.checked_mul(*b).map(Num::Int),
        (Value::Float(a), Value::Float(b)) => Some(Num::Float(a.get() * b.get())),
        _ => mixed(l, r).map(|(a, b)| Num::Float(a * b)),
    }
}

/// `l / r` on numbers, as `binary` gives it: an int when two ints divide
/// exactly, else the floats' quotient; `None` for a zero divisor and for
/// `i64::MIN / -1`.
#[inline(always)]
fn num_div(l: &Value, r: &Value) -> Option<Num> {
    let (a, b) = match (l, r) {
        (Value::Int(a), Value::Int(b)) => {
            if *b == 0 || (*a == i64::MIN && *b == -1) {
                return None;
            }
            if a % b == 0 {
                return Some(Num::Int(a / b));
            }
            (*a as f64, *b as f64)
        }
        (Value::Float(a), Value::Float(b)) => (a.get(), b.get()),
        _ => mixed(l, r)?,
    };
    (b != 0.0).then(|| Num::Float(a / b))
}

/// `l % r` on numbers, as `binary` gives it: `None` for a zero divisor.
#[inline(always)]
fn num_mod(l: &Value, r: &Value) -> Option<Num> {
    let (a, b) = match (l, r) {
        (Value::Int(a), Value::Int(b)) => {
            return (*b != 0).then(|| Num::Int(a.wrapping_rem(*b)));
        }
        (Value::Float(a), Value::Float(b)) => (a.get(), b.get()),
        _ => mixed(l, r)?,
    };
    (b != 0.0).then(|| Num::Float(a % b))
}

/// [`Value::truthy`], of a bool where it is asked: what a script tests is
/// one nearly always, and the function goes by the value's kind first.
#[inline(always)]
fn is_true(v: &Value) -> bool {
    match v {
        Value::Bool(b) => b.get(),
        _ => v.truthy(),
    }
}

/// `l == r` for any two values (`Value::equals`, as `binary` computes it).
#[inline(always)]
fn cmp_eq(l: &Value, r: &Value) -> bool {
    match (l, r) {
        (Value::Int(a), Value::Int(b)) => a == b,
        (Value::Float(a), Value::Float(b)) => a.get() == b.get(),
        _ => l.equals(r),
    }
}

/// The order of two numbers or two strings, as `binary` gives it: `None`
/// for a NaN and for any other pair.
#[inline(always)]
fn order(l: &Value, r: &Value) -> Option<std::cmp::Ordering> {
    match (l, r) {
        (Value::Int(a), Value::Int(b)) => Some(a.cmp(b)),
        (Value::Float(a), Value::Float(b)) => a.get().partial_cmp(&b.get()),
        (Value::Str(a), Value::Str(b)) => Some(a.cmp(b)),
        _ => {
            let (a, b) = mixed(l, r)?;
            a.partial_cmp(&b)
        }
    }
}

/// `l < r`, as `binary` gives it.
#[inline(always)]
fn cmp_lt(l: &Value, r: &Value) -> Option<bool> {
    match (l, r) {
        (Value::Int(a), Value::Int(b)) => Some(a < b),
        _ => order(l, r).map(std::cmp::Ordering::is_lt),
    }
}

/// `l <= r`, as `binary` gives it.
#[inline(always)]
fn cmp_le(l: &Value, r: &Value) -> Option<bool> {
    match (l, r) {
        (Value::Int(a), Value::Int(b)) => Some(a <= b),
        _ => order(l, r).map(std::cmp::Ordering::is_le),
    }
}

/// The place of a site's field in `map`, when the map has the shape the
/// site last found the field in: maps of one shape have the same keys in
/// the same places, so nothing of the key is looked at.
#[inline(always)]
fn shaped(map: &Entries, site: &std::cell::Cell<u64>) -> Option<usize> {
    let found = site.get();
    map.has_met_shape((found >> 32) as u32)
        .then(|| ways::place_in(found))
}

/// A site found its field at `index` of `map`: kept, when the map has a
/// shape, for the next map of that shape. One that writes the field keeps
/// for the next map without it, too, what shape that has: `from`, or
/// [`shape::NONE`] for one that reads.
#[inline(always)]
fn learn(map: &Entries, site: &std::cell::Cell<u64>, index: usize, from: u32) {
    // A map with a shape has no more keys than a record, whose last value
    // lies within what the cell holds.
    const { assert!(shape::RECORD * shape::STEP <= 1 << 16) };
    let (Ok(offset), Ok(from)) = (u16::try_from(index * shape::STEP), u16::try_from(from)) else {
        return;
    };
    if map.shape() != shape::NONE {
        site.set(field_cell(map.shape(), offset, from));
    }
}

/// A script names a field of `map`: one from data gets its shape now
/// ([`Entries::read_by_name`]).
fn ask_for_shape(map: &crate::value::Map) {
    if map.borrow().is_unasked() {
        if let Ok(mut map) = map.try_borrow_mut() {
            map.read_by_name();
        }
    }
}

/// Where `map` has the field the site at `at` names, as the fast path
/// finds it: by the map's shape when it is the one the site last met, or one
/// it met before that ([`ways`]), else by the name, and the site keeps the
/// shape. A site of a function whose registers carry cells is read here at
/// first, and by native code after, which looks at the site alone.
fn field_at(proto: &Proto, at: usize, map: &Entries, name: &str) -> Option<usize> {
    let site = proto.sites.get(at)?;
    shaped(map, site)
        .or_else(|| proto.ways.place(site, map.shape()))
        .or_else(|| field_by_name::<false>(proto, at, map, name))
}

#[cfg(test)]
thread_local! {
    /// How often this thread's sites looked for a field by its name.
    static BY_NAME: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The field that constant `name` of the function names, in `map`, whose shape
/// is not the one the site at `at` last met.
///
/// What the site knows besides is looked at first: where the field lies in maps
/// of a shape it met before ([`ways`]), and in a map with no shape the place it
/// found the field at last. It is there again as long as nothing is taken out of
/// the map, and the key there tells. Nothing is called for that, and the rest is
/// one jump away: around a call most registers would have to be saved each time.
#[inline(never)]
fn field_elsewhere<'m>(proto: &Proto, at: usize, map: &'m Entries, name: u32) -> Option<&'m Value> {
    let Value::Str(name) = proto.consts.get(name as usize)? else {
        return None;
    };
    let shape = map.shape();
    if shape != shape::NONE {
        if let Some(place) = proto.ways.place(proto.sites.get(at)?, shape) {
            return map.field(place);
        }
    } else if !map.is_unasked() {
        let place = proto.hints.get(at)?.get() as usize;
        if let Some(value) = map.value_if(place, name) {
            return Some(value);
        }
    }
    value_by_name(proto, at, map, name)
}

/// [`field_elsewhere`] where the site knows nothing of such a map.
#[inline(never)]
fn value_by_name<'m>(proto: &Proto, at: usize, map: &'m Entries, name: &Text) -> Option<&'m Value> {
    map.value_at(field_by_name::<false>(proto, at, map, name)?)
}

/// What became of a field that was written.
enum Written {
    /// The map had it, with this value.
    Over(Value),
    /// It is the map's last one now.
    AtTheEnd,
}

/// `map.name = value` where `map` has another shape than the one the site at `at`
/// last met, with `name` a constant of the function. The field is where the map has
/// it, and what the site knows of that is looked at first, as [`field_elsewhere`]
/// does. Where the map hasn't got it, it is put at the end, and the site keeps the
/// shape the map has then: the next one that is that map without its last key, as
/// the maps are that one constructor makes, gets key and shape without a look at
/// its keys. `None`, with nothing done, for a map from data that nobody asked for
/// its shape yet.
#[inline(never)]
fn write_elsewhere(
    proto: &Proto,
    at: usize,
    map: &mut Entries,
    name: u32,
    value: &Value,
) -> Option<Written> {
    let Value::Str(name) = proto.consts.get(name as usize)? else {
        return None;
    };
    let shape = map.shape();
    if shape != shape::NONE {
        let site = proto.sites.get(at)?;
        let found = site.get();
        if u32::from(found as u16) == shape {
            map.goes_on_with(value.copy(), (found >> 32) as u32);
            return Some(Written::AtTheEnd);
        }
        if let Some(place) = proto.ways.place(site, shape) {
            let slot = map.field_mut(place)?;
            return Some(Written::Over(std::mem::replace(slot, value.copy())));
        }
        if let Some(to) = proto.ways.becomes(site, shape) {
            map.goes_on_with(value.copy(), to);
            return Some(Written::AtTheEnd);
        }
    } else if map.is_unasked() {
        return None;
    } else {
        let place = proto.hints.get(at)?.get() as usize;
        if let Some(slot) = map.value_mut_if(place, name) {
            return Some(Written::Over(std::mem::replace(slot, value.copy())));
        }
    }
    write_by_name(proto, at, map, name, value)
}

/// [`write_elsewhere`] where the site knows nothing of such a map, which is
/// none that nobody asked for its shape yet.
#[inline(never)]
fn write_by_name(
    proto: &Proto,
    at: usize,
    map: &mut Entries,
    name: &Text,
    value: &Value,
) -> Option<Written> {
    debug_assert!(!map.is_unasked());
    if let Some(place) = field_by_name::<true>(proto, at, map, name) {
        let slot = map.value_at_mut(place)?;
        return Some(Written::Over(std::mem::replace(slot, value.copy())));
    }
    let from = map.shape();
    map.add_field(name, value.copy());
    if map.shape() != shape::NONE {
        let site = proto.sites.get(at)?;
        proto.ways.keep(site);
        learn(map, site, map.len() - 1, from);
    }
    Some(Written::AtTheEnd)
}

/// Where `map` has the field `name`, looked for by the name. From there on the
/// site at `at` knows the map's shape, and the table what the site knew before
/// ([`ways`]); of a map with no shape it keeps the place. A site that `WRITES` the
/// field can put it into a map which lacks just that one from then on.
#[inline(always)]
fn field_by_name<const WRITES: bool>(
    proto: &Proto,
    at: usize,
    map: &Entries,
    name: &str,
) -> Option<usize> {
    // One from data gets its shape first, which is the general way's to give.
    if map.is_unasked() {
        return None;
    }
    #[cfg(test)]
    BY_NAME.with(|n| n.set(n.get() + 1));
    let i = field_index(map, name, proto.hints.get(at)?)?;
    if map.shape() != shape::NONE {
        let site = proto.sites.get(at)?;
        proto.ways.keep(site);
        let from = match WRITES && i + 1 == map.len() {
            true => shape::before(map.shape()),
            false => shape::NONE,
        };
        learn(map, site, i, from);
    }
    Some(i)
}

/// Whether the key an `insertmap` reads from its register is one the
/// script wrote: the constant the `loadk` just before it put there, as
/// a map literal is lowered. The register's string is held to the
/// constant itself, so a jump that lands on the `insertmap` with
/// another key in the register is not taken for it.
///
/// A `loadk` of two words is no instruction among the words this
/// reads, and the answer for it is no: [`wide_literal_key`] reads that
/// one, and is asked only after this has said no ([`written_key`] on
/// the general path, [`insert_other`] on the fast one), so that a
/// literal's key loaded by one word, the common one, runs the code it
/// ran before the other was read at all.
#[inline(always)]
fn literal_key(proto: &Proto, d: &DecodedInstr, key: &Text) -> bool {
    let Some(w) = (d.pc as usize)
        .checked_sub(1)
        .and_then(|p| proto.words.get(p))
    else {
        return false;
    };
    w.is(Op::LOADK)
        && Operands::a(*w) == d.b_u
        && matches!(
            proto.consts.get(Operands::bx(*w) as usize),
            Some(Value::Str(k)) if Text::ptr_eq(k, key)
        )
}

/// [`literal_key`] for the general path: the one-word `loadk`, or the
/// two-word one.
#[inline(always)]
fn written_key(proto: &Proto, d: &DecodedInstr, key: &Text) -> bool {
    literal_key(proto, d, key) || (after_two_words(proto, d) && wide_literal_key(proto, d, key))
}

/// Whether the instruction before the `insertmap` is one of two words:
/// the word before it is then no instruction of its own. A key the
/// script computes comes from an instruction of one word nearly
/// always, and this says so before [`wide_literal_key`] is called.
#[inline(always)]
fn after_two_words(proto: &Proto, d: &DecodedInstr) -> bool {
    (d.pc as usize)
        .checked_sub(1)
        .and_then(|p| proto.words.get(p))
        .is_some_and(|w| w.is(Op::WIDE))
}

/// Whether the instruction that ends just before the `insertmap` is a
/// two-word `loadk` of `key` into the register the `insertmap` reads:
/// a literal's key where its register or its constant does not fit a
/// word's field (a function with more than 255 registers, as the top
/// level of a long script is). Called, not inlined: in such a function
/// it runs for every key of every literal, but only there.
#[inline(never)]
fn wide_literal_key(proto: &Proto, d: &DecodedInstr, key: &Text) -> bool {
    let Some(Some(load)) = (d.pc as usize)
        .checked_sub(2)
        .and_then(|p| proto.code.get(p))
    else {
        return false;
    };
    load.op == Op::LOADK
        && load.wide
        && load.a == d.b_u
        && matches!(
            proto.consts.get(load.b_u as usize),
            Some(Value::Str(k)) if Text::ptr_eq(k, key)
        )
}

/// The fast path's `insertmap` of a key that no one-word `loadk` just
/// wrote: one a two-word `loadk` wrote, which goes in by name and
/// makes its shape, or one the script computed. Called, not inlined:
/// the branch it stands in called the map's `insert` before, and the
/// branch beside it, a one-word literal's, keeps the code it had.
#[inline(never)]
fn insert_other(
    proto: &Proto,
    d: &DecodedInstr,
    map: &mut Entries,
    key: &Text,
    v: Value,
) -> Option<Value> {
    if after_two_words(proto, d) && wide_literal_key(proto, d, key) {
        map.add_field(key, v)
    } else {
        map.insert(Text::clone(key), v)
    }
}

/// The position of `name` in `map`: the cached one when the key there is
/// still `name`, else a lookup, which moves the cache. A map that has a shape
/// is not asked for the key there: the site keeps the place by the shape, and
/// comes here once for each.
#[inline(always)]
fn field_index(map: &Entries, name: &str, hint: &std::cell::Cell<u32>) -> Option<usize> {
    let guess = hint.get() as usize;
    if map.shape() == shape::NONE {
        if let Some((k, _)) = map.get_index(guess) {
            if **k == *name {
                return Some(guess);
            }
        }
    }
    let i = map.find_field(name)?;
    let place = u32::try_from(i).ok();
    // A method that the site keeps is a number from there on.
    let place = place.filter(|place| *place < crate::stdlib::FIRST_SLOT);
    hint.set(place.unwrap_or(0));
    Some(i)
}

/// `o?.name` where there is nothing to read: null for null and for a map
/// without the key. Every other miss raises, and is the general path's.
#[inline(never)]
fn fast_no_field<R: FrameRegs + ?Sized>(
    regs: &mut R,
    _: &mut Interp,
    proto: &Proto,
    d: &DecodedInstr,
) -> Option<Result<usize, Fault>> {
    let next = d.pc as usize + d.width as usize;
    if said_after(proto, next) != Some(note::SAFE) {
        return None;
    }
    match regs.reg(d.b_u)? {
        Value::Null => {}
        Value::Map(map) => {
            let Value::Str(name) = proto.consts.get(d.c as usize)? else {
                return None;
            };
            // Nothing keeps that a shape lacks a key. So the shape's keys are
            // asked for as a list, which it has from the first time on.
            if map.try_borrow().ok()?.contains_key(name) {
                return None;
            }
        }
        _ => return None,
    }
    put_result(regs, d.a, Value::Null);
    Some(Ok(next))
}

/// What the `nop` after the `getfield` ending at `next` says of it
/// ([`note`]); none when there is no `nop`.
#[inline]
fn said_after(proto: &Proto, next: usize) -> Option<u32> {
    match proto.code.get(next) {
        Some(Some(d)) if d.op == Op::NOP => Some(d.a),
        _ => None,
    }
}

/// Whether the `getindex` ending at `next` reads what a compound store
/// (`xs[i] += v`) computes with: two `nop`s come after it, as after the
/// store.
#[inline]
fn reads_to_store(proto: &Proto, next: usize) -> bool {
    past_nops(proto, next, 2) == next + 2
}

/// The pc after the instruction ending at `next` and the run of at most
/// `max` `nop`s right after it, which carry its parts' positions and do
/// nothing when run.
#[inline(always)]
fn past_nops(proto: &Proto, next: usize, max: usize) -> usize {
    let mut pc = next;
    while pc < next + max && matches!(proto.code.get(pc), Some(Some(d)) if d.op == Op::NOP) {
        pc += 1;
    }
    pc
}

// ----- the machine of an entry of the native cache ---------------------

/// The machine of a script whose native code is an entry of the native
/// cache with a body for some function, chosen once a run
/// ([`run_function`]): the machine with bodies, with the two things an
/// entry's code needs and a compiled program's does not. Only the run's
/// own machine is this one. A builtin's callback is on one of the first
/// two, and a recording runs on the second ([`lend`]): they find no row
/// of the entry's typed entries, so a typed function runs its bytecode
/// there, and a callback enters an entry's body through
/// [`Native::enter_body`]'s second arm.
struct Late;

impl Tier for Late {
    const BODIED: bool = true;
    const LATE: bool = true;

    fn fast_to_resume(
        m: &mut Machine<'_, Self>,
        proto: &Proto,
        pc: usize,
        base: usize,
        body: &BodyEntry,
    ) -> Result<usize, Fault> {
        m.run_fast_between(proto, pc, base, body)
    }

    fn enter(
        m: &mut Machine<'_, Self>,
        program: &Rc<Program>,
        proto: &Proto,
        base: usize,
        pc: usize,
        body: &BodyEntry,
        at: u32,
    ) -> Result<BodyFlow, Fault> {
        m.enter_body_at(program, proto, base, pc, body, at)
    }

    fn call(
        m: &mut Machine<'_, Self>,
        program: &Rc<Program>,
        proto: &Proto,
        base: usize,
        d: &DecodedInstr,
        of: (usize, usize),
    ) -> Result<Called, Fault> {
        m.call_body(program, proto, base, d, of)
    }

    fn found(_: &mut Machine<'_, Self>, _: &Rc<Program>) -> Result<(), Fault> {
        // The driver carries, at floor 0.
        Ok(())
    }

    fn carry(m: &mut Machine<'_, Self>, program: &Rc<Program>) -> Result<(), Fault> {
        // On this machine's own loop a call would run a typed entry of
        // the cache entry: the recording is of the bytecode.
        lend(m, program)
    }

    fn is_behind(_: &Program) -> bool {
        // It is in whatever build the program has.
        false
    }

    fn over(_: &mut Machine<'_, Self>, _: &Rc<Program>) -> Result<Value, Fault> {
        Err(broken(
            "a machine that is in every build of native code went over",
            Span::default(),
        )
        .into())
    }
}

body_host!(LateHost, Late);
body_host_helpers!(LateHost);
bodied_machine!(Late, LateHost, enter_late);

/// The machine of a script whose entry of the native cache holds typed
/// entries and no body, chosen once a run ([`run_function`]): the
/// plain machine's shape, with the calls of a typed entry in it
/// ([`Machine::call_native`]) and nothing else. There is no body for
/// its loop to look for, so the script's bytecode runs here as a
/// compiled program's without bodies runs on [`Plain`]: a call of one
/// of the script's functions asks for a typed entry, and where the
/// function has none `call_native` is what finds that out. On [`Late`]
/// every instruction of such a script would run the way the machine
/// with bodies runs one, for bodies the entry does not have. As with
/// `Late`, only the run's own machine is this one.
struct LatePlain;

impl Tier for LatePlain {
    const BODIED: bool = false;
    const LATE: bool = true;

    fn fast_to_resume(
        _: &mut Machine<'_, Self>,
        _: &Proto,
        pc: usize,
        _: usize,
        _: &BodyEntry,
    ) -> Result<usize, Fault> {
        // Never asked: the general path runs the instruction.
        Ok(pc)
    }

    fn enter(
        _: &mut Machine<'_, Self>,
        _: &Rc<Program>,
        _: &Proto,
        _: usize,
        pc: usize,
        _: &BodyEntry,
        _: u32,
    ) -> Result<BodyFlow, Fault> {
        // Never asked: the bytecode goes on where it is.
        Ok(BodyFlow::At(pc))
    }

    fn call(
        _: &mut Machine<'_, Self>,
        _: &Rc<Program>,
        _: &Proto,
        _: usize,
        _: &DecodedInstr,
        _: (usize, usize),
    ) -> Result<Called, Fault> {
        // Never asked: the VM makes the call.
        Ok(Called::Not)
    }

    fn found(m: &mut Machine<'_, Self>, program: &Rc<Program>) -> Result<(), Fault> {
        lend(m, program)
    }

    fn carry(m: &mut Machine<'_, Self>, program: &Rc<Program>) -> Result<(), Fault> {
        // Asked by the tests' starts alone: `found` is this machine's door.
        lend(m, program)
    }

    fn is_behind(program: &Program) -> bool {
        // A build with bodies came after one with typed entries alone.
        program.has_bodies.get()
    }

    fn over(m: &mut Machine<'_, Self>, program: &Rc<Program>) -> Result<Value, Fault> {
        go_over::<LatePlain, Late>(m, program)
    }
}
