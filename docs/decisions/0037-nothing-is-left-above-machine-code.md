<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0037: Nothing is left above machine code

**Status:** accepted and built, 2026-12-28 (#388: experiment E20, its first step, the runtime's half).

- Related: [0029](0029-a-frame-is-one-word-until-somebody-looks.md) (a call that machine code makes); cig-compile's decision 0037 (who returns lets go)

## Context

The registers of a call lie over those of the call before it. A frame that ends leaves in its registers what they had, and whoever is called there next lets go of it when it writes there. That costs the VM nothing: it writes to a register by letting go of what was in it.

Machine code knows what its registers have, and writes without a question where nothing can be there. At the beginning of a function it knew nothing. So each call began with a look at all of the function's registers.

## The decision

### 1. The rule

No register above a body's own owns anything when machine code is entered or goes on (interface 15):

- **Machine code sees to it for itself.** A function that returns has let go of all that its registers held. Before a call that machine code makes nothing lies above the arguments.
- **The runtime sees to it for its own frames,** where it hands over to machine code: when it enters a body, when it calls one, and when a helper comes back that ran functions of the script.
- **The runtime sees to it for a call that it carries out for a body** (`run`). Here something may lie above the arguments: a function that the body has in place has its registers above those of the function the body is of, and what it left there is nobody's any more. The body knows of it and is right to leave it. Whoever is called isn't told. So before it runs an instruction for a body, the runtime says how far that body's registers reach, those of its calls in place among them.
- **Behind a call there is its result, and nothing above that,** whoever was called. A function of the script takes over what it is given. A builtin that is called through a value reads it where it lies and leaves it there, so the runtime lets go of it. One function says for every instruction where what it is called with lies (`lies_from`), and `run` tidies up by that behind whatever it ran. No other instruction puts anything above the registers that it writes.

The VM's frames leave their registers as they did, until the next sample (section 4). The interpreter pays for this only where machine code is near: a machine without bodies has none of it.

### 2. How the VM knows what to look at

The machine keeps one number, `high`: no register from there on owns anything, but for those of a body that runs, which knows of them. It goes up to the end of a frame when the VM begins to run that frame, whoever made it, and to the end of a body's registers when a helper is to run something for that body. When machine code is about to go on, the VM lets go of what lies between the end of what that one may look at and `high`, and `high` comes down to there. So each thing that was left is let go of once, which is what the next frame there would have done.

### 3. Why no address in the context

The first plan was one word that machine code compares with its first register at each call: nothing from that address on owns anything. It can't be right. The registers of a caller and of the function it calls overlap: what an ended frame of the VM left above the called function's registers may lie among those of the caller, whose picture says that its own registers own nothing there. The caller would write over it and lose it. The runtime knows both ends when it hands over. So it tidies up there, and machine code asks nothing at all.

### 4. At a sample the VM lets go, too

(Since 2026-12-31.) What a frame left in its registers waits for the next one there. That may be long in coming: a script reads all it has in one function, and goes on in a loop at the top level or calls only small ones. Then the registers of the first function hold everything it had, to the end of the script. Two lists of a million texts, the second made when the function with the first had returned, took 99 MB on the VM and 69 on the tree-walker, whose variables go with their scope.

So at each sample (cig-script's record 0004: every 16,381 steps, some half a millisecond) the VM lets go of what lies above the innermost frame's registers. Where it keeps `high`, that says how far. A machine without bodies looks at all the registers it has and gives back what is above, so it doesn't look at them again. No call pays for it. A run that takes no samples does as before.

## How it's held

- **The runtime's own tests, with debug assertions.** Each time machine code is about to go on, the whole register stack above is looked at. This look knows no exception, and needs none. Where it stops, a list or a map is about to be left behind for good, also if the body that runs did nothing wrong: until 2026-12-30 `run` said only how far the function's own registers reach. The look stopped at a script whose machine code was right, and behind it was a loop that left two lists in every turn. The bodies that these tests write in Rust hold their callers to the rule too: one that finds something in a register that is no argument stops the test. The first form of this raised `high` where a frame is made, and 31 of 1,219 tests stopped there: a frame that the VM goes on with after an error or a return had been made long before.
- **Behind every instruction that a host runs for it** a body written in Rust looks at all of its registers. Each holds what it held before, but for those that the instruction writes, and above the result of a call there is nothing. What a builtin leaves lies among the caller's own registers. The look at the stack begins above those and doesn't see it.
- **cig-compile's scripts and random programs** under a runtime that counts what is left behind and spoils what it frees.

## What would undo it

A frame of the VM that has thousands of registers, on top of which machine code is entered again and again. Each thing left there goes once, but the way to it is as long as the frame. No program here has such a one.
