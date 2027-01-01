// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Lists and maps that hold one another (cig-script#408, decision 0050).
//!
//! A tree whose nodes name their parent, a list that is walked both ways, a graph: each holds the
//! next, and one of them the first, so none of them ever loses its last holder. A look finds
//! those that nobody can ask for any more, and lets go of them.
//!
//! # Who is written down
//!
//! **A ring has a link that was made last.** If the block it leads from had been made with that
//! link in it, the link that leads to this block would be younger still. So the last one was put
//! into a list or a map that was there before: a field, an item, a `push`. Call that one the
//! receiver and what was put into it the given. At that moment the given led to the receiver. So
//! it held something itself, or it was the receiver. And somebody beside the variable had the
//! receiver.
//!
//! So whoever puts something into a list or a map that is there asks that ([`stored`]). The given
//! is walked for it, as far as it takes no time. If it may lead to the receiver, that one is written
//! down, once, and stays on the list until it goes. **Each ring of lists and maps has one on the
//! list.** Most programs never write one down: the rows that they put into a table have texts and
//! numbers in them, or a few lists of those.
//!
//! What was walked says so from then on ([`CLOSED`]), and whoever it leads to says that somebody
//! does ([`INSIDE`]). So nobody is walked again who is put into another table, or into the
//! same one at another place.
//!
//! # A look
//!
//! It counts, for everybody on the list, the holds that it comes across in what the others hold.
//! Whoever isn't on the list and holds something is gone into as soon as every hold on it was come
//! across, and not before. That finds every ring there is: if one of it weren't gone into, some
//! hold on it would come from another that wasn't, and so on, in a circle. And a circle has one
//! that is on the list.
//!
//! **Who has a hold left that wasn't come across is held from somewhere else,** by a variable, by
//! a value on its way, by a function that somebody has, by whatever the look doesn't know. It stays,
//! with all that it leads to. The rest is held by nothing but itself. So whatever the look can't
//! see makes it keep more, and never less.
//!
//! The numbers lie in the blocks, in the place that says who reads or changes one just now. Nobody
//! does while a look runs, and it runs from its first step to its last with nothing between.

use super::{empty_goes, give_back, At};
use crate::shape::{AMap, Key, NONE, RECORD};
use crate::value::{AList, Function, Value};
use crate::vm::{captured_nothing, captures_of, Capture};
use cig_native::block::{CLOSED, INSIDE, KIND_BITS, LEADS, LEAF, WRITTEN};
use cig_native::text::Text;
use cig_native::value::STR;
use std::cell::{Cell, RefCell};
use std::ptr::NonNull;
use std::rc::Rc;

/// A list's or a map's block, by whoever isn't a holder of it. The lowest bit of the address says
/// that it's a map's: no block lies at an odd one.
///
/// **It's there for as long as it's on the list, or somebody holds it.** One on the list whose last
/// holder went keeps its memory until the list comes by it ([`stays`]).
#[derive(Clone, Copy, PartialEq, Eq)]
struct Block(NonNull<u8>);

impl Block {
    #[inline(always)]
    fn of(v: &Value) -> Option<Block> {
        match v {
            Value::List(list) => Some(Block(list.at.0.cast())),
            Value::Map(map) => Some(Block::map(map.at)),
            _ => None,
        }
    }

    #[inline(always)]
    fn map(at: At<AMap>) -> Block {
        // SAFETY: the second byte of the block, which has many more. It lies at an even address.
        Block(unsafe { at.0.cast::<u8>().add(1) })
    }

    #[inline(always)]
    fn is_map(self) -> bool {
        self.0.as_ptr() as usize & 1 != 0
    }

    /// The block as a list's. Both kinds have their count, `busy`, `state` and `captured` at the
    /// same place, and that's all that is asked for by way of this.
    #[inline(always)]
    fn head(&self) -> At<AList> {
        // SAFETY: a map's is the block's second byte, and a list's its first.
        At(unsafe { self.0.sub(usize::from(self.is_map())) }.cast())
    }

    #[inline(always)]
    fn as_map(self) -> At<AMap> {
        At(self.head().0.cast())
    }

    /// The bits of its state. (Nobody has a list or a map open while a script's code runs, so none
    /// is open where something is stored, and none while a look runs.)
    #[inline(always)]
    fn state(self) -> u16 {
        // SAFETY: the block is there, and nobody changes what is in it just now.
        unsafe { self.head().state() }.get()
    }

    #[inline(always)]
    fn has_state(self, state: u16) {
        // SAFETY: as above.
        unsafe { self.head().state() }.set(state);
    }

    /// It says this of where it leads from here on: one of [`LEADS`], or nothing.
    #[inline(always)]
    fn has_word(self, word: u16) {
        self.has_state(self.state() & !LEADS | word);
    }

    /// Something that says that it leads nowhere may lead to it, and this one says so of itself, or
    /// it's written down, and then there's nothing to add. (So whoever is `INSIDE` leads nowhere,
    /// which machine code goes by.)
    #[inline(always)]
    fn is_inside(self) {
        let state = self.state();
        debug_assert!(is_written(state) || leads_nowhere(state));
        if !is_written(state) && state & INSIDE == 0 {
            self.has_state(state | INSIDE);
        }
    }

    /// How many hold it, functions with the others.
    #[inline(always)]
    fn holds(self) -> usize {
        let head = self.head();
        head.count().get() + head.functions()
    }

    #[inline(always)]
    fn busy(self) -> i32 {
        self.head().busy().get()
    }

    #[inline(always)]
    fn has_busy(self, busy: i32) {
        self.head().busy().set(busy);
    }

    /// How many values lie in its row.
    #[inline(always)]
    fn in_row(self) -> usize {
        // SAFETY: the block is there, and nobody changes this number just now.
        unsafe {
            match self.is_map() {
                true => (*self.as_map().part()).row.many(),
                false => (*self.head().part()).row.many(),
            }
        }
    }

    /// How many values it has. (Of a map with a table, more than a row has at the least, however few
    /// are left in there: nobody walks through one for a store.)
    #[inline(always)]
    fn many(self) -> usize {
        match self.in_row() {
            0 if self.is_map() => match self.table().0.len() {
                0 => 0,
                many => many.max(RECORD + 1),
            },
            many => many,
        }
    }

    /// How much memory it has, about. (The room that it has for more isn't counted, nor what the
    /// allocator adds. So its head is taken to be twice as large as it is.)
    #[inline(always)]
    fn weighs(self) -> usize {
        const HEAD: usize = 96;
        match self.in_row() {
            0 if self.is_map() => HEAD + self.table().1,
            many => HEAD + many * size_of::<Value>(),
        }
    }

