# A script's first runs, 2026-12-23: a short script is on the VM from its first run

<!-- SPDX-License-Identifier: CC-BY-4.0 -->

Under the default, a script took three runs to get onto the VM ([the runs of 2026-11-25](ENGINES-FIRST-RUNS-2026-11-25.md)). From the release after 1.26.0 a script of up to 4 KiB takes one ([#339](https://github.com/otmof-ops/cig-script/issues/339); [decision 0002](decisions/0002-cig-run-on-the-vm.md), the last addendum):

| run of a script under the default | up to 4 KiB | longer |
|---|---|---|
| first | lowered now, its module kept, and run on the VM | the tree-walker; an empty mark is left |
| second | the VM | the tree-walker; a `cig __lower` is left behind, which lowers the script and keeps its module |
| third and later | the VM | the VM |

This is what each of the first three runs costs, before and after: cig 1.26.0 as released, and a build of this change, over 105 scripts: the 25 programs of [`bench/compute`](../bench/compute/), 79 everyday scripts of up to 4 KiB (examples, the feature and error scripts of the test suites, small typed scripts of cig-compile's corpus, two of cigo's helpers) and the 500 lines of [`bench/engines/lines-500.cig`](../bench/engines/lines-500.cig).

## In short

- **A script that computes gains from its first run.** The 25 benchmark programs execute 0.48 of 1.26.0's first run at the geometric mean, `mandel` and `loop` 0.18; 25 of the 25 take less.
- **An everyday script's first run takes 0.2 to 0.4 ms longer, once.** `hello` goes from 1.69 to 1.85 ms, `lab-pipeline.cig`, 3,468 bytes, from 1.90 to 2.31. In instructions it is level: a median of 0.98 of 1.26.0's instructions, 1.42 at the most. The time is code that runs once, from memory and not from a cache: the lowering's.
- **The second run gives it back.** 1.26.0 started a process there to do the lowering, and ran the script on the tree-walker again. The second run takes 0.85 of the instructions it took, both together 0.92, and with everything the runs start, 0.59: that process was a whole start of cig. In time the three first runs together are level.
- **A longer script is as it was.** the 500-line script: 0.92 of 1.26.0's first run, 1.03 of the tree-walker's.

## What an everyday script's runs execute

Millions of instructions, user and kernel, of the run's own process: the median over the scripts of each length.

| script's length, bytes | scripts | first run, 1.26.0 | now | second run, 1.26.0 | now | third run, 1.26.0 | now |
|---|---:|---:|---:|---:|---:|---:|---:|
| under 256 | 23 | 5.61 | 5.24 | 5.30 | 4.55 | 5.18 | 4.54 |
| 256 to 511 | 26 | 5.69 | 5.60 | 5.39 | 4.59 | 5.24 | 4.59 |
| 512 to 1,023 | 19 | 5.87 | 6.24 | 5.56 | 4.75 | 5.46 | 4.75 |
| 1,024 to 2,047 | 9 | 6.14 | 6.66 | 5.84 | 4.88 | 5.58 | 4.90 |
| 2,048 to 4,096 | 2 | 6.74 | 8.83 | 6.46 | 5.03 | 5.80 | 5.03 |

What that comes to, against 1.26.0: the median difference after one, two and three runs, and what the machine did in the first two with every process counted.

| script's length, bytes | scripts | more in the first run | after two runs | after three | everything the machine did in two runs, 1.26.0 | now |
|---|---:|---:|---:|---:|---:|---:|
| under 256 | 23 | -0.46 | -1.22 | -1.87 | 15.48 | 9.77 |
| 256 to 511 | 26 | -0.15 | -0.96 | -1.60 | 17.10 | 10.15 |
| 512 to 1,023 | 19 | +0.24 | -0.61 | -1.31 | 20.37 | 11.00 |
| 1,024 to 2,047 | 9 | +0.46 | -0.56 | -1.32 | 23.09 | 11.48 |
| 2,048 to 4,096 | 2 | +2.09 | +0.66 | -0.11 | 36.00 | 13.87 |

The first runs that grew most:

| script | bytes | first run, 1.26.0 | now | now ÷ 1.26.0 |
|---|---:|---:|---:|---:|
| `list-elements.cig` | 3,059 | 6.90 | 9.76 | 1.42 |
| `04-methods.cig` | 1,500 | 6.47 | 7.99 | 1.24 |
| `lab-pipeline.cig` | 3,468 | 6.58 | 7.90 | 1.20 |
| `07-chains.cig` | 1,272 | 6.16 | 6.86 | 1.11 |
| `lab-manifest.cig` | 1,791 | 6.09 | 6.66 | 1.09 |
| `resolve-cells.cig` | 754 | 5.89 | 6.40 | 1.09 |

## What a program that computes gains

The first run of each, in millions of instructions:

| program | first run, 1.26.0 | now | now ÷ 1.26.0 |
|---|---:|---:|---:|
| `mandel` | 3343.36 | 588.72 | 0.18 |
| `loop` | 530.96 | 94.09 | 0.18 |
| `fannkuch` | 2839.97 | 562.79 | 0.20 |
| `sieve` | 1429.11 | 387.10 | 0.27 |
| `nbody` | 4010.77 | 1149.28 | 0.29 |
| `deltablue` | 49.71 | 14.29 | 0.29 |
| `spectral` | 1755.10 | 517.97 | 0.30 |
| `dispatch` | 596.86 | 192.74 | 0.32 |
| `richards` | 170.12 | 60.24 | 0.35 |
| `fib` | 403.16 | 162.89 | 0.40 |
| `trees` | 2641.05 | 1351.08 | 0.51 |
| `strbuild` | 20.76 | 11.34 | 0.55 |
| `words` | 251.26 | 154.63 | 0.62 |
| `maps` | 241.17 | 153.20 | 0.64 |
| `closures` | 368.46 | 239.54 | 0.65 |
| `json` | 381.17 | 248.51 | 0.65 |
| `csv` | 243.57 | 161.39 | 0.66 |
| `strings` | 119.11 | 79.20 | 0.66 |
| `json-deep` | 20.63 | 14.36 | 0.70 |
| `lists` | 237.17 | 167.59 | 0.71 |
| `regex-ish` | 205.35 | 155.29 | 0.76 |
| `hello` | 5.56 | 5.22 | 0.94 |
| `startup-0` | 5.54 | 5.21 | 0.94 |
| `startup-1` | 5.55 | 5.26 | 0.95 |
| `startup-10` | 5.74 | 5.73 | 1.00 |

## In milliseconds

The median of 101 rounds. A second run of 1.26.0 has a core free for the process it leaves behind.

| script | bytes | the tree-walker | first run, 1.26.0 | now | second run, 1.26.0 | now | later runs, 1.26.0 | now |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `hello.cig` | 173 | 1.66 | 1.69 | 1.85 | 1.84 | 1.71 | 1.75 | 1.71 |
| `tasks.cig` | 1,136 | 1.71 | 1.81 | 2.09 | 1.92 | 1.73 | 1.80 | 1.74 |
| `lab-pipeline.cig` | 3,468 | 1.84 | 1.90 | 2.31 | 2.05 | 1.72 | 1.82 | 1.75 |
| `lines-500.cig` | 7,940 | 2.47 | 2.52 | 2.53 | 2.71 | 2.58 | 2.08 | 2.01 |

`hello`: 0.94 of 1.26.0's first run, 1.15 of the tree-walker's, in instructions; in time 1.09 and 1.12.

## Why 4 KiB

A run cannot know what its script will do. What it can know is the most it may lose, and that goes by the script's length: over a first run on the tree-walker, a first run on the VM of a script that computes nothing executes 570,000 instructions and 770 more for each byte. Bytes and not lines, because `04-methods.cig` packs 1,500 of them into 34 lines and pays for all of them. At 4 KiB the most is about half a millisecond, once for each text a script has had. A script of 500 lines would take 1.9 times its start on the tree-walker, and cigo's 20,992 lines many times it: those keep the way they had.

## How it was counted and timed

Everything is in [`bench/results/2026-12-23-first-runs/`](../bench/results/2026-12-23-first-runs/): the scripts ([`scripts.tsv`](../bench/results/2026-12-23-first-runs/scripts.tsv)), both kits, every number (`counted.tsv`, `timed.tsv`), and [`figures.py`](../bench/results/2026-12-23-first-runs/figures.py), which makes every figure of this page from them and checks that the page has it (`figures.py --page docs/ENGINES-FIRST-RUNS-2026-12-23.md`).

- **The builds.** 1.26.0's released `linux-x86_64` binary, and this change built as a release is (static musl).
- **Homes.** A home that has run one other script, copied anew for every chain of three runs, so no run pays for making a home.
- **Instructions** ([`count.py`](../bench/results/2026-12-23-first-runs/count.py)): user and kernel, on one performance core, the least of three homes. A run's own process is counted with its threads and without the processes it starts, which `perf stat` cannot do: cig runs a script on a thread of its own. [`counted.c`](../bench/results/2026-12-23-first-runs/counted.c) asks the kernel for that.
- **Time** ([`time.py`](../bench/results/2026-12-23-first-runs/time.py)): the wall time of one process, started from a core kept busy for 3 ms, on two performance cores, 101 rounds of every pair in a random order.
- **The machine:** an Intel Core Ultra 7 255H, Linux 7.0, ext4. It had other work on it. The timed runs had a real-time priority, so that work took no core from them; it did take their place in the caches, as other work does on any machine in use.

## What this does not show

- **Linux on x86-64 only.** Starting a process and making a file cost differently on macOS and Windows.
- **A home's very first run,** which makes the home and its keys.
- **A second run held to one CPU** with the lowering it starts ([#290](https://github.com/otmof-ops/cig-script/issues/290)): only a script of more than 4 KiB still starts one.
