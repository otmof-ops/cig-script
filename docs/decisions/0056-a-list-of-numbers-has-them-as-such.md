<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0056: A list of numbers has them as such

**Status:** accepted; the runtime's half is built, 2026-12-31 (#388).

## Context

Each item of a list took 16 bytes: a word that says what it is, and one with the value. A list of a million whole numbers took 16 MB, where Node takes 8, and a sieve's flags took 16 bytes each, where one is enough. It isn't only memory. Machine code that reads such a list asks each item what it is, and what comes from memory is twice as much.

Nearly every list has items of one kind. We counted it on the bytecode, over 67 programs (the ports of Are We Fast Yet, `bench/compute`, twenty programs that make things and ten everyday ones). They made 4.8 million lists. Of those that begin as `[]` and get a number or a bool first, 6,308, two got something of another kind later.

## The decision

**1. A list whose items are all whole numbers, all floats or all bools has them as such:** eight bytes each, or one for a bool. A script can't tell. Nothing it prints is another, no error, and nothing about who shares a list.

**2. The list has a length for each kind** ([0036](0036-a-list-and-a-map-are-one-block.md), section 2). At most one of the four isn't zero. So one compare of an index says that it's within the list and that the list is of the kind that somebody expects.

**3. A list gets its kind when it's made or with its first item.** `[]` has no memory yet, and the first `push`, which gets it some, chooses. A list that has run empty keeps what its memory was for, until something comes that can't lie there.

- **What is made of a list has the form of that list:** `slice`, `copy`, `reverse`, `sort`, `sort_by`, `filter`, `unique`, `repeat` and `+`, and the copy that a loop walks if it writes to its list. Numbers that lie as such lie so in the new one. Of a list of values it's one of values, and nobody looks what they are.
- **What makes items of its own goes by those:** a literal, a range and `map`. A literal asks its first and its last before it takes a block, `map` what the first call gives.
- **What puts items of others together has values:** `values()`, `flatten`, and the small lists that `chunks`, `zip`, `enumerate` and `entries` make. Whoever compiles a program can't tell what lies in such a pair, so code takes it for values. With numbers as such each pair was made over first, and a loop over the pairs of 1,001 numbers out of JSON took 1.4 to 1.5 times the instructions. As values they're what they were before.
- **What goes into a list lies there as its own items do,** if all of it can: `push`, `extend`, `+=`, `insert` and an item that is written over. Numbers go to numbers as such, though they come out of a list of values. One item that can't, and it's a list of values from then on.
- **JSON's reader** goes by the items where the bytecode is alone. Where there is machine code, compiled into the program or kept from earlier runs, its lists have values, whatever is in them (see "Machine code that can't know").

**4. An item of another kind makes it a list of values, once and for good.** Then it's as slow or fast as every list was. A float isn't widened to hold an int, and no int is made a float: `print` would show it. Up to four items become values where they lie, since the first `push` takes memory for four values. The way goes from the last item to the first, because a value takes the place of two numbers.

**5. Who only reads never does that.** A loop over a list walks the list itself ([0039](0039-a-loop-walks-the-list-itself.md)), and machine code keeps where a list's items lie over everything that changes nothing. If a builtin made the list one of values under them, they'd read memory that is gone. So whoever hasn't been taught to read numbers gets a copy of the items as values, and the list stays as it is.

**6. A list may be as long as it might be before.** A script's ceiling (E514) counts sixteen bytes an item, however the items lie, and so does whoever asks for the memory of a list first ([0052](0052-who-makes-a-value-asks-for-its-memory-first.md)). So a script stops at the same length on the bytecode, in machine code and in a compiled program, and at the one that it stopped at before.

