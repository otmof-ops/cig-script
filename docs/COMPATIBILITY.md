# Compatibility: what 1.x may change about a script that ran yesterday

<!-- SPDX-License-Identifier: CC-BY-4.0 -->

A script without a pin runs on whatever cig is installed. This page says what
that script can count on when cig is updated within 1.x, what a release is
allowed to change and where its notes say so, the ways out when a release
changes something for you anyway, and the test every release passes before it
is published. It is about scripts. The library the family's other products
build against has a promise of its own
([cig-script #257](https://github.com/otmof-ops/cig-script/issues/257)); the
two are written to agree: within 1.x, additions only.

## The promise

**Within 1.x, a script that ran without error on 1.N runs on every later 1.x
with:**

- **the same output**: every byte it exhales on standard output, and its exit
  status (`0` ok, `1` the script failed, `2` it did not parse or check, `3` a
  usage or environment problem);
- **the same burns, in the same order, with the same plan**: what
  `cig run --dry-run` prints as the plan, line for line; the files the run
  leaves; the count of burns in its record;
- **the same journal meaning**: every line of its journal says the same op on
  the same path with the same before-state, so `cig unburn` on a newer cig
  puts back a run an older cig made;
- **the same error codes for the same mistakes**: a script that stops, stops
  with the same code, of the same kind (`runtime`, `type`, `burn`, ...), at
  the same line and column. A code never changes meaning and a retired code
  is never reused ([ERRORS.md](ERRORS.md)).

"The same" is read from outside the script, on one machine: the two runs are
of the same file, in the same folder, with the same arguments and
environment. It is what `tests/release_corpus.rs` compares, part by part
(below).

### What "the same" does not cover

| not covered | what holds instead |
|---|---|
| time and memory | a release may be faster or slower, and use more or less memory, within the benchmark gates ([BENCH.md](BENCH.md)) |
| the wording of a message | the words after `error[E502 runtime]:`, a `= hint:` and a `= note:` line may change; the code, the kind, the file, the line and the column stay |
| a run's id, its times, its hash chain | each run has its own |
| the engine a run chose | the tree-walker or the VM runs a script as cig sees fit, and `cig runs <id>` says which; the two are held to each other by `tests/engines.rs` |
| `cig __...` commands and `CIG_INTERNAL_*` variables | they are cig's own, for its tests and for the family's tools, and change without notice |
| the tin's private files | the modules, the native code, the marks and the indexes under `~/.cigscript` are laid out as cig sees fit. A run's record and its journal stay readable, by the rule of the formats below |
| what the script reads from outside | the clock, the environment, other files, another program's output, `cig.version()`, `cig.run_id()` |
| a run in which cig itself crashed | exit `70`, or an abort, is a defect of cig and never a behaviour to keep |
| cig's other commands | this page is about a script's run: `cig run`, `--dry-run`, `cig check`, `cig light`. What `cig runs`, `cig tin` or `cig bench` print, and every `--json`, is not in it |

### Where the promise needs more words

**A script that reads the wording.** Inside `ashtray err`, a script has
`err.message`, `err.kind` and `err.line`. The kind and the line hold. The
message of an error cig raised is wording: a script that prints it, or
compares it with a text, has output that follows the wording, and a release
that words a message better changes that output. The release notes name such
a change under "Messages". A caught error does not carry its code today, so
`err.kind` is what a script can tell errors apart by and still be held. The
message of an error the script raised itself (`cough "out of stock"`, `E600`)
is the script's own text, and is held as output is.

**A script that stopped.** The first sentence is about scripts that ran
without error. A script that stops is held by the last bullet: the same
code, kind and place. One kind of stop may go away: a script that stopped
because cig did not have a name it calls (`E301`, `E307`, `E404`) runs on the
release that adds the name.

**A script at a limit.** The step budget (`E515`, ten million steps unless
`--max-steps` or `CIG_MAX_STEPS` says otherwise), the allocation ceiling
(`E514`) and the call depth are limits on a run. A script that stops at one
is a script that stopped: the code stays. How much work a step is, is cig's
own, under one rule that follows from the table below: a script that ran
inside a limit still does. So a release may raise a limit, or count the same
work in fewer steps, and a script a limit stopped may then get further; no
release lowers one or counts more.

**A warning.** A release may add a warning. It is printed on standard error
before the run and changes nothing else of it. `cig check --deny-warnings`
fails on any warning, a new one included: that is what the flag asks for.

**The formats.** A run's record (`run.json`, format 1) and its journal
(`journal.jsonl`, format 3) carry a format number. A newer cig reads every
older format and puts such a run back itself. A newer cig may add a field to
either; a field's meaning never changes. When an older cig could not safely
read what a newer one writes, the number rises: the older cig then refuses
the run by its number (`E808`) and hands the `unburn` to the cig that wrote
it, from the humidor. A journal says 4 further down, on a line of its own, if
it keeps a state map as rows, which cig 1.26.0 and older can't read: one that
nests more than 100 levels, or that holds the same large parts many times.

## What a release may change

Each change a release makes to what a script sees is listed in its notes
under the heading the table gives. The CHANGELOG's introduction lists the
headings, and from 1.26.0 on a released section uses no other
(`tests/docs.rs`).

| change | allowed | heading in the release notes |
|---|---|---|
| a fix, where cig did something else than its documents said | yes, with what cig did before described | "Fixes that change what a script did" |
| a new function, method, statement, option or command | yes | "Added" |
| a new warning | yes | "Deprecated" for a deprecation, "Added" for any other |
| a new error for a script that ran before | **only** where the old run was unsafe (a burn outside its pack, a journal that could not be undone), and named as a security fix | "Now refused" |
| speed, memory and start-up | yes, in either direction within the gates | "Performance" |
| the wording of a message | yes; the code and the kind of no stay | "Messages" |
| removing anything a script uses | **no**. It is deprecated with a warning for at least two minor releases, and then keeps working until 2.0 | "Deprecated", from the release that starts the warning |

A release also has entries no script can see: a crash fixed, a command of
cig's own, a build ("Fixed"), and tests, tools and what the family builds
against ("Internal").

Nothing is deprecated today, so there is no such warning and no
"Deprecated" entry yet. The warning itself is still to be built
([#348](https://github.com/otmof-ops/cig-script/issues/348) asks that it name
the release it started in and what to write instead).

## The ways out

When a release changes something for a script anyway, by a listed fix or by
a defect, the script does not have to change that day.

- **The pin.** `# cig 1.25` in the lines before a script's first statement
  (or a `.cig-version` file beside it or above it) makes every newer cig hand
  the run to a cig of that version. `cig pin <file> --to 1.25` writes it.
  `# cig 1.25` is any 1.25.x, `# cig 1.25.0` exactly that one,
  `# cig >=1.25.0` that or newer within 1.x; a pin never crosses a major
  version ([LANGUAGE.md](LANGUAGE.md#the-pin)).
- **The humidor.** `~/.cigscript/humidor/` keeps every other version of cig
  a pin or a journal has needed. A version that is not there is fetched from
  the releases and checked against its published sha256 before it runs
  anything; `cig versions add 1.25.0` stocks one ahead of time. With no
  network and nothing on the shelf, a pinned script is refused (`E807`),
  never run on another version.
- **The trial.** A script's last good version is the cig that made the
  newest run of that exact file which went through. When the installed cig
  is newer and that version is in the humidor, `cig run` dry-runs the script
  on both first and compares the plans op by op. On a difference, the
  version the script was proved on runs it, and the difference is printed
  (`cig config trial` chooses `auto`, `always` or `never`).
- **Old runs.** A run made by an older cig is put back by the installed cig:
  it reads every older format. A run whose record or journal is of a newer
  format than the installed cig reads is handed to the cig that wrote it,
  from the humidor, or refused with the command that fetches that cig
  (`E808`).

**What the pin knows, and where it is careful.** `cig pin <file>` without
`--to` writes the lowest version that has everything the script uses, and
`cig check` warns (`E309`) when a pinned script uses something newer than its
pin. Both read a table of what arrived when: every builtin, function and
method of the library, every statement and clause added since 1.0.0, and every
option of a hop, the box's own among them. Tests hold the table to the library
and to the options a hop accepts.

Two things it cannot read from the text. An option counts where the options
are written out in the call; a map of options handed over in a variable says
nothing. And a method is known by its name alone: `xs.repeat(2)` is
`list.repeat` (1.26.0) on a list, `string.repeat` (1.0.0) on a string, and the
script's own function on a map that holds one called `repeat`. Where the
receiver is not a literal, `cig pin` counts the newest method of that name,
because a pin that is too high is safe and one that is too low is not.
`cig check` holds the pin to the oldest and says both readings, or nothing
where the script's own text gives a map a key or a field of that name.

## The test that holds the promise

`tests/release_corpus.rs` runs a corpus of scripts on two cigs, the release
before and the one being made, and holds the two to the same. `release.yml`
runs it before anything is published: the job fetches the release before
(the newest published release below the tag that `YANKED` does not name),
checks its Linux asset against the sha256 published beside it, builds the
tagged commit and runs the corpus on both. No asset is uploaded when it
fails.

**The corpus** is the repository's own scripts today, 159 of them: its 112
`.cig` files (the examples, the benchmark programs, the scripts of the
tests) and the 47 burn programs of `tests/lower/burns.rs`, which are every
way into, through and out of a burn. None is left out. The
family's scripts (cigo's tasks, the installer's) and scripts users
contribute are not in it yet. `CIG_CORPUS_EXTRA=<folder>` adds every `.cig`
under a folder, which is also how to hold a release to your own scripts
before you update:

```
CIG_CORPUS_AGAINST=/path/to/the/cig/you/run \
CIG_CORPUS_EXTRA=/path/to/your/scripts \
  cargo test --release --test release_corpus -- --nocapture
```

**How a script runs.** On each cig: as a dry run; as a real run in a fresh
folder; and as a real run three times in one tin, because a cig may treat a
script it has seen before differently (1.26.0 runs it on the VM from its
third run, and the cig after it runs a short script there from its first).
No engine is named on either side: what a user gets.

**What is compared**, part by part:

| part | what it is |
|---|---|
| `exit` | the exit status |
| `output` | standard output, byte for byte |
| `said` | standard error: a dry run's plan, what a rollback put back, how many ops a run burned, and each diagnostic's code, kind and position |
| `files` | the files in the run's folder, each with its length and SHA-256 |
| `record` | the run's record: mode, status, diagnostic, burns, irreversible, rolled_back, args |
| `journal` | the run's journal, line for line, burns in their order |

Taken out of every part: the run's folder and its tin's, the run's id, and
in the journal each line's time, its place in the hash chain and where a
before-state was kept (that one was kept still counts).

**What is no difference.** Two things, and the test knows each without
reading a message.

- *The wording of a message.* A diagnostic is printed as

  ```text
  error[E502 runtime]: division by zero
    --> s.cig:3:12
    |
  3 |   roll x = 1 / 0
    |            ^^^^^
    = hint: ...
    = explain: cig explain E502
  ```

  and is held by its first line up to the colon (the code and the kind),
  the `-->` line (file, line and column), the quoted line with its
  underline, and the `explain` line. The message after the colon, a
  `= hint:` line and a `= note:` line are left out; in the record, so are
  the diagnostic's `message` and `hint` and the record's `error`, which is
  the message again. A message the script wrote (`E600`) stays. The list of
  what is left out is one table in `tests/corpus_run/mod.rs`, each name with
  its reason; no field of a record or a journal is on it today.
- *A script that needs a newer cig than the release before.* Either this
  build says so (`cig check --json` gives the lowest version that has what
  the script uses, as far as the table above knows), or the release before
  stopped with a code that says it does not have a name (`E301`, `E307`,
  `E404`) on a line that calls something this build's library has and the
  other's does not (`cig language --json` on both), and this build did not
  stop there. Such a script is printed with the name. What it exhaled
  before the release before stopped is still held, and the rest of that
  run is not compared.

**What is meant has a row.** Every other difference fails the release unless
`tests/release_corpus.toml` has a row for it: the script, the part that
differs, the CHANGELOG entry or the issue that made it, the heading of the
release notes it is under (one of "Fixes that change what a script did",
"Now refused", "Deprecated", "Messages"), and the release it is for. A row
that matches nothing is printed, and fails once that release is the one
compared with: the list holds the differences of one release, not a history.

**What it found for 1.26.0.** Run against 1.25.0 on 2026-12-22, on `main`
at `97ad202`: 159 scripts,
795 runs compared, no difference, and no row in the list. Ten scripts were
compared only up to where 1.25.0 stopped, because they call one of the six
methods 1.26.0 adds
(`list.count`, `list.counts`, `list.extend`, `list.repeat`, `map.inc`,
`string.count`), which 1.25.0 stops on with `E404`. On this build the VM ran
the third of three runs of 151 of the scripts, where 1.25.0 ran every run on
the tree-walker: the new default engine is what was held to the old one.

**What the test cannot see.** It runs on Linux on x86-64, against one
release back, and a script runs with no arguments: three of the examples
take some, and stop at the usage line they print without them. A script that
puts the clock or the environment into what it prints differs from run to
run on one cig. The corpus was run with the same cig on both sides and shows
no such script; one added through `CIG_CORPUS_EXTRA` is found the same way.
Time and memory are measured elsewhere ([BENCH.md](BENCH.md)).

## What would justify a 2.0 (a proposal, the owner's to confirm)

*Nothing above depends on this section. It follows from the table, and it is
the owner's to confirm or to rewrite.*

The table above leaves three things no 1.x release may do: take away
something a script uses, change what a script means where cig and its
documents agreed, and refuse a script that ran safely. A 2.0 is the release
that does one of them, and it is justified only when that one thing is
worth more than every script that has to change for it: a deprecated form
whose warning has been out for two minor releases and whose keeping holds
back the language or the kernel, or a rule of the burn model that has to
tighten for every script and cannot be asked for by a pin. Speed, new
features and a new engine never justify one, because the table already lets
1.x have them. A 2.0 keeps the ways out: a script pinned to `1` runs on the
newest 1.x from the humidor, a run journaled by 1.x is still put back, and
the corpus is run across the boundary with every difference it finds
written into the migration notes. Until such a release is planned there is
none, and 1.x has no end date.
