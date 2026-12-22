# Exits, misses and demotion

cig compiles a script's hot code before a run and guesses at types. A guess
that fails falls back to the bytecode, and code whose guesses fail too often
is given up. This is research R10 of
[#339](https://github.com/otmof-ops/cig-script/issues/339): which signal says
native code is losing, what cig gives up on it, how soon, and how long the
verdict lasts. The issue's third phase (warming a script without being asked)
waits for it. Decision [0008](../decisions/0008-exits-for-guesses.md) is to
be amended from it, and it rests on cig-compile's decision 0010.

## Status

- **Read.** cig-script at `65b7e42` and cig-compile's `main` with held guesses
  built; cig's code is cited by file and name. V8 `15.8.62.31`, JavaScriptCore
  in WebKit `wpewebkit-2.54.3`, SpiderMonkey `FIREFOX_160_0_1_RELEASE`
  (MPL-2.0: reimplemented, no file adapted), LuaJIT `v2.1`, CPython `v3.15.2`,
  PyPy `release-pypy3.12-v8.0.1`, and OpenJDK `jdk-27-ga` for its ideas alone
  (GPL). No file of Graal or Truffle was read.
- **Measured.** Four give-up rules as prototype builds of cig-script's VM of
  2026-12-22, built as a release is (static musl, rustc 1.99.1). A figure is
  instructions in user mode on one core of one x86-64 machine, the least of 5
  runs; callgrind gives the split by function and agrees with `perf` to 0.2
  of an instruction a turn. Every counted run printed what the tree-walker
  prints. The machine had other work on it: there are counts and no times.
- **Decided.** A pair of counts for each resume point. A miss weighs 16 of
  the body's own steps in every function. An answer from `quick` is not
  counted. A mark is kept for 64 leaves at one pc in one run. Whether a body
  goes when its last open point closes is open again: most of what it was
  worth is had without it (below).
- **Built.** The runtime's half of the marks: an ordinary run keeps them
  with the kept profile (decisions
  [0004](../decisions/0004-warm-functions-and-the-kept-profile.md) and
  [0008](../decisions/0008-exits-for-guesses.md), section 7). And the
  bytecode of a function with a body runs as the plain loop's does. And
  the pair of counts for each resume point (decision 0008, section 4, as
  amended 2026-12-23, with what it was counted to cost as built: 7
  instructions an entry in a compiled program, 10 in a warmed script).
  **Not built:** the build that reads a mark (cig-compile's decision 0010,
  section 5, says what it does with each).

## The answer

1. **Today's rule ends a loop that misses at every turn, and is right to.**
   It closes at the 64th miss, after 17,024 to 20,803 instructions. Never
   closing costs 265 to 325 instructions a turn over the bytecode.
2. **What a closed point costs afterward is outside the rule.** The function
   keeps its body, and its bytecode ran on a second fast loop: 170
   instructions where the plain loop takes 132. That was the loop's table,
   and it is fixed: 9.5 of the 38 are left.
3. **A pair of counts for each resume point is taken.** A landing that fails
   at every call no longer hides behind a loop that pays: 278 instructions a
   call come back, for 5 to 21 an entry.
4. **Dropping a body whose last open point closed** took away all of the 38
   a turn where it fires, which is in 4 of the 8 loops that close. It would
   take away 9.5 now, and is to be counted again before it is built.
5. **Counting `quick` answers is left out.** It costs 3.80 to 7.9
   instructions an answer and closes three benchmark programs that gain.
6. **Across runs, what the generator reads only grows.** No build is made
   twice from one input, and after three builds that lost a function gets no
   body.
7. **Bodies that never miss and still lose are the larger cost,** and no exit
   rule sees them. cigo is slower warmed than cold in 11 of its 13 commands.

## The question

#339 sets the bar: a script never ends up slower for good. Nothing is
compiled in a run (decision 0008, section 6), so a wrong guess can only be
given up: inside the run by running the bytecode in its place, and between
runs by building narrower or building nothing. Which events are counted, at
what grain, and against what? What does a run hand to the next build? And
what stops a script from being built, losing, and being built again for ever?

## What cig does at `65b7e42`

- **A failed operand test (a miss) asks `quick` first where it may.** `quick`
  runs the one instruction on the fast path's own code, or declines. Nothing
  counts a `quick` call.
- **What `quick` declines, and every miss of a guess made from a profile,
  asks `again`** (`src/vm/mod.rs`), which counts the miss and runs the
  instruction. A register held on a guess that fails leaves the body, and
  `enter_body_at` counts the leave as a miss.
- **The rule** (`BodyEntry::missed` in `src/vm/native.rs`). A body has one
  pair of counts, `misses` and `own`. Every 64th miss is a look. If the
  body's machine code counted under 1,024 steps of its own since the last
  look, the resume point it was entered at (a pc where the VM may enter the
  body) is closed for the rest of the run.
- **A function keeps its body when every point is closed,** and its bytecode
  runs on `run_fast_between`, the fast loop of a function with a body.
- **Nothing reaches the next run.** The profile is format 1 and has no place
  for a leave or a closed point.

**The fifteen loops.** The figures of cig-compile
[#139](https://github.com/otmof-ops/cig-compile/issues/139) come from fifteen
loops of one site each, in a plain function and in one that captures a cell.
The plan keeps a body for each. Today eight lose, in four pairs: string `==`
(+22.7% and +22.8% of the cold turn), list `+` (+2.5%), a map read by a
string (+15.7% and +15.9%) and string `+` (+21.8% and +22.3%). Seven gain:
four reads of a string field by 2 to 5 instructions a turn, and three reads
of an int field, which are inline, by 119 to 122. An empty turn costs 132.95
instructions cold in a plain function and 132.99 in one with a cell. Loading
the entry costs a run 79,000 to 100,000 instructions once, so a loop that
gains 2 a turn passes cold at about 50,000 turns.

## What the others do

Each row is a source read at the pin in Status, by file and line. Nothing is
pasted.

| what | who and where | for cig |
|---|---|---|
| a fixable exit and an unfixable one are counted apart: the first invalidates the code at 10, the second disables the optimizing tier for the script at 50 | SpiderMonkey: `js/src/jit/IonScript.h`, 91 to 95 and 336 to 341; `js/src/jit/JitOptions.cpp`, 262; `js/src/jit/BaselineBailouts.cpp`, 2199 to 2234 | **adapt:** a guess is fixable, and the next build drops it; a form compiled with no profile that misses is unfixable, and its region goes to the interpreter |
| never compile twice from the same inputs: a debug build saves a hash of what the code was compiled from and asserts that the next compile's inputs differ | SpiderMonkey: `js/src/jit/BaselineBailouts.cpp`, 2207 to 2221 | **take, as a rule:** an entry records the hash of its profile (decision 0008, section 8), and a build is made only where that differs |
| demotion stops at the tier that is always right: the warm-up count goes back to the baseline threshold and no lower; a deopt resets the function's budget | SpiderMonkey: `js/src/vm/JSScript.cpp`, 3542 to 3557. V8: `src/deoptimizer/deoptimizer.cc`, 1878 to 1901; `src/execution/tiering-manager.cc`, 521 to 563 | **adapt:** the floor is the bytecode in the module cache, and giving up never touches it |
| a threshold that doubles at each retry; the retry count's maximum is 0 at this pin, so code goes at 100 exits, or 5 from a loop | JavaScriptCore: `Source/JavaScriptCore/bytecode/CodeBlock.cpp`, 2593 to 2597, 2721 to 2722, 2840 to 2865; `runtime/OptionsList.h`, 381 to 384 | **reject the schedule:** it needs a count of runs or a clock, which [kept-profile.md](kept-profile.md) refuses; **adapt the count** |
| a wait about four times longer after each failure, which then stays at its last row for ever | CPython: `Include/internal/pycore_backoff.h`, 39 to 58, 162 to 163 | **reject:** a retry that never ends is a cost that never ends |
| a penalty that doubles with four random bits, and past 60,000 rewrites the bytecode so no trace starts there | LuaJIT: `src/lj_trace.c`, 380 to 411; `src/lj_jit.h`, 309 to 312 | **reject the mechanism** (random bits, rewritten bytecode); **keep the lesson:** a terminal exists, and cig's is a function with no body |
| a count for each guard: at 200 failures a bridge is traced from it; the counters decay | PyPy: `rpython/jit/metainterp/compile.py`, 701 to 784; `rpython/rlib/jit.py`, 568 to 569, 590 to 591 | **adapt the grain;** reject the bridge (code made in a run) and the decay (a verdict that depends on when it is asked) |
| two grains: a bytecode may trap 4 times for one reason and a method 100; a method recompiled 400 times stays in the interpreter | HotSpot: `src/hotspot/share/runtime/globals.hpp`, 1336 to 1355 | **adapt:** the resume point in a run, the function across runs |
| forced exits: fail the n-th check compiled, the n-th executed, or every one from the n-th on; a countdown in front of deopt branches | JavaScriptCore: `runtime/OptionsList.h`, 486 to 490; `dfg/DFGOSRExitFuzz.h`, 32 to 46. V8: `src/flags/flag-definitions.h`, 1393 to 1395 | **adapt:** the tests below |

**What they got wrong first.** V8 deoptimized again after every
reoptimization of a hoisted check, because the deopt left no new type
information
([regression test 2250](https://cobalt.googlesource.com/cobalt/+/19.lts.1+/src/v8/test/mjsunit/regress/regress-2250.js)).
SpiderMonkey's hash check exists because bailout loops kept returning
([bug 1487022](https://bugzilla.mozilla.org/show_bug.cgi?id=1487022)). So a
failure that is acted on has to change what the next build reads. cig-compile's
`docs/research/studies/12-v8-and-javascriptcore-tiers.md` (entries 10 and 13)
reads the same ground.

## What was measured

Four builds of the VM: today's rule; one that never closes; today's rule with
a pair of counts for each resume point; and the study's whole rule, which
adds a debt in own steps for each `quick` answer (2 for a field, 3 for any
other) and drops a body with its last open point.

### The four rules on the loops

Instructions a turn over the same build's cold turn; a turn is the run of
40,000 turns less the run of 20,000, over 20,000. The last two rows are a
function whose entry landing fails at every call beside a loop that counts
21 or 81 steps a call, and their figures are a call.

| loop | route | never closes | today | a pair a point | the whole rule |
|---|---|---:|---:|---:|---:|
| string `==`, plain | `again` | +266.00 | +37.99 | +38.01 | +0.06 |
| string `==`, cell | `again` | +265.00 | +37.94 | +38.00 | +38.00 |
| list `+`, plain | `quick` declines, then `again` | +325.06 | +31.07 | +31.07 | +25.07 |
| list `+`, cell | `quick` declines, then `again` | +325.08 | +31.08 | +31.08 | +32.11 |
| map by a string, plain | `quick` | +71.04 | +71.01 | +70.99 | +0.01 |
| map by a string, cell | `quick` | +72.01 | +72.00 | +72.00 | +40.05 |
| string `+`, plain | `quick` | +91.05 | +91.00 | +90.98 | +0.03 |
| string `+`, cell | `quick` | +93.01 | +93.00 | +93.07 | +40.00 |
| string field, plain (2) | `quick` | -4.96, -5.10 | -5.01, -5.00 | -5.02, -5.05 | +2.94, +2.87 |
| string field, cell (2) | `quick` | -1.96, -1.95 | -2.00, -2.00 | -2.00, -2.03 | +5.81, +5.92 |
| int field (3) | inline | | -122.00, -119.00, -118.95 | -121.99, -118.89, -119.00 | -121.95, -119.00, -118.95 |
| failing landing, 21 steps | a leave | -108.00 | -92.94 | -371.00 | -358.00 |
| failing landing, 81 steps | a leave | -2,807.99 | -2,792.94 | -3,071.01 | -3,058.00 |

- **A close takes 64 misses and 130 or 131 own steps** under every rule that
  closes: 17,024 instructions for string `==` and 20,803 for list `+`. Under
  the whole rule a `quick` loop closes after 341 answers, at 24,300 to 32,500.
- **A pair for each point changes nothing on the fifteen** (within 0.11 a
  turn), since each body is entered at one point. On the failing landing
  today's rule makes 312 looks in 20,000 leaves, and each finds the loop's
  steps. The pair closes it at the 64th leave. The function gains under both
  rules, so the pair recovers a gain and stops no loss.
- **The whole rule levels three of today's eight losing loops.** In a cell
  function the point closes and the body stays: the plan gave the function a
  second resume point that is never entered, so it never closes.
- **It turns the four string-field loops from a gain into a loss,** 7.9
  instructions a turn more for one `quick` answer a turn. Every look passes.
- **So 8 of the fifteen are slower than cold today and 9 under the whole
  rule,** losing 465 and 193 instructions a turn between them.

### What a closed point leaves behind

- **The fast loop of a function with a body is 26 to 29% slower than the
  plain one for the same bytecode** (callgrind, by function). The string
  `==` turn is 170 instructions in `run_fast_between` and 132 in `run_fast`;
  the fast-loop part of the list `+` turn is 253 and 201.
- **Three quarters of that was one thing, and it is fixed.** The plain loop
  counts two `steps` in a row as one instruction, and the table of a
  function with a body held every one apart. With the pairs in that table
  too, taken apart only where the second is a resume point, and the point
  closed, in instructions a turn of a compiled program: string `==` 207.5
  before and 179.3 after (169.6 on the bytecode alone), list `+` 1,290.9 and
  1,273.2 (1,274.8). What is left on string `==` is the look for a resume
  point and the hold on the table each time an instruction leaves the loop.
- **A warmed script runs on another machine type** (`Machine<Late>`, where a
  cold run is `Machine<Plain>`). The one instruction of the list `+` turn
  that leaves the fast loop costs 244 instructions in the VM's own loops
  cold, 223 with a body and 269 with the body dropped. So list `+` keeps 25
  a turn after the drop, and no rule about exits reaches that.

### What counting costs a run that misses nothing

- **The pair costs 21 instructions an entry in `nbody`** (20,003 entries,
  +421,611 instructions in 637,580,439) and 5.1 in the failing-landing
  function. Found once an entry and held as a reference it is 3 fewer.
- **The count in `quick` is 3.80 instructions an answer,** 4.13 (`fannkuch`)
  to 5.27 (`nbody`) with the looks, and 7.9 in a loop of one answer a turn.
  `nbody` pays +3,584,709 instructions (+0.562%) under the whole rule.
- **The look cannot be made in `quick`.** The body's steps are not in the
  context there: a first prototype read 0 own steps and closed every `quick`
  loop. The measured one declines the answer that makes a look due and looks
  in `again`.
- **A turn that makes no call is untouched:** 49.000 instructions on all
  three builds.

### On real programs

The 25 programs of `bench/compute` and cigo's thirteen commands
(cig-orchestrator at `e0c21a7`), warmed with no profile. Today they count 1
miss through `again` in the compute set and 15 in cigo, with no look and no
close. Under the whole rule cigo's 91 looks all pass, and 5 points close:

| program | at the close | of cold, today | of cold, the whole rule | instructions more |
|---|---|---:|---:|---:|
| `strings` | 341 answers, 342 own steps | 0.8942 | 1.0007 | 7,717,851 |
| `regex-ish` | 341 answers, 228 own steps | 0.9508 | 1.0004 | 7,590,290 |
| `words` | two points, 341 answers each | 0.9681 | 1.0370 | 10,010,279 |
| `richards` | 344 answers, 364 own steps | 1.0177 | 1.0913 | 3,970,595 |

- **These loops make about one `quick` answer for each own step,** and the
  rule weighs any answer but a field's at 3 steps, a weight fit on a map
  read by a string and a string `+`. The answers here are a string
  interpolation, a list `push` and an index by an int.
- **No one weight works.** `regex-ish` gains at 1.5 answers an own step, so
  its answers would have to weigh under 0.67 of a step, below the rule's
  grain of 1. The map read by a string loses 15.7% at 0.5 answers a step.
- **`words` and `richards` end over cold** because one of two points closes
  and the body stays: the slower fast loop again.
- **cigo is slower warmed than cold in 11 of 13 commands today,** by 0.25%
  to 0.94%, with 15 misses in 305,042 own steps. `spectral` (+1.25%) and
  `trees` (+1.70%) are the same case: bodies that never miss and lose.

### Leaves on held guesses

Four programs built with no profile, from the profile of their own run, and
from that profile with every tenth operand site changed to a tag it never
saw. Warmed over cold, with the leaves in the run:

| program | no profile | truthful | lying | most leaves at one pc: today, with a pair a point |
|---|---:|---:|---:|---:|
| `nbody` | 0.5590 | 0.3841, 0 leaves | 1.0959, 163 leaves | 158, 101 |
| `richards` | 1.0178 | 1.0110, 0 | 1.0940, 192 | 126, 64 |
| `deltablue` | 0.4113 | 0.3487, 0 | 0.3488, 0 | 0, 0 |
| `spectral` | 1.0125 | 1.0125, 0 | 1.0125, 0 | 0, 0 |

No held guess made from a truthful profile leaves once. Where a pc reaches
64 leaves the run loses. The suite's 147 held guesses were not swept: these
four programs were.

## What is decided

Five changes separate the whole rule from today's. One is taken and one is
open.

| change | buys | costs | verdict |
|---|---|---|---|
| a pair of counts for each resume point | 278 instructions a call where a failing landing sits beside a loop that pays; nothing on the fifteen | 5 to 21 instructions a body entry (`nbody` +0.066%) | **taken:** it is the measurement decision 0008 (section 4) waits for |
| a debt in own steps in place of a count of misses | nothing alone: the same loops close at the same miss | nothing alone | left out: it exists to carry the next row's weights |
| a debt for each `quick` answer | levels two losing `quick` loops in a plain function; +40 a turn in one with a cell | 3.80 to 7.9 instructions an answer; four loops and three programs stop gaining | **left out** |
| other weights in a function with a cell | nothing | four losing loops kept open at +265 and +325 a turn | **left out:** a miss weighs 16 everywhere |
| a body goes when its last open point closes | all of the 38 a turn where it fires as this was counted; 9.5 since the table holds the pairs | one load and test an entry | **open:** counted again before it is built |

- **Decision 0008 needs amending in two places:** the pair (section 4, and
  the test that pins one pair a body), and the instructions the pair adds to
  an entry ("What would change it").
- **The `quick` loops that lose are the plan's to leave out,** from what a
  profile says a site's operands are ([cost-model.md](cost-model.md)).
- **The slower fast loop was the VM's to fix,** and is, but for 9.5
  instructions a turn on the loop that leaves it every turn.

### Across runs

What a build does with each mark is cig-compile's decision 0010 (section 5).
A run keeps three. `left` is a pc that took 64 leaves or more in one run,
`closed` a resume point the rule closed, and `lost` a count a function of
builds that lost: at 2 the function is built with no guess, at 3 it gets no
body. What a run writes, as built (decision 0008, section 7):

| rule | why |
|---|---|
| a leave count under 64 is no change and causes no write | 64 is one window: that pc alone would have come to a look. Decision 0008 counts any count above the kept one |
| `lost` rises by one, at most once a build, when a point closes under an entry built from the profile as it now stands, by the hash in the entry | the last build knew all the profile said, and the function still lost |
| a build is made only where the hash of what the generator reads differs from the entry's | the same input gives the same code and the same failure |
| nothing reopens in a run, and what is kept only grows: sets by OR, marks by union and maximum, `lost` by maximum up to 3 | the input is finite, so the chain of builds ends; three losing builds end it whatever the marks say |
| a function given up comes back only when the script's text changes, the generator changes, or the profile is swept | the bytecode is always right, and a retry on a schedule needs a clock or a count of runs |

### The study and the counts

The study's figures came from an earlier interpreter and generator. Where
the two differ, the count stands.

| the study expected | counted |
|---|---|
| 14 of the fifteen loops slower than cold | 8 |
| an empty cold turn of 890 instructions in a cell function, 133 plain | 132.99 and 132.95 |
| never closing 28 to 43% under cold in a cell function (an estimate) | 16% to 159% over cold |
| 64 misses cost 23,000 to 30,000 instructions | 17,024 and 20,803 |
| a miss through `again` costs 360 to 409 over the interpreter's own | 267 (string `==`), 323 (list `+`) |
| both plain `again` loops at the bytecode's speed once the body goes | +0.06 and +25.07 a turn |
| 2 of the fifteen slower than cold under its rules | 9 under its in-run rule |
| a `quick` count within 3 instructions an answer, looked at in `quick` | 3.80 to 7.9, looked at in `again` |

## The tests

cig-compile's differential suite (`tests/differential.rs`) forces every
operand guess to fail (`DIFF_PROFILE=lies`), one held guess at a time to
leave (`each`: 89 of the suite's 147), the give-up path on the plan's bodies
(`plan`: 8 builds, 2 close a point, floor 1), builds from profiles with
marks (`marks`), and every way into every body (`DIFF_BODIES=every`). A
forced exit needs no oracle of its own: a leave is legal whatever the value
is (cig-compile's decision 0010, sections 3 and 4). Missing:

1. **Forms compiled with no profile, forced to fall back,** one operand test
   of a function at a time. Every losing loop above is such a form.
2. **Every held guess:** 58 of 147 have no build.
3. **An exit by count of executions:** the n-th entry into a body refused,
   and `quick` declining from its n-th call on.
4. **A close at every moment:** a test build whose window is 1.
5. **Convergence:** run, write, build, run again; the bytes settle in three.
6. **A gate on speed:** the fifteen loops warmed against cold, with a floor.

## Not settled

- **A body that never misses and is slower.** It needs a verdict with no
  miss, from measured runs and from the share native code removes
  ([cost-model.md](cost-model.md)).
- **A function that loses on one input and wins on another** collects marks
  from the losing runs and can be given up. How often is not counted: that
  needs the run that writes a mark.
- **How a person clears marks:** whether `cig cherry warm` by hand clears
  `lost` or only rebuilds.
- **Hardened and Fortress:** whether a profile that holds marks may be kept
  where native code may not.
- **The entry's own costs,** 79,000 to 100,000 instructions to load and 25
  an instruction on the general path, are costs of warming at all.
