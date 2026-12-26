<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0028: Machine code reads lists, maps and counts where they lie

**Status:** accepted and built, 2026-12-27 (#388, S5: experiment E1). The compiler's half is cig-compile's decision 0025.

## Context

Machine code knew four things of a value: how large it is, where its tag is, where its number is, and which tags are plain ([0008](https://github.com/otmof-ops/cig-compile/blob/main/docs/decisions/0008-native-code-on-the-vms-frame.md) in cig-compile). For everything else it asked the runtime: where a list's items lie, which shape a map has, to share a value, to let go of one.

Each question is a call through a table, into a function that catches panics, finds the register, checks what it holds and answers through the context. That's 40 to 100 machine instructions for something that takes three to seven where it lies.

Of twelve programs of Are We Fast Yet, with every function in machine code, those questions took up to a fifth of the time. Where a program walks records (`list`, `towers`), leaving them out takes 0.58 of the cycles it took.

[0020](0020-native-code-asks-once-and-finds-what-was-found.md) says why it was so: "The room is a field of the standard library's vector, whose layout is not promised."

## The decision

### 1. The layout is cig's to promise

`cig_native::block` states it, and it's part of the interface (version 10):

- every block that a value owns begins with the count of its holders;
- a list's block and a map's have a flag that is zero while nobody reads or changes them, the room there is, the address of the first item, and how many items there are;
- a map's block has its shape, and an entry's value begins eight bytes into the entry.

### 2. It's held before anything rests on it

What cig's own types decide is held at compile time, beside those types. The rest is laid out by Rust's library, which promises nothing. So each run that loads machine code first makes a list and a map, and compares their blocks with the constants. It costs two small allocations.

Where a block lies otherwise, the program runs on its bytecode, and `cig` says why. That can only happen to a cig somebody builds with another Rust than the one the repository pins. For that one a test fails first.

### 3. What machine code may do

- **Read** a list's or a map's items, and write over them, while the flag is zero.
- **Add** an item behind the last where there is room.
- **Count** one holder more, and one less while there's more than one.

The last holder is the runtime's to take away: that frees the block and everything in it, and may run deep. Machine code never writes the flag, the room, the address or the shape.

## What was considered

- **A list and a map of cig's own making,** in place of the library's vector in the library's cell. It would promise the layout outright, and could put a small list or a record in one block with its head. That's a change to every part of cig that touches a list, so it needs a measurement of its own. The constants here would stay, with other numbers.
- **Measuring the layout at each start and telling machine code the offsets.** Every access would load an offset first.
- **Faster questions:** a helper without the panic guard, by address and not by register. It was the smallest change, and still a call: everything that lives in registers goes to the stack around it.

## How it is held

- `cig_native::block`'s tests hold the library's layout to the constants, and see that one wrong word is no agreement.
- A test does the same for cig's own lists, maps, functions and texts.
- The compiler's audited build asks the runtime again at each view that machine code read by itself, and stops with a defect where the two differ. The random programs of cig-compile's differential suite run through it.

## What would undo it

A list or a map whose items lie in more than one piece.
