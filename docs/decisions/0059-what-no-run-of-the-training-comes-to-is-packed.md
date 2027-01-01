<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0059: What no run of the training comes to is packed

- Status: accepted
- Date: 2027-01-01
- Issues: otmof-ops/cig-script#388

## Context

A release of cig for Linux was 15.8 MB, and so was the least that `cigcompile build` makes, since a program is cig with its script behind it. LuaJIT is 0.6 MB and Lua 0.3.

Most of that is code for what hardly any run does. A release is built from a profile of 154 scripts ([decision 0014](0014-a-release-is-built-from-a-profile.md)), and 7.4 MB of its code never ran in there, 6.0 on ARM. The unwinder's tables are 1.6 MB more, and nobody reads them before something panics.

A system brings a program into memory as it's used, so neither costs a start anything. But both are in the file, and the file is what's downloaded, copied into an image and kept for each program.

## Decision

**They're packed in the file, and keep their addresses.** `scripts/pack_cold.py` is the last step of a release's build. The linker has put the cold code into a section of its own, `.text.cold`, and the tables behind the constants, each from a boundary of 64 KB on. The script takes both out of the file and appends them packed by zstd, in blocks of 64 KB. Where they belong nothing may be read, written or run.

**Whoever comes there faults, and the block comes out.** The handler in `crates/cig-cold` is set before the first function of Rust's runs. It unpacks the block that the address is in, puts it in its place, and the instruction that faulted runs again. An address anywhere else ends the process as it did before.

**No page can ever be written and run,** which is one of cig's guarantees. A block is unpacked into new memory that nobody else has an address of. That gets its rights, to be read and run and no more to be written, and then the system moves it to its place (`mremap`), all at once. Some systems let nothing run that was ever written. There the block goes into a file in memory (`memfd_create`), and that is mapped to be read and run. Where both are forbidden the process says so and ends, `E811`. Where the blocks lie stands among the constants, which nobody can write while the program runs. Whoever could would say what is brought in to be run.

**What can't be run or written after all still ends the process.** A wild write into code faults, gets its block, and faults again, since code can't be written. So each block counts who comes, and after two thousand times the fault is taken for what it is.

**The handler may be entered anywhere,** so it asks the heap for nothing and waits for no lock. Two threads that come to the same block both unpack it, and put the same bytes at the same place one after the other. So does the child of a `fork`, in which the thread that had the room for unpacking isn't there any more. It runs on the stack of whoever came there. (Rust's own handler, which has a word to say about a stack that overflows, isn't installed any more. cig's main stack was never one that it knows.)

**What is packed is what was counted and never ran.** The profile says so of each function, over more than a thousand runs at full speed. The first form went by what the release's own watcher sees (`scripts/start_first.py`), and that's a few hundred runs that it slows down. It missed what hangs on time: cig keeps the best time of a script, so one start in eight, the fastest so far, drops the record of the one before. That drop was packed, and those starts took 0.2 ms longer. A function that has no count at all, as some of Rust's own library, isn't packed either.

**The training has what people do.** The count of who comes to a packed block showed what it lacked. Nothing in it ever changed a file that was there, so the tin never kept one: each first burn came to a dozen blocks. Its longest script had 273 lines and most have thirty. `scripts/training` has a script now that overwrites, moves and deletes, one that fails and is put back, and one of fifty functions. And `cig explain`, `cig unburn` and a mistyped command are asked for in there, as people do.

**What's seldom says what may not be packed, and nothing more.** In the first form those scripts counted like the others. So the compiler took a burn for as common as a loop and made it fast, and some of that grew into functions that every start runs: a start took 1% longer, and programs held 2% more. Now they're counted apart, and the profile that cig is built from doesn't know them.

**What can't be packed isn't.** `KEPT` in the script names it: the unpacker and the handler, and the C library, the heap and the unwinder whole. The C library runs some of its own with all signals held back, where a fault ends the process at once. And constants stay as they are, however seldom: the system reads them for the program, when it writes a text out, and an address that the system can't read is an error there and no fault.

**A build that nobody packs isn't touched.** `cargo build --release` links as it did, and the handler looks at one number.

**And what was relocated is closed.** Looking at which parts of a running cig can be written showed one that shouldn't be. Most of the pointers in a program's data are constants, tables of functions among them, and its headers ask that they can't be written any more once their addresses are right (RELRO). For a dynamic program the loader does that. In a static one on musl nobody did: 277 KB of cig, and of every compiled program, could be written as long as it ran, while `cigcompile audit` read in the headers that they couldn't. `src/begin.rs` closes them now, before anything else runs. `tests/memory_rights.rs` reads it in the memory map of a running cig.

The script holds itself to it. It unpacks every block again and compares, it compares everything that stays with what it was, byte for byte, with its rights, and it refuses if anybody but the unwinder would read what lies behind the tables. `scripts/test-release-scripts.py` has a small program of which a part is packed: it comes there with twelve threads at once, in the child of a `fork`, without the one way and without the other, with no file descriptor left and no file size allowed, and by a panic that is unwound through tables that are packed themselves. One step brings in one block and no more.

## What was measured

On one fast core of an Intel Core Ultra 7 255H, by turns; the ARM release on one of GitHub's machines. Two releases of one source, the second with its cold parts packed.

| | before | packed |
|---|---:|---:|
| `cig` for x86-64 | 15.84 MB | 10.82 MB |
| `cig` for 64-bit ARM | 13.78 MB | 9.87 MB |
| a start of a compiled program of one line, median of 1,500 | 0.539 ms | 0.541 ms |
| the same by `cig run` | 0.584 ms | 0.584 ms |
| the most memory that either holds | 1.18 MB | 1.18 MB |
| 49 compiled programs, cycles | 1 | 1.003 |
| instructions | 1 | 1.002 |

Two of the training's 154 scripts come to a packed block. Of the 24 of those programs that it doesn't have, 15 do by `cig run`, six blocks at the most, and four as programs of their own, three at the most. `cig tin` comes to fourteen and takes 3 ms longer, a mistyped command to two, and a crash report to forty.

A start takes 14 microseconds longer than with the release before, packed or not. The linker's new order gives the system seven parts of the file to map where there were four, and two more pages of data are written, which lay beside others before. That can be had back.

Each release is held to the unpacked build of the same code before it leaves the script: 25 programs of `bench/compute` by both engines and as they come, and four crashes that have to name the function they happened in, from the packed program.

## Against it

- **The first step into a block costs 120 microseconds.** So a command that is asked for once a month takes up to 3 ms longer, and a crash report takes 18 in place of 11. What it runs each time should be in the training, and then it isn't there.
- **Blocks that are unpacked belong to their process.** A page of the file is shared by all that run it.
- **A profiler sees no names in cold code,** and a tool that reads the file finds nothing where that lies. `cig.symbols`, which a build leaves beside the release, is the program with all of it.

## What was weighed and not done

- **Packing the whole program,** as packers do. Everything is unpacked at each start then, tens of milliseconds and all its memory, where a start of cig takes 0.7 ms and 1.2 MB.
- **A program without cig's commands.** A fifth of each would stay at home. But that's nearly all cold code, of which the packed file has a third, and it would take a second runtime in each release.
- **Calls with the address of their target.** A call names its target by distance, so the same call looks different at each place, and packers turn that around first. It would make the packed code 0.95 of its size on x86-64 and 0.92 on ARM, 0.2 MB, for more code in a fault's handler.
- **Smaller blocks.** Half the size costs a block half the time, and the file 0.2 MB. A seldom command comes to more of them then.
- **The constants that nobody in the training read,** 0.7 MB. Each call of the system that is given one would have to be found first.
