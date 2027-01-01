// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Programs: a script appended to the `cig` that runs it.
//!
//! CigCompile's first back end (otmof-ops/cig-compile#2, stage A) makes a
//! program by appending a checked script to the `cig` binary of the same
//! version, built for the machine it is meant for. At start-up `cig` looks
//! at its own end: when a program is there, it runs that program through
//! the same run as `cig run` (the same kernel, journal, plan and rollback)
//! and takes no command.
//!
//! Format 2 (cig-compile's decision 0004) is what [`append2`] writes:
//!
//! ```text
//! ... cig ...        the runtime, as released; its image ends at P
//! record             JSON, `{"format":2,...`, at most 64 KiB
//! zero padding       to the first body's alignment
//! section bodies     in table order, each at a file offset that is a multiple of 16
//! section table      count x 64 bytes
//! "CIGPROG2" ...     the trailer, 56 bytes: payload and record lengths, the
//!                    section count, flags, sha256(record + table)
//! ```
//!
//! A start reads the trailer, the record and the table and checks their
//! sha256: a constant amount, whatever the script's size. A body is read,
//! hashed and decoded only when it is used ([`Loaded::body`]).
//!
//! Format 1, which [`append`] still writes for one release, is one JSON
//! record that holds the script, then a 48-byte trailer:
//!
//! ```text
//! ... cig ...                                  the runtime, as released
//! payload                                      `len` bytes of JSON: the program's record, its source included
//! "CIGPROG1"  len (u64, LE)  sha256(payload)   the trailer, 48 bytes
//! ```
//!
//! [`read`] reads both. A program whose hashes do not match is damaged, and
//! it refuses to run (E1050). The writers put everything in one fixed order
//! and nothing that changes between builds, so the same script, compiler
//! and runtime give the same bytes.
//!
//! The sha256s are integrity, not authenticity: they catch a damaged or
//! truncated program, not an edited one (anyone can recompute them), and
//! the runtime half is not covered. Programs are unsigned until
//! cig-compile#40.

use crate::pieces::Pieces;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{Read, Seek, SeekFrom};

/// The trailer's first eight bytes.
pub const MAGIC: [u8; 8] = *b"CIGPROG1";
/// The trailer's length: magic, payload length, payload sha256.
pub const TRAILER_LEN: u64 = 48;
/// The payload's format.
pub const FORMAT: u32 = 1;
/// The most a payload may hold. A script is text; this is generous.
pub const MAX_PAYLOAD: u64 = 16 * 1024 * 1024;
/// A payload's first bytes: its record's first field (the fields are
/// written in declaration order, `format` first).
const PAYLOAD_START: &[u8] = b"{\"format\":";
/// How far back from the end a trailer is looked for when bytes follow it.
const TAIL: u64 = 1024 * 1024;
/// Set on cig's calls to itself (the ashtray's background send, the box's
/// network forwarder). A binary with a program appended is `cig` for
/// exactly those calls ([`own`]) and runs its program for anything else.
pub const SELF_ENV: &str = "CIG_INTERNAL_SELF";

/// Every cig says its version in its own bytes, where cigcompile reads it
/// without running the binary (a cig built for another machine cannot run
/// here): `\0cig-runtime-version=1.15.0\0`. [`crate::cli::entry`] reads it
/// once, so no linker drops it.
pub static RUNTIME_MARK: &str = concat!("\0cig-runtime-version=", env!("CARGO_PKG_VERSION"), "\0");

/// The version a cig binary's bytes say it is ([`RUNTIME_MARK`]); `None`
/// for a binary without the mark (a cig before 1.15.0, or not a cig).
pub fn runtime_version(bytes: &[u8]) -> Option<String> {
    let needle = b"\0cig-runtime-version=";
    // memchr's SIMD search: an 11 MB runtime is read in about a millisecond.
    for at in memchr::memmem::find_iter(bytes, needle) {
        let start = at + needle.len();
        let rest = &bytes[start..bytes.len().min(start + 32)];
        if let Some(end) = rest.iter().position(|b| *b == 0) {
            let v = &rest[..end];
            let parts: Vec<&[u8]> = v.split(|b| *b == b'.').collect();
            if parts.len() == 3
                && parts
                    .iter()
                    .all(|p| !p.is_empty() && p.iter().all(u8::is_ascii_digit))
            {
                return Some(String::from_utf8_lossy(v).to_string());
            }
        }
    }
    None
}

/// Every cig says which stages of program it runs in its own bytes,
/// beside its version, where cigcompile reads it without running the
/// binary: `\0cig-runtime-stages=abc\0`. A compiler does not build a
/// program on a runtime that does not run its stage. [`crate::cli::entry`]
/// reads it once, so no linker drops it.
///
/// Right after the stages it says the bytecode it reads, which is one
/// format version and no other: `cig-runtime-bytecode=3\0`
/// ([`runtime_bytecode`]). The version of cig does not say it: a cig built
/// from the source after a release has the release's version until the
/// next one, and may write bytecode the release's own binary cannot read.
pub static STAGES_MARK: &str = "\0cig-runtime-stages=abc\0cig-runtime-bytecode=3\0";
/// Where the stage letters begin in [`STAGES_MARK`], and where the text
/// before the bytecode's number begins and ends.
const STAGES_AT: usize = "\0cig-runtime-stages=".len();
const BYTECODE_FROM: usize = STAGES_AT + "abc".len();
const BYTECODE_AT: usize = BYTECODE_FROM + "\0cig-runtime-bytecode=".len();

/// What a cig without the bytecode's mark reads: 1.26.0, the last release
/// before it, and the ones that carried bytecode before that.
const BYTECODE_UNSAID: u32 = 2;

/// The stages a cig binary's bytes say it runs ([`STAGES_MARK`]), as
/// their letters. A binary without the mark is a cig from before stage
/// `c`, which runs `a` and `b`.
pub fn runtime_stages(bytes: &[u8]) -> String {
    // The mark without its letters: taken from the mark, so this search
    // adds no second copy of the text for it to find.
    let needle = &STAGES_MARK.as_bytes()[..STAGES_AT];
    for at in memchr::memmem::find_iter(bytes, needle) {
        let start = at + needle.len();
        let rest = &bytes[start..bytes.len().min(start + 9)];
        if let Some(end) = rest.iter().position(|b| *b == 0) {
            let v = &rest[..end];
            if !v.is_empty() && v.iter().all(|b| matches!(b, b'a'..=b'c')) {
                return String::from_utf8_lossy(v).to_string();
            }
        }
    }
    "ab".to_string()
}

/// The bytecode format version the cig binary in `bytes` says it reads
/// ([`STAGES_MARK`]). A binary that says none is cig 1.26.0 or older.
pub fn runtime_bytecode(bytes: &[u8]) -> u32 {
    let needle = &STAGES_MARK.as_bytes()[BYTECODE_FROM..BYTECODE_AT];
    for at in memchr::memmem::find_iter(bytes, needle) {
        let start = at + needle.len();
        // Up to nine digits, and a zero.
        let rest = &bytes[start..bytes.len().min(start + 10)];
        let end = rest.iter().position(|b| *b == 0).unwrap_or(0);
        let said = std::str::from_utf8(&rest[..end]).unwrap_or_default();
        if !said.is_empty() && said.bytes().all(|b| b.is_ascii_digit()) {
            return said.parse().unwrap_or(BYTECODE_UNSAID);
        }
    }
    BYTECODE_UNSAID
}

/// The stages of program that this cig's own lowering can make for the
/// cig binary in `bytes`, as their letters: those it says it runs
/// ([`runtime_stages`]), and of them only stage `a`, which carries no
/// bytecode, where it does not read what this cig writes
/// ([`runtime_bytecode`]).
pub fn stages_made_for(bytes: &[u8]) -> String {
    let mut stages = runtime_stages(bytes);
    if runtime_bytecode(bytes) != u32::from(cig_bytecode::FORMAT_VERSION) {
        stages.retain(|stage| stage == 'a');
    }
    stages
}

/// The cig binary in `bytes` runs programs of `stage` that this cig's
/// lowering makes.
pub fn runtime_runs(bytes: &[u8], stage: Stage) -> bool {
    stages_made_for(bytes).contains(stage.as_str())
}

static RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Note that this process is a compiled program (the front end calls it
/// first). What only `cig` itself should do checks [`running`].
pub fn set_running() {
    RUNNING.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Is this process a compiled program rather than `cig`?
pub fn running() -> bool {
    RUNNING.load(std::sync::atomic::Ordering::Relaxed)
}

/// A compiled program: what it is called, the script it was compiled
/// from, and who compiled it for which cig.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Program {
    /// The payload's format ([`FORMAT`]).
    pub format: u32,
    /// The program's name: its file's stem, or the name it was built as.
    pub name: String,
    /// The script's path as it was compiled. A runtime error points here,
    /// with the same line and column `cig run` gives.
    pub file: String,
    /// The script.
    pub source: String,
    /// sha256 of `source`, hex.
    pub sha256: String,
    /// The cig version the program was compiled for; it runs only on that one.
    pub cig: String,
    /// What compiled it, e.g. `cigcompile 0.1.0`.
    pub compiler: String,
}

impl Program {
    /// A program for this cig, from a script's text.
    pub fn new(name: &str, file: &str, source: &str, compiler: &str) -> Program {
        Program {
            format: FORMAT,
            name: name.to_string(),
            file: file.to_string(),
            source: source.to_string(),
            sha256: hex::encode(Sha256::digest(source.as_bytes())),
            cig: crate::VERSION.to_string(),
            compiler: compiler.to_string(),
        }
    }

    /// The payload: the record as JSON, its fields in declaration order.
    pub fn payload(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("a program serialises")
    }

    /// The record without the script, for `--cig-program` and `cig runs`.
    pub fn summary(&self) -> serde_json::Value {
        serde_json::json!({
            "format": self.format,
            "name": self.name,
            "file": self.file,
            "sha256": self.sha256,
            "cig": self.cig,
            "compiler": self.compiler,
        })
    }
}

/// The trailer for a payload.
pub fn trailer(payload: &[u8]) -> [u8; TRAILER_LEN as usize] {
    let mut t = [0u8; TRAILER_LEN as usize];
    t[..8].copy_from_slice(&MAGIC);
    t[8..16].copy_from_slice(&(payload.len() as u64).to_le_bytes());
    t[16..].copy_from_slice(&Sha256::digest(payload));
    t
}

/// A program's executable: `runtime` with `program` appended.
pub fn append(runtime: &[u8], program: &Program) -> Vec<u8> {
    let payload = program.payload();
    let mut out = Vec::with_capacity(runtime.len() + payload.len() + TRAILER_LEN as usize);
    out.extend_from_slice(runtime);
    out.extend_from_slice(&payload);
    out.extend_from_slice(&trailer(&payload));
    out
}

// ----- Format 2: the record, the section table, the bodies -----

/// A format 2 trailer's first eight bytes.
pub const MAGIC2: [u8; 8] = *b"CIGPROG2";
/// A format 2 trailer's length: magic, payload length, record length,
/// section count, flags, head sha256.
pub const TRAILER2_LEN: u64 = 56;
/// The format [`append2`] writes.
pub const FORMAT2: u32 = 2;
/// A section table entry's length.
pub const ENTRY_LEN: u64 = 64;
/// The most a format 2 record may hold.
pub const MAX_RECORD: u64 = 65_536;
/// The most sections a table may list.
pub const MAX_SECTIONS: u64 = 32;
/// The most a format 2 payload may hold, and the most a body may decode to.
pub const MAX_PAYLOAD2: u64 = 64 * 1024 * 1024;
/// Every body starts at a file offset that is a multiple of this.
pub const ALIGN: u64 = 16;
/// The section that holds a stage `c` program's native code.
pub const NATIVE_SECTION: &str = "native";
/// The section that holds what a compiler guessed a stage `c` program's
/// native code from, beside what it proved: a profile's bytes, as
/// `cig_native::profile` writes them. It is the compiler's and its
/// `verify`'s, which compiles the program again from it; it is never
/// required, and nothing that runs a program reads it.
pub const GUESSES_SECTION: &str = "guesses";
/// Section `native`'s body starts at a file offset that is a multiple of
/// this instead: the largest unit any target maps a file in, so the
/// program maps its code where it lies in its own file.
pub const NATIVE_ALIGN: u64 = cig_native::ALIGN;
/// A script this long or longer is kept DEFLATE-compressed.
pub const DEFLATE_FROM: usize = 4096;
/// The one DEFLATE level the writer uses, so the same text gives the same bytes.
pub const DEFLATE_LEVEL: u32 = 9;
/// The sections this cig knows, in the order a table lists them; a table
/// lists any other id after these, in byte order.
pub const KNOWN_SECTIONS: [&str; 5] = ["source", "bytecode", "tree", "snap", "sbom"];
/// `CIG_VALIDATE=1`: a start hashes and validates every section before it runs.
pub const VALIDATE_ENV: &str = "CIG_VALIDATE";
/// `CIG_NATIVE=0`: a stage `c` program runs its bytecode and never loads
/// its native code.
pub const NATIVE_ENV: &str = "CIG_NATIVE";

/// Which body a format 2 program runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Stage {
    /// The `source` section, on the tree-walker.
    #[serde(rename = "a")]
    A,
    /// The `bytecode` section, on the VM.
    #[serde(rename = "b")]
    B,
    /// The `bytecode` section, on the VM, which calls the `native`
    /// section's code for the functions it holds. On a machine that
    /// cannot map that code the program runs as a stage `b` program.
    #[serde(rename = "c")]
    C,
}

impl Stage {
    /// `a`, `b` or `c`, as the record writes it.
    pub fn as_str(self) -> &'static str {
        match self {
            Stage::A => "a",
            Stage::B => "b",
            Stage::C => "c",
        }
    }

    /// The section a program at this stage cannot run without.
    pub fn needs(self) -> &'static str {
        match self {
            Stage::A => "source",
            Stage::B | Stage::C => "bytecode",
        }
    }

    /// The program's own code runs on the VM.
    pub fn on_the_vm(self) -> bool {
        matches!(self, Stage::B | Stage::C)
    }
}

/// The alignment of section `id`'s body in the file.
fn align_of(id: &str) -> u64 {
    if id == NATIVE_SECTION {
        NATIVE_ALIGN
    } else {
        ALIGN
    }
}

/// How a section's body is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    /// As is (`0`).
    Stored,
    /// Raw DEFLATE, RFC 1951 (`1`).
    Deflate,
}

impl Encoding {
    /// The byte the table entry carries.
    pub fn code(self) -> u8 {
        match self {
            Encoding::Stored => 0,
            Encoding::Deflate => 1,
        }
    }

    /// The encoding a table byte names, if this cig reads it.
    pub fn from_code(b: u8) -> Option<Encoding> {
        match b {
            0 => Some(Encoding::Stored),
            1 => Some(Encoding::Deflate),
            _ => None,
        }
    }

    /// `stored` or `deflate`, for `--cig-program`.
    pub fn name(self) -> &'static str {
        match self {
            Encoding::Stored => "stored",
            Encoding::Deflate => "deflate",
        }
    }
}

/// A format 2 program's record: what it is, who made it, for which cig,
/// and how. Its keys are written in this order, without whitespace;
/// readers ignore keys they do not know.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    /// [`FORMAT2`]; first, so a cut program is still recognized.
    pub format: u32,
    /// The program's name.
    pub name: String,
    /// The script's file name as compiled; errors point here.
    pub file: String,
    /// sha256 of the script's text (decoded), hex: as in format 1.
    pub sha256: String,
    /// The cig version the program runs on.
    pub cig: String,
    /// What compiled it, e.g. `cigcompile 0.4.0`.
    pub compiler: String,
    /// Which body runs.
    pub stage: Stage,
    /// The optimization level it was built at: `0`, `1`, `2`.
    pub opt: String,
    /// The target triple it was built for.
    pub target: String,
    /// sha256 of the bytes before the payload: the runtime as appended to, hex.
    pub runtime_sha256: String,
    /// Every argument is the program's (written only when set).
    #[serde(default, skip_serializing_if = "is_false")]
    pub own_flags: bool,
    /// What made its machine code, by the name `cigcompile build --backend`
    /// takes: written where there is machine code and its maker says so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend: Option<String>,
    /// How many of its functions have machine code with a guess from a
    /// declared type (section `guesses`): written where there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guessed: Option<u32>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// One entry of a format 2 section table, as the file holds it. Until the
/// table is checked ([`Loaded::check`]) its fields are only what the bytes
/// say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The id's eight bytes: lower-case ASCII, zero-padded.
    pub raw_id: [u8; 8],
    /// The body's own format: `1` for `source` and `sbom`.
    pub version: u16,
    /// The encoding byte: `0` stored, `1` DEFLATE ([`Entry::encoding`]).
    pub encoding: u8,
    /// Bit 0: required. Other bits are refused.
    pub flags: u8,
    /// The body's length decoded.
    pub decoded_len: u32,
    /// Where the body starts, from the payload's start.
    pub offset: u64,
    /// The body's stored length.
    pub length: u64,
    /// sha256 of the stored bytes.
    pub sha256: [u8; 32],
}

impl Entry {
    fn parse(b: &[u8]) -> Entry {
        let u = |at: usize, n: usize| int(b, at, n, false).unwrap_or(0);
        let mut raw_id = [0u8; 8];
        raw_id.copy_from_slice(&b[..8]);
        let mut sha256 = [0u8; 32];
        sha256.copy_from_slice(&b[32..64]);
        Entry {
            raw_id,
            version: u(8, 2) as u16,
            encoding: b[10],
            flags: b[11],
            decoded_len: u(12, 4) as u32,
            offset: u(16, 8),
            length: u(24, 8),
            sha256,
        }
    }

    fn bytes(&self) -> [u8; ENTRY_LEN as usize] {
        let mut b = [0u8; ENTRY_LEN as usize];
        b[..8].copy_from_slice(&self.raw_id);
        b[8..10].copy_from_slice(&self.version.to_le_bytes());
        b[10] = self.encoding;
        b[11] = self.flags;
        b[12..16].copy_from_slice(&self.decoded_len.to_le_bytes());
        b[16..24].copy_from_slice(&self.offset.to_le_bytes());
        b[24..32].copy_from_slice(&self.length.to_le_bytes());
        b[32..].copy_from_slice(&self.sha256);
        b
    }

