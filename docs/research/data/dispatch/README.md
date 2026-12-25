# The rows behind `specializing.md` and `dispatch.md`

What cig's bytecode VM dispatched in the 21 compute programs of `bench/compute`, where its machine instructions and
its mispredicted branches were, what each site saw, and where a warmed run's cycles went. Nothing was built into the
VM: the binary measured is a release build as it ships (static musl, rustc 1.99.1) of cig-script at `32c489b` with the
change of decision 0019 on it; its sha256 is `f095e820fbea068e1bfec309327cffb509eddd1d1bf300636c32982dc5eecb35`. Every
count is taken from outside it. Counted on 2026-12-25 on an Intel Core Ultra 7 255H (kernel 7.0), on one performance
core, while the machine did other work: instructions and events are exact, and nothing here is a time.

## How each count is made

| rows | script | how |
|---|---|---|
| `raw/perf-stat.tsv`, `raw/perf-stat-atom.tsv` | `stat.py`, `stat_atom.py` | `perf stat` of user instructions, cycles, branches and branch misses, one run a row, seven runs on one performance core and five on one efficiency core. `CIG_NATIVE=0 CIG_WARM=off` keeps a run on the bytecode. |
| `raw/edges-NAME.tsv` | `dispatches.c`, `trace_all.sh` | The run under `ptrace`, with a breakpoint on the fast loop's one dispatch jump. At each stop the instruction's word, its pc and the address of the function's table of words are read, and the jump is made for the program. Every pair of sites that ran one after the other is counted. Exact, and no root is needed. |
| `sites.tsv`, `opcodes.tsv`, `pairs.tsv`, `totals.tsv` | `analyze.py` | Each table of words is matched to a function of the program's listing (`cigcompile build --emit bc`), so a site has the instruction the function holds there. Every table matched one function in all 21 programs. |
| `raw/cg-fn.tsv`, `raw/cg-instr-NAME.tsv` | `cg_all.py` | callgrind with `--dump-instr=yes`: how often each machine instruction of the VM ran, and each call's cost. Of the second kind only the rows of the dispatch block and of the two tiers behind it are here, which is what `figures.py` reads; `cg_all.py` makes all of them, 15 MB, which `arms.py` and `path.py` read. |
| `arms-map.tsv`, `arms.tsv` | `arms.py` | Each machine instruction of the loop's function given to the arm of the dispatch that reaches it, from the disassembly and the jump tables. |
| `raw/feedback-NAME.txt`, `specialize-sites.tsv`, `specialize.tsv` | `feedback.py` | `cig __feedback`, a recording of the whole run, set against `sites.tsv`. |
| `raw/taken.tsv` | `taken.py` | `perf stat` of taken branches, indirect jumps and mispredicted indirect jumps, one run. |
| `misses.tsv` | `misses.py` | `perf record -e branch-misses -c 61 -j any,u`, ten runs: where the branch that missed is, from the sample's address, and for the dispatch jump where it went, from the processor's record of its last branches. `raw/misses-period7.tsv` and `raw/misses-first-record.tsv` are two earlier passes kept for the traps below. |
| `path-loop.txt`, `path-mandel-add.txt` | `path.py` | the machine instructions of the loop that ran once a turn of `loop.cig`, and those of a float `add` in `mandel`, each with its count and its arm. `rw-plain.dis` is the disassembly of the loop's function. |
| `rust-probe/` | | two ten-line programs and what the pinned compiler says to them. |
| `warmed.tsv` | `warmed.py` | Six runs with `CIG_WARM=wait`, then `perf record` of cycles over repeated runs, each sample put in a kind by its symbol. |
| every table of the two studies | `figures.py` | printed from the rows above; no run is made. |

## Three checks

- **The trace counts what callgrind counts.** For every program the dispatches of `raw/edges-NAME.tsv` equal the
  times callgrind saw the dispatch jump run (`figures.py` asserts it).
- **The listing is the VM's.** At every site a recording kept a record for, `cig __feedback` names the instruction the
  listing has at that pc (`feedback.py` counts a mismatch apart: none).
- **Every program printed what it should** under each instrument: its `.expect` file.

## Four traps

- **callgrind counts each turn of a `rep movs` as an instruction; the processor counts the whole as one.** `strbuild`
  is 53.2 million instructions in callgrind and 5.2 million in `perf`. Totals here are `perf`'s; callgrind is used for
  the VM's own functions, which have no such instruction.
- **A sample each 7 misses is too many.** The kernel throttles it, and the counts came to half of `perf stat`'s
  (`raw/misses-period7.tsv`). At 61 the samples come to 36% to 95% of `perf stat`'s count (least in the programs whose misses are in the library), so a sampled count is a floor.
- **The first branch record is not always the branch that missed.** A conditional branch that misses by not being
  taken leaves no record, and the first record is then an earlier jump, often the dispatch jump. Read that way a third
  of `fannkuch`'s misses were the dispatch jump's, three times what `perf stat` counts for all its indirect jumps
  (`raw/misses-first-record.tsv`). `misses.py` reads the sample's own address.
- **A tracer on another core costs three times as much:** 56 microseconds a stop against 18 with the tracer and the
  program on one core.

## Running it again

`common.py` reads where things are from the environment (`env.example.sh` lists the names). The addresses in
`trace_all.sh`, `arms.py`, `misses.py` and `figures.py` are of the binary measured here: for another build, read the
dispatch jump's address and the stack slot of the table of words off `objdump -d` of the function that holds the fast
loop (`Machine<Plain>::run_window`), where the loop loads a word, takes its low byte and jumps through a table.

```sh
. ./env.sh
gcc -O2 -o dispatches dispatches.c
python3 stat.py raw/perf-stat.tsv 7 && python3 stat_atom.py raw/perf-stat-atom.tsv 8 5
./trace_all.sh ./dispatches && python3 analyze.py
python3 cg_all.py SCRATCH
objdump -d --no-show-raw-insn --start-address=0x4c9400 --stop-address=0x4cb8a2 "$CIG" > rw-plain.dis
python3 arms.py rw-plain.dis "$CIG"
python3 feedback.py && python3 taken.py raw/taken.tsv && python3 misses.py SCRATCH 10 61 && python3 warmed.py warmed.tsv SCRATCH_HOME
python3 path.py loop 390000 > path-loop.txt && python3 path.py mandel 1877655 add > path-mandel-add.txt
python3 figures.py > figures.txt
```
