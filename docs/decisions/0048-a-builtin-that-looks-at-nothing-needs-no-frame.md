<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0048: A builtin that looks at nothing needs no frame

**Status:** accepted and built, 2026-12-30 (#388: experiment E28, its first step, the runtime's half).

- Related: [0008](0008-native-code-on-the-vms-frame.md) (what machine code asks the runtime for), [0029](0029-a-frame-is-one-word-until-somebody-looks.md) (a call that machine code makes), [0038](0038-a-try-is-found-when-something-is-raised.md) (an error is found by where it was raised), [0041](0041-a-body-is-called-with-values-not-registers.md) (values in registers of the machine's)

## Context

Machine code that needs `t.slice(0, 3)` or `m.has(k)` had the runtime run that one instruction (`quick`). For it the frame had to stand. In a function that machine code had called by itself, that is 407 instructions before anything is done. What the instruction reads was written into the frame first, each with a holder counted, and the VM's second tier found the builtin by the instruction. Counted a step at a time, `t.contains("wonder")` took 923 instructions there, and the builtin itself 180 of them. On the bytecode the same call takes 463.

Most builtins never look at any of that. Of 178 builtins and methods 109 took the interpreter as an argument and did nothing with it.

## The decision

### 1. What a builtin is given says what it can do

`Builtin::func` is one of two (`BuiltinFn`). `With` is given the interpreter: it runs a function of the script's, changes the world, or notes what it read. `Alone` is given its arguments and the call's position, and nothing else. So the compiler holds the promise, and no list of names has to. A builtin becomes one of the first kind by asking for the interpreter, and then nobody calls it without a frame any more.

An `Alone` one does nothing to the world. A pass that is being recorded has nothing to note of it, so whoever calls one need not ask whether anything is recorded.

Eight of them change the list or the map that they are called on: `push`, `pop`, `insert`, `remove` and `extend` of a list, and `set`, `remove` and `inc` of a map. Their rows say so (`Builtin::changes`), since the type can't: a list is changed through a shared handle.

### 2. One helper for all of them (interface 18)

`builtin(ctx, which, tags, a, b, c)` takes up to three values in registers of the machine's, and gives back a tag and a word. `which` is a number that the generator gets from the library when it makes the code (`stdlib::Alone`).

**A method goes by its name.** What it's called on often shows only when the code runs. The number has the method's row for a text, for a list and for a map, a byte each, and the runtime takes the one of the kind that comes.

**The values are lent.** Whoever calls holds them as long as it takes. A builtin that gives one back, or a part of one, or keeps it in something, counts a holder for that, as it always did.

**A map may have a function of its own under a method's name.** That one is called then, and it needs a frame. So the helper looks for it, does nothing where there is one, and says so (`ANOTHER_WAY`). It says the same for a kind that has no such method.

### 3. An error waits for its place

A builtin puts the call's position into its error, and here nobody knows it: the frame says what function this is, and it isn't there. The builtin is told a position that no call has. The host keeps the error, and the body returns with `Raised` and the pc. When the VM has the frame it gives the error its place. The builtin isn't called a second time.

### 4. A text in quotes goes the same way (2026-12-30)

`"item-${i}"` took 607 machine instructions a turn compiled, and as many as that on the interpreter. 139 of them were the way to the instruction, 69 what the body wrote to its frame first. Now `which` says which list of which function the operands are (`Alone::text`), and the arguments are the registers among them, up to three. The constants the runtime has. So a text is put together from the same parts by the same function (`text_of`) as before, and nobody needs a frame for it.

`t = "${t}..."` goes the way it went: the runtime makes `t` longer where it lies, and for that it has to have the register.

**A text that grows is handed over** (2026-12-31). For `t += "<${x}>"` the parts are known and `t` is, and what the runtime needs is not the register but the holder that `t` has there. So `which` has a mark for that (`BUILTIN_GROWS`): the first value isn't lent then, it's the runtime's to change. If nobody else holds it, it gets longer in its block or moves to a larger one ([0033](0033-a-text-grows-where-it-lies.md)). If somebody does, that one keeps what it was, and a new text is made. What comes back is the text as it is now, and the body puts it where the old one was. No text is made of the parts by themselves. One of the parts may be `t` itself, lent from the place that it was taken out of, where no holder more is counted. The runtime looks for that, and copies.

### 5. Where the value under a key lies (2026-12-30)

`m[k]` with a text looked for the key, and so did `m.has(k)` in front of it and `m[k] = v` behind. `at_key(ctx, how, map, key)` says where the value lies. The body reads it there and puts another one there, as with a field, and asks no more until some map may have got a key or lost one. For a write (`SET`) and for `inc` the runtime makes a key that isn't there, with null or 0 under it, so a new key is looked for once as well.

A map may have a function of its own under `has`, `get` or `inc`. `how` says for what the body asks, and the answer is `NOT_BY_KEY` then. That's an address where no value lies.

### 6. Room for one item more (2026-12-31)

`xs.push(x)` is machine code's where the list has room: the item goes behind the last one, and there is one more. Where there's no room it was a request for the whole instruction. The list and the item went to the frame, the VM looked for the method and pushed, and the body asked everything about the list anew: some 330 machine instructions with the memory. A list that begins empty has no room at its first item, and a script that sorts things into groups makes thousands of those.

`make_room(ctx, list)` makes the room as the runtime's own `push` does, for four items at the least and for as many again as there are, and says where the items lie then. The body puts the item there itself. So there's one way on, whether there was room or not, and nothing that the body knows is lost but where the items lay.

### 7. A function (2026-12-31)

`closure` looks at registers for what the new function captures, so it was run where the frame stands. Machine code has those values at hand. In interface 19 it lays them down side by side: the value of each variable, or, of one that is shared, the address of the register that carries its cell. `new_function` makes the function from such a row, and looks at nothing else. It's lent all of them, and counts the function as one holder more of each.

(A body could have written what a closure's block has of a shared variable, since it reads that. But the tag there is Rust's to choose, and nothing here promises which it is.)

Every function value is made by one function of the runtime (`function_over`), for the bytecode as for machine code. So what else there is to do for one is done there and nowhere else: a map counts the functions that captured it, and a function over a list or a map has its place among those that were made last ([0027](0027-a-function-kept-by-itself-goes-with-its-call.md), sections 5 and 7).

## How it's held

- A generated test calls each of the 109 with values of every kind in every place, 115,000 calls. Each value has the one holder it needs. Afterwards each has it still, and what comes back has one of its own. One that isn't said to change what it's called on leaves every argument as it was.
- Another calls each with something wrong: the error is the same with a position and without, and has none but the one it was told.
- The library's 109 are held to being pure, to calling no function of a script's, and to a recording having nothing to say of them.
- A test's body calls one in a function that another called. The error is the one that the bytecode raises, place and all, and the steps that the body took are the run's.
- A text that is handed over is held to the one that the same call makes of the parts by themselves, behind it: with a holder and with two, with itself among the parts, with an empty text and with 5,000 bytes. Whoever else holds it has what it was.
- A text made with no frame is held to the one that the frame gives, for each pair of values of every kind, with texts of 3,000 bytes and of more than a byte a character. No number of a text is a builtin's, and none of theirs a text's.
- Where a value lies is held to the maps themselves: rows, tables and tables that lost keys, for each key and for one that isn't there. Only the two that write make one.

## What it gives

Machine instructions and cycles of one call from machine code, with what the builtin does itself. It's a loop with the call less the same loop without, in builds as they ship. "Before" is a request that a frame stands for, and "now" has the keys of section 5 as well.

| | in a loop, before | now | in a function that machine code calls, before | now |
|---|---:|---:|---:|---:|
| `t.contains("wonder")` | 487, 64 | 293, 35 | 918, 136 | 331, 37 |
| `t.starts_with("hello")` | 403, 57 | 209, 29 | 834, 130 | 247, 29 |
| `t.slice(6, 15)` | 774, 119 | 538, 69 | 1,219, 199 | 644, 92 |
| `t.split(" ")`, three parts | 1,468, 222 | 1,222, 174 | 1,914, 318 | 1,328, 192 |
| `l.contains(9)` | 391, 53 | 228, 26 | 838, 138 | 265, 28 |
| `m.has("ccc")` | 439, 68 | 256, 36 | 910, 154 | 320, 39 |
| `m[k]` | 272, 33 | 161, 19 | 742, 135 | 223, 26 |
| `int(t)` | 385, 59 | 209, 26 | 810, 140 | 244, 24 |
| `str(n)` | 482, 92 | 397, 50 | 1,066, 202 | 511, 68 |
| `"item-${n}"` | 593, 108 | 516, 88 | 1,175, 216 | 632, 101 |

A text in quotes costs what it costs on the bytecode (468, 93): nearly all of it is putting the text together.

## What would undo it

A builtin that has to know who calls it. It asks for the interpreter then, and is called as before.
