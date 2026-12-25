"""path.py NAME FLOOR [ARM...]: the machine instructions of the fast loop that ran at least FLOOR times in program NAME
(raw/cg-instr-NAME.tsv), in address order, each with its count and the arm arms.py gave it (arms-map.tsv). With ARMs,
only instructions of those arms and shared ones. In a program whose loop runs each of its instructions once a turn
(`loop`: 400,000 turns), the rows that ran once a turn are the path of each instruction, one line a machine instruction."""
import collections, os, sys
HERE = os.path.dirname(os.path.abspath(__file__))
name, floor, arms = sys.argv[1], int(sys.argv[2]), set(sys.argv[3:])
own = {}
for l in list(open(os.path.join(HERE, "arms-map.tsv")))[1:]:
    a, arm, ins = l.rstrip("\n").split("\t")
    own[int(a, 16)] = (arm, ins)
ir = collections.Counter()
for l in list(open(os.path.join(HERE, f"raw/cg-instr-{name}.tsv")))[1:]:
    fn, addr, kind, callee, times, cost = l.rstrip("\n").split("\t")
    if "Plain>>::run_window" in fn and kind == "own":
        ir[int(addr, 16)] += int(cost)
for a in sorted(ir):
    arm, ins = own[a]
    if ir[a] >= floor and (not arms or arm in arms or arm == "shared"):
        print(f"{a:x}\t{ir[a]}\t{arm}\t{ins}")
