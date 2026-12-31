// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Drops of bounded depth.
//!
//! A value is dropped by the compiler's glue, which calls itself once
//! for every level a value is nested: a list in a list in a list, a few
//! million deep, was a few million frames of it, and the stack ended
//! first (cig-script#351). Everything a script can nest lies behind one
//! of five kinds of storage, and each of them asks here before its
//! children go: the block of a list or a map ([`crate::held`]), a scope
//! ([`crate::interp::env::Scope`]), what a closure captured and the
//! inside of a cell closures share (both `crate::vm`), and a chain's
//! steps ([`crate::value::Chain`]).
//!
//! The thread counts how many of those drops lie inside one another.
//! One that would be past the [`DEPTH`]th inside the others does not
//! drop its children: it hands them over whole ([`later`]), and the
//! outermost drop, when its own children are gone, drops what was
//! handed over, in a loop, until nothing is left. So no drop is more
//! than [`DEPTH`] levels of glue deep, however deep the value.
//!
//! How a kind of storage is guarded. Its `Drop::drop` calls [`enter`],
//! and hands its children over where that says to. Its last field is a
//! [`Leave`], which has no size: fields are dropped in the order they
//! are declared, after `Drop::drop` and on an unwind too, so the
//! children are dropped by the glue as they always were, between the
//! two, and the level is put back whatever happens in between. (A
//! block is taken apart by one function, which has the two in it.)
//!
//! A value that is not deep pays the count and nothing else: for a
//! container that is freed, one add to the count before its children
//! go and one after, each with a branch on its sign, and nothing where
//! a count of references goes down without reaching zero. The count is
//! kept so that its sign says all a shallow drop asks ([`REST`]), and
//! nothing is looked up in the list unless something was put there.
//!
//! No drop does anything a script can see, so the order children go in
//! is nobody's to rely on, and it changes here only past [`DEPTH`].

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::mem::ManuallyDrop;

/// How many guarded drops lie inside one another before the next hands
/// its children over. Measured from where an unguarded drop ran out of
/// the run's 256 MiB: a level is about 64 bytes of stack for a list and
/// about 110 for a map or a closure's scope in a release build, and
/// about 400 and 900 in a build that optimizes nothing. So this many
/// levels are under 8 KiB of stack in a release build; in a build that
/// optimizes nothing a list this deep is dropped on a 32 KiB stack and
/// the widest kind, a scope too large for the pool, on 96. A hand-over
/// (a box, a push and a pop) comes once in this many containers freed.
pub(crate) const DEPTH: u32 = 64;

thread_local! {
    /// The count of guarded drops running inside one another, kept as
    /// [`REST`] plus that many, plus [`WAITING`] while something is in
    /// `LATER`.
    static STATE: Cell<i32> = const { Cell::new(REST) };
    /// Children handed over, each a container's storage whole.
    ///
    /// It has no destructor, so it's there until the thread is gone, for whatever a thread's end
    /// drops as well. What waits in it is dropped by [`drain`] and by nothing else: after a panic
    /// it stays where it is. A destructor would drop it with nowhere to hand anything over to,
    /// and a deep value would take the stack.
    static LATER: RefCell<ManuallyDrop<Vec<Box<dyn Any>>>> =
        const { RefCell::new(ManuallyDrop::new(Vec::new())) };
}

/// What `STATE` holds with no guarded drop running and nothing handed
/// over. The count starts this far under zero so that it is negative
/// exactly while a drop may drop its children where they are: [`enter`]
/// adds one, and the add that takes it to zero is the one past
/// [`DEPTH`] levels.
const REST: i32 = -(DEPTH as i32) - 1;

/// What is added to `STATE` while something is in `LATER`: more than
/// any level, so the count is not negative, and both [`enter`] and
/// [`Leave`] go the slow way, which is where the list is looked into.
const WAITING: i32 = 1 << 30;

#[cfg(test)]
thread_local! {
    /// How many times a drop on this thread put its children in `LATER`.
    static HANDED: Cell<u64> = const { Cell::new(0) };
    /// How many times an outermost drop on this thread looked into `LATER`.
    static LOOKED: Cell<u64> = const { Cell::new(0) };
}

/// A guarded drop begins: one level more, until its [`Leave`] is
/// dropped. `true` when it may drop its children where they are;
/// `false` when it is too deep to, and hands them to [`later`] first.
#[inline(always)]
pub(crate) fn enter() -> bool {
    let now = state().wrapping_add(1);
    set_state(now);
    now < 0 || entered_slow()
}

