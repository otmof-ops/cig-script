# Captured variables and closures

What a captured variable and a closure cost cig, what other runtimes do about
each, and the changes that follow. It is research R2 of
[#339](https://github.com/otmof-ops/cig-script/issues/339). It covers
[#335](https://github.com/otmof-ops/cig-script/issues/335), a function with a
captured variable running on the VM's general path, and
[#302](https://github.com/otmof-ops/cig-script/issues/302), a closure costing
three heap blocks.

## Status

- **Read.** cig-script at `97ad202` and cig-compile at `3b95e5c`; line numbers
  are those trees'. Lua `v5.4.9`, Wren `0.4.0`, QuickJS-ng `v0.18.0`, CPython
  `v3.15.2`, Koka `v3.2.9`, Lean 4 `v4.35.0`.
- **Measured.** `97ad202` built as a release is (static musl, rustc 1.99.1),
  on the bytecode VM with native code off. A figure is user instructions: the
  least of eleven `perf stat` runs, and callgrind for the split by function.
  The rows and the script that makes every figure are in
  [data/calls/](data/calls/).
- **Built.** All four steps of the design below: 0, A and C first, and then B,
  the closure in one block.
- **The rules every answer is held to.** A script sees the same behavior on
  every engine. `src/vm/` is safe Rust. A loop variable is fresh each turn.
  Memory is counted and freed at once. The VM and native code share one value
  layout.

## The answer

1. **One `cellnew` anywhere in a function sent all of it down the general
   path.** A loop turn with no statement cost 595 instructions there against
   78 in the fast loop, and each statement 296 to 444 against 44 to 98. The
   cell did not have to be made: the price was for having the instruction in
   the function.
2. **Most captured variables need no cell.** A variable nothing writes after a
   closure took it is copied into the closure. Of 149 functions with a cell in
   63 scripts, 27 still have one.
3. **The fast loop now runs the functions that keep a cell.** It stops only at
   the instructions that name a register with one.
4. **A closure is one block.** It was three. A turn that makes one and calls it
   takes 1,404 instructions where it took 1,777.

## What cig did at `97ad202`

**The lowering decided by name resolution.**
- A slot is captured when another function names it: `Lowerer::resolve` sets
  `VarInfo.captured` and adds the slot to the `captures` of every function
  between owner and user (`src/lower/cir/lower.rs:235-243`). The verifier's
  rule V9 holds the flag to that (`src/lower/cir/verify.rs:775-798`).
- Nothing recorded whether a slot is written after its declaration. `mutable`
  says only that it may be, and one site emits `Kind::Store` (`lower.rs:581`).
- A pull that a pull names is a captured slot too, itself included: a function
  calls a pull of an enclosing function through that pull's slot
  (`src/lower/bc/mod.rs:190-191`). So `fib` captures its own slot, the top
  level of such a script has a cell for it, and the top level's own loops ran
  on the general path.
- Every captured slot got a register nothing else uses and a `cellnew`: a
  parameter at the function's start, a slot declared in a block at the top of
  the block each time it runs, a `for` item at the top of each turn
  (`bc/mod.rs:664-699`, `1912-1927`, `3117-3168`). Another function reads and
  writes it with `getup` and `setup`. The lowering never emits `cellget` or
  `cellset`.

**The VM** (`src/vm/mod.rs`).
- `Machine.cells: Vec<Option<Cell>>` lies beside `stack` at the same length
  (`2343-2346`), with `Cell = Rc<RefCell<Value>>` (`462`). A register whose
  entry is set is read and written through the cell (`get_abs` `2941-2949`,
  `set_abs` `2956-2967`).
- `cellnew A` (`3891-3899`) puts a new cell holding `R(A)` there: a 48-byte
  block, 16 of counts, 8 of borrow flag and a 24-byte `Value`. It is freed
  when every list holding it has dropped and the owner's entry is cleared, at
  the frame's end (`4586-4590`), by a loop's `put` (`2972-2976`) or by the
  next `cellnew`, among others.
- `closure A, Fn` (`3838-3872`) builds an `Rc<[Cell]>` with one entry an
  upvalue (16 bytes and 8 a capture: an empty list is still a block), then an
  `Rc<Function>` (`466-475`; `src/value.rs:75-82`), the 112-byte block.
- `capture` (`3014-3031`) shares the cell when the parent's register carries
  one. For a plain register it makes a private cell holding a copy.
- `getup` is an arm of the fast loop (`6067`) and of the native host's
  `quick_upvalue` (`1099-1109`). `setup` has no fast arm. A call pushes a
  clone of the callee's list on `Machine.upvals` (`5262-5267`), and the
  frame's end truncates it (`2889-2891`).
- The tree-walker has no cell: its closure holds a clone of the scope where it
  was made (`src/interp/eval.rs:131-139`).

**What stopped the fast loop.** `Proto.plain` (`304-308`) was false exactly
when the function's code holds a `cellnew` (`1789`, `1819`). The fast loop
(`fast`, `5909`) reads and writes `stack[base..]` alone and never sees
`cells`, so it cannot be right about a register that carries one. Every gate
followed from that:

| gate | where | effect on a function with a `cellnew` |
|---|---|---|
| the driver | `run_frame_code`, `if proto.plain` (`3216`) | every instruction went through `step` (`3583`) |
| calls and returns in the loop | `run_fast_frames` (`3550`), `quick_ret` (`5309-5311`) | no quick call into it, no quick return to it |
| a native body's host | `Host::run` (`1343`), `quick` (`1560-1565`) | no fast loop between resume points, no quick instruction |
| cig-compile's generator | `crates/cig-codegen/src/body.rs:3936-3941`, `3964-3967`; `flow.rs:104-105` | an instruction touching the `A` of a `cellnew` is left to the VM, and none of the function is `Quick` |
| the generator's typed entries | `qualify.rs:256-269`, `388` | a function with a captured variable, or one that makes a closure, gets none |

The general path's `getfield` (`4037-4057`) read the site's hint and never
called `learn` (`6598`), as the quick and fast paths do. That is the second
half of #335: 150 misses in 150 reads of a shaped map's int field, and 22,483
of cigo's 48,462 failed guesses (46.4%) in functions with a cell.

### What it cost

**The general path.** A turn of a loop in a function; the one with a cell has
its `cellnew` in a branch that never runs.

| a turn of | plain | with a cell | where the difference is |
|---|---:|---:|---|
| a loop with no statement | 78 | 595 | `run_frame_code` +266, `int_at` +111, `get_abs` +96, `put` +41, drops +40, `set_abs` +30, `run_fast` -78 |
| `t = i` | 133 | 891 | `run_frame_code` +492, `get_abs` +128, `int_at` +111, `set_abs` +60 |
| `t = t + i`, over the first row | +44 | +443 | |
| `t = r.value`, over the first row | +98 | +444 | |
| `stick s = i; t += 1` | 208 | 1,325 | |

#335's 133 against 890 is the second row: its "empty loop" has one assignment in it.

**Making a closure.** A turn makes one and drops the one before.

| made in a loop | instructions | blocks | bytes |
|---|---:|---:|---|
| captures nothing, in a plain function | 731 | 2 | 112 + 16 |
| captures one local that has its cell already | 799 | 2 | 112 + 24 |
| captures three such locals | 881 | 2 | 112 + 40 |
| a new local and a closure over it each turn | 2,606 | 3 | 112 + 48 + 24, #302's three |
| three new locals and one closure over them | 4,074 | 5 | 112 + 40 + 3 x 48 |

- `closure` is not in the fast loop. Of the first row's 731, 447 are leaving
  the loop and coming back (`run_frame_code` 201, `run_fast` 194,
  `run_fast_frames` 52). The allocator is 105 and the drops 104.
- A capture more is 41 instructions and 8 bytes.
- The fourth row is mostly not the closure. Its loop's function has a cell, so
  the whole turn is on the general path: the same loop with a cell and no
  closure costs 1,117 more than the plain one.

**Reading and writing a captured variable,** over the same loop on a plain
local:

| | inside the closure | in the function that owns it |
|---|---:|---:|
| read | +8 (`getup`, in the fast loop) | +2 (the owner's turn is 1,325 against 208) |
| write | +414 (`setup` leaves the loop: `run_frame_code` 157, `run_fast` 142, `run_fast_frames` 52) | +297 (any assignment on the general path) |

Calling a closure that has one upvalue costs 130 more than calling one with
none: its list is counted, pushed and popped.

**`bench/compute/closures.cig`** is 285,730,735 instructions for 100,000
turns, 2,857 a turn: `run_frame_code` 999 (35%), `run_fast` 740,
`run_fast_frames` 493, the general path's register traffic 251, drops 182, the
allocator 154. It asks for 3.0 blocks a turn, of 112, 48 and 24 bytes. Its
captured variable, `roll n = start`, is never assigned. The 2026-11-23 census
counts 21 bytecode instructions a turn on that day's tree
(`docs/research/data/census/report.md` in otmof-ops/cig-compile).

**cigo's start** (`orchestrate.cig -- --version`, cig-orchestrator `e0c21a7`,
69,122,188 instructions):

| | count |
|---|---:|
| functions in the module | 1,038 |
| that have an upvalue | 744 |
| that have a `cellnew` | 88 |
| `closure` instructions, and those the start runs | 1,037 and 662, the top level's children |
| `cellnew` instructions, and those the start runs | 1,104 (920 in the top level) and 921 |
| functions entered | 14: the top level and 13 of its 662 children (2.0%) |
| blocks asked for | 33,486 (10.9 MB), 11,747 freed |

The start makes 662 closures and 921 cells to call 13 functions. #335 says 20
functions of cigo carry a cell. By `plain`'s test it is 88; the issue does not
say how its 20 were counted.

## What the others do

**1. Open upvalues (Lua, Wren, QuickJS-ng).** The captured variable stays in
its stack slot while its scope lives. The closure holds a small object that
points at the slot, and at scope exit the value moves into it.
- Lua: `UpVal` (`lobject.h:627-640`), `luaF_findupval` (`lfunc.c:87`),
  `luaF_closeupval` (`lfunc.c:193`). Wren: `ObjUpvalue`
  (`src/vm/wren_value.h:178-195`), `captureUpvalue` and `closeUpvalues`
  (`src/vm/wren_vm.c:244-301`). QuickJS-ng: `JSVarRef` (`quickjs.c:471-499`),
  `close_var_ref` (`17808-17831`).
- **Reject.** A pointer into the stack is not safe Rust, and a callback runs
  in a machine of its own ([lua.md](lua.md), entry 4). A variable that is
  fresh each turn must also be closed each turn (Wren's `CLOSE_UPVALUE`,
  `wren_vm.c:1209-1213`; QuickJS-ng's `close_lexical_var`,
  `quickjs.c:17845-17857`), so a loop that makes a closure a turn still
  allocates an object a turn for each captured variable, as `cellnew` does.

**2. The closure holds its capture list inline (Lua, Wren).** `LClosure` ends
in `UpVal *upvals[1]` (`lobject.h:654-658`) and `ObjClosure` in a flexible
array (`wren_value.h:277-280`): function and list are one block. QuickJS-ng
allocates `var_refs` apart (`quickjs.c:17596`) and CPython's function points
at a tuple of cells (`Python/bytecodes.c:2443`): three blocks for one captured
variable, as in cig.
- **Adapt.** A length-prefixed tail behind a thin pointer is not safe Rust. A
  fat `Rc` to a struct with a slice tail is safe, but it widens
  `Value::Func`'s payload, which a 16-byte value cannot afford
  ([values.md](values.md)). So the list goes inline with a fixed capacity and
  a spill (step B). `crates/cig-native/src/layout.rs` names no field of a
  function, so it touches `src/vm/mod.rs` alone.

**3. Cells known statically, with instructions of their own (CPython 3.15).**
The compiler marks each local as plain, cell or free (`CO_FAST_CELL`,
`Include/internal/pycore_code.h:198-199`), and all three live in the frame's
one array (`localsplus`, `Include/internal/pycore_interpframe_structs.h:52`).
`MAKE_CELL` wraps a slot's value at entry (`Python/bytecodes.c:2368-2379`),
`LOAD_DEREF` and `STORE_DEREF` go through the cell (`2424-2436`), and
`LOAD_FAST` never meets one. One loop runs every function.
- **Adapt, in two sizes.** The small one is built (step C): the registers that
  can carry a cell are static in cig, the `A` of each `cellnew`, so the
  instructions that name one are known at load. The full one, where the owner
  reads its cell with `cellget` and `cellset` and no register ever carries
  one, removes `plain` entirely. It is not taken now: it changes the bytecode
  contract, the verifier and the generator.

**4. `COPY_FREE_VARS` (CPython).** The closure's cells are copied into the
frame at entry, one counted pointer each (`bytecodes.c:2438-2450`).
**Reject.** cig's frame holds one counted pointer to the whole list, which is
cheaper at a call.

**5. A reference made on demand, and a copy where none is needed
(QuickJS-ng).** `get_var_ref` makes the shared reference at the first capture
and keeps it in the frame's table (`quickjs.c:17531-17565`). For a variable
the compiler did not mark captured, it gives the closure a detached copy
(`17566-17578`).
- **The copy: take.** It is entry 6's rule.
- **The lazy cell: reject for now.** It pays only where a block runs without
  making its closure, which is not counted yet.

**6. Captured values inline, by value (Koka, Lean 4).** Koka's closure is a
block header, one word for the code, then the free variables
(`kklib/include/kklib.h:381-386`). Lean's is a header, the code pointer, two
16-bit counts and the fixed arguments (`src/include/lean/lean.h:235-239`,
allocated at `960`). Neither has a cell, because nothing captured is ever
assigned.
- **Take, for a slot nothing can write after a closure took it** (step A). A
  copy of a cig `Value` is the same number or the same counted object, so a
  script cannot tell a copy from a cell nobody writes.

**7. A function that captures nothing is made once (Koka).**
`kk_define_static_function`, in its static form, builds one block and never
counts it (`kklib.h:1390-1397`).
- **Adapt, later.** A pull with no captures could be one ready function value
  a program, read by index. Pulls would stop capturing each other's slots and
  their own. It needs a new instruction: it is step A of [calls.md](calls.md),
  the callee in the instruction.

## The design, and what is built

**Step 0. The general path keeps a map's shape at a field's site. Built.**
#335 proposes it for `getfield`; `setfield` is added here. A field read or
written on the general path finds the field by the site's shape, and where it
has to look the name up, the site keeps the shape, as the fast loop's does.
Native code in such a function finds it there at the next turn.

**Step A. A closure copies what nobody writes after it. Built, in the lowering
alone.**
- **The rule.** A captured slot needs a cell only when some write to it can
  run after a closure captured it. Its declaration counts as a write. A write
  by another function always does, because it runs when that function is
  called. Any other captured slot lies in a register like every variable, and
  `closure` copies it, as `capture` did for a plain register already.
- **How it is read** (`src/lower/cir/shared.rs`). The slot's function is
  walked in the order it runs. A write follows a capture when it stands after
  it, or when a loop inside the slot's scope holds both. A loop around the
  declaration is no such loop: each turn has a slot of its own. A write on
  another branch counts, so the rule may give a cell where no run would need
  one, and never the reverse.
- **Where a pull is made** (`making_order` in `src/lower/cir/lower.rs`). A
  pull's closure is made after the last declaration it reads and after the
  pulls it names, where it used to be made at the head of its block. What it
  captures has its value by then, and is copied.
- **Reads of a copied slot.** The bytecode lowering's `own` and `makes` read
  the rule too, so a copied slot is read in place like any local, with no
  `mov`.
- **What keeps a cell.** A slot written after a closure took it, or by a
  closure. A pull that names itself, whose closure is made before its
  declaration is written. One pull of every ring of pulls that name each
  other. The last two wait for entry 7.
- **A rule that looks simpler is wrong.** "Captured, and stored or captured
  before its declaration" gives no cell to a pull that names itself. Its slot
  is written by a declaration and not a store, and its entry counts as
  declared before its body is lowered (`lower.rs:314-327`, `342`). `fact`
  would capture null in place of itself.
- **Types are as they were.** Inference treats a slot that is `mutable &&
  captured` as dynamic (`src/lower/cir/infer.rs:292`, `712-714`). Narrowing
  that to "captured and stored" would let a never-assigned `roll` keep its
  type. Narrowing it to "has a cell" would lose types: a top-level `stick`
  that a hoisted pull reads has a cell and a static type. Copy propagation
  still passes over every captured slot
  (`src/lower/cir/pass/copy_prop.rs:28`).
- **When the copy is freed.** A cell was given up at the owner's return. A
  copied value lies in a register until something overwrites it, as any local
  does. No value has a drop a script can see, and a script of every kind of
  capture runs the same on both engines.

**Step C. The fast loop in a function that still has a cell. Built.**
- **At load.** Every function has one table of words the fast loop reads. In a
  function with a cell, each instruction that names a register of its cell set
  has the word `Word::LEFT` there, and the general path runs it from its
  decoded form. Such a function had no use for its table before, so there is
  no second one.
- **The word has the op of a `tailcall`.** The loop leaves every `call`, `ret`
  and `tailcall` without looking at what they name, so that word stops it with
  no test of its own, two-word instructions included. An empty word would not
  do: the loop reads the decoded instruction there and runs it, as it does for
  any op its first tier declines (`fast_rest`, `5880-5900`).
- **Which registers an instruction names** is read from the verifier's own
  list (`cig_bytecode::names_register`): its operands and every window it
  spans, so a call's arguments, a loop's four registers and an `interp`'s
  parts. A list of the VM's own could disagree with the verifier's, and that
  would be a wrong result.
- **In the driver.** `run_frame_code` calls `run_fast` for such a function
  wherever the next instruction is not a stop. Its calls and returns stay the
  general path's, which take arguments out of cells and forget the frame's
  cells.
- **What stays exact.** A `steps` touches no register. `cellnew` and the
  loop's `put` still run on the general path, so a cell is fresh each turn. An
  instruction the loop declines has changed nothing. A write to a plain
  register drops the old value at the same instruction on both paths.

**What 0, A and C came to,** in instructions counted on the change against a
build of the same main:

| | before | after |
|---|---:|---:|
| a loop turn in a function with a closure (84.5 in a function with none) | 601.7 | 84.7 |
| a turn that reads two fields in such a function | 1,999 | 357 |
| a turn of a top-level loop that calls a pull which reads a top-level name | 2,382 | 976 |
| `closures`, the whole program | 1 | 0.841 |
| functions with a cell, of 1,833 in 63 scripts (the compute programs, the tests' and the family's tools) | 149 | 27 |
| functions with a cell, of cigo's 1,038 | 88 | 12 |

The other 24 compute programs run 0.981 to 1.000 of what they ran, and the
geometric mean of the 25 is 0.992.

**Step B. One block (#302). Built.**

```rust
enum Capture { Value(Value), Cell(Rc<..>) }                  // 16 bytes, a value's size
enum Held { None, One(Capture), More(Box<[Capture]>) }       // 24
struct CompiledFn { program: Rc<Program>, index: u32, arity: u32, captures: Captures } // 40
struct Function { name: Option<Text>, body: FnBody }         // 56, and 72 with its two counts
```

- **How many variables a closure captures** decided the shape. Every closure of
  the compute programs that captures at all captures one. Of 179 that the
  tests' scripts make, 107 capture none, 57 one, 15 more. Of the 662 cigo makes
  at its start, 218 capture none, 143 one, and 301 (46%) two or more, 52 of
  them nine or more: they are its top level's pulls. So one lies in the closure's own
  block, and more lie in one block beside it, whatever their number. A form
  with two inline would serve one in eight of cigo's and make every closure
  larger.
- **A capture is a value, or a cell where the register carried one.** 1,830 of
  the 1,903 variables those closures capture are plain copies, and each was a
  block of 40 bytes.
- **What a copy cannot do is stated, not worked out.** The first design had the
  loader look for a write (`setup`) through every descendant, to give a
  captured register without a cell a cell after all. cig's lowering writes no
  such module: a slot a closure writes is always shared, by step A's own rule.
  It now refuses to emit one, and the VM ends a module by hand that has one
  with `E900`. No function's code is read before it runs.
- **`Function` is what each engine needs of it.** The tree-walker's has the
  parameters' names and the scope, the VM's has neither. The names were a list
  of strings copied for every closure the tree-walker made; they are the
  syntax tree's own now, shared.
- **Frames** hold the closure itself, with one count a call as before.
- **A chain of closures that capture one another** is dropped no deeper on the
  stack than it was: what a closure captured is guarded as a list's items are
  (`src/drops.rs`).
- **`closure` is made between two runs of the loop,** as calls and returns are.
  It took the general path, 226 instructions to leave the loop and come back.

| a turn that makes a closure of one variable and calls it | before | after |
|---|---:|---:|
| blocks, and their bytes | 3, 168 | 1, 72 |
| instructions | 1,777 | 1,404 |
| cycles | 371 | 257 |
| `closures`, the whole program: instructions, cycles | 1 | 0.835, 0.835 |

**A loop's cost and what ran before it** (#302's second question). mimalloc
hands out a page's blocks from a list, and what the list holds depends on what
the heap did before. The turn above takes 1,404.05 instructions on a fresh
heap, 1,404.15 after 5,000 closures made and dropped one by one, and 1,402.46
after 5,000 held at once. With three blocks a closure the three were 1,776.6,
1,775.7 and 1,769.5. What is left is a tenth of a percent, and neither a list
of the VM's own nor a setting of the allocator's is worth that.

**The top level was never freed.** A compiled function held the interpreter's
global scope, which holds the script's top-level names when it ends, those of
functions among them. So the scope held itself. It no longer does. (On the
tree-walker it does: a function there reads its names from that scope.) Freed
at the end of a run, the largest programs' data would have cost `json-deep` 2.5% of
its instructions, and it already cost others more: a list in a register of the
top level was taken apart value by value just before the process ended. A run
that ends its process leaves both to the system now
(`Interp::ends_with_the_process`): `json` and `regex-ish` run 0.94 of their
instructions, `csv` 0.95, `strings` 0.96, `lists` and `sieve` 0.97.

**Order: 0, A, C, then B.** A came first because it needs no VM change and
shrinks what B and C serve. C came before B because the general path cost a
function several times what the allocator costs a closure.

| alternative | why it lost |
|---|---|
| open upvalues | Not safe Rust across machines, and with a fresh variable each turn they save no allocation when a closure is made each turn. |
| `cellget` and `cellset` for the owner (CPython's form) | The cleanest end state, but a new bytecode contract, verifier rules and generator work. Reconsider at the next module version. |
| cell-touching instructions run inside the fast loop | `FrameRegs::reg` hands out `&Value`. A cell's value is behind a `RefCell` guard, so it needs a third copy of the loop or new arms in the hot `match`. |
| a thin block with a slice tail, in `cig-native` | New `unsafe` for a case a fixed capacity covers. |
| `getup` for values and `cellget` for cells, decided in the bytecode | Splits one arm of the hot `match` in two and changes the format. The run-time match inside the one arm is tried first. |
| `setup` in the fast loop's second tier | `fast_call` has no upvalue list (`6153-6158`): its signature and its two callers in the loop would change. |

**The risk was real.** B edits what the loop's functions are given, and that
moved their code: the same instructions took up to 1.25 times the cycles in one
build and not in the next. Where the loop lies is now the same in every build
([decision 0011](../decisions/0011-where-the-vms-loop-lies.md)). Reading a
closure's captures is out of line, so a call of a function that captured
nothing does not step around it.

## What is left to measure

1. **The instructions run in the functions that still have a cell,** over the
   benchmarks and cigo. If over about a third of them name a cell register,
   the marked table does too little and entry 3's full form replaces it.
2. *(Captures a closure made: counted, in step B.)*
3. *(The sizes after B: in step B, and held by an assertion in
   `src/vm/mod.rs`.)*
4. *(Every program for B against main: no program runs more than 1.013 of its
   instructions, and that much is the longer instructions of decision 0011;
   the geometric mean of 21 is 0.981, and 0.983 of the cycles.)*
5. **`cellnew` run against captures taken of that register.** If cells are
   often made and never captured, entry 5's lazy cell is added.
6. **`setup` run,** over the benchmarks. cigo's start runs none.

## Not settled

- **Capture-free pulls as constants** (entry 7). They would take the cell from
  the functions that keep one for a pull naming itself, and the `getup` from
  every call of a named function.
- **Typed entries for a function whose captures are copied.** The generator
  refuses a function with a captured variable (`qualify.rs:264`) and one that
  makes a closure (`388`). An owner of a captured slot always makes a closure,
  so the two tests move together or not at all.
