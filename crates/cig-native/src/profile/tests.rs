// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! The profile's tests: the layout held byte for byte to a table
//! written by hand, the one encoding, each thing the reader refuses
//! and each thing the writer refuses, with its offset, the merge and
//! its three properties, and bytes that are not a profile (every prefix, every other
//! value of every byte, counts past the end, bytes made and changed at
//! random).

use super::*;

// ----- bytes written by hand ------------------------------------------------
//
// The layout a second time, with no line of the writer in it: the
// refusals below are bytes the writer cannot make.

const QUANTUM: u32 = 0x1112_1314;
const WINDOW: u64 = 0x2122_2324_2526_2728;
const WARM: u32 = 0x3132_3334;

fn module() -> [u8; 32] {
    core::array::from_fn(|i| 0x80 + i as u8)
}

/// A header, 64 bytes, that says `functions` records follow.
fn header(functions: u32) -> Vec<u8> {
    let mut b = b"cigprof\0".to_vec();
    b.extend([1, 0]);
    b.extend([0, 0]);
    b.extend(module());
    b.extend(QUANTUM.to_le_bytes());
    b.extend(WINDOW.to_le_bytes());
    b.extend(WARM.to_le_bytes());
    b.extend(functions.to_le_bytes());
    b
}

/// A function record's own 10 bytes.
fn function(index: u32, bucket: u8, state: u8, sites: u32) -> Vec<u8> {
    let mut b = index.to_le_bytes().to_vec();
    b.extend([bucket, state]);
    b.extend(sites.to_le_bytes());
    b
}

/// A site's first 5 bytes.
fn site(pc: u32, kind: u8) -> Vec<u8> {
    let mut b = pc.to_le_bytes().to_vec();
    b.push(kind);
    b
}

fn operands(pc: u32, left: u16, right: u16) -> Vec<u8> {
    let mut b = site(pc, 1);
    b.extend(left.to_le_bytes());
    b.extend(right.to_le_bytes());
    b
}

fn shape(keys: &[&str]) -> Vec<u8> {
    let mut b = (keys.len() as u16).to_le_bytes().to_vec();
    for key in keys {
        b.extend((key.len() as u16).to_le_bytes());
        b.extend(key.as_bytes());
    }
    b
}

fn field(pc: u32, more: u8, shapes: &[&[&str]]) -> Vec<u8> {
    let mut b = site(pc, 2);
    b.extend([shapes.len() as u8, more]);
    for keys in shapes {
        b.extend(shape(keys));
    }
    b
}

fn call(pc: u32, callee: u32, more: u8) -> Vec<u8> {
    let mut b = site(pc, 3);
    b.extend(callee.to_le_bytes());
    b.push(more);
    b
}

fn method(pc: u32, receiver: u16) -> Vec<u8> {
    let mut b = site(pc, 4);
    b.extend(receiver.to_le_bytes());
    b
}

/// A header and one function, index 7, reached, with `sites` sites:
/// 74 bytes, so the first site starts at byte 74.
fn one_function(sites: u32) -> Vec<u8> {
    [header(1), function(7, 0xFF, 0, sites)].concat()
}

// ----- profiles -------------------------------------------------------------

fn profile(functions: Vec<Function>) -> Profile {
    Profile {
        module: module(),
        quantum: QUANTUM,
        window: WINDOW,
        warm: WARM,
        functions,
    }
}

fn reached(index: u32, sites: Vec<Site>) -> Function {
    Function {
        index,
        bucket: Bucket::Reached,
        started: false,
        sites,
    }
}

fn keys(keys: &[&str]) -> Vec<String> {
    keys.iter().map(|key| (*key).to_owned()).collect()
}

fn field_site(pc: u32, shapes: &[&[&str]], more: bool) -> Site {
    Site {
        pc,
        seen: Seen::Field {
            shapes: shapes.iter().map(|shape| keys(shape)).collect(),
            more,
        },
    }
}

fn call_site(pc: u32, callee: Option<u32>, more: bool) -> Site {
    Site {
        pc,
        seen: Seen::Call { callee, more },
    }
}

/// A profile with a site of every kind, two functions, both buckets and
/// both states, every field its own value and every byte of an integer
/// its own, so that a field at another's place, or in another byte
/// order, shows.
fn small() -> Profile {
    profile(vec![
        Function {
            index: 0x0A0B_0C0D,
            bucket: Bucket::Samples(5),
            started: true,
            sites: vec![
                Site {
                    pc: 0x0102_0304,
                    seen: Seen::Operands {
                        left: TagSet::INT,
                        right: TagSet::FLOAT.join(TagSet::STR),
                    },
                },
                field_site(0x0102_0305, &[&["x"], &["x", "é"]], true),
                call_site(0x0102_0306, Some(0x4142_4344), false),
                Site {
                    pc: 0x0102_0307,
                    seen: Seen::Method {
                        receiver: TagSet::LIST.join(TagSet::CHAIN),
                    },
                },
            ],
        },
        reached(0x0A0B_0C0E, vec![call_site(0, None, true)]),
    ])
}

/// [`small`]'s bytes, a line a field: its offset, its length, and the
/// bytes that lie there. Written by hand from the module's comment.
fn small_table() -> Vec<(usize, usize, Vec<u8>)> {
    let table: [(usize, usize, &[u8]); 43] = [
        // The header.
        (0, 8, b"cigprof\0"),
        (8, 2, &[1, 0]),
        (10, 2, &[0, 0]),
        (12, 32, &module()),
        (44, 4, &[0x14, 0x13, 0x12, 0x11]),
        (48, 8, &[0x28, 0x27, 0x26, 0x25, 0x24, 0x23, 0x22, 0x21]),
        (56, 4, &[0x34, 0x33, 0x32, 0x31]),
        (60, 4, &[2, 0, 0, 0]),
        // The first function: 32 samples or more, started, four sites.
        (64, 4, &[0x0D, 0x0C, 0x0B, 0x0A]),
        (68, 1, &[5]),
        (69, 1, &[1]),
        (70, 4, &[4, 0, 0, 0]),
        // Operands: {int} is bit 2, {float, string} bits 3 and 4.
        (74, 4, &[0x04, 0x03, 0x02, 0x01]),
        (78, 1, &[1]),
        (79, 2, &[0x04, 0x00]),
        (81, 2, &[0x18, 0x00]),
        // A field: two shapes and the mark. The shape that is the start
        // of the other comes first; "é" is two bytes.
        (83, 4, &[0x05, 0x03, 0x02, 0x01]),
        (87, 1, &[2]),
        (88, 1, &[2]),
        (89, 1, &[1]),
        (90, 2, &[1, 0]),
        (92, 2, &[1, 0]),
        (94, 1, b"x"),
        (95, 2, &[2, 0]),
        (97, 2, &[1, 0]),
        (99, 1, b"x"),
        (100, 2, &[2, 0]),
        (102, 2, &[0xC3, 0xA9]),
        // A call: its callee, no mark.
        (104, 4, &[0x06, 0x03, 0x02, 0x01]),
        (108, 1, &[3]),
        (109, 4, &[0x44, 0x43, 0x42, 0x41]),
        (113, 1, &[0]),
        // A method call: {list, chain} is bits 5 and 10.
        (114, 4, &[0x07, 0x03, 0x02, 0x01]),
        (118, 1, &[4]),
        (119, 2, &[0x20, 0x04]),
        // The second function: reached, one site.
        (121, 4, &[0x0E, 0x0C, 0x0B, 0x0A]),
        (125, 1, &[0xFF]),
        (126, 1, &[0]),
        (127, 4, &[1, 0, 0, 0]),
        // A call that saw no function of the program, and the mark.
        (131, 4, &[0, 0, 0, 0]),
        (135, 1, &[3]),
        (136, 4, &[0xFF, 0xFF, 0xFF, 0xFF]),
        (140, 1, &[1]),
    ];
    table
        .into_iter()
        .map(|(at, len, bytes)| (at, len, bytes.to_vec()))
        .collect()
}

/// [`small`]'s 141 bytes, from the table.
fn small_bytes() -> Vec<u8> {
    small_table()
        .into_iter()
        .flat_map(|(_, _, bytes)| bytes)
        .collect()
}

/// [`small_bytes`] with the byte at `at` made `value`.
fn changed(at: usize, value: u8) -> Vec<u8> {
    let mut bytes = small_bytes();
    bytes[at] = value;
    bytes
}

/// A refusal of `why` at byte `at`.
fn refusal(at: usize, why: &'static str) -> Refused {
    Refused { at, why }
}

/// What the reader refuses `bytes` for.
fn refused(bytes: &[u8]) -> Refused {
    Profile::from_bytes(bytes).unwrap_err()
}

/// A profile at the format's edges that is still short enough to seed
/// a fuzzer with: a site of every kind, both buckets and both states,
/// two shapes, a key of 4,096 bytes, a key in three-byte characters,
/// the shape of no key, and the largest index, pc and callee.
fn edge() -> Profile {
    let long = "k".repeat(MAX_KEY);
    let wide = "\u{20AC}".repeat(100);
    profile(vec![
        Function {
            index: 0,
            bucket: Bucket::Reached,
            started: true,
            sites: vec![
                Site {
                    pc: 0,
                    seen: Seen::Operands {
                        left: TagSet::ALL,
                        right: TagSet::NONE,
                    },
                },
                field_site(1, &[&[&long, "x"], &[&wide]], true),
                call_site(2, None, true),
                Site {
                    pc: u32::MAX,
                    seen: Seen::Method {
                        receiver: TagSet::ALL,
                    },
                },
            ],
        },
        Function {
            index: u32::MAX,
            bucket: Bucket::Samples(Bucket::MOST),
            started: false,
            sites: vec![
                field_site(0, &[&[], &["a", "b", "c"]], false),
                call_site(1, Some(u32::MAX - 1), false),
            ],
        },
    ])
}