    /// What lies in the table of a map that has one, for more keys than a row has ([`RECORD`]), and
    /// how much memory that takes. Nothing lies in the row of such a map. (Seldom asked, and apart.)
    #[inline(never)]
    fn table<'v>(self) -> (&'v [(Option<Key>, Value)], usize) {
        // SAFETY: as for [`Block::values`]: whoever asks for a map's table reads what its row has, or
        // would if there were anything in it.
        unsafe { (*self.as_map().part()).beside.lies_in_its_table() }
    }

    /// How much memory the texts in it have that nobody else has a hold of. (Of a long one the last
    /// few are asked, and the others taken to be like those.)
    #[inline(never)]
    fn texts(self) -> usize {
        self.like_its_last(text_in)
    }

    /// How much memory it has with all that only it has, about: a few of its values are looked at, and
    /// the others taken to be like those.
    fn weighs_about(self) -> u64 {
        self.weighs_behind(self, 0)
    }

    /// [`Block::weighs_about`], for one that `from` has, `deep` in the first. The further in they lie
    /// the fewer are looked at.
    fn weighs_behind(self, from: Block, deep: usize) -> u64 {
        const FEW: [usize; 6] = [2, 2, 1, 1, 1, 1];
        let few = FEW.get(deep).copied().unwrap_or(0);
        let (mut held, mut looked, mut inside) = (0, 0, 0);
        let texts = self.like_its_last(|v| {
            // (Whatever leads right back has been weighed.)
            let one = Block::of(v).filter(|one| *one != self && *one != from);
            if let Some(one) = one.filter(|one| one.holds() <= 2) {
                held += 1;
                if looked < few {
                    looked += 1;
                    inside += one.weighs_behind(self, deep + 1);
                }
            }
            text_in(v)
        });
        let like_it = self.many().max(LAST) as u64 / LAST as u64;
        let inside = (inside / looked.max(1) as u64 * held).saturating_mul(like_it);
        inside.saturating_add((self.weighs() + texts) as u64)
    }

    /// What `each` says of its last values, together, as if all of them were like those.
    #[inline(always)]
    fn like_its_last(self, each: impl FnMut(&Value) -> usize) -> usize {
        if self.state() & KIND_BITS != 0 {
            // Numbers, and no values.
            return 0;
        }
        // SAFETY: a value has it, which is somebody's, and nobody changes it.
        let all = unsafe { self.all() };
        let (row, table) = (last(all.row), last(all.table));
        let values = row.iter().chain(table.iter().map(|(_, v)| v));
        let some: usize = values.map(each).sum();
        match all.row.len().max(all.table.len()) {
            0..=LAST => some,
            many => (some / LAST).saturating_mul(many),
        }
    }

    /// All its values, wherever they lie.
    ///
    /// # Safety
    ///
    /// As for [`Block::values`].
    #[inline(always)]
    unsafe fn all<'v>(self) -> All<'v> {
        // SAFETY: it's as whoever calls this says.
        let row = unsafe { self.values() };
        let table = match row.is_empty() && self.is_map() {
            true => self.table().0,
            false => &[],
        };
        All { row, table }
    }

    /// The values in its row: all it has, but for a map with a table ([`Block::all`]).
    ///
    /// # Safety
    ///
    /// It has a holder, nobody changes it just now, and nobody does while the values are read.
    #[inline(always)]
    unsafe fn values<'v>(self) -> &'v [Value] {
        // SAFETY: it's as whoever calls this says.
        unsafe {
            match self.is_map() {
                true => &(*self.as_map().part()).row,
                false => &(*self.head().part()).row,
            }
        }
    }

    /// A map's shape, or [`NONE`] if it has none, as a list.
    #[inline(always)]
    fn shape(self) -> u32 {
        match self.is_map() {
            // SAFETY: the block is there, and nobody changes this number just now.
            true => unsafe { (*self.as_map().part()).beside.word().shape() },
            false => NONE,
        }
    }

    /// Whether it's an object that has just got `held`, an empty list. That will get more, and each
    /// time it would have to be asked who counts on it, if this one said that it leads nowhere.
    #[inline(always)]
    fn may_ask_for(self, held: Block) -> bool {
        self.is_map() && !held.is_map() && held.many() == 0
    }

    /// The head and the first values will be asked for.
    #[inline(always)]
    fn comes_soon(self) {
        #[cfg(target_arch = "x86_64")]
        // SAFETY: it reads nothing that a program could see, wherever the address leads.
        unsafe {
            use std::arch::x86_64::{_mm_prefetch, _MM_HINT_T0};
            let at = self.head().0.as_ptr().cast::<i8>();
            _mm_prefetch(at, _MM_HINT_T0);
            _mm_prefetch(at.wrapping_add(64), _MM_HINT_T0);
        }
    }

    /// Whether its last holder went. Its memory is given back then.
    ///
    /// (Whoever asks is the list, and forgets it if so.)
    #[inline(always)]
    fn is_a_shell_and_goes(self) -> bool {
        if self.head().count().get() > 0 {
            return false;
        }
        // SAFETY: nobody holds it, what was in it is gone, and it leaves the list now.
        unsafe {
            match self.is_map() {
                true => give_back(self.as_map()),
                false => give_back(self.head()),
            }
        }
        true
    }
}

/// The values of a list or a map. They lie in its row, or in its table.
struct All<'v> {
    row: &'v [Value],
    table: &'v [(Option<Key>, Value)],
}

/// So many of the values of one are looked at for all of them, where it has more.
const LAST: usize = 8;

fn last<T>(all: &[T]) -> &[T] {
    &all[all.len().saturating_sub(LAST)..]
}

/// How long the text `v` is, if it's one and next to nobody else has it. (A register may, which a
/// call left behind.)
#[inline(always)]
fn text_in(v: &Value) -> usize {
    match v {
        Value::Str(text) if Text::count(text) <= 2 => text.len(),
        _ => 0,
    }
}

// ----- who is written down --------------------------------------------------------------

/// `given` was put into `receiver`, which was there before, or it will be in a moment and nothing
/// runs until then: whoever does that says it here. If it may close a ring, one of the two is
/// written down.
///
/// `receiver` is one of a frame's registers. So if it has one holder, nobody else has it. What the
/// `others` have is asked for only where the two blocks don't answer.
#[inline(always)]
pub(crate) fn stored<'v>(
    receiver: &Value,
    given: &Value,
    others: impl FnOnce() -> Option<&'v [Value]>,
) {
    if may_hold(given) && !Given::of(given).is_nothing(receiver) {
        stored_a_holder(receiver, Block::of(given), true, others().unwrap_or(&[]));
    }
}

/// [`stored`] for machine code, whose registers can have something without being a holder of it:
/// it says whether this one is. It has asked what the two blocks say by itself, so mostly neither
/// says anything.
///
/// If something is `on_the_way`, that lies in two places, and there's one holder for both. A look could
/// let go of one of the two and of the holder with it, and the other place would have the value with
/// none. So a look that's due waits, for the next store or for the clock ([`by_the_clock`]).
pub(crate) fn stored_by_code(
    receiver: &Value,
    given: &Value,
    by_its_holder: bool,
    on_the_way: bool,
) {
    if on_the_way {
        with_rings((), |rings| rings.on_the_way = true);
    }
    was_stored(receiver, given, by_its_holder);
    if on_the_way {
        with_rings((), |rings| rings.on_the_way = false);
    }
}

#[inline(always)]
fn was_stored(receiver: &Value, given: &Value, by_its_holder: bool) {
    match (Block::of(receiver), Block::of(given)) {
        (Some(to), Some(from)) if to.state() & LEADS == 0 => {
            if !by_its_holder || to.holds() > 1 || from == to {
                asks(to, from);
                looks_if_always();
            }
        }
        (_, from) if may_hold(given) => stored_a_holder(receiver, from, by_its_holder, &[]),
        _ => {}
    }
}

/// [`stored`] for what the runtime puts anywhere for machine code. (Nobody asked, and whoever has the
/// receiver isn't known.)
#[inline(always)]
pub(crate) fn stored_for_code(receiver: &Value, given: &Value) {
    if may_hold(given) {
        Given::of(given).is_in(receiver, false);
    }
}

/// What goes into a list or a map that is there, for whoever has given it away when it's in there.
#[derive(Clone, Copy)]
pub(crate) struct Given(Option<Block>, bool);

impl Given {
    #[inline(always)]
    pub(crate) fn of(given: &Value) -> Given {
        match may_hold(given) {
            true => Given(Block::of(given), true),
            false => Given(None, false),
        }
    }

    /// It's in `receiver` now.
    #[inline(always)]
    pub(crate) fn is_in(self, receiver: &Value, by_its_holder: bool) {
        if self.1 && !self.is_nothing(receiver) {
            stored_a_holder(receiver, self.0, by_its_holder, &[]);
        }
    }

    /// Whether nothing comes of it, by what the two blocks say at once. So it is mostly. (And a ring
    /// that goes through a function is known from the function.)
    #[inline(always)]
    fn is_nothing(self, receiver: &Value) -> bool {
        let Some(to) = Block::of(receiver) else {
            return false;
        };
        let is_known = |from: Block| from.state() & LEADS != 0;
        let state = to.state();
        if !self.0.is_none_or(is_known) {
            return false;
        }
        if !leads_nowhere(state) {
            return true;
        }
        let counts = state & INSIDE != 0 || self.0 == Some(to);
        if !counts {
            // Nobody counts on what it says.
            to.has_state(state & !SAYS);
        }
        !counts
    }
}

/// What a literal can say of where it leads when it's made, a map's if it `is_map`. It begins as a
/// leaf, and this is how it goes on with a `part` that can hold others: it leads nowhere if that one
/// says so of itself, which hears that something counts on it now. (An object's empty list will get
/// more: [`Block::may_ask_for`].)
#[inline(always)]
pub(crate) fn with_part(says: u16, part: &Value, is_map: bool) -> u16 {
    let Some(part) = Block::of(part).filter(|_| says != 0) else {
        return 0;
    };
    let will_get_more = is_map && !part.is_map() && part.many() == 0;
    if part.state() < LEAF || will_get_more {
        return 0;
    }
    part.is_inside();
    CLOSED
}

