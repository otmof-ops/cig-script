// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Shapes: which keys a map has, and in which order, as one number.
//!
//! A map is its entries in insertion order ([`Entries`]). Reading
//! `b.vx` finds `vx` among them: a hash of the name, a probe, a compare
//! of the key. Most maps a script reads fields of are records: every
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
//! ([`Entries::add_field`]). The keys a script computes (`m[k] = v`,
//! what `json.parse` reads) follow the tree where it already leads and
//! make nothing ([`Entries::insert`]), so the tree's size is bounded by
//! the keys written in the script, not by its data.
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
//! dictionary, not a record. A shape that [`MAX_KIDS`] different keys
//! were already added to gets no more children, and the tree holds at
//! most [`MAX_SHAPES`] shapes. In each case the map goes on without a
//! shape, which costs it what a map cost before there were shapes.

use crate::value::Value;
use indexmap::IndexMap;
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::rc::Rc;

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

/// One shape: the shape it was made from, and the key added to it.
struct Node {
    parent: u32,
    /// The key that makes this shape of its parent; empty for the root.
    key: Rc<str>,
    /// The shapes made of this one, one for each key added to it so
    /// far, while there are at most [`SCAN`]; past that, the one number
    /// that names their table ([`TABLE`]).
    kids: Vec<u32>,
}

/// The children of a shape with many, by key. A key here is one the
/// script wrote; a key from its data is only ever looked up.
type ByKey = HashMap<Rc<str>, u32, BuildHasherDefault<KeyHasher>>;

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
}

impl Tree {
    fn new() -> Tree {
        let root = || Node {
            parent: NONE,
            key: Rc::from(""),
            kids: Vec::new(),
        };
        Tree {
            nodes: vec![root(), root()],
            tables: Vec::new(),
        }
    }

    /// The child under `key` of `from`, whose children are in the table
    /// `table` names. With `make`, a child that is not there is made,
    /// unless `from` or the tree has all it may have.
    #[inline(never)]
    fn in_table(&mut self, from: u32, table: u32, key: &str, make: bool) -> u32 {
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
        let key: Rc<str> = Rc::from(key);
        by_key.insert(Rc::clone(&key), made);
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
    /// changed, when the tree has all the shapes it may have.
    ///
    /// Called, not inlined: it runs once for each shape of the run, and
    /// the walk it would lie in runs for every key put.
    #[inline(never)]
    fn grow(&mut self, from: u32, key: &str) -> u32 {
        if self.nodes.len() >= MAX_SHAPES {
            return NONE;
        }
        let (Ok(made), Some(node)) = (
            u32::try_from(self.nodes.len()),
            self.nodes.get(from as usize),
        ) else {
            return NONE;
        };
        let key: Rc<str> = Rc::from(key);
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
                by_key.insert(Rc::clone(&k.key), kid);
            }
            by_key.insert(Rc::clone(&key), made);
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
///
/// The walk is the whole of it. What a shape with many children
/// needs, and the making of a child, are two functions of the tree
/// that are called, not inlined here. `MAKE` is a parameter of the
/// function and not an argument so that there are two copies of it,
/// one for each function that puts a key, each with one caller: a
/// function with one caller is compiled into it, and so the walk lies
/// in the code of [`Entries::insert`] and of [`Entries::add_field`],
/// as it did when the walk was all there was. One copy with two
/// callers is called by both, and a lookup then pays for the call.
/// Marking the one copy `inline(always)` does not help: it is copied
/// into its callers before the thread-local's closure is inlined into
/// it, and the closure, then called from two places, stays a function.
/// What a lookup costs rests on this, and nothing in the language holds
/// the compiler to it: where it holds, a release binary has no symbol
/// `shape::child` (`nm -C`), and a change here is checked for that.
fn child<const MAKE: bool>(from: u32, key: &str, len: usize) -> u32 {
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
                None => return tree.in_table(from, kid, key, MAKE),
            }
        }
        if !MAKE {
            return NONE;
        }
        tree.grow(from, key)
    })
}

/// The keys of shape `shape`, first to last: for tests and for saying
/// what a shape is. Empty for [`NONE`] and for [`EMPTY`].
pub fn keys(shape: u32) -> Vec<Rc<str>> {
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
            out.push(Rc::clone(&node.key));
            at = node.parent;
        }
        out.reverse();
        out
    })
}

