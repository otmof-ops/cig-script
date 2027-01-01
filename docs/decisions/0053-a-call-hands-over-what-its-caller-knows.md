<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0053: A call hands over what its caller knows

- Status: accepted
- Date: 2026-12-31
- Amends: [0029](0029-a-frame-is-one-word-until-somebody-looks.md) (sections 1, 2 and 5)
- Issues: otmof-ops/cig-script#388

## Context

Machine code calls machine code since 0029, and a program made of small functions spends much of its time on the way in and out. Three such calls were taken apart by hand, one thing after the other: a recursive function over linked records, one that moves disks between piles, and one that swaps items of a list. They take 38.5, 35.3 and 21.7 cycles a call, where C++ takes 12.6, 7.3 and 6.2. No single thing makes a call dear. A good part is that both sides ask for what one of them knows:

- The caller writes how many steps are left to memory, and the function reads it there. At the return the other way round.
- The function reads from memory which record is on top, moves it on by one, and writes it back. At its return it does all of that again, and the caller reads where its own registers are.
- The function asks whether there is room for its record, and again whether there is room for its registers.
- The caller asks whether the function has machine code. The function asks of each literal whose maps it reads whether the literal's function is loaded.

## Decision

### 1. What the caller has in a register it hands over in one

A body is entered with the address of its function's registers, the steps that are left, the record of the call, and the first four arguments. The caller has written the record: what the function is called with, where, and how many steps were left. So the function reads neither the steps nor the record on top from memory.

### 2. A body comes back alike, whoever entered it

It gives back how it ended and a word: the function returned, with the tag of what it gives and the value itself; or the body stopped, and why. And it gives back how many steps are left. It used to keep a word that said who had entered it, and to leave its return to the VM if that was the runtime. Now it returns in either case, and the runtime ends the frame that it had made.

**Nobody moves the record on top at a call or a return.** Only the runtime reads it, when a helper wants to know its frame, or a body stops. So a body writes its own record there before it calls such a helper. And when a body stops, whoever called it knows which record that was.

### 3. Registers and records stay where they are

They were a `Vec` each, which moves when it grows. So a body read again where its registers are, behind each call and behind each time it had the runtime do something.

Now a machine that runs machine code has them in memory that never moves (`cig_native::room`), as long as they can ever get: the registers that a script may have at all under its ceiling (`CIG_MAX_ALLOC`), and a record for each call that can nest. By default that's 171 MiB of addresses, and hardly any memory: the system gives a page when it's first touched. Such a page is zeros, which is what an empty register is.

