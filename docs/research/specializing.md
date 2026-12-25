# A specializing interpreter

Whether cig's bytecode VM should rewrite an instruction into a form for the
one type or shape its site has seen, as CPython does since 3.11, before any
native code exists. It is research R3 of
[#339](https://github.com/otmof-ops/cig-script/issues/339). It feeds decision
(b), one inline-cache format, and
[#243](https://github.com/otmof-ops/cig-script/issues/243).

## Status

- **Read.** cig-script at `32c489b` with the change of
  [decision 0019](../decisions/0019-a-function-called-through-a-value-can-be-in-place.md)
  on it; line numbers are that tree's, and the change touches nothing of the
  loop. CPython `v3.15.2`, SpiderMonkey `FIREFOX_160_0_1_RELEASE`, Lua
  `v5.4.9`, LuaJIT `v2.1` at `63c8f1a`. Paper 4 (PEP 659) of the reference
  library, and Brunthaler's "Inline Caching Meets Quickening" (ECOOP 2010).
- **Measured.** That tree built as a release is (static musl, rustc 1.99.1),
  on an Intel Core Ultra 7 255H, one performance core, the 21 programs of
  `bench/compute`. Counts, not times: the machine was busy. A run on the
  bytecode has `CIG_NATIVE=0 CIG_WARM=off`. Every figure is made by
  `figures.py` from the rows in [data/dispatch/](data/dispatch/), which
  [dispatch.md](dispatch.md) shares.
- **Built.** Nothing. Every saving here is an upper bound from counts.
- **The rules every answer is held to.** A script sees the same behavior on
  every engine. `src/vm/` is safe Rust. Verified bytecode's bytes never
  change. The fast loops gain no flag, no counter and no load
  ([decision 0003](../decisions/0003-feedback-in-the-vm.md)).

## The answer

**Do not build it.** Three numbers carry that:

1. **A specialized arithmetic instruction would save 2 machine instructions of
   41.** cig's `add` already runs the int case and the float case in its own
   arm, with 8 instructions of type tests. A form that keeps a guard on each
   operand, as CPython's does, needs 6. Over every arithmetic and comparison
   instruction a program dispatches, that is 0.8% of its machine instructions
   at the geometric mean and 3.4% at the most (`mandel`).
2. **A counter at a site costs 6 to 14.9 machine instructions each time the
   site runs.** 6 is the step countdown that is in the loop today; 14.9 is
   what the prototype behind decision 0003 measured. Either is three to seven
   times what the rewritten instruction gives back.
3. **Once a script is warmed, its arithmetic is not on the bytecode.** The six
   programs that are arithmetic and calls spend 0% to 2% of their cycles in
   the VM. The four that stay there for more than half of theirs (`trees`,
   `closures`, `maps`, `lists`) are there for calls, lists, maps and strings.

The premise of the question holds: 98.0% of the dispatches at a site the VM
keeps a record for were at a site that saw one type, one shape or one callee.
What does not hold is that cig's generic instruction is slow where the site is
single-typed. In CPython it is, and that is the difference.

## The question

#339's table asks for "turning the census's single-type sites into specialized
instructions in the VM itself, before any native code", and to measure "the
census's share of sites that would specialize, M3's cost of the counters, and
what a rewritten instruction saves". The census is of cig 1.25.0, from a
counting build: 226 of 227 arithmetic and comparison sites of the compute
programs saw one pair of types, all 74 field sites one shape, 28 of 29 call
sites one callee. Since then hot code has become machine code while the script
runs ([decision 0015](../decisions/0015-native-code-comes-while-the-script-runs.md)),
so the question has a second half: is there bytecode left for a specializing
interpreter to speed up?

## What cig does at the pinned tree

- **The first tier tests types in the arm.** `fast` (`src/vm/mod.rs:7662`) is
  one `match` on the opcode byte. `byte::ADD` (`7724-7728`) calls `num_add`
  (`9008-9014`), a `match` on the two values: two ints (a checked add), two
  floats, an int and a float, and `None` for the rest, which the second tier
  or the general path runs. Every arithmetic and comparison arm has that
  form. Lua's `op_arith_aux` is the same idea (`lvm.c:962-968`).
- **A field has a cache beside the bytecode.** `byte::GETFIELD` (`7884-7905`)
  reads `Proto::sites[pc]` (`348`), the shape and place the site last found
  (`shaped`, `9127`; `learn`, `9138`). A map of that shape is read as a row.
  Native code reads the same cell.
- **A method call has one too.** `Op::CALLM` in the second tier (`8078-8082`)
  reads `Proto::hints[pc]` (`340`): the receiver's type and the builtin it
  resolved to.
- **A call of a known function has nothing to look up.** `callf` carries the
  callee's index (`354-357`).
- **The loop reads the VM's own words, not the module's bytes.**
  `Proto::paired` (`366`) is a table of one word an instruction, made when the
  function is loaded (`Word::paired`, `7104-7123`). Two `steps` in a row are
  one word there already. So a rewritten instruction would have a place to
  live that is not the verified bytecode. That is not what stands in the way.
- **What a site saw is recorded outside the loop.** A recording runs 256 steps
  on the general path with an observer in front (`src/vm/feedback.rs`,
  `Seen`, `47-62`), for a function sampled four times (`WARM`, `1054`; a
  sample each 16,381 steps, `QUANTUM`, `1052`). The record is what native
  code is compiled from.

## What was measured

### 1. Sites see one thing

`cig __feedback` records a whole run. Each record was set against how often
its site was dispatched, counted exactly (the trace is described in
[dispatch.md](dispatch.md)). 21 programs, 438 recorded sites.

| kind of site | dispatches | at a site that saw one |
|---|---:|---:|
| operands (arithmetic, a comparison, an index) | 34,378,260 | 33,703,782 |
| a field read or written | 5,891,718 | 5,870,261 |
| a call | 2,363,969 | 2,213,969 |
| a method call | 716,674 | 716,674 |
| all | 43,350,621 | 98.05% |

- 432 of the 438 sites saw one. The six others: one comparison of `trees`
  that meets a list or null, the test for a leaf (674,478 dispatches); the
  call site of `dispatch`, written to call three functions (150,000); and
  four `getfield` sites of `csv` and `json-deep` whose maps have no shape
  (21,457). The comparison in `trees` is the one site of 227 that the census
  of 1.25.0 found with two pairs of types.
- Recorded sites are 20.0% (`strings`) to 71.4% (`nbody`) of a program's
  dispatches. The rest are `steps`, moves, loop instructions and jumps, which
  look at no type a script chose.
- A lambda of one expression counts no step and is never recorded (decision
  0003, section 4), so its arithmetic is in no row above. It is in the bound
  of section 3, which counts by opcode.

### 2. What an `add` is made of

`loop.cig` runs five instructions a turn, 400,000 turns. callgrind counts
every machine instruction of the loop, so the ones that ran once a turn are
the path, line by line (`path-loop.txt`; `path-mandel-add.txt` for floats).

| `add`, two ints | machine instructions |
|---|---:|
| the dispatch block, shared by every instruction | 11 |
| register numbers out of the word (B, C, A) | 11 |
| **type tests:** B's tag read, float?, int?; C's tag read, int? | **8** |
| the add and its overflow jump | 3 |
| the write: is the old value counted, the tag, the payload | 5 |
| the next pc and two jumps | 3 |
| all | 41 |

- **Two floats take 40,** again with 8 of tests.
- **A specialized form keeps its guards.** Registers are untyped, so
  `add_int` must still test both operands: two tag reads, two compares, two
  jumps, 6 instructions. It saves the 2 that ask about the other type first.
- **With no test at all it would save 8 of 41.** Nothing in an interpreter
  gets there: only code that has proved or guarded the type once for many
  instructions does, and that is what native code is.
- `forloop` is 49 with its dispatch, 6 of them three int tests on registers
  the verifier could know are ints. `steps+steps` is 32.

### 3. The bound, a program

Every arithmetic and comparison dispatch, at 2 instructions saved and at 8,
over the program's instructions (`perf stat`):

| program | arithmetic and comparisons, of dispatches | at 2 each | at 8 each |
|---|---:|---:|---:|
| `mandel` | 60.4% | 3.40% | 13.62% |
| `loop` | 60.0% | 2.73% | 10.91% |
| `deltablue` | 45.6% | 1.78% | 7.12% |
| `spectral` | 52.3% | 1.67% | 6.70% |
| `nbody` | 36.5% | 1.39% | 5.57% |
| `fannkuch` | 23.4% | 1.07% | 4.30% |
| `dispatch` | 34.8% | 0.90% | 3.59% |
| `fib` | 31.2% | 0.79% | 3.15% |
| `sieve` | 19.4% | 0.78% | 3.12% |
| `richards` | 16.9% | 0.55% | 2.19% |
| the other eleven | 0.0% to 45.0% | 0.00% to 0.41% | 0.00% to 1.64% |
| geometric mean of what is left, 21 programs | | 0.9919 | 0.9670 |

The 2 and the 8 were counted on `add` and are taken for every instruction of
the group. `mul` has the same arm; the others were not read line by line.

### 4. What a counter costs

A specializing interpreter has to know when to rewrite and when to take a
rewrite back. Two measurements of a count in cig's loop:

- **The step countdown, which is there.** Of the 21 machine instructions of a
  `steps+steps` arm, 6 are the countdown: the interpreter's address from the
  stack, the count, a subtraction, a jump, the address again, the store.
  The address is read from the stack twice: the loop has it in no register,
  and a table of counters would be one more address it has no register for.
- **The prototype of decision 0003.** A record of operand types at every
  arithmetic and comparison instruction: 14.9 machine instructions an
  operation, 4.4% more instructions at the geometric mean of the compute
  programs and 18.1% at the worst. A flag that is tested and found off: 2.4%.

CPython pays its counter only while an instruction is unspecialized, and that
is the trade: a counter for a while, then a cheaper instruction for good. In
cig the instruction afterwards is cheaper by 2.

### 5. Where a warmed run is

Six runs with `CIG_WARM=wait`, then cycles sampled over repeated runs and put
in kinds by symbol. Percent of all cycles, kernel and process start included:

| program | native code and its edge | bytecode (the VM's functions) | making, memory, tables, library |
|---|---:|---:|---:|
| `mandel`, `loop`, `fib`, `richards`, `dispatch`, `spectral` | 24 to 64 | 0 to 2 | 4 to 21 |
| `nbody`, `fannkuch` | 81, 60 | 8, 11 | 4, 17 |
| `sieve` | 35 | 24 | 10 |
| `trees` | 0 | 76 | 23 |
| `closures` | 16 | 68 | 6 |
| `maps` | 0 | 59 | 12 |
| `lists` | 4 | 52 | 25 |
| `words`, `strings`, `regex-ish` | 3, 9, 6 | 43, 28, 25 | 18, 17, 35 |
| `deltablue`, `json-deep`, `csv`, `strbuild`, `json` | 0 to 1 | 29, 10, 10, 6, 5 | 6 to 73 |

- **The programs section 3 could help most are the ones that left.**
  `mandel`, `loop` and `spectral` have the three largest bounds and 0% to 2%
  of their warmed cycles on bytecode.
- **The programs that stay dispatch little arithmetic:** `trees` 19% of
  dispatches, `closures` 12%, `maps` 12%, `words` 16%, `strings` none. Their
  bounds at 2 each are 0.41%, 0.21%, 0.11%, 0.18% and 0. `lists` has 45%, in lambdas a builtin calls,
  and a bound of 0.37%: its instructions are in the builtins.
- **A measurement of the day before, on the tree before decisions 0018 and
  0019, had `spectral` at 92% and `dispatch` at 81% on bytecode.** Both are
  at 2% here. The list of programs that stay is getting shorter by work on
  native code, not on the interpreter.

## What the others do

### 1. CPython: an instruction rewrites itself in place

- **What it does, and why.** A generic instruction carries a 16-bit counter in
  the code unit after it (`_PyBinaryOpCache`, `_PyAttrCache`,
  `Include/internal/pycore_code.h`). `_SPECIALIZE_BINARY_OP`
  (`Python/bytecodes.c:5910`) tests it (`ADAPTIVE_COUNTER_TRIGGERS`), and at
  zero calls `_Py_Specialize_BinaryOp` (`Python/specialize.c:2372`), which
  looks at the operands and calls `specialize` (`363`): the opcode byte of the
  running code is overwritten (`set_opcode`) and the counter set to its
  cool-down. A new instruction starts at 1 (`ADAPTIVE_WARMUP_VALUE`), so it
  is specialized the second time it runs. `BINARY_OP_ADD_INT` is
  `_GUARD_TOS_INT + _GUARD_NOS_INT + _BINARY_OP_ADD_INT` (`bytecodes.c:705`,
  `640`, `635`, `672`). A failed guard jumps to the generic instruction
  (`JUMP_TO_PREDICTED(BINARY_OP)`, `Python/generated_cases.c.h:170-205`), which
  counts down from 52 (`ADAPTIVE_COOLDOWN_VALUE`) and then asks again;
  `unspecialize` (`specialize.c:377`) puts the generic opcode back with a
  longer wait (`Include/internal/pycore_backoff.h`: 13 bits of count, 3 of
  backoff, up to 8,190).
- **Why it pays there.** The generic `_BINARY_OP` (`bytecodes.c:5924`) calls
  through a table of functions (`_PyEval_BinaryOps`, `Python/ceval.c:339`),
  and `PyNumber_Add` finds the operation in the slots of each operand's
  type object (`binary_op1`, `Objects/abstract.c:940`). The specialized form
  skips all of it. PEP 659 gives 10% to 60% and names where it comes from: "attribute
  lookup, global variables, and calls".
- **Reject for arithmetic.** cig's generic arm is CPython's specialized one
  already: the types are a closed set of eleven, tested in line. 2 of 41.
- **Reject the rewrite in place.** It changes bytes that were verified. cig
  could rewrite `Proto::paired` instead, with a `Cell` a word, and still
  would have nothing worth writing there.
- **Reject the counter in the loop.** Section 4, and decision 0003.
- **Pinned tag and files read.** CPython `v3.15.2`: `Python/specialize.c`,
  `Python/bytecodes.c`, `Python/generated_cases.c.h`,
  `Python/ceval_macros.h`, `Python/ceval.c`, `Objects/abstract.c`,
  `Include/internal/pycore_code.h`, `Include/internal/pycore_backoff.h`.
  Paper 4.

### 2. CPython: attributes, globals and calls

- **What it does.** `LOAD_ATTR_INSTANCE_VALUE` (`bytecodes.c:2908`) is a
  guard on the type's version (`_GUARD_TYPE_VERSION`, `2862`), a check that
  the object keeps its values in line, and a read at a cached index
  (`_PyAttrCache`: a version and an index). `_PyLoadGlobalCache` keeps two
  dictionary versions and an index, `_PyCallCache` a function version.
- **Taken already, in cig's form.** A field read is a shape compare and a
  read at a cached place (`Proto::sites`). A method call is a type compare
  and a cached builtin (`Proto::hints`). cig has no globals looked up by name
  ([lua.md](lua.md), entry 16), and `callf` names its callee. All of these
  are caches beside the instruction that never rewrite it.
- **What is left of it** is the call of a function value, which
  [calls.md](calls.md) owns, and it is a matter of what the call does, not of
  which instruction runs it.

### 3. SpiderMonkey: stubs beside the bytecode, read by every tier

- **What it does.** The bytecode is never rewritten. Each site that needs one
  has an `ICEntry` holding its first stub (`js/src/jit/BaselineIC.h`); stubs
  chain to an `ICFallbackStub`, and each `ICStub` counts its entries
  (`enteredCount_`). `ICState` (`js/src/jit/ICState.h`) moves a site from
  `Specialized` to `Megamorphic` to `Generic`: at 6 stubs
  (`MaxOptimizedStubs`) or after `5 + 40 * stubs` failed attaches
  (`maxFailures`). The stub's data lives in the stub and not in its code, so
  stubs share code (`js/src/jit/CacheIR.h`, the head comment). The
  interpreter enters a site's stub by two loads and a call
  (`BaselineInterpreterCodeGen::emitNextIC`,
  `js/src/jit/BaselineCodeGen.cpp:820`).
- **Adapt, and it is done.** `Proto::sites` and `Proto::hints` are this shape
  with one entry: a cell a pc, beside the code, read by the VM and by native
  code. A second entry is the next step where the profile shows two shapes
  (cigo's field sites, decision 0003), and it belongs to decision (b).
- **Reject the stub code.** A stub is generated machine code. cig's cell is
  data and the arm is compiled Rust.
- **Pinned tag and files read.** `FIREFOX_160_0_1_RELEASE`:
  `js/src/jit/ICState.h`, `BaselineIC.h`, `CacheIR.h`, `BaselineCodeGen.cpp`.

### 4. Lua and LuaJIT: specialize when the code is made

- **What they do.** No instruction changes at run time. The compiler picks a
  form from what it knows: LuaJIT's `ADDVN`, `ADDNV` and `ADDVV`, `TGETS` for
  a constant string key (`src/lj_bc.h`); Lua's `OP_ADDI` and `OP_ADDK`, whose
  handlers test for an int and then a float as cig's do (`op_arithI`,
  `lvm.c:913-925`).
- **Taken.** `addk` to `modk`, the compare-and-jump forms, `loadint`,
  `callf`, the list forms ([luajit.md](luajit.md), A1; [lua.md](lua.md),
  entry 7). This is the kind of specialization that costs a run nothing.
- **Pinned tag and files read.** Lua `v5.4.9`: `lvm.c`. LuaJIT `v2.1` at
  `63c8f1a`: `src/lj_bc.h`.

### 5. Brunthaler: quickening with inline caches

- **What it says.** An interpreter can have inline caches without generating
  code, by rewriting an instruction to a derivative that assumes the type
  seen: up to 1.71 times, on a Python 3 interpreter. Its introduction says
  for whom: an interpreter whose instructions are many machine instructions
  each has less to gain from cheaper dispatch, and the paper makes the
  operations cheaper instead.
- **The same reading as entry 1.** The gain is the distance between the
  generic operation and the typed one. In cig that distance is 2
  instructions for arithmetic and a cache hit for fields and methods.
- **Read.** The paper's first sections (ECOOP 2010, LNCS 6183).

## Verdicts

| idea | verdict | why |
|---|---|---|
| typed arithmetic and comparison instructions, rewritten at run time | reject | 2 of 41 machine instructions; 0.8% at the mean, 3.4% at the most |
| a counter or a flag at each site | reject | 6 to 14.9 instructions an execution; decision 0003 stands |
| rewriting the verified bytecode | reject | the bytes never change |
| rewriting the VM's own words (`Proto::paired`) | not needed | possible in safe Rust; nothing to write there yet |
| a cache beside the instruction for fields and methods | taken | `Proto::sites`, `Proto::hints` |
| a second entry in that cache | adapt, with decision (b) | no compute program needs it; cigo's field sites do |
| forms chosen when the code is lowered | taken, and the place for more | costs a run nothing; [luajit.md](luajit.md), A1 lists what is left |
| int tests in `forloop` dropped by what the verifier knows | not measured | 6 of 49, with no guard to keep |

## What would change this

- **A generic instruction that is far from its typed form.** If an operator
  is ever made open (a script's own `+` for its own types), the generic arm
  becomes a lookup and entry 1 applies as it does to CPython.
- **A class of scripts that stays on bytecode and is arithmetic.** None of
  the 21 is. A script that never gets native code (a target cig compiles
  nothing for) would have `mandel`'s 3.4% at most.
- **A register in the loop for a table of cells.** It would make the counter
  cheaper, not the specialized form better.

## What is left to measure

1. **The 2 and the 8 on the other arms.** `sub`, the compares and the fused
   jumps were taken at `add`'s figures.
2. **cigo.** The join was made on compute programs. cigo's sites see two
   shapes in a sixth of its field sites (decision 0003), and its time is in
   its start, where no site runs twice.
3. **`forloop`'s tests,** and whether the verifier can prove the three
   registers.
