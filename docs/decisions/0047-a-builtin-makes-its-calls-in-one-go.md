<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0047: A builtin makes its calls of a function in one go

**Status:** accepted and built, 2026-12-30 (#388: idea I240, step 1).

## Context

`xs.map(f)`, `xs.filter(f)`, a key for `sort_by`: every script hands functions to builtins, and most of the lists are short. Ten items through `map` took 500 nanoseconds, compiled or not. Node takes 17 and Python 249.

Counted exactly, on a release build: an item cost 95 cycles in the interpreter and 130 in a compiled program, whatever the function did, and some 600 more were for the builtin's call. The function's own instructions were a tenth of that. The rest was a machine of the VM that was made for each call of the builtin, and for each item a frame, the VM's driver, its loop across calls, its fast loop, and the way back through all of them.

It was worst where it should have been best. A function with machine code took 253 cycles an item, twice as much as one without. To go into a body and out again took a context, a host and a budget each time.

## The decision

The builtin says what it walks and what it makes of what the function gives (`Walk`), and one piece of the VM makes all the calls (`src/vm/again.rs`). There are three ways to make one, and a walk may go from one way to another in the middle:

1. **On the fast loop alone,** where the function has no body and shares no variable with a closure. The registers are a window that the interpreter keeps for this, all null in between, and one frame serves every call. No machine is made. Where the loop comes to the function's `ret`, that is the end of the call, and the next item goes into the first register.
2. **In the function's body,** where it has one that can be called. One frame, one context and one host serve every call. The body is lent the item and gives its result back, as machine code calls it. The steps it took are counted behind the last call.
3. **On a machine of the VM** for all the rest: a function that calls others by itself, an error, a `burn`, a shared variable, a body that leaves. A call that began in one of the other ways goes on here from where it stands, with its registers.

**What isn't the loop's is learned.** A function that comes to an instruction which the loop doesn't run gets a mark, and loses a sixteenth of it by each call that goes well. After three such calls in a row the loop isn't tried any more. (The first call of a method always leaves it: the VM looks which method that is.)

**A short walk stays on the loop though there is a body.** The machine that a body is entered from takes some 240 cycles before the first call, and a body gains 8 with each instruction of the function. So it isn't worth it where the items times twice the instructions, less three, come to less than 60: ten items through four instructions, or two through sixteen.

**Nothing changes for the script.** The builtin walks a copy of the list, as before, so the function may write to it. An error has its line, `E506` comes at the same depth, and the step budget ends a run at the same step. Native code that comes in the middle of a walk is used from the next item on, and a second build too.

### Machine code may have the walk itself (amended 2026-12-31)

A compiled program can make the whole of it where the call is, for `map` and `filter` with a function that it knows: the walk over the list, the function's instructions, and the list that is made (cig-compile's decision 0044). Then no builtin is called, and nothing here runs.

What the runtime has to do with it is where a body stops in the middle. A row of the body's tables says that the call at a `callm` is a builtin's (`cig_native::Placed`), and the walk has four registers behind all those of the function around: the list, how far it is, the item, and what was made (`layout::WALK_LIST`). A body stops there only inside of the function. As of any call in place the runtime makes a frame of that, with a mark that says whose call it is. The function goes on by the bytecode. When it returns, the mark sends what it gives to `Machine::walks_on`: that takes the four registers, and the builtin makes the calls that are left, as it does here. So the function may raise in the middle, take an error itself or call others, and nothing is done twice.

The function is the one whose `closure` stands in front of the call. Machine code makes no value of that, so the runtime does when it makes a frame, from the same registers. Else it's what the register of the call's argument has, and the body has asked which one that is. Rows that say something else are refused when the body is loaded.

The builtin walks a copy of the list. Machine code walks the list itself where the function writes to no list that was there before it. That's the rule for loops (decision 0039), asked of a whole function, whatever it is given: `walks::writes_to_none`.

## What it gives

Cycles on a fast core, release builds. An item of a list of a thousand, and a whole call with ten:

| the function | an item, interpreter | compiled | ten items, interpreter | compiled |
|---|---|---|---|---|
| does nothing | 95 → 25 | 130 → 26 | 1,527 → 606 | 1,999 → 720 |
| `x + 1` | 101 → 33 | 132 → 32 | 1,556 → 683 | 1,953 → 808 |
| two statements | 110 → 43 | 253 → 32 | 1,658 → 781 | 3,161 → 965 |
| reads a field | 114 → 40 | 150 → 40 | 1,650 → 716 | 2,153 → 866 |
| makes a text | 184 → 103 | 214 → 104 | 2,475 → 1,416 | 2,925 → 1,569 |
| calls another function | 200 → 155 | 270 → 36 | 2,963 → 2,339 | 3,294 → 1,023 |
| has a `try` that takes an error now and then | 126 → 85 | 266 → 41 | 1,861 → 1,041 | 3,202 → 940 |
| is a key for `sort_by` | 156 → 80 | 178 → 83 | 1,837 → 1,021 | 2,379 → 1,258 |
| is a builtin, `xs.map(str)` | 57 → 51 | 58 → 61 | 932 → 742 | 1,014 → 1,051 |
| makes a function | 170 → 153 | 211 → 191 | 2,455 → 2,139 | 2,930 → 2,724 |

