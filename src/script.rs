// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! A script as a process holds it: its path, its text, and what kind of
//! file the text came from, all from one open.
//!
//! A regular file gives every reader the same text. A pipe, a named pipe,
//! a process substitution or a device gives its text once, to whoever reads
//! it first: a second open finds nothing, or waits for a writer that never
//! comes. So a command opens its script once ([`ScriptText::read`]) and
//! hands what it read to everything that needs it: the pin is read from the
//! text that then runs. Nothing here gives the text a second time.
//!
//! The path is handed on where the script is a file alone: to the child
//! that lowers it for the next run, and to a pass that vouches for the
//! script's own file.
//!
//! What cannot be done from one read is refused where it would happen,
//! with [`stream_refusal`] (E810): another cig that would have to read the
//! script again, native code a later run would have to find by it, a pin
//! written back into it.

use crate::diagnostics::Diagnostic;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Scripts larger than this are not scripts; a device like /dev/zero would
/// otherwise be read forever.
pub const MAX_SCRIPT_BYTES: u64 = 64 * 1024 * 1024;

/// A script's text with where it came from. It is made by reading and in no
/// other way, it is not cloned, and its fields are its own: what holds one
/// holds the one read of that script.
#[derive(Debug)]
pub struct ScriptText {
    path: PathBuf,
    text: String,
    once: bool,
    standard_input: bool,
    pin: std::cell::OnceCell<Result<Option<crate::pin::Pin>, String>>,
}

impl ScriptText {
    /// Open `path` once and read all of it: valid UTF-8, and no more than
    /// a script is. What kind of file it is, is asked of the open file, not
    /// of the path a second time. The error is the operating system's, or
    /// says which of the two a script has to be.
    pub fn read(path: &Path) -> std::io::Result<ScriptText> {
        let file = std::fs::File::open(path)?;
        // A file whose kind cannot be asked is taken for one that is read
        // once: nothing is then left to a second read.
        let meta = file.metadata().ok();
        let once = shares_its_position(path)
            || meta.as_ref().is_none_or(|meta| !meta.file_type().is_file());
        let standard_input = names_standard_input(path) || (once && is_standard_input(&file));
        // Room for all of it, and for a last read that finds the end: with
        // none the text comes in pieces of 32 bytes, 64, 128.
        let len = meta.map_or(0, |meta| meta.len()).min(MAX_SCRIPT_BYTES);
        let mut buf = Vec::with_capacity(usize::try_from(len).unwrap_or(0) + 64);
        file.take(MAX_SCRIPT_BYTES + 1).read_to_end(&mut buf)?;
        if buf.len() as u64 > MAX_SCRIPT_BYTES {
            return Err(std::io::Error::other(
                "larger than 64 MiB, which no script is",
            ));
        }
        let text = String::from_utf8(buf).map_err(|_| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "stream did not contain valid UTF-8",
            )
        })?;
        Ok(ScriptText {
            path: path.to_path_buf(),
            text,
            once,
            standard_input,
            pin: std::cell::OnceCell::new(),
        })
    }

    /// The path the script was given by.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The text that was read.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The pin that governs the script ([`crate::pin::pin_for`]), or why it
    /// cannot be read. It is looked for the first time it is asked for, in
    /// the text and then in every folder above the script, and once.
    pub fn pin(&self) -> &Result<Option<crate::pin::Pin>, String> {
        self.pin
            .get_or_init(|| crate::pin::pin_for(&self.path, &self.text))
    }

    /// Was the text read from something that gives it once (a pipe, a named
    /// pipe, a process substitution, a device)? Then no other process and
    /// no later run can read the script by its path, and nothing is kept
    /// that only its path would find again.
    pub fn once(&self) -> bool {
        self.once
    }

    /// Was the script read from standard input: by one of its names
    /// (`/dev/stdin`, `/dev/fd/0`, `/proc/self/fd/0`), or from a stream
    /// that is the same one as descriptor 0 under another name?
    pub fn from_standard_input(&self) -> bool {
        self.standard_input
    }
}

