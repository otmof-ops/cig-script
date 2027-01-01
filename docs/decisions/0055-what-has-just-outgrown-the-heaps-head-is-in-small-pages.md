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

Six rules in one build, chosen by a variable, 49 compiled programs by turns on a fast core of an Intel Core Ultra 7 255H, and the medians of 5 to 21 runs each. Cycles are the program's and the kernel's together. "Over 9 MB" are the 18 programs that hold more than that today. Their cycles are given without `lists`: a system doesn't always have a huge page to give, `lists` takes 1.8 times as long then, and that fell on some rows and not on others.

| in small pages is | peak memory, all | over 9 MB | cycles, over 9 MB | who loses |
|---|---:|---:|---:|---|
| nothing more, and mimalloc asks | 0.999 | 1.000 | 1.004 | nobody: to ask costs nothing |
| **the first 2 MB behind the head, if a piece for middling blocks begins them** | **0.980** | **0.949** | **1.00** | **`maps` 1.07** |
| each 2 MB that such a piece begins | 0.966 | 0.910 | 1.00 | `maps` 1.07 to 1.11 |
| the first half of each piece for large blocks | 0.964 | 0.911 | 1.037 | `json` 1.29, `regex-ish` 1.16, `csv` 1.11 |
| the first half of the first two of those, and the rule above | 0.963 | 0.906 | 1.02 | `json` 1.16, `regex-ish` 1.14 |
| no huge page at all | 0.910 | 0.762 | 1.10 | `sieve` 1.75, `json` 1.42, `regex-ish` 1.21, `lists` 1.15 |

Bounce goes from 9.2 to 7.2 MB, and of the everyday programs `documents`, `group`, `table`, `template` and `tokens` hold 2 MB less each, at 0.96 to 1.01 of the cycles.

- **Pieces for large blocks keep their huge pages** (but for the first half a megabyte of one, see below), though a list that grows past 64 KB leaves one nearly empty for each size on its way. Long texts are read from end to end in them, and that goes faster through one page than through 512.
- **What it can cost is bounded:** a page fault for each 4 KB of 2 MB, once in a process, a quarter of a millisecond in all. `maps` runs for 5 ms and fills them, and that's its 7%. (It was more than that, and it's gone: see below.)
- **The wider rule gives two programs 2 MB more** and makes the same one pay. But what it can cost has no bound: a program that goes on taking such pieces has each of them in small pages.

## Amended on the same day: a large piece has little in there, and a block comes in whole

On GitHub's machines `maps` took 1.10 of its time, with the same instructions, and the gate of cig-compile refused it. That was worth a second look, and there were two things to see.

**What lies there.** In `maps` the piece behind the first one in those 2 MB is one for large blocks. It takes 4 MB, so its first 1.5 were in small pages, and the tables of `maps` lay there as they grew: what the rule was not to do. Now the next such piece has no more than half a megabyte in there. mimalloc takes the first run of free addresses that's long enough. So 64 KB in front of the last half megabyte are kept back, at the moment when the rule applies, and nothing of 4 MB has room across them. That's done with mimalloc's own function for its map of what's free, and it's only done where the books at the head of the arena have in them what cig handed over itself. With a mimalloc that keeps them in another order the rule would be what it was, and a test would say so. Nobody writes to the 64 KB, so they're addresses and no memory.

**What a page costs.** A table that's filled at random in 1.5 MB has a page fault for each 4 KB: 3,700 cycles of the kernel's, and 1,300 of the program's own, which begins again with nothing at hand. One call for many pages (`MADV_POPULATE_WRITE`) costs 2,000 a page, most of it to clear them, and the program's own cycles are the same as in a huge page. So a block of 16 KB or more that lies in small pages comes in with one call when it's handed out, each page once in a process. A list or a text that grows is copied into pages that are there.

One build again, a variable chooses, `cig run` with the module it kept, by turns on the same core with nothing else running, medians of 13 runs. Beside the heap without this decision, over `maps`, `words`, `strings`, `documents`, `group`, `table`, `template` and `tokens`:

