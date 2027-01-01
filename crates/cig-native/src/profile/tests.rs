// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! The profile's tests: the layout held byte for byte to a table
//! written by hand, the one encoding, each thing the reader refuses
//! and each thing the writer refuses, with its offset, the merge and
//! its three properties, the marks and what a compiler is handed, and
//! bytes that are not a profile (formats 1 and 3, every prefix, every other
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

/// A hash of what a compiler was handed: when the profiles here were
/// last judged.
fn judged() -> [u8; 32] {
    core::array::from_fn(|i| 0x40 + i as u8)
}

/// A compiler's maker: what a profile with a mark names.
fn maker() -> [u8; 32] {
    core::array::from_fn(|i| 0xC0 + i as u8)
}

/// A header, 128 bytes, that says `functions` records follow and names
/// `maker`.
fn header_by(functions: u32, maker: [u8; 32]) -> Vec<u8> {
    let mut b = b"cigprof\0".to_vec();
    b.extend([5, 0]);
    b.extend([0, 0]);
    b.extend(module());
    b.extend(QUANTUM.to_le_bytes());
    b.extend(WINDOW.to_le_bytes());
    b.extend(WARM.to_le_bytes());
    b.extend(functions.to_le_bytes());
    b.extend(judged());
    b.extend(maker);
    b
}

/// A header, 128 bytes, that says `functions` records follow and names
/// no maker.
fn header(functions: u32) -> Vec<u8> {
    header_by(functions, [0; 32])
}

/// A function record's own 10 bytes.
fn function(index: u32, bucket: u8, state: u8, records: u32) -> Vec<u8> {
    let mut b = index.to_le_bytes().to_vec();
    b.extend([bucket, state]);
    b.extend(records.to_le_bytes());
    b
}

/// A record's first 5 bytes.
fn site(pc: u32, kind: u8) -> Vec<u8> {
    let mut b = pc.to_le_bytes().to_vec();
    b.push(kind);
    b
}

fn operands(pc: u32, left: u16, right: u16) -> Vec<u8> {
    let mut b = site(pc, 1);
    b.extend(left.to_le_bytes());
    b.extend(right.to_le_bytes());
    // Nothing of how a list lay.
    b.push(0);
    b
}

