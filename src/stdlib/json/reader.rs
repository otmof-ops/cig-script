// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! A JSON text as a value, read in one pass that makes cig's own values as it
//! goes.
//!
//! **What is open** at a moment, the lists and maps that the place being read
//! lies in, is a list too ([`Reader::open`]) and not the thread's stack: a text
//! may nest as deep as memory goes. That list has a place for each level, and it
//! is used again and again. A list of scalars, as most lists are, needs none.
//!
//! **Objects mostly repeat others,** and most of what is read here is their keys.
//! An object goes a way through them ([`ways`]), and where it goes the way that
//! others went nothing of a key is made or looked up. Which map has a shape, and
//! when, is as decision 0031 has it. The object that this one most likely repeats
//! is the item before it in its list, or what the object before its own has at its
//! place. After another an object is a record, and so has a shape from the start.
//! The first of them gets one when a second repeats it. One by itself is asked
//! when a script reads it.
//!
//! **Nothing is put together in one place to be copied to another.** A block is
//! filled where it stays, field by field and value by value. What was written in
//! two halves and is read as one a moment later makes the processor wait, twelve
//! cycles or so each time (decision 0033).
//!
//! **What a text leaves behind** is there for the next one: the ways, and the
//! memory. A script that reads a log line by line reads the second line as an
//! object after another.
//!
//! **What this doesn't take** it leaves: [`read`] says how far it came and what is
//! around that place ([`Stuck`]), and no more. The words for what is wrong are
//! `serde_json`'s ([`super::read`]).

pub(super) mod chunk;
mod scalar;
mod ways;

use crate::held::New;
use crate::shape::{DataKeys, Entries, Key};
use crate::value::{AList, List, Map, Value};
use scalar::{blanks, plain, scalar, string};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use ways::{Ways, ROOM, START};

thread_local! {
    /// This thread's reader, while it reads nothing.
    static READER: Cell<Option<Box<Reader>>> = const { Cell::new(None) };
}

/// Whether the lists in a text have their items as values, whatever they are.
static LISTS_HAVE_VALUES: AtomicBool = AtomicBool::new(false);

/// From here on the lists that are read out of a text have their items as values, numbers as well.
///
/// That is for a program that has machine code, compiled or kept from earlier runs. The code was made
/// before anybody saw this text. What earlier ones had says little of it: rows of whole numbers come to
/// the same place as rows of floats and rows with both. So the code takes them for lists of values, and
/// would make each list of numbers one of those at first sight. (Where the bytecode is alone they have
/// their numbers as such, in half the memory.)
pub(crate) fn lists_have_values() {
    LISTS_HAVE_VALUES.store(true, Ordering::Relaxed);
}

/// Where a text stops being JSON, or what this reader takes for JSON.
pub(super) struct Stuck {
    /// What is wrong begins at this byte. All before it was read.
    pub(super) at: usize,
    pub(super) inside: Inside,
}

/// What a place in a text lies in, the innermost if there are more.
pub(super) enum Inside {
    List,
    Map,
    Nothing,
}

/// The value of a whole text.
pub(super) fn read(text: &str) -> Result<Value, Stuck> {
    // (There is none the first time, and none while the thread ends.)
    let kept = READER.try_with(Cell::take).ok().flatten();
    let mut reader = kept.unwrap_or_default();
    reader.lists_have_values = LISTS_HAVE_VALUES.load(Ordering::Relaxed);
    reader.ways.begin();
    let read = reader.all(text).map_err(|at| Stuck {
        at,
        inside: match reader.open.get(reader.deep).map(|open| open.way) {
            Some(LIST) => Inside::List,
            Some(TEXT) | None => Inside::Nothing,
            Some(_) => Inside::Map,
        },
    });
    reader.rest();
    let _ = READER.try_with(|kept| kept.set(Some(reader)));
    read
}

struct Reader {
    /// A place for each level there was so far. The first is the text's own, which is always there.
    open: Vec<Open>,
    /// The one of them that the reader is in. All behind it are empty.
    deep: usize,
    /// The maps among them that have their entries already ([`OWN`]).
    own: Vec<Own>,
    ways: Ways,
    /// A string with escapes is put together here.
    spare: String,
    /// [`lists_have_values`].
    lists_have_values: bool,
}

/// So many levels, and so many bytes of a string with escapes, a reader has room for from one text
/// to the next.
const KEPT_LEVELS: usize = 64;
const KEPT_BYTES: usize = 4096;

