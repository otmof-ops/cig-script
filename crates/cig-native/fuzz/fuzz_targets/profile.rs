// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! The profile's reader never panics on any bytes the fuzzer makes up,
//! and bytes it takes are the one encoding of their profile
//! (`src/profile.rs`): written back, they are the same bytes, as long as
//! the profile says it is. Merged with itself, or with a profile that
//! holds nothing, a profile is still those bytes. What a compiler is
//! handed of it is a profile too, the same for a profile handed twice,
//! and with its marks dropped it names no maker and is still one.
//!
//! Bytes that hold two profiles end to end are split where the second
//! starts, and the two are merged: the same bytes either way round, the
//! same again when one is merged in a second time, and a mismatch
//! (marks of two makers among them) refused both ways with nothing
//! changed.

#![no_main]

use cig_native::profile::{Profile, Tried};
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
    assert_eq!(profile.encoded_len(), data.len());
    let twice = merged(profile, profile);
    assert_eq!(twice.as_ref(), Some(profile));
    // A profile of the same module, measured alike, that holds nothing
    // and so names no maker; judged as this one was, since two profiles
    // judged otherwise are, as one, not judged.
    let nothing = Profile {
        judged: profile.judged,
        ..Profile::new(
            profile.module,
            profile.quantum,
            profile.window,
            profile.warm,
        )
    };
    assert_eq!(merged(profile, &nothing).as_ref(), Some(profile));
    assert_eq!(merged(&nothing, profile).as_ref(), Some(profile));
    // What a compiler is handed is a profile, and the same when it is
    // handed on again.
    let handed = profile.for_compiler();
    assert_eq!(handed.judged, cig_native::profile::NOT_JUDGED);
    assert_eq!(handed.maker, cig_native::profile::NO_MAKER);
    assert_eq!(handed.check(), Ok(()));
    assert_eq!(handed.for_compiler(), handed);
    // All of its marks are handed on but one: a count of runs that began a
    // trial and had no answer, in which a compiler has nothing to read.
    let mut answered = profile.clone();
    for function in &mut answered.functions {
        if function.tried.answer().is_none() {
            function.tried = Tried::Never;
        }
    }
    assert_eq!(handed.functions, answered.functions);
    assert_eq!(handed.marked(), answered.marked());
    // Without its marks it names no maker, is still a profile, and
    // merges with any profile of the module, this one among them.
    let mut dropped = profile.clone();
    assert_eq!(dropped.drop_marks(), profile.marked());
    assert!(!dropped.marked());
    assert_eq!(dropped.check(), Ok(()));
    assert!(!dropped.drop_marks());
    assert_eq!(merged(&dropped, profile).as_ref(), Some(profile));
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
