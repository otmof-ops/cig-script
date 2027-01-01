// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Runtime values.
//!
//! Lists and maps are reference types (shared, mutable), everything else is
//! a value type. Maps keep insertion order so output is deterministic.

use crate::diagnostics::{type_error, Diagnostic};
use crate::held::{self, is_a_number, Held, Kind, New, Row, OWN};
use crate::interp::env::Env;
use crate::interp::Interp;
use crate::syntax::ast::{Block, Expr};
use crate::syntax::span::Span;
use cig_native::text::Part;
pub use cig_native::text::Text;
use indexmap::IndexMap;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};

pub type List = Held<AList>;
pub type Map = Held<crate::shape::AMap>;

/// Puts `more`'s items behind those of `list`, where it lies, for `list = list +
/// more`. Only the one holder of a list can do that: nobody can tell then that it
/// isn't a new one. So a list that grows by a little each time is copied a few times
/// in all, and not each time.
///
/// `false`, and nothing is changed, where somebody else holds the list too, and where there
/// is no memory for so many ([`has_room`]). `more` is another list than `list` if nobody else
/// holds that: two registers would hold it if it were the same.
pub(crate) fn takes_items(list: &mut List, more: &List) -> bool {
    List::strong_count(list) == 1 && list.takes(more)
}

/// A list's items, which are read and changed as the row they are
/// ([`crate::held::Row`]).
pub type Items = crate::held::Part<AList>;

/// A block that is a list's: there is nothing beside its items.
pub enum AList {}

impl Kind for AList {
    /// There is nothing beside a list's items.
    type Beside = ();
    /// It's the row's.
    type State = ();
    type Width = usize;
}

impl std::ops::Deref for Items {
    type Target = Row<usize>;

    #[inline(always)]
    fn deref(&self) -> &Row<usize> {
        self.row()
    }
}

impl std::ops::DerefMut for Items {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut Row<usize> {
        self.row_mut()
    }
}

/// Whether the blocks lie as native code reads them ([`cig_native::block`])
/// where Rust's library has a word in it: how many hold a function, a builtin, a
/// module or a chain is counted in the library's own block, and so is what a
/// closure shares. So this is asked before a program's native code is loaded. A
/// list's block and a map's are cig's own ([`crate::held`]), and so is a text's.
pub(crate) fn blocks_agree() -> bool {
    crate::vm::captures_agree()
}

/// A float in a value: its bits.
///
/// A value is a kind and one word: a whole number or a pointer, whichever
/// kind it is. The compiler passes such a value and gives one back in two
/// machine registers, and moves it as those two. With an `f64` for one of
/// its words, or a `bool` a byte long, the words were not of one sort any
/// more: every value that a function took or gave back went through
/// memory, written there as a byte and a word and read back as one,
/// sixteen bytes at once. A processor cannot forward two narrow stores to
/// one wide load. It waits for them to reach the cache, some twelve cycles,
/// and it did so once for every value the interpreter handed on.
#[derive(Clone, Copy)]
#[repr(transparent)]
pub struct Real(u64);

impl Real {
    #[inline(always)]
    pub fn new(x: f64) -> Real {
        Real(x.to_bits())
    }

    #[inline(always)]
    pub fn get(self) -> f64 {
        f64::from_bits(self.0)
    }
}

/// A bool in a value: a word ([`Real`] says why), of which the first byte
/// is the bool. Machine code writes that byte alone.
#[derive(Clone, Copy)]
#[repr(transparent)]
pub struct Truth(u64);

impl Truth {
    #[inline(always)]
    pub fn new(b: bool) -> Truth {
        Truth(u64::from(b))
    }

    #[inline(always)]
    pub fn get(self) -> bool {
        self.0 as u8 != 0
    }
}

/// A runtime value: a kind, and one word that is a whole number or a
/// pointer. A kind that holds anything else, a second word or a word of
/// another sort, undoes for all of them what [`Real`] is for.
///
/// The representation is stated (`#[repr(C, u8)]`) and the tags are
/// explicit: native code reads the tag byte and the payload by their
/// offsets, which are the ones [`cig_native::value`] names. Size and
/// alignment are asserted below, on every target with 64-bit pointers.
#[derive(Clone)]
#[repr(C, u8)]
pub enum Value {
    Null = cig_native::value::NULL,
    Bool(Truth) = cig_native::value::BOOL,
    Int(i64) = cig_native::value::INT,
    Float(Real) = cig_native::value::FLOAT,
    Str(Text) = cig_native::value::STR,
    List(List) = cig_native::value::LIST,
    Map(Map) = cig_native::value::MAP,
    Func(Rc<Function>) = cig_native::value::FUNC,
    Builtin(Rc<Builtin>) = cig_native::value::BUILTIN,
    Module(Rc<Module>) = cig_native::value::MODULE,
    Chain(Rc<Chain>) = cig_native::value::CHAIN,
}

// The layout native code is compiled against (cig-native's `value`
// module): a 16-byte register, 8-byte aligned, tag at 0 and payload at 8.
const _: () = {
    assert!(cig_native::value::SIZE == 16);
    assert!(cig_native::value::TAG == 0);
    assert!(cig_native::value::PAYLOAD == 8);
};
// `Value` has that size and alignment on every target: a tag, and one
// word that is an int, a float or a pointer. What may come back from a
// call in its place has the same size: the tag says which it is.
const _: () = {
    assert!(std::mem::size_of::<Value>() == cig_native::value::SIZE);
    assert!(std::mem::align_of::<Value>() == 8);
    assert!(std::mem::size_of::<Option<Value>>() == 16);
};

// SAFETY: the tag of null is 0, and it has no word. So sixteen zeros are null, which owns
// nothing.
unsafe impl cig_native::room::Zero for Value {
    const ZERO: Value = Value::Null;
}
const _: () = assert!(cig_native::value::NULL == 0);

#[cfg(test)]
thread_local! {
    /// How many pairs of lists or maps this thread's comparisons kept for
    /// good ([`Met::done`]).
    static PAIRS_KEPT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Two lists or two maps, by where they lie.
type Pair = (usize, usize);

/// `a` and `b` as a pair that a walk can come to again, if it can: somebody
/// else holds one of them too.
#[inline]
fn pair_met_again<K: Kind>(a: &Held<K>, b: &Held<K>) -> Option<Pair> {
    let is_shared = Held::strong_count(a) > 1 || Held::strong_count(b) > 1;
    is_shared.then_some((Held::address(a), Held::address(b)))
}

/// So many levels are walked on the stack. What lies deeper has a walk of
/// its own.
const DEEP: usize = 100;

/// What took more steps than this to compare is not compared twice.
const DEAR: usize = 1_000;

/// So many levels are walked before anybody asks whether the walk goes round.
const NEAR: usize = 8;

/// How a comparison comes along.
///
/// Lists and maps can hold each other, themselves, and one part in many
/// places. The walk comes to a pair again by another place that holds one of
/// the two, so only pairs of which one has more than one holder are kept in
/// mind; what was read from a file or made a moment ago mostly has one.
///
/// A pair that the walk is in, or that it has been through, counts as equal
/// when it comes there again: one difference ends the whole walk, so
/// nothing in it has differed so far.
#[derive(Default)]
struct Walk {
    /// How many parts were compared so far.
    steps: usize,
    /// Nothing, in nearly all of them: two values that are neither deep nor
    /// large are compared with no block taken for it.
    met: Option<Box<Met>>,
}

#[derive(Default)]
struct Met {
    /// The pairs that the walk is in, from [`NEAR`] levels on.
    open: Vec<Pair>,
    /// Those it has been through, if that took long ([`DEAR`]). The others
    /// are compared again each time, or two lists of a hundred thousand small
    /// things would need a table of as many.
    done: std::collections::HashSet<Pair, crate::shape::Quick>,
    /// Pairs that lay deeper than [`DEEP`].
    later: Vec<(Value, Value)>,
}

impl Walk {
    fn has(&self, pair: Pair) -> bool {
        let met = self.met.as_ref();
        met.is_some_and(|met| met.open.contains(&pair) || met.done.contains(&pair))
    }

    fn waiting(&self) -> usize {
        self.met.as_ref().map_or(0, |met| met.later.len())
    }

    fn table(&mut self) -> &mut Met {
        self.met.get_or_insert_with(Box::default)
    }
}

/// Whether two lists of the same length are equal where one of them has its items as such: numbers
/// or bools, which are compared where they lie if both have the same kind. There is nothing in them
/// to walk into, and a list or a map in the other one is no number.
#[inline(never)]
fn numbers_are_equal(a: &List, b: &List) -> bool {
    match (a.look(), b.look()) {
        (held::Look::Ints(a), held::Look::Ints(b)) => *a == *b,
        (held::Look::Floats(a), held::Look::Floats(b)) => *a == *b,
        (held::Look::Bools(a), held::Look::Bools(b)) => *a == *b,
        _ => (0..a.len()).all(|at| match (a.item(at), b.item(at)) {
            (Some(x), Some(y)) => is_a_number(&x) && is_a_number(&y) && x.equals(&y),
            _ => false,
        }),
    }
}

/// Whether every pair of `pairs`, `many` of them, is equal: the items of two
/// lists, or the values of two maps, which lie `depth` levels deep in what is
/// compared. `again` is the pair they are of, if the walk can come to it again.
#[inline]
fn all_equal<'v>(
    mut pairs: impl Iterator<Item = (&'v Value, &'v Value)>,
    many: usize,
    again: Option<Pair>,
    walk: &mut Walk,
    depth: usize,
) -> bool {
    let Some(pair) = again else {
        walk.steps += many;
        return pairs.all(|(x, y)| x.equals_in(y, walk, depth + 1));
    };
    let (steps, waiting) = (walk.steps, walk.waiting());
    walk.steps += many;
    let is_open = depth >= NEAR;
    if is_open {
        walk.table().open.push(pair);
    }
    if !pairs.all(|(x, y)| x.equals_in(y, walk, depth + 1)) {
        return false;
    }
    if is_open {
        walk.table().open.pop();
    }
    // One that isn't through, since a part of it waits, is kept as well: that
    // part may lead back to it.
    if walk.steps - steps > DEAR || walk.waiting() > waiting {
        #[cfg(test)]
        PAIRS_KEPT.with(|n| n.set(n.get() + 1));
        walk.table().done.insert(pair);
    }
    true
}

/// An ordered list of steps declared with `chain name { ... }`.
pub struct Chain {
    pub name: String,
    pub steps: Vec<ChainStep>,
}

impl Drop for Chain {
    /// A step can be a chain, so a chain's steps are dropped as a list's
    /// items are ([`crate::drops`]).
    fn drop(&mut self) {
        let _level = crate::drops::Level::new();
        if crate::drops::enter() {
            self.steps.clear();
        } else {
            crate::drops::later_all(&mut self.steps);
        }
    }
}

pub struct ChainStep {
    pub label: String,
    pub value: Value,
    /// Where the step was written, for diagnostics.
    pub span: Span,
}

/// The block of a value that is about to be made: `Room::new().with(value)` is
/// `Rc::new(value)` with the block there first. What is made after the block goes to its
/// place in it part by part. A whole that lies on the stack was written there word by
/// word, is copied two words at a time, and the processor waits for that.
pub(crate) struct Room<T>(Rc<std::mem::MaybeUninit<T>>);

impl<T> Room<T> {
    #[inline(always)]
    pub(crate) fn new() -> Room<T> {
        Room(Rc::new_uninit())
    }

    #[inline(always)]
    pub(crate) fn with(mut self, value: T) -> Rc<T> {
        let Some(place) = Rc::get_mut(&mut self.0) else {
            // Nobody else has the block, so this is not come to.
            return Rc::new(value);
        };
        place.write(value);
        // SAFETY: the value was written there just now, and nothing took it out.
        unsafe { self.0.assume_init() }
    }
}

/// A map with nothing in it and room for `room` entries, as a literal's: whoever
/// asked fills it.
///
/// **Its keys are its shape's,** as those of every new map are, so who writes another
/// shape to it has said which keys its values are under. More room than a record has
/// would make a table of it, and nobody asks for that.
#[inline(always)]
pub(crate) fn new_map(room: usize) -> Map {
    debug_assert!(room <= crate::shape::RECORD);
    Map::from(crate::shape::Entries::with_capacity(room))
}

/// A list with nothing in it and room for `room` items, made the same way.
#[inline(always)]
pub(crate) fn new_list(room: usize) -> List {
    List::from(New::with_room(room))
}

/// The list `value` has its items `times` times over, where nobody but `value` holds
/// it: what a script's `repeat` gives of a list that is gone after it, as in
/// `[null].repeat(n)`, made where the list lies. The room is as much as it takes, as
/// the method's is.
///
/// `false`, with nothing changed, where the list has another holder, for less than one
/// round, and for more values than a program may make at once ([`check_values`]): the
/// method makes a new list then, or says what is wrong.
pub(crate) fn repeated(value: &mut Value, times: i64) -> bool {
    let Value::List(list) = value else {
        return false;
    };
    // A list of values stays one, whatever it has.
    if list.has_numbers() {
        return repeated_numbers(list, times);
    }
    let Some(items) = List::get_mut(list) else {
        return false;
    };
    let len = items.len();
    let Some(total) = usize::try_from(times).ok().and_then(|n| n.checked_mul(len)) else {
        return false;
    };
    let may_be = |n: u128| check_values(n, "repeat", Span::default()).is_ok();
    if total < len.max(1) || total > MOST_REPEATED || !may_be(total as u128) {
        return false;
    }
    let (one, many);
    let round: &[Value] = match &***items {
        [first] => {
            one = [first.copy()];
            &one
        }
        all => {
            many = all.to_vec();
            &many
        }
    };
    if total <= OWN && total > items.capacity() {
        // A few get a block with room for all of them.
        let mut all = New::with_room(total);
        rounds(round, total, all.row_mut());
        *list = all.into();
    } else {
        rounds(round, total - len, items);
    }
    true
}

/// The most values that [`repeated`] makes: no memory has more, whatever the program may ask for.
const MOST_REPEATED: usize = isize::MAX as usize / std::mem::size_of::<Value>();

/// [`repeated`] for a list that has its items as such: they go into a new block, and the old one has
/// nothing else.
#[inline(never)]
fn repeated_numbers(list: &mut List, times: i64) -> bool {
    let len = list.len();
    let total = usize::try_from(times).ok().and_then(|n| n.checked_mul(len));
    let may_be = |n: &usize| (len.max(1)..=MOST_REPEATED).contains(n);
    let Some(total) = total.filter(may_be) else {
        return false;
    };
    if List::strong_count(list) != 1 {
        return false;
    }
    // (Sixteen bytes for each, as for values: a script stops where it would with those.)
    if check_values(total as u128, "repeat", Span::default()).is_err() {
        return false;
    }
    let Some(made) = list.rounds(total) else {
        return false;
    };
    *list = made;
    true
}

/// So many values more in `to`: those of `round`, one round behind the other.
pub(crate) fn rounds(round: &[Value], more: usize, to: &mut Row<usize>) {
    let _ = match round {
        // One loop for each of the kinds that are mostly asked for.
        [Value::Null] => to.fill(more, |_| Some(Value::Null)),
        [Value::Int(n)] => to.fill(more, |_| Some(Value::Int(*n))),
        [one] => to.fill(more, |_| Some(one.copy())),
        _ => {
            let mut again = round.iter().cycle();
            to.fill(more, |_| again.next().map(|v| v.copy()))
        }
    };
}

/// A script-defined function (`pull` or `pack`). A closure is one of
/// these, in one block: what it captured lies in it, or where it says.
///
/// Native code reads the block of one ([`cig_native::block`]): its first word,
/// and what it captured, whose place `crate::vm` holds to that.
#[repr(C)]
pub struct Function {
    /// The address of its row among its program's functions
    /// ([`cig_native::frames::Functions::row`]); zero for a function the
    /// tree-walker runs.
    pub(crate) row: usize,
    pub name: Option<Text>,
    pub body: FnBody,
}