/// A second profile of [`small`]'s module, measured alike: at the pcs
/// they share it saw other tags, a third shape and another callee.
fn small_again() -> Profile {
    profile(vec![
        reached(
            1,
            vec![Site {
                pc: 0,
                seen: Seen::Method {
                    receiver: TagSet::STR,
                },
            }],
        ),
        Function {
            index: 0x0A0B_0C0D,
            bucket: Bucket::Samples(7),
            started: false,
            sites: vec![
                Site {
                    pc: 0x0102_0304,
                    seen: Seen::Operands {
                        left: TagSet::FLOAT,
                        right: TagSet::INT,
                    },
                },
                field_site(0x0102_0305, &[&["y"]], false),
                call_site(0x0102_0306, Some(1), false),
                Site {
                    pc: 0x0102_0307,
                    seen: Seen::Method {
                        receiver: TagSet::MAP,
                    },
                },
            ],
        },
    ])
}

/// The seeds of the fuzz target, `fuzz/corpus/profile/`: each file's
/// name and the bytes it holds. The last is two profiles end to end,
/// which the target splits and merges.
fn seeds() -> [(&'static str, Vec<u8>); 3] {
    [
        ("seed-small.bin", small_bytes()),
        ("seed-edge.bin", edge().to_bytes().unwrap()),
        (
            "seed-two.bin",
            [small_bytes(), small_again().to_bytes().unwrap()].concat(),
        ),
    ]
}

/// What the reader refuses `bytes` for, or `None` when it takes them.
/// What it takes is one profile's one encoding: written back, it is
/// the same bytes. What it refuses, it refuses inside the bytes or at
/// their end.
fn read(bytes: &[u8]) -> Option<&'static str> {
    match Profile::from_bytes(bytes) {
        Ok(profile) => {
            assert_eq!(profile.check(), Ok(()));
            assert_eq!(profile.to_bytes().unwrap(), bytes, "read, then written");
            None
        }
        Err(refusal) => {
            assert!(refusal.at <= bytes.len(), "{refusal}");
            Some(refusal.why)
        }
    }
}

/// Whether the reader takes `bytes`.
fn taken(bytes: &[u8]) -> bool {
    read(bytes).is_none()
}

/// Everything a reader can refuse bytes for.
const READER_REFUSES: [&str; 26] = [
    NOT_A_PROFILE,
    OTHER_FORMAT,
    FLAG_SET,
    ENDS_IN_HEADER,
    ENDS_IN_FUNCTION,
    ENDS_IN_SITE,
    ENDS_IN_KEY,
    TOO_MANY_FUNCTIONS,
    TOO_MANY_SITES,
    TOO_MANY_KEYS,
    FUNCTION_ORDER,
    SITE_ORDER,
    BAD_BUCKET,
    BAD_STATE,
    BAD_KIND,
    RESERVED_BIT,
    BAD_MARK,
    THIRD_SHAPE,
    SAW_NOTHING,
    SHAPE_TWICE,
    SHAPE_ORDER,
    KEY_EMPTY,
    KEY_LONG,
    KEY_NOT_UTF8,
    KEY_TWICE,
    TRAILING,
];

/// A profile and its bytes, there and back.
fn round_trip(profile: &Profile) -> Vec<u8> {
    let bytes = profile.to_bytes().unwrap();
    let read = Profile::from_bytes(&bytes).unwrap();
    assert_eq!(read.to_bytes().unwrap(), bytes, "read, then written");
    bytes
}

/// A small generator, the same on every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn flip(&mut self) -> bool {
        self.below(2) == 1
    }

    fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            items.swap(i, self.below(i as u64 + 1) as usize);
        }
    }

    fn set(&mut self) -> TagSet {
        TagSet::from_bits(self.next() as u16 & TagSet::ALL.bits()).unwrap()
    }

    /// A set of one tag at the least: what a register that was seen
    /// holds.
    fn seen_set(&mut self) -> TagSet {
        let one = TagSet::of(self.below(11) as u8).unwrap();
        one.join(self.set())
    }

    /// A shape of up to three of four keys, none twice.
    fn shape(&mut self) -> Vec<String> {
        let mut pool = ["a", "b", "c", "é"];
        self.shuffle(&mut pool);
        keys(&pool[..self.below(4) as usize])
    }

    /// What a site of `kind` may hold.
    fn seen(&mut self, kind: u8) -> Seen {
        match kind {
            1 => {
                // Either set may be empty, and not both.
                let (left, right) = (self.set(), self.set());
                Seen::Operands {
                    left: if right.is_empty() {
                        self.seen_set()
                    } else {
                        left
                    },
                    right,
                }
            }
            2 => {
                let mut shapes: Vec<Vec<String>> = Vec::new();
                for _ in 0..self.below(3) {
                    let shape = self.shape();
                    if !shapes.contains(&shape) {
                        shapes.push(shape);
                    }
                }
                let more = shapes.is_empty() || self.flip();
                Seen::Field { shapes, more }
            }
            3 => {
                // No callee is a site that saw only what it does not
                // keep: its mark is set.
                let callee = (self.below(4) != 0).then(|| self.below(3) as u32);
                let more = callee.is_none() || self.flip();
                Seen::Call { callee, more }
            }
            _ => Seen::Method {
                receiver: self.seen_set(),
            },
        }
    }

    /// A profile of up to six functions of up to eight sites, in no
    /// order, over few enough indexes, pcs, shapes and callees that two
    /// of them share many. With `one_module` a pc of a function has the
    /// same kind in every profile made, as it has in a module.
    fn profile(&mut self, one_module: bool) -> Profile {
        let mut functions = Vec::new();
        for index in 0..6u32 {
            if self.below(3) == 0 {
                continue;
            }
            let mut sites = Vec::new();
            for pc in 0..8u32 {
                if self.flip() {
                    continue;
                }
                let kind = if one_module {
                    1 + ((index * 3 + pc) % 4) as u8
                } else {
                    1 + self.below(4) as u8
                };
                sites.push(Site {
                    pc,
                    seen: self.seen(kind),
                });
            }
            self.shuffle(&mut sites);
            functions.push(Function {
                index,
                bucket: match self.below(5) {
                    0 => Bucket::Reached,
                    _ => Bucket::Samples(self.below(32) as u8),
                },
                started: self.flip(),
                sites,
            });
        }
        self.shuffle(&mut functions);
        profile(functions)
    }
}

// ----- the layout -----------------------------------------------------------

#[test]
fn the_constants_are_the_layout() {
    assert_eq!(&MAGIC, b"cigprof\0");
    assert_eq!(FORMAT, 1);
    assert_eq!((HEADER_LEN, MAX_KEY, MAX_SHAPES), (64, 4096, 2));
    assert_eq!(Bucket::MOST, 31);
    assert_eq!(header(0).len(), HEADER_LEN);
    // The least a record takes: what a count is held to.
    assert_eq!(function(0, 0, 0, 0).len(), FUNCTION_LEAST);
    assert_eq!(method(0, 0).len(), SITE_LEAST);
    assert_eq!(field(0, 1, &[]).len(), SITE_LEAST);
    assert!(operands(0, 0, 0).len() >= SITE_LEAST && call(0, 0, 0).len() >= SITE_LEAST);
    assert_eq!(shape(&[""]).len() - shape(&[]).len(), KEY_LEAST);
}

#[test]
fn a_small_profile_is_the_bytes_of_the_table() {
    let bytes = small().to_bytes().unwrap();
    let mut next = 0;
    for (at, len, want) in small_table() {
        assert_eq!(at, next, "the fields lie end to end");
        assert_eq!(want.len(), len, "the field at {at}");
        assert_eq!(&bytes[at..at + len], want, "the field at {at}");
        next = at + len;
    }
    assert_eq!(next, 141);
    assert_eq!(bytes.len(), 141);
    assert_eq!(Profile::from_bytes(&bytes), Ok(small()));
    assert_eq!(Profile::from_bytes(&small_bytes()), Ok(small()));
}

#[test]
fn the_parts_written_by_hand_are_the_writers() {
    // The helpers the refusals below are built with say what the writer
    // says, for a profile both can make.
    let by_hand = [
        header(2),
        function(0x0A0B_0C0D, 5, 1, 4),
        operands(0x0102_0304, 0x0004, 0x0018),
        field(0x0102_0305, 1, &[&["x"], &["x", "é"]]),
        call(0x0102_0306, 0x4142_4344, 0),
        method(0x0102_0307, 0x0420),
        function(0x0A0B_0C0E, 0xFF, 0, 1),
        call(0, u32::MAX, 1),
    ]
    .concat();
    assert_eq!(by_hand, small_bytes());
    assert_eq!(by_hand, small().to_bytes().unwrap());
}

#[test]
fn the_window_is_eight_bytes_and_zero_is_the_whole_run() {
    // Bytes 48 to 55, little-endian; the samples that make a function
    // warm follow at 56.
    for window in [0u64, 1, 1024, u64::from(u32::MAX) + 1, u64::MAX] {
        let mut one = profile(Vec::new());
        one.window = window;
        let bytes = one.to_bytes().unwrap();
        assert_eq!(bytes.len(), 64);
        assert_eq!(bytes[48..56], window.to_le_bytes());
        assert_eq!(bytes[44..48], QUANTUM.to_le_bytes());
        assert_eq!(bytes[56..60], WARM.to_le_bytes());
        let read = Profile::from_bytes(&bytes).unwrap();
        assert_eq!(read.window, window);
        assert!(read.measured_with(QUANTUM, window, WARM));
    }
    // 0 is a window as any other to a merge: a whole-run profile and
    // one of 1,024 steps were not measured alike.
    let mut whole_run = profile(Vec::new());
    whole_run.window = 0;
    let mut steps = profile(Vec::new());
    steps.window = 1024;
    assert_eq!(whole_run.merge(&steps), Err(Mismatch::Window));
    // A run that records from its first instruction to its last starts
    // its recording on the top level and takes no sample: started, and
    // reached.
    let mut export = profile(vec![Function {
        index: 0,
        bucket: Bucket::Reached,
        started: true,
        sites: vec![call_site(3, Some(1), false)],
    }]);
    export.window = 0;
    let bytes = round_trip(&export);
    assert_eq!((bytes[68], bytes[69]), (0xFF, 1));
    assert_eq!(Profile::from_bytes(&bytes), Ok(export));
}

#[test]
fn an_empty_profile_is_its_header() {
    let empty = profile(Vec::new());
    assert_eq!(empty.to_bytes().unwrap(), header(0));
    assert_eq!(Profile::from_bytes(&header(0)), Ok(empty));
}

