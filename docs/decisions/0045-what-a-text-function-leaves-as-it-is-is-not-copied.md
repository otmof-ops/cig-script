<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0045: What a text function leaves as it is isn't copied, and a pattern is lent

**Status:** accepted and built, 2026-12-30 (#388).

- Related: [0033](0033-a-text-grows-where-it-lies.md) (texts that grow), [0040](0040-a-long-text-knows-where-its-characters-lie.md) (what a text knows of its characters).

## Context

We timed some sixty things that scripts do all day, one at a time, beside seven other engines. cig's text functions were 3 to 12 times behind the best, and `text.matches` 158 times. The reasons were simple:

- **A pattern was compiled once and copied for each call.** A copy of the library's `Regex` begins with none of the notes that a search makes as it goes along. So each search made them anew, and that took two microseconds.
- **`replace`, `split`, `find` and `count` went through the library's general search.** That one makes a plan for what it looks for first, which takes longer than most texts are. Scripts mostly look for a single character.
- **Each function gave a new text, also where nothing was different.** Most names have nothing in them to escape, most lines nothing to trim, and most words are in small letters already.
- **What came out had forgotten what the text knew of itself:** that it's one byte a character. So the next one who asked for its length read it again.

## The decision

1. **A function that changes nothing gives back the text itself.** That goes for `replace`, `lower`, `upper`, the three `trim`s, `split` with one part, and the functions with patterns. Nobody can tell: a text can't be changed by one who holds it while others do ([0033](0033-a-text-grows-where-it-lies.md)).
2. **One byte is looked for sixteen or thirty-two at a time** (`memchr`, which cig had already). A longer text is looked for by its first byte in a text of up to 256 bytes, and by a plan in a longer one.
3. **A part of a text that's known to be one byte a character is known to be so, too.** One character of one byte is the one that the thread keeps, as `s[i]` gives it. And a text that is put together in the thread's buffer is read as it's copied out.
4. **A compiled pattern is there once, and is lent.** It's found by the address of the text it stands in, which is the same each time in a script, and else by what it says. A thread keeps 128 patterns, and up to 128 older ones until as many new ones have come: a script that makes its patterns while it runs no longer keeps them all.
5. **`int(text)` reads up to 18 digits by itself** and leaves everything else (spaces, a plus, a point, an error) to the slower way.

What the functions give is what they gave.

## What it gives

@TEXTS@

## What holds it

- `first`, `count`, `split`, `replace`, `lower` and `upper` against the library's own over 630 pairs of texts, of all lengths around the edges of a search, with capitals and characters of one to four bytes, and texts made of one or two different characters, in which what's looked for nearly comes again and again.
- What is all of a text is that text, asked by its address.
- A pattern in use stays while 2,560 others come and go, and no more than 256 are kept.
- The scripts of the suite on both engines, and @FAULTS@
