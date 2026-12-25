// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! An entry of the tin's native cache: the layout of its file, and
//! nothing that needs a key.
//!
//! `cig cherry warm` keeps a script's native code in the tin, one file
//! for each bytecode module, and a later `cig run` loads it. The file
//! is a header, the rows, and then a stage `c` section
//! ([`crate::format`]) exactly as [`Section::to_bytes`] wrote it: the
//! script's typed entries, when it has any, and its bodies:
//!
//! ```text
//! offset  length  field
//!      0       8  MAGIC
//!      8       4  FORMAT
//!     12       4  interface      the code's INTERFACE
//!     16       4  arch           Arch::as_u32
//!     20       4  rows           how many rows
//!     24       4  bytecode       the version of the bytecode format the module is in
//!     28       4  lower_version  the lowering's version
//!     32       4  lower_level    the lowering's level
//!     36       4  section        VERSION of the section inside
//!     40      32  module         the BLAKE3 in the bytecode module's header
//!     72      32  name           the entry's own name in the cache
//!    104       8  section_len
//!    112      32  built_for      the version of cig the code was made for
//!    144      64  generator      what made the code
//!    208      32  profile        the BLAKE3 of the profile the code was compiled from
//!    240      32  maker          which compiler made the code
//!    272      32  mac            the header's MAC
//!    304  48 x rows              a row: func, offset, len, tried, then its MAC
//!      .     section_len         the section
//! ```
//!
//! Every integer is little-endian. `built_for` and `generator` are
//! text, at least one byte, with no control character, padded with
//! zeros to their field.
//!
//! **`profile` says which profile the code was compiled from.** It is
//! the BLAKE3 of the profile's bytes as `cig` handed them to the
//! compiler ([`crate::profile`]'s canonical bytes, so two profiles
//! that hold the same things have one hash), and 32 zeros
//! ([`NO_PROFILE`]) for code compiled from none. It is recorded and
//! not compared: a reader has no profile to hold it to, and takes any
//! 32 bytes there. The header's MAC covers it as it covers every field.
//!
//! **`maker` says which compiler made the code.** `generator` is the
//! compiler's own text for itself, kept for people; two builds of a
//! compiler can give the same text, so it identifies neither. `maker`
//! is a BLAKE3 that `cig` computes over the compiler's executable and
//! what it answered when asked for its versions: another executable is
//! another maker, whatever it says of itself. This module records it
//! and compares it with nothing, and takes any 32 bytes there: the
//! cache in `cig` holds it to the compiler this machine trusts. It lies
//! last before the MAC, so the header's MAC covers it as it covers
//! every field.
//!
//! **A row gives one extent of the code and its own MAC.** A section
//! records where a body starts and not where it ends, so the rows say
//! it ([`extents`]): a body runs from its offset to the next body's,
//! and the last to the end of the code. A body has no relocation and
//! calls the runtime only through the context it is handed, so one
//! body's bytes stand alone: they can be checked, and loaded, without
//! the others.
//!
//! **The typed entries' code is one unit, and has one row: the first.**
//! Typed entries call one another directly, so their code cannot be
//! checked or loaded a function at a time. It is the start of a
//! section's code, before the first body, as the code generator lays a
//! section out. When the tables hold an entry the first row is that
//! unit's: its `func` is [`UNIT`], its offset 0, and its length where
//! the first body starts, or the code's length when there is no body.
//! Every entry's offset lies inside it. With no entry there is no such
//! row and the first body starts the code. Either way the rows cover
//! the code in order, with no gap and no overlap, and none is empty.
//!
//! **A row says whether its body is there to be tried.** A compiler's
//! rule may refuse a function native code that would be faster, and
//! only a run can tell. So an entry may hold one body that no rule
//! asked for: a run keeps that function on its bytecode, times it both
//! ways, and says what it found (`cig`'s decision 0023). The row's
//! fourth word is 1 for that body and 0 for every other; any other
//! value is refused. At most one row of an entry has it, and never the
//! unit's: one function is tried at a time, and typed entries cannot be
//! left for a turn. The word is under the header's MAC with the rest of
//! the row, so it is part of which build an entry is.
//!
//! **Format 4 is format 3 with that word in use.** In format 3 it was
//! reserved and zero. Every field lies where it lay.
//!
//! **Format 3 is format 2 with `maker` in the header.** Format 2's
//! header has no such field and no free byte: its fields run to its
//! MAC at byte 240, and its rows begin at 272. The field takes the 32
//! bytes after `profile`, so the MAC and everything after it lie 32
//! bytes later, and every field before it is where it is in format 2.
//! A row, a row's MAC, the rows' order and the section are the same in
//! both, for an entry with a unit and for one without. Format 1 is
//! format 2 without `profile`. An entry of an earlier format is
//! refused by its format number ([`CacheError::BadFormat`]), before
//! anything else of it is read, as a format 4 entry is by a reader of
//! any of them: none reads another's bytes as its own. An entry of
//! format 2 or 1 names no maker, so there is nothing to hold it to.
//!
//! **What the MACs cover is stated here; the key is not here.** A row's
//! MAC covers the entry's name, [`row_cover`] and that extent's code.
//! The header's MAC covers the header's first 272 bytes, every row, and
//! the part of the section that is not code ([`tables_part`]), which
//! holds the entry table and the sites. So every byte of the file is
//! under a MAC, and a body's bytes, and the unit's, are under their
//! own. The cache in `cig` computes and checks them with a key of its
//! own; this module never sees it.
//!
//! **This is not the stage `c` section's format, and does not change
//! it.** The section inside keeps its magic, its `VERSION` and its
//! `INTERFACE`. A program carries its section in its own file and maps
//! it from there; an entry is never mapped from its file.
//!
//! **An entry has exactly one encoding,** as a section has: `parse` of
//! what `to_bytes` wrote gives the entry back, and `to_bytes` of what
//! `parse` read gives the same bytes. An entry is hostile data to the
//! reader: it never panics, never reads out of bounds, and allocates
//! nothing the entry's own length does not bound.
//!
//! [`Section::to_bytes`]: crate::format::Section::to_bytes

