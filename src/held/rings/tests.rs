// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Whoever can be asked for stays as it is, and after a look at everything nobody else is there.
//! Both are held to a model that knows who names whom ([`World`]).

use super::*;
use crate::held::tests::function;
use crate::interp::env::Scope;
use crate::interp::{set_field, set_index};
use crate::syntax::span::Span;
use crate::value::Text;

thread_local! {
    /// Other lengths than a program's ([`lengths`]).
    pub(super) static LENGTHS: std::cell::Cell<Option<(usize, usize)>> =
        const { std::cell::Cell::new(None) };
}

/// Which things there are, who names whom, and which of them the variables have.
struct World {
    /// Whether it's a map, and what it names in its three places.
    things: Vec<(bool, [Option<usize>; 3])>,
    named: Vec<Option<usize>>,
    variables: Vec<Value>,
    seed: u64,
}

const PLACES: [&str; 3] = ["a", "b", "c"];

impl World {
    fn new(seed: u64) -> World {
        World {
            things: Vec::new(),
            named: vec![None; 6],
            variables: (0..6).map(|_| Value::Null).collect(),
            seed: seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1,
        }
    }

    fn pick(&mut self, n: usize) -> usize {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        (self.seed >> 11) as usize % n
    }

    /// A new thing that names what some variables have, or nothing.
    fn makes(&mut self, to: usize) {
        let (is_map, number) = (self.pick(2) == 0, Value::Int(self.things.len() as i64));
        let mut kids = [None; 3];
        let mut values = Vec::new();
        for kid in &mut kids {
            let from = match self.pick(3) {
                0 => Some(self.pick(6)),
                _ => None,
            };
            *kid = from.and_then(|v| self.named[v]);
            values.push(from.map_or(Value::Null, |v| self.variables[v].clone()));
        }
        let thing = if is_map {
            let fields = std::iter::once("n").chain(PLACES).map(String::from);
            Value::map(fields.zip(std::iter::once(number).chain(values)).collect())
        } else {
            Value::list(std::iter::once(number).chain(values).collect())
        };
        self.things.push((is_map, kids));
        self.named[to] = Some(self.things.len() - 1);
        self.variables[to] = thing;
    }

    /// `of.place = what`, as a script does it.
    fn stores(&mut self, of: usize, place: usize, what: Option<usize>) {
        let Some(thing) = self.named[of] else {
            return;
        };
        let value = what.map_or(Value::Null, |v| self.variables[v].clone());
        let (to, at) = (&self.variables[of], Span::default());
        let done = match (self.things[thing].0, place) {
            // By its name, and by a text.
            (true, 0) => set_field(to, &Text::from("a"), value, &std::cell::Cell::new(0), at),
            (true, _) => set_index(to, &Value::str(PLACES[place]), value, at, at, at),
            (false, _) => set_index(to, &Value::Int(place as i64 + 1), value, at, at, at),
        };
        assert!(done.is_ok());
        self.things[thing].1[place] = what.and_then(|v| self.named[v]);
    }

    fn reads(&mut self, to: usize, from: usize, place: usize) {
        let Some(thing) = self.named[from] else {
            return;
        };
        let value = held_at(&self.variables[from], place);
        self.named[to] = self.things[thing].1[place];
        self.variables[to] = value;
    }

    /// One thing that a script does.
    fn goes_on(&mut self) {
        let (a, b, place) = (self.pick(6), self.pick(6), self.pick(3));
        match self.pick(16) {
            0..=3 => self.makes(a),
            4..=9 => self.stores(a, place, Some(b)),
            10 => self.stores(a, place, None),
            11..=12 => self.reads(a, b, place),
            13 => {
                self.named[a] = self.named[b];
                self.variables[a] = self.variables[b].clone();
            }
            _ => {
                self.named[a] = None;
                self.variables[a] = Value::Null;
            }
        }
    }