#[test]
fn a_function_with_no_site_is_ten_bytes() {
    let one = profile(vec![Function {
        index: 3,
        bucket: Bucket::Samples(0),
        started: true,
        sites: Vec::new(),
    }]);
    let bytes = [header(1), function(3, 0, 1, 0)].concat();
    assert_eq!(one.to_bytes().unwrap(), bytes);
    assert_eq!(Profile::from_bytes(&bytes), Ok(one));
}

#[test]
fn every_kind_every_bucket_and_both_states_read_back() {
    // Reached and each of the 32 counts, each with both states, and a
    // site of every kind in each.
    let mut buckets = vec![Bucket::Reached];
    buckets.extend((0..=Bucket::MOST).map(Bucket::Samples));
    let mut functions = Vec::new();
    for (i, bucket) in buckets.iter().enumerate() {
        for started in [false, true] {
            let index = i as u32 * 2 + u32::from(started);
            functions.push(Function {
                index,
                bucket: *bucket,
                started,
                sites: vec![
                    Site {
                        pc: 0,
                        seen: Seen::Operands {
                            left: TagSet::of((index % 11) as u8).unwrap(),
                            right: TagSet::NONE,
                        },
                    },
                    field_site(1, &[&[]], false),
                    field_site(2, &[], true),
                    field_site(3, &[&["a", "b"], &["b", "a"]], started),
                    call_site(4, Some(index), started),
                    call_site(5, None, true),
                    Site {
                        pc: 6,
                        seen: Seen::Method {
                            receiver: TagSet::ALL,
                        },
                    },
                ],
            });
        }
    }
    let whole = profile(functions);
    assert_eq!(whole.functions.len(), 66);
    let bytes = round_trip(&whole);
    assert_eq!(Profile::from_bytes(&bytes), Ok(whole));
    // The bucket's byte is its exponent, and 0xFF for reached.
    assert_eq!(bytes[68], 0xFF);
    let ends: Vec<u8> = (0..=31).collect();
    for k in ends {
        let one = profile(vec![Function {
            index: 0,
            bucket: Bucket::Samples(k),
            started: false,
            sites: Vec::new(),
        }]);
        assert_eq!(one.to_bytes().unwrap()[68], k);
    }
}

#[test]
fn every_set_reads_back_as_its_own_bits() {
    for bits in 0..=TagSet::ALL.bits() {
        let set = TagSet::from_bits(bits).unwrap();
        let other = TagSet::from_bits(TagSet::ALL.bits() - bits).unwrap();
        // The empty set is an operand's (the other side has every
        // tag then), and never a receiver's.
        let receiver = if set.is_empty() { other } else { set };
        let one = profile(vec![reached(
            7,
            vec![
                Site {
                    pc: 0,
                    seen: Seen::Operands {
                        left: set,
                        right: other,
                    },
                },
                Site {
                    pc: 1,
                    seen: Seen::Method { receiver },
                },
            ],
        )]);
        let bytes = one.to_bytes().unwrap();
        let by_hand = [
            one_function(2),
            operands(0, bits, other.bits()),
            method(1, receiver.bits()),
        ]
        .concat();
        assert_eq!(bytes, by_hand);
        assert_eq!(Profile::from_bytes(&bytes), Ok(one));
    }
}

#[test]
fn the_counts_at_their_edges_read_back() {
    // A key of 4,096 bytes, in one byte and in three bytes a character.
    let long = "k".repeat(MAX_KEY);
    let wide = "\u{20AC}".repeat(MAX_KEY / 3) + "k";
    assert_eq!((long.len(), wide.len()), (4096, 4096));
    // Two shapes of 65,535 keys, the most a count holds, alike but for
    // the last key.
    let many: Vec<String> = (0..u16::MAX).map(|i| format!("k{i}")).collect();
    let mut other = many.clone();
    *other.last_mut().unwrap() = "last".to_owned();
    let edges = profile(vec![
        reached(
            0,
            vec![
                field_site(0, &[&[&long], &[&wide, &long]], false),
                Site {
                    pc: 1,
                    seen: Seen::Field {
                        shapes: vec![many, other],
                        more: true,
                    },
                },
                call_site(u32::MAX, Some(u32::MAX - 1), false),
            ],
        ),
        Function {
            index: u32::MAX,
            bucket: Bucket::Samples(Bucket::MOST),
            started: true,
            sites: Vec::new(),
        },
    ]);
    let mut measured = edges.clone();
    measured.quantum = u32::MAX;
    measured.window = u64::MAX;
    measured.warm = u32::MAX;
    let mut least = edges.clone();
    least.quantum = 0;
    least.window = 0;
    least.warm = 0;
    for whole in [edges, measured, least] {
        let bytes = round_trip(&whole);
        assert_eq!(Profile::from_bytes(&bytes), Ok(whole));
    }
}

#[test]
fn more_records_than_the_reader_makes_room_for_at_first_read_back() {
    // The reader makes room for 1,024 records before it has read any,
    // and for the rest as it reads them: 1,500 functions, 1,500 sites
    // in one of them, and 1,500 keys in a shape.
    assert_eq!(ROOM, 1024);
    let many_keys: Vec<String> = (0..1500).map(|i| format!("k{i}")).collect();
    let mut functions: Vec<Function> = (0..1500).map(|i| reached(i * 2, Vec::new())).collect();
    functions[700].sites = (0..1500)
        .map(|pc| call_site(pc * 3, Some(pc), false))
        .collect();
    functions[701].sites = vec![Site {
        pc: 0,
        seen: Seen::Field {
            shapes: vec![many_keys],
            more: false,
        },
    }];
    let whole = profile(functions);
    let bytes = round_trip(&whole);
    assert_eq!(Profile::from_bytes(&bytes), Ok(whole));
    // A count the bytes left could hold, of records that are not
    // there, is refused at the first byte that is no record's: 4,000
    // bytes could be 400 functions, and these are none (a state of
    // 0xFF, at byte 69).
    let mut claims = header(400);
    claims.extend(vec![0xFF; 4000]);
    assert_eq!(refused(&claims), refusal(69, BAD_STATE));
}

#[test]
fn a_key_is_one_to_4096_bytes() {
    // 4,096 bytes are taken, and one more is refused, where the key's
    // length lies: byte 79 is the count of shapes, 81 the count of
    // keys, 83 the key's length.
    for (len, why) in [
        (1, None),
        (4096, None),
        (4097, Some(KEY_LONG)),
        (0xFFFF, Some(KEY_LONG)),
    ] {
        let key = "k".repeat(len);
        let bytes = [one_function(1), field(9, 0, &[&[&key]])].concat();
        match why {
            None => assert!(taken(&bytes), "{len}"),
            Some(why) => assert_eq!(refused(&bytes), refusal(83, why), "{len}"),
        }
    }
}

// ----- the fuzzer's seeds ---------------------------------------------------

#[test]
fn the_fuzz_seeds_are_what_the_writer_writes() {
    // The files are bytes nothing else in the repository can check, so
    // they are held to the writer here: a seed left behind by a change
    // of the format fails this, and is written again from `seeds`.
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fuzz/corpus/profile");
    for (name, bytes) in seeds() {
        let file = std::fs::read(folder.join(name)).unwrap();
        assert_eq!(file, bytes, "{name}");
    }
    let [small_seed, edge_seed, two] = seeds().map(|(_, bytes)| bytes);
    assert_eq!(small_seed.len(), 141);
    assert!(taken(&small_seed) && taken(&edge_seed));
    assert_eq!(Profile::from_bytes(&edge_seed), Ok(edge()));
    // Two end to end are refused where the second starts, which is
    // how the target finds it; each half is a profile, and they merge.
    assert_eq!(refused(&two), refusal(141, TRAILING));
    let (first, second) = two.split_at(141);
    let first = Profile::from_bytes(first).unwrap();
    let second = Profile::from_bytes(second).unwrap();
    assert_eq!(second, small_again());
    let both = merged(&first, &second);
    assert_eq!(both.to_bytes(), merged(&second, &first).to_bytes());
    // The merge of the two meets the three rules that choose by order.
    let sites = &both.functions[1].sites;
    assert_eq!(both.functions[1].index, 0x0A0B_0C0D);
    assert_eq!(sites[1].seen, field_seen(&[&["x"], &["x", "é"]], true));
    assert_eq!(
        sites[2].seen,
        Seen::Call {
            callee: Some(1),
            more: true
        }
    );
}

// ----- the order ------------------------------------------------------------

#[test]
fn a_profile_built_in_any_order_writes_the_same_bytes() {
    let sorted = small();
    let bytes = sorted.to_bytes().unwrap();
    // Everything backwards: the functions, each one's sites, each
    // field's shapes.
    let mut backwards = sorted.clone();
    backwards.functions.reverse();
    for function in &mut backwards.functions {
        function.sites.reverse();
        for site in &mut function.sites {
            if let Seen::Field { shapes, .. } = &mut site.seen {
                shapes.reverse();
            }
        }
    }
    assert_ne!(backwards, sorted);
    assert_eq!(backwards.to_bytes().unwrap(), bytes);
    // The writer sorts a copy: what it was handed is as it was.
    assert_eq!(backwards.functions[0].index, 0x0A0B_0C0E);
    // And read back, it is the sorted one.
    assert_eq!(
        Profile::from_bytes(&backwards.to_bytes().unwrap()),
        Ok(sorted)
    );

    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for _ in 0..300 {
        let made = rng.profile(false);
        let bytes = made.to_bytes().unwrap();
        let mut again = made.clone();
        rng.shuffle(&mut again.functions);
        for function in &mut again.functions {
            rng.shuffle(&mut function.sites);
            for site in &mut function.sites {
                if let Seen::Field { shapes, .. } = &mut site.seen {
                    shapes.reverse();
                }
            }
        }
        assert_eq!(again.to_bytes().unwrap(), bytes);
        let read = Profile::from_bytes(&bytes).unwrap();
        assert!(read.functions.windows(2).all(|w| w[0].index < w[1].index));
        for function in &read.functions {
            assert!(function.sites.windows(2).all(|w| w[0].pc < w[1].pc));
        }
    }
}

