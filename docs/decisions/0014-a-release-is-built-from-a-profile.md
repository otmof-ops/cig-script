<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0014: A release is built from a profile of what cig runs

- Status: accepted
- Date: 2026-12-24
- Issues: otmof-ops/cig-script#243 (step 0), otmof-ops/cig-script#339

## Context

A compiler lays out a function without knowing which of its branches are taken, and puts the functions of a program one after the other in no order that means anything to a run. cig's machine code is 13 MB. A script of one line runs 80 pieces of it that lie all over those 13 MB, each brought in by a page fault, and the VM's loop has its everyday arms beside ones that no script reaches. What could be said by hand has been: cold paths marked, the loop aligned (decision 0011).

A compiler can be told. A program is built once so that it counts what it runs, it runs what it usually runs, and it is built again from the counts: CPython has shipped that way for years.

## The decision

`scripts/build-release.py TARGET` builds every release asset whose target its runner can run. A cross-built one (ARMv7) is built as before, and so is Windows on ARM (below).

1. A cig that counts what it runs is built, with `--cfg cig_counts_itself`.
2. It is trained: it runs the repository's scripts that change nothing (`bench/`, the studies' programs, the tests' scripts; 149 today), each on the tree-walker and on **each of the VM's four machines**, and starts sixty times.
3. cig is built from those counts.
4. The result has to give the expected output of every program of `bench/compute`, or there is no asset.

