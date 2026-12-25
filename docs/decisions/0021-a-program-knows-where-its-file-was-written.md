# 0021: A program knows where its file was written

<!-- SPDX-License-Identifier: CC-BY-4.0 -->

**Status:** accepted and built, 2026-12-25 (#339, step C1). It adds to cig-compile's decision 0004 (format 2) and changes nothing of it. The writers' half is cigar-script's and cig-compile's.

## Context

A program carries the text it runs, and shows a run-time error's place in that text. For a CigScript script that text is the file. For a medium or full CigarScript file it is the CigScript the file was lowered to: the line number is the file's, and the column, the quoted line and the caret are the lowered line's.

`cigar run` showed the place as written all the same, because it stood between its program and the terminal: it read the program's error output line by line and rewrote each place with the map its lowering kept. A compiled program has nobody standing there. Its runtime is cig's, so cig has to know the map, and then `cigar run` needs no reader either.

## The decision

### 1. What a program carries

One more section, `written`, version 1, **not required**:

```text
rows        u32, how many rows follow
row         12 bytes each: lowered (u32), written (u32), kind (u32)
the file    every byte after the rows: the file as written, UTF-8
```

A row says where the lowered text from offset `lowered` on, up to the next row's, was written. Its kind is one of three:

| kind | the lowered text is | its place in the file |
|---|---|---|
| `0` copied | the file's own, byte for byte | `written` plus the distance from `lowered` |
| `1` made | what the lowering wrote in place of something in the file | `written`, for all of it |
| `2` appended | what the lowering put after the file (declarations, modules, its prelude) | none |

Offsets are bytes. The rows are in the order of `lowered`, each greater than the one before; lowered text before the first row has no place in the file. The writer keeps the body DEFLATE-compressed from 4 KiB on, as it keeps the script.

It is one section and not two because nothing reads the one without the other. It is rows of three numbers and not a table for every line because the lowering's own map is that: a few runs of copied text with what it wrote between them.

### 2. What a start costs, and who reads it

A start reads the trailer, the record and the table, as before: the section adds one table entry of 64 bytes to that and nothing else. No start reads the body. A run that ends well never reads it. The only reader is a run-time error about to be shown, which reads the body, checks it against the table's sha256 and finds one row by bisection.

A program without the section behaves byte for byte as it did.

Measured on the programs `cigar run` builds of cigar-script's corpus (84 medium and full files, 281 bytes each on average): the section is 795 bytes on average and 3,178 at most, the file and 42 rows. A start of one of them, against the same program with the section taken out, makes the same 27 reads, reads 116 bytes more of its own file, and executes 3,800 instructions more of 6.33 million (0.06%).

### 3. What is shown

`cigar run`'s rule is the reference, and the runtime now applies it itself, to the error and not to its printed form:

- **The error's place is in copied text:** the line, the column, the quoted line and the caret are the file's. The caret runs from where the error's span begins to where it ends, both as written, and stops at the line's end.
- **In made text:** the line is the file's line the text was made for, and the caret is under that whole line, from its first character that is not blank to its last. The reader wrote one statement there and sees it marked; what the lowering made of it is not shown.
- **In appended text,** or where no row holds the place: shown in the lowered text, as a program without the section shows it. Such text is not in the file, so there is nothing truer to show.

Columns and caret widths count characters. A line is quoted as every other line cig quotes: without its line end, tabs as they are, cut to a window around the caret when it is longer than 120 characters.

### 4. `--json`, the run's record, the journal

`--json` gives the same place: `line` and `col` are the file's as written, under the rule above, and `file` is unchanged. There is no new key. The run's record (`cig runs`) keeps the diagnostic as it was shown. The journal keeps a burn's line as before, which is the lowered text's line: the lowering keeps each statement on its line, and a journal is read by any cig, with or without the program.

### 5. A section that cannot be read

The body comes from a file anybody may have changed, so every number in it is held before it is used: the rows fit in the body, each kind is one of the three, the rows are in order, a copied or made row's `written` lies in the file and on a character's first byte, and the file is UTF-8. A copied row whose place runs past the file's end, or lands inside a character, gives no place, and the error is shown as lowered.

A body that breaks a rule, does not match the table, or has a version this cig does not read never stops the error from being reported. The program's own error is shown as a program without the section shows it, followed by `= note: the place is shown as lowered: this program's written section is damaged (E1050): ...` (`note` in `--json`), and the exit code is the error's. That is the rule section `source` already follows when its line cannot be quoted. `CIG_VALIDATE=1` and `cigcompile verify` read the section at the start, and a damaged one is `E1050` there.

### 6. Older and newer

The section is not required, and its id sorts after the ids a reader knows by name, so a cig that does not know it holds the table's rules for it (order, alignment, lengths) and never reads the body: such a program shows its places as lowered, as before. A cig that knows it runs a program without it as before. A program is appended to the cig of its own version, so the two meet only where a tool reads another cig's program (`cigcompile verify`, `--cig-program`), and there the section is one more row of the table.

A later version of the body is a new `version` in the table entry. A cig that reads version 1 shows such a program's places as lowered and says so in the note above.

## What was considered

- **Leave the reader of error output where it was, and give compilers the same reader.** It is what the comparison did until now (`prepare::Prepared::as_written`). It works only where something stands between the program and its terminal, and a compiled program is started by whoever has it. It also reads text: it cannot tell a quoted line from a line the script printed that looks like one.
- **Lower so that columns stay.** The lowering would have to write nothing longer or shorter than what it replaces. It cannot.
- **Carry the file and show its line, without a map.** The line would be right and the column and caret a guess.
- **A required section.** An older reader would refuse a program it can run. Nothing about a place is worth that.
- **A line and a column in each row.** They are computed from the file in one pass when an error is shown, and an error is the only reader.

## How it is held

- `src/written.rs`: every kind of place, the bounds (rows that do not fit, an unknown kind, rows out of order, a row past the end or inside a character, a file that is not UTF-8), and a file with tabs, CRLF line ends and characters of several bytes.
- `tests/program_written.rs`: a program with the section, run at stage `a` and stage `b`, shows its error as written in text and in `--json`; without the section, the same program's output is what it was; with a damaged or newer section, the error is shown as lowered with the note.
- cigar-script's `tests/corpus.rs`: every runtime case of its corpus, shown by the program itself, against the reader of error output `cigar run` used before.
- cig-compile's `tests/cigar_corpus.rs` compares a compiled program's standard error with `cigar run`'s as it is.

## What would undo it

A lowering that keeps no map, or a program format that carries the file as written and its bytecode's places in it directly. The section is not required, so dropping it later breaks no program: its places are then shown as lowered.