/// [`enter`] where the count is not negative: the level is past
/// [`DEPTH`], or something waits and the count under that is what says.
#[cold]
#[inline(never)]
fn entered_slow() -> bool {
    counted() < 0
}

/// The end of a guarded drop: dropping it puts the level back, and in
/// the outermost drop it then drops what was handed over. It is the
/// last field of a guarded kind of storage, one for each call of
/// [`enter`].
pub(crate) struct Leave(());

/// The same as a local, declared before [`enter`] is called. A build
/// that counts doesn't count it: what goes there is counted as long as
/// it's there, or not at all. With one more for each level a deep value
/// would count twice while it goes.
pub(crate) struct Level(());

impl Level {
    #[inline(always)]
    pub(crate) const fn new() -> Level {
        Level(())
    }
}

impl Default for Leave {
    #[inline(always)]
    fn default() -> Leave {
        Leave::new()
    }
}

impl Leave {
    #[cfg(not(any(test, feature = "bench-stats")))]
    #[inline(always)]
    pub(crate) const fn new() -> Leave {
        Leave(())
    }

    /// In a build that counts, every one there is ([`alive`]).
    #[cfg(any(test, feature = "bench-stats"))]
    pub(crate) fn new() -> Leave {
        count(1);
        Leave(())
    }
}

/// A list's or a map's block is made ([`crate::held`]): one more of what a build
/// that counts them counts. Its drop is guarded where it happens, and no [`Leave`]
/// lies in it.
#[inline(always)]
pub(crate) fn one_more() {
    #[cfg(any(test, feature = "bench-stats"))]
    count(1);
}

/// And one is given back.
#[inline(always)]
pub(crate) fn one_less() {
    #[cfg(any(test, feature = "bench-stats"))]
    count(-1);
}

/// The count of a process, whichever thread asks at its end.
#[cfg(all(feature = "bench-stats", not(test)))]
static ALIVE: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

/// The most there were at once.
#[cfg(all(feature = "bench-stats", not(test)))]
static MOST: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

#[cfg(all(feature = "bench-stats", not(test)))]
fn count(by: i64) {
    let order = std::sync::atomic::Ordering::Relaxed;
    let now = ALIVE.fetch_add(by, order) + by;
    // One more is all that can make it more.
    if by > 0 && now > MOST.load(order) {
        MOST.fetch_max(now, order);
    }
}

/// The most that were alive at once so far.
#[cfg(all(feature = "bench-stats", not(test)))]
pub(crate) fn most_alive() -> i64 {
    MOST.load(std::sync::atomic::Ordering::Relaxed)
}

/// How many lists, maps, scopes, cells and closures there are now, in a build
/// that counts them (the `bench-stats` feature): every guarded kind of storage
/// has one [`Leave`]. A value nobody has any more and nobody freed is one of
/// them, so two ways of running a script that leave the same behind have lost
/// nothing the other did not.
#[cfg(all(feature = "bench-stats", not(test)))]
pub(crate) fn alive() -> i64 {
    ALIVE.load(std::sync::atomic::Ordering::Relaxed)
}

// Tests run beside each other, so each counts its own thread's.
#[cfg(test)]
thread_local! {
    static ALIVE: Cell<i64> = const { Cell::new(0) };
    /// The most there were at once since somebody asked ([`most_alive`]).
    static MOST: Cell<i64> = const { Cell::new(0) };
}

#[cfg(test)]
fn count(by: i64) {
    let now = ALIVE.try_with(|alive| {
        alive.set(alive.get() + by);
        alive.get()
    });
    let _ = MOST.try_with(|most| most.set(most.get().max(now.unwrap_or(0))));
}

/// The most that were alive at once since this was asked last.
#[cfg(test)]
pub(crate) fn most_alive() -> i64 {
    MOST.try_with(|most| most.replace(alive())).unwrap_or(0)
}

#[cfg(test)]
pub(crate) fn alive() -> i64 {
    ALIVE.try_with(Cell::get).unwrap_or(0)
}

impl Drop for Leave {
    #[inline(always)]
    fn drop(&mut self) {
        #[cfg(any(test, feature = "bench-stats"))]
        count(-1);
        left();
    }
}

impl Drop for Level {
    #[inline(always)]
    fn drop(&mut self) {
        left();
    }
}

