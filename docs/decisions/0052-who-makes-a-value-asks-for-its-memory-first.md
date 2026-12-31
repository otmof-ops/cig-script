<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0052: Whoever makes a value asks for its memory first

- Status: accepted
- Date: 2026-12-31
- Issues: otmof-ops/cig-script#443

## Context

`CIG_MAX_ALLOC`, 256 MiB unless somebody says otherwise, is there so that a value too large to build is an error that a script can catch (`E514`). Only `repeat`, the paddings, `extend` and the reading of files asked it. Everything else grew until the allocator had nothing to give. Then the process ended with `memory allocation of … bytes failed`: no report, no `ashtray`, and the run's journal left for somebody else to close. On a machine with a lot of memory it took all of that first.

`t = t + t` in a loop does it, and so does `[t, t].join()` or `t.replace("a", "aa")`. The nastiest one looks harmless:

```
roll l = [1]
for i in 0..60 { l = [l, l] }
exhale l
```

The list takes a few kilobytes, since each one holds the last one twice. Its text would have 2^60 ones in it.

Two random programs of cig-compile's suite did such things to the machines that ran them. One was taken for a machine that GitHub had taken away.

## Decision

### 1. Who makes a text or a list knows how long it gets, and asks before it does

`has_room` (`src/value.rs`) answers. Up to `CIG_MAX_ALLOC` it says yes, with one comparison. Above that there are two cases:

- **Somebody has set `CIG_MAX_ALLOC`.** Then nothing may be larger, whoever makes it.
- **Nobody has.** Then there has to be memory for it. A script that got by with a text of 300 MB put together by `+` still does: no release lowers a limit (`docs/COMPATIBILITY.md`). So those that never asked aren't held to the 256 MiB. What always asked is refused where it always was, with the same words.

**How much memory there is** says `src/room.rs`, which knew it already for the compiler beside a run (decision 0015). It's what could be there at the best: what the machine has available with its swap file, what each control group around the process may still take when all that it keeps of files is gone, and what the shell's own limits leave (`ulimit -v`). Who is told no wouldn't have got it. Windows and macOS don't say it in a file, and there a value may have 8 GB.

### 2. A text that's written piece by piece is looked at once it has 4 MB

Nobody knows how long the text of a list is before it's written. So `exhale`, `str`, `repr`, a text with parts, JSON and the subject of a pass stop after 4 MB and look how long all of it will be. The look goes through each list and map once, however often it's in there, and gives up after 20,000 parts. (`join` and CSV write one part after the other, and each of those is looked at so.)

- **A small value with a huge text is found out there.** In the example it's 60 lists. So a script knows after some milliseconds what used to take minutes and all the memory.
- **A value with more parts takes about as much memory as its text does.** It goes on, and asks again every 4 MB once it's past 256.

A text in quotes can be up to six times as long as the text itself. So one is counted before it's written, if it could be too long.

### 3. An error says what it's about in forty characters, and writes no more

`expected a string, got list ([[[[…)` wrote the whole value first and cut it then. Now it stops where it's cut.

### 4. What comes from outside is read as long as there is memory for it

That's `stdin`, a file whose size nobody knows (`/dev/zero`), and what a program prints. When there is none for more, cig stops listening, and the pipe is closed. Most programs end by that. The hop is `E514` then, whatever became of the program.

### 5. What doesn't ask

- **One value at a time.** `push`, `insert` and `m[k] = v` make a list or a map larger by one. Ten million steps are the most a run has unless somebody says otherwise, and a list of ten million values takes 160 MB.
- **Many small values.** Nobody can ask at each of a million little lists. If they fill the machine, the process ends as before.
- **How much is taken until then.** Without a ceiling `t = t + t` goes on as long as there is memory for the next one, and may take most of what the machine has left before it's told no. Who runs scripts beside others sets `CIG_MAX_ALLOC`, as cig-compile's suite does.
- **What compares or sums up a value without writing it.** `==` on two such lists goes through all of it. That takes no memory, and hours.

## What it costs

Nothing over ten everyday programs: **1.000 of the cycles** (each between 0.996 and 1.002). Two builds of `cig`, each trained as a release is and in five layouts, sixteen programs on the bytecode, five rounds in turns.

| programs that do nothing but make texts and lists | cycles, after ÷ before |
|---|---:|
| `csv.stringify` | 0.71 |
| `exhale`, texts with parts, `str` | 1.00 |
| `+`, `+=`, `replace` | 1.00 |
| `json.stringify` | 1.01 |
| `exhale` with a short list, line after line | 1.04 |
| `join`, `split`, `lines`, `flatten` | 1.04 |

The first form cost 1.03 over these six. It read the limit through a lock at each part of a text. Now the limit is one word, a list's items are asked about by the hundred, and CSV is written straight into the text, where each row had been a list of texts that were joined.

## Tests

- `tests/large_values.rs` has a table with every builtin of `cig --json language`. 45 lines make something longer in each turn, 31 want the text of the list above, and 13 read a million bytes from outside, each on both engines and under a ceiling of 300,000 bytes. All others stand in a list of those that can't make anything longer than what they're given. **A builtin that's in no table is a red test**, so a new one has to be thought about. Writing the table found four ways that a list by hand had missed: `repr` and `json.stringify` of a text full of quotes, `flatten`, and the subject of a pass.
- **Both engines stop at the same length.** A text or a list that gets a little longer each time lies where it is as long as there is room behind it. The bytecode went past the ceiling that way at first, and the tree-walker didn't. Ten such lines are held to one length.
- **A list that contains itself once has a text,** 512 levels of it, and may be as long as any other: the look counts by levels.
- cig-compile's suite gives every program a ceiling, and has a script that asks for too much in machine code, twelve ways.
