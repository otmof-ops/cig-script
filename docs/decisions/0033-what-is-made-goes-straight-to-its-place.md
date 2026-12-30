<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0033: What is made goes straight to its place

**Status:** accepted and built, 2026-12-28 (#388, S5: experiments E13 and E14, ideas I115 and I117).

## Context

A processor hands a value from a store to the load behind it without going through memory, if one store wrote all that the load reads. If two stores did, the load waits until both have left the pipeline, 12 cycles or so. Processors count such loads (`ld_blocks.store_forward` on Intel's).

We asked for that number over 54 benchmark programs. In most of them it's nothing. In programs that make objects and closures it was large, and the places were few:

- **An object's fields.** A key and its value were put together on the stack, the key in one store and the value's tag in another, and copied from there into the map 16 bytes at a time. That's one wait a field, a quarter of the 207 cycles that `{x: x, y: y, z: x + y}` takes to make and drop.
- **A closure.** Its 64 bytes were written to the stack word by word and copied into its block: seven waits.

Rust's library does the same everywhere, and it hardly ever matters. Here it's in the middle of what scripts do most.

The programs that turned up next to these had a larger copy. `json.stringify` made a second tree of the whole value first, in the types of the JSON library: each key and text copied, each key hashed. Then it wrote the text from that and threw the tree away.

## The decision

1. **A pair goes into a map in parts.** The row is asked for room first. Where there is some, nothing can fail between making the pair and writing it, and the compiler writes the parts where they belong. Where there's none, a function that isn't inlined makes room, as before.
2. **A closure's block is there before the closure.** What it holds is written into the block, one part after another. That takes one line of unsafe code, which says that the block was filled. It's in `value.rs`. The VM has none, as before.
3. **`json.stringify` and `json.save` write the text from the values,** in one walk. The JSON library still says how a number and a text look, so the text is the same to the byte. Where the walk is lies in a list and not on the thread's stack. A value that was nested 400,000 deep ended the process before, and now it's written.
4. **A text that's put together from parts is written once, where it stays** (added on 30 December 2026). `"item-${i}"` went into a buffer that the thread keeps, a number digit by digit with a look at the buffer's room for each, and the text was copied from there into its block. A block has its length in front, so somebody has to know it first. The parts do: a text says it, a whole number has as many digits as its highest bit tells, and `true`, `false` and `null` are what they are. So the block is asked for once and each part is written into its place, a number of up to eight digits as one word. A part of another kind, a float or a list, says how long it is by being written. A text with such a part goes by way of the buffer as before, and its floats straight into it (each was a string of its own first).
5. **What is known of the parts is known of the whole.** A text remembers that it's one byte a character, once somebody has read all of it, and `len`, `s[i]` and a slice are quick from then on. A text made from such parts knows it at birth. A script's own texts are read for it when the script is loaded.
6. **A text that only one holds grows where it lies.** `t = t + x` made a new text each time and copied the old one into it, so building a text in a loop took time by the square of its length: 0.86 seconds for 200,000 appends of two characters, 11.6 where a number and a comma are put behind it as often. While two hold a text nobody may change it. While one does, nobody can tell a longer one from a new one. A block ends at one of the allocator's sizes, 16 bytes apart up to 128 and four for each doubling after that. So most texts have room behind them that nothing else could use, and when that's full the text moves to the next size: some thirty times on the way to 400 KB. The VM does it where the sum goes into the register of its left operand, which is where `t = t + x`, `t += x` and `t = "${t}..."` put it. That instruction lets go of what lay there in any case. So whoever had it lent from there, as machine code may, has had to take a hold of it before, and that is a second holder. A float or a list says only when it's written how long it is, so that part is written into the buffer first, and the text grows by it. From now on, **whoever remembers a text by its address has to hold it.**
7. **A part of a text is shown early only where it could change.** In `"${a}:${b}"` each part whose kind isn't known was turned into a text of its own before the next was looked at, since the code of a later part may change a list that an earlier one is. Reading a variable can't, and neither can computing with one. It's done only where something behind the part calls or has a block of its own.
8. **A list grows where it lies, too.** `a = a + [x]` and `a += [x]` copied the whole list each time: 80,000 of them took 3.5 seconds, and take 4 milliseconds. It's the rule of point 6 in every part: the sum goes into the register of its left operand, nobody else holds the list, and whoever had it lent has a hold of it already. `push` was always there for this, and says it better. But a script that never changes a list it has handed out is written with `+`, and it shouldn't pay for that by the square.
9. **What is added to a place stays there.** In `m.out = m.out + x` two hold the text while the sum is made: the field, and the register that it was read into. So it was copied each time. It was the same for an item, for what a map has under a key and for a variable that functions share, and for lists as for texts. Now a sum is made in the register of its first operand, if nobody reads that again, and so is a text in quotes. And where all that holds the text is that register and the place into which the very next instruction puts the sum, the VM makes it longer there: it takes the text out of the place, and gives the place the longer one at once, an instruction early. Nobody can look in between. Machine code that has the VM run a sum has the registers of the next instruction in the frame, too, so that the VM finds the place. A list stays the list it is, and grows under both. All that is looked for in texts of 2 KB and more, since a shorter one is copied in less time. And `a + ":" + b + ":" + c` makes one text where it made four.

## What it gives

`cig run` on the build that ships beside the one before: the median ratio of twelve pairs of runs, moments apart, and its 95% interval. The programs are small, and each does one thing.

| | cycles | instructions |
|---|---:|---:|
| an object of one field, as a literal | 0.95 (0.94 to 0.96) | 0.99 (0.99 to 0.99) |
| of three | 0.86 (0.85 to 0.87) | 0.99 (0.99 to 0.99) |
| of eight | 0.78 (0.77 to 0.79) | 0.98 (0.98 to 0.98) |
| of twenty | 0.72 (0.71 to 0.72) | 0.96 (0.96 to 0.96) |
| a function with one captured variable | 0.88 (0.87 to 0.89) | 0.99 (0.99 to 0.99) |
| with three | 0.93 (0.92 to 0.94) | 1.00 (1.00 to 1.00) |
| an object with three functions that share a variable | 0.93 (0.92 to 0.95) | 0.99 (0.99 to 0.99) |
| trees of objects, made and dropped | 0.97 (0.96 to 0.98) | 0.99 (0.99 to 0.99) |
| 100,000 objects that stay | 0.89 (0.88 to 0.91) | 0.99 (0.99 to 0.99) |
| records written as JSON | 0.31 (0.30 to 0.32) | 0.34 (0.34 to 0.34) |
| records read from JSON | 0.91 (0.90 to 0.93) | 0.97 (0.97 to 0.97) |

Instructions hardly change where a wait went away; that's what a wait is. Over the 25 programs of `bench/compute` it's 0.97 (0.96 to 0.97) of the cycles: `json` 0.54, `json-deep` 0.91, `closures` 0.88, and the others stay where they were. So do the twelve ports of Are We Fast Yet, 1.00 (0.99 to 1.00): a wait more or less is little beside what the bytecode engine does for each of their objects. Machine code will show it, once it makes objects by itself.

**Texts** (the fourth to the seventh), on programs that do little else, both builds as they ship, medians of five runs in turn:

| | cycles | instructions |
|---|---:|---:|
| `t = t + "ab"`, 200,000 times (whole runs: 855 and 9 ms) | 0.01 | |
| 17 characters, each put behind the ones before it | 0.95 | 0.98 |
| a number between two texts of 1,000 characters | 0.43 | 0.45 |
| `"${a} ${b} ${c}"` in a function, one of them a float | 0.70 | 0.73 |
| `"${a}:${b}"` in a function | 0.85 | 0.78 |
| five parts, two of them sums | 0.78 | 0.66 |
| `"item-${i}"` | 0.98 | 0.83 |
| the same, and its `len` | 0.89 | 0.83 |
| a float in a text; `str` of one | 0.88; 0.87 | 0.90; 0.84 |
| `str` of a whole number | 0.90 | 0.84 |
| a hundred texts joined | 0.91 | 0.72 |
| a key put together, stored and looked up | 1.06 | 1.03 |
| 16 such programs without the first, geometric mean | 0.87 | 0.82 |

The key's 1.06 lies in functions that don't touch the text, so it's how the code came to lie; single programs move that much from one build to the next. Beside these, `bench/compute` takes 0.98 (`strbuild` 0.69) and ten of the ports 0.99.

## What was considered

- **Filling a small list by a plain loop** into room that is there. The library's `extend` moves its iterator, and in a quick build that is three waits a list. In the build that ships there are none, and the loop came out level: 1.02 of the cycles for three items, 0.97 for eight. It stays as it was.
- **A tag of eight bytes instead of one.** A load of the tag as a whole word would no longer wait. One of 16 bytes still would, and that's what the copies are. It would change every store of a tag in machine code, for part of the gain.
- **`join` the same way.** To go through the list twice with something between the parts costs more than the copy that it saves: 1.2 to 1.5 times the cycles for lists of 3 and of 100. It keeps the buffer.
- **Putting a short text together in two registers** and writing it at once, so that whoever hashes it next needn't wait for several small stores. The shifts cost more than the waiting: 0.91 over the programs below, where the plain way has 0.87.
- **Ropes**, as JavaScript's engines have them: a text that knows its two halves, and is written out when somebody reads it. Appending is free then, in every place. Every reader pays a question, machine code among them, and it's one word more or another kind of value.
- **Growing by the half**, as a `Vec` does. It moves a text less often, and a text that has stopped growing keeps a third of its block empty. Four sizes for a doubling cost some six copies of the whole in all, and no memory.
- **Finding all such places in the library's code.** There's no end to that. The counter names the ones that cost something, and the rest can stay.

## How it is held

- The counter isn't there on GitHub's machines, so no test asks for it. What each place makes is tested as before: maps against a model over random histories, closures on every path of the VM.
- `json.rs`: `a_value_is_written_as_the_tree_of_it_would_be` holds the text to what the old way wrote, for 4,000 random values, in one line and indented. Among them are maps past a row's 32 keys, and ones that lost keys. `what_has_no_json_is_the_same_error_both_ways` does it for what can't be written: a number that isn't finite, a list that contains itself. `a_value_that_contains_itself_is_found_at_any_depth` looks for one 0 to 20,000 levels in, `a_value_of_any_depth_is_written` writes 400,000.
- `cig-native`'s `text.rs`, which Miri reads with both of its models of borrowing: a text is made of a block only when each of its bytes was written. The parts are gone through twice, and if they are others the second time (`a_text_is_never_shorter_or_longer_than_its_room`), that's a panic and no text. Numbers at the first and the last of every count of digits, in both signs, are what `format!` writes, wherever the block ends. A text that grows 3,000 times moves no more often than there are sizes on its way, and one with a second holder stays as it is.
- `tests/scripts/12-texts-that-grow.cig`: every way that two names can hold one text while one of them grows. All engines print the same.
- `value.rs`: `a_room_is_one_block_whatever_lies_in_it` for the unsafe line: a block that's never filled, a failure between the two, a second holder, a type of no size and one that must lie at 128 bytes.
