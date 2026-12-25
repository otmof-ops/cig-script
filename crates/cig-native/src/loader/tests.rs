// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! The loader's tests. On Linux x86-64 and aarch64 they run real machine
//! code: three small functions written out instruction by instruction,
//! put in a section, written to a file where a program's `native`
//! section would lie, mapped, armed and called; and they make sealed
//! memory files, try every change of one, and run the fixture's code
//! from one. On every other target they hold `map` and `sealed` to
//! `Unsupported`.

use super::*;
use std::io::Write;

#[cfg(not(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
)))]
#[test]
fn sealed_is_unsupported_where_there_is_no_loader() {
    assert!(matches!(sealed(&[0xC3; 64]), Err(MapError::Unsupported)));
    assert!(matches!(sealed(&[]), Err(MapError::Unsupported)));
}

// ----- the sealed memory file -------------------------------------------
//
// These stand at the module's top, each under the loader's own
// condition, and take what they share from `on_linux`.

/// The four seals, each by its name.
#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
const FOUR: [(libc::c_int, &str); 4] = [
    (libc::F_SEAL_WRITE, "F_SEAL_WRITE"),
    (libc::F_SEAL_GROW, "F_SEAL_GROW"),
    (libc::F_SEAL_SHRINK, "F_SEAL_SHRINK"),
    (libc::F_SEAL_SEAL, "F_SEAL_SEAL"),
];

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
fn a_sealed_file_holds_its_bytes_and_maps() {
    use std::os::unix::fs::FileExt;
    // Code of more than a page: 3,000 bodies of the fixture's.
    let funcs: Vec<u32> = (0..3000).collect();
    let (body, tables) = on_linux::fixture(&funcs);
    let code = &body[..tables.code_len as usize];
    assert!(code.len() > 3 * 4096);
    let file = sealed(code).expect("sealed");

    // Exactly the bytes: as long, and the same.
    assert_eq!(
        file.metadata().expect("its length").len(),
        code.len() as u64
    );
    let mut held = vec![0u8; code.len()];
    file.read_exact_at(&mut held, 0).expect("read back");
    assert_eq!(held, code);
    assert_eq!(file.read_at(&mut [0], code.len() as u64).expect("read"), 0);

    // It is mapped as any file is, from its first byte.
    let mapped = Mapped::map(&file, 0, code.len()).expect("mapped");
    assert_eq!(mapped.len(), code.len());
    // The mapping does not need the descriptor.
    drop(file);
    // SAFETY: the file is a sealed memory file, which nothing can
    // change; the code is the fixture's, a function of the body
    // signature at each body's offset, that reads nothing and returns
    // a stop's bits.
    let armed = unsafe { mapped.arm(code, &tables) }.expect("armed");
    let mut host = on_linux::Recording::unscripted();
    let mut ctx = Context::new(100, 10);
    for body in [0, 1, 1500, 2999] {
        assert_eq!(
            armed.enter(body, 0, &mut ctx, &mut host),
            Some(Stop::At(0)),
            "body {body}"
        );
    }
    assert_eq!(host.calls(), 0);
    assert_eq!(ctx, Context::new(100, 10));
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
fn a_sealed_file_refuses_every_change() {
    use std::fs::OpenOptions;
    use std::os::unix::fs::FileExt;
    use std::os::unix::io::AsRawFd;

    let bytes: Vec<u8> = (0..10_000u32).map(|i| i as u8).collect();
    let len = bytes.len() as u64;
    let file = sealed(&bytes).expect("sealed");
    let fd = file.as_raw_fd();
    let before = on_linux::seals_of(&file);
    // The same file by a second way in: what any process of this user
    // could open while this one holds the descriptor.
    let path = format!("/proc/self/fd/{fd}");

    // Each change that is tried, and what came of it when it was not
    // refused as a seal refuses, with `EPERM`. Every case is tried
    // whatever the one before did, so that a seal left off shows as
    // its own cases and no others.
    let mut wrong: Vec<String> = Vec::new();
    let mut refused = |what: &str, done: std::io::Result<()>| match done {
        Ok(()) => wrong.push(format!("{what}: done")),
        Err(e) if e.raw_os_error() == Some(libc::EPERM) => {}
        Err(e) => wrong.push(format!("{what}: {e}")),
    };
    let os = |answer: libc::c_int| {
        if answer == -1 {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(())
        }
    };

    // `F_SEAL_WRITE`: no byte changes, by any way of changing one.
    refused("a write", file.write_at(&[0x90], 0).map(drop));
    refused(
        "a write of the last byte",
        file.write_at(&[0x90], len - 1).map(drop),
    );
    refused(
        "a write through a handle opened again",
        OpenOptions::new()
            .write(true)
            .open(&path)
            .and_then(|again| again.write_at(&[0x90], 0).map(drop)),
    );
    // SAFETY: a foreign call on a descriptor that is open, with
    // integers: it would free the file's pages, which read as zeros
    // afterwards, and touches no memory of this process.
    let punched = unsafe {
        libc::fallocate(
            fd,
            libc::FALLOC_FL_PUNCH_HOLE | libc::FALLOC_FL_KEEP_SIZE,
            0,
            len as libc::off_t,
        )
    };
    refused("a hole punched", os(punched));
    // SAFETY: a new mapping at an address the system picks, of an open
    // file. Where the system makes one it is unmapped again at once,
    // and nothing reads or writes through it.
    let shared = unsafe {
        libc::mmap(
            core::ptr::null_mut(),
            bytes.len(),
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED,
            fd,
            0,
        )
    };
    let made = if shared == libc::MAP_FAILED {
        Err(std::io::Error::last_os_error())
    } else {
        // SAFETY: the mapping made just above, whole, and nothing
        // points into it.
        unsafe { libc::munmap(shared, bytes.len()) };
        Ok(())
    };
    refused("a shared writable mapping", made);
    // A shared mapping that only reads is allowed (Linux 6.7 and
    // later; before, it is refused too). It cannot be made writable
    // afterwards: that is `EACCES`, the mapping's own answer.
    // SAFETY: as the mapping above.
    let reading = unsafe {
        libc::mmap(
            core::ptr::null_mut(),
            bytes.len(),
            libc::PROT_READ,
            libc::MAP_SHARED,
            fd,
            0,
        )
    };
    if reading != libc::MAP_FAILED {
        // SAFETY: the mapping made just above, whole; where the system
        // does make it writable nothing writes through it.
        let turned =
            os(unsafe { libc::mprotect(reading, bytes.len(), libc::PROT_READ | libc::PROT_WRITE) });
        // SAFETY: the mapping made above, whole, and nothing points
        // into it.
        unsafe { libc::munmap(reading, bytes.len()) };
        match turned {
            Err(e) if e.raw_os_error() == Some(libc::EACCES) => {}
            other => refused("a shared mapping made writable afterwards", other),
        }
    }

    // `F_SEAL_SEAL`: no seal is added, one it has or one it has not.
    // SAFETY: a foreign call on a descriptor that is open, with two
    // integers.
    let added = unsafe { libc::fcntl(fd, libc::F_ADD_SEALS, libc::F_SEAL_FUTURE_WRITE) };
    refused("a seal added", os(added));
    // SAFETY: as above.
    let again = unsafe { libc::fcntl(fd, libc::F_ADD_SEALS, libc::F_SEAL_WRITE) };
    refused("a seal it has added again", os(again));

    // `F_SEAL_GROW`: it gets no longer. (A write past the end is
    // refused by this seal and by `F_SEAL_WRITE`, either alone.)
    refused("a byte longer", file.set_len(len + 1));
    refused("a page longer", file.set_len(len + 4096));
    refused(
        "a write past the end",
        file.write_at(&[0x90], len).map(drop),
    );

    // `F_SEAL_SHRINK`: it gets no shorter.
    refused("a byte shorter", file.set_len(len - 1));
    refused("emptied", file.set_len(0));
    refused(
        "opened again to be emptied",
        OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(&path)
            .map(drop),
    );

    assert!(wrong.is_empty(), "not refused: {wrong:#?}");

    // And it is what it was: as long, the same bytes, the same seals.
    assert_eq!(file.metadata().expect("its length").len(), len);
    let mut held = vec![0u8; bytes.len()];
    file.read_exact_at(&mut held, 0).expect("read back");
    assert_eq!(held, bytes);
    assert_eq!(on_linux::seals_of(&file), before);
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
fn a_sealed_file_has_all_four_seals() {
    for bytes in [&[0xC3u8; 64][..], &[0xC3; 70_000], &[]] {
        let file = sealed(bytes).expect("sealed");
        let held = on_linux::seals_of(&file);
        for (seal, name) in FOUR {
            assert_eq!(held & seal, seal, "{name} of {} bytes", bytes.len());
        }
    }
    // The seals are read back before the file is given out: where one
    // fewer was added, or none, there is no file.
    let fewer = FOUR.map(|(seal, _)| sys::SEALS & !seal);
    for add in fewer.into_iter().chain([0, libc::F_SEAL_WRITE]) {
        match sys::sealed_as(&[0xC3; 64], libc::MFD_NOEXEC_SEAL, add) {
            Err(e @ MapError::Refused(_)) => assert_eq!(
                e.to_string(),
                "the system refused the mapping: the memory file does not hold its seals",
                "{add:#x}"
            ),
            Err(e) => panic!("{add:#x}: {e}"),
            Ok(file) => panic!("given out with the seals {:#x}", on_linux::seals_of(&file)),
        }
    }
    // More than the four is no less.
    let more = sys::SEALS | libc::F_SEAL_FUTURE_WRITE;
    assert!(sys::sealed_as(&[0xC3; 64], libc::MFD_NOEXEC_SEAL, more).is_ok());
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
fn a_sealed_file_has_no_name_and_is_closed_on_exec() {
    use std::os::unix::fs::MetadataExt;
    use std::os::unix::io::AsRawFd;
    let file = sealed(&[0xC3; 64]).expect("sealed");
    let fd = file.as_raw_fd();
    // SAFETY: a foreign call that reads a descriptor's flags.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    assert!(flags != -1 && flags & libc::FD_CLOEXEC != 0, "{flags}");
    // No directory holds it: it has no link, and what the system shows
    // for it is a memory file's label.
    assert_eq!(file.metadata().expect("its inode").nlink(), 0);
    let shown = std::fs::read_link(format!("/proc/self/fd/{fd}")).expect("its label");
    assert_eq!(shown.to_string_lossy(), "/memfd:cig-native (deleted)");
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
fn a_sealed_file_is_not_executable_where_the_kernel_can_say_so() {
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::io::FromRawFd;
    // Whether this kernel knows `MFD_NOEXEC_SEAL` (6.3 and later): ask
    // it.
    // SAFETY: a foreign call that reads a C string literal and takes
    // flags by value.
    let probe = unsafe {
        libc::memfd_create(
            c"cig-native-test".as_ptr(),
            libc::MFD_CLOEXEC | libc::MFD_NOEXEC_SEAL,
        )
    };
    let file = sealed(&[0xC3; 64]).expect("sealed");
    let held = on_linux::seals_of(&file);
    let mode = file.metadata().expect("its mode").permissions().mode();
    if probe == -1 {
        // It does not: the file is sealed all the same.
        assert_eq!(held & sys::SEALS, sys::SEALS);
        return;
    }
    // SAFETY: the descriptor just returned, not -1, owned by nothing
    // else: this closes it.
    drop(unsafe { std::fs::File::from_raw_fd(probe) });
    assert_eq!(mode & 0o111, 0, "{mode:o}");
    assert_eq!(held & libc::F_SEAL_EXEC, libc::F_SEAL_EXEC, "{held:#x}");
    // And it cannot be made executable.
    let e = file
        .set_permissions(std::fs::Permissions::from_mode(0o777))
        .expect_err("made executable");
    assert_eq!(e.raw_os_error(), Some(libc::EPERM), "{e}");
    // It is mapped read and execute all the same: running a file as a
    // program is one thing and mapping it another.
    assert!(Mapped::map(&file, 0, 64).is_ok());
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
fn a_kernel_that_does_not_know_the_first_flag_is_asked_again_without_it() {
    // A flag no kernel takes here: bit 31 is part of a huge page's
    // size, read only beside `MFD_HUGETLB`. The answer is the one a
    // kernel before 6.3 gives `MFD_NOEXEC_SEAL`.
    const UNKNOWN: libc::c_uint = 0x8000_0000;
    // SAFETY: a foreign call that reads a C string literal and takes
    // flags by value.
    let direct = unsafe { libc::memfd_create(c"cig-native-test".as_ptr(), UNKNOWN) };
    let said = std::io::Error::last_os_error();
    assert_eq!((direct, said.raw_os_error()), (-1, Some(libc::EINVAL)));

    let bytes = [0xC3u8; 64];
    let file = sys::sealed_as(&bytes, UNKNOWN, sys::SEALS).expect("made without the flag");
    let held = on_linux::seals_of(&file);
    assert_eq!(held & sys::SEALS, sys::SEALS, "{held:#x}");
    // The second asking keeps what the first asked for besides the
    // flag: the file is still closed on `exec`.
    // SAFETY: a foreign call that reads the flags of a descriptor
    // `file` owns and keeps open; integers only.
    let flags = unsafe { libc::fcntl(std::os::fd::AsRawFd::as_raw_fd(&file), libc::F_GETFD) };
    assert_eq!(flags & libc::FD_CLOEXEC, libc::FD_CLOEXEC, "{flags:#x}");
    assert_eq!(file.metadata().expect("its length").len(), 64);
    assert!(Mapped::map(&file, 0, 64).is_ok());
}

/// The loader's comparison says what `==` says: for every length up to
/// a hundred bytes, equal slices are the same, and a difference at any
/// one byte, or in the length, is not. A hundred is past three of the
/// widest steps a compiler makes of the loop, with words and single
/// bytes left over.
#[test]
fn the_comparison_by_words_is_the_comparison_by_bytes() {
    let bytes: Vec<u8> = (0..100u8)
        .map(|i| i.wrapping_mul(37).wrapping_add(11))
        .collect();
    for len in 0..=bytes.len() {
        let a = &bytes[..len];
        assert!(super::same(a, a), "{len} equal bytes");
        let apart = a.to_vec();
        assert!(super::same(a, &apart), "{len} equal bytes, apart");
        for at in 0..len {
            let mut b = a.to_vec();
            b[at] ^= 0x80;
            assert!(!super::same(a, &b), "{len} bytes differing at {at}");
            assert!(
                !super::same(&b, a),
                "{len} bytes differing at {at}, the other way"
            );
        }
        if len > 0 {
            assert!(
                !super::same(a, &a[..len - 1]),
                "{len} bytes against one fewer"
            );
        }
        let mut longer = a.to_vec();
        longer.push(0);
        assert!(!super::same(a, &longer), "{len} bytes against one more");
    }
}

/// A file of `before` zero bytes and then `bytes`.
fn file_with(before: usize, bytes: &[u8]) -> (tempfile::NamedTempFile, std::fs::File) {
    let mut f = tempfile::NamedTempFile::new().expect("a temp file");
    f.write_all(&vec![0u8; before]).expect("written");
    f.write_all(bytes).expect("written");
    f.flush().expect("flushed");
    let read = std::fs::File::open(f.path()).expect("opened");
    (f, read)
}

#[cfg(not(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
)))]
#[test]
fn there_is_no_loader_on_this_target() {
    let (_keep, file) = file_with(65_536, &[0xC3; 64]);
    assert!(matches!(
        Mapped::map(&file, 65_536, 64),
        Err(MapError::Unsupported)
    ));
    assert!(matches!(
        Mapped::map(&file, 1, 0),
        Err(MapError::Unsupported)
    ));
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
pub(crate) mod on_linux {
    use super::*;
    use crate::fixture::{counting_section, entry_section, leaving_section, stopping_section};
    use crate::format::{op, Body, Entry, Exit, Rule, Section, Site, Ty};
    use crate::{Host, Stop};

    // Three entries of the entry convention,
    // `extern "C" fn(ctx: *mut Context, args: *const u64, ret: *mut u64) -> u32`:
    //
    //   add:  *ret = args[0] + args[1]; return 0
    //   mark: ctx.site = 7; ctx.left = args[0]; return 1
    //   tick: ctx.steps_left -= 1; *ret = ctx.steps_left; return 0
    //
    // `Context`: steps_left at 0, site at 16, left at 24.

    /// System V: ctx in rdi, args in rsi, ret in rdx, the status in eax.
    #[cfg(target_arch = "x86_64")]
    #[rustfmt::skip]
    mod code {
        pub const ADD: &[u8] = &[
            0x48, 0x8B, 0x06,                         // mov rax, [rsi]
            0x48, 0x03, 0x46, 0x08,                   // add rax, [rsi+8]
            0x48, 0x89, 0x02,                         // mov [rdx], rax
            0x31, 0xC0,                               // xor eax, eax
            0xC3,                                     // ret
        ];
        pub const MARK: &[u8] = &[
            0xC7, 0x47, 0x10, 0x07, 0x00, 0x00, 0x00, // mov dword [rdi+16], 7
            0x48, 0x8B, 0x06,                         // mov rax, [rsi]
            0x48, 0x89, 0x47, 0x18,                   // mov [rdi+24], rax
            0xB8, 0x01, 0x00, 0x00, 0x00,             // mov eax, 1
            0xC3,                                     // ret
        ];
        pub const TICK: &[u8] = &[
            0x48, 0x8B, 0x07,                         // mov rax, [rdi]
            0x48, 0x83, 0xE8, 0x01,                   // sub rax, 1
            0x48, 0x89, 0x07,                         // mov [rdi], rax
            0x48, 0x89, 0x02,                         // mov [rdx], rax
            0x31, 0xC0,                               // xor eax, eax
            0xC3,                                     // ret
        ];
    }

    /// AAPCS64: ctx in x0, args in x1, ret in x2, the status in w0. Each
    /// instruction is one 32-bit word, little-endian.
    #[cfg(target_arch = "aarch64")]
    #[rustfmt::skip]
    mod code {
        pub const ADD: &[u8] = &[
            0x28, 0x00, 0x40, 0xF9, // ldr x8, [x1]
            0x29, 0x04, 0x40, 0xF9, // ldr x9, [x1, #8]
            0x08, 0x01, 0x09, 0x8B, // add x8, x8, x9
            0x48, 0x00, 0x00, 0xF9, // str x8, [x2]
            0x00, 0x00, 0x80, 0x52, // mov w0, #0
            0xC0, 0x03, 0x5F, 0xD6, // ret
        ];
        pub const MARK: &[u8] = &[
            0xE8, 0x00, 0x80, 0x52, // mov w8, #7
            0x08, 0x10, 0x00, 0xB9, // str w8, [x0, #16]
            0x29, 0x00, 0x40, 0xF9, // ldr x9, [x1]
            0x09, 0x0C, 0x00, 0xF9, // str x9, [x0, #24]
            0x20, 0x00, 0x80, 0x52, // mov w0, #1
            0xC0, 0x03, 0x5F, 0xD6, // ret
        ];
        pub const TICK: &[u8] = &[
            0x08, 0x00, 0x40, 0xF9, // ldr x8, [x0]
            0x08, 0x05, 0x00, 0xD1, // sub x8, x8, #1
            0x08, 0x00, 0x00, 0xF9, // str x8, [x0]
            0x48, 0x00, 0x00, 0xF9, // str x8, [x2]
            0x00, 0x00, 0x80, 0x52, // mov w0, #0
            0xC0, 0x03, 0x5F, 0xD6, // ret
        ];
    }

    /// The three entries as a section: entry 0 is `add`, 1 `mark`, 2
    /// `tick`.
    fn section() -> Section {
        let code = [code::ADD, code::MARK, code::TICK].concat();
        let mark = code::ADD.len() as u32;
        let tick = mark + code::MARK.len() as u32;
        Section {
            arch: Arch::host().expect("a target with a loader"),
            module: [9; 32],
            code,
            entries: vec![
                Entry {
                    func: 1,
                    offset: 0,
                    args: vec![Ty::Int, Ty::Int],
                    ret: Ty::Int,
                },
                Entry {
                    func: 2,
                    offset: mark,
                    args: vec![Ty::Int],
                    ret: Ty::Null,
                },
                Entry {
                    func: 3,
                    offset: tick,
                    args: vec![],
                    ret: Ty::Int,
                },
            ],
            sites: vec![Site {
                start: 0,
                end: 1,
                line: 1,
                col: 1,
                kind: Exit::Operator,
                op: op::ADD,
                left: Ty::Int,
                right: Ty::Int,
                in_loop: false,
            }],
            bodies: vec![],
            rule: Rule::None,
        }
    }

    /// The section in a file, at the offset a program keeps one, with
    /// its body as read back and its code mapped.
    struct Loaded {
        _keep: tempfile::NamedTempFile,
        body: Vec<u8>,
        tables: Tables,
        mapped: Mapped,
    }

    fn loaded() -> Loaded {
        let body = section().to_bytes().expect("a section");
        let (keep, file) = file_with(65_536, &body);
        let tables = Tables::parse(&body).expect("its tables");
        let mapped = Mapped::map(&file, 65_536, tables.code_len as usize).expect("mapped");
        Loaded {
            _keep: keep,
            body,
            tables,
            mapped,
        }
    }

    fn armed() -> Code {
        let l = loaded();
        let code = &l.body[..l.tables.code_len as usize];
        // SAFETY: the file is this test's own and nothing writes it
        // after `file_with`; the code is the three functions above, each
        // of the entry convention and reading as many slots as its
        // entry says.
        unsafe { l.mapped.arm(code, &l.tables) }.expect("armed")
    }

    #[test]
    fn mapped_armed_and_called() {
        let code = armed();
        assert_eq!((code.len(), code.is_empty()), (3, false));

        let mut ctx = Context::new(100, 10);
        assert_eq!(code.call(0, &mut ctx, &[40, 2]), Some((0, 42)));
        assert_eq!(
            code.call(0, &mut ctx, &[u64::MAX, 2]),
            Some((0, 1)),
            "the sum wraps: these are raw slots"
        );
        assert_eq!(ctx, Context::new(100, 10), "`add` leaves the context alone");

        assert_eq!(code.call(1, &mut ctx, &[0xDEAD_BEEF]), Some((1, 0)));
        assert_eq!((ctx.site, ctx.left), (7, 0xDEAD_BEEF));

        let mut ctx = Context::new(100, 10);
        assert_eq!(code.call(2, &mut ctx, &[]), Some((0, 99)));
        assert_eq!(code.call(2, &mut ctx, &[]), Some((0, 98)));
        assert_eq!(ctx.steps_left, 98);
    }

    #[test]
    fn a_call_with_the_wrong_number_of_slots_runs_nothing() {
        let code = armed();
        let mut ctx = Context::new(100, 10);
        for (entry, args) in [
            (0, &[][..]),
            (0, &[1][..]),
            (0, &[1, 2, 3][..]),
            (1, &[][..]),
            (1, &[1, 2][..]),
            (2, &[1][..]),
        ] {
            assert_eq!(code.call(entry, &mut ctx, args), None, "entry {entry}");
        }
        assert_eq!(ctx, Context::new(100, 10));
    }

    #[test]
    fn a_call_of_no_entry_runs_nothing() {
        let code = armed();
        let mut ctx = Context::new(100, 10);
        for entry in [3, 4, 99, usize::MAX] {
            assert_eq!(code.call(entry, &mut ctx, &[]), None);
            assert_eq!(code.call(entry, &mut ctx, &[1, 2]), None);
        }
        assert_eq!(ctx, Context::new(100, 10));
    }

    /// `arm` refuses, with `said`, what `change` made of the code and
    /// the tables.
    fn arm_refuses(change: impl FnOnce(&mut Vec<u8>, &mut Tables), said: &str) {
        let l = loaded();
        let mut code = l.body[..l.tables.code_len as usize].to_vec();
        let mut tables = l.tables.clone();
        change(&mut code, &mut tables);
        // SAFETY: as in `armed`; and every case here is refused before
        // anything could be called.
        match unsafe { l.mapped.arm(&code, &tables) } {
            Err(MapError::Mismatch(what)) => assert_eq!(what, said),
            Err(e) => panic!("refused with `{e}`, not `{said}`"),
            Ok(_) => panic!("armed, not refused with `{said}`"),
        }
    }

    #[test]
    fn arm_refuses_code_for_another_machine() {
        arm_refuses(
            |_, t| {
                t.arch = match t.arch {
                    Arch::X86_64 => Arch::Aarch64,
                    Arch::Aarch64 => Arch::X86_64,
                }
            },
            "the code is for another machine",
        );
    }

    #[test]
    fn arm_refuses_code_that_is_not_what_the_tables_and_the_mapping_hold() {
        arm_refuses(
            |_, t| t.code_len += 4,
            "the code is not as long as its tables say",
        );
        arm_refuses(
            |c, _| c.truncate(c.len() - 4),
            "the code is not as long as its tables say",
        );
        // As long as the tables say, and longer than what was mapped.
        arm_refuses(
            |c, t| {
                c.extend_from_slice(&[0; 4]);
                t.code_len += 4;
            },
            "the mapping is not as long as the code",
        );
        // The right length, and one byte that is not the file's.
        for at in [0, 7, 30] {
            arm_refuses(
                |c, _| c[at] ^= 0x40,
                "the mapping does not hold the code that was read",
            );
        }
    }

    #[test]
    fn arm_refuses_an_entry_that_is_not_in_the_code() {
        arm_refuses(
            |_, t| t.entries[2].offset = t.code_len,
            "an entry lies outside the code",
        );
        arm_refuses(
            |_, t| t.entries[0].offset = u32::MAX,
            "an entry lies outside the code",
        );
        arm_refuses(
            |_, t| t.entries[1].args = vec![Ty::Int; 9],
            "an entry has too many arguments",
        );
        arm_refuses(
            |_, t| t.entries[1].args = vec![Ty::Int; 300],
            "an entry has too many arguments",
        );
    }

    #[cfg(target_arch = "aarch64")]
    #[test]
    fn arm_refuses_an_entry_inside_an_instruction() {
        for offset in [1, 2, 3, 6] {
            arm_refuses(
                |_, t| t.entries[0].offset = offset,
                "an entry is not on an instruction boundary",
            );
        }
    }

    #[test]
    fn map_refuses_what_is_not_a_page_inside_the_file() {
        let (_keep, file) = file_with(65_536, &[0xC3; 100]);
        assert!(matches!(
            Mapped::map(&file, 65_536, 0),
            Err(MapError::Empty)
        ));
        for offset in [1, 8, 4095, 65_537] {
            match Mapped::map(&file, offset, 16) {
                Err(MapError::NotPageAligned { offset: o, page }) => {
                    assert_eq!(o, offset);
                    assert!(page >= 4096 && page.is_power_of_two());
                }
                other => panic!("offset {offset}: {:?}", other.map(|m| m.len())),
            }
        }
        // One byte past the end, a range that starts past the end, and
        // a length that overflows the offset.
        for (offset, len) in [
            (65_536, 101),
            (131_072, 1),
            (1 << 40, 16),
            (65_536, usize::MAX),
        ] {
            match Mapped::map(&file, offset, len) {
                Err(MapError::PastEnd {
                    offset: o,
                    len: l,
                    file_len,
                }) => assert_eq!((o, l, file_len), (offset, len as u64, 65_636)),
                other => panic!("{offset}+{len}: {:?}", other.map(|m| m.len())),
            }
        }
        // To the file's last byte is inside it.
        let m = Mapped::map(&file, 65_536, 100).expect("mapped");
        assert_eq!((m.len(), m.is_empty()), (100, false));
    }

    // ----- bodies, entered on both architectures ----------------------

    // Two bodies of the body signature,
    // `extern "C" fn(ctx: *mut Context, at: u32) -> u64`:
    //
    //   run_through: calls ctx.helpers->run(ctx, 10, 20) and returns
    //                its result unchanged. Context offsets: helpers at
    //                48, Helpers::run at offset 0 of Helpers.
    //   const_stop:  returns the bits of Stop::At(42) = 42.

    /// System V: ctx in rdi, at in esi, result in rax.
    #[cfg(target_arch = "x86_64")]
    #[rustfmt::skip]
    mod body_code {
        pub const RUN_THROUGH: &[u8] = &[
            0x55,                               // push rbp
            0x48, 0x89, 0xE5,                   // mov rbp, rsp
            0x48, 0x8B, 0x47, 0x30,             // mov rax, [rdi+48]      ; helpers
            0x48, 0x8B, 0x00,                   // mov rax, [rax]         ; helpers->run
            0xBE, 0x0A, 0x00, 0x00, 0x00,       // mov esi, 10
            0xBA, 0x14, 0x00, 0x00, 0x00,       // mov edx, 20
            0xFF, 0xD0,                         // call rax
            0x5D,                               // pop rbp
            0xC3,                               // ret
        ];
        pub const CONST_STOP: &[u8] = &[
            0xB8, 0x2A, 0x00, 0x00, 0x00,       // mov eax, 42
            0xC3,                               // ret
        ];
        pub const AGAIN_THROUGH: &[u8] = &[
            0x55,                               // push rbp
            0x48, 0x89, 0xE5,                   // mov rbp, rsp
            0x48, 0x8B, 0x47, 0x30,             // mov rax, [rdi+48]      ; helpers
            0x48, 0x8B, 0x40, 0x10,             // mov rax, [rax+16]      ; helpers->again
            0xBE, 0x07, 0x00, 0x00, 0x00,       // mov esi, 7
            0xFF, 0xD0,                         // call rax
            0x5D,                               // pop rbp
            0xC3,                               // ret
        ];
        pub const PUSH_THROUGH: &[u8] = &[
            0x55,                               // push rbp
            0x48, 0x89, 0xE5,                   // mov rbp, rsp
            0x48, 0x8B, 0x47, 0x30,             // mov rax, [rdi+48]      ; helpers
            0x48, 0x8B, 0x40, 0x18,             // mov rax, [rax+24]      ; helpers->push
            0xBE, 0x03, 0x00, 0x00, 0x00,       // mov esi, 3             ; list
            0xBA, 0x05, 0x00, 0x00, 0x00,       // mov edx, 5             ; value
            0xB9, 0x02, 0x00, 0x00, 0x00,       // mov ecx, 2             ; dst
            0xFF, 0xD0,                         // call rax
            0x89, 0xC0,                         // mov eax, eax           ; its 0 or 1, as a stop's bits
            0x5D,                               // pop rbp
            0xC3,                               // ret
        ];
    }

    /// AAPCS64: ctx in x0, at in w1, result in x0. Each instruction is
    /// one 32-bit word, little-endian.
    #[cfg(target_arch = "aarch64")]
    #[rustfmt::skip]
    mod body_code {
        pub const RUN_THROUGH: &[u8] = &[
            0xFD, 0x7B, 0xBF, 0xA9, // stp x29, x30, [sp, #-16]!
            0xFD, 0x03, 0x00, 0x91, // mov x29, sp
            0x08, 0x18, 0x40, 0xF9, // ldr x8, [x0, #48]
            0x08, 0x01, 0x40, 0xF9, // ldr x8, [x8]
            0x41, 0x01, 0x80, 0x52, // mov w1, #10
            0x82, 0x02, 0x80, 0x52, // mov w2, #20
            0x00, 0x01, 0x3F, 0xD6, // blr x8
            0xFD, 0x7B, 0xC1, 0xA8, // ldp x29, x30, [sp], #16
            0xC0, 0x03, 0x5F, 0xD6, // ret
        ];
        pub const CONST_STOP: &[u8] = &[
            0x40, 0x05, 0x80, 0xD2, // mov x0, #42
            0xC0, 0x03, 0x5F, 0xD6, // ret
        ];
        pub const AGAIN_THROUGH: &[u8] = &[
            0xFD, 0x7B, 0xBF, 0xA9, // stp x29, x30, [sp, #-16]!
            0xFD, 0x03, 0x00, 0x91, // mov x29, sp
            0x08, 0x18, 0x40, 0xF9, // ldr x8, [x0, #48]
            0x08, 0x09, 0x40, 0xF9, // ldr x8, [x8, #16]
            0xE1, 0x00, 0x80, 0x52, // mov w1, #7
            0x00, 0x01, 0x3F, 0xD6, // blr x8
            0xFD, 0x7B, 0xC1, 0xA8, // ldp x29, x30, [sp], #16
            0xC0, 0x03, 0x5F, 0xD6, // ret
        ];
        pub const PUSH_THROUGH: &[u8] = &[
            0xFD, 0x7B, 0xBF, 0xA9, // stp x29, x30, [sp, #-16]!
            0xFD, 0x03, 0x00, 0x91, // mov x29, sp
            0x08, 0x18, 0x40, 0xF9, // ldr x8, [x0, #48]
            0x08, 0x0D, 0x40, 0xF9, // ldr x8, [x8, #24]
            0x61, 0x00, 0x80, 0x52, // mov w1, #3      ; list
            0xA2, 0x00, 0x80, 0x52, // mov w2, #5      ; value
            0x43, 0x00, 0x80, 0x52, // mov w3, #2      ; dst
            0x00, 0x01, 0x3F, 0xD6, // blr x8
            0xE0, 0x03, 0x00, 0x2A, // mov w0, w0      ; its 0 or 1, as a stop's bits
            0xFD, 0x7B, 0xC1, 0xA8, // ldp x29, x30, [sp], #16
            0xC0, 0x03, 0x5F, 0xD6, // ret
        ];
    }

    /// `section()` plus two bodies after its entries: body 0 is
    /// `run_through`, body 1 is `const_stop`.
    fn section_with_bodies() -> Section {
        let mut s = section();
        let entries_len = code::ADD.len() + code::MARK.len() + code::TICK.len();
        let run_through_offset = entries_len as u32;
        let const_stop_offset = run_through_offset + body_code::RUN_THROUGH.len() as u32;
        s.code.extend_from_slice(body_code::RUN_THROUGH);
        s.code.extend_from_slice(body_code::CONST_STOP);
        s.bodies = vec![
            Body {
                func: 1,
                offset: run_through_offset,
                resumes: vec![0, 1, 5],
                calls: vec![],
            },
            Body {
                func: 2,
                offset: const_stop_offset,
                resumes: vec![0],
                calls: vec![],
            },
        ];
        s.rule = Rule::Every;
        s
    }

    fn armed_with_bodies() -> Code {
        let body = section_with_bodies().to_bytes().expect("a section");
        let (_keep, file) = file_with(65_536, &body);
        let tables = Tables::parse(&body).expect("its tables");
        let mapped = Mapped::map(&file, 65_536, tables.code_len as usize).expect("mapped");
        let code = &body[..tables.code_len as usize];
        // SAFETY: as in `armed`.
        let armed = unsafe { mapped.arm(code, &tables) }.expect("armed");
        // Hold the file alive for the length of the test by leaking
        // the handle: the mapping needs the file only while it reads,
        // and once `arm` has returned it is independent.
        std::mem::forget(_keep);
        armed
    }

    /// A host that records how it was called and returns a scripted
    /// list of stops from `run`.
    pub(super) struct Recording {
        /// Stops `run` returns, one per call, in order. Panics past
        /// the end.
        run_returns: Vec<Stop>,
        /// Arguments `run` was given, in order.
        run_calls: Vec<(u32, u32)>,
        /// `(reg, list)` `list` returns.
        list_returns: Vec<(u32, bool)>,
        /// The pcs `again` was given, in order: it answers each with
        /// `At(pc + 1)`.
        again_calls: Vec<u32>,
        /// The registers `push` was given, in order, and what it
        /// answers.
        push_calls: Vec<(u32, u32, u32)>,
        push_returns: bool,
    }

    impl Recording {
        /// A host with nothing scripted, for a body that calls none of
        /// it.
        pub(super) fn unscripted() -> Recording {
            Recording {
                run_returns: vec![],
                run_calls: vec![],
                list_returns: vec![],
                again_calls: vec![],
                push_calls: vec![],
                push_returns: false,
            }
        }

        /// How many calls it recorded (`list` records none).
        pub(super) fn calls(&self) -> usize {
            self.run_calls.len() + self.again_calls.len() + self.push_calls.len()
        }
    }

    /// What [`Recording`] keeps in `push_calls` first for a call of
    /// `fields`, `quick`, `quick_in`, `take`, `look` and `captured`, and of the steps
    /// around a `run_in` and an `again_in`: no register number.
    const FIELDS: u32 = u32::MAX - 1;
    const QUICK: u32 = u32::MAX - 2;
    const TAKE: u32 = u32::MAX - 3;
    const LOOK: u32 = u32::MAX - 4;
    const CAPTURED: u32 = u32::MAX - 5;
    const STEP_IN: u32 = u32::MAX - 6;
    const STEP_OUT: u32 = u32::MAX - 7;
    const QUICK_IN: u32 = u32::MAX - 8;
    const WHICH: u32 = u32::MAX - 9;
    const CAPTURED_IN: u32 = u32::MAX - 10;

    impl Host for Recording {
        type Value = u32;
        fn run(&mut self, _ctx: &mut Context, from: u32, to: u32) -> Stop {
            self.run_calls.push((from, to));
            assert!(
                !self.run_returns.is_empty(),
                "host.run called more times than scripted",
            );
            self.run_returns.remove(0)
        }
        fn list(&mut self, _ctx: &mut Context, reg: u32) -> bool {
            let (want, giving) = *self
                .list_returns
                .first()
                .expect("host.list called more times than scripted");
            assert_eq!(want, reg);
            self.list_returns.remove(0);
            giving
        }
        fn again(&mut self, _ctx: &mut Context, pc: u32) -> Stop {
            self.again_calls.push(pc);
            Stop::At(pc + 1)
        }
        fn push(&mut self, _ctx: &mut Context, list: u32, value: u32, dst: u32) -> bool {
            self.push_calls.push((list, value, dst));
            self.push_returns
        }
        fn copy(&mut self, _ctx: &mut Context, dst: u32, src: u32) -> bool {
            self.push_calls.push((dst, src, u32::MAX));
            self.push_returns
        }
        fn clear(&mut self, _ctx: &mut Context, reg: u32) -> bool {
            self.push_calls.push((reg, u32::MAX, u32::MAX));
            self.push_returns
        }
        fn fields(&mut self, ctx: &mut Context, reg: u32) -> bool {
            self.push_calls.push((FIELDS, reg, 0));
            if self.push_returns {
                ctx.left = 0x1000;
                ctx.right = 7;
            }
            self.push_returns
        }
        fn quick(&mut self, _ctx: &mut Context, pc: u32) -> u32 {
            self.push_calls.push((QUICK, pc, 0));
            if self.push_returns {
                1
            } else {
                2
            }
        }
        fn take(&mut self, _ctx: &mut Context, dst: u32, value: u32) -> bool {
            self.push_calls.push((TAKE, dst, value));
            self.push_returns
        }
        fn look(&mut self, ctx: &mut Context, value: &u32) -> Item {
            self.push_calls.push((LOOK, *value, 0));
            if !self.push_returns {
                return Item::Neither;
            }
            ctx.left = 0x2000;
            ctx.right = 9;
            Item::List
        }
        fn captured(&mut self, up: u32) -> *const u32 {
            self.push_calls.push((CAPTURED, up, 0));
            match self.push_returns {
                true => core::ptr::without_provenance(8),
                false => core::ptr::null(),
            }
        }
        fn step_in(&mut self, ctx: &mut Context) -> bool {
            self.push_calls.push((STEP_IN, ctx.within, 0));
            ctx.within != 0
        }
        fn step_out(&mut self, _ctx: &mut Context) {
            self.push_calls.push((STEP_OUT, 0, 0));
        }
        fn quick_in(&mut self, ctx: &mut Context, pc: u32) -> u32 {
            self.push_calls.push((QUICK_IN, ctx.within, pc));
            u32::from(ctx.within != 0)
        }
        fn which(&mut self, reg: u32) -> u32 {
            self.push_calls.push((WHICH, reg, 0));
            reg + 1
        }
        fn captured_in(&mut self, reg: u32, up: u32) -> *const u32 {
            self.push_calls.push((CAPTURED_IN, reg, up));
            core::ptr::without_provenance(reg as usize * 8 + up as usize)
        }
    }

    #[test]
    fn enter_calls_run_through_the_context_and_returns_its_bits() {
        let code = armed_with_bodies();
        assert_eq!(code.bodies(), 2);
        let mut host = Recording {
            run_returns: vec![Stop::At(17)],
            run_calls: vec![],
            list_returns: vec![],
            again_calls: vec![],
            push_calls: vec![],
            push_returns: false,
        };
        let mut ctx = Context::new(100, 10);
        let stop = code.enter(0, 0, &mut ctx, &mut host);
        assert_eq!(stop, Some(Stop::At(17)));
        assert_eq!(host.run_calls, vec![(10, 20)]);
        // `enter` clears the two pointers after the body returns.
        assert!(ctx.helpers.is_null() && ctx.host.is_null());
    }

    #[test]
    fn enter_calls_again_through_the_context_and_returns_its_bits() {
        // One body after the entries: it calls
        // `ctx.helpers->again(ctx, 7)` and returns what that returns.
        let mut section = section();
        let offset = (code::ADD.len() + code::MARK.len() + code::TICK.len()) as u32;
        section.code.extend_from_slice(body_code::AGAIN_THROUGH);
        section.bodies = vec![Body {
            func: 1,
            offset,
            resumes: vec![0],
            calls: vec![],
        }];
        section.rule = Rule::Loops;
        let body = section.to_bytes().expect("a section");
        let (keep, file) = file_with(65_536, &body);
        let tables = Tables::parse(&body).expect("its tables");
        let mapped = Mapped::map(&file, 65_536, tables.code_len as usize).expect("mapped");
        let bytes = &body[..tables.code_len as usize];
        // SAFETY: as in `armed`.
        let code = unsafe { mapped.arm(bytes, &tables) }.expect("armed");
        drop(keep);
        let mut host = Recording {
            run_returns: vec![],
            run_calls: vec![],
            list_returns: vec![],
            again_calls: vec![],
            push_calls: vec![],
            push_returns: false,
        };
        let mut ctx = Context::new(100, 10);
        assert_eq!(code.enter(0, 0, &mut ctx, &mut host), Some(Stop::At(8)));
        assert_eq!(host.again_calls, vec![7]);
        assert!(host.run_calls.is_empty());
    }

    #[test]
    fn enter_calls_push_through_the_context_with_its_three_registers() {
        // One body after the entries: it calls
        // `ctx.helpers->push(ctx, 3, 5, 2)` and returns what that
        // returns, as a stop's bits.
        let mut section = section();
        let offset = (code::ADD.len() + code::MARK.len() + code::TICK.len()) as u32;
        section.code.extend_from_slice(body_code::PUSH_THROUGH);
        section.bodies = vec![Body {
            func: 1,
            offset,
            resumes: vec![0],
            calls: vec![],
        }];
        section.rule = Rule::Loops;
        let body = section.to_bytes().expect("a section");
        let (keep, file) = file_with(65_536, &body);
        let tables = Tables::parse(&body).expect("its tables");
        let mapped = Mapped::map(&file, 65_536, tables.code_len as usize).expect("mapped");
        let bytes = &body[..tables.code_len as usize];
        // SAFETY: as in `armed`.
        let code = unsafe { mapped.arm(bytes, &tables) }.expect("armed");
        drop(keep);
        for done in [true, false] {
            let mut host = Recording {
                run_returns: vec![],
                run_calls: vec![],
                list_returns: vec![],
                again_calls: vec![],
                push_calls: vec![],
                push_returns: done,
            };
            let mut ctx = Context::new(100, 10);
            assert_eq!(
                code.enter(0, 0, &mut ctx, &mut host),
                Some(Stop::At(u32::from(done)))
            );
            assert_eq!(host.push_calls, vec![(3, 5, 2)]);
            assert!(host.run_calls.is_empty() && host.again_calls.is_empty());
        }
    }

    /// [`body_code::PUSH_THROUGH`] with the helper it calls read from
    /// `offset` in the table instead: the same three numbers, 3, 5 and
    /// 2, in the same registers. A helper that takes fewer reads the
    /// first of them.
    fn through(offset: u8) -> Vec<u8> {
        let mut code = body_code::PUSH_THROUGH.to_vec();
        #[cfg(target_arch = "x86_64")]
        {
            // `mov rax, [rax+disp8]`: the displacement is its last byte.
            assert_eq!(code[8..12], [0x48, 0x8B, 0x40, 0x18]);
            code[11] = offset;
        }
        #[cfg(target_arch = "aarch64")]
        {
            // `ldr x8, [x8, #offset]`: the offset in units of eight, in
            // bits 10 to 21.
            assert_eq!(code[12..16], [0x08, 0x0D, 0x40, 0xF9]);
            let word = 0xF940_0108u32 | (u32::from(offset) / 8) << 10;
            code[12..16].copy_from_slice(&word.to_le_bytes());
        }
        code
    }

    /// [`through`] for a helper that gives back a stop: its result is
    /// returned unchanged, where [`through`] cuts it to 32 bits.
    fn through_whole(offset: u8) -> Vec<u8> {
        let mut code = through(offset);
        let end = code.len();
        #[cfg(target_arch = "x86_64")]
        {
            // `mov eax, eax` before `pop rbp` and `ret` becomes two `nop`.
            assert_eq!(code[end - 4..], [0x89, 0xC0, 0x5D, 0xC3]);
            code[end - 4..end - 2].fill(0x90);
        }
        #[cfg(target_arch = "aarch64")]
        {
            // `mov w0, w0` before the `ldp` and `ret` becomes a `nop`.
            assert_eq!(code[end - 12..end - 8], [0xE0, 0x03, 0x00, 0x2A]);
            code[end - 12..end - 8].copy_from_slice(&[0x1F, 0x20, 0x03, 0xD5]);
        }
        code
    }

    /// [`through`], with the address `at` in place of the first number (3)
    /// or of the second (5).
    fn through_with_an_address(offset: u8, second: bool, at: u64) -> Vec<u8> {
        let code = through(offset);
        let mut out;
        #[cfg(target_arch = "x86_64")]
        {
            // `mov esi, 3` or `mov edx, 5` becomes `mov rsi, at` or
            // `mov rdx, at`.
            let (from, mov) = if second { (17, 0xBA) } else { (12, 0xBE) };
            assert_eq!(code[from], mov);
            out = code[..from].to_vec();
            out.extend([0x48, mov]);
            out.extend(at.to_le_bytes());
            out.extend(&code[from + 5..]);
        }
        #[cfg(target_arch = "aarch64")]
        {
            // `mov w1, #3` or `mov w2, #5` becomes `movz` and three `movk`
            // into x1 or x2.
            let (from, reg) = if second { (20, 2) } else { (16, 1) };
            assert_eq!(code[from] & 0x1F, reg);
            out = code[..from].to_vec();
            for part in 0..4u32 {
                let bits = (at >> (16 * part)) as u32 & 0xFFFF;
                let op = if part == 0 {
                    0xD280_0000u32
                } else {
                    0xF280_0000
                };
                let word = op | part << 21 | bits << 5 | u32::from(reg);
                out.extend(word.to_le_bytes());
            }
            out.extend(&code[from + 4..]);
        }
        out
    }

    #[test]
    fn enter_calls_the_helpers_that_read_through_their_places_in_the_table() {
        // A value of the runtime, where it lies: what `take` shares and
        // `look` looks at.
        let laid: Box<u32> = Box::new(41);
        let at = &*laid as *const u32 as u64;
        // A body for each, after the entries: it calls the helper at
        // that offset with 3, 5 and 2, an address in the place of the
        // first or the second, and returns what that returns.
        for (offset, calls, want) in [
            (48u8, through(48), (FIELDS, 3, 0)),
            (56, through(56), (QUICK, 3, 0)),
            (64, through_with_an_address(64, true, at), (TAKE, 3, 41)),
            (72, through_with_an_address(72, false, at), (LOOK, 41, 0)),
            (80, through(80), (CAPTURED, 3, 0)),
            (112, through(112), (WHICH, 3, 0)),
            (120, through(120), (CAPTURED_IN, 3, 5)),
        ] {
            let mut section = section();
            let at = (code::ADD.len() + code::MARK.len() + code::TICK.len()) as u32;
            section.code.extend_from_slice(&calls);
            section.bodies = vec![Body {
                func: 1,
                offset: at,
                resumes: vec![0],
                calls: vec![],
            }];
            section.rule = Rule::Loops;
            let body = section.to_bytes().expect("a section");
            let (keep, file) = file_with(65_536, &body);
            let tables = Tables::parse(&body).expect("its tables");
            let mapped = Mapped::map(&file, 65_536, tables.code_len as usize).expect("mapped");
            let bytes = &body[..tables.code_len as usize];
            // SAFETY: as in `armed`.
            let code = unsafe { mapped.arm(bytes, &tables) }.expect("armed");
            drop(keep);
            for done in [true, false] {
                let mut host = Recording {
                    run_returns: vec![],
                    run_calls: vec![],
                    list_returns: vec![],
                    again_calls: vec![],
                    push_calls: vec![],
                    push_returns: done,
                };
                let mut ctx = Context::new(100, 10);
                // `fields` and `take` answer 1 or 0; `quick` 1, or 2
                // when the instruction raised; `look` which it found;
                // `captured` an address, or none; `which` one more than an
                // index; and `captured_in` an address, which `Recording`
                // makes of what it is asked.
                let answer = match (offset, done) {
                    (112, _) => 4,
                    (120, _) => 29,
                    (72, true) => Item::LIST,
                    (80, true) => 8,
                    (_, true) => 1,
                    (56, false) => 2,
                    (_, false) => 0,
                };
                assert_eq!(
                    code.enter(0, 0, &mut ctx, &mut host),
                    Some(Stop::At(answer)),
                    "the helper at {offset}"
                );
                assert_eq!(host.push_calls, vec![want], "the helper at {offset}");
                assert!(host.run_calls.is_empty() && host.again_calls.is_empty());
                // `fields` and `look` write their view where the body
                // reads it.
                let view = match (offset, done) {
                    (48, true) => (0x1000, 7),
                    (72, true) => (0x2000, 9),
                    _ => (0, 0),
                };
                assert_eq!((ctx.left, ctx.right), view, "the helper at {offset}");
            }
        }
    }

    #[test]
    fn the_helpers_for_a_call_in_place_are_asked_in_the_call_the_context_names() {
        // For each a body after the entries that calls the helper at that
        // offset with 3, 5 and 2 and returns what that returns.
        for offset in [88u8, 96, 104] {
            let mut section = section();
            let at = (code::ADD.len() + code::MARK.len() + code::TICK.len()) as u32;
            section.code.extend_from_slice(&through_whole(offset));
            section.bodies = vec![Body {
                func: 1,
                offset: at,
                resumes: vec![0],
                calls: vec![],
            }];
            section.rule = Rule::Loops;
            let body = section.to_bytes().expect("a section");
            let (keep, file) = file_with(65_536, &body);
            let tables = Tables::parse(&body).expect("its tables");
            let mapped = Mapped::map(&file, 65_536, tables.code_len as usize).expect("mapped");
            let bytes = &body[..tables.code_len as usize];
            // SAFETY: as in `armed`.
            let code = unsafe { mapped.arm(bytes, &tables) }.expect("armed");
            drop(keep);
            // Where the host has the call, and where it has not (0 here):
            // nothing is asked of it then.
            for within in [4, 0] {
                let mut host = Recording {
                    run_returns: vec![Stop::At(9)],
                    ..Recording::unscripted()
                };
                let mut ctx = Context::new(100, 10);
                ctx.within = within;
                let stop = code.enter(0, 0, &mut ctx, &mut host).expect("a stop");
                let (gives, none, runs, agains) = match offset {
                    88 => (Stop::At(9), Stop::Defect(3), vec![(3, 5)], vec![]),
                    96 => (Stop::At(4), Stop::Defect(3), vec![], vec![3]),
                    _ => (Stop::At(1), Stop::At(0), vec![], vec![]),
                };
                let steps = match offset {
                    104 => vec![(QUICK_IN, within, 3)],
                    _ => vec![(STEP_IN, within, 0), (STEP_OUT, 0, 0)],
                };
                if within != 0 {
                    assert_eq!(stop, gives, "{offset}");
                    assert_eq!(host.push_calls, steps, "{offset}");
                    assert_eq!((host.run_calls, host.again_calls), (runs, agains));
                } else {
                    assert_eq!(stop, none, "{offset}");
                    assert_eq!(host.push_calls, steps[..1], "{offset}");
                    assert!(host.run_calls.is_empty() && host.again_calls.is_empty());
                }
                assert_eq!(ctx.within, within, "the body's to say");
            }
        }
    }

    #[test]
    fn enter_a_body_that_returns_a_constant_stop() {
        let code = armed_with_bodies();
        let mut host = Recording {
            run_returns: vec![],
            run_calls: vec![],
            list_returns: vec![],
            again_calls: vec![],
            push_calls: vec![],
            push_returns: false,
        };
        let mut ctx = Context::new(50, 5);
        let stop = code.enter(1, 0, &mut ctx, &mut host);
        assert_eq!(stop, Some(Stop::At(42)));
        assert!(host.run_calls.is_empty());
    }

    #[test]
    fn enter_passes_raised_through_unchanged() {
        let code = armed_with_bodies();
        let mut host = Recording {
            run_returns: vec![Stop::Raised(13)],
            run_calls: vec![],
            list_returns: vec![],
            again_calls: vec![],
            push_calls: vec![],
            push_returns: false,
        };
        let mut ctx = Context::new(100, 10);
        let stop = code.enter(0, 0, &mut ctx, &mut host);
        assert_eq!(stop, Some(Stop::Raised(13)));
    }

    #[test]
    fn enter_returns_none_for_a_body_or_a_resume_point_it_does_not_have() {
        let code = armed_with_bodies();
        let mut host = Recording {
            run_returns: vec![],
            run_calls: vec![],
            list_returns: vec![],
            again_calls: vec![],
            push_calls: vec![],
            push_returns: false,
        };
        let mut ctx = Context::new(100, 10);
        for body in [2usize, 99, usize::MAX] {
            assert_eq!(code.enter(body, 0, &mut ctx, &mut host), None);
        }
        // Body 1 has only resume point 0.
        assert_eq!(code.enter(1, 1, &mut ctx, &mut host), None);
        assert_eq!(code.enter(1, 99, &mut ctx, &mut host), None);
        // Body 0 has three resume points (pcs 0, 1 and 5): a fourth is
        // not one, and a pc is not an index.
        for at in [3u32, 4, 5, 6, u32::MAX] {
            assert_eq!(code.enter(0, at, &mut ctx, &mut host), None);
        }
        // Nothing was run.
        assert!(host.run_calls.is_empty());
        // Each of its three is entered.
        for at in 0..3u32 {
            host.run_returns = vec![Stop::At(17)];
            assert_eq!(
                code.enter(0, at, &mut ctx, &mut host),
                Some(Stop::At(17)),
                "{at}"
            );
        }
        assert_eq!(host.run_calls.len(), 3);
    }

    #[test]
    fn a_panic_in_host_run_is_caught_and_resumed_after_the_body_returns() {
        /// A host that panics from `run`, and counts how many times it
        /// was asked. The body is expected to see `Stop::Raised(from)`
        /// and return it; `enter` then resumes the panic.
        struct Panicky {
            calls: std::cell::Cell<u32>,
        }
        impl Host for Panicky {
            type Value = u32;
            fn run(&mut self, _ctx: &mut Context, _from: u32, _to: u32) -> Stop {
                self.calls.set(self.calls.get() + 1);
                panic!("host run blew up");
            }
            fn list(&mut self, _ctx: &mut Context, _reg: u32) -> bool {
                unreachable!("list is not called in this test");
            }
            fn again(&mut self, _ctx: &mut Context, _pc: u32) -> Stop {
                unreachable!("again is not called in this test");
            }
            fn push(&mut self, _ctx: &mut Context, _list: u32, _value: u32, _dst: u32) -> bool {
                unreachable!("push is not called in this test");
            }
            fn copy(&mut self, _ctx: &mut Context, _dst: u32, _src: u32) -> bool {
                unreachable!("copy is not called in this test");
            }
            fn clear(&mut self, _ctx: &mut Context, _reg: u32) -> bool {
                unreachable!("clear is not called in this test");
            }
            fn fields(&mut self, _ctx: &mut Context, _reg: u32) -> bool {
                unreachable!("fields is not called in this test");
            }
            fn quick(&mut self, _ctx: &mut Context, _pc: u32) -> u32 {
                unreachable!("quick is not called in this test");
            }
            fn take(&mut self, _ctx: &mut Context, _dst: u32, _value: u32) -> bool {
                unreachable!("take is not called in this test");
            }
            fn look(&mut self, _ctx: &mut Context, _value: &u32) -> Item {
                unreachable!("look is not called in this test");
            }
            fn captured(&mut self, _up: u32) -> *const u32 {
                unreachable!("captured is not called in this test");
            }
            fn step_in(&mut self, _ctx: &mut Context) -> bool {
                unreachable!("step_in is not called in this test")
            }
            fn step_out(&mut self, _ctx: &mut Context) {
                unreachable!("step_out is not called in this test")
            }
            fn quick_in(&mut self, _ctx: &mut Context, _pc: u32) -> u32 {
                unreachable!("quick_in is not called in this test")
            }
            fn which(&mut self, _reg: u32) -> u32 {
                unreachable!("which is not called in this test")
            }
            fn captured_in(&mut self, _reg: u32, _up: u32) -> *const u32 {
                unreachable!("captured_in is not called in this test")
            }
        }
        let code = armed_with_bodies();
        let mut host = Panicky {
            calls: std::cell::Cell::new(0),
        };
        let mut ctx = Context::new(100, 10);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            code.enter(0, 0, &mut ctx, &mut host)
        }));
        let payload = result.expect_err("the panic was resumed");
        let text = payload
            .downcast_ref::<&'static str>()
            .copied()
            .or_else(|| payload.downcast_ref::<String>().map(|s| s.as_str()))
            .unwrap_or("<not a string>");
        assert_eq!(text, "host run blew up");
        assert_eq!(host.calls.get(), 1, "host.run was reached once");
        // The pointers are cleared even on the panic path.
        assert!(ctx.helpers.is_null() && ctx.host.is_null());
    }

    #[test]
    fn arm_refuses_a_body_outside_the_code() {
        // `arm` checks each body's offset too.
        let body = section_with_bodies().to_bytes().expect("written");
        let (_keep, file) = file_with(65_536, &body);
        let mut tables = Tables::parse(&body).expect("its tables");
        let mapped = Mapped::map(&file, 65_536, tables.code_len as usize).expect("mapped");
        let code_bytes = body[..tables.code_len as usize].to_vec();
        tables.bodies[0].offset = tables.code_len;
        match unsafe { mapped.arm(&code_bytes, &tables) } {
            Err(MapError::Mismatch(what)) => assert_eq!(what, "a body lies outside the code"),
            Err(e) => panic!("another error: {e}"),
            Ok(_) => panic!("armed"),
        }
    }

    #[cfg(target_arch = "aarch64")]
    #[test]
    fn arm_refuses_a_body_inside_an_instruction() {
        let body = section_with_bodies().to_bytes().expect("written");
        let (_keep, file) = file_with(65_536, &body);
        let mut tables = Tables::parse(&body).expect("its tables");
        let mapped = Mapped::map(&file, 65_536, tables.code_len as usize).expect("mapped");
        let code_bytes = body[..tables.code_len as usize].to_vec();
        tables.bodies[0].offset += 1;
        match unsafe { mapped.arm(&code_bytes, &tables) } {
            Err(MapError::Mismatch(what)) => {
                assert_eq!(what, "a body is not on an instruction boundary")
            }
            Err(e) => panic!("another error: {e}"),
            Ok(_) => panic!("armed"),
        }
    }

    // ----- end bodies tests -------------------------------------------

    // ----- the fixture -------------------------------------------------

    /// The fixture's section for this machine and the functions
    /// `funcs`, as bytes, with its tables.
    pub(super) fn fixture(funcs: &[u32]) -> (Vec<u8>, Tables) {
        let arch = Arch::host().expect("a target with a loader");
        let section = stopping_section(arch, [5; 32], funcs).expect("a target with a loader");
        let body = section.to_bytes().expect("a section");
        let tables = Tables::parse(&body).expect("its tables");
        (body, tables)
    }

    /// The seals `file` holds.
    pub(super) fn seals_of(file: &std::fs::File) -> libc::c_int {
        use std::os::unix::io::AsRawFd;
        // SAFETY: a foreign call that reads the seals of a descriptor
        // `file` keeps open, and changes nothing.
        let held = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GET_SEALS) };
        assert_ne!(held, -1, "{}", std::io::Error::last_os_error());
        held
    }

    /// The fixture's section for `funcs`, in a file where a program
    /// keeps one, mapped and armed. The fixture's own tests arm through
    /// here: the crate keeps its `unsafe` in this module.
    pub(crate) fn armed_fixture(funcs: &[u32]) -> Code {
        let (body, tables) = fixture(funcs);
        armed_in_a_file(&body, &tables)
    }

    /// The fixture's section with a typed entry for each of `entries`,
    /// adding `add`, and a stopping body for each of `bodies`, in a
    /// file where a program keeps one, mapped and armed.
    pub(crate) fn armed_entry_fixture(entries: &[u32], add: i64, bodies: &[u32]) -> Code {
        let arch = Arch::host().expect("a target with a loader");
        let section =
            entry_section(arch, [5; 32], entries, add, bodies).expect("a target with a loader");
        let body = section.to_bytes().expect("a section");
        let tables = Tables::parse(&body).expect("its tables");
        armed_in_a_file(&body, &tables)
    }

    /// The fixture's section with a typed entry for each of `entries`
    /// that leaves at once at `site`, and a stopping body for each of
    /// `bodies`, in a file where a program keeps one, mapped and armed.
    pub(crate) fn armed_leaving_fixture(entries: &[u32], site: Site, bodies: &[u32]) -> Code {
        let arch = Arch::host().expect("a target with a loader");
        let section =
            leaving_section(arch, [5; 32], entries, site, bodies).expect("a target with a loader");
        let body = section.to_bytes().expect("a section");
        let tables = Tables::parse(&body).expect("its tables");
        armed_in_a_file(&body, &tables)
    }

    /// The fixture's section with a typed entry for each of `entries`
    /// that takes a step and leaves at `site` when the budget is spent,
    /// and a stopping body for each of `bodies`, in a file where a
    /// program keeps one, mapped and armed.
    pub(crate) fn armed_counting_fixture(entries: &[u32], site: Site, bodies: &[u32]) -> Code {
        let arch = Arch::host().expect("a target with a loader");
        let section =
            counting_section(arch, [5; 32], entries, site, bodies).expect("a target with a loader");
        let body = section.to_bytes().expect("a section");
        let tables = Tables::parse(&body).expect("its tables");
        armed_in_a_file(&body, &tables)
    }

    /// A section of the fixture's, `body`, with its `tables`, in a file
    /// where a program keeps one, mapped and armed. Only the four
    /// functions above call it, each with a section the fixture made.
    fn armed_in_a_file(body: &[u8], tables: &Tables) -> Code {
        let (_keep, file) = file_with(65_536, body);
        let mapped = Mapped::map(&file, 65_536, tables.code_len as usize).expect("mapped");
        // SAFETY: the file is this test's own and nothing writes it
        // after `file_with`; the code is the fixture's: a function of
        // the body signature at each body's offset, that reads nothing
        // and returns a stop's bits; and a function of the entry
        // convention at each entry's offset, one of three. An adding
        // entry reads its one argument slot, writes the result slot,
        // touches nothing else and returns 0. A leaving entry reads its
        // one argument slot, writes the context's `site` and `left`,
        // and returns its status. A counting entry reads and writes the
        // context's `steps_left`, and then either reads its one
        // argument slot, writes the result slot and returns 0, or
        // writes the context's `site` and returns the budget's status.
        // None of them calls anything or uses the stack.
        unsafe { mapped.arm(&body[..tables.code_len as usize], tables) }.expect("armed")
    }

    #[test]
    fn a_refusal_of_the_system_is_reported_with_its_error() {
        // A file opened for writing only cannot be mapped for reading.
        let keep = tempfile::NamedTempFile::new().expect("a temp file");
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(keep.path())
            .expect("opened");
        file.set_len(65_536).expect("sized");
        match Mapped::map(&file, 0, 4096) {
            Err(e @ MapError::Refused(_)) => {
                assert!(std::error::Error::source(&e).is_some());
                assert!(e
                    .to_string()
                    .starts_with("the system refused the mapping: "));
            }
            other => panic!("{:?}", other.map(|m| m.len())),
        }
    }
}
