<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0011: Where the VM's loop lies is the same in every build

- Status: accepted
- Date: 2026-12-23
- Issues: otmof-ops/cig-script#302, otmof-ops/cig-script#339

## Context

The VM's loop runs every instruction of a script, about 9 KB of machine code in one function. Two builds of cig with the same instructions in that function took up to 1.25 times as long as each other on one program, and nothing in the source said why.

What differed was where the code lay. A linker puts a function at a multiple of 16 bytes, right after whatever came before it, and a processor fetches code, and keeps it decoded, by lines of 64 bytes. So a change to any other function, or to a path of the loop that never runs, moved the loop against the lines.

The case that showed it: `bench/compute/dispatch.cig`, which calls a function each turn, in two builds that differed in a path not taken.

| user events, one run | one build | the other |
|---|---:|---:|
| instructions | 178.7 million | 178.5 million |
| cycles | 31.9 million | 39.3 million |
| operations taken from the decoded cache | 168.9 million | 90.4 million |
| operations decoded again | 0.9 million | 77.0 million |
| jumps the processor did not know were there | 3 thousand | 280 thousand |

In the second build the last jump of a small loop, the one that clears a callee's registers, had one of its two bytes on one line and one on the next. The processor met it as a new jump every time. The runs are the same with address randomization off and on: it is the binary, not the run.

## The decision

1. **The loop starts on a line.** `cig_native::place::starts_on_a_line` is an assembler directive in a path of the loop that is never taken. It raises the alignment of the whole function, and nobody runs the bytes it fills in. (Linux, and Windows on x86-64. macOS places functions otherwise, and the unwind tables of Windows on ARM need a function's exact length, which the assembler cannot give with such a filling in it.)
2. **No jump lies across the end of a line,** in any function. The assembler is told so by `.cargo/config.toml`, for x86-64 (`-x86-align-branch-boundary=64`), and to make room by lengthening instructions before it adds any (`-x86-pad-max-prefix-size=5`).

## What was tried

Cycles against the build before the closure work, on an Intel Core Ultra 7 255H, medians of 9 runs, by the geometric mean over 21 programs of `bench/compute` on the VM.

| | all 21 | `dispatch` | `mandel` | code |
|---|---:|---:|---:|---:|
| neither, the loop 16 bytes past a line | 0.987 | 1.03 | 1.06 | 1 |
| the loop on a line, a jump across the end of one | | 1.25 | 1.09 | 1 |
| **both** | **0.990** | **0.99** | **1.09** | **1.02** |
| the same with lines of 32 bytes | 1.003 | 1.00 | 1.10 | 1.02 |
| 32 bytes, room made with instructions that do nothing | 1.001 | 1.00 | 1.10 | 1.02 |
| both, and every jump's target at a multiple of 32 bytes | 0.987 | 0.99 | 1.04 | 1.17 |

- **What it buys is the cliff, not the mean.** The first row is as fast, until some change puts a jump across a line.
- **32 bytes** is the boundary Intel names for its processors from Skylake to Comet Lake (the "jump conditional code" erratum), which this was not measured on. It covers the 64-byte case, and costs 1.3% here.
- **Aligned targets** bring `mandel` back by half and make the binary 17% larger.
- **`mandel` is still 1.09 of a build that happened to suit it.** Nothing misses the decoded cache there: the code comes in poorer portions. The loop goes through one shared block for every instruction, two jumps where a threaded interpreter makes one, and that is the question of research R4 in otmof-ops/cig-script#339. (Answered since: [dispatch.md](../research/dispatch.md). The jump is predicted, 0.1% to 2.1% of them are not, and threaded code would save 2 of the 13 machine instructions a dispatch costs.) A script like it runs as machine code from its third run on.

## Consequences

- **A build with `RUSTFLAGS` set does not have the second part.** Cargo then ignores the configuration's flags.
- **A comparison of two builds is a comparison of their code** again, but for what lies inside the loop: a change there still moves the arms behind it. Count cycles beside instructions, and look at `idq.mite_uops` when the two disagree.
