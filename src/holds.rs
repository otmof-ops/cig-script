// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Who still holds a thing that has ended (cig-script#408).
//!
//! A function holds what it was made beside: on the tree-walker the scope it
//! was made in, on the VM the cells of the variables it shares. And its name
//! is one of those variables, so the scope, or the cell, holds the function.
//! Values are freed when their last holder goes, and here none ever does: a
//! function declared inside another and given to nobody kept itself, and each
//! call left its scope behind until the run ended.
//!
//! So when a scope ends ([`scope_ends`]), or a register lets go of its cell
//! ([`cells_end`]), and something holds it still, a search looks at who. Most
//! of them are told at a glance. It goes from the thing into what it
//! holds, and counts the holds it comes across on each thing on the way. A
//! thing with more holds than those is held from somewhere else, and so is
//! everything it leads to. What is left over is held by nothing but itself:
//! nobody can ask for it again, and it is emptied there.
//!
//! A hold that isn't come across counts as one from somewhere else, whatever
//! it is: a caller's variable, a register, a value on its way back. So what
//! the search doesn't look at can only make it keep more. It looks at so many
//! values and no more, and goes into a list or a map only when it has come
//! across every hold on it: data that others have too is not walked.
//!
//! What is held from somewhere else then can be let go of later, where nobody
//! looks: a function that calls itself and was handed out. So it is remembered
//! ([`later`]), and looked at again when others are. A list or a map that
//! holds itself with no function between is the one thing that stays until the
//! run ends.
//!
//! # What it may cost
//!
//! Each thing that ends or is remembered earns credit ([`earn`]), by what it
//! holds. A search that lets something go is free: what went was made once, and
//! goes once. One that finds nothing is charged for the values it looked at,
//! and no search is begun without credit. So a million closures, each of which
//! holds the one before, cost a few looks each and not a walk along the chain.
//!
//! # Why nothing is missed
//!
//! On the tree-walker, what holds itself through a function goes through a
//! name of a scope, and the name holds a function, a list or a map. Either it
//! did when the scope ended, and the scope is remembered then, or it was
//! written later, by a function made inside, and it is remembered there. Both
//! ask [`may_hold`].
//!
//! On the VM it goes through a cell, and that is remembered the same two ways,
//! or else through a list or a map that a closure captured, and that closure
//! is remembered when it is made.

use crate::interp::env::{Env, NameHasher, Scope};
use crate::value::{FnBody, Function, List, Map, Value};
use crate::vm::{captures_of, Capture, Cell, Shared};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::hash::BuildHasherDefault;
use std::rc::{Rc, Weak};

/// The most values one search looks at when a call, a block or a turn of a
/// loop ends: most scopes something still holds are those of a function that
/// was handed out, and have a few names.
const AT_A_CALL: usize = 128;

/// When what was handed out is looked at again. A thing's first look goes
/// through so many values, and each look it outlives makes it older, by one
/// age: the next one is twice as long and comes half as often.
const LATER_ON: usize = 64;
const AGES: usize = 5;
const MUCH_LATER: usize = LATER_ON << (AGES - 1);

/// What a thing that ends earns, and what it earns beside for each value it
/// holds. As much as two looks at a small thing cost: where half of what is
/// remembered is gone, one of two looks finds one, for the one that came.
const EARNED: i32 = 16;
const EARNED_A_VALUE: i32 = 2;

/// What a search that finds nothing costs beside the values it looked at.
const A_SEARCH: i32 = 4;

/// The most credit there is: so nothing is ever waited for longer than it takes
/// to look at so many values, and to let go of what a few searches found.
const CREDIT: i32 = 2048;
const LOOKS: usize = 8;

/// And when a whole run ends, where what it looks at is freed next.
const AT_THE_END: usize = 1 << 20;

/// Up to this many things are found by going through them.
const FEW: usize = 16;

/// What can hold, and be held.
#[derive(Clone)]
pub(crate) enum Thing {
    Scope(Env),
    Cell(Cell),
    Func(Rc<Function>),
    List(List),
    Map(Map),
}

impl Thing {
    /// The value, where it is one that holds others.
    fn of(v: &Value) -> Option<Thing> {
        match v {
            Value::Func(f) => match &f.body {
                FnBody::Compiled(_) if captures_of(f).is_empty() => None,
                _ => Some(Thing::Func(Rc::clone(f))),
            },
            Value::List(items) => Some(Thing::List(Rc::clone(items))),
            Value::Map(entries) => Some(Thing::Map(Rc::clone(entries))),
            _ => None,
        }
    }