    /// How many things can be asked for. Each of them is what it should be.
    fn all_that_lives(&self) -> i64 {
        let mut seen = vec![false; self.things.len()];
        let mut todo: Vec<(usize, Value)> = Vec::new();
        for (named, value) in self.named.iter().zip(&self.variables) {
            assert_eq!(named.is_some(), !matches!(value, Value::Null));
            todo.extend(named.map(|n| (n, value.clone())));
        }
        let mut lives = 0;
        while let Some((n, value)) = todo.pop() {
            if std::mem::replace(&mut seen[n], true) {
                continue;
            }
            lives += 1;
            assert!(matches!(number_of(&value), Value::Int(it) if it == n as i64));
            keeps_its_word(&value);
            for (place, kid) in self.things[n].1.iter().enumerate() {
                let held = held_at(&value, place);
                assert_eq!(kid.is_some(), !matches!(held, Value::Null), "{n}.{place}");
                todo.extend(kid.map(|kid| (kid, held)));
            }
        }
        lives
    }
}

/// Whether the block says this of itself: one of [`LEADS`], that something leads to it, or
/// anything at all.
fn is(thing: &Value, what: u16) -> bool {
    let state = Block::of(thing).expect("a list or a map").state();
    match what {
        INSIDE | SAYS => state & what != 0,
        word => state & LEADS == word,
    }
}

/// Whoever says that it leads nowhere has nothing in it that doesn't, unless it's written down, and
/// all of those know that something leads to them.
fn keeps_its_word(thing: &Value) {
    let block = Block::of(thing).expect("a list or a map");
    let state = block.state();
    if is_written(state) {
        assert_eq!(state & INSIDE, 0);
        return;
    }
    // SAFETY: nobody changes it just now.
    let mut held = unsafe { block.values() }.iter().filter_map(Block::of);
    if state & LEADS == LEAF {
        assert!(held.next().is_none());
    } else if state & LEADS == CLOSED {
        for held in held {
            let its = held.state();
            assert!(is_written(its) || its & INSIDE != 0 && leads_nowhere(its));
        }
    }
}

fn number_of(thing: &Value) -> Value {
    match thing {
        Value::Map(map) => map.borrow().get("n").cloned().expect("its number"),
        Value::List(list) => list.borrow()[0].clone(),
        _ => panic!("no thing"),
    }
}

fn held_at(thing: &Value, place: usize) -> Value {
    match thing {
        Value::Map(map) => map.borrow().get(PLACES[place]).cloned().expect("a place"),
        Value::List(list) => list.borrow()[place + 1].clone(),
        _ => panic!("no thing"),
    }
}

fn asked(name: &str, or: u64) -> u64 {
    let said = std::env::var(name).ok();
    said.and_then(|n| n.parse().ok()).unwrap_or(or)
}

/// Random things that name one another. Looks come after so few that are written down that every
/// way of the list is taken: the young that are looked at once and twice, those that go on
/// without a look, the old ones, and the dead ones between them.
#[test]
fn what_nobody_can_ask_for_goes_and_nothing_else_does() {
    let worlds = asked("CIG_RINGS_WORLDS", if cfg!(miri) { 6 } else { 400 });
    let first = asked("CIG_RINGS_SEED", 1);
    let (steps, each) = if cfg!(miri) { (60, 20) } else { (600, 97) };
    let before = crate::drops::alive();
    let (mut let_go, mut lived) = (0, 0);
    for seed in first..first + worlds {
        let (young, all) = [(4, 9), (3, 1000), (7, 30), (1000, 1000)][seed as usize % 4];
        LENGTHS.set(Some((young, all)));
        let mut world = World::new(seed);
        for step in 1..=steps {
            world.goes_on();
            if step % each == 0 {
                let there = crate::drops::alive() - before;
                look_at_all();
                let lives = world.all_that_lives();
                let left = crate::drops::alive() - before;
                assert_eq!(left, lives, "seed {seed}, step {step}");
                (let_go, lived) = (let_go + there - left, lived + lives);
            }
        }
        world.all_that_lives();
        drop(world);
        look_at_all();
        assert_eq!(crate::drops::alive() - before, 0, "seed {seed}");
    }
    LENGTHS.set(None);
    assert!(
        let_go as u64 > worlds && lived as u64 > worlds,
        "{let_go} {lived}"
    );
}

