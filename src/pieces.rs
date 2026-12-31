// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Section `pieces`: what a stage `c` program's machine code is checked by, a
//! piece at a time (decision 0051).
//!
//! The section table has one sha256 for the whole of section `native`. A start
//! that went by it read all the code there is: 6 MB in a large program, of which
//! it then ran four functions of six hundred. So a program says beside it what each stretch of
//! that code hashes to. A start checks the tables at the section's end, and a
//! stretch when the first function in it is wanted.
//!
//! ```text
//! piece       u32, how long each piece is but the last
//! code        u32, how many bytes of code the section `native` begins with
//! end         32 bytes: BLAKE3 of that section from there on
//! pieces      32 bytes each: BLAKE3 of each piece of the code, in their order
//! ```
//!
//! Integers are little-endian. The body is what [`append2`](crate::program::append2)
//! makes of the section `native` it is given, whatever it is given beside that: the same
//! code gives the same bytes. The table's sha256 of this section is checked before
//! anything here is believed, and the program's head covers the table. A program
//! without the section has its native code read whole, as before there was one.

/// The section's id in a program's table.
pub const SECTION: &str = "pieces";
/// The body's version this cig writes and reads.
pub const VERSION: u16 = 1;
/// How long a piece is. It's a multiple of the page of most systems, and where a page is
/// longer several pieces are taken at once. A function's code is some 10 KiB in a large
/// program, and what is hashed for it beside its own is at most two pieces less a byte.
pub const PIECE: u32 = 16 << 10;
/// The bytes before the first piece's hash.
const HEAD: usize = 40;

/// What the section says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pieces {
    /// How long each piece is but the last.
    piece: u32,
    /// How many bytes of code there are.
    code: u32,
    /// The hash of what comes behind the code.
    end: [u8; 32],
    /// The hash of each piece of the code.
    each: Vec<[u8; 32]>,
}

impl Pieces {
    /// Of a section `native`'s body. `None` for bytes that end in no footer of one, or have
    /// no code.
    pub fn of(native: &[u8]) -> Option<Pieces> {
        let tables = cig_native::Tables::parse(native).ok()?;
        let code = tables.code_len;
        let (pieces, end) = native.split_at_checked(code as usize)?;
        (code != 0).then(|| Pieces {
            piece: PIECE,
            code,
            end: hash(end),
            each: pieces.chunks(PIECE as usize).map(hash).collect(),
        })
    }

    /// The section's body.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEAD + 32 * self.each.len());
        out.extend_from_slice(&self.piece.to_le_bytes());
        out.extend_from_slice(&self.code.to_le_bytes());
        out.extend_from_slice(&self.end);
        self.each.iter().for_each(|one| out.extend_from_slice(one));
        out
    }

    /// Of the section's body, for a section `native` of `len` bytes.
    pub fn parse(body: &[u8], len: u64) -> Result<Pieces, String> {
        let wrong = |what: &str| format!("section `pieces` {what}");
        let Some((head, each)) = body.split_at_checked(HEAD) else {
            return Err(wrong("is too short"));
        };
        let number = |at: usize| {
            let mut four = [0; 4];
            four.copy_from_slice(&head[at..at + 4]);
            u32::from_le_bytes(four)
        };
        let (piece, code) = (number(0), number(4));
        if !piece.is_power_of_two() || piece < 4096 {
            return Err(wrong("has pieces of a length that is no page's"));
        }
        if code == 0 || u64::from(code) > len {
            return Err(wrong("is of another section `native`"));
        }
        if each.len() != 32 * code.div_ceil(piece) as usize {
            return Err(wrong("has not one hash for each piece"));
        }
        let one = |hash: &[u8]| {
            let mut one = [0; 32];
            one.copy_from_slice(hash);
            one
        };
        Ok(Pieces {
            piece,
            code,
            end: one(&head[8..]),
            each: each.chunks_exact(32).map(one).collect(),
        })
    }

    /// How long each piece is but the last.
    pub fn piece(&self) -> usize {
        self.piece as usize
    }

    /// How many bytes of code there are.
    pub fn code(&self) -> u32 {
        self.code
    }

    /// Whether `end` is what comes behind the code.
    pub fn is_the_end(&self, end: &[u8]) -> bool {
        hash(end) == self.end
    }

    /// Whether `bytes` are the code from byte `at` on, the first of a piece: whole pieces, or
    /// up to the code's end.
    pub fn are_right(&self, at: usize, bytes: &[u8]) -> bool {
        let piece = self.piece();
        let to = at.checked_add(bytes.len());
        let is_whole =
            |to: usize| to == self.code as usize || to % piece == 0 && to < self.code as usize;
        if at % piece != 0 || bytes.is_empty() || !to.is_some_and(is_whole) {
            return false;
        }
        let each = self.each.iter().skip(at / piece);
        bytes
            .chunks(piece)
            .zip(each)
            .all(|(one, is)| hash(one) == *is)
    }
}

