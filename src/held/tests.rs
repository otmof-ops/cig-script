// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! What [`Held`] and the block behind it keep to. Under Miri too
//! (`cargo +nightly miri test --lib held::`), which sees a value that is dropped
//! twice or never, and every byte that is read or written where it may not be.

use super::*;
use crate::drops::alive;
use crate::interp::env::{Env, Scope};
use crate::shape::{AMap, DataKeys, Entries, NewEntries, RECORD};
use crate::syntax::ast::{Block, Pending};
use crate::syntax::span::Span;
use crate::test_heap::living;
use crate::value::{AList, FnCode, Function, List, Map, Real, Text};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::rc::Rc;

/// A roll of numbers that is the same each time.
struct Rolls(u64);

impl Rolls {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % n
    }
}

/// What the next step of a history does, of `all` things that it may do. Under Miri, which takes a
/// second for what the processor does in a millisecond, a history has few steps. There the first
/// third of them is the `usual` thing, so that there is something to do the others to. Of the rest
/// every second one is the next in turn of the `rarer` things, from one history to the next, so that
/// each of them is done some times. `done` is how many steps there have been.
fn what_next(
    rolls: &mut Rolls,
    (all, usual, rarer): (usize, usize, std::ops::Range<usize>),
    (step, steps): (i64, i64),
    done: &mut usize,
) -> usize {
    if !cfg!(miri) {
        return rolls.below(all);
    }
    if step < steps / 3 {
        return usual;
    }
    *done += 1;
    match *done % 2 {
        0 => rarer.start + *done / 2 % rarer.len(),
        _ => rolls.below(all),
    }
}

fn text(s: &str) -> (Value, Text) {
    let text = Text::new(s);
    (Value::Str(Text::clone(&text)), text)
}

/// A list with this much room in its block, and these items.
fn list(own: usize, items: &[Value]) -> New<AList> {
    let mut made: New<AList> = New::with_room(own);
    made.extend(items.iter().cloned());
    made
}

/// A function that holds these values, in the scope it was made in.
fn function(root: &Env, holds: &[Value]) -> Value {
    let scope = Scope::child(root);
    for (n, value) in holds.iter().enumerate() {
        scope.declare(&format!("n{n}"), value.clone(), false);
    }
    let nothing = FnCode::Block(Rc::new(Block {
        stmts: Vec::new(),
        span: Span::default(),
        pending: Pending::default(),
    }));
    let made = Function::walked(None, &Rc::from([]), nothing, &scope);
    Value::Func(Rc::new(made))
}

fn shown(items: &[Value]) -> Vec<String> {
    items.iter().map(Value::repr).collect()
}

/// Whether a row's values lie in the block they are held by.
fn in_the_block<K: Kind>(held: &Held<K>) -> bool {
    let reading = held.borrow();
    reading.row.as_ptr() as usize == Held::address(held) + size_of::<Head<K>>()
}

#[test]
fn a_block_is_a_head_and_its_values() {
    if cfg!(target_pointer_width = "64") {
        assert_eq!(
            (size_of::<Head<AList>>(), size_of::<Head<AMap>>()),
            (48, 48)
        );
    }
    for own in [0, 1, 2, 31, OWN] {
        let of_list = layout::<AList>(own);
        assert_eq!(of_list.size(), size_of::<Head<AList>>() + 16 * own);
        assert_eq!(of_list.align(), align_of::<Value>());
    }
    // A part is another name for the end of a head, as long as that.
    let made = New::<AList>::with_room(3);
    assert_eq!(std::mem::size_of_val(&*made), size_of::<PartHead<AList>>());
    assert_eq!(std::mem::size_of_val(&made.row), size_of::<OfAList>());
    let map = NewEntries::with_room(3);
    assert_eq!(std::mem::size_of_val(&*map), size_of::<PartHead<AMap>>());
    assert_eq!(std::mem::size_of_val(&map.row), size_of::<OfAMap>());
    // What is asked for and goes in lies in it, and no more than that.
    for (room, own) in [
        (0, false),
        (1, true),
        (OWN, true),
        (OWN + 1, false),
        (1000, false),
    ] {
        let made = List::from(New::with_room(room));
        assert_eq!(made.borrow().capacity(), room);
        assert_eq!(in_the_block(&made) && room > 0, own, "{room}");
        assert!(made.borrow().is_empty());
    }
}

/// The words of a list's block and of a map's are where native code reads them.
#[test]
#[cfg(target_pointer_width = "64")]
fn native_code_finds_a_list_and_a_map_by_their_words() {
    use cig_native::block;
    let word = |at: usize, of: usize| {
        // SAFETY: a head has its 48 bytes, and `of` is a word of it.
        unsafe { ((at + of) as *const u64).read() }
    };
    for own in [0, 2, 4] {
        let made = List::from(list(own, &[Value::Int(1), Value::Int(2), Value::Int(3)]));
        let more = made.clone();
        let at = List::address(&made);
        assert_eq!(word(at, block::COUNT), 2);
        // (`busy` and who captured it are zero, and so is a list's state but for its own room.)
        assert_eq!(
            word(at, block::BUSY),
            (own as u64) << 48 << block::OWN_SHIFT
        );
        let reading = more.borrow();
        assert_ne!(word(at, block::BUSY), 0);
        assert_eq!(word(at, block::LIST_ITEMS), reading.as_ptr() as u64);
        assert_eq!(word(at, block::LIST_LEN), 3);
        // How much room there is lies in the upper half of the last word, and in front of it how
        // many whole numbers, floats and bools there are: none.
        assert_eq!(word(at, block::LIST_INTS), 0);
        let room = (reading.capacity() as u64) << 32;
        assert_eq!((block::LIST_ROOM, word(at, 40)), (44, room));
        if own == 4 {
            assert_eq!(word(at, block::LIST_ITEMS), (at + block::VALUES) as u64);
        }
        drop(reading);
        let changing = more.borrow_mut();
        assert_ne!(word(at, block::BUSY), 0);
        drop(changing);
        assert_eq!(word(at, block::BUSY) as u32, 0);
    }
    let mut made = Entries::with_capacity(2);
    made.add_field("x", Value::Int(7));
    made.add_field("y", Value::Int(8));
    let made = Map::from(made);
    let at = Map::address(&made);
    let reading = made.borrow();
    assert_eq!(word(at, block::COUNT), 1);
    // SAFETY: twice four bytes of the head.
    let (shape, len) = unsafe {
        (
            ((at + block::SHAPE) as *const u32).read(),
            ((at + block::MAP_LEN) as *const u32).read(),
        )
    };
    assert_eq!((shape, len), (reading.shape(), 2));
    assert_eq!(word(at, block::MAP_ITEMS), (at + block::VALUES) as u64);
}

/// A map's word says by a bit that its values lie elsewhere than in its block, and by another
/// that it has no shape, whatever was done to it: native code holds that word to a shape it
/// knows and goes to the block if they are the same.
#[test]
#[cfg(target_pointer_width = "64")]
fn native_code_is_told_when_the_values_of_a_map_lie_elsewhere() {
    use crate::shape::{keys, NONE};
    use cig_native::block::{ELSEWHERE, MAP_ITEMS, SHAPE, SHAPELESS, SHAPE_BITS, VALUES};
    // Whether its values lie elsewhere, and whether it has a shape.
    let told = |map: NewEntries, what: &str| {
        let shape = map.shape();
        let map = Map::from(map);
        let at = Map::address(&map);
        // SAFETY: both are words of the head.
        let (word, first) = unsafe {
            (
                ((at + SHAPE) as *const u32).read(),
                ((at + MAP_ITEMS) as *const u64).read(),
            )
        };
        let elsewhere = first != (at + VALUES) as u64;
        assert_eq!(word & SHAPE_BITS, shape, "{what}: the shape");
        assert_eq!(word & ELSEWHERE != 0, elsewhere, "{what}: where they lie");
        assert_eq!(word & SHAPELESS != 0, shape == NONE, "{what}: no shape");
        assert!(word != 0, "{what}: a site that has met no map says that");
        assert_eq!(map.borrow().is_elsewhere(), elsewhere, "{what}");
        // Each value is read where it lies, and has a key. (Neither asks for the list of a
        // shape's keys, which is never given back.)
        let read = map.borrow().values().map(Value::repr).count();
        assert_eq!(read, map.borrow().len(), "{what}");
        assert!(AMap::go_together(&map.borrow()), "{what}: a key for each");
        (elsewhere, shape != NONE)
    };
    let names = ["a", "b", "c", "d", "e", "f", "g"];
    let with = |mut map: NewEntries, names: &[&str]| {
        for (n, name) in (0..).zip(names) {
            map.add_field(*name, Value::Int(n));
        }
        map
    };
    let whole = || with(Entries::with_capacity(7), &names);
    let grown = || with(Entries::of_literal(0), &names);
    let (here, there) = ((false, true), (true, true));
    assert_eq!(told(Entries::new(), "one with no key"), here);
    assert_eq!(told(Entries::of_literal(0), "`{}`"), here);
    assert_eq!(told(whole(), "one made whole"), here);
    assert_eq!(
        told(with(Entries::of_literal(0), &names[..4]), "four"),
        here
    );
    assert_eq!(
        told(with(Entries::of_literal(0), &names[..5]), "five"),
        there
    );
    assert_eq!(told(grown(), "one that grew"), there);
    assert_eq!(whole().shape(), grown().shape());
    // A copy has a block of its own, and that has room for all.
    assert_eq!(told(grown().copied(), "a copy"), here);
    assert_eq!(told(grown().like(|_| Value::Null), "one like it"), here);
    // The keys of another map, and the values where they were.
    let mut map = grown();
    map.repeats(&whole());
    assert_eq!(told(map, "one that grew and has a whole one's keys"), there);
    let mut map = whole();
    map.repeats(&grown());
    assert_eq!(
        told(map, "a whole one with the keys of one that grew"),
        here
    );
    let mut map = Entries::new();
    map.fill_like(&whole(), (0..7).map(Value::Int).collect());
    assert_eq!(told(map, "a vector's values"), there);
    let mut map = Entries::with_capacity(7);
    map.fill_like(&grown(), (0..7).map(Value::Int).collect());
    assert_eq!(told(map, "a vector's values put into the block"), here);
    // Emptied, it goes on where its values lay.
    let mut map = grown();
    map.clear();
    assert_eq!(told(with(map, &names[..2]), "one that was emptied"), there);
    let mut map = whole();
    map.clear();
    assert_eq!(
        told(with(map, &names), "a whole one that was emptied"),
        here
    );
    // Taken apart, too: the values lie in neither place until there are some again.
    let mut map = grown();
    assert_eq!(map.into_inner().len(), 7);
    assert_eq!(
        told(with(map, &names[..2]), "one whose values were taken"),
        there
    );
    let mut map = whole();
    assert_eq!(map.into_inner().len(), 7);
    assert_eq!(told(with(map, &names[..2]), "a whole one, taken"), here);
    // Without a shape it has the bit as well, and keeps it when it gets one.
    let of_data = |room: usize| {
        let mut map = Entries::unshaped(room);
        for (n, name) in (0..).zip(names) {
            map.insert(Text::from(name), Value::Int(n));
        }
        map
    };
    for (room, elsewhere) in [(7, false), (2, true)] {
        assert_eq!(told(of_data(room), "one of data"), (elsewhere, false));
        let mut map = of_data(room);
        map.read_by_name();
        assert_eq!(map.shape(), whole().shape());
        assert_eq!(told(map, "one of data, asked"), (elsewhere, true));
        let mut map = of_data(room);
        map.read_by_name();
        map.shift_remove("c");
        assert_eq!(told(map, "a key taken out"), (elsewhere, false));
        let mut map = of_data(room);
        map.read_by_name();
        map.reshape();
        assert_eq!(told(map, "its shape taken"), (elsewhere, false));
        // A list's block that becomes a map's, as the JSON reader makes one.
        let data = DataKeys::of(keys(whole().shape()));
        for data in [data.asked(), data] {
            let map = Entries::came_with(&data, {
                let mut values = New::<AList>::with_room(room);
                (0..7).for_each(|n| values.push(Value::Int(n)));
                values
            });
            assert_eq!(told(map, "a list's").0, elsewhere);
        }
    }
    let mut map = Entries::new();
    map.for_data(3);
    assert!(told(with(map, &names[..3]), "one of data, where it lies").0);
    // A table has no shape, whatever the bit says.
    for mut map in [whole(), grown()] {
        for n in 0..=RECORD {
            map.add_field(&*format!("k{n}"), Value::Null);
        }
        assert!(!told(map, "a table").1);
    }
}