    /// Where it lies, and how many hold it beside this one.
    fn place(&self) -> (usize, usize) {
        fn of<T>(held: &Rc<T>) -> (usize, usize) {
            (Rc::as_ptr(held) as usize, Rc::strong_count(held) - 1)
        }
        match self {
            Thing::Scope(scope) => of(scope),
            Thing::Cell(cell) => of(cell),
            Thing::Func(f) => of(f),
            Thing::List(items) => of(items),
            Thing::Map(entries) => of(entries),
        }
    }

    /// Whether the search goes into it before it has come across every hold
    /// on it. A function and the scope or the cells it was made beside hold
    /// each other, so one of them has to be gone into first. Not where that
    /// scope is still somebody's: it is held, and may have any number of names.
    fn may_hold_itself(&self) -> bool {
        match self {
            Thing::Scope(scope) => scope.has_ended(),
            Thing::Func(f) => match &f.body {
                FnBody::Walked(walked) => walked.closure.has_ended(),
                FnBody::Compiled(_) => true,
            },
            Thing::Cell(_) => true,
            Thing::List(_) | Thing::Map(_) => false,
        }
    }

    /// How many values a list or a map holds: nothing for what is neither.
    fn values(&self) -> Option<usize> {
        match self {
            Thing::List(items) => Some(items.try_borrow().map_or(0, |l| l.len())),
            Thing::Map(entries) => Some(entries.try_borrow().map_or(0, |m| m.len())),
            _ => None,
        }
    }

    /// Let go of all it holds.
    fn empty(&self) {
        match self {
            Thing::Scope(scope) => scope.let_go(),
            Thing::Cell(cell) => drop(cell.replace(Value::Null)),
            Thing::List(items) => drop(items.take()),
            Thing::Map(entries) => drop(entries.take()),
            // It goes with the last hold on it, and with it what it holds.
            Thing::Func(_) => {}
        }
    }
}

/// A thing the search has come across.
struct Node {
    at: usize,
    /// How many hold it, and how many of those holds were come across.
    holds: usize,
    met: usize,
    /// The thing, once the search goes into it.
    thing: Option<Thing>,
    /// What it holds: a part of [`Search::to`].
    from: usize,
    till: usize,
    /// It, or something that leads to it, is held from somewhere else.
    kept: bool,
}

#[derive(Default)]
struct Search {
    nodes: Vec<Node>,
    /// The node at each address, once there are more than a [`FEW`].
    index: HashMap<usize, usize, BuildHasherDefault<NameHasher>>,
    /// The nodes that are held, by one node after the other.
    to: Vec<usize>,
    /// The nodes still to go into: functions, scopes and cells.
    todo: Vec<usize>,
    /// And lists and maps: whether a hold on it was not come across yet, and
    /// how many values each has.
    data: Vec<(bool, usize, usize)>,
    /// Whether a list or a map no closure captured is gone into before every
    /// hold on it was come across.
    any: bool,
    /// How many nodes have a hold that was not come across.
    open: usize,
    /// How many values may be looked at, and how many still may.
    most: usize,
    left: usize,
}

impl Search {
    fn node(&mut self, thing: &Thing) -> usize {
        let (at, holds) = thing.place();
        let known = match self.nodes.len() {
            0..=FEW => self.nodes.iter().position(|n| n.at == at),
            _ => self.index.get(&at).copied(),
        };
        if let Some(node) = known {
            return node;
        }
        let node = self.nodes.len();
        self.open += 1;
        self.nodes.push(Node {
            at,
            holds,
            met: 0,
            thing: None,
            from: 0,
            till: 0,
            kept: false,
        });
        if node == FEW {
            let all = self.nodes.iter().enumerate();
            self.index = all.map(|(node, n)| (n.at, node)).collect();
        } else if node > FEW {
            self.index.insert(at, node);
        }
        node
    }

