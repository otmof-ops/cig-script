# One cost model from start to native

cig decides in three places whether faster code is worth its cost: which
engine runs a script, which loops of a compiled program get machine code, and,
in the third phase of
[#339](https://github.com/otmof-ops/cig-script/issues/339), whether a script's
hot functions are compiled without anyone asking. This is research R9 of that
issue. Its study proposes one model for all three, and counts of 43 programs
check the study before anything is built on it. Where the two differ, the
count stands. [kept-profile.md](kept-profile.md) left this page its open
point, what native code saves function by function, and
[exits-and-demotion.md](exits-and-demotion.md) has what a failed guess costs.

## Status

- **Read.** cig-script at `65b7e42` and cig-compile's `crates/cig-codegen`
  with the figures fit on 2026-12-20. Both trees have moved since, so code is
  cited by file and name. V8 `15.8.62.31`, WebKit `wpewebkit-2.54.3`, LuaJIT
  `v2.1`. OpenJDK `jdk-27-ga` and Graal `vm-25.2.4` are GPL and are read for
  their ideas alone. One paper: Arnold and others, "Adaptive Optimization in
  the Jalapeño JVM", OOPSLA 2000.
- **Measured.** cig 1.26.0 built as a release is (static musl), the VM of
  2026-12-22, and the programs cigcompile 0.5.1 builds for it, on one x86-64
  machine. A figure is machine instructions in user mode on one performance
  core, the least of 5 runs, and callgrind gives the split by function. The
  machine had other work on it, so no time and no cycle count is reported.
  The rows for the terms of entering and leaving are in cig-compile's
  `docs/research/data/plan-costs/`. The other rows are not published yet.
- **Decided.** The model's margin of error, the terms the table gains and
  the ones it leaves out, and where the test of volume applies.
- **Not built.** Neither repository holds the table, a formula or the check.
  Two builds made for the counting (a compiler that writes what the plan
  weighs, a runtime that counts each `steps` instruction) are kept nowhere.

## The answer

1. **Each decision is the same inequality:** what a run saves, times the runs
   to come, against what is paid once, with the model's measured error as
   its margin. Today the plan has rates and no volume, the warm rule of
   kept-profile.md has volume and one rate for everything, and the engine
   rule has neither.
2. **The plan is seldom wrong, and cheaply.** It is the best of five builds
   in 24 of 43 cases. Of the other 19, one is over 3%, and that one is no
   choice of the plan's. Against its own bytecode no program is over 1.7%
   and cigo is under 1.0%. So the test of volume, function by function, is
   for warming alone.
3. **The losses come from four terms no table holds:** 15 instructions a
   frame in a program that keeps any body, 1.6 instructions a run for each
   byte of machine code carried, 247 instructions for a call from the VM
   into the typed entry of a one-line function, and 739 instructions a turn
   at a site that misses every time.
4. **The formula's error is 0.77 as the study writes it and 0.39 with one
   fix:** the plan's charge for entering a loop comes out of the total it is
   compared with. 0.39 is under the study's line of 0.5, so the model may
   decide a warm.
5. **Measured figures do not go in one at a time.** With the measured values
   of three terms alone, the plan builds `spectral` at 1.274 and `trees` at
   1.195 of their bytecode. The figures offset one another, so the check
   that fails a build is the regret of whole programs.

## The question

#339 states its gate in two sentences: "a script run once is no slower than
the VM's cold run plus 3%", and the choosing "costs no more than 1% of the
runs' time for its measuring and exploring". So: what does each of the three
places weigh today, which of the plan's choices are wrong and by how much,
and how far is a predicted saving from a counted one?

## What cig does at `65b7e42`

A compiled program is bytecode alone at stage `b`. At stage `c` it also
carries machine code where **the plan** (`crates/cig-codegen/src/plan.rs` in
cig-compile) keeps it. A **body** is a function's machine code on the VM's
own frame, entered at resume points. A **stretch** is a run of instructions
with no native form that the interpreter's code runs from inside a body. A
**typed entry** is a whole function compiled for proven argument types.

- **The engine.** `choose` (`src/cli/run.rs`) is a pure function of six
  inputs and reads no cost. `attach_native` uses any native entry that
  exists. A run knows its exact step count at its end, and nothing reads it.
- **The plan.** `COSTS` holds its figures in units: 15 units are one plain
  instruction in the interpreter, 41.1 machine instructions (the kit's
  README). A loop's instructions are a ring, and the search finds the
  cheapest answer for each. A ring with machine code is charged
  `(enter + out) / turns` every turn, and a plan that only ties is left to
  the VM. `settle` takes the answers from `cheapest_guarded` and drops the
  cost beside them: the plan knows by how much a loop wins and keeps the
  sign. **It reads no volume:** `turns` = 20 stands for every loop.
- **Warming.** Nothing decides it yet. kept-profile.md proposes a settled
  profile, a function at 16 samples, and a process that weighs saving
  against cost with one share for all native code.
- **The runtime's own bound.** A resume point closes when more than one
  guess fails in 16 of the body's steps, over 64 failures (`STEPS_A_MISS`,
  `MISS_WINDOW` in `src/vm/native.rs`): two constants no table holds.

