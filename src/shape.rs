// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Shapes: which keys a map has, and in which order, as one number.
//!
//! A map is its entries in insertion order ([`Entries`]): a row of them
//! while it has few keys, a table by the key's hash past that. Reading
//! `b.vx` finds `vx` among them: a walk of the row with a compare of
//! each key, or a hash of the name, a probe and a compare. Most maps a
//! script reads fields of are records: every
//! `{x: .., y: .., vx: ..}` a loop makes has the same keys in the same
//! order, and `vx` is the third of each. A **shape** says that in one
//! word. Two maps have the same shape when they got the same keys in
//! the same order, by a literal or by adding fields one at a time, and
//! a site that last read `.vx` from a map of shape 17 at place 2 reads
//! the next map of shape 17 at place 2 with one compare: no hash, no
//! key looked at.
//!
//! Shapes are a second layer over the entries, not another way of
//! keeping them. A map's entries are what they were, in the order they
//! were; its shape is a number beside them that is kept when a key is
//! added where the tree of shapes can follow, and dropped ([`NONE`])
//! whenever the entries change any other way. A map without a shape is
//! read as every map was before there were shapes.
//!
//! **The tree.** A shape is a node: its parent (the shape before its
//! last key was added) and that key. The root ([`EMPTY`]) is the shape
//! of a map with no key. Adding key `k` to a map of shape `s` gives the
//! child of `s` under `k`. A node is never changed or removed, so a
//! shape, once given, means the same keys for the whole run.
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
//! shape, which costs it what a map cost before there were shapes.

mod table;

use crate::value::{Text, Value};
use indexmap::IndexMap;
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::rc::Rc;
use table::Table;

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
    key: Text,
    /// The shapes made of this one, one for each key added to it so
    /// far, while there are at most [`SCAN`]; past that, the one number
    /// that names their table ([`TABLE`]).
    kids: Vec<u32>,
}

/// The children of a shape with many, by key. A key here is one the
/// script wrote; a key from its data is only ever looked up.
type ByKey = HashMap<Text, u32, BuildHasherDefault<KeyHasher>>;

/// FxHash's mixing step, a multiply and a rotate per word, as the
/// scopes hash their names (`interp::env`), with the high half folded
/// into the low at the end. The table places a key by its hash's low
/// bits, and a multiply leaves the low bits of short keys that begin
/// alike (`k1`, `k2`, ..) nearly the same; the high half differs.
#[derive(Default)]
struct KeyHasher(u64);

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
        let root = || Node {
            parent: NONE,
            key: Text::new(""),
            kids: Vec::new(),
        };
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
        self.nodes.push(Node {
            parent: from,
            key,
            kids: Vec::new(),
        });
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
        self.nodes.push(Node {
            parent: from,
            key,
            kids: Vec::new(),
        });
        made
    }
}

thread_local! {
    static SHAPES: RefCell<Tree> = RefCell::new(Tree::new());
}

/// The shape of a map of shape `from`, holding `len` keys, once `key`,
/// which it does not hold, is added at its end: the child of `from`
/// under `key`. With `MAKE`, a child that is not there yet is made;
/// without, there is no shape for it. [`NONE`] as well when `from` is
/// none, or the map is past what a shape describes (see the module).
/// A child that is made keeps `held` as its key, the string the caller
/// holds, where there is one, and a copy of `key` where there is not.
///
/// The walk is the whole of it. What a shape with many children
/// needs, and the making of a child, are two functions of the tree
/// that are called, not inlined here. `MAKE` is a parameter of the
/// function and not an argument so that there are two copies of it,
/// one for each function that puts a key, each with one caller: a
/// function with one caller is compiled into it, and so the walk lies
/// in the code under [`Entries::insert`] and under [`Entries::add_field`],
/// as it did when the walk was all there was. One copy with two
/// callers is called by both, and a lookup then pays for the call.
/// Marking the one copy `inline(always)` does not help: it is copied
/// into its callers before the thread-local's closure is inlined into
/// it, and the closure, then called from two places, stays a function.
/// What a lookup costs rests on this, and nothing in the language holds
/// the compiler to it: where it holds, a release binary has no symbol
/// `shape::child` (`nm -C`), and a change here is checked for that.
fn child<const MAKE: bool>(from: u32, key: &str, held: Option<&Key>, len: usize) -> u32 {
    if from == NONE || len >= MAX_KEYS {
        return NONE;
    }
    SHAPES.with(|tree| {
        let Ok(mut tree) = tree.try_borrow_mut() else {
            return NONE;
        };
        let tree = &mut *tree;
        let Some(node) = tree.nodes.get(from as usize) else {
            return NONE;
        };
        for &kid in &node.kids {
            match tree.nodes.get(kid as usize) {
                Some(k) if &*k.key == key => return kid,
                Some(_) => {}
                // No shape's number: the children are in a table.
                None => return tree.in_table(from, kid, key, held, MAKE),
            }
        }
        if !MAKE {
            return NONE;
        }
        tree.grow(from, key, held)
    })
}

/// The key that makes `shape` of its parent: the last key of a map of
/// that shape. `None` for [`NONE`] and for [`EMPTY`].
fn last_key(shape: u32) -> Option<Key> {
    if shape <= EMPTY {
        return None;
    }
    SHAPES.with(|tree| {
        let tree = tree.try_borrow().ok()?;
        tree.nodes.get(shape as usize).map(|n| Text::clone(&n.key))
    })
}

/// Whether a map of shape `from` is one of shape `to` before it got its last key.
#[inline]
pub fn comes_before(from: u32, to: u32) -> bool {
    from != NONE
        && SHAPES.with(|tree| {
            let tree = tree.try_borrow().ok();
            let made = tree.as_ref().and_then(|tree| tree.nodes.get(to as usize));
            made.is_some_and(|node| node.parent == from)
        })
}