#[test]
fn a_thing_goes_with_its_last_holder_and_once() {
    let before = alive();
    let (word, ours) = text("ours");
    let one = List::from(list(1, &[word]));
    let two = List::clone(&one);
    let other = List::from(list(0, &[]));
    assert!(List::ptr_eq(&one, &two) && !List::ptr_eq(&one, &other));
    assert_eq!(List::address(&one), List::address(&two));
    assert_ne!(List::address(&one), List::address(&other));
    assert_eq!((List::strong_count(&one), alive() - before), (2, 2));
    drop(one);
    assert_eq!((List::strong_count(&two), Text::count(&ours)), (1, 2));
    drop(two);
    assert_eq!((Text::count(&ours), alive() - before), (1, 1));
    // What it holds goes with it, and what somebody else holds too stays.
    let inner = Value::List(List::clone(&other));
    let outer = List::from(list(2, &[inner, Value::list(vec![Value::Int(1)])]));
    assert_eq!((List::strong_count(&other), alive() - before), (2, 3));
    drop(outer);
    assert_eq!((List::strong_count(&other), alive() - before), (1, 1));
    drop(other);
    assert_eq!(alive(), before);
    // One that nobody finished goes too.
    let (word, ours) = text("ours");
    drop(list(1, &[word]));
    assert_eq!((Text::count(&ours), alive()), (1, before));
}

#[test]
fn it_is_changed_by_one_or_read_by_any_number() {
    let one = List::from(list(1, &[Value::Int(1)]));
    let two = List::clone(&one);
    {
        let (a, b) = (one.borrow(), two.borrow());
        assert_eq!((a.len(), b.len()), (1, 1));
        assert!(one.try_borrow_mut().is_err());
        drop(a);
        assert!(one.try_borrow_mut().is_err(), "somebody reads it still");
        assert!(two.try_borrow().is_ok());
    }
    {
        let mut a = one.borrow_mut();
        a.push(Value::Int(2));
        assert!(two.try_borrow().is_err() && two.try_borrow_mut().is_err());
        assert_eq!(a.len(), 2);
    }
    assert_eq!(shown(&two.borrow()), ["1", "2"]);
    // A reader more than 31 bits can count is refused, and changes nothing.
    one.at.busy().set(i32::MAX);
    assert!(one.try_borrow().is_err() && one.try_borrow_mut().is_err());
    assert_eq!(one.at.busy().get(), i32::MAX);
    one.at.busy().set(i32::MAX - 1);
    drop(one.borrow());
    one.at.busy().set(0);
    // The clash is an error of ours: it panics, and leaves everything as it was.
    let clashes: [&dyn Fn(); 3] = [
        &|| drop((one.borrow(), two.borrow_mut())),
        &|| drop((one.borrow_mut(), two.borrow())),
        &|| drop((one.borrow_mut(), two.borrow_mut())),
    ];
    for clash in clashes {
        assert!(catch_unwind(AssertUnwindSafe(clash)).is_err());
        assert!(one.try_borrow_mut().is_ok());
    }
}

/// Holders that functions have are counted by themselves, and everybody who asks for all holders
/// gets both. There is room for so many. Any more are counted among the others, in whatever order
/// they come and go.
#[test]
fn holders_that_functions_have_are_counted_beside_the_others() {
    let captured = |map: &Map| Map::captured(map);
    let goes = |one: Map| {
        Map::captured_once_less(&one);
        drop(one);
    };
    let of = || match Value::map(Default::default()) {
        Value::Map(map) => map,
        _ => unreachable!("a map"),
    };
    let map = of();
    let (one, two) = (captured(&map), captured(&map));
    assert_eq!((map.at.count().get(), map.at.captured().get()), (1, 2));
    assert_eq!(Map::strong_count(&map), 3);
    goes(one);
    assert_eq!((map.at.count().get(), map.at.captured().get()), (1, 1));
    goes(two);
    assert_eq!((map.at.count().get(), map.at.captured().get()), (1, 0));

    let most = usize::from(AMONG_OTHERS) - 1;
    let mut all: Vec<Map> = (0..most + 5).map(|_| captured(&map)).collect();
    assert_eq!((map.at.count().get(), map.at.functions()), (6, most));
    assert_eq!(Map::strong_count(&map), most + 6);
    let late = all.split_off(10);
    all.into_iter().for_each(goes);
    assert_eq!((map.at.count().get(), map.at.functions()), (6, most - 10));
    late.into_iter().for_each(goes);
    assert_eq!((map.at.count().get(), map.at.captured().get()), (1, 0));

    // Nobody else holds it any more, and none of the functions is in it.
    let (one, two) = (captured(&map), captured(&map));
    drop(map);
    assert_eq!(
        (one.at.count().get(), one.at.captured().get()),
        (2, AMONG_OTHERS)
    );
    assert_eq!(Map::strong_count(&one), 2);
    let three = captured(&one);
    assert_eq!(
        (one.at.count().get(), one.at.captured().get()),
        (3, AMONG_OTHERS)
    );
    [two, one].into_iter().for_each(goes);
    assert_eq!(Map::strong_count(&three), 1);
    goes(three);
}

/// Whoever keeps a block's memory when its last holder has gone finds in it how large it is.
#[test]
fn a_block_whose_values_are_gone_still_says_how_much_room_it_has() {
    fn holds<K: Kind>(own: usize, new: New<K>) {
        let at = ManuallyDrop::new(new).0.at;
        // SAFETY: this was the one holder, and it isn't used again. So what is in the block is
        // dropped once, here, and the block is given back once.
        unsafe {
            at.part().drop_in_place();
            assert_eq!((*at.part()).row.head.own(), own);
            dealloc(at.0.as_ptr().cast(), layout::<K>(own));
        }
        drops::one_less();
    }
    let (word, ours) = text("ours");
    let before = living();
    for own in [0, 1, 2, OWN] {
        holds(own, list(own, &[word.clone(), Value::Int(1)]));
        let mut map = New::<AMap>::with_room(own);
        map.push_value(word.clone());
        holds(own, map);
    }
    assert_eq!((Text::count(&ours), living()), (2, before));
}

/// Nobody gives a block a state yet. One that has one is read like any other. Whoever
/// wants to change it comes to the door, by each of the ways there are, and the VM's
/// loops leave it alone.
#[test]
fn a_block_with_a_state_is_changed_by_no_way_but_the_door() {
    use cig_native::block::{LENDS, WALKED};
    // How much room the block has is said there at all times, so that stays as it is.
    fn state_of(one: &List) -> &Cell<u16> {
        // SAFETY: nobody has the list to change it as long as one of these is there.
        unsafe { one.at.state() }
    }
    let mut one = List::from(list(1, &[Value::Int(1)]));
    let room = state_of(&one).get();
    assert_eq!(room, 1 << block::OWN_SHIFT);
    for state in [WALKED, LENDS].map(|bit| room | bit) {
        // Whoever sets one is a reader too.
        state_of(&one).set(state);
        one.at.busy().set(1);
        assert_eq!(shown(&one.borrow()), ["1"]);
        assert!(one.plain_mut().is_none());
        let ways: [&mut dyn FnMut(&mut List); 3] = [
            &mut |one| drop(one.borrow_mut()),
            &mut |one| drop(one.try_borrow_mut()),
            &mut |one| assert!(List::get_mut(one).is_some()),
        ];
        for way in ways {
            let said = catch_unwind(AssertUnwindSafe(|| way(&mut one))).expect_err("the door");
            let said = said.downcast::<String>().expect("words");
            assert!(said.contains("has the state"), "{said}");
            assert_eq!((one.at.busy().get(), state_of(&one).get()), (1, state));
        }
        // Somebody else who reads it is the error it always was.
        let reading = one.borrow();
        assert!(one.try_borrow_mut().is_err());
        drop(reading);
        state_of(&one).set(room);
        assert!(one.try_borrow_mut().is_err() && List::get_mut(&mut one).is_none());
        one.at.busy().set(0);
        one.borrow_mut().push(Value::Int(2));
        drop(one.borrow_mut().pop());
    }
}