#![forbid(unsafe_code)]

use crate::format::{Arch, FormatError, Tables, INTERFACE, VERSION};
use core::fmt;

/// An entry's first eight bytes.
pub const MAGIC: [u8; 8] = *b"CIGNCAC1";

/// The format of the entry this module writes and reads. 4 since a row
/// says whether its body is there to be tried; an entry of an earlier
/// format is refused.
pub const FORMAT: u32 = 4;

/// The header's length, its MAC included.
pub const HEADER_LEN: usize = 304;

/// A row's length.
pub const ROW_LEN: usize = 48;

/// A MAC's length.
pub const MAC_LEN: usize = 32;

/// The most rows an entry holds, the unit's row counted with the
/// bodies': a reader allocates no more, and a run maps no more. Each
/// row a run uses is a mapping of its own, and a process may hold only
/// so many (Linux's `vm.max_map_count`, 65,530 where it was never
/// raised). This is a quarter of that, so a run that used every row of
/// an entry still leaves the rest of the process its mappings.
pub const MAX_ROWS: u32 = 1 << 14;

/// The longest section an entry holds: a reader allocates no more.
pub const MAX_SECTION: u64 = 64 << 20;

/// The length of the header's `built_for` field.
pub const BUILT_FOR_LEN: usize = 32;

/// The length of the header's `generator` field.
pub const GENERATOR_LEN: usize = 64;

/// The length of the header's `profile` field: a BLAKE3 hash.
pub const PROFILE_LEN: usize = 32;

/// The header's `profile` for code compiled from no profile.
pub const NO_PROFILE: [u8; PROFILE_LEN] = [0; PROFILE_LEN];

/// The length of the header's `maker` field: a BLAKE3 hash.
pub const MAKER_LEN: usize = 32;

/// The header without its MAC: what [`Header::to_bytes`] writes.
pub const HEAD_LEN: usize = HEADER_LEN - MAC_LEN;

const AT_BUILT_FOR: usize = 112;
const AT_GENERATOR: usize = AT_BUILT_FOR + BUILT_FOR_LEN;
const AT_PROFILE: usize = AT_GENERATOR + GENERATOR_LEN;
const AT_MAKER: usize = AT_PROFILE + PROFILE_LEN;
const _: () = assert!(AT_MAKER + MAKER_LEN == HEAD_LEN);