    /// The id as text; empty when its bytes are not an id.
    pub fn id(&self) -> &str {
        id_text(&self.raw_id).unwrap_or("")
    }

    /// Bit 0 of the flags: a reader that does not know this id refuses the program.
    pub fn required(&self) -> bool {
        self.flags & 1 != 0
    }

    /// The encoding, when it is one this cig reads.
    pub fn encoding(&self) -> Option<Encoding> {
        Encoding::from_code(self.encoding)
    }

    /// The sha256 of the stored bytes, hex.
    pub fn sha256_hex(&self) -> String {
        hex::encode(self.sha256)
    }
}

/// An id's text: lower-case ASCII letters, digits and `-`, a letter first,
/// then zero bytes to eight.
fn id_text(raw: &[u8; 8]) -> Option<&str> {
    let n = raw.iter().position(|b| *b == 0).unwrap_or(8);
    let (id, pad) = raw.split_at(n);
    let good = !id.is_empty()
        && id[0].is_ascii_lowercase()
        && id
            .iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
        && pad.iter().all(|b| *b == 0);
    good.then(|| std::str::from_utf8(id).expect("ascii"))
}

/// Where an id sits in a table: the known sections first, in their order,
/// then any other by its bytes.
fn order_key(raw: &[u8; 8]) -> (usize, [u8; 8]) {
    let id = id_text(raw).unwrap_or("");
    let at = KNOWN_SECTIONS
        .iter()
        .position(|k| *k == id)
        .unwrap_or(KNOWN_SECTIONS.len());
    (at, *raw)
}

/// A section for [`append2`] to write beside `source`: its body as it is
/// used (the writer encodes it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    /// Lower-case ASCII letters, digits and `-`, a letter first, at most 8.
    pub id: String,
    /// The body's own format.
    pub version: u16,
    /// How the writer keeps it.
    pub encoding: Encoding,
    /// A reader that does not know this id refuses the program.
    pub required: bool,
    /// The body, decoded.
    pub bytes: Vec<u8>,
}

/// What [`append2`] makes a format 2 program from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Build {
    /// The program's name ([`good_name`]).
    pub name: String,
    /// The script's file name as compiled.
    pub file: String,
    /// The script.
    pub source: String,
    /// What compiled it.
    pub compiler: String,
    /// The cig it runs on; [`Build::new`] gives this cig's version.
    pub cig: String,
    /// Which body runs.
    pub stage: Stage,
    /// The optimization level: `0`, `1`, `2`.
    pub opt: String,
    /// The target triple.
    pub target: String,
    /// Every argument is the program's.
    pub own_flags: bool,
    /// What made its machine code, where it has some.
    pub backend: Option<String>,
    /// How many functions have machine code with a guess from a declared
    /// type, where any has.
    pub guessed: Option<u32>,
    /// The sections after `source`, in table order.
    pub sections: Vec<Section>,
}

impl Build {
    /// A stage `a` program for this cig, at `opt` `0`, with no other section.
    pub fn new(name: &str, file: &str, source: &str, compiler: &str, target: &str) -> Build {
        Build {
            name: name.to_string(),
            file: file.to_string(),
            source: source.to_string(),
            compiler: compiler.to_string(),
            cig: crate::VERSION.to_string(),
            stage: Stage::A,
            opt: "0".to_string(),
            target: target.to_string(),
            own_flags: false,
            backend: None,
            guessed: None,
            sections: Vec::new(),
        }
    }
}

/// A body ready to place: its entry (offset not yet set) and its stored bytes.
struct Placed {
    entry: Entry,
    stored: Vec<u8>,
}

fn deflate(bytes: &[u8]) -> Vec<u8> {
    use std::io::Write as _;
    let mut e =
        flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::new(DEFLATE_LEVEL));
    e.write_all(bytes).expect("writing to memory");
    e.finish().expect("writing to memory")
}

fn place(
    id: &str,
    version: u16,
    encoding: Encoding,
    required: bool,
    body: &[u8],
) -> Result<Placed, String> {
    let mut raw_id = [0u8; 8];
    if id.len() > 8 {
        return Err(format!("section id `{id}` is longer than 8 bytes"));
    }
    raw_id[..id.len()].copy_from_slice(id.as_bytes());
    if id_text(&raw_id).is_none() {
        return Err(format!(
            "section id `{id}` is not lower-case ASCII letters, digits and `-`"
        ));
    }
    if body.len() as u64 > MAX_PAYLOAD2 {
        return Err(format!("section `{id}` is more than 64 MiB"));
    }
    let stored = match encoding {
        Encoding::Stored => body.to_vec(),
        Encoding::Deflate => deflate(body),
    };
    Ok(Placed {
        entry: Entry {
            raw_id,
            version,
            encoding: encoding.code(),
            flags: u8::from(required),
            decoded_len: body.len() as u32,
            offset: 0,
            length: stored.len() as u64,
            sha256: Sha256::digest(&stored).into(),
        },
        stored,
    })
}

/// A format 2 program's executable: `runtime` with the record, the bodies
/// (`source` first, then `b.sections`), the table and the trailer appended.
/// The same inputs give the same bytes. `Err` names what a reader would
/// refuse: a name, id, order or size outside the format's rules.
///
/// Section `pieces` ([`crate::pieces`]) is made here, of the section `native` there is. One
/// among `b.sections` is passed over: whoever puts a program together again from its parts has
/// the same bytes, or finds out that it had another.
pub fn append2(runtime: &[u8], b: &Build) -> Result<Vec<u8>, String> {
    let record = Record {
        format: FORMAT2,
        name: b.name.clone(),
        file: b.file.clone(),
        sha256: sha256_hex(b.source.as_bytes()),
        cig: b.cig.clone(),
        compiler: b.compiler.clone(),
        stage: b.stage,
        opt: b.opt.clone(),
        target: b.target.clone(),
        runtime_sha256: sha256_hex(runtime),
        own_flags: b.own_flags,
        backend: b.backend.clone(),
        guessed: b.guessed,
    };
    check_record(&record)?;
    let source_encoding = if b.source.len() >= DEFLATE_FROM {
        Encoding::Deflate
    } else {
        Encoding::Stored
    };
    let mut bodies = vec![place(
        "source",
        1,
        source_encoding,
        true,
        b.source.as_bytes(),
    )?];
    let given = b.sections.iter().filter(|s| s.id != crate::pieces::SECTION);
    for s in given {
        if s.id == NATIVE_SECTION && s.encoding != Encoding::Stored {
            return Err(
                "section `native` is stored as it is: a program maps it from its file".to_string(),
            );
        }
        if s.id == crate::written::SECTION && s.version == crate::written::VERSION {
            // What a reader would refuse of it is refused here.
            crate::written::Written::parse(&s.bytes)?;
        }
        bodies.push(place(&s.id, s.version, s.encoding, s.required, &s.bytes)?);
    }
    // What a start checks the machine code by, a piece at a time.
    let native = b.sections.iter().find(|s| s.id == NATIVE_SECTION);
    if let Some(pieces) = native.and_then(|native| Pieces::of(&native.bytes)) {
        let (id, version) = (crate::pieces::SECTION, crate::pieces::VERSION);
        let one = place(id, version, Encoding::Stored, false, &pieces.to_bytes())?;
        let own = order_key(&one.entry.raw_id);
        let behind = |b: &Placed| order_key(&b.entry.raw_id) >= own;
        let at = bodies.iter().position(behind).unwrap_or(bodies.len());
        bodies.insert(at, one);
    }
    let native = native.is_some();
    if native != (b.stage == Stage::C) {
        return Err(format!(
            "a stage `{}` program has {} section `native`",
            b.stage.as_str(),
            if native { "no" } else { "a" },
        ));
    }
    for w in bodies.windows(2) {
        if order_key(&w[0].entry.raw_id) >= order_key(&w[1].entry.raw_id) {
            return Err(format!(
                "section `{}` is repeated or out of order after `{}`",
                w[1].entry.id(),
                w[0].entry.id()
            ));
        }
    }
    let record = serde_json::to_vec(&record).expect("a record serialises");
    assemble(runtime, &record, bodies)
}

/// The record, the bodies at their alignment, the table and the trailer,
/// after `runtime`.
fn assemble(runtime: &[u8], record: &[u8], bodies: Vec<Placed>) -> Result<Vec<u8>, String> {
    if record.len() as u64 > MAX_RECORD {
        return Err("the record is more than 64 KiB".to_string());
    }
    if bodies.is_empty() || bodies.len() as u64 > MAX_SECTIONS {
        return Err(format!(
            "a table lists 1 to {MAX_SECTIONS} sections, not {}",
            bodies.len()
        ));
    }
    let p = runtime.len() as u64;
    let mut payload = record.to_vec();
    let mut table = Vec::with_capacity(bodies.len() * ENTRY_LEN as usize);
    for mut b in bodies {
        let align = align_of(b.entry.id());
        let pad = (align - (p + payload.len() as u64) % align) % align;
        payload.resize(payload.len() + pad as usize, 0);
        b.entry.offset = payload.len() as u64;
        payload.extend_from_slice(&b.stored);
        table.extend_from_slice(&b.entry.bytes());
    }
    payload.extend_from_slice(&table);
    if payload.len() as u64 > MAX_PAYLOAD2 {
        return Err("the payload is more than 64 MiB".to_string());
    }
    let mut out = Vec::with_capacity(runtime.len() + payload.len() + TRAILER2_LEN as usize);
    out.extend_from_slice(runtime);
    out.extend_from_slice(&payload);
    out.extend_from_slice(&trailer2(
        payload.len() as u64,
        record.len() as u32,
        (table.len() as u64 / ENTRY_LEN) as u16,
        record,
        &table,
    ));
    Ok(out)
}

/// A format 2 trailer.
fn trailer2(
    payload_len: u64,
    record_len: u32,
    count: u16,
    record: &[u8],
    table: &[u8],
) -> [u8; TRAILER2_LEN as usize] {
    let mut t = [0u8; TRAILER2_LEN as usize];
    t[..8].copy_from_slice(&MAGIC2);
    t[8..16].copy_from_slice(&payload_len.to_le_bytes());
    t[16..20].copy_from_slice(&record_len.to_le_bytes());
    t[20..22].copy_from_slice(&count.to_le_bytes());
    t[24..].copy_from_slice(&head_sha256(record, table));
    t
}

/// The sha256 of `bytes`, hex: how a record names its script
/// (`sha256`, of the script's text) and its runtime, and what a tool
/// that keeps programs by their content names them by.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn head_sha256(record: &[u8], table: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(record);
    h.update(table);
    h.finalize().into()
}