/// Somebody reads one of a ring while a look comes by: it stays, with all that it leads to.
#[test]
fn whoever_is_open_stays() {
    let before = crate::drops::alive();
    let one = |n: i64| {
        let fields = [("n", Value::Int(n)), ("a", Value::Null)];
        Value::map(
            fields
                .map(|(k, v)| (k.to_string(), v))
                .into_iter()
                .collect(),
        )
    };
    let (first, second) = (one(1), one(2));
    let names = |from: &Value, to: &Value| {
        let (cell, at) = (std::cell::Cell::new(0), Span::default());
        set_field(from, &Text::from("a"), to.clone(), &cell, at).is_ok()
    };
    assert!(names(&first, &second) && names(&second, &first));
    drop(second);
    // (Nobody can open one without a holder. This one isn't counted.)
    let Value::Map(map) = &first else {
        panic!("a map")
    };
    let map = std::mem::ManuallyDrop::new(crate::value::Map::clone(map));
    drop(first);
    let open = map.borrow();
    let count = Block::map(map.at).head();
    count.count().set(count.count().get() - 1);
    look_at_all();
    assert_eq!(crate::drops::alive() - before, 2);
    count.count().set(count.count().get() + 1);
    drop(open);
    drop(std::mem::ManuallyDrop::into_inner(map));
    look_at_all();
    assert_eq!(crate::drops::alive() - before, 0);
}

/// Two maps that name each other, by a text of so many bytes each, and nobody has either.
fn two_of(bytes: usize) -> Value {
    let one = |other: Value| {
        let text = Value::Str(Text::from("x".repeat(bytes).as_str()));
        let fields = [("text", text), ("other", other)].map(|(k, v)| (k.to_string(), v));
        Value::map(fields.into_iter().collect())
    };
    let first = one(Value::Null);
    let second = one(first.clone());
    let (cell, at) = (std::cell::Cell::new(0), Span::default());
    assert!(set_field(&first, &Text::from("other"), second, &cell, at).is_ok());
    first
}

/// What has a look come sooner is how much memory one has with all that only it has. Whoever leads
/// right back is weighed once.
#[test]
fn whoever_leads_right_back_is_weighed_once() {
    let before = crate::drops::alive();
    let first = two_of(10_000);
    let weight = Block::of(&first).map_or(0, |block| block.weighs_about());
    assert!((20_000..21_000).contains(&weight), "{weight}");
    drop(first);
    look_at_all();
    assert_eq!(crate::drops::alive() - before, 0);
}

/// The clock looks when it has gone quiet. As long as others are written down, those have looks come.
#[test]
fn the_clock_waits_while_others_are_written_down() {
    look_at_all();
    let before = crate::drops::alive();
    let now = 1000 * A_WHILE;
    for _ in 0..3 {
        drop(two_of(1));
        assert_eq!(by_the_clock(now, now), (now + A_WHILE, false));
    }
    assert_eq!(crate::drops::alive() - before, 6, "nobody has looked");
    assert_eq!(by_the_clock(now, now), (2 * now, true));
    assert_eq!(crate::drops::alive() - before, 0);
}

/// Two maps that name each other, and nobody has either or said so yet.
fn two_by_hand() -> [Value; 2] {
    let one = |other: Value| {
        let fields = [("n", Value::Int(1)), ("other", other)].map(|(k, v)| (k.to_string(), v));
        Value::map(fields.into_iter().collect())
    };
    let first = one(Value::Null);
    let second = one(first.clone());
    let Value::Map(map) = &first else {
        panic!("a map")
    };
    map.borrow_mut().insert(Text::from("other"), second.clone());
    [first, second]
}

