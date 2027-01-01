// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! What may be done with the memory of a cig that runs, as the system has it: nothing in it can be
//! written and run, and the part whose addresses were made right when it was loaded can't be written
//! any more, as the program's headers ask (RELRO). A loader does that for a dynamic program. A static
//! one does it itself (`src/begin.rs`), and up to 1.26.0 nobody did.
//!
//! `CIG_MMAP_BIN=<a cig>` holds another build to it, a release for one.

#![cfg(all(target_os = "linux", target_pointer_width = "64"))]

use std::path::PathBuf;
use std::process::Command;

fn cig() -> PathBuf {
    let named = std::env::var_os("CIG_MMAP_BIN");
    named.map_or_else(|| env!("CARGO_BIN_EXE_cig").into(), PathBuf::from)
}

/// A little-endian number of `size` bytes at `at`.
fn number(data: &[u8], at: usize, size: usize) -> usize {
    let mut bytes = [0; 8];
    bytes[..size].copy_from_slice(&data[at..at + size]);
    usize::from_le_bytes(bytes)
}

/// The parts of the program in `data`: kind, place in the file, address, and bytes in memory.
fn parts(data: &[u8]) -> Vec<(usize, usize, usize, usize)> {
    let (at, count) = (number(data, 32, 8), number(data, 56, 2));
    let part = |n| at + n * 56;
    (0..count)
        .map(part)
        .map(|p| {
            (
                number(data, p, 4),
                number(data, p + 8, 8),
                number(data, p + 16, 8),
                number(data, p + 40, 8),
            )
        })
        .collect()
}

#[test]
fn nothing_is_written_and_run_and_what_was_relocated_is_closed() {
    const LOAD: usize = 1;
    const RELRO: usize = 0x6474_e552;
    let dir = tempfile::tempdir().expect("a folder");
    let script = dir.path().join("maps.cig");
    std::fs::write(&script, "exhale fs.read_text(\"/proc/self/maps\")\n").expect("a script");
    let cig = cig().canonicalize().expect("a cig");
    for engine in ["vm", "tree"] {
        let run = Command::new(&cig)
            .args(["run", "--engine", engine])
            .arg(&script)
            .env("HOME", dir.path())
            .env("CIG_SEAL_KEY", "file")
            .output()
            .expect("it runs");
        assert!(run.status.success(), "{run:?}");
        let maps = String::from_utf8(run.stdout).expect("text");
        let lines: Vec<(usize, usize, &str, bool)> = maps
            .lines()
            .filter_map(|line| {
                let mut words = line.split_whitespace();
                let (from, to) = words.next()?.split_once('-')?;
                let at = |text| usize::from_str_radix(text, 16).ok();
                let rights = words.next()?;
                let own = line.ends_with(cig.to_str().expect("a name"));
                Some((at(from)?, at(to)?, rights, own))
            })
            .collect();
        assert!(lines.len() > 5, "{maps}");
        for (from, _, rights, _) in &lines {
            let both = rights.contains('w') && rights.contains('x');
            assert!(!both, "{from:#x} can be written and run:\n{maps}");
        }

        let data = std::fs::read(&cig).expect("its bytes");
        let parts = parts(&data);
        let first = parts.iter().find(|p| p.0 == LOAD && p.1 == 0);
        let said = first.expect("a part that the file begins with").2;
        let begins = lines.iter().filter(|l| l.3).map(|l| l.0).min();
        let moved = begins.expect("its own memory") - said;
        let relro = parts.iter().find(|p| p.0 == RELRO);
        let relro = relro.expect("a part to be closed");
        // Whole pages of the smallest kind: what the last one shares with others stays open.
        let (from, end) = (moved + relro.2, (moved + relro.2 + relro.3) & !0xffff);
        assert!(end > from, "nothing of it fills a page");
        for (start, stop, rights, _) in &lines {
            let open = rights.contains('w') && *start < end && *stop > from;
            assert!(
                !open,
                "{start:#x} to {stop:#x} can still be written:\n{maps}"
            );
        }
    }
}