/// `made` is a literal's list or map, a moment old, and `says` this of where it leads, until it gets
/// something that changes that ([`gets_a_holder`], [`stored`]).
#[inline(always)]
pub(crate) fn is_made(made: Value, says: u16) -> Value {
    if let Some(block) = Block::of(&made).filter(|_| says != 0) {
        block.has_word(says);
    }
    made
}

/// `given`, which can hold others, goes into `made`, a literal's that isn't through yet. Nobody else
/// has that one, so no ring comes of it. It leads nowhere if the given doesn't, and says so then.
#[inline(never)]
pub(crate) fn gets_a_holder(made: &Value, given: &Value) {
    let Some(to) = Block::of(made) else {
        return;
    };
    let state = to.state();
    if !leads_nowhere(state) {
        return;
    }
    if !leads_on(given) {
        return to.has_word(CLOSED);
    }
    let from = Block::of(given).filter(|from| leads_nowhere(from.state()));
    match from.filter(|from| !to.may_ask_for(*from)) {
        Some(from) => {
            from.is_inside();
            to.has_word(CLOSED);
        }
        None => to.has_state(state & !SAYS),
    }
}

/// All that a block says of where it leads, and of what leads to it.
const SAYS: u16 = LEADS | INSIDE;

/// Whether one with this `state` is on the list.
#[inline(always)]
pub(super) fn is_written(state: u16) -> bool {
    state & LEADS == WRITTEN
}

/// Whether one with this `state` says that it leads nowhere. If it doesn't nothing closed leads to it
/// either ([`INSIDE`]), since that leads to nobody else.
#[inline(always)]
fn leads_nowhere(state: u16) -> bool {
    matches!(state & LEADS, LEAF | CLOSED)
}

/// Whether it's of a kind that can hold others.
#[inline(always)]
pub(crate) fn may_hold(v: &Value) -> bool {
    v.tag() > STR
}

/// Whether something could be reached by way of `v`, a value that can hold others. Not so by a
/// function that captured nothing: that's all a class's functions mostly are. (Seldom asked, and
/// apart, so that what the others take is a few steps.)
#[inline(never)]
fn leads_on(v: &Value) -> bool {
    match v {
        Value::Func(f) => !captured_nothing(f),
        Value::Builtin(_) => false,
        _ => true,
    }
}

#[inline(never)]
fn stored_a_holder(receiver: &Value, given: Option<Block>, by_its_holder: bool, others: &[Value]) {
    let Some(to) = Block::of(receiver) else {
        return;
    };
    // Nothing leads to one that nobody else has, whatever was so before. (But a list that will be in
    // itself in a moment has no other holder yet.)
    let state = to.state();
    if by_its_holder && to.holds() == 1 && given != Some(to) {
        if !is_written(state) {
            to.has_state(state & !SAYS);
        }
        return;
    }
    may_close_a_ring(to, given, by_its_holder, others);
    looks_if_always();
}

/// A look at each store, for who wants to see that nothing goes that somebody reads still.
#[inline(always)]
fn looks_if_always() {
    #[cfg(any(test, feature = "bench-stats"))]
    if crate::holds::looks_always() && !with_rings(false, |rings| rings.on_the_way) {
        look_at_all();
    }
}

/// `given` lies in `to` now, or a function does. If that may have closed a ring, one that is on it
/// is written down. And what `to` says of where it leads is so from here on, or it says nothing any
/// more.
#[inline(always)]
fn may_close_a_ring(to: Block, given: Option<Block>, by_its_holder: bool, others: &[Value]) {
    let state = to.state();
    if is_written(state) {
        return;
    }
    // Whether somebody may count on it that this one leads nowhere. If nobody does it needn't say
    // so, and the next that is put into it is told by its state.
    let counts = leads_nowhere(state) && state & INSIDE != 0;
    if !counts {
        to.has_state(state & !SAYS);
    }
    let Some(from) = given else {
        // (A ring that goes through a function is known from the function.)
        if counts {
            is_written_down(to);
        }
        return;
    };
    if !counts {
        if !by_its_holder || !is_being_made(to, from, others) {
            asks(to, from);
        }
        return;
    }
    let way = match from == to {
        true => Way::Back,
        false if from.state() >= WRITTEN => Way::Nowhere,
        false => way_from(from, to, WRITTEN),
    };
    match way {
        Way::Right | Way::Back | Way::Unsaid => is_written_down(to),
        Way::TooFar if to.many() > FEW => is_written_down(to),
        // Whoever gets something again and again is written down for that, and never asks again.
        _ if is_asked_often() => is_written_down(to),
        way => {
            // Each ring that comes of it goes through the given one, and that one may be given to
            // a thousand others.
            if way == Way::TooFar {
                is_written_down(from);
            }
            from.is_inside();
            if !is_written(to.state()) {
                to.has_word(CLOSED);
            }
        }
    }
}

/// `from` lies in `to` now, which says nothing of where it leads. If that may have closed a ring, one
/// of the two is written down.
#[inline(never)]
fn asks(to: Block, from: Block) {
    let way = match from == to {
        true => Way::Back,
        false if from.state() >= LEAF => return,
        false => way_from(from, to, LEAF),
    };
    let is_to = match way {
        Way::Back => true,
        // The next one that's put behind this one finds it on the list.
        Way::Right => to.many() > FEW,
        Way::TooFar => to.many() > FEW || is_asked_often(),
        Way::Walked | Way::Unsaid | Way::Nowhere => match is_asked_often() {
            true => true,
            false => return,
        },
    };
    is_written_down(if is_to { to } else { from });
}

/// Whether all that holds `to`, beside the register that says so, is a map that nobody has but one of
/// these registers: `node.kids.push(made(n))`, where `node` is being put together in a variable.
/// Nothing leads to either then, unless it's the map itself that was `given`.
fn is_being_made(to: Block, given: Block, others: &[Value]) -> bool {
    /// More fields than that aren't gone through.
    const FIELDS: usize = 16;
    let has_it = |v: &Value| {
        let by = Block::of(v).filter(|by| by.is_map() && *by != given && by.holds() == 1);
        let Some(by) = by.filter(|by| by.many() <= FIELDS) else {
            return false;
        };
        // SAFETY: a register has it, and nobody changes it.
        let each = unsafe { by.values() };
        each.iter().any(|v| Block::of(v) == Some(to))
    };
    to.holds() == 2 && others.iter().any(has_it)
}

/// An object has a few things that it leads to, and a table many. So of two that a ring goes through
/// the table is written down, once for all that it gets. Beside an object it's the given one: that's
/// the receiver of the next store as often as not, as in a list that is made longer at its end.
const FEW: usize = 8;

fn is_written_down(block: Block) {
    #[cfg(test)]
    WRITTEN_SO_FAR.set(WRITTEN_SO_FAR.get() + 1);
    block.has_state(block.state() & !SAYS | WRITTEN);
    if with_rings(false, |rings| rings.takes_in(block)) {
        with_rings(Gone::default(), |rings| rings.look(Some(block))).goes();
    }
}

#[cfg(test)]
thread_local! {
    /// How many were written down on this thread, and how many times all were looked at.
    static WRITTEN_SO_FAR: Cell<u64> = const { Cell::new(0) };
    static LOOKS_AT_ALL: Cell<u32> = const { Cell::new(0) };
}

/// How many are written down while `run` does, on this thread. Nothing was asked for stores before.
#[cfg(test)]
pub(crate) fn written_by(run: impl FnOnce()) -> u64 {
    ASKED.set(0);
    LAST_WAYS.with(|all| all.iter().for_each(|last| last.set(0)));
    let before = WRITTEN_SO_FAR.get();
    run();
    WRITTEN_SO_FAR.get() - before
}

/// After so many values that were gone through for stores, or as much work, the receiver of the last
/// one is written down for it: mostly it's the one that they were gone through for.
const OFTEN: u32 = 256;

/// Whether that's so now. (Asking takes as much as some values do.)
fn is_asked_often() -> bool {
    let often = ASKED.try_with(|asked| {
        let all = asked.get().saturating_add(8);
        let is_often = all >= OFTEN;
        asked.set(if is_often { 0 } else { all });
        is_often
    });
    often.unwrap_or(false)
}

/// Where something leads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    /// To nobody. It said so, or it's written down.
    Nowhere,
    /// To nobody, and it says so from here on.
    Walked,
    /// To nobody, just now. It doesn't say so.
    Unsaid,
    /// To the one that was asked for, which lies right in it.
    Right,
    /// To the one that was asked for, or to a function that captured something.
    Back,
    /// There's more to it than a few values.
    TooFar,
}

/// So many of a shape aren't walked after one that somebody was written down for.
const UNWALKED: u32 = 7;