## What the others do

| source, and the file read | what it does | for cig |
|---|---|---|
| Jalapeño (the paper, section 4.3) | recompiles a method when the compile cost plus the predicted time at the new level is under the predicted time at the current one; it takes the program to run as long again as it has run; speedup by level and compile time by size are constants measured offline | **take** the inequality; **adapt** the horizon to runs proven by the order of things (kept-profile.md's four), and the offline measurement to the kit |
| HotSpot, ideas only (`share/compiler/compilationPolicy.hpp`, 189 to 201; `compiler_globals.hpp`, 232 and 238) | multiplies every threshold by a scale that grows with the compile queue's length for each compiler thread, with constants 5 and 3, so the flow of requests follows machine speed and load | **adapt:** cig has no queue; its load signal is whether a CPU is free when a process would start (decision 0002: a second run at 1.13 and 1.10 of the tree-walker's time with a CPU free, 1.35 and 1.77 on one) |
| Truffle, ideas only (`truffle/docs/TraversingCompilationQueue.md`, 65 to 69, 75 to 113) | picks the queued task with the largest product of its count and that count's recent growth; thresholds rise under load and can fall to a tenth when compilers idle | **adapt** the order: the process that warms compiles in order of saving less load and stops when the inequality stops holding; **reject** the scaling down: cig's compiler exists only when asked for |
| JavaScriptCore (`Source/JavaScriptCore/bytecode/CodeBlock.cpp`, 2628 to 2723) | scales the threshold by a square-root curve of bytecode size; its comment says the curve is fit to six points, two seen in one benchmark and four guessed; the result doubles for each earlier retry | **reject** the method: cig has measured compile time (decision 0004), so size enters the cost directly; **keep** the habit of the derivation written beside the constant, as above `COSTS` |
| V8 (`src/execution/tiering-manager.cc`, 452 to 471) | an efficiency mode delays the top tier or switches it off, battery saver switches it off, and a function over a size cap is never optimized | **adapt:** the mode is cig's policy setting, which can forbid warming whatever the model says; the cap becomes a cost in the table |
| Truffle's inliner, ideas only (`compiler/src/jdk.graal.compiler/src/jdk/graal/compiler/truffle/TruffleCompilerOptions.java`, 217 to 220) | stops inlining at a budget of 12,000 in size: size is known before the work and time is not | **adapt:** bytecode instructions stand for compile time and bytes of machine code for load; the spread of each goes into the error |
| LuaJIT (`src/lj_jit.h`, 116 to 117, 310 to 311) | hot counts are fixed parameters, and an aborted trace is charged a penalty, bounded below and above, until its site is given up | **take:** giving up stays cig's answer to not knowing what a guess will cost |

None of these calibrates at install or at start.

## What was measured

### The plan against the best build

The 43 cases are the 25 programs of `bench/compute`, the kit's four small
loops and the fourteen cases of cigo, cig-orchestrator's script. Each is
built five ways: bytecode alone, the plan, every instruction that has a
native form, the typed entries with no body, and the plan's bodies with no
typed entry. Every counted run prints what its bytecode prints. Regret is
the plan's count over the best build's, less one.