/// The keys of shape `shape`, first to last: for tests and for saying
/// what a shape is. Empty for [`NONE`] and for [`EMPTY`].
pub fn keys(shape: u32) -> Vec<Text> {
    SHAPES.with(|tree| {
        let Ok(tree) = tree.try_borrow() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut at = shape;
        while at > EMPTY {
            let Some(node) = tree.nodes.get(at as usize) else {
                break;
            };
            out.push(Text::clone(&node.key));
            at = node.parent;
        }
        out.reverse();
        out
    })
}

/// A key of a map: a string the script holds, not a copy of it.
pub type Key = Text;

/// The most keys a map holds as a row: as many as a shape has
/// ([`MAX_KEYS`]). A map with a shape is a row, and a field is read by
/// its place in the row with one check of the index.
///
/// A lookup of a key walks the row and compares; a table hashes the key
/// and probes. A row has no table to make, fill and free, and no hash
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
/// one length and 15% cheaper for keys of several. A call of a method
/// on a map looks for a field of that name first, which is a miss: a
/// walk of the row, or a hash.
pub const RECORD: usize = MAX_KEYS;

/// The bytes from one value of a row to the next: an entry, a key and a
/// value. Native code is told how far a field lies from the first
/// (`vm::learn`), never this.
pub(crate) const STEP: usize = std::mem::size_of::<(Key, Value)>();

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

/// The room a map's table is made with when it leaves the row: what a
/// table of twice the row's slots holds before it grows.
const SPILL: usize = RECORD + RECORD * 3 / 4;

/// A key as the caller that adds one by name has it: its text, and the
/// string itself where the caller holds one.
pub trait Named {
    /// The key's text.
    fn text(&self) -> &str;

    /// The string the caller holds, which the map then shares; `None`
    /// for text that is no such string, for which the map takes the
    /// key its shape has, or makes one.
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
/// length mostly begin alike and end apart (`k10`, `k11`), and the C
/// library's compare, which this build's is a loop of single bytes,
/// would walk what they share for each key of the row.
#[inline(always)]
fn same(have: &Key, key: &str) -> bool {
    let (have, key) = (have.as_bytes(), key.as_bytes());
    have.len() == key.len()
        && (std::ptr::eq(have.as_ptr(), key.as_ptr()) || (have.last() == key.last() && have == key))
}

/// The place of `key` in a row.
#[inline(never)]
fn place_in_row(row: &[(Key, Value)], key: &str) -> Option<usize> {
    row.iter().position(|(k, _)| same(k, key))
}

/// The value under `key` in a row.
#[inline(never)]
fn value_in_row<'a>(row: &'a [(Key, Value)], key: &str) -> Option<&'a Value> {
    row.iter().find(|(k, _)| same(k, key)).map(|(_, v)| v)
}

/// The value under `key` in a row, to change it in place.
#[inline(never)]
fn slot_in_row<'a>(row: &'a mut [(Key, Value)], key: &str) -> Option<&'a mut Value> {
    row.iter_mut().find(|(k, _)| same(k, key)).map(|(_, v)| v)
}

/// `row.push((key, value))`. The room is asked for first: where there is some, nothing
/// can fail any more once the pair is made, and its parts go straight to their places.
/// By way of the stack they are written in pieces and read back in one, and the
/// processor waits for that. It was a quarter of the time an object took to make.
#[inline(always)]
fn push(row: &mut Vec<(Key, Value)>, key: Key, value: Value) {
    if row.len() < row.capacity() {
        row.push((key, value));
    } else {
        push_and_grow(row, key, value);
    }
}

#[inline(never)]
fn push_and_grow(row: &mut Vec<(Key, Value)>, key: Key, value: Value) {
    row.push((key, value));
}

/// The key a map takes for `name`: the string the caller holds, or one
/// made of the text.
#[inline]
fn key_of(name: &str, held: Option<&Key>) -> Key {
    held.map_or_else(|| Text::from(name), Text::clone)
}

/// A map's entries, in insertion order, and its shape.
///
/// A map of up to [`RECORD`] keys is a row: its entries one after the
/// other in one block, each a key and its value, with no table and no
/// hash. A key is looked for by walking the row. The entry that goes
/// past the row, or that brings a key longer than a row past its first
/// few entries takes, moves them all, in their order, into a table that
/// is asked by the key's hash (`table`, a file of its own, which says
/// how it keeps the order and what a removal costs); a map never goes
/// back to a row but by being emptied ([`Entries::clear`]). A table has
/// no shape: a map with a shape is a row, always. Nothing outside this
/// module sees which of the two a map is but by that: it is read and
/// changed through the functions here, and walked by one iterator. In
/// both, the values lie at one step in one block.
///
/// A key is a string that is shared, never copied: the constant of the
/// script that named it, the string a script computed, or the key of
/// another map.
///
/// Each function that changes a map keeps the shape true: one that adds
/// a key at the end moves the shape along the tree, one that puts a
/// value where a key already is leaves it, and anything else drops it.
///
/// Its layout is stated, because native code finds a record's values and
/// its shape by it ([`cig_native::block`]).
#[repr(C)]
pub struct Entries {
    /// The entries of a map that is a row. Empty when `many` holds them.
    row: Vec<(Key, Value)>,
    /// The entries of a map that went past [`RECORD`] keys.
    many: Option<Box<Table>>,
    shape: u32,
    /// It was made of data and has no shape, and nobody asked for one yet.
    unasked: bool,
    /// The end of this map's drop ([`crate::drops`]): the last field.
    _leave: crate::drops::Leave,
}

