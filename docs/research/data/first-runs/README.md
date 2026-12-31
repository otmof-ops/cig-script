# When a script's first run asks for machine code

The rows and tools behind [decision 0015](../../../decisions/0015-native-code-comes-while-the-script-runs.md), section 2: whole first runs of 37 programs by a `cig` that asks a compiler after 73,000 to 590,000 steps of bytecode.

| file | what |
|---|---|
| `first.py` | runs scripts that a home has never seen, by several builds in turns, each run in a home of its own, and writes a row for each |
| `table.py` | the ratios of the medians, their geometric mean over a set of programs, and its 95% interval, from those rows |
| `programs/` | five everyday scripts: a log, a page of a table, orders, words, people. Each takes how much to do as its argument |
| `how-many-steps/everyday.tsv` | ten runs of those five, with a large argument and with none |
| `how-many-steps/ports.tsv` | the twelve ports of [`bench/field/programs/awfy/cig`](../../../../bench/field/programs/awfy/cig) |
| `how-many-steps/small.tsv` | fifteen programs of [`bench/compute`](../../../../bench/compute) |
| `how-many-steps/table.txt` | what `python3 ../table.py everyday.tsv ports.tsv small.tsv` prints |

**The columns:** the home (`known`: it has run another script before, so that cig knows its compiler; `new`: it has nothing), the script and its arguments, the side, the round, microseconds from the start of the process to its end, microseconds of processor time in the run itself, and, of each side's last round, after how many steps it asked and from which on it had machine code.

**The sides:** `590000-before` is cig before the change. The others are one build, which read the number of steps from its environment. They have the other changes of that day too: the first samples of a run lie closer together, and a run that got no code asks again when twice as much has run as when it asked. The number is `ASKS_BESIDE_AFTER` in [`src/burn/profiles.rs`](../../../../src/burn/profiles.rs), in counts of 2,039 steps.

**The machine:** one of GitHub's hosted runners with four processors (AMD EPYC 9V45, Ubuntu 24.04), 31 December 2026, with nothing else to do. 18 rounds of each program, all sides in turns.

## To do it again

Build `cig` and `cig-cherry` of each side and lay each pair in a folder of its own. Then, on a machine that is quiet:

```sh
python3 first.py --side before=A/cig --side now=B/cig --home known,new --rounds 18 --out everyday.tsv \
    programs/log.cig:160 programs/page.cig:400 programs/orders.cig:400 programs/words.cig:240 programs/people.cig:600 \
    programs/log.cig programs/page.cig programs/orders.cig programs/words.cig programs/people.cig
python3 table.py everyday.tsv
```

A side can have variables of the environment: `--side now=B/cig,NAME=VALUE`. A difference of 2% is within what two runs of this say.
