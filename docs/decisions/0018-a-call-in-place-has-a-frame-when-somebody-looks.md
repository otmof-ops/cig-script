# 0018: A call in place has a frame when somebody looks

**Status:** accepted and built, 2026-12-25 (#339, step 4b; #279, S5; #256, "The JIT is cig's adaptive optimising tier"). It adds to [0008](0008-exits-for-guesses.md) and [0013](0013-native-code-looks-at-a-value-where-it-lies.md). The compiler's half is cig-compile's.

**Measured:** [adaptive-tier.md](../research/adaptive-tier.md), all of S5 together.

**Research:** [calls.md](../research/calls.md). A call and its return are 568 to 737 machine instructions, nearly half of which is not the call, and moving code did not take it off. What is left is what the call does, so native code has to do without the call.

## Context

A call costs the VM 410 machine instructions, and most functions that programs call often do less than that themselves: 2 to 27 instructions of bytecode, no loop. cig-compile has begun to write such a function where a loop calls it, for functions that work on numbers alone. Those are easy. They change nothing anyone can see, so when machine code meets something it doesn't cover, it forgets what it did and the VM makes the whole call.

A function that reads a list or writes a map can't be begun again. When a test fails in the middle of one, the bytecode has to go on in the middle of it: in a frame of that function, on top of its caller's, as if the call had been made. The same goes for an error raised in there. Which `try` it is offered to, and the line it names, hang on the frames.

So what's needed is a frame that isn't there until somebody asks for it.

## The decision

### 1. The registers are where the call would have them

A `callf`'s callee has its `R(0)` in the caller's `R(A + 1)`: the arguments don't move, and no value is copied to make a call. Machine code of a call in place works on those same places. So a frame can be made at any moment from what the bytecode says (which function, where its registers start, where its caller goes on), and nothing has to be put back first but what machine registers hold.

### 2. The body's tables say which calls it has in place

Each body in a `native` section now has a row for each such call: the call it is inside of, and the `callf`'s pc there. That is all of it. The VM works out the rest from the bytecode when the body is first needed, and holds the rows against it: there is a `callf` at that pc, and a frame of the function it names holds its registers and nothing beside them (no register shared with a closure, no `try` with a record ([0038](0038-a-try-is-found-when-something-is-raised.md)), no burn). A body with a row that isn't so is not used.

**A function with a loop may be such a callee** (2026-12-30). A frame says in how many loops its function is, since a run that ends with its steps says whether that was in a loop. The bytecode has the number at each instruction: what the last `steps` said that a run came by, and all ways to an instruction say the same. So the VM works it out once for a function, the first time it makes a frame from machine code, and looks it up by the pc. Machine code no longer says it anywhere: not in the context at a `steps`, and not in its record before a call. A `finally` that is written out stands in the middle of a loop that it isn't in. So the ways count, and not the place in the code.

The function the body belongs to may have a `try` around the call, and registers that it shares with a closure. But a call ends the cells of its caller from its first argument on, and one in place ends none. So the VM also asks that there be none to end: a caller's highest register with a cell lies below the call's first argument, which is how the lowering lays them out.

When a body is entered, the VM sees to it once that the frames could be made: that so many calls may still nest, and that the register stack reaches far enough. If not, the bytecode has the function, and meets each limit where it always was. Machine code asks nothing on its way into such a call.

### 3. Machine code says where it is, and only on its slow ways

The context has a field for it, `within`: the row of the call the body is in, 0 in its own function. A body sets it before it has the runtime run an instruction in there, and before it stops in there.

- **The runtime runs an instruction** (`run_in`, `again_in`): it makes the frames, outermost first, runs it, and takes them away again.
- **The runtime's quick way** (`quick_in`): it needs the function's instructions and registers, and no frame. None is made. A function value is made there as well, from the call's registers (2026-12-26). One that captures what its maker captured itself isn't: that is in the maker's closure, and only a frame says which one runs.
- **The body stops inside:** the frames are made and stay. The bytecode goes on in the innermost, returns to the ones around it as from any call, and comes back to machine code at the caller's next way in.
- **An error:** the same, and it is offered to the frames from the innermost out.

On the fast way none of this costs an instruction.

The three helpers stand beside `run`, `again` and `quick` and ask them. Machine code knows which one it needs when it is made, so nothing has to be told apart when it runs. The first build had the old three look at `within`. Programs that ask for them often executed 1 to 3% more instructions, most of it because `quick` was no longer one function with what it calls.

### 4. What is learned in there is the function's own

A guess that fails inside a call in place is counted against the body, whose way in it costs. The record it widens and the pc it left at are the callee's, so the next build knows it wherever the function is written. The kept profile gets leaves of a function that has no body of its own for the first time.

## What was considered

- **Helpers that machine code calls to make a frame and to take it away.** This was built first. Around every slow way there were two more calls into the runtime for each level, a check at each way in that the function is loaded, and in the machine code the instructions for all of that. The rows need none of it, and the VM can hold them against the bytecode before anything runs.
- **The frames made from what machine code writes on its way out** (a list of pcs in the context, no rows). It would save the table. But somebody still has to load the functions and see to the room before machine code is in there, and the body would have to ask.
- **Making the frame at the call and leaving out the rest** (the loop, the dispatch). It is what a cheap call between two bodies will be. A frame is 64 bytes, a count of the depth and a look at the stack's end: more than most of these functions do.

## How it is held

- Every comparison the VM's tests make (scripts, hand-made modules, random ones, budgets cut at every step, recordings, native code that comes and goes) also runs with bodies in plain Rust that have every call in place that can be, three deep: an instruction at a time, through each helper, and stopping inside after none, two and three instructions.
- The rows are read as hostile: the format refuses one that is inside of itself or of none, and the VM a body whose rows aren't its bytecode's.

## What would undo it

A callee whose frame holds more than registers. A `try` with a record needs its place on the stack of tries, which can be had from the bytecode in the same way, when there's a program that asks for it.
