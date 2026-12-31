<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0034: A record keeps its values alone

**Status:** accepted and built, 2026-12-28 (#388, S5: experiment E15, idea I122).

## Context

A map of up to 32 keys is a row: its entries one after the other, a key and its value each, 24 bytes. A map that a script uses as a record has a *shape* too, a number that says which keys it has and in which order. So a record said twice what its keys are, once by its shape and once by the keys themselves.

The second time had a price. A key is a string that is shared, and shared means counted: making `{x: 1, y: 2, z: 3}` counted three strings up, dropping it counted them down, and copying it did both. An object of eight fields took 192 bytes for its row, and a third of them were keys that every other object of its kind had as well. The processor's cache held a third fewer objects than it could.

V8 and LuaJIT, in their ways, keep the keys with the kind of object and not with each one.

## The decision

### 1. A map with a shape keeps its values and nothing else

One after the other, 16 bytes each, in the order of the shape's keys. The keys are the shape's. Nobody counts a key when a record is made, copied or dropped.

### 2. A shape's keys are found by its number

The tree of shapes knows them: each shape is its parent and one more key. Who wants them side by side, to walk a map or to look up a key that the script computed, asks for a list. It's made the first time somebody asks for that shape's, and kept. Most shapes never have one: a field is added, read and written by the tree and by what its place in the code keeps.

**Who writes under a key that the script worked out, and that's there, asks for the list too** (amended 2026-12-31). `counts[word] = n` went the way of a new field: it asked the tree each time whether the shape has a child under that key, and then walked up the tree to find that it has the key itself. A loop that does nothing but such stores took 387 instructions for each, where it had taken 232 when a map had its own keys. Who does it once does it again. So the first such store has the shape's keys put side by side, and the next finds its key there as a read does. A key that is new asks the tree as before, and makes no list. And the fast loop's first tier makes every store under a text itself. It was the second tier's, and the way there was as long as the store.

Whoever looks for a key that isn't there asks by the list as well. Nothing remembers that a shape lacks a key, so `o?.none` would climb the tree each time.

### 3. A map without a shape has a list of its own

A dictionary, a map that lost a key, data nobody has asked for a field yet: such a map keeps its keys in a list beside its values. Maps that came with the same keys, like the objects of a JSON array, share one list. It's copied before one of them changes its keys. Past 32 keys a map is a table, as before.

Which of the three it is (a shape, a list, a table) stands in the map itself, and the shape lies in the same place in all of them. So whoever wants to know the shape reads one word, and whoever wants an entry of a large map is there with one question. A place in the code that found a key in such a map remembers where. It looks there first, takes key and value in one step, and compares short keys in two words instead of byte by byte.

A script can't tell any of this apart. The order of the entries and what is equal to what are the same.

### 4. Interface 13

Machine code reads a record's values where they lie, so it's told: an item is 16 bytes, and its value begins at its start. Code that was made for interface 12 isn't loaded, and what `cig cherry` kept is made again.

**No list and no map is borrowed while machine code runs.** Rust guards each with a word that says whether somebody reads or changes it. Machine code asked that word whenever it met one, and it never said yes: what runs a script's function needs the interpreter, and nothing that holds a list or a map open has it. Every borrow in this repository was gone through for it. So the interface promises it now, and machine code may stop asking. A program that has cig built in and offers it machine code makes the same promise: it calls no function of the script's while it holds a list or a map open.

And one thing more. A function's places in the code, where each keeps what it learned, are known from the moment the function is loaded. They were known once it had machine code of its own. Machine code of another function may ask them, for instance which shape the maps of a literal get.

## What it gives

The interpreter in builds as they ship, beside the one before. Each number is the median ratio of 12 pairs of runs, moments apart (the ports: 5). For a set that's the geometric mean over its programs, with its 95% interval.

| | programs | cycles | instructions |
|---|---:|---:|---:|
| programs that only make things | 20 | 0.92 (0.92 to 0.93) | 0.95 |
| large maps, missing keys, fields of many kinds | 10 | 0.85 (0.84 to 0.85) | 0.89 |
| the small programs of `bench/` | 25 | 0.99 (0.99 to 1.00) | 0.99 |
| Are We Fast Yet | 12 | 0.98 (0.98 to 0.99) | 0.98 |

Objects of three fields made one by one take 0.76, of eight 0.81, a literal of twenty values 0.75. A field that's read and written in a map of 40 keys takes 0.73, one that's written 0.87. The most over: `dispatch` 1.03, JSON output 1.03.

## What was considered

- **The keys' list at the shape from the start.** One load less for whoever wants it, and a list for each of up to 65,536 shapes, most of which nobody asks.
- **Keeping the keys and not counting them** where they are the shape's. It saves the counting and not the room, and each entry would have to say whose its key is.
- **One pointer for the list and the table.** That was the first version. Whoever wanted an entry of a large map had to follow it to find out which it was, and to change one, to ask that nobody else had it. Fields of such maps took 1.06 of the cycles they had taken, written ones 1.24.
- **No list for maps without a shape,** a row with keys as before beside the new one. Two kinds of rows, and every function that touches a map asks which.

## How it's held

- What always holds of a map is written down at its type and is one function. A build with debug assertions asks it wherever a map was changed: a map with a shape has as many values as the shape has keys and no list; one without has a key for each value.
- A random history of five maps against a model: asked for shapes, copied, repeated, changed after a copy.
- 50 planted mistakes, 22 in the first version and 28 in this one, all seen. 10,700 random programs of what maps can go through, the same on both engines as before.
- A list of keys that is made where nobody should ask is counted by a test.
- Every script of cig-compile's corpora, as machine code on the new rows.

## What would undo it

Programs in which most maps are small and have no shape. Those have two blocks more than they had: one for the list and one that says how many share it.