/// One level less.
#[inline(always)]
fn left() {
    let now = state().wrapping_sub(1);
    set_state(now);
    if now >= 0 {
        left_slow();
    }
}

/// [`left`] where the count is not negative, which is where
/// something waits: the outermost drop, back at rest, drops it; a drop
/// inside another has nothing to do.
#[cold]
#[inline(never)]
fn left_slow() {
    if state() == REST.wrapping_add(WAITING) {
        drain();
    }
}

// `STATE` has no destructor, so on every target with native
// thread-locals it is there as long as the thread is. Read with
// `try_with` all the same: where a target keeps it behind a key and the
// key is gone, the count reads as at rest.
#[inline(always)]
fn state() -> i32 {
    STATE.try_with(Cell::get).unwrap_or(REST)
}

#[inline(always)]
fn set_state(to: i32) {
    let _ = STATE.try_with(|s| s.set(to));
}

/// Something was handed over and is not dropped yet.
fn waiting() -> bool {
    state() >= WAITING / 2
}

/// `STATE` without [`WAITING`]: [`REST`] plus the level.
fn counted() -> i32 {
    match waiting() {
        true => state().wrapping_sub(WAITING),
        false => state(),
    }
}

/// How many guarded drops are running inside one another.
#[cfg(test)]
fn level() -> u32 {
    counted().wrapping_sub(REST) as u32
}

/// Hand `children` over to the outermost drop on this thread: what a
/// drop does when [`enter`] said it is too deep. Where a target keeps
/// the list behind a key and the key is gone, they are dropped here.
#[cold]
#[inline(never)]
pub(crate) fn later(children: Box<dyn Any>) {
    let mut children = Some(children);
    let _ = LATER.try_with(|l| {
        if let Ok(mut l) = l.try_borrow_mut() {
            l.extend(children.take());
            if !waiting() {
                set_state(state().wrapping_add(WAITING));
            }
            #[cfg(test)]
            HANDED.with(|n| n.set(n.get() + 1));
        }
    });
    drop(children);
}

/// [`later`] for storage that has an empty form: the storage is left
/// empty, and what it held is handed over whole.
#[cold]
#[inline(never)]
pub(crate) fn later_all<T: Default + 'static>(storage: &mut T) {
    later(Box::new(std::mem::take(storage)));
}

