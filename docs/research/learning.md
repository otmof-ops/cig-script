# A chooser that learns from its own measurements

cig picks one of several equivalent paths for a script from a cost model. The
third phase of [#339](https://github.com/otmof-ops/cig-script/issues/339)
builds that model. Phase 3b lets measured runs correct it. This is research R11
of that issue: how a chooser learns from few, noisy, millisecond-long runs
which path is faster, what that is worth, and when what it learned stops being
true. It rests on [cost-model.md](cost-model.md),
[exits-and-demotion.md](exits-and-demotion.md) and
[kept-profile.md](kept-profile.md).

## Status

- **Read whole.** #339, the three pages above, and the statistics of
  cig-script's `src/cli/bench/ab.rs` (lines 1 to 250).
- **Read in part, cig-compile.** `src/benchgate.rs` (1 to 120, 320 to 459) and
  `src/autogate.rs` (1 to 110, 440 to 528,
  600 to 625).
- **Read in part, papers, by page.** Diniz and Rinard (1 to 7 of 14), Lau and
  others (1 to 8 of 13), Rǎducanu and others (1, 2, 6 to 9 of 12), Auer and
  others (1 to 4 of 22), Kalibera and Jones (1, 5 to 10 of 12), Georges and
  others (1, 8 to 10 of 20), Ansel and others (1, 4, 5), Barrett and others (1
  to 9 of 40), Kaftan and others (sections 4 to 7), Garivier and Moulines (1 to
  5, and the results cited below), Garivier and Kaufmann (1 to 4).
- **Abstract only.** Russo and others.
- **Not opened, bibliographic record only.** Milepost GCC, Fursin and others
  2005 (abstract in a search result), Mytkowicz and others 2009, Even-Dar and
  others 2006. No claim below rests on their text.
- **Read in the pinned trees.** OpenJDK `jdk-27-ga` and Graal `vm-25.2.4` (GPL,
  ideas only), V8 `15.8.62.31`, WebKit `wpewebkit-2.54.3`, ART
  `android-17.0.0_r1`, .NET runtime `v11.0.0`, PyPy `release-pypy3.12-v8.0.1`.
- **Measured since,** on 2026-12-23: the ten measurements of section 6, but for
  what needs a reboot, a battery or another machine. Section 9 has them, and
  what they changed. Sections 1 to 8 are as they were written before.
- **Built** from both, as
  [decision 0012](../decisions/0012-a-scripts-runs-decide-its-path.md):
  `src/pace.rs` and `src/burn/paces.rs`. The simulator was not needed: the rule
  is played over recorded runs (`src/pace.rs`, `against_the_recordings`).

## The answer

1. **On the counts of the cost model a full learner is worth less than its own
   1% budget.** Over the 43 cases the most any chooser could gain on the model
   is 0.84% to 0.87% in the mean. 0.33% to 0.34% of that is reachable by
   choosing among paths that ship. No reachable case is over 1.7%.
2. **One rule gets all of the reachable part:** stop using a warmed body that
   is measurably slower than the VM. "Measurably" is the catch. At the 3%
   margin proposed here, it fires on none of the 43.
3. **The cases it exists for are outside the 43.** They are a profile that lies
   (`nbody` at 1.0959 of cold), a `quick` loop that loses and never closes
   (15.7% to 22.3% of a turn), and wherever time and instruction counts
   disagree (`richards`: 1.021 by instructions, 0.74 by cycles).
4. **The problem is identifying the better of two arms with a stated
   confidence, then stopping.** It is not minimizing regret forever. A
   regret-minimizing bandit never stops sampling, and every sample of the
   unused path costs cig a write.
5. **No pinned VM measures one compiled version against another.** All seven
   count events. The nearest relatives are a research build of J9 (Lau and
   others) and Vectorwise.
6. **The design is a two-arm test against the VM,** since the VM is the arm
   that always exists. The baseline is free, from the runs before the build
   lands. An interleaved trial runs only when in doubt, and the verdict is
   frozen until a named event.
7. **Runs needed:** 5 a side is the least at which Mann-Whitney can say
   anything at 1%. At a spread of 2%, a 3% gap needs 6 to 10 a side and a 1%
   gap 52 to 85. At a spread of 5%, a 3% gap needs 36 to 59.

## 1. What learning can buy

**The counts.** [cost-model.md](cost-model.md) builds 43 cases five ways and
counts user instructions. The plan is the best build in 24. The other 19:

| cases | best build | plan over best | a path a chooser can pick? |
|---|---|---:|---|
| `countto`, `float` (kit) | every form | 20.4%, 1.52% | no: a counting build, and "no choice of the plan's" |
| `trees`, `richards`, `spectral` | bytecode | 1.69%, 1.59%, 1.24% | yes |
| cigo, 13 cases | bytecode | 0.52% to 0.97% | yes |
| cigo's corpus-score driver | bytecode | 0.05% | yes |

**In all,** each case weighted equally:
- The five named programs sum to 26.44 points.
- cigo's fourteen sum to 9.85 to 10.25. That is 0.97 + 0.59 + 0.54 + 0.54 +
  0.52 + 0.05 = 3.21, plus eight short commands at 0.83 to 0.88.
- The other 24 are at most 0.03 each, so 0.72 at most.
- Mean ceiling: 36.29 / 43 = **0.84%** to (36.69 + 0.72) / 43 = **0.87%**.
- Without `countto` and `float`: 14.37 / 43 = **0.33%** to 15.49 / 43 =
  **0.36%**.

An instruction-weighted total cannot be made from the published rows.

**The one rule's share.** The 17 cases whose best build is the bytecode sum to
14.37 to 14.77 points, 0.33% to 0.34% in the mean. That is all of what a choice
among shipped paths can reach, and about two fifths of the whole ceiling. The
rest is `countto` and `float`, which is the generator's to fix.

**What the rule gets in practice.**
- At a 3% margin: nothing. The largest reachable gap is 1.69%.
- At a 1% margin: `trees`, `richards` and `spectral`, (1.69 + 1.59 + 1.24) / 43
  = 0.105% in the mean. Section 3 prices that at 52 to 85 runs a side at a
  spread of 2%.
- cigo's 0.52% to 0.97% is under any margin a millisecond run can resolve.

**After the changes already decided** the ceiling falls again. The frame fix
takes 0.7 points off `trees` and 0.5 off `spectral`. Dropping cigo's 28 bodies
by volume takes 474,825 of `--version`'s 645,713 extra instructions; the same
share is taken here off the other short commands, `audit task-01`, and `run`
and `audit` of 52 tasks. By subtraction (an estimate, not a count) the
reachable sum is about 7.0 points, 0.16% in the mean; `richards` and the two
commands that run `hook_line_canonical` are 3.0 of it.

**Where learning is worth more than the counts show.**

| case | size | who else catches it |
|---|---|---|
| a lying profile: `nbody`, `richards` | 1.0959 and 1.0940 of cold | the marks of [exits-and-demotion.md](exits-and-demotion.md), which rebuild; a measured verdict is the backstop |
| a `quick` loop that loses and never closes (map by a string, string `+`) | +15.7% to +22.3% of the cold turn in the kit's loops | nobody in a run; the plan, from operand types |
| a site that misses in a real program (`hook_line_canonical`) | 0.54% and 0.97% of the run | under any margin |
| time against instructions | `richards` 1.021 by instructions, 0.74 by cycles | nothing; not measured |

**The one timed table says more, and it is noisy.** #339's table (18 programs,
noise "up to about 10% a row") has the best of three paths at 0.98 of Lua
against 1.01 for compiled alone. `cig run` can only choose between bytecode and
warmed. There bytecode wins two rows: `regex-ish` 0.43 against 0.52, and
`words` 1.46 against 1.58. Taking the minimum is worth (0.827 x 0.924)^(1/18) =
0.985, so 1.5% in the geometric mean. Both rows contradict the later counts
(0.9508 and 0.9681 of cold), and a minimum over noisy medians is biased low.