impl Function {
    /// A function the tree-walker runs, made in the scope `closure`.
    pub fn walked(
        name: Option<Text>,
        params: &Rc<[String]>,
        code: FnCode,
        closure: &Env,
    ) -> Function {
        Function {
            row: 0,
            name,
            body: FnBody::Walked(Walked {
                params: Rc::clone(params),
                code,
                closure: Env::clone(closure),
            }),
        }
    }

    /// What the tree-walker runs it from, when that is what runs it.
    #[inline]
    pub fn as_walked(&self) -> Option<&Walked> {
        match &self.body {
            FnBody::Walked(walked) => Some(walked),
            FnBody::Compiled(_) => None,
        }
    }

    /// How many arguments the function takes.
    #[inline]
    pub fn arity(&self) -> usize {
        match &self.body {
            FnBody::Compiled(cf) => cf.arity(),
            FnBody::Walked(walked) => walked.params.len(),
        }
    }
}

/// What runs a function, with what that needs of it.
#[repr(C, u64)]
pub enum FnBody {
    /// The tree-walker.
    Walked(Walked),
    /// The VM: a function of a bytecode module (cig-compile#31).
    Compiled(crate::vm::CompiledFn),
}

/// A function as the tree-walker runs it.
pub struct Walked {
    /// The parameters' names, which are the script's tree's own.
    pub params: Rc<[String]>,
    pub code: FnCode,
    /// The scope it was made in: its calls' scopes lie inside that one.
    pub closure: Env,
}

/// What a call of a [`Walked`] function runs.
pub enum FnCode {
    Block(Rc<Block>),
    Expr(Rc<Expr>),
}

/// What a builtin does to the world. Anything except `Pure` and `Read`
/// requires an enclosing `burn` block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Pure,
    Read,
    Write,
    Proc,
    Env,
}

impl Effect {
    pub fn needs_burn(self) -> bool {
        !matches!(self, Effect::Pure | Effect::Read)
    }
}

/// A builtin's function, by what it is given beside its arguments and the call's position.
#[derive(Clone, Copy)]
pub enum BuiltinFn {
    /// The interpreter: to run a function of the script's, to change the world, or to note
    /// what it read.
    With(fn(&mut Interp, &[Value], Span) -> Result<Value, Diagnostic>),
    /// Nothing. So what it does is done to its arguments alone, and it can't know who calls it:
    /// machine code does by itself, and no frame has to stand for that
    /// (`cig_native::Helpers::builtin`).
    Alone(AloneFn),
}

/// The function of a builtin that is given its arguments and nothing else.
pub type AloneFn = fn(&[Value], Span) -> Result<Value, Diagnostic>;

#[derive(Clone, Copy)]
pub struct Builtin {
    /// Fully qualified name, e.g. `fs.write_text` or `len`.
    pub name: &'static str,
    pub effect: Effect,
    pub min_args: usize,
    /// `None` means variadic.
    pub max_args: Option<usize>,
    pub func: BuiltinFn,
    /// It can call a script function (a callback such as `map`'s, a chain's
    /// steps, a pass's work), and so run the VM again inside the call. The
    /// VM's fast loop calls only builtins without it.
    pub calls_back: bool,
    /// Calling it a second time, in a run that starts over, does what the
    /// first call did, or, for one that reads, reads again
    /// ([`crate::interp`]'s `over`). Without it: a line of standard input, a
    /// wait, a line of the log, a chain, a pass.
    pub repeats: bool,
    /// It may change the list or the map that is its first argument: `push`, `set`. One
    /// without it leaves every argument as it was, so whoever has read something of theirs
    /// can go on with that. A test holds those that are [`BuiltinFn::Alone`] to it.
    pub changes: bool,
}

impl Builtin {
    /// The same builtin, marked as one whose call is not to be made again.
    pub const fn only_once(self) -> Builtin {
        Builtin {
            repeats: false,
            ..self
        }
    }

    /// The same builtin, marked as one that can call a script function.
    pub const fn calling_back(self) -> Builtin {
        Builtin {
            calls_back: true,
            ..self
        }
    }

    /// The same builtin, marked as one that changes what it is called on.
    pub const fn changing(self) -> Builtin {
        Builtin {
            changes: true,
            ..self
        }
    }

    /// Call it. Whoever does has asked whether it takes so many arguments, and what it may do.
    #[inline(always)]
    pub fn run(
        &self,
        interp: &mut Interp,
        args: &[Value],
        span: Span,
    ) -> Result<Value, Diagnostic> {
        match self.func {
            BuiltinFn::With(f) => f(interp, args, span),
            BuiltinFn::Alone(f) => f(args, span),
        }
    }

    /// It is given its arguments and nothing else.
    pub fn is_alone(&self) -> bool {
        matches!(self.func, BuiltinFn::Alone(_))
    }

    /// `n` arguments are within the builtin's arity.
    #[inline]
    pub fn arity_ok(&self, n: usize) -> bool {
        n >= self.min_args && self.max_args.is_none_or(|m| n <= m)
    }

    pub fn check_arity(&self, n: usize, span: Span) -> Result<(), Diagnostic> {
        if self.arity_ok(n) {
            return Ok(());
        }
        let expected = match (self.min_args, self.max_args) {
            (a, Some(b)) if a == b => format!("{a}"),
            (a, Some(b)) => format!("{a} to {b}"),
            (a, None) => format!("at least {a}"),
        };
        Err(type_error(format!(
            "{} expects {expected} argument{}, got {n}",
            self.name,
            if expected == "1" { "" } else { "s" }
        ))
        .code("E401")
        .at(span))
    }
}

/// A namespace of builtins such as `fs` or `json`.
pub struct Module {
    pub name: &'static str,
    pub items: IndexMap<&'static str, Value>,
}

impl Value {
    #[inline(always)]
    pub fn bool(b: bool) -> Value {
        Value::Bool(Truth::new(b))
    }

    #[inline(always)]
    pub fn float(x: f64) -> Value {
        Value::Float(Real::new(x))
    }

    pub fn str(s: impl AsRef<str>) -> Value {
        Value::Str(Text::new(s.as_ref()))
    }

    /// A list of `items`, which are some of what `of` has: they lie in it as they lie there.
    /// Nobody looks what they are, if that's a list of values.
    pub fn list_like(of: &List, mut items: Vec<Value>) -> Value {
        if of.has_numbers() {
            return Value::list(items);
        }
        match items.len() <= OWN {
            true => Value::list_of_values_with(items.len(), |to| to.take_from(&mut items, 0)),
            false => Value::list_of_values_with(0, |to| to.put(items)),
        }
    }

    /// A list of `items`: a few of them go into the list's own block, and of more
    /// the memory they lie in is the list's from here on.
    pub fn list(mut items: Vec<Value>) -> Value {
        if items.len() <= OWN {
            return Value::list_from(&mut items, 0);
        }
        Value::list_with(0, |to| to.put(items))
    }

    /// A list of the values that `stack` has from the place `at` on, which are taken
    /// out of it: for whoever can't say how many there will be before they are there.
    #[inline]
    pub fn list_from(stack: &mut Vec<Value>, at: usize) -> Value {
        let many = stack.len().saturating_sub(at);
        Value::list_with(many, |to| to.take_from(stack, at))
    }

    /// A list with room for `room` items, made in its own block and filled
    /// there.
    ///
    /// A list that is put together somewhere else first is written there eight
    /// bytes at a time, and then copied into the block sixteen at a time, which
    /// a processor cannot forward from the stores before it. It waited for them
    /// at every list and every map a script made, some twelve cycles a copy.
    #[inline(always)]
    pub fn list_with(room: usize, fill: impl FnOnce(&mut Row<usize>)) -> Value {
        let mut list = New::with_room(room);
        fill(list.row_mut());
        Value::List(List::made(list))
    }

    /// A list with nothing in it yet and room for `room` items. The first one that it gets says how
    /// they lie.
    #[inline(always)]
    pub fn empty_list(room: usize) -> Value {
        Value::List(new_list(room))
    }

    /// [`Value::list_with`] for a list whose items lie in it as values, whatever they are: one that
    /// is made of a list of values, or that nobody sees but who makes it, and who wants the row
    /// again.
    #[inline(always)]
    pub fn list_of_values_with(room: usize, fill: impl FnOnce(&mut Row<usize>)) -> Value {
        let mut list = New::with_room(room);
        fill(list.row_mut());
        Value::List(list.into())
    }

    /// A list of what `items` gives, which says how many there are: in one block, if
    /// they are few.
    #[inline]
    pub fn list_of(mut items: impl ExactSizeIterator<Item = Value>) -> Value {
        let many = items.len();
        if many > OWN {
            return Value::list(items.collect());
        }
        Value::list_with(many, |to| {
            let _ = to.fill(many, |_| items.next());
        })
    }

    /// The same, with its items as values, whatever they are. A pair out of `zip` and its like comes
    /// from two places, or from a map: whoever compiles the program can't tell what is in it, and
    /// takes it for a list of values. Nobody would gain anything by two numbers as such.
    #[inline]
    pub fn list_of_values(mut items: impl ExactSizeIterator<Item = Value>) -> Value {
        let many = items.len();
        if many > OWN {
            return Value::list_of_values_with(0, |to| to.put(items.collect()));
        }
        Value::list_of_values_with(many, |to| {
            let _ = to.fill(many, |_| items.next());
        })
    }

    /// A map of entries made elsewhere, each key copied into a string
    /// the map holds. An empty one is a new map, as a script's `{}` is;
    /// any other has no shape ([`crate::shape::Entries`]). The runtime's
    /// own code builds the entries themselves ([`Value::record`]).
    pub fn map(entries: IndexMap<String, Value>) -> Value {
        Value::record(entries.into())
    }

    /// A map of entries that carry their shape.
    #[inline(always)]
    pub fn record(entries: crate::shape::NewEntries) -> Value {
        Value::Map(entries.into())
    }

    /// A map that is filled in its own block, by what may fail while it does.
    #[inline]
    pub fn try_record_with<E>(
        fill: impl FnOnce(&mut crate::shape::Entries) -> Result<(), E>,
    ) -> Result<Value, E> {
        let mut map = crate::shape::Entries::new();
        fill(&mut map)?;
        Ok(Value::record(map))
    }

