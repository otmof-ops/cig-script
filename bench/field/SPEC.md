# The field: what is compared, and how every number is made

This is what `field.py`, `measure.py`, `board.py` and `check_board.py` are written to (issue #388, sections 5 and 7). `measure.py` starts programs and writes rows. `board.py` makes `board.csv`, `BOARD.md` and `GAPS.md` from the rows. `check_board.py`, written apart from `board.py` and sharing no code with it, makes all three again; the board is right when the two agree **byte for byte**.

Part A says what is compared and why it is fair. Part B is exact: where a formula is given, the formula is the definition, and every number on the board is made with whole numbers only, so that two programs cannot differ in a last digit.

## Part A. What is compared

### A1. Sides, tiers and bars

A **side** is one table of `versions.toml` in one of its modes: a language, at one version, started one documented way (`luajit jit`, `luajit jit-off`, `rust lto-native`). A table's `tier` is `dynamic`, `compiled` or `reference`. cig's own sides are in `ours.toml` and have a `bar` instead:

| side | what a user types | bar | judged |
|---|---|---|---|
| `cig run` | `cig run FILE -- ARGS` | dynamic | every dimension |
| `cig compiled` | `cigcompile build FILE -o EXE`, then `EXE ARGS` | dynamic | the row "time, compiled" only |
| `cigar compiled` | `cigcompile build FILE.cigar -o EXE`, then `EXE ARGS` | compiled | every dimension |
| `cigar run` | `cigar run FILE -- ARGS` | compiled | shown, not judged |

**A cell** is one of cig's sides on one machine, one program and one dimension, held against **the best side of its bar's tier**: of every mode of every language of that tier with a reading for that machine, program and dimension, the one whose median is lowest. That is the choice fairest to the competitor: each runs at its defaults and at its documented best, and whichever came out better is the one compared. `reference` sides (Java, C#) are measured and shown, and nothing is judged against them.

### A2. Programs, suites and sets

A program belongs to a suite (`programs/<suite>/suite.toml`) and is started as `NAME SIZE [ROUNDS]`: one process, one job. It holds its result to the value the suite knows and prints one line, the same in every language. With ROUNDS it does the job that many times in one process, times each by its language's own clock, and writes `round N NANOSECONDS` lines to standard error after the last one.

Further folders (`--programs DIR`, each with a `suite.toml` of the same format) add programs and sides to the suite of the same name. A program that is only in such a folder is marked `+` on the board: it is not in the repository.

**The hold-out set** is the quarter of all programs named in `holdout.toml`, drawn before anything was measured (B7). Nothing is tuned on it. Every other program is the **tuning set**. The board shows both, and the bar is judged on both.

### A3. What "fair" is taken to mean

- **The same algorithm** in every language of a `same-code` suite, by the suite's own rules. A `best-each` suite takes each language's fastest accepted program instead; the two views are reported apart.
- **A side that has not printed the expected output at the measured size is never measured.** Its rows would be the time of a wrong program.
- **Nothing is subtracted** from any reading: not the launcher's share, not a start-up, not a warm-up. What the launcher itself adds is measured and printed beside the board (B2, `floor`), and stays in every reading, the same for every side.
- **Every loss is published.** A cell that cannot be judged says why; it is never left out.
- **One machine, one session.** Every reading a cell is judged on was taken in the same session on the same machine, in passes that mix all sides (B1).
- **No network** while anything is measured, and no time is ever sent anywhere.

### A4. What a first run, a second run and a warmed run are

- **First run:** the process from outside, in a home that has never seen the program. Every cache the language keeps (cig's tin, a bytecode or code cache, a compiler's cache of the run) is empty. The kernel's own cache of the install's files is not emptied: that needs root, and it would time the disk.
- **Second run:** the same command again in the home the first run left. For cig this is a process that starts on what the first one kept. Shown beside the first run, not judged, except in a start-up suite, where first and second are the issue's "cold" and "warm".
- **Warmed:** the rounds inside one process, in a fresh home, once they have settled (B4). A JIT that needs a second to be fast is judged at its settled speed, and the first run says what that second costs. cig is held to the same rule as every JIT: it compiles while it runs, in that one process.

### A5. What is not read yet

| dimension of the issue | state |
|---|---|
| allocations and garbage collection | no reading: each runtime counts its own way, in a start of its own. The board says `no reading` |
| compiling, for a JIT (cig-cherry inside `cig run`, V8, YJIT) | no reading from outside; the first run carries its cost. Ahead-of-time compilers are timed (B3) |
| start-up | read as the first and second run of a suite of kind `startup`; that suite is not written yet |
| energy, hardware counters | read where the machine allows (B2), `not readable` where it does not |
| compiling, against a side whose one wrapper holds every program of the suite | read, and not like for like: that side is built once, all programs in one binary, and its build is in the rows under the first program that needed it |

## Part B. The numbers

### B1. A session

`field.py measure` is one session on one machine. It writes one file of rows, `<field>/run/rows/<session>.jsonl`, appended to and never rewritten.

1. **Conditions, floor and known amount.** The launcher's own share (a program that only exits) and the memory reading held to a program that takes a known amount (B2): a session whose memory reading is not right stops here. Then one row of conditions: the machine's class (`--machine`, a class such as `x86-64 laptop`, never a name), its processor's model, kernel, the core every program is pinned to and why that one, the power profile, the clock source, whether addresses are randomized, every side's version, the seed, the passes and rounds asked for, and the sha256 of the four scripts.
2. **Build.** Every mode with a `build` builds each program `--builds` times (default 5) through the launcher. Each build is a row (`part = "build"`): wall time, peak memory, the built program's bytes.
3. **Check.** Every side starts every program once at the measured size, and once with `ROUNDS = 2`. Only a pair that printed the expected line, ended with status 0, wrote nothing else to standard error and gave two rounds is measured.
4. **Passes.** At least 11 (`--passes`; fewer only with `--dry`). In each pass every (side, program) pair is measured once, in an order shuffled by `random.Random(f"{seed}:{pass}")`. So a machine that warms up, or a neighbor that starts, falls on all sides alike. For one pair in one pass:
   - the runner looks at the machine (B6) and waits if it is busy or saving power;
   - **the place:** the program's path gets a folder whose name is 1 to 255 characters long, drawn anew (`<field>/run/place/<n>/<pad>/`): a built program is copied there, so its file lies in new pages of memory; a script's folder is linked there. Processes start with randomized addresses (the conditions row says whether the kernel does that), and a fresh home makes cig write its native code anew;
   - **first:** a fresh home, then `NAME SIZE`. One row, `reading = "first"`;
   - **second:** the same again in that home. One row, `reading = "second"`, with what the home now weighs (`home_bytes`);
   - **rounds:** a fresh home, then `NAME SIZE ROUNDS`. One row, `reading = "rounds"`, with every round's time (`rounds_ns`). A start that never settles (B4) is started again with twice the rounds, up to `--rounds-most`.

   **The look.** The first three passes (`--look`) take every pair, and every start of it. A slow interpreter's run at a size that is right for a compiler lasts half a minute, and no cell is judged against it. So after the look a side gets only the starts in which it could still be the best of its tier. For a program and a tier, a side is **out of the running** in a dimension when its smallest value of the look is more than twice the largest value of the side with the lowest median. It gets the `first` start while it's in the running for `first`, `peak` or `energy`, and the `rounds` start while it is for `warmed`. A side that's out of all four isn't started again for that program. `second` is read in the look only, except in a `startup` suite: it's shown, and gives what a run leaves on disk.
   - **cig's own sides are never out,** and `reference` sides, which nothing is judged against, get the look's passes and no more.
   - **It's fair to whoever could win:** a side that could be the best runs beside cig in every pass of the session. One that's out stays on the board with what the look read, and its `n` says so. Should such a side ever have the lowest median of a tier, its few readings make the cell `too few`, which is open and not won.
   - A resumed session finds out from its own rows who is out. The `look` row of each program says who goes on with what.
5. **Sizes.** One row a side, before the passes: the runtime's files and the whole install, in bytes.

`ROUNDS` is `--rounds` (default 30, at least 20) for a side whose first run took under `--budget / rounds` seconds (`--budget` is 20 s); a slower side gets `budget // first`, and never fewer than 10, or 5 in the look. The number asked is in the row.

### B2. The launcher and what it reads

Every measured program is started by `launch` (`launch.c`, built once by the machine's C compiler), which pins it to the core, gives it exactly the side's environment, sends its output to files and reports one line. `CIG_FIELD_UNDER` (a memory and time ceiling) goes in front of the launcher, outside its clock.

| value | unit | clock or source | subtracted |
|---|---|---|---|
| `wall_ns` | ns | `CLOCK_MONOTONIC`, read by the launcher just before `fork` and when `wait4` returns | nothing |
| `user_us`, `sys_us` | µs | `wait4`'s `rusage`: the process and every child it waited for | nothing |
| `peak_kb` | kB | `wait4`'s `ru_maxrss`: the largest resident set of the process or of any one child it waited for (the largest, not their sum) | nothing |
| `minor_faults`, `major_faults` | count | `rusage` | nothing |
| `instructions`, `cycles`, `cache_misses`, `branch_misses` | count | `perf_event_open` in the launcher, user space only, inherited by children, started at `exec` | nothing |
| `energy_uj` | µJ | the package's RAPL counter (`/sys/class/powercap/intel-rapl:0/energy_uj`) read by the launcher before `fork` and after `wait4`; the whole package, so it means something only on a quiet machine | nothing |
| `rounds_ns` | ns | the program's own clock, inside the process (B4) | nothing |
| `home_bytes`, `bytes` | bytes | the sum of `st_size` of every file, a file linked twice counted once | nothing |

Where the kernel does not let a normal user read counters (`perf_event_paranoid` above 2, a virtual machine without them) or RAPL (root only, or none), the row holds `null` and `"counters": "not readable"` or `"energy": "not readable"`, and the board prints `not readable`. Nothing is run as root.

**The floor.** A child's peak memory is at least what its parent held when it forked, so the launcher is small and static. `floor` rows are a program that only exits: its `wall_ns` and `peak_kb` are the launcher's share of every reading. They are printed under the board and subtracted from nothing.

**The known amount.** Before a session's first measured start, `known.c` takes 64 MB and 256 MB and writes to every page (`part = "known"`). The reading has to be the floor program's plus the amount, within 2%; otherwise the session stops: a memory reading that is not right is not written.

### B3. Dimensions

`n` is the number of passes (or builds) with a reading. Every value is a whole number.

| key | the issue's row | unit | one value a pass | judged by |
|---|---|---|---|---|
| `warmed` | time, warmed; for a `compiled` mode of cig: time, compiled | ns | the median of the settled rounds of the pass's `rounds` start (B4) | the gate |
| `first` | time, first run; start-up (cold) | ns | `wall_ns` of `first` | the gate |
| `second` | start-up (warm); elsewhere shown | ns | `wall_ns` of `second` | the gate in a `startup` suite; elsewhere shown |
| `peak` | peak memory | kB | `peak_kb` of `first` | the gate |
| `energy` | energy | µJ | `energy_uj` of `first` | the gate |
| `size_left` | size on disk: the tin and caches a run leaves | bytes | `home_bytes` of `second` | not larger |
| `size_runtime` | size on disk: the runtime | bytes | the side's `runtime` files (one value) | not larger |
| `size_install` | size on disk: the whole install | bytes | the side's install (one value) | not larger |
| `size_program` | (the built program) | bytes | `bytes` of a build | shown |
| `build_time` | compiling, time (ahead of time) | ns | `wall_ns` of a build | the gate |
| `build_peak` | compiling, memory (ahead of time) | kB | `peak_kb` of a build | the gate |
| `instructions`, `cycles`, `cache_misses`, `branch_misses`, `minor_faults`, `major_faults` | hardware counters, for teardowns | count | of `first` | shown |

`size_runtime` and `size_install` have no program: their program is `-`.

**Median** of `n` sorted whole numbers `v`: `v[n // 2]` when `n` is odd, `(v[n // 2 - 1] + v[n // 2]) // 2` when it is even. **p95:** `v[(95 * n + 99) // 100 - 1]` (nearest rank). The board prints both: a median alone hides the slow runs. With fewer than 21 values the p95 is the largest of them.

### B4. Settled (after Barrett, Bolz-Tereick, Killick, Mount and Tratt, 2017)

Warm-up does not end after a fixed number of rounds, and some programs never reach a steady state. So the rounds of every start are looked at, each start is put in one of four classes, and the class is on the board. `x[1..R]` are the rounds of one start, in nanoseconds.

1. **Smoothing:** `y[i]` is the median of `x[i-1], x[i], x[i+1]`; `y[1]` the median of the first three and `y[R]` of the last three. One slow round (a collection, an interrupt) is not a change.
2. **The tail** is the last `q = max(5, R // 4)` rounds. `m` is the median of the tail's `x`.
3. **The step** `g` is the largest power of ten that divides every `x`, and at most 1,000,000: a clock counts nanoseconds, microseconds or milliseconds. `d` is the median of `|x[i] - m|` over the tail.
4. **The band:** `t = max(m // 100, 3 * d, g)`. Round `i` agrees with the tail when `|y[i] - m| <= t`.
5. **Settled from** `k`: the smallest `k` such that every round from `k` to `R` agrees.
6. **The class:**
   - `k = 1`: **flat**;
   - `k > R - q + 1` (a round inside the tail disagrees with the tail's own median): **never settled**;
   - otherwise, with `h` the median of `y[1..k-1]`: **warm-up** when `h > m`, **slowdown** when `h < m`, flat when equal.
7. **The value** of the start is the median of `x[k..R]`. For a start that never settled it is the median of the last `R // 2` rounds.
8. **Coarse:** when `100 * g > value` or the value is 0, the clock's step is more than the margin of 1%, and the value is not judged (`coarse clock`).

A start that never settles is started again with twice the rounds (`--rounds-most`, default four times `--rounds`). If the longest start never settles either, its value stands, the cell is judged on it, and the board marks the cell `~` and lists it in `GAPS.md`: hiding it would hide a loss or a win. A slowdown is judged at its settled speed and marked `v`.

Barrett and others find the changes with a changepoint analysis over 2,000 rounds of 30 processes. This rule is cut to what a board of this size can run (tens of rounds, 11 or more processes): it keeps their three points, that the end of warm-up is found and not assumed, that every start is classed and the classes published, and that a value comes from many processes.

The clocks inside: JavaScript `process.hrtime.bigint`, Python `time.perf_counter_ns`, Ruby `Process.clock_gettime(CLOCK_MONOTONIC)`, LuaJIT `clock_gettime(CLOCK_MONOTONIC)` through its `ffi`, Java `System.nanoTime`, C# `Stopwatch`, C++ `steady_clock`, Go `time.Now` (its monotonic part), Zig's and Rust's `Instant`, PHP `hrtime`, Julia `time_ns`, CigScript and CigarScript `time.mono_ns`. One is not a monotonic wall clock: **Lua 5.4 and 5.5** have only `os.clock` (the process's processor time, in microseconds), so what another process takes from them isn't in their rounds.

### B5. Level, ahead and behind: the gate

The issue's words: level is "not slower by `cig bench`'s Mann-Whitney gate with a 1% margin", "the same bar the chooser uses (decision 0012)". The chooser's test is the one taken (`src/ranks.rs`, `second_is_larger`): by ranks, exact, one-sided.

For two lists of whole numbers `A` (n values) and `B` (m values):

- `pairs2 = 2 * (pairs (a, b) with b > a) + (pairs with b = a)`, and `u = pairs2 // 2` (an odd half is dropped, which makes the chance larger, never smaller).
- `orders(n, m)[k]` is the number of orders of n and m values with exactly k pairs `b > a`; all `C(n + m, n)` orders are as likely as each other when the two sides are the same.
- **`chance(A, B)`** = `sum(orders[k] for k >= u) / C(n + m, n)`: how likely B comes out at least this much the larger when the sides are the same.

With `C` cig's values and `B` the best side's:

- **behind** when `chance([101 * b for b in B], [100 * c for c in C]) < 0.005` and `median(C) > median(B)`: cig is larger than a best side 1% dearer than it was;
- **ahead** when `chance(C, B) < 0.005`: the best side is the larger, with no margin;
- **level** otherwise.

0.005 a side is `cig bench`'s two-sided 0.01. The chooser asks 5% for "faster", because there it only keeps what is in place; a board that says "ahead" in public asks the same 0.5% both ways. A chance is compared as `200 * tail < total`, in whole numbers.

A cell needs `--least` values on each side: 11, and 5 in a dry run and for the two build dimensions (a program is built `--builds` times, 5 by default). 5 is the fewest with which the test can reach 0.5%, and then only when no value of one side lies among the other's. With fewer the verdict is `too few`.

**Not larger** (sizes): **ahead** when cig's median is smaller, **level** when equal, **behind** when larger. No margin.

**The ratio** is cig's median over the best side's, to three places, rounded half up: `(2000 * c + b) // (2 * b)` thousandths. A chance is printed to six places the same way.

The verdicts a cell can have: `ahead`, `level`, `behind`; `shown` (not judged by A1 or B3); `alone` (no side of the tier has a reading); `too few` (cig's side, or the best side: a side with three readings can be the best, and the cell then stays open); `coarse clock`; `not readable`; `no reading` (cig's side has none: it failed its check, or the dimension is not read).

**Every machine counts.** `BOARD.md` ends with one line a cell over all machines: closed only where it is level or ahead on each.

### B6. Busy, saving power, and the wait

Before each pair of a pass the runner looks:

- **the power profile** (`/sys/firmware/acpi/platform_profile`, or none): `low-power` or `power-saver` is saving power;
- **busy:** over 100 ms, from `/proc/stat`, the share of time the machine's processors did not idle, times their number: more than 0.5 of one processor, or the pinned core itself more than 5% busy, is busy.

On either it says so, waits 15 s and looks again, for `--wait-most` seconds at most (default 3600); then the session ends with status 3 and what it has. `--dry` does not wait: it measures anyway, writes `"dry": true` and the reason into every row, and a board made from one dry row says **dry run, times mean nothing** in its first line.

Every row carries `profile`, `load` (the 1-minute load average), `busy` (the look's figure), `core`, `clock`, `clocksource` and `at` (UTC).

**The core** is the last of the machine's performance cores: `/sys/devices/cpu_core/cpus` where the kernel names them, else the processors with the largest `cpu_capacity`, else all. Its kind is written into the conditions row and every row.

**No network:** `--no-network` starts the whole session once inside one network namespace (never one a program), and the session then refuses to measure if it finds any interface but `lo`. Rows say `"network": "none"` or `"open"`.

### B7. The hold-out draw

`holdout.toml` holds a seed and a list of draws. A draw is made over the names (`suite/program`) that are in no earlier draw, sorted:

- `rng = random.Random(f"{seed}:{number}")`, the draw's number starting at 1;
- each name, in sorted order, is given `rng.random()`;
- with `N` every name drawn so far, this draw's among them, and `H` the names already held out, the `(N + 2) // 4 - H` names with the smallest numbers are held out.

So the hold-out set is a quarter of all programs after every draw, and a program added later joins by the same rule and seed without moving any program drawn before. `field.py holdout` makes every draw again from the file's own seed and names and refuses a file that does not agree; `field.py holdout --draw` adds a draw for names that are in none. Only `random()` is used: Python promises the same sequence for it in every version.

### B8. The three files

`board.csv`: one row for every machine, program, side and dimension with a reading, sorted by those four. Columns: `machine, suite, program, set, where, dimension, unit, language, mode, tier, version, n, median, p95, classes, judged, best_language, best_mode, best_median, ratio, chance_behind, chance_ahead, verdict, rounds, date, dry`. `set` is `tuning` or `holdout`; `where` is `repository` or `extra`; `classes` counts the starts by class (`9 flat, 2 warm-up`); the columns from `best_language` on are filled for cig's sides only; `date` is the UTC day of the newest row used.

`BOARD.md`: for each machine class and each of cig's judged sides, one table: a line a program, a column a dimension, each cell `ratio best-side verdict`. Then the counts for the tuning set and for the hold-out set, the sides shown and not judged, the conditions, and the line a cell over all machines.

`GAPS.md`: every cell that is behind, the largest ratio first; then every cell that could not be judged, with its reason; then every cell with a start that never settled. `gaps.toml`, kept by hand, gives a cell its note and its `at the edge` mark (the six tests of the issue).

When several sessions of one machine class are given, each program is taken whole from the newest session that timed it (a session's age is its first row's time), builds and all, so a cell never holds one session against another. The sizes without a program are the newest measuring session's.
