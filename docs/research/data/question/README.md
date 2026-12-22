# What a question costs

Counted on 2026-12-23 on an x86-64 Linux laptop (kernel 7.0), on one
performance core, for [cost-model.md](../../cost-model.md) ("What a question
costs") and the three constants of `ask_bucket` in `src/burn/profiles.rs`.
cig and `cig-cherry` were built from the source as released
(`x86_64-unknown-linux-musl`), with the generator of cig-compile that knows
`--auto`.

| file | what |
|---|---|
| `ask.py` | the kit: it writes the scripts, settles each one's profile and counts one question about it |
| `asked.tsv` | a row a script: its kind and length, the question with everything it starts, the run that asks, the same run with `CIG_WARM=off`, a run after the verdict, and what the question came to. User and kernel instructions, the least of three |

```sh
python3 ask.py --cig ./bin/cig --core 4 --out asked.tsv "$WORK"
```

`./bin` holds `cig` and `cig-cherry`; `$WORK` is a scratch folder that does
not exist yet. The counter is `counted.c` of
`bench/results/2026-12-23-first-runs/`, and needs `sudo` where the system
keeps the counters for root.