impl Default for Reader {
    fn default() -> Reader {
        Reader {
            open: vec![Open::default()],
            deep: 0,
            own: Vec::new(),
            ways: Ways::default(),
            spare: String::new(),
            lists_have_values: false,
        }
    }
}

/// A list or a map that is being read.
struct Open {
    /// The values it has so far, in the block that will be the list's or the map's. None while
    /// it has no value, and if it has its entries already.
    values: Option<New<AList>>,
    /// Of a map, its last key and with it all before. Or what else it is: [`LIST`], [`SAME`],
    /// [`OWN`], [`TEXT`].
    way: u32,
    /// The way that ends with the key it stands under, or the list that it is an item of does.
    place: u32,
    /// The map that this one most likely repeats; or of a list, that its first item does.
    like: Option<Map>,
    /// The list that the first item of this one most likely repeats.
    like_list: Option<List>,
}

/// A list.
const LIST: u32 = u32::MAX;
/// A map whose keys so far are those of a table, each in its place.
const SAME: u32 = LIST - 1;
/// A map that has its entries in [`Reader::own`], all but the one being read.
const OWN: u32 = LIST - 2;
/// Not a list and no map, but the text around them. It has one value.
const TEXT: u32 = LIST - 3;

impl Default for Open {
    fn default() -> Open {
        Open {
            values: None,
            way: TEXT,
            place: START,
            like: None,
            like_list: None,
        }
    }
}

impl Open {
    /// So many values it has.
    #[inline(always)]
    fn many(&self) -> usize {
        self.values.as_ref().map_or(0, |values| values.len())
    }

    /// The values it has, taken out of it.
    #[inline(always)]
    fn take(&mut self) -> New<AList> {
        self.values.take().unwrap_or_default()
    }

    /// The way to the key that a value in here stands under, or the list that it is an item of.
    #[inline(always)]
    fn place(&self) -> u32 {
        if self.way < TEXT {
            self.way
        } else {
            self.place
        }
    }
}

/// A map that goes no way: it has a key twice, or more than a row takes, or there are too many ways.
struct Own {
    map: Map,
    /// The key of the value that is being read.
    key: Option<Key>,
    /// It is the key that the map it most likely repeats has at the place it goes to.
    is_shared: bool,
    /// So was every key before it.
    repeats: bool,
}

/// What may repeat another value: a map, since that has keys, and a list, since there may be maps
/// in it.
trait Repeats: Sized {
    /// `value`, if it is one of these.
    fn of(value: &Value) -> Option<Self>;

    /// What the first item of the list `open` repeats, if that is one of these.
    fn first(open: &Open) -> Option<Self>;
}

impl Repeats for Map {
    #[inline(always)]
    fn of(value: &Value) -> Option<Map> {
        match value {
            Value::Map(map) => Some(Map::clone(map)),
            _ => None,
        }
    }

    #[inline(always)]
    fn first(open: &Open) -> Option<Map> {
        open.like.clone()
    }
}

impl Repeats for List {
    #[inline(always)]
    fn of(value: &Value) -> Option<List> {
        match value {
            Value::List(list) => Some(List::clone(list)),
            _ => None,
        }
    }

    #[inline(always)]
    fn first(open: &Open) -> Option<List> {
        open.like_list.clone()
    }
}

/// `value` is the next one of `open`.
#[inline(always)]
fn add(open: &mut Open, value: Value, ways: &mut Ways) {
    let left = match &mut open.values {
        Some(values) => values.push_in_room(value),
        None => Err(value),
    };
    if let Err(value) = left {
        add_and_grow(open, value, ways);
    }
}

/// There are more values than the last one at this place had. It grows as any list does.
#[cold]
#[inline(never)]
fn add_and_grow(open: &mut Open, value: Value, ways: &mut Ways) {
    let values = open.values.get_or_insert_with(|| New::with_room(FEW));
    match open.way {
        LIST => ways.grow_list(values, value, open.place),
        _ => values.push(value),
    }
}

