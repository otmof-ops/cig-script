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
6. **A pattern has two forms** (since 2026-12-30). `\w` stands for some 140,000 letters and digits, and to compile a pattern with one in it for all of them takes 0.3 to 0.9 milliseconds, up to three quarters of what cig takes to start. In a text of ASCII it finds the same if it stands for 63, and that takes ten microseconds. cig knows of each text whether it's ASCII. So a pattern is compiled in the plain form when the first such text comes, and in the whole form when another one does. It has the whole one alone if it's not ASCII itself, names characters by number or by kind (`\x`, `\u`, `\p`), or turns Unicode on or off (`(?u)`). With `(?i)`, `\u{17f}` is an `s`. One thing can be seen: a pattern that's too large in whole (`\w{1000}`) was an error for every text, and is one now only for a text beyond ASCII.
7. **What is read lies where it stays** (since 2026-12-31). `fs.read_text`, `fs.read_lines` and `stdin()` had the library read into a buffer of its own, which grew as the input came, and then copied that into a text. Now the system writes into the text's own block. A file says how long it is, and gets a block of that size and a byte more, so that its end shows without another look. So does standard input where that is a file. A pipe begins with 8 KB and doubles. The bytes are looked at once: whether they are UTF-8, and whether each is a character. And `lines` finds the ends of lines thirty-two bytes at a time.
8. **A `replace` writes its text once** (since 2026-12-31). It wrote the pieces into the thread's buffer, and then the text was made of that and read for what it is. Now the places come first. They say how long the text gets, so it's written where it stays, and it's known to be one byte a character if both others are. Up to 16 places are kept for that. At the seventeenth nobody looks any further, and the text goes by the buffer as before: a text with thousands of places is looked through once, not twice. In a text of up to 64 bytes the places are found eight bytes at a time, without a call. And `contains` looks the way `find` does, and no longer by the library's search with its plan.
9. **The text of a small int is there once** (since 2026-12-31). `str(n)` with an `n` from 0 to 255 gives the thread's one text for it, as `s[i]` gives the one of a character. It's made when somebody asks for it the first time. The table takes 2 KB of the thread's own storage, which nobody touches in a run without such a call, and each text in it 32 bytes, so 8 KB if a run asks for all of them.
10. **A float is written by a newer algorithm** (since 2026-12-31). Every float in a text, printed or in `str(x)`, went through the standard library's `{}`, which took 320 to 630 cycles, where an int takes 55. `serde_json` brings another algorithm along (`zmij`, after Schubfach), and `json.stringify` has used it all the time. Both write the fewest digits that read back as the same float, and of those the number nearest to it. They differ in two things. One is when they turn to an exponent. So the new one writes zero and what lies between 0.0001 and 10^16, and the old one everything else. The other came out when both were held against each other: 1606741929429933.25 lies in the middle between ..33.2 and ..33.3, the old one takes the upper number and the new one that with the even digit. Such a float is known by its bits and goes the old way, too. So a script prints what it printed. By hand, 45 million floats of twelve kinds differed in the middle, in half of the cases, and nowhere else. With those sent the old way 300 million came out the same, 9 million in the middle among them. The test in the suite takes twelve thousand and the hard ones, with their neighbors: where an exponent begins, some in the middle, 2^53, the smallest and the largest.
11. **One number by itself doesn't go through the parts** (since 2026-12-31). `Text::of` puts a text together from any parts, and an int alone went that way, too. That's good as long as the compiler writes it out in place, where it knows what the one part is. When a second caller came along for floats, it made a function of it. The part was then handed over in memory, and the function asked there what it is: `str(1042)` took 125 cycles where it had taken 53. No test shows such a thing, only a count of the build that ships. So an int has `Text::of_int` now, and a float is written first and copied as bytes. In a text in quotes up to four floats are written first and then say how long they are, as the other parts do.

What the functions give is what they gave.

## What it gives

