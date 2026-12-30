# 0017: A run that lasts tries its native code against its bytecode

**Status:** accepted and built, 2026-12-24 (#256, "In-process JIT", steps 5 and 6; #279, S4; #339, step 4b). It adds to [0008](0008-exits-for-guesses.md), [0012](0012-a-scripts-runs-decide-its-path.md) and [0015](0015-native-code-comes-while-the-script-runs.md).

**Research:** [learning.md](../research/learning.md) has the rule for telling two paths apart by noisy times, and [exits-and-demotion.md](../research/exits-and-demotion.md) what a function that is given up leaves behind.

## Context

What to compile is a model's guess. Two things check it. A guess that keeps failing in a body is counted where it fails, and the way in is given up (decision 0008). And a script's runs are timed with the native code and without it, one whole run at a time, until one path has won (decision 0012).

Neither helps a run that lasts. A server that runs for a month has no next run to be timed. And whole runs say that a script is slower with its native code, not which of its functions. #256 asks for both: the run measures whether native code is faster, and where it isn't the function goes back to bytecode.

Two things stood in the way. A run is only in hand at a stop of its bytecode, and a loop that is native from end to end comes to none until it ends. And a frame that leaves native code may not get back: some loops have no way in.

## The decision

### 1. Machine code is given its steps in slices

Native code counts the script's steps against a budget, and leaves where the budget doesn't hold the next one. It was given all the budget there was. Now a body is given 16,777,216 steps at a time. When they are counted it leaves, the run looks whether something is due, and the loop is native again from its next turn on.

**Only a body whose frame always gets back is given less than everything.** From the first instruction of each of its loops the bytecode has to meet a way in before it asks anything that can go two ways inside the loop. `comes_back` in `src/vm/native.rs` works that out once a body, when it's first needed. A body made from a profile has a way in at each loop's head, so nearly all have it.

A loop of 180 million steps takes 207 ms in slices of any size from 131,072 up, and 210 ms in slices of 1,000. At the size that's used it leaves twenty to fifty times a second.

What a body has the VM run in between takes from the same steps (30 December 2026). Until then it got all of its share anew at each such call. So a loop that hands a function to `map` in every turn never came to a stop: nothing in it was tried, and it got no better build.

Something else comes with it: a run that is in one native loop gets another build of its code when there is one (decision 0015).

### 2. A trial has one function off and on again, in turns

- The function is on its bytecode for 131,072 steps or a few more, and on its native code for as long, four to fourteen times each. The rest of the program does what it does in both.
- **The pace of the whole run is taken over each turn:** the time a processor worked on it, a step. It isn't the time that passed, since a game sleeps between two frames.
- **Which of two turns comes first is drawn.** A program has a rhythm of its own. In turns that strictly alternate, one kind could always hold the same part of it.
- The two sides are compared by the rank test of decision 0012, after 4, 6, 9 and 14 turns each. The function is given up where the run is slower with its native code, each turn made 1% longer, at p < 0.005. It keeps its code as soon as the run is faster with it at p < 0.05, or after the last look.
- A frame of the function that has other frames on top is given no more steps, so it leaves at its next one.

### 3. When, and which

The first trial comes after 537 million steps, a second or more into a run. After each, the run has two hundred times as long for itself. The functions that did at least a fiftieth of the run's steps are tried, the one that did the most first, each once a build. The steps on their bytecode count as well: a body that is entered at every call and leaves at once counts none of its own, and is the first a trial should find.

So trials are a two-hundredth of what a run does at the most, and as much of a game's frames.

### 4. What is slower is given up

All the ways into the function's body are closed, as the give-up rule of decision 0008 closes one. Its frames go on in the bytecode, and calls of it no longer look for a typed entry. The kept profile gets the marks it always got, so the next build leaves the function out. The run's time is then no sample for decision 0012, since the run was on both paths.

### 5. It can be seen, and turned off

`cig run --explain-tiers` says of each function that was tried what the run took with its native code and without, and `--json` has it as `tried`. `cig config warm off` turns trials off with everything else cig does by itself.

## What it brings, and what it costs

| | with trials | what they found |
|---|---|---|
| the game loop, 20,000 frames | 0.998 of the time (p = 0.58) | `draw`: 0.67 of the time with its native code; `move`: 0.96 |
| matrix products | 1.003 (p = 0.74) | `product`: 0.19 |
| work whose types change halfway | 1.004 (p = 0.72) | `sift`: 0.19 |

Eleven runs each. Every one of these was decided after four turns.

A game's frames, which #256 names as a risk (six runs of 20,000 frames each, two trials in each run, in microseconds):

| | median | 99th percentile | 99.9th | longest |
|---|---:|---:|---:|---:|
| without trials | 257 | 474 | 582 | 1,558 |
| with trials | 257 | 476 (p = 0.33) | 612 (p = 0.23) | 1,684 (p = 0.63) |

A run that ends sooner executes what it did, to a hundredth of a percent on the bytecode and to two tenths where native code calls the runtime at every turn.

**No program we have gives a function up.** The model, the marks and the give-up rule leave little to find: even a loop that meets a float at every twentieth int runs three times as fast compiled. This is the net under them, for the program nobody has shown us yet.

## What holds it

- Every script test of the VM is also run with its functions going off and on, a stop at each step, by a clock that says they're the same.
- cig-compile's differential suite has every script leave its machine code after each 1, 2, 3, 5, 8 and so on steps, has its functions tried in turns of that length, and has each given up. Every run is held to the tree-walker: its output, its files, its journal.

## Weighed and not taken

- **Timing a function at its entries.** That says what its native code takes. What it's to be held against is what the bytecode takes for the same work, and only a turn on the bytecode says that.
- **Trying a loop without a way back.** It would be off its native code until it ends, for hours if it's a server's.
- **Trying typed entries alone.** A function whose calls all take a typed entry has no body to leave. Off for a turn, a call that lasts would be on its bytecode to its end. Those are the functions that gain the most, and decision 0012 has them.
- **A shorter first wait.** Runs that last less than a second have a next run, which decision 0012 times.
