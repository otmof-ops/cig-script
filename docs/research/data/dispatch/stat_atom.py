"""stat_atom.py OUT.tsv CPU [RUNS]: stat.py's counts on an efficiency core (the processor's other kind of core, with a
branch predictor of its own): user instructions, cycles, branches and branch misses of each compute program."""
import os, sys
os.environ["CPU"] = sys.argv[2]
from common import *

EV = [e.replace("cpu_core", "cpu_atom") for e in EVENTS]
runs = int(sys.argv[3]) if len(sys.argv) > 3 else 5
with open(sys.argv[1], "w") as f:
    f.write("program\trun\tinstructions\tcycles\tbranches\tbranch_misses\n")
    for name, path in PROGRAMS.items():
        for i in range(runs):
            c, text = perf_stat([CIG, "run", path], BYTECODE, EV)
            assert text == expect(name), name
            f.write(f"{name}\t{i}\t" + "\t".join(map(str, c)) + "\n")
        print(name, c, flush=True)