/// The most keys a map is looked through for one of them. Counted, a
/// lookup of a key of two letters, found or not: by its hash about 230
/// instructions whatever the map holds; key by key 20 to 90 at up to eight.
const LOOKED_THROUGH: usize = 8;

/// A map's entries, in insertion order, and its shape.
///
/// It reads as the `IndexMap` it holds (every walk: it derefs to it), but
/// for the lookups of a key, which are its own. It is changed only through the functions here, each
/// of which keeps the shape true: one that adds a key at the end moves
/// the shape along the tree, one that puts a value where a key already
/// is leaves it, and anything else drops it.
#[derive(Default)]
pub struct Entries {
    map: IndexMap<String, Value>,
    shape: u32,
    /// The end of this map's drop ([`crate::drops`]): the last field.
    _leave: crate::drops::Leave,
}

impl Entries {
    /// No entries: the root shape.
    pub fn new() -> Entries {
        Entries {
            map: IndexMap::new(),
            shape: EMPTY,
            _leave: crate::drops::Leave::new(),
        }
    }

    /// No entries, with room for `n`.
    pub fn with_capacity(n: usize) -> Entries {
        Entries {
            map: IndexMap::with_capacity(n),
            shape: EMPTY,
            _leave: crate::drops::Leave::new(),
        }
    }

    /// The map's shape, or [`NONE`].
    #[inline(always)]
    pub fn shape(&self) -> u32 {
        self.shape
    }

    /// The place of `key`. A map of a few keys is looked through and not
    /// asked by a hash: making one of a key costs more than comparing it
    /// with each ([`LOOKED_THROUGH`]). The question which of the two is part
    /// of the caller, and each of the two is a function of its own: so a
    /// large map costs a caller one compare, and the fast loop holds no
    /// loop over keys.
    #[inline(always)]
    pub fn get_index_of(&self, key: &str) -> Option<usize> {
        match self.map.len() <= LOOKED_THROUGH {
            true => self.place_among_few(key),
            false => self.map.get_index_of(key),
        }
    }

