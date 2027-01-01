// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Shapes: which keys a map has, and in which order, as one number.
//!
//! A map is its entries in insertion order ([`Entries`]): a row of them
//! while it has few keys, a table by the key's hash past that. Reading
//! `b.vx` finds `vx` among them: a walk of the keys with a compare of
//! each, or a hash of the name, a probe and a compare. Most maps a
//! script reads fields of are records: every
//! `{x: .., y: .., vx: ..}` a loop makes has the same keys in the same
//! order, and `vx` is the third of each. A **shape** says that in one
//! word. Two maps have the same shape when they got the same keys in
//! the same order, by a literal or by adding fields one at a time, and
//! a site that last read `.vx` from a map of shape 17 at place 2 reads
//! the next map of shape 17 at place 2 with one compare: no hash, no
//! key looked at.
//!
//! **Whose the keys are.** A shape says which keys a map has, so a map
//! with a shape keeps its values and nothing else, in the order of the
//! shape's keys: to make, copy or drop one counts no key. The shape is
//! kept when a key is added where the tree of shapes can follow, and
//! dropped ([`NONE`]) whenever the entries change any other way. The map
//! then goes on with a list of keys of its own beside its values. Maps
//! that came with the same keys share one such list, until one of them
//! is about to change its keys and takes a copy. What a map holds and in
//! which order is the same with a shape and without: nothing a script
//! can do tells the two apart.
//!
//! **The tree.** A shape is a node: its parent (the shape before its
//! last key was added) and that key. The root ([`EMPTY`]) is the shape
//! of a map with no key. Adding key `k` to a map of shape `s` gives the
//! child of `s` under `k`. A node keeps its parent and its key, and none
//! is removed, so a shape, once given, means the same keys for the whole
//! run.
//!
//! **A shape's keys** are the ones on its way from the root. Who wants
//! them side by side, to walk them or to look a computed key up, gets a
//! list that is made the first time somebody asks for that shape's
//! ([`keys_of`]) and stays as long as the shape does. Most shapes never
//! have one: a field is added, read and written by the tree and by what
//! its site keeps, and a map is made, copied and dropped by its values.
//!
//! **Who makes a shape.** A child is made only where a script names the
//! key itself: a map literal's key and a field assigned by name
//! ([`Entries::add_field`]). The keys a script computes (`m[k] = v`)
//! follow the tree where it already leads and make nothing
//! ([`Entries::insert`]).
//!
//! **Maps from data.** What `json.parse` or `csv.parse` reads is records
//! too, more often than not, and a script's hottest loop may be over
//! them. A row under a header, and an object that comes after another in a
//! list, is a record from the start ([`Entries::repeats`]). Any other is one
//! from the first time a script names a field of it
//! ([`Entries::read_by_name`]). It asks for its shape once: a map used as a
//! dictionary, whose keys come and go, does not walk the tree again and
//! again. Data makes at most [`OF_DATA`] shapes, no more than half the
//! children a shape may have, and none for a key longer than [`NAME`]
//! bytes. So whatever a script is fed, the tree stays as small as that,
//! holds on to no more of the data than those keys, and has room for the
//! shapes the script writes.
//!
//! **Finding a child.** A shape's children are a short list, walked
//! with a compare of each one's key, while there are at most [`SCAN`]
//! of them: a record's shape has one child, or a few. The root is
//! another matter. It gets a child for the first key of every different
//! literal a script writes, and every empty map that takes a key the
//! script computes asks it for a child it has not got, which is a walk
//! of all of them. So a shape with more than [`SCAN`] children keeps
//! them in a table by key instead, and finding one there, or finding
//! that there is none, costs a hash of the key however many there are.
//! Such a shape's list is one number that is no shape's and names its
//! table ([`TABLE`]): the walk meets it where it checks that a child's
//! number is a shape's, a check it makes of every child, so a shape
//! with few children is walked by the code that walked it before there
//! were tables, with no test added for them.
//!
//! **What has no shape.** A map with more than [`MAX_KEYS`] keys is a
//! dictionary, not a record, and so is every map whose entries are a
//! table and no row ([`RECORD`]): a shape is always a row's, and a
//! field is read by its place in the row.
//! A shape that [`MAX_KIDS`] different keys
//! were already added to gets no more children, and the tree holds at
//! most [`MAX_SHAPES`] shapes. In each case the map goes on without a
//! shape: it has its own list of keys, or is a table, and a field of it
//! is looked for by its name.

mod hash;
mod table;
mod word;

use crate::held::{Kind, New, Part};
use crate::value::{Text, Value};
use indexmap::IndexMap;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::rc::Rc;
use word::Word;

pub(crate) use table::Table;

/// No shape: the map's keys are found by looking them up.
pub const NONE: u32 = 0;

/// The shape of a map with no key.
pub const EMPTY: u32 = 1;

/// A map with more keys than this has no shape.
pub const MAX_KEYS: usize = 32;

/// How many different keys may be added to one shape before the next
/// new one gives no shape. It bounds no lookup (see [`SCAN`]): it is
/// here so that one shape, the root of a script that writes a great
/// many different literals, takes at most a 64th of the run's shapes
/// ([`MAX_SHAPES`]) and leaves the rest to the script's records.
pub const MAX_KIDS: usize = 1024;

/// How many children a shape has at most while they are found by
/// walking them. Past it they are in a table by key. Finding a child
/// in a table, or that there is none, costs what the walk spends on
/// three to ten children (a compare is cheap where the lengths differ
/// and a call where they do not), so with this many a key that is not
/// there is never found missing dearer by the table than by the walk,
/// and a shape with so few holds no table. Past it one case is dearer
/// than the walk was: a key found among the shape's first few children
/// (the first by about 117 instructions, measured).
const SCAN: usize = 16;

/// In a shape's list of children, a number from here up is no child:
/// it is the one entry of a list whose children are in a table, and
/// the table's place among the tree's tables is the number less this.
/// No shape has such a number.
const TABLE: u32 = 1 << 31;

const _: () = assert!(MAX_SHAPES <= TABLE as usize);

// An instruction that writes a field keeps two shapes, and has two bytes for the older one
// ([`cig_native::layout::FIELD_FROM`]).
const _: () = assert!(MAX_SHAPES <= 1 << u16::BITS);

/// How many shapes a run may make.
pub const MAX_SHAPES: usize = 1 << 16;

/// The most shapes that are made of data (see the module). A program's data has a
/// few kinds of record. Data with more is no record's, and making this many costs
/// a run a third of a millisecond, once.
pub const OF_DATA: usize = 1 << 12;

/// The longest key, in bytes, that a shape is made for where it came with
/// data. The tree keeps its keys for the whole run.
const NAME: usize = 64;

/// One shape: the shape it was made from, and the key added to it.
struct Node {
    parent: u32,
    /// The key that makes this shape of its parent; empty for the root.
    key: Key,
    /// The shapes made of this one, one for each key added to it so
    /// far, while there are at most [`SCAN`]; past that, the one number
    /// that names their table ([`TABLE`]).
    kids: Vec<u32>,
    /// The shape that a map of this one went on to when it had no room for one more key: the
    /// first that did. [`NONE`] where none was full.
    grew_to: u32,
}

impl Node {
    fn new(parent: u32, key: Key) -> Node {
        Node {
            parent,
            key,
            kids: Vec::new(),
            grew_to: NONE,
        }
    }
}

/// The children of a shape with many, by key. A key here is one the
/// script wrote; a key from its data is only ever looked up.
type ByKey = HashMap<Text, u32, Quick>;

/// A table by keys that come from nobody's data.
pub(crate) type Quick = BuildHasherDefault<KeyHasher>;

/// FxHash's mixing step, a multiply and a rotate per word, as the
/// scopes hash their names (`interp::env`), with the high half folded
/// into the low at the end. The table places a key by its hash's low
/// bits, and a multiply leaves the low bits of short keys that begin
/// alike (`k1`, `k2`, ..) nearly the same; the high half differs.
#[derive(Default)]
pub(crate) struct KeyHasher(u64);

impl KeyHasher {
    #[inline]
    fn add(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
}

impl Hasher for KeyHasher {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let mut chunks = bytes.chunks_exact(8);
        for c in &mut chunks {
            let mut word = [0u8; 8];
            word.copy_from_slice(c);
            self.add(u64::from_le_bytes(word));
        }
        let rest = chunks.remainder();
        if !rest.is_empty() {
            let mut word = [0u8; 8];
            word[..rest.len()].copy_from_slice(rest);
            self.add(u64::from_le_bytes(word));
        }
    }

    #[inline]
    fn write_u8(&mut self, i: u8) {
        self.add(u64::from(i));
    }

    #[inline]
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 32)
    }
}

/// Every shape of this thread's run, by its number. Number 0 is no
/// shape and number 1 the root; both are there from the start.
struct Tree {
    nodes: Vec<Node>,
    /// The children of each shape that has more than [`SCAN`], by key,
    /// in the order the shapes came to have that many.
    tables: Vec<ByKey>,
    /// How many of the shapes were made of data.
    of_data: usize,
}

impl Tree {
    fn new() -> Tree {
        let root = || Node::new(NONE, Text::new(""));
        Tree {
            nodes: vec![root(), root()],
            tables: Vec::new(),
            of_data: 0,
        }
    }

    /// The shape of a map from data that has these keys in this order. One
    /// that isn't there is made, as far as data may make any; [`NONE`]
    /// where that ends.
    #[inline(never)]
    fn of_record<'k>(&mut self, keys: impl Iterator<Item = &'k Key>) -> u32 {
        let mut at = EMPTY;
        for key in keys {
            let Some(node) = self.nodes.get(at as usize) else {
                return NONE;
            };
            let mut next = NONE;
            let mut many = 0;
            for &kid in &node.kids {
                match self.nodes.get(kid as usize) {
                    Some(k) if same(&k.key, key) => next = kid,
                    Some(_) => {}
                    None => {
                        let table = kid.checked_sub(TABLE).map(|at| at as usize);
                        let by_key = table.and_then(|at| self.tables.get(at));
                        many = by_key.map_or(0, HashMap::len);
                        next = by_key.and_then(|k| k.get(&**key)).map_or(NONE, |kid| *kid);
                    }
                }
            }
            if next == NONE {
                if self.of_data >= OF_DATA || many >= MAX_KIDS / 2 || key.len() > NAME {
                    return NONE;
                }
                next = match node.kids.first() {
                    Some(&table) if many > 0 => self.in_table(at, table, key, Some(key), true),
                    _ => self.grow(at, key, Some(key)),
                };
                if next == NONE {
                    return NONE;
                }
                self.of_data += 1;
            }
            at = next;
        }
        at
    }

    /// The child under `key` of `from`, whose children are in the table
    /// `table` names. With `make`, a child that is not there is made,
    /// unless `from` or the tree has all it may have.
    #[inline(never)]
    fn in_table(
        &mut self,
        from: u32,
        table: u32,
        key: &str,
        held: Option<&Key>,
        make: bool,
    ) -> u32 {
        let Some(by_key) = table
            .checked_sub(TABLE)
            .and_then(|at| self.tables.get_mut(at as usize))
        else {
            return NONE;
        };
        if let Some(&kid) = by_key.get(key) {
            return kid;
        }
        if !make || by_key.len() >= MAX_KIDS || self.nodes.len() >= MAX_SHAPES {
            return NONE;
        }
        let Ok(made) = u32::try_from(self.nodes.len()) else {
            return NONE;
        };
        let key = key_of(key, held);
        by_key.insert(Text::clone(&key), made);
        self.nodes.push(Node::new(from, key));
        made
    }

    /// Make the child under `key` of `from`, whose list was walked and
    /// has none under it. The list takes it while it holds fewer than
    /// [`SCAN`]; the child after that moves them all into a table, and
    /// the list becomes the table's number. [`NONE`], with nothing
    /// changed, when the tree has all the shapes it may have. The
    /// shape's key is `held`, the string the caller holds, where there
    /// is one.
    ///
    /// Called, not inlined: it runs once for each shape of the run, and
    /// the walk it would lie in runs for every key put.
    #[inline(never)]
    fn grow(&mut self, from: u32, key: &str, held: Option<&Key>) -> u32 {
        if self.nodes.len() >= MAX_SHAPES {
            return NONE;
        }
        let (Ok(made), Some(node)) = (
            u32::try_from(self.nodes.len()),
            self.nodes.get(from as usize),
        ) else {
            return NONE;
        };
        let key = key_of(key, held);
        let table = if node.kids.len() < SCAN {
            None
        } else {
            let Ok(at) = u32::try_from(self.tables.len()) else {
                return NONE;
            };
            let mut by_key = ByKey::with_capacity_and_hasher(2 * SCAN, Default::default());
            for &kid in &node.kids {
                let Some(k) = self.nodes.get(kid as usize) else {
                    return NONE;
                };
                by_key.insert(Text::clone(&k.key), kid);
            }
            by_key.insert(Text::clone(&key), made);
            self.tables.push(by_key);
            Some(TABLE + at)
        };
        if let Some(node) = self.nodes.get_mut(from as usize) {
            match table {
                Some(table) => node.kids = vec![table],
                None => node.kids.push(made),
            }
        }
        self.nodes.push(Node::new(from, key));
        made
    }

    /// [`child`], where the walk of the children of `from` met none under
    /// `key`. `table` names their table where they are in one.
    #[inline(never)]
    fn no_child(
        &mut self,
        from: u32,
        table: u32,
        key: &str,
        held: Option<&Key>,
        len: usize,
        make: bool,
    ) -> Given {
        if table != NONE {
            match self.in_table(from, table, key, held, false) {
                NONE => {}
                kid => return Given::New(kid),
            }
        }
        if let Some(at) = self.place(from, key, len) {
            return Given::Had(at);
        }
        if !make || !takes(len, key.len()) {
            return Given::New(NONE);
        }
        Given::New(match table {
            NONE => self.grow(from, key, held),
            table => self.in_table(from, table, key, held, true),
        })
    }

    /// The keys of `shape`, the last one first: up the tree to the root.
    #[inline]
    fn up(&self, shape: u32) -> impl Iterator<Item = &Key> {
        let mut at = shape;
        std::iter::from_fn(move || {
            if at <= EMPTY {
                return None;
            }
            let node = self.nodes.get(at as usize)?;
            at = node.parent;
            Some(&node.key)
        })
    }

    /// The keys of `shape`, first to last, in a list with room for `room`.
    fn way_to(&self, shape: u32, room: usize) -> Vec<Key> {
        let mut keys = Vec::with_capacity(room);
        for key in self.up(shape) {
            keys.push(Text::clone(key));
        }
        keys.reverse();
        keys
    }

    /// The place of `key` among the `len` keys of `shape`. No list of them
    /// is made for this; one that is there is walked.
    #[inline]
    fn place(&self, shape: u32, key: &str, len: usize) -> Option<usize> {
        match keys_at_hand(shape) {
            Some(keys) => place_in(keys, key),
            None => {
                let before_the_end = self.up(shape).position(|k| same(k, key))?;
                len.checked_sub(before_the_end + 1)
            }
        }
    }
}

thread_local! {
    static SHAPES: RefCell<Tree> = RefCell::new(Tree::new());
    /// By a shape's number, the list of its keys, where somebody asked for it;
    /// an empty one where nobody did. It lies beside the tree and not in it, and
    /// has no destructor: whoever wants a key looks here, and that is two checks
    /// and nothing to borrow.
    static LISTS: Cell<&'static [Cell<&'static [Key]>]> = const { Cell::new(&[]) };
    /// One more than so many shapes say what a full map of theirs went on to ([`grown`]).
    static GROWN: Cell<u32> = const { Cell::new(1) };
    /// Which shapes nobody wants to hear that of, by the last six bits of their numbers: none of
    /// them until somebody listens, and from then on none twice. (Of two that share a bit the
    /// second one is heard the next time that somebody listens.)
    static HEARD: Cell<u64> = const { Cell::new(u64::MAX) };
}

/// The most keys that room is left for behind those that a map comes with.
const MORE: usize = 8;

/// A map of shape `from` had no room for one more key, and goes on as one of `to`. Mostly nobody
/// wants to know, and then that's one word to look at.
#[inline(always)]
fn was_full(from: u32, to: u32) {
    let bit = 1 << (from % u64::BITS);
    if HEARD.get() & bit == 0 {
        HEARD.set(HEARD.get() | bit);
        goes_on_to(from, to);
    }
}

#[cold]
#[inline(never)]
fn goes_on_to(from: u32, to: u32) {
    let _ = SHAPES.try_with(|tree| {
        let mut tree = tree.try_borrow_mut().ok()?;
        let node = tree.nodes.get_mut(from as usize)?;
        if node.grew_to == NONE {
            node.grew_to = to;
            GROWN.set(GROWN.get().wrapping_add(1).max(1));
        }
        Some(())
    });
}

/// Another number than before if some shape's maps were full since then that never were, as far
/// as somebody listened ([`listen`]). It's never zero.
#[inline(always)]
pub(crate) fn grown() -> u32 {
    GROWN.get()
}

/// Somebody makes maps, and could leave room for keys that others put into maps like them: from
/// here on each shape says once what a full map of it went on to.
pub(crate) fn listen() {
    HEARD.set(0);
}

/// How many keys maps of `shape` got after they were full, one behind the other.
fn more_behind(shape: u32) -> usize {
    let more = SHAPES.try_with(|tree| {
        let tree = tree.try_borrow().ok()?;
        let mut at = tree.nodes.get(shape as usize)?.grew_to;
        let mut many = 0;
        while at != NONE && many < MORE {
            many += 1;
            at = tree.nodes.get(at as usize)?.grew_to;
        }
        Some(many)
    });
    more.ok().flatten().unwrap_or(0)
}

/// The keys of `shape`, first to last; none of [`NONE`] and [`EMPTY`].
///
/// The first time somebody asks for a shape's they are put side by side in
/// a list, which is never given back, not even when its thread and the
/// thread's tree end. So a key is handed out for as long as the caller likes,
/// with nothing borrowed of the tree.
#[inline(always)]
fn keys_of(shape: u32) -> &'static [Key] {
    match keys_at_hand(shape) {
        Some(keys) => keys,
        None => list_keys(shape),
    }
}

/// The list of `shape`'s keys, where somebody asked for it before.
#[inline(always)]
fn keys_at_hand(shape: u32) -> Option<&'static [Key]> {
    // (The cell's own `get` is a call wherever the library is not compiled along.)
    let lists = LISTS.try_with(Cell::get).ok()?;
    let keys = lists.get(shape as usize)?.get();
    (!keys.is_empty()).then_some(keys)
}

/// [`keys_of`] for a shape whose keys nobody asked for yet, and for the two
/// that have none.
#[cold]
#[inline(never)]
fn list_keys(shape: u32) -> &'static [Key] {
    if shape <= EMPTY {
        return &[];
    }
    // Nothing that holds the tree asks for a list.
    let (keys, shapes) = SHAPES.with(|tree| {
        let tree = tree.borrow();
        (tree.way_to(shape, 0), tree.nodes.len())
    });
    #[cfg(test)]
    MADE.with(|made| made.set(made.get() + 1));
    let keys: &'static [Key] = Box::leak(keys.into_boxed_slice());
    let mut lists = LISTS.get();
    // Room for every shape there is, up to a power of two, so that it grows
    // only as often as they double. What was here is never given back either:
    // all that were are shorter together than the last.
    let room = shapes.next_power_of_two();
    if (lists.len()..room).contains(&(shape as usize)) {
        let mut more = lists.to_vec();
        more.resize(room, Cell::new(&[]));
        lists = Box::leak(more.into_boxed_slice());
        LISTS.set(lists);
    }
    if let Some(list) = lists.get(shape as usize) {
        list.set(keys);
    }
    keys
}

#[cfg(test)]
thread_local! {
    /// How many lists of a shape's keys this thread made.
    static MADE: Cell<usize> = const { Cell::new(0) };
}

/// How many shapes of this thread have a list of their keys.
#[cfg(test)]
pub(crate) fn lists_made() -> usize {
    MADE.with(Cell::get)
}

/// The place of `key` in a map of `shape`, which has `len` keys: for a
/// caller that keeps what it finds. No list is made of the shape's keys.
#[inline(never)]
fn place_in_shape(shape: u32, key: &str, len: usize) -> Option<usize> {
    SHAPES.with(|tree| tree.borrow().place(shape, key, len))
}

/// What a map that has a shape is once it is given a key ([`child`]).
enum Given {
    /// It has the key already, at this place.
    Had(usize),
    /// The key is new to it, and this is its shape with the key at its end:
    /// [`NONE`] where there is none.
    New(u32),
}

/// What becomes of a map of shape `from`, holding `len` keys, that is
/// given `key`. The children of `from` are asked first: no shape has a
/// child under a key of its own, so where there is one under `key` the key
/// is new to the map, and the child is its shape from there on. Where there
/// is none the map may have the key, which its shape says too: it is looked
/// for on the way up the tree.
///
/// With `MAKE`, a new key's child that is not there yet is made; without,
/// there is no shape for it. Nor is there one when the map is past what a
/// shape describes (see the module). A child that is made keeps `held` as
/// its key, the string the caller holds, where there is one, and a copy of
/// `key` where there is not.
///
/// The walk of the children is all of it for a field that maps of this shape
/// got before. What else there is to ask is a function of the tree
/// ([`Tree::no_child`]) that is called, not inlined here. `MAKE` is a
/// parameter of the function and not an argument so that there are two
/// copies of it, one for the keys a script names and one for those it
/// computes, each with one caller ([`Entries::give`]): a function with one
/// caller is compiled into it. One copy with two callers is called by both,
/// and a key that is put then pays for the call. Marking the one copy
/// `inline(always)` does not help: it is copied into its callers before the
/// thread-local's closure is inlined into it, and the closure, then called
/// from two places, stays a function. Nothing in the language holds the
/// compiler to this: where it holds, a release binary has no symbol
/// `shape::child` (`nm -C`), and a change here is checked for that.
fn child<const MAKE: bool>(from: u32, key: &str, held: Option<&Key>, len: usize) -> Given {
    SHAPES.with(|tree| {
        // Nothing that holds the tree puts a key into a map.
        let tree = &mut *tree.borrow_mut();
        let Some(node) = tree.nodes.get(from as usize) else {
            return Given::New(NONE);
        };
        let mut table = NONE;
        for &kid in &node.kids {
            match tree.nodes.get(kid as usize) {
                Some(k) if same(&k.key, key) => return Given::New(kid),
                Some(_) => {}
                // No shape's number: the children are in a table.
                None => table = kid,
            }
        }
        tree.no_child(from, table, key, held, len, MAKE)
    })
}

/// The shape of a map of `shape` before it got its last key: none of [`EMPTY`], nor of [`NONE`].
pub fn before(shape: u32) -> u32 {
    SHAPES.with(|tree| {
        let tree = tree.try_borrow().ok();
        let made = tree
            .as_ref()
            .and_then(|tree| tree.nodes.get(shape as usize));
        made.map_or(NONE, |node| node.parent)
    })
}

