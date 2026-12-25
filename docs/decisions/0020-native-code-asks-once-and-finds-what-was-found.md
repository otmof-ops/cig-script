<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0020: Native code asks once for a push, and finds a field where it was found before

**Status:** accepted and built, 2026-12-25 (#339, step 4b; #279, S5). The compiler's half is cig-compile's decision 0020.

**Research:** [allocation.md](../research/allocation.md), entry 1: CPython's list literal takes the values it is made of, and counts none up to count it down again. For the fields: how an inline cache goes from one shape to several and then to a lookup all sites share, in cig-compile's study 04, entry 11.

## Context

Native code asks the runtime for what it cannot do itself, through a table of helpers. Two of those questions took most of the time in loops that do ordinary things.

**`xs.push(v)`.** The bytecode copies the list to the call's registers, puts the value beside it, and gets the list back from the call. Native code did the same: one question to share the list, one to load a text, and one to push, which cloned the value and the list and freed what it had cloned. In a loop that draws a frame of text, a push of one character took some 345 machine instructions, and 27 of them put it in the list.

**A field of maps of several shapes.** A field instruction remembers the shape of the last map it found its field in, and where it lay ([0013](0013-native-code-looks-at-a-value-where-it-lies.md)). Native code compares a map's shape with that one and reads the field. In a loop over things of two kinds the shape is the other one in every turn. Then the runtime looked for the field by its name, each time, and remembered it until the next turn: 870 machine instructions a turn where a loop over one kind takes 137. The bytecode was faster, at 700.

## The decision

### 1. A pushed value moves

`push(list, value, dst)` takes the value out of its register, which holds null then, as a call takes an argument nobody reads after it. Nothing is counted up to be counted down again. When `dst` is the register the list is in, nothing is written.

Two bits in `value` ask for something else: the register keeps its value and the list shares it (`PUSH_SHARED`), or the number is a constant's (`PUSH_CONSTANT`). And `dst` can say that nobody reads the result (`PUSH_NOWHERE`). So a compiler that knows more than the bytecode says can have a list added to where the script has it, with a value from where that is, in one question.

### 2. What a site knew is kept

A site's cell is still what is looked at first. When it is written over, what it held goes into a table that all sites of the program share. A row is chosen by the site's address and the shape, and says whose it is, so a row that another site took is no answer and never a wrong one.

The runtime looks there before it looks for the name. So does native code, by itself: the table's address is in the context, and `layout::way_at` is the rule both go by. It takes a dozen machine instructions.

A program that has no site with two shapes has no table. Native code reads an empty one then, which costs no memory and no test.

## What was considered

- **Several cells for each site.** Four of them would need no table, and quadruple what every function has per instruction, for the few sites that meet a second shape.
- **A cache by the field's name, for all sites.** It would find a field that another site found. The name has to be known to native code by a number, which nothing gives it today, and a site finds all its shapes in its first few turns anyway.
- **Shapes from the profile, compared one after the other.** It is the fastest for two or three. A shape's number is a run's own, so the runtime would have to translate the key lists of a profile when it loads the code. It stays possible: the table is what finds the shapes a run did not see.
- **Adding to the list in native code.** It would save the question where the list has room. The room is a field of the standard library's vector, whose layout is not promised.

## How it is held

- The host's `push` is tried with every form of its operands, and with a list, a register and a constant that are not there: nothing is changed then.
- The table's rows are tried for whose they are, for two that share one, and for how far apart a function's rows lie.
- A loop over three shapes looks for each name three times and no more. Scripts whose maps change their shape while a loop walks them run on the tree-walker, on the bytecode and with native code, and print the same.

## What would undo it

A shape whose number means another set of keys later in the run. Numbers are given once today.
