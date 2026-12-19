// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! The profile's reader never panics on any bytes the fuzzer makes up,
//! and bytes it takes are the one encoding of their profile: written
//! back, they are the same bytes. Merged with itself, or with a profile
//! that holds nothing, a profile is still those bytes.
//!
//! Bytes that hold two profiles end to end are split where the second
//! starts, and the two are merged: the same bytes either way round, the
//! same again when one is merged in a second time, and a mismatch
//! refused both ways with nothing changed.

#![no_main]

use cig_native::profile::Profile;
use libfuzzer_sys::fuzz_target;

/// `a` with `b` merged in, when they merge.
fn merged(a: &Profile, b: &Profile) -> Option<Profile> {
    let mut out = a.clone();
    out.merge(b).ok().map(|()| out)
}

/// What holds of every profile the reader takes from `data`.
fn one(profile: &Profile, data: &[u8]) {
    assert_eq!(profile.check(), Ok(()));
    assert_eq!(profile.to_bytes().as_deref(), Ok(data));
    let twice = merged(profile, profile);
    assert_eq!(twice.as_ref(), Some(profile));
    let nothing = Profile {
        functions: Vec::new(),
        ..profile.clone()
    };
    assert_eq!(merged(profile, &nothing).as_ref(), Some(profile));
    assert_eq!(merged(&nothing, profile).as_ref(), Some(profile));
}

/// What holds of every two profiles the reader takes.
fn two(a: &Profile, b: &Profile) {
    let mut ab = a.clone();
    let mut ba = b.clone();
    match ab.merge(b) {
        Err(why) => {
            // Refused the same both ways, and nothing changed.
            assert_eq!(ab, *a);
            assert_eq!(ba.merge(a), Err(why));
            assert_eq!(ba, *b);
        }
        Ok(()) => {
            assert_eq!(ba.merge(a), Ok(()));
            // Two profiles the writer takes merge to one it takes, the
            // same either way round, and to what those bytes read as.
            let bytes = ab.to_bytes();
            assert!(bytes.is_ok());
            assert_eq!(ba.to_bytes(), bytes);
            let read = Profile::from_bytes(bytes.as_deref().unwrap_or(&[]));
            assert_eq!(read.as_ref(), Ok(&ab));
            // And either merged in again changes nothing.
            assert_eq!(merged(&ab, a).as_ref(), Some(&ab));
            assert_eq!(merged(&ab, b).as_ref(), Some(&ab));
        }
    }
}

fuzz_target!(|data: &[u8]| {
    match Profile::from_bytes(data) {
        Ok(profile) => one(&profile, data),
        // Bytes after a profile's last record are refused at the byte
        // they start at, so two profiles end to end split there.
        Err(refused) => {
            let Some((first, second)) = data.split_at_checked(refused.at) else {
                return;
            };
            if let (Ok(a), Ok(b)) = (Profile::from_bytes(first), Profile::from_bytes(second)) {
                one(&a, first);
                one(&b, second);
                two(&a, &b);
            }
        }
    }
});