#[test]
fn a_failure_while_it_is_read_or_changed_leaves_it_free_and_whole() {
    let (word, ours) = text("ours");
    for own in [0, 1, 2] {
        let one = List::from(list(own, std::slice::from_ref(&word)));
        let read = catch_unwind(AssertUnwindSafe(|| {
            let _reading = one.borrow();
            panic!("while it is read");
        }));
        assert!(read.is_err() && one.try_borrow_mut().is_ok());
        // In the middle of values that are put there, and while they are elsewhere.
        let changed = catch_unwind(AssertUnwindSafe(|| {
            let mut from = 0;
            one.borrow_mut().extend(std::iter::from_fn(|| {
                from += 1;
                assert!(from < 6, "while it is changed");
                Some(word.clone())
            }));
        }));
        assert!(changed.is_err() && one.try_borrow_mut().is_ok());
        assert_eq!(one.borrow().len(), 6);
        let elsewhere = catch_unwind(AssertUnwindSafe(|| {
            one.borrow_mut().elsewhere(9, |all| {
                all.pop();
                panic!("while they are elsewhere");
            });
        }));
        assert!(elsewhere.is_err() && one.try_borrow_mut().is_ok());
        assert_eq!(one.borrow().len(), 5);
        assert_eq!(Text::count(&ours), 7);
        drop(one);
        assert_eq!(Text::count(&ours), 2);
    }
    // No place, and the row is as it was.
    let one = List::from(list(2, &[word.clone(), word.clone()]));
    let nowhere: [&dyn Fn(); 3] = [
        &|| one.borrow_mut().insert(3, Value::Null),
        &|| drop(one.borrow_mut().remove(2)),
        &|| one.borrow_mut().take_from(&mut vec![word.clone()], 2),
    ];
    for wrong in nowhere {
        assert!(catch_unwind(AssertUnwindSafe(wrong)).is_err());
        assert_eq!((one.borrow().len(), Text::count(&ours)), (2, 4));
    }
    drop(one);
    // No memory, and the row is as it was: in the block and elsewhere.
    for own in [2, 1] {
        let one = List::from(list(own, &[word.clone(), word.clone()]));
        let room = one.borrow().capacity();
        let too_much: [&dyn Fn(); 4] = [
            &|| one.borrow_mut().reserve(usize::MAX),
            &|| one.borrow_mut().reserve_exact(usize::MAX / 2),
            &|| assert!(one.borrow_mut().fill(usize::MAX, |_| None).is_none()),
            &|| {
                one.borrow_mut()
                    .extend((0..usize::MAX).map(|_| Value::Null))
            },
        ];
        for much in too_much {
            assert!(catch_unwind(AssertUnwindSafe(much)).is_err());
            let row = one.try_borrow_mut().expect("nobody has it");
            assert_eq!((row.len(), row.capacity()), (2, room));
            assert_eq!((shown(&row), Text::count(&ours)), (vec![word.repr(); 2], 4));
        }
    }
}

/// A map's row says in two bytes how much room it has. One that is asked for more than that
/// refuses, whoever asks, before anything is written, and keeps what it has.
#[test]
fn a_row_that_cannot_say_so_much_refuses_it_and_stays_as_it_was() {
    const MOST: usize = u16::MAX as usize;
    let many = MOST + 5_000;
    let (word, ours) = text("ours");
    let one = || {
        let mut map = Entries::new();
        map.row.push(word.clone());
        map
    };
    for way in [
        "fill",
        "append",
        "take_from",
        "put",
        "reserve",
        "reserve_exact",
    ] {
        let mut map = one();
        let mut other = New::<AList>::with_room(0);
        let mut stack = Vec::new();
        match way {
            "append" => assert!(other.fill(many, |_| Some(Value::Null)).is_some()),
            _ => stack.resize_with(many, || Value::Null),
        }
        let asked = catch_unwind(AssertUnwindSafe(|| match way {
            "fill" => assert!(map.row.fill(many, |_| Some(Value::Null)).is_some()),
            "append" => map.row.append(&mut other.row),
            "take_from" => map.row.take_from(&mut stack, 0),
            "put" => map.row.put(std::mem::take(&mut stack)),
            "reserve" => map.row.reserve(many),
            _ => map.row.reserve_exact(many),
        }));
        assert!(asked.is_err(), "{way}");
        assert_eq!(
            (shown(&map.row), Text::count(&ours)),
            (vec![word.repr()], 3)
        );
        let left = if way == "append" {
            other.len()
        } else {
            stack.len()
        };
        assert_eq!(left, if way == "put" { 0 } else { many }, "{way}");
    }
    // As many as it can say it takes, one by one, and grows past the half of that. The next
    // one is refused.
    let mut map = one();
    map.row.extend((1..MOST as i64).map(Value::Int));
    assert_eq!((map.row.len(), map.row.capacity()), (MOST, MOST));
    for more in [1, many] {
        let asked = catch_unwind(AssertUnwindSafe(|| match more {
            1 => map.row.push(word.clone()),
            _ => map
                .row
                .extend(std::iter::repeat_with(|| word.clone()).take(more)),
        }));
        assert!(asked.is_err());
        assert_eq!((map.row.len(), Text::count(&ours)), (MOST, 3));
    }
    assert!(
        map.row[0].equals(&word)
            && matches!(map.row[MOST - 1], Value::Int(n) if n == MOST as i64 - 1)
    );
    // The memory of many with a few values in it: it has as much room as it can say.
    let mut few = Vec::with_capacity(many);
    few.push(word.clone());
    let mut map = one();
    map.row.put(few);
    assert_eq!((map.row.len(), map.row.capacity()), (1, MOST));
    drop(map);
    // Nor is one made with so much.
    let made = || drop(New::<AMap>::with_room(many));
    assert!(catch_unwind(AssertUnwindSafe(made)).is_err());
}

/// A copy is the same value and one holder more, whatever the kind.
#[test]
fn a_copy_of_any_kind_is_one_holder_more() {
    use crate::value::{Chain, Module};
    let root = Scope::root();
    let func = Rc::new(Function::walked(
        None,
        &Rc::from([]),
        FnCode::Block(Rc::new(Block {
            stmts: Vec::new(),
            span: Span::default(),
            pending: Pending::default(),
        })),
        &root,
    ));
    let builtin = Rc::new(*crate::stdlib::builtin_catalogue()[0]);
    let module = Rc::new(Module {
        name: "m",
        items: indexmap::IndexMap::new(),
    });
    let chain = Rc::new(Chain {
        name: "c".to_string(),
        steps: Vec::new(),
    });
    let words = Text::new("words");
    let one = List::from(list(1, &[Value::Int(1)]));
    let map = Map::from(Entries::with_capacity(1));
    let holders: [(Value, &dyn Fn() -> usize); 7] = [
        (Value::Str(words.clone()), &|| Text::count(&words)),
        (Value::List(one.clone()), &|| List::strong_count(&one)),
        (Value::Map(map.clone()), &|| Map::strong_count(&map)),
        (Value::Func(func.clone()), &|| Rc::strong_count(&func)),
        (Value::Builtin(builtin.clone()), &|| {
            Rc::strong_count(&builtin)
        }),
        (Value::Module(module.clone()), &|| Rc::strong_count(&module)),
        (Value::Chain(chain.clone()), &|| Rc::strong_count(&chain)),
    ];
    for (value, count) in &holders {
        assert_eq!(count(), 2, "{}", value.repr());
        let copy = value.copy();
        assert_eq!((count(), copy.tag()), (3, value.tag()), "{}", value.repr());
        assert!(copy.equals(value));
        drop(copy);
        assert_eq!(count(), 2, "{}", value.repr());
    }
    for value in [
        Value::Null,
        Value::bool(true),
        Value::Int(-7),
        Value::float(0.5),
    ] {
        assert_eq!(value.copy().repr(), value.repr());
    }
}

#[test]
fn only_one_holder_gets_at_it_without_a_borrow() {
    let mut one = List::from(list(1, &[Value::Int(1)]));
    List::get_mut(&mut one)
        .expect("one holder")
        .push(Value::Int(2));
    let two = List::clone(&one);
    assert!(List::get_mut(&mut one).is_none());
    drop(two);
    assert_eq!(List::get_mut(&mut one).expect("one again").len(), 2);
    let (_, all) = one.borrow_mut().let_go();
    assert_eq!(shown(&all), ["1", "2"]);
    assert!(one.borrow().is_empty());
}