/// Machine code says when a value lies in two places with one holder for both. A look could let go of
/// one of them, and of the holder with it. So one that's due waits, for the next store or the clock.
#[test]
fn a_look_waits_while_something_is_on_its_way() {
    look_at_all();
    has_lengths(Some((8, 16)));
    let before = crate::drops::alive();
    let tells = |on_the_way: bool| {
        let [first, second] = two_by_hand();
        stored_by_code(&first, &second, false, on_the_way);
    };
    let now = 1000 * A_WHILE;
    for by_the_next in [true, false] {
        for n in 1..=40 {
            tells(true);
            assert_eq!(crate::drops::alive() - before, 2 * n, "nobody has looked");
        }
        match by_the_next {
            true => tells(false),
            false => drop(by_the_clock(now, now)),
        }
        let left = crate::drops::alive() - before;
        assert!(left <= 2, "{left} are left");
        look_at_all();
        assert_eq!(crate::drops::alive() - before, 0);
    }
    has_lengths(None);
}

/// A tree that is made in one go and stays is looked at when it has 64 MB, and 192. What the script
/// has while it makes it is the whole tree, and that isn't what came since the last look.
#[test]
#[cfg_attr(miri, ignore = "far too much for it")]
fn a_large_tree_is_looked_at_a_few_times() {
    const NODES: i64 = 400_000;
    look_at_all();
    let (before, looks) = (crate::drops::alive(), LOOKS_AT_ALL.get());
    let node = |n: i64, up: &Value| {
        let children = Value::list(vec![]);
        let fields = [
            ("n", Value::Int(n)),
            ("up", up.clone()),
            ("to", children.clone()),
        ];
        let fields = fields.map(|(k, v)| (k.to_string(), v));
        (Value::map(fields.into_iter().collect()), children)
    };
    let mut all = vec![node(0, &Value::Null)];
    for n in 1..NODES {
        let (up, to) = all[(n as usize - 1) / 4].clone();
        let (child, its) = node(n, &up);
        stored(&to, &child, || None);
        let Value::List(list) = &to else {
            panic!("a list")
        };
        list.borrow_mut().push(child.clone());
        all.push((child, its));
    }
    let looks = LOOKS_AT_ALL.get() - looks;
    drop(all);
    assert_eq!(looks, 1, "{NODES} nodes");
    look_at_all();
    assert_eq!(crate::drops::alive() - before, 0);
}

/// A list or a map that dies as any other does, while the list of those that are written down still
/// has it: what was in it goes at once, and its memory when the list comes by.
#[test]
fn one_that_dies_on_the_list_leaves_a_shell_and_no_more() {
    LENGTHS.set(Some((100_000, 100_000)));
    let before = crate::drops::alive();
    let holder = Value::list(vec![]);
    let mut kept = Vec::new();
    for n in 0..400 {
        // It's held twice, and gets something with more in it than anybody goes through then.
        let one = Value::list(vec![]);
        kept.push(one.clone());
        let given = Value::list(
            (0..70)
                .map(|_| holder.clone())
                .chain([Value::Int(n)])
                .collect(),
        );
        let (Value::List(list), at) = (&one, Span::default()) else {
            panic!("a list")
        };
        list.borrow_mut().push(Value::Null);
        assert!(set_index(&one, &Value::Int(0), given, at, at, at).is_ok());
    }
    let written = || with_rings(0, |rings| rings.there());
    let shells = || with_rings(0, |rings| rings.shells);
    assert_eq!((written(), shells()), (400, 0));
    // The last ones are struck out, and whoever goes in the order in which they were written down.
    // The others leave a shell.
    (0..10).for_each(|_| drop(kept.pop()));
    assert_eq!((written(), shells()), (390, 0));
    kept.drain(..100);
    assert_eq!((written(), shells()), (290, 0));
    kept.drain(100..150);
    assert_eq!((written(), shells()), (290, 50));
    assert_eq!(crate::drops::alive() - before, 1 + 2 * 240);
    look_at_all();
    assert_eq!((written(), shells()), (240, 0));
    drop((kept, holder));
    look_at_all();
    assert_eq!((written(), crate::drops::alive() - before), (0, 0));
    LENGTHS.set(None);
}

