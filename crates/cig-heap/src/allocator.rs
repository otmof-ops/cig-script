// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

//! cig's allocator on its musl builds: mimalloc, asked the ordinary way for
//! ordinary alignments (cig-script#302).
//!
//! mimalloc has two ways in. `mi_malloc(size)` serves a block from the size
//! class `size` belongs to. `mi_malloc_aligned(size, alignment)` does the
//! same only when the class's block size is a power of two; for any other
//! size whose class has no block ready it allocates `size + alignment - 1`
//! from a larger class and hands back an aligned address inside that block
//! (`mi_malloc_is_naturally_aligned` and the fall back to over-allocation in
//! mimalloc's `src/alloc-aligned.c`). That is right for an alignment a block
//! would not have by itself, and a long way round for the alignments every
//! block has: about half of what cig allocates is of such a size, and each
//! of those took it.
//!
//! So this asks as Rust's own allocator asks the C library
//! (`library/std/src/sys/alloc/unix.rs`): the plain entry when the layout's
//! alignment is at most [`MIN_ALIGN`] and at most its size, the aligned entry
//! otherwise.
//!
//! Every `unsafe` block of cig's allocation is in this file. What each
//! relies on is one of two promises. The caller's, from the contract of
//! [`GlobalAlloc`]: a layout's size is not zero and its alignment is a power
//! of two; a pointer given back was returned by this allocator for that
//! layout and has not been freed. And mimalloc's, read in the sources the
//! `libmimalloc-sys` crate builds (mimalloc 3, `c_src/mimalloc/v3`):
//!
//! - A block is at least as large as was asked, or the answer is null, which
//!   is what `GlobalAlloc` wants for a failure (`src/alloc.c`).
//! - **A block of 16 bytes or more is aligned to 16.** `MI_MAX_ALIGN_SIZE`
//!   is 16 (`include/mimalloc/types.h`), and three things give a block that
//!   alignment:
//!   - A page's first block lies at the page's slice plus a block start
//!     (`page->page_start`, set where `src/arena.c` makes a fresh page), and
//!     a slice is aligned to its own size: 64 KiB where pointers are 64
//!     bits, 32 KiB where they are 32.
//!   - The block start is a multiple of 16, or of the block size where that
//!     is a power of two. It is the size of the page's record rounded up to
//!     16 (`mi_page_info_size`, `include/mimalloc/internal.h`), and from
//!     there up to the block size or to 4 KiB for the blocks that are
//!     aligned so (`mi_page_block_start`, `src/arena.c`); where the record
//!     is kept apart from the blocks it is 0 or one block.
//!   - Blocks follow one another a block size apart, and the block size a
//!     request of 16 bytes or more gets is a multiple of 16. Where pointers
//!     are 64 bits `mi_bin` (`src/page-queue.c`) rounds a request of up to
//!     eight machine words to an even count of words (`MI_ALIGN2W`), and
//!     above that takes one of four sizes to each doubling, each of them an
//!     even count of words. The table of sizes (`src/init.c`) also holds
//!     three, five and seven words, which would be aligned to 8 only;
//!     `mi_bin` does not choose them while `MI_MAX_ALIGN_SIZE` is 16. Where
//!     pointers are 32 bits (`MI_ALIGN4W`) the sizes are 4, 8 and 16 bytes
//!     and then multiples of 16.
//!
//!   The allocation path states the sum of it as an assertion
//!   (`mi_page_malloc_zero`, `src/alloc.c`). That assertion is compiled out
//!   of a release build and is not what this relies on.
//! - **A smaller block is aligned to its own block size,** which is one
//!   machine word at the least: 8 bytes for a request of 1 to 8 where
//!   pointers are 64 bits (`mi_bin`, the first bin). This is why the rule has
//!   its second half: a layout of 8 bytes aligned to 16 may not go the plain
//!   way, and "at most its size" sends it the aligned way.
//! - Either entry's block may be handed to `mi_free`, to `mi_realloc` and to
//!   `mi_realloc_aligned`, whichever entry made it: all three find a block's
//!   page from its address and allow for an address inside an over-allocated
//!   block (`_mi_page_ptr_unalign` in `src/free.c`, `_mi_theap_realloc_zero` in
//!   `src/alloc.c`). A reallocation keeps the contents up to the smaller
//!   of the two sizes, and leaves the old block alone when it fails.
#![deny(unsafe_op_in_unsafe_fn)]

use libmimalloc_sys::{
    mi_free, mi_malloc, mi_malloc_aligned, mi_realloc, mi_realloc_aligned, mi_zalloc,
    mi_zalloc_aligned,
};
use std::alloc::{GlobalAlloc, Layout};