    /// [`Value::clone`] made part of the code that asks for it: for the
    /// VM's loop, where a call is as long as the copy.
    #[inline(always)]
    pub(crate) fn copy(&self) -> Value {
        crate::held::copy_of(self)
    }

    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Null => "null",
            Value::Bool(_) => "bool",
            Value::Int(_) => "int",
            Value::Float(_) => "float",
            Value::Str(_) => "string",
            Value::List(_) => "list",
            Value::Map(_) => "map",
            Value::Func(_) | Value::Builtin(_) => "function",
            Value::Module(_) => "module",
            Value::Chain(_) => "chain",
        }
    }

    /// The value's run-time tag: the number [`cig_native::value`] gives
    /// its kind. `Value` is `#[repr(C, u8)]` with the tag byte at offset
    /// zero, so native code reads the same number from the register.
    #[inline]
    pub fn tag(&self) -> u8 {
        match self {
            Value::Null => cig_native::value::NULL,
            Value::Bool(_) => cig_native::value::BOOL,
            Value::Int(_) => cig_native::value::INT,
            Value::Float(_) => cig_native::value::FLOAT,
            Value::Str(_) => cig_native::value::STR,
            Value::List(_) => cig_native::value::LIST,
            Value::Map(_) => cig_native::value::MAP,
            Value::Func(_) => cig_native::value::FUNC,
            Value::Builtin(_) => cig_native::value::BUILTIN,
            Value::Module(_) => cig_native::value::MODULE,
            Value::Chain(_) => cig_native::value::CHAIN,
        }
    }

    pub fn truthy(&self) -> bool {
        match self {
            Value::Null => false,
            Value::Bool(b) => b.get(),
            Value::Int(i) => *i != 0,
            Value::Float(f) => f.get() != 0.0,
            Value::Str(s) => !s.is_empty(),
            Value::List(l) => !l.is_empty(),
            Value::Map(m) => !m.borrow().is_empty(),
            Value::Func(_) | Value::Builtin(_) | Value::Module(_) | Value::Chain(_) => true,
        }
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Int(i) => Some(*i as f64),
            Value::Float(f) => Some(f.get()),
            _ => None,
        }
    }

    /// Structural equality. Ints and floats compare numerically. It takes as
    /// long as the two are large, however deep they nest and however often
    /// they hold one part. On values that hold themselves it ends, after as
    /// many pairs as there are of their parts: two rings of a hundred and a
    /// hundred and one lists have ten thousand.
    #[inline]
    pub fn equals(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::List(_), Value::List(_)) | (Value::Map(_), Value::Map(_)) => {
                self.equals_whole(other)
            }
            // Nothing in it is walked.
            _ => self.equals_in(other, &mut Walk::default(), 0),
        }
    }

    /// [`Value::equals`] of two lists or two maps.
    fn equals_whole(&self, other: &Value) -> bool {
        let mut walk = Walk::default();
        if !self.equals_in(other, &mut walk, 0) {
            return false;
        }
        while let Some((x, y)) = walk.met.as_mut().and_then(|met| met.later.pop()) {
            if !x.equals_in(&y, &mut walk, 0) {
                return false;
            }
        }
        true
    }

    /// Whether nothing differs in the two, `depth` levels deep in what is
    /// compared, but for what `walk` has for [`later`](Met::later).
    fn equals_in(&self, other: &Value, walk: &mut Walk, depth: usize) -> bool {
        match (self, other) {
            (Value::Null, Value::Null) => true,
            (Value::Bool(a), Value::Bool(b)) => a.get() == b.get(),
            (Value::Int(a), Value::Int(b)) => a == b,
            (Value::Float(a), Value::Float(b)) => a.get() == b.get(),
            (Value::Int(a), Value::Float(b)) | (Value::Float(b), Value::Int(a)) => {
                (*a as f64) == b.get()
            }
            (Value::Str(a), Value::Str(b)) => a == b,
            (Value::List(a), Value::List(b)) => {
                if List::ptr_eq(a, b) {
                    return true;
                }
                let again = pair_met_again(a, b);
                if self.is_done(other, again, walk, depth) {
                    return true;
                }
                let many = a.len();
                if many != b.len() {
                    return false;
                }
                let (Some(a), Some(b)) = (a.plain(), b.plain()) else {
                    return numbers_are_equal(a, b);
                };
                all_equal(a.iter().zip(b.iter()), many, again, walk, depth)
            }
            (Value::Map(a), Value::Map(b)) => {
                if Map::ptr_eq(a, b) {
                    return true;
                }
                let again = pair_met_again(a, b);
                if self.is_done(other, again, walk, depth) {
                    return true;
                }
                let (a, b) = (a.borrow(), b.borrow());
                let many = a.len();
                if many != b.len() {
                    return false;
                }
                // Maps of one shape have the same keys in the same
                // places: their values are compared place by place, in
                // the order a lookup of each key would compare them.
                let same_keys = a.shape() != crate::shape::NONE && a.shape() == b.shape();
                match same_keys {
                    true => all_equal(a.values().zip(b.values()), many, again, walk, depth),
                    false => {
                        // A key the other map lacks ends the walk, as a
                        // value that differs does.
                        let mut missing = false;
                        let pairs = a.iter().map_while(|(k, v)| {
                            let w = b.get(k);
                            missing |= w.is_none();
                            w.map(|w| (v, w))
                        });
                        all_equal(pairs, many, again, walk, depth) && !missing
                    }
                }
            }
            (Value::Func(a), Value::Func(b)) => Rc::ptr_eq(a, b),
            (Value::Builtin(a), Value::Builtin(b)) => Rc::ptr_eq(a, b),
            (Value::Module(a), Value::Module(b)) => Rc::ptr_eq(a, b),
            (Value::Chain(a), Value::Chain(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }

    /// Whether two lists or two maps need no look now: the pair, `again`,
    /// was met before, or it lies so deep that it is compared later.
    #[inline]
    fn is_done(&self, other: &Value, again: Option<Pair>, walk: &mut Walk, depth: usize) -> bool {
        if again.is_some_and(|pair| walk.has(pair)) {
            return true;
        }
        let is_deep = depth >= DEEP;
        if is_deep {
            let later = &mut walk.table().later;
            later.push((self.clone(), other.clone()));
        }
        is_deep
    }

    /// How `exhale` and string interpolation show a value: strings raw,
    /// everything else as its literal form. For whoever has no error to raise: a text that
    /// there is no memory for ends with `…` ([`Value::write_display`] says so).
    pub fn display(&self) -> String {
        let mut out = String::new();
        if !self.write_display(&mut out) {
            out.push('…');
        }
        out
    }

    /// [`Value::display`] for whoever can raise an error: [`too_long`] where there is no memory
    /// for the whole.
    pub fn said(&self, span: Span) -> Result<String, Diagnostic> {
        let mut out = String::new();
        match self.write_display(&mut out) {
            true => Ok(out),
            false => Err(too_long(span)),
        }
    }

    /// [`Value::display`], appended to `out`: a string's text is copied
    /// once, straight into `out`, and an int is written without
    /// `core::fmt`.
    ///
    /// `false` where there is no memory for the whole ([`has_room`]), and then a piece of it was
    /// appended. A list of a few items can have a text that no machine holds: `l = [l, l]`, some
    /// forty times.
    #[inline]
    #[must_use]
    pub fn write_display(&self, out: &mut String) -> bool {
        match self {
            Value::Str(s) => {
                let long = out.len() + s.len();
                if !may_be(long as u128, long <= out.capacity()) {
                    return false;
                }
                out.push_str(s);
            }
            Value::Int(i) => push_int(out, *i),
            other => return other.write_whole(out),
        }
        true
    }

    /// The literal form behind `out`, or `false` and a piece of it ([`Value::write_display`]).
    #[must_use]
    pub(crate) fn write_whole(&self, out: &mut String) -> bool {
        let mut most = Most {
            bytes: until_a_look(),
            of: Some((self, out.len())),
        };
        self.write_repr(out, 0, &mut most)
    }

    /// The literal form of a value, round-trippable for data types. It ends with `…` where
    /// [`Value::display`] does.
    pub fn repr(&self) -> String {
        let mut out = String::new();
        if !self.write_whole(&mut out) {
            out.push('…');
        }
        out
    }

    /// [`Value::repr`] for a message, `most` characters of it at the most ([`truncate`]). A large
    /// value is not written out for that.
    pub fn brief(&self, most: usize) -> String {
        // A character has four bytes at the most.
        let bytes = most.saturating_mul(4);
        let mut out = String::new();
        let _ = match self {
            Value::Str(s) if s.len() > bytes => {
                let some: String = s.chars().take(most).collect();
                write_quoted(&mut out, &some);
                true
            }
            other => other.write_repr(&mut out, 0, &mut Most { bytes, of: None }),
        };
        truncate(&out, most)
    }

    /// Nesting past which a printed value is elided: a list that contains
    /// itself, or a value built deeper than anyone reads, prints `…` there
    /// instead of overflowing the stack.
    pub const MAX_REPR_DEPTH: usize = 512;

    /// `false` where the text got longer than it may ([`Most`]).
    fn write_repr(&self, out: &mut String, depth: usize, most: &mut Most<'_>) -> bool {
        if depth >= Self::MAX_REPR_DEPTH && matches!(self, Value::List(_) | Value::Map(_)) {
            out.push('…');
            return true;
        }
        match self {
            Value::Null => out.push_str("null"),
            Value::Bool(b) => out.push_str(if b.get() { "true" } else { "false" }),
            Value::Int(i) => push_int(out, *i),
            Value::Float(f) => push_float(out, f.get()),
            Value::Str(s) => return most.puts(out, s, true),
            Value::List(l) => {
                if !most.may_have(out) {
                    return false;
                }
                out.push('[');
                let mut are_there = 0usize;
                let is_whole = l.look().in_pieces(|piece| {
                    for some in piece.chunks(AT_ONCE) {
                        if !most.may_have(out) {
                            return Err(());
                        }
                        for v in some {
                            if are_there > 0 {
                                out.push_str(", ");
                            }
                            are_there += 1;
                            let is_there = match v {
                                Value::Int(i) => {
                                    push_int(out, *i);
                                    true
                                }
                                other => other.write_repr(out, depth + 1, most),
                            };
                            if !is_there {
                                return Err(());
                            }
                        }
                    }
                    Ok(())
                });
                if is_whole.is_err() {
                    return false;
                }
                out.push(']');
            }
            Value::Map(m) => {
                out.push('{');
                for (i, (k, v)) in m.borrow().iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    if !most.puts(out, k, !is_plain_ident(k)) {
                        return false;
                    }
                    out.push_str(": ");
                    if !v.write_repr(out, depth + 1, most) {
                        return false;
                    }
                }
                out.push('}');
            }
            Value::Func(f) => match &f.name {
                Some(n) => {
                    let _ = write!(out, "<pull {n}>");
                }
                None => out.push_str("<pack>"),
            },
            Value::Builtin(b) => {
                let _ = write!(out, "<builtin {}>", b.name);
            }
            Value::Module(m) => {
                let _ = write!(out, "<module {}>", m.name);
            }
            Value::Chain(c) => {
                let labels: Vec<&str> = c.steps.iter().map(|s| s.label.as_str()).collect();
                let _ = write!(out, "<chain {}: {}>", c.name, labels.join(" > "));
            }
        }
        true
    }

    /// How long the literal form is, more or less. Nothing is written, and each list or map in it
    /// is looked through once, however often it's in there. So this is known of a value that takes
    /// little room and whose text no machine holds. `None` for one with more parts than
    /// [`LOOKED_AT`]: that takes about as much room itself.
    pub(crate) fn text_length(&self) -> Option<u128> {
        let mut look = Look::default();
        // What each list and map has by itself, and which others lie in it.
        let mut parts: Vec<(u128, Vec<usize>)> = Vec::new();
        let (mut left, mut top) = (LOOKED_AT, Vec::new());
        let alone = look.at(self, &mut top);
        while let Some(v) = look.all.get(parts.len()).map(Value::copy) {
            let mut inside = Vec::new();
            let mut length = 2;
            let mut one_more = |length: u128| {
                left = left.saturating_sub(1);
                // The text of the part, and what stands between it and the next one.
                (left > 0).then_some(length + 2)
            };
            match &v {
                Value::List(l) => {
                    let each = |some: &[Value]| {
                        for v in some {
                            length += one_more(look.at(v, &mut inside)).ok_or(())?;
                        }
                        Ok::<(), ()>(())
                    };
                    l.look().in_pieces(each).ok()?;
                }
                Value::Map(m) => {
                    for (k, v) in m.borrow().iter() {
                        let key = k.len() + if is_plain_ident(k) { 2 } else { 4 };
                        length += one_more(key as u128 + look.at(v, &mut inside))?;
                    }
                }
                _ => {}
            }
            // Behind the last one there's nothing.
            parts.push((length.max(4) - 2, inside));
        }
        // From the innermost level outwards. One that contains itself has as many as are written.
        let inside = |parts: &[usize], texts: &[u128]| {
            let each = parts.iter().filter_map(|n| texts.get(*n));
            each.fold(0, |all: u128, one| all.saturating_add(*one))
        };
        let mut texts = vec!['…'.len_utf8() as u128; parts.len()];
        for _ in 0..Value::MAX_REPR_DEPTH {
            let each = parts.iter();
            let next: Vec<u128> = each
                .map(|(length, others)| length.saturating_add(inside(others, &texts)))
                .collect();
            if next == texts {
                break;
            }
            texts = next;
        }
        Some(alone.saturating_add(inside(&top, &texts)))
    }
}

/// So many parts of a value are looked at to know how long its text will be. That takes less than
/// a tenth of what it takes to write [`LONG`] bytes.
const LOOKED_AT: usize = 20_000;

/// The lists and maps of a value, each once ([`Value::text_length`]).
#[derive(Default)]
struct Look {
    all: Vec<Value>,
    /// Which of them lies where.
    numbers: HashMap<usize, usize>,
}

impl Look {
    /// How long the text of `v` is. For a list or a map it's 0, and its number goes to `inside`.
    fn at(&mut self, v: &Value, inside: &mut Vec<usize>) -> u128 {
        let place = match v {
            Value::List(l) => List::address(l),
            Value::Map(m) => Map::address(m),
            // With its quotes. (Each of its characters may take more than it has.)
            Value::Str(s) => return s.len() as u128 + 2,
            Value::Int(i) => return int_text(*i, &mut [0; 20]).len() as u128,
            Value::Null => return 4,
            Value::Bool(b) => return if b.get() { 4 } else { 5 },
            // Few floats have more digits.
            _ => return 8,
        };
        let next = self.all.len();
        let number = *self.numbers.entry(place).or_insert(next);
        if number == next {
            self.all.push(v.copy());
        }
        inside.push(number);
        0
    }
}

/// So long a text is written before somebody looks how long all of it will be, and so many bytes
/// more before anybody asks again whether there is memory for them.
pub(crate) const LONG: usize = 4 << 20;

/// Whether a text with `now` bytes may go on, and how long it may get before that's asked again.
/// `whole` is how long all of it will be, if that's known ([`Value::text_length`]): is there memory
/// for that? A ceiling that somebody has set is held against what there is by now.
pub(crate) fn may_go_on(now: usize, whole: Option<u128>) -> Option<usize> {
    if let Some(limit) = asked_for() {
        return (now <= limit).then_some(limit);
    }
    let next = whole.unwrap_or(0).max(now as u128) + LONG as u128;
    has_room(next).then(|| usize::try_from(next).unwrap_or(usize::MAX))
}

/// So many items of a list are written before somebody asks how long the text is by now.
const AT_ONCE: usize = 256;

/// How long the text of a value may get while it's written.
struct Most<'v> {
    /// So many bytes without a question.
    bytes: usize,
    /// The value whose text it is, and how much stood in front of it. `None` where nobody wants
    /// more than `bytes`.
    of: Option<(&'v Value, usize)>,
}

impl Most<'_> {
    /// Whether `out` may get longer.
    #[inline]
    fn may_have(&mut self, out: &str) -> bool {
        out.len() <= self.bytes || self.may_go_on(out.len() as u128)
    }

    /// `s` behind `out`, as it is or in quotes. `false` where `out` may not get so long.
    #[inline]
    fn puts(&mut self, out: &mut String, s: &str, in_quotes: bool) -> bool {
        let widest = if in_quotes { WIDEST } else { 1 };
        if out.len().saturating_add(s.len().saturating_mul(widest)) > self.bytes {
            return self.puts_long(out, s, in_quotes);
        }
        match in_quotes {
            true => write_quoted(out, s),
            false => out.push_str(s),
        }
        true
    }

    #[cold]
    #[inline(never)]
    fn puts_long(&mut self, out: &mut String, s: &str, in_quotes: bool) -> bool {
        let write = match in_quotes {
            true => write_quoted,
            false => String::push_str,
        };
        if self.of.is_none() {
            // Nobody wants more than the beginning.
            let some: String = s.chars().take(self.bytes).collect();
            write(out, &some);
            return out.len() <= self.bytes;
        }
        let length = match in_quotes {
            true => quoted_length(s),
            false => s.len() as u128,
        };
        let may_be = self.may_go_on(out.len() as u128 + length);
        if may_be {
            write(out, s);
        }
        may_be
    }

    /// The text has got long, or is about to: `now` bytes.
    #[cold]
    #[inline(never)]
    fn may_go_on(&mut self, now: u128) -> bool {
        let Some((of, before)) = self.of else {
            return false;
        };
        let whole = of
            .text_length()
            .map(|all| all.saturating_add(before as u128));
        let now = usize::try_from(now).unwrap_or(usize::MAX);
        let next = may_go_on(now, whole);
        self.bytes = next.unwrap_or(self.bytes);
        next.is_some()
    }
}

/// `i` in decimal, appended to `out`: what `write!(out, "{i}")` writes,
/// without going through `core::fmt`.
#[inline]
pub fn push_int(out: &mut String, i: i64) {
    out.push_str(int_text(i, &mut [0u8; 20]));
}

/// `i` in decimal, written into `digits` from its end, sign first where
/// there is one: what [`push_int`] appends, with no `String` made. The
/// most an `i64` takes is twenty bytes.
#[inline]
pub fn int_text(i: i64, digits: &mut [u8; 20]) -> &str {
    // Digits and a sign are ASCII.
    std::str::from_utf8(int_bytes(i, digits)).unwrap_or_default()
}

/// [`int_text`] as bytes.
pub(crate) fn int_bytes(i: i64, digits: &mut [u8; 20]) -> &[u8] {
    /// The numbers below a hundred with two digits each: a division gives both at once.
    const PAIRS: [[u8; 2]; 100] = {
        let mut pairs = [[0; 2]; 100];
        let mut n = 0;
        while n < 100 {
            pairs[n] = [b'0' + (n / 10) as u8, b'0' + (n % 10) as u8];
            n += 1;
        }
        pairs
    };
    let mut at = digits.len();
    let mut n = i.unsigned_abs();
    while n >= 10 {
        let pair = PAIRS[(n % 100) as usize];
        n /= 100;
        at -= 2;
        digits[at] = pair[0];
        digits[at + 1] = pair[1];
    }
    // What is left is one digit, or nothing where a pair was the last.
    if n > 0 || at == digits.len() {
        at -= 1;
        digits[at] = b'0' + n as u8;
    }
    if i < 0 {
        at -= 1;
        digits[at] = b'-';
    }
    &digits[at..]
}

/// The text of these values one after another, each as [`Value::write_display`] writes it.
/// `None` where one of them isn't there, and where there is no memory for so long a text.
///
/// Texts and ints say how long they are, and are written once, into the block they stay in.
#[inline(always)]
pub fn text_of<'a>(parts: impl Iterator<Item = Option<&'a Value>> + Clone) -> Option<Value> {
    match Text::of(parts.clone().map(part_of)) {
        Some(text) => Some(Value::Str(text)),
        None => with_floats(parts),
    }
}

/// So many floats in a text are written by themselves before it's put together.
const FLOATS: usize = 4;

/// [`text_of`] what has a float among its parts, or a few. Each is written first, and then it
/// says how long it is as the others do.
#[inline(never)]
fn with_floats<'a>(parts: impl Iterator<Item = Option<&'a Value>> + Clone) -> Option<Value> {
    let (mut places, mut said) = ([[0; FLOAT]; FLOATS], [""; FLOATS]);
    let mut free = places.iter_mut().zip(&mut said);
    for part in parts.clone() {
        if let Some(Value::Float(f)) = part {
            let place = free.next();
            let plain = place.and_then(|(place, said)| Some((plain_float(f.get(), place)?, said)));
            let Some((plain, said)) = plain else {
                return buffered(parts);
            };
            *said = std::str::from_utf8(plain).ok()?;
        }
    }
    let mut floats = said.iter();
    let each = parts.clone().map(move |part| match part {
        Some(Value::Float(_)) => floats.next().map(|said| Part::Written(said)),
        part => part_of(part),
    });
    match Text::of(each) {
        Some(text) => Some(Value::Str(text)),
        None => buffered(parts),
    }
}

/// This value as a part of a text, where it says how long it is. `None` for any other, and
/// where there is none.
#[inline]
pub fn part_of(v: Option<&Value>) -> Option<Part<'_>> {
    match v? {
        Value::Str(text) => Some(Part::Text(text)),
        Value::Int(i) => Some(Part::Int(*i)),
        Value::Bool(b) => Some(Part::Word(if b.get() { "true" } else { "false" })),
        Value::Null => Some(Part::Word("null")),
        _ => None,
    }
}

/// Makes `text` longer by `parts`, where it lies ([`Text::push`]). `false`, and nothing has
/// changed, where somebody else holds it, too, and where a part is none.
#[inline]
pub fn grows<'a>(text: &mut Text, parts: impl Iterator<Item = Option<&'a Value>> + Clone) -> bool {
    Text::push(text, parts.clone().map(part_of))
        || (Text::holders(text) == 1 && grows_by_what_is_written(text, parts))
}

