// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! A module's native code, from where it lies to code the VM can call:
//! a stage `c` program's, from the program's file (cig-compile's
//! decision 0006), and a script's, from the tin's native cache.
//!
//! A stage `c` program is a stage `b` program with a `native` section:
//! machine code for some of its functions. This module finds the
//! section ([`Source::of`]) and, when a run first calls one of the
//! script's functions, loads it ([`Source::load`]): reads it, checks it,
//! maps its code from the program's own file and makes the mapping
//! callable. Whatever stops that is an [`Unused`], and the program runs
//! its bytecode: nothing a program does depends on its native code
//! being used.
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
//! This is the one place cig answers for bytes it runs
//! ([`cig_native::Mapped::arm`]): once for a program's section, and
//! once for a body of an entry. The VM, which calls the code, has no
//! `unsafe` of its own.

use crate::burn::nativecache::Head;
use crate::program::{Opened, Stage, NATIVE_SECTION};
use cig_native::{Arch, Code, MapError, Mapped, Tables};
use sha2::{Digest, Sha256};

/// Whether this cig has a loader for the system and machine it was built
/// for: Linux on x86-64 and aarch64. Where it has none, no run looks for
/// native code in the tin and `cig cherry warm` keeps none.
pub(crate) const LOADS: bool = cfg!(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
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
}

impl std::fmt::Display for Unused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Unused::Unsupported => f.write_str("this cig loads native code on Linux only"),
            Unused::Damaged(what) => write!(f, "section `native` is damaged: {what}"),
            Unused::Refused(why) => write!(f, "the system did not map section `native`: {why}"),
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
    },
    /// An entry of the tin's native cache: its head, read and checked,
    /// which holds the open handle its bodies are read through.
    Cached(Head),
}

/// What a source loads to ([`Source::load`]).
pub enum Loaded {
    /// A stage `c` program's section, whole: its code, mapped and
    /// callable, and its tables.
    Section(Code, Tables),
    /// An entry of the cache: its checked tables, and its bodies one at
    /// a time.
    Entry(Lazy),
}

/// An entry of the native cache whose bodies are loaded when they are
/// asked for. It holds the entry's head, so it is made only of an entry
/// whose header, rows and tables passed the header's MAC, and only by
/// [`Source::load`], after those tables were held to the module the
/// process runs.
pub struct Lazy {
    head: Head,
}

impl Lazy {
    /// The entry's tables: every body's function and resume points.
    pub fn tables(&self) -> &Tables {
        self.head.tables()
    }

