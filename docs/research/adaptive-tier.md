<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# The adaptive tier, measured

What the steps of #279's S5 give together (decisions 0018 to 0022, and cig-compile's 0017 to 0020): the compute set and four long workloads, on the bytecode, warmed as slice S4 left cig, built by `cigcompile build`, and warmed as cig is now. Measured on 2026-12-26.

User cycles of one performance core of an Intel Core Ultra 7 255H, medians of five runs in turns, and every run had to print what the first one did. The bytecode is in millions of cycles; the others are its shares. `shifts` is a workload whose hot code changes halfway, `unseen` a hot loop met for the first time, `game` 1,500 frames of a game, `server` 60,000 requests. [The rows](data/adaptive/table.csv).

| | the bytecode | warmed, S4 | built | warmed, now | now against S4 |
|---|---:|---:|---:|---:|---:|
| `closures` | 33.9 | 1.00 | 1.00 | 0.93 | 0.93 |
| `csv` | 33.7 | 0.99 | 0.96 | 0.98 | 0.98 |
| `deltablue` | 2.3 | 0.62 | 0.53 | 0.62 | 1.00 |
| `dispatch` | 30.8 | 1.00 | 1.00 | 0.42 | 0.42 |
| `fannkuch` | 95.2 | 0.25 | 0.28 | 0.25 | 0.98 |
| `fib` | 23.1 | 0.16 | 0.15 | 0.16 | 1.01 |
| `json-deep` | 3.1 | 1.00 | 0.97 | 1.00 | 1.01 |
| `json` | 56.8 | 1.00 | 1.01 | 1.00 | 1.00 |
| `lists` | 26.4 | 0.93 | 0.87 | 0.88 | 0.95 |
| `loop` | 13.0 | 0.21 | 0.20 | 0.21 | 1.00 |
| `mandel` | 78.5 | 0.10 | 0.09 | 0.10 | 1.00 |
| `maps` | 34.7 | 0.98 | 0.99 | 1.01 | 1.03 |
| `nbody` | 155.4 | 0.37 | 0.53 | 0.37 | 1.00 |
| `regex-ish` | 25.5 | 0.95 | 0.86 | 0.83 | 0.87 |
| `richards` | 8.9 | 0.27 | 0.25 | 0.28 | 1.02 |
| `sieve` | 56.6 | 0.44 | 0.40 | 0.40 | 0.91 |
| `spectral` | 69.9 | 1.03 | 0.15 | 0.10 | 0.09 |
| `strbuild` | 2.9 | 1.01 | 0.96 | 0.99 | 0.98 |
| `strings` | 13.6 | 0.92 | 0.74 | 0.76 | 0.82 |
| `trees` | 243.7 | 1.01 | 0.99 | 1.00 | 0.99 |
| `words` | 27.5 | 0.95 | 0.91 | 0.92 | 0.97 |
| `game` | 2,286.5 | 0.68 | 0.47 | 0.46 | 0.68 |
| `server` | 242.8 | 1.00 | 1.03 | 1.04 | 1.04 |
| `shifts` | 2,080.0 | 0.65 | 0.21 | 0.22 | 0.34 |
| `unseen` | 7,541.1 | 0.20 | 0.20 | 0.20 | 0.99 |
| **the mean of 25** | | **0.59** | **0.50** | **0.47** | **0.81** |

S4 is what compiling while a script runs gave by itself (decisions 0015 to 0017). What it gives is in programs whose loops call nothing. What S5 adds is in the ones that call: `spectral`, `shifts`, `dispatch`, `game`, `strings`.

## Where it gives nothing

- **`server` takes 4% longer warmed than on its bytecode**, and 1% more instructions than under S4. Its loop spends its time in strings, maps and the library, so machine code has little to do there and pays for its way in and out all the same. A script's runs find that out (decision 0012) and go without; this table is of a script that was told to warm.
- **`trees`, `closures` and `maps`** make things: lists, functions, strings. 72%, 69% and 60% of their time is still on the bytecode. A function that calls itself has no machine code of its own, since a call from machine code goes through the whole machine: some thousand instructions, where the call by itself is thirty. Letting a function stand in itself, up to five deep, was tried on `trees` and gives 0.86 of the instructions at best, for eighteen times the code, and no cycles. A call between two bodies that has its frame only when somebody looks is what would do it.
- **`deltablue` and `richards`** run for two and eight million cycles, much of it the start.

## The long runs

| | with machine code | on the bytecode |
|---|---:|---:|
| a game, 37,000 frames in ten minutes: a frame, the median | 984 us | 1,871 us |
| its 99th percentile | 1,995 us | 4,033 us |
| the game's own memory, in the first tenth of the run and in the last | 3.1 and 3.1 MB | 1.5 and 1.5 MB |
| a server, nine million requests in an hour: its own memory, first tenth and last | 1.1 and 1.1 MB | 1.0 and 1.0 MB |

The machine was busy with other work beside the game. So the percentiles are of a busy machine, on both sides, and the longest frames (9 ms, and 367 ms on the bytecode) say more about it than about cig.

## How often it compiles

[Twelve runs of each workload](data/adaptive/recompiles.txt) with nothing asked but `cig run`; a star is a compile that the run started. Each starts 0 to 2, and the one whose hot code changes halfway starts one. A run may ask eight times at the most (decision 0015).

## Weighed and left out

**Laying blocks aside that no sample fell in.** A block of a body that ran in none of the samples would be moved behind the others, as the ways out are. Over 63 programs that gives 1.0001 of the instructions and 1.0013 of the cycles. And 54 of the 54 sites without a record did run: a profile that saw nothing at a place says little about it. cig-compile's decision 0020 has it.
