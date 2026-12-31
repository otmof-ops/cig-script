<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0032: A place that adds a field knows the shape it makes

**Status:** accepted and built, 2026-12-28 (#388, S5: experiment E12, idea I109). Since 2026-12-31 the place says both shapes, and machine code adds the field by itself (section 3).

## Context

Many scripts make an object field by field:

```
pull point(i) {
  roll o = {}
  o.x = i
  o.y = i * 2
  o.z = o.x + o.y
  snuff o
}
```

A write to a field that's there takes one compare: the place in the code keeps the last shape it met, and where the field lies in it. A write that *adds* the field had none of that. Every one left the VM's fast loop, looked through the keys the map has, searched the tree of shapes for the next one, and came back. Machine code can't do it by itself either. It asks the runtime, and the runtime answered that this was the interpreter's to do. So the body gave its frame back and was entered again, three times for the object above. Making 200,000 of them took machine code 1.75 times the cycles that the bytecode took.

No benchmark here showed it. All of them write their objects as literals.

## The decision

### 1. The place keeps the shape the field made

It did that already: after the write it kept the map's new shape and the field's place. What was missing is the way back. A shape knows which one it came of and by which key, since that's what a shape is. So a map is *the kept one without its last key* when two things are so:

- the map has as many keys as the kept place says are in front of the field. Then the field is the kept shape's last key, and that key has this place's name;
- the map's shape is the one the kept shape came of.

Such a map gets the key and the kept shape. Nobody looks at its keys, since a map of that shape has those keys and no other, and nobody searches the tree.

A place that meets several kinds of maps by turns keeps the last one, and looks the others up as before.

### 2. The fast path adds a field, and so does the runtime for machine code

Both did nothing for a field that wasn't there, and now they add it. A map that was read from data and hasn't been asked for its shape yet is still the general path's (decision 0031).

**A map may lie elsewhere after a field was written.** Its row of entries can have no room and move. Machine code may have in view where a map's values lie, and a field's write by the runtime used to leave that as it was. So this is interface 12 of native code: code that was made for interface 11 isn't loaded, and what `cig cherry` kept is made again.

### 3. The cell has room for both shapes (since 2026-12-31)

The cell of a field had four bytes for the shape, two for how far the value lies from the map's first, and two for the field's place. The place is that distance divided by sixteen, so it said nothing new. Now those two bytes hold the shape that the map had before it got the field, if the field is its last key (`FIELD_FROM`). A run gives at most 65,536 numbers for shapes, so any of them fits.

A map is *the kept one without its last key* when its shape is that number. It's one compare, and nobody asks the tree or counts the map's keys: a map of a shape has the keys of that shape. The interpreter goes by that, and so does machine code (cig-compile's decision 0039, section 7). It puts the value behind the map's last one, says that there is one more, and gives the map the cell's shape. For that a map's block says how much room it has (`MAP_ROOM`). Both are part of interface 18.

**A place that sees more maps than its cell holds.** The cell has what the place knows of the last map it had to look at. What stood there before goes into the table that all places of the program share, 1,024 rows. It's there under the shape that such a map has with the field, and now under the one it had before, too. So a place that gives a field to five kinds of objects by turns looks for it by its name five times and never again. A loop that makes an object with one field and has such a place give it another takes 218 cycles a turn on the interpreter with one kind and 240 with five. It was 233 and 289. In machine code it takes 38 and 41, where it was 188 and 276. Where two shapes or two places choose the same row, the last one has it, and the other looks by the name once more.

**There is no 65,537th shape.** The tree is full then, as it was before this. A map that gets a key for which there is no shape yet goes on with a list of its own keys, and its fields are looked for by their names. Machine code leaves such a map to the runtime. What the cells and the table know stays true: a map of a shape that is there still gets its field by one compare, and has one of the old shapes then.

## What it gives

`cig run` on the build that ships beside the one before: the median ratio of twelve pairs of runs, moments apart, and its 95% interval. The programs are small, and each does one thing.

| | cycles | instructions |
|---|---:|---:|
| an empty object gets three fields | 0.50 (0.49 to 0.50) | 0.42 (0.42 to 0.42) |
| an empty object gets eight fields | 0.31 (0.31 to 0.32) | 0.27 (0.27 to 0.27) |
| one place adds a field to two kinds of objects by turns | 0.75 (0.74 to 0.77) | 0.77 (0.77 to 0.77) |
| a map that gets 3,000 computed keys | 1.00 (0.99 to 1.00) | 1.00 (1.00 to 1.00) |

Section 3, with cig-compile's half of it, each side as it ships (2026-12-31, instructions and cycles of whole runs): the first program takes 0.92 of the instructions and 0.92 of the cycles on the interpreter, the second 0.88 and 0.88, the third 0.82 and 0.94. In machine code it's 0.17 of the cycles, 0.10 and 0.24.

Machine code gets more of section 2, since its body goes on now: 200,000 objects of three fields took 0.29 of the cycles in a trial build of both halves. The 25 programs of `bench/compute` write their objects as literals and don't show it.

## What was considered

- **Both shapes in the place's cell,** the one before and the one after, as a literal's key has them. The cell of a field has a shape, the place and how far the value lies from the first, and machine code reads it as one word. It seemed to have no room for a second shape. (It has: section 3.)
- **Machine code that adds the field by itself.** It seemed to need the tree of shapes where machine code can read it. (It doesn't: section 3.)
- **Room for all the fields at the first one.** A row grows from four entries to eight and so on, and each time its values move. Compiled code does it since 2026-12-31: what follows a `{}` says how many fields it gets. For maps of data the shape remembers it ([0031](0031-a-map-read-from-data-is-a-record.md), section 5). The interpreter still begins with four.

## How it's held

- `vm/tests.rs`: `a_key_is_added_without_a_look_at_the_keys_that_are_there` counts the lookups by name while fifty objects are made. There is one for each place in the code. `a_key_is_added_right_whatever_the_place_met_before` writes one field into fourteen kinds of maps, each after each other: empty, with the key at the front, in the middle, at the end or not at all, of data, a dictionary, one that lost a key, one with a row that's full. Both run on every path the VM has. `a_place_that_met_the_key_in_front_adds_none_to_a_map_that_ends_in_it` is the case that the number of keys is asked for: a map that came before the kept one and has the key already. `a_write_at_any_place_leaves_every_key_once_and_the_shape_its_own` makes 40,000 random writes at 22 places, to maps of any history, beside a model, and does it again with the tree of shapes full.
- `shape.rs`: a shape comes before the ones that have a key more, and before no other. In a debug build the map itself is asked whether it has the key already.
- `vm/ways.rs`: what a cell held is found by the shape with the field and by the one before it, and neither is taken for the other. The first of the tests above counts the lookups by name where two to five kinds of objects come to one place by turns.