/// [`grows`] by what doesn't say how long it is before it's written: a float, a list. Only
/// that is written into the buffer, and not what the text says already: a script that puts a
/// float behind a text a hundred thousand times would copy it as often.
#[inline(never)]
fn grows_by_what_is_written<'a>(
    text: &mut Text,
    parts: impl Iterator<Item = Option<&'a Value>>,
) -> bool {
    let grown = written(parts).map(|said| {
        let grown = Text::push(text, std::iter::once(Some(Part::Written(&said))));
        no_longer_needed(said);
        grown
    });
    grown == Some(true)
}

/// What `parts` say, one behind the other, in the thread's buffer ([`no_longer_needed`] gets
/// it back). `None` where a part is none, or one's text takes more memory than there is.
pub fn written<'a>(parts: impl Iterator<Item = Option<&'a Value>>) -> Option<String> {
    // In use further up the stack: a buffer of its own.
    let mut said = SCRATCH.with(|buffer| {
        let buffer = buffer.try_borrow_mut();
        buffer.map_or_else(|_| String::new(), |mut it| std::mem::take(&mut *it))
    });
    said.clear();
    for part in parts {
        let Some(part) = part else {
            no_longer_needed(said);
            return None;
        };
        if !part.write_display(&mut said) {
            // [`too_long`] is what the interpreter says of it.
            no_longer_needed(said);
            return None;
        }
    }
    Some(said)
}

/// The buffer that [`written`] gave is the thread's again.
pub fn no_longer_needed(said: String) {
    if said.capacity() <= SCRATCH_KEEP {
        SCRATCH.with(|buffer| {
            if let Ok(mut buffer) = buffer.try_borrow_mut() {
                *buffer = said;
            }
        });
    }
}

/// The text of this one value. `None` where there is no memory for it.
#[inline]
pub fn shown(v: &Value) -> Option<Value> {
    Some(match v {
        Value::Int(i @ 0..=255) => Value::Str(small_int(*i as u8)),
        Value::Int(i) => int_alone(*i),
        Value::Float(f) => float_alone(f.get()),
        v => return alone(v),
    })
}

/// The text of a value that isn't a number.
#[inline(never)]
fn alone(v: &Value) -> Option<Value> {
    text_of(std::iter::once(Some(v)))
}

/// The text of an int that isn't a small one.
#[inline(never)]
fn int_alone(i: i64) -> Value {
    Value::Str(Text::of_int(i))
}

/// The text of a float. It takes no buffer: how long it is is known when it's put together.
#[inline(never)]
fn float_alone(f: f64) -> Value {
    let text = plain_float(f, &mut [0; FLOAT]).and_then(|plain| Text::from_bytes(plain).ok());
    text.map_or_else(|| Value::str(format_float(f)), Value::Str)
}

thread_local! {
    /// The texts of the ints below 256, each made when the thread asks for it the first time:
    /// what [`small_int`] hands out. A word each lies in the thread's own storage, and a run
    /// that never writes such a number has no more than that.
    static SMALL: [std::cell::OnceCell<Text>; 256] =
        const { [const { std::cell::OnceCell::new() }; 256] };
}

/// The text of a small int. It's the thread's one text for that, shared as one character's is
/// ([`char_str`]): no block is taken for it and none is given back.
#[inline(never)]
fn small_int(i: u8) -> Text {
    // No table while the thread's own storage is being torn down.
    let shared = SMALL.try_with(|all| {
        let text = all.get(usize::from(i))?;
        Some(Text::clone(text.get_or_init(|| small_text(i))))
    });
    shared.ok().flatten().unwrap_or_else(|| small_text(i))
}

/// A text of its own for a small int.
#[cold]
#[inline(never)]
fn small_text(i: u8) -> Text {
    let text = Text::new(&i.to_string());
    let _ = Text::is_one_byte(&text);
    text
}

/// [`text_of`] what has another part: how long that is is known when it's written. So all
/// are written into the buffer, and the value is made from that.
#[inline(never)]
fn buffered<'a>(parts: impl Iterator<Item = Option<&'a Value>>) -> Option<Value> {
    let made = try_build_str(|out| {
        for part in parts {
            if !part.ok_or(())?.write_display(out) {
                return Err(());
            }
        }
        has_room(out.len() as u128).then_some(()).ok_or(())
    });
    made.ok()
}

thread_local! {
    /// The buffer [`build_str`] writes into: kept between strings, so
    /// building one allocates only the string itself.
    static SCRATCH: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

/// Longest string [`build_str`] keeps its buffer for: past it the buffer
/// is given back, so one long string does not stay allocated.
const SCRATCH_KEEP: usize = 64 * 1024;

/// A string value built by `write`, in one block: `write` appends to an
/// empty buffer the thread keeps (a fresh one when that buffer is in use
/// further up the stack), and the value is made from it with one copy.
/// What `luaL_Buffer` is to Lua: no `String` is made and dropped per
/// string built.
pub fn build_str(write: impl FnOnce(&mut String)) -> Value {
    match try_build_str(|out| {
        write(out);
        Ok::<(), std::convert::Infallible>(())
    }) {
        Ok(v) => v,
        Err(never) => match never {},
    }
}

/// [`build_str`] for a writer that can fail: its error comes back and no
/// value is made.
pub fn try_build_str<E>(write: impl FnOnce(&mut String) -> Result<(), E>) -> Result<Value, E> {
    SCRATCH.with(|cell| match cell.try_borrow_mut() {
        Ok(mut buf) => {
            buf.clear();
            let done = write(&mut buf);
            let v = done.map(|()| Value::Str(Text::read(&buf)));
            if buf.capacity() > SCRATCH_KEEP {
                *buf = String::new();
            }
            v
        }
        // In use further up the stack: a buffer of its own.
        Err(_) => {
            let mut own = String::new();
            write(&mut own)?;
            Ok(Value::Str(Text::read(&own)))
        }
    })
}

/// What `f` makes with the buffer of [`build_str`], as bytes. It's empty.
pub(crate) fn with_scratch<T>(f: impl FnOnce(&mut Vec<u8>) -> T) -> T {
    SCRATCH.with(|cell| {
        // In use further up the stack: a buffer of its own.
        let kept = cell
            .try_borrow_mut()
            .map(|mut kept| std::mem::take(&mut *kept));
        let mut bytes = kept.unwrap_or_default().into_bytes();
        bytes.clear();
        let made = f(&mut bytes);
        bytes.clear();
        if bytes.capacity() <= SCRATCH_KEEP {
            if let (Ok(mut kept), Ok(empty)) = (cell.try_borrow_mut(), String::from_utf8(bytes)) {
                *kept = empty;
            }
        }
        made
    })
}

thread_local! {
    /// One string for each of the 128 one-byte characters, at the
    /// character's own number: what [`char_str`] hands out. Made whole
    /// the first time the thread asks for one, and not before: a run
    /// that never takes a string apart has none of it.
    static ONE_BYTE: std::cell::OnceCell<Box<[Text]>> = const { std::cell::OnceCell::new() };
}

/// The strings of [`ONE_BYTE`].
#[cold]
#[inline(never)]
fn one_byte_strs() -> Box<[Text]> {
    let texts = (0u8..128).map(|byte| Text::new(char::from(byte).encode_utf8(&mut [0; 4])));
    texts
        .inspect(|text| assert!(Text::is_one_byte(text)))
        .collect()
}

/// A string of its own for the one character `c`.
#[inline]
fn fresh_char(c: char) -> Value {
    Value::str(&*c.encode_utf8(&mut [0; 4]))
}

/// The one character of `table`'s at `c`, shared, or a string of its
/// own for a character of more than one byte.
#[inline(always)]
fn char_from(table: &[Text], c: char) -> Value {
    match table.get(c as usize) {
        Some(shared) => Value::Str(Text::clone(shared)),
        None => fresh_char(c),
    }
}

/// The string of the one character `c`: what `s[i]`, a slice of one, and
/// each item of `for c in s`, `s.chars()` and `s.split("")` are.
///
/// A one-byte character is the thread's one string for it, shared: no
/// block is taken for it and none is given back when it is dropped. A
/// string is never changed where it lies, so two holders of one cannot
/// tell. Any other character is a string of its own.
#[inline]
pub fn char_str(c: char) -> Value {
    if c.is_ascii() {
        // No table while the thread's own storage is being torn down.
        let shared = ONE_BYTE.try_with(|table| char_from(table.get_or_init(one_byte_strs), c));
        if let Ok(shared) = shared {
            return shared;
        }
    }
    fresh_char(c)
}

/// For machine code: where the thread's one-byte characters lie, one text's
/// address behind the other ([`cig_native::Context::letters`]). They stay there
/// as long as the thread runs. Null as long as nobody has asked for one.
#[cfg_attr(not(target_pointer_width = "64"), allow(dead_code))]
pub(crate) fn letters() -> *const u64 {
    // A text is one word, the address of its block.
    const _: () = assert!(size_of::<Text>() == size_of::<usize>());
    let made = ONE_BYTE.try_with(|table| table.get().map(|all| all.as_ptr().cast()));
    made.ok().flatten().unwrap_or(std::ptr::null())
}

/// Every character of `text` as [`char_str`] gives it, first to last.
pub fn char_strs(text: &str) -> Vec<Value> {
    let mut out = Vec::with_capacity(chars_known(text));
    each_char(text, |c| out.push(c));
    out
}

/// [`char_strs`] added to `out`.
pub fn char_strs_into(text: &str, out: &mut Row<usize>) {
    out.reserve_exact(chars_known(text));
    each_char(text, |c| out.push(c));
}

/// How many characters `text` has, as far as room for them is asked for.
///
/// A text of one-byte characters has as many characters as bytes, and room
/// for exactly those is made. Any other text is not counted before it is
/// walked (counted on 20,000 two-byte characters, the count cost 2.2
/// instructions a character more than the room it saved): what they are put
/// into grows as a vector does.
fn chars_known(text: &str) -> usize {
    if text.is_ascii() {
        text.len()
    } else {
        0
    }
}

/// `put` with every character of `text` as [`char_str`] gives it.
#[inline(always)]
fn each_char(text: &str, mut put: impl FnMut(Value)) {
    if text.is_empty() {
        return;
    }
    let shared = ONE_BYTE.try_with(|table| {
        let table = table.get_or_init(one_byte_strs);
        text.chars().for_each(|c| put(char_from(table, c)));
    });
    if shared.is_err() {
        text.chars().for_each(|c| put(fresh_char(c)));
    }
}

/// Whether this thread has made its one-byte strings.
#[cfg(test)]
pub(crate) fn one_byte_strs_made() -> bool {
    ONE_BYTE.with(|table| table.get().is_some())
}

pub fn format_float(f: f64) -> String {
    let mut out = String::new();
    push_float(&mut out, f);
    out
}

/// More bytes than the text of a float takes that has no exponent: a sign, seventeen digits, a
/// point, and up to four zeros in front.
const FLOAT: usize = 32;

/// `f` as a script sees it, if that is nothing special: zero, or a number that is written without
/// an exponent.
///
/// The fewest digits that read back as `f`, and the nearest to it that has so many. The standard
/// library and `serde_json` agree in that, and the second way takes a tenth of the first one's
/// time. Only where two are equally near ([`is_halfway`]) each has its own rule, and a script
/// sees the first one's.
#[inline]
fn plain_float(f: f64, to: &mut [u8; FLOAT]) -> Option<&[u8]> {
    if let Some(all) = thousandths(f) {
        let many = in_thousandths(all, f.is_sign_negative(), to.first_chunk_mut()?);
        return to.get(..many);
    }
    if f != 0.0 && !(1e-4..1e16).contains(&f.abs()) {
        return None;
    }
    let mut rest = to.as_mut_slice();
    serde_json::to_writer(&mut rest, &f).ok()?;
    let left = rest.len();
    let text = to.get(..FLOAT - left)?;
    (!is_halfway(f, text)).then_some(text)
}

/// How many thousandths `f` is without its sign, if it's a whole number of them and no more than
/// twelve digits stand in front of its point. A price, a share, a sum of either, a whole number:
/// most floats that a script writes are such ones.
///
/// So many thousandths are the shortest number that reads back as `f`, which is what everybody
/// writes for it. They give `f` when they are divided by a thousand, so they do read back as it.
/// And they have fifteen digits at the most, and two numbers of so few digits never read back as
/// the same float, so there is no other one that is as short.
#[inline(always)]
fn thousandths(f: f64) -> Option<u64> {
    let size = f.abs();
    // (What is no number is zero thousandths here, and zero gives no such thing.)
    let all = (size * 1000.0 + 0.5) as i64;
    let is_it = all as f64 / 1000.0 == size && all < 1_000_000_000_000_000;
    is_it.then_some(all.unsigned_abs())
}

/// So many thousandths ([`thousandths`]) at the beginning of `to`, as a float is written: with
/// one to three digits behind the point. So many bytes it takes.
///
/// Below ten thousand all of it is one word. The digits in front of the point and those behind it
/// are taken apart at once, four and four, and the first one of the second four is always a zero:
/// there comes the point.
#[inline(never)]
fn in_thousandths(all: u64, is_negative: bool, to: &mut [u8; 24]) -> usize {
    const ZEROS: u64 = 0x3030_3030_3030_3030;
    let mut put = |at: usize, word: u64| {
        if let Some(to) = to.get_mut(at..).and_then(|to| to.first_chunk_mut()) {
            *to = word.to_le_bytes();
        }
    };
    // Zeros in front of the first digit, of so many.
    let gone = |digits: u64, most: u32| (digits.trailing_zeros() / 8).min(most);
    put(0, u64::from(b'-'));
    let mut at = usize::from(is_negative);
    let (whole, part) = (all / 1000, all % 1000);
    if whole < 10_000 {
        let digits = taken_apart(whole, part);
        let gone = gone(digits, 3);
        let empty = (digits.leading_zeros() / 8).min(2);
        put(at, (digits | 0x3030_302e_3030_3030) >> (8 * gone));
        return at + (8 - gone - empty) as usize;
    }
    let (front, back) = (whole / 100_000_000, whole % 100_000_000);
    let digits = taken_apart(back / 10_000, back % 10_000);
    if front == 0 {
        let gone = gone(digits, 7);
        put(at, (digits | ZEROS) >> (8 * gone));
        at += (8 - gone) as usize;
    } else {
        let front = taken_apart(front, 0);
        let gone = gone(front, 3);
        put(at, (front | ZEROS) >> (8 * gone));
        at += (4 - gone) as usize;
        put(at, digits | ZEROS);
        at += 8;
    }
    // Four digits again, of which the first one is always a zero: there comes the point.
    let digits = taken_apart(part, 0) as u32;
    let empty = (digits.leading_zeros() / 8).min(2);
    put(at, u64::from(digits | 0x3030_302e));
    at + (4 - empty) as usize
}

/// `f` at the beginning of `to`, if it's a whole number of [`thousandths`]: so many bytes it
/// takes.
///
/// (A call wherever it's asked for. In place in a loop over values of any kind, its constants
/// would be loaded each time that the loop begins, whether a float comes or not.)
#[inline(never)]
pub(crate) fn short_float(f: f64, to: &mut [u8; 24]) -> Option<usize> {
    Some(in_thousandths(thousandths(f)?, f.is_sign_negative(), to))
}

/// The four digits of `a` and behind them those of `b`, each in a byte, the first one in the
/// lowest. Both are less than ten thousand.
///
/// Both are divided at once, in one word: by a hundred, and then each of the pairs by ten. For
/// numbers so small the products say exactly what a division would.
#[inline(always)]
pub(crate) fn taken_apart(a: u64, b: u64) -> u64 {
    let fours = a | (b << 32);
    let hundreds = ((fours * 5_243) >> 19) & 0x0000_007f_0000_007f;
    let pairs = hundreds | ((fours - hundreds * 100) << 16);
    let tens = ((pairs * 103) >> 10) & 0x000f_000f_000f_000f;
    tens | ((pairs - tens * 10) << 8)
}

/// Whether `f` lies in the middle between two numbers that have as many digits behind the point
/// as `text` has, which is one of them: 1606741929429933.25 between ..33.2 and ..33.3.
///
/// A float with `n` bits behind the point has `n` digits there, and the last one is a five. It's
/// in the middle if `text` has one less. (Of a text with a number behind the point there are 21
/// at the most.)
#[inline]
fn is_halfway(f: f64, text: &[u8]) -> bool {
    let bits = f.to_bits();
    let ends = 1075 - (bits >> 52 & 0x7ff) as i64 - i64::from((bits | 1 << 52).trailing_zeros());
    if !(2..=21).contains(&ends) {
        return false;
    }
    let digits = text.iter().rev().position(|b| *b == b'.');
    digits.is_some_and(|digits| digits as i64 + 1 == ends)
}

/// `f` as a script sees it, appended to `out`.
fn push_float(out: &mut String, f: f64) {
    let mut place = [0; FLOAT];
    let plain = plain_float(f, &mut place).and_then(|plain| std::str::from_utf8(plain).ok());
    match plain {
        Some(plain) => out.push_str(plain),
        None => push_odd_float(out, f),
    }
}

/// [`push_float`] for one that is very large, very small, or no number.
#[cold]
#[inline(never)]
fn push_odd_float(out: &mut String, f: f64) {
    use std::fmt::Write;
    // Writing to a `String` can't fail.
    let _ = if f.is_nan() {
        out.write_str("nan")
    } else if f.is_infinite() {
        out.write_str(if f > 0.0 { "inf" } else { "-inf" })
    } else if f.abs() >= 1e16 {
        // Past sixteen digits Display prints a bare integer that reads as
        // an int; Debug keeps the exponent form, which is still a float.
        write!(out, "{f:?}")
    } else if f.fract() == 0.0 {
        write!(out, "{f:.1}")
    } else {
        write!(out, "{f}")
    };
}

fn is_plain_ident(s: &str) -> bool {
    let mut chars = s.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// [`write_quoted`] has no more than so many bytes for one of the text's.
const WIDEST: usize = 6;

/// How many bytes [`write_quoted`] has for `s`.
fn quoted_length(s: &str) -> u128 {
    let each = s.chars().map(|c| match c {
        '"' | '\\' | '\n' | '\t' | '\r' | '$' => 2,
        '\0'..='\u{f}' => 5,
        c if c.is_control() => 6,
        c => c.len_utf8() as u128,
    });
    2 + each.sum::<u128>()
}

fn write_quoted(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '$' => out.push_str("\\$"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{{{:x}}}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

// ----- resource ceilings -----------------------------------------------------------

/// Largest value the runtime will build in one go, in bytes. `CIG_MAX_ALLOC`
/// overrides the default of 256 MiB. A request above it is a diagnostic
/// (E514), never an allocation failure that aborts the process.
///
/// Until 31 December 2026 only a repeat, a width, `extend`, `range` and a file read asked it, and a
/// script could come by with a longer text that it put together. No release lowers a limit
/// (`docs/COMPATIBILITY.md`), so everybody else asks [`check_room`].
pub fn max_alloc() -> usize {
    asked_for().unwrap_or(256 * 1024 * 1024)
}

/// What `CIG_MAX_ALLOC` says.
fn asked_for() -> Option<usize> {
    use std::sync::OnceLock;
    static LIMIT: OnceLock<Option<usize>> = OnceLock::new();
    *LIMIT.get_or_init(|| {
        let said = std::env::var("CIG_MAX_ALLOC").ok()?;
        said.parse::<usize>().ok().filter(|v| *v > 0)
    })
}

/// Whether a value of `bytes` can be made: up to [`max_alloc`] any can. Above that there has to
/// be memory for it, and a ceiling that somebody has set holds for everything.
#[inline]
pub fn has_room(bytes: u128) -> bool {
    may_be(bytes, false)
}

/// [`max_alloc`] for whoever asks all the time. It's 0 until somebody has asked for more than that.
static MOST: AtomicUsize = AtomicUsize::new(0);

/// [`has_room`] for a value that gets longer where it lies. If it `fits` into the memory that it
/// has, only a ceiling that somebody has set can say no.
#[inline]
fn may_be(bytes: u128, fits: bool) -> bool {
    bytes <= MOST.load(Ordering::Relaxed) as u128 || a_large_one_may_be(bytes, fits)
}

#[cold]
#[inline(never)]
fn a_large_one_may_be(bytes: u128, fits: bool) -> bool {
    MOST.store(max_alloc(), Ordering::Relaxed);
    bytes <= max_alloc() as u128 || (asked_for().is_none() && (fits || crate::room::has(bytes)))
}

/// So long a text may get before somebody looks how long all of it will be ([`LONG`]).
#[inline]
pub(crate) fn until_a_look() -> usize {
    match MOST.load(Ordering::Relaxed) {
        0 => max_alloc().min(LONG),
        most => most.min(LONG),
    }
}

/// From here on whoever puts a text together of parts that say how long they are makes none that
/// there is no memory for ([`cig_native::text::judged_by`]).
pub(crate) fn texts_are_judged() {
    cig_native::text::judged_by(max_alloc(), |len, fits| may_be(len as u128, fits));
}

/// Refuse to build `bytes` bytes for `what` where [`has_room`] says no.
#[inline]
pub fn check_room(bytes: u128, what: &str, span: Span) -> Result<(), Diagnostic> {
    match has_room(bytes) {
        true => Ok(()),
        false => Err(no_room(&format!("{what} would need {bytes} bytes"), span)),
    }
}

/// [`check_room`] for a list of `values` values.
pub fn check_list(values: usize, what: &str, span: Span) -> Result<(), Diagnostic> {
    check_room(bytes_of(values), what, span)
}

/// [`has_room`] for a list of `values` values.
#[inline]
pub fn has_room_for(values: usize) -> bool {
    has_room(bytes_of(values))
}

/// Whether a list may have so many `values`, which `fit` into the memory that it has or don't. That
/// is asked where a list takes in another. Numbers that lie by themselves are counted as values too:
/// a ceiling that somebody has set stops a script at the same length, however its lists lie.
#[inline]
pub(crate) fn may_have(values: usize, fit: bool) -> bool {
    may_be(bytes_of(values), fit)
}

fn bytes_of(values: usize) -> u128 {
    values as u128 * std::mem::size_of::<Value>() as u128
}

/// [`has_room_for`] a list of all characters of `text`. It counts them only where that matters.
#[inline]
pub(crate) fn has_room_for_characters(text: &Text) -> bool {
    has_room_for(text.len()) || has_room_for(Text::characters(text))
}

/// Values that come one by one, and nobody knows how many there will be. Whether there is memory
/// for them is asked again and again once there are many ([`has_room`]).
pub(crate) struct Found {
    all: Vec<Value>,
    most: usize,
    are_too_many: bool,
}

impl Found {
    pub fn new() -> Found {
        Found {
            all: Vec::new(),
            most: max_alloc() / std::mem::size_of::<Value>(),
            are_too_many: false,
        }
    }

    /// One more. Those behind the last one that there was memory for are left out.
    #[inline]
    pub fn push(&mut self, v: Value) {
        if self.all.len() < self.most || self.may_have_more() {
            self.all.push(v);
        }
    }

    #[cold]
    fn may_have_more(&mut self) -> bool {
        self.are_too_many = self.are_too_many || !has_room_for(self.next());
        if !self.are_too_many {
            self.most = self.next();
        }
        !self.are_too_many
    }

    /// How many there may be when somebody asks again.
    fn next(&self) -> usize {
        self.all.len() + LONG / std::mem::size_of::<Value>()
    }

    /// All of them as a list, or the error that there are too many.
    pub fn list(self, what: &str, span: Span) -> Result<Value, Diagnostic> {
        match self.are_too_many {
            true => Err(no_room(
                &format!("the list that {what} gives would be too long"),
                span,
            )),
            false => Ok(Value::list(self.all)),
        }
    }
}

/// The text of a value, or of several, that there is no memory for ([`Value::write_display`]).
#[cold]
pub fn too_long(span: Span) -> Diagnostic {
    let error = no_room("the text of this would be too long", span);
    match asked_for() {
        Some(_) => error,
        None => error.with_hint(
            "exhale a part of it, or its len(). A list that holds the same one many times has them all in its text",
        ),
    }
}

#[cold]
fn no_room(wants: &str, span: Span) -> Diagnostic {
    let (than, hint) = match asked_for() {
        Some(limit) => (
            format!("the ceiling of {limit} bytes"),
            "work in smaller pieces, or raise the ceiling with CIG_MAX_ALLOC=<bytes>",
        ),
        None => ("there is memory for".to_string(), "work in smaller pieces"),
    };
    crate::diagnostics::runtime(format!("{wants}, more than {than}"))
        .code("E514")
        .at(span)
        .with_hint(hint)
}

/// There is no memory for so much of `what`, whatever the ceiling is.
#[cold]
pub(crate) fn no_memory(what: &str, span: Span) -> Diagnostic {
    let more = format!("{what} would need more than there is memory for");
    let error = crate::diagnostics::runtime(more).code("E514").at(span);
    error.with_hint("work in smaller pieces")
}

/// Refuse to build `bytes` bytes for `what` when it is over the ceiling.
pub fn check_alloc(bytes: u128, what: &str, span: Span) -> Result<(), Diagnostic> {
    let limit = max_alloc() as u128;
    if bytes > limit {
        return Err(crate::diagnostics::runtime(format!(
            "{what} would need {bytes} bytes, over the ceiling of {limit}"
        ))
        .code("E514")
        .at(span)
        .with_hint("work in smaller pieces, or raise the ceiling with CIG_MAX_ALLOC=<bytes>"));
    }
    Ok(())
}

/// What [`check_values`] counts a value at, in bytes: the language's unit,
/// and not what a value takes on this machine now. A value took 24 bytes
/// when the ceiling was set (16 where pointers are 32 bits) and takes 16
/// since a string is one word. A script is refused at the length it always
/// was, with the number it always was: no release lowers a limit
/// (`docs/COMPATIBILITY.md`), and none has to move this one.
pub const COUNTED: u128 = if cfg!(target_pointer_width = "64") {
    24
} else {
    16
};

/// [`check_alloc`] for `values` values.
pub fn check_values(values: u128, what: &str, span: Span) -> Result<(), Diagnostic> {
    check_alloc(values.saturating_mul(COUNTED), what, span)
}

// ----- argument helpers for builtins ------------------------------------------

pub fn expect_str<'a>(
    args: &'a [Value],
    i: usize,
    fname: &str,
    span: Span,
) -> Result<&'a str, Diagnostic> {
    Ok(expect_text(args, i, fname, span)?)
}

/// [`expect_str`], as the text itself: what is asked for its characters by
/// their places, which a text remembers something about ([`Text::is_one_byte`]).
pub fn expect_text<'a>(
    args: &'a [Value],
    i: usize,
    fname: &str,
    span: Span,
) -> Result<&'a Text, Diagnostic> {
    match args.get(i) {
        Some(Value::Str(s)) => Ok(s),
        Some(other) => Err(arg_type(fname, i, "a string", other, span)),
        None => Err(type_error(format!("{fname}: missing argument {}", i + 1))
            .code("E401")
            .at(span)),
    }
}