/// A row does what a `Vec` does, wherever its values lie: in the block until one
/// doesn't fit, and elsewhere from then on.
///
/// Under Miri each room that it begins with has one history of 15 steps, the first five of them a
/// `push`, and each other thing is done four times.
#[test]
fn a_row_goes_as_a_vector_does_through_any_history() {
    let mut rolls = Rolls(0x9e37_79b9_7f4a_7c15);
    let (histories, steps) = if cfg!(miri) { (9, 15) } else { (1500, 80) };
    let mut done = 0;
    let (word, ours) = text("ours");
    let (before, taken) = (alive(), living());
    let (mut moved, mut stayed) = (0, 0);
    for history in 0..histories {
        let own = [0, 1, 2, 3, 4, 7, OWN - 1, OWN, OWN + 1][history % 9];
        let held = List::from(New::with_room(own));
        let mut model: Vec<Value> = Vec::new();
        let mut was_moved = own > OWN;
        for step in 0..steps {
            let value = match rolls.below(3) {
                0 => Value::Int(step),
                1 => word.clone(),
                _ => Value::list(vec![word.clone(), Value::Int(step)]),
            };
            let len = model.len();
            let (mut row, at) = (held.borrow_mut(), rolls.below(len + 1));
            let room = row.capacity() + row.gone();
            match what_next(&mut rolls, (15, 0, 4..15), (step, steps), &mut done) {
                0..=3 => {
                    row.push(value.clone());
                    model.push(value);
                }
                4 => {
                    let (a, b) = (row.pop(), model.pop());
                    assert_eq!(a.map(|v| v.repr()), b.map(|v| v.repr()));
                }
                5 => {
                    row.insert(at, value.clone());
                    model.insert(at, value);
                }
                6 if at < len => {
                    let (a, b) = (row.remove(at), model.remove(at));
                    assert_eq!(a.repr(), b.repr());
                }
                7 => {
                    row.truncate(at);
                    model.truncate(at);
                }
                8 => {
                    let more: Vec<Value> = (0..rolls.below(6)).map(|_| value.clone()).collect();
                    row.extend(more.iter().cloned());
                    model.extend(more);
                }
                9 => {
                    // The end of a stack of values.
                    let mut stack: Vec<Value> =
                        (0..rolls.below(6)).map(|_| value.clone()).collect();
                    let from = rolls.below(stack.len() + 1);
                    model.extend(stack[from..].iter().cloned());
                    row.take_from(&mut stack, from);
                    assert_eq!(stack.len(), from);
                }
                10 => {
                    let all: Vec<Value> = (0..rolls.below(5)).map(|_| value.clone()).collect();
                    model = all.clone();
                    row.put(all);
                }
                11 => {
                    let n = rolls.below(9);
                    if n < 5 {
                        row.reserve(n);
                    } else {
                        row.reserve_exact(n - 5);
                    }
                    assert!(row.capacity() - len >= n % 5);
                }
                13 => {
                    // All that another row has, wherever that has it.
                    let more: Vec<Value> = (0..rolls.below(6)).map(|_| value.clone()).collect();
                    let mut other = list(rolls.below(6), &more);
                    row.append(&mut other.row);
                    assert!(other.is_empty());
                    model.extend(more);
                }
                12 if step % 3 == 0 => {
                    let all = row.take();
                    assert_eq!(shown(&all), shown(&model));
                    model.clear();
                }
                12 => {
                    let order = |a: &Value, b: &Value| a.repr().cmp(&b.repr());
                    row.sort_by(order);
                    model.sort_by(order);
                }
                _ => {
                    row.shrink_to(rolls.below(9));
                }
            }
            assert_eq!(row.len(), model.len());
            assert!(row.capacity() >= row.len());
            // It is made longer only where there is no room.
            let whole = row.capacity() + row.gone();
            assert!(whole <= room.max(len).max(4) * 2 + 9, "{room} {whole}");
            drop(row);
            assert_eq!(shown(&held.borrow()), shown(&model));
            // Where it was made, or for good somewhere else.
            was_moved |= !in_the_block(&held);
            assert_eq!(
                !in_the_block(&held),
                was_moved && own > 0 || own == 0 && !in_the_block(&held)
            );
        }
        drop(held);
        drop(model);
        assert_eq!(
            (Text::count(&ours), alive()),
            (2, before),
            "all of it is gone"
        );
        assert_eq!(living(), taken, "and all the memory it had");
        moved += usize::from(was_moved);
        stayed += usize::from(!was_moved);
    }
    assert!(
        moved > histories / 4 && stayed > 0,
        "{moved} moved, {stayed} stayed"
    );
}

/// A list that loses its first items is a vector that does, whatever else is done to it. Its
/// row begins further on then, and every way that wants its memory whole has to know.
///
/// Under Miri each length that it begins with has one history of 27 steps, and each of the twenty
/// things that come once in a hundred is done three times.
#[test]
fn a_queue_goes_as_a_vector_does_through_any_history() {
    let mut rolls = Rolls(0x2545_f491_4f6c_dd1d);
    let (histories, steps) = if cfg!(miri) { (7, 27) } else { (600, 300) };
    let mut done = 0;
    let (word, ours) = text("ours");
    let (before, taken) = (alive(), living());
    // How often the row began further on, had a value put in front again, got places for more
    // there, went back, and was made longer or handed on while it did.
    let (mut on, mut again, mut made, mut back, mut whole) = (0, 0, 0, 0, 0);
    for history in 0..histories {
        let many = [0, 3, OWN - 1, OWN, OWN + 1, 60, 200][history % 7];
        let many = if cfg!(miri) { many.min(40) } else { many };
        let own = many % 5;
        let held = List::from(list(own, &[]));
        // Who captured it is said right beside what the row says of itself.
        let captured = (history % 2 == 0).then(|| List::captured(&held));
        let mut model: Vec<Value> = Vec::new();
        for n in 0..many {
            let value = if n % 3 == 0 {
                word.clone()
            } else {
                Value::Int(n as i64)
            };
            held.borrow_mut().push(value.clone());
            model.push(value);
        }
        // Some take out more than they put in, some as much, some less.
        let takes = [30, 40, 50][history % 3];
        for step in 0..steps {
            let value = if step % 4 == 0 {
                word.clone()
            } else {
                Value::Int(-step)
            };
            let (mut row, len) = (held.borrow_mut(), model.len());
            let (gone, room) = (row.gone(), row.capacity());
            assert!(gone == 0 || room > 0, "there is no room, and yet memory");
            let near = rolls.below(len / 4 + 1);
            match what_next(&mut rolls, (100, 79, 80..100), (step, steps), &mut done) {
                n if n < takes && len > 0 => {
                    let at = if n % 5 == 0 { near } else { 0 };
                    assert_eq!(row.remove(at).repr(), model.remove(at).repr());
                    on += usize::from(row.gone() > gone);
                }
                n if n < 80 => {
                    row.push(value.clone());
                    model.push(value);
                }
                80..=84 => {
                    row.insert(near.min(len), value.clone());
                    model.insert(near.min(len), value);
                    again += usize::from(row.gone() < gone && row.len() == len + 1);
                    made += usize::from(gone == 0 && row.gone() > 0);
                }
                85..=88 => {
                    let more: Vec<Value> = (0..rolls.below(12)).map(|_| value.clone()).collect();
                    row.extend(more.iter().cloned());
                    model.extend(more);
                }
                89 if len > 0 => {
                    let at = rolls.below(len);
                    assert_eq!(row.remove(at).repr(), model.remove(at).repr());
                }
                90 => assert_eq!(row.pop().is_some(), model.pop().is_some()),
                91 => {
                    row.truncate(len / 2);
                    model.truncate(len / 2);
                }
                92 => {
                    let more = rolls.below(80);
                    row.reserve(more);
                    assert!(row.capacity() - row.len() >= more);
                }
                93 => {
                    let more = rolls.below(20);
                    row.reserve_exact(more);
                    assert!(row.capacity() - row.len() >= more);
                }
                94 => {
                    let mut other = list(0, &[]);
                    other.append(row.row_mut());
                    assert!(row.is_empty() && shown(&other) == shown(&model));
                    row.append(other.row_mut());
                }
                95 => {
                    let all = row.take();
                    assert_eq!(shown(&all), shown(&model));
                    assert!(row.is_empty() && row.gone() == 0);
                    row.put(all);
                    whole += usize::from(gone > 0);
                }
                96 => row.shrink_to(rolls.below(50)),
                97 => {
                    row.reverse();
                    model.reverse();
                }
                98 => {
                    let mut all: Vec<Value> = (0..rolls.below(9)).map(|_| value.clone()).collect();
                    model.extend(all.iter().cloned());
                    row.take_from(&mut all, 0);
                }
                _ => {
                    // Somebody else has a copy of it.
                    let copy = list(0, &row);
                    assert_eq!(shown(&copy), shown(&model));
                }
            }
            if gone > 0 && row.gone() == 0 && row.capacity() == room + gone {
                back += 1;
            } else if gone > 0 && row.gone() == 0 && row.capacity() > room + gone {
                whole += 1;
            }
            assert_eq!(row.len(), model.len());
            assert!(row.capacity() >= row.len() && (row.gone() == 0 || row.capacity() > 0));
            // How much room the block has stays as it was. Beside it the state says whether a
            // place in front is free, and nothing else. No list has anything but values.
            let is_gone = if row.gone() > 0 { block::GONE } else { 0 };
            let state = (own as u16) << block::OWN_SHIFT | is_gone;
            assert_eq!(row.row().state_and_flat(), (state, [0; 3]));
            drop(row);
            if step % 7 == 0 || step + 1 == steps {
                assert_eq!(shown(&held.borrow()), shown(&model), "{history} {step}");
            }
        }
        if let Some(captured) = captured {
            assert_eq!((held.at.count().get(), held.at.functions()), (1, 1));
            List::captured_once_less(&captured);
        }
        drop((held, model));
        assert_eq!(
            (Text::count(&ours), alive()),
            (2, before),
            "all of it is gone"
        );
        assert_eq!(living(), taken, "and all the memory it had");
    }
    if !cfg!(miri) {
        let least = histories / 4;
        assert!(
            on > 10 * least && [again, made, back, whole].iter().all(|&n| n > least),
            "{on} times further on, {again} again in front, {made} made, {back} back, {whole} whole"
        );
    }
}

/// What the items of a list are, whichever way they lie, and that the list says of itself what is
/// so (7): one length at most, and the memory for as many as it says.
fn seen(list: &List) -> Vec<String> {
    let before = list.at.busy().get();
    let all = shown(&list.items());
    assert_eq!(list.at.busy().get(), before, "nobody reads it any more");
    // SAFETY: nobody has it to change it while this is read.
    let row = unsafe { &(*list.at.part()).row };
    let (state, [ints, floats, bools]) = (row.kind(), row.head.flat);
    let of_a_kind = [block::INTS, block::FLOATS, block::BOOLS].map(|kind| kind == state);
    let lengths = [ints, floats, bools].map(|n| n as usize);
    for (is_of_it, n) in of_a_kind.into_iter().zip(lengths) {
        assert!(n == 0 || is_of_it && n == all.len() && n <= row.capacity());
    }
    assert_eq!(before == block::FLAT, state != 0, "{before:#x} {state:#x}");
    assert!(state == 0 || row.head.many() == 0);
    let a_value_has = [2, 2, 16].into_iter().zip(of_a_kind);
    for (many, _) in a_value_has.filter(|(_, is_of_it)| *is_of_it) {
        assert_eq!(
            (row.gone() + row.capacity()) % many,
            0,
            "as much as some values take"
        );
    }
    assert_eq!(list.len(), all.len());
    all
}

