// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! The standard library: global functions, modules (`fs`, `path`, `json`,
//! `text`, `proc`, `time`, `hash`, `math`, `env`, `csv`, `log`) and the
//! methods available on strings, lists and maps.
//!
//! Every function declares its [`Effect`]; the interpreter refuses
//! world-changing ones outside a `burn` block.

mod chain;
mod cig;
mod core;
pub(crate) mod csv;
mod env;
mod fs;
mod hash;
pub mod json;
mod log;
mod math;
mod methods;
mod order;
mod pass;
mod path;
mod pieces;
pub(crate) mod proc;
mod sorting;
mod text;
mod time;
mod unique;

use crate::diagnostics::Diagnostic;
use crate::syntax::span::Span;
use crate::value::{AloneFn, Builtin, BuiltinFn, Effect, List, Module, Value};
use indexmap::IndexMap;
use std::rc::Rc;

/// Shorthand for a builtin table entry.
pub(crate) const fn b(
    name: &'static str,
    effect: Effect,
    min_args: usize,
    max_args: Option<usize>,
    func: fn(&mut crate::interp::Interp, &[Value], Span) -> Result<Value, Diagnostic>,
) -> Builtin {
    Builtin {
        name,
        effect,
        min_args,
        max_args,
        func: BuiltinFn::With(func),
        calls_back: false,
        repeats: true,
        changes: false,
    }
}

/// The same for one that is given its arguments and nothing else.
pub(crate) const fn alone(
    name: &'static str,
    min_args: usize,
    max_args: Option<usize>,
    func: AloneFn,
) -> Builtin {
    Builtin {
        name,
        effect: Effect::Pure,
        min_args,
        max_args,
        func: BuiltinFn::Alone(func),
        calls_back: false,
        repeats: true,
        changes: false,
    }
}

