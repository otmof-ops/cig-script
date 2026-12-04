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
//! there offers what the cache read and checked ([`Source::cached`]).
//! Loading that copies the code into a memory file, seals the file
//! against every change, and maps the sealed copy: the tin's own file
//! is never mapped, because nothing stops it being written after its
//! MACs were checked.
//!
//! This is the one place cig answers for bytes it runs
//! ([`cig_native::Mapped::arm`]). The VM, which calls the code, has no
//! `unsafe` of its own.

use crate::burn::nativecache::Checked;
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
/// file ([`Source::of`]); a script's, under `cig run`, is a section read
/// from the tin's native cache ([`Source::cached`]).
pub struct Source(Kind);

enum Kind {
    /// The `native` section of the image this process runs.
    Image {
        file: std::fs::File,
        offset: u64,
        len: u64,
        sha256: [u8; 32],
    },
    /// A section the tin's native cache read and checked.
    Cached(Checked),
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

    /// A section from the tin's native cache, for the module it was
    /// found for. A [`Checked`] is made only by the cache's own read,
    /// after every byte of the entry passed its MAC: that is what
    /// [`Source::load`] stands on when it maps this code and makes it
    /// callable.
    pub fn cached(checked: Checked) -> Source {
        Source(Kind::Cached(checked))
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
            Kind::Cached(checked) => Ok(of(checked.tables())),
        }
    }

    /// How many bodies the section has. For a program's section it is
    /// what the footer says, from one read of the footer alone: 0 when
    /// it cannot be read or is no footer. Nothing is trusted on that
    /// number; it only says whether the section is worth loading before
    /// a call asks for it. For a section from the cache it is the count
    /// of the tables that were checked.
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
            Kind::Cached(checked) => checked.tables().bodies.len(),
        }
    }

    /// Load the section for the module this process runs: `module` is
    /// the module's hash and `arity` gives function `i`'s parameter
    /// count (`None` past the module's last function).
    ///
    /// Refused as damaged: bytes that do not match the table's sha256, a
    /// body that does not read, code for another machine or compiled
    /// from another module, and an entry for the top level, for a
    /// function the module does not have, or with another argument count
    /// than its function's.
    ///
    /// A program's section is mapped from the program's own file, where
    /// it lies. A section from the cache is never mapped from the tin's
    /// file: its code is copied into a memory file, that file is sealed
    /// against every change, and the sealed copy is what is mapped.
    pub fn load(
        &self,
        module: &[u8; 32],
        arity: impl Fn(u32) -> Option<usize>,
    ) -> Result<(Code, Tables), Unused> {
        let Some(host) = Arch::host() else {
            return Err(Unused::Unsupported);
        };
        match &self.0 {
            Kind::Image {
                file,
                offset,
                len,
                sha256,
            } => {
                let (body, tables) = read_image(file, *offset, *len, sha256)?;
                fits(&tables, host, module, &arity)?;
                let code = code_of(&body, &tables)?;
                let mapped = Mapped::map(file, *offset, code.len()).map_err(refused)?;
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
                Ok((code, tables))
            }
            Kind::Cached(checked) => {
                let tables = checked.tables();
                fits(tables, host, module, &arity)?;
                // The very bytes the cache checked, and no copy of them.
                let code = code_of(checked.section(), tables)?;
                let file = cig_native::loader::sealed(code).map_err(refused)?;
                let mapped = Mapped::map(&file, 0, code.len()).map_err(refused)?;
                // SAFETY: `arm` asks its caller for two things, and for a
                // section from the cache neither stands on what the
                // image's stands on.
                //
                // The file does not change under the mapping. `file` is
                // a memory file `sealed` made a moment ago: it has no
                // name in any file system, and before it was handed back
                // it was sealed against writing, growing and shrinking,
                // and against taking a seal off, and the seals were read
                // back. No write to it and no writable mapping of it can
                // be made any more, by this process or any other. This
                // process gives its descriptor to nobody: it is closed
                // on `exec`, and closed for good when this arm returns.
                //
                // The bytes are code to run. Nothing here can show that:
                // no check tells generated code from any other. What
                // makes it sound to run these bytes is whose they are.
                // `code` is the start of the buffer a `Checked` holds,
                // and a `Checked` is made only by the native cache's
                // read, after every byte of the entry passed a MAC
                // under the native key: a file only this user reads,
                // which only `cig cherry warm`, run by this user, signs
                // with. Whoever can make an entry that passes already
                // runs code as this user. What the checks add is that
                // these are the bytes `warm` installed for this module:
                // the entry's name and header name the module and this
                // machine, the tables are held to the module this
                // process loaded (`fits`, above), and `arm` checks that
                // the mapping holds exactly `code`, after the seals,
                // when nothing can change it any more. `warm` installs
                // only a section whose bodies follow the convention
                // `arm` states, made by the compiler it started.
                let code = unsafe { mapped.arm(code, tables) }.map_err(refused)?;
                Ok((code, tables.clone()))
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
        pub(super) use crate::burn::nativecache::{self, Checked};
        pub(super) use crate::native::{Source, Unused};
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
        /// installed for `module` and read back through the cache: the
        /// only way there is to a [`Checked`].
        pub fn checked(module: [u8; 32], funcs: &[u32]) -> Checked {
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
            let checked = nativecache::find(&module)
                .and_then(|found| found.read())
                .expect("the entry reads");
            assert_eq!(checked.section(), section, "what was installed");
            checked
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

    /// A cached source loads from the bytes the cache checked, held in
    /// memory, and from nowhere else: with the tin's file overwritten
    /// and then gone after the read, the code still loads, lies in a
    /// sealed memory file's mapping, and each body returns the
    /// fixture's stop. For another module than the one the tables name,
    /// or a module without a function a body is for, it is not used and
    /// nothing is mapped.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    #[test]
    fn a_cached_source_seals_the_bytes_that_were_read() {
        use cached::*;
        let _home = Home::new();
        let module = [7u8; 32];
        let funcs = [0u32, 2, 5];
        let checked = checked(module, &funcs);
        let code_len = checked.tables().code_len as usize;
        let section = checked.section().to_vec();

        // The tin's file after the read: other bytes of the same length,
        // then no file at all. Neither reaches a load.
        let entry = entry(&module);
        let len = std::fs::metadata(&entry).expect("the entry").len();
        std::fs::write(&entry, vec![0xCC; len as usize]).expect("overwrite the entry");
        let arity = |i: u32| (i <= 5).then_some(0usize);
        let before = sealed_mappings();

        let overwritten = Source::cached(checked.clone());
        assert_eq!(overwritten.bodies(), funcs.len());
        let (code, tables) = overwritten
            .load(&module, arity)
            .unwrap_or_else(|e| panic!("it loads with the tin's file overwritten: {e}"));
        std::fs::remove_file(&entry).expect("remove the entry");
        let source = Source::cached(checked.clone());
        let (again, _) = source
            .load(&module, arity)
            .unwrap_or_else(|e| panic!("it loads with the tin's file gone: {e}"));
        assert_eq!(
            sealed_mappings(),
            before + 2,
            "each load maps a sealed memory file of its own"
        );
        // A second load of one source is a second sealed copy of the
        // same checked bytes.
        assert!(source.load(&module, arity).is_ok());

        // What was loaded is what was read: the tables the cache
        // checked, and the code they describe.
        assert_eq!(&tables, checked.tables());
        assert_eq!(checked.section(), section);
        assert_eq!(code.bodies(), funcs.len());
        assert!(code_len > 0 && code_len <= section.len());

        // A call into the code returns the fixture's stop, and the body
        // took no step and called no helper.
        let mut host = Untouched::default();
        for loaded in [&code, &again] {
            for body in 0..funcs.len() {
                let mut ctx = Context::new(50, 5);
                assert_eq!(
                    loaded.enter(body, 0, &mut ctx, &mut host),
                    Some(Stop::At(0)),
                    "body {body}"
                );
                assert_eq!(ctx, Context::new(50, 5), "it took no step");
            }
        }
        assert_eq!(host.calls, 0, "a stopping body calls no helper");
        drop((code, again));
        assert_eq!(sealed_mappings(), before, "the mappings go with the code");

        // Another module than the one the tables name: not used, and
        // nothing was mapped for it.
        let other = Source::cached(checked.clone());
        match other.load(&[8u8; 32], arity) {
            Err(Unused::Damaged(what)) => {
                assert_eq!(what, "it was compiled from another bytecode module")
            }
            Err(e) => panic!("another module: {e}"),
            Ok(_) => panic!("another module's code was loaded"),
        }
        // A module that has no function 5: the same.
        match other.load(&module, |i| (i < 5).then_some(0usize)) {
            Err(Unused::Damaged(what)) => assert_eq!(
                what,
                "body 2 is for function 5, which the module does not have"
            ),
            Err(e) => panic!("a module without the function: {e}"),
            Ok(_) => panic!("a body for no function was loaded"),
        }
        assert_eq!(sealed_mappings(), before, "nothing was mapped");
    }
}