/// The ways at the end of which somebody is written down, whoever that is.
const TO_WRITE: [Way; 4] = [Way::TooFar, Way::Back, Way::Right, Way::Right];

/// So many shapes are remembered, or fewer: each has its place by its number.
const SHAPES: usize = 16;

thread_local! {
    /// What the last walk of an object said, by the object's shape: that, which of [`TO_WRITE`], and
    /// how many are still to go by it.
    static LAST_WAYS: [Cell<u32>; SHAPES] = const { [const { Cell::new(0) }; SHAPES] };
}

/// Where the last one of this shape led that was walked, if somebody was written down for that, and
/// not many have gone by it. ([`NONE`] is no shape, and nobody is remembered for that.)
#[inline(always)]
fn as_the_last_one(shape: u32) -> Option<Way> {
    #[inline(always)]
    fn takes(last: &Cell<u32>, shape: u32) -> Option<Way> {
        let says = last.get();
        if says >> 5 != shape || says % 8 == 0 {
            return None;
        }
        last.set(says - 1);
        Some(TO_WRITE[(says / 8 % 4) as usize])
    }
    LAST_WAYS.with(|all| takes(&all[shape as usize % SHAPES], shape))
}

/// One of this shape was walked, and this is where it led.
#[inline(always)]
fn walked(shape: u32, way: Way) {
    let says = match TO_WRITE.iter().position(|to_write| *to_write == way) {
        Some(way) if shape != NONE => shape << 5 | (way as u32) << 3 | UNWALKED,
        _ => 0,
    };
    LAST_WAYS.with(|all| all[shape as usize % SHAPES].set(says));
}

/// Whether `from` leads to `to`, or to a function that captured something, which may lead anywhere.
///
/// **Objects of one shape mostly lead as far as each other.** So if one was too large to be walked, or
/// led back, the next few of its shape are taken to be so as well. No ring is missed for that: whoever
/// is written down in vain is looked at later, and stays.
///
/// If it leads to nothing but a few lists and maps, all of them say so from then on, and that
/// something leads to them. So nobody walks there again, unless `to` is `inside` of one that says
/// so: it could be this one. But an object with an empty list in it doesn't say it
/// ([`Block::may_ask_for`]).
///
/// **Who is written down ends a way:** each ring that comes by there has one on the list. So a
/// thousand things that name what they're a part of write nobody down, once that is.
///
/// Whoever is asked was put somewhere a moment ago, and most often made just before that. So this
/// reads what lies in the cache, and a look at all rows of a table later on wouldn't.
///
/// Whoever says as much as `known` isn't gone into: that it leads nowhere, or that it's on the list if
/// somebody counts on what the receiver says. (`from` is another one, and says less.)
#[inline(always)]
fn way_from(from: Block, to: Block, known: u16) -> Way {
    const _: () = assert!(LEAF < CLOSED && CLOSED < WRITTEN && WRITTEN == LEADS);
    if let Some(way) = as_the_last_one(if knobs().walks { NONE } else { from.shape() }) {
        return way;
    }
    let way = walk(from, to, known);
    walked(from.shape(), way);
    way
}

/// [`way_from`], where it takes a walk.
#[inline(never)]
fn walk(from: Block, to: Block, known: u16) -> Way {
    /// How many values are looked at, in `from` and in one other list or map. What closes a ring
    /// mostly names the receiver itself, or something that has it. What doesn't is mostly part of a
    /// large structure. A longer walk ends with no answer either, and to write somebody down once
    /// takes no more than going into two or three.
    const VALUES: usize = 24;
    let (mut left, mut says, mut is_all) = (VALUES, true, true);
    let is_long = to.many() > FEW;
    let (mut block, mut is_first, mut other) = (from, true, None);
    let way = 'walk: loop {
        let many = block.many();
        // (A list of numbers alone has no values to look at, however many it has.)
        if !says_leaf(block.state()) {
            if many > left {
                break Way::TooFar;
            }
            left -= many;
            let is_map = block.is_map();
            // Nothing lies in it that can hold others; and nothing that isn't known to lead nowhere.
            let (mut is_leaf, mut is_closed) = (true, true);
            // SAFETY: a value has it, which is somebody's, and nobody changes it.
            for v in unsafe { block.values() } {
                if !may_hold(v) {
                    continue;
                }
                is_leaf = false;
                let held = match v {
                    Value::Map(map) => Block::map(map.at),
                    Value::List(list) => Block(list.at.0.cast()),
                    v if leads_on(v) => break 'walk Way::Back,
                    _ => continue,
                };
                let state = held.state();
                // The receiver is none of these. It says nothing any more, or somebody counts on it
                // and only those on the list are known.
                let is_known = state >= known;
                if !is_known && held == to {
                    break 'walk if is_first { Way::Right } else { Way::Back };
                }
                let is_empty = held.many() == 0;
                // An object's empty list will get more ([`Block::may_ask_for`]).
                if is_empty && is_map && !held.is_map() {
                    (says, is_closed) = (false, false);
                }
                if is_known || is_empty {
                    let word = if is_known {
                        state
                    } else {
                        state & !LEADS | LEAF
                    };
                    let is_inside = (says || is_closed) && word < WRITTEN;
                    let now = if is_inside { word | INSIDE } else { word };
                    if now != state {
                        held.has_state(now);
                    }
                    continue;
                }
                is_closed = false;
                // One of these is gone into. (It may have the receiver, whatever the others are.)
                if is_first && other.is_none() {
                    other = Some(held);
                } else if other != Some(held) {
                    if is_long {
                        // It's written down, whatever else there is.
                        break 'walk Way::TooFar;
                    }
                    is_all = false;
                }
            }
            // The map that a class is says so from the first of its objects on, wherever else that
            // leads.
            match (is_leaf, is_closed) {
                (true, _) => block.has_word(LEAF),
                (_, true) => block.has_word(CLOSED),
                _ => {}
            }
        }
        match other {
            Some(next) if is_first => (block, is_first) = (next, false),
            _ if !is_all => break Way::TooFar,
            _ if says => break Way::Walked,
            _ => break Way::Unsaid,
        }
    };
    let work = VALUES - left;
    let _ = ASKED.try_with(|asked| asked.set(asked.get().saturating_add(work as u32)));
    if way == Way::Walked {
        let says = |block: Block, inside: u16| {
            let state = block.state();
            let word = if state < LEAF { CLOSED } else { 0 };
            block.has_state(state | word | inside);
        };
        says(from, 0);
        if let Some(other) = other {
            says(other, INSIDE);
        }
    }
    way
}

/// The only holder of what has this `state` is about to put anything there, and doesn't say so
/// ([`stored`]). So where it leads has to be found out anew. (Nobody else has it, so nothing leads
/// to it.)
#[inline(always)]
pub(super) fn may_change(state: &Cell<u16>) {
    if !is_written(state.get()) {
        state.set(state.get() & !SAYS);
    }
}

// ----- the list -------------------------------------------------------------------------

/// The young are looked at when so many have come since the last look, or fewer that have much
/// ([`knobs().much`]).

/// One of them is weighed for so many that come, or for fewer where those before had much
/// ([`Rings::peeks`]). (Things that take turns do it by twos, by nines and so on, and not by so many.)
const BETWEEN: usize = 31;

/// How many have to go for a look to have found something: one of so many that it went into.
const ONE_OF: usize = 16;

/// After looks at the young that found nothing, one after the other, so many times as many go on
/// without one: 1, 3, 7 and so on, up to this power of two.
const DOUBLED: u32 = 6;

/// The young are looked at as well when those that came since the last look have so much memory, or
/// so much was taken for long lists, however few of them there are: one ring can have a list of a
/// million numbers in it. And all are when twice as much came as the last look at all of them left,
/// or as this.
struct Knobs {
    never: bool,
    keep: bool,
    much: usize,
    young: usize,
    walks: bool,
    search: bool,
    says: bool,
}
fn rss() -> usize {
    let all = std::fs::read_to_string("/proc/self/statm").unwrap_or_default();
    all.split(' ').nth(1).and_then(|n| n.parse::<usize>().ok()).unwrap_or(0) / 256
}
fn knobs() -> &'static Knobs {
    static ARE: std::sync::OnceLock<Knobs> = std::sync::OnceLock::new();
    ARE.get_or_init(|| {
        let n = |name: &str, or: usize| std::env::var(name).ok().and_then(|n| n.parse().ok()).unwrap_or(or);
        Knobs {
            never: std::env::var_os("RINGS_NEVER").is_some(),
            keep: std::env::var_os("RINGS_KEEP").is_some(),
            much: n("RINGS_MUCH", 32) << 20,
            young: n("RINGS_YOUNG", 4000),
            walks: n("RINGS_WALKS", 0) == 1,
            search: n("RINGS_SEARCH", 1) == 1,
            says: std::env::var_os("RINGS_SAY").is_some(),
        }
    })
}

