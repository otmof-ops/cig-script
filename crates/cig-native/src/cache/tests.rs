// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! The entry format's tests: the layout held byte for byte to the table
//! in the module's comment, the one encoding, what the writer and the
//! reader both refuse, and hostile bytes (every prefix, every other
//! value of every byte, counts past their caps, bytes changed at
//! random).

use super::*;
use crate::format::{Body, Rule, Section, FOOTER_LEN};

/// The length of [`section`]'s code.
const CODE_LEN: u32 = 48;

/// A section of three bodies of unequal lengths: 16, 8 and 24 bytes of
/// code, each byte of which is its own offset.
fn section() -> Vec<u8> {
    Section {
        arch: Arch::X86_64,
        module: [7; 32],
        code: (0..CODE_LEN as u8).collect(),
        entries: Vec::new(),
        sites: Vec::new(),
        bodies: vec![
            Body {
                func: 0,
                offset: 0,
                resumes: vec![0],
            },
            Body {
                func: 3,
                offset: 16,
                resumes: vec![0, 9],
            },
            Body {
                func: 4,
                offset: 24,
                resumes: vec![0, 2, 30],
            },
        ],
        rule: Rule::Loops,
    }
    .to_bytes()
    .unwrap()
}

/// The extents of [`section`]'s bodies.
const PLACES: [(u32, u32, u32); 3] = [(0, 0, 16), (3, 16, 8), (4, 24, 24)];

fn versions() -> Versions {
    Versions {
        interface: INTERFACE,
        section: VERSION,
        bytecode: 7,
        lower_version: 5,
        lower_level: 3,
        built_for: "1.25.0".to_string(),
        generator: "cig-codegen-0.5.1+cranelift-0.137.3".to_string(),
    }
}

/// An entry of [`section`], with MACs that are no key's: a row's is its
/// index from `0xA0`, the header's `0xAB`.
fn entry() -> Entry {
    let section = section();
    let tables = Tables::parse(&section).unwrap();
    let rows = extents(&tables)
        .unwrap()
        .into_iter()
        .zip(0xA0u8..)
        .map(|((func, offset, len), mac)| Row {
            func,
            offset,
            len,
            mac: [mac; MAC_LEN],
        })
        .collect::<Vec<_>>();
    Entry {
        header: Header {
            versions: versions(),
            arch: tables.arch,
            rows: rows.len() as u32,
            module: tables.module,
            name: [9; 32],
            section_len: section.len() as u64,
        },
        mac: [0xAB; MAC_LEN],
        rows,
        section,
    }
}