    /// One more hold on `thing`, by the node that is gone into now.
    ///
    /// A list or a map is gone into when every hold on it was come across. One
    /// that can be an object whose methods hold it is gone into before that, if
    /// nothing else is left to go into: a hold on it may lie in itself. When a
    /// call ends that is one a closure `captured`, and later any. Not a long
    /// one: that is a table many read.
    fn hold(&mut self, thing: Thing, captured: bool) {
        let node = self.node(&thing);
        self.to.push(node);
        let n = &mut self.nodes[node];
        n.met += 1;
        let all = n.met == n.holds;
        self.open -= usize::from(all);
        if n.thing.is_some() {
            return;
        }
        match thing.values() {
            None if all || thing.may_hold_itself() => self.todo.push(node),
            Some(values) if all => self.data.push((false, values, node)),
            Some(values) if (captured || self.any) && values <= self.most / 2 => {
                self.data.push((true, values, node));
            }
            _ => return,
        }
        n.thing = Some(thing);
    }

    /// `false` when no more values may be looked at.
    fn value(&mut self, v: &Value, captured: bool) -> bool {
        let Some(left) = self.left.checked_sub(1) else {
            return false;
        };
        self.left = left;
        if let Some(thing) = Thing::of(v) {
            self.hold(thing, captured);
        }
        true
    }

    fn go_into(&mut self, thing: &Thing) {
        match thing {
            Thing::Scope(scope) => {
                scope.each_value(|v| self.value(v, false));
                if let Some(parent) = scope.parent() {
                    self.hold(Thing::Scope(Env::clone(parent)), false);
                }
            }
            Thing::Cell(cell) => {
                if let Ok(v) = cell.try_borrow() {
                    self.value(&v, false);
                }
            }
            Thing::Func(f) => {
                if let Some(walked) = f.as_walked() {
                    self.hold(Thing::Scope(Env::clone(&walked.closure)), true);
                }
                for capture in captures_of(f) {
                    match capture {
                        Capture::Value(v) => {
                            self.value(v, true);
                        }
                        Capture::Cell(cell) => self.hold(Thing::Cell(Cell::clone(cell)), true),
                    }
                }
            }
            Thing::List(items) => {
                if let Ok(items) = items.try_borrow() {
                    let _ = items.iter().all(|v| self.value(v, false));
                }
            }
            Thing::Map(entries) => {
                if let Ok(entries) = entries.try_borrow() {
                    let _ = entries.iter().all(|(_, v)| self.value(v, false));
                }
            }
        }
    }
}

/// `things` have ended: who asks has one hold on each, and lets go of those
/// next. Each that nothing but they have the other holds on is emptied, with
/// everything that is held by them alone. The others are looked at again
/// [`later`].
fn end(things: impl Iterator<Item = Thing>, values: usize) {
    let age = age_of(values);
    if earn(values) {
        search(things, Look::WhenItEnds, |thing| remember(thing, age));
    } else {
        things.for_each(|thing| remember(thing, age));
    }
    look_again();
}

/// `thing` is held from somewhere else now, and by itself too, it may be: it is
/// looked at again. For what [`end`] found so, and for whoever makes such a
/// thing out of its sight: the first value that can hold others in a variable
/// of a scope that has ended, or of a cell, and a closure over a map.
#[cold]
#[inline(never)]
pub(crate) fn later(thing: Thing, values: usize) {
    earn(values);
    remember(thing, age_of(values));
    look_again();
}

/// What a glance at a thing says, which most of them need no more than.
enum Glance {
    /// It holds nothing that could hold it.
    Free,
    /// It is held by functions that only it has, and by nothing else.
    Gone,
    /// Something else has what it holds.
    Kept,
    /// That takes a search.
    Unclear,
}

/// [`end`] for a scope: whoever it was made for has done with it.
pub(crate) fn scope_ends(scope: &Env) {
    let thing = || Thing::Scope(Env::clone(scope));
    match glance_at_scope(scope) {
        // A function has it, whose own looks go through it.
        Glance::Free => {
            earn(1);
        }
        Glance::Gone => gone(&thing()),
        Glance::Kept => later(thing(), values_of(scope)),
        Glance::Unclear => end(std::iter::once(thing()), values_of(scope)),
    }
}

/// How many values `scope` names, with those in its lists and maps.
pub(crate) fn values_of(scope: &Env) -> usize {
    let mut values = 0;
    scope.each_value(|v| {
        values += 1 + values_in(v);
        true
    });
    values
}

/// How many values `v` holds, if it is a list or a map.
pub(crate) fn values_in(v: &Value) -> usize {
    match v {
        Value::List(items) => items.try_borrow().map_or(0, |l| l.len()),
        Value::Map(entries) => entries.try_borrow().map_or(0, |m| m.len()),
        _ => 0,
    }
}