#[test]
fn shapes_are_ordered_key_by_key_and_a_start_comes_first() {
    // Key by key, each by its bytes; a shape that is the start of
    // another comes before it; the shape of no key comes before all.
    let ascending: [&[&str]; 7] = [
        &[],
        &["a"],
        &["a", "a2"],
        &["a", "b"],
        &["ab"],
        &["b"],
        &["é"],
    ];
    for (i, low) in ascending.iter().enumerate() {
        for high in &ascending[i + 1..] {
            let one = profile(vec![reached(7, vec![field_site(0, &[high, low], false)])]);
            let by_hand = [one_function(1), field(0, 0, &[low, high])].concat();
            assert_eq!(one.to_bytes().unwrap(), by_hand, "{low:?} then {high:?}");
            assert!(taken(&by_hand));
        }
    }
}

// ----- the bucket -----------------------------------------------------------

#[test]
fn a_bucket_is_the_power_of_two_a_count_reaches() {
    assert_eq!(Bucket::of(0), None);
    assert_eq!(Bucket::of(1), Some(Bucket::Samples(0)));
    assert_eq!(Bucket::of(2), Some(Bucket::Samples(1)));
    assert_eq!(Bucket::of(3), Some(Bucket::Samples(1)));
    assert_eq!(Bucket::of(4), Some(Bucket::Samples(2)));
    assert_eq!(Bucket::of(u32::MAX), Some(Bucket::Samples(31)));
    for k in 0..=Bucket::MOST {
        let least = 1u32 << k;
        let most = least.checked_mul(2).map_or(u32::MAX, |next| next - 1);
        assert_eq!(Bucket::of(least), Some(Bucket::Samples(k)));
        assert_eq!(Bucket::of(most), Some(Bucket::Samples(k)));
        assert_eq!(Bucket::Samples(k).least(), Some(least));
    }
    assert_eq!(Bucket::Reached.least(), None);
    assert_eq!(Bucket::Samples(32).least(), None);
    assert_eq!(Bucket::Samples(255).least(), None);
}

#[test]
fn reached_is_below_every_count_and_a_higher_count_is_above_a_lower() {
    for k in 0..=Bucket::MOST {
        assert!(Bucket::Reached < Bucket::Samples(k));
        assert_eq!(Bucket::Reached.max(Bucket::Samples(k)), Bucket::Samples(k));
        if k > 0 {
            assert!(Bucket::Samples(k - 1) < Bucket::Samples(k));
        }
    }
    assert_eq!(Bucket::Reached.max(Bucket::Reached), Bucket::Reached);
}

// ----- what the reader refuses, each with its offset ------------------------

#[test]
fn another_start_is_refused() {
    for at in 0..8 {
        let was = small_bytes()[at];
        assert_eq!(refused(&changed(at, was ^ 1)), refusal(0, NOT_A_PROFILE));
    }
    // The cache's entry and the section start otherwise.
    for start in [b"CIGNCAC1", b"CIGNATV1", b"CIGPROF\0"] {
        let mut bytes = small_bytes();
        bytes[..8].copy_from_slice(start);
        assert_eq!(refused(&bytes).why, NOT_A_PROFILE);
    }
}

#[test]
fn another_format_is_refused() {
    for format in [0u16, 2, 0x0100, 0x0101, u16::MAX] {
        let mut bytes = small_bytes();
        bytes[8..10].copy_from_slice(&format.to_le_bytes());
        assert_eq!(refused(&bytes), refusal(8, OTHER_FORMAT));
    }
}

#[test]
fn a_flag_that_is_set_is_refused() {
    for bit in 0..16 {
        let mut bytes = small_bytes();
        bytes[10..12].copy_from_slice(&(1u16 << bit).to_le_bytes());
        assert_eq!(refused(&bytes), refusal(10, FLAG_SET), "bit {bit}");
    }
}

#[test]
fn a_count_of_functions_past_the_end_is_refused() {
    // One function is ten bytes at the least: nine are not one.
    let mut bytes = one_function(0);
    assert!(taken(&bytes));
    bytes.pop();
    let at_count = refusal(60, TOO_MANY_FUNCTIONS);
    assert_eq!(refused(&bytes), at_count);
    // Two where there is one.
    let mut bytes = one_function(0);
    bytes[60] = 2;
    assert_eq!(refused(&bytes), at_count);
    // And one where there is none.
    assert_eq!(refused(&header(1)), at_count);
    assert_eq!(refused(&header(u32::MAX)), at_count);
}

#[test]
fn functions_out_of_order_are_refused() {
    let bytes = [header(2), function(8, 0xFF, 0, 0), function(7, 0xFF, 0, 0)].concat();
    assert_eq!(refused(&bytes), refusal(74, FUNCTION_ORDER));
    // In order, they are taken.
    let bytes = [header(2), function(7, 0xFF, 0, 0), function(8, 0xFF, 0, 0)].concat();
    assert!(taken(&bytes));
}

#[test]
fn a_function_listed_twice_is_refused() {
    let bytes = [header(2), function(7, 0xFF, 0, 0), function(7, 3, 1, 0)].concat();
    assert_eq!(refused(&bytes), refusal(74, FUNCTION_ORDER));
    // Function 0 twice: the first record is held to none before it.
    let bytes = [header(2), function(0, 0xFF, 0, 0), function(0, 0xFF, 0, 0)].concat();
    assert_eq!(refused(&bytes), refusal(74, FUNCTION_ORDER));
}

#[test]
fn a_bucket_that_is_no_bucket_is_refused() {
    for bucket in 0..=u8::MAX {
        let bytes = changed(68, bucket);
        if bucket <= 31 || bucket == 0xFF {
            assert!(taken(&bytes), "{bucket}");
        } else {
            assert_eq!(refused(&bytes), refusal(68, BAD_BUCKET), "{bucket}");
        }
    }
}

#[test]
fn a_state_that_is_no_state_is_refused() {
    for state in 0..=u8::MAX {
        let bytes = changed(69, state);
        if state <= 1 {
            assert!(taken(&bytes), "{state}");
        } else {
            assert_eq!(refused(&bytes), refusal(69, BAD_STATE), "{state}");
        }
    }
}

#[test]
fn a_count_of_sites_past_the_end_is_refused() {
    // One site is seven bytes at the least: six are not one.
    let mut bytes = [one_function(1), method(0, 1)].concat();
    assert!(taken(&bytes));
    bytes.pop();
    let at_count = refusal(70, TOO_MANY_SITES);
    assert_eq!(refused(&bytes), at_count);
    // Two where there is one, one where there is none.
    assert_eq!(refused(&[one_function(2), method(0, 1)].concat()), at_count);
    assert_eq!(refused(&one_function(1)), at_count);
    assert_eq!(refused(&one_function(u32::MAX)), at_count);
}

#[test]
fn sites_out_of_order_are_refused() {
    let bytes = [one_function(2), method(5, 1), method(4, 1)].concat();
    assert_eq!(refused(&bytes), refusal(81, SITE_ORDER));
    assert!(taken(
        &[one_function(2), method(4, 1), method(5, 1)].concat()
    ));
}

#[test]
fn a_site_listed_twice_is_refused() {
    let bytes = [one_function(2), method(5, 1), call(5, 2, 0)].concat();
    assert_eq!(refused(&bytes), refusal(81, SITE_ORDER));
    // Pc 0 twice: the first site is held to none before it.
    let bytes = [one_function(2), method(0, 1), method(0, 1)].concat();
    assert_eq!(refused(&bytes), refusal(81, SITE_ORDER));
    // The next function's sites start again from any pc.
    let bytes = [
        header(2),
        function(7, 0xFF, 0, 1),
        method(5, 1),
        function(8, 0xFF, 0, 1),
        method(5, 1),
    ]
    .concat();
    assert!(taken(&bytes));
}

#[test]
fn a_kind_that_is_no_kind_is_refused() {
    // Kind 0 and every kind above 4, with enough bytes after it for
    // any payload.
    for kind in (0..=u8::MAX).filter(|kind| !(1..=4).contains(kind)) {
        let mut bytes = [one_function(1), site(9, kind)].concat();
        bytes.extend([0; 16]);
        assert_eq!(refused(&bytes), refusal(78, BAD_KIND), "{kind}");
    }
}

#[test]
fn a_reserved_bit_of_an_operand_is_refused() {
    for bit in 11..16 {
        let bad = 1u16 << bit;
        let left = [one_function(1), operands(9, bad | 0x0004, 0x0004)].concat();
        assert_eq!(refused(&left), refusal(79, RESERVED_BIT), "bit {bit}");
        let right = [one_function(1), operands(9, 0x0004, bad)].concat();
        assert_eq!(refused(&right), refusal(81, RESERVED_BIT), "bit {bit}");
    }
    // The reserved bits are the lattice's own.
    assert_eq!(TagSet::RESERVED, 0xF800);
}

#[test]
fn a_reserved_bit_of_a_receiver_is_refused() {
    for bit in 11..16 {
        let bytes = [one_function(1), method(9, 1u16 << bit)].concat();
        assert_eq!(refused(&bytes), refusal(79, RESERVED_BIT), "bit {bit}");
    }
}

#[test]
fn a_field_site_of_more_than_two_shapes_is_refused() {
    let bytes = [one_function(1), field(9, 0, &[&["a"], &["b"], &["c"]])].concat();
    assert_eq!(refused(&bytes), refusal(79, THIRD_SHAPE));
    // Any count above two, whatever follows.
    for count in 3..=u8::MAX {
        let mut bytes = [one_function(1), field(9, 1, &[])].concat();
        bytes[79] = count;
        bytes.extend([0; 16]);
        assert_eq!(refused(&bytes), refusal(79, THIRD_SHAPE), "{count}");
    }
}

#[test]
fn a_field_mark_that_is_neither_is_refused() {
    for more in 2..=u8::MAX {
        let bytes = [one_function(1), field(9, more, &[&["a"]])].concat();
        assert_eq!(refused(&bytes), refusal(80, BAD_MARK), "{more}");
    }
}