One operation in a loop over 64 different inputs, in machine code, in nanoseconds (the best of three starts, both builds as they ship):

| | before | now | |
|---|---:|---:|---:|
| `text.matches(word, "^[a-z]+[0-9]$")` | 2,235 | 43 | 0.02 |
| `replace`, not there | 98 | 23 | 0.24 |
| `replace`, there | 117 | 62 | 0.53 |
| `lower`, of a text in small letters | 73 | 23 | 0.32 |
| `upper` | 71 | 46 | 0.64 |
| `trim` | 91 | 69 | 0.76 |
| `split` by a comma | 93 | 72 | 0.78 |

Ten small programs of the kind that scripts are written for, on the interpreter alone, each build in five layouts of the heap: 0.93 of the instructions and 0.90 of the cycles in the mean, with the hash of [0044](0044-a-maps-hash-is-two-multiplications.md) in it. A page from a template takes 0.63 of the cycles, and counting words 0.71. With machine code the same two take 0.70 and 0.59 of the time. None of the ten takes more than 1.01 of the cycles, and of all 75 programs that we count the worst takes 1.012 of the instructions.

A file of 6.6 MB with 100,000 lines, whole scripts from their start to their end, as shipped (user mode and the system's, over five layouts of the code):

| | user mode, million cycles | with the system | page faults |
|---|---:|---:|---:|
| `stdin()` | 9.3 → 4.4 (0.48) | 26.2 → 19.5 (0.73) | 444 → 944 |
| `fs.read_text(p)` | 7.5 → 4.2 (0.57) | 24.2 → 19.9 (0.83) | 945 → 938 |
| `stdin().lines()` | 22.1 → 13.0 (0.59) | 45.3 → 32.8 (0.72) | 1,079 → 1,074 |
| `fs.read_lines(p)` | 17.6 → 13.0 (0.74) | 35.9 → 32.6 (0.91) | 1,074 → 1,069 |
| a filter: the lines with a word in them, each with its number | 43.0 → 33.6 (0.77) | 67.4 → 54.5 (0.82) | 1,099 → 1,093 |

The filter takes 19.8 ms from its start to its end, where it took 24.3. Four other scripts that read smaller files (a log, a table, names, a folder's sizes) take 0.95 to 1.00.

## What holds it

- `first`, `count`, `split`, `replace`, `lower` and `upper` against the library's own over 630 pairs of texts, of all lengths around the edges of a search, with capitals and characters of one to four bytes, and texts made of one or two different characters, in which what's looked for nearly comes again and again.
- What is all of a text is that text, asked by its address.
- A pattern in use stays while 2,560 others come and go, and no more than 256 are kept.
- Both forms find the same: 3,000 random patterns with groups, flags, classes and edges, each asked of twelve random texts of ASCII with control characters in them, for the first place, every place, the groups and a replacement. Those that must have the whole form alone are named in a test.
- What is read, in pieces of one byte, seven, 4,096 and all at once: texts of ten lengths around the first room there is, with the right length expected, a wrong one and none. What is no UTF-8 gives no text, and an error in the middle goes on. A file says what the library's `read_to_string` says, with the same words where it can't be read. The lines of 5,000 random texts are the library's. Of 14 mistakes planted in the reading, the tests see 13. The last one, room that nobody wrote, only shows under Miri, which runs these tests in CI.
- The scripts of the suite on both engines, and 13 mistakes planted in these functions and in the store of patterns, each of which the tests see. Two had got past the first set of tests, which then got capitals and patterns of one length.
- Of 15 mistakes planted in points 8 to 11 and in the request for a text that grows ([0048](0048-a-builtin-that-looks-at-nothing-needs-no-frame.md), section 4), tests and scripts see 14. The last one leaves out the question whether a part is the very text that grows. Nothing goes wrong then: the longer text is whole before the old one goes, and in its block the new bytes lie behind those that are read. The question stays all the same. Whoever writes into a text's block promises that nobody else reads there.
