# The rows behind decision 0012 and section 9 of learning.md

Timed on 2026-12-23 on an Intel Core Ultra 7 255H (cores 0 to 5 are performance
cores, 6 to 13 efficiency cores, 14 and 15 low-power ones), Linux 7.0, on mains
power. cig is `main` at `bc51284` with `probe.patch`, built as a release is
(`x86_64-unknown-linux-musl`, rustc 1.99.1), with the `cig-cherry` of
cig-compile at `37fe40c`.

| file | what |
|---|---|
| `runs.tsv` | 4,976 runs: the set, the case, the path, the script's steps, the CPU time of the process in microseconds, and the core it ended on. Each case's runs are in the order they were made, the path drawn for each. This is what `src/pace.rs` plays the rule over in its tests |
| `runs.py` | makes such rows: scratch homes, one run at a time |
| `probe.patch` | the measuring build. With `CIG_PROBE=FILE` a run appends its times; with `CIG_PROBE_WINDOWS` and `CIG_PROBE_WINDOWS_TO` it closes and opens the ways into its loops' machine code at every sample and times what lies between (the second design of section 9). It is not what is built |

The sets of `runs.tsv`:

| set | what | how | runs of a path |
|---|---|---|---:|
| `free` | six of the scripts that compile themselves, those where the answer is not plain | as a user runs them, each script's runs one after another | 100 |
| `busy` | the same six | the same, with a program spinning on every core | 100 |
| `all` | the twelve scripts of `bench/compute` that compile themselves | as a user runs them, all in one random order | 60 |
| `hand` | the fifteen that `cig cherry warm` has native code for, with no profile | on core 4, in one random order | 24 |
| `cigo` | cigo's thirteen commands, warmed by hand | on core 4, in one random order | 16 |

The table of decision 0012 is what this prints:

    cargo test --release --lib -- --ignored --nocapture a_thousand
