// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! The ways that objects went through their keys.
//!
//! A way is a key and the way before it. Objects that come with the same keys in
//! the same order go the same way, wherever they stand in a text, and share what
//! the first of them made of it: each key is one string, and all of them are one
//! list or one shape ([`DataKeys`]). A map that has a key twice goes no way, and
//! none does that has more keys than a row takes.
//!
//! **The next object most likely looks the same.** With each way lies what stood
//! in the text the last time somebody went on from there: the comma, the next key
//! in its quotes, the colon, and all blanks ([`Next`]). It is held against the
//! text before anything of a key is looked at. If it is there again, one compare
//! has read all of that. It reads it right: the same bytes mean the same where the
//! reader is at the same point, between two values of an object, or before the
//! first of one.
//!
//! **What lies with a way is never more than a guess,** but for the keys: where
//! the text goes on otherwise, the key is read and looked for by its hash.

use super::{fit, FEW};
use crate::held::New;
use crate::shape::{self, takes, DataKeys, Key};
use crate::value::{AList, Value};

/// Where every way begins, which is no key. It is the first in [`Ways::all`].
pub(super) const START: u32 = 0;

/// No way, in [`Ways::index`]: nobody looks for [`START`] there.
const FREE: u16 = START as u16;

/// The most ways there are, twice 64 bytes each. An object that would need one more goes none and
/// has its keys by itself. Texts as programs write them have a few dozen.
pub(super) const MOST: usize = 1024;

/// So many of them lie in one block, which stays where it is when there are more. (One list of all
/// would be the first block of its size in many a program, and again each time it grows, and the
/// heap begins 2 MB for each. Nothing here is larger than 8 KB.)
const BLOCK: usize = 64;

/// So many places have what the last object there began with ([`Ways::firsts`]). At any others the
/// first key is looked for by its hash.
const FIRSTS: usize = 128;

/// So many ways, and so many bytes of their keys, are kept for the next text.
const KEPT: usize = 512;
const KEPT_BYTES: usize = 4096;

/// The most room that a list or a map gets before it needs it.
pub(super) const ROOM: usize = 64;

pub(super) struct Ways {
    /// So many there are.
    many: usize,
    all: Vec<Vec<Way>>,
    /// How the text went on from each of them the last time. They lie by themselves, since most of
    /// a text asks for nothing else of a way.
    nexts: Vec<Box<[Next; BLOCK]>>,
    /// How the last object began at each place that had one ([`Way::first`]). The first of these
    /// is for the places that had none.
    firsts: Vec<Next>,
    /// Which of them it is, by the hash of the key and the way before; or [`FREE`].
    index: Vec<u16>,
    /// The bytes of all their keys.
    bytes: usize,
    /// There is one whose maps got no shape when they were asked. The next text's may get one,
    /// since a script can make it in between.
    is_odd: bool,
    /// What [`shape::grown`] said when the ways were asked for it ([`Way::more`]). Zero, which
    /// it never says, as long as nobody was.
    grown: u32,
    /// Some way's maps got keys afterwards. Mostly none did, and then no map asks its own.
    has_more: bool,
}

pub(super) struct Way {
    pub(super) key: Key,
    before: u32,
    /// Which of [`Ways::firsts`] says how the last object began that was the value here, or an
    /// item of it.
    first: u32,
    /// So many keys, this one with them.
    keys: u8,
    /// The room that the last list had that was the value here or an item of it, and the last
    /// map: [`ROOM`] at the most.
    pub(super) items: u8,
    pub(super) values: u8,
    /// So many of that map's room are for keys that it hasn't got yet.
    pub(super) spare: u8,
    /// So many keys the maps that came this way got afterwards ([`DataKeys::more`]).
    more: u8,
    /// A list in here had something else than scalars behind a scalar.
    pub(super) is_mixed: bool,
    /// What a map has that came this way and nobody asked for its shape, and one that was asked.
    unasked: Option<DataKeys>,
    asked: Option<DataKeys>,
}

/// A way, and what stood in the text before the value of its key: a comma if it isn't the first,
/// the key and a colon.
#[derive(Clone, Copy)]
pub(super) struct Next {
    /// The first bytes, as far as `mask` goes: at most sixteen.
    front: u128,
    mask: u128,
    /// The last sixteen, where there are more than that.
    back: u128,
    /// So many bytes.
    long: u32,
    pub(super) way: u32,
}

