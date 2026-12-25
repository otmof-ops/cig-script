"""stat.py OUT.tsv [RUNS]: user instructions, cycles, branches and branch misses of each compute program on the bytecode.

Each program is run once to warm the scratch home, then RUNS times (default 7) under perf stat on one core. Every run is a
row; a program's output is held to its .expect file.
"""
import sys
from common import *

out, runs = sys.argv[1], int(sys.argv[2]) if len(sys.argv) > 2 else 7
with open(out, "w") as f:
    f.write("program\trun\tinstructions\tcycles\tbranches\tbranch_misses\n")
    for name, path in PROGRAMS.items():
        run([CIG, "run", path], BYTECODE)
        for i in range(runs):
            c, text = perf_stat([CIG, "run", path], BYTECODE)
            assert text == expect(name), name
            f.write(f"{name}\t{i}\t" + "\t".join(map(str, c)) + "\n")
            f.flush()
        print(name, c, flush=True)