**So: design for the few cases.** Build the measuring and the explaining,
because they are cheap and feed `cig bench`. Build one switch, warmed back to
the VM. Expect it to fire rarely. Measurement 3 of section 6 decides whether
more is worth designing.

## 2. What others do

**cig's own gates.**

| gate | how it decides a difference is real | lines |
|---|---|---|
| cig-script `src/cli/bench/ab.rs` | samples interleaved, order alternating in each pair; two-sided Mann-Whitney, exact p with no ties and at most 400 pairs; `faster` or `slower` only when p < 0.01 and the median moved over 2% | 12 to 17, 28 to 30, 86 to 94, 104 to 157, 218 to 243 |
| cig-compile `src/benchgate.rs` | median over 5% slower and a one-sided Mann-Whitney at 5% (normal approximation, tie and continuity corrections); under 5 samples a side the medians decide alone; a spread over 5% on either side is noisy and never gated | 47 to 62, 345 to 355, 413 to 447 |
| cig-compile `src/autogate.rs` | held at 1.05 of the best path; over it, the test asks whether the side is slower than the best's samples times 1.05; noise excuses only when the spread is over 5% and the samples overlap | 66 to 68, 492 to 520, 605, 621 to 623 |

cig-script has no `benchgate.rs`. The file #339 names is cig-compile's.
**Take** `autogate.rs`'s form: scaling one side by the margin makes margin and
significance one test.

**The pinned trees. None measures one compiled version against another.**

| tree, file and lines | what it reads to decide | goes back on |
|---|---|---|
| HotSpot, ideas only: `share/compiler/compilationPolicy.hpp` 155 to 159, 189 to 224; `compilationPolicy.cpp` 895 to 943 | call and loop counts against thresholds scaled by queue length; an event rate per millisecond for queue order and stale tasks; "about 30% slower" for profiled code is a constant in a comment | traps and deoptimization |
| Truffle, ideas only: `truffle/docs/TraversingCompilationQueue.md` 61 to 71 | the count times its growth in the last millisecond; a target compiled before goes first | invalidation |
| V8: `src/execution/tiering-manager.cc` 434 to 474 | flags, a filter, efficiency and battery modes, invocation counts, bytecode size; the file reads no clock | deoptimization |
| JavaScriptCore: `Source/JavaScriptCore/bytecode/CodeBlock.cpp` 2853 to 2886 | exit counts against a threshold doubled for each retry | exit counts, and age: code nothing marked for 5 to 60 s, by tier, is dropped (1277 to 1323) |
| ART: `runtime/jit/jit.cc` 1478 to 1505 | hotness thresholds; its CPU-time reads (857, 888) time a verification pass for a log line | nothing measured |
| .NET: `src/coreclr/inc/clrconfigvalues.h` 475 to 498 | 30 calls, after a 100 ms delay that restarts; the timer delays counting and times no code | nothing measured |
| PyPy: `rpython/rlib/jit.py` 566 to 597 | counters with decay (1039, 1619, 200 guard failures) | guard failures |

