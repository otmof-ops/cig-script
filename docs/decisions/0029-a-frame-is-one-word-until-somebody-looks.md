<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0029: Machine code calls by itself, and a frame is one word until somebody looks

**Status:** accepted and built, 2026-12-27 (#388, S5: experiment E2). The compiler's half is cig-compile's decision 0026.

## Context

A function's machine code could not call another function's. It asked the runtime to run the call, and the runtime made a frame, ran its own loop on it, found that the function had machine code too, made a context and a table for it, and entered it. The way back was as long. That's about 700 machine instructions for a call and its return, where the bytecode takes 530.

With every function in machine code, this machinery took 22 to 57% of the time in nine of the twelve programs of Are We Fast Yet.

## The decision

### 1. Machine code makes the call

A body looks in the called function's row whether there is machine code to enter, and enters it. When that function returns, its code puts the result where the caller has it and goes back. The runtime hears of neither.

There's a row for each function of a program (`cig_native::frames::Functions`): where its code is, where its site cells and its constants are, how many arguments it takes, how often machine code called it, and where its typed entry is. A function value has the address of its function's row in its block. So a call of a value finds the same row, and a row outside the table is some other program's function.

**A typed entry is called the same way,** and it needs less. It works on its arguments alone: numbers, handed over in the context's slots, with the result in the slot after them. It has no frame, and nothing it does can be seen before it returns. When it fails, the caller puts the steps back and has the runtime make the call, which raises the exact error. The row says which types the entry takes and gives, so code compiled for other types never calls it.

### 2. A frame is one word

The runtime needs a record of every call that hasn't returned: an error unwinds them, a sample reads them, the depth counts them. A record has thirteen fields. Machine code writes one word of it, the pc of the call with a mark that says the record is new. All the rest is said by the function that makes the call and by its registers: which function it calls, where that one's registers begin, how deep it is, which closure it runs.

The runtime works those out when it has to look, and most calls are over before it does. The one thing nobody could find out later is how many steps were left when the call was made. That's written beside the word.

### 3. The runtime notices for itself

A body's helpers are answered by a host, which knows whose registers it's asked about. The record it stands at has a mark. When a helper is called and the record on top hasn't got that mark, machine code made calls or ended some, and the host takes in the new ones, oldest first, and stands at the last. That's one load and one test in front of every helper.

Machine code also writes which loops its frame is in, and nobody tells the interpreter, which counts the loops it's in to know when one never ends. So the host sets that count whenever a frame comes back to it. Kept by differences, the count was wrong once machine code had written over the number the difference was taken from, and a program was told that a loop never ends when it was in none.

### 4. Three ways a call can end

- **The function returned.** Nothing else happens.
- **Its body stopped before that:** a guess failed, its steps ran out, an error was raised, or the runtime took the frame. The caller asks the runtime to run the function on to its return (`carry`), from exactly where it stopped, and goes on after the call or passes the error up. The calls in place that it was made in got a frame each for that, and maybe a closure to run. Those go again with it. (At first the closures stayed, one for each such call, with all that they had captured, until the frame around ended. No release had that.)
- **It was never entered,** because there was no room or no machine code yet. The runtime makes the call as it always did.

### 5. One bound for three limits

A call needs room for its record, a place under the depth limit (E506), and room on the machine's own stack for the body. All three grow by one call at a time. So the runtime works out how many calls fit, and gives machine code the address where the records end. One compare holds all three. Past it the runtime makes the next call, looks again how much room there is, and raises E506 where it's due.

### 6. Which functions machine code may call

One whose frame is its registers and nothing else: no `try` with a record ([0038](0038-a-try-is-found-when-something-is-raised.md)), no open burn, no register that a closure shares. The runtime opens a function's row after it has entered its body once, and its typed entry's after it has called that once. It shuts both when the body is given up, when it's on trial, and when another build of the machine code arrives.

A build can arrive while the program runs, and a frame then goes on in the body it was in. So a row is only ever opened with a body of the newest build, and the host keeps the body the VM entered instead of looking it up again by its function.

### 7. A body pays for its own guesses, still

A body whose guesses keep failing is given up ([0008](https://github.com/otmof-ops/cig-compile/blob/main/docs/decisions/0008-native-code-on-the-vms-frame.md) in cig-compile). What it did is counted in steps, and the runtime doesn't see the steps of a call that nobody looked at. So a call by machine code counts for 8 of them: it saves hundreds of instructions, where a step saves tens. The steps up to a call are the caller's, those after it the function's.

### 8. Bytecode beside machine code

Most programs are part one and part the other. A function that has machine code runs its bytecode between two places where that can be entered. The VM ran it on a loop of its own, and left that loop at every call and every return: 390 instructions a call more than in a program with no machine code. Now the VM's fast loop runs such a frame like any other, and leaves it where the machine code opens.

### 9. Texts

The layout says where a text's length and its bytes are, for machine code that compares two of them where they lie. A block begins at a multiple of eight bytes, so whoever reads its last word whole stays inside the page.

## What it costs a run that has no machine code

Nothing: 1.001 of the instructions and 1.001 of the cycles over the twelve programs.

## What was considered

- **Machine code writes the whole record.** That was the first design: thirteen fields, about 25 instructions a call, and each of them known to the runtime anyway.
- **A shadow stack beside the frames,** which the runtime reads when it looks. It's the same word in a second place, with two stacks to keep in step.
- **Finding the frames from the machine's stack,** with a map for each return address, as many compilers do. It would leave no word to write. But every body would need a map, a tool that checks them, and an unwinder for each system, to save one store.
- **A counter for the depth and a look at the stack pointer.** Two more questions a call, which the one bound answers.

## How it is held

- The VM's tests have bodies in plain Rust that make calls the way machine code does (`cig_native::by_hand`). Every comparison of the VM's test suite also runs in nine styles of them: calls that return, that stop at once, after two or three instructions, with guesses that fail, with recordings, and calls made from inside a call that is written in place.
- With debug assertions on, the host checks each time it takes over that the context names the record it stands at.
- Other tests count what happened, since a run that made no such call would agree just as well: which calls were made so, how often the host moved, how many calls it took in at once, and what was refused, given up and shut.
- cig-compile's differential suite runs generated programs whose functions call each other, with machine code for each, on every engine.
- 42 mistakes were planted in the runtime's half, one at a time. The tests see each of them.

## What would undo it

A record that machine code can't leave to be worked out: a call whose function or registers can't be read from the instruction and the frame it's in.