/// Things with much in them that hold themselves are looked for after a few of them, whatever it is
/// that they have, and wherever the link lies that closes the ring. So those that nobody can ask for
/// have some [`MUCH`] at the most, or [`YOUNG`] of them twice.
#[test]
#[cfg_attr(
    miri,
    ignore = "it takes much memory, and nothing in it is new to Miri"
)]
fn a_look_comes_sooner_where_much_hangs_from_each() {
    let map = |fields: Vec<(&str, Value)>| {
        let fields = fields.into_iter().map(|(name, v)| (name.to_string(), v));
        Value::map(fields.collect())
    };
    let puts = |to: &Value, name: &str, v: &Value| {
        let (cell, at) = (std::cell::Cell::new(0), Span::default());
        assert!(set_field(to, &Text::from(name), v.clone(), &cell, at).is_ok());
    };
    let row = |n: i64| {
        let fields = ["a", "b", "c", "d", "e", "f", "g"].map(|name| (name, Value::Int(n)));
        map(fields.into())
    };
    let numbers = |many: i64| Value::list((0..many).map(Value::Int).collect());
    // One link at the top, and a table of rows that lead nowhere.
    let a_table = |_| {
        let rows = Value::list((0..1000).map(row).collect());
        let document = map(vec![("rows", rows), ("top", Value::Null)]);
        puts(&document, "top", &document);
    };
    // Each row names the table that it's in, and there are more of them than a look at the young goes
    // through.
    let its_rows = |_| {
        let rows = Value::list(vec![]);
        for n in 0..5000 {
            let row = map(vec![("n", Value::Int(n)), ("of", rows.clone())]);
            stored(&rows, &row, || None);
            let Value::List(list) = &rows else {
                panic!("a list")
            };
            list.borrow_mut().push(row);
        }
    };
    // A map with more keys than a row has.
    let by_name = |_| {
        let all = map(vec![]);
        let (cell, at) = (std::cell::Cell::new(0), Span::default());
        for n in 0..100 {
            let node = map(vec![("n", Value::Int(n)), ("of", all.clone())]);
            let name = Text::from(format!("node {n}").as_str());
            assert!(set_field(&all, &name, node, &cell, at).is_ok());
        }
    };
    let a_text = |n: i64| {
        let text = Value::Str(Text::from("x".repeat(1_000_000 + n as usize).as_str()));
        let file = map(vec![("text", text), ("top", Value::Null)]);
        puts(&file, "top", &file);
    };
    // Written down before there is much in it, as the newest one always is.
    let filled_later = |n: i64| {
        let files = Value::list(vec![]);
        let project = map(vec![("files", files.clone()), ("top", Value::Null)]);
        puts(&project, "top", &project);
        let Value::List(list) = &files else {
            panic!("a list")
        };
        for k in 0..10 {
            let text = "x".repeat(1_000_000 + (10 * n + k) as usize);
            list.borrow_mut()
                .push(Value::Str(Text::from(text.as_str())));
        }
    };
    let two_with_lists = |_| {
        let one = map(vec![("much", numbers(100)), ("other", Value::Null)]);
        let other = map(vec![("much", numbers(100)), ("other", one.clone())]);
        puts(&one, "other", &other);
    };
    let two = |_| {
        let one = map(vec![("other", Value::Null)]);
        let other = map(vec![("other", one.clone())]);
        puts(&one, "other", &other);
    };
    // They outlive every look at the young, and then all go.
    let many_twos = |_| {
        let kept: Vec<Value> = (0..150_000)
            .map(|_| {
                let one = map(vec![("other", Value::Null)]);
                let other = map(vec![("other", one.clone())]);
                puts(&one, "other", &other);
                one
            })
            .collect();
        drop(kept);
    };
    // What is made, how often, of how many lists and maps it is, and how much memory it takes.
    type Makes<'m> = &'m dyn Fn(i64);
    let kinds: [(&str, Makes, i64, usize, usize); 8] = [
        ("a table", &a_table, 1000, 1002, 150_000),
        ("its rows", &its_rows, 300, 5001, 400_000),
        ("by name", &by_name, 10_000, 101, 10_000),
        ("a text", &a_text, 300, 1, 1_000_000),
        ("filled later", &filled_later, 40, 2, 10_000_000),
        ("two with lists", &two_with_lists, 40_000, 4, 3_200),
        ("two", &two, 40_000, 2, 100),
        ("many twos", &many_twos, 8, 300_000, 24_000_000),
    ];
    for (name, makes, times, each, bytes) in kinds {
        let before = crate::drops::alive();
        let mut most = 0;
        for n in 0..times {
            makes(n);
            most = most.max(crate::drops::alive() - before);
        }
        let most = most as usize / each;
        // (They take turns: the last ones are looked at when the next come, and once more.)
        let may_be = (3 * MUCH / bytes).min(3 * YOUNG);
        assert!(
            most <= may_be,
            "{name}: {most} at once, where {may_be} may be"
        );
        look_at_all();
        assert_eq!(crate::drops::alive() - before, 0, "{name}");
    }
}

