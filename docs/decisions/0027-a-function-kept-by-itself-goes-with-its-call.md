<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0027: A function kept by nothing but itself goes with the call that made it

- Status: accepted
- Date: 2026-12-26
- Amended: 2026-12-28, section 5: a new closure earns by what it holds only when its first while is over and it is still there
- Issue: otmof-ops/cig-script#408, for otmof-ops/cig-script#388 (peak memory, and long runs)
- Related: [`src/holds.rs`](../../src/holds.rs), which is all of it; [`src/drops.rs`](../../src/drops.rs), how deep a value may be dropped

## Context

cig frees a value when its last holder goes. A function holds what it was made beside: on the tree-walker its scope, on the VM the cells of the variables it shares. Its own name is one of those variables. So a function declared inside another and given to nobody was held by its scope, and the scope by the function, and no count of holders ever came to nothing. Each call left its scope behind until the run ended: 480 bytes on the tree-walker, 170 on the VM where the inner function calls itself.

A script that runs for days and calls such a function a thousand times a second keeps 40 GB. It is everyday code, too: a recursive helper inside a function, two that call each other, an object whose methods read it, a callback made in a loop.

## The decision

### 1. Whoever ends looks at who is left

There are few places where such a thing can come to be kept by itself: a call, a block or a turn of a loop ends (`Scope::release`), or a register of the VM gives up its cell (`Machine::forget_cells`). Where nothing else holds the scope or the cell, it is freed as it always was. Where something does, `holds::end` finds out what.

It goes from the ended thing into what it holds, through functions, cells, scopes, lists and maps, and counts the holds it comes across on each thing on the way. A thing with more holds than were come across is held from somewhere else, and so is all it leads to. What is left over is held by nothing but itself, so no script can ask for it again. It is emptied, and the counts free it.

**What the search doesn't see can only make it keep more.** Every hold is in a thing's count, whoever has it: a variable, a register, a value on its way back, the host of an embedding. One that is not come across counts as one from somewhere else.

### 2. It is bounded, and doesn't walk data

One search looks at 128 values at most when a call ends. Functions, scopes and cells come first, lists and maps after them with the shortest first, and it stops as soon as it has come across every hold there is on what it has seen. So a function that keeps ten thousand rows beside a helper of its own costs no walk over the rows.

It goes into a list or a map only when it has come across every hold on it: a table that others read is none of its business. It doesn't go into a scope that is somebody's still.

### 3. Most of it is seen at a glance

A scope that names nothing that could hold it, and one held by functions that only it names, are told apart in one walk over its names, with no table. The same goes for a frame with one shared cell that holds one function. That covers a local helper, whether it calls itself or not, and a function that hands out a closure over plain values.

### 4. What got out is looked at again

A function that was handed out is held from somewhere else when its call ends, and dropped later, where nobody looks. So it is remembered, by a hold that doesn't keep it, and looked at again when something else ends or is remembered. Most of what gets out is dropped soon. So its first look waits until some sixteen others have come (fewer, where they hold much), and finds most of them gone.

What outlives a look is one age older, and its next look is twice as long, from 64 values to 1,024. Each length has its own queue, and the shorter one comes up twice as often. After the longest look the wait doubles, and doubles again with every look after it. So a function that lives as long as the run is looked at a handful of times.

A later look also goes into a list or a map with holds it hasn't come across, last of all, if that has at most half as many values as the look may go through: an object, whose methods hold it, or a map of its methods.

What is remembered, so that nothing which holds itself through a function is missed:

- a scope that something holds when it ends, if one of its names holds a function, a list or a map. On the VM, a cell of which that is true;
- a scope that has ended, or a cell, when a function made inside gives a variable the first such value. A random program found this one: a variable that is empty when its call ends, and gets its function long after;
- on the VM, a closure that captured a list or a map, when it is made. It has a copy of a variable nobody writes again, so an object's methods hold the object with no cell between.

### 5. Only looks that find nothing cost anything

A thing that ends or is remembered earns credit: 16, and 2 for each value it holds. A search that lets something go is free, for what goes was made once and goes once. One that finds nothing is charged for the values it looked at, and none is begun without credit.

A new closure earns 16 when it is made, and by what it holds when its first while is over and it is still there. Most are gone by then, and what they were over they didn't make. They wait as long as they always did: the clock they go by runs on as if each had earned it all. So nothing that is gone waits longer.

