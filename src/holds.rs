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
//! Each thing that ends earns credit ([`earn`]), by what it holds. A search
//! that lets something go is free: what went was made once, and goes once. One
//! that finds nothing is charged for the values it looked at, and no search is
//! begun without credit. So a million closures, each of which holds the one
//! before, cost a few looks each and not a walk along the chain.
//!
//! And what is remembered is not looked at at once. It is left alone for a
//! while ([`A_WHILE`]), in which most of what was handed to a call is gone, and
//! for twice as long after each look it outlives. So what lives as long as the
//! run is looked at a handful of times, however much comes and goes beside it,
//! and what is gone waits about as long as it lived. The first few looks come
//! one soon after the other, each twice as long: a short one may see too little.
//!
//! A new closure has earned next to nothing ([`is_made`]). It is made in a
//! moment, whatever it is over, and mostly gone in the next. If each earned by
//! all it is over, a loop that hands closures to a call would buy looks at
//! whatever else is alive just then. So it earns by what it holds when its first
//! while is over and it is still there. And if a glance says that somebody has it
//! then, a call that runs for longer than that, it isn't looked at yet either.
//! Until its first while is over it has a place among the young ([`Clock`]), and it
//! leaves that when it goes. So one that is made, called and gone by then is written
//! down once and struck out once, and nothing of it waits.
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
//!
//! # An object and its functions
//!
//! That is the ring that most programs make, and none of this is needed to find it. A
//! map counts the functions that captured it by themselves, so it knows when nobody else
//! holds it (`held.rs`, `only_functions_hold`). If those functions are all in the map, and
//! nobody has one of them, it all goes at that moment. The functions were remembered when
//! they were made all the same, for the longer ways. They are gone when their turn comes,
//! which takes no look.

use crate::interp::env::{Env, NameHasher, Scope};
use crate::value::{FnBody, Function, List, Map, Value};
use crate::vm::{captures_of, place_of, Capture, Cell, Shared};
use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, VecDeque};
use std::hash::BuildHasherDefault;
use std::mem::ManuallyDrop;
use std::rc::{Rc, Weak};

/// The most values one search looks at when a call, a block or a turn of a
/// loop ends: most scopes something still holds are those of a function that
/// was handed out, and have a few names.
const AT_A_CALL: usize = 128;

/// How far a look at what was handed out goes. A thing's first one goes
/// through so many values, and each that it outlives makes it older, by one
/// age: the next is twice as long, up to the longest there is.
const LATER_ON: usize = 64;
const AGES: usize = 5;
const MUCH_LATER: usize = LATER_ON << (AGES - 1);

/// What a thing that ends earns, and what it earns beside for each value it
/// holds. As much as two looks at a small thing cost: where half of what is
/// remembered is gone, one of two looks finds one, for the one that came.
const EARNED: i32 = 16;
const EARNED_A_VALUE: i32 = 2;

/// How long a thing waits for its first look, by what is earned in the
/// meantime: as much as so many small things bring, or one large one. As long
/// again for each longer look, and twice as long after each of the longest.
const A_WHILE: u64 = 16 * EARNED as u64;

