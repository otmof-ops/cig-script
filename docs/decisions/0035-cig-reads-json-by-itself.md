<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0035: cig reads JSON by itself

**Status:** accepted and built, 2026-12-28 (#388, idea I182).

## Context

JSON is what scripts read most. `json.parse` went through `serde_json`: a parser that knows nothing of cig's values, calls a function of ours for each one it finds, and calls itself for each level. Every value passed through three types on its way. Every key was scanned, checked and compared with the one before it, and the blanks between them were looked at one by one.

It also stopped at 128 levels. A value that a script had made and written itself could be too deep to be read again.

## The decision

One pass over the text makes cig's values where they stay: `src/stdlib/json/reader.rs`, and three files beside it. `json.stringify` stayed as it was at first (section 8).

### 1. No function calls itself for a level

What is open is a list. A text may nest as deep as memory goes, and `json.parse`, `json.load` and `proc.json` read it. The list has a place for each level, which is used again and again. A list of scalars needs none.

### 2. The next object most likely looks like the last

Objects in JSON come in rows: the same keys, in the same order, written the same way. So the reader keeps for each key what stood in the text between the value before it and its own: `,"name":`, or in an indented file a comma, a new line, six blanks, `"name"`, a colon and a blank. The next object is held against that. If it is the same, a compare of sixteen bytes, or two of them, has read the comma, the key, the colon and all blanks.

That can't read anything wrong. The reader was at the same point before, between two values of an object, and the same bytes mean the same there. Where they differ, the key is read and looked for by its hash.

Objects that went through the same keys share them, wherever they are in the text: one string for each key, and one list or one shape for all of them. Which map gets a shape, and when, is as decision 0031 has it, to the number of the shape.

### 3. Sixteen bytes at once

The end of a string is looked for sixteen bytes at a time, and in long ones sixty-four: with SSE2 on x86-64 and NEON on aarch64, which no processor of the two is without, and in words of eight bytes elsewhere. A number of up to seven digits is read in a few steps with no loop.

### 4. Numbers by whole numbers

The digits of a number are read once, as one whole number, and what else there is to it is a power of ten. Zeros in front are no digits.

- Up to 2^53, and with a power up to 22, both are floats as they are. One multiplication or one division gives the nearest one.
- Up to nineteen digits, and with a power up to 27 (further up as far as a word has room for the tens that are left), it takes whole numbers of 128 bits. Ten is two times five, and five to the 27th still fits a word. The product with that is exact. Over it there is one division of 128 bits by 64, and one bit that says whether anything is left.
- A number with more digits lies between what its first nineteen make and the next number. Mostly one float is the nearest to both, and then that's it.

What is left goes to Rust's library. All of it gives the nearest float, and of two the even one.

### 5. What a text leaves behind is there for the next

A script that reads a log parses each line by itself. The reader of a thread is kept: the second line is an object after another, no matter that it is a text of its own. Up to 512 keys stay, with four kilobytes of their names.

What it knows of the keys lies in blocks of at most 8 KB. A larger one would be the first of its size in many a program, and the heap begins 2 MB for that.

### 6. The words for a mistake stay `serde_json`'s

This reader says how far it came and what is around that place, and no more. All before it is right. So `serde_json` gets the shortest text that ends as that does, `[0,` for a place behind a comma in a list, and what follows the place. It finds the mistake there and says it in its own words, and the line and the column are moved by what lies before. So a text that is no JSON is read once, however deep it is, and nobody copies it.

If `serde_json` takes the text after all, the defect is ours: a test build stops, and a release returns its value.

### 7. An indented text ends its indentation at level 64

A text of any depth can be read, so it can be written again, and `json.save` indents by two blanks a level. That is a text by the square of the depth: 20 KB of brackets were 200 MB when they were saved again, and 100 KB were 5 GB. What lies deeper than level 64 is indented like level 64. The value is the same, and the text is as long as the value is large.

### 8. What is written goes the same ways

(Since 30 December 2026.) `json.stringify` walked by a list of what is open, too, held each list and each map while it was in there, and put every key in quotes anew.

- **The walk goes into the first 32 levels by calls,** and holds nothing: whoever has the outermost value has them all. What lies deeper goes by a list, as before. So a value may still be nested as deep as memory goes, and one that contains itself is found on both sides of that border.
- **A record's keys are ready made.** All maps of a shape have one list of keys, and so do the objects that came one behind the other as data. When such a list is met the second time, each of its keys is kept as it's written: `,"name":`, in 24 bytes that are copied at once. Up to sixteen kinds of records have that, in one call of `json.stringify`. A longer key, a table and an indented text go key by key.
- **A text is looked at by words of eight bytes** for what JSON writes another way.
- **The text is put together in the buffer that the thread keeps** for the texts that scripts build, and is read as it's copied out: a text of ASCII needs no other check that it is one.

A document of 300 people (45 KB) takes 43 microseconds to write where it took 66. Both builds as they ship, the interpreter alone, the middle of the layouts of the code: records 0.65 of the cycles, short words 0.78, long texts 0.95.

Three more things were tried in one go and taken out again, since together they cost 4 to 13% more instructions in a quick build: the digits of a number and the short pieces between two special characters moved as sixteen bytes at once, and a record's values read from their row without the walk over its entries.

### 9. The loop over an object's plain values is a function by itself

(Since 31 December 2026.) Most of a text is read in one small loop, over the scalars of an object. It stood in the middle of the function that reads everything, and shared its registers with all that this one has to remember. So the place in the text went to memory and back at every value, and each value waited there for the end of the one before.

Now the loop is a function (`scalars` in `reader.rs`). The functions for the rarer numbers get the place by its value and give back where they ended. Lent to them, it would have to lie in memory all the time.

In builds as they ship, a document of 300 people is read in 0.94 of the cycles, with 1.02 of the instructions. What falls is the time in which the processor has instructions and none that can begin: by a fifth. A program that reads, changes and writes that document takes 0.94 to 0.97, on two cores. Small objects take between 0.93 and 1.00, for the call that each of them needs now. A quick build shows nothing of all this, since it packs the large function another way.

### 10. Short values are written by loops of their own

(Since 31 December 2026.) To write a document of 300 people took 510 cycles a person: 210 for the two objects that a person is, 119 for the one float, 65 for a list of words, 60 for a text with three escapes, and 60 for all other values together. So most of the time went for something else than writing.

- **There are bytes behind the text that are nobody's yet** (`out.rs`). A short piece is written as so many bytes at once, however many it has, and only the place where the text ends says how many they were. Behind a `Vec` each piece asked for room, was copied by as many bytes as it had, and said the new length. A long text has no more than 64 KB behind it that nobody asked for.
- **Short values one after another go by a loop of their own,** one for the fields of a record and one for the items of a list (`plain_fields`, `plain_items`). It has the place in the text in a register. A field takes one look for room: 24 bytes for its key, as they are kept, and 40 for its value. Short is a text of up to 32 bytes, which are asked for special ones in two halves that overlap, any whole number, and most floats. The first value that isn't short ends the loop. Whoever has the map writes that one and goes on behind it. Where a list or another map comes next, the loop isn't asked at all.
- **A map is looked at once.** Its keys and its values come from one look at its shape. And that the walk isn't inside of it already needs no search: the walk reads all that it is inside of, and a map says whether anybody reads it just now. Only then the walk looks through them.
- **A float with up to three digits behind the point goes a short way** (`short_float`), if it has no more than twelve in front of it, and so it does for any text that a script makes of one. It's a whole number of thousandths, if that divided by a thousand gives the float again. Two numbers of so few digits never read back as the same float, so this is the shortest one, which is what everybody writes. Below ten thousand its digits and the point are one word, and that takes 24 cycles. Above it takes 41 to 54. The library's way takes 55 to 69, and a float with more digits pays 5 to 7 for having been asked.
- **Sixteen bytes with an escape among them go byte by byte,** each as a table has it. The place of the next one is added up, and no jump hangs on where in a text the escapes lie.

What the bytes behind the text hold is never part of it. They go when the writer does, whether it wrote the whole value or came to one that has no JSON.

As they ship, by turns, medians of 12 runs on a performance core of an Intel Core Ultra 7:

| what is written | cycles before | now | ratio | instructions |
|---|---:|---:|---:|---:|
| a document of 300 people | 145,757 | 112,588 | 0.77 | 0.80 |
| the same, read and changed before | 434,601 | 395,699 | 0.91 | 0.94 |
| a record of a number and a bool | 69 | 65 | 0.95 | 0.90 |
| of two numbers | 79 | 72 | 0.92 | 0.88 |
| of a number and a text of ten characters | 78 | 69 | 0.88 | 0.80 |
| a text of twenty | 88 | 71 | 0.81 | 0.67 |
| a text of twenty with three escapes | 116 | 114 | 0.99 | 0.93 |
| a float | 141 | 94 | 0.67 | 0.76 |
| another record of two | 128 | 115 | 0.90 | 0.92 |
| a list of one number | 100 | 103 | 1.03 | 1.02 |
| `"${x} EUR"` with a float like 12.99 | 245 | 192 | 0.78 | 0.88 |
| `"${x}"` with one like 250000.0 | 219 | 161 | 0.74 | 0.88 |
| `str(x)` of one like 31250.625 | 161 | 132 | 0.82 | 0.86 |
| `"${x}"` with one of sixteen digits or more | 260 | 254 | 0.98 | 1.01 |

Only a list with next to nothing in it takes longer, for the call of its loop. Where a whole document is written, half of the guesses that failed are gone, and nearly all loads that had to wait for a store.

**A form before this one was a quarter faster in a quick build and 5% slower in what ships.** It put the last bytes of a text into memory in parts, and read them back as one word. Such a load waits until the parts are written, 1,400 times a pass. It ran as many instructions as before. What told was the processor's own count of those waits.

## What it gives

The interpreter in builds as they ship, beside the one before, on a slow core of a hybrid x86-64 processor. Each number is a ratio of medians over five runs of each side by turns. It is of the parses alone: reading the texts and dropping the values.

| texts | cycles | instructions |
|---|---:|---:|
| objects of three fields, one of them a list | 0.56 | 0.53 |
| coordinates, floats of 8 to 17 digits | 0.64 | 0.57 |
| strings of some 370 bytes | 0.57 | 0.52 |
| lists and maps in one another | 0.42 | 0.50 |
| an indented file | 0.58 | 0.47 |
| objects of a thousand kinds | 0.54 | 0.52 |
| **the six together** | 0.55 | 0.52 |
| numbers with a power, of twenty digits, and small ones | 0.71 | 0.62 |
| a log, each line a text by itself | 0.51 | 0.53 |
| texts of 42 bytes | 0.82 | 1.01 |
| texts that are no JSON | 0.74 | 0.69 |
| a wide text that is unfinished at its end | 0.79 | 0.74 |

Programs that write and walk JSON as well as read it gain less: a file that is read and written back takes 0.83 of the cycles, `bench/compute/json-deep.cig` 0.88, and all of `bench/compute/json.cig` 0.84. With the first two as a seventh kind the mean is 0.58.

A parse holds as much memory at its peak as before or less, 2 to 4 MB less for a text that nests. With hundreds of kinds of objects in one text it is up to 0.3 MB more. The heap grows by steps of 2 MB, and where one falls can differ: one list of 20,000 numbers peaks 2 MB higher under some names of its file and the same under others, with the same memory touched.

## What was considered

- **Leaving `serde_json` alone.** A plain reader of our own, byte by byte with the same steps, took 0.96 of the visitor's cycles, and three times as many for long strings. The time is in what is done for each key and in blocks that move, not in the library.
- **Objects without a level of their own,** as lists of scalars are. Built and measured: the same instructions and cycles, and 150 lines more. Taken out.
- **One list for all that is known of the keys,** which doubles when it is full. It takes 3% fewer instructions, and up to 4 MB more at the peak where a text has hundreds of kinds of objects.
- **A shape's own keys as the guess** instead of the text before them. It would have to look at the comma, the quotes, the colon and the blanks each time, and at which keys need escapes.
- **Reading by an index of all quotes and brackets first,** as simdjson does. It is made for texts of which little is wanted. We make every value, and for rows the heap has a quarter of the time by now, and dropping the values an eighth.
- **Short words that came before as one text** (2026-12-31). Data says the same words over and over, and each is a text of its own. Built and measured: a table of 128 places for texts of up to sixteen bytes, asked as long as enough of them come again. A program that reads, changes and writes 300 people took 473,000 cycles a pass with it and 461,000 without. A text of its own costs some 40 cycles, and looking for one among the last ones, holding it and letting it go costs as much. Taken out.
- **The pieces of a string with escapes copied sixteen bytes at a time** (2026-12-31), and what isn't the piece's cut off again, where each of them is a `memcpy` of a few bytes. Built and measured as it ships: 0.95 to 1.02 of the instructions of reading short texts, long ones and texts of several lines, and nothing certain in cycles. A quick build had said 0.76, since it takes the C library's `memcpy`, and what ships has one of its own that is short for few bytes. Taken out. The test that puts every escape at every place among sixteen bytes stayed.
- **AVX2 where the processor has it.** It would have to be asked for at run time, and gives something for long strings only.

## What it costs

- **Keys that never come again.** The reader learns the keys of an object for the next one. In texts of two small objects each, whose keys no other text has, that is 1.33 of the cycles. To know that a key won't come again one has to have looked for it.
- **No limit is no guard.** Two megabytes of `[` and nothing else take 230 MB before they are refused, some 120 bytes a bracket, as a list of lists does. The base refused them at level 128. A script that reads what strangers send has the size of the text to go by.

## How it is held

- The reader before this one is in the tests (`reader/tests.rs`). 200,000 random documents, 1,000,000 damaged ones and texts cut at every place are read by both, each with a tree of shapes of its own: the same values to the bit, the room of each list, each map's shape and the order in which shapes are made, and the same words, line and column for a mistake.
- A hundred texts at the edges of what JSON is, each with what has to be said.
- Numbers of every length up to 23 digits before and behind the point, with whatever may follow them. More than five million products and quotients by powers of ten against the library's, two fifths of them at the middle between two floats and beside it. Two million numbers as programs write them, with powers, with twenty digits and more, small ones, and middles with up to 38 digits written out.
- Mistakes behind words, numbers and blanks of every length around the place where the text for `serde_json` is cut.
- A value of 100,000 levels, indented: the bytes are counted.
- A million levels, right and wrong.
- `chunk.rs`: every byte at every place, by the processor's instructions and by words. A text that ends where the memory ends, at every place among sixteen bytes.
- 44 planted mistakes, each seen by a test, and sixteen in the writer of section 10, each seen as well.
- Section 10: `serde_json` writes the same values, and every byte has to be the same. Each ASCII byte stands at every place of texts of up to 70 characters, two special ones wherever they lie around the ends of sixteen bytes, and characters of several bytes beside them. Short values of each length go behind keys of each length. Records of up to three times as many kinds as the writer keeps go through it a thousand at a time, and a list that is in itself on both sides of level 32. Of the floats there are all thousandths up to 20, the first and the last of each number of digits, others between them, and for each the two floats beside it, which have more digits and mustn't go the short way. Another 350 million went through a program written for that, 167 million of them the short way. 15 more planted mistakes, each seen by a test.

## What would undo it

A library that makes values like ours directly. Or values of ours that need no block for each list and map: then the heap has no quarter of the time any more, and what is left is worth another look.
