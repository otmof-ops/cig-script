<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0051: A program's machine code comes as it's wanted

- Status: accepted
- Date: 2026-12-31
- Amends: cig-compile's 0006 (how a stage `c` program loads its section)
- Issues: otmof-ops/cig-script#388

## Context

A compiled program has its machine code in its own file, in section `native`. On its first call it read that section, held it to the sha256 in the section table, mapped the code, and compared the mapping with what it had read. In a small program nobody notices.

cig-orchestrator is a large one: 6.5 MB of machine code for 599 functions. `cig-orchestrator help` enters four of them. Compiled, it took @X@ times what the same script takes under `cig run` on its bytecode, and most of the difference was for code that nobody ran.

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

@TABLE@

## What else was looked at

- **A hash for each function.** That's the least to read. But memory is mapped by the page, and the page where one function ends has the next one's beginning in it, which nobody would have checked.
- **Larger pieces.** With 64 KB there are a quarter as many hashes to read, 3 KB in cig-orchestrator, and four times as much to check around each function, whose code has 11 KB there.
- **sha256.** The section table has that. BLAKE3 is what a module's own hash is, and it's quick on a processor that has no instructions for either.