/// What a program says about itself, with anything that is not printable
/// shown escaped: a reader's message may quote a record's bytes.
fn shown(s: &str) -> String {
    s.chars()
        .map(|c| {
            if printable(&c.to_string()) {
                c.to_string()
            } else {
                c.escape_unicode().to_string()
            }
        })
        .collect()
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

/// The record's own rules: format 1's for its words, a sha256 for each
/// hash, and short printable text for `opt` and `target`.
fn check_record(r: &Record) -> Result<(), String> {
    if r.format != FORMAT2 {
        return Err(format!(
            "the record says format {}, and its trailer is format 2",
            r.format
        ));
    }
    check_words(&r.name, &r.file, &r.compiler, &r.cig)?;
    for (what, v) in [("sha256", &r.sha256), ("runtime_sha256", &r.runtime_sha256)] {
        if !is_sha256_hex(v) {
            return Err(format!(
                "the record's `{what}` is not a sha256 (64 lower-case hex digits)"
            ));
        }
    }
    for (what, v, max) in [("opt", &r.opt, 8), ("target", &r.target, 64)] {
        if v.is_empty() || v.chars().count() > max || !printable(v) {
            return Err(format!(
                "the record's `{what}` is not printable text of 1 to {max} characters"
            ));
        }
    }
    Ok(())
}

/// The format 2 program whose trailer `t` is at `at`: its trailer's fields,
/// its record and the head's sha256 checked; its table read, not yet checked.
fn at_trailer2<F: Read + Seek>(f: &mut F, at: u64, t: &[u8]) -> Result<Loaded, String> {
    let len = trailer_len(t);
    let record_len = int(t, 16, 4, false).expect("in the trailer");
    let count = int(t, 20, 2, false).expect("in the trailer");
    let flags = int(t, 22, 2, false).expect("in the trailer");
    if flags != 0 {
        return Err(format!(
            "the trailer's flags are {flags:#06x}, and this cig knows none"
        ));
    }
    if len > MAX_PAYLOAD2 {
        return Err(format!(
            "the trailer says the payload is {len} bytes, more than 64 MiB"
        ));
    }
    if len > at {
        return Err(format!(
            "the trailer says the program is {len} bytes, which this file cannot hold"
        ));
    }
    if record_len == 0 || record_len > MAX_RECORD {
        return Err(format!(
            "the trailer says the record is {record_len} bytes; a record is 1 to 65,536 bytes"
        ));
    }
    if count == 0 || count > MAX_SECTIONS {
        return Err(format!(
            "the trailer says the section table has {count} entries; a table has 1 to {MAX_SECTIONS}"
        ));
    }
    let table_len = count * ENTRY_LEN;
    if record_len + table_len > len {
        return Err(
            "the record and the section table do not fit in the payload the trailer gives"
                .to_string(),
        );
    }
    let start = at - len;
    let record = read_at(f, start, record_len)?;
    let table = read_at(f, at - table_len, table_len)?;
    if head_sha256(&record, &table)[..] != t[24..56] {
        return Err(
            "the record and the section table do not match the sha256 in the trailer".to_string(),
        );
    }
    if !record.starts_with(PAYLOAD_START) {
        return Err("the record does not start with {\"format\":".to_string());
    }
    let r: Record = serde_json::from_slice(&record).map_err(|e| {
        format!(
            "the program's record does not read: {}",
            shown(&e.to_string())
        )
    })?;
    check_record(&r)?;
    Ok(Loaded {
        start,
        inner: Inner::Two(Two {
            record: r,
            entries: table
                .chunks_exact(ENTRY_LEN as usize)
                .map(Entry::parse)
                .collect(),
            record_len,
            table_at: len - table_len,
            checked: false,
        }),
    })
}

/// A program as a start reads it: its trailer, its record and, for format
/// 2, its section table. No body is read until one is used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Loaded {
    /// Where the payload starts in its file (P): the runtime's length.
    pub start: u64,
    inner: Inner,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Inner {
    One(Program),
    Two(Two),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Two {
    record: Record,
    entries: Vec<Entry>,
    record_len: u64,
    /// The table's offset from P.
    table_at: u64,
    checked: bool,
}

impl Loaded {
    /// `1` or `2`.
    pub fn format(&self) -> u32 {
        match &self.inner {
            Inner::One(p) => p.format,
            Inner::Two(t) => t.record.format,
        }
    }

    /// A format 1 program's record, its script included.
    pub fn format1(&self) -> Option<&Program> {
        match &self.inner {
            Inner::One(p) => Some(p),
            Inner::Two(_) => None,
        }
    }

    /// A format 2 program's record.
    pub fn record(&self) -> Option<&Record> {
        match &self.inner {
            Inner::One(_) => None,
            Inner::Two(t) => Some(&t.record),
        }
    }

    /// A format 2 program's section table; empty for format 1.
    pub fn table(&self) -> &[Entry] {
        match &self.inner {
            Inner::One(_) => &[],
            Inner::Two(t) => &t.entries,
        }
    }

    /// The table entry for `id`.
    pub fn entry(&self, id: &str) -> Option<&Entry> {
        self.table().iter().find(|e| e.id() == id)
    }

    fn words(&self) -> (&str, &str, &str, &str, &str) {
        match &self.inner {
            Inner::One(p) => (&p.name, &p.file, &p.sha256, &p.cig, &p.compiler),
            Inner::Two(t) => {
                let r = &t.record;
                (&r.name, &r.file, &r.sha256, &r.cig, &r.compiler)
            }
        }
    }

    /// The program's name.
    pub fn name(&self) -> &str {
        self.words().0
    }

    /// The script's file name as compiled.
    pub fn file(&self) -> &str {
        self.words().1
    }

    /// sha256 of the script's text, hex.
    pub fn sha256(&self) -> &str {
        self.words().2
    }

    /// The cig it runs on.
    pub fn cig(&self) -> &str {
        self.words().3
    }

    /// What compiled it.
    pub fn compiler(&self) -> &str {
        self.words().4
    }

    /// Which body runs; format 1 is stage `a`.
    pub fn stage(&self) -> Stage {
        self.record().map_or(Stage::A, |r| r.stage)
    }

    /// Every argument is the program's; never for format 1.
    pub fn own_flags(&self) -> bool {
        self.record().is_some_and(|r| r.own_flags)
    }

    /// The record without the script, for `--cig-program` and `cig runs`:
    /// format 1's six keys, or format 2's record as written.
    pub fn summary(&self) -> serde_json::Value {
        match &self.inner {
            Inner::One(p) => p.summary(),
            Inner::Two(t) => serde_json::to_value(&t.record).expect("a record serialises"),
        }
    }

    /// The table as `--cig-program --json` lists it.
    pub fn sections_json(&self) -> serde_json::Value {
        serde_json::Value::Array(
            self.table()
                .iter()
                .map(|e| {
                    serde_json::json!({
                        "id": e.id(),
                        "version": e.version,
                        "bytes": e.length,
                        "decoded": e.decoded_len,
                        "encoding": e.encoding().map_or("unknown", Encoding::name),
                        "required": e.required(),
                        "sha256": e.sha256_hex(),
                    })
                })
                .collect(),
        )
    }

    /// The table's rules and the stage's sections (a format 1 program was
    /// checked whole when it was read). Each rule refused names itself.
    /// Reads only the zero padding between the record, the bodies and the
    /// table: at most 15 bytes before each body and before the table, and
    /// less than [`NATIVE_ALIGN`] before section `native`.
    pub fn check<F: Read + Seek>(&mut self, f: &mut F) -> Result<(), String> {
        let start = self.start;
        let Inner::Two(t) = &mut self.inner else {
            return Ok(());
        };
        if t.checked {
            return Ok(());
        }
        let mut prev_end = t.record_len;
        let mut prev_key: Option<(usize, [u8; 8])> = None;
        for (n, e) in t.entries.iter().enumerate() {
            let Some(id) = id_text(&e.raw_id) else {
                return Err(format!(
                    "section {} of the table has an id that is not lower-case ASCII, zero-padded",
                    n + 1
                ));
            };
            let key = order_key(&e.raw_id);
            if let Some(prev) = prev_key {
                if key == prev {
                    return Err(format!("section `{id}` appears twice in the table"));
                }
                if key < prev {
                    return Err(format!(
                        "section `{id}` is out of order in the table (source, bytecode, tree, snap, sbom, then any other by name)"
                    ));
                }
            }
            prev_key = Some(key);
            let Some(encoding) = e.encoding() else {
                return Err(format!(
                    "section `{id}` has encoding {}; this cig reads 0 (stored) and 1 (DEFLATE)",
                    e.encoding
                ));
            };
            if e.flags & !1 != 0 {
                return Err(format!(
                    "section `{id}` sets flag bits this cig does not know ({:#04x})",
                    e.flags
                ));
            }
            if u64::from(e.decoded_len) > MAX_PAYLOAD2 {
                return Err(format!(
                    "section `{id}` decodes to {} bytes, more than 64 MiB",
                    e.decoded_len
                ));
            }
            if encoding == Encoding::Stored && u64::from(e.decoded_len) != e.length {
                return Err(format!(
                    "section `{id}` is stored as is, and its decoded length ({}) is not its length ({})",
                    e.decoded_len, e.length
                ));
            }
            if e.offset < t.record_len {
                return Err(format!("section `{id}` starts inside the record"));
            }
            if e.offset < prev_end {
                return Err(format!("section `{id}` overlaps the section before it"));
            }
            let end = e
                .offset
                .checked_add(e.length)
                .filter(|end| *end <= t.table_at);
            let Some(end) = end else {
                return Err(format!("section `{id}` runs into the section table"));
            };
            let align = align_of(id);
            if start.checked_add(e.offset).map(|o| o % align) != Some(0) {
                return Err(format!(
                    "section `{id}` does not start at a file offset that is a multiple of {align}"
                ));
            }
            if id == NATIVE_SECTION && encoding != Encoding::Stored {
                return Err(
                    "section `native` is not stored as it is, and a program maps it from its file"
                        .to_string(),
                );
            }
            zero_gap(
                f,
                start,
                prev_end,
                e.offset,
                align,
                format_args!("section `{id}`"),
            )?;
            prev_end = end;
            if id == "source" && e.version != 1 {
                return Err(format!(
                    "section `source` is version {}; this cig reads version 1",
                    e.version
                ));
            }
        }
        zero_gap(f, start, prev_end, t.table_at, ALIGN, "the section table")?;
        for e in &t.entries {
            if e.required() && !KNOWN_SECTIONS.contains(&e.id()) {
                return Err(format!(
                    "the program needs section `{}`, which this cig does not read",
                    e.id()
                ));
            }
        }
        let needs = t.record.stage.needs();
        if !t.entries.iter().any(|e| e.id() == needs) {
            return Err(format!(
                "a stage `{}` program needs section `{needs}`, and this one has none",
                t.record.stage.as_str()
            ));
        }
        // Native code is what makes a program stage `c`, and only a
        // stage `c` program has any. The section is never needed to run
        // (the bytecode is whole): a machine that cannot map it runs the
        // program without it.
        let native = t.entries.iter().any(|e| e.id() == NATIVE_SECTION);
        if native != (t.record.stage == Stage::C) {
            return Err(format!(
                "a stage `{}` program has {} section `native`, and this one has {}",
                t.record.stage.as_str(),
                if native { "no" } else { "a" },
                if native { "one" } else { "none" },
            ));
        }
        t.checked = true;
        Ok(())
    }

    /// The stored bytes of section `id`, checked against the table's sha256.
    pub fn stored<F: Read + Seek>(&self, f: &mut F, id: &str) -> Result<Vec<u8>, String> {
        self.read_stored(f, id, true)
    }

    /// Section `bytecode`'s body as a start reads it: read and decoded to
    /// its decoded length, **without** the table's sha256. The module
    /// carries its own BLAKE3 over every byte after its header, and
    /// `parse_module` checks it with the header's magic, version and flags
    /// before anything reads the module (cig-compile's decision 0004, section 5: a start
    /// never hashes a large body with sha256). The table entry itself (where
    /// the body lies, its length, its encoding) is covered by the head's
    /// sha256, checked when the program was opened. `CIG_VALIDATE=1`
    /// ([`Loaded::validate`]) and `cigcompile verify` still check the
    /// table's sha256 of this section, as of every other.
    pub fn bytecode<F: Read + Seek>(&self, f: &mut F) -> Result<Vec<u8>, String> {
        let stored = self.read_stored(f, "bytecode", false)?;
        let e = self.entry("bytecode").expect("read_stored found it");
        match e.encoding() {
            Some(Encoding::Deflate) => inflate(&stored, u64::from(e.decoded_len), "bytecode"),
            _ => Ok(stored),
        }
    }

    fn read_stored<F: Read + Seek>(
        &self,
        f: &mut F,
        id: &str,
        sha256: bool,
    ) -> Result<Vec<u8>, String> {
        let Inner::Two(t) = &self.inner else {
            return Err(format!("a format 1 program has no section `{id}`"));
        };
        if !t.checked {
            return Err("the section table has not been checked".to_string());
        }
        let Some(e) = t.entries.iter().find(|e| e.id() == id) else {
            return Err(format!("the program has no section `{id}`"));
        };
        // Checked: the body lies inside the payload, at most 64 MiB.
        let stored = read_at(f, self.start + e.offset, e.length)?;
        if sha256 && Sha256::digest(&stored)[..] != e.sha256 {
            return Err(format!(
                "section `{id}`'s bytes do not match the sha256 in the section table"
            ));
        }
        Ok(stored)
    }

    /// Section `id`'s body, read, checked against the table's sha256 and
    /// decoded to exactly its decoded length.
    pub fn body<F: Read + Seek>(&self, f: &mut F, id: &str) -> Result<Vec<u8>, String> {
        let stored = self.stored(f, id)?;
        let e = self.entry(id).expect("stored found it");
        match e.encoding() {
            Some(Encoding::Deflate) => inflate(&stored, u64::from(e.decoded_len), id),
            _ => Ok(stored),
        }
    }

    /// The script, the one way to it: format 1's from its record; format
    /// 2's from section `source`, its bytes checked against the table and
    /// its text against the record's `sha256`.
    pub fn source<F: Read + Seek>(&self, f: &mut F) -> Result<String, String> {
        match &self.inner {
            Inner::One(p) => Ok(p.source.clone()),
            Inner::Two(t) => {
                let body = self.body(f, "source")?;
                let text = String::from_utf8(body)
                    .map_err(|_| "section `source` is not UTF-8 text".to_string())?;
                if hex::encode(Sha256::digest(text.as_bytes())) != t.record.sha256 {
                    return Err(
                        "the script in section `source` does not match the sha256 the record gives"
                            .to_string(),
                    );
                }
                Ok(text)
            }
        }
    }

    /// Section `written`: the file the program was lowered from and
    /// where each place of its script was written in it (decision 0021).
    /// `None` when the program has none, which is every program made from
    /// a script as it is. `Err` when its body does not match the table,
    /// breaks one of its rules, or has a version this cig does not read:
    /// the program's places are then shown in its script.
    pub fn written<F: Read + Seek>(
        &self,
        f: &mut F,
    ) -> Option<Result<crate::written::Written, String>> {
        let e = self.entry(crate::written::SECTION)?;
        if e.version != crate::written::VERSION {
            return Some(Err(format!(
                "section `written` is version {}; this cig reads version {}",
                e.version,
                crate::written::VERSION
            )));
        }
        Some(
            self.body(f, crate::written::SECTION)
                .and_then(|body| crate::written::Written::parse(&body)),
        )
    }

    /// Every section read, hashed and decoded, and the script checked
    /// against the record (`CIG_VALIDATE=1`, and `cigcompile verify`).
    pub fn validate<F: Read + Seek>(&self, f: &mut F) -> Result<(), String> {
        for e in self.table() {
            let body = self.body(f, e.id())?;
            if e.id() == NATIVE_SECTION {
                cig_native::Tables::parse(&body)
                    .map_err(|e| format!("section `native` does not read: {e}"))?;
            }
            if e.id() == crate::pieces::SECTION && e.version == crate::pieces::VERSION {
                let native = self.body(f, NATIVE_SECTION)?;
                let said = Pieces::parse(&body, native.len() as u64)?;
                if Pieces::of(&native).as_ref() != Some(&said) {
                    return Err("section `pieces` is of another section `native`".to_string());
                }
            }
        }
        if let Some(written) = self.written(f) {
            written?;
        }
        if self.entry("source").is_some() {
            self.source(f)?;
        }
        Ok(())
    }
}

/// The zero padding from `from` to `to` (offsets from `start`): shorter
/// than `align`, the alignment of what it lies before, and all zeros.
fn zero_gap<F: Read + Seek>(
    f: &mut F,
    start: u64,
    from: u64,
    to: u64,
    align: u64,
    before: impl std::fmt::Display,
) -> Result<(), String> {
    let gap = to - from;
    if gap >= align {
        return Err(format!(
            "{gap} bytes lie before {before}, more than its alignment needs"
        ));
    }
    if gap == 0 {
        return Ok(());
    }
    // One buffer of the padding's length and one read: it is shorter
    // than `align`, at most 64 KiB. `read_exact` into a buffer of its
    // own is one call, where `read_at`'s `read_to_end` may make more.
    let mut padding = vec![0; gap as usize];
    f.seek(SeekFrom::Start(start + from))
        .map_err(|e| e.to_string())?;
    f.read_exact(&mut padding).map_err(|e| match e.kind() {
        std::io::ErrorKind::UnexpectedEof => ENDS_EARLY.to_string(),
        _ => e.to_string(),
    })?;
    if !all_zero(&padding) {
        return Err(format!("the padding before {before} is not zero"));
    }
    Ok(())
}

/// Every byte of `bytes` is zero, tested eight at a time.
///
/// The padding before section `native` runs to the next multiple of
/// [`NATIVE_ALIGN`], so a start tests up to 64 KiB of it, and a test
/// that stops at the first byte that is not zero goes a byte at a
/// time: 5.0 instructions a byte on x86-64, where this is 0.22.
///
/// There is no early exit: every word is gathered into one and tested
/// once at the end, as `cig_native`'s loader compares mapped code. The
/// loop over the words then has one bound and no way out of its own,
/// which is the shape a compiler turns into wide loads. It runs to the
/// end whether a byte is set or not, and one is set only in a file
/// that was changed.
///
/// Never inlined: it is one function, compiled one way, whatever its
/// caller reads the padding from.
#[inline(never)]
fn all_zero(bytes: &[u8]) -> bool {
    let words = bytes.chunks_exact(8);
    let rest = words.remainder();
    let words = words.fold(0u64, |set, w| {
        set | u64::from_ne_bytes(w.try_into().expect("eight bytes"))
    });
    let rest = rest.iter().fold(0u8, |set, b| set | b);
    words == 0 && rest == 0
}

/// Raw DEFLATE, refused when it does not inflate to exactly `len` bytes:
/// it never inflates past them.
fn inflate(stored: &[u8], len: u64, id: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    flate2::read::DeflateDecoder::new(stored)
        .take(len + 1)
        .read_to_end(&mut out)
        .map_err(|e| format!("section `{id}` does not inflate: {e}"))?;
    match (out.len() as u64).cmp(&len) {
        std::cmp::Ordering::Equal => Ok(out),
        std::cmp::Ordering::Greater => Err(format!(
            "section `{id}` inflates past the {len} bytes its table entry gives"
        )),
        std::cmp::Ordering::Less => Err(format!(
            "section `{id}` inflates to {} bytes, not the {len} its table entry gives",
            out.len()
        )),
    }
}

/// A program this executable carries, with its file kept open: a body is
/// read from the same file the record came from, and the script once.
#[derive(Debug)]
pub struct Opened {
    program: Loaded,
    file: std::fs::File,
    source: std::cell::OnceCell<Result<String, String>>,
    written: std::cell::OnceCell<Option<Result<crate::written::Written, String>>>,
}

impl std::ops::Deref for Opened {
    type Target = Loaded;
    fn deref(&self) -> &Loaded {
        &self.program
    }
}

impl Opened {
    /// The program as read.
    pub fn loaded(&self) -> &Loaded {
        &self.program
    }

    /// The script ([`Loaded::source`]), read and checked the first time
    /// it is asked for.
    pub fn source(&self) -> Result<&str, String> {
        self.source
            .get_or_init(|| self.program.source(&mut &self.file))
            .as_deref()
            .map_err(Clone::clone)
    }

    /// Section `written` ([`Loaded::written`]), read and checked the
    /// first time it is asked for, which is when an error is about to be
    /// shown: no start reads it.
    pub fn written(&self) -> Option<Result<&crate::written::Written, String>> {
        self.written
            .get_or_init(|| self.program.written(&mut &self.file))
            .as_ref()
            .map(|w| w.as_ref().map_err(Clone::clone))
    }

    /// Section `id`'s body ([`Loaded::body`]).
    pub fn body(&self, id: &str) -> Result<Vec<u8>, String> {
        self.program.body(&mut &self.file, id)
    }

    /// Section `bytecode`'s body, without the table's sha256
    /// ([`Loaded::bytecode`]): its module's own hash covers it.
    pub fn bytecode(&self) -> Result<Vec<u8>, String> {
        self.program.bytecode(&mut &self.file)
    }

    /// Where section `id`'s stored bytes lie in the program's own file,
    /// with the sha256 the table gives for them: what a section that is
    /// mapped, not read, is found by. `None` when the checked table has
    /// no such section.
    pub fn place(&self, id: &str) -> Option<Place<'_>> {
        let e = self.program.entry(id)?;
        Some(Place {
            file: &self.file,
            offset: self.program.start.checked_add(e.offset)?,
            len: e.length,
            sha256: e.sha256,
        })
    }
}

/// Where a section's stored bytes lie ([`Opened::place`]).
pub struct Place<'a> {
    /// The program's own file.
    pub file: &'a std::fs::File,
    /// The body's offset in the file.
    pub offset: u64,
    /// The body's stored length.
    pub len: u64,
    /// sha256 of the stored bytes, as the section table gives it.
    pub sha256: [u8; 32],
}

/// `CIG_VALIDATE=1` is set.
pub fn validate_by_env() -> bool {
    std::env::var_os(VALIDATE_ENV).is_some_and(|v| v == "1")
}

/// A stage `c` program may run its native code: `CIG_NATIVE=0` is not
/// set.
pub fn native_by_env() -> bool {
    std::env::var_os(NATIVE_ENV).is_none_or(|v| v != "0")
}

/// Does `bytes` end in a trailer of either format (a program, damaged or not)?
pub fn carries_program(bytes: &[u8]) -> bool {
    let ends_in = |magic: &[u8; 8], len: u64| {
        bytes.len() >= len as usize && bytes[bytes.len() - len as usize..][..8] == *magic
    };
    ends_in(&MAGIC, TRAILER_LEN) || ends_in(&MAGIC2, TRAILER2_LEN)
}

/// The program at the end of `f`, if one is there, with every rule of its
/// format checked. `Ok(None)`: none is; `Err`: one is there and it is
/// damaged. A format 2 program's bodies are not read: [`Loaded::body`]
/// reads one when it is used, and [`Loaded::validate`] reads them all.
///
/// The trailer is `CIGPROG2` (56 bytes) or `CIGPROG1` (48 bytes) at the
/// end. A program's payload starts where its runtime's image ends
/// ([`image_of`]), so a binary built as a program knows it is one even when
/// its trailer is gone (#135): cut short, or with bytes added after it, it
/// is damaged, never `cig`. Two things may follow a trailer and leave the
/// program whole: zero padding, and a PE certificate table (a Windows
/// program signed after it was built).
pub fn read<F: Read + Seek>(f: &mut F) -> Result<Option<Loaded>, String> {
    let Some(mut p) = open(f)? else {
        return Ok(None);
    };
    p.check(f)?;
    Ok(Some(p))
}

/// The first step of a start: find the trailer, read the record (and a
/// format 2 program's table), check the head's sha256. A format 1 program
/// is read and checked whole here, as it always was; a format 2 program's
/// table rules wait for [`Loaded::check`].
fn open<F: Read + Seek>(f: &mut F) -> Result<Option<Loaded>, String> {
    let end = f.seek(SeekFrom::End(0)).map_err(|e| e.to_string())?;
    // The newer trailer is the longer one, so one read of the file's end
    // finds either.
    let last = read_at(f, end.saturating_sub(TRAILER2_LEN), end.min(TRAILER2_LEN))?;
    for (magic, len) in [(MAGIC2, TRAILER2_LEN), (MAGIC, TRAILER_LEN)] {
        let from = (last.len() as u64).checked_sub(len);
        let Some(t) = from.and_then(|from| last.get(from as usize..)) else {
            continue;
        };
        if t[..8] == magic {
            return at_either(f, end - len, t).map(Some);
        }
    }
    let Some(image) = image_of(f, end) else {
        return Ok(None);
    };
    let starts_a_payload = image.end < end
        && read_at(
            f,
            image.end,
            (PAYLOAD_START.len() as u64).min(end - image.end),
        )
        .is_ok_and(|b| PAYLOAD_START.starts_with(&b));
    if !starts_a_payload {
        return Ok(None);
    }
    // Signed after it was built: the certificate table follows the trailer.
    if let Some((at, size)) = image.certificates {
        if at.checked_add(size) == Some(end) {
            for (magic, len) in [(MAGIC2, TRAILER2_LEN), (MAGIC, TRAILER_LEN)] {
                let Some(t_at) = at.checked_sub(len).filter(|t| *t >= image.end) else {
                    continue;
                };
                let t = read_at(f, t_at, len)?;
                if t[..8] == magic && trailer_len(&t).checked_add(image.end) == Some(t_at) {
                    return at_either(f, t_at, &t).map(Some);
                }
            }
        }
    }
    // The newest trailer whose payload runs from the image's end to it.
    let from = end.saturating_sub(TAIL).max(image.end);
    let tail = read_at(f, from, end - from)?;
    for q in memchr::memmem::rfind_iter(&tail, &MAGIC[..7]) {
        let len = match tail.get(q + 7) {
            Some(b'1') => TRAILER_LEN,
            Some(b'2') => TRAILER2_LEN,
            _ => continue,
        };
        let Some(t) = tail.get(q..q + len as usize) else {
            continue;
        };
        let at = from + q as u64;
        if trailer_len(t).checked_add(image.end) != Some(at) {
            continue;
        }
        let p = at_either(f, at, t)?;
        let after = &tail[q + len as usize..];
        if after.iter().all(|b| *b == 0) {
            return Ok(Some(p));
        }
        return Err(format!("{} bytes follow its trailer", after.len()));
    }
    Err(
        "its trailer is not at its end: the file was cut short, or something was written after it"
            .to_string(),
    )
}

