# Dispatch in safe Rust

What is left between the `match` cig's bytecode VM dispatches with and
threaded code, what a mispredicted dispatch costs it, and what
superinstructions could save. It is research R4 of
[#339](https://github.com/otmof-ops/cig-script/issues/339). It feeds
[#243](https://github.com/otmof-ops/cig-script/issues/243)
(superinstructions) and #230, and it answers the question
[decision 0011](../decisions/0011-where-the-vms-loop-lies.md) left for it.

## Status

- **Read.** cig-script at `32c489b` with the change of
  [decision 0019](../decisions/0019-a-function-called-through-a-value-can-be-in-place.md)
  on it; line numbers are that tree's, and the change touches nothing of the
  loop. CPython `v3.15.2`, Lua `v5.4.9`, LuaJIT `v2.1` at `63c8f1a`. Papers
  11 (Ertl and Gregg) and 21 to 23 (LuaJIT's author on interpreters) of the
  reference library.
- **Measured.** That tree built as a release is (static musl, rustc 1.99.1),
  on an Intel Core Ultra 7 255H, the 21 programs of `bench/compute` on the
  bytecode (`CIG_NATIVE=0 CIG_WARM=off`). Counts, not times: the machine was
  busy. The rows, the scripts and `figures.py`, which makes every figure
  here, are in [data/dispatch/](data/dispatch/).
- **Built.** Nothing in the VM. Every saving here is an upper bound from
  counts.
- **The rules every answer is held to.** A script sees the same behavior on
  every engine. `src/vm/` is safe Rust on a stable compiler. Verified
  bytecode's bytes never change.

## The answer

**Keep the `match`. Build no other dispatch and no superinstruction now.**
Three numbers carry that:

1. **The dispatch jump is predicted.** Of all the indirect jumps a program
   makes, 0.10% to 2.10% are mispredicted: 1.3 to 64 for each 1,000
   instructions dispatched. At 20 cycles each that is under 1% of the cycles
   of 17 programs of 21, and 4.5% at the most (`trees`). The misprediction
   that threaded code was invented against is not there on this processor.
2. **The dispatch is 11 machine instructions of 118.** One shared block of 11
   runs for each instruction dispatched, and a dispatched instruction costs
   35 to 1,215 machine instructions, 118 at the geometric mean. The block is
   9.2% of a program's instructions at the mean and 31% at the most
   (`mandel`). With the move and the jump back to it a dispatch costs 13, and
   threaded code would take 2 of them.
3. **The best three superinstructions save 1.1% at the mean.** They are
   `add` then `forloop`, `steps+steps` then `mul`, and `mul` then `mul`:
   11.8% of `loop` and 6.7% of `mandel`, whose loops they are, and under 1%
   of 17 programs of 21. An arm added to the first tier has cost unrelated loops 4% before.

Two things the counts found on the way are larger than either, and neither is
dispatch in the narrow sense:

- **A list form passes through two functions before its own.** 55 machine
  instructions with none of its work done, up to 5.2% of a program
  (`strings`).
- **Folding every `steps` into the instruction after it** has a bound of 3.6%
  at the mean and 11.6% at the most (`fannkuch`).

## The question

Decision 0011 found that where the loop lies moved a program by up to 1.25
times, fixed the alignment, and left this: "The loop goes through one shared
block for every instruction, two jumps where a threaded interpreter makes one,
and that is the question of research R4." #339 asks for "branch
mispredictions and instructions per dispatched instruction; which census pairs
are common enough to be superinstructions". [lua.md](lua.md), entry 8,
rejected computed goto for needing `unsafe` or an unstable compiler, and
[luajit.md](luajit.md), A3, left the count of the loop's arms as owed.

## What cig does at the pinned tree

- **The loop.** `fast_run` (`src/vm/mod.rs:7425`) is `loop { match
  fast_at(..) }`. `fast_at` (`7568`) reads one 32-bit word from the
  function's own table (`lines.words.get(pc)`), and `fast` (`7662`) is a
  `match` on its low byte with an arm for every value a byte can have
  (`7965-7984`), so no range test stands before the jump.
- **What the compiler made of it.** One function of 9,378 bytes
  (`Machine<Plain>::run_window`, `4492`) with one dispatch block that every
  arm jumps back to:

  | machine instructions | what |
  |---:|---|
  | 2 | is the pc inside the table: a compare and a jump |
  | 1 | the pc kept for the arm |
  | 1 | the table's address, read from the stack |
  | 1 | the word |
  | 1 | the next pc |
  | 1 | the opcode byte |
  | 3 | the jump table's address, the entry, the sum |
  | 1 | the indirect jump |

  Most arms end with a move of the next pc and a jump back: 13 for each
  instruction dispatched. The table's address is on the stack because the
  loop holds more values than the processor has registers. That is what
  paper 23 says a C compiler does to an interpreter: one large control-flow
  graph, no fixed register assignment, and the common tails merged into "a
  single dispatch point".
- **Two tiers.** What the first tier's arm does not run goes to
  `second_tier` (`8030`), a function marked cold, which decodes the
  instruction again and has a `match` of its own (`run_second_tier`,
  `8044`). The list forms (`callm.l`, `callb.l`, `interp.l`, `listof`,
  `mapof`) go on from there through `far_tier` (`8370`) to a function each.
  The comment at `8053-8059` says why: two more cases in the first tier cost
  `mandel` and `loop` 4% of their instructions.
- **One superinstruction exists.** `Word::paired` (`7104-7123`) writes two
  `steps` in a row as one word of the VM's own table when a function is
  loaded. The module's bytes are untouched, and a jump to the second still
  finds it.
- **Calls and returns leave the loop** through one word (`Word::LEFT`,
  `7022`) and are made by `run_fast_frames` ([calls.md](calls.md)).

## How it was counted

- **Every dispatch, exactly.** The run under `ptrace` with a breakpoint on
  the one dispatch jump (`dispatches.c`). At each stop the word, the pc and
  the table's address are read and the jump is made for the program. A site
  is a table and a pc; every pair of sites that ran one after the other is
  counted. Each table was then matched to a function of the program's
  listing (`cigcompile build --emit bc`), so a site has its instruction even
  where the loop reads the one word that leaves. No root, no build.
- **Checked twice.** callgrind counts the dispatch jump's executions, and in
  all 21 programs the two counts are equal. `cig __feedback` names
  the instruction at each site it recorded, and it is the listing's at every
  one.
- **Machine instructions and misses** are `perf stat`'s, the median of
  seven runs on one performance core, and of five on an efficiency core,
  which has another predictor.
- **Where the misses are** is sampled (`perf record` of mispredicted
  branches, a sample each 61, with the processor's record of its last
  branches). Samples are lost, 5% to 64% of them, so a sampled count is a
  floor. The counted misses of all indirect jumps are the ceiling.

## What was measured

### 1. A dispatch, a program

| program | instructions a dispatch | the block, of instructions | handed to the second tier | indirect misses a 1,000 dispatches | sampled at the dispatch jump | at 20 cycles, of cycles | taken branches a dispatch |
|---|---:|---:|---:|---:|---:|---:|---:|
| `mandel` | 35.5 | 31.0% | 0.0% | 1.30 | 1.08 | 0.45% | 3.1 |
| `fannkuch` | 43.7 | 25.2% | 0.4% | 1.82 | 1.25 | 0.44% | 3.9 |
| `loop` | 44.0 | 25.0% | 0.0% | 1.35 | 0.63 | 0.41% | 4.0 |
| `sieve` | 49.7 | 22.1% | 4.7% | 1.48 | 1.15 | 0.34% | 5.0 |
| `deltablue` | 51.3 | 21.5% | 0.3% | 8.39 | 2.06 | 1.11% | 4.6 |
| `nbody` | 52.5 | 21.0% | 2.0% | 2.11 | 1.53 | 0.46% | 4.2 |
| `richards` | 61.6 | 17.8% | 1.4% | 4.08 | 2.41 | 0.63% | 6.1 |
| `spectral` | 62.4 | 17.3% | 0.1% | 1.66 | 1.32 | 0.37% | 5.7 |
| `dispatch` | 77.5 | 13.9% | 0.0% | 2.91 | 2.01 | 0.43% | 7.0 |
| `fib` | 79.3 | 13.2% | 0.0% | 16.73 | 14.83 | 2.75% | 6.5 |
| `trees` | 92.9 | 11.4% | 4.8% | 38.49 | 28.47 | 4.45% | 9.1 |
| `closures` | 109.8 | 9.5% | 5.9% | 3.75 | 2.04 | 0.37% | 9.9 |
| `strbuild` | 173.7 | 6.3% | 33.3% | 37.13 | 4.26 | 0.72% | 20.6 |
| `words` | 174.2 | 6.3% | 20.9% | 6.41 | 2.50 | 0.35% | 18.7 |
| `strings` | 210.1 | 5.2% | 40.0% | 9.86 | 2.05 | 0.43% | 23.6 |
| `json-deep` | 216.9 | 5.0% | 11.8% | 51.03 | 7.15 | 1.16% | 23.0 |
| `maps` | 226.4 | 4.9% | 33.3% | 7.53 | 3.93 | 0.27% | 21.9 |
| `lists` | 243.2 | 4.4% | 10.0% | 5.25 | 2.64 | 0.24% | 24.4 |
| `regex-ish` | 326.9 | 3.4% | 40.0% | 8.28 | 1.71 | 0.25% | 35.8 |
| `csv` | 506.2 | 2.2% | 28.6% | 13.93 | 2.15 | 0.23% | 57.1 |
| `json` | 1,215.2 | 0.9% | 44.4% | 64.38 | 1.90 | 0.40% | 128.5 |
| geometric mean | 118.2 | 9.2% | | 6.55 | 2.48 | 0.52% | 11.5 |

- **"Indirect misses" are all of a program's,** the dispatch jump's and the
  library's and the builtins' calls together, counted. "Sampled at the
  dispatch jump" is that one jump, a floor. The truth for the jump is
  between the two columns. "At 20 cycles" prices the counted ones.
- **20 cycles is assumed, not measured.** Paper 11 gives 10 for the Pentium
  III and Athlon and 20 for the Pentium 4.
- **All branches together miss 0.036% (`spectral`) to 0.92% (`json-deep`)
  of the time.**
- **On the efficiency core** the misses of every kind are 35.3 for each
  1,000 dispatches at the geometric mean against 32.7. `fib` is 79.9 there
  against 30.5, and `nbody` 38.7 against 10.1.
- **Where the dispatch jump does miss, it is after a return.** 90% of `fib`'s
  sampled misses at the jump go to `add`, the instruction after its second
  call. In `trees` the arm that leaves for a call or a return takes 31% and
  `loadint` 25%. A recursion's returns are what a predictor has least
  history for, and one jump or sixty would not change whose return it is.
- **The tight loops take 3 to 4 jumps an instruction,** and decision 0011's
  two are among them. Threaded code would take one away.

### 2. What is dispatched

Of the 21 programs' dispatches, the mean share a program: `steps+steps`
10.7%, `steps` 10.2%, `forloop` 8.8%, `mov` 8.7%, `add` 5.1%, `callm` 4.7%,
`addk` 4.5%, `modk` 4.5%, `getindex` 3.9%, `mul` 3.8%.

- **Step marks are a fifth of the dispatches:** `steps` and `steps+steps`
  together are 10% to 39% of a program's, 20% at the median.
- **The pair that exists pays.** `steps+steps` took 0% (`fib`, `trees`) to
  25% (`strbuild`) off a program's dispatches, 2% to 17% in the others.

### 3. Pairs, and the bound of a superinstruction

A pair is two instructions at neighboring pcs of one function that ran one
after the other. Fused, it saves one dispatch each time: 13 machine
instructions at the most.

| pair | mean bound over 21 programs | programs where it is over 1% of dispatches | where it counts |
|---|---:|---:|---|
| `add` then `forloop` | 0.37% | 3 | `loop` 5.9%, `spectral` 1.1%, `closures` 0.7% |
| `steps+steps` then `mul` | 0.36% | 2 | `loop` 5.9%, `mandel` 1.7% |
| `mul` then `mul` | 0.33% | 2 | `mandel` 5.0%, `nbody` 2.0% |
| `mul` then `add` | 0.30% | 3 | `mandel` 3.3%, `nbody` 1.9%, `spectral` 1.1% |
| `mul` then `modk` | 0.30% | 2 | `loop` 5.9%, `dispatch` 0.4% |
| `modk` then `add` | 0.28% | 1 | `loop` 5.9% |
| `steps` then `addk` | 0.28% | 5 | `fannkuch` 1.9%, `mandel` 1.7%, `deltablue` 1.4% |
| `mov` then `callm` | 0.28% | 9 | `strings` 1.2%, `sieve` 1.2%, `regex-ish` 0.8% |
| `steps` then `getindex` | 0.26% | 4 | `fannkuch` 2.1%, `richards` 1.5%, `deltablue` 1.4% |
| `steps` then `mov` | 0.25% | 5 | `mandel` 1.7%, `closures` 1.4%, `dispatch` 1.1% |

| what is fused | geometric mean of instructions left | most | note |
|---|---:|---:|---|
| the best three of the table | 0.9889 | 11.81% (`loop`) | under 1% in 17 of 21; `mandel` 6.72%, `nbody` 2.01%, `spectral` 1.09% |
| each program's own best three | | 17.72% (`loop`) | 0.36% (`json`) up; `mandel` 11.71%, `nbody` 8.04%; no one set does this |
| every `steps`, single or pair, into the instruction after it | 0.9644 | 11.56% (`fannkuch`) | `mandel` 9.00%, `deltablue` 7.54%, `sieve` 7.53% |
| every neighbor into its neighbor | | 31.5% (`mandel`) | 1.0% (`json`) up; the bound of all superinstructions |

- **The best three are two programs' loops.** A mean chooses `loop.cig`'s
  loop, five instructions long, and `mandel`'s. The pairs many programs
  share (`mov` then `callm` in nine, `callm` then `forloop` in eight) are
  worth 0.3% and 0.2%.
- **The family worth a look is `steps`.** It is in every loop and every
  function, and [luajit.md](luajit.md), A1 and A8, already list "a `steps`
  fused with the instruction after it". The bound says what that is worth at
  the most. It is a change of the lowering and the verifier, not of
  dispatch.
- **Where the bound is large, the program has left.** `mandel`, `fannkuch`,
  `loop` and `sieve` run 0% to 24% of their warmed cycles on bytecode
  ([specializing.md](specializing.md), section 5).

### 4. The way into the second tier

callgrind, the second tier's own instructions for each entry:

| program | entries, of dispatches | `second_tier`'s own, an entry | of them on to a list form | `far_tier`'s own | the list forms' way in at 55 each, of instructions |
|---|---:|---:|---:|---:|---:|
| `trees` | 4.8% | 39.0 | 100% | 16.0 | 2.82% |
| `strings` | 40.0% | 83.0 | 50% | 16.0 | 5.24% |
| `maps` | 33.3% | 90.7 | 50% | 16.0 | 4.05% |
| `regex-ish` | 40.0% | 83.0 | 50% | 16.0 | 3.36% |
| `csv` | 28.6% | 61.0 | 75% | 15.7 | 2.33% |
| `words` | 20.9% | 113.2 | 25% | 16.0 | 1.65% |
| `json` | 44.4% | 61.0 | 75% | 16.0 | 1.51% |
| `nbody` | 2.0% | 43.3 | 59% | 15.0 | 1.21% |
| `closures` | 5.9% | 28.0 | 0% | | |

- **In `trees` every entry is a list form,** so the 39.0 and the 16.0 are
  pure passage: registers saved, the instruction found and decoded again, a
  second jump table, a second call. 55 machine instructions before
  `listof`'s own function starts, as many as a whole instruction of
  `nbody`.
- **In `closures` every entry is declined** and costs 28.0 to say so.
- **This is the price of the 4%** the comment at `8053-8059` records, paid
  by other programs. Both figures are instruction counts on one build each.

## What the others do

### 1. Threaded code and its reason (Ertl and Gregg, paper 11)

- **What it says.** A branch target buffer predicts an indirect jump to go
  where it went last. With one shared jump that is wrong for 81% to 98% of a
  `switch` interpreter's dispatches, with a jump an instruction 50% to 63%,
  at 10 to 20 cycles each: over half of the run. Their instruction is 3
  machine instructions with its dispatch. Replicas and superinstructions
  bring speedups of up to 3.17, and "superinstructions reduce mispredictions
  far more than" they reduce dispatches or instructions.
- **Reject the premise for this processor.** 0.10% to 2.10% of indirect
  jumps mispredicted, on both kinds of core. And cig's instruction is 35 to
  1,215 machine instructions, not 3.
- **Read.** The paper, as the library's PostScript.

### 2. Lua and LuaJIT: the dispatch at the end of each handler

- **What they do.** Lua's `vmdispatch` is a `switch` (`lvm.c:1154`), or with
  `ljumptab.h` a `goto *disptab[x]` with the fetch and the jump repeated in
  every handler (`vmbreak`, `ljumptab.h:12-16`). LuaJIT's `ins_NEXT`
  (`src/vm_x64.dasc:212-219`) is six instructions at the end of each
  handler: the word, two operands, the opcode, the pc, the jump. Its comment:
  "Replicated dispatch. Less unpredictable branches, but higher I-Cache use."
  Paper 21 calls it indirect threading and keeps the common code within a
  4K page; paper 23 lists what a compiler cannot be told (above).
- **Reject, as [lua.md](lua.md), entry 8, did, now with the count.** Safe
  Rust has no computed goto. And of the 13 instructions cig pays, a
  replicated dispatch would keep 11: the bounds test stays in safe Rust, and
  the table's address stays on the stack while the loop is one function.
- **Pinned tag and files read.** Lua `v5.4.9`: `lvm.c`, `ljumptab.h`. LuaJIT
  `v2.1` at `63c8f1a`: `src/vm_x64.dasc`. Papers 21, 22, 23.

### 3. CPython: an instruction is a function, left by a tail call

- **What it does.** A third build beside `switch` and computed goto. With
  `_Py_TAIL_CALL_INTERP`, `TARGET(op)` is a function `_TAIL_CALL_op` and
  `DISPATCH_GOTO` is `Py_MUSTTAIL return table[opcode](..)`
  (`Python/ceval_macros.h:82-107`), through
  `instruction_funcptr_handler_table` (`Python/opcode_targets.h:779`). Six
  values travel as arguments (`TAIL_CALL_PARAMS`, `78`). It needs two
  compiler attributes, `musttail` and `preserve_none`, and refuses to build
  without them (`84-86`). `Doc/using/configure.rst` (`780-788`) adds it in
  3.14 and recommends a profile-guided build with it.
- **Why it would suit cig.** Each arm becomes a small function, so the
  compiler allocates registers an arm at a time, which is what papers 22 and
  23 ask for and what the table's address on the stack shows cig lacks.
- **Reject today, and say what would change it.** Rust's guaranteed tail
  call is `become`. rustc 1.99.1, the compiler cig pins, answers `E0658:
  become expression is experimental`, and the same for `#[loop_match]`, the
  other proposal ([data/dispatch/rust-probe/](data/dispatch/rust-probe/)).
  A tail call the compiler is merely likely to make is a stack that grows
  when it does not. Rust has no `preserve_none` either.
- **Pinned tag and files read.** CPython `v3.15.2`: `Python/ceval_macros.h`,
  `Python/opcode_targets.h`, `Doc/using/configure.rst`.

### 4. CPython: three superinstructions, and how pairs are found

- **What it does.** `insert_superinstructions` (`Python/flowgraph.c:2703`)
  fuses `LOAD_FAST` with `LOAD_FAST`, and `STORE_FAST` with `LOAD_FAST` or
  `STORE_FAST`, when both are on one line and both operands are under 16
  (`make_super_instruction`, `2687`). `LOAD_FAST_LOAD_FAST`
  (`Python/bytecodes.c:298`) pushes two locals. A build with `Py_STATS`
  counts every pair of opcodes that ran in a row (`INSTRUCTION_STATS`,
  `ceval_macros.h:62-69`).
- **Not applicable.** All three move values between locals and the operand
  stack. cig's instructions name their registers, so those moves do not
  exist ([lua.md](lua.md), entry 9).
- **Taken, the method.** Pairs are counted before anything is fused. Here
  they are counted from outside a release build.
- **Pinned tag and files read.** CPython `v3.15.2`: `Python/flowgraph.c`,
  `Python/bytecodes.c`, `Python/ceval_macros.h`.

## Verdicts

| between `match` and threaded code | in safe, stable Rust | verdict | why |
|---|---|---|---|
| computed goto | no | reject | not in the language |
| `become`, an instruction a function | no: `E0658` on 1.99.1 | reject today | the one form that would give each arm its own registers |
| `#[loop_match]` | no: `E0658` on 1.99.1 | reject today | |
| a table of functions called from a loop | yes | reject | a call and a return an instruction; 28 machine instructions is what the second tier takes to decline one |
| tail calls left to the optimizer | yes | reject | no guarantee: a stack that can grow with the script's length |
| the `match`, as it is | yes | keep | 11 of 118; its jump is predicted |
| superinstructions in the VM's own words | yes, as `steps+steps` is | reject the best three | 1.1% at the mean against 4% an arm has cost |
| `steps` folded into its successor | yes | adapt, in the lowering, when the VM's speed is the work again | 3.6% at the mean, 11.6% at the most, as bounds |
| a shorter way into the second tier for the list forms | yes | measure next | 55 instructions of passage; 1.2% to 5.2% of eight programs |

## What would change this

- **A processor that mispredicts the jump.** Everything here is one
  processor, both of its kinds of core. cig is released for aarch64 and
  armv7 too, and nothing was counted there. A target where the indirect
  misses are tens of percent brings entry 1 back, and then superinstructions
  first, as paper 11 says.
- **`become` on a stable compiler.** Then entry 3 is the experiment: the
  first tier as functions, counted against this page's 13 a dispatch.
- **Scripts that stay on bytecode and are tight loops.** None of the 21
  is, once warmed.

## What is left to measure

1. **The second tier's way in,** built: a list form called from the first
   tier's arm, counted on every program, since the last such change cost two
   of them 4%.
2. **Cycles.** Every bound here is of instructions. The loop runs about six
   instructions a cycle, so a jump saved may be worth more than its count
   and an instruction less. Only a quiet machine and a build can say.
3. **The price of a miss on this processor,** taken as 20 cycles.
4. **The other targets:** the same two counters on an ARM core.
