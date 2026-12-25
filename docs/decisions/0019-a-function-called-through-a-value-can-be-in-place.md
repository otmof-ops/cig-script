# 0019: A function that is called through a value can be in place

**Status:** accepted and built, 2026-12-25 (#339, step 4b; #279, S5). It adds to [0018](0018-a-call-in-place-has-a-frame-when-somebody-looks.md). The compiler's half is cig-compile's.

**Research:** [calls.md](../research/calls.md) (what finding the callee costs) and [closures.md](../research/closures.md) (most captured variables are copied into the closure and never written: their address stands for as long as the closure does).

## Context

Native code can have a function in the place of its call when the bytecode names it (`callf`, [0018](0018-a-call-in-place-has-a-frame-when-somebody-looks.md)). Many calls name none. `f(x)`, where `f` is an argument, an element of a table, a field of a record or a variable that holds a closure, is a `call`: of whatever function the register has at that moment. Every function that takes a function is made of them, and so is everything written with closures.

Most such places have one function in a run (`closures`, `nbody`, a server that answers 60,000 requests), and the rest have few: three in `dispatch`, one for each kind of thing in a table.

Such a call can be compiled for the functions it is known to go to, if native code can ask which one it has. Two things more are new about it. The function may be a closure, so it reads variables that neither its registers nor its caller's have. And a frame that is made for it has to hold the closure, as the frame of a call does.

## The decision

### 1. The profile remembers four functions a place

A recording kept one function for each `call`, and else that there were more. It keeps up to four now, in the order of their numbers, and else that there were more (the profile's format 3). One that called more than four says so little about the next call that nothing is compiled for it.

### 2. A row names its function

A row of a body's calls in place has the function beside the pc (format 4 of the `native` section). One place can have several rows, one for each function it is compiled for. The VM holds each against the bytecode before the body is used: at that pc there is a `callf` of that function, or a `call` that gives one value back and hands over as many arguments as the function takes.

### 3. Native code asks which function a register holds

`which(reg)` answers with one more than the function's number in the module, and with 0 for any other value: a builtin, a function of another program, what is no function at all. It runs no instruction and changes nothing. So its answer stands until somebody writes the register, and a loop that calls what it was given asks once.

### 4. A captured variable is asked of the closure in the register

`captured_in(reg, up)` is `captured` ([0013](0013-native-code-looks-at-a-value-where-it-lies.md)) for the closure in a register: the address of the variable, which stands for as long as the register holds that closure.

The runtime's quick way has no frame for a call in place, and a frame is what says which closure runs. An instruction that names a captured variable is therefore not run that way in there. The check costs only such an instruction: it compares where the frame on top starts with the registers it was asked for.

### 5. A frame that is made holds the closure

It takes it from the register below the function's own, where the bytecode puts what it calls. Native code sees to it that the closure is there when a frame may be made.

## What was considered

- **Native code reads the function's number out of the value itself.** It would save some 35 machine instructions where a loop takes another function from a table in each turn. It needs a fixed layout for a function's object, which is Rust's to choose today. Around such a call the value itself is copied, counted and freed again, which costs three times as much and is to be saved first.
- **Comparing the value's address with the last one's.** An address may be another closure's by then: the first was freed, and the next one made lies where it lay.
- **A guess instead of a question:** compiled for one function, and left when it is another. A function that is given a function is called with another one the next time. It would be left again and again for what a comparison settles.

## How it is held

- The bodies in plain Rust that the VM's tests run ([0018](0018-a-call-in-place-has-a-frame-when-somebody-looks.md)) have every `call` in place for up to three functions, and ask `which` in front of each, in every comparison those tests make.
- A row whose function isn't one the bytecode could call there is refused, and so are bytes that are kept free.
- A profile with five functions at a place, one of them twice, or out of order is refused.

## What would undo it

A `call` whose callee needs more than its registers and its closure: a default for an argument that isn't given, say. Then such a function isn't one that can be in place, as one with a `try` isn't today.