/// A document goes as it was made: what is in a list first, and then the list. So each of them is
/// struck out, but for a few that lie further away. Where one begins is known from the one before.
#[test]
fn a_document_is_struck_out_as_it_goes() {
    // (Miri has one way of looking at borrows by which more than that takes hours.)
    const DEEP: u32 = if cfg!(miri) { 2 } else { 4 };
    LENGTHS.set(Some((100_000, 100_000)));
    let before = crate::drops::alive();
    // A list is written down when it gets its first item that has others in it.
    fn made(deep: u32) -> Value {
        let mut items = Vec::new();
        let list = Value::list(vec![]);
        for n in 0..if deep == 0 { 0 } else { 6 } {
            items.push(made(deep - 1));
            if n == 0 {
                is_written_down(Block::of(&list).unwrap());
            }
        }
        if let Value::List(list) = &list {
            list.borrow_mut().extend(items);
        }
        list
    }
    let kept: Vec<Value> = (0..20).map(|_| made(1)).collect();
    let says = || with_rings((0, 0), |rings| (rings.there(), rings.shells));
    drop(made(DEEP));
    for _ in 0..3 {
        let before = says();
        let document = made(DEEP);
        let written: usize = (0..DEEP).map(|deep| 6usize.pow(deep)).sum();
        assert_eq!(says(), (before.0 + written, before.1));
        drop(document);
        assert!(says().1 <= before.1 + 6, "{:?} from {before:?}", says());
    }
    look_at_all();
    assert_eq!(says(), (20, 0));
    drop(kept);
    look_at_all();
    assert_eq!((says(), crate::drops::alive() - before), ((0, 0), 0));
    LENGTHS.set(None);
}

/// A table is written down when it gets a row that leads back to it, and not for a row that has
/// lists of its own. One that has lists in those isn't walked to its end. Beside a short table it's
/// written down itself.
#[test]
fn a_table_is_written_down_for_what_leads_back_to_it() {
    let before = crate::drops::alive();
    let table = Value::list(vec![]);
    let somebody = table.clone();
    let (Value::List(list), at) = (&table, Span::default()) else {
        panic!("a list")
    };
    let gets_a_row = |n: i64, more: &[Value]| {
        list.borrow_mut().push(Value::Null);
        let mut row = vec![Value::Int(n), Value::str("a row")];
        row.extend_from_slice(more);
        assert!(set_index(&table, &Value::Int(n), Value::list(row), at, at, at).is_ok());
    };
    let written = || with_rings(9, |rings| rings.there());
    let short = |n: i64| Value::list(vec![Value::Int(n)]);
    (0..5).for_each(|n| gets_a_row(n, &[short(n), Value::list(vec![])]));
    assert_eq!(written(), 0);
    gets_a_row(5, &[Value::list(vec![short(1), short(2)])]);
    assert_eq!((written(), is(&table, WRITTEN)), (1, false));
    gets_a_row(6, &[Value::list(vec![table.clone()])]);
    assert_eq!((written(), is(&table, WRITTEN)), (2, true));
    drop((table, somebody));
    assert!(look_at_all() >= 3);
    assert_eq!(crate::drops::alive() - before, 0);
}