pub(crate) fn module(
    name: &'static str,
    table: &'static [Builtin],
    consts: &[(&'static str, f64)],
) -> Value {
    let mut items: IndexMap<&'static str, Value> =
        IndexMap::with_capacity(table.len() + consts.len());
    for entry in table {
        // Table names are qualified (`fs.read_text`); the item key is the tail.
        let key = entry.name.rsplit('.').next().unwrap_or(entry.name);
        items.insert(key, Value::Builtin(Rc::new(*entry)));
    }
    for (k, v) in consts {
        items.insert(k, Value::float(*v));
    }
    Value::Module(Rc::new(Module { name, items }))
}

/// Every module of the prelude, in the order it declares them: `each` is
/// called with the module's name, its functions and its constants. The
/// prelude, its names and the builtin catalogue are all read from this one
/// list, so they hold the same modules in the same order. It is a list in
/// code and not a table of pointers: the binary is static-pie, and a table
/// of pointers is settled again at every start (cig-script#306).
#[inline(always)]
fn each_module(mut each: impl FnMut(&'static str, &'static [Builtin], &[(&'static str, f64)])) {
    each("fs", fs::TABLE, &[]);
    each("path", path::TABLE, &[]);
    each("json", json::TABLE, &[]);
    each("text", text::TABLE, &[]);
    each("proc", proc::TABLE, &[]);
    each("time", time::TABLE, &[]);
    each("hash", hash::TABLE, &[]);
    each("cig", cig::TABLE, &[]);
    each("pass", pass::TABLE, &[]);
    each(
        "math",
        math::TABLE,
        &[("pi", std::f64::consts::PI), ("e", std::f64::consts::E)],
    );
    each("env", env::TABLE, &[]);
    each("csv", csv::TABLE, &[]);
    each("log", log::TABLE, &[]);
}

/// How many modules [`each_module`] lists.
const MODULES: usize = 13;

/// Everything visible in every script: the global functions, then the
/// modules. Each call builds the values anew (a module's map of items, a
/// builtin's `Rc`), so a run makes one call, for its interpreter. A caller
/// that wants only the names reads [`prelude_names`] or [`is_prelude_name`],
/// which build no value.
pub fn prelude() -> Vec<(&'static str, Value)> {
    let mut out: Vec<(&'static str, Value)> = Vec::with_capacity(core::GLOBALS.len() + MODULES);
    out.extend(
        core::GLOBALS
            .iter()
            .map(|entry| (entry.name, Value::Builtin(Rc::new(*entry)))),
    );
    each_module(|name, table, consts| out.push((name, module(name, table, consts))));
    out
}

/// The names [`prelude`] declares, in its order, with no value built.
pub fn prelude_names() -> Vec<&'static str> {
    let mut names: Vec<&'static str> = Vec::with_capacity(core::GLOBALS.len() + MODULES);
    names.extend(core::GLOBALS.iter().map(|entry| entry.name));
    each_module(|name, _, _| names.push(name));
    names
}

/// Is `name` one [`prelude`] declares? Some thirty names are compared:
/// nothing is built, hashed or allocated.
pub fn is_prelude_name(name: &str) -> bool {
    let mut found = core::GLOBALS.iter().any(|entry| entry.name == name);
    each_module(|module, _, _| found |= module == name);
    found
}

/// What [`prelude`] declares under a name.
pub enum Named {
    /// A global function.
    Function(&'static Builtin),
    /// A module.
    Module,
}

/// What [`prelude`] declares as `name`, with no value built.
pub fn named(name: &str) -> Option<Named> {
    if let Some(entry) = core::GLOBALS.iter().find(|entry| entry.name == name) {
        return Some(Named::Function(entry));
    }
    is_module(name).then_some(Named::Module)
}

/// Is `name` a module of [`prelude`]'s?
pub fn is_module(name: &str) -> bool {
    let mut found = false;
    each_module(|module, _, _| found |= module == name);
    found
}

/// What a module has under a key.
pub enum Member {
    Function(&'static Builtin),
    Constant,
}

/// What the module `name` has as `key`, with no value built.
pub fn member(name: &str, key: &str) -> Option<Member> {
    let mut found = None;
    each_module(|module, table, consts| {
        if module == name {
            found = table
                .iter()
                .find(|entry| entry.name.rsplit('.').next() == Some(key))
                .map(Member::Function)
                .or_else(|| {
                    let constant = consts.iter().any(|(k, _)| *k == key);
                    constant.then_some(Member::Constant)
                });
        }
    });
    found
}

/// The names of what the module `name` has, in its order; none where there
/// is no such module.
pub fn members(name: &str) -> Vec<&'static str> {
    let mut keys = Vec::new();
    each_module(|module, table, consts| {
        if module == name {
            let functions = table
                .iter()
                .map(|entry| entry.name.rsplit('.').next().unwrap_or(entry.name));
            keys.extend(functions.chain(consts.iter().map(|(k, _)| *k)));
        }
    });
    keys
}

/// Does the function `qualified` (`exit`, `fs.rm`) change the world, so
/// that a script calls it inside a burn?
pub fn needs_burn(qualified: &str) -> bool {
    let function = match qualified.split_once('.') {
        Some((module, key)) => match member(module, key) {
            Some(Member::Function(b)) => Some(b),
            _ => None,
        },
        None => match named(qualified) {
            Some(Named::Function(b)) => Some(b),
            _ => None,
        },
    };
    function.is_some_and(|b| b.effect.needs_burn())
}

/// Where [`builtin_catalogue`] has the builtin `name`. Only the table of
/// its module is looked through.
pub fn builtin_index(name: &str) -> Option<u32> {
    let place = |table: &[Builtin]| table.iter().position(|entry| entry.name == name);
    let Some((of, _)) = name.split_once('.') else {
        return place(core::GLOBALS).map(|at| at as u32);
    };
    let (mut before, mut found) = (core::GLOBALS.len(), None);
    each_module(|module, table, _| {
        if module == of {
            found = place(table).map(|at| (before + at) as u32);
        }
        before += table.len();
    });
    found
}

/// The builtin catalogue a bytecode `callb` indexes (cig-compile#31): the
/// global functions, then each module's functions in the order the
/// prelude declares the modules. An index is valid for the cig it was
/// compiled against; the VM refuses a module naming an index past the
/// end (E1050) when it loads it.
pub fn builtin_catalogue() -> &'static [&'static Builtin] {
    static CATALOGUE: std::sync::OnceLock<Vec<&'static Builtin>> = std::sync::OnceLock::new();
    CATALOGUE.get_or_init(|| {
        let mut all: Vec<&'static Builtin> = core::GLOBALS.iter().collect();
        each_module(|_, table, _| all.extend(table));
        all
    })
}

/// Label for an ad-hoc chain step, for the interpreter.
pub fn chain_label(v: &Value, index: usize) -> String {
    chain::label_for(v, index)
}

/// Method lookup by receiver type: the name matched to its row, no
/// table scanned.
#[inline]
pub fn method(recv: &Value, name: &str) -> Option<&'static Builtin> {
    let (table, row): (&'static [Builtin], usize) = match recv {
        Value::Str(_) => (methods::STR, methods::str_row(name)?),
        Value::List(_) => (methods::LIST, methods::list_row(name)?),
        Value::Map(_) => (methods::MAP, methods::map_row(name)?),
        _ => return None,
    };
    table.get(row)
}

/// Whether the method `name` writes to the list that it's called on: the others give a list of
/// their own. Nothing is said where a method of that name, a list's or a text's, may run a function
/// of the script's.
pub fn writes_by_a_method(name: &str) -> Option<bool> {
    let list = methods::list_row(name).and_then(|row| methods::LIST.get(row));
    let text = methods::str_row(name).and_then(|row| methods::STR.get(row));
    let calls_back = [list, text].into_iter().flatten().any(|b| b.calls_back);
    let writes = matches!(name, "push" | "pop" | "insert" | "remove" | "extend");
    (!calls_back).then_some(writes)
}

/// The receiver types that have methods, as a call site keeps them. A site that
/// calls a map's own function keeps its place in the map there instead, and
/// those are the numbers below [`FIRST_SLOT`]: no place reads as a method.
const SLOT_STR: u32 = 0x8001;
const SLOT_LIST: u32 = 0x8002;
const SLOT_MAP: u32 = 0x8003;

/// Every number that [`method_slot`] gives is at least this.
pub const FIRST_SLOT: u32 = SLOT_STR << 16;

/// [`method_slot`] of a list's `push`, which the VM runs without a call where it adds
/// one item.
pub const LIST_PUSH: u32 = SLOT_LIST << 16 | methods::PUSH_ROW;

fn slot_kind(recv: &Value) -> Option<(u32, &'static [Builtin])> {
    match recv {
        Value::Str(_) => Some((SLOT_STR, methods::STR)),
        Value::List(_) => Some((SLOT_LIST, methods::LIST)),
        Value::Map(_) => Some((SLOT_MAP, methods::MAP)),
        _ => None,
    }
}

/// Where [`method`] finds `name` on `recv`, as one number a call site can
/// keep (the receiver's type and the method's row, never 0); `None` when
/// it finds nothing. Never inlined: it runs on a `callm`'s general path,
/// whose frame stays small.
#[inline(never)]
pub fn method_slot(recv: &Value, name: &str) -> Option<u32> {
    let (kind, _) = slot_kind(recv)?;
    let row = match kind {
        SLOT_STR => methods::str_row(name)?,
        SLOT_LIST => methods::list_row(name)?,
        _ => methods::map_row(name)?,
    };
    Some((kind << 16) | u32::try_from(row).ok()?)
}

/// The method a slot from [`method_slot`] names, when `recv` is of the
/// type it was taken for; `None` otherwise (and for 0, no slot).
#[inline]
pub fn method_at(recv: &Value, slot: u32) -> Option<&'static Builtin> {
    let (kind, table) = slot_kind(recv)?;
    if slot >> 16 != kind {
        return None;
    }
    table.get((slot & 0xFFFF) as usize)
}

/// A call of a builtin that is given its arguments and nothing else ([`BuiltinFn::Alone`]),
/// as machine code makes it with no frame (`cig_native::Helpers::builtin`): whoever makes
/// the code asks for it here, and the runtime finds it again by its number.
///
/// A method goes by its name. What it is called on often shows when the code runs, so the
/// number has its row for a text, for a list and for a map, a byte for each: one more than
/// the row, and zero where that kind has no such method, or one that is called another way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Alone(u32);

/// In an [`Alone`]'s number: the rest is a function's place in [`builtin_catalogue`].
const FUNCTION: u32 = 1 << 31;

/// In an [`Alone`]'s number: a text is put together from parts, and the rest says from which
/// ([`Parts`]).
const TEXT: u32 = 1 << 30;

/// Under [`TEXT`]: from this bit on lies the function's number, and below it the list's.
const OF_FUNCTION: u32 = 15;

/// What a text is put together from that machine code asks for ([`Alone::text`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Parts {
    /// The arguments, one after another.
    All,
    /// The operands of a list of a function's: its number and the list's. The registers among
    /// them are the arguments, in their order, and the runtime has the constants.
    List(usize, usize),
}

/// Both say that a text gets longer by such parts, and that it's the first argument.
const LONGER: u32 = cig_native::layout::BUILTIN_GROWS;
const _: () = assert!(LONGER == FUNCTION | TEXT);

/// The parts of the text that machine code asks for by this number. `None` for a builtin's.
#[inline(always)]
pub(crate) fn parts_by_their_number(which: u32) -> Option<Parts> {
    (which & LONGER == TEXT).then(|| parts_of(which))
}

/// The same of a text that gets longer by them ([`Alone::behind_another`]).
#[inline(always)]
pub(crate) fn parts_behind_another(which: u32) -> Option<Parts> {
    (which & LONGER == LONGER).then(|| parts_of(which))
}

#[inline(always)]
fn parts_of(which: u32) -> Parts {
    let of = which & (TEXT - 1);
    if of == TEXT - 1 {
        return Parts::All;
    }
    let list = of & ((1 << OF_FUNCTION) - 1);
    Parts::List((of >> OF_FUNCTION) as usize, list as usize)
}

impl Alone {
    /// The function at `index` of [`builtin_catalogue`], called with `n` arguments.
    pub fn function(index: u32, n: usize) -> Option<Alone> {
        let b = builtin_catalogue().get(index as usize)?;
        (b.is_alone() && b.arity_ok(n)).then_some(Alone(FUNCTION | index))
    }

    /// The method `name`, called with `n` values: what it is called on is the first.
    pub fn method(name: &str, n: usize) -> Option<Alone> {
        let row = |table: &[Builtin], row: Option<usize>| {
            let at = row.filter(|row| {
                let b = table.get(*row);
                b.is_some_and(|b| b.is_alone() && b.arity_ok(n))
            });
            at.map_or(0, |row| row as u32 + 1)
        };
        let (of_a_text, of_a_list) = (methods::str_row(name), methods::list_row(name));
        let all = row(methods::STR, of_a_text)
            | row(methods::LIST, of_a_list) << 8
            | row(methods::MAP, methods::map_row(name)) << 16;
        (all != 0).then_some(Alone(all))
    }

    /// The text that the arguments make, one after another (`interp`).
    pub const TEXT_OF_ALL: Alone = Alone(TEXT | (TEXT - 1));

    /// The text that the operands of list `list` of function `func` make (`interp.l`): the
    /// registers among them are the arguments, in their order. `None` where the numbers are
    /// too large for one.
    pub fn text(func: u32, list: u32) -> Option<Alone> {
        let most = (1 << OF_FUNCTION) - 1;
        (func < most && list <= most).then_some(Alone(TEXT | func << OF_FUNCTION | list))
    }

    /// This text not by itself but behind another one, which is handed over as the first
    /// argument ([`cig_native::layout::BUILTIN_GROWS`]). `None` for a builtin or a method.
    pub fn behind_another(self) -> Option<Alone> {
        (self.0 & LONGER == TEXT).then_some(Alone(self.0 | LONGER))
    }

    /// What machine code says for it.
    pub fn number(self) -> u32 {
        self.0
    }

    /// The builtin that is called where the first argument is of the kind with this tag
    /// ([`mod@cig_native::value`]). `None` where a method is called on a kind that has none
    /// which is called so, and for a text that is put together.
    #[inline]
    pub fn on(self, tag: u8) -> Option<&'static Builtin> {
        if self.0 & TEXT != 0 {
            return None;
        }
        if self.0 & FUNCTION != 0 {
            let at = (self.0 & !FUNCTION) as usize;
            return builtin_catalogue().get(at).copied();
        }
        let (table, row) = match tag {
            cig_native::value::STR => (methods::STR, self.0),
            cig_native::value::LIST => (methods::LIST, self.0 >> 8),
            cig_native::value::MAP => (methods::MAP, self.0 >> 16),
            _ => return None,
        };
        table.get(((row & 0xFF) as usize).checked_sub(1)?)
    }
}

/// What each value of `list` says ([`Value::said`]): the words of a command.
pub(crate) fn each_said(list: &List, s: Span) -> Result<Vec<String>, Diagnostic> {
    list.items().iter().map(|v| v.said(s)).collect()
}

/// The function that machine code calls by this number with these arguments
/// ([`Alone::number`]). `None` where there is none, and for a map that has something to call
/// under the method's name: that is called instead, and it needs a frame.
#[inline]
pub(crate) fn alone_by_its_number(which: u32, args: &[Value]) -> Option<AloneFn> {
    let first = args.first().unwrap_or(&Value::Null);
    let b = Alone(which).on(first.tag())?;
    if let (0, Value::Map(map)) = (which & FUNCTION, first) {
        let map = map.try_borrow().ok()?;
        let own = map.under_a_methods_name(b.name.strip_prefix("map.")?);
        if matches!(own, Some(Value::Func(_) | Value::Builtin(_))) {
            return None;
        }
    }
    match b.func {
        BuiltinFn::Alone(f) => Some(f),
        BuiltinFn::With(_) => None,
    }
}

pub fn method_names(recv: &Value) -> impl Iterator<Item = &'static str> {
    let table: &'static [Builtin] = match recv {
        Value::Str(_) => methods::STR,
        Value::List(_) => methods::LIST,
        Value::Map(_) => methods::MAP,
        _ => &[],
    };
    table
        .iter()
        .map(|m| m.name.rsplit('.').next().unwrap_or(m.name))
}

