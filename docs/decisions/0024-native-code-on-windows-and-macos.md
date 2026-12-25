<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0024: Native code on Windows and macOS

- Status: accepted
- Date: 2026-12-26
- Amends: 0007 (the native cache: an entry's name, and how its code gets into memory), 0009 (a script is warmed by its own runs: on which systems)
- Issue: otmof-ops/cig-script#349
- Related: the study, [`docs/research/loaders.md`](../research/loaders.md), which has every source and every measurement this stands on; cig-compile#144 (O6)

## Context

cig ran its own machine code on Linux and nowhere else. A stage `c` program for Windows or macOS carried a `native` section and ran its bytecode, and `cig cherry warm` said "cherry is not on this system".

The code itself was never the obstacle: it is made for a processor, it calls cig through one table of functions, and since #394 it does so by one convention a processor on every system. What a system adds is **how bytes get into memory that can be run**, and **what the system does when it refuses**. A probe asked each system, every question in a process of its own, on GitHub's `windows-latest`, `windows-11-arm`, `macos-15-intel` and `macos-latest` (2026-12-26). This is what was decided from the answers.

## The decision

### 1. One way in on Windows and macOS: a copy that is written once

A compiled program's section and an entry the tin keeps go through one call, `Mapped::of_bytes`. The bytes are read from their file once, held to their signed hash as on Linux, and copied.

| system | where the code lies | written | sealed | read back |
|---|---|---|---|---|
| Linux (unchanged) | a compiled program's: its own file, mapped private; a kept entry's: a memory file | through the memory file's descriptor, before any of it is mapped | four seals; never mapped writable | the seals |
| Windows x86-64 | a section of the page file, with no name | through a view that is unmapped again | a second view, read and execute, and then **every handle closed**: with no handle and no name nobody can ask for another view; `VirtualProtect` refuses write access (error 87) | `VirtualQuery` |
| macOS, Intel and Apple silicon | anonymous memory | in place, before it can be run | one `mprotect` to read and execute, then the mapping's maximum protection lowered to the same: `mprotect` and `vm_protect` refuse to raise it (13, `KERN_PROTECTION_FAILURE`) | `mach_vm_region`, both protections |

On no system is a page writable and executable at once. On Windows an unwind record goes with the code and is registered when the code is made callable: without it a panic is still caught at cig's glue, and a backtrace stops at the first native frame (6 frames of 15).

**What it costs** was measured on Linux, where both ways exist: a mapping of a file takes about 1.5 microseconds whatever its length, a copy 7 to 9 for 16 KiB and 47 for 256 KiB. A section is some tens of kilobytes, so a program's start pays 5 to 15 microseconds, once; a kept entry's bodies are copied one at a time, each at its function's first frame.

### 2. An entry's name has its system in it

On Windows and macOS the system's number is hashed into the tin's name for an entry and stands in its header. The bytes would very likely run elsewhere; an entry is still never taken from another system. **Linux's names are what they were,** so no entry there is made again.

### 3. Where the system refuses, the bytecode runs, and the run says why

A refusal is not an error: the program holds no native code and runs its bytecode, with the same output, errors and steps. Arbitrary Code Guard refuses every executable view (error 1655), so cig asks the policy first, names it, and maps nothing. A hardened runtime on macOS refused nothing that was asked, with no entitlement, on either processor.

The run's record has `engine.loader` and, with the loader's own reason, `engine.unloaded`; `cig run --stats` has a counter's line; `--explain-tiers` says the reason. `cig cherry warm` loads an entry before it keeps it, so there a refusal is its error `E2381`.

### 4. What stays off, and why

- **A run that starts a compiler by itself** (decision 0009) is Linux's still. It needs a process as quiet as Linux's idle class, a limit on the compiler's time that outlives the run that started it, and on Windows an answer to who may write the compiler's file. Until then native code is made there when `cig cherry warm` is typed, and every run after it loads it. The timing of a script's runs (0012) and a run's trials (0017) read clocks only Linux's build asks, so on the other two an entry is used as it was warmed and is not timed.
- **A file's code.** No file is mapped to be run on Windows or macOS, a program's own included (below).
- **Windows on ARM.** The probe ran there and its unwind record works. cig-compile makes no code for it, so nothing loads.

## Weighed and not taken

- **Mapping the program's own file.** On Windows it saves the copy and costs an open of its own, a check that the file is the process's image, and a second set of guarantees to keep. On macOS a page of a file does map and run, unsigned too, on Apple silicon as on Intel; it rests on less all the same: a running program's file can be opened for writing, and a signed program whose file was written is killed at every later start.
- **`SEC_NO_CHANGE`,** which would have been Windows' seal: `CreateFileMappingW` refuses it for these sections (error 87).
- **A handle with less access, kept.** It reads as a guarantee and is none: duplicated, it gives a handle that writes.
- **Refusing write-copy.** `VirtualProtect` gives `PAGE_EXECUTE_WRITECOPY` on either view, a private copy the section never sees, as `mprotect` does for a private mapping on Linux. Nothing cheap refuses it. cig never asks for it, and nothing outside the process can change what is run.
- **`MAP_JIT`.** On both processors it answered as anonymous memory did. It is for code that is written again, and cig's is written once.

## What holds it

- `cig-native`'s tests on every system: the way in is called, written to and protected again, and refuses.
- The probe (`crates/cig-native/examples/loader_probe.rs`), so that "the system ended the process" is an answer and not a red job.
- `tests/native_programs.rs`, `tests/native_cache.rs` and `tests/tin_native.rs` on Linux, Windows and macOS: a compiled program's machine code, a kept entry's, an entry under another system's name that is not found, and a refusal under Arbitrary Code Guard that stays a refusal.
- Linux's `cig`, compared before and after function by function: nothing a loop runs through changed.

## What would change it

- **A start-up cost on Windows that the copy explains:** then the view of a program's own file is built for compiled programs.
- **A quiet background process, a lasting limit and a rule for the compiler's file** on Windows and macOS: then a run starts a compiler by itself there, and decision 0009 holds on three systems.
- **A policy that becomes a default and refuses the way in for everybody:** then that system gets an entitlement or another way, and this record says which.
