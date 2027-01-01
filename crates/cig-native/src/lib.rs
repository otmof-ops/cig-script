// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! # cig-native
//!
//! What a cig program and the compiler that built it agree on about
//! native code: the `native` section's layout, the context native code
//! shares with the VM, and the loader that maps a section's code from
//! the program's own file and calls it.
//!
//! A program built at stage `c` is a stage `b` program (its script as
//! bytecode, run by the VM) with one more section, `native`: machine
//! code for some of its functions, each compiled for one row of argument
//! types. The VM calls an entry when a call's arguments are of its row,
//! and runs the bytecode otherwise, and whenever the code cannot be
//! loaded.
//!
//! - [`mod@format`]: the section's body ([`Section`], [`Tables`], [`Entry`],
//!   [`Site`], [`Body`], [`Placed`], [`Rule`]), written by [`Section::to_bytes`] and
//!   read by [`Tables::parse`] and [`Section::parse`]. A body is hostile
//!   data to the reader. No `unsafe`.
//! - [`mod@cache`]: an entry of the tin's native cache, where
//!   `cig cherry warm` keeps a script's bodies for later runs: a header,
//!   a row for each body and a section ([`cache::Entry`],
//!   [`cache::Header`], [`cache::Row`], [`cache::Versions`]). The layout,
//!   and nothing that needs a key. An entry is hostile data to the
//!   reader. No `unsafe`.
//! - [`Context`]: the 184 bytes native code and the VM share for one
//!   call (interface 2: with the frame, the helpers and the host added
//!   for bodies; interface 7: with where a body is in its calls in place;
//!   interface 11: with the calls' records, and what a body finds of each
//!   function).
//! - [`mod@layout`]: where the context's fields and the helpers' lie
//!   for native code, as constants: the layout of the 64-bit targets,
//!   the same numbers in every build of the crate, for a code generator
//!   on any host.
//! - [`mod@value`]: what native code knows of a value in a frame
//!   (interface 4): its size, where its tag and payload are, and the tag number
//!   of each kind of value a register can carry. [`value::agrees`]
//!   holds a runtime's value type to these constants.
//! - [`mod@block`]: what native code knows of the block a value points to
//!   (interface 10): where every kind counts its holders, and where a list's
//!   and a map's items lie. The runtime's own types are held to these constants
//!   when it is compiled, and [`block::counts`] and [`block::shares`] hold the
//!   blocks of Rust's library to them. And what it writes to a new one that the
//!   runtime made for it to fill (interface 14).
//! - [`mod@frames`]: the records of the calls a machine is in ([`Frame`]),
//!   and what machine code leaves there of a call it makes by itself; and a
//!   row for each function, with the body it may enter so (interface 11). And
//!   what nobody leaves in the registers of a call (interface 15), and how a
//!   call hands over its arguments and its result (interface 16).
//! - [`loader::Stop::Raised`]: where an error was raised says which `try` takes it, so
//!   a body opens and closes none where that is all there is to know (interface 16).
//! - [`mod@tagset`]: a set of value tags in a 16-bit word. One set
//!   over the eleven tags, with bit-OR for the lattice's join, for the
//!   proven, observed and guessed types that cross the boundary.
//! - [`mod@profile`]: the bytes of a profile, which is what earlier runs
//!   of a module found warm, what their sites saw, where their samples
//!   fell and what marks their native code left
//!   ([`profile::Profile`]), written by [`profile::Profile::to_bytes`]
//!   and read by [`profile::Profile::from_bytes`]. A set in it is
//!   [`mod@tagset`]'s own bits. The layout, and nothing that needs a
//!   key or a file; the reader takes nothing in the bytes on trust. No
//!   `unsafe`.
//! - [`loader`]: [`Mapped`], a section's code mapped read and execute
//!   from a file, [`Code`], a mapping whose entries and bodies can be
//!   called, the helpers' table ([`Helpers`], [`Host`]) that stands
//!   between native code and the runtime, the one calling convention
//!   all of that is declared with on a processor ([`loader::EntryFn`],
//!   [`loader::BodyFn`], [`loader::CONVENTION`]), and
//!   [`loader::sealed`], a memory file sealed against every change, for
//!   code that lies in no file of its own.
//! - [`mod@text`]: [`text::Text`], a counted string of one word. The
//!   runtime's string: with it a value is two words.
//!
//! - [`mod@place`]: a function that starts on a line of the processor's.
//!
//! Every `unsafe` block of the crate is in [`loader`], in [`mod@value`], in
//! [`mod@block`], in [`mod@frames`], in [`mod@text`] and in [`mod@place`]; and
//! in what the runtime's tests have in place of machine code.
//!
//! ## Trust
//!
//! No check makes bytes safe to run. So the crate separates what it can
//! do safely from what the caller has to answer for:
//!
//! - **Mapping is safe.** [`Mapped::map`] gives back nothing but the
//!   mapping's length: no reference into it and no way to run it.
//! - **Sealing is safe.** [`loader::sealed`] gives back a memory file
//!   that holds the bytes it was handed and can no longer change. It
//!   maps nothing.
//! - **Arming is the caller's word.** [`Mapped::arm`] is `unsafe`: its
//!   caller vouches that the bytes are the code generator's for this
//!   machine and that the file will not change underneath. It checks
//!   what can be checked: the mapping holds exactly the bytes the caller
//!   read and verified, and every entry lies in them on an instruction
//!   boundary.
//! - **Calling is checked.** [`Code::call`] takes an entry's index and
//!   exactly as many argument slots as that entry reads, or runs
//!   nothing.
//!
//! The mapping is read and execute, private, and of the code alone:
//! never writable, never anonymous, never changed with `mprotect`. That
//! holds for code mapped from a sealed memory file as for code mapped
//! from a program's own: the memory file is filled before it is sealed,
//! and sealed before it is mapped.
//!
//! A [`text::Text`] asks nothing of its caller: every way to make one is
//! safe, and its module says what its `unsafe` rests on.
//!
//! ## Targets
//!
//! The loader is built for Linux on x86-64 and aarch64, with 64-bit
//! pointers. On every other target the crate compiles, the formats are
//! whole, and [`Mapped::map`] and [`loader::sealed`] return
//! [`MapError::Unsupported`]. The calling convention is the processor's
//! and not the system's (System V's on x86-64, AAPCS64 on aarch64), and
//! the functions between native code and a [`Host`] are compiled with it
//! on every target. The context's and the helpers' layout is
//! held to the one native code is compiled against only where pointers
//! are 64 bits: a 32-bit target compiles the types and never hands them
//! to native code. [`mod@layout`] states that layout on every target:
//! code made for x86-64 or aarch64 on a 32-bit host takes its offsets
//! from those constants, never from the host's own build of the types.