/// The keys of shape `shape`, first to last, in a list of the caller's: for
/// tests, for saying what a shape is, and for a map that goes on without
/// one. Empty for [`NONE`] and for [`EMPTY`].
pub fn keys(shape: u32) -> Vec<Text> {
    keys_with_room(shape, 0)
}

/// [`keys`], in a list with room for `room`.
fn keys_with_room(shape: u32, room: usize) -> Vec<Key> {
    if shape <= EMPTY {
        return Vec::with_capacity(room);
    }
    SHAPES.with(|tree| tree.borrow().way_to(shape, room))
}

/// A key of a map: a string the script holds, not a copy of it.
pub type Key = Text;

/// The most keys a map holds as a row: as many as a shape has
/// ([`MAX_KEYS`]). A map with a shape is a row, and a field is read by
/// its place in the row with one check of the index.
///
/// A lookup of a key walks a row's keys and compares; a table hashes the
/// key and probes. A row has no table to make, fill and free, and no hash
/// to take. Counted, a read by a key the script computed (instructions
/// a read, the key first, in the middle and last): in a table about 270
/// whatever the map holds; in a row of 8 keys 0, 50 and 85 where the
/// keys are of one length (`key00`, `key01`: the dearest a row meets,
/// each compare reaching the bytes) and 0, 20 and 50 where they are of
/// several; of 16 keys 0, 95 and 220, and 0, 55 and 105; of 24 keys 0,
/// 180 and 350, and 0, 80 and 145; of 32 keys 0, 230 and 485, and 0,
/// 115 and 195. A key that is not there costs what the last one does.
/// So a row of 32 keys of one length is dearer than a table where the
/// key is among the last or not there, by up to 215, and cheaper for
/// every other read; over the four cases it is 4% dearer for keys of
/// one length and 15% cheaper for keys of several. (Counted with a row that
/// had its keys between its values. A list of keys takes the same compares,
/// and a few instructions to get at.) A call of a method on a map looks for a
/// field of that name first, which is a miss: a walk of the keys, or a hash.
pub const RECORD: usize = MAX_KEYS;

/// The bytes from one value of a row to the next: nothing lies between
/// them. Native code is told how far a field lies from the first
/// (`vm::learn`), never this.
pub(crate) const STEP: usize = std::mem::size_of::<Value>();

/// A row of more entries than this takes no key longer than [`SHORT`].
/// Up to this many, a map was always looked through.
const FEW: usize = 8;

/// The longest key a row of more than [`FEW`] entries takes, in bytes.
/// A row is looked through with a compare of each key, and what a
/// compare can cost is the key's length: long keys of one length that
/// begin and end alike (paths with one extension, timestamps, URLs) are
/// walked through their shared start, byte by byte, once for each key
/// of the row. Counted, `m.has(key)` for a key that is not there, in a
/// map of 32 such keys of 41 bytes: about 7,400 instructions as a row,
/// about 950 as a table. A field's name is rarely this long.
const SHORT: usize = 24;

/// How many entries a script's `{}` has room for in its own block. Such a map is a
/// record that gets its fields one after another, or a dictionary: with room for four
/// an object of three fields is made in one block and not in two, which takes 0.90 of
/// the time. One that stays empty has the room for nothing, 64 bytes. (A `[]` has none:
/// lists that stay empty are many, the children of every leaf.)
pub const FIRST: usize = 4;

/// The room a map's table is made with when it leaves the row: what a
/// table of twice the row's slots holds before it grows.
const SPILL: usize = RECORD + RECORD * 3 / 4;

/// A key as the caller that adds one by name has it: its text, and the
/// string itself where the caller holds one.
pub trait Named {
    /// The key's text.
    fn text(&self) -> &str;

    /// The string the caller holds: a map's own list of keys and a shape
    /// that is made for the key share it. `None` for text that is no such
    /// string, of which one is made there.
    #[inline(always)]
    fn held(&self) -> Option<&Key> {
        None
    }
}

impl Named for str {
    #[inline(always)]
    fn text(&self) -> &str {
        self
    }
}

impl Named for String {
    #[inline(always)]
    fn text(&self) -> &str {
        self
    }
}

impl Named for Key {
    #[inline(always)]
    fn text(&self) -> &str {
        self
    }

    #[inline(always)]
    fn held(&self) -> Option<&Key> {
        Some(self)
    }
}

impl<N: Named + ?Sized> Named for &N {
    #[inline(always)]
    fn text(&self) -> &str {
        (**self).text()
    }

    #[inline(always)]
    fn held(&self) -> Option<&Key> {
        (**self).held()
    }
}

/// Whether the entry's key `have` is `key`. Two strings of one length
/// are one key when they are one block, which is so wherever the map
/// was given the string the caller now asks with (a constant of the
/// script, a key the map itself handed out), or when their bytes are
/// the same. The last byte is looked at before the rest: keys of one
/// length mostly begin alike and end apart (`k10`, `k11`). Only a long key
/// goes to the C library's compare ([`by_words`]).
#[inline(always)]
fn same(have: &Key, key: &str) -> bool {
    let (have, key) = (have.as_bytes(), key.as_bytes());
    have.len() == key.len()
        && (std::ptr::eq(have.as_ptr(), key.as_ptr())
            || (have.last() == key.last() && by_words(have, key).unwrap_or_else(|| have == key)))
}

/// Whether `have` is `key`, as far as that is told with nothing called: they
/// are one block, or short and the same ([`by_words`]). For who looks further
/// where the answer is no, and saves registers only then.
#[inline(always)]
fn glance(have: &Key, key: &Key) -> bool {
    let (have, key) = (have.as_bytes(), key.as_bytes());
    have.len() == key.len()
        && (std::ptr::eq(have.as_ptr(), key.as_ptr()) || by_words(have, key) == Some(true))
}

/// Whether two texts of one length are the same, where that is no more than
/// sixteen bytes, which nearly every key has: their first bytes and their last,
/// in two words that overlap. `None` of longer ones. The C library's compare is
/// a call, and in this build a loop of single bytes.
#[inline(always)]
fn by_words(have: &[u8], key: &[u8]) -> Option<bool> {
    #[inline(always)]
    fn ends<const N: usize>(have: &[u8], key: &[u8]) -> bool {
        have.first_chunk::<N>() == key.first_chunk::<N>()
            && have.last_chunk::<N>() == key.last_chunk::<N>()
    }
    match have.len() {
        8..=16 => Some(ends::<8>(have, key)),
        4..=7 => Some(ends::<4>(have, key)),
        2..=3 => Some(ends::<2>(have, key)),
        0..=1 => Some(have.first() == key.first()),
        _ => None,
    }
}

/// The place of `key` among a row's keys. (A loop, and not the iterator's
/// `position`: that has many callers here, and becomes a call in each. With
/// one thing to count in it, which is eight instructions for a key that is
/// passed.)
#[inline(always)]
fn place_in(keys: &[Key], key: &str) -> Option<usize> {
    let mut at = 0;
    while let Some(k) = keys.get(at) {
        if same(k, key) {
            return Some(at);
        }
        at += 1;
    }
    None
}

/// The place of `key` in a map that is a row.
#[inline(never)]
fn place_in_row(map: &Entries, key: &str) -> Option<usize> {
    place_in(map.beside().keys(), key)
}

/// The value under `key` in a map that is a row.
#[inline(never)]
fn value_in_row<'m>(map: &'m Entries, key: &str) -> Option<&'m Value> {
    map.row().get(place_in(map.beside().keys(), key)?)
}

/// Whether a row of `at` entries takes one more, with a key of `key_len`
/// bytes: it is not full, and a key past [`SHORT`] is among its first
/// [`FEW`].
#[inline(always)]
pub(crate) fn takes(at: usize, key_len: usize) -> bool {
    at < FEW || (at < RECORD && key_len <= SHORT)
}

/// The key a map takes for `name`: the string the caller holds, or one
/// made of the text.
#[inline]
fn key_of(name: &str, held: Option<&Key>) -> Key {
    held.map_or_else(|| Text::from(name), Text::clone)
}

/// A map's entries, in insertion order, and its shape.
///
/// A map of up to [`RECORD`] keys is a row: its values one after the other
/// in one block, with no table and no hash. Its keys are those of its
/// shape, and a row that has no shape has a list of them. A key is looked
/// for by walking the keys. The entry that goes past the row, or that
/// brings a key longer than a row past its first few entries takes, moves
/// them all, in their order, into a table that is asked by the key's hash
/// (`table`, a file of its own, which says how it keeps the order and what
/// a removal costs); a map never goes back to a row but by being emptied
/// ([`Entries::clear`]). A table has no shape: a map with a shape is a row,
/// always. Nothing outside this module sees which of these a map is but by
/// that: it is read and changed through the functions here, and walked by
/// one iterator. In all of them the values lie at one step in one block.
///
/// A key is a string that is shared, never copied: the constant of the
/// script that named it, the string a script computed, or the key of
/// another map.
///
/// **What always holds of a map** ([`Entries::holds`]):
/// 1. One that has a shape keeps nothing but its values, as many as its
///    shape has keys and in their order. The keys are the shape's.
/// 2. A row that has no shape has a list with a key for each value; or no
///    list, and then no value either.
/// 3. Maps that came with the same keys may share a list. It is copied
///    before one of them changes it. A table is one map's alone.
/// 4. Each function that changes a map keeps the order of its entries, and
///    its shape true: one that adds a key at the end moves the shape along
///    the tree, one that puts a value where a key already is leaves it, and
///    anything else drops it.
/// 5. Where its values lie elsewhere than in its own block, the word with its shape says
///    so by a bit ([`word`]). What a map has beside its values changes by
///    [`Beside::becomes`], which leaves that as it is, and its values move by one function,
///    which says it. Both are [`crate::held`]'s to do, for whoever asks there.
///
/// A map's row ([`Row`]) and what it has beside it lie in one block, which its
/// holders point to ([`crate::held`]). Its layout is stated, because native code
/// finds a record's values and its shape by it ([`cig_native::block`]). There is
/// an `Entries` in such a block and nowhere else: a map that is being made is a
/// [`NewEntries`], which has a block already.
pub type Entries = Part<AMap>;

/// A map that nobody has yet but who makes it.
pub type NewEntries = New<AMap>;

/// A block that is a map's. Its row has no more than [`RECORD`] values, so its
/// numbers are short.
pub enum AMap {}

impl Kind for AMap {
    type Beside = Beside;
    type State = Cell<u16>;
    type Width = u32;

    #[inline(always)]
    fn values_moved(beside: &mut Beside) {
        beside.word_mut().moved();
    }

    fn go_together(map: &Entries) -> bool {
        map.holds()
    }
}

/// What a map has beside its row: the word that says who has its keys, or the
/// whole of it.
///
/// Which of the three it is stands here, in the map, and not behind the pointer
/// that two of them have. So whoever wants a table is there with one test and
/// one load, and a table that is changed is asked nothing about who else has it.
///
/// Each kind has the map's word in the same place ([`Word`]), which says its shape; the
/// two without a shape say [`NONE`] there. Whoever asks for the shape reads that word and
/// never which kind it is, machine code too. With `repr(u8)` a kind is laid out as a
/// C struct that begins with a byte for the kind, so a word that comes first,
/// or behind no more than three bytes, lies four bytes in.
///
/// The word says of this one map where its values lie. So this can't be copied, and it
/// isn't written over: it [becomes](Beside::becomes) something else.
#[repr(u8)]
pub enum Beside {
    /// The keys are those of the word's shape. The one of a map with no key is
    /// [`EMPTY`].
    Shape { word: Word },
    /// The map is a row with no shape, and these are its keys: one for each
    /// value. There may be no list while there is no value.
    Keys {
        /// It was made of data, and nobody asked for its shape yet.
        unasked: bool,
        word: Word,
        keys: Option<Rc<List>>,
    },
    /// The map is this table and no row.
    Table { word: Word, table: Box<Table> },
}

/// What a map can have beside its values, by itself: the same three, and nothing of where
/// the values lie.
#[derive(Clone)]
pub(crate) enum Has {
    Shape(u32),
    Keys {
        unasked: bool,
        keys: Option<Rc<List>>,
    },
    Table(Box<Table>),
}

impl Has {
    /// What a map with no key has: the root shape.
    const NEW: Has = Has::Shape(EMPTY);

    /// What a map with no key has that is made of data: no shape yet.
    const DATA: Has = Has::Keys {
        unasked: true,
        keys: None,
    };

    /// What a row with these keys has while it has no shape.
    fn of_keys(keys: Vec<Key>) -> Has {
        Has::Keys {
            unasked: false,
            keys: Some(Rc::new(List::of(keys))),
        }
    }

    fn of_table(table: Table) -> Has {
        Has::Table(Box::new(table))
    }

    /// For a block that is being made: its values lie behind its head, or whoever makes
    /// it of another says where they do.
    #[inline(always)]
    fn of_a_new_block(self) -> Beside {
        self.in_place_of(&Word::NEW)
    }

    /// For the block that has this word.
    #[inline(always)]
    fn in_place_of(self, was: &Word) -> Beside {
        match self {
            Has::Shape(shape) => Beside::Shape {
                word: was.with(shape),
            },
            Has::Keys { unasked, keys } => Beside::Keys {
                unasked,
                word: was.with(NONE),
                keys,
            },
            Has::Table(table) => Beside::Table {
                word: was.with(NONE),
                table,
            },
        }
    }
}

impl Beside {
    /// The map has this from here on. Where its values lie stays as it is.
    #[inline(always)]
    pub(crate) fn becomes(&mut self, has: Has) {
        *self = has.in_place_of(self.word());
    }

    /// A map that has a shape has this one from here on, which isn't none. `behind` says
    /// whether its values lie behind the head.
    #[inline(always)]
    pub(crate) fn goes_on_as(&mut self, to: u32, behind: bool) {
        if let Beside::Shape { word } = self {
            word.goes_on_as(to, behind);
        }
    }

    /// The same for another map. (A table is copied, its keys are shared.)
    #[inline(always)]
    fn has(&self) -> Has {
        match self {
            Beside::Shape { word } => Has::Shape(word.shape()),
            Beside::Keys { unasked, keys, .. } => Has::Keys {
                unasked: *unasked,
                keys: keys.clone(),
            },
            Beside::Table { table, .. } => Has::Table(table.clone()),
        }
    }

    /// The word that says the shape.
    #[inline(always)]
    fn word(&self) -> &Word {
        match self {
            Beside::Shape { word } | Beside::Keys { word, .. } | Beside::Table { word, .. } => word,
        }
    }

    #[inline(always)]
    fn word_mut(&mut self) -> &mut Word {
        match self {
            Beside::Shape { word } | Beside::Keys { word, .. } | Beside::Table { word, .. } => word,
        }
    }

    /// The shape, or [`NONE`].
    #[inline(always)]
    fn shape(&self) -> u32 {
        self.word().shape()
    }

    /// The keys of a map that is a row, from wherever they are; none of a
    /// table.
    #[inline(always)]
    fn keys(&self) -> &[Key] {
        match self {
            Beside::Shape { word } => keys_of(word.shape()),
            _ => self.own_keys(),
        }
    }

    /// [`Beside::keys`] where they are at hand: none for a shape that nobody
    /// asked for its keys yet, and no list is made of them.
    #[inline(always)]
    fn keys_there(&self) -> &[Key] {
        match self {
            Beside::Shape { word } => keys_at_hand(word.shape()).unwrap_or_default(),
            _ => self.own_keys(),
        }
    }

    /// The keys that no shape has.
    #[inline(always)]
    fn own_keys(&self) -> &[Key] {
        match self {
            Beside::Keys {
                keys: Some(keys), ..
            } => &keys.0,
            _ => &[],
        }
    }

    /// What a row has once somebody asked for its shape: that one's keys, where there is a
    /// shape for them, and else the same list. If there's one, whoever makes the next row with
    /// this list hears of it ([`DataKeys::were_asked`]).
    fn asked(&self) -> Has {
        let Beside::Keys { keys, .. } = self else {
            return self.has();
        };
        match shape_for(self.own_keys()) {
            NONE => Has::Keys {
                unasked: false,
                keys: keys.clone(),
            },
            shape => {
                keys.iter().for_each(|keys| keys.1.set(true));
                Has::Shape(shape)
            }
        }
    }

    /// The table of a map that is one.
    #[inline(always)]
    fn table(&self) -> Option<&Table> {
        match self {
            Beside::Table { table, .. } => Some(table),
            _ => None,
        }
    }

    /// [`Beside::table`], to be changed.
    #[inline(always)]
    pub(crate) fn table_mut(&mut self) -> Option<&mut Table> {
        match self {
            Beside::Table { table, .. } => Some(table),
            _ => None,
        }
    }

    /// The keys that no shape has, to be changed. None of a map that has a shape or is a
    /// table.
    #[inline(always)]
    pub(crate) fn own_keys_mut(&mut self) -> Option<OwnKeys<'_>> {
        match self {
            Beside::Keys { unasked, keys, .. } => Some(OwnKeys { unasked, keys }),
            _ => None,
        }
    }
}

/// The keys of a row that has no shape ([`Beside::Keys`]).
pub(crate) struct OwnKeys<'m> {
    /// Nobody asked for its shape yet.
    pub(crate) unasked: &'m mut bool,
    pub(crate) keys: &'m mut Option<Rc<List>>,
}

impl Default for Beside {
    /// What a new block has. (To a map that is there already it would say that its values
    /// lie in its block. Nobody but [`crate::held`] asks for it.)
    #[inline(always)]
    fn default() -> Beside {
        Has::NEW.of_a_new_block()
    }
}

/// The shape for a record with these keys, or [`NONE`].
#[cold]
#[inline(never)]
fn shape_for(keys: &[Key]) -> u32 {
    SHAPES.with(|tree| {
        let Ok(mut tree) = tree.try_borrow_mut() else {
            return NONE;
        };
        tree.of_record(keys.iter())
    })
}

/// The keys that maps from data came with, for who makes many of them: they share these
/// ([`Entries::came_with`]). A row takes each key in its turn ([`takes`]).
#[derive(Clone)]
pub struct DataKeys(Has);

impl DataKeys {
    /// For maps that nobody asked for their shape yet.
    pub fn of(keys: Vec<Key>) -> DataKeys {
        DataKeys(Has::Keys {
            unasked: true,
            keys: Some(Rc::new(List::of(keys))),
        })
    }

    /// What a map has beside its row that came with these. Mostly it is a shape, and that is one
    /// word to write.
    #[inline(always)]
    fn beside(&self) -> Beside {
        match self.0 {
            Has::Shape(shape) => Has::Shape(shape).of_a_new_block(),
            _ => self.0.clone().of_a_new_block(),
        }
    }

    /// Whether a shape has them, and no list.
    pub fn is_shape(&self) -> bool {
        matches!(self.0, Has::Shape(_))
    }

    /// How many keys the maps that came with these got afterwards, when they had no room for
    /// them. It's known of those with a shape.
    pub fn more(&self) -> usize {
        match self.0 {
            Has::Shape(shape) => more_behind(shape),
            _ => 0,
        }
    }

    /// Whether somebody asked a map that came with these for its shape, and it got one: a script
    /// read a field of it by a name, and will do so with the next one.
    #[inline(always)]
    pub fn were_asked(&self) -> bool {
        match &self.0 {
            Has::Keys {
                keys: Some(keys), ..
            } => keys.1.get(),
            _ => false,
        }
    }

    /// The same keys for maps that were asked ([`Entries::read_by_name`]).
    pub fn asked(&self) -> DataKeys {
        DataKeys(self.beside().asked())
    }
}

/// The keys of a row that has no shape. Maps that came with the same keys share
/// one list, which keeps whether one of them has got a shape for them since
/// ([`DataKeys::were_asked`]).
pub struct List(Vec<Key>, Cell<bool>);

impl List {
    fn of(keys: Vec<Key>) -> List {
        List(keys, Cell::new(false))
    }
}

impl Clone for List {
    /// A list that maps share is copied where one of them is about to change
    /// its keys, most likely by one more: there is room for that.
    fn clone(&self) -> List {
        let mut copy = Vec::with_capacity(self.0.len() + 1);
        copy.extend_from_slice(&self.0);
        List::of(copy)
    }
}

// What native code is compiled against, as far as it is decided here: a map's
// shape lies four bytes into what the map has beside its row, whichever kind that
// is ([`Beside::shape`] is asked for each by a test), and a row is values and
// nothing between them.
#[cfg(target_pointer_width = "64")]
const _: () = {
    use cig_native::block;
    assert!(STEP == block::ENTRY);
    assert!(block::ENTRY_VALUE == 0);
};

impl Entries {
    /// No entries: the root shape.
    #[allow(clippy::new_ret_no_self)]
    pub fn new() -> NewEntries {
        NewEntries::with_room(0)
    }

    /// Whether what always holds of a map holds of this one. Asked where a map
    /// was changed, in a build that checks.
    pub(crate) fn holds(&self) -> bool {
        let (row, word) = (self.row().len(), self.beside().word());
        let keys = match self.beside() {
            Beside::Shape { .. } if word.shape() == EMPTY => row == 0,
            Beside::Shape { .. } => {
                row > 0 && SHAPES.with(|tree| tree.borrow().up(word.shape()).count()) == row
            }
            Beside::Keys { .. } => word.shape() == NONE && self.beside().own_keys().len() == row,
            Beside::Table { .. } => word.shape() == NONE && row == 0,
        };
        // Values that lie elsewhere and nothing that says so: machine code would read what
        // they left in the block. (The other way round it would only take longer.)
        let told = word.is_elsewhere() || self.row().lies_behind();
        keys && row <= RECORD && told
    }

    /// Whether the word says that the values lie elsewhere: for the tests of who else reads
    /// it.
    #[cfg(test)]
    pub(crate) fn is_elsewhere(&self) -> bool {
        self.beside().word().is_elsewhere()
    }

    /// The table of a map that is one.
    #[inline(always)]
    fn table(&self) -> Option<&Table> {
        self.beside().table()
    }

    /// No entries, with room for `n` in the map's own block. Room for more
    /// than a row holds makes the table at once, and so a map with no shape.
    #[inline(always)]
    pub fn with_capacity(n: usize) -> NewEntries {
        if n > RECORD {
            return Entries::table_of(n);
        }
        NewEntries::with_room(n)
    }

    /// The map of a literal with `n` entries, which are put into it next. One that is
    /// written with none, `{}`, is mostly about to get some, and has room for
    /// [`FIRST`].
    #[inline(always)]
    pub fn of_literal(n: usize) -> NewEntries {
        Entries::with_capacity(if n == 0 { FIRST } else { n })
    }