#[test]
fn an_operands_site_that_saw_nothing_is_refused() {
    // Byte 79 is where what the site holds starts: both sets empty.
    let bytes = [one_function(1), operands(9, 0, 0)].concat();
    assert_eq!(refused(&bytes), refusal(79, SAW_NOTHING));
    // One set empty is a site that saw the other: a negation has no
    // right operand.
    assert!(taken(&[one_function(1), operands(9, 4, 0)].concat()));
    assert!(taken(&[one_function(1), operands(9, 0, 4)].concat()));
}

#[test]
fn a_call_site_that_saw_nothing_is_refused() {
    // No callee and no mark.
    let bytes = [one_function(1), call(9, u32::MAX, 0)].concat();
    assert_eq!(refused(&bytes), refusal(79, SAW_NOTHING));
    // No callee and the mark: it saw callees it does not keep. And
    // function 0 is a callee.
    assert!(taken(&[one_function(1), call(9, u32::MAX, 1)].concat()));
    assert!(taken(&[one_function(1), call(9, 0, 0)].concat()));
}

#[test]
fn a_method_site_that_saw_nothing_is_refused() {
    let bytes = [one_function(1), method(9, 0)].concat();
    assert_eq!(refused(&bytes), refusal(79, SAW_NOTHING));
    assert!(taken(&[one_function(1), method(9, 1)].concat()));
}

#[test]
fn a_field_site_that_saw_nothing_is_refused() {
    let bytes = [one_function(1), field(9, 0, &[])].concat();
    assert_eq!(refused(&bytes), refusal(79, SAW_NOTHING));
    // With the mark it saw something it does not keep, and with a
    // shape, even the shape of no key, it saw that.
    assert!(taken(&[one_function(1), field(9, 1, &[])].concat()));
    assert!(taken(&[one_function(1), field(9, 0, &[&[]])].concat()));
}

#[test]
fn a_count_of_keys_past_the_end_is_refused() {
    // A key is the two bytes of its length at the least: one byte is
    // not a key.
    let mut bytes = [one_function(1), field(9, 1, &[&["k"]])].concat();
    assert!(taken(&bytes));
    bytes.truncate(bytes.len() - 2);
    let at_count = refusal(81, TOO_MANY_KEYS);
    assert_eq!(refused(&bytes), at_count);
    // Two where there is one, and 65,535.
    for count in [2u16, u16::MAX] {
        let mut bytes = [one_function(1), field(9, 1, &[&["k"]])].concat();
        bytes[81..83].copy_from_slice(&count.to_le_bytes());
        assert_eq!(refused(&bytes), at_count, "{count}");
    }
}

#[test]
fn an_empty_key_is_refused() {
    let bytes = [one_function(1), field(9, 0, &[&["a", "", "b"]])].concat();
    // 79 the count of shapes, 81 the count of keys, 83 "a", 86 the
    // empty key's length.
    assert_eq!(refused(&bytes), refusal(86, KEY_EMPTY));
}

#[test]
fn a_key_longer_than_4096_bytes_is_refused() {
    let long = "k".repeat(MAX_KEY + 1);
    let bytes = [one_function(1), field(9, 0, &[&["a", &long]])].concat();
    assert_eq!(refused(&bytes), refusal(86, KEY_LONG));
    // It is refused for its length, with or without its bytes.
    let mut cut = bytes.clone();
    cut.truncate(88);
    assert_eq!(refused(&cut), refusal(86, KEY_LONG));
}

#[test]
fn a_key_that_is_not_utf8_is_refused() {
    // 83 the key's length, 85 its first byte: the refusal names the
    // first byte that is not UTF-8.
    let good = [one_function(1), field(9, 0, &[&["abcd"]])].concat();
    assert!(taken(&good));
    for (at, byte) in [(85, 0xFF), (87, 0x80), (88, 0xC3)] {
        let mut bytes = good.clone();
        bytes[at] = byte;
        assert_eq!(refused(&bytes), refusal(at, KEY_NOT_UTF8));
    }
    // A surrogate and an overlong form are not UTF-8 either.
    for bad in [[0xED, 0xA0, 0x80, b'k'], [0xC0, 0x80, b'k', b'k']] {
        let mut bytes = good.clone();
        bytes[85..89].copy_from_slice(&bad);
        assert_eq!(refused(&bytes), refusal(85, KEY_NOT_UTF8));
    }
}

#[test]
fn a_key_that_runs_past_the_end_is_refused() {
    let mut bytes = [one_function(1), field(9, 0, &[&["abcd"]])].concat();
    bytes.pop();
    assert_eq!(refused(&bytes), refusal(85, ENDS_IN_KEY));
}

#[test]
fn a_key_twice_in_a_shape_is_refused() {
    let bytes = [one_function(1), field(9, 0, &[&["a", "b", "a"]])].concat();
    // 83 "a", 86 "b", 89 the second "a".
    assert_eq!(refused(&bytes), refusal(89, KEY_TWICE));
    // The same key in two shapes is two shapes.
    assert!(taken(
        &[one_function(1), field(9, 0, &[&["a"], &["a", "b"]])].concat()
    ));
}

#[test]
fn a_shape_listed_twice_is_refused() {
    let bytes = [one_function(1), field(9, 0, &[&["a", "b"], &["a", "b"]])].concat();
    // 81 the first shape, eight bytes; 89 the second.
    assert_eq!(refused(&bytes), refusal(89, SHAPE_TWICE));
    // The shape of no key, twice.
    let bytes = [one_function(1), field(9, 0, &[&[], &[]])].concat();
    assert_eq!(refused(&bytes), refusal(83, SHAPE_TWICE));
}

#[test]
fn shapes_out_of_order_are_refused() {
    let bytes = [one_function(1), field(9, 0, &[&["b", "a"], &["a", "b"]])].concat();
    assert_eq!(refused(&bytes), refusal(89, SHAPE_ORDER));
    // The same keys in another order are another shape, and in order
    // both are taken.
    assert!(taken(
        &[one_function(1), field(9, 0, &[&["a", "b"], &["b", "a"]])].concat()
    ));
}

#[test]
fn a_call_mark_that_is_neither_is_refused() {
    for more in 2..=u8::MAX {
        let bytes = [one_function(1), call(9, 3, more)].concat();
        assert_eq!(refused(&bytes), refusal(83, BAD_MARK), "{more}");
    }
}

#[test]
fn bytes_after_the_last_record_are_refused() {
    for extra in [vec![0], vec![0xFF], vec![0; 10], header(0)] {
        for good in [header(0), small_bytes()] {
            let at = good.len();
            let bytes = [good, extra.clone()].concat();
            assert_eq!(refused(&bytes), refusal(at, TRAILING));
        }
    }
}

#[test]
fn every_prefix_is_refused() {
    let mut rng = Rng(0x0123_4567_89AB_CDEF);
    let mut wholes = vec![small_bytes(), header(0), one_function(0)];
    wholes.extend((0..40).map(|_| rng.profile(false).to_bytes().unwrap()));
    for whole in wholes {
        assert!(taken(&whole));
        for len in 0..whole.len() {
            assert!(!taken(&whole[..len]), "{len} of {}", whole.len());
        }
    }
}

#[test]
fn a_profile_cut_short_says_which_record_it_ends_in() {
    let whole = small_bytes();
    // In the header: the field that is cut starts there.
    for (len, at) in [
        (0, 0),
        (7, 0),
        (9, 8),
        (11, 10),
        (43, 12),
        (47, 44),
        (55, 48),
        (59, 56),
        (63, 60),
    ] {
        assert_eq!(refused(&whole[..len]), refusal(at, ENDS_IN_HEADER), "{len}");
    }
    // In a function record and in a site record, with a count of one
    // and bytes enough for the least record.
    let lone = [one_function(1), operands(9, 4, 4)].concat();
    assert_eq!(refused(&lone[..lone.len() - 1]), refusal(81, ENDS_IN_SITE));
    // A site cut at each of its fields, behind a first site long enough
    // to carry the count of two: the field that is cut starts at 105
    // (the pc), 109 (the kind), 110 (what the site holds) or past it.
    let first = [one_function(2), field(9, 0, &[&["a-key-of-some-length"]])].concat();
    assert_eq!(first.len(), 105);
    let cuts: [(Vec<u8>, usize, usize); 13] = [
        // The pc, and the kind.
        (method(10, 1), 0, 105),
        (method(10, 1), 3, 105),
        (method(10, 1), 4, 109),
        // Operands: the left set, the right.
        (operands(10, 4, 4), 6, 110),
        (operands(10, 4, 4), 8, 112),
        // A field: its count of shapes, its mark, a shape's count of
        // keys, and the length of a key behind another (114 the first
        // key, 117 the second).
        (field(10, 0, &[&["k"]]), 5, 110),
        (field(10, 0, &[&["k"]]), 6, 111),
        (field(10, 0, &[&["k"]]), 8, 112),
        (field(10, 0, &[&["k", "m"]]), 13, 117),
        // A call: its callee, its mark.
        (call(10, 3, 1), 5, 110),
        (call(10, 3, 1), 8, 110),
        (call(10, 3, 1), 9, 114),
        // A method call: its receiver.
        (method(10, 1), 6, 110),
    ];
    for (second, keep, at) in cuts {
        assert!(taken(&[first.clone(), second.clone()].concat()));
        let cut = [first.clone(), second[..keep].to_vec()].concat();
        assert_eq!(
            refused(&cut),
            refusal(at, ENDS_IN_SITE),
            "{keep} of {second:?}"
        );
    }
    // The length of a shape's last key, cut, is the count of keys
    // running past the end: a key is its length at the least.
    let cut = [first.clone(), field(10, 0, &[&["k"]])[..10].to_vec()].concat();
    assert_eq!(refused(&cut), refusal(112, TOO_MANY_KEYS));
    // A key cut inside its own bytes says so, where they start.
    let cut = [first.clone(), field(10, 0, &[&["key"]])].concat();
    assert_eq!(refused(&cut[..cut.len() - 1]), refusal(116, ENDS_IN_KEY));
    // A function record whose own ten bytes are cut, behind sites
    // long enough to carry the count of functions.
    let behind = [
        header(2),
        function(7, 0xFF, 0, 1),
        field(9, 0, &[&["a-key-of-some-length"]]),
        vec![8, 0, 0, 0, 0xFF],
    ]
    .concat();
    let at = behind.len() - 5;
    assert_eq!(refused(&behind), refusal(at + 5, ENDS_IN_FUNCTION));
    let behind = &behind[..behind.len() - 2];
    assert_eq!(refused(behind), refusal(at, ENDS_IN_FUNCTION));
}

