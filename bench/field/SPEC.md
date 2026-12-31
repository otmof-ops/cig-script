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

**Who isn't built isn't judged on building.** The dimensions of compiling count only for a side that has a build step.

**A cell** is one of cig's sides on one machine, one program and one dimension, held against **the best side of its bar's tier**: of every mode of every language of that tier with a reading for that machine, program and dimension, the one whose median is lowest. That is the choice fairest to the competitor: each runs at its defaults and at its documented best, and whichever came out better is the one compared.

**A board is about somebody.** By itself it's about the sides of those who make this tool, cig's, and all that this page says of "cig's sides" is said of whoever the board is about. `field.py board --about SIDE` makes the same three files about any other side, from the same rows: `node` with all its modes, or `"node jit"`, and `--about` several times for several of them. Its bar is its own tier, every dimension is judged, and cig's sides stand in that tier as rivals like any other. No number that was measured changes, and none is measured anew. The board's first lines say whom it's about and whose tool it is.

**Beside the bar.** CigarScript's bar is the compiled tier. It's held against the `reference` sides as well (Java and C#: managed, typed, compiled while they run), by the same rules and in as many passes. They're no part of the bar: a loss to them closes or opens no cell. It's published like any other all the same, in a table of its own and in `GAPS.md`.

**Every side at its best, by one rule.** A side has a mode at its defaults, and one with everything its own documents, or the suite's own build, name for speed. What that leaves out is left out for all, or said here:

| side | what its best mode says | what it still lacks, and why |
|---|---|---|
| C and C++, by GCC and by clang | `-O3`, link-time optimization, this very processor | GCC is the machine's own, and named on the board, where every other side is pinned |
| Rust | `opt-level=3`, link-time optimization over everything, one unit, this very processor | |
| Go | processors from about 2015 on (`GOAMD64=v3`, `GOARM64=v8.2`) | it has no way to say "this one" |
| Zig | `-Ofast`, and this very processor, its default | |
| Java | the collector for throughput | an archive of an earlier run's classes and code (`-XX:AOTCache`): it's made from a run |
| C# | Release, tiered compilation with its profile | the ahead-of-time compiler: the SDK would fetch it unpinned |
| Node.js | a young generation of 64 MB halves | |
| Bun, LuaJIT, PyPy, Ruby, PHP | the JIT, with what their documents say | |
| Julia | `-O3` | a program compiled ahead of time: that takes a package beside the release |
| CPython | its own optimized build, and one with the JIT | the interpreter with tail calls, which takes clang |
| CigScript, CigarScript | as they ship: machine code for any x86-64 or ARM processor, this one's own instructions unused | |

**Nobody gets a profile of the run they're judged on.** GCC, clang, Rust, Go and CigarScript could all be built from one, and Java started from an archive. It would come from the very job that's timed, so no ahead-of-time side has it, ours like the others. What a JIT learns while it runs is its own doing, and its time is counted.

### A2. Programs, suites and sets

A program belongs to a suite (`programs/<suite>/suite.toml`) and is started as `NAME SIZE [ROUNDS]`: one process, one job. It holds its result to the value the suite knows and prints one line, the same in every language. With ROUNDS it does the job that many times in one process, times each by its language's own clock, and writes `round N NANOSECONDS` lines to standard error after the last one.

Further folders (`--programs DIR`, each with a `suite.toml` of the same format) add programs and sides to the suite of the same name. A program that is only in such a folder is marked `+` on the board: it is not in the repository.

**Suites of the kind `same-code`** have the same algorithm in every language:

- **`awfy`**, Are We Fast Yet: objects, lists, closures and arithmetic, in a subset that all languages share, by its authors' design. No text, no error, no sorting, no library.

**A suite of the kind `startup`** has programs that are over before anything repeats. What's read is the whole process, and the first and the second run are judged (A4).

**A suite of the kind `whole`** has programs that read files, folders and standard input, and write some. Nothing in `awfy` does. They're judged on whole runs, too.

For such a suite:

- **Its files are made once a session** by its own script (`made` in `suite.toml`), from a fixed seed, and the row `files` has their sum. They lie in memory (`/dev/shm`) where the machine has that, since what a disk does is no language's; the row says which.
- **What a program has to say is reckoned by that script,** from what went into the files. What a program writes is held to its value after every start: JSON may be spelled another way, and has to say the same.
- **The folder for what's written is empty before every start,** so everybody makes a new file, and nobody finds the last run's.
- **What a side tells its user beside the output** is written down (`[side.SOURCE.tells]`), and nothing else may stand on standard error. cig says what a run burned and how to undo it.
- **What the harness wrote is on the disk before a clock starts.** Between two starts it removes a home and makes another. The first program that has the disk confirm a write would pay for that, and only one side here has it do so.
- **Nobody is given back what a promise costs.** cig copies a file before it writes over it, and keeps a journal that the disk has confirmed before each effect, so that a run can be undone even after a power cut. That's in its time.

A suite whose programs were looked into while they were written says so (`seen`, and why). None of it can be held out then, and `holdout.toml` refuses it.

**The hold-out set** is what `holdout.toml` names: programs drawn by lot, on which nothing is tuned (B7). Every other program is the **tuning set**. The board shows both, and the bar is judged on both.

Once somebody has worked on a program that was held out, it proves nothing any more, whatever was meant. The set is then marked as **spent**, with the day and the reason; its programs count as tuning set, the board says so before its first table, and until new programs are drawn it says that there is no hold-out set. The first one, of 26 December 2026, is spent.

### A3. What "fair" is taken to mean

- **The same algorithm** in every language of a `same-code` suite, by the suite's own rules. A `best-each` suite takes each language's fastest accepted program instead; the two views are reported apart.
- **A side that has not printed the expected output at the measured size is never measured.** Its rows would be the time of a wrong program.
- **Nothing is subtracted** from any reading: not the launcher's share, not a start-up, not a warm-up. What the launcher itself adds is measured and printed beside the board (B2, `floor`), and stays in every reading, the same for every side.
- **Every loss is published.** A cell that cannot be judged says why; it is never left out.
- **One machine, one session.** Every reading a cell is judged on was taken in the same session on the same machine, in passes that mix all sides (B1).
- **No network** while anything is measured, and no time is ever sent anywhere.

### A4. What a first run, a second run and a warmed run are

- **First run:** the process from outside, in a home that has never seen the program. Every cache the language keeps (cig's tin, a bytecode or code cache, a compiler's cache of the run) is empty. The kernel's own cache of the install's files is not emptied: that needs root, and it would time the disk.
- **First run of a short job:** the same with a tenth of the work (`short` in `suite.toml`), judged by itself. At its full size a program takes the fastest languages some 20 ms, long enough that a runtime's best code comes in time for most of it. A tenth of that may be over before anybody has compiled a line. Whoever runs scripts at a prompt meets the one, whoever runs jobs the other, and whoever chooses the size chooses who looks good. So the board has both. The size is a tenth for every program, or the nearest one for which its own check knows the result, so it can't be chosen for a side. The board says what it is.
- **First run into a pipe:** the same as the first run, with a reader at the other end of its standard output (`piped` in `suite.toml`, for a program that prints thousands of lines). Everywhere else standard output is a file. Several languages write by the block into a file and by the line into a pipe, or hand a pipe to a thread of their own, so the two can differ by a lot. The reader takes what's there as soon as it's there, 64 KB at the most at a time, and has the machine's other cores to itself.
- **Second run:** the same command again in the home the first run left. For cig this is a process that starts on what the first one kept. Shown beside the first run, not judged, except in the suites of whole runs (the kinds `startup` and `whole`), where first and second are the issue's "cold" and "warm".
- **Warmed:** the rounds inside one process, in a fresh home, once they have settled (B4). A JIT that needs a second to be fast is judged at its settled speed, and the first run says what that second costs. cig is held to the same rule as every JIT: it compiles while it runs, in that one process.

### A6. Each side is asked what it runs on

A runtime whose JIT is off, or has no processor to compile on, prints the right output all the same. So a mode may have a question (`asked`) and the answer it must give (`answers`, a regular expression), and every mode with a JIT or a choice of engines has: LuaJIT's `jit.status()`, Ruby's `YJIT.enabled?`, PHP's `opcache_get_status()`, V8's optimization status of a function that ran 300,000 times, PyPy's count of compiled loops, Java's collector, and for `cig run` whether its machine code came while a loop ran. It's put up to three times, since a side that compiles while it runs may be done before its compiler is on a busy machine, once a session, on the session's own processors, in a home that has seen nothing. A side that answers otherwise isn't measured, and the board says what it said. The answers are rows of the record (`"part": "asked"`).

**Why:** the first board had pinned every program to one core, where `cig run` had no processor for its compiler. All its outputs were right, and nobody saw it for three days. On 30 December the same happened in a home left over from an earlier build.

.NET says nothing about its tiers that a command line can read, and `cigar run` is shown and not judged: neither is asked.

### A5. What is not read yet

| dimension of the issue | state |
|---|---|
| allocations and garbage collection | no reading: each runtime counts its own way, in a start of its own. The board says `no reading` |
| compiling, for a JIT (cig-cherry inside `cig run`, V8, YJIT) | no reading from outside; the first run carries its cost. Ahead-of-time compilers are timed (B3) |
| start-up | read as the first and second run of a suite of the kind `startup` (A2) |
| hardware counters | read where the machine allows (B2), `not readable` where it does not |
| energy | the same (B2). GitHub's machines don't say it, so the head of their board says that it's measured privately: on a machine of our own, with a method for it. No cell and no board waits for it |
| compiling, against Java and C# | read, and in no cell: one build of theirs holds every program (B1) |

## Part B. The numbers

### B1. A session

`field.py measure` is one session on one machine. It writes one file of rows, `<field>/run/rows/<session>.jsonl`, appended to and never rewritten.

1. **Conditions, floor and known amount.** The launcher's own share (a program that only exits) and the memory reading held to a program that takes a known amount (B2): a session whose memory reading is not right stops here. Then one row of conditions: the machine's class (`--machine`, a class such as `x86-64 laptop`, never a name), its processor's model, kernel, the cores every program may use and how they're known (B6), the power profile, the clock source, whether addresses are randomized, every side's version, the seed, the passes and rounds asked for, and the sha256 of the four scripts.
2. **Build.** Every mode with a `build` builds each program `--builds` times (default 7) through the launcher, and each time twice, a row each (`part = "build"`):
   - **cold:** from nothing, in a fresh home with every cache empty. It's what a first build on a machine or a job in CI pays. Go and Zig compile their own library then; the others bring theirs compiled, and cig its runtime.
   - **again:** one comment line more in the program, and a build on top of what the first one left. It's what somebody waits for who works on the program.

   **One program a build.** Everybody builds one program of theirs, so a build here holds one. The suite's C++ and our ports in Go, Rust and Zig are harnesses of many programs, and are told on the command line which one it is (`only` in `suite.toml`). A side that can't be told (Java, C#: their wrappers name every class) has `"alone": false` in its rows, and no cell for its builds.
3. **Check.** Every side starts every program once at the measured size, once with `ROUNDS = 2`, once with its short job, and once into a pipe, where the program has them. Only a pair that printed the expected line each time, ended with status 0, wrote nothing else to standard error and gave two rounds is measured.
4. **Passes.** At least 11 (`--passes`; fewer only with `--dry`). In each pass every (side, program) pair is measured once, in an order shuffled by `random.Random(f"{seed}:{pass}")`. So a machine that warms up, or a neighbor that starts, falls on all sides alike. For one pair in one pass:
   - the runner looks at the machine (B6) and waits if it is busy or saving power;
   - **the place:** the program's path gets a folder whose name is 1 to 255 characters long, drawn anew (`<field>/run/place/<n>/<pad>/`): a built program is copied there, so its file lies in new pages of memory; a script's folder is linked there. Processes start with randomized addresses (the conditions row says whether the kernel does that), and a fresh home makes cig write its native code anew;
   - **first:** a fresh home, then `NAME SIZE`. One row, `reading = "first"`;
   - **second:** the same again in that home. One row, `reading = "second"`, with what the home now weighs (`home_bytes`);
   - **short:** a fresh home, then `NAME` and the short job's size. One row, `reading = "short"`, with what the program was given (`args`);
   - **piped:** a fresh home, then `NAME SIZE` with a reader behind its standard output. One row, `reading = "piped"`;
   - **rounds:** a fresh home, then `NAME SIZE ROUNDS`. One row, `reading = "rounds"`, with every round's time (`rounds_ns`). A start that never settles (B4) is started again with twice the rounds, up to `--rounds-most`.

   **The look.** The first three passes (`--look`) take every pair, and every start of it. A slow interpreter's run at a size that is right for a compiler lasts half a minute, and no cell is judged against it. So after the look a side gets only the starts in which it could still be the best of its tier. For a program and a tier, a side is **out of the running** in a dimension when its smallest value of the look is more than twice the largest value of the side with the lowest median. It gets the `first` start while it's in the running for `first`, `peak` or `energy`, and the `short` start while it's in the running for that, the `piped` one likewise, and the `rounds` start while it is for `warmed`. A side that's out of all six isn't started again for that program. `second` is read in the look only, except in a `startup` suite: it's shown, and gives what a run leaves on disk.
   - **cig's own sides are never out.** A side of a tier that none of them is held against gets the look's passes and no more.
   - **It's fair to whoever could win:** a side that could be the best runs beside cig in every pass of the session. One that's out stays on the board with what the look read, and its `n` says so. Should such a side ever have the lowest median of a tier, its few readings make the cell `too few`, which is open and not won.
   - A resumed session finds out from its own rows who is out. The `look` row of each program says who goes on with what.
   **The same side twice.** The first side of every tier that cig is held against runs once more in every pass, under another name and at another place of the order (`"again": true` in its rows). It's in no cell. The board prints the ratio of the two with its interval, judged by B5 like any other: a session that finds a side surely apart from itself measures something else than the programs, and the board says so. `--no-twice` leaves it out.
   **Builds by turns.** Every build of a program is summed up (`sha256`). Where they aren't the same bytes each time, each pass takes the next one, so that no side is judged on one lucky build. The compilers here give the same bytes, and the board says which don't. One build is one layout of the code then, for every side. That is worth 0.2 to 0.3% (one standard deviation, over four programs by five compilers; [probes/layouts](../probes/layouts/README.md)), and less than one start differs from the next.
5. **Sizes.** One row a side, before the passes: the runtime's files and the whole install, in bytes.

`ROUNDS` is `--rounds` (default 30, at least 20) for a side whose first run took under `--budget / rounds` seconds (`--budget` is 20 s); a slower side gets `budget // first`, and never fewer than 10, or 5 in the look. The number asked is in the row.

### B2. The launcher and what it reads

Every measured program is started by `launch` (`launch.c`, built once by the machine's C compiler), which keeps it on the measured cores, gives it exactly the side's environment, sends its output to files and reports one line. `CIG_FIELD_UNDER` (a memory and time ceiling) goes in front of the launcher, outside its clock.

**A run is over when nothing of it runs any more.** Some programs leave work behind: `cig run` starts a compiler that goes on in the background when the program has ended. The launcher adopts every such process (`PR_SET_CHILD_SUBREAPER`) and waits for it, up to a minute, and only then does the next run start. So

- the wall time is still what somebody at the prompt sees: until the program itself has ended;
- the processor time, the memory, the page faults, the counters and the energy are those of **all** its processes, however long they take, and the board shows how long that was (`after`);
- nobody's leftovers run into somebody else's reading;
- the `second` run finds everything the first one left finished. Somebody who starts a program again at once can find less, so for a side that leaves work behind `second` is the best case.

| value | unit | clock or source | subtracted |
|---|---|---|---|
| `wall_ns` | ns | `CLOCK_MONOTONIC`, read by the launcher just before `fork` and when `wait4` returns for the program | nothing |
| `after_ns` | ns | the same clock, from there until `wait4` returned for the last process of the run; 0 where nothing was left | nothing |
| `user_us`, `sys_us`; `cpu_us` | µs | `wait4`'s `rusage`, added up over all processes of the run; `cpu_us` is the two together | nothing |
| `own_kb` | kB | `wait4`'s `ru_maxrss`: the largest resident set any one process had | nothing |
| `tree_kb`, `processes` | kB, count | the most that all processes of the run held at one moment, and the most there were at a time: their resident sets (`/proc/<pid>/statm`), added up every millisecond by a thread that keeps off the measured cores where there are others | nothing |
| `peak_kb` | kB | `own_kb` for a program that was one process all along; else the larger of `own_kb` and `tree_kb` | nothing |
| `minor_faults`, `major_faults` | count | `rusage`, added up | nothing |
| `instructions`, `cycles`, `cache_misses`, `branch_misses` | count | `perf_event_open` in the launcher, user space only, inherited by children, started at `exec` | nothing |
| `energy_uj` | µJ | the package's RAPL counter (`/sys/class/powercap/intel-rapl:0/energy_uj`) read by the launcher before `fork` and when nothing of the run is left; the whole package, so it means something only on a quiet machine | nothing |
| `mhz` | MHz | `cycles` over `user_us`: how fast the processor ran during the start; `null` where counters can't be read, and for a start of under 50 ms of user time: the kernel tells a process's user time from its system time by its ticks, some milliseconds apart | nothing |
| `heat_c` | °C | the processor package's temperature (`/sys/class/thermal`) just before the start | nothing |
| `rounds_ns` | ns | the program's own clock, inside the process (B4) | nothing |
| `home_bytes`, `bytes` | bytes | the sum of `st_size` of every file, a file linked twice counted once | nothing |

Where the kernel does not let a normal user read counters (`perf_event_paranoid` above 2, a virtual machine without them) or RAPL (root only, or none), the row holds `null` and `"counters": "not readable"` or `"energy": "not readable"`, and the board prints `not readable`; of energy its head says that it's measured privately (A5). Nothing is run as root.

**The floor.** A child's peak memory is at least what its parent held when it forked, so the launcher is small and static. `floor` rows are a program that only exits: its `wall_ns` and `peak_kb` are the launcher's share of every reading. They are printed under the board and subtracted from nothing.

**The known amount.** Before a session's first measured start, `known.c` takes 64 MB and 256 MB and writes to every page (`part = "known"`). The reading has to be the floor program's plus the amount, within 2%. Then two processes take 64 MB each at the same time, and the second burns a processor for 100 ms after the first has ended: the reading has to say twice the memory, two processes, 100 ms until the end of the run, and the processor time burned. Otherwise the session stops: a reading that isn't right isn't written.

**What the memory of several processes can't say.** A page that two of them share counts in both, so the figure is too large by that much; it's never too small for that reason. A peak shorter than a millisecond can be missed. A process counts from the second look at it, 4 ms after the first, because until its `exec` a new one shows its parent's memory as its own.

**What the watching costs.** A program that computes for 160 ms, and one that writes to 256 MB, took the same time with it and without it, to within what two identical launchers differ. It's left out of the `rounds` starts, whose memory nobody reads.

### B3. Dimensions

`n` is the number of passes (or builds) with a reading. Every value is a whole number.

| key | the issue's row | unit | one value a pass | judged by |
|---|---|---|---|---|
| `warmed` | time, warmed; for a `compiled` mode of cig: time, compiled | ns | the median of the settled rounds of the pass's `rounds` start (B4) | the gate |
| `first` | time, first run; start-up (cold) | ns | `wall_ns` of `first` | the gate |
| `short` | time, first run, of a tenth of the job | ns | `wall_ns` of `short` | the gate |
| `piped` | time, first run, into a pipe that somebody reads | ns | `wall_ns` of `piped` | the gate |
| `second` | start-up (warm); elsewhere shown | ns | `wall_ns` of `second` | the gate in a `startup` suite; elsewhere shown |
| `peak` | peak memory | kB | `peak_kb` of `first` | the gate |
| `cpu` | processor time, all processes | µs | `cpu_us` of `first` | shown: beside `first` it says how many cores a side keeps busy to be done by then |
| `after` | still running after its end | ns | `after_ns` of `first` | shown |
| `energy` | energy | µJ | `energy_uj` of `first` | shown: the package's counter holds everything else on the machine too |
| `size_left` | size on disk: the tin and caches a run leaves | bytes | `home_bytes` of `second` | not larger |
| `size_runtime` | size on disk: the runtime | bytes | the side's `runtime` files (one value) | not larger |
| `size_install` | size on disk: the whole install | bytes | the side's install (one value) | not larger |
| `size_program` | (the built program) | bytes | `bytes` of a build | shown |
| `build_time` | compiling from nothing, time (ahead of time) | ns | `wall_ns` of a `cold` build | the gate |
| `build_again` | compiling after an edit, time | ns | `wall_ns` of an `again` build | the gate |
| `build_peak` | compiling from nothing, memory | kB | `peak_kb` of a `cold` build, all its processes together | the gate |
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

Barrett and others find the changes with a changepoint analysis over 2,000 rounds of 30 processes (section 3). This rule is cut to what a board of this size can run (tens of rounds, 11 or more processes): it keeps their three points, that the end of warm-up is found and not assumed, that every start is classed and the classes published, and that a value comes from many processes.

The clocks inside: JavaScript `process.hrtime.bigint`, Python `time.perf_counter_ns`, Ruby `Process.clock_gettime(CLOCK_MONOTONIC)`, LuaJIT `clock_gettime(CLOCK_MONOTONIC)` through its `ffi`, Java `System.nanoTime`, C# `Stopwatch`, C++ `steady_clock`, Go `time.Now` (its monotonic part), Zig's and Rust's `Instant`, PHP `hrtime`, Julia `time_ns`, CigScript and CigarScript `time.mono_ns`. One is not a monotonic wall clock: **Lua 5.4 and 5.5** have only `os.clock` (the process's processor time, in microseconds), so what another process takes from them isn't in their rounds.

### B5. Ahead, behind, level, or not decided

A verdict is read off one interval: where the ratio of cig's value to the best side's lies. It comes from ranks, so it supposes nothing about how the values are spread, and it is exact.

With `C` cig's `n` values and `B` the best side's `m` values:

- `orders(n, m)[k]` is the number of orders of n and m values with exactly k pairs out of order; all `C(n + m, n)` orders are as likely as each other when the two sides are the same.
- **`reach(n, m)`** is the largest `k` for which `1000 * (orders[0] + ... + orders[k - 1]) < C(n + m, n)`. It is one more than the critical value of the rank test of Mann and Whitney at 0.1% a side.
- The `n * m` ratios `c / b` are sorted. **`low`** is the `reach`-th from the bottom, **`high`** the `reach`-th from the top. The true ratio lies outside of that with a chance under 1 in 500, under 1 in 1,000 on either side.

The verdict, with a margin of 1% that is the same both ways:

- **behind** when `low > 101 / 100`;
- **ahead** when `high < 100 / 101`;
- **level** when `low >= 100 / 101` and `high <= 101 / 100`: it takes proof, like the other two;
- **not decided** in every other case. The cell is open, and more passes or a quieter machine close it.

How often it decides, in made-up comparisons (250 each, 100 for 40 runs; the noise is the standard deviation of one run):

| cig is | noise | 11 runs a side | 20 | 40 |
|---|---:|---|---|---|
| the same | 0.5% | level 62%, else open | level 98% | level |
| the same | 1% | open | open 92% | level 70% |
| the same | 2% and more | open | open | open |
| 3% slower | 1% | behind 83%, else open | behind | behind |
| 3% slower | 2% | behind 17%, else open | behind 37% | behind 80% |
| 5% slower | 2% | behind 79%, else open | behind | behind |
| 5% slower | 5% | behind 4%, else open | behind 25% | behind 62% |

Not one of the 9,900 had a wrong verdict. On a board of 200 cells the chance of 1 in 500 a cell means that less than one wrong verdict in two boards is to be expected, if every cell lay right at the margin.

A cell needs `--least` values on each side: 11, and 7 in a dry run or for a build, which is dear and hardly varies. Builds are judged since 30 December 2026: rows of before don't say what a build holds, and are shown. 7 is the fewest that have an interval at all. With fewer the verdict is `too few`.

**Until 30 December 2026** `level` was whatever wasn't proven, and `ahead` needed no margin. A board made before that has more closed cells than this rule would give it.

**Not larger** (sizes): **ahead** when cig's median is smaller, **level** when equal, **behind** when larger. No margin.

**The ratio** is cig's median over the best side's, to three places, rounded half up: `(2000 * c + b) // (2 * b)` thousandths. The ends of the interval are printed the same way, and compared as the fractions they are.

The verdicts a cell can have: `ahead`, `level`, `behind`, `not decided`; `shown` (not judged by A1 or B3); `alone` (no side of the tier has a reading); `too few` (cig's side, or the best side: a side with three readings can be the best, and the cell then stays open); `coarse clock`; `not readable`; `no reading` (cig's side has none: it failed its check, or the dimension is not read).

**Every machine counts.** `BOARD.md` ends with one line a cell over all machines: closed only where it is level or ahead on each.

### B6. Busy, saving power, and the wait

Before each pair of a pass the runner looks:

- **the power profile** (`/sys/firmware/acpi/platform_profile`, or none): `low-power` or `power-saver` is saving power;
- **busy:** over 100 ms, from `/proc/stat`, the share of time the machine's processors did not idle, times their number: more than 0.5 of one processor, or the measured cores more than 5% busy on average, is busy.

On either it says so, waits 15 s and looks again, for `--wait-most` seconds at most (default 3600); then the session ends with status 3 and what it has. `--dry` does not wait: it measures anyway, writes `"dry": true` and the reason into every row, and a board made from one dry row says **dry run, times mean nothing** in its first line.

The board names every processor that its rows come from, with the number of programs each one ran. On hosted runners a machine class can be several: the first board's x86-64 was four different ones.

Every row carries `profile`, `load` (the 1-minute load average), `busy` (the look's figure), `cores`, `clock`, `clocksource` and `at` (UTC).

**The cores.** Every program gets all of the machine's performance cores, as it does when somebody starts it: `/sys/devices/cpu_core/cpus` where the kernel names them, else the processors with the largest `cpu_capacity`, else all. The slow cores of a processor that has two kinds are left out, because a run that happens to land on one says nothing about the program. They're chosen from what the machine has and the session can be put on, not from where somebody started it. Where the machine has performance cores and the session can have none of them (a cpuset), it doesn't measure. Their kind is written into the conditions row and every row. The runner itself, and the thread that watches the memory, keep off them where there are others.

**One core** is another question, and a fair one: a container or a small virtual machine has no more. `--cores one` asks it. Its rows are a machine class of their own (`x86-64 laptop, one core`), judged like every other, and never mixed with these.

**Until 30 December 2026** every program was pinned to one core. A runtime that compiles or collects garbage beside the program then had to take turns with it, and `cig run`, whose compiler only runs where a processor has nothing else to do, never got its machine code in time: the same three programs took 3.6, 7.1 and 2.4 times as long on one core as on two.

**No network:** `--no-network` starts the whole session once inside one network namespace (never one a program), and the session then refuses to measure if it finds any interface but `lo`. Rows say `"network": "none"` or `"open"`.

### B7. The hold-out draw

`holdout.toml` holds a seed and a list of draws. A draw is made over the names (`suite/program`) that are in no earlier draw, sorted:

- `rng = random.Random(f"{seed}:{number}")`, the draw's number starting at 1;
- each name, in sorted order, is given `rng.random()`;
- with `N` every name drawn so far, this draw's among them, and `H` the names already held out, the `(N + 2) // 4 - H` names with the smallest numbers are held out. Names of a set that is spent aren't in `H`.

So the hold-out set is a quarter of all programs after every draw, and a program added later joins by the same rule and seed without moving any program drawn before. `field.py holdout` makes every draw again from the file's own seed and names and refuses a file that does not agree; `field.py holdout --draw` adds a draw for names that are in none; `field.py holdout --spent WHY` marks everything that is held out as spent. After that the next draw starts from none, so a new suite of a few programs is held out whole. Only `random()` is used: Python promises the same sequence for it in every version.

### B8. The three files

`board.csv`: one row for every machine, program, side and dimension with a reading, sorted by those four. Columns: `machine, suite, program, set, where, dimension, unit, language, mode, tier, version, n, median, p95, classes, judged, best_language, best_mode, best_median, ratio, ratio_low, ratio_high, verdict, beside_language, beside_mode, beside_median, beside_ratio, beside_low, beside_high, beside_verdict, rounds, date, dry`. `set` is `tuning` or `holdout`; `where` is `repository` or `extra`; `classes` counts the starts by class (`9 flat, 2 warm-up`); the columns from `best_language` on are filled for cig's sides only; `date` is the UTC day of the newest row used.

`BOARD.md`: for each machine class and each of cig's judged sides, one table: a line a program, a column a dimension, each cell `ratio (low to high) best-side verdict`. Before the tables stands every side of the field that wasn't measured, and why: a rival who isn't there can't win a cell. Then the counts for the tuning set and for the hold-out set, the sides shown and not judged, the conditions, and the line a cell over all machines.

Two tables there judge nothing and are for whoever reads the board:

- **One other side at a time.** The best side of a cell is another one in each column, and nobody can install them all. So each of cig's sides also stands beside every single side of its tiers, all dimensions in one line. A number is the geometric mean, over the programs both have, of the ratios of the medians, to three places, half up, found with whole numbers: the least `t` for which the product of the ratios is under `((2t + 1) / 2000)^n`.
- **What starts each side:** its build, its command and its environment, as `versions.toml` and `ours.toml` have them. That's where it says that cig runs with `CIG_MAX_STEPS=0`, without the budget of ten million steps that ends a `cig run` otherwise.

`GAPS.md`: every cell that is behind, the largest ratio first; then every loss to a side beside the bar; then every other open cell, with its reason, its ratio and its interval; then every cell with a start that never settled. `gaps.toml`, kept by hand, gives a cell its note and its `at the edge` mark (the six tests of the issue).

**An objection** is a table of `objections.toml`: whom it's `about` (`node`, `node jit`, `node jit/awfy` or `node jit/awfy/Bounce`), the `dimension` if it's about one, `by` whom, `on` which day, what he `says`, and `where` it's talked about. Until it has a day on which it was `settled`, with its `outcome`, there's a `?` behind each cell that it's about: those of that side, and those in which that side is the one that another is held against. `BOARD.md` lists all of them at its end, settled ones too, and says at its beginning when some are open. An objection changes no number and no verdict, and it's on every board made of these rows, whoever the board is about.

**`field.py again PROGRAM SIDE SIDE...`** measures one program of the named sides anew, by all the rules above but one: nobody is out after the first passes. It says, for each dimension, the first side's ratio over each other one with its interval, beside the same from a board's rows, and names the readings whose intervals don't touch. Its rows go to `<field>/run/again/`, and no board is made of them.

When several sessions of one machine class are given, each program is taken whole from the newest session that timed it (a session's age is its first row's time), builds and all, so a cell never holds one session against another. The sizes without a program are the newest measuring session's.

### B9. The same memory for everybody

A runtime chooses how much memory it takes, and one that takes more collects its garbage less often. So time and memory are one bargain, and two columns beside each other don't show what it costs. `field.py limits` asks the question a container asks: with this much memory, who still runs, and how fast?

- **The limit** holds for a program, everything it starts, and its files in memory, all together: a cgroup's `memory.max`, without swap. By itself `systemd-run --user` makes it, with `OOMPolicy=continue`: when the kernel ends one process of a run for want of memory, the others go on, as they do in a container. `CIG_FIELD_LIMIT` is another command that does, with `{mb}` in it, for a machine whose users have no systemd of their own. The launcher is inside too; it holds under a megabyte.
- **The same megabytes for every side** (`--limits 16,32,64,128,256,512`), and not multiples of what each side needs at least, as [the DaCapo people](https://www.dacapobench.org/assets/pdf/dacapo-asplos-2025-with-appendix.pdf) compare collectors of one language: between languages, what the runtime itself takes is part of the answer.
- **It's checked first.** `known.c` takes three quarters of each limit and has to run, then five quarters and has to fail. Otherwise nothing is measured.
- **A start** is a whole first run at the full size, in a home that never saw the program, on all fast cores, as in B1. It fails if it prints anything but the right result, if the kernel ends it, or if it takes more than twenty times what it takes without a limit (ten seconds at least). What fails is started once more, and only what fails twice doesn't run.
- **The passes** (5 at least) have an order of their own, over every side, program and limit. The first one goes from no limit down to the smallest. A side that didn't run under a limit there isn't asked under a smaller one, and it isn't asked again.
- **The rows** are `part = "limit"`, with `limit_mb` (`null` without one), `pass`, `attempt`, and every reading of B2. `limit-known` rows hold the check.
- **The page** (`limits.py ROWS --out LIMITS.md`) has for each side and limit how many programs run, and the geometric mean of their medians over the same side's without a limit; and for each of cig's sides, at each limit, how it stands to the quickest side of its bar that still runs. A program counts under a limit where every pass ran.

None of it is judged, and it's in no tally of the board.

### B10. How long is warming up?

B4 looks for the end of warming up in 30 rounds, and in 120 at the most. It can't see what comes later: in the Java benchmarks of [Traini and others](https://arxiv.org/pdf/2209.15369) (p. 32) the starts that never settle came nearer to their level for 300 rounds, and a runtime whose best code comes in round 400 is called flat in round 120. That would help cig, wherever a rival is the late one.

So once a version of a side there are long starts: `field.py measure --rounds 2000 --rounds-most 2000 --budget 600 --look 0 --passes 3 --dry`. `settled.py` works out of each what a board would have read off its first rounds, and holds that against the level that the whole start comes to (B4 on all of it). Its page names every side that a board has slower or quicker than it gets by more than 1%, with the rounds it would need: 30 doubled as often as it takes for the value to stay within 1% from there on. And for each program it says how many rounds a session needs, by the sides that come within a tenth of the best of their tier.

A board's own rounds are chosen by that page.
