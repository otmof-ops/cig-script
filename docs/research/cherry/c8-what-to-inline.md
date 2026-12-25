<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# C8: which calls to inline, behind what guard, and how often to compile again

2026-12-24. For cig-script#279 (study C8, which its S5 waits for) and #256 ("The JIT is cig's adaptive optimising tier"). It reads V8, HotSpot, .NET, JavaScriptCore and LuaJIT, and holds what they do to a census of our own programs. HotSpot is read for its ideas alone. What it says of cig "today" or "as it is" is cig on that day; the [README](README.md#what-became-of-each-study) says what became of each answer since.

## 1. What our programs call

Every call of a script function that 37 programs make on the VM (the 25 of `bench/compute`, #279's M7 workloads, ten shapes of loop), counted where the frame is made:

| program | calls | by | of | instructions | loops | arguments |
|---|---:|---|---|---:|---:|---|
| `trees` | 1,348,956 | `callf` | `make`, `check` | 15, 22 | 0 | a number; a map |
| `spectral` | 400,040 | `callf` | `a(i, j)` | 11 | 0 | numbers |
| `fib` | 242,785 | `callf` | itself | 13 | 0 | numbers |
| `closures` | 200,000 | `callf`, `call` | `counter`, a lambda | 5, 3 | 0 | numbers |
| `dispatch` | 150,000 | `call` | three lambdas in turn at one place | 2, 2, 3 | 0 | numbers |
| `game` | 125,253 | `callf` | `move` | 72 | 0 | a map |
| `server` | 122,474 | `call` | `request`, `answer` | 34, 85 | 0, 1 | a number; a map |
| `lists` | 90,002 | a builtin | two lambdas | 3, 2 | 0 | numbers |
| `nbody` | 20,002 | `call` | `advance` | 122 | 3 | numbers |
| `json-deep` | 2,186 | `callf` | `walk`, `mkdoc` | 26, 27 | 1 | anything |
| a loop in `main()` with a helper | 10,000,001 | `callf` | `step` | 5 | 0 | numbers |
| `map`, `filter`, `reduce` over a list | 15,000,000 | a builtin | three lambdas | 3, 3, 4 | 0 | numbers |

The other programs make no call worth naming.

- **What is called often is tiny.** But for `advance` (once a turn of the outermost loop), `move` and the server's two, nothing has more than 27 instructions, and most have 15 or fewer. None of those has a loop but `json-deep`'s two.
- **Most calls name their callee in the instruction.** `callf` is what the lowering makes of a call of a function that nothing ever assigns. There is nothing to guess and nothing to guard.
- **Where the callee is a value it is one function at a place, or few.** One at each place in `closures`, `nbody` and `server`, three in `dispatch`.
- **Half of them take and give numbers alone.** Such a function changes nothing outside itself: it can be begun again from its call.

**What a call costs today.** The loop in `main()` takes 27 ns a turn on the bytecode and 27 ns warmed. The same loop with the helper's one line written in its place takes 3.4 ns. So seven eighths of it are the call: the body leaves its machine code, the VM makes the frame, runs five instructions, ends it, and enters the body again.

## 2. What the others do

| | always | at most | how hot | depth | through a value |
|---|---|---|---|---|---|
| **V8, Maglev** (`flag-definitions.h:693-712`) | up to 27 bytes of bytecode, 75 with a number in or out | 100 bytes a callee, 920 together; small ones 3,000 together | the site runs in at least 0.95 of the caller's calls | 1, small ones 10 | one target, or several (`maglev_poly_calls`, on) |
| **V8, TurboFan** (`:1542-1575`) | up to 30 bytes, 75 with a number | 460 a callee, 920 together, 4,600 never exceeded; small ones 30,000 | 0.15, or 0.05 with Maglev below it | | |
| **HotSpot, C2** (`globals.hpp`, `c2_globals.hpp`) | `MaxInlineSize` 35 bytes | hot ones up to `FreqInlineSize`; 40,000 live nodes | a quarter of the caller's calls (`InlineFrequencyRatio`), never under 0.0085 | 15, a recursion 1 | two receivers kept a place, or one with 90% of them |
| **.NET** (`inline.h:1145`, `compiler.h:12576`, `importercalls.cpp:8381`) | 16 bytes of IL | 100 bytes of IL; a budget by the time it adds to the compile | by profile | 20 | guess a type with 30% of the calls (an interface 25%); with two guesses 20% each, with more 10% |
| **JavaScriptCore** (`OptionsList.h:271-330`) | | a cost of 80 in the DFG, 170 in the FTL; none into a caller of 10,000 | | 5, a recursion 2 | up to 8 targets, 5 in the top tier |

Four things they share:

1. **A small callee is inlined without a question,** since the call costs more than the callee does. "Small" is 16 to 35 bytes of bytecode everywhere.
2. **A larger one is a trade,** against a sum the whole caller may grow by. The sum keeps the compile short, more than the code small.
3. **Numbers count twice.** V8 allows 75 bytes where it allows 27 when a number goes in or comes out, since inlining also saves boxing it. For us that is the tag on every register a value crosses the call in.
4. **Several targets are worth it** while each has a tenth or more of the calls.

**When they compile again.** HotSpot counts traps: 4 at one place or 100 in a method, and the method is compiled again without that guess, at most 400 times (`PerBytecodeTrapLimit`, `PerMethodTrapLimit`, `PerMethodRecompilationCutoff`). JavaScriptCore does after 100 exits, or 5 in a loop (`OptionsList.h:381`). V8 forbids the guess at the place that failed (`SpeculationMode::kDisallowSpeculation`). .NET compiles again once, from the counts of a tier that only counts.

**LuaJIT's allocation sinking** (`lj_opt_sink.c`): a table that is made in a trace and only stored to under constant keys isn't made at all. Its stores go to the exits, and an exit that needs the table makes it. All of that hangs on one thing: the trace has everything in view, calls included. Before inlining there is nothing to sink.

## 3. The three answers

**Which call sites, behind what guard.**

1. `callf`, to a function of up to 30 instructions with no loop: inlined with no guard. That is every program in the table but `dispatch`, `nbody`, `server`, `game` and the builtins' lambdas.
2. A call through a value where the profile has seen one callee: the same, behind a compare of the function. The profile holds the first callee of a place and marks any other. `dispatch` needs it to hold three.
3. A builtin's lambda: only when the builtin's own loop is in the body, so `map` and its like first have to be made of instructions. Last.

A body may grow by 200 instructions of callees, three calls deep, and a recursion goes in once. None of our programs comes near that.

**The order within the first:** functions on numbers. Machine code for them exists (typed entries), and the way out is simple. Where anything in the callee goes another way (an overflow, a division that isn't exact, the budget's end), the body leaves **at the call**, with the steps it had there, and the VM makes the call. Nothing was changed, so nothing has to be undone, and the error, its place and its step come from the VM as always. A callee on lists and maps comes next: its guards fail in the middle, where a frame for it has to be made.

**When to compile again, and how often at most.** As it is: a run asks again when its bytecode has run as long again and it found something new, eight times at the most (decision 0015); a guess that fails is counted where it fails and marked; three builds that lost end it (cig-compile's decision 0010). An inlined callee's guess counts at its call. HotSpot's 400 would be too many for a compiler that is a process.

**Which short-lived tables.** `closures` makes a closure for one call, 100,000 times: with both calls inlined it is LuaJIT's case exactly. `trees` keeps its nodes, so nothing there can be sunk. After inlining, and only then.

## 4. What it can bring

By Amdahl, with the shares of M8 (cig-script#279's measurement of where a warmed run's time goes) and a call at an eighth of its cost:

| | on the VM when warmed | of that in these calls | can become |
|---|---:|---|---:|
| the loop in `main()` | 100% | seven eighths | 0.2 of its time |
| `spectral` | 92% | nearly all: with the call native, so is the loop | 0.2 to 0.3 |
| `fib` | | has typed entries | as it is |
| `trees`, `closures`, `dispatch` | 75 to 81% | waits for maps, closures and several targets | later |