/// A list whose items lie as such is a vector of values as well, whatever is done to it and
/// whenever one of another kind comes.
///
/// Under Miri there is one history of 30 steps for each kind with each share of other items, the first
/// ten of them a push, and each other thing is done three times or more.
#[test]
fn a_list_of_numbers_goes_as_a_vector_does_through_any_history() {
    let mut rolls = Rolls(0x5851_f42d_4c95_7f2d);
    let (histories, steps) = if cfg!(miri) { (9, 30) } else { (900, 300) };
    let most = if cfg!(miri) { 30 } else { 90 };
    let mut done = 0;
    let (word, ours) = text("ours");
    let (before, taken) = (alive(), living());
    // How often a list began as one of numbers, became one of values with items in it, was a
    // queue, and grew.
    let (mut flat, mut plain, mut on, mut grown) = (0, 0, 0, 0);
    for history in 0..histories {
        let of = |rolls: &mut Rolls, kind: usize| match kind {
            0 => Value::Int(rolls.0 as i64),
            1 => Value::Float(Real::new(f64::from_bits(rolls.0))),
            2 => Value::bool(rolls.0 & 64 != 0),
            3 => word.clone(),
            _ => Value::Null,
        };
        let own = [0, 0, 1, 2, 5, OWN][rolls.below(6)];
        let mut held = List::from(list(own, &[]));
        let mut model: Vec<Value> = Vec::new();
        // Most of what comes is of one kind. In a third of them nothing else ever does.
        let mut kind = history % 3;
        let others = [0, 2, 9][history / 3 % 3];
        for step in 0..steps {
            rolls.below(2);
            let len = model.len();
            let was_flat = held.at.busy().get() == block::FLAT;
            let value = match rolls.below(100) {
                n if n < others => of(&mut rolls, n % 5),
                _ => of(&mut rolls, kind),
            };
            let at = rolls.below(len + 1);
            match what_next(&mut rolls, (40, 0, 16..40), (step, steps), &mut done) {
                0..=15 => {
                    let room = held.at.state_room();
                    assert!(held.push_item(value.clone()).is_ok());
                    model.push(value);
                    grown += usize::from(was_flat && held.at.state_room() > room);
                    flat += usize::from(len == 0 && held.at.busy().get() == block::FLAT);
                }
                16..=18 => {
                    let popped = held.pop_item().expect("nobody has it open");
                    assert_eq!(popped.map(|v| v.repr()), model.pop().map(|v| v.repr()));
                }
                19..=24 if at < len => {
                    if !held.put_item(at, &value) {
                        held.borrow_mut()[at] = value.clone();
                    }
                    model[at] = value;
                }
                25..=29 => {
                    let at = [0, 0, at][rolls.below(3)];
                    if at < len {
                        let gone = held.at.state_gone();
                        let out = held.remove_item(at);
                        let out = out.unwrap_or_else(|| held.borrow_mut().remove(at));
                        assert_eq!(out.repr(), model.remove(at).repr());
                        on += usize::from(was_flat && held.at.state_gone() > gone);
                    }
                }
                30 => {
                    // Whoever hasn't been taught to look gets a list of values.
                    assert_eq!(shown(&held.borrow()), shown(&model));
                    assert!(held.at.busy().get() == 0);
                    plain += usize::from(was_flat && len > 0);
                }
                31 => {
                    // As it was made, with the items that it has.
                    held = List::made(list(rolls.below(OWN + 1), &model));
                }
                32 => {
                    let ints: Vec<i64> = (0..rolls.below(most)).map(|n| n as i64 - 4).collect();
                    held = List::of_these(ints.iter().copied());
                    model = ints.into_iter().map(Value::Int).collect();
                }
                33 => {
                    let bits: Vec<u8> = (0..rolls.below(most))
                        .map(|n| u8::from(n % 3 == 0))
                        .collect();
                    held = List::of_these(bits.iter().copied());
                    model = bits.into_iter().map(|is| Value::bool(is != 0)).collect();
                }
                34 => {
                    // Somebody reads it, and somebody else can as well. Nobody can change it.
                    let (look, more) = (held.look(), held.look());
                    assert_eq!(shown(&look.to_vec()), shown(&more.to_vec()));
                    assert!(held.try_borrow_mut().is_err());
                    assert!(held.pop_item().is_err() && held.push_item(Value::Null).is_err());
                    assert!(!held.put_item(0, &value) && held.remove_item(0).is_none());
                }
                35 => {
                    held.borrow_mut().clear();
                    model.clear();
                    kind = rolls.below(4);
                }
                36 => {
                    let Some(items) = List::get_mut(&mut held) else {
                        unreachable!("there is one holder");
                    };
                    items.row_mut().extend([value.clone(), value.clone()]);
                    model.extend([value.clone(), value]);
                }
                37 => {
                    // More often than not near one of its ends.
                    let at = [0, len, at][rolls.below(3)];
                    if !held.insert_item(at, &value) {
                        held.borrow_mut().insert(at, value.clone());
                    }
                    model.insert(at, value);
                }
                38 => {
                    let turned = held.changed(|n| n.reverse(), |x| x.reverse(), |is| is.reverse());
                    assert_eq!(turned.is_some(), was_flat);
                    if let Some(turned) = turned {
                        held = turned;
                        model.reverse();
                    }
                }
                _ => {
                    let said = held.item(at).map(|v| v.repr());
                    assert_eq!(said, model.get(at).map(Value::repr));
                }
            }
            if rolls.below(4) == 0 {
                assert_eq!(seen(&held), shown(&model), "{history}");
            }
        }
        assert_eq!(seen(&held), shown(&model), "{history}");
        drop((held, model));
        assert_eq!(
            (Text::count(&ours), alive()),
            (2, before),
            "all of it is gone"
        );
        assert_eq!(living(), taken, "and all the memory it had");
    }
    let least = if cfg!(miri) { 1 } else { 500 };
    let all = [flat, plain, on, grown];
    assert!(
        all.iter().all(|n| *n >= least),
        "{all:?}: flat, plain, further on, grown"
    );
}

/// A list of few numbers becomes one of values where it lies: 0 to 9 items of each kind, in a
/// block of its own and elsewhere, and with places free in front.
#[test]
fn a_few_numbers_become_values_where_they_lie() {
    let of = |kind: usize, n: usize| match kind {
        0 => Value::Int(n as i64 * 0x0102_0304_0506_0708 - 3),
        1 => Value::Float(Real::new(n as f64 * 1.25 - 1.0)),
        _ => Value::bool(n % 3 != 1),
    };
    for (kind, in_the_block) in [0, 1, 2].into_iter().flat_map(|k| [(k, true), (k, false)]) {
        for (many, gone) in (0..=9).flat_map(|n| [(n, 0), (n, 1), (n, 2), (n, 3)]) {
            let all: Vec<Value> = (0..many + gone).map(|n| of(kind, n)).collect();
            let held = match in_the_block {
                true => List::made(list(all.len(), &all)),
                false => {
                    let held = List::from(list(0, &[]));
                    for value in &all {
                        assert!(held.push_item(value.clone()).is_ok());
                    }
                    held
                }
            };
            for value in &all[..gone] {
                assert_eq!(held.remove_item(0).map(|v| v.repr()), Some(value.repr()));
            }
            assert_eq!(seen(&held), shown(&all[gone..]));
            let (taken, memory) = (living(), held.at.whole_in_values());
            let is_empty = many + gone == 0;
            assert_eq!(held.at.busy().get() == block::FLAT, !is_empty);
            assert_eq!(
                shown(&held.borrow()),
                shown(&all[gone..]),
                "{kind} {many} {gone}"
            );
            assert_eq!(seen(&held), shown(&all[gone..]));
            if many <= memory {
                assert_eq!((living(), held.at.whole_in_values()), (taken, memory));
            }
            held.borrow_mut().push(Value::Null);
            assert_eq!(held.len(), many + 1);
        }
    }
}

/// Whoever reads the items from the first to the last gets each of them once, as the value that it
/// is, however many there are. The list stays as it is, and an error ends it.
#[test]
fn numbers_are_read_some_at_a_time() {
    for many in [0, 1, PIECE - 1, PIECE, PIECE + 1, 5 * PIECE + 3] {
        let ints = List::of_these((0..many).map(|n| n as i64 - 7));
        let floats = List::of_these((0..many).map(|n| n as f64 / 4.0));
        let bools = List::of_these((0..many).map(|n| u8::from(n % 3 == 0)));
        let values = (0..many).map(|n| Value::str(format!("{n}"))).collect();
        let Value::List(values) = Value::list(values) else {
            panic!("a list")
        };
        for list in [&ints, &floats, &bools, &values] {
            let mut read = Vec::new();
            let is_whole = list.look().in_pieces(|some| {
                read.extend(some.iter().map(copy_of));
                Ok::<(), ()>(())
            });
            assert!(is_whole.is_ok());
            let one_by_one: Vec<Value> = (0..many).filter_map(|n| list.item(n)).collect();
            assert_eq!(Value::list(read).repr(), Value::list(one_by_one).repr());
            assert!(!list.is_open());
        }
        assert!([&ints, &floats, &bools]
            .iter()
            .all(|list| list.is_of_numbers()));
        let mut pieces = 0;
        let ends = ints.look().in_pieces(|_| {
            pieces += 1;
            Err(pieces)
        });
        assert_eq!(
            (ends, pieces),
            if many == 0 { (Ok(()), 0) } else { (Err(1), 1) }
        );
    }
}

/// A list chooses how its items lie when it gets its first memory. One whose memory is for values
/// keeps them, also when it has run empty. One of numbers gives way to what can't lie there, and
/// what is made of either has the form that it has.
#[test]
fn a_list_chooses_when_it_gets_its_first_memory() {
    let of = |items: &[Value]| {
        let held = List::from(list(0, &[]));
        for item in items {
            assert!(held.push_item(item.clone()).is_ok());
        }
        held
    };
    let text = Value::str("text");
    let ints = [3, 1, 2].map(Value::Int);
    // Of values, and empty: ints lie in it as values.
    let values = of(std::slice::from_ref(&text));
    assert!(values.pop_item().is_ok_and(|item| item.is_some()));
    for n in &ints {
        assert!(values.push_item(n.clone()).is_ok());
    }
    let numbers = of(&ints);
    assert_eq!(
        (values.is_of_numbers(), numbers.is_of_numbers()),
        (false, true)
    );
    assert_eq!((seen(&values), values.len()), (seen(&numbers), 3));
    // A part of it and what it's joined to are new lists of values: nobody looks what they are.
    assert!(!values.part(0..3).is_of_numbers() && !values.joined(&values).is_of_numbers());
    assert!(numbers.part(0..3).is_of_numbers() && numbers.joined(&numbers).is_of_numbers());
    // Of numbers, and empty: another kind of number has it made for that, and a text for values.
    while numbers.pop_item().is_ok_and(|item| item.is_some()) {}
    assert!(numbers.is_of_numbers() && numbers.is_empty());
    assert!(numbers.push_item(Value::float(0.5)).is_ok());
    assert!(numbers.is_of_numbers() && seen(&numbers) == ["0.5"]);
    assert!(numbers.pop_item().is_ok() && numbers.push_item(text.clone()).is_ok());
    assert!(!numbers.is_of_numbers() && seen(&numbers) == ["\"text\""]);
    // A literal that is put together in parts has room from the start, and its first item says it.
    for (first, is_of_numbers) in [(&ints[0], true), (&text, false)] {
        let parts = List::from(list(3, &[]));
        assert!(parts.append_item(first.clone()).is_ok());
        assert_eq!(parts.is_of_numbers(), is_of_numbers);
    }
}

