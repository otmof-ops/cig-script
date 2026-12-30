<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0009: A script is warmed by its own runs

- Status: accepted
- Date: 2026-12-23
- Amends: 0008 (section 6: `cig run` starts the compiler in one case, this one), 0004 (section 7: what `judged` is a hash of), 0007 (point 12: what else moves the trust, and what the record keeps)
- Issue: otmof-ops/cig-script#339, phase 3

## Context

`cig cherry warm script.cig` compiles a script's hot code and keeps it, and every later run uses it. Somebody has to type it, for each script, again after each change of the script, and has to know that it exists. #339 asks for the fastest path without being asked for it.

What was there when this was decided:

- **An ordinary run keeps what it saw** (decision 0004): how many samples its functions and loops took, what kinds of values its instructions met, and where native code lost. The profile settles when a whole run added nothing to it.
- **`cig` links no compiler.** `warm` starts `cig-cherry`, hands it the text and the profile, checks and signs what comes back, and proves it by loading it once (decision 0007).
- **A run leaves work behind already.** The second run of a script starts `cig __lower` in the background and ends without waiting (decision 0002, the addendum).
- **What compiling pays is a sum with four parts,** counted for 43 programs and commands in [research/cost-model.md](../research/cost-model.md): what a turn of a loop saves, how often it turns, what the machine code costs every run that carries it, and what the compile costs once. The model's error against exact volumes was 0.39, and is 0.57 against the volumes a kept profile gives.

What was counted of the runs that gain nothing ([research/kept-profile.md](../research/kept-profile.md)): of 79 everyday scripts 76 never take a sample, and of cigo's thirteen commands two have a warm function, at 8 to 15 samples a run.

## The decision

### 1. Three hands, one question each

- **The run** asks whether anything is worth asking about. It reads what it already holds and starts one process, or none.
- **`cig-cherry`** answers whether native code pays, function by function and in all. It holds the figures, and the profile holds the volumes. `cig` carries no figure of the model, so there is one model, in one place, and it is tested where the code is made.
- **`cig cherry __warm`,** the process between them, decides whether an answer may be kept: the checks `warm` makes, and no others.

### 2. A run asks when its profile has settled, and only then

All of these, each cheaper than what follows it:

1. The run was sampled and a function turned warm in it. So its kept profile is open already.
2. The run agreed with that profile: what it found changes nothing but `settled`.
3. A function was hot enough in one run to pay for the question (below).
4. The setting allows it, native code is not turned off, the process has no raised rights, and this machine is one cig loads native code on.
5. There is a compiler section 4 lets it start.
6. The profile was not judged by that compiler.

Then `cig cherry __warm <script>` is started as `cig __lower` is: detached, with no stream of the run's, after the script's own work, never waited for. A run that fails any of the six says nothing and leaves nothing. **A script run once, and every script with no warm function, reaches none of them** and executes what it did before.

A count of runs is not among them, because it would need a write at every run. That a second sampled run agreed is the evidence that more runs come and that they look alike.

**How hot is hot enough goes by the script's length.** A question costs 15 million instructions and 3,900 more for each byte of the script, whatever comes of it, and of one step machine code saves 300 at the most ([research/cost-model.md](../research/cost-model.md), "What a question costs"). So where sixteen runs of all that a function's samples could save do not reach what the question costs, the answer is no whatever the compiler finds, and nobody asks. For a script of up to 75 kB that floor is the four samples that make a function warm; for one of a megabyte it is 64. As first built the floor was 16 samples for every script, set when each question hashed the compiler anew and cost 118 million before it compiled anything. It left out six of the 25 benchmark programs, whose hottest function takes 4 to 15 samples in a run (`csv`, `lists`, `regex-ish`, `richards`, `strings`, `words`) and which run 0.89 to 0.98 of their bytecode's instructions compiled.

### 3. A profile is judged once for a compiler, and tried three times at most

The header's `judged` is one word: a hash over what the compiler was handed, the path of its file, which file it is, this cig's version, and how far the look came. The run reads it with the profile it has open anyway.

- **A verdict** is written whatever it is: native code was kept, nothing paid, or the compiler cannot do it (it was built for another cig, it crashed, its answer does not hold).
- **A try is written before the compiler is started,** under the lock, and counted: one, two, three. A verdict takes its place. Where a try cannot be written, nothing is started. So a process that is killed every time, because the service manager or the container it ran in ends with the run, is started three times and not at every run; and `cig doctor` says that `cig cherry warm` does it while one waits.
- **What passes is no verdict:** a compiler that ran out of time, or could not be started for want of memory, processes, files or room. It leaves its try.
- **A profile that changes is judged again:** a new site, a hotter loop, a mark of a guess that lost. That a function settled is no change.
- **So is every profile when the compiler is replaced.** Its old entries are refused from that moment (decision 0007, point 12). Were `judged` a hash of the profile alone, no script would be warmed again until its own profile changed.
- **The same bytes are the same compiler.** What a run can afford to look at is a file's length and times, its mark. A home that two machines share, and a backup that makes links, give the same file another mark. So the record of the trusted compiler keeps the last four marks its bytes were seen under, and a judging names the compiler and not the mark.