(Since 31 December 2026.) Where they wait is a ring of 32 places, twice as many as can come in one while, and each closure knows its own. When it goes it strikes itself out. So nothing of it waits, and its block is free for the next one at once. It used to have an entry in a queue, which kept the block until the entry's turn came, and that took 158 instructions. A closure over a map that is made, handed to one call and gone takes 0.98 of the cycles compiled and 0.97 on the VM, though its map counts it now (section 7).

One that is still there gets a glance first: is each hold on it one from the list or the map that it captured, an object whose method it is? If not, somebody has it just now, mostly a call that hasn't returned, and it goes on waiting without a search. What holds itself by a longer way looks the same, and goes at its next look. Of a map with more than 64 fields a glance can't say it, and it gets its search.

So the cost is in proportion to what a script makes, whatever that looks like, and nothing pauses it for longer than some two thousand values take. And what nobody can ask for is never much more than what somebody can: a round through the remembered things is charged for the latter alone.

**How much waits: at most as much as lives, and what the last sixteen functions were made for.** Whoever is gone and can only be found by a look waits for its first one until some sixteen functions more were made or calls have ended. If it had outlived looks by then, it waits for its next one at most as long as it had lived, since the time from one to the next no more than doubles. So of whatever comes and goes no more wait at any moment than there live. Mostly it's far less. In a program that keeps an object of each turn 54 values wait beside 943 that live, and 436 beside 7,243 when it runs eight times as long.

Two ways to run a script needn't have the same number at a time. Machine code lets go of what a call had in its registers at other places than the bytecode, so this clock runs a little differently there, and the same object is found some turns sooner or later. Of 1,050 generated programs whose objects hold themselves, three had more than 16 values more under machine code at some moment (51 beside 1,092 at the most), and others had fewer. With a look at each function that is made (`CIG_LOOKS=always`, in a build that counts) nothing waits, and then both have the same but for a few registers. That's how the suite of cig-compile tells what waits from what is kept.

Six designs before this one fell to a program each:

- **All at once, when 64 more had come:** a script that keeps a hundred thousand closures would have paused for all of them.
- **Two looks for each newcomer, whatever they cost:** a chain of closures, each of which holds the one before, cost 128 µs a link on the tree-walker, because every look walked along it to its end. It is one to two now.
- **Credit without ages:** twenty objects of one dropped call each paid for a look too short to see them all, where one longer look frees the lot.
- **Ages without a wait** (the first one that was merged, 2026-12-27): `havlak` of Are We Fast Yet hands a closure over a record to its sets a few million times. Each is gone when its call ends. What they earned was spent on the few closures that live as long as the program, up to 1,024 values at a time, and `havlak` took 1.5 times as long. It was not among the 25 programs that were counted. The twelve of that suite are, from now on.
- **Credit for all that a new closure is over** (until 2026-12-28): a closure is made in a moment, whatever it is over, and mostly gone in the next. One over a list of 5,000 earned as much as whoever made that list, and with each something else was due: `havlak` makes two million closures an iteration, and went through all 29 queues 1.7 million times. It does so 0.1 million times now, and takes 0.96 of the cycles on the VM. A script whose closures are handed to one call each takes 0.90, and objects whose methods hold them 0.77 where they come and go. A form that let sixteen closures be new, whatever they were over, had `havlak` at 0.91. But on the tree-walker 19 dropped objects lay about where it had been 4.
- **A search for each that outlives its first while** (until 2026-12-28): of the two million closures that `havlak` makes an iteration, 56,000 were still there then. A search went through twenty to sixty things for each and let none of them go: a call had them, and 99 of 100 were gone by themselves before their second look. With the glance `havlak` takes 0.97 of the cycles on the VM, and 0.96 as a compiled program. The most that waits at once is what it was in 19 of the 21 shapes that the tests know, and a few more in two. In all of them it is the same after 300 turns and after 3,000, which a test holds now.

### 6. An interpreter takes its script's names with it

The functions of a script's top level hold its globals. In a process that ends with the run nobody takes those apart, as before. In one that goes on (an embedding, a test that runs many scripts) they go with the interpreter, unless the host still has a value that leads there.

### 7. An object goes with its last holder

(Since 31 December 2026.) The ring that most programs make is an object with its functions: `self.get = pack() => self.n`. An object with two of them took two entries among what is looked at again, and a search of its own. That was half of all the instructions that it took from its `{}` to its end.

Now a map counts the functions that captured it by themselves (`held.rs`, `Held::captured`). They aren't in the count of its holders. So that one comes to nothing as soon as nobody but functions has the object, and that is when somebody looks at it (`only_functions_hold`): one pass over its fields says how many of the functions are in there that nobody else has. If those are all, nobody can ask for the object again. The functions go, and it goes with them.

