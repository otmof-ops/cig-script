// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! A folder of the tin with one file a name: what the native cache
//! ([`super::nativecache`]), the kept profiles ([`super::profiles`]) and
//! the timed runs ([`super::paces`]) have alike. Each decides what a file
//! holds, how it is named and when it is of no more use; where a file
//! lies, how it gets there whole and what is ever counted or removed is
//! said here once.
//!
//! A file lies at `<state>/tin/<folder>/<first two hex>/<64 hex>`, as the
//! module cache lays its own out.

use super::modcache;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How old what a write that never finished left behind has to be for
/// [`Shelf::sweep`] to take it: older than any write still going.
pub(super) const LEFTOVER_AFTER: Duration = Duration::from_secs(3600);

/// The tin's folder under the state directory, as [`super::tin::dir`] has
/// it.
const TIN: &str = "tin";

/// What a folder holds, and what a sweep took: `entries` and `bytes` are
/// what is there, `removed` and `removed_bytes` what the sweep removed
/// (both 0 where nothing was swept).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub entries: u64,
    pub bytes: u64,
    pub removed: u64,
    pub removed_bytes: u64,
}

/// The folder of this name under the tin.
pub(super) struct Shelf(pub(super) &'static str);

pub(super) fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_dir())
}

impl Shelf {
    pub(super) fn root(&self) -> PathBuf {
        super::tin::dir().join(self.0)
    }

    /// Where the file named `name` lies.
    pub(super) fn path_of(&self, name: &[u8; 32]) -> PathBuf {
        // The digits go to the stack and the path grows once: a run with
        // no native entry pays for this and a `stat` and nothing else.
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut digits = [0u8; 64];
        for (pair, byte) in digits.chunks_exact_mut(2).zip(name) {
            pair[0] = HEX[usize::from(byte >> 4)];
            pair[1] = HEX[usize::from(byte & 15)];
        }
        let Ok(digits) = std::str::from_utf8(&digits) else {
            // Not reached: the digits are ASCII. No file lies at the folder.
            return self.root();
        };
        // `tin::dir()` and `root()` spelled out, so the path is allocated
        // once at its full length; a test holds the two to the same place.
        let mut path = super::runs::home_dir();
        path.reserve(TIN.len() + self.0.len() + digits.len() + 8);
        path.push(TIN);
        path.push(self.0);
        path.push(&digits[..2]);
        path.push(digits);
        path
    }

    /// Put a file in its place: written under a private temporary name in
    /// its folder and renamed over the file, so it appears whole or not
    /// at all and a reader holding the old file keeps it.
    pub(super) fn place(&self, name: &[u8; 32], bytes: &[u8]) -> io::Result<()> {
        match self.place_once(name, bytes) {
            // A sweep takes a folder it finds empty, and can find this
            // one empty between its making and the file's: once more.
            Err(e) if e.kind() == io::ErrorKind::NotFound => self.place_once(name, bytes),
            placed => placed,
        }
    }

    fn place_once(&self, name: &[u8; 32], bytes: &[u8]) -> io::Result<()> {
        let path = self.path_of(name);
        let shard = path.parent().unwrap_or(Path::new("."));
        modcache::private_dirs()
            .recursive(true)
            .create(super::tin::dir())?;
        modcache::own_dir(&self.root())?;
        modcache::own_dir(shard)?;
        let unique = modcache::nonce().ok_or_else(|| io::Error::other("no random number"))?;
        let tmp = shard.join(format!(".{}.{unique}.tmp", hex::encode(name)));
        let written = modcache::private_file(&tmp).and_then(|mut f| f.write_all(bytes));
        let placed = written.and_then(|()| fs::rename(&tmp, &path));
        if placed.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        placed
    }

    /// The folder's own files: a named one, or what a write that never
    /// finished left beside one. Only real folders are entered and only
    /// plain files are listed, never through a link, and a file with any
    /// other name is never counted or removed.
    pub(super) fn files(&self) -> Vec<(PathBuf, fs::Metadata)> {
        let mut out = Vec::new();
        for shard in self.folders() {
            let Ok(inner) = fs::read_dir(shard) else {
                continue;
            };
            for f in inner.flatten() {
                let path = f.path();
                if !(modcache::is_entry(&path) || modcache::is_leftover(&path)) {
                    continue;
                }
                if let Ok(meta) = fs::symlink_metadata(&path) {
                    if meta.file_type().is_file() {
                        out.push((path, meta));
                    }
                }
            }
        }
        out
    }

    /// The real folders in it.
    fn folders(&self) -> Vec<PathBuf> {
        let root = self.root();
        if !is_real_dir(&root) {
            return Vec::new();
        }
        let inside = fs::read_dir(&root).into_iter().flatten().flatten();
        inside
            .map(|entry| entry.path())
            .filter(|path| is_real_dir(path))
            .collect()
    }

    /// The files and their size.
    pub(super) fn stats(&self) -> Stats {
        let mut s = Stats::default();
        for (path, meta) in self.files() {
            if modcache::is_entry(&path) {
                s.entries += 1;
                s.bytes += meta.len();
            }
        }
        s
    }

    /// Remove each named file `goes` says of, which is told its place,
    /// what the system says of it and whether nobody read or wrote it for
    /// the module cache's 30 days ([`modcache::KEEP`]); what a write left
    /// behind more than an hour ago; and the folders left empty. A folder
    /// that still holds something stays, and so does anything that is no
    /// real folder.
    pub(super) fn sweep(&self, goes: impl Fn(&Path, &fs::Metadata, bool) -> bool) -> Stats {
        let mut s = Stats::default();
        for (path, meta) in self.files() {
            let old = |limit: Duration| modcache::age(&meta).is_some_and(|age| age > limit);
            if !modcache::is_entry(&path) {
                if old(LEFTOVER_AFTER) {
                    let _ = fs::remove_file(&path);
                }
                continue;
            }
            if goes(&path, &meta, old(modcache::KEEP)) && fs::remove_file(&path).is_ok() {
                s.removed += 1;
                s.removed_bytes += meta.len();
            } else {
                s.entries += 1;
                s.bytes += meta.len();
            }
        }
        for folder in self.folders() {
            // One that holds something is not removed.
            let _ = fs::remove_dir(folder);
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_files_place_is_under_its_folder_by_its_first_two_digits() {
        let shelf = Shelf("some-folder");
        for name in [[0u8; 32], [0xab; 32], std::array::from_fn(|i| i as u8 * 7)] {
            let digits = hex::encode(name);
            let says = shelf.root().join(&digits[..2]).join(&digits);
            assert_eq!(shelf.path_of(&name), says);
            assert!(says.starts_with(super::super::tin::dir()));
        }
    }
}