/// So many steps of a run pay for one value that a look by the clock goes through. That's some
/// twenty times what it takes.
const STEPS_A_VALUE: u64 = 400;

/// After so many steps the clock asks first, and again while others are written down.
pub(crate) const A_WHILE: u64 = 1 << 20;

/// How many values are gone through that somebody has, for `many` on the list. What has more is a
/// large structure, or a table of something else.
const fn most_for(many: usize) -> usize {
    const EACH: usize = 16;
    EACH * (many + 64)
}

/// Those that were written down.
struct Rings {
    /// Since the last look, and in front of those the ones that have outlived one. Who outlives a
    /// second is old.
    young: Vec<Block>,
    seen: usize,
    /// How many places among the young are nobody's any more ([`nobody`]).
    empty: usize,
    /// Where the next one that dies is looked for: behind the last that was struck out, at the last
    /// that was passed by, and where those begin that came since the last one died.
    near: usize,
    passed: usize,
    begins: usize,
    /// Whether one died since the last one came.
    dying: bool,
    old: Vec<Block>,
    /// How many of `old` have no holder any more, or a few more than that.
    shells: usize,
    /// How many the last look at all of them left on the list, and how much memory those have, with
    /// all that only they have.
    left: Weighed,
    /// The same of those that came since, by the looks at the young.
    came: Weighed,
    /// Those that have come since the last look and were weighed, by one in [`BETWEEN`] of them, and
    /// how many there are when the next one is.
    peeked: Weighed,
    peek_at: usize,
    /// How many were written down in all, and how many it were when the clock asked last.
    all: u64,
    at_the_clock: u64,
    /// When so much memory was taken for long lists ([`TAKEN`]) the young are looked at.
    heavy_at: usize,
    /// How many times the young go on without a look now, and how many looks at them found
    /// nothing one after the other.
    skips: u32,
    in_vain: u32,
    /// Machine code has a value on its way ([`stored_by_code`]), so nobody looks. And a look was due
    /// then.
    on_the_way: bool,
    waits: bool,
    /// The room of a look, for the next.
    room: Room,
}

/// So many of the list, and how much memory they have, with all that only they have.
#[derive(Clone, Copy, Default)]
struct Weighed {
    many: usize,
    bytes: u64,
}

thread_local! {
    static RINGS: RefCell<Rings> = const { RefCell::new(Rings::new()) };
    /// How much memory lists and maps took so far for values that don't lie in their own block.
    static TAKEN: Cell<usize> = const { Cell::new(0) };
    /// How much work was done for stores since somebody was written down for it.
    static ASKED: Cell<u32> = const { Cell::new(0) };
}

fn with_rings<T>(or: T, f: impl FnOnce(&mut Rings) -> T) -> T {
    // At a thread's end the list is gone, and nothing is looked at any more.
    let done = RINGS.try_with(|rings| rings.try_borrow_mut().ok().map(|mut rings| f(&mut rings)));
    done.ok().flatten().unwrap_or(or)
}

/// A list or a map takes so much memory for its values, elsewhere than in its own block. (What
/// takes little of it isn't counted. Of those a ring has a few, or it has many blocks as well.)
#[inline(always)]
pub(super) fn takes_memory(bytes: usize) {
    if bytes >= 4096 {
        let _ = TAKEN.try_with(|taken| taken.set(taken.get().wrapping_add(bytes)));
    }
}

fn taken() -> usize {
    TAKEN.try_with(Cell::get).unwrap_or(0)
}

/// What stands on the list where somebody was struck out. It's no block of anybody's.
#[inline(always)]
fn nobody() -> Block {
    static NOBODY: u64 = 0;
    Block(NonNull::from(&NOBODY).cast())
}

/// The last holder of the block at `at` went, which is written down, and what was in it is gone.
/// Whether its memory stays, because the list still leads there.
///
/// Most that go soon are struck out ([`Rings::strikes_out`]).
#[cold]
#[inline(never)]
pub(super) fn stays(at: At<AList>) -> bool {
    let done = RINGS.try_with(|rings| {
        // (Nothing goes while a look runs, so the list is free. If it weren't, it would still lead
        // here.)
        let Ok(mut rings) = rings.try_borrow_mut() else {
            debug_assert!(false, "something goes in the middle of a look");
            return true;
        };
        let stays = !(knobs().search && rings.strikes_out(at));
        rings.shells += usize::from(stays);
        stays
    });
    // With the list at a thread's end this is gone from every block that was on it.
    done.unwrap_or(false)
}

impl Rings {
    const fn new() -> Rings {
        const NONE: Weighed = Weighed { many: 0, bytes: 0 };
        Rings {
            young: Vec::new(),
            seen: 0,
            empty: 0,
            near: 0,
            passed: 0,
            begins: 0,
            dying: false,
            old: Vec::new(),
            shells: 0,
            left: NONE,
            came: NONE,
            peeked: NONE,
            peek_at: 2,
            all: 0,
            at_the_clock: 0,
            heavy_at: 0,
            skips: 0,
            in_vain: 0,
            on_the_way: false,
            waits: false,
            room: Room::new(),
        }
    }

    /// Takes the block at `at` off the list, if it lies where it's most likely to be. Whether it did.
    ///
    /// **What is let go of as one goes in the order in which it was written down,** as a document that
    /// was read, or in the opposite one. So it's the first that came since anybody died, the one behind
    /// the last that went, or one of the last of all. Or it's one that was passed by on the way, since
    /// what is in it was to go first.
    fn strikes_out(&mut self, at: At<AList>) -> bool {
        if !self.dying {
            (self.dying, self.near) = (true, self.begins);
        }
        let near = self.near;
        let is_it = |n: usize| {
            self.young
                .get(n)
                .is_some_and(|block| block.head().0 == at.0)
        };
        let n = match is_it(near) {
            true => near,
            false => {
                let end = |n: usize| self.young.len().wrapping_sub(n);
                let others = [near + 1, near + 2, self.passed, end(1), end(2), end(3)];
                let Some(n) = others.into_iter().find(|n| is_it(*n)) else {
                    return false;
                };
                n
            }
        };
        if (near..near + 3).contains(&n) {
            if n > near {
                self.passed = n - 1;
            }
            self.near = n + 1;
        }
        self.young[n] = nobody();
        self.empty += 1;
        if n + 1 == self.young.len() {
            self.ends();
        }
        true
    }

    /// The list goes as far as anybody is there.
    fn ends(&mut self) {
        while self.young.last() == Some(&nobody()) {
            self.young.pop();
            self.empty -= 1;
        }
        self.near = self.young.len().min(self.near);
        self.seen = self.young.len().min(self.seen);
        self.are_fewer();
    }

    fn none_is_weighed(&mut self) {
        (self.peeked, self.peek_at) = (Weighed::default(), 2);
    }

    /// Some of the young went. The next one is weighed when so many have come from here on.
    #[inline(always)]
    fn are_fewer(&mut self) {
        let new = self.young.len() - self.seen;
        self.peek_at = self.peek_at.min(new + BETWEEN);
    }

    /// The young move up to where nobody is.
    fn closes_up(&mut self) {
        if self.empty > 0 {
            let (mut n, mut seen) = (0, 0);
            self.young.retain(|block| {
                let is_there = *block != nobody();
                seen += usize::from(is_there && n < self.seen);
                n += 1;
                is_there
            });
            (self.seen, self.empty) = (seen, 0);
            self.are_fewer();
        }
        // (Who is in the middle of dying now leaves a few shells more.)
        (self.near, self.passed, self.begins) = (0, 0, 0);
    }

    /// How many there are.
    fn there(&self) -> usize {
        self.old.len() + self.young.len() - self.empty
    }

    /// Whether it's time to look, or to weigh a few.
    fn takes_in(&mut self, block: Block) -> bool {
        if self.dying {
            (self.begins, self.dying) = (self.young.len(), false);
        }
        self.young.push(block);
        self.all += 1;
        if self.heavy_at == 0 {
            self.heavy_at = taken().wrapping_add(knobs().much);
        }
        #[cfg(test)]
        if crate::holds::is_off() {
            return false;
        }
        let is_time = !knobs().never && (self.young.len() - self.seen >= self.peek_at.min(young()) || self.is_heavy());
        self.waits = is_time && self.on_the_way;
        is_time && !self.on_the_way
    }

