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
| 40 | how many the block has room for, and how many places are free in front of the first (section 6) | the three numbers, in four, two and two bytes |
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

### 6. A list that loses its first item begins one further on

`xs.remove(0)` moved every other item by one place. With 80,000 of them that's 1.3 MB each time, and a queue is what everybody writes with a list. Now the address of the first item goes on by one, the length and the room go down by one, and nothing is moved. An item in the front half is taken out the same way, behind the few in front of it.

How many places are free in front is said in the word at 40. Its lowest byte says how many values the block has room for, at most 32, and the rest of it was empty. Whoever reads a list, writes to it or pushes goes by the address, the length and the room, machine code too. So nobody else has to know.

Whoever wants the memory whole does: a list that grows, one whose memory is handed on, and one that goes. That's one function in `held.rs`, and it hands the memory on from where it begins. A list that is full goes back to there if at least half as many places are free as it has items, and takes a larger place otherwise. So a queue moves no more than two items for each that is taken out, however long it is.

`xs.insert(0, x)` is the same thing the other way round. It uses a place that is free in front. Where there is none, the list goes to the middle of its memory, which has room for at least half as many items more. So a list that's used at both ends finds free places at both, and moves a few items for each that comes or goes.

A list that lies in its block, up to 32 items, moves them as before: that's 512 bytes. So does a map.

## What it gives

### In the interpreter

`cig run` beside the version before, both trained and built as they ship. How the machine's code happens to lie moves a program by more than some of the differences here: the version before alone takes from 1.01 to 1.36 of its own best for the same instructions, 1.07 in the middle. So each of the two was built in nine ways that differ in where blocks of code and loops begin. A number is the geometric mean over the programs and the nine, on a slow core of an Intel Core Ultra 7 255H. Behind it are the lowest and the highest of the nine.

| | programs | cycles | instructions |
|---|---:|---:|---:|
| programs that only make things | 20 | 0.92 (0.89 to 0.95) | 0.90 |
| Are We Fast Yet | 12 | 0.94 (0.92 to 0.98) | 0.96 |
| the small programs of `bench/` | 25 | 0.98 (0.96 to 1.00) | 0.97 |

So the interpreter gains 8% on programs that make things and 2 to 6% on the rest. A list that gets its items by `push` takes 0.74 (the VM pushes a single item itself now), a literal of twenty values 0.78, one of eight 0.80, a tree and an object that gets eight fields 0.88. Of the ports Havlak takes 0.85, CD and Storage 0.92, Json 0.94.

Builds that weren't trained showed 0.86 for the first row and 0.92 for the second. That the training had already taken part of it out of the version before is a guess.

No program is over 1.03 in the mean. `deltablue` is at 1.02: it runs for a millisecond and waits for the decoder a little longer. `spectral` showed 1.06 once in eight rounds and is at 1.01 in eight others and in twenty-four. Its runs lie 9% apart by themselves, so the first figure said nothing.

**`kept` gains nothing, with a fifth fewer instructions.** It makes 100,000 objects and goes over them. Making them and letting go of them takes 0.76. But going over many objects that aren't in the first cache can bring a slow core into a state in which it holds a load back until the addresses of all stores before it are known. The counter `ld_blocks.all` goes from 0.2 to 5.4 a turn then, nearly all of them loads of the VM's own, and each instruction of the bytecode waits for the last. The version before never came into it. This one does in more than half of the runs, and in the others it's the faster one. A fast core takes 0.70 to 0.86 for the same.

**The two bits of section 4 cost the interpreter something where it makes very small objects.** One with a single field takes 0.91 of the cycles it took, and 0.84 in a build without the bits. Making one reads its head once more behind what was just written there. Over the ports the bits cost nothing (0.999 on a slow core, 0.996 on a fast one).

### In machine code

That is what it's for. Machine code that knows an object's shape reads its fields with one load where it took two. With a CigCompile that goes by the new blocks (its decision 0039), a warm turn of seven of the ports takes 0.87 of the cycles it took, on a slow core and on a fast one: Storage 0.75, Json 0.81 and List 0.82 on the slow one. Whole runs of all twelve, with their start, take 0.89, Havlak 0.78. (Both sides are plain builds here, not trained ones.)

### Memory

A list or a map of up to 32 values takes one block from the allocator, where it took two. A list's head is as long as its counted cell was, 48 bytes, and a map's is 16 bytes shorter. The values are as long as they were.

| what a run has of its own at its peak | `cig run` | compiled |
|---|---:|---:|
| Havlak, 133 and 117 MB | 0.95 | 0.85 |
| CD, 14 and 6 MB | 0.98 | 0.92 |
| Storage, 9 and 3 MB | 1.00 | 0.94 |

The peak of the resident set is 1.01 to 1.02 all the same in the mean of each of the three sets, and 1.01 in compiled ports. It counts the pages of cig's own file as well, 3.5 of the 4.1 MB of a small program. A run comes to as much code as before, 860 functions with 1.1 MB, but they lie in 44 pieces of 64 KB instead of 41, and the system maps by such pieces. In these builds only what a start runs was put side by side when cig was linked. Where the rest lies was the compiler's choice, and that changed with the code.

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
- A list that loses and gets items in front against a vector through 600 histories, with a floor for how often it begins further on, uses a place in front again, goes back and is handed on. How many values it moves is counted: none while a list is emptied from the front, two for each turn of a queue at most, and its memory stays within four times what it holds.
- Random programs that make, change, share, sort, copy and drop lists and maps, on both engines and beside the version before.
- 67 planted mistakes, among them a value that's dropped twice and one that never is, a row with room for one value more than it has, the block's own room given back as if it were a vector's, a holder that isn't counted, and a list that stays open after an error. A test sees each of them.

## What would undo it

Programs whose lists are mostly made with a few values and then get more. Those keep room in the head's block that they don't use.
