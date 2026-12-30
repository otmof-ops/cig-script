<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0038: A `try` is found when something is raised

**Status:** accepted and built, 2026-12-30 (#388: experiment E27, idea I203).

- Related: [0029](0029-a-frame-is-one-word-until-somebody-looks.md) (a call has a frame when somebody looks)

## Context

Each `try.enter` made a record: which handler it is, how many loops the function is in there, how many burns are open, and what a `finally` goes on to. Each `try.leave` took it away. When an error came, the records said who takes it.

Hardly any `try` sees an error, and each one paid for the record. Machine code had to ask the interpreter for both, so a loop with a `try` in it wasn't worth machine code at all.

Other languages keep a table of ranges, and look into it when something is raised. For cig the verifier knows as much: it follows which tries are open at each instruction.

## The decision

### 1. A function is quiet where its code says all that a record would

That is so where, on every way through the function:

- each instruction is reached with the same tries open;
- each `try.enter` is reached in as many loops;
- only an error comes into a `finally` (section 6). What one goes on to that others come into is only known when it begins;
- no burn is opened in a `try`, which would have to close what was left open;
- no `pack` stands in one, which asks whether a `try` is open;
- a handler is opened by one `try.enter`, and what is open is inside its range.

In such a function `try.enter` and `try.leave` do nothing. The fast loop isn't left for them, and mostly doesn't stop at them either: in its own words, one that stands in front of a `steps` or a jump is run in one with that, as two `steps` in a row are.

An error looks in a table of the function, made once when the function is loaded: pcs from and to, the handler, and in how many loops its catch goes on. It's asked with the pc the error was raised at, and in each caller with the pc of the call. Both were asked before too: a `try` whose range doesn't have the pc takes nothing.

### 2. Everything a lowering writes is quiet, but for a burn in a `try` and some a `finally` is in

Of any other function the VM keeps records, as before, for all of its tries. That's a module written by hand, whose code may come to one instruction with a `try` open and without. The function that makes the table finds that out by following the code. It believes nothing about who wrote it.

### 3. One function decides

`cig_bytecode::Quiet::of` says whether a function is quiet and makes the table, for the VM and for whoever compiles the bytecode. A compiler that leaves the two instructions out where the VM waits for them would send an error past its `try`. So neither has an opinion of its own.

From `cig-native`'s interface 16 on, machine code opens and closes no `try` of a quiet function. Where something is raised in it, it comes back with the pc as before, and that's enough.

### 4. A tail call makes room first

A tail call puts the new function into the frame of the old one. It did that before it asked for the room that the new one's registers need. If there was none, the error had the old function's pc in the new function's frame, and the table would have been the wrong one. It asks first now. Such an error is offered to the tries of the function that makes the call, as an error about its arguments always was. Only modules written by hand have tail calls.

### 5. Machine code calls such a function by itself

(Amended on 30 December 2026.) A call that machine code makes leaves a word behind and no frame ([0029](0029-a-frame-is-one-word-until-somebody-looks.md)). So it called functions whose frame is their registers alone, and one with a `try` wasn't among them, since somebody had to make its records. The VM made those calls, and a loop that did little else got no machine code.

A quiet function has no records. An error in it comes back to the machine code that called it as a stop with its pc. The runtime makes the frames of the calls then, finds the catch by the pc, and runs the function on from there. The caller goes on behind its call.

The VM opens a function to machine code where it enters its body the first time, and asks whether anything beside registers belongs to its frame (`Proto::can_be_called`). A `try` with a record does, and one without doesn't. For the same reason a body may have a call of such a function in place ([0018](0018-a-call-in-place-has-a-frame-when-somebody-looks.md)): where an error is raised in there, the runtime makes the frames first and then offers it to them, the innermost first.

### 6. A `finally` is written out, once for each way

(Amended on 30 December 2026.) One `finally` kept records for every `try` of its function. It goes on behind whoever came into it, and only a record that is made then can say who that was.

But the script says what comes next for every way out of a `try`: the end of its block, the end of its `ashtray`, and each `snuff`, `break` and `continue` that leaves it. So the lowering writes the `finally` again for each of them. Such a way closes the `try` (`try.leave 1`), runs its copy of the block, which stands outside of the `try` and of the loops in it, and goes where it was going.

What's left is an error. For errors the block stands where it always did, and nobody else comes into it. So what it goes on to is known as well: the error is raised again. The table says of a pc whether an error raised there goes to a catch or to a `finally`. In a `finally` it waits, in the one record that is still made, until the `try.leave 0` at the end raises it again, or a `break` in the block drops it.

An error can come out of a `finally` that another one waits in. It is raised instead of that one, which is dropped, and maybe there are more of them if the block had a `try` in it. The table says how many are left: as many as there are `finally`s for errors around the `try` that takes it. After `exit()` a `finally` takes what no catch does, so the table has a second answer for that.

**What keeps its one block.** A `try` keeps the `finally` it had, with its records, if

- the copies would have more than 256 statements and expressions together. People write some five to twenty in one, and two or three ways out;
- a function is written in the block. Its copies would be as many functions;
- a burn or a `pack` stands in the `try` or in the block, or the `try` in a burn. Somebody has to close the burn, and that keeps records anyway.

**What it takes.** 312 scripts of this repository and of cig-compile's have 0.3% more instructions, all of them in the 13 with a `finally`. An everyday one that reads records with errors in them has 295 where it had 291. Lowering a script takes 0.2 to 0.6% more machine instructions, and 1.4% more for the largest there is, with 42,000 instructions and one `finally`.

**A script sees none of this.** Each copy has the block's own lines and columns, and its steps are counted as the tree-walker counts them. An error in a copy leaves the `try`, as one in the block did.

**No instruction is new, and none means anything else.** `try.leave 1` closed a `try` before. An older cig runs what this one writes, by its records, and this one runs what an older one wrote. What a home has kept is made again all the same, since the lowering has a version of its own there (11 now).

## What it gives

The interpreter in builds as they ship, in machine instructions. A count is the same in every run.

| a program | before | now | |
|---|---:|---:|---:|
| `try { t += i } ashtray e { … }` in each of a million turns | 593 M | 164 M | 0.28 |
| `try { s += d[i % 5] } ashtray e { … }`, the same | 715 M | 285 M | 0.40 |
| that loop with no `try` | 240 M | 240 M | 1.00 |
| a function with a `try` in it, called in each turn | 353 M | 228 M | 0.65 |
| texts read as numbers, each in a `try`; one in fifty is none | 219 M | 133 M | 0.61 |
| records checked by a function that raises what is wrong | 489 M | 403 M | 0.82 |
| an error in each turn, caught in the loop (three programs) | | | 0.87 to 0.88 |
| the same through five functions, two of them with a `finally` | 777 M | 716 M | 0.92 |
| a `try` with a `finally` in each turn | 382 M | 384 M | 1.005 |
| `bench/compute`, and twelve programs of Are We Fast Yet | | | 0.997 to 1.001 |

And with the `finally` written out (section 6), against the version before that:

| a program | before | now | |
|---|---:|---:|---:|
| a function that counts a variable up, and down again in a `finally`, called in each turn | 2,598 M | 1,434 M | 0.55 |
| a `try` with a `finally` in each turn | 1,288 M | 232 M | 0.18 |
| the same with an `ashtray` that goes on with a `continue` | 1,380 M | 324 M | 0.24 |
| an error in one turn of fifty goes through a `finally` | 839 M | 495 M | 0.59 |
| an error in each turn goes through one | 985 M | 910 M | 0.92 |
| an error in each turn, in a function with no `finally` (six programs) | | | 1.00 to 1.01 |

What is left of a `try` in a loop is what a script pays for any statement: the step of the `try` itself, and the jump over its catch.

A function that has a `try` gets its table when it's loaded. That takes 11 to 19 ns an instruction, a tenth to a quarter of what decoding and verifying it takes (68 to 136 ns, on a laptop that ran slowly to keep cool). Any other function pays nothing.

## What was considered

- **The handlers' ranges alone as the table.** A handler says from where to where its body goes, and that would do for a body that is only left at its end. `break`, `continue` and `snuff` leave it in the middle, and code written by hand may enter it there. So the code is followed.
- **Quiet by the `try`, not by the function.** One `try` with a record keeps records for every `try` of its function. With both kinds in one function an error would have to know which came first, a row of the table or a record. Of the 141 tries in cigo's script one has a `finally`, and in this repository only tests have any.
- **One block for all ways out, and a register that says where it goes on.** That's as long as before, and a few instructions more for each way. But whoever reads the code, a compiler above all, would have every way in go on to every way out: a variable that one of them had written would be anything behind all of them. Copies say it as it is. They're what the compilers of Java and Python write, too.
- **Both a `nop` in the code itself,** from when the function is loaded. Then nobody else in the VM would have to ask whether it's quiet. But a `nop` behind a read says what the read is for: `try { t = o.name }` would have raised the error of a store. Only the fast loop's own words have them as `nop`s.
- **A short door for machine code** to the runtime's records, built first (I198). It makes both ends of a `try` cheaper there, and they'd still be two calls.

## How it's held

- **Each instruction of the tests' scripts raises an error in its turn,** in place of what it did. The run is the same with the table and with a record of every `try`, which a switch of the tests keeps.
- **Random code.** Scripts with tries in loops, calls and catches, run by the tree-walker, by the VM with the table, by the VM with records, and under the tests' bodies, with budgets that end anywhere. And functions that no lowering writes: a `try.leave` left out, a range one instruction off, a jump into the middle.
- **Every script in this repository:** each function with a `try` is quiet, unless it has a burn or a `finally` that keeps its one block.

## What would undo it

A lowering that opens one handler at two places, or puts a `try` where a run can come in different loops. The functions it writes would keep their records, and nobody would notice but by the time they take. The test over this repository's scripts would.
