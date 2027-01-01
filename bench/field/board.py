#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: FSL-1.1-ALv2
"""board.py: board.csv, BOARD.md and GAPS.md from the rows measure.py wrote (issue #388, section 5).

    board.py --rows FILE_OR_FOLDER... --out DIR [--about SIDE]... [--holdout FILE] [--gaps FILE] [--objections FILE] [--least N]

writes DIR/data/field/board.csv, DIR/docs/field/BOARD.md and DIR/docs/field/GAPS.md. SPEC.md part B is the
definition of every number; all of them are made with whole numbers. check_board.py makes the three files
again without this file's code, and `field.py board` holds the two to each other byte for byte.

A board is about somebody's sides: the makers' own, or those that `--about` names, `node` (with all its modes)
or `"node jit"`. The same rows give a board about any of them.

What somebody says is wrong stands in objections.toml, one table each, and none is taken out again. Until one is
settled the cells it is about have a mark.
"""

import argparse
import csv
import io
import json
import math
import os
import shlex
import sys
import tomllib
from fractions import Fraction

MARGIN = Fraction(101, 100)     # what is within 1% on either side is level
CHANCE = 1000                   # an end of the interval is wrong with a chance under 1 in 1,000
LEAST, LEAST_DRY = 11, 7        # seven values a side are the fewest that have an interval at all
DRY = "Dry run, times mean nothing"
# key, the board's name, unit, how it is judged
DIMS = [
    ("warmed", "time, warmed", "ns", "gate"),
    ("first", "time, first run", "ns", "gate"),
    ("short", "time, first run of a short job", "ns", "gate"),
    ("piped", "time, first run into a pipe", "ns", "gate"),
    ("second", "time, second run", "ns", "startup"),
    ("peak", "peak memory", "kB", "gate"),
    ("cpu", "processor time, all processes", "us", "shown"),
    ("after", "still running after its end", "ns", "shown"),
    ("energy", "energy", "uJ", "shown"),
    ("size_left", "size a run leaves", "bytes", "exact"),
    ("size_program", "size, built program", "bytes", "shown"),
    ("build_time", "compiling from nothing, time", "ns", "builds"),
    ("build_again", "compiling after an edit, time", "ns", "builds"),
    ("build_peak", "compiling from nothing, memory", "kB", "builds"),
    ("instructions", "instructions", "count", "shown"),
    ("cycles", "cycles", "count", "shown"),
    ("cache_misses", "cache misses", "count", "shown"),
    ("branch_misses", "branch misses", "count", "shown"),
    ("minor_faults", "minor page faults", "count", "shown"),
    ("major_faults", "major page faults", "count", "shown"),
    ("size_runtime", "size, runtime", "bytes", "exact"),
    ("size_install", "size, install", "bytes", "exact"),
]
RULE = {key: rule for key, _, _, rule in DIMS}
TITLE = {key: title for key, title, _, _ in DIMS}
ORDER = {key: at for at, (key, _, _, _) in enumerate(DIMS)}
NEEDS = {"energy": "energy", "instructions": "counters", "cycles": "counters", "cache_misses": "counters",
         "branch_misses": "counters"}
COLUMNS = ["machine", "suite", "program", "set", "where", "dimension", "unit", "language", "mode", "tier",
           "version", "n", "median", "p95", "classes", "judged", "best_language", "best_mode", "best_median",
           "ratio", "ratio_low", "ratio_high", "verdict", "beside_language", "beside_mode", "beside_median",
           "beside_ratio", "beside_low", "beside_high", "beside_verdict", "rounds", "date", "dry"]
VERDICTS = ("ahead", "level", "behind", "not decided")
ELSEWHERE = "measured privately, on a machine that lets us read it"     # what a board says of energy that its machine doesn't tell
SHORT = {"flat": "flat", "warm-up": "warm-up", "slowdown": "slowdown", "never settled": "never settled"}


# ---- the arithmetic (SPEC.md B3 to B5) ----------------------------------------

def short_jobs(rows):
    """The sentence that says how large each short job is (SPEC.md A4), where a program has one."""
    sizes = sorted({(r["program"], " ".join(r["args"][1:])) for r in rows if r["reading"] == "short" and r.get("args")})
    return ["Short jobs, each a tenth of the full one or the nearest size that its program can check: "
            + ", ".join(" ".join(one) for one in sizes) + "."] if sizes else []


