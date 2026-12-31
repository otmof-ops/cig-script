# The field

Every language cig is held against (issue #388), fetched at a pinned version, checked, installed as a normal user, started on the same programs and put on one board. `SPEC.md` says what is compared, why it is fair, and how every number is made. The board is `docs/field/BOARD.md`, its gaps `docs/field/GAPS.md`, every number `data/field/board.csv`.

| file | what it is |
|---|---|
| `field.py` | the one command; each step can be asked for alone |
| `versions.toml` | the field: one table a side of the board, with its version, address, sha256, signature, build and modes |
| `ours.toml` | cig's own sides, in the same format; nothing in it is fetched |
| `asks/hot.cig` | what cig is asked with whether its machine code comes while a script runs (`SPEC.md`, A6) |
| `programs/<suite>/suite.toml` | a suite: its fetched source, its programs, their sizes and expected output, and where each language's version lies |
| `holdout.toml` | the programs that tune nothing: the seed, every draw, and which sets are spent because they were worked on |
| `measure.py` | checks and measures; writes rows |
| `launch.c`, `floor.c`, `known.c` | what starts every measured program, the program that measures the launcher itself, and the one that takes a known amount of memory |
| `board.py` | the three files of the board from the rows |
| `check_board.py` | the three files again, without a line of `board.py`; the two have to agree byte for byte |
| `limits.py` | a page from the rows of `field.py limits`: what every side does with the same memory |
| `settled.py` | a page from the rows of long starts: is a side as fast after a board's rounds as it ever gets? (`SPEC.md`, B10) |
| `gaps.toml` | optional, kept by hand: a note for a cell of `GAPS.md`, and its `at the edge` mark |
| `test_field.py` | the tests: no network, a minute |
| `THIRD-PARTY.md` | what is fetched and what was ported, from where, under which licence |

## The one command

It needs Linux on x86-64 or aarch64, Python 3.11 or newer and a C compiler; each language's own needs are in its table (`needs`), and a language whose needs the machine lacks is left out with the reason. Nothing is installed as root and nothing is written outside the field's folder.

```sh
python3 bench/field/field.py --field /path/to/field --ours /path/to/bin all --machine "x86-64 laptop"
```

`--ours` is the folder with the cig that is measured: `cig`, `cig-cherry`, `cigcompile`, `cig-runtime`, `cigar`, all of one build (cig-compile pins the cig and the cigar it works with), and, if you like, a file `commits` that says which. `--machine` is the machine's class, never its name. `all` is these, in this order, and each can be run alone:

| step | what it does |
|---|---|
| `fetch [LANGUAGE...]` | downloads into `get/` by sha256, and the suites' sources; runs nothing |
| `verify`, `build` | the sum, the signature where the project signs, then the install into `lang/` |
| `modes` | every side with its command, and a hello of each |
| `check` | every program of every side, once at the size and once with two rounds, against the suite's expected output |
| `measure` | the conditions, the builds, the check again, then the passes; rows into `<field>/run/rows/<session>.jsonl` |
| `board` | `board.csv`, `BOARD.md`, `GAPS.md` from the rows; then `check_board.py` makes them again and the two are compared |
| `limits` | whole first runs under the same memory limit for every side (`SPEC.md`, B9); its rows make a page of their own: `limits.py ROWS`. Not part of `all` |
| `programs` | names every program |
| `holdout` | makes every draw of `holdout.toml` again and refuses a file that does not agree; `--draw` draws new programs, `--spent WHY` marks a set as worked on |

Languages are named after the command (`measure cig cigar luajit`), programs with `--only nbody,json`. The field's folder is `--field`, `CIG_FIELD`, or `$XDG_CACHE_HOME/cig-field`; the whole field is about 8 GB. `CIG_FIELD_UNDER` is a command put in front of every start, for a memory and time ceiling.

## Measuring

`measure` refuses fewer than 11 passes, and it measures nothing while the machine is busy or saving power: it says so and waits (`--wait-most` seconds, then it ends with status 3 and the rows it has). Every start gets all of the machine's performance cores (`--cores one` asks about one, in a machine class of its own), which are written into every row with the power profile, the load and the clock.

**The first three passes look at everybody** (`--look`). After them a side gets only the starts in which it could still be the best of its tier: a slow interpreter's rounds take most of a session's time, and no cell is judged against them. The session says who goes on with what, and the rules are in `SPEC.md` (B1).

`--no-network` starts the whole session inside one network namespace, made once, by `unshare --user --map-user=UID --map-group=GID --net` (or by the command in `CIG_FIELD_NO_NETWORK`), and then refuses to measure where it still sees an interface other than `lo`. `--no-network --print` only prints the command. Fetch and build first: nothing can be downloaded inside.

A session can be taken up again: `--session NAME` with an old name appends, and its passes go on after the last finished one. A board takes each program from the newest session that timed it.

**A dry run** (`--dry`) measures although the machine is busy or saving power, with as few passes as asked. Every row is marked, and a board with one marked row says "Dry run, times mean nothing" in its first line. It shows that every part still runs and that the two board scripts still agree:

```sh
python3 bench/field/field.py --field F --ours B all cig cigar luajit cpp-gcc --only nbody,json,bounce \
    --size small --dry --passes 5 --rounds 20 --builds 2 --machine "x86-64 laptop" --out /tmp/dry-board
```

`--out DIR` is where `data/field/` and `docs/field/` are written; without it they are the repository's. Rows never go into the repository.

## Adding a language

Give it a table in `versions.toml` (the head of that file names every key): the version, the release's address and sha256 for each architecture, how it is signed, its build with every need, and one `[[TABLE.mode]]` for its defaults and one for the way its own documents call the fastest, each with the page that says so in `doc`. `field.py build TABLE`, then `field.py modes TABLE` has to print `ok` for every mode. Then name its programs in each suite's `where`.

## Adding a program

Write it for every language of the suite by the suite's rules, started as `NAME SIZE [ROUNDS]` (`SPEC.md`, A2), and give it a `[[program]]` in the suite's `suite.toml`: `small`, `full`, the expected output and its licence, and one `where` entry a language (`ours:PATH` for a file in this folder, `fetched:PATH` for one in the suite's fetched source, started through the language's wrapper in `[side.LANGUAGE]`). Then `field.py holdout --draw`: the new program is drawn by the file's seed, in a draw of its own, and no earlier program moves. `measure` refuses to start while a program is in no draw.

**Programs that cannot lie in this repository** go in a folder of their own with a `suite.toml` of the same format, given as `--programs DIR` (repeatable). Its programs and `where` entries join the suite of the same name; a program that is only there is marked `+` on the board.

## On GitHub's machines

`.github/workflows/field.yml` runs by hand (`workflow_dispatch`) on the x86-64 and the aarch64 runner. One job a machine builds cig's tools from cig-compile's `main` and what that pins, and installs the field. Then a job for each program on each machine checks it and measures every side of it with `--no-network`: the board takes a program whole from one session, so one job, on one runner, is what it needs. A last job makes one board from every row. The board, the gaps and the rows are the run's artifacts; nothing is committed.

With `limits` (`16,32,64,128,256,512`) the same jobs run `field.py limits` instead, and the last one makes a page about memory. With `rounds` 2000 and `budget` 600 the page `SETTLED.md` says how many rounds a board needs.

## Tests

```sh
python3 bench/field/test_field.py
```

No network, under a minute: `field.py`'s refusals (a wrong sum, a wrong signature, a key that is not the pinned one, a missing need, an unknown language, a download taken up again from a local server), the hold-out draw, the settled rounds, the rank test held to a count of every order, and the board made by both scripts from rows written for the test, with faults planted in each.