// What native code is compiled against, as far as cig's own types decide it:
// the row is the first thing in a map, its shape lies where the constant
// says, and an entry's value where it does. Where the library puts a vector's
// words and a cell's flag is asked before native code runs ([`agrees`]).
#[cfg(target_pointer_width = "64")]
const _: () = {
    use cig_native::block;
    use std::mem::offset_of;
    assert!(offset_of!(Entries, row) == 0);
    assert!(block::ROOM + offset_of!(Entries, shape) == block::SHAPE);
    assert!(STEP == block::ENTRY);
    assert!(offset_of!((Key, Value), 1) == block::ENTRY_VALUE);
};

/// Whether a map's block lies as native code reads it. The map this looks at
/// is given no shape: a shape is made in the thread's tree, and stays there.
pub(crate) fn agrees() -> bool {
    let mut row = Vec::with_capacity(5);
    row.extend(["a", "b"].map(|key| (Text::from(key), Value::Null)));
    let said = (row.as_ptr().cast(), row.capacity(), row.len());
    let map = Entries {
        row,
        many: None,
        shape: NONE,
        unasked: false,
        _leave: crate::drops::Leave::new(),
    };
    cig_native::block::agrees(&Rc::new(RefCell::new(map)), said)
}

impl Default for Entries {
    fn default() -> Entries {
        Entries::new()
    }
}

impl Entries {
    /// No entries: the root shape.
    pub fn new() -> Entries {
        Entries {
            row: Vec::new(),
            many: None,
            shape: EMPTY,
            unasked: false,
            _leave: crate::drops::Leave::new(),
        }
    }

    /// No entries, with room for `n` in one block. Room for more than a
    /// row holds makes the table at once, and so a map with no shape.
    pub fn with_capacity(n: usize) -> Entries {
        let mut made = Entries::new();
        made.make_room(n);
        made
    }

    /// Give a new map the room [`Entries::with_capacity`] makes one with:
    /// for a map that is made where it will lie.
    #[inline]
    pub fn make_room(&mut self, n: usize) {
        if n > RECORD {
            self.many = Some(Box::new(Table::with_capacity(n)));
            self.shape = NONE;
        } else {
            self.row.reserve_exact(n);
        }
    }

    /// The room a row has, and `None` of a table: for tests outside
    /// this module, which see nothing else of a map's store.
    #[cfg(test)]
    pub(crate) fn row_room(&self) -> Option<usize> {
        self.many.is_none().then(|| self.row.capacity())
    }

    /// No entries and no shape, with room for `n`: for a map the runtime
    /// makes of data (a row read from a file, a result's fields), whose
    /// keys ask the tree nothing while they are put. It gets its shape when
    /// somebody asks ([`Entries::read_by_name`]). One left empty has none
    /// either; [`Entries::clear`] makes it the new map a script's `{}` is.
    pub fn unshaped(n: usize) -> Entries {
        let mut made = Entries::new();
        made.for_data(n);
        made
    }

    /// Make a new map one of [`Entries::unshaped`]: for a map that is made where
    /// it will lie.
    #[inline]
    pub fn for_data(&mut self, n: usize) {
        self.make_room(n);
        self.is_of_data();
    }

    /// The map's shape, or [`NONE`].
    #[inline(always)]
    pub fn shape(&self) -> u32 {
        self.shape
    }

    /// The map has no shape, and may ask for one once.
    fn is_of_data(&mut self) {
        self.shape = NONE;
        self.unasked = true;
    }

    /// Whether this map came with data and nobody asked for its shape yet. The
    /// fast ways to a field leave such a one to the general way, which asks.
    #[inline(always)]
    pub fn is_unasked(&self) -> bool {
        self.unasked
    }

    /// A script reads a field of this map by a name it wrote, or is about to. A map
    /// from data that nobody asked before gets its shape, if there is one for it:
    /// this one and the next with these keys are read by the place.
    #[inline]
    pub fn read_by_name(&mut self) {
        if self.unasked {
            self.ask();
        }
    }

    #[cold]
    #[inline(never)]
    fn ask(&mut self) {
        self.unasked = false;
        if self.shape != NONE || self.many.is_some() || self.row.len() > MAX_KEYS {
            return;
        }
        self.shape = SHAPES.with(|tree| {
            let Ok(mut tree) = tree.try_borrow_mut() else {
                return NONE;
            };
            tree.of_record(self.row.iter().map(|(key, _)| key))
        });
    }

    /// This map was read from data and has the keys of `like`, in the same order:
    /// it has that one's shape.
    pub fn repeats(&mut self, like: &Entries) {
        debug_assert!(self.keys().eq(like.keys()));
        self.shape = like.shape;
        self.unasked = like.unasked;
    }

    /// How many entries.
    #[inline(always)]
    pub fn len(&self) -> usize {
        match &self.many {
            None => self.row.len(),
            Some(many) => many.len(),
        }
    }

    /// No entries?
    #[inline(always)]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The place of `key`: a row is walked, a table asked by the key's
    /// hash. The question which of the two is part of the caller, and
    /// each of the two is a function of its own, so the fast loop holds
    /// no loop over keys.
    ///
    /// A place is where the entry lies among the map's entries. In a row,
    /// and in a table nothing was removed from, that is its number among
    /// them; a table that had a key removed counts the gap the key left
    /// until its gaps are closed up, so a place is good for
    /// [`Entries::get_index`] at once and is no count of anything.
    #[inline(always)]
    pub fn get_index_of(&self, key: &str) -> Option<usize> {
        match &self.many {
            None => place_in_row(&self.row, key),
            Some(many) => many.get_index_of(key),
        }
    }

