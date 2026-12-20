// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! Where the context's fields and the helpers' lie for native code: the
//! layout of the 64-bit targets, as constants.
//!
//! Native code is made for x86-64 and aarch64 ([`Arch`](crate::Arch)),
//! and reads [`Context`](crate::Context) and [`Helpers`](crate::Helpers)
//! by offset. The code generator writes those offsets into the code it
//! emits, and it runs on any machine: a compiler built for a 32-bit host
//! still makes code for a 64-bit target. So the offsets are stated here
//! as numbers, and they are the same in every build of this crate,
//! whatever the build's own pointer width. A code generator reads these.
//!
//! `offset_of!` and `size_of` on the two types say something else: the
//! layout of the build they are compiled in. That is this layout only
//! where pointers are 64 bits. With 32-bit pointers each pointer takes
//! four bytes, both types are smaller, and every field after a pointer
//! lies elsewhere.
//!
//! Where pointers are 64 bits, every constant is held to its field at
//! compile time, by the assertions beside each type: a field that moves
//! does not compile until its constant moves with it. In every build,
//! whatever its pointer width, the constants are also held to the 64-bit
//! layout written out field by field, so a constant taken from the
//! build's own types fails where pointers are narrower. A change to any
//! of these numbers is a change to the interface
//! ([`INTERFACE`](crate::INTERFACE)).
//!
//! A register's layout is stated the same way, in
//! [`mod@value`](crate::value): the 64-bit register, as numbers. The
//! size of the runtime's own value type is no substitute: with narrower
//! pointers it has another size.

/// The context's size: 80 bytes, aligned to 8.
pub const CONTEXT_SIZE: usize = 80;

/// Where [`Context::steps_left`](crate::Context::steps_left) is: an
/// `i64`.
pub const CONTEXT_STEPS_LEFT: usize = 0;

/// Where [`Context::depth_left`](crate::Context::depth_left) is: an
/// `i64`.
pub const CONTEXT_DEPTH_LEFT: usize = 8;

/// Where [`Context::site`](crate::Context::site) is: a `u32`.
pub const CONTEXT_SITE: usize = 16;

/// Where [`Context::flags`](crate::Context::flags) is: a `u32`.
pub const CONTEXT_FLAGS: usize = 20;

/// Where [`Context::left`](crate::Context::left) is: a `u64`.
pub const CONTEXT_LEFT: usize = 24;

/// Where [`Context::right`](crate::Context::right) is: a `u64`.
pub const CONTEXT_RIGHT: usize = 32;

/// Where [`Context::frame`](crate::Context::frame) is: a pointer of
/// eight bytes.
pub const CONTEXT_FRAME: usize = 40;

/// Where [`Context::helpers`](crate::Context::helpers) is: a pointer of
/// eight bytes, to a table laid out as the `HELPERS_` constants say.
pub const CONTEXT_HELPERS: usize = 48;

/// Where [`Context::host`](crate::Context::host) is: a pointer of eight
/// bytes. Native code never reads it; it is here so that the constants
/// name every field.
pub const CONTEXT_HOST: usize = 56;

/// Where [`Context::nest`](crate::Context::nest) is: a `u32`.
pub const CONTEXT_NEST: usize = 64;

/// Where [`Context::zero`](crate::Context::zero) is: a `u32`. Native
/// code never reads it; it is here so that the constants name every
/// field.
pub const CONTEXT_ZERO: usize = 68;

/// Where [`Context::sites`](crate::Context::sites) is: a pointer of
/// eight bytes.
pub const CONTEXT_SITES: usize = 72;

/// The size of the helpers' table: 72 bytes, nine function pointers of
/// eight bytes each.
pub const HELPERS_SIZE: usize = 72;

/// Where [`Helpers::run`](crate::Helpers::run) is.
pub const HELPERS_RUN: usize = 0;

/// Where [`Helpers::list`](crate::Helpers::list) is.
pub const HELPERS_LIST: usize = 8;

/// Where [`Helpers::again`](crate::Helpers::again) is.
pub const HELPERS_AGAIN: usize = 16;

/// Where [`Helpers::push`](crate::Helpers::push) is.
pub const HELPERS_PUSH: usize = 24;

/// Where [`Helpers::copy`](crate::Helpers::copy) is.
pub const HELPERS_COPY: usize = 32;

/// Where [`Helpers::clear`](crate::Helpers::clear) is.
pub const HELPERS_CLEAR: usize = 40;

/// Where [`Helpers::fields`](crate::Helpers::fields) is.
pub const HELPERS_FIELDS: usize = 48;

/// Where [`Helpers::quick`](crate::Helpers::quick) is.
pub const HELPERS_QUICK: usize = 56;

/// Where [`Helpers::elem`](crate::Helpers::elem) is.
pub const HELPERS_ELEM: usize = 64;

// What holds these numbers in every build, whatever its pointer width:
// the 64-bit layout written out field by field, each field after the one
// before it at that one's width (eight bytes for an `i64`, a `u64` or a
// pointer, four for a `u32`), and the helper table as nine slots of
// eight bytes. A constant taken from the build's own types
// (`size_of::<usize>()`, `offset_of!`) passes the assertions beside the
// types where pointers are 64 bits and fails here where they are not.
// The assertions that hold each constant to its field, and the list of
// every field, are beside the types (`context.rs`, `loader.rs`).
const _: () = {
    assert!(CONTEXT_STEPS_LEFT == 0);
    assert!(CONTEXT_DEPTH_LEFT == CONTEXT_STEPS_LEFT + 8);
    assert!(CONTEXT_SITE == CONTEXT_DEPTH_LEFT + 8);
    assert!(CONTEXT_FLAGS == CONTEXT_SITE + 4);
    assert!(CONTEXT_LEFT == CONTEXT_FLAGS + 4);
    assert!(CONTEXT_RIGHT == CONTEXT_LEFT + 8);
    assert!(CONTEXT_FRAME == CONTEXT_RIGHT + 8);
    assert!(CONTEXT_HELPERS == CONTEXT_FRAME + 8);
    assert!(CONTEXT_HOST == CONTEXT_HELPERS + 8);
    assert!(CONTEXT_NEST == CONTEXT_HOST + 8);
    assert!(CONTEXT_ZERO == CONTEXT_NEST + 4);
    assert!(CONTEXT_SITES == CONTEXT_ZERO + 4);
    assert!(CONTEXT_SIZE == CONTEXT_SITES + 8);

    assert!(HELPERS_RUN == 0);
    assert!(HELPERS_LIST == HELPERS_RUN + 8);
    assert!(HELPERS_AGAIN == HELPERS_LIST + 8);
    assert!(HELPERS_PUSH == HELPERS_AGAIN + 8);
    assert!(HELPERS_COPY == HELPERS_PUSH + 8);
    assert!(HELPERS_CLEAR == HELPERS_COPY + 8);
    assert!(HELPERS_FIELDS == HELPERS_CLEAR + 8);
    assert!(HELPERS_QUICK == HELPERS_FIELDS + 8);
    assert!(HELPERS_ELEM == HELPERS_QUICK + 8);
    assert!(HELPERS_SIZE == HELPERS_ELEM + 8);
};