    /// Body `index` of the tables as code of its own: its bytes read
    /// through the entry's handle and checked against the MAC of its row
    /// ([`Head::body`]), copied into a memory file that is then sealed
    /// against every change, mapped from there and made callable. The
    /// [`Code`] has that one body, at index 0.
    ///
    /// [`Unused::Damaged`] when the body does not pass its MAC or
    /// `arm` refuses it; [`Unused::Refused`] when the system gives no
    /// memory file or no mapping. Nothing is mapped then, and no other
    /// body is touched.
    ///
    /// Never inlined: it runs once a function, and what it costs is
    /// counted under its own name.
    #[inline(never)]
    pub fn load(&self, index: usize) -> Result<Code, Unused> {
        let Some(body) = self.head.body(index) else {
            return Err(Unused::Damaged(format!(
                "body {index} did not read back with the MAC of its row"
            )));
        };
        // The very bytes the cache checked, and no copy of them.
        let code = body.code();
        let file = cig_native::loader::sealed(code).map_err(refused)?;
        let mapped = Mapped::map(&file, 0, code.len()).map_err(refused)?;
        // SAFETY: `arm` asks its caller for two things, and for one body
        // of an entry neither stands on what the image's stands on.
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
        // - Row `index` is tied to the tables' body `index`: the head
        //   was made only when `cache::extents` of the tables equaled
        //   the rows' places. So the function and the resume points
        //   `body.tables()` carries are the ones signed with that row.
        // - The bytes are tied to row `index`: `Head::body` took their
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

fn refused(e: MapError) -> Unused {
    match e {
        MapError::Unsupported => Unused::Unsupported,
        MapError::Refused(e) => Unused::Refused(e.to_string()),
        e => Unused::Damaged(e.to_string()),
    }
}

impl Source {
    /// A stage `c` program's native section. `None` for any other
    /// program; when `CIG_NATIVE=0` says to run the bytecode alone; and
    /// when the program's file cannot be shown to be the image this
    /// process runs: only that file is ever mapped.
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

    /// Load the source for the module this process runs: `module` is
    /// the module's hash and `arity` gives function `i`'s parameter
    /// count (`None` past the module's last function). The source is
    /// taken: an entry's head owns the handle on the entry's file, and
    /// goes into what is loaded.
    ///
    /// Refused as damaged: bytes that do not match the table's sha256, a
    /// body that does not read, code for another machine or compiled
    /// from another module, and an entry for the top level, for a
    /// function the module does not have, or with another argument count
    /// than its function's.
    ///
    /// A program's section is read, checked, mapped from the program's
    /// own file, where it lies, and made callable, whole. An entry of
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
        match self.0 {
            Kind::Image {
                file,
                offset,
                len,
                sha256,
            } => {
                let (body, tables) = read_image(&file, offset, len, &sha256)?;
                fits(&tables, host, module, &arity)?;
                let code = code_of(&body, &tables)?;
                let mapped = Mapped::map(&file, offset, code.len()).map_err(refused)?;
                // SAFETY: `arm` asks its caller for two things.
                //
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
#[cfg(target_os = "linux")]
fn running_image(file: &std::fs::File) -> Option<std::fs::File> {
    use std::os::unix::fs::MetadataExt;
    let image = std::fs::File::open("/proc/self/exe").ok()?;
    let (a, b) = (image.metadata().ok()?, file.metadata().ok()?);
    (a.dev() == b.dev() && a.ino() == b.ino()).then_some(image)
}

/// No target but Linux has a loader: there is nothing to map.
#[cfg(not(target_os = "linux"))]
fn running_image(_file: &std::fs::File) -> Option<std::fs::File> {
    None
}

#[cfg(test)]
mod tests {
    use crate::value::Value;

    /// `cig_native::value`'s constants describe cig's own `Value`: a
    /// null, a true, an int and a float carry their tag and payload
    /// where the constants say they do, so native code and the runtime
    /// read the same bytes for the same values.
    #[test]
    fn cigs_value_agrees_with_cig_natives_constants() {
        assert!(cig_native::value::agrees(
            &Value::Null,
            &Value::Bool(true),
            (&Value::Int(-123_456_789), -123_456_789),
            (&Value::Float(2.5_f64), 2.5_f64),
        ));
    }

    /// What the tests of a target with a loader use.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    mod cached {
        pub(super) use crate::burn::nativecache::{self, Head};
        pub(super) use crate::native::{Lazy, Loaded, Source, Unused};
        pub(super) use crate::vm::Worked;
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
            nativecache::install(&module, &section, &tables, &made_by).expect("installs");
            tables
        }

        /// The head of the entry installed for `module`, read back
        /// through the cache: the only way there is to a [`Head`].
        pub fn head(module: &[u8; 32]) -> Head {
            let head = nativecache::find(module)
                .and_then(|found| found.head())
                .expect("the entry's head reads");
            assert!(head.bodies() > 0, "what was installed");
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

        /// Overwrite the code of body `index` in the tin's file of the
        /// entry for `module`, in place: the file a head's handle is
        /// on, written through another handle.
        pub fn damage(module: &[u8; 32], tables: &Tables, index: usize) {
            use std::os::unix::fs::{FileExt, PermissionsExt};
            let extents = cig_native::cache::extents(tables).expect("its extents");
            let (_, offset, len) = extents[index];
            let code_at =
                cig_native::cache::HEADER_LEN + tables.bodies.len() * cig_native::cache::ROW_LEN;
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
            fn elem(&mut self, _ctx: &mut Context, _dst: u32, _list: u32, _index: u32) -> bool {
                self.calls += 1;
                false
            }
        }
    }

    /// What the tests of an entry under the VM use.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    mod warmed {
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
        let code = lazy.load(1).unwrap_or_else(|e| panic!("body 1 loads: {e}"));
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
            .load(1)
            .unwrap_or_else(|e| panic!("body 1 loads again: {e}"));
        assert_eq!(sealed_mappings(), before + 2);
        assert!(matches!(lazy.load(3), Err(Unused::Damaged(_))));
        assert_eq!(sealed_mappings(), before + 2);
        drop((code, again));
        assert_eq!(sealed_mappings(), before, "the mappings go with the code");
    }

    /// A body is mapped only from bytes that passed the MAC of its row,
    /// read through the handle the head holds. With one body's bytes
    /// overwritten in the tin's file after the head was taken, that
    /// body does not load, nothing is mapped for it, and the others
    /// load. With the file removed instead, every body loads: the
    /// handle keeps the entry.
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
        match lazy.load(1) {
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
                .load(body)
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

        // The file removed after the head was taken: the handle is on
        // the entry, and every body is the one that was installed.
        let other = [9u8; 32];
        install(other, &[1, 2, 3]);
        let kept = cached::lazy(&other, arity);
        std::fs::remove_file(entry(&other)).expect("remove the entry");
        let loaded: Vec<_> = (0..3)
            .map(|body| {
                kept.load(body)
                    .unwrap_or_else(|e| panic!("body {body} loads with the file gone: {e}"))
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
                refused: 0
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
        assert_eq!(program.native_worked(), Some(Worked::default()));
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
                refused: 1
            })
        );
        // The function stays on its bytecode: a second run asks its
        // cell, finds none, and reads nothing again.
        assert_eq!(printed(&program), plain);
        assert_eq!(sealed_mappings(), before + 2);
        assert_eq!(program.native_worked().map(|w| w.refused), Some(1));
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
                refused: 0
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
}