/// The program whose trailer, of either format, is `t` at `at`.
fn at_either<F: Read + Seek>(f: &mut F, at: u64, t: &[u8]) -> Result<Loaded, String> {
    if t[..8] == MAGIC2 {
        at_trailer2(f, at, t)
    } else {
        at_trailer(f, at, t)
    }
}

/// The payload length a trailer gives.
fn trailer_len(t: &[u8]) -> u64 {
    u64::from_le_bytes(t[8..16].try_into().expect("eight bytes"))
}

/// The format 1 program whose trailer `t` is at `at`, read and checked whole.
fn at_trailer<F: Read + Seek>(f: &mut F, at: u64, t: &[u8]) -> Result<Loaded, String> {
    let len = trailer_len(t);
    if len > MAX_PAYLOAD || len > at {
        return Err(format!(
            "the trailer says the program is {len} bytes, which this file cannot hold"
        ));
    }
    let payload = read_at(f, at - len, len)?;
    if Sha256::digest(&payload)[..] != t[16..] {
        return Err("the program's bytes do not match the sha256 in its trailer".to_string());
    }
    let p: Program = serde_json::from_slice(&payload)
        .map_err(|e| format!("the program's record does not read: {e}"))?;
    if p.format != FORMAT {
        return Err(format!(
            "the program is in format {}; this cig reads format {FORMAT}",
            p.format
        ));
    }
    if hex::encode(Sha256::digest(p.source.as_bytes())) != p.sha256 {
        return Err("the script does not match the sha256 the program records".to_string());
    }
    check_words(&p.name, &p.file, &p.compiler, &p.cig)?;
    Ok(Loaded {
        start: at - len,
        inner: Inner::One(p),
    })
}

/// What a read says when the file ends before the bytes it was asked for.
const ENDS_EARLY: &str = "the program ends before its trailer says it does";

/// The most [`read_at`] makes room for before its first read: as long
/// as the longest tail and the longest header table a start reads
/// ([`TAIL`], [`HEADERS`]).
const AT_ONCE: u64 = if TAIL > HEADERS { TAIL } else { HEADERS };

/// `len` bytes of `f` from `at`, all of them.
///
/// The buffer has room for all of them before the first is read, up
/// to [`AT_ONCE`], so it is not made anew as it fills. How many `read`
/// calls fill it is the standard library's choice. A buffer that
/// starts empty is made anew as it fills: the start's three reads (the
/// trailer, the record and the table) took eleven `read` calls that
/// way, and take three this way.
///
/// `len` comes from the program's own file (its trailer, its table, its
/// headers), so no more than [`AT_ONCE`] is set aside on its word: a
/// file that ends before `len` is refused as one that ends early
/// whatever `len` is, and a read longer than that grows as the file
/// gives it.
pub(crate) fn read_at<F: Read + Seek>(f: &mut F, at: u64, len: u64) -> Result<Vec<u8>, String> {
    f.seek(SeekFrom::Start(at)).map_err(|e| e.to_string())?;
    let mut b = Vec::with_capacity(len.min(AT_ONCE) as usize);
    f.by_ref()
        .take(len)
        .read_to_end(&mut b)
        .map_err(|e| e.to_string())?;
    if b.len() as u64 != len {
        return Err(ENDS_EARLY.to_string());
    }
    Ok(b)
}

/// A file read at the places [`read_at`] names. A seek of the system's is
/// a call of its own, and the look every start takes at its own file goes
/// from place to place: here the place is kept, and given with each read
/// where the system has such a call.
struct AtPlaces<'f> {
    file: &'f std::fs::File,
    at: u64,
}

impl AtPlaces<'_> {
    fn of(file: &std::fs::File) -> AtPlaces<'_> {
        AtPlaces { file, at: 0 }
    }
}

impl Read for AtPlaces<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        #[cfg(unix)]
        let n = std::os::unix::fs::FileExt::read_at(self.file, buf, self.at)?;
        #[cfg(not(unix))]
        let n = {
            let mut file = self.file;
            file.seek(SeekFrom::Start(self.at))?;
            file.read(buf)?
        };
        self.at += n as u64;
        Ok(n)
    }
}

impl Seek for AtPlaces<'_> {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        let from = |base: u64, by: i64| {
            base.checked_add_signed(by)
                .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::InvalidInput))
        };
        self.at = match to {
            SeekFrom::Start(at) => at,
            SeekFrom::End(by) => from(self.file.metadata()?.len(), by)?,
            SeekFrom::Current(by) => from(self.at, by)?,
        };
        Ok(self.at)
    }
}

/// Where an executable's own image ends in its file, and where a PE's
/// certificate table is (it follows the image, so it is not part of it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Image {
    /// The end of the last thing the headers place in the file.
    pub end: u64,
    /// A PE's certificate table: its offset and size.
    pub certificates: Option<(u64, u64)>,
}

/// The most of a header table read to find an image's end.
const HEADERS: u64 = 1024 * 1024;

/// Where the executable in `f` ends, from its headers: ELF's segments,
/// sections and section header table; a Mach-O's segments and code
/// signature, or a universal binary's last slice; a PE's headers, sections
/// and COFF symbols. `None` for a file that is none of these, or whose
/// headers do not read.
pub fn image_of<F: Read + Seek>(f: &mut F, end: u64) -> Option<Image> {
    let head = read_at(f, 0, end.min(64)).ok()?;
    let plain = |e: u64| Image {
        end: e,
        certificates: None,
    };
    match head.get(..4)? {
        [0x7f, b'E', b'L', b'F'] => elf_end(f, &head, end).map(plain),
        [0xcf, 0xfa, 0xed, 0xfe] => macho_end(f, &head, end).map(plain),
        [0xca, 0xfe, 0xba, 0xbe] => fat_end(f, end).map(plain),
        [b'M', b'Z', ..] => pe_image(f, &head, end),
        _ => None,
    }
}

/// An unsigned integer of `n` bytes at `at` in `b`, little or big endian.
fn int(b: &[u8], at: usize, n: usize, big: bool) -> Option<u64> {
    let s = b.get(at..at.checked_add(n)?)?;
    let v = |acc: u64, x: &u8| acc << 8 | u64::from(*x);
    Some(if big {
        s.iter().fold(0, v)
    } else {
        s.iter().rev().fold(0, v)
    })
}

/// `count` entries of `size` bytes at `off`, when they fit the file.
fn table<F: Read + Seek>(f: &mut F, off: u64, size: u64, count: u64, end: u64) -> Option<Vec<u8>> {
    let len = size.checked_mul(count)?;
    if len > HEADERS || off.checked_add(len)? > end {
        return None;
    }
    read_at(f, off, len).ok()
}

fn elf_end<F: Read + Seek>(f: &mut F, h: &[u8], end: u64) -> Option<u64> {
    let wide = *h.get(4)? == 2;
    let big = *h.get(5)? == 2;
    let n = |at, len| int(h, at, len, big);
    let (phoff, phsize, phnum, shoff, shsize, shnum) = if wide {
        (
            n(32, 8)?,
            n(54, 2)?,
            n(56, 2)?,
            n(40, 8)?,
            n(58, 2)?,
            n(60, 2)?,
        )
    } else {
        (
            n(28, 4)?,
            n(42, 2)?,
            n(44, 2)?,
            n(32, 4)?,
            n(46, 2)?,
            n(48, 2)?,
        )
    };
    let mut last = n(if wide { 52 } else { 40 }, 2)?;
    if phnum > 0 {
        if phsize < if wide { 56 } else { 32 } {
            return None;
        }
        let t = table(f, phoff, phsize, phnum, end)?;
        last = last.max(phoff + phsize * phnum);
        for e in t.chunks_exact(phsize as usize) {
            let (off, len) = if wide {
                (int(e, 8, 8, big)?, int(e, 32, 8, big)?)
            } else {
                (int(e, 4, 4, big)?, int(e, 16, 4, big)?)
            };
            last = last.max(off.checked_add(len)?);
        }
    }
    if shnum > 0 {
        if shsize < if wide { 64 } else { 40 } {
            return None;
        }
        let t = table(f, shoff, shsize, shnum, end)?;
        last = last.max(shoff + shsize * shnum);
        for e in t.chunks_exact(shsize as usize) {
            // SHT_NOBITS (.bss and friends) holds nothing in the file.
            if int(e, 4, 4, big)? == 8 {
                continue;
            }
            let (off, len) = if wide {
                (int(e, 24, 8, big)?, int(e, 32, 8, big)?)
            } else {
                (int(e, 16, 4, big)?, int(e, 20, 4, big)?)
            };
            last = last.max(off.checked_add(len)?);
        }
    }
    Some(last)
}

fn macho_end<F: Read + Seek>(f: &mut F, h: &[u8], end: u64) -> Option<u64> {
    let ncmds = int(h, 16, 4, false)?;
    let size = int(h, 20, 4, false)?;
    let cmds = table(f, 32, size, 1, end)?;
    let mut last = 32 + size;
    let mut at = 0usize;
    for _ in 0..ncmds.min(65_536) {
        let cmd = int(&cmds, at, 4, false)?;
        let len = int(&cmds, at + 4, 4, false)? as usize;
        if len < 8 {
            return None;
        }
        match cmd {
            // LC_SEGMENT_64: fileoff, filesize.
            0x19 => {
                last = last.max(int(&cmds, at + 40, 8, false)?.checked_add(int(
                    &cmds,
                    at + 48,
                    8,
                    false,
                )?)?)
            }
            // LC_CODE_SIGNATURE: dataoff, datasize.
            0x1d => last = last.max(int(&cmds, at + 8, 4, false)? + int(&cmds, at + 12, 4, false)?),
            _ => {}
        }
        at = at.checked_add(len)?;
    }
    Some(last)
}

fn fat_end<F: Read + Seek>(f: &mut F, end: u64) -> Option<u64> {
    let h = read_at(f, 0, end.min(8)).ok()?;
    let count = int(&h, 4, 4, true)?;
    if count == 0 || count > 64 {
        return None;
    }
    let t = table(f, 8, 20, count, end)?;
    let mut last = 8 + 20 * count;
    for e in t.chunks_exact(20) {
        last = last.max(int(e, 8, 4, true)? + int(e, 12, 4, true)?);
    }
    Some(last)
}

fn pe_image<F: Read + Seek>(f: &mut F, h: &[u8], end: u64) -> Option<Image> {
    let pe = int(h, 0x3c, 4, false)?;
    let hdr = table(f, pe, 24, 1, end)?;
    if hdr.get(..4)? != b"PE\0\0" {
        return None;
    }
    let sections = int(&hdr, 6, 2, false)?;
    let symbols = int(&hdr, 12, 4, false)?;
    let nsyms = int(&hdr, 16, 4, false)?;
    let opt_size = int(&hdr, 20, 2, false)?;
    let opt = table(f, pe + 24, opt_size, 1, end)?;
    let (dirs, count_at) = match int(&opt, 0, 2, false)? {
        0x10b => (96, 92),
        0x20b => (112, 108),
        _ => return None,
    };
    let mut last = int(&opt, 60, 4, false)?;
    let t = table(f, pe + 24 + opt_size, 40, sections, end)?;
    for e in t.chunks_exact(40) {
        last = last.max(int(e, 20, 4, false)? + int(e, 16, 4, false)?);
    }
    if symbols != 0 {
        let strings_at = symbols.checked_add(nsyms.checked_mul(18)?)?;
        let strings = int(&read_at(f, strings_at, 4).ok()?, 0, 4, false)?;
        last = last.max(strings_at + strings);
    }
    let certificates = (int(&opt, count_at, 4, false)? > 4)
        .then(|| {
            Some((
                int(&opt, dirs + 32, 4, false)?,
                int(&opt, dirs + 36, 4, false)?,
            ))
        })
        .flatten()
        .filter(|(at, size)| *at != 0 && *size != 0);
    Some(Image {
        end: last,
        certificates,
    })
}

/// What a program says about itself is printed and recorded: its name is
/// a plain word, and nothing it carries holds a control character or an
/// invisible one ([`printable`]): no escape sequence reaches a terminal
/// from a payload, and no name reads backwards (#137).
fn check_words(name: &str, file: &str, compiler: &str, cig: &str) -> Result<(), String> {
    if !good_name(name) {
        return Err(
            "the program's name is not a plain word (letters, digits, `.`, `_`, `-`)".to_string(),
        );
    }
    for (what, v, max) in [
        ("file", file, 4096),
        ("compiler", compiler, 128),
        ("cig", cig, 32),
    ] {
        if v.is_empty() || v.chars().count() > max || !printable(v) {
            return Err(format!("the program's `{what}` is not printable text"));
        }
    }
    Ok(())
}

/// Text that shows as what it says: no control characters (C0, C1), and
/// none of Unicode's invisible ones: the format characters (general
/// category Cf), the bidi controls among them (U+202E shows `tidy\u{202e}gpj.cig`
/// as `tidygic.jpg`), and the line and paragraph separators.
pub fn printable(s: &str) -> bool {
    !s.chars().any(|c| c.is_control() || invisible(c))
}

/// Unicode's format characters (Cf, Unicode 15.1) and its two separators.
fn invisible(c: char) -> bool {
    matches!(c as u32,
        0x00AD | 0x0600..=0x0605 | 0x061C | 0x06DD | 0x070F | 0x0890..=0x0891 | 0x08E2
        | 0x180E | 0x200B..=0x200F | 0x2028..=0x202E | 0x2060..=0x2064 | 0x2066..=0x206F
        | 0xFEFF | 0xFFF9..=0xFFFB | 0x110BD | 0x110CD | 0x13430..=0x1343F
        | 0x1BCA0..=0x1BCA3 | 0x1D173..=0x1D17A | 0xE0001 | 0xE0020..=0xE007F)
}

/// A program's name: a letter or digit, then letters, digits, `.`, `_` or
/// `-`, 64 at most.
pub fn good_name(name: &str) -> bool {
    let b = name.as_bytes();
    !b.is_empty()
        && b.len() <= 64
        && b[0].is_ascii_alphanumeric()
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
}

/// Why a binary that carries a program will not run it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unrunnable {
    /// A trailer is there and what it points at is damaged (E1050).
    Damaged(String),
    /// The program was compiled for another cig (E1051).
    OtherCig {
        /// The program's name.
        name: String,
        /// The cig it was compiled for.
        cig: String,
    },
    /// The system started it with more rights than its caller's: setuid,
    /// setgid or file capabilities (E1054, #134).
    Raised {
        /// The program's name.
        name: String,
    },
    /// It cannot read its own file, so it cannot tell whether it is a
    /// program, and it is not named as `cig` is (E1055, #136).
    Unreadable {
        /// Its file's name.
        name: String,
    },
}

/// The program appended to this executable. `None`: no program, act as
/// `cig`; and, for a binary that carries one, cig's own internal calls
/// ([`SELF_ENV`] with exactly their command line), so a program's binary is
/// never a general `cig`. The marker is taken out of the environment either
/// way, so nothing this process starts inherits it. A program refuses to
/// run when it was compiled for another cig, when the system started it
/// with more rights than its caller's (#134), and when it cannot read
/// itself unless it is named as `cig` is (#136).
///
/// The order is the format's start: the trailer, the record and (format 2)
/// the table are read and the head's sha256 checked; then raised rights,
/// cig's internal calls and another cig are decided; then the table's rules
/// and the stage's sections. No body is read here, unless `CIG_VALIDATE=1`
/// asks for every one to be checked first.
pub fn own() -> Option<Result<Opened, Unrunnable>> {
    let marked = std::env::var_os(SELF_ENV).is_some();
    if marked {
        // Before any thread starts: nothing else reads the environment yet.
        std::env::remove_var(SELF_ENV);
    }
    let Some(f) = open_self() else {
        let name = self_name();
        return (!named_as_cig(&name)).then_some(Err(Unrunnable::Unreadable { name }));
    };
    let mut p = match open(&mut AtPlaces::of(&f)) {
        Ok(None) => return None,
        Ok(Some(p)) => p,
        Err(e) => return Some(Err(Unrunnable::Damaged(e))),
    };
    // A setuid program would run its caller's PATH, and keep its runs and
    // keys where its caller's environment says, with the rights of the
    // file's owner: it stops before it reads any of that.
    if privileged() {
        return Some(Err(Unrunnable::Raised {
            name: p.name().to_string(),
        }));
    }
    if marked {
        let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
        if internal_call(&args) {
            return None;
        }
    }
    if p.cig() != crate::VERSION {
        return Some(Err(Unrunnable::OtherCig {
            name: p.name().to_string(),
            cig: p.cig().to_string(),
        }));
    }
    if let Err(e) = p.check(&mut AtPlaces::of(&f)) {
        return Some(Err(Unrunnable::Damaged(e)));
    }
    if validate_by_env() {
        if let Err(e) = p.validate(&mut AtPlaces::of(&f)) {
            return Some(Err(Unrunnable::Damaged(e)));
        }
    }
    Some(Ok(Opened {
        program: p,
        file: f,
        source: std::cell::OnceCell::new(),
        written: std::cell::OnceCell::new(),
    }))
}

/// The internal calls a program's binary answers as `cig`: the ashtray's
/// background send and the box's network forwarder, exactly as cig makes
/// them.
fn internal_call(args: &[std::ffi::OsString]) -> bool {
    let words: Vec<&str> = args.iter().filter_map(|a| a.to_str()).collect();
    if words.len() != args.len() {
        return false;
    }
    match words.as_slice() {
        ["crash", "flush", "--quiet"] => true,
        // The box, and so its forwarder, is Linux's.
        #[cfg(target_os = "linux")]
        ["internal-forward", sock, port] => {
            std::path::Path::new(sock).is_absolute() && port.parse::<u16>().is_ok()
        }
        _ => false,
    }
}

