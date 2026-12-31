// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! A module's native code, from where it lies to code the VM can call:
//! a stage `c` program's, from the program's file (cig-compile's
//! decision 0006), and a script's, from the tin's native cache.
//!
//! A stage `c` program is a stage `b` program with a `native` section:
//! machine code for some of its functions. This module finds the
//! section ([`Source::of`]) and, when a run first calls one of the
//! script's functions, loads it ([`Source::load`]). On Linux that reads
//! the section's tables and no code: the code is mapped from the
//! program's own file, where it lies, a piece at a time, each when the
//! first function in it is wanted, and each is read and checked first
//! (section `pieces`, [`crate::pieces`]; decision 0051). On Windows and
//! macOS the whole section is read and checked, and its code copied into
//! memory nothing outside the process can write
//! ([`cig_native::Mapped::of_bytes`]); the file is not mapped at
//! all. Whatever stops that is an [`Unused`], and the program runs its
//! bytecode: nothing a program does depends on its native code being
//! used.
//!
//! A script under `cig run` has no file of its own to carry a section.
//! `cig cherry warm` keeps its native code in the tin's native cache
//! ([`crate::burn::nativecache`]), and a later run that finds an entry
//! there offers the entry's head, which the cache read and checked with
//! no byte of its code ([`Source::cached`]). Loading that reads no code
//! either: it holds the head's tables to the module and gives a
//! [`Lazy`], which loads one body at a time, the first time a frame of
//! the body's function is on top ([`Lazy::load`]). A body's code is
//! read and checked against the MAC of its row, copied into a memory
//! file of its own, the file is sealed against every change, and the
//! sealed copy is mapped: the tin's own file is never mapped, because
//! nothing stops it being written after a MAC was checked. A function
//! the run never enters costs no read of its code.
//!
//! An entry's typed entries are one unit of code, the start of the
//! section's code with a row of its own, because typed functions call
//! one another. It is loaded the same way and as late
//! ([`Lazy::unit`]): the first time a call finds a typed entry for the
//! types of its arguments.
//!
//! This is the one place cig answers for bytes it runs
//! ([`cig_native::Mapped::arm`]): once for a program's section, once
//! for a body of an entry, and once for an entry's unit. The VM, which
//! calls the code, has no `unsafe` of its own.

use crate::burn::nativecache::Head;
use crate::program::{Opened, Stage, NATIVE_SECTION};
#[cfg(target_os = "linux")]
use crate::{pieces::Pieces, program::Encoding};
use cig_native::{Arch, Code, MapError, Mapped, Tables};
use sha2::{Digest, Sha256};

/// Whether this cig keeps native code for scripts in the tin on the
/// system and machine it was built for, which is wherever it loads
/// native code at all ([`cig_native::loader::LOADS`]): Linux and macOS on
/// x86-64 and aarch64, Windows on x86-64. Where it does not, no run
/// looks for native code in the tin and `cig cherry warm` keeps none.
pub(crate) const KEEPS: bool = cig_native::loader::LOADS;

/// Whether a run starts a compiler by itself here (decision 0009): after
/// it, and beside it. Linux and macOS, on x86-64 and aarch64, and
/// Windows on x86-64: wherever native code is kept and loaded
/// ([`KEEPS`]).
///
/// What such a start is held to on each: on Linux the idle scheduling
/// class and a limit on the compiler's processor time set on it by its
/// id; on macOS the background state (`PRIO_DARWIN_BG`, which lowers its
/// use of the processor and of the disk) and a limit the asking process
/// has for the moment of the start, which the compiler inherits; on
/// Windows the idle priority class and a job the asking process makes
/// before the start and puts the compiler into right after it, which
/// holds the compiler to that class and to a limit on its processor
/// time, and is not ended when the asking process is. On all three the
/// compiler is one whose file and folder nobody else may write.
pub(crate) const WARMS_ITSELF: bool = cfg!(any(
    all(
        any(target_os = "linux", target_os = "macos"),
        any(target_arch = "x86_64", target_arch = "aarch64")
    ),
    all(windows, target_arch = "x86_64")
));

/// Whether this cig times a script's runs with and without its native
/// code (decision 0012) and has a run that lasts try its functions
/// (decisions 0017 and 0023): where it reads the two clocks those go by,
/// a process's and a thread's processor time
/// ([`crate::burn::paces::sample`], [`crate::burn::paces::worked`]).
/// Linux and macOS, on x86-64 and aarch64, and Windows on x86-64.
/// Elsewhere a warmed script runs its native code and nothing is timed,
/// tried or asked for a try.
///
/// A Mac with Apple's own processor has cores of two kinds. A run's
/// sample says which kind it ended on, samples of two kinds are not held
/// to each other, and where the kind cannot be told a run is no sample
/// (`crate::burn::paces`, `kinds`).
///
/// On Windows the two clocks count cycles and not nanoseconds: its
/// processor times move once in 15.6 ms. A time is only ever held to
/// another of the same record or the same trial, so nothing else differs
/// (`crate::pace`).
pub(crate) const TIMES: bool = cfg!(any(
    all(
        any(target_os = "linux", target_os = "macos"),
        any(target_arch = "x86_64", target_arch = "aarch64")
    ),
    all(windows, target_arch = "x86_64")
));

/// Why a program runs without its native code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unused {
    /// This cig has no loader for the machine it runs on.
    Unsupported,
    /// The section is not one the compiler wrote for this program on
    /// this machine: what is wrong with it.
    Damaged(String),
    /// The system would not give the mapping: its reason.
    Refused(String),
    /// This cig was built by a Rust whose library lays a list or a map out
    /// otherwise than native code reads them ([`cig_native::block`]).
    Unlike,
    /// The system has no memory of the length in which the registers that native code runs on
    /// stay where they are ([`cig_native::room`]): a limit on the process's addresses.
    NoRoom,
}

impl std::fmt::Display for Unused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Unused::Unsupported => write!(
                f,
                "this cig loads no native code on this system (it does on {})",
                cig_native::loader::LOADS_ON
            ),
            Unused::Damaged(what) => write!(f, "section `native` is damaged: {what}"),
            Unused::Refused(why) => write!(f, "the system did not map section `native`: {why}"),
            Unused::Unlike => write!(
                f,
                "this cig was built by a Rust whose lists lie in memory otherwise than native code reads them"
            ),
            Unused::NoRoom => write!(
                f,
                "the system has no {} MiB of addresses for the registers that native code runs on",
                (crate::vm::room_for_registers() * cig_native::value::SIZE).div_ceil(1 << 20)
            ),
        }
    }
}

/// Where a module's native code lies: what loads it when a run first
/// needs it. A stage `c` program's is a section of the program's own
/// file ([`Source::of`]); a script's, under `cig run`, is an entry of
/// the tin's native cache ([`Source::cached`]).
pub struct Source(Kind);

enum Kind {
    /// The `native` section of the image this process runs.
    Image {
        file: std::fs::File,
        offset: u64,
        len: u64,
        sha256: [u8; 32],
        /// Where section `pieces` lies, by which the code is checked a piece
        /// at a time. `None` where the program has none.
        #[cfg(target_os = "linux")]
        pieces: Option<Stored>,
    },
    /// An entry of the tin's native cache: its head, read and checked,
    /// which holds the rows its bodies are checked against and the path
    /// they are read from, and no descriptor.
    Cached(Head),
}

/// Where a section's bytes lie in the image, and what the section table says
/// they hash to.
#[cfg(target_os = "linux")]
struct Stored {
    offset: u64,
    len: u64,
    sha256: [u8; 32],
}

#[cfg(target_os = "linux")]
impl Stored {
    /// Section `pieces` of `program`, where it has one that this cig reads.
    fn pieces_of(program: &Opened) -> Option<Stored> {
        let entry = program.loaded().entry(crate::pieces::SECTION)?;
        let is_read =
            entry.version == crate::pieces::VERSION && entry.encoding() == Some(Encoding::Stored);
        let at = program.place(crate::pieces::SECTION).filter(|_| is_read)?;
        Some(Stored {
            offset: at.offset,
            len: at.len,
            sha256: at.sha256,
        })
    }
}

/// What a source loads to ([`Source::load`]).
pub enum Loaded {
    /// A stage `c` program's section: its code and its tables. The code is
    /// mapped and can be called, or it comes when it's asked for
    /// ([`Code::brings`]).
    Section(Code, Tables),
    /// An entry of the cache: its checked tables, its bodies one at a
    /// time, and its entries' unit.
    Entry(Lazy),
}

/// An entry of the native cache whose bodies, and whose entries' unit,
/// are loaded when they are asked for. It holds the entry's head, so it
/// is made only of an entry whose header, rows and tables passed the
/// header's MAC, and only by [`Source::load`], after those tables were
/// held to the module the process runs.
pub struct Lazy {
    head: Head,
}

impl Lazy {
    /// The entry's tables: every body's function and resume points.
    pub fn tables(&self) -> &Tables {
        self.head.tables()
    }

    /// The function whose body the entry holds to be tried, where it holds
    /// one ([`Head::tries`]).
    pub fn tries(&self) -> Option<u32> {
        self.head.tries()
    }

    /// Body `index` of the tables as code of its own, for function
    /// `func`, which is the function that asks: its bytes read from the
    /// entry's file, which is opened for the read and closed after it,
    /// and checked against the MAC of its row
    /// ([`Head::body`]), copied into a memory file that is then sealed
    /// against every change, mapped from there and made callable. The
    /// [`Code`] has that one body, at index 0.
    ///
    /// [`Unused::Damaged`] when the body does not pass its MAC (or its
    /// file is gone, or cannot be opened), when it is a body for another
    /// function than `func`, or when `arm` refuses it;
    /// [`Unused::Refused`] when the system gives no memory file or no
    /// mapping. Nothing is mapped then, and no other body is touched.
    ///
    /// Never inlined: it runs once a function, and what it costs is
    /// counted under its own name.
    #[inline(never)]
    pub fn load(&self, index: usize, func: u32) -> Result<Code, Unused> {
        let Some(body) = self.head.body(index) else {
            return Err(Unused::Damaged(format!(
                "body {index} did not read back with the MAC of its row"
            )));
        };
        // The body is the asking function's. Its tables hold the one
        // body, with the function its row was signed for.
        let made_for = body.tables().bodies.first().map(|b| b.func);
        if made_for != Some(func) {
            return Err(Unused::Damaged(match made_for {
                Some(other) => {
                    format!(
                        "body {index} is for function {other}, and function {func} asked for it"
                    )
                }
                None => format!("body {index} names no function"),
            }));
        }
        // The very bytes the cache checked, and no copy of them.
        let code = body.code();
        #[cfg(target_os = "linux")]
        let file = cig_native::loader::sealed(code).map_err(refused)?;
        #[cfg(target_os = "linux")]
        let mapped = Mapped::map(&file, 0, code.len()).map_err(refused)?;
        // Windows and macOS have no memory file to seal: the same bytes
        // go into memory that is written once (`Mapped::of_bytes`).
        #[cfg(not(target_os = "linux"))]
        let mapped = Mapped::of_bytes(code).map_err(refused)?;
        // SAFETY: `arm` asks its caller for two things, and for one body
        // of an entry neither stands on what the image's stands on.
        //
        // On Windows and macOS there is no file under the mapping: it is
        // a copy of `code`, in a section with no handle and no name or in
        // anonymous memory whose maximum protection was lowered and read
        // back, written before it could be run and not after. `arm`
        // compares it with `code`, the buffer whose MAC was checked. The
        // rest of this text is Linux's for its file, and the chain of
        // checks below is every system's.
        //
        // The file does not change under the mapping. `file` is a memory
        // file `sealed` made a moment ago from `code`: it has no name in
        // any file system, and before it was handed back it was sealed
        // against writing, growing and shrinking, and against taking a
        // seal off, and the seals were read back. No write to it and no
        // writable mapping of it can be made any more, by this process
        // or any other. This process gives its descriptor to nobody: it
        // is closed on `exec`, and closed for good when this function
        // returns. `arm` compares the mapping with `code` after the
        // seals, when nothing can change it any more. And the bytes
        // sealed are the bytes whose MAC was checked, because they are
        // one buffer: `body` owns the buffer `Head::body` read into and
        // checked, `sealed` was given `body.code()`, and `arm` is given
        // the same slice. Nothing reads the tin's file between the MAC
        // and the map.
        //
        // The bytes are code to run, entered as the tables say. Nothing
        // here can show that: no check tells generated code from any
        // other. What makes it sound to run these bytes is whose they
        // are, and that is a chain of checks, each made before this
        // line:
        //
        // - The header's MAC covers the header (which holds the entry's
        //   name and the module), every row whole (function, offset,
        //   length and the row's own MAC) and the tables part. It is
        //   under the native key: a file only this user reads, which
        //   only `cig cherry warm`, run by this user, signs with.
        //   `Found::head` checked it before it made the `Head` this
        //   `Lazy` holds, so the rows and the tables in that head are
        //   the ones `warm` installed together, for this module on this
        //   machine; and `Source::load` held those tables to the module
        //   this process loaded (`fits`) before it made the `Lazy`.
        // - The body's row is tied to the tables' body `index`: the head
        //   was made only when `cache::extents` of the tables equaled
        //   the rows' places, which gives a row a body in the tables'
        //   order, after the one row of the entries' unit where the
        //   tables hold an entry; and `Head::body` takes the row at
        //   `index`, or at `index + 1` behind a unit's. So the function
        //   and the resume points `body.tables()` carries are the ones
        //   signed with that row. That function is the one that asked:
        //   a body for another was refused above, so the code a caller
        //   keeps for a function was signed for that function.
        // - The bytes are tied to that row: `Head::body` took their
        //   MAC over the entry's name, the function, the offset, the
        //   length and the bytes, and compared it with the MAC in the
        //   row the head has held in memory since the attach, not with
        //   anything read later. Two entries of one module share a
        //   name, so the name does not tell them apart; the rows do.
        //   Whatever the tin's file holds by now, bytes read from it
        //   are used only when they are the ones this entry was signed
        //   with, at this place, for this function.
        // - A body alone is enterable at offset 0, and this is the one
        //   link cig cannot check: it is the generator's to keep, as
        //   the convention `arm` states is. `warm` installs only a
        //   section made by the compiler it started. That compiler
        //   makes each body as one function's code in one buffer of
        //   its own and refuses a body that needs a relocation, and a
        //   body reaches the runtime only through the context (decision
        //   0007, point 2): so a body refers to no byte outside its own
        //   extent, and a row's extent runs from its body's first byte
        //   to the next body's. That is part of what a section's
        //   `INTERFACE` version names: a generator whose bodies shared
        //   code or constants would have to change it, and `warm`
        //   takes no compiler of another interface. What holds a real
        //   generator to it is cig-compile's differential suite, which
        //   runs every script warmed through this load. In its section
        //   a body's place is a multiple of the machine's instruction
        //   size and of nothing more ([`cig_native::Arch::code_align`]),
        //   so nothing in a body can rest on more than that; mapped
        //   alone it starts a page, and every distance inside it is
        //   what it was. `body.tables()` hold that one body at offset 0
        //   with its own resume points, and `arm` holds the mapping to
        //   exactly `code`.
        //
        // Whoever can make an entry that passes already runs code as
        // this user.
        unsafe { mapped.arm(code, body.tables()) }.map_err(refused)
    }
}

