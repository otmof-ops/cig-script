<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0010: A value is two words, and goes in two machine registers

- Status: accepted
- Date: 2026-12-23
- Study: [research/values.md](../research/values.md) (#339, R5)
- Issues: otmof-ops/cig-script#339, otmof-ops/cig-compile#35

## Context

A `Value` was 24 bytes. One kind in eleven needed them: a string was an `Rc<str>`, a pointer and a length, and every register, element of a list and entry of a map carried the third word whatever it held.

The study said to give the string one word, expected the gain in the instructions that copy values (5.8 to 17.4% of five programs), and left one question open: how rustc passes the smaller value. The answer to that question turned out to be worth more than the size.

## The decision

### 1. A string is one word

`cig_native::text::Text` is a pointer to one block that holds a count, the length and the bytes. It is read as a `&str` wherever one is asked for. A map's key is one too, so an entry of a map is 24 bytes where it was 40.

- **The block is as long as `Rc<str>`'s:** the length stands where the count of weak pointers stood.
- **The count is a whole word at the start of the block, and ends the process where it would wrap,** as `Rc`'s does. The study proposed 32 bits that stick at their top, with a slot for a kept hash beside them. Built that way, every copy of a string had a test and a way out of its own. As it is, a copy of a string is the instructions a copy of a list is. Nothing makes or reads a kept hash yet; the day something does, the block grows by a word.
- **The `unsafe` is in one module,** `crates/cig-native/src/text.rs`, whose head says what it rests on. Its tests run under Miri with both of its models of borrowing.
- **The safe form was built and counted:** `Rc<Box<str>>` behind the same interface, two blocks a string and two loads to read one. The programs that work on strings (`csv`, `json`, `maps`, `regex-ish`, `strbuild`, `strings`, `words`) run 0.94 of its instructions and 0.95 of its cycles with the thin string, by the geometric mean. That is what the `unsafe` buys.

### 2. A float is its bits, and a bool is a word

`Value::Float` holds a `Real` and `Value::Bool` a `Truth`, each a `u64` with `new` and `get`. In memory a float is what it was, and a bool's byte is where it was.

rustc passes a type of a tag and one word in two machine registers, and gives it back in two, when the word is of one sort whatever the tag: a whole number or a pointer. An `f64` in one kind and a `bool` a byte long in another were enough to undo that. Every value a function took or gave back went through memory. It was written there as a byte and a word and read back as one, sixteen bytes at once, and a processor cannot forward two narrow stores to one wide load. It waits for them to reach the cache, some twelve cycles. The tree-walker did so once for nearly every value it handled: 15.8 million times in a run of `mandel`, 29.8 million in one of `trees`.

No instruction count shows this. The first 16-byte build ran 5% fewer instructions than the 24-byte one and took as long.

- **It costs `.get()`** at the 87 places outside the tests that read a float or a bool out of a value. `match` on a value is as exhaustive as it was, and no `unsafe` was needed.
- **Two explicit words in place of the enum,** the study's second candidate, would have given the same registers for `unsafe` behind every kind. It is not needed.
- **On 32-bit targets nothing changes:** a pointer there is no 64-bit word. The value has the size it had.

### 3. A list and a map are made in their own block

`Rc::new` takes what it holds as a value, so a new list's block was put together on the stack and copied to the heap, sixteen bytes at a time from where it had just been written eight at a time. `Value::list_with` and `Value::record_with` make an empty one in its block and fill it there. Up to three of those waits a list are gone.

### 4. What a value costs against the ceiling stays

`E514` refuses a list or a frame of registers that asks for more memory than the ceiling allows, and counted `size_of::<Value>()` a value. COMPATIBILITY.md says no release lowers a limit, and a script may not see which value a cig has. So the count has a unit of its own now, `value::COUNTED`: 24 bytes a value on 64-bit targets and 16 on 32-bit ones, what it was on each.

### 5. Interface 4

Native code finds register `r` at `r` times the size of a value. `cig_native::INTERFACE` went from 3 to 4 with the size, so no program built at stage `c` and no code kept by `cig cherry warm` before is entered: a script warmed before is warmed again, by its own runs. Machine code that writes a bool may still write its first byte alone.

### 6. The fast loop holds its own state in registers

The 16-byte value made the arms cheaper and the loop dearer. A call leaves six machine registers alone, and one of them had held the address of the frame's registers, which every instruction needs: 17 instructions of the loop's function wrote that register. With values in registers 115 did, and the address lay on the stack and was read from there at every operand. What brought it back, each step counted:

- **Nothing is in the loop's function but the loop.** The copy of every instruction on checked registers and the one for two-word instructions are functions of their own.
- **There is no loop around the loop.** One that ran a two-word instruction and went back held the whole machine in a register, through every instruction, for the one in thousands that needed it.
- **One match over every byte,** read once with its word. An opcode with no arm is named with the rest, and the match has no arm for "any other": the compiler then knows its table is whole and asks nothing before the jump.
- **An old value is dropped after the new one is in its place,** so that nothing is held over the call.
- **The loop's answer is two words,** a jump cannot fail (a pc before the first instruction is one past the last, and the loop stops at any pc with no word), and the window is taken as the pointer it is (`first_chunk_mut`): through `try_from` the compiler held the same address twice.
- **The second tier is marked cold.** That says that an arm of the first seldom gives up, and lays each arm out in one piece. A processor follows one taken jump a cycle, and the arms had become chains of them.

## What it comes to

Medians of 15 runs of each build in turn on the VM and 9 on the tree-walker, on one performance core of an Intel Core Ultra 7 255H (static musl builds, as a release is), against the commit before, by the geometric mean over the 21 programs of `bench/compute` that do more than start. The VM runs with native code off.

| | instructions | cycles | time from start to exit |
|---|---:|---:|---:|
| the bytecode VM | 0.949 | 0.812 | 0.834 |
| the tree-walker | 0.948 | 0.733 | 0.770 |

| program | VM, instructions | VM, cycles | tree-walker, cycles | the tree-walker's loads that waited, a run |
|---|---:|---:|---:|---:|
| `richards` | 0.897 | 0.56 | 0.77 | 0.7M to 0.0M |
| `lists` | 0.931 | 0.64 | 0.73 | 0.9M to 0.2M |
| `strbuild` | 0.817 | 0.65 | 0.64 | 0.1M to 0.0M |
| `nbody` | 0.842 | 0.67 | 0.76 | 19.4M to 0.2M |
| `fannkuch` | 0.914 | 0.76 | 0.75 | 16.0M to 0.1M |
| `spectral` | 0.970 | 0.78 | 0.68 | 12.9M to 2.0M |
| `mandel` | 0.916 | 0.79 | 0.71 | 15.8M to 0.0M |
| `dispatch` | 0.992 | 0.80 | 0.87 | 1.7M to 0.0M |
| `sieve` | 0.941 | 0.84 | 0.56 | 9.3M to 0.3M |
| `loop` | 0.995 | 0.85 | 0.68 | 2.4M to 0.0M |
| `regex-ish` | 0.967 | 0.85 | 0.75 | 1.3M to 0.3M |
| `trees` | 0.985 | 0.85 | 0.61 | 29.8M to 13.4M |
| `json` | 0.987 | 0.86 | 0.83 | 3.2M to 1.9M |
| `maps` | 0.970 | 0.88 | 0.73 | 1.9M to 0.4M |
| `closures` | 0.989 | 0.90 | 0.72 | 3.3M to 1.6M |
| `deltablue` | 0.948 | 0.90 | 0.90 | 0.2M to 0.0M |
| `strings` | 0.967 | 0.91 | 0.73 | 1.0M to 0.2M |
| `words` | 0.974 | 0.92 | 0.80 | 1.2M to 0.1M |
| `csv` | 0.986 | 0.93 | 0.82 | 1.2M to 0.7M |
| `fib` | 0.979 | 0.93 | 0.58 | 5.0M to 2.3M |
| `json-deep` | 0.999 | 0.94 | 0.89 | 0.1M to 0.1M |

- **Memory:** at its largest `sieve` holds 32 MiB where it held 41, `strings` 18 and 21, `regex-ish` 27 and 30. `maps` and `words` are within 2% of what they were.
- **A script that computes nothing** starts in the time it did (0.99). It runs 0.2% more instructions, 2,700 of 1.26 million: the allocator sets up a page for one more size of block.

## What was tried and left

- **The pc after an instruction made where an arm ends,** to free its register: 2 to 3% dearer in time, for a second jump at the end of each arm.
- **Copies made by hand at each place** (`match` on the kind, store the payload): faster than the 16-byte value alone, and none of it needed once a value is two registers. Written as one function that took a value apart and put it together, the compiler saw that it did nothing and undid it.
- **A `clone` with one test for "has a count".** The compiler makes one jump on the kind and one increment of it. A string's differs from the others' in how it ends the process, which keeps the two apart.

## What is not settled

- **A value of 8 bytes.** cig-compile#35 (its stage S5) asks for a NaN-boxed value of one word, built and timed beside this one, and the better of the two kept. This record settles 16 bytes against 24. Study 11 of cig-compile rejects the smaller one on paper: an int is a whole `i64` here, so one past 48 bits would be a block of its own, and every kind would be read through `unsafe`. The prototype has the last word.

## Consequences

- **cig and the compiler move together,** as for every interface: cig-compile's next pin of cig brings its generator to 16-byte registers with no change of its own but fingerprints.
- **Count cycles beside instructions.** `ld_blocks.store_forward` and the taken jumps are what the two disagreed by here.
- **A new kind of value holds one word that is a whole number or a pointer,** or the pair is undone for all of them. An assertion cannot hold that. `src/value.rs` says it where the kinds are.