    #[cold]
    #[inline(never)]
    fn table_of(n: usize) -> NewEntries {
        let mut made = Entries::new();
        made.now_has(Has::of_table(Table::with_capacity(n)));
        made
    }

    /// The room a row has, and `None` of a table: for tests outside
    /// this module, which see nothing else of a map's store.
    #[cfg(test)]
    pub(crate) fn row_room(&self) -> Option<usize> {
        self.table().is_none().then(|| self.row().capacity())
    }

    /// Whether this map and `other` share one list of keys: for the same tests.
    #[cfg(test)]
    pub(crate) fn shares_keys_with(&self, other: &Entries) -> bool {
        let list = |map: &Entries| match map.beside() {
            Beside::Keys { keys, .. } => keys.clone(),
            _ => None,
        };
        let both = list(self).zip(list(other));
        both.is_some_and(|(own, others)| Rc::ptr_eq(&own, &others))
    }

    /// No entries and no shape, with room for `n`: for a map the runtime
    /// makes of data (a row read from a file, a result's fields), whose
    /// keys ask the tree nothing while they are put. It gets its shape when
    /// somebody asks ([`Entries::read_by_name`]). One left empty has none
    /// either; [`Entries::clear`] makes it the new map a script's `{}` is.
    pub fn unshaped(n: usize) -> NewEntries {
        let mut made = Entries::with_capacity(n);
        if let Beside::Shape { .. } = made.beside() {
            made.now_has(Has::DATA);
        }
        made
    }

    /// Make a new map one of [`Entries::unshaped`]: for a map that is made where
    /// it will lie.
    #[inline]
    pub fn for_data(&mut self, n: usize) {
        if n > RECORD {
            self.now_has(Has::of_table(Table::with_capacity(n)));
        } else {
            self.room_for_values(n);
            self.now_has(Has::DATA);
        }
    }

    /// The map's shape, or [`NONE`].
    #[inline(always)]
    pub fn shape(&self) -> u32 {
        self.beside().shape()
    }

    /// Whether this map has the shape that a site keeps of the last map it met, which is
    /// [`NONE`] if it met none ([`Word::is`]).
    #[inline(always)]
    pub fn has_met_shape(&self, met: u32) -> bool {
        self.beside().word().is(met)
    }

    /// Whether this map is a row, and no table.
    #[inline(always)]
    pub(crate) fn is_row(&self) -> bool {
        self.table().is_none()
    }

    /// Whether this map came with data and nobody asked for its shape yet. The
    /// fast ways to a field leave such a one to the general way, which asks. (A
    /// table is none: it would never get a shape.)
    #[inline(always)]
    pub fn is_unasked(&self) -> bool {
        matches!(self.beside(), Beside::Keys { unasked: true, .. })
    }

    /// A script reads a field of this map by a name it wrote, or is about to. A map
    /// from data that nobody asked before gets its shape, if there is one for it:
    /// this one and the next with these keys are read by the place.
    #[inline]
    pub fn read_by_name(&mut self) {
        if self.is_unasked() {
            // The values stay where they lie: native code may have the first one's address.
            self.now_has(self.beside().asked());
            debug_assert!(self.holds());
        }
    }

    /// A map from data that came with these keys, and with `values` under them, one for each:
    /// it is the block that they were put together in.
    #[inline(always)]
    pub fn came_with(keys: &DataKeys, values: New<crate::value::AList>) -> NewEntries {
        values.becomes(keys.beside())
    }

    /// This map was read from data and has the keys of `like`, in the same order:
    /// it has that one's shape, or its list of keys.
    pub fn repeats(&mut self, like: &Entries) {
        debug_assert!(self.keys().eq(like.keys()));
        // The values of two rows lie as they did, whoever has the keys.
        if self.table().is_none() && like.table().is_none() {
            self.now_has(like.beside().has());
            debug_assert!(self.holds());
            return;
        }
        let values = match self.table_mut() {
            None => self.take_values(),
            Some(many) => {
                let entries = many.iter_mut();
                let values = entries.map(|(_, v)| std::mem::replace(v, Value::Null));
                values.collect()
            }
        };
        self.fill_like(like, values);
    }

    /// Give a new map the first keys of `like` in their places, shared, and
    /// `values` under them. Where these are all of its keys, the map has the
    /// shape `like` has, or its list of keys; a table is copied. Where they
    /// are fewer, the map is one from data that has those keys.
    pub fn fill_like(&mut self, like: &Entries, values: Vec<Value>) {
        debug_assert!(self.row().is_empty() && values.len() <= like.len());
        let fewer = values.len() < like.len();
        match like.beside() {
            Beside::Table { table, .. } if fewer => {
                self.now_has(Has::DATA);
                for ((key, _), value) in table.iter().zip(values) {
                    self.push_new(Text::clone(key), value);
                }
            }
            Beside::Table { table, .. } => {
                let mut copy = Table::clone(table);
                for ((_, slot), value) in copy.iter_mut().zip(values) {
                    *slot = value;
                }
                self.now_has(Has::of_table(copy));
            }
            theirs if fewer => {
                let mut keys = Vec::with_capacity(values.capacity());
                keys.extend(theirs.keys().iter().take(values.len()).cloned());
                self.now_has(Has::Keys {
                    unasked: true,
                    keys: Some(Rc::new(List::of(keys))),
                });
                self.put_values(values);
            }
            theirs => {
                self.now_has(theirs.has());
                self.put_values(values);
            }
        }
        debug_assert!(self.holds());
    }

    /// Give a new map the entries of a literal whose shape is known, `to`:
    /// `fill` puts its values down, one for each key of the shape and in
    /// their order. The tree is asked nothing and no key is looked at. Where
    /// `fill` gives up, so does this, and the map has no entry.
    #[inline(always)]
    pub fn fill_known(
        &mut self,
        to: u32,
        fill: impl FnOnce(&mut Entries) -> Option<()>,
    ) -> Option<()> {
        debug_assert!(self.row().is_empty() && self.shape() == EMPTY);
        if fill(self).is_none() {
            self.clear_values();
            return None;
        }
        self.goes_on_as(to);
        Some(())
    }

    /// The shape of a map that has one is `to` from here on: its row got the
    /// values that go with it.
    #[inline(always)]
    fn goes_on_as(&mut self, to: u32) {
        self.has_shape(to);
        debug_assert!(self.shape() == to && self.holds());
    }

    /// The map gets one more key, the last of `to`, and `value` under it. Its shape is the one
    /// that `to` was made of ([`before`]), so it doesn't have that key.
    #[inline(always)]
    pub(crate) fn goes_on_with(&mut self, value: Value, to: u32) {
        debug_assert!(self.shape() != NONE && self.shape() == before(to));
        if let Err(value) = self.push_value_in_room(value) {
            self.goes_elsewhere_with(value, to);
        }
        self.goes_on_as(to);
    }

    /// The same where there is no room for `value`. If the block has had exactly the values that
    /// the map came with, the map's shape says from here on what it went on to: whoever makes
    /// more maps of that shape can leave room ([`DataKeys::more`]). A map that grew before has
    /// its values elsewhere, and an empty one never had room. They say nothing, and their
    /// scripts pay nothing: an object that is made field by field comes here twice.
    #[cold]
    #[inline(never)]
    fn goes_elsewhere_with(&mut self, value: Value, to: u32) {
        let row = self.row();
        if row.lies_behind() && !row.is_empty() {
            was_full(self.shape(), to);
        }
        self.push_value_with_more_room(value);
    }

    /// How many entries.
    #[inline(always)]
    pub fn len(&self) -> usize {
        match self.table() {
            None => self.row().len(),
            Some(many) => many.len(),
        }
    }

    /// No entries?
    #[inline(always)]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The place of `key`: a row's keys are walked, a table asked by the
    /// key's hash. The question which of the two is part of the caller, and
    /// each of the two is a function of its own, so the fast loop holds
    /// no loop over keys. A shape's keys are asked for as a list
    /// ([`keys_of`]): a script that computes one key computes another.
    ///
    /// A place is where the entry lies among the map's entries. In a row,
    /// and in a table nothing was removed from, that is its number among
    /// them; a table that had a key removed counts the gap the key left
    /// until its gaps are closed up, so a place is good for
    /// [`Entries::get_index`] at once and is no count of anything.
    #[inline(always)]
    pub fn get_index_of(&self, key: &str) -> Option<usize> {
        match self.table() {
            None => place_in_row(self, key),
            Some(many) => many.get_index_of(key),
        }
    }

    /// The place of the field `name`: what [`Entries::get_index_of`] says,
    /// for an instruction that names the field and keeps what it is told, so
    /// that it asks once for each shape it meets. The tree answers, a step for
    /// each key, and no list is made of them; one that is there is walked. Who
    /// keeps nothing asks [`Entries::get`]. (That a shape lacks a key is kept
    /// nowhere: an instruction that names such a one comes here each time. What
    /// it does without the field asks for the list, so there is one by then.)
    #[inline]
    pub fn find_field(&self, name: &str) -> Option<usize> {
        match (self.beside(), self.shape()) {
            (Beside::Shape { .. }, EMPTY) => None,
            (Beside::Shape { .. }, shape) => match keys_at_hand(shape) {
                Some(keys) => place_in(keys, name),
                None => place_in_shape(shape, name, self.row().len()),
            },
            _ => self.get_index_of(name),
        }
    }

    /// The value of the field `name`, found as [`Entries::find_field`] finds
    /// its place: for who has no use for that. Called, not inlined.
    #[inline(never)]
    pub fn find_value(&self, name: &str) -> Option<&Value> {
        self.value_at(self.find_field(name)?)
    }

    /// What lies under `name`, the name of one of a map's methods: a function there is
    /// called in the method's place. A table that was never given a key of such a name isn't
    /// looked through.
    #[inline]
    pub fn under_a_methods_name(&self, name: &str) -> Option<&Value> {
        match self.table() {
            Some(many) if !many.has_a_methods_name() => None,
            _ => self.find_value(name),
        }
    }

    /// The value under `key`, looked for as [`Entries::get_index_of`] does.
    /// Called, not inlined: the VM's loop has one call for this and no
    /// question, which leaves it its registers. There is nothing here but the
    /// way on to one of two functions, so that it is two jumps and saves no
    /// register itself.
    #[inline(never)]
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self.table() {
            None => value_in_row(self, key),
            Some(many) => many.get(key),
        }
    }

    /// [`Entries::get`] where it's asked: for machine code's one question ([`Held::lies_under`]).
    ///
    /// [`Held::lies_under`]: crate::held::Held::lies_under
    #[inline(always)]
    pub fn get_here(&self, key: &str) -> Option<&Value> {
        match self.table() {
            None => value_in_row(self, key),
            Some(many) => many.get(key),
        }
    }

    /// The same for whoever puts the key in where it isn't found ([`Entries::place_or_put`]), and
    /// looks for it once more to do that. So a table is asked with one look. Otherwise this gives
    /// what the second look wants to know: the key's hash, or zero where nobody knows it.
    #[inline(always)]
    pub fn get_at_once(&self, key: &str) -> Result<&Value, u64> {
        match self.table() {
            None => value_in_row(self, key).ok_or(table::UNKNOWN),
            Some(many) => many.get_at_once(key),
        }
    }

    /// Is there a `key`?
    #[inline(always)]
    pub fn contains_key(&self, key: &str) -> bool {
        self.get_index_of(key).is_some()
    }

    /// The entry at the place `index`. None past the end, and none at a place
    /// a removed key left.
    #[inline(always)]
    pub fn get_index(&self, index: usize) -> Option<(&Key, &Value)> {
        match self.table() {
            None => {
                let value = self.row().get(index)?;
                Some((self.beside().keys().get(index)?, value))
            }
            Some(many) => many.get_index(index),
        }
    }

    /// The first entry at the place `index` or behind it, and its place: for a walk
    /// that stops in between and goes on later. A place that a removed key left has
    /// no entry, and is no end ([`Entries::get_index_of`]).
    #[inline]
    pub fn entry_from(&self, index: usize) -> Option<(usize, &Key, &Value)> {
        match self.table() {
            // Past a row's end nobody asks for the keys.
            None => {
                let value = self.row().get(index)?;
                Some((index, self.beside().keys().get(index)?, value))
            }
            Some(many) => many.entry_from(index),
        }
    }

    /// The value of [`Entries::get_index`]: for a caller that has no use for
    /// the key, and then nobody asks which it is. In a row that is one check of
    /// the index, and whether the map is a table is asked only where the row has
    /// no such place.
    #[inline(always)]
    pub fn value_at(&self, index: usize) -> Option<&Value> {
        match self.row().get(index) {
            Some(value) => Some(value),
            None => Some(self.table()?.get_index(index)?.1),
        }
    }

    /// [`Entries::value_at`], to change the value in place.
    #[inline(always)]
    pub fn value_at_mut(&mut self, index: usize) -> Option<&mut Value> {
        if index < self.row().len() {
            return self.field_mut(index);
        }
        Some(self.table_mut()?.get_index_mut(index)?.1)
    }

    /// The value at the place `index` of a map that has no shape, if the key
    /// there is `key` for all that can be told at a glance ([`glance`]): for a
    /// caller that kept where it last found the key, and looks for it where this
    /// says nothing. A table is asked once for both, the key and the value, and
    /// nothing is called.
    #[inline(always)]
    pub fn value_if(&self, index: usize, key: &Key) -> Option<&Value> {
        let (have, value) = match self.beside() {
            Beside::Table { table, .. } => table.get_index(index)?,
            beside => (beside.own_keys().get(index)?, self.row().get(index)?),
        };
        glance(have, key).then_some(value)
    }

    /// [`Entries::value_if`], to change the value in place.
    #[inline(always)]
    pub fn value_mut_if(&mut self, index: usize, key: &Key) -> Option<&mut Value> {
        let (have, value) = match self.is_row() {
            false => self.table_mut()?.get_index_mut(index)?,
            true => {
                let (beside, values) = self.beside_and_values();
                (beside.own_keys().get(index)?, values.get_mut(index)?)
            }
        };
        glance(have, key).then_some(value)
    }

    /// The value at `index` of a map that has a shape, which is a row:
    /// one check of the index and nothing of the table. `None` past the
    /// row's end, and so for every table: a caller that has no shape to
    /// go by asks [`Entries::value_at`].
    #[inline(always)]
    pub fn field(&self, index: usize) -> Option<&Value> {
        self.row().get(index)
    }

    /// [`Entries::field`], to change the value in place.
    #[inline(always)]
    pub fn field_mut(&mut self, index: usize) -> Option<&mut Value> {
        self.beside_and_values().1.get_mut(index)
    }

    /// The first entry.
    pub fn first(&self) -> Option<(&Key, &Value)> {
        match self.table() {
            None => self.get_index(0),
            Some(many) => many.first(),
        }
    }

    /// The last entry.
    pub fn last(&self) -> Option<(&Key, &Value)> {
        match self.table() {
            None => self.get_index(self.row().len().checked_sub(1)?),
            Some(many) => many.last(),
        }
    }

    /// `map[key] = value`: the value that was there, if the key was.
    /// A new key goes at the end, and the shape follows the tree where
    /// it already leads there; it makes no shape. Where there is no shape
    /// for the map any more, it keeps `key` itself.
    pub fn insert(&mut self, key: Key, value: Value) -> Option<Value> {
        self.put(key, value).1
    }

    /// [`Entries::insert`], with the entry's place.
    pub fn insert_full(&mut self, key: Key, value: Value) -> (usize, Option<Value>) {
        self.put(key, value)
    }

    /// `map.name = value` for a key the script names itself (a literal's
    /// key, a field assigned by name): as [`Entries::insert`], and a new
    /// key makes its shape where the tree has none for it yet. A name
    /// the caller holds as a string is shared ([`Named`]).
    #[inline]
    pub fn add_field<N: Named + ?Sized>(&mut self, name: &N, value: Value) -> Option<Value> {
        self.add(name.text(), name.held(), value)
    }

    /// `map.name = value` for a key a map of this shape does not hold,
    /// by a caller that added it to a map of this shape before and kept
    /// the shape that map had after, `to`: the tree is not asked again,
    /// and the map is not looked through. The value goes at the end, and
    /// the key is the last of `to`. `to` must be what
    /// [`Entries::add_field`] gave for this shape and this key: a key
    /// the map holds already is not put over, it is there twice. Where
    /// the entry makes the map a table there is no shape, whatever `to`.
    #[inline]
    pub fn add_known<N: Named + ?Sized>(&mut self, name: &N, value: Value, to: u32) {
        debug_assert!(self.find_field(name.text()).is_none());
        let shaped = matches!(self.beside(), Beside::Shape { .. });
        if shaped && takes(self.row().len(), name.text().len()) {
            self.goes_on_with(value, to);
        } else {
            self.push_new(key_of(name.text(), name.held()), value);
        }
    }

    fn put(&mut self, key: Key, value: Value) -> (usize, Option<Value>) {
        // A table: one hash finds the key or its place.
        if let Some(many) = self.table_mut() {
            return many.insert_full(key, value);
        }
        if let Some((at, slot)) = self.slot_there(&key) {
            return (at, Some(std::mem::replace(slot, value)));
        }
        match self.shape() {
            NONE => (self.push_new(key, value), None),
            _ => self.give::<false>(&key, Some(&key), value),
        }
    }

    /// `map[key] = value` for a caller that holds the key and goes on
    /// holding it: as [`Entries::insert`], the value that was there if
    /// the key was. A key that is there is found in one walk or by one
    /// hash, and the string is shared only where the key is new. Called,
    /// not inlined: the loops that store by a key hold nothing of a map's
    /// inside. The question which of the two it is stands by itself, as in
    /// [`Entries::get`]: what a row has to do takes registers that a table's
    /// caller would save for nothing.
    #[inline(never)]
    pub fn set(&mut self, key: &Key, value: Value) -> Option<Value> {
        match self.table_mut() {
            Some(table) => table.set(key, value),
            None => self.set_in_row(key, value),
        }
    }

    /// The place of `key`, which has `first` there from now on if it isn't in the map yet: one
    /// search for both. `hash` is what [`Entries::get_at_once`] said of the key just before, or
    /// zero.
    #[inline]
    pub fn place_or_put(&mut self, key: &Key, hash: u64, first: Value) -> usize {
        if let Some(table) = self.table_mut() {
            return table.place_or_put(key, hash, first);
        }
        match self.get_index_of(key) {
            Some(place) => place,
            None => self.insert_full(Text::clone(key), first).0,
        }
    }

    /// Whether the map is a table: it had more keys once than a row takes.
    #[inline(always)]
    pub fn is_table(&self) -> bool {
        self.table().is_some()
    }

    /// Whether a method's name may be a key here. A table knows it of itself; a row has to be
    /// looked through ([`Entries::under_a_methods_name`]).
    #[inline(always)]
    pub fn may_have_a_methods_name(&self) -> bool {
        self.table().is_none_or(Table::has_a_methods_name)
    }

    /// [`Entries::set`] for a map that is a row.
    #[inline(never)]
    fn set_in_row(&mut self, key: &Key, value: Value) -> Option<Value> {
        if let Some((_, slot)) = self.slot_there(key) {
            return Some(std::mem::replace(slot, value));
        }
        if self.shape() != NONE {
            return self.give::<false>(key, Some(key), value).1;
        }
        self.push_new(Text::clone(key), value);
        None
    }

    /// The place of `key` and its value to put over, where the row's keys are
    /// at hand: its own, or its shape's when somebody asked for them before. A
    /// key that a script computes was mostly read before it is written. For any
    /// other the tree is asked ([`Entries::give`]).
    #[inline(always)]
    fn slot_there(&mut self, key: &str) -> Option<(usize, &mut Value)> {
        let at = place_in(self.beside().keys_there(), key)?;
        Some((at, self.field_mut(at)?))
    }

    fn add(&mut self, name: &str, held: Option<&Key>, value: Value) -> Option<Value> {
        if self.shape() != NONE {
            return self.give::<true>(name, held, value).1;
        }
        if let Some(many) = self.table_mut() {
            return match held {
                Some(key) => many.insert(Text::clone(key), value),
                None => match many.get_mut(name) {
                    Some(slot) => Some(std::mem::replace(slot, value)),
                    None => many.insert(Text::from(name), value),
                },
            };
        }
        if let Some(slot) = self.slot_in_row(name) {
            return Some(std::mem::replace(slot, value));
        }
        self.push_new(key_of(name, held), value);
        None
    }

    /// `name` under `value` in a map that has a shape: the entry's place, and
    /// the value that was there. The tree says all there is to know, and most
    /// keys that come here are new ones of a record that is being made. So
    /// the map is not looked through for them ([`child`]).
    fn give<const MAKE: bool>(
        &mut self,
        name: &str,
        held: Option<&Key>,
        value: Value,
    ) -> (usize, Option<Value>) {
        let len = self.row().len();
        match child::<MAKE>(self.shape(), name, held, len) {
            Given::Had(at) => {
                // Whoever writes under a key that he has worked out, and that's there, does it
                // again. With the shape's keys in a list the next write doesn't ask the tree
                // ([`Entries::slot_there`]).
                if !MAKE {
                    keys_of(self.shape());
                }
                let slot = self.field_mut(at);
                (at, slot.map(|slot| std::mem::replace(slot, value)))
            }
            Given::New(NONE) => (self.push_new(key_of(name, held), value), None),
            Given::New(to) => {
                self.goes_on_with(value, to);
                (len, None)
            }
        }
    }

    /// A key the map does not hold and there is no shape with, put at its
    /// end: its place. A map that had a shape until here takes the shape's
    /// keys as its own, in a list with as much room as the row has, and with
    /// room for a dictionary's first few.
    fn push_new(&mut self, key: Key, value: Value) -> usize {
        // A table's row is empty, and takes any key.
        let at = self.row().len();
        if !takes(at, key.len()) {
            return self.push_past_row(key, value);
        }
        if let Some(table) = self.table_mut() {
            return table.insert_full(key, value).0;
        }
        self.push_value(value);
        let room = self.row().capacity().max(FEW);
        match self.own_keys_mut() {
            Some(OwnKeys { keys, .. }) => {
                let list = || Rc::new(List::of(Vec::with_capacity(room)));
                Rc::make_mut(keys.get_or_insert_with(list)).0.push(key);
            }
            None => {
                let mut keys = keys_with_room(self.shape(), room);
                keys.push(key);
                self.now_has(Has::of_keys(keys));
            }
        }
        debug_assert!(self.holds());
        at
    }

    /// [`Entries::push_new`] for the entry a row does not take (the one past
    /// [`RECORD`], or a long key past [`FEW`]), which makes the map a table:
    /// the row's entries go into it in their order, `key` after them, and the
    /// map has no shape from then on.
    #[inline(never)]
    fn push_past_row(&mut self, key: Key, value: Value) -> usize {
        let (beside, row) = self.let_go();
        let keys = match beside {
            Beside::Keys {
                keys: Some(keys), ..
            } => Rc::unwrap_or_clone(keys).0,
            beside => keys_with_room(beside.shape(), row.len()),
        };
        let mut many = Table::with_capacity(SPILL.max(row.len() + 1));
        // A row's keys differ, and `key` is none of them.
        for (k, v) in keys.into_iter().zip(row) {
            many.push_new(k, v);
        }
        let at = many.push_new(key, value);
        self.now_has(Has::of_table(many));
        debug_assert!(self.holds());
        at
    }

    /// The value under `key`, to change it in place.
    #[inline(always)]
    pub fn get_mut(&mut self, key: &str) -> Option<&mut Value> {
        match self.is_row() {
            false => self.table_mut()?.get_mut(key),
            true => self.slot_in_row(key),
        }
    }

    #[inline(never)]
    fn slot_in_row(&mut self, key: &str) -> Option<&mut Value> {
        let at = place_in(self.beside().keys(), key)?;
        self.field_mut(at)
    }

    /// The entry at `index`, its value to change in place.
    #[inline(always)]
    pub fn get_index_mut(&mut self, index: usize) -> Option<(&Key, &mut Value)> {
        if !self.is_row() {
            return self.table_mut()?.get_index_mut(index);
        }
        let (beside, values) = self.beside_and_values();
        Some((beside.keys().get(index)?, values.get_mut(index)?))
    }

    /// Every entry, first to last.
    #[inline]
    pub fn iter(&self) -> Iter<'_> {
        Iter {
            keys: self.beside().keys().iter(),
            row: self.row().iter(),
            many: self.table().map(|many| many.iter()),
        }
    }

    /// The keys of a row, first to last, as they lie: one list for all maps of a shape, and
    /// one for all that came with the same data. `None` for a table.
    #[inline]
    pub(crate) fn row_keys(&self) -> Option<&[Key]> {
        match self.table() {
            Some(_) => None,
            None => self.beside().keys().get(..self.row().len()),
        }
    }

    /// The keys of a row ([`Entries::row_keys`]), and the value under each.
    #[inline]
    pub(crate) fn as_row(&self) -> Option<(&[Key], &[Value])> {
        Some((self.row_keys()?, self.row()))
    }

    /// Every key, first to last.
    #[inline]
    pub fn keys(&self) -> Keys<'_> {
        Keys {
            row: self.beside().keys().iter(),
            many: self.table().map(|many| many.iter()),
        }
    }

    /// Every value, first to last. Nobody asks for the keys.
    #[inline]
    pub fn values(&self) -> Values<'_> {
        Values {
            row: self.row().iter(),
            many: self.table().map(|many| many.iter()),
        }
    }

    /// Every entry, its value to change in place.
    #[inline]
    pub fn iter_mut(&mut self) -> IterMut<'_> {
        if !self.is_row() {
            return IterMut {
                keys: [].iter(),
                row: [].iter_mut(),
                many: self.table_mut().map(|many| many.iter_mut()),
            };
        }
        let (beside, values) = self.beside_and_values();
        IterMut {
            keys: beside.keys().iter(),
            row: values.iter_mut(),
            many: None,
        }
    }

    /// The shape of a record and its first field's value, which the others
    /// follow at one [`STEP`] each: what machine code finds a field by.
    /// `None` for a map with no shape or no entry. A map with a shape is a
    /// row, so nothing but the row is looked at: machine code asks this at
    /// every turn of a loop over records.
    #[inline(always)]
    pub(crate) fn record_mut(&mut self) -> Option<(u32, &mut Value)> {
        let shape = self.shape();
        if shape == NONE {
            return None;
        }
        self.field_mut(0).map(|first| (shape, first))
    }

    /// Every value, to change in place. Nobody asks for the keys.
    #[inline]
    pub fn values_mut(&mut self) -> ValuesMut<'_> {
        if !self.is_row() {
            return ValuesMut {
                row: [].iter_mut(),
                many: self.table_mut().map(|many| many.iter_mut()),
            };
        }
        ValuesMut {
            row: self.beside_and_values().1.iter_mut(),
            many: None,
        }
    }

    /// A map with this one's keys in their places, shared, and at each
    /// place the value `value` gives for it: a row of a table that
    /// repeats its header. The same keys in the same order have the
    /// same shape, so the new map has this one's, or its list of keys
    /// ([`Entries::fill_like`]); no key is looked for and none is hashed.
    pub fn like(&self, mut value: impl FnMut(usize) -> Value) -> NewEntries {
        if self.table().is_some() {
            let mut made = Entries::new();
            made.fill_like(self, (0..self.len()).map(value).collect());
            return made;
        }
        let len = self.row().len();
        let mut made = NewEntries::with_room(len);
        let _ = made.fill_values(len, |at| Some(value(at)));
        made.now_has(self.beside().has());
        debug_assert!(made.holds());
        made
    }

    /// The same entries in a map of its own. They have the same shape, and where
    /// they have none, one list of keys. A table is copied; its keys are shared.
    pub fn copied(&self) -> NewEntries {
        let len = self.row().len();
        let mut made = NewEntries::with_room(len);
        let _ = made.fill_values(len, |at| self.row().get(at).map(|v| v.copy()));
        made.now_has(self.beside().has());
        made
    }

    /// Everything that `other` has, over what is here under the same keys: `m.merge(other)`.
    ///
    /// It makes no shape, as [`Entries::insert`] makes none: `other` may be data, and that has its
    /// limits ([`OF_DATA`]). But a record that gets the keys of another is a record still. So where
    /// the tree doesn't lead yet it asks for its shape when a script reads a field of it by a
    /// name, as a map from data does, and the next one that is made like it has the shape from the
    /// start.
    pub fn takes_in(&mut self, other: &Entries) {
        let is_record = self.shape() != NONE || self.is_unasked();
        for (key, value) in other.iter() {
            self.insert(key.clone(), value.clone());
        }
        if let Some(OwnKeys { unasked, .. }) = self.own_keys_mut().filter(|_| is_record) {
            *unasked = true;
        }
    }

    /// Take `key` out: no shape after. The entries after it keep their
    /// order; in a row they move up, and in a table they stay where they
    /// lie, so that taking a key out of a large map costs what it costs
    /// to take one out of a small one.
    pub fn shift_remove(&mut self, key: &str) -> Option<Value> {
        if let Some(many) = self.table_mut() {
            return many.remove(key);
        }
        let at = self.find_field(key)?;
        let room = self.row().capacity();
        match self.own_keys_mut() {
            Some(OwnKeys {
                unasked,
                keys: Some(keys),
            }) => {
                Rc::make_mut(keys).0.remove(at);
                *unasked = false;
            }
            _ => {
                let mut keys = keys_with_room(self.shape(), room);
                keys.remove(at);
                self.now_has(Has::of_keys(keys));
            }
        }
        let gone = self.remove_value(at);
        debug_assert!(self.holds());
        Some(gone)
    }

    /// No entries: the root shape again, and a row again.
    pub fn clear(&mut self) {
        self.clear_values();
        self.now_has(Has::NEW);
    }

    /// Give up the shape: for a caller that changes the map in a way
    /// its shape should not follow. The entries are as they were, and from
    /// there on the map is one from data.
    pub fn reshape(&mut self) -> &mut Entries {
        // More keys come, mostly: the room the row has when it takes them.
        let room = self.row().capacity().max(2 * self.row().len());
        if let Some(OwnKeys { unasked, .. }) = self.own_keys_mut() {
            *unasked = true;
        } else if self.is_row() {
            let keys = keys_with_room(self.shape(), room);
            self.now_has(Has::Keys {
                unasked: true,
                keys: Some(Rc::new(List::of(keys))),
            });
        }
        debug_assert!(self.holds());
        self
    }

    /// The entries as a map by `String`, the map left with none: each key is
    /// copied. For a caller outside the runtime that wants a map of its
    /// own; inside it a map is walked ([`Entries::iter`]).
    pub fn into_inner(&mut self) -> IndexMap<String, Value> {
        let mut out = IndexMap::with_capacity(self.len());
        let (beside, row) = self.let_go();
        out.extend(beside.keys().iter().map(|k| k.to_string()).zip(row));
        if let Beside::Table { table, .. } = beside {
            out.extend(table.into_entries().map(|(k, v)| (k.to_string(), v)));
        }
        out
    }
}