/// [`expect_str`], with the string itself and not its text: for a
/// builtin that keeps it as a map's key, which the map then shares.
pub fn expect_key<'a>(
    args: &'a [Value],
    i: usize,
    fname: &str,
    span: Span,
) -> Result<&'a crate::shape::Key, Diagnostic> {
    match args.get(i) {
        Some(Value::Str(s)) => Ok(s),
        Some(other) => Err(arg_type(fname, i, "a string", other, span)),
        None => Err(type_error(format!("{fname}: missing argument {}", i + 1))
            .code("E401")
            .at(span)),
    }
}

pub fn expect_int(args: &[Value], i: usize, fname: &str, span: Span) -> Result<i64, Diagnostic> {
    match args.get(i) {
        Some(Value::Int(v)) => Ok(*v),
        Some(Value::Float(f)) if f.get().fract() == 0.0 => Ok(f.get() as i64),
        Some(other) => Err(arg_type(fname, i, "an int", other, span)),
        None => Err(type_error(format!("{fname}: missing argument {}", i + 1))
            .code("E401")
            .at(span)),
    }
}

pub fn expect_num(args: &[Value], i: usize, fname: &str, span: Span) -> Result<f64, Diagnostic> {
    match args.get(i) {
        Some(v) => v
            .as_f64()
            .ok_or_else(|| arg_type(fname, i, "a number", v, span)),
        None => Err(type_error(format!("{fname}: missing argument {}", i + 1))
            .code("E401")
            .at(span)),
    }
}

pub fn expect_list<'a>(
    args: &'a [Value],
    i: usize,
    fname: &str,
    span: Span,
) -> Result<&'a List, Diagnostic> {
    match args.get(i) {
        Some(Value::List(l)) => Ok(l),
        Some(other) => Err(arg_type(fname, i, "a list", other, span)),
        None => Err(type_error(format!("{fname}: missing argument {}", i + 1))
            .code("E401")
            .at(span)),
    }
}

pub fn expect_map<'a>(
    args: &'a [Value],
    i: usize,
    fname: &str,
    span: Span,
) -> Result<&'a Map, Diagnostic> {
    match args.get(i) {
        Some(Value::Map(m)) => Ok(m),
        Some(other) => Err(arg_type(fname, i, "a map", other, span)),
        None => Err(type_error(format!("{fname}: missing argument {}", i + 1))
            .code("E401")
            .at(span)),
    }
}

pub fn expect_func(args: &[Value], i: usize, fname: &str, span: Span) -> Result<Value, Diagnostic> {
    match args.get(i) {
        Some(v @ (Value::Func(_) | Value::Builtin(_))) => Ok(v.clone()),
        Some(other) => Err(arg_type(fname, i, "a function", other, span)),
        None => Err(type_error(format!("{fname}: missing argument {}", i + 1))
            .code("E401")
            .at(span)),
    }
}

pub fn opt_str<'a>(
    args: &'a [Value],
    i: usize,
    fname: &str,
    span: Span,
) -> Result<Option<&'a str>, Diagnostic> {
    match args.get(i) {
        None | Some(Value::Null) => Ok(None),
        _ => expect_str(args, i, fname, span).map(Some),
    }
}

pub fn opt_map<'a>(
    args: &'a [Value],
    i: usize,
    fname: &str,
    span: Span,
) -> Result<Option<&'a Map>, Diagnostic> {
    match args.get(i) {
        None | Some(Value::Null) => Ok(None),
        _ => expect_map(args, i, fname, span).map(Some),
    }
}

fn arg_type(fname: &str, i: usize, expected: &str, got: &Value, span: Span) -> Diagnostic {
    type_error(format!(
        "{fname}: argument {} must be {expected}, got {} ({})",
        i + 1,
        got.type_name(),
        got.brief(40)
    ))
    .code("E402")
    .at(span)
}