**What a start runs lies in front** (added 2026-12-28, otmof-ops/cig-script#388). The profile brings the 80 places of a start down to 48, and no further: what a start runs is cold beside a loop, and lies among everything that never runs. So the two musl targets that a runner can run are linked by `scripts/start_first.py`. It links cig, runs starts of it with a breakpoint on every function, and links it again with the functions they came to side by side in front of the rest, and the constants those refer to in front of the other constants. The release stops if a start's code lies in more than 12 places after that.

**Behind it lies what programs come to** (added 2026-12-30, otmof-ops/cig-script#388). A script that runs for more than some milliseconds comes to 300 functions more: the VM's second tier, what it counts, the record of the run. They are half a megabyte, and lay in some 30 more places. So `start_first.py` then runs the scripts that train the profile once each, with the same breakpoints, and puts what they come to behind what the plainest start runs: first what most of them come to. The list is made at every build, from the cig that was just linked, and kept nowhere. So a function that is new is in it as soon as one of the scripts comes to it.

**Programs of machine code train it too** (added 2027-01-01, otmof-ops/cig-script#388). Up to then the functions that only native code calls, and the ones that load it, were left out of the profile and compiled as in a plain build: "there is no compiler in this repository to train them with". And nothing said where they lie. A compiled program comes to 740 to 850 KB of this binary, and that lay in 56 places: 3.5 of the 4.6 MB that a compiled Sieve held. So a release builds a `cigcompile` from cig-compile's `main` first, which makes programs for this very cig wherever a release can be cut: the two speak one interface then. It makes nothing that goes into the asset. `CIG_COMPILER` names it to `build-release.py`, which

- trains the counting cig with each script as a compiled program as well, two runs each, and leaves nothing out of the profile but what reads the tin's native code;
- has `start_first.py` watch the finished cig in programs of the same scripts, and put what they come to right behind a start's, in front of what only the interpreter needs. First what most programs come to. What as many of them do lies together by which of them do. Behind all that lie the first runs of scripts, each in a home that never saw one, and last what only `check`, `runs` and the like do.

Twelve scripts of everyday kinds were written for it (`tests/scripts/20` to `31`: a parser, a log, CSV tables, a ledger and the like), and one that changes files in a folder of its own. None of them is a program that the boards measure.

**What the training never ran lies apart** (the same day). A start comes to 590 functions, and most of their blocks are errors and options that it doesn't take. LLVM can put such blocks into a section of their own (`-enable-split-machine-functions`). Some of them do run in the end, in a program that no training has. So the halves of the functions that programs come to lie behind those functions, in the same order.

**The constants lie in the order in which programs read them** (the same day). A program reads 23 to 31 pages of 4 KB of cig's constants, and they lay in 8 or 9 places of 64 KB. What the ordered functions refer to had been in front, half a megabyte of it, and the C library's own at the far end. Now the program with its functions in order is run again. The watcher closes the pages of the constants when it comes to its first function, opens each when it's read, and keeps which ones each run read. The system reads some of them itself, a path or a text to be written, and sends nobody a signal then: the call fails, and is made again with the page open. The linker's map says which constants lie in a page, and a third link has those in front that at least half of the runs read, then those that fewer did.

What a linker may merge is apart from that: numbers, and texts that end in a zero. Each object has all numbers of a size in one section, and GNU's linker makes one block of all texts that one of its sections gets, in the order of the files, and lists most of them in its map where nothing of them is. In the first attempt 171 KB that Rust's `format!` writes from lay in the middle of what every start reads. So the numbers, 32 KB, and the texts of C, 14 KB, come behind what most runs read, and Rust's texts stay where the linker has them. A start writes its own few texts without `format!`. A start of `cig run` reads 76 KB of constants in 5 places of 64 KB now, and read 144 KB in 8.

**The names of its functions are packed** (the same day). A crash report says which function it was, so a release keeps its names. The linker's table of them is 2.5 MB, a seventh of cig and of every program made with it. `scripts/pack_names.py` puts them into a section of the file that's never loaded, 15,521 names in 188 KB, and `src/crash/names.rs` reads that when cig has crashed. The loaded parts are held to be the same, byte for byte.

**What was counted and never ran is packed** (the same day): [decision 0059](0059-what-no-run-of-the-training-comes-to-is-packed.md). It's the last step of a release's build, and the training has three scripts more for it, in `scripts/training`.

Without `CIG_COMPILER` a build from this script is what it was.

## What was measured

An Intel Core Ultra 7 255H, one core, medians of 5 runs, a static build on `main` at otmof-ops/cig-script#376 against the same source built from a profile. Bytecode from a kept module, no native code.

| | instructions | cycles in cig | cycles with the kernel's |
|---|---:|---:|---:|
| 21 programs of `bench/compute`, which train it | 0.914 | 0.883 | 0.902 |
| **50 programs it never saw** (cig-compile's `plan-costs` kit) | 0.934 | **0.870** | **0.893** |
| the slowest of the 50 | 0.96 | 1.00 | 1.00 |
| a script of one line | 0.98 | 0.85 | 0.93 |
| 43 programs compiled by `cigcompile`, on this cig as their runtime | 0.974 | 0.944 | 0.964 |
| the slowest of the 43, two strings compared in a loop | 1.05 | 1.09 | 1.06 |

`trees` takes 0.81 of the cycles it took, `fib` 0.87, `richards` 0.90. The binary is 11% smaller.

What a start costs, linked with and without the order from the same object: one line of script that ran before, medians of 100 runs by turns, the same processor.

| | places of 64 KB | page faults | peak memory | cycles in cig | cycles in the kernel |
|---|---:|---:|---:|---:|---:|
| the profile alone, the file in pages of 4 KB | 48 | 158 | 5.1 MB | 1 | 1 |
| **and what a start runs in front** | **12** | **115** | **2.4 MB** | **0.85** | **0.83** |
| the profile alone, the file read whole from the disk | 48 | 119 | 8.6 MB | 1 | 1 |
| **and what a start runs in front** | **12** | **111** | **3.1 to 3.7 MB** | **0.89** | **0.95** |

A system maps a file in the pieces it read it in. One that something read from end to end lies in memory in pieces of up to half a megabyte, and each place a start touches holds a whole one. That is why the second pair has more memory, and fewer faults.

What a run costs with and without the functions of programs behind those of a start, both built from a profile on `main` at otmof-ops/cig-script#432: medians of 6 to 10 runs by turns, the same processor. The peak is of the resident set, with the file in pages of 4 KB, and with the file read whole from the disk. The cycles are ratios, on a slow core and on a fast one. Of these rows only `bench/compute` is in the list that the order is made from. The others say what it does for scripts it doesn't know.

| | programs | peak memory | the file read from the disk | page faults | cycles in cig | cycles in the kernel |
|---|---:|---:|---:|---:|---:|---:|
| everyday scripts of the repository | 4 | 5.7 to 4.4 MB | 8.3 to 6.5 MB | 233 to 212 | 0.98, 0.98 | 0.97, 0.90 |
| programs that only make things | 20 | 4.7 to 3.9 MB | 6.5 to 4.8 MB | 195 to 183 | 0.99, 1.00 | 0.97, 0.98 |
| Are We Fast Yet, without Havlak | 11 | 9.1 to 8.7 MB | 12.3 to 11.1 MB | 379 to 371 | 0.99, 1.00 | 0.99, 0.99 |
| `bench/compute`, which the order is made from | 21 | 9.9 to 9.0 MB | 11.5 to 9.5 MB | 342 to 328 | 0.99, 1.00 | 0.97, 0.95 |
| a greeting, and scripts of 0, 1 and 10 lines | 4 | 2.6 to 2.5 MB | 3.8 to 3.2 MB | 107 to 104 | 0.99, 1.00 | 0.99, 1.01 |

A script that makes small objects comes to 860 functions in 30 places instead of 41, `richards` in 26 instead of 35, and one that writes files in a `burn` in 35 instead of 42. What a program has of its own is what it was.

What a compiled program costs by what the release knew of it: 49 programs, over one source that was built both ways, as releases were until now and as this says. Medians of three runs each by turns, the same processor, files in memory. None of Are We Fast Yet or of the ten everyday programs trains it.

| | programs | peak memory | cycles | instructions |
|---|---:|---:|---:|---:|
| Are We Fast Yet, everyday programs, two more | 24 | 0.58 | 0.98 | 0.99 |
| `bench/compute`, which trains it | 25 | 0.61 | 0.95 | 0.98 |
| all of them | 49 | **0.60** | **0.96** | 0.98 |

Sieve of Are We Fast Yet holds 2.2 MB where it held 4.5, Json 6.1 for 8.0, and a greeting 1.4 for 1.7. Of the 49 programs 26 hold less than 2.5 MB, where 4 did. A start holds 1.2 MB for 1.7, and takes 0.95 of its time as a compiled program and 0.97 by `cig run`.

- **More scripts in the list did no better.** With those of `tests/scripts` as well the ports hold 0.16 MB less at their peak, and everyday scripts 0.4 MB less where the file was read from the disk. The other rows hold 0.1 to 0.2 MB more, and a script of ten lines 0.45. By the lengths of the functions it had looked better for all of them.
- **A start's constants in front of the others' made no difference** for a start, neither in page faults nor in memory, and the script stayed simpler without.

**What went wrong on the way, and is why the training is what it is:**

- **Trained without a loop over floats,** `mandel` took 1.15 of a plain build's cycles, and `nbody` lost nothing and gained nothing. An arm that never ran is moved out of the loop. So the training has to have every instruction with every kind of value scripts give it, and a new one needs a script there.
- **Trained on the plain machine alone, with everything native code reaches counted as never run,** compiled programs took up to 1.18 (two strings compared) and 1.17 (`spectral`, which goes back and forth between its machine code and the VM). So each script is trained on all four machines, and what only native code calls has no counts at all. Two strings compared from machine code still take 1.09. No other compiled program is above 1.01.
- **Keeping what never ran at full optimization** (`-pgso=false`) changed no program by more than the noise and made the binary 0.9 MB larger.
- **A cig that counts writes its counts itself, before it ends.** The runtime that counts leaves that to what a C library runs at the end of a process. cig's musl builds end without it, as every Rust program on Windows does. The first dry run of the release found it: three builds stopped with no counts, before anything was built from them.
- **The C in cig has no part in it.** zstd's build hands rustc's profile flags on where the C compiler is a clang. On macOS that is Apple's, whose counts have an older layout than rustc's, and one binary with both of them crashed where the counts were set back to zero. So C is built without a profile, everywhere.
- **Windows on ARM cannot be built from a profile yet.** Its linker puts zeros before the names of the functions a cig counted. The toolchain's own `llvm-profdata` reads them as a name that is empty and refuses the file, and the runtime that counts crashed on it. That asset is built without a profile until a toolchain can.
- **The names of what a start runs are not in the profile.** It counts what is compiled here. A start also runs some 340 functions of the standard library, of the C library and of mimalloc. With the others alone in front it still lay in 28 places. The cig that counts could be watched instead of the finished one, and says it wrongly: it has functions in line that the finished one calls (19 places). So the finished one is watched, and linked twice.
- **Constants in front of the constants were put behind the code.** The place that a linker script names there lies before the linker's own step to the next page, and half a megabyte of constants could be run. `start_first.py` steps to a page of its own, and stops where anything lies in pages that can be run that did not before. (On ARM all constants did, up to 1.26.0: GNU's linker keeps code apart there only when it is asked to, with `-z separate-code`. `static-pie.sh` asks it now.)
- **LLVM's own measure of cold is the wrong one here.** By default it splits off what lies behind the 99.995th percentile of all counts. What each start runs once is nothing beside an interpreter's loop, so 20 halves that every start runs went to the far end of the binary, in 16 places of their own, and a start held half a megabyte more than before. With `-mfs-psi-cutoff=0` only what never ran goes.
- **A breakpoint on a function's first byte doesn't see such a half.** It's jumped into, in the middle. The count of places had looked splendid. So the whole of each half is breakpoints now.
- **The training ran programs as nobody does.** It gave them no arguments and no setting, told cig never to ask about a crash, and had the build machine's `CI` and `XDG_CONFIG_HOME`. So what every start at somebody's home runs had counted as never run, thirty halves of it in each program.
- **A split release had lost the first line of each crash report:** the function that crashed. A panic never runs in a training, so it's always in the half that was split off. LLVM gives that half a symbol without a type, and std looks for functions only. And Rust's libunwind for musl, which has its messages for debugging on, said up to forty lines about the tables of such functions, which are right. Nobody had looked at a crash in one. So the packed names have both halves, the linker wraps the function that says those lines (`src/unwinding.rs`), and each release crashes on purpose in four ways before it's let go: the report has to begin with the function that it happened in, and nobody else may say a word.
- **Small code for what hardly ever runs isn't worth it.** LLVM can make a function of what stands in many cold places. That takes 0.70 MB of code away and adds 0.57 MB of tables for unwinding, one for each.
- **An order is judged by programs that didn't make it.** One from the 25 programs of `bench/compute` looked 2% better than one from all scripts, over 49 programs of which it had seen those 25.
- **The watcher of a start could wait for ever.** A new process is followed from its first instruction, and who made it may be gone before it can say so. One build in some twenty stood still on that. The system is asked now.
- **And it could watch a program fail and not say so.** Once cig has a key it lets nobody look into its memory, and what it starts inherits that until it runs something else. The watcher took the refusal for a process that had ended, and left its breakpoints where they were. On 64-bit ARM such a child stood at the first one for ever, which is why no release for ARM had come past this. On x86-64 it ran on behind it with a byte missing, and the script that starts a command failed, in each training, and trained its errors. A new process is made to let the watcher in now, and a run that's watched has to end as it does by itself. CI has the watcher follow a small program that does all of this (`scripts/test-release-scripts.py`), on both machines: until then a fault of the script was seen in a finished release, or never.
- **Each run of the training has a file of its own.** The runtime can add a run to the file of the one before, and lost something by it that nobody had seen: cig is loaded at another address each time, and what is counted of a call through a pointer is the address it went to. Of the calls through a pointer in 48 runs, 24% had a name for what was called. With a file for each run, read one by one, 99.9% have one. Over the 50 programs that cig is not trained on it is 1.1% fewer cycles.

## Consequences

- **A build from source is not this one.** `cargo build --release` gives the plain cig. The script gives the release's, on any machine that can run its target, and adds the toolchain's `llvm-tools` where they are missing.
- **A release takes about three times as long to build,** a compiler for it among that. Nothing else in CI does.
- **A change of the interface between the two repositories has to be on both `main`s before a release can be built.** That was so before, for the programs that people make with it.
- **The profile is made at every release and kept nowhere,** so it cannot be of another version's source.
- **A measurement of cig from source is about a tenth pessimistic** against its release.

## Not taken

- **A profile kept in the repository.** A function's name holds a hash of its crate's version, so every release would have to rewrite it.
- **BOLT,** which lays out the finished binary: not measured. It reads the same counts, and is one more tool to pin for each system.
- **Another linker.** LLVM's takes a list of functions. GNU's takes the same from a script that adds to its own, on every version there is a runner for, so the release keeps the linker it had.
- **An order on macOS and Windows.** Their linkers take a list too (`-order_file`, `/ORDER`). Nothing there watches a program function by function without a tool, and what it would gain was not measured.
