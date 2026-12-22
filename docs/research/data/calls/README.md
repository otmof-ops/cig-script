# The rows behind calls.md, closures.md, allocation.md and values.md

Counted on 2026-12-22 on an x86-64 Linux laptop (kernel 7.0), on one
performance core. The cig is cig-script `97ad202` built as a release is
(`x86_64-unknown-linux-musl`, mimalloc, rustc 1.99.1) with line tables kept
and nothing stripped; its sha256 is
`12df68052fd02f059326cf5fdf08a749940c78eab384f45987f259c9637030f8`. Every run
is `cig run --engine vm` with `CIG_NATIVE=0` and `CIG_MAX_STEPS=0` (no step
budget, as the benchmarks run), from a kept module.

`python3 figures.py` makes every measured figure of the four pages from these
rows.

| file | what |
|---|---|
| `counted.tsv` | eleven `perf stat` runs a program and size, user instructions. `n` is the turns of a loop program's loop, or the depth of the tree a `tr-` program builds. `cigo-version` is cig-orchestrator `e0c21a7` run as `orchestrate.cig -- --version`, five runs |
| `callgrind.tsv` | one callgrind run a program and size: each function's own instructions and the times it was called. Of a pair of sizes, the functions that count the same at both to within 5,000 are one row. Of a whole run (`n` is `whole`: the programs of `bench/compute` as they are), the functions under 0.02% of it are one row |
| `call-lines.tsv` | the call's instructions by cig source line: a loop that calls, less the same loop without the call, over the calls (`fib`: the whole of `bench/compute/fib.cig` over its 242,785 calls). `in` is the function the machine code lies in, `function` and `place` the cig function and line it was compiled from |
| `fib.tsv` | `fib(n)` with `n` read from `args` on the VM, and with `n` in the script after `cig cherry warm`: the least of eleven, and their spread |
| `blocks.tsv` | blocks asked of the allocator by size, resizes and frees, of a run. Of a pair of sizes, the block sizes asked for as often at both are one row |
| `cigo-functions.tsv` | cigo's 1,038 functions, from its bytecode listing: upvalues, children, `closure` and `cellnew` instructions, and whether `--version` entered it |
| `cigo-run.tsv` | how often `--version` ran the VM's `closure` and `cellnew` code, from a callgrind run of it |
| `copies.tsv` | every place a whole run copies a value (`clone`, `store` into a register, `move`) or drops one out of line: its instructions, and how many values passed it |
| `misses.tsv` | a whole run's first-level and second-level data-cache misses (the median of five), and where sampled misses fell: the 25 places with most samples, and the share at the places of `copies.tsv` |
| `deep.tsv` | `programs/deep.cig` on each engine by depth: the exit status (-6 is `SIGABRT`) and what it had printed |
| `programs/` | the small programs. Each takes its size as its argument |

## How a row was made

- **A count.** `perf stat -e instructions:u` on the pinned core, `perf` itself
  pinned with `taskset`. The least of eleven is kept. Eleven runs of one row
  differ by at most 1,498 instructions.
- **A cost a turn** is the count at the larger size less the count at the
  smaller, over the turns between them, so the start of the process cancels.
  The cost of an operation is that of the loop that has it less that of its
  base loop: `figures.py` names each program's base.
- **By function and by line.** callgrind 3.22 with `--dump-instr=yes`, the
  same difference of two sizes (50,000 and 100,000 turns, where `perf` has
  100,000 and 200,000). A machine instruction is named by `addr2line -i`: the
  innermost frame of its inline chain that is cig's own source. The two
  instruments agree on every operation to half an instruction.
- **Blocks.** Counted with `bpftrace` probes on mimalloc's entries in the
  binary: `mi_malloc`, `mi_zalloc` and their aligned forms by their size,
  `mi_realloc` and its aligned form by the new size, and `mi_free`.
- **Copies.** A place is the machine code that came from `Value::clone`
  (inlined or called), from `overwrite` (a value stored into a register), or
  from `mem::replace`, `take` or `swap` of a `Value`. A machine instruction's
  count is how often it ran, so a place's largest count is the values it
  copied. It is a lower bound: a value moved by other code (a `Vec<Value>`
  growing, a built-in's own copies) is not in it.
- **Misses.** `perf record` of `mem_load_retired.l1_miss` (one sample in 20)
  and `l2_miss` (one in 5), precise, with address randomization off.

## How to make them again

With a cig on `PATH`, where `perf_event_paranoid` lets a user count a process
of their own:

```sh
export HOME=$(mktemp -d) CIG_SEAL_KEY=file CIG_NATIVE=0 CIG_MAX_STEPS=0
cig run --engine vm programs/c1.cig -- 100000
taskset -c 2 perf stat -x, -e instructions:u -- cig run --engine vm programs/c1.cig -- 100000
taskset -c 2 perf stat -x, -e instructions:u -- cig run --engine vm programs/c1.cig -- 200000
```

The first run keeps the module. The two counts differ by 100,000 turns of
`c1`'s loop, 792 instructions each; `base` gives 208, and the call is the
difference.

Three things move a count, and the rows avoid each:

1. **`perf stat -- taskset ...` is not exact on a processor with two kinds of
   core.** The child starts unpinned, the counter of the fast cores then covers
   part of the run, and `perf` prints a scaled estimate (85.5 million to 96.5
   million for one program). Pin `perf` itself, and make a run again whose
   counter did not run the whole time.
2. **Every run in a home makes the next one dearer.** A run adds a line to
   the home's index of runs, and each line costs every later run about 22,000
   instructions. The rows were counted from a snapshot of the home taken after
   three runs and put back before each count. With the commands above, the
   two counts differ by that much more.
3. **A count names the compiler.** `rustc --version` of the build goes with
   the rows: one function's count has differed between two releases of it.