def median(values):
    v = sorted(values)
    n = len(v)
    return v[n // 2] if n % 2 else (v[n // 2 - 1] + v[n // 2]) // 2


def p95(values):
    v = sorted(values)
    return v[(95 * len(v) + 99) // 100 - 1]


def settle(x):
    """The class of one start's rounds, the round it is settled from, its value and its clock's step."""
    count = len(x)
    step = 1
    while step < 1000000 and all(v % (step * 10) == 0 for v in x):
        step *= 10
    if count < 5:
        return "flat", 1, median(x), step
    y = [median(x[max(0, min(i - 1, count - 3)):max(0, min(i - 1, count - 3)) + 3]) for i in range(count)]
    q = max(5, count // 4)
    tail = x[count - q:]
    m = median(tail)
    band = max(m // 100, 3 * median([abs(v - m) for v in tail]), step)
    k = count + 1
    while k > 1 and abs(y[k - 2] - m) <= band:
        k -= 1
    if k == 1:
        cls = "flat"
    elif k > count - q + 1:
        cls = "never settled"
    else:
        head = median(y[:k - 1])
        cls = "warm-up" if head > m else "slowdown" if head < m else "flat"
    value = median(x[count - count // 2:]) if cls == "never settled" else median(x[k - 1:])
    return cls, k, value, step


def orders(n, m):
    """How many orders of n and m values have each count of pairs (src/ranks.rs)."""
    rows = [[1] + [0] * (n * m) for _ in range(m + 1)]
    for i in range(1, n + 1):
        for j in range(1, m + 1):
            here, fewer = rows[j], rows[j - 1]
            for k in range(i * j, i - 1, -1):
                here[k] += fewer[k - i]
    return rows[m]


def reach(n, m):
    """How far in from either end of the n * m sorted ratios the interval begins: the most pairs k for which
    fewer than k are out of order with a chance under 1 in CHANCE. 0 where there are too few values."""
    counts = orders(n, m)
    total, tail, k = sum(counts), 0, 0
    while CHANCE * (tail + counts[k]) < total:
        tail += counts[k]
        k += 1
    return k


def interval(ours, best):
    """The ends of the ratio's interval, as fractions, or None where there are too few values for one."""
    k = reach(len(ours), len(best))
    if k == 0 or min(best) <= 0:
        return None
    ratios = sorted(Fraction(c, b) for c in ours for b in best)
    return ratios[k - 1], ratios[-k]


def thousandths(top, bottom):
    t = (2000 * top + bottom) // (2 * bottom)
    return f"{t // 1000}.{t % 1000:03d}"


def mean_ratio(pairs):
    """The geometric mean of c / b over the pairs, to three places, half up: the least t for which the product of all
    c / b is under ((2t + 1) / 2000) ** n, found by halving, without a root."""
    n = len(pairs)
    top, bottom = 2000 ** n * math.prod(c for c, _ in pairs), math.prod(b for _, b in pairs)
    low, high = 0, 1
    while (2 * high + 1) ** n * bottom <= top:
        high *= 2
    while low < high:
        t = (low + high) // 2
        low, high = (t + 1, high) if (2 * t + 1) ** n * bottom <= top else (low, t)
    return f"{low // 1000}.{low % 1000:03d}"


def spoken(words):
    """A command as one would type it. The braces of a place aren't for a shell, so they alone get no quotes."""
    return " ".join(shlex.quote(word) if not word or set(word) & set(" \t\n'\"") else word for word in words)


def judge(ours, best, rule, least):
    """(verdict, low, high) of cig's values against the best side's; the last two are the ends of the ratio's interval."""
    if rule == "exact":
        c, b = median(ours), median(best)
        return ("ahead" if c < b else "level" if c == b else "behind"), "", ""
    if len(ours) < least or len(best) < least:
        return "too few", "", ""
    ends = interval(ours, best)
    if ends is None:
        return "too few", "", ""
    low, high = ends
    if low > MARGIN:
        verdict = "behind"
    elif high < 1 / MARGIN:
        verdict = "ahead"
    elif 1 / MARGIN <= low and high <= MARGIN:
        verdict = "level"
    else:
        verdict = "not decided"
    return verdict, thousandths(low.numerator, low.denominator), thousandths(high.numerator, high.denominator)


# ---- the rows -----------------------------------------------------------------

def load(paths):
    files = []
    for path in paths:
        if os.path.isdir(path):
            files += [os.path.join(path, leaf) for leaf in os.listdir(path) if leaf.endswith(".jsonl")]
        else:
            files.append(path)
    rows = []
    for path in sorted(files):
        with open(path, encoding="utf-8") as f:
            rows += [json.loads(line) for line in f if line.strip()]
    return rows


def held_out(path):
    """The names (`suite/program`) that are held out now, and for each set that is spent its day, its names and why."""
    if not path or not os.path.exists(path):
        return set(), []
    with open(path, "rb") as f:
        doc = tomllib.load(f)
    draws, spent, last = doc.get("draw", []), [], 0
    for mark in doc.get("spent", []):
        spent.append((mark["date"], sorted(name for draw in draws[last:mark["after"]] for name in draw["held"]), mark["why"]))
        last = mark["after"]
    return {name for draw in draws[last:] for name in draw["held"]}, spent


def notes(path):
    if not path or not os.path.exists(path):
        return {}
    with open(path, "rb") as f:
        return {gap["cell"]: gap for gap in tomllib.load(f).get("gap", [])}


def objections(path):
    """What somebody says is wrong here, in the order it came."""
    if not path or not os.path.exists(path):
        return []
    with open(path, "rb") as f:
        found = tomllib.load(f).get("objection", [])
    for at, one in enumerate(found, 1):
        lacking = [word for word in ("about", "by", "on", "says", *(["outcome"] if "settled" in one else [])) if not one.get(word)]
        if lacking:
            raise SystemExit(f"board.py: objection {at} has no {', '.join(lacking)} ({path})")
        if one.get("dimension", "warmed") not in ORDER:
            raise SystemExit(f"board.py: objection {at} is about `{one['dimension']}`, and there is no such dimension: {', '.join(ORDER)}")
    return found


def is_about(one, language, mode, suite, program, dim):
    """Whether the objection is about this reading: `node`, `node jit`, `node jit/awfy` or `node jit/awfy/Bounce`."""
    side, *rest = one["about"].split("/")
    return side in (language, f"{language} {mode}") and [suite, program][:len(rest)] == rest and one.get("dimension", dim) == dim


def flat(text):
    """Text for a cell of a table: one line, and no bar of its own."""
    return " ".join(str(text).split()).replace("|", "\\|")


def is_named(row, sides):
    return row["language"] in sides or f"{row['language']} {row['mode']}" in sides


def turned(rows, sides):
    """The rows of a board that is about `sides`: each of those is held against its own tier in every dimension, and
    whoever the makers of this tool are, their sides are rivals like any other, in the tier they are held against."""
    there = {(r["language"], r["mode"]) for r in rows if "language" in r}
    lacking = [name for name in sides if not any(name in (language, f"{language} {mode}") for language, mode in there)]
    if lacking:
        raise SystemExit(f"board.py: no side of the rows is called {', '.join(lacking)}; there are "
                         + ", ".join(f"{language} {mode}" for language, mode in sorted(there)))
    out = []
    for r in rows:
        if "language" in r:
            own = r.get("tier") == "ours"
            r = {**r, "tier": r.get("bar") if own else r.get("tier"), "bar": None, "beside": None}
            if is_named(r, sides):
                r.update(tier="ours", bar=r["tier"], judged="all")
        out.append(r)
    return out


class Board:
    def __init__(self, rows, held, gaps, least, about=(), objected=()):
        # Whose tool this is, by the names of their sides, whoever the board is about.
        self.makers = sorted({r.get("name") or r["language"] for r in rows if r.get("tier") == "ours"})
        self.about = list(about)
        self.objected = list(objected)
        self.unsettled = [one for one in self.objected if "settled" not in one]
        rows = turned(rows, self.about) if self.about else rows
        self.rows, (self.held, self.spent), self.gaps = rows, held, gaps
        self.dry = sorted({why for r in rows if r.get("dry") for why in r.get("why_dry", "").split("; ")})
        self.least = least or (LEAST_DRY if self.dry else LEAST)
        self.started = {}                   # session -> its first row's time
        for r in rows:
            self.started[r["session"]] = min(self.started.get(r["session"], r["at"]), r["at"])
        self.values = {}                    # (machine, suite, program, language, mode, dimension) -> [values]
        self.sides = {}                     # (machine, language, mode) -> a row that describes the side
        self.classes = {}                   # (machine, suite, program, language, mode) -> [class of each start]
        self.coarse = set()                 # the same key, where a start's clock is too coarse
        self.unread = {}                    # (machine, what) -> "not readable"
        self.rounds = {}                    # (machine, suite, program, language, mode) -> rounds asked, the most
        self.dates = {}                     # (machine, suite, program) -> day of the newest row used
        self.meta = {}                      # (machine, suite, program) -> (kind, extra)
        self.conditions = {}                # machine -> the conditions row of its newest session
        self.floors = {}                    # session -> [floor rows]
        self.of_session = {}                # session -> its conditions row
        self.alike = set()                  # machines whose builds hold one program each, from nothing and after an edit
        self.built = set()                  # (machine, language, mode) that are built at all: nobody is judged on what it doesn't do
        self.typed = {}                     # (machine, language, mode) -> what starts the side, as its tables have it
        self.twice = [r for r in self.rows if r.get("again")]
        self.rows = [r for r in self.rows if not r.get("again")]
        self.timed = self.newest("time")    # a program's builds and sizes are its measuring session's
        self.collect()
        self.cells = self.judge_all()
        self.beside = self.judge_all("beside")

    def newest(self, part):
        """For each (machine, suite, program): the newest session with rows of `part` for it."""
        chosen = {}
        for r in self.rows:
            if r["part"] == part:
                key = (r["machine"], r.get("suite", "-"), r.get("program", "-"))
                stamp = (self.started[r["session"]], r["session"])
                if key not in chosen or stamp > chosen[key]:
                    chosen[key] = stamp
        return {key: stamp[1] for key, stamp in chosen.items()}

    def add(self, r, dim, value):
        if value is not None:
            key = (r["machine"], r.get("suite", "-"), r.get("program", "-"), r["language"], r["mode"], dim)
            self.values.setdefault(key, []).append(value)
            spot = key[:3]
            self.dates[spot] = max(self.dates.get(spot, ""), r["at"][:10])

    def collect(self):
        timed = self.timed
        sized = {machine: session for (machine, _, _), session in sorted(timed.items(), key=lambda kv: self.started[kv[1]])}
        last = {}                           # the last attempt of each pass's rounds start
        for r in self.rows:
            part, machine = r["part"], r["machine"]
            if part == "conditions":
                self.of_session[r["session"]] = r
                if machine not in self.conditions or self.started[r["session"]] >= self.started[self.conditions[machine]["session"]]:
                    self.conditions[machine] = r
            elif part == "floor":
                self.floors.setdefault(r["session"], []).append(r)
            if "language" in r:
                self.sides[(machine, r["language"], r["mode"])] = r
                if part == "build":
                    self.built.add((machine, r["language"], r["mode"]))
            if part in ("time", "build", "check") and "suite" in r:
                self.meta[(machine, r["suite"], r["program"])] = (r.get("kind", ""), bool(r.get("extra")))
            if part == "size" and sized.get(machine) == r["session"]:
                self.typed[(machine, r["language"], r["mode"])] = r.get("typed")
                self.add(r, "size_runtime", r.get("runtime_bytes"))
                self.add(r, "size_install", r.get("install_bytes"))
            if r.get("status") != "ok":
                continue
            spot = (machine, r.get("suite"), r.get("program"))
            if part == "build" and timed.get(spot) == r["session"]:
                if r.get("alone") is False:         # all programs of the suite in one: like nobody else's
                    continue
                if "reading" in r:
                    self.alike.add(machine)
                if r.get("reading") == "again":
                    self.add(r, "build_again", r.get("wall_ns"))
                    continue
                self.add(r, "build_time", r.get("wall_ns"))
                self.add(r, "build_peak", r.get("peak_kb"))
                key = spot + (r["language"], r["mode"], "size_program")
                self.values[key] = [r["bytes"]]
            if part != "time" or timed.get(spot) != r["session"]:
                continue
            for what in ("counters", "energy"):
                if r.get(what) == "not readable":
                    self.unread[(machine, what)] = "not readable"
            if r["reading"] == "first":
                self.add(r, "first", r["wall_ns"])
                self.add(r, "peak", r["peak_kb"])
                self.add(r, "cpu", r.get("cpu_us"))
                self.add(r, "after", r.get("after_ns"))
                for dim in ("energy", "instructions", "cycles", "cache_misses", "branch_misses", "minor_faults", "major_faults"):
                    self.add(r, dim, r.get("energy_uj" if dim == "energy" else dim))
            elif r["reading"] in ("short", "piped"):
                self.add(r, r["reading"], r["wall_ns"])
            elif r["reading"] == "second":
                self.add(r, "second", r["wall_ns"])
                self.add(r, "size_left", r.get("home_bytes"))
            elif r["reading"] == "rounds":
                key = spot + (r["language"], r["mode"], r["pass"])
                if key not in last or r["attempt"] > last[key]["attempt"]:
                    last[key] = r
        for key in sorted(last):
            r = last[key]
            cls, _, value, step = settle(r["rounds_ns"])
            side = key[:5]
            self.classes.setdefault(side, []).append(cls)
            self.rounds[side] = max(self.rounds.get(side, 0), r["rounds_asked"])
            if value == 0 or 100 * step > value:
                self.coarse.add(side)
            self.add(r, "warmed", value)

    def best(self, machine, suite, program, dim, bar):
        """The side of the tier with the lowest median: (median, language, mode), or None."""
        found = None
        for (mach, s, p, language, mode, d), values in self.values.items():
            if (mach, s, p, d) == (machine, suite, program, dim) and self.sides[(mach, language, mode)].get("tier") == bar:
                one = (median(values), language, mode)
                if found is None or one < found:
                    found = one
        return found

    def judged(self, side, dim, kind):
        """Whether the board judges this side, which it's about, on this dimension (SPEC.md A1, B3)."""
        asked = side.get("judged")
        if RULE[dim] == "builds" and (side["machine"] not in self.alike or (side["machine"], side["language"], side["mode"]) not in self.built):
            return False
        if RULE[dim] == "shown" or (RULE[dim] == "startup" and kind not in ("startup", "whole")):
            return False
        return asked == "all" or (isinstance(asked, list) and dim in asked)

    def judge_all(self, word="bar"):
        """One cell for each side that the board is about, each program it was to run and each dimension, against the tier that the side
        names by `word`: its `bar`, or the one it's held against `beside` that, where only what is judged gets a cell."""
        cells = {}
        spots = sorted({key[:3] for key in self.values})
        for (machine, language, mode), side in sorted(self.sides.items()):
            if side.get("tier") != "ours" or side.get(word) is None:
                continue
            for spot in spots:
                if spot[0] != machine:
                    continue
                kind = self.meta.get(spot, ("", False))[0]
                for dim, _, _, rule in DIMS:
                    if (spot[1] == "-") != dim.startswith(("size_runtime", "size_install")):
                        continue
                    if word == "beside" and not self.judged(side, dim, kind):
                        continue
                    ours = self.values.get(spot + (language, mode, dim), [])
                    best = self.best(*spot, dim, side[word])
                    cell = {"judged": self.judged(side, dim, kind), "best": best, "ratio": "", "low": "", "high": ""}
                    theirs = self.values[spot + (best[1], best[2], dim)] if best else []
                    if ours and best and best[0] > 0:
                        cell["ratio"] = thousandths(median(ours), best[0])
                    if not ours:
                        cell["verdict"] = self.unread.get((machine, NEEDS.get(dim)), "no reading")
                    elif not cell["judged"]:
                        cell["verdict"] = "shown"
                    elif best is None:
                        cell["verdict"] = "alone"
                    elif dim == "warmed" and (spot + (language, mode) in self.coarse or spot + best[1:] in self.coarse):
                        cell["verdict"] = "coarse clock"
                    else:
                        how = "exact" if rule == "exact" else "gate"
                        least = min(self.least, LEAST_DRY) if rule == "builds" else self.least      # they're dear, and even
                        cell["verdict"], cell["low"], cell["high"] = judge(ours, theirs, how, least)
                    cells[spot + (language, mode, dim)] = cell
        return cells

    # ---- the three files

    def set_of(self, suite, program):
        return "-" if suite == "-" else "holdout" if f"{suite}/{program}" in self.held else "tuning"

    def class_words(self, side):
        got = self.classes.get(side, [])
        return ", ".join(f"{got.count(c)} {c}" for c in SHORT if got.count(c))

    def csv(self):
        keys = set(self.values) | set(self.cells)
        out = io.StringIO()
        w = csv.writer(out, lineterminator="\n")
        w.writerow(COLUMNS)
        for key in sorted(keys, key=lambda k: (k[0], k[1], k[2], ORDER[k[5]], k[3], k[4])):
            machine, suite, program, language, mode, dim = key
            values = self.values.get(key, [])
            side = self.sides[(machine, language, mode)]
            cell = self.cells.get(key)
            spot = key[:3]
            row = [machine, suite, program, self.set_of(suite, program),
                   "-" if suite == "-" else "extra" if self.meta.get(spot, ("", False))[1] else "repository",
                   dim, DIMS[ORDER[dim]][2], language, mode, side.get("tier") or "", side.get("version") or "",
                   len(values), median(values) if values else "", p95(values) if values else "",
                   self.class_words(key[:5]) if dim == "warmed" else ""]
            if cell is None:
                row += ["", "", "", "", "", "", "", ""]
            else:
                best = cell["best"]
                row += ["yes" if cell["judged"] else "no", best[1] if best else "", best[2] if best else "",
                        best[0] if best else "", cell["ratio"], cell["low"], cell["high"], cell["verdict"]]
            also = self.beside.get(key)
            if also is None:
                row += [""] * 7
            else:
                best = also["best"] or ("", "", "")
                row += [best[1], best[2], best[0], also["ratio"], also["low"], also["high"], also["verdict"]]
            row += [self.rounds.get(key[:5], "") if dim == "warmed" else "", self.dates.get(spot, ""),
                    "yes" if side.get("dry") or self.dry else "no"]
            w.writerow(row)
        return out.getvalue()

    def mark(self, key):
        """` ~` where a start never settled, ` v` where one slowed down (SPEC.md B4)."""
        if key[5] != "warmed":
            return ""
        got = self.classes.get(key[:5], [])
        return (" ~" if "never settled" in got else "") + (" v" if "slowdown" in got else "")

    def doubt(self, key, best):
        """` ?` where somebody objects to the side of a cell, or to the one it is held against, and that isn't settled."""
        sides = [key[3:5]] + ([best[1:3]] if best else [])
        return " ?" if any(is_about(one, *side, key[1], key[2], key[5]) for one in self.unsettled for side in sides) else ""

    def cell_text(self, key, cells):
        cell = cells.get(key)
        if cell is None:
            return ""
        best = cell["best"]
        who = f" {best[1]} {best[2]}" if best else ""
        verdict = f"**{cell['verdict']}**" if cell["verdict"] == "behind" else cell["verdict"]
        ends = f" ({cell['low']} to {cell['high']})" if cell["low"] else ""
        return f"{cell['ratio']}{ends}{who} {verdict}{self.mark(key)}{self.doubt(key, best)}".strip()

    def head(self, title):
        lines = []
        if self.dry:
            lines.append(f"**{DRY}:** {'; '.join(w for w in self.dry if w) or 'asked for'}.")
            lines.append("")
        lines += [f"# {title}", ""]
        return lines

    def machines(self):
        return sorted({key[0] for key in self.values})

    def ours(self, machine):
        return sorted((k[1], k[2]) for k, side in self.sides.items() if k[0] == machine and side.get("tier") == "ours")

    def program_name(self, machine, suite, program):
        name = f"{suite}/{program}"
        if name in self.held:
            name += " (h)"
        if self.meta.get((machine, suite, program), ("", False))[1]:
            name += " +"
        return name

    def board_md(self):
        lines = self.head("The board")
        names = sorted({side.get("name") or key[1] for key, side in self.sides.items() if side.get("tier") == "ours"})
        whose = f"The makers of this tool make {' and '.join(self.makers)}. " if self.makers else ""
        lines += [f"**This board is about {' and '.join(names)}.** {whose}`field.py board --about SIDE` makes the same board about any "
                  "other side, from the same rows.", "",
                  "Each cell is the median of the side in its column over that of the best other side of its tier, the interval that "
                  "ratio lies in, the other side, and the verdict (`SPEC.md`, B5). Under 1.000 its own is the smaller. A cell is `ahead`, `level` or "
                  "`behind` only where the whole interval says so; `not decided` is open. `(h)` is the hold-out set, `+` a program "
                  "that is not in the repository, `~` a start that never settled, `v` one that slowed down, `?` a cell that somebody "
                  "objects to. "
                  "Every number of every side is in `data/field/board.csv`.", ""]
        for day, names, why in self.spent:
            lines += [f"**A hold-out set is spent** ({day}): {', '.join(names)} count as tuning set. {why}", ""]
        if self.unsettled:
            lines += [f"**Somebody objects.** {len(self.unsettled)} of the objections at the end of this page "
                      f"{'is' if len(self.unsettled) == 1 else 'are'} not settled.", ""]
        for machine in self.machines():
            lines += [f"## {machine}", ""]
            lines += self.conditions_md(machine)
            programs = sorted({key[1:3] for key in self.values if key[0] == machine and key[1] != "-"})
            tiers = [(word, bar, cells) for word, cells in (("bar", self.cells), ("beside", self.beside))
                     for bar in sorted({self.sides[(machine, *o)].get(word) for o in self.ours(machine)} - {None})]
            for word, bar, cells in tiers:
                mine = [o for o in self.ours(machine) if self.sides[(machine, *o)].get(word) == bar]
                columns = [(language, mode, dim) for language, mode in mine for dim, _, _, _ in DIMS
                           if any(cells.get((machine, s, p, language, mode, dim), {}).get("judged") for s, p in programs)]
                columns.sort(key=lambda c: (ORDER[c[2]], c[0], c[1]))
                names = sorted({self.sides[(machine, *o)].get("name") or o[0] for o in mine})
                if word == "bar":
                    lines += [f"### {', '.join(names)} against the {bar} tier", ""]
                else:
                    who = sorted({side.get("name") or k[1] for k, side in self.sides.items() if k[0] == machine and side.get("tier") == bar})
                    lines += [f"### {', '.join(names)} beside the {bar} sides", "",
                              f"{', '.join(who) or 'None of them is on this board'}. The same rules, and not part of the bar: a cell "
                              "closes without them. Every loss to them is in `GAPS.md` too.", ""]
                if not columns:
                    lines += ["No judged cell has a reading.", ""]
                    continue
                lines.append("| program | " + " | ".join(self.column_name(c) for c in columns) + " |")
                lines.append("|---|" + "---|" * len(columns))
                for s, p in programs:
                    lines.append(f"| {self.program_name(machine, s, p)} | "
                                 + " | ".join(self.cell_text((machine, s, p, *c), cells) for c in columns) + " |")
                lines.append("")
                for which, word in (("tuning", "Tuning set"), ("holdout", "Hold-out set")):
                    if which == "holdout" and not self.held:
                        lines.append("Hold-out set: there is none.")
                        continue
                    got = [cells[(machine, s, p, *c)]["verdict"] for s, p in programs for c in columns
                           if self.set_of(s, p) == which and (machine, s, p, *c) in cells
                           and cells[(machine, s, p, *c)]["judged"]]
                    lines.append(f"{word}: {len(got)} cells: " + ", ".join(f"{got.count(v)} {v}" for v in VERDICTS)
                                 + f", {len(got) - sum(got.count(v) for v in VERDICTS)} without a reading to judge.")
                lines.append("")
            lines += self.alone_md(machine)
            lines += self.twice_md(machine)
            lines += self.typed_md(machine)
            lines += self.sizes_md(machine)
            lines += self.shown_md(machine)
        lines += self.closed_md()
        lines += self.objections_md()
        return "\n".join(lines).rstrip("\n") + "\n"

    def column_name(self, column):
        language, mode, dim = column
        side = next(side for k, side in sorted(self.sides.items()) if k[1:] == (language, mode))
        title = "time, compiled" if (dim, mode) == ("warmed", "compiled") and side.get("judged") != "all" else TITLE[dim]
        return f"{title} (`{language} {mode}`)"

    def conditions_md(self, machine):
        c = self.conditions.get(machine)
        if c is None:
            return []
        spots = sorted(spot for spot in self.timed if spot[0] == machine)
        timed = [r for r in self.rows if r["part"] == "time" and self.timed.get((r["machine"], r["suite"], r["program"])) == r["session"]
                 and r["machine"] == machine]
        cpus = [self.of_session.get(self.timed[spot], c).get("cpu") or "not named" for spot in spots] or [c.get("cpu") or "not named"]
        named = f"Processor: {cpus[0]}" if len(set(cpus)) == 1 else \
            "Processors: " + ", ".join(f"{cpu} ({cpus.count(cpu)} programs)" for cpu in sorted(set(cpus)))
        loads = sorted(r["load"] for r in timed) or [0]
        profiles = sorted({r["profile"] or "none" for r in timed})
        floors = self.floors.get(c["session"], [])
        words = [f"{named}; kernel {c['kernel']}; "
                 + (f"every program on cores {c['cores']}" if "core" not in c else f"pinned to core {c['core']}") + f" ({c['core_kind']}).",
                 f"Passes: {max([r['pass'] for r in timed] or [0])}; rounds asked: {c['rounds']}; size: {c['size']}; "
                 f"a verdict needs {self.least} values a side.",
                 *short_jobs(timed),
                 f"Power profile: {', '.join(profiles)}; load average from {loads[0]:.2f} to {loads[-1]:.2f}; network: {c['network']}; "
                 f"clock source: {c['clocksource']}; addresses randomized: {'yes' if c.get('aslr') == '2' else 'no (' + str(c.get('aslr')) + ')'}.",
                 f"Hardware counters: {self.unread.get((machine, 'counters'), 'read')}; energy: {ELSEWHERE if (machine, 'energy') in self.unread else 'read'}."]
        if floors:
            words.append(f"The launcher's own share, in every reading and subtracted from none: "
                         f"{median([r['wall_ns'] for r in floors])} ns and {median([r['peak_kb'] for r in floors])} kB (median of {len(floors)}).")
        clock = [r["mhz"] for r in timed if r.get("mhz")]
        heat = [r["heat_c"] for r in timed if r.get("heat_c") is not None]
        if clock:
            words.append(f"The processor ran at {min(clock)} to {max(clock)} MHz over a start, {median(clock)} in the median.")
        if heat:
            words.append(f"Its package was at {min(heat)} to {max(heat)} °C when a start began.")
        absent = c.get("absent")
        if absent is None:
            who = "The rows don't say which sides of the field were left out."
        elif absent:
            who = ("**Not on this board,** and so unable to win a cell: "
                   + ", ".join(f"{name} (`{table}`: {why})" for table, name, why in absent) + ".")
        else:
            who = "Every side of the field is on this board."
        return [" ".join(words), "", who, ""]

    def alone_md(self, machine):
        """Each side that the board is about beside one other side at a time, every dimension in one line."""
        lines = []
        for own in self.ours(machine):
            side = self.sides[(machine, *own)]
            mine = {}                       # dimension -> {(suite, program): its median}
            for (m, s, p, language, mode, dim), values in self.values.items():
                if (m, language, mode) == (machine, *own) and s != "-" and RULE[dim] in ("gate", "startup", "builds"):
                    mine.setdefault(dim, {})[(s, p)] = median(values)
            dims = [dim for dim in ORDER if dim in mine and (RULE[dim] != "builds" or machine in self.alike)]
            table = []
            for tier in (side.get("bar"), side.get("beside")):
                for other in sorted(k[1:] for k, row in self.sides.items() if k[0] == machine and tier and row.get("tier") == tier):
                    texts = []
                    for dim in dims:
                        pairs = [(c, median(self.values[(machine, *spot, *other, dim)])) for spot, c in sorted(mine[dim].items())
                                 if (machine, *spot, *other, dim) in self.values]
                        pairs = [(c, b) for c, b in pairs if b > 0]
                        texts.append("" if not pairs else mean_ratio(pairs) + (f" ({len(pairs)})" if len(pairs) < len(mine[dim]) else ""))
                    if any(texts):
                        table.append(f"| {other[0]} {other[1]} | {tier} | " + " | ".join(texts) + " |")
            if table:
                lines += [f"### {side.get('name') or own[0]} (`{' '.join(own)}`) and one other side at a time", "",
                          "| instead of | tier | " + " | ".join(f"{TITLE[dim]} ({len(mine[dim])})" for dim in dims) + " |",
                          "|---|---|" + "---|" * len(dims), *table, ""]
        if lines:
            lines = ["No single side is the best in every column of the tables above, and nobody can install them all. Here each "
                     "stands alone, all its dimensions beside each other. A number is the geometric mean, over the programs both "
                     "have, of its median over the other's; under 1.000 its own is the smaller. How many programs stands in the "
                     "column's head, and behind a number that has fewer. It's a look and no verdict: a side that was out after the "
                     "first passes has three values a program.", "", *lines]
        return lines

    def typed_md(self, machine):
        """What starts each side: the command and the environment that its tables give it."""
        there = {key: how for key, how in self.typed.items() if key[0] == machine and how}
        if not there:
            return []
        lines = ["### What starts each side", "",
                 "In the words of `versions.toml` and `ours.toml`, a place in braces. The environment holds nothing else but a path, a "
                 "home and a folder for temporary files of its own, the language `C.UTF-8`, and what `suite.toml` says about where the "
                 "suite's sources lie.", "", "| side | build | run | environment |", "|---|---|---|---|"]
        for (_, language, mode), how in sorted(there.items()):
            env = " ".join(f"{name}={value}" for name, value in sorted(how["env"].items()))
            lines.append(f"| {language} {mode} | " + " | ".join(f"`{text}`".replace("|", "\\|") if text else "" for text in
                         (spoken(how["build"] or []), spoken(how["run"]), env)) + " |")
        return lines + [""]

    def twice_md(self, machine):
        """What was measured twice under two names, beside itself: the session's own noise."""
        values, last = {}, {}
        for r in self.twice:
            spot = (r["machine"], r["suite"], r["program"])
            if r["part"] != "time" or r["status"] != "ok" or r["machine"] != machine or self.timed.get(spot) != r["session"]:
                continue
            side = spot + (r["language"], r["mode"])
            if r["reading"] == "first":
                values.setdefault(side + ("first",), []).append(r["wall_ns"])
                values.setdefault(side + ("peak",), []).append(r["peak_kb"])
            elif r["reading"] == "rounds":
                kept = last.get(side + (r["pass"],))
                if kept is None or r["attempt"] > kept["attempt"]:
                    last[side + (r["pass"],)] = r
        for key in sorted(last):
            values.setdefault(key[:5] + ("warmed",), []).append(settle(last[key]["rounds_ns"])[2])
        if not values:
            return []
        dims = [dim for dim in ORDER if dim in {key[5] for key in values}]
        lines = ["### The same side twice", "",
                 "Each of these ran once more in every pass, under another name and at another place of the order. The ratio is "
                 "the second to the first. It says how far apart this session finds two things that are the same.", "",
                 "| program | side | " + " | ".join(TITLE[dim] for dim in dims) + " |", "|---|---|" + "---|" * len(dims)]
        apart = asked = 0
        for side in sorted({key[:5] for key in values}):
            texts = []
            for dim in dims:
                second, first = values.get(side + (dim,)), self.values.get(side + (dim,))
                if not second or not first or median(first) == 0:
                    texts.append("")
                    continue
                verdict, low, high = judge(second, first, "gate", self.least)
                asked += 1
                apart += verdict in ("ahead", "behind")
                texts.append(thousandths(median(second), median(first)) + (f" ({low} to {high})" if low else "")
                             + (" **apart**" if verdict in ("ahead", "behind") else ""))
            lines.append(f"| {self.program_name(*side[:3])} | {side[3]} {side[4]} | " + " | ".join(texts) + " |")
        lines += ["", f"{asked} readings, {apart} of them surely apart." + (
            " **So this session finds differences where there are none: don't trust one of that size.**" if apart else "")]
        return lines + [""] + self.builds_md(machine)

    def builds_md(self, machine):
        """Whether building a program again gives the same bytes."""
        sums = {}
        for r in self.rows:
            if r["part"] == "build" and r.get("sha256") and r["machine"] == machine \
                    and self.timed.get((machine, r["suite"], r["program"])) == r["session"]:
                sums.setdefault((r["language"], r["mode"], r["program_file"]), set()).add(r["sha256"])
        if not sums:
            return []
        other = sorted({key[:2] for key, found in sums.items() if len(found) > 1})
        return [f"{len(sums)} programs were built several times each. "
                + ("Every build of a program is the same bytes." if not other else "These sides give other bytes each time, and the passes take "
                   f"their builds by turns: {', '.join(f'{language} {mode}' for language, mode in other)}."), ""]

    def sizes_md(self, machine):
        keys = sorted(k for k in self.cells if k[0] == machine and k[1] == "-")
        if not keys:
            return []
        lines = ["### Size on disk, without a program", "", "| side | dimension | bytes | best of the tier | ratio | verdict |", "|---|---|---|---|---|---|"]
        for key in sorted(keys, key=lambda k: (k[3], k[4], ORDER[k[5]])):
            cell, values = self.cells[key], self.values.get(key, [])
            best = cell["best"]
            lines.append(f"| {key[3]} {key[4]} | {TITLE[key[5]]} | {median(values) if values else ''} | "
                         f"{f'{best[1]} {best[2]}: {best[0]}' if best else ''} | {cell['ratio']} | {cell['verdict']}{self.doubt(key, best)} |")
        return lines + [""]

    def shown_md(self, machine):
        keys = [k for k, cell in self.cells.items() if k[0] == machine and k[1] != "-" and cell["verdict"] == "shown"
                and DIMS[ORDER[k[5]]][2] != "count"]
        if not keys:
            return []
        lines = ["### Shown, not judged", "", "Counters and page faults are in `board.csv` alone.", "", "| program | side | dimension | median | p95 | best of the tier | ratio |", "|---|---|---|---|---|---|---|"]
        for key in sorted(keys, key=lambda k: (k[1], k[2], k[3], k[4], ORDER[k[5]])):
            cell, values = self.cells[key], self.values[key]
            best = cell["best"]
            lines.append(f"| {self.program_name(*key[:3])} | {key[3]} {key[4]} | {TITLE[key[5]]}{self.mark(key)}{self.doubt(key, best)} | "
                         f"{median(values)} | {p95(values)} | "
                         f"{f'{best[1]} {best[2]}: {best[0]}' if best else ''} | {cell['ratio']} |")
        return lines + [""]

    def closed_md(self):
        """A cell closes only when it is level or ahead on every machine."""
        machines = self.machines()
        spots = sorted({k[1:] for k, cell in self.cells.items() if cell["judged"]}, key=lambda k: (k[2], k[3], k[0], k[1], ORDER[k[4]]))
        lines = ["## Every machine", "", "A cell is closed only where it is level or ahead on every machine.", "",
                 "| side | program | dimension | " + " | ".join(machines) + " | closed |", "|---|---|---|" + "---|" * (len(machines) + 1)]
        for suite, program, language, mode, dim in spots:
            verdicts = [self.cells.get((m, suite, program, language, mode, dim), {}).get("verdict", "no reading") for m in machines]
            name = "-" if suite == "-" else f"{suite}/{program}" + (" (h)" if f"{suite}/{program}" in self.held else "")
            lines.append(f"| {language} {mode} | {name} | {TITLE[dim]} | " + " | ".join(verdicts)
                         + f" | {'yes' if all(v in ('level', 'ahead') for v in verdicts) else 'no'} |")
        return lines + [""]

    def objections_md(self):
        """Everything that was ever said against this board, and what came of it."""
        lines = ["## Objections", "", "Whoever finds something wrong here can say so: `field/README.md` says how. An objection stays "
                 "in this list when it's settled.", ""]
        if not self.objected:
            return lines + ["Nobody has objected to anything yet.", ""]
        lines += ["| # | day | about | by | what's wrong | settled | what came of it |", "|---|---|---|---|---|---|---|"]
        for at, one in enumerate(self.objected, 1):
            about = flat(one["about"]) + (f", {TITLE[one['dimension']]}" if "dimension" in one else "")
            says = flat(one["says"]) + (f" ([more]({one['where']}))" if one.get("where") else "")
            lines.append(f"| {at} | {one['on']} | {about} | {flat(one['by'])} | {says} | {one.get('settled', 'open')} | "
                         f"{flat(one.get('outcome', ''))} |")
        return lines + [""]

    def behind_md(self, cells, none):
        """The cells that are behind, as a table, the largest ratio first."""
        behind = [k for k, cell in cells.items() if cell["verdict"] == "behind"]
        if not behind:
            return [none]
        lines = ["| # | machine | side | program | dimension | ratio | interval | the best side | note |", "|---|---|---|---|---|---|---|---|---|"]
        for at, key in enumerate(sorted(behind, key=lambda k: (-int(cells[k]["ratio"].replace(".", "") or 0), k)), 1):
            cell = cells[key]
            gap = self.gaps.get(f"{key[3]} {key[4]}/{key[1]}/{key[2]}/{key[5]}", {}) if cells is self.cells else {}
            note = ("**at the edge** " if gap.get("edge") else "") + gap.get("note", "")
            name = "-" if key[1] == "-" else self.program_name(*key[:3])
            ends = f"{cell['low']} to {cell['high']}" if cell["low"] else ""
            lines.append(f"| {at} | {key[0]} | {key[3]} {key[4]} | {name} | {TITLE[key[5]]}{self.mark(key)}{self.doubt(key, cell['best'])} | "
                         f"{cell['ratio']} | "
                         f"{ends} | {cell['best'][1]} {cell['best'][2]} | {note.strip()} |")
        return lines

    def gaps_md(self):
        lines = self.head("The gaps")
        lines += ["Every cell of the board that is behind, the largest first; then every other cell that is open; "
                  "then every start that never settled. Made from the same rows as `BOARD.md`, with its marks; the notes are "
                  "`gaps.toml`'s.", ""]
        lines += ["## Behind", "", *self.behind_md(self.cells, "No cell is behind.")]
        if any(side.get("beside") for side in self.sides.values()):
            lines += ["", "## Behind a side beside the bar", "", "These close or open no cell.", "",
                      *self.behind_md(self.beside, "No cell is behind one of them.")]
        lines += ["", "## Open for another reason", ""]
        open_cells = [k for k, cell in self.cells.items() if cell["judged"] and cell["verdict"] not in ("ahead", "level", "behind")]
        if open_cells:
            lines += ["| machine | side | program | dimension | why | ratio | interval |", "|---|---|---|---|---|---|---|"]
            for key in sorted(open_cells, key=lambda k: (k[0], k[3], k[4], k[1], k[2], ORDER[k[5]])):
                cell, name = self.cells[key], "-" if key[1] == "-" else self.program_name(*key[:3])
                ends = f"{cell['low']} to {cell['high']}" if cell["low"] else ""
                lines.append(f"| {key[0]} | {key[3]} {key[4]} | {name} | {TITLE[key[5]]}{self.doubt(key, cell['best'])} | {cell['verdict']} | "
                             f"{cell['ratio']} | {ends} |")
        else:
            lines.append("Every judged cell has a verdict.")
        lines += ["", "## Never settled", ""]
        never = sorted(side for side, got in self.classes.items() if "never settled" in got)
        if never:
            lines += ["| machine | side | program | starts |", "|---|---|---|---|"]
            for side in never:
                lines.append(f"| {side[0]} | {side[3]} {side[4]} | {self.program_name(*side[:3])} | {self.class_words(side)} |")
        else:
            lines.append("Every start settled.")
        lines += ["", "## Not read yet", "",
                  "Allocations and garbage collection, and the compiling a JIT does inside a run, have no reading "
                  "(`SPEC.md`, A5). The second run is judged in suites of whole runs alone (`startup` and `whole`)."]
        return "\n".join(lines) + "\n"


def make(paths, out, holdout=None, gaps=None, least=None, about=(), objected=None):
    """Writes the three files under `out` and returns their paths."""
    rows = load(paths)
    if not any(r["part"] == "time" for r in rows):
        raise SystemExit("board.py: the rows hold no measurement (run `field.py measure` first)")
    b = Board(rows, held_out(holdout), {} if about else notes(gaps), least, about, objections(objected))
    files = {os.path.join(out, "data", "field", "board.csv"): b.csv(),
             os.path.join(out, "docs", "field", "BOARD.md"): b.board_md(),
             os.path.join(out, "docs", "field", "GAPS.md"): b.gaps_md()}
    for path, text in files.items():
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w", encoding="utf-8", newline="") as f:
            f.write(text)
    return list(files)


def main(argv=None):
    here = os.path.dirname(os.path.abspath(__file__))
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--rows", nargs="+", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--holdout", default=os.path.join(here, "holdout.toml"))
    ap.add_argument("--gaps", default=os.path.join(here, "gaps.toml"))
    ap.add_argument("--objections", default=os.path.join(here, "objections.toml"))
    ap.add_argument("--least", type=int)
    ap.add_argument("--about", action="append", default=[], metavar="SIDE")
    a = ap.parse_args(argv)
    for path in make(a.rows, a.out, a.holdout, a.gaps, a.least, a.about, a.objections):
        print(path)
    return 0


if __name__ == "__main__":
    sys.exit(main())