**7. No list takes more memory than it did.** When a long one becomes one of values, its own memory grows, and the numbers at its beginning become values in there, the last one first. So the numbers and the values are never there both. (While the memory moves, the old one is there beside the first half of the new one. That's as much as the list takes afterwards, and what it took before there were numbers.) A list of up to four numbers is made with the room that they'd take as values, which is what it took before. Whoever needs them so has them written over where they lie. For a pair that's 194 instructions and 26 cycles, where another block took 532 and 82 (counted in a test build). A pair that a function without machine code makes comes to that each time it's made, if nobody can tell from the program what is in it.

**8. Everybody else finds the door closed.** `busy`, the word that says whether somebody has a list open, rests far below zero in such a list. All code in cig that looks into a list asks that word first, and always did. It comes to one function that makes the list one of values. So a place that nobody has thought of is slow once, and never wrong.

### Machine code that can't know

Code that takes a list for one of values, and gets one of numbers, could look at each list where it is. That took 1.2 to 13 times the cycles in ten of 24 everyday loops. So it has the list made one of values, once and in front of the loop (`Helpers::made_plain`), and a compiler makes the lists of a program that come to such a place as values from the start. That's why what is made of a list has its form: a `repeat` or a `slice` that looked through the items gave back a list of numbers, and that was made over again.

Under `cig run` a build can know. The record of a run says of each place that looks into a list how that list lay: an index, a write to one, a method, and a `for`, where it begins and in each turn. (A recording is a short stretch of a run. In a long loop it never saw the beginning. So nothing was known of the plainest loops that there are.) That's a byte of four bits beside the kinds that the place met, so that lists of whole numbers alone are told from lists of whole numbers now and of values then. A list that has had no memory yet says nothing. It's format 5 of the record. One of format 4 is refused by its number, as 1 to 3 are, and the next runs write another. So nobody takes what an old record doesn't say for "as values".

**What a text in JSON has in it nobody can say.** In a compiled program no run has come by. Two million floats, read and added up once, took 208 M cycles and 74 MB when they were read as numbers and made over, and 168 M and 59 MB as values. Under `cig run` runs have come by, but one text says little of the next. Rows of three whole numbers and rows of three floats by turns, each read by a function of its own, took 2.75 times the cycles when each row was made over. And where all lay alike it took reading a list often to gain anything: whole numbers that two loops read by index took 1.19 of the cycles as such if each text was read once, 1.10 if the loops went over it five times, and 0.92 with fifty. Floats took 1.00 to 1.03 with fifty. So lists out of a text have values wherever there is machine code.

### A sort by several keys asks once how the keys lie

`xs.sort_by(pack(x) => [x.year, x.name])` looks at every part of every key: to find out what the parts of one place have in common, to make a number of each, and once more where two are equal ([0046](0046-a-list-is-sorted-by-what-its-keys-begin-with.md)). A key may have its parts as values or as numbers, so each look was a question how this one lies, with code for every answer behind it. That was too much to be folded into the loops that look. Each look became a call, and 2,000 records sorted by a text and a number took 1.078 of the cycles.

The first pass over the keys compares their lengths, and looks at each key anyway. Now it finds out as well whether all of them have values. The sorter stands there twice, for such keys and for any others, and the loops have their looks folded in again. That's 0.997 of the cycles for a text and a number, 0.99 for two whole numbers and 1.00 for two floats.

## What it gives

NUMBERS

## What was considered

- **A length and a word for the kind.** Then each access asks two things, and one of them has to be loaded for nothing. By hand, a sieve took 30,600 cycles a round that way and 25,600 with a length for each kind.
- **The kind chosen later,** when a list has more than 32 items. It would have saved two lists in the 67 programs from being made lists of values, with 38 items. And 62% of the items read from lists that begin as `[]` are read from ones that never get longer than that.
- **A list of values that becomes one of numbers again** when the last text has gone from it. Somebody would have to look, and a list with both kinds by turns would go to and fro.
- **Smaller numbers,** four bytes or two, for ints that are small. A sum of two would have to ask whether it still fits. Another day.

## How it is held

HELD

## What would undo it

A kind of value that can't be told by its first word from a number. And whoever reads a list's length by itself, as machine code did up to interface 22, would find these empty: that is why the interface is 23.