/// `record`, of operands or of a method, which says of its lists that they lay as `lists`.
fn lay(mut record: Vec<u8>, lists: u8) -> Vec<u8> {
    let last = record.last_mut().unwrap();
    *last = lists;
    record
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

fn call(pc: u32, callees: &[u32], more: u8) -> Vec<u8> {
    let mut b = site(pc, 3);
    b.extend([callees.len() as u8, more]);
    b.extend(callees.iter().flat_map(|callee| callee.to_le_bytes()));
    b
}

fn method(pc: u32, receiver: u16) -> Vec<u8> {
    let mut b = site(pc, 4);
    b.extend(receiver.to_le_bytes());
    b.push(0);
    b
}

/// A loop's record: kind 5, and its bucket.
fn loop_at(pc: u32, bucket: u8) -> Vec<u8> {
    let mut b = site(pc, 5);
    b.push(bucket);
    b
}

/// A left's record: kind 6, and its count.
fn left_at(pc: u32, count: u8) -> Vec<u8> {
    let mut b = site(pc, 6);
    b.push(count);
    b
}

/// A closed point's record: kind 7, and nothing more.
fn closed_at(pc: u32) -> Vec<u8> {
    site(pc, 7)
}

/// A header and one function, index 7, reached, with `records`
/// records: 138 bytes, so the first record starts at byte 138.
fn one_function(records: u32) -> Vec<u8> {
    [header(1), function(7, 0xFF, 0, records)].concat()
}

/// [`one_function`] under a maker, for records that are marks.
fn one_marked_function(records: u32) -> Vec<u8> {
    [header_by(1, maker()), function(7, 0xFF, 0, records)].concat()
}

// ----- profiles -------------------------------------------------------------

/// A profile of the module that names no maker: its functions are to
/// hold no mark.
fn profile(functions: Vec<Function>) -> Profile {
    Profile {
        module: module(),
        quantum: QUANTUM,
        window: WINDOW,
        warm: WARM,
        judged: judged(),
        maker: NO_MAKER,
        functions,
    }
}

/// [`profile`], under [`maker`]: one of its functions is to hold a
/// mark.
fn marked(functions: Vec<Function>) -> Profile {
    Profile {
        maker: maker(),
        ..profile(functions)
    }
}

/// What a literal below does not name: no state, no record.
fn blank() -> Function {
    Function::new(0, Bucket::Reached)
}

fn reached(index: u32, sites: Vec<Site>) -> Function {
    Function {
        index,
        sites,
        ..blank()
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

fn called(callees: &[u32], more: bool) -> Seen {
    Seen::Call {
        callees: callees.to_vec(),
        more,
    }
}

fn call_site(pc: u32, callee: Option<u32>, more: bool) -> Site {
    let seen = called(callee.as_slice(), more);
    Site { pc, seen }
}

/// A profile with a record of every kind, two functions, both buckets,
/// a state with every bit that means something and one with none, a
/// loop, a left and a closed point each beside a site and a loop and a
/// closed point alone, every field its own value and every byte of an
/// integer its own, so that a field at another's place, or in another
/// byte order, shows.
fn small() -> Profile {
    marked(vec![
        Function {
            index: 0x0A0B_0C0D,
            bucket: Bucket::Samples(5),
            settled: true,
            lost: 3,
            tried: Tried::Yes,
            sites: vec![
                Site {
                    pc: 0x0102_0304,
                    seen: Seen::Operands {
                        left: TagSet::INT.join(TagSet::LIST),
                        right: TagSet::FLOAT.join(TagSet::STR),
                        lists: Lists::FLOATS.join(Lists::BOOLS),
                    },
                },
                field_site(0x0102_0305, &[&["x"], &["x", "é"]], true),
                call_site(0x0102_0306, Some(0x4142_4344), false),
                Site {
                    pc: 0x0102_0307,
                    seen: Seen::Method {
                        receiver: TagSet::LIST.join(TagSet::CHAIN),
                        lists: Lists::VALUES.join(Lists::INTS),
                    },
                },
            ],
            loops: vec![
                Loop {
                    pc: 0x0102_0304,
                    bucket: 9,
                },
                Loop {
                    pc: 0x0102_0308,
                    bucket: 31,
                },
            ],
            left: vec![Left {
                pc: 0x0102_0306,
                count: 0xFE,
            }],
            closed: vec![0x0102_0307, 0x0102_0309],
        },
        reached(0x0A0B_0C0E, vec![call_site(0, None, true)]),
    ])
}

/// [`small`]'s bytes, a line a field: its offset, its length, and the
/// bytes that lie there. Written by hand from the module's comment.
fn small_table() -> Vec<(usize, usize, Vec<u8>)> {
    let table: [(usize, usize, &[u8]); 61] = [
        // The header.
        (0, 8, b"cigprof\0"),
        (8, 2, &[5, 0]),
        (10, 2, &[0, 0]),
        (12, 32, &module()),
        (44, 4, &[0x14, 0x13, 0x12, 0x11]),
        (48, 8, &[0x28, 0x27, 0x26, 0x25, 0x24, 0x23, 0x22, 0x21]),
        (56, 4, &[0x34, 0x33, 0x32, 0x31]),
        (60, 4, &[2, 0, 0, 0]),
        (64, 32, &judged()),
        (96, 32, &maker()),
        // The first function: 32 samples or more; settled, three builds
        // lost, and tried with the answer yes (bit 0, 3 in bits 1 and 2,
        // and 5 in bits 3 to 5); nine records.
        (128, 4, &[0x0D, 0x0C, 0x0B, 0x0A]),
        (132, 1, &[5]),
        (133, 1, &[0b10_1111]),
        (134, 4, &[9, 0, 0, 0]),
        // Operands: {int, list} is bits 2 and 5, {float, string} bits 3 and 4, and lists of floats
        // and of bools bits 2 and 3 of a byte.
        (138, 4, &[0x04, 0x03, 0x02, 0x01]),
        (142, 1, &[1]),
        (143, 2, &[0x24, 0x00]),
        (145, 2, &[0x18, 0x00]),
        (147, 1, &[0b1100]),
        // A loop at the same pc, after its site: 512 samples or more.
        (148, 4, &[0x04, 0x03, 0x02, 0x01]),
        (152, 1, &[5]),
        (153, 1, &[9]),
        // A field: two shapes and the mark. The shape that is the start
        // of the other comes first; "é" is two bytes.
        (154, 4, &[0x05, 0x03, 0x02, 0x01]),
        (158, 1, &[2]),
        (159, 1, &[2]),
        (160, 1, &[1]),
        (161, 2, &[1, 0]),
        (163, 2, &[1, 0]),
        (165, 1, b"x"),
        (166, 2, &[2, 0]),
        (168, 2, &[1, 0]),
        (170, 1, b"x"),
        (171, 2, &[2, 0]),
        (173, 2, &[0xC3, 0xA9]),
        // A call: one callee, no mark.
        (175, 4, &[0x06, 0x03, 0x02, 0x01]),
        (179, 1, &[3]),
        (180, 1, &[1]),
        (181, 1, &[0]),
        (182, 4, &[0x44, 0x43, 0x42, 0x41]),
        // The leaves at the same pc: 254 windows of them.
        (186, 4, &[0x06, 0x03, 0x02, 0x01]),
        (190, 1, &[6]),
        (191, 1, &[0xFE]),
        // A method call: {list, chain} is bits 5 and 10, and lists of values and of ints bits 0
        // and 1.
        (192, 4, &[0x07, 0x03, 0x02, 0x01]),
        (196, 1, &[4]),
        (197, 2, &[0x20, 0x04]),
        (199, 1, &[0b0011]),
        // A closed point at the same pc: its pc and its kind.
        (200, 4, &[0x07, 0x03, 0x02, 0x01]),
        (204, 1, &[7]),
        // A loop at a pc with no site: the highest bucket.
        (205, 4, &[0x08, 0x03, 0x02, 0x01]),
        (209, 1, &[5]),
        (210, 1, &[31]),
        // A closed point at a pc with no site.
        (211, 4, &[0x09, 0x03, 0x02, 0x01]),
        (215, 1, &[7]),
        // The second function: reached, no state, one record.
        (216, 4, &[0x0E, 0x0C, 0x0B, 0x0A]),
        (220, 1, &[0xFF]),
        (221, 1, &[0]),
        (222, 4, &[1, 0, 0, 0]),
        // A call that saw no function of the program, and the mark.
        (226, 4, &[0, 0, 0, 0]),
        (230, 1, &[3]),
        (231, 1, &[0]),
        (232, 1, &[1]),
    ];
    table
        .into_iter()
        .map(|(at, len, bytes)| (at, len, bytes.to_vec()))
        .collect()
}

/// [`small`]'s 233 bytes, from the table.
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
/// a fuzzer with: a record of every kind, both buckets, the highest
/// state and the lowest, two shapes, a key of 4,096 bytes, a key in
/// three-byte characters, the shape of no key, the largest index, pc
/// and callee, the lowest and the highest bucket of a loop and count of
/// leaves, and a judging of every bit.
fn edge() -> Profile {
    let long = "k".repeat(MAX_KEY);
    let wide = "\u{20AC}".repeat(100);
    Profile {
        judged: [0xFF; 32],
        ..marked(vec![
            Function {
                index: 0,
                bucket: Bucket::Reached,
                settled: true,
                lost: LOST_MOST,
                tried: Tried::Unanswered(TRIES_MOST),
                sites: vec![
                    Site {
                        pc: 0,
                        seen: Seen::Operands {
                            left: TagSet::ALL,
                            right: TagSet::NONE,
                            lists: Lists::NONE,
                        },
                    },
                    field_site(1, &[&[&long, "x"], &[&wide]], true),
                    call_site(2, None, true),
                    Site {
                        pc: u32::MAX,
                        seen: Seen::Method {
                            receiver: TagSet::ALL,
                            lists: Lists::NONE,
                        },
                    },
                ],
                loops: vec![
                    Loop { pc: 0, bucket: 0 },
                    Loop {
                        pc: u32::MAX,
                        bucket: Bucket::MOST,
                    },
                ],
                left: vec![
                    Left { pc: 0, count: 1 },
                    Left {
                        pc: u32::MAX,
                        count: u8::MAX,
                    },
                ],
                closed: vec![0, u32::MAX],
            },
            Function {
                index: u32::MAX,
                bucket: Bucket::Samples(Bucket::MOST),
                sites: vec![
                    field_site(0, &[&[], &["a", "b", "c"]], false),
                    call_site(1, Some(u32::MAX - 1), false),
                ],
                ..blank()
            },
        ])
    }
}

/// A second profile of [`small`]'s module, measured alike, of the same
/// maker and never judged: at the pcs they share it saw other tags, a
/// third shape and another callee, more samples at one loop and fewer
/// at the other, fewer leaves, and another closed point.
fn small_again() -> Profile {
    Profile {
        judged: NOT_JUDGED,
        ..marked(vec![
            reached(
                1,
                vec![Site {
                    pc: 0,
                    seen: Seen::Method {
                        receiver: TagSet::STR,
                        lists: Lists::NONE,
                    },
                }],
            ),
            Function {
                index: 0x0A0B_0C0D,
                bucket: Bucket::Samples(7),
                lost: 1,
                sites: vec![
                    Site {
                        pc: 0x0102_0304,
                        seen: Seen::Operands {
                            left: TagSet::FLOAT,
                            right: TagSet::INT,
                            lists: Lists::NONE,
                        },
                    },
                    field_site(0x0102_0305, &[&["y"]], false),
                    Site {
                        pc: 0x0102_0306,
                        seen: called(&[1, 2, 3, 4], false),
                    },
                    Site {
                        pc: 0x0102_0307,
                        seen: Seen::Method {
                            receiver: TagSet::MAP,
                            lists: Lists::NONE,
                        },
                    },
                ],
                loops: vec![
                    Loop {
                        pc: 0x0102_0304,
                        bucket: 12,
                    },
                    Loop {
                        pc: 0x0102_0308,
                        bucket: 2,
                    },
                ],
                left: vec![Left {
                    pc: 0x0102_0306,
                    count: 2,
                }],
                closed: vec![0x0102_0306],
                ..blank()
            },
        ])
    }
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
/// the same bytes, as long as the profile says it is. What it refuses,
/// it refuses inside the bytes or at their end.
fn read(bytes: &[u8]) -> Option<&'static str> {
    match Profile::from_bytes(bytes) {
        Ok(profile) => {
            assert_eq!(profile.check(), Ok(()));
            assert_eq!(profile.to_bytes().unwrap(), bytes, "read, then written");
            assert_eq!(profile.encoded_len(), bytes.len());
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
const READER_REFUSES: [&str; 34] = [
    NOT_A_PROFILE,
    OTHER_FORMAT,
    FLAG_SET,
    ENDS_IN_HEADER,
    ENDS_IN_FUNCTION,
    ENDS_IN_RECORD,
    ENDS_IN_KEY,
    TOO_MANY_FUNCTIONS,
    TOO_MANY_RECORDS,
    TOO_MANY_KEYS,
    FUNCTION_ORDER,
    RECORD_ORDER,
    TWO_SITES,
    BAD_BUCKET,
    BAD_STATE,
    BAD_TRIED,
    BAD_KIND,
    RESERVED_BIT,
    BAD_MARK,
    THIRD_SHAPE,
    FIFTH_CALLEE,
    SAW_NOTHING,
    SHAPE_TWICE,
    SHAPE_ORDER,
    CALLEE_TWICE,
    CALLEE_ORDER,
    KEY_EMPTY,
    KEY_LONG,
    KEY_NOT_UTF8,
    KEY_TWICE,
    BAD_LOOP,
    LEFT_NOTHING,
    TRAILING,
    MAKER_OF_NOTHING,
];

/// A profile and its bytes, there and back.
fn round_trip(profile: &Profile) -> Vec<u8> {
    let bytes = profile.to_bytes().unwrap();
    let read = Profile::from_bytes(&bytes).unwrap();
    assert_eq!(read.to_bytes().unwrap(), bytes, "read, then written");
    assert_eq!(profile.encoded_len(), bytes.len());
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
                    lists: Lists::NONE,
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
                let mut callees: Vec<u32> = Vec::new();
                for _ in 0..self.below(MAX_CALLEES as u64 + 1) {
                    let callee = self.below(6) as u32;
                    if !callees.contains(&callee) {
                        callees.push(callee);
                    }
                }
                let more = callees.is_empty() || self.flip();
                Seen::Call { callees, more }
            }
            _ => Seen::Method {
                receiver: self.seen_set(),
                lists: Lists::NONE,
            },
        }
    }

    /// A profile of up to six functions of up to eight pcs, in no
    /// order, over few enough indexes, pcs, shapes and callees that two
    /// of them share many. A pc has a site or none, and beside it or
    /// alone, now and then, a loop, a left and a closed point; one
    /// function in three holds no mark at all, so that some profiles
    /// hold none and some one. With `one_module` a pc of a function
    /// has the same kind of site in every profile made, as it has in a
    /// module. A profile that holds a mark names [`maker`], and one
    /// that holds none names none.
    fn profile(&mut self, one_module: bool) -> Profile {
        let mut functions = Vec::new();
        for index in 0..6u32 {
            if self.below(3) == 0 {
                continue;
            }
            let marks = self.below(3) != 0;
            let mut function = Function {
                index,
                bucket: match self.below(5) {
                    0 => Bucket::Reached,
                    _ => Bucket::Samples(self.below(32) as u8),
                },
                settled: self.flip(),
                lost: match marks {
                    true => self.below(4) as u8,
                    false => 0,
                },
                tried: match (marks, self.below(6)) {
                    (false, _) | (true, 0) => Tried::Never,
                    (true, 4) => Tried::No,
                    (true, 5) => Tried::Yes,
                    (true, runs) => Tried::Unanswered(runs as u8),
                },
                ..blank()
            };
            for pc in 0..8u32 {
                if self.flip() {
                    let kind = if one_module {
                        1 + ((index * 3 + pc) % 4) as u8
                    } else {
                        1 + self.below(4) as u8
                    };
                    function.sites.push(Site {
                        pc,
                        seen: self.seen(kind),
                    });
                }
                if self.below(4) == 0 {
                    function.loops.push(Loop {
                        pc,
                        bucket: self.below(32) as u8,
                    });
                }
                if marks && self.below(6) == 0 {
                    function.left.push(Left {
                        pc,
                        count: 1 + self.below(255) as u8,
                    });
                }
                if marks && self.below(6) == 0 {
                    function.closed.push(pc);
                }
            }
            self.shuffle(&mut function.sites);
            self.shuffle(&mut function.loops);
            self.shuffle(&mut function.left);
            self.shuffle(&mut function.closed);
            functions.push(function);
        }
        self.shuffle(&mut functions);
        // Never judged, judged as most here are, or judged otherwise.
        let judged = match self.below(4) {
            0 => NOT_JUDGED,
            1 => [0x11; 32],
            _ => judged(),
        };
        let named = functions.iter().any(Function::marked);
        Profile {
            judged,
            maker: if named { maker() } else { NO_MAKER },
            ..profile(functions)
        }
    }
}

// ----- the layout -----------------------------------------------------------

#[test]
fn the_constants_are_the_layout() {
    assert_eq!(&MAGIC, b"cigprof\0");
    assert_eq!(FORMAT, 5);
    assert_eq!((HEADER_LEN, MAX_KEY, MAX_SHAPES), (128, 4096, 2));
    assert_eq!((Bucket::MOST, LOST_MOST, LEFT_WINDOW), (31, 3, 64));
    assert_eq!(TRIES_MOST, 3);
    assert_eq!((NO_MAKER, NOT_JUDGED), ([0; 32], [0; 32]));
    assert_eq!(header(0).len(), HEADER_LEN);
    // A state's six bits: settled, a count of up to three, and a trial's
    // stage in three bits.
    assert_eq!((STATE_SETTLED, STATE_LOST_SHIFT, STATE_KNOWN), (1, 1, 63));
    assert_eq!((STATE_TRIED_SHIFT, STATE_TRIED_BITS), (3, 7));
    // The least a record takes: what a count is held to.
    assert_eq!(function(0, 0, 0, 0).len(), FUNCTION_LEAST);
    assert_eq!(closed_at(0).len(), RECORD_LEAST);
    for longer in [
        method(0, 0),
        field(0, 1, &[]),
        operands(0, 0, 0),
        call(0, &[], 0),
        loop_at(0, 0),
        left_at(0, 1),
    ] {
        assert!(longer.len() > RECORD_LEAST);
    }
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
    assert_eq!(next, 233);
    assert_eq!(bytes.len(), 233);
    assert_eq!(small().encoded_len(), 233);
    assert_eq!(Profile::from_bytes(&bytes), Ok(small()));
    assert_eq!(Profile::from_bytes(&small_bytes()), Ok(small()));
}

#[test]
fn the_parts_written_by_hand_are_the_writers() {
    // The helpers the refusals below are built with say what the writer
    // says, for a profile both can make.
    let by_hand = [
        header_by(2, maker()),
        function(0x0A0B_0C0D, 5, 0b10_1111, 9),
        lay(operands(0x0102_0304, 0x0024, 0x0018), 0b1100),
        loop_at(0x0102_0304, 9),
        field(0x0102_0305, 1, &[&["x"], &["x", "é"]]),
        call(0x0102_0306, &[0x4142_4344], 0),
        left_at(0x0102_0306, 0xFE),
        lay(method(0x0102_0307, 0x0420), 0b0011),
        closed_at(0x0102_0307),
        loop_at(0x0102_0308, 31),
        closed_at(0x0102_0309),
        function(0x0A0B_0C0E, 0xFF, 0, 1),
        call(0, &[], 1),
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
        assert_eq!(bytes.len(), 128);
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
    // A run that records from its first instruction to its last takes
    // no sample and is no kept file's: its functions are reached, with
    // no state, and its header names no judging and no maker.
    let mut export = Profile::new(module(), 0, 0, 0);
    export.functions = vec![reached(0, vec![call_site(3, Some(1), false)])];
    let bytes = round_trip(&export);
    assert_eq!((bytes[132], bytes[133]), (0xFF, 0));
    assert_eq!(bytes[64..128], [0; 64]);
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
        settled: true,
        sites: Vec::new(),
        ..blank()
    }]);
    let bytes = [header(1), function(3, 0, 1, 0)].concat();
    assert_eq!(one.to_bytes().unwrap(), bytes);
    assert_eq!(Profile::from_bytes(&bytes), Ok(one));
}

#[test]
fn every_kind_every_bucket_and_every_state_read_back() {
    // Reached and each of the 32 counts, each with each of the 48
    // states (settled or not, 0 to 3 builds lost, and each of a trial's
    // six stages), and a record of every kind in each: the seven sites a
    // kind can be, and a loop, a left and a closed point beside a site
    // and alone.
    let mut buckets = vec![Bucket::Reached];
    buckets.extend((0..=Bucket::MOST).map(Bucket::Samples));
    let stages = [
        Tried::Never,
        Tried::Unanswered(1),
        Tried::Unanswered(2),
        Tried::Unanswered(3),
        Tried::No,
        Tried::Yes,
    ];
    let mut functions = Vec::new();
    for (i, bucket) in buckets.iter().enumerate() {
        for state in 0..48u8 {
            let settled = state & 1 == 1;
            let index = i as u32 * 48 + u32::from(state);
            functions.push(Function {
                index,
                bucket: *bucket,
                settled,
                lost: (state >> 1) & 3,
                tried: stages[usize::from(state >> 3)],
                sites: vec![
                    Site {
                        pc: 0,
                        seen: Seen::Operands {
                            left: TagSet::of((index % 11) as u8).unwrap(),
                            right: TagSet::NONE,
                            lists: Lists::NONE,
                        },
                    },
                    field_site(1, &[&[]], false),
                    field_site(2, &[], true),
                    field_site(3, &[&["a", "b"], &["b", "a"]], settled),
                    call_site(4, Some(index), settled),
                    call_site(5, None, true),
                    Site {
                        pc: 6,
                        seen: Seen::Method {
                            receiver: TagSet::ALL,
                            lists: Lists::NONE,
                        },
                    },
                ],
                loops: vec![
                    Loop {
                        pc: 0,
                        bucket: (index % 32) as u8,
                    },
                    Loop { pc: 7, bucket: 0 },
                ],
                left: vec![
                    Left {
                        pc: 4,
                        count: 1 + (index % 255) as u8,
                    },
                    Left { pc: 8, count: 255 },
                ],
                closed: vec![6, 9],
            });
        }
    }
    let whole = marked(functions);
    assert_eq!(whole.functions.len(), 33 * 48);
    let bytes = round_trip(&whole);
    assert_eq!(Profile::from_bytes(&bytes), Ok(whole));
    // The bucket's byte is its exponent, and 0xFF for reached; the
    // state's is settled in bit 0 and the lost builds above it.
    assert_eq!((bytes[132], bytes[133]), (0xFF, 0));
    let ends: Vec<u8> = (0..=31).collect();
    for k in ends {
        let one = profile(vec![Function {
            index: 0,
            bucket: Bucket::Samples(k),
            ..blank()
        }]);
        assert_eq!(one.to_bytes().unwrap()[132], k);
    }
    for (settled, lost, state) in [
        (false, 0, 0),
        (true, 0, 1),
        (false, 1, 2),
        (true, 1, 3),
        (false, 2, 4),
        (true, 2, 5),
        (false, 3, 6),
        (true, 3, 7),
    ] {
        let one = Function {
            settled,
            lost,
            ..blank()
        };
        // A lost build is a mark, and a mark has a maker.
        let one = match lost {
            0 => profile(vec![one]),
            _ => marked(vec![one]),
        };
        let bytes = one.to_bytes().unwrap();
        assert_eq!(bytes[133], state);
        assert_eq!(Profile::from_bytes(&bytes), Ok(one));
    }
}

#[test]
fn a_loop_a_left_and_a_closed_point_are_six_six_and_five_bytes() {
    // Each alone in a function, at pc 9: the record starts at byte 138.
    let a_loop = profile(vec![Function {
        index: 7,
        loops: vec![Loop { pc: 9, bucket: 17 }],
        ..blank()
    }]);
    let by_hand = [one_function(1), loop_at(9, 17)].concat();
    assert_eq!(by_hand.len(), 144);
    assert_eq!(a_loop.to_bytes().unwrap(), by_hand);
    assert_eq!(Profile::from_bytes(&by_hand), Ok(a_loop));

    let a_left = marked(vec![Function {
        index: 7,
        left: vec![Left { pc: 9, count: 200 }],
        ..blank()
    }]);
    let by_hand = [one_marked_function(1), left_at(9, 200)].concat();
    assert_eq!(by_hand.len(), 144);
    assert_eq!(a_left.to_bytes().unwrap(), by_hand);
    assert_eq!(Profile::from_bytes(&by_hand), Ok(a_left));

    let a_closed = marked(vec![Function {
        index: 7,
        closed: vec![9],
        ..blank()
    }]);
    let by_hand = [one_marked_function(1), closed_at(9)].concat();
    assert_eq!(by_hand.len(), 143);
    assert_eq!(a_closed.to_bytes().unwrap(), by_hand);
    assert_eq!(Profile::from_bytes(&by_hand), Ok(a_closed));

    // Every bucket a loop holds and every count of leaves, there and
    // back as the byte it is.
    for bucket in 0..=Bucket::MOST {
        let bytes = [one_function(1), loop_at(9, bucket)].concat();
        let read = Profile::from_bytes(&bytes).unwrap();
        assert_eq!(read.functions[0].loops, [Loop { pc: 9, bucket }]);
        assert_eq!(read.to_bytes().unwrap(), bytes);
    }
    for count in 1..=u8::MAX {
        let bytes = [one_marked_function(1), left_at(9, count)].concat();
        let read = Profile::from_bytes(&bytes).unwrap();
        assert_eq!(read.functions[0].left, [Left { pc: 9, count }]);
        assert_eq!(read.to_bytes().unwrap(), bytes);
    }
}

#[test]
fn a_pcs_records_lie_by_kind_and_stand_beside_its_site_or_alone() {
    // All four at one pc, for each kind of site: the site, then the
    // loop, the left and the closed point.
    let sites: [(Vec<u8>, Seen); 4] = [
        (
            operands(9, 4, 4),
            Seen::Operands {
                left: TagSet::INT,
                right: TagSet::INT,
                lists: Lists::NONE,
            },
        ),
        (field(9, 1, &[]), field_seen(&[], true)),
        (call(9, &[3], 0), called(&[3], false)),
        (
            method(9, 4),
            Seen::Method {
                receiver: TagSet::INT,
                lists: Lists::NONE,
            },
        ),
    ];
    for (bytes, seen) in sites {
        let by_hand = [
            one_marked_function(4),
            bytes,
            loop_at(9, 3),
            left_at(9, 2),
            closed_at(9),
        ]
        .concat();
        let want = marked(vec![Function {
            index: 7,
            sites: vec![Site { pc: 9, seen }],
            loops: vec![Loop { pc: 9, bucket: 3 }],
            left: vec![Left { pc: 9, count: 2 }],
            closed: vec![9],
            ..blank()
        }]);
        assert_eq!(Profile::from_bytes(&by_hand).as_ref(), Ok(&want));
        assert_eq!(want.to_bytes().unwrap(), by_hand);
    }
    // And the three with no site there, at pc 0 and at the largest.
    for pc in [0, u32::MAX] {
        let by_hand = [
            one_marked_function(3),
            loop_at(pc, 3),
            left_at(pc, 2),
            closed_at(pc),
        ]
        .concat();
        let want = marked(vec![Function {
            index: 7,
            loops: vec![Loop { pc, bucket: 3 }],
            left: vec![Left { pc, count: 2 }],
            closed: vec![pc],
            ..blank()
        }]);
        assert_eq!(Profile::from_bytes(&by_hand).as_ref(), Ok(&want));
        assert_eq!(want.to_bytes().unwrap(), by_hand);
    }
}

#[test]
fn the_judging_and_the_maker_read_back() {
    // Bytes 64 to 95 and 96 to 127. A judging is a hash: any 32 bytes
    // are one, and zeros say there was none.
    let mut one_bit = NOT_JUDGED;
    one_bit[31] = 0x80;
    for judged in [NOT_JUDGED, judged(), [0xFF; 32], one_bit, maker()] {
        let one = Profile { judged, ..small() };
        let bytes = round_trip(&one);
        assert_eq!(bytes[64..96], judged);
        assert_eq!(bytes[96..128], maker());
        assert_eq!(Profile::from_bytes(&bytes), Ok(one));
    }
    // A profile with no function may have been judged: it was handed
    // over as it is.
    let empty = profile(Vec::new());
    assert_eq!(round_trip(&empty)[64..96], judged());
    // Any maker, over a mark; and zeros, over a mark or over none.
    for byte in 0..32 {
        let mut named = small();
        named.maker = [0; 32];
        named.maker[byte] = 1;
        let bytes = round_trip(&named);
        assert_eq!(Profile::from_bytes(&bytes), Ok(named));
    }
    let mut unnamed = small();
    unnamed.maker = NO_MAKER;
    assert!(unnamed.marked());
    let bytes = round_trip(&unnamed);
    assert_eq!(bytes[96..128], [0; 32]);
    assert_eq!(Profile::from_bytes(&bytes), Ok(unnamed));
}

#[test]
fn a_count_of_leaves_is_kept_in_windows_of_64() {
    assert_eq!(Left::count_of(0), None);
    assert_eq!(Left::count_of(63), None);
    assert_eq!(Left::count_of(64), Some(1));
    assert_eq!(Left::count_of(127), Some(1));
    assert_eq!(Left::count_of(128), Some(2));
    assert_eq!(Left::count_of(255 * 64 - 1), Some(254));
    assert_eq!(Left::count_of(255 * 64), Some(255));
    assert_eq!(Left::count_of(256 * 64), Some(255));
    assert_eq!(Left::count_of(u64::MAX), Some(255));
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
                        lists: Lists::NONE,
                    },
                },
                Site {
                    pc: 1,
                    seen: Seen::Method {
                        receiver,
                        lists: Lists::NONE,
                    },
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
            settled: true,
            sites: Vec::new(),
            ..blank()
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
    // 0xFF, at byte 133).
    let mut claims = header(400);
    claims.extend(vec![0xFF; 4000]);
    assert_eq!(refused(&claims), refusal(133, BAD_STATE));
}