// (In a build for 32 bits they are smaller.)
const _: () = assert!(std::mem::size_of::<Way>() <= 64 && std::mem::size_of::<Next>() <= 64);

impl Next {
    /// No byte of a text is 0xff, so no text goes on with this one.
    const NONE: Next = Next {
        front: 0xff,
        mask: 0xff,
        back: 0,
        long: 0,
        way: START,
    };

    /// It is `way` now, with `from..to` of the text before its value. Of more than 32 bytes, and
    /// near the text's end, nothing is kept.
    #[inline(always)]
    fn is_now(&mut self, way: u32, text: &[u8], from: usize, to: usize) {
        self.way = way;
        let long = to - from;
        let Some(front) = sixteen(text, from).filter(|_| (1..=32).contains(&long)) else {
            (self.front, self.mask) = (Next::NONE.front, Next::NONE.mask);
            return;
        };
        let mask = u128::MAX >> (128 - 8 * long.min(16));
        self.front = front & mask;
        self.mask = mask;
        self.back = to
            .checked_sub(16)
            .and_then(|at| sixteen(text, at))
            .unwrap_or(0);
        self.long = long as u32;
    }

    /// Whether the text goes on like this at `at`: then the value of the key begins so many bytes
    /// further.
    #[inline(always)]
    pub(super) fn is_at(&self, text: &[u8], at: usize) -> Option<usize> {
        if (sixteen(text, at)? ^ self.front) & self.mask != 0 {
            return None;
        }
        let long = self.long as usize;
        if long > 16 && sixteen(text, at + long - 16)? != self.back {
            return None;
        }
        Some(long)
    }
}

#[inline(always)]
fn sixteen(text: &[u8], at: usize) -> Option<u128> {
    Some(u128::from_le_bytes(*text.get(at..)?.first_chunk()?))
}

impl Way {
    fn new(key: Key, before: u32, keys: u8) -> Way {
        Way {
            key,
            before,
            first: 0,
            keys,
            items: FEW as u8,
            values: FEW as u8,
            spare: 0,
            more: 0,
            is_mixed: false,
            unasked: None,
            asked: None,
        }
    }
}

impl Default for Ways {
    fn default() -> Ways {
        let mut ways = Ways {
            many: 0,
            all: Vec::new(),
            nexts: Vec::new(),
            firsts: vec![Next::NONE],
            index: vec![FREE; 64],
            bytes: 0,
            is_odd: false,
            grown: 0,
            has_more: false,
        };
        ways.push(Way::new(Key::new(""), START, 0));
        ways
    }
}

impl Ways {
    #[inline(always)]
    pub(super) fn get(&self, way: u32) -> Option<&Way> {
        self.all
            .get(way as usize / BLOCK)?
            .get(way as usize % BLOCK)
    }

    #[inline(always)]
    pub(super) fn get_mut(&mut self, way: u32) -> Option<&mut Way> {
        let block = self.all.get_mut(way as usize / BLOCK)?;
        block.get_mut(way as usize % BLOCK)
    }

    fn push(&mut self, way: Way) {
        if self.many % BLOCK == 0 {
            self.all.push(Vec::with_capacity(BLOCK));
            self.nexts.push(Box::new([Next::NONE; BLOCK]));
        }
        if let Some(block) = self.all.last_mut() {
            block.push(way);
            self.many += 1;
        }
    }

    /// A text begins. Maps of the ones before may have got keys meanwhile that they had no
    /// room for. The next ones that come the same way have it from the start.
    #[inline(always)]
    pub(super) fn begin(&mut self) {
        let grown = shape::grown();
        if grown != self.grown {
            self.grown = grown;
            self.look_for_more();
        }
    }

    #[cold]
    #[inline(never)]
    fn look_for_more(&mut self) {
        shape::listen();
        self.has_more = false;
        for way in self.all.iter_mut().flatten() {
            way.more = way.asked.as_ref().map_or(0, DataKeys::more) as u8;
            self.has_more |= way.more > 0;
        }
    }

    /// Whether the next text can use them: they are not many, and what they know holds for it.
    pub(super) fn are_kept(&self) -> bool {
        !self.is_odd && self.many <= KEPT && self.bytes <= KEPT_BYTES
    }

    /// How the last object began at the place that `there` is.
    #[inline(always)]
    pub(super) fn first(&self, there: &Way) -> &Next {
        self.firsts.get(there.first as usize).unwrap_or(&Next::NONE)
    }