    /// The value under `key`, looked for as [`Entries::get_index_of`] does.
    #[inline(always)]
    pub fn get(&self, key: &str) -> Option<&Value> {
        match &self.many {
            None => value_in_row(&self.row, key),
            Some(many) => many.get(key),
        }
    }

    /// Is there a `key`?
    #[inline(always)]
    pub fn contains_key(&self, key: &str) -> bool {
        self.get_index_of(key).is_some()
    }

    /// The entry at the place `index`: in a row one check of the index,
    /// and the table is asked only where the row has no such place. None
    /// past the end, and none at a place a removed key left.
    #[inline(always)]
    pub fn get_index(&self, index: usize) -> Option<(&Key, &Value)> {
        match self.row.get(index) {
            Some((key, value)) => Some((key, value)),
            None => self.get_index_in_table(index),
        }
    }

    #[inline]
    fn get_index_in_table(&self, index: usize) -> Option<(&Key, &Value)> {
        self.many.as_ref()?.get_index(index)
    }

    /// The first entry at the place `index` or behind it, and its place: for a walk
    /// that stops in between and goes on later. A place that a removed key left has
    /// no entry, and is no end ([`Entries::get_index_of`]).
    #[inline]
    pub fn entry_from(&self, index: usize) -> Option<(usize, &Key, &Value)> {
        match &self.many {
            None => self
                .get_index(index)
                .map(|(key, value)| (index, key, value)),
            Some(many) => many.entry_from(index),
        }
    }

    /// The value at `index` of a map that has a shape, which is a row:
    /// one check of the index and nothing of the table. `None` past the
    /// row's end, and so for every table: a caller that has no shape to
    /// go by asks [`Entries::get_index`].
    #[inline(always)]
    pub fn field(&self, index: usize) -> Option<&Value> {
        match self.row.get(index) {
            Some((_, value)) => Some(value),
            None => None,
        }
    }

    /// [`Entries::field`], to change the value in place.
    #[inline(always)]
    pub fn field_mut(&mut self, index: usize) -> Option<&mut Value> {
        match self.row.get_mut(index) {
            Some((_, value)) => Some(value),
            None => None,
        }
    }

    /// The first entry.
    pub fn first(&self) -> Option<(&Key, &Value)> {
        match &self.many {
            None => self.get_index(0),
            Some(many) => many.first(),
        }
    }

    /// The last entry.
    pub fn last(&self) -> Option<(&Key, &Value)> {
        match &self.many {
            None => self.get_index(self.row.len().checked_sub(1)?),
            Some(many) => many.last(),
        }
    }

    /// `map[key] = value`: the value that was there, if the key was.
    /// A new key goes at the end, and the shape follows the tree where
    /// it already leads there; it makes no shape. The map keeps `key`
    /// itself when it is new.
    pub fn insert(&mut self, key: Key, value: Value) -> Option<Value> {
        self.put(key, value).1
    }

    /// [`Entries::insert`] of a key that a map from data does not hold, as the
    /// caller knows: nobody looks for it.
    #[inline]
    pub fn put_next(&mut self, key: Key, value: Value) {
        debug_assert!(self.shape == NONE && !self.contains_key(&key));
        self.push_new(key, value);
    }

    /// [`Entries::insert`], with the entry's place.
    pub fn insert_full(&mut self, key: Key, value: Value) -> (usize, Option<Value>) {
        self.put(key, value)
    }

    /// `map.name = value` for a key the script names itself (a literal's
    /// key, a field assigned by name): as [`Entries::insert`], and a new
    /// key makes its shape where the tree has none for it yet. A name
    /// the caller holds as a string is shared ([`Named`]); for a name
    /// that is text alone the map shares the key its shape has.
    #[inline]
    pub fn add_field<N: Named + ?Sized>(&mut self, name: &N, value: Value) -> Option<Value> {
        self.add(name.text(), name.held(), value)
    }

    /// `map.name = value` for a key a map of this shape does not hold,
    /// by a caller that added it to a map of this shape before and kept
    /// the shape that map had after, `to`: the tree is not asked again,
    /// and the map is not looked through. `to` must be what
    /// [`Entries::add_field`] gave for this shape and this key: a key
    /// the map holds already is not put over, it is there twice. Where
    /// the entry makes the map a table there is no shape, whatever `to`.
    #[inline]
    pub fn add_known<N: Named + ?Sized>(&mut self, name: &N, value: Value, to: u32) {
        debug_assert!(!self.contains_key(name.text()));
        let key = match name.held() {
            Some(key) => Text::clone(key),
            None => last_key(to).unwrap_or_else(|| Text::from(name.text())),
        };
        self.push_new(key, value);
        if self.many.is_none() {
            self.shape = to;
        }
    }

    fn put(&mut self, key: Key, value: Value) -> (usize, Option<Value>) {
        match &mut self.many {
            // A table: one hash finds the key or its place.
            Some(many) => return many.insert_full(key, value),
            None => {
                if let Some(at) = place_in_row(&self.row, &key) {
                    let slot = self.row.get_mut(at).map(|(_, slot)| slot);
                    return (at, slot.map(|slot| std::mem::replace(slot, value)));
                }
            }
        }
        (self.put_new(key, value), None)
    }

    /// A key a row does not hold, put at its end as [`Entries::insert`]
    /// puts one: the shape follows the tree. Its place.
    fn put_new(&mut self, key: Key, value: Value) -> usize {
        if self.shape != NONE {
            let len = self.row.len();
            self.shape = child::<false>(self.shape, &key, None, len);
        }
        self.push_new(key, value)
    }