    /// Weighs one of those that came since the last time, for all of them. Whether a look is due, for
    /// how much memory there may be by now or for how many there are.
    ///
    /// If it was the one large thing among many small ones, a look at the young was for nothing, and
    /// nothing else comes of it.
    fn peeks(&mut self) -> bool {
        let new = self.young.len() - self.seen;
        let Weighed { many, mut bytes } = self.peeked;
        if new < many {
            // Some are gone, and the others are taken to be like all of them.
            bytes = bytes / many as u64 * new as u64;
        }
        // The last one is being made, as often as not, and waits for the next time.
        let upto = new.saturating_sub(1);
        let some = &self.young[self.seen + many.min(upto)..self.seen + upto];
        let mut there = some.iter().filter(|block| **block != nobody());
        let one = there.find(|block| block.holds() > 0);
        let like_it = one.map_or(0, |block| block.weighs_about());
        bytes = bytes.saturating_add(like_it.saturating_mul(some.len() as u64));
        self.peeked = Weighed { many: upto, bytes };
        let each = bytes / (upto as u64).max(1);
        if knobs().says {
            eprintln!("peek {new} from {many}: {each} each, {bytes}");
        }
        let room = (knobs().much as u64).saturating_sub(bytes) / each.max(1);
        // (And not after each single one when that's near.)
        let least = BETWEEN.min(1 + new / 8);
        self.peek_at = new + (room as usize).clamp(least, BETWEEN);
        new >= young() || bytes >= knobs().much as u64
    }

    #[inline(always)]
    fn is_heavy(&self) -> bool {
        taken().wrapping_sub(self.heavy_at) < usize::MAX / 2
    }

    /// Whether those that came since the last look at all of them have so much memory that it's time
    /// for another: as many of them as are there still.
    fn are_many(&self) -> bool {
        let there = self.there().saturating_sub(self.shells);
        #[cfg(test)]
        if let Some((_, least)) = tests::LENGTHS.get() {
            return there >= least.max(3 * self.left.many);
        }
        let more = there.saturating_sub(self.left.many) as u64;
        let each = self.came.bytes / (self.came.many as u64).max(1);
        more.saturating_mul(each) >= 2 * self.left.bytes.max(knobs().much as u64)
    }

    /// Looks at the young or passes them on, and at all of them if that's due. If `at` is known, that
    /// is one that the script has just now.
    #[cold]
    #[inline(never)]
    fn look(&mut self, at: Option<Block>) -> Gone {
        let mut gone = Gone::default();
        let is_heavy = self.is_heavy();
        if !self.peeks() && !is_heavy {
            return gone;
        }
        self.closes_up();
        let new = self.young.len() - self.seen;
        if new < young() / 2 && self.peeked.bytes < knobs().much as u64 && !is_heavy {
            // Most of them went by themselves.
            return gone;
        }
        let is_much = is_heavy || self.peeked.bytes >= knobs().much as u64;
        let each = match self.skips > 0 && !is_much {
            true => {
                self.skips -= 1;
                self.old.append(&mut self.young);
                self.seen = 0;
                self.peeked.bytes / (self.peeked.many as u64).max(1)
            }
            false => self.looks_at_the_young(at, is_heavy, &mut gone),
        };
        self.none_is_weighed();
        if knobs().says {
            eprintln!("  came {new}: {each} each");
        }
        self.came.many += new;
        self.came.bytes = self.came.bytes.saturating_add(new as u64 * each);
        if self.are_many() {
            self.looks_at_all(at, usize::MAX, &mut gone);
        } else if self.shells > 1000 && self.shells > self.old.len() / 2 {
            let all = self.old.len();
            self.old.retain(|block| !block.is_a_shell_and_goes());
            // (There may be more of them than that: those that went among the young.)
            self.shells -= (all - self.old.len()).min(self.shells);
        }
        gone
    }

    /// Looks at those that came since the last look, and at the ones that outlived that. How much memory
    /// there was to each.
    fn looks_at_the_young(&mut self, at: Option<Block>, is_heavy: bool, gone: &mut Gone) -> u64 {
        let mut list = std::mem::take(&mut self.young);
        for block in &list {
            block.is_counted();
        }
        let (had_seen, before) = (self.seen > 0, gone.blocks.len());
        let most = most_for(list.len());
        self.room.scale = Scale::of(list.len());
        if let Some(at) = at {
            self.room.marks::<false>(at, most);
        }
        // As many values as there's room for in the memory that they may have. To make them took longer.
        let least = if is_heavy { knobs().much as u64 } else { 0 };
        let may_have = self.peeked.bytes.max(least) / size_of::<Value>() as u64;
        let most = most.max(may_have as usize);
        let looked = self.room.look::<false>(&mut list, self.seen, most, gone);
        self.shells = self.shells.saturating_sub(looked.shells);
        self.old.extend(list.drain(..looked.seen));
        self.seen = list.len();
        self.young = list;
        self.heavy_at = taken().wrapping_add(knobs().much);
        // What dies soon can still lie in a register that nobody has written over. So a look in vain
        // is one that saw some for the second time.
        if (gone.blocks.len() - before) * ONE_OF >= looked.into {
            self.in_vain = 0;
        } else if had_seen {
            self.in_vain = (self.in_vain + 1).min(DOUBLED);
            self.skips = (1 << self.in_vain) - 1;
        }
        // What the script has just now is marked with all that it leads to, which is the largest
        // structure there is as often as not. So those of the list that are part of it count by what
        // was weighed of them before.
        let Weighed { many, bytes } = looked.somebodys;
        let each = self.peeked.bytes / (self.peeked.many as u64).max(1);
        let all = looked.bytes - bytes + many as u64 * each;
        all / (looked.there as u64).max(1)
    }

    /// Looks at all that is written down, and goes through no more than `most` values. If `at` is
    /// known, that is one that the script has.
    fn looks_at_all(&mut self, at: Option<Block>, most: usize, gone: &mut Gone) {
        #[cfg(test)]
        LOOKS_AT_ALL.set(LOOKS_AT_ALL.get() + 1);
        self.closes_up();
        let mut list = std::mem::take(&mut self.old);
        list.append(&mut self.young);
        self.seen = 0;
        self.room.scale = Scale::of(list.len());
        if let Some(at) = at {
            let most = most.min(most_for(list.len()));
            self.room.marks::<true>(at, most);
        }
        let before = gone.bytes;
        let looked = self.room.look::<true>(&mut list, 0, most, gone);
        self.shells = 0;
        self.old = list;
        self.none_is_weighed();
        if looked.is_whole {
            self.left = Weighed {
                many: self.old.len(),
                bytes: looked.bytes.saturating_sub(gone.bytes - before),
            };
            self.came = Weighed::default();
        }
    }
}

impl Drop for Rings {
    fn drop(&mut self) {
        self.closes_up();
        for block in self.young.drain(..).chain(self.old.drain(..)) {
            if !block.is_a_shell_and_goes() {
                block.has_word(0);
            }
        }
    }
}

/// Looks at all that is written down, now. How many went.
pub(crate) fn look_at_all() -> usize {
    look_at(usize::MAX)
}

/// The same, going through no more than `most` values.
fn look_at(most: usize) -> usize {
    if knobs().never {
        return 0;
    }
    #[cfg(test)]
    if crate::holds::is_off() {
        return 0;
    }
    let gone = with_rings(Gone::default(), |rings| {
        let mut gone = Gone::default();
        rings.looks_at_all(None, most, &mut gone);
        gone
    });
    let went = gone.blocks.len();
    gone.goes();
    went
}