    /// The way that goes on from `way`, if the text goes on at `at` as it did the last time, and
    /// so many bytes further its key's value begins.
    #[inline(always)]
    pub(super) fn goes_on(&self, way: u32, text: &[u8], at: usize) -> Option<(u32, usize)> {
        let block = self.nexts.get(way as usize / BLOCK)?;
        let next = block.get(way as usize % BLOCK)?;
        Some((next.way, next.is_at(text, at)?))
    }

    /// The way that goes on from `way` with `key`, for an object at `place`. What stands before
    /// the key's value is `from..to` of the text.
    ///
    /// None where an object that came this way has the key already, or is no row with it, or
    /// where that would be one way too many.
    #[inline(always)]
    pub(super) fn go(
        &mut self,
        way: u32,
        key: &str,
        place: u32,
        text: &[u8],
        (from, to): (usize, usize),
    ) -> Option<u32> {
        let on = self.find(way, key)?;
        let next = match way {
            START => {
                let many = self.firsts.len();
                let there = self.get_mut(place)?;
                match there.first as usize {
                    0 if many == FIRSTS => return Some(on),
                    0 => {
                        there.first = u32::try_from(many).ok()?;
                        self.firsts.push(Next::NONE);
                        self.firsts.last_mut()?
                    }
                    first => self.firsts.get_mut(first)?,
                }
            }
            way => {
                let block = self.nexts.get_mut(way as usize / BLOCK)?;
                block.get_mut(way as usize % BLOCK)?
            }
        };
        next.is_now(on, text, from, to);
        Some(on)
    }

    fn find(&mut self, before: u32, key: &str) -> Option<u32> {
        let start = hash(before, key.as_bytes());
        for at in Ways::places(start, self.index.len()) {
            let way = *self.index.get(at)?;
            if way == FREE {
                return self.make(before, key, at);
            }
            let way = way.into();
            let there = self.get(way)?;
            if there.before == before && *there.key == *key {
                return Some(way);
            }
        }
        None
    }

    /// Where a way may lie in an index of this length, which is a power of two. These are few:
    /// whoever writes a text can choose keys that meet.
    #[inline(always)]
    fn places(start: usize, long: usize) -> impl Iterator<Item = usize> {
        (start..start + 8).map(move |at| at & (long - 1))
    }

    #[inline(never)]
    fn make(&mut self, before: u32, key: &str, at: usize) -> Option<u32> {
        let keys = self.get(before)?.keys;
        if self.many >= MOST || !takes(keys.into(), key.len()) {
            return None;
        }
        let mut up = before;
        while up != START {
            let way = self.get(up)?;
            if *way.key == *key {
                return None;
            }
            up = way.before;
        }
        let made = u16::try_from(self.many).ok()?;
        self.push(Way::new(Key::from(key), before, keys + 1));
        self.bytes += key.len();
        *self.index.get_mut(at)? = made;
        // No more than a quarter of it is used, so a way finds one of its places nearly always.
        if self.many * 4 > self.index.len() {
            self.grow();
        }
        Some(made.into())
    }

    #[cold]
    #[inline(never)]
    fn grow(&mut self) {
        let long = self.index.len() * 4;
        self.index.clear();
        self.index.resize(long, FREE);
        for (way, n) in self.all.iter().flatten().zip(FREE..).skip(1) {
            let start = hash(way.before, way.key.as_bytes());
            let mut places = Ways::places(start, long);
            // (One that finds no place is made again when somebody goes it.)
            if let Some(at) = places.find(|at| self.index.get(*at) == Some(&FREE)) {
                if let Some(place) = self.index.get_mut(at) {
                    *place = n;
                }
            }
        }
    }

    /// The keys of an object that came this way, first to last.
    pub(super) fn keys(&self, way: u32) -> Vec<Key> {
        let mut keys = Vec::with_capacity(self.get(way).map_or(0, |way| way.keys.into()));
        let mut up = way;
        while let Some(way) = self.get(up).filter(|way| way.keys > 0) {
            keys.push(way.key.clone());
            up = way.before;
        }
        keys.reverse();
        keys
    }

