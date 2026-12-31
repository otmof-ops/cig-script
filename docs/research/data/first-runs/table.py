#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: FSL-1.1-ALv2
"""table.py: whole first runs by several sides, from the rows that `first.py` writes.

    python3 table.py [--to SIDE] ROWS.tsv ...

Each file is a set of programs. For each home in it: the ratio of a side's median time to that of SIDE (the first one, if
none is named), as the geometric mean over the set, with a 95% interval, and every program that takes 1.05 or more. The
interval is of 2,000 resamples. Each draws for each program as many rounds as there are, with replacement, and the same
ones for all sides, since they ran in turns.
"""
import collections
import math
import random
import statistics as st
import sys


def ratio(program, side, to, rounds):
    ours, theirs = program[side], program[to]
    return st.median(ours[r] for r in rounds) / st.median(theirs[r] for r in rounds)


def mean(programs, side, to, pick):
    return math.exp(st.mean(math.log(ratio(p, side, to, pick(sorted(p[to])))) for p in programs.values()))


def main():
    args = sys.argv[1:]
    to = None
    if "--to" in args:
        i = args.index("--to")
        to = args[i + 1]
        del args[i : i + 2]
    for path in args:
        homes = collections.defaultdict(lambda: collections.defaultdict(lambda: collections.defaultdict(dict)))
        for line in open(path, encoding="utf-8"):
            home, script, side, turn, clock = line.rstrip("\n").split("\t")[:5]
            if home != "home":
                homes[home][script][side][int(turn)] = int(clock)
        for home, programs in homes.items():
            sides = list(next(iter(programs.values())))
            against = to or sides[0]
            print(f"{path}, home {home}: {len(programs)} programs, against {against}")
            for side in sides:
                if side == against:
                    continue
                draw = random.Random(1)
                many = sorted(mean(programs, side, against, lambda r: draw.choices(r, k=len(r))) for _ in range(2000))
                slow = {name: ratio(p, side, against, sorted(p[against])) for name, p in programs.items()}
                slow = ", ".join(f"{name} {r:.2f}" for name, r in sorted(slow.items(), key=lambda x: -x[1]) if r >= 1.05)
                print(f"  {side:16} {mean(programs, side, against, lambda r: r):.3f}  [{many[50]:.3f}, {many[1949]:.3f}]  {slow}")


main()
