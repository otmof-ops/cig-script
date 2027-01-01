// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! The names of cig's functions, for a crash report.
//!
//! A linker leaves them in a table of 2.5 MB: a seventh of cig, and of every
//! program that is made with it. A release on Linux has them packed instead,
//! 0.2 MB in a section of its file that nobody loads
//! (`scripts/build-release.py`), and only a cig that crashes reads them, here.
//! Any other build has the linker's table, where std finds the names.

use std::backtrace::Backtrace;

/// This module's function that takes the backtrace, as the table names it.
const TAKEN_BY: &str = "cigscript::crash::names::backtrace";

/// Who called whom, down to the caller of this: std's own text, a number and
/// a name on each line.
#[inline(never)]
pub(super) fn backtrace() -> String {
    let taken = Backtrace::force_capture();
    let here = backtrace as fn() -> String as usize;
    // With `#` std says where each of them is, whether it has a name or not.
    packed()
        .and_then(|table| with_names(&format!("{taken:#}"), &table, here))
        .unwrap_or_else(|| taken.to_string())
}

/// The places in std's long `text` as the functions of `table` they lie in,
/// from the caller of [`backtrace`] on, which is at `here`. The table has a
/// line for each function: how much further on than the last one it begins,
/// and its name. Where nothing has a name there's none in the line.
fn with_names(text: &str, table: &str, here: usize) -> Option<String> {
    let mut begins = 0;
    let functions: Vec<(usize, &str)> = table
        .lines()
        .filter_map(|line| {
            let (further, name) = line.split_once(' ')?;
            begins += usize::from_str_radix(further, 16).ok()?;
            Some((begins, name))
        })
        .collect();
    // Where the program was loaded, beside where its file says it lies.
    let own = functions.iter().find(|(_, name)| *name == TAKEN_BY)?.0;
    let moved = here.checked_sub(own)?;
    let name = |at: usize| {
        // `at` is where it goes on once the call is over. That may be the
        // next function already, where a call never comes back.
        let called = at.checked_sub(moved + 1)?;
        let behind = functions.partition_point(|(begins, _)| *begins <= called);
        let name = functions.get(behind.checked_sub(1)?)?.1;
        // The half of it that never ran while the release was trained.
        let name = name.strip_suffix(" (.cold)").unwrap_or(name);
        (!name.is_empty()).then_some(name)
    };
    // `  12:     0x55d0c8a3f1c2 - <unknown>`
    let places = text.lines().filter_map(|line| {
        let place = line.split_once(": ")?.1.split_once(" - ")?.0;
        usize::from_str_radix(place.trim().strip_prefix("0x")?, 16).ok()
    });
    let names = places.map(|at| name(at).unwrap_or("<unknown>"));
    Some(
        names
            .skip_while(|name| *name != TAKEN_BY)
            .skip(1)
            .enumerate()
            .map(|(n, name)| format!("{n:4}: {name}\n"))
            .collect(),
    )
}

/// The table that this program's file has, if it has one.
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
fn packed() -> Option<String> {
    let file = std::fs::File::open("/proc/self/exe").ok()?;
    section(&file, b".cig.names")
}

#[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
fn packed() -> Option<String> {
    None
}