/// Where things wait for a look: a row for each length one has, and behind them
/// a row for each time the wait doubles. A thing begins in its age's own row and
/// goes to the next with each look it outlives. In the last one it is looked at
/// once in some billion values that come by.
const ROWS: usize = AGES + 24;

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
            Value::List(items) => Some(Thing::List(List::clone(items))),
            Value::Map(entries) => Some(Thing::Map(Map::clone(entries))),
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
            Thing::List(items) => (List::address(items), List::strong_count(items) - 1),
            Thing::Map(entries) => (Map::address(entries), Map::strong_count(entries) - 1),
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
            // Nobody has it open any more when what was in it goes.
            Thing::List(items) => {
                let gone = items.borrow_mut().let_go();
                drop(gone);
            }
            Thing::Map(entries) => {
                let gone = entries.borrow_mut().let_go();
                drop(gone);
            }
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
    /// And lists and maps, the shortest at the top: whether a hold on it was
    /// not come across yet, and how many values each has.
    data: BinaryHeap<Reverse<(bool, usize, usize)>>,
    /// Whether a list or a map is gone into before every hold on it was come
    /// across.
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
    /// A list or a map is gone into when every hold on it was come across. A
    /// later look goes into others too, last of all: one can be an object whose
    /// methods hold it. Not into a long one: that is a table many read.
    fn hold(&mut self, thing: Thing) {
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
            Some(values) if all => self.data.push(Reverse((false, values, node))),
            Some(values) if self.any && values <= self.most / 2 => {
                self.data.push(Reverse((true, values, node)));
            }
            _ => return,
        }
        n.thing = Some(thing);
    }

    /// `false` when no more values may be looked at.
    fn value(&mut self, v: &Value) -> bool {
        let Some(left) = self.left.checked_sub(1) else {
            return false;
        };
        self.left = left;
        #[cfg(test)]
        tests::WALKED.set(tests::WALKED.get() + 1);
        if let Some(thing) = Thing::of(v) {
            self.hold(thing);
        }
        true
    }

    fn go_into(&mut self, thing: &Thing) {
        match thing {
            Thing::Scope(scope) => {
                scope.each_value(|v| self.value(v));
                if let Some(parent) = scope.parent() {
                    self.hold(Thing::Scope(Env::clone(parent)));
                }
            }
            Thing::Cell(cell) => {
                if let Ok(v) = cell.try_borrow() {
                    self.value(&v);
                }
            }
            Thing::Func(f) => {
                if let Some(walked) = f.as_walked() {
                    self.hold(Thing::Scope(Env::clone(&walked.closure)));
                }
                for capture in captures_of(f) {
                    match capture {
                        Capture::Value(v) => {
                            self.value(v);
                        }
                        Capture::Cell(cell) => self.hold(Thing::Cell(Cell::clone(cell))),
                    }
                }
            }
            Thing::List(items) => {
                if let Ok(items) = items.try_borrow() {
                    let _ = items.iter().all(|v| self.value(v));
                }
            }
            Thing::Map(entries) => {
                if let Ok(entries) = entries.try_borrow() {
                    let _ = entries.values().all(|v| self.value(v));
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
    let Some(known) = Known::of(&thing) else {
        return;
    };
    let age = age_of(values);
    let looks = by_the_clock(false, |clock| clock.earn(values) && clock.is_due());
    with_later((), |later| later.take_in(known, age));
    look_if(looks);
}

/// [`later`] for a closure over a list or a map, made just now over so many `values`. Most are
/// gone before anybody looks, and cost no more than this and [`leaves`].
#[inline(always)]
pub(crate) fn is_made(f: &Rc<Function>, values: usize) {
    look_if(by_the_clock(false, |clock| {
        let now = clock.goes_on(values);
        clock.takes_in(f, now + A_WHILE);
        (clock.gets(EARNED) && clock.is_due()) || clock.may_have_grown_up(now)
    }));
}

/// The closure goes that has this `place` among the young ([`place_of`]), if it has one still.
#[inline(always)]
pub(crate) fn leaves(place: u16) {
    by_the_clock((), |clock| {
        drop(clock.takes_out(usize::from(place).wrapping_sub(1)))
    });
}

/// Whether the functions that captured the map at `address` are all among `values`, which are the
/// map's own, and nobody else has any of them. There are so many `functions`. The first that
/// somebody else has says no for all of them.
pub(crate) fn are_all_in(values: &[Value], address: usize, functions: usize) -> bool {
    let is_it = |c: &&Capture| match c {
        Capture::Value(Value::Map(map)) => Map::address(map) == address,
        _ => false,
    };
    let mut own = 0;
    for value in values {
        let Value::Func(f) = value else {
            continue;
        };
        let captured = captures_of(f).iter().filter(is_it).count();
        if captured > 0 && Rc::strong_count(f) > 1 {
            return false;
        }
        own += captured;
    }
    own == functions
}

/// How many values of a list or a map a glance goes through.
const A_GLANCE: usize = 64;

/// Whether somebody has the closure `f` whom a glance at what it captured doesn't
/// come across: the list or the map that it is in, an object whose method it is.
/// Most often a call has it that is still running. Who asks has one hold on it.
///
/// What holds itself by a longer way looks the same, and is found by its next look.
/// Of a large map a glance can't say it: its methods are among many fields.
fn is_held_elsewhere(f: &Rc<Function>) -> bool {
    let is_it = |v: &&Value| matches!(v, Value::Func(g) if Rc::ptr_eq(g, f));
    let holds = |v: &Value| match v {
        Value::List(items) => items.try_borrow().map_or(0, |items| {
            let few = items.iter().take(A_GLANCE);
            few.filter(is_it).count()
        }),
        Value::Map(entries) => entries.try_borrow().map_or(0, |entries| {
            let is_large = entries.len() > A_GLANCE;
            match is_large {
                true => Rc::strong_count(f),
                false => entries.values().filter(is_it).count(),
            }
        }),
        other => usize::from(is_it(&other)),
    };
    let found = captures_of(f).iter().map(|c| match c {
        Capture::Value(v) => holds(v),
        Capture::Cell(cell) => cell.try_borrow().map_or(0, |v| holds(&v)),
    });
    1 + found.sum::<usize>() < Rc::strong_count(f)
}

/// Whether all that is remembered is looked at wherever something could be, and not a little of
/// it now and then. The tests say so, and in a build that counts its values (`bench-stats`, which
/// no release has) `CIG_LOOKS=always` does. If the search ever lets go of something that somebody
/// still has, any program finds it that way, on a heap with a fence above all.
#[cfg(any(test, feature = "bench-stats"))]
pub(crate) fn looks_always() -> bool {
    #[cfg(test)]
    return tests::EAGER.get();
    #[cfg(not(test))]
    {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ON.get_or_init(|| std::env::var("CIG_LOOKS").is_ok_and(|v| v == "always"))
    }
}

/// Whether a test wants to see what is there without any look.
#[cfg(test)]
pub(crate) fn is_off() -> bool {
    tests::OFF.get()
}

#[inline(always)]
fn look_if(looks: bool) {
    // Most often there is nothing to look at, and this is all.
    #[cfg(any(test, feature = "bench-stats"))]
    let looks = looks || looks_always();
    if looks {
        look_again();
    }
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

/// How many values `f` captured, with those in the lists and maps among them.
fn values_captured(f: &Function) -> usize {
    let values = captures_of(f).iter().map(|c| match c {
        Capture::Value(v) => 1 + values_in(v),
        Capture::Cell(_) => 1,
    });
    values.sum()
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
            Value::List(items) => match List::strong_count(items) {
                1 => unclear = true,
                _ => kept = true,
            },
            Value::Map(entries) => match Map::strong_count(entries) {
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
        let shortest = |data: &mut BinaryHeap<_>| data.pop().map(|Reverse((_, _, node))| node);
        self.todo.pop().or_else(|| shortest(&mut self.data))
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

impl Known {
    /// Nothing of a list or a map: they are found by what holds them.
    fn of(thing: &Thing) -> Option<Known> {
        Some(match thing {
            Thing::Scope(scope) => Known::Scope(Rc::downgrade(scope)),
            Thing::Cell(cell) => Known::Cell(Rc::downgrade(cell)),
            Thing::Func(f) => Known::Func(Rc::downgrade(f)),
            Thing::List(_) | Thing::Map(_) => return None,
        })
    }

    /// The thing, if something holds it still.
    fn still(&self) -> Option<Thing> {
        match self {
            Known::Scope(scope) => scope.upgrade().map(Thing::Scope),
            Known::Cell(cell) => cell.upgrade().map(Thing::Cell),
            Known::Func(f) => f.upgrade().map(Thing::Func),
        }
    }
}

/// Something that waits to be looked at again.
struct Waits {
    known: Known,
    /// What [`Clock::earned`] says when its turn has come.
    due: u64,
}

impl Waits {
    /// `known` in `row` from now on, when the clock says `now`.
    fn new(known: Known, row: usize, now: u64) -> Waits {
        let doubled = (row + 1).saturating_sub(AGES);
        let due = now.saturating_add(A_WHILE << doubled);
        Waits { known, due }
    }
}

/// What was earned, and the closures over a list or a map that were made last.
///
/// Whoever makes such a closure reads and writes most of this, and has nothing to do with
/// [`Later`] in nearly every case.
struct Clock {
    /// All that was earned so far, whatever became of it.
    earned: Moment,
    /// The same, if new closures earned by what they are over as well. Nobody but
    /// they goes by it.
    moment: Moment,
    /// Nothing in [`Later::rows`] is due before this.
    due: Moment,
    /// What searches that find nothing may still cost.
    credit: std::cell::Cell<i32>,
    /// The young: closures since they were made, each with what [`Clock::moment`] says when its
    /// first while is over. That is the same length for all. So the first that came is the first
    /// to go on, and they have the places one after the other, round and round.
    young: [(Place, Moment); YOUNG],
    /// Nobody's first while is over before this: when the first one's is that was there when
    /// somebody looked.
    until: Moment,
    /// Which of the places are taken, and how many were given out so far. Each closure knows its
    /// own and leaves it when it goes ([`leaves`]), so its block is free at once.
    taken: std::cell::Cell<u32>,
    given: std::cell::Cell<u32>,
}

type Moment = std::cell::Cell<u64>;

/// (There is nothing to do for it when a thread ends, so the clock is there until the thread is
/// gone. Whoever goes by then leaves its place as ever.)
type Place = std::cell::Cell<Option<ManuallyDrop<Weak<Function>>>>;

/// Twice as many as can come in one while, since each earns something.
const YOUNG: usize = 2 * (A_WHILE / EARNED as u64) as usize;
const _: () = assert!(YOUNG == u32::BITS as usize);

/// The place of a closure that is among the young no more, or not yet. Theirs are 1 to [`YOUNG`].
pub(crate) const GROWN_UP: u16 = YOUNG as u16 + 1;

impl Clock {
    /// Something with `values` in it has ended, or is remembered. Whether a
    /// search may be begun.
    fn earn(&self, values: usize) -> bool {
        self.goes_on(values);
        self.gets(EARNED + by_values(values))
    }

    /// As much later as something with `values` in it brings. When it is by then.
    #[inline(always)]
    fn goes_on(&self, values: usize) -> u64 {
        const EACH: u64 = EARNED as u64;
        let more = EARNED_A_VALUE as u64 * values.min(CREDIT as usize) as u64;
        self.moment.set(self.moment.get() + EACH + more);
        self.moment.get()
    }

    #[inline(always)]
    fn gets(&self, earned: i32) -> bool {
        self.earned
            .set(self.earned.get() + u64::from(earned.unsigned_abs()));
        self.credit.set((self.credit.get() + earned).min(CREDIT));
        self.credit.get() > 0
    }

    /// Whether something in the rows may be due.
    #[inline(always)]
    fn is_due(&self) -> bool {
        self.due.get() <= self.earned.get()
    }

    /// `f` was made just now, and has the next place. Its first while is over at `until`.
    #[inline(always)]
    fn takes_in(&self, f: &Rc<Function>, until: u64) {
        let (at, taken) = (self.given.get() as usize % YOUNG, self.taken.get());
        debug_assert!(taken >> at & 1 == 0, "the first of so many is still young");
        let (place, its_until) = &self.young[at];
        place.set(Some(ManuallyDrop::new(Rc::downgrade(f))));
        its_until.set(until);
        if taken == 0 {
            self.until.set(until);
        }
        self.taken.set(taken | 1 << at);
        self.given.set(self.given.get().wrapping_add(1));
        if let Some(its) = place_of(f) {
            its.set(at as u16 + 1);
        }
    }

    /// Who is `at` this place, if somebody is. It's free from now on.
    #[inline(always)]
    fn takes_out(&self, at: usize) -> Option<Weak<Function>> {
        let (place, _) = self.young.get(at)?;
        self.taken.set(self.taken.get() & !(1 << at));
        place.take().map(ManuallyDrop::into_inner)
    }

    /// Whether the first while of a closure is over that is still there, now that it is `now`.
    #[inline(always)]
    fn may_have_grown_up(&self, now: u64) -> bool {
        self.until.get() <= now && self.has_grown_up()
    }

    #[cold]
    #[inline(never)]
    fn has_grown_up(&self) -> bool {
        let first = self.the_first().map(|at| self.young[at].1.get());
        self.until.set(first.unwrap_or(u64::MAX));
        self.until.get() <= self.moment.get()
    }

    fn is_over(&self, at: usize) -> bool {
        self.young[at].1.get() <= self.moment.get()
    }

    /// Where the first one is that came and is still there.
    fn the_first(&self) -> Option<usize> {
        let next = self.given.get() % u32::BITS;
        let first = self.taken.get().rotate_right(next).trailing_zeros();
        (first < u32::BITS).then_some((next + first) as usize % YOUNG)
    }

    /// The first one that `may` go on now, and is young no more.
    fn grows_up(&self, may: impl Fn(usize) -> bool) -> Option<Rc<Function>> {
        let at = self.the_first().filter(|at| may(*at))?;
        let f = self.takes_out(at)?.upgrade()?;
        place_of(&f)?.set(GROWN_UP);
        Some(f)
    }
}

thread_local! {
    static CLOCK: Clock = const {
        Clock {
            earned: Moment::new(0),
            moment: Moment::new(0),
            due: Moment::new(u64::MAX),
            credit: std::cell::Cell::new(0),
            young: [const { (Place::new(None), Moment::new(0)) }; YOUNG],
            until: Moment::new(u64::MAX),
            taken: std::cell::Cell::new(0),
            given: std::cell::Cell::new(0),
        }
    };
}

#[inline(always)]
fn by_the_clock<T>(or: T, f: impl FnOnce(&Clock) -> T) -> T {
    // (Where a target keeps it behind a key, that may be gone at a thread's end. Nothing is
    // looked at any more then.)
    CLOCK.try_with(f).unwrap_or(or)
}

struct Later {
    /// What is to be looked at again ([`ROWS`]). All of one row wait equally
    /// long, so the one that came first is due first.
    rows: [VecDeque<Waits>; ROWS],
    /// How many looks there were: which row is next.
    turn: u32,
}

impl Later {
    /// What the next look is at. First a closure whose first while is over, which
    /// earns by what it holds now, unless a glance says that somebody has it
    /// ([`is_held_elsewhere`]). Then those whose turn has come: in the first row
    /// every other time, in the one after that every fourth, and so on. A row that
    /// has nothing to look at leaves its turn to one before it. What is gone by
    /// itself is forgotten on the way. With the row it was in.
    fn next(&mut self) -> Option<(Thing, usize)> {
        while let Some(f) = by_the_clock(None, |clock| clock.grows_up(|at| clock.is_over(at))) {
            let values = values_captured(&f);
            let age = age_of(values);
            let gets = |clock: &Clock| clock.gets(by_values(values));
            if !is_held_elsewhere(&f) && by_the_clock(false, gets) {
                return Some((Thing::Func(f), age));
            }
            self.take_in(Known::Func(Rc::downgrade(&f)), age);
        }
        let may = |clock: &Clock| clock.is_due() && clock.credit.get() > 0;
        let now = by_the_clock(None, |clock| may(clock).then_some(clock.earned.get()))?;
        self.turn = self.turn.wrapping_add(1);
        let first = (self.turn.trailing_zeros() as usize).min(ROWS - 1);
        for n in (0..=first).rev().chain(first + 1..ROWS) {
            let row = &mut self.rows[n];
            while row.front().is_some_and(|waits| waits.due <= now) {
                if let Some(thing) = row.pop_front()?.known.still() {
                    return Some((thing, n));
                }
            }
        }
        let fronts = self.rows.iter().filter_map(VecDeque::front);
        let due = fronts.map(|waits| waits.due).min().unwrap_or(u64::MAX);
        by_the_clock((), |clock| clock.due.set(due));
        None
    }

    /// `known` waits in `row` from now on. It is due when some time has gone by,
    /// so whoever looks just now is not at it again.
    fn take_in(&mut self, known: Known, row: usize) {
        by_the_clock((), |clock| {
            let waits = Waits::new(known, row, clock.earned.get());
            clock.due.set(clock.due.get().min(waits.due));
            self.rows[row].push_back(waits);
        });
    }
}

thread_local! {
    static LATER: RefCell<Later> = const {
        RefCell::new(Later {
            rows: [const { VecDeque::new() }; ROWS],
            turn: 0,
        })
    };
}

fn with_later<T>(or: T, f: impl FnOnce(&mut Later) -> T) -> T {
    // At a thread's end the list is gone, and nothing is looked at any more.
    let done = LATER.try_with(|later| later.try_borrow_mut().ok().map(|mut later| f(&mut later)));
    done.ok().flatten().unwrap_or(or)
}

/// What a thing earns for the `values` it holds.
fn by_values(values: usize) -> i32 {
    let values = i32::try_from(values).unwrap_or(CREDIT).min(CREDIT);
    EARNED_A_VALUE * values
}

/// [`Clock::earn`].
fn earn(values: usize) -> bool {
    by_the_clock(false, |clock| clock.earn(values))
}

/// A search looked at `values` and found nothing.
fn charge(values: usize) {
    let values = i32::try_from(values).unwrap_or(CREDIT);
    by_the_clock((), |clock| {
        let left = clock.credit.get().saturating_sub(A_SEARCH + values);
        clock.credit.set(left);
    });
}

/// How old a thing that holds `values` begins: its first look goes through
/// twice as many, or as many as any does.
fn age_of(values: usize) -> usize {
    let long = |age: &usize| LATER_ON << age >= values.saturating_mul(2);
    (0..AGES).find(long).unwrap_or(AGES - 1)
}

/// Put `thing` with what is looked at again.
fn remember(thing: Thing, age: usize) {
    if let Some(known) = Known::of(&thing) {
        with_later((), |later| later.take_in(known, age));
    }
}

/// Something has ended or was remembered: look at others as long as there is
/// credit. There is never much more here that nobody can ask for than what
/// somebody can: only looks at the latter are charged.
fn look_again() {
    #[cfg(any(test, feature = "bench-stats"))]
    if looks_always() {
        look_at_all();
        return;
    }
    for _ in 0..LOOKS {
        let Some((thing, row)) = with_later(None, Later::next) else {
            break;
        };
        let far = LATER_ON << row.min(AGES - 1);
        look_at(thing, row, far);
    }
}

/// Look once at all of them, as long as a look may be. Whether any went.
fn look_at_all() -> bool {
    let all: Vec<(usize, Known)> = with_later(Vec::new(), |later| {
        let rows = later.rows.iter_mut().enumerate();
        let old = rows.flat_map(|(n, row)| row.drain(..).map(move |waits| (n, waits.known)));
        let young = || by_the_clock(None, |clock| clock.grows_up(|_| true));
        let new = std::iter::from_fn(young).map(|f| (0, Known::Func(Rc::downgrade(&f))));
        old.chain(new).collect()
    });
    let mut any = false;
    for (row, known) in all {
        any |= match known.still() {
            Some(thing) => look_at(thing, row, MUCH_LATER),
            None => true,
        };
    }
    any
}

/// A run has ended in a process that goes on, and `things` are what its top
/// level had: most of the script may hang together there. What was let go of
/// and not looked at yet goes first, for it holds the top level's names too.
pub(crate) fn end_of_a_run(things: impl Iterator<Item = Thing>) {
    while look_at_all() {}
    let end = Look::Later(AT_THE_END);
    search(things, end, |thing| remember(thing, 0));
    // And those that no function leads to.
    crate::held::rings::look_at_all();
    // The next run doesn't pay for this one's end.
    by_the_clock((), |clock| clock.credit.set(0));
}

/// Look at `thing`, whose turn had come in `row`, through as many as `most`
/// values. Whether it went. If not, it waits in the next row.
fn look_at(thing: Thing, row: usize, most: usize) -> bool {
    #[cfg(test)]
    tests::LOOKED.set(tests::LOOKED.get() + 1);
    let mut kept = false;
    // Until the search is done `thing` is the one hold who asks has on it.
    let once = std::iter::once(thing.clone());
    search(once, Look::Later(most), |_| kept = true);
    let Some(known) = Known::of(&thing).filter(|_| kept) else {
        return true;
    };
    with_later((), |later| later.take_in(known, (row + 1).min(ROWS - 1)));
    false
}

#[cfg(test)]
mod tests;