/// What an entry, a compiler and a cig each say of themselves. An
/// entry is used only where every field but `generator` is the
/// reader's own. Which compiler made an entry is not here: that is the
/// header's `maker`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Versions {
    /// [`INTERFACE`]: the context's layout and the body's signature.
    pub interface: u32,
    /// [`VERSION`]: the format of the section.
    pub section: u32,
    /// The version of the bytecode format.
    pub bytecode: u32,
    /// The lowering's version: it changes whenever the bytecode made
    /// for a given script can change.
    pub lower_version: u32,
    /// The lowering's level.
    pub lower_level: u32,
    /// The version of cig: at most [`BUILT_FOR_LEN`] bytes.
    pub built_for: String,
    /// What made the code: at most [`GENERATOR_LEN`] bytes. A cig has
    /// none and says `""`.
    pub generator: String,
}

impl Versions {
    /// The first field of `self` that is not `other`'s, by the name a
    /// compiler's answer gives it: `"cigscript"`, `"lowering"`,
    /// `"level"`, `"bytecode"`, `"section"` or `"interface"`.
    /// `generator` is not compared: a cig has none to compare with.
    pub fn differs(&self, other: &Versions) -> Option<&'static str> {
        if self.built_for != other.built_for {
            Some("cigscript")
        } else if self.lower_version != other.lower_version {
            Some("lowering")
        } else if self.lower_level != other.lower_level {
            Some("level")
        } else if self.bytecode != other.bytecode {
            Some("bytecode")
        } else if self.section != other.section {
            Some("section")
        } else if self.interface != other.interface {
            Some("interface")
        } else {
            None
        }
    }
}

/// An entry's header, without its MAC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    /// What the code was made by and for.
    pub versions: Versions,
    /// The machine the code is for.
    pub arch: Arch,
    /// How many rows the entry holds: one for each body, and one more
    /// for the entries' unit when the section has an entry. At least
    /// one.
    pub rows: u32,
    /// The BLAKE3 in the header of the bytecode module the code was
    /// compiled from.
    pub module: [u8; 32],
    /// The entry's own name in the cache, so that a file put under
    /// another name is refused.
    pub name: [u8; 32],
    /// The section's length.
    pub section_len: u64,
    /// The BLAKE3 of the profile the code was compiled from, as its
    /// bytes were handed to the compiler; [`NO_PROFILE`] for code
    /// compiled from none. Any 32 bytes are a header's: it is recorded,
    /// and nothing is held to it.
    pub profile: [u8; PROFILE_LEN],
    /// Which compiler made the code: the BLAKE3 `cig` computed over the
    /// compiler's executable and its answer for its versions. Any 32
    /// bytes are a header's: it is recorded here, and the cache in `cig`
    /// holds it to the compiler its machine trusts.
    pub maker: [u8; MAKER_LEN],
}

/// One row: a body's, or the entries' unit's. Which function the body
/// is for, where the extent lies in the section's code, and the MAC of
/// exactly that code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// The function's index in the bytecode module; [`UNIT`] in the
    /// unit's row.
    pub func: u32,
    /// The offset of the extent's first byte in the code.
    pub offset: u32,
    /// The extent's length in bytes.
    pub len: u32,
    /// The body is there to be tried: no rule asked for it, and a run
    /// keeps its function on the bytecode until it has timed both. At
    /// most one row of an entry, and never the unit's.
    pub tried: bool,
    /// The extent's MAC.
    pub mac: [u8; MAC_LEN],
}

/// An entry, whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The header.
    pub header: Header,
    /// The header's MAC.
    pub mac: [u8; MAC_LEN],
    /// The unit's row, when the section has an entry; then a row a
    /// body, in function order.
    pub rows: Vec<Row>,
    /// The section, as [`Section::to_bytes`](crate::format::Section::to_bytes)
    /// wrote it.
    pub section: Vec<u8>,
}