/// What was walked says so, and isn't walked again: put into a second table it's told by its state.
/// If something is put into one that others lead to, that one is asked for all the same.
#[test]
fn whoever_was_walked_says_where_it_leads() {
    let (at, before) = (Span::default(), crate::drops::alive());
    let puts = |to: &Value, n: i64, given: &Value| {
        assert!(set_index(to, &Value::Int(n), given.clone(), at, at, at).is_ok());
    };
    let list = |n: usize| Value::list(vec![Value::Null; n]);
    // (Each has another holder, so nobody is only his variable's.)
    let (first, second, deep, row) = (list(2), list(2), list(2), list(2));
    let others = [first.clone(), second.clone(), deep.clone(), row.clone()];
    puts(&row, 0, &deep);
    puts(&first, 0, &row);
    assert!(is(&row, CLOSED) && is(&deep, INSIDE) && !is(&row, INSIDE));
    puts(&second, 0, &row);
    // Nothing is written down yet. A list that `deep` gets is inside of them all.
    let more = list(1);
    puts(&deep, 0, &more);
    assert!(is(&more, INSIDE) && is(&deep, CLOSED) && is(&row, CLOSED));
    assert_eq!(with_rings(1, |rings| rings.there()), 0);
    // Nothing closed leads to `row`. So it needn't say where it leads when it gets another.
    puts(&row, 1, &list(1));
    assert!(!is(&row, CLOSED) && !is(&row, LEAF) && !is(&row, WRITTEN));
    puts(&second, 1, &row);
    assert!(is(&row, CLOSED));
    // And with `row` in it that ring is found, though `row` says that it leads nowhere.
    puts(&more, 0, &row);
    assert!(is(&more, WRITTEN));
    assert_eq!(with_rings(0, |rings| rings.there()), 1);
    drop((others, first, second, deep, row, more));
    look_at_all();
    assert_eq!(crate::drops::alive() - before, 0);
}

/// Whoever changes a list or a map as its only holder doesn't say so. What it said of where it leads is
/// so no more, but one that's on the list stays there, and says so: its memory goes by that.
#[test]
fn whoever_has_something_alone_changes_it_and_it_stays_on_the_list() {
    let before = crate::drops::alive();
    for is_map in [false, true] {
        for (says, then) in [
            (LEAF, 0),
            (CLOSED, 0),
            (CLOSED | INSIDE, 0),
            (WRITTEN, WRITTEN),
        ] {
            let mut thing = match is_map {
                true => Value::record(crate::shape::Entries::new()),
                false => Value::list(vec![Value::Int(1)]),
            };
            let block = Block::of(&thing).unwrap();
            match says {
                WRITTEN => is_written_down(block),
                says => block.has_state(block.state() | says),
            }
            let is_alone = match &mut thing {
                Value::List(list) => crate::held::Held::get_mut(list).is_some(),
                Value::Map(map) => crate::held::Held::get_mut(map).is_some(),
                _ => false,
            };
            assert!(is_alone);
            assert_eq!(block.state() & SAYS, then, "{says:#x}, a map: {is_map}");
        }
    }
    look_at_all();
    assert_eq!(crate::drops::alive() - before, 0);
}

/// Objects of one shape mostly lead as far as each other. So the next few behind one that was too
/// large aren't walked. Then one is, and if it leads nowhere so are all that come after it.
#[test]
fn a_shape_is_walked_again_after_a_few() {
    let (at, before) = (Span::default(), crate::drops::alive());
    let short = || is_made(Value::list(vec![Value::Int(1)]), LEAF);
    let object = |names: [&str; 2], is_large: bool| {
        let made = Value::record(crate::shape::Entries::new());
        if let Value::Map(map) = &made {
            for name in names {
                let more = Value::list(vec![Value::list(vec![short()])]);
                let value = if is_large { more } else { short() };
                map.borrow_mut().add_field(name, value);
            }
        }
        made
    };
    // Whether a table is written down that gets this one, and whether that one was walked.
    let comes = |object: &Value| {
        // (And not since that was so often.)
        ASKED.set(0);
        let table = Value::list(vec![Value::Null; 20]);
        let somebody = table.clone();
        assert!(set_index(&table, &Value::Int(3), object.clone(), at, at, at).is_ok());
        drop(somebody);
        (is(&table, WRITTEN), is(object, CLOSED))
    };
    let (first, second) = (["a", "b"], ["b", "a"]);
    for _ in 0..3 {
        assert_eq!(comes(&object(second, false)), (false, true));
        assert_eq!(comes(&object(first, true)), (true, false));
        for _ in 0..UNWALKED {
            assert_eq!(comes(&object(first, false)), (true, false));
            // (Whoever says it needn't be walked.)
            assert_eq!(comes(&short()), (false, false));
        }
        for _ in 0..20 {
            assert_eq!(comes(&object(first, false)), (false, true));
        }
    }
    look_at_all();
    assert_eq!(crate::drops::alive() - before, 0);
}

