<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0016: A first run that goes on starts over on the VM

- Status: accepted
- Date: 2026-12-24
- Amends: 0002 (the addendum: under `auto` a script longer than 4 KiB takes the tree-walker in its first two runs)
- Issues: otmof-ops/cig-script#256 ("hot loops never seen before: this run benefits"), otmof-ops/cig-script#339 (step 4b)
- Research: [released-runtimes.md](../research/released-runtimes.md) and [cost-model.md](../research/cost-model.md) (what the lowering costs a first run), and the first runs measured in the text

## Context

A script of up to 4 KiB is lowered by its own first run and is on the VM from the start. A longer one takes the tree-walker twice: making its bytecode takes longer than most runs do, and #259 allows a first run 10% over the tree-walker's time. The third run finds the module that the second left behind.

That is right for the many runs that end at once, and wrong for the few that go on. A loop takes three to four times as long on the tree-walker, and native code is only entered from the VM. So the first run of a game or of a simulation of 300 lines stayed on the slowest of the three engines for as long as it lasted. And while somebody is editing a script, every run of it is a first run.

What it costs to be on the VM from the start (Intel Core Ultra 7 255H, static release build):

| script | first run on the tree-walker | lowered at once |
|---|---:|---:|
| 5 kB | 2.2 ms | 3.2 ms |
| 19 kB | 3.1 | 6.6 |
| 92 kB | 7.8 | 20.9 |

So neither is right for every run, and nobody knows at the start which kind it is.

## The decision

**A first run begins on the tree-walker. When it has gone on for long, it starts over on the VM,** if nobody can tell.

### 1. When it looks

After twice the time that lowering the script takes: 450 cycles for each byte, against 170 for a step on the tree-walker. That is 5.3 steps a byte, 99,000 for a script of 19 kB, some four milliseconds into the run. It looks once.

### 2. When it may

The two engines hold a script's variables and its place in it in ways of their own, so a run cannot go over in the middle. But a script changes nothing outside itself except in a `burn` block. A run that opened none can be thrown away and begun again. Three things are noted while it runs:

- **It did something that is done once**: opened a `burn` block, declared a pack, read standard input, slept, wrote a line of the log, lit a chain, touched a pass. Then it stays where it is.
- **It read something that may be another the next time**: a file, a clock, a variable of the environment. Then it starts over only if it has printed nothing yet.
- **What it printed.** That is out. The second run prints the same, since the same script does the same with the same input on both engines, and leaves out as much as the first had printed.

Every builtin says which it is: its effect was there already (`Pure`, `Read`, and those a `burn` block is for), and the fifteen whose call is not to be made again are marked (`only_once`). A test holds the list.

### 3. How

The script is left past every `ashtray` and `finally`, as if it had never run. Its tree is lowered, the module is kept in the tin for the next run, and the same process runs it from the beginning, with the same kernel, the same output and the same run record. The step budget counts from nothing: it is the script's, and the first part was nobody's run. From there on it is any run on the VM. It takes its samples, and when it goes on still, its native code comes (decision 0015).

**What it printed is held to what the first run printed,** by a hash. Should the two ever differ, that is an error of cig's (`E900`) and is said, rather than left in the output.

### 4. A script that waits

A program that waits for a clock in its loop has done what is done once by the time it looks: most games would stay on the tree-walker. Such a script says so in its text. One that calls `time.sleep_ms` anywhere, and is no longer than 64 KiB, is lowered by its own first run: at most twelve milliseconds, which nobody notices beside a wait.

## What it brings

The first run of a script that multiplies two matrices of `n` rows, by the length of the script; milliseconds, 15 runs each, taken in turns:

| | n = 0 | 24 | 32 | 40 | 48 | 64 | 96 | 160 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 5 kB, before | 1.8 | 3.0 | 4.6 | 7.6 | 11.6 | 25.2 | 81 | 372 |
| 5 kB, after | 1.9 | **3.7** | 4.3 | 5.3 | 5.8 | 9.1 | 21 | 40 |
| 19 kB, before | 2.6 | 4.0 | 5.5 | 8.4 | 12.5 | 25.7 | 82 | 364 |
| 19 kB, after | 2.6 | 4.0 | 5.5 | **10.1** | 11.1 | 14.0 | 28 | 50 |
| 92 kB, before | 5.9 | 7.2 | 9.0 | 11.6 | 15.6 | 28.7 | 83 | 372 |
| 92 kB, after | 5.8 | 7.3 | 8.9 | 11.6 | 15.8 | **40.0** | 52 | 104 |

- **A run that ends before it looks costs what it did.** Most do.
- **One that ends just after pays** 0.7, 1.7 or 11 ms, 1.2 to 1.4 of its time (the bold ones), once for each text of the script.
- **A long one takes a third to a ninth.**

## What stays exact

- What a script prints, its errors, how it ends, its burns, its steps and its journal. In cig's own tests every script that is run for the VM's sake also begins on the tree-walker and looks at its first, second, seventh and fortieth step.
- A run that may not start over is the run it was, on the tree-walker.
- `--engine tree` stays on the tree-walker, `--engine vm` starts on the VM, and `cig config auto_lower off` lowers nothing.

## Weighed and not taken

- **Lowering every script at once.** The second and third run of a longer script would win some of it back. But a first run would take up to three times as long, and #259's bar is there for a reason.
- **Lowering beside the run,** on a thread from the start, to have the module at hand when it looks. It costs every first run a thread and a second parse, for the few that need it.
- **Going over at a function's call,** which would need no second run. A function's variables outside itself lie in the tree-walker's scopes, and a closure that went over would see others than one that did not.
- **Guessing from the text:** a loop with a large count, a `while true`. Nearly every script of this length has a loop somebody could be waiting for.