/// Why bytes are not an entry, or an [`Entry`] is not one
/// [`Entry::to_bytes`] writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CacheError {
    /// Shorter than a header.
    TooShort,
    /// It does not start with [`MAGIC`].
    BadMagic,
    /// The format is not [`FORMAT`]: the one found.
    BadFormat(u32),
    /// The architecture's code names none: the code found.
    BadArch(u32),
    /// More than an entry holds: `"bodies"` (its rows, the unit's
    /// counted with the bodies') or `"bytes of section"`.
    TooMany(&'static str),
    /// The header, the rows and the section do not add up to the
    /// entry, or a count is not what it counts.
    BadLength,
    /// A reserved byte is not zero: `"row"`. A row's fourth word is 0
    /// or 1, and this is any other value there.
    Nonzero(&'static str),
    /// A text field is empty, too long, not UTF-8, holds a control
    /// character, or is not padded with zeros: `"built_for"` or
    /// `"generator"`.
    BadText(&'static str),
    /// The rows are not the extents of the section's code, or the
    /// section's code has none an entry holds: what is wrong.
    Rows(&'static str),
    /// The section inside is not one: why.
    Section(FormatError),
    /// The header says one thing and the section another: `"arch"`,
    /// `"module"`, `"interface"` or `"section"`.
    Mismatch(&'static str),
}

impl fmt::Display for CacheError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CacheError::TooShort => f.write_str("it is shorter than an entry's header"),
            CacheError::BadMagic => f.write_str("it does not start as an entry does"),
            CacheError::BadFormat(found) => {
                write!(f, "its format is {found}, and this reads {FORMAT}")
            }
            CacheError::BadArch(found) => write!(f, "its architecture code {found} names none"),
            CacheError::TooMany(what) => write!(f, "it holds more {what} than an entry may"),
            CacheError::BadLength => {
                f.write_str("its header, rows and section do not add up to it")
            }
            CacheError::Nonzero(what) => write!(f, "a reserved byte of a {what} is not zero"),
            CacheError::BadText(what) => {
                write!(f, "its `{what}` is not text as an entry writes it")
            }
            CacheError::Rows(what) => write!(f, "its rows: {what}"),
            CacheError::Section(e) => write!(f, "its section: {e}"),
            CacheError::Mismatch(what) => {
                write!(f, "its header and its section disagree on the {what}")
            }
        }
    }
}

impl std::error::Error for CacheError {}

fn put32(out: &mut [u8], at: usize, v: u32) {
    for (d, s) in out.iter_mut().skip(at).zip(v.to_le_bytes()) {
        *d = s;
    }
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    let mut v = [0u8; 4];
    for (d, s) in v.iter_mut().zip(b.iter().skip(at)) {
        *d = *s;
    }
    u32::from_le_bytes(v)
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    let mut v = [0u8; 8];
    for (d, s) in v.iter_mut().zip(b.iter().skip(at)) {
        *d = *s;
    }
    u64::from_le_bytes(v)
}

fn bytes32_at(b: &[u8], at: usize) -> [u8; 32] {
    let mut v = [0u8; 32];
    for (d, s) in v.iter_mut().zip(b.iter().skip(at)) {
        *d = *s;
    }
    v
}

/// What a text field may hold: at least one character, and no control
/// character, whether it is one byte (below U+0020, and U+007F) or two
/// (U+0080 to U+009F).
fn is_text(text: &str) -> bool {
    !text.is_empty() && !text.chars().any(char::is_control)
}

fn put_text(field: &mut [u8], text: &str, what: &'static str) -> Result<(), CacheError> {
    let bytes = text.as_bytes();
    if bytes.len() > field.len() || !is_text(text) {
        return Err(CacheError::BadText(what));
    }
    for (d, s) in field.iter_mut().zip(bytes) {
        *d = *s;
    }
    Ok(())
}

fn text_at(field: &[u8], what: &'static str) -> Result<String, CacheError> {
    let len = field.iter().position(|b| *b == 0).unwrap_or(field.len());
    let (text, pad) = field.split_at(len);
    if pad.iter().any(|b| *b != 0) {
        return Err(CacheError::BadText(what));
    }
    match core::str::from_utf8(text) {
        Ok(text) if is_text(text) => Ok(text.to_owned()),
        _ => Err(CacheError::BadText(what)),
    }
}

impl Header {
    /// What a header's counts may not pass, and that it has a row.
    fn check(&self) -> Result<(), CacheError> {
        if self.rows == 0 {
            return Err(CacheError::Rows("an entry holds at least one body"));
        }
        if self.rows > MAX_ROWS {
            return Err(CacheError::TooMany("bodies"));
        }
        if self.section_len > MAX_SECTION {
            return Err(CacheError::TooMany("bytes of section"));
        }
        Ok(())
    }

    /// The header's first [`HEAD_LEN`] bytes: all of it but its MAC,
    /// and what its MAC covers first. Refuses a header
    /// [`Header::parse`] would refuse.
    pub fn to_bytes(&self) -> Result<[u8; HEAD_LEN], CacheError> {
        self.check()?;
        let mut out = [0u8; HEAD_LEN];
        for (d, s) in out.iter_mut().zip(MAGIC) {
            *d = s;
        }
        let v = &self.versions;
        for (at, value) in [
            (8, FORMAT),
            (12, v.interface),
            (16, self.arch.as_u32()),
            (20, self.rows),
            (24, v.bytecode),
            (28, v.lower_version),
            (32, v.lower_level),
            (36, v.section),
        ] {
            put32(&mut out, at, value);
        }
        for (d, s) in out.iter_mut().skip(40).zip(self.module) {
            *d = s;
        }
        for (d, s) in out.iter_mut().skip(72).zip(self.name) {
            *d = s;
        }
        for (d, s) in out.iter_mut().skip(104).zip(self.section_len.to_le_bytes()) {
            *d = s;
        }
        let (_, texts) = out.split_at_mut(AT_BUILT_FOR);
        let (built_for, rest) = texts.split_at_mut(BUILT_FOR_LEN);
        let (generator, hashes) = rest.split_at_mut(GENERATOR_LEN);
        let (profile, maker) = hashes.split_at_mut(PROFILE_LEN);
        put_text(built_for, &v.built_for, "built_for")?;
        put_text(generator, &v.generator, "generator")?;
        for (d, s) in profile.iter_mut().zip(self.profile) {
            *d = s;
        }
        for (d, s) in maker.iter_mut().zip(self.maker) {
            *d = s;
        }
        Ok(out)
    }

    /// A header and its MAC, from an entry's first [`HEADER_LEN`]
    /// bytes; what follows them in `head` is not looked at. Nothing is
    /// held against a reader's own versions here: that is the
    /// reader's to do ([`Versions::differs`]).
    pub fn parse(head: &[u8]) -> Result<(Header, [u8; MAC_LEN]), CacheError> {
        let Some(head) = head.first_chunk::<HEADER_LEN>() else {
            return Err(CacheError::TooShort);
        };
        if !head.starts_with(&MAGIC) {
            return Err(CacheError::BadMagic);
        }
        let format = u32_at(head, 8);
        if format != FORMAT {
            return Err(CacheError::BadFormat(format));
        }
        let arch = u32_at(head, 16);
        let arch = Arch::from_u32(arch).ok_or(CacheError::BadArch(arch))?;
        let (_, texts) = head.split_at(AT_BUILT_FOR);
        let (built_for, rest) = texts.split_at(BUILT_FOR_LEN);
        let (generator, _) = rest.split_at(GENERATOR_LEN);
        let header = Header {
            versions: Versions {
                interface: u32_at(head, 12),
                section: u32_at(head, 36),
                bytecode: u32_at(head, 24),
                lower_version: u32_at(head, 28),
                lower_level: u32_at(head, 32),
                built_for: text_at(built_for, "built_for")?,
                generator: text_at(generator, "generator")?,
            },
            arch,
            rows: u32_at(head, 20),
            module: bytes32_at(head, 40),
            name: bytes32_at(head, 72),
            section_len: u64_at(head, 104),
            profile: bytes32_at(head, AT_PROFILE),
            maker: bytes32_at(head, AT_MAKER),
        };
        header.check()?;
        Ok((header, bytes32_at(head, HEAD_LEN)))
    }
}

impl Row {
    /// The row as it lies in an entry.
    pub fn to_bytes(&self) -> [u8; ROW_LEN] {
        let mut out = [0u8; ROW_LEN];
        put32(&mut out, 0, self.func);
        put32(&mut out, 4, self.offset);
        put32(&mut out, 8, self.len);
        put32(&mut out, 12, u32::from(self.tried));
        for (d, s) in out.iter_mut().skip(16).zip(self.mac) {
            *d = s;
        }
        out
    }

    /// A row, from the [`ROW_LEN`] bytes it lies in. Refused: bytes of
    /// another length, and a fourth word that is neither 0 nor 1. What
    /// the row says is held to nothing here, a `func` of [`UNIT`]
    /// included: a reader holds it to the section ([`extents`]), to the
    /// other rows ([`tried_of`]) and to its MAC.
    pub fn parse(row: &[u8]) -> Result<Row, CacheError> {
        if row.len() != ROW_LEN {
            return Err(CacheError::BadLength);
        }
        let tried = match u32_at(row, 12) {
            0 => false,
            1 => true,
            _ => return Err(CacheError::Nonzero("row")),
        };
        Ok(Row {
            func: u32_at(row, 0),
            offset: u32_at(row, 4),
            len: u32_at(row, 8),
            tried,
            mac: bytes32_at(row, 16),
        })
    }
}

/// The function whose body is there to be tried, by `rows`: `None`
/// where no row says so. Refused: two rows that say so, and the unit's
/// row saying so. One function is tried at a time, and the typed
/// entries call one another, so they cannot be left for a turn.
pub fn tried_of(rows: &[Row]) -> Result<Option<u32>, CacheError> {
    let mut tried = rows.iter().filter(|row| row.tried);
    let Some(first) = tried.next() else {
        return Ok(None);
    };
    if first.func == UNIT {
        return Err(CacheError::Rows("the entries' unit is there to be tried"));
    }
    if tried.next().is_some() {
        return Err(CacheError::Rows("two bodies are there to be tried"));
    }
    Ok(Some(first.func))
}

/// The `func` of the row that is the entries' unit. No body has it.
pub const UNIT: u32 = u32::MAX;

/// Each row's place in a section's code, from the section's tables:
/// the unit first, `(UNIT, 0, len)`, when the tables hold an entry;
/// then each body's `(func, offset, len)`, in function order. The unit
/// runs from the code's first byte to the first body's, or to the end
/// of the code when there is no body. A body runs from its offset to
/// the next body's, and the last to the end of the code.
///
/// Refused: bodies that are not in function order; a body whose
/// function is [`UNIT`]; offsets that are not strictly ascending inside
/// the code; tables with no entry whose first body does not start the
/// code; tables with an entry and no code before the first body; and
/// an entry whose offset is not inside the unit. So what is returned
/// covers the code with no gap and no overlap, no extent is empty, and
/// every entry lies in the first.
///
/// Tables with no entry get the rows they got before a section could
/// hold a unit, and are refused for what they were refused for then,
/// and for one thing more: a body for function [`UNIT`].
pub fn extents(tables: &Tables) -> Result<Vec<(u32, u32, u32)>, CacheError> {
    // Where the unit ends: where the first body starts, or with the
    // code. `None` when there is no entry, and so no unit.
    let unit = if tables.entries.is_empty() {
        None
    } else {
        let first = tables.bodies.first();
        Some(first.map_or(tables.code_len, |body| body.offset))
    };
    let mut out = Vec::with_capacity(tables.bodies.len() + usize::from(unit.is_some()));
    if let Some(len) = unit {
        if len == 0 {
            return Err(CacheError::Rows("the entries' unit is empty"));
        }
        if tables.entries.iter().any(|entry| entry.offset >= len) {
            return Err(CacheError::Rows("an entry lies outside the entries' unit"));
        }
        // A first body past the code's end is refused below, with the
        // bodies.
        out.push((UNIT, 0, len));
    }
    let mut before: Option<u32> = None;
    for (i, body) in tables.bodies.iter().enumerate() {
        if before.is_some_and(|func| func >= body.func) {
            return Err(CacheError::Rows("the bodies are not in function order"));
        }
        before = Some(body.func);
        if i == 0 && unit.is_none() && body.offset != 0 {
            return Err(CacheError::Rows("the first body does not start the code"));
        }
        let end = tables
            .bodies
            .get(i + 1)
            .map_or(tables.code_len, |next| next.offset);
        if body.offset >= end || end > tables.code_len {
            return Err(CacheError::Rows(
                "the bodies' offsets are not strictly ascending inside the code",
            ));
        }
        out.push((body.func, body.offset, end - body.offset));
    }
    // In function order only the last body can have the largest number.
    if before == Some(UNIT) {
        return Err(CacheError::Rows(
            "a body's function is the number that names the unit",
        ));
    }
    Ok(out)
}

/// The 12 bytes a row's MAC covers between the entry's name and the
/// extent's code: `func`, `offset` and `len`.
pub fn row_cover(func: u32, offset: u32, len: u32) -> [u8; 12] {
    let mut out = [0u8; 12];
    put32(&mut out, 0, func);
    put32(&mut out, 4, offset);
    put32(&mut out, 8, len);
    out
}

/// The part of `section` that is not code: its padding, its tables and
/// its footer. It is what the header's MAC covers last. `tables` are
/// the section's own.
pub fn tables_part<'a>(section: &'a [u8], tables: &Tables) -> &'a [u8] {
    section.get(tables.code_len as usize..).unwrap_or(&[])
}