impl Lazy {
    /// The entries' unit as code of its own: its bytes read from the
    /// entry's file, which is opened for the read and closed after it,
    /// and checked against the MAC of the unit's row
    /// ([`Head::unit`]), copied into a memory file that is then sealed
    /// against every change, mapped from the file's first byte and made
    /// callable with tables that hold the unit alone. The [`Code`] has
    /// every typed entry of the entry's tables, at its index there, and
    /// no body.
    ///
    /// [`Unused::Damaged`] when the entry holds no typed entry, when the
    /// unit does not pass its MAC, or when `arm` refuses it;
    /// [`Unused::Refused`] when the system gives no memory file or no
    /// mapping. Nothing is mapped then, and no body is touched.
    ///
    /// Never inlined: a run asks for it once, and what it costs is
    /// counted under its own name.
    #[inline(never)]
    pub fn unit(&self) -> Result<Code, Unused> {
        if self.head.entries() == 0 {
            return Err(Unused::Damaged(
                "the entry holds no typed entry, and so no unit".to_string(),
            ));
        }
        let Some(unit) = self.head.unit() else {
            return Err(Unused::Damaged(
                "the entries' unit did not read back with the MAC of its row".to_string(),
            ));
        };
        // The very bytes the cache checked, and no copy of them.
        let code = unit.code();
        #[cfg(target_os = "linux")]
        let file = cig_native::loader::sealed(code).map_err(refused)?;
        #[cfg(target_os = "linux")]
        let mapped = Mapped::map(&file, 0, code.len()).map_err(refused)?;
        // Windows and macOS: as a body's (`Lazy::load`).
        #[cfg(not(target_os = "linux"))]
        let mapped = Mapped::of_bytes(code).map_err(refused)?;
        // SAFETY: `arm` asks its caller for two things. For the entries'
        // unit the first stands as it does for a body (`Lazy::load`),
        // and the second on the same chain of checks, with the unit's
        // own links in it.
        //
        // The file does not change under the mapping. `file` is a memory
        // file `sealed` made a moment ago from `code`: it has no name in
        // any file system, and before it was handed back it was sealed
        // against writing, growing and shrinking, and against taking a
        // seal off, and the seals were read back. No write to it and no
        // writable mapping of it can be made any more, by this process
        // or any other. This process gives its descriptor to nobody: it
        // is closed on `exec`, and closed for good when this function
        // returns. `arm` compares the mapping with `code` after the
        // seals, when nothing can change it any more. And the bytes
        // sealed are the bytes whose MAC was checked, because they are
        // one buffer: `unit` owns the buffer `Head::unit` read into and
        // checked, `sealed` was given `unit.code()`, and `arm` is given
        // the same slice. Nothing reads the tin's file between the MAC
        // and the map.
        //
        // The bytes are code to run, entered as the tables say. Nothing
        // here can show that: no check tells generated code from any
        // other. What makes it sound to run these bytes is whose they
        // are, and that is a chain of checks, each made before this
        // line:
        //
        // - The header's MAC covers the header (which holds the entry's
        //   name and the module), every row whole (function, offset,
        //   length and the row's own MAC) and the tables part, which
        //   holds the entry table and the sites. It is under the native
        //   key, a file the cache takes only when it is a plain file of
        //   32 bytes that belongs to the user this process runs as and
        //   that nobody else can read (`modcache::read_key`). Holding
        //   that key is all that signing an entry takes: the signer is
        //   `nativecache::install`, a public function, and that `cig
        //   cherry warm` alone calls it outside tests is a fact about
        //   this tree and not about the key. Whatever calls it with the
        //   key is code this user ran with this user's rights, which is
        //   the trust this comment ends on. `Found::head` checked
        //   it before it made the `Head` this `Lazy` holds, so the rows,
        //   the entries and the sites in that head are the ones `warm`
        //   installed together, for this module on this machine; and
        //   `Source::load` held those tables to the module this process
        //   loaded before it made the `Lazy` (`fits`: every entry is for
        //   a function of that module, not its top level, and takes as
        //   many arguments as the function has parameters).
        // - The unit's row is tied to the tables: the head was made only
        //   when `cache::extents` of the tables equaled the rows'
        //   places, and for tables that hold an entry `extents` gives
        //   the first row as the unit's, from the code's first byte to
        //   the first body's (to the code's end where there is no
        //   body), and refuses tables with an entry whose offset is not
        //   inside it. `Head::unit` answers only for tables that hold an
        //   entry, and takes that first row.
        // - The bytes are tied to that row: `Head::unit` took their MAC
        //   over the entry's name, the row's function (the number that
        //   names the unit), its offset, its length and the bytes, and
        //   compared it with the MAC in the row the head has held in
        //   memory since the attach, not with anything read later.
        //   Whatever the tin's file holds by now, bytes read from it are
        //   used only when they are the ones this entry was signed with
        //   as its unit.
        // - `unit.tables()` are the head's entries and sites, with the
        //   unit's length for the code's and no body: `Head::unit` makes
        //   them of the head's tables and that row's length, and nothing
        //   else can make them. `arm` holds the mapping to exactly
        //   `code`, and every entry's offset to the inside of it. So an
        //   entry is called at the offset and with the count of
        //   arguments that were signed with these bytes.
        // - The rows the VM holds a call's arguments to, in count and in
        //   type, before it calls an entry are of these same tables.
        //   `vm::Native::lazy` makes them from `Lazy::tables`, which are
        //   this head's tables, the ones `Head::unit` makes
        //   `unit.tables()` of; it keeps this `Lazy` beside them and
        //   loads the unit from it (`Native::load_unit`), and uses the
        //   unit only when its code has as many entries as there are
        //   rows. Both are the head's one entry table in its own order,
        //   so entry `i` of the code is called with arguments of the
        //   types row `i` was signed with.
        //
        // What cig cannot check is the generator's to keep, and for the
        // unit it is three things:
        //
        // - That an entry's offset starts a function of the entry
        //   convention that reads exactly its arguments, as `arm`
        //   states it. `warm` installs only a section made by the
        //   compiler it started, after holding every entry to a
        //   function of the kept module and its parameter count
        //   (`accept`, in `cherry`), and no reader can hold it to more.
        // - That the unit is whole without what followed it in its
        //   section. Typed functions call one another directly, by
        //   distances the generator resolved when it linked them into
        //   one piece of code, and the bodies were put after that piece
        //   with nothing resolved between the two: so nothing in the
        //   unit refers past the unit's end. That is the generator's
        //   layout, and no check here sees it. Given it, the unit runs
        //   here as it runs in a compiled program, where the same bytes
        //   are the start of the program's one mapping: that mapping
        //   starts on a page boundary (`Mapped::map` takes no other
        //   offset), and this one maps the memory file from its first
        //   byte, so every byte of the unit is as far from every other,
        //   and from the start of a page, as it is there.
        // - That a typed function leaves only by returning, to its
        //   caller in the unit or to the VM with a status; calls no
        //   helper; and touches no memory but the context, its argument
        //   and result slots and its own stack: `arm`'s text.
        //
        // These three are part of what a section's `INTERFACE` version
        // names, and `warm` takes no compiler of another interface. No
        // test of this crate holds a real generator to them: the unit
        // armed in its tests is hand-made, and its entries call nothing.
        //
        // Whoever can make an entry that passes already runs code as
        // this user.
        unsafe { mapped.arm(code, unit.tables()) }.map_err(refused)
    }
}

/// A program's section as it lies in its file, checked against the
/// sha256 the program's section table gives, and its tables.
fn read_image(
    file: &std::fs::File,
    offset: u64,
    len: u64,
    sha256: &[u8; 32],
) -> Result<(Vec<u8>, Tables), Unused> {
    let mut file = file;
    let body = crate::program::read_at(&mut file, offset, len).map_err(Unused::Damaged)?;
    if Sha256::digest(&body)[..] != sha256[..] {
        return Err(Unused::Damaged(
            "its bytes do not match the sha256 in the section table".to_string(),
        ));
    }
    let tables = Tables::parse(&body).map_err(|e| Unused::Damaged(e.to_string()))?;
    Ok((body, tables))
}

/// A program's section of which only the tables are read: they lie behind the code, and
/// section `pieces` has the hash of them and of each piece of the code. `fits` is asked of the
/// tables before anything is mapped. The code comes a piece at a time from here on
/// ([`Code::brings`]), but for the typed entries', which is there at once where there are any:
/// one of them may call any other.
#[cfg(target_os = "linux")]
fn in_pieces(
    file: std::fs::File,
    (offset, len): (u64, u64),
    pieces: &Stored,
    fits: impl FnOnce(&Tables) -> Result<(), Unused>,
) -> Result<Loaded, Unused> {
    let read = |at, len| crate::program::read_at(&mut &file, at, len).map_err(Unused::Damaged);
    let damaged = |what: &str| Unused::Damaged(what.to_string());
    let body = read(pieces.offset, pieces.len)?;
    if Sha256::digest(&body)[..] != pieces.sha256[..] {
        return Err(damaged(
            "section `pieces`' bytes do not match the sha256 in the section table",
        ));
    }
    let pieces = Pieces::parse(&body, len).map_err(Unused::Damaged)?;
    // No longer than the section: that was looked at.
    let code = u64::from(pieces.code());
    let end = read(offset.saturating_add(code), len.saturating_sub(code))?;
    if !pieces.is_the_end(&end) {
        return Err(damaged(
            "its tables do not match their hash in section `pieces`",
        ));
    }
    let tables = Tables::parse_end(&end, len).map_err(|e| Unused::Damaged(e.to_string()))?;
    if tables.code_len != pieces.code() {
        return Err(damaged("its code is not as long as section `pieces` says"));
    }
    fits(&tables)?;
    let (mapped, lies) = Mapped::room_for(file, offset, code as usize).map_err(refused)?;
    let piece = pieces.piece();
    let is_right = Box::new(move |at: usize, bytes: &[u8]| pieces.are_right(at, bytes));
    // SAFETY: what `Source::load` says of a program's section on Linux, word for word, but for
    // the way from the program's head to the bytes: the head covers the section table, that has
    // the sha256 of section `pieces` (checked above), and that has the hash of the tables
    // (checked above) and of each piece of the code, which `is_right` is asked about before the
    // piece is mapped. The mapping is compared with the bytes it was asked about.
    let code = unsafe { mapped.arm_in_pieces(lies, &tables, piece, is_right) }.map_err(refused)?;
    if !tables.entries.is_empty() {
        code.brings_the_entries().map_err(refused)?;
    }
    Ok(Loaded::Section(code, tables))
}

/// The tables are for this machine and for the module this process
/// runs: `module` is the module's hash and `arity` gives function `i`'s
/// parameter count (`None` past the module's last function).
fn fits(
    tables: &Tables,
    host: Arch,
    module: &[u8; 32],
    arity: &impl Fn(u32) -> Option<usize>,
) -> Result<(), Unused> {
    let damaged = |what: String| Err(Unused::Damaged(what));
    if tables.arch != host {
        return damaged("its code is for another machine".to_string());
    }
    if &tables.module != module {
        return damaged("it was compiled from another bytecode module".to_string());
    }
    for (at, e) in tables.entries.iter().enumerate() {
        match arity(e.func) {
            _ if e.func == 0 => return damaged(format!("entry {at} is for the top level")),
            None => {
                return damaged(format!(
                    "entry {at} is for function {}, which the module does not have",
                    e.func
                ))
            }
            Some(n) if n != e.args.len() => {
                return damaged(format!(
                    "entry {at} takes {} arguments, and function {} has {n} parameters",
                    e.args.len(),
                    e.func
                ))
            }
            Some(_) => {}
        }
    }
    for (at, b) in tables.bodies.iter().enumerate() {
        if arity(b.func).is_none() {
            return damaged(format!(
                "body {at} is for function {}, which the module does not have",
                b.func
            ));
        }
    }
    Ok(())
}

/// A section's code: its first `code_len` bytes.
fn code_of<'a>(section: &'a [u8], tables: &Tables) -> Result<&'a [u8], Unused> {
    section
        .get(..tables.code_len as usize)
        .ok_or_else(|| Unused::Damaged("its code is longer than it is".to_string()))
}

/// The loader a run's native code goes through on this system, in the two
/// forms a run says it in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Loader {
    /// One word, for a run's record and its counters.
    pub(crate) word: &'static str,
    /// The same in a sentence.
    pub(crate) said: &'static str,
}

/// The loader of this system: of a compiled program's own section
/// (`compiled`), or of an entry the tin keeps. `None` where this cig loads
/// no native code.
///
/// On Linux a compiled program's code is mapped from the program's file and
/// a kept entry's from a sealed memory file; Windows and macOS have one way
/// for both ([`cig_native::loader::Mapped::of_bytes`]).
pub(crate) fn loader(compiled: bool) -> Option<Loader> {
    if !KEEPS {
        return None;
    }
    Some(if cfg!(target_os = "linux") && compiled {
        Loader {
            word: "program-file",
            said: "a private mapping of the program's own file",
        }
    } else {
        Loader {
            word: cig_native::loader::WAY,
            said: if cfg!(windows) {
                "a section of the page file"
            } else if cfg!(target_os = "macos") {
                "an anonymous mapping"
            } else {
                "a sealed memory file"
            },
        }
    })
}

thread_local! {
    /// Why the native code a program was given did not load, where it was
    /// asked for and the program then held none: the first such reason on
    /// this thread since the last [`take_unloaded`]. The program itself
    /// keeps only that it holds none.
    static UNLOADED: std::cell::RefCell<Option<Unused>> = const { std::cell::RefCell::new(None) };
}

/// A program was given native code and holds none of it: `why`. Kept for
/// the run to say ([`take_unloaded`]), the first reason alone.
pub(crate) fn unloaded(why: &Unused) {
    UNLOADED.with(|kept| {
        kept.borrow_mut().get_or_insert_with(|| why.clone());
    });
}

/// The reason [`unloaded`] kept, taken: a run takes it when it begins, so
/// that it says nothing of another's, and when it ends.
pub(crate) fn take_unloaded() -> Option<Unused> {
    UNLOADED.with(|kept| kept.borrow_mut().take())
}

/// What a loader's error is to a run.
pub(crate) fn refused(e: MapError) -> Unused {
    match e {
        MapError::Unsupported => Unused::Unsupported,
        MapError::Refused(e) => Unused::Refused(e.to_string()),
        e => Unused::Damaged(e.to_string()),
    }
}

impl Source {
    /// A stage `c` program's native section. `None` for any other
    /// program; when `CIG_NATIVE=0` says to run the bytecode alone; on a
    /// system cig loads no native code on; and when the program's file
    /// cannot be shown to be the image this process runs: only that
    /// file's code is ever run.
    pub fn of(program: &Opened) -> Option<Source> {
        if program.stage() != Stage::C || !crate::program::native_by_env() {
            return None;
        }
        let place = program.place(NATIVE_SECTION)?;
        Some(Source(Kind::Image {
            file: running_image(place.file)?,
            offset: place.offset,
            len: place.len,
            sha256: place.sha256,
            #[cfg(target_os = "linux")]
            pieces: Stored::pieces_of(program),
        }))
    }

    /// An entry's head from the tin's native cache, for the module it
    /// was found for. A [`Head`] is made only by the cache's own read,
    /// after the entry's header, rows and tables passed the header's
    /// MAC, and it holds the rows a body's bytes are later checked
    /// against: that is what [`Lazy::load`] stands on when it maps a
    /// body's code and makes it callable.
    pub fn cached(head: Head) -> Source {
        Source(Kind::Cached(head))
    }

    /// What the section holds, read and checked, without loading it:
    /// the machine its code is for, how many entries it has and how
    /// many bodies.
    pub fn describe(&self) -> Result<(Arch, usize, usize), Unused> {
        let of = |t: &Tables| (t.arch, t.entries.len(), t.bodies.len());
        match &self.0 {
            Kind::Image {
                file,
                offset,
                len,
                sha256,
                ..
            } => read_image(file, *offset, *len, sha256).map(|(_, tables)| of(&tables)),
            Kind::Cached(head) => Ok(of(head.tables())),
        }
    }

    /// How many bodies the section has. For a program's section it is
    /// what the footer says, from one read of the footer alone: 0 when
    /// it cannot be read or is no footer. Nothing is trusted on that
    /// number; it only says whether the section is worth loading before
    /// a call asks for it. For an entry of the cache it is the count of
    /// the tables that were checked.
    pub fn bodies(&self) -> usize {
        match &self.0 {
            Kind::Image {
                file, offset, len, ..
            } => {
                let footer = cig_native::FOOTER_LEN as u64;
                let Some(at) = len.checked_sub(footer) else {
                    return 0;
                };
                let mut file = file;
                crate::program::read_at(&mut file, offset + at, footer)
                    .ok()
                    .and_then(|footer| cig_native::bodies_in(&footer))
                    .map_or(0, |n| n as usize)
            }
            Kind::Cached(head) => head.bodies(),
        }
    }

    /// How many typed entries an entry of the cache holds, of the
    /// tables that were checked. 0 for a program's section, which is
    /// not read to say.
    pub fn typed(&self) -> usize {
        match &self.0 {
            Kind::Image { .. } => 0,
            Kind::Cached(head) => head.entries(),
        }
    }