| | peak | cycles | `maps` | `documents` |
|---|---:|---:|---:|---:|
| the rule as it was decided | 0.917 | 1.001 | 1.045 | 0.993, 10.3 MB for 12.0 |
| and blocks come in whole | 0.912 | 0.992 | 1.038 | 0.991, 10.1 MB |
| and a large piece begins behind the small pages | 0.935 | 0.986 | 0.996 | 1.003, 12.3 MB |
| **and it begins half a megabyte before they end** | **0.911** | **0.982** | **0.972** | **0.995, 10.3 MB** |
| a quarter of a megabyte | 0.921 | 0.986 | 0.980 | 1.002, 10.2 MB |

Over all 26 programs of `bench/compute` and the everyday ones that run for less than a tenth of a second: 0.972 of the peak and 0.997 of the cycles. `regex-ish` takes 0.95 and `strings` 0.96. What stands above 1.01 are the three shortest, by less than they differ from run to run.

- **All of a piece for small blocks at once** was tried too, for those behind the thirty that a start has. It saved up to 370 more page faults, and no cycles that could be told from nothing, for 0.7% more memory.
- **Making one huge page of the small ones** at the moment when a large piece begins among them (`MADV_COLLAPSE`) takes a tenth of a millisecond at best, and half of one on a busy machine, where the kernel waits for all processors.

## Amended once more: what grows comes in whole, and three times 2 MB may be small

A build with the first amendment ran fast, and three compiled programs of thirteen held more than before: `group` 8.2 MB where it had 6.1. Two things went wrong there.

- **A buffer that is hardly used came in whole.** Whoever makes a buffer of 64 KB may write 2 of them. Whoever grows a block to that size has half of it written at once, since that's what is copied. So it's the blocks that `realloc` moves that come in whole, and no others. They are where the gain was: the last column below says so.
- **The second half a megabyte for middling blocks fell into huge pages.** With one huge piece less in the small pages the pieces behind it moved up, and two of those began 2 MB each of their own. So the rule goes for three times 2 MB instead of one: each 2 MB that a piece for middling blocks begins has small pages, until there are three.

One build, `cig run`, eight programs (`maps`, `words`, `strings`, `regex-ish`, the greeting, `group`, `table`, `tokens`), medians of 9 runs by turns, beside the heap without this decision:

| small pages | what comes in whole | peak | cycles | page faults | `group` holds |
|---|---|---:|---:|---:|---:|
| one time 2 MB | each block of 16 KB or more | 0.933 | 0.978 | 0.845 | 15.1 MB of 16.8 |
| one time 2 MB | what grows, and the others from 64 KB on | 0.932 | 0.983 | 0.850 | 15.1 MB |
| one time 2 MB | what grows, and what has to be zero | 0.931 | 0.978 | 0.848 | 15.1 MB |
| one time 2 MB | what grows | 0.930 | 0.978 | 0.851 | 14.9 MB |
| **up to three times** | **what grows, and what has to be zero** | **0.916** | **0.980** | **0.849** | **13.2 MB** |

What has to be zero was left out as well in the end: it gives nothing, and a table that's asked for zeroed is one that may stay empty.

Compiled programs over builds as a release is made, thirteen of them: the first amendment took 0.981 of the cycles and 1.038 of the peak. This one takes 1.000 of that build's cycles and 0.953 of its peak: `group` 5.9 MB, `words` 12.6 for 14.7, and none holds more than a fiftieth more.

Three times is where it ends, since the price is a page fault for each 4 KB, and a program that goes on asking for such pieces is one with much memory, which huge pages are for.

## Consequences

- What a program holds no longer hangs on whether it uses eight sizes of middling blocks or nine. It had changed by 2 MB with changes of cig that had nothing to do with memory.
- mimalloc's arena is said to be memory that isn't there yet, so it asks for each piece once, and hands back what it has let go of through the same function. That does what mimalloc did by itself.
- A system without huge pages, and a 32-bit build, have what they had.
