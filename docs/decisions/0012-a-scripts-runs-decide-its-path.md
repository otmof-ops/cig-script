<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0012: A script's own runs decide whether it uses its native code

- Status: accepted
- Date: 2026-12-23
- Amends: 0009 (section 8: what the `warm` setting turns off; native code that is there is used unless the script's runs were slower with it)
- Amended: 2026-12-30 (section 1: a run is held to parts of itself, and none is on the bytecode only to find out; otmof-ops/cig-script#388); 2026-12-31 (section 1: a step without native code is held to one right in front of it; #388)
- Issue: otmof-ops/cig-script#339, phase 3b

## Context

A script whose runs agree is compiled without anyone asking (decision 0009). Whether that pays is decided by a model that counts machine instructions, and whatever it decided held until the script or the compiler changed. #339 asks that cig checks its own guesses on the machine and the scripts it runs. The study is [research/learning.md](../research/learning.md) (R11). Its section 6 names ten measurements to make before anything is built, and its section 9 has what they came to.

What they found, on an Intel Core Ultra 7 255H:

- **One of the twelve benchmark programs that compile themselves is slower for it.** `richards` takes 1.08 of its bytecode's time. The model expected a gain, from figures that were counted before the VM's records and closures got cheaper. Nothing would have found that out but a run.
- **cigo, warmed by hand, is slower in all thirteen commands,** by 1% to 10%. Its short commands execute 0.3% more instructions and take 10% more time: the time goes into loading code they hardly use, and a count of instructions does not see it.
- **Runs of one script differ by 4% to 5%** (standard deviation over mean, CPU time) on an idle machine, on whichever core, and by 25% on a busy one. Nearly all of the second is the core: on a machine with three kinds the same program took 27 ms on one and 58 ms on another. Among runs on one kind it is 7% to 9%.

## The decision

### 1. The runs are timed, and the script goes with the faster path

The two paths are the bytecode with the native code the tin has, and the bytecode alone. They print the same, fail the same, count the same steps and write the same journal, which the differential suite holds them to. So the choice between them can cost time and nothing else.

A **sample** is one run: its steps, the CPU time of its process up to the end of the script's own work, and the core it ended on. Its **pace** is CPU time a step. CPU time and not the clock on the wall: waiting for a disk or a child is in neither path's gift. The steps make a run with twice the work comparable.

| stage | what a run does |
|---|---|
| before there is native code | a run that writes its profile, or starts the compiler, also leaves a sample. The last eight stay |
| the first run of a new build | is not a sample: it is 2% to 29% dearer, for files no run has read yet |
| the next three | run on the native code. Where each took less than nine tenths of the least the bytecode took, it is **plainly faster**, and that is the end of it |
| where no whole run on the bytecode is there to hold them to (decision 0015: the script's first run got its native code while it ran, and was no sample of either path) | each is held to parts of itself for which its native code was off (below) |
| otherwise | **each run draws its path,** one in two. When both have 5 runs, and at 8, 12, 18, 27 and 40, the two are compared |
| decided | nothing is timed and nothing written any more. **Slower:** runs use the bytecode alone. **Faster**, or **the same** after forty of each: they use the native code |

**No run is on the bytecode only to find out** (amended on 30 December 2026). Until then a script with no whole run on the bytecode got one behind its three checks. Where the native code is good, that run is the script's worst: in the first twenty runs of 47 programs it was twice as long as the others or longer in 16, eight times in Json of Are We Fast Yet, and 33 times in Queens. So a run of the checks finds out by itself, in the way a long run tries its functions ([0017](0017-a-run-that-lasts-tries-its-native-code.md), section 6):

- **In parts.** Now and then all of its native code is off for some 25,000 steps, a quarter to a half of a millisecond, and the last third of that is timed, in eight parts. As many steps right in front of it are timed in the same way, with the native code. The places are drawn. Between two of them the run has fifty times as long for itself as one cost it, or an eighth of its time so far where that is more, give or take half of it. So the check is a fiftieth of a run at the most.
- **What the run would have taken on the bytecode:** each step since the last stretch so much longer as a step in this one is than a step right in front of it, by the middle one of eight parts on either side. A script may parse first and count later, and both are in. (Amended on 31 December 2026. Until then a step of the stretch was held to what the steps since the last one had taken in all. That had every sort and every long search in it, whose time is the same on both paths, and the middle part has none. So a script with half of its time in `sort` looked quicker on its bytecode than it was, by just that half: one had two whole runs there that took 1.38 times as long.)
- **Three such runs are held to that as they are to whole ones:** each under nine tenths of the least that any of them would have taken, and the native code is plainly faster.
- **A run that is over before 10 to 30 milliseconds** has no such part. The script's first run says it then: it was on its bytecode until its native code came, a hundred stretches of 16,381 steps or more. The middle one of these is what a step takes. (The middle one, since a run that first reads its input has a step that takes as long as thousands.) What a script does first may still take longer a step than the rest. So by this the native code has to be twice as fast. If it isn't, the next run is on the bytecode: at the most twice as long as one of a few hundredths of a second.
- **Where parts of three runs don't say it,** it's asked in up to twelve. After that the middle ones count.
- **Whole runs are drawn as before, but only where the two are near:** where by its parts the bytecode takes no more than a sixth longer. (Parts make it a tenth dearer than it is at the most.) What costs a script time is found there, as a slower path was found before, and a run on the bytecode costs little.
- One case is left that has a whole run on the bytecode behind its checks, however long that takes: a script that was warmed by hand before it ever ran, and whose runs are too short for a part, or whose native code has typed entries, which look at nothing while they run.

`--explain-tiers` says which it was, and `--json` has it as `held_to`.

### 2. How a difference is known to be one

By ranks (Mann and Whitney), exactly, one-sided, as `cig bench` compares two commands (`src/ranks.rs` is one module for both).

- **Slower** needs the native code to be slower than a bytecode 1% dearer than it was, at a chance of 0.5% that two equal paths look so at that look; and slower in all, by the medians, so that a script whose many short runs lose a little keeps the code its few long ones gain much by.
- **Faster** needs a chance under 5%. It keeps what is there, so it needs less.
- **Like is held to like.** Two samples are compared where their steps are within a sixteenth of each other and their cores are of one kind (seven eighths of the strongest one's `cpu_capacity`, as the kernel has it). A script with several commands is several kinds of work: cigo's paces lie 330 times apart.
- **Native code that was plainly faster on a weaker core is plainly faster.** The scheduler gives long runs the strong cores, so a script that got much faster often runs on the weak ones since.

### 3. What a verdict holds for

Until something it rests on changes, and thirty days at the most:

| what changes | what happens |
|---|---|
| the script's text | another module, so another record |
| the native code: another compiler, another profile, another cig | another build, by the MAC in its entry's header: timed from the start, held to the bytecode's last eight runs |
| cig's version, or what the processor can do | another record. Two versions or two machines that share a home each have their own |
| thirty days | timed again |
| `cig cherry reset [<script>]` | forgotten |

The same answer of the same compiler to the same profile is the same build. `cig cherry warm` of a script that was slower with that very code keeps it, says so, and leaves the verdict.

### 4. Where it is kept

One file a script under `tin/paces/`, at most 1,632 bytes, written whole or not at all as the kept profile is (`src/burn/paces.rs`; the layout is in `src/pace.rs`). It ends in a hash of itself and not in a MAC: it decides which of two equivalent paths a run takes, so whoever can write it can make a script slower and nothing else, and could as well delete the native code. A file that is cut short, damaged, too long or of another script is no record, and the timing starts over. `cig tin gc` drops one that no run has read for thirty days.

### 5. It can be seen, and turned off

- `cig run --explain-tiers` has a line for it, and `--json` a `timing` object: the stage, what this run was told to do, the runs of each path, their ratio, and when it was decided. `cig cherry why` says the same of a script without running it.
- `cig config warm off` stops all that cig starts by itself: no compiler is asked, no run is timed, nothing is written. What was decided stands, and native code of which nothing was decided is used.

## What it never does

- It never changes what a script prints, its errors, its steps or its journal.
- It never times a script with no native code and no warm function: 76 of 79 everyday scripts leave nothing and pay nothing.
- It never times a dry run, a recording, a compiled program, a run with raised rights, or one that ended in an error, which did a part of its work.
- It never writes for a script that is decided.
- It never opens a hardware counter. A user's process is refused one on the machine this was measured on (`perf_event_paranoid` is 4 there).
- It never sends a time anywhere.

## What it costs and what it brings

The rule was played over 4,976 recorded runs of 40 cases: idle and busy, pinned and free, the benchmark programs and cigo's commands as one script. A thousand trials of each case, a hundred runs a trial (`cargo test --release --lib -- --ignored --nocapture a_thousand`).

| | without it | with it, over a hundred runs | runs until it is decided (median) |
|---|---:|---:|---:|
| `richards`, as a user runs it | 6.6% slower than its best path | 1.4%, and nothing after that | 22 to 30 |
| `richards`, on a performance core | 13.7% | 1.6% | 16 |
| cigo's commands, warmed by hand | 4.5% | 1.3% | 58 |
| the plain winners (`fib`, `loop`, `mandel`, `sieve`, `fannkuch`, `nbody`) | 0 | 0.00% to 0.07% | 4 |
| all forty cases | | 0.49% in the mean, 1.58% at the most | |

- **Both losers are found** in 999 of 1,000 trials or more, and none of the others is given up in more than 15.
- **A path held to itself** is found slower in 0.27% of 24,000 trials of a hundred runs, one run in 37,000.
- **A script that is decided pays** 5,800 instructions a run, 2 to 3 microseconds, for one small file it reads. A timed run writes it too: 22 microseconds on ext4, 5 on a tmpfs, at most 87 times a build.

## Weighed and not taken

- **R11's margin of 3%, looks at 5, 10, 20 and 40, and a chance of 1% at each.** Over the same recordings that finds cigo's loss in half of the trials, and `richards`, as a user runs it, in 94%. With 1% it finds both in all of them, and a path held to itself is found slower no more often than the study allowed (one run in a thousand).
- **Drawing the bytecode one time in three.** It costs as much and takes longer.
- **Timing inside one run, for every answer.** (Section 1 has it since 30 December 2026 for the answers it's good at.) The VM stops each 16,381 steps to take a sample, so a run could turn its loops' machine code off and on between two samples and compare the two on one core within milliseconds. It was built and measured. Where native code wins big it is far more precise than whole runs. But machine code can only be entered again where it has a way in, and giving every loop one costs `mandel` 36% more instructions; and in most scripts where the answer is open a run has 4 to 8 such windows with different work in each, the middle half of them 70% of their median apart or more, where whole runs differ by 5%.
- **Dividing by the time the start took,** as a yardstick for the core's speed. The start varies more than the script does (13% against 4%).
- **A verdict a function.** It would need a clock at every entry, or trials that leave one function out at a time. A script's losing function goes with the rest of its native code for now. The marks of decision 0008 already take single loops out of the next build where their guesses fail.
- **Building what the model refused, to see.** Only a build could find that the model leaves loops that pay. Nothing was counted when this was decided. It was counted since, and it is built: [decision 0023](0023-a-function-the-rule-refused-is-tried.md) has one such function at a time built and timed inside a run.
- **Simulating three million runs.** The rule is short enough to be played over real ones.

## What would change it

- **The model's figures.** Two of these losses are figures in cig-compile's plan that are out of date (a record in a list, otmof-ops/cig-compile#150) or missing (what loading a byte of code costs in time). Once they are right the runs will have less to find.
- **A kernel that says nothing of its cores** on a machine that has two kinds: then all count as one, a trial there more often ends with "the same", and the native code stays.
- **Compiled programs** take no samples and write nothing where they run (decision 0004), so they learn nothing there.