### 4. A compiler nobody asked for is started only from cig's own places

`cig cherry warm` looks on `PATH` and then in cig's own places, and a person typed it. A process nobody asked for does not look on `PATH`:

1. The compiler this cig trusts, at its path: the very one a person warmed with. A newer file at that path is taken only where the path is one of cig's own places, below: there the installer put it. Anywhere else a person warms with it once more, since what changes a file in a checkout is a `git pull`.
2. Where none is trusted yet, or where nothing lies at its path any more: beside the running `cig`, then in `$CIGSCRIPT_HOME/bin`, then in `~/.cigscript/bin`, where the installer puts it. A variable that is empty or relative names no place: it would name the folder the run was started in.
3. Never one that only a folder on `PATH` names. A checkout with a `bin` folder of its own would otherwise have its `cig-cherry` started, trusted and its answer signed, by running any script that is warm.

**And only where nobody else could have put it there.** The file and the folder it lies in belong to this user or to root, and neither can be written by anyone else, as far as one `stat` of each tells. Without this, whoever can write the place a person once warmed from would have a program of theirs started by the next run of any settled script, silently and with that person's rights: until now a replaced compiler ran only when somebody typed `cig cherry warm`. A group may write only where it is the process's own, which is the private group many systems give each user. A link is followed first: the file it ends at, that file's folder and the link's own are all held to this, and what is started is the file that was looked at. Folders further up the path are not asked about, and neither is who else is in that group. A compiler passed over for this is one line of `cig doctor`.

**A launcher is asked again when `cig` changes.** What an installer puts in `bin` may be a small program that never changes and starts the compiler that belongs to this `cig`. An update then replaces `cig` and the compiler and leaves that file and its mark as they were, and what the trust record keeps of it is what it said to the cig before this one. So in one of cig's own places a kept answer never refuses a compiler: where it names another cig, the file is hashed and asked once more, 115 million instructions, and the trust goes to what it is now. A compiler that an update of `cig` did leave behind says the same again and has its verdict. Anywhere else the kept answer does refuse, and starts nothing.

It moves the trust to another path only where nothing is left at the first one (amended on 30 December 2026). Until then it never did. So a home stayed without a compiler for good once somebody had put `cig` into another folder, and said "no compiler is there" with one right beside it. That kept nobody safe: a home that never trusted any starts the very same one. And a compiler whose `--versions` has no line `auto 1` does not know the question, and is judged as one that had nothing to give.

### 5. The process gives way

It takes the lowest priority a user's process can have before it reads anything (`nice` 19, and on Linux the idle class; on macOS the background state, [decision 0024](0024-native-code-on-windows-and-macos.md), section 5; on Windows the idle priority class, section 8 there), and `cig-cherry` inherits it. (One that somebody waits for, under `warm = wait`, keeps its own.) One runs at a time in a home, by a lock that is tried and not waited for. On a machine with one free CPU the script's next run goes first. The lowering's child does the same (#290). One that a run asks while it goes on has an ordinary priority until that run is over (since 30 December 2026: [decision 0015](0015-native-code-comes-while-the-script-runs.md), section 3).

The run that started it gives it the idle class too, by its process id, as soon as it has started it. A process is loaded and started before it can give way itself, and the exit of the run waited for that: a 500-line script's second run took 1.24 of the tree-walker's time with a CPU free, and 1.05 with this call (1.37 and 1.29 with one CPU for both; medians of 101 rounds). It is not set between `fork` and `exec`, where it would hold from the first instruction: that needs a closure handed to the starter, which every start of every `cig` pays for ([`limit_cpu`](../../src/cli/run.rs) has the count). What is left on one CPU is 0.6 ms, once for each text of a script over 4 KiB.

