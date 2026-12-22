# The rows behind released-runtimes.md

Counted and timed on 2026-12-20 on an x86-64 Linux laptop (kernel 7.0,
transparent huge pages on `madvise`), on one performance core, while other
builds ran on its other cores.

| file | what |
|---|---|
| `counted.tsv` | nine runs a program and build under `perf stat`: user instructions, user cycles, the kernel's of both, page faults, and four counters of misses. `running_pct` is 100 on every row: no counter was sampled part of the time |
| `timed.tsv` | eleven timed runs a program and build, from the start of the process to its end |
| `ratios.py` | makes every ratio on the page from the two |

The builds, by their sha256:

| label | sha256 |
|---|---|
| `musl` (`main` at `ccae360`) | `cfe2c45db39546451614d31578f412a4b1093448f0491a2c094dac2fc67b74f4` |
| `gnu` (the same tree) | `2c76d0d5409ff5901a5d76e8b4879572c59beffeb8874ee54e475b5c96dea943` |
| `rel` (`cig-v1.25.0-linux-x86_64`) | `423d648340fd0db8fd541319f5dec3f1adf0329a387ebdf5d98c064232a90e46` |
| `relgnu` (the `v1.25.0` tag) | `6fc0ce83a4ce43975a9b0725a9928a501df8c1047863284411e0d84e3960d8ef` |