**The papers.**

| source | what it does | for cig |
|---|---|---|
| Diniz and Rinard, PLDI 1997 | several versions of one code; a sampling phase runs each for a fixed interval and measures its overhead, a production phase runs the least, then it samples again; sampling intervals of milliseconds, production of 5 to 1,000 s; a bound only if costs change no faster than an exponential decay (sections 4.1, 4.4, 5) | **adapt:** this is #339's "fixed re-check schedule", and it goes into the simulator as a strategy. **Reject** resampling by the clock, since cig's breakpoints are known events. **Take** section 5's point that no sampling scheme has a bound unless the rate of change is limited |
| Lau, Arnold, Hind, Calder, PLDI 2006 | in J9, alternates two versions of a method in bursts whose length and spacing are randomized (their section 3 argues for a random pick at each entry; 6.2 is what was built), times them with the cycle counter, drops the slowest of each chunk, and declares a winner at a set confidence on the difference of means, after at least 10,000 samples; fixed-size samples need 10,000 for a 2% gap and 1,000 for 10% (5.2, 6.3); overhead 0.4% idle and 1.5% while sampling, up to 5% (6.4); level O5 is slower than O4 on about a third of 101 hot methods, worst 21% (2.2) | **take:** random assignment, so work that differs falls on both arms alike; confidence before a verdict; a cap on the trial. **Adapt:** their sample is a call, thousands a second, and cig's is a process, so tens and not thousands. **Reject:** a dispatcher at every call |
| Rǎducanu, Boncz, Żukowski, SIGMOD 2013 | many "flavors" of one primitive; cost is cycles a tuple; `vw-greedy` explores a random flavor for 32 calls every 1,024 and takes the best recent one in between, and skips the first 2 calls of a phase (3.2); on a trace the twelve best settings are 1.013 to 1.020 of the optimum (Table 5), the best of them exploring 2 calls in 1,024 | **take:** cost per unit of work (time a step); drop the first run after a change; fixed periods keep the state tiny. **Reject:** exploring for ever, at 0.2% to 3% of the calls, which is cheap when flavors cross over and dear when one path is ten times slower |
| Kaftan, Balazinska, Cheung, Gehrke, arXiv 2018 | Thompson sampling on Gaussian rewards; each worker's state merged with a store every 500 ms; epochs joined or dropped by a Welch test for change (sections 4 to 6); 0.03 ms a round (7.3) | **adapt:** local state that tolerates a stale merge is the kept profile's rule. **Reject:** a choice drawn at random for ever, which is flips by design; a round costs 3% of a 1 ms run |
| Auer, Cesa-Bianchi, Fischer, Machine Learning 2002 | UCB1: play the arm with the highest mean plus sqrt(2 ln n / n_j); regret at most 8 times the sum of ln n / gap, and a term that does not grow with n, for independent rewards in [0, 1] (Theorem 1) | **reject as written.** A suboptimal arm is played up to 8 ln n / gap^2 times (their equation 2). At a gap of 3% of a run and n = 100 that is 40,900 plays, so it never commits. It has no switching cost and never stops. A form scaled by the measured spread goes into the simulator |
| Garivier and Moulines, ALT 2011 | discounted and sliding-window UCB for rewards that change at unknown breakpoints; regret of order sqrt(T x breakpoints) but for logarithms, where the horizon and the number of breakpoints are known in advance (Remarks 3 and 9), and no policy beats sqrt(T) (Theorem 13) | **take the lesson:** forgetting is how drift is handled, and unknown breakpoints are paid for with steady exploring. cig knows most of its breakpoints for nothing (a new cig, a new generator, a new text, a new CPU) |
| Garivier and Kaufmann, COLT 2016 | best-arm identification at a fixed confidence: the answer may be wrong with probability delta at most; a lower bound on the samples that takes (Theorem 1), and a rule for sampling and stopping that meets it as delta goes to 0 | **take the frame.** "Noise never flips a choice" is a confidence requirement, and after the answer nothing more is paid. **Adapt:** two arms, and cig's rank test at fixed looks |
| Ansel and others, OpenTuner, PACT 2014 | a bandit with a sliding window shares tests among search techniques over a huge configuration space, each test a timed whole run (3.2.1) | **reject** on a user's machine. **Adapt** for `cig bench`, which could search the plan's figures the same way |
| Kalibera and Jones, ISMM 2013 | spread lives at levels (iteration, execution, build); repeat where it is cheap and large, r_i = ceil(sqrt(c_(i+1)/c_i x T_i^2/T_(i+1)^2)); execution-level spread from 0.4% to 30.3% by benchmark; link order moves one program by 4% (7.1, 8.2, 9.3) | **take:** measure the spread at each level before choosing counts. cig's levels are the run, the boot and the build. **Adapt:** a fixed layout offset for one native entry is part of what this machine's chooser wants; `cig bench` has to average it out |
| Georges, Buytaert, Eeckhout, OOPSLA 2007 | start-up is measured over many invocations with a confidence interval; the first is dropped because it changes what later ones find (4.1) | **take:** the first run after a build is not a sample |
| Barrett and others, OOPSLA 2017 | 30.0% to 43.5% of VM and benchmark pairs reach a steady peak; environment size, frequency scaling and `perf`'s own sampling move results (1, 3.5) | **take** for the simulator: runs are not independent draws. cig's process ends before any warm-up, so the state that matters is the machine's |
| Russo and others, 2018 (abstract) | a tutorial on Thompson sampling | a simulator strategy only |

