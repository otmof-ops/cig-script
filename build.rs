// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2
//! The static x86_64 build of `cig` takes `memcpy` and `memmove` from
//! `crates/cig-copy`: musl's are the string instruction, which costs tens
//! of cycles to start however little it copies (cig-script#243, step 0).
//!
//! The linker is told to wrap the two names, so every reference in the
//! program, in its allocator and in the C library goes to `__wrap_memcpy`
//! and `__wrap_memmove`. A build where those are missing does not link.
//! `memcmp` and `bcmp` go the same way in every static build: musl compares
//! byte by byte on any processor (#388).
//! And the unwinder says nothing beside what a crash has to say
//! (`src/unwinding.rs`).
//! Only the `cig` binary is linked this way; every other target of the
//! package, and every other platform, keeps its C library's routines.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // Set by `scripts/build-release.py` for the cig that counts what it runs.
    println!("cargo::rustc-check-cfg=cfg(cig_counts_itself)");
    let cfg = |name: &str| std::env::var(name).unwrap_or_default();
    if cfg("CARGO_CFG_TARGET_ENV") == "musl" {
        for name in ["memcmp", "bcmp"] {
            println!("cargo:rustc-link-arg-bins=-Wl,--wrap={name}");
        }
        // 32-bit ARM unwinds in a way of its own.
        if cfg("CARGO_CFG_TARGET_POINTER_WIDTH") == "64" {
            println!("cargo:rustc-link-arg-bins=-Wl,--wrap=_Unwind_GetLanguageSpecificData");
        }
    }
    if cfg("CARGO_CFG_TARGET_ARCH") == "x86_64" && cfg("CARGO_CFG_TARGET_ENV") == "musl" {
        for name in ["memcpy", "memmove"] {
            println!("cargo:rustc-link-arg-bins=-Wl,--wrap={name}");
        }
        // It starts at `cig_entry` (`src/begin.rs`), which goes on in the C
        // library's start, and which reads the pointers of the program's data
        // from a packed table. A linker that has none says so, and links.
        println!("cargo:rustc-link-arg-bins=-Wl,--entry=cig_entry");
        println!("cargo:rustc-link-arg-bins=-Wl,-z,pack-relative-relocs");
    }
}
