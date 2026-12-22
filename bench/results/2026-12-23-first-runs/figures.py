#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: FSL-1.1-ALv2
"""figures.py: every figure of docs/ENGINES-FIRST-RUNS-2026-12-23.md, from counted.tsv and timed.tsv.

    figures.py                print the tables, and the figures the text quotes with the words around them
    figures.py --page PAGE    exit 1 unless every line printed is in PAGE"""
import os, statistics, sys

HERE = os.path.dirname(os.path.abspath(__file__))
LIMIT = 4096
SIZES = [(0, 256), (256, 512), (512, 1024), (1024, 2048), (2048, LIMIT + 1)]


def rows():
    with open(HERE + "/counted.tsv") as f:
        names = f.readline().rstrip("\n").split("\t")
        for line in f:
            r = dict(zip(names, line.rstrip("\n").split("\t")))
            yield {k: v if k in ("set", "group", "script") else int(v) for k, v in r.items()}


def times():
    """The median time of each script on each side, in milliseconds, and the rounds."""
    got, rounds = {}, 0
    with open(HERE + "/timed.tsv") as f:
        for line in list(f)[1:]:
            at, script, side, ms, _ = line.rstrip("\n").split("\t")
            got.setdefault((script, side), []).append(float(ms))
            rounds = max(rounds, int(at) + 1)
    return {k: middle(v) for k, v in got.items()}, rounds


def middle(xs):
    return statistics.median(xs)


def millions(n):
    return "%.2f" % (n / 1e6)


def signed(n):
    return "%+.2f" % (n / 1e6)


def size_of(low, high):
    if low == 0:
        return "under %d" % high
    return "%s to %s" % (format(low, ","), format(high - 1, ","))


def lines():
    every = list(rows())
    short = [r for r in every if r["bytes"] <= LIMIT]
    day = [r for r in short if r["set"] == "everyday"]
    work = [r for r in short if r["set"] == "compute"]
    first = lambda r: r["own_new_1"] / r["own_old_1"]
    two = lambda r: (r["own_new_1"] + r["own_new_2"]) / (r["own_old_1"] + r["own_old_2"])
    whole = lambda r: (r["all_new_1"] + r["all_new_2"]) / (r["all_old_1"] + r["all_old_2"])

    yield "| script's length, bytes | scripts | first run, 1.26.0 | now | second run, 1.26.0 | now | third run, 1.26.0 | now |"
    yield "|---|---:|---:|---:|---:|---:|---:|---:|"
    for low, high in SIZES:
        of = [r for r in day if low <= r["bytes"] < high]
        if of:
            cells = [millions(middle([r["own_%s_%d" % (s, k)] for r in of])) for k in (1, 2, 3) for s in ("old", "new")]
            yield "| %s | %d | %s |" % (size_of(low, high), len(of), " | ".join(cells))
    yield ""
    yield "| script's length, bytes | scripts | more in the first run | after two runs | after three | everything the machine did in two runs, 1.26.0 | now |"
    yield "|---|---:|---:|---:|---:|---:|---:|"
    for low, high in SIZES:
        of = [r for r in day if low <= r["bytes"] < high]
        if of:
            more = [signed(middle([sum(r["own_new_%d" % k] - r["own_old_%d" % k] for k in range(1, n + 1)) for r in of])) for n in (1, 2, 3)]
            did = [millions(middle([r["all_%s_1" % s] + r["all_%s_2" % s] for r in of])) for s in ("old", "new")]
            yield "| %s | %d | %s |" % (size_of(low, high), len(of), " | ".join(more + did))
    yield ""
    yield "| program | first run, 1.26.0 | now | now ÷ 1.26.0 |"
    yield "|---|---:|---:|---:|"
    for r in sorted(work, key=first):
        yield "| `%s` | %s | %s | %.2f |" % (r["script"][:-4], millions(r["own_old_1"]), millions(r["own_new_1"]), first(r))
    yield ""
    ups = sorted(day, key=first, reverse=True)
    yield "| script | bytes | first run, 1.26.0 | now | now ÷ 1.26.0 |"
    yield "|---|---:|---:|---:|---:|"
    for r in ups[:6]:
        yield "| `%s` | %s | %s | %s | %.2f |" % (r["script"], format(r["bytes"], ","), millions(r["own_old_1"]), millions(r["own_new_1"]), first(r))
    yield ""
    yield "%d scripts" % len(every)
    yield "%d everyday scripts of up to 4 KiB" % len(day)
    yield "a median of %.2f of 1.26.0's instructions" % middle([first(r) for r in day])
    yield "%.2f at the most" % max(first(r) for r in day)
    yield "The second run takes %.2f" % middle([r["own_new_2"] / r["own_old_2"] for r in day])
    yield "both together %.2f" % middle([two(r) for r in day])
    yield "with everything the runs start, %.2f" % middle([whole(r) for r in day])
    yield "%.2f of 1.26.0's first run at the geometric mean" % statistics.geometric_mean([first(r) for r in work])
    yield "%d of the %d take less" % (sum(first(r) < 1 for r in work), len(work))
    for name, said in (("hello.cig", "`hello`"), ("lines-500.cig", "the 500-line script")):
        of = [r for r in every if r["script"] == name and (name != "hello.cig" or r["set"] == "compute")]
        for r in of:
            yield "%s: %.2f of 1.26.0's first run, %.2f of the tree-walker's" % (said, first(r), r["own_new_1"] / r["first_tree"])
    # What a first run on the VM executes over one on the tree-walker, by the script's length: a line through every
    # everyday script of up to 4 KiB that computes nothing to speak of.
    points = [(r["bytes"], r["first_vm"] - r["first_tree"]) for r in day if r["first_vm"] > r["first_tree"]]
    mx, my = statistics.mean(x for x, _ in points), statistics.mean(y for _, y in points)
    slope = sum((x - mx) * (y - my) for x, y in points) / sum((x - mx) ** 2 for x, _ in points)
    yield "%s instructions and %d more for each byte" % (format(int(round(my - slope * mx, -4)), ","), round(slope, -1))
    yield ""
    ms, rounds = times()
    yield "| script | bytes | the tree-walker | first run, 1.26.0 | now | second run, 1.26.0 | now | later runs, 1.26.0 | now |"
    yield "|---|---:|---:|---:|---:|---:|---:|---:|---:|"
    for script in ("hello.cig", "tasks.cig", "lab-pipeline.cig", "lines-500.cig"):
        cells = ["%.2f" % ms[(script, side)] for side in ("tree-walker", "old first", "new first", "old second", "new second", "old later", "new later")]
        bytes_of = [r["bytes"] for r in every if r["script"] == script and (script != "hello.cig" or r["set"] == "compute")][0]
        yield "| `%s` | %s | %s |" % (script, format(bytes_of, ","), " | ".join(cells))
    yield "%d rounds" % rounds
    first_ms = ms[("hello.cig", "new first")]
    yield "in time %.2f and %.2f" % (first_ms / ms[("hello.cig", "old first")], first_ms / ms[("hello.cig", "tree-walker")])
    long = [r for r in every if r["script"] == "lines-500.cig"][0]
    yield "%.1f times its start on the tree-walker" % (long["first_vm"] / long["first_tree"])


def main():
    out = list(lines())
    if len(sys.argv) == 3 and sys.argv[1] == "--page":
        with open(sys.argv[2]) as f:
            page = " ".join(f.read().split())
        missing = [l for l in out if l and " ".join(l.split()) not in page]
        for l in missing:
            print("not in the page:", l)
        sys.exit(1 if missing else 0)
    print("\n".join(out))


main()