## 3. How many runs it takes

**The formula.** For two paths with n runs each:

`n = (pi / 3) x 2 x (z_a + z_b)^2 x (CV / d)^2`, rounded up, never under the
floor below.

- `d` is the true relative gap and `CV` the spread (standard deviation over
  mean) of one run's cost.
- `z_a` is the normal quantile of a one-sided test at the significance and
  `z_b` that of the power.
- `2 (z_a + z_b)^2 (CV / d)^2` is the two-sample test of means.
- `pi / 3` = 1.047 is what the rank test costs. Its statistic has mean P(X < Y)
  = Phi(d / (CV sqrt 2)), about 1/2 + 0.2821 d / CV, and variance about 1 /
  (6n) under no difference. Solving for n gives 2.094 where the test of means
  has 2.

**The assumption.** Runs are independent. Both paths have the same shape of
spread, shifted. Counts are equal. Nothing drifts. Every run does the same
work, or the cost per step removes the difference. None of these holds fully
(section 5), so the table is a floor.

**The arithmetic,** at a power of 80% (z_b = 0.842):
- At 5% one-sided: z_a = 1.645, (1.645 + 0.842)^2 = 6.18, times 2.094 =
  **12.95**.
- At 1% one-sided: z_a = 2.326, (2.326 + 0.842)^2 = 10.04, times 2.094 =
  **21.02**.
- Example: a spread of 5% and a gap of 3% give (5/3)^2 = 2.78, so 2.78 x 12.95
  = 35.97, or 36, and 2.78 x 21.02 = 58.4, or 59.

Runs for each path, at 5% and at 1%:

| spread | gap 1% | gap 3% | gap 5% | gap 10% |
|---|---:|---:|---:|---:|
| 0.5% | 4, 6 | 4, 5 | 4, 5 | 4, 5 |
| 2% | 52, 85 | 6, 10 | 4, 5 | 4, 5 |
| 5% | 324, 526 | 36, 59 | 13, 22 | 4, 6 |
| 15% | 2,914, 4,730 | 324, 526 | 117, 190 | 30, 48 |

The 1% column is added because it is where cig's real gaps are.

- **Cells under about 15 are low.** The normal form is rough there. At a spread
  of 2% and a gap of 3%, the rank form with the exact P(X < Y) = 0.856 gives 9
  and 14, not 6 and 10. The simulator's exact counts replace them.
- **With a margin in the test, read the table at the gap less the margin.** At
  a 3% margin a true 5% gap is a 2% excess, and a true 3% gap is never found.

**The smallest sample.** With a and b runs and no ties, the most one-sided
order has probability 1 / C(a+b, a).
- **At 5%:** 3 and 3 give 1/20 = 0.050, which is not under it. **4 and 4** give
  1/70 = 0.014, and 3 and 4 give 1/35 = 0.029.
- **At 1%:** 4 and 4 cannot. 4 and 5 give 1/126 = 0.0079. **5 and 5** give
  1/252 = 0.0040, and only an overlap of at most one pair passes (2/252 =
  0.0079).
- **Two-sided,** as `ab.rs` tests, double these. 5 and 5 is its first size at
  1%.
- cig-compile's `MIN_SAMPLES` = 5 is the same floor: its normal form gives z =
  (25 - 12.5 - 0.5) / sqrt(25 x 11 / 12) = 2.507, p = 0.006.

**What the table costs.** A trial's regret is the runs on the worse arm times
the gap. At a spread of 2% and the trial's 1% that is 10 x 3% = 0.30 of a run
for a 3% gap and 85 x 1% = 0.85 for a 1% gap. Small gaps are slow to find and
cheap to be wrong about. The dear case is the other end: one VM run of `fib`
costs 7.39 ms where the warmed run takes 0.64, ten runs' worth. No path that
the model says wins by a lot is ever explored.

## 4. A design in cig's terms

**The signal.**
- **What a run reads at its end:** its steps, and the process's CPU time. The
  CPU clock counts from process start, so one read gives it. A wall time is
  kept for the explanation.
- **A sample is the pair (steps, CPU nanoseconds).** Arms are compared on
  nanoseconds a step.
- **CPU time, not wall time,** because waiting for a child or the disk is in
  neither path's gift.
- **How good the step is as a normalizer.** Steps are exact and equal on every
  path, so they cancel work that scales the whole run. They fail in four
  places:
  - the mix of steps moves with the input;
  - a builtin does unbounded work in one step;
  - a fixed start cost over few steps inflates short runs;
  - the wall clock (never the CPU clock) includes waiting.
- **Samples are kept as pairs, not ratios,** so a later verdict can compare
  runs of like size.
- **What is lost without hardware counters.** Instruction counts repeat almost
  exactly, so two runs a side would settle any gap. Time needs the table above.
  Counts are also not what the user waits for (`richards`). The field signal is
  time, and instruction counts stay with `cig bench` and CI.