It holds on to nothing: the first thing it does is close every descriptor above the three standard ones, which it had from whoever started the run. A job under `flock` would otherwise keep its lock for as long as a compiler works. (On Windows it closes the handles of the run's own three streams, which is what it is known to have been handed: decision 0024, section 8.) And the compiler is given its limit in CPU time, by the kernel: an idle process on a busy machine may wait minutes for a second of work, and that is no failure; and a compiler whose `cig` was killed still ends.

### 6. What pays

`cig-cherry entries --auto --profile N` compiles a function when what a run saves of it is over what every run pays to carry it, with the model's error as the margin, and answers an empty section when the script's sum does not pay for the compile within sixteen runs:

- a function: `S > (1 + E) x L`
- the script: `16 x (sum of S - sum of L) > (1 + E) x C`

`S` is the turns of its loops, from the samples at their `steps` instructions, times what the plan says a turn saves; `L` is 1.6 instructions for each byte of its machine code; `C` is the process, the compile and the write; and `E` is how far a prediction may be over what is counted (0.57 when this was decided, of the error either way; 0.19 since 2026-12-23, of predictions that are too high). A bucket of samples counts as its lower edge. cig-compile's decision 0010 has the figures, where each was measured, and what they do not cover: a site whose guess misses has no term, so some savings are predicted far too high.

Sixteen runs is a choice and not a measurement. A warm is done once for a script's text, at a priority nothing else feels. At four runs, three of the 25 compute programs stayed on their bytecode that gain 5 to 10% (they pay after 6, 7 and 13); at sixteen the thirteen commands of a 20,992-line script, two of which ran slower with everything compiled, still get nothing.

`--auto` leaves functions out; the body of one it keeps is the body `cig cherry warm` makes of it.

### 7. One entry a module, and the last answer that has code is it

`cig cherry warm` compiles what the plan picks, with no rule of volume: whoever types it may know of runs to come that no profile does. It judges the kept profile, also where it was told to use another or none, so this process does not look at the script again until the profile or the compiler changes.

Then an answer that has code takes the place of the entry that is there, whoever made it. It has to: a build that learned from a loss, or that holds a function that turned hot only later, is worth nothing beside the build it corrects. An answer with none removes nothing, because a person may have warmed the script for runs no profile shows, but in one case: the profile holds marks of what this compiler's entry lost, and nothing of it pays any more.

### 8. It can be turned off, and it can be asked

- **`cig config warm on|off`,** and `CIG_WARM` where the file does not set it. Off, nothing is asked and nothing started; what is kept is used as before, unless the script's runs were slower with it (decision 0012). For one run, whatever the file says, `CIG_NATIVE=0` runs the script on its bytecode and asks for nothing.
- **What is still to be built for the second:** `cig cherry why <script>`, which has the compiler say what it makes of the profile now and keeps nothing, and `cig run --explain-tiers`, which says after the run which engine ran it, what native code it had, and where its warm functions ran. Until then `cig doctor` has the last failure, and `cig runs <id>` the engine.

## What stays exact

- **Rule 3** (the step budget is exact) and **rule 5** (every engine behaves identically). The process runs nothing of the script. The run that asks has ended its work.
- **Rule 8** (no memory is both writable and executable) and **rule 9** (`unsafe` in the audited crate). The priority is set by two system calls of the process on itself.
- **Rule 10** (`cig` never links a compiler). It starts one, as `warm` does.
- **No script's text or profile goes anywhere but to a program on this machine,** over a pipe, as with `warm`.

## What it costs

- **A run that does not ask:** nothing.
- **The run that asks:** one comparison of two profiles it holds, at most four `stat`s, a few hashes and one process: under 60,000 instructions of its own, and 0.1 to 0.2 million with the kernel's for starting a process, once for a profile and a compiler.
- **A later run of a script that is judged:** about 13,000 instructions of its own, and 0.04 to 0.07 million with the kernel's, to see that it is.
- **The process:** the question's cost above, at the lowest priority, and what the compiler takes for the code it keeps. The first question on a machine also hashes the compiler, 115 million instructions for its 19 MB, and once more after each update of it or of `cig`.
- **Two versions of `cig` in one home, used in turn** (a project pinned to an older one beside a newer one): one compiler is trusted at a time and an entry's file is one for both, so each run of a hot script in the one after a run in the other asks again and compiles again. Their output is right and nobody waits for it, but it is work for nothing. A home used by one version at a time pays none of it.

## Weighed and not taken

- **Compiling in the run.** `cig` would have to link a compiler, and the median compile is longer than the median run. (Built since, without a compiler in `cig`, for the runs that are longer: [decision 0015](0015-native-code-comes-while-the-script-runs.md).)
- **A daemon that warms.** A second program to install, start, watch and trust, for work that comes at the end of a run anyway.
- **Warming at the first run with a warm function.** Its profile is one run's, and may be half of what the script does. Decision 0003 says what a first recording misses. (A run that has taken as long as the question will asks all the same, for itself: decision 0015.)
- **Leaving the cost rule to `cig`.** Two programs would hold one table and disagree the day one of them is updated.
- **Trusting the first `cig-cherry` on `PATH`,** as `warm` does. See section 4.
- **Asking again after a failure, some runs later.** It needs a count, so a write at every run. The three tries of section 3 are written by the process and not by the run.
- **An attempt at every run until one succeeds.** Where the process can never finish, a script would start one for ever.

## What would change it

- **Measured time against the model's count.** It was measured, and [decision 0012](0012-a-scripts-runs-decide-its-path.md) has a script's own runs decide whether its native code is used.
- **A function over its runs, not in one:** a script none of whose functions takes four samples in a run, and that runs thousands of times a day. It keeps no profile, so it stays on its bytecode for good. `deltablue` of the 25 benchmark programs is one: 58,591 steps, 3.6 samples, and machine code would take 60% off its bytecode's instructions.
- **Compiled programs.** They take no sample (decision 0004, section 3) and so learn nothing where they run.
