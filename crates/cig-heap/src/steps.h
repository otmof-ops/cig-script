// SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
// SPDX-License-Identifier: FSL-1.1-ALv2

// Where the first block of one of mimalloc's pages lies, for the pages in the head of the arena
// (`head.rs`). The compiler reads this in front of mimalloc's own source (`-include`).
//
// mimalloc begins each of its pages at a multiple of 64 KiB, and each size of block has pages of its
// own. A program that has few blocks of many sizes has them all in the first 4 KiB behind such an
// address. A first-level TLB with sixteen sets has one set for all of those (Intel's fast cores: 4
// to 8 entries each), so a loop that makes a handful of things misses it at every one. Here the
// blocks of each size begin a step of 4 KiB further than those of the size before, eight in turn.
// What is left out in front of them is never touched, so it takes no memory.
//
// (The flag goes to every C file of the build, and to zstd's assembly too.)
#if !defined(CIG_HEAP_STEPS_H) && !defined(__ASSEMBLER__)
#define CIG_HEAP_STEPS_H

#include <stddef.h>
#include <stdint.h>

// Set by `head.rs` before mimalloc has the arena.
extern size_t cig_head_begins, cig_head_ends;

size_t _mi_bin(size_t size);

static inline size_t cig_step(const uint8_t* slice, size_t block_size, size_t slice_count) {
  const size_t at = (size_t)slice;
  if (slice_count != 1 || block_size > 1024 || at < cig_head_begins || at >= cig_head_ends) return 0;
  return (_mi_bin(block_size) % 8) * 4096;
}

// mimalloc asks for this where it has just said that the first block lies at the page's beginning
// (`mi_arenas_page_alloc_fresh`, src/arena.c), and nowhere else.
#define MI_PAGE_BLOCK_START_MAX_OFFSET \
  (block_start += cig_step(slice_start, block_size, slice_count), (8*MI_INTPTR_BITS))

#endif