#[test]
fn a_key_is_one_to_4096_bytes() {
    // 4,096 bytes are taken, and one more is refused, where the key's
    // length lies: byte 143 is the count of shapes, 145 the count of
    // keys, 147 the key's length.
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
            Some(why) => assert_eq!(refused(&bytes), refusal(147, why), "{len}"),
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
    assert_eq!(small_seed.len(), 233);
    assert!(taken(&small_seed) && taken(&edge_seed));
    assert_eq!(Profile::from_bytes(&edge_seed), Ok(edge()));
    // Two end to end are refused where the second starts, which is
    // how the target finds it; each half is a profile, and they merge.
    assert_eq!(refused(&two), refusal(233, TRAILING));
    let (first, second) = two.split_at(233);
    let first = Profile::from_bytes(first).unwrap();
    let second = Profile::from_bytes(second).unwrap();
    assert_eq!(second, small_again());
    let both = merged(&first, &second);
    assert_eq!(both.to_bytes(), merged(&second, &first).to_bytes());
    // The merge of the two meets the three rules that choose by order,
    // and every join that is a maximum or a union.
    let sites = &both.functions[1].sites;
    assert_eq!(both.functions[1].index, 0x0A0B_0C0D);
    // One was judged and the other was not: as one, they are not.
    assert_eq!(both.judged, NOT_JUDGED);
    assert_eq!(both.maker, maker());
    assert_eq!(
        (both.functions[1].bucket, both.functions[1].settled),
        (Bucket::Samples(7), true)
    );
    assert_eq!(both.functions[1].lost, 3);
    assert_eq!(both.functions[1].tried, Tried::Yes);
    assert_eq!(
        both.functions[1].loops,
        [
            Loop {
                pc: 0x0102_0304,
                bucket: 12
            },
            Loop {
                pc: 0x0102_0308,
                bucket: 31
            }
        ]
    );
    assert_eq!(
        both.functions[1].left,
        [Left {
            pc: 0x0102_0306,
            count: 0xFE
        }]
    );
    assert_eq!(
        both.functions[1].closed,
        [0x0102_0306, 0x0102_0307, 0x0102_0309]
    );
    assert_eq!(sites[1].seen, field_seen(&[&["x"], &["x", "é"]], true));
    assert_eq!(sites[2].seen, called(&[1, 2, 3, 4], true),);
}

