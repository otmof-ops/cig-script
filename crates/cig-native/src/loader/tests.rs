// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! The loader's tests. On Linux x86-64 and aarch64 they run real machine
//! code: three small functions written out instruction by instruction,
//! put in a section, written to a file where a program's `native`
//! section would lie, mapped, armed and called; and they make sealed
//! memory files, try every change of one, and run the fixture's code
//! from one. On every other target they hold `map` and `sealed` to
//! `Unsupported`.
//!
//! Code that lies in no file (`Mapped::of_bytes`) is mapped, armed and run
//! on the three systems that have a way to it (`in_no_file`): Linux,
//! Windows on x86-64 and macOS.
//!
//! The calling convention is held on every system that has a processor
//! native code is made for, loader or none (`convention`): the fixture's
//! code alone is linked into the test program and called there.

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

// ----- the convention, on every system ----------------------------------

/// No source of the crate, and no example of it, names a calling
/// convention for a function: the convention is written in `native!`
/// and nowhere else (`loader.rs`). What may be written out is a block of
/// the C library's own functions, and `"system"`, the system's own,
/// whatever that is, for what a system calls back and for what a test
/// calls from assembly.
#[test]
fn the_convention_is_written_in_one_place() {
    fn rust_files(dir: &std::path::Path, into: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("a folder of the crate") {
            let path = entry.expect("an entry of it").path();
            if path.is_dir() {
                rust_files(&path, into);
            } else if path.extension().is_some_and(|e| e == "rs") {
                into.push(path);
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    rust_files(&root.join("src"), &mut files);
    rust_files(&root.join("examples"), &mut files);
    for one in [
        "src/loader.rs",
        "src/loader/tests.rs",
        "examples/loader_probe.rs",
    ] {
        assert!(files.iter().any(|f| f.ends_with(one)), "{one} was not read");
    }

    let mut written = Vec::new();
    for file in &files {
        let text = std::fs::read_to_string(file).expect("a source of the crate");
        for (number, line) in text.lines().enumerate() {
            let mut rest = line;
            // The word, a space and a quote: in a string of this file a
            // backslash stands between the last two.
            while let Some(at) = rest.find("extern \"") {
                let named = &rest[at + 8..];
                let Some(end) = named.find('"') else { break };
                let (name, after) = (&named[..end], named[end + 1..].trim_start());
                let allowed = match name {
                    "system" => true,
                    "C" => !after.starts_with("fn"),
                    _ => false,
                };
                if !allowed {
                    written.push(format!(
                        "{}:{}: {}",
                        file.display(),
                        number + 1,
                        line.trim()
                    ));
                }
                rest = &named[end + 1..];
            }
        }
    }
    assert!(
        written.is_empty(),
        "a calling convention is written out, where `native!` gives it:\n{}",
        written.join("\n")
    );
    // And the one place has both names.
    assert!(matches!(CONVENTION, "sysv64" | "C"));
    assert_eq!(CONVENTION == "sysv64", cfg!(target_arch = "x86_64"));
}

// The tests of this module run machine code on every system that has a
// processor native code is made for, loader or none: the fixture's code
// alone, which this test program is linked with. The target's own
// assembler makes it from the instructions written out here, the first
// test holds what it made to the fixture's bytes, and the others call it
// where the linker put it, as the loader calls code where it mapped it.
#[cfg(all(
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
pub(crate) mod convention {
    use super::*;
    use crate::fixture;
    use crate::{Host, Stop};
    use std::cell::Cell;

    /// What a function's row calls that has no body: nothing is done by either way in, and by the
    /// first one the context has the steps that were left.
    #[test]
    fn what_refuses_every_call_does_so_by_both_ways_in() {
        for (on, left) in [(0, 41), (layout::DOOR, 7)] {
            let mut ctx = Context::new(7, 1);
            let mut record = Frame::default();
            let at = refuses() as usize + on;
            // SAFETY: the code there is a function that looks at nothing but the context.
            let gave = unsafe {
                let body = core::mem::transmute::<usize, BodyFn>(at);
                body(&mut ctx, core::ptr::null_mut(), 41, &mut record, 1, 2, 3, 4)
            };
            assert_eq!(gave.what, layout::REFUSED);
            assert_eq!((ctx.steps_left, record), (left, Frame::default()), "{on}");
        }
    }

    /// The instructions `$line`, assembled into this program's code
    /// between the names `$start` and `$end`.
    macro_rules! hand {
        ($start:ident, $end:ident: $($line:literal)+) => {
            // In Apple's object files a name of C has an underscore
            // before it.
            #[cfg(target_vendor = "apple")]
            core::arch::global_asm!(
                ".text",
                ".p2align 4",
                concat!(".globl _", stringify!($start)),
                concat!("_", stringify!($start), ":"),
                $($line,)+
                concat!(".globl _", stringify!($end)),
                concat!("_", stringify!($end), ":"),
            );
            #[cfg(not(target_vendor = "apple"))]
            core::arch::global_asm!(
                ".text",
                ".p2align 4",
                concat!(".globl ", stringify!($start)),
                concat!(stringify!($start), ":"),
                $($line,)+
                concat!(".globl ", stringify!($end)),
                concat!(stringify!($end), ":"),
            );
            unsafe extern "C" {
                safe static $start: [u8; 0];
                safe static $end: [u8; 0];
            }
        };
    }

    #[cfg(target_arch = "x86_64")]
    hand! {
        CIG_NATIVE_TEST_LOSING, CIG_NATIVE_TEST_LOSING_END:
        "movabs rax, 0xC10BBE5ED0C0FFEE"
        "mov rcx, rax"
        "mov rdx, rax"
        "mov rdi, rax"
        "mov r8, rax"
        "mov r9, rax"
        "mov r10, rax"
        "mov r11, rax"
        "movq xmm0, rax"
        "movq xmm1, rax"
        "movq xmm2, rax"
        "movq xmm3, rax"
        "movq xmm4, rax"
        "movq xmm5, rax"
        "movq xmm6, rax"
        "movq xmm7, rax"
        "movq xmm8, rax"
        "movq xmm9, rax"
        "movq xmm10, rax"
        "movq xmm11, rax"
        "movq xmm12, rax"
        "movq xmm13, rax"
        "movq xmm14, rax"
        "movq xmm15, rax"
        "lea eax, [rsi+7]"
        "mov rsi, rcx"
        "ret"
    }
    #[cfg(target_arch = "aarch64")]
    hand! {
        CIG_NATIVE_TEST_LOSING, CIG_NATIVE_TEST_LOSING_END:
        "add w9, w1, #7"
        "movz x0, #0xFFEE"
        "movk x0, #0xD0C0, lsl #16"
        "movk x0, #0xBE5E, lsl #32"
        "movk x0, #0xC10B, lsl #48"
        "mov x1, x0"
        "mov x2, x0"
        "mov x3, x0"
        "mov x4, x0"
        "mov x5, x0"
        "mov x6, x0"
        "mov x7, x0"
        "mov x8, x0"
        "mov x10, x0"
        "mov x11, x0"
        "mov x12, x0"
        "mov x13, x0"
        "mov x14, x0"
        "mov x15, x0"
        "mov x16, x0"
        "mov x17, x0"
        "dup v0.2d, x0"
        "dup v1.2d, x0"
        "dup v2.2d, x0"
        "dup v3.2d, x0"
        "dup v4.2d, x0"
        "dup v5.2d, x0"
        "dup v6.2d, x0"
        "dup v7.2d, x0"
        "dup v16.2d, x0"
        "dup v17.2d, x0"
        "dup v18.2d, x0"
        "dup v19.2d, x0"
        "dup v20.2d, x0"
        "dup v21.2d, x0"
        "dup v22.2d, x0"
        "dup v23.2d, x0"
        "dup v24.2d, x0"
        "dup v25.2d, x0"
        "dup v26.2d, x0"
        "dup v27.2d, x0"
        "dup v28.2d, x0"
        "dup v29.2d, x0"
        "dup v30.2d, x0"
        "dup v31.2d, x0"
        "mov v8.d[1], x0"
        "mov v9.d[1], x0"
        "mov v10.d[1], x0"
        "mov v11.d[1], x0"
        "mov v12.d[1], x0"
        "mov v13.d[1], x0"
        "mov v14.d[1], x0"
        "mov v15.d[1], x0"
        "mov x0, x9"
        "ret"
    }
    #[cfg(target_arch = "x86_64")]
    hand! {
        CIG_NATIVE_TEST_WIDEST, CIG_NATIVE_TEST_WIDEST_END:
        "mov rax, [rsi]"
        "lea rax, [rax+rax*2]"
        "add rax, [rsi+8]"
        "lea rax, [rax+rax*2]"
        "add rax, [rsi+16]"
        "lea rax, [rax+rax*2]"
        "add rax, [rsi+24]"
        "lea rax, [rax+rax*2]"
        "add rax, [rsi+32]"
        "lea rax, [rax+rax*2]"
        "add rax, [rsi+40]"
        "lea rax, [rax+rax*2]"
        "add rax, [rsi+48]"
        "lea rax, [rax+rax*2]"
        "add rax, [rsi+56]"
        "add rax, [rdi]"
        "mov [rdx], rax"
        "mov [rdi+24], rax"
        "mov dword ptr [rdi+16], 8"
        "mov eax, 0x89ABCDEF"
        "ret"
    }
    #[cfg(target_arch = "aarch64")]
    hand! {
        CIG_NATIVE_TEST_WIDEST, CIG_NATIVE_TEST_WIDEST_END:
        "ldr x8, [x1]"
        "add x8, x8, x8, lsl #1"
        "ldr x9, [x1, #8]"
        "add x8, x8, x9"
        "add x8, x8, x8, lsl #1"
        "ldr x9, [x1, #16]"
        "add x8, x8, x9"
        "add x8, x8, x8, lsl #1"
        "ldr x9, [x1, #24]"
        "add x8, x8, x9"
        "add x8, x8, x8, lsl #1"
        "ldr x9, [x1, #32]"
        "add x8, x8, x9"
        "add x8, x8, x8, lsl #1"
        "ldr x9, [x1, #40]"
        "add x8, x8, x9"
        "add x8, x8, x8, lsl #1"
        "ldr x9, [x1, #48]"
        "add x8, x8, x9"
        "add x8, x8, x8, lsl #1"
        "ldr x9, [x1, #56]"
        "add x8, x8, x9"
        "ldr x9, [x0]"
        "add x8, x8, x9"
        "str x8, [x2]"
        "str x8, [x0, #24]"
        "movz w9, #8"
        "str w9, [x0, #16]"
        "movz w0, #0xCDEF"
        "movk w0, #0x89AB, lsl #16"
        "ret"
    }
    #[cfg(target_arch = "x86_64")]
    hand! {
        CIG_NATIVE_TEST_ASKING, CIG_NATIVE_TEST_ASKING_END:
        "push rbp"
        "mov rbp, rsp"
        "sub rsp, 16"
        "mov [rbp-8], rdi"
        "mov [rbp-12], esi"
        "mov rax, [rdi+48]"
        "lea edx, [rsi+1]"
        "lea ecx, [rsi+2]"
        "call qword ptr [rax+24]"
        "mov rdi, [rbp-8]"
        "mov esi, eax"
        "mov rdx, [rdi+24]"
        "mov rax, [rdi+48]"
        "call qword ptr [rax+64]"
        "mov rdi, [rbp-8]"
        "mov esi, eax"
        "mov edx, [rbp-12]"
        "mov rax, [rdi+48]"
        "call qword ptr [rax]"
        "mov rsp, rbp"
        "pop rbp"
        "ret"
    }
    #[cfg(target_arch = "aarch64")]
    hand! {
        CIG_NATIVE_TEST_ASKING, CIG_NATIVE_TEST_ASKING_END:
        "stp x29, x30, [sp, #-32]!"
        "mov x29, sp"
        "str x0, [sp, #16]"
        "str w1, [sp, #24]"
        "ldr x8, [x0, #48]"
        "ldr x8, [x8, #24]"
        "add w2, w1, #1"
        "add w3, w1, #2"
        "blr x8"
        "mov w1, w0"
        "ldr x0, [sp, #16]"
        "ldr x2, [x0, #24]"
        "ldr x8, [x0, #48]"
        "ldr x8, [x8, #64]"
        "blr x8"
        "mov w1, w0"
        "ldr x0, [sp, #16]"
        "ldr w2, [sp, #24]"
        "ldr x8, [x0, #48]"
        "ldr x8, [x8]"
        "blr x8"
        "ldp x29, x30, [sp], #32"
        "ret"
    }
    #[cfg(target_arch = "x86_64")]
    hand! {
        CIG_NATIVE_TEST_FAULTING, CIG_NATIVE_TEST_FAULTING_END:
        "push rbp"
        "mov rbp, rsp"
        "xor eax, eax"
        "mov eax, [rax]"
        "pop rbp"
        "ret"
    }
    #[cfg(target_arch = "aarch64")]
    hand! {
        CIG_NATIVE_TEST_FAULTING, CIG_NATIVE_TEST_FAULTING_END:
        "stp x29, x30, [sp, #-16]!"
        "mov x29, sp"
        "movz x8, #0"
        "ldr w0, [x8]"
        "ldp x29, x30, [sp], #16"
        "ret"
    }

    /// The code between two names of [`hand!`], where the linker put it.
    fn linked(start: &'static [u8; 0], end: &'static [u8; 0]) -> &'static [u8] {
        let (from, to) = (start.as_ptr(), end.as_ptr());
        // SAFETY: the two names stand before and after one run of
        // instructions the assembler put into this program's code. A
        // program's code is mapped readable for as long as the program
        // runs, and nothing writes it.
        unsafe { core::slice::from_raw_parts(from, to as usize - from as usize) }
    }

    /// The fixture's losing body, as this program was linked with it.
    fn losing() -> &'static [u8] {
        linked(&CIG_NATIVE_TEST_LOSING, &CIG_NATIVE_TEST_LOSING_END)
    }

    /// The fixture's widest entry, as this program was linked with it.
    fn widest() -> &'static [u8] {
        linked(&CIG_NATIVE_TEST_WIDEST, &CIG_NATIVE_TEST_WIDEST_END)
    }

    /// The fixture's asking body, as this program was linked with it.
    fn asking() -> &'static [u8] {
        linked(&CIG_NATIVE_TEST_ASKING, &CIG_NATIVE_TEST_ASKING_END)
    }

    /// The fixture's bytes are the ones this target's assembler gives
    /// for the instructions written out above: the processor the tests
    /// run on reads its own, and the build for the other processor
    /// holds the other's.
    #[test]
    fn the_fixtures_code_is_what_the_assembler_gives_for_it() {
        let arch = Arch::host().expect("x86-64 or aarch64");
        assert_eq!(losing(), fixture::losing_body(arch), "the losing body");
        assert_eq!(widest(), fixture::widest_entry(arch), "the widest entry");
        assert_eq!(asking(), fixture::asking_body(arch), "the asking body");
        assert_eq!(
            linked(&CIG_NATIVE_TEST_FAULTING, &CIG_NATIVE_TEST_FAULTING_END),
            fixture::faulting_body(arch),
            "the faulting body"
        );
    }

    /// What a helper was asked, as [`Told`] writes it down.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum Asked {
        /// `push`, with its three registers.
        Push(u32, u32, u32),
        /// `take`, with its register and the value that lay at the
        /// address it was given.
        Take(u32, u64),
        /// `run`, with its two pcs.
        Run(u32, u32),
    }

    /// A host that writes down what it is asked. `push` and `take`
    /// answer that they did it; `run` answers the stop it was told to,
    /// or panics; nothing else is to be asked of it.
    pub(crate) struct Told {
        pub(crate) asked: Vec<Asked>,
        run: Stop,
        panics: bool,
    }

    impl Told {
        /// A host whose `run` answers `run`.
        pub(crate) fn answering(run: Stop) -> Told {
            Told {
                asked: Vec::new(),
                run,
                panics: false,
            }
        }

        /// A host whose `run` panics.
        pub(crate) fn panicking() -> Told {
            Told {
                panics: true,
                ..Told::answering(Stop::At(0))
            }
        }
    }

    impl Host for Told {
        type Value = u64;
        fn run(&mut self, _ctx: &mut Context, from: u32, to: u32) -> Stop {
            self.asked.push(Asked::Run(from, to));
            if self.panics {
                panic!("the host's run gave way");
            }
            self.run
        }
        fn list(&mut self, _ctx: &mut Context, _reg: u32) -> bool {
            unreachable!("list is not asked for")
        }
        fn again(&mut self, _ctx: &mut Context, _pc: u32) -> Stop {
            unreachable!("again is not asked for")
        }
        fn push(&mut self, _ctx: &mut Context, list: u32, value: u32, dst: u32) -> bool {
            self.asked.push(Asked::Push(list, value, dst));
            true
        }
        fn copy(&mut self, _ctx: &mut Context, _dst: u32, _src: u32) -> bool {
            unreachable!("copy is not asked for")
        }
        fn clear(&mut self, _ctx: &mut Context, _reg: u32) -> bool {
            unreachable!("clear is not asked for")
        }
        fn fields(&mut self, _ctx: &mut Context, _reg: u32) -> bool {
            unreachable!("fields is not asked for")
        }
        fn quick(&mut self, _ctx: &mut Context, _pc: u32) -> u32 {
            unreachable!("quick is not asked for")
        }
        fn take(&mut self, _ctx: &mut Context, dst: u32, value: u64) -> bool {
            self.asked.push(Asked::Take(dst, value));
            true
        }
        fn look(&mut self, _ctx: &mut Context, _value: &u64) -> Item {
            unreachable!("look is not asked for")
        }
        fn captured(&mut self, _up: u32) -> *const u64 {
            unreachable!("captured is not asked for")
        }
        fn step_in(&mut self, _ctx: &mut Context, _pc: u32) -> bool {
            unreachable!("step_in is not asked for")
        }
        fn step_out(&mut self, _ctx: &mut Context) {
            unreachable!("step_out is not asked for")
        }
        fn quick_in(&mut self, _ctx: &mut Context, _pc: u32) -> u32 {
            unreachable!("quick_in is not asked for")
        }
        fn which(&mut self, _reg: u32) -> u32 {
            unreachable!("which is not asked for")
        }
        fn captured_in(&mut self, _reg: u32, _up: u32) -> *const u64 {
            unreachable!("captured_in is not asked for")
        }
    }

    /// The losing body writes what it says it writes, and nothing a
    /// function has to keep: it is called from assembly, with its two
    /// arguments where System V has them, and every register is read
    /// back after it.
    #[cfg(target_arch = "x86_64")]
    #[test]
    fn a_losing_body_writes_every_register_the_convention_lets_it_lose() {
        let mut ctx = Context::new(100, 10);
        let kept: [u64; 4] = core::array::from_fn(|i| 0x0101_0101_0101_0101 * (i as u64 + 1));
        let mut held = [0u64; 4];
        let (rax, rcx, rdx, rsi, rdi, r8, r9, r10, r11): (
            u64,
            u64,
            u64,
            u64,
            u64,
            u64,
            u64,
            u64,
            u64,
        );
        let mut float = [0u64; 16];
        // SAFETY: the code is the fixture's losing body (the test above
        // holds it to that): a function of the body signature, here
        // called as System V calls one, on an aligned stack. It reads
        // its second argument, writes the registers named below as
        // outputs and no memory, and returns.
        unsafe {
            core::arch::asm!(
                "call rax",
                inout("rax") losing().as_ptr() => rax,
                inout("rdi") &mut ctx as *mut Context => rdi,
                inout("rsi") 35u64 => rsi,
                out("rcx") rcx,
                out("rdx") rdx,
                out("r8") r8,
                out("r9") r9,
                out("r10") r10,
                out("r11") r11,
                out("xmm0") float[0],
                out("xmm1") float[1],
                out("xmm2") float[2],
                out("xmm3") float[3],
                out("xmm4") float[4],
                out("xmm5") float[5],
                out("xmm6") float[6],
                out("xmm7") float[7],
                out("xmm8") float[8],
                out("xmm9") float[9],
                out("xmm10") float[10],
                out("xmm11") float[11],
                out("xmm12") float[12],
                out("xmm13") float[13],
                out("xmm14") float[14],
                out("xmm15") float[15],
                inout("r12") kept[0] => held[0],
                inout("r13") kept[1] => held[1],
                inout("r14") kept[2] => held[2],
                inout("r15") kept[3] => held[3],
            );
        }
        assert_eq!(rax, u64::from(35 + fixture::LOSING_ADDS), "the stop's bits");
        for (name, value) in [
            ("rcx", rcx),
            ("rdx", rdx),
            ("rsi", rsi),
            ("rdi", rdi),
            ("r8", r8),
            ("r9", r9),
            ("r10", r10),
            ("r11", r11),
        ] {
            assert_eq!(value, fixture::LOST, "{name}");
        }
        for (i, low) in float.iter().enumerate() {
            assert_eq!(*low, fixture::LOST, "xmm{i}");
        }
        assert_eq!(held, kept, "r12 to r15");
        assert_eq!(ctx, Context::new(100, 10), "it reads and writes no memory");
    }

    /// The same on aarch64: x0 to x17 and the float registers, of which
    /// v8 to v15 keep their low half.
    #[cfg(target_arch = "aarch64")]
    #[test]
    fn a_losing_body_writes_every_register_the_convention_lets_it_lose() {
        use core::arch::aarch64::uint64x2_t;
        // SAFETY: two 64-bit words and one register of 128 bits are the
        // same sixteen bytes, and every bit pattern is a value of each.
        let whole = |low: u64, high: u64| unsafe {
            core::mem::transmute::<[u64; 2], uint64x2_t>([low, high])
        };
        // SAFETY: as above, the other way.
        let halves = |v: uint64x2_t| unsafe { core::mem::transmute::<uint64x2_t, [u64; 2]>(v) };
        let mut ctx = Context::new(100, 10);
        let kept: [u64; 9] = core::array::from_fn(|i| 0x0101_0101_0101_0101 * (i as u64 + 1));
        let mut held = [0u64; 9];
        let low: [u64; 8] = core::array::from_fn(|i| 0x1010_1010_1010_1010 * (i as u64 + 1));
        let mut x = [0u64; 18];
        let mut v = [whole(0, 0); 32];
        // SAFETY: the code is the fixture's losing body (the test above
        // holds it to that): a function of the body signature, called
        // as AAPCS64 calls one. It reads its second argument, writes the
        // registers named below as outputs and no memory, and returns.
        unsafe {
            core::arch::asm!(
                "blr x8",
                inout("x8") losing().as_ptr() => x[8],
                inout("x0") &mut ctx as *mut Context => x[0],
                inout("x1") 35u64 => x[1],
                out("x2") x[2],
                out("x3") x[3],
                out("x4") x[4],
                out("x5") x[5],
                out("x6") x[6],
                out("x7") x[7],
                out("x9") x[9],
                out("x10") x[10],
                out("x11") x[11],
                out("x12") x[12],
                out("x13") x[13],
                out("x14") x[14],
                out("x15") x[15],
                out("x16") x[16],
                out("x17") x[17],
                out("v0") v[0],
                out("v1") v[1],
                out("v2") v[2],
                out("v3") v[3],
                out("v4") v[4],
                out("v5") v[5],
                out("v6") v[6],
                out("v7") v[7],
                out("v16") v[16],
                out("v17") v[17],
                out("v18") v[18],
                out("v19") v[19],
                out("v20") v[20],
                out("v21") v[21],
                out("v22") v[22],
                out("v23") v[23],
                out("v24") v[24],
                out("v25") v[25],
                out("v26") v[26],
                out("v27") v[27],
                out("v28") v[28],
                out("v29") v[29],
                out("v30") v[30],
                out("v31") v[31],
                inout("v8") whole(low[0], !low[0]) => v[8],
                inout("v9") whole(low[1], !low[1]) => v[9],
                inout("v10") whole(low[2], !low[2]) => v[10],
                inout("v11") whole(low[3], !low[3]) => v[11],
                inout("v12") whole(low[4], !low[4]) => v[12],
                inout("v13") whole(low[5], !low[5]) => v[13],
                inout("v14") whole(low[6], !low[6]) => v[14],
                inout("v15") whole(low[7], !low[7]) => v[15],
                inout("x20") kept[0] => held[0],
                inout("x21") kept[1] => held[1],
                inout("x22") kept[2] => held[2],
                inout("x23") kept[3] => held[3],
                inout("x24") kept[4] => held[4],
                inout("x25") kept[5] => held[5],
                inout("x26") kept[6] => held[6],
                inout("x27") kept[7] => held[7],
                inout("x28") kept[8] => held[8],
                out("lr") _,
            );
        }
        let stop = u64::from(35 + fixture::LOSING_ADDS);
        assert_eq!(
            (x[0], x[9]),
            (stop, stop),
            "the stop's bits, and where they waited"
        );
        for (i, value) in x.iter().enumerate() {
            if i != 0 && i != 9 {
                assert_eq!(*value, fixture::LOST, "x{i}");
            }
        }
        for (i, value) in v.iter().enumerate() {
            let want = match i {
                8..=15 => [low[i - 8], fixture::LOST],
                _ => [fixture::LOST; 2],
            };
            assert_eq!(halves(*value), want, "v{i}");
        }
        assert_eq!(held, kept, "x20 to x28");
        assert_eq!(ctx, Context::new(100, 10), "it reads and writes no memory");
    }

    thread_local! {
        /// The resume index [`enters`] enters the losing body at.
        static AT: Cell<u32> = const { Cell::new(0) };
    }

    /// Enter the losing body as the loader enters a body, and give its
    /// stop's bits back: a function of the system's own convention that
    /// takes nothing, which is what assembly can call on every system.
    extern "system" fn enters() -> u64 {
        let mut ctx = Context::new(100, 10);
        let mut host = Told::answering(Stop::At(0));
        // SAFETY: the code is the fixture's losing body, a function of
        // the body signature that has every resume index, in this
        // program's own code.
        let stop = unsafe { enter_at(losing().as_ptr(), AT.get(), &mut ctx, &mut host) };
        stop.bits()
    }

    /// Rust enters a body that loses every register the convention lets
    /// it, and what the system's own convention says a function keeps is
    /// kept all the same: on Windows that is `rsi`, `rdi` and `xmm6` to
    /// `xmm15` besides what System V keeps, and the Rust function that
    /// calls the body is who saves them. Each holds a value of its own
    /// before the call, and the call is made from assembly so that it is
    /// these registers that hold them.
    #[cfg(target_arch = "x86_64")]
    #[test]
    fn what_the_system_keeps_is_kept_over_a_body_that_loses_all_it_may() {
        const NAMES: [&str; 16] = [
            "rsi", "rdi", "r12", "r13", "r14", "r15", "xmm6", "xmm7", "xmm8", "xmm9", "xmm10",
            "xmm11", "xmm12", "xmm13", "xmm14", "xmm15",
        ];
        let live: [u64; 16] = core::array::from_fn(|i| 0x0101_0101_0101_0101 * (i as u64 + 1));
        let mut after = [0u64; 16];
        let bits: u64;
        AT.set(35);
        // SAFETY: a call of `enters`, which takes nothing, as the system
        // calls a function: on an aligned stack, with the 32 bytes
        // Windows has a caller leave free above the return address. What
        // the system's convention lets a function lose is given as lost,
        // and the registers read back are named.
        unsafe {
            core::arch::asm!(
                "sub rsp, 32",
                "call {enters}",
                "add rsp, 32",
                enters = sym enters,
                inout("rsi") live[0] => after[0],
                inout("rdi") live[1] => after[1],
                inout("r12") live[2] => after[2],
                inout("r13") live[3] => after[3],
                inout("r14") live[4] => after[4],
                inout("r15") live[5] => after[5],
                inout("xmm6") live[6] => after[6],
                inout("xmm7") live[7] => after[7],
                inout("xmm8") live[8] => after[8],
                inout("xmm9") live[9] => after[9],
                inout("xmm10") live[10] => after[10],
                inout("xmm11") live[11] => after[11],
                inout("xmm12") live[12] => after[12],
                inout("xmm13") live[13] => after[13],
                inout("xmm14") live[14] => after[14],
                inout("xmm15") live[15] => after[15],
                out("rax") bits,
                clobber_abi("system"),
            );
        }
        assert_eq!(
            Stop::from_bits(bits),
            Some(Stop::At(35 + fixture::LOSING_ADDS)),
            "the body ran"
        );
        // Windows keeps all sixteen; System V the four of them it does
        // not let a function lose.
        let kept = if cfg!(windows) { 0..16 } else { 2..6 };
        for i in kept {
            assert_eq!(after[i], live[i], "{}", NAMES[i]);
        }
    }

    /// The same on aarch64, where the three systems keep the same: x20
    /// to x28 here (x19 is the compiler's, x29 the frame's) and the low
    /// half of v8 to v15, whose high half the body writes.
    #[cfg(target_arch = "aarch64")]
    #[test]
    fn what_the_system_keeps_is_kept_over_a_body_that_loses_all_it_may() {
        let live: [u64; 17] = core::array::from_fn(|i| 0x0101_0101_0101_0101 * (i as u64 + 1));
        let mut after = [0u64; 17];
        let bits: u64;
        AT.set(35);
        // SAFETY: a call of `enters`, which takes nothing, as the system
        // calls a function. What its convention lets a function lose is
        // given as lost, and the registers read back are named.
        unsafe {
            core::arch::asm!(
                "bl {enters}",
                enters = sym enters,
                inout("x20") live[0] => after[0],
                inout("x21") live[1] => after[1],
                inout("x22") live[2] => after[2],
                inout("x23") live[3] => after[3],
                inout("x24") live[4] => after[4],
                inout("x25") live[5] => after[5],
                inout("x26") live[6] => after[6],
                inout("x27") live[7] => after[7],
                inout("x28") live[8] => after[8],
                inout("v8") live[9] => after[9],
                inout("v9") live[10] => after[10],
                inout("v10") live[11] => after[11],
                inout("v11") live[12] => after[12],
                inout("v12") live[13] => after[13],
                inout("v13") live[14] => after[14],
                inout("v14") live[15] => after[15],
                inout("v15") live[16] => after[16],
                out("x0") bits,
                clobber_abi("system"),
            );
        }
        assert_eq!(
            Stop::from_bits(bits),
            Some(Stop::At(35 + fixture::LOSING_ADDS)),
            "the body ran"
        );
        assert_eq!(after, live, "x20 to x28, and d8 to d15");
    }

    /// An entry takes the most the boundary has into it: the context,
    /// eight argument slots and a result slot, each used, and 32 bits of
    /// status back with a bit set in every byte.
    #[test]
    fn the_widest_entry_takes_eight_slots_and_gives_all_its_bits_back() {
        let args: [u64; fixture::WIDEST_SLOTS] = [
            0x8000_0000_0000_0001,
            0xFFFF_FFFF_FFFF_FFFF,
            3,
            0x0123_4567_89AB_CDEF,
            0,
            0xFEDC_BA98_7654_3210,
            7,
            0x7FFF_FFFF_FFFF_FFFF,
        ];
        let mut ctx = Context::new(1_000_000_007, 10);
        ctx.site = 99;
        let sum = fixture::widest_result(&args, 1_000_000_007);
        // SAFETY: the code is the fixture's widest entry: a function of
        // the entry convention that reads eight slots and the context,
        // writes the result slot and the context, and returns.
        let answer = unsafe { call_at(widest().as_ptr(), &mut ctx, &args) };
        assert_eq!(answer, (fixture::WIDEST_STATUS, sum));
        let mut want = Context::new(1_000_000_007, 10);
        want.site = 8;
        want.left = sum;
        assert_eq!(ctx, want, "the slots it read, and the sum again");
        // A slot counts by its place: two exchanged give another sum.
        let mut exchanged = args;
        exchanged.swap(2, 6);
        // SAFETY: as above.
        let other = unsafe { call_at(widest().as_ptr(), &mut ctx, &exchanged) };
        assert_eq!(other.1, fixture::widest_result(&exchanged, 1_000_000_007));
        assert_ne!(other.1, sum);
    }

    /// A body asks the helpers with the most the boundary has out of
    /// native code: four arguments (`push`), an address of 64 bits
    /// (`take`), and 64 bits back (`run`), which it returns. The Rust
    /// function that enters it holds floats and integers over the call.
    #[test]
    fn a_body_asks_the_helpers_with_the_most_they_take_and_give() {
        use std::hint::black_box;
        let value: Box<u64> = Box::new(0x1122_3344_5566_7788);
        let mut host = Told::answering(Stop::Raised(0x89AB_CDEF));
        let mut ctx = Context::new(100, 10);
        ctx.left = &*value as *const u64 as u64;
        let at = black_box(0x7654_3210u32);
        let (a, b, c, d) = (
            black_box(1.5f64),
            black_box(2.25f64),
            black_box(-3.5f64),
            black_box(4.75f64),
        );
        let (e, f, g, h) = (
            black_box(5.5f64),
            black_box(-6.25f64),
            black_box(7.5f64),
            black_box(8.125f64),
        );
        let (i, j, k, l) = (
            black_box(11u64),
            black_box(13u64),
            black_box(17u64),
            black_box(19u64),
        );
        // SAFETY: the code is the fixture's asking body: a function of
        // the body signature that has every resume index, calls three
        // helpers through the context's table and returns what the last
        // gave. The context's `left` is the address of a value of this
        // host's, which lives until the end of the test.
        let stop = unsafe { enter_at(asking().as_ptr(), at, &mut ctx, &mut host) };
        assert_eq!(
            stop,
            Stop::Raised(0x89AB_CDEF),
            "all 64 bits of `run`'s answer"
        );
        assert_eq!(
            host.asked,
            [
                Asked::Push(at, at + 1, at + 2),
                Asked::Take(1, 0x1122_3344_5566_7788),
                Asked::Run(1, at),
            ]
        );
        assert_eq!(
            black_box(a + 2.0 * b + 4.0 * c + 8.0 * d + 16.0 * e + 32.0 * f + 64.0 * g + 128.0 * h),
            1.5 + 4.5 - 14.0 + 38.0 + 88.0 - 200.0 + 480.0 + 1040.0
        );
        assert_eq!(black_box(i + 3 * j + 9 * k + 27 * l), 11 + 39 + 153 + 513);
        assert!(ctx.helpers.is_null() && ctx.host.is_null());
    }

    /// A panic in a helper is caught in the glue, with the body's frame
    /// between it and the function that entered the body; the body is
    /// told that the helper raised and returns, and the panic goes on
    /// from there. No frame of native code is walked for it.
    #[test]
    fn a_panic_in_a_helper_is_resumed_once_the_body_has_returned() {
        let value: Box<u64> = Box::new(5);
        let mut host = Told::panicking();
        let mut ctx = Context::new(100, 10);
        ctx.left = &*value as *const u64 as u64;
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // SAFETY: as in the test above.
            unsafe { enter_at(asking().as_ptr(), 4, &mut ctx, &mut host) }
        }));
        let payload = caught.expect_err("the panic was resumed");
        assert_eq!(
            payload.downcast_ref::<&'static str>().copied(),
            Some("the host's run gave way")
        );
        assert_eq!(
            host.asked,
            [Asked::Push(4, 5, 6), Asked::Take(1, 5), Asked::Run(1, 4)],
            "the body ran to its last helper"
        );
        assert!(ctx.helpers.is_null() && ctx.host.is_null());
        // No entry after it looks for one.
        assert!(!glue::has_a_panic());
    }
}