// ----- bytes that are not a profile -----------------------------------------

#[test]
fn a_changed_byte_is_refused_or_is_another_profile() {
    // Every other value of every byte of the small profile.
    let good = small_bytes();
    let was = small();
    let mut other_profiles = 0;
    for (at, was_there) in good.iter().enumerate() {
        for value in 0..=u8::MAX {
            if value == *was_there {
                continue;
            }
            let bytes = changed(at, value);
            if taken(&bytes) {
                assert_ne!(Profile::from_bytes(&bytes).unwrap(), was, "byte {at}");
                other_profiles += 1;
            }
        }
    }
    // The module, the measured values, the indexes, pcs, sets and
    // callees can be others; the start, the format, the flags and the
    // counts cannot.
    assert!(other_profiles > 0);
    for at in (0..12).chain(60..64) {
        for value in 0..=u8::MAX {
            assert!(value == good[at] || !taken(&changed(at, value)), "{at}");
        }
    }
}

#[test]
fn bytes_made_at_random_never_panic_the_reader() {
    let mut rng = Rng(0x2545_F491_4F6C_DD1D);
    let start = one_function(3);
    let mut taken_some = 0;
    let mut refused_for = BTreeSet::new();
    for round in 0..40_000 {
        let len = rng.below(120) as usize;
        let mut bytes: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
        // Half of them behind a header and a function, so that the
        // sites' reader is reached; small numbers are likelier there.
        if round % 2 == 0 {
            for byte in &mut bytes {
                if rng.flip() {
                    *byte %= 5;
                }
            }
            bytes = [start.clone(), bytes].concat();
        }
        match read(&bytes) {
            None => taken_some += 1,
            Some(why) => {
                refused_for.insert(why);
            }
        }
    }
    // Bytes made at random are almost never a profile, and they are
    // refused for many things, not for one.
    assert!(taken_some < 400, "{taken_some}");
    assert!(refused_for.len() >= 12, "{refused_for:?}");
}

#[test]
fn profiles_changed_at_random_never_panic_and_what_is_taken_is_canonical() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut taken_some = 0;
    let mut refused_for = BTreeSet::new();
    let rounds = 20_000;
    for round in 0..rounds {
        let good = match round % 4 {
            0 => small_bytes(),
            _ => rng.profile(round % 4 == 1).to_bytes().unwrap(),
        };
        let mut b = good.clone();
        // Up to four bytes changed, anywhere: to any value, to a small
        // one, or to a byte that lies a few places off (which is how a
        // key or a shape comes to be there twice).
        for _ in 0..1 + rng.below(4) {
            let at = rng.below(b.len() as u64) as usize;
            b[at] = match rng.below(3) {
                0 => rng.next() as u8,
                1 => rng.below(5) as u8,
                _ => b[(at + 1 + rng.below(8) as usize) % b.len()],
            };
        }
        // And, one time in four, cut short or made longer.
        match rng.below(8) {
            0 => b.truncate(rng.below(b.len() as u64) as usize),
            1 => b.extend((0..rng.below(100)).map(|_| 0)),
            _ => {}
        }
        match read(&b) {
            None => taken_some += 1,
            Some(why) => {
                refused_for.insert(why);
            }
        }
    }
    assert!(taken_some > 0 && taken_some < rounds, "{taken_some}");
    // Between them the changes reach every refusal a reader has.
    let missed: Vec<&str> = READER_REFUSES
        .into_iter()
        .filter(|why| !refused_for.contains(why))
        .collect();
    assert_eq!(missed, Vec::<&str>::new(), "{taken_some} taken");
}

#[test]
fn numbers_at_their_edges_never_panic_the_reader() {
    // Every count and length of the small profile, at the values a
    // product or a sum would overflow at: nothing is allocated for a
    // count the bytes left cannot hold.
    let edges32 = [0u32, 1, 0x7FFF_FFFF, 0x8000_0000, u32::MAX - 1, u32::MAX];
    for at in [60, 70, 127] {
        for value in edges32 {
            let mut bytes = small_bytes();
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
            assert!(!taken(&bytes) || value == 1, "{at}: {value}");
        }
    }
    let edges16 = [0u16, 1, 0x7FFF, 0x8000, u16::MAX - 1, u16::MAX];
    for at in [90, 92, 95, 97, 100] {
        for value in edges16 {
            let mut bytes = small_bytes();
            bytes[at..at + 2].copy_from_slice(&value.to_le_bytes());
            taken(&bytes);
        }
    }
    // A count of functions the whole address space could not hold,
    // with as many bytes behind it as a test may make.
    let mut bytes = header(u32::MAX);
    bytes.extend(vec![0xFF; 1 << 16]);
    assert_eq!(refused(&bytes).why, TOO_MANY_FUNCTIONS);
    let mut bytes = one_function(u32::MAX);
    bytes.extend(vec![0xFF; 1 << 16]);
    assert_eq!(refused(&bytes).why, TOO_MANY_SITES);
}

// ----- what the writer has no bytes for -------------------------------------

/// Profiles these types hold and format 1 does not, each with what
/// [`Profile::check`] says of it.
fn unwritable() -> Vec<(Profile, Refused)> {
    let one = |site: Site| profile(vec![reached(7, vec![site])]);
    let long = "k".repeat(MAX_KEY + 1);
    let bucket = |k: u8| Function {
        index: 7,
        bucket: Bucket::Samples(k),
        started: false,
        sites: Vec::new(),
    };
    vec![
        (
            profile(vec![reached(7, Vec::new()), reached(7, Vec::new())]),
            refusal(74, FUNCTION_ORDER),
        ),
        (
            profile(vec![reached(
                7,
                vec![call_site(5, Some(1), false), call_site(5, Some(1), false)],
            )]),
            refusal(84, SITE_ORDER),
        ),
        (profile(vec![bucket(32)]), refusal(68, BAD_BUCKET)),
        (profile(vec![bucket(0xFF)]), refusal(68, BAD_BUCKET)),
        (
            one(field_site(9, &[&["a"], &["b"], &["c"]], true)),
            refusal(79, THIRD_SHAPE),
        ),
        (one(field_site(9, &[], false)), refusal(79, SAW_NOTHING)),
        (
            one(Site {
                pc: 9,
                seen: Seen::Operands {
                    left: TagSet::NONE,
                    right: TagSet::NONE,
                },
            }),
            refusal(79, SAW_NOTHING),
        ),
        (one(call_site(9, None, false)), refusal(79, SAW_NOTHING)),
        (
            one(Site {
                pc: 9,
                seen: Seen::Method {
                    receiver: TagSet::NONE,
                },
            }),
            refusal(79, SAW_NOTHING),
        ),
        (
            one(field_site(9, &[&["a", "b"], &["a", "b"]], false)),
            refusal(89, SHAPE_TWICE),
        ),
        (
            one(field_site(9, &[&["a", ""]], false)),
            refusal(86, KEY_EMPTY),
        ),
        (
            one(field_site(9, &[&["a", &long]], false)),
            refusal(86, KEY_LONG),
        ),
        (
            one(field_site(9, &[&["a", "b", "a"]], false)),
            refusal(89, KEY_TWICE),
        ),
        (
            one(call_site(9, Some(u32::MAX), false)),
            refusal(79, CALLEE_IS_NONE),
        ),
    ]
}

#[test]
fn each_thing_the_format_has_no_bytes_for_is_refused_by_the_writer() {
    let cases = unwritable();
    for (profile, why) in &cases {
        assert_eq!(profile.to_bytes(), Err(*why), "{profile:?}");
    }
    // Fourteen cases and ten reasons: a bucket of 32 and one of 0xFF
    // are both no bucket, and a site of each of the four kinds that
    // saw nothing is refused for that.
    let reasons: BTreeSet<&str> = cases.iter().map(|(_, why)| why.why).collect();
    assert_eq!((cases.len(), reasons.len()), (14, 10));
    // A shape of more keys than its count holds.
    let many: Vec<String> = (0..=u16::MAX as u32).map(|i| format!("k{i}")).collect();
    let over = profile(vec![reached(
        7,
        vec![Site {
            pc: 9,
            seen: Seen::Field {
                shapes: vec![many],
                more: false,
            },
        }],
    )]);
    assert_eq!(over.to_bytes(), Err(refusal(81, COUNT_TOO_LARGE)));
    // What can be written passes, and is what the reader takes.
    assert_eq!(small().check(), Ok(()));
    assert_eq!(profile(Vec::new()).check(), Ok(()));
}

#[test]
fn the_writer_and_the_reader_refuse_the_same_things_at_the_same_bytes() {
    // Where the reader can meet what the writer refuses, its bytes
    // written by hand are refused for the same thing at the same byte.
    let long = "k".repeat(MAX_KEY + 1);
    let by_hand: [(Vec<u8>, &str); 12] = [
        (
            [header(2), function(7, 0xFF, 0, 0), function(7, 0xFF, 0, 0)].concat(),
            FUNCTION_ORDER,
        ),
        (
            [one_function(2), call(5, 1, 0), call(5, 1, 0)].concat(),
            SITE_ORDER,
        ),
        ([header(1), function(7, 32, 0, 0)].concat(), BAD_BUCKET),
        (
            [one_function(1), field(9, 1, &[&["a"], &["b"], &["c"]])].concat(),
            THIRD_SHAPE,
        ),
        ([one_function(1), field(9, 0, &[])].concat(), SAW_NOTHING),
        ([one_function(1), operands(9, 0, 0)].concat(), SAW_NOTHING),
        (
            [one_function(1), call(9, u32::MAX, 0)].concat(),
            SAW_NOTHING,
        ),
        ([one_function(1), method(9, 0)].concat(), SAW_NOTHING),
        (
            [one_function(1), field(9, 0, &[&["a", "b"], &["a", "b"]])].concat(),
            SHAPE_TWICE,
        ),
        (
            [one_function(1), field(9, 0, &[&["a", ""]])].concat(),
            KEY_EMPTY,
        ),
        (
            [one_function(1), field(9, 0, &[&["a", &long]])].concat(),
            KEY_LONG,
        ),
        (
            [one_function(1), field(9, 0, &[&["a", "b", "a"]])].concat(),
            KEY_TWICE,
        ),
    ];
    let written: Vec<Refused> = unwritable()
        .into_iter()
        .map(|(profile, _)| profile.to_bytes().unwrap_err())
        .collect();
    for (bytes, why) in by_hand {
        let read = refused(&bytes);
        assert_eq!(read.why, why);
        assert!(written.contains(&read), "{read}");
    }
}

