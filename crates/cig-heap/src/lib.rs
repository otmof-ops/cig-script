// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2
//! The heap of cig's static builds.
//!
//! A release of cig for Linux is a static binary on musl, whose allocator is
//! slow under what an interpreter asks of it (cig-script#146), and under what
//! a compiler asks: `cig-cherry` spent a third of its time there. A `main.rs`
//! takes this one in its place with one line:
//!
//! ```
//! cig_heap::take!();
//! ```
//!
//! That is two things, on a musl target and on no other, where the line is
//! nothing:
//!
//! - **the global allocator**: mimalloc, asked the ordinary way for ordinary
//!   alignments ([`Mimalloc`], decision 0006);
//! - **the head of the heap in small pages** ([`head`]), where a pointer has
//!   64 bits: two functions that run before `main`. `head!` is those alone,
//!   for a binary that wraps the allocator in another.
//!
//! Neither is there because this crate is linked. Both are the binary's own,
//! named at its root: a program that links cig's library for another purpose
//! keeps its heap.

#[cfg(target_env = "musl")]
mod allocator;
#[cfg(target_env = "musl")]
pub use allocator::Mimalloc;

#[cfg(all(target_env = "musl", target_pointer_width = "64"))]
pub mod head;

/// This heap for a binary, whole. One line at the root of its `main.rs`.
#[macro_export]
macro_rules! take {
    () => {
        #[cfg(target_env = "musl")]
        #[global_allocator]
        static CIG_HEAP: $crate::Mimalloc = $crate::Mimalloc;
        $crate::head!();
    };
}

/// The head of the heap in small pages, for a binary whose allocator is
/// [`Mimalloc`] or wraps it: the two functions of [`head`], where the C
/// library runs them before `main`.
#[macro_export]
macro_rules! head {
    () => {
        #[cfg(all(target_env = "musl", target_pointer_width = "64"))]
        const _: () = {
            // First: before anything of mimalloc's runs, so before the page
            // map is mapped. (Built by clang, mimalloc's own constructor has
            // priority 101, just after this; built by gcc it has none and
            // runs last.)
            #[used]
            #[link_section = ".init_array.00100"]
            static BEFORE_MIMALLOC: extern "C" fn() = $crate::head::before_mimalloc;
            // Then, before `main` and the first allocation.
            #[used]
            #[link_section = ".init_array"]
            static SMALL_HEAD: extern "C" fn() = $crate::head::small_head;
        };
    };
}

// The tests are a binary that takes it.
#[cfg(test)]
take!();