/// Does `path` name a descriptor a process has open, and no file of its
/// own: `/dev/stdin`, `/dev/fd/N`, `/proc/self/fd/N`? What lies behind one
/// is one command's: a pipe, or a file its shell opened for it.
pub fn names_a_descriptor(path: &Path) -> bool {
    if !cfg!(unix) {
        return false;
    }
    let in_proc = path.starts_with("/proc") && path.iter().any(|part| part == "fd");
    path == Path::new("/dev/stdin") || path.starts_with("/dev/fd") || in_proc
}

/// Is what `path` gives read from where a descriptor stands, so that a
/// second open goes on where the first one ended? A descriptor's name does
/// on macOS and the BSDs, for a redirected file as for a pipe; Linux opens
/// the file behind it anew.
fn shares_its_position(path: &Path) -> bool {
    cfg!(not(target_os = "linux")) && names_a_descriptor(path)
}

/// Is `path` one of the names of standard input? A regular file redirected
/// there is opened anew under such a name on Linux and shares the
/// descriptor's position elsewhere, so the name is what says it.
fn names_standard_input(path: &Path) -> bool {
    cfg!(unix)
        && ["/dev/stdin", "/dev/fd/0", "/proc/self/fd/0"]
            .iter()
            .any(|name| path == Path::new(name))
}