/// A process the system started with more than its caller's rights
/// (setuid, setgid, file capabilities): a program refuses to run in one.
#[cfg(target_os = "linux")]
pub(crate) fn privileged() -> bool {
    // SAFETY: getauxval reads the process's auxiliary vector; no pointers.
    unsafe { libc::getauxval(libc::AT_SECURE) != 0 }
}

#[cfg(all(unix, not(target_os = "linux")))]
pub(crate) fn privileged() -> bool {
    // SAFETY: plain id queries.
    unsafe { libc::getuid() != libc::geteuid() || libc::getgid() != libc::getegid() }
}

#[cfg(not(unix))]
pub(crate) fn privileged() -> bool {
    false
}

/// This executable's file name, without `.exe`.
fn self_name() -> String {
    std::env::current_exe()
        .ok()
        .or_else(|| std::env::args_os().next().map(std::path::PathBuf::from))
        .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().to_string()))
        .unwrap_or_else(|| "this program".to_string())
}

/// The names `cig` itself goes by: `cig`, cigcompile's `cig-runtime`, and
/// a release asset as downloaded (`cig-v1.15.1-linux-x86_64`).
fn named_as_cig(name: &str) -> bool {
    matches!(name, "cig" | "cig-runtime") || name.starts_with("cig-v")
}

/// This executable, as it was started: on Linux the running image itself
/// (`/proc/self/exe` opens it even after its path was replaced or removed).
fn open_self() -> Option<std::fs::File> {
    #[cfg(target_os = "linux")]
    if let Ok(f) = std::fs::File::open("/proc/self/exe") {
        return Some(f);
    }
    std::fs::File::open(std::env::current_exe().ok()?).ok()
}