/// A literal says at birth that it leads nowhere, if nothing in it does. An object with an empty
/// list doesn't: that will get more.
#[test]
fn what_is_made_says_where_it_leads() {
    let filled = |made: Value, with: &Value| {
        if may_hold(with) {
            gets_a_holder(&made, with);
        }
        match &made {
            Value::List(list) => list.borrow_mut().push(with.clone()),
            Value::Map(map) => drop(map.borrow_mut().add_field("it", with.clone())),
            _ => panic!("neither"),
        }
        made
    };
    let list = || is_made(Value::list(vec![]), LEAF);
    let map = || is_made(Value::record(crate::shape::Entries::new()), LEAF);
    let (numbers, empty) = (filled(list(), &Value::Int(1)), list());
    assert!(is(&numbers, LEAF) && is(&empty, LEAF));
    for made in [map(), list()] {
        let made = filled(filled(made, &numbers), &Value::Int(1));
        assert!(is(&made, CLOSED) && !is(&made, LEAF) && is(&numbers, INSIDE));
        let more = filled(map(), &made);
        assert!(is(&more, CLOSED) && is(&made, INSIDE));
        // One that nobody knows, and a function that has the scope it was made in.
        for other in [
            Value::list(vec![Value::list(vec![])]),
            function(&Scope::root(), &[]),
        ] {
            let more = filled(filled(list(), &made), &other);
            assert!(!is(&more, SAYS));
            assert!(!is(&filled(more, &numbers), SAYS));
        }
    }
    assert!(!is(&filled(map(), &empty), SAYS) && !is(&empty, INSIDE));
    assert!(is(&filled(list(), &empty), CLOSED) && is(&empty, INSIDE));
    // One that is made in one go goes by what its parts say, and they hear of it.
    let (one, empty, open) = (filled(list(), &Value::Int(1)), list(), Value::list(vec![]));
    let function = function(&Scope::root(), &[]);
    for (parts, says, in_a_map) in [
        (vec![], LEAF, LEAF),
        (vec![&one, &one], CLOSED, CLOSED),
        (vec![&one, &empty], CLOSED, 0),
        (vec![&one, &open], 0, 0),
        (vec![&open, &one], 0, 0),
        (vec![&function], 0, 0),
    ] {
        for (is_map, says) in [(false, says), (true, in_a_map)] {
            let of = |says, part: &&Value| with_part(says, part, is_map);
            assert_eq!(parts.iter().fold(LEAF, of), says, "{} parts", parts.len());
        }
    }
    assert!(is(&one, INSIDE) && is(&empty, INSIDE) && !is(&open, INSIDE));
}

/// Something that others lead to is asked about at each store, and walked for. One that gets
/// something again and again is written down for that.
#[test]
fn whoever_is_asked_often_is_written_down() {
    let at = Span::default();
    let (inner, outer) = (
        Value::list(vec![Value::Null]),
        Value::list(vec![Value::Null]),
    );
    let _others = [inner.clone(), outer.clone()];
    let puts = |to: &Value, given: Value| {
        assert!(set_index(to, &Value::Int(0), given, at, at, at).is_ok());
    };
    // `middle` leads to `inner` and says so, and it's in `outer`.
    puts(&outer, Value::list(vec![inner.clone()]));
    let is = |what: u16| super::tests::is(&inner, what);
    assert!(is(LEAF) && is(INSIDE) && !is(WRITTEN));
    let mut asked = 0;
    while !is(WRITTEN) {
        puts(&inner, Value::list(vec![Value::Int(asked)]));
        asked += 1;
        assert!(asked < 100);
    }
}
