<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0006: mimalloc is asked the ordinary way for ordinary alignments

- Status: accepted
- Date: 2026-12-04
- Issue: otmof-ops/cig-script#302

## Context

cig's musl builds, which are the released Linux binaries, use mimalloc as
their allocator (#146). They reached it through the `mimalloc` crate,
whose `GlobalAlloc` passes every request to
`mi_malloc_aligned(size, align)`.

In mimalloc 3, which that crate builds by default, the aligned entry
serves a request from its size class only when the class's block size is
a power of two (`mi_malloc_is_naturally_aligned`). For any other size
whose class has no block ready it allocates `size + align - 1` bytes from
a larger class and hands back an aligned address inside that block.
mimalloc 2 took every alignment up to 16 as one a block has by itself.

Measured on 2026-12-03 over the 25 programs of `bench/compute/` and two
that exercise callbacks and caught errors:

- 1,964,970 of 4,035,396 allocations (49%) were of a size that is not a
  power of two, and took the longer route.
- A block made and freed costs 65 instructions by the short route and
  166 to 172 by the longer one.
- `trees` took the longer route for 99.8% of its allocations, `closures`
  for 66.2%, `json` for 24.6%, a one-line script for 4.3%.

## The decision

cig has its own `GlobalAlloc` (`crates/cig-heap/src/allocator.rs`) that calls mimalloc
directly and asks as Rust's own allocator asks the C library: the plain
entry (`mi_malloc`, `mi_zalloc`, `mi_realloc`) when the layout's
alignment is at most 16 (8 where pointers are 32 bits) and at most its
size, and the aligned entry otherwise.

The `mimalloc` crate is no longer a dependency. `libmimalloc-sys`, which
it wrapped, is a direct one, at the version it already had and built
with the options it already had: the C library and its defines are the
same.

Every `unsafe` block of cig's allocation is in that one file. Its header
states what each relies on, with the place in mimalloc's source that
gives it: a block of 16 bytes or more is aligned to 16; a smaller block
is aligned to its own block size; and a block made by either entry may
be freed and resized through either.

## What stays exact

Nothing a script can observe changes. The allocator serves the same
requests with the same guarantees. Tests on the musl target hold every
size from 1 to 4,096 bytes and six larger ones, at every alignment from
1 to 4,096, through allocation, zeroed allocation, growing and
shrinking, and hold that a request the plain entry serves gets a block
of its own size class.

## What it costs

Measured on x86-64 musl with the compiler the tree pins, 7 runs a side,
with a copy of the base as the control (it stayed within 22,000
instructions on the sum):

| | before | after |
|---|---|---|
| the 27 programs, instructions, sum of medians | 7,673 million | 260 million fewer (3.39%) |
| `trees` | 1,716 million | 159 million fewer (9.3%) |
| `json` | 389 million | 31 million fewer (8.0%) |
| `csv` | 231 million | 20 million fewer (8.6%) |
| `closures` | 310 million | 23 million fewer (7.4%) |
| programs that execute more | | none; the smallest fall is `richards`, 28,637 |
| allocations by the longer route: `trees`, `closures`, `json`, a one-line script | 99.8%, 66.2%, 24.6%, 4.3% | none |
| a one-line script, instructions in cig | 1,464,606 | 1,419,148 |

Wall time follows on the program that allocates most: `trees` runs 3.7%
faster by the median of 15 runs (the control moved 0.2%). On `json`,
`csv` and `closures` the difference is not told apart from the control.
Peak memory is not told apart from the control either.

One thing gets heavier, and it is inside a larger gain. The VM's general
driver, `run_frame_code`, executes 23 more instructions for one turn of
the `closures` loop (973 to 996): the compiler lays out its registers
and branches differently around the changed calls. The turn as a whole
executes 228 fewer (3,059 to 2,831), and no measured program executes
more in total. A program that runs on the general path and allocates
little would show the 23; none of the 27 is one.

It does not lower how often a fresh heap enters mimalloc's slow path,
and raises it a little: 0.063 entries a turn of `closures` before, 0.074
after. That is what is left of #302.

## Weighed and not taken

- **mimalloc 2, through the crate's `v2` feature.** Measured on the same
  base: 2.41% fewer instructions over the 27 where this decision gives
  3.36%, and seven programs execute more than before (`caught` 0.36%,
  `maps` 0.33%, `regex-ish` 0.26%, and four under 0.25%). It would also
  move cig to an older line of the allocator for the sake of one
  function.
- **Leaving it, and waiting for mimalloc 3 to take ordinary alignments
  as natural again.** Every release until then pays the longer route on
  half its allocations. The rule here is Rust's own for a C allocator
  and stays right if mimalloc changes.

## What would change it

mimalloc serving ordinary alignments from the size class through its
aligned entry: the wrapper would then save nothing, though it would cost
nothing to keep. A target where a block of 16 bytes or more is not
aligned to 16: `crates/cig-heap/src/allocator.rs` states the places in mimalloc's source
that its claim rests on, so a new mimalloc is read against them.

## Done when

- [x] cig's musl builds allocate through `crates/cig-heap/src/allocator.rs`, and the
      `mimalloc` crate is gone from the tree and from the notices.
- [x] The alignment and resize tests pass on the musl target.
- [x] The 27 programs are counted before and after with a control, and
      none executes more.
- [ ] What is left of #302: how often a fresh heap enters mimalloc's
      slow path.
