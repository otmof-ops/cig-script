# Calls

What a call costs cig, which of its steps the language needs, and what a call
could cost. It is research R1 of
[#339](https://github.com/otmof-ops/cig-script/issues/339), and it carries on
from [#243](https://github.com/otmof-ops/cig-script/issues/243), "cheaper
calls", and cig-compile#32, a call from native code that does not go through
the VM.

## Status

- **Read.** cig-script at `97ad202` and cig-compile at `3b95e5c`; line numbers
  are those trees'. Lua `v5.4.9`, CPython `v3.15.2`, QuickJS-ng `v0.18.0`,
  Wren `0.4.0`, and for LuaJIT [luajit.md](luajit.md), A2.
- **Measured.** `97ad202` built as a release is (static musl, rustc 1.99.1),
  on the bytecode VM with native code off. A figure is user instructions: the
  least of eleven `perf stat` runs, and callgrind for the split, which agrees
  with `perf` to half an instruction on every row. The rows, the small
  programs and the script that makes every figure are in
  [data/calls/](data/calls/).
- **Tried.** Step C of the design, in two forms. Both were counted and
  rejected.
- **The rules every answer is held to.** A script sees the same behavior on
  every engine. `src/vm/` is safe Rust. Memory is counted and freed at once.
  The VM and native code share one value layout.

## The answer

1. **A call and its return are 568 to 737 instructions,** by the number of
   arguments, and 781 in `fib` with its body. Lua 5.4 takes 248
   ([lua.md](lua.md), entry 9).
2. **Nearly half is not the call.** Leaving the fast loop and entering it
   again, twice, is 270 of the 584 of `f1(i)`. The call itself (the checks,
   the depth, the frame, the result) is 145.
3. **That half does not come off by moving code.** Two ways of putting the
   frame switch nearer the loop were built and counted. Each made every tight
   loop slower, and one made the call slower too. Today's split is the best of
   the three.
4. **What is left to take off is what the call does:** finding the callee,
   testing it, and the upvalue list of a function that names itself. That is
   up to 136 of `fib`'s 781, and it is step A, the callee's index in the
   instruction. It comes first.
5. **Two of #339's four call programs make no call.** `richards` and
   `deltablue` hold two `callm` sites and one `callb`, and no `call` at all.
   Their loss to Lua is in index and field traffic and in copies of values
   ([values.md](values.md)). `trees`, which the issue files under allocation,
   is a call benchmark ([allocation.md](allocation.md)).

## The question

On the bytecode `fib`, `richards`, `deltablue` and `dispatch` take 2.60, 2.73,
2.07 and 2.06 times Lua 5.4.6's time (#339's table of 2026-12-20). The last
three stay near that on every path: 2.36, 1.95 and 2.00 warmed, 2.28, 1.65 and
2.00 compiled on a cig built from `main`, 2.96, 1.69 and 2.79 compiled with
the default runtime. `fib` alone drops to 0.70 warmed. Which steps of a call
does the language need (L), which exist only because of how the VM is built
(S), and which serve a rare case on every call (R)?

## What cig does at `97ad202`

### The data

- **Registers.** One `Vec<Value>` a machine (`src/vm/mod.rs:2343`), with
  `cells: Vec<Option<Cell>>` beside it (`2346`). A callee's frame starts at
  the caller's `R(A+1)`, so the arguments are its first registers already and
  nothing is copied (`4519-4527`). It is the register window of Lua 5.0
  (Ierusalimschy et al. 2005, section 7; [lua.md](lua.md), entry 9).
- **The fast loop's window.** The loop indexes a fixed window of 512 registers
  from the frame's base (`5445`). It is a view of the stack and not a copy:
  `run_fast` grows the stack to `base + 512` once for each new depth
  (`3386-3396`).
- **The record.** `Frame` is 64 bytes, `Copy`, and owns nothing (`2127-2159`).
  Tries, burns and upvalue lists are on three side vectors (`2349-2353`).

| field | written at a call | read again | kind |
|---|---|---|---|
| `func: usize` | yes | `top()` after every switch (`3563`), `quick_ret` (`5309`) | L |
| `pc: usize` | the caller's (`5269`) | at the return, as the resume pc (`3540`) | L |
| `site: usize` | the caller's (`5270`) | only when a callee's error is offered to this frame's tries (`2138-2141`) | R |
| `base: usize` | yes | return, `top()` | L |
| `extra: u32` | from `C` | return, to null `R(A+1..=A+C)` (`5336`); the lowering always emits `C = 0` (`src/lower/bc/mod.rs:2380`, `2386`) | R |
| `held_calls: u32` | 1 | return (`5334`); above 1 only after a tail call (`4621`) | R |
| `nest: u32` | 0 | every `steps` (`6043`, `6403-6409`) | R |
| `held_nest: u32` | 0 | written by `tail_here` (`4622`), read at the return (`5330`, `2892`) | R |
| `up: u32` | yes | every entry of `run_fast` (`3412`); return (`5327`) | S |
| `tries`, `burns: u32` | the side vectors' lengths | return (`5306`, `5324`) | R |

### The ordinary call

The path is `run_frame_code` (`3179`), `run_fast_frames` (`3486`), `run_fast`
(`3385`). It serves a caller whose function has no cell and no body. Its
parts, with where each is and what each costs, are the second table of "What a
call costs".

- **The callee is found through a slot.** A pull that any function names,
  itself included, is a captured variable of the function around it
  ([closures.md](closures.md)). So the caller reads the closure into the
  window with `getup`, a `RefCell` borrow and a count up, and then runs `call`
  (`src/lower/bc/mod.rs:2373-2381`). The IR knew the callee (`Kind::CallUser {
  func }`), and the bytecode discards that. A function that calls itself is a
  closure with one upvalue, itself.
- **The fast loop does not run `call` or `ret`.** `run_fast` returns the pc to
  `run_fast_frames`, which reads the decoded instruction and tests its op
  (`3496-3504`), calls `quick_call` or `quick_ret`, reads the top frame, tests
  the floor, the callee's cell and its body (`3537-3556`), and enters
  `run_fast` again: the window-growth test, the frame and its upvalue slice
  found again, the window sliced (`3386-3427`).
- **The return writes the result to the caller's `R(A)`** (`5335`), which
  drops the function value the caller put there: the second half of the count
  from finding the callee.
- **A call charges no step.** A `steps` at a statement mark does: a compare, a
  subtraction and `nest_frame` (`6037-6045`).

### The calls that leave that path

| call | where it goes | what it adds |
|---|---|---|
| caller or callee with a cell, a native entry, a wrong argument count, the run's first frame, a stack to grow, the depth at its limit, an open burn | `call_here` then `push` (`4338-4368`, `4530-4583`), on the general path | `callee()` counts the upvalue list (`5208-5213`), `enter_call`, `grow_to`, the caller's cells forgotten (`4554-4563`). Return through `ret_here` and `release` (`4691-4743`, `2882-2899`). |
| `callm` on a map that holds a function under the name, or on a module | `call_op` (`3813-3837`) calls `Interp::call_method` (`src/interp/eval.rs:1004-1024`). The fast arm needs a built-in method in the site's hint (`6188`), and the hint is set only when `method_slot` finds one (`3825-3827`), so for any other name it declines at once. | `method_slot`, one lookup in the map (`eval.rs:1011`), a clone of the function, `args.to_vec()`, then `call_compiled` (`src/vm/mod.rs:1939-1966`): **a machine of its own** (`2012`), one more Rust frame chain a level, and the result back as `Result<Value, Diagnostic>` ([lua.md](lua.md), entry 21) |
| `call` of a value that is not a compiled function of this program | `call_op` (`3763-3776`) | the arguments cloned into a `Vec`, then `Interp::call` |
| `callb`, and `callm` on a built-in method | the fast loop's second tier (`6169-6215`), arguments in place | a built-in that calls back is the general path's (`3777-3799`), and its callback runs in a machine of its own |
| `tailcall` | `tail_here` (`4600-4681`), always the general path | It closes burns, moves the arguments down, and **holds one more call of depth** (`4621`), so `E506` falls where the tree-walker's does. (L) The lowering emits none: `snuff f(x)` is a `call` and a `ret`, and only assembled bytecode reaches `tail_here`. |

- **A burn.** A return with one open closes it first (`4699`), and `quick_ret`
  declines (`5306`).
- **An observer.** A recording runs a second copy of the driver
  (`ret_here::<true>`, `3086`), so the ordinary loop tests nothing for it. Lua
  tests `L->hookmask` at every return (`lvm.c:1764`).
- **A backtrace.** A cig error names the one place it was raised. A frame
  gives nothing for a trace.

### Native code

**A typed entry** is one Cranelift function a specialization: `(ctx, one
scalar an argument) -> (status: i32, value: i64)` (cig-compile
`crates/cig-codegen/src/lower.rs:6-11`, `126-132`).
- **Entry to entry** is a direct machine call already (`emit_call`,
  `lower.rs:973-1094`), with the depth counted down in `ctx.depth_left`.
  Entries are compiled from the IR, so `fib`'s 0.70 needs no new instruction.
- **VM to entry** is `call_native` (`src/vm/mod.rs:4395-4458`): a search of
  the function's rows by the arguments' types (`src/vm/native.rs:919-943`), a
  stack-room test (`native.rs:1317`; 4,096 bytes a call,
  `crates/cig-native/src/format.rs:68`), `enter_call`, and a new 80-byte
  `Context` (`crates/cig-native/src/context.rs:8-72`). An entry never resumes:
  a non-zero status is an error or the spent budget (`native.rs:1083-1128`).
- **`cig cherry warm` gives `fib` an entry only when its argument is a
  constant in the script.** With the argument read from `args` there is
  nothing to warm.

**A body** runs on the VM's frame (cig-compile `body.rs:4-12`). `call` is
`Class::Call`; `ret` and `tailcall` are `Class::Exit` (`body.rs:3932-3933`). A
call is left to the VM, or carried: `Host::run` (`src/vm/mod.rs:1298-1392`)
reaches `call_through` (`1030-1067`), which tests the stack for 65,536 bytes
(`format.rs:73`), calls `quick_call` or `call_here`, and starts
`run_frame_code` again under the body with a floor. A callee's body is entered
from that inner driver with a new `Context` and a new host (`2677-2730`). So
native code never calls a body directly. cig-compile#32 lists that first among
what is left, with `closures` losing 33% when every function has a body.

## What a call costs

Instructions for the call and its return, over the same loop without it. The
loop is inside a function, and its turn is 208.

| call | instructions | note |
|---|---:|---|
| `f0()` | 568 | |
| `f1(i)` | 584 | |
| `f2(i, i)` | 635 | 51 an argument from the second on: one `mov` |
| `f4(i, i, i, i)` | 737 | |
| `f1(i)` from the top level | 570 | |
| through a local, `stick g = f1; g(i)` | 577 | no `getup`, one more `mov` |
| a lambda in a local that captured nothing | 540 | a lambda has no `steps` |
| a closure that captured one local | 670 | 130 more: its upvalue list counted, pushed and popped |
| one level more, `pull t1(a) { snuff f1(a) }` | 654 more | a `call` and a `ret`, not a `tailcall` |
| `xs.len()`, `callm` on a list | 260 | in the fast loop: `fast_call` 127, the loop 82, `l_len` 32, a drop 19 |
| `w.len()`, on a string | 283 | `s_len` 53: it counts characters |
| `xs.get(1, 0)` | 380 | |
| `int(i)`, `math.abs(i)`, `callb` | 280, 269 | `fast_call` 91, the loop 80, `call_builtin` 45, `check_arity` 25, the body 31 and 20 |
| the callee has a cell it never makes | 1,440 | 708 for the same callee without one: its body runs on `run_frame_code` |
| the caller has a cell | 1,063 | `run_frame_code` 436, `call_here` 190, `set_abs`, `get_abs`, `write_result` and `release` 189 |
| a callback from a built-in, `xs.map(f1)` | 1,164 an element | a machine of its own each call: `run_frame_on` 365, `run_frame_code` 171, the register and cell vectors resized, one block made and freed |
| `fib`, a call with its body | 774.5 | from `fib(25)` to `fib(26)` and to `fib(27)` |
| `fib` as a typed entry, body included | 49.0 | |

A method called on its receiver alone and a builtin called with one
argument no longer take a window (cig-script#243): `callm.l` and
`callb.l` name a list of operands in the function's table, read the one
operand where it lies and write the answer to the slot it is stored
into. Counted against the build before them, in instructions a turn of a
top-level loop over the empty one: `xs.len()` 316.8 to 254.8 (the two
moves are gone from the fast loop, 137 to 33; the second tier is 181 for
128, a function of the form's own behind `fast_call`), `len(xs)` 344.8
to 228.7 (`call_builtin` and `check_arity`, 70 in the row above, are not
called: the tier checks the count and calls the builtin itself), `str(n)`
672.8 to 554.7, `int(a)` 430.8 to 311.8. A call of two or more operands
keeps its window (`xs.get(1, 0)` above, `a.starts_with("a")` 417.9): a
builtin takes its arguments side by side, a window has them so for one
first-tier move each, about 40 instructions, and standing two operands
side by side for a list form came to more (`xs.contains(3)`: 286 of the
VM's own as a window, 318 as a list form).

**The builtins behind the dearest forms** (cig-script#339's shared
losses; the same count, musl build, against the build before, each
without the `mov` below): `str(n)`
554.7 to 410.5 (its text is written once: it was a `String` and its
block, then the value and its block), `xs.contains(3)` 490.8 to 386.8
(two ints are compared where they are met: `equals_in` was called an
item), `a.slice(0, 1)` 943.2 to 612.5 (no list of the characters, no
`String`, and one character is the thread's string for it), `xs == [1]`
620.2 to 471.7 (a comparison of two lists took a block for the pairs it
had seen; it keeps a pair now only from where a list holds a list).
Two changes to the fast loop went in with them:

- **`mov` written by `copy_into`** (the two registers parted at the
  higher one): 34 instructions for an int became 19, a turn of a loop
  over a list of ints 169.9 became 154.9 and of a range 133.8 became
  118.7, `yes and n > 3` 214.8 became 186.8, and no form of the 51 is
  dearer for it. A first version that also handed `put_result`, which
  `fast_call` uses, to a helper cost `s + s` 12 instructions:
  `build_str`'s closure left the string arm again.
- **`xs + ys` of two lists in the second tier,** behind the string arm's
  way out and marked cold as the list forms are: 1,363 to 729, `s + s`
  332.6 to 322.6 (the closure is part of both copies of `fast_call`
  now), and ten forms that pass through `fast_call` pay one instruction
  each (`-n` 100.7 to 101.7, the most at 1.0%; the four `len`s, `int(a)`,
  `a.upper()`, an interpolation and the two literals 0.2% to 0.4%).

Three more were built and counted, and are not in the tree:

- **The shape kept at a window `callm`'s site,** as `callm.l` keeps it
  (a map of a shape the site has met with no key of the method's name
  is not searched for a function under that name): `m.get("k", 0)`
  520.9 to 474.9 and `m.has("k")` 484.8 to 438.8, nothing dearer. Not
  taken with these; nothing found against it.
- **`try.enter` and a plain `try.leave` beside the fast loop,** where
  `call` and `ret` switch frames (the tiers have no way to a frame's
  open tries): 827 to 590 for a `try` that raises nothing, and 1.011
  times `fib`'s instructions, 1.005 `closures`', 1.004 `dispatch`'s:
  every call and return met one more compare. Rejected as built; the
  two instructions would have to be reached through the way out that
  is there already.
- **`push_int` as digits written once and appended in one piece:**
  rejected. A piece appended by `push_str` has to be a `&str`, which in
  safe Rust is `from_utf8`'s walk of it, and the append is a call of
  `memcpy`: about 50 instructions more for a number of three digits
  than a `push` a digit (`words` on the tree-walker 1.009, `strings`
  1.005).

The two rows with a cell are `97ad202`'s. The fast loop has since been given
the functions that have one ([closures.md](closures.md), step C). The row of
the callback is of the same day: a built-in now makes all its calls on one
machine, which takes 617 instructions off each element.

**The split of a plain call,** by machine instruction, each named by the cig
source line it was compiled from. The kinds are the question's: L the
language, S the VM's structure, R a rare case.

| part | where, and its kind | `f0()` | `f1(i)` | `f2` | `f4` | `fib` | of `fib` |
|---|---|---:|---:|---:|---:|---:|---:|
| the fast loop left and entered again, twice | `run_fast_frames`, `run_fast`: S | 278 | 270 | 274 | 282 | 304 | 38.9% |
| fetch and dispatch of the added bytecode, and the moves (in `fib` its body too) | the loop's arms | 93 | 109 | 145 | 217 | 186 | 23.8% |
| the callee found: `getup`, the function counted up, the old one dropped | `6067`: S | 36 | 47 | 58 | 80 | 39 | 5.0% |
| the callee checked: a function (L), compiled and of this program (R), loaded (R), the arity (L, `E401`), no native entry (R), its registers there | `quick_call`, `5236-5254` | 50 | 50 | 50 | 50 | 50 | 6.4% |
| the frame pushed (the pc L, the rest as the table of fields), and its upvalue list (S) | `5262-5273` | 31 | 31 | 31 | 31 | 54 | 6.9% |
| the frame read and popped: the floor, an open burn, the caller's cell, the tries, the held nesting (R) | `quick_ret`, `5292-5333` | 28 | 28 | 28 | 28 | 52 | 6.7% |
| the result moved to the caller | `5313-5335`: L | 21 | 21 | 21 | 21 | 21 | 2.7% |
| the depth counted, in and out | `try_enter_call`, `src/interp/eval.rs:974-980`: L, `E506` | 10 | 10 | 10 | 10 | 10 | 1.3% |
| `steps` and loop nesting | `6037-6045`: L | 9 | 9 | 9 | 9 | 18 | 2.3% |
| registers past the arguments set to null, and the `extra` row | `5259-5261`, `5336`: S and R | 8 | 5 | 5 | 5 | 14 | 1.8% |
| a journal or a hook | | 0 | 0 | 0 | 0 | 0 | 0 |
| not placed (in `fib` the start, 7 a call, and arithmetic helpers) | | 4 | 4 | 4 | 4 | 33 | 4.3% |
| **all** | | **568** | **584** | **635** | **737** | **781** | |

- **`fib`'s column is the whole run over its calls:** 189,684,661 instructions
  and 242,785 calls. #243's 781 for "a call and its return" is still the
  figure.
- **The null fill is gone as a cost.** [lua.md](lua.md), entry 17, counted
  about 119 a call in `fib`. It is 14 now.
- **A function that names itself pays for its upvalue list:** 47 a call, the
  difference in the two frame rows.
- **Earlier counts.** A call and return were 1,386, then 1,200, then 781
  instructions ([lua.md](lua.md), entry 9), and 900 for a one-parameter
  function against Lua's 162 and `luajit -joff`'s 61 ([luajit.md](luajit.md),
  A2). `fib` took 5.35 times Lua's time, then 2.60.
- **`richards` is 54,246,685 instructions and makes no script call.** 77% is
  `run_fast`, on `tasks[i].pri` and its like. `deltablue` is the same shape.

## What the others do

**1. Lua 5.4: call and return are arms of the one loop.** `OP_CALL` calls
`luaD_precall` and jumps to `startfunc`; `OP_RETURN1` relinks `ci` and jumps
to `returning` (`lvm.c:1681-1697`, `1763-1791`). No function is left or
entered. **Reject, counted twice** (step C): the loop's own code gets worse
when the frame switch lives in its function.

**2. Lua 5.4: no fill.** `luaD_precall` nulls only missing parameters
(`ldo.c:632-633`). **Reject now.** The fill is 5 of the 584 instructions of a
call, 14 of `fib`'s 781 and 0.85% of `trees`. Skipping it needs a second
dataflow pass in the verifier and a change to the lowering's `cellnew` before
`loadnull`, for under the 2% this study set as its floor.

**3. Lua 5.4: depth is the stack check.** A Lua-to-Lua call counts no depth;
the stack limit (`luaconf.h:749`) and the C-stack count in `ccall`
(`ldo.c:654-659`) bound it. **Reject.** `E506` is raised at the 4,000th call
on every engine, tail calls and callbacks included. The compare and the count
stay: 10 instructions.

**4. LuaJIT: the frame link in two value slots** ([luajit.md](luajit.md), A2).
It is 53 instructions because nothing is derived twice. **Reject the layout:**
a slot that is not a `Value` inside `Vec<Value>` needs `unsafe` in `src/vm`,
and it changes the layout native code reads. **Adapt the lesson:** a record of
what the return needs and no more (part F).

**5. CPython 3.15: the guard chain, then an unchecked push.**
`CALL_PY_EXACT_ARGS` is `_CHECK_PEP_523`, then function version, argument
count, stack space and recursion remaining, then `_INIT_CALL_PY_EXACT_ARGS`
and `_PUSH_FRAME` (`Python/bytecodes.c:4659-4669`, `4485-4490`, `4596-4642`).
The interpreter does not recurse: `_PUSH_FRAME` swaps `frame` and reloads the
instruction pointer. The form is reached by counters and rewritten bytecode
(PEP 659). **Adapt, without the counters.** cig knows more at this point than
CPython does: the IR marks a call of a named function. An instruction that
carries the callee's index needs no guard, and its arity is the verifier's to
check at load. For a call through a value, the site's `hints` cell can hold
the last callee's index. Rewriting shared bytecode is rejected.

**6. CPython 3.15: header and locals on one data stack, in chunks.**
`_PyInterpreterFrame` (`Include/internal/pycore_interpframe_structs.h:29-52`)
is bumped off `datastack_top`
(`Include/internal/pycore_interpframe.h:371-382`); a full chunk links a new
one (`Python/pystate.c:3193-3238`), so no frame moves. `_PyFrame_Initialize`
stores about eleven fields and fills the locals with NULL
(`pycore_interpframe.h:187-216`). **Reject the chunks:** cig addresses
registers by index, so a grown `Vec` needs no fix-up. **Reject the header in
the stack,** as entry 4. Its countdown `py_recursion_remaining`
(`bytecodes.c:4611-4613`) is cig's depth count in another form.

**7. CPython 3.15: the return clears the frame.** `_RETURN_VALUE` unlinks,
clears every local and resumes at the caller's `return_offset`
(`bytecodes.c:1573-1589`). **Reject.** cig moves the result out and leaves the
rest to the next write, which is cheaper.

**8. QuickJS-ng: one native recursion a call.** `OP_call` calls
`JS_CallInternal` (`quickjs.c:18545-18556`). It polls an interrupt countdown
(`18094`), sizes one `alloca` for arguments, variables and stack
(`18141-18154`), fills variables with `undefined` (`18168`) and links a
`JSStackFrame` (`18182`). Depth is the C stack's (`18144`). **Reject.** It is
the shape of cig's method call on a map, and it is the slow one.

**9. Wren: a method call is a frame switch in the same loop.** `CALL_n` finds
the method in the class's table by symbol, and for a block calls
`wrenCallFunction` and `LOAD_FRAME` (`src/vm/wren_vm.c:982-1084`). The
receiver is slot 0 and the arguments follow in place
(`src/vm/wren_vm.h:178-196`). `RETURN` writes the result to the frame's first
slot (`wren_vm.c:1215-1257`). **Take, when a program is found that needs it**
(part B). It breaks one thing: today the registers above a `callm` row survive
the call. The verifier's rule on reads after a call must then hold for `callm`
as for `call`, a format change the generator's `live.rs` and `flow.rs` must
follow.

**10. Wren: a 24-byte record in a growing array.** `CallFrame` is `ip`,
`closure`, `stackStart` (`src/vm/wren_value.h:283-296`), and a grown stack
rebases every frame's pointer (`src/vm/wren_value.c:190-231`). **Adapt.** With
Lua's `CallInfo` it shows that a separate record costs little when it is
small. Wren has no depth limit and no budget, so its record is a floor and not
a target.

**11. Lua 5.0: the register window and two parallel stacks** (Ierusalimschy et
al. 2005, section 7). **Taken already:** it is cig's design.

## The design, and its order

**Make the callee known where the compiler knows it.** A is first. C is
closed. D is dropped by its own measure. The others wait for the counts named
below.

**A. `callf A, B, F`: the callee in the instruction.**
- **What it means.** `R(A)` receives the result, `R(A+1..=A+B)` are the
  arguments, `F` is the function's index. `callf` does not read `R(A)`. In one
  word the three have 8 bits each, so a module of more than 256 functions
  needs the two-word form: cigo has 1,038.
- **Which calls.** Those of a pull that needs no closure. That is the largest
  set of pulls in which each member's captures are only the slots of pulls it
  calls with the right number of arguments, and those pulls are members too.
  Members drop those captures, and the captures of the functions between are
  worked out again. `fib` is in it. Two pulls that only call each other are
  both in it, where a rule that starts from "captures nothing" would admit
  neither.
- **The verifier** checks `F` and `B == arity(F)` at load. A known call with
  the wrong count keeps `call`, so `E401` is raised when it is reached, as
  now.
- **At run time:** loaded, no native entry, registers present, depth, push. No
  closure read, no borrow, no count on the function value, no upvalue push, no
  tag or program test. In `fib` those are up to 136 of 781 instructions: 39 to
  find the callee, 50 to check it, 47 for the upvalue list.
- **What goes with it.** A pull whose every use is a `callf` needs no
  `closure` and no declaration, which saves the closure's blocks each time its
  block is entered. The top level is the exception: it reads every name it
  declares for `--light` (`src/lower/bc/mod.rs:758-785`). The functions that
  have a cell only for a pull naming itself lose it
  ([closures.md](closures.md)).
- **The index does not exist when the call is lowered.** Module numbers are
  the pre-order of the tree of children, known when lowering ends
  (`bc/mod.rs:179-183`, `216-217`, `2356-2357`), and a call of a pull declared
  later names a function not lowered yet. Either functions are numbered by a
  walk of the IR before lowering, held to the lowering's own order by an
  assertion, or every `callf` is emitted in two words and patched.
- **Files.** `crates/cig-bytecode` (op, decode, verify), `docs/BYTECODE.md`,
  `src/lower/bc/mod.rs:2373`, the capture analysis in `src/lower/cir`,
  `src/vm/mod.rs` (a `quick_callf`, the general path) and the recorder at
  `src/vm/feedback.rs:476-483`, which reads the callee from `R(A)` today and
  must take `F`. In the generator every arm on `Op::CALL`: `flow.rs:213`,
  `247`, `live.rs:257`, `types.rs:375`, `509`, `1052`, `guess.rs:303`,
  `body.rs:3814`, `3878`, `3932`.
- **What a script could see.** Nothing found. Today the closure is written
  into `R(A)` before the call and drops what was there. Under `callf` a dead
  value in `R(A)` lives until the return. `check_alloc` tests one request
  against the ceiling and counts nothing live (`src/value.rs:551-562`), so a
  stale value cannot move `E514`.

**B. `callm` on a map-held function as a frame switch** (entry 9). The site's
`sites[pc]` cell (`src/vm/mod.rs:322-327`) keeps the shape and the place of
the function, as it does for `getfield`. The upvalue list is owned, since the
map may change during the call. **Its benefit is not established:** `richards`
and `deltablue` have no such call, and `dispatch` is not counted yet.

**C. The frame switch nearer the loop** (entry 1). **Tried in two forms and
rejected.** Ratios are counted user instructions over today's, on the 25
programs of `bench/compute`:

| form | calls | tight loops | geometric mean of 25 |
|---|---|---|---:|
| the whole fast loop inlined into the function that switches frames | `fib` 0.967, `closures` 0.960 | `loop` 1.095, `mandel` 1.104, `fannkuch` 1.065, `nbody` 1.066 | 1.016 |
| the loop's body in that function, and the switch (`quick_call`, `quick_ret` and the tests after them) a function of its own, handed its state behind one pointer | `fib` 1.078, `trees` 1.060, `closures` 1.033 | `loop` 1.050, `spectral` 1.045, `mandel` 1.040, `deltablue` 1.035, `fannkuch` 1.031, `richards` 1.023, `nbody` 1.013 | 1.018 |

In the second form no program is below 0.995. The loop's own code gets worse
when anything else lives in its function. Today's split, the loop in a
function that knows nothing of frames and the switch around it, is the best of
the three.

**D. No fill for a function the verifier marks clean** (entry 2). **Dropped:**
the fill is under 2% of every program counted.

**E. Upvalues read where the closure lies.** On the quick path the callee's
closure stays in the caller's `R(A)`, the register below the callee's base,
for the whole call: nothing writes it while the callee runs, since a quick
caller has no cell, a callback runs on a machine of its own and `Context`
holds no upvalue pointer. `Frame::up` gets a third state, `IN_CALLER`, and
`run_fast` borrows the list from the slot below the base. It removes the count
and the push and truncate on `Machine::upvals`.
- **`tail_here` needs two new arms.** On a frame in state `IN_CALLER`, today's
  arm finds no list to replace and leaves `up` as it was (`4629-4647`): a
  closure tail-called from a closure would read the first one's cells, with no
  error. `IN_CALLER` with a new list pushes it, and with none sets
  `NO_UPVALS`.
- **`Frame::up` is read in eight places,** and each learns the third state:
  `1100`, `1239`, `2503`, `2889`, `2931`, `3412`, `4626`, `5327`.
- **Its cost.** Each entry of `run_fast` finds the list through the value's
  tag, the function, its body's tag and the list, where today it is one
  indexed load (`3412-3416`).
- **It serves only a callee that still has upvalues after A.** A closure with
  one upvalue costs 130 more to call than one with none.

**F. A 32-byte record.**

```rust
#[derive(Clone, Copy)]
struct Frame {      // 32 bytes, align 4 (64 today)
    func:  u32,     //  0  index into Program::funcs
    pc:    u32,     //  4  where it goes on
    base:  u32,     //  8  R(0) in the register stack
    up:    u32,     // 12  NO_UPVALS, IN_CALLER, or an index into Machine::upvals
    tries: u32,     // 16
    burns: u32,     // 20
    nest:  u32,     // 24
    extra: u16,     // 28
    flags: u16,     // 30  bit 0 HELD: Machine::held has an entry for this frame
}
```

- `site` goes. On the error path it is `pc - 1`, or `pc - 2` when `code[pc -
  1]` is the second word of a wide call (`333-334`).
- `held_calls` and `held_nest` move to a side vector that only `tail_here`
  pushes. A return tests one bit.
- The `u32` indices need the verifier to bound `reg_count` so that 4,000
  frames fit. That bound is not checked here.
- **What it is worth is not counted.** The frame's push and pop are 59 of a
  call's 584 today. Moving the record into the register stack is rejected
  (entries 4 and 6), and entry 10 shows the separate record is not what
  separates cig from Lua.

### Native code

A body may call a body directly when the callee is in the instruction (A): no
guess and no layout of `Function` is needed. The VM's frames stay the only
truth: a body runs on the frame the VM made (cig-compile's decision 0008,
section 1).

**N1. Two helpers and two stops.**
- `Helpers::call(ctx, pc) -> u64` does what `quick_callf` does and returns the
  address of the callee body's first resume point. It returns 0, with nothing
  changed, when the call is not quick, the callee has no body, or the native
  stack has no room. The body then stops at the call, and the VM's own
  instruction makes it or raises `E506` or `E401`.
- The caller writes its held registers to the frame first, calls the address
  with the same `ctx`, and reads the stop:

| the callee's stop | the caller does |
|---|---|
| `Returned` (new): its `ret` ran through `Helpers::ret`, and the result is in the caller's `R(A)` | reads `ctx.frame` and its held registers again, as at a resume point, and goes on |
| `At(pc)`: a failed guess, an instruction it has no form for, a step mark with no step left | calls `Helpers::left(ctx, stop)`, which writes the callee frame's pc and counts the miss, and returns `Switched` (new) |
| `Switched`, `Raised`, `Defect` | returns it unchanged |

- **The driver** on `Switched` or `Returned` reads `top()` again, where it
  goes on at a pc of the frame it entered today (`3201-3205`).
- **Steps and depth are exact by construction.** Caller and callee take from
  the one `ctx.steps_left`, and a mark without a step is a leave at that mark,
  which the bytecode raises as `E515`. `Helpers::call` uses `try_enter_call`.
- **A leave in the callee** unwinds every native frame above it with
  `Switched`. Each of those frames is whole in the VM at the pc after its
  call, which is a resume point of its body: the generator makes one after
  every `call` (`flow.rs:247`) and has to after every `callf`.
- **Files.** `crates/cig-native/src/loader.rs` (the stop table, `Helpers`, an
  interface version), `src/vm/mod.rs` (the host follows the frame on top,
  where it holds one `proto` and `base` today, `2716-2727`), the generator's
  `body.rs` and `plan.rs`.

**N2. A body calls a typed entry.** The same `ctx` serves: an entry ignores
`frame`, `helpers` and `host`. Arguments held as proven scalars pass with no
test. The entry's address comes from a table reached through the context. A
non-zero status goes to a helper that is the tail of `Native::run`
(`src/vm/native.rs:1083-1128`), so the VM and the body raise the same error.

**N3. The frame pushed inline,** once F has made it 32 bytes and
`cig_native::layout` states it. Only if N1's two helper calls measure as the
cost.

### Weighed and not taken

Each entry above gives its own reason. Three more:

- **A destination register in `call`.** The lowering can place `R(A)` at the
  destination with no VM change. That is counted first.
- **A site cache for `call` through a value, without A.** It keeps the closure
  read, the count and the upvalue push that A removes.
- **`call` and `ret` as arms of the loop's first tier.** Two added arms there
  cost `mandel` and `loop` 4% (the comment at `src/vm/mod.rs:6162-6166`), and
  both forms of C lost.

### Risk

- **A and B change the bytecode format.** The verifier, the generator's
  liveness and the VM change together.
- **A changes what closures capture.** A value's lifetime moves, and the
  differential suite is the check.
- **N1 nests native frames.** The stack-room test moves from once an entry to
  once a direct call.

### What #243 proposed

| proposed | state at `97ad202` | verdict |
|---|---|---|
| arguments in place, a record that owns nothing, tries and burns on side lists | done (#236, #238) | |
| call and return without the driver's general path | done for functions with no cell (`run_fast_frames`) | as far as it goes: both forms of C lost |
| skip the null fill | not done | not worth doing: 5 to 14 instructions a call |
| bookkeeping limited to return address and base | not done: 11 fields, 64 bytes | the half that is rare-case work (F) |
| no record except where a try or burn needs one | not done | not worth doing (entries 4 and 10) |
| the callee's clone | gone | the count on the function and the upvalue list's remain (A, E) |
| a call and return under 400 instructions; `fib` under 3 times Lua | 568 to 737, and 781 in `fib`; `fib` is 2.60 | A, then count again |

## What is left to measure

1. **Calls by path in `dispatch` and `closures`:** `quick_call`, `call_here`,
   `call_native`, `call_compiled` reached from `callm`, `call` of another
   value. The counters at `5275` and `5340` exist in test builds only and need
   a feature gate. If `callm` to `call_compiled` is over a tenth of
   `dispatch`'s calls, B is built. Under one in a hundred, B is dropped.
2. **The share of calls that A serves,** by the rule above, a program. Under a
   fifth in the programs that lose on every path, A serves `fib` alone and the
   `hints` cache for `call` through a value moves ahead of it.
3. **Calls of a callee that still has upvalues after A,** a program. Nothing
   decides E yet: a floor has to be set before the count, and a tenth of a
   program's calls is proposed.
4. **`mov` into `R(A)` before a call and out of it after,** a call. Over one
   on average, the lowering's placement becomes a part of its own.
5. **`nest_frame`'s instructions a `steps`** in a loop program. `steps` and
   nesting are 9 instructions a call. Over 3% of a loop program, the nesting
   is worked out only when `E515` is worded, which also takes `nest` out of
   the record and of `Context`.
6. **Blocked store-forwards a call** with the three hot vectors staggered, and
   then with the record at 64 and at 32 bytes on that build (the lead in
   #243's comment of 2026-11-15). Under mimalloc the vectors start at the same
   offset in a page, and halving the record moves that too, so the two cannot
   be told apart on an unstaggered build.
7. **A carried call's instructions** (`run`, `call_through`, the inner driver,
   back) against the quick call's, then N1's on a prototype. If N1 is not
   under the bytecode's quick call, N3 is built or calls stay with the VM.
8. **Whether the lowering should emit `tailcall`.** One level of `snuff f(x)`
   costs 654 instructions as a `call` and a `ret`.

## Not settled

- **Whose steps a directly called body's are** in the account that failed
  guesses are set against (`absorb_ctx`, `src/vm/mod.rs:938-948`). No script
  sees it, but the tier chooser does. A count taken at `Helpers::call` and
  `Helpers::ret` would settle it.
- **A register stack that never moves,** reserved once at its ceiling, would
  let native code keep the frame pointer across helper calls. It depends on
  what the ceiling is and what reserving it costs on each target.
- **Whether `Returned` can carry the result in a second register.** It depends
  on the two-register return of
  `docs/research/studies/02-cranelift-back-end-and-regalloc2.md`, entry 7
  (otmof-ops/cig-compile).
- **Whether any value has a drop a script can see,** which is what A's stale
  `R(A)` would move. None is known ([allocation.md](allocation.md)).
- **Whether any block is lowered twice,** a `finally` for one. It would give
  one IR function two indices, and `callf` needs one.