/// One line of the library catalogue: name, effect, min and max arity.
pub type CatalogueRow = (&'static str, Effect, usize, Option<usize>);

/// The complete surface, for `cig language` and the docs: the global
/// functions, each module of the prelude in the order it declares them,
/// then the methods. The modules are read from [`each_module`], the list
/// the prelude is built from, so a module cannot be in one and not the
/// other (`pass` was, from 1.20.0 to 1.25.0).
pub fn catalogue() -> Vec<(&'static str, Vec<CatalogueRow>)> {
    fn rows(t: &'static [Builtin]) -> Vec<CatalogueRow> {
        t.iter()
            .map(|b| (b.name, b.effect, b.min_args, b.max_args))
            .collect()
    }
    let mut all = Vec::with_capacity(1 + MODULES + 3);
    all.push(("globals", rows(core::GLOBALS)));
    each_module(|name, table, _| all.push((name, rows(table))));
    all.push(("string methods", rows(methods::STR)));
    all.push(("list methods", rows(methods::LIST)));
    all.push(("map methods", rows(methods::MAP)));
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::burn::{Kernel, Mode};
    use crate::interp::Interp;
    use crate::syntax::span::Span;

    fn receivers() -> [(Value, &'static [Builtin]); 3] {
        [
            (Value::str(""), methods::STR),
            (Value::list(Vec::new()), methods::LIST),
            (Value::map(IndexMap::new()), methods::MAP),
        ]
    }

    /// A bound that is a NaN is an error of the script, as bounds the wrong way
    /// round are, and no crash of cig. What is held between them may be one.
    #[test]
    fn a_clamp_to_no_range_is_an_error() {
        let clamp = builtin_catalogue().iter().find(|b| b.name == "math.clamp");
        let clamp = clamp.expect("math.clamp");
        let mut interp = Interp::new(Kernel::ephemeral(Mode::Run));
        let mut said = |args: [f64; 3]| {
            let args = args.map(Value::float);
            match clamp.run(&mut interp, &args, Span::default()) {
                Ok(v) => v.repr(),
                Err(e) => e.message,
            }
        };
        let nan = f64::NAN;
        for bounds in [[1.0, nan, 2.0], [1.0, 2.0, nan], [1.0, nan, nan]] {
            assert_eq!(said(bounds), "math.clamp: a bound is not a number");
        }
        let round = "math.clamp: low bound is above high bound";
        assert_eq!(said([1.0, 3.0, 2.0]), round);
        assert_eq!(
            (said([nan, 1.0, 2.0]), said([9.0, 1.0, 2.0])),
            ("nan".into(), "2.0".into())
        );
        let infinite = [5.0, f64::NEG_INFINITY, f64::INFINITY];
        assert_eq!(said(infinite), "5.0");
    }

    #[test]
    fn every_method_row_is_found_by_its_name() {
        for (recv, table) in receivers() {
            for row in table {
                let tail = row.name.rsplit('.').next().unwrap_or(row.name);
                let found = method(&recv, tail).unwrap_or_else(|| panic!("{} not found", row.name));
                assert!(
                    std::ptr::eq(found, row),
                    "{} found {}",
                    row.name,
                    found.name
                );
                let slot = method_slot(&recv, tail).expect("a slot");
                assert!(slot >= FIRST_SLOT);
                assert!(std::ptr::eq(method_at(&recv, slot).expect("its row"), row));
                // A slot taken for one type names nothing on another.
                for (other, _) in receivers() {
                    if other.type_name() != recv.type_name() {
                        assert!(method_at(&other, slot).is_none(), "{}", row.name);
                    }
                }
            }
            assert_eq!(method_names(&recv).count(), table.len());
        }
        assert!(method(&Value::str(""), "push").is_none());
        assert!(method(&Value::Int(1), "len").is_none());
        assert!(method_slot(&Value::Null, "len").is_none());
        assert!(method_at(&Value::str(""), 0).is_none());
    }

    /// What is found with no value built is what the prelude builds.
    #[test]
    fn names_members_and_places_are_found_as_the_prelude_and_the_catalogue_have_them() {
        for (name, value) in prelude() {
            match (&value, named(name)) {
                (Value::Builtin(b), Some(Named::Function(found))) => {
                    assert_eq!((b.name, b.effect), (found.name, found.effect));
                    assert_eq!(needs_burn(name), b.effect.needs_burn(), "{name}");
                    assert!(member(name, name).is_none(), "{name}");
                    assert!(!is_module(name) && members(name).is_empty(), "{name}");
                }
                (Value::Module(m), Some(Named::Module)) => {
                    assert!(is_module(name) && !needs_burn(name), "{name}");
                    let keys: Vec<&str> = m.items.keys().copied().collect();
                    assert_eq!(members(name), keys);
                    for (key, item) in &m.items {
                        let qualified = format!("{name}.{key}");
                        match (item, member(name, key)) {
                            (Value::Builtin(b), Some(Member::Function(found))) => {
                                assert_eq!((b.name, b.effect), (found.name, found.effect));
                                assert_eq!(needs_burn(&qualified), b.effect.needs_burn());
                            }
                            (Value::Float(_), Some(Member::Constant)) => {
                                assert!(!needs_burn(&qualified), "{qualified}");
                            }
                            _ => panic!("{name}.{key}"),
                        }
                    }
                    for none in ["", "no_such_member", "fs.read_text"] {
                        assert!(member(name, none).is_none(), "{name}.{none}");
                    }
                }
                _ => panic!("{name}"),
            }
        }
        for none in ["", "args", "fs.read_text", "no_such_name"] {
            assert!(named(none).is_none() && !needs_burn(none), "{none}");
            assert!(member(none, "read_text").is_none(), "{none}");
        }
        for (at, b) in builtin_catalogue().iter().enumerate() {
            assert_eq!(builtin_index(b.name), Some(at as u32), "{}", b.name);
        }
        for none in [
            "",
            ".",
            "fs",
            "fs.",
            ".len",
            "math.pi",
            "fs.read_text.x",
            "x.len",
        ] {
            assert_eq!(builtin_index(none), None, "{none}");
        }
    }

    /// `cig language` and the docs list what a script can call: every
    /// function the prelude declares, in its order, under its module, and
    /// after them the methods of the three kinds of value that have any.
    #[test]
    fn the_catalogue_lists_every_function_of_the_prelude_and_every_method() {
        let listed = catalogue();
        let groups: Vec<&str> = listed.iter().map(|(group, _)| *group).collect();
        assert_eq!(
            groups,
            [
                "globals",
                "fs",
                "path",
                "json",
                "text",
                "proc",
                "time",
                "hash",
                "cig",
                "pass",
                "math",
                "env",
                "csv",
                "log",
                "string methods",
                "list methods",
                "map methods",
            ]
        );
        // The functions are the ones a bytecode `callb` indexes, in order.
        let functions: Vec<&str> = listed
            .iter()
            .filter(|(group, _)| !group.ends_with(" methods"))
            .flat_map(|(_, rows)| rows.iter().map(|(name, ..)| *name))
            .collect();
        let callable: Vec<&str> = builtin_catalogue().iter().map(|b| b.name).collect();
        assert_eq!(functions, callable);
        // A module's functions are under its name, and it has some.
        let mut modules = 0;
        each_module(|module, table, _| {
            modules += 1;
            let (_, rows) = listed
                .iter()
                .find(|(group, _)| *group == module)
                .unwrap_or_else(|| panic!("the catalogue has no group for the module `{module}`"));
            assert_eq!(rows.len(), table.len(), "{module}");
            assert!(!rows.is_empty(), "{module}");
            for (name, ..) in rows {
                assert!(
                    name.strip_prefix(module)
                        .is_some_and(|rest| rest.starts_with('.')),
                    "`{name}` is listed under `{module}`"
                );
            }
        });
        assert_eq!(modules, MODULES);
        for ((_, rows), table) in
            listed[1 + MODULES..]
                .iter()
                .zip([methods::STR, methods::LIST, methods::MAP])
        {
            let names: Vec<&str> = rows.iter().map(|(name, ..)| *name).collect();
            let want: Vec<&str> = table.iter().map(|b| b.name).collect();
            assert_eq!(names, want);
        }
    }

    /// What every script sees in its outermost scope: these names, in this
    /// order. The interpreter builds their values, and the VM's loader and
    /// `cig check` read the same names: all from one list.
    #[test]
    fn the_prelude_declares_these_names_in_this_order_and_its_names_are_read_without_building_it() {
        let want = [
            "len", "str", "repr", "int", "float", "bool", "type_of", "range", "keys", "values",
            "entries", "assert", "exit", "stdin", "light", "fs", "path", "json", "text", "proc",
            "time", "hash", "cig", "pass", "math", "env", "csv", "log",
        ];
        let built = prelude();
        let names: Vec<&str> = built.iter().map(|(name, _)| *name).collect();
        assert_eq!(names, want);
        assert_eq!(prelude_names(), want);
        assert_eq!(want.len(), core::GLOBALS.len() + MODULES);
        // A global is its builtin and a module carries its own name; the
        // builtins they hold, in order, are the catalogue a `callb` indexes.
        let mut held: Vec<&str> = Vec::new();
        for (name, value) in &built {
            assert!(is_prelude_name(name), "{name}");
            match value {
                Value::Builtin(b) => {
                    assert_eq!(b.name, *name);
                    held.push(b.name);
                }
                Value::Module(m) => {
                    assert_eq!(m.name, *name);
                    for (key, item) in &m.items {
                        if let Value::Builtin(b) = item {
                            assert_eq!(b.name, format!("{name}.{key}"));
                            held.push(b.name);
                        }
                    }
                }
                other => panic!("{name} is a {}", other.type_name()),
            }
        }
        let catalogue: Vec<&str> = builtin_catalogue().iter().map(|b| b.name).collect();
        assert_eq!(held, catalogue);
        // A module's constants follow its functions: `math` alone has any.
        let Some((_, Value::Module(math))) = built.iter().find(|(name, _)| *name == "math") else {
            panic!("math is a module")
        };
        let tail: Vec<String> = math
            .items
            .iter()
            .skip(math::TABLE.len())
            .map(|(key, value)| format!("{key}={}", value.repr()))
            .collect();
        assert_eq!(
            tail,
            [
                format!("pi={}", Value::float(std::f64::consts::PI).repr()),
                format!("e={}", Value::float(std::f64::consts::E).repr()),
            ]
        );
        // `args` is the interpreter's own, declared when a script is given
        // its arguments; a module's item is not a name of the prelude.
        for name in ["args", "", "Len", "lenn", "fs.read_text", "read_text", "pi"] {
            assert!(!is_prelude_name(name), "{name:?}");
        }
    }

    #[test]
    fn an_unknown_method_is_e404_with_its_hint() {
        let mut i = Interp::new(Kernel::ephemeral(Mode::Run));
        let e = i
            .call_method(&[Value::str("abc")], "uper", Span::default())
            .err()
            .expect("E404");
        assert_eq!(e.code, "E404");
        assert_eq!(e.message, "string has no method `uper`");
        assert_eq!(e.hint.as_deref(), Some("did you mean `.upper()`?"));
        let e = i
            .call_method(&[Value::list(Vec::new())], "push", Span::default())
            .err()
            .expect("arity");
        assert_eq!(e.message, ".push() expects at least 2 arguments, got 1");
    }

    #[test]
    fn exactly_the_builtins_that_call_a_script_function_are_marked() {
        let mut marked: Vec<&str> = builtin_catalogue()
            .iter()
            .chain(
                methods::STR
                    .iter()
                    .chain(methods::LIST)
                    .chain(methods::MAP)
                    .collect::<Vec<_>>()
                    .iter(),
            )
            .filter(|b| b.calls_back)
            .map(|b| b.name)
            .collect();
        marked.sort_unstable();
        assert_eq!(
            marked,
            [
                "light",
                "list.all",
                "list.any",
                "list.each",
                "list.filter",
                "list.find",
                "list.map",
                "list.reduce",
                "list.sort_by",
                "pass.issue",
                "pass.memo",
            ]
        );
    }

    /// The six bulk built-ins of #255. Every one pure, present on both
    /// engines (same Rust code), and under the error rules their
    /// siblings keep.
    #[test]
    fn list_repeat_builds_a_new_list_n_copies_long_and_refuses_a_negative_count_as_string_repeat_does(
    ) {
        let mut i = Interp::new(Kernel::ephemeral(Mode::Run));
        let list = Value::list(vec![Value::Int(1), Value::Int(2)]);
        let out = i
            .call_method(&[list.clone(), Value::Int(3)], "repeat", Span::default())
            .expect("repeat");
        assert_eq!(out.repr(), "[1, 2, 1, 2, 1, 2]");
        // Zero is a new, empty list.
        let empty = i
            .call_method(&[list.clone(), Value::Int(0)], "repeat", Span::default())
            .expect("repeat 0");
        assert_eq!(empty.repr(), "[]");
        // A negative count is the same message the string's repeat gives.
        let neg = i
            .call_method(&[list, Value::Int(-1)], "repeat", Span::default())
            .err()
            .expect("negative");
        assert_eq!(neg.message, "repeat: count cannot be negative");
    }

    #[test]
    fn list_counts_tallies_each_value_in_first_seen_order_and_refuses_a_non_key_element() {
        let mut i = Interp::new(Kernel::ephemeral(Mode::Run));
        let list = Value::list(vec![
            Value::str("a"),
            Value::str("b"),
            Value::str("a"),
            Value::Int(1),
            Value::str("a"),
        ]);
        let out = i
            .call_method(&[list], "counts", Span::default())
            .expect("counts");
        assert_eq!(out.repr(), "{a: 3, b: 1, \"1\": 1}");
        // A list with a non-string, non-int element is the existing
        // type error for a map key.
        let bad = Value::list(vec![Value::str("a"), Value::bool(true)]);
        let err = i
            .call_method(&[bad], "counts", Span::default())
            .err()
            .expect("non-key");
        assert_eq!(err.kind, crate::diagnostics::Kind::Type);
        assert!(
            err.message.contains("map keys must be strings"),
            "{}",
            err.message
        );
    }

    #[test]
    fn map_inc_adds_one_or_by_in_one_lookup_creating_the_entry_at_zero_first() {
        let mut i = Interp::new(Kernel::ephemeral(Mode::Run));
        let m = Value::map(IndexMap::new());
        // A missing entry: the new value is 1 and the map carries it.
        let one = i
            .call_method(&[m.clone(), Value::str("a")], "inc", Span::default())
            .expect("inc");
        assert_eq!(one.repr(), "1");
        // A second inc: the same key, the entry at 2 now.
        let two = i
            .call_method(
                &[m.clone(), Value::str("a"), Value::Int(1)],
                "inc",
                Span::default(),
            )
            .expect("inc 2");
        assert_eq!(two.repr(), "2");
        // `by` of a float tips the entry to a float.
        let two_half = i
            .call_method(
                &[m.clone(), Value::str("a"), Value::float(0.5)],
                "inc",
                Span::default(),
            )
            .expect("inc float");
        assert_eq!(two_half.repr(), "2.5");
        assert_eq!(m.display(), "{a: 2.5}");
        // Insertion order: a new key goes at the end.
        i.call_method(
            &[m.clone(), Value::str("b"), Value::Int(3)],
            "inc",
            Span::default(),
        )
        .expect("inc b");
        assert_eq!(m.display(), "{a: 2.5, b: 3}");
        // A non-number entry is a type error; the entry stays.
        let m2 = {
            let mut map = IndexMap::new();
            map.insert("k".to_string(), Value::str("hello"));
            Value::map(map)
        };
        let err = i
            .call_method(&[m2.clone(), Value::str("k")], "inc", Span::default())
            .err()
            .expect("non-number");
        assert_eq!(err.kind, crate::diagnostics::Kind::Type);
        assert!(
            err.message
                .contains("the entry at \"k\" is string, not a number"),
            "{}",
            err.message
        );
    }

    /// Machine code keeps where a list's items lie over every builtin that says it changes nothing,
    /// and a loop walks the list itself over them. So none of them may make a list whose items lie
    /// as such one of values, whatever it's given and wherever it stops.
    #[test]
    fn a_builtin_that_changes_nothing_leaves_lists_of_numbers_as_they_lie() {
        let mut i = Interp::new(Kernel::ephemeral(Mode::Run));
        let list = |items: &[Value]| Value::list(items.to_vec());
        let numbers = [
            list(&[3, 1, 2, 1].map(Value::Int)),
            list(&[2.5, -0.0, 1.0].map(Value::float)),
            list(&[true, false, true].map(Value::bool)),
            list(&[Value::Int(7)]),
        ];
        let mut record = IndexMap::new();
        record.insert("a".to_string(), numbers[0].clone());
        record.insert("b".to_string(), numbers[1].clone());
        let mut given = numbers.to_vec();
        given.extend([
            list(&["b", "a"].map(Value::str)),
            list(&numbers),
            list(&[]),
            Value::map(record),
            Value::Int(1),
            Value::Int(-1),
            Value::float(1.5),
            Value::str("a"),
            Value::str(", "),
            Value::Null,
        ]);
        let shown: Vec<String> = given.iter().map(Value::repr).collect();
        let before = crate::held::MADE_PLAIN.with(std::cell::Cell::get);
        let methods = [methods::STR, methods::LIST, methods::MAP];
        let all = builtin_catalogue().iter().copied();
        let all = all.chain(methods.into_iter().flatten());
        let mut asked = 0;
        for b in all.filter(|b| b.effect == Effect::Pure && !b.changes && !b.calls_back) {
            for many in b.min_args..=b.max_args.unwrap_or(3).min(3) {
                for which in 0..given.len().pow(many as u32) {
                    let of = |at: u32| which / given.len().pow(at) % given.len();
                    let args: Vec<Value> =
                        (0..many as u32).map(|at| given[of(at)].clone()).collect();
                    let _ = b.run(&mut i, &args, Span::default());
                    let now = crate::held::MADE_PLAIN.with(std::cell::Cell::get);
                    let told = || args.iter().map(Value::repr).collect::<Vec<_>>();
                    assert_eq!(now, before, "{} {:?}", b.name, told());
                    asked += 1;
                }
            }
        }
        assert!(asked > 50_000, "{asked}");
        assert_eq!(given.iter().map(Value::repr).collect::<Vec<_>>(), shown);
        for list in &numbers {
            assert!(matches!(list, Value::List(list) if list.is_of_numbers()));
        }
    }

    #[test]
    fn the_bulk_built_ins_fail_as_their_siblings_do_at_their_edges() {
        let mut i = Interp::new(Kernel::ephemeral(Mode::Run));
        let mut call = |args: &[Value], name: &str| i.call_method(args, name, Span::default());
        let list = |items: Vec<Value>| Value::list(items);
        // `repeat`: an empty list or no copies is an empty list at once,
        // whatever the count; a list too large to build is the ceiling's
        // error before anything is built; the count is an int.
        let empty = call(&[list(vec![]), Value::Int(i64::MAX)], "repeat").expect("empty");
        assert_eq!(empty.repr(), "[]");
        let huge = call(&[list(vec![Value::Int(1)]), Value::Int(i64::MAX)], "repeat")
            .err()
            .expect("past the ceiling");
        assert_eq!(huge.code, "E514", "{}", huge.message);
        assert!(call(&[list(vec![Value::Int(1)]), Value::str("2")], "repeat").is_err());
        // A copy shares what its elements share: the inner list is one list.
        let inner = list(vec![Value::Int(0)]);
        let twice = call(&[list(vec![inner.clone()]), Value::Int(2)], "repeat").expect("repeat");
        call(&[inner, Value::Int(9)], "push").expect("push");
        assert_eq!(twice.repr(), "[[0, 9], [0, 9]]");
        // `counts`: an int and the string of it are one key, as they are
        // for any map; a float is no key.
        let both = call(&[list(vec![Value::str("1"), Value::Int(1)])], "counts").expect("counts");
        assert_eq!(both.repr(), "{\"1\": 2}");
        assert!(call(&[list(vec![Value::float(1.5)])], "counts").is_err());
        assert_eq!(call(&[list(vec![])], "counts").expect("empty").repr(), "{}");
        // `inc`: the key is a string and `by` a number, checked before
        // anything is written; an int that would overflow is `+`'s error
        // and leaves the entry as it was.
        let m = Value::map(IndexMap::new());
        let no_key = call(&[m.clone(), Value::Int(1)], "inc")
            .err()
            .expect("a string key");
        assert_eq!(no_key.kind, crate::diagnostics::Kind::Type);
        let bad_by = call(&[m.clone(), Value::str("a"), Value::str("x")], "inc")
            .err()
            .expect("a number");
        assert_eq!(bad_by.code, "E402", "{}", bad_by.message);
        assert_eq!(m.display(), "{}", "nothing was written");
        call(&[m.clone(), Value::str("a"), Value::Int(i64::MAX)], "inc").expect("inc");
        let over = call(&[m.clone(), Value::str("a"), Value::Int(1)], "inc")
            .err()
            .expect("overflow");
        assert_eq!(over.code, "E503", "{}", over.message);
        assert_eq!(m.display(), format!("{{a: {}}}", i64::MAX));
        let half = call(&[m.clone(), Value::str("b"), Value::float(0.5)], "inc").expect("inc");
        assert_eq!(half.repr(), "0.5");
        // `count`: equality is `==`'s, so a NaN equals nothing, and a
        // list or a map is counted by what it holds.
        let nan = Value::float(f64::NAN);
        assert_eq!(
            call(&[list(vec![nan.clone()]), nan], "count")
                .expect("count")
                .repr(),
            "0"
        );
        let pair = || list(vec![Value::Int(1), Value::Int(2)]);
        assert_eq!(
            call(&[list(vec![pair(), pair(), list(vec![])]), pair()], "count")
                .expect("count")
                .repr(),
            "2"
        );
        // A string's `count` takes a string.
        assert!(call(&[Value::str("aaa"), Value::Int(1)], "count").is_err());
        // `extend` takes a list, and a list held under two names is one list.
        assert!(call(&[list(vec![]), Value::str("ab")], "extend").is_err());
        let xs = list(vec![Value::Int(1)]);
        let alias = xs.clone();
        call(&[xs.clone(), alias], "extend").expect("extend");
        call(&[xs.clone(), list(vec![Value::Int(7)])], "extend").expect("extend");
        assert_eq!(xs.repr(), "[1, 1, 7]");
    }

    #[test]
    fn list_count_counts_by_equality_as_contains_does() {
        let mut i = Interp::new(Kernel::ephemeral(Mode::Run));
        let list = Value::list(vec![
            Value::Int(1),
            Value::Int(2),
            Value::Int(1),
            Value::float(1.0), // equals 1
            Value::str("1"),   // not equal
        ]);
        let out = i
            .call_method(&[list.clone(), Value::Int(1)], "count", Span::default())
            .expect("count");
        assert_eq!(out.repr(), "3");
        let none = i
            .call_method(&[list, Value::Int(99)], "count", Span::default())
            .expect("none");
        assert_eq!(none.repr(), "0");
    }

    #[test]
    fn a_list_contains_what_equals_one_of_its_items() {
        let mut i = Interp::new(Kernel::ephemeral(Mode::Run));
        let inner = Value::list(vec![Value::Int(7)]);
        let list = Value::list(vec![
            Value::Int(1),
            Value::Int(2),
            Value::float(3.0),
            Value::str("4"),
            inner.clone(),
            Value::Null,
        ]);
        let mut has = |wanted: Value| {
            i.call_method(&[list.clone(), wanted], "contains", Span::default())
                .expect("contains")
                .repr()
        };
        // An int among ints, first, later and not at all.
        assert_eq!(has(Value::Int(1)), "true");
        assert_eq!(has(Value::Int(2)), "true");
        assert_eq!(has(Value::Int(5)), "false");
        // Numbers compare by value, whichever kind each is.
        assert_eq!(has(Value::float(2.0)), "true");
        assert_eq!(has(Value::Int(3)), "true");
        assert_eq!(has(Value::float(2.5)), "false");
        // A string is no number, a list is found by what it holds.
        assert_eq!(has(Value::Int(4)), "false");
        assert_eq!(has(Value::str("4")), "true");
        assert_eq!(has(Value::list(vec![Value::Int(7)])), "true");
        assert_eq!(has(Value::list(vec![Value::Int(8)])), "false");
        assert_eq!(has(Value::Null), "true");
        assert_eq!(has(Value::bool(false)), "false");
        let mut none = Interp::new(Kernel::ephemeral(Mode::Run));
        let empty = none
            .call_method(
                &[Value::list(Vec::new()), Value::Int(1)],
                "contains",
                Span::default(),
            )
            .expect("contains");
        assert_eq!(empty.repr(), "false");
    }

    #[test]
    fn string_count_counts_non_overlapping_matches_and_empty_sub_is_zero() {
        let mut i = Interp::new(Kernel::ephemeral(Mode::Run));
        let out = i
            .call_method(
                &[Value::str("abababab"), Value::str("ab")],
                "count",
                Span::default(),
            )
            .expect("count");
        assert_eq!(out.repr(), "4");
        // Non-overlapping: "aaaa".count("aa") = 2, not 3.
        let ov = i
            .call_method(
                &[Value::str("aaaa"), Value::str("aa")],
                "count",
                Span::default(),
            )
            .expect("non-overlapping");
        assert_eq!(ov.repr(), "2");
        // Empty sub: documented as 0.
        let empty = i
            .call_method(
                &[Value::str("abc"), Value::str("")],
                "count",
                Span::default(),
            )
            .expect("empty");
        assert_eq!(empty.repr(), "0");
    }

    #[test]
    fn list_extend_appends_in_place_and_works_on_itself() {
        let mut i = Interp::new(Kernel::ephemeral(Mode::Run));
        let xs = Value::list(vec![Value::Int(1), Value::Int(2)]);
        let ys = Value::list(vec![Value::Int(3), Value::Int(4)]);
        let returned = i
            .call_method(&[xs.clone(), ys.clone()], "extend", Span::default())
            .expect("extend");
        // Returns the receiver (as `push` does).
        assert_eq!(returned.repr(), "[1, 2, 3, 4]");
        assert_eq!(xs.repr(), "[1, 2, 3, 4]");
        // `ys` is untouched.
        assert_eq!(ys.repr(), "[3, 4]");
        // `xs.extend(xs)` doubles `xs` without panicking.
        let xs2 = Value::list(vec![Value::Int(1), Value::Int(2), Value::Int(3)]);
        i.call_method(&[xs2.clone(), xs2.clone()], "extend", Span::default())
            .expect("self");
        assert_eq!(xs2.repr(), "[1, 2, 3, 1, 2, 3]");
    }

    #[test]
    fn join_writes_each_item_as_display_does() {
        let mut i = Interp::new(Kernel::ephemeral(Mode::Run));
        let items = Value::list(vec![
            Value::str("a"),
            Value::Int(-12),
            Value::float(2.0),
            Value::Null,
            Value::list(vec![Value::str("q")]),
        ]);
        let join = method(&items, "join").expect("join");
        let with = join.run(&mut i, &[items.clone(), Value::str(", ")], Span::default());
        assert_eq!(
            with.ok().map(|v| v.display()).as_deref(),
            Some("a, -12, 2.0, null, [\"q\"]")
        );
        let bare = join.run(&mut i, &[items], Span::default());
        assert_eq!(
            bare.ok().map(|v| v.display()).as_deref(),
            Some("a-122.0null[\"q\"]")
        );
    }

    #[test]
    fn a_slice_is_the_characters_between_its_bounds_whatever_the_text() {
        // Against the slice as it was made before: the characters in a
        // list, the bounds from the end and clamped, the part collected.
        let old = |text: &str, start: i64, end: Option<i64>| -> String {
            let chars: Vec<char> = text.chars().collect();
            let len = chars.len() as i64;
            let norm = |i: i64| (if i < 0 { len + i } else { i }).clamp(0, len) as usize;
            let from = norm(start);
            let to = end.map_or(chars.len(), norm).max(from);
            chars[from..to].iter().collect()
        };
        let mut i = Interp::new(Kernel::ephemeral(Mode::Run));
        let texts = [
            "",
            "a",
            "abcdef",
            "\u{e9}",
            "a\u{e9}\u{1f600}z",
            "\u{1f600}\u{1f600}",
            "ab\u{e9}",
            "\u{e9}ab",
        ];
        let mut cut = 0;
        for text in texts {
            let whole = Value::str(text);
            let Value::Str(own) = &whole else {
                unreachable!()
            };
            let n = text.chars().count() as i64;
            for start in -n - 2..=n + 2 {
                let ends = (-n - 2..=n + 2).map(Some).chain([None]);
                for end in ends {
                    let mut argv = vec![whole.clone(), Value::Int(start)];
                    argv.extend(end.map(Value::Int));
                    let got = i
                        .call_method(&argv, "slice", Span::default())
                        .expect("slice");
                    let want = old(text, start, end);
                    let Value::Str(got) = got else {
                        panic!("{text:?}.slice({start}, {end:?}): no string");
                    };
                    assert_eq!(&*got, want.as_str(), "{text:?}.slice({start}, {end:?})");
                    // All of it is the string itself; one one-byte
                    // character is the thread's string for it.
                    let all = want.len() == text.len();
                    assert_eq!(
                        crate::value::Text::ptr_eq(&got, own),
                        all,
                        "{text:?}.slice({start}, {end:?})"
                    );
                    if !all && want.len() == 1 {
                        let c = want.chars().next().expect("one");
                        let Value::Str(shared) = crate::value::char_str(c) else {
                            unreachable!()
                        };
                        assert!(
                            crate::value::Text::ptr_eq(&got, &shared),
                            "{text:?}.slice({start}, {end:?})"
                        );
                    }
                    cut += 1;
                }
            }
        }
        assert!(cut > 800, "{cut}");
        // A null end is no end, and a bound that is no int is refused as before.
        let to_the_end = i
            .call_method(
                &[Value::str("ab\u{e9}d"), Value::Int(2), Value::Null],
                "slice",
                Span::default(),
            )
            .expect("slice");
        assert_eq!(to_the_end.display(), "\u{e9}d");
        let refused = i
            .call_method(
                &[Value::str("abc"), Value::str("1")],
                "slice",
                Span::default(),
            )
            .err()
            .expect("refused");
        assert_eq!(refused.code, "E402");
    }

    /// A text's length, the character at a place, a part and where something is
    /// found, held to the text's characters in a list: at every place of texts
    /// on both sides of where a character is still walked to, whatever the text
    /// remembers of itself by then.
    #[test]
    fn a_text_is_the_same_whether_it_is_known_to_be_one_byte_a_character() {
        use crate::interp::char_at;
        use crate::value::Text;
        let mut i = Interp::new(Kernel::ephemeral(Mode::Run));
        let mut ask = |text: &Value, name: &str, args: &[Value]| {
            let argv: Vec<Value> = std::iter::once(text).chain(args).cloned().collect();
            let got = i.call_method(&argv, name, Span::default());
            got.unwrap_or_else(|e| panic!("{name}: {}", e.message))
                .repr()
        };
        let plain: String = ('a'..='z').cycle().take(200).collect();
        for n in [0usize, 1, 2, 63, 64, 65, 66, 129, 200] {
            // One byte a character, and with a wider one first, in the middle
            // and last.
            for wide in [None, Some(0), Some(n / 2), Some(n.saturating_sub(1))] {
                let mut chars: Vec<char> = plain.chars().take(n).collect();
                if let Some(c) = wide.and_then(|at| chars.get_mut(at)) {
                    *c = '\u{1f600}';
                }
                let said: String = chars.iter().collect();
                let one_byte = said.is_ascii();
                let whole = Value::str(&said);
                let Value::Str(text) = &whole else {
                    unreachable!()
                };
                // Asked twice: the first time some of it is walked.
                for _ in 0..2 {
                    for at in -(n as i64) - 2..n as i64 + 2 {
                        let place = if at < 0 { at + n as i64 } else { at };
                        let want = usize::try_from(place).ok().and_then(|p| chars.get(p));
                        let got = char_at(text, at).map(|c| c.display());
                        assert_eq!(got, want.map(char::to_string), "{said:?}[{at}]");
                    }
                    assert!(char_at(text, i64::MIN).is_none() && char_at(text, i64::MAX).is_none());
                    assert_eq!(ask(&whole, "len", &[]), n.to_string());
                    for (from, to) in [(0, 1), (1, 3), (n / 2, n / 2 + 1), (n / 3, n)] {
                        let bounds = [Value::Int(from as i64), Value::Int(to as i64)];
                        let end = to.min(n);
                        let want: String = chars[from.min(end)..end].iter().collect();
                        assert_eq!(ask(&whole, "slice", &bounds), Value::str(&want).repr());
                    }
                    for c in chars.iter().step_by(17) {
                        let first = chars.iter().position(|x| x == c).expect("it is there");
                        let needle = [Value::str(c.to_string())];
                        assert_eq!(ask(&whole, "find", &needle), first.to_string());
                    }
                }
                let known = Text::is_known_one_byte(text);
                assert_eq!(known, one_byte, "{said:?}: read by now");
            }
        }
    }

    /// What makes a value to call a method on, for one that needs it.
    type Of = Option<fn() -> Value>;

    /// Every builtin and method, those of a text, a list and a map with a value to call them on.
    fn everything() -> Vec<(&'static Builtin, Of)> {
        let functions = builtin_catalogue().iter().map(|b| (*b, None));
        let texts = methods::STR
            .iter()
            .map(|b| (b, Some((|| Value::str("a, b")) as fn() -> Value)));
        let lists = methods::LIST.iter().map(|b| {
            let of = || {
                Value::list(vec![
                    Value::Int(3),
                    Value::str("b"),
                    Value::list(Vec::new()),
                ])
            };
            (b, Some(of as fn() -> Value))
        });
        let maps = methods::MAP.iter().map(|b| {
            let of = || {
                let pairs = [("a", Value::Int(1)), ("b", Value::str("two"))];
                Value::map(pairs.map(|(k, v)| (k.to_string(), v)).into_iter().collect())
            };
            (b, Some(of as fn() -> Value))
        });
        functions.chain(texts).chain(lists).chain(maps).collect()
    }

    /// What needs no interpreter is no more than that: it does nothing to the world, runs no
    /// function of a script's, and a pass that is being recorded has nothing to note of it. So
    /// whoever calls one need ask for none of these ([`crate::vm`], where machine code does).
    #[test]
    fn a_builtin_that_is_given_no_interpreter_needs_none() {
        use crate::interp::record::{class_of, Class};
        let (mut alone, mut others) = (0, 0);
        for (b, on) in everything() {
            if !b.is_alone() {
                assert!(!b.changes, "{}", b.name);
                others += 1;
                continue;
            }
            alone += 1;
            assert!(
                b.effect == Effect::Pure && b.repeats && !b.calls_back,
                "{}",
                b.name
            );
            // A method is called with nothing asked of the recording.
            let is_pure = on.is_some() || class_of(b) == Class::Pure;
            assert!(is_pure, "{}", b.name);
        }
        assert_eq!((alone, others), (109, 69));
    }

    /// Machine code says which one it calls by a number, and gets that one. A method's is the
    /// same for a text, a list and a map, and names none where that kind has no such method,
    /// takes another number of arguments, or needs more than its arguments.
    #[test]
    fn a_builtin_is_found_again_by_the_number_that_machine_code_says() {
        for (at, b) in builtin_catalogue().iter().enumerate() {
            for n in 0..=5 {
                let its = Alone::function(at as u32, n);
                assert_eq!(
                    its.is_some(),
                    b.is_alone() && b.arity_ok(n),
                    "{} {n}",
                    b.name
                );
                for (recv, _) in receivers() {
                    let found = its.map(|its| its.on(recv.tag()).expect("a function"));
                    assert!(
                        found.is_none_or(|found| std::ptr::eq(found, *b)),
                        "{}",
                        b.name
                    );
                }
            }
        }
        let mut names: Vec<&str> = Vec::new();
        for (recv, _) in receivers() {
            names.extend(method_names(&recv));
        }
        names.extend(["", "no_such_method", "cough"]);
        for name in names {
            for n in 0..=5 {
                let its = Alone::method(name, n);
                for (recv, _) in receivers() {
                    let want = method(&recv, name).filter(|b| b.is_alone() && b.arity_ok(n));
                    let found = its.and_then(|its| its.on(recv.tag()));
                    let is = |b: Option<&Builtin>| b.map_or("none", |b| b.name);
                    assert_eq!(is(found), is(want), "{name} {n}");
                }
                for other in [Value::Null, Value::Int(1), Value::bool(true)] {
                    assert!(
                        its.is_none_or(|its| its.on(other.tag()).is_none()),
                        "{name}"
                    );
                }
            }
        }
        assert!(builtin_catalogue().len() < FUNCTION as usize);
        assert!([methods::STR, methods::LIST, methods::MAP]
            .iter()
            .all(|t| t.len() < 0xFF));
    }

    #[test]
    fn a_text_is_asked_for_by_its_function_and_its_list() {
        let most = (1 << OF_FUNCTION) - 1;
        for (func, list) in [(0, 0), (1, 0), (0, 1), (300, 70), (most - 1, most)] {
            let its = Alone::text(func, list).expect("a number");
            let parts = Parts::List(func as usize, list as usize);
            assert_eq!(parts_by_their_number(its.number()), Some(parts));
            assert!((0..=u8::MAX).all(|tag| its.on(tag).is_none()), "no builtin");
            // The same behind another text has a number of its own.
            let behind = its.behind_another().expect("a text");
            assert_eq!(parts_by_their_number(behind.number()), None);
            assert_eq!(parts_behind_another(behind.number()), Some(parts));
            assert_eq!(parts_behind_another(its.number()), None);
            assert!((0..=u8::MAX).all(|tag| behind.on(tag).is_none()));
            assert_eq!(behind.behind_another(), None);
        }
        assert_eq!(Alone::text(most, 0), None);
        assert_eq!(Alone::text(0, most + 1), None);
        let all = Alone::TEXT_OF_ALL.number();
        assert_eq!(parts_by_their_number(all), Some(Parts::All));
        let behind = Alone::TEXT_OF_ALL.behind_another().expect("a text");
        assert_eq!(parts_behind_another(behind.number()), Some(Parts::All));
        // And what goes by a builtin's number is no text.
        let functions = (0..builtin_catalogue().len() as u32).map(|at| Alone(FUNCTION | at));
        let methods = methods::STR.iter().chain(methods::LIST).chain(methods::MAP);
        let names = methods.filter_map(|b| b.name.split_once('.'));
        let methods = names.flat_map(|(_, name)| (1..=3).filter_map(|n| Alone::method(name, n)));
        let all: Vec<Alone> = functions.chain(methods).collect();
        assert!(all.len() > 150, "{}", all.len());
        assert!(all.iter().all(|its| its.behind_another().is_none()));
        let mut numbers = all.into_iter().map(Alone::number);
        assert!(numbers
            .all(|n| { parts_by_their_number(n).is_none() && parts_behind_another(n).is_none() }));
    }

    /// A map that has a function, or a builtin, under the name of a method has that called. With
    /// anything else there the method is the runtime's.
    #[test]
    fn a_maps_own_function_is_no_builtin_that_machine_code_calls() {
        let which = |name: &str, n: usize| Alone::method(name, n).expect("a method").number();
        let with = |v: Value| Value::map([("get".to_string(), v)].into_iter().collect());
        let builtin = Value::Builtin(Rc::new(*builtin_catalogue()[0]));
        let key = Value::str("get");
        for (map, is_there) in [
            (with(Value::Int(1)), true),
            (with(Value::Null), true),
            (with(builtin), false),
            (Value::map(IndexMap::new()), true),
        ] {
            let args = [map, key.clone()];
            let found = alone_by_its_number(which("get", 2), &args);
            assert_eq!(found.is_some(), is_there, "{}", args[0].repr());
            // Another method's name is another key.
            assert!(alone_by_its_number(which("has", 2), &args).is_some());
        }
        // On a value of a kind that has no such method, there is none.
        for on in [Value::Null, Value::Int(3), Value::str("get")] {
            assert!(alone_by_its_number(which("get", 2), &[on, key.clone()]).is_none());
        }
        assert!(alone_by_its_number(which("get", 2), &[]).is_none());
    }

    /// Who holds what in a value: the count of its block, and of every one inside of it.
    fn holders(v: &Value, all: &mut Vec<usize>) {
        match v {
            Value::Str(s) => all.push(crate::value::Text::holders(s)),
            Value::List(l) => {
                all.push(crate::value::List::strong_count(l));
                l.borrow().iter().for_each(|v| holders(v, all));
            }
            Value::Map(m) => {
                all.push(crate::value::Map::strong_count(m));
                m.borrow().iter().for_each(|(k, v)| {
                    all.push(crate::value::Text::holders(k));
                    holders(v, all);
                });
            }
            _ => {}
        }
    }

    /// Machine code lends a builtin its arguments, and the last holder of one may be the very
    /// register it was read from. So whoever gives back an argument, or a part of one, or keeps
    /// it in something, takes a holder for that; and leaves none behind. And one that isn't said
    /// to change what it is called on leaves every argument as it was.
    ///
    /// Each of them with values of every kind in every place, each with the one holder it needs.
    #[test]
    fn a_builtin_takes_a_holder_of_what_it_gives_back_and_leaves_no_other() {
        let of = |pairs: Vec<(&str, Value)>| {
            Value::map(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
        };
        let wide = "\u{e9}t\u{e9} \u{1f600} ";
        let values: Vec<Box<dyn Fn() -> Value>> = vec![
            Box::new(|| Value::Null),
            Box::new(|| Value::bool(true)),
            Box::new(|| Value::Int(0)),
            Box::new(|| Value::Int(-1)),
            Box::new(|| Value::Int(2)),
            Box::new(|| Value::Int(i64::MAX)),
            Box::new(|| Value::float(1.5)),
            Box::new(|| Value::float(f64::NAN)),
            Box::new(|| Value::str("")),
            Box::new(|| Value::str("b")),
            Box::new(|| Value::str("a, b, a")),
            Box::new(|| Value::str("one text of ASCII ".repeat(200))),
            // From 2 KB on such a text knows where its characters lie.
            Box::new(move || Value::str(wide.repeat(300))),
            Box::new(|| Value::list(Vec::new())),
            Box::new(|| Value::list(vec![Value::Int(2), Value::Int(1), Value::Int(2)])),
            Box::new(|| {
                let inside = Value::list(vec![Value::str("x"), Value::str("yy")]);
                Value::list(vec![Value::str("b"), inside, Value::Null])
            }),
            Box::new(move || of(Vec::new())),
            Box::new(move || {
                let inside = Value::list(vec![Value::str("two")]);
                of(vec![
                    ("a", Value::Int(1)),
                    ("b", Value::str("one")),
                    ("c", inside),
                ])
            }),
        ];
        let (mut calls, mut gave, mut same) = (0u64, 0u64, 0u64);
        for (b, on) in everything() {
            let BuiltinFn::Alone(f) = b.func else {
                continue;
            };
            let most = b.max_args.unwrap_or(3).min(3);
            for n in b.min_args..=most {
                // Every way to fill so many places.
                let mut at = vec![0usize; n];
                loop {
                    let args: Vec<Value> = at
                        .iter()
                        .enumerate()
                        .map(|(place, at)| match (place, on) {
                            (0, Some(on)) if *at == 0 => on(),
                            _ => values[*at](),
                        })
                        .collect();
                    let look = |args: &[Value]| {
                        let mut all = Vec::new();
                        args.iter().for_each(|v| holders(v, &mut all));
                        let shown: Vec<String> = args.iter().map(Value::repr).collect();
                        (all, shown)
                    };
                    let before = look(&args);
                    let said = || format!("{}({})", b.name, before.1.join(", "));
                    let came = f(&args, Span::default());
                    calls += 1;
                    if let Ok(got) = &came {
                        gave += 1;
                        // What is one of the arguments, or lies in one, has a holder more.
                        let is = |x: &Value| match (x, got) {
                            (Value::Str(x), Value::Str(y)) => crate::value::Text::ptr_eq(x, y),
                            (Value::List(x), Value::List(y)) => crate::value::List::ptr_eq(x, y),
                            (Value::Map(x), Value::Map(y)) => crate::value::Map::ptr_eq(x, y),
                            _ => false,
                        };
                        if args.iter().any(is) {
                            same += 1;
                            let mut all = Vec::new();
                            holders(got, &mut all);
                            assert!(all[0] >= 2, "{}: {}", said(), all[0]);
                        }
                    }
                    if !b.changes {
                        assert_eq!(look(&args).1, before.1, "{} changes an argument", said());
                        drop(came);
                        // The library remembers its last patterns, and holds their texts.
                        if b.name.starts_with("text.") {
                            text::forget_patterns();
                        }
                        assert_eq!(look(&args).0, before.0, "{} keeps a holder", said());
                    }
                    // The next of them.
                    let Some(place) = at.iter().rposition(|at| at + 1 < values.len()) else {
                        break;
                    };
                    at[place] += 1;
                    at[place + 1..].fill(0);
                }
            }
        }
        assert!(
            calls > 100_000 && gave > 5_000 && same > 500,
            "{calls} {gave} {same}"
        );
    }

    /// An error says the position that its call was made at, whatever builtin has it: whoever
    /// calls one with no position to tell puts it there afterwards.
    #[test]
    fn an_error_of_a_builtin_has_the_position_it_was_told_or_none() {
        let here = Span::new(3, 9, 2, 4);
        let mut errors = 0;
        for (b, on) in everything() {
            let BuiltinFn::Alone(f) = b.func else {
                continue;
            };
            for wrong in [Value::Null, Value::Int(-1), Value::list(vec![Value::Null])] {
                let n = b.min_args.max(1);
                let mut args = vec![wrong; n];
                if let (Some(on), true) = (on, n > 1) {
                    args[0] = on();
                }
                if !b.arity_ok(n) {
                    continue;
                }
                let of = |at: Span| f(&args, at).err().map(|e| (e.message, e.span));
                let (Some((said, at)), Some((again, nowhere))) = (of(here), of(Span::default()))
                else {
                    continue;
                };
                errors += 1;
                assert_eq!(said, again, "{}", b.name);
                assert!(at.is_none_or(|at| at == here), "{}: {said}", b.name);
                assert!(nowhere.is_none_or(|at| at == Span::default()), "{}", b.name);
            }
        }
        assert!(errors > 100, "{errors}");
    }

    #[test]
    fn str_of_a_value_is_what_exhale_shows_and_a_string_is_itself() {
        let mut i = Interp::new(Kernel::ephemeral(Mode::Run));
        let to_str = builtin_catalogue()
            .iter()
            .find(|b| b.name == "str")
            .expect("str");
        let mut m = indexmap::IndexMap::new();
        m.insert(
            "k".to_string(),
            Value::list(vec![Value::Null, Value::float(1e20)]),
        );
        let mut values = vec![
            Value::Null,
            Value::bool(true),
            Value::float(2.0),
            Value::float(-0.5),
            Value::float(f64::NAN),
            Value::str(""),
            Value::str("a \"b\"\n"),
            Value::list(vec![Value::str("q"), Value::Int(1)]),
            Value::map(m),
        ];
        for n in [
            0,
            1,
            -1,
            9,
            10,
            -10,
            99,
            100,
            123_456,
            -123_456,
            i64::MAX,
            i64::MIN,
        ] {
            values.push(Value::Int(n));
        }
        for v in &values {
            let got = to_str
                .run(&mut i, std::slice::from_ref(v), Span::default())
                .expect("str");
            let Value::Str(text) = &got else {
                panic!("str({}) is no string", v.repr());
            };
            assert_eq!(&**text, v.display().as_str(), "str({})", v.repr());
            // A string is handed back as it is, not copied.
            if let Value::Str(own) = v {
                assert!(crate::value::Text::ptr_eq(own, text), "str({})", v.repr());
            }
        }
    }
}