fn glance_at_scope(scope: &Env) -> Glance {
    let (mut own, mut kept, mut unclear) = (0, false, false);
    scope.each_value(|v| {
        match v {
            Value::Func(f) => match f.as_walked() {
                Some(walked) if Rc::ptr_eq(&walked.closure, scope) => match Rc::strong_count(f) {
                    1 => own += 1,
                    _ => kept = true,
                },
                Some(walked) if !walked.closure.has_ended() => kept = true,
                _ => unclear = true,
            },
            Value::List(items) => match Rc::strong_count(items) {
                1 => unclear = true,
                _ => kept = true,
            },
            Value::Map(entries) => match Rc::strong_count(entries) {
                1 => unclear = true,
                _ => kept = true,
            },
            _ => {}
        }
        !unclear
    });
    match () {
        () if unclear => Glance::Unclear,
        () if own > 0 && own == Rc::strong_count(scope) - 1 => Glance::Gone,
        () if own > 0 || kept => Glance::Kept,
        () => Glance::Free,
    }
}

/// Whether `v` is of a kind that can hold others. A variable that has one when
/// its scope ends is remembered with it, and one that gets its first later is
/// then: both ask here, so no variable is missed between them.
#[inline(always)]
pub(crate) fn may_hold(v: &Value) -> bool {
    matches!(v, Value::Func(_) | Value::List(_) | Value::Map(_))
}

/// [`end`] for the cells of registers that carry them no more.
pub(crate) fn cells_end(cells: &[Option<Cell>]) {
    let holding = || {
        let cells = cells.iter().flatten();
        cells.filter(|cell| cell.try_borrow().map_or(true, |v| may_hold(&v)))
    };
    let mut first = holding();
    match (first.next(), first.next()) {
        (None, _) => {}
        (Some(cell), None) => match glance_at_cell(cell) {
            Glance::Free => {}
            Glance::Gone => gone(&Thing::Cell(Cell::clone(cell))),
            Glance::Kept => later(Thing::Cell(Cell::clone(cell)), values_of_cell(cell)),
            Glance::Unclear => {
                let once = std::iter::once(Thing::Cell(Cell::clone(cell)));
                end(once, values_of_cell(cell));
            }
        },
        _ => {
            let values = holding().map(values_of_cell).sum();
            end(holding().cloned().map(Thing::Cell), values);
        }
    }
}

fn values_of_cell(cell: &Cell) -> usize {
    1 + cell.try_borrow().map_or(0, |v| values_in(&v))
}

fn glance_at_cell(cell: &Cell) -> Glance {
    match cell.try_borrow().as_deref() {
        Ok(Value::Func(f)) if Rc::strong_count(f) == 1 => {
            let itself = |c: &&Capture| matches!(c, Capture::Cell(c) if Rc::ptr_eq(c, cell));
            match captures_of(f).iter().filter(itself).count() == Rc::strong_count(cell) - 1 {
                true => Glance::Gone,
                false => Glance::Unclear,
            }
        }
        Ok(Value::Func(_)) => Glance::Kept,
        _ => Glance::Unclear,
    }
}

/// Nobody can ask for `thing` any more.
fn gone(thing: &Thing) {
    #[cfg(test)]
    if tests::OFF.get() {
        // The test lets go of it, when it has counted what is left.
        return remember(thing.clone(), 0);
    }
    #[cfg(test)]
    tests::EMPTIED.set(tests::EMPTIED.get() + 1);
    thing.empty();
}

thread_local! {
    /// The last search's room, for the next one.
    static ROOM: RefCell<Search> = RefCell::new(Search::default());
}

/// How many nodes the room is kept for.
const KEPT: usize = 1024;

/// How far a search goes.
#[derive(Clone, Copy)]
enum Look {
    /// Through what a call, a block or a turn of a loop leaves, at its end.
    WhenItEnds,
    /// Through so many values, of whatever may lead back.
    Later(usize),
}

