<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0032: A place that adds a field knows the shape it makes

**Status:** accepted and built, 2026-12-28 (#388, S5: experiment E12, idea I109).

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

## What it gives

`cig run` on the build that ships beside the one before: the median ratio of twelve pairs of runs, moments apart, and its 95% interval. The programs are small, and each does one thing.

| | cycles | instructions |
|---|---:|---:|
| an empty object gets three fields | 0.50 (0.49 to 0.50) | 0.42 (0.42 to 0.42) |
| an empty object gets eight fields | 0.31 (0.31 to 0.32) | 0.27 (0.27 to 0.27) |
| one place adds a field to two kinds of objects by turns | 0.75 (0.74 to 0.77) | 0.77 (0.77 to 0.77) |
| a map that gets 3,000 computed keys | 1.00 (0.99 to 1.00) | 1.00 (1.00 to 1.00) |

Machine code gets more of it, since its body goes on now: 200,000 objects of three fields took 0.29 of the cycles in a trial build of both halves. The 25 programs of `bench/compute` write their objects as literals and don't show it.

## What was considered

- **Both shapes in the place's cell,** the one before and the one after, as a literal's key has them. The cell of a field has a shape, the place and how far the value lies from the first, and machine code reads it as one word. There's no room for a second shape. Asking the tree where a shape came from is one read.
- **Machine code that adds the field by itself.** The next step, if objects made this way turn out to be hot in real programs. It needs the tree of shapes where machine code can read it, and a rule for a row with no room.
- **Room for all the fields at the first one.** A row grows from four entries to eight and so on, and each time its values move. The shape could say how many keys its maps got in the end. Left for later: it's worth something from the fifth field on.

## How it's held

- `vm/tests.rs`: `a_key_is_added_without_a_look_at_the_keys_that_are_there` counts the lookups by name while fifty objects are made. There is one for each place in the code. `a_key_is_added_right_whatever_the_place_met_before` writes one field into fourteen kinds of maps, each after each other: empty, with the key at the front, in the middle, at the end or not at all, of data, a dictionary, one that lost a key, one with a row that's full. Both run on every path the VM has. `a_place_that_met_the_key_in_front_adds_none_to_a_map_that_ends_in_it` is the case that the number of keys is asked for: a map that came before the kept one and has the key already. `a_write_at_any_place_leaves_every_key_once_and_the_shape_its_own` makes 40,000 random writes at 22 places, to maps of any history, beside a model, and does it again with the tree of shapes full.
- `shape.rs`: a shape comes before the ones that have a key more, and before no other. In a debug build the map itself is asked whether it has the key already.