// ----- the order ------------------------------------------------------------

#[test]
fn a_profile_built_in_any_order_writes_the_same_bytes() {
    let sorted = small();
    let bytes = sorted.to_bytes().unwrap();
    // Everything backwards: the functions, each one's records of each
    // kind, each field's shapes.
    let mut backwards = sorted.clone();
    backwards.functions.reverse();
    for function in &mut backwards.functions {
        function.sites.reverse();
        function.loops.reverse();
        function.left.reverse();
        function.closed.reverse();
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
            rng.shuffle(&mut function.loops);
            rng.shuffle(&mut function.left);
            rng.shuffle(&mut function.closed);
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
            assert!(function.loops.windows(2).all(|w| w[0].pc < w[1].pc));
            assert!(function.left.windows(2).all(|w| w[0].pc < w[1].pc));
            assert!(function.closed.windows(2).all(|w| w[0] < w[1]));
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
    for format in [0u16, 1, 2, 3, 4, 6, 0x0200, 0x0500, 0x0505, u16::MAX] {
        let mut bytes = small_bytes();
        bytes[8..10].copy_from_slice(&format.to_le_bytes());
        assert_eq!(refused(&bytes), refusal(8, OTHER_FORMAT));
    }
}

/// How a list lay is a byte behind a site's sets: each of the four ways and any of them together
/// where there was a list. It's refused with another bit on, and where there was no list to lie.
#[test]
fn how_the_lists_lay_is_a_byte_that_only_a_list_can_have() {
    for bits in 0..=u8::MAX {
        for (kind, set) in [
            (1, TagSet::LIST),
            (1, TagSet::INT),
            (4, TagSet::LIST),
            (4, TagSet::MAP),
        ] {
            let mut bytes = match kind {
                1 => [one_function(1), operands(9, set.bits(), TagSet::INT.bits())].concat(),
                _ => [one_function(1), method(9, set.bits())].concat(),
            };
            let at = bytes.len() - 1;
            bytes[at] = bits;
            let want = match (Lists::from_bits(bits), set == TagSet::LIST) {
                (None, _) => Err(refusal(at, RESERVED_WAY)),
                (Some(lists), false) if !lists.is_empty() => Err(refusal(at, NO_LIST)),
                (Some(lists), _) => Ok(lists),
            };
            let read = Profile::from_bytes(&bytes);
            let said = read.map(|profile| match profile.functions[0].sites[0].seen {
                Seen::Operands { lists, .. } | Seen::Method { lists, .. } => {
                    assert_eq!(profile.to_bytes().as_deref(), Ok(&bytes[..]));
                    lists
                }
                _ => panic!("another site"),
            });
            assert_eq!(said, want, "{bits:#x} of {set}");
        }
    }
    // The writer refuses it as the reader does, at the same byte.
    let (left, right) = (TagSet::INT, TagSet::NONE);
    let lists = Lists::INTS;
    let sites = [
        (147, Seen::Operands { left, right, lists }),
        (
            145,
            Seen::Method {
                receiver: TagSet::MAP,
                lists,
            },
        ),
    ];
    for (at, seen) in sites {
        let one = profile(vec![reached(7, vec![Site { pc: 9, seen }])]);
        assert_eq!(one.to_bytes(), Err(refusal(at, NO_LIST)));
    }
    // Two profiles of one module have between them what either had.
    let of = |lists| {
        let left = TagSet::LIST;
        let seen = Seen::Operands { left, right, lists };
        profile(vec![reached(7, vec![Site { pc: 9, seen }])])
    };
    let mut both = of(Lists::INTS);
    both.merge(&of(Lists::VALUES)).unwrap();
    assert_eq!(both, of(Lists::INTS.join(Lists::VALUES)));
}

/// Format 4 is this one without a word of how a list lay. It's refused by its number, so nobody
/// takes what it doesn't say for "as values", and the script's next runs write another.
#[test]
fn format_4_is_refused_by_its_number() {
    let mut four = small_bytes();
    four[8..10].copy_from_slice(&[4, 0]);
    assert_eq!(refused(&four), refusal(8, OTHER_FORMAT));
    // And so is what it wrote: no byte behind the sets.
    four.remove(199);
    four.remove(147);
    assert_eq!(refused(&four), refusal(8, OTHER_FORMAT));
}

#[test]
fn format_1_is_refused_by_its_number() {
    // A profile as format 1 wrote it, by hand from that format's
    // layout: a header of 64 bytes, a function that was started (state
    // 1) and one operand site. Nothing of it is read past the number.
    let mut one = b"cigprof\0".to_vec();
    one.extend([1, 0]);
    one.extend([0, 0]);
    one.extend(module());
    one.extend(QUANTUM.to_le_bytes());
    one.extend(WINDOW.to_le_bytes());
    one.extend(WARM.to_le_bytes());
    one.extend(1u32.to_le_bytes());
    assert_eq!(one.len(), 64);
    one.extend(function(7, 0xFF, 1, 1));
    one.extend(operands(9, 4, 4));
    assert_eq!(refused(&one), refusal(8, OTHER_FORMAT));
    // An empty one, which is format 1's whole header, and one cut
    // inside it.
    assert_eq!(refused(&one[..64]), refusal(8, OTHER_FORMAT));
    assert_eq!(refused(&one[..10]), refusal(8, OTHER_FORMAT));
    // Under this format's number the same bytes are no profile either:
    // what follows byte 63 is then the header's, not a function's.
    one[8] = 3;
    assert!(!taken(&one));
    assert!(!taken(&one[..64]));
}

#[test]
fn a_maker_over_no_mark_is_refused() {
    // The small profile's maker, over a profile with no mark: refused
    // where the maker lies, whatever byte of it is not zero.
    let unmarked = [one_function(2), operands(9, 4, 4), loop_at(9, 3)].concat();
    assert!(taken(&unmarked));
    for at in 96..128 {
        let mut bytes = unmarked.clone();
        bytes[at] = 1;
        assert_eq!(refused(&bytes), refusal(96, MAKER_OF_NOTHING), "{at}");
    }
    // A profile with no function at all.
    assert_eq!(
        refused(&header_by(0, maker())),
        refusal(96, MAKER_OF_NOTHING)
    );
    // Each kind of mark is one: a lost build, a left, a closed point.
    for marked in [
        [header_by(1, maker()), function(7, 0xFF, 2, 0)].concat(),
        [one_marked_function(1), left_at(9, 1)].concat(),
        [one_marked_function(1), closed_at(9)].concat(),
    ] {
        assert!(taken(&marked));
    }
    // What is of the bytecode is none: settled, a bucket, a site, a loop.
    let settled = [
        header_by(1, maker()),
        function(7, 5, 1, 2),
        operands(9, 4, 4),
        loop_at(9, 3),
    ]
    .concat();
    assert_eq!(refused(&settled), refusal(96, MAKER_OF_NOTHING));
    // And it is the last thing looked at: bytes that are wrong
    // otherwise are refused for that.
    let mut both = settled.clone();
    both.push(0);
    assert_eq!(refused(&both).why, TRAILING);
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
    assert_eq!(refused(&bytes), refusal(138, FUNCTION_ORDER));
    // In order, they are taken.
    let bytes = [header(2), function(7, 0xFF, 0, 0), function(8, 0xFF, 0, 0)].concat();
    assert!(taken(&bytes));
}

#[test]
fn a_function_listed_twice_is_refused() {
    let bytes = [header(2), function(7, 0xFF, 0, 0), function(7, 3, 1, 0)].concat();
    assert_eq!(refused(&bytes), refusal(138, FUNCTION_ORDER));
    // Function 0 twice: the first record is held to none before it.
    let bytes = [header(2), function(0, 0xFF, 0, 0), function(0, 0xFF, 0, 0)].concat();
    assert_eq!(refused(&bytes), refusal(138, FUNCTION_ORDER));
}

#[test]
fn a_bucket_that_is_no_bucket_is_refused() {
    for bucket in 0..=u8::MAX {
        let bytes = changed(132, bucket);
        if bucket <= 31 || bucket == 0xFF {
            assert!(taken(&bytes), "{bucket}");
        } else {
            assert_eq!(refused(&bytes), refusal(132, BAD_BUCKET), "{bucket}");
        }
    }
}

#[test]
fn a_state_that_is_no_state_is_refused() {
    for state in 0..=u8::MAX {
        let bytes = changed(133, state);
        // Bit 0, the two bits of the lost builds, and a trial's stage in
        // the three above them, 0 to 5: any of the 48. The two stages
        // that are none are refused as that, and a bit above them as a
        // reserved one, which is looked at first.
        let stage = (state >> 3) & 7;
        if state >= 64 {
            assert_eq!(refused(&bytes), refusal(133, BAD_STATE), "{state}");
        } else if stage > 5 {
            assert_eq!(refused(&bytes), refusal(133, BAD_TRIED), "{state}");
        } else {
            assert!(taken(&bytes), "{state}");
            // And it is the state the reader gives back: a function
            // that was tried reads as tried at that stage.
            let read = Profile::from_bytes(&bytes).unwrap();
            let function = &read.functions[0];
            assert_eq!(
                (function.settled, function.lost, function.tried.bits()),
                (state & 1 == 1, (state >> 1) & 3, Some(stage)),
                "{state}"
            );
        }
    }
}

#[test]
fn a_trial_has_six_stages_in_the_order_a_merge_takes() {
    let stages = [
        Tried::Never,
        Tried::Unanswered(1),
        Tried::Unanswered(2),
        Tried::Unanswered(3),
        Tried::No,
        Tried::Yes,
    ];
    // Each has its own three bits, 0 to 5, and reads back from them.
    for (bits, stage) in stages.iter().enumerate() {
        assert_eq!(stage.bits(), Some(bits as u8), "{stage:?}");
        assert_eq!(Tried::of_bits(bits as u8), Some(*stage));
    }
    assert_eq!((Tried::of_bits(6), Tried::of_bits(7)), (None, None));
    // A count of no runs, or of more than three, has no bits.
    assert_eq!(Tried::Unanswered(0).bits(), None);
    assert_eq!(Tried::Unanswered(TRIES_MOST + 1).bits(), None);
    // Later is greater, and nothing is tried before it is.
    assert!(stages.windows(2).all(|pair| pair[0] < pair[1]));
    assert_eq!(Tried::default(), Tried::Never);
    // The answer: yes, no, and no after three runs that had none.
    let answers: Vec<Option<bool>> = stages.iter().map(|stage| stage.answer()).collect();
    assert_eq!(
        answers,
        [None, None, None, Some(false), Some(false), Some(true)]
    );
    // One more run without an answer counts to three and no further,
    // and changes no answer.
    let next: Vec<Tried> = stages
        .iter()
        .map(|stage| stage.unanswered_once_more())
        .collect();
    assert_eq!(
        next,
        [
            Tried::Unanswered(1),
            Tried::Unanswered(2),
            Tried::Unanswered(3),
            Tried::Unanswered(3),
            Tried::No,
            Tried::Yes
        ]
    );
}

#[test]
fn a_trial_is_a_mark_of_one_maker() {
    for stage in [Tried::Unanswered(1), Tried::No, Tried::Yes] {
        let function = Function {
            index: 7,
            tried: stage,
            ..blank()
        };
        assert!(function.marked(), "{stage:?}");
        // So it is written under a maker, and a maker may be named
        // over it alone.
        let kept = marked(vec![function.clone()]);
        let bytes = round_trip(&kept);
        assert_eq!(Profile::from_bytes(&bytes), Ok(kept.clone()));
        assert_eq!(bytes[133], stage.bits().unwrap() << 3);
        // And whoever trusts another compiler starts from nothing.
        let mut dropped = kept;
        assert!(dropped.drop_marks());
        assert_eq!(dropped.functions[0].tried, Tried::Never);
        assert_eq!(dropped.maker, NO_MAKER);
        assert!(!dropped.marked());
    }
    // A count the format has no bits for is refused by the writer, at
    // the state's byte.
    for runs in [0, TRIES_MOST + 1, u8::MAX] {
        let wrong = marked(vec![Function {
            index: 7,
            tried: Tried::Unanswered(runs),
            ..blank()
        }]);
        assert_eq!(wrong.check(), Err(refusal(133, BAD_TRIED)), "{runs}");
    }
}

#[test]
fn a_merge_takes_the_later_stage_of_a_trial() {
    let stages = [
        Tried::Never,
        Tried::Unanswered(1),
        Tried::Unanswered(2),
        Tried::Unanswered(3),
        Tried::No,
        Tried::Yes,
    ];
    let function = |tried: Tried| {
        marked(vec![Function {
            index: 7,
            tried,
            // A closed point, so that a function never tried holds a
            // mark too and may name the maker.
            closed: vec![1],
            ..blank()
        }])
    };
    for (at, early) in stages.iter().enumerate() {
        for late in &stages[at..] {
            assert_eq!(merged(&function(*early), &function(*late)), function(*late));
            assert_eq!(merged(&function(*late), &function(*early)), function(*late));
        }
    }
}

#[test]
fn a_compiler_is_handed_an_answer_and_no_count_of_runs_without_one() {
    let tried = |stage: Tried| {
        marked(vec![Function {
            index: 7,
            bucket: Bucket::Samples(3),
            tried: stage,
            ..blank()
        }])
    };
    let never = tried(Tried::Never);
    let never = Profile {
        maker: NO_MAKER,
        ..never
    };
    let plain = never.for_compiler().to_bytes().unwrap();
    // One run or two that ended too soon: the bytes a compiler is
    // handed, and so the hash a judging and an entry are of, are those
    // of a function never tried.
    for runs in 1..TRIES_MOST {
        let handed = tried(Tried::Unanswered(runs)).for_compiler();
        assert_eq!(handed.functions[0].tried, Tried::Never, "{runs}");
        assert_eq!(handed.to_bytes().unwrap(), plain, "{runs}");
    }
    // An answer is handed on as it is, each as other bytes: the third
    // run without one, a no and a yes.
    let mut seen = vec![plain];
    for stage in [Tried::Unanswered(TRIES_MOST), Tried::No, Tried::Yes] {
        let handed = tried(stage).for_compiler();
        assert_eq!(handed.functions[0].tried, stage);
        let bytes = handed.to_bytes().unwrap();
        assert!(!seen.contains(&bytes), "{stage:?}");
        seen.push(bytes);
    }
}

#[test]
fn format_3_is_refused_by_its_number() {
    // Format 3 is this one with a function's state in three bits. Its
    // bytes with the new number would read, so only the number tells
    // them apart: a state of 8 or more was a reserved bit there.
    let mut three = small_bytes();
    three[8] = 3;
    assert_eq!(refused(&three), refusal(8, OTHER_FORMAT));
    assert_eq!(refused(&three[..10]), refusal(8, OTHER_FORMAT));
}

#[test]
fn a_count_of_sites_past_the_end_is_refused() {
    // One record is five bytes at the least: four are not one.
    let mut bytes = [one_marked_function(1), closed_at(0)].concat();
    assert!(taken(&bytes));
    bytes.pop();
    let at_count = refusal(134, TOO_MANY_RECORDS);
    assert_eq!(refused(&bytes), at_count);
    // Two where there is one, one where there is none.
    assert_eq!(
        refused(&[one_marked_function(2), closed_at(0)].concat()),
        at_count
    );
    assert_eq!(refused(&[one_function(2), method(0, 1)].concat()), at_count);
    assert_eq!(refused(&one_function(1)), at_count);
    assert_eq!(refused(&one_function(u32::MAX)), at_count);
}

#[test]
fn sites_out_of_order_are_refused() {
    let bytes = [one_function(2), method(5, 1), method(4, 1)].concat();
    assert_eq!(refused(&bytes), refusal(146, RECORD_ORDER));
    assert!(taken(
        &[one_function(2), method(4, 1), method(5, 1)].concat()
    ));
}

#[test]
fn a_record_listed_twice_is_refused() {
    // A site of one kind twice at a pc, and pc 0 twice: the first
    // record is held to none before it.
    let bytes = [one_function(2), method(5, 1), method(5, 2)].concat();
    assert_eq!(refused(&bytes), refusal(146, RECORD_ORDER));
    let bytes = [one_function(2), method(0, 1), method(0, 1)].concat();
    assert_eq!(refused(&bytes), refusal(146, RECORD_ORDER));
    // A loop, a left and a closed point twice at a pc: each is refused
    // where the second starts.
    let bytes = [one_function(2), loop_at(5, 1), loop_at(5, 2)].concat();
    assert_eq!(refused(&bytes), refusal(144, RECORD_ORDER));
    let bytes = [one_marked_function(2), left_at(5, 1), left_at(5, 2)].concat();
    assert_eq!(refused(&bytes), refusal(144, RECORD_ORDER));
    let bytes = [one_marked_function(2), closed_at(5), closed_at(5)].concat();
    assert_eq!(refused(&bytes), refusal(143, RECORD_ORDER));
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
fn a_pcs_records_out_of_their_kinds_order_are_refused() {
    // A pc's records lie by kind: one of a lower kind after one of a
    // higher is refused where it starts, whichever two they are.
    let records: [Vec<u8>; 7] = [
        operands(5, 4, 4),
        field(5, 1, &[]),
        call(5, &[3], 0),
        method(5, 4),
        loop_at(5, 3),
        left_at(5, 2),
        closed_at(5),
    ];
    for (low, first) in records.iter().enumerate() {
        for second in &records[low + 1..] {
            let at = 138 + second.len();
            let bytes = [one_marked_function(2), second.clone(), first.clone()].concat();
            assert_eq!(refused(&bytes), refusal(at, RECORD_ORDER), "{first:?}");
        }
    }
    // In order, a site and then any of the other three are taken, and
    // so are the three with no site.
    for site in &records[..4] {
        let all = [site.as_slice(), &records[4], &records[5], &records[6]].concat();
        assert!(taken(&[one_marked_function(4), all].concat()));
    }
    assert!(taken(
        &[
            one_marked_function(3),
            records[4].clone(),
            records[5].clone(),
            records[6].clone()
        ]
        .concat()
    ));
    // A record of a lower pc after one of a higher, of whatever kinds.
    let bytes = [one_marked_function(2), closed_at(6), operands(5, 4, 4)].concat();
    assert_eq!(refused(&bytes), refusal(143, RECORD_ORDER));
}

#[test]
fn two_sites_at_one_pc_are_refused() {
    // A pc is one instruction, so it has one site: a second, of a
    // higher kind, is refused at its kind (the pc is another record's
    // too, and is no fault). The first is 9, 7, 10 bytes long.
    let sites: [Vec<u8>; 4] = [
        operands(5, 4, 4),
        field(5, 1, &[]),
        call(5, &[3], 0),
        method(5, 4),
    ];
    for (low, first) in sites.iter().enumerate() {
        for second in &sites[low + 1..] {
            let at = 138 + first.len() + 4;
            let bytes = [one_function(2), first.clone(), second.clone()].concat();
            assert_eq!(refused(&bytes), refusal(at, TWO_SITES), "{first:?}");
        }
    }
    // With a loop between them it is the loop's order that is wrong:
    // a site never follows another kind at its pc.
    let bytes = [
        one_function(3),
        operands(5, 4, 4),
        loop_at(5, 1),
        method(5, 4),
    ]
    .concat();
    assert_eq!(refused(&bytes), refusal(154, RECORD_ORDER));
    // At two pcs they are two sites.
    assert!(taken(
        &[one_function(2), operands(5, 4, 4), method(6, 4)].concat()
    ));
}

#[test]
fn a_loops_bucket_that_is_no_bucket_is_refused() {
    // Byte 143 is the bucket: 0 to 31, and no 0xFF, which is a
    // function's way to say that no sample was taken.
    for bucket in 0..=u8::MAX {
        let bytes = [one_function(1), loop_at(9, bucket)].concat();
        if bucket <= 31 {
            assert!(taken(&bytes), "{bucket}");
        } else {
            assert_eq!(refused(&bytes), refusal(143, BAD_LOOP), "{bucket}");
        }
    }
}

#[test]
fn a_count_of_leaves_of_zero_is_refused() {
    // Fewer leaves than a window are no record, so a count of 0 is a
    // second way to say that.
    let bytes = [one_marked_function(1), left_at(9, 0)].concat();
    assert_eq!(refused(&bytes), refusal(143, LEFT_NOTHING));
    assert!(taken(&[one_marked_function(1), left_at(9, 1)].concat()));
}

#[test]
fn a_kind_that_is_no_kind_is_refused() {
    // Kind 0 and every kind above 7, with enough bytes after it for
    // any payload.
    for kind in (0..=u8::MAX).filter(|kind| !(1..=7).contains(kind)) {
        let mut bytes = [one_function(1), site(9, kind)].concat();
        bytes.extend([0; 16]);
        assert_eq!(refused(&bytes), refusal(142, BAD_KIND), "{kind}");
    }
}

#[test]
fn a_reserved_bit_of_an_operand_is_refused() {
    for bit in 11..16 {
        let bad = 1u16 << bit;
        let left = [one_function(1), operands(9, bad | 0x0004, 0x0004)].concat();
        assert_eq!(refused(&left), refusal(143, RESERVED_BIT), "bit {bit}");
        let right = [one_function(1), operands(9, 0x0004, bad)].concat();
        assert_eq!(refused(&right), refusal(145, RESERVED_BIT), "bit {bit}");
    }
    // The reserved bits are the lattice's own.
    assert_eq!(TagSet::RESERVED, 0xF800);
}

#[test]
fn a_reserved_bit_of_a_receiver_is_refused() {
    for bit in 11..16 {
        let bytes = [one_function(1), method(9, 1u16 << bit)].concat();
        assert_eq!(refused(&bytes), refusal(143, RESERVED_BIT), "bit {bit}");
    }
}

#[test]
fn a_field_site_of_more_than_two_shapes_is_refused() {
    let bytes = [one_function(1), field(9, 0, &[&["a"], &["b"], &["c"]])].concat();
    assert_eq!(refused(&bytes), refusal(143, THIRD_SHAPE));
    // Any count above two, whatever follows.
    for count in 3..=u8::MAX {
        let mut bytes = [one_function(1), field(9, 1, &[])].concat();
        bytes[143] = count;
        bytes.extend([0; 16]);
        assert_eq!(refused(&bytes), refusal(143, THIRD_SHAPE), "{count}");
    }
}

#[test]
fn a_field_mark_that_is_neither_is_refused() {
    for more in 2..=u8::MAX {
        let bytes = [one_function(1), field(9, more, &[&["a"]])].concat();
        assert_eq!(refused(&bytes), refusal(144, BAD_MARK), "{more}");
    }
}

#[test]
fn an_operands_site_that_saw_nothing_is_refused() {
    // Byte 143 is where what the site holds starts: both sets empty.
    let bytes = [one_function(1), operands(9, 0, 0)].concat();
    assert_eq!(refused(&bytes), refusal(143, SAW_NOTHING));
    // One set empty is a site that saw the other: a negation has no
    // right operand.
    assert!(taken(&[one_function(1), operands(9, 4, 0)].concat()));
    assert!(taken(&[one_function(1), operands(9, 0, 4)].concat()));
}

#[test]
fn a_call_site_that_saw_nothing_is_refused() {
    // No callee and no mark.
    let bytes = [one_function(1), call(9, &[], 0)].concat();
    assert_eq!(refused(&bytes), refusal(143, SAW_NOTHING));
    // No callee and the mark: it saw callees it does not keep. And
    // function 0 is a callee.
    assert!(taken(&[one_function(1), call(9, &[], 1)].concat()));
    assert!(taken(&[one_function(1), call(9, &[0], 0)].concat()));
}

#[test]
fn a_method_site_that_saw_nothing_is_refused() {
    let bytes = [one_function(1), method(9, 0)].concat();
    assert_eq!(refused(&bytes), refusal(143, SAW_NOTHING));
    assert!(taken(&[one_function(1), method(9, 1)].concat()));
}

#[test]
fn a_field_site_that_saw_nothing_is_refused() {
    let bytes = [one_function(1), field(9, 0, &[])].concat();
    assert_eq!(refused(&bytes), refusal(143, SAW_NOTHING));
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
    let at_count = refusal(145, TOO_MANY_KEYS);
    assert_eq!(refused(&bytes), at_count);
    // Two where there is one, and 65,535.
    for count in [2u16, u16::MAX] {
        let mut bytes = [one_function(1), field(9, 1, &[&["k"]])].concat();
        bytes[145..147].copy_from_slice(&count.to_le_bytes());
        assert_eq!(refused(&bytes), at_count, "{count}");
    }
}

#[test]
fn an_empty_key_is_refused() {
    let bytes = [one_function(1), field(9, 0, &[&["a", "", "b"]])].concat();
    // 143 the count of shapes, 145 the count of keys, 147 "a", 150 the
    // empty key's length.
    assert_eq!(refused(&bytes), refusal(150, KEY_EMPTY));
}

#[test]
fn a_key_longer_than_4096_bytes_is_refused() {
    let long = "k".repeat(MAX_KEY + 1);
    let bytes = [one_function(1), field(9, 0, &[&["a", &long]])].concat();
    assert_eq!(refused(&bytes), refusal(150, KEY_LONG));
    // It is refused for its length, with or without its bytes.
    let mut cut = bytes.clone();
    cut.truncate(152);
    assert_eq!(refused(&cut), refusal(150, KEY_LONG));
}

#[test]
fn a_key_that_is_not_utf8_is_refused() {
    // 147 the key's length, 149 its first byte: the refusal names the
    // first byte that is not UTF-8.
    let good = [one_function(1), field(9, 0, &[&["abcd"]])].concat();
    assert!(taken(&good));
    for (at, byte) in [(149, 0xFF), (151, 0x80), (152, 0xC3)] {
        let mut bytes = good.clone();
        bytes[at] = byte;
        assert_eq!(refused(&bytes), refusal(at, KEY_NOT_UTF8));
    }
    // A surrogate and an overlong form are not UTF-8 either.
    for bad in [[0xED, 0xA0, 0x80, b'k'], [0xC0, 0x80, b'k', b'k']] {
        let mut bytes = good.clone();
        bytes[149..153].copy_from_slice(&bad);
        assert_eq!(refused(&bytes), refusal(149, KEY_NOT_UTF8));
    }
}

#[test]
fn a_key_that_runs_past_the_end_is_refused() {
    let mut bytes = [one_function(1), field(9, 0, &[&["abcd"]])].concat();
    bytes.pop();
    assert_eq!(refused(&bytes), refusal(149, ENDS_IN_KEY));
}

#[test]
fn a_key_twice_in_a_shape_is_refused() {
    let bytes = [one_function(1), field(9, 0, &[&["a", "b", "a"]])].concat();
    // 147 "a", 150 "b", 153 the second "a".
    assert_eq!(refused(&bytes), refusal(153, KEY_TWICE));
    // The same key in two shapes is two shapes.
    assert!(taken(
        &[one_function(1), field(9, 0, &[&["a"], &["a", "b"]])].concat()
    ));
}

#[test]
fn a_shape_listed_twice_is_refused() {
    let bytes = [one_function(1), field(9, 0, &[&["a", "b"], &["a", "b"]])].concat();
    // 145 the first shape, eight bytes; 153 the second.
    assert_eq!(refused(&bytes), refusal(153, SHAPE_TWICE));
    // The shape of no key, twice.
    let bytes = [one_function(1), field(9, 0, &[&[], &[]])].concat();
    assert_eq!(refused(&bytes), refusal(147, SHAPE_TWICE));
}

#[test]
fn shapes_out_of_order_are_refused() {
    let bytes = [one_function(1), field(9, 0, &[&["b", "a"], &["a", "b"]])].concat();
    assert_eq!(refused(&bytes), refusal(153, SHAPE_ORDER));
    // The same keys in another order are another shape, and in order
    // both are taken.
    assert!(taken(
        &[one_function(1), field(9, 0, &[&["a", "b"], &["b", "a"]])].concat()
    ));
}

#[test]
fn a_call_mark_that_is_neither_is_refused() {
    for more in 2..=u8::MAX {
        let bytes = [one_function(1), call(9, &[3], more)].concat();
        assert_eq!(refused(&bytes), refusal(144, BAD_MARK), "{more}");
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
        (64, 64),
        (95, 64),
        (96, 96),
        (127, 96),
    ] {
        assert_eq!(refused(&whole[..len]), refusal(at, ENDS_IN_HEADER), "{len}");
    }
    // In a function record and in a site record, with a count of one
    // and bytes enough for the least record.
    let lone = [one_function(1), operands(9, 4, 4)].concat();
    assert_eq!(
        refused(&lone[..lone.len() - 1]),
        refusal(147, ENDS_IN_RECORD)
    );
    // A site cut at each of its fields, behind a first site long enough
    // to carry the count of two: the field that is cut starts at 169
    // (the pc), 173 (the kind), 174 (what the site holds) or past it.
    let first = [one_function(2), field(9, 0, &[&["a-key-of-some-length"]])].concat();
    assert_eq!(first.len(), 169);
    let cuts: [(Vec<u8>, usize, usize); 17] = [
        // The pc, and the kind.
        (method(10, 1), 0, 169),
        (method(10, 1), 3, 169),
        (method(10, 1), 4, 173),
        // Operands: the left set, the right, and how the lists lay.
        (operands(10, 4, 4), 6, 174),
        (operands(10, 4, 4), 8, 176),
        (operands(10, 4, 4), 9, 178),
        // A field: its count of shapes, its mark, a shape's count of
        // keys, and the length of a key behind another (178 the first
        // key, 181 the second).
        (field(10, 0, &[&["k"]]), 5, 174),
        (field(10, 0, &[&["k"]]), 6, 175),
        (field(10, 0, &[&["k"]]), 8, 176),
        (field(10, 0, &[&["k", "m"]]), 13, 181),
        // A call: its count of callees, its mark, and the second callee.
        (call(10, &[3, 4], 1), 5, 174),
        (call(10, &[3, 4], 1), 6, 175),
        (call(10, &[3, 4], 1), 13, 180),
        // A method call: its receiver, and how the lists lay.
        (method(10, 1), 6, 174),
        (method(10, 1), 7, 176),
        // A loop: its bucket. A left: its count.
        (loop_at(10, 3), 5, 174),
        (left_at(10, 3), 5, 174),
    ];
    for (second, keep, at) in cuts {
        // A left is a mark, and stands under a maker.
        let mut first = first.clone();
        if second[4] == 6 {
            first[96..128].copy_from_slice(&maker());
        }
        assert!(taken(&[first.clone(), second.clone()].concat()));
        let cut = [first.clone(), second[..keep].to_vec()].concat();
        assert_eq!(
            refused(&cut),
            refusal(at, ENDS_IN_RECORD),
            "{keep} of {second:?}"
        );
    }
    // The length of a shape's last key, cut, is the count of keys
    // running past the end: a key is its length at the least.
    // (A closed point has nothing after its kind to be cut in.)
    let cut = [first.clone(), field(10, 0, &[&["k"]])[..10].to_vec()].concat();
    assert_eq!(refused(&cut), refusal(176, TOO_MANY_KEYS));
    // A key cut inside its own bytes says so, where they start.
    let cut = [first.clone(), field(10, 0, &[&["key"]])].concat();
    assert_eq!(refused(&cut[..cut.len() - 1]), refusal(180, ENDS_IN_KEY));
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
    for at in [60, 134, 220] {
        for value in edges32 {
            let mut bytes = small_bytes();
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
            assert!(!taken(&bytes) || value == 1, "{at}: {value}");
        }
    }
    let edges16 = [0u16, 1, 0x7FFF, 0x8000, u16::MAX - 1, u16::MAX];
    for at in [160, 162, 165, 167, 170] {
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
    assert_eq!(refused(&bytes).why, TOO_MANY_RECORDS);
}

// ----- what the writer has no bytes for -------------------------------------

/// Profiles these types hold and format 3 does not, each with what
/// [`Profile::check`] says of it.
fn unwritable() -> Vec<(Profile, Refused)> {
    let one = |site: Site| profile(vec![reached(7, vec![site])]);
    let long = "k".repeat(MAX_KEY + 1);
    let bucket = |k: u8| Function {
        index: 7,
        bucket: Bucket::Samples(k),
        ..blank()
    };
    let seven = |function: Function| Function {
        index: 7,
        ..function
    };
    let int = Site {
        pc: 9,
        seen: Seen::Method {
            receiver: TagSet::INT,
            lists: Lists::NONE,
        },
    };
    vec![
        // The header: a maker over no mark (over none at all, and over
        // what is of the bytecode).
        (marked(Vec::new()), refusal(96, MAKER_OF_NOTHING)),
        (
            marked(vec![seven(Function {
                settled: true,
                sites: vec![int.clone()],
                loops: vec![Loop { pc: 9, bucket: 3 }],
                ..blank()
            })]),
            refusal(96, MAKER_OF_NOTHING),
        ),
        // A fourth run of a trial without an answer, and a count of none.
        (
            marked(vec![seven(Function {
                tried: Tried::Unanswered(TRIES_MOST + 1),
                ..blank()
            })]),
            refusal(133, BAD_TRIED),
        ),
        (
            marked(vec![seven(Function {
                tried: Tried::Unanswered(0),
                ..blank()
            })]),
            refusal(133, BAD_TRIED),
        ),
        // A fourth lost build.
        (
            marked(vec![seven(Function { lost: 4, ..blank() })]),
            refusal(133, BAD_STATE),
        ),
        (
            marked(vec![seven(Function {
                lost: u8::MAX,
                ..blank()
            })]),
            refusal(133, BAD_STATE),
        ),
        // Two sites of one pc, of two kinds: the second's kind.
        (
            profile(vec![reached(
                7,
                vec![call_site(9, Some(1), false), int.clone()],
            )]),
            refusal(153, TWO_SITES),
        ),
        // Two loops, two lefts and two closed points of one pc.
        (
            profile(vec![seven(Function {
                loops: vec![Loop { pc: 9, bucket: 3 }, Loop { pc: 9, bucket: 4 }],
                ..blank()
            })]),
            refusal(144, RECORD_ORDER),
        ),
        (
            marked(vec![seven(Function {
                left: vec![Left { pc: 9, count: 3 }, Left { pc: 9, count: 3 }],
                ..blank()
            })]),
            refusal(144, RECORD_ORDER),
        ),
        (
            marked(vec![seven(Function {
                closed: vec![9, 9],
                ..blank()
            })]),
            refusal(143, RECORD_ORDER),
        ),
        // A loop's bucket past the last, and leaves that are none.
        (
            profile(vec![seven(Function {
                loops: vec![Loop { pc: 9, bucket: 32 }],
                ..blank()
            })]),
            refusal(143, BAD_LOOP),
        ),
        (
            marked(vec![seven(Function {
                left: vec![Left { pc: 9, count: 0 }],
                closed: vec![9],
                ..blank()
            })]),
            refusal(143, LEFT_NOTHING),
        ),
        (
            profile(vec![reached(7, Vec::new()), reached(7, Vec::new())]),
            refusal(138, FUNCTION_ORDER),
        ),
        (
            profile(vec![reached(
                7,
                vec![call_site(5, Some(1), false), call_site(5, Some(1), false)],
            )]),
            refusal(149, RECORD_ORDER),
        ),
        (profile(vec![bucket(32)]), refusal(132, BAD_BUCKET)),
        (profile(vec![bucket(0xFF)]), refusal(132, BAD_BUCKET)),
        (
            one(field_site(9, &[&["a"], &["b"], &["c"]], true)),
            refusal(143, THIRD_SHAPE),
        ),
        (one(field_site(9, &[], false)), refusal(143, SAW_NOTHING)),
        (
            one(Site {
                pc: 9,
                seen: Seen::Operands {
                    left: TagSet::NONE,
                    right: TagSet::NONE,
                    lists: Lists::NONE,
                },
            }),
            refusal(143, SAW_NOTHING),
        ),
        (one(call_site(9, None, false)), refusal(143, SAW_NOTHING)),
        (
            one(Site {
                pc: 9,
                seen: Seen::Method {
                    receiver: TagSet::NONE,
                    lists: Lists::NONE,
                },
            }),
            refusal(143, SAW_NOTHING),
        ),
        (
            one(field_site(9, &[&["a", "b"], &["a", "b"]], false)),
            refusal(153, SHAPE_TWICE),
        ),
        (
            one(field_site(9, &[&["a", ""]], false)),
            refusal(150, KEY_EMPTY),
        ),
        (
            one(field_site(9, &[&["a", &long]], false)),
            refusal(150, KEY_LONG),
        ),
        (
            one(field_site(9, &[&["a", "b", "a"]], false)),
            refusal(153, KEY_TWICE),
        ),
        (
            one(Site {
                pc: 9,
                seen: called(&[5, 4, 3, 2, 1], false),
            }),
            refusal(143, FIFTH_CALLEE),
        ),
        (
            one(Site {
                pc: 9,
                seen: called(&[2, 1, 2], false),
            }),
            refusal(153, CALLEE_TWICE),
        ),
    ]
}

#[test]
fn each_thing_the_format_has_no_bytes_for_is_refused_by_the_writer() {
    let cases = unwritable();
    for (profile, why) in &cases {
        assert_eq!(profile.to_bytes(), Err(*why), "{profile:?}");
    }
    // Twenty-seven cases and seventeen reasons: a bucket of 32 and one of
    // 0xFF are both no bucket, a site of each of the four kinds that
    // saw nothing is refused for that, a record of any kind twice at a
    // pc is out of order, and so on.
    let reasons: BTreeSet<&str> = cases.iter().map(|(_, why)| why.why).collect();
    assert_eq!((cases.len(), reasons.len()), (27, 17));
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
    assert_eq!(over.to_bytes(), Err(refusal(145, COUNT_TOO_LARGE)));
    // What can be written passes, and is what the reader takes.
    assert_eq!(small().check(), Ok(()));
    assert_eq!(profile(Vec::new()).check(), Ok(()));
}

#[test]
fn the_writer_and_the_reader_refuse_the_same_things_at_the_same_bytes() {
    // Where the reader can meet what the writer refuses, its bytes
    // written by hand are refused for the same thing at the same byte.
    let long = "k".repeat(MAX_KEY + 1);
    let by_hand: [(Vec<u8>, &str); 21] = [
        (header_by(0, maker()), MAKER_OF_NOTHING),
        (
            [header_by(1, maker()), function(7, 0xFF, 6 << 3, 0)].concat(),
            BAD_TRIED,
        ),
        (
            [header_by(1, maker()), function(7, 0xFF, 1 << 6, 0)].concat(),
            BAD_STATE,
        ),
        (
            [one_function(2), call(9, &[1], 0), method(9, 4)].concat(),
            TWO_SITES,
        ),
        (
            [one_function(2), loop_at(9, 3), loop_at(9, 4)].concat(),
            RECORD_ORDER,
        ),
        (
            [one_marked_function(2), left_at(9, 3), left_at(9, 3)].concat(),
            RECORD_ORDER,
        ),
        (
            [one_marked_function(2), closed_at(9), closed_at(9)].concat(),
            RECORD_ORDER,
        ),
        ([one_function(1), loop_at(9, 32)].concat(), BAD_LOOP),
        (
            [one_marked_function(2), left_at(9, 0), closed_at(9)].concat(),
            LEFT_NOTHING,
        ),
        (
            [header(2), function(7, 0xFF, 0, 0), function(7, 0xFF, 0, 0)].concat(),
            FUNCTION_ORDER,
        ),
        (
            [one_function(2), call(5, &[1], 0), call(5, &[1], 0)].concat(),
            RECORD_ORDER,
        ),
        ([header(1), function(7, 32, 0, 0)].concat(), BAD_BUCKET),
        (
            [one_function(1), field(9, 1, &[&["a"], &["b"], &["c"]])].concat(),
            THIRD_SHAPE,
        ),
        ([one_function(1), field(9, 0, &[])].concat(), SAW_NOTHING),
        ([one_function(1), operands(9, 0, 0)].concat(), SAW_NOTHING),
        ([one_function(1), call(9, &[], 0)].concat(), SAW_NOTHING),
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
        Err(refusal(186, RECORD_ORDER)),
        "the second site of that pc would start at byte 186"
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
fn a_merge_takes_the_higher_bucket_and_either_settling() {
    let function = |bucket: Bucket, settled: bool| {
        profile(vec![Function {
            index: 7,
            bucket,
            settled,
            ..blank()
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
fn a_merge_takes_the_most_builds_lost() {
    let function = |lost: u8| {
        marked(vec![Function {
            index: 7,
            lost,
            // A closed point, so that a function with no lost build
            // holds a mark too and may name the maker.
            closed: vec![1],
            ..blank()
        }])
    };
    for low in 0..=LOST_MOST {
        for high in low..=LOST_MOST {
            assert_eq!(merged(&function(low), &function(high)), function(high));
            assert_eq!(merged(&function(high), &function(low)), function(high));
        }
    }
}

#[test]
fn a_merge_takes_the_higher_bucket_of_a_loop_and_count_of_leaves_and_every_closed_point() {
    let of = |loops: &[(u32, u8)], left: &[(u32, u8)], closed: &[u32]| {
        marked(vec![Function {
            index: 7,
            loops: loops
                .iter()
                .map(|(pc, bucket)| Loop {
                    pc: *pc,
                    bucket: *bucket,
                })
                .collect(),
            left: left
                .iter()
                .map(|(pc, count)| Left {
                    pc: *pc,
                    count: *count,
                })
                .collect(),
            // Pc 99 is closed in every one, so each holds a mark.
            closed: closed.iter().copied().chain([99]).collect(),
            ..blank()
        }])
    };
    let a = of(&[(1, 4), (2, 9), (5, 0)], &[(1, 200), (3, 1)], &[4, 8]);
    let b = of(&[(1, 6), (2, 3), (7, 31)], &[(1, 100), (4, 255)], &[8, 2]);
    let want = of(
        &[(1, 6), (2, 9), (5, 0), (7, 31)],
        &[(1, 200), (3, 1), (4, 255)],
        &[2, 4, 8],
    );
    assert_eq!(merged(&a, &b), want);
    assert_eq!(merged(&b, &a), want);
    // Merged in again, either changes nothing.
    assert_eq!(merged(&want, &a), want);
    assert_eq!(merged(&want, &b), want);
    // Each joins alone: a loop's bucket and a count of leaves at one pc
    // do not meet, whatever their bytes.
    let loops = of(&[(1, 31)], &[(1, 1)], &[]);
    let leaves = of(&[(1, 0)], &[(1, 255)], &[]);
    assert_eq!(merged(&loops, &leaves), of(&[(1, 31)], &[(1, 255)], &[]));
}

#[test]
fn a_merge_keeps_the_judging_both_name_and_no_other() {
    let at = |judged: [u8; 32]| Profile { judged, ..small() };
    let (a, b) = (judged(), [0x11; 32]);
    for (one, other, want) in [
        (NOT_JUDGED, NOT_JUDGED, NOT_JUDGED),
        (a, a, a),
        // Judged otherwise, and judged on one side alone: as one, a
        // profile nobody has judged.
        (a, b, NOT_JUDGED),
        (a, NOT_JUDGED, NOT_JUDGED),
    ] {
        assert_eq!(merged(&at(one), &at(other)), at(want));
        assert_eq!(merged(&at(other), &at(one)), at(want));
    }
    // Whichever way three are merged: two that agree and one that does
    // not are not judged.
    for [x, y, z] in [[a, a, b], [a, b, a], [b, a, a], [a, a, NOT_JUDGED]] {
        let left = merged(&merged(&at(x), &at(y)), &at(z));
        let right = merged(&at(x), &merged(&at(y), &at(z)));
        assert_eq!(left, right);
        assert_eq!(left.judged, NOT_JUDGED);
    }
    assert_eq!(merged(&merged(&at(a), &at(a)), &at(a)).judged, a);
}

#[test]
fn a_merge_keeps_one_maker_and_refuses_marks_of_two() {
    let other_maker: [u8; 32] = [0x11; 32];
    let closed = |maker: [u8; 32]| Profile {
        maker,
        ..profile(vec![Function {
            index: 7,
            closed: vec![4],
            ..blank()
        }])
    };
    let no_mark = profile(vec![reached(3, vec![call_site(1, Some(1), false)])]);
    assert!(!no_mark.marked() && closed(maker()).marked());
    // A side with no mark names no maker and takes the other's.
    for named in [maker(), other_maker, NO_MAKER] {
        let both = merged(&closed(named), &no_mark);
        assert_eq!(both.maker, named);
        assert_eq!(merged(&no_mark, &closed(named)), both);
        assert_eq!(both.check(), Ok(()));
    }
    // The same maker on both sides.
    assert_eq!(merged(&closed(maker()), &closed(maker())).maker, maker());
    // Marks of two makers are not joined, either way round, and
    // nothing is changed; a maker and no name are two makers.
    for (a, b) in [(maker(), other_maker), (maker(), NO_MAKER)] {
        for (mine, theirs) in [(closed(a), closed(b)), (closed(b), closed(a))] {
            let mut into = mine.clone();
            assert_eq!(into.merge(&theirs), Err(Mismatch::Maker));
            assert_eq!(into, mine);
        }
    }
    // Once the marks of one are dropped, the two merge under the other.
    let mut dropped = closed(other_maker);
    assert!(dropped.drop_marks());
    assert_eq!(merged(&dropped, &closed(maker())), closed(maker()));
    assert_eq!(merged(&closed(maker()), &dropped), closed(maker()));
    // Two profiles the writer refuses, each a maker over no mark:
    // neither's maker is of anything, and none is left.
    let unmarked = |maker: [u8; 32]| Profile {
        maker,
        ..no_mark.clone()
    };
    assert_eq!(
        merged(&unmarked(maker()), &unmarked(other_maker)).maker,
        NO_MAKER
    );
}

#[test]
fn dropping_the_marks_leaves_what_is_of_the_bytecode() {
    let mut dropped = small();
    assert!(dropped.marked());
    assert!(dropped.drop_marks());
    assert!(!dropped.marked());
    assert_eq!(dropped.maker, NO_MAKER);
    assert_eq!(dropped.check(), Ok(()));
    // The first function is what it was but for its marks.
    let was = small();
    let (now, before) = (&dropped.functions[0], &was.functions[0]);
    assert_eq!((now.lost, &now.left, &now.closed), (0, &vec![], &vec![]));
    assert_eq!((before.tried, now.tried), (Tried::Yes, Tried::Never));
    assert_eq!(
        (now.index, now.bucket, now.settled, &now.sites, &now.loops),
        (
            before.index,
            before.bucket,
            before.settled,
            &before.sites,
            &before.loops
        )
    );
    assert_eq!(dropped.functions[1], was.functions[1]);
    assert_eq!((dropped.judged, dropped.module), (was.judged, was.module));
    // A second time there is nothing to drop.
    let once = dropped.clone();
    assert!(!dropped.drop_marks());
    assert_eq!(dropped, once);
    // Each kind of mark alone is one, and goes; a maker over none goes
    // too, which is how a profile the writer refuses is mended.
    for mark in [
        Function { lost: 1, ..blank() },
        Function {
            tried: Tried::Unanswered(1),
            ..blank()
        },
        Function {
            tried: Tried::No,
            ..blank()
        },
        Function {
            left: vec![Left { pc: 1, count: 1 }],
            ..blank()
        },
        Function {
            closed: vec![1],
            ..blank()
        },
    ] {
        assert!(mark.marked());
        let mut one = marked(vec![mark]);
        assert!(one.drop_marks());
        assert_eq!(one, profile(vec![blank()]));
    }
    assert!(!blank().marked());
    let mut named = marked(Vec::new());
    assert_eq!(named.check().unwrap_err().why, MAKER_OF_NOTHING);
    assert!(named.drop_marks());
    assert_eq!(named.check(), Ok(()));
}

#[test]
fn what_a_compiler_is_handed_has_no_judging_and_no_maker() {
    let kept = small();
    let handed = kept.for_compiler();
    assert_eq!((handed.judged, handed.maker), (NOT_JUDGED, NO_MAKER));
    // Everything else is as it was, the marks among it, and it is
    // written: marks under no name are taken.
    assert_eq!(
        Profile {
            judged: kept.judged,
            maker: kept.maker,
            ..handed.clone()
        },
        kept
    );
    assert!(handed.marked());
    let bytes = round_trip(&handed);
    assert_eq!(bytes[64..128], [0; 64]);
    assert_eq!(bytes[..64], small_bytes()[..64]);
    assert_eq!(bytes[128..], small_bytes()[128..]);
    // It is the same for two profiles that differ in those two alone,
    // and another for one that differs in anything else.
    let later = Profile {
        judged: [0x22; 32],
        maker: [0x11; 32],
        ..kept.clone()
    };
    assert_eq!(later.for_compiler().to_bytes().unwrap(), bytes);
    let mut closed = kept.clone();
    closed.functions[0].closed.push(1);
    assert_ne!(closed.for_compiler().to_bytes().unwrap(), bytes);
    let mut settled = kept.clone();
    settled.functions[1].settled = true;
    assert_ne!(settled.for_compiler().to_bytes().unwrap(), bytes);
    // Handed twice, it is the same; and a profile with nothing of the
    // two is itself.
    assert_eq!(handed.for_compiler(), handed);
    let export = Profile::new(module(), 0, 0, 0);
    assert_eq!(export.for_compiler(), export);
}

#[test]
fn a_profile_and_a_function_say_how_long_their_bytes_are() {
    assert_eq!(Profile::new(module(), 1, 2, 3).encoded_len(), HEADER_LEN);
    assert_eq!(blank().encoded_len(), FUNCTION_LEAST);
    let whole = small();
    assert_eq!(whole.functions[0].encoded_len(), 216 - 128);
    assert_eq!(whole.functions[1].encoded_len(), 233 - 216);
    let mut rng = Rng(0x5DEE_CE66_D1CE_4E5B);
    for _ in 0..300 {
        let made = rng.profile(false);
        let bytes = made.to_bytes().unwrap();
        assert_eq!(made.encoded_len(), bytes.len());
        let functions: usize = made.functions.iter().map(Function::encoded_len).sum();
        assert_eq!(HEADER_LEN + functions, bytes.len());
    }
    assert_eq!(edge().encoded_len(), edge().to_bytes().unwrap().len());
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
            settled: true,
            sites: vec![call_site(5, Some(1), false), call_site(6, None, true)],
            loops: vec![Loop { pc: 5, bucket: 2 }, Loop { pc: 5, bucket: 6 }],
            ..blank()
        },
        reached(3, Vec::new()),
    ]);
    assert_eq!(twice.check(), Err(refusal(159, FUNCTION_ORDER)));
    let want = profile(vec![
        reached(3, Vec::new()),
        Function {
            index: 7,
            bucket: Bucket::Samples(3),
            settled: true,
            sites: vec![
                Site {
                    pc: 5,
                    seen: called(&[1, 2], false),
                },
                call_site(6, None, true),
            ],
            // Two loops of one pc in one record are joined as well.
            loops: vec![Loop { pc: 5, bucket: 6 }],
            ..blank()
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
    assert_eq!(both.check().unwrap_err().why, RECORD_ORDER);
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
                right: TagSet::INT,
                lists: Lists::NONE,
            },
            Seen::Operands {
                left: TagSet::FLOAT,
                right: TagSet::NONE,
                lists: Lists::NONE,
            },
        ),
        Seen::Operands {
            left: int_float,
            right: TagSet::INT,
            lists: Lists::NONE,
        }
    );
    assert_eq!(
        joined_sites(
            Seen::Method {
                receiver: TagSet::LIST,
                lists: Lists::NONE,
            },
            Seen::Method {
                receiver: TagSet::STR,
                lists: Lists::NONE,
            },
        ),
        Seen::Method {
            receiver: TagSet::LIST.join(TagSet::STR),
            lists: Lists::NONE,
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
fn a_call_keeps_the_callees_of_both_and_a_fifth_sets_the_mark() {
    // What both saw: kept, no mark.
    assert_eq!(
        joined_sites(called(&[4], false), called(&[4], false)),
        called(&[4], false)
    );
    // Another: both stay, in ascending order whichever side had which.
    for (mine, theirs) in [([4], [2]), ([2], [4])] {
        assert_eq!(
            joined_sites(called(&mine, false), called(&theirs, false)),
            called(&[2, 4], false)
        );
    }
    // Four are what a site holds. The ones of the lowest index stay, and the
    // mark says there were more.
    assert_eq!(
        joined_sites(called(&[1, 7], false), called(&[3, 5], false)),
        called(&[1, 3, 5, 7], false)
    );
    for (mine, theirs) in [(&[1, 7, 9][..], &[3, 5][..]), (&[9, 5], &[7, 3, 1])] {
        assert_eq!(
            joined_sites(called(mine, false), called(theirs, false)),
            called(&[1, 3, 5, 7], true)
        );
    }
    // A side that saw no function of the program takes the other's,
    // and its mark stays.
    assert_eq!(
        joined_sites(called(&[], true), called(&[4], false)),
        called(&[4], true)
    );
    assert_eq!(
        joined_sites(called(&[], true), called(&[], true)),
        called(&[], true)
    );
    // A mark either side had stays.
    assert_eq!(
        joined_sites(called(&[4], true), called(&[4], false)),
        called(&[4], true)
    );
}

#[test]
fn a_calls_callees_are_ascending_and_four_at_the_most() {
    let refused_at = |callees: &[u32]| {
        let bytes = [one_function(1), call(9, callees, 0)].concat();
        refused(&bytes)
    };
    // Byte 143 is the count, 145 the first callee and 149 the second.
    assert_eq!(refused_at(&[1, 2, 3, 4, 5]), refusal(143, FIFTH_CALLEE));
    assert_eq!(refused_at(&[2, 1]), refusal(149, CALLEE_ORDER));
    assert_eq!(refused_at(&[2, 2]), refusal(149, CALLEE_TWICE));
    assert!(taken(
        &[one_function(1), call(9, &[1, 2, 3, u32::MAX], 0)].concat()
    ));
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
            lists: Lists::NONE,
        },
        field_seen(&[&["a"]], false),
        called(&[1], false),
        Seen::Method {
            receiver: TagSet::MAP,
            lists: Lists::NONE,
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
    let others: [(Mismatch, Change); 5] = [
        (Mismatch::Module, |p| p.module[31] ^= 1),
        (Mismatch::Quantum, |p| p.quantum += 1),
        (Mismatch::Window, |p| p.window += 1),
        (Mismatch::Warm, |p| p.warm += 1),
        (Mismatch::Maker, |p| p.maker[0] ^= 1),
    ];
    for (why, change) in others {
        // The other holds a mark too, under the same maker until it is
        // changed.
        let mut other = marked(vec![Function {
            closed: vec![3],
            sites: vec![call_site(0, Some(9), true)],
            ..blank()
        }]);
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
    other.maker[0] ^= 1;
    assert_eq!(mine.clone().merge(&other), Err(Mismatch::Module));
    other.module = mine.module;
    assert_eq!(mine.clone().merge(&other), Err(Mismatch::Quantum));
    other.quantum = mine.quantum;
    assert_eq!(mine.clone().merge(&other), Err(Mismatch::Window));
    other.window = mine.window;
    assert_eq!(mine.clone().merge(&other), Err(Mismatch::Warm));
    other.warm = mine.warm;
    assert_eq!(mine.clone().merge(&other), Err(Mismatch::Maker));
    other.maker = mine.maker;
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
        (ENDS_IN_RECORD, "it ends inside a record"),
        (ENDS_IN_KEY, "it ends inside a key"),
        (
            TOO_MANY_FUNCTIONS,
            "its count of functions runs past its end",
        ),
        (
            TOO_MANY_RECORDS,
            "a function's count of records runs past the end",
        ),
        (TOO_MANY_KEYS, "a shape's count of keys runs past the end"),
        (
            FUNCTION_ORDER,
            "a function's index is not above the one before it",
        ),
        (
            RECORD_ORDER,
            "a record is not above the one before it, by pc and then by kind",
        ),
        (TWO_SITES, "a pc holds two sites"),
        (BAD_BUCKET, "a bucket is neither 0 to 31 nor 0xFF"),
        (BAD_STATE, "a reserved bit of a state is on"),
        (BAD_TRIED, "a state's trial is at no stage"),
        (BAD_KIND, "a record's kind is none of 1 to 7"),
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
        (BAD_LOOP, "a loop's bucket is not 0 to 31"),
        (LEFT_NOTHING, "a count of leaves is zero"),
        (TRAILING, "bytes follow its last record"),
        (MAKER_OF_NOTHING, "it names a maker and holds no mark"),
        (FIFTH_CALLEE, "a call site holds more than four callees"),
        (CALLEE_TWICE, "a site lists a callee twice"),
        (CALLEE_ORDER, "a site's callees are not in ascending order"),
        (COUNT_TOO_LARGE, "more records than a count holds"),
    ];
    // Every refusal a reader has, and the one only a writer meets.
    assert_eq!(said.len(), READER_REFUSES.len() + 1);
    for why in READER_REFUSES {
        assert!(said.iter().any(|(said, _)| *said == why), "{why}");
    }
    for (i, (why, text)) in said.iter().enumerate() {
        assert_eq!(why, text);
        // No two refusals say the same thing.
        assert!(said[..i].iter().all(|(other, _)| other != why), "{why}");
    }
    let one = Refused {
        at: 132,
        why: BAD_BUCKET,
    };
    assert_eq!((one.at, one.why), (132, BAD_BUCKET));
    assert_eq!(
        one.to_string(),
        "a bucket is neither 0 to 31 nor 0xFF, at byte 132"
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
        (
            Mismatch::Maker,
            "the other profile's marks are another compiler's",
        ),
    ];
    for (mismatch, text) in mismatches {
        assert_eq!(mismatch.to_string(), text);
        let _: &dyn std::error::Error = &mismatch;
    }
}
