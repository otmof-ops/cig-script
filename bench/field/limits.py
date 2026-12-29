#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: FSL-1.1-ALv2
"""limits.py ROWS.jsonl [...] [--out PAGE.md]: what every side does with the same memory (SPEC.md B9), from the rows
of `field.py limits`. Each runtime chooses how much memory it takes, so one can buy time with it. Here all get the
same, as in a container, and each cell says how many programs still run and how fast. Shown, not judged."""

import argparse
import json
import math
import statistics
import sys


def load(paths):
    rows = []
    for path in paths:
        with open(path, encoding="utf-8") as f:
            rows += [json.loads(line) for line in f if line.strip()]
    return rows


def readings(rows):
    """machine -> (side, program) -> limit (None: without one) -> the median time where every pass ran, else None."""
    passes, got, sides = {}, {}, {}
    for r in rows:
        if r["part"] != "limit":
            continue
        side = (r["name"], r["mode"])
        sides[side] = (r["tier"], r.get("bar"))
        passes.setdefault(r["machine"], {}).setdefault((side, r["program"], r["limit_mb"]), {})[(r["session"], r["pass"])] = \
            r["wall_ns"] if r["status"] == "ok" else None         # the last attempt of a pass is the one that counts
    for machine, cells in passes.items():
        for (side, program, limit), times in cells.items():
            values = list(times.values())
            got.setdefault(machine, {}).setdefault((side, program), {})[limit] = \
                None if None in values else statistics.median(values)
    return got, sides


def mean(ratios):
    return math.exp(sum(map(math.log, ratios)) / len(ratios)) if ratios else None


def page(rows):
    got, sides = readings(rows)
    out = []
    if any(r.get("dry") for r in rows):
        out += ["**Dry run, times mean nothing:** the machine was busy, or there were too few passes.", ""]
    out += ["# The same memory for everybody", "",
            "Whole first runs, every process of a run and its files in memory under one limit, without swap. A side that fails twice in "
            "a row, or takes 20 times what it takes without a limit, doesn't run. Shown, not judged (SPEC.md B9).", ""]
    for machine in sorted(got):
        cells = got[machine]
        programs = sorted({program for _, program in cells})
        limits = sorted({limit for by in cells.values() for limit in by if limit is not None})
        order = sorted({side for side, _ in cells}, key=lambda side: (sides[side][0] != "ours", str(sides[side][0]), side))
        out += [f"## {machine}", "", f"### What each side does with less ({len(programs)} programs)", "",
                "How many programs run, and how long they take over what they take without a limit (geometric mean).", "",
                "| side | " + " | ".join(f"{mb} MB" for mb in limits) + " |", "|---|" + "---|" * len(limits)]
        for side in order:
            line = []
            for mb in limits:
                ran = [(cells[(side, p)].get(mb), cells[(side, p)].get(None)) for p in programs if (side, p) in cells]
                ratios = [a / b for a, b in ran if a and b]
                line.append(f"{len(ratios)} of {len(ran)}, {mean(ratios):.2f}" if ratios else f"0 of {len(ran)}")
            out.append(f"| {' '.join(side)} | " + " | ".join(line) + " |")
        out.append("")
        for mine in [side for side in order if sides[side][0] == "ours"]:
            tier = sides[mine][1]
            others = [side for side in order if sides[side][0] == tier]
            if not others:
                continue
            out += [f"### {' '.join(mine)} beside the {tier} languages", "",
                    "For each program the quickest other side that still runs with as much memory. Its time over that one's, geometric mean.", "",
                    "| memory | runs | nobody else runs | over the best other | the best other, most often |", "|---|---|---|---|---|"]
            for mb in [*limits, None]:
                ran = alone = 0
                ratios, best = [], {}
                for p in programs:
                    own = cells.get((mine, p), {}).get(mb)
                    if not own:
                        continue
                    ran += 1
                    rivals = [(cells[(side, p)][mb], side) for side in others if cells.get((side, p), {}).get(mb)]
                    if not rivals:
                        alone += 1
                        continue
                    time, side = min(rivals)
                    ratios.append(own / time)
                    best[side] = best.get(side, 0) + 1
                most = max(sorted(best), key=lambda side: best[side]) if best else None
                out.append(f"| {f'{mb} MB' if mb else 'no limit'} | {ran} of {len(programs)} | {alone} | "
                           + (f"{mean(ratios):.2f}" if ratios else "") + " | " + (f"{' '.join(most)} ({best[most]})" if most else "") + " |")
            out.append("")
    return "\n".join(out).rstrip() + "\n"


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("rows", nargs="+")
    ap.add_argument("--out")
    args = ap.parse_args(argv)
    text = page(load(args.rows))
    if args.out:
        with open(args.out, "w", encoding="utf-8") as f:
            f.write(text)
    else:
        sys.stdout.write(text)
    return 0


if __name__ == "__main__":
    sys.exit(main())