    /// The source is an entry of the tin's native cache, whose code is
    /// loaded a piece at a time ([`Lazy`]), and not a program's
    /// section.
    pub fn is_cached(&self) -> bool {
        matches!(self.0, Kind::Cached(_))
    }

    /// Load the source for the module this process runs: `module` is
    /// the module's hash and `arity` gives function `i`'s parameter
    /// count (`None` past the module's last function). The source is
    /// taken: an entry's head goes into what is loaded.
    ///
    /// Refused as damaged: bytes that do not match the table's sha256, a
    /// body that does not read, code for another machine or compiled
    /// from another module, and an entry for the top level, for a
    /// function the module does not have, or with another argument count
    /// than its function's.
    ///
    /// A program's section is read, checked, mapped and made callable:
    /// on Linux its tables now and its code a piece at a time, from the
    /// program's own file, where it lies ([`Code::brings`]); on
    /// Windows and macOS whole, as a copy of the bytes that were checked
    /// ([`Mapped::of_bytes`]). An entry of
    /// the cache has its tables held to the module and no code read:
    /// each body is loaded when it is asked for ([`Lazy::load`]), and
    /// never mapped from the tin's file.
    pub fn load(
        self,
        module: &[u8; 32],
        arity: impl Fn(u32) -> Option<usize>,
    ) -> Result<Loaded, Unused> {
        let Some(host) = Arch::host() else {
            return Err(Unused::Unsupported);
        };
        if !crate::value::blocks_agree() {
            return Err(Unused::Unlike);
        }
        match self.0 {
            Kind::Image {
                file,
                offset,
                len,
                sha256,
                #[cfg(target_os = "linux")]
                pieces,
            } => {
                #[cfg(target_os = "linux")]
                if let Some(pieces) = pieces {
                    let fits = |tables: &Tables| fits(tables, host, module, &arity);
                    return in_pieces(file, (offset, len), &pieces, fits);
                }
                let (body, tables) = read_image(&file, offset, len, &sha256)?;
                fits(&tables, host, module, &arity)?;
                let code = code_of(&body, &tables)?;
                #[cfg(target_os = "linux")]
                let mapped = Mapped::map(&file, offset, code.len()).map_err(refused)?;
                // Windows and macOS: no view of the file. The bytes just
                // read and held to their sha256 are copied into memory
                // that is written once and then cannot be (`of_bytes`).
                #[cfg(not(target_os = "linux"))]
                let mapped = Mapped::of_bytes(code).map_err(refused)?;
                // SAFETY: `arm` asks its caller for two things.
                //
                // On Windows and macOS the first is not asked of the file:
                // the mapping is no view of it. It is a copy, in a section
                // with no handle and no name (Windows) or in anonymous
                // memory whose maximum protection was lowered and read back
                // (macOS), of the very slice `arm` is given, which is the
                // slice whose sha256 was checked. What the file holds after
                // the read does not reach it.
                //
                // On Linux:
                // The file does not change under the mapping. `file` is the
                // image this process is running ([`running_image`] made sure of
                // it): the system maps this process's own code from that same
                // file, private and executable, exactly as this mapping is. If
                // that file could change under the process, the code now running
                // would change with it; this mapping is exposed to nothing the
                // process is not already exposed to, and where the system
                // refuses writes to a running executable, as Linux does, to
                // nothing at all. The mapping lives until the process ends.
                //
                // The bytes are code to run. Nothing here can show that: no
                // check tells generated code from any other, and the hashes
                // below show that the file is whole, not who made it. What makes
                // it sound to run these bytes is whose they are: they are part
                // of the executable this process is, put there by whoever built
                // it, as the runtime's own code was, which is already running.
                // Running them trusts nobody the process does not already trust.
                // What the checks add is that they are the bytes that builder
                // meant: the section matches the sha256 its table gives (checked
                // in `read_image`), the program's head covers the table (checked when
                // the program was opened), `arm` checks that the mapping holds
                // the bytes that were read, the footer names the bytecode module
                // this process loaded, and every entry is for a function of that
                // module with its parameter count (checked above). `cigcompile`
                // makes a section whose entries follow the convention `arm`
                // states; a builder that put other code there has made a program
                // that does something else, as one that changed the runtime has.
                let code = unsafe { mapped.arm(code, &tables) }.map_err(refused)?;
                Ok(Loaded::Section(code, tables))
            }
            Kind::Cached(head) => {
                // The tables passed the header's MAC with the rows; here
                // they are held to the module this process loaded. No
                // code is read, sealed or mapped: `Lazy::load` does that
                // for one body, when a frame of its function is first on
                // top.
                fits(head.tables(), host, module, &arity)?;
                Ok(Loaded::Entry(Lazy { head }))
            }
        }
    }
}

/// A new handle on the image this process runs, when `file` is that
/// image: the one file whose bytes are as stable as this process's own
/// code. `None` when it is not, or when the system gives no way to tell.
///
/// Linux has the image itself (`/proc/self/exe`), whatever its path
/// holds by now. Windows and macOS have the path the process was
/// started from and no more: there the image is the file that path
/// names, and a section's bytes are never mapped from it, only read,
/// checked against their sha256 and copied ([`Source::load`]).
#[cfg(target_os = "linux")]
fn running_image(file: &std::fs::File) -> Option<std::fs::File> {
    use std::os::unix::fs::MetadataExt;
    let image = std::fs::File::open("/proc/self/exe").ok()?;
    let (a, b) = (image.metadata().ok()?, file.metadata().ok()?);
    (a.dev() == b.dev() && a.ino() == b.ino()).then_some(image)
}

/// Every other Unix: the file the program's own path names, when it is
/// `file` (the same device and inode). `None` where cig loads no native
/// code ([`cig_native::loader::LOADS`]): macOS is the one such system
/// where it does.
#[cfg(all(unix, not(target_os = "linux")))]
fn running_image(file: &std::fs::File) -> Option<std::fs::File> {
    use std::os::unix::fs::MetadataExt;
    if !cig_native::loader::LOADS {
        return None;
    }
    let image = std::fs::File::open(std::env::current_exe().ok()?).ok()?;
    let (a, b) = (image.metadata().ok()?, file.metadata().ok()?);
    (a.dev() == b.dev() && a.ino() == b.ino()).then_some(image)
}

/// Windows: the file the program's own path names, when it is `file`
/// (the same volume and file index). `None` where cig loads no native
/// code, which is Windows on ARM.
#[cfg(windows)]
fn running_image(file: &std::fs::File) -> Option<std::fs::File> {
    if !cig_native::loader::LOADS {
        return None;
    }
    let image = std::fs::File::open(std::env::current_exe().ok()?).ok()?;
    (file_id(&image)? == file_id(file)?).then_some(image)
}

/// What Windows tells two handles on one file by: the volume's serial
/// number and the file's index on it.
#[cfg(windows)]
fn file_id(file: &std::fs::File) -> Option<(u32, u32, u32)> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };
    // SAFETY: every bit pattern is a value of the structure.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: a handle `file` keeps open for the length of the call, and
    // a pointer to a local the call writes.
    let read = unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) };
    (read != 0).then_some((
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
    ))
}

/// No other target has a loader: there is nothing to map.
#[cfg(not(any(unix, windows)))]
fn running_image(_file: &std::fs::File) -> Option<std::fs::File> {
    None
}

// Open to the crate's other tests: the VM's tests of an entry take
// their scratch home and their installed entries from here.
#[cfg(test)]
pub(crate) mod tests {
    use crate::value::Value;

    /// `cig_native::value`'s constants describe cig's own `Value`: a
    /// null, a true, an int and a float carry their tag and payload
    /// where the constants say they do, so native code and the runtime
    /// read the same bytes for the same values.
    #[test]
    fn cigs_value_agrees_with_cig_natives_constants() {
        assert!(cig_native::value::agrees(
            &Value::Null,
            &Value::bool(true),
            (&Value::Int(-123_456_789), -123_456_789),
            (&Value::float(2.5_f64), 2.5_f64),
        ));
    }

    /// So do `cig_native::block`'s, of every block of the library's that a value
    /// points to: native code counts the holders of a function, a builtin, a module
    /// and a chain by them, and finds what a closure shares. Where this fails no
    /// result is wrong, and no program of this build runs native code
    /// ([`super::Unused::Unlike`]). A list's block, a map's and a text's are cig's
    /// own, and held to them when it is compiled.
    #[test]
    #[cfg(target_pointer_width = "64")]
    fn cigs_blocks_lie_where_cig_natives_constants_say() {
        use crate::value::Module;
        use cig_native::block::counts;
        use std::rc::Rc;

        assert!(crate::value::blocks_agree());
        assert!(counts(&Rc::new(*crate::stdlib::builtin_catalogue()[0])));
        assert!(counts(&Rc::new(Module {
            name: "m",
            items: indexmap::IndexMap::new(),
        })));
        // Nothing of a function's or a chain's block asks for more room in
        // front of it than the two counts take.
        assert!(std::mem::align_of::<crate::value::Function>() <= 16);
        assert!(std::mem::align_of::<crate::value::Chain>() <= 16);
    }

    /// With a library that has the two counts of a counted pointer the other way round,
    /// native code would count a function's holders where nobody looks for them. No
    /// native code is loaded then, whatever else is right.
    #[test]
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    fn a_library_that_counts_elsewhere_gets_no_native_code() {
        use super::{Kind, Source, Unused};
        use crate::vm::COUNTS_ELSEWHERE;
        let load = || {
            let file = tempfile::tempfile().expect("a file");
            let (offset, len, sha256, pieces) = (0, 0, [0; 32], None);
            let image = Kind::Image {
                file,
                offset,
                len,
                sha256,
                pieces,
            };
            Source(image).load(&[0; 32], |_| None)
        };
        // It comes as far as the section, which is none.
        let as_it_is = load();
        assert!(as_it_is.is_err() && !matches!(as_it_is, Err(Unused::Unlike)));
        COUNTS_ELSEWHERE.set(true);
        assert!(!crate::value::blocks_agree());
        let other = load();
        COUNTS_ELSEWHERE.set(false);
        assert!(matches!(other, Err(Unused::Unlike)));
    }

    /// What the tests of a target with a loader use.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    pub(crate) mod cached {
        pub(super) use crate::burn::nativecache::{self, Head};
        pub(super) use crate::native::{Lazy, Loaded, Source, Unused};
        pub(super) use crate::vm::{Unit, Worked};
        pub(super) use cig_native::{Arch, Context, Host, Stop, Tables};
        use std::ffi::OsString;

        const VARS: [&str; 2] = ["CIGSCRIPT_HOME", "CIG_KEYS_DIR"];

        /// A state directory and a keys directory of the test's own,
        /// for as long as it is held.
        pub struct Home {
            _tmp: tempfile::TempDir,
            _lock: std::sync::MutexGuard<'static, ()>,
            old: [Option<OsString>; 2],
        }

        impl Home {
            pub fn new() -> Home {
                let lock = crate::burn::test_env_lock();
                let tmp = tempfile::tempdir().expect("tempdir");
                let old = VARS.map(std::env::var_os);
                std::env::set_var("CIGSCRIPT_HOME", tmp.path().join("home"));
                std::env::set_var("CIG_KEYS_DIR", tmp.path().join("keys"));
                Home {
                    _tmp: tmp,
                    _lock: lock,
                    old,
                }
            }
        }

        impl Drop for Home {
            fn drop(&mut self) {
                for (name, old) in VARS.iter().zip(&self.old) {
                    match old {
                        Some(v) => std::env::set_var(name, v),
                        None => std::env::remove_var(name),
                    }
                }
            }
        }

        /// The fixture's section of stopping bodies for `funcs`,
        /// installed for `module`: its tables.
        pub fn install(module: [u8; 32], funcs: &[u32]) -> Tables {
            let host = Arch::host().expect("a target with a loader");
            let section = cig_native::fixture::stopping_section(host, module, funcs)
                .expect("a loader")
                .to_bytes()
                .expect("a section");
            let tables = Tables::parse(&section).expect("its tables");
            let made_by = cig_native::cache::Versions {
                generator: "a-test".to_string(),
                ..nativecache::this_cig()
            };
            // The compiler the entry names is the one this tin trusts: this
            // test binary, which lies where the record says, as it was.
            let compiler = std::env::current_exe().expect("this test binary");
            let mark = nativecache::Mark::of(&compiler).expect("its mark");
            nativecache::trust(&[0x4D; 32], mark, &compiler).expect("trusts");
            nativecache::install(&module, &section, &tables, &made_by, &[0x4D; 32])
                .expect("installs");
            tables
        }

        /// The fixture's section with a typed entry for each function of
        /// `entries`, each answering its `int` argument plus `add`, and
        /// a stopping body for each function of `bodies`, installed for
        /// `module`: its tables.
        pub fn install_typed(
            module: [u8; 32],
            entries: &[u32],
            add: i64,
            bodies: &[u32],
        ) -> Tables {
            let host = Arch::host().expect("a target with a loader");
            let section = cig_native::fixture::entry_section(host, module, entries, add, bodies)
                .expect("a loader")
                .to_bytes()
                .expect("a section");
            let tables = Tables::parse(&section).expect("its tables");
            let made_by = cig_native::cache::Versions {
                generator: "a-test".to_string(),
                ..nativecache::this_cig()
            };
            // The compiler the entry names is the one this tin trusts: this
            // test binary, which lies where the record says, as it was.
            let compiler = std::env::current_exe().expect("this test binary");
            let mark = nativecache::Mark::of(&compiler).expect("its mark");
            nativecache::trust(&[0x4D; 32], mark, &compiler).expect("trusts");
            nativecache::install(&module, &section, &tables, &made_by, &[0x4D; 32])
                .expect("installs");
            tables
        }

        /// The fixture's `section`, installed for `module`: its tables.
        fn install_section(module: [u8; 32], section: Option<cig_native::Section>) -> Tables {
            let section = section.expect("a loader").to_bytes().expect("a section");
            let tables = Tables::parse(&section).expect("its tables");
            let made_by = cig_native::cache::Versions {
                generator: "a-test".to_string(),
                ..nativecache::this_cig()
            };
            // The compiler the entry names is the one this tin trusts: this
            // test binary, which lies where the record says, as it was.
            let compiler = std::env::current_exe().expect("this test binary");
            let mark = nativecache::Mark::of(&compiler).expect("its mark");
            nativecache::trust(&[0x4D; 32], mark, &compiler).expect("trusts");
            nativecache::install(&module, &section, &tables, &made_by, &[0x4D; 32])
                .expect("installs");
            tables
        }

        /// The fixture's section with a typed entry for each function of
        /// `entries` that leaves as soon as it is called, at `site`, and
        /// a stopping body for each function of `bodies`, installed for
        /// `module`: its tables.
        pub fn install_leaving(
            module: [u8; 32],
            entries: &[u32],
            site: cig_native::Site,
            bodies: &[u32],
        ) -> Tables {
            let host = Arch::host().expect("a target with a loader");
            let section = cig_native::fixture::leaving_section(host, module, entries, site, bodies);
            install_section(module, section)
        }

        /// The fixture's section with a typed entry for each function of
        /// `entries` that takes a step, returns its argument, and leaves
        /// at `site` when the budget is spent, installed for `module`:
        /// its tables.
        pub fn install_counting(
            module: [u8; 32],
            entries: &[u32],
            site: cig_native::Site,
        ) -> Tables {
            let host = Arch::host().expect("a target with a loader");
            let section = cig_native::fixture::counting_section(host, module, entries, site, &[]);
            install_section(module, section)
        }

