<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0050: A list of numbers has them as such

**Status:** accepted; the runtime's half is built, 2026-12-31 (#388).

## Context

Each item of a list took 16 bytes: a word that says what it is, and one with the value. A list of a million whole numbers took 16 MB, where Node takes 8, and a sieve's flags took 16 bytes each, where one is enough. It isn't only memory. Machine code that reads such a list asks each item what it is, and what comes from memory is twice as much.

Nearly every list has items of one kind. We counted it on the bytecode, over 67 programs (the ports of Are We Fast Yet, `bench/compute`, twenty programs that make things and ten everyday ones). They made 4.8 million lists. Of those that begin as `[]` and get a number or a bool first, 6,308, two got something of another kind later.

## The decision

**1. A list whose items are all whole numbers, all floats or all bools has them as such:** eight bytes each, or one for a bool. A script can't tell. Nothing it prints is another, no error, and nothing about who shares a list.

**2. The list has a length for each kind** ([0036](0036-a-list-and-a-map-are-one-block.md), section 2). At most one of the four isn't zero. So one compare of an index says that it's within the list and that the list is of the kind that somebody expects.

**3. A list gets its kind when it's made or with its first item.** One rule for all: a literal, `repeat`, a range, what JSON's reader makes, what `map`, `slice` or `sort` give back. `[]` has no memory yet, and the first `push`, which gets it some, chooses. A list that has run empty keeps what its memory was for, until something comes that can't lie there.

Whoever makes a list and knows its room beforehand decides, by the items. A literal asks its first and its last before it takes a block. `repeat` goes by what is repeated, `map` by what the first call gives. A slice or a copy has the numbers as they lie where they come from, and looks through the items of a list of values.

**4. An item of another kind makes it a list of values, once and for good.** Then it's as slow or fast as every list was. A float isn't widened to hold an int, and no int is made a float: `print` would show it. Up to four items become values where they lie, since the first `push` takes memory for four values. The way goes from the last item to the first, because a value takes the place of two numbers.

**5. Who only reads never does that.** A loop over a list walks the list itself ([0039](0039-a-loop-walks-the-list-itself.md)), and machine code keeps where a list's items lie over everything that changes nothing. If a builtin made the list one of values under them, they'd read memory that is gone. So whoever hasn't been taught to read numbers gets a copy of the items as values, and the list stays as it is.

**6. Everybody else finds the door closed.** `busy`, the word that says whether somebody has a list open, rests far below zero in such a list. All code in cig that looks into a list asks that word first, and always did. It comes to one function that makes the list one of values. So a place that nobody has thought of is slow once, and never wrong.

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

A kind of value that can't be told by its first word from a number. And whoever reads a list's length by itself, as machine code did up to interface 20, would find these empty: that is why the interface is 21.
