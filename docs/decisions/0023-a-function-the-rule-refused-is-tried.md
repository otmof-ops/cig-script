<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0023: A function the compiler's rule refused is tried

- Status: accepted
- Date: 2026-12-25
- Amends: 0012 ("Weighed and not taken": building what the model refused, to see), 0017 (section 3: which function is tried first, and when), 0007 (the entry's format: a row says whether its body is there to be tried), 0004 (the kept profile's format: a function's state says how its trial stands)
- Issue: otmof-ops/cig-script#339
- Related: cig-compile's decision 0021 (the compiler's half: `--try`, and what a trial's answer does to the rule)

## Context

What to compile is a model's guess, and #339 asks that cig checks its guesses on the machine and the scripts it runs. One direction was built. Native code the model wrongly **took** is found: a script's runs are timed with it and without it ([0012](0012-a-scripts-runs-decide-its-path.md)), and a run that lasts tries its functions one by one ([0017](0017-a-run-that-lasts-tries-its-native-code.md)).

The other direction was missing. **A hot function the model wrongly refused was never tried:** there was no native code of it to time. Decision 0012 says so among what it weighed and did not take: "Only a build could find that the model leaves loops that pay. Nothing is counted yet."

It was counted since. With a body for every function, one of 51 measured programs (`trees`) runs in 0.94 of the time the model's choice gives, and others get 1.3 to 1.6 times slower. So the model's "no" is mostly right and sometimes wrong, and only a measurement tells which.

## The decision

### 1. One function at a time

`cig-cherry entries|bodies --auto --try <I>` answers as it does without `--try`, with one thing more: the *body* of function I, whatever the rule of volume or the plan says of it (cig-compile's decision 0021). Every other body has the bytes it has without it. The function gets no typed entry: a run can have a body off for a turn and on again, and a typed entry it cannot leave (decision 0017, "Trying typed entries alone").

The entry that is kept says which function that is. **A row's fourth word, which was reserved, is 1 for the body that is there to be tried** and 0 for every other. At most one row has it, and never the row of the typed entries' unit. The word is under the header's MAC, so such an entry is another build than the same code with nothing to try, and decision 0012 times it from the start. The entry's format is 4.

### 2. A mark in the kept profile: tried

A function's state gets three bits more (the profile's format is 4):

| stage | what it says |
|---|---|
| never | no trial began |
| 1, 2, 3 | so many runs began a trial and ended before it had an answer. The third is an answer, and it is no |
| no | its native code was no faster |
| yes | it was faster |

- **It is a mark, so it is one compiler's.** Another compiler, and another cig, start from never, as with the marks of decision 0008.
- **Two profiles merge to the later stage,** in the order of the table. Two runs that tried one build at once and came to two answers leave yes: the function is then compiled, and decisions 0012 and 0017 hold it as they hold every compiled function.
- **The compiler reads yes and nothing else.** A function whose mark says yes is compiled whatever the rule of volume says, typed entries included.
- **A count of runs without an answer is not handed to the compiler.** What a compiler is handed is what a judging and an entry are hashed from. With the count in it, the first run that ended too soon would un-judge the profile, the next run would ask the ordinary question, and the build that is being tried would be replaced before any run could finish its trial. An answer is handed on, since an answer is what another build is due for.

### 3. When cig asks for a try

Only when the model has said all it can: the profile is settled, and that compiler's verdict on it is final. And only of a run that could have held the trial: one on its native code where it has some, with the `warm` setting on, no raised rights, and at least 11.3 million steps, which is a whole trial twice.

**The candidate** is the function that did the most steps on its bytecode in this run, of those that did a fiftieth of the run's steps or more, have no native code, and have no answer in their mark.

**The budget.** A try costs a question. So it is started with the chance

    (the steps of this run on that function's bytecode) / (100 x the steps a question costs)

where the steps a question costs are the figure a run waits for before it asks while it runs (decision 0015: 40 samples for a script of 2 kB, 655,240 steps). When a try is asked, the script has spent a hundred times its cost on the bytecode in doubt, in the mean, however that is spread over short runs and long ones. Nothing has to be written to know it.

**A run that lasts asks by itself** once its own bytecode in that function has come to that figure, and takes the build while it runs (decision 0015).

A short script, a script run once, one whose profile has not settled, one with `warm` off and one with raised rights reach none of this: no draw is made and nothing is read.

**One at a time:** no try is asked while the entry holds a body to be tried, and the process that keeps the answer looks again.

**A script inside the default budget is never asked for.** A run ends at ten million steps unless its budget was raised (`CIG_MAX_STEPS`, `--max-steps`), and a whole trial twice is 11.3 million. Such a run takes a tenth of a second. Turns short enough to fit a trial into it would be a few thousand steps each, tens of microseconds, and what decided them would be noise. So the scripts this reaches are the ones whose budget somebody raised, which are the ones that run long enough for native code to matter.

**A mark is believed only where it is of the compiler that would be asked.** A yes or a no of a compiler that was replaced says what that one's code did. Nothing drops it from a settled profile until a run has something to write, so with it believed a script would never be asked about again after an update. The candidate is chosen with the old marks taken for nothing, and the answer of the new compiler's trial is written under its own name.

### 4. The trial is inside a run

It is decision 0017's trial, with three things changed.

- **The function is on its bytecode until it is tried.** A run that loads such an entry, or takes one while it runs, tells that function that it has no native code.
- **It is tried first, and soon:** after 1,048,576 steps, eight turns' worth, where the others wait 537 million. By then the start of a run is over. A try is asked only of runs of 11.3 million steps or more, and a whole trial is 5.6 million at the most (the wait, and 28 turns of 131,072 steps with two samples' slack each), so a run as long as the one that asked has its answer by its middle.
- **The answer goes the other way round.** A function that has its native code keeps it unless the run is slower with it. A refused one gets it only where the run is faster with it, at p < 0.05, at one of the looks, with every turn on the native code taken as 1% longer than it was: two sides that are the same differ by a little in any four looks, and a gain that small is not worth a body. Slower at p < 0.005, or nobody can tell after the last look: it stays on its bytecode.

**Faster:** it is on from then on, and the mark says yes. **Not faster:** it is off, and the mark says no. Its body's ways in are not closed, as decision 0017 closes them: no guess of it failed, and the profile gets no mark that says one did. **A run that began a trial and ended before an answer** counts one. Three of them are a no.

The kept profile is read when the trial is due, and at no moment before. Where it has the answer already (the run after the one that tried, before the next build is there), the run goes by it. Where the entry was not built from the kept profile as it stands, nothing is tried: an answer could not be kept.

**A function that cannot be tried is marked no:** its body does not load, a frame that left it would not get back within a turn, or the compiler could make no body of it.

### 5. The next build

The mark's yes or no changes what a compiler is handed. So the profile is judged again, as after a lost build, and the next question gives the script its ordinary entry: with the function in it for good, or without it. A run that lasts asks for it while it runs.

### 6. It is explained

- `cig run --explain-tiers` says of such a function that the compiler's rule gave it no native code, what the run's trial measured, and what holds now. `--json` has it as `refused` in the function's object: `stands` (`faster`, `not-faster`, `unanswered`, `cannot`, `kept-faster`, `kept-not-faster`, `waits`), `ratio` and `at`. The ask at the end of a run that started a try is `trying`.
- `cig cherry why` has the compiler's own reckoning for each function, and says after it what a trial came to.
- `cig __feedback --kept` prints `tried=yes`, `tried=no` or `tried=<n>`.

## What it never does

- It never changes what a script prints, its errors, its steps or its journal: a body is entered and left as any body is.
- It never tries a typed entry, and never two functions at once.
- It never asks for a try before the model has given its answer, or of a script whose runs decided to go without its native code (decision 0012).
- It never draws, reads or writes for a run that is too short, was sampled by nobody, or has `warm` off.

## What it costs

- **A run that is not eligible:** nothing.
- **An eligible run:** one look at each function's count of samples, and one draw.
- **A try:** one question, as decision 0009 counts it, and the timing of decision 0012 from the start, twice: once for the entry with the body to be tried, and once for the build after the answer.
- **A run on an entry with a body to be tried:** one read of the kept profile when the trial is due, and the trial, 5.6 million steps at the most.

## What holds it

- The profile's and the entry's formats: each stage, each refusal, the merge's order, what a compiler is handed.
- The VM's tests, by a clock that says what a step takes with the function's native code and without: faster, slower, the same, a run that ends in its trial, an answer that is kept already, a function that cannot be tried, a build that comes while the script runs, and that the function is on its bytecode until then.
- cig-compile's `tests/learns.rs`, with the real `cig`, the real `cig-cherry` and the machine's clock: a model that refuses everything, and one that compiles everything.

## Weighed and not taken

- **A field in the entry's header.** The header has no free byte: its fields run to its MAC. A row had a reserved word, and a row is where a body is named.
- **Writing the count when a trial begins.** A run that is killed in its trial then counts too. It is a write in the middle of a run, where every other mark is written at its end.
- **Trying the hottest function of a script that has no verdict yet.** The ordinary question comes first: most of what is hot is taken by the model, and a try before it would time what the next build has anyway.
- **A count of the runs, or of the steps, kept in a file.** It needs a write at every run. The draw spends the same in the mean and writes nothing.
- **Trying every refused function, one after the other.** Each try is a build and a timing from the start. The one that did the most steps on its bytecode is where a wrong "no" costs the most.

## What would change it

- **The model's figures.** Each "yes" found here is a figure that was wrong. Once they are right there is less to find, and the budget is spent on answers that say no.
- **Compiled programs** take no samples and have no kept profile (decision 0004), so they learn nothing where they run.