**The record.**
- **One file a module,** beside the kept profile, named by the module's hash,
  under the profile's key and MAC.
- **It is not inside the profile.** A native entry records the hash of the
  profile it was built from, and timings are per machine.
- **At most 1,024 bytes; 816 as proposed:**
  - a 48-byte header: format, state, looks done, surprise count, the model's
    predicted saving, the trial's spend, the cig build's id, the entry's hash,
    a CPU signature (features and core count);
  - 88 samples of 8 bytes: 8 baseline, 40 for each arm;
  - two 16-byte summaries (median, low and high decile);
  - a 32-byte MAC.
- **Its age is the file's own modification time,** which costs no write.
- **In all:** it goes when its module goes, so the module cache's bound is its
  bound. `cig tin gc` and `cig tiers reset` drop it.

**Who is measured.** Only a run on the VM or on warmed code that has a warm
function (four samples, 65,524 steps), because only that run has the profile
open. 76 of 79 everyday scripts never take a sample and pay nothing. The
tree-walker and a script run once are never measured.

**The states.** Every path is judged against the VM, the arm that always exists
and is always right. Several paths are several two-arm questions.

1. **Cold.** No native entry. A run that writes the profile anyway adds its own
   sample as baseline. So does the run that leaves the warming process. These
   runs happened whatever the chooser does, so the baseline costs no regret.
2. **Checking.** An entry has landed. The first warmed run is dropped. The next
   three record.
   - **Quick accept:** if all three are under 0.90 of the least baseline
     sample, and the model predicted at least 10% too, the state is
     **confirmed**. No VM run is spent.