/// The run has taken so many `steps`, and `since` the last look of this kind so many of them. If
/// nobody was written down since this was asked last, all that ever were are looked at, as far as
/// these steps pay for. Says at which count to ask again, and whether there was a look.
///
/// Whoever is let go of without another store would never be found otherwise. This way it takes two
/// times [`A_WHILE`], or at most as many steps as the run had taken by then: where a look finds
/// nothing, the next one comes after twice as many as there were.
pub(crate) fn by_the_clock(steps: u64, since: u64) -> (u64, bool) {
    // (A look that had to wait for machine code. Mostly the next store has it come long before.)
    if with_rings(false, |rings| std::mem::take(&mut rings.waits)) {
        with_rings(Gone::default(), |rings| rings.look(None)).goes();
    }
    let there = with_rings(0, |rings| rings.there());
    // (Each of them has a few values itself.)
    let least = STEPS_A_VALUE.saturating_mul(4 * there as u64);
    if since < least {
        return (steps.saturating_add(least - since), false);
    }
    // Whoever writes others down has the young looked at, and what is left of those by and by.
    let is_quiet = with_rings(true, |rings| {
        let before = std::mem::replace(&mut rings.at_the_clock, rings.all);
        before == rings.all
    });
    if there > 0 && !is_quiet {
        return (steps.saturating_add(A_WHILE), false);
    }
    let most = usize::try_from(since / STEPS_A_VALUE).unwrap_or(usize::MAX);
    let looks = there > 0;
    let next = match looks && look_at(most) > 0 {
        true => since,
        false => steps,
    };
    (steps.saturating_add(next), looks)
}

#[inline(always)]
fn young() -> usize {
    #[cfg(test)]
    if let Some((young, _)) = tests::LENGTHS.get() {
        return young;
    }
    knobs().young
}

// ----- a look ---------------------------------------------------------------------------

/// What `busy` says of a block whose holders a look counts: this, and how many holds on it weren't
/// come across yet. Whoever reads or changes one later finds zero there again.
const OURS: i32 = i32::MIN / 2;
const MOST: usize = 1 << 28;

/// What it says of one that was marked: it's somebody's, and nobody counts.
const MARKED: i32 = OURS / 2;
const _: () = assert!(OURS + (MOST as i32) < MARKED && MARKED < -1);

/// Whether the look counts who holds a block that says this. (A list of numbers that don't lie as
/// values has a word of its own there, lower than any of these. It's nobody's to write over.)
#[inline(always)]
fn is_ours(busy: i32) -> bool {
    (OURS..MARKED).contains(&busy)
}

/// Whether nothing in it holds anything, by its `state` alone.
#[inline(always)]
fn says_leaf(state: u16) -> bool {
    state & LEADS == LEAF || state & KIND_BITS != 0
}

/// How deep a look goes into functions that are held by functions.
const DEEP: u32 = 4;

/// Shows `each` who is held by `all` of these: every hold on a list or a map that lies in them, and
/// in functions and variables that nobody else has. Whether there's anything in them that may hold
/// others.
///
/// **The same ones, whenever it's asked in one look.** The holds that are taken off a block when
/// they are come across are the ones by which it stays if who has them does.
#[inline(always)]
fn each_held(all: All<'_>, each: &mut impl FnMut(Block)) -> bool {
    if !all.table.is_empty() {
        return each_in_a_table(all.table, each);
    }
    let mut any = false;
    for v in all.row {
        any |= each_by(v, each);
    }
    any
}

#[cold]
#[inline(never)]
fn each_in_a_table(table: &[(Option<Key>, Value)], each: &mut dyn FnMut(Block)) -> bool {
    let held = table.iter().filter(|(_, v)| each_by(v, each));
    held.count() > 0
}

/// Shows `each` who is held by `v`. Whether that may hold others.
#[inline(always)]
fn each_by(v: &Value, mut each: &mut (impl FnMut(Block) + ?Sized)) -> bool {
    if !may_hold(v) {
        return false;
    }
    if let Some(block) = Block::of(v) {
        each(block);
    } else if let Value::Func(f) = v {
        each_captured(f, &mut each, DEEP);
    }
    true
}

#[inline(never)]
fn each_captured(f: &Rc<Function>, each: &mut dyn FnMut(Block), deep: u32) {
    if Rc::strong_count(f) > 1 || deep == 0 {
        return;
    }
    let mut value = |v: &Value| match v {
        Value::Func(f) => each_captured(f, each, deep - 1),
        other => {
            if let Some(block) = Block::of(other) {
                each(block);
            }
        }
    };
    for capture in captures_of(f) {
        match capture {
            Capture::Value(v) => value(v),
            Capture::Cell(cell) if Rc::strong_count(cell) == 1 => {
                if let Ok(v) = cell.try_borrow() {
                    value(&v);
                }
            }
            Capture::Cell(_) => {}
        }
    }
}

impl Block {
    /// The look counts who holds it from here on, unless somebody has it open.
    #[inline(always)]
    fn is_counted(self) {
        if self.busy() == 0 {
            self.has_busy(OURS + self.holds().min(MOST) as i32);
        }
    }
}

/// How much memory a look came across.
struct Scale {
    bytes: u64,
    /// One of so many blocks is asked for its texts, and counts for all of them: those lie elsewhere.
    /// And how many it takes to the next one.
    every: usize,
    next: usize,
}

impl Scale {
    /// Of what hangs from `many` that are written down.
    const fn of(many: usize) -> Scale {
        // (Things that take turns do it by twos, by threes and so on, and not by one of these.)
        let every = match many {
            0..=15 => 1,
            16..=999 => 7,
            _ => 67,
        };
        Scale {
            bytes: 0,
            every,
            next: every,
        }
    }

    #[inline(always)]
    fn weigh(&mut self, block: Block) {
        self.bytes += block.weighs() as u64;
        self.next -= 1;
        if self.next == 0 {
            self.next = self.every;
            self.bytes += self.every as u64 * block.texts() as u64;
        }
    }
}

/// Where a look keeps what it came across.
struct Room {
    /// Those it went into that aren't on the list, and those of them with a hold that it hadn't
    /// come across at first.
    found: Vec<Block>,
    met: Vec<Block>,
    /// Those it marked.
    marked: Vec<Block>,
    todo: Vec<Block>,
    /// How much memory they have, with those on the list.
    scale: Scale,
    /// How many values may still be gone through, and whether something had more than that.
    left: usize,
    is_over: bool,
}

/// What a look did.
struct Looked {
    /// How many it went into, and how many without a holder it met on the list.
    into: usize,
    shells: usize,
    /// How many of the first ones of the list are there still.
    seen: usize,
    /// How many were on the list, and how much memory it came across with those. And how many of them
    /// were marked, and what was.
    there: usize,
    bytes: u64,
    somebodys: Weighed,
    /// Whether it went into all there was.
    is_whole: bool,
}

impl Room {
    const fn new() -> Room {
        Room {
            found: Vec::new(),
            met: Vec::new(),
            marked: Vec::new(),
            todo: Vec::new(),
            scale: Scale::of(0),
            left: 0,
            is_over: false,
        }
    }

    /// `first` is somebody's just now. So is all that it leads to, which is marked: the look needn't
    /// count who holds them, and goes into each once and not twice. It goes through `most` values
    /// and no more.
    fn marks<const ALL: bool>(&mut self, first: Block, mut most: usize) {
        let Room {
            marked,
            todo,
            scale,
            ..
        } = self;
        let mut is_somebodys = |block: Block, todo: &mut Vec<Block>| {
            let (state, busy) = (block.state(), block.busy());
            if says_leaf(state) {
                if block.holds() == 1 {
                    scale.weigh(block);
                }
                return;
            }
            // (Of the young, one that isn't counted is old.)
            if !is_ours(busy) && (busy != 0 || !ALL && is_written(state)) {
                return;
            }
            let Some(less) = most.checked_sub(block.many()) else {
                return;
            };
            most = less;
            scale.weigh(block);
            block.has_busy(MARKED);
            marked.push(block);
            todo.push(block);
        };
        is_somebodys(first, todo);
        while let Some(block) = todo.pop() {
            // SAFETY: it has a holder, nobody changes it, and nothing runs until the look is over.
            each_held(unsafe { block.all() }, &mut |held| {
                is_somebodys(held, todo);
            });
        }
    }

    /// A hold on `held` was come across. If that was the last one, and it isn't on the list, it's
    /// gone into next.
    #[inline(always)]
    fn meets<const ALL: bool>(&mut self, held: Block) {
        let (state, busy) = (held.state(), held.busy());
        if says_leaf(state) {
            if held.holds() == 1 {
                self.scale.weigh(held);
            }
        } else if is_ours(busy) {
            held.has_busy(busy - 1);
            if busy - 1 == OURS && !is_written(state) {
                self.todo.push(held);
            }
        } else if busy == 0 && (ALL || !is_written(state)) {
            let missing = held.holds().min(MOST) - 1;
            held.has_busy(OURS + missing as i32);
            if !is_written(state) {
                match missing {
                    0 => self.todo.push(held),
                    _ => self.met.push(held),
                }
            }
        }
    }