pub fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let cut: String = s.chars().take(max.saturating_sub(1)).collect();
        format!("{cut}…")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `[1]` in a list that has it twice, in one that has that one twice, and so on.
    fn twice_in_each(times: usize) -> Value {
        let mut l = Value::list(vec![Value::Int(1)]);
        for _ in 0..times {
            l = Value::list(vec![l.clone(), l]);
        }
        l
    }

    /// Nobody writes the text of a value that's longer than there is memory for, and it's known
    /// before much of it is written.
    #[test]
    fn a_text_that_no_machine_holds_is_not_written() {
        let l = twice_in_each(60);
        let before = "a line: ".to_string();
        let mut out = before.clone();
        let mut most = Most {
            bytes: 1000,
            of: Some((&l, out.len())),
        };
        assert!(!l.write_repr(&mut out, 0, &mut most));
        assert!(
            out.starts_with(&before) && out.len() < 1100,
            "{}",
            out.len()
        );
        // Each `[1]` has a comma and a blank behind it, or a bracket on each side of a pair.
        assert_eq!(l.text_length(), Some(7 * (1 << 60) - 4));
        // Ten times is a text like any other, however little is written without a question.
        let l = twice_in_each(10);
        let (mut out, mut most) = (
            String::new(),
            Most {
                bytes: 10,
                of: Some((&l, 0)),
            },
        );
        assert!(l.write_repr(&mut out, 0, &mut most));
        assert_eq!((out.len(), &out), (7 * 1024 - 4, &l.repr()));
    }

    #[test]
    fn how_long_a_text_is_is_known_without_it() {
        let kernel = crate::burn::Kernel::ephemeral(crate::burn::Mode::Run);
        let mut interp = Interp::new(kernel);
        for text in [
            "[]",
            "{}",
            "[[], {}, null]",
            "[1, -20, 2.500001, true, false, null]",
            "{a: 1, b: [-1.23456, \"x\"], \"c d\": {d: [[], [1234567890123456789]]}}",
            "[[[[[7]]]]]",
        ] {
            let program = crate::syntax::parse(&format!("exhale {text}")).expect("parses");
            let is = match program.body.first() {
                Some(crate::syntax::ast::Stmt::Exhale { values, .. }) => values.first(),
                _ => None,
            };
            let env = interp.globals.clone();
            let v = interp.eval(is.expect("a value"), &env).expect("a value");
            assert_eq!(v.text_length(), Some(v.repr().len() as u128), "{text}");
        }
        // One that contains itself is written as deep as any value, and that's no more than a
        // few kilobytes if it's in there once. If it's in there twice nobody has the room.
        for times in [1, 2] {
            let ring = Value::list(vec![Value::Int(1)]);
            if let Value::List(l) = &ring {
                for _ in 0..times {
                    l.borrow_mut().push(ring.copy());
                }
            }
            let length = ring.text_length();
            match times {
                1 => assert_eq!(length, Some(ring.repr().len() as u128)),
                _ => assert!(length > Some(1 << 100)),
            }
            if let Value::List(l) = &ring {
                l.borrow_mut().clear();
            }
        }
        // Two that hold each other, by a map's key each time.
        let map = |key: &str| Value::map([(key.to_string(), Value::Null)].into_iter().collect());
        let (a, b) = (map("b"), map("a a"));
        for (one, key, other) in [(&a, "b", &b), (&b, "a a", &a)] {
            if let Value::Map(m) = one {
                m.borrow_mut().insert(key.into(), other.copy());
            }
        }
        assert_eq!(a.text_length(), Some(a.repr().len() as u128));
        if let Value::Map(m) = &a {
            m.borrow_mut().insert("b".into(), Value::Null);
        }
        // Nobody looks through a large one for that.
        let many = |n: i64| Value::list((0..n).map(Value::Int).collect());
        assert_eq!(many(10_000).text_length(), Some(58_890));
        assert_eq!(many(LOOKED_AT as i64).text_length(), None);
    }

    /// A message has the beginning of a value, whatever the value is.
    #[test]
    fn what_a_message_says_of_a_value_is_cut_while_its_written() {
        assert_eq!(twice_in_each(60).brief(8), "[[[[[[[…");
        for (v, most) in [
            (twice_in_each(3), 40),
            (twice_in_each(3), 200),
            (Value::str("a \"quoted\" text\n".repeat(50)), 40),
            (Value::str("ééééé"), 7),
            (Value::str("ééééé"), 6),
            (Value::Int(-5), 2),
            (Value::Int(-55), 2),
        ] {
            assert_eq!(
                v.brief(most),
                truncate(&v.repr(), most),
                "{most} of {}",
                v.repr()
            );
        }
    }

    #[test]
    fn repr_round_trips_data() {
        let mut m = IndexMap::new();
        m.insert("a".to_string(), Value::Int(1));
        m.insert(
            "b c".to_string(),
            Value::list(vec![Value::float(2.0), Value::str("x\"y")]),
        );
        let v = Value::map(m);
        assert_eq!(v.repr(), r#"{a: 1, "b c": [2.0, "x\"y"]}"#);
        assert_eq!(Value::float(2.5).repr(), "2.5");
        assert_eq!(Value::str("plain").display(), "plain");
    }

    /// Every float is the bits it was, and a bool is its first byte
    /// whatever lies behind it: machine code writes that byte alone.
    #[test]
    fn a_float_and_a_bool_are_words_that_read_back_as_they_were() {
        for x in [
            0.0,
            -0.0,
            1.5,
            -1e300,
            f64::MIN_POSITIVE / 2.0,
            f64::INFINITY,
            f64::NAN,
            f64::from_bits(0x7ff0_0000_dead_beef),
        ] {
            assert_eq!(Real::new(x).get().to_bits(), x.to_bits());
            assert_eq!(
                Value::float(x).as_f64().map(f64::to_bits),
                Some(x.to_bits())
            );
        }
        for b in [false, true] {
            assert_eq!(Truth::new(b).get(), b);
            assert_eq!(Value::bool(b).truthy(), b);
        }
        assert!(!Truth(0xdead_beef_dead_be00).get());
        assert!(Truth(0xdead_beef_dead_be01).get());
    }

    #[test]
    fn equality_and_truthiness() {
        assert!(Value::Int(1).equals(&Value::float(1.0)));
        assert!(!Value::Int(1).equals(&Value::str("1")));
        assert!(Value::list(vec![Value::Int(1)]).equals(&Value::list(vec![Value::Int(1)])));
        assert!(!Value::list(vec![]).truthy());
        assert!(Value::str("x").truthy());
        assert!(!Value::Null.truthy());
    }

    #[test]
    fn maps_are_equal_by_their_keys_whatever_their_order_and_their_shapes() {
        use crate::shape::{Entries, NONE};
        let record = |fields: &[(&str, i64)]| {
            let mut e = Entries::new();
            for (name, v) in fields {
                e.add_field(name, Value::Int(*v));
            }
            Value::record(e)
        };
        let shape_of = |v: &Value| match v {
            Value::Map(m) => m.borrow().shape(),
            _ => NONE,
        };
        // One shape: compared place by place.
        let (a, b) = (record(&[("x", 1), ("y", 2)]), record(&[("x", 1), ("y", 2)]));
        assert_eq!(shape_of(&a), shape_of(&b));
        assert_ne!(shape_of(&a), NONE);
        assert!(a.equals(&b) && b.equals(&a));
        assert!(!a.equals(&record(&[("x", 1), ("y", 3)])));
        // The same keys in another order are another shape and the same
        // map; a value at another key's place is not.
        let turned = record(&[("y", 2), ("x", 1)]);
        assert_ne!(shape_of(&turned), shape_of(&a));
        assert!(a.equals(&turned) && turned.equals(&a));
        assert!(!a.equals(&record(&[("y", 1), ("x", 2)])));
        // A map with no shape, and maps of other keys and other sizes.
        let mut plain = IndexMap::new();
        plain.insert("y".to_string(), Value::float(2.0));
        plain.insert("x".to_string(), Value::Int(1));
        let plain = Value::map(plain);
        assert_eq!(shape_of(&plain), NONE);
        assert!(a.equals(&plain) && plain.equals(&a));
        assert!(!a.equals(&record(&[("x", 1), ("z", 2)])));
        assert!(!a.equals(&record(&[("x", 1)])));
        assert!(!a.equals(&record(&[("x", 1), ("y", 2), ("z", 3)])));
        // A map that holds itself, compared with its like of one shape.
        let (p, q) = (
            record(&[("n", 1), ("me", 0)]),
            record(&[("n", 1), ("me", 0)]),
        );
        for v in [&p, &q] {
            let Value::Map(m) = v else { unreachable!() };
            m.borrow_mut().add_field("me", v.clone());
        }
        assert!(p.equals(&q));
        // Undo the two cycles so the maps are freed.
        for v in [&p, &q] {
            let Value::Map(m) = v else { unreachable!() };
            m.borrow_mut().add_field("me", Value::Null);
        }
    }

    fn placeholder_builtin(_: &mut Interp, _: &[Value], _: Span) -> Result<Value, Diagnostic> {
        Ok(Value::Null)
    }

    fn sample_values() -> Vec<Value> {
        use crate::interp::env::Scope;
        use crate::syntax::ast::{Block, Pending};
        let empty_block = Rc::new(Block {
            stmts: Vec::new(),
            span: Span::default(),
            pending: Pending::default(),
        });
        let func = Rc::new(Function::walked(
            None,
            &Rc::from([]),
            FnCode::Block(empty_block),
            &Scope::root(),
        ));
        let builtin = Rc::new(Builtin {
            name: "noop",
            effect: Effect::Pure,
            min_args: 0,
            max_args: Some(0),
            func: BuiltinFn::With(placeholder_builtin),
            calls_back: false,
            repeats: true,
            changes: false,
        });
        let module = Rc::new(Module {
            name: "noop",
            items: IndexMap::new(),
        });
        let chain = Rc::new(Chain {
            name: "noop".to_string(),
            steps: Vec::new(),
        });
        vec![
            Value::Null,
            Value::bool(true),
            Value::Int(0),
            Value::float(0.0),
            Value::str("x"),
            Value::list(Vec::new()),
            Value::map(IndexMap::new()),
            Value::Func(func),
            Value::Builtin(builtin),
            Value::Module(module),
            Value::Chain(chain),
        ]
    }

    #[test]
    fn tag_agrees_with_cig_native_name() {
        // Each kind of value reports a tag whose name in cig-native is
        // the value's own type_name, with the one carve-out: a built-in
        // function says "function" through type_name but reads as
        // "builtin" by tag.
        let values = sample_values();
        assert_eq!(values.len(), cig_native::value::TAG_COUNT as usize);
        for v in &values {
            let tag_name = cig_native::value::name(v.tag());
            if matches!(v, Value::Builtin(_)) {
                assert_eq!(tag_name, Some("builtin"));
                assert_eq!(v.type_name(), "function");
            } else {
                assert_eq!(tag_name, Some(v.type_name()));
            }
        }
    }

    #[test]
    fn tag_has_a_single_bit_set_in_the_lattice() {
        use cig_native::tagset::TagSet;
        for v in sample_values() {
            let s = TagSet::of(v.tag()).expect("every value's tag is a tag");
            assert_eq!(s.len(), 1);
            assert!(s.has(v.tag()));
        }
    }
}

#[cfg(test)]
mod writer_tests {
    use super::*;

    #[test]
    fn push_int_writes_what_display_writes() {
        let mut probe = vec![
            0,
            1,
            -1,
            9,
            10,
            -10,
            99,
            100,
            i64::MAX,
            i64::MIN,
            i64::MIN + 1,
        ];
        let mut x: i64 = 7;
        for _ in 0..200 {
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            probe.push(x);
            probe.push(x >> 33);
        }
        // Every count of digits, at its first and last number, both signs.
        let mut ten: i64 = 1;
        for _ in 0..18 {
            ten *= 10;
            for n in [ten - 1, ten, ten + 1] {
                probe.push(n);
                probe.push(-n);
            }
        }
        for i in probe {
            let mut out = String::from("k");
            push_int(&mut out, i);
            assert_eq!(out, format!("k{i}"));
            assert_eq!(int_text(i, &mut [0u8; 20]), i.to_string());
            assert_eq!(Value::Int(i).display(), i.to_string());
            assert_eq!(Value::Int(i).repr(), i.to_string());
        }
    }

    #[test]
    fn the_buffer_is_lent_as_bytes_from_wherever_it_is() {
        let word = |more: &str| {
            with_scratch(|out| {
                assert!(out.is_empty());
                out.extend_from_slice(more.as_bytes());
                // Somebody asks for it while it's lent.
                let inner = build_str(|o| o.push_str("cd"));
                out.extend_from_slice(inner.display().as_bytes());
                Text::from_bytes(out).expect("a text").to_string()
            })
        };
        assert_eq!(word("ab"), "abcd");
        // And while it's in use up the stack.
        let v = build_str(|out| {
            out.push('<');
            out.push_str(&word("é"));
            out.push('>');
        });
        assert_eq!(v.display(), "<écd>");
        assert_eq!(word(&"x".repeat(SCRATCH_KEEP)).len(), SCRATCH_KEEP + 2);
        assert_eq!(word("").len(), 2);
        assert!(Text::from_bytes(b"\xc3").is_err());
    }

    /// A float with up to three digits behind the point and up to twelve in front of it goes the
    /// short way, and no other one does. It gets the text that it has anywhere.
    #[test]
    fn a_float_of_few_digits_goes_the_short_way() {
        let short = |f: f64| {
            let mut to = [b'?'; 24];
            let many = short_float(f, &mut to)?;
            let want = serde_json::to_string(&f).expect("a number");
            assert_eq!(&to[..many], want.as_bytes(), "{want}");
            Some(want)
        };
        let mut all: Vec<u64> = (0..20_000).chain((10..11_000).map(|n| n * 997)).collect();
        // Each length, from its first number to its last, and any between.
        let mut any = 1_u64;
        for digits in 1..=15 {
            let ten = 10_u64.pow(digits);
            all.extend([ten / 10, ten / 10 + 1]);
            all.extend([1, 10, 100, 1000].map(|less| ten.saturating_sub(less)));
            for _ in 0..500 {
                any = any.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                all.extend([any % ten, any % ten / 10 * 10, any % ten / 1000 * 1000]);
            }
        }
        for thousandths in all {
            let f = thousandths as f64 / 1000.0;
            assert!(short(f).is_some() && short(-f).is_some(), "{f}");
            // The ones beside it have more digits.
            let beside = [f.to_bits() + 1, f.to_bits().saturating_sub(1)].map(f64::from_bits);
            for other in beside.into_iter().filter(|other| *other != f) {
                assert_eq!(short(other), None, "{other}");
            }
        }
        let others = [
            1e12,
            1_234_567_890_123.5,
            0.0001,
            0.3333,
            1.0 / 3.0,
            1e300,
            5e-324,
        ];
        for f in others
            .into_iter()
            .chain([f64::NAN, f64::INFINITY, f64::NEG_INFINITY])
        {
            assert_eq!(short_float(f, &mut [0; 24]), None, "{f}");
        }
    }

    /// The standard library's way is the measure: `{}` gives the fewest digits that read back,
    /// `{:.1}` a whole number with a zero behind the point.
    #[test]
    fn a_float_is_written_as_the_standard_library_writes_it() {
        let want = |f: f64| match f {
            f if f.is_nan() => "nan".to_string(),
            f if f.is_infinite() => if f > 0.0 { "inf" } else { "-inf" }.to_string(),
            f if f.abs() >= 1e16 => format!("{f:?}"),
            f if f.fract() == 0.0 => format!("{f:.1}"),
            f => format!("{f}"),
        };
        let mut plain = 0;
        let mut holds = |f: f64| {
            let want = want(f);
            assert_eq!(format_float(f), want, "{:x}", f.to_bits());
            let said = shown(&Value::float(f)).expect("a text").display();
            assert_eq!(said, want, "{:x}", f.to_bits());
            plain += usize::from(plain_float(f, &mut [0; FLOAT]).is_some());
        };
        // Each with the floats beside it: where an exponent begins, where whole numbers are no
        // longer all there, the smallest and the largest.
        let hard = [
            0.0,
            5e-324,
            1e-310,
            f64::MIN_POSITIVE,
            1e-300,
            1e-5,
            1e-4,
            0.1,
            0.3,
            0.5,
            1.0,
            2.5,
            1e15,
            // In the middle: they end in .25, .75 and .125.
            6_426_967_717_719_733.0 / 4.0,
            2_251_799_813_685_251.0 / 4.0,
            562_949_953_421_313.0 / 8.0,
            9_007_199_254_740_993.0,
            1e16,
            1e22,
            1e23,
            f64::MAX,
        ];
        for f in hard {
            for bits in [f.to_bits().max(1) - 1, f.to_bits(), f.to_bits() + 1] {
                holds(f64::from_bits(bits));
                holds(-f64::from_bits(bits));
            }
        }
        holds(f64::NAN);
        let mut word = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = || {
            word ^= word << 13;
            word ^= word >> 7;
            word ^= word << 17;
            word
        };
        let few = 2_000;
        for _ in 0..few {
            // Any bits; a number as people write them; one with all its digits in the range that
            // both ways write alike; a whole one; one below the smallest with all its digits.
            let bits = next();
            holds(f64::from_bits(bits));
            let ten = 10_f64.powi((bits % 7) as i32);
            holds((next() % 100_000_000) as f64 / ten);
            let exponent = 1023 - 14 + bits % 68;
            holds(f64::from_bits(exponent << 52 | next() >> 12));
            holds((next() >> (11 + bits % 40)) as f64);
            holds(f64::from_bits(next() >> 12));
            // Few bits behind the point and many in front: one in ten lies in the middle.
            holds((next() >> (11 + bits % 12)) as f64 / [4.0, 8.0, 32.0][(bits % 3) as usize]);
        }
        assert!(plain > 2 * few, "{plain} were written the fast way");
    }