/// The outermost drop's last act: drop what was handed over, one entry
/// at a time, each one level deep, until nothing is. The list is not
/// borrowed while an entry drops.
fn drain() {
    // An unwind is on its way through this drop: what waits is left to
    // the next outermost drop, so nothing more runs while it passes.
    if std::thread::panicking() {
        return;
    }
    // One level is held for the whole loop, so no drop inside it starts
    // a loop of its own. If an entry's drop unwinds, the level goes back
    // to none with the rest still waiting.
    struct Held;
    impl Drop for Held {
        fn drop(&mut self) {
            set_state(REST.wrapping_add(WAITING));
        }
    }
    set_state(REST.wrapping_add(1));
    let held = Held;
    #[cfg(test)]
    LOOKED.with(|n| n.set(n.get() + 1));
    loop {
        let next = LATER
            .try_with(|l| {
                let mut l = l.try_borrow_mut().ok()?;
                let next = l.pop();
                if next.is_none() {
                    // Nobody else gives its room back.
                    drop(std::mem::take(&mut **l));
                }
                next
            })
            .ok()
            .flatten();
        match next {
            Some(children) => drop(children),
            // Nothing is left, or the list is gone with the thread.
            None => break,
        }
    }
    std::mem::forget(held);
    set_state(REST);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interp::env::Scope;
    use crate::syntax::ast::{Block, Pending};
    use crate::syntax::span::Span;
    use crate::value::{Chain, ChainStep, FnCode, Function, Value};
    use indexmap::IndexMap;
    use std::rc::Rc;

    /// Levels the tests' stack holds no frame of glue each for: it is
    /// [`SMALL`] bytes, and a level of the shallowest kind is some sixty
    /// bytes in a release build.
    const DEEP: usize = 200_000;

    /// The tests' stack: what a few hundred levels of glue take in a
    /// build that optimizes nothing and a few thousand in a release
    /// build, and more than [`DEPTH`] levels of the widest kind take in
    /// either.
    const SMALL: usize = 256 * 1024;

    /// `work` on a thread of its own with [`SMALL`] bytes of stack: its
    /// thread-locals are new, and what it leaves is dropped with it.
    fn on_a_small_stack(work: impl FnOnce() + Send + 'static) {
        std::thread::Builder::new()
            .stack_size(SMALL)
            .spawn(work)
            .expect("a thread")
            .join()
            .expect("the thread ends well");
    }

    fn handed() -> u64 {
        HANDED.with(Cell::get)
    }

    fn looked() -> u64 {
        LOOKED.with(Cell::get)
    }

    fn left() -> usize {
        LATER.with(|l| l.borrow().len())
    }

    /// Nothing is in a drop, and nothing waits for one.
    fn at_rest() {
        assert_eq!(level(), 0, "the level");
        assert!(!waiting(), "something waits");
        assert_eq!(left(), 0, "the list");
    }

    /// `levels` lists, each the one item of the next, around `inside`.
    fn lists(levels: usize, inside: Value) -> Value {
        (0..levels).fold(inside, |v, _| Value::list(vec![v]))
    }

    /// `levels` maps, each the one value of the next.
    fn maps(levels: usize) -> Value {
        (0..levels).fold(Value::Null, |v, _| {
            let mut m = IndexMap::new();
            m.insert("a".to_string(), v);
            Value::map(m)
        })
    }

    /// `levels` maps whose entries are in a table and not in a row
    /// (made with room for more than a row holds), each the one value
    /// of the next.
    fn tables(levels: usize) -> Value {
        (0..levels).fold(Value::Null, |v, _| {
            let mut m = crate::shape::Entries::with_capacity(crate::shape::RECORD + 1);
            m.insert("a".into(), v);
            Value::record(m)
        })
    }

    /// `turns` times a list in a map in a list.
    fn mixed(turns: usize) -> Value {
        (0..turns).fold(Value::Null, |v, _| {
            let mut m = IndexMap::new();
            m.insert("a".to_string(), Value::list(vec![v]));
            Value::list(vec![Value::map(m)])
        })
    }

    /// `levels` chains, each the one step of the next.
    fn chains(levels: usize) -> Value {
        (0..levels).fold(Value::Null, |v, _| {
            Value::Chain(Rc::new(Chain {
                name: "k".to_string(),
                steps: vec![ChainStep {
                    label: "c".to_string(),
                    value: v,
                    span: Span::default(),
                }],
            }))
        })
    }

    /// A function whose scope is `closure`, as the tree-walker makes one.
    fn function(closure: crate::interp::env::Env) -> Value {
        let nothing = FnCode::Block(Rc::new(Block {
            stmts: Vec::new(),
            span: Span::default(),
            pending: Pending::default(),
        }));
        Value::Func(Rc::new(Function::walked(
            None,
            &Rc::from([]),
            nothing,
            &closure,
        )))
    }

    /// `levels` functions, each held by a name in the scope of the next
    /// (what `pull wrap(f) { snuff pack() => f }` makes, called on its
    /// own result), every scope with `names` names more.
    fn closures(levels: usize, names: usize) -> Value {
        let root = Scope::root();
        (0..levels).fold(Value::Null, |v, _| {
            let scope = Scope::child(&root);
            scope.declare("f", v, false);
            for n in 0..names {
                scope.declare(&format!("n{n}"), Value::Int(n as i64), false);
            }
            function(scope)
        })
    }

    #[test]
    fn a_value_that_is_not_deep_never_looks_into_the_list() {
        on_a_small_stack(|| {
            // As deep as a drop goes without handing anything over, of
            // each kind, and a good many apart.
            drop(lists(DEPTH as usize, Value::Null));
            drop(maps(DEPTH as usize));
            drop(chains(DEPTH as usize));
            drop(closures(DEPTH as usize / 2, 0));
            for n in 0..1000 {
                drop(Value::list(vec![Value::Int(n), maps(3)]));
            }
            assert_eq!((handed(), looked()), (0, 0));
            assert_eq!(
                LATER.with(|l| l.borrow().capacity()),
                0,
                "the list was never made"
            );
            at_rest();
            // One level more hands over once, and the list is looked
            // into once, by the outermost drop.
            drop(lists(DEPTH as usize + 1, Value::Null));
            assert_eq!((handed(), looked()), (1, 1));
            assert_eq!(
                LATER.with(|l| l.borrow().capacity()),
                0,
                "its room is given back"
            );
            at_rest();
        });
    }

    /// A panic goes through a deep drop, and nobody drops what waits then, before the thread is
    /// gone. That was left to the list's destructor, which had nowhere to hand anything over to:
    /// so the stack ended, and with it the whole process.
    #[test]
    fn a_thread_that_a_panic_ends_leaves_what_waits_alone() {
        let thread = std::thread::Builder::new().stack_size(SMALL).spawn(|| {
            let _goes_with_the_panic = [lists(DEEP, Value::Null), maps(DEEP)];
            panic!("on purpose");
        });
        let ended = thread.expect("a thread").join();
        assert!(ended.is_err(), "it ends by the panic");
    }

    #[test]
    fn a_deep_list_is_dropped_on_a_small_stack() {
        on_a_small_stack(|| {
            let kept = Value::str("the innermost");
            drop(lists(DEEP, kept.clone()));
            let Value::Str(s) = &kept else { unreachable!() };
            assert_eq!(crate::value::Text::count(s), 1, "every level was dropped");
            // The list DEPTH levels inside the outermost hands its items
            // over, and then every DEPTH lists one does: an entry is
            // dropped under the loop's own level.
            let each = u64::from(DEPTH);
            assert_eq!(handed(), (DEEP as u64 - each - 1) / each + 1);
            assert_eq!(looked(), 1, "one loop, by the outermost drop");
            at_rest();
        });
    }

    #[test]
    fn a_deep_map_is_dropped_on_a_small_stack() {
        on_a_small_stack(|| {
            drop(maps(DEEP));
            assert!(handed() > 0);
            at_rest();
        });
    }

    #[test]
    fn a_deep_map_whose_entries_are_in_a_table_is_dropped_on_a_small_stack() {
        on_a_small_stack(|| {
            // A table is a kilobyte a level: fewer levels than the rows
            // above, and still ten times what the stack holds frames for.
            let kept = Value::str("the innermost");
            let Value::Str(s) = &kept else { unreachable!() };
            let mut inner = crate::shape::Entries::with_capacity(crate::shape::RECORD + 1);
            inner.insert("kept".into(), kept.clone());
            let deep = (0..DEEP / 8).fold(Value::record(inner), |v, _| {
                let Value::Map(m) = tables(1) else {
                    unreachable!()
                };
                m.borrow_mut().insert("a".into(), v);
                Value::Map(m)
            });
            assert_eq!(crate::value::Text::count(s), 2);
            drop(deep);
            assert_eq!(crate::value::Text::count(s), 1, "every level was dropped");
            assert!(handed() > 0);
            assert_eq!(looked(), 1, "one loop, by the outermost drop");
            at_rest();
            drop(tables(DEPTH as usize));
            assert_eq!(looked(), 1, "a table that is not deep hands nothing over");
            at_rest();
        });
    }

    #[test]
    fn a_list_in_a_map_in_a_list_is_dropped_on_a_small_stack() {
        on_a_small_stack(|| {
            drop(mixed(DEEP / 2));
            assert!(handed() > 0);
            at_rest();
        });
    }

    #[test]
    fn a_deep_chain_of_chains_is_dropped_on_a_small_stack() {
        on_a_small_stack(|| {
            drop(chains(DEEP));
            assert!(handed() > 0);
            at_rest();
        });
    }

    #[test]
    fn a_deep_chain_of_closures_is_dropped_on_a_small_stack() {
        on_a_small_stack(|| {
            drop(closures(DEEP, 0));
            assert!(handed() > 0);
            at_rest();
        });
    }

    #[test]
    fn scopes_too_large_for_the_pool_are_dropped_on_a_small_stack() {
        on_a_small_stack(|| {
            // Twenty names: past the pool's sixteen, and with an index.
            drop(closures(DEEP / 8, 20));
            assert!(handed() > 0);
            at_rest();
        });
    }

    #[test]
    fn scopes_inside_one_another_are_dropped_on_a_small_stack() {
        on_a_small_stack(|| {
            // No script nests scopes this deep (a scope is inside the
            // one its block or its function was written in); the drop
            // does not lean on that.
            let innermost = (0..DEEP).fold(Scope::root(), |outer, _| Scope::child(&outer));
            drop(innermost);
            assert!(handed() > 0);
            at_rest();
        });
    }

    #[test]
    fn a_wide_list_at_the_limit_waits_whole() {
        on_a_small_stack(|| {
            let wide = Value::list((0..10_000).map(|_| lists(2, Value::Null)).collect());
            drop(lists(DEPTH as usize, wide));
            assert_eq!(handed(), 1, "its storage, not an entry an item");
            at_rest();
        });
    }

    thread_local! {
        /// A value a thread keeps until it ends.
        static KEPT: RefCell<Option<Value>> = const { RefCell::new(None) };
    }

    #[test]
    fn a_value_alive_when_its_thread_ends_is_dropped() {
        // The thread never handed anything over: its list is made while
        // its thread-locals are being destroyed, and serves.
        on_a_small_stack(|| {
            KEPT.with(|k| *k.borrow_mut() = Some(lists(DEEP, Value::Null)));
        });
        // The thread's list is made after the value was kept, so it is
        // destroyed before it: the value's children are dropped where
        // they are. That is as deep as the value is, which is why this
        // one is 2,000 levels, with a stack that holds them.
        std::thread::Builder::new()
            .stack_size(64 << 20)
            .spawn(|| {
                KEPT.with(|k| *k.borrow_mut() = Some(lists(2_000, Value::Null)));
                drop(lists(DEPTH as usize + 1, Value::Null));
                assert_eq!(handed(), 1, "the list is made");
            })
            .expect("a thread")
            .join()
            .expect("the thread ends well");
    }

    /// A value whose drop fails, `levels` guarded drops deep. What it
    /// holds is dropped on the unwind's way out.
    struct Fails {
        levels: u32,
        _holds: Value,
    }

    impl Drop for Fails {
        fn drop(&mut self) {
            fail_under(self.levels);
        }
    }

    /// Fail with `levels` guarded drops running.
    fn fail_under(levels: u32) {
        if levels == 0 {
            panic!("a drop that fails");
        }
        let _level = Level::new();
        assert!(enter(), "a level");
        fail_under(levels - 1);
    }

    /// [`alive`] counts lists, maps, scopes, cells and closures, each from when it's made until
    /// its memory is given back. A level of a drop is none of them. If it counted, a chain of
    /// fifty lists would be a hundred while it goes, and a compiled program that lets go of one
    /// at another moment than its bytecode would look as if it held more ([`most_alive`]).
    #[test]
    fn a_deep_value_counts_for_no_more_while_it_goes() {
        on_a_small_stack(|| {
            for deep in [lists(50, Value::Null), maps(50)] {
                let there = alive();
                most_alive();
                drop(deep);
                assert_eq!(most_alive(), there, "the most while it went");
                assert_eq!(there - alive(), 50, "each of them went");
            }
        });
    }

    #[test]
    fn an_unwind_through_a_drop_leaves_the_level_and_the_next_deep_drop_works() {
        on_a_small_stack(|| {
            let kept = Value::str("the innermost");
            let Value::Str(s) = &kept else { unreachable!() };
            let fails = Fails {
                levels: 3,
                _holds: lists(DEEP, kept.clone()),
            };
            let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(fails)));
            assert!(caught.is_err(), "the drop unwound");
            assert_eq!(level(), 0, "the level is as it was");
            // What the deep value handed over while the unwind passed
            // was left alone, and waits.
            assert!(waiting());
            assert_eq!(crate::value::Text::count(s), 2);
            assert_eq!(looked(), 0);
            // The next outermost drop takes it along.
            drop(lists(DEEP, Value::Null));
            assert_eq!(
                crate::value::Text::count(s),
                1,
                "what waited was dropped too"
            );
            at_rest();
        });
    }

    #[test]
    fn an_unwind_out_of_the_loop_leaves_the_level_and_the_next_deep_drop_works() {
        on_a_small_stack(|| {
            let kept = Value::str("the innermost");
            let Value::Str(s) = &kept else { unreachable!() };
            // Under the value that fails, in the list: a deep one the
            // loop has not reached when it unwinds.
            later(Box::new(lists(DEEP, kept.clone())));
            later(Box::new(Fails {
                levels: 0,
                _holds: Value::Null,
            }));
            let shallow = lists(2, Value::Null);
            let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drop(shallow)));
            assert!(caught.is_err(), "the loop unwound");
            assert_eq!(level(), 0, "the level is as it was");
            assert!(waiting());
            assert_eq!(crate::value::Text::count(s), 2);
            drop(lists(DEEP, Value::Null));
            assert_eq!(
                crate::value::Text::count(s),
                1,
                "what waited was dropped too"
            );
            at_rest();
        });
    }
}