/// Is `file` the same file as descriptor 0 (the same device and inode)?
#[cfg(unix)]
fn is_standard_input(file: &std::fs::File) -> bool {
    use std::os::fd::AsFd;
    use std::os::unix::fs::MetadataExt;
    let Ok(stdin) = std::io::stdin().as_fd().try_clone_to_owned() else {
        return false;
    };
    match (file.metadata(), std::fs::File::from(stdin).metadata()) {
        (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
        _ => false,
    }
}

#[cfg(not(unix))]
fn is_standard_input(_: &std::fs::File) -> bool {
    false
}

/// Set once the script of this process's run has turned out to be what
/// standard input was.
static STANDARD_INPUT_WAS_THE_SCRIPT: AtomicBool = AtomicBool::new(false);

/// A run says that its script came from standard input: nothing is left
/// there for the script to read.
pub fn standard_input_was_the_script() {
    STANDARD_INPUT_WAS_THE_SCRIPT.store(true, Ordering::Relaxed);
}

/// Did this process's script come from standard input? `stdin()` asks
/// before it reads.
pub fn standard_input_is_spent() -> bool {
    STANDARD_INPUT_WAS_THE_SCRIPT.load(Ordering::Relaxed)
}

/// E810: a command that needs the script to be a file was given a stream.
/// `need` says what the command would do with a file, `lack` what cannot
/// be done with `path`, and `hint` what to type next. Nothing has run and
/// nothing is kept where this is said.
pub fn stream_refusal(path: &Path, need: &str, lack: &str, hint: &str) -> Diagnostic {
    crate::diagnostics::usage(format!(
        "{need}, but {} is a stream and {lack}",
        path.display()
    ))
    .code("E810")
    .with_subject(path.display().to_string())
    .with_hint(hint)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_read_whole_and_can_be_read_again() {
        let tmp = tempfile::tempdir().expect("a scratch folder");
        let path = tmp.path().join("s.cig");
        std::fs::write(&path, "exhale \"hi\"\n").expect("a script");
        let script = ScriptText::read(&path).expect("it reads");
        assert_eq!(script.text(), "exhale \"hi\"\n");
        assert_eq!(script.path(), path);
        assert!(!script.once());
        assert!(!script.from_standard_input());
    }

    #[test]
    fn the_pin_is_looked_for_once_and_kept() {
        let tmp = tempfile::tempdir().expect("a scratch folder");
        let path = tmp.path().join("s.cig");
        let beside = tmp.path().join(".cig-version");
        std::fs::write(&path, "exhale 1\n").expect("a script");
        std::fs::write(&beside, ">=1.2\n").expect("a version file");
        let script = ScriptText::read(&path).expect("it reads");
        let found = script.pin().clone().expect("it is one").expect("a pin");
        assert_eq!(
            found.source,
            crate::pin::Source::VersionFile(beside.clone())
        );
        std::fs::remove_file(&beside).expect("gone");
        assert_eq!(script.pin().as_ref().ok(), Some(&Some(found)));
        // Another read of the script looks for itself.
        let again = ScriptText::read(&path).expect("it reads");
        assert_eq!(again.pin(), &Ok(None));
        std::fs::write(&beside, "not a version\n").expect("a version file");
        let bad = ScriptText::read(&path).expect("it reads");
        let why = bad.pin().as_ref().expect_err("no version");
        assert!(why.contains(".cig-version"), "{why}");
    }

    #[test]
    fn a_script_of_any_length_is_read_whole() {
        let tmp = tempfile::tempdir().expect("a scratch folder");
        let path = tmp.path().join("s.cig");
        for len in [0, 1, 31, 32, 33, 63, 64, 65, 8_191, 8_192, 8_193, 100_000] {
            let text: String = ('a'..='z').cycle().take(len).collect();
            std::fs::write(&path, &text).expect("a script");
            let script = ScriptText::read(&path).expect("it reads");
            assert!(
                script.text() == text,
                "{len} bytes were not read as written"
            );
        }
    }

    #[test]
    fn what_is_not_a_script_is_refused_in_the_words_it_always_was() {
        let tmp = tempfile::tempdir().expect("a scratch folder");
        let missing = ScriptText::read(&tmp.path().join("nope.cig")).expect_err("no such file");
        assert_eq!(missing.kind(), std::io::ErrorKind::NotFound);
        let path = tmp.path().join("latin1.cig");
        std::fs::write(&path, b"exhale \"caf\xe9\"\n").expect("a script");
        let not_text = ScriptText::read(&path).expect_err("not UTF-8");
        assert_eq!(not_text.kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(not_text.to_string(), "stream did not contain valid UTF-8");
    }

    #[cfg(unix)]
    #[test]
    fn a_device_is_read_once_and_one_without_end_is_no_script() {
        let null = ScriptText::read(Path::new("/dev/null")).expect("it reads");
        assert_eq!(null.text(), "");
        assert!(null.once());
        let zero = ScriptText::read(Path::new("/dev/zero")).expect_err("no end");
        assert_eq!(zero.to_string(), "larger than 64 MiB, which no script is");
    }

    #[cfg(unix)]
    #[test]
    fn standard_input_is_known_by_its_names() {
        for name in ["/dev/stdin", "/dev/fd/0", "/proc/self/fd/0"] {
            assert!(names_standard_input(Path::new(name)), "{name}");
        }
        for name in ["stdin", "/dev/fd/3", "/dev/stdin.cig", "/proc/self/fd/1"] {
            assert!(!names_standard_input(Path::new(name)), "{name}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_descriptors_name_is_told_from_a_file_beside_it() {
        for name in [
            "/dev/stdin",
            "/dev/fd/0",
            "/dev/fd/63",
            "/proc/self/fd/3",
            "/proc/4711/fd/0",
        ] {
            assert!(names_a_descriptor(Path::new(name)), "{name}");
            // Only Linux opens what lies behind it anew.
            let shares = shares_its_position(Path::new(name));
            assert_eq!(shares, cfg!(not(target_os = "linux")), "{name}");
        }
        for name in [
            "s.cig",
            "/dev/shm/s.cig",
            "/dev/stdin.cig",
            "/proc/self/environ",
            "/home/fd/s.cig",
        ] {
            assert!(!names_a_descriptor(Path::new(name)), "{name}");
            assert!(!shares_its_position(Path::new(name)), "{name}");
        }
    }

    #[test]
    fn the_refusal_names_the_path_and_what_to_do() {
        let d = stream_refusal(
            Path::new("/dev/fd/63"),
            "the script would go to another cig",
            "that cig could not read it again",
            "save the script to a file and run that",
        );
        assert_eq!(d.code, "E810");
        assert_eq!(
            d.message,
            "the script would go to another cig, but /dev/fd/63 is a stream and that cig could not read it again"
        );
        assert_eq!(
            d.hint.as_deref(),
            Some("save the script to a file and run that")
        );
    }
}
