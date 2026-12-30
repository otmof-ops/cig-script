<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0036: A list and a map are one block

**Status:** accepted and built, 2026-12-28 (#388, S5: ideas I185 and I186, the first of the two).

## Context

A list was two blocks, and so was a map. One was the counted cell of Rust's library: how many hold it, a count of weak pointers that nobody uses, whether somebody has it open, and a vector's three words. The other was the vector's memory with the values. A script that makes an object took two blocks from the allocator and gave two back. In programs that only make things that was 12% of the cycles, and dropping another 9%.

A vector can't point into the block that it's in, and the library doesn't promise where it puts the words of its cell. So we need a pointer of our own.

## The decision

### 1. `Held`, a counted pointer of cig's own

It behaves as the library's does. Whoever wants to read or change a list says so, any number may read at once, only one may change it, and a clash is an error of ours. What it doesn't have is a weak count.

All of its `unsafe` is in one file, `src/held.rs`, which begins with the six sentences that it rests on.

### 2. The head, and the values behind it

| offset | list | map |
|---:|---|---|
| 0 | how many hold it | the same |
| 8 | whether somebody has it open, in four bytes | the same |
| 12 | its state, zero in a plain block | the same |
| 16 | the address of the first value | which kind of map it is, and its shape with a bit (section 4) |
| 24 | how many values | its keys, or its table |
| 32 | how many there is room for | the address of the first value |
| 40 | how many the block has room for | the three numbers, in four, two and two bytes |
| 48 | the values | the values |

Whoever reads a value goes by its address as before, and doesn't ask where it lies.

- **A list or a map that is made with a known number of values,** up to 32, has them in its own block.
- **When one grows past its room** the values go to memory of their own, and stay there. The room in the block isn't used again until the block goes.
- **More than 32** have memory of their own from the start. That can be made longer where it lies.

A list's numbers are as wide as an address, so no list is limited that wasn't before. A map with more than 32 keys is a table anyway.

Whoever can't know how many values will come fills the block all the same. The JSON reader takes one with as much room as the last list or map at that place had. It says at the end which of the two it is: the two heads are as long as each other, so the block can become either.

**The state** is for what comes next, and nobody sets it yet. A loop that walks a list itself and not a copy will say so there. Whoever sets a state counts as a reader too, for as long as it's set, so the four bytes at 8 say whether a block may be changed, as they always did. If they aren't zero there's one door, a function that knows what has to be done first. A state that matters to readers too, like values that lie in another way, would need a question of its own at every read.

### 3. It can't be moved

A row that lies in its own block has its own address in it. If safe code could swap two of them, each would point into the other's block. So a row is of a type whose size isn't known when cig is compiled. Safe code can't move such a thing, swap two or replace one: the compiler refuses it. A list or a map that's being made has its block from the start (`New`), and nobody else holds it.

### 4. The word with the shape says where the values lie

Before machine code reads a field, it holds the map's shape to the one it knows. That word has two bits more. One is set where the map has its values elsewhere than in its block, the other where it has no shape. So where the word is the shape that was expected, the field lies in the block at a distance that's known, and nobody asks for more. No map's word is zero, which is what an instruction keeps that has met no map yet. Where the word is another one, it's compared again without the first of the two bits, and the address says where the values are.

If the bit were missing from a map whose values have moved, machine code would read what they left behind. So nothing else can move them. A map's row belongs to `held.rs`, and there's one function in it by which a row gets room. That one sets the bit. The word is a type of its own: whoever asks for the shape gets it without the bit, one map's word can't be copied to another, and whatever a map becomes, its word is made of the one it had, or of where its row says that the values are. The interpreter goes by the address, as it did.

### 5. Interface 16

Machine code reads and writes the words of a block, and they lie elsewhere. Code that was made for an earlier interface isn't loaded, and what `cig cherry` kept is made again.

## What it gives

The interpreter beside the one before, in builds as they ship. How the machine's code happens to lie moves a program by more than some of the differences here: the version before alone, built in the nine ways below, takes from 1.02 to 1.32 of its own best for the same instructions, 1.07 in the middle. So each of the two was built in nine ways: as it ships, with blocks of code at 32 bytes, and with loops at 64, each of them with the functions in three orders. A number is the geometric mean over the programs and the nine, on a slow core of an Intel Core Ultra 7 255H. Behind it are the lowest and the highest of the nine.

| | programs | cycles | instructions |
|---|---:|---:|---:|
| programs that only make things | 20 | 0.86 (0.84 to 0.88) | 0.89 |
| Are We Fast Yet | 12 | 0.92 (0.86 to 0.93) | 0.97 |
| the small programs of `bench/` | 25 | 0.96 (0.93 to 0.98) | 0.97 |

A list that gets its items by `push` takes 0.66 (the VM pushes a single item itself now), a literal of twenty values 0.67, maps in maps 0.77, a list of eight 0.79. Of the ports Havlak takes 0.82, CD 0.87, Storage 0.88, Sieve 0.89.

None of the 57 is over 1.02 in the mean. In a single build some are: as it ships `spectral` and `dispatch` take 1.05. They take the instructions they took, and all that is added is a slow core waiting for them to be decoded. A fast core keeps what it has decoded, and there the two take 1.00 and 0.96.

A list or a map of up to 32 values takes one block from the allocator, where it took two. The most memory that each of the 57 programs holds at once is the same in the mean, and at most 5% more.

## What was considered

- **A head of 32 bytes.** It would need the length and the room in four bytes each, and a list of more than 4,294,967,295 items would be refused. That takes 64 GB, and still: no release lowers a limit.
- **Room in every head for two or four values,** whether they come or not. `[]` gets none: lists that stay empty are many, the children of every leaf, and a tree of 87,000 nodes took 18% more memory with room for four. `{}` gets four, since it's mostly a record or a dictionary that is about to be filled: an object that gets three fields takes 0.90 of the cycles it took without. One that stays empty is 48 bytes larger than it was, 112 for 64.
- **The library's vector beside the head, and only small ones inside.** An enum of the two asks at every read which one it is, and machine code would have to ask as well.
- **Going back into the block when a list gets short.** Whoever has the address of a value would have to be told.

## How it's held

- `src/held/tests.rs`: a row against a vector through 1,500 histories that start with every kind of room; lists, maps and functions that hold each other in any way, themselves too, against a table of who holds whom, with the number of living blocks after each step.
- After each step of the histories of maps, the word says that the values lie elsewhere if and only if they do.
- The library's tests run on a heap that looks after each block: it has to come back with the layout it was taken with, nothing may be written in front of it or behind it, and what's freed is spoiled.
- The same tests under Miri, by both of its models of borrowing.
- Random programs that make, change, share, sort, copy and drop lists and maps, on both engines and beside the version before.
- 37 planted mistakes, among them a value that's dropped twice and one that never is, a row with room for one value more than it has, the block's own room given back as if it were a vector's, a holder that isn't counted, and a list that stays open after an error. A test sees each of them.

## What would undo it

Programs whose lists are mostly made with a few values and then get more. Those keep room in the head's block that they don't use.
