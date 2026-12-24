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
2. It is trained: it runs the repository's scripts that change nothing (`bench/`, the studies' programs, the tests' scripts; 122 today), each on the tree-walker and on **each of the VM's four machines**, and starts sixty times.
3. cig is built from those counts.
4. The result has to give the expected output of every program of `bench/compute`, or there is no asset.

**What training cannot reach is left out of the profile,** and compiled as in a plain build: the functions only native code calls, and the ones that load it. There is no compiler in this repository to train them with.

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

**What went wrong on the way, and is why the training is what it is:**

- **Trained without a loop over floats,** `mandel` took 1.15 of a plain build's cycles, and `nbody` lost nothing and gained nothing. An arm that never ran is moved out of the loop. So the training has to have every instruction with every kind of value scripts give it, and a new one needs a script there.
- **Trained on the plain machine alone, with everything native code reaches counted as never run,** compiled programs took up to 1.18 (two strings compared) and 1.17 (`spectral`, which goes back and forth between its machine code and the VM). So each script is trained on all four machines, and what only native code calls has no counts at all. Two strings compared from machine code still take 1.09. No other compiled program is above 1.01.
- **Keeping what never ran at full optimization** (`-pgso=false`) changed no program by more than the noise and made the binary 0.9 MB larger.
- **A cig that counts writes its counts itself, before it ends.** The runtime that counts leaves that to what a C library runs at the end of a process. cig's musl builds end without it, as every Rust program on Windows does. The first dry run of the release found it: three builds stopped with no counts, before anything was built from them.
- **The C in cig has no part in it.** zstd's build hands rustc's profile flags on where the C compiler is a clang. On macOS that is Apple's, whose counts have an older layout than rustc's, and one binary with both of them crashed where the counts were set back to zero. So C is built without a profile, everywhere.
- **Windows on ARM cannot be built from a profile yet.** Its linker puts zeros before the names of the functions a cig counted. The toolchain's own `llvm-profdata` reads them as a name that is empty and refuses the file, and the runtime that counts crashed on it. That asset is built without a profile until a toolchain can.
- **Each run of the training has a file of its own.** The runtime can add a run to the file of the one before, and lost something by it that nobody had seen: cig is loaded at another address each time, and what is counted of a call through a pointer is the address it went to. Of the calls through a pointer in 48 runs, 24% had a name for what was called. With a file for each run, read one by one, 99.9% have one. Over the 50 programs that cig is not trained on it is 1.1% fewer cycles.

## Consequences

- **A build from source is not this one.** `cargo build --release` gives the plain cig. The script gives the release's, on any machine that can run its target, and adds the toolchain's `llvm-tools` where they are missing.
- **A release takes about twice as long to build.** Nothing else in CI does.
- **The profile is made at every release and kept nowhere,** so it cannot be of another version's source.
- **A measurement of cig from source is about a tenth pessimistic** against its release.

## Not taken

- **A profile kept in the repository.** A function's name holds a hash of its crate's version, so every release would have to rewrite it.
- **BOLT,** which lays out the finished binary: not measured. It reads the same counts, and is one more tool to pin for each system.
- **An order for the functions a start runs.** From a profile they lie in 42 places instead of 80. A linker that takes a list could make it fewer.
