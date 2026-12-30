<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0042: What a script says goes out in blocks

**Status:** accepted and built, 2026-12-30 (#388, idea I222).

## Context

Each `exhale` was a system call of its own. Making the line `line 4711` takes the VM some 200 nanoseconds. Handing it to the system took more than twice as long again, for a file as for a pipe that somebody reads. So a script that writes a hundred thousand lines for another program waited for the system most of the time.

Other languages gather lines where no terminal reads them, and everybody knows the price:

- What a program said last is gone when it's killed.
- What goes to standard error, or comes from a child process, stands in the wrong place.
- A line comes late, or not until the program is over.

That's why people switch it off (`python -u`, `stdbuf -oL`). A script for system work can't have any of it: its output is what somebody reads to see how far it got.

## The decision

### 1. A script that says a lot has its lines gathered

A lot is: twice in a row, 64 lines came within two milliseconds. From then on lines go into a block, which is written when it has 32 KB. Whether a terminal reads them is asked at that point, and only once: if one does, they go one by one for good.

A script that says a hundred lines, or one line a millisecond, never has a block.

### 2. The block is written before anything else that somebody outside could see

- **An effect.** Whatever changes the world passes one of two functions (`Interp::effect` and `Interp::burning`), and both write the block first: a file, a child process, a variable of the environment. If the reader has gone away, the script ends there and the effect doesn't happen.
- **Standard error.** Whoever writes to it writes the block first, and so does the crash report.
- **A look at the disk.** It may be the file that the lines go to.
- **Standard input.** Somebody may be reading the question.
- **The end** of a run.

### 3. No line waits longer than five milliseconds

A thread writes what has waited that long, whatever the script does meanwhile. So a script that's killed has said what it said, but for the last five milliseconds. The thread is there from the first block on.

If a block had fewer than 16 lines when its time came, lines go one by one again. Each cost more by way of the thread than it did by itself.

### 4. What can't be written is the script's error, as before

A full disk raises at the next line that is said, or at the next effect. At the end of a run it's the run's error, also where the script asked to end with `exit(0)`.

## What it gives

200,000 lines `line 4711`, milliseconds from start to end on a busy laptop, builds as they ship, the least of sixty runs by turns:

| to | before | after |
|---|---:|---:|
| a pipe that a program reads | 136 | 41 |
| a file | 132 | 42 |
| `/dev/null` | 80 | 39 |

For the pipe that was 200,007 system calls and is some two hundred. Thirty lines, and four hundred lines with a millisecond between them, take what they took.

## What was considered

- **To gather always, and write when the block is full or the script is over.** That's what the C library does for a file or a pipe, and what most languages took over. It's the simplest, and has all of the price above.
- **To look at the clock instead of having a thread.** The VM would have to ask at each turn of each loop whether something waits. And a script that sleeps, or waits for a child, wouldn't ask at all.
- **A signal by a timer.** It interrupts the system calls of the script, and those of its children until they've put it back.
- **To write each line at once, but from another thread.** The number of system calls stays, and the order towards standard error has to be made by waiting.

## How it is held

`tests/said.rs` stands outside and looks, with the real program and real pipes and files:

- a hundred thousand lines are the same bytes, and twenty thousand of them are fewer than two thousand calls;
- standard error, an error of the script and a child process stand behind what was said before them;
- somebody who reads along has every line that was said before a file is there;
- a script that sleeps and is killed has said everything;
- a question is out before the answer is read, and a script that reads its own output finds all of it;
- where nobody reads any more, the next effect doesn't happen;
- lines for which there's no room are an error, at the end as well;
- `cig run endless.cig | head -1` ends.

Sixteen mistakes were planted, and these tests see twelve. Of the other four, two change nothing that anybody could see: a question that isn't written before its answer is read is written by the thread five milliseconds later, and an error that the thread met is met again by the next block. The last two are not tested: `proc.apply_layer` needs a sandbox's layer first, and a crash report needs a crash.

## What would undo it

A reader for whom five milliseconds are long and who reads through a pipe. Then a script has to be able to say that a line is to go out at once.