    /// The value under `key`, looked for as [`Entries::get_index_of`] does.
    #[inline(always)]
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self.map.len() <= LOOKED_THROUGH {
            true => self.value_among_few(key),
            false => self.map.get(key),
        }
    }

    /// Is there a `key`?
    #[inline(always)]
    pub fn contains_key(&self, key: &str) -> bool {
        self.get_index_of(key).is_some()
    }

    #[inline(never)]
    fn place_among_few(&self, key: &str) -> Option<usize> {
        self.map.keys().position(|k| k == key)
    }

    #[inline(never)]
    fn value_among_few(&self, key: &str) -> Option<&Value> {
        self.map.iter().find(|(k, _)| *k == key).map(|(_, v)| v)
    }

    /// `map[key] = value`: the value that was there, if the key was.
    /// A new key goes at the end, and the shape follows the tree where
    /// it already leads there; it makes no shape.
    pub fn insert(&mut self, key: String, value: Value) -> Option<Value> {
        self.put(key, value).1
    }

    /// [`Entries::insert`], with the entry's place.
    pub fn insert_full(&mut self, key: String, value: Value) -> (usize, Option<Value>) {
        self.put(key, value)
    }

    /// `map.name = value` for a key the script names itself (a literal's
    /// key, a field assigned by name): as [`Entries::insert`], and a new
    /// key makes its shape where the tree has none for it yet.
    pub fn add_field(&mut self, name: &str, value: Value) -> Option<Value> {
        if self.shape == NONE {
            return self.map.insert(name.to_string(), value);
        }
        // One lookup for both cases: the key goes in, or its value is
        // replaced, and only a key that was new moves the shape.
        let len = self.map.len();
        let (_, old) = self.map.insert_full(name.to_string(), value);
        if old.is_none() {
            self.shape = child::<true>(self.shape, name, len);
        }
        old
    }

    /// `map.name = value` for a key a map of this shape does not hold,
    /// by a caller that added it to a map of this shape before and kept
    /// the shape that map had after, `to`: the tree is not asked again.
    /// `to` must be what [`Entries::add_field`] gave for this shape and
    /// this key.
    pub fn add_known(&mut self, name: &str, value: Value, to: u32) {
        debug_assert!(!self.map.contains_key(name));
        self.map.insert(name.to_string(), value);
        self.shape = to;
    }

    fn put(&mut self, key: String, value: Value) -> (usize, Option<Value>) {
        if self.shape == NONE {
            return self.map.insert_full(key, value);
        }
        let len = self.map.len();
        match self.map.entry(key) {
            indexmap::map::Entry::Occupied(mut e) => (e.index(), Some(e.insert(value))),
            indexmap::map::Entry::Vacant(e) => {
                self.shape = child::<false>(self.shape, e.key(), len);
                e.insert(value);
                (len, None)
            }
        }
    }

    /// The value under `key`, to change it in place.
    #[inline(always)]
    pub fn get_mut(&mut self, key: &str) -> Option<&mut Value> {
        match self.map.len() <= LOOKED_THROUGH {
            true => {
                let at = self.place_among_few(key)?;
                self.map.get_index_mut(at).map(|(_, value)| value)
            }
            false => self.map.get_mut(key),
        }
    }

    /// The entry at `index`, its value to change in place.
    #[inline]
    pub fn get_index_mut(&mut self, index: usize) -> Option<(&String, &mut Value)> {
        self.map.get_index_mut(index)
    }

    /// Every value, to change in place.
    pub fn values_mut(&mut self) -> indexmap::map::ValuesMut<'_, String, Value> {
        self.map.values_mut()
    }

    /// Every entry, its value to change in place.
    pub fn iter_mut(&mut self) -> indexmap::map::IterMut<'_, String, Value> {
        self.map.iter_mut()
    }

    /// Take `key` out, the entries after it moving up: no shape after.
    pub fn shift_remove(&mut self, key: &str) -> Option<Value> {
        let gone = self.map.shift_remove(key);
        if gone.is_some() {
            self.shape = NONE;
        }
        gone
    }

    /// No entries: the root shape again.
    pub fn clear(&mut self) {
        self.map.clear();
        self.shape = EMPTY;
    }

    /// The entries themselves, for a change this type has no function
    /// for: the map has no shape after it.
    pub fn reshape(&mut self) -> &mut IndexMap<String, Value> {
        self.shape = NONE;
        &mut self.map
    }

    /// The entries, the map given up.
    pub fn into_inner(mut self) -> IndexMap<String, Value> {
        std::mem::take(&mut self.map)
    }
}

impl Drop for Entries {
    /// A value can be a map, so the entries are dropped no deeper on
    /// the stack however deep the map is nested ([`crate::drops`]).
    #[inline(always)]
    fn drop(&mut self) {
        if !crate::drops::enter() {
            crate::drops::later_all(&mut self.map);
        }
    }
}

impl std::ops::Deref for Entries {
    type Target = IndexMap<String, Value>;

    #[inline(always)]
    fn deref(&self) -> &IndexMap<String, Value> {
        &self.map
    }
}

impl From<IndexMap<String, Value>> for Entries {
    /// Entries made elsewhere: an empty map has the root shape, any
    /// other none (its keys did not come through the tree).
    fn from(map: IndexMap<String, Value>) -> Entries {
        let shape = if map.is_empty() { EMPTY } else { NONE };
        Entries {
            map,
            shape,
            _leave: crate::drops::Leave::new(),
        }
    }
}

impl Clone for Entries {
    /// The same entries have the same shape.
    fn clone(&self) -> Entries {
        Entries {
            map: self.map.clone(),
            shape: self.shape,
            _leave: crate::drops::Leave::new(),
        }
    }
}

impl Extend<(String, Value)> for Entries {
    /// Each entry as [`Entries::insert`] puts it.
    fn extend<I: IntoIterator<Item = (String, Value)>>(&mut self, entries: I) {
        for (key, value) in entries {
            self.insert(key, value);
        }
    }
}

impl<'a> IntoIterator for &'a Entries {
    type Item = (&'a String, &'a Value);
    type IntoIter = indexmap::map::Iter<'a, String, Value>;

