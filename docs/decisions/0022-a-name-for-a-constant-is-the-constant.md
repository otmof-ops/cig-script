<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0022: A name for a constant is the constant

**Status:** accepted and built, 2026-12-25 (#339, step 4b; #279, S5; #243).

**Research:** [closures.md](../research/closures.md) (what a captured variable costs, and that most are copied into the closure and never written) and [calls.md](../research/calls.md) (a function that captures nothing is called by its number).

## Context

The adaptive tier's list (#279, S5) has a guess on it that nothing had made yet: that a value which was the same whenever a run looked is a constant. Before a guess, the question is what of a script's constants isn't known without one.

```
stick MOD = 1000003
pull next(s) { snuff (s * 48271) % MOD }
```

`MOD` never changes, and the text says what it is. It cost as much as a variable all the same:

- `next` captured it, so it was made as a closure.
- Every use read it through that closure, and then ran the general `%`, where a constant has an instruction of its own.
- A function that captures something isn't called by its number. It's called through the value that holds the closure, and so was everything that called it.
- Native code read the captured value at each turn, asked for its type, and divided by a number it didn't know. A division by a known one is a multiplication.

## The decision

**A `stick` whose declaration gives it a constant is that constant wherever a function reads it.** The constant may stand in the text, or come of others by an operator that can't fail: `stick HALF = -LIMIT`, `stick NAME = PREFIX + "-log"`. The functions that read nothing else from outside then capture nothing.

It's the last step of the lowering before it works out who captures what (`src/lower/cir/constants.rs`). Everything behind it sees a constant where there was a name, so it needed nothing new: not the bytecode, not the VM, not native code.

**No read comes before the declaration.** A name is looked up as a script runs, and one that isn't declared yet is an error, or another variable further out. The lowering refuses a script where that could happen, and the tree-walker runs it. What it goes by is what each function captures, so it decides first, and the constants are put in after.

What stays as it was:

- a `roll`, and a `stick` that holds a list, a map, or what a function gave;
- an operator that could fail: it runs where it stands, and raises there;
- a text of more than 64 bytes. Each function has a table of its own constants, so the module would have the text once for each function that reads it.

## What it gives

User cycles on one performance core of an Intel Core Ultra 7 255H, against the build before:

| | |
|---|---:|
| a loop that calls a function like `next`, with both numbers named, on the bytecode | 0.81 |
| the same, warmed | 0.21 |
| the game's loop, which names the width and the height of its field, warmed | 0.98 |

A name costs nothing any more: the first loop takes the same machine instructions as with the numbers written out. The 62 other programs that were measured name no constant in a function they spend time in, and run what they ran. Of cig-orchestrator's 1,038 functions 33 more capture nothing, and it lowers and starts in what it took.

## What was considered

- **The guess itself.** Native code would compare the value with the one a run saw, and leave where it's another. The profile would have to hold values for that. It holds types, the fields of maps and which functions were called, and no value a script computed. That is worth keeping: a profile lies in the tin of whoever ran the script. What a guess would find beyond this is an argument or a variable that happens to stay the same. A loop's limit is held in a register already, and a divisor is the one place where knowing the number saves more than the comparison costs.
- **Putting the constant in where the name is resolved.** It saves a walk over the script, and takes away what the refusal above goes by.
- **A pass, between two checks.** The verifier holds a read of a captured slot to be an effect, since it can't see that the slot is declared by then. The lowering knows.

## How it is held

- Each kind of constant, each kind that is none, the length of a text and the operators that can fail; which slot is meant where a name is used twice; functions inside functions; and the scripts that are still refused.
- The differential suites run every script on the tree-walker, on the bytecode and with native code.

## What would undo it

A way to change a `stick` after its declaration.