#[test]
fn the_writer_refuses_what_it_has_no_bytes_for_and_writes_nothing() {
    // Each is refused for its own reason, at the byte the writer had
    // reached; `check` says the same; and nothing of it is written, in
    // a build with assertions and in one without.
    for (profile, why) in unwritable() {
        assert_eq!(profile.to_bytes(), Err(why), "{profile:?}");
        assert_eq!(profile.check(), Err(why), "{profile:?}");
    }
    // One such record among good ones refuses the whole profile.
    let mut whole = small();
    whole.functions[0]
        .sites
        .push(call_site(0x0102_0306, None, true));
    assert_eq!(
        whole.to_bytes(),
        Err(refusal(114, SITE_ORDER)),
        "the second site of that pc would start at byte 114"
    );
    whole.functions[0].sites.pop();
    assert_eq!(whole.to_bytes().as_deref(), Ok(small_bytes().as_slice()));
    // What the reader takes, the writer writes: nothing it reads is
    // refused on the way back.
    let read = Profile::from_bytes(&small_bytes()).unwrap();
    assert_eq!(read.check(), Ok(()));
}

#[test]
fn a_site_that_can_be_written_once_its_shape_is_dropped() {
    // A script can write an empty key and one over 4,096 bytes. The
    // writer refuses the site as it is, and takes it with that shape
    // left out and the mark set, which is what a site holds that saw
    // more than it keeps.
    let long = "k".repeat(MAX_KEY + 1);
    for bad in [&["a", ""][..], &["a", long.as_str()][..]] {
        let with = profile(vec![reached(
            7,
            vec![field_site(9, &[&["x"][..], bad], false)],
        )]);
        assert!(with.to_bytes().is_err());
        let without = profile(vec![reached(7, vec![field_site(9, &[&["x"]], true)])]);
        let bytes = [one_function(1), field(9, 1, &[&["x"]])].concat();
        assert_eq!(without.to_bytes().as_deref(), Ok(bytes.as_slice()));
    }
}

// ----- the merge ------------------------------------------------------------

/// `a` with `b` merged in.
fn merged(a: &Profile, b: &Profile) -> Profile {
    let mut out = a.clone();
    out.merge(b).unwrap();
    out
}

/// What a site that held `a` holds once one that held `b` is merged
/// in, and the other way round: the same, which is returned.
fn joined_sites(a: Seen, b: Seen) -> Seen {
    let of = |seen: Seen| profile(vec![reached(7, vec![Site { pc: 9, seen }])]);
    let one = merged(&of(a.clone()), &of(b.clone()));
    let other = merged(&of(b), &of(a));
    assert_eq!(
        one.to_bytes().unwrap(),
        other.to_bytes().unwrap(),
        "either way round"
    );
    round_trip(&one);
    let [function] = one.functions.as_slice() else {
        panic!("one function");
    };
    let [site] = function.sites.as_slice() else {
        panic!("one site");
    };
    assert_eq!((function.index, site.pc), (7, 9));
    site.seen.clone()
}

fn field_seen(shapes: &[&[&str]], more: bool) -> Seen {
    field_site(0, shapes, more).seen
}

#[test]
fn a_merge_takes_the_higher_bucket_and_either_start() {
    let function = |bucket: Bucket, started: bool| {
        profile(vec![Function {
            index: 7,
            bucket,
            started,
            sites: Vec::new(),
        }])
    };
    let buckets = [
        Bucket::Reached,
        Bucket::Samples(0),
        Bucket::Samples(4),
        Bucket::Samples(31),
    ];
    for (i, low) in buckets.iter().enumerate() {
        for high in &buckets[i..] {
            for (a, b) in [(false, false), (false, true), (true, false), (true, true)] {
                let want = function(*high, a || b);
                assert_eq!(merged(&function(*low, a), &function(*high, b)), want);
                assert_eq!(merged(&function(*high, b), &function(*low, a)), want);
            }
        }
    }
}

#[test]
fn a_merge_joins_two_functions_of_one_index_in_this_profile() {
    // The writer refuses such a profile. A merge joins the two as it
    // joins two profiles' records, and their sites with them.
    let twice = profile(vec![
        reached(7, vec![call_site(5, Some(2), false)]),
        Function {
            index: 7,
            bucket: Bucket::Samples(3),
            started: true,
            sites: vec![call_site(5, Some(1), false), call_site(6, None, true)],
        },
        reached(3, Vec::new()),
    ]);
    assert_eq!(twice.check(), Err(refusal(94, FUNCTION_ORDER)));
    let want = profile(vec![
        reached(3, Vec::new()),
        Function {
            index: 7,
            bucket: Bucket::Samples(3),
            started: true,
            sites: vec![call_site(5, Some(1), true), call_site(6, None, true)],
        },
    ]);
    let empty = profile(Vec::new());
    // In this profile, and in the one merged in.
    assert_eq!(merged(&twice, &empty), want);
    assert_eq!(merged(&empty, &twice), want);
    assert_eq!(merged(&twice, &twice), want);
    assert_eq!(want.check(), Ok(()));
}

#[test]
fn a_merge_does_not_make_writable_what_the_writer_refuses() {
    // Both profiles are to pass `check` first: a merge refuses nothing
    // but a mismatch. What the writer refuses in either is refused in
    // what they merge to.
    let good = profile(vec![reached(7, vec![field_site(9, &[&["x"]], false)])]);
    let empty_key = profile(vec![reached(7, vec![field_site(9, &[&["a", ""]], false)])]);
    let refused_for = empty_key.check().unwrap_err();
    assert_eq!(refused_for.why, KEY_EMPTY);
    for both in [merged(&good, &empty_key), merged(&empty_key, &good)] {
        assert_eq!(both.check().unwrap_err().why, KEY_EMPTY);
    }
    // Two sites of one pc in a function only one side holds are kept
    // as they are, and refused as they were.
    let two_sites = profile(vec![reached(
        4,
        vec![call_site(5, Some(1), false), call_site(5, Some(2), false)],
    )]);
    let both = merged(&good, &two_sites);
    assert_eq!(both.functions[0], two_sites.functions[0]);
    assert_eq!(both.check().unwrap_err().why, SITE_ORDER);
}

#[test]
fn a_merge_keeps_what_only_one_side_holds() {
    let a = profile(vec![
        reached(1, vec![call_site(3, Some(1), false)]),
        reached(5, vec![call_site(8, Some(2), false)]),
    ]);
    let b = profile(vec![
        reached(3, vec![call_site(3, Some(4), true)]),
        reached(5, vec![call_site(2, None, true)]),
    ]);
    let want = profile(vec![
        reached(1, vec![call_site(3, Some(1), false)]),
        reached(3, vec![call_site(3, Some(4), true)]),
        reached(
            5,
            vec![call_site(2, None, true), call_site(8, Some(2), false)],
        ),
    ]);
    assert_eq!(merged(&a, &b), want);
    assert_eq!(merged(&b, &a), want);
    // With a profile that holds nothing, it is what it was.
    let empty = profile(Vec::new());
    assert_eq!(merged(&a, &empty), a);
    assert_eq!(merged(&empty, &a), a);
}

#[test]
fn operands_and_receivers_join_by_set() {
    let int_float = TagSet::INT.join(TagSet::FLOAT);
    assert_eq!(
        joined_sites(
            Seen::Operands {
                left: TagSet::INT,
                right: TagSet::INT
            },
            Seen::Operands {
                left: TagSet::FLOAT,
                right: TagSet::NONE
            },
        ),
        Seen::Operands {
            left: int_float,
            right: TagSet::INT
        }
    );
    assert_eq!(
        joined_sites(
            Seen::Method {
                receiver: TagSet::LIST
            },
            Seen::Method {
                receiver: TagSet::STR
            },
        ),
        Seen::Method {
            receiver: TagSet::LIST.join(TagSet::STR)
        }
    );
}

#[test]
fn a_third_shape_sets_the_mark() {
    // Two shapes between them: both kept, no mark.
    assert_eq!(
        joined_sites(field_seen(&[&["b"]], false), field_seen(&[&["a"]], false)),
        field_seen(&[&["a"], &["b"]], false)
    );
    assert_eq!(
        joined_sites(
            field_seen(&[&["a"], &["b"]], false),
            field_seen(&[&["b"], &["a"]], false)
        ),
        field_seen(&[&["a"], &["b"]], false)
    );
    // Three between them: the first two in order stay, and the mark is
    // set, whichever side had which.
    let marked = field_seen(&[&["a"], &["b"]], true);
    assert_eq!(
        joined_sites(
            field_seen(&[&["a"], &["b"]], false),
            field_seen(&[&["c"]], false)
        ),
        marked
    );
    assert_eq!(
        joined_sites(
            field_seen(&[&["b"], &["c"]], false),
            field_seen(&[&["a"]], false)
        ),
        marked
    );
    assert_eq!(
        joined_sites(
            field_seen(&[&["c"], &["a"]], false),
            field_seen(&[&["b"], &["c"]], false)
        ),
        marked
    );
    // Four between them.
    assert_eq!(
        joined_sites(
            field_seen(&[&["c"], &["d"]], false),
            field_seen(&[&["b"], &["a"]], false)
        ),
        marked
    );
    // A mark either side had stays, with or without a shape.
    assert_eq!(
        joined_sites(field_seen(&[], true), field_seen(&[&["a"]], false)),
        field_seen(&[&["a"]], true)
    );
    assert_eq!(
        joined_sites(field_seen(&[], true), field_seen(&[], true)),
        field_seen(&[], true)
    );
}