        /// The fixture's section of bodies that differ, installed for
        /// `module`: a body for each function of `bodies` with the
        /// resume points beside it, which stops at the pc of the resume
        /// point it is entered at. Its tables.
        pub fn install_resuming(module: [u8; 32], bodies: &[(u32, &[u32])]) -> Tables {
            let host = Arch::host().expect("a target with a loader");
            let section = cig_native::fixture::resuming_section(host, module, bodies)
                .expect("a loader")
                .to_bytes()
                .expect("a section");
            let tables = Tables::parse(&section).expect("its tables");
            let made_by = cig_native::cache::Versions {
                generator: "a-test".to_string(),
                ..nativecache::this_cig()
            };
            // The compiler the entry names is the one this tin trusts: this
            // test binary, which lies where the record says, as it was.
            let compiler = std::env::current_exe().expect("this test binary");
            let mark = nativecache::Mark::of(&compiler).expect("its mark");
            nativecache::trust(&[0x4D; 32], mark, &compiler).expect("trusts");
            nativecache::install(&module, &section, &tables, &made_by, &[0x4D; 32])
                .expect("installs");
            tables
        }

        /// How many descriptors this process has open on a memory file
        /// the loader made (`sealed` names its file `cig-native`) or on
        /// a file of the native cache: what loading an entry's code
        /// opens, by what the system says each descriptor is on. Every
        /// test that loads such code holds the tests' lock on the
        /// environment ([`Home`]), so no other thread opens one while a
        /// test counts.
        pub fn code_descriptors() -> usize {
            let cache = format!("/tin/{}/", nativecache::DIR);
            std::fs::read_dir("/proc/self/fd")
                .expect("this process's descriptors")
                .flatten()
                .filter_map(|fd| std::fs::read_link(fd.path()).ok())
                .map(|on| on.to_string_lossy().to_string())
                .filter(|on| on.starts_with("/memfd:cig-native") || on.contains(&cache))
                .count()
        }

        /// The head of the entry installed for `module`, read back
        /// through the cache: the only way there is to a [`Head`].
        pub fn head(module: &[u8; 32]) -> Head {
            let head = nativecache::find(module)
                .and_then(|found| found.head())
                .expect("the entry's head reads");
            assert!(head.bodies() + head.entries() > 0, "what was installed");
            head
        }

        /// The entry installed for `module`, loaded as a run's first
        /// frame loads it: its tables, and no code.
        pub fn lazy(module: &[u8; 32], arity: impl Fn(u32) -> Option<usize>) -> Lazy {
            match Source::cached(head(module)).load(module, arity) {
                Ok(Loaded::Entry(lazy)) => lazy,
                Ok(Loaded::Section(..)) => panic!("an entry loaded as a program's section"),
                Err(e) => panic!("the entry's tables are taken: {e}"),
            }
        }

        /// Overwrite the code of row `index` in the tin's file of the
        /// entry for `module`, in place: the file a head reads its
        /// bodies from, under the name it has. Row `index` is body
        /// `index` of an entry with no typed entry; with one, row 0 is
        /// the entries' unit and body `index` is row `index + 1`.
        pub fn damage(module: &[u8; 32], tables: &Tables, index: usize) {
            use std::os::unix::fs::{FileExt, PermissionsExt};
            let extents = cig_native::cache::extents(tables).expect("its extents");
            let (_, offset, len) = extents[index];
            let code_at =
                cig_native::cache::HEADER_LEN + extents.len() * cig_native::cache::ROW_LEN;
            let path = entry(module);
            let mode = std::fs::metadata(&path).expect("the entry").permissions();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
                .expect("writable");
            let file = std::fs::OpenOptions::new()
                .write(true)
                .open(&path)
                .expect("opens");
            file.write_all_at(
                &vec![0xCC; len as usize],
                code_at as u64 + u64::from(offset),
            )
            .expect("writes");
            drop(file);
            std::fs::set_permissions(&path, mode).expect("as it was");
        }

        /// Where the entry for `module` lies in the tin.
        pub fn entry(module: &[u8; 32]) -> std::path::PathBuf {
            let host = Arch::host().expect("a target with a loader");
            nativecache::path_of(&nativecache::name_of(module, host))
        }

        /// How many mappings of a sealed memory file this process
        /// holds, read and execute: `sealed` names its file
        /// `cig-native`, and `/proc/self/maps` shows a memory file as
        /// `/memfd:<name> (deleted)`.
        pub fn sealed_mappings() -> usize {
            let maps = std::fs::read_to_string("/proc/self/maps").expect("this process's maps");
            maps.lines()
                .filter(|l| l.contains("/memfd:cig-native") && l.contains(" r-xp "))
                .count()
        }

        /// A host that counts how often a body called it, and does
        /// nothing.
        #[derive(Default)]
        pub struct Untouched {
            pub calls: u32,
        }

