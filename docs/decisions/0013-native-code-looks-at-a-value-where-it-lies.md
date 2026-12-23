<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0013: Native code looks at a value where it lies, and has it shared by its address

- Status: accepted
- Date: 2026-12-23
- Issues: otmof-ops/cig-script#339, otmof-ops/cig-compile#150

## Context

`rows[i].x` is two instructions of the bytecode. The first gives the row to a register, the second reads the row's field, and nobody reads the row again. A row owns memory, so only the runtime can give it to a register: it counts a share, and frees what the register held. Native code asked the runtime for the row, asked where the row's values lie, read one, and paid for the share again when the register was written next.

That was the one kind of statement on which native code lost to the bytecode it was made from. `richards` is little else, and ran 1.09 to 1.11 of its bytecode's time. A script's own runs find that out and go back ([decision 0012](0012-a-scripts-runs-decide-its-path.md)), but there was nothing faster for them to find.

## The decision

### 1. Two helpers that take an address

Native code has a *view* of a list or a map once the runtime has said where the first value lies and how many there are, or which shape the map has (`list`, `fields`). From there it reads and stores numbers itself. Two helpers go on from a value inside that view:

- **`look(ctx, at)`** gives a view of the list or the map that the value at `at` holds, and says which of the two it is. No register takes it, no share is counted, nothing is freed.
- **`take(ctx, dst, at)`** gives the value at `at` to register `dst`, shared, and frees what the register held. It is for a value that owns memory: a text, a list, a map.

So a row is looked at in the list that holds it, a list in a list the same way, and a value at any depth by one `look` for each step. `take` is also what a plain read of a text out of a list or a record needs, and what a `for` loop needs of its next item. It takes the place of `elem`, which did that by the numbers of three registers. `cig_native::INTERFACE` is 5 (6 since the amendment below).

### 2. The address is in view, and the glue is where it becomes a value

Native code hands `look` and `take` an address the runtime gave it for a view, or one counted from that inside the same list or map, while the view holds. A view ends when the runtime runs an instruction or adds to a list, and when the register it was reached from is written.

The step from the address to a value is one line in the glue of `cig-native`, the crate whose `unsafe` is marked and which already hands bodies the frame's address. It is typed by the runtime: `Host` has a `Value`, and `look` gets a reference to one and `take` a copy already shared. The machine itself stays free of `unsafe`. `take` shares the value before the register is written, because what the register held may be the last thing that held the list the value lies in (`xs = xs[0]`).

What rests on this is what already rested on it. Native code stores numbers through these addresses itself, so a view kept too long was a wrong write before there was a `look`. cig-compile's audited build asks the runtime again at every view it takes to hold, and stops with a defect where the answer is another. The whole differential suite runs on that build.

### 3. The safe form was built first

The first form named everything by number: `item(ctx, list, index)` gave the view of a row by the list's register and the index, and `part(ctx, dst, list, index, place)` shared one value out of it. The runtime found the register, the list and the row again at each call, with every check that is made of a script's own index. It is what one would write to keep addresses out of the interface.

Counted a statement at a time, beyond the same loop without the statement, in machine instructions a turn (an Intel laptop, cig-compile's `docs/research/data/plan-costs`, 100,000 turns, the least of five runs):

| the statement | bytecode | native code before | by number | by address |
|---|---:|---:|---:|---:|
| `a = rows[i % 4].x` | 248 | 259 | 105 | 88 |
| `rows[i % 4].x = t` | 249 | 256 | 99 | 79 |
| `s = rows[i % 4].n`, a text | 273 | 406 | 219 | 155 |
| `a = rows[k].x`, `k` the same in every turn | 195 | 260 | 41 | 40 |
| `a = grid[i % 4][1]` | 257 | 264 | 101 | 82 |
| `grid[i % 4][1] = t` | 264 | 259 | 98 | 75 |

In cycles the first is 41.4 on bytecode, 41.2, 16.2 and 14.1. By number a body could reach one step from a register, and no further.

`richards` as a compiled program is 11.4 million instructions where it was 48.7, and 3.3 million cycles where it was 10.1: 0.36 of its bytecode's.

### 4. What it does not do

- **A text's characters** (`names[i][0]`) are the runtime's as before. The body asks for a view, learns that a text is no list, and goes on as if it had not asked: 521 instructions a turn, against 598 before and 380 on bytecode.
- **A row that is read twice through a variable** (`r = rows[i]`, then `r.x` and `r.y`) goes to the variable's register, shared, by `take`.

## Amendment: what a function captured (2026-12-24)

A function of a script works on what lies around it: `pull step() { for b in bodies { … } }`, `pull add(x) { total += x }`. Its `getup` and `setup` were the runtime's, so native code asked for a captured list, had it shared into a register, asked for a view of that register, and freed the share at the next one. A counter was two calls a turn.

**A third helper gives the address.** `captured(ctx, up)` answers where the value lies that captured variable `up` holds: in the closure where nobody writes the variable after the closure is made, and in the variable's cell where somebody does. Neither block moves, and the frame holds the closure, so the address stands for as long as the body runs: a body asks once and keeps it. What it is the address *of* changes as an element of a list does, and the rules of section 2 are the same with "the register it was reached from is written" read as "the variable is written". `cig_native::INTERFACE` is 6.

So `getup` and `setup` of a number are a load and a store, and a captured list is where a way to a value may start, as a register is. Counted as above, with the compiler that uses it, which was built once with the helper and once without:

| the statement, in a function | bytecode | native code without it | with it |
|---|---:|---:|---:|
| `a = k` | 69 | 113 | 22 |
| `k += 1` | 500 | 652 | 45 |
| `a = rows[i % 4].x` | 313 | 257 | 81 |
| `r = rows[i % 4]`, then `a = r.x + r.y` | 451 | 424 | 150 |

`nbody` works on a list it captured, and runs in 0.60 of its bytecode's cycles with it and in 0.73 without.

**The fast loop writes a captured variable too.** The table showed what nobody had counted: `k += 1` cost the *bytecode* 500 instructions, because `setup` was left to the general path and the loop was left and entered again for it. It has an arm in the loop now. `k = i` is 80 instructions where it was 405, `k += 1` 174 where it was 500, and none of the 25 programs of the bench executes more than 0.2% above what it did.
