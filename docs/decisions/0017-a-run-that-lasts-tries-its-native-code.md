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

**A body can be left at any step,** since the code of a script's runs has a way in at the first instruction of each loop that is machine code. The compiler promises that since interface 18 (30 December 2026). A loop without a way in is the bytecode's from its first turn to its last, and a frame in it loses nothing. Until then the runtime looked through the loops of each body. One with a loop of the bytecode's was given all the steps there were, and no trial was of it. That was the top level of many a script: its first loop is over before anybody compiles anything, so the plan leaves it to the bytecode.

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

### 6. All of it at once, for a script's runs (30 December 2026)

Whether a script is faster with its native code is for its runs to say ([0012](0012-a-scripts-runs-decide-its-path.md)), and they needed one on the bytecode for that. The slices do it in the runs that are timed anyway. All functions whose machine code the run has been in are off at once, and on again:

- **Only the bytecode is timed.** What the steps took with native code the run knows of itself.
- **A stretch begins at the step that was drawn,** in the middle of whatever the run does there: machine code is given no more steps than up to it. Otherwise a function that runs for less than its share would have none begin in it, and each would begin right behind such a function. In `everyday/table` that made the bytecode 2.07 times as dear as it is: a third of the stretches had one step in them that takes two hundred microseconds, and comes once in a hundred thousand.
- **What it times is always 8,192 steps.** If it went by the clock, or by what a step took just before, dear steps would speak for more than there are of them. (Fewer only where a step takes long with the native code too: as many as take 0.3 milliseconds there, 256 at the least.)
- **It's timed in eight parts, and the middle one counts.** A step that takes as long as thousands of others is work of the runtime's, and takes as long with native code. So the bytecode never looks dearer for one than it is. Where such steps are most of what a script does it looks cheaper, and whole runs have to say. They take twice as long as the others then at the most.
- **It begins untimed,** with twice as many steps. The native code has had the caches for itself, and the bytecode's own code and data have to come back. In CD of Are We Fast Yet a step takes 1.4 times as long as ever in the first twentieth of a millisecond, and in the whole program 1.18 times as long after 8,192 steps and 1.09 after 16,384. What is left of that is mostly that the VM looks at each call and each loop whether there's machine code for it.
- **Each speaks for the steps since the last one.** The next is due by the count of steps, fifty times as long after it as it cost, give or take half, or after an eighth of the run's time so far. What it cost is what it took beyond what those steps take with native code. The first is drawn from the twenty milliseconds behind the first ten.
- **While a run is checked** its machine code is given as many steps at a time as take half a millisecond, from 16,384 to 131,072, so that the run comes by now and then even where the steps get much dearer. After the check it's given the usual slice again.
- **Without native code no sample is taken.** The compiler has seen what is hot there, and would be asked again for it. So the check itself says where the run stops next. What the next sample was owed in front of a stretch it's owed behind it: a stretch costs the samples its own steps and no more.
- **Not with typed entries,** which call one another and look at nothing while they run.
- **Not beside a trial of one function.** The check is over when the first of those is due, after 537 million steps.
- A frame that stayed in its machine code while that was off makes a stretch void, as it does a trial's turn.

**Held to whole runs** (31 December 2026, the fast cores of an Intel Core Ultra 7 255H): the native code's time over the bytecode's, as a script's checks decided it and by five whole runs of each. Of 47 programs these 17 last long enough to have stretches. In the mean the checks say 1.02 times what whole runs do, and between 0.88 and 1.19. They hold a run to the least that any of the three says of the bytecode, so they err on its side.

| program | by its checks | by whole runs | one over the other | program | by its checks | by whole runs | one over the other |
|---|---:|---:|---:|---|---:|---:|---:|
| permute | 0.029 | 0.030 | 0.95 | cd | 0.332 | 0.315 | 1.05 |
| towers | 0.030 | 0.031 | 0.99 | compute/trees | 0.398 | 0.405 | 0.98 |
| queens | 0.033 | 0.033 | 0.98 | everyday/errors | 0.683 | 0.687 | 0.99 |
| list | 0.044 | 0.045 | 0.99 | everyday/words | 0.818 | 0.927 | 0.88 |
| bounce | 0.034 | 0.032 | 1.04 | everyday/table | 0.439 | 0.380 | 1.15 |
| storage | 0.412 | 0.376 | 1.10 | everyday/matrix | 0.077 | 0.078 | 0.99 |
| json | 0.122 | 0.118 | 1.04 | everyday/graph | 0.190 | 0.193 | 0.98 |
| havlak | 0.439 | 0.367 | 1.19 | everyday/tokens | 0.274 | 0.248 | 1.11 |
| sieve | 0.100 | 0.099 | 1.01 |  | | |  |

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

- Every script test of the VM is also run with its functions going off and on, one after the other and all at once, a stop at each step, by a clock that says they're the same.
- cig-compile's differential suite has every script leave its machine code after each 1, 2, 3, 5, 8 and so on steps, has its functions tried in turns of that length, one after the other and all at once, and has each given up. Every run is held to the tree-walker: its output, its files, its journal.

## Weighed and not taken

- **Timing a function at its entries.** That says what its native code takes. What it's to be held against is what the bytecode takes for the same work, and only a turn on the bytecode says that.
- **Trying a loop without a way back.** It would be off its native code until it ends, for hours if it's a server's.
- **Trying typed entries alone.** A function whose calls all take a typed entry has no body to leave. Off for a turn, a call that lasts would be on its bytecode to its end. Those are the functions that gain the most, and decision 0012 has them.
- **A shorter first wait.** Runs that last less than a second have a next run, which decision 0012 times.
