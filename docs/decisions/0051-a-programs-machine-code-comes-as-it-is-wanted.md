<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0051: A program's machine code comes as it's wanted

- Status: accepted
- Date: 2026-12-31
- Amends: cig-compile's 0006 (how a stage `c` program loads its section)
- Issues: otmof-ops/cig-script#388

## Context

A compiled program has its machine code in its own file, in section `native`. On its first call it read that section, held it to the sha256 in the section table, mapped the code, and compared the mapping with what it had read. In a small program nobody notices.

cig-orchestrator is a large one: 6.5 MB of machine code for 599 functions. `cig-orchestrator help` enters four of them. Compiled, it took 1.9 times the cycles that the same script takes under `cig run` on its bytecode, and most of the difference was for code that nobody ran.

## Decision

### 1. Each stretch of the code has a hash of its own

A program has one section more, `pieces`. It holds the BLAKE3 of each 16 KB of the code, and one of what lies behind the code: the section's tables.

- **It's made where a program is put together** (`program::append2`), from the section `native` that's given. So no compiler has to know of it, and the same code gives the same bytes.
- **Section `native` is what it was,** and so is its sha256 in the section table. `CIG_VALIDATE=1` and `cigcompile verify` go by that, and they hold `pieces` to the code as well.
- **The hashes are summed like everything else.** The section table has the sha256 of `pieces`, and the trailer has the one of the table. Whoever changes a piece and its hash has to change those too.
- **A program without the section** has its code loaded whole, as before.

### 2. A start reads the tables and no code

It reads `pieces` and holds it to the section table, then the section's tables, and holds those to `pieces`. In cig-orchestrator that's 13 KB and 33 KB. Then it sets aside the addresses that the code will have. There's nothing behind them yet: they can be neither read nor run.

### 3. A function's code comes at its first call

The pieces that it lies in are read and held to their hashes. Then they're mapped from the program's own file into their place, read and execute, and the mapping is compared with the bytes that were checked. Each piece comes once. A function whose code isn't there can't be entered, by the VM or by other machine code.

- **What is mapped was checked first,** as before. There's only less of it.
- **Nothing is made executable that wasn't.** To map all of the code to be read and to let it run piece by piece (`mprotect`) would have been one call less. But a service that's hardened by systemd's `MemoryDenyWriteExecute` refuses that, and lets a file be mapped to be run.
- **The typed entries come together,** when the section is loaded: they lie in front of all other code and may call one another.

### 4. If a piece doesn't match any more

A function that's first called after an hour has its code checked after an hour. The program holds its own file open and has had the hashes in memory since its start. So another program that has the file's name by then doesn't matter, and code that comes late is of the file as it was at the start.

If somebody has written to that file where it lies, the piece doesn't match. (Linux refuses to write to a file that is being run. For a while, from 6.11 on, it didn't.) Then the function runs its bytecode, and is not asked about again. The others go on, those that have their code and those whose pieces are right. (What is mapped already changes with the file, as it did when all of it was mapped at the start, and as the rest of any running program does.) The run says nothing on its error output, as for a section that can't be used. Its record has the first reason as `engine.unloaded`, and `--explain-tiers` says it.

### 5. On Linux

Windows and macOS don't map the file. They copy the code into memory that's written once, all of it at the start, and check it whole.

## What it gives

One core of an Intel Core Ultra 7 255H, builds as they ship but untrained, 40 rounds in turns and 80 for the ten (31 December 2026). All sides lay in a memory disk. Cycles are the program's and the kernel's together, and memory is the most that was resident:

| | whole | in pieces | without machine code |
|---|---:|---:|---:|
| `cig-orchestrator help`, million cycles | 43.7 | 25.0 (0.575; 0.566 to 0.583) | 24.2 |
| its memory, MiB | 46.1 | 22.0 | 22.0 |
| `hello`, million cycles | 8.7 | 0.995 (0.973 to 1.018) | |
| ten everyday programs at their smallest size, million cycles | 10 to 21 | 0.997 in the mean | 1.38 in the mean |

`help` reads 64 KB of its 6.5 MB of code, for four functions, and takes some 2% more than without any machine code. The small programs have 21 to 115 KB of code, and most of them run all they have. They read as much as before and make some 40,000 instructions more of 10 to 60 million. That doesn't show: the first column beside itself is 1.001.

**Beside `cig run`** of the same scripts, with a home that knows them (60 rounds, everything on an ordinary disk, cig's own release as the program's runtime): `cig-orchestrator help` takes 0.985 of its cycles (0.974 to 1.002) and 0.96 of its time, and `hello` 0.93 and 0.81. A program in a memory disk takes 5 to 8% more to start than on the disk, where the system maps its file in larger pieces. So the two have to lie in the same place to be compared.

## What else was looked at

- **To leave out the check of the bytecode.** Each function's bytecode is held to the VM's rules when the function is first entered. That's some 4 to 8% of what `cig-orchestrator help` takes, and in a program as cigcompile made it, it finds nothing: the lowering held the module to the same rules when it made it, and a changed byte fails the module's hash. What it finds is a module whose hash was made anew by somebody who writes programs by hand. Whoever can write that hash can write any bytecode, so that's the very case the check is there for. It stays.
- **A hash for each function.** That's the least to read. But memory is mapped by the page, and the page where one function ends has the next one's beginning in it, which nobody would have checked.
- **Larger pieces.** With 64 KB there are a quarter as many hashes to read, 3 KB in cig-orchestrator, and four times as much to check around each function, whose code has 11 KB there.
- **sha256.** The section table has that. BLAKE3 is what a module's own hash is, and it's quick on a processor that has no instructions for either.
