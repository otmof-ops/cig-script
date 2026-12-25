"""taken.py OUT.tsv: taken branches and indirect jumps of each compute program on the bytecode (perf stat, one run:
user-mode counts of retired branches do not vary from run to run by more than a few thousand)."""
import sys
from common import *
EV = ["cpu_core/instructions/u", "cpu_core/br_inst_retired.all_branches/u", "cpu_core/br_inst_retired.near_taken/u",
      "cpu_core/br_inst_retired.indirect/u", "cpu_core/br_misp_retired.indirect/u", "cpu_core/br_misp_retired.all_branches/u"]
with open(sys.argv[1], "w") as f:
    f.write("program\tinstructions\tbranches\ttaken\tindirect\tindirect_misses\tmisses\n")
    for name, path in PROGRAMS.items():
        c, text = perf_stat([CIG, "run", path], BYTECODE, EV)
        assert text == expect(name), name
        f.write(name + "\t" + "\t".join(map(str, c)) + "\n")
        print(name, c, flush=True)
