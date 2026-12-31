<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0008: Exits for guesses

- Status: accepted
- Date: 2026-12-20
- Amended: 2026-12-22 (section 7: where the profile's format 2 holds what a run keeps of a failed guess, otmof-ops/cig-script#339); 2026-12-23 (section 4: a pair of counts for each resume point, where a body had one; section 6: a run starts the compiler in one case, otmof-ops/cig-script#339)
- Issues: otmof-ops/cig-script#279 (decision (d)), otmof-ops/cig-script#256

## Context

cig-cherry (#256) compiles a function on the types the VM saw it use, each under a guard. Decision 0003 writes what a site saw, decision 0005 names the sets, and decision 0007 keeps a script's native code in the tin. Decisions 0003 (section 7), 0004 and 0005 (sections 3 and 4) each leave to this one what happens when a guess is wrong.

It is written as two records, because it governs code in two repositories. **This one is the runtime's half:** what a guess's leave is to the VM, what the VM has when it takes one, how leaves are counted and given up on, the mark that tells a guess's leave from any other, and what a run keeps of a guess that failed. **The generator's half is `otmof-ops/cig-compile`'s decision 0010:** which guesses are compiled from which observed sets, where a guess may leave, and how the compiler is handed a profile. Each cites the other for every fact on the other's side.

Measured:

- **How stable types and shapes are on real scripts** (2026-11-25, cigo's thirteen commands: 5,037 sites, 491,134 executions). Every arithmetic, index and method-call site saw one thing. 98.6% of comparison sites did, and 99.7% of call sites. 16% of field sites saw two shapes, and none saw three. Decision 0003's Context has the figures.
- **How often a guess fails when nothing was observed** (2026-11-25, #279). A guess of "a number" where nothing is proven failed 93 times in 1,000 of the steps the bodies counted on cigo (48,462 in 520,111, as measured again on 2026-12-20; the 1.4 a step first published counted only the steps a body counted at its return), and the give-up rule never fired, because it set a body's failures against the whole run's steps. #283 corrected the rule to the body's own steps.
- **What a warmed script gains today** (2026-12-04, decision 0007). `nbody` warmed executes 0.57 of its cold instructions, and enters a body 20,003 times.

What the code holds, checked against it:

- **A body comes back with one of three stops** (`Stop` in `crates/cig-native/src/loader.rs`): `At(pc)`, the bytecode goes on at this pc with the frame whole; `Raised(pc)`; and `Defect(pc)`, a register was not of its proven type. `Stop::from_bits` refuses any other kind.
- **The VM takes a stop in `enter_body_at`** (`src/vm/mod.rs`). It counts the steps the body took, sets the frame's loop nesting from the pc ([0018](0018-a-call-in-place-has-a-frame-when-somebody-looks.md), section 2), writes the frame's pc and hands the driver `BodyFlow::At`. The driver (`run_frame_code`) runs the bytecode from there, that instruction first, and enters the body again at the next resume point it reaches.
- **A failed operand test is not a stop.** Where the function has no captured cell, the instruction is one `quick` runs and the form's types are not proven, the body asks `quick` first, which runs the one instruction where the frame stands and is not counted. Otherwise, and where `quick` declines, the body asks `again`, which counts the failure through `BodyEntry::missed` and runs the one instruction. The body then goes on. It returns only where the instruction raised or the runtime took the frame back.
- **The give-up rule** (`src/vm/native.rs`). `counted` adds the steps a body's machine code counted to the body's own count. `missed(at)` looks at every 64th failure (`MISS_WINDOW`) and closes the resume point the body was entered at when the body counted under 1,024 steps of its own since the last look (64 times `STEPS_A_MISS`, which is 16). A section built with a body for every function (`Rule::Every`, a build for tests) is entered whatever its guesses do, and skips the count.
- **A stop `At` that did not come through `again` is counted where it carries the mark of a guess's leave** (section 5), and nowhere else. `enter_body_at` reads the mark and counts the leave through `BodyEntry::left`, which is `missed(at)`.
- **`again` reports its miss where a recording is open** (section 7), and writes nothing where none is. The observer (`observe` in `src/vm/feedback.rs`) is called from there (`feedback::missed`) and from a recording's own loop, and from nowhere else. A run that has no recordings pays one test for them at a miss.
- **The context's `flags`** (`crates/cig-native/src/context.rs`) is written by a typed entry on an exit, bit 0 alone, and by a body that leaves on a guess, bit 1 alone (`Context::LEFT_ON_A_GUESS`). A body's context is made new, with `flags` at zero, at each entry.
- **A function's body arrives once in a run** (`Native::bodies` in `src/vm/native.rs`: one cell a function, written once).

## The decision

### 1. There are two kinds of guess, and only one of them leaves

- **An operand guess** is a test at the instruction, on an operand that stays in the frame. The body takes the guessed type's path when the tag matches. On a miss it asks `again`, which counts the miss, reports it (section 7) and runs the one instruction. It does not ask `quick` first, as an operand test compiled with no profile does and goes on doing: `quick` neither counts nor reports, so a stale guess it answered would pay a call at every execution and be built the same again. The guess does not leave on the miss itself. The body returns only where the instruction raised or the runtime took the frame back (`again` giving the resume point up), and that stop carries no mark.
- **A held guess** keeps a register in a machine register, on the type it was observed to have, across instructions. It is the only guess that leaves the body.

Which of the two the generator compiles where is `otmof-ops/cig-compile`'s decision 0010, sections 1 and 2.

### 2. A held guess's leave is `Stop::At`, with the frame whole

A held guess that fails returns `Stop::At(pc)`: the way out every body already has. It leaves in two places only, at a landing before anything there ran, and just after the instruction whose result failed its guard (`otmof-ops/cig-compile`'s decision 0010, section 3). To the VM both are one thing: the bytecode goes on at `pc`. A leave on a fact the generator derived from a guess (the same decision, section 1) is that thing too: it carries the mark and is counted as any guess's leave is. `enter_body_at` writes the frame's pc, and the driver runs the bytecode from there, that instruction first, to the next resume point. So a leave at a resume point's own pc is not entered again at once, and a leave anywhere hands the bytecode everything up to the next resume point. In a body that holds a guess, the generator makes the first pc of every loop a resume point (the same section 3). So a leave inside a loop hands the bytecode at most the rest of the turn of the loop it left in, and a leave outside any loop (an entry landing, a function's code before its first loop) the code up to the next loop's first pc, or the rest of the call where no loop follows.

### 3. No snapshot: what the VM has when a guess leaves

#256 says a failed guard falls back to the VM "with the registers, the step count, the open tries and burns, and the journal's position rebuilt from a snapshot". There is no snapshot, because there is nothing to rebuild from one: a body runs on the frame the VM made (`otmof-ops/cig-compile`'s decision 0008, section 1). At a leave:

- **The registers** are in the frame. The body wrote back the ones whose current value it held in a machine register. It did not write the one that failed its guard, whose place keeps what the instruction left there (`otmof-ops/cig-compile`'s decision 0010, section 4).
- **The steps.** The body wrote its count to the context's `steps_left`. `enter_body_at` takes the difference from what it last gave, once, into the run's count and into the body's own (`counted`).
- **The loop nesting** is what the bytecode has at the stop's pc.
- **The pc** is the stop's, written to the frame.
- **The open tries, the burns and the journal** never left the VM. Their instructions are the VM's, run through the one kernel (`otmof-ops/cig-compile`'s decision 0008, sections 3 and 8).

**The rule that keeps `E515` exact** is the generator's to keep (`otmof-ops/cig-compile`'s decision 0010, section 4): a leave's pc is the guarded instruction or the one after it, never a `steps` whose mark the body already counted. The VM then counts each mark once, whoever ran it.

### 4. A leave is counted as a miss of its body

Today a landing whose guard fails at every turn would be entered at every turn, for the length of the run, with nothing counted. So:

- **Where `enter_body_at` takes a stop marked as a guess's leave** (section 5), it counts a miss through `missed(at)`, at the resume point the body was entered at, after the steps the body counted in that entry are counted at the same point. That is the count `again` makes, in the order `again` makes it.
- **The rule is the one #283 corrected:** own steps, never the run's. **Its state is a pair of counts for each resume point** (`misses` and `own`): the guesses that failed in the body entered there, and the steps its machine code counted entered there. A step is counted at the point the body was entered at, wherever the body stops. (Amended 2026-12-23. A body had one pair for all its points; below.)
- **The rule holds a rate, and closes on it.** It looks at every 64th miss of a point and closes that point where the body, entered there, missed more than once in 16 of its own steps since that point's last look. A look clears that point's two counts and no other point's.
- **A landing whose guard always fails counts no step.** It is closed at its first look, after 64 leaves, whatever the body counts entered at its other points; or at its second, after 128, where the body entered at that landing had counted 1,024 steps or more before the first. It is then not entered at every turn for the rest of the run, and the body's other points are.
- **A guess that fails no more than once in 16 of the steps its body counts, entered at the same point, is kept for the whole run.** The 16 steps are the ones the body counted in the entries made at that point: steps the interpreter counts in the rest of the turn do not reach them, and neither do steps the body counts entered at another point. For a guard that fails once a turn inside a loop whose turn counts 16 steps or more before the leave, the body entered there is judged to pay, and the leave is taken at every turn.
- **A build for tests is still entered whatever its guesses do** (`Rule::Every`), so such a build never closes a point.

This bound is needed as soon as a held guess exists. It is part of slice 3 of #279 and does not wait for slice 4.

**Why a pair for each resume point (amended 2026-12-23).** As first written, the rule kept one pair a body. A body with a loop that pays and a way in that fails was judged as one: the failing way's leaves were set against steps the loop counted, and the loop's own misses against a count the failing way filled. So the rule could keep the failing way in for the whole run, or close the loop's point. This record called that its weakness, pinned it with a test, and said a pair for each point would be taken on a measurement that showed it costing a healthy loop or keeping a failing landing. The measurement:

- **The study of give-up rules** ([exits-and-demotion.md](../research/exits-and-demotion.md); a prototype of 2026-12-22) found the case first: a function whose entry landing failed at every call, beside a loop of 21 steps a call, was entered and left at that landing 20,000 times in 20,000 calls under one pair a body (312 looks, each found the loop's steps), and a prototype with a pair a point closed it at its 64th leave. That function is not the evidence here. The generator of 2026-12-23 builds no landing at its entry: its body has one way in, nothing closes under either rule, and it executes the same under both but for the pair's cost at an entry (below). What the study's figure for it was is the study's, of its tree.
- **This change, as built** (2026-12-23; instructions in user mode on one core, the least of 5 runs, both builds static musl by rustc 1.99.1, each run printing what the tree-walker prints). A function of two loops, warmed from a profile of ints and called with a float: two ways into its body ahead of the second loop fail at every call, and the second loop counts 21 steps a call and needs no guess. Under one pair a body the first look closes one of the two; the other is then one failure in 21 steps of the loop's, and fails at every call of the run. The warmed function executes 4,127.89 instructions a call where the bytecode takes 4,075.39: **52.50 more than never having been compiled.** With a pair a point both failing points close, each at its own first look, and the loop goes on: 3,754.47 a call, **373.42 fewer, and 320.91 under the bytecode.** With a loop of 81 steps a call the one pair closes neither failing point (5,458.24 a call); the pairs close both (4,702.12): **756.12 fewer.**

**What the pair costs.** The VM finds the pair of the point it enters at once, where it makes the body's host, and the host holds it: counting a step is then what it was. Counted by function, a run of `nbody` as a compiled program (20,003 entries into a body) differs in `enter_body_at` alone: **7 instructions an entry** (4,080,620 to 4,220,641), 1.0002 of the whole run. A warmed script's entry is the second machine's copy of that function and pays 10 (a function entered once a call that misses nothing: 1,937.88 to 1,947.90 a call). Looking the pair up at each count instead costs 22 an entry on `nbody` and 12 on the warmed function, and is not what is built. Eight other compiled programs (`richards`, `deltablue`, `spectral`, `fannkuch`, `mandel`, `trees`, `strings`, `words`) execute between 0.9998 and 1.0000 of what they did. The fast loops are the same machine code but for displacements, and the cell a body is found in keeps its 144 bytes: the pairs are a table beside it, 16 bytes a resume point.

**What it does not do.** A guard that fails inside the loop that pays, no more than once in 16 of that loop's steps, is kept as before: the steps are that point's own. And a function keeps its body when its points close; whether a body should go with its last open point is counted again before it is decided ([exits-and-demotion.md](../research/exits-and-demotion.md)).

**An error counts as well, where it can come again in each turn (amended 2026-12-30).** One that a `try` of the function takes ends the body, which is entered again at the catch. One that a called function lets out costs more: the frame that machine code had left out is made, and both bodies are left. Neither is a guess of the body's. For a while only what `again` raised was counted, and a loop whose every turn called a function that divides by zero took 1.65 of what its bytecode takes, for as long as it ran. Now there is one rule. Whoever raised it, the body, the runtime for it, or a function that it called, in place or not: an error that ended the body is one failure at the point the body was entered at. A loop that reads past a list's end in each turn is the bytecode's after some 130 turns, and one that counts 16 steps for each such error keeps its machine code. An error of the body's own that no `try` of the function takes ends the call, and isn't counted: nobody enters the body again for it.

**A guess that fails where the bytecode raises has not failed (amended 2026-12-31).** A function that wants a list is handed null, and its caller catches the error: a program that looks through a few thousand rows and finds bad ones does that. The body can't tell null from any other kind without more code, so it leaves on its guess, and that was counted before anybody knew what would come of it. After 64 such calls the function had lost its way in, for the good rows as well, and the kept profile had a mark that says "no guess here". But the bytecode doesn't get further than the body did. So where it raises at the very instruction where the body left, and no `try` of the function takes the error, both counts are taken back: the resume point's and the place's. What `again` had counted is taken back in the same way. Whether an error is from there is known by three things: the function and its instruction, how many frames there are, and the steps the run has counted. (Whoever comes to an instruction a second time has passed the head of a loop or the start of a function, and that counts a step.)

Where the 64th failure is such an error the way closes on it all the same: that it raises is known when the way in is closed, and nothing opens it again. So 63 guesses that failed for good and one null close it, one early.

An error of a later instruction excuses nothing: the function went on with what the body had guessed wrong. And one that a `try` of the function takes, or that a called function lets out, is counted as said above. What `quick` raises at a method of null, a number or a text was taken for such a function's until now, by the instruction's kind alone. It is the instruction's own.

**With its last way in closed a function has no body any more (2026-12-30),** until another build comes. Before, the driver looked for the body each time it started again, and ran the loop that stops at ways in. That cost some 21 instructions for each step of such a function, and 55 for each error. A function that keeps one way open, for another loop, goes on in that loop.

### 5. The mark is a bit of the context's flags

The runtime has to tell a guess's leave from a body that stopped at a call, at a return or at anything it has no code for. Only the first is a miss.

- **A body that leaves on a guess sets one bit of the context's `flags` before it returns.** Bodies write nothing there today, and each entry starts with the field at zero. Which bit it is, is named in `cig-native`, where both sides read the context's layout.
- **No fourth kind of `Stop`, and no change to `INTERFACE`.** The context's layout stands, and the mark refuses no section and no entry that loads today. (Section 8's new field in the entry's header is another matter.)
- **A runtime that ignored the bit would still resume correctly.** The stop is `At(pc)` with the frame whole. Only the count would be missing.
- **A cig of an earlier release does not load code that sets it.** An entry is used only where the versions in its header are the reader's own, cig's among them (decision 0007, point 3), and `cig cherry warm` refuses a compiler built for another cig (`otmof-ops/cig-compile`'s decision 0009, point 3). A build of the same release from before the bit would run such code correctly and leave its leaves uncounted: the generator's version is recorded in the entry and is not compared at load (`Versions` in `crates/cig-native/src/cache.rs`). An entry of another build of the compiler is refused, by the compiler's bytes (decision 0007, point 12).

### 6. Nothing is compiled in a run

A function's body arrives once in a run, and `cig run` never starts the compiler (`otmof-ops/cig-compile`'s decision 0009, point 4). A new build is made only when someone runs `cig cherry warm` again. Inside a run, what a failing guess can cost is held to the rate the give-up rule of section 4 allows, and by nothing else: the guess is not compiled again wider, and no code is swapped in.

**Amended 2026-12-23.** A run starts the compiler in one case, after the script's own work and without waiting for it: its kept profile has settled, or changed since a compiler judged it, and holds a function hot enough to ask about (record [0009](0009-a-script-is-warmed-by-its-own-runs.md)). What comes back is for the next run. Nothing is compiled in a run, or swapped into one, as before.

### 7. What a run keeps of a guess that failed

- **`again` reports its miss to the observer.** Decision 0003 (section 7) says this is where the observer will write what the operands were, on the runtime's side. Where a recording is open, a site whose guess missed has its set widened by what it met. None is open where a body runs today: a recorded run attaches no native code (section 9). Where one does, the machine that carries the recording runs the bytecode and enters no body, so the report is reached only on a machine a builtin starts for a callback. A run that records nothing reports nothing. A miss of an operand guess made from a profile always reaches `again` (section 1) and is counted there. A stale site's set is widened when a recording observes the bytecode there, which sampling makes possible (the seventh box of "Done when"), and until then the give-up rule (section 4) holds what the guess costs in the run. A compiled program still records nothing (decision 0004, section 3): this is a warmed script's run.
- **A pc keeps a count of the leaves a held guess took there:** one byte, which stops at its largest value, in the function's record (`Seen` in `src/vm/feedback.rs` holds what a site saw, and no count today). It is kept at the pc the stop carries, because that is what the runtime knows: a landing's pc, or the pc after a guarded instruction. That is a pc of the bytecode, so it names the same place to the next build. It does not say which held register failed. There is no "generic" mark. A set is what it is (decision 0005, section 4). The count is built with the kept profile (the eighth box of "Done when"): the piece that counts a leave into the give-up rule (the fifth box) keeps no count by pc.
- **Across runs a count joins by maximum,** as decision 0004 (section 8) joins its buckets. Two runs at once agree whichever writes last, and a guess that fails once a run is not removed by the sum of many runs.
- **A function keeps the resume points the give-up rule closed,** each by its pc in the bytecode and not by its place in a build's table, which another build numbers otherwise.
- **Each of the three is a change** in the sense of decision 0004, section 7: a widened set, a count above the kept one, a closed point. A run that made one writes the profile at its end. A count at its largest value changes no more.
- **The next build reads them** (`otmof-ops/cig-compile`'s decision 0010, section 5): no register is held on a guess across a pc whose count reached a threshold, set by measurement when held guesses are built, and no guess is compiled in the code the body runs from a closed point to the next resume point, which is the region whose misses closed it.

What is kept is still tags, shapes, function indices and counts, and nothing a script computed (decision 0004, section 8). No helper is added to `cig-native` for any of it (decision 0003, section 7).

**Amended 2026-12-22: where format 2 of the profile holds these** (`crates/cig-native/src/profile.rs`, whose own comment is the layout). The kept file that carries them from one run to the next is decision 0004's (sections 5 to 11).

- **A site's wider set** is the site's record, as in format 1: the sets join by union.
- **The count of leaves at a pc** is a record of kind 6 at that pc, beside the pc's site or alone: one byte, 1 to 255, the leaves one run took there in windows of 64. Fewer than 64 in a run is no record (amended 2026-12-31: nor is fewer than one in ten thousand of the run's steps, see below), so the third bullet above is narrowed: a count that has not reached a window is no change and causes no write. Across runs the count joins by maximum, and 255 changes no more.
- **A closed resume point** is a record of kind 7 at the point's pc in the bytecode, which holds nothing more. Across runs the closed points join by union.
- **How often a function's build lost** is two bits of the function's state, 0 to 3, joined by maximum. It rises by one when a point of the function closed in a run whose entry was built from the profile as it then stood: the entry's header names the hash of what the compiler was handed (section 8), and the run compares that with the hash of the kept profile handed the same way.
- **Whose marks they are** is in the header: `maker`, the compiler as an entry of the native cache names it (decision 0007, point 12), and zeros where the profile holds no mark. The three kinds of mark say what one compiler's code did. A writer drops those of any compiler but the one this cig trusts, and a compiler is handed none but its own. Sets, shapes and buckets are of the bytecode and stay.
- **What the compiler is handed** is the profile without its maker's name and without the header's word for what was last judged. So the hash an entry records is of what the generator read, and two profiles a generator could not tell apart give the same hash. That same hash is what the header names as last judged (decision 0004, section 7): the profile has changed since a build was decided on where what it hands over now hashes otherwise.

Format 1 held none of this and is refused by its number.

**Amended 2026-12-31: leaves are a mark where they cost the run something** (otmof-ops/cig-script#388). A mark costs a build, and the next one asks in every turn what this one takes for granted. A leave costs 756 machine instructions, about what 80 steps in machine code do. So a pc at which a run left less than once in ten thousand steps gets no mark: that's less than a hundredth of the run. A parser that meets a null at the end of each text it reads left at five comparisons some 200 times a run, was compiled anew for each of them, and had half as much machine code again afterwards. A closed point is a mark in any run.

### 8. An entry says which profile it was built from

The header of an entry of the native cache records the hash of the profile its code was compiled from, and an entry built from no profile says so. This amends decision 0007, point 2, whose header has no such field today and no free byte: its fields fill it to the MAC (`crates/cig-native/src/cache.rs`). So the hash takes a new entry format. An entry of the format before it is a miss, as any refused entry is (decision 0007, point 8), and every warmed script is warmed again. `cig` writes the entry and signs it (decision 0007, point 4), so the hash is of the bytes `cig` handed the compiler. Where the field lies is written in that amendment with the change that builds it. The entry's name is not changed: a set is in a site's record, never in a cache entry's key (decision 0005, "What is not decided here").

### 9. Where a profile comes from, until sampled profiles exist

- **A file the user names to `cig cherry warm`,** exported from a run the user made: the whole-run recording the hidden command `cig __feedback` already makes, written out in the profile's canonical bytes. How the file is named on the command line is decided where it is built.
- **`cig` hands the profile to the compiler,** and the compiler opens no file. How it is handed is `otmof-ops/cig-compile`'s decision 0010, section 6.
- **`warm` itself still does not run the script** (`otmof-ops/cig-compile`'s decision 0009, point 6, stands). Whether `warm` may train by running the script is not decided here: a training run burns what the script burns.
- **Sampled profiles are the route that needs no one's run:** decision 0004's sample and kept profile, which are what is left of slice 1.
- **What an exported record cannot hold.** A run that `cig __feedback` records is given no native entry: the run looks for none (`src/cli/run.rs`). So its record is of the bytecode and holds no leave and no closed point. What a warmed run learns of its guesses reaches the next build through the kept profile of decision 0004. Until that is built, it reaches no build.

### 10. A site of a typed entry is not an exit for a guess

A typed entry runs a function whole, with no frame of the VM (decision 0007). It leaves at a site with an exit kind (`Site` and `Exit` in `crates/cig-native/src/format.rs`), and the VM raises there what the tree-walker raises (`Native::run` in `src/vm/native.rs`). That path only raises. A guess never uses it: a guess's leave needs a frame to go on in, and has one only in a body.

### 11. The blacklist and `E2383` stay where #256 put them

#256 gives a function that keeps falling back a blacklist and the note `E2383`, in its phase 5. Neither is built or changed here. This record's bounds are the give-up rule inside a run and the kept counts between builds.

## What stays exact

- **Rule 3** (the step budget is exact). The steps a body counted are taken once, where it returns. A leave's pc is never a `steps` the body already counted, so no mark is counted twice and none is skipped. A mark that would overspend the budget is not counted by native code: the body stops at it and the interpreter raises `E515` there, as today. Counting a miss charges no step. The budget tests pass unedited.
- **Rule 5** (every engine behaves identically). A guess that fails puts the frame back at an exact instruction with everything the bytecode reads in it, and the bytecode does there what it would have done. A wrong guess, a stale profile and a profile that lies change how fast a script runs and nothing a script can observe. The differential suites hold it.
- **Rule 6** (deterministic cleanup; reference counting, no tracing collector). A leave writes back only values held in machine registers, which own no memory. The register that failed is not written: its place in the frame keeps what the instruction left there, which may own memory, and the frame owns it as it owns every value (`otmof-ops/cig-compile`'s decision 0010, section 4). So a leave frees nothing and leaks nothing. The counts go with the function's record, and the profile is a file.
- **Rule 7** (only verified bytecode runs, and its bytes never change). A count is in the record beside the bytecode, a closed point is in the body's own table, and the profile is a file. No instruction is rewritten.
- **Rule 8** (no memory is both writable and executable). Nothing is compiled or changed in a run (section 6). A new build is a new entry, sealed and mapped as decision 0007 says.
- **Rule 9** (`unsafe` only in the one audited crate for the job). The mark is read from a field in plain Rust: `src/vm/` keeps `forbid(unsafe_code)`. `cig-native` gains a named bit and the profile's bytes as plain data, and no `unsafe`.
- **Rule 10** (`cig` never links a compiler). The compiler stays a second executable that `cig cherry warm` starts and `cig run` never does. The profile crosses to it as bytes.

## What it costs

- **A read of the mark where a body returns.** It is on the way out of every entry into a body, in a compiled program and in a warmed script alike, and `nbody` enters one 20,003 times. `enter_body_at` is made once for each machine that enters bodies, so each has the read.
- **The count each change must pass.** Counted, function for function, a turn of a loop executes the same instructions as before in every function but two, on compiled programs and on a warmed run that takes no leave. In `enter_body_at` the difference is the read of the mark and, since the amendment of section 4, finding the pair of the point entered at: 7 instructions an entry in a compiled program and 10 in a warmed script. In `again`, on a turn that misses, it is the report to the observer and the pair's lookup for the count. All are counted and reported. Anything more, anywhere, and the change does not merge.
- **A leave** costs the bytecode everything from the leave to the next resume point, and then a way in again. Inside a loop that is at most the rest of the turn of the loop it left in. Outside any loop it is the code up to the next loop's first pc, or the rest of the call where no loop follows (section 2). It is not one crossing. The give-up rule holds leaves to a rate: 64 or 128 of them at one landing that counts no step of its own meanwhile, whatever the rest of its body counts.
- **A guess the rule keeps is paid for through the whole run** (section 4): one that fails no more than once in 16 of the steps its body counts entered at the same point.
- **Every run of an entry pays its bound again** until someone runs `cig cherry warm`. Nothing is compiled in a run, and a kept count changes no entry.
- **A closed point stays closed.** It and a count at the threshold are kept with the profile, and last while the profile is kept (decision 0004, sections 5, 10 and 11, say when one goes). Nothing in this record opens a point again before that. `cig cherry warm` with no profile builds no guess, which is the way back while a profile is a file the user names. Once kept profiles exist, how one is cleared is decided with the kept profile (decision 0004).
- **One byte a pc that took a leave, and the closed points a function,** in the record and in the profile.
- **A write of the profile** at the end of a run that widened a set, raised a count or closed a point.
- **Sixteen bytes a resume point,** for its pair of counts, in a table beside the body (section 4).
- **Two records for one decision.** They have to be kept in step, which is why each cites the other and does not restate it.

## Weighed and not taken

- **A fourth kind of `Stop`.** Cleaner to read. But it changes what a body returns, so `INTERFACE` goes to 3 and every section and every entry is refused (`crates/cig-native/src/format.rs`, `crates/cig-native/src/cache.rs`). A bit of a field that bodies do not write costs no one a rebuild.
- **One pair of counts for a whole body.** It was the rule until 2026-12-23: no lookup at an entry, and no table. It kept a way in that failed at every entry beside a loop that paid, and could close the loop's point for the other's failures (section 4, with the counts). A pair for each point does not close a guard that fails inside a loop whose body counts 16 steps or more a turn before the leave, and is not meant to.
- **Looking the pair up at each count of steps,** by the index the host already holds. No field more in the host, and 22 instructions an entry on `nbody` where the reference costs 7.
- **A snapshot,** as #256 sketched it. A snapshot rebuilds state that native code kept apart. A body keeps none: it runs on the VM's frame, and the tries, the burns and the journal never leave the VM.
- **Compiling again inside a run.** The median script runs 1.0 ms and the median function takes 1.86 ms to compile (decision 0007's Context), which is why the cache came before any compiler in the run. Compiling during a run is slice 4 of #279 and a later record.
- **Forgetting a run's give-ups at its end.** The next build would compile the same guess, and every later run would pay for the same misses under the same rule. What a run learned is kept (section 7). Until the kept profile is built this is what happens all the same (section 9).
- **Jitter in what is compiled, or in when a guess is tried again.** `otmof-ops/cig-compile`'s decision 0010 has it: the compiler's output is a function of its input.
- **A helper in `cig-native` for recording.** Decision 0003 declined it. `again` is already on the runtime's side.

## What would change it

- **A measurement that shows one pair a body costing a healthy loop or keeping a failing landing** was the first line here. It came (section 4), and the count is kept for each resume point.
- **An entry into a body that pays more for its pair** than the 7 instructions a compiled program's pays and the 10 a warmed script's does, or a program that enters bodies so often that those are more than 0.1% of it (`nbody`: 0.02%). Then the pair is found another way.
- **A way in that the pair closes and that would have paid:** one whose first 64 failures come before its body has counted 1,024 steps entered there, in a body that goes on to count many. One pair a body kept such a point on its neighbors' steps. A measurement would have to show the case first.
- **A difference from the tree-walker** that a differential suite can show, with any profile. There is no acceptable number of those.
- **An instruction more in any function but `enter_body_at`, or `again` on a turn that misses,** on a path that takes no leave. Then the mark is read another way, or the change waits.
- **A script whose guesses hold in most runs and fail in one,** so that a closed point or a count at the threshold costs it more than the misses did. Nothing opens a point again today. A measurement would have to show the case first.

## What is not decided here

- **Whether `cig cherry warm` may train by running the script.** A training run burns what the script burns. Until it is decided, `warm` runs nothing (section 9).
- **The policy for each CIG.OS profile.** #256 describes three: Standard, cherry on; Hardened, only signed cache entries, with the signing key in the vault; Fortress, cherry off. This record changes none of that and decides none of it.
- **Tier 3** (#256: a very hot function compiled with the optimizer). The exit here is the one it would use. What it compiles is not this record's.
- **Which guesses are compiled, and where a held guess may leave:** `otmof-ops/cig-compile`'s decision 0010.
- **Sampling and the kept profile:** decision 0004. This record adds three kinds of change to its section 7, and two things to what its section 8 keeps.
- **Compiling during a run** (slice 4 of #279).

## Done when

Slice 3 of #279, in the order it is built:

- [x] The profile has one byte form (`cig_native::profile`, beside `tagset`): what is written reads back the same, a profile has one encoding, and a set with a reserved bit on is refused. No `unsafe`, and nothing in `cigscript::vm` differs in the disassembly. (Decision 0005's last box.)
- [x] `cig __feedback` exports a whole run's record in that form: exported, read back, and equal to the record it prints. The export is an argument of the command, and the test that pins the command tree is updated with it.
- [x] `cig-cherry` takes a profile and compiles operand guesses from it (`otmof-ops/cig-compile`'s decision 0010): with no profile its bodies are byte for byte what they were, and its differential suite has zero differences with a profile. Measured on cigo's thirteen commands with a body for every function: the guesses change no failure, because every one is at a site no guess is made for (a comparison and jump on strings, a field, a map read by a string, a `+` of lists or strings).
- [x] `cig cherry warm` hands over a profile the user names, and the entry's header records its hash: a warmed run loads and gives what the cold run gives, a run that was never warmed costs what it cost before, and the 25 compute programs are measured warmed over cold. Measured on 2026-12-20 (instructions, the least of 33 runs a case): over the 25, warmed executes 0.6631 of cold and warmed from a profile 0.6556 (0.9888 of warmed; 0.9785 over the 13 that keep native code). `nbody` goes from 0.5647 of cold to 0.4625; `fannkuch` is 2.3% heavier from a profile, its guessed inner loop gaining register moves where the code made with no profile already tests those tags; a run never warmed executes what it did.
- [x] `again` reports its miss to the observer, and a guess's leave is counted: a landing whose guard always fails is closed in a body that counts nothing else (held by a test on test bodies), the weakness of section 4 is pinned by a test, and the budget tests pass unedited. On three compiled programs and three warmed ones a turn executes the same instructions in every function but `enter_body_at` (the read of the mark) and, on a turn that misses, `again` (its report to the observer), both counted and reported. Measured: whether a resume point closes on cigo.
- [x] Held guesses are compiled (`otmof-ops/cig-compile`'s decision 0010): a profile that lies at each site in turn gives zero differences, and `nbody` is measured warmed over cold against today's 0.57. Measured on 2026-12-20 and 2026-12-22: over the suite's own scripts 147 registers are held on a guess, 89 of them got a build whose profile lies about that one register, and 3,021 rows are the same and none different; in two of the plan's builds from such a profile the runtime closed the lied-about guess's resume point. `nbody` warmed from a profile executes 0.3929 of its cold instructions and warmed with none 0.5645; over the 25 programs it is 0.648 and 0.663.
- [x] The give-up rule keeps a pair of counts for each resume point (section 4, amended 2026-12-23): of two points of one body the failing one alone is closed, in either order; steps are counted at the point entered, not the one the body stops at; a body with one point is given up at the same failure as before, held against the old rule over random histories; each test was seen failing against a planted fault. Counted: a function whose first loop fails at every call beside a loop of 21 steps executes 373 instructions a call fewer and one beside a loop of 81 steps 756 fewer; `nbody` 1.0002 and eight other compiled programs 0.9998 to 1.0000 of what they executed; 7 instructions an entry, in `enter_body_at` alone.
- [ ] Profiles come from ordinary runs: decision 0004's sampling boxes and decision 0003's first box are ticked, with the quantum and the warm count measured.
- [ ] The kept profile file is built (decision 0004's boxes) and holds what section 7 names: a script that is run again and again stops writing it, two runs at once and a killed run leave a whole file, and the writes a day on a repeated command are measured.