// ----- code that lies in no file -----------------------------------------

/// Where no system's way to it is written, there is no mapping of
/// checked bytes either.
#[cfg(not(any(
    all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ),
    all(windows, target_arch = "x86_64"),
    all(
        target_os = "macos",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )
)))]
#[test]
fn checked_bytes_are_not_mapped_where_no_way_to_it_is_written() {
    assert!(matches!(
        Mapped::of_bytes(&[0xC3; 64]),
        Err(MapError::Unsupported)
    ));
    assert!(matches!(Mapped::of_bytes(&[]), Err(MapError::Unsupported)));
}

// `Mapped::of_bytes` on each system that has a way to it: Linux's sealed
// memory file, Windows' section of the page file, macOS's anonymous
// memory. The same tests for all three, of the fixture's code.
#[cfg(any(
    all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ),
    all(windows, target_arch = "x86_64"),
    all(
        target_os = "macos",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )
))]
mod in_no_file {
    use super::convention::{Asked, Told};
    use super::*;
    use crate::fixture;
    use crate::format::{Body, Entry, Rule, Section, Ty};
    use crate::Stop;

    /// A section of the fixture's code for this processor, as bytes,
    /// with its tables: an entry that adds 41 to its argument, and the
    /// asking body after it.
    fn section() -> (Vec<u8>, Tables) {
        let arch = Arch::host().expect("x86-64 or aarch64");
        let (entry, asking) = (fixture::adding_entry(arch, 41), fixture::asking_body(arch));
        let section = Section {
            arch,
            module: [9; 32],
            code: [&entry[..], &asking].concat(),
            entries: vec![Entry {
                func: 1,
                offset: 0,
                args: vec![Ty::Int],
                ret: Ty::Int,
            }],
            sites: vec![],
            bodies: vec![Body {
                func: 1,
                offset: entry.len() as u32,
                resumes: vec![0, 1, 5],
                calls: vec![],
            }],
            rule: Rule::Loops,
        };
        let body = section.to_bytes().expect("a section");
        let tables = Tables::parse(&body).expect("its tables");
        (body, tables)
    }