Programs, the interpreter alone, against the same tree without this: the mean of five layouts of the code, each trained.

| | cycles | instructions | |
|---|---:|---:|---|
| ten everyday programs | 0.934 (0.922 to 0.943) | 0.938 | `sort` 0.66, `template` 0.93, `table`, `group` and `documents` 0.95, the others 0.99 to 1.02 |
| 25 programs of `bench/compute` | 0.980 (0.975 to 0.986) | 0.976 | `lists` 0.66, `richards` and `closures` 0.96 |
| the twelve ports of Are We Fast Yet | 0.991 (0.988 to 0.994) | 1.000 | `list` 0.96 |
| twenty that make things | 0.989 (0.981 to 0.994) | 0.996 | |

Compiled, `sort` takes 0.77 of the cycles, `group` 0.86, `template` 0.88, `table` 0.93 and `words` 0.97.

A level of a function that hands itself to `map` takes 5.2 KB of the stack, where it took 4.3. The depth at which that ends is counted and not measured (`E506`), and is what it was.

## What was considered

- **The machine and its frame stay, and the fast loop is entered for each item.** Built first: 58 cycles an item where it's 25 now. To go into the loop's function and out again takes 75 instructions, more than most of these functions have. So the calls have a copy of the loop for themselves, 8 KB of machine code.
- **No copy of the list where the function writes to none,** as loops do it ([0039](0039-a-loop-walks-the-list-itself.md)). Built, measured and taken out. To ask the list for each item costs what copying it does, at three items (530 and 519 cycles) as at a hundred thousand (28.3 and 28.9 an item). It would save 16 bytes an item for as long as the calls last. To hold the list as somebody who reads it isn't possible: machine code that is held to its own rules stops at a list that anybody reads.
- **A limit for small functions,** below which the loop is taken even for long lists. With one context for all calls a body is ahead from the third instruction on, and a function of two gets none anyway.

## How the release is trained for it

What the training never runs is compiled for size ([0014](0014-a-release-is-built-from-a-profile.md)), and the loop's copy is run by nothing but functions that are handed over. `bench/micro/handed.cig` hands 64 of them to the builtins that call one, over lists of 1 to 20 items and some of 300, and each instruction that the loop runs is in one of them. It's kept to five rounds: at thirty it was 7% of all that is trained on, and a program that hands no function to anybody (`matrix`) lost 2%. What only native code reaches is left out of the profile, as the rest of that is (`scripts/build-release.py`).

## How it is held

- `src/vm/tests/again.rs` hands 48 functions to `map` and to another builtin in turn: ones that raise in the first call, in the middle and in the last, that write to the list they are called for, call the same builtin again, return out of loops, share variables, have a `try`, a `burn`, an end in them. The tree-walker's answer is held to the VM's in 26 styles of bodies, with recordings, with native code that comes at a step and a second build after it, and at every step of the budget.
- The tree-walker's builtins walk by the same code, so what each builtin makes of the results is said there outright as well.
- A counter says which way each call went. An output can't.
- `cig-native` calls hand-assembled bodies one after another: what each is lent, where one gives a call back, and a panic in a helper.
- 29 mistakes were planted in all of this, one after the other: a list left in a register, a depth not given back, the body of an earlier build called on. The tests see 28 of them, one only where debug assertions are on. The last one can't happen today: nothing that runs there opens a burn, and the question whether one is open stays as a guard.
- Before that 2,622 runs of 437 programs, interpreted and compiled, were held to the release build without this: output, errors, exits, and the smallest budget of steps that each gets through with. The same programs ran 20,976 times with native code that came at a given step, and 3,934 times a second build came behind it. And 409 random programs handed their functions to `map` while their native code was made.

- Walks in place: the tests' bodies have them too, for every function that can be in one, and stop in them at every instruction. What wrong rows there may be is tried, one kind after the other.

## What would undo it

Something that has to be brought up to date between two calls and isn't: the steps that a body has counted, the interpreter's depth, a record that the frame keeps. Whoever adds such a thing puts it where a call is over (`InItsBody::gave`, `Again::on_the_loop`), or sends those functions the third way.