/// The alignment every block of at least this many bytes has without being
/// asked for it: what Rust's own allocator takes for the C library's on
/// cig's targets (`MIN_ALIGN`, `library/std/src/sys/alloc/mod.rs`), and
/// never more than mimalloc's `MI_MAX_ALIGN_SIZE`, 16. Rust chooses it by
/// architecture and this by pointer width; the two agree on x86-64 and
/// aarch64 and on 32-bit x86 and arm.
const MIN_ALIGN: usize = if cfg!(target_pointer_width = "64") {
    16
} else {
    8
};
const _: () = assert!(MIN_ALIGN <= 16 && MIN_ALIGN.is_power_of_two());

/// A block of `size` bytes has this alignment by itself: the alignment is
/// one every block of 16 bytes or more has, and no more than the block's
/// own size, which covers the blocks under 16 bytes.
const fn ordinary(align: usize, size: usize) -> bool {
    align <= MIN_ALIGN && align <= size
}

#[cfg(target_pointer_width = "64")]
extern "C" {
    /// The bytes a block holds: its size class's block size.
    fn mi_usable_size(p: *const std::ffi::c_void) -> usize;
}

/// `block`, which was just made with `size` bytes or is null. One of some pages is brought in
/// whole, where the heap's pages are small ([`crate::head`]).
#[inline]
fn made(block: *mut u8, size: usize) -> *mut u8 {
    #[cfg(target_pointer_width = "64")]
    if size >= crate::head::SOME_PAGES {
        crate::head::comes_in(block, size);
    }
    let _ = size;
    block
}

/// mimalloc as cig's global allocator.
pub struct Mimalloc;