- **Nobody asks for room for registers.** The runtime says up to which record calls may nest, as before. It counts 1,024 registers for each of them, which is more than a body that others call has with all its calls in place. The question for the depth stays, since a script sees at which depth its error comes.
- **A machine moves in when it enters its first body.** A run without machine code has what it had. But its bytecode has registers and frames in the same type (`Pile`), and that has to be as cheap as the `Vec` was. In its first form it had seven words and not four, and read its length again behind each frame that it wrote. A turn that makes a call had one load, one spill and one address step more, and programs of small functions took 1.02 to 1.04 of their cycles on the bytecode engine. Now it's a `Vec`'s three words and one more, which says how much the room is for, and the machine has its fields in the order in which a call asks for them.
- **The first 16 MiB can be written to at once,** which is a place for each of a thousand calls. Twice as much is opened when fewer than four places are left, or when nearly as many calls are nested as there are places in all. A system that doesn't promise more memory than it has (`vm.overcommit_memory=2`, Windows) counts what a process could write to, and so it counts 16 MiB for a machine that runs machine code and not 171. The deepest recursion there can be comes to 64.
- **A machine inside another begins with 128 KiB.** One that runs a function for a builtin is there for a few calls, and a recursion that goes by `map` has such a machine for each level. In the first form each of them opened 16 MiB. Two thousand levels counted for 32 GB then, though hardly any of it was ever in use. Windows refuses that, and cig-compile's own tests there ended for want of memory. Nothing showed it on Linux, macOS or FreeBSD, which count what a process has written to.
- **Whoever stands below hears of it.** A body is told how many calls may nest when the VM enters it, and again when the runtime goes back to it, if more of the room has been opened since. In the first form it was told once, and more was opened only when the registers themselves were nearly used up, which a recursion of a small function never comes to. So each time that one came to the 1,024th call the VM had to make it, and took in all the records up to there. A recursion 3,000 calls deep took four times as long as before this decision. It takes 0.7 of that time now, and nothing changed for one that isn't a thousand deep. None of the 47 programs that are measured calls so deep, so none could show it. A program that was made for something else did, by taking 2.5 times as long for no reason that anybody saw.
- **Where no more can be opened,** under a limit on addresses, it's still so: the VM makes one call for each thousand that the recursion goes deeper, each time that it comes there. Whether there's a place for a call is asked by the machine code, for the largest function that there may be. So the registers that are really there are mostly enough for the rest, and the script comes as deep as anywhere.
- **Pages of the system's own, on every system that runs machine code.** In the first form only Linux and Windows had them, and macOS and FreeBSD took a room from the heap, by `calloc`. The first one comes as the system made it. But a heap keeps what was let go of, and makes zeros of it by hand when it's asked again: 171 MiB written for each machine behind the first. Their own test runs showed it. macOS's ran into its limit of time, and the virtual machine that has FreeBSD ended for want of memory.
- **Where the system refuses the addresses,** the run goes on with its bytecode, and `--explain-tiers` says why.
- **Under a limit on addresses** (`ulimit -v`) a room takes 16 MiB, or a 64th of the limit if that's more. Whoever set the limit has never heard of rooms, and everything else that the program needs is counted against it too. Where such a room is full, a script gets the error that it gets for any value for which there's no memory (E514). Without a limit it can't get full before the ceiling is reached.

A small compiled program ran under a limit of 281.9 MiB before this and runs under one of 282.7 MiB now. (cig's own stack is 256 MiB of addresses, and always was.) A program that needs all of its limit but for the last 16 MiB can be refused memory now that it got before.

### 4. A row always says something that can be used

The row of a function that has no body to be entered has the address of code that refuses every call. A caller handles a refused call anyway: that's how it hears that no more calls may nest. And the row of a function that isn't loaded has the address of cells that are all zeros, which is what a literal's cell is before its first map. So nobody asks before it calls or reads.

### 5. Two ways into a body

The runtime goes in at a body's first byte, by the system's convention. Machine code goes in 64 bytes behind it (`layout::DOOR`), and that's the address which a function's row has. By which convention bodies call each other is the back end's own affair. The runtime knows nothing of it but the distance, and the code that refuses does so at both places. A back end that calls bodies as it calls anything else takes the distance away again.

## What it gives

In cycles, beside the version before it: Permute 0.88, List 0.87, Queens 0.93, Towers 0.84, all twelve programs of Are We Fast Yet 0.94 in the mean. The compiler's half has the whole table (cig-compile's 0056).

## What else was looked at

- **To hand all of it over by the system's convention, and nothing else.** That was built first, and it gave nothing: 1.01 of the cycles in the mean of four programs made of calls. What comes in an argument's register has to leave it, since the function needs that register for something else. cig-compile's 0056 says what the back end does instead.
- **A second way into each body,** for callers in the same body, which knows what kinds the arguments have. It saves the most in the first of the three functions, and nothing in the other two. The record can say the same: who calls itself may say so. Not yet.
- **No record at all, made on the way out.** Every helper that has to know its frame finds it by the record. So a record can only be left out where none is called on the way.
- **Calls that nobody counts.** The runtime wants to know how often a function was called when its guesses fail too often. It could begin to count at the first such look, and most functions never have one. It's 0.3 to 0.8 cycles a call.
- **A room for as many registers as the program's functions have,** and not 1,024 a call. It would be some 10 MiB in most programs. A function that a run compiles later may have more than those, and couldn't be called by machine code then.