/// A list with these items in it one after the other: `as_values` has it one of values from the
/// start.
fn filled_with(items: &[Value], as_values: bool) -> List {
    let held = List::from(list(0, &[]));
    if as_values {
        held.made_plain(items.len().max(1));
    }
    for item in items {
        assert!(held.push_item(item.clone()).is_ok());
    }
    held
}

/// Whatever goes into a list lies there as its own items do, if all of it can, and else the list has
/// values from then on. It's the same whether it's put behind them or a new list is made of both. One
/// that has no memory yet goes by what comes.
#[test]
fn a_list_takes_the_items_of_another_as_its_own_lie() {
    use cig_native::tagset::Lists;
    let word = Value::str("text");
    let ints = [Value::Int(4), Value::Int(-9), Value::Int(1 << 50)];
    let floats = [Value::float(0.5), Value::float(-0.0)];
    let bools = [Value::bool(true), Value::bool(false)];
    let mixed = [Value::Int(1), word.clone()];
    let texts = [word.clone(), Value::Null];
    let sorts: [&[Value]; 6] = [&ints, &floats, &bools, &mixed, &texts, &[]];
    let kind_of = |items: &[Value]| match items {
        [Value::Int(_), .., Value::Int(_)] => Lists::INTS,
        [Value::Float(_), ..] => Lists::FLOATS,
        [Value::Bool(_), ..] => Lists::BOOLS,
        [] => Lists::NONE,
        _ => Lists::VALUES,
    };
    for (own, more) in sorts.iter().flat_map(|own| sorts.map(|more| (*own, more))) {
        for (a, b) in [(false, false), (false, true), (true, false), (true, true)] {
            let (to, from) = (filled_with(own, a), filled_with(more, b));
            let what = format!("{:?} {a} and {:?} {b}", shown(own), shown(more));
            let both: Vec<Value> = own.iter().chain(more).cloned().collect();
            let had = to.lies();
            assert_eq!(had, if a { Lists::VALUES } else { kind_of(own) }, "{what}");
            let new = to.joined(&from);
            assert!(to.takes(&from), "{what}");
            assert_eq!(seen(&to), shown(&both), "{what}");
            assert_eq!(seen(&new), shown(&both), "{what}");
            assert_eq!(seen(&from), shown(more), "{what}");
            let fits = had == kind_of(more) || more.is_empty();
            let want = match had.is_empty() {
                // It has had no memory yet: what comes says it, however that lay.
                true => kind_of(more),
                false if fits => had,
                false => Lists::VALUES,
            };
            assert_eq!(to.lies(), want, "{what}");
            if !own.is_empty() {
                assert_eq!(new.lies(), want, "{what}, made anew");
            }
            // And with itself.
            assert!(to.takes(&to));
            assert_eq!(to.lies(), want, "{what}, twice");
            assert_eq!(to.len(), 2 * both.len());
        }
    }
}

/// Up to four numbers have the room that they'd take as values, whoever made the list. So they become
/// values where they lie, and no memory is asked for.
#[test]
fn a_few_numbers_have_the_room_that_they_would_take_as_values() {
    // SAFETY: nobody changes it while this is read.
    let lies_at = |list: &List| unsafe { (*list.at.part()).row.items_lie_at() };
    for many in 1..=FEW {
        let ints: Vec<i64> = (0..many as i64).map(|n| n - 2).collect();
        let bools: Vec<u8> = (0..many as u8).map(|n| n % 2).collect();
        let half = |n: usize| n as f64 + 0.5;
        for list in [
            List::of_all(&ints),
            List::of_these(ints.iter().copied()),
            List::of_so_many(many, |at| ints.get(at).copied()).expect("all are there"),
            List::of_so_many(many, |at| Some(half(at))).expect("all are there"),
            List::of_all(&bools),
        ] {
            let (words, at) = (seen(&list), lies_at(&list));
            assert!(list.has_numbers());
            assert_eq!(list.made_plain(0), at, "{words:?}");
            assert!(!list.has_numbers());
            assert_eq!(seen(&list), words);
        }
    }
}

/// The copy that a loop walks has the numbers of the next walk written over its own, where they find
/// room there and nobody else has it. In any other case nothing is changed.
#[test]
fn numbers_are_written_over_those_of_the_walk_before() {
    const KEPT: usize = 8;
    let ints = |of: std::ops::Range<i64>| -> Vec<Value> { of.map(Value::Int).collect() };
    let floats = |many: usize| vec![Value::float(0.5); many];
    let bools = |many: usize| vec![Value::bool(true); many];
    for (had, of, is) in [
        (ints(0..5), ints(7..9), true),
        (ints(0..5), ints(7..12), true),
        (ints(0..2), Vec::new(), false),
        (floats(3), floats(2), true),
        (bools(9), bools(8), true),
        // Another kind, and more than there is room for.
        (ints(0..5), floats(2), false),
        (floats(5), ints(0..2), false),
        (ints(0..5), ints(0..40), false),
        // The room of many isn't kept for few.
        (ints(0..100), ints(0..20), true),
        (ints(0..100), ints(0..3), false),
    ] {
        let (copy, of) = (filled_with(&had, false), filled_with(&of, false));
        let what = format!("{:?} over {:?}", shown(&had), seen(&of));
        // SAFETY: nobody changes it while this is read.
        let lies_at = || unsafe { (*copy.at.part()).row.items_lie_at() };
        let (at, form) = (lies_at(), copy.lies());
        let other = Held::clone(&copy);
        assert!(!copy.has_those_of(&of, KEPT), "{what}: two have it");
        drop(other);
        assert_eq!(copy.has_those_of(&of, KEPT), is, "{what}");
        assert_eq!((lies_at(), copy.lies()), (at, form), "{what}");
        assert_eq!(
            seen(&copy),
            if is { seen(&of) } else { shown(&had) },
            "{what}"
        );
        assert!(!of.has_those_of(&of, KEPT), "{what}: itself");
    }
    // A list of values has none, on either side.
    let (plain, flat) = (
        filled_with(&ints(0..3), true),
        filled_with(&ints(0..3), false),
    );
    assert!(!plain.has_those_of(&flat, KEPT) && !flat.has_those_of(&plain, KEPT));
}

/// A list of numbers that becomes one of values takes the memory that it has with it, where that
/// has to be more: the numbers lie at its beginning, and are values in there afterwards. So never
/// is there a second list beside the first.
#[test]
fn a_list_becomes_plain_in_memory_that_grows() {
    fn whole<T: Flat>(items: impl Fn(usize) -> T) {
        for many in [1, 4, 5, 8, 9, 31, 32, 33, 64, 65, 1_000, 5_000] {
            for own in [0, many.min(OWN)] {
                let held = List::empty_of(T::KIND, own);
                for n in 0..many {
                    assert!(held.push_item(items(n).value()).is_ok());
                }
                // Some are gone in front, as in a queue.
                let gone = many / 5;
                for _ in 0..gone {
                    assert!(held.remove_item(0).is_some());
                }
                let (was, room) = (seen(&held), held.room().div_ceil(in_one::<T>()));
                let before = crate::test_heap::living();
                held.made_plain(0);
                assert!(!held.is_of_numbers());
                assert_eq!(seen(&held), was, "{many} in {own}");
                // One block at the most is there that wasn't: where they lay in the list's own.
                let now = crate::test_heap::living();
                assert!((0..=1).contains(&(now - before)), "{many} in {own}, {room}");
                // It's a list of values as any other.
                held.made_plain(many);
                assert!(held.room() >= held.len() + many);
                assert!(held.push_item(Value::Null).is_ok());
                assert_eq!(held.len(), was.len() + 1);
            }
        }
    }
    whole(|n| n as i64 - 3);
    whole(|n| n as f64 / 4.0);
    whole(|n| u8::from(n % 3 == 0));
}

/// What machine code asks for: room for one more of the kind that a list has, an item that is lent,
/// a list for a kind, and that a list which it has filled be what any other maker would have made.
#[test]
fn machine_code_gets_room_items_and_lists_of_a_kind() {
    let (word, ours) = text("ours");
    let kinds: [(u16, [Value; 2]); 4] = [
        (block::INTS, [Value::Int(-7), Value::Int(1 << 40)]),
        (
            block::FLOATS,
            [Value::Float(Real::new(-0.0)), Value::Float(Real::new(2.5))],
        ),
        (block::BOOLS, [Value::bool(true), Value::bool(false)]),
        (0, [word.clone(), Value::Null]),
    ];
    for (kind, items) in kinds {
        let held = List::empty_of(kind, 3);
        assert_eq!((held.len(), held.is_of_numbers()), (0, kind != 0));
        assert!(held.room() >= 3);
        // (Machine code writes the items itself, and then how many there are, where this kind has that.)
        // SAFETY: nobody changes the list while it's read.
        assert_eq!(unsafe { &(*held.at.part()).row }.kind(), kind);
        for n in 0..100 {
            if held.len() == held.room() {
                let was = seen(&held);
                let at = held.makes_room();
                assert!(
                    held.room() > held.len() && seen(&held) == was,
                    "and it kept its kind"
                );
                // SAFETY: nobody changes the list while its numbers are read.
                assert_eq!(at, unsafe { &(*held.at.part()).row }.items_lie_at());
            }
            assert!(held.push_item(items[n % 2].clone()).is_ok());
            assert_eq!(held.is_of_numbers(), kind != 0);
        }
        // An item is lent: no holder more is counted.
        let holders = Text::count(&ours);
        for (n, item) in items.iter().enumerate() {
            let lent = held.lends_item(98 + n).expect("it's there");
            assert_eq!(lent, cig_native::value::taken_apart(item));
        }
        assert_eq!((held.lends_item(100), Text::count(&ours)), (None, holders));
        // A list of values that are all of one kind settles, once, and for its one holder.
        let plain = List::from(list(2, &items));
        let other = plain.clone();
        plain.settles();
        assert!(!plain.is_of_numbers(), "somebody else has it");
        drop(other);
        plain.settles();
        plain.settles();
        assert_eq!(plain.is_of_numbers(), kind != 0);
        assert_eq!(seen(&plain), shown(&items));
    }
    let mixed = List::from(list(2, &[Value::Int(1), Value::Float(Real::new(1.0))]));
    mixed.settles();
    assert!(!mixed.is_of_numbers());
    assert_eq!(Text::count(&ours), 2);
}