    /// `map[key] = value` for a caller that holds the key and goes on
    /// holding it: as [`Entries::insert`], the value that was there if
    /// the key was. The map is looked through once, and the string is
    /// shared only where the key is new. Called, not inlined: the loops
    /// that store by a key hold nothing of a map's inside.
    #[inline(never)]
    pub fn set(&mut self, key: &Key, value: Value) -> Option<Value> {
        match &mut self.many {
            None => {
                if let Some((_, slot)) = self.row.iter_mut().find(|(k, _)| same(k, key)) {
                    return Some(std::mem::replace(slot, value));
                }
            }
            // A table: one hash finds the key or its place.
            Some(many) => return many.insert(Text::clone(key), value),
        }
        self.put_new(Text::clone(key), value);
        None
    }

    fn add(&mut self, name: &str, held: Option<&Key>, value: Value) -> Option<Value> {
        match &mut self.many {
            Some(many) => {
                return match held {
                    Some(key) => many.insert(Text::clone(key), value),
                    None => match many.get_mut(name) {
                        Some(slot) => Some(std::mem::replace(slot, value)),
                        None => many.insert(Text::from(name), value),
                    },
                };
            }
            None => {
                if let Some(slot) = slot_in_row(&mut self.row, name) {
                    return Some(std::mem::replace(slot, value));
                }
            }
        }
        // An entry that makes the map a table asks the tree nothing.
        let key = if self.shape == NONE || !self.takes(name.len()) {
            key_of(name, held)
        } else {
            let len = self.row.len();
            self.shape = child::<true>(self.shape, name, held, len);
            match held {
                Some(key) => Text::clone(key),
                // The shape's last key is this one: shared with the tree.
                None => last_key(self.shape).unwrap_or_else(|| Text::from(name)),
            }
        };
        self.push_new(key, value);
        None
    }

    /// Whether the row takes one entry more, with a key of `key_len`
    /// bytes: it is not full, and a key past [`SHORT`] is among its
    /// first [`FEW`].
    #[inline(always)]
    fn takes(&self, key_len: usize) -> bool {
        let at = self.row.len();
        at < FEW || (at < RECORD && key_len <= SHORT)
    }

    /// A key the map does not hold, put at its end: its place.
    #[inline(always)]
    fn push_new(&mut self, key: Key, value: Value) -> usize {
        if self.many.is_none() && self.takes(key.len()) {
            push(&mut self.row, key, value);
            return self.row.len() - 1;
        }
        self.push_past_row(key, value)
    }

    /// [`Entries::push_new`] for a table, and for the entry a row does
    /// not take (the one past [`RECORD`], or a long key past [`FEW`]),
    /// which makes one: the row's entries go into it in their order,
    /// `key` after them, and the map has no shape from then on.
    #[inline(never)]
    fn push_past_row(&mut self, key: Key, value: Value) -> usize {
        if let Some(many) = &mut self.many {
            return many.insert_full(key, value).0;
        }
        let mut many = Table::with_capacity(SPILL.max(self.row.len() + 1));
        // A row's keys differ, and `key` is none of them.
        for (k, v) in std::mem::take(&mut self.row) {
            many.push_new(k, v);
        }
        let at = many.push_new(key, value);
        self.many = Some(Box::new(many));
        self.shape = NONE;
        at
    }

    /// The value under `key`, to change it in place.
    #[inline(always)]
    pub fn get_mut(&mut self, key: &str) -> Option<&mut Value> {
        match &mut self.many {
            None => slot_in_row(&mut self.row, key),
            Some(many) => many.get_mut(key),
        }
    }

    /// The entry at `index`, its value to change in place: in a row,
    /// one check of the index, as [`Entries::get_index`].
    #[inline(always)]
    pub fn get_index_mut(&mut self, index: usize) -> Option<(&Key, &mut Value)> {
        if index < self.row.len() {
            let (key, value) = self.row.get_mut(index)?;
            return Some((&*key, value));
        }
        self.get_index_mut_in_table(index)
    }

    #[inline]
    fn get_index_mut_in_table(&mut self, index: usize) -> Option<(&Key, &mut Value)> {
        let (key, value) = self.many.as_mut()?.get_index_mut(index)?;
        Some((key, value))
    }

