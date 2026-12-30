<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0041: A body is called with values, not with registers

**Status:** accepted and built, 2026-12-30 (#388: experiment E20, its second step, the runtime's half).

- Related: [0029](0029-a-frame-is-one-word-until-somebody-looks.md) (a call that machine code makes), [0037](0037-nothing-is-left-above-machine-code.md) (nothing is left above machine code); cig-compile's decision 0038 (what a call is given is lent)

## Context

Machine code handed a function its arguments as the VM does: in the registers of the function's frame, each with a tag and a holder of its own. Whoever was called loaded them there again. The result went the same way back.

## The decision

### 1. The convention (interface 16)

A body takes the context, one word that says how it is entered, the address of its first register, and the payloads of the function's first four arguments. It gives back two words (`Gave`). The word `how` has in its lower half a resume point, or a mark that the body is called (`CALLED`) with the tags of the four, a byte each. Its upper half has the marks of the call's record.

- **Entered at a resume point** a body finds its registers in the frame, as before. The four words mean nothing then. They are passed all the same: a function that is given seven words may use the place of the seventh on the machine's stack as its own.
- **Called,** its first four arguments are lent for as long as the call takes and lie in none of its registers. Any others lie there, each with a holder.
- **It gives back** a stop, or `RETURNED` with the result's tag and the payload in the second word, or `REFUSED` with nothing done.

### 2. The VM calls bodies too

Where the VM made the call of a function whose body others may call, it calls that body in the same way, on the record that is there already (`Record::Ours`). It takes the arguments out of their registers for that long, and puts the result where the function's `ret` would have found it. The body writes over parts of the record as over any other, so the host keeps what the VM had there and puts it back when it is asked for something or when the call is over.

A function that captured something finds its block in the first of the context's slots then. Where machine code calls it through a value, the register below its own has that. For a call of the VM's nothing says so: a run's first frame has no register below, and behind a tail call another function's value lies there.

Where the body refuses, the VM enters it at its first instruction as it did before. The body leaves there on a guess, so one that always refuses is given up like any other.

### 3. What the runtime sees

A caller's registers have what the caller was sure to need if somebody looks, and not the arguments. A helper that is asked for something by the called function finds that function's registers as its body left them. Where it stops, it has written there what it reads again, counted, and the runtime lets go of what was lent once the frame is the VM's.

## How it's held

- The bodies that the runtime's own tests write in Rust are called with values too. Each looks whether its registers have nothing when it begins.
- A body in these tests looks at all of its registers around every instruction that a host runs for it (0037).
- The runtime's tests run with debug assertions as well: each time machine code is about to go on, nothing may be left above it (0037).
- A body that refuses its arguments gives them back, which no script brings about: the generator expects a kind only where every call that there is gives it. cig-compile's tests have a compiler that expects the wrong ones.

## What it costs

A call that the VM makes of a body takes 27 instructions more, of about 200 with the loop around it: the arguments are taken out of their registers, and the result is put where the function's `ret` would have found it. (That was measured before the next was changed.) Letting go of the arguments behind the call takes one look at each, and only as many looks as the function takes arguments. The array's own drop called a function for each of the four, whatever it was.

## What would undo it

Fewer registers of the machine's for arguments than four and the three that every body is given. The convention is the machine's own on both processors that machine code is made for.
