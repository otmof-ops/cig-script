<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0004: warm functions and the kept profile

- Status: accepted
- Date: 2026-11-25
- Amended: 2026-12-22 (sections 4, 5, 6, 7, 10 and 11: where the kept profile lies, when it is read and written, when a function is settled, what was last judged, its bound and its sweep, from what sampling an ordinary run was counted to cost and to find, and from a review of the first build of it, otmof-ops/cig-script#339); 2026-12-23 (section 2: the steps native code counts lead to no sample; section 7: what `judged` is a hash of, record 0009)
- Issue: otmof-ops/cig-script#279, decision (c)

## Context

cig-cherry (#256) compiles what runs long. To tell a function that runs long from one that does not, the VM has to count something; to spend the count on a run worth compiling, the count must survive the process. Decision 0003 of this repository writes what a site saw; this record decides how a function is found warm and the shape of the profile the run keeps for the next.

What was measured, on 2026-11-25 on a development laptop:

- **M1** ran 116 scripts twice each on the VM and 14 cases of cigo. **Outside the compute set, 71 of 79 scripts (90%) finish in under 10 ms on the VM, with a median of 1.0 ms; the part of a run that executes the script is 2% of that median.** cigo's commands take 11.5 to 170 ms; `cigo --version` is 9.6 ms, of which **4.6 ms is loading the kept module** and 1.9 ms is the run itself. A first run on the VM pays the lowering once (277 ms for cigo's 20,992 lines).
- **M3** measured what counting on the fast loop costs: a flag tested at every arithmetic and comparison instruction and found off costs **2.4% at the geometric mean, 8.6% at the worst, in machine instructions** over 21 compute programs. Recording at every such site costs 4.4% and 18.1%.
- **M4** measured compile time: the median function compiles in 1.86 ms; cigo's 1,038 functions take 6.6 s and make 16.1 MB.
- **M6** measured warm start: the kept module turns cigo's 277 ms lowering into a 4.4 ms load. Native code loads at 0.84 ms a megabyte, all at the first call: with every function native `cigo --version` goes from 7.5 ms to 22.1 ms, and the plan's 30 functions add 0.93 ms for 0.29 MB.

What cig has today, checked:

- **The fast loop's `steps` arms count down.** The interpreter keeps, beside the count of steps, the number of steps the fast paths may still count before they must stop and ask (`left`): the distance to the budget's end, or `u64::MAX` when there is no budget. The two fast arms (`Op::STEPS`, and the `nop` that counts a pair of `steps` in one, both in `fast` in `src/vm/mod.rs`) subtract what they charge from it and fall back to the general path when it would pass zero: a subtraction and a branch, with a budget or without. That arrived with this record. Before it the arms tested for a budget and compared the count with `max_steps` when there was one, so a run with a budget (an ordinary `cig run` has one) paid for the comparison at every statement: measured on 2026-11-25, `fannkuch` took 5.5% more machine instructions with a budget than without, and now takes the same.
- **The general `Op::STEPS` arm** (in `step`, `src/vm/mod.rs`) runs `set_nest`, then the budget's logic against `max_steps`: the whole charge in one add if there is no budget or it holds all of it, otherwise step by step, so `E515` is raised by `tick` (`src/interp/mod.rs`) on the step that overspends.
- **Native code counts its own steps and the VM takes them into the run's count.** `budget_for` (`src/vm/native.rs`) gives native code the distance to `max_steps`; the generated code decrements `steps_left` in its context at each mark; the VM adds what was taken to the run's count where an entry returns (`Native::run`), in `absorb_ctx`, and after `enter_body` (`src/vm/mod.rs`). A budget that ran out anywhere but at the budget's end would be an error to the runtime: native code that leaves on its budget with steps left to spend is reported as "the step budget is not spent" (`src/vm/native.rs`).
- **The module cache** (`src/burn/modcache.rs`) writes an entry to a private temporary file and renames it, under a keyed-BLAKE3 MAC whose key is `module.key`, a random file in the keys directory made the first time an entry is stored. `key_for` hashes a domain tag, a digest of the build, `lower::VERSION`, `LEVEL` and the script's SHA-256; the digest of the build (`build()`, private) is made from cig's version and the running executable's size and modification time, so another executable computes a different one and finds no entry `cig` wrote. Its sweep (`sweep`, called by `cig tin gc`) lists only entries (a bare 64-hex name) and its own leftovers, and removes entries of another build, entries not loaded for 30 days, and leftovers older than an hour; a file by any other name is never listed and never removed.

## The decision

### 1. A function is found warm by a sample, taken where the countdown already ends

The countdown the fast arms keep runs to the lesser of two points: the budget's end, and the next **sample point**. When it would pass zero the fast arm falls back to the general arm, as it does at the budget's end today. The general arm runs the budget's own logic against `max_steps`, unchanged, and then, if the count has reached the sample point, takes one **sample**: it credits the function on top of the frame stack by one, and sets the next sample point to the count plus the quantum.

- **The path that takes no sample executes what it executes today:** the same subtraction and branch. Shown by counting machine instructions on the compute programs with sampling off and on, with a budget and without.
- **The quantum is a number of steps,** about 2^14, set by measuring a sample's cost. It is never a time: the same run on the same input takes the same samples, so a profile does not depend on how fast or how busy the machine was.
- **A run that takes no sample allocates nothing and opens no file.** The samples table (function index to count) is made at the first sample.
- **Whatever changes the budget or the count keeps the countdown true,** so a budget set or cleared in the middle of a run cannot leave the fast arms counting towards a stale point.
- **A function is warm** when a run has sampled it a few times (about four, set with the quantum). What happens then is record 0003's.

**The clock as built (2026-12-23).** The quantum is 16,381 steps, a prime just under 2^14, and four samples in one run make a function warm. A count of steps is sampled at the same statement by every loop whose length divides it, so the quantum is a prime: no loop shorter than the quantum divides it, and the same run still takes the same samples.

- **The countdown stops one step short of the sample point.** A fast arm leaves for the cold function when the steps it is to count are more than are left, which is the `steps` that would take the count past the stop. With the stop at the sample point itself, the `steps` that brings the count exactly to the point is still a fast one and the sample falls at the next: the samples would lie a quantum and a step apart, 16,382, which is even. One step short, the `steps` that reaches the point is the one that samples.
- **The interpreter keeps one point beside the budget's end,** and the countdown runs to the lesser of the two. The point is held at nothing left while a recording is open or asked for (record 0003, section 2) and is the sample's stop otherwise, so a recording neither loses the sample point nor moves it, and the functions that keep the countdown true read one field as they did.
- **The cold function,** after the budget's own logic, takes the sample when the count has reached the point: one count for the function on top of the machine's frames, one for the `steps` instruction itself (function and pc), and the next point a quantum on from the count. A sample that falls in another program's function, or with no frame, is counted and credited to none. A function a builtin calls back is sampled on the machine that calls it.
- **It is armed in one place,** where `cig run` starts a script's module on the VM, and only for a module the tin keeps: not by the interpreter's constructor, not for the tree-walker, a compiled program, a REPL, `cig __feedback`, a run `CIG_INTERNAL_FEEDBACK` records, a dry run, with the setting off, or with raised rights. (What a burn returns in a dry run stands in for an answer, so what such a run sees is not what the script's runs see.) When the script's own work has ended the point is let go, so a chain lit by name and a rollback's compensations are not sampled.
- **Counted on 2026-12-23,** in user instructions: a run that takes no sample executes under 100 instructions more with the setting on than with it off (33 as the median of 30 paired counts); the fast loops are the same machine code in the build with sampling and the build before it, function by function, but for 105 displacements (the interpreter's struct is 64 bytes longer); one sample costs a run 633 to 662 instructions (a loop that calls, a loop at the top level, a loop inside a called function), the way out of the fast loop and back into it included; a run with a warm function pays 39,000 to 44,000 instructions once for the read of its kept profile and the comparison at its end.

**Amended 31 December 2026: the first samples lie close together.** A run asks a compiler some milliseconds after it began (record 0015). 16,381 steps are a fifth of a millisecond in a script that computes, and two in one that puts texts together. So a question that came sooner would know of a few samples, and of one loop or two. What else is hot would come with a second one, a whole compile later. Now the first sample comes after 16,381 steps as before, the next 288 lie 2,039 steps apart, and from there on it's 16,381 again. Both are primes. (By themselves they change nothing: whole first runs of 37 programs take 1.00 of the time with them. They are there so that a question may come sooner, and it does since the same day.)

- **A sample counts for the steps before it,** in units of 2,039: one of the first ones counts one, and any other eight. The profile's head says 2,039, so what a compiler reads in it stands for as many steps as it did.
- **A function is warm when its samples count four.** Then a run looks at it (record 0003), and names it in a question that it asks while it runs.
- **A run that ends and has asked nothing keeps a profile only where a function's samples count 32:** 65,000 steps, as before. Most scripts have no such function, and a profile is a file to write, and to read in the next run.
- **All of it is still a number of steps.** The same run takes the same samples, however fast or busy the machine is.

### 2. Native code takes no sample

Native code is given the distance to the budget's end, as today, and never the distance to a sample point: it cannot tell the two apart, and the runtime treats a budget that ran out early as an error. So native code runs through sample points. The steps it counted arrive in bulk, and the next `steps` the interpreter runs finds the count past the sample point and takes **one** sample, for the function on top; the next point is set from the count, so a long stretch of native code is one sample and not a run of them. A stretch of native code is therefore under-sampled: a limit, stated. (Only a compiled program has native code today, and section 3 keeps those out; the limit will matter when code compiled from a profile runs under `cig run`.)

**Amended 2026-12-23.** It matters now, and one sample for a stretch was one too many. The interpreter's next `steps` is the caller's, so a loop that calls a compiled function looked as hot as that function is, up to a thousand times what it runs itself, and the next profile was judged on that. The steps native code counts lead to no sample: the point moves on by them (`Interp::sample_is_the_vms`), and a sample falls where a quantum of the VM's own steps ends. What runs as machine code is known to be compiled and is not looked for again.

**Amended 31 December 2026: what the steps say nothing of is counted.** Two kinds of code had no sample however hot they were, and stayed on the bytecode for good:

- **A function that counts no step.** `pack(p) => [p.city, p.name]` is one expression. As a sort key it is called 200,000 times in a run, and the count of steps stands still. Now each call that a builtin has the bytecode make counts as a step would. At each quantum of them the function takes a sample, at its first instruction, and a recording lasts as many calls as it lasts steps. The profile has the number of calls. Where the script calls such a function itself, the samples of its caller say how often, and a compiler reads it there.
- **A loop that only calls what is hot.** `for i in 0..20000 { advance(0.01) }` counts two steps a turn, and `advance` counts 167. So `advance` became machine code, and the loop had two samples and stayed bytecode. Each of its turns went into machine code from there, which takes some 850 instructions, and 220 where the function has a typed entry. Machine code calls machine code in thirty. Now the VM counts these calls, each at its own instruction. One that was made 4,096 times in a run is in the profile of the function that makes it, and the next build has that function too.

Neither costs much. A call of the first kind takes one comparison more, and they are added up once for all that a builtin makes in one go: `[1, 2, 3].map(f)` takes 1.01 of the instructions it took. The second is one addition beside 220 instructions or more.

### 3. Only `cig run` samples

A program `cigcompile build` made (stage `b` or stage `c`) takes no sample, makes no samples table and writes no profile. The profile of its script comes from `cig run` of the script.

### 4. Off by default until something reads the profile

Slice 1 of #279 builds sampling and the table behind a setting. With it off, the countdown runs to the budget's end and nothing else happens. The setting is turned on when the next slice gives the profile a reader; its name is decided where it is built.

**Amended 2026-12-22.** The reader is `cig cherry warm`, which compiles from the kept profile where there is one, so the setting is on by default. Its name is `profile`: `cig config profile on|off`, and `CIG_PROFILE` where the file does not set it. Off, no sample point is set and no profile is read or written, by a run or by `warm`.

### 5. The profile is one file a module, in a folder of its own under the tin

**Amended 2026-12-22.** As first written, the profile was kept where its module is kept and found by the module cache's key. That key takes in the size and the time of `cig`'s own executable (see "What cig has today"), and decision 0007 (point 1) names a native entry by the module's hash for that reason. Under the first naming a cig built again at the same version finds the entry and not the profile the entry was compiled from: it records again, writes again, and asks for a build that replaces a good entry.

The profile of a script is kept in a folder of its own under the tin (`tin/profiles/`), one file a module. Its name is made as a native entry's is (decision 0007, point 1), under a tag of its own, from the module's own hash and nothing else: whoever holds the module can compute it, and nothing of the running executable is in it. It is a file of its own, not a second entry of the module cache.

- **Its header carries the module's own hash,** so whoever holds a module can tell a profile is for it: function indices and pcs mean nothing for any other module. The module cache's key cannot serve for that, because it holds a digest of `cig`'s own build that no other executable can compute.
- **Another executable is handed the file by `cig`,** never asked to find it. `cigcompile build` with a profile takes it as a file among its inputs, in a canonical form `cig` exports, so a build's bytes depend on its inputs and not on a machine's run history. How it is exported is `otmof-ops/cig-compile`#33's to build.
- **A MAC over the whole file** (keyed BLAKE3: header and every record), under a key file of its own in the keys directory (`profile.key`), made the first time a profile is written, as `module.key` is for the module cache. Not derived from the tin's master key: a run that burns nothing never loads that key (decision 0002, section 4), and asking the OS keyring for it would cost a run more than the profile is worth. A profile whose MAC does not hold is no profile.
- **A file that cannot be read is no profile:** one that is cut short, longer than the bound of section 10, of another format, of another module, or under a MAC that does not hold. The run says nothing, and the next writer writes over it. With raised rights no profile is looked for and none is written, as no native entry is (decision 0007, point 8).

### 6. The profile is read when a function first turns warm

**Amended 2026-12-22, and built 2026-12-23.** As first written, the profile was read at the first sample of a run. A function that is sampled and never turns warm changes nothing (section 7), so a run with one to three samples in every function would open a file, read a key and compute a MAC to learn nothing it uses. Counted on 2026-12-22, at a quantum of 2^14: one or more samples in some function in 3 of M1's 79 everyday scripts, 20 of the 25 compute programs and 3 of cigo's 14 cases; four or more, which is a warm function, in 3, 17 and 2. So for 4 of those 118 scripts the read at the first sample would have found no warm function to ask about.

Not at start, and not at the first sample: once a run, when a function first turns warm. A run in which no function turns warm never opens the profile and pays nothing for its existence: 76 of those 79 everyday scripts take no sample at all. In cigo's thirteen commands run in rotation 200 times the read fell on 27 runs, every run of the two commands with a warm function after their first.

The one question the kept profile answers a run is whether a warm function is to be recorded. A function the profile says is **settled** is not: a whole run of it added nothing to what the profile held. So a script that is run again and again stops recording. (As first written, a function with any record in the profile was not recorded again; a first recording of 256 steps does not see all a function does, and the state that says so is the profile's, in its format 2.)

**Settled is a claim about one record, and the writer checks it.** A run that made every recording a function was due (record 0003, section 1) says it is settled. The write takes that only where the function's record, merged and bounded, has exactly the sites and the marks the file held when it was read again just before: then all the run saw of the function, its first window to its last, was there already. Where the write adds a site or a mark to the file, the function is written unsettled, whoever said otherwise, and the next run records it once more. The file may also hold another record than the one the run read: a second run wrote over it, the file was replaced, or the bound of section 10 took the function. The same comparison holds then, and it is what makes a lost write harmless: what one of two writers alone had found is found again, because nothing is settled over the narrower record the other left.

**Three things open a settled function again** (2026-12-23). Each is cheap to notice, and without them a function would keep what its first runs saw of it for good.

- **A place the profile has not seen warm.** Where a `steps` instruction of a settled function takes four samples in a run and the kept profile has fewer than four for it, the run is spending its time where no run before it did: another branch, a loop that was short until now. The function is recorded in that run as if it were not settled.
- **A run that goes further than any before it.** Where the function takes more samples than its kept bucket holds, the run is past the last window any run made: a loop that added integers for the first million turns may add floats after them. It is recorded at each doubling from there on, and at none before. A script whose input grows is looked at once for each doubling of its longest run, so 28 times at the most.
- **A mark** (decision 0008, section 7). A guess that failed says that the record it was made from is not all a function does. The write that adds a mark leaves the function unsettled, and the next run records it. Marks are finite, so this ends.

A run where the runs before it were pays one look for each of its places, at the fourth sample there, and one at each doubling of the function's samples.

**A function the profile has no room for is not recorded.** Where the kept profile is past three quarters of its bound and holds no record of a warm function, the run asks nothing of it: what it found would put another function out or be dropped again, on every run. A record longer than the quarter that is left, in a profile that is nearly so full, is still found and dropped by every run; that costs its recordings and writes nothing.

**A tin that cannot be written keeps no profile, and a run learns that once,** when a function first turns warm: a home that was filled and is then only read, as one baked into an image is, or a profiles' folder that is a link or is not this user's own. Such a run records nothing and takes no further sample. As first built it recorded four windows and failed one write, in every run. What only the write itself finds out (a full disk, something that is no key in the key's place) still costs each run its recordings, and `cig doctor` says it.

### 7. The profile is written at the end of a run only when the run changed it

**Amended 2026-12-22.** Changed means one of:

- a site was recorded in this run that the kept profile lacks, or saw a tag, a shape or a callee the kept site lacks;
- a function that turned warm in this run or an earlier one was sampled in this run to a higher power-of-two bucket than in any run before it;
- a `steps` instruction of such a function took samples in this run to a higher bucket than in any run before it;
- a whole run of a warm function added nothing to its record, which settles it; or
- native code left a mark the profile lacks (decision 0008, section 7): a resume point the runtime closed, a pc that took a window of leaves on a guess, a build of a function that lost.

What decides is one comparison: what the file would hold after the write, its bound and its settling included, with what the run read. So a function the profile has no room for is no change.

A function that was sampled but never turned warm is not in the profile and changes nothing. So a script that is run again and again settles: the writes stop when the profile has what its runs find. A run that is killed loses what it learned and nothing else.

**As built (2026-12-23).** The write is where a run's first-sighting mark is made: after the script's own work, its error and rollback, its record and its report. A run that ends in an error, in `exit`, or at its step budget passes there and keeps what it found; a run a trial hands to another cig, and one a signal kills, do not. A profile is kept only for a run whose module the tin keeps, and whose script is a plain file named by a path: a script read from standard input or through a descriptor is a text for one run, and leaves none. The marks of native code are written only from an entry that was built from the kept profile as the run read it, by the hash in the entry's header: a closed point of a build that had no guess says nothing of the build that has one.

Counted on 2026-12-23 with the build itself: in 200 runs of cigo's thirteen commands in rotation, 2 wrote, the tenth and the eleventh, and none of the 189 after; each of the 17 compute programs with a warm function wrote at its first run (its record) and at its second (the settling), and at none of runs 3 to 10. Against the setting off, the second run of a compute program executed at most 1.0097 times the instructions, but for two of the shortest, `loop` at 1.0132 and `richards` at 1.0178; the tenth run at most 1.0018. The second run pays for its recordings: `loop` made four, 1,024 steps on the general path at 1,070 machine instructions a step, where its fast loop takes 110. The comparison with what was kept and the write came to under 0.05 million instructions.

The writer reads the kept profile again just before it writes, merges what the run found into it, and writes nothing where that is what the file already holds. The merge is the same either way round (section 8), so this is safe; it shortens the time in which another run's write can be lost from the length of the run to the moment between the read and the rename. A write that is lost all the same is found again by a later run (section 6: nothing is settled over a record a write was lost from).

**What was last judged is in the header, as a hash.** Whoever decides what to compile records what it looked at: the hash of the bytes a compiler was handed of the profile. "Changed since it was judged" is then one comparison, of that hash with the hash of what the profile hands over now. The first form of this was a count of changes, and the count at which the profile was last judged; two writers that read one file both wrote the count plus one, so two contents could carry one number, and a judging of the first stood over the second. A run's write never sets the hash and never clears it. The judging is written by its own call, and only where the file, read again, still hands over those bytes.

**Amended 2026-12-23.** The hash takes in more than those bytes: which compiler was asked, the path of its file, this cig's version, and how far the look came (one try, two, three, or a verdict). A run asks a compiler by itself now (record [0009](0009-a-script-is-warmed-by-its-own-runs.md)), so the word has to say for whom the answer stands, and a look that is stopped each time has to come to an end. Which functions are settled is left out of what is hashed: that one more is says nothing new about what to compile.

A kept profile that was measured with another quantum, recording length or warm count does not merge with what a run found. The run's profile takes its place where it holds a function; a run that found none leaves the file as it is.

Counted on 2026-12-22 on the prototype, which had no settling: in 200 runs of cigo's thirteen commands in rotation, 2 wrote; of 250 runs of the 25 compute programs, ten each, 17 wrote, each the first run of a program with a warm function. Deciding by "the merged bytes are not the kept bytes" and deciding by the list above parted in no run.

### 8. What is kept for a function

- **The most samples a run took in it, as a power-of-two bucket.** A merge of two profiles is a maximum, so two runs merging in either order agree, and a run that does not write (because it took fewer samples than the kept maximum) loses nothing.
- **How often it ran an instruction that section 2 counts,** as such a bucket too: a call that went into machine code, and the first instruction of a function that counts no step.
- **Its recorded sites** as decision 0003 names them.
- **Nothing a script computed.** No value, no string, no map. Tags (see decision (i), record 0005), shapes, function indices and counts only.

### 9. Written whole, to a private temporary file, then renamed

As the module cache writes its entries (`src/burn/modcache.rs` 417 to 446). Two runs at once: the last to finish wins after merging what it read; a profile is a hint. Nothing is corrupted by a crash or a kill: either the old file stands or the new one does.

### 10. Bounded

**Amended 2026-12-22.** The profile holds the functions that turned warm in some run, with their records, and the functions a recording passed through (record 0003, section 4). The file is at most 32,768 bytes, its MAC with it, and the writer holds that by keeping what fits, hottest first: the functions by their buckets from the highest, the lowest index first among equals, each one that still fits beside those already kept. So the functions that were only reached go before any that was sampled, and a small function stays where a large one before it did not fit. A longer file is never read. The bound is in bytes and not in functions, because one shape of one site may hold keys of 4,096 bytes each.

**A function whose own record is longer than half the bound loses its longest sites** until it is not, the highest pc first among sites of one length. A field site repeats the keys of each shape it saw, so the top level of a script that reads wide records at many places can come to more than a file holds by itself: 45 sites over two shapes of 30 keys are about 38,000 bytes with keys of 12 bytes (a shape holds 32 keys at the most). Dropped whole, it would leave the profile without its hottest function, on every run, and nothing would ever settle. Cut, it is kept with the sites that fit, the same ones each time, and settles by the rule of section 6. As first amended, the writer dropped the coldest functions until the rest fit: one function longer than the bound then emptied the whole profile, and a function that did not fit took the colder ones behind it along.

32,768 is a choice, made against what was counted on 2026-12-22. The profiles that ten runs of each compute program left were 81 to 1,516 bytes (`nbody`: 2 functions, 71 sites), 130 at the median of the 17 that have one. The 200 runs of cigo's thirteen commands left 180 bytes: 1 function, 12 sites. At a quarter of the quantum, which was run as the harder case, cigo's came to 2,813 bytes: 39 functions and 211 sites, most of them reached by one recording that passed through them.

### 11. Removed with its module by the tin's sweep

**Amended 2026-12-22.** A profile is for one module. `cig tin gc` lists the profiles' folder after the module cache's own sweep and removes a profile when both hold: its module is no longer kept, and its own file has not been read or written for as long as a module is kept unloaded (30 days). A read moves the file's time forward as a module's load does: through the handle it was read by, once the file is a day old, so at most one call a day. While its module is kept a profile is not aged at all. `gc` also removes a file there that is no profile this cig reads, and a leftover of a write that did not finish once it is an hour old. `cig tin du` counts the profiles. A profile holds nothing a hop's compensation needs and no secret.

The module alone is not enough to go by. A module is kept under a key that takes in cig's own build, so the modules' sweep removes every module an earlier build kept, the moment cig is built or installed again and `gc` is run. A profile is named by the module's hash so that the new build finds it (section 5); a sweep that removed it with its module would take it away at exactly that moment, from every script not yet run again. With the file's own age beside the module, the profiles of a cig built again are there for the script's next run.

As first written the sweep also removed a profile "of another build". A profile is no build's. What a build can make stale in it is its marks, which are one compiler's (decision 0008, section 7), and the writer drops those of any compiler but the trusted one.

**A profile that cannot be kept is said by `cig doctor`,** as a module that cannot be kept is: a file in the profile key's place that is no key of the user's own, or a folder in the profiles' place that is not. Nothing else says it, because a profile that cannot be kept fails no run.

## What stays exact

- **Rule 3** (the step budget is exact). Native code is given the distance to `max_steps`, unchanged. The fast arms fall back no later than the budget's end, because the countdown never runs past it; the general arm then runs the unchanged budget logic against `max_steps`, and `E515` is raised by `tick` on the step that overspends, before any sample is looked at. A sample charges no step and changes no count.
- **Rule 5** (every engine behaves identically). A sample changes nothing a script can observe, and samples are taken by the count of steps, not by time. The differential suites hold with sampling on and off.
- **Rule 6** (deterministic cleanup; reference counting, no tracing collector). The samples table is dropped with the interpreter; the profile is a file.
- **Rule 7** (only verified bytecode runs, and its bytes never change). A profile holds counts and references by function index; the bytecode is not touched.
- **Rule 8** (no memory is both writable and executable). A profile is a plain data file; nothing is mapped executable.
- **Rule 9** (`unsafe` only in the one audited crate for the job). The sampler is in the VM (`src/vm/`), which forbids `unsafe`; the profile's reader and writer need none and add none.
- **Rule 10** (`cig` never links a compiler). The profile reader lives in `cig`; the compiler that reads it does not.

## What it costs

- **Nothing on the path that takes no sample:** the fast arms do what they do with sampling off.
- **A sample:** one trip through the general arm, a count and a new sample point, once a quantum.
- **Opening the profile when a function first turns warm,** once a run: a read and a MAC over a file that holds only warm functions and what their recordings passed through.
- **A write at the end, when something changed.** A run that already has what the kept profile holds pays nothing. M1's median script of 1.0 ms takes no sample at all; cigo's longest command (170 ms, M1) does.
- **Disk.** One file a module. The limit is enforced by the writer (section 10), and the sweep removes profiles with their modules.

## Weighed and not taken

- **A counter in the `steps` arms,** the usual hot counter: a load, an add and a store at every statement of every script, where M3 measured what far less costs. The arm already counts down to a point; the sample point is one more thing that point can be.
- **A sampler driven by a timer** (a signal, a thread). Not deterministic: the same run would give a different profile each time.
- **A flag in the fast loop that turns sampling on.** M3: a flag tested at every arithmetic and comparison instruction and found off costs 2.4% at the mean and 8.6% at the worst. The countdown carries the setting: with sampling off it runs to the budget's end.
- **A profile written at the end of every run.** M1: the median run is 1.0 ms and takes no sample; a file written by every run is a cost to exactly the runs that have nothing to say.
- **Sums of samples across runs.** Either a write at every sampled run (which section 7 avoids) or a count that silently caps, which a compiler reader cannot tell from a hot function.
- **A profile that says which module it is for by `cig`'s build digest,** as the module cache's key does. No other executable can compute that digest. The module's own hash says it to anyone.
- **A MAC under the tin's master key.** That key is loaded only by a run that burns; the module cache keeps a key file of its own for that reason, and the profile does the same.
- **Hit counts a site.** A write at every execution; hotness is a function's, from samples. (Calls that go from the bytecode into machine code have one since: section 2.)
- **Sampling under a compiled program.** A compiled program's profile is the profile from its `cig run`; samples under the program would be a second source and a second format cherry would have to merge.

## What would change it

- **A workload whose warm function does not reach the sample point** during its interesting run. The quantum falls, bounded by what a sample costs.
- **A compiled-program path that benefits from its own profile**, found by measurement. Then this record is extended; a compiled program's profile is still a file beside its module.
- **A sweep rule that moves a profile's lifetime off its module's**, if measurement finds a profile worth keeping past its module. None does today.

## What is not decided here

- **Record 0003** owns the recording, the observer and what a site records.
- **Decision (f)** (the native cache) owns the native entry's key, signature and refusal rules. The profile this record names is not keyed by a native entry.
- **Decision (d)** (exits for guesses) owns how a body is given up. A sample credits a function; a failure counts against a body.
- **Decision (policy)** owns what cherry may do on each profile. The profile this record names is on only where that decision allows.
- **How cherry runs** (decision (run)) owns who reads the profile file and when; this record says what the file is.
- **The values of the numbers.** The quantum and the number of samples that makes a function warm are this record's; W and the number of recordings a run are record 0003's. Each is set by measurement when its part is built.

## Done when

- [ ] The fast arms count down, and are at or under what they cost before, with a budget and without (counted).
- [x] With the setting on, the countdown runs to the lesser of the budget's end and the next sample point; the general `Op::STEPS` arm takes a sample after the budget's logic and sets the next point from the count; the samples table is made at the first sample. (`Interp::arm_samples` and `sample_stop` in `src/interp/mod.rs`; `steps_at_the_stop` in `src/vm/mod.rs`; `feedback::sample` in `src/vm/feedback.rs`; armed in `src/cli/run.rs`.)
- [x] Counted: with sampling on, a program's fast arms execute what they do with it off. (The five fast loops are the same instructions in the same order in both builds; the lines that differ, 105 of 29,857, each differ in one displacement.)
- [x] A profile is read once a run, when a function first turns warm, and a function it says is settled is not recorded again. It is written at the end only when the run changed it: read again and merged just before, whole, to a private temporary file, renamed, at most 32,768 bytes, under a MAC over the whole file keyed by its own key file. A function is written settled only by a write that adds no site and no mark to its record in the file. (The run's half: `feedback::warm` and `feedback::found` in `src/vm/feedback.rs`, and the end of `run_source_inner` in `src/cli/run.rs`. The file's half: `src/burn/profiles.rs`. Held by `tests/sampling.rs`.)
- [x] The hottest function of a script over wide records is kept, with the sites that fit, and settles. (`the_hottest_function_of_a_script_over_wide_records_is_kept_and_settles` in `src/burn/profiles.rs`.)
- [x] The profile is found by its module's hash: a cig built again at the same version reads the profile its runs kept before. (`name_of` in `src/burn/profiles.rs` takes the hash and nothing else; tried with two builds in one home, one file.)
- [x] An internal command prints a kept profile. (`cig __feedback --kept <script>`, hidden; `tests/feedback.rs`.)
- [x] The sweep removes a profile whose module is gone and that no run has read or written for 30 days, and leaves one whose module is kept, whatever its age, and one of a cig built again; `cig tin du` counts them. (`the_sweep_removes_a_profile_whose_module_is_gone_and_that_no_run_has_used_since` in `src/burn/profiles.rs`, and `tests/tin_native.rs`.)
- [x] The budget tests pass unchanged; the differential suites pass with sampling on and off. (`vm_stop` and `agree` in `src/vm/tests.rs` run every program of the suite sampled every 7 and every 61 steps as well, bare and through the driver in every style, at every step budget.)