/// [`end`], with each of `things` that is held from somewhere else shown to
/// `kept`.
fn search(things: impl Iterator<Item = Thing>, look: Look, mut kept: impl FnMut(Thing)) {
    let _ = ROOM.try_with(|room| {
        // No value's end comes by here, and `kept` doesn't, so it is free.
        let Ok(mut s) = room.try_borrow_mut() else {
            debug_assert!(false, "a search inside a search");
            return;
        };
        let (most, any) = match look {
            Look::WhenItEnds => (AT_A_CALL, false),
            Look::Later(most) => (most, true),
        };
        (s.most, s.left, s.any) = (most, most, any);
        for thing in things {
            let node = s.node(&thing);
            let n = &mut s.nodes[node];
            n.met += 1;
            n.thing = Some(thing);
            let all = n.met == n.holds;
            s.open -= usize::from(all);
            s.todo.push(node);
        }
        // They came first, each once.
        let ended = s.nodes.len();
        s.run();
        #[cfg(test)]
        if tests::OFF.get() {
            s.nodes.iter_mut().for_each(|n| n.kept = true);
        }
        let mut found = false;
        for n in s.nodes.iter().filter(|n| !n.kept) {
            if let Some(thing) = &n.thing {
                gone(thing);
                found = true;
            }
        }
        for n in &mut s.nodes[..ended] {
            if let Some(thing) = n.thing.take().filter(|_| n.kept) {
                kept(thing);
            }
        }
        if !found {
            charge(most - s.left);
        }
        s.clear();
    });
}

impl Search {
    /// The next node to go into. A list or a map comes after everything else,
    /// and the shortest first: what leads back is in an object sooner than in a
    /// table. Nothing where the holds on all there is were come across: then all
    /// of it is held by itself, and what else it holds makes no difference.
    fn next(&mut self) -> Option<usize> {
        if self.open == 0 || self.left == 0 {
            return None;
        }
        self.todo.pop().or_else(|| {
            let shortest = (0..self.data.len()).min_by_key(|i| self.data[*i])?;
            Some(self.data.swap_remove(shortest).2)
        })
    }

    /// Go into what there is to go into, and mark what is kept.
    fn run(&mut self) {
        while let Some(node) = self.next() {
            let Some(thing) = self.nodes[node].thing.clone() else {
                continue;
            };
            let from = self.to.len();
            self.go_into(&thing);
            (self.nodes[node].from, self.nodes[node].till) = (from, self.to.len());
        }
        self.todo.clear();
        let kept = &mut self.todo;
        for (node, n) in self.nodes.iter_mut().enumerate() {
            n.kept = n.met < n.holds;
            if n.kept {
                kept.push(node);
            }
        }
        while let Some(node) = kept.pop() {
            for i in self.nodes[node].from..self.nodes[node].till {
                let held = self.to[i];
                if !std::mem::replace(&mut self.nodes[held].kept, true) {
                    kept.push(held);
                }
            }
        }
    }

    fn clear(&mut self) {
        if self.nodes.len() > KEPT {
            *self = Search::default();
            return;
        }
        if self.nodes.len() > FEW {
            self.index.clear();
        }
        self.nodes.clear();
        self.to.clear();
        self.todo.clear();
        self.data.clear();
        self.open = 0;
    }
}

/// A thing that may be let go of, and not held here.
enum Known {
    Scope(Weak<Scope>),
    Cell(Weak<Shared>),
    Func(Weak<Function>),
}

struct Later {
    /// What is to be looked at again, by age, and in each age the one that
    /// waits longest first.
    known: [VecDeque<Known>; AGES],
    /// What was handed out or outlived a look just now, with its age: it waits
    /// outside until no more looks are made, or the next would be at it.
    outside: Vec<(usize, Known)>,
    /// How many looks there were: which age is next.
    turn: u32,
    /// What searches that find nothing may still cost.
    credit: i32,
}

impl Later {
    /// The age the next look is at: the youngest every other time, the one
    /// after that every fourth, and so on. One that has nothing to look at
    /// leaves its turn to a younger one.
    fn next(&mut self) -> Option<usize> {
        self.turn = self.turn.wrapping_add(1);
        let age = (self.turn.trailing_zeros() as usize).min(AGES - 1);
        let mut ages = (0..=age).rev().chain(age + 1..AGES);
        ages.find(|age| !self.known[*age].is_empty())
    }

    fn let_in(&mut self) {
        for (age, known) in self.outside.drain(..) {
            self.known[age].push_back(known);
        }
    }
}

thread_local! {
    static LATER: RefCell<Later> = const {
        RefCell::new(Later {
            known: [const { VecDeque::new() }; AGES],
            outside: Vec::new(),
            turn: 0,
            credit: 0,
        })
    };
}