/// The values of the map `open`, the first of them at `at`, for as long as each is a scalar and the
/// text goes on behind it as it did behind the last one there. Gives the one behind which it goes
/// on otherwise, and where that is; and nothing where a list or a map begins, or no JSON.
///
/// Most of a text is read in here. It's a function by itself so that nothing else the reader has to
/// remember takes a register from it.
#[inline(never)]
fn scalars(
    open: &mut Open,
    ways: &mut Ways,
    text: &str,
    mut at: usize,
    spare: &mut String,
) -> (Option<Value>, usize) {
    let mut way = open.way;
    let last = loop {
        let Some(value) = scalar(text, &mut at, spare) else {
            break None;
        };
        let Some((next, long)) = ways.goes_on(way, text.as_bytes(), at) else {
            break Some(value);
        };
        add(open, value, ways);
        way = next;
        at += long;
    };
    open.way = way;
    (last, at)
}

/// So many values there is room for where nobody knows how many will come: what a list has room for
/// that got its first item.
const FEW: usize = 4;

/// `values` get a block for exactly so many.
#[cold]
#[inline(never)]
fn fit(values: &mut New<AList>, room: usize) {
    let mut fits = New::with_room(room);
    fits.append(values);
    *values = fits;
}

/// What comes next in a text.
enum Step {
    /// A value that may be a list or a map.
    Enter,
    /// The end of the innermost list, or of the innermost map.
    EndOfList,
    EndOfMap,
}

impl Reader {
    /// The text is read. What the next one can use stays, as far as it isn't much.
    #[inline(always)]
    fn rest(&mut self) {
        if self.deep > 0 {
            // It was no JSON, and what was read of it is still here.
            self.open.truncate(1);
            self.own.clear();
            self.deep = 0;
        }
        if self.open.len().max(self.own.capacity()) > KEPT_LEVELS {
            self.open.truncate(1);
            self.open.shrink_to_fit();
            self.own = Vec::new();
        }
        if self.spare.capacity() > KEPT_BYTES {
            self.spare = String::new();
        }
        if !self.ways.are_kept() {
            self.ways = Ways::default();
        }
    }