    /// Comes across every hold that lies in `block`. Whether there's anything in it that may hold
    /// others.
    ///
    /// ([`each_held`] with [`Room::meets`], written out for a row: that's what a look does most.)
    #[inline(always)]
    fn goes_into<const ALL: bool>(&mut self, block: Block) -> bool {
        // SAFETY: it has a holder, nobody changes it, and nothing runs until the look is over.
        let all = unsafe { block.all() };
        if !all.table.is_empty() {
            return each_in_a_table(all.table, &mut |held| self.meets::<ALL>(held));
        }
        let mut any = false;
        for v in all.row {
            if may_hold(v) {
                any = true;
                match (Block::of(v), v) {
                    (Some(held), _) => self.meets::<ALL>(held),
                    (_, Value::Func(f)) => {
                        each_captured(f, &mut |held| self.meets::<ALL>(held), DEEP);
                    }
                    _ => {}
                }
            }
        }
        any
    }

    /// Whether `block` may be gone into: it has no more values than may still be gone through.
    /// Otherwise what it holds is somebody's, as far as this look knows.
    #[inline(always)]
    fn may_go_into(&mut self, block: Block) -> bool {
        let Some(less) = self.left.checked_sub(block.many()) else {
            self.is_over = true;
            return false;
        };
        self.left = less;
        self.scale.weigh(block);
        true
    }

    /// Goes from those in `list` into what only they have. Who of all these is held by nothing but
    /// itself goes to `gone`, each with a hold that is ours. The rest of the list stays, in its
    /// order, and `busy` is zero again in all that anybody has.
    ///
    /// `ALL`: the list is all there is. Otherwise whoever isn't in it, and is written down, counts
    /// as somebody else, and those on it are counted already ([`Block::is_counted`]). No more than
    /// `most` values are gone through.
    fn look<const ALL: bool>(
        &mut self,
        list: &mut Vec<Block>,
        mut seen: usize,
        most: usize,
        gone: &mut Gone,
    ) -> Looked {
        /// How far ahead a block is called for from memory.
        const AHEAD: usize = 8;
        debug_assert!(self.found.is_empty() && self.met.is_empty() && self.todo.is_empty());
        let mut somebodys = Weighed {
            many: 0,
            bytes: self.scale.bytes,
        };
        if knobs().says {
            eprintln!("look {} {} seen {seen} most {most} taken {} rss {} MB", if ALL { "ALL" } else { "young" }, list.len(), taken(), rss());
        }
        (self.left, self.is_over) = (most, false);
        let (mut there, mut shells, mut ours) = (0, 0, 0);
        for n in 0..list.len() {
            if let Some(next) = list.get(n + AHEAD) {
                next.comes_soon();
            }
            if n == seen {
                seen = there;
            }
            let block = list[n];
            if block.is_a_shell_and_goes() {
                shells += 1;
                continue;
            }
            list[there] = block;
            there += 1;
            if ALL {
                block.is_counted();
            }
            if !is_ours(block.busy()) {
                // It was marked, or somebody has it open. So somebody has it. Or it has only
                // numbers.
                somebodys.many += 1;
                continue;
            }
            ours += 1;
            if !self.may_go_into(block) {
                continue;
            }
            self.goes_into::<ALL>(block);
            while let Some(block) = self.todo.pop() {
                if !self.may_go_into(block) {
                    block.has_busy(OURS + 1);
                    self.met.push(block);
                    continue;
                }
                if self.goes_into::<ALL>(block) {
                    self.found.push(block);
                } else {
                    // It goes with who has it, like a number.
                    block.has_busy(0);
                    block.has_word(LEAF);
                }
            }
        }
        list.truncate(there);
        seen = seen.min(there);
        ours += self.found.len();
        let is_whole = !self.is_over;
        let into = ours + self.marked.len();
        let bytes = self.scale.bytes;
        let Room {
            found,
            met,
            marked,
            todo,
            ..
        } = self;
        // Who is held from somewhere else, and all that they lead to.
        let mut stay = 0;
        for (n, block) in list.iter().enumerate() {
            if let Some(next) = list.get(n + AHEAD) {
                next.comes_soon();
            }
            let busy = block.busy();
            if is_ours(busy) && busy != OURS {
                block.has_busy(0);
                stay += 1;
                todo.push(*block);
                while let Some(block) = todo.pop() {
                    // SAFETY: it has a holder, nobody changes it, and nothing runs until the look
                    // is over.
                    each_held(unsafe { block.all() }, &mut |held| {
                        if held.busy() == OURS {
                            held.has_busy(0);
                            stay += 1;
                            todo.push(held);
                        }
                    });
                }
            }
        }
        for held in met.drain(..).filter(|held| is_ours(held.busy())) {
            if held.busy() != OURS {
                held.has_busy(0);
            }
        }
        marked.drain(..).for_each(|block| block.has_busy(0));
        if stay < ours {
            let is_gone = |block: &Block| block.busy() == OURS;
            for block in found.iter().filter(|block| is_gone(block)) {
                if knobs().keep {
                    block.has_busy(0);
                } else {
                    gone.takes::<ALL>(*block);
                }
            }
            let (mut n, mut before) = (0, 0);
            list.retain(|block| {
                let stays = !is_gone(block);
                if !stays {
                    if knobs().keep {
                        block.has_busy(0);
                    } else {
                        gone.takes::<ALL>(*block);
                    }
                }
                before += usize::from(stays && n < seen);
                n += 1;
                stays
            });
            seen = before;
        }
        found.clear();
        if found.capacity().max(marked.capacity()) > 1 << 16 {
            *self = Room::new();
        }
        Looked {
            into,
            shells,
            seen,
            there,
            bytes,
            somebodys,
            is_whole,
        }
    }
}

/// What nobody can ask for any more.
#[derive(Default)]
struct Gone {
    /// The blocks. Nothing is in them any more, and each has a hold that is ours.
    blocks: Vec<Block>,
    /// What was in them and isn't one of them, if something may happen when it goes.
    rest: Vec<Value>,
    /// How much memory all that has, if all were looked at.
    bytes: u64,
}

impl Gone {
    /// All that is in `block` is taken out. Who holds whom among those that go makes no difference
    /// any more, so nobody counts that down.
    fn takes<const IS_WEIGHED: bool>(&mut self, block: Block) {
        let head = block.head();
        head.count().set(head.count().get() + 1);
        block.has_word(0);
        if IS_WEIGHED {
            self.bytes += block.weighs() as u64;
        }
        // SAFETY: nobody can ask for the block, and the look is over.
        let (first, len) = unsafe {
            match block.is_map() {
                true => (*block.as_map().part()).row.leaves(),
                false => (*block.head().part()).row.leaves(),
            }
        };
        for at in 0..len {
            // SAFETY: each of them was there, and the row has none any more.
            self.has_taken::<IS_WEIGHED>(unsafe { first.add(at).read() });
        }
        if len == 0 && block.is_map() {
            // SAFETY: as above.
            let lay = unsafe { (*block.as_map().part()).beside.empties_its_table() };
            for (_, value) in lay {
                self.has_taken::<IS_WEIGHED>(value);
            }
        }
        self.blocks.push(block);
    }

    /// `value` was in one of those that go.
    #[inline(always)]
    fn has_taken<const IS_WEIGHED: bool>(&mut self, value: Value) {
        match Block::of(&value) {
            Some(held) if held.busy() == OURS => {
                if cfg!(debug_assertions) {
                    let count = held.head();
                    count.count().set(count.count().get() - 1);
                }
                std::mem::forget(value);
            }
            None if !may_hold(&value) => {
                if IS_WEIGHED {
                    self.bytes += text_in(&value) as u64;
                }
            }
            held => {
                if let Some(held) = held.filter(|held| IS_WEIGHED && held.holds() == 1) {
                    self.bytes += held.weighs() as u64;
                }
                self.rest.push(value);
            }
        }
    }

    /// It goes. (Not in the middle of a look: something else may go with it that is on the list.)
    fn goes(self) {
        drop(self.rest);
        for block in self.blocks {
            // (A build that checks has counted them down.)
            debug_assert!(block.holds() == 1, "somebody has what nobody can ask for");
            // SAFETY: nobody has it but us, nothing is in it, and nobody comes to it any more.
            unsafe {
                match block.is_map() {
                    true => empty_goes(block.as_map()),
                    false => empty_goes(block.head()),
                }
            }
        }
    }
}

/// Other lengths than a program's, for a test of scripts.
#[cfg(test)]
pub(crate) fn has_lengths(lengths: Option<(usize, usize)>) {
    tests::LENGTHS.set(lengths);
}

#[cfg(test)]
mod tests;