- **If somebody has one of the functions still,** nothing goes: a method that was handed on, a callback that outlives its object, another object that knows this one. The functions are counted among the others from then on, so an object is asked once. What holds itself then is found as in sections 1 to 5. Each function is remembered when it is made, as before.
- **Whoever asks how many hold a map gets both counts** (`Held::strong_count`), since that is how one asks whether somebody else can see it.
- **Native code asks nothing new.** Where a thing has other holders it counts one less by itself, and it hands the last one to the runtime. That is where the functions are asked for.
- **A function that runs is held.** Its frame has it. In native code a function can run in the place of its call and has no frame. But before a register lets go of something there, whatever was lent from it gets a holder of its own, and so does the function. The pass finds a function that somebody else has then, and leaves the object alone.
- **A map of more than 32 fields is a table, and nobody goes through that for this.** It is found as before. So the pass looks at 32 values at most.
- **There is room for 65,534 functions over one map.** Any more are counted among the others, and that map is found as before, too.
- **Nobody sees the moment.** The ring used to go at a later look, and goes at once now. No kind of value does anything when it goes but give its memory back: none is a file, a process or a lock.

As they ship, cycles a turn, by turns, medians of 7 runs on a performance core of an Intel Core Ultra 7:

| what a turn makes and lets go of | compiled, before | now | | on the VM, before | now | |
|---|---:|---:|---:|---:|---:|---:|
| an object with two functions, each called once | 796 | 477 | 0.60 | 1,430 | 1,023 | 0.72 |
| one with three, one of them called | 1,049 | 628 | 0.60 | 1,288 | 841 | 0.65 |
| the same, `made(i).add(1).get()` | 1,067 | 670 | 0.63 | 1,478 | 1,013 | 0.69 |
| two of them in a list | 2,192 | 1,321 | 0.60 | | | |
| one whose function is called `sum` | 474 | 257 | 0.54 | | | |
| one that a function of its own outlives | 1,039 | 1,091 | 1.05 | 1,240 | 801 | 0.65 |
| two that know each other, by functions of each | 2,519 | 2,609 | 1.04 | 3,086 | 3,202 | 1.04 |
| a function over a map, handed to one call | 374 | 367 | 0.98 | 510 | 497 | 0.97 |

- An object that a function of its own outlives is asked in vain, and so are two that know each other: that is one pass over the fields of each, and then the search does what it did. On the VM the first of these gains all the same, since the last register that has the function gets another one before the object goes.
- 100,000 living objects with two functions each hold as much memory as before, 55.6 MB, and take 1.02 of the cycles to be made and used.
- `havlak` of Are We Fast Yet makes 2.5 million functions over maps in a run, and none is in an object. It takes 0.99.

Sixteen mistakes were planted in this, one at a time. Fifteen are seen: a test prints something else, or finds something left behind, or crashes. The sixteenth takes away what a new function earns by what it's over. That changes only how soon it's looked at.

## Why this is no garbage collector

The rule is deterministic cleanup by counting references, with no tracing collector, and it stands. Nothing walks the heap, nothing runs on a timer or by how much memory there is, and nothing pauses a script for longer than some two thousand values take. The same script looks at the same things at the same places on every run.

That's true of functions. Since [0050](0050-data-that-holds-itself-goes.md) cig looks for lists and maps that hold themselves too, and that search does go by how much memory they have. It goes through what was written down when something may have closed a ring, and through what only that holds. A script that never does so has nothing on that list.

## What stays until the run ends

- (Until [0050](0050-data-that-holds-itself-goes.md) it was also every list or map that holds itself with no function between: `a.push(a)`, or a tree whose children name their parent.)
- What is held by itself through more than a look goes through: on the VM, an object of more than 512 values whose methods captured it.
- What got out and was dropped waits for its look, and looks come with the next function that gets out. A script that makes no more of those keeps the last ones.

## What else there was

- **A hold that doesn't count, from a function to itself.** Then a function that gets out loses its own name when its scope goes. It would have to be told apart from every other hold, in every place that reads a name.
- **Make a function that only needs itself without a closure.** It helps the VM alone, and one shape of the twenty-one in the tests. It is worth doing for its speed.
- **A cycle collector as CPython and PHP have.** Theirs finds everything, at a price in each object, or at each count that goes down. cig's lists and maps are what its programs are made of.