    /// The code mapped, or `None` where this system refused it: then
    /// what it said is the system's error, and a run would go on with
    /// its bytecode. Linux's way is measured, and a refusal there fails.
    fn mapped(code: &[u8]) -> Option<Mapped> {
        match Mapped::of_bytes(code) {
            Ok(mapped) => Some(mapped),
            Err(e @ MapError::Refused(_)) if !cfg!(target_os = "linux") => {
                assert!(std::error::Error::source(&e).is_some());
                assert!(e
                    .to_string()
                    .starts_with("the system refused the mapping: "));
                eprintln!("this system refused: {e}");
                None
            }
            Err(e) => panic!("{e}"),
        }
    }

    #[test]
    fn checked_bytes_are_mapped_armed_and_run() {
        let (body, tables) = section();
        let code = &body[..tables.code_len as usize];
        let Some(mapped) = mapped(code) else {
            return;
        };
        assert_eq!((mapped.len(), mapped.is_empty()), (code.len(), false));
        // What Windows and macOS are to refuse of the mapping from now
        // on: every way of making it writable again.
        #[cfg(not(target_os = "linux"))]
        assert_eq!(mapped.inner.changed(), Vec::<&str>::new());
        // SAFETY: the mapping is of memory nothing can write; the code
        // is the fixture's: an entry of the entry convention that reads
        // one slot, and a body of the body signature that has every
        // resume index and calls three helpers through the context's
        // table.
        let armed = unsafe { mapped.arm(code, &tables) }.expect("armed");
        assert_eq!((armed.len(), armed.bodies()), (1, 1));
        let mut ctx = Context::new(100, 10);
        assert_eq!(armed.call(0, &mut ctx, &[1]), Some((0, 42)));
        assert_eq!(armed.call(0, &mut ctx, &[u64::MAX]), Some((0, 40)));
        assert_eq!(armed.call(0, &mut ctx, &[]), None);

        let value: Box<u64> = Box::new(0x1122_3344_5566_7788);
        let mut host = Told::answering(Stop::Raised(0x89AB_CDEF));
        ctx.left = &*value as *const u64 as u64;
        assert_eq!(
            armed.enter(0, 2, &mut ctx, &mut host),
            Some(Stop::Raised(0x89AB_CDEF))
        );
        assert_eq!(
            host.asked,
            [
                Asked::Push(2, 3, 4),
                Asked::Take(1, 0x1122_3344_5566_7788),
                Asked::Run(1, 2),
            ]
        );
        assert_eq!(armed.enter(0, 3, &mut ctx, &mut host), None);

        // A panic in a helper under the body's frame, of which Windows
        // was told by the record `arm` registered.
        let mut host = Told::panicking();
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            armed.enter(0, 0, &mut ctx, &mut host)
        }));
        let payload = caught.expect_err("the panic was resumed");
        assert_eq!(
            payload.downcast_ref::<&'static str>().copied(),
            Some("the host's run gave way")
        );
        assert!(ctx.helpers.is_null() && ctx.host.is_null());
    }

    #[test]
    fn checked_bytes_are_compared_with_what_was_mapped() {
        let (body, tables) = section();
        let code = &body[..tables.code_len as usize];
        for at in [0, code.len() / 2, code.len() - 1] {
            let Some(mapped) = mapped(code) else {
                return;
            };
            let mut other = code.to_vec();
            other[at] ^= 0x40;
            // SAFETY: as above; and it is refused before anything could
            // be called.
            match unsafe { mapped.arm(&other, &tables) } {
                Err(MapError::Mismatch(what)) => {
                    assert_eq!(what, "the mapping does not hold the code that was read")
                }
                Err(e) => panic!("refused with `{e}`"),
                Ok(_) => panic!("armed with a byte that is not the mapping's"),
            }
        }
        // Two mappings of the same bytes are two, and each runs.
        let (Some(one), Some(two)) = (mapped(code), mapped(code)) else {
            return;
        };
        for mapped in [one, two] {
            // SAFETY: as above.
            let armed = unsafe { mapped.arm(code, &tables) }.expect("armed");
            let mut ctx = Context::new(100, 10);
            assert_eq!(armed.call(0, &mut ctx, &[1]), Some((0, 42)));
        }
    }

    #[test]
    fn no_bytes_are_nothing_to_map() {
        assert!(matches!(Mapped::of_bytes(&[]), Err(MapError::Empty)));
    }

    /// More than a page, and more than the 64 KiB Windows gives a view
    /// in: the fixture's stopping body 40,000 times over.
    #[test]
    fn code_of_many_pages_is_mapped_whole() {
        let arch = Arch::host().expect("x86-64 or aarch64");
        let stop = match arch {
            Arch::X86_64 => vec![0xB8, 0, 0, 0, 0, 0xC3],
            Arch::Aarch64 => vec![0x00, 0x00, 0x80, 0xD2, 0xC0, 0x03, 0x5F, 0xD6],
        };
        let each = stop.len() as u32;
        let funcs = 40_000u32;
        let section = Section {
            arch,
            module: [9; 32],
            code: stop.repeat(funcs as usize),
            entries: vec![],
            sites: vec![],
            bodies: (0..funcs)
                .map(|func| Body {
                    func,
                    offset: func * each,
                    resumes: vec![0],
                    calls: vec![],
                })
                .collect(),
            rule: Rule::Loops,
        };
        let body = section.to_bytes().expect("a section");
        let tables = Tables::parse(&body).expect("its tables");
        let code = &body[..tables.code_len as usize];
        assert!(code.len() > 3 * 65_536);
        let Some(mapped) = mapped(code) else {
            return;
        };
        // SAFETY: memory nothing can write; each body is a function of
        // the body signature that returns a stop's bits at once.
        let armed = unsafe { mapped.arm(code, &tables) }.expect("armed");
        let mut host = Told::answering(Stop::At(0));
        let mut ctx = Context::new(100, 10);
        for body in [0usize, 1, 20_000, 39_999] {
            assert_eq!(
                armed.enter(body, 0, &mut ctx, &mut host),
                Some(Stop::At(0)),
                "body {body}"
            );
        }
        assert!(host.asked.is_empty());
    }
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
pub(crate) mod on_linux {
    use super::*;
    use crate::block;
    use crate::fixture::{counting_section, entry_section, leaving_section, stopping_section};
    use crate::format::{op, Body, Entry, Exit, Rule, Section, Site, Ty};
    use crate::frames::{HERE, NEW};
    use crate::{layout, Host, Stop};

