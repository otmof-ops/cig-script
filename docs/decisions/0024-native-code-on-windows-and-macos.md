<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0024: Native code on Windows and macOS

- Status: accepted
- Date: 2026-12-26
- Amends: 0007 (the native cache: an entry's name, and how its code gets into memory), 0009 (a script is warmed by its own runs: on which systems, and what gives way and holds the compiler on macOS)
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

- **A run that starts a compiler by itself on Windows** (decision 0009). Of what such a start is held to, two things are there. Who may write the compiler's file and its folder is read from their owner and their access list: this user, the administrators, the system and the installer's service, and nobody else; a list that cannot be read whole is no answer, and no answer starts nothing. And the mark of the compiler's file has a changed time, so a copy under the old modified time is another file. Two are not there: a process that gives way to everything else, and a limit on the compiler that holds when its starter is gone. Until then native code is made there when `cig cherry warm` is typed, and every run after it loads it.
- **Nothing of the timing:** a script's runs (0012), a run's trials (0017) and a try of what the rule refused (0023) are timed on all three systems (sections 6 and 7). The three switches stay apart all the same: the tin keeps and loads (`KEEPS`), a run asks by itself (`WARMS_ITSELF`), runs are timed (`TIMES`).

### 5. On macOS a run starts a compiler by itself, as on Linux

Decision 0009 holds such a start to three things, and macOS has its own for two of them.

| what 0009 asks | Linux | macOS |
|---|---|---|
| the compiler's file and its folder can be written by this user and root alone | owner and mode | the same |
| the process gives way to everything else, before it reads anything | `nice` 19 and the idle scheduling class | `nice` 19 and the background state (`setpriority` with `PRIO_DARWIN_BG`): the lowest priority, and its reads and writes on the disk throttled |
| the compiler's processor time has a limit that holds when its starter is gone | `RLIMIT_CPU`, set on the compiler by its process id | `RLIMIT_CPU`, which the asking process has for the moment of the start and the compiler inherits: what the asker has used, two seconds, and the compiler's limit |

**The background state and not a quality-of-service class.** A class is a thread's: the compiler the process starts would not have it. The background state is a process's, a process sets it on itself with a call `cig` already links, and what it starts is in it too. It also lowers the process's priority for the disk, which `nice` does not.

**The starter has its own limit back right behind the start,** so what it does after that is not counted. (The first form left the limit on it. That is nothing to a process that starts a compiler and keeps what comes back, and it ended the library's test program, which asks for compilers and works for minutes.) A limit somebody set before (`ulimit -t`) is never passed.

What a run asks beside itself while it goes on (decision 0015) counts steps and no clock, so it holds on macOS as it is.

### 6. On macOS a script's runs are timed, as on Linux

Decisions 0012, 0017 and 0023 go by two clocks: a process's processor time for a whole run, and a thread's for a turn of a trial. A probe asked both Macs for them (`crates/cig-native/examples/clock_probe.rs`; GitHub's `macos-15-intel` and `macos-latest`, 2026-12-26, three runs each).

| | Intel | Apple silicon |
|---|---|---|
| a thread's processor time: its smallest step, and what a reading costs | 481 to 518 ns; 596 to 788 ns | 125 to 333 ns; 186 to 383 ns |
| the same over 5 ms and over 50 ms of work, beside the monotonic clock read at the same moments | within 0.1% | within 0.12% over 5 ms; over 50 ms within 0.07% twice, and once 0.6% under it |
| through 20 ms of sleep | 1.6 to 5.3 ms of work counted, where 29 to 95 ms passed | 4.4 to 5.5 ms, where 29 to 89 ms passed |
| the core's number, before and after 100 ms of work | read; it changed in one run of three | read; it changed in two of three |
| kinds of core (`hw.nperflevels`) | 1 | 1: the runner is a virtual machine with three cores |

So both clocks are read there with Linux's two calls and macOS's clock numbers, and a record and a trial hold nanoseconds as on Linux.

**A sample's core is its kind.** A record compares runs that ended on one kind of core (decision 0012). On Linux a sample holds the core's number and the kernel says what each core gets done. macOS publishes no such figure, and none is needed: the system says how many performance levels there are and how many cores each has (`hw.perflevel0.logicalcpu`, the level that does the most, and `hw.perflevel1.logicalcpu`), and the number of the core a thread is on (`pthread_cpu_number_np`). A sample on macOS holds the level. **Samples of two levels are never held to each other,** also not where Linux would: there a run on a weaker core that took less time is plainly faster, and here nobody says which level's time is worth more. An Intel Mac has one level and is asked nothing.

**No kind, no sample.** Where the system does not say its levels (macOS 11), says more than two, or gives a core's number that lies in none, the run is not counted, and the script's runs stay untimed on that machine.

**No Mac with two levels has been asked.** The runner says one, and a thread of the user-interactive class and one of the background class took the same time there, within noise either way. What is taken for such a machine and not seen: that the cores of the last level have the first numbers (cores 0 to 3 of an eight-core machine with four of each are level 1's). The levels' order is used nowhere, so a wrong guess there cannot make a slower path look faster by itself; cores numbered another way would put samples of two kinds into one group, and a verdict would then be as good as on a machine whose kinds are not told apart. The probe's lines `core` and `mac-kinds-of-core` on such a Mac show it: the background thread's core number is below `hw.perflevel1.logicalcpu`, and its thread time is the longer.

**A record's name has its system in it on macOS,** as an entry's has (section 2): a sample is not the same thing on two systems, and a home can lie on a share. Linux's names are what they were.

### 7. On Windows a script's runs are timed in cycles

The same probe on GitHub's `windows-latest` (x86-64, 2026-12-26, three runs):

| | what it said |
|---|---|
| a thread's and a process's processor time (`GetThreadTimes`, `GetProcessTimes`) | they move in steps of 15.625 ms: of 16,000 to 17,700 readings through 20 ms of work, two or three differ |
| a thread's cycles (`QueryThreadCycleTime`) | every reading differs; the smallest step is 489 cycles; a reading costs 274 to 286 ns |
| a process's cycles (`QueryProcessCycleTime`) | the same count, summed over its threads: a reading costs 14 to 17 microseconds |
| a thread's cycles over 5 ms and over 50 ms of work, a nanosecond of the wall clock | 2.449 to 2.452, and 2.431 to 2.438 |
| through 20 ms of sleep | 0.06 to 0.57 million cycles more, where 50 million passed |
| the same loop at 1, 4 and 16 times its length: cycles a turn | 4.36 to 4.45 in eight loops of nine; 5.25 in one, whose thread was pushed aside for two fifths of the time that passed |
| the counter's rate | one rate (the processor says so) |

**So a sample holds cycles on Windows,** and a turn of a trial is measured in them. Neither a record (`src/pace.rs`) nor a trial (`src/vm/trying.rs`) uses a time for anything but a pace, a time a step, that is held to another pace of the same record or trial: the margins are ratios (1.01, nine tenths), and the only seconds in a record are the wall clock's, for a verdict's age. Nothing in the arithmetic changes, and no rate is needed to turn cycles into time. A whole run is its process's cycles, read once at its end; a turn is its thread's.

**Cycles are not turned into time, also where the counter does not run at one rate.** On such a processor cycles count the work a core did and not how long it took, which holds two paths to each other as well.

**The unit is in no record. The record's name keeps the units apart:** it has the system's number in it on Windows, as on macOS and as an entry's has. A record that a Windows machine reads was written by one, in cycles, and a home on a share that a Linux machine uses too holds two records for one script.

**The kinds of core are the system's efficiency classes** (`GetLogicalProcessorInformationEx`): a core of a higher class does more. That is an order and no figure, which is what a record uses of a core's capacity on Linux too: two classes are never one kind, and a run on a core of a lower class that took fewer cycles is plainly faster. A sample holds the processor's number with its group.

Windows on ARM answered the probe the same way. Nothing loads there, so nothing is timed.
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
- For the timing on macOS: `tests/warm.rs` there, whose runs decide between a script's two paths by the machine's clock, and the library's tests of the two clocks. The levels are made up in tests that run on every system (`burn::paces::tests`, `pace::tests`): which level a core's number lies in, that no number means no sample, and that runs of two kinds are held to each other in neither direction.
- For the timing on Windows: the library's tests of the two clocks there (a sample grows with work, a thread's count stands through a sleep, the core a sample names is one the system lists), and on every system what Windows writes of its cores, made up, and that a record under another system's name is not read.

## What would change it

- **A start-up cost on Windows that the copy explains:** then the view of a program's own file is built for compiled programs.
- **A process that gives way, a lasting limit and a rule for the compiler's file on Windows:** then a run starts a compiler by itself there, and decision 0009 holds on three systems.
- **A Mac with two kinds of core that numbers them another way,** or says a third: then a sample's kind is told another way, and until then such a run is not counted.
- **A policy that becomes a default and refuses the way in for everybody:** then that system gets an entitlement or another way, and this record says which.