/// Taking the first item out of a long list moves nothing, and a queue moves each item twice
/// at the most for one that is taken out, whatever its length.
#[test]
fn a_queue_moves_few_values() {
    let moved = |of: &mut dyn FnMut()| {
        let before = MOVED.with(Cell::get);
        of();
        MOVED.with(Cell::get) - before
    };
    let most = if cfg!(miri) { 100 } else { 20_000 };
    let mut long = List::from(list(0, &(0..most).map(Value::Int).collect::<Vec<_>>()));
    let row = List::get_mut(&mut long).expect("nobody else has it");
    let emptied = moved(&mut || {
        for n in 0..most {
            assert!(matches!(row.remove(0), Value::Int(i) if i == n));
        }
    });
    assert_eq!((emptied, row.len()), (0, 0));
    for length in [OWN + 1, 100, if cfg!(miri) { 40 } else { 3_000 }] {
        let mut queue = List::from(list(0, &vec![Value::Null; length]));
        let row = List::get_mut(&mut queue).expect("nobody else has it");
        let turns = 10 * length;
        let more = moved(&mut || {
            for n in 0..turns {
                row.push(Value::Int(n as i64));
                drop(row.remove(0));
            }
        });
        assert_eq!(row.len(), length);
        assert!(
            more <= 2 * turns + 2 * length,
            "{more} moved in {turns} turns of {length}"
        );
        assert!(
            row.capacity() + row.gone() <= 4 * length,
            "it takes no more and more memory"
        );
        // One that is full to the last place, and loses one before it gets one.
        row.shrink_to(0);
        assert_eq!((row.capacity(), row.gone()), (length, 0));
        let more = moved(&mut || {
            for n in 0..turns {
                drop(row.remove(0));
                row.push(Value::Int(n as i64));
            }
        });
        assert!(
            more <= 2 * turns + 2 * length,
            "{more} moved in {turns} turns of {length}"
        );
        // The other way round, and both ways by turns.
        let mut rolls = Rolls(0x9e37_79b9_7f4a_7c15);
        for both in [false, true] {
            let more = moved(&mut || {
                for n in 0..turns {
                    if both && rolls.below(2) == 0 {
                        row.push(Value::Int(n as i64));
                        drop(row.remove(0));
                    } else {
                        row.insert(0, Value::Int(n as i64));
                        drop(row.pop());
                    }
                }
            });
            assert_eq!(row.len(), length);
            assert!(
                more <= 4 * turns + 4 * length,
                "{more} moved in {turns} turns of {length}"
            );
            assert!(row.capacity() + row.gone() <= 4 * length, "nor this way");
        }
    }
    // One that is made from its end to its beginning.
    let mut made = List::from(list(0, &[]));
    let row = List::get_mut(&mut made).expect("nobody else has it");
    let more = moved(&mut || (0..most).for_each(|n| row.insert(0, Value::Int(n))));
    assert!(more <= 6 * most as usize, "{more} moved for {most}");
    assert!((0..most).all(|n| matches!(row.pop(), Some(Value::Int(i)) if i == n)));
}

/// A list of one length that gets and loses items at both ends moves a few for each, whatever
/// comes by turns and however much room it has: neither end is without a free place for long.
#[test]
fn both_ends_of_a_list_have_free_places() {
    let length = if cfg!(miri) { OWN + 1 } else { 64 };
    let turns = if cfg!(miri) { 80 } else { 2_560 };
    let half = length / 2;
    // Four at a time, in every order: two that put one in and two that take one out.
    for cycle in (0..256_usize).step_by(if cfg!(miri) { 7 } else { 1 }) {
        let does = |n: usize| cycle >> (2 * (n % 4)) & 3;
        if (0..4).filter(|&n| does(n) < 2).count() != 2 {
            continue;
        }
        for more in [0, half / 2, half - 1, half, half + 1, half + 2, length] {
            let mut held = List::from(list(0, &vec![Value::Null; length]));
            let row = List::get_mut(&mut held).expect("nobody else has it");
            row.shrink_to(0);
            row.reserve_exact(more);
            assert_eq!((row.capacity(), row.gone()), (length + more, 0));
            let before = MOVED.with(Cell::get);
            for n in 0..turns {
                match does(n) {
                    0 => row.push(Value::Int(n as i64)),
                    1 => row.insert(0, Value::Int(n as i64)),
                    2 => drop(row.pop()),
                    _ => drop(row.remove(0)),
                }
            }
            let moved = MOVED.with(Cell::get) - before;
            assert!(
                moved <= 8 * turns + 8 * length,
                "{moved} moved in {turns} turns of {cycle:08b}, with room for {more} more"
            );
            assert_eq!(row.len(), length);
            assert!(row.capacity() + row.gone() <= 3 * length, "{cycle:08b}");
        }
    }
}

/// One that lost its first items becomes a map's block all the same. A map's row can't say
/// that places are free in front of its values, so there are none then.
#[test]
fn a_queues_block_becomes_a_maps_with_what_is_left() {
    let (word, ours) = text("ours");
    let taken = living();
    for (many, out) in [
        (OWN + 8, 8),
        (OWN + 8, 9),
        (2 * OWN, OWN + 3),
        (3 * OWN, 3 * OWN),
    ] {
        let mut made = list(0, &vec![word.clone(); many]);
        for _ in 0..out {
            assert_eq!(made.remove(0).repr(), word.repr());
        }
        let left = many - out;
        assert!(made.gone() > 0 && made.len() == left);
        let keys = (0..left).map(|n| Text::from(format!("k{n}"))).collect();
        let map = Map::from(Entries::came_with(&DataKeys::of(keys), made));
        assert_eq!((map.borrow().len(), map.borrow().row().gone()), (left, 0));
        assert_eq!(shown(map.borrow().row()), vec![word.repr(); left]);
        assert_eq!(Text::count(&ours), 2 + left);
        map.borrow_mut().insert("more".into(), Value::Null);
        assert_eq!(map.borrow().len(), left + 1);
        drop(map);
        assert_eq!((Text::count(&ours), living()), (2, taken));
    }
}

/// A block that values were put together in for a list is a map's as well as one that was
/// made for a map: with all that is in it, and no more is taken for it.
#[test]
fn a_block_becomes_another_kinds_with_all_that_is_in_it() {
    let (word, ours) = text("ours");
    let round = || {
        for (own, many) in [(0, 0), (1, 1), (4, 3), (2, 5), (OWN, OWN), (OWN + 1, 4)] {
            let made = list(own, &vec![word.clone(); many]);
            let at = List::address(&made.0);
            let own = made.capacity() > 0 && own <= OWN && many <= own;
            let keys = (0..many).map(|n| Text::from(format!("k{n}"))).collect();
            let map = Map::from(Entries::came_with(&DataKeys::of(keys), made));
            assert_eq!((Map::address(&map), Map::strong_count(&map)), (at, 1));
            assert_eq!((map.borrow().len(), Text::count(&ours)), (many, many + 2));
            assert!(in_the_block(&map) == own || many == 0);
            // It goes on like any other, and goes like one.
            map.borrow_mut().insert("more".into(), word.clone());
            let read = map.borrow().get("more").map(Value::repr);
            assert_eq!(read, Some(word.repr()), "{many} of {own}");
            drop(map);
            assert_eq!(Text::count(&ours), 2);
        }
        // More room than a map's row can say. It isn't made, and nothing is lost.
        let large = New::<AList>::with_room(70_000);
        let made = catch_unwind(AssertUnwindSafe(|| {
            large.becomes::<AMap>(Default::default());
        }));
        assert!(made.is_err());
        (alive(), living())
    };
    assert_eq!(round(), round());
}