    /// Every entry, first to last.
    #[inline]
    pub fn iter(&self) -> Iter<'_> {
        Iter {
            row: self.row.iter(),
            many: self.many.as_ref().map(|many| many.iter()),
        }
    }

    /// Every key, first to last.
    #[inline]
    pub fn keys(&self) -> Keys<'_> {
        Keys(self.iter())
    }

    /// Every value, first to last.
    #[inline]
    pub fn values(&self) -> Values<'_> {
        Values(self.iter())
    }

    /// Every entry, its value to change in place.
    #[inline]
    pub fn iter_mut(&mut self) -> IterMut<'_> {
        IterMut {
            row: self.row.iter_mut(),
            many: self.many.as_mut().map(|many| many.iter_mut()),
        }
    }

    /// The shape of a record and its first field's value, which the others
    /// follow at one [`STEP`] each: what machine code finds a field by.
    /// `None` for a map with no shape or no entry. A map with a shape is a
    /// row, so nothing but the row is looked at: machine code asks this at
    /// every turn of a loop over records.
    #[inline(always)]
    pub(crate) fn record_mut(&mut self) -> Option<(u32, &mut Value)> {
        let shape = self.shape;
        if shape == NONE {
            return None;
        }
        self.row.first_mut().map(|(_, first)| (shape, first))
    }

    /// Every value, to change in place.
    #[inline]
    pub fn values_mut(&mut self) -> ValuesMut<'_> {
        ValuesMut(self.iter_mut())
    }

    /// A map with this one's keys in their places, shared, and at each
    /// place the value `value` gives for it: a row of a table that
    /// repeats its header. The same keys in the same order have the
    /// same shape, so the new map has this one's; no key is looked for
    /// and none is hashed.
    pub fn like(&self, mut value: impl FnMut(usize) -> Value) -> Entries {
        let row = self.row.iter().enumerate();
        let row = row.map(|(place, (key, _))| (Text::clone(key), value(place)));
        let row: Vec<(Key, Value)> = row.collect();
        // A copy of a table has no gap: its places are counts.
        let many = self.many.as_ref().map(|many| {
            let mut many = many.clone();
            for (place, (_, slot)) in many.iter_mut().enumerate() {
                *slot = value(place);
            }
            many
        });
        Entries {
            row,
            many,
            shape: self.shape,
            unasked: self.unasked,
            _leave: crate::drops::Leave::new(),
        }
    }

    /// Take `key` out: no shape after. The entries after it keep their
    /// order; in a row they move up, and in a table they stay where they
    /// lie, so that taking a key out of a large map costs what it costs
    /// to take one out of a small one.
    pub fn shift_remove(&mut self, key: &str) -> Option<Value> {
        let gone = match &mut self.many {
            Some(many) => many.remove(key),
            None => {
                let at = place_in_row(&self.row, key)?;
                Some(self.row.remove(at).1)
            }
        };
        if gone.is_some() {
            self.shape = NONE;
            self.unasked = false;
        }
        gone
    }

    /// No entries: the root shape again, and a row again.
    pub fn clear(&mut self) {
        self.row.clear();
        self.many = None;
        self.shape = EMPTY;
        self.unasked = false;
    }

    /// Give up the shape: for a caller that changes the map in a way
    /// its shape should not follow. The entries are as they were, and from
    /// there on the map is one from data.
    pub fn reshape(&mut self) -> &mut Entries {
        self.is_of_data();
        self
    }

    /// The entries as a map by `String`, the map given up: each key is
    /// copied. For a caller outside the runtime that wants a map of its
    /// own; inside it a map is walked ([`Entries::iter`]).
    pub fn into_inner(mut self) -> IndexMap<String, Value> {
        let mut out = IndexMap::with_capacity(self.len());
        let row = std::mem::take(&mut self.row);
        out.extend(row.into_iter().map(|(k, v)| (k.to_string(), v)));
        if let Some(many) = self.many.take() {
            out.extend((*many).into_entries().map(|(k, v)| (k.to_string(), v)));
        }
        out
    }

    /// What a drop too deep to drop its children where they are does:
    /// the entries are handed over whole.
    #[cold]
    #[inline(never)]
    fn hand_over(&mut self) {
        if !self.row.is_empty() {
            crate::drops::later_all(&mut self.row);
        }
        if self.many.is_some() {
            crate::drops::later_all(&mut self.many);
        }
    }
}

impl Drop for Entries {
    /// A value can be a map, so the entries are dropped no deeper on
    /// the stack however deep the map is nested ([`crate::drops`]).
    #[inline(always)]
    fn drop(&mut self) {
        if !crate::drops::enter() {
            self.hand_over();
        }
    }
}

impl From<IndexMap<String, Value>> for Entries {
    /// Entries made elsewhere: an empty map has the root shape, any
    /// other none (its keys did not come through the tree). Each key is
    /// copied into a string the map holds.
    fn from(map: IndexMap<String, Value>) -> Entries {
        if map.is_empty() {
            return Entries::new();
        }
        // A row where a row would have taken each key in its turn.
        let row = map.len() <= RECORD && map.keys().skip(FEW).all(|k| k.len() <= SHORT);
        let mut out = Entries::with_capacity(match row {
            true => map.len(),
            false => map.len().max(RECORD + 1),
        });
        let entries = map.into_iter().map(|(k, v)| (Key::from(k), v));
        // The keys of a map differ: each goes in without being looked for.
        match &mut out.many {
            Some(many) => {
                for (k, v) in entries {
                    many.push_new(k, v);
                }
            }
            None => out.row.extend(entries),
        }
        out.is_of_data();
        out
    }
}

impl Clone for Entries {
    /// The same entries have the same shape. The keys are shared.
    fn clone(&self) -> Entries {
        Entries {
            row: self.row.clone(),
            many: self.many.clone(),
            shape: self.shape,
            unasked: self.unasked,
            _leave: crate::drops::Leave::new(),
        }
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

impl FromIterator<(Key, Value)> for Entries {
    /// Each entry as [`Entries::insert`] puts it into an empty map.
    fn from_iter<I: IntoIterator<Item = (Key, Value)>>(entries: I) -> Entries {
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

/// A walk of a map's entries, first to last. A row is walked as the
/// slice it is; the table is asked only where the row has ended.
#[derive(Clone)]
pub struct Iter<'a> {
    row: std::slice::Iter<'a, (Key, Value)>,
    many: Option<table::Iter<'a>>,
}

impl<'a> Iterator for Iter<'a> {
    type Item = (&'a Key, &'a Value);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        match self.row.next() {
            Some((key, value)) => Some((key, value)),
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
        let acc = self
            .row
            .fold(init, |acc, (key, value)| f(acc, (key, value)));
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
            Some((key, value)) => Some((key, value)),
            None => self.many.as_mut()?.next_back(),
        }
    }
}

/// A walk of a map's keys, first to last.
#[derive(Clone)]
pub struct Keys<'a>(Iter<'a>);

impl<'a> Iterator for Keys<'a> {
    type Item = &'a Key;