/// A command for cig to call itself with: this executable (on Linux the
/// running image, whatever its path holds now), marked ([`SELF_ENV`]) so a
/// program's binary answers it as `cig`.
pub fn self_command() -> std::io::Result<std::process::Command> {
    #[cfg(target_os = "linux")]
    let me = if std::path::Path::new("/proc/self/exe").exists() {
        std::path::PathBuf::from("/proc/self/exe")
    } else {
        std::env::current_exe()?
    };
    #[cfg(not(target_os = "linux"))]
    let me = std::env::current_exe()?;
    let mut c = std::process::Command::new(me);
    c.env(SELF_ENV, "1");
    Ok(c)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn sample() -> Program {
        Program::new("hello", "examples/hello.cig", "exhale \"hi\"\n", "test 0")
    }

    /// The reader a start looks at its own file with gives what the file
    /// itself gives, at every place and from every kind of seek.
    #[test]
    fn a_file_read_at_places_is_the_file() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("f");
        let bytes: Vec<u8> = (0..5_000_u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(&path, &bytes).unwrap();
        let mut plain = std::fs::File::open(&path).unwrap();
        let file = std::fs::File::open(&path).unwrap();
        let mut placed = AtPlaces::of(&file);
        for (to, len) in [
            (SeekFrom::Start(0), 64),
            (SeekFrom::Start(4_990), 64),
            (SeekFrom::End(-56), 56),
            (SeekFrom::End(0), 8),
            (SeekFrom::Current(-100), 40),
            (SeekFrom::Current(10), 40),
            (SeekFrom::Start(9_000), 8),
        ] {
            assert_eq!(placed.seek(to).unwrap(), plain.seek(to).unwrap(), "{to:?}");
            let mut a = Vec::new();
            let mut b = Vec::new();
            placed.by_ref().take(len).read_to_end(&mut a).unwrap();
            plain.by_ref().take(len).read_to_end(&mut b).unwrap();
            assert_eq!(a, b, "{len} bytes at {to:?}");
        }
        assert!(placed.seek(SeekFrom::End(-5_001)).is_err());
        assert_eq!(read_at(&mut placed, 100, 50).unwrap(), bytes[100..150]);
        assert_eq!(read_at(&mut placed, 4_990, 50).unwrap_err(), ENDS_EARLY);
    }

    /// Either trailer is found at the end of a file no longer than itself,
    /// and a file shorter than both holds none.
    #[test]
    fn a_file_as_short_as_a_trailer_is_looked_at_and_not_past() {
        for len in 0..=TRAILER2_LEN + 1 {
            let bytes = vec![b'x'; len as usize];
            assert!(read(&mut Cursor::new(&bytes)).unwrap().is_none(), "{len}");
        }
        // A trailer that says a program lies before it, and nothing does.
        for (magic, len) in [(MAGIC, TRAILER_LEN), (MAGIC2, TRAILER2_LEN)] {
            let mut t = vec![0_u8; len as usize];
            t[..8].copy_from_slice(&magic);
            t[8] = 9;
            let why = match read(&mut Cursor::new(&t)) {
                Err(why) => why,
                Ok(_) => panic!("a program of 9 bytes before a file of {len}"),
            };
            assert!(why.contains("cannot hold"), "{why}");
        }
    }

    #[test]
    fn a_program_reads_back_from_the_end_of_its_runtime() {
        let bytes = append(b"\x7fELF runtime bytes", &sample());
        assert!(carries_program(&bytes));
        let back = read(&mut Cursor::new(&bytes)).unwrap().unwrap();
        assert_eq!(back.format(), 1);
        let back = back.format1().unwrap().clone();
        assert_eq!(back, sample());
        assert_eq!(back.cig, crate::VERSION);
    }

    #[test]
    fn a_runtime_says_the_stages_it_runs_in_its_bytes() {
        // This cig's own mark.
        let mut bytes = b"junk \0cig-runtime-stages=\x01 more".to_vec();
        bytes.extend_from_slice(STAGES_MARK.as_bytes());
        bytes.extend_from_slice(b"tail");
        assert_eq!(runtime_stages(&bytes), "abc");
        for stage in [Stage::A, Stage::B, Stage::C] {
            assert!(runtime_runs(&bytes, stage), "{}", stage.as_str());
        }
        // A cig from before the mark runs `a` and `b`.
        for old in [&b"no mark here"[..], b"\0cig-runtime-version=1.25.0\0"] {
            assert_eq!(runtime_stages(old), "ab");
        }
        // What follows the mark's text is stage letters and a zero, or
        // it is not the mark.
        for not in [
            &b"\0cig-runtime-stages=\0"[..],
            b"\0cig-runtime-stages=abd\0",
            b"\0cig-runtime-stages=abc",
            b"\0cig-runtime-stages=abcabcabcabc\0",
        ] {
            assert_eq!(runtime_stages(not), "ab");
        }
        assert_eq!(runtime_stages(b"\0cig-runtime-stages=ab\0"), "ab");
    }

    #[test]
    fn a_runtime_says_the_bytecode_it_reads_and_gets_no_program_it_cannot_read() {
        let ours = u32::from(cig_bytecode::FORMAT_VERSION);
        // This cig's own mark: what it writes it reads.
        let mut bytes = b"junk \0cig-runtime-bytecode=\x01 more".to_vec();
        bytes.extend_from_slice(STAGES_MARK.as_bytes());
        bytes.extend_from_slice(b"tail");
        assert_eq!(runtime_bytecode(&bytes), ours);
        assert_eq!(stages_made_for(&bytes), "abc");
        // cig 1.26.0's release has the stages and no word on bytecode. It
        // runs stage `c` programs, and none that this cig writes.
        let released = b"\0cig-runtime-stages=abc\0 and \0cig-runtime-version=1.26.0\0";
        assert_eq!(runtime_stages(released), "abc");
        assert_eq!(runtime_bytecode(released), 2);
        assert_eq!(stages_made_for(released), "a");
        for (stage, runs) in [(Stage::A, true), (Stage::B, false), (Stage::C, false)] {
            assert_eq!(runtime_runs(released, stage), runs, "{}", stage.as_str());
        }
        // A reader opens one version: a runtime that reads a later one
        // reads this cig's as little as one that reads an earlier one.
        let says = |n: u32| format!("\0cig-runtime-stages=ab\0cig-runtime-bytecode={n}\0");
        for (n, stages) in [
            (ours, "ab"),
            (ours + 1, "a"),
            (10 * ours, "a"),
            (ours - 1, "a"),
        ] {
            assert_eq!(runtime_bytecode(says(n).as_bytes()), n);
            assert_eq!(stages_made_for(says(n).as_bytes()), stages, "{n}");
        }
        // What follows the mark's text is digits and a zero, or it is not
        // the mark.
        for not in [
            &b"\0cig-runtime-bytecode=\0"[..],
            b"\0cig-runtime-bytecode=3x\0",
            b"\0cig-runtime-bytecode=9",
            b"\0cig-runtime-bytecode=99999999999\0",
        ] {
            assert_eq!(runtime_bytecode(not), 2);
        }
    }

    #[test]
    fn a_runtime_says_its_version_in_its_bytes() {
        let mut bytes = b"junk \0cig-runtime-version=\x01 more".to_vec();
        bytes.extend_from_slice(RUNTIME_MARK.as_bytes());
        bytes.extend_from_slice(b"tail");
        assert_eq!(runtime_version(&bytes).as_deref(), Some(crate::VERSION));
        assert_eq!(runtime_version(b"no mark here"), None);
        assert_eq!(runtime_version(b"\0cig-runtime-version=1.2\0"), None);
    }

    #[test]
    fn a_runtime_without_a_program_is_none() {
        assert!(read(&mut Cursor::new(b"just cig".to_vec()))
            .unwrap()
            .is_none());
        assert!(read(&mut Cursor::new(Vec::new())).unwrap().is_none());
        assert!(!carries_program(b"just cig"));
    }

    #[test]
    fn the_same_inputs_give_the_same_bytes() {
        assert_eq!(append(b"rt", &sample()), append(b"rt", &sample()));
        for b in [build2(), big2(), with_extra(false)] {
            let one = append2(&tiny_elf(), &b).unwrap();
            assert_eq!(one, append2(&tiny_elf(), &b).unwrap());
            // And a rebuild from what was read gives them again.
            let l = read2(&one).unwrap();
            let mut again = Build::new(
                l.name(),
                l.file(),
                &l.source(&mut Cursor::new(&one)).unwrap(),
                l.compiler(),
                &l.record().unwrap().target,
            );
            again.sections = b.sections.clone();
            assert_eq!(append2(&tiny_elf(), &again).unwrap(), one);
        }
    }

    #[test]
    fn a_damaged_payload_is_refused() {
        let mut bytes = append(b"runtime", &sample());
        let at = b"runtime".len() + 5;
        bytes[at] ^= 1;
        let e = read(&mut Cursor::new(&bytes)).unwrap_err();
        assert!(e.contains("sha256"), "{e}");
    }

    #[test]
    fn a_length_past_the_start_is_refused() {
        let mut bytes = append(b"rt", &sample());
        let n = bytes.len();
        bytes[n - 40..n - 32].copy_from_slice(&(u64::MAX).to_le_bytes());
        assert!(read(&mut Cursor::new(&bytes))
            .unwrap_err()
            .contains("cannot hold"));
    }

    #[test]
    fn an_edited_script_with_a_recomputed_trailer_still_fails_its_own_sha256() {
        let mut p = sample();
        p.source = "exhale \"changed\"\n".to_string();
        let payload = serde_json::to_vec(&p).unwrap();
        let mut bytes = b"rt".to_vec();
        bytes.extend_from_slice(&payload);
        bytes.extend_from_slice(&trailer(&payload));
        let e = read(&mut Cursor::new(&bytes)).unwrap_err();
        assert!(
            e.contains("does not match the sha256 the program records"),
            "{e}"
        );
    }

    #[test]
    fn a_hostile_trailer_is_refused_without_reading_past_the_file() {
        let good = append(b"rt", &sample());
        for len in [MAX_PAYLOAD + 1, good.len() as u64, u64::MAX] {
            let mut b = good.clone();
            let n = b.len();
            b[n - 40..n - 32].copy_from_slice(&len.to_le_bytes());
            assert!(read(&mut Cursor::new(&b)).is_err(), "len {len}");
        }
        // The magic alone, in a file too short to hold a trailer, and a zero length.
        assert!(read(&mut Cursor::new(MAGIC.to_vec())).unwrap().is_none());
        let mut zero = b"rt".to_vec();
        zero.extend_from_slice(&trailer(b""));
        assert!(read(&mut Cursor::new(&zero)).is_err());
        // A payload truncated before its trailer.
        let mut cut = good.clone();
        cut.drain(2..10);
        assert!(read(&mut Cursor::new(&cut)).is_err());
    }

    #[test]
    fn deep_nesting_is_refused_not_overflowed() {
        let payload = "[".repeat(1_000_000).into_bytes();
        let mut b = b"rt".to_vec();
        b.extend_from_slice(&payload);
        b.extend_from_slice(&trailer(&payload));
        assert!(read(&mut Cursor::new(&b)).is_err());
    }

    #[test]
    fn a_name_or_file_with_control_characters_is_refused() {
        for bad in [
            "he\x1b[2Jllo",
            "",
            ".hidden",
            "a/b",
            "x".repeat(65).as_str(),
        ] {
            let mut p = sample();
            p.name = bad.to_string();
            let e = read(&mut Cursor::new(&append(b"rt", &p))).unwrap_err();
            assert!(e.contains("plain word"), "{bad:?}: {e}");
        }
        let mut p = sample();
        p.file = "a\nb.cig".to_string();
        assert!(read(&mut Cursor::new(&append(b"rt", &p)))
            .unwrap_err()
            .contains("`file`"));
    }

    #[test]
    fn only_cigs_own_internal_calls_count() {
        let w = |a: &[&str]| a.iter().map(std::ffi::OsString::from).collect::<Vec<_>>();
        assert!(internal_call(&w(&["crash", "flush", "--quiet"])));
        assert_eq!(
            internal_call(&w(&["internal-forward", "/run/x.sock", "3128"])),
            cfg!(target_os = "linux"),
            "the forwarder is the box's, and the box is Linux's"
        );
        assert!(!internal_call(&w(&["internal-forward", "x.sock", "3128"])));
        assert!(!internal_call(&w(&["internal-forward", "/x", "port"])));
        assert!(!internal_call(&w(&["run", "evil.cig"])));
        assert!(!internal_call(&w(&["update"])));
        assert!(!internal_call(&w(&["crash", "flush"])));
        assert!(!internal_call(&w(&[])));
    }

    /// The smallest ELF header: no segments, no sections; its image is the
    /// header's 64 bytes.
    fn tiny_elf() -> Vec<u8> {
        let mut h = vec![0u8; 64];
        h[..6].copy_from_slice(&[0x7f, b'E', b'L', b'F', 2, 1]);
        h[52..54].copy_from_slice(&64u16.to_le_bytes());
        h
    }

    /// A PE32+ with one section of 512 bytes: its image ends at 0x400. The
    /// security directory is patched in by [`sign`].
    fn tiny_pe() -> Vec<u8> {
        let mut b = vec![0u8; 0x400];
        b[..2].copy_from_slice(b"MZ");
        b[0x3c..0x40].copy_from_slice(&0x40u32.to_le_bytes());
        b[0x40..0x44].copy_from_slice(b"PE\0\0");
        let coff = 0x44;
        b[coff..coff + 2].copy_from_slice(&0x8664u16.to_le_bytes());
        b[coff + 2..coff + 4].copy_from_slice(&1u16.to_le_bytes());
        b[coff + 16..coff + 18].copy_from_slice(&240u16.to_le_bytes());
        let opt = coff + 20;
        b[opt..opt + 2].copy_from_slice(&0x20bu16.to_le_bytes());
        b[opt + 60..opt + 64].copy_from_slice(&0x200u32.to_le_bytes());
        b[opt + 108..opt + 112].copy_from_slice(&16u32.to_le_bytes());
        let sec = opt + 240;
        b[sec..sec + 5].copy_from_slice(b".text");
        b[sec + 16..sec + 20].copy_from_slice(&0x200u32.to_le_bytes());
        b[sec + 20..sec + 24].copy_from_slice(&0x200u32.to_le_bytes());
        b
    }

    /// What Authenticode does to a PE: a certificate table at its end, and
    /// the security directory pointing at it.
    fn sign(mut b: Vec<u8>) -> Vec<u8> {
        let at = b.len() as u32;
        let cert = [
            16u32.to_le_bytes(),
            [0x00, 0x02, 0x02, 0x00],
            [7; 4],
            [9; 4],
        ]
        .concat();
        let dir = 0x44 + 20 + 112 + 32;
        b[dir..dir + 4].copy_from_slice(&at.to_le_bytes());
        b[dir + 4..dir + 8].copy_from_slice(&(cert.len() as u32).to_le_bytes());
        b.extend_from_slice(&cert);
        b
    }

    fn read_bytes(b: &[u8]) -> Result<Option<Program>, String> {
        read(&mut Cursor::new(b)).map(|o| o.map(|l| l.format1().expect("format 1").clone()))
    }

    #[test]
    fn this_binarys_image_ends_where_its_file_does() {
        let me = std::env::current_exe().unwrap();
        let len = std::fs::metadata(&me).unwrap().len();
        let mut f = std::fs::File::open(&me).unwrap();
        let image = image_of(&mut f, len).expect("this test binary's headers read");
        assert_eq!(image.end, len, "{}", me.display());
        assert_eq!(image_of(&mut Cursor::new(tiny_elf()), 64).unwrap().end, 64);
        assert_eq!(
            image_of(&mut Cursor::new(tiny_pe()), 0x400).unwrap().end,
            0x400
        );
        assert_eq!(
            image_of(&mut Cursor::new(b"#!/bin/sh\n".to_vec()), 10),
            None
        );
    }

    #[test]
    fn a_program_cut_short_is_damaged_never_cig() {
        let whole = append(&tiny_elf(), &sample());
        assert_eq!(read_bytes(&whole).unwrap(), Some(sample()));
        for cut in [1, 8, 30, 47, 48, 49, 100, whole.len() - 70] {
            let e = read_bytes(&whole[..whole.len() - cut]).unwrap_err();
            assert!(e.contains("not at its end"), "{cut} cut: {e}");
        }
        // The runtime alone is cig, and so is one with something else after
        // its image.
        assert_eq!(read_bytes(&tiny_elf()).unwrap(), None);
        let mut other = tiny_elf();
        other.extend_from_slice(b"an overlay that is not a program");
        assert_eq!(read_bytes(&other).unwrap(), None);
    }

    #[test]
    fn bytes_after_the_trailer_are_damage_and_zeros_are_not() {
        let whole = append(&tiny_elf(), &sample());
        let mut junk = whole.clone();
        junk.extend_from_slice(b"XX");
        let e = read_bytes(&junk).unwrap_err();
        assert!(e.contains("2 bytes follow its trailer"), "{e}");
        let mut padded = whole.clone();
        padded.extend_from_slice(&[0; 4096]);
        assert_eq!(read_bytes(&padded).unwrap(), Some(sample()));
        // A script that names the magic does not fool the search.
        let mut p = sample();
        p.source = "exhale \"CIGPROG1 is the trailer\"\n".to_string();
        p.sha256 = hex::encode(Sha256::digest(p.source.as_bytes()));
        let named = append(&tiny_elf(), &p);
        let e = read_bytes(&named[..named.len() - 48]).unwrap_err();
        assert!(e.contains("not at its end"), "{e}");
        let mut damaged = append(&tiny_elf(), &sample());
        damaged[100] ^= 1;
        damaged.extend_from_slice(b"XX");
        assert!(read_bytes(&damaged).unwrap_err().contains("sha256"));
    }

    #[test]
    fn a_windows_program_signed_after_it_was_built_still_reads() {
        let program = append(&tiny_pe(), &sample());
        assert_eq!(read_bytes(&sign(program.clone())).unwrap(), Some(sample()));
        // The same bytes after it, with no security directory naming them,
        // are damage.
        let mut unsigned = program;
        unsigned.extend_from_slice(&sign(tiny_pe())[0x400..]);
        assert!(read_bytes(&unsigned)
            .unwrap_err()
            .contains("16 bytes follow its trailer"));
        // A signed cig is cig.
        assert_eq!(read_bytes(&sign(tiny_pe())).unwrap(), None);
    }

    #[test]
    fn invisible_characters_in_what_a_program_says_are_damage() {
        for c in [
            '\u{202e}',
            '\u{202a}',
            '\u{2066}',
            '\u{2069}',
            '\u{200e}',
            '\u{200b}',
            '\u{061c}',
            '\u{feff}',
            '\u{2028}',
            '\u{2029}',
            '\u{00ad}',
            '\u{e0041}',
        ] {
            for field in ["file", "compiler", "cig"] {
                let mut p = sample();
                let v = format!("tidy{c}gpj.cig");
                match field {
                    "file" => p.file = v,
                    "compiler" => p.compiler = v,
                    _ => p.cig = v,
                }
                let e = read_bytes(&append(b"rt", &p)).unwrap_err();
                assert!(e.contains(&format!("`{field}`")), "{c:?} in {field}: {e}");
            }
        }
        for good in [
            "tidy.cig",
            "naïve/tidy.cig",
            "日本語.cig",
            "C:\\tools\\tidy.cig",
        ] {
            assert!(printable(good), "{good}");
        }
    }

    #[test]
    fn only_cigs_own_names_run_as_cig_when_unreadable() {
        for name in ["cig", "cig-runtime", "cig-v1.15.1-linux-x86_64"] {
            assert!(named_as_cig(name), "{name}");
        }
        for name in ["tidy", "cigar", "cigo", "Cig", "this program"] {
            assert!(!named_as_cig(name), "{name}");
        }
    }

    #[test]
    fn another_format_is_refused() {
        let mut p = sample();
        p.format = 9;
        let bytes = append(b"rt", &p);
        assert!(read(&mut Cursor::new(&bytes))
            .unwrap_err()
            .contains("format 9"));
    }

    // ----- Format 2 -----

    const TARGET: &str = "x86_64-unknown-linux-musl";

    fn build2() -> Build {
        Build::new(
            "hello",
            "examples/hello.cig",
            "exhale \"hi\"\n",
            "test 0",
            TARGET,
        )
    }

    /// A script long enough to be kept DEFLATE-compressed.
    fn big2() -> Build {
        let source: String = (0..400).map(|n| format!("exhale \"line {n}\"\n")).collect();
        assert!(source.len() >= DEFLATE_FROM);
        Build::new("big", "big.cig", &source, "test 0", TARGET)
    }

    /// `build2` with a test-only section after `source`.
    fn with_extra(required: bool) -> Build {
        let mut b = build2();
        b.sections.push(Section {
            id: "zz-test".to_string(),
            version: 1,
            encoding: Encoding::Stored,
            required,
            bytes: b"a test-only section's body, 41 bytes long".to_vec(),
        });
        b
    }

    fn make2(b: &Build) -> Vec<u8> {
        append2(&tiny_elf(), b).unwrap()
    }

    fn read2(b: &[u8]) -> Result<Loaded, String> {
        read(&mut Cursor::new(b)).and_then(|o| o.ok_or_else(|| "no program".to_string()))
    }

    fn refused(b: &[u8], sentence: &str) {
        let e = read2(b).unwrap_err();
        assert!(e.contains(sentence), "wanted {sentence:?}, got {e:?}");
    }

    /// Where a format 2 program's parts are: the trailer, the payload's
    /// start, the record's length and the table.
    struct Parts {
        t: usize,
        p: usize,
        record_len: usize,
        table: usize,
    }

    fn parts(b: &[u8]) -> Parts {
        let t = b.len() - TRAILER2_LEN as usize;
        let len = u64::from_le_bytes(b[t + 8..t + 16].try_into().unwrap()) as usize;
        let record_len = u32::from_le_bytes(b[t + 16..t + 20].try_into().unwrap()) as usize;
        let count = u16::from_le_bytes(b[t + 20..t + 22].try_into().unwrap()) as usize;
        Parts {
            t,
            p: t - len,
            record_len,
            table: t - count * ENTRY_LEN as usize,
        }
    }

    /// The head sha256 recomputed after an edit to the record or the table.
    fn reseal(b: &mut [u8]) {
        let x = parts(b);
        let head = head_sha256(&b[x.p..x.p + x.record_len], &b[x.table..x.t]);
        b[x.t + 24..x.t + 56].copy_from_slice(&head);
    }

    /// Byte `at` of table entry `n`.
    fn entry_byte(b: &[u8], n: usize, at: usize) -> usize {
        parts(b).table + n * ENTRY_LEN as usize + at
    }

    fn set_u64(b: &mut [u8], at: usize, v: u64) {
        b[at..at + 8].copy_from_slice(&v.to_le_bytes());
    }

    fn get_u64(b: &[u8], at: usize) -> u64 {
        u64::from_le_bytes(b[at..at + 8].try_into().unwrap())
    }

    fn set_u32(b: &mut [u8], at: usize, v: u32) {
        b[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }

    /// The record's text replaced by `edit` (same length), resealed.
    fn edit_record(b: &mut [u8], from: &str, to: &str) {
        assert_eq!(from.len(), to.len());
        let x = parts(b);
        let rec = String::from_utf8(b[x.p..x.p + x.record_len].to_vec()).unwrap();
        assert!(rec.contains(from), "{rec}");
        let rec = rec.replacen(from, to, 1);
        b[x.p..x.p + x.record_len].copy_from_slice(rec.as_bytes());
        reseal(b);
    }

    #[test]
    fn a_format_2_program_reads_back_with_its_record_and_table() {
        let bytes = make2(&with_extra(false));
        assert!(carries_program(&bytes));
        let l = read2(&bytes).unwrap();
        assert_eq!(l.format(), 2);
        assert_eq!(l.start, tiny_elf().len() as u64);
        assert_eq!(
            (l.name(), l.file(), l.cig(), l.compiler(), l.stage()),
            (
                "hello",
                "examples/hello.cig",
                crate::VERSION,
                "test 0",
                Stage::A
            )
        );
        let r = l.record().unwrap();
        assert_eq!(r.target, TARGET);
        assert_eq!(r.opt, "0");
        assert_eq!(r.runtime_sha256, hex::encode(Sha256::digest(tiny_elf())));
        let ids: Vec<&str> = l.table().iter().map(Entry::id).collect();
        assert_eq!(ids, ["source", "zz-test"]);
        assert!(l.entry("source").unwrap().required());
        assert!(!l.entry("zz-test").unwrap().required());
        for e in l.table() {
            assert_eq!((l.start + e.offset) % ALIGN, 0, "{}", e.id());
        }
        assert_eq!(
            l.source(&mut Cursor::new(&bytes)).unwrap(),
            "exhale \"hi\"\n"
        );
        assert_eq!(
            l.body(&mut Cursor::new(&bytes), "zz-test").unwrap(),
            b"a test-only section's body, 41 bytes long"
        );
        // The record: keys in order, no whitespace, no `own_flags` unless set.
        let x = parts(&bytes);
        let rec = std::str::from_utf8(&bytes[x.p..x.p + x.record_len]).unwrap();
        assert!(
            rec.starts_with("{\"format\":2,\"name\":\"hello\",\"file\":"),
            "{rec}"
        );
        assert!(
            rec.contains("\"stage\":\"a\",\"opt\":\"0\",\"target\":"),
            "{rec}"
        );
        assert!(
            !rec.contains("\": ") && !rec.contains(", ") && !rec.contains("own_flags"),
            "{rec}"
        );
        let mut own = build2();
        own.own_flags = true;
        let l = read2(&make2(&own)).unwrap();
        assert!(l.own_flags());
        assert_eq!(l.summary()["own_flags"], true);
    }

    #[test]
    fn a_long_script_is_kept_deflated_and_a_short_one_as_is() {
        let big = make2(&big2());
        let l = read2(&big).unwrap();
        let e = l.entry("source").unwrap();
        assert_eq!(e.encoding(), Some(Encoding::Deflate));
        assert_eq!(e.decoded_len as usize, big2().source.len());
        assert!(
            e.length < e.decoded_len as u64 / 3,
            "{} of {}",
            e.length,
            e.decoded_len
        );
        assert_eq!(l.source(&mut Cursor::new(&big)).unwrap(), big2().source);
        let small = make2(&build2());
        let e = read2(&small).unwrap().entry("source").unwrap().clone();
        assert_eq!(e.encoding(), Some(Encoding::Stored));
        assert_eq!(e.length, 12);
    }

    #[test]
    fn the_writer_refuses_what_a_reader_would() {
        let mut b = with_extra(false);
        b.sections[0].id = "Upper".to_string();
        assert!(append2(b"rt", &b).unwrap_err().contains("lower-case"));
        b.sections[0].id = "toolongid".to_string();
        assert!(append2(b"rt", &b).unwrap_err().contains("longer than 8"));
        b.sections[0].id = "source".to_string();
        assert!(append2(b"rt", &b).unwrap_err().contains("out of order"));
        let mut b = build2();
        for id in ["sbom", "bytecode"] {
            b.sections.push(Section {
                id: id.to_string(),
                version: 1,
                encoding: Encoding::Stored,
                required: false,
                bytes: Vec::new(),
            });
        }
        assert!(append2(b"rt", &b).unwrap_err().contains("out of order"));
        let mut b = build2();
        b.name = ".hidden".to_string();
        assert!(append2(b"rt", &b).unwrap_err().contains("plain word"));
        let mut b = build2();
        b.target = "x".repeat(65);
        assert!(append2(b"rt", &b).unwrap_err().contains("`target`"));
    }

    // One case per rule of the format's section 1, each with its sentence.

    #[test]
    fn rule_trailer_flags() {
        let mut b = make2(&build2());
        let t = parts(&b).t;
        b[t + 22] = 1;
        refused(&b, "the trailer's flags are 0x0001");
    }

    #[test]
    fn rule_payload_length() {
        let good = make2(&build2());
        let t = parts(&good).t;
        let mut b = good.clone();
        set_u64(&mut b, t + 8, MAX_PAYLOAD2 + 1);
        refused(&b, "more than 64 MiB");
        let mut b = good.clone();
        set_u64(&mut b, t + 8, t as u64 + 1);
        refused(&b, "which this file cannot hold");
        let mut b = good;
        set_u64(&mut b, t + 8, u64::MAX);
        refused(&b, "more than 64 MiB");
    }

    #[test]
    fn rule_record_length() {
        let good = make2(&build2());
        let t = parts(&good).t;
        for n in [0, 65_537, u32::MAX] {
            let mut b = good.clone();
            set_u32(&mut b, t + 16, n);
            refused(&b, "a record is 1 to 65,536 bytes");
        }
        let mut b = good;
        let len = get_u64(&b, t + 8);
        set_u32(&mut b, t + 16, len as u32);
        refused(&b, "do not fit in the payload");
    }

    #[test]
    fn rule_section_count() {
        let good = make2(&build2());
        let t = parts(&good).t;
        for n in [0u16, 33, u16::MAX] {
            let mut b = good.clone();
            b[t + 20..t + 22].copy_from_slice(&n.to_le_bytes());
            refused(&b, "a table has 1 to 32");
        }
    }

    #[test]
    fn rule_head_sha256() {
        let good = make2(&with_extra(false));
        let x = parts(&good);
        for at in [x.p, x.p + x.record_len - 1, x.table, x.t - 1, x.t + 30] {
            let mut b = good.clone();
            b[at] ^= 0x01;
            refused(&b, "do not match the sha256 in the trailer");
        }
    }

    #[test]
    fn rule_the_record() {
        let good = make2(&build2());
        let mut b = good.clone();
        let p = parts(&b).p;
        b[p] = b' ';
        reseal(&mut b);
        // A record that does not start as one is not where the image ends,
        // either; at the trailer it is refused by its own rule.
        refused(&b, "does not start with {\"format\":");
        let mut b = good.clone();
        // A stage this cig does not have.
        edit_record(&mut b, "\"stage\":\"a\"", "\"stage\":\"d\"");
        refused(&b, "the program's record does not read");
        let mut b = good.clone();
        edit_record(&mut b, "{\"format\":2,", "{\"format\":3,");
        refused(&b, "the record says format 3, and its trailer is format 2");
        let mut b = good.clone();
        edit_record(&mut b, "\"name\":\"hello\"", "\"name\":\".ello\"");
        refused(&b, "plain word");
        let mut b = good.clone();
        let sha = read2(&good).unwrap().sha256().to_string();
        edit_record(&mut b, &sha[..2], "GG");
        refused(&b, "`sha256` is not a sha256");
        let mut b = good.clone();
        edit_record(&mut b, "x86_64", "\\u202e");
        refused(&b, "`target` is not printable");
        // A key it does not know is ignored.
        let x = parts(&good);
        let rec = std::str::from_utf8(&good[x.p..x.p + x.record_len]).unwrap();
        let rec = rec.replacen("{\"format\":2,", "{\"format\":2,\"later\":{\"a\":1},", 1);
        let src = place("source", 1, Encoding::Stored, true, b"exhale \"hi\"\n").unwrap();
        let b = assemble(&tiny_elf(), rec.as_bytes(), vec![src]).unwrap();
        let l = read2(&b).unwrap();
        assert_eq!(l.source(&mut Cursor::new(&b)).unwrap(), "exhale \"hi\"\n");
    }

    #[test]
    fn rule_section_ids() {
        let good = make2(&with_extra(false));
        let mut b = good.clone();
        let at = entry_byte(&b, 1, 0);
        b[at] = b'Z';
        reseal(&mut b);
        refused(
            &b,
            "section 2 of the table has an id that is not lower-case ASCII, zero-padded",
        );
        let mut b = good.clone();
        let at = entry_byte(&b, 1, 0);
        b[at + 2] = 0;
        reseal(&mut b);
        refused(&b, "not lower-case ASCII, zero-padded");
        let mut b = good.clone();
        let at = entry_byte(&b, 1, 0);
        b[at..at + 8].copy_from_slice(b"source\0\0");
        reseal(&mut b);
        refused(&b, "section `source` appears twice in the table");
        let mut b = good;
        let (a0, a1) = (entry_byte(&b, 0, 0), entry_byte(&b, 1, 0));
        b[a0..a0 + 8].copy_from_slice(b"zz-test\0");
        b[a1..a1 + 8].copy_from_slice(b"source\0\0");
        reseal(&mut b);
        refused(&b, "section `source` is out of order in the table");
    }

    #[test]
    fn rule_encodings_and_flag_bits() {
        let good = make2(&build2());
        let mut b = good.clone();
        let at = entry_byte(&b, 0, 10);
        b[at] = 2;
        reseal(&mut b);
        refused(
            &b,
            "section `source` has encoding 2; this cig reads 0 (stored) and 1 (DEFLATE)",
        );
        let mut b = good;
        let at = entry_byte(&b, 0, 11);
        b[at] = 0x81;
        reseal(&mut b);
        refused(
            &b,
            "section `source` sets flag bits this cig does not know (0x81)",
        );
    }

    #[test]
    fn rule_decoded_sizes() {
        let mut b = make2(&big2());
        let at = entry_byte(&b, 0, 12);
        set_u32(&mut b, at, MAX_PAYLOAD2 as u32 + 1);
        reseal(&mut b);
        refused(
            &b,
            "section `source` decodes to 67108865 bytes, more than 64 MiB",
        );
        let mut b = make2(&build2());
        let at = entry_byte(&b, 0, 12);
        set_u32(&mut b, at, 13);
        reseal(&mut b);
        refused(
            &b,
            "section `source` is stored as is, and its decoded length (13) is not its length (12)",
        );
    }

    #[test]
    fn rule_bounds_and_overlap() {
        let good = make2(&with_extra(false));
        let mut b = good.clone();
        let at = entry_byte(&b, 0, 16);
        set_u64(&mut b, at, 0);
        reseal(&mut b);
        refused(&b, "section `source` starts inside the record");
        let mut b = good.clone();
        let src = get_u64(&b, entry_byte(&b, 0, 16));
        let at = entry_byte(&b, 1, 16);
        set_u64(&mut b, at, src);
        reseal(&mut b);
        refused(&b, "section `zz-test` overlaps the section before it");
        let mut b = good.clone();
        for (field, v) in [(12, 4000u64), (24, 4000)] {
            let at = entry_byte(&b, 1, field);
            if field == 12 {
                set_u32(&mut b, at, v as u32);
            } else {
                set_u64(&mut b, at, v);
            }
        }
        reseal(&mut b);
        refused(&b, "section `zz-test` runs into the section table");
        let mut b = good;
        let at = entry_byte(&b, 1, 24);
        set_u64(&mut b, at, u64::MAX);
        let at = entry_byte(&b, 1, 12);
        set_u32(&mut b, at, u32::MAX);
        reseal(&mut b);
        refused(&b, "decodes to");
    }

    #[test]
    fn rule_alignment_and_padding() {
        let good = make2(&with_extra(false));
        let l = read2(&good).unwrap();
        let (src, extra) = (
            l.entry("source").unwrap().clone(),
            l.entry("zz-test").unwrap().clone(),
        );
        let gap = (extra.offset - (src.offset + src.length)) as usize;
        assert!(gap > 0, "the test needs padding between the two bodies");
        // A body moved off its alignment, its end where it was.
        let mut b = good.clone();
        set_u64(&mut b, entry_byte(&good, 1, 16), extra.offset + 1);
        set_u64(&mut b, entry_byte(&good, 1, 24), extra.length - 1);
        set_u32(&mut b, entry_byte(&good, 1, 12), extra.decoded_len - 1);
        reseal(&mut b);
        refused(
            &b,
            "section `zz-test` does not start at a file offset that is a multiple of 16",
        );
        // Moved by 16: aligned, but more padding than alignment needs.
        let mut b = good.clone();
        set_u64(&mut b, entry_byte(&good, 1, 16), extra.offset + 16);
        set_u64(&mut b, entry_byte(&good, 1, 24), extra.length - 16);
        set_u32(&mut b, entry_byte(&good, 1, 12), extra.decoded_len - 16);
        reseal(&mut b);
        refused(
            &b,
            "bytes lie before section `zz-test`, more than its alignment needs",
        );
        // Padding is not hashed: it must be zero.
        let mut b = good;
        b[l.start as usize + extra.offset as usize - 1] = 1;
        refused(&b, "the padding before section `zz-test` is not zero");
    }

    /// `zero_gap` on a gap of `len` bytes before `before`, shorter than
    /// `align`, in a file whose every other byte is set; `set` is the
    /// one byte of the gap that is not zero, if one is.
    fn gap_of(len: usize, set: Option<usize>, align: u64, before: &str) -> Result<(), String> {
        // The gap starts at an odd offset: `start` and `from` add up.
        let (start, from) = (3, 4);
        let mut b = vec![0xFF; 7];
        b.resize(7 + len, 0);
        b.extend_from_slice(&[0xFF; 9]);
        if let Some(at) = set {
            b[7 + at] = 1 << (at % 8);
        }
        zero_gap(
            &mut Cursor::new(b),
            start,
            from,
            from + len as u64,
            align,
            before,
        )
    }

    /// The longest padding #316 measured before section `native`: whole
    /// words, no tail.
    const LONG_GAP: usize = 63_968;

    #[test]
    fn a_gap_of_zeros_passes_at_every_length() {
        // No word, one to five words, and every length of tail; the
        // bytes on either side of the gap are not zero, and not read.
        for len in (0..=40).chain([LONG_GAP]) {
            let passed = gap_of(len, None, NATIVE_ALIGN, "section `native`");
            assert_eq!(passed, Ok(()), "{len} bytes");
        }
    }

    #[test]
    fn one_byte_set_in_a_gap_is_refused_wherever_it_lies() {
        // Every byte of a word, and every byte of every length of tail.
        for len in 1..=40 {
            for at in 0..len {
                assert_eq!(
                    gap_of(len, Some(at), NATIVE_ALIGN, "section `native`"),
                    Err("the padding before section `native` is not zero".to_string()),
                    "byte {at} of {len}"
                );
            }
        }
    }

    #[test]
    fn bytes_that_are_set_never_cancel_out() {
        // Two equal words and two equal bytes of tail: a fold that
        // compared (`^`) where it gathers (`|`) would call them zero.
        assert!(!all_zero(&[1u8; 18]));
        assert!(!all_zero(&[0x80u8; 16]));
        assert!(all_zero(&[0u8; 18]));
    }

    #[test]
    fn one_byte_set_in_a_long_gap_is_refused() {
        for at in [0, LONG_GAP / 2, LONG_GAP - 1] {
            assert_eq!(
                gap_of(LONG_GAP, Some(at), NATIVE_ALIGN, "section `native`"),
                Err("the padding before section `native` is not zero".to_string()),
                "byte {at}"
            );
        }
    }

    #[test]
    fn a_gap_is_refused_in_the_words_it_always_was() {
        // The longest padding before a body on a multiple of 16, its
        // last byte set: a word and seven bytes.
        assert_eq!(
            gap_of(15, Some(14), ALIGN, "the section table"),
            Err("the padding before the section table is not zero".to_string())
        );
        assert_eq!(
            gap_of(15, Some(0), ALIGN, "section `zz-test`"),
            Err("the padding before section `zz-test` is not zero".to_string())
        );
        // As long as its alignment: refused before a byte is read, so a
        // byte that is set does not change the message.
        assert_eq!(
            gap_of(16, Some(0), ALIGN, "the section table"),
            Err("16 bytes lie before the section table, more than its alignment needs".to_string())
        );
        assert_eq!(
            gap_of(65_536, None, NATIVE_ALIGN, "section `native`"),
            Err(
                "65536 bytes lie before section `native`, more than its alignment needs"
                    .to_string()
            )
        );
        // A gap the file ends inside, by one byte and by all of them.
        for (file, gap) in [(40, 34), (7, LONG_GAP as u64)] {
            assert_eq!(
                zero_gap(
                    &mut Cursor::new(vec![0; file]),
                    3,
                    4,
                    4 + gap,
                    NATIVE_ALIGN,
                    "section `native`"
                ),
                Err("the program ends before its trailer says it does".to_string()),
                "{gap} bytes in a file of {file}"
            );
        }
    }

    /// A native section's body that reads: five bytes of code and no
    /// entry.
    fn native_body() -> Vec<u8> {
        cig_native::Section {
            arch: cig_native::Arch::X86_64,
            module: [7; 32],
            code: vec![0xC3; 5],
            entries: Vec::new(),
            sites: Vec::new(),
            bodies: Vec::new(),
            rule: cig_native::Rule::None,
        }
        .to_bytes()
        .unwrap()
    }

    /// A stage `c` build: `build2` with a `bytecode` and a `native`
    /// section.
    fn build_c() -> Build {
        let mut b = build2();
        b.stage = Stage::C;
        for (id, required, bytes) in [
            ("bytecode", true, b"CIGB".to_vec()),
            (NATIVE_SECTION, false, native_body()),
        ] {
            b.sections.push(Section {
                id: id.to_string(),
                version: 1,
                encoding: Encoding::Stored,
                required,
                bytes,
            });
        }
        b
    }

    #[test]
    fn a_programs_machine_code_has_a_hash_for_each_piece_and_validating_holds_them_to_it() {
        let good = make2(&build_c());
        let l = read2(&good).unwrap();
        let e = l.entry(crate::pieces::SECTION).unwrap().clone();
        assert!(!e.required());
        let body = l.body(&mut Cursor::new(&good), crate::pieces::SECTION);
        let of = Pieces::of(&native_body()).expect("it has code").to_bytes();
        assert_eq!(body, Ok(of));
        // Another hash, with every sum made anew over it.
        let mut b = good.clone();
        let at = (l.start + e.offset) as usize;
        b[at + 41] ^= 1;
        let sum = Sha256::digest(&b[at..at + e.length as usize]);
        let table = entry_byte(&good, 3, 32);
        b[table..table + 32].copy_from_slice(&sum);
        reseal(&mut b);
        let l = read2(&b).unwrap();
        assert_eq!(
            l.validate(&mut Cursor::new(&b)),
            Err("section `pieces` is of another section `native`".to_string())
        );
        // Whatever is given for one, it's made of the code; and a program without machine code
        // has none.
        let mut given = build_c();
        given.sections.push(Section {
            id: crate::pieces::SECTION.to_string(),
            version: crate::pieces::VERSION,
            encoding: Encoding::Stored,
            required: false,
            bytes: vec![0; 72],
        });
        assert_eq!(make2(&given), good);
        let plain = make2(&build2());
        assert!(read2(&plain)
            .unwrap()
            .entry(crate::pieces::SECTION)
            .is_none());
    }

    #[test]
    fn rule_native_code_lies_where_it_can_be_mapped() {
        let good = make2(&build_c());
        let l = read2(&good).unwrap();
        assert_eq!(l.stage(), Stage::C);
        assert_eq!(l.record().unwrap().stage.as_str(), "c");
        assert!(l.stage().on_the_vm() && Stage::B.on_the_vm() && !Stage::A.on_the_vm());
        l.validate(&mut Cursor::new(&good)).unwrap();
        // The table lists it after the sections this cig knows, and last what its code is
        // checked by, which nobody gave.
        let ids: Vec<&str> = l.table().iter().map(Entry::id).collect();
        assert_eq!(ids, ["source", "bytecode", NATIVE_SECTION, "pieces"]);
        let (bc, n) = (
            l.entry("bytecode").unwrap().clone(),
            l.entry(NATIVE_SECTION).unwrap().clone(),
        );
        // On a 64 KiB boundary of the file, behind zeros that stop short
        // of 64 KiB; every other body on its 16.
        assert_eq!((l.start + n.offset) % NATIVE_ALIGN, 0);
        let gap = n.offset - (bc.offset + bc.length);
        assert!((ALIGN..NATIVE_ALIGN).contains(&gap), "{gap}");
        assert_eq!((l.start + bc.offset) % ALIGN, 0);
        // Sixteen bytes on: where any other body may start, and not this.
        let mut b = good.clone();
        set_u64(&mut b, entry_byte(&good, 2, 16), n.offset + 16);
        set_u64(&mut b, entry_byte(&good, 2, 24), n.length - 16);
        set_u32(&mut b, entry_byte(&good, 2, 12), n.decoded_len - 16);
        reseal(&mut b);
        refused(
            &b,
            "section `native` does not start at a file offset that is a multiple of 65536",
        );
        // The padding is not hashed: every byte of it is zero.
        for at in [bc.offset + bc.length, n.offset - 1] {
            let mut b = good.clone();
            b[(l.start + at) as usize] = 1;
            refused(&b, "the padding before section `native` is not zero");
        }
        // It is mapped from the file, so it is kept as it is.
        let mut b = good.clone();
        b[entry_byte(&good, 2, 10)] = Encoding::Deflate.code();
        reseal(&mut b);
        refused(
            &b,
            "section `native` is not stored as it is, and a program maps it from its file",
        );
    }

    #[test]
    fn rule_native_code_is_a_stage_c_programs_and_only_its() {
        // The writer.
        let made = |b: &Build| append2(&tiny_elf(), b).unwrap_err();
        let mut b = build_c();
        b.stage = Stage::B;
        assert_eq!(made(&b), "a stage `b` program has no section `native`");
        let mut b = build_c();
        b.sections.pop();
        assert_eq!(made(&b), "a stage `c` program has a section `native`");
        let mut b = build_c();
        b.sections[1].encoding = Encoding::Deflate;
        assert_eq!(
            made(&b),
            "section `native` is stored as it is: a program maps it from its file"
        );
        // The reader, on a record that says the other stage.
        let mut bytes = make2(&build_c());
        edit_record(&mut bytes, "\"stage\":\"c\"", "\"stage\":\"b\"");
        refused(
            &bytes,
            "a stage `b` program has no section `native`, and this one has one",
        );
        let mut b = build_c();
        b.stage = Stage::B;
        b.sections.pop();
        let mut bytes = make2(&b);
        edit_record(&mut bytes, "\"stage\":\"b\"", "\"stage\":\"c\"");
        refused(
            &bytes,
            "a stage `c` program has a section `native`, and this one has none",
        );
        // A section that does not read is found by the check of every
        // section, and by nothing before it: a start reads no body.
        let mut b = build_c();
        b.sections[1].bytes = b"not a native section".to_vec();
        let bytes = make2(&b);
        let l = read2(&bytes).unwrap();
        let e = l.validate(&mut Cursor::new(&bytes)).unwrap_err();
        assert!(e.starts_with("section `native` does not read: "), "{e}");
    }

    #[test]
    fn an_unknown_required_section_is_refused() {
        refused(
            &make2(&with_extra(true)),
            "the program needs section `zz-test`, which this cig does not read",
        );
    }

    #[test]
    fn an_unknown_optional_section_is_skipped() {
        let b = make2(&with_extra(false));
        let l = read2(&b).unwrap();
        assert_eq!(l.source(&mut Cursor::new(&b)).unwrap(), "exhale \"hi\"\n");
        l.validate(&mut Cursor::new(&b)).unwrap();
    }

    #[test]
    fn a_stage_without_its_section_is_refused() {
        let mut b = build2();
        b.stage = Stage::B;
        refused(
            &make2(&b),
            "a stage `b` program needs section `bytecode`, and this one has none",
        );
        b.sections.push(Section {
            id: "bytecode".to_string(),
            version: 1,
            encoding: Encoding::Stored,
            required: true,
            bytes: b"CIGB".to_vec(),
        });
        assert_eq!(read2(&make2(&b)).unwrap().stage(), Stage::B);
    }

    #[test]
    fn archive_tamper_refused() {
        let good = make2(&with_extra(false));
        let l = read2(&good).unwrap();
        for id in ["source", "zz-test"] {
            let e = l.entry(id).unwrap();
            let mut b = good.clone();
            b[(l.start + e.offset) as usize + 2] ^= 0x20;
            // The start reads no body, so it does not see the change...
            let back = read2(&b).unwrap();
            // ...and a use of the body does, as does CIG_VALIDATE's pass.
            let want =
                format!("section `{id}`'s bytes do not match the sha256 in the section table");
            assert_eq!(back.body(&mut Cursor::new(&b), id).unwrap_err(), want);
            assert_eq!(back.validate(&mut Cursor::new(&b)).unwrap_err(), want);
            if id == "zz-test" {
                assert!(back.source(&mut Cursor::new(&b)).is_ok());
            } else {
                assert_eq!(back.source(&mut Cursor::new(&b)).unwrap_err(), want);
            }
        }
    }

    #[test]
    fn a_body_is_held_to_its_decoded_length_and_its_text_to_the_record() {
        let good = make2(&big2());
        let len = read2(&good).unwrap().entry("source").unwrap().decoded_len;
        for (n, sentence) in [
            (
                len - 1,
                format!("section `source` inflates past the {} bytes", len - 1),
            ),
            (
                len + 1,
                format!(
                    "section `source` inflates to {len} bytes, not the {}",
                    len + 1
                ),
            ),
        ] {
            let mut b = good.clone();
            set_u32(&mut b, entry_byte(&good, 0, 12), n);
            reseal(&mut b);
            let l = read2(&b).unwrap();
            let e = l.source(&mut Cursor::new(&b)).unwrap_err();
            assert!(e.contains(&sentence), "{e}");
        }
        // A body that is not DEFLATE, with a table that says it is.
        let mut b = make2(&build2());
        let at = entry_byte(&b, 0, 10);
        b[at] = 1;
        reseal(&mut b);
        let l = read2(&b).unwrap();
        let e = l.source(&mut Cursor::new(&b)).unwrap_err();
        assert!(e.contains("section `source`"), "{e}");
        // Bytes that match the table, and a text that does not match the record.
        let mut b = make2(&build2());
        let other = hex::encode(Sha256::digest(b"something else"));
        let sha = read2(&b).unwrap().sha256().to_string();
        edit_record(&mut b, &sha, &other);
        let l = read2(&b).unwrap();
        assert_eq!(
            l.source(&mut Cursor::new(&b)).unwrap_err(),
            "the script in section `source` does not match the sha256 the record gives"
        );
        // Bytes that are not UTF-8, with the table's sha256 made to match.
        let mut b = make2(&build2());
        let l = read2(&b).unwrap();
        let at = (l.start + l.entry("source").unwrap().offset) as usize;
        b[at] = 0xff;
        let sha: [u8; 32] = Sha256::digest(&b[at..at + 12]).into();
        let e = entry_byte(&b, 0, 32);
        b[e..e + 32].copy_from_slice(&sha);
        reseal(&mut b);
        let l = read2(&b).unwrap();
        assert_eq!(
            l.source(&mut Cursor::new(&b)).unwrap_err(),
            "section `source` is not UTF-8 text"
        );
    }

    /// A reader that notes every byte it is asked for.
    struct Counting<'a> {
        c: Cursor<&'a [u8]>,
        reads: Vec<(u64, u64)>,
    }

    impl Read for Counting<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let at = self.c.position();
            let n = self.c.read(buf)?;
            if n > 0 {
                self.reads.push((at, at + n as u64));
            }
            Ok(n)
        }
    }

    impl Seek for Counting<'_> {
        fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
            self.c.seek(to)
        }
    }

    #[test]
    fn the_head_is_all_a_start_hashes() {
        for b in [big2(), with_extra(false), with_extra(false)] {
            let bytes = make2(&b);
            let mut c = Counting {
                c: Cursor::new(&bytes),
                reads: Vec::new(),
            };
            let l = read(&mut c).unwrap().unwrap();
            let bodies: Vec<(u64, u64)> = l
                .table()
                .iter()
                .map(|e| (l.start + e.offset, l.start + e.offset + e.length))
                .collect();
            for (a, z) in &c.reads {
                for (ba, bz) in &bodies {
                    assert!(
                        z <= ba || a >= bz,
                        "read {a}..{z} touches a body at {ba}..{bz}"
                    );
                }
            }
            let x = parts(&bytes);
            let read_total: u64 = c.reads.iter().map(|(a, z)| z - a).sum();
            let head = TRAILER2_LEN as usize + x.record_len + (x.t - x.table);
            let most = head + (ALIGN as usize - 1) * (l.table().len() + 1);
            assert!(read_total as usize <= most, "{read_total} > {most}");
        }
    }

    #[test]
    fn a_damaged_format_2_program_never_panics() {
        for b in [with_extra(false), big2()] {
            let good = make2(&b);
            let p = tiny_elf().len();
            for at in p..good.len() {
                for change in [0x01u8, 0x80, 0xff] {
                    let mut bad = good.clone();
                    bad[at] ^= change;
                    match read(&mut Cursor::new(&bad)) {
                        Err(_) => {}
                        Ok(None) => panic!("byte {at} ^ {change:#x}: read as no program"),
                        Ok(Some(l)) => {
                            // Only a body's bytes pass the start; using it refuses them.
                            let in_body = l.table().iter().any(|e| {
                                (l.start + e.offset..l.start + e.offset + e.length)
                                    .contains(&(at as u64))
                            });
                            assert!(in_body, "byte {at} ^ {change:#x} passed outside a body");
                            assert!(
                                l.validate(&mut Cursor::new(&bad)).is_err(),
                                "byte {at} ^ {change:#x}: changed bytes validated"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_format_2_program_cut_short_is_damaged_never_cig() {
        let whole = make2(&with_extra(false));
        assert!(read2(&whole).is_ok());
        for cut in [1, 8, 55, 56, 57, 100, whole.len() - 70] {
            let e = read_bytes2(&whole[..whole.len() - cut]).unwrap_err();
            assert!(e.contains("not at its end"), "{cut} cut: {e}");
        }
        let mut junk = whole.clone();
        junk.extend_from_slice(b"XX");
        assert!(read_bytes2(&junk)
            .unwrap_err()
            .contains("2 bytes follow its trailer"));
        let mut padded = whole.clone();
        padded.extend_from_slice(&[0; 4096]);
        assert_eq!(read2(&padded).unwrap(), read2(&whole).unwrap());
    }

    fn read_bytes2(b: &[u8]) -> Result<Option<Loaded>, String> {
        read(&mut Cursor::new(b))
    }

    #[test]
    fn a_signed_format_2_windows_program_still_reads() {
        let program = append2(&tiny_pe(), &with_extra(false)).unwrap();
        let signed = sign(program.clone());
        let l = read2(&signed).unwrap();
        assert_eq!(
            l.source(&mut Cursor::new(&signed)).unwrap(),
            "exhale \"hi\"\n"
        );
        let mut unsigned = program;
        unsigned.extend_from_slice(&sign(tiny_pe())[0x400..]);
        assert!(read_bytes2(&unsigned)
            .unwrap_err()
            .contains("16 bytes follow its trailer"));
    }

    #[test]
    fn a_trailer_with_another_magic_is_not_a_trailer() {
        let mut b = make2(&build2());
        let t = parts(&b).t;
        b[t + 7] = b'3';
        refused(&b, "not at its end");
    }

    // ----- `read_at` -----

    /// `len` bytes that say where they are: no two parts of a page are
    /// alike, and no two pages.
    fn numbered(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i % 251) as u8).collect()
    }

    /// What a read of a file that ends early gives.
    fn ends_early<T>() -> Result<T, String> {
        Err(ENDS_EARLY.to_string())
    }

    /// A file that keeps what is read of it, and that can end between
    /// two reads.
    struct Watched<'a> {
        file: Cursor<&'a [u8]>,
        /// For each seek to an offset: the offset, the bytes given from
        /// there, and the reads that gave them.
        sought: Vec<(u64, u64, usize)>,
        /// From its seek of this number on, the file is this long. Its
        /// length, as a seek to its end gives it, stays what it was: a
        /// caller holds a read to that length first, so only a file
        /// that ends after it was measured ends inside a read.
        cut: Option<(usize, u64)>,
    }

    impl<'a> Watched<'a> {
        fn new(bytes: &'a [u8]) -> Watched<'a> {
            Watched {
                file: Cursor::new(bytes),
                sought: Vec::new(),
                cut: None,
            }
        }
    }

    impl Read for Watched<'_> {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            let mut room = b.len();
            if let Some((_, len)) = self.cut.filter(|(from, _)| self.sought.len() > *from) {
                room = room.min(len.saturating_sub(self.file.position()) as usize);
            }
            let n = self.file.read(&mut b[..room])?;
            if let Some(s) = self.sought.last_mut() {
                s.1 += n as u64;
                s.2 += 1;
            }
            Ok(n)
        }
    }

    impl Seek for Watched<'_> {
        fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
            if let SeekFrom::Start(at) = to {
                self.sought.push((at, 0, 0));
            }
            self.file.seek(to)
        }
    }

    /// What `run` makes of `bytes` when the file ends inside each of
    /// its reads in turn: for every read, its length and what came of
    /// it, which is the same with one byte of the read missing and
    /// with all of them.
    fn cut_at_each_read<T: PartialEq + std::fmt::Debug>(
        bytes: &[u8],
        run: impl Fn(&mut Watched) -> T,
    ) -> Vec<(u64, T)> {
        let mut whole = Watched::new(bytes);
        run(&mut whole);
        let mut all = Vec::new();
        for (n, (at, len, _)) in whole.sought.iter().enumerate() {
            assert_ne!(*len, 0, "read {n} at {at} is of nothing");
            let cut = |to| {
                let mut f = Watched::new(bytes);
                f.cut = Some((n, to));
                run(&mut f)
            };
            let (short, none) = (cut(at + len - 1), cut(*at));
            assert_eq!(short, none, "read {n}: {len} bytes at {at}");
            all.push((*len, short));
        }
        all
    }

    #[test]
    fn a_read_brings_its_bytes_in_a_buffer_made_once() {
        let file = numbered(AT_ONCE as usize + 70_000);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("numbered");
        std::fs::write(&path, &file).unwrap();
        let on_disk = std::fs::File::open(&path).unwrap();
        // Every length to 40, one past a page, 64 KiB, the most that
        // room is made for, and one more; from the file's start, from
        // an odd offset, and up to the file's last byte.
        for len in (0..=40).chain([4097, 65_536, AT_ONCE, AT_ONCE + 1]) {
            for at in [0, 4093, file.len() as u64 - len] {
                let want = &file[at as usize..(at + len) as usize];
                let mut f = Watched::new(&file);
                let got = read_at(&mut f, at, len).unwrap();
                assert!(got == want, "{len} bytes at {at}");
                // One seek, and up to 8 KiB one read: the first read
                // the std this builds with makes of a file it knows no
                // length of. A new toolchain that fails this is a count
                // to make again, not a defect in `read_at`.
                let reads = match len {
                    0 => 0,
                    1..=8192 => 1,
                    _ => f.sought[0].2,
                };
                assert_eq!(f.sought, [(at, len, reads)], "{len} bytes at {at}");
                // The same from a file on disk, through the `&File` a
                // program's own file is read by.
                let from_disk = read_at(&mut &on_disk, at, len).unwrap();
                assert!(from_disk == want, "{len} bytes at {at} on disk");
                // Room for every byte was there before the first: the
                // buffer is the one that was made, and no longer (as
                // the std this builds with makes it: `with_capacity`
                // promises at least the room asked for).
                if len <= AT_ONCE {
                    assert_eq!(
                        (got.capacity(), from_disk.capacity()),
                        (len as usize, len as usize),
                        "{len} bytes at {at}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_length_the_file_cannot_hold_is_refused_whatever_it_claims() {
        let file = numbered(100);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("numbered");
        std::fs::write(&path, &file).unwrap();
        let on_disk = std::fs::File::open(&path).unwrap();
        // Lengths no file has, and one byte more than the file has:
        // each is refused in the words of a short file, after the
        // bytes that are there and one read that finds the end. No
        // more than `AT_ONCE` is set aside for a length on its word
        // alone. The largest come first: without that bound, room for
        // them is a panic (capacity overflow) before 2^40 is an abort.
        for len in [
            u64::MAX,
            u64::MAX / 2,
            1 << 40,
            101,
            4096,
            AT_ONCE,
            AT_ONCE + 1,
        ] {
            for at in [0, 1, 99, 100, 5000] {
                let there = 100u64.saturating_sub(at);
                let mut f = Watched::new(&file);
                assert_eq!(
                    read_at(&mut f, at, len),
                    Err("the program ends before its trailer says it does".to_string()),
                    "{len} bytes at {at}"
                );
                let reads = if there > 0 { 2 } else { 1 };
                assert_eq!(f.sought, [(at, there, reads)], "{len} bytes at {at}");
                assert_eq!(
                    read_at(&mut &on_disk, at, len),
                    ends_early(),
                    "{len} bytes at {at} on disk"
                );
            }
        }
        // A file of nothing.
        assert_eq!(
            read_at(&mut Cursor::new(Vec::new()), 0, u64::MAX / 2),
            ends_early()
        );
        assert_eq!(read_at(&mut Cursor::new(Vec::new()), 0, 0), Ok(Vec::new()));
    }

    #[test]
    fn a_start_says_the_program_ends_early_at_whichever_read_it_ends_in() {
        type Start = Result<Option<()>, String>;
        let early = || -> Start { ends_early() };
        // What `open` gives for a file that is not a program: cig itself.
        let cig = || -> Start { Ok(None) };
        let start = |b: &[u8]| cut_at_each_read(b, |f| read(f).map(|p| p.map(|_| ())));
        let (t2, t1) = (TRAILER2_LEN, TRAILER_LEN);
        let prefix = PAYLOAD_START.len() as u64;

        // Format 2 with its trailer at the file's end: the trailer,
        // the record, the table, then the four paddings `check` holds
        // to zero (`zero_gap`'s own reads, in the same words).
        let two = make2(&build_c());
        let x = parts(&two);
        let (record, table) = (x.record_len as u64, (x.t - x.table) as u64);
        let got = start(&two);
        assert_eq!(
            got[..3],
            [(t2, early()), (record, early()), (table, early())]
        );
        assert_eq!(got.len(), 7, "{got:?}");
        assert!(got[3..].iter().all(|(_, r)| *r == early()), "{got:?}");

        // Format 1: the last 56 bytes, which hold its trailer as they
        // would the other, and the payload.
        let one = append(&tiny_elf(), &sample());
        let payload = one.len() as u64 - 64 - t1;
        assert_eq!(start(&one), [(t2, early()), (payload, early())]);

        // Zeros after the trailer. Either trailer is looked for at the
        // end; then the image's head and the payload's first bytes,
        // and a file that ends in either is not seen to be a program;
        // then the tail, and the program at the trailer found in it.
        let zeros = [0; 4096];
        let padded = [&one[..], &zeros].concat();
        assert_eq!(
            start(&padded),
            [
                (t2, early()),
                (64, cig()),
                (prefix, cig()),
                (padded.len() as u64 - 64, early()),
                (payload, early()),
            ]
        );
        let padded = [&two[..], &zeros].concat();
        let got = start(&padded);
        assert_eq!(
            got[..6],
            [
                (t2, early()),
                (64, cig()),
                (prefix, cig()),
                (padded.len() as u64 - 64, early()),
                (record, early()),
                (table, early()),
            ]
        );
        assert_eq!(got.len(), 10, "{got:?}");
        assert!(got[6..].iter().all(|(_, r)| *r == early()), "{got:?}");

        // Signed after it was built: the PE's head, its COFF header,
        // its optional header and its section table (none of them a
        // program's read), the payload's first bytes, then the trailer
        // looked for before the certificate table, as `CIGPROG2` and
        // as `CIGPROG1`, and the program at it.
        let headers = [(64, cig()), (24, cig()), (240, cig()), (40, cig())];
        let signed = sign(append(&tiny_pe(), &sample()));
        assert_eq!(
            start(&signed),
            [
                &[(t2, early())][..],
                &headers,
                &[
                    (prefix, cig()),
                    (t2, early()),
                    (t1, early()),
                    (payload, early())
                ],
            ]
            .concat()
        );
        let build = with_extra(false);
        let signed = sign(append2(&tiny_pe(), &build).unwrap());
        let x = parts(&make2(&build));
        let (record, table) = (x.record_len as u64, (x.t - x.table) as u64);
        let got = start(&signed);
        assert_eq!(
            got[..9],
            [
                &[(t2, early())][..],
                &headers,
                &[
                    (prefix, cig()),
                    (t2, early()),
                    (record, early()),
                    (table, early())
                ],
            ]
            .concat()
        );
        assert_eq!(got.len(), 11, "{got:?}");
        assert!(got[9..].iter().all(|(_, r)| *r == early()), "{got:?}");
    }

    #[test]
    fn an_image_that_ends_inside_a_read_of_its_headers_is_no_image() {
        // Each is an image that ends where its file does; the lengths
        // are its reads, and a file that ends inside any of them has
        // no image that is known.
        let held = |image: &[u8], reads: &[u64]| {
            let end = image.len() as u64;
            assert_eq!(
                image_of(&mut Cursor::new(image), end).map(|i| i.end),
                Some(end)
            );
            let none: Vec<(u64, Option<Image>)> = reads.iter().map(|len| (*len, None)).collect();
            assert_eq!(cut_at_each_read(image, |f| image_of(f, end)), none);
        };

        // ELF: the head, one program header, one section header.
        let mut elf = tiny_elf();
        elf.resize(64 + 56 + 64, 0);
        elf[32..40].copy_from_slice(&64u64.to_le_bytes());
        elf[54..56].copy_from_slice(&56u16.to_le_bytes());
        elf[56..58].copy_from_slice(&1u16.to_le_bytes());
        elf[40..48].copy_from_slice(&120u64.to_le_bytes());
        elf[58..60].copy_from_slice(&64u16.to_le_bytes());
        elf[60..62].copy_from_slice(&1u16.to_le_bytes());
        held(&elf, &[64, 56, 64]);

        // Mach-O: the head, and its load commands (one segment, which
        // is the file).
        let mut macho = vec![0u8; 32 + 72];
        macho[..4].copy_from_slice(&[0xcf, 0xfa, 0xed, 0xfe]);
        macho[16..20].copy_from_slice(&1u32.to_le_bytes());
        macho[20..24].copy_from_slice(&72u32.to_le_bytes());
        macho[32..36].copy_from_slice(&0x19u32.to_le_bytes());
        macho[36..40].copy_from_slice(&72u32.to_le_bytes());
        macho[32 + 48..32 + 56].copy_from_slice(&104u64.to_le_bytes());
        held(&macho, &[64, 72]);

        // A universal binary: the head, its count, its one slice.
        let mut fat = vec![0u8; 64];
        fat[..4].copy_from_slice(&[0xca, 0xfe, 0xba, 0xbe]);
        fat[4..8].copy_from_slice(&1u32.to_be_bytes());
        fat[16..20].copy_from_slice(&28u32.to_be_bytes());
        fat[20..24].copy_from_slice(&36u32.to_be_bytes());
        held(&fat, &[64, 8, 20]);

        // PE with a COFF string table at its end: the head, the COFF
        // header, the optional header, the section table, and the
        // table's own length (four bytes at an offset the headers
        // give, which nothing holds to the file's length first).
        let mut pe = tiny_pe();
        pe[0x4c..0x50].copy_from_slice(&0x3f0u32.to_le_bytes());
        pe[0x3f0..0x3f4].copy_from_slice(&16u32.to_le_bytes());
        held(&pe, &[64, 24, 240, 40, 4]);
    }

    #[test]
    fn a_section_says_the_program_ends_early_by_every_way_to_it() {
        let whole = make2(&build_c());
        let l = read2(&whole).unwrap();
        let len = |id: &str| l.entry(id).unwrap().length;
        let (source, bytecode, native) = (len("source"), len("bytecode"), len(NATIVE_SECTION));
        let pieces = len(crate::pieces::SECTION);

        // Each reader of a section, one read a body.
        let cut = |run: &dyn Fn(&mut Watched) -> Result<(), String>| cut_at_each_read(&whole, run);
        for id in ["source", "bytecode", NATIVE_SECTION, crate::pieces::SECTION] {
            assert_eq!(
                cut(&|f| l.stored(f, id).map(|_| ())),
                [(len(id), ends_early())],
                "{id}"
            );
            assert_eq!(
                cut(&|f| l.body(f, id).map(|_| ())),
                [(len(id), ends_early())],
                "{id}"
            );
        }
        assert_eq!(
            cut(&|f| l.bytecode(f).map(|_| ())),
            [(bytecode, ends_early())]
        );
        assert_eq!(cut(&|f| l.source(f).map(|_| ())), [(source, ends_early())]);
        // `validate`: every body in the table's order, the machine code beside what it's checked
        // by, then the script.
        assert_eq!(
            cut(&|f| l.validate(f)),
            [
                (source, ends_early()),
                (bytecode, ends_early()),
                (native, ends_early()),
                (pieces, ends_early()),
                (native, ends_early()),
                (source, ends_early())
            ]
        );

        // The program's own file, as a start keeps it. src/native.rs
        // reads section `native` from the `Place` it is given, and the
        // section's footer alone to count its bodies: the two reads
        // below.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("program");
        std::fs::write(&path, &whole).unwrap();
        let opened = || Opened {
            program: l.clone(),
            file: std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&path)
                .unwrap(),
            source: std::cell::OnceCell::new(),
            written: std::cell::OnceCell::new(),
        };
        let footer = cig_native::FOOTER_LEN as u64;
        let o = opened();
        let place = o.place(NATIVE_SECTION).unwrap();
        let mut file = place.file;
        assert_eq!(
            read_at(&mut file, place.offset, place.len),
            Ok(native_body())
        );
        assert_eq!(
            read_at(&mut file, place.offset + place.len - footer, footer),
            Ok(native_body()[(native - footer) as usize..].to_vec())
        );
        assert_eq!(o.source(), Ok("exhale \"hi\"\n"));
        assert_eq!(o.bytecode(), Ok(b"CIGB".to_vec()));
        assert_eq!(o.body(NATIVE_SECTION), Ok(native_body()));

        // The file ends one byte before the section does, each section
        // in turn from the last.
        for id in [crate::pieces::SECTION, NATIVE_SECTION, "bytecode", "source"] {
            let o = opened();
            let place = o.place(id).unwrap();
            assert_eq!(
                (place.len, &place.sha256),
                (len(id), &l.entry(id).unwrap().sha256)
            );
            o.file.set_len(place.offset + place.len - 1).unwrap();
            let mut file = place.file;
            assert_eq!(
                read_at(&mut file, place.offset, place.len),
                ends_early(),
                "{id}"
            );
            if id == NATIVE_SECTION {
                assert_eq!(
                    read_at(&mut file, place.offset + place.len - footer, footer),
                    ends_early()
                );
            }
            assert_eq!(o.body(id), ends_early(), "{id}");
            match id {
                "bytecode" => assert_eq!(o.bytecode(), ends_early()),
                "source" => assert_eq!(o.source(), ends_early()),
                _ => {}
            }
        }
    }
}