/// The section's tables, when the header and the rows say of it what
/// it says of itself.
fn agree(header: &Header, rows: &[Row], section: &[u8]) -> Result<Tables, CacheError> {
    if header.rows as usize != rows.len() || header.section_len != section.len() as u64 {
        return Err(CacheError::BadLength);
    }
    // A section that parses is of this crate's `VERSION` and
    // `INTERFACE`: the header has to say the same of it.
    let tables = Tables::parse(section).map_err(CacheError::Section)?;
    if header.versions.interface != INTERFACE {
        return Err(CacheError::Mismatch("interface"));
    }
    if header.versions.section != VERSION {
        return Err(CacheError::Mismatch("section"));
    }
    if header.arch != tables.arch {
        return Err(CacheError::Mismatch("arch"));
    }
    if header.module != tables.module {
        return Err(CacheError::Mismatch("module"));
    }
    let places = extents(&tables)?;
    let same = places.len() == rows.len()
        && places
            .iter()
            .zip(rows)
            .all(|(place, row)| *place == (row.func, row.offset, row.len));
    if !same {
        return Err(CacheError::Rows("they are not the section's bodies"));
    }
    tried_of(rows)?;
    Ok(tables)
}

impl Entry {
    /// The entry's file. Refuses an entry [`Entry::parse`] would
    /// refuse, so what it writes is always read back.
    pub fn to_bytes(&self) -> Result<Vec<u8>, CacheError> {
        let head = self.header.to_bytes()?;
        agree(&self.header, &self.rows, &self.section)?;
        let mut out =
            Vec::with_capacity(HEADER_LEN + self.rows.len() * ROW_LEN + self.section.len());
        out.extend_from_slice(&head);
        out.extend_from_slice(&self.mac);
        for row in &self.rows {
            out.extend_from_slice(&row.to_bytes());
        }
        out.extend_from_slice(&self.section);
        Ok(out)
    }