    /// Some of them are written before the text is put together, and more than that, or a very
    /// large one, by the buffer.
    #[test]
    fn a_text_has_its_floats_wherever_they_stand() {
        let of = [
            Value::float(0.1),
            Value::str("\u{e9} "),
            Value::float(-12.0),
            Value::Int(7),
            Value::float(1e300),
            Value::float(0.25),
            Value::list(vec![Value::float(0.5)]),
            Value::Null,
        ];
        let mut pick = 1_u64;
        for _ in 0..4_000 {
            pick = pick
                .wrapping_mul(0x5851_f42d_4c95_7f2d)
                .wrapping_add(0x1405_7b7e_f767_814f);
            let many = (pick >> 9) % 9;
            let all: Vec<&Value> = (0..many)
                .map(|n| &of[(pick >> (12 + 4 * n)) as usize % of.len()])
                .collect();
            let want: String = all.iter().map(|v| v.display()).collect();
            let got = text_of(all.iter().map(|v| Some(*v))).expect("each is there");
            assert_eq!(got.display(), want);
            let Value::Str(got) = got else {
                panic!("no text")
            };
            assert_eq!(Text::is_one_byte(&got), want.is_ascii(), "{want}");
        }
        let gone = [Some(&of[0]), None];
        assert!(text_of(gone.into_iter()).is_none());
    }

    #[test]
    fn a_small_int_has_one_text_for_all_who_ask() {
        for i in [0, 1, 7, 9, 10, 99, 100, 128, 254, 255] {
            let (Some(Value::Str(one)), Some(Value::Str(other))) =
                (shown(&Value::Int(i)), shown(&Value::Int(i)))
            else {
                panic!("two texts")
            };
            assert_eq!(&*one, i.to_string().as_str());
            assert!(
                Text::ptr_eq(&one, &other) && Text::is_known_one_byte(&one),
                "{i}"
            );
        }
        // Any other is a text of its own, and so is a number that isn't an int.
        for v in [
            Value::Int(256),
            Value::Int(-1),
            Value::Int(i64::MIN),
            Value::float(7.0),
        ] {
            let (Some(Value::Str(one)), Some(Value::Str(other))) = (shown(&v), shown(&v)) else {
                panic!("two texts")
            };
            assert_eq!(&*one, v.display().as_str());
            assert!(!Text::ptr_eq(&one, &other), "{}", v.repr());
        }
        // Who makes it longer has another one.
        let Some(Value::Str(mut mine)) = shown(&Value::Int(42)) else {
            panic!("a text")
        };
        assert!(!grows(&mut mine, std::iter::once(Some(&Value::Int(7)))));
        assert_eq!(shown(&Value::Int(42)).expect("a text").display(), "42");
    }

    #[test]
    fn build_str_inside_build_str_gets_its_own_buffer() {
        let v = build_str(|out| {
            out.push_str("ab");
            let inner = build_str(|o| o.push_str("cd"));
            assert!(inner.write_display(out));
            out.push_str("ef");
        });
        assert_eq!(v.display(), "abcdef");
        let big = build_str(|out| out.push_str(&"x".repeat(SCRATCH_KEEP + 1)));
        assert_eq!(big.display().len(), SCRATCH_KEEP + 1);
        assert_eq!(build_str(|out| out.push_str("after")).display(), "after");
    }
}

#[cfg(test)]
mod char_tests {
    use super::*;

    fn text_of(v: &Value) -> Text {
        match v {
            Value::Str(s) => Text::clone(s),
            other => panic!("not a string: {}", other.repr()),
        }
    }

    #[test]
    fn every_one_byte_character_is_one_shared_string_of_that_character() {
        for byte in 0u8..128 {
            let c = char::from(byte);
            let (a, b) = (text_of(&char_str(c)), text_of(&char_str(c)));
            assert_eq!(&*a, c.to_string().as_str(), "{byte}");
            assert!(Text::ptr_eq(&a, &b), "{byte}: one string for both");
        }
        // Two different characters are two strings.
        assert!(!Text::ptr_eq(
            &text_of(&char_str('a')),
            &text_of(&char_str('b'))
        ));
    }

    #[test]
    fn a_character_of_more_than_one_byte_is_a_string_of_its_own() {
        for c in [
            '\u{80}',
            '\u{e9}',
            '\u{7ff}',
            '\u{20ac}',
            '\u{1f600}',
            char::MAX,
        ] {
            let (a, b) = (text_of(&char_str(c)), text_of(&char_str(c)));
            assert_eq!(&*a, c.to_string().as_str());
            assert!(!Text::ptr_eq(&a, &b), "{c:?}: each its own");
            assert_eq!(Text::count(&a), 1, "{c:?}: held by nothing else");
        }
    }

    #[test]
    fn the_characters_of_a_text_are_what_char_str_gives_for_each() {
        for text in [
            "",
            "a",
            "abca",
            "a\u{e9}\u{1f600}z",
            "\u{e9}\u{e9}",
            "\u{0}\u{7f}\u{80}",
        ] {
            let got = char_strs(text);
            let want: Vec<String> = text.chars().map(|c| c.to_string()).collect();
            let shown: Vec<String> = got.iter().map(|v| text_of(v).to_string()).collect();
            assert_eq!(shown, want, "{text:?}");
            if text.is_ascii() {
                assert_eq!(
                    got.capacity(),
                    want.len(),
                    "{text:?}: room for exactly these"
                );
            }
            for (v, c) in got.iter().zip(text.chars()) {
                let shared = Text::ptr_eq(&text_of(v), &text_of(&char_str(c)));
                assert_eq!(shared, c.is_ascii(), "{text:?} {c:?}");
            }
        }
    }

    #[test]
    fn a_thread_makes_its_one_byte_strings_when_it_first_hands_one_out() {
        // A thread of its own: another test's thread may have made them.
        std::thread::spawn(|| {
            assert!(!one_byte_strs_made());
            // Nothing that hands out no one-byte character makes them.
            let _ = char_strs("");
            let _ = char_str('\u{e9}');
            let _ = Value::str("abc");
            let _ = build_str(|out| out.push('a'));
            assert!(!one_byte_strs_made());
            let a = text_of(&char_str('a'));
            assert!(one_byte_strs_made());
            // The thread's table and this handle.
            assert_eq!(Text::count(&a), 2);
            drop(char_strs("aaa"));
            assert_eq!(Text::count(&a), 2, "a dropped copy gives its count back");
        })
        .join()
        .expect("the thread ran");
    }

    /// What machine code makes of a character is the runtime's own text of it: it
    /// finds the block in the row, counts a holder more, and writes both words of
    /// the value.
    #[cfg(target_pointer_width = "64")]
    #[test]
    fn machine_code_finds_a_character_where_the_runtime_keeps_it() {
        use cig_native::{by_hand, value as tags, Context};
        std::thread::spawn(|| {
            let mut ctx = Context::new(0, 0);
            ctx.letters = letters();
            assert_eq!(by_hand::letter(&ctx, b'a'), None, "nobody asked for one");
            let texts: Vec<Text> = (0u8..128)
                .map(|c| text_of(&char_str(char::from(c))))
                .collect();
            ctx.letters = letters();
            for (c, text) in (0u8..).zip(&texts) {
                let held = Text::count(text);
                // A holder more, which the value has from here on.
                std::mem::forget(Text::clone(text));
                let block = by_hand::letter(&ctx, c).expect("the row is there");
                let mut value = Value::Null;
                by_hand::puts(std::ptr::from_mut(&mut value).cast(), 0, (tags::STR, block));
                let Value::Str(found) = &value else {
                    panic!("a text")
                };
                assert!(Text::ptr_eq(found, text), "{c}");
                drop(value);
                assert_eq!(Text::count(text), held, "{c}");
            }
        })
        .join()
        .expect("the thread ran");
    }
}

#[cfg(test)]
mod ceiling_tests {
    use super::*;

    /// The length a list is refused at, and what the refusal says, are the
    /// language's: they were set when a value took 24 bytes and do not
    /// follow what it takes now.
    #[test]
    fn a_list_is_refused_at_the_length_and_with_the_number_it_always_was() {
        assert_eq!(std::mem::size_of::<Value>(), 16);
        // The default ceiling, 256 MiB, holds 11,184,810 values.
        let most = 256 * 1024 * 1024 / COUNTED;
        if cfg!(target_pointer_width = "64") {
            assert_eq!(most, 11_184_810);
        }
        assert!(check_values(most, "repeat", Span::default()).is_ok());
        let refused = check_values(most + 1, "repeat", Span::default());
        let refused = refused.expect_err("one more is over it");
        assert_eq!(refused.code, "E514");
        let needs = (most + 1) * COUNTED;
        assert_eq!(
            refused.message,
            format!("repeat would need {needs} bytes, over the ceiling of 268435456")
        );
        if cfg!(target_pointer_width = "64") {
            assert_eq!(needs, 268_435_464);
        }
        // A count past what a number holds is refused, not wrapped.
        assert!(check_values(u128::MAX, "repeat", Span::default()).is_err());
    }
}

#[cfg(test)]
mod equality_tests {
    use super::*;

    /// Equality as it was walked before: every pair of lists or maps
    /// kept from the moment it is entered.
    fn old_equals(x: &Value, y: &Value, seen: &mut Vec<(usize, usize)>) -> bool {
        match (x, y) {
            (Value::List(a), Value::List(b)) => {
                if List::ptr_eq(a, b) {
                    return true;
                }
                let key = (List::address(a), List::address(b));
                if seen.contains(&key) {
                    return true;
                }
                seen.push(key);
                let (a, b) = (a.borrow(), b.borrow());
                let eq = a.len() == b.len()
                    && a.iter().zip(b.iter()).all(|(x, y)| old_equals(x, y, seen));
                seen.pop();
                eq
            }
            (Value::Map(a), Value::Map(b)) => {
                if Map::ptr_eq(a, b) {
                    return true;
                }
                let key = (Map::address(a), Map::address(b));
                if seen.contains(&key) {
                    return true;
                }
                seen.push(key);
                let (a, b) = (a.borrow(), b.borrow());
                let eq = a.len() == b.len()
                    && a.iter()
                        .all(|(k, v)| b.get(k).is_some_and(|w| old_equals(v, w, seen)));
                seen.pop();
                eq
            }
            (Value::Null, Value::Null) => true,
            (Value::Bool(a), Value::Bool(b)) => a.get() == b.get(),
            (Value::Int(a), Value::Int(b)) => a == b,
            (Value::Float(a), Value::Float(b)) => a.get() == b.get(),
            (Value::Int(a), Value::Float(b)) | (Value::Float(b), Value::Int(a)) => {
                (*a as f64) == b.get()
            }
            (Value::Str(a), Value::Str(b)) => a == b,
            _ => false,
        }
    }

    fn map_of(entries: &[(&str, Value)]) -> Value {
        let mut m = IndexMap::new();
        for (k, v) in entries {
            m.insert(k.to_string(), v.clone());
        }
        Value::map(m)
    }

    /// A list that holds itself after `items`.
    fn looped(items: Vec<Value>) -> Value {
        let v = Value::list(items);
        if let Value::List(l) = &v {
            l.borrow_mut().push(v.clone());
        }
        v
    }

    fn samples() -> Vec<Value> {
        let int = Value::Int;
        let text = |t: &str| Value::str(t);
        let list = |items: &[Value]| Value::list(items.to_vec());
        let many: Vec<(String, Value)> = (0..40).map(|i| (format!("k{i}"), int(i))).collect();
        let many: Vec<(&str, Value)> = many.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        let mut other = many.clone();
        other[39] = ("k39", int(-1));
        let mut renamed = many.clone();
        renamed[39] = ("other", int(39));
        // A map that holds itself under `me`.
        let own = map_of(&[("a", int(1))]);
        if let Value::Map(m) = &own {
            m.borrow_mut().set(&Text::from("me"), own.clone());
        }
        let own2 = map_of(&[("a", int(1))]);
        if let Value::Map(m) = &own2 {
            m.borrow_mut().set(&Text::from("me"), own2.clone());
        }
        vec![
            Value::Null,
            Value::bool(true),
            int(1),
            int(2),
            Value::float(1.0),
            Value::float(f64::NAN),
            text("a"),
            text("b"),
            list(&[]),
            list(&[int(1)]),
            list(&[int(1), int(2)]),
            list(&[int(1), int(3)]),
            list(&[Value::float(1.0), int(2)]),
            // (Two zeros are one number, and what is no number is none, not even itself.)
            list(&[Value::float(0.0), Value::float(1.5)]),
            list(&[Value::float(-0.0), Value::float(1.5)]),
            list(&[Value::float(f64::NAN)]),
            list(&[text("a"), text("b")]),
            list(&[text("a"), text("c")]),
            list(&[int(1), list(&[int(2), list(&[int(3)])])]),
            list(&[int(1), list(&[int(2), list(&[int(4)])])]),
            list(&[int(1), list(&[int(2), list(&[int(3)])]), int(5)]),
            list(&[map_of(&[("a", int(1))]), int(2)]),
            list(&[map_of(&[("a", int(2))]), int(2)]),
            list(&[list(&[]), map_of(&[])]),
            list(&[map_of(&[]), list(&[])]),
            map_of(&[]),
            map_of(&[("a", int(1))]),
            map_of(&[("a", int(1)), ("b", int(2))]),
            map_of(&[("b", int(2)), ("a", int(1))]),
            map_of(&[("a", int(1)), ("c", int(2))]),
            map_of(&[("a", int(1)), ("b", int(3))]),
            map_of(&[("a", list(&[int(1)])), ("b", int(2))]),
            map_of(&[("b", int(2)), ("a", list(&[int(1)]))]),
            map_of(&[("a", list(&[int(9)])), ("b", int(2))]),
            map_of(&[("a", Value::Null), ("b", int(2))]),
            map_of(&[("x", Value::Null), ("b", int(2))]),
            map_of(&many),
            map_of(&many),
            map_of(&other),
            map_of(&renamed),
            looped(vec![int(1)]),
            looped(vec![int(1)]),
            looped(vec![int(2)]),
            looped(vec![int(1), list(&[int(1)])]),
            list(&[int(1), looped(vec![int(1)])]),
            own,
            own2,
        ]
    }

    #[test]
    fn equality_is_what_it_was_for_every_pair() {
        let values = samples();
        // (The old way reads every list as one of values, and it's one from then on. So the new one is asked
        // first, for all of them.)
        let are_numbers = |v: &&Value| matches!(v, Value::List(list) if list.is_of_numbers());
        let many = values.iter().filter(are_numbers).count();
        let said = values.iter().map(|x| values.iter().map(|y| x.equals(y)));
        let said: Vec<Vec<bool>> = said.map(Iterator::collect).collect();
        assert!(many > 5, "{many} lists of numbers");
        assert_eq!(values.iter().filter(are_numbers).count(), many);
        let (mut equal, mut unequal) = (0, 0);
        for (x, said) in values.iter().zip(said) {
            for (y, said) in values.iter().zip(said) {
                let want = old_equals(x, y, &mut Vec::new());
                assert_eq!(said, want, "{} == {}", x.repr(), y.repr());
                match want {
                    true => equal += 1,
                    false => unequal += 1,
                }
            }
        }
        assert!(equal > 60 && unequal > 1500, "{equal} {unequal}");
    }

