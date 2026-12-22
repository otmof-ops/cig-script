# Start-up, the one-off rule and the kept profile

cig is to compile a script's hot code without being asked. For that an
ordinary run has to leave behind what it saw, and most runs must leave
nothing and pay nothing. This is research R7 of
[#339](https://github.com/otmof-ops/cig-script/issues/339), which its second
phase (profiles from ordinary runs) waits for. It amends decisions
[0003](../decisions/0003-feedback-in-the-vm.md) and
[0004](../decisions/0004-warm-functions-and-the-kept-profile.md); a table near
the end says where.

## Status

- **Read.** cig-script at `1b894e5`; line numbers are that tree's. ART
  `android-17.0.0_r1`, .NET runtime `v11.0.0`, V8 `15.8.62.31`, CPython
  `v3.15.2`, and OpenJDK `jdk-27-ga` for its ideas alone. No PHP tree was at
  hand, so opcache's file cache is not covered.
- **Measured.** A prototype of the sampling on `65b7e42`, built as a release is
  (static musl, rustc 1.99.1), counted in user instructions. The rows, the
  prototype's two patches and the profiles it kept are in
  [data/kept-profile/](data/kept-profile/). Milliseconds are from a machine
  with other work on it and are rough.
- **Built since** (cig 1.27.0): the sampling, the recordings and the kept file,
  in decisions
  [0003](../decisions/0003-feedback-in-the-vm.md) and
  [0004](../decisions/0004-warm-functions-and-the-kept-profile.md). One thing is
  not as this page has it. Answer 4 repeats a recording until one adds nothing,
  and calls the function settled then. A review of the first build showed what
  that does over several runs: the second run replays the first one's windows,
  its first window adds nothing, and whatever the script does after that window
  is never recorded. A script that loops over integers and later over strings
  kept the integers. As built, a function is recorded at its fourth sample and
  at each doubling, and it is settled by a whole run that added nothing. The
  text below is the study as it was made.
- **Not built.** The rule that says "warm this now" is #339's third phase, and
  three of its costs are not counted yet (the last section).

## The answer

1. **A run that gains nothing is asked for nothing,** and that is held by the
   order of things and not by a test. A script seen once never reaches the VM.
   A short run never reaches a sample. A run with no warm function never opens
   the profile. Of 79 everyday scripts 76 never take a sample, and for them the
   whole of it is one point set at the start: 33 to 77 instructions of 1.4
   million.
2. **A sample is taken every 16,381 steps,** a prime just under 2^14. A loop
   whose length divides a power of two is sampled at the same statement for
   ever, and the wrong function turns warm.
3. **The profile is read when a function first turns warm,** not at the first
   sample, and it is **named by the module's own hash,** not by the module
   cache's key. Decision 0004 says otherwise in both places.
4. **A recording is short and is repeated until it learns nothing.** 256 steps,
   at a function's fourth sample and at the samples after it, at most four in a
   run. One of 1,024 steps costs a run 0.13% to 2.5%.
5. **A script settles.** cigo's fourteen commands in rotation wrote a profile
   in 2 of 200 runs and never after the eleventh. Each of 17 benchmark programs
   wrote once, at its first run.
6. **"Warm this now" is read from a profile that a later run agreed with,**
   from steps and not from time. No clock, no count of runs, no write at every
   run.

## The question

Most scripts finish in about a millisecond, and many run once. #339 states the
gate in two sentences: "a script run once is no slower than the VM's cold run
plus 3%", and the choosing "costs no more than 1% of the runs' time for its
measuring and exploring". So: what may a run that gains nothing be asked to
pay? What does an ordinary run record, and when? What does the kept file hold,
and what happens when two runs write it, a run is killed, or the script
changes? And what in that file says that compiling will pay?

## What cig does at `1b894e5`

**Before the script.** `run_source_inner` reads the `auto_lower` setting and
asks for the kept module: one `lstat`, one open, a header, the key and a MAC
(`src/cli/run.rs:1302-1341`, `src/burn/modcache.rs:396-462`). With none, the
mark a first run left says whether this is the second
(`run.rs:1373-1378`). A run that opened a kept module asks for native code with
one `lstat` more (`run.rs:747-756`).

**The step count** counts down. `left` is how far the fast paths may count
before they have to ask (`src/interp/mod.rs:61`). They subtract and branch and
do nothing else (`src/vm/mod.rs:6009`, `6115`). Where the countdown does not
hold the charge, `steps_at_the_stop` decides, marked cold and never inlined
(`vm/mod.rs:4171-4184`). **Nothing takes a sample:** decision 0004's boxes are
open.

**Recording is built and has no trigger.** `Recordings` holds the window and
the bound, 1,024 steps and 8 a run (`src/vm/feedback.rs:230-252`), and only
`cig __feedback` starts one, from a run's first instruction. `Recordings::ask`
is the door a warm function would use, and behind it there is nothing: in a
release build no driver leaves its loop to look for a recording that was asked
for in the middle of a run.

**The profile has bytes** (`crates/cig-native/src/profile.rs`), one encoding,
and a merge that gives the same bytes in either order. **No profile is kept
anywhere.**

**After the script** a first run makes the empty mark, and a second starts
`cig __lower` in a process of its own (`run.rs:2112-2146`).

| what a run costs | figure |
|---|---|
| a one-line run on the VM, module kept | 1,254,768 instructions |
| a first run under `auto`, against the tree-walker | 0.96 (`hello`), 0.97 (500 lines) |
| a second run, a CPU free for the child it starts | 1.13 and 1.10 |
| the same on one CPU | 1.35 and 1.77 |
| what starting the child adds to the run that starts it | 21,467 instructions |

Those are decision 0002's and #306's. Outside the benchmark programs the median
script runs for 1.0 ms and 2% of that is the script (decision 0004, M1).

## What the others do

### Nothing at the first sighting: the code cache over V8

V8's interface has two reasons for making no cache that are the embedder's to
use: the script is too small, the cache is too cold (`include/v8-script.h`,
841 to 859). V8's own account of its embedder gives three runs: a cold one
compiles and keeps nothing, a warm one compiles again and keeps what it made
after the script has run, a hot one loads. A cache made for a script that never
comes back is paid for by the one run that could not use it.
**Taken already.** This is the mark a first run leaves.

### Storage that is not there until it is needed: V8

A function's feedback has no storage until its eighth call
(`src/flags/flag-definitions.h`, 1121 and 1203), because most functions run a
few times. **Adapt:** the table of samples is made at the first sample, and a
function's record at the first recording that reaches it.

### Twice, then act: CPython

An instruction is specialized the second time it runs. The header says that
twice is a far better sign of hotness than once, and that most types have
settled by then (`Include/internal/pycore_code.h`, 450 to 455). Across runs,
CPython writes a compiled file for a module it imports and none for the script
named on the command line, so the one-off case is the case that keeps nothing.
**Adapt the rule:** act on a profile only when a later run has agreed with it.
The mechanism, rewriting the bytecode, is refused: verified bytecode never
changes.

### A delay that starts again while start-up is going on: .NET

Counting calls does not begin until 100 ms have passed with no new method
called, ten times that on one processor (`src/coreclr/inc/clrconfigvalues.h`,
480 to 497). The background worker yields once more before it works, because a
thread that was just woken can recompile in the foreground on a machine short
of processors (`src/coreclr/vm/tieredcompilation.cpp`, 507 to 510).
**Reject the timer:** it is longer than 97% of everyday scripts, and a timer
makes a profile depend on the machine's speed. **Adapt the yield:** work a run
leaves behind has to be idle work. #290 is that finding in cig.

### Looking seldom: HotSpot (ideas only)

The interpreter tells the policy about a method once in 2^7 calls
(`share/compiler/compiler_globals.hpp`, 137). **Adapt:** a sample is the same
idea in a stronger form, since it is taken where the countdown ends anyway.

### Training kept from one run for another: Leyden (ideas only)

One run records what the compiler learned, keyed by the method it is about, a
point ends the collecting, and a later run replays it
(`share/oops/trainingData.hpp`, 55 to 102). **Adapt:** cig's key is the
module's hash with a function's index and a pc, and the point is "a profile
has settled".

### When the profile is written: ART

A thread waits for start-up to be over, wakes only after enough hot methods
have been reported, and skips the write when little was gained, and again when
the merged bytes are what the file holds
(`runtime/jit/profile_saver.cc`, 166 to 203, 977 to 1012). An update another
writer made between its read and its write is lost on purpose: it comes back if
the code is used again (926 to 929). **Adapt the order of the tests:** no write
without a change, no write when the merge changes nothing, and a lost
concurrent update accepted. cig has no thread to save from and no 40 seconds.

### Enough has changed to compile again: ART's assistant

The device compiles again only when the new profile adds at least 2% more
methods (`profman/profile_assistant.h`, 35). **Adapt, exactly:** a count of how
often the profile's content changed, beside the count at which it was last
judged.

## The design

### What a run may be asked to pay

| the run | what it does more | counted |
|---|---|---|
| the first of a text, on the tree-walker | nothing | 0 |
| the second, which leaves the lowering behind | nothing | 0 |
| on the VM, under one quantum of steps | sets the sample point, once | 33 to 77 instructions |
| on the VM, with samples and no warm function | takes them | 335 to 540 instructions each, 0.0002% to 0.029% of the run |
| with a warm function the profile already knows | reads the profile once | not counted yet |
| with a new warm function | the same, and records it, and writes once | a recording of 1,024 steps: 0.13% to 2.5% of the run, once |

- **The sample itself is about 100 of the 335 to 540.** The rest is leaving the
  fast loop and starting it again.
- **The fast loop is the same machine code with sampling and without:** the
  same instructions with the same registers. One field's place moved by 24
  bytes, because three were added in front of it.
- **Who is sampled.** The scripts are the 116 of decision 0004's M1: 79
  everyday ones that run to their end, the 25 of `bench/compute`, and cigo's
  fourteen cases.

| scripts with a function at | 2^12: 1 sample, 4 | 2^14: 1 sample, 4 | 2^16: 1 sample, 4 |
|---|---:|---:|---:|
| everyday, 79 | 6, 3 | 3, 3 | 3, 2 |
| compute, 25 | 21, 20 | 20, 17 | 17, 10 |
| cigo, 14 | 10, 3 | 3, 2 | 2, 0 |

  An everyday script's median run is 21 steps. Fourteen of the 79 run for more
  than a millisecond and eleven of those count fewer than 4,100 steps: their
  time is files and processes, which count none. So steps, and not time, are
  what tells a script that compiling can help.

### What an ordinary run records

- **Only `cig run` on the VM.** The tree-walker and a compiled program record
  nothing (decision 0004, section 3, kept). The sample point is set where the
  VM's run starts and not where an interpreter is made, so the tree-walker
  never meets one.
- **A sample every 16,381 steps,** credited to the function on top. At 2^14 the
  loop of `closures` credited one function with 30 samples of 30; at 2^12, a
  quarter of that, the same function had 48 of 122 and its caller the rest. The
  loop's period divides both powers, so the samples follow its phase. No loop
  shorter than a prime can do that, and the same run still takes the same
  samples.
- **A function is warm at four samples.** Then, once a run, the kept profile is
  read. Decision 0004 reads it at the first sample (section 6), and by its own
  section 7 a function that never turns warm changes nothing: a run with one
  sample would open a file, read a key and check a MAC to learn nothing it
  uses.
- **A recording is 256 steps, at the fourth sample and at the function's later
  ones, until one adds nothing; at most four in a run.** A recorded step costs
  2.4 times a fast one on `closures` and 5.9 times on `nbody`, and a recording
  costs its steps and nothing else. The repeats have to lie in one run: a run
  takes its samples at the same places every time, so the next run would record
  the same steps again. A site has seen what it will see by its 32nd execution
  (decision 0003), and a second window that finds nothing new says the first
  was enough.
- **The way from a running program into a recording is new work.** A run
  carried from its start on the machine that records is up to 2.65% slower with
  nothing recorded (`closures`), so the change has to happen where a sample is
  taken, and cost the fast loop nothing.

### The kept file

**One a module, at most 32,768 bytes, written whole by a run that changed it.**

- **Named by the module's hash.** Decision 0004 (section 5) finds it by the
  module cache's key, which takes in the executable's size and time. Decision
  0007 names a native entry by the module's hash, so that a cig rebuilt at the
  same version finds its entries again. Under 0004's name that cig would find
  the entry and not the profile it was built from, record again, and ask for
  native code it has.
- **It counts its own changes.** `epoch` is how many times a writer changed
  what the profile holds, `judged` the epoch at which the chooser last looked.
  Both merge by maximum. Beside them the profile gains what decision 0008
  (section 7) keeps: where a guess left its code, and which resume points the
  runtime gave up.
- **Written** at the end of a run, where the mark is made, and only when the
  run found a site the profile lacks, a wider set, or a higher count of samples
  for a warm function. The writer reads the file again just before it writes,
  merges, and writes nothing when the merge is what the file holds. That makes
  the window in which another run's write is lost microseconds and not the
  run's length.
- **Not written** by a run with no warm function, by the tree-walker or a
  compiled program, for a script that is not a plain file, or with raised
  rights. A profile that cannot be written fails no run.
- **Under a MAC and a key file of its own,** as decision 0004 has it.
- **It goes when its module goes.** Only runs with a warm function read it, so
  its own age says nothing. A profile "of another build" (0004, section 11) no
  longer exists.

| case | what happens |
|---|---|
| two runs at once | the later rename wins after its merge; what the other found comes back on its next run |
| a killed run | the old file stands; the leftover goes after an hour |
| the script changes | a new module, so a new name; the old profile goes with its module |
| damaged bytes, a wrong MAC, an older format | no profile; the next writer replaces it |

**It settles.** cigo's thirteen commands and its corpus driver, 200 runs in
rotation, one kept profile: two runs wrote, the first of each of the two
commands with a warm function, and none after the eleventh. One recording in
200 runs. The benchmark programs, ten runs each: 17 of 250 runs wrote, each a
program's first. The profiles were 81 to 540 bytes and `nbody`'s 1,516. At a
quantum four times smaller one recording in cigo passed through 38 functions
and left 2,697 bytes, so the bound is not idle.

### What says "warm this now"

A count of what native code would have saved, in steps, from a profile that a
later run agreed with. The run asks at its end, where the profile is already
open because a function turned warm. All of these have to hold:

1. **Settled:** this run recorded nothing and changed nothing.
2. **Not judged** since the profile last changed.
3. **Heavy enough:** some function has 16 samples in one run, 2^18 steps.
4. **Allowed** by the policy, with ordinary rights, and not switched off.

Then the run leaves a process behind, as it leaves `cig __lower`, and does
nothing else. That process does the costly look: what the functions that pass
rule 3 would save in a run, against its own start, a compile for each, and the
load that every later run pays. It writes that it has judged, whether it
compiled or not.

- **No count of runs is needed.** Where rule 1 holds, the script has run four
  times under one text and one cig: the mark, the lowering, the run that wrote
  the profile and the run that agreed. Four is also how often it is taken to
  run again.
- **The floor is a function's, not the script's.** Ten of the 25 compute
  programs pass it and no case of cigo's does. That is right for cigo:
  `cigo --version` with native code for the plan's functions was slower than
  without, because its work is spread over functions none of which is hot.
- **Seven compute programs and cigo are recorded and never judged.** They pay
  one recording and one write for a profile that only `cig cherry warm` reads.

| script | one compile | `run` phase, bytecode to native | load, each run | pays back in |
|---|---:|---:|---:|---|
| `fib` | 0.7 ms | 7.39 to 0.64 ms | 0.02 ms | 1 run |
| `nbody` | 60.5 ms | 58.39 to 31.22 ms | 0.38 ms | 3 runs |
| 500 lines | 71.6 ms | 0.15 to 0.35 ms | 0.16 ms | never |
| `cigo --version` | 125.4 ms | 1.73 to 2.94 ms | 0.93 ms | never |

(Decision 0004's M4 and M6, on a cig of 2026-11-25.)

### Decision 0004, kept and changed

| point | verdict |
|---|---|
| sections 1 to 4: a sample where the countdown ends, none in native code, only `cig run`, off until something reads the profile | keep; a prime quantum; the point is set for a run on the VM alone |
| section 5: found by the module cache's key | **change:** the module's hash |
| section 6: read at the first sample | **change:** at the first warm function |
| section 7: written only on a change | keep; a reached function under the warm count is no change; decision 0008's kinds are added; the file is read again before the write |
| section 8: the most samples a run took, merged by maximum | keep; it is all the rule above reads |
| section 10: bounded | keep: 32,768 bytes, by the writer |
| section 11: swept with its module, "one of another build" | keep the first, drop the second |
| 0003: 1,024 steps a recording, once a function | **change:** 256 steps, repeated until one adds nothing |

### Weighed and not taken

| alternative | why it lost |
|---|---|
| a count of runs in the profile | a write at every run, or a count that silently stops; four runs are proven by the order of things |
| a clock (last use, runs a day) | the profile would depend on the machine; the module's file already ages the pair |
| judge at the first run that writes | its profile may be half a profile |
| a thread or a timer that saves | the process is over in a millisecond, and values are counted, not shared |
| a delay before counting starts | longer than the run, and not the same twice |
| compiling in the run | cig links no code generator, and the median compile is longer than the median run |

### Risk

- **A script whose warm functions differ by input** settles later. cigo's
  thirteen commands share one, so nothing here shows how much later.
- **The hand-over into a recording** touches the VM's outer loop, where a
  change that never runs has moved the code before. It is held by counting one
  turn of a loop in every machine, with nothing recording.
- **`epoch` and `judged` are not what a run saw.** The compiler is handed the
  profile without them, so the hash a native entry records is of what it was
  built from.

## What is left to count

1. **The first-warm read and the write,** at 1 KiB and at 32 KiB. A read that is
   over 3% of the shortest run that reaches a warm function halves the bound.
2. **How many runs a warm takes to pay,** for every program that passes the
   floor and for cigo's cases. A median above four raises the floor.
3. **The process that warms, on one CPU.** Over 1.10 of the run's time, warming
   without being asked waits for #290.
4. **A cig rebuilt at the same version:** that it finds the profile and the
   native entry both, and neither records nor warms again.
5. **256 steps against 1,024:** which sites each finds in cigo's functions.

## Not settled

- **Whether a run may leave a compiler behind at all.** Decision 0008
  (section 6) says `cig run` never starts one. The third phase has to amend it,
  as decision 0002 was amended for the lowering.
- **The priority of what is left behind** (#290). Safe Rust cannot set it before
  a child starts.
- **The share native code removes, function by function.** One number for every
  function is wrong for some: that is research R9.
- **Whether the tree-walker should sample.** A script the lowering refuses runs
  on it for good and gets no profile. Nothing measured says such scripts are
  hot.
