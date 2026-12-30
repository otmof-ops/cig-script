#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: FSL-1.1-ALv2
"""settled.py ROWS.jsonl [...] [--out PAGE.md] [--rounds 30] [--rounds-most 120]: how long is warming up? (SPEC.md B10)

A board times --rounds rounds of a program in one process, and up to --rounds-most where they don't settle. Is a side as
fast then as it ever gets? The rows of long starts say it: `field.py measure --rounds 2000 --rounds-most 2000 --budget 600
--look 0 --passes 3 --dry`. For each of them this works out what a board would have read off its first rounds, and holds
that against the level that the whole start comes to. Shown, not judged."""

import argparse
import json
import statistics
import sys

import board

LEAST = 200         # rounds that a start needs to say anything here
NEAR = 0.01         # as the board's margin


def as_a_board(x, rounds, most):
    """The value that a board reads off the first rounds of `x`: twice as many each time they didn't settle."""
    while True:
        cls, _, value, _ = board.settle(x[:rounds])
        if cls != "never settled" or rounds * 2 > most or rounds >= len(x):
            return value
        rounds *= 2


def needs(x, level, rounds):
    """How many rounds a start needs from which on, however many more there are, its value is within NEAR of `level`: `rounds`
    doubled as often as it takes, or None where half of the start isn't enough."""
    sizes = []
    while rounds <= len(x) // 2:
        sizes.append(rounds)
        rounds *= 2
    enough = None
    for size in reversed(sizes):
        if abs(board.settle(x[:size])[2] - level) > NEAR * level:
            break
        enough = size
    return enough


def starts(rows):
    """machine -> (tier, side, program) -> the rounds of its long starts."""
    out = {}
    for r in rows:
        if r.get("part") == "time" and r.get("reading") == "rounds" and r["status"] == "ok" and len(r["rounds_ns"]) >= LEAST:
            side = (r["tier"], f"{r['name']} {r['mode']}", r["program"])
            out.setdefault(r["machine"], {}).setdefault(side, []).append(r["rounds_ns"])
    return out


def page(rows, rounds=30, most=120):
    out = ["# How long is warming up?", "",
           f"What a board reads off a start's first {rounds} rounds (up to {most} where they don't settle), over the level that a long start "
           "of the same side comes to. Over 1.00 the board has a side slower than it gets. Shown, not judged (SPEC.md B10).", ""]
    all_of = starts(rows)
    if not all_of:
        out += [f"No start here has {LEAST} rounds.", ""]
    for machine in sorted(all_of):
        found = []
        for (tier, side, program), long in sorted(all_of[machine].items()):
            levels = [board.settle(x)[2] for x in long]
            over = [as_a_board(x, rounds, most) / level for x, level in zip(long, levels)]
            each = [needs(x, level, rounds) for x, level in zip(long, levels)]
            found.append(dict(tier=tier, side=side, program=program, level=statistics.median(levels), over=statistics.median(over),
                              needs=None if None in each else max(each), least=min(len(x) for x in long), starts=len(long),
                              never=sum(board.settle(x)[0] == "never settled" for x in long)))
        slow = [f for f in found if f["over"] > 1 + NEAR]
        fast = [f for f in found if f["over"] < 1 - NEAR]
        out += [f"## {machine}", "",
                f"{len(found)} sides and programs, {sum(f['starts'] for f in found)} long starts of {min(f['least'] for f in found)} rounds and more. "
                f"A board has {len(slow)} of them slower than they get by more than 1%, {len(fast)} quicker (they slow down later), and {sum(f['never'] > 0 for f in found)} "
                "have a start that never settles.", "",
                "| tier | side | program | a board's value over the level | rounds it needs | starts that never settle |", "|---|---|---|---:|---:|---:|"]
        for f in sorted(slow + fast, key=lambda f: (-abs(f["over"] - 1), f["side"], f["program"])):
            need = str(f["needs"]) if f["needs"] else f"over {f['least'] // 2}"
            out.append(f"| {f['tier']} | {f['side']} | {f['program']} | {f['over']:.2f} | {need} | {f['never']} of {f['starts']} |")
        # What a session has to run: only a side that could be the best of its tier decides a cell.
        out += ["", "### Rounds that a session needs for a program", "",
                "The most that any side needs which comes within a tenth of the best of its tier there.", "", "| program | rounds | because of |", "|---|---:|---|"]
        for program in sorted({f["program"] for f in found}):
            here = [f for f in found if f["program"] == program]
            best = {tier: min(f["level"] for f in here if f["tier"] == tier) for tier in {f["tier"] for f in here}}
            near = [f for f in here if f["level"] <= 1.1 * best[f["tier"]]]
            worst = max(near, key=lambda f: (f["needs"] or 1 << 30, f["side"]))
            need = str(worst["needs"]) if worst["needs"] else f"over {worst['least'] // 2}"
            out.append(f"| {program} | {need} | {worst['side'] if worst['needs'] != rounds else 'nobody needs more'} |")
        out.append("")
    return "\n".join(out).rstrip() + "\n"


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("rows", nargs="+")
    ap.add_argument("--out")
    ap.add_argument("--rounds", type=int, default=30)
    ap.add_argument("--rounds-most", type=int, default=120)
    args = ap.parse_args(argv)
    rows = []
    for path in args.rows:
        with open(path, encoding="utf-8") as f:
            rows += [json.loads(line) for line in f if line.strip()]
    text = page(rows, args.rounds, args.rounds_most)
    if args.out:
        with open(args.out, "w", encoding="utf-8") as f:
            f.write(text)
    else:
        sys.stdout.write(text)
    return 0


if __name__ == "__main__":
    sys.exit(main())