    #[test]
    fn a_pair_is_kept_only_where_the_walk_can_come_again_and_took_long() {
        // (Numbers of one kind lie as such, and are compared as such: no walk goes over them, and
        // none keeps a pair. So there is a text at the end of these.)
        let kept = |x: &Value, y: &Value| {
            let before = PAIRS_KEPT.with(std::cell::Cell::get);
            let eq = x.equals(y);
            (eq, PAIRS_KEPT.with(std::cell::Cell::get) - before)
        };
        let both = |x: Value, y: Value| {
            let holders = (x.clone(), y.clone());
            let kept = kept(&x, &y);
            drop(holders);
            kept
        };
        let flat = |n: i64| {
            let numbers = (1..n).map(Value::Int);
            let end = (n > 0).then(|| Value::str("end"));
            Value::list(numbers.chain(end).collect())
        };
        let words = || Value::list(vec![Value::str("a"), Value::str("b")]);
        // Numbers and strings: nothing kept, equal or not, long or short.
        assert_eq!(kept(&flat(4), &flat(4)), (true, 0));
        assert_eq!(kept(&flat(4), &flat(1)), (false, 0));
        assert_eq!(kept(&flat(0), &flat(0)), (true, 0));
        assert_eq!(kept(&words(), &words()), (true, 0));
        assert_eq!(
            kept(
                &map_of(&[("a", Value::Int(1))]),
                &map_of(&[("a", Value::Int(1))])
            ),
            (true, 0)
        );
        // Nor if somebody else holds them, and they are short.
        assert_eq!(both(flat(4), flat(4)), (true, 0));
        let nested = |n: i64| Value::list(vec![Value::Int(1), flat(2), flat(n)]);
        assert_eq!(kept(&nested(3), &nested(3)), (true, 0));
        assert_eq!(both(nested(3), nested(3)), (true, 0));
        // What takes long is kept once, if somebody else holds it.
        let long = DEAR as i64 + 1;
        assert_eq!(kept(&flat(long), &flat(long)), (true, 0));
        assert_eq!(both(flat(long), flat(long)), (true, 1));
        assert_eq!(kept(&nested(long), &nested(long)), (true, 0));
        assert_eq!(both(nested(long), nested(long)), (true, 1));
        // Many small things that others hold too leave the table empty, but
        // for the two that hold them all.
        let (mut all, mut more) = (Vec::new(), Vec::new());
        for n in 0..2 * long {
            let one = Value::list(vec![Value::Int(n), flat(2)]);
            more.push(one.clone());
            all.push(one);
        }
        let other = all.iter().map(|one| match one {
            Value::List(l) => Value::list(l.borrow().iter().cloned().collect()),
            _ => unreachable!(),
        });
        let other = Value::list(other.collect());
        assert_eq!(kept(&Value::list(all), &other), (true, 0));
        drop(more);
        // A list that holds itself against another that does: the walk goes
        // round a few times, is in that pair when it comes to it again, and
        // ends.
        assert_eq!(
            kept(&looped(vec![Value::Int(1)]), &looped(vec![Value::Int(1)])),
            (true, 0)
        );
        assert!(!kept(&looped(vec![Value::Int(1)]), &looped(vec![Value::Int(2)])).0);
    }

    /// Lists and maps that hold each other, themselves and one another's
    /// parts in any way: so many of them, each with a few parts.
    fn graph(rolls: &mut u64, many: usize) -> Vec<Value> {
        let mut roll = |n: usize| {
            *rolls = rolls.wrapping_mul(0x5851_F42D_4C95_7F2D).wrapping_add(1);
            (*rolls >> 33) as usize % n
        };
        let nodes: Vec<Value> = (0..many)
            .map(|_| match roll(3) {
                0 => map_of(&[]),
                _ => Value::list(Vec::new()),
            })
            .collect();
        for node in &nodes {
            for key in ["a", "b"].iter().take(1 + roll(2)) {
                let part = match roll(5) {
                    0 => Value::Int(roll(2) as i64),
                    _ => nodes[roll(many)].clone(),
                };
                match node {
                    Value::List(l) => l.borrow_mut().push(part),
                    Value::Map(m) => {
                        m.borrow_mut().set(&Text::from(*key), part);
                    }
                    _ => unreachable!(),
                }
            }
        }
        nodes
    }

    /// What holds itself is let go of.
    fn empty(nodes: &[Value]) {
        for node in nodes {
            match node {
                Value::List(l) => l.borrow_mut().clear(),
                Value::Map(m) => m.borrow_mut().clear(),
                _ => {}
            }
        }
    }

    #[test]
    fn equality_is_what_it_was_for_values_that_hold_each_other() {
        let mut rolls = 0x9E37_79B9;
        let (mut equal, mut unequal) = (0, 0);
        for n in 0..3_000 {
            let nodes = graph(&mut rolls, 2 + n % 5);
            for x in &nodes {
                for y in &nodes {
                    let want = old_equals(x, y, &mut Vec::new());
                    assert_eq!(x.equals(y), want, "graph {n}");
                    match want {
                        true => equal += 1,
                        false => unequal += 1,
                    }
                }
            }
            empty(&nodes);
        }
        assert!(equal > 10_000 && unequal > 10_000, "{equal} {unequal}");
    }

    #[test]
    fn one_part_in_many_places_is_compared_once() {
        // Each level holds the last one twice, and once more in a map: some
        // 3 to the 200th parts, if each place were looked at.
        let many = |end: i64| {
            let mut v = Value::list(vec![Value::Int(end)]);
            for _ in 0..200 {
                let own = map_of(&[("own", v.clone())]);
                v = Value::list(vec![v.clone(), own, v]);
            }
            v
        };
        let before = PAIRS_KEPT.with(std::cell::Cell::get);
        assert!(many(1).equals(&many(1)));
        let kept = PAIRS_KEPT.with(std::cell::Cell::get) - before;
        // The lists, but for the short ones at the bottom. Each map has one holder.
        assert!((190..=200).contains(&kept), "{kept} pairs were kept");
        assert!(!many(1).equals(&many(2)));
    }

    #[test]
    fn values_of_any_depth_are_compared_on_a_small_stack() {
        let deep = |levels: usize, end: i64| {
            let mut v = Value::list(vec![Value::Int(end)]);
            for n in 0..levels {
                v = match n % 2 {
                    0 => Value::list(vec![Value::Null, v]),
                    _ => map_of(&[("a", v), ("b", Value::Int(1))]),
                };
            }
            v
        };
        // A stack that holds some thousand levels, and no more.
        let walk = move || {
            for levels in [DEEP - 2, DEEP - 1, DEEP, DEEP + 1, 3 * DEEP, 200_000] {
                let (x, y) = (deep(levels, 1), deep(levels, 1));
                assert!(x.equals(&y), "{levels} levels");
                assert!(!x.equals(&deep(levels, 2)), "{levels} levels");
                assert!(!x.equals(&deep(levels + 2, 1)), "{levels} levels");
                // The same where each level has two holders.
                let (x, y) = (
                    Value::list(vec![x.clone(), x]),
                    Value::list(vec![y.clone(), y]),
                );
                assert!(x.equals(&y), "{levels} levels, twice");
            }
            // Two that hold themselves, after so many levels each.
            for (a, b) in [(1, 1), (1, 7), (DEEP, 3), (250, 251), (3 * DEEP, DEEP - 1)] {
                let ring = |levels: usize| {
                    let own = Value::list(Vec::new());
                    let mut v = own.clone();
                    for _ in 1..levels {
                        v = Value::list(vec![v]);
                    }
                    if let Value::List(l) = &own {
                        l.borrow_mut().push(v);
                    }
                    own
                };
                let (x, y) = (ring(a), ring(b));
                assert!(x.equals(&y) && y.equals(&x), "{a} and {b}");
                empty(&[x, y]);
            }
        };
        let small = std::thread::Builder::new().stack_size(1 << 20);
        small.spawn(walk).expect("a thread").join().expect("equal");
    }

    /// What machine code makes of a new block (`cig_native::block`) is the list or the
    /// map that the runtime makes of the same values: it is equal to it, goes on
    /// like it, and leaves nothing behind.
    #[cfg(target_pointer_width = "64")]
    #[test]
    fn what_machine_code_fills_is_what_the_runtime_makes() {
        use cig_native::{by_hand, value as tags};
        let before = crate::drops::alive();
        let held = Value::list(vec![Value::Int(5)]);
        let Value::List(inner) = &held else {
            panic!("a list")
        };
        // A value as a tag and a word, with a holder more where it owns memory.
        let parts = |v: &Value| match v {
            Value::Int(n) => (tags::INT, *n as u64),
            Value::Float(x) => (tags::FLOAT, x.get().to_bits()),
            Value::Bool(is) => (tags::BOOL, u64::from(is.get())),
            Value::List(list) => (tags::LIST, List::given_up(List::clone(list))),
            _ => (tags::NULL, 0),
        };
        let put = |tag: u8, block: u64| {
            let mut value = Value::Null;
            by_hand::puts(std::ptr::from_mut(&mut value).cast(), 0, (tag, block));
            value
        };
        let values = [
            Value::Int(-1),
            Value::float(0.5),
            held.clone(),
            Value::bool(true),
            Value::Null,
            held.clone(),
        ];
        for n in 0..=values.len() {
            let values = &values[..n];
            let items: Vec<(u8, u64)> = values.iter().map(parts).collect();
            let block = List::given_up(super::new_list(n));
            by_hand::fills(block, &items, None);
            let (made, own) = (put(tags::LIST, block), Value::list(values.to_vec()));
            assert_eq!(made.repr(), own.repr());
            assert!(made.equals(&own));
            let Value::List(made) = &made else {
                panic!("a list")
            };
            assert_eq!((List::strong_count(made), made.borrow().capacity()), (1, n));
            // Its items are where a body may take them to be without a look.
            let values_at = block + cig_native::block::VALUES as u64;
            assert_eq!(made.borrow().as_ptr() as u64, values_at);
            made.borrow_mut().push(Value::Int(9));
            assert_eq!(made.borrow().len(), n + 1);

            // The runtime's own map of these keys, and its shape.
            let mut entries = crate::shape::Entries::new();
            for (key, value) in ["a", "b", "c", "d", "e", "f"].iter().zip(values) {
                entries.add_field(*key, value.clone());
            }
            let shape = entries.shape();
            let own = Value::record(entries);
            let items: Vec<(u8, u64)> = values.iter().map(parts).collect();
            let block = Map::given_up(super::new_map(n));
            by_hand::fills(block, &items, Some(shape));
            let made = put(tags::MAP, block);
            if let Value::Map(made) = &made {
                let values_at = block + cig_native::block::VALUES as u64;
                assert_eq!(made.borrow().row().as_ptr() as u64, values_at);
            }
            assert_eq!(made.repr(), own.repr());
            assert!(made.equals(&own));
            // Both go on to the same shape, and lose a key alike.
            for map in [&made, &own] {
                let Value::Map(map) = map else {
                    panic!("a map")
                };
                map.borrow_mut().add_field("more", Value::Int(1));
                map.borrow_mut().shift_remove("a");
            }
            assert_eq!(made.repr(), own.repr());
        }
        let holders = List::strong_count(inner);
        assert_eq!(holders, 3, "`held` and the two in `values`");
        drop((values, held));
        assert_eq!(crate::drops::alive(), before);
    }

    /// `repeated` leaves in a list what a script's `repeat` gives of it, with the same
    /// holders and no more room than it takes, or it leaves the list as it was.
    #[test]
    fn a_list_repeated_where_it_lies_is_what_the_method_makes() {
        use super::repeated;
        let of = |v: &Value| match v {
            Value::List(list) => (List::strong_count(list), list.room()),
            _ => panic!("a list"),
        };
        // Numbers that lie as such have as much memory as some number of values takes, so a few
        // more than they are may fit.
        let is_as_much_as = |room: usize, many: usize, items: &[Value]| {
            let of_one_value = match items {
                [Value::Int(_) | Value::Float(_)] => 2,
                [Value::Bool(_)] => 16,
                _ => 1,
            };
            // A few of them have the room that they'd take as values.
            let least = if many <= 4 { many * of_one_value } else { many };
            room == least.next_multiple_of(of_one_value)
        };
        let kernel = crate::burn::Kernel::ephemeral(crate::burn::Mode::Run);
        let mut interp = crate::interp::Interp::new(kernel);
        let before = crate::drops::alive();
        let inner = Value::list(vec![Value::Int(5)]);
        let mut method = |list: &Value, n: i64| {
            let given = [list.clone(), Value::Int(n)];
            interp.call_method(&given, "repeat", Span::default())
        };
        let kinds = [
            vec![Value::Null],
            vec![Value::Int(-7)],
            vec![Value::bool(true)],
            vec![Value::float(0.5)],
            vec![Value::str("text")],
            vec![inner.clone()],
            vec![inner.clone(), Value::Int(1), inner.clone()],
            vec![],
        ];
        for items in &kinds {
            for n in [1, 2, 3, 10, 257] {
                let mut list = Value::list(items.clone());
                let made = method(&list, n).expect("it is made");
                let held = of(&inner).0;
                // Nothing is done to one with nothing in it, which comes out the same.
                assert_eq!(repeated(&mut list, n), !items.is_empty(), "{n}");
                assert_eq!(list.repr(), made.repr());
                let all = items.iter().cycle().take(items.len() * n as usize).cloned();
                assert_eq!(made.repr(), Value::list(all.collect()).repr(), "{n}");
                let more = of(&inner).0 - held;
                let own = items.iter().filter(|v| matches!(v, Value::List(_)));
                assert_eq!(more, own.count() * (n as usize - 1), "{n}");
                let (holders, room) = of(&list);
                assert_eq!(holders, 1, "{n}");
                assert!(
                    is_as_much_as(room, items.len() * n as usize, items),
                    "{n}: {room}"
                );
            }
            // As many as are none, less than that, and more than there may be.
            for n in [0, -1, i64::MIN, 99_999_999_999, i64::MAX] {
                let mut list = Value::list(items.clone());
                assert!(!repeated(&mut list, n), "{n}");
                assert_eq!(list.repr(), Value::list(items.clone()).repr(), "{n}");
            }
            // Somebody else has it.
            let (mut list, held) = (Value::list(items.clone()), of(&inner).0);
            let other = list.clone();
            assert!(!repeated(&mut list, 2));
            assert_eq!((other.repr(), of(&inner).0), (list.repr(), held));
        }
        // The most values that there may be at once, to the last one.
        let most = i64::try_from(super::max_alloc() as u128 / super::COUNTED).expect("a number");
        for (n, is) in [(most + 1, false), (most, true)] {
            let mut list = Value::list(vec![Value::Null]);
            assert_eq!(
                (repeated(&mut list, n), method(&list, n).is_ok() || is),
                (is, is)
            );
        }
        assert!(
            !repeated(&mut Value::str("text"), 2),
            "a text has another way"
        );
        drop((kinds, inner));
        assert_eq!(crate::drops::alive(), before);
    }

    #[test]
    fn a_room_is_one_block_whatever_lies_in_it() {
        use super::Room;
        thread_local! {
            static DROPPED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
        }
        #[repr(align(128))]
        struct Wide(u8);
        struct Counts(#[allow(dead_code)] String);
        impl Drop for Counts {
            fn drop(&mut self) {
                DROPPED.with(|n| n.set(n.get() + 1));
            }
        }
        let dropped = || DROPPED.with(std::cell::Cell::get);
        // Never filled: the block goes and nothing in it is dropped.
        drop(Room::<Counts>::new());
        assert_eq!(dropped(), 0);
        // What is made after the block fails: the same.
        let failed = std::panic::catch_unwind(|| {
            let room = Room::<Counts>::new();
            let value = Counts(String::from("made"));
            if std::hint::black_box(true) {
                std::panic::resume_unwind(Box::new(()));
            }
            room.with(value)
        });
        assert!(failed.is_err());
        assert_eq!(dropped(), 1, "the value alone, once");
        let one = Room::new().with(Counts(String::from("one")));
        let two = Rc::clone(&one);
        assert_eq!((Rc::strong_count(&one), Rc::weak_count(&one)), (2, 0));
        drop(one);
        assert_eq!(dropped(), 1);
        assert_eq!(two.0, "one");
        drop(two);
        assert_eq!(dropped(), 2);
        // A type of no size, and one that must lie at 128.
        assert_eq!(*Room::new().with(()), ());
        let wide = Room::new().with(Wide(7));
        assert_eq!((Rc::as_ptr(&wide) as usize % 128, wide.0), (0, 7));
        assert!(Rc::try_unwrap(wide).is_ok_and(|w| w.0 == 7));
    }
}
