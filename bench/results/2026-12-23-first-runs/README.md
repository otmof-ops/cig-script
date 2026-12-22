# A script's first runs, 2026-12-23

<!-- SPDX-License-Identifier: CC-BY-4.0 -->

The data behind [`docs/ENGINES-FIRST-RUNS-2026-12-23.md`](../../../docs/ENGINES-FIRST-RUNS-2026-12-23.md): what each of a script's first three runs costs on cig 1.26.0 as released and on the change that put a script of up to 4 KiB on the VM from its first run.

| file | what it holds |
|---|---|
| `scripts.tsv` | the 105 scripts: which repository and folder, whether the folder goes with the script, and what its environment needs |
| `counted.tsv` | a row a script: the instructions of its first three runs on both builds (`own`: the run's own process and its threads; `all`: everything the run starts, the lowering left behind waited for), and of a first run on each engine by name |
| `timed.tsv` | every timed run of four scripts on seven sides: 101 rounds, in milliseconds |
| `count.py`, `counted.c` | the count; `counted.c` counts one process with its threads and without its children, which `perf stat` does not |
| `time.py`, `timed.c` | the timing |
| `figures.py` | every figure of the page from the two tables; `--page PAGE` checks that the page has each of them |

The two builds: `cig-v1.26.0-linux-x86_64` as released (sha256 `0f0a5a53cdde9918e0a56fbe08ae4beb28027ab2c2cccba68b47c4cf0aa99424`), and this change built as the release workflow builds for Linux (`cargo build --release --target x86_64-unknown-linux-musl`). cig-compile at `29862bb`, cig-orchestrator at `e0c21a7`.

```sh
python3 count.py --old ./cig-1.26.0 --new ./cig --repo cig-script=../../.. --repo cig-compile=../cig-compile \
  --repo cig-orchestrator=../cig-orchestrator --core 2 --out counted.tsv "$WORK"
python3 time.py --old ./cig-1.26.0 --new ./cig --repo ../../.. --cores 2,3 --rounds 101 --out timed.tsv "$WORK"
python3 figures.py --page ../../../docs/ENGINES-FIRST-RUNS-2026-12-23.md
```

`$WORK` is a scratch folder outside the repository that does not exist yet. Both kits need `sudo`: to count for a user on a system that keeps the counters for root, and to give the timed runs a real-time priority.