#![deny(unsafe_code)]
#![warn(missing_docs)]
#![cfg_attr(
    not(test),
    deny(clippy::panic, clippy::unwrap_used, clippy::expect_used)
)]

#[allow(unsafe_code)]
pub mod block;
#[doc(hidden)]
#[allow(unsafe_code)]
pub mod by_hand;
pub mod cache;
mod context;
#[doc(hidden)]
pub mod fixture;
pub mod format;
#[allow(unsafe_code)]
pub mod frames;
pub mod layout;
#[allow(unsafe_code)]
pub mod loader;
#[allow(unsafe_code)]
pub mod place;
pub mod profile;
#[allow(unsafe_code)]
pub mod room;
pub mod tagset;
#[allow(unsafe_code)]
pub mod text;
#[allow(unsafe_code)]
pub mod value;

pub use context::Context;
pub use format::{
    bodies_in, is_whole, op, Arch, Body, Entry, Exit, FormatError, Op, Placed, Rule, Section, Site,
    Tables, Ty, ALIGN, BODY_LEN, ENTRY_LEN, FOOTER_LEN, INTERFACE, MAGIC, MAX_ARGS, MAX_BODY_FRAME,
    MAX_FRAME, MAX_ROWS, PLACED_LEN, RESUME_LEN, SITE_LEN, VERSION,
};
pub use frames::Frame;
pub use loader::{
    ByKey, Came, Code, Compare, Helpers, Host, InFile, InTurn, Item, Laid, LaidDown, Lies,
    MapError, Mapped, Record, Stop,
};