impl Clone for NewEntries {
    fn clone(&self) -> NewEntries {
        self.copied()
    }
}

impl From<IndexMap<String, Value>> for NewEntries {
    /// Entries made elsewhere: an empty map has the root shape, any
    /// other none (its keys did not come through the tree). Each key is
    /// copied into a string the map holds.
    fn from(map: IndexMap<String, Value>) -> NewEntries {
        if map.is_empty() {
            return Entries::new();
        }
        // A row where a row would have taken each key in its turn. The keys of
        // a map differ: none is looked for.
        let is_row = map.len() <= RECORD && map.keys().skip(FEW).all(|k| k.len() <= SHORT);
        let mut out = NewEntries::with_room(if is_row { map.len() } else { 0 });
        if is_row {
            let mut keys = Vec::with_capacity(map.len());
            for (k, v) in map {
                keys.push(Key::from(k));
                out.push_value(v);
            }
            out.now_has(Has::of_keys(keys));
        } else {
            let mut many = Table::with_capacity(map.len().max(RECORD + 1));
            for (k, v) in map {
                many.push_new(Key::from(k), v);
            }
            out.now_has(Has::of_table(many));
        }
        out.reshape();
        out
    }
}

impl Extend<(Key, Value)> for Entries {
    /// Each entry as [`Entries::insert`] puts it.
    fn extend<I: IntoIterator<Item = (Key, Value)>>(&mut self, entries: I) {
        for (key, value) in entries {
            self.insert(key, value);
        }
    }
}

impl FromIterator<(Key, Value)> for NewEntries {
    /// Each entry as [`Entries::insert`] puts it into an empty map.
    fn from_iter<I: IntoIterator<Item = (Key, Value)>>(entries: I) -> NewEntries {
        let entries = entries.into_iter();
        let mut out = Entries::with_capacity(entries.size_hint().0.min(RECORD));
        out.extend(entries);
        out
    }
}

impl<'a> IntoIterator for &'a Entries {
    type Item = (&'a Key, &'a Value);
    type IntoIter = Iter<'a>;

    fn into_iter(self) -> Iter<'a> {
        self.iter()
    }
}

/// A walk of a map's entries, first to last. A row is walked as the two
/// slices it is, its keys and its values side by side; the table is asked
/// only where the row has ended.
#[derive(Clone)]
pub struct Iter<'a> {
    keys: std::slice::Iter<'a, Key>,
    row: std::slice::Iter<'a, Value>,
    many: Option<table::Iter<'a>>,
}

impl<'a> Iterator for Iter<'a> {
    type Item = (&'a Key, &'a Value);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        match self.row.next() {
            Some(value) => Some((self.keys.next()?, value)),
            None => self.many.as_mut()?.next(),
        }
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        let n = self.len();
        (n, Some(n))
    }

    #[inline]
    fn fold<B, F: FnMut(B, Self::Item) -> B>(self, init: B, mut f: F) -> B {
        let acc = self.keys.zip(self.row).fold(init, &mut f);
        match self.many {
            Some(many) => many.fold(acc, f),
            None => acc,
        }
    }
}

impl ExactSizeIterator for Iter<'_> {
    #[inline]
    fn len(&self) -> usize {
        self.row.len() + self.many.as_ref().map_or(0, ExactSizeIterator::len)
    }
}

impl DoubleEndedIterator for Iter<'_> {
    #[inline]
    fn next_back(&mut self) -> Option<Self::Item> {
        // One of the two is empty, so either may be asked first.
        match self.row.next_back() {
            Some(value) => Some((self.keys.next_back()?, value)),
            None => self.many.as_mut()?.next_back(),
        }
    }
}

/// A walk of a map's keys, first to last.
#[derive(Clone)]
pub struct Keys<'a> {
    row: std::slice::Iter<'a, Key>,
    many: Option<table::Iter<'a>>,
}

impl<'a> Iterator for Keys<'a> {
    type Item = &'a Key;

    #[inline]
    fn next(&mut self) -> Option<&'a Key> {
        match self.row.next() {
            Some(key) => Some(key),
            None => Some(self.many.as_mut()?.next()?.0),
        }
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        let n = self.len();
        (n, Some(n))
    }

    #[inline]
    fn fold<B, F: FnMut(B, Self::Item) -> B>(self, init: B, mut f: F) -> B {
        let acc = self.row.fold(init, &mut f);
        match self.many {
            Some(many) => many.fold(acc, |acc, (key, _)| f(acc, key)),
            None => acc,
        }
    }
}

impl ExactSizeIterator for Keys<'_> {
    #[inline]
    fn len(&self) -> usize {
        self.row.len() + self.many.as_ref().map_or(0, ExactSizeIterator::len)
    }
}

impl DoubleEndedIterator for Keys<'_> {
    #[inline]
    fn next_back(&mut self) -> Option<Self::Item> {
        match self.row.next_back() {
            Some(key) => Some(key),
            None => Some(self.many.as_mut()?.next_back()?.0),
        }
    }
}

/// A walk of a map's values, first to last.
#[derive(Clone)]
pub struct Values<'a> {
    row: std::slice::Iter<'a, Value>,
    many: Option<table::Iter<'a>>,
}

impl<'a> Iterator for Values<'a> {
    type Item = &'a Value;

    #[inline]
    fn next(&mut self) -> Option<&'a Value> {
        match self.row.next() {
            Some(value) => Some(value),
            None => Some(self.many.as_mut()?.next()?.1),
        }
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        let n = self.len();
        (n, Some(n))
    }

    #[inline]
    fn fold<B, F: FnMut(B, Self::Item) -> B>(self, init: B, mut f: F) -> B {
        let acc = self.row.fold(init, &mut f);
        match self.many {
            Some(many) => many.fold(acc, |acc, (_, value)| f(acc, value)),
            None => acc,
        }
    }
}

impl ExactSizeIterator for Values<'_> {
    #[inline]
    fn len(&self) -> usize {
        self.row.len() + self.many.as_ref().map_or(0, ExactSizeIterator::len)
    }
}

impl DoubleEndedIterator for Values<'_> {
    #[inline]
    fn next_back(&mut self) -> Option<Self::Item> {
        match self.row.next_back() {
            Some(value) => Some(value),
            None => Some(self.many.as_mut()?.next_back()?.1),
        }
    }
}

/// A walk of a map's entries, each value to change in place.
pub struct IterMut<'a> {
    keys: std::slice::Iter<'a, Key>,
    row: std::slice::IterMut<'a, Value>,
    many: Option<table::IterMut<'a>>,
}

impl<'a> Iterator for IterMut<'a> {
    type Item = (&'a Key, &'a mut Value);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        match self.row.next() {
            Some(value) => Some((self.keys.next()?, value)),
            None => self.many.as_mut()?.next(),
        }
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        let n = self.len();
        (n, Some(n))
    }
}

impl ExactSizeIterator for IterMut<'_> {
    #[inline]
    fn len(&self) -> usize {
        self.row.len() + self.many.as_ref().map_or(0, ExactSizeIterator::len)
    }
}

/// A walk of a map's values, each to change in place.
pub struct ValuesMut<'a> {
    row: std::slice::IterMut<'a, Value>,
    many: Option<table::IterMut<'a>>,
}

impl<'a> Iterator for ValuesMut<'a> {
    type Item = &'a mut Value;

    #[inline]
    fn next(&mut self) -> Option<&'a mut Value> {
        match self.row.next() {
            Some(value) => Some(value),
            None => Some(self.many.as_mut()?.next()?.1),
        }
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        let n = self.len();
        (n, Some(n))
    }
}

