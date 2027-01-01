<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0039: A loop walks the list itself where nothing writes to it

**Status:** accepted and built, 2026-12-30 (#388: idea I131). Amended 2026-12-31: a loop may write to other lists (section 5). Amended 2027-01-01: it can be asked with a function known (section 6).

## Context

`for x in xs` sees each item as it was when the loop began, whatever the loop does to `xs`. So `iterprep` copied the list: a block, a holder more for every item, and all of that given back later.

That copy was hardly ever needed. A build that counts ran the 124 programs that cig is measured with. They walk 706,717 lists with 11.2 million items, and not one of them writes to a list while it's walked. In Bounce, compiled, the copies took a third of the cycles.

Who may write to the list isn't to be seen from the loop alone. A function that it calls may, by whatever name it knows the list.

## The decision

### 1. The bytecode says of most loops that nothing in them writes to a list

`src/walks.rs` reads it: from the `iterprep` to where the `iternext` goes when there are no more items, and in every function that is called by name in there, and in what those call. If each of these instructions is one that can't write to a list and runs no function that isn't named, the list stays as it is until the loop is over. Then it's its own copy: `R(A+1)` holds the list itself, and `iternext` never knows.

What may write to a list, and what may run something unknown, counts as doing it, but for the writes that section 5 can tell apart:

- `setindex` and `appendlist`, whatever they find in the register;
- a method, since a map may have a function of its own under that name, and a call of a value;
- a builtin that calls back, a burn, a `pack`.

A field is a map's. `exhale` and a text show a value, and nothing of the script runs for that. No builtin writes to a list that it's given: only the methods do.

`newlist` and `listof` make a list that nobody walks, and so does the sum of two lists, `ys = ys + [x]`, and `ys += [x]`. Such a sum may grow its list where it lies ([0033](0033-what-is-made-goes-straight-to-its-place.md), point 8). That's done for the one holder of a list, and one that's walked has two at least, whoever has it and the loop.

A `finally` or a catch counts where it is: inside the loop with the loop, around it when the loop is over.

### 2. And it's entered at its beginning alone

A verified module may jump into the middle of a loop, or have an error caught there that was raised outside. Whoever comes in that way comes from code that nobody looked at. Such a loop has its copy. The lowering writes none.

### 3. It's asked once for a loop, when it first begins over a list

The answer lies in the cell that the function has for that instruction (`Proto::hints`). A program that never runs a loop pays nothing for it, and neither does its start. At most 32 functions are looked through for one loop.

### 4. The loop's register holds the list until something else is put there

That is until the loop runs again, or until the function returns. The copy lay there as long. Nothing that a script can ask depends on who holds a list.

### 5. A loop that writes to other lists looks whether it walks one of them

**Amended 2026-12-31.** Many loops take things out of one list and put something into another: `for x in xs { ys.push(x.name) }`, or `for road in roads[here] { push(heap, {...}) }` in a search through a graph. By section 1 alone each has a copy. For a walk of five objects that's five holders more, and five less when the next walk comes.

Every write goes through a register, and so does every method call. **Where no instruction of the loop puts anything into that register but what the loop has just made, it holds all the time what it held when the loop began.** What a loop makes is a number, a text, or a list of its own that nobody walks yet. So one look at the beginning settles it: the loop walks the list itself if none of these registers has that list. By one whose methods are called there may be no map either, since a map may have a function of its own under that name.

**A function that's called by name is read the same way,** by its parameters. `pull push(heap, entry)` writes to its first one, which nothing in it changes, and the loop gives it a register that it leaves alone. A list that the function makes for itself is nobody's yet.

What has a copy as before:

- a write to what was found in a list, in a field or in a captured variable, or to what a function gave. Each may be the list that's walked;
- a method of what a turn has just taken from somewhere. It may be a map;
- a loop that writes through more than three registers, or through one whose number needs more than a byte. The answer is one word in the loop's cell, and says of each register what mustn't be there.

**It holds for whoever runs the rest of the loop,** as section 1 does. It's said of the bytecode: no instruction of it writes to the list that lies in the loop's register. Machine code may end in the middle of a loop that it began, or come into one that the VM began, and neither has to know what the other one found. CigCompile reads the same rule (`cigscript::walks`) and looks into the same registers.

### 6. It can be asked with a function known

**Amended 2027-01-01.** `pull each(xs, f) { for x in xs { f(x) } }` calls a value, so by section 1 its loop has a copy. CigCompile writes such a walk in the place of its call, with the function that's handed to it, and there it's known what `f` is. `cigscript::walks::of_a_loop_with` is given the registers that hold a known function. It reads a call of one of them like a call by name, if nothing in the loop writes to that register.

The VM asks as it did, since one frame's loop runs with whatever function comes next. If it goes on in the middle of such a walk, it finds the list itself in the loop's register and the same function in `f`, and so nothing writes to the list there either.

## What it gives

Cycles of a run against the runtime before it, one fast core, the machine otherwise busy. Compiled, with the same compiler:

| | cycles | instructions |
|---|---|---|
| Bounce of Are We Fast Yet, an iteration (95%: 0.630 to 0.657) | 0.65 | 0.76 |
| `sieve`: one walk of 300,000 | 0.81 | 0.92 |
| `nbody`: 20,000 walks of five | 0.86 | 0.85 |
| `kept`: one walk of 100,000 | 0.89 | 0.98 |
| walks of three to five numbers, texts and lists | 0.76 to 0.95 | 0.53 to 0.87 |
| the other programs of `bench/compute` | 1.00 | 1.00 |

By the interpreter a loop's own work is larger, so there's less to gain: `nbody` 0.97, `sieve` 0.95, `kept` 0.89, texts to numbers 0.93, walks of a few items 0.94, 13 programs in the mean 0.96.

**Of section 5** (2026-12-31): the loops of 44 programs that are measured copy 5,187 lists where they copied 8,190. A search through a graph, which walks a thousand short lists in each pass and copied each of them, takes 0.86 of its cycles, compiled. A copy costs 44 cycles there and 10 for each object. In the others the lists that are still copied are long, and copying them is a small part of what their loops do.

## What was considered

- **A list that knows it's walked.** The loop makes a head that lends the list's items, and whoever is about to write to the list gives the loop its copy first. It holds for every loop, whatever that calls. But each walk pays for its head, some 70 instructions, and each write asks. In the programs above nearly everything that is walked is walked by a loop of section 1, which pays nothing.
- **Machine code that keeps the list itself and copies it when it has to leave,** in loops whose writes it can tell apart from the list. That is one more thing to be right at every place where machine code ends. With section 1 there is nothing to do there, since the bytecode that goes on writes to no list either.
- **To look at each write instead of at the beginning.** That would tell apart what section 5 can't: a list out of a list, or one that another turn brings. But who meets the walked list there has to make the copy at that moment, for a loop that somebody else may have begun, in a frame that isn't his. At the beginning there is one frame, and nothing has been written yet.
- **To mark such loops when the script is lowered.** The bytecode would have to say it, and the verifier to hold it. What the VM reads by itself nobody has to believe.

## How it is held

- `src/vm/tests/walks.rs`: which loop walks which way, asked of the loops; what they see, held to the tree-walker, which copies every list, under bodies and budgets; loops that are entered from the side; every builtin that is called with a list; and every method of a list, of which five write to it.
- `tests/scripts/13-walked-lists.cig`: nineteen functions that walk a list and write to it, each in another way, on every engine.
- `tests/scripts/18-loops-that-write-elsewhere.cig`: loops that write to another list or to their own, by either name, by a function's parameter, on their way out, and behind an error; a list whose last holder lets go of it in the loop; a list that holds itself.
- Eleven planted mistakes in the question about a loop. A write, a method, a call of a value or a builtin that calls back counts as harmless; the functions that are called aren't looked at; a jump or an error that comes in from the side isn't looked for. `walks.rs` sees each of them.
- For section 5 thirteen more. Nobody looks whether it's the same list, or whether a map has the methods. A register counts as left alone though it gets another value, by an instruction, by a call, by an error that is caught, by a cell, or by the loop itself, whose own two registers those are. What was written last counts though another way leads there. What a function does by its parameters is nobody's; what it gives, or what is found in a list, counts as just made. A method that writes says it doesn't, and one that calls back does nothing. The tests of the rule (`src/walks.rs`) or of the loops see each of them.

## What would undo it

Programs that write to what they take out of a list or a field, in loops that walk short lists. Then the first of the ways above is to be taken for those.