fn hash(bytes: &[u8]) -> [u8; 32] {
    *blake3::hash(bytes).as_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A section with so many bytes of code, none of which is ever run.
    fn native(code: usize) -> Vec<u8> {
        let arch = cig_native::Arch::host().unwrap_or(cig_native::Arch::X86_64);
        let section = cig_native::Section {
            arch,
            rule: cig_native::Rule::None,
            module: [7; 32],
            code: (0..code).map(|n| (n % 251) as u8).collect(),
            entries: Vec::new(),
            sites: Vec::new(),
            bodies: Vec::new(),
        };
        section.to_bytes().expect("a section")
    }

    #[test]
    fn it_says_of_each_piece_what_it_is_and_of_the_end() {
        let piece = PIECE as usize;
        for code in [4, piece - 4, piece, piece + 4, 5 * piece, 5 * piece + 400] {
            let native = native(code);
            let made = Pieces::of(&native).expect("of a section");
            let read = Pieces::parse(&made.to_bytes(), native.len() as u64);
            assert_eq!(read.as_ref(), Ok(&made), "{code}");
            assert_eq!((made.piece(), made.code() as usize), (piece, code));
            assert!(made.is_the_end(&native[code..]));
            assert!(!made.is_the_end(&native[code + 1..]));
            // Any run of whole pieces, and the last one however long it is.
            for from in (0..code).step_by(piece) {
                for to in (from + 1..=code).filter(|to| to % piece == 0 || *to == code) {
                    assert!(made.are_right(from, &native[from..to]), "{from}..{to}");
                    let mut other = native[from..to].to_vec();
                    let last = other.len() - 1;
                    other[last] ^= 1;
                    assert!(!made.are_right(from, &other), "{from}..{to}");
                }
            }
            // No part of a piece, none that begins in one, nothing behind the code, and not
            // nothing.
            assert!(!made.are_right(0, &native[..code.min(piece) - 1]));
            assert!(!made.are_right(1, &native[1..code]));
            assert!(!made.are_right(0, &native));
            assert!(!made.are_right(0, &[]));
            assert!(!made.are_right(usize::MAX - piece + 1, &native[..code]));
        }
    }

    #[test]
    fn what_is_no_section_of_pieces_is_refused() {
        let native = native(3 * PIECE as usize);
        let (len, made) = (
            native.len() as u64,
            Pieces::of(&native).expect("of a section"),
        );
        let good = made.to_bytes();
        let with = |at: usize, four: u32| {
            let mut bytes = good.clone();
            bytes[at..at + 4].copy_from_slice(&four.to_le_bytes());
            bytes
        };
        for (bytes, len, what) in [
            (good[..HEAD - 1].to_vec(), len, "too short"),
            (good[..good.len() - 1].to_vec(), len, "one hash for each"),
            ([&good[..], &[0; 32]].concat(), len, "one hash for each"),
            (with(0, 0), len, "no page's"),
            (with(0, 2048), len, "no page's"),
            (with(0, PIECE + 1), len, "no page's"),
            (with(4, 0), len, "another section"),
            (good.clone(), u64::from(made.code()) - 1, "another section"),
        ] {
            let refused = Pieces::parse(&bytes, len).expect_err(what);
            assert!(refused.contains(what), "{refused}");
        }
        assert_eq!(Pieces::of(&native[..native.len() - 1]), None);
        assert_eq!(Pieces::of(b""), None);
    }
}
