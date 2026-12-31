<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0015: Native code comes while the script runs

- Status: accepted
- Date: 2026-12-24
- Amends: 0009 (section 2: a run may ask before its profile has settled), 0012 (section 1: a run that was on both paths is no sample, and a build with no run on the bytecode to be held to gets one)
- Issues: otmof-ops/cig-script#256 ("In-process JIT"), otmof-ops/cig-script#279 (S4), otmof-ops/cig-script#339 (step 4b)
- Research: [cost-model.md](../research/cost-model.md) (what a compile costs beside what it saves, and when it pays to ask), [exits-and-demotion.md](../research/exits-and-demotion.md) (what a guess that fails costs), and the measurements named in the text: both designs built, the time to native code, and where a warmed run still spends its cycles

## Context

A script's runs warm it (decision 0009): the first keeps what it saw, a later one that agrees starts the compiler as it ends, and the run after that has the native code. A script that is run a hundred times a day hardly notices the first three. A game that is played for an hour, a server that runs for a month, or a computation that is started once never gets past them.

#256 asks for native code in the run that is running, and for the way there to be found by building it both ways:

- **(A)** the code generator linked into `cig`, compiling on a thread of the run;
- **(B)** a process of its own that starts `cig-cherry`, as the end of a run does today.

The parts that a frame needs to go from bytecode to native code in the middle of a loop were there: a frame's registers lie in the same place for both (decision 0013), and native code has ways in at its loops' heads (cig-compile's decision 0008).

## What was built and measured

Both, and two shapes between them that the first numbers suggested: **(B1)** the run starts `cig-cherry` itself and keeps the answer, one process and not two; **(C)** the generator linked into `cig`, but run as a process. Static release builds, first runs in empty homes that know their compiler, on performance cores of an Intel Core Ultra 7 255H with nothing else running; 31 runs each, taken in turns.

| | A, a thread | B, `cig` starts `cig-cherry` | B1, `cig-cherry` alone | C, `cig` alone |
|---|---:|---:|---:|---:|
| from the question to native code running, seven programs | 2.7 to 11.4 ms | 5.1 to 15.8 | 3.7 to 14.2 | 4.3 to 14.4 |
| a frame of a game loop, 99th percentile (450 µs on bytecode) | 377 µs | 392 | 394 | 401 |
| its longest frame, in the median run (686 µs) | 609 µs | 631 | 600 | 636 |
| memory at the peak, everything together | 24 to 39 MB | 23 to 42 | 23 to 44 | 21 to 40 |
| of it in the run itself | all | 2 to 4 | 2 to 4 | 2 to 4 |
| `cig` gets longer by | 1.66 MB (8.8%) | 0 | 0 | 1.66 MB |
| each start of `cig` gets longer by | 9 µs (1.7%) | 0 | 0 | 9 µs |

What a compiler that goes wrong costs the run that asked it:

| the compiler | A | B, B1, C |
|---|---|---|
| panics | the compile | the compile |
| never ends | the compile, and a processor until the run ends | the compile |
| aborts | **the run** | the compile |
| overflows its stack | **the run** | the compile |
| eats the memory there is | **the run** | the compile (and see section 5: in a container it could be the run) |

## The decision

### 1. A process of its own (B)

A thread is 2.4 to 4.4 ms faster to the code. That is won once: the code is kept, and every later run starts with it. The 9 µs are paid by every run of every script, and so is the memory of a generator most runs never use. And three of the five ways a compiler can fail take the script with them, which #256 rules out.

B1 wins back 1.1 to 1.6 ms of that. But where the run ends before the answer, there is nobody left to check it and keep it. With B the process goes on without the run, and what it keeps is the next run's. With B1 a script that runs for 15 ms would ask in three runs and never have anything.

So the run does while it runs what it did at its end: it starts `cig cherry __warm`, and everything decision 0009 settled about that process holds: who may be started, one at a time, three tries, the checks, the lowest priority.

### 2. A run asks when it has taken as long as the question will

A question takes 30 million cycles, and 1,500 more for each byte of the script; it was counted for scripts of 350 bytes to 370 kB. A step of bytecode takes 41 to 61. So a run asks after

    (30,000,000 + 1,500 x bytes) / (16,381 x 50) samples

which is 40 samples of 16,381 steps for a script of 2 kB, 7 ms into its run, and 1,900 for one of a megabyte. How much longer a run will go on nobody knows. This way a question never doubles what a run costs, whenever the run ends; and a run that goes on for as long again has its answer for most of that time.

**With a processor to spare it's 225,000 steps for any script** (amended on 30 and 31 December 2026), some three milliseconds. What a question takes is that other processor's time. So the formula stands only where the run pays for the compile itself (section 3), and here it's a measured number. Whole first runs on one machine with four processors, in homes that know their compiler, 18 of each in turns (31 December 2026; geometric means against the build before, which asked after 590,000 steps; [the rows and the tools](../research/data/first-runs/README.md)):

| asks after | five everyday scripts, long and short | the twelve ports | 15 programs of `bench/compute` |
|---|---:|---:|---:|
| 73,000 steps | 0.98 | 0.99 | 0.96 |
| 150,000 | 0.98 | 0.98 | 0.96 |
| **225,000** | **0.99** | **0.96** | **0.94** |
| 300,000 | 1.00 | 0.97 | 0.95 |
| 590,000 | 1.03 | 1.01 | 0.98 |

- **Too soon costs a round trip.** A compiler weighs what has run so far. After 73,000 or 150,000 steps some scripts haven't done enough to pay for the compile of what's hot in them: the answer is no, and the next question comes later than one that had waited. Towers takes 1.50 then, `nbody` 1.27 to 1.38 and Json 1.27. After 225,000 none of the 37 programs takes more than 1.18.
- **What gains most is a script that lasts:** `spectral` takes 0.75 of the time, `sieve` 0.78, Json 0.84, the longer ones of the everyday scripts 0.85 to 0.97.
- **What loses is a script that ends just after it asked:** a log of 19 ms takes 22, and eight others 3 to 8% more. Its next run starts with the answer.
- **The clock has no say in it.** A step that asks a builtin for much takes ten times as long as another, so a script that puts texts together asks later by the clock. It was tried, to ask by either, whichever came first. It won nothing over the steps alone. And where the start of the process counted in it, some runs asked at their very first sample, with nothing recorded: Bounce took 1.5 of the time.

**It knows more by then:** a run's first samples lie eight times as close together (record 0004), so that its first question names nearly all that is hot, and not one loop or two.

A run that ends before is what it was: it keeps its profile, and the second that agrees asks (decision 0009).

**It asks about what it has seen so far.** That is one run's profile, and may be half of what the script does. Decision 0009 would not compile from that at the end of a run, because the next run could wait. Here the run itself is what waits, and each guess is under a test in any case.

**It says what it is in.** A compiler gives a function no body where every call of it goes to a typed entry, since nothing would enter one. But the frame that is in such a function's loop makes no call any more: with an entry alone it stayed on its bytecode to the loop's end, for ever in a script that has one loop. So the question names the functions the run has a frame of (`--running`), and the compiler gives each of them a way in at every loop's head. It is told so only where it says that it takes that (`running 1` in its `--versions`). The first run of a loop of 60 million turns in a function called once takes 213 ms, where it took 628; with its code from the start it takes 204.

**It asks again** when it has run as much bytecode again as it had by the last question, and only where there is something new (or where nothing came of that one): a function without native code that turned warm or hotter, a place or a type it had not seen, a guess that lost. That is how code follows a program whose work changes. A run takes eight builds at the most. One that started with kept native code asks when it has run sixteen times as much on its bytecode, since what it has was asked for by the runs before it.

**The first few come one after another** (amended on 30 December 2026). A run asks first about what was hot in its first milliseconds, and much of the rest turns warm while that is compiled. But a run that has machine code for its hottest functions takes few samples of bytecode, so "as much again" could be the rest of it: Json asked once, had ten functions, and went on without the others to its end. So with a processor to spare it asks at the sample after an answer if there's something new, and looks again soon if there isn't, until it has had three builds. The five after them come as the bytecode doubles, so that a run whose work changes much later has some left.

Whole first runs with six fast processors, in homes that know their compiler and never saw the script, before and with this (30 December 2026, 7 each, in turns, builds as they ship, the same compiler on both sides: one that makes several functions at a time where `cig` tells it to):

| Are We Fast Yet | before | now | |
|---|---:|---:|---:|
| CD | 924 ms | 639 ms | 0.69 |
| List | 189 | 143 | 0.76 |
| Json | 372 | 348 | 0.93 |
| Towers | 140 | 130 | 0.93 |
| NBody | 94 | 90 | 0.95 |
| Havlak | 1,830 | 1,756 | 0.96 |
| Permute, Queens, Storage, Bounce | | | 0.96 to 0.98 |
| Mandelbrot, Sieve | | | 1.00, 1.03 |
| geometric mean of the twelve | | | 0.92 |
| 21 programs of `bench/compute`, over within 5 to 46 ms | | | 0.99 |

### 3. The run never waits

It gathers what it saw and starts a thread, which takes 0.2 ms, once a question. The thread writes the profile, starts the process, waits until that says that the entry is there, and finds, reads and checks it. At each of its samples, 16,381 steps apart, the run looks whether the thread has something for it. It takes the entry's tables at once, and the code of each function when a frame of that function first needs it.

**It has the answer as soon as that is whole** (added on 31 December 2026). The thread waited until the process was over, and that one until the compiler was. A compiler that has written its last byte has its memory to give back, which is half a millisecond of the kernel's work. Then the process kept the entry, read it back, judged the profile and ended. The run had its machine code 3.1 ms behind the last byte, and hardly any of that is anything to it. Now it's 1.1 ms. (The mean of seven everyday scripts at size 10, each by the lower quarter of eleven runs, with builds as they ship and other work on the machine.)

- **An answer says itself whether it's whole.** A section ends with a footer that counts all its parts. An answer that ends with one that adds up to the bytes that came is whole, and no beginning of one is. So a compiler that is ended in the middle of its writing has given none, as before.
- **No script can have its answer end early.** A script's own numbers stand in its machine code, so a long answer could hold bytes that look like a footer. But a footer names the module by the hash of all that's in it, those numbers among them, and an answer whose footer names another module isn't taken.
- **It's checked and kept at once,** and nothing is left out of that: its tables, the module it names, and whether the compiler's file is still the one that was started. With cig's seal on it it lies in the tin, and the process says so with one byte, through a pipe that is only for that. The byte is no authority. The thread finds the entry, reads it and checks its seal, as any run does.
- **How the compiler ended is looked at behind that.** One that fails after a whole answer has failed: `cig doctor` says so, and the profile is judged. The entry stays, since the run has it and it was right.
- **The next question waits for the process that gave the last answer,** where that is at its end still. One at a time asks in a home, and another would find it at work and give up. So it's told to wait for it, like the one that a run leaves at its end (section 5).
- **Only where a run goes on.** `cig cherry warm`, and the process that a run leaves at its end, wait until the compiler is over.

**The compiler is started sooner** (added on 31 December 2026). From the process's start to the compiler's 1.8 ms went by, and the run waits for those, too. Now it's 1.2. A third of it went into three things that said nothing new:

- **Its own line** was read by clap, which makes all commands of cig first: 0.4 ms. It's read by hand now, as a plain `cig run` is. A test holds both readers to one answer, for each line that a run writes.
- **The script** was parsed and checked: 0.25 ms for one of 1,400 bytes. But its module is found by its text, and a module is kept only for a text that this very cig has checked.
- **The memory that's left** was looked at twice within a millisecond.

**It says who it is without reading itself** (added on 1 January 2027). A home that trusts no compiler learns first which one it has. `cig` takes the hash of the compiler's file for that, and the compiler's answer to `--versions` had a hash of its own file as well, by which one behind a launcher is told from the launcher. That's 80 million instructions and 11 of the 13 ms that the answer took, for what `cig` was working out on another processor. Now `cig` says which file it has started, by its length and its times (`--versions --file`). A compiler that is this very file answers `image started`, and one behind a launcher hashes its file as before.

So the answer is there after 2 ms, and with it all that decides whether this compiler fits. The run's question goes out right then, and `cig`'s own hash goes on beside it. The hash is the name that the answer is kept under: whoever has it keeps the answer, and an answer that comes first waits for it. Nothing is guessed, no more goes on at a time than before, and there's one hash less to take.

First runs in homes where cig had never run, twelve programs and sizes of Are We Fast Yet's ports, 24 rounds by turns on two hosted machines with four processors each:

| time from start to end, after ÷ before | x86-64 | aarch64 |
|---|---:|---:|
| runs that last until machine code comes (six and four of the twelve, 25 to 147 ms) | 0.76 | 0.85 |
| runs that are over before | 0.92 | 0.99 |

With `strace` beside it the compiler's answer about itself took 30 and 46 ms, and takes 4 now. On the x86-64 machine two processors share a core, so there the short runs gain by the hash that nobody takes any more. An earlier session on a third machine came out alike: 0.78 and 0.98.

The process takes no word of the run's for any of it. Everything else is found out anew, as before.

From the question to the machine code these scripts take 19.5 ms where they took 22.0, and 15.4 of that is the compile.

**On one processor the process shares it** (added on 30 December 2026). The process gives way to everything (decision 0009): it runs where nobody else wants the processor. With one processor and a script that computes that is never, so the code came when the run was over, and a first run was as slow as with no compiler at all. A container with one processor, a small virtual machine and a benchmark that pins its programs to a core all had that cig.

- Where a run has one processor (the machine's, its affinity's or its container's share), the process it asks keeps an ordinary priority until the run is over. Then it goes to the lowest niceness, with all it started: nobody waits for it any more.
- **The run pays for the compile there, so it asks later:** when it has taken as long as the compile will, by what there is to compile. That's a million cycles for each instruction of bytecode in the functions that are warm by then; in thirteen scripts it was 0.4 to 3.3 million. The thirty million cycles of section 2 are too few for that. They were counted for two processes, a small script and a hot loop or two, and what is made of a hot function has grown since: 4 ms for a loop, 16 for `fannkuch`, 104 for Json of Are We Fast Yet. With a processor to spare the run doesn't pay, and it asks as early as before.
- **At the worst a run is half as long again,** where it ends just when the compile does. One that goes on for four times as long as that takes comes out ahead, and a shorter one never asks: it's what it was.
- **A script that sleeps keeps its frames.** Its text names `time.sleep_ms`: a game sleeps between two frames, the process gets its turns there, and it gives way as before. (Without that the longest frame of a run of the game was 1.27 times as long.)

First runs on one fast processor, in homes that never saw the script, before and with this (7 each, in turns, builds as they ship):

| | before | now | |
|---|---:|---:|---:|
| `fib(34)` | 552 ms | 88 ms | 0.16 |
| a sieve | 422 | 80 | 0.19 |
| 100 balls that bounce off walls | 238 | 64 | 0.27 |
| `trees` | 83 | 60 | 0.73 |
| `nbody` | 50 | 63 | 1.26 |
| `sieve` | 24 | 32 | 1.33 |
| 22 programs of `bench/compute`, the last three among them, geometric mean | | | 1.00 |

**On a busy machine it has its turn, too** (added on 30 December 2026). With several processors the process still gave way to everything, because one of them would be free for it. On a machine where each has something to compute, as a build server has, none ever is. The process was started, got no processor for as long as two and a half seconds, and the script went through all of that on its bytecode. So the process that a run waits for keeps an ordinary priority on any number of processors, until the run is over. The run doesn't ask later for it there: it isn't the run that pays.

First runs of seven programs in fresh homes, on four processors with four other programs computing on them, 17 rounds, and on six quiet ones, 45 rounds (medians, both builds in turns; the interval is 95%):

| | busy: before | now | | quiet |
|---|---:|---:|---:|---:|
| `matrix` | 1,003 ms | 218 ms | 0.22 | 0.97 |
| `graph` | 1,359 | 556 | 0.41 | 0.98 |
| `tokens` | 618 | 560 | 0.91 | 0.99 |
| `json` | 151 | 150 | 1.00 | 0.99 |
| `queens` | 56 | 59 | 1.05 | 1.02 |
| `towers` | 37 | 39 | 1.05 | 1.02 |
| `nbody` | 34 | 34 | 1.02 | 1.06 |
| geometric mean | | | 0.71 (0.65 to 0.74) | 1.00 (0.99 to 1.01) |

The three at the end are over in 15 to 60 ms, before the code could bring in much.

A machine doesn't have to be busy for it. On a desktop with a browser open, whose processes do a little all the time, 19 of 90 starts of three programs settled 1.7 to 12 times slower than the others: in 14 of them no machine code had come when the run was over, some 0.7 to 0.9 seconds after it had asked. With the change it's none of 90.

### 4. The frames go over at a sample

At a sample every frame stands at an instruction of the bytecode, with its registers in place and the step count exact. So going over is handing six vectors to the machine that enters native code, which goes on from the frame on top. It enters a body at the next call of a function that has one, or at the next loop's head there is a way in at. An error raised later passes every `try` the script has open, as it would have.

Code that was there before stays until the run ends, since a frame may be in it. Nothing is ever written over.

**A body is entered in the build it is of** (added on 30 December 2026). Between two places where a frame's body can be entered the VM has that body in hand. A build can come in between: in a function that a builtin like `map` calls back, or in one that the body itself has called. The VM then went on with the body of the earlier build and looked for its code in the new one. Mostly there was none in that place, and the run stopped with E900. Where there was some, the code would have been entered at the number of a place that the other build had made. So the body in hand has to be the very one that the present build has for its function, or it's looked for again. One of ten everyday programs came upon it. Of 605 random programs that go on for long enough eight did, and four of them printed something wrong and didn't stop. No suite had seen it: they had native code come to every script at any step, but once a run. cig-compile's has a second build come, too, now (`CIG_INTERNAL_NATIVE_AT=<n>:<steps>:<more>`).

### 5. The end of the run

- What the run found is kept, as before. It usually found more than it had asked about, since it ran on: the profile is then a new one, and a later run that agrees with it asks once more. So a long script is compiled twice in its first runs, in the background, and then no more.
- **What turned warm after its last question a run asks about once more, at its end** (31 December 2026). Until then the next runs went without that function's machine code until two of them agreed. A script with many short functions agrees late, since each run finds another one just warm. CD of Are We Fast Yet did after eight or nine runs. Its second run, from six new homes, took 1.34 to 1.37 of the compiled program's cycles. Now it's 1.01 to 1.22: what a first run knows of its functions hangs on where the samples fell.
  - **Once for a script's build:** only a run that began without native code does it, and only for what it didn't know when it last asked: a function that is warm now, a call that went into machine code all the time from a function that has none itself, or machine code that has lost since. NBody's first machine code came so soon that the run asked again before its loop had made 4,096 calls into it. The answer left the loop out, and the next two runs took 1.65 and 1.84 of the compiled program's cycles. A run whose profile agrees asks as before, and nothing more.
  - **It has all in it that took a sample.** A run looks for functions with four samples, since one with fewer is another one each time. But the native code came halfway through this run. What is hot in the next one from its beginning may have had two samples here, so the question at the end has each function that took one.
  - **A run that began with native code asks nothing more,** though it may be the first that can say who calls it from the bytecode (decision 0004, section 2). That's in the profile for when two runs agree. Tried and not taken: asked about at once, the compiles of a script's first five runs took 1.11 of the time over 47 programs, since each build moves such a call one function further out.
  - **Nobody waits for it.** The process is left behind like the one of any other question, and everything that keeps a run from asking keeps it from this: the `warm` setting, a compiler's verdict, a profile that can't be written, too little memory. From the last line of output to the end of the process it was 1.3 milliseconds without it and is 1.9 with it (medians of 200 starts each, in turns). Starting a process takes that.
  - **Where the process that the run asked with is at work still,** the new one waits for it to end, and then looks at the profile as the run left it. Two runs of one script that end together ask once: one process works at a time in a home, and a profile that has its verdict isn't asked about.
  - **Only behind a script that came to its own end.** One that was cut short, by an error, by `exit`, by Ctrl-C or another signal, starts nothing for what it found last. What it asked while it ran goes on.
  - **What it costs:** in the first five runs of 47 programs all compiles together take 1.04 times the processor time they took. CD's take three times as much and Towers' twice, and 41 programs have as many compiles as before.
- **Its time is no sample** of either path (decision 0012): it was on both.
- A script whose first run got its code this way has no run on the bytecode to hold the next ones to. They are held to parts of themselves for which their code was off, and short ones to how this run began, before its code came (decision 0012, section 1, amended on 30 December 2026). Until then the fifth run after it was on the bytecode for that.

**Where memory is short** (added on 30 December 2026). The table above says of a compiler that eats all the memory there is that it costs a run its compile. In a container that wasn't so. The container has a limit for all of its processes together, and when they reach it the kernel ends the largest one, which can be the run: Bounce and Json of Are We Fast Yet ran in 16 and 32 MB with no compiler there, and with one they were ended in 32 and 128. So

- the process that a run leaves to ask, and the compiler it starts, are **the first that the kernel ends** (`oom_score_adj` 1000, which anybody may ask for): the run goes on by its bytecode;
- it looks **how much is left** before it asks: the least of what the machine has available and what each control group it's in may still take. With less than 256 MB the compiler makes one function at a time. With less than 16 it isn't asked, and no try is counted. (A question takes 9 to 57 MB. One that turns out to need more than there is costs the compiler, and the run goes on.)
- where a container ends **all** of its processes when it's full (`memory.oom.group`, which Kubernetes sets), 128 MB have to be left.

A person who types `cig cherry warm` waits for the answer: nothing goes first there, and only the number of functions at a time follows the memory.

### 6. It can be seen, and turned off

`cig run --explain-tiers` says that the code came while the script ran, after how many steps the run asked and from which step it had it; `--json` has every question. `cig runs <id>` names what made the code. `cig config warm off` turns off all that cig starts by itself, this among it, and `CIG_NATIVE=0` does for one run.

## What it brings

First runs, in homes that never saw the script, on the build with the change against the one before it (31 each, taken in turns, on six performance cores with nothing else running):

| | before | after | |
|---|---:|---:|---:|
| `unseen`, one matrix product | 86.3 ms | 33.8 ms | 0.39 |
| `richards` | 32.8 | 19.7 | 0.60 |
| `mandel` | 18.4 | 11.9 | 0.65 |
| `game`, 1,500 frames without a pause | 506 | 341 | 0.67 |
| `fannkuch` | 21.9 | 17.1 | 0.78 |
| `nbody` | 35.4 | 28.4 | 0.80 |
| `shifts`, whose hot function changes half-way | 223 | 186 | 0.83 |
| `sieve` | 15.8 | 14.7 | 0.93 |
| `loop`, which ends just after it asked | 3.8 | 4.0 | 1.05 |

`server`, `spectral`, `words`, `fib`, `strbuild` and four of cig-compile's programs are the same: they end before a question pays, or the compiler has nothing for them. (Since decisions 0018 and 0019 it has something for `spectral`.)

**No frame suffers.** Of the game loop at its own pace, 7,188 frames each: the 99th percentile of a run goes from 456 to 390 µs (p = 0.006), and its longest frame is as long as before (570 and 648 µs, p = 0.49). With everything on one processor it is 460 to 391, and 714 and 694. That is #256's budget: the 99th percentile may not be slower with the JIT than without.

## What stays exact

- **Rule 5** (every engine behaves identically). A run that went over prints, writes, burns and fails as the tree-walker does, and stops at the same step of a budget. In cig's own tests native code comes to every script at its first, second, fifth and sixth sample, with a sample at each step and at every third, and in five styles of body. cig-compile's differential suite has real machine code come at a loop's every turn ([`CIG_INTERNAL_NATIVE_AT`](../../src/cli/run.rs)).
- **Rule 8** (no memory is both writable and executable): the code comes the way a kept entry's always does.
- **Rule 9** (`unsafe` in the audited crate): nothing here is.
- **Rule 10** (`cig` never links a compiler).

## What it costs

- **A run that never asks**: 200 machine instructions at its start, a comparison each 16,381 steps, and two instructions for each call a builtin makes of a function.
- **The run that asks**: 0.2 ms, all told, where it ends at once.
- **`cig`** is 47 kB longer.

## Weighed and not taken

- **The question before it's known who answers.** (Built and measured on 31 December 2026.) A home that trusts no compiler learns first which one it has: it takes the hash of the compiler's file, and asks it what it was made from. The run's question could go beside those two, with its answer held back until they are over. In homes that are new, first runs of a tenth of a second and more came out 5 to 15 ms sooner on two machines with four processors each: 0.92 to 0.96 of the time over twelve ports. But a run that is over before any answer comes got slower by it, by 2 to 8 ms of 15 to 50, since what went on beside it shared its two cores. With less at a time it lost the same and gained less. (What was taken a day later asks as soon as the compiler has said who it is, which takes 2 ms now: section 3.) A home is new once, and most often where a machine is made for one job and runs a short script in it.
- **Asking at once,** when the first function is warm. It wins a few milliseconds in a run that goes on, and a script that ends sooner has paid for a compile it might never use.
- **Going by the clock.** Steps say how much bytecode there is to save; time spent waiting or in a builtin does not. (Tried again on 31 December 2026, for time in a builtin: section 2.)
- **Compiling the hottest function first and the others after it.** The plan compiles what pays by the profile, which this early is one function or two.
- **Leaving a frame where it is and entering native code at calls alone.** A script's main loop is entered once.

## What is still to come

- **Whether the code is faster is measured by later runs,** and a run that got a slower build kept it to its end. Since [decision 0017](0017-a-run-that-lasts-tries-its-native-code.md) a run that lasts measures it itself.
- **Which code a JIT can make.** Seven of the 25 benchmark programs stay on their bytecode even warmed, since the compiler takes none of their hot functions yet (otmof-ops/cig-compile#144, otmof-ops/cig-script#279, M8).
