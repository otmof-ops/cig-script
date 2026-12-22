# The rows behind kept-profile.md

Counted on 2026-12-22 on an x86-64 Linux laptop (kernel 7.0), on one
performance core, with other work on the machine: instructions are counted and
milliseconds are rough. The cig is cig-script `65b7e42` built as a release is
(`x86_64-unknown-linux-musl`, mimalloc, rustc 1.99.1), once as it is and once
with each of the two patches here. Every run is `cig run --engine vm` from a
kept module, with the default step budget.

`python3 figures.py` makes every measured figure of the page from these rows.

| file | what |
|---|---|
| `sampling.patch` | the first prototype: a sample point beside the budget's end, read from an environment variable, and a count a function. It was made to be counted and is not what is built |
| `recording.patch` | the second, on top of it: a function that turns warm asks for a recording, and a run exports what it found |
| `runs.tsv` | every script of decision 0004's M1 and cigo's cases: a run to keep the module, five with no sample point, and one at each quantum. `per_function` is the samples a function |
| `arming.tsv` | a one-line run, 30 rounds: the cig as it is (`base`) and the prototype (`p1`), with the variable absent, 0 (`zero`) and set (`armed`). Every run starts from a copy of one home, because each run a home has made costs the next about 22,000 instructions (#299) |
| `sample.tsv`, `samples-taken.tsv` | five programs at quanta chosen to give no sample, one, two and many, and the samples each takes. One sample is a difference between two quanta over the difference in samples |
| `recording.tsv` | recordings of 1,024 steps on `closures` and `nbody`: none (`plain`), none on the machine that records (`starter`), 1, 2, 4 and 8, and 8 of 4,096 steps |
| `recordings.tsv`, `recordings-cigo.tsv` | the same for each benchmark program and cigo's two cases with a warm function: `natural`, a function records at its fourth sample; `eight`, every sample asks |
| `recordings-made.tsv`, `recordings-cigo-made.tsv` | how many each of those made |
| `kept-cigo.tsv`, `kept-cigo-4096.tsv` | cigo's cases in rotation, 200 runs, one kept profile, at 2^14 and at 2^12: what each run found and whether it wrote. Two chains, one a rule of what a change is: `study` by what is new, `bytes` by comparing |
| `kept-compute.tsv` | the benchmark programs, ten runs each |

The least of a row's rounds is what is compared. Fifteen runs one after another
in one home are not fifteen of one thing: see `arming.tsv`.