/// Lists, maps and functions that hold each other in any way, against a model that is a
/// table of who holds whom: the same values in each, the same number of holders, and
/// exactly those blocks living that somebody holds. In half of the histories a thing can hold
/// itself, in any number of steps. Those keep a list of all they made, by which each is
/// emptied at the end, or it would stay.
///
/// Under Miri there are six histories of 24 steps, half of them with rings. The first eight steps of
/// each make a list, and each other thing is done four times.
#[test]
fn any_history_leaves_the_blocks_that_somebody_holds() {
    /// A list, a map or a function of the model: what it holds, by number, and how many
    /// hold it.
    struct Node {
        what: &'static str,
        keys: Vec<u64>,
        holds: Vec<Kept>,
        holders: usize,
    }
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Kept {
        Int(i64),
        Word,
        Node(usize),
    }
    #[derive(Default)]
    struct Model {
        nodes: Vec<Node>,
        words: usize,
        living: i64,
    }
    impl Model {
        fn make(&mut self, what: &'static str) -> usize {
            self.nodes.push(Node {
                what,
                keys: Vec::new(),
                holds: Vec::new(),
                holders: 0,
            });
            self.living += 1;
            self.nodes.len() - 1
        }
        fn hold(&mut self, part: Kept) {
            match part {
                Kept::Int(_) => {}
                Kept::Word => self.words += 1,
                Kept::Node(n) => self.nodes[n].holders += 1,
            }
        }
        fn let_go(&mut self, part: Kept) {
            let mut gone = vec![part];
            while let Some(part) = gone.pop() {
                match part {
                    Kept::Int(_) => {}
                    Kept::Word => self.words -= 1,
                    Kept::Node(n) => {
                        self.nodes[n].holders -= 1;
                        if self.nodes[n].holders == 0 {
                            self.living -= 1;
                            gone.append(&mut self.nodes[n].holds);
                        }
                    }
                }
            }
        }
    }
    let (word, ours) = text("ours");
    let before = alive();
    let mut rolls = Rolls(0x1234_5678_9abc_def1);
    let (histories, steps) = if cfg!(miri) { (6, 24) } else { (800, 150) };
    let mut done = 0;
    let (mut most, mut rings) = (0, 0);
    let root = Scope::root();
    let before = before + 1;
    let taken = living();
    for history in 0..histories {
        let may_ring = history % 2 == 1;
        let mut all: Vec<(Value, usize)> = Vec::new();
        let mut model = Model::default();
        // What the history has in its hands: a value, and what the model calls it.
        let mut hands: Vec<(Value, Kept)> = Vec::new();
        for step in 0..steps {
            let at = rolls.below(hands.len().max(1));
            let pick = |rolls: &mut Rolls, hands: &[(Value, Kept)]| match rolls.below(4) {
                0 => (Value::Int(step), Kept::Int(step)),
                1 => (word.clone(), Kept::Word),
                _ if hands.is_empty() => (Value::Int(step), Kept::Int(step)),
                _ => hands[rolls.below(hands.len())].clone(),
            };
            match what_next(&mut rolls, (13, 0, 2..13), (step, steps), &mut done) {
                0 | 1 => {
                    // One with room for some, of which not all may be used.
                    let own = [0, 1, 2, 5, OWN + 3][rolls.below(5)];
                    let n = model.make("list");
                    let mut made = New::<AList>::with_room(own);
                    for _ in 0..rolls.below(own.min(5) + 1) {
                        let (value, part) = pick(&mut rolls, &hands);
                        model.hold(part);
                        model.nodes[n].holds.push(part);
                        made.push(value);
                    }
                    model.hold(Kept::Node(n));
                    hands.push((Value::List(made.into()), Kept::Node(n)));
                    if may_ring {
                        model.hold(Kept::Node(n));
                        all.push((hands[hands.len() - 1].0.clone(), n));
                    }
                }
                2 => {
                    let n = model.make("map");
                    let made =
                        Entries::with_capacity([0, 1, 3, RECORD, RECORD + 1][rolls.below(5)]);
                    model.hold(Kept::Node(n));
                    hands.push((Value::record(made), Kept::Node(n)));
                    if may_ring {
                        model.hold(Kept::Node(n));
                        all.push((hands[hands.len() - 1].0.clone(), n));
                    }
                }
                12 => {
                    let n = model.make("function");
                    let mut holds = Vec::new();
                    for _ in 0..rolls.below(4) {
                        let (value, part) = pick(&mut rolls, &hands);
                        model.hold(part);
                        model.nodes[n].holds.push(part);
                        holds.push(value);
                    }
                    model.hold(Kept::Node(n));
                    hands.push((function(&root, &holds), Kept::Node(n)));
                }
                _ if hands.is_empty() => {}
                3 => {
                    let more = hands[at].clone();
                    model.hold(more.1);
                    hands.push(more);
                }
                4 => {
                    let (value, part) = hands.swap_remove(at);
                    drop(value);
                    model.let_go(part);
                }
                // Something is put into one: into itself too, or into what it holds.
                5..=8 => {
                    let (value, part) = pick(&mut rolls, &hands);
                    let (into, Kept::Node(n)) = &hands[at] else {
                        continue;
                    };
                    let n = *n;
                    // Without rings, nothing holds what is younger than it.
                    match part {
                        Kept::Node(younger) if younger >= n && !may_ring => continue,
                        Kept::Node(younger) if younger >= n => rings += 1,
                        _ => {}
                    }
                    match into {
                        Value::List(list) => {
                            model.hold(part);
                            model.nodes[n].holds.push(part);
                            list.borrow_mut().push(value);
                        }
                        Value::Map(map) => {
                            let key = rolls.below(40) as u64;
                            let name = Text::from(format!("k{key}"));
                            let old = map.borrow_mut().set(&name, value);
                            model.hold(part);
                            let keys = &mut model.nodes[n].keys;
                            let was = match keys.iter().position(|k| *k == key) {
                                Some(i) => {
                                    Some(std::mem::replace(&mut model.nodes[n].holds[i], part))
                                }
                                None => {
                                    keys.push(key);
                                    model.nodes[n].holds.push(part);
                                    None
                                }
                            };
                            assert_eq!(old.is_some(), was.is_some());
                            drop(old);
                            if let Some(was) = was {
                                model.let_go(was);
                            }
                        }
                        _ => {}
                    }
                }
                // Something is taken out, in the middle of a walk.
                9 => {
                    let (Value::List(list), Kept::Node(n)) = &hands[at] else {
                        continue;
                    };
                    let (list, n) = (List::clone(list), *n);
                    let walk = list.borrow().to_vec();
                    model.nodes[n].holders += 1;
                    for (i, value) in walk.iter().enumerate() {
                        if i % 2 == 0 && !list.borrow().is_empty() {
                            let gone = list.borrow_mut().remove(0);
                            let part = model.nodes[n].holds.remove(0);
                            assert_eq!(gone.type_name(), value_of(part, &model.nodes));
                            drop(gone);
                            model.let_go(part);
                        }
                        assert!(!value.type_name().is_empty());
                    }
                    drop(walk);
                    drop(list);
                    model.let_go(Kept::Node(n));
                }
                // A copy of one, with the same parts.
                10 => {
                    let (of, Kept::Node(n)) = &hands[at] else {
                        continue;
                    };
                    let made = match of {
                        Value::List(list) => Value::list(list.borrow().to_vec()),
                        Value::Map(map) => Value::record(map.borrow().copied()),
                        _ => continue,
                    };
                    let copy = model.make(model.nodes[*n].what);
                    model.nodes[copy].keys = model.nodes[*n].keys.clone();
                    for part in model.nodes[*n].holds.clone() {
                        model.hold(part);
                        model.nodes[copy].holds.push(part);
                    }
                    model.hold(Kept::Node(copy));
                    hands.push((made, Kept::Node(copy)));
                    if may_ring {
                        model.hold(Kept::Node(copy));
                        all.push((hands[hands.len() - 1].0.clone(), copy));
                    }
                }
                // One is emptied, as a search does it with what holds itself.
                _ => {
                    let (of, Kept::Node(n)) = &hands[at] else {
                        continue;
                    };
                    match of {
                        Value::List(list) => {
                            let gone = list.borrow_mut().let_go();
                            drop(gone);
                        }
                        Value::Map(map) => {
                            let gone = map.borrow_mut().let_go();
                            drop(gone);
                        }
                        _ => {}
                    }
                    if model.nodes[*n].what != "function" {
                        model.nodes[*n].keys.clear();
                        for part in std::mem::take(&mut model.nodes[*n].holds) {
                            model.let_go(part);
                        }
                    }
                }
            }
            assert_eq!(alive() - before, model.living, "step {step}: living blocks");
            assert_eq!(Text::count(&ours), 2 + model.words, "step {step}: texts");
            for (value, part) in &hands {
                same(value, *part, &model.nodes);
            }
            most = most.max(model.living);
        }
        for (value, part) in hands.drain(..) {
            drop(value);
            model.let_go(part);
        }
        for (value, n) in all.drain(..) {
            match &value {
                Value::List(list) => drop(list.borrow_mut().let_go()),
                Value::Map(map) => drop(map.borrow_mut().let_go()),
                _ => {}
            }
            for part in std::mem::take(&mut model.nodes[n].holds) {
                model.let_go(part);
            }
            drop(value);
            model.let_go(Kept::Node(n));
        }
        assert_eq!(
            (alive() - before, model.living),
            (0, 0),
            "all of it is gone"
        );
        assert_eq!(Text::count(&ours), 2);
    }
    assert!(
        most > 5 && rings > 0,
        "{most} living at once, {rings} rings"
    );
    // What scopes had is kept for the next ones, up to a number, and so are the shapes.
    let left = living() - taken;
    assert!(left < 1000, "{left} blocks of memory that nobody has");

    fn value_of(part: Kept, nodes: &[Node]) -> &'static str {
        match part {
            Kept::Int(_) => "int",
            Kept::Word => "string",
            Kept::Node(n) => nodes[n].what,
        }
    }

    fn same(value: &Value, part: Kept, nodes: &[Node]) {
        assert_eq!(value.type_name(), value_of(part, nodes));
        let Kept::Node(n) = part else {
            return;
        };
        let node = &nodes[n];
        match value {
            Value::List(list) => {
                assert_eq!(List::strong_count(list), node.holders);
                let items = list.borrow();
                assert_eq!(items.len(), node.holds.len());
                for (value, part) in items.iter().zip(&node.holds) {
                    assert_eq!(value.type_name(), value_of(*part, nodes));
                }
            }
            Value::Map(map) => {
                assert_eq!(Map::strong_count(map), node.holders);
                let map = map.borrow();
                assert_eq!(map.len(), node.keys.len());
                for (((key, value), want), part) in map.iter().zip(&node.keys).zip(&node.holds) {
                    assert_eq!(**key, *format!("k{want}"));
                    assert_eq!(value.type_name(), value_of(*part, nodes));
                }
            }
            Value::Func(function) => assert_eq!(Rc::strong_count(function), node.holders),
            _ => {}
        }
    }
}

/// Nobody looks for a key in a map that somebody changes just now.
#[test]
fn a_map_that_is_being_changed_is_not_looked_into() {
    let Value::Map(map) = Value::map(Default::default()) else {
        panic!("no map");
    };
    map.borrow_mut().insert("customer".into(), Value::Int(7));
    let found = || map.lies_under("customer", false);
    let at_once = || map.lies_at_once_under("customer", false);
    let at = found().expect("nobody changes it");
    assert!(!at.is_null());
    assert_eq!(at_once(), Ok(at));
    let changes = map.borrow_mut();
    assert_eq!((found(), at_once()), (None, Err(0)));
    drop(changes);
    assert_eq!((found(), at_once()), (Some(at), Ok(at)));
}