    #[inline]
    fn next(&mut self) -> Option<&'a Key> {
        self.0.next().map(|(key, _)| key)
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.0.size_hint()
    }

    #[inline]
    fn fold<B, F: FnMut(B, Self::Item) -> B>(self, init: B, mut f: F) -> B {
        self.0.fold(init, |acc, (key, _)| f(acc, key))
    }
}

impl ExactSizeIterator for Keys<'_> {
    #[inline]
    fn len(&self) -> usize {
        self.0.len()
    }
}

impl DoubleEndedIterator for Keys<'_> {
    #[inline]
    fn next_back(&mut self) -> Option<Self::Item> {
        self.0.next_back().map(|(key, _)| key)
    }
}

/// A walk of a map's values, first to last.
#[derive(Clone)]
pub struct Values<'a>(Iter<'a>);

impl<'a> Iterator for Values<'a> {
    type Item = &'a Value;

    #[inline]
    fn next(&mut self) -> Option<&'a Value> {
        self.0.next().map(|(_, value)| value)
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.0.size_hint()
    }

    #[inline]
    fn fold<B, F: FnMut(B, Self::Item) -> B>(self, init: B, mut f: F) -> B {
        self.0.fold(init, |acc, (_, value)| f(acc, value))
    }
}

impl ExactSizeIterator for Values<'_> {
    #[inline]
    fn len(&self) -> usize {
        self.0.len()
    }
}

impl DoubleEndedIterator for Values<'_> {
    #[inline]
    fn next_back(&mut self) -> Option<Self::Item> {
        self.0.next_back().map(|(_, value)| value)
    }
}

/// A walk of a map's entries, each value to change in place.
pub struct IterMut<'a> {
    row: std::slice::IterMut<'a, (Key, Value)>,
    many: Option<table::IterMut<'a>>,
}

impl<'a> Iterator for IterMut<'a> {
    type Item = (&'a Key, &'a mut Value);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        match self.row.next() {
            Some((key, value)) => Some((&*key, value)),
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
pub struct ValuesMut<'a>(IterMut<'a>);

impl<'a> Iterator for ValuesMut<'a> {
    type Item = &'a mut Value;

    #[inline]
    fn next(&mut self) -> Option<&'a mut Value> {
        self.0.next().map(|(_, value)| value)
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.0.size_hint()
    }
}