    /// The value that `text` is, or the place where it isn't one.
    fn all(&mut self, text: &str) -> Result<Value, usize> {
        let bytes = text.as_bytes();
        let mut at = blanks(bytes, 0);
        'next: loop {
            // A value begins here: an item, or the value of a key. Scalars are read one after the
            // other, as long as nothing else comes.
            let open = self.open.get_mut(self.deep).ok_or(at)?;
            let mut step = if open.way == LIST {
                loop {
                    let Some(item) = scalar(text, &mut at, &mut self.spare) else {
                        break Step::Enter;
                    };
                    add(open, item, &mut self.ways);
                    if bytes.get(at) != Some(&b',') {
                        at = blanks(bytes, at);
                        match bytes.get(at) {
                            Some(b',') => {}
                            Some(b']') => break Step::EndOfList,
                            _ => return Err(at),
                        }
                    }
                    at += 1;
                }
            } else if open.way < TEXT {
                let last;
                (last, at) = scalars(open, &mut self.ways, text, at, &mut self.spare);
                match last {
                    None => Step::Enter,
                    Some(value) => {
                        add(open, value, &mut self.ways);
                        let after = blanks(bytes, at);
                        match bytes.get(after) {
                            Some(b',') => {
                                at = self.key(text, at, blanks(bytes, after + 1))?;
                                continue 'next;
                            }
                            Some(b'}') => {
                                at = after;
                                Step::EndOfMap
                            }
                            _ => return Err(after),
                        }
                    }
                }
            } else {
                Step::Enter
            };
            // What is whole now goes where it belongs, and what ends with it does too.
            loop {
                let value = match step {
                    Step::EndOfList => {
                        at += 1;
                        self.list().ok_or(at)?
                    }
                    Step::EndOfMap => {
                        at += 1;
                        self.map().ok_or(at)?
                    }
                    Step::Enter => match self.enter(text, &mut at)? {
                        Some(value) => value,
                        None => continue 'next,
                    },
                };
                let open = self.open.get_mut(self.deep).ok_or(at)?;
                if open.way == LIST {
                    add(open, value, &mut self.ways);
                    if bytes.get(at) != Some(&b',') {
                        at = blanks(bytes, at);
                        match bytes.get(at) {
                            Some(b',') => {}
                            Some(b']') => {
                                step = Step::EndOfList;
                                continue;
                            }
                            _ => return Err(at),
                        }
                    }
                    at += 1;
                    if bytes.get(at) != Some(&b'{') {
                        continue 'next;
                    }
                    // One object after another.
                    step = Step::Enter;
                    continue;
                }
                if open.way < TEXT {
                    add(open, value, &mut self.ways);
                    if let Some((way, long)) = self.ways.goes_on(open.way, bytes, at) {
                        open.way = way;
                        at += long;
                        continue 'next;
                    }
                } else if open.way == TEXT {
                    let end = blanks(bytes, at);
                    return if end == bytes.len() {
                        Ok(value)
                    } else {
                        Err(end)
                    };
                } else {
                    self.put_own(value).ok_or(at)?;
                }
                let after = blanks(bytes, at);
                match bytes.get(after) {
                    Some(b',') => {
                        at = self.key(text, at, blanks(bytes, after + 1))?;
                        continue 'next;
                    }
                    Some(b'}') => {
                        at = after;
                        step = Step::EndOfMap;
                    }
                    _ => return Err(after),
                }
            }
        }
    }

    /// The value at `at`, if it is whole by itself: a scalar, a list of scalars, an empty map. For
    /// any other the reader goes a level deeper, and `at` is where the first value in it begins.
    #[inline(always)]
    fn enter(&mut self, text: &str, at: &mut usize) -> Result<Option<Value>, usize> {
        match text.as_bytes().get(*at) {
            Some(b'{') => self.enter_map(text, at),
            Some(b'[') => self.enter_list(text, at),
            _ => match scalar(text, at, &mut self.spare) {
                Some(value) => Ok(Some(value)),
                None => Err(*at),
            },
        }
    }

    #[inline(always)]
    fn enter_map(&mut self, text: &str, at: &mut usize) -> Result<Option<Value>, usize> {
        let bytes = text.as_bytes();
        let open = self.open.get(self.deep).ok_or(*at)?;
        let like = self.like::<Map>(open);
        let place = open.place();
        let there = self.ways.get(place).ok_or(*at)?;
        // As many values as the one it repeats has, or the last one at this place.
        let (is_row, room) = match &like {
            Some(like) => {
                let room = like.borrow().len() + usize::from(there.spare);
                (like.borrow().is_row(), room.min(ROOM))
            }
            None => (true, there.values.into()),
        };
        // It most likely begins as the last one at this place.
        let first = self.ways.first(there);
        let way = first.way;
        if let Some(long) = first.is_at(bytes, *at + 1).filter(|_| is_row) {
            self.level(way, place, room, like).ok_or(*at)?;
            *at += 1 + long;
            return Ok(None);
        }
        let inside = blanks(bytes, *at + 1);
        if bytes.get(inside) == Some(&b'}') {
            *at = inside + 1;
            return Ok(Some(Value::record(Entries::new())));
        }
        let way = if is_row { START } else { SAME };
        self.level(way, place, room, like).ok_or(*at)?;
        *at = self.key(text, *at + 1, inside)?;
        Ok(None)
    }

    #[inline(always)]
    fn enter_list(&mut self, text: &str, at: &mut usize) -> Result<Option<Value>, usize> {
        let bytes = text.as_bytes();
        *at = blanks(bytes, *at + 1);
        let first = *bytes.get(*at).ok_or(*at)?;
        if first == b']' {
            *at += 1;
            return Ok(Some(Value::list(Vec::new())));
        }
        let open = self.open.get(self.deep).ok_or(*at)?;
        let place = open.place();
        let there = self.ways.get(place).ok_or(*at)?;
        let room = there.items.into();
        if there.is_mixed || matches!(first, b'[' | b'{') {
            let (like, like_list) = self.like_first(open);
            let open = self.level(LIST, place, room, like).ok_or(*at)?;
            open.like_list = like_list;
            return Ok(None);
        }
        // As long as the items are scalars it needs no level.
        let mut items = New::<AList>::with_room(room);
        while let Some(item) = scalar(text, at, &mut self.spare) {
            if let Err(item) = items.push_in_room(item) {
                self.ways.grow_list(&mut items, item, place);
            }
            if bytes.get(*at) != Some(&b',') {
                *at = blanks(bytes, *at);
                match bytes.get(*at) {
                    Some(b',') => {}
                    Some(b']') => {
                        *at += 1;
                        self.ways.fit_list(&mut items, place);
                        return Ok(Some(self.list_of(items)));
                    }
                    _ => {
                        // (Whoever asks what is around the place finds the list.)
                        self.level(LIST, place, 0, None);
                        return Err(*at);
                    }
                }
            }
            *at += 1;
        }
        if let Some(there) = self.ways.get_mut(place) {
            there.is_mixed = true;
        }
        self.level(LIST, place, 0, None).ok_or(*at)?.values = Some(items);
        Ok(None)
    }

    /// The next level, for a list or a map that begins. Its place is empty, whether it was used
    /// before or is new, and each part goes straight to it.
    #[inline(always)]
    fn level(&mut self, way: u32, place: u32, room: usize, like: Option<Map>) -> Option<&mut Open> {
        self.deep += 1;
        if self.deep == self.open.len() {
            self.one_more();
        }
        let open = self.open.get_mut(self.deep)?;
        debug_assert!(open.like.is_none() && open.like_list.is_none() && open.values.is_none());
        open.way = way;
        open.place = place;
        std::mem::forget(std::mem::replace(&mut open.like, like));
        if room > 0 {
            std::mem::forget(open.values.replace(New::with_room(room)));
        }
        Some(open)
    }

    #[cold]
    #[inline(never)]
    fn one_more(&mut self) {
        self.open.push(Open::default());
    }

    /// What the map or the list that begins in `open` most likely repeats, if that is one too: the
    /// item before it, or the first one of the list that its own repeats; and in a map what the
    /// other has at its place.
    #[inline(always)]
    fn like<K: Repeats>(&self, open: &Open) -> Option<K> {
        if open.way != LIST {
            return self.like_inside(open);
        }
        match open.values.as_ref().and_then(|values| values.last()) {
            Some(before) => K::of(before),
            None => K::first(open),
        }
    }

    #[inline(never)]
    fn like_inside<K: Repeats>(&self, open: &Open) -> Option<K> {
        let like = open.like.as_ref()?.borrow();
        match open.way {
            SAME => K::of(like.value_at(open.many())?),
            OWN => {
                let own = self.own.last().filter(|own| own.is_shared)?;
                K::of(like.value_at(own.map.borrow().len())?)
            }
            way => {
                let (key, value) = like.get_index(open.many())?;
                (*key == self.ways.get(way)?.key).then(|| K::of(value))?
            }
        }
    }

    /// What the first item of the list that begins in `open` most likely repeats.
    #[inline(never)]
    fn like_first(&self, open: &Open) -> (Option<Map>, Option<List>) {
        let like = self.like::<List>(open);
        let like = like.as_ref().and_then(|list| list.plain());
        match like.as_ref().and_then(|list| list.first()) {
            Some(first) => (Map::of(first), List::of(first)),
            None => (None, None),
        }
    }

    /// The key at `at` and the colon behind it: where the value begins. What stands before that
    /// begins at `from`. Where there is no such thing, `at` is the place.
    #[inline(never)]
    fn key(&mut self, text: &str, from: usize, at: usize) -> Result<usize, usize> {
        let bytes = text.as_bytes();
        if bytes.get(at) != Some(&b'"') {
            return Err(at);
        }
        let to = plain(bytes, at + 1);
        let mut spare = std::mem::take(&mut self.spare);
        let (key, to) = match bytes.get(to) {
            Some(b'"') => (text.get(at + 1..to).ok_or(at)?, to + 1),
            Some(b'\\') => {
                let to = string(text, at, &mut spare).ok_or(at)?;
                (&*spare, to)
            }
            _ => return Err(at),
        };
        let colon = blanks(bytes, to);
        if bytes.get(colon) != Some(&b':') {
            return Err(at);
        }
        let value = blanks(bytes, colon + 1);
        let open = self.open.get_mut(self.deep).ok_or(at)?;
        if open.way < TEXT {
            let on = self
                .ways
                .go(open.way, key, open.place, bytes, (from, value));
            if let Some(way) = on {
                open.way = way;
                self.spare = spare;
                return Ok(value);
            }
            // It goes on by itself, with the entries it has, and grows from here as any map does.
            let mut values = open.take();
            let grown = values.len().next_power_of_two().max(FEW);
            if open.like.is_none() && values.capacity() != grown {
                fit(&mut values, grown);
            }
            let keys = self.ways.data(open.way, false).ok_or(at)?;
            let map = Entries::came_with(keys, values);
            let repeats = open.like.as_ref().is_some_and(|like| {
                let like = like.borrow();
                like.keys().take(map.len()).eq(map.keys())
            });
            open.way = OWN;
            self.own.push(Own {
                map: map.into(),
                key: None,
                is_shared: false,
                repeats,
            });
        }
        self.own_key(key).ok_or(at)?;
        self.spare = spare;
        Ok(value)
    }

    /// `key` is the next one of a map that goes no way.
    fn own_key(&mut self, key: &str) -> Option<()> {
        let open = self.open.get_mut(self.deep)?;
        let like = open.like.as_ref().map(|like| like.borrow());
        if open.way == SAME {
            let like = like.as_ref()?;
            let there = like.get_index(open.many());
            if there.is_some_and(|(there, _)| **there == *key) {
                return Some(());
            }
            // Another key than the one there: it has entries of its own from here on.
            let mut map = Entries::new();
            let values = open.values.take();
            let values = values.map_or_else(Vec::new, |mut values| values.take());
            map.fill_like(like, values);
            map.reshape();
            open.way = OWN;
            self.own.push(Own {
                map: map.into(),
                key: Some(Key::from(key)),
                is_shared: false,
                repeats: false,
            });
            return Some(());
        }
        let own = self.own.last_mut()?;
        let place = own.map.borrow().len();
        let there = like.as_ref().and_then(|like| like.get_index(place));
        let shared = there
            .map(|(there, _)| there)
            .filter(|there| ***there == *key);
        own.is_shared = shared.is_some();
        own.repeats &= own.is_shared;
        own.key = Some(shared.map_or_else(|| Key::from(key), Key::clone));
        Some(())
    }

    /// `value` goes into the map that is open and goes no way.
    #[inline(never)]
    fn put_own(&mut self, value: Value) -> Option<()> {
        let open = self.open.get_mut(self.deep)?;
        if open.way == SAME {
            let values = open.values.get_or_insert_with(|| New::with_room(FEW));
            values.push(value);
            return Some(());
        }
        let own = self.own.last_mut()?;
        own.map.borrow_mut().insert(own.key.take()?, value);
        Some(())
    }

    /// The list that ends here.
    #[inline(always)]
    fn list(&mut self) -> Option<Value> {
        let open = self.open.get_mut(self.deep)?;
        self.deep -= 1;
        let mut items = open.take();
        open.like = None;
        open.like_list = None;
        self.ways.fit_list(&mut items, open.place);
        Some(self.list_of(items))
    }

    /// The list of these items, which all lie in it one way ([`lists_have_values`]).
    #[inline(always)]
    fn list_of(&self, items: New<AList>) -> Value {
        Value::List(match self.lists_have_values {
            true => items.into(),
            false => List::made(items),
        })
    }

    /// The map that ends here.
    #[inline(always)]
    fn map(&mut self) -> Option<Value> {
        let open = self.open.get_mut(self.deep)?;
        self.deep -= 1;
        let mut values = open.take();
        let like = open.like.take();
        let way = open.way;
        if way >= TEXT {
            return self.own_map(values, way, like);
        }
        self.ways.fit_map(&mut values, open.place, way);
        if let Some(like) = &like {
            // The first of them asks for its shape when a second one repeats it.
            if like.borrow().is_unasked() {
                self.ask(like, way);
            }
        }
        let is_asked = like.is_some() || self.ways.were_asked(way);
        let keys: &DataKeys = self.ways.data(way, is_asked)?;
        Some(Value::record(Entries::came_with(keys, values)))
    }

    #[inline(never)]
    fn ask(&mut self, like: &Map, way: u32) {
        let repeats = like.borrow().keys().eq(self.ways.keys(way).iter());
        if repeats {
            like.borrow_mut().read_by_name();
        }
    }

    /// The map that ends here and goes no way.
    #[inline(never)]
    fn own_map(&mut self, mut values: New<AList>, way: u32, like: Option<Map>) -> Option<Value> {
        if way == SAME {
            let like = like?;
            let repeats = values.len() == like.borrow().len();
            if repeats && like.borrow().is_unasked() {
                like.borrow_mut().read_by_name();
            }
            let mut map = Entries::new();
            map.fill_like(&like.borrow(), values.take());
            if !repeats {
                map.read_by_name();
            }
            return Some(Value::record(map));
        }
        let Own { map, repeats, .. } = self.own.pop()?;
        if let Some(like) = like {
            if repeats && map.borrow().len() == like.borrow().len() {
                like.borrow_mut().read_by_name();
            }
            map.borrow_mut().read_by_name();
        }
        Some(Value::Map(map))
    }
}

#[cfg(test)]
mod tests;
