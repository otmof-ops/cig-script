#!/usr/bin/env python3
"""Every ratio of docs/research/released-runtimes.md, from the rows beside this
file: `python3 ratios.py`.

counted.tsv: nine `perf stat` runs a program and build (the least is kept);
timed.tsv: eleven timed runs (the median is kept). The program `floor` is an
empty process under the same wrapper: its instructions are taken off every
count.
"""
import csv
import math
import statistics
from pathlib import Path

HERE = Path(__file__).resolve().parent
# The programs of #339's table: the compute programs with a Lua twin.
NOT_IN_THE_ISSUE = {"csv", "hello", "json", "json-deep", "startup-0", "startup-1", "startup-10"}
PAIRS = [
    ("musl", "gnu", "musl over glibc, main"),
    ("rel", "relgnu", "musl over glibc, 1.25.0"),
    ("rel", "musl", "1.25.0 over main, musl"),
    ("relgnu", "gnu", "1.25.0 over main, glibc"),
    ("rel", "gnu", "the 1.25.0 asset over glibc main"),
]


def rows(name):
    with open(HERE / name, newline="") as f:
        for row in csv.DictReader(f, delimiter="\t"):
            if row["exit"] != "0":
                raise SystemExit(f"{name}: a run of {row['program']} on {row['build']} failed")
            yield row


def gathered(name, column):
    got = {}
    for row in rows(name):
        got.setdefault((row["program"], row["build"]), []).append(int(row[column]))
    return got


def main():
    instructions = gathered("counted.tsv", "ins_u")
    cycles = gathered("counted.tsv", "cyc_u")
    times = gathered("timed.tsv", "wall_ns")
    floor = min(instructions[("floor", "nop")])
    programs = sorted({p for p, _ in instructions} - {"floor"})
    measures = (
        lambda p, b: min(instructions[(p, b)]) - floor,
        lambda p, b: min(cycles[(p, b)]),
        lambda p, b: statistics.median(times[(p, b)]),
    )

    def three(over, under, among):
        out = []
        for measure in measures:
            logs = [math.log(measure(p, over) / measure(p, under)) for p in among]
            out.append(f"{math.exp(sum(logs) / len(logs)):.3f}")
        return " / ".join(out)

    issue = [p for p in programs if p not in NOT_IN_THE_ISSUE]
    print("instructions / user cycles / time")
    print(f"| | the {len(programs)} programs | the {len(issue)} of #339's table |")
    print("|---|---|---|")
    for over, under, said in PAIRS:
        print(f"| {said} | {three(over, under, programs)} | {three(over, under, issue)} |")
    print()
    print("| program | " + " | ".join(said for _, _, said in PAIRS) + " |")
    print("|---|" + "---|" * len(PAIRS))
    for p in programs:
        print(f"| {p} | " + " | ".join(three(o, u, [p]) for o, u, _ in PAIRS) + " |")


if __name__ == "__main__":
    main()