        impl Host for Untouched {
            type Value = u64;
            fn run(&mut self, _ctx: &mut Context, from: u32, _to: u32) -> Stop {
                self.calls += 1;
                Stop::At(from)
            }
            fn list(&mut self, _ctx: &mut Context, _reg: u32) -> bool {
                self.calls += 1;
                false
            }
            fn again(&mut self, _ctx: &mut Context, pc: u32) -> Stop {
                self.calls += 1;
                Stop::At(pc)
            }
            fn push(&mut self, _ctx: &mut Context, _list: u32, _value: u32, _dst: u32) -> bool {
                self.calls += 1;
                false
            }
            fn copy(&mut self, _ctx: &mut Context, _dst: u32, _src: u32) -> bool {
                self.calls += 1;
                false
            }
            fn clear(&mut self, _ctx: &mut Context, _reg: u32) -> bool {
                self.calls += 1;
                false
            }
            fn fields(&mut self, _ctx: &mut Context, _reg: u32) -> bool {
                self.calls += 1;
                false
            }
            fn quick(&mut self, _ctx: &mut Context, _pc: u32) -> u32 {
                self.calls += 1;
                0
            }
            fn take(&mut self, _ctx: &mut Context, _dst: u32, _value: u64) -> bool {
                self.calls += 1;
                false
            }
            fn look(&mut self, _ctx: &mut Context, _value: &u64) -> cig_native::Item {
                self.calls += 1;
                cig_native::Item::Neither
            }
            fn captured(&mut self, _up: u32) -> *const u64 {
                self.calls += 1;
                std::ptr::null()
            }
            fn step_in(&mut self, _ctx: &mut Context, _pc: u32) -> bool {
                self.calls += 1;
                false
            }
            fn step_out(&mut self, _ctx: &mut Context) {
                self.calls += 1;
            }
            fn quick_in(&mut self, _ctx: &mut Context, _pc: u32) -> u32 {
                self.calls += 1;
                0
            }
            fn which(&mut self, _reg: u32) -> u32 {
                self.calls += 1;
                0
            }
            fn captured_in(&mut self, _reg: u32, _up: u32) -> *const u64 {
                self.calls += 1;
                std::ptr::null()
            }
        }
    }

    /// What the tests of an entry under the VM use.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    pub(crate) mod warmed {
        use crate::burn::{Kernel, Mode};
        use crate::interp::Interp;
        use std::cell::RefCell;
        use std::rc::Rc;

        /// Three functions with a loop each, and a top level that calls
        /// the ones `calls` names: in the verifier's pre-order they are
        /// functions 1, 2 and 3 of the module.
        pub fn script(calls: &[&str]) -> String {
            let mut source = String::new();
            for (name, by) in [("one", 1), ("two", 2), ("three", 3)] {
                source.push_str(&format!(
                    "pull {name}(n) {{\n  roll t = 0\n  for i in 0..n {{\n    t += i * {by}\n  }}\n  snuff t\n}}\n"
                ));
            }
            for name in calls {
                source.push_str(&format!("exhale {name}(10)\n"));
            }
            source
        }

        /// A script's module, lowered as `cig run` lowers it, and the
        /// module's hash. It has the top level and the three functions.
        pub fn lowered(source: &str) -> (Vec<u8>, [u8; 32]) {
            let program = crate::syntax::parse(source).expect("parses");
            assert!(crate::check::check(&program, &[]).ok(), "checks");
            let module = crate::lower::module_bytes(&program, "").expect("lowers");
            let hash = cig_bytecode::module_hash(&module).expect("a module's hash");
            let reader = cig_bytecode::Reader::open(module.clone()).expect("reads");
            assert_eq!(reader.len(), 4, "the top level and three functions");
            (module, hash)
        }

        struct Out(Rc<RefCell<Vec<u8>>>);

        impl std::io::Write for Out {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.borrow_mut().extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        /// A script with `same`, which returns its argument, and `one`,
        /// which has a loop, and then `rest`: functions 1 and 2 of the
        /// module, and any lambda of `rest` after them.
        pub fn typed_script(rest: &str) -> String {
            format!(
                "pull same(x) {{\n  snuff x\n}}\npull one(n) {{\n  roll t = 0\n  for i in 0..n {{\n    t += i\n  }}\n  snuff t\n}}\n{rest}"
            )
        }

        /// [`typed_script`]'s module and its hash.
        pub fn typed_module(rest: &str) -> (Vec<u8>, [u8; 32]) {
            let source = typed_script(rest);
            let program = crate::syntax::parse(&source).expect("parses");
            assert!(crate::check::check(&program, &[]).ok(), "checks");
            let module = crate::lower::module_bytes(&program, "").expect("lowers");
            let hash = cig_bytecode::module_hash(&module).expect("a module's hash");
            (module, hash)
        }

        /// The stack a thread needs before a typed entry is called on
        /// it: room for the deepest recursion the depth limit allows,
        /// and the spare.
        const DEEP: usize = 64 << 20;

        /// `test` on a thread with a stack a typed entry is called on,
        /// which says so. A typed entry is called only where the stack
        /// is known to have room for every call it may nest, and a test
        /// thread's own stack has not.
        pub fn on_a_deep_stack(test: impl FnOnce() + Send + 'static) {
            let done = std::thread::Builder::new()
                .stack_size(DEEP)
                .spawn(move || {
                    crate::vm::stack_starts_here(DEEP);
                    test();
                })
                .expect("a thread")
                .join();
            if let Err(panic) = done {
                std::panic::resume_unwind(panic);
            }
        }

        /// The module of `source`, lowered as `cig run` lowers it, and
        /// its hash.
        pub fn module_of(source: &str) -> (Vec<u8>, [u8; 32]) {
            let program = crate::syntax::parse(source).expect("parses");
            assert!(crate::check::check(&program, &[]).ok(), "checks");
            let module = crate::lower::module_bytes(&program, "").expect("lowers");
            let hash = cig_bytecode::module_hash(&module).expect("a module's hash");
            (module, hash)
        }

        /// A run of `program` under a budget of `steps` (0 for none), on
        /// a thread that has said where its stack is
        /// ([`on_a_deep_stack`]): what it printed, how it ended, and the
        /// steps the interpreter counted.
        pub fn ran(
            program: &Rc<crate::vm::Program>,
            steps: u64,
        ) -> (String, Result<(), crate::diagnostics::Diagnostic>, u64) {
            let out = Rc::new(RefCell::new(Vec::new()));
            let mut interp = Interp::new(Kernel::ephemeral(Mode::Run));
            interp.out = Box::new(Out(Rc::clone(&out)));
            interp.err = Box::new(std::io::sink());
            interp.set_max_steps(steps);
            let ended = crate::vm::run_script(&mut interp, program);
            let counted = interp.steps();
            drop(interp);
            let bytes = out.borrow().clone();
            (String::from_utf8(bytes).expect("text"), ended, counted)
        }

        /// The machine this thread's last run started on as its own.
        pub fn ran_on() -> Option<crate::vm::Ran> {
            crate::vm::OWN_MACHINE.with(std::cell::Cell::get)
        }

        /// `f` with this thread's runs recording from their first
        /// instruction to their end.
        pub fn recording<T>(f: impl FnOnce() -> T) -> T {
            use crate::vm::feedback::{TestPlan, TEST};
            TEST.with(|c| c.set(Some(TestPlan::WHOLE)));
            let out = f();
            TEST.with(|c| c.set(None));
            out
        }

        /// A run of `program` with a recording of `steps` steps asked
        /// for before it, as `cig __feedback` asks, on a thread that has
        /// said where its stack is ([`on_a_deep_stack`]): what the run
        /// printed, and its record as the command prints it.
        pub fn recorded_for(program: &Rc<crate::vm::Program>, steps: u64) -> (String, String) {
            let out = Rc::new(RefCell::new(Vec::new()));
            let mut interp = Interp::new(Kernel::ephemeral(Mode::Run));
            interp.out = Box::new(Out(Rc::clone(&out)));
            interp.err = Box::new(std::io::sink());
            interp.set_max_steps(0);
            crate::vm::feedback::record_from_start(&mut interp, steps);
            if let Err(d) = crate::vm::run_script(&mut interp, program) {
                panic!("the script runs: {}", d.message);
            }
            let mut record = Vec::new();
            let recordings = interp.recordings.as_deref();
            crate::vm::feedback::print(recordings, program, None, &mut record).expect("prints");
            drop(interp);
            let bytes = out.borrow().clone();
            (
                String::from_utf8(bytes).expect("text"),
                String::from_utf8(record).expect("text"),
            )
        }

        /// What a run of `program` prints, on a thread that has said
        /// where its stack is ([`on_a_deep_stack`]).
        pub fn says(program: &Rc<crate::vm::Program>) -> String {
            let out = Rc::new(RefCell::new(Vec::new()));
            let mut interp = Interp::new(Kernel::ephemeral(Mode::Run));
            interp.out = Box::new(Out(Rc::clone(&out)));
            interp.err = Box::new(std::io::sink());
            interp.set_max_steps(0);
            if let Err(d) = crate::vm::run_script(&mut interp, program) {
                panic!("the script runs: {}", d.message);
            }
            drop(interp);
            let bytes = out.borrow().clone();
            String::from_utf8(bytes).expect("text")
        }

        /// The pcs at which the first `count` instructions of function
        /// `func` of `module` start.
        pub fn starts(module: &[u8], func: u32, count: usize) -> Vec<u32> {
            let reader = cig_bytecode::Reader::open(module.to_vec()).expect("reads");
            let function = reader.function(func).expect("the function");
            let (_, code) = cig_bytecode::decode_table(&function.instrs).expect("decodes");
            let starts: Vec<u32> = (0u32..)
                .zip(&code)
                .filter_map(|(pc, instr)| instr.map(|_| pc))
                .take(count)
                .collect();
            assert_eq!(starts.len(), count, "fn{func} has {count} instructions");
            starts
        }

        /// What a run of `program` prints, or the error it ended with,
        /// under a budget of `steps`: a run that went round and round
        /// ends. The thread says where its stack is, as [`printed`]'s
        /// does.
        pub fn printed_within(
            program: &Rc<crate::vm::Program>,
            steps: u64,
        ) -> Result<String, String> {
            crate::vm::stack_starts_here(2 << 20);
            let out = Rc::new(RefCell::new(Vec::new()));
            let mut interp = Interp::new(Kernel::ephemeral(Mode::Run));
            interp.out = Box::new(Out(Rc::clone(&out)));
            interp.err = Box::new(std::io::sink());
            interp.set_max_steps(steps);
            let ran = crate::vm::run_script(&mut interp, program);
            drop(interp);
            let bytes = out.borrow().clone();
            match ran {
                Ok(()) => Ok(String::from_utf8(bytes).expect("text")),
                Err(d) => Err(d.message),
            }
        }

        /// What a run of `program` prints. The thread says where its
        /// stack is, as a run's does: a body is entered only where the
        /// stack is known to have room.
        pub fn printed(program: &Rc<crate::vm::Program>) -> String {
            crate::vm::stack_starts_here(2 << 20);
            let out = Rc::new(RefCell::new(Vec::new()));
            let mut interp = Interp::new(Kernel::ephemeral(Mode::Run));
            interp.out = Box::new(Out(Rc::clone(&out)));
            interp.err = Box::new(std::io::sink());
            interp.set_max_steps(0);
            if let Err(d) = crate::vm::run_script(&mut interp, program) {
                panic!("the script runs: {}", d.message);
            }
            drop(interp);
            let bytes = out.borrow().clone();
            String::from_utf8(bytes).expect("text")
        }
    }

    /// Loading a cached source reads no code and maps nothing: it gives
    /// the entry's tables. A body asked for is one sealed memory file's
    /// mapping, code with that one body, and it returns the fixture's
    /// stop.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn a_cached_source_maps_nothing_until_a_body_is_asked_for() {
        use cached::*;
        let _home = Home::new();
        let module = [7u8; 32];
        let funcs = [1u32, 2, 3];
        let tables = install(module, &funcs);
        let arity = |i: u32| (i <= 3).then_some(0usize);
        let before = sealed_mappings();

        let source = Source::cached(head(&module));
        assert_eq!(source.bodies(), funcs.len());
        assert_eq!(
            source.describe(),
            Ok((tables.arch, 0, funcs.len())),
            "what the head's tables say"
        );
        let lazy = match source.load(&module, arity) {
            Ok(Loaded::Entry(lazy)) => lazy,
            Ok(Loaded::Section(..)) => panic!("an entry loaded as a program's section"),
            Err(e) => panic!("the entry's tables are taken: {e}"),
        };
        assert_eq!(lazy.tables(), &tables, "the tables that were installed");
        assert_eq!(sealed_mappings(), before, "the load maps nothing");

        // One body asked for: one mapping, and code with that body alone.
        let code = lazy
            .load(1, 2)
            .unwrap_or_else(|e| panic!("body 1 loads: {e}"));
        assert_eq!(sealed_mappings(), before + 1, "one body, one mapping");
        assert_eq!((code.bodies(), code.len()), (1, 0), "that body alone");
        let mut host = Untouched::default();
        let mut ctx = Context::new(50, 5);
        assert_eq!(code.enter(0, 0, &mut ctx, &mut host), Some(Stop::At(0)));
        assert_eq!(ctx, Context::new(50, 5), "it took no step");
        assert_eq!(
            code.enter(1, 0, &mut ctx, &mut host),
            None,
            "no second body"
        );
        assert_eq!(host.calls, 0, "a stopping body calls no helper");

        // A second load of the same body is a second sealed copy, and a
        // body the entry does not have is not one.
        let again = lazy
            .load(1, 2)
            .unwrap_or_else(|e| panic!("body 1 loads again: {e}"));
        assert_eq!(sealed_mappings(), before + 2);
        assert!(matches!(lazy.load(3, 4), Err(Unused::Damaged(_))));
        assert_eq!(sealed_mappings(), before + 2);
        drop((code, again));
        assert_eq!(sealed_mappings(), before, "the mappings go with the code");
    }

    /// A body is mapped only from bytes that passed the MAC of its row,
    /// read from the entry's file when the body is asked for. With one
    /// body's bytes overwritten in the tin's file after the head was
    /// taken, that body does not load, nothing is mapped for it, and the
    /// others load. With the file removed instead, no body loads and
    /// nothing is mapped: a head keeps no descriptor on its entry.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn a_body_seals_the_bytes_that_passed_its_mac() {
        use cached::*;
        let _home = Home::new();
        let module = [7u8; 32];
        let tables = install(module, &[1, 2, 3]);
        let arity = |i: u32| (i <= 3).then_some(0usize);
        let before = sealed_mappings();

        let lazy = lazy(&module, arity);
        damage(&module, &tables, 1);
        match lazy.load(1, 2) {
            Err(Unused::Damaged(what)) => {
                assert_eq!(what, "body 1 did not read back with the MAC of its row")
            }
            Err(e) => panic!("an overwritten body: {e}"),
            Ok(_) => panic!("bytes that do not pass their MAC were mapped"),
        }
        assert_eq!(sealed_mappings(), before, "nothing was mapped for it");
        let mut host = Untouched::default();
        for body in [0, 2] {
            let code = lazy
                .load(body, body as u32 + 1)
                .unwrap_or_else(|e| panic!("body {body} loads beside a damaged one: {e}"));
            let mut ctx = Context::new(50, 5);
            assert_eq!(
                code.enter(0, 0, &mut ctx, &mut host),
                Some(Stop::At(0)),
                "body {body}"
            );
        }
        assert_eq!(host.calls, 0);
        assert_eq!(sealed_mappings(), before, "the mappings go with the code");

        // The file removed after the head was taken: there is nothing
        // to read a body from, and no body loads.
        let other = [9u8; 32];
        install(other, &[1, 2, 3]);
        let gone = cached::lazy(&other, arity);
        std::fs::remove_file(entry(&other)).expect("remove the entry");
        for body in 0..3usize {
            match gone.load(body, body as u32 + 1) {
                Err(Unused::Damaged(what)) => assert_eq!(
                    what,
                    format!("body {body} did not read back with the MAC of its row")
                ),
                Err(e) => panic!("body {body} with the file gone: {e}"),
                Ok(_) => panic!("body {body} loaded with the file gone"),
            }
        }
        assert_eq!(sealed_mappings(), before, "nothing was mapped");
        // Installed again, the same bytes under the same name: the head
        // that was taken before serves them.
        install(other, &[1, 2, 3]);
        let loaded: Vec<_> = (0..3usize)
            .map(|body| {
                gone.load(body, body as u32 + 1)
                    .unwrap_or_else(|e| panic!("body {body} loads again: {e}"))
            })
            .collect();
        assert_eq!(sealed_mappings(), before + 3, "a mapping a body");
        drop(loaded);
        assert_eq!(sealed_mappings(), before);
    }

    /// An entry's tables are held to the module the process runs before
    /// anything is made of them: for another module than the one they
    /// name, or a module without a function a body is for, the entry is
    /// not used and nothing is mapped.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn an_entry_for_another_module_or_a_missing_function_is_not_used() {
        use cached::*;
        let _home = Home::new();
        let module = [7u8; 32];
        install(module, &[0, 2, 5]);
        let arity = |i: u32| (i <= 5).then_some(0usize);
        let before = sealed_mappings();

        // Another module than the one the tables name: not used.
        match Source::cached(head(&module)).load(&[8u8; 32], arity) {
            Err(Unused::Damaged(what)) => {
                assert_eq!(what, "it was compiled from another bytecode module")
            }
            Err(e) => panic!("another module: {e}"),
            Ok(_) => panic!("another module's entry was taken"),
        }
        // A module that has no function 5: the same.
        match Source::cached(head(&module)).load(&module, |i| (i < 5).then_some(0usize)) {
            Err(Unused::Damaged(what)) => assert_eq!(
                what,
                "body 2 is for function 5, which the module does not have"
            ),
            Err(e) => panic!("a module without the function: {e}"),
            Ok(_) => panic!("a body for no function was taken"),
        }
        // The module itself: taken.
        assert!(matches!(
            Source::cached(head(&module)).load(&module, arity),
            Ok(Loaded::Entry(_))
        ));
        assert_eq!(sealed_mappings(), before, "nothing was mapped");
    }

    /// Under the VM, an entry's offer and the run's first frame map
    /// nothing. A body is mapped when a frame of its function is first
    /// on top: a run that calls one of three functions with bodies
    /// holds one mapping, for as long as the program lives. (A program
    /// that has run is kept by the closures the run made of its
    /// functions, so nothing here says when its mapping goes.)
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn a_body_is_loaded_at_its_functions_first_frame_and_not_before() {
        use cached::*;
        use warmed::*;
        let _home = Home::new();
        let (module, hash) = lowered(&script(&["two"]));
        install(hash, &[1, 2, 3]);
        let plain = printed(&crate::vm::open(module.clone()).expect("opens"));
        assert_eq!(plain, "90\n");

        let program = crate::vm::open(module).expect("opens");
        let before = sealed_mappings();
        program.offer_native(Source::cached(head(&hash)));
        assert_eq!(sealed_mappings(), before, "the offer maps nothing");
        assert_eq!(program.native_worked(), None, "and takes nothing yet");

        // The run enters `two` alone: its body is the one that is loaded.
        assert_eq!(printed(&program), plain);
        assert_eq!(sealed_mappings(), before + 1, "one function entered");
        assert_eq!(
            program.native_worked(),
            Some(Worked {
                entered: 1,
                steps: 0,
                refused: 0,
                bodies: 3,
                ..Worked::default()
            })
        );
        // A second run of the program finds the body it holds.
        assert_eq!(printed(&program), plain);
        assert_eq!(sealed_mappings(), before + 1);

        // A run that enters none of them reads no body.
        let (module, hash) = lowered(&script(&[]));
        install(hash, &[1, 2, 3]);
        let program = crate::vm::open(module).expect("opens");
        let before = sealed_mappings();
        program.offer_native(Source::cached(head(&hash)));
        assert_eq!(printed(&program), "");
        assert_eq!(sealed_mappings(), before, "no function entered");
        assert_eq!(
            program.native_worked(),
            Some(Worked {
                bodies: 3,
                ..Worked::default()
            }),
            "three bodies in the tables, none held"
        );
    }

    /// A body that does not pass its MAC leaves its own function on the
    /// bytecode for the run, with nothing said: the run prints what a
    /// run with no entry prints, and the other functions' bodies are
    /// loaded and held.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn a_damaged_body_leaves_its_function_on_the_bytecode_and_the_others_native() {
        use cached::*;
        use warmed::*;
        let _home = Home::new();
        let (module, hash) = lowered(&script(&["one", "two", "three"]));
        let tables = install(hash, &[1, 2, 3]);
        let plain = printed(&crate::vm::open(module.clone()).expect("opens"));
        assert_eq!(plain, "45\n90\n135\n");

        let program = crate::vm::open(module).expect("opens");
        let before = sealed_mappings();
        program.offer_native(Source::cached(head(&hash)));
        // The second function's body, overwritten after the offer.
        damage(&hash, &tables, 1);
        assert_eq!(printed(&program), plain, "what a run with no entry prints");
        assert_eq!(sealed_mappings(), before + 2, "the other two are mapped");
        assert_eq!(
            program.native_worked(),
            Some(Worked {
                entered: 2,
                steps: 0,
                refused: 1,
                bodies: 3,
                ..Worked::default()
            })
        );
        // The function stays on its bytecode: a second run asks its
        // cell, finds none, and reads nothing again.
        assert_eq!(printed(&program), plain);
        assert_eq!(sealed_mappings(), before + 2);
        assert_eq!(program.native_worked().map(|w| w.refused), Some(1));
    }

    /// A program's code comes from its file for as long as it runs, and is held to what its
    /// pieces hashed to when it started. Here somebody writes to that file where it lies, over the
    /// code of a function that hasn't been called yet. That one runs its bytecode, for good. The
    /// one before it had its machine code by then, and the one behind it gets its own.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn code_that_is_written_over_behind_the_start_is_not_run_and_the_rest_is() {
        use super::{Kind, Source, Stored};
        use crate::pieces::{Pieces, PIECE};
        use sha2::{Digest, Sha256};
        use std::os::unix::fs::FileExt;
        use warmed::*;
        // Where each body begins: in a piece of its own, and in a page of its own on any system.
        let (apart, at) = (4 * PIECE as usize, 65_536_usize);
        let dir = tempfile::tempdir().expect("a folder");
        let go = dir.path().join("go");
        let rest = format!(
            "if fs.exists(\"{}\") {{\n  exhale two(10)\n  exhale three(10)\n}}\n",
            go.display()
        );
        let (module, hash) = module_of(&(script(&["one"]) + &rest));
        let arch = cig_native::Arch::host().expect("a loader here");
        let section = cig_native::fixture::stopping_section(arch, hash, &[1, 2, 3]);
        let mut section = section.expect("a loader here");
        let stops = section.code[..section.bodies[1].offset as usize].to_vec();
        section.code.clear();
        for (n, body) in section.bodies.iter_mut().enumerate() {
            section.code.resize(n * apart, 0);
            section.code.extend_from_slice(&stops);
            body.offset = (n * apart) as u32;
        }
        let native = section.to_bytes().expect("a section");
        let pieces = Pieces::of(&native).expect("it has code").to_bytes();
        // The file, as a program's is: the section where it can be mapped, and what it's checked
        // by behind it.
        let kept = tempfile::NamedTempFile::new().expect("a file");
        let file = kept.as_file();
        file.write_all_at(&native, at as u64).expect("written");
        let behind = (at + native.len()) as u64;
        file.write_all_at(&pieces, behind).expect("written");
        let source = Source(Kind::Image {
            file: std::fs::File::open(kept.path()).expect("opens"),
            offset: at as u64,
            len: native.len() as u64,
            sha256: Sha256::digest(&native).into(),
            pieces: Some(Stored {
                offset: behind,
                len: pieces.len() as u64,
                sha256: Sha256::digest(&pieces).into(),
            }),
        });
        let program = crate::vm::open(module).expect("opens");
        program.offer_native(source);
        // `one` runs, and the other two have no code yet.
        assert_eq!(printed(&program), "45\n");
        let worked = || {
            let worked = program.native_worked().expect("it has machine code");
            (worked.entered, worked.refused, worked.bodies)
        };
        assert_eq!(worked(), (1, 0, 3));
        file.write_all_at(&[0; 16], (at + apart) as u64)
            .expect("written over");
        std::fs::write(&go, "").expect("the rest is called now");
        assert_eq!(printed(&program), "45\n90\n135\n");
        assert_eq!(worked(), (2, 1, 3));
        let said = program.native_unloaded().expect("why").to_string();
        assert!(said.contains("not as it was made"), "{said}");
        // Another run of it asks nobody again.
        assert_eq!(printed(&program), "45\n90\n135\n");
        assert_eq!(worked(), (2, 1, 3));
    }

    /// A validating load takes an entry whole or not at all: it loads
    /// every body before anything runs, a mapping each, and one body
    /// that does not pass refuses the entry, naming its function.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn validating_loads_every_body_or_none() {
        use cached::*;
        use warmed::*;
        let _home = Home::new();
        let (module, hash) = lowered(&script(&["two"]));
        let tables = install(hash, &[1, 2, 3]);
        let before = sealed_mappings();

        let program = crate::vm::open(module.clone()).expect("opens");
        program.offer_native(Source::cached(head(&hash)));
        assert_eq!(program.load_native(), Ok(()));
        assert_eq!(sealed_mappings(), before + 3, "a mapping a body");
        assert_eq!(
            program.native_worked(),
            Some(Worked {
                entered: 3,
                steps: 0,
                refused: 0,
                bodies: 3,
                ..Worked::default()
            })
        );
        // A program that has not run lets its mappings go with it.
        drop(program);
        assert_eq!(sealed_mappings(), before, "the mappings go with it");
        // A run after a validating load finds every body loaded.
        let program = crate::vm::open(module.clone()).expect("opens");
        program.offer_native(Source::cached(head(&hash)));
        assert_eq!(program.load_native(), Ok(()));
        assert_eq!(printed(&program), "90\n");
        assert_eq!(sealed_mappings(), before + 3, "the run loads nothing more");

        // The last body damaged: the first two load, the third does not,
        // and the program holds none of them.
        let program = crate::vm::open(module).expect("opens");
        let before = sealed_mappings();
        program.offer_native(Source::cached(head(&hash)));
        damage(&hash, &tables, 2);
        match program.load_native() {
            Err(Unused::Damaged(what)) => assert_eq!(
                what,
                "the body of fn3 did not load: body 2 did not read back with the MAC of its row"
            ),
            other => panic!("a damaged body under a validating load: {other:?}"),
        }
        assert_eq!(program.native_worked(), None, "the entry is not used");
        assert_eq!(sealed_mappings(), before, "and nothing of it stays mapped");
        assert_eq!(printed(&program), "90\n", "the run is the bytecode's");
        assert_eq!(sealed_mappings(), before);
    }

    /// The entries' unit is one sealed memory file's mapping: code with
    /// every typed entry of the tables, at its index there, and no body.
    /// It is mapped only from bytes that passed the MAC of the unit's
    /// row: with those bytes overwritten in the tin's file it does not
    /// load and nothing is mapped, and the bodies beside it load. An
    /// entry with no typed entry has no unit.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn the_unit_seals_the_bytes_that_passed_its_mac() {
        use cached::*;
        let _home = Home::new();
        let module = [7u8; 32];
        let tables = install_typed(module, &[1, 2], 1, &[3]);
        let arity = |i: u32| (i <= 3).then_some(1usize);
        let before = sealed_mappings();

        let source = Source::cached(head(&module));
        assert_eq!((source.typed(), source.bodies()), (2, 1));
        assert!(source.is_cached());
        let lazy = match source.load(&module, arity) {
            Ok(Loaded::Entry(lazy)) => lazy,
            Ok(Loaded::Section(..)) => panic!("an entry loaded as a program's section"),
            Err(e) => panic!("the entry's tables are taken: {e}"),
        };
        assert_eq!(sealed_mappings(), before, "the load maps nothing");

        let unit = lazy
            .unit()
            .unwrap_or_else(|e| panic!("the unit loads: {e}"));
        assert_eq!(sealed_mappings(), before + 1, "one unit, one mapping");
        assert_eq!((unit.len(), unit.bodies()), (2, 0), "the entries alone");
        for entry in 0..2 {
            let mut ctx = Context::new(50, 5);
            assert_eq!(unit.call(entry, &mut ctx, &[41]), Some((0, 42)), "{entry}");
            assert_eq!(ctx, Context::new(50, 5), "it took no step");
        }
        let mut ctx = Context::new(50, 5);
        assert_eq!(unit.call(2, &mut ctx, &[41]), None, "no third entry");
        // The body beside it loads from the row after the unit's.
        let body = lazy
            .load(0, 3)
            .unwrap_or_else(|e| panic!("the body loads: {e}"));
        assert_eq!((body.len(), body.bodies()), (0, 1), "that body alone");
        drop((unit, body));
        assert_eq!(sealed_mappings(), before, "the mappings go with the code");

        // The unit's bytes overwritten after the head was taken.
        damage(&module, &tables, 0);
        match lazy.unit() {
            Err(Unused::Damaged(what)) => assert_eq!(
                what,
                "the entries' unit did not read back with the MAC of its row"
            ),
            Err(e) => panic!("an overwritten unit: {e}"),
            Ok(_) => panic!("bytes that do not pass their MAC were mapped"),
        }
        assert_eq!(sealed_mappings(), before, "nothing was mapped for it");
        assert!(lazy.load(0, 3).is_ok(), "the body beside a damaged unit");

        // An entry with bodies alone has no unit.
        let other = [9u8; 32];
        install(other, &[1, 2, 3]);
        let bodies_alone = cached::lazy(&other, arity);
        match bodies_alone.unit() {
            Err(Unused::Damaged(what)) => {
                assert_eq!(what, "the entry holds no typed entry, and so no unit")
            }
            Err(e) => panic!("no unit: {e}"),
            Ok(_) => panic!("a unit was made of an entry that has none"),
        }
        assert_eq!(sealed_mappings(), before);
    }

    /// Under the VM, the entries' unit is mapped at the first call that
    /// could use a typed entry, and not before: not at the offer, and
    /// not by a run that never calls the function. A run that calls it
    /// once with an `int` holds one mapping, and its answer is the
    /// entry's (the fixture's entry adds one, the function does not).
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn the_unit_is_mapped_at_the_first_call_that_could_use_an_entry() {
        use cached::*;
        use warmed::*;
        on_a_deep_stack(|| {
            let _home = Home::new();
            // A run that never calls `same`.
            let (module, hash) = typed_module("exhale 7\n");
            install_typed(hash, &[1], 1, &[]);
            let program = crate::vm::open(module).expect("opens");
            let before = sealed_mappings();
            program.offer_native(Source::cached(head(&hash)));
            assert_eq!(sealed_mappings(), before, "the offer maps nothing");
            assert_eq!(says(&program), "7\n");
            assert_eq!(sealed_mappings(), before, "no call, no unit");
            assert_eq!(program.native_worked(), None, "nothing was asked for");

            // A run that calls it once.
            let (module, hash) = typed_module("exhale same(41)\n");
            install_typed(hash, &[1], 1, &[]);
            let plain = says(&crate::vm::open(module.clone()).expect("opens"));
            assert_eq!(plain, "41\n", "the bytecode's answer");
            let program = crate::vm::open(module).expect("opens");
            let before = sealed_mappings();
            program.offer_native(Source::cached(head(&hash)));
            assert_eq!(sealed_mappings(), before, "the offer maps nothing");
            assert_eq!(program.entry_in_its_row(1), None, "machine code calls none");
            assert_eq!(says(&program), "42\n", "the entry's answer");
            assert_eq!(sealed_mappings(), before + 1, "the unit, at that call");
            // Machine code calls it from then on, at the address in the
            // function's row and by the convention that says.
            let (at, takes) = program.entry_in_its_row(1).expect("its row says where");
            let int = cig_native::Ty::Int;
            assert_eq!(takes, cig_native::frames::signature(&[int], int));
            type EntryFn = unsafe extern "C" fn(*mut Context, *const u64, *mut u64) -> u32;
            // SAFETY: an entry of the unit, which the program holds, as the
            // loader calls one: with a context, a slot for each argument and
            // one for the result.
            let (status, out) = unsafe {
                let entry = std::mem::transmute::<*const u8, EntryFn>(at);
                let (mut ctx, mut out) = (Context::new(10, 10), 0);
                (entry(&mut ctx, [6].as_ptr(), &mut out), out)
            };
            assert_eq!((status, out), (0, 7));
            let loaded = Worked {
                entries: 1,
                unit: Unit::Loaded,
                ..Worked::default()
            };
            assert_eq!(program.native_worked(), Some(loaded));
            // A second run finds the unit it holds.
            assert_eq!(says(&program), "42\n");
            assert_eq!(sealed_mappings(), before + 1);
        });
    }

    /// A call of a function with a typed entry whose arguments are of
    /// no row of it loads nothing: the bytecode answers, no unit is
    /// read, and the unit was not asked for.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn a_call_with_other_types_loads_nothing() {
        use cached::*;
        use warmed::*;
        on_a_deep_stack(|| {
            let _home = Home::new();
            let (module, hash) = typed_module("exhale same(\"a\")\nexhale same(2.5)\n");
            install_typed(hash, &[1], 1, &[]);
            let program = crate::vm::open(module).expect("opens");
            let before = sealed_mappings();
            program.offer_native(Source::cached(head(&hash)));
            assert_eq!(says(&program), "a\n2.5\n", "the bytecode's answers");
            assert_eq!(sealed_mappings(), before, "no row matched, no unit");
            assert_eq!(program.entry_in_its_row(1), None);
            let not_asked = Worked {
                entries: 1,
                unit: Unit::NotAsked,
                ..Worked::default()
            };
            assert_eq!(program.native_worked(), Some(not_asked));
        });
    }

    /// A unit that does not pass its MAC leaves every function with a
    /// typed entry on its bytecode for the run, with nothing said, and
    /// touches no body: the run prints what a run with no entry prints,
    /// the unit is read once and not again, and the body of the other
    /// function is loaded and held.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn a_damaged_unit_leaves_its_functions_on_the_bytecode_and_the_bodies_native() {
        use cached::*;
        use warmed::*;
        on_a_deep_stack(|| {
            let _home = Home::new();
            let calls = "exhale same(41)\nexhale one(10)\nexhale same(7)\n";
            let (module, hash) = typed_module(calls);
            let tables = install_typed(hash, &[1], 1, &[2]);
            let plain = says(&crate::vm::open(module.clone()).expect("opens"));
            assert_eq!(plain, "41\n45\n7\n");

            let program = crate::vm::open(module).expect("opens");
            let before = sealed_mappings();
            program.offer_native(Source::cached(head(&hash)));
            // The unit's bytes, overwritten after the offer.
            damage(&hash, &tables, 0);
            assert_eq!(says(&program), plain, "what a run with no entry prints");
            assert_eq!(sealed_mappings(), before + 1, "the body, and no unit");
            let refused = Worked {
                entered: 1,
                steps: 0,
                refused: 0,
                bodies: 1,
                closed: 0,
                given_up: 0,
                carried: 0,
                entries: 1,
                unit: Unit::Refused,
                builds: 0,
                offs: 0,
            };
            assert_eq!(program.native_worked(), Some(refused));
            // A second run asks the cell, finds no unit, and reads nothing.
            assert_eq!(says(&program), plain);
            assert_eq!(sealed_mappings(), before + 1);
            assert_eq!(program.native_worked(), Some(refused));
        });
    }

    /// A validating load loads the entries' unit with every body, a
    /// mapping each, before anything runs; a unit that does not pass
    /// refuses the entry whole, with the loader's reason.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn validating_loads_the_unit_too() {
        use cached::*;
        use warmed::*;
        on_a_deep_stack(|| {
            let _home = Home::new();
            let (module, hash) = typed_module("exhale same(41)\nexhale one(10)\n");
            let tables = install_typed(hash, &[1], 1, &[2]);
            let before = sealed_mappings();

            let program = crate::vm::open(module.clone()).expect("opens");
            program.offer_native(Source::cached(head(&hash)));
            assert_eq!(program.load_native(), Ok(()));
            assert_eq!(sealed_mappings(), before + 2, "the unit and the body");
            let all = Worked {
                entered: 1,
                steps: 0,
                refused: 0,
                bodies: 1,
                closed: 0,
                given_up: 0,
                carried: 0,
                entries: 1,
                unit: Unit::Loaded,
                builds: 0,
                offs: 0,
            };
            assert_eq!(program.native_worked(), Some(all));
            // The run after it loads nothing more, and calls the entry.
            assert_eq!(says(&program), "42\n45\n");
            assert_eq!(sealed_mappings(), before + 2);
            assert_eq!(program.native_worked(), Some(all));

            // The unit damaged: the entry is not used, and nothing of it
            // stays mapped.
            let program = crate::vm::open(module).expect("opens");
            let before = sealed_mappings();
            program.offer_native(Source::cached(head(&hash)));
            damage(&hash, &tables, 0);
            match program.load_native() {
                Err(Unused::Damaged(what)) => assert_eq!(
                    what,
                    "the entries' unit did not load: the entries' unit did not read back with the MAC of its row"
                ),
                other => panic!("a damaged unit under a validating load: {other:?}"),
            }
            assert_eq!(program.native_worked(), None, "the entry is not used");
            assert_eq!(sealed_mappings(), before, "nothing of it stays mapped");
            assert_eq!(says(&program), "41\n45\n", "the run is the bytecode's");
            assert_eq!(sealed_mappings(), before);
        });
    }

    /// What an entry holds says which machine its script's run is on. An
    /// entry with typed entries and no body: the machine without bodies
    /// that calls a typed entry. There the typed function's answer is
    /// the entry's, with the unit mapped for it; a run that calls no
    /// typed function maps none; and a function a builtin calls back is
    /// on no machine of the run's own, with the bytecode's answer. An
    /// entry with a body, beside typed entries or alone: the machine
    /// with bodies of an entry, and the body is entered. No entry: the
    /// plain machine.
    ///
    /// A run that records is on the machine its entry asks for, and
    /// that machine lends its frames to the recording loop, which is a
    /// compiled program's machine with bodies' and finds no typed row:
    /// while the recording is open the bytecode answers and no unit is
    /// mapped. A validating load maps the unit before the run and
    /// changes no machine.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn an_entry_with_no_body_runs_on_the_machine_without_bodies() {
        use crate::vm::Ran;
        use cached::*;
        use warmed::*;
        on_a_deep_stack(|| {
            let _home = Home::new();
            // Typed entries and no body, and a call of the typed function.
            let calls = "exhale same(41)\nexhale one(10)\nexhale [41].map(pack(x) => same(x))\n";
            let (module, hash) = typed_module(calls);
            install_typed(hash, &[1], 1, &[]);
            let program = crate::vm::open(module.clone()).expect("opens");
            let before = sealed_mappings();
            program.offer_native(Source::cached(head(&hash)));
            assert_eq!(says(&program), "42\n45\n[41]\n", "the entry's answer");
            assert_eq!(ran_on(), Some(Ran::LatePlain), "entries and no body");
            assert_eq!(sealed_mappings(), before + 1, "the unit, and no body");
            let loaded = Worked {
                entries: 1,
                unit: Unit::Loaded,
                ..Worked::default()
            };
            assert_eq!(program.native_worked(), Some(loaded));

            // The same entry under a run that records.
            let program = crate::vm::open(module.clone()).expect("opens");
            let before = sealed_mappings();
            program.offer_native(Source::cached(head(&hash)));
            let said = recording(|| says(&program));
            assert_eq!(said, "41\n45\n[41]\n", "the bytecode's answer");
            assert_eq!(ran_on(), Some(Ran::LatePlain), "a run that records");
            assert_eq!(sealed_mappings(), before, "no typed row, no unit");

            // The same script offered no entry.
            let plain = crate::vm::open(module).expect("opens");
            assert_eq!(says(&plain), "41\n45\n[41]\n", "the bytecode's answer");
            assert_eq!(ran_on(), Some(Ran::Plain), "no entry");

            // Typed entries and no body under a validating load: the
            // unit is mapped before the run, on the same machine.
            let (module, hash) = typed_module("exhale same(41)\n");
            install_typed(hash, &[1], 1, &[]);
            let program = crate::vm::open(module).expect("opens");
            let before = sealed_mappings();
            program.offer_native(Source::cached(head(&hash)));
            assert_eq!(program.load_native(), Ok(()));
            assert_eq!(sealed_mappings(), before + 1, "the unit, before the run");
            assert_eq!(says(&program), "42\n", "the entry's answer");
            assert_eq!(ran_on(), Some(Ran::LatePlain), "a validating load");
            assert_eq!(sealed_mappings(), before + 1, "and nothing more");

            // Typed entries and no body, and no call of a typed function.
            let (module, hash) = typed_module("exhale one(10)\n");
            install_typed(hash, &[1], 1, &[]);
            let program = crate::vm::open(module).expect("opens");
            let before = sealed_mappings();
            program.offer_native(Source::cached(head(&hash)));
            assert_eq!(says(&program), "45\n");
            assert_eq!(ran_on(), Some(Ran::LatePlain), "entries and no body");
            assert_eq!(sealed_mappings(), before, "no call, no unit");
            let not_asked = Worked {
                entries: 1,
                unit: Unit::NotAsked,
                ..Worked::default()
            };
            assert_eq!(program.native_worked(), Some(not_asked));

            // Typed entries and a body.
            let (module, hash) = typed_module("exhale same(41)\nexhale one(10)\n");
            install_typed(hash, &[1], 1, &[2]);
            let program = crate::vm::open(module.clone()).expect("opens");
            program.offer_native(Source::cached(head(&hash)));
            let said = recording(|| says(&program));
            assert_eq!(said, "41\n45\n", "the bytecode's answer");
            assert_eq!(ran_on(), Some(Ran::Late), "a run that records");
            let program = crate::vm::open(module).expect("opens");
            let before = sealed_mappings();
            program.offer_native(Source::cached(head(&hash)));
            assert_eq!(says(&program), "42\n45\n");
            assert_eq!(ran_on(), Some(Ran::Late), "entries and a body");
            assert_eq!(sealed_mappings(), before + 2, "the unit and the body");
            let both = Worked {
                entered: 1,
                entries: 1,
                unit: Unit::Loaded,
                bodies: 1,
                ..Worked::default()
            };
            assert_eq!(program.native_worked(), Some(both));

            // Bodies alone.
            let (module, hash) = lowered(&script(&["two"]));
            install(hash, &[1, 2, 3]);
            let program = crate::vm::open(module).expect("opens");
            program.offer_native(Source::cached(head(&hash)));
            assert_eq!(says(&program), "90\n");
            assert_eq!(ran_on(), Some(Ran::Late), "bodies and no typed entry");
            assert_eq!(program.native_worked().map(|w| w.entered), Some(1));
        });
    }

    /// A recording in a run whose entry holds typed entries and no body
    /// is of the bytecode: the run's machine lends its frames to the
    /// recording loop, which finds no typed row. Calls of the typed
    /// function inside the recording give the bytecode's answer and
    /// leave a record of it; calls after it give the entry's.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn a_recording_on_a_script_with_typed_entries_is_of_its_bytecode() {
        use crate::vm::Ran;
        use cached::*;
        use warmed::*;
        on_a_deep_stack(|| {
            let _home = Home::new();
            let calls = "exhale same(41)\n".repeat(12);
            let (module, hash) = typed_module(&calls);
            install_typed(hash, &[1], 1, &[]);
            // No recording: every call is the entry's.
            let program = crate::vm::open(module.clone()).expect("opens");
            program.offer_native(Source::cached(head(&hash)));
            assert_eq!(says(&program), "42\n".repeat(12));
            assert_eq!(ran_on(), Some(Ran::LatePlain));

            let program = crate::vm::open(module).expect("opens");
            let before = sealed_mappings();
            program.offer_native(Source::cached(head(&hash)));
            let (said, record) = recorded_for(&program, 8);
            assert_eq!(ran_on(), Some(Ran::LatePlain), "the entry's machine");
            let lines: Vec<&str> = said.lines().collect();
            assert_eq!(lines.len(), 12, "{said}");
            let inside = lines.iter().take_while(|l| **l == "41").count();
            assert!((1..12).contains(&inside), "{said}");
            assert!(lines[inside..].iter().all(|l| *l == "42"), "{said}");
            assert_eq!(
                sealed_mappings(),
                before + 1,
                "the unit, after the recording"
            );
            // The typed function has a record: its bytecode ran.
            assert!(record.starts_with("feedback: recordings=1 steps=8\nfn0 - started\n"));
            assert!(record.lines().any(|l| l == "fn1 same reached"), "{record}");
        });
    }

    /// The same where the entry holds a body: the run is on the machine
    /// with bodies of an entry, whose driver hands the frames to the
    /// recording loop. A function called while the recording is open
    /// runs its bytecode and its body is not loaded; called after the
    /// recording, its body is loaded and entered.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn a_recording_on_a_script_with_a_body_is_of_its_bytecode() {
        use crate::vm::Ran;
        use cached::*;
        use warmed::*;
        on_a_deep_stack(|| {
            let _home = Home::new();
            // The bodies the program holds: one is held from its
            // function's first frame on a machine that looks for one.
            let held = |program: &std::rc::Rc<crate::vm::Program>| {
                program.native_worked().map_or(0, |worked| worked.entered)
            };
            // `one` is called once, inside the first forty steps.
            let inside = format!(
                "exhale same(41)\nexhale one(10)\n{}",
                "exhale same(41)\n".repeat(25)
            );
            // And once more, after them.
            let both = format!("{inside}exhale one(10)\n");
            for (calls, after) in [(&inside, 0), (&both, 1)] {
                let (module, hash) = typed_module(calls);
                install_typed(hash, &[1], 1, &[2]);
                // No recording: the first call of `one` loads its body.
                let program = crate::vm::open(module.clone()).expect("opens");
                program.offer_native(Source::cached(head(&hash)));
                let bare = says(&program);
                let tail = "45\n".repeat(after);
                assert_eq!(bare, format!("42\n45\n{}{tail}", "42\n".repeat(25)));
                assert_eq!((ran_on(), held(&program)), (Some(Ran::Late), 1));

                let program = crate::vm::open(module).expect("opens");
                let before = sealed_mappings();
                program.offer_native(Source::cached(head(&hash)));
                let (said, record) = recorded_for(&program, 40);
                assert_eq!(ran_on(), Some(Ran::Late), "the entry's machine");
                let lines: Vec<&str> = said.lines().collect();
                assert_eq!(lines.len(), 27 + after, "{said}");
                assert_eq!((lines[0], lines[1]), ("41", "45"), "{said}");
                let recorded = lines[2..27].iter().take_while(|l| **l == "41").count();
                assert!((1..25).contains(&recorded), "{said}");
                assert!(lines[2 + recorded..27].iter().all(|l| *l == "42"), "{said}");
                assert!(lines[27..].iter().all(|l| *l == "45"), "{said}");
                // The body: not loaded by the call inside the recording.
                assert_eq!(held(&program), after, "{said}");
                assert_eq!(
                    sealed_mappings(),
                    before + 1 + after,
                    "the unit, and {after}"
                );
                assert!(record.starts_with("feedback: recordings=1 steps=40\nfn0 - started\n"));
                let one = record.lines().position(|l| l == "fn2 one reached");
                let one = one.unwrap_or_else(|| panic!("no record of one: {record}"));
                let site = record.lines().nth(one + 1).unwrap_or_default();
                assert!(site.starts_with("  "), "a site of one: {record}");
            }
        });
    }

    /// Only the run's own machine takes a typed entry of the cache. A
    /// function a builtin calls back runs on another machine, which
    /// finds no row: `same` called from inside `map` gives the
    /// bytecode's answer, and no unit is asked for or mapped. The same
    /// call made by the run's own machine gives the entry's.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn the_other_machines_never_take_an_entry_of_the_cache() {
        use cached::*;
        use warmed::*;
        on_a_deep_stack(|| {
            let _home = Home::new();
            let (module, hash) = typed_module("exhale [41].map(pack(x) => same(x))\n");
            install_typed(hash, &[1], 1, &[]);
            let program = crate::vm::open(module).expect("opens");
            let before = sealed_mappings();
            program.offer_native(Source::cached(head(&hash)));
            assert_eq!(says(&program), "[41]\n", "the bytecode's answer");
            assert_eq!(sealed_mappings(), before, "no unit");
            let not_asked = Worked {
                entries: 1,
                unit: Unit::NotAsked,
                ..Worked::default()
            };
            assert_eq!(program.native_worked(), Some(not_asked));

            // The same call, and then one by the run's own machine.
            let calls = "exhale [41].map(pack(x) => same(x))\nexhale same(41)\n";
            let (module, hash) = typed_module(calls);
            install_typed(hash, &[1], 1, &[]);
            let program = crate::vm::open(module).expect("opens");
            program.offer_native(Source::cached(head(&hash)));
            assert_eq!(says(&program), "[41]\n42\n");
            assert_eq!(sealed_mappings(), before + 1, "the unit, for the second");
        });
    }

    /// Entry `i` of the rows is entry `i` of the unit's code. A unit
    /// with another count of entries than there are rows is not used:
    /// it is refused as damaged, and stays refused.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn the_units_entries_are_the_rows() {
        use cached::*;
        let _home = Home::new();
        let module = [7u8; 32];
        install_typed(module, &[1, 2], 1, &[]);
        let arity = |i: u32| (i <= 2).then_some(1usize);
        let before = sealed_mappings();

        // As it was installed: two rows, two entries.
        let native = crate::vm::Native::lazy(lazy(&module, arity), 3);
        assert_eq!(native.check_unit(), Ok(()));
        assert_eq!(native.worked().unit, Unit::Loaded);
        drop(native);
        assert_eq!(sealed_mappings(), before);

        // With a row forgotten: one row, and a unit of two entries.
        let mut native = crate::vm::Native::lazy(lazy(&module, arity), 3);
        native.forget_a_typed_row_for_tests();
        assert_eq!(
            native.check_unit(),
            Err(Unused::Damaged(
                "the entries' unit did not load: the entries' unit has 2 entries, and the tables have 1"
                    .to_string()
            ))
        );
        assert_eq!(native.worked().unit, Unit::Refused);
        assert_eq!(sealed_mappings(), before, "its mapping is let go");
        assert!(native.check_unit().is_err(), "asked again");
    }

    /// Each body of an entry is loaded as code of its own, and only for
    /// the function it was made for. With a fixture whose bodies differ
    /// (body `i` has `i + 1` resume points, at pcs of its own), loaded
    /// out of the tables' order: each body's code has exactly its own
    /// resume points and stops at its own pcs, and none past its own.
    /// Asked for by another function than its own, a body is refused as
    /// damaged and nothing is mapped.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn a_body_is_loaded_for_the_function_that_asked_and_no_other() {
        use cached::*;
        let _home = Home::new();
        let module = [7u8; 32];
        let bodies: [(u32, &[u32]); 3] = [(1, &[0]), (2, &[0, 5]), (3, &[0, 9, 14])];
        install_resuming(module, &bodies);
        let arity = |i: u32| (i <= 3).then_some(0usize);
        let before = sealed_mappings();
        let lazy = lazy(&module, arity);

        let mut host = Untouched::default();
        let mut held = Vec::new();
        for index in [2usize, 0, 1] {
            let (func, pcs) = bodies[index];
            let code = lazy
                .load(index, func)
                .unwrap_or_else(|e| panic!("body {index} loads for fn{func}: {e}"));
            assert_eq!((code.bodies(), code.len()), (1, 0), "that body alone");
            for (at, pc) in (0u32..).zip(pcs) {
                let mut ctx = Context::new(50, 5);
                assert_eq!(
                    code.enter(0, at, &mut ctx, &mut host),
                    Some(Stop::At(*pc)),
                    "body {index}, entered at its resume point {at}"
                );
                assert_eq!(ctx, Context::new(50, 5), "it took no step");
            }
            // It has no resume point past its own: a neighbor's index is
            // nothing to enter it at.
            let mut ctx = Context::new(50, 5);
            let past = pcs.len() as u32;
            assert_eq!(code.enter(0, past, &mut ctx, &mut host), None, "{index}");
            held.push(code);
        }
        assert_eq!(host.calls, 0, "a resuming body calls no helper");
        assert_eq!(sealed_mappings(), before + 3);
        drop(held);

        // The function that asks is held to the one the body is for.
        for (index, asked, made_for) in [(0usize, 2u32, 1u32), (1, 1, 2), (2, 2, 3), (1, 3, 2)] {
            match lazy.load(index, asked) {
                Err(Unused::Damaged(what)) => assert_eq!(
                    what,
                    format!(
                        "body {index} is for function {made_for}, and function {asked} asked for it"
                    )
                ),
                Err(e) => panic!("body {index} asked for by fn{asked}: {e}"),
                Ok(_) => panic!("body {index} was loaded for fn{asked}"),
            }
        }
        // The number that names the entries' unit is no function's.
        assert!(matches!(lazy.load(0, u32::MAX), Err(Unused::Damaged(_))));
        assert_eq!(sealed_mappings(), before, "nothing was mapped for them");
    }

    /// Under the VM, each function is entered in its own body's code.
    /// Three functions whose bodies differ (the body of the first has
    /// one resume point, of the second two, of the third three, at
    /// instructions of the function that no other body has a resume
    /// point at) are called out of the tables' order, each body is
    /// entered at every resume point it has, and the run prints what the
    /// bytecode prints. Entered in another body's code, a function finds
    /// no resume point at its index, or is sent on from a pc that is not
    /// its own.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn a_function_is_entered_in_the_code_of_its_own_body() {
        use cached::*;
        use warmed::*;
        let _home = Home::new();
        let (module, hash) = lowered(&script(&["three", "one", "two"]));
        let plain = printed(&crate::vm::open(module.clone()).expect("opens"));
        assert_eq!(plain, "135\n45\n90\n");

        // The first four instructions of `two` and of `three`: each body
        // gets the function's first, and after it ones no other has.
        let two = starts(&module, 2, 4);
        let three = starts(&module, 3, 4);
        let second = [0, two[1]];
        let third = [0, three[2], three[3]];
        assert!(third[1] > second[1], "other pcs at the same index");
        install_resuming(hash, &[(1, &[0]), (2, &second), (3, &third)]);

        let program = crate::vm::open(module).expect("opens");
        let before = sealed_mappings();
        program.offer_native(Source::cached(head(&hash)));
        assert_eq!(
            printed_within(&program, 100_000),
            Ok(plain),
            "each function ran on from where its own body stopped"
        );
        assert_eq!(sealed_mappings(), before + 3, "a mapping a function");
        assert_eq!(
            program.native_worked(),
            Some(Worked {
                entered: 3,
                steps: 0,
                refused: 0,
                bodies: 3,
                ..Worked::default()
            })
        );
    }

    /// Loading an entry's code leaves no descriptor open: not on the
    /// entry's file, which is opened for each read and closed, and not
    /// on the memory file each body and the unit is sealed in, which is
    /// closed when its mapping is made. After the unit and every body
    /// are loaded and held, the process has as many such descriptors as
    /// before, and a mapping for each.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn loading_every_body_and_the_unit_leaves_no_descriptor_open() {
        use cached::*;
        let _home = Home::new();
        let module = [7u8; 32];
        install_typed(module, &[1, 2], 1, &[1, 2, 3]);
        let arity = |i: u32| (i <= 3).then_some(1usize);
        let (descriptors, mappings) = (code_descriptors(), sealed_mappings());

        let lazy = lazy(&module, arity);
        assert_eq!(code_descriptors(), descriptors, "the head holds one");
        let unit = lazy
            .unit()
            .unwrap_or_else(|e| panic!("the unit loads: {e}"));
        assert_eq!(code_descriptors(), descriptors, "the unit's load left one");
        let mut held = vec![unit];
        for (index, func) in [(0usize, 1u32), (1, 2), (2, 3)] {
            let code = lazy
                .load(index, func)
                .unwrap_or_else(|e| panic!("body {index} loads: {e}"));
            held.push(code);
            assert_eq!(
                code_descriptors(),
                descriptors,
                "the load of body {index} left a descriptor open"
            );
        }
        assert_eq!(sealed_mappings(), mappings + 4, "and each is mapped");
        // A load that fails leaves none either.
        assert!(lazy.load(0, 2).is_err());
        std::fs::remove_file(entry(&module)).expect("remove the entry");
        assert!(lazy.load(1, 2).is_err() && lazy.unit().is_err());
        assert_eq!(code_descriptors(), descriptors, "a failed load left one");
        drop(held);
        assert_eq!(sealed_mappings(), mappings);
        assert_eq!(code_descriptors(), descriptors);
    }

    /// What the loader says of a mapping it did not make keeps its kind:
    /// a refusal by the system is a refusal, with the system's reason; a
    /// machine with no loader is that; and everything the loader finds
    /// wrong with what it was given is damage, in the loader's words.
    #[test]
    fn what_the_loader_refuses_keeps_its_kind() {
        use super::{loader, refused, take_unloaded, unloaded, Unused, KEEPS};
        use cig_native::MapError;
        let system = || std::io::Error::other("no descriptor is left");
        assert_eq!(
            refused(MapError::Refused(system())),
            Unused::Refused(system().to_string())
        );
        assert_eq!(refused(MapError::Unsupported), Unused::Unsupported);
        // The first reason of a run is the one that is kept, and taking
        // it leaves none.
        let _ = take_unloaded();
        unloaded(&Unused::Refused("first".to_string()));
        unloaded(&Unused::Damaged("second".to_string()));
        assert_eq!(take_unloaded(), Some(Unused::Refused("first".to_string())));
        assert_eq!(take_unloaded(), None);
        // The loader has a name where there is one: one word and the same
        // in a sentence. Only Linux has another way for a compiled program.
        let named = (loader(false), loader(true));
        assert_eq!(named.0.is_some(), KEEPS);
        match named {
            (Some(kept), Some(compiled)) => {
                assert_eq!(kept.word, cig_native::loader::WAY);
                assert_ne!(kept.word, "none");
                assert!(!kept.word.contains(' ') && kept.said.contains(' '));
                assert_eq!(kept != compiled, cfg!(target_os = "linux"));
                if cfg!(target_os = "linux") {
                    assert_eq!(
                        (kept.word, compiled.word),
                        ("sealed-memory-file", "program-file")
                    );
                }
            }
            (None, None) => assert_eq!(cig_native::loader::WAY, "none"),
            other => panic!("one loader and not the other: {other:?}"),
        }
        let damage = [
            MapError::Empty,
            MapError::NotPageAligned {
                offset: 1,
                page: 4096,
            },
            MapError::PastEnd {
                offset: 0,
                len: 9,
                file_len: 8,
            },
            MapError::Mismatch("the code is for another machine"),
        ];
        for e in damage {
            let said = e.to_string();
            assert_eq!(refused(e), Unused::Damaged(said));
        }
    }

    /// An entry of the cache is held to the module at the load: a typed
    /// entry for a function with another count of parameters than the
    /// entry takes arguments is damage, with the sentence that says so,
    /// and so is one for a function the module does not have. Nothing
    /// is made of such an entry, and nothing is mapped.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn an_entry_of_the_cache_is_held_to_its_functions_parameters_at_the_load() {
        use cached::*;
        let _home = Home::new();
        let module = [7u8; 32];
        // One typed entry, for function 1, taking one argument.
        install_typed(module, &[1], 1, &[]);
        let before = sealed_mappings();
        let load = |arity: &dyn Fn(u32) -> Option<usize>| match Source::cached(head(&module))
            .load(&module, arity)
        {
            Ok(_) => Ok(()),
            Err(e) => Err(e),
        };
        for (parameters, said) in [
            (
                2usize,
                "entry 0 takes 1 arguments, and function 1 has 2 parameters",
            ),
            (
                0,
                "entry 0 takes 1 arguments, and function 1 has 0 parameters",
            ),
        ] {
            assert_eq!(
                load(&|i| (i <= 1).then_some(parameters)),
                Err(Unused::Damaged(said.to_string())),
                "a function of {parameters} parameters"
            );
        }
        // A module with the top level alone has no function 1.
        assert_eq!(
            load(&|i| (i == 0).then_some(0)),
            Err(Unused::Damaged(
                "entry 0 is for function 1, which the module does not have".to_string()
            ))
        );
        // The function it was made for: taken.
        assert_eq!(load(&|i| (i <= 1).then_some(1)), Ok(()));
        // With a second entry, it is the one that does not fit that is
        // named.
        let other = [9u8; 32];
        install_typed(other, &[1, 2], 1, &[]);
        let arity = |i: u32| [0usize, 1, 3].get(i as usize).copied();
        match Source::cached(head(&other)).load(&other, arity) {
            Err(Unused::Damaged(what)) => assert_eq!(
                what,
                "entry 1 takes 1 arguments, and function 2 has 3 parameters"
            ),
            Err(e) => panic!("the second entry: {e}"),
            Ok(_) => panic!("an entry for a function of three parameters was taken"),
        }
        assert_eq!(sealed_mappings(), before, "nothing was mapped");
    }

    /// An entry of the cache with a typed entry for the top level is
    /// damage at the load, whatever the top level's count of parameters
    /// is said to be: the top level is called by nothing.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn an_entry_of_the_cache_for_the_top_level_is_damage_at_the_load() {
        use cached::*;
        let _home = Home::new();
        let before = sealed_mappings();
        for (module, entries) in [([7u8; 32], &[0u32][..]), ([9u8; 32], &[0, 1])] {
            install_typed(module, entries, 1, &[]);
            // Every function, the top level too, said to take the one
            // argument the entries take: only its being the top level
            // is wrong.
            match Source::cached(head(&module)).load(&module, |i| (i <= 1).then_some(1usize)) {
                Err(Unused::Damaged(what)) => assert_eq!(what, "entry 0 is for the top level"),
                Err(e) => panic!("an entry for the top level: {e}"),
                Ok(_) => panic!("an entry for the top level was taken"),
            }
        }
        assert_eq!(sealed_mappings(), before, "nothing was mapped");
    }

    /// A typed entry of the cache that leaves at a site raises what the
    /// tree-walker raises there. `rem` fails on every argument, with a
    /// remainder by zero in its own line; its entry leaves at once, at a
    /// site of that operator at that place. Run from the script's own
    /// machine, the error is the bytecode's own, code, words, line and
    /// column, and the line is the function's and not the call's. And
    /// an entry that leaves at a site of the depth raises the depth's
    /// error at the site's line and column.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn a_typed_entry_that_leaves_raises_the_tree_walkers_error_at_its_site() {
        use cached::*;
        use cig_native::{op, Exit, Site, Ty};
        use warmed::*;
        on_a_deep_stack(|| {
            let _home = Home::new();
            let source =
                "pull rem(x) {\n  snuff x % 0\n}\nexhale \"before\"\nexhale rem(41)\nexhale \"after\"\n";
            let (module, hash) = module_of(source);
            // The run with no entry: the bytecode's error, in line 2.
            let (said, ended, _) = ran(&crate::vm::open(module.clone()).expect("opens"), 0);
            let plain = ended.expect_err("a remainder by zero");
            assert_eq!(said, "before\n");
            let span = plain.span.expect("the error's place");
            assert_eq!((plain.line, span.line), (Some(2), 2), "{}", plain.message);

            // An entry for `rem` that leaves at that operator, there.
            let site = Site {
                start: span.start as u32,
                end: span.end as u32,
                line: span.line,
                col: span.col,
                kind: Exit::Operator,
                op: op::REM,
                left: Ty::Int,
                right: Ty::Int,
                in_loop: false,
            };
            install_leaving(hash, &[1], site, &[]);
            let program = crate::vm::open(module).expect("opens");
            let before = sealed_mappings();
            program.offer_native(Source::cached(head(&hash)));
            let (said, ended, _) = ran(&program, 0);
            let left = ended.expect_err("the entry leaves");
            assert_eq!(said, "before\n");
            assert_eq!(
                (
                    left.code,
                    &left.message,
                    &left.hint,
                    left.line,
                    left.col,
                    left.span
                ),
                (
                    plain.code,
                    &plain.message,
                    &plain.hint,
                    plain.line,
                    plain.col,
                    plain.span
                ),
                "the error the bytecode raises, at the site"
            );
            // The entry is what ran: its unit was loaded for the call.
            assert_eq!(sealed_mappings(), before + 1, "the unit");
            let loaded = Worked {
                entries: 1,
                unit: Unit::Loaded,
                ..Worked::default()
            };
            assert_eq!(program.native_worked(), Some(loaded));

            // The depth: the interpreter's own error for a recursion
            // with no end, and the entry's at a site of the test's own.
            let deep = "pull down(n) {\n  snuff down(n + 1)\n}\nexhale down(0)\n";
            let (_, ended, _) = ran(&crate::vm::open(module_of(deep).0).expect("opens"), 0);
            let depth = ended.expect_err("a recursion with no end");
            let (module, hash) = typed_module("exhale \"before\"\nexhale same(41)\n");
            let site = Site {
                start: 21,
                end: 28,
                line: 9,
                col: 4,
                kind: Exit::Depth,
                op: 0,
                left: Ty::Null,
                right: Ty::Null,
                in_loop: false,
            };
            install_leaving(hash, &[1], site, &[]);
            let program = crate::vm::open(module).expect("opens");
            program.offer_native(Source::cached(head(&hash)));
            let (said, ended, _) = ran(&program, 0);
            let left = ended.expect_err("the entry leaves at the depth");
            assert_eq!(said, "before\n");
            assert_eq!(
                (left.code, &left.message, left.line, left.col),
                (depth.code, &depth.message, Some(9), Some(4)),
                "the depth's error, at the site's line and column"
            );
            assert_eq!(
                left.span.map(|s| (s.start, s.end)),
                Some((21, 28)),
                "and at its span"
            );
            assert_eq!(program.native_worked(), Some(loaded));
        });
    }

    /// The steps a typed entry of the cache counts are the run's, and a
    /// step budget stops it. With an entry that takes one step each
    /// call, a run of three calls counts three steps more than the same
    /// run with an entry that takes none. Under each budget smaller than
    /// what the run needs it ends with the budget's error; under three
    /// of them, one for each call, the step that was one too many is
    /// the entry's own, and the error is at the entry's site.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn a_typed_entry_counts_its_steps_and_a_spent_budget_stops_it_at_its_site() {
        use cached::*;
        use cig_native::{Exit, Site, Ty};
        use warmed::*;
        on_a_deep_stack(|| {
            let _home = Home::new();
            let calls = "exhale same(1)\nexhale same(2)\nexhale same(3)\n";
            let (module, hash) = typed_module(calls);
            let run = |budget: u64| {
                let program = crate::vm::open(module.clone()).expect("opens");
                program.offer_native(Source::cached(head(&hash)));
                let (said, ended, counted) = ran(&program, budget);
                let unit = program.native_worked().map(|worked| worked.unit);
                (said, ended, counted, unit)
            };

            // An entry that answers and takes no step.
            install_typed(hash, &[1], 0, &[]);
            let (said, ended, quiet, unit) = run(0);
            assert!(ended.is_ok() && said == "1\n2\n3\n", "{said}");
            assert_eq!(unit, Some(Unit::Loaded));

            // One that takes a step each call, with a site in `same`'s
            // own line: no instruction of the top level is there.
            let site = Site {
                start: 17,
                end: 24,
                line: 2,
                col: 3,
                kind: Exit::Budget,
                op: 0,
                left: Ty::Null,
                right: Ty::Null,
                in_loop: false,
            };
            install_counting(hash, &[1], site);
            let (said, ended, counted, unit) = run(0);
            assert!(ended.is_ok() && said == "1\n2\n3\n", "{said}");
            assert_eq!(unit, Some(Unit::Loaded));
            assert_eq!(counted, quiet + 3, "a step for each of the three calls");

            // Every budget the run does not fit in.
            let mut at_the_site = Vec::new();
            for budget in 1..counted {
                let (said, ended, _, _) = run(budget);
                let spent = ended.expect_err("a budget the run does not fit in");
                assert_eq!(spent.code, "E515", "budget {budget}: {}", spent.message);
                assert!("1\n2\n3\n".starts_with(&said), "budget {budget}: {said}");
                // No loop is running anywhere in this script: the
                // budget's error has one wording, wherever it is raised.
                assert_eq!(
                    spent.message,
                    format!("the script needs more than {budget} steps"),
                    "budget {budget}"
                );
                if (spent.line, spent.col) == (Some(2), Some(3)) {
                    assert_eq!(spent.span.map(|s| (s.start, s.end)), Some((17, 24)));
                    at_the_site.push((budget, said));
                }
            }
            let printed: Vec<&str> = at_the_site.iter().map(|(_, said)| said.as_str()).collect();
            assert_eq!(
                printed,
                ["", "1\n", "1\n2\n"],
                "the budget is spent in the entry once for each call: {at_the_site:?}"
            );
            // And the run fits in a budget of what it counted.
            let (said, ended, _, _) = run(counted);
            assert!(ended.is_ok() && said == "1\n2\n3\n", "{said}");
        });
    }

    /// A typed entry cannot stop in the middle (decision 0004, section 2):
    /// it is handed the budget's true end and never a sample point, so it
    /// runs through one. Its steps lead to no sample: the point moves on
    /// by them, and each sample falls where a quantum of the caller's own
    /// steps ends. `same` counts one step a call in machine code, between
    /// two steps of the top level, and the run prints, counts and ends as
    /// the run that takes no sample does, under every budget.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn a_typed_entrys_steps_lead_to_no_sample_and_its_callers_own_do() {
        use crate::vm::feedback::{TestSampling, SAMPLING, WARM};
        use cached::*;
        use cig_native::profile::{Bucket, Function, Profile};
        use cig_native::{Exit, Site, Ty};
        use warmed::*;
        on_a_deep_stack(|| {
            let _home = Home::new();
            let calls = "exhale same(1)\n".repeat(30);
            let (module, hash) = typed_module(&calls);
            let site = Site {
                start: 17,
                end: 24,
                line: 2,
                col: 3,
                kind: Exit::Budget,
                op: 0,
                left: Ty::Null,
                right: Ty::Null,
                in_loop: false,
            };
            install_counting(hash, &[1], site);
            let run = |budget: u64, quantum: Option<u32>| {
                let program = crate::vm::open(module.clone()).expect("opens");
                program.offer_native(Source::cached(head(&hash)));
                // The top level is settled by runs longer than these, so no
                // sample asks for a recording, under which the entry's
                // function would run its bytecode.
                let plan = quantum.map(|q| {
                    let mut kept = Profile::new(hash, q, 2, WARM);
                    let mut top = Function::new(0, Bucket::Samples(20));
                    top.settled = true;
                    kept.functions.push(top);
                    let mut plan = TestSampling::every(u64::from(q), 2);
                    plan.kept = Some(kept);
                    plan
                });
                SAMPLING.with(|s| *s.borrow_mut() = plan);
                let (said, ended, counted) = ran(&program, budget);
                let plan = SAMPLING.with(|s| s.borrow_mut().take());
                let unit = program.native_worked().map(|worked| worked.unit);
                let ended = ended.map_err(|d| (d.code, d.message, d.line, d.col));
                ((said, ended, counted, unit), plan.map(|p| p.at))
            };
            let (bare, _) = run(0, None);
            let total = bare.2;
            assert!(bare.1.is_ok() && bare.3 == Some(Unit::Loaded), "{bare:?}");
            assert_eq!(bare.0, "1\n".repeat(30));
            for quantum in [2, 3, 5, 7] {
                let (got, at) = run(0, Some(quantum));
                assert_eq!(got, bare, "quantum {quantum}");
                let at = at.expect("the plan");
                assert!(at.len() >= 4, "quantum {quantum}: {at:?}");
                // Every sample is the caller's: the entry takes none.
                assert!(
                    at.iter().all(|s| s.1 == Some(0)),
                    "quantum {quantum}: {at:?}"
                );
                // A line is a step of the caller's and one of the entry's
                // after it, so the caller's step number `n` is the run's
                // step `2n - 1`: a sample falls at each `quantum`th.
                let own = u64::from(quantum);
                let want: Vec<u64> = (1..=30 / own).map(|k| 2 * own * k - 1).collect();
                let counts: Vec<u64> = at.iter().map(|(count, _, _)| *count).collect();
                assert_eq!(counts, want, "quantum {quantum}");
                for budget in 1..=total {
                    let (want, _) = run(budget, None);
                    let (got, _) = run(budget, Some(quantum));
                    assert_eq!(got, want, "quantum {quantum}, budget {budget}");
                }
            }
        });
    }

    /// A unit that does not load is not seen by the script, in what it
    /// prints, in the steps the run counts, or in how it ends. `same`
    /// has a typed entry whose unit is damaged after the offer. It is
    /// called 12,000 times in a loop, three times what the depth limit
    /// lets calls nest, and then recursed through 3,000 deep, which a
    /// run with no entry survives; then past the limit, caught and not
    /// caught; and under step budgets that run out in the loop and in
    /// the recursion. Each run is the run with no entry. A call that
    /// finds its unit refused goes back to the bytecode before it is
    /// counted: counted first, every such call would leave the depth
    /// one deeper, and the loop would end at the limit.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn a_unit_that_does_not_load_changes_no_depth_no_step_and_no_error() {
        use cached::*;
        use warmed::*;
        on_a_deep_stack(|| {
            let _home = Home::new();
            let script = |depth: u32| {
                format!(
                    "pull same(x) {{\n  snuff x\n}}\n\
                     pull deep(n) {{\n  if n == 0 {{\n    snuff same(0)\n  }}\n  snuff deep(n - 1) + same(n)\n}}\n\
                     exhale \"before\"\nroll total = 0\n\
                     for i in 0..12000 {{\n  total += same(i)\n}}\nexhale total\n\
                     try {{\n  exhale deep({depth})\n}} ashtray e {{\n  exhale e.message, e.line\n}}\n\
                     exhale same(7)\nexhale deep({depth})\n"
                )
            };
            // What a run leaves for a test to hold: what it printed, how
            // it ended, and the steps it counted.
            let left = |ran: (String, Result<(), crate::diagnostics::Diagnostic>, u64)| {
                let (said, ended, steps) = ran;
                let ended = ended.map_err(|d| (d.code, d.message, d.line, d.col));
                (said, ended, steps)
            };
            let whole = "before\n71994000\n4501500\n7\n4501500\n";
            // The depth, the step budget (0 for none), and what the run
            // with no entry prints.
            let cases = [
                (3000u32, 0u64, whole),
                (
                    5000,
                    0,
                    "before\n71994000\ncall depth exceeded 4000; is there unbounded recursion? 8\n7\n",
                ),
                (3000, 5000, "before\n"),
                (3000, 40_000, "before\n71994000\n"),
                (3000, 50_000, "before\n71994000\n4501500\n7\n"),
            ];
            for (depth, budget, says) in cases {
                let (module, hash) = module_of(&script(depth));
                let plain = left(ran(
                    &crate::vm::open(module.clone()).expect("opens"),
                    budget,
                ));
                assert_eq!(plain.0, says, "depth {depth}, budget {budget}: no entry");
                assert_eq!(
                    plain.1.is_ok(),
                    says == whole,
                    "depth {depth}, budget {budget}: {:?}",
                    plain.1
                );

                let tables = install_typed(hash, &[1], 0, &[]);
                let program = crate::vm::open(module).expect("opens");
                let before = sealed_mappings();
                program.offer_native(Source::cached(head(&hash)));
                // The unit's bytes, overwritten after the offer.
                damage(&hash, &tables, 0);
                let got = left(ran(&program, budget));
                assert_eq!(
                    got, plain,
                    "depth {depth}, budget {budget}: the run with a unit that does not load"
                );
                assert_eq!(sealed_mappings(), before, "no unit was mapped");
                let refused = Worked {
                    entries: 1,
                    unit: Unit::Refused,
                    ..Worked::default()
                };
                assert_eq!(program.native_worked(), Some(refused));
            }
        });
    }
}