| case | the plan | best build | its count | plan over best | plan over its bytecode |
|---|---:|---|---:|---:|---:|
| `countto` (kit) | 105,939,156 | every form | 87,959,580 | 20.4% | 0.289 |
| `trees` | 1,400,023,800 | bytecode | 1,376,737,599 | 1.69% | 1.0169 |
| `richards` | 54,305,601 | bytecode | 53,457,115 | 1.59% | 1.0159 |
| `float` (kit) | 198,943,383 | every form | 195,970,940 | 1.52% | 0.529 |
| `spectral` | 512,846,518 | bytecode | 506,588,436 | 1.24% | 1.0124 |
| cigo `agent hook`, a heredoc | 1,085,533,213 | bytecode | 1,075,147,755 | 0.97% | 1.0097 |
| eight short cigo commands | | bytecode | | 0.83% to 0.88% | |
| cigo `audit task-01` | 147,226,252 | bytecode | 146,367,731 | 0.59% | 1.0059 |
| cigo hook, 200 commands | 3,467,546,555 | bytecode | 3,448,752,255 | 0.54% | 1.0054 |
| cigo `run`, and `audit` of 52 tasks | | bytecode | | 0.54%, 0.52% | |
| cigo's corpus-score driver | 1,221,375,722 | bytecode | 1,220,778,942 | 0.05% | 1.0005 |

The other 24 are within 0.03% of the best build. Stage `c` is under its
bytecode in 15 cases (0.08 to 0.97), level in 11 and over it in 17: three
compute programs and all fourteen of cigo's. No small loop left to the VM
turns out to pay, so a tie still means "leave".

- **`trees` and `spectral` lose to their frames.** A program that keeps any
  body runs every call and return on a dearer copy of the loop that switches
  frames: +20.05 M of `trees`' +23.63 M and +6.01 M of `spectral`'s +6.93 M
  by callgrind, 14.9 and 15.0 instructions a frame over 1,348,957 and
  400,041 frames. Neither program has a typed entry.
- **`richards` loses to its rates.** Its one body (51,968 bytes) runs
  23.25 M of its own code and 27.9 M of the runtime's helpers, against
  41.76 M less in the fast loop: the figures for `quick`, `quick_call` and
  fields are too kind there.
- **`countto` and `float` are no choice of the plan's.** The ring's answers
  are those of the build with every form, which runs 6.0 and 1.0
  instructions a turn fewer because its body reaches the loop from its own
  code. This was not followed to the instruction.

### The ways in and out

