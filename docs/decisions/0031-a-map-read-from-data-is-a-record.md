<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0031: A map read from data is a record where a script treats it as one

**Status:** accepted and built, 2026-12-27 (#388, S5: idea I101).

## Context

A map's shape says which keys it has, in which order, as one number. A field read remembers the last shape it met and the field's place in it, so the next map of that shape is read with one compare. Machine code does the same.

Until now only a script's own text made shapes. A map from `json.parse` or `csv.parse` had none, so that no input could grow the tree of shapes. The price fell on the programs that read data, and most do. Each `row.price` of a parsed document looked through the keys. Machine code couldn't read such a field at all and asked the runtime for every one.

It went unnoticed because the programs we measure make their own data. We found it with a set of small loops that each do one thing to values from `json.parse`: `s += d[i % 5].n` took machine code 436 instructions a turn, and most of them were the question.

## The decision

### 1. Who gets a shape, and when

- **Rows under a header** (`csv.parse` with `header: true`) are records of one shape from the start.
- **Objects that come after one another in a list** are too. The parser compares an object's keys with those of the one before it anyway, to share the strings. When all of them agree, the new object takes the other's shape and asks nobody. When they don't, it asks for its own.
- **A caught error** has the same three keys each time, four with a thrown value, and the shape of the error before it. (Since 2026-12-28. Until then it asked like the next kind, and its keys were put in one by one.)
- **Any other map of data** (a document that is one object, a result of a builtin) asks for its shape the first time a script names a field of it.
- **An object like one that has asked** has the shape from the start (since 2026-12-31). The parser remembers the keys of the objects that it has read, from one text to the next, and the maps that came with the same keys share one list of them. When one of those gets its shape, the list says so. So where a script parses a thousand lines one by one and reads a field of each, the first alone has to ask.
- **A record that takes another in** (`defaults.merge(options)`) is a record still (since 2026-12-31). `merge` puts the keys of the other map in one by one, as `m[k] = v` does. That makes no shape, so where the tree didn't lead yet the merged map had none, and it counted as one that had asked. Every one made in that place was a dictionary for good, in machine code and on the interpreter. Now such a map asks when a script names a field of it, as a map of data does and under the same limits. The next one follows the tree to that shape while it's merged.

  Two programs, the second build over the first, both quick builds made alike and not as they ship. The one goes over 500 lines ten times, each parsed by itself. In the other a function takes options over its defaults and reads them in a loop over 18 words:

  | | with machine code | on the interpreter |
  |---|---:|---:|
  | records out of lines: instructions, cycles | 0.81, 0.87 | 0.88, 0.91 |
  | options over defaults: instructions, cycles | 0.27, 0.29 | 0.86, 0.88 |

A map asks once. One that's used as a dictionary, whose keys come and go, loses its shape with the first key taken out and doesn't walk the tree again.

### 2. Where the first question is answered

On the general path, not the fast one. The fast paths leave a map that nobody has asked yet, and the general path gives it its shape and reads the field. After that the map is like any other. The VM's hot loop has no new test in it: the check sits in the function that is called when a site doesn't know a shape.

**Machine code asks and goes on** (since 2026-12-31). It has the runtime read a field of a map whose shape it doesn't know. That took the fast path's way, so for a map that nobody had asked yet the answer was "not here". Machine code took that for a guess that had failed, and left. It did so once for every such map: for each line of a file that is read as JSON line by line, say. After 64 of them the way into the loop was closed for that run. The next build asked the same and lost again, and after that the function got no machine code any more. What a script printed was right all along, so no test that compares output could see it.

The two functions that read and write a field for machine code give the map its shape themselves now. 500 lines, each parsed by itself, are gone over ten times, and all of that twenty times (`total` adds up one field if another is true):

| steps of `total` | first run | second | third |
|---|---:|---:|---:|
| in machine code, before | 54,287 | 0 | 0 |
| on the bytecode, before | 224,290 | 301,772 | 301,772 |
| in machine code, now | 59,905 | 300,800 | 300,800 |
| on the bytecode, now | 218,173 | 0 | 0 |

(A first run waits for its machine code while it goes on as bytecode. The steps on the bytecode are counted by samples.) A later run takes 0.58 of the instructions and 0.70 of the cycles, parsing the 10,000 lines and all, in two builds made alike but not as they ship. A map that has a shape is asked nothing new.

### 3. What data may not do

Whatever a script is fed, the tree stays small:

- data makes at most 4,096 shapes in a run, and a script's own text still has the other 61,440;
- it makes no more than half of the shapes that may follow another, so a script's literals always find room;
- it makes none for a key of more than 64 bytes. The tree keeps its keys for as long as the run lasts, and this way data can make it hold on to 256 KB at the most.

A map that gets no shape works as all of them did before.

### 4. The parser reads an object where it stays

An object is filled in the block that the value points to. It was built on the stack and moved twice before. And as long as it repeats the one before it, no key can be there twice, so none is looked for.

### 5. Room for the keys that a script adds (since 2026-12-31)

`person.visits = 0` for each of the people that were read is what many scripts do. The parser gives an object a block with room for exactly the values it has. So the first new key moved them all to a block of their own, and the map had two to give back.

Now a shape remembers that a map of it had no room for one more key, and which shape that map went on to. When the next text begins, the parser asks the shapes that its objects had (`DataKeys::more`) and follows them, eight keys at the most. The objects of that text have the room from the start. Nobody asks anything as long as no map was full since the last text, and that's one compare a text.

**Who doesn't read pays nothing.** Only a map that has no room says so, on the way on which its values move, and only if somebody listens: that begins with a thread's first text. Then each shape is heard once a text. The first form had the question on the way of every new key, and had every full map tell its shape again. That was right as well, and objects made field by field took up to 1.05 of their cycles for it, in programs that never read a text. None of the tests can see that. The programs of the kit that make one kind of object in a loop did.

**What it holds more:** 16 bytes for each such key in every object of that shape, whether that one gets the key or not. The heap has blocks in steps of 16 bytes up to 128 and of 32 up to 256, so an object of seven keys goes from 160 to 192. A program that reads 200,000 such objects from a file of 13 MB has 60 MB at its peak where nobody adds a key. If a script added one to objects of a text before and doesn't to these, it has 66 MB. Where each of them does get the key, that is less than before: 66 MB and not 89, since no object has a second block.

A text that is read once gains nothing. Its shapes learn from its own maps, and they come too late.

The loop that adds `visits` to 300 people takes 175 instructions less for each. A program that reads them, adds the key and writes them takes 0.98 of the cycles compiled and 0.99 on the interpreter, both builds as they ship. An object that is made field by field takes what it took.

## What it gives

Millions of user cycles on one performance core of an Intel Core Ultra 7, the median of nine runs. Both runtimes are built the same way, and the machine code is cig-compile's of the same day. Each loop reads or writes fields of five parsed objects, 60,000 times (the sum over all five: 12,000 times).

| | Bytecode, before | after | | Machine code, before | after | |
|---|---:|---:|---:|---:|---:|---:|
| `s += d[i % 5].n` | 8.0 | 7.4 | 0.93 | 7.4 | 5.0 | 0.68 |
| two reads of one field | 10.4 | 8.7 | 0.83 | 10.4 | 5.2 | 0.49 |
| a read and a write | 9.9 | 8.7 | 0.88 | 10.1 | 5.3 | 0.52 |
| a sum over all rows, of floats | 9.7 | 8.4 | 0.86 | 8.6 | 6.7 | 0.78 |

The start of the program is in all of them, about 2 million. A turn of the first loop takes machine code 159 instructions now.

Parsing 2,000 rows with nested objects and 2,000 objects that differ, 400 times over, takes 2.3% fewer instructions and 1.3% fewer cycles. Making all 4,096 shapes that data may make costs a run 1.4 million cycles, a third of a millisecond, once. Programs that read no data are unchanged: five of the compute programs take 0.98 to 1.01 of the cycles.

## What was considered

- **A shape for every parsed object at once.** One that nobody reads by a name would pay for it: a document that is a dictionary of a thousand entries is a thousand objects of one kind, and that kind is found by the first rule. The odd ones out wait until they're read.
- **A shape kept in a `Cell`,** so that a read can give it on the fast path. It would let the compiler assume less about a map while it is read, in the loop where that matters most.
- **Looking fields up by name faster.** That's one place's cost for every read. A shape costs once.

## How it is held

- `shape.rs`: a map from data asks once, a copy asks for itself, a map that lost its shape goes without; a tree filled by data to its limits still takes a script's shapes.
- `json.rs` and `csv.rs`: which objects are records from the start, and that the value read in one pass is the parsed document's.
- `vm/tests.rs`: `a_field_of_data_is_looked_for_by_its_name_once` counts the lookups by name in a loop over parsed rows. There are three, one for each place in the code. `native_code_asks_a_map_from_data_for_its_shape_and_goes_on` holds that a read, a write and a new field of a map from `json.parse` are done where machine code asks for them.