    fn into_iter(self) -> Self::IntoIter {
        self.map.iter()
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
        // maps on both sides of the size that is looked through.
        let key = |i: usize| match i % 3 {
            0 => format!("k{i:03}"),
            1 => format!("k{i}"),
            _ => "k".repeat(i),
        };
        for n in 0..=2 * LOOKED_THROUGH + 1 {
            let mut e = Entries::new();
            for i in 0..n {
                e.insert(key(i), Value::Int(i as i64));
            }
            assert_eq!(e.len(), n, "the keys differ");
            for i in 0..n + 3 {
                let k = key(i);
                let by_hash = e.map.get_index_of(k.as_str());
                assert_eq!(by_hash.is_some(), i < n);
                assert_eq!(e.get_index_of(&k), by_hash, "{k} of {n}");
                assert_eq!(e.contains_key(&k), i < n, "{k} of {n}");
                let there = |v: Option<&Value>| v.map(|v| v.repr());
                let want = (i < n).then(|| i.to_string());
                assert_eq!(there(e.get(&k)), want, "{k} of {n}");
                assert_eq!(there(e.get_mut(&k).map(|v| &*v)), want, "{k} of {n}");
            }
            for absent in ["", "k0", "K000", "zz"] {
                assert_eq!(e.get_index_of(absent), e.map.get_index_of(absent));
            }
        }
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
        assert!(a.insert("y".to_string(), Value::Int(8)).is_some());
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
    fn a_key_a_script_computes_follows_the_tree_and_makes_no_shape() {
        // Nothing leads from the root under this key yet: no shape.
        let mut d = Entries::new();
        d.insert("k1".to_string(), Value::Int(1));
        assert_eq!(d.shape(), NONE);
        assert_eq!(d.get("k1").map(Value::repr), Some("1".to_string()));
        // And none again, whatever is added to it after.
        d.add_field("x", Value::Int(2));
        assert_eq!(d.shape(), NONE);
        // Where a record went first, the computed key follows.
        let made = record(&["x", "y"]);
        let mut e = Entries::new();
        e.insert("x".to_string(), Value::Int(1));
        e.insert("y".to_string(), Value::Int(2));
        assert_eq!(e.shape(), made.shape());
        e.insert("z".to_string(), Value::Int(3));
        assert_eq!(e.shape(), NONE, "nothing was ever added to it by name");
    }

    #[test]
    fn any_other_change_drops_the_shape() {
        let mut a = record(&["x", "y", "z"]);
        assert!(a.shift_remove("y").is_some());
        assert_eq!(a.shape(), NONE);
        assert_eq!(a.keys().map(String::as_str).collect::<Vec<_>>(), ["x", "z"]);
        // A key that was not there takes nothing out and changes nothing.
        let mut b = record(&["x"]);
        let shape = b.shape();
        assert!(b.shift_remove("nope").is_none());
        assert_eq!(b.shape(), shape);
        // The entries themselves, changed by hand.
        b.reshape().insert("w".to_string(), Value::Null);
        assert_eq!(b.shape(), NONE);
        // Emptied, a map is a new map.
        b.clear();
        assert_eq!(b.shape(), EMPTY);
        // Entries made elsewhere came through no tree.
        let mut made = IndexMap::new();
        made.insert("x".to_string(), Value::Null);
        assert_eq!(Entries::from(made).shape(), NONE);
        assert_eq!(Entries::from(IndexMap::new()).shape(), EMPTY);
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
            let keys: Vec<&str> = e.keys().map(String::as_str).collect();
            assert_eq!(keys, [first.as_str(), "second"]);
        }
    }

    /// How many shapes this thread's tree holds, the two it starts with
    /// among them.
    fn shapes() -> usize {
        SHAPES.with(|tree| tree.borrow().nodes.len())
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
                assert_eq!(child::<false>(from, key, 1), NONE, "{key:?}");
                let shape = child::<true>(from, key, 1);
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
                    assert_eq!(child::<false>(from, &keys[i], 1), made[i], "{:?}", keys[i]);
                    assert_eq!(child::<true>(from, &keys[i], 1), made[i], "{:?}", keys[i]);
                    assert_eq!(by_walking_the_tree(from, &keys[i]), made[i]);
                }
                for key in absent {
                    assert_eq!(child::<false>(from, key, 1), NONE, "{key:?}");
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
            computed.insert("a1".to_string(), Value::Null);
            assert_ne!(computed.shape(), NONE);
            computed.insert("never-written".to_string(), Value::Null);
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