/// What the section `name` of a 64-bit ELF file says, unpacked.
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
fn section(file: &std::fs::File, name: &[u8]) -> Option<String> {
    use std::io::Read;
    use std::os::unix::fs::FileExt;
    /// More than a hundred times what it takes.
    const TOO_LONG: u64 = 64 << 20;
    fn number<const N: usize>(bytes: &[u8], at: usize) -> Option<[u8; N]> {
        bytes.get(at..at + N)?.try_into().ok()
    }
    let word = |bytes: &[u8], at| number(bytes, at).map(u64::from_le_bytes);
    let half = |bytes: &[u8], at| number(bytes, at).map(u16::from_le_bytes).map(usize::from);
    let read = |at: u64, length: u64| {
        let mut bytes = vec![0; usize::try_from(length).ok().filter(|_| length < TOO_LONG)?];
        file.read_exact_at(&mut bytes, at).ok().map(|()| bytes)
    };
    let head = read(0, 64)?;
    if !head.starts_with(b"\x7fELF\x02\x01") {
        return None;
    }
    let (size, count) = (half(&head, 58)?.max(64), half(&head, 60)?);
    let headers = read(word(&head, 40)?, (size * count) as u64)?;
    let place = |n: usize| {
        let header = headers.get(n * size..)?;
        Some((word(header, 24)?, word(header, 32)?))
    };
    let (at, length) = place(half(&head, 62)?)?;
    let names = read(at, length)?;
    let is_it = |n: &usize| {
        let at = number(&headers, n * size).map(u32::from_le_bytes);
        let text = at.and_then(|at| names.get(at as usize..)?.strip_prefix(name));
        text.is_some_and(|rest| rest.first() == Some(&0))
    };
    let (at, length) = place((0..count).find(is_it)?)?;
    let mut text = String::new();
    flate2::read::ZlibDecoder::new(&read(at, length)?[..])
        .take(TOO_LONG)
        .read_to_string(&mut text)
        .ok()?;
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Three functions of the file, where a fourth begins that has no name.
    const TABLE: &str = "1000 _start\n\
        230 cigscript::crash::names::backtrace\n\
        100 cigscript::crash::install_hook::{closure#1}\n\
        80 cigscript::vm::Vm::run (.cold)\n\
        400 \n";

    #[test]
    fn each_place_gets_the_name_of_its_function() {
        // Loaded at 0x7000_0000. The third place is where the function before
        // it ended, with a call that doesn't come back.
        let text = "   0:         0x70001290 - <unknown>\n\
            \x20  1:         0x700013a0 - <unknown>\n\
            \x20  2:         0x70001330 - <unknown>\n\
            \x20  3:         0x700013b4 - <unknown>\n\
            \x20  4:         0x70001a00 - <unknown>\n\
            \x20  5:                0x0 - <unknown>\n";
        assert_eq!(
            with_names(text, TABLE, 0x7000_1230).as_deref(),
            Some(
                "   0: cigscript::crash::install_hook::{closure#1}\n\
                 \x20  1: cigscript::crash::names::backtrace\n\
                 \x20  2: cigscript::vm::Vm::run\n\
                 \x20  3: <unknown>\n\
                 \x20  4: <unknown>\n"
            )
        );
        // A table that doesn't know this module is another program's.
        assert_eq!(with_names(text, "1000 _start\n", 0x7000_1230), None);
    }

    /// What std writes is read as std writes it today.
    #[test]
    fn std_says_where_each_one_is() {
        #[inline(never)]
        fn takes() -> String {
            format!("{:#}", Backtrace::force_capture())
        }
        #[inline(never)]
        fn asks() -> String {
            let text = takes();
            std::hint::black_box(&text);
            text
        }
        let here = takes as fn() -> String as usize;
        let mut functions = [(here, TAKEN_BY), (asks as fn() -> String as usize, "asks")];
        functions.sort();
        let (mut table, mut last) = (String::new(), 0);
        for (n, (at, name)) in functions.into_iter().enumerate() {
            table += &format!("{:x} {name}\n", at - last);
            last = at;
            // Nobody says how long they are: neither is as long as this.
            let next = functions.get(n + 1).map_or(usize::MAX, |(at, _)| *at);
            if next - at > 0x1000 {
                table += "1000 \n";
                last += 0x1000;
            }
        }
        let said = with_names(&asks(), &table, here).expect("the table names this module");
        assert!(said.starts_with("   0: asks\n   1: "), "{said}");
    }

    /// A file with a section of ours, as a linker lays one out: the head, what
    /// the section has, the names of the sections, and where they all lie.
    #[cfg(all(target_os = "linux", target_pointer_width = "64"))]
    #[test]
    fn the_table_is_found_in_the_file() {
        use std::io::Write;
        let mut packed = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        packed.write_all(TABLE.as_bytes()).unwrap();
        let packed = packed.finish().unwrap();
        let names = b"\0.cig.names.more\0.cig.names\0.shstrtab\0";
        let (at_names, at_headers) = (64 + packed.len(), 64 + packed.len() + names.len());
        let header = |name: u32, at: usize, length: usize| {
            let mut header = [0; 64];
            header[..4].copy_from_slice(&name.to_le_bytes());
            header[24..32].copy_from_slice(&(at as u64).to_le_bytes());
            header[32..40].copy_from_slice(&(length as u64).to_le_bytes());
            header
        };
        let mut head = [0; 64];
        head[..6].copy_from_slice(b"\x7fELF\x02\x01");
        head[40..48].copy_from_slice(&(at_headers as u64).to_le_bytes());
        for (at, number) in [(58, 64u16), (60, 4), (62, 3)] {
            head[at..at + 2].copy_from_slice(&number.to_le_bytes());
        }
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(&head).unwrap();
        file.write_all(&packed).unwrap();
        file.write_all(names).unwrap();
        for header in [
            header(0, 0, 0),
            header(1, 64, 5),
            header(17, 64, packed.len()),
            header(28, at_names, names.len()),
        ] {
            file.write_all(&header).unwrap();
        }
        assert_eq!(section(&file, b".cig.names").as_deref(), Some(TABLE));
        assert_eq!(section(&file, b".cig.name"), None);
        // One that was cut off, and one that is no program at all.
        file.set_len(at_headers as u64 + 100).unwrap();
        assert_eq!(section(&file, b".cig.names"), None);
        file.set_len(3).unwrap();
        assert_eq!(section(&file, b".cig.names"), None);
    }

    /// This very program was linked as any other, and std finds the names.
    #[test]
    fn without_a_table_std_has_the_names() {
        assert_eq!(packed(), None);
        let said = backtrace();
        assert!(said.contains("without_a_table_std_has_the_names"), "{said}");
    }
}