fn put_u32(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

fn put_u64(b: &mut [u8], at: usize, v: u64) {
    b[at..at + 8].copy_from_slice(&v.to_le_bytes());
}

/// What the reader says of `bytes`, without what it read.
fn read(bytes: &[u8]) -> Result<(), CacheError> {
    Entry::parse(bytes).map(|_| ())
}

/// What the reader of a header says of `bytes`, without what it read.
fn read_head(bytes: &[u8]) -> Result<(), CacheError> {
    Header::parse(bytes).map(|_| ())
}

// ----- the layout -----------------------------------------------------------

#[test]
fn the_constants_are_the_layouts() {
    assert_eq!(&MAGIC, b"CIGNCAC1");
    assert_eq!(FORMAT, 1);
    assert_eq!((HEADER_LEN, HEAD_LEN, MAC_LEN, ROW_LEN), (240, 208, 32, 48));
    assert_eq!((BUILT_FOR_LEN, GENERATOR_LEN), (32, 64));
    assert_eq!((MAX_ROWS, MAX_SECTION), (16_384, 64 * 1024 * 1024));
}

#[test]
fn the_header_is_two_hundred_and_forty_bytes_laid_out_as_written() {
    // Every field its own value, and every byte of an integer its own,
    // so that a field at another's place, or in another byte order,
    // shows.
    let header = Header {
        versions: Versions {
            interface: 0x1112_1314,
            section: 0x2122_2324,
            bytecode: 0x3132_3334,
            lower_version: 0x4142_4344,
            lower_level: 0x5152_5354,
            built_for: "1.25.0-rc.1".to_string(),
            generator: "cig-codegen-0.5.1".to_string(),
        },
        arch: Arch::Aarch64,
        rows: 0x3D3E,
        module: core::array::from_fn(|i| 0x80 + i as u8),
        name: core::array::from_fn(|i| 0xC0 + i as u8),
        section_len: 0x0371_7273,
    };
    let head = header.to_bytes().unwrap();
    assert_eq!(head.len(), 208);

    // The table of the module's comment, a line a field: its offset, its
    // length, and the bytes that lie there.
    let mut module = [0u8; 32];
    let mut name = [0u8; 32];
    for i in 0..32 {
        module[i] = 0x80 + i as u8;
        name[i] = 0xC0 + i as u8;
    }
    let mut built_for = [0u8; 32];
    built_for[..11].copy_from_slice(b"1.25.0-rc.1");
    let mut generator = [0u8; 64];
    generator[..17].copy_from_slice(b"cig-codegen-0.5.1");
    let table: [(usize, usize, &[u8]); 13] = [
        (0, 8, b"CIGNCAC1"),
        (8, 4, &[1, 0, 0, 0]),
        (12, 4, &[0x14, 0x13, 0x12, 0x11]),
        (16, 4, &[2, 0, 0, 0]),
        (20, 4, &[0x3E, 0x3D, 0, 0]),
        (24, 4, &[0x34, 0x33, 0x32, 0x31]),
        (28, 4, &[0x44, 0x43, 0x42, 0x41]),
        (32, 4, &[0x54, 0x53, 0x52, 0x51]),
        (36, 4, &[0x24, 0x23, 0x22, 0x21]),
        (40, 32, &module),
        (72, 32, &name),
        (104, 8, &[0x73, 0x72, 0x71, 0x03, 0, 0, 0, 0]),
        (112, 32, &built_for),
    ];
    let mut next = 0;
    for (at, len, want) in table {
        assert_eq!(at, next, "the fields lie end to end");
        assert_eq!(want.len(), len, "the field at {at}");
        assert_eq!(&head[at..at + len], want, "the field at {at}");
        next = at + len;
    }
    assert_eq!(next, 144);
    assert_eq!(&head[144..208], &generator, "the field at 144");

    // The MAC is the header's last 32 bytes, and the header is 240.
    let mac: [u8; 32] = core::array::from_fn(|i| 0xE0 + i as u8);
    let mut whole = head.to_vec();
    whole.extend_from_slice(&mac);
    assert_eq!(whole.len(), 240);
    assert_eq!(Header::parse(&whole), Ok((header, mac)));

    // x86-64 is 1 where aarch64 is 2.
    let mut other = whole.clone();
    other[16] = 1;
    assert_eq!(Header::parse(&other).unwrap().0.arch, Arch::X86_64);
}

#[test]
fn a_row_is_forty_eight_bytes_and_the_section_follows_the_last() {
    let entry = entry();
    let bytes = entry.to_bytes().unwrap();
    assert_eq!(&bytes[208..240], &[0xAB; 32], "the header's MAC");
    #[rustfmt::skip]
    let rows: [[u8; 16]; 3] = [
        // func        offset         len            zero
        [0, 0, 0, 0,   0, 0, 0, 0,    16, 0, 0, 0,   0, 0, 0, 0],
        [3, 0, 0, 0,   16, 0, 0, 0,   8, 0, 0, 0,    0, 0, 0, 0],
        [4, 0, 0, 0,   24, 0, 0, 0,   24, 0, 0, 0,   0, 0, 0, 0],
    ];
    for (i, (want, mac)) in rows.iter().zip(0xA0u8..).enumerate() {
        let at = 240 + 48 * i;
        assert_eq!(&bytes[at..at + 16], want, "row {i}");
        assert_eq!(&bytes[at + 16..at + 48], &[mac; 32], "row {i}'s MAC");
        assert_eq!(entry.rows[i].to_bytes()[..], bytes[at..at + 48]);
    }
    let section = section();
    assert_eq!(&bytes[240 + 48 * 3..], &section[..]);
    assert_eq!(bytes.len(), 240 + 48 * 3 + section.len());
    // What a row's MAC covers before its code is the row's first twelve
    // bytes.
    assert_eq!(row_cover(4, 24, 24), bytes[240 + 96..240 + 96 + 12]);
    assert_eq!(
        row_cover(0x0102_0304, 0x0506_0708, 0x090A_0B0C),
        [4, 3, 2, 1, 8, 7, 6, 5, 0x0C, 0x0B, 0x0A, 9]
    );
}

// ----- one encoding ---------------------------------------------------------

#[test]
fn an_entry_has_one_encoding() {
    let entry = entry();
    assert_eq!(entry.rows.len(), 3);
    let bytes = entry.to_bytes().unwrap();
    assert_eq!(
        bytes.len(),
        HEADER_LEN + 3 * ROW_LEN + entry.section.len(),
        "the file is exactly its header, its rows and its section"
    );
    let (read, tables) = Entry::parse(&bytes).unwrap();
    assert_eq!(read, entry);
    assert_eq!(tables, Tables::parse(&entry.section).unwrap());
    assert_eq!(read.to_bytes().unwrap(), bytes);

    // And again from the other side, for bytes this test put together
    // itself from the parts: what is read of them writes them back.
    let section = section();
    let head = entry.header.to_bytes().unwrap();
    let mut made = head.to_vec();
    made.extend_from_slice(&entry.mac);
    for row in &entry.rows {
        made.extend_from_slice(&row.to_bytes());
    }
    made.extend_from_slice(&section);
    let (read, _) = Entry::parse(&made).unwrap();
    assert_eq!(read.to_bytes().unwrap(), made);
    assert_eq!(made, bytes);
}

#[test]
fn the_header_reads_from_a_files_first_bytes_alone() {
    let entry = entry();
    let bytes = entry.to_bytes().unwrap();
    let (header, mac) = Header::parse(&bytes[..HEADER_LEN]).unwrap();
    assert_eq!(header, entry.header);
    assert_eq!(mac, entry.mac);
    assert_eq!(header.to_bytes().unwrap()[..], bytes[..HEAD_LEN]);
    // What follows the header is not looked at.
    assert_eq!(Header::parse(&bytes), Ok((header, mac)));
    assert_eq!(
        Header::parse(&bytes[..HEADER_LEN - 1]),
        Err(CacheError::TooShort)
    );
}

// ----- the rows -------------------------------------------------------------

#[test]
fn the_rows_are_the_sections_bodies_end_to_end() {
    let ascending =
        CacheError::Rows("the bodies' offsets are not strictly ascending inside the code");
    let section = section();
    let good = Tables::parse(&section).unwrap();
    let places = extents(&good).unwrap();
    assert_eq!(places, PLACES);

    // No gap and no overlap: each starts where the last ended, the first
    // at the code's first byte, and the last ends with the code.
    let mut at = 0;
    for ((func, offset, len), body) in places.iter().zip(&good.bodies) {
        assert_eq!((*func, *offset), (body.func, body.offset));
        assert_eq!(*offset, at);
        assert!(*len > 0);
        at += len;
    }
    assert_eq!(at, good.code_len);
    assert_eq!(good.code_len, CODE_LEN);
    assert_eq!(
        tables_part(&section, &good),
        &section[CODE_LEN as usize..],
        "what is not code is the rest of the section"
    );
    assert!(tables_part(&section, &good).len() >= FOOTER_LEN);

    // One body is all of the code.
    let mut one = good.clone();
    one.bodies.truncate(1);
    assert_eq!(extents(&one).unwrap(), [(0, 0, CODE_LEN)]);

    // An offset equal to a neighbor's, before it, or at or past the
    // code's end.
    for (body, offset) in [
        (1, 0),
        (1, 24),
        (1, 40),
        (2, 16),
        (2, 8),
        (2, CODE_LEN),
        (2, CODE_LEN + 1),
        (2, u32::MAX),
        (1, u32::MAX),
    ] {
        let mut tables = good.clone();
        tables.bodies[body].offset = offset;
        assert_eq!(
            extents(&tables),
            Err(ascending.clone()),
            "body {body} at {offset}"
        );
    }
    // Code that ends at or before the last body's first byte.
    for code_len in [0, 16, 24] {
        let mut tables = good.clone();
        tables.code_len = code_len;
        assert_eq!(extents(&tables), Err(ascending.clone()), "{code_len}");
    }
    // One byte more of code is the last body's.
    let mut tables = good.clone();
    tables.code_len = 25;
    assert_eq!(extents(&tables).unwrap()[2], (4, 24, 1));
}

#[test]
fn a_first_body_that_does_not_start_the_code_is_refused() {
    let mut tables = Tables::parse(&section()).unwrap();
    tables.bodies[0].offset = 8;
    assert_eq!(
        extents(&tables),
        Err(CacheError::Rows("the first body does not start the code"))
    );
}

#[test]
fn bodies_that_are_not_in_function_order_are_refused() {
    let order = CacheError::Rows("the bodies are not in function order");
    for (body, func) in [(1, 0), (2, 3), (2, 1), (0, 3), (0, u32::MAX)] {
        let mut tables = Tables::parse(&section()).unwrap();
        tables.bodies[body].func = func;
        assert_eq!(extents(&tables), Err(order.clone()), "{body} {func}");
    }
}

#[test]
fn a_row_that_is_not_its_bodys_extent_is_refused_both_ways() {
    let rows = CacheError::Rows("they are not the section's bodies");
    // Each of a row's three numbers, in each row, one more or one less.
    for row in 0..3 {
        for field in 0..3 {
            for up in [false, true] {
                let mut entry = entry();
                let r = &mut entry.rows[row];
                let value = match field {
                    0 => &mut r.func,
                    1 => &mut r.offset,
                    _ => &mut r.len,
                };
                *value = if up {
                    *value + 1
                } else {
                    value.wrapping_sub(1)
                };
                assert_eq!(entry.to_bytes(), Err(rows.clone()), "{row} {field}");

                let mut bytes = self::entry().to_bytes().unwrap();
                let at = HEADER_LEN + row * ROW_LEN + field * 4;
                let was = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
                put_u32(
                    &mut bytes,
                    at,
                    if up { was + 1 } else { was.wrapping_sub(1) },
                );
                assert_eq!(read(&bytes), Err(rows.clone()), "{row} {field}");
            }
        }
    }
    // Two rows that changed places.
    let mut entry = entry();
    entry.rows.swap(0, 1);
    assert_eq!(entry.to_bytes(), Err(rows.clone()));
    // A row too few or too many: the header's count is not the rows'.
    let mut entry = self::entry();
    entry.rows.pop();
    assert_eq!(entry.to_bytes(), Err(CacheError::BadLength));
    entry.header.rows = 2;
    assert_eq!(entry.to_bytes(), Err(rows.clone()));
    let mut entry = self::entry();
    entry.rows.push(entry.rows[2].clone());
    assert_eq!(entry.to_bytes(), Err(CacheError::BadLength));
    entry.header.rows = 4;
    assert_eq!(entry.to_bytes(), Err(rows));
}

#[test]
fn a_reserved_byte_of_a_row_is_zero() {
    for row in 0..3 {
        for byte in 12..16 {
            let mut bytes = entry().to_bytes().unwrap();
            bytes[HEADER_LEN + row * ROW_LEN + byte] = 1;
            assert_eq!(
                read(&bytes),
                Err(CacheError::Nonzero("row")),
                "{row} {byte}"
            );
        }
    }
}

#[test]
fn an_entry_with_no_body_is_refused() {
    let none = CacheError::Rows("an entry holds at least one body");
    let mut entry = entry();
    entry.header.rows = 0;
    entry.rows.clear();
    assert_eq!(entry.header.to_bytes(), Err(none.clone()));
    assert_eq!(entry.to_bytes(), Err(none.clone()));
    let mut bytes = self::entry().to_bytes().unwrap();
    put_u32(&mut bytes, 20, 0);
    assert_eq!(read_head(&bytes), Err(none.clone()));
    assert_eq!(read(&bytes), Err(none));
}

#[test]
fn a_header_that_says_another_thing_than_its_section_is_refused_both_ways() {
    type Change = fn(&mut Header);
    let cases: [(&str, usize, Change); 4] = [
        ("interface", 12, |h| h.versions.interface += 1),
        ("section", 36, |h| h.versions.section += 1),
        ("arch", 16, |h| h.arch = Arch::Aarch64),
        ("module", 40, |h| h.module[0] ^= 1),
    ];
    for (what, at, change) in cases {
        let mut entry = entry();
        change(&mut entry.header);
        assert_eq!(entry.to_bytes(), Err(CacheError::Mismatch(what)));
        let mut bytes = self::entry().to_bytes().unwrap();
        bytes[at] += 1;
        assert_eq!(read(&bytes), Err(CacheError::Mismatch(what)));
        // The header alone is read: only the section says otherwise.
        assert!(read_head(&bytes).is_ok(), "{what}");
    }
    // A section that is none.
    let mut entry = entry();
    let last = entry.section.len() - 1;
    entry.section[last] = 1;
    assert!(matches!(entry.to_bytes(), Err(CacheError::Section(_))));
    let mut bytes = self::entry().to_bytes().unwrap();
    let last = bytes.len() - 1;
    bytes[last] = 1;
    assert!(matches!(read(&bytes), Err(CacheError::Section(_))));
}

#[test]
fn a_wrong_start_is_refused() {
    let good = entry().to_bytes().unwrap();
    for at in 0..8 {
        let mut bytes = good.clone();
        bytes[at] ^= 0x20;
        assert_eq!(read(&bytes), Err(CacheError::BadMagic), "{at}");
        assert_eq!(read_head(&bytes), Err(CacheError::BadMagic), "{at}");
    }
    // The section's own magic does not start an entry.
    let mut bytes = good.clone();
    bytes[..8].copy_from_slice(&crate::format::MAGIC);
    assert_eq!(read(&bytes), Err(CacheError::BadMagic));
    for format in [0, 2, u32::MAX] {
        let mut bytes = good.clone();
        put_u32(&mut bytes, 8, format);
        assert_eq!(read(&bytes), Err(CacheError::BadFormat(format)));
    }
    for arch in [0, 3, u32::MAX] {
        let mut bytes = good.clone();
        put_u32(&mut bytes, 16, arch);
        assert_eq!(read(&bytes), Err(CacheError::BadArch(arch)));
    }
}

// ----- the versions ---------------------------------------------------------

#[test]
fn versions_differ_by_the_first_field_that_does() {
    type Change = fn(&mut Versions);
    // In the order they are compared, each by the name a compiler's
    // answer gives it.
    let fields: [(&str, Change); 6] = [
        ("cigscript", |v| v.built_for.push('x')),
        ("lowering", |v| v.lower_version += 1),
        ("level", |v| v.lower_level += 1),
        ("bytecode", |v| v.bytecode += 1),
        ("section", |v| v.section += 1),
        ("interface", |v| v.interface += 1),
    ];
    let mine = versions();
    assert_eq!(mine.differs(&versions()), None);
    for (i, (name, change)) in fields.iter().enumerate() {
        // Alone, from either side.
        let mut theirs = versions();
        change(&mut theirs);
        assert_eq!(mine.differs(&theirs), Some(*name));
        assert_eq!(theirs.differs(&mine), Some(*name));
        // With any later one, and with all of them: still the first.
        for (_, later) in &fields[i + 1..] {
            let mut both = theirs.clone();
            later(&mut both);
            assert_eq!(mine.differs(&both), Some(*name));
        }
        let mut all = versions();
        for (_, later) in &fields[i..] {
            later(&mut all);
        }
        assert_eq!(mine.differs(&all), Some(*name));
    }
    // The generator is never compared: a cig has none.
    let mut theirs = versions();
    theirs.generator = String::new();
    assert_eq!(mine.differs(&theirs), None);
    theirs.generator = "another".to_string();
    assert_eq!(mine.differs(&theirs), None);
    assert_eq!(theirs.differs(&mine), None);
}

// ----- the two texts --------------------------------------------------------

/// `built_for` and `generator`: the field's name, where it starts, how
/// long it is, and how to set it.
type Text = (&'static str, usize, usize, fn(&mut Versions, String));

const TEXTS: [Text; 2] = [
    ("built_for", 112, 32, |v, s| v.built_for = s),
    ("generator", 144, 64, |v, s| v.generator = s),
];

#[test]
fn a_version_of_thirty_two_bytes_fits_and_one_more_is_refused() {
    for (what, at, len, set) in TEXTS {
        // The whole field, with no zero after it.
        let full = "v".repeat(len - 1) + "!";
        let mut entry = entry();
        set(&mut entry.header.versions, full.clone());
        let bytes = entry.to_bytes().unwrap();
        assert_eq!(&bytes[at..at + len], full.as_bytes(), "{what}");
        let (read, _) = Entry::parse(&bytes).unwrap();
        assert_eq!(read, entry, "{what}");
        assert_eq!(read.to_bytes().unwrap(), bytes);

        // One byte more is refused, never cut to fit.
        for long in [
            "v".repeat(len + 1),
            "v".repeat(len * 2),
            // The last character's second byte is the one too many.
            "v".repeat(len - 1) + "\u{e9}",
        ] {
            let mut entry = self::entry();
            set(&mut entry.header.versions, long);
            assert_eq!(entry.header.to_bytes(), Err(CacheError::BadText(what)));
            assert_eq!(entry.to_bytes(), Err(CacheError::BadText(what)));
        }
        // A character of two bytes that ends the field fits.
        let two = "v".repeat(len - 2) + "\u{e9}";
        let mut entry = self::entry();
        set(&mut entry.header.versions, two);
        let bytes = entry.to_bytes().unwrap();
        assert_eq!(Entry::parse(&bytes).unwrap().0, entry, "{what}");
    }
}

#[test]
fn text_is_one_to_a_field_of_bytes_with_no_control_character() {
    for (what, at, len, set) in TEXTS {
        // The writer: no text, and each kind of control character (a
        // zero, a line's end, an escape, a delete, and the two-byte
        // ones from U+0080 to U+009F).
        for bad in [
            "", "\0", "a\0", "a\nb", "\x1b[2J", "a\x7f", "a\u{80}", "\u{9b}2J", "a\u{9f}",
        ] {
            let mut entry = entry();
            set(&mut entry.header.versions, bad.to_string());
            assert_eq!(
                entry.header.to_bytes(),
                Err(CacheError::BadText(what)),
                "{what} {bad:?}"
            );
        }
        // The reader: the same, as bytes in the field; bytes that are
        // not UTF-8; a byte after the text's end that is not zero; and a
        // field of zeros.
        let good = entry().to_bytes().unwrap();
        let bad: [&[u8]; 12] = [
            b"",
            b"a\nb",
            b"\x1b[2J",
            b"a\x7f",
            b"a\xC2\x80",
            b"\xC2\x9B2J",
            b"a\xC2\x9F",
            b"a\xFF",
            b"a\xC3",
            b"\xE9",
            b"a\0b",
            b"\0a",
        ];
        for text in bad {
            let mut bytes = good.clone();
            bytes[at..at + len].fill(0);
            bytes[at..at + text.len()].copy_from_slice(text);
            assert_eq!(
                read_head(&bytes),
                Err(CacheError::BadText(what)),
                "{what} {text:?}"
            );
            assert_eq!(read(&bytes), Err(CacheError::BadText(what)));
        }
        let mut bytes = good.clone();
        bytes[at + len - 1] = b'x';
        assert_eq!(read_head(&bytes), Err(CacheError::BadText(what)));

        // What is text: a space, every other printing ASCII character,
        // and characters of two, three and four bytes.
        let fine: String = (' '..='~').take(len).collect();
        for text in [" ", fine.as_str(), "\u{a0}", "v\u{e9}\u{20ac}\u{1f600}"] {
            let mut entry = entry();
            set(&mut entry.header.versions, text.to_string());
            let bytes = entry.to_bytes().unwrap();
            assert_eq!(Entry::parse(&bytes).unwrap().0, entry, "{what} {text:?}");
        }
    }
}

// ----- hostile bytes --------------------------------------------------------

/// What is read of `bytes` is written back as `bytes`: there is one
/// encoding of an entry. Whether they were read.
fn read_then_written_is_the_same(bytes: &[u8]) -> bool {
    // Reading a header never panics either, and reads one whenever an
    // entry is read.
    let head = Header::parse(bytes);
    match Entry::parse(bytes) {
        Ok((entry, tables)) => {
            assert_eq!(entry.to_bytes().as_deref(), Ok(bytes));
            assert_eq!(Tables::parse(&entry.section).as_ref(), Ok(&tables));
            assert_eq!(head, Ok((entry.header, entry.mac)));
            true
        }
        Err(_) => false,
    }
}

#[test]
fn a_changed_byte_of_the_head_is_refused_or_changes_what_is_read() {
    let entry = entry();
    let good = entry.to_bytes().unwrap();
    let rows_end = HEADER_LEN + entry.rows.len() * ROW_LEN;

    // What an entry's own checks hold a byte of the header and rows to.
    #[derive(PartialEq, Debug)]
    enum Held {
        // Any other value is refused: the magic, the format, the
        // counts, what the section says too, a row's place and its zero.
        Fixed,
        // Any other value is another entry: what only a key or a reader
        // can check (three versions, the name, the MACs).
        Free,
        // A text: some values are refused and some are another text.
        Text,
    }
    let held = |at: usize| match at {
        24..36 | 72..104 | 208..240 => Held::Free,
        112..208 => Held::Text,
        0..240 => Held::Fixed,
        _ if (at - HEADER_LEN) % ROW_LEN >= 16 => Held::Free,
        _ => Held::Fixed,
    };

    for at in 0..rows_end {
        let mut taken = 0;
        for value in 0..=u8::MAX {
            if value == good[at] {
                continue;
            }
            let mut bytes = good.clone();
            bytes[at] = value;
            if let Ok((read, _)) = Entry::parse(&bytes) {
                assert_ne!(read, entry, "byte {at} as {value} reads as the entry");
                assert!(read_then_written_is_the_same(&bytes));
                taken += 1;
            }
        }
        match held(at) {
            Held::Fixed => assert_eq!(taken, 0, "byte {at} is held to its value"),
            Held::Free => assert_eq!(taken, 255, "byte {at} is the reader's to check"),
            Held::Text => assert!(taken < 255, "byte {at} is text"),
        }
    }

    // The section after them: a changed bit is refused or is another
    // section, and what is read is written back the same.
    let mut taken = 0;
    for at in rows_end..good.len() {
        for bit in 0..8 {
            let mut bytes = good.clone();
            bytes[at] ^= 1 << bit;
            if let Ok((read, _)) = Entry::parse(&bytes) {
                assert_ne!(read, entry, "byte {at}, bit {bit}");
                assert!(read_then_written_is_the_same(&bytes));
                taken += 1;
            }
        }
    }
    // A byte of code or a resume point's pc makes another section; most
    // of a small section's tables are held by its rows.
    assert!(taken >= CODE_LEN as usize * 8 && taken < (good.len() - rows_end) * 8);
}

#[test]
fn parse_never_reads_past_what_it_was_given() {
    let good = entry().to_bytes().unwrap();
    assert!(read(&good).is_ok());

    // Every prefix, and anything longer.
    for n in 0..good.len() {
        let prefix = &good[..n];
        let said = read(prefix);
        assert!(said.is_err(), "a prefix of {n} bytes");
        if n < HEADER_LEN {
            assert_eq!(said, Err(CacheError::TooShort), "{n}");
            assert_eq!(read_head(prefix), Err(CacheError::TooShort), "{n}");
        } else {
            assert_eq!(said, Err(CacheError::BadLength), "{n}");
        }
    }
    for more in [1, 8, ROW_LEN, FOOTER_LEN, 4096] {
        for fill in [0, 0xFF] {
            let mut bytes = good.clone();
            bytes.resize(good.len() + more, fill);
            assert_eq!(read(&bytes), Err(CacheError::BadLength), "{more} more");
        }
    }

    // A count the bytes do not hold, inside its cap.
    for rows in [1, 2, 4, 5, 1000] {
        let mut bytes = good.clone();
        put_u32(&mut bytes, 20, rows);
        assert_eq!(read(&bytes), Err(CacheError::BadLength), "{rows} rows");
    }
    let section_len = (good.len() - HEADER_LEN - 3 * ROW_LEN) as u64;
    for other in [0, 1, section_len - 1, section_len + 1, section_len + 48] {
        let mut bytes = good.clone();
        put_u64(&mut bytes, 104, other);
        assert_eq!(read(&bytes), Err(CacheError::BadLength), "{other}");
    }
    // One row fewer and 48 bytes more of section add up to the bytes,
    // and are still not the entry.
    let mut bytes = good.clone();
    put_u32(&mut bytes, 20, 2);
    put_u64(&mut bytes, 104, section_len + 48);
    assert!(matches!(read(&bytes), Err(CacheError::Section(_))));

    // A count past its cap is refused by its own error, from the header
    // alone: whatever follows is not looked at and nothing is sized by
    // the count.
    let bodies = Err(CacheError::TooMany("bodies"));
    let section = Err(CacheError::TooMany("bytes of section"));
    for rows in [MAX_ROWS + 1, MAX_ROWS * 2, u32::MAX] {
        let mut bytes = good.clone();
        put_u32(&mut bytes, 20, rows);
        assert_eq!(read_head(&bytes[..HEADER_LEN]), bodies, "{rows}");
        assert_eq!(read(&bytes[..HEADER_LEN]), bodies, "{rows}");
        assert_eq!(read(&bytes), bodies, "{rows}");
    }
    for len in [MAX_SECTION + 1, 1 << 32, 1 << 63, u64::MAX] {
        let mut bytes = good.clone();
        put_u64(&mut bytes, 104, len);
        assert_eq!(read_head(&bytes[..HEADER_LEN]), section, "{len}");
        assert_eq!(read(&bytes[..HEADER_LEN]), section, "{len}");
        assert_eq!(read(&bytes), section, "{len}");
    }
    // Both at their largest: the lengths are never added up.
    let mut bytes = good.clone();
    put_u32(&mut bytes, 20, u32::MAX);
    put_u64(&mut bytes, 104, u64::MAX);
    assert_eq!(read(&bytes), bodies);

    // At its cap a count is read, and the bytes are held to it.
    let mut bytes = good.clone();
    put_u32(&mut bytes, 20, MAX_ROWS);
    assert_eq!(Header::parse(&bytes).unwrap().0.rows, MAX_ROWS);
    assert_eq!(read(&bytes), Err(CacheError::BadLength));
    let mut bytes = good.clone();
    put_u64(&mut bytes, 104, MAX_SECTION);
    assert_eq!(Header::parse(&bytes).unwrap().0.section_len, MAX_SECTION);
    assert_eq!(read(&bytes), Err(CacheError::BadLength));

    // The cap is a cap, not a guess at the length: a file that does
    // hold one row more than an entry may is refused for the count.
    let mut bytes = good[..HEADER_LEN].to_vec();
    put_u32(&mut bytes, 20, MAX_ROWS + 1);
    put_u64(&mut bytes, 104, 0);
    bytes.resize(HEADER_LEN + (MAX_ROWS as usize + 1) * ROW_LEN, 0);
    assert_eq!(read(&bytes), bodies);

    // The writer holds to the same caps.
    let mut entry = entry();
    entry.header.rows = MAX_ROWS + 1;
    assert_eq!(entry.header.to_bytes(), Err(CacheError::TooMany("bodies")));
    assert_eq!(entry.to_bytes(), Err(CacheError::TooMany("bodies")));
    let mut entry = self::entry();
    entry.header.section_len = MAX_SECTION + 1;
    assert_eq!(
        entry.to_bytes(),
        Err(CacheError::TooMany("bytes of section"))
    );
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
}

#[test]
fn entries_changed_at_random_never_panic_and_what_is_taken_is_canonical() {
    let good = entry().to_bytes().unwrap();
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut taken = 0;
    for _ in 0..20_000 {
        let mut b = good.clone();
        // Up to four bytes changed, anywhere.
        for _ in 0..1 + rng.below(4) {
            let at = rng.below(b.len() as u64) as usize;
            b[at] = rng.next() as u8;
        }
        // And, one time in four, cut short or made longer.
        match rng.below(8) {
            0 => b.truncate(rng.below(b.len() as u64) as usize),
            1 => b.extend((0..rng.below(100)).map(|_| 0)),
            _ => {}
        }
        taken += usize::from(read_then_written_is_the_same(&b));
    }
    assert!(taken > 0 && taken < 20_000, "{taken}");
}

#[test]
fn numbers_at_their_edges_never_panic_the_reader() {
    // Every number of the header, of the rows and of the section's
    // footer, at the values a sum or a product would overflow at.
    let good = entry().to_bytes().unwrap();
    let rows_end = HEADER_LEN + 3 * ROW_LEN;
    let footer = good.len() - FOOTER_LEN;
    let mut places: Vec<usize> = (8..40).step_by(4).chain([104, 108]).collect();
    places.extend(
        (HEADER_LEN..rows_end)
            .step_by(4)
            .filter(|at| (at - HEADER_LEN) % ROW_LEN < 16),
    );
    places.extend((footer + 8..footer + 32).step_by(4));
    places.extend((footer + 64..footer + 80).step_by(4));
    let edges = [
        0,
        1,
        2,
        47,
        48,
        49,
        0xFFFF,
        0x1_0000,
        0x1_0001,
        0x0400_0000,
        0x0400_0001,
        0x7FFF_FFFF,
        0x8000_0000,
        u32::MAX - 1,
        u32::MAX,
    ];
    let mut taken = 0;
    for (i, at) in places.iter().enumerate() {
        for value in edges {
            let mut b = good.clone();
            put_u32(&mut b, *at, value);
            taken += usize::from(read_then_written_is_the_same(&b));
            // And with a second number at an edge too.
            for other in &places[i + 1..] {
                let mut both = b.clone();
                put_u32(&mut both, *other, value);
                taken += usize::from(read_then_written_is_the_same(&both));
            }
        }
    }
    // The three versions only a reader checks take any value.
    assert!(taken >= 3 * edges.len(), "{taken}");
}

// ----- what the errors say --------------------------------------------------

#[test]
fn every_error_says_what_is_wrong() {
    let section = CacheError::Section(Tables::parse(&[]).unwrap_err());
    let said = [
        (CacheError::TooShort, "it is shorter than an entry's header"),
        (CacheError::BadMagic, "it does not start as an entry does"),
        (
            CacheError::BadFormat(9),
            "its format is 9, and this reads 1",
        ),
        (CacheError::BadArch(7), "its architecture code 7 names none"),
        (
            CacheError::TooMany("bodies"),
            "it holds more bodies than an entry may",
        ),
        (
            CacheError::BadLength,
            "its header, rows and section do not add up to it",
        ),
        (
            CacheError::Nonzero("row"),
            "a reserved byte of a row is not zero",
        ),
        (
            CacheError::BadText("built_for"),
            "its `built_for` is not text as an entry writes it",
        ),
        (
            CacheError::Rows("they are not the section's bodies"),
            "its rows: they are not the section's bodies",
        ),
        (
            CacheError::Mismatch("module"),
            "its header and its section disagree on the module",
        ),
    ];
    for (error, text) in said {
        assert_eq!(error.to_string(), text);
    }
    assert!(section.to_string().starts_with("its section: "));
    let _: &dyn std::error::Error = &section;
}