    /// An entry and its section's tables, from a file's bytes, all of
    /// them. Refuses bytes that are not exactly what
    /// [`Entry::to_bytes`] writes for some entry: a wrong magic or
    /// format; a count past what an entry holds; lengths that do not
    /// add up to the bytes; a row's fourth word that is neither 0 nor
    /// 1; a text field that is not text; a section [`Tables::parse`]
    /// refuses; a header that names another machine, module, interface
    /// or section version than its section; rows that are not the
    /// [`extents`] of the section's code; and rows that have more than
    /// one body there to be tried, or the unit ([`tried_of`]).
    ///
    /// What it cannot check is what needs a key (the MACs) and what
    /// only a reader knows (its own versions, and the name it looked
    /// the entry up by).
    pub fn parse(bytes: &[u8]) -> Result<(Entry, Tables), CacheError> {
        let (header, mac) = Header::parse(bytes)?;
        // `Header::parse` held both counts to their limits: no overflow.
        let rows_len = header.rows as u64 * ROW_LEN as u64;
        if bytes.len() as u64 != HEADER_LEN as u64 + rows_len + header.section_len {
            return Err(CacheError::BadLength);
        }
        let after = bytes.get(HEADER_LEN..).ok_or(CacheError::BadLength)?;
        let (table, section) = after
            .split_at_checked(rows_len as usize)
            .ok_or(CacheError::BadLength)?;
        let rows = table
            .chunks_exact(ROW_LEN)
            .map(Row::parse)
            .collect::<Result<Vec<Row>, CacheError>>()?;
        let tables = agree(&header, &rows, section)?;
        let entry = Entry {
            header,
            mac,
            rows,
            section: section.to_vec(),
        };
        Ok((entry, tables))
    }
}

#[cfg(test)]
mod tests;