impl ExactSizeIterator for ValuesMut<'_> {
    #[inline]
    fn len(&self) -> usize {
        self.0.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(keys: &[&str]) -> Entries {
        let mut e = Entries::new();
        for (n, k) in keys.iter().enumerate() {
            assert!(e.add_field(k, Value::Int(n as i64)).is_none());
        }
        e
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
            assert_eq!(e.many.is_some(), table, "a row of {n}");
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
        let (block, gaps) = match &e.many {
            Some(many) => {
                if let Err(what) = many.sound() {
                    panic!("{after}: {what}");
                }
                many.block()
            }
            None => (e.row.len(), 0),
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
            // A row's value by its place alone; a table gives none.
            let field = e.field(*place).map(shown);
            assert_eq!(field, e.many.is_none().then_some(*v), "{after}: field {i}");
        }
        // A place that is no entry's holds nothing.
        let mut held = places.iter().copied().peekable();
        for place in 0..block {
            if held.peek() == Some(&place) {
                held.next();
            } else {
                assert!(
                    e.get_index(place).is_none(),
                    "{after}: a gap at {place} reads"
                );
                assert!(
                    e.field(place).is_none(),
                    "{after}: a gap at {place} is a field"
                );
            }
        }
        assert!(e.field(block).is_none(), "{after}: no field there");
        assert!(e.get_index(block).is_none(), "{after}: past the end");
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
                assert!(e.many.is_none(), "{after}: a table with a shape");
                assert!(e.len() <= MAX_KEYS, "{after}: a shape of {}", e.len());
            }
        }
        // One of the two holds the entries; a row holds no more than a
        // row may.
        match &e.many {
            Some(many) => {
                assert!(e.row.is_empty(), "{after}: both hold entries");
                assert_eq!(many.len(), want.len());
            }
            None => {
                assert!(e.row.len() <= RECORD, "{after}: a row of {}", e.row.len());
                let long = e.row.iter().skip(FEW).find(|(k, _)| k.len() > SHORT);
                assert!(long.is_none(), "{after}: a long key far in a row");
            }
        }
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
        e.many.as_ref().map_or(0, |many| many.block().1)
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
                    if let Some(many) = &mut e.many {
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
                    e = Entries::from(out);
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
                            let row = e.many.is_none();
                            if let Some(slot) = e.field_mut(at) {
                                *slot = Value::Int(n + 1);
                                *was = n + 1;
                            }
                            assert_eq!(e.field(at).is_some(), row);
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
                    let end = match &e.many {
                        Some(many) => many.block().0,
                        None => e.row.len(),
                    };
                    assert!(e.get_index_mut(end).is_none());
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
            assert_eq!(e.many.is_some(), spilled, "{after}: row or table");
            met.shaped += usize::from(e.shape() != NONE && e.len() >= 2);
            met.tables += usize::from(e.many.is_some());
            met.shaped_tables += usize::from(e.many.is_some() && e.shape() != NONE);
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

    #[test]
    fn the_entry_past_a_row_makes_a_table_and_a_map_never_goes_back() {
        let keys: Vec<String> = (0..MAX_KEYS + 3).map(|n| format!("f{n}")).collect();
        let mut e = Entries::new();
        let mut shapes = Vec::new();
        for (n, k) in keys.iter().enumerate() {
            e.add_field(k, Value::Int(n as i64));
            // A table from the entry past a row; a shape up to the most
            // keys a shape has, in the row and in the table alike.
            assert_eq!(e.many.is_some(), n >= RECORD, "after {} keys", n + 1);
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
                assert_eq!(map.many.is_some(), n >= RECORD, "after {} keys", n + 1);
                assert_eq!(map.len(), n + 1);
            }
        }
        // A table has no shape, whatever is put into it and however: one
        // made with room for more than a row, written by name with keys
        // a row has a shape for, is a dictionary from its first key.
        let mut table = Entries::with_capacity(RECORD + 1);
        assert!(table.many.is_some());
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
        assert!(e.many.is_some(), "a map never goes back");
        assert_eq!(e.shape(), NONE);
        let left: Vec<&str> = e.keys().map(|k| &**k).collect();
        assert_eq!(left, ["f0", "f1", "f33", "f34"]);
        // A copy of it is what it is.
        assert!(e.clone().many.is_some());
        // Emptied, it is a new map: a row, with the root shape.
        e.clear();
        assert!(e.many.is_none());
        assert_eq!(e.shape(), EMPTY);
        e.add_field("f0", Value::Null);
        assert_eq!(e.shape(), shapes[0]);
        // Room for more than a row is a table at once, with no shape;
        // room for a row is a row of that room, in one block.
        let big = Entries::with_capacity(RECORD + 1);
        assert!(big.many.is_some());
        assert_eq!(big.shape(), NONE);
        let row = Entries::with_capacity(RECORD);
        assert!(row.many.is_none());
        assert_eq!((row.row.capacity(), row.shape()), (RECORD, EMPTY));
        // Entries made elsewhere: a row up to the line, a table past it.
        for n in [0, 1, RECORD, RECORD + 1, 40] {
            let made: IndexMap<String, Value> = (0..n)
                .map(|i| (format!("m{i}"), Value::Int(i as i64)))
                .collect();
            let e = Entries::from(made.clone());
            assert_eq!(e.many.is_some(), n > RECORD, "{n} entries made elsewhere");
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
            assert!(by_name.many.is_none() && by_key.many.is_none());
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
                assert!(e.many.is_some(), "a long key past the first few");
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
            assert!(row.many.is_none());
            // A long key that is there already is put over where it is.
            let mut early = Entries::new();
            early.insert(Text::clone(&past_line), Value::Int(1));
            for n in 0..FEW + 3 {
                early.insert(short(n), Value::Null);
            }
            assert!(early.many.is_none());
            assert!(early
                .insert(Text::clone(&past_line), Value::Int(2))
                .is_some());
            assert!(early.set(&past_line, Value::Int(3)).is_some());
            assert!(early.add_field(&past_line, Value::Int(4)).is_some());
            assert!(early.many.is_none(), "a key put over made a table");
            assert_eq!(early.get_index_of(&past_line), Some(0));
            row.insert(Text::clone(&past_line), Value::Null);
            assert!(row.many.is_some());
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
                assert_eq!(Entries::from(made(keys.clone())).many.is_some(), table);
                let collected: Entries =
                    keys.iter().map(|k| (Text::clone(k), Value::Null)).collect();
                assert_eq!(collected.many.is_some(), table);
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
            assert!(by_insert.many.is_some() && by_name.many.is_some() && by_set.many.is_some());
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
            // A row's step is an entry: a key and a value.
            if n > 1 && n <= RECORD {
                assert_eq!(step, std::mem::size_of::<(Key, Value)>());
                assert_eq!(step, 24);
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
    fn a_map_is_as_small_as_its_two_stores_make_it() {
        // The block a map is: its row, the table's address, its shape.
        assert_eq!(std::mem::size_of::<Entries>(), 40);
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
        for (i, from) in shapes.iter().enumerate() {
            for (j, to) in shapes.iter().enumerate() {
                assert_eq!(comes_before(*from, *to), j == i + 1, "{i} and {j}");
            }
            // No shape comes before none, and none before any.
            assert!(!comes_before(*from, NONE) && !comes_before(NONE, *from));
        }
        assert!(!comes_before(NONE, NONE) && !comes_before(EMPTY, u32::MAX));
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
        assert_eq!(Entries::from(made).shape(), NONE);
        assert_eq!(
            Entries::from(IndexMap::<String, Value>::new()).shape(),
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
        assert_eq!(
            child::<true>(full.shape(), "one-more", None, MAX_KEYS),
            NONE
        );
        assert_eq!(
            child::<false>(full.shape(), "one-more", None, MAX_KEYS),
            NONE
        );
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
        let firsts: Vec<Entries> = (0..MAX_KIDS + 3)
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
    fn of_data(keys: &[&str]) -> Entries {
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
        let mut e = Entries::from(IndexMap::from(elsewhere));
        assert_eq!(e.shape(), NONE);
        e.read_by_name();
        assert_eq!(e.shape(), written);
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
            assert_eq!(kids_of(from), 0);
            let mut made = Vec::new();
            for (n, key) in keys.iter().enumerate() {
                // Asked for without making: not there yet.
                assert_eq!(child::<false>(from, key, None, 1), NONE, "{key:?}");
                let shape = child::<true>(from, key, None, 1);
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
                    let found = child::<false>(from, &keys[i], None, 1);
                    assert_eq!(found, made[i], "{:?}", keys[i]);
                    let found = child::<true>(from, &keys[i], None, 1);
                    assert_eq!(found, made[i], "{:?}", keys[i]);
                    assert_eq!(by_walking_the_tree(from, &keys[i]), made[i]);
                }
                for key in absent {
                    assert_eq!(child::<false>(from, key, None, 1), NONE, "{key:?}");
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