#[test]
fn another_callee_sets_the_mark() {
    let call = |callee: Option<u32>, more: bool| Seen::Call { callee, more };
    // The callee both saw: kept, no mark.
    assert_eq!(
        joined_sites(call(Some(4), false), call(Some(4), false)),
        call(Some(4), false)
    );
    // Another: the lower index stays and the mark is set, whichever
    // side had which.
    assert_eq!(
        joined_sites(call(Some(4), false), call(Some(2), false)),
        call(Some(2), true)
    );
    assert_eq!(
        joined_sites(call(Some(2), false), call(Some(4), false)),
        call(Some(2), true)
    );
    // A side that saw no function of the program takes the other's,
    // and its mark stays.
    assert_eq!(
        joined_sites(call(None, true), call(Some(4), false)),
        call(Some(4), true)
    );
    assert_eq!(
        joined_sites(call(None, true), call(None, true)),
        call(None, true)
    );
    // A mark either side had stays.
    assert_eq!(
        joined_sites(call(Some(4), true), call(Some(4), false)),
        call(Some(4), true)
    );
}

#[test]
fn two_kinds_at_one_pc_are_not_one_modules_and_the_lower_kind_stays() {
    // A pc of a module is one instruction, so two profiles of one
    // module cannot hold two kinds there. Two that do still merge the
    // same either way round: the lower kind's site stays as it is.
    let kinds = [
        Seen::Operands {
            left: TagSet::INT,
            right: TagSet::INT,
        },
        field_seen(&[&["a"]], false),
        Seen::Call {
            callee: Some(1),
            more: false,
        },
        Seen::Method {
            receiver: TagSet::MAP,
        },
    ];
    for (i, low) in kinds.iter().enumerate() {
        assert_eq!(usize::from(low.kind()), i + 1);
        for high in &kinds[i + 1..] {
            assert_eq!(joined_sites(low.clone(), high.clone()), *low);
            assert_eq!(joined_sites(high.clone(), low.clone()), *low);
        }
    }
}

#[test]
fn a_mismatch_is_refused_and_changes_nothing() {
    let mine = small();
    type Change = fn(&mut Profile);
    let others: [(Mismatch, Change); 4] = [
        (Mismatch::Module, |p| p.module[31] ^= 1),
        (Mismatch::Quantum, |p| p.quantum += 1),
        (Mismatch::Window, |p| p.window += 1),
        (Mismatch::Warm, |p| p.warm += 1),
    ];
    for (why, change) in others {
        let mut other = profile(vec![reached(0, vec![call_site(0, Some(9), true)])]);
        change(&mut other);
        let mut into = mine.clone();
        assert_eq!(into.merge(&other), Err(why));
        assert_eq!(into, mine);
        assert_eq!(other.merge(&mine), Err(why));
    }
    // The first that differs is the one named.
    let mut other = mine.clone();
    other.module[0] ^= 1;
    other.quantum += 1;
    other.window += 1;
    other.warm += 1;
    assert_eq!(mine.clone().merge(&other), Err(Mismatch::Module));
    other.module = mine.module;
    assert_eq!(mine.clone().merge(&other), Err(Mismatch::Quantum));
    other.quantum = mine.quantum;
    assert_eq!(mine.clone().merge(&other), Err(Mismatch::Window));
    other.window = mine.window;
    assert_eq!(mine.clone().merge(&other), Err(Mismatch::Warm));
    other.warm = mine.warm;
    assert_eq!(mine.clone().merge(&other), Ok(()));
}

#[test]
fn a_profile_says_what_it_was_measured_with() {
    let p = small();
    assert!(p.measured_with(QUANTUM, WINDOW, WARM));
    assert!(!p.measured_with(QUANTUM + 1, WINDOW, WARM));
    assert!(!p.measured_with(QUANTUM, WINDOW + 1, WARM));
    assert!(!p.measured_with(QUANTUM, WINDOW, WARM + 1));
    assert!(!p.measured_with(WARM, WINDOW, QUANTUM));
}

#[test]
fn merging_is_commutative_associative_and_idempotent() {
    // On profiles of one module, where a pc has one kind, and on
    // profiles where it has any: the bytes agree whichever way three
    // are merged, and a profile merged in again changes nothing.
    let mut rng = Rng(0xD1B5_4A32_D192_ED03);
    let mut joined_some = 0;
    for round in 0..600 {
        let one_module = round % 2 == 0;
        let a = rng.profile(one_module);
        let b = rng.profile(one_module);
        let c = rng.profile(one_module);
        let ab = merged(&a, &b);
        let bytes = round_trip(&ab);
        joined_some +=
            usize::from(bytes != a.to_bytes().unwrap() && bytes != b.to_bytes().unwrap());

        // Commutative.
        assert_eq!(merged(&b, &a).to_bytes().unwrap(), bytes, "round {round}");
        // Associative.
        let left = merged(&ab, &c).to_bytes().unwrap();
        let right = merged(&a, &merged(&b, &c)).to_bytes().unwrap();
        assert_eq!(left, right, "round {round}");
        // Every order of the three is the same bytes.
        for [x, y, z] in [
            [&a, &c, &b],
            [&b, &a, &c],
            [&b, &c, &a],
            [&c, &a, &b],
            [&c, &b, &a],
        ] {
            assert_eq!(
                merged(&merged(x, y), z).to_bytes().unwrap(),
                left,
                "round {round}"
            );
        }
        // Idempotent: a profile with itself, and one merged in twice.
        assert_eq!(
            merged(&a, &a).to_bytes().unwrap(),
            a.to_bytes().unwrap(),
            "round {round}"
        );
        assert_eq!(merged(&ab, &b).to_bytes().unwrap(), bytes, "round {round}");
        assert_eq!(merged(&ab, &a).to_bytes().unwrap(), bytes, "round {round}");
        // A merge leaves the functions by ascending index, and what it
        // leaves is what its bytes read back as.
        assert!(ab.functions.windows(2).all(|w| w[0].index < w[1].index));
        assert_eq!(merged(&ab, &ab), Profile::from_bytes(&bytes).unwrap());
    }
    assert!(joined_some > 500, "{joined_some}");
}

#[test]
fn a_merge_through_bytes_is_the_merge() {
    // Two runs that each read the kept profile, merge and write: the
    // file is the same whichever wrote last.
    let mut rng = Rng(0x0BAD_5EED_0BAD_5EED);
    for _ in 0..100 {
        let kept = rng.profile(true);
        let run_a = rng.profile(true);
        let run_b = rng.profile(true);
        let read = || Profile::from_bytes(&kept.to_bytes().unwrap()).unwrap();
        let after = |first: &Profile, second: &Profile| {
            let mut file = read();
            file.merge(first).unwrap();
            let mut file = Profile::from_bytes(&file.to_bytes().unwrap()).unwrap();
            file.merge(second).unwrap();
            file.to_bytes().unwrap()
        };
        assert_eq!(after(&run_a, &run_b), after(&run_b, &run_a));
        // And a run merged in again leaves the file as it was.
        let once = after(&run_a, &run_b);
        let mut again = Profile::from_bytes(&once).unwrap();
        again.merge(&run_a).unwrap();
        again.merge(&run_b).unwrap();
        assert_eq!(again.to_bytes().unwrap(), once);
    }
}

// ----- what the errors say --------------------------------------------------

#[test]
fn every_refusal_says_what_and_where() {
    let said = [
        (NOT_A_PROFILE, "it does not start as a profile does"),
        (OTHER_FORMAT, "its format is not the one this reads"),
        (FLAG_SET, "a reserved flag is set"),
        (ENDS_IN_HEADER, "it ends inside its header"),
        (ENDS_IN_FUNCTION, "it ends inside a function record"),
        (ENDS_IN_SITE, "it ends inside a site record"),
        (ENDS_IN_KEY, "it ends inside a key"),
        (
            TOO_MANY_FUNCTIONS,
            "its count of functions runs past its end",
        ),
        (
            TOO_MANY_SITES,
            "a function's count of sites runs past the end",
        ),
        (TOO_MANY_KEYS, "a shape's count of keys runs past the end"),
        (
            FUNCTION_ORDER,
            "a function's index is not above the one before it",
        ),
        (SITE_ORDER, "a site's pc is not above the one before it"),
        (BAD_BUCKET, "a bucket is neither 0 to 31 nor 0xFF"),
        (BAD_STATE, "a state is neither 0 nor 1"),
        (BAD_KIND, "a site's kind is none of 1 to 4"),
        (RESERVED_BIT, "a reserved bit of a set is on"),
        (BAD_MARK, "a mark is neither 0 nor 1"),
        (THIRD_SHAPE, "a field site holds more than two shapes"),
        (SAW_NOTHING, "a site holds nothing it saw"),
        (SHAPE_TWICE, "a site lists a shape twice"),
        (SHAPE_ORDER, "a site's shapes are not in ascending order"),
        (KEY_EMPTY, "a key is empty"),
        (KEY_LONG, "a key is longer than 4,096 bytes"),
        (KEY_NOT_UTF8, "a key is not UTF-8"),
        (KEY_TWICE, "a shape holds a key twice"),
        (TRAILING, "bytes follow its last record"),
        (
            CALLEE_IS_NONE,
            "a callee is the number that says there is none",
        ),
        (COUNT_TOO_LARGE, "more records than a count holds"),
    ];
    for (i, (why, text)) in said.iter().enumerate() {
        assert_eq!(why, text);
        // No two refusals say the same thing.
        assert!(said[..i].iter().all(|(other, _)| other != why), "{why}");
    }
    let one = Refused {
        at: 68,
        why: BAD_BUCKET,
    };
    assert_eq!((one.at, one.why), (68, BAD_BUCKET));
    assert_eq!(
        one.to_string(),
        "a bucket is neither 0 to 31 nor 0xFF, at byte 68"
    );
    let _: &dyn std::error::Error = &one;

    let mismatches = [
        (Mismatch::Module, "the other profile is another module's"),
        (
            Mismatch::Quantum,
            "the other profile's samples were taken another count of steps apart",
        ),
        (
            Mismatch::Window,
            "the other profile's recordings lasted another count of steps",
        ),
        (
            Mismatch::Warm,
            "the other profile's functions turned warm at another count of samples",
        ),
    ];
    for (mismatch, text) in mismatches {
        assert_eq!(mismatch.to_string(), text);
        let _: &dyn std::error::Error = &mismatch;
    }
}