    // Three entries of the entry convention, `EntryFn`
    // (`fn(ctx: *mut Context, args: *const u64, ret: *mut u64) -> u32`):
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

    // Two bodies of the body signature, `BodyFn`
    // (`fn(ctx: *mut Context, at: u32) -> u64`):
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
        // Of a function that is called with one argument or two: an int made of their words
        // and tags, or nothing done where the first is 99.
        pub const GIVES: &[u8] = &[
            0x4C, 0x89, 0xC2,                   // mov rdx, r8            ; the first word
            0x4C, 0x89, 0xC8,                   // mov rax, r9            ; the second
            0x48, 0xC1, 0xE0, 0x08,             // shl rax, 8
            0x48, 0x01, 0xC2,                   // add rdx, rax
            0x0F, 0xB7, 0x01,                   // movzx eax, word [rcx]  ; their tags, in the record
            0x48, 0xC1, 0xE0, 0x10,             // shl rax, 16
            0x48, 0x01, 0xC2,                   // add rdx, rax
            0x48, 0xC7, 0xC0, 0xF2, 0xFF, 0xFF, 0xFF, // mov rax, -14     ; RETURNED + INT
            0x49, 0x83, 0xF8, 0x63,             // cmp r8, 99
            0x75, 0x07,                         // jne past the next
            0x48, 0xC7, 0xC0, 0xEF, 0xFF, 0xFF, 0xFF, // mov rax, -17     ; REFUSED
            0xC3,                               // ret
        ];
        // Calls ctx.helpers->run(ctx, 10, 20), and returns 1 whatever comes of it.
        pub const ASKS: &[u8] = &[
            0x55,                               // push rbp
            0x48, 0x89, 0xE5,                   // mov rbp, rsp
            0x48, 0x8B, 0x47, 0x30,             // mov rax, [rdi+48]      ; helpers
            0x48, 0x8B, 0x00,                   // mov rax, [rax]         ; helpers->run
            0xBE, 0x0A, 0x00, 0x00, 0x00,       // mov esi, 10
            0xBA, 0x14, 0x00, 0x00, 0x00,       // mov edx, 20
            0xFF, 0xD0,                         // call rax
            0x48, 0xC7, 0xC0, 0xF2, 0xFF, 0xFF, 0xFF, // mov rax, -14     ; RETURNED + INT
            0xBA, 0x01, 0x00, 0x00, 0x00,       // mov edx, 1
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
        // As on x86-64.
        pub const GIVES: &[u8] = &[
            0x68, 0x00, 0x40, 0x79, // ldrh w8, [x3]            ; the tags, in the record
            0x89, 0x20, 0x05, 0x8B, // add x9, x4, x5, lsl #8   ; the words
            0x21, 0x41, 0x08, 0x8B, // add x1, x9, x8, lsl #16
            0xA0, 0x01, 0x80, 0x92, // mov x0, #-14             ; RETURNED + INT
            0x9F, 0x8C, 0x01, 0xF1, // cmp x4, #99
            0x41, 0x00, 0x00, 0x54, // b.ne past the next
            0x00, 0x02, 0x80, 0x92, // mov x0, #-17             ; REFUSED
            0xC0, 0x03, 0x5F, 0xD6, // ret
        ];
        pub const ASKS: &[u8] = &[
            0xFD, 0x7B, 0xBF, 0xA9, // stp x29, x30, [sp, #-16]!
            0xFD, 0x03, 0x00, 0x91, // mov x29, sp
            0x08, 0x18, 0x40, 0xF9, // ldr x8, [x0, #48]        ; helpers
            0x08, 0x01, 0x40, 0xF9, // ldr x8, [x8]             ; helpers->run
            0x41, 0x01, 0x80, 0x52, // mov w1, #10
            0x82, 0x02, 0x80, 0x52, // mov w2, #20
            0x00, 0x01, 0x3F, 0xD6, // blr x8
            0xA0, 0x01, 0x80, 0x92, // mov x0, #-14             ; RETURNED + INT
            0x21, 0x00, 0x80, 0xD2, // mov x1, #1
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
        /// How many calls it had recorded, each time it was made to stand at
        /// another record.
        stood: Vec<usize>,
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
                stood: vec![],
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
    const CARRY: u32 = u32::MAX - 11;

    impl Host for Recording {
        type Value = u32;
        fn stand(&mut self, ctx: &mut Context) {
            self.stood.push(self.calls());
            // SAFETY: the test that has a record without the mark made it, and
            // it lives as long as the body runs.
            unsafe { (*ctx.top).marks |= HERE };
        }
        fn carry(&mut self, _ctx: &mut Context, stop: Stop) -> Stop {
            self.push_calls.push((CARRY, 0, 0));
            stop
        }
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
        fn step_in(&mut self, ctx: &mut Context, pc: u32) -> bool {
            self.push_calls.push((STEP_IN, ctx.within, pc));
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
            ..Recording::unscripted()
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
        let code = armed_with(body_code::AGAIN_THROUGH);
        let mut host = Recording::unscripted();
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
        let code = armed_with(body_code::PUSH_THROUGH);
        for done in [true, false] {
            let mut host = Recording {
                push_returns: done,
                ..Recording::unscripted()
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
            // `mov rax, [rax+disp8]`: the displacement is its last byte, and
            // four bytes where one, which has a sign, is not enough.
            assert_eq!(code[8..12], [0x48, 0x8B, 0x40, 0x18]);
            match offset {
                0..128 => code[11] = offset,
                _ => {
                    code.splice(10..12, [0x80, offset, 0, 0, 0]);
                }
            }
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
            // `mov rdx, at`. Both lie further on behind a longer offset.
            let more = if offset < 128 { 0 } else { 3 };
            let (from, mov) = if second { (17, 0xBA) } else { (12, 0xBE) };
            let from = from + more;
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

    /// A section's code with one body alone, `calls`.
    fn armed_with(calls: &[u8]) -> Code {
        let mut section = section();
        let offset = (code::ADD.len() + code::MARK.len() + code::TICK.len()) as u32;
        section.code.extend_from_slice(calls);
        section.bodies = vec![Body {
            func: 1,
            offset,
            resumes: vec![0],
            calls: vec![],
        }];
        section.rule = Rule::Loops;
        let body = section.to_bytes().expect("a section");
        let (_keep, file) = file_with(65_536, &body);
        let tables = Tables::parse(&body).expect("its tables");
        let mapped = Mapped::map(&file, 65_536, tables.code_len as usize).expect("mapped");
        // SAFETY: as in `armed`.
        unsafe { mapped.arm(&body[..tables.code_len as usize], &tables) }.expect("armed")
    }

    #[test]
    fn a_host_stands_at_the_record_on_top_before_it_answers_any_helper() {
        let laid: Box<u32> = Box::new(41);
        let at = &*laid as *const u32 as u64;
        // But for the last three, which ask no host.
        let asking = layout::HELPERS_NEW_MAP as u8 / 8;
        let mut bodies: Vec<(u8, Vec<u8>)> =
            (0..asking).map(|n| (n * 8, through_whole(n * 8))).collect();
        bodies[8].1 = through_with_an_address(64, true, at);
        bodies[9].1 = through_with_an_address(72, false, at);
        for (offset, calls) in bodies {
            let code = armed_with(&calls);
            let asked = |marks: u32, records: bool| {
                let mut host = Recording {
                    run_returns: vec![Stop::At(4)],
                    list_returns: vec![(3, true)],
                    ..Recording::unscripted()
                };
                let mut record = Frame {
                    marks,
                    ..Frame::default()
                };
                let mut ctx = Context::new(100, 10);
                ctx.within = 1;
                if records {
                    ctx.top = &mut record;
                }
                let stop = code.enter(0, 0, &mut ctx, &mut host);
                assert!(stop.is_some(), "{offset}");
                // The context has the record it came with, and none where it
                // came with none.
                assert_eq!(ctx.top.is_null(), !records, "{offset}");
                host.stood
            };
            // Before the helper that is asked first, and at no other.
            assert_eq!(asked(NEW | 7, true), [0], "the helper at {offset}");
            assert_eq!(asked(HERE, true), [0usize; 0], "the helper at {offset}");
            // A host without records never stands anywhere.
            assert_eq!(asked(0, false), [0usize; 0], "the helper at {offset}");
        }
    }

    thread_local! {
        /// What [`Making`] was asked for, one after the other: `(what, how much)`.
        static ASKED: std::cell::RefCell<Vec<(&'static str, u64)>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    fn asked_for(what: &'static str, n: u64) {
        ASKED.with(|all| all.borrow_mut().push((what, n)));
    }

    /// A value laid out as the runtime's are: a tag, and a word eight bytes in. Its
    /// drop says so, and one of a certain word panics.
    #[repr(C)]
    #[derive(Clone)]
    struct Held {
        tag: u8,
        word: u64,
    }

    const FALLS: u64 = 0xBAD;

    impl Drop for Held {
        fn drop(&mut self) {
            asked_for("drop", self.word << 8 | u64::from(self.tag));
            assert_ne!(self.word, FALLS, "a drop blew up");
        }
    }

    /// A host that is asked to make blocks, and to stand somewhere.
    struct Making;

    impl Host for Making {
        type Value = Held;
        fn new_map(room: u32) -> u64 {
            asked_for("map", u64::from(room));
            0x3000 + u64::from(room)
        }
        fn new_list(room: u32) -> u64 {
            asked_for("list", u64::from(room));
            assert_ne!(room, 5, "a list blew up");
            0x4000 + u64::from(room)
        }
        fn make_room(list: &Held) -> u64 {
            asked_for("room", list.word << 8 | u64::from(list.tag));
            0x6000 + list.word
        }
        fn item_of(list: &Held, index: i64) -> Option<(u8, u64)> {
            asked_for("item", list.word << 8 | u64::from(list.tag));
            assert_ne!(index, 13, "an item blew up");
            (index.unsigned_abs() < 3).then_some((3, index as u64))
        }
        fn new_flat(kind: u16, room: u32) -> u64 {
            asked_for("flat", u64::from(kind) << 32 | u64::from(room));
            0x8000 + u64::from(room)
        }
        fn settles(list: &Held) {
            asked_for("settles", list.word << 8 | u64::from(list.tag));
        }
        fn append(list: &Held, value: Held) {
            asked_for("append", list.word << 8 | u64::from(list.tag));
            asked_for("takes", value.word << 8 | u64::from(value.tag));
            core::mem::forget(value);
        }
        fn put_over(list: &Held, index: i64, value: Held) -> Result<Held, Held> {
            asked_for("over", list.word << 8 | u64::from(list.tag));
            match index {
                13 => panic!("a write blew up"),
                0..3 => {
                    asked_for("takes", value.word << 8 | u64::from(value.tag));
                    core::mem::forget(value);
                    let word = if index == 2 { FALLS } else { 0x55 };
                    Ok(Held { tag: 6, word })
                }
                _ => Err(value),
            }
        }
        fn new_function(&mut self, which: u32, laid: LaidDown<'_, Held>) -> Option<Held> {
            asked_for("function", u64::from(which) << 8 | laid.count() as u64);
            for it in laid.each() {
                match it {
                    Laid::Value(it) => asked_for("over", it.word << 8 | u64::from(it.tag)),
                    Laid::Shared(at) => asked_for("shared", at),
                }
            }
            (which != 9).then(|| Held {
                tag: 7,
                word: 0x7000 + u64::from(which),
            })
        }
        fn repeated(value: &mut Held, times: i64) -> bool {
            asked_for("repeated", value.word << 8 | times as u64);
            let is_list = value.tag == 6;
            value.word += 0x5000 * u64::from(is_list);
            is_list
        }
        fn compares(how: Compare, x: &Held, y: &Held) -> Option<bool> {
            asked_for(
                "compares",
                (how as u64) << 32
                    | x.word << 24
                    | u64::from(x.tag) << 16
                    | y.word << 8
                    | u64::from(y.tag),
            );
            assert_ne!(y.word, 0xBB, "a comparison blew up");
            (x.tag == y.tag).then_some(x.word < y.word)
        }
        fn stand(&mut self, _ctx: &mut Context) {
            asked_for("stand", 0);
        }
        /// It panics when it is asked for the second time.
        fn run(&mut self, _ctx: &mut Context, from: u32, to: u32) -> Stop {
            let before = ASKED.with(|all| all.borrow().iter().any(|(what, _)| *what == "run"));
            asked_for("run", u64::from(from));
            assert!(!before, "a run blew up");
            Stop::At(to)
        }
        fn list(&mut self, _ctx: &mut Context, _reg: u32) -> bool {
            unreachable!("list is not asked for")
        }
        fn again(&mut self, _ctx: &mut Context, _pc: u32) -> Stop {
            unreachable!("again is not asked for")
        }
        fn push(&mut self, _ctx: &mut Context, _list: u32, _value: u32, _dst: u32) -> bool {
            unreachable!("push is not asked for")
        }
        fn copy(&mut self, _ctx: &mut Context, _dst: u32, _src: u32) -> bool {
            unreachable!("copy is not asked for")
        }
        fn clear(&mut self, _ctx: &mut Context, _reg: u32) -> bool {
            unreachable!("clear is not asked for")
        }
        fn fields(&mut self, _ctx: &mut Context, _reg: u32) -> bool {
            unreachable!("fields is not asked for")
        }
        fn quick(&mut self, _ctx: &mut Context, _pc: u32) -> u32 {
            unreachable!("quick is not asked for")
        }
        fn take(&mut self, _ctx: &mut Context, _dst: u32, _value: Held) -> bool {
            unreachable!("take is not asked for")
        }
        fn look(&mut self, _ctx: &mut Context, _value: &Held) -> Item {
            unreachable!("look is not asked for")
        }
        fn captured(&mut self, _up: u32) -> *const Held {
            unreachable!("captured is not asked for")
        }
        fn step_in(&mut self, _ctx: &mut Context, _pc: u32) -> bool {
            unreachable!("step_in is not asked for")
        }
        fn step_out(&mut self, _ctx: &mut Context) {
            unreachable!("step_out is not asked for")
        }
        fn quick_in(&mut self, _ctx: &mut Context, _pc: u32) -> u32 {
            unreachable!("quick_in is not asked for")
        }
        fn which(&mut self, _reg: u32) -> u32 {
            unreachable!("which is not asked for")
        }
        fn captured_in(&mut self, _reg: u32, _up: u32) -> *const Held {
            unreachable!("captured_in is not asked for")
        }
    }

    /// Calls of one body: what each is lent, and what the ones before it gave.
    struct Lending {
        each: Vec<Vec<Held>>,
        gave: Vec<(u8, u64)>,
    }

    impl InTurn<Making> for Lending {
        fn lent(&self) -> &[Held] {
            &self.each[self.gave.len()]
        }
        fn gave(&mut self, v: Held, ctx: &mut Context, _host: &mut Making) -> bool {
            assert!(!ctx.helpers.is_null() && !ctx.host.is_null(), "they stay");
            self.gave.push((v.tag, v.word));
            self.gave.len() < self.each.len()
        }
    }

    /// The body `calls` called for one after another of `each`: what came of it, what it gave
    /// before that, and what was asked for meanwhile, the context's pointers and its record
    /// being as they were.
    #[allow(clippy::type_complexity)]
    fn in_turn(
        calls: &[u8],
        each: &[&[(u8, u64)]],
    ) -> (
        std::thread::Result<Option<u64>>,
        Vec<(u8, u64)>,
        Vec<(&'static str, u64)>,
    ) {
        let code = armed_with(calls);
        let held = |values: &&[(u8, u64)]| {
            let each = values.iter().map(|(tag, word)| Held {
                tag: *tag,
                word: *word,
            });
            each.collect()
        };
        let mut lending = Lending {
            each: each.iter().map(held).collect(),
            gave: Vec::new(),
        };
        let mut records = [Frame::default(); 2];
        records[1].marks = HERE;
        let mut ctx = Context::new(100, 10);
        ctx.top = &mut records[1];
        let top = ctx.top;
        ASKED.with(|all| all.borrow_mut().clear());
        let came = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            code.enter_each(0, None, &mut lending, &mut ctx, &mut Making)
        }));
        assert!(ctx.helpers.is_null() && ctx.host.is_null());
        assert_eq!(ctx.top, top, "the runtime's record is on top again");
        let mut asked: Vec<_> = ASKED.with(|all| all.borrow_mut().drain(..).collect());
        asked.retain(|(what, _)| *what != "drop");
        (came, lending.gave, asked)
    }

    #[test]
    fn calls_in_turn_are_each_lent_their_own_and_end_where_one_gives_no_result() {
        const INT: u8 = value::INT;
        // One argument: nobody says anything of a second.
        let one: &[&[(u8, u64)]] = &[&[(INT, 3)], &[(4, 5)], &[(INT, 7)]];
        let (came, gave, _) = in_turn(body_code::GIVES, one);
        assert_eq!(came.expect("no panic"), None);
        let int = u64::from(INT) << 16;
        assert_eq!(gave, [(INT, int | 3), (INT, 4 << 16 | 5), (INT, int | 7)]);
        // Two, each with its own tag and word.
        let two: &[&[(u8, u64)]] = &[&[(INT, 3), (6, 4)], &[(5, 1), (INT, 2)]];
        let (came, gave, _) = in_turn(body_code::GIVES, two);
        assert_eq!(came.expect("no panic"), None);
        let both = |(a, x): (u64, u64), (b, y): (u64, u64)| (INT, (b << 8 | a) << 16 | y << 8 | x);
        assert_eq!(
            gave,
            [both((INT.into(), 3), (6, 4)), both((5, 1), (INT.into(), 2))]
        );
        // The third is refused: two were made, and nobody makes the fourth.
        let refused: &[&[(u8, u64)]] = &[&[(INT, 1)], &[(INT, 2)], &[(INT, 99)], &[(INT, 4)]];
        let (came, gave, _) = in_turn(body_code::GIVES, refused);
        assert_eq!(came.expect("no panic"), Some(layout::REFUSED));
        assert_eq!(gave.len(), 2);
    }

    /// What a helper let out is known when the body has returned, and no other call is made.
    #[test]
    fn a_panic_in_one_of_the_calls_in_turn_is_the_last_of_them() {
        let (came, gave, asked) = in_turn(body_code::ASKS, &[&[], &[], &[], &[]]);
        let payload = came.expect_err("the panic was resumed");
        let text = payload.downcast_ref::<&'static str>().copied();
        assert_eq!(text, Some("a run blew up"));
        // The host stands at the call's record each time before it answers, and at the end:
        // the call has written over it.
        let once = [("stand", 0), ("run", 10)];
        let all = [&once[..], &once, &once[..1]].concat();
        assert_eq!((gave.len(), asked), (1, all));
    }

    /// Nothing is done where there is no such body, no record, or values that machine code
    /// takes for something else.
    #[test]
    fn calls_in_turn_that_can_not_be_made_are_refused() {
        /// Asked for nothing.
        struct Nobody;
        impl<H: Host> InTurn<H> for Nobody {
            fn lent(&self) -> &[H::Value] {
                unreachable!("nothing is called")
            }
            fn gave(&mut self, _v: H::Value, _ctx: &mut Context, _host: &mut H) -> bool {
                unreachable!("nothing is called")
            }
        }
        let code = armed_with(body_code::GIVES);
        let mut records = [Frame::default(); 2];
        let mut ctx = Context::new(100, 10);
        let refused = Some(layout::REFUSED);
        let no_record = code.enter_each(0, None, &mut Nobody, &mut ctx, &mut Making);
        ctx.top = &mut records[1];
        let no_body = code.enter_each(1, None, &mut Nobody, &mut ctx, &mut Making);
        let mut small = Recording::unscripted();
        let small = code.enter_each(0, None, &mut Nobody, &mut ctx, &mut small);
        assert_eq!([no_record, no_body, small], [refused; 3]);
    }

    /// A body gives what its function gives wherever it was entered, and the bits of a stop where
    /// it doesn't get to the return.
    #[test]
    fn a_body_that_is_entered_further_on_gives_what_its_function_does() {
        let mut records = [Frame::default(); 2];
        records[1].marks = HERE;
        let mut ctx = Context::new(100, 10);
        ctx.top = &mut records[1];
        let top = ctx.top;
        ASKED.with(|all| all.borrow_mut().clear());
        let nothing = || Held { tag: 0, word: 0 };
        let (code, mut gave) = (armed_with(body_code::ASKS), nothing());
        let bits = code.enter_frame(0, 0, &mut gave, &mut ctx, &mut Making);
        assert_eq!(bits.and_then(layout::returned), Some(value::INT));
        assert_eq!((gave.tag, gave.word, ctx.top), (value::INT, 1, top));
        // One that it has not, and a body that there isn't.
        for (body, at) in [(0, 1), (1, 0)] {
            let none = code.enter_frame(body, at, &mut nothing(), &mut ctx, &mut Making);
            assert_eq!(none, None);
        }
        let (code, mut gave) = (armed_with(body_code::CONST_STOP), nothing());
        let bits = code.enter_frame(0, 0, &mut gave, &mut ctx, &mut Making);
        assert_eq!(bits.and_then(Stop::from_bits), Some(Stop::At(42)));
        assert_eq!((gave.tag, gave.word, ctx.top), (0, 0, top));
        // A host whose values machine code doesn't know has no use for a result.
        let mut host = Recording::unscripted();
        host.run_returns.push(Stop::At(20));
        let code = armed_with(body_code::ASKS);
        let mut unknown = Default::default();
        let bits = code.enter_frame(0, 0, &mut unknown, &mut ctx, &mut host);
        assert_eq!(bits.and_then(Stop::from_bits), Some(Stop::Defect(0)));
    }

    /// Whoever called a body knows its record. The body says nothing of it where it stops.
    #[test]
    fn the_record_of_a_call_that_stopped_is_the_innermost() {
        let mut records = [Frame::default(); 3];
        let all = records.as_mut_ptr();
        let [callers, its, older] = [0, 1, 2].map(|n| all.wrapping_add(n));
        let (r0, other) = (0x10 as *mut u8, 0x20 as *mut u8);
        let behind = |what: u64| {
            let mut ctx = Context::new(100, 10);
            // As a call that is over left it.
            (ctx.frame, ctx.top) = (other, older);
            is_back(&mut ctx, (r0, callers), its, what);
            (ctx.frame, ctx.top)
        };
        assert_eq!(behind(layout::RETURNED), (r0, callers));
        assert_eq!(behind(Stop::At(7).bits()), (other, its));
        assert_eq!(behind(Stop::Raised(7).bits()), (other, its));
        // It did nothing, and has asked nobody.
        assert_eq!(behind(layout::REFUSED), (other, older));
    }

    /// What was asked for while the body `calls` ran on a record that machine code
    /// left, and what it gave.
    fn making(calls: &[u8]) -> (Vec<(&'static str, u64)>, std::thread::Result<Option<Stop>>) {
        ASKED.with(|all| all.borrow_mut().clear());
        let code = armed_with(calls);
        let mut record = Frame {
            marks: NEW | 7,
            ..Frame::default()
        };
        let mut ctx = Context::new(100, 10);
        ctx.top = &mut record;
        let gave = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            code.enter(0, 0, &mut ctx, &mut Making)
        }));
        (ASKED.with(|all| all.borrow_mut().drain(..).collect()), gave)
    }

    /// Whoever makes a block or lets one go asks nothing of the frame: the host
    /// stands nowhere before that. It does when the body has returned, as always.
    #[test]
    fn what_makes_a_block_or_lets_one_go_leaves_the_host_where_it_stands() {
        let (new_map, new_list) = (layout::HELPERS_NEW_MAP, layout::HELPERS_NEW_LIST);
        let (asked, gave) = making(&through_whole(new_map as u8));
        assert_eq!(asked, [("map", 3), ("stand", 0)]);
        assert_eq!(gave.ok().flatten(), Some(Stop::At(0x3003)));
        let (asked, gave) = making(&through_whole(new_list as u8));
        assert_eq!(asked, [("list", 3), ("stand", 0)]);
        assert_eq!(gave.ok().flatten(), Some(Stop::At(0x4003)));
        // A list gets room for one item more. The host is lent it, and nothing is dropped. What
        // comes back is where its items lie.
        let make_room = layout::HELPERS_MAKE_ROOM as u8;
        let (asked, gave) = making(&through_with_an_address(make_room, false, 0x44));
        assert_eq!(asked, [("room", 0x4405), ("stand", 0)]);
        let where_it_lies = Stop::from_bits(0x6044).expect("a stop");
        assert_eq!(gave.ok().flatten(), Some(where_it_lies));
        // The first three of four values are let go of: two of them own memory, and
        // null lies where they were.
        let held = |tag, word| Held { tag, word };
        let places = [held(5, 0x11), held(2, 0x22), held(7, 0x33), held(6, 0x44)];
        let mut places = std::mem::ManuallyDrop::new(places);
        let let_go = layout::HELPERS_LET_GO as u8;
        let at = places.as_mut_ptr() as usize as u64;
        let (asked, _) = making(&through_with_an_address(let_go, true, at));
        assert_eq!(asked, [("drop", 0x1105), ("drop", 0x3307), ("stand", 0)]);
        let tags: Vec<u8> = places.iter().map(|held| held.tag).collect();
        assert_eq!(tags, [0, 2, 0, 6]);
        // The list in the fourth is made longer, three times what it was, and what comes
        // back is where it lies then. The number in the third is no list.
        let repeated = layout::HELPERS_REPEATED as u8;
        let by = |n: u64| at + n * crate::value::SIZE as u64;
        let through = |at: u64| through_with_an_address(repeated, true, at);
        let (asked, gave) = making(&through(by(3)));
        assert_eq!(asked, [("repeated", 0x4403), ("stand", 0)]);
        assert_eq!(
            gave.ok().flatten(),
            Some(Stop::from_bits(0x5044).expect("a stop"))
        );
        assert_eq!((places[3].tag, places[3].word), (6, 0x5044));
        let (asked, gave) = making(&through(by(1)));
        assert_eq!(asked, [("repeated", 0x2203), ("stand", 0)]);
        assert_eq!(
            gave.ok().flatten(),
            Some(Stop::from_bits(0).expect("a stop"))
        );
        assert_eq!((places[1].tag, places[1].word), (2, 0x22));
        // A host whose values are not laid out as the runtime's has none to let go of, and
        // no list to make longer.
        for code in [through_with_an_address(let_go, true, at), through(by(3))] {
            let code = armed_with(&code);
            let mut host = Recording::unscripted();
            let stop = code.enter(0, 0, &mut Context::new(100, 10), &mut host);
            assert!(stop.is_some() && host.calls() == 0);
            assert_eq!((places[3].tag, places[3].word), (6, 0x5044));
        }
    }

    /// Two values as a body has them, each in two registers, are the host's to compare, and
    /// it is only lent them. What isn't one of the three questions has no answer.
    #[test]
    fn a_body_asks_of_two_values_with_no_place_to_lie_in() {
        let ask = |how: u32, x: (u32, u64), y: (u32, u64)| {
            ASKED.with(|all| all.borrow_mut().clear());
            let mut ctx = Context::new(100, 10);
            // SAFETY: the glue looks at no context, and the two are values of the host's.
            let said = unsafe { (glue::compares_c::<Making>)(&mut ctx, how, x.0, x.1, y.0, y.1) };
            (
                said,
                ASKED.with(|all| all.borrow_mut().drain(..).collect::<Vec<_>>()),
            )
        };
        for how in [layout::EQUAL, layout::LESS, layout::LESS_OR_EQUAL] {
            for (x, y, is) in [
                ((4, 0x11), (4, 0x22), 1),
                ((4, 0x22), (4, 0x11), 0),
                ((4, 0x11), (2, 0x22), layout::NO_ORDER),
            ] {
                let (said, asked) = ask(how, x, y);
                assert_eq!(said, is, "{how} {x:?} {y:?}");
                let given = |(tag, word): (u32, u64)| word << 8 | u64::from(tag);
                let all = u64::from(how) << 32 | given(x) << 16 | given(y);
                assert_eq!(asked, [("compares", all)], "nothing is dropped");
            }
        }
        assert_eq!(ask(3, (4, 1), (4, 2)), (layout::NO_ORDER, vec![]));
        // A panic is no answer, and waits for the body to return.
        let blew = ask(layout::EQUAL, (4, 1), (4, 0xBB)).0;
        assert_eq!(blew, layout::NO_ORDER);
        assert!(glue::take_panic().is_some());
    }

    /// A function is made over what the body has laid down for it, side by side: the host is lent
    /// all of that, and what it gives is the body's. So nothing is dropped.
    #[test]
    fn a_function_is_made_over_a_row_that_the_body_lays_down() {
        fn ask<H: Host>(
            host: &mut H,
            which: u32,
            row: &[[u64; 2]],
        ) -> (u64, Vec<(&'static str, u64)>) {
            ASKED.with(|all| all.borrow_mut().clear());
            let mut ctx = Context::new(100, 10);
            ctx.host = std::ptr::from_mut(host).cast();
            let (n, at) = (row.len() as u32, row.as_ptr() as usize as u64);
            // SAFETY: the context has the host that this glue is for, and the row is as long as
            // it says. Each of its places has the two words of a value of the host's, or says that
            // the variable is a shared one.
            let made = unsafe { (glue::new_function_c::<H>)(&mut ctx, which, n, at) };
            (made, ASKED.with(|all| all.borrow_mut().drain(..).collect()))
        }
        let shared = u64::from(crate::block::SHARED);
        let row = [[5, 0x11], [shared, 0x2200], [2, 0x33]];
        let over = |n: usize| {
            let all = [("over", 0x1105), ("shared", 0x2200), ("over", 0x3302)];
            all[..n].to_vec()
        };
        for n in 0..=3 {
            let (made, asked) = ask(&mut Making, 4, &row[..n]);
            assert_eq!(made, 0x7004);
            let this = vec![("function", 0x400 | n as u64)];
            assert_eq!(asked, [this, over(n)].concat());
        }
        // One that the host has not got, and a host whose values lie otherwise.
        assert_eq!(ask(&mut Making, 9, &row[..1]).0, 0);
        let (made, asked) = ask(&mut Recording::unscripted(), 4, &row[..2]);
        assert_eq!((made, asked), (0, vec![]));
    }

    /// What a body asks about a list whose items may lie as such: the host is lent the list, and
    /// nothing is dropped. What an item is comes back in two words.
    #[test]
    fn a_list_is_asked_for_an_item_and_made_of_a_kind_with_nothing_dropped() {
        fn said<T>(ask: impl FnOnce(*mut Context) -> T) -> (T, Vec<(&'static str, u64)>) {
            ASKED.with(|all| all.borrow_mut().clear());
            let gave = ask(&mut Context::new(100, 10));
            (gave, ASKED.with(|all| all.borrow_mut().drain(..).collect()))
        }
        let list = 0x77 << 8 | u64::from(value::LIST);
        let item = |index: i64| {
            // SAFETY: the host of this glue looks at no address that it's lent.
            let (gave, asked) =
                said(|ctx| unsafe { (glue::item_of_c::<Making>)(ctx, 0x77, index) });
            assert_eq!(asked, [("item", list)]);
            (gave.what, gave.word)
        };
        assert_eq!((item(2), item(-1)), ((3, 2), (3, u64::MAX)));
        assert_eq!(item(3), (layout::NO_ITEM, 0));
        // A panic is no item, and waits for the body to return.
        assert_eq!(item(13), (layout::NO_ITEM, 0));
        assert!(glue::take_panic().is_some());
        for kind in [block::INTS, block::FLOATS, block::BOOLS, 0] {
            // Whatever else is in that word is no kind.
            let word = u32::from(kind) | 0xF_0001;
            // SAFETY: as above.
            let (made, asked) = said(|ctx| unsafe { (glue::new_flat_c::<Making>)(ctx, word, 9) });
            assert_eq!(
                (made, asked),
                (0x8009, vec![("flat", u64::from(kind) << 32 | 9)])
            );
        }
        // SAFETY: as above.
        let ((), asked) = said(|ctx| unsafe { (glue::settles_c::<Making>)(ctx, 0x77) });
        assert_eq!(asked, [("settles", list)]);
        // A host whose values lie otherwise is asked nothing about them.
        // SAFETY: as above.
        let (gave, asked) = said(|ctx| unsafe {
            (glue::settles_c::<Recording>)(ctx, 0x77);
            (glue::item_of_c::<Recording>)(ctx, 0x77, 0)
        });
        assert_eq!((gave.what, asked), (layout::NO_ITEM, vec![]));
    }

    /// An item that a body puts into a list goes over with its holder. Where the list has no such
    /// place the body has it still, and what was there before is dropped by nobody but the host's
    /// side.
    #[test]
    fn an_item_goes_into_a_list_with_its_holder_or_stays_the_bodys() {
        fn said<T>(ask: impl FnOnce(*mut Context) -> T) -> (T, Vec<(&'static str, u64)>) {
            ASKED.with(|all| all.borrow_mut().clear());
            let gave = ask(&mut Context::new(100, 10));
            (gave, ASKED.with(|all| all.borrow_mut().drain(..).collect()))
        }
        let (list, item) = (0x77 << 8 | u64::from(value::LIST), 0x22 << 8 | 5);
        // SAFETY: the host of this glue looks at no address that it's lent or given.
        let ((), asked) = said(|ctx| unsafe { (glue::append_c::<Making>)(ctx, 0x77, 5, 0x22) });
        assert_eq!(asked, [("append", list), ("takes", item)]);
        let over = |index: i64| {
            // SAFETY: as above.
            said(|ctx| unsafe { (glue::put_over_c::<Making>)(ctx, 0x77, index, 5, 0x22) })
        };
        let gone = ("drop", 0x55 << 8 | 6);
        assert_eq!(over(1), (1, vec![("over", list), ("takes", item), gone]));
        assert_eq!(over(7), (0, vec![("over", list)]));
        // What was there panics as it goes: the new one is in its place all the same.
        let (done, asked) = over(2);
        assert_eq!((done, asked.len()), (1, 3));
        assert!(glue::take_panic().is_some());
        // The host panics before it has put anything there: the value is gone with that, and the
        // body doesn't have it any more.
        let gone = ("drop", item);
        assert_eq!(over(13), (1, vec![("over", list), gone]));
        assert!(glue::take_panic().is_some());
        // A host whose values lie otherwise is asked for nothing.
        // SAFETY: as above.
        let (gave, asked) =
            said(|ctx| unsafe { (glue::put_over_c::<Recording>)(ctx, 0x77, 0, 5, 0x22) });
        assert_eq!((gave, asked), (0, vec![]));
    }

    #[test]
    fn a_panic_in_what_asks_no_host_is_resumed_once_the_body_has_returned() {
        // The second of three values panics as it goes. All three are gone.
        let held = |tag, word| Held { tag, word };
        let places = [held(5, 1), held(6, FALLS), held(7, 3)];
        let mut places = std::mem::ManuallyDrop::new(places);
        let let_go = layout::HELPERS_LET_GO as u8;
        let at = places.as_mut_ptr() as usize as u64;
        let (asked, gave) = making(&through_with_an_address(let_go, true, at));
        let all = [
            ("drop", 0x105),
            ("drop", FALLS << 8 | 6),
            ("drop", 0x307),
            ("stand", 0),
        ];
        assert_eq!(asked, all);
        assert!(gave.is_err(), "the panic is resumed");
        assert!(places.iter().all(|held| held.tag == 0));
    }

    /// The body that asks for a list would write to what it is given. This test runs
    /// itself once more in a process of its own, which doesn't come back.
    #[test]
    fn a_panic_where_a_block_is_made_ends_the_process() {
        const ALONE: &str = "CIG_NATIVE_TEST_ENDS_ITSELF";
        if std::env::var_os(ALONE).is_none() {
            let own = std::env::current_exe().expect("the tests' own program");
            let (_, here) = module_path!()
                .split_once("::")
                .expect("a crate and a module");
            let name = format!("{here}::a_panic_where_a_block_is_made_ends_the_process");
            let mut again = std::process::Command::new(own);
            let again = again
                .args([&name, "--exact", "--nocapture"])
                .env(ALONE, "1");
            let out = again.output().expect("it starts");
            let said = String::from_utf8_lossy(&out.stderr);
            assert!(said.contains("a list blew up"), "{said}");
            assert!(!said.contains("it came back"), "{said}");
            assert_eq!(out.status.code(), None, "a signal ended it: {said}");
            return;
        }
        // 5 in the place of 3, so that the host panics.
        let mut calls = through(layout::HELPERS_NEW_LIST as u8);
        #[cfg(target_arch = "x86_64")]
        {
            let at = calls.windows(5).position(|w| w == [0xBE, 3, 0, 0, 0]);
            calls[at.expect("the first number") + 1] = 5;
        }
        #[cfg(target_arch = "aarch64")]
        {
            // `mov w1, #3` becomes `mov w1, #5`.
            assert_eq!(calls[16..20], [0x61, 0x00, 0x80, 0x52]);
            calls[16] = 0xA1;
        }
        let (asked, _) = making(&calls);
        eprintln!("it came back: {asked:?}");
    }

    #[test]
    fn a_host_stands_at_its_bodys_record_when_the_body_has_returned() {
        // A body that asks for nothing.
        let code = armed_with(body_code::CONST_STOP);
        for (marks, stood) in [(0, vec![0]), (HERE, vec![])] {
            let mut record = Frame {
                marks,
                ..Frame::default()
            };
            let mut ctx = Context::new(100, 10);
            ctx.top = &mut record;
            let mut host = Recording::unscripted();
            assert_eq!(code.enter(0, 0, &mut ctx, &mut host), Some(Stop::At(42)));
            assert_eq!(host.stood, stood);
        }
    }

    #[test]
    fn a_bodys_code_is_where_the_loader_says_it_is() {
        let calls = body_code::CONST_STOP;
        let code = armed_with(calls);
        let at = code.address(0).expect("a body");
        // SAFETY: the code is mapped to be read, for as long as `code` lives.
        let mapped = unsafe { std::slice::from_raw_parts(at, calls.len()) };
        assert_eq!(mapped, calls);
        assert!(code.address(1).is_none());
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
            let code = armed_with(&calls);
            for done in [true, false] {
                let mut host = Recording {
                    push_returns: done,
                    ..Recording::unscripted()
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
            let code = armed_with(&through_whole(offset));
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
                    // (At the pc that the helper is asked for.)
                    _ => vec![(STEP_IN, within, 3), (STEP_OUT, 0, 0)],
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
        let mut host = Recording::unscripted();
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
            ..Recording::unscripted()
        };
        let mut ctx = Context::new(100, 10);
        let stop = code.enter(0, 0, &mut ctx, &mut host);
        assert_eq!(stop, Some(Stop::Raised(13)));
    }

    #[test]
    fn enter_returns_none_for_a_body_or_a_resume_point_it_does_not_have() {
        let code = armed_with_bodies();
        let mut host = Recording::unscripted();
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
            fn step_in(&mut self, _ctx: &mut Context, _pc: u32) -> bool {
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

    /// The code the convention's tests call where it was linked, called
    /// and entered through the loader: in a section, in a file, mapped
    /// and armed. The widest entry takes its eight slots, the losing
    /// body stops at each of its resume points, and the asking body
    /// asks the helpers through the table `enter` made.
    #[test]
    fn the_conventions_code_is_called_and_entered_through_the_loader() {
        use super::convention::{Asked, Told};
        use crate::fixture::{
            asking_body, losing_body, widest_entry, widest_result, LOSING_ADDS, WIDEST_SLOTS,
            WIDEST_STATUS,
        };
        let arch = Arch::host().expect("a target with a loader");
        let (entry, losing, asking) = (widest_entry(arch), losing_body(arch), asking_body(arch));
        let mut section = section();
        section.code = [&entry[..], &losing, &asking].concat();
        section.entries = vec![Entry {
            func: 1,
            offset: 0,
            args: vec![Ty::Int; WIDEST_SLOTS],
            ret: Ty::Int,
        }];
        section.bodies = vec![
            Body {
                func: 1,
                offset: entry.len() as u32,
                resumes: vec![0, 1, 5],
                calls: vec![],
            },
            Body {
                func: 2,
                offset: (entry.len() + losing.len()) as u32,
                resumes: vec![0, 3],
                calls: vec![],
            },
        ];
        section.rule = Rule::Every;
        let body = section.to_bytes().expect("a section");
        let (keep, file) = file_with(65_536, &body);
        let tables = Tables::parse(&body).expect("its tables");
        let mapped = Mapped::map(&file, 65_536, tables.code_len as usize).expect("mapped");
        // SAFETY: the file is this test's own and nothing writes it
        // after `file_with`; the code is the fixture's: an entry of the
        // entry convention that reads eight slots, and two bodies of the
        // body signature that have every resume index, of which the
        // second calls three helpers through the context's table.
        let code =
            unsafe { mapped.arm(&body[..tables.code_len as usize], &tables) }.expect("armed");
        drop(keep);

        let args: [u64; WIDEST_SLOTS] = [9, 8, 7, u64::MAX, 5, 1 << 63, 3, 2];
        let mut ctx = Context::new(1000, 10);
        let sum = widest_result(&args, 1000);
        assert_eq!(code.call(0, &mut ctx, &args), Some((WIDEST_STATUS, sum)));
        assert_eq!((ctx.site, ctx.left), (8, sum));
        assert_eq!(code.call(0, &mut ctx, &args[..7]), None, "eight slots");

        let mut host = Told::answering(Stop::Raised(0x89AB_CDEF));
        for at in 0..3 {
            let mut ctx = Context::new(100, 10);
            assert_eq!(
                code.enter(0, at, &mut ctx, &mut host),
                Some(Stop::At(at + LOSING_ADDS)),
                "{at}"
            );
        }
        assert!(host.asked.is_empty(), "the losing body calls no helper");

        let value: Box<u64> = Box::new(0xFEDC_BA98_7654_3210);
        let mut ctx = Context::new(100, 10);
        ctx.left = &*value as *const u64 as u64;
        assert_eq!(
            code.enter(1, 1, &mut ctx, &mut host),
            Some(Stop::Raised(0x89AB_CDEF)),
            "all 64 bits of what `run` answered"
        );
        assert_eq!(
            host.asked,
            [
                Asked::Push(1, 2, 3),
                Asked::Take(1, 0xFEDC_BA98_7654_3210),
                Asked::Run(1, 1),
            ]
        );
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

/// Code that comes a piece at a time ([`Mapped::arm_in_pieces`]).
#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod in_pieces {
    use super::on_linux::{fixture, Recording};
    use super::*;
    use crate::{Body, Section};
    use std::cell::RefCell;
    use std::rc::Rc;

    /// Where in the file the code begins.
    const AT: usize = 65_536;

    /// How much comes at once here: a page.
    fn unit() -> usize {
        // SAFETY: `sysconf` only reads a constant of the system.
        usize::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).expect("a page")
    }

    /// A section with a body that stops at once at each of `offsets`, and whatever is no code
    /// between them.
    fn section(offsets: &[usize], len: usize) -> (Vec<u8>, Tables) {
        let (one, tables) = fixture(&[0, 1]);
        let stops = &one[..tables.bodies[1].offset as usize];
        let mut code = vec![0; len];
        let mut bodies = Vec::new();
        for (func, at) in (0..).zip(offsets) {
            code[*at..*at + stops.len()].copy_from_slice(stops);
            bodies.push(Body {
                func,
                offset: *at as u32,
                ..tables.bodies[0].clone()
            });
        }
        let section = Section {
            arch: tables.arch,
            module: tables.module,
            code,
            entries: Vec::new(),
            sites: Vec::new(),
            bodies,
            rule: tables.rule,
        };
        let body = section.to_bytes().expect("a section");
        let tables = Tables::parse(&body).expect("its tables");
        (body, tables)
    }

    /// The code of a file, a piece at a time, and what was asked of whoever checks it.
    struct Coming {
        keep: tempfile::NamedTempFile,
        code: Code,
        asked: Rc<RefCell<Vec<(usize, usize)>>>,
    }

    impl Coming {
        /// `also` is asked beside whether the bytes are those of `body`.
        fn of(
            (body, tables): &(Vec<u8>, Tables),
            also: impl Fn(&std::path::Path, usize) -> bool + 'static,
        ) -> Coming {
            let (keep, file) = file_with(AT, body);
            let len = tables.code_len as usize;
            let (mapped, lies) = Mapped::room_for(file, AT as u64, len).expect("room");
            let asked = Rc::new(RefCell::new(Vec::new()));
            let (says, is, path) = (Rc::clone(&asked), body.clone(), keep.path().to_owned());
            let is_right = move |at: usize, bytes: &[u8]| {
                says.borrow_mut().push((at, bytes.len()));
                bytes == &is[at..at + bytes.len()] && also(&path, at)
            };
            // SAFETY: the file is this test's own, and what is written to it after `file_with`
            // is seen before it's run, which the test is about. The code is the fixture's: a
            // function of the body signature at each body's offset, that reads nothing and
            // returns a stop's bits.
            // Its pieces are shorter than a page, so a page of them comes at once.
            let code = unsafe { mapped.arm_in_pieces(lies, tables, 1024, Box::new(is_right)) };
            let code = code.expect("armed");
            Coming { keep, code, asked }
        }

        /// What was asked since the last time.
        fn asked(&self) -> Vec<(usize, usize)> {
            std::mem::take(&mut self.asked.borrow_mut())
        }

        /// The body can be entered, and does what it does; or it can't, in any way there is.
        fn runs(&self, body: usize) -> bool {
            let mut ctx = Context::new(100, 10);
            let stop = self
                .code
                .enter(body, 0, &mut ctx, &mut Recording::unscripted());
            assert_eq!(stop.is_some(), self.code.address(body).is_some());
            assert!(stop.is_none_or(|stop| stop == Stop::At(0)), "{stop:?}");
            stop.is_some()
        }

        /// How many bytes of the file are mapped, all of them to be read and run and none to
        /// be written.
        fn mapped(&self) -> usize {
            let maps = std::fs::read_to_string("/proc/self/maps").expect("the mappings");
            let name = self.keep.path().to_str().expect("a name");
            let these = maps.lines().filter(|line| line.ends_with(name));
            let long = |line: &str| {
                assert!(line.contains(" r-xp "), "{line}");
                let (from, to) = line.split_once(' ')?.0.split_once('-')?;
                let number = |hex| usize::from_str_radix(hex, 16).ok();
                Some(number(to)? - number(from)?)
            };
            these.map(|line| long(line).expect(line)).sum()
        }
    }

    #[test]
    fn a_piece_comes_when_the_first_body_in_it_is_wanted_and_once() {
        let unit = unit();
        // Two in the first piece, one that reaches over the next three, two in the last,
        // which is shorter.
        let offsets = [0, unit / 2, unit + 64, 4 * unit + 8, 4 * unit + 64];
        let coming = Coming::of(&section(&offsets, 4 * unit + 128), |_, _| true);
        assert!((0..5).all(|body| !coming.runs(body)));
        assert_eq!((coming.mapped(), coming.asked()), (0, vec![]));

        coming.code.brings(0).expect("the first");
        assert_eq!(coming.asked(), [(0, unit)]);
        assert_eq!(coming.mapped(), unit);
        // Another body in the same piece is another question, and asks nobody.
        assert_eq!((coming.runs(0), coming.runs(1)), (true, false));
        coming.code.brings(1).expect("the second");
        // It reaches to where the third begins.
        assert_eq!(coming.asked(), [(unit, unit)]);
        assert!(coming.runs(1));

        coming.code.brings(4).expect("the last");
        assert_eq!(coming.asked(), [(4 * unit, 128)]);
        assert_eq!((coming.runs(3), coming.runs(4)), (false, true));
        // What is missing between those that are there comes at once.
        coming.code.brings(2).expect("the long one");
        assert_eq!(coming.asked(), [(2 * unit, 2 * unit)]);
        coming.code.brings(3).expect("the fourth");
        assert_eq!(coming.asked(), []);
        assert!((0..5).all(|body| coming.runs(body)));
        assert_eq!(coming.mapped(), 5 * unit);
        // And none comes twice.
        (0..5).for_each(|body| coming.code.brings(body).expect("there"));
        assert_eq!(coming.asked(), []);
        assert!(matches!(coming.code.brings(5), Err(MapError::Mismatch(_))));
    }

    #[test]
    fn a_piece_that_is_not_right_is_never_mapped_and_the_others_are() {
        let unit = unit();
        let offsets = [0, unit, unit + 64, 3 * unit];
        // The third piece is not as it was made: it belongs to the third body.
        let coming = Coming::of(&section(&offsets, 4 * unit), move |_, at| at != 2 * unit);
        for (body, is_right) in [(0, true), (1, true), (2, false), (3, true)] {
            assert_eq!(coming.code.brings(body).is_ok(), is_right, "{body}");
            assert_eq!(coming.runs(body), is_right, "{body}");
        }
        assert_eq!(coming.mapped(), 3 * unit);
        let said = coming.code.brings(2).expect_err("still not");
        assert!(said.to_string().contains("not as it was made"), "{said}");
    }

    /// The file is written to between the check and the mapping: what is mapped then is not what
    /// was checked, and it doesn't stay.
    #[test]
    fn what_changes_behind_the_check_is_not_run() {
        use std::os::unix::fs::FileExt;
        let unit = unit();
        let coming = Coming::of(&section(&[0, unit], 2 * unit), move |path, at| {
            let file = std::fs::OpenOptions::new().write(true).open(path);
            let file = file.expect("the test's own file");
            file.write_all_at(&[0xF4], (AT + at + unit - 1) as u64)
                .expect("written");
            true
        });
        let said = coming.code.brings(0).expect_err("another byte lies there");
        assert!(said.to_string().contains("does not hold"), "{said}");
        assert_eq!((coming.runs(0), coming.mapped()), (false, 0));
    }

    #[test]
    fn entries_come_with_all_that_lies_in_front_of_the_bodies() {
        let arch = Arch::host().expect("a target with a loader");
        let section = crate::fixture::entry_section(arch, [5; 32], &[1, 2], 7, &[3]);
        let section = section.expect("a target with a loader");
        let body = section.to_bytes().expect("a section");
        let tables = Tables::parse(&body).expect("its tables");
        let coming = Coming::of(&(body, tables), |_, _| true);
        let mut ctx = Context::new(100, 10);
        assert_eq!(coming.code.call(0, &mut ctx, &[35]), None);
        assert_eq!(coming.code.entry_address(0), None);
        coming.code.brings_the_entries().expect("the entries");
        assert_eq!(coming.asked().len(), 1);
        for entry in 0..2 {
            assert_eq!(coming.code.call(entry, &mut ctx, &[35]), Some((0, 42)));
            assert!(coming.code.entry_address(entry).is_some());
        }
        // The body lies in the same piece, and it's asked for by itself.
        assert!(!coming.runs(0));
        coming.code.brings(0).expect("the body");
        assert_eq!((coming.runs(0), coming.asked()), (true, vec![]));
    }

    #[test]
    fn there_is_room_for_what_lies_in_the_file_and_can_be_mapped() {
        let refused = |offset, len| {
            let (_keep, file) = file_with(AT, &[0xC3; 100]);
            let refused = Mapped::room_for(file, offset, len);
            refused.map(drop).expect_err("no room for that")
        };
        assert!(matches!(refused(AT as u64, 0), MapError::Empty));
        let odd = refused(1, 10);
        assert!(matches!(odd, MapError::NotPageAligned { .. }), "{odd}");
        for (offset, len) in [(AT as u64, 101), (0, AT + 101), (2 * AT as u64, 1)] {
            let past = refused(offset, len);
            assert!(matches!(past, MapError::PastEnd { .. }), "{past}");
        }
    }

    #[test]
    fn code_in_pieces_is_held_to_its_tables() {
        let whole = section(&[0], 100);
        let armed = |piece: usize, change: fn(&mut Tables)| {
            let (_keep, file) = file_with(AT, &whole.0);
            let (mapped, lies) = Mapped::room_for(file, AT as u64, 100).expect("room");
            let mut tables = whole.1.clone();
            change(&mut tables);
            // SAFETY: nobody says of any piece that it's right, so none is ever mapped.
            let armed =
                unsafe { mapped.arm_in_pieces(lies, &tables, piece, Box::new(|_, _| false)) };
            armed.map(|code| assert!(code.brings(0).is_err()))
        };
        assert!(armed(4096, |_| ()).is_ok());
        assert!(armed(4097, |_| ()).is_err());
        assert!(armed(4096, |tables| tables.code_len = 99).is_err());
        assert!(armed(4096, |tables| tables.bodies[0].offset = 100).is_err());
        assert!(armed(4096, |tables| tables.bodies[0].resumes.clear()).is_err());
        assert!(armed(4096, |tables| {
            tables.arch = match tables.arch {
                Arch::X86_64 => Arch::Aarch64,
                Arch::Aarch64 => Arch::X86_64,
            }
        })
        .is_err());
    }
}
