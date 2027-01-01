<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0043: A list that loses its first item begins one further on

**Status:** accepted and built, 2026-12-30 (#388, S5: idea I224).

## Context

A queue is what everybody writes with a list: `q.push(x)` at one end and `q.remove(0)` at the other. `remove(0)` moved every other item by one place, and `insert(0, x)` did so too. With 80,000 items that's 1.3 MB each time. So a queue took time by the square of its length, and nothing in the script says why. Emptying a list of 80,000 from the front took 1.1 seconds. Python takes 430 milliseconds for that, Node 425, and Ruby 1.2: it moves the beginning of the list and not its items.

We found it as we found the others of its kind: by asking of each thing that a script does all day how long it takes for four times as much.

## The decision

1. **The list begins one further on.** The address of the first item goes on by one, the length and the room go down by one, and nothing is moved. An item in the front half is taken out the same way, behind the few in front of it.
2. **How many places are free in front is said in the last of them,** in the word right in front of the first item, and a bit in the list's state says that there are any ([0036](0036-a-list-and-a-map-are-one-block.md)). Whoever reads a list, writes to it or pushes goes by the address, the length and the room, machine code too. So nobody else has to know. (Until 2026-12-31 it was in the upper bytes of the word at 40, which lists need for something else now.)
3. **Whoever wants the memory whole gets it from where it begins.** That's a list that grows, one whose memory is handed on, and one that goes. Two functions in `held.rs` know the way back, and nobody else asks.
4. **A full list goes back to where its memory begins if at least half as many places are free there as it has items,** and takes a larger place otherwise. So a queue moves no more than two items for each that is taken out, however long it is, and its memory stays near what it holds.
5. **`insert(0, x)` is the same thing the other way round.** It uses a place that is free in front. Where there is none, the list goes to the middle of its memory, which has room for at least half as many items more. So a list that's used at both ends finds free places at both.
6. **A list that lies in its block moves its items as before,** up to 32 of them. That's 512 bytes. So does a map.

## What it gives

Milliseconds in `cig run`, a trained build, for so much of it and for four times as much:

| | | before | now |
|---|---|---:|---:|
| `remove(0)` until it's empty | 20,000 and 80,000 items | 60, 1,100 | 0.7, 2.7 |
| `insert(0, x)` from nothing | 20,000 and 80,000 items | 68, 1,130 | 1.9, 5.1 |
| `push` two, `remove(0)` one | 20,000 and 80,000 turns | 63, 1,120 | 2.7, 6.8 |
| a queue of 1,000: `push`, `remove(0)` | 100,000 and 400,000 turns | 23, 88 | 3.3, 13 |
| both ends of 1,000 by turns | 100,000 and 400,000 turns | 27, 107 | 4.3, 17 |

A queue of 1,000 objects holds 860 KB after 3,000 turns and after three million.

Nobody else pays for it. Over five layouts of the trained build, `bench/compute`, the ports of Are We Fast Yet and the twenty programs that make things run 1.000, 0.999 and 1.000 times the instructions they did, and 1.001, 1.000 and 1.002 times the cycles on a fast core.

Taking an item out in the middle still moves up to half of the others. A list isn't made for that.

## What was considered

- **The number of free places in one of them,** and a bit in the head that says there is one. A value's place holds something that is no value then, and whoever frees a list asks one thing more. So at first the number went into the word at 40, which had seven bytes to spare. Since 2026-12-31 lists need that word, and it's done this way: what is asked more is a bit in a word that is read anyway.
- **A ring,** where the list's end goes on at the beginning of its memory. Nothing would ever be moved. But then an item isn't at the first one's address and so many places on, and everybody who reads a list would pay for that, machine code in each loop.
- **All the free places in front when somebody puts something there.** It was built that way first. A list with room for exactly half as many items more went to and fro: `insert(0, x)`, two `remove(0)` and a `push`, over and over, moved all of it twice for each four calls. No test had seen it. It was found by reading, and now a test runs every order of two calls that put one in and two that take one out, over seven sizes of memory.

## How it is held

- A list that gets and loses items at both ends and in the middle, grows, is cut, reversed, copied and handed on, against a vector through 600 histories: what is in it, how many holders each value has, and what memory is out. Each way through the code has a floor for how often it ran.
- How many items are moved is counted: none while a list is emptied from the front, two for each turn of a queue at the most, eight for each call at both ends. Its memory stays within four times what it holds.
- Miri runs those tests by both models of borrowing and with strict provenance.
- 17 planted mistakes, among them memory given back from where the list begins, room that's said too large by the places in front, a list in its own block that begins further on, and the first form of `insert(0, x)`. A test sees each of them.
- `tests/scripts/16-queues.cig` has queues, both ends, and a list that loses its first items while a loop walks it, on both engines.

## What would undo it

Somebody who has to find a list's memory by its items alone. There's no way to it but the bit in its state and the word in front of the first item.
