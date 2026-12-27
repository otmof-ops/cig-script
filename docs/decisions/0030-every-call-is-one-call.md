<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0030: A map's function is called like any other, and the VM calls machine code the way machine code does

**Status:** accepted and built, 2026-12-27 (#388, S5: ideas I54 and I64).

## Context

Two kinds of call took a way of their own, and both ways were long.

**`o.f(x)`, where `o` is a map with a function in `f`.** That's how a script writes an object. The VM looked for a method of its own first, then handed the call to the interpreter, which began a new run of the VM for it: a machine with its own registers, a frame, the driver, and all of it taken down at the return. Havlak makes 3.3 million such calls. Each one also took a piece of the process's stack, so a recursion through methods needed a deep one.

**A call from bytecode to a function with machine code.** Since [0029](0029-a-frame-is-one-word-until-somebody-looks.md) one function's machine code calls another's with one word written. The VM still made the whole frame, left its fast loop, found the body, built a context, entered it, and did as much on the way back: 1,641 machine instructions in a release build.

## The decision

### 1. A map's function is a call

When the receiver is a map and holds a function of this program under the method's name, the VM makes the call where it stands, with a frame on the same machine. "A map holding a function under that key is called as a plain function" was the rule already. Now that is also what happens.

**It lies above all of the caller's registers:** the function's value first, then a copy of each argument. A `call`'s own registers have nothing above them that the caller still reads, so its function's registers lie over them. A method's may have: the runtime's methods need no registers, and the lowering puts their operands anywhere. The frame says which register of the caller the result goes to.

The call site remembers the map's shape and the field's place, as a field read does, so finding the function is one compare.

Everything else stays with the interpreter: a builtin in a field, a wrong count of arguments, a function that isn't loaded yet, one of another program. So do the errors, word for word.

### 2. The VM calls a body the way a body does

Where the called function's row is open, the VM's loop enters the machine code with the arguments where they lie. There is no frame. The host stands at the caller's record, and the called function leaves its one word as it does for any caller. Then one of three things happens:

- it returns, and the loop goes on behind the call;
- it stops part of the way, the host makes the frames, and the driver goes on in the one on top;
- it has no room, and the VM makes the call as it always did, with its error where one is due.

### 3. Small things on that way

- The table of helpers a body gets is one constant for each kind of host. It was put together at every entry.
- Whether a helper panicked is one flag. It was a lookup of a cell that may hold the panic.

## What it gives

User cycles in millions of the twelve programs of [Are We Fast Yet](https://github.com/smarr/are-we-fast-yet), written in CigScript, on one performance core of an Intel Core Ultra 7. Both builds are static release builds without a profile. "Compiled" is the same programs built by cig-compile, with the same machine code before and after: only the runtime changed.

| Program | Bytecode, before | after | | Compiled, before | after | |
|---|---|---|---|---|---|---|
| Havlak | 8,745 | 7,797 | 0.89 | 9,102 | 8,505 | 0.93 |
| CD | 248 | 223 | 0.90 | 193 | 159 | 0.82 |
| The other ten, geometric mean | | | 1.00 | | | 1.00 |

Havlak and CD are the two that call functions through maps in their hot loops, and that have compiled functions the bytecode calls often. The other ten range from 0.98 to 1.03, which is what two layouts of one build differ by.

## What was considered

- **Keeping the nested run and making it cheaper.** Its registers could stay where they are between runs. But a nested run is another machine: its calls can't be seen by a sample of the outer one, and each takes some of the process's stack.
- **Turning `o.f(x)` into a field read and a call in the bytecode.** The lowering doesn't know whether `f` is a field or one of the runtime's methods. The site finds out at the first call.
- **A context kept ready for the whole loop,** so that a call into machine code sets up less. Most of what's left of the way is that. It's the next step, if a program shows it.

## How it is held

- Scripts with every shape of such a call run on the tree-walker and on the VM, bare and beside bodies in 27 styles, with and without a budget that ends them part of the way.
- Counters say how a call was made, because what a script prints doesn't.
- Recursion through methods runs to E506 on a stack of 4 MB.
- What a script prints goes to a writer that looks at how many hold a value just then. So a function that was called through a map, and what it captured, is seen to be gone when the call is over.
- 33 mistakes were planted one at a time. The tests see each of them. Seventeen went unseen at first, and the tests for those found two real ones: a method's frame on registers its caller still read, and a host that looked for the called function where its result was already.

## What would undo it

A method call that has to hand its receiver over as well. It would need a register for it in front of the arguments.