fn with_later<T>(or: T, f: impl FnOnce(&mut Later) -> T) -> T {
    // At a thread's end the list is gone, and nothing is looked at any more.
    let done = LATER.try_with(|later| later.try_borrow_mut().ok().map(|mut later| f(&mut later)));
    done.ok().flatten().unwrap_or(or)
}

/// Something with `values` in it has ended, or is remembered. Whether a search
/// may be begun.
fn earn(values: usize) -> bool {
    let values = i32::try_from(values).unwrap_or(CREDIT).min(CREDIT);
    with_later(false, |later| {
        later.credit = (later.credit + EARNED + EARNED_A_VALUE * values).min(CREDIT);
        later.credit > 0
    })
}

/// A search looked at `values` and found nothing.
fn charge(values: usize) {
    let values = i32::try_from(values).unwrap_or(CREDIT);
    with_later((), |later| {
        later.credit = later.credit.saturating_sub(A_SEARCH + values);
    });
}

/// How old a thing that holds `values` begins: its first look goes through
/// twice as many, or as many as any does.
fn age_of(values: usize) -> usize {
    let long = |age: &usize| LATER_ON << age >= values.saturating_mul(2);
    (0..AGES).find(long).unwrap_or(AGES - 1)
}

/// Put `thing` with what is looked at again, from the next [`look_again`] on.
fn remember(thing: Thing, age: usize) {
    let known = match &thing {
        Thing::Scope(scope) => Known::Scope(Rc::downgrade(scope)),
        Thing::Cell(cell) => Known::Cell(Rc::downgrade(cell)),
        Thing::Func(f) => Known::Func(Rc::downgrade(f)),
        Thing::List(_) | Thing::Map(_) => return,
    };
    with_later((), |later| later.outside.push((age, known)));
}

/// Something has ended or was remembered: look at others as long as there is
/// credit. There is never much more here that nobody can ask for than what
/// somebody can: only looks at the latter are charged.
fn look_again() {
    #[cfg(test)]
    if tests::EAGER.get() {
        look_at_all();
        return;
    }
    for _ in 0..LOOKS {
        let next = |later: &mut Later| (later.credit > 0).then(|| later.next()).flatten();
        let Some(age) = with_later(None, next) else {
            break;
        };
        look_at_the_oldest(age, LATER_ON << age);
    }
    with_later((), Later::let_in);
}

/// Look once at all of them, as long as a look may be. Whether any went.
fn look_at_all() -> bool {
    let mut any = false;
    with_later((), Later::let_in);
    for age in 0..AGES {
        while with_later(false, |later| !later.known[age].is_empty()) {
            any |= look_at_the_oldest(age, MUCH_LATER);
        }
    }
    with_later((), Later::let_in);
    any
}

/// A run has ended in a process that goes on, and `things` are what its top
/// level had: most of the script may hang together there. What was let go of
/// and not looked at yet goes first, for it holds the top level's names too.
pub(crate) fn end_of_a_run(things: impl Iterator<Item = Thing>) {
    while look_at_all() {}
    let end = Look::Later(AT_THE_END);
    search(things, end, |thing| remember(thing, 0));
    with_later((), |later| {
        later.let_in();
        // The next run doesn't pay for this one's end.
        later.credit = 0;
    });
}

/// Look at what waited longest in an age, through `most` values. Whether it
/// went; if not, it is one age older.
fn look_at_the_oldest(age: usize, most: usize) -> bool {
    let Some(known) = with_later(None, |later| later.known[age].pop_front()) else {
        return false;
    };
    let thing = match &known {
        Known::Scope(scope) => scope.upgrade().map(Thing::Scope),
        Known::Cell(cell) => cell.upgrade().map(Thing::Cell),
        Known::Func(f) => f.upgrade().map(Thing::Func),
    };
    // Until the search is done `thing` is the one hold who asks has on it.
    let Some(thing) = thing else {
        return true;
    };
    #[cfg(test)]
    tests::LOOKED.set(tests::LOOKED.get() + 1);
    let mut kept = false;
    let once = std::iter::once(thing.clone());
    search(once, Look::Later(most), |_| kept = true);
    if kept {
        let older = (age + 1).min(AGES - 1);
        with_later((), |later| later.outside.push((older, known)));
    }
    !kept
}

#[cfg(test)]
mod tests;
