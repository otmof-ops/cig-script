<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0055: What has just outgrown the heap's head is in small pages

- Status: accepted
- Date: 2027-01-01
- Issues: otmof-ops/cig-script#388

## Context

cig's static builds have mimalloc for their heap, and give it its first 32 MiB of addresses themselves (`crates/cig-heap/src/head.rs`). The first 4 of them are in pages of 4 KB, since a start has all its blocks there, and the other 28 in pages of 2 MB, which programs with much memory run faster in.

mimalloc takes 64 KB of addresses at a time for blocks of up to 8 KB, 512 KB for each size from there to 64 KB, and 4 MB for each size from there to 512 KB. So eight sizes of middling blocks fill the head, however little of them is in use. The ninth has a page of 2 MB for itself, and the system clears all of it for the first byte that's written. Six of 49 compiled programs paid that for one or two blocks: 2 MB of the 7 to 12 that they held. A Sieve in CigarScript was among them, since its library is longer than it.

## Decision

**mimalloc is asked to ask.** An arena can be given to it with a function that it calls before it uses a piece, with the address and the length (`mi_manage_memory`). The first 2 MB behind the head are in small pages too where the piece that begins them is one for blocks of 8 to 64 KB. Nothing else changes.

A program of many small objects fills the head with those. The piece that comes next is one for them as well, and stays in a huge page, as everything behind the first 2 MB does.

## What was measured

Six rules in one build, chosen by a variable, 49 compiled programs by turns on a fast core of an Intel Core Ultra 7 255H, and the medians of 5 to 21 runs each. Cycles are the program's and the kernel's together. "Over 9 MB" are the 18 programs that hold more than that today. Their cycles are given without `lists`: a system that has run for weeks doesn't always have a huge page to give, `lists` takes 2.1 times as long then, and that fell on some rows and not on others.

| in small pages is | peak memory, all | over 9 MB | cycles, over 9 MB | who loses |
|---|---:|---:|---:|---|
| nothing more, and mimalloc asks | 0.999 | 1.000 | 1.004 | nobody: to ask costs nothing |
| **the first 2 MB behind the head, if a piece for middling blocks begins them** | **0.980** | **0.949** | **1.00** | **`maps` 1.07** |
| each 2 MB that such a piece begins | 0.966 | 0.910 | 1.00 | `maps` 1.07 to 1.11 |
| the first half of each piece for large blocks | 0.964 | 0.911 | 1.037 | `json` 1.29, `regex-ish` 1.16, `csv` 1.11 |
| the first half of the first two of those, and the rule above | 0.963 | 0.906 | 1.02 | `json` 1.16, `regex-ish` 1.14 |
| no huge page at all | 0.910 | 0.762 | 1.10 | `sieve` 1.75, `json` 1.42, `regex-ish` 1.21, `lists` 1.15 |

Bounce goes from 9.2 to 7.2 MB, and of the everyday programs `documents`, `group`, `table`, `template` and `tokens` hold 2 MB less each, at 0.96 to 1.01 of the cycles.

- **Pieces for large blocks keep their huge pages,** though a list that grows past 64 KB leaves one nearly empty for each size on its way. Long texts are read from end to end in them, and that goes faster through one page than through 512.
- **What it can cost is bounded:** a page fault for each 4 KB of 2 MB, once in a process, a quarter of a millisecond in all. `maps` runs for 5 ms and fills them, and that's its 7%.
- **The wider rule gives two programs 2 MB more** and makes the same one pay. But what it can cost has no bound: a program that goes on taking such pieces has each of them in small pages.

## Consequences

- What a program holds no longer hangs on whether it uses eight sizes of middling blocks or nine. It had changed by 2 MB with changes of cig that had nothing to do with memory.
- mimalloc's arena is said to be memory that isn't there yet, so it asks for each piece once, and hands back what it has let go of through the same function. That does what mimalloc did by itself.
- A system without huge pages, and a 32-bit build, have what they had.