    /// Whether an object that has come this way has its shape from the start: a script has read
    /// one of those by a name, or one has come after another in a list. The shape is there then.
    #[inline(always)]
    pub(super) fn were_asked(&self, way: u32) -> bool {
        let unasked = self.get(way).and_then(|way| way.unasked.as_ref());
        unasked.is_some_and(DataKeys::were_asked)
    }

    /// The keys that an object has as a map which came this way: one that was asked for its
    /// shape, or one that nobody asked yet.
    #[inline(always)]
    pub(super) fn data(&mut self, way: u32, is_asked: bool) -> Option<&DataKeys> {
        let of = |way: &'_ Way| match is_asked {
            true => way.asked.is_some(),
            false => way.unasked.is_some(),
        };
        if !of(self.get(way)?) {
            self.make_data(way, is_asked);
        }
        let way = self.get(way)?;
        match is_asked {
            true => way.asked.as_ref(),
            false => way.unasked.as_ref(),
        }
    }

    #[cold]
    #[inline(never)]
    fn make_data(&mut self, way: u32, is_asked: bool) {
        let there = self.get(way).and_then(|way| way.unasked.clone());
        let unasked = there.unwrap_or_else(|| DataKeys::of(self.keys(way)));
        let asked = is_asked.then(|| unasked.asked());
        let is_shape = asked.as_ref().is_some_and(DataKeys::is_shape);
        self.is_odd |= is_asked && !is_shape;
        if let Some(way) = self.get_mut(way) {
            if is_asked {
                way.asked = asked;
            }
            // Where a shape has the keys nobody needs a list of them.
            if !is_shape {
                way.unasked = Some(unasked);
            }
        }
    }

    /// A list at `place` gets one item more than there is room for. It grows as any list does,
    /// and the next one there has the room from the start.
    #[cold]
    #[inline(never)]
    pub(super) fn grow_list(&mut self, items: &mut New<AList>, item: Value, place: u32) {
        items.push(item);
        self.keep_items(place, items.capacity());
    }

    fn keep_items(&mut self, place: u32, room: usize) {
        if let Some(way) = self.get_mut(place) {
            way.items = room.min(ROOM) as u8;
        }
    }

    /// The list at `place` is whole. It has to have the room that it would have if it had grown
    /// item by item. More than that it has where the last one there was longer.
    #[inline(always)]
    pub(super) fn fit_list(&mut self, items: &mut New<AList>, place: u32) {
        if items.capacity() > FEW && items.len() <= items.capacity() / 2 {
            let room = items.len().next_power_of_two().max(FEW);
            self.keep_items(place, room);
            fit(items, room);
        }
    }

    /// The map at `place` is whole, and came the way `way`. It may have as much room as it would
    /// have if it had grown value by value, and it has some for the keys that maps like it got
    /// afterwards.
    #[inline(always)]
    pub(super) fn fit_map(&mut self, values: &mut New<AList>, place: u32, way: u32) {
        let more = match self.has_more {
            true => self.get(way).map_or(0, |way| way.more),
            false => 0,
        };
        let room = values.len() + usize::from(more);
        if room != values.capacity() {
            if let Some(there) = self.get_mut(place) {
                there.values = room.min(ROOM) as u8;
                there.spare = more;
            }
            if values.capacity() > room.next_power_of_two().max(FEW) {
                fit(values, room);
            }
        }
    }
}

/// Where the search for `key` behind the way `before` begins.
#[inline(always)]
fn hash(before: u32, key: &[u8]) -> usize {
    const MIX: u64 = 0xd6e8_feb8_6659_fd93;
    /// The first bytes and the last ones, which are the same in part where there are few.
    #[inline(always)]
    fn ends<const N: usize>(key: &[u8], word: impl Fn([u8; N]) -> u64) -> Option<(u64, u64)> {
        Some((word(*key.first_chunk()?), word(*key.last_chunk()?)))
    }
    let ends = ends::<8>(key, u64::from_le_bytes)
        .or_else(|| ends::<4>(key, |b| u32::from_le_bytes(b).into()))
        .or_else(|| ends::<2>(key, |b| u16::from_le_bytes(b).into()))
        .or_else(|| ends::<1>(key, |[b]| b.into()));
    let (front, back) = ends.unwrap_or((0, 0));
    let mixed = (front ^ u64::from(before).rotate_right(20)).wrapping_mul(MIX);
    let mixed = (mixed ^ mixed >> 32 ^ back ^ (key.len() as u64) << 56).wrapping_mul(MIX);
    (mixed >> 40) as usize
}