3. **Trial.** Entered when checking does not confirm.
   - Each measured run draws its arm at random, one half each. It is not by
     turn: cigo's commands run in rotation, and a turn-by-turn order would give
     each command one arm for ever. That is the trap kept-profile.md found with
     a sample period that divides a loop.
   - Looks at 5, 10, 20 and 40 runs a side, each a one-sided Mann-Whitney at 1%
     against the other arm scaled by the margin.
   - **Warmed faster** gives **confirmed**. **VM faster** gives **demoted**:
     the entry is not attached, and a `slow` mark goes beside the marks of
     exits-and-demotion.md, so the same build is not made twice.
   - **Same** (keep the model's pick) when any of these holds: neither side
     wins at 40; an arm's spread is over 5%; or the trial's spend passes 1% of
     the recorded time.
4. **Frozen.** After any verdict a run writes nothing. This is the kept
   profile's rule: a script run again and again stops writing.

**Switching back** needs a new trial and the same test the other way. With a
margin on both sides the dead band is twice the margin wide, so a choice cannot
flip unless the truth moves by more than the margin.

**Exploring** is the trial and nothing else. It is bounded three ways: 40 runs
a side, 1% of recorded time, and entry only when before-and-after did not show
a clear win. A path the model and the baseline both put far ahead is never
explored against.
- **A second kind, building a path the model refused,** is proposed and not
  designed. It would apply only where the model's inequality fails inside its
  own error `E` = 0.39, at most once for each module and generator, and only
  when the build costs under 1% of the time already recorded.

**Stale.** Free events reset the record to the model's guess:
- another cig build id;
- another entry hash (a new generator, or a profile whose content changed);
- another CPU signature;
- a new script text, which is a new module and so a new record.

One paid check exists. A frozen record holds its arm's deciles. A run that has
the record open anyway compares itself, and writes only when it falls outside
them by a factor of 1.25. Three such runs in a row reopen the trial, and a
normal run that finds the count above zero clears it.

**#339 also asks for age "by runs or days".** kept-profile.md and
exits-and-demotion.md both refuse a count of runs and a clock. The modification
time gives days without a write, so that half can be had. A count of runs
cannot.

| case | what happens |
|---|---|
| two runs at once | each reads the file again, adds its one sample and renames; the later rename wins and the other sample is lost. A verdict is a pure function of the samples in the file, so two writers cannot disagree |
| a killed run | it never reaches its end, so it leaves no sample and the old file stands. Random arms keep the loss even |
| a damaged record (wrong MAC, size, format, or a count out of range) | dropped, never trusted; the model's guess stands and the next writer starts again |
| raised rights, a script that is not a plain file, a tin that cannot be written | nothing is recorded and no run fails |

**What it never does.**
- It never changes output, steps, errors or the journal.
- It never measures a run with no warm function, or a script on its first runs.
- It never writes from a frozen record that is not surprised.
- It never switches on medians alone, inside the margin, or with a spread over
  5%.
- It never explores a path that the model and the baseline both put far behind.
- It never compiles in the run.
- It never opens a hardware counter in a user's run.
- It never sends a measurement anywhere.

**The numbers to tune.**

| number | start | from |
|---|---|---|
| runs before a switch | 5 a side | the rank test's floor at 1%; `MIN_SAMPLES` in `benchgate.rs` |
| looks, and the significance of each | 5, 10, 20, 40; 1% | `ALPHA` in `ab.rs`; four looks stay under `benchgate.rs`'s 5% by the union bound |
| the margin | 3% | #339's one-off line and the cost model's regret line; `ab.rs` has 2%, `autogate.rs` 5% |
| the noisy cut | spread over 5% | `NOISY_CV` in `benchgate.rs` |
| the trial's cap | 40 a side, and 1% of recorded time | section 3: at 1%, 40 a side resolves an excess over the margin of the spread divided by 1.38 (3.6% at a spread of 5%, 1.45% at 2%); #339's gate |
| quick accept | three warmed runs under 0.90 of the least baseline, model agreeing | an estimate: twice the noisy cut |
| the never-measure cut-off | no warm function (65,524 steps) | kept-profile.md |
| surprise | outside the deciles by 1.25, three runs in a row | an estimate |
| baseline samples kept | 8 | an estimate |
| the first run after a build | dropped | Georges and others, 4.1; Rǎducanu and others, 3.2 |

## 5. The simulator

**What a drawn run is made of.**
1. **An input, drawn first.** Each script has a recorded set of inputs. For
   each, a whole recorded run is drawn on each path: steps, CPU time and wall
   time together, never the marginals apart. The corpus has to run every input
   on every path.
2. **A machine state shared by neighbors.** Noise is a multiplier that carries
   over from run to run: blocks of residuals drawn in their recorded order from
   the idle and the busy recordings, not independent draws. Both arms feel the
   same state.
3. **A layout offset for each build of each path,** fixed until the next build
   and drawn again at a drift event.
4. **The first run after a build,** drawn from recorded first runs.
5. **Outliers kept,** at their recorded rate.
6. **The chooser's own costs:** the clock read, the record's read, every write.
7. **Overlapping runs** that lose an update, and **killed runs** in proportion
   to their length.
8. **The process that warms, on one CPU,** slowing the runs beside it (1.35 and
   1.77 in kept-profile.md).
9. **A truth the chooser's data did not make.** The true best path comes from
   the generating parameters, fit on half of the recorded runs. The draws come
   from the other half.

**What flatters a chooser.** Independent draws around pooled medians. Paths
drawn from different inputs. Trimmed outliers. Instruction counts' spread used
as time's. A truth taken from the same noisy medians that are then drawn.

**What would show the simulator is wrong.**
- **A trial of a path against itself.** Real and simulated verdict rates agree,
  and both are under the significance. A real rate above it means shared noise
  is under-modeled.
- **The correlation of consecutive residuals,** at lags 1 to 4, real against
  simulated.
- **A planted gap.** One path is slowed by a known factor. Runs to verdict
  agree within the stated spread.
- **The second machine's runs,** held out.

**For the 1,000,000 that compare strategies,** add to #339's list:
- the one rule of section 4;
- Diniz and Rinard's fixed schedule;
- `vw-greedy`;
- a UCB scaled by measured spread, since UCB1 as written is a strawman at these
  gaps.

**A prediction to test.** Where the model is right, runs are short or paths are
close, every strategy that keeps exploring loses to the model alone. Where the
model is wrong, the one rule wins. Under drift, only drift that no event
announces separates the strategies.

## 6. What has to be measured in cig first

| # | measure | the line it decides | what kills the idea |
|---|---|---|---|
| 1 | the spread of CPU time a step over repeated runs of one input, by path, on x86-64 and aarch64, idle and busy | the row of section 3 that applies; the noisy cut | a median spread over 5% on an idle machine: no verdict is ever reached from time |
| 2 | the same over cigo's fourteen commands taken as one script | whether runs with different work pool, or compare only at like size | over 15% (324 runs a side for a 3% gap): scripts with varied input are never judged; report their share |
| 3 | the 43 cases timed on a quiet machine, by path | whether section 1's ceiling holds in time; whether `regex-ish` and `words` lose warmed | it kills the conclusion, not the learner: a time regret over 3% in more than a few cases means a learner is worth more, and the model needs terms in time |
| 4 | what the clock read, the record's read and its write cost, on ext4, btrfs and tmpfs | the never-measure cut-off; whether every trial run may write | a write over 1% of the median measured run: no sample for each run; fall back to an appended 8-byte row, or to checking alone |
| 5 | the CPU clock's grain at 1 to 10 ms on the kernels shipped to | which clock | a grain over 1% of the shortest measured run: wall time only, and waiting pollutes it |
| 6 | 1,000 trials of a path against itself, idle and busy | the significance, the margin, the looks | more than 1 false switch in 1,000 runs at a 3% margin; a margin over 10% means only gross errors are caught |
| 7 | the first warmed run against the fifth | how many runs are dropped | none |
| 8 | the baseline taken before the build against VM runs days later (after a reboot, on battery and on mains) | whether quick accept may rest on before-and-after | a shift over 10% in over 5% of pairs: no quick accept, and a confirmed pick rests on the model alone |
| 9 | how often the model's pick loses by over 3% in time, over #339's corpus and the generated programs | whether the switch ships on | none found: ship the measuring and the explaining, leave the switch off |
| 10 | on how many target systems `perf_event_open` is refused | whether instruction counts can ever be a field signal | none; it settles #339's "instruction counts are the steady signal" for user machines |

## 7. Sources

| title | authors | venue, year | link |
|---|---|---|---|
| Dynamic Feedback: An Effective Technique for Adaptive Computing | P. Diniz, M. Rinard | PLDI 1997 | https://people.csail.mit.edu/rinard/paper/pldi97.pdf |
| Online Performance Auditing: Using Hot Optimizations Without Getting Burned | J. Lau, M. Arnold, M. Hind, B. Calder | PLDI 2006 | https://cseweb.ucsd.edu/~calder/papers/PLDI-06-OnlineAuditing.pdf |
| Micro Adaptivity in Vectorwise | B. Rǎducanu, P. Boncz, M. Żukowski | SIGMOD 2013 | https://ir.cwi.nl/pub/21351/21351B.pdf |
| Cuttlefish: A Lightweight Primitive for Adaptive Query Processing | T. Kaftan, M. Balazinska, A. Cheung, J. Gehrke | arXiv:1802.09180, 2018 | https://arxiv.org/abs/1802.09180 |
| Finite-time Analysis of the Multiarmed Bandit Problem | P. Auer, N. Cesa-Bianchi, P. Fischer | Machine Learning 47, 235 to 256, 2002 | https://homes.di.unimi.it/~cesabian/Pubblicazioni/ml-02.pdf |
| On Upper-Confidence Bound Policies for Non-Stationary Bandit Problems | A. Garivier, E. Moulines | ALT 2011, 174 to 188, under the title "On upper-confidence bound policies for switching bandit problems"; arXiv:0805.3415 | https://arxiv.org/abs/0805.3415 |
| Optimal Best Arm Identification with Fixed Confidence | A. Garivier, E. Kaufmann | COLT 2016, PMLR 49, 1 to 30; arXiv:1602.04589 | https://arxiv.org/abs/1602.04589 |
| A Tutorial on Thompson Sampling | D. Russo, B. Van Roy, A. Kazerouni, I. Osband, Z. Wen | Foundations and Trends in Machine Learning 11(1), 2018 | https://arxiv.org/abs/1707.02038 |
| OpenTuner: An Extensible Framework for Program Autotuning | J. Ansel, S. Kamil, K. Veeramachaneni, J. Ragan-Kelley, J. Bosboom, U.-M. O'Reilly, S. Amarasinghe | PACT 2014 | https://commit.csail.mit.edu/papers/2014/ansel-pact14-opentuner.pdf |
| Rigorous Benchmarking in Reasonable Time (the corrected version) | T. Kalibera, R. Jones | ISMM 2013 | https://kar.kent.ac.uk/33611/45/p63-kaliber.pdf |
| Statistically Rigorous Java Performance Evaluation | A. Georges, D. Buytaert, L. Eeckhout | OOPSLA 2007 | https://dri.es/files/oopsla07-georges.pdf |
| Virtual Machine Warmup Blows Hot and Cold | E. Barrett, C. F. Bolz-Tereick, R. Killick, S. Mount, L. Tratt | OOPSLA 2017 | https://arxiv.org/abs/1602.00602 |

Known by record only; no claim above rests on their text:

| title | authors | venue, year | link |
|---|---|---|---|
| A Practical Method for Quickly Evaluating Program Optimizations | G. Fursin, A. Cohen, M. O'Boyle, O. Temam | HiPEAC 2005 (LNCS 3793, 29 to 46) | https://hal.archives-ouvertes.fr/inria-00001054 |
| Milepost GCC: Machine Learning Enabled Self-tuning Compiler | G. Fursin and 16 others | Int. J. Parallel Programming 39(3), 296 to 327, 2011 | https://core.ac.uk/download/28965659.pdf |
| Producing Wrong Data Without Doing Anything Obviously Wrong! | T. Mytkowicz, A. Diwan, M. Hauswirth, P. Sweeney | ASPLOS 2009, 265 to 276 | https://sape.inf.usi.ch/publications/asplos09 |
| Action Elimination and Stopping Conditions for the Multi-Armed Bandit and Reinforcement Learning Problems | E. Even-Dar, S. Mannor, Y. Mansour | JMLR 7, 1079 to 1105, 2006 | https://jmlr.org/papers/v7/evendar06a.html |

## 8. What is not settled

- **Time or instructions.** The model decides in instructions, the gate judges
  in time, and the field can only measure time. Whether a timed verdict may
  overrule the model where the two disagree is a decision, to be made after
  measurement 3.
- **A verdict for a script or for a function.** A whole-run time gives a
  verdict for the module's entry. A function's needs either a clock at every
  body entry (Lau and others pay 0.4% to 5% for that) or trials that mask one
  body at a time.
- **Compiled programs.** They record nothing (decision 0004, kept by
  kept-profile.md), so a compiled program cannot learn where it runs. #339 says
  every compiled program takes the fastest path. Either that decision changes
  or compiled programs learn only at build time.
- **Age.** Days can come from the file's time. Runs cannot, without the count
  both earlier pages refuse. Whether silent drift is worth a paid check is for
  the simulator's drift scenario.
- **Building to explore.** The model can err toward leaving loops that pay, and
  only a build can find that. Its bound is proposed and nothing is counted.
- **Peeking.** Four looks at 1% each are bounded by 4%, by the union bound. A
  proper sequential rank test would spend less. Not studied.
- **The margin and the gate.** A 3% margin never finds a gap under 3%, and
  #339's "wrong choices kept" line is 5%. Between the two the chooser is blind
  by design. The decision record should say so.
- **Feeding the default back.** The record's samples are what `cig bench` would
  need, but one entry's layout offset is in them. How many builds average it
  out is Kalibera and Jones's question, not answered for cig.

## 9. What was measured, and what it changed

On 2026-12-23, on an Intel Core Ultra 7 255H (six performance cores, eight
efficiency cores and two low-power ones), Linux 7.0, ext4. cig is `main` at
`bc51284` built as a release is, with a probe that writes the CPU time, the
steps and the core at both ends of a script; cig-compile at `37fe40c`. The rows,
the script that made them and the probe are in
[data/learning](data/learning/). "Spread" is the standard deviation over the
mean of one path's runs of one case, the median over the cases.

| # | what was asked | what came of it |
|---|---|---|
| 1 | the spread between runs | 5.1% of the process's CPU time as a user runs it, 4.6% on one performance core, 3.6% on one efficiency core, **25% with a program spinning on every core** |
| 2 | cigo's commands as one script | never comparable as they are: from 47 to 15,701 ns a step. Each command has as many steps every time, so like can be held to like |
| 3 | the cases timed | below |
| 4 | what the chooser itself costs | the CPU clock 0.14 us, a record's read 1.0 us, its write 21.4 us on ext4 and 4.6 us on a tmpfs; btrfs not measured |
| 5 | the CPU clock's grain | no step over 0.1 us: the clock is fine enough |
| 6 | a path against itself | found slower in 0.27% of 24,000 trials of a hundred runs, idle and busy, by the rule as built |
| 7 | the first run of a build against the fifth | 2% to 29% dearer (`sieve`, `loop`); the second is as the fifth. One run is dropped |
| 8 | the bytecode's runs before a build against those days later | owed, with a reboot and a battery. What is known: the same program takes 1.1 to 1.4 times as long on an efficiency core and 2 to 3 times on a low-power one |
| 9 | how often the model's pick loses by over 3% | one of the 12 benchmark programs that compile themselves; none of the 21 loops of the plan's own kit that do; ten of cigo's thirteen commands, warmed by hand |
| 10 | whether a user may count instructions | refused here; other systems were not asked |

**In time against by count.** Native code over bytecode, one performance core,
medians of 24 runs (cigo 16) and the least of 3 counts:

| case | instructions | time |
|---|---:|---:|
| `fib`, `mandel`, `loop`, `fannkuch`, `sieve` | 0.08, 0.10, 0.21, 0.32, 0.39 | 0.24, 0.15, 0.37, 0.34, 0.57 |
| `deltablue`, `nbody` (by hand, no profile) | 0.39, 0.63 | 0.83, 0.72 |
| `words`, `lists`, `strings`, `regex-ish`, `csv` | 0.96, 0.93, 0.90, 0.94, 0.99 | 0.95, 0.95, 0.96, 0.98, 1.00 |
| `spectral`, `trees` | 1.01, 1.01 | 1.00, 1.00 |
| **`richards`** | **1.11** | **1.11** |
| cigo's eight short commands | 1.00 to 1.01 | 1.02 to 1.10 |
| cigo `agent hook`, a heredoc and 200 commands | 1.11, 1.12 | 1.05, 1.08 |

**What it changed in sections 1 and 4.**

- **The ceiling is higher than the counts of section 1 said, and the one rule
  is worth it.** `richards` was 1.0159 of its bytecode by count when they were
  made. Since then the VM's records and closures got cheaper and the plan's
  figures did not, and it is 1.11. Its own runs still had it compiled.
- **Whoever is timed is every run with native code,** not only one with a warm
  function: cigo's short commands take no sample and lose the most.
- **The core belongs in the sample.** Among runs on one kind of core the busy
  machine's spread is 7% to 9% and not 25%. The kernel says how strong each
  core is in one small file (`cpu_capacity`).
- **Like is held to like,** by the steps and the core, where section 4 compared
  the pace of all runs.
- **The margin is 1% and not 3%,** with looks at 5, 8, 12, 18, 27 and 40 and a
  chance of 0.5% at each. By R11's numbers half of the trials would leave cigo
  as it was.
- **To keep the native code needs less than to take it away:** a chance under
  5%, and no margin.
- **The spend is not counted.** A trial ends after 83 runs whatever it finds.
  Over a hundred runs it costs 0.49% in the mean of the forty cases, and 1.58%
  where there is a loser to be found.
- **The record's last field is a hash and no MAC.** It decides nothing a script
  can show.
- **No surprise count.** A verdict holds thirty days, and a build that changes
  ends it at once.

**A second design was built and measured: the trial inside one run.** The VM
stops each 16,381 steps to take a sample, so a run can close a loop's resume
points at one sample and open them at the next, and time each window by the
thread's CPU clock: both paths on the same core within a millisecond, no run a
user waits for, and no record of many runs. Over 25 runs of each program with
the path drawn for each window, every output was right, and where the native code
wins big one run is enough: `loop` 12.3 us against 71.5 a window, `nbody` 91.5
against 292. Two things stand against it.

- **Machine code that was stopped has to have a way back in.** `sieve`'s inner
  loop has none of its own, so after a stop inside it the bytecode has the rest
  of that loop, however long. Giving every loop of a body one is a condition in
  the generator. It costs `mandel` 36% more instructions, whose float registers
  then live on the stack, two compiled programs 4% to 5%, and the rest nothing.
- **Where the answer is open, the windows are few and unlike.** `csv`,
  `strings`, `lists` and `regex-ish` have 4 to 8 a run, and the middle half of
  them lie 70% of their median apart or more, because each does another part of
  the script. Whole runs of the same scripts differ by 5%.