// SAFETY: every method hands its answer over from mimalloc: a block of at
// least the size asked, aligned as asked (by itself when `ordinary` says so,
// by mimalloc's aligned entries when not), or null. No method unwinds:
// nothing here can panic and mimalloc is C. Nothing here reads or writes
// through a block but to move one that grows, and no state is kept besides
// mimalloc's own, which is thread-safe, and which pages were asked for,
// which nothing but speed hangs on.
unsafe impl GlobalAlloc for Mimalloc {
    #[inline]
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if ordinary(layout.align(), layout.size()) {
            // SAFETY: `mi_malloc` takes any size. The block is aligned as the
            // layout asks without being told: to 16 when it is of 16 bytes or
            // more, to its own block size when smaller, and `ordinary` let
            // through an alignment of at most 16 and at most the size.
            made(unsafe { mi_malloc(layout.size()) }.cast(), layout.size())
        } else {
            // SAFETY: the caller's layout: an alignment that is a power of
            // two, which is what `mi_malloc_aligned` requires of it; it
            // answers null for one it cannot serve.
            made(
                unsafe { mi_malloc_aligned(layout.size(), layout.align()) }.cast(),
                layout.size(),
            )
        }
    }

    #[inline]
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if ordinary(layout.align(), layout.size()) {
            // SAFETY: as `alloc`'s plain entry; `mi_zalloc` is `mi_malloc`
            // with the block's bytes zero.
            made(unsafe { mi_zalloc(layout.size()) }.cast(), layout.size())
        } else {
            // SAFETY: as `alloc`'s aligned entry, the bytes zero.
            made(
                unsafe { mi_zalloc_aligned(layout.size(), layout.align()) }.cast(),
                layout.size(),
            )
        }
    }

    #[inline]
    unsafe fn dealloc(&self, ptr: *mut u8, _layout: Layout) {
        // SAFETY: the caller's pointer: a block this allocator returned and
        // nobody freed since, so one of mimalloc's, live. `mi_free` takes a
        // block of either entry and needs neither its size nor its alignment.
        unsafe { mi_free(ptr.cast()) }
    }

    #[inline]
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        #[cfg(target_pointer_width = "64")]
        // SAFETY: the caller's pointer, a live block of mimalloc's.
        if new_size >= crate::head::SOME_PAGES && new_size > unsafe { mi_usable_size(ptr.cast()) } {
            // It moves, as `mi_realloc` would have it, but its new pages come in before they're
            // written to.
            // SAFETY: the caller's: a size that is not zero and, rounded up to the alignment, is
            // none too large.
            let moved =
                unsafe { self.alloc(Layout::from_size_align_unchecked(new_size, layout.align())) };
            if !moved.is_null() {
                // SAFETY: two live blocks, so they lie apart. The old one is of the layout's size,
                // and the new one is larger than what that one holds. It's freed once, here.
                unsafe {
                    moved.copy_from_nonoverlapping(ptr, layout.size());
                    self.dealloc(ptr, layout);
                }
            }
            return moved;
        }
        // The block keeps its layout's alignment at its new size, so the
        // rule is asked of the new size, as Rust's own allocator asks it.
        if ordinary(layout.align(), new_size) {
            // SAFETY: the caller's pointer, a live block of mimalloc's, and a
            // new size that is not zero. `mi_realloc` takes a block of either
            // entry, answers a block of the new size holding the old
            // contents (the same block when it is large enough, which is
            // aligned as it was), or null with the old block untouched. The
            // answer is aligned as `alloc`'s plain entry is, for the new size.
            unsafe { mi_realloc(ptr.cast(), new_size) }.cast()
        } else {
            // SAFETY: the same pointer and size, and the layout's alignment,
            // a power of two. `mi_realloc_aligned` keeps the block when it is
            // large enough and already aligned so, and otherwise makes an
            // aligned one, copies and frees.
            unsafe { mi_realloc_aligned(ptr.cast(), new_size, layout.align()) }.cast()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    extern "C" {
        #[cfg(not(target_pointer_width = "64"))]
        fn mi_usable_size(p: *const std::ffi::c_void) -> usize;
        /// The block size of the size class a request of `size` bytes belongs to.
        fn mi_good_size(size: usize) -> usize;
    }

    const A: Mimalloc = Mimalloc;

    /// Every `n`th of `len` bytes at `p` is `byte` (all of them for a short block).
    unsafe fn holds(p: *const u8, len: usize, byte: u8) -> bool {
        // SAFETY: the caller's: `p` is valid for reads of `len` bytes.
        let bytes = unsafe { std::slice::from_raw_parts(p, len) };
        bytes.iter().all(|b| *b == byte)
    }

    #[test]
    fn a_block_is_aligned_as_asked() {
        let aligns = (0..=12).map(|shift| 1usize << shift);
        let large = [4097, 8191, 65_536, 100_000, 1 << 20, (1 << 21) + 3];
        for align in aligns {
            for size in (1..=4096).chain(large) {
                let layout = Layout::from_size_align(size, align).expect("a layout");
                let aligned = |p: *mut u8, what: &str| {
                    assert!(
                        !p.is_null(),
                        "{what} of {size} bytes at {align} gave nothing"
                    );
                    assert_eq!(p as usize % align, 0, "{what} of {size} bytes at {align}");
                };
                // SAFETY: every block is asked for with a layout of a size that
                // is not zero, used within its size, resized with the layout it
                // was made with and freed once with the layout it then has.
                unsafe {
                    // Two blocks at once: neighbors of one size class differ
                    // in the low bits of their addresses.
                    let (a, b) = (A.alloc(layout), A.alloc(layout));
                    aligned(a, "alloc");
                    aligned(b, "alloc");
                    a.write_bytes(0xa5, size);
                    b.write_bytes(0x5a, size);
                    let (z, y) = (A.alloc_zeroed(layout), A.alloc_zeroed(layout));
                    aligned(z, "alloc_zeroed");
                    aligned(y, "alloc_zeroed");
                    assert!(
                        holds(z, size, 0) && holds(y, size, 0),
                        "{size} at {align}: not zero"
                    );
                    // Larger, then smaller: the alignment and the contents stay.
                    let more = size * 2 + 1;
                    let a = A.realloc(a, layout, more);
                    aligned(a, "realloc larger");
                    assert!(holds(a, size, 0xa5), "{size} at {align}: lost on growing");
                    let less = (size / 2).max(1);
                    let b = A.realloc(b, layout, less);
                    aligned(b, "realloc smaller");
                    assert!(holds(b, less, 0x5a), "{size} at {align}: lost on shrinking");
                    // And back up from the small one, as a vector grows.
                    let small = Layout::from_size_align(less, align).expect("a layout");
                    let b = A.realloc(b, small, size);
                    aligned(b, "realloc back");
                    assert!(
                        holds(b, less, 0x5a),
                        "{size} at {align}: lost on growing back"
                    );
                    A.dealloc(a, Layout::from_size_align(more, align).expect("a layout"));
                    A.dealloc(b, layout);
                    A.dealloc(z, layout);
                    A.dealloc(y, layout);
                }
            }
        }
    }

    #[test]
    fn an_ordinary_block_is_served_from_its_own_class() {
        // The sizes cig asks for most that are not powers of two. Asked
        // through mimalloc's aligned entry, a block of such a size comes out
        // of a larger class whenever its own has no block ready, so its own
        // is never stocked.
        for size in [48, 88, 96, 112, 192, 224] {
            let layout = Layout::from_size_align(size, 8).expect("a layout");
            // SAFETY: `mi_good_size` takes any size.
            let class = unsafe { mi_good_size(size) };
            assert!(class >= size && class < size + 16, "{size}: class {class}");
            let mut blocks = Vec::new();
            for _ in 0..512 {
                // SAFETY: a layout of a size that is not zero.
                let p = unsafe { A.alloc(layout) };
                assert!(!p.is_null());
                // SAFETY: a block mimalloc just gave, not yet freed.
                let usable = unsafe { mi_usable_size(p.cast()) };
                assert_eq!(usable, class, "a block of {size} bytes holds {usable}");
                blocks.push(p);
            }
            for p in blocks {
                // SAFETY: each block once, with the layout it was made with.
                unsafe { A.dealloc(p, layout) };
            }
        }
    }
}