impl ExactSizeIterator for ValuesMut<'_> {
    #[inline]
    fn len(&self) -> usize {
        self.row.len() + self.many.as_ref().map_or(0, ExactSizeIterator::len)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::Map;

    fn record(keys: &[&str]) -> NewEntries {
        let mut e = Entries::new();
        for (n, k) in keys.iter().enumerate() {
            assert!(e.add_field(k, Value::Int(n as i64)).is_none());
        }
        e
    }

    #[test]
    fn a_methods_name_is_found_in_a_map_of_any_size() {
        for n in [0, 3, RECORD, 3 * RECORD] {
            let mut e = Entries::new();
            for i in 0..n {
                e.insert(format!("key {i}").into(), Value::Null);
            }
            assert_eq!(e.table().is_some(), n > RECORD);
            for (at, name) in ["inc", "get", "has"].into_iter().enumerate() {
                assert!(e.under_a_methods_name(name).is_none(), "{name} of {n}");
                e.insert(name.into(), Value::Int(at as i64));
                let found = e.under_a_methods_name(name).map(Value::repr);
                assert_eq!(found, Some(at.to_string()), "{name} of {n}");
            }
        }
    }

    #[test]
    fn a_key_is_found_in_a_map_of_any_size_as_its_hash_finds_it() {
        // Keys of one length and of several, some the start of others, in
        // maps on both sides of the size that is a row.
        let key = |i: usize| match i % 3 {
            0 => format!("k{i:03}"),
            1 => format!("k{i}"),
            _ => "k".repeat(i),
        };
        for n in 0..=2 * RECORD + 1 {
            let mut e = Entries::new();
            let mut model = IndexMap::new();
            for i in 0..n {
                e.insert(key(i).into(), Value::Int(i as i64));
                model.insert(key(i), i);
            }
            assert_eq!(e.len(), n, "the keys differ");
            // A row while it takes each key in its turn: these keys grow
            // longer, and one past a row's first few makes a table.
            let table = (0..n).any(|i| !a_row_takes(i, key(i).len()));
            assert_eq!(e.table().is_some(), table, "a row of {n}");
            for i in 0..n + 3 {
                let k = key(i);
                let by_hash = model.get_index_of(k.as_str());
                assert_eq!(by_hash.is_some(), i < n);
                assert_eq!(e.get_index_of(&k), by_hash, "{k} of {n}");
                assert_eq!(e.contains_key(&k), i < n, "{k} of {n}");
                let there = |v: Option<&Value>| v.map(|v| v.repr());
                let want = (i < n).then(|| i.to_string());
                assert_eq!(there(e.get(&k)), want, "{k} of {n}");
                assert_eq!(there(e.get_mut(&k).map(|v| &*v)), want, "{k} of {n}");
            }
            for absent in ["", "k0", "K000", "zz"] {
                assert_eq!(e.get_index_of(absent), model.get_index_of(absent));
            }
        }
    }

    #[test]
    fn a_glance_tells_a_key_of_up_to_sixteen_bytes_and_takes_no_other_for_it() {
        for n in 0..20 {
            let text: String = ('a'..='z').take(n).collect();
            let (one, equal) = (Text::from(&*text), Text::from(&*text));
            assert!(glance(&one, &one), "one block of {n} bytes");
            assert_eq!(glance(&one, &equal), n <= 16, "{n} bytes in two blocks");
            assert!(same(&one, &equal));
            // One byte that differs, wherever it is, and one byte more.
            let others = (0..n).map(|at| format!("{}#{}", &text[..at], &text[at + 1..]));
            for other in others.chain([format!("{text}x"), format!("x{text}")]) {
                let other = Text::from(&*other);
                assert!(!glance(&one, &other) && !glance(&other, &one), "{other}");
                assert!(!same(&one, &other) && !same(&other, &one), "{other}");
            }
        }
    }

    /// A stream of numbers that is the same every run.
    struct Rolls(u64);

    impl Rolls {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }
    }

    /// What a map holds, read every way a map can be read, against the
    /// `IndexMap` the same history was applied to; and what its shape
    /// says, against its keys.
    fn reads_as(e: &Entries, model: &IndexMap<String, i64>, keys: &[Key], after: &str) {
        let shown = |v: &Value| match v {
            Value::Int(n) => *n,
            other => panic!("{after}: a value that was never put: {}", other.repr()),
        };
        let want: Vec<(&str, i64)> = model.iter().map(|(k, v)| (k.as_str(), *v)).collect();
        assert_eq!(e.len(), want.len(), "{after}: len");
        assert_eq!(e.is_empty(), want.is_empty(), "{after}: is_empty");
        let walked: Vec<(&str, i64)> = e.iter().map(|(k, v)| (&**k, shown(v))).collect();
        assert_eq!(walked, want, "{after}: iter");
        let by_ref: Vec<(&str, i64)> = e.into_iter().map(|(k, v)| (&**k, shown(v))).collect();
        assert_eq!(by_ref, want, "{after}: into_iter");
        let mut back: Vec<(&str, i64)> = e.iter().rev().map(|(k, v)| (&**k, shown(v))).collect();
        back.reverse();
        assert_eq!(back, want, "{after}: from the end");
        let folded = e.iter().fold(Vec::new(), |mut all, (k, v)| {
            all.push((&**k, shown(v)));
            all
        });
        assert_eq!(folded, want, "{after}: fold");
        assert_eq!(e.iter().len(), want.len(), "{after}: the walk's len");
        let mut walk = e.iter();
        walk.next();
        walk.next_back();
        let left = want.len().saturating_sub(2);
        assert_eq!(walk.len(), left, "{after}: the walk's len, two taken");
        assert_eq!(walk.count(), left, "{after}: the walk's count, two taken");
        let ks: Vec<&str> = e.keys().map(|k| &**k).collect();
        assert_eq!(ks, model.keys().map(String::as_str).collect::<Vec<_>>());
        assert_eq!(e.keys().len(), want.len());
        assert_eq!(e.keys().rev().map(|k| &**k).next(), ks.last().copied());
        let ks_folded = e.keys().fold(0, |n, _| n + 1);
        assert_eq!(ks_folded, want.len(), "{after}: keys, folded");
        let vs: Vec<i64> = e.values().map(shown).collect();
        assert_eq!(vs, model.values().copied().collect::<Vec<_>>(), "{after}");
        assert_eq!(e.values().len(), want.len());
        assert_eq!(e.values().rev().map(shown).next(), vs.last().copied());
        let vs_folded = e.values().fold(0, |sum, v| sum + shown(v));
        assert_eq!(vs_folded, vs.iter().sum::<i64>(), "{after}: values, folded");
        // Each entry's place: they rise with the order of the entries, and
        // where the map has no gap a place is the entry's number.
        let places: Vec<usize> = want
            .iter()
            .map(|(k, _)| e.get_index_of(k).expect("a key the map holds"))
            .collect();
        assert!(
            places.windows(2).all(|p| p[0] < p[1]),
            "{after}: places out of order: {places:?}"
        );
        let (block, gaps) = match e.table() {
            Some(many) => {
                if let Err(what) = many.sound() {
                    panic!("{after}: {what}");
                }
                many.block()
            }
            None => (e.row().len(), 0),
        };
        assert_eq!(block - gaps, want.len(), "{after}: the block's entries");
        assert_eq!(
            places.last().map_or(0, |p| p + 1),
            block,
            "{after}: the block ends with a gap"
        );
        if gaps == 0 {
            let counted: Vec<usize> = (0..want.len()).collect();
            assert_eq!(places, counted, "{after}: no gap, and places that skip");
        }
        for (i, ((k, v), place)) in want.iter().zip(&places).enumerate() {
            let at = e.get_index(*place).map(|(k, v)| (&**k, shown(v)));
            assert_eq!(at, Some((*k, *v)), "{after}: get_index of entry {i}");
            let value = e.value_at(*place).map(shown);
            assert_eq!(value, Some(*v), "{after}: value_at of entry {i}");
            // By the place it was at last, where the map has no shape: with text
            // of another block than the key's, as far as a glance tells.
            let key = Text::from(*k);
            let there = (e.shape() == NONE && k.len() <= 16).then_some(*v);
            assert_eq!(e.value_if(*place, &key).map(shown), there, "{after}: {k}");
            assert!(
                e.value_if(*place + 1, &key).is_none(),
                "{after}: behind {k}"
            );
            // A row's value by its place alone; a table gives none.
            let field = e.field(*place).map(shown);
            assert_eq!(
                field,
                e.table().is_none().then_some(*v),
                "{after}: field {i}"
            );
        }
        // A place that is no entry's holds nothing.
        let mut held = places.iter().copied().peekable();
        for place in 0..block {
            if held.peek() == Some(&place) {
                held.next();
            } else {
                assert!(
                    e.get_index(place).is_none() && e.value_at(place).is_none(),
                    "{after}: a gap at {place} reads"
                );
                assert!(keys.iter().all(|key| e.value_if(place, key).is_none()));
                assert!(
                    e.field(place).is_none(),
                    "{after}: a gap at {place} is a field"
                );
            }
        }
        assert!(e.field(block).is_none(), "{after}: no field there");
        assert!(e.get_index(block).is_none(), "{after}: past the end");
        assert!(e.value_at(block).is_none(), "{after}: past the end");
        assert!(
            e.get_index(usize::MAX).is_none(),
            "{after}: far past the end"
        );
        let first = e.first().map(|(k, v)| (&**k, shown(v)));
        assert_eq!(first, want.first().copied(), "{after}: first");
        let last = e.last().map(|(k, v)| (&**k, shown(v)));
        assert_eq!(last, want.last().copied(), "{after}: last");
        for k in keys {
            let found = model.get_index_of(&**k).map(|i| places[i]);
            assert_eq!(e.get_index_of(k), found, "{after}: get_index_of {k}");
            assert_eq!(e.find_field(k), found, "{after}: find_field {k}");
            assert_eq!(e.contains_key(k), found.is_some(), "{after}: has {k}");
            let got = e.get(k).map(shown);
            assert_eq!(got, model.get(&**k).copied(), "{after}: get {k}");
            // Asked with text that is another block than the key's.
            let text = k.to_string();
            assert_eq!(e.get_index_of(&text), found, "{after}: by text {k}");
            assert_eq!(e.get(&text).map(shown), got, "{after}: get by text {k}");
        }
        for absent in ["", "nope", "k", "k0 "] {
            let found = model.get_index_of(absent).map(|i| places[i]);
            assert_eq!(e.get_index_of(absent), found);
            assert!(e.get(absent).is_none() || model.contains_key(absent));
        }
        // The shape, where there is one, is these keys in this order, and
        // only a row has one.
        match e.shape() {
            NONE => {}
            shape => {
                assert_eq!(names(shape), ks, "{after}: the shape's keys");
                assert!(e.table().is_none(), "{after}: a table with a shape");
                assert!(e.len() <= MAX_KEYS, "{after}: a shape of {}", e.len());
            }
        }
        // Machine code goes by the word alone.
        assert_eq!(
            e.is_elsewhere(),
            !e.row().lies_behind(),
            "{after}: where its values lie"
        );
        // One of the two holds the entries; a row holds no more than a
        // row may.
        match e.table() {
            Some(many) => {
                assert!(e.row().is_empty(), "{after}: both hold entries");
                assert_eq!(many.len(), want.len());
            }
            None => {
                let row = e.row().len();
                assert!(row <= RECORD, "{after}: a row of {row}");
                let long = e.keys().skip(FEW).find(|k| k.len() > SHORT);
                assert!(long.is_none(), "{after}: a long key far in a row");
            }
        }
        assert!(e.holds(), "{after}: what always holds of a map");
    }

    /// What the histories met, so that a history that stopped meeting
    /// what it is there for fails the test.
    #[derive(Default, Debug)]
    struct Met {
        /// Steps after which the map had a shape with at least two keys.
        shaped: usize,
        /// Steps after which the map was a table.
        tables: usize,
        /// Steps after which the map was a table with a shape: none.
        shaped_tables: usize,
        /// Keys added by a known shape.
        known: usize,
        /// Maps that left the row by an entry it did not take.
        spills: usize,
        /// Of those, the ones that left it with no more keys than a row
        /// holds: by a long key past its first few entries.
        long_spills: usize,
        /// Steps after which a table held a gap.
        gapped: usize,
        /// Removals after which a table that held gaps held none: it
        /// closed them up itself.
        closed: usize,
        /// Tables whose gaps the history closed up where it stood.
        closed_now: usize,
        /// Keys taken out one after the other, in runs.
        runs: usize,
    }

    /// How many gaps a map's table holds.
    fn gaps_of(e: &Entries) -> usize {
        e.table().map_or(0, |many| many.block().1)
    }

    /// Whether a row takes a key of `key_len` bytes as its entry `at`,
    /// said again here, apart from the code under test.
    fn a_row_takes(at: usize, key_len: usize) -> bool {
        at < FEW || (at < RECORD && key_len <= SHORT)
    }

    /// Whether these entries, put one after the other into a new map,
    /// leave it a table.
    fn a_table_when_made_anew(model: &IndexMap<String, i64>) -> bool {
        let mut keys = model.keys().enumerate();
        keys.any(|(at, k)| !a_row_takes(at, k.len()))
    }

    /// `key` put into the model, and `table` set where a key that is new
    /// is one a row does not take.
    fn put(
        model: &mut IndexMap<String, i64>,
        table: &mut bool,
        key: &str,
        v: i64,
    ) -> (usize, Option<i64>) {
        if !model.contains_key(key) && !a_row_takes(model.len(), key.len()) {
            *table = true;
        }
        model.insert_full(key.to_string(), v)
    }

    /// One history: `steps` changes, each one of every change a map has,
    /// on keys drawn from the first `pool` of `keys`, applied to an
    /// `Entries` and to an `IndexMap`, and the two read alike after each.
    /// `by_name` is a history of a record: most of its keys are put by
    /// name and few are taken out, so its map keeps a shape for long.
    fn history(
        rolls: &mut Rolls,
        keys: &[Key],
        pool: usize,
        steps: usize,
        by_name: bool,
        met: &mut Met,
    ) {
        let mut e = Entries::new();
        let mut model: IndexMap<String, i64> = IndexMap::new();
        let mut n = 0i64;
        // Whether the map was ever past a row since it was last empty by
        // `clear` or made anew: it is a table from then on.
        let mut spilled = false;
        for step in 0..steps {
            n += 1;
            let was_a_table = spilled;
            let key = &keys[rolls.below(pool)];
            let roll = match (by_name, rolls.below(100)) {
                (true, 0..=32) => 40,
                (true, 56..=64) => 41,
                (true, 73..=74 | 80..=82 | 92..=93) => 42,
                (_, roll) => roll,
            };
            let after = match roll {
                0..=24 => {
                    // By a key given up, and by one the caller keeps.
                    let old = match roll % 2 {
                        0 => e.insert(Text::clone(key), Value::Int(n)),
                        _ => e.set(key, Value::Int(n)),
                    };
                    let (_, was) = put(&mut model, &mut spilled, key, n);
                    assert_eq!(old.map(|v| v.repr()), was.map(|v| v.to_string()));
                    "insert"
                }
                25..=32 => {
                    let (at, old) = e.insert_full(Text::clone(key), Value::Int(n));
                    let (_, was) = put(&mut model, &mut spilled, key, n);
                    let there = e.get_index(at).map(|(k, _)| &**k);
                    assert_eq!(there, Some(&**key), "insert_full's place");
                    assert_eq!(e.get_index_of(key), Some(at), "insert_full's place");
                    assert_eq!(old.map(|v| v.repr()), was.map(|v| v.to_string()));
                    "insert_full"
                }
                33..=47 => {
                    // By the string, by its text, and by a `String`.
                    let old = match roll % 3 {
                        0 => e.add_field(key, Value::Int(n)),
                        1 => e.add_field(&**key, Value::Int(n)),
                        _ => e.add_field(&key.to_string(), Value::Int(n)),
                    };
                    let (_, was) = put(&mut model, &mut spilled, key, n);
                    assert_eq!(old.map(|v| v.repr()), was.map(|v| v.to_string()));
                    "add_field"
                }
                48..=55 => {
                    // A key the map does not hold, to the shape a map of
                    // this shape took with it before: asked of a copy.
                    let mut copy = e.clone();
                    if e.shape() != NONE && !e.contains_key(key) {
                        copy.add_field(key, Value::Null);
                        if copy.shape() != NONE {
                            match roll % 2 {
                                0 => e.add_known(key, Value::Int(n), copy.shape()),
                                _ => e.add_known(&**key, Value::Int(n), copy.shape()),
                            }
                            put(&mut model, &mut spilled, key, n);
                            assert_eq!(e.shape(), copy.shape());
                            met.known += 1;
                        }
                    }
                    "add_known"
                }
                56..=64 => {
                    let had = gaps_of(&e);
                    let gone = e.shift_remove(key);
                    let was = model.shift_remove(&**key);
                    assert_eq!(gone.map(|v| v.repr()), was.map(|v| v.to_string()));
                    if was.is_some() {
                        assert_eq!(e.shape(), NONE, "a key taken out leaves no shape");
                    }
                    met.closed += usize::from(had > 0 && !e.is_empty() && gaps_of(&e) == 0);
                    "shift_remove"
                }
                65..=66 => {
                    // A run of keys taken out: from the front, from the
                    // end, or anywhere, the map read after each.
                    let from = rolls.below(3);
                    for _ in 0..rolls.below(pool.max(2)) {
                        let Some(k) = (match from {
                            0 => model.first().map(|(k, _)| k.clone()),
                            1 => model.last().map(|(k, _)| k.clone()),
                            _ => model
                                .get_index(rolls.below(model.len().max(1)))
                                .map(|(k, _)| k.clone()),
                        }) else {
                            break;
                        };
                        let had = gaps_of(&e);
                        let gone = e.shift_remove(&k);
                        let was = model.shift_remove(&k);
                        assert_eq!(gone.map(|v| v.repr()), was.map(|v| v.to_string()));
                        met.closed += usize::from(had > 0 && !e.is_empty() && gaps_of(&e) == 0);
                        met.runs += 1;
                        reads_as(&e, &model, keys, &format!("step {step}, in a run"));
                    }
                    "a run of removals"
                }
                67 => {
                    // The gaps closed up where the history stands.
                    if let Some(many) = e.table_mut() {
                        met.closed_now += usize::from(many.block().1 > 0);
                        many.close_up_now();
                        assert_eq!(many.block().1, 0, "closed up, and a gap");
                    }
                    "closed up"
                }
                68 => {
                    e.clear();
                    model.clear();
                    spilled = false;
                    assert_eq!(e.shape(), EMPTY);
                    "clear"
                }
                69..=72 => {
                    let more: Vec<(Key, i64)> = (0..rolls.below(5))
                        .map(|i| (Text::clone(&keys[rolls.below(pool)]), n * 1000 + i as i64))
                        .collect();
                    e.extend(more.iter().map(|(k, v)| (Text::clone(k), Value::Int(*v))));
                    for (k, v) in &more {
                        put(&mut model, &mut spilled, k, *v);
                    }
                    "extend"
                }
                73..=74 => {
                    e.reshape();
                    assert_eq!(e.shape(), NONE);
                    "reshape"
                }
                75..=79 => {
                    let copy = e.clone();
                    assert_eq!(copy.shape(), e.shape(), "a copy has the shape");
                    reads_as(&copy, &model, keys, "clone, the copy");
                    // The copy is the map from here on; the first is dropped.
                    e = copy;
                    "clone"
                }
                80..=82 => {
                    // Out to an `IndexMap` and back in: the same entries,
                    // made elsewhere, so with no shape but the empty map's.
                    let out = e.into_inner();
                    let read: Vec<(&str, String)> =
                        out.iter().map(|(k, v)| (k.as_str(), v.repr())).collect();
                    let want: Vec<(&str, String)> = model
                        .iter()
                        .map(|(k, v)| (k.as_str(), v.to_string()))
                        .collect();
                    assert_eq!(read, want, "into_inner");
                    e = NewEntries::from(out);
                    let made = if model.is_empty() { EMPTY } else { NONE };
                    assert_eq!(e.shape(), made, "entries made elsewhere");
                    spilled = a_table_when_made_anew(&model);
                    "into and from an IndexMap"
                }
                83..=87 => {
                    match rolls.below(4) {
                        0 => {
                            if let Some(slot) = e.get_mut(key) {
                                *slot = Value::Int(n);
                            }
                            if let Some(slot) = model.get_mut(&**key) {
                                *slot = n;
                            }
                        }
                        1 if !model.is_empty() => {
                            let nth = rolls.below(model.len());
                            let (want, was) = model.get_index_mut(nth).expect("an entry");
                            let at = e.get_index_of(want).expect("a key the map holds");
                            let (k, slot) = e.get_index_mut(at).expect("an entry");
                            assert_eq!(&**k, want.as_str());
                            *slot = Value::Int(n);
                            *was = n;
                            // The same slot by its place alone, in a row.
                            let row = e.table().is_none();
                            if let Some(slot) = e.field_mut(at) {
                                *slot = Value::Int(n + 1);
                                *was = n + 1;
                            }
                            assert_eq!(e.field(at).is_some(), row);
                            // And by its place and its key, where there is no shape.
                            if let Some(slot) = e.value_mut_if(at, &Text::from(want.as_str())) {
                                *slot = Value::Int(n + 2);
                                *was = n + 2;
                            }
                            assert!(e.value_mut_if(at + 1, &Text::from(want.as_str())).is_none());
                        }
                        2 => {
                            assert_eq!(e.values_mut().len(), model.len());
                            for (i, slot) in e.values_mut().enumerate() {
                                *slot = Value::Int(n + i as i64);
                            }
                            for (i, slot) in model.values_mut().enumerate() {
                                *slot = n + i as i64;
                            }
                        }
                        _ => {
                            assert_eq!(e.iter_mut().len(), model.len());
                            for ((k, slot), (want, was)) in e.iter_mut().zip(model.iter_mut()) {
                                assert_eq!(&**k, want.as_str());
                                *slot = Value::Int(n - 7);
                                *was = n - 7;
                            }
                        }
                    }
                    let shape = e.shape();
                    let end = match e.table() {
                        Some(many) => many.block().0,
                        None => e.row().len(),
                    };
                    assert!(e.get_index_mut(end).is_none() && e.value_at_mut(end).is_none());
                    assert_eq!(e.shape(), shape, "a value put in place");
                    "a value changed in place"
                }
                88..=91 => {
                    // The same keys with other values: the same shape.
                    let row = e.like(|place| Value::Int(n + place as i64));
                    for (place, slot) in model.values_mut().enumerate() {
                        *slot = n + place as i64;
                    }
                    assert_eq!(row.shape(), e.shape(), "a row like it");
                    for (a, b) in row.keys().zip(e.keys()) {
                        assert!(Text::ptr_eq(a, b), "a row like it shares its keys");
                    }
                    e = row;
                    "like"
                }
                92..=93 => {
                    let all: Vec<(Key, Value)> =
                        e.iter().map(|(k, v)| (Text::clone(k), v.clone())).collect();
                    e = all.into_iter().collect();
                    spilled = a_table_when_made_anew(&model);
                    "collected from its entries"
                }
                94 => {
                    // Written again by name into a map made with room
                    // for more than a row: a table from the start, and
                    // so with no shape.
                    let mut made = Entries::with_capacity(RECORD + 1);
                    for (k, v) in e.iter() {
                        made.add_field(k, v.clone());
                    }
                    e = made;
                    spilled = true;
                    "written again into a table"
                }
                _ => {
                    // A replace by each way of putting leaves the place.
                    if let Some((k, _)) = model.get_index(rolls.below(model.len().max(1))) {
                        let k: Key = Text::from(k.as_str());
                        let at = e.get_index_of(&k);
                        assert!(at.is_some(), "a key the map holds");
                        let shape = e.shape();
                        assert!(e.insert(Text::clone(&k), Value::Int(n)).is_some());
                        assert!(e.add_field(&k, Value::Int(n)).is_some());
                        assert!(e.add_field(&*k, Value::Int(n)).is_some());
                        assert_eq!(e.get_index_of(&k), at, "a replaced key keeps its place");
                        assert_eq!(e.shape(), shape, "a replaced key keeps the shape");
                        model.insert(k.to_string(), n);
                    }
                    "replace"
                }
            };
            met.spills += usize::from(spilled && !was_a_table);
            met.long_spills += usize::from(spilled && !was_a_table && model.len() <= RECORD);
            assert_eq!(e.table().is_some(), spilled, "{after}: row or table");
            met.shaped += usize::from(e.shape() != NONE && e.len() >= 2);
            met.tables += usize::from(e.table().is_some());
            met.shaped_tables += usize::from(e.table().is_some() && e.shape() != NONE);
            met.gapped += usize::from(gaps_of(&e) > 0);
            reads_as(&e, &model, keys, &format!("step {step}, {after}"));
        }
    }

    #[test]
    fn a_map_reads_as_an_indexmap_after_every_change_of_any_history() {
        // A tree of its own, with shapes a literal would have made: so
        // some of the histories' maps follow it and keep a shape.
        std::thread::spawn(|| {
            // Keys of one length and of several, one the start of
            // another, the empty key, and two that are equal text in two
            // blocks.
            let mut keys: Vec<Key> = (0..48).map(|i| Text::from(format!("k{i}"))).collect();
            keys.extend(["", "k", "a key", "x", "y", "vx", "name"].map(Text::from));
            keys.push(Text::from("x"));
            keys.push(Text::from(format!("k{}", 3)));
            // The same with keys among them that are longer than a row
            // takes past its first few entries: of one length, beginning
            // and ending alike; and one at the line and one past it.
            let mut with_long = keys.clone();
            for (at, n) in [(4, 10), (9, 11), (13, 12), (21, 13)] {
                let long = format!("/srv/data/2026/12/23/host-{n}/metrics.json");
                with_long.insert(at, Text::from(long));
            }
            with_long.insert(14, Text::from("x".repeat(SHORT)));
            with_long.insert(15, Text::from("y".repeat(SHORT + 1)));
            record(&["k0", "k1", "k2", "k3", "k4", "k5", "k6", "k7", "k8", "k9"]);
            record(&["x", "y", "vx"]);
            let mut rolls = Rolls(0x9e37_79b9_7f4a_7c15);
            let mut met = Met::default();
            // Small maps, maps about the line between a row and a table
            // (RECORD keys and one more), maps about the most keys a
            // shape has, and maps well past it; of each, histories of a
            // dictionary and histories of a record.
            for (pool, steps, histories) in [
                (3, 60, 60),
                (8, 120, 60),
                (RECORD / 2 + 1, 300, 60),
                (RECORD + 1, 500, 120),
                (RECORD + 4, 500, 120),
                (MAX_KEYS + 1, 500, 60),
                (keys.len(), 500, 90),
            ] {
                for n in 0..histories {
                    history(&mut rolls, &keys, pool, steps, n % 3 == 2, &mut met);
                }
            }
            // And histories that meet the long keys: in a row's first
            // few entries, past them, and put over where they are.
            for (pool, steps, histories) in [(7, 100, 40), (12, 200, 60), (24, 300, 60)] {
                for n in 0..histories {
                    history(&mut rolls, &with_long, pool, steps, n % 3 == 2, &mut met);
                }
            }
            // And histories of maps far past a row, over a pool wide
            // enough that their gaps come to be more than half of them
            // and more than a handful, in runs and one at a time.
            let wide: Vec<Key> = (0..400).map(|i| Text::from(format!("w{i}"))).collect();
            for (pool, steps, histories) in [(90, 700, 40), (200, 900, 40), (400, 1200, 30)] {
                for _ in 0..histories {
                    history(&mut rolls, &wide, pool, steps, false, &mut met);
                }
            }
            // The histories went where they are meant to go.
            assert!(met.gapped > 5_000, "{met:?}");
            assert!(met.closed > 300, "{met:?}");
            assert!(met.closed_now > 50, "{met:?}");
            assert!(met.runs > 20_000, "{met:?}");
            assert!(met.shaped > 500, "{met:?}");
            assert!(met.tables > 5_000, "{met:?}");
            assert_eq!(met.shaped_tables, 0, "a table with a shape: {met:?}");
            assert!(met.known > 100, "{met:?}");
            assert!(met.spills > 100, "{met:?}");
            assert!(met.long_spills > 50, "{met:?}");
            eprintln!("{met:?}");
        })
        .join()
        .expect("every history read alike");
    }

    /// What the histories of several maps met, so that one that stopped
    /// meeting what it is there for fails the test.
    #[derive(Default, Debug)]
    struct Together {
        /// Steps after which two maps or more shared one list of keys.
        shared: usize,
        /// Maps that shared their list when they got a key.
        added: usize,
        /// Of those, the ones that key made a table.
        spilled: usize,
        /// Maps that shared their list when they lost a key.
        removed: usize,
        /// Maps that shared their list when they got their shape.
        asked: usize,
        /// Maps with a shape that went on with a list of their own.
        left: usize,
        /// Maps that were made to repeat a map with a shape, one with a list
        /// and one that is a table.
        repeated: [usize; 3],
        /// Maps that began as another one and had fewer keys.
        began: usize,
        /// Literals filled by a shape that was known.
        filled: usize,
        /// Steps after which the map that was changed had a shape, and its values lay
        /// elsewhere than in its block.
        elsewhere: usize,
    }

    /// The keys and the values of a map are its model's, by the walk and by
    /// asking for each, and what always holds of a map does.
    fn is(e: &Entries, model: &IndexMap<String, i64>, after: &str) {
        let read = |v: &Value| match v {
            Value::Int(n) => *n,
            other => panic!("{after}: {}", other.repr()),
        };
        assert!(e.holds(), "{after}: what always holds of a map");
        assert_eq!(
            e.is_elsewhere(),
            !e.row().lies_behind(),
            "{after}: where its values lie"
        );
        assert_eq!(e.len(), model.len(), "{after}: len");
        // By its name first: nobody may have asked for the keys yet.
        let by_name: Vec<_> = model.keys().map(|k| e.find_field(k)).collect();
        let walked = e.iter().map(|(k, v)| (&**k, read(v)));
        assert!(
            walked.eq(model.iter().map(|(k, v)| (k.as_str(), *v))),
            "{after}: {:?} is not {model:?}",
            e.keys().collect::<Vec<_>>()
        );
        for ((k, v), by_name) in model.iter().zip(by_name) {
            let at = e.get_index_of(k);
            assert!(at.is_some(), "{after}: {k} is not found");
            assert_eq!(by_name, at, "{after}: {k}, by its name");
            let there = at.and_then(|at| e.value_at(at)).map(read);
            assert_eq!(there, Some(*v), "{after}: the value under {k}");
        }
        assert_eq!(e.find_field("none"), None, "{after}");
    }

    /// `steps` changes of five maps, most of which came from one of the
    /// others: copied, made like it, or read after it. Each map is held to
    /// its own model after every step, whichever of them was changed.
    fn histories_of_five(rolls: &mut Rolls, keys: &[Key], steps: usize, met: &mut Together) {
        type Model = IndexMap<String, i64>;
        let mut maps: Vec<(NewEntries, Model)> = Vec::new();
        maps.resize_with(5, Default::default);
        let mut n = 0;
        for step in 0..steps {
            n += 100;
            let (at, other) = (rolls.below(5), rolls.below(5));
            let key = &keys[rolls.below(keys.len())];
            let shares = |maps: &[(NewEntries, Model)], at: usize| {
                let mut others = (0..5).filter(|i| *i != at);
                others.any(|i| maps[i].0.shares_keys_with(&maps[at].0))
            };
            let shared = shares(&maps, at);
            let (had, shape) = (maps[at].0.len(), maps[at].0.shape());
            let what = match rolls.below(20) {
                roll @ 0..=6 => {
                    let (e, model) = &mut maps[at];
                    // Every other time one that the map has not got.
                    let new = keys.iter().find(|k| !model.contains_key(&***k));
                    let key = new.filter(|_| rolls.below(2) == 0).unwrap_or(key);
                    match roll {
                        0 => drop(e.insert(Text::clone(key), Value::Int(n))),
                        1 => drop(e.insert_full(Text::clone(key), Value::Int(n))),
                        2 | 3 => drop(e.set(key, Value::Int(n))),
                        4 | 5 => drop(e.add_field(key, Value::Int(n))),
                        _ => drop(e.add_field(&**key, Value::Int(n))),
                    }
                    model.insert(key.to_string(), n);
                    met.added += usize::from(shared && e.len() > had);
                    met.spilled += usize::from(shared && e.table().is_some());
                    met.left += usize::from(shape > EMPTY && e.shape() == NONE);
                    "a key put"
                }
                7 | 8 => {
                    let (e, model) = &mut maps[at];
                    let gone = e.shift_remove(key).is_some();
                    assert_eq!(gone, model.shift_remove(&**key).is_some());
                    met.removed += usize::from(shared && gone);
                    met.left += usize::from(gone && shape > EMPTY);
                    "a key taken out"
                }
                9 | 10 => {
                    let e = &mut maps[at].0;
                    let there: Vec<*const Value> = e.values().map(|v| v as *const Value).collect();
                    e.read_by_name();
                    let after = e.values().map(|v| v as *const Value);
                    assert!(after.eq(there), "the values moved for a shape");
                    met.asked += usize::from(shared && e.shape() != NONE);
                    "asked for its shape"
                }
                11 => {
                    maps[at].0.reshape();
                    assert_eq!(maps[at].0.shape(), NONE);
                    met.left += usize::from(shape > EMPTY);
                    "reshape"
                }
                12 => {
                    let (e, model) = &mut maps[at];
                    if let Some((k, was)) = model.get_index_mut(rolls.below(had.max(1))) {
                        let place = e.get_index_of(k).expect("a key the map holds");
                        let (there, slot) = e.get_index_mut(place).expect("an entry");
                        assert_eq!(**there, **k);
                        *slot = Value::Int(n);
                        *was = n;
                    }
                    "a value put over"
                }
                13 => {
                    // With no key, a full row, or most of the keys there are, from
                    // any of them on: a script's map, or one from data.
                    let many = match rolls.below(3) {
                        0 => 0,
                        1 => keys.len().min(RECORD),
                        _ => keys.len().saturating_sub(rolls.below(8)),
                    };
                    let from = rolls.below(keys.len());
                    let mut made = match rolls.below(2) {
                        0 => Entries::new(),
                        _ => Entries::unshaped(rolls.below(4)),
                    };
                    let mut model = Model::new();
                    for (key, n) in keys.iter().cycle().skip(from).take(many).zip(n..) {
                        made.insert(Text::clone(key), Value::Int(n));
                        model.insert(key.to_string(), n);
                    }
                    maps[at] = (made, model);
                    "a new map"
                }
                14 => {
                    maps[at] = (maps[other].0.clone(), maps[other].1.clone());
                    assert_eq!(maps[at].0.shape(), maps[other].0.shape());
                    "a copy"
                }
                15 => {
                    let made = maps[other].0.like(|place| Value::Int(n + place as i64));
                    let mut model = maps[other].1.clone();
                    model.values_mut().zip(n..).for_each(|(v, n)| *v = n);
                    maps[at] = (made, model);
                    "one like it"
                }
                16 => {
                    // Read from data by itself, as far as anybody knows.
                    let (like, model) = &maps[other];
                    let mut made = Entries::unshaped(rolls.below(4));
                    for (k, v) in model {
                        made.insert(Key::from(k.as_str()), Value::Int(*v));
                    }
                    made.repeats(like);
                    assert_eq!(made.shape(), like.shape());
                    assert_eq!(made.is_unasked(), like.is_unasked());
                    assert_eq!(made.table().is_some(), like.table().is_some());
                    met.repeated[match (like.shape(), like.table()) {
                        (NONE, None) => 1,
                        (NONE, Some(_)) => 2,
                        _ => 0,
                    }] += 1;
                    let model = model.clone();
                    maps[at] = (made, model);
                    "one that repeats it"
                }
                17 => {
                    let (like, model) = &maps[other];
                    let many = rolls.below(like.len() + 1);
                    let values = (n..).take(many).map(Value::Int).collect();
                    let mut made = Entries::new();
                    made.fill_like(like, values);
                    let first = model.keys().take(many).cloned().zip(n..).collect();
                    met.began += usize::from(many < like.len());
                    maps[at] = (made, first);
                    "one that begins as it"
                }
                18 => {
                    let (like, model) = &maps[other];
                    if like.shape() > EMPTY {
                        let mut made = Entries::with_capacity(like.len());
                        let filled = made.fill_known(like.shape(), |made| {
                            (n..)
                                .take(model.len())
                                .for_each(|n| made.push_value(Value::Int(n)));
                            Some(())
                        });
                        assert!(filled.is_some());
                        let model = model.keys().cloned().zip(n..).collect();
                        met.filled += 1;
                        maps[at] = (made, model);
                    }
                    "a literal with its shape"
                }
                _ => {
                    let mut e = std::mem::take(&mut maps[at].0);
                    maps[at].0 = NewEntries::from(e.into_inner());
                    "out and in again"
                }
            };
            met.shared += usize::from(shares(&maps, at));
            met.elsewhere += usize::from(maps[at].0.is_elsewhere() && maps[at].0.shape() > EMPTY);
            for (i, (e, model)) in maps.iter().enumerate() {
                is(
                    e,
                    model,
                    &format!("step {step}, {what} at {at} of {other}: map {i}"),
                );
            }
        }
    }

    #[test]
    fn maps_that_came_with_the_same_keys_each_go_their_own_way() {
        std::thread::spawn(|| {
            let keys: Vec<Key> = (0..RECORD + 6)
                .map(|i| Text::from(format!("s{i}")))
                .collect();
            record(&["s0", "s1", "s2", "s3", "s4", "s5"]);
            record(&["s3", "s1"]);
            let mut rolls = Rolls(0x2545_f491_4f6c_dd1d);
            let mut met = Together::default();
            // Few keys, so that maps meet with the same ones; some; and
            // enough for a table. A tenth of it in a build that checks, which
            // may be one that is not optimized.
            let part = if cfg!(debug_assertions) { 10 } else { 1 };
            for (pool, steps, histories) in [(3, 300, 60), (9, 400, 60), (RECORD + 6, 900, 40)] {
                for _ in 0..histories / part {
                    histories_of_five(&mut rolls, &keys[..pool], steps, &mut met);
                }
            }
            eprintln!("{met:?}");
            assert!(met.shared > 5_000 / part, "{met:?}");
            assert!(met.added > 1_000 / part, "{met:?}");
            assert!(met.spilled > 20 / part, "{met:?}");
            assert!(met.removed > 300 / part, "{met:?}");
            assert!(met.asked > 300 / part, "{met:?}");
            assert!(met.left > 1_000 / part, "{met:?}");
            assert!(met.repeated.iter().all(|n| *n > 100 / part), "{met:?}");
            assert!(met.began > 1_000 / part, "{met:?}");
            assert!(met.filled > 300 / part, "{met:?}");
            assert!(met.elsewhere > 300 / part, "{met:?}");
            // And every shape's list of keys is its keys, whoever asks when.
            let all: Vec<u32> = (0..shapes() as u32).collect();
            for shape in all.iter().chain(all.iter().rev()) {
                assert!(keys_of(*shape).iter().eq(super::keys(*shape).iter()));
            }
        })
        .join()
        .expect("every map stayed what it was");
    }

    #[test]
    fn a_full_row_that_shares_its_keys_becomes_a_table_alone() {
        let names: Vec<String> = (0..RECORD).map(|n| format!("k{n}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let long = "l".repeat(SHORT + 1);
        // As many keys as a row holds and one more; and a long one behind the
        // first few.
        for (keys, one_more) in [(&names[..], "one-more"), (&names[..FEW], long.as_str())] {
            let put: [fn(&mut Entries, &str); 4] = [
                |e, k| drop(e.set(&Text::from(k), Value::Int(-1))),
                |e, k| drop(e.insert(Text::from(k), Value::Int(-1))),
                |e, k| drop(e.add_field(k, Value::Int(-1))),
                |e, k| e.add_known(k, Value::Int(-1), EMPTY),
            ];
            for put in put {
                let one = of_data(keys);
                let (mut two, three) = (one.clone(), one.like(|_| Value::Null));
                assert!(two.shares_keys_with(&one) && three.shares_keys_with(&one));
                put(&mut two, one_more);
                assert!(two.table().is_some() && two.holds());
                let all: Vec<&str> = two.keys().map(|k| &**k).collect();
                assert_eq!(all, [keys, &[one_more]].concat());
                assert_eq!(two.get(one_more).map(Value::repr), Some("-1".to_string()));
                assert_eq!(two.get(keys[3]).map(Value::repr), Some("3".to_string()));
                // The others are the rows they were, with one list.
                assert!(one.table().is_none() && three.shares_keys_with(&one));
                assert!(one.keys().map(|k| &**k).eq(keys.iter().copied()));
                assert!(one.holds() && three.holds());
            }
        }
    }

    #[test]
    fn what_always_holds_of_a_map_is_told_from_what_does_not() {
        let made = |values: usize, has: Has| {
            let mut made = Entries::new();
            (0..values as i64).for_each(|n| made.push_value(Value::Int(n)));
            made.now_has(has);
            made
        };
        let of = Has::Shape;
        let keys = |n| Has::of_keys((0..n).map(|i| Text::from(format!("k{i}"))).collect());
        let table = || Has::of_table(Table::with_capacity(3));
        let two = record(&["x", "y"]).shape();
        assert!(made(0, Has::NEW).holds() && made(0, Has::DATA).holds());
        assert!(made(2, of(two)).holds() && made(2, keys(2)).holds());
        assert!(made(0, keys(0)).holds() && made(0, table()).holds());
        // A value more or less than there are keys, a table with a row, no keys
        // at all, a shape that is none, and more than a row takes.
        assert!(!made(1, of(two)).holds() && !made(3, of(two)).holds());
        assert!(!made(0, of(two)).holds() && !made(1, of(EMPTY)).holds());
        assert!(!made(1, keys(2)).holds() && !made(3, keys(2)).holds());
        assert!(!made(1, table()).holds() && !made(2, Has::DATA).holds());
        for values in 0..2 {
            assert!(!made(values, of(NONE)).holds());
            assert!(!made(values, of(shapes() as u32)).holds(), "no such shape");
        }
        assert!(!made(RECORD + 1, keys(RECORD + 1)).holds());
        // Keys or a table beside a word that says a shape: native code would
        // take the map for a record.
        for (values, has) in [(2, keys(2)), (0, table())] {
            for said in [EMPTY, two] {
                let mut made = made(values, has.clone());
                assert!(made.holds());
                let word = made.beside_mut().word_mut();
                *word = word.with(said);
                assert!(!made.holds());
            }
        }
        // Values that lie elsewhere, and a word that says they lie in the block: it would
        // take what they left there for the values.
        let mut moved = record(&["x", "y"]);
        moved.add_field("z", Value::Int(3));
        assert!(moved.holds() && !moved.row().lies_behind());
        *moved.beside_mut() = moved.beside().has().of_a_new_block();
        assert!(!moved.holds());
    }

    #[test]
    fn every_kind_of_map_says_its_shape_where_native_code_reads_it() {
        // By a map of each kind there is.
        let mut lost = record(&["x", "y"]);
        lost.shift_remove("x");
        let many: NewEntries = (0..40)
            .map(|i| (format!("k{i}").into(), Value::Null))
            .collect();
        for (map, shaped) in [
            (Entries::new(), true),
            (record(&["x", "y"]), true),
            (lost, false),
            (Entries::unshaped(3), false),
            (many, false),
        ] {
            assert_eq!(map.shape() != NONE, shaped);
            let map = Map::from(map);
            let word = std::ptr::from_ref(map.borrow().beside().word());
            let at = word as usize - Map::address(&map);
            assert!(at == cig_native::block::SHAPE || cfg!(target_pointer_width = "32"));
        }
    }

    /// A block with no room of its own can get memory for its values that begins right behind
    /// it. So the word goes by where they are, and not by what it said before.
    #[test]
    fn a_word_that_goes_on_says_where_the_values_are_now() {
        let mut word = Word::NEW;
        word.moved();
        assert!(word.is_elsewhere() && word.shape() == EMPTY);
        word.goes_on_as(7, false);
        assert!(word.is_elsewhere() && word.is(7) && word.shape() == 7);
        word.goes_on_as(8, true);
        assert!(!word.is_elsewhere() && word.is(8) && word.shape() == 8);
    }

    #[test]
    fn a_site_knows_a_map_by_its_shape_wherever_its_values_lie() {
        let whole = record(&["x", "y"]).copied();
        let grown = record(&["x", "y"]);
        assert!(whole.row().lies_behind() && !grown.row().lies_behind());
        for map in [&whole, &grown] {
            assert!(map.has_met_shape(whole.shape()));
            assert!(!map.has_met_shape(EMPTY) && !map.has_met_shape(NONE));
        }
        // One that has met no map knows none, and so none without a shape.
        let of_data = of_data(&["x", "y"]);
        let mut table = Entries::with_capacity(RECORD + 1);
        table.add_field("x", Value::Null);
        for map in [&Entries::new(), &of_data, &table] {
            assert!(!map.has_met_shape(NONE));
        }
        assert_eq!((of_data.shape(), table.shape()), (NONE, NONE));
    }

    #[test]
    fn a_literal_that_gives_up_halfway_leaves_a_new_map() {
        let to = record(&["a", "b", "c"]).shape();
        let held = Text::from("a value the literal had");
        for before in 0..3 {
            let mut map = Entries::with_capacity(3);
            let filled = map.fill_known(to, |map| {
                for _ in 0..before {
                    map.push_value(Value::Str(Text::clone(&held)));
                }
                None
            });
            assert!(filled.is_none(), "after {before}");
            assert_eq!(Text::count(&held), 1, "what it had is dropped");
            assert_eq!((map.len(), map.shape()), (0, EMPTY));
            assert!(map.holds() && map.values().next().is_none());
            // It is a map like any new one.
            map.add_field("a", Value::Int(1));
            assert_eq!(map.keys().map(|k| &**k).collect::<Vec<_>>(), ["a"]);
        }
        // As the VM fills one, with the values that were there when it gave up.
        let mut map = Entries::with_capacity(3);
        let filled = map.fill_known(to, |map| {
            map.fill_values(3, |at| (at < 2).then(|| Value::Str(Text::clone(&held))))
        });
        assert!(filled.is_none() && map.holds());
        assert_eq!((map.len(), Text::count(&held)), (0, 1));
        drop(map);
        assert_eq!(Text::count(&held), 1, "what it had is dropped");
    }

    #[test]
    fn a_record_is_made_read_and_dropped_with_no_list_of_its_keys() {
        std::thread::spawn(|| {
            let none = |what: &str| assert_eq!(lists_made(), 0, "{what}: a list was made");
            let held: Vec<Key> = ["x", "y", "z"].map(Text::from).into();
            // Made, by the name as text and as the caller's string, and by a
            // key the script computes, where the tree leads and where not.
            let mut e = record(&["x", "y", "z"]);
            let to = e.shape();
            for key in &held {
                assert!(e.add_field(key, Value::Null).is_some());
            }
            let mut computed = Entries::new();
            for key in &held {
                assert!(computed.set(key, Value::Null).is_none());
            }
            assert_eq!(computed.shape(), to);
            computed.insert("nobody-wrote-this".into(), Value::Null);
            assert_eq!((computed.shape(), computed.len()), (NONE, 4));
            none("a key put");
            // By a place that knows the shape.
            let two = record(&["x", "y"]);
            let mut known = two.clone();
            known.add_known(&held[2], Value::Int(3), to);
            assert_eq!(known.shape(), to);
            let mut literal = Entries::with_capacity(3);
            let values = [Value::Int(1), Value::Null, Value::Int(3)];
            literal.fill_known(to, |map| {
                values.into_iter().for_each(|value| map.push_value(value));
                Some(())
            });
            assert_eq!(literal.shape(), to);
            none("a shape that is known");
            // Read and written, as an instruction that names a field does it
            // and as machine code does.
            for (place, key) in held.iter().enumerate() {
                assert_eq!(literal.find_field(key), Some(place));
                assert!(literal.field(place).is_some() && literal.value_at(place).is_some());
                *literal.field_mut(place).expect("a field") = Value::Int(5);
                *literal.value_at_mut(place).expect("a field") = Value::Int(6);
            }
            assert_eq!(literal.find_field("w"), None);
            assert!(literal.record_mut().is_some());
            assert_eq!(literal.values().len() + literal.values_mut().len(), 6);
            none("a field by its place");
            // Copied, and changed in every way that ends a shape.
            let copy = literal.clone();
            let like = copy.like(|_| Value::Null);
            assert_eq!([copy.shape(), like.shape()], [to; 2]);
            let mut less = copy.clone();
            assert!(less.shift_remove("y").is_some());
            let mut from_data = copy.clone();
            from_data.reshape();
            assert_eq!([less.shape(), from_data.shape()], [NONE; 2]);
            assert!(less.keys().eq([&held[0], &held[2]]) && from_data.keys().eq(&held));
            from_data.read_by_name();
            assert_eq!(from_data.shape(), to);
            none("a copy");
            drop((
                e, computed, two, known, literal, copy, like, less, from_data,
            ));
            none("a drop");

            // Who wants the keys has a list made of them, one for each shape,
            // and has the same one from there on. One who writes under a key
            // that he has worked out, and that's there, is such a one.
            let mut e = record(&["x", "y", "z"]);
            for key in &held {
                assert!(e.set(key, Value::Null).is_some());
                assert!(e.insert(Text::from(&**key), Value::Null).is_some());
                assert_eq!(lists_made(), 1);
            }
            assert!(e.keys().eq(&held));
            assert_eq!(lists_made(), 1);
            let list = keys_of(to);
            for _ in 0..3 {
                assert_eq!(e.get_index(1).map(|(k, _)| &**k), Some("y"));
                assert_eq!(e.clone().get_index_of("z"), Some(2));
                assert!(record(&["x", "y", "z"]).contains_key("x"));
                assert!(std::ptr::eq(keys_of(to), list));
                assert_eq!(record(&["x", "y"]).last().map(|(k, _)| &**k), Some("y"));
                assert_eq!(lists_made(), 2);
            }
            // A map with no key, and one whose keys are its own, ask for none.
            assert!(Entries::new().keys().next().is_none());
            assert_eq!(of_data(&["x", "y", "w"]).keys().len(), 3);
            assert_eq!(lists_made(), 2);
        })
        .join()
        .expect("no list but for who asked");
    }

    #[test]
    fn a_map_from_data_keeps_its_values_where_they_lie_when_it_gets_its_shape() {
        let mut e = of_data(&["x", "y", "z"]);
        let copy = e.clone();
        assert!(copy.shares_keys_with(&e));
        let lie = |e: &Entries| -> (Vec<*const Value>, Option<usize>) {
            let at = e.values().map(|v| v as *const Value).collect();
            (at, e.row_room())
        };
        let before = lie(&e);
        e.read_by_name();
        assert_ne!(e.shape(), NONE);
        assert!(e.beside().own_keys().is_empty(), "the keys are the shape's");
        assert_eq!(lie(&e), before, "the values moved");
        let read: Vec<String> = e.iter().map(|(k, v)| format!("{k}{}", v.repr())).collect();
        assert_eq!(read, ["x0", "y1", "z2"]);
        // The copy asks for itself, and has its keys until then.
        assert_eq!(copy.shape(), NONE);
        assert!(copy.keys().eq(e.keys()));
        // The same where there is no shape for it: the keys stay its own.
        let long = "n".repeat(NAME + 1);
        let mut e = of_data(&["x", &long]);
        let before = lie(&e);
        e.read_by_name();
        assert_eq!((e.shape(), lie(&e)), (NONE, before));
        assert_eq!(e.keys().map(|k| &**k).collect::<Vec<_>>(), ["x", &long]);
    }

    #[test]
    fn a_field_is_found_on_the_way_up_the_tree_as_it_is_in_the_list() {
        std::thread::spawn(|| {
            let name = |i: usize| match i % 3 {
                0 => format!("f{i:02}"),
                1 => format!("f{i}"),
                _ => "f".repeat(i),
            };
            let mut e = Entries::new();
            for n in 0..SHORT {
                let found = |e: &Entries| -> Vec<Option<usize>> {
                    let all = (0..SHORT + 1).map(|i| e.find_field(&name(i)));
                    all.chain([e.find_field("")]).collect()
                };
                let up = found(&e);
                assert_eq!(lists_made(), n.saturating_sub(1), "a list for a lookup");
                for (i, at) in up.iter().enumerate() {
                    assert_eq!(*at, (i < n).then_some(i), "{} of {n}", name(i));
                }
                assert_eq!(e.keys().len(), n);
                assert_eq!(lists_made(), n);
                assert_eq!(found(&e), up, "in the list, of {n}");
                e.add_field(&name(n), Value::Null);
                assert_ne!(e.shape(), NONE);
            }
        })
        .join()
        .expect("every field was found both ways");
    }

    #[test]
    fn a_key_a_shape_has_makes_no_child_of_it() {
        // A tree of its own, so that each shape has the children it is given here.
        std::thread::spawn(|| {
            let base = record(&["id", "name", "at"]);
            // With no child, with a few, and with so many that they are in a
            // table, a key the map has is put over where it is.
            for children in [0, 3, SCAN, SCAN + 1, 40] {
                for n in kids_of(base.shape())..children {
                    base.clone().add_field(&format!("k{n}"), Value::Null);
                }
                assert_eq!(in_a_table(base.shape()), children > SCAN);
                let before = shapes();
                for (place, key) in ["id", "name", "at"].iter().enumerate() {
                    let mut e = base.clone();
                    assert!(e.add_field(*key, Value::Int(7)).is_some());
                    assert!(e.set(&Text::from(*key), Value::Int(8)).is_some());
                    let (at, old) = e.insert_full(Text::from(*key), Value::Int(9));
                    assert_eq!((at, old.map(|v| v.repr())), (place, Some("8".to_string())));
                    assert_eq!((e.shape(), e.len()), (base.shape(), 3));
                }
                assert_eq!(shapes(), before, "{children} children");
                assert_eq!(kids_of(base.shape()), children);
            }
        })
        .join()
        .expect("a key was put over");
    }

    #[test]
    fn the_entry_past_a_row_makes_a_table_and_a_map_never_goes_back() {
        let keys: Vec<String> = (0..MAX_KEYS + 3).map(|n| format!("f{n}")).collect();
        let mut e = Entries::new();
        let mut shapes = Vec::new();
        for (n, k) in keys.iter().enumerate() {
            e.add_field(k, Value::Int(n as i64));
            // A table from the entry past a row; a shape up to the most
            // keys a shape has, in the row and in the table alike.
            assert_eq!(e.table().is_some(), n >= RECORD, "after {} keys", n + 1);
            assert_eq!(e.shape() != NONE, n < MAX_KEYS, "after {} keys", n + 1);
            if e.shape() != NONE {
                assert_eq!(names(e.shape()), keys[..n + 1], "after {} keys", n + 1);
            }
            shapes.push(e.shape());
            // Every key so far is there, in its place, the last one too.
            for (i, k) in keys.iter().enumerate().take(n + 1) {
                assert_eq!(e.get_index_of(k), Some(i), "{k} after {} keys", n + 1);
                assert_eq!(e.get(k).map(Value::repr), Some(i.to_string()));
                assert_eq!(e.get_index(i).map(|(k, _)| &**k), Some(k.as_str()));
            }
            assert_eq!(e.last().map(|(k, _)| &**k), Some(k.as_str()));
        }
        // The same keys again, by name, by a key the script computes and
        // by the shape a map took before: the same shapes, through the
        // entry that makes the table and up to the last shape there is.
        let (mut named, mut computed, mut known) = (Entries::new(), Entries::new(), Entries::new());
        for (n, k) in keys.iter().enumerate() {
            let key: Key = Text::from(k.as_str());
            named.add_field(&key, Value::Null);
            computed.insert(Text::clone(&key), Value::Null);
            match shapes[n] {
                NONE => drop(known.add_field(&key, Value::Null)),
                to => known.add_known(&key, Value::Null, to),
            }
            for map in [&named, &computed, &known] {
                assert_eq!(map.shape(), shapes[n], "after {} keys", n + 1);
                assert_eq!(map.table().is_some(), n >= RECORD, "after {} keys", n + 1);
                assert_eq!(map.len(), n + 1);
            }
        }
        // A table has no shape, whatever is put into it and however: one
        // made with room for more than a row, written by name with keys
        // a row has a shape for, is a dictionary from its first key.
        let mut table = Entries::with_capacity(RECORD + 1);
        assert!(table.table().is_some());
        assert_eq!(table.shape(), NONE);
        for (n, k) in keys[..6].iter().enumerate() {
            let key: Key = Text::from(k.as_str());
            match n % 3 {
                0 => drop(table.add_field(k, Value::Null)),
                1 => drop(table.insert(Text::clone(&key), Value::Null)),
                _ => drop(table.set(&key, Value::Null)),
            }
            assert_eq!(table.shape(), NONE, "after {} keys", n + 1);
        }
        // A key put by a shape the caller knew of a row: no shape here.
        table.add_known("f6", Value::Null, shapes[6]);
        assert_eq!((table.shape(), table.len()), (NONE, 7));
        assert!(table.add_field("f3", Value::Int(3)).is_some());
        assert!(table.insert("f5".into(), Value::Int(5)).is_some());
        assert_eq!((table.shape(), table.len()), (NONE, 7));
        assert_eq!(table.get_index_of("f5"), Some(5));
        assert_eq!(table.clone().shape(), NONE);
        assert_eq!(table.like(|_| Value::Null).shape(), NONE);
        // Keys taken out until few are left: still a table, still in order.
        for k in &keys[2..MAX_KEYS + 1] {
            assert!(e.shift_remove(k).is_some());
        }
        assert_eq!(e.len(), 4);
        assert!(e.table().is_some(), "a map never goes back");
        assert_eq!(e.shape(), NONE);
        let left: Vec<&str> = e.keys().map(|k| &**k).collect();
        assert_eq!(left, ["f0", "f1", "f33", "f34"]);
        // A copy of it is what it is.
        assert!(e.clone().table().is_some());
        // Emptied, it is a new map: a row, with the root shape.
        e.clear();
        assert!(e.table().is_none());
        assert_eq!(e.shape(), EMPTY);
        e.add_field("f0", Value::Null);
        assert_eq!(e.shape(), shapes[0]);
        // Room for more than a row is a table at once, with no shape;
        // room for a row is a row of that room, in one block.
        let big = Entries::with_capacity(RECORD + 1);
        assert!(big.table().is_some());
        assert_eq!(big.shape(), NONE);
        let row = Entries::with_capacity(RECORD);
        assert!(row.table().is_none());
        assert_eq!((row.row().capacity(), row.shape()), (RECORD, EMPTY));
        // Entries made elsewhere: a row up to the line, a table past it.
        for n in [0, 1, RECORD, RECORD + 1, 40] {
            let made: IndexMap<String, Value> = (0..n)
                .map(|i| (format!("m{i}"), Value::Int(i as i64)))
                .collect();
            let mut e = NewEntries::from(made.clone());
            assert_eq!(
                e.table().is_some(),
                n > RECORD,
                "{n} entries made elsewhere"
            );
            assert_eq!(e.len(), n);
            let back = e.into_inner();
            assert_eq!(
                back.keys().collect::<Vec<_>>(),
                made.keys().collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn a_long_key_past_a_rows_first_entries_makes_a_table() {
        std::thread::spawn(|| {
            // Keys of one length that begin and end alike, as paths with
            // one extension do, and short ones.
            let long =
                |n: usize| -> Key { Text::from(format!("/srv/data/host-{:02}/metrics.json", n)) };
            let short = |n: usize| -> Key { Text::from(format!("s{n}")) };
            assert!(long(0).len() > SHORT);
            // The first few entries of a row may be as long as they are,
            // by every way in, and such a row has its shape.
            let mut by_name = Entries::new();
            let mut by_key = Entries::new();
            for n in 0..FEW {
                by_name.add_field(&long(n), Value::Int(n as i64));
                by_key.set(&long(n), Value::Int(n as i64));
            }
            assert!(by_name.table().is_none() && by_key.table().is_none());
            assert_ne!(by_name.shape(), NONE);
            let before = shapes();
            // One more makes a table, in order, with no shape, and by
            // name it asks the tree for nothing.
            let to = by_name.shape();
            let mut by_known = by_name.clone();
            let mut by_insert = by_name.clone();
            by_name.add_field(&long(FEW), Value::Int(FEW as i64));
            by_key.set(&long(FEW), Value::Int(FEW as i64));
            by_known.add_known(&long(FEW), Value::Int(FEW as i64), to);
            by_insert.insert(long(FEW), Value::Int(FEW as i64));
            for e in [&by_name, &by_key, &by_known, &by_insert] {
                assert!(e.table().is_some(), "a long key past the first few");
                assert_eq!((e.shape(), e.len()), (NONE, FEW + 1));
                for n in 0..=FEW {
                    assert_eq!(e.get_index_of(&long(n)), Some(n));
                    assert_eq!(e.get(&long(n)).map(Value::repr), Some(n.to_string()));
                }
                assert!(e.get(&long(40)).is_none());
            }
            assert_eq!(shapes(), before, "a shape was made for a table");
            // A key at the line stays in the row; one byte more does not.
            let at_line: Key = Text::from("k".repeat(SHORT));
            let past_line: Key = Text::from("k".repeat(SHORT + 1));
            let mut row = Entries::new();
            for n in 0..FEW {
                row.insert(short(n), Value::Null);
            }
            row.insert(Text::clone(&at_line), Value::Null);
            assert!(row.table().is_none());
            // A long key that is there already is put over where it is.
            let mut early = Entries::new();
            early.insert(Text::clone(&past_line), Value::Int(1));
            for n in 0..FEW + 3 {
                early.insert(short(n), Value::Null);
            }
            assert!(early.table().is_none());
            assert!(early
                .insert(Text::clone(&past_line), Value::Int(2))
                .is_some());
            assert!(early.set(&past_line, Value::Int(3)).is_some());
            assert!(early.add_field(&past_line, Value::Int(4)).is_some());
            assert!(early.table().is_none(), "a key put over made a table");
            assert_eq!(early.get_index_of(&past_line), Some(0));
            row.insert(Text::clone(&past_line), Value::Null);
            assert!(row.table().is_some());
            assert_eq!(row.len(), FEW + 2);
            // Entries made elsewhere, and collected: a row where a row
            // would have taken each key in its turn.
            let made = |keys: Vec<Key>| -> IndexMap<String, Value> {
                keys.iter().map(|k| (k.to_string(), Value::Null)).collect()
            };
            let all_short: Vec<Key> = (0..RECORD).map(short).collect();
            let long_first: Vec<Key> = (0..FEW).map(long).chain((0..9).map(short)).collect();
            let long_late: Vec<Key> = (0..FEW).map(short).chain([long(0)]).collect();
            for (keys, table) in [(all_short, false), (long_first, false), (long_late, true)] {
                assert_eq!(
                    NewEntries::from(made(keys.clone())).table().is_some(),
                    table
                );
                let collected: NewEntries =
                    keys.iter().map(|k| (Text::clone(k), Value::Null)).collect();
                assert_eq!(collected.table().is_some(), table);
                assert_eq!(collected.len(), keys.len());
            }
        })
        .join()
        .expect("a row took what a row takes");
    }

    #[test]
    fn a_map_made_of_data_has_no_shape_and_asks_the_tree_nothing() {
        std::thread::spawn(|| {
            let made = record(&["x", "y"]);
            let before = shapes();
            let mut row = Entries::unshaped(2);
            assert_eq!(row.shape(), NONE);
            row.insert("x".into(), Value::Int(1));
            row.insert("y".into(), Value::Int(2));
            // The tree leads there, and the map did not follow it.
            assert_eq!(row.shape(), NONE);
            assert_ne!(made.shape(), NONE);
            row.add_field("z", Value::Int(3));
            assert_eq!((row.shape(), shapes()), (NONE, before));
            // Emptied by `clear`, it is the new map a `{}` is.
            let mut none = Entries::unshaped(0);
            assert_eq!(none.shape(), NONE);
            none.clear();
            assert_eq!(none.shape(), EMPTY);
        })
        .join()
        .expect("no shape was made");
    }

    /// A map that is full when it gets a key moves its values elsewhere. Its shape says so once,
    /// and only when somebody listens: a script that makes its own objects pays for one look at
    /// a word.
    #[test]
    fn a_shape_is_heard_once_and_only_by_who_listens() {
        std::thread::spawn(|| {
            let full = |names: &[&str]| {
                let mut e = Entries::with_capacity(names.len());
                for name in names {
                    e.add_field(*name, Value::Null);
                }
                assert_eq!(e.row_room(), Some(names.len()));
                e
            };
            let gets = |names: &[&str], key: &str| {
                let mut e = full(names);
                let had = DataKeys(Has::Shape(e.shape()));
                e.add_field(key, Value::Null);
                had.more()
            };
            let was = grown();
            assert_ne!(was, 0);
            assert_eq!((gets(&["a", "b"], "c"), grown()), (0, was));
            listen();
            assert_eq!(gets(&["a", "b"], "c"), 1);
            let once = grown();
            assert_ne!(once, was);
            // Not again, and not for a map that has room, or none in its own block.
            assert_eq!((gets(&["a", "b"], "c"), grown()), (1, once));
            assert_eq!((gets(&["a", "b"], "d"), grown()), (1, once));
            let mut empty = Entries::new();
            empty.add_field("x", Value::Null);
            let mut roomy = Entries::with_capacity(3);
            for name in ["u", "v", "w"] {
                roomy.add_field(name, Value::Null);
            }
            assert_eq!(grown(), once);
            // Two whose numbers end in the same six bits: the second is heard the next time.
            let mut kinds: Vec<(u32, String)> = Vec::new();
            let (first, second) = loop {
                let name = format!("k{}", kinds.len());
                let shape = full(&[&name]).shape();
                let same = |(other, _): &&(u32, String)| other % u64::BITS == shape % u64::BITS;
                if let Some((_, other)) = kinds.iter().find(same) {
                    break (other.clone(), name);
                }
                kinds.push((shape, name));
            };
            listen();
            assert_eq!(gets(&[&first], "z"), 1);
            assert_eq!(gets(&[&second], "z"), 0);
            listen();
            assert_eq!(gets(&[&second], "z"), 1);
        })
        .join()
        .expect("a shape is heard once");
    }

    #[test]
    fn a_key_is_shared_and_never_copied() {
        std::thread::spawn(|| {
            let held: Vec<Key> = (0..RECORD + 4)
                .map(|n| Text::from(format!("h{n}")))
                .collect();
            let shared = |e: &Entries, upto: usize| {
                for (i, k) in held.iter().enumerate().take(upto) {
                    let (have, _) = e.get_index(i).expect("an entry");
                    assert!(Text::ptr_eq(have, k), "{k} is a copy");
                }
            };
            // Put by `insert`, by name and by a known shape: the string
            // the caller holds is the key, in a row and in a table.
            let mut by_insert = Entries::new();
            let mut by_name = Entries::new();
            let mut by_set = Entries::new();
            for (n, k) in held.iter().enumerate() {
                by_insert.insert(Text::clone(k), Value::Int(n as i64));
                by_name.add_field(k, Value::Int(n as i64));
                by_set.set(k, Value::Int(n as i64));
                shared(&by_insert, n + 1);
                shared(&by_name, n + 1);
                shared(&by_set, n + 1);
            }
            assert!(
                by_insert.table().is_some()
                    && by_name.table().is_some()
                    && by_set.table().is_some()
            );
            // A key put where it is by a caller that keeps it: the map's
            // own string stays, and the caller's is not held.
            for k in &held {
                let other: Key = Text::from(&**k);
                assert!(by_set.set(&other, Value::Null).is_some());
                assert_eq!(Text::count(&other), 1, "{k}: kept for a key that was there");
            }
            shared(&by_set, held.len());
            let mut few = Entries::new();
            few.set(&held[0], Value::Int(1));
            let other: Key = Text::from(&*held[0]);
            assert_eq!(
                few.set(&other, Value::Int(2)).map(|v| v.repr()),
                Some("1".to_string())
            );
            assert_eq!(Text::count(&other), 1);
            shared(&few, 1);
            // The shape's own keys are those strings too.
            let mut row = Entries::new();
            for k in &held[..3] {
                row.add_field(k, Value::Null);
            }
            for (k, of_shape) in held.iter().zip(keys(row.shape())) {
                assert!(Text::ptr_eq(k, &of_shape), "the tree copied {k}");
            }
            let to = row.shape();
            let mut known = Entries::new();
            known.add_field(&held[0], Value::Null);
            known.add_field(&held[1], Value::Null);
            known.add_known(&held[2], Value::Null, to);
            shared(&known, 3);
            assert_eq!(known.shape(), to);
            // A copy, a row like it, and a map taken apart and collected
            // again share them; a replaced value keeps the key it had.
            shared(&by_name.clone(), held.len());
            shared(&row.clone(), 3);
            shared(&row.like(|_| Value::Null), 3);
            shared(&by_name.like(|_| Value::Null), held.len());
            let again: Key = Text::from("h1");
            row.insert(Text::clone(&again), Value::Int(7));
            row.add_field(&again, Value::Int(8));
            shared(&row, 3);
            assert_eq!(Text::count(&again), 1, "a key put twice was kept");
            // A name that is text alone takes the key its shape has: two
            // maps written with the same names hold one string for each.
            let a = record(&["p", "q", "r"]);
            let b = record(&["p", "q", "r"]);
            let of_shape = keys(a.shape());
            for (i, of_shape) in of_shape.iter().enumerate() {
                let (ka, _) = a.get_index(i).expect("an entry");
                let (kb, _) = b.get_index(i).expect("an entry");
                assert!(Text::ptr_eq(ka, kb) && Text::ptr_eq(ka, of_shape));
            }
            let mut c = record(&["p", "q"]);
            c.add_known("r", Value::Null, a.shape());
            let (kc, _) = c.get_index(2).expect("an entry");
            assert!(Text::ptr_eq(kc, &of_shape[2]));
        })
        .join()
        .expect("every key was shared");
    }

    #[test]
    fn the_values_lie_at_one_step_in_one_block() {
        // What `Host::fields` hands native code: the first value's
        // address and the distance to the second place every value.
        for n in [
            1,
            2,
            3,
            5,
            RECORD,
            RECORD + 1,
            MAX_KEYS,
            MAX_KEYS + 1,
            3 * MAX_KEYS,
        ] {
            let mut e = Entries::new();
            for i in 0..n {
                e.add_field(&format!("v{i}"), Value::Int(i as i64));
            }
            let at: Vec<usize> = e.values_mut().map(|v| v as *mut Value as usize).collect();
            assert_eq!(at.len(), n);
            let step = at.get(1).map_or(0, |second| second - at[0]);
            if n > 1 {
                assert!(
                    step >= std::mem::size_of::<Value>(),
                    "{n}: a step of {step}"
                );
            }
            for (i, value) in at.iter().enumerate() {
                assert_eq!(*value, at[0] + i * step, "{n}: value {i}");
            }
            // A row is its values, with nothing between them.
            if n > 1 && n <= RECORD {
                assert_eq!(step, STEP);
                assert_eq!(step, 16);
            }
            // What is read is what lies there.
            let read: Vec<usize> = e.values().map(|v| v as *const Value as usize).collect();
            assert_eq!(read, at);
            let by_place: Vec<usize> = (0..n)
                .map(|i| e.get_index(i).expect("an entry").1 as *const Value as usize)
                .collect();
            assert_eq!(by_place, at);
        }
    }

    #[test]
    fn what_a_map_has_beside_its_values_is_two_words() {
        // Which kind it is and its shape, and the address of its keys or its
        // table.
        assert_eq!(std::mem::size_of::<Beside>(), 8 + size_of::<usize>());
    }

    fn names(shape: u32) -> Vec<String> {
        keys(shape).iter().map(|k| k.to_string()).collect()
    }

    #[test]
    fn maps_given_the_same_keys_in_the_same_order_have_one_shape() {
        assert_eq!(Entries::new().shape(), EMPTY);
        let a = record(&["x", "y", "vx"]);
        let b = record(&["x", "y", "vx"]);
        assert_ne!(a.shape(), NONE);
        assert_eq!(a.shape(), b.shape());
        assert_eq!(names(a.shape()), ["x", "y", "vx"]);
        // A prefix is the shape on the way there; another order and
        // another key are other shapes.
        let prefix = record(&["x", "y"]);
        assert_ne!(prefix.shape(), a.shape());
        assert_eq!(names(prefix.shape()), ["x", "y"]);
        let other_order = record(&["y", "x", "vx"]);
        assert_ne!(other_order.shape(), NONE);
        assert_ne!(other_order.shape(), a.shape());
        assert_ne!(record(&["x", "y", "vy"]).shape(), a.shape());
        // A key's place in a map is its place in the shape's keys.
        for (i, k) in keys(a.shape()).iter().enumerate() {
            assert_eq!(a.get_index_of(k), Some(i));
        }
    }

    #[test]
    fn a_value_put_where_a_key_is_leaves_the_shape() {
        let mut a = record(&["x", "y"]);
        let shape = a.shape();
        assert!(a.add_field("x", Value::Int(9)).is_some());
        assert!(a.insert("y".into(), Value::Int(8)).is_some());
        *a.get_mut("x").expect("there") = Value::Int(7);
        if let Some((_, v)) = a.get_index_mut(1) {
            *v = Value::Int(6);
        }
        for v in a.values_mut() {
            *v = Value::Null;
        }
        assert_eq!(a.shape(), shape);
        assert_eq!(a.len(), 2);
    }

    #[test]
    fn a_shape_comes_before_the_ones_that_have_a_key_more() {
        let mut m = Entries::new();
        let mut shapes = vec![m.shape()];
        for key in ["before-a", "before-b", "before-c"] {
            m.add_field(key, Value::Null);
            shapes.push(m.shape());
        }
        for two in shapes.windows(2) {
            assert_eq!(before(two[1]), two[0]);
        }
        // Nothing comes before no key, nor before no shape.
        for shape in [EMPTY, NONE, u32::MAX] {
            assert_eq!(before(shape), NONE, "{shape}");
        }
    }

    #[test]
    fn a_key_a_script_computes_follows_the_tree_and_makes_no_shape() {
        // Nothing leads from the root under this key yet: no shape.
        let mut d = Entries::new();
        d.insert("k1".into(), Value::Int(1));
        assert_eq!(d.shape(), NONE);
        assert_eq!(d.get("k1").map(Value::repr), Some("1".to_string()));
        // And none again, whatever is added to it after.
        d.add_field("x", Value::Int(2));
        assert_eq!(d.shape(), NONE);
        // Where a record went first, the computed key follows.
        let made = record(&["x", "y"]);
        let mut e = Entries::new();
        e.insert("x".into(), Value::Int(1));
        e.insert("y".into(), Value::Int(2));
        assert_eq!(e.shape(), made.shape());
        e.insert("z".into(), Value::Int(3));
        assert_eq!(e.shape(), NONE, "nothing was ever added to it by name");
    }

    #[test]
    fn any_other_change_drops_the_shape() {
        let mut a = record(&["x", "y", "z"]);
        assert!(a.shift_remove("y").is_some());
        assert_eq!(a.shape(), NONE);
        assert_eq!(a.keys().map(|k| &**k).collect::<Vec<_>>(), ["x", "z"]);
        // A key that was not there takes nothing out and changes nothing.
        let mut b = record(&["x"]);
        let shape = b.shape();
        assert!(b.shift_remove("nope").is_none());
        assert_eq!(b.shape(), shape);
        // The shape given up: a key added after follows nothing.
        b.reshape().insert("w".into(), Value::Null);
        assert_eq!(b.shape(), NONE);
        assert_eq!(b.len(), 2);
        // Emptied, a map is a new map.
        b.clear();
        assert_eq!(b.shape(), EMPTY);
        // Entries made elsewhere came through no tree.
        let mut made = IndexMap::new();
        made.insert("x".to_string(), Value::Null);
        assert_eq!(NewEntries::from(made).shape(), NONE);
        assert_eq!(
            NewEntries::from(IndexMap::<String, Value>::new()).shape(),
            EMPTY
        );
        // A copy has the entries, so it has the shape.
        let c = record(&["x", "y"]);
        assert_eq!(c.clone().shape(), c.shape());
    }

    #[test]
    fn a_map_with_more_keys_than_a_record_has_is_a_dictionary() {
        let keys: Vec<String> = (0..MAX_KEYS + 1).map(|n| format!("f{n}")).collect();
        let mut e = Entries::new();
        for (n, k) in keys.iter().enumerate() {
            e.add_field(k, Value::Null);
            assert_eq!(e.shape() != NONE, n < MAX_KEYS, "after {} keys", n + 1);
        }
        assert_eq!(e.len(), MAX_KEYS + 1);
        // Every key is still found.
        assert!(keys.iter().all(|k| e.contains_key(k)));
        // The tree's own limit, asked for itself: a row stops at the
        // same count, so no map comes to ask it. A shape of as many
        // keys as a shape has takes no child, made or followed.
        let mut full = Entries::new();
        for k in &keys[..MAX_KEYS] {
            full.add_field(k, Value::Null);
        }
        assert_ne!(full.shape(), NONE);
        let before = shapes();
        assert_eq!(kid::<true>(full.shape(), "one-more", MAX_KEYS), NONE);
        assert_eq!(kid::<false>(full.shape(), "one-more", MAX_KEYS), NONE);
        assert_eq!(shapes(), before, "a shape of more keys than a shape has");
    }

    #[test]
    fn a_shape_too_many_keys_were_added_to_gets_no_more_children() {
        let base = record(&["id"]);
        let mut shapes = Vec::new();
        for n in 0..MAX_KIDS + 3 {
            let mut e = base.clone();
            e.add_field(&format!("k{n}"), Value::Null);
            shapes.push(e.shape());
        }
        assert!(shapes[..MAX_KIDS].iter().all(|s| *s != NONE));
        assert!(shapes[MAX_KIDS..].iter().all(|s| *s == NONE));
        // The children it has stay.
        let mut again = base.clone();
        again.add_field("k0", Value::Null);
        assert_eq!(again.shape(), shapes[0]);
        // The root is held to the same count: the first key of a
        // literal past it gives that literal no shape, and the map is
        // the map it would have been.
        let room = MAX_KIDS - kids_of(EMPTY);
        assert!(room > 0, "this thread's root is full");
        let firsts: Vec<NewEntries> = (0..MAX_KIDS + 3)
            .map(|n| {
                let mut e = Entries::new();
                e.add_field(&format!("first{n}"), Value::Int(n as i64));
                e.add_field("second", Value::Null);
                e
            })
            .collect();
        assert!(firsts[..room].iter().all(|e| e.shape() != NONE));
        assert!(firsts[room..].iter().all(|e| e.shape() == NONE));
        assert_eq!(kids_of(EMPTY), MAX_KIDS);
        for (n, e) in firsts.iter().enumerate() {
            let first = format!("first{n}");
            let keys: Vec<&str> = e.keys().map(|k| &**k).collect();
            assert_eq!(keys, [first.as_str(), "second"]);
        }
    }

    /// How many shapes this thread's tree holds, the two it starts with
    /// among them.
    fn shapes() -> usize {
        SHAPES.with(|tree| tree.borrow().nodes.len())
    }

    /// A map from data with these keys.
    fn of_data(keys: &[&str]) -> NewEntries {
        let mut e = Entries::unshaped(keys.len());
        for (n, key) in keys.iter().enumerate() {
            e.insert(Key::from(*key), Value::Int(n as i64));
        }
        assert_eq!(e.shape(), NONE);
        e
    }

    #[test]
    fn a_map_from_data_is_a_record_once_a_script_reads_it() {
        // A shape the script made, and one that is there for the data alone.
        let written = record(&["x", "y"]).shape();
        let mut e = of_data(&["x", "y"]);
        e.read_by_name();
        assert_eq!(e.shape(), written);
        let mut e = of_data(&["only-in-the-data", "y"]);
        e.read_by_name();
        assert_eq!(names(e.shape()), ["only-in-the-data", "y"]);
        // It asks once. A map that lost its shape goes without, whoever made it.
        let mut e = of_data(&["x", "y"]);
        e.read_by_name();
        e.shift_remove("y");
        e.read_by_name();
        assert_eq!(e.shape(), NONE);
        let mut e = record(&["x", "y"]);
        e.shift_remove("x");
        e.read_by_name();
        assert_eq!(e.shape(), NONE);
        let mut e = of_data(&["x", "y"]);
        e.shift_remove("x");
        e.read_by_name();
        assert_eq!(e.shape(), NONE);
        // A copy asks for itself, and one with other values in its places too.
        let mut e = of_data(&["x", "y"]);
        let (mut copy, mut like) = (e.clone(), e.like(|_| Value::Null));
        e.read_by_name();
        assert_eq!([copy.shape(), like.shape()], [NONE; 2]);
        copy.read_by_name();
        like.read_by_name();
        assert_eq!([e.shape(), copy.shape(), like.shape()], [written; 3]);
        // What a script puts there after goes on from it, as from any.
        let mut e = of_data(&["x"]);
        e.read_by_name();
        e.add_field("y", Value::Null);
        assert_eq!(e.shape(), written);
        // A table has none, and neither has a map of entries made elsewhere, till
        // it is asked.
        let many: Vec<String> = (0..=RECORD).map(|n| format!("k{n}")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        let mut e = of_data(&many);
        e.read_by_name();
        assert_eq!(e.shape(), NONE);
        let elsewhere = ["x", "y"].map(|key| (key.to_string(), Value::Null));
        let mut e = NewEntries::from(IndexMap::from(elsewhere));
        assert_eq!(e.shape(), NONE);
        e.read_by_name();
        assert_eq!(e.shape(), written);
    }

    /// A write under a key that is there has the shape's keys listed, as a read by a key has. So
    /// the next one finds the key among them and doesn't walk the tree. A field that the script
    /// names itself, and a key that's new, list nothing.
    #[test]
    fn a_key_that_is_written_again_is_found_without_the_tree() {
        let mut e = record(&["written", "again"]);
        let shape = e.shape();
        e.add_field("again", Value::Int(4));
        assert!(keys_at_hand(shape).is_none(), "nobody has asked for them");
        let had = e.set(&Key::from("again"), Value::Int(5));
        assert!(matches!(had, Some(Value::Int(4))));
        assert!(keys_at_hand(shape).is_some());
        assert_eq!(e.shape(), shape);
        assert!(matches!(e.get("again"), Some(Value::Int(5))));
        let mut e = record(&["one", "more"]);
        let shape = e.shape();
        assert!(e.set(&Key::from("than that"), Value::Null).is_none());
        assert!(keys_at_hand(shape).is_none());
    }

    /// `one.merge(other)`: a record that gets the keys of another is a record still. The first of
    /// its kind asks for its shape when a script reads a field of it by a name, and the next has
    /// it from the start.
    #[test]
    fn a_record_that_takes_another_in_is_a_record() {
        let merged = |one: &Entries, other: &Entries| {
            let mut all = one.copied();
            all.takes_in(other);
            assert!(all.holds());
            all
        };
        let (one, other) = (record(&["merged", "n"]), record(&["v", "w", "n"]));
        let mut first = merged(&one, &other);
        assert!(first.shape() == NONE && first.is_unasked());
        first.read_by_name();
        let shape = first.shape();
        assert_eq!(names(shape), ["merged", "n", "v", "w"]);
        for _ in 0..3 {
            let next = merged(&one, &other);
            assert_eq!((next.shape(), next.is_unasked()), (shape, false));
            // What the other has is over what was there.
            assert!(matches!(next.get("n"), Some(Value::Int(2))));
            assert!(matches!(next.get("w"), Some(Value::Int(1))));
        }
        // With nothing new it's a map of the shape that it had.
        let same = merged(&one, &record(&["n"]));
        assert_eq!((same.shape(), same.is_unasked()), (one.shape(), false));
        // An empty map that takes everything in is as one that is written so.
        let mut all = merged(&Entries::new(), &one);
        all.read_by_name();
        assert_eq!(names(all.shape()), ["merged", "n"]);
        // One from data that nobody has asked for its shape yet may be asked for it still.
        let mut all = merged(&of_data(&["read", "n"]), &other);
        assert!(all.shape() == NONE && all.is_unasked());
        all.read_by_name();
        assert_eq!(names(all.shape()), ["read", "n", "v", "w"]);
        // One whose keys come and go has lost its shape for good.
        let mut gone = record(&["merged", "n"]);
        gone.shift_remove("n");
        let mut all = merged(&gone, &other);
        assert!(!all.is_unasked());
        all.read_by_name();
        assert_eq!(all.shape(), NONE);
        // And too many keys for a shape are a table.
        let many: Vec<String> = (0..=RECORD).map(|n| format!("k{n}")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        let mut all = merged(&one, &of_data(&many));
        all.read_by_name();
        assert_eq!((all.shape(), all.len()), (NONE, RECORD + 3));
    }

    /// Maps from data share a list of their keys, and that keeps whether one of them was asked for
    /// its shape. One that gets another key has a list of its own from then on, which nobody has
    /// asked about.
    #[test]
    fn a_list_of_keys_that_is_copied_for_one_more_was_asked_by_nobody() {
        let asked = |map: &Entries| match map.beside().has() {
            Has::Keys {
                keys: Some(keys), ..
            } => keys.1.get(),
            _ => panic!("it has no list of keys"),
        };
        let keys = DataKeys::of(["kept", "once"].map(Text::from).to_vec());
        let came = || {
            let mut values = New::<crate::value::AList>::with_room(2);
            values.row_mut().extend([Value::Null, Value::Null]);
            Entries::came_with(&keys, values)
        };
        let (mut first, mut second, third) = (came(), came(), came());
        first.read_by_name();
        assert!(first.shape() != NONE && keys.were_asked() && asked(&third));
        second.insert("more".into(), Value::Null);
        assert!(!asked(&second) && asked(&third));
    }

    /// Merging makes no shape by itself, whatever is merged. Otherwise data could make more of them
    /// than it may: a map that was read has a shape once a script has asked it for one.
    #[test]
    fn whoever_merges_data_makes_no_shape() {
        let one = record(&["merged", "too"]);
        let mut from_data = of_data(&["read", "and", "asked"]);
        from_data.read_by_name();
        assert_ne!(from_data.shape(), NONE);
        let before = shapes();
        let mut all = one.copied();
        all.takes_in(&from_data);
        assert_eq!(shapes(), before);
        assert!(all.shape() == NONE && all.is_unasked());
    }

    #[test]
    fn a_map_that_repeats_another_has_its_shape() {
        let (mut first, mut second) = (of_data(&["p", "q"]), of_data(&["p", "q"]));
        first.read_by_name();
        second.repeats(&first);
        assert_ne!(first.shape(), NONE);
        assert_eq!(second.shape(), first.shape());
        assert_eq!(names(second.shape()), ["p", "q"]);
        assert!(!second.is_unasked());
        // Of one that nobody asked, it asks for itself.
        let (first, mut second) = (of_data(&["p", "q"]), of_data(&["p", "q"]));
        second.repeats(&first);
        assert!(second.shape() == NONE && second.is_unasked());
        // Of one that has none for good, it has none.
        let mut first = of_data(&["p", "q"]);
        first.shift_remove("q");
        let mut second = of_data(&["p"]);
        second.repeats(&first);
        second.read_by_name();
        assert_eq!([first.shape(), second.shape()], [NONE; 2]);
    }

    #[test]
    fn data_makes_so_many_shapes_and_leaves_room_for_the_scripts() {
        // A tree of its own: this fills what data may fill.
        let filled = || {
            let shape = |keys: &[&str]| {
                let mut e = of_data(keys);
                e.read_by_name();
                e.shape()
            };
            // Half of the children a shape may have, whatever their number.
            let firsts: Vec<String> = (0..2 * MAX_KIDS).map(|n| format!("k{n}")).collect();
            let has = firsts.iter().filter(|key| shape(&[key.as_str()]) != NONE);
            assert_eq!(has.count(), MAX_KIDS / 2);
            assert_eq!(kids_of(EMPTY), MAX_KIDS / 2);
            // They are found again, and the script's own go on.
            assert_ne!(shape(&["k0"]), NONE);
            assert_eq!(shape(&["k2000"]), NONE);
            assert_ne!(record(&["mine", "own"]).shape(), NONE);
            assert_ne!(shape(&["mine", "own"]), NONE);
            // A key longer than a name makes none; a script's does, and is found.
            let (name, long) = ("n".repeat(NAME), "n".repeat(NAME + 1));
            assert_ne!(shape(&["k0", &name]), NONE);
            assert_eq!(shape(&["k0", &long]), NONE);
            assert_ne!(record(&["k0", &long]).shape(), NONE);
            assert_ne!(shape(&["k0", &long]), NONE);
            // And no more than there may be, in all.
            let made = || SHAPES.with(|tree| tree.borrow().of_data);
            for first in &firsts[..MAX_KIDS / 2] {
                for second in 0..OF_DATA / (MAX_KIDS / 2) + 2 {
                    shape(&[first.as_str(), &format!("s{second}")]);
                }
            }
            assert_eq!(made(), OF_DATA);
            assert!(shapes() < OF_DATA + 16);
            assert_eq!(shape(&["mine", "other"]), NONE);
            assert_ne!(record(&["mine", "other"]).shape(), NONE);
            assert_ne!(shape(&["mine", "other"]), NONE);
        };
        std::thread::spawn(filled)
            .join()
            .expect("every shape as said");
    }

    /// How many children `shape` has.
    fn kids_of(shape: u32) -> usize {
        SHAPES.with(|tree| {
            let tree = tree.borrow();
            let kids = &tree.nodes[shape as usize].kids;
            match kids.last() {
                Some(&table) if table >= TABLE => tree.tables[(table - TABLE) as usize].len(),
                _ => kids.len(),
            }
        })
    }

    /// Whether `shape`'s children are in a table.
    fn in_a_table(shape: u32) -> bool {
        SHAPES.with(|tree| {
            let tree = tree.borrow();
            let kids = &tree.nodes[shape as usize].kids;
            // Only the last of a list may be a table's number, and
            // every other is a shape's.
            let children = &kids[..kids.len().saturating_sub(1)];
            assert!(children.iter().all(|k| (*k as usize) < tree.nodes.len()));
            assert!(kids
                .last()
                .is_none_or(|k| *k >= TABLE || (*k as usize) < tree.nodes.len()));
            kids.last().is_some_and(|k| *k >= TABLE)
        })
    }

    /// The child of `from`, a shape of `len` keys, under a key that is none
    /// of them.
    fn kid<const MAKE: bool>(from: u32, key: &str, len: usize) -> u32 {
        match child::<MAKE>(from, key, None, len) {
            Given::New(kid) => kid,
            Given::Had(at) => panic!("{key:?} is the shape's own key at {at}"),
        }
    }

    /// The child of `from` under `key` by what a child is: the one node
    /// with that parent and that key, looked for among every node.
    fn by_walking_the_tree(from: u32, key: &str) -> u32 {
        SHAPES.with(|tree| {
            let tree = tree.borrow();
            let mut found = tree.nodes.iter().enumerate().skip(EMPTY as usize + 1);
            let kid = found.find(|(_, n)| n.parent == from && &*n.key == key);
            assert!(found.all(|(_, n)| n.parent != from || &*n.key != key));
            kid.map_or(NONE, |(i, _)| i as u32)
        })
    }

    #[test]
    fn a_child_is_found_in_the_table_as_the_walk_finds_it() {
        // A tree of its own, so that each shape here has the children
        // this test gave it and no other.
        std::thread::spawn(children_found_both_ways)
            .join()
            .expect("every child was found");
    }

    fn children_found_both_ways() {
        // Keys that begin alike, keys of one word and of more, one that
        // is a start of another, and the empty key.
        let mut keys: Vec<String> = (0..300).map(|n| format!("k{n}")).collect();
        keys.extend((0..40).map(|n| format!("a-key-longer-than-a-word-{n}")));
        keys.extend(["", "k", "a-key-longer-than-a-word-"].map(String::from));
        // Two pairs with one hash each: the hasher fills a key's last
        // word with zeros, so a key and the same key with a zero byte
        // after it are told apart by the compare alone.
        keys.extend(["k\0", "\0"].map(String::from));
        let absent = [
            "k300",
            "K1",
            "a-key-longer-than-a-word",
            "k1 ",
            "nope",
            "k1\0",
        ];
        for under_the_root in [true, false] {
            let from = if under_the_root {
                EMPTY
            } else {
                record(&["id"]).shape()
            };
            let len = usize::from(!under_the_root);
            assert_eq!(kids_of(from), 0);
            let mut made = Vec::new();
            for (n, key) in keys.iter().enumerate() {
                // Asked for without making: not there yet.
                assert_eq!(kid::<false>(from, key, len), NONE, "{key:?}");
                let shape = kid::<true>(from, key, len);
                assert_ne!(shape, NONE, "{key:?}");
                assert_eq!(keys_of_last(shape), (from, key.clone()));
                made.push(shape);
                // The child past `SCAN` moves them all to the table.
                assert_eq!(kids_of(from), n + 1);
                assert_eq!(in_a_table(from), n + 1 > SCAN, "after {} children", n + 1);
                // Every child so far is the one it was, found with and
                // without making, and the one a walk of the tree finds.
                let around = [0, n / 2, n.saturating_sub(SCAN), n];
                let all = n <= 2 * SCAN || n + 1 == keys.len();
                for i in (0..=n).filter(|i| all || around.contains(i)) {
                    let found = kid::<false>(from, &keys[i], len);
                    assert_eq!(found, made[i], "{:?}", keys[i]);
                    let found = kid::<true>(from, &keys[i], len);
                    assert_eq!(found, made[i], "{:?}", keys[i]);
                    assert_eq!(by_walking_the_tree(from, &keys[i]), made[i]);
                }
                for key in absent {
                    assert_eq!(kid::<false>(from, key, len), NONE, "{key:?}");
                    assert_eq!(by_walking_the_tree(from, key), NONE);
                }
            }
            let mut different = made.clone();
            different.sort_unstable();
            different.dedup();
            assert_eq!(different.len(), keys.len());
        }
        // A record made after its shape's parent went to the table is
        // the record it was before.
        let before = record(&["k0", "x"]);
        assert_eq!(record(&["k0", "x"]).shape(), before.shape());
        assert_eq!(
            names(record(&["k299", "x", "y"]).shape()),
            ["k299", "x", "y"]
        );
    }

    /// The parent of `shape` and the key that makes it of that parent.
    fn keys_of_last(shape: u32) -> (u32, String) {
        SHAPES.with(|tree| {
            let tree = tree.borrow();
            let node = &tree.nodes[shape as usize];
            (node.parent, node.key.to_string())
        })
    }

    #[test]
    fn the_tree_holds_no_more_shapes_than_a_run_may_make() {
        // A tree of its own: this fills it, and a test's thread may be
        // another test's too.
        let filled = std::thread::spawn(|| {
            // Under each of 70 first keys, more second keys than a shape
            // takes: 70 x (1 + MAX_KIDS) shapes asked for, past the bound.
            // First, a shape with as many children as a list holds: its
            // next child would move them to a table.
            let full = record(&["full"]);
            for n in 0..SCAN {
                let mut e = full.clone();
                e.add_field(&format!("c{n}"), Value::Null);
                assert_ne!(e.shape(), NONE);
            }
            assert!(!in_a_table(full.shape()));
            let before = shapes();
            let (mut firsts, mut given, mut refused) = (0, 0, 0);
            for a in 0..70 {
                let base = record(&[format!("a{a}").as_str()]);
                firsts += usize::from(base.shape() != NONE);
                for b in 0..MAX_KIDS + 2 {
                    let mut e = base.clone();
                    e.add_field(&format!("b{b}"), Value::Int(b as i64));
                    assert_eq!(e.len(), 2);
                    assert!(e.contains_key(&format!("b{b}")));
                    if e.shape() == NONE {
                        refused += 1;
                    } else {
                        given += 1;
                        assert!(b < MAX_KIDS, "a{a} took a child past its limit");
                    }
                    assert!(shapes() <= MAX_SHAPES);
                }
            }
            assert_eq!(shapes(), MAX_SHAPES);
            assert!(refused > 70 * 2, "the bound was never reached");
            // What was made is still found, and nothing new is made: by
            // a literal's key, by a named field, or under a new parent.
            let mut old = record(&["a0", "b0"]);
            assert_ne!(old.shape(), NONE);
            assert_eq!(names(old.shape()), ["a0", "b0"]);
            old.add_field("one-more", Value::Null);
            assert_eq!(old.shape(), NONE);
            assert_eq!(record(&["never-written"]).shape(), NONE);
            // Nor does the shape whose list is full get its table.
            let mut next = full.clone();
            next.add_field("c-next", Value::Null);
            assert_eq!(next.shape(), NONE);
            assert!(!in_a_table(full.shape()));
            assert_eq!(kids_of(full.shape()), SCAN);
            let mut computed = Entries::new();
            computed.insert("a1".into(), Value::Null);
            assert_ne!(computed.shape(), NONE);
            computed.insert("never-written".into(), Value::Null);
            assert_eq!(computed.shape(), NONE);
            assert_eq!(shapes(), MAX_SHAPES);
            (firsts, given, refused, before)
        })
        .join()
        .expect("the tree filled without a panic");
        // Every shape but the two the tree starts with is a first key's
        // or one of those given under it.
        let (firsts, given, refused, before) = filled;
        assert!(firsts < 70, "the tree was full before the last first key");
        assert_eq!(before, 2 + 1 + SCAN);
        assert_eq!(firsts + given, MAX_SHAPES - before);
        assert_eq!(given + refused, 70 * (MAX_KIDS + 2));
    }
}
