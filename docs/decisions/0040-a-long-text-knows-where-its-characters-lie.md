<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0040: A long text knows where its characters lie

**Status:** accepted and built, 2026-12-30 (#388, S5: experiment E30, idea I223).

## Context

A place in a text is counted in characters, and a text is UTF-8. Where each character is one byte, `t[i]` is the byte at `i`, and a text remembers of itself that it's like that. One `é` anywhere, and nobody knows where character `i` begins: `t[i]` and `t.slice(i, j)` walked the text from the nearer end, and `t.len()` walked all of it.

So this loop took time by the square of the text's length, for every text that isn't plain ASCII:

```cig
roll i = 0
while i < t.len() {
  stick c = t[i]
  i += 1
}
```

Reading 40,000 characters that way took 46 ms, where 40,000 letters of ASCII take 0.9. With `t.slice(i, i + 5)` it was a second. Every tokenizer, parser and formatter that somebody writes in cig is such a loop, and what it's given has an umlaut, a dash or an emoji in it sooner or later.

We found it by asking a program for each thing that a script does all day how long it takes for four times as much. None of our benchmarks had shown it: their texts are ASCII.

## The decision

1. **A long text that is asked again gets marks:** for each 64 bytes, how many characters begin before them. A place is found by its block and a walk of 64 bytes at the most, and the next one is a step from the last. To make the marks takes about as long as counting the characters once, since sixteen bytes are counted at a time. They take a sixteenth of the text's room.
2. **"Long" is 128 bytes, and "again" is when 2,048 bytes were read for answers.** A shorter text is walked in less time than it takes to look its marks up. And most lines are asked for their length once: marks for each of those would cost more than they give. So a long text gets them at the second question, one of 300 bytes at the seventh.
3. **They lie beside the texts and not in them.** Four texts have marks at once, the last four that were asked for some. A text's block has no room for a word that one in a thousand would need, and machine code reads those blocks. Whoever has a text of one byte a character never comes here: that's a bit in the text, asked first.
4. **The marks hold their text.** It's found by its address, and an address means something only while somebody holds what lies there (0033, point 6). So up to four texts live on after the script has let go of them, until others take their places.
5. **A text that grows keeps its marks.** Nobody but its owner may hold a text that grows where it lies. So its marks let go of it for that moment, take hold of what it has become, and count what is new.

A script can't tell: every answer is the one it was.

## What it gives

Shipping builds, one fast core, the time that the script itself took for the loop, in milliseconds. A text of 40,000 characters, one of them in twenty not ASCII, if nothing else is said:

| | before | after |
|---|---:|---:|
| `t[i]` for each `i` | 46.3 | 1.25 |
| `t[-1 - i]` for each `i` | 320 | 1.71 |
| `while i < t.len()` and nothing else | 60.8 | 0.95 |
| `t.slice(i, i + 5)` for each `i` | 1,012 | 2.36 |
| the only one that isn't ASCII is the last | 53.9 | 1.32 |
| two such texts, read by turns | 89.6 | 2.42 |
| a text that grows by one character and is read at its end, 16,000 times | 26.4 | 2.25 |
| the length of each of 80,000 lines of some 155 characters | 5.0 | 4.5 |
| 80,000 such lines, each made, asked for its length once and dropped | 6.5 | 7.3 |

The last one is the price: a line that's made where the one before it lay looks like that one asked again, so each seventh gets marks that nobody uses.

## What was considered

- **Texts of one, two or four bytes a character**, as Python has them. Every place is found at once, in every text. A text with one emoji takes four times the room, and each text from a file or for one is converted. cig reads and writes far more text than it indexes.
- **UTF-16**, as JavaScript and Java have it. A place is found at once because it isn't a character's: an emoji is two of them, and half of one is a text.
- **Marks in the text's block**, behind its bytes. Nobody has to look for them then. But a text is made at its length and lent by its address, so there's no room to put them in later.
- **Marks at the first question.** A loop that makes such lines and asks each for its length took 2.8 times as long.
- **A mark for each 64 characters**, which needs no search. To make those, characters have to be told apart one after another, and a text that grew while it was read took seven times as long as with no marks at all.
- **Going from the last place only.** That's enough for a loop from start to end, and not for one that looks at both ends, or at two places in turn.

## How it is held

- `text/places.rs`: every place of texts with characters of one to four bytes, at lengths around each edge, asked for in five orders with marks and without, is where a walk from the start finds it. So are those of a text that grew 300 times. Marks are counted: made at the question they should be made at, once, for four texts at a time, and never for a short one. There's no `unsafe` in it.
- `tests/scripts/14-long-lists-and-wide-texts.cig` reads such texts by index, from both ends, by slices, several by turns and while they grow. All engines print the same.
- `stdlib`: `a_text_is_the_same_whether_it_is_known_to_be_one_byte_a_character` held length, index, slice and `find` to a list of the characters before this, and does now.