| term | measured, instructions | in units | in `COSTS` |
|---|---:|---:|---:|
| `view` (machine code asks where a list's elements lie) | 31.0 | 11 | 100 |
| `begin` + `out` | 477.6 | 174 | 120 |
| `out` + `enter` (two programs) | 510.2, 512.2 | 186, 187 | 300 |
| a `callf` carried in a stretch | 254.2 | 93 | 120 |
| a stretch in a function's own code | 249.1 | 91 | 120 |

A unit is 41.1 / 15 machine instructions. `out` cannot be read alone: a body
is left once for every entry, so every count is a sum, and the plan uses only
the sums. A trial compiler that reads the measured values builds 36 programs
(the 25, ten of the kit, cigo's script). With all of them at `turns` = 20,
five build differently: `spectral` at 1.274 of its bytecode, `maps` 1.037,
`words` 1.017 (0.968 today). With `view` = 11 alone, `trees` gets a second
body and runs at 1.195. `enter` + `out` at 187 needs `turns` at 7 to 15 to
hold `spectral` and `maps`. The rows and the programs are in the kit
(`results/trial-measured-terms-2026-12-22.tsv`, `micro/`).

### A call from the VM into a typed entry

Calling the typed entry of a one-line function costs 247.1 instructions a
call more than interpreting it, and the cost is the VM's side: 494
instructions of the VM's around 29 of native code, to save the 276 that a
frame and two interpreted instructions cost.

| callee | bytecode instructions | entry alone | body alone | entry and body |
|---|---:|---:|---:|---:|
| one line | 2 | +247.1 | no body | +247.1 |
| 5 operations | 10 | -66.8 | no body | -66.8 |
| 10 operations | 16 | -283.8 | +70.3 | -240.7 |
| 20 operations | 27 | -686.8 | -219.5 | -643.5 |
| 40 operations | 49 | -1,489.7 | -786.3 | -1,446.1 |
| a loop of 10 turns | 16 | -1,781.9 | -1,338.7 | -1,738.6 |
| calls itself 3 deep | 12 | -1,751.9 | no body | -1,751.9 |

Instructions a call over the bytecode. Over the five straight callees the
entry is `309.5 - 36.80 x instructions` from its bytecode: even at 8.4
instructions, and in the plan's units 113 less 13.4 for each. A function
with an entry and a body runs 43.2 instructions a call slower than with the
entry alone. A prototype that calls the entry where the fast loop stops
takes 80.9 off the 247 and, as written, costs every interpreted call 8.1
(`trees` +0.78% at stage `b`). A form out of line is not built.

### Volume against the bodies kept

An instrumented runtime counts how often each `steps` instruction runs. In
all 43 cases its rows add up to the run's step count. A body's saving is the
study's formula with exact turns, and its load a line through two of
decision 0007's counts, `18,338 + 4.145 x bytes`.

- **Compute programs and small loops:** 19 bodies in 17 programs, all
  entered. Four do not pay their load by the formula: the top level's in
  `trees`, `spectral` and `nbody`, and `nbody`'s `energy` (59,864 bytes, 2
  calls: it saves 19,218 against a load of 266,474).
- **cigo:** 29 bodies, 280,832 bytes. 14 are never entered in thirteen
  cases, and none pays its load in eleven of them.

| cigo, by dropping bodies (least of 5) | `--version` | hook, a heredoc | hook, 200 commands | 12 cases together |
|---|---:|---:|---:|---:|
| the plan over the bytecode | +645,713 | +10,388,127 | +18,798,231 | +37,690,378 (0.66%) |
| the 28 bodies that never pay | +474,825 | +529,947 | +544,892 | +6,522,806 |
| `hook_line_canonical`'s body | +87,714 | +9,651,795 | +18,022,731 | +28,522,417 |

- **The 28 cost 0.47 M to 0.69 M instructions a run,** 0.6% of every short
  command. In `--version` one of them is entered, so 409,665 instructions
  are 251,184 bytes carried and never run: 1.6 instructions a byte.
- **The one body the formula says pays is cigo's largest loss.**
  `hook_line_canonical` makes 24,400 native turns on the 200-command hook:
  +17.1 M predicted, -18.0 M counted, 739 instructions lost a turn. Volume
  alone does not catch a site that misses.

### The formula against the counts

Predicted is the saving summed over a program's kept bodies with exact turns
and calls. Measured is stage `b` less stage `c`. 15 of the 43 cases save more
than 3% of their run.

| program | measured saving | of the run | predicted as written | error | predicted, the charge out | error |
|---|---:|---:|---:|---:|---:|---:|
| `mandel` | 518,231,919 | 0.893 | 494,457,852 | 0.046 | 521,117,844 | 0.006 |
| `lists` | 11,613,297 | 0.054 | 10,850,400 | 0.066 | 13,280,231 | 0.144 |
| `sieve` | 241,844,042 | 0.640 | 202,292,030 | 0.164 | 251,890,909 | 0.042 |
| `fannkuch` | 388,629,434 | 0.703 | 302,967,264 | 0.220 | 336,453,010 | 0.134 |
| `deltablue` | 5,889,965 | 0.632 | 4,443,622 | 0.246 | 4,714,615 | 0.200 |
| `nbody` | 503,829,771 | 0.441 | 352,275,043 | 0.301 | 368,002,857 | 0.270 |
| `float` | 176,968,967 | 0.471 | 115,080,000 | 0.350 | 238,349,335 | 0.347 |
| `loop` | 67,503,299 | 0.767 | 43,840,000 | 0.351 | 60,246,384 | 0.108 |
| `words` | 4,708,928 | 0.033 | 3,056,886 | 0.351 | 4,677,342 | 0.007 |
| `countto` | 260,970,548 | 0.711 | 147,960,000 | 0.433 | 271,232,071 | 0.039 |
| `addany` | 221,972,107 | 0.605 | 115,080,000 | 0.482 | 238,349,335 | 0.074 |
| `strings` | 7,712,672 | 0.107 | 2,959,200 | 0.616 | 5,390,154 | 0.301 |
| `sumidx` | 401,966,511 | 0.653 | 123,300,000 | 0.693 | 246,565,024 | 0.387 |
| `regex-ish` | 7,567,733 | 0.050 | 1,315,200 | 0.826 | 4,565,858 | 0.397 |
| `fib` | 144,326,026 | 0.918 | 0 | 1.000 | 0 | 1.000 |

- **`E` is 0.77 as written** (the 90th percentile of the 15; median 0.35)
  **and 0.39 with the charge out** (median 0.14). The total the formula reads
  includes `(enter + out) / turns`, 15 units every turn of loops that are
  entered once. As written every prediction is under its count. With the
  charge out, 6 are over and 8 under.
- **`fib` has no term:** its gain is a typed entry.
- **Two sign errors hide under the 3% rule.** `richards`: +21.0 M predicted,
  -0.85 M counted. cigo's 200-command hook: +16.6 M predicted, -18.8 M
  counted. Neither saves 3%, so a check over measured savings misses both.

### What a question costs

Added on 2026-12-23, when a run came to ask the compiler by itself
([decision 0009](../decisions/0009-a-script-is-warmed-by-its-own-runs.md)). A question is `cig cherry
__warm`, started by a run whose profile has settled, and everything it
starts: the script read, checked and lowered, its kept module and profile
read, `cig-cherry` asked for entries and for bodies, and the answer checked,
signed and kept. Counted on cig and `cig-cherry` built as released, user and
kernel instructions in millions, on a home that has asked this compiler
before ([the rows and the kit](data/question/)). Each script has the same hot
loop, and after it functions of nine lines or comments.

| the script | bytes | a question | of it, by the two constants | came to |
|---|---:|---:|---:|---|
| functions | 91 | 12.2 | 15.4 | an entry |
| functions | 2,133 | 23.6 | 23.3 | an entry |
| functions | 4,057 | 33.4 | 30.8 | an entry |
| functions | 8,053 | 50.4 | 46.4 | an entry |
| functions | 16,069 | 85.7 | 77.7 | an entry |
| functions | 32,075 | 150.6 | 140.1 | an entry |
| functions | 64,087 | 265.7 | 264.9 | nothing pays |
| functions | 128,111 | 514.9 | 514.6 | nothing pays |
| functions | 256,097 | 999.0 | 1013.8 | nothing pays |
| comments | 64,011 | 15.7 |  | an entry |
| comments | 256,043 | 24.2 |  | an entry |

- **15 million, and 3,900 for each byte of code.** The line is within a
  tenth of every row but the smallest, where it is 3 million over. A byte of
  comment costs about 50: it is read and hashed and never lowered.
- **The first question on a machine costs 115 million more:** the compiler's
  19 MB are hashed. So does the first after each update of it.
- **The run that asks** executes 0.1 to 0.2 million instructions more than
  the same run with `warm` off, most of them the kernel's, for the process.
  A later run of a script that is judged executes 0.04 to 0.07 million more.

What a question can win is bounded by what machine code saves of a step. Over
the programs of `bench/compute` where it saves more than 1% (each warmed from
the profile of its own runs, against its bytecode on the same cig):

| program | samples a run | saved of a step | saved of a run, millions |
|---|---:|---:|---:|
| `fib` | 29.6 | 297 | 144.4 |
| `nbody` | 206.3 | 214 | 723.4 |
| `mandel` | 244.9 | 132 | 530.2 |
| `lists` | 7.3 | 109 | 13.1 |
| `deltablue` | 3.6 | 101 | 5.9 |
| `loop` | 48.8 | 87 | 69.5 |
| `sieve` | 186.3 | 82 | 249.5 |
| `fannkuch` | 302.4 | 80 | 396.8 |
| `regex-ish` | 9.8 | 66 | 10.6 |
| `strings` | 7.3 | 66 | 8.0 |
| `csv` | 4.9 | 34 | 2.7 |
| `words` | 12.3 | 34 | 6.8 |
| `richards` | 11.0 | 20 | 3.5 |

- **300 instructions a step is the most** (`fib`, whose steps are calls). So
  sixteen runs of one sample, 16,381 steps, save 79 million at the most, and
  a question about a script of `b` bytes can pay only where a function takes
  `(15,000,000 + 3,900 b) / 79,000,000` samples a run. `cig` asks where the
  power of two at or above that is reached (`ask_bucket` in
  `src/burn/profiles.rs`): the four samples that make a function warm for any
  script of up to 75 kB, 64 for one of a megabyte.
- **The floor only spares questions that cannot pay.** Whether one does is
  the compiler's answer, from the profile's own volumes.

## Where the study and the counts differ (the count stands)

| the study expects | counted |
|---|---|
| 2 of 13 programs with native code are over their bytecode, 1.021 and 1.005 (the kit's rows of 2026-12-20); cigo is uncounted | three compute programs (1.0169, 1.0159, 1.0124) and all fourteen of cigo's cases |
| a body kept for code that runs too little is the first cause of wrong choices | confirmed in kind, small in size: 0.6% of cigo's short commands |
| what a body costs a run is its first frame | the bytes carried are the larger part, and the first body kept costs every frame 15 instructions |
| the test of volume applies to every build | to warming only: no build is over 1.7% of its bytecode |
| `E` starts at 0.5, from four cases | 0.77 as written and 0.39 with the charge out, from 15 |
| comparing each measured term with its figure is the check that fails a build | three of four terms pass that and build worse programs: regret has to fail the build |
| the model has no term for a typed entry | two terms, both measured |

## The design

**Do it when `N * (s - m) > (1 + E) * C` and `s > (1 + E) * m`.** `s` is what
a run saves, `m` what every later run carries, `C` what is paid once, all in
machine instructions of the release build. `N` is the runs proven by the
order of things, taken to come once more, as Jalapeño takes them. `E` is the
measured error, so a decision inside the error is not taken. Each `s` is a
rate from the table times a volume from the run.

| term | figure | verdict |
|---|---|---|
| a frame, in a program that keeps any body | +15.0 instructions | new; charged to the first body kept |
| machine code carried, a run, entered or not | 1.6 instructions a byte, and about 0.12 M for having a section | new |
| a call from the VM into a typed entry | 113 units less 13.4 for each instruction of the callee | new |
| a site that misses, a turn | 739 instructions in `hook_line_canonical` | new; exits-and-demotion.md has the kinds |
| `enter` + `out`, `begin` + `out`, `view` | 187, 174, 11 units | wait for a refit of `turns` and the index forms, checked by regret |
| `out` alone; a body's load on its own | | no terms: no count separates the first, and carrying is larger than the second |

- **The engine (proposed, nothing counted).** At the end of the second run
  on the tree-walker, lower when what checking, loading and the run's steps
  save on the VM, less the VM's first use of a module, is over 3% of the
  run. A script with no gain is then never lowered.
- **A function, when warming.** A loop's turns a run come from its samples,
  at the lower edge of their bucket. `S_f` is those turns times the ring's
  saving a turn, without the charge, less the leaves. A function keeps a body
  only when `S_f > (1 + E) * L_f`, with `L_f` what the body costs every run.
  With no profile the plan stands as it is.
- **A warm.** `s` is the sum of `S_f`, `m` the section and its bodies each
  run, `C` a process, the compiles and the entry's write, and `N` is 4.
- **The check.** The 43 cases are built three ways, and regret over 3% fails
  a release (cig-compile#117's line). Each measured term is also recomputed
  from a results file named for the pinned commit. `E` is published, and a
  sign error fails on any program whose measured or predicted saving passes
  3%.

## What pays before the model is built

| change | where | worth |
|---|---|---|
| the frames loop of a program with bodies costs what the plain one does | cig-script, built since: one word for every instruction that stops the loop | `trees` and `spectral` were 1.7% and 1.2% over their bytecode, and are 1.0% and 0.7% |
| no typed entry for a straight function of 8 bytecode instructions or fewer that nothing compiled calls | cig-compile | 247 instructions a call; `micro/callf.cig` 1.368 to 1.000 of its bytecode; none of the 43 cases |
| no body for a function whose calls all have a typed entry | cig-compile | 43 instructions a call and the body's bytes |
| `settle` hands back the totals without the charge | cig-compile | `E` 0.77 to 0.39 |
| cigo's bodies that never run are dropped by volume | cig-compile, in the third phase | 0.6% of its short commands |

## What is left to count, and what is not settled

- **Instructions against time.** No quiet timed run exists since the fit. In
  the kit's rows of 2026-12-20 `richards` is 1.021 of its bytecode by
  instructions and 0.74 by the least cycles of the same seven runs
  (`results/compute-2026-12-20-after.tsv`). Until then the model decides in
  instructions and can err toward leaving loops that pay.
- **Sampled volumes.** 0.39 is on exact turns. A bucket's lower edge adds an
  error that is not measured, and so does a sample credited to a function
  where its loops differ.
- **The engine's terms at this VM,** how often a script seen twice comes
  back, and the same terms on a second x86-64 machine and on aarch64.
- **`turns`, and a loop held in a stretch.** No profile holds a loop's turns
  an entry. The ring weighs a held loop as if the VM ran it, which is a rule
  and no figure, and it is the rest of `trees`' loss.
- **Giving up from the table.** The study derives the give-up rule's
  constants from the table for each body. The decision on giving up keeps one
  weight, 16, everywhere (exits-and-demotion.md).
